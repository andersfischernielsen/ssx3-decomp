//! Typed prototypes for `NetFEState`, `cFEStateAuthDNASError`, `cFEStateOnlineAgreement` and
//! `PS2SoundManager_Init` (n15, `feasyncfile` 2/8).
//!
//! Every function is a typed body over the live FE objects (their layouts stay where the
//! register-level readers see them, accessed through named offsets) with a test-only register
//! adapter and a boundary test against the generated body. `TYPED` lists what is installed (n47
//! added `OnNetEvent`, the three `cFEStateOnlineAgreement` entries, `SetupBuddyActionPopup` and
//! `OpenChallengePopup`); `CANDIDATES` is the rest, still being qualified (`HandleNetEvent` and
//! `ShowNetErrorPopup`: the out-word and the download text's `cBXString` scratch).

use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_ps2_sound_manager, with_ps2_sound_manager};
use ssx3_game_bx::bxstring::{
    bx_string_copy_before_write_value, bx_string_ctor_copy_value, bx_string_ctor_cstr_value,
    bx_string_dtor_value,
};
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_guest_format};

/// A typed body's result: `Err(Unwound)` when a callee did not return (host-thread unwind).
type Res<T> = Result<T, Unwound>;

/// `object + offset` as a guest address (the object is a whole register).
fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

/// A `gp`-relative global's address.
fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// Call guest code at `target`: `args` go to a0..a3 (unlisted a0..a3 are zeroed) and t0..t3
/// (a fifth to eighth argument; unlisted ones are left alone). Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Res<u64> {
    assert!(args.len() <= 8, "more than eight register arguments");
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for (i, &value) in args.iter().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A gcc 2.9x vtable slot at `table + slot`: `{ i16 delta; i16; u32 function }`.
/// Reads the delta, then the function (the order the compiled code reads them in).
fn vtable_slot(c: &mut Cpu, table: u32, slot: u32) -> (u64, u32) {
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (delta, target)
}

/// Virtual method lookup: the vtable pointer is the word at `object + vtable_field`; returns
/// the adjusted `this` (`object + delta`, sign-extended as `addu` leaves it) and the target.
fn virtual_target(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, vtable_field)) as u32;
    let (delta, target) = vtable_slot(c, table, slot);
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// `GetHashValue32(string)` (0x317670): the hash of a constant string in `.rodata`.
fn hash(c: &mut Cpu, string: u32) -> Res<u64> {
    call(c, STR_HASH, &[u64::from(string)])
}

/// Test-only register adapters: `a0..a3`, `t0..t3` become `a[0]..a[7]` (whole registers); a
/// result is written to `v0` only by `adapter_ret!`. `ra` is restored after the body (typed
/// calls return to `JOB_RA`) and the adapter returns through it, unless a callee unwound.
macro_rules! adapter_void {
    ($name:ident |$c:ident, $a:ident| $body:expr) => {
        fn $name($c: &mut Cpu) {
            use ssx3_ee_rt::cpu::reg::{A1, A2, A3, RA, T1, T2, T3};
            let ra = $c.g[RA][0];
            let $a = [
                $c.g[A0][0],
                $c.g[A1][0],
                $c.g[A2][0],
                $c.g[A3][0],
                $c.g[T0][0],
                $c.g[T1][0],
                $c.g[T2][0],
                $c.g[T3][0],
            ];
            if $body.is_ok() {
                $c.g[RA][0] = ra;
                crate::abi::ret($c);
            }
        }
    };
}

macro_rules! adapter_ret {
    ($name:ident |$c:ident, $a:ident| $body:expr) => {
        fn $name($c: &mut Cpu) {
            use ssx3_ee_rt::cpu::reg::{A1, A2, A3, RA, T1, T2, T3};
            let ra = $c.g[RA][0];
            let $a = [
                $c.g[A0][0],
                $c.g[A1][0],
                $c.g[A2][0],
                $c.g[A3][0],
                $c.g[T0][0],
                $c.g[T1][0],
                $c.g[T2][0],
                $c.g[T3][0],
            ];
            if let Ok(result) = $body {
                $c.g[V0][0] = result;
                $c.g[RA][0] = ra;
                crate::abi::ret($c);
            }
        }
    };
}

/// Adapters for leaf bodies that make no calls (they cannot unwind and never touch `ra`).
macro_rules! adapter_leaf_void {
    ($name:ident |$c:ident, $a:ident| $body:expr) => {
        fn $name($c: &mut Cpu) {
            use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
            let $a = [
                $c.g[A0][0],
                $c.g[A1][0],
                $c.g[A2][0],
                $c.g[A3][0],
                $c.g[T0][0],
                $c.g[T1][0],
                $c.g[T2][0],
                $c.g[T3][0],
            ];
            $body;
            crate::abi::ret($c);
        }
    };
}

macro_rules! adapter_leaf_ret {
    ($name:ident |$c:ident, $a:ident| $body:expr) => {
        fn $name($c: &mut Cpu) {
            use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
            let $a = [
                $c.g[A0][0],
                $c.g[A1][0],
                $c.g[A2][0],
                $c.g[A3][0],
                $c.g[T0][0],
                $c.g[T1][0],
                $c.g[T2][0],
                $c.g[T3][0],
            ];
            let result: u64 = $body;
            $c.g[V0][0] = result;
            crate::abi::ret($c);
        }
    };
}

/// `old`/`new` boundary entry points that leave the body's `v0` in `harness::RESULT` (the
/// oracle compares RAM, not registers): `result_pair!(old, new, generated_fn, adapter)`.
#[cfg(test)]
macro_rules! result_pair {
    ($old:ident, $new:ident, $generated:path, $adapter:path) => {
        fn $old(c: &mut Cpu) {
            harness::save_result(c, $generated);
        }
        fn $new(c: &mut Cpu) {
            harness::save_result(c, $adapter);
        }
    };
}

const C_FE_STATE_NET_MESSENGER_CTOR: u32 = 0x001a_3dc8;
const C_FE_STATE_READ_MESSAGE_POPUP_CTOR: u32 = 0x001a_77a0;
const NET_FE_STATE_CTOR: u32 = 0x001a_8500;
const NET_FE_STATE_DTOR: u32 = 0x001a_85d0;
const NET_FE_STATE_UPDATE: u32 = 0x001a_8770;
const NET_FE_STATE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
const NET_FE_STATE_GOTO_NEXT_STATE: u32 = 0x001a_8a40;
const NET_FE_STATE_QUEUE_NET_EVENT: u32 = 0x001a_8ae8;
const NET_FE_STATE_ON_NET_EVENT: u32 = 0x001a_8b88;
const NET_FE_STATE_HANDLE_NET_EVENT: u32 = 0x001a_8e40;
const NET_FE_STATE_ON_NET_TIMEOUT: u32 = 0x001a_8f98;
const NET_FE_STATE_OPEN_KEYBOARD_STR: u32 = 0x001a_9090;
const NET_FE_STATE_CREATE_KEYBOARD_POPUP: u32 = 0x001a_91b0;
const NET_FE_STATE_ON_MESSENGER_POPUP_EVENT: u32 = 0x001a_9268;
const NET_FE_STATE_ON_CHALLENGE_POPUP_EVENT: u32 = 0x001a_92d8;
const NET_FE_STATE_ON_CHILD_EVENT_DEFAULT: u32 = 0x001a_93d0;
const NET_FE_STATE_ON_MEM_CARD_LOGIN_POPUP_EVENT: u32 = 0x001a_9438;
const NET_FE_STATE_ON_KEYBOARD_POPUP_EVENT: u32 = 0x001a_94e0;
const NET_FE_STATE_ON_SESSION_LOST_POPUP_EVENT: u32 = 0x001a_9578;
const NET_FE_STATE_ON_CHILD_EVENT_IGNORE_CLOSE: u32 = 0x001a_9638;
const NET_FE_STATE_ON_DISCONNECTED_POPUP_EVENT: u32 = 0x001a_9668;
const NET_FE_STATE_ON_NET_INTERRUPTED_POPUP_EVENT: u32 = 0x001a_9710;
const NET_FE_STATE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
const NET_FE_STATE_SHOW_DISCONNECTED_POPUP: u32 = 0x001a_9930;
const NET_FE_STATE_SHOW_POPUP: u32 = 0x001a_9bc0;
const NET_FE_STATE_GET_POPUP: u32 = 0x001a_9c50;
#[cfg(test)]
const NET_FE_STATE_SHOW_NET_ERROR_POPUP: u32 = 0x001a_9cc0;
const NET_FE_STATE_SETUP_BUDDY_ACTION_POPUP: u32 = 0x001a_b478;
const C_FE_STATE_CHALLENGE_POPUP_CTOR: u32 = 0x001a_ddd0;
const C_FE_STATE_CHALLENGE_RECEIVED_POPUP_CTOR: u32 = 0x001a_fe08;
const C_FE_STATE_ONLINE_CHARACTER_SELECT_CTOR: u32 = 0x001b_0f60;
const C_FE_STATE_CHAT_ROOM_CTOR: u32 = 0x001b_1f88;
const C_FE_STATE_NET_CONFIG_CTOR: u32 = 0x001b_3f78;
const C_FE_STATE_CREATE_STEP1_CTOR: u32 = 0x001b_88f0;
const C_FE_STATE_CREATE_STEP2_CTOR: u32 = 0x001b_a3e0;
const C_FE_STATE_LOBBY_MENU_CTOR: u32 = 0x001b_cb58;
const C_FE_STATE_LOGIN_CTOR: u32 = 0x001b_ee30;
const C_FE_STATE_ONLINE_MAIN_MENU_CTOR: u32 = 0x001b_fbb8;
const C_FE_STATE_ONLINE_AGREEMENT_LOAD_TERMS_TEXT: u32 = 0x001c_0540;
const C_FE_STATE_NET_SSX_WORLD_CTOR: u32 = 0x001c_1c50;
const C_FE_POPUP_CONFIRM_CFG_RESET: u32 = 0x001c_5630;
const C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID: u32 = 0x001c_57c0;
const C_FE_POPUP_CONFIRM_CFG_SET_OPTION_CONFIRM_WIDE: u32 = 0x001c_5838;
const C_FE_POPUP_CONFIRM_CFG_CLEAR_OPTION_CONFIRM: u32 = 0x001c_5860;
const C_FE_POPUP_CONFIRM_BASE_CTOR: u32 = 0x001c_58e8;
const C_FE_POPUP_CONFIRM_GET_SELECTION: u32 = 0x001c_a150;
const C_KEYBOARD_POPUP_CTOR: u32 = 0x001c_b030;
const C_KEYBOARD_POPUP_SET_TEXT: u32 = 0x001c_b418;
const C_KEYBOARD_POPUP_SET_STATIC_TEXT: u32 = 0x001c_cf00;
const C_KEYBOARD_POPUP_SET_STATIC_WIDE_TEXT: u32 = 0x001c_cf70;
const C_KEYBOARD_POPUP_SET_STATIC_TEXT_ID: u32 = 0x001c_d020;
const C_KEYBOARD_POPUP_SET_MAX_LENGTH: u32 = 0x001c_d088;
const C_KEYBOARD_POPUP_SET_KEY_ENABLED: u32 = 0x001c_e3c8;
const C_KEYBOARD_POPUP_SET_FUNCTION_KEYS_ENABLED: u32 = 0x001c_e468;
const C_FE_STATE_NET_HELP_POPUP_SET_BUTTON_HELP: u32 = 0x001d_a510;
const C_FE_STATE_NET_HELP_POPUP_SET_NUM_BUTTONS: u32 = 0x001d_a528;
const C_FE_STATE_NET_HELP_POPUP_SET_BODY_TEXT: u32 = 0x001d_a530;
const STD_LIST_CLEAR: u32 = 0x001d_b718;
const C_COMM_SYSTEM_DISCONNECT: u32 = 0x0025_5fa0;
const NET_GET_CONN_MANAGER: u32 = 0x0025_91b8;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const LOBBY_MAN_GET_KICK_REASON: u32 = 0x0025_da90;
const BUDDY_MAN_CREATE: u32 = 0x0026_0f80;
const BUDDY_MAN_CLEAR_LOGIN: u32 = 0x0026_1058;
const BUDDY_MAN_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_MAN_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_MAN_CHANGE_ROSTER_ENTRY: u32 = 0x0026_1ef8;
const BUDDY_MAN_IS_BUDDY: u32 = 0x0026_2360;
const BUDDY_MAN_IS_BLOCKED: u32 = 0x0026_23b0;
const BUDDY_MAN_SET_PRESENCE: u32 = 0x0026_2768;
const BUDDY_MAN_HAS_MESSAGE_FROM: u32 = 0x0026_2a38;
const BUDDY_MAN_HAS_CHALLENGER: u32 = 0x0026_3128;
const BUDDY_MAN_IS_ONLINE: u32 = 0x0026_33c8;
const BUDDY_MAN_IS_SAME_PRODUCT: u32 = 0x0026_3490;
const NET_DISCONNECT_ALL: u32 = 0x0026_36f0;
const SSX_AUDIO_SYSTEM_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_SYSTEM_PLAY_FE_SOUND: u32 = 0x0029_4f78;
const U_STR_LEN_2: u32 = 0x002c_24d0;
const U_STR_SPRINTF_ASCII_FMT_2: u32 = 0x002c_27c0;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const _BUILTIN_DELETE: u32 = 0x0031_7e50;
const EA_MEM_FREE: u32 = 0x0031_7e98;
#[cfg(test)]
const C_BX_STRING_CTOR_COPY: u32 = 0x0031_7fe8;
const C_BX_STRING_DTOR: u32 = 0x0031_8260;
const C_BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const C_BX_STRING_ASSIGN: u32 = 0x0031_8448;
const C_BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
#[cfg(test)]
const C_BX_STRING_FIND_CHAR: u32 = 0x0031_8c18;
#[cfg(test)]
const C_BX_STRING_SET_AT: u32 = 0x0031_8e68;
const UI_ENGINE_CREATE_SCREEN: u32 = 0x0039_7cc0;
const UI_LIST_BOX_ADD_ITEM_STR_ID: u32 = 0x0039_a568;
const UI_LIST_BOX_SET_SELECTION: u32 = 0x0039_a7a8;
const UI_SCREEN_LOOKUP_VALUE: u32 = 0x0039_c778;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
const UI_STATE_CTOR_2: u32 = 0x0039_e318;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const UI_STATE_UPDATE: u32 = 0x0039_e510;
const UI_STATE_MGR_CLOSE_TOP_STATES: u32 = 0x0039_f190;
const UI_STATE_MGR_PUSH_POPUP: u32 = 0x0039_f290;
const UI_STATE_MGR_SWITCH_STATE_CLOSE_POPUPS: u32 = 0x0039_f4c0;
const UI_STATE_MGR_CLOSE_ALL_POPUPS: u32 = 0x0039_f698;
const UI_STATE_MGR_GET_ACTIVE_STATE: u32 = 0x0039_fa88;
const UI_TEXT_SET_WRAPPED_WIDE_STRING: u32 = 0x003a_0d00;
const C_UI_TEXT_SCROLL_SET_NAV_BUTTONS: u32 = 0x003a_1310;
const C_UI_TEXT_SCROLL_SET_TEXT_ID: u32 = 0x003a_1f18;
const U_STR_LEN: u32 = 0x003d_bca0;
const EA_MEM_SET: u32 = 0x003e_6448;
const STRCPY: u32 = 0x0041_66f4;
const STRLEN: u32 = 0x0041_6810;

// ---- NetFEState: constructor, trivial overrides and the selected-user string ----

/// Vtable word of a `cFEStateNet` object.
const NETFE_VTABLE: u32 = 0x8;
/// The `cFEStateNet` vtable installed by its constructor.
const NETFE_VTABLE_NET: u32 = 0x0046_b808;
/// Byte flag cleared by the constructor.
const NETFE_FLAG: u32 = 0x44;
/// Embedded `cBXString` holding the selected user's name (its first word is the text pointer).
const NETFE_USER: u32 = 0x6c0;
/// Pointer to the sentinel node (`{next, previous}`) of the net event queue.
const NETFE_QUEUE: u32 = 0x6cc;
/// The one-space string literal the user name starts as.
const NETFE_EMPTY_NAME: u32 = 0x004a_1390;
/// Allocation name of the queue's sentinel node.
const NETFE_NODE_TAG: u32 = 0x0045_cde8;

/// `cFEStateNet::cFEStateNet(this, engine, parent)` (0x1a8500): the `cUIState` base, the net
/// state's flags, the empty selected-user string and the self-linked queue sentinel.
/// Returns `this`.
pub fn net_fe_state_base_ctor(c: &mut Cpu, this: u64, engine: u64, parent: u64) -> Res<u64> {
    call(c, UI_STATE_CTOR_2, &[this, engine, parent])?;
    for offset in [
        0x48, 0x4c, 0x50, 0x54, 0x58, 0x69c, 0x6a0, 0x6a4, 0x6ac, 0x6b0, 0x6b4, 0x6b8,
    ] {
        c.sw(field(this, offset), 0);
    }
    c.sw(field(this, 0x6bc), 2);
    c.sw(field(this, 0x6a8), 1);
    c.sw(field(this, NETFE_VTABLE), u64::from(NETFE_VTABLE_NET));
    call(
        c,
        C_BX_STRING_CTOR_CSTR,
        &[sx(field(this, NETFE_USER)), u64::from(NETFE_EMPTY_NAME), 1],
    )?;
    c.sw(field(this, 0x6c4), 0);
    let node = call(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, u64::from(NETFE_NODE_TAG), 0x2000_0000, 0],
    )?;
    c.sw(field(this, NETFE_QUEUE), node);
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    c.sw(sentinel as u32, node);
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    let first = c.lw(field(this, NETFE_QUEUE));
    c.sw(field(sentinel, 4), first);
    c.sb(field(this, NETFE_FLAG), 0);
    Ok(this)
}

/// `cFEStateNet::Init` (0x1a8768): nothing to do.
pub fn net_fe_state_init(_this: u64) {}

/// `cFEStateNet::TransitionIn` (0x1a8828): never ready on its own.
pub fn net_fe_state_transition_in() -> bool {
    false
}

/// `cFEStateNet::HandleInput` (0x1de860): the word at `+0x58`, whole sign-extended register.
pub fn net_fe_state_handle_input(c: &mut Cpu, this: u64) -> u64 {
    c.lw(field(this, 0x58))
}

/// `cFEStateNet` slot 25 (0x1de868): nothing to do.
pub fn net_fe_state_v25() {}

/// `cFEStateNet` slot 29 (0x1de870): always true.
pub fn net_fe_state_v29() -> bool {
    true
}

/// `cFEStateNet` slot 30 (0x1de8a8): both `+0x40` and `+0x48` are set.
pub fn net_fe_state_v30(c: &mut Cpu, this: u64) -> bool {
    c.lw(field(this, 0x40)) != 0 && c.lw(field(this, 0x48)) != 0
}

/// `NetFEState::GetSelectedUser` (0x1a98b0): the text pointer of the selected-user string.
pub fn net_fe_state_get_selected_user(c: &mut Cpu, this: u64) -> u64 {
    c.lw(field(this, NETFE_USER))
}

/// `NetFEState::SetSelectedUser(this, name)` (0x1a9890): assign the C string to the selected-user
/// string; returns what the string assignment answered.
pub fn net_fe_state_set_selected_user(c: &mut Cpu, this: u64, name: u64) -> Res<u64> {
    call(
        c,
        C_BX_STRING_ASSIGN_CSTR,
        &[sx(field(this, NETFE_USER)), name],
    )
}

// CANDIDATE 0x001a8500 net_fe_state_base_ctor_a NetFEState_ctor
adapter_ret!(
    net_fe_state_base_ctor_a | c,
    a | net_fe_state_base_ctor(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a8768 net_fe_state_init_a NetFEState_Init
adapter_leaf_void!(net_fe_state_init_a | _c, a | net_fe_state_init(a[0]));
// CANDIDATE 0x001a8828 net_fe_state_transition_in_a NetFEState_TransitionIn
adapter_leaf_ret!(
    net_fe_state_transition_in_a | _c,
    _a | u64::from(net_fe_state_transition_in())
);
// CANDIDATE 0x001de860 net_fe_state_handle_input_a NetFEState_HandleInput
adapter_leaf_ret!(
    net_fe_state_handle_input_a | c,
    a | net_fe_state_handle_input(c, a[0])
);
// CANDIDATE 0x001de868 net_fe_state_v25_a NetFEState_v25
adapter_leaf_void!(net_fe_state_v25_a | _c, _a | net_fe_state_v25());
// CANDIDATE 0x001de870 net_fe_state_v29_a NetFEState_v29
adapter_leaf_ret!(net_fe_state_v29_a | _c, _a | u64::from(net_fe_state_v29()));
// CANDIDATE 0x001de8a8 net_fe_state_v30_a NetFEState_v30
adapter_leaf_ret!(
    net_fe_state_v30_a | c,
    a | u64::from(net_fe_state_v30(c, a[0]))
);
// CANDIDATE 0x001a98b0 net_fe_state_get_selected_user_a NetFEState_GetSelectedUser
adapter_leaf_ret!(
    net_fe_state_get_selected_user_a | c,
    a | net_fe_state_get_selected_user(c, a[0])
);
// CANDIDATE 0x001a9890 net_fe_state_set_selected_user_a NetFEState_SetSelectedUser
adapter_ret!(
    net_fe_state_set_selected_user_a | c,
    a | net_fe_state_set_selected_user(c, a[0], a[1])
);

// ---- NetFEState: destructor, update and activation, net event dispatch, keyboard popups ----
// ---- cFEStateAuthDNASError: constructor, screen setup, widget forwarding ----

/// Engine (`cUIEngine*`) the state belongs to.
const UISTATE_ENGINE: u32 = 0x10;
/// Child state forwarded events go to.
const UISTATE_CHILD: u32 = 0x20;
/// State flags (bit 1 and 2: popup states).
const UISTATE_FLAGS: u32 = 0x1c;
/// The state's `cUIScreen*`.
const UISTATE_SCREEN: u32 = 0x40;
/// Set by `OnActivate`.
const NETFE_ACTIVE: u32 = 0x48;
/// The keyboard popup the state opened.
const NETFE_KEYBOARD: u32 = 0x69c;
/// Owner state whose `+0xbc` and `+0x170` gate event processing.
const NETFE_OWNER: u32 = 0x6a0;
/// Value `CreateKeyboardPopup` records for its caller.
const NETFE_KEYBOARD_KIND: u32 = 0x6a4;
/// Net events are only processed once the state is ready; set when it was not.
const NETFE_DEFERRED: u32 = 0x6b4;
/// Heap block freed with the state.
const NETFE_BUFFER: u32 = 0x6b8;
/// The std list head (`+0x6c8`).
const NETFE_LIST: u32 = 0x6c8;
/// `UIState` virtual slots (`{ i16 delta; i16; u32 function }`, the table is at `+8`).
const UI_SLOT_V9: u32 = 0x48;
const UI_SLOT_V17: u32 = 0x88;
const UI_SLOT_V24: u32 = 0xc0;
const UI_SLOT_V26: u32 = 0xd0;
const UI_SLOT_V27: u32 = 0xd8;
const UI_SLOT_V28: u32 = 0xe0;
const UI_SLOT_V29: u32 = 0xe8;
const UI_SLOT_V30: u32 = 0xf0;
const UI_SLOT_V31: u32 = 0xf8;
const UI_SLOT_V32: u32 = 0x100;
/// `gp`-relative singletons.
const BUDDY_MANAGER_GP: i32 = 0x238;
const LOBBY_MANAGER_GP: i32 = -0xc8;
/// Frame label played when a state change is accepted.
const NETFE_FRAME_LABEL: u32 = 0x0045_dc60;
const NETFE_KEYBOARD_TAG: u32 = 0x0045_d8d8;
const NETFE_LOBBY_MENU_TAG: u32 = 0x0046_1b30;
const NETFE_MAIN_MENU_TAG: u32 = 0x0045_ff28;
const NETFE_POPUP_TITLE: u32 = 0x0046_1618;
const NETFE_TIMEOUT_TEXT: u32 = 0x0046_1c40;

/// Call virtual method `slot` of `object` (its table is the word at `object + vtable_field`);
/// `this` is the adjusted object, `args` follow it.
fn p1_virtual(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> Res<u64> {
    let (this, target) = virtual_target(c, object, vtable_field, slot);
    let mut all = [0u64; 8];
    all[0] = this;
    for (i, &value) in args.iter().enumerate() {
        all[1 + i] = value;
    }
    call(c, target, &all[..=args.len()])
}

/// The buddy manager is created, connected (or reconnected) and the lobby disconnected when
/// no buddy manager is left. The manager pointer is re-read after every call.
fn p1_ensure_buddy_session(c: &mut Cpu) -> Flow {
    let manager = c.lw(global(c, BUDDY_MANAGER_GP));
    if manager == 0 {
        call(c, BUDDY_MAN_CREATE, &[])?;
    }
    let manager = c.lw(global(c, BUDDY_MANAGER_GP));
    let connected = call(c, BUDDY_MAN_IS_CONNECTED, &[manager])?;
    let mut manager = c.lw(global(c, BUDDY_MANAGER_GP));
    if connected == 0 {
        let reconnecting = c.lw(global(c, BUDDY_MANAGER_GP));
        call(c, BUDDY_MAN_RECONNECT, &[reconnecting])?;
        manager = c.lw(global(c, BUDDY_MANAGER_GP));
    }
    if manager == 0 {
        let lobby = c.lw(global(c, LOBBY_MANAGER_GP));
        call(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
    }
    Ok(())
}

/// Play the screen frame named `label` (a hash of a constant string) when the screen has it.
fn p1_play_frame(c: &mut Cpu, state: u64, label: u32) -> Flow {
    let name = hash(c, label)?;
    let screen = c.lw(field(state, UISTATE_SCREEN));
    let frame = call(c, UI_SCREEN_LOOKUP_VALUE, &[screen, name])?;
    if frame != 0xffff {
        let screen = c.lw(field(state, UISTATE_SCREEN));
        call(c, UI_SCREEN_START_THREAD, &[screen, frame & 0xffff, 1])?;
    }
    Ok(())
}

/// `NetFEState::~NetFEState(this, flags)` (0x1a85d0): drain the net event queue (each node is
/// unlinked and freed, its payload's virtual destructor runs), free the buffer, clear the
/// list, free the sentinel, destroy the user string and the `cUIState` base.
pub fn net_fe_state_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, NETFE_VTABLE), u64::from(NETFE_VTABLE_NET));
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    let first = c.lw(sentinel as u32);
    if first != sentinel {
        let mut node = first;
        loop {
            let sentinel = c.lw(field(this, NETFE_QUEUE));
            let payload = c.lw(field(node, 8));
            let head = c.lw(sentinel as u32);
            let after = c.lw(head as u32);
            let before = c.lw(field(head, 4));
            c.sw(before as u32, after);
            c.sw(field(after, 4), before);
            call(c, _BUILTIN_DELETE, &[head])?;
            if payload != 0 {
                p1_virtual(c, payload, 4, 8, &[3])?;
            }
            let sentinel = c.lw(field(this, NETFE_QUEUE));
            let next = c.lw(sentinel as u32);
            if next == sentinel {
                break;
            }
            node = next;
        }
    }
    let buffer = c.lw(field(this, NETFE_BUFFER));
    if buffer != 0 {
        call(c, EA_MEM_FREE, &[buffer])?;
        c.sw(field(this, NETFE_BUFFER), 0);
    }
    call(c, STD_LIST_CLEAR, &[sx(field(this, NETFE_LIST))])?;
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    call(c, _BUILTIN_DELETE, &[sentinel])?;
    call(c, C_BX_STRING_DTOR, &[sx(field(this, NETFE_USER)), 2])?;
    call(c, UI_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `NetFEState::Update(this)` (0x1a8770): the two update hooks, the base update, then the
/// pending net events (`0x114`: update tick). Returns what the event dispatch answered.
pub fn net_fe_state_update(c: &mut Cpu, this: u64) -> Res<u64> {
    p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V27, &[])?;
    p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V28, &[])?;
    call(c, UI_STATE_UPDATE, &[this])?;
    call(c, NET_FE_STATE_ON_NET_EVENT, &[this, 0x114, 0])
}

/// `NetFEState::OnActivate(this, previous)` (0x1a87d0).
pub fn net_fe_state_on_activate(c: &mut Cpu, this: u64, previous: u64) -> Flow {
    p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V32, &[])?;
    call(c, UI_STATE_ON_ACTIVATE, &[this, previous])?;
    c.sw(field(this, NETFE_ACTIVE), 1);
    Ok(())
}

/// `NetFEState` slot 32 (0x1a8830): the buddy session is brought up and the presence is
/// published as (online, offline) or (offline, online) depending on slot 29.
pub fn net_fe_state_v32(c: &mut Cpu, this: u64) -> Flow {
    let selector = p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V29, &[])?;
    let (first, second) = if selector != 0 { (1, 0) } else { (0, 1) };
    p1_ensure_buddy_session(c)?;
    let manager = c.lw(global(c, BUDDY_MANAGER_GP));
    call(
        c,
        BUDDY_MAN_SET_PRESENCE,
        &[manager, first, second, 0, 0, 0],
    )?;
    Ok(())
}

/// `NetFEState` slot 26 (0x1a89b0): while a net popup mode is set and the message is not one
/// of the pass-through kinds (0x31, 0x33, 0x4d, 0x4e), a message arriving with the lobby
/// not live is destroyed (virtual deleting destructor) and the disconnected popup is shown;
/// returns the message, or 0 when it was consumed.
pub fn net_fe_state_v26(c: &mut Cpu, this: u64, message: u64) -> Res<u64> {
    let mode = c.lw(field(this, 0x6a8));
    let kind = c.lw(field(message, 0xc));
    if mode == 0 || kind == 0x31 || kind == 0x33 || kind == 0x4d || kind == 0x4e {
        return Ok(message);
    }
    let lobby = c.lw(global(c, LOBBY_MANAGER_GP));
    let live = c.lw(lobby as u32);
    if live != 0 {
        return Ok(message);
    }
    if message != 0 {
        p1_virtual(c, message, 8, 8, &[3])?;
    }
    call(c, NET_FE_STATE_SHOW_DISCONNECTED_POPUP, &[this])?;
    Ok(0)
}

/// `NetFEState::GotoNextState(this, state)` (0x1a8a40): the innermost child state asks
/// (slot 26) for the next state; when it names one the autosave-style frame label is played
/// and the state manager switches to it, closing popups. Returns 1 when it switched.
pub fn net_fe_state_goto_next_state(c: &mut Cpu, this: u64, request: u64) -> Res<u64> {
    let mut state = this;
    loop {
        let child = c.lw(field(state, UISTATE_CHILD));
        if child == 0 {
            break;
        }
        state = child;
    }
    let next = p1_virtual(c, state, NETFE_VTABLE, UI_SLOT_V26, &[request])?;
    if next == 0 {
        return Ok(0);
    }
    p1_play_frame(c, state, NETFE_FRAME_LABEL)?;
    let engine = c.lw(field(state, UISTATE_ENGINE));
    call(
        c,
        UI_STATE_MGR_SWITCH_STATE_CLOSE_POPUPS,
        &[sx(field(engine, 0x18)), next],
    )?;
    Ok(1)
}

/// `NetFEState::QueueNetEvent(this, event)` (0x1a8ae8): the event's own item (slot 2 of its
/// table at `+4`) is appended to the net event queue in a new node.
pub fn net_fe_state_queue_net_event(c: &mut Cpu, this: u64, event: u64) -> Flow {
    if event == 0 {
        return Ok(());
    }
    let item = p1_virtual(c, event, 4, 0x10, &[])?;
    if item == 0 {
        return Ok(());
    }
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    let node = call(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, u64::from(NETFE_NODE_TAG), 0x2000_0000, 0],
    )?;
    let payload = field(node, 8);
    if payload != 0 {
        c.sw(payload, item);
    }
    c.sw(node as u32, sentinel);
    let last = c.lw(field(sentinel, 4));
    c.sw(field(node, 4), last);
    let last = c.lw(field(sentinel, 4));
    c.sw(last as u32, node);
    c.sw(field(sentinel, 4), node);
    Ok(())
}

/// Play a front-end sound through the audio system singleton.
fn p1_play_fe_sound(c: &mut Cpu, sound: u64) -> Flow {
    let audio = call(c, SSX_AUDIO_SYSTEM_GET_INSTANCE, &[])?;
    call(c, SSX_AUDIO_SYSTEM_PLAY_FE_SOUND, &[audio, sound])?;
    Ok(())
}

/// `NetFEState::OnNetEvent(this, message, param)` (0x1a8b88): net messages `0xc8..0x117`
/// are deferred until the state is ready (slot 30), then handed to slot 31 and the queued
/// events are drained; anything else goes straight to slot 31. Returns 1 when a deferred
/// message was handled, 0 otherwise.
pub fn net_fe_state_on_net_event(c: &mut Cpu, this: u64, message: u64, param: u64) -> Res<u64> {
    if (message as u32).wrapping_sub(0xc8) >= 0x4f {
        p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V31, &[message, param])?;
        return Ok(0);
    }
    let relative = (message as u32).wrapping_sub(0x115);
    if relative < 2 || c.lw(field(this, NETFE_DEFERRED)) != 0 {
        if message == 0x115 {
            let manager = c.lw(global(c, BUDDY_MANAGER_GP));
            if manager != 0 {
                call(c, BUDDY_MAN_CLEAR_LOGIN, &[manager])?;
                let manager = c.lw(global(c, BUDDY_MANAGER_GP));
                call(c, BUDDY_MAN_DISCONNECT, &[manager])?;
            }
        }
        let ready = p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V30, &[])?;
        if ready == 0 {
            c.sw(field(this, NETFE_DEFERRED), 1);
        } else if relative < 2 {
            let (target_this, target) = virtual_target(c, this, NETFE_VTABLE, UI_SLOT_V31);
            let id = c.lw(param as u32);
            call(c, target, &[target_this, id, param])?;
            c.sw(field(this, NETFE_DEFERRED), 0);
        } else {
            p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V31, &[0x115, 0])?;
            c.sw(field(this, NETFE_DEFERRED), 0);
        }
        return Ok(1);
    }
    if message != 0x114 {
        call(c, NET_FE_STATE_QUEUE_NET_EVENT, &[this, param])?;
    }
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    let first = c.lw(sentinel as u32);
    if first == sentinel {
        return Ok(0);
    }
    let ready = p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V30, &[])?;
    if ready == 0 {
        return Ok(0);
    }
    if c.lw(field(this, UISTATE_FLAGS)) & 6 != 0 {
        let owner = c.lw(field(this, NETFE_OWNER));
        if owner != 0 && field(owner, 0xbc) != 0 && c.lw(field(owner, 0x170)) != 0 {
            return Ok(0);
        }
    }
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    let first = c.lw(sentinel as u32);
    if first == sentinel {
        return Ok(0);
    }
    loop {
        let sentinel = c.lw(field(this, NETFE_QUEUE));
        let node = c.lw(sentinel as u32);
        let payload = c.lw(field(node, 8));
        let before = c.lw(field(node, 4));
        let after = c.lw(node as u32);
        c.sw(before as u32, after);
        c.sw(field(after, 4), before);
        call(c, _BUILTIN_DELETE, &[node])?;
        let (target_this, target) = virtual_target(c, this, NETFE_VTABLE, UI_SLOT_V31);
        let id = c.lw(payload as u32);
        call(c, target, &[target_this, id, payload])?;
        let event = c.lw(payload as u32);
        match event as u32 {
            0xec => {
                p1_play_fe_sound(c, 7)?;
                p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V27, &[])?;
            }
            0xed | 0xef | 0xf1 | 0x112 | 0x113 => {
                p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V27, &[])?;
            }
            0x109 => {
                p1_play_fe_sound(c, 8)?;
                p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V27, &[])?;
            }
            _ => {}
        }
        if payload != 0 {
            p1_virtual(c, payload, 4, 8, &[3])?;
        }
        let sentinel = c.lw(field(this, NETFE_QUEUE));
        let next = c.lw(sentinel as u32);
        if next == sentinel {
            return Ok(0);
        }
    }
}

/// `NetFEState::HandleNetEvent(this, message, param)` (0x1a8e40): the net messages `0xdc..0x116`
/// that open states or popups; `0x102` shows the error popup (or the timeout handler for a
/// `time` event). Always answers 0.
pub fn net_fe_state_handle_net_event(c: &mut Cpu, this: u64, message: u64, param: u64) -> Res<u64> {
    if (message as u32).wrapping_sub(0xdc) >= 0x3b {
        return Ok(0);
    }
    match message as u32 {
        0x115 | 0x116 => {
            call(c, NET_FE_STATE_SHOW_DISCONNECTED_POPUP, &[this])?;
        }
        0xdc => {
            let lobby = c.lw(global(c, LOBBY_MANAGER_GP));
            let kicked = call(c, LOBBY_MAN_GET_KICK_REASON, &[lobby])?;
            if kicked == 0 {
                let menu = call(
                    c,
                    EA_MEM_ALLOC_NAMED,
                    &[0xb84, u64::from(NETFE_LOBBY_MENU_TAG), 0, 0],
                )?;
                let engine = c.lw(field(this, UISTATE_ENGINE));
                let state = call(c, C_FE_STATE_LOBBY_MENU_CTOR, &[menu, engine])?;
                call(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, state])?;
            }
        }
        0xef => {
            let menu = call(
                c,
                EA_MEM_ALLOC_NAMED,
                &[0x6d0, u64::from(NETFE_MAIN_MENU_TAG), 0, 0],
            )?;
            let engine = c.lw(field(this, UISTATE_ENGINE));
            let state = call(c, C_FE_STATE_ONLINE_MAIN_MENU_CTOR, &[menu, engine])?;
            call(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, state])?;
        }
        0x102 => {
            let name = c.lw(field(param, 8));
            if name == 0x7469_6d65 {
                call(c, NET_FE_STATE_ON_NET_TIMEOUT, &[this])?;
            } else {
                // The popup variable the old body lent to `ShowNetErrorPopup` is an owned
                // result: the value core answers the popup (the first getter answer is dead:
                // the old body overwrote it through the out-word). The old body read it back
                // from the word, so the whole register is the sign-extended low word.
                call(c, NET_FE_STATE_GET_POPUP, &[this])?;
                let popup = net_fe_state_show_net_error_popup_value(c, this, this, param, None)?;
                call(c, NET_FE_STATE_SHOW_POPUP, &[this, sx(popup as u32)])?;
            }
        }
        0xdd | 0xde | 0xe0 | 0xe1 => {
            let child = c.lw(field(this, UISTATE_CHILD));
            if child != 0 {
                p1_virtual(c, child, 8, UI_SLOT_V24, &[message, param])?;
            }
        }
        _ => {}
    }
    Ok(0)
}

/// `NetFEState::OnNetTimeout(this)` (0x1a8f98): the timeout popup, then the buddy session is
/// brought up, disconnected, the lobby disconnected and the net connections dropped.
pub fn net_fe_state_on_net_timeout(c: &mut Cpu, this: u64) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    c.sw(field(popup, 0xbc), 1);
    let confirm = sx(field(popup, 0xbc));
    let title = hash(c, NETFE_POPUP_TITLE)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[confirm, 0, title],
    )?;
    let text = hash(c, NETFE_TIMEOUT_TEXT)?;
    c.sw(field(popup, 0x150), 0x83e);
    c.sw(field(popup, 0xc4), text);
    c.sw(field(popup, 0xc0), 3);
    c.sw(field(popup, 0x14c), 6);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    p1_ensure_buddy_session(c)?;
    let manager = c.lw(global(c, BUDDY_MANAGER_GP));
    call(c, BUDDY_MAN_DISCONNECT, &[manager])?;
    let lobby = c.lw(global(c, LOBBY_MANAGER_GP));
    call(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
    let connections = call(c, NET_GET_CONN_MANAGER, &[])?;
    call(c, NET_DISCONNECT_ALL, &[connections, 0])?;
    Ok(())
}

/// `NetFEState::CreateKeyboardPopup(this, kind, owner, ime_flags, max_length)` (0x1a91b0).
pub fn net_fe_state_create_keyboard_popup(
    c: &mut Cpu,
    this: u64,
    kind: u64,
    owner: u64,
    ime_flags: u64,
    max_length: u64,
) -> Flow {
    let memory = call(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0x444, u64::from(NETFE_KEYBOARD_TAG), 0x100, 0],
    )?;
    let engine = c.lw(field(this, UISTATE_ENGINE));
    let popup = call(
        c,
        C_KEYBOARD_POPUP_CTOR,
        &[memory, engine, this, owner, 0xf],
    )?;
    let screen = c.lw(field(this, UISTATE_SCREEN));
    c.sw(field(this, NETFE_KEYBOARD), popup);
    let holder = c.lw(field(screen, 0xd0));
    let list = c.lw(field(holder, 0x10));
    call(c, UI_STATE_MGR_PUSH_POPUP, &[sx(field(list, 0x18)), popup])?;
    let keyboard = c.lw(field(this, NETFE_KEYBOARD));
    c.sw(field(keyboard, 0x18), ime_flags);
    let keyboard = c.lw(field(this, NETFE_KEYBOARD));
    call(c, C_KEYBOARD_POPUP_SET_MAX_LENGTH, &[keyboard, max_length])?;
    c.sw(field(this, NETFE_KEYBOARD_KIND), kind);
    Ok(())
}

/// What `NetFEState::OpenKeyboard*` is asked for: the keyboard popup's kind, owner, IME flags and
/// maximum length, the static label (a C string, wide string or text id) and the initial text.
pub struct KeyboardRequest {
    pub kind: u64,
    pub static_text: u64,
    pub initial_text: u64,
    pub owner: u64,
    pub ime_flags: u64,
    pub max_length: u64,
}

/// Open the keyboard popup, then set its static text with `set_static` and its initial text.
fn p1_open_keyboard(c: &mut Cpu, this: u64, set_static: u32, request: &KeyboardRequest) -> Flow {
    call(
        c,
        NET_FE_STATE_CREATE_KEYBOARD_POPUP,
        &[
            this,
            request.kind,
            request.owner,
            request.ime_flags,
            request.max_length,
        ],
    )?;
    let keyboard = c.lw(field(this, NETFE_KEYBOARD));
    call(c, set_static, &[keyboard, request.static_text])?;
    let keyboard = c.lw(field(this, NETFE_KEYBOARD));
    call(
        c,
        C_KEYBOARD_POPUP_SET_TEXT,
        &[keyboard, request.initial_text],
    )?;
    Ok(())
}

/// `NetFEState::OpenKeyboard` (0x1a9090): the static text is a C string.
pub fn net_fe_state_open_keyboard_str(c: &mut Cpu, this: u64, request: &KeyboardRequest) -> Flow {
    p1_open_keyboard(c, this, C_KEYBOARD_POPUP_SET_STATIC_TEXT, request)
}

/// `NetFEState::OpenKeyboard` (0x1a90f0): the static text is a wide string.
pub fn net_fe_state_open_keyboard_wstr(c: &mut Cpu, this: u64, request: &KeyboardRequest) -> Flow {
    p1_open_keyboard(c, this, C_KEYBOARD_POPUP_SET_STATIC_WIDE_TEXT, request)
}

/// `NetFEState::OpenKeyboard` (0x1a9150): the static text is a text id.
pub fn net_fe_state_open_keyboard_text_id(
    c: &mut Cpu,
    this: u64,
    request: &KeyboardRequest,
) -> Flow {
    p1_open_keyboard(c, this, C_KEYBOARD_POPUP_SET_STATIC_TEXT_ID, request)
}

// ---- cFEStateAuthDNASError ----

/// The `cFEStateAuthDNASError` vtable.
const DNAS_VTABLE: u32 = 0x0046_88e0;
/// Three text ids (`+0x6d0`, `+0x6d4`, `+0x6d8`) and the widgets that show them
/// (text 1 in widget 1 at `+0x6dc`, text 0 in widget 0 at `+0x6e0`, text 2 in widget 2 at `+0x6e4`).
const DNAS_TEXT_0: u32 = 0x6d0;
const DNAS_TEXT_1: u32 = 0x6d4;
const DNAS_TEXT_2: u32 = 0x6d8;
const DNAS_WIDGET_1: u32 = 0x6dc;
const DNAS_WIDGET_0: u32 = 0x6e0;
const DNAS_WIDGET_2: u32 = 0x6e4;
const DNAS_SCREEN_NAME: u32 = 0x0046_42b0;
const DNAS_NAME_1: u32 = 0x004a_1ba8;
const DNAS_NAME_2: u32 = 0x004a_1bb0;
const DNAS_NAME_3: u32 = 0x004a_1bb8;
const DNAS_NAME_ICON: u32 = 0x0046_4250;
const DNAS_NAME_HIDE: u32 = 0x0046_42c0;
const DNAS_LABEL_EMPTY: u32 = 0x004a_1bc0;
const DNAS_LABEL_TEXT: u32 = 0x004a_1bc8;
const DNAS_LABEL_OPEN: u32 = 0x0046_42d0;

/// `cFEStateAuthDNASError::cFEStateAuthDNASError(this, engine, parent, text_0, text_1, text_2)`
/// (0x1b6ab8). Returns `this`.
pub fn c_fe_state_auth_dnas_error_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    parent: u64,
    text_0: u64,
    text_1: u64,
    text_2: u64,
) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, engine, parent])?;
    c.sw(field(this, DNAS_TEXT_0), text_0);
    c.sw(field(this, DNAS_TEXT_1), text_1);
    c.sw(field(this, DNAS_TEXT_2), text_2);
    c.sw(field(this, NETFE_VTABLE), u64::from(DNAS_VTABLE));
    c.sw(field(this, 0xc), 0x45);
    Ok(this)
}

/// `cFEStateAuthDNASError::~cFEStateAuthDNASError(this, flags)` (0x1b6b28).
pub fn cfe_state_auth_dnas_error_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, NETFE_VTABLE), u64::from(DNAS_VTABLE));
    call(c, NET_FE_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEStateAuthDNASError::Init(this)` (0x1b6b50): create the screen and play its first frame.
pub fn cfe_state_auth_dnas_error_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, UISTATE_ENGINE));
    let name = hash(c, DNAS_SCREEN_NAME)?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    c.sw(field(this, UISTATE_SCREEN), screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    Ok(())
}

/// `cFEStateAuthDNASError::OnWidgetCreated(this, widget)` (0x1b6bb8): remember the three text
/// widgets by name; show the icon widget and flag the hidden one.
pub fn c_fe_state_auth_dnas_error_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let name = c.lw(field(widget, 0x38));
    let expected = hash(c, DNAS_NAME_1)?;
    if name == expected {
        c.sw(field(this, DNAS_WIDGET_1), widget);
        return Ok(());
    }
    let name = c.lw(field(widget, 0x38));
    let expected = hash(c, DNAS_NAME_2)?;
    if name == expected {
        c.sw(field(this, DNAS_WIDGET_0), widget);
        return Ok(());
    }
    let name = c.lw(field(widget, 0x38));
    let expected = hash(c, DNAS_NAME_3)?;
    if name == expected {
        c.sw(field(this, DNAS_WIDGET_2), widget);
        return Ok(());
    }
    let name = c.lw(field(widget, 0x38));
    let expected = hash(c, DNAS_NAME_ICON)?;
    if name == expected {
        p1_virtual(c, widget, 8, UI_SLOT_V9, &[1])?;
        return Ok(());
    }
    let name = c.lw(field(widget, 0x38));
    let expected = hash(c, DNAS_NAME_HIDE)?;
    if name == expected {
        let flags = c.lw(field(widget, 0x90));
        c.sw(field(widget, 0x90), flags | 8);
    }
    Ok(())
}

/// Show a text widget (`widget`, a `cUIText`) with `text`, or hide it when the string is empty.
fn p1_show_text(c: &mut Cpu, this: u64, text_field: u32, widget_field: u32) -> Flow {
    let length = {
        let text = c.lw(field(this, text_field));
        call(c, U_STR_LEN_2, &[text])?
    };
    if length != 0 {
        let widget = c.lw(field(this, widget_field));
        let text = c.lw(field(this, text_field));
        call(c, UI_TEXT_SET_WRAPPED_WIDE_STRING, &[widget, text])?;
    } else {
        let widget = c.lw(field(this, widget_field));
        p1_virtual(c, widget, 8, UI_SLOT_V9, &[0])?;
    }
    Ok(())
}

/// `cFEStateAuthDNASError::TransitionIn(this, entering)` (0x1b6c98): fill the three text
/// widgets (hiding the empty ones) and play the frame labels. Answers 1.
pub fn cfe_state_auth_dnas_error_transition_in(c: &mut Cpu, this: u64, entering: u64) -> Res<u64> {
    if entering == 0 {
        return Ok(1);
    }
    let length = {
        let text = c.lw(field(this, DNAS_TEXT_1));
        call(c, U_STR_LEN_2, &[text])?
    };
    if length == 0 {
        p1_play_frame(c, this, DNAS_LABEL_EMPTY)?;
        let widget = c.lw(field(this, DNAS_WIDGET_1));
        p1_virtual(c, widget, 8, UI_SLOT_V9, &[0])?;
    } else {
        p1_play_frame(c, this, DNAS_LABEL_TEXT)?;
        let widget = c.lw(field(this, DNAS_WIDGET_1));
        let text = c.lw(field(this, DNAS_TEXT_1));
        call(c, UI_TEXT_SET_WRAPPED_WIDE_STRING, &[widget, text])?;
    }
    p1_show_text(c, this, DNAS_TEXT_0, DNAS_WIDGET_0)?;
    p1_show_text(c, this, DNAS_TEXT_2, DNAS_WIDGET_2)?;
    p1_play_frame(c, this, DNAS_LABEL_OPEN)?;
    Ok(1)
}

/// `cFEStateAuthDNASError` slot 24 (0x1b6e10): forwarded to the child state.
pub fn c_fe_state_auth_dnas_error_v24(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Res<u64> {
    let child = c.lw(field(this, UISTATE_CHILD));
    p1_virtual(c, child, 8, UI_SLOT_V24, &[a1, a2])
}

/// `cFEStateAuthDNASError::OnWidgetAction(this, widget, action)` (0x1b6e40): actions 5 and 6
/// are forwarded to the child's popup-event slot with `0xf`, 7 and 8 are ignored, the rest
/// goes to the base handler.
pub fn c_fe_state_auth_dnas_error_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> Flow {
    if (5..7).contains(&action) {
        let child = c.lw(field(this, UISTATE_CHILD));
        p1_virtual(c, child, 8, UI_SLOT_V17, &[this, 0xf])?;
    } else if !(7..9).contains(&action) {
        call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
    }
    Ok(())
}

/// `cFEStateAuthDNASError::OnWidgetNotify` (0x1b6ea8): `0x101` for keys below 8 and from 10 on,
/// `0x100` for 8 and 9.
pub fn fe_state_auth_dnas_error_on_widget_notify(key: u64) -> u64 {
    if (8..10).contains(&key) { 0x100 } else { 0x101 }
}

/// The keyboard request of a register-level `OpenKeyboard*` call: `a1` kind, `a2` static text,
/// `a3` initial text, then the owner, IME flags and maximum length in `t0`..`t2`.
fn p1_keyboard_request(a: [u64; 8]) -> KeyboardRequest {
    KeyboardRequest {
        kind: a[1],
        static_text: a[2],
        initial_text: a[3],
        owner: a[4],
        ime_flags: a[5],
        max_length: a[6],
    }
}

// CANDIDATE 0x001a85d0 net_fe_state_base_dtor_a NetFEState_dtor
adapter_void!(
    net_fe_state_base_dtor_a | c,
    a | net_fe_state_base_dtor(c, a[0], a[1])
);
// CANDIDATE 0x001a8770 net_fe_state_update_a NetFEState_Update
adapter_ret!(net_fe_state_update_a | c, a | net_fe_state_update(c, a[0]));
// CANDIDATE 0x001a87d0 net_fe_state_on_activate_a NetFEState_OnActivate
adapter_void!(
    net_fe_state_on_activate_a | c,
    a | net_fe_state_on_activate(c, a[0], a[1])
);
// CANDIDATE 0x001a8830 net_fe_state_v32_a NetFEState_v32
adapter_void!(net_fe_state_v32_a | c, a | net_fe_state_v32(c, a[0]));
// CANDIDATE 0x001a89b0 net_fe_state_v26_a NetFEState_v26
adapter_ret!(net_fe_state_v26_a | c, a | net_fe_state_v26(c, a[0], a[1]));
// CANDIDATE 0x001a8a40 net_fe_state_goto_next_state_a NetFEState_GotoNextState
adapter_ret!(
    net_fe_state_goto_next_state_a | c,
    a | net_fe_state_goto_next_state(c, a[0], a[1])
);
// CANDIDATE 0x001a8ae8 net_fe_state_queue_net_event_a NetFEState_QueueNetEvent
adapter_void!(
    net_fe_state_queue_net_event_a | c,
    a | net_fe_state_queue_net_event(c, a[0], a[1])
);
// CANDIDATE 0x001a8b88 net_fe_state_on_net_event_a NetFEState_OnNetEvent
adapter_ret!(
    net_fe_state_on_net_event_a | c,
    a | net_fe_state_on_net_event(c, a[0], a[1], a[2])
);
adapter_ret!(
    net_fe_state_handle_net_event_a | c,
    a | net_fe_state_handle_net_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a8f98 net_fe_state_on_net_timeout_a NetFEState_OnNetTimeout
adapter_void!(
    net_fe_state_on_net_timeout_a | c,
    a | net_fe_state_on_net_timeout(c, a[0])
);
// CANDIDATE 0x001a9090 net_fe_state_open_keyboard_str_a NetFEState_OpenKeyboardStr
adapter_void!(
    net_fe_state_open_keyboard_str_a | c,
    a | net_fe_state_open_keyboard_str(c, a[0], &p1_keyboard_request(a))
);
// CANDIDATE 0x001a90f0 net_fe_state_open_keyboard_wstr_a NetFEState_OpenKeyboardWStr
adapter_void!(
    net_fe_state_open_keyboard_wstr_a | c,
    a | net_fe_state_open_keyboard_wstr(c, a[0], &p1_keyboard_request(a))
);
// CANDIDATE 0x001a9150 net_fe_state_open_keyboard_text_id_a NetFEState_OpenKeyboardTextId
adapter_void!(
    net_fe_state_open_keyboard_text_id_a | c,
    a | net_fe_state_open_keyboard_text_id(c, a[0], &p1_keyboard_request(a))
);
// CANDIDATE 0x001a91b0 net_fe_state_create_keyboard_popup_a NetFEState_CreateKeyboardPopup
adapter_void!(
    net_fe_state_create_keyboard_popup_a | c,
    a | net_fe_state_create_keyboard_popup(c, a[0], a[1], a[2], a[3], a[4])
);
// CANDIDATE 0x001b6ab8 c_fe_state_auth_dnas_error_ctor_a cFEStateAuthDNASError_ctor
adapter_ret!(
    c_fe_state_auth_dnas_error_ctor_a | c,
    a | c_fe_state_auth_dnas_error_ctor(c, a[0], a[1], a[2], a[3], a[4], a[5])
);
// CANDIDATE 0x001b6b28 cfe_state_auth_dnas_error_dtor_a cFEStateAuthDNASError_dtor
adapter_void!(
    cfe_state_auth_dnas_error_dtor_a | c,
    a | cfe_state_auth_dnas_error_dtor(c, a[0], a[1])
);
// CANDIDATE 0x001b6b50 cfe_state_auth_dnas_error_init_a cFEStateAuthDNASError_Init
adapter_void!(
    cfe_state_auth_dnas_error_init_a | c,
    a | cfe_state_auth_dnas_error_init(c, a[0])
);
// CANDIDATE 0x001b6bb8 c_fe_state_auth_dnas_error_on_widget_created_a cFEStateAuthDNASError_OnWidgetCreated
adapter_void!(
    c_fe_state_auth_dnas_error_on_widget_created_a | c,
    a | c_fe_state_auth_dnas_error_on_widget_created(c, a[0], a[1])
);
// CANDIDATE 0x001b6c98 cfe_state_auth_dnas_error_transition_in_a cFEStateAuthDNASError_TransitionIn
adapter_ret!(
    cfe_state_auth_dnas_error_transition_in_a | c,
    a | cfe_state_auth_dnas_error_transition_in(c, a[0], a[1])
);
// CANDIDATE 0x001b6e10 c_fe_state_auth_dnas_error_v24_a cFEStateAuthDNASError_v24
adapter_ret!(
    c_fe_state_auth_dnas_error_v24_a | c,
    a | c_fe_state_auth_dnas_error_v24(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001b6e40 c_fe_state_auth_dnas_error_on_widget_action_a cFEStateAuthDNASError_OnWidgetAction
adapter_void!(
    c_fe_state_auth_dnas_error_on_widget_action_a | c,
    a | c_fe_state_auth_dnas_error_on_widget_action(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001b6ea8 fe_state_auth_dnas_error_on_widget_notify_a cFEStateAuthDNASError_OnWidgetNotify
adapter_leaf_ret!(
    fe_state_auth_dnas_error_on_widget_notify_a | _c,
    a | fe_state_auth_dnas_error_on_widget_notify(a[2])
);

// ---- NetFEState popup event handlers, popup builders and list helpers (part 2) ----

const STR_HASH: u32 = 0x0031_7670;
/// The UI engine the state was created with; its `+0x18` is the UI state manager.
const NETFE_ENGINE: u32 = 0x10;
/// Offset of the UI state manager inside the engine.
const ENGINE_STATE_MANAGER: u32 = 0x18;
/// The state's screen (`cUIScreen`), searched for named objects.
const NETFE_SCREEN: u32 = 0x40;
/// The owner state (a `cUIState` the popups report to).
const NETFE_STATE_OWNER: u32 = 0x20;
/// The keyboard popup child (events from it go to `OnKeyboardPopupEvent`).
/// The shared confirmation popup (`GetPopup` makes it on first use).
const NETFE_POPUP: u32 = 0x6a0;
/// Clock stamps `UpdateMessageHints` blinks its hints from (buddy messages / challenges).
const NETFE_MESSAGE_STAMP: u32 = 0x50;
const NETFE_CHALLENGE_STAMP: u32 = 0x54;
/// Set while a disconnected popup is already being shown.
const NETFE_DISCONNECT_SHOWN: u32 = 0x6ac;
/// Text of a masked password (`MakePasswordMask` fills it).
const NETFE_PASSWORD_TEXT: u32 = 0x5c;
/// Virtual slot 32 of a state's vtable (`{delta, fn}` at `0x100`).
const STATE_SLOT_V32: u32 = 0x100;
/// Virtual slot 17 of the owner's vtable (`{delta, fn}` at `0x88`).
const STATE_SLOT_OWNER_NOTIFY: u32 = 0x88;
/// `setVisible(bool)` slot of a UI object (`{delta, fn}` at `0x48`).
const UI_SLOT_SET_VISIBLE: u32 = 0x48;
/// Flags word of a UI list box (bit 0 cleared, bit 7 set when filled).
const UI_LIST_FLAGS: u32 = 0x14;
/// Flags word of a UI state (`0x80` is set on the state a disconnect popup replaces).
const UI_STATE_FLAGS: u32 = 0x1c;
/// Id of a popup child (`+0x18`): which popup kind sent the event.
const UI_CHILD_ID: u32 = 0x18;
/// Fields of the shared confirmation popup (`cFEPopupConfirm`).
const POPUP_CONFIG: u32 = 0xbc;
const POPUP_TEXT_MODE: u32 = 0xc0;
const POPUP_TEXT_ID: u32 = 0xc4;
const POPUP_BODY_KIND: u32 = 0x14c;
const POPUP_BODY_TEXT: u32 = 0x150;
const POPUP_FIELD_164: u32 = 0x164;
const POPUP_FIELD_170: u32 = 0x170;
const POPUP_FIELD_178: u32 = 0x178;

/// `NetFEState::OnChildEventDefault(this, sender, kind)` (0x1a93d0), the shared tail of the popup
/// handlers: kinds 15..18 and 20 close the top states, 22 forgets the shared popup when it is the
/// sender, others are ignored (the jump table at 0x461c80, indexed by `kind - 15`).
pub fn net_fe_state_on_child_event_default(c: &mut Cpu, this: u64, sender: u64, kind: u64) -> Flow {
    match (kind as u32).wrapping_sub(0xf) {
        0 | 1 | 2 | 3 | 5 => {
            let engine = c.lw(field(this, NETFE_ENGINE));
            call(
                c,
                UI_STATE_MGR_CLOSE_TOP_STATES,
                &[sx(field(engine, ENGINE_STATE_MANAGER)), 1],
            )?;
        }
        7 if sender == c.lw(field(this, NETFE_POPUP)) => {
            c.sw(field(this, NETFE_POPUP), 0);
        }
        _ => {}
    }
    Ok(())
}

/// The shared tail call of the handlers below.
fn p2_child_default(c: &mut Cpu, this: u64, sender: u64, kind: u64) -> Flow {
    call(
        c,
        NET_FE_STATE_ON_CHILD_EVENT_DEFAULT,
        &[this, sender, kind],
    )?;
    Ok(())
}

/// Make a new state: allocate `size` bytes named `tag`, construct it with `ctor(object,
/// engine)` and switch to it (`NetFEState::GotoNextState`).
fn p2_enter_new_state(c: &mut Cpu, this: u64, ctor: u32, size: u64, tag: u32, flags: u64) -> Flow {
    let object = call(c, EA_MEM_ALLOC_NAMED, &[size, u64::from(tag), flags, 0])?;
    let engine = c.lw(field(this, NETFE_ENGINE));
    let state = call(c, ctor, &[object, engine])?;
    call(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, state])?;
    Ok(())
}

/// `NetFEState::OnMessengerPopupEvent(this, sender, kind)` (0x1a9268): closing the messenger
/// popup (15) goes on to the online character select state.
pub fn net_fe_state_on_messenger_popup_event(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    if kind != 0xf {
        return p2_child_default(c, this, sender, kind);
    }
    p2_child_default(c, this, sender, 0xf)?;
    p2_enter_new_state(
        c,
        this,
        C_FE_STATE_ONLINE_CHARACTER_SELECT_CTOR,
        0x6e4,
        0x0046_1c60,
        0x100,
    )
}

/// `NetFEState::OnChallengePopupEvent(this, sender, kind)` (0x1a92d8): accepting (21) and closing
/// (15) record the answer at `+0x6bc`; 22 asks the state (slot 32) and, without an answer,
/// notifies the owner (its slot 17) before the default handling.
pub fn net_fe_state_on_challenge_popup_event(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    match kind {
        0x15 => {
            c.sw(field(this, 0x6bc), 2);
            p2_child_default(c, this, sender, 0x15)
        }
        0xf => {
            c.sw(field(this, 0x6bc), 0);
            p2_child_default(c, this, sender, 0xf)
        }
        0x16 => {
            let (state, target) = virtual_target(c, this, NETFE_VTABLE, STATE_SLOT_V32);
            call(c, target, &[state, sender, kind])?;
            if c.lw(field(this, 0x6bc)) == 0 {
                let owner = c.lw(field(this, NETFE_STATE_OWNER));
                let (notify, target) =
                    virtual_target(c, owner, NETFE_VTABLE, STATE_SLOT_OWNER_NOTIFY);
                call(c, target, &[notify, this, 0xf, owner])?;
            }
            p2_child_default(c, this, sender, 0x16)
        }
        _ => p2_child_default(c, this, sender, kind),
    }
}

/// `NetFEState::OnMemCardLoginPopupEvent(this, sender, kind)` (0x1a9438): 22 asks the state
/// (slot 32), then moves on to the login state before the default handling.
pub fn net_fe_state_on_mem_card_login_popup_event(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    if kind != 0x16 {
        return p2_child_default(c, this, sender, kind);
    }
    let (state, target) = virtual_target(c, this, NETFE_VTABLE, STATE_SLOT_V32);
    call(c, target, &[state, sender, kind])?;
    p2_enter_new_state(c, this, C_FE_STATE_LOGIN_CTOR, 0x6d4, 0x0046_1ca0, 0)?;
    p2_child_default(c, this, sender, 0x16)
}

/// `NetFEState::OnKeyboardPopupEvent(this, sender, kind)` (0x1a94e0): 22 asks the state (slot
/// 32) and forgets the keyboard popup before the default handling.
pub fn net_fe_state_on_keyboard_popup_event(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    if kind != 0x16 {
        return p2_child_default(c, this, sender, kind);
    }
    let (state, target) = virtual_target(c, this, NETFE_VTABLE, STATE_SLOT_V32);
    call(c, target, &[state, sender, kind])?;
    c.sw(field(this, NETFE_KEYBOARD), 0);
    p2_child_default(c, this, sender, 0x16)
}

/// `NetFEState::OnSessionLostPopupEvent(this, sender, kind)` (0x1a9578): closing (15) or
/// dismissing (20) the popup goes to the chat room when the session was kicked and the online
/// guard (`gp + 0x1d98`) is clear, else to the online main menu.
pub fn net_fe_state_on_session_lost_popup_event(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    if kind != 0xf && kind != 0x14 {
        return p2_child_default(c, this, sender, kind);
    }
    p2_child_default(c, this, sender, kind)?;
    let lobby = c.lw(global(c, -0xc8));
    let kick_reason = call(c, LOBBY_MAN_GET_KICK_REASON, &[lobby])?;
    let blocked = c.lw(global(c, 0x1d98));
    if kick_reason != 0 && blocked == 0 {
        p2_enter_new_state(c, this, C_FE_STATE_CHAT_ROOM_CTOR, 0x73c, 0x0045_ff10, 0)
    } else {
        p2_enter_new_state(
            c,
            this,
            C_FE_STATE_ONLINE_MAIN_MENU_CTOR,
            0x6d0,
            0x0045_ff28,
            0,
        )
    }
}

/// `NetFEState::OnChildEventIgnoreClose(this, sender, kind)` (0x1a9638): the default handling
/// except for closing (15) and dismissing (20).
pub fn net_fe_state_on_child_event_ignore_close(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    if kind != 0xf && kind != 0x14 {
        p2_child_default(c, this, sender, kind)?;
    }
    Ok(())
}

/// Replace the current popups by a new state: close the popups, mark the state beneath as
/// being left (`+0x58`), flag the active state `0x80`, make the new state and clear the
/// disconnect marker (the shared body of the disconnect / interrupt handlers).
fn p2_replace_after_disconnect(c: &mut Cpu, this: u64, ctor: u32, size: u64, tag: u32) -> Flow {
    let engine = c.lw(field(this, NETFE_ENGINE));
    call(
        c,
        UI_STATE_MGR_CLOSE_ALL_POPUPS,
        &[sx(field(engine, ENGINE_STATE_MANAGER))],
    )?;
    let engine = c.lw(field(this, NETFE_ENGINE));
    c.sw(field(this, 0x58), 1);
    let active = call(
        c,
        UI_STATE_MGR_GET_ACTIVE_STATE,
        &[sx(field(engine, ENGINE_STATE_MANAGER))],
    )?;
    let flags = c.lw(field(active, UI_STATE_FLAGS));
    c.sw(field(active, UI_STATE_FLAGS), flags | 0x80);
    p2_enter_new_state(c, this, ctor, size, tag, 0)?;
    c.sw(field(this, NETFE_DISCONNECT_SHOWN), 0);
    Ok(())
}

/// `NetFEState::OnDisconnectedPopupEvent(this, sender, kind)` (0x1a9668): closing (15) or
/// dismissing (20) leaves for the login state.
pub fn net_fe_state_on_disconnected_popup_event(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    if kind != 0xf && kind != 0x14 {
        return p2_child_default(c, this, sender, kind);
    }
    p2_child_default(c, this, sender, kind)?;
    p2_replace_after_disconnect(c, this, C_FE_STATE_LOGIN_CTOR, 0x6d4, 0x0046_1cd8)
}

/// `NetFEState::OnNetInterruptedPopupEvent(this, sender, kind)` (0x1a9710): closing (15) or
/// dismissing (20) leaves for the net config state.
pub fn net_fe_state_on_net_interrupted_popup_event(
    c: &mut Cpu,
    this: u64,
    sender: u64,
    kind: u64,
) -> Flow {
    if kind != 0xf && kind != 0x14 {
        return p2_child_default(c, this, sender, kind);
    }
    p2_child_default(c, this, sender, kind)?;
    p2_replace_after_disconnect(c, this, C_FE_STATE_NET_CONFIG_CTOR, 0x91c, 0x0046_0bf0)
}

/// `NetFEState::OnChildEvent(this, sender, kind)` (0x1a97b8): route the event of a popup child
/// by its id (`sender + 0x18`, 0x832..=0x83e; the jump table at 0x461cf0) to its handler.
pub fn net_fe_state_on_child_event(c: &mut Cpu, this: u64, sender: u64, kind: u64) -> Flow {
    if sender == c.lw(field(this, NETFE_KEYBOARD)) {
        call(
            c,
            NET_FE_STATE_ON_KEYBOARD_POPUP_EVENT,
            &[this, sender, kind],
        )?;
        return Ok(());
    }
    let id = c.lw(field(sender, UI_CHILD_ID)) as u32;
    let handler = match id.wrapping_sub(0x832) {
        0 => NET_FE_STATE_ON_MEM_CARD_LOGIN_POPUP_EVENT,
        1 => NET_FE_STATE_ON_MESSENGER_POPUP_EVENT,
        2 => NET_FE_STATE_ON_CHALLENGE_POPUP_EVENT,
        4 => NET_FE_STATE_ON_CHILD_EVENT_IGNORE_CLOSE,
        5 => NET_FE_STATE_ON_SESSION_LOST_POPUP_EVENT,
        11 => NET_FE_STATE_ON_DISCONNECTED_POPUP_EVENT,
        12 => NET_FE_STATE_ON_NET_INTERRUPTED_POPUP_EVENT,
        _ => NET_FE_STATE_ON_CHILD_EVENT_DEFAULT,
    };
    call(c, handler, &[this, sender, kind])?;
    Ok(())
}

/// `NetFEState::MakePasswordMask(this, text)` (0x1a98b8): `this + 0x5c` receives one `*` per
/// character of `text` (at most 63); an empty text becomes a single space.
pub fn net_fe_state_make_password_mask(c: &mut Cpu, this: u64, text: u64) -> Flow {
    let length = call(c, STRLEN, &[text])?;
    let stars = (length as i64).clamp(0, 63) as u32;
    for index in 0..stars {
        c.sb(field(this, NETFE_PASSWORD_TEXT).wrapping_add(index), 0x2a);
    }
    let end = if length != 0 {
        length
    } else {
        c.sb(field(this, NETFE_PASSWORD_TEXT), 0x20);
        1
    };
    c.sb(field(this, NETFE_PASSWORD_TEXT).wrapping_add(end as u32), 0);
    Ok(())
}

/// `NetFEState::ShowDisconnectedPopup(this)` (0x1a9930): once, close all popups and show the
/// disconnected confirmation (the wording depends on the connection manager's first word).
pub fn net_fe_state_show_disconnected_popup(c: &mut Cpu, this: u64) -> Flow {
    if c.lw(field(this, NETFE_DISCONNECT_SHOWN)) != 0 {
        return Ok(());
    }
    let engine = c.lw(field(this, NETFE_ENGINE));
    c.sw(field(this, NETFE_DISCONNECT_SHOWN), 1);
    call(
        c,
        UI_STATE_MGR_CLOSE_ALL_POPUPS,
        &[sx(field(engine, ENGINE_STATE_MANAGER))],
    )?;
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    c.sw(field(popup, POPUP_CONFIG), 1);
    let option_text = hash(c, 0x0046_1618)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[sx(field(popup, POPUP_CONFIG)), 0, option_text],
    )?;
    c.sw(field(popup, POPUP_FIELD_170), 1);
    c.sw(field(popup, POPUP_FIELD_164), 0);
    c.sw(field(popup, POPUP_BODY_KIND), 6);
    let connection = call(c, NET_GET_CONN_MANAGER, &[])?;
    let (body, text) = if c.lw(field(connection, 0)) != 0 {
        (0x83d, 0x0046_1d28)
    } else {
        (0x83e, 0x0046_1c40)
    };
    c.sw(field(popup, POPUP_BODY_TEXT), body);
    let body_text = hash(c, text)?;
    c.sw(field(popup, POPUP_TEXT_ID), body_text);
    c.sw(field(popup, POPUP_TEXT_MODE), 3);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// Fill a list box with two entries (the first selected unless `value` is non-zero) and show it:
/// the shared body of `FillYesNoList` / `FillOnOffList`.
fn p2_fill_toggle_list(c: &mut Cpu, list: u64, value: u64, first: u32, second: u32) -> Flow {
    let flags = c.lw(field(list, UI_LIST_FLAGS));
    c.sw(field(list, UI_LIST_FLAGS), (flags & !1) | 0x80);
    let first_id = hash(c, first)?;
    call(c, UI_LIST_BOX_ADD_ITEM_STR_ID, &[list, first_id, 1])?;
    let second_id = hash(c, second)?;
    call(c, UI_LIST_BOX_ADD_ITEM_STR_ID, &[list, second_id, 0])?;
    call(c, UI_LIST_BOX_SET_SELECTION, &[list, u64::from(value == 0)])?;
    let (shown, target) = virtual_target(c, list, NETFE_VTABLE, UI_SLOT_SET_VISIBLE);
    call(c, target, &[shown, 1])?;
    Ok(())
}

/// `NetFEState::FillYesNoList(this, list, value)` (0x1a9a18): "no" / "yes" entries.
pub fn net_fe_state_fill_yes_no_list(c: &mut Cpu, list: u64, value: u64) -> Flow {
    p2_fill_toggle_list(c, list, value, 0x0045_dcc8, 0x0045_fcd8)
}

/// `NetFEState::FillOnOffList(this, list, value)` (0x1a9ab8): "off" / "on" entries.
pub fn net_fe_state_fill_on_off_list(c: &mut Cpu, list: u64, value: u64) -> Flow {
    p2_fill_toggle_list(c, list, value, 0x0045_e028, 0x0045_df40)
}

/// `NetFEState::OpenMessenger(this)` (0x1a9b58): make the messenger popup (child id 0x833) and
/// push it on the state manager of the owner's engine.
pub fn net_fe_state_open_messenger(c: &mut Cpu, this: u64) -> Flow {
    let object = call(c, EA_MEM_ALLOC_NAMED, &[0x6fc, 0x0046_1d40, 0x100, 0])?;
    let engine = c.lw(field(this, NETFE_ENGINE));
    let messenger = call(c, C_FE_STATE_NET_MESSENGER_CTOR, &[object, engine, this])?;
    c.sw(field(messenger, UI_CHILD_ID), 0x833);
    let screen = c.lw(field(this, NETFE_SCREEN));
    let owner = c.lw(field(screen, 0xd0));
    let owner_engine = c.lw(field(owner, 0x10));
    call(
        c,
        UI_STATE_MGR_PUSH_POPUP,
        &[sx(field(owner_engine, ENGINE_STATE_MANAGER)), messenger],
    )?;
    Ok(())
}

/// `NetFEState::GetPopup(this)` (0x1a9c50): the shared confirmation popup, made on first use
/// and reset (its option block) otherwise; its `+0x178` is cleared. Returns the popup.
pub fn net_fe_state_get_popup(c: &mut Cpu, this: u64) -> Res<u64> {
    let current = c.lw(field(this, NETFE_POPUP));
    let popup = if current == 0 {
        let object = call(c, EA_MEM_ALLOC_NAMED, &[0x360, 0x0046_1d58, 0x100, 0])?;
        let engine = c.lw(field(this, NETFE_ENGINE));
        let popup = call(c, C_FE_POPUP_CONFIRM_BASE_CTOR, &[object, engine, this])?;
        c.sw(field(this, NETFE_POPUP), popup);
        popup
    } else {
        call(
            c,
            C_FE_POPUP_CONFIRM_CFG_RESET,
            &[sx(field(current, POPUP_CONFIG))],
        )?;
        c.lw(field(this, NETFE_POPUP))
    };
    c.sw(field(popup, POPUP_FIELD_178), 0);
    Ok(c.lw(field(this, NETFE_POPUP)))
}

/// `setVisible(visible)` on a UI object (virtual slot at `+0x48` of the vtable at `+8`).
fn p2_set_visible(c: &mut Cpu, object: u64, visible: bool) -> Flow {
    let (shown, target) = virtual_target(c, object, NETFE_VTABLE, UI_SLOT_SET_VISIBLE);
    call(c, target, &[shown, u64::from(visible)])?;
    Ok(())
}

/// A hint blinks: visible for the second half (31..=59) of every 60 clock ticks since `stamp`.
fn p2_blink(now: u32, stamp: u32) -> bool {
    now.wrapping_sub(stamp) % 60 >= 0x1f
}

/// `NetFEState::UpdateMessageHints(this)` (0x1aa9b0): the challenge icon blinks while a challenge
/// is pending (`+0x54`); the message icon and text blink while messages are waiting (`+0x50`).
pub fn net_fe_state_update_message_hints(c: &mut Cpu, this: u64) -> Flow {
    let clock = c.lw(global(c, 0x2a74));
    let now = c.lw(field(clock, 0x18)) as u32;
    let name = hash(c, 0x0046_2638)?;
    let screen = c.lw(field(this, NETFE_SCREEN));
    let challenge_icon = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if challenge_icon != 0 {
        let stamp = c.lw(field(this, NETFE_CHALLENGE_STAMP)) as u32;
        let visible = stamp != 0 && p2_blink(now, stamp);
        p2_set_visible(c, challenge_icon, visible)?;
    }
    let name = hash(c, 0x0046_2650)?;
    let screen = c.lw(field(this, NETFE_SCREEN));
    let message_text = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    let name = hash(c, 0x0046_2668)?;
    let screen = c.lw(field(this, NETFE_SCREEN));
    let message_icon = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if message_icon != 0 {
        let stamp = c.lw(field(this, NETFE_MESSAGE_STAMP)) as u32;
        if stamp != 0 {
            p2_set_visible(c, message_icon, p2_blink(now, stamp))?;
            if message_text != 0 {
                let stamp = c.lw(field(this, NETFE_MESSAGE_STAMP)) as u32;
                p2_set_visible(c, message_text, p2_blink(now, stamp))?;
            }
        } else {
            p2_set_visible(c, message_icon, false)?;
            if message_text != 0 {
                p2_set_visible(c, message_text, false)?;
            }
        }
    }
    Ok(())
}

/// Last clock tick `UpdateMessageCount` polled the messenger at.
const NETFE_LAST_POLL: u32 = 0x4c;
/// `BuddyMan_GetUnreadMessageCount(manager)` (0x262938).
const BUDDY_MAN_UNREAD_COUNT: u32 = 0x0026_2938;
/// `UIText_SetString(text, string)` (0x3a0c50).
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
/// The buddy manager's pending-challenge list (`begin`/`end` words of its vector).
const BUDDY_CHALLENGES_BEGIN: u32 = 0xbc;
const BUDDY_CHALLENGES_END: u32 = 0xc0;
/// `"TextMessageCount"` and the `"%d"` format of its text.
const NETFE_COUNT_TEXT_NAME: u32 = 0x0046_2650;
const NETFE_COUNT_FORMAT: u32 = 0x004a_12c0;

/// The messenger session check `UpdateMessageCount` runs twice: create the buddy manager when it
/// was `missing`, reconnect it when it is not connected and disconnect the lobby when there is
/// still no manager. The manager word is read again at every step, as the old body did.
fn p6_ensure_buddy_session(c: &mut Cpu, missing: bool) -> Flow {
    if missing {
        call(c, BUDDY_MAN_CREATE, &[])?;
    }
    let manager = c.lw(global(c, BUDDY_MANAGER_GP));
    let connected = call(c, BUDDY_MAN_IS_CONNECTED, &[manager])?;
    let mut manager = c.lw(global(c, BUDDY_MANAGER_GP));
    if connected == 0 {
        let current = c.lw(global(c, BUDDY_MANAGER_GP));
        call(c, BUDDY_MAN_RECONNECT, &[current])?;
        manager = c.lw(global(c, BUDDY_MANAGER_GP));
    }
    if manager == 0 {
        let lobby = c.lw(global(c, LOBBY_MANAGER_GP));
        call(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
    }
    Ok(())
}

/// `NetFEState::UpdateMessageCount(this)` (0x1aab68): once a second while the state is shown,
/// poll the messenger. Remember when unread messages (`+0x50`) and pending challenges (`+0x54`)
/// first appeared, and show the unread count in the `TextMessageCount` text (hidden, with the
/// one-space text, when there is none). The count text is an owned value formatted by the
/// printf engine and set natively, not a guest stack buffer.
pub fn net_fe_state_update_message_count(c: &mut Cpu, this: u64) -> Flow {
    if c.lw(field(this, NETFE_SCREEN)) == 0 {
        return Ok(());
    }
    if p1_virtual(c, this, NETFE_VTABLE, UI_SLOT_V29, &[])? == 0 {
        return Ok(());
    }
    let clock = c.lw(global(c, 0x2a74));
    let now = c.lw(field(clock, 0x18));
    let last = c.lw(field(this, NETFE_LAST_POLL)) as u32;
    // Polled less than a second ago (the difference 1..=59 ticks).
    if (now as u32).wrapping_sub(last).wrapping_sub(1) < 0x3b {
        return Ok(());
    }
    let had_manager = c.lw(global(c, BUDDY_MANAGER_GP)) != 0;
    c.sw(field(this, NETFE_LAST_POLL), now);
    p6_ensure_buddy_session(c, !had_manager)?;
    let manager = c.lw(global(c, BUDDY_MANAGER_GP));
    let count = call(c, BUDDY_MAN_UNREAD_COUNT, &[manager])? as i64;
    if c.lw(field(this, NETFE_MESSAGE_STAMP)) == 0 {
        if count > 0 {
            c.sw(field(this, NETFE_MESSAGE_STAMP), now);
        }
    } else if count <= 0 {
        c.sw(field(this, NETFE_MESSAGE_STAMP), 0);
    }
    let missing = c.lw(global(c, BUDDY_MANAGER_GP)) == 0;
    p6_ensure_buddy_session(c, missing)?;
    let buddy = c.lw(global(c, BUDDY_MANAGER_GP));
    let stamp = c.lw(field(this, NETFE_CHALLENGE_STAMP));
    let begin = c.lw(field(buddy, BUDDY_CHALLENGES_BEGIN)) as u32;
    let end = c.lw(field(buddy, BUDDY_CHALLENGES_END)) as u32;
    // `sltu zero, words`: any non-zero word count, also a negative one, is a pending challenge.
    let pending = (end.wrapping_sub(begin) as i32 >> 2) != 0;
    if stamp == 0 {
        if pending {
            c.sw(field(this, NETFE_CHALLENGE_STAMP), now);
        }
    } else if !pending {
        c.sw(field(this, NETFE_CHALLENGE_STAMP), 0);
    }
    let name = hash(c, NETFE_COUNT_TEXT_NAME)?;
    let screen = c.lw(field(this, NETFE_SCREEN));
    let text = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if text == 0 {
        return Ok(());
    }
    if count > 0 {
        p2_set_visible(c, text, true)?;
        let digits = sprintf_guest_format(c, NETFE_COUNT_FORMAT, &[Arg::Int(count as u64)]);
        crate::text_support::set_string_bytes(c, text, &digits)?;
    } else {
        p2_set_visible(c, text, false)?;
        call(c, UI_TEXT_SET_STRING, &[text, u64::from(NETFE_EMPTY_NAME)])?;
    }
    Ok(())
}

/// `NetFEState::ShowWaitPlayerPopup(this)` (0x1ab108): the "waiting for the other player" popup.
pub fn net_fe_state_show_wait_player_popup(c: &mut Cpu, this: u64) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    c.sw(field(popup, POPUP_CONFIG), 0);
    c.sw(field(popup, POPUP_FIELD_170), 0);
    c.sw(field(popup, POPUP_BODY_TEXT), 0x836);
    c.sw(field(popup, POPUP_BODY_KIND), 6);
    let text = hash(c, 0x0046_2750)?;
    c.sw(field(popup, POPUP_FIELD_164), 0);
    c.sw(field(popup, POPUP_TEXT_ID), text);
    c.sw(field(popup, POPUP_TEXT_MODE), 3);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `cFEStateNet::cFEStateNet(this)` (0x1de7b0), the constructor without engine and parent: the
/// `cUIState` base gets zeros, then the same fields as `net_fe_state_base_ctor` less a few.
/// Returns `this`.
pub fn net_fe_state_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, UI_STATE_CTOR_2, &[this, 0, 0])?;
    for offset in [0x48, 0x58, 0x69c, 0x6a4, 0x6ac, 0x6b0, 0x6b8] {
        c.sw(field(this, offset), 0);
    }
    c.sw(field(this, 0x6bc), 2);
    c.sw(field(this, NETFE_VTABLE), u64::from(NETFE_VTABLE_NET));
    call(
        c,
        C_BX_STRING_CTOR_CSTR,
        &[sx(field(this, NETFE_USER)), u64::from(NETFE_EMPTY_NAME)],
    )?;
    let node = call(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, u64::from(NETFE_NODE_TAG), 0x2000_0000, 0],
    )?;
    c.sw(field(this, NETFE_QUEUE), node);
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    c.sw(sentinel as u32, node);
    let sentinel = c.lw(field(this, NETFE_QUEUE));
    let first = c.lw(field(this, NETFE_QUEUE));
    c.sw(field(sentinel, 4), first);
    Ok(this)
}

// CANDIDATE 0x001a9268 net_fe_state_on_messenger_popup_event_a NetFEState_OnMessengerPopupEvent
adapter_void!(
    net_fe_state_on_messenger_popup_event_a | c,
    a | net_fe_state_on_messenger_popup_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a92d8 net_fe_state_on_challenge_popup_event_a NetFEState_OnChallengePopupEvent
adapter_void!(
    net_fe_state_on_challenge_popup_event_a | c,
    a | net_fe_state_on_challenge_popup_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a93d0 net_fe_state_on_child_event_default_a NetFEState_OnChildEventDefault
adapter_void!(
    net_fe_state_on_child_event_default_a | c,
    a | net_fe_state_on_child_event_default(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a9438 net_fe_state_on_mem_card_login_popup_event_a NetFEState_OnMemCardLoginPopupEvent
adapter_void!(
    net_fe_state_on_mem_card_login_popup_event_a | c,
    a | net_fe_state_on_mem_card_login_popup_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a94e0 net_fe_state_on_keyboard_popup_event_a NetFEState_OnKeyboardPopupEvent
adapter_void!(
    net_fe_state_on_keyboard_popup_event_a | c,
    a | net_fe_state_on_keyboard_popup_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a9578 net_fe_state_on_session_lost_popup_event_a NetFEState_OnSessionLostPopupEvent
adapter_void!(
    net_fe_state_on_session_lost_popup_event_a | c,
    a | net_fe_state_on_session_lost_popup_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a9638 net_fe_state_on_child_event_ignore_close_a NetFEState_OnChildEventIgnoreClose
adapter_void!(
    net_fe_state_on_child_event_ignore_close_a | c,
    a | net_fe_state_on_child_event_ignore_close(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a9668 net_fe_state_on_disconnected_popup_event_a NetFEState_OnDisconnectedPopupEvent
adapter_void!(
    net_fe_state_on_disconnected_popup_event_a | c,
    a | net_fe_state_on_disconnected_popup_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a9710 net_fe_state_on_net_interrupted_popup_event_a NetFEState_OnNetInterruptedPopupEvent
adapter_void!(
    net_fe_state_on_net_interrupted_popup_event_a | c,
    a | net_fe_state_on_net_interrupted_popup_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a97b8 net_fe_state_on_child_event_a NetFEState_OnChildEvent
adapter_void!(
    net_fe_state_on_child_event_a | c,
    a | net_fe_state_on_child_event(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001a98b8 net_fe_state_make_password_mask_a NetFEState_MakePasswordMask
adapter_void!(
    net_fe_state_make_password_mask_a | c,
    a | net_fe_state_make_password_mask(c, a[0], a[1])
);
// CANDIDATE 0x001a9930 net_fe_state_show_disconnected_popup_a NetFEState_ShowDisconnectedPopup
adapter_void!(
    net_fe_state_show_disconnected_popup_a | c,
    a | net_fe_state_show_disconnected_popup(c, a[0])
);
// CANDIDATE 0x001a9a18 net_fe_state_fill_yes_no_list_a NetFEState_FillYesNoList
adapter_void!(
    net_fe_state_fill_yes_no_list_a | c,
    a | net_fe_state_fill_yes_no_list(c, a[1], a[2])
);
// CANDIDATE 0x001a9ab8 net_fe_state_fill_on_off_list_a NetFEState_FillOnOffList
adapter_void!(
    net_fe_state_fill_on_off_list_a | c,
    a | net_fe_state_fill_on_off_list(c, a[1], a[2])
);
// CANDIDATE 0x001a9b58 net_fe_state_open_messenger_a NetFEState_OpenMessenger
adapter_void!(
    net_fe_state_open_messenger_a | c,
    a | net_fe_state_open_messenger(c, a[0])
);
// CANDIDATE 0x001a9c50 net_fe_state_get_popup_a NetFEState_GetPopup
adapter_ret!(
    net_fe_state_get_popup_a | c,
    a | net_fe_state_get_popup(c, a[0])
);
// CANDIDATE 0x001aa9b0 net_fe_state_update_message_hints_a NetFEState_UpdateMessageHints
adapter_void!(
    net_fe_state_update_message_hints_a | c,
    a | net_fe_state_update_message_hints(c, a[0])
);
// CANDIDATE 0x001aab68 net_fe_state_update_message_count_a NetFEState_UpdateMessageCount
adapter_void!(
    net_fe_state_update_message_count_a | c,
    a | net_fe_state_update_message_count(c, a[0])
);
// CANDIDATE 0x001ab108 net_fe_state_show_wait_player_popup_a NetFEState_ShowWaitPlayerPopup
adapter_void!(
    net_fe_state_show_wait_player_popup_a | c,
    a | net_fe_state_show_wait_player_popup(c, a[0])
);
// CANDIDATE 0x001de7b0 net_fe_state_ctor_2_a NetFEState_ctor_2
adapter_ret!(net_fe_state_ctor_2_a | c, a | net_fe_state_ctor_2(c, a[0]));

// ---- NetFEState_ShowNetErrorPopup: the popup text and result for a net error code ----

/// Word of a `cFEStateNet` holding the formatted "locked" text (a heap buffer, 0 when none).
const ERR_NETFE_TEXT_BUFFER: u32 = 0x6b8;
/// The popup's confirm configuration (a `cFEPopupConfirm` option block inside the popup).
const ERR_POPUP_CFG: u32 = 0xbc;
/// Inside the configuration: text slot 0's type word and value word (8 bytes a slot).
const ERR_CFG_TEXT_TYPE: u32 = 0x4;
const ERR_CFG_TEXT_VALUE: u32 = 0x8;
/// The result word of the configuration (the popup's `+0x150`).
const ERR_CFG_RESULT: u32 = 0x94;
/// The popup's `+0x150` result word, addressed from the popup.
const ERR_POPUP_RESULT: u32 = 0x150;
/// The result every code starts with, and the ones the special codes replace it with.
const ERR_RESULT_DEFAULT: u64 = 0x102;
const ERR_RESULT_MAUT: u64 = 0x83d;
const ERR_RESULT_RECONNECT: u64 = 0x83e;
/// The word at `data + 8` is the four-character error code; the next words are two strings.
const ERR_DATA_CODE: u32 = 0x8;
const ERR_DATA_SECOND: u32 = 0xc;
const ERR_DATA_FIRST: u32 = 0x10;
/// `gp`-relative singletons: the comm system, the buddy manager, the lobby manager, the app.
const ERR_COMM_SYSTEM_GP: i32 = -0x238;
const ERR_BUDDY_MAN_GP: i32 = 0x238;
const ERR_LOBBY_MAN_GP: i32 = -0xc8;
const ERR_APP_GP: i32 = -0x848;
/// The app's text object (`+0x8c`), its vtable word and the lookup slot's `{delta, function}`.
const ERR_APP_TEXT: u32 = 0x8c;
const ERR_TEXT_VTABLE: u32 = 0x4;
const ERR_TEXT_LOOKUP: u32 = 0x20;
/// String ids (hashed): the popup title and the special-code texts.
const ERR_TITLE_ID: u32 = 0x0046_1618;
const ERR_MAUT_ID: u32 = 0x0046_1e70;
const ERR_CDEV_ID: u32 = 0x0046_25e8;
const ERR_DNSF_ID: u32 = 0x0046_1c40;
const ERR_UNKNOWN_ID: u32 = 0x0046_2618;
const ERR_MAINTENANCE_ID: u32 = 0x0046_2600;
/// The "locked" message: a format string, the localised title id and the allocation name.
const ERR_LOCK_FORMAT: u32 = 0x0046_20e0;
const ERR_LOCK_TITLE_ID: u32 = 0x0046_20f0;
const ERR_LOCK_TAG: u32 = 0x0046_2108;
/// Special error codes (four ASCII characters): lock, down, maut, cdev, dnsf.
const ERR_CODE_LOCK: u32 = 0x6c6f_636b;
const ERR_CODE_DOWNLOAD: u32 = 0x646f_776e;
const ERR_CODE_MAUT: u32 = 0x6d61_7574;
const ERR_CODE_CDEV: u32 = 0x6364_6576;
const ERR_CODE_DNSF: u32 = 0x646e_7366;

/// The error codes with a plain body text: (code, string id the popup hashes for its body).
const ERR_TEXTS: &[(u32, u32)] = &[
    (0x616a6f69, 0x00462528), // 'ajoi'
    (0x61756e72, 0x004622d0), // 'aunr'
    (0x61757468, 0x00462040), // 'auth'
    (0x62616463, 0x00462298), // 'badc'
    (0x626c616b, 0x00462308), // 'blak'
    (0x626f6775, 0x00462218), // 'bogu'
    (0x626f726e, 0x00462358), // 'born'
    (0x6368616c, 0x00462170), // 'chal'
    (0x63686574, 0x00462468), // 'chet'
    (0x64626572, 0x00461dc0), // 'dber'
    (0x64656670, 0x00461e50), // 'defp'
    (0x64657465, 0x00461f60), // 'dete'
    (0x64697361, 0x004621c0), // 'disa'
    (0x6475706c, 0x00461e20), // 'dupl'
    (0x65636f6e, 0x004623f8), // 'econ'
    (0x656c656e, 0x004624d0), // 'elen'
    (0x66696c74, 0x004620c8), // 'filt'
    (0x66756c6c, 0x004621a8), // 'full'
    (0x67656e64, 0x00462378), // 'gend'
    (0x67706172, 0x00462190), // 'gpar'
    (0x686f7374, 0x00461f98), // 'host'
    (0x69616472, 0x00462430), // 'iadr'
    (0x6967616d, 0x00462418), // 'igam'
    (0x69676e6f, 0x00462158), // 'igno'
    (0x696d7374, 0x00461d68), // 'imst'
    (0x696e616d, 0x004624b0), // 'inam'
    (0x696e676d, 0x00461fb0), // 'ingm'
    (0x696e7073, 0x004625c8), // 'inps'
    (0x696e7670, 0x00461e00), // 'invp'
    (0x69706173, 0x004624b0), // 'ipas'
    (0x69706572, 0x00461d88), // 'iper'
    (0x6974726e, 0x004624e8), // 'itrn'
    (0x6a6f696e, 0x00462510), // 'join'
    (0x6b69636b, 0x00461f80), // 'kick'
    (0x6b696b68, 0x004621e8), // 'kikh'
    (0x6c6f676e, 0x004620a8), // 'logn'
    (0x6d61696c, 0x00462320), // 'mail'
    (0x6d616e79, 0x004623e0), // 'many'
    (0x6d617870, 0x00461e38), // 'maxp'
    (0x6d617874, 0x00462598), // 'maxt'
    (0x6d697373, 0x00461de0), // 'miss'
    (0x6e656d6c, 0x004623c8), // 'neml'
    (0x6e657730, 0x00462058), // 'new0'
    (0x6e666e64, 0x00462548), // 'nfnd'
    (0x6e67616d, 0x00462010), // 'ngam'
    (0x6e6b696b, 0x004622e8), // 'nkik'
    (0x6e6f776e, 0x00462090), // 'nown'
    (0x6e706c61, 0x00462450), // 'npla'
    (0x6e707269, 0x00461fd8), // 'npri'
    (0x6e726f6d, 0x00461ff8), // 'nrom'
    (0x6e737063, 0x004621a8), // 'nspc'
    (0x6e737276, 0x00462498), // 'nsrv'
    (0x6f6e6c6e, 0x004622b8), // 'onln'
    (0x6f766572, 0x00462280), // 'over'
    (0x70617373, 0x00461da0), // 'pass'
    (0x70617574, 0x00461e88), // 'paut'
    (0x706d616c, 0x00462338), // 'pmal'
    (0x70736574, 0x00462078), // 'pset'
    (0x71756974, 0x00462230), // 'quit'
    (0x72616e67, 0x00461f28), // 'rang'
    (0x72616e6b, 0x00462200), // 'rank'
    (0x72617574, 0x004623b0), // 'raut'
    (0x726f6f6d, 0x00462028), // 'room'
    (0x72737276, 0x00462118), // 'rsrv'
    (0x73616d65, 0x00462140), // 'same'
    (0x73656c66, 0x00461fc8), // 'self'
    (0x736f6f6e, 0x00462248), // 'soon'
    (0x7370616d, 0x00462398), // 'spam'
    (0x73747274, 0x00461f40), // 'strt'
    (0x7465616d, 0x00462580), // 'team'
    (0x74696d65, 0x00462268), // 'time'
    (0x746f6f79, 0x00462480), // 'tooy'
    (0x746f7361, 0x00462130), // 'tosa'
    (0x74737461, 0x004625b0), // 'tsta'
    (0x7567616d, 0x00461ef0), // 'ugam'
    (0x756c7374, 0x00461eb8), // 'ulst'
    (0x756d6163, 0x00461f08), // 'umac'
    (0x75726f6d, 0x00461ea0), // 'urom'
    (0x75757372, 0x00461ed8), // 'uusr'
    (0x776f6c66, 0x004621d8), // 'wolf'
    (0x78697374, 0x00462560), // 'xist'
];

/// The string id of a plain error code's body text.
fn p3_error_text(code: u32) -> Option<u32> {
    ERR_TEXTS
        .iter()
        .find(|&&(known, _)| known == code)
        .map(|&(_, text)| text)
}

/// A `gp`-relative singleton pointer, read now.
fn p3_gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let at = global(c, offset);
    c.lw(at)
}

/// Body text slot 0 as the plain codes store it: the hashed string id, then the type 3.
fn p3_set_text(c: &mut Cpu, config: u64, text: u64) {
    c.sw(field(config, ERR_CFG_TEXT_VALUE), text);
    c.sw(field(config, ERR_CFG_TEXT_TYPE), 3);
}

/// The "lock" message: the localised "locked" title (a virtual lookup on the app's text object)
/// plus the message's two strings, formatted into a fresh buffer kept in the net state.
fn p3_lock_text(c: &mut Cpu, this: u64, config: u64, data: u64) -> Flow {
    let app = p3_gp_word(c, ERR_APP_GP);
    let second = c.lw(field(data, ERR_DATA_SECOND));
    let object = c.lw(field(app, ERR_APP_TEXT));
    let first = c.lw(field(data, ERR_DATA_FIRST));
    // The vtable pointer and the slot's delta are read before the title hash, its function after.
    let table = c.lw(field(object, ERR_TEXT_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(ERR_TEXT_LOOKUP));
    let text_object = sx((object as u32).wrapping_add(delta as u32));
    let title = hash(c, ERR_LOCK_TITLE_ID)?;
    let lookup = c.lw(table.wrapping_add(ERR_TEXT_LOOKUP + 4)) as u32;
    let localised = call(c, lookup, &[text_object, title])?;
    let localised_len = call(c, U_STR_LEN, &[localised])?;
    let first_len = call(c, STRLEN, &[first])?;
    let second_len = call(c, STRLEN, &[second])?;
    let units = (localised_len as u32)
        .wrapping_add(first_len as u32)
        .wrapping_add(second_len as u32)
        .wrapping_add(7);
    let old_buffer = c.lw(field(this, ERR_NETFE_TEXT_BUFFER));
    if old_buffer != 0 {
        call(c, EA_MEM_FREE, &[old_buffer])?;
        c.sw(field(this, ERR_NETFE_TEXT_BUFFER), 0);
    }
    let buffer = call(
        c,
        OPERATOR_NEW_NAMED,
        &[sx(units << 1), u64::from(ERR_LOCK_TAG), 0, 0],
    )?;
    c.sw(field(this, ERR_NETFE_TEXT_BUFFER), buffer);
    call(
        c,
        U_STR_SPRINTF_ASCII_FMT_2,
        &[buffer, u64::from(ERR_LOCK_FORMAT), localised, first, second],
    )?;
    let formatted = c.lw(field(this, ERR_NETFE_TEXT_BUFFER));
    c.sw(field(config, ERR_CFG_TEXT_TYPE), 1);
    c.sw(field(config, ERR_CFG_TEXT_VALUE), formatted);
    Ok(())
}

/// The "down" message: a copy of the message's string (at `data + 0xc`) with every newline
/// replaced (a double newline by two carriage returns, a single one by a space), shown as text
/// slot 0 (type 2, the copy's text pointer) beside the maintenance text as slot 1.
///
/// The copy is an owned text value (`ssx3_game_bx` cores: share the source buffer, detach it
/// before the first write, release it at the end); no guest string cell exists. The newline
/// search is the `strchr` the library's `FindChar` runs, done over guest memory.
fn p3_download_text(c: &mut Cpu, config: u64, data: u64) -> Flow {
    let source = c.lw(field(data, ERR_DATA_SECOND)) as u32;
    let mut text = bx_string_ctor_copy_value(c, source)?;
    while let Some(position) = p3_find_newline(c, text) {
        let next = position.wrapping_add(1);
        let double = c.lb(text.wrapping_add(next)) == 0xa;
        text = bx_string_copy_before_write_value(c, text)?;
        c.sb(text.wrapping_add(position), if double { 0xd } else { 0x20 });
        if double {
            text = bx_string_copy_before_write_value(c, text)?;
            c.sb(text.wrapping_add(next), 0xd);
        }
    }
    c.sw(field(config, ERR_CFG_TEXT_TYPE), 2);
    c.sw(field(config, ERR_CFG_TEXT_VALUE), sx(text));
    let maintenance = hash(c, ERR_MAINTENANCE_ID)?;
    c.sw(field(config, ERR_CFG_TEXT_VALUE + 8), maintenance);
    c.sw(field(config, ERR_CFG_TEXT_TYPE + 8), 3);
    bx_string_dtor_value(c, text)?;
    Ok(())
}

/// Offset of the first newline of the C string at `text` (`strchr(text, '\n')`), if any.
fn p3_find_newline(c: &mut Cpu, text: u32) -> Option<u32> {
    let mut offset = 0u32;
    loop {
        match c.lbu(text.wrapping_add(offset)) as u8 {
            0xa => return Some(offset),
            0 => return None,
            _ => offset = offset.wrapping_add(1),
        }
    }
}

/// The session clean-up the reconnecting codes and "cdev" run: make sure the buddy manager
/// exists and is connected (creating or reconnecting it), then disconnect it and the lobby and
/// everything on the network manager.
fn p3_close_session(c: &mut Cpu) -> Flow {
    let buddy = p3_gp_word(c, ERR_BUDDY_MAN_GP);
    if buddy == 0 {
        call(c, BUDDY_MAN_CREATE, &[])?;
    }
    let buddy = p3_gp_word(c, ERR_BUDDY_MAN_GP);
    let connected = call(c, BUDDY_MAN_IS_CONNECTED, &[buddy])?;
    let mut buddy = p3_gp_word(c, ERR_BUDDY_MAN_GP);
    if connected == 0 {
        let buddy_arg = p3_gp_word(c, ERR_BUDDY_MAN_GP);
        call(c, BUDDY_MAN_RECONNECT, &[buddy_arg])?;
        buddy = p3_gp_word(c, ERR_BUDDY_MAN_GP);
    }
    if buddy == 0 {
        let lobby = p3_gp_word(c, ERR_LOBBY_MAN_GP);
        call(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
    }
    let buddy = p3_gp_word(c, ERR_BUDDY_MAN_GP);
    call(c, BUDDY_MAN_DISCONNECT, &[buddy])?;
    let lobby = p3_gp_word(c, ERR_LOBBY_MAN_GP);
    call(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
    let connection = call(c, NET_GET_CONN_MANAGER, &[])?;
    call(c, NET_DISCONNECT_ALL, &[connection, 0])?;
    Ok(())
}

/// `cFEStateNet::buildErrorPopup(this, popup_out, owner, data)` (0x1a9cc0): fill the (reused)
/// error popup for the message `data` and hand it out through `popup_out`. The four-character
/// code at `data + 8` picks the body text; the codes "dnsf" (and every unknown code) and "cdev"
/// also close the session (the former set the "reconnect" result 0x83e, "cdev" and "maut" 0x83d).
pub fn net_fe_state_show_net_error_popup(
    c: &mut Cpu,
    this: u64,
    popup_out: u64,
    owner: u64,
    data: u64,
) -> Flow {
    net_fe_state_show_net_error_popup_value(c, this, owner, data, Some(popup_out))?;
    Ok(())
}

/// `NetFEState::ShowNetErrorPopup` with an owned result (n47): the popup it filled. `popup_out` is
/// the word a register-level caller handed in to receive it (stored right after the getter, as the
/// old body did, because a later call can alias that word); typed callers pass `None` and keep
/// the popup in Rust. The incoming `popup_out` (or 0) stays live as the getter's second argument.
pub fn net_fe_state_show_net_error_popup_value(
    c: &mut Cpu,
    this: u64,
    owner: u64,
    data: u64,
    popup_out: Option<u64>,
) -> Res<u64> {
    // The incoming a1..a3 stay live across the call to the popup getter (the scanner proves a1
    // and a2 unread by it; a3 is unproven).
    let popup = call(
        c,
        NET_FE_STATE_GET_POPUP,
        &[this, popup_out.unwrap_or(0), owner, data],
    )?;
    if let Some(out) = popup_out {
        c.sw(out as u32, popup);
    }
    c.sw(field(popup, ERR_POPUP_CFG), 1);
    let title = hash(c, ERR_TITLE_ID)?;
    let config = sx(field(popup, ERR_POPUP_CFG));
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[config, 0, title],
    )?;
    c.sw(field(popup, ERR_POPUP_RESULT), ERR_RESULT_DEFAULT);
    let code = c.lw(field(data, ERR_DATA_CODE)) as u32;
    let mut reconnect = false;
    let mut cdev = false;
    match code {
        ERR_CODE_LOCK => p3_lock_text(c, this, config, data)?,
        ERR_CODE_DOWNLOAD => p3_download_text(c, config, data)?,
        ERR_CODE_MAUT => {
            let text = hash(c, ERR_MAUT_ID)?;
            c.sw(field(popup, ERR_POPUP_RESULT), ERR_RESULT_MAUT);
            p3_set_text(c, config, text);
        }
        ERR_CODE_CDEV => {
            cdev = true;
            let text = hash(c, ERR_CDEV_ID)?;
            p3_set_text(c, config, text);
        }
        ERR_CODE_DNSF => {
            reconnect = true;
            let text = hash(c, ERR_DNSF_ID)?;
            p3_set_text(c, config, text);
        }
        _ => match p3_error_text(code) {
            Some(id) => {
                let text = hash(c, id)?;
                p3_set_text(c, config, text);
            }
            None => {
                reconnect = true;
                let text = hash(c, ERR_UNKNOWN_ID)?;
                p3_set_text(c, config, text);
            }
        },
    }
    if reconnect {
        let comm = p3_gp_word(c, ERR_COMM_SYSTEM_GP);
        call(c, C_COMM_SYSTEM_DISCONNECT, &[comm])?;
        c.sw(field(config, ERR_CFG_RESULT), ERR_RESULT_RECONNECT);
    } else if cdev {
        c.sw(field(config, ERR_CFG_RESULT), ERR_RESULT_MAUT);
    } else {
        return Ok(popup);
    }
    p3_close_session(c)?;
    Ok(popup)
}

adapter_void!(
    net_fe_state_show_net_error_popup_a | c,
    a | net_fe_state_show_net_error_popup(c, a[0], a[1], a[2], a[3])
);

// ---- NetFEState: error and buddy popups, buddy actions, challenge popups (part 4) ----

/// `gp`-relative singletons: the buddy manager, the lobby manager and the application object.
const BUDDY_GP: i32 = 0x238;
const LOBBY_GP: i32 = -0xc8;
const APP_GP: i32 = -0x848;
/// Word the challenge popup path sets to 4.
const CHALLENGE_STATE_GP: i32 = 0x1d9c;
/// Owning engine of a net state.
/// UI screen pointer of a net state; its `+0xd0` owner's `+0x10` is the state manager's holder.
/// The keyboard popup the net state opened.
/// The popup currently shown by the net state.
/// Flag word: the buddy action popup is open (set when shown, cleared by the other actions).
const NETFE_BUDDY_ACTION: u32 = 0x6c4;
/// State flags tested by `RefreshBuddyActionPopup`.
const NETFE_STATE_FLAGS: u32 = 0x1c;
/// Text buffers the buddy action popup formats its messages into.
const NETFE_TEXT_BUFFER_BUDDY: u32 = 0x49c;
const NETFE_TEXT_BUFFER_BLOCK: u32 = 0x59c;
/// The units each of the two text buffers holds, with the NUL.
const NETFE_TEXT_BUFFER_UNITS: u32 = 0x80;
/// Embedded option list of a confirm popup (`cFEPopupConfirm` configuration).
const POPUP_OPTION_LIST: u32 = 0xbc;
/// Popup id (`0x80b`, `0x80c`, `0x834`, ...).
const POPUP_ID: u32 = 0x18;
/// Popup flag bytes: the low six bits count the options.
const POPUP_FLAGS: u32 = 0x1d;
/// Option list entries.
const POPUP_OPTION_TEXT: u32 = 0x8;
const POPUP_OPTION_KIND: u32 = 0x4;
const POPUP_OPTION_DEFAULT: u32 = 0x94;
const POPUP_OPTION_VALUE: u32 = 0xac;
const POPUP_OPTION_READY: u32 = 0xb8;
/// Popup fields written by the error/info popup builders.
const POPUP_STYLE: u32 = 0x14c;
const POPUP_TITLE_ID: u32 = 0x150;
const POPUP_MESSAGE_KIND: u32 = 0xc0;
const POPUP_MESSAGE_TEXT: u32 = 0xc4;
const POPUP_BUDDY_MODE: u32 = 0xc8;
const POPUP_BUDDY_NAME: u32 = 0xcc;
const POPUP_AUTO_CLOSE: u32 = 0x170;
/// The empty title text of the info popups.
const TITLE_TEXT: u32 = 0x0046_1618;
/// Application object field: the string table, called through its vtable at `+4`.
const APP_STRINGS: u32 = 0x8c;
/// Lobby manager field: the peer name string.
const LOBBY_PEER_NAME: u32 = 0x98;

/// The inlined buddy session accessor of `NetFEState` (`GetSession()`): creates the buddy manager
/// when there is none, reconnects it when it is not connected, drops the lobby when there still is
/// none. `first` is the manager word the caller has already read (it can store something between
/// the read and the test). Returns the manager word.
fn p4_session_from(c: &mut Cpu, first: u64) -> Res<u64> {
    if first == 0 {
        call(c, BUDDY_MAN_CREATE, &[])?;
    }
    let manager = c.lw(global(c, BUDDY_GP));
    let connected = call(c, BUDDY_MAN_IS_CONNECTED, &[manager])?;
    let mut manager = c.lw(global(c, BUDDY_GP));
    if connected == 0 {
        let current = c.lw(global(c, BUDDY_GP));
        call(c, BUDDY_MAN_RECONNECT, &[current])?;
        manager = c.lw(global(c, BUDDY_GP));
    }
    if manager == 0 {
        let lobby = c.lw(global(c, LOBBY_GP));
        call(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
        manager = c.lw(global(c, BUDDY_GP));
    }
    Ok(manager)
}

/// `p4_session_from` with its own first read.
fn p4_session(c: &mut Cpu) -> Res<u64> {
    let first = c.lw(global(c, BUDDY_GP));
    p4_session_from(c, first)
}

/// The prologue of the roster actions: read the manager word, clear the buddy action flag of
/// `this`, then the session accessor.
fn p4_session_clear_action(c: &mut Cpu, this: u64) -> Res<u64> {
    let first = c.lw(global(c, BUDDY_GP));
    c.sw(field(this, NETFE_BUDDY_ACTION), 0);
    p4_session_from(c, first)
}

/// Push `popup` on the UI state manager reached from `this`.
fn p4_push_popup(c: &mut Cpu, this: u64, popup: u64) -> Flow {
    let screen = c.lw(field(this, NETFE_SCREEN));
    let owner = c.lw(field(screen, 0xd0));
    let holder = c.lw(field(owner, 0x10));
    call(
        c,
        UI_STATE_MGR_PUSH_POPUP,
        &[sx(field(holder, 0x18)), popup],
    )?;
    Ok(())
}

/// Run `f` with `size` bytes of scratch stack for a temporary the callees initialise and
/// destroy themselves (below `sp`, so their frames keep off it).
fn p4_scratch<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> Res<T>) -> Res<T> {
    let saved = c.g[ssx3_ee_rt::cpu::reg::SP][0];
    let base = (saved as u32).wrapping_sub(size);
    c.g[ssx3_ee_rt::cpu::reg::SP][0] = sx(base);
    let result = f(c, base);
    c.g[ssx3_ee_rt::cpu::reg::SP][0] = saved;
    result
}

/// The buddy's name becomes the lobby manager's peer name: `cBXString tmp(name); peer = tmp;`
/// then the temporary is destroyed. The temporary is an owned text value (`ssx3_game_bx`'s
/// `cBXString` cores: the same allocation, copy and free calls as the register-level
/// constructor and destructor); only the assignment, which is still register level, gets a
/// one-word cell that typed code fills and lends to that single call.
fn p4_set_lobby_peer_name(c: &mut Cpu, lobby: u64, name: u64) -> Flow {
    let text = bx_string_ctor_cstr_value(c, name)?;
    p4_scratch(c, 0x10, |c, cell| {
        c.sw(cell, sx(text));
        call(
            c,
            C_BX_STRING_ASSIGN,
            &[sx(field(lobby, LOBBY_PEER_NAME)), sx(cell)],
        )?;
        Ok(())
    })?;
    bx_string_dtor_value(c, text)
}

/// The shared body of the error popups: a one-line info popup with the empty title and, when
/// there is one, the message text id `message` (a `.rodata` string, 0: none).
fn p4_show_error_popup(c: &mut Cpu, this: u64, title_id: u32, message: u32) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    c.sw(field(popup, POPUP_OPTION_LIST), 1);
    let options = sx(field(popup, POPUP_OPTION_LIST));
    let title = hash(c, TITLE_TEXT)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[options, 0, title],
    )?;
    c.sw(field(popup, POPUP_TITLE_ID), u64::from(title_id));
    c.sw(field(popup, POPUP_STYLE), 6);
    c.sw(field(popup, POPUP_AUTO_CLOSE), 0);
    if message != 0 {
        let text = hash(c, message)?;
        c.sw(field(options, POPUP_OPTION_TEXT), text);
        c.sw(field(options, POPUP_OPTION_KIND), 3);
    }
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `NetFEState::ShowChallengeErrorPopup(this, error)` (0x1ab178): the challenge failed with the
/// net error code `error`; unknown codes show an empty popup.
pub fn net_fe_state_show_challenge_error_popup(c: &mut Cpu, this: u64, error: u64) -> Flow {
    let message = match error as u32 {
        0xed => 0x0046_27b8,
        0xee => 0x0046_27d8,
        0xf0 => 0x0046_2158,
        0xf1 | 0x10c | 0x113 => 0x0046_2780,
        0xf2 => 0x0046_2768,
        0x112 => 0x0046_27a0,
        _ => 0,
    };
    p4_show_error_popup(c, this, 0x835, message)
}

/// `NetFEState::ShowSessionLostPopup(this, error)` (0x1ab288): the session was lost with the net
/// error code `error`; unknown codes show an empty popup.
pub fn net_fe_state_show_session_lost_popup(c: &mut Cpu, this: u64, error: u64) -> Flow {
    let message = match error as u32 {
        0xee | 0xf8 => 0x0046_27d8,
        0xf1 | 0xfa | 0x10c | 0x113 => 0x0046_2780,
        0x112 => 0x0046_27a0,
        _ => 0,
    };
    p4_show_error_popup(c, this, 0x837, message)
}

/// `NetFEState::ShowBuddyActionPopup(this, name, a2)` (0x1ab370): set up the popup of the
/// actions on the buddy `name` and mark it open (the selection is 0).
pub fn net_fe_state_show_buddy_action_popup(c: &mut Cpu, this: u64, name: u64, extra: u64) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    c.sw(field(this, NETFE_BUDDY_ACTION), 1);
    call(
        c,
        NET_FE_STATE_SETUP_BUDDY_ACTION_POPUP,
        &[this, popup, name, extra, 0],
    )?;
    Ok(())
}

/// `NetFEState::RefreshBuddyActionPopup(this, name, a2)` (0x1ab3d0): when the buddy action popup
/// is open and still in its option-list state, set it up again with its current selection.
pub fn net_fe_state_refresh_buddy_action_popup(
    c: &mut Cpu,
    this: u64,
    name: u64,
    extra: u64,
) -> Flow {
    let flags = c.lw(field(this, NETFE_STATE_FLAGS));
    if (flags & 6) == 0 {
        return Ok(());
    }
    let popup = c.lw(field(this, NETFE_POPUP));
    if popup == 0 {
        return Ok(());
    }
    if c.lw(field(this, NETFE_BUDDY_ACTION)) == 0 {
        return Ok(());
    }
    let id = c.lw(field(popup, POPUP_ID));
    if id != 0x80b && id != 0x80c {
        return Ok(());
    }
    let counted = c.lbu(field(popup, POPUP_FLAGS));
    if (counted & 0x3f) >= 6 {
        return Ok(());
    }
    let selection = call(c, C_FE_POPUP_CONFIRM_GET_SELECTION, &[popup])?;
    let popup = c.lw(field(this, NETFE_POPUP));
    call(
        c,
        NET_FE_STATE_SETUP_BUDDY_ACTION_POPUP,
        &[this, popup, name, extra, selection],
    )?;
    Ok(())
}

/// The localised text for `format` (a `.rodata` string) formatted with `name` into the text
/// buffer `buffer` of the net state: `sprintf(buffer, strings->Get(hash(format)), name)`.
/// The vtable delta is read before the hash call, the method after it. The name can come from
/// the server, so the text is cut to the buffer (the old body wrote on into the next fields).
fn p4_format_name(c: &mut Cpu, app: u64, buffer: u64, format: u32, name: u64) -> Flow {
    let strings = c.lw(field(app, APP_STRINGS));
    let vtable = c.lw(field(strings, 4));
    let delta = c.lh(field(vtable, 0x20));
    let strings_this = sx((strings as u32).wrapping_add(delta as u32));
    let id = hash(c, format)?;
    let method = c.lw(field(vtable, 0x24)) as u32;
    let text = call(c, method, &[strings_this, id])?;
    let name: Vec<u8> = (0..NETFE_TEXT_BUFFER_UNITS)
        .map(|i| c.lbu(field(name, i)) as u8)
        .take_while(|&byte| byte != 0)
        .collect();
    let mut units = ustr_sprintf_guest_format(c, text as u32, &[WArg::Ascii(Some(&name))]);
    units.truncate(NETFE_TEXT_BUFFER_UNITS as usize - 1);
    units.push(0);
    for (i, unit) in units.into_iter().enumerate() {
        c.sh(field(buffer, 2 * i as u32), u64::from(unit));
    }
    Ok(())
}

/// `NetFEState::SetupBuddyActionPopup(this, popup, name, flag, value)` (0x1ab478): fill the
/// popup `popup` (confirm style) with the actions on the buddy `name`: accept/ignore the
/// challenge or the plain action list, message/profile/block entries as the roster says, and
/// a cancel entry when `flag` is set; `value` goes to the option list's value word.
pub fn net_fe_state_setup_buddy_action_popup(
    c: &mut Cpu,
    this: u64,
    popup: u64,
    name: u64,
    flag: u64,
    value: u64,
) -> Flow {
    if popup == 0 {
        return Ok(());
    }
    let session = p4_session(c)?;
    let same_product = call(c, BUDDY_MAN_IS_SAME_PRODUCT, &[session, name])?;
    let session = p4_session(c)?;
    let options = sx(field(popup, POPUP_OPTION_LIST));
    let online = call(c, BUDDY_MAN_IS_ONLINE, &[session, name])?;
    // The buddy's name also becomes the lobby manager's peer name, through a temporary string.
    let lobby = c.lw(global(c, LOBBY_GP));
    p4_set_lobby_peer_name(c, lobby, name)?;
    c.sw(field(popup, POPUP_BUDDY_MODE), 2);
    c.sw(field(popup, POPUP_STYLE), 3);
    c.sw(field(popup, POPUP_BUDDY_NAME), name);
    let mut next: u64 = 0;
    if flag != 0 {
        c.sw(field(popup, POPUP_OPTION_LIST), 5);
        c.sw(field(popup, POPUP_TITLE_ID), 0x80b);
        call(
            c,
            C_FE_POPUP_CONFIRM_CFG_CLEAR_OPTION_CONFIRM,
            &[options, 0],
        )?;
        let session = p4_session(c)?;
        let challenger = call(c, BUDDY_MAN_HAS_CHALLENGER, &[session, name])?;
        let text = hash(
            c,
            if challenger != 0 {
                0x0046_2938
            } else {
                0x0046_2958
            },
        )?;
        call(
            c,
            C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
            &[options, 0, text],
        )?;
        next = 1;
    } else {
        // Challenge actions need an online buddy: of the same product, or one who challenged us.
        let challenge_actions = if online == 0 {
            false
        } else if same_product != 0 {
            true
        } else {
            let session = p4_session(c)?;
            call(c, BUDDY_MAN_HAS_CHALLENGER, &[session, name])? != 0
        };
        if challenge_actions {
            c.sw(field(options, 0), 4);
            call(
                c,
                C_FE_POPUP_CONFIRM_CFG_CLEAR_OPTION_CONFIRM,
                &[options, 0],
            )?;
            let session = p4_session(c)?;
            let challenger = call(c, BUDDY_MAN_HAS_CHALLENGER, &[session, name])?;
            let text = hash(
                c,
                if challenger != 0 {
                    0x0046_2938
                } else {
                    0x0046_2958
                },
            )?;
            call(
                c,
                C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
                &[options, 0, text],
            )?;
            next = 1;
            c.sw(field(options, POPUP_OPTION_DEFAULT), 0x80b);
        } else {
            c.sw(field(options, 0), 3);
            c.sw(field(options, POPUP_OPTION_DEFAULT), 0x80c);
        }
    }
    // Message entry.
    let session = p4_session(c)?;
    let has_message = call(c, BUDDY_MAN_HAS_MESSAGE_FROM, &[session, name])?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_CLEAR_OPTION_CONFIRM,
        &[options, next],
    )?;
    let text = hash(
        c,
        if has_message != 0 {
            0x0046_2970
        } else {
            0x0046_2988
        },
    )?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[options, next, text],
    )?;
    next += 1;
    // Buddy entry (add or remove).
    let session = p4_session(c)?;
    let is_buddy = call(c, BUDDY_MAN_IS_BUDDY, &[session, name])?;
    let app = c.lw(global(c, APP_GP));
    let buffer = sx(field(this, NETFE_TEXT_BUFFER_BUDDY));
    let (format, text) = if is_buddy != 0 {
        (0x0046_29a0, 0x0046_29c8)
    } else {
        (0x0046_29e8, 0x0046_2a08)
    };
    p4_format_name(c, app, buffer, format, name)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_CONFIRM_WIDE,
        &[options, next, buffer, 0],
    )?;
    let text = hash(c, text)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[options, next, text],
    )?;
    next += 1;
    // Block entry (block or unblock).
    let session = p4_session(c)?;
    let is_blocked = call(c, BUDDY_MAN_IS_BLOCKED, &[session, name])?;
    let app = c.lw(global(c, APP_GP));
    let buffer = sx(field(this, NETFE_TEXT_BUFFER_BLOCK));
    let (format, text) = if is_blocked != 0 {
        (0x0046_2a20, 0x0046_2a40)
    } else {
        (0x0046_2a58, 0x0046_2a78)
    };
    p4_format_name(c, app, buffer, format, name)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_CONFIRM_WIDE,
        &[options, next, buffer, 0],
    )?;
    let text = hash(c, text)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[options, next, text],
    )?;
    next += 1;
    // Cancel entry for the explicit action.
    if flag != 0 {
        call(
            c,
            C_FE_POPUP_CONFIRM_CFG_CLEAR_OPTION_CONFIRM,
            &[options, next],
        )?;
        let text = hash(c, 0x0046_2a90)?;
        call(
            c,
            C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
            &[options, next, text],
        )?;
    }
    c.sw(field(options, POPUP_OPTION_VALUE), value);
    c.sw(field(options, POPUP_OPTION_READY), 1);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `NetFEState::ReadOrSendMessage(this, name)` (0x1abb30): show the message waiting from the
/// buddy `name`, or open the keyboard to write one.
pub fn net_fe_state_read_or_send_message(c: &mut Cpu, this: u64, name: u64) -> Flow {
    let session = p4_session_clear_action(c, this)?;
    let has_message = call(c, BUDDY_MAN_HAS_MESSAGE_FROM, &[session, name])?;
    if has_message != 0 {
        let object = call(c, EA_MEM_ALLOC_NAMED, &[0x6fc, 0x0046_2aa8, 0x100, 0])?;
        let engine = c.lw(field(this, NETFE_ENGINE));
        let popup = call(
            c,
            C_FE_STATE_READ_MESSAGE_POPUP_CTOR,
            &[object, engine, this, name],
        )?;
        p4_push_popup(c, this, popup)?;
    } else {
        call(
            c,
            NET_FE_STATE_OPEN_KEYBOARD_STR,
            &[this, 0, name, 0x004a_1408, 0, 2, 0x3f],
        )?;
        let keyboard = c.lw(field(this, NETFE_KEYBOARD));
        c.sw(field(keyboard, 0x43c), 0);
        let keyboard = c.lw(field(this, NETFE_KEYBOARD));
        call(c, C_KEYBOARD_POPUP_SET_KEY_ENABLED, &[keyboard, 0x4b, 1, 2])?;
        let keyboard = c.lw(field(this, NETFE_KEYBOARD));
        call(
            c,
            C_KEYBOARD_POPUP_SET_FUNCTION_KEYS_ENABLED,
            &[keyboard, 1],
        )?;
        let keyboard = c.lw(field(this, NETFE_KEYBOARD));
        c.sw(field(keyboard, 0x438), 1);
    }
    Ok(())
}

/// `NetFEState::ToggleBlockUser(this, name, flag)` (0x1abc50): change the buddy `name`'s roster
/// entry (kind 1: blocked) with `flag`.
pub fn net_fe_state_toggle_block_user(c: &mut Cpu, this: u64, name: u64, flag: u64) -> Flow {
    let session = p4_session_clear_action(c, this)?;
    call(c, BUDDY_MAN_CHANGE_ROSTER_ENTRY, &[session, name, 1, flag])?;
    Ok(())
}

/// `NetFEState::ToggleMessengerBuddy(this, name, flag)` (0x1abe58): change the buddy `name`'s
/// roster entry (kind 0: buddy list) with `flag`.
pub fn net_fe_state_toggle_messenger_buddy(c: &mut Cpu, this: u64, name: u64, flag: u64) -> Flow {
    let session = p4_session_clear_action(c, this)?;
    call(c, BUDDY_MAN_CHANGE_ROSTER_ENTRY, &[session, name, 0, flag])?;
    Ok(())
}

/// `ToggleBlockUser` with the status word as a value: `(v0, status)`. `v0` is what the old body
/// leaves behind (the void `ChangeRosterEntry`'s stale answer, which no caller reads): zero here.
/// The status word starts at zero (the callers' private stack word was never initialised).
/// Built on the owned-status core of `BuddyMan_ChangeRosterEntry`; the pointer form above stays
/// for the register-level callers (it hands the caller's own word to the callee by address).
pub fn toggle_block_user_value(c: &mut Cpu, this: u64, name: u64) -> Res<(u64, u32)> {
    let session = p4_session_clear_action(c, this)?;
    let status = ssx3_game_dirtysock::tagsunk_23::buddy_man_change_roster_entry_value(
        c, session, name, 1, 0,
    )?;
    Ok((0, status))
}

/// `ToggleMessengerBuddy` with the status word as a value (see [`toggle_block_user_value`]).
pub fn toggle_messenger_buddy_value(c: &mut Cpu, this: u64, name: u64) -> Res<(u64, u32)> {
    let session = p4_session_clear_action(c, this)?;
    let status = ssx3_game_dirtysock::tagsunk_23::buddy_man_change_roster_entry_value(
        c, session, name, 0, 0,
    )?;
    Ok((0, status))
}

/// `NetFEState::OpenChallengePopup(this, name, event, extra, repeat)` (0x1abcd0): forward the
/// child event, then push the popup for the buddy `name`: a challenge received from them, or the
/// popup for the challenge we send (which also makes `name` the lobby manager's peer).
pub fn net_fe_state_open_challenge_popup(
    c: &mut Cpu,
    this: u64,
    name: u64,
    event: u64,
    extra: u64,
    repeat: u64,
) -> Flow {
    c.sw(field(this, NETFE_BUDDY_ACTION), 0);
    call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, extra])?;
    let first = c.lw(global(c, BUDDY_GP));
    let session = p4_session_from(c, first)?;
    let challenger = call(c, BUDDY_MAN_HAS_CHALLENGER, &[session, name])?;
    if challenger != 0 {
        let object = call(c, EA_MEM_ALLOC_NAMED, &[0x6d8, 0x0046_2ac8, 0x100, 0])?;
        let engine = c.lw(field(this, NETFE_ENGINE));
        let popup = call(
            c,
            C_FE_STATE_CHALLENGE_RECEIVED_POPUP_CTOR,
            &[object, engine, this, name],
        )?;
        c.sw(
            field(popup, POPUP_ID),
            if repeat == 0 { 0x801 } else { 0x834 },
        );
        p4_push_popup(c, this, popup)?;
    } else {
        call(c, EA_MEM_SET, &[0x0053_08b8, 0, 0x20])?;
        let lobby = c.lw(global(c, LOBBY_GP));
        c.sw(global(c, CHALLENGE_STATE_GP), 4);
        p4_set_lobby_peer_name(c, lobby, name)?;
        let object = call(c, EA_MEM_ALLOC_NAMED, &[0x6f0, 0x0046_2ae8, 0x100, 0])?;
        let engine = c.lw(field(this, NETFE_ENGINE));
        let popup = call(c, C_FE_STATE_CHALLENGE_POPUP_CTOR, &[object, engine, this])?;
        c.sw(
            field(popup, POPUP_ID),
            if repeat == 0 { 0x800 } else { 0x834 },
        );
        p4_push_popup(c, this, popup)?;
    }
    Ok(())
}

/// `NetFEState::ShowMaxBuddiesPopup(this)` (0x1abed8): the buddy list is full.
pub fn net_fe_state_show_max_buddies_popup(c: &mut Cpu, this: u64) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    c.sw(field(popup, POPUP_OPTION_LIST), 1);
    let options = sx(field(popup, POPUP_OPTION_LIST));
    let title = hash(c, TITLE_TEXT)?;
    call(
        c,
        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
        &[options, 0, title],
    )?;
    let message = hash(c, 0x0046_2b00)?;
    c.sw(field(popup, POPUP_TITLE_ID), 0x845);
    c.sw(field(popup, POPUP_MESSAGE_TEXT), message);
    c.sw(field(popup, POPUP_MESSAGE_KIND), 3);
    c.sw(field(popup, POPUP_STYLE), 6);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

// CANDIDATE 0x001ab178 net_fe_state_show_challenge_error_popup_a NetFEState_ShowChallengeErrorPopup
adapter_void!(
    net_fe_state_show_challenge_error_popup_a | c,
    a | net_fe_state_show_challenge_error_popup(c, a[0], a[1])
);
// CANDIDATE 0x001ab288 net_fe_state_show_session_lost_popup_a NetFEState_ShowSessionLostPopup
adapter_void!(
    net_fe_state_show_session_lost_popup_a | c,
    a | net_fe_state_show_session_lost_popup(c, a[0], a[1])
);
// CANDIDATE 0x001ab370 net_fe_state_show_buddy_action_popup_a NetFEState_ShowBuddyActionPopup
adapter_void!(
    net_fe_state_show_buddy_action_popup_a | c,
    a | net_fe_state_show_buddy_action_popup(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001ab3d0 net_fe_state_refresh_buddy_action_popup_a NetFEState_RefreshBuddyActionPopup
adapter_void!(
    net_fe_state_refresh_buddy_action_popup_a | c,
    a | net_fe_state_refresh_buddy_action_popup(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001ab478 net_fe_state_setup_buddy_action_popup_a NetFEState_SetupBuddyActionPopup
adapter_void!(
    net_fe_state_setup_buddy_action_popup_a | c,
    a | net_fe_state_setup_buddy_action_popup(c, a[0], a[1], a[2], a[3], a[4])
);
// CANDIDATE 0x001abb30 net_fe_state_read_or_send_message_a NetFEState_ReadOrSendMessage
adapter_void!(
    net_fe_state_read_or_send_message_a | c,
    a | net_fe_state_read_or_send_message(c, a[0], a[1])
);
// CANDIDATE 0x001abc50 net_fe_state_toggle_block_user_a NetFEState_ToggleBlockUser
adapter_void!(
    net_fe_state_toggle_block_user_a | c,
    a | net_fe_state_toggle_block_user(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001abcd0 net_fe_state_open_challenge_popup_a NetFEState_OpenChallengePopup
adapter_void!(
    net_fe_state_open_challenge_popup_a | c,
    a | net_fe_state_open_challenge_popup(c, a[0], a[1], a[2], a[3], a[4])
);
// CANDIDATE 0x001abe58 net_fe_state_toggle_messenger_buddy_a NetFEState_ToggleMessengerBuddy
adapter_void!(
    net_fe_state_toggle_messenger_buddy_a | c,
    a | net_fe_state_toggle_messenger_buddy(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001abed8 net_fe_state_show_max_buddies_popup_a NetFEState_ShowMaxBuddiesPopup
adapter_void!(
    net_fe_state_show_max_buddies_popup_a | c,
    a | net_fe_state_show_max_buddies_popup(c, a[0])
);

// ---- cFEStateOnlineAgreement: the membership agreement screen (online sign-up) ----

/// Vtable word of the agreement state (a `cFEStateNet` subclass).
const AGREEMENT_VTABLE: u32 = 0x8;
/// The agreement state's vtable.
const AGREEMENT_VTABLE_ADDRESS: u32 = 0x0046_ac38;
/// State kind word the constructors with an engine store.
const AGREEMENT_KIND: u32 = 0xc;
const AGREEMENT_KIND_ID: u32 = 0x43;
/// The UI engine the state was created with.
const AGREEMENT_ENGINE: u32 = 0x10;
/// The sign-up step the agreement was opened from (0x12 login .. 0x16 create step 2).
const AGREEMENT_RETURN_STATE: u32 = 0x18;
/// The agreement's UI screen.
const AGREEMENT_SCREEN: u32 = 0x40;
/// Table of the agreement text ids (`count` words, allocated by `LoadTermsText`).
const AGREEMENT_TEXT_LIST: u32 = 0x6d0;
const AGREEMENT_TEXT_COUNT: u32 = 0x6d4;
/// Index of the next text id the scroll text shows.
const AGREEMENT_TEXT_NEXT: u32 = 0x6d8;
/// Number of text ids in the table.
const AGREEMENT_TERMS_COUNT: u32 = 0xb2;
/// A widget's name hash and flag word, and a text object's flag word.
const AGREEMENT_ITEM_HASH: u32 = 0x38;
const AGREEMENT_ITEM_FLAGS: u32 = 0x14;
const AGREEMENT_TEXT_FLAGS: u32 = 0x90;
/// Fields of the agreement slider widget.
const AGREEMENT_SLIDER_UP: u32 = 0x7c;
const AGREEMENT_SLIDER_DOWN: u32 = 0x80;
const AGREEMENT_SLIDER_OUTLINE: u32 = 0x84;
const AGREEMENT_SLIDER_TOP_LABEL: u32 = 0x8c;
const AGREEMENT_SLIDER_BOTTOM_LABEL: u32 = 0xa5;
/// The scroll text's back link to the slider.
const AGREEMENT_SCROLL_SLIDER: u32 = 0xb8;
/// A help popup's title hash.
const AGREEMENT_POPUP_TITLE: u32 = 0x54;
/// Vtable slots (offset of `{delta, function}`).
const AGREEMENT_SLOT_STATE_SETUP: u32 = 0x100;
const AGREEMENT_SLOT_SET_FOCUS: u32 = 0x38;
const AGREEMENT_SLOT_SET_VISIBLE: u32 = 0x48;
/// The longest label (plus its terminator) the slider fields hold.
const AGREEMENT_LABEL_LIMIT: u64 = 0x19;
/// Constant strings in `.rodata`.
const AGREEMENT_STR_SCREEN: u32 = 0x0046_5568;
const AGREEMENT_STR_MENU: u32 = 0x0046_5580;
const AGREEMENT_STR_SCROLL: u32 = 0x0046_5710;
const AGREEMENT_STR_TOP_ARROW: u32 = 0x0046_5720;
const AGREEMENT_STR_BOTTOM_ARROW: u32 = 0x0046_5730;
const AGREEMENT_STR_SLIDER: u32 = 0x0046_19b8;
const AGREEMENT_STR_UP_ARROW: u32 = 0x0046_19c8;
const AGREEMENT_STR_DOWN_ARROW: u32 = 0x0046_19d8;
const AGREEMENT_STR_OUTLINE: u32 = 0x0046_19e8;
const AGREEMENT_STR_HELP_TITLE: u32 = 0x0046_5778;
const AGREEMENT_STR_HELP_BODY: u32 = 0x0046_5798;
const AGREEMENT_STR_HELP_SCROLL: u32 = 0x0046_57c0;
const AGREEMENT_STR_HELP_PREVIOUS: u32 = 0x0046_14e8;
/// Allocation names of the agreement's neighbouring states and of its text table.
const AGREEMENT_TAG_LOGIN: u32 = 0x0046_5740;
const AGREEMENT_TAG_CREATE_STEP1: u32 = 0x0046_2ed0;
const AGREEMENT_TAG_CREATE_STEP2: u32 = 0x0046_4848;
const AGREEMENT_TAG_WORLD: u32 = 0x0046_11a8;
const AGREEMENT_TAG_TERMS: u32 = 0x0046_4860;

/// `cFEStateOnlineAgreement::cFEStateOnlineAgreement(this, engine, parent)` (0x1c03d0): the
/// `NetFEState` base (the engine and parent forwarded as they came in), the agreement's vtable
/// and kind, and an empty text table. Returns `this`.
pub fn cfe_state_online_agreement_ctor_2(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    parent: u64,
) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, engine, parent])?;
    c.sw(field(this, AGREEMENT_KIND), u64::from(AGREEMENT_KIND_ID));
    c.sw(
        field(this, AGREEMENT_VTABLE),
        u64::from(AGREEMENT_VTABLE_ADDRESS),
    );
    c.sw(field(this, AGREEMENT_TEXT_LIST), 0);
    c.sw(field(this, AGREEMENT_TEXT_NEXT), 0);
    Ok(this)
}

/// `cFEStateOnlineAgreement::cFEStateOnlineAgreement(this, engine)` (0x1c0418): as above with a
/// null parent.
pub fn c_fe_state_online_agreement_ctor(c: &mut Cpu, this: u64, engine: u64) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, engine, 0])?;
    c.sw(field(this, AGREEMENT_KIND), u64::from(AGREEMENT_KIND_ID));
    c.sw(
        field(this, AGREEMENT_VTABLE),
        u64::from(AGREEMENT_VTABLE_ADDRESS),
    );
    c.sw(field(this, AGREEMENT_TEXT_LIST), 0);
    c.sw(field(this, AGREEMENT_TEXT_NEXT), 0);
    Ok(this)
}

/// `cFEStateOnlineAgreement::cFEStateOnlineAgreement(this)` (0x1c0460): no engine, no parent,
/// and the kind word is left as the base constructor set it.
pub fn cfe_online_agreement_ctor_3(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, 0, 0])?;
    c.sw(field(this, AGREEMENT_TEXT_LIST), 0);
    c.sw(
        field(this, AGREEMENT_VTABLE),
        u64::from(AGREEMENT_VTABLE_ADDRESS),
    );
    c.sw(field(this, AGREEMENT_TEXT_NEXT), 0);
    Ok(this)
}

/// `cFEStateOnlineAgreement::Init(this)` (0x1c04a8): create the agreement screen, start its
/// first frame and fill the text table, then flag the agreement menu object.
pub fn fe_state_online_agreement_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, AGREEMENT_ENGINE));
    let name = hash(c, AGREEMENT_STR_SCREEN)?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    c.sw(field(this, AGREEMENT_SCREEN), screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
        call(c, C_FE_STATE_ONLINE_AGREEMENT_LOAD_TERMS_TEXT, &[this])?;
    }
    let name = hash(c, AGREEMENT_STR_MENU)?;
    let screen = c.lw(field(this, AGREEMENT_SCREEN));
    let menu = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if menu != 0 {
        let flags = c.lw(field(menu, AGREEMENT_TEXT_FLAGS));
        c.sw(field(menu, AGREEMENT_TEXT_FLAGS), flags | 8);
    }
    Ok(())
}

/// One run of the agreement's text-id table.
#[derive(Clone, Copy)]
enum P5TermsRun {
    /// `kT_TOS%03d` for the numbers `start..end`.
    Numbered(u32, u32),
    /// The id named by one constant string.
    Literal(u32),
}

/// The 178 text ids in table order: numbered paragraphs and the lettered ones in between.
const P5_TERMS_RUNS: &[P5TermsRun] = &[
    P5TermsRun::Numbered(0, 116),
    P5TermsRun::Literal(0x0046_55a0),
    P5TermsRun::Numbered(116, 118),
    P5TermsRun::Literal(0x0046_55b0),
    P5TermsRun::Literal(0x0046_55c0),
    P5TermsRun::Literal(0x0046_55d0),
    P5TermsRun::Literal(0x0046_55e0),
    P5TermsRun::Literal(0x0046_55f0),
    P5TermsRun::Numbered(122, 125),
    P5TermsRun::Literal(0x0046_5600),
    P5TermsRun::Literal(0x0046_5610),
    P5TermsRun::Literal(0x0046_5620),
    P5TermsRun::Literal(0x0046_5630),
    P5TermsRun::Numbered(126, 129),
    P5TermsRun::Literal(0x0046_5640),
    P5TermsRun::Literal(0x0046_5650),
    P5TermsRun::Literal(0x0046_5660),
    P5TermsRun::Literal(0x0046_5670),
    P5TermsRun::Literal(0x0046_5680),
    P5TermsRun::Literal(0x0046_5690),
    P5TermsRun::Literal(0x0046_56a0),
    P5TermsRun::Literal(0x0046_56b0),
    P5TermsRun::Literal(0x0046_56c0),
    P5TermsRun::Literal(0x0046_56d0),
    P5TermsRun::Literal(0x0046_56e0),
    P5TermsRun::Numbered(131, 154),
    P5TermsRun::Literal(0x0046_56f0),
    P5TermsRun::Literal(0x0046_5700),
    P5TermsRun::Numbered(158, 166),
];

/// Store the next text id at `index` of the table the state points at now (the table pointer is
/// read again for every entry, as the old body did).
fn p5_terms_store(c: &mut Cpu, this: u64, index: u32, id: u32) {
    let list = c.lw(field(this, AGREEMENT_TEXT_LIST));
    c.sw((index << 2).wrapping_add(list as u32), u64::from(id));
}

/// `cFEStateOnlineAgreement::LoadTermsText(this)` (0x1c0540): free the old text table, allocate
/// a new one and fill it with the hashes of the agreement's text names. The names are hashed
/// natively (`ui_boundaries::str_hash*`), so the old body's `sprintf` into its stack buffer and
/// its 178 `GetHashValue32` calls are gone; only the free and the allocation stay guest calls.
pub fn c_fe_state_online_agreement_load_terms_text(c: &mut Cpu, this: u64) -> Flow {
    c.sw(
        field(this, AGREEMENT_TEXT_COUNT),
        u64::from(AGREEMENT_TERMS_COUNT),
    );
    let old = c.lw(field(this, AGREEMENT_TEXT_LIST));
    if old != 0 {
        call(c, EA_MEM_FREE, &[old])?;
        c.sw(field(this, AGREEMENT_TEXT_LIST), 0);
    }
    let count = c.lw(field(this, AGREEMENT_TEXT_COUNT));
    if count == 0 {
        return Ok(());
    }
    let list = call(
        c,
        OPERATOR_NEW_NAMED,
        &[
            sx((count as u32) << 2),
            u64::from(AGREEMENT_TAG_TERMS),
            0x100,
            0,
        ],
    )?;
    c.sw(field(this, AGREEMENT_TEXT_LIST), list);
    let mut index = 0u32;
    for run in P5_TERMS_RUNS {
        match *run {
            P5TermsRun::Numbered(start, end) => {
                for number in start..end {
                    let name = format!("kT_TOS{number:03}");
                    let id = crate::ui_boundaries::str_hash_bytes(name.as_bytes());
                    p5_terms_store(c, this, index, id);
                    index += 1;
                }
            }
            P5TermsRun::Literal(name) => {
                let id = crate::ui_boundaries::str_hash(c, name);
                p5_terms_store(c, this, index, id);
                index += 1;
            }
        }
    }
    Ok(())
}

/// `cFEStateOnlineAgreement::~cFEStateOnlineAgreement(this, flags)` (0x1c0a28): free the text
/// table, then the `NetFEState` destructor with the deletion flags.
pub fn cfe_state_online_agreement_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(
        field(this, AGREEMENT_VTABLE),
        u64::from(AGREEMENT_VTABLE_ADDRESS),
    );
    let list = c.lw(field(this, AGREEMENT_TEXT_LIST));
    if list != 0 {
        call(c, EA_MEM_FREE, &[list])?;
        c.sw(field(this, AGREEMENT_TEXT_LIST), 0);
    }
    call(c, NET_FE_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEStateOnlineAgreement::Update(this)` (0x1c0a80): while text ids are left, feed the next one
/// to the scroll text; then the `NetFEState` update.
pub fn c_fe_state_online_agreement_update(c: &mut Cpu, this: u64) -> Flow {
    let next = c.lw(field(this, AGREEMENT_TEXT_NEXT));
    let count = c.lw(field(this, AGREEMENT_TEXT_COUNT));
    if next < count && c.lw(field(this, AGREEMENT_TEXT_LIST)) != 0 {
        let name = hash(c, AGREEMENT_STR_SCROLL)?;
        let screen = c.lw(field(this, AGREEMENT_SCREEN));
        let text = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
        if text != 0 {
            let next = c.lw(field(this, AGREEMENT_TEXT_NEXT));
            let list = c.lw(field(this, AGREEMENT_TEXT_LIST));
            c.sw(
                field(this, AGREEMENT_TEXT_NEXT),
                sx((next as u32).wrapping_add(1)),
            );
            let id = c.lw(((next as u32) << 2).wrapping_add(list as u32));
            call(c, C_UI_TEXT_SCROLL_SET_TEXT_ID, &[text, id])?;
        }
    }
    call(c, NET_FE_STATE_UPDATE, &[this])?;
    Ok(())
}

/// `cFEStateOnlineAgreement::OnWidgetNotify(this, widget, event)` (0x1c0b08): the answer is
/// 0x100 for event 9 (compared whole), else 0x101.
pub fn fe_state_online_agreement_on_widget_notify(event: u64) -> u64 {
    if event == 9 { 0x100 } else { 0x101 }
}

/// Look up a named object of the state's screen.
fn p5_find(c: &mut Cpu, this: u64, name: u32) -> Res<u64> {
    let name = hash(c, name)?;
    let screen = c.lw(field(this, AGREEMENT_SCREEN));
    call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])
}

/// Copy a label into a slider field when it fits (fewer than 25 characters, compared whole),
/// else leave the field empty.
fn p5_copy_label(c: &mut Cpu, slider: u64, offset: u32, label: u32) -> Flow {
    let length = call(c, STRLEN, &[u64::from(label)])?;
    if length < AGREEMENT_LABEL_LIMIT {
        call(c, STRCPY, &[sx(field(slider, offset)), u64::from(label)])?;
    } else {
        c.sb(field(slider, offset), 0);
    }
    Ok(())
}

/// `cFEStateOnlineAgreement::TransitionIn(this)` (0x1c0b20): run the state's setup slot, wire the
/// slider to its arrows, outline and labels, link the scroll text back to it and focus it.
/// Always answers true.
pub fn cfe_online_agreement_transition_in(c: &mut Cpu, this: u64) -> Res<u64> {
    let (setup_this, setup) = virtual_target(c, this, AGREEMENT_VTABLE, AGREEMENT_SLOT_STATE_SETUP);
    call(c, setup, &[setup_this])?;
    let slider = p5_find(c, this, AGREEMENT_STR_SLIDER)?;
    let up = p5_find(c, this, AGREEMENT_STR_UP_ARROW)?;
    let down = p5_find(c, this, AGREEMENT_STR_DOWN_ARROW)?;
    let outline = p5_find(c, this, AGREEMENT_STR_OUTLINE)?;
    c.sw(field(slider, AGREEMENT_SLIDER_UP), up);
    c.sw(field(slider, AGREEMENT_SLIDER_DOWN), down);
    p5_copy_label(
        c,
        slider,
        AGREEMENT_SLIDER_TOP_LABEL,
        AGREEMENT_STR_TOP_ARROW,
    )?;
    // The old body copies the bottom label twice.
    p5_copy_label(
        c,
        slider,
        AGREEMENT_SLIDER_BOTTOM_LABEL,
        AGREEMENT_STR_BOTTOM_ARROW,
    )?;
    p5_copy_label(
        c,
        slider,
        AGREEMENT_SLIDER_BOTTOM_LABEL,
        AGREEMENT_STR_BOTTOM_ARROW,
    )?;
    c.sw(field(slider, AGREEMENT_SLIDER_OUTLINE), outline);
    let scroll = p5_find(c, this, AGREEMENT_STR_SCROLL)?;
    c.sw(field(scroll, AGREEMENT_SCROLL_SLIDER), slider);
    call(c, C_UI_TEXT_SCROLL_SET_NAV_BUTTONS, &[scroll, 1])?;
    let (focus_this, focus) = virtual_target(c, scroll, AGREEMENT_VTABLE, AGREEMENT_SLOT_SET_FOCUS);
    call(c, focus, &[focus_this, 1])?;
    if slider != 0 {
        let (visible_this, visible) =
            virtual_target(c, slider, AGREEMENT_VTABLE, AGREEMENT_SLOT_SET_VISIBLE);
        call(c, visible, &[visible_this, 1])?;
    }
    Ok(1)
}

/// `cFEStateOnlineAgreement::OnWidgetCreated(this, widget)` (0x1c0ce0): flag the slider widget.
pub fn c_fe_state_online_agreement_on_widget_created(c: &mut Cpu, _this: u64, widget: u64) -> Flow {
    let item = c.lw(field(widget, AGREEMENT_ITEM_HASH));
    let slider = hash(c, AGREEMENT_STR_SLIDER)?;
    if item == slider {
        let flags = c.lw(field(widget, AGREEMENT_ITEM_FLAGS));
        c.sw(field(widget, AGREEMENT_ITEM_FLAGS), flags | 1);
    }
    Ok(())
}

/// Open the next sign-up state: allocate it, construct it with the engine (and, for create step
/// 1, a flag) and hand it to `GotoNextState`.
fn p5_open_state(
    c: &mut Cpu,
    this: u64,
    size: u64,
    tag: u32,
    constructor: u32,
    flag: Option<u64>,
) -> Flow {
    let memory = call(c, EA_MEM_ALLOC_NAMED, &[size, u64::from(tag), 0, 0])?;
    let engine = c.lw(field(this, AGREEMENT_ENGINE));
    let state = match flag {
        Some(flag) => call(c, constructor, &[memory, engine, flag])?,
        None => call(c, constructor, &[memory, engine])?,
    };
    call(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, state])?;
    Ok(())
}

/// `cFEStateOnlineAgreement::OnWidgetAction(this, widget, event)` (0x1c0d28): events 5 and 6
/// (accept/decline) continue to the sign-up step the agreement came from (the old body's jump
/// table at 0x465760: 0x12 login, 0x13 or anything else the net world, 0x14 and 0x15 create
/// step 1 with flag 1 and 0, 0x16 create step 2); other events go to the `NetFEState` handler.
/// Nothing happens without a widget.
pub fn c_fe_state_online_agreement_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    event: u64,
) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    if !(5..7).contains(&event) {
        call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, event])?;
        return Ok(());
    }
    let state = c.lw(field(this, AGREEMENT_RETURN_STATE));
    let index = sx((state as u32).wrapping_sub(0x12));
    match if index < 5 { index } else { 1 } {
        0 => p5_open_state(
            c,
            this,
            0x6d4,
            AGREEMENT_TAG_LOGIN,
            C_FE_STATE_LOGIN_CTOR,
            None,
        ),
        1 => p5_open_state(
            c,
            this,
            0x6d0,
            AGREEMENT_TAG_WORLD,
            C_FE_STATE_NET_SSX_WORLD_CTOR,
            None,
        ),
        2 => p5_open_state(
            c,
            this,
            0x6f4,
            AGREEMENT_TAG_CREATE_STEP1,
            C_FE_STATE_CREATE_STEP1_CTOR,
            Some(1),
        ),
        3 => p5_open_state(
            c,
            this,
            0x6f4,
            AGREEMENT_TAG_CREATE_STEP1,
            C_FE_STATE_CREATE_STEP1_CTOR,
            Some(0),
        ),
        _ => p5_open_state(
            c,
            this,
            0x6e0,
            AGREEMENT_TAG_CREATE_STEP2,
            C_FE_STATE_CREATE_STEP2_CTOR,
            None,
        ),
    }
}

/// `cFEStateOnlineAgreement` slot 31 (0x1c0e88): forwards the whole call (`this`, message,
/// parameter and the fourth argument register) to `NetFEState::HandleNetEvent` and answers what
/// it answers.
pub fn cfe_online_agreement_v31(
    c: &mut Cpu,
    this: u64,
    message: u64,
    parameter: u64,
    extra: u64,
) -> Res<u64> {
    call(
        c,
        NET_FE_STATE_HANDLE_NET_EVENT,
        &[this, message, parameter, extra],
    )
}

/// `cFEStateOnlineAgreement` slot 25 (0x1c0ea8): configure the agreement's help popup (two
/// buttons, title, body and the two button helps).
pub fn fe_state_online_agreement_v25(c: &mut Cpu, _this: u64, popup: u64) -> Flow {
    call(c, C_FE_STATE_NET_HELP_POPUP_SET_NUM_BUTTONS, &[popup, 2])?;
    let title = hash(c, AGREEMENT_STR_HELP_TITLE)?;
    c.sw(field(popup, AGREEMENT_POPUP_TITLE), title);
    let body = hash(c, AGREEMENT_STR_HELP_BODY)?;
    call(
        c,
        C_FE_STATE_NET_HELP_POPUP_SET_BODY_TEXT,
        &[popup, 0, body],
    )?;
    let scroll = hash(c, AGREEMENT_STR_HELP_SCROLL)?;
    call(
        c,
        C_FE_STATE_NET_HELP_POPUP_SET_BUTTON_HELP,
        &[popup, 0, scroll, 8],
    )?;
    let previous = hash(c, AGREEMENT_STR_HELP_PREVIOUS)?;
    call(
        c,
        C_FE_STATE_NET_HELP_POPUP_SET_BUTTON_HELP,
        &[popup, 1, previous, 1],
    )?;
    Ok(())
}

// CANDIDATE 0x001c03d0 cfe_state_online_agreement_ctor_2_a cFEStateOnlineAgreement_ctor_2
adapter_ret!(
    cfe_state_online_agreement_ctor_2_a | c,
    a | cfe_state_online_agreement_ctor_2(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001c0418 c_fe_state_online_agreement_ctor_a cFEStateOnlineAgreement_ctor
adapter_ret!(
    c_fe_state_online_agreement_ctor_a | c,
    a | c_fe_state_online_agreement_ctor(c, a[0], a[1])
);
// CANDIDATE 0x001c0460 cfe_online_agreement_ctor_3_a cFEStateOnlineAgreement_ctor_3
adapter_ret!(
    cfe_online_agreement_ctor_3_a | c,
    a | cfe_online_agreement_ctor_3(c, a[0])
);
// CANDIDATE 0x001c04a8 fe_state_online_agreement_init_a cFEStateOnlineAgreement_Init
adapter_void!(
    fe_state_online_agreement_init_a | c,
    a | fe_state_online_agreement_init(c, a[0])
);
// CANDIDATE 0x001c0540 c_fe_state_online_agreement_load_terms_text_a cFEStateOnlineAgreement_LoadTermsText
adapter_void!(
    c_fe_state_online_agreement_load_terms_text_a | c,
    a | c_fe_state_online_agreement_load_terms_text(c, a[0])
);
// CANDIDATE 0x001c0a28 cfe_state_online_agreement_dtor_a cFEStateOnlineAgreement_dtor
adapter_void!(
    cfe_state_online_agreement_dtor_a | c,
    a | cfe_state_online_agreement_dtor(c, a[0], a[1])
);
// CANDIDATE 0x001c0a80 c_fe_state_online_agreement_update_a cFEStateOnlineAgreement_Update
adapter_void!(
    c_fe_state_online_agreement_update_a | c,
    a | c_fe_state_online_agreement_update(c, a[0])
);
// CANDIDATE 0x001c0b08 fe_state_online_agreement_on_widget_notify_a cFEStateOnlineAgreement_OnWidgetNotify
adapter_leaf_ret!(
    fe_state_online_agreement_on_widget_notify_a | _c,
    a | fe_state_online_agreement_on_widget_notify(a[2])
);
// CANDIDATE 0x001c0b20 cfe_online_agreement_transition_in_a cFEStateOnlineAgreement_TransitionIn
adapter_ret!(
    cfe_online_agreement_transition_in_a | c,
    a | cfe_online_agreement_transition_in(c, a[0])
);
// CANDIDATE 0x001c0ce0 c_fe_state_online_agreement_on_widget_created_a cFEStateOnlineAgreement_OnWidgetCreated
adapter_void!(
    c_fe_state_online_agreement_on_widget_created_a | c,
    a | c_fe_state_online_agreement_on_widget_created(c, a[0], a[1])
);
// CANDIDATE 0x001c0d28 c_fe_state_online_agreement_on_widget_action_a cFEStateOnlineAgreement_OnWidgetAction
adapter_void!(
    c_fe_state_online_agreement_on_widget_action_a | c,
    a | c_fe_state_online_agreement_on_widget_action(c, a[0], a[1], a[2])
);
// CANDIDATE 0x001c0e88 cfe_online_agreement_v31_a cFEStateOnlineAgreement_v31
adapter_ret!(
    cfe_online_agreement_v31_a | c,
    a | cfe_online_agreement_v31(c, a[0], a[1], a[2], a[3])
);
// CANDIDATE 0x001c0ea8 fe_state_online_agreement_v25_a cFEStateOnlineAgreement_v25
adapter_void!(
    fe_state_online_agreement_v25_a | c,
    a | fe_state_online_agreement_v25(c, a[0], a[1])
);

// ---- PS2SoundManager_Init (0x002a8cb0) ----

/// The sound manager's voice buffer: size, allocation tag and the library's buffer flags.
const SND_BUFFER_SIZE: u32 = 0x3_2000;
const SND_BUFFER_TAG: u32 = 0x0048_3158;
const SND_INIT_FLAGS: u32 = 0x8_0303;
const SND_INIT: u32 = 0x003b_5158;
const SND_START_TIMER_SERVICE: u32 = 0x003b_5478;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SM_VOICE_COUNT: u32 = 32;
/// The vtable slot (`+0x10`) the sound system's own initialiser sits in.
const SM_SLOT_INIT: u32 = 0x10;

/// `PS2SoundManager::Init(this, arg)` (0x2a8cb0): allocate the voice buffer, start the timer
/// service, run the virtual initialiser, register the buffer with the sound library, chain the 32
/// voice slots into the free list and record the SPU's largest free block. The free-block figure
/// is an owned result (`SND_SpuMemGetFree` under the sound lock: the lock calls stay guest calls,
/// the state block is read natively); the old frame's `int t = 0` is the core's initial value.
pub fn ps2_sound_manager_init(c: &mut Cpu, this: u64, arg: u64) -> Flow {
    let buffer = call(
        c,
        OPERATOR_NEW_NAMED,
        &[u64::from(SND_BUFFER_SIZE), u64::from(SND_BUFFER_TAG), 0, 0],
    )?;
    with_ps2_sound_manager(c, this as u32, |m| m.sound_heap = buffer as u32);
    call(c, SND_START_TIMER_SERVICE, &[])?;
    let (adjusted, target) = virtual_target(c, this, 0, SM_SLOT_INIT);
    call(c, target, &[adjusted, arg])?;
    let buffer = read_ps2_sound_manager(c, this as u32, |m| sx(m.sound_heap));
    call(
        c,
        SND_INIT,
        &[
            buffer,
            u64::from(SND_BUFFER_SIZE),
            u64::from(SND_INIT_FLAGS),
        ],
    )?;
    with_ps2_sound_manager(c, this as u32, |m| {
        m.free_node_head = -1;
        m.unused_node_head = (SM_VOICE_COUNT - 1) as i32;
        for (index, node) in m.nodes.iter_mut().enumerate().rev() {
            node.index = index as i32;
            node.low_addr = -1;
            node.high_addr = -1;
            node.size = 0;
            node.state = 0;
            node.next = (index as i32).wrapping_sub(1);
        }
        m.mem_load_limited = 0;
    });
    call(c, SND_LOCK, &[])?;
    let (largest, result) = ssx3_game_sys::snd_chan::spu_mem_get_free_value(c, 0)?;
    call(c, SND_UNLOCK, &[])?;
    with_ps2_sound_manager(c, this as u32, |m| {
        m.main_mem_high_addr = largest.wrapping_add(result) as i32;
    });
    Ok(())
}

adapter_void!(
    ps2_sound_manager_init_a | c,
    a | ps2_sound_manager_init(c, a[0], a[1])
);

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_8cb0,
        ps2_sound_manager_init_a,
        "PS2SoundManager_Init",
    ),
    (0x001a_8500, net_fe_state_base_ctor_a, "NetFEState_ctor"),
    (0x001a_85d0, net_fe_state_base_dtor_a, "NetFEState_dtor"),
    (0x001a_8768, net_fe_state_init_a, "NetFEState_Init"),
    (0x001a_8770, net_fe_state_update_a, "NetFEState_Update"),
    (
        0x001a_87d0,
        net_fe_state_on_activate_a,
        "NetFEState_OnActivate",
    ),
    (
        0x001a_8828,
        net_fe_state_transition_in_a,
        "NetFEState_TransitionIn",
    ),
    (0x001a_8830, net_fe_state_v32_a, "NetFEState_v32"),
    (0x001a_89b0, net_fe_state_v26_a, "NetFEState_v26"),
    (
        0x001a_8a40,
        net_fe_state_goto_next_state_a,
        "NetFEState_GotoNextState",
    ),
    (
        0x001a_8ae8,
        net_fe_state_queue_net_event_a,
        "NetFEState_QueueNetEvent",
    ),
    (
        0x001a_8f98,
        net_fe_state_on_net_timeout_a,
        "NetFEState_OnNetTimeout",
    ),
    (
        0x001a_9090,
        net_fe_state_open_keyboard_str_a,
        "NetFEState_OpenKeyboardStr",
    ),
    (
        0x001a_90f0,
        net_fe_state_open_keyboard_wstr_a,
        "NetFEState_OpenKeyboardWStr",
    ),
    (
        0x001a_9150,
        net_fe_state_open_keyboard_text_id_a,
        "NetFEState_OpenKeyboardTextId",
    ),
    (
        0x001a_91b0,
        net_fe_state_create_keyboard_popup_a,
        "NetFEState_CreateKeyboardPopup",
    ),
    (
        0x001a_9268,
        net_fe_state_on_messenger_popup_event_a,
        "NetFEState_OnMessengerPopupEvent",
    ),
    (
        0x001a_92d8,
        net_fe_state_on_challenge_popup_event_a,
        "NetFEState_OnChallengePopupEvent",
    ),
    (
        0x001a_93d0,
        net_fe_state_on_child_event_default_a,
        "NetFEState_OnChildEventDefault",
    ),
    (
        0x001a_9438,
        net_fe_state_on_mem_card_login_popup_event_a,
        "NetFEState_OnMemCardLoginPopupEvent",
    ),
    (
        0x001a_94e0,
        net_fe_state_on_keyboard_popup_event_a,
        "NetFEState_OnKeyboardPopupEvent",
    ),
    (
        0x001a_9578,
        net_fe_state_on_session_lost_popup_event_a,
        "NetFEState_OnSessionLostPopupEvent",
    ),
    (
        0x001a_9638,
        net_fe_state_on_child_event_ignore_close_a,
        "NetFEState_OnChildEventIgnoreClose",
    ),
    (
        0x001a_9668,
        net_fe_state_on_disconnected_popup_event_a,
        "NetFEState_OnDisconnectedPopupEvent",
    ),
    (
        0x001a_9710,
        net_fe_state_on_net_interrupted_popup_event_a,
        "NetFEState_OnNetInterruptedPopupEvent",
    ),
    (
        0x001a_97b8,
        net_fe_state_on_child_event_a,
        "NetFEState_OnChildEvent",
    ),
    (
        0x001a_9890,
        net_fe_state_set_selected_user_a,
        "NetFEState_SetSelectedUser",
    ),
    (
        0x001a_98b0,
        net_fe_state_get_selected_user_a,
        "NetFEState_GetSelectedUser",
    ),
    (
        0x001a_98b8,
        net_fe_state_make_password_mask_a,
        "NetFEState_MakePasswordMask",
    ),
    (
        0x001a_9930,
        net_fe_state_show_disconnected_popup_a,
        "NetFEState_ShowDisconnectedPopup",
    ),
    (
        0x001a_9a18,
        net_fe_state_fill_yes_no_list_a,
        "NetFEState_FillYesNoList",
    ),
    (
        0x001a_9ab8,
        net_fe_state_fill_on_off_list_a,
        "NetFEState_FillOnOffList",
    ),
    (
        0x001a_9b58,
        net_fe_state_open_messenger_a,
        "NetFEState_OpenMessenger",
    ),
    (0x001a_9c50, net_fe_state_get_popup_a, "NetFEState_GetPopup"),
    (
        0x001a_a9b0,
        net_fe_state_update_message_hints_a,
        "NetFEState_UpdateMessageHints",
    ),
    (
        0x001a_b108,
        net_fe_state_show_wait_player_popup_a,
        "NetFEState_ShowWaitPlayerPopup",
    ),
    (
        0x001a_b178,
        net_fe_state_show_challenge_error_popup_a,
        "NetFEState_ShowChallengeErrorPopup",
    ),
    (
        0x001a_b288,
        net_fe_state_show_session_lost_popup_a,
        "NetFEState_ShowSessionLostPopup",
    ),
    (
        0x001a_b370,
        net_fe_state_show_buddy_action_popup_a,
        "NetFEState_ShowBuddyActionPopup",
    ),
    (
        0x001a_b3d0,
        net_fe_state_refresh_buddy_action_popup_a,
        "NetFEState_RefreshBuddyActionPopup",
    ),
    (
        0x001a_bb30,
        net_fe_state_read_or_send_message_a,
        "NetFEState_ReadOrSendMessage",
    ),
    (
        0x001a_bc50,
        net_fe_state_toggle_block_user_a,
        "NetFEState_ToggleBlockUser",
    ),
    (
        0x001a_be58,
        net_fe_state_toggle_messenger_buddy_a,
        "NetFEState_ToggleMessengerBuddy",
    ),
    (
        0x001a_bed8,
        net_fe_state_show_max_buddies_popup_a,
        "NetFEState_ShowMaxBuddiesPopup",
    ),
    (
        0x001b_6ab8,
        c_fe_state_auth_dnas_error_ctor_a,
        "cFEStateAuthDNASError_ctor",
    ),
    (
        0x001b_6b28,
        cfe_state_auth_dnas_error_dtor_a,
        "cFEStateAuthDNASError_dtor",
    ),
    (
        0x001b_6b50,
        cfe_state_auth_dnas_error_init_a,
        "cFEStateAuthDNASError_Init",
    ),
    (
        0x001b_6bb8,
        c_fe_state_auth_dnas_error_on_widget_created_a,
        "cFEStateAuthDNASError_OnWidgetCreated",
    ),
    (
        0x001b_6c98,
        cfe_state_auth_dnas_error_transition_in_a,
        "cFEStateAuthDNASError_TransitionIn",
    ),
    (
        0x001b_6e10,
        c_fe_state_auth_dnas_error_v24_a,
        "cFEStateAuthDNASError_v24",
    ),
    (
        0x001b_6e40,
        c_fe_state_auth_dnas_error_on_widget_action_a,
        "cFEStateAuthDNASError_OnWidgetAction",
    ),
    (
        0x001b_6ea8,
        fe_state_auth_dnas_error_on_widget_notify_a,
        "cFEStateAuthDNASError_OnWidgetNotify",
    ),
    (
        0x001c_03d0,
        cfe_state_online_agreement_ctor_2_a,
        "cFEStateOnlineAgreement_ctor_2",
    ),
    (
        0x001c_0418,
        c_fe_state_online_agreement_ctor_a,
        "cFEStateOnlineAgreement_ctor",
    ),
    (
        0x001c_0460,
        cfe_online_agreement_ctor_3_a,
        "cFEStateOnlineAgreement_ctor_3",
    ),
    (
        0x001c_04a8,
        fe_state_online_agreement_init_a,
        "cFEStateOnlineAgreement_Init",
    ),
    (
        0x001c_0a80,
        c_fe_state_online_agreement_update_a,
        "cFEStateOnlineAgreement_Update",
    ),
    (
        0x001c_0b08,
        fe_state_online_agreement_on_widget_notify_a,
        "cFEStateOnlineAgreement_OnWidgetNotify",
    ),
    (
        0x001c_0ce0,
        c_fe_state_online_agreement_on_widget_created_a,
        "cFEStateOnlineAgreement_OnWidgetCreated",
    ),
    (
        0x001c_0e88,
        cfe_online_agreement_v31_a,
        "cFEStateOnlineAgreement_v31",
    ),
    (
        0x001c_0ea8,
        fe_state_online_agreement_v25_a,
        "cFEStateOnlineAgreement_v25",
    ),
    (0x001d_e7b0, net_fe_state_ctor_2_a, "NetFEState_ctor_2"),
    (
        0x001d_e860,
        net_fe_state_handle_input_a,
        "NetFEState_HandleInput",
    ),
    (0x001d_e868, net_fe_state_v25_a, "NetFEState_v25"),
    (0x001d_e870, net_fe_state_v29_a, "NetFEState_v29"),
    (0x001d_e8a8, net_fe_state_v30_a, "NetFEState_v30"),
    (
        0x001aab68,
        net_fe_state_update_message_count_a,
        "NetFEState_UpdateMessageCount",
    ),
    (
        0x001c0540,
        c_fe_state_online_agreement_load_terms_text_a,
        "cFEStateOnlineAgreement_LoadTermsText",
    ),
    (
        0x001a_8b88,
        net_fe_state_on_net_event_a,
        "NetFEState_OnNetEvent",
    ),
    (
        0x001c_0a28,
        cfe_state_online_agreement_dtor_a,
        "cFEStateOnlineAgreement_dtor",
    ),
    (
        0x001c_0b20,
        cfe_online_agreement_transition_in_a,
        "cFEStateOnlineAgreement_TransitionIn",
    ),
    (
        0x001c_0d28,
        c_fe_state_online_agreement_on_widget_action_a,
        "cFEStateOnlineAgreement_OnWidgetAction",
    ),
    (
        0x001a_b478,
        net_fe_state_setup_buddy_action_popup_a,
        "NetFEState_SetupBuddyActionPopup",
    ),
    (
        0x001a_8e40,
        net_fe_state_handle_net_event_a,
        "NetFEState_HandleNetEvent",
    ),
    (
        0x001a_9cc0,
        net_fe_state_show_net_error_popup_a,
        "NetFEState_ShowNetErrorPopup",
    ),
    (
        0x001a_bcd0,
        net_fe_state_open_challenge_popup_a,
        "NetFEState_OpenChallengePopup",
    ),
];

/// Authored adapters under test (not installed).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x001a8500, net_fe_state_base_ctor_a, "NetFEState_ctor"),
    (0x001a8768, net_fe_state_init_a, "NetFEState_Init"),
    (
        0x001a8828,
        net_fe_state_transition_in_a,
        "NetFEState_TransitionIn",
    ),
    (
        0x001de860,
        net_fe_state_handle_input_a,
        "NetFEState_HandleInput",
    ),
    (0x001de868, net_fe_state_v25_a, "NetFEState_v25"),
    (0x001de870, net_fe_state_v29_a, "NetFEState_v29"),
    (0x001de8a8, net_fe_state_v30_a, "NetFEState_v30"),
    (
        0x001a98b0,
        net_fe_state_get_selected_user_a,
        "NetFEState_GetSelectedUser",
    ),
    (
        0x001a9890,
        net_fe_state_set_selected_user_a,
        "NetFEState_SetSelectedUser",
    ),
    (0x001a85d0, net_fe_state_base_dtor_a, "NetFEState_dtor"),
    (0x001a8770, net_fe_state_update_a, "NetFEState_Update"),
    (
        0x001a87d0,
        net_fe_state_on_activate_a,
        "NetFEState_OnActivate",
    ),
    (0x001a8830, net_fe_state_v32_a, "NetFEState_v32"),
    (0x001a89b0, net_fe_state_v26_a, "NetFEState_v26"),
    (
        0x001a8a40,
        net_fe_state_goto_next_state_a,
        "NetFEState_GotoNextState",
    ),
    (
        0x001a8ae8,
        net_fe_state_queue_net_event_a,
        "NetFEState_QueueNetEvent",
    ),
    (
        0x001a8b88,
        net_fe_state_on_net_event_a,
        "NetFEState_OnNetEvent",
    ),
    (
        0x001a8f98,
        net_fe_state_on_net_timeout_a,
        "NetFEState_OnNetTimeout",
    ),
    (
        0x001a9090,
        net_fe_state_open_keyboard_str_a,
        "NetFEState_OpenKeyboardStr",
    ),
    (
        0x001a90f0,
        net_fe_state_open_keyboard_wstr_a,
        "NetFEState_OpenKeyboardWStr",
    ),
    (
        0x001a9150,
        net_fe_state_open_keyboard_text_id_a,
        "NetFEState_OpenKeyboardTextId",
    ),
    (
        0x001a91b0,
        net_fe_state_create_keyboard_popup_a,
        "NetFEState_CreateKeyboardPopup",
    ),
    (
        0x001b6ab8,
        c_fe_state_auth_dnas_error_ctor_a,
        "cFEStateAuthDNASError_ctor",
    ),
    (
        0x001b6b28,
        cfe_state_auth_dnas_error_dtor_a,
        "cFEStateAuthDNASError_dtor",
    ),
    (
        0x001b6b50,
        cfe_state_auth_dnas_error_init_a,
        "cFEStateAuthDNASError_Init",
    ),
    (
        0x001b6bb8,
        c_fe_state_auth_dnas_error_on_widget_created_a,
        "cFEStateAuthDNASError_OnWidgetCreated",
    ),
    (
        0x001b6c98,
        cfe_state_auth_dnas_error_transition_in_a,
        "cFEStateAuthDNASError_TransitionIn",
    ),
    (
        0x001b6e10,
        c_fe_state_auth_dnas_error_v24_a,
        "cFEStateAuthDNASError_v24",
    ),
    (
        0x001b6e40,
        c_fe_state_auth_dnas_error_on_widget_action_a,
        "cFEStateAuthDNASError_OnWidgetAction",
    ),
    (
        0x001b6ea8,
        fe_state_auth_dnas_error_on_widget_notify_a,
        "cFEStateAuthDNASError_OnWidgetNotify",
    ),
    (
        0x001a9268,
        net_fe_state_on_messenger_popup_event_a,
        "NetFEState_OnMessengerPopupEvent",
    ),
    (
        0x001a92d8,
        net_fe_state_on_challenge_popup_event_a,
        "NetFEState_OnChallengePopupEvent",
    ),
    (
        0x001a93d0,
        net_fe_state_on_child_event_default_a,
        "NetFEState_OnChildEventDefault",
    ),
    (
        0x001a9438,
        net_fe_state_on_mem_card_login_popup_event_a,
        "NetFEState_OnMemCardLoginPopupEvent",
    ),
    (
        0x001a94e0,
        net_fe_state_on_keyboard_popup_event_a,
        "NetFEState_OnKeyboardPopupEvent",
    ),
    (
        0x001a9578,
        net_fe_state_on_session_lost_popup_event_a,
        "NetFEState_OnSessionLostPopupEvent",
    ),
    (
        0x001a9638,
        net_fe_state_on_child_event_ignore_close_a,
        "NetFEState_OnChildEventIgnoreClose",
    ),
    (
        0x001a9668,
        net_fe_state_on_disconnected_popup_event_a,
        "NetFEState_OnDisconnectedPopupEvent",
    ),
    (
        0x001a9710,
        net_fe_state_on_net_interrupted_popup_event_a,
        "NetFEState_OnNetInterruptedPopupEvent",
    ),
    (
        0x001a97b8,
        net_fe_state_on_child_event_a,
        "NetFEState_OnChildEvent",
    ),
    (
        0x001a98b8,
        net_fe_state_make_password_mask_a,
        "NetFEState_MakePasswordMask",
    ),
    (
        0x001a9930,
        net_fe_state_show_disconnected_popup_a,
        "NetFEState_ShowDisconnectedPopup",
    ),
    (
        0x001a9a18,
        net_fe_state_fill_yes_no_list_a,
        "NetFEState_FillYesNoList",
    ),
    (
        0x001a9ab8,
        net_fe_state_fill_on_off_list_a,
        "NetFEState_FillOnOffList",
    ),
    (
        0x001a9b58,
        net_fe_state_open_messenger_a,
        "NetFEState_OpenMessenger",
    ),
    (0x001a9c50, net_fe_state_get_popup_a, "NetFEState_GetPopup"),
    (
        0x001aa9b0,
        net_fe_state_update_message_hints_a,
        "NetFEState_UpdateMessageHints",
    ),
    (
        0x001aab68,
        net_fe_state_update_message_count_a,
        "NetFEState_UpdateMessageCount",
    ),
    (
        0x001ab108,
        net_fe_state_show_wait_player_popup_a,
        "NetFEState_ShowWaitPlayerPopup",
    ),
    (0x001de7b0, net_fe_state_ctor_2_a, "NetFEState_ctor_2"),
    (
        0x001ab178,
        net_fe_state_show_challenge_error_popup_a,
        "NetFEState_ShowChallengeErrorPopup",
    ),
    (
        0x001ab288,
        net_fe_state_show_session_lost_popup_a,
        "NetFEState_ShowSessionLostPopup",
    ),
    (
        0x001ab370,
        net_fe_state_show_buddy_action_popup_a,
        "NetFEState_ShowBuddyActionPopup",
    ),
    (
        0x001ab3d0,
        net_fe_state_refresh_buddy_action_popup_a,
        "NetFEState_RefreshBuddyActionPopup",
    ),
    (
        0x001ab478,
        net_fe_state_setup_buddy_action_popup_a,
        "NetFEState_SetupBuddyActionPopup",
    ),
    (
        0x001abb30,
        net_fe_state_read_or_send_message_a,
        "NetFEState_ReadOrSendMessage",
    ),
    (
        0x001abc50,
        net_fe_state_toggle_block_user_a,
        "NetFEState_ToggleBlockUser",
    ),
    (
        0x001abcd0,
        net_fe_state_open_challenge_popup_a,
        "NetFEState_OpenChallengePopup",
    ),
    (
        0x001abe58,
        net_fe_state_toggle_messenger_buddy_a,
        "NetFEState_ToggleMessengerBuddy",
    ),
    (
        0x001abed8,
        net_fe_state_show_max_buddies_popup_a,
        "NetFEState_ShowMaxBuddiesPopup",
    ),
    (
        0x001c03d0,
        cfe_state_online_agreement_ctor_2_a,
        "cFEStateOnlineAgreement_ctor_2",
    ),
    (
        0x001c0418,
        c_fe_state_online_agreement_ctor_a,
        "cFEStateOnlineAgreement_ctor",
    ),
    (
        0x001c0460,
        cfe_online_agreement_ctor_3_a,
        "cFEStateOnlineAgreement_ctor_3",
    ),
    (
        0x001c04a8,
        fe_state_online_agreement_init_a,
        "cFEStateOnlineAgreement_Init",
    ),
    (
        0x001c0540,
        c_fe_state_online_agreement_load_terms_text_a,
        "cFEStateOnlineAgreement_LoadTermsText",
    ),
    (
        0x001c0a28,
        cfe_state_online_agreement_dtor_a,
        "cFEStateOnlineAgreement_dtor",
    ),
    (
        0x001c0a80,
        c_fe_state_online_agreement_update_a,
        "cFEStateOnlineAgreement_Update",
    ),
    (
        0x001c0b08,
        fe_state_online_agreement_on_widget_notify_a,
        "cFEStateOnlineAgreement_OnWidgetNotify",
    ),
    (
        0x001c0b20,
        cfe_online_agreement_transition_in_a,
        "cFEStateOnlineAgreement_TransitionIn",
    ),
    (
        0x001c0ce0,
        c_fe_state_online_agreement_on_widget_created_a,
        "cFEStateOnlineAgreement_OnWidgetCreated",
    ),
    (
        0x001c0d28,
        c_fe_state_online_agreement_on_widget_action_a,
        "cFEStateOnlineAgreement_OnWidgetAction",
    ),
    (
        0x001c0e88,
        cfe_online_agreement_v31_a,
        "cFEStateOnlineAgreement_v31",
    ),
    (
        0x001c0ea8,
        fe_state_online_agreement_v25_a,
        "cFEStateOnlineAgreement_v25",
    ),
];

/// Test fixtures: gated fakes for every direct callee of this unit, plus the common machine.
///
/// A fake answers from the call index and target alone (`fakes::fake_call`, the oracle's
/// `fake_det`), journals the arguments its callee reads (the a0..a3 mask in `MASKS`; the
/// unread ones are zeroed before the oracle's log is taken, the t0..t3 ones go to `JOURNAL`),
/// then applies the fixture's forced answers (`answer`), side effects (`effect`) and unwind
/// (`UNWIND_AT`). Virtual methods are `vslot` entries pointing at fake addresses.
#[cfg(test)]
pub mod harness {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{self, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, RA, T1, T2, T3};

    pub const GATE: u32 = 0x0104_f000;
    pub const MAGIC: u32 = 0x4e31_3502;
    pub const BASE: u32 = 0x0104_0000;
    /// Number of fake calls so far.
    pub const CALLS: u32 = BASE;
    /// Call index at which a fake unwinds (`u32::MAX`: never).
    pub const UNWIND_AT: u32 = BASE + 4;
    pub const ANSWER_COUNT: u32 = BASE + 8;
    pub const EFFECT_COUNT: u32 = BASE + 12;
    /// Where `save_result` leaves the typed or old body's `v0`.
    pub const RESULT: u32 = BASE + 0x10;
    /// Per ordinal: the registers (bit 0..3 a0..a3, bit 4..7 t0..t3) the callee reads.
    pub const MASKS: u32 = BASE + 0x100;
    /// Per ordinal: how often the fake was called.
    pub const HITS: u32 = BASE + 0x500;
    /// Forced answers: `[target u32, nth u32 (u32::MAX: every call), v0 u64]`, 32 entries.
    pub const ANSWERS: u32 = BASE + 0x900;
    /// Calls a test's map drops on both sides (an owned value core takes the place of the old
    /// body's callee): `[count u32, target u32 x 15]`. They are neither counted, journalled nor
    /// unwound, so the two sides' fake bookkeeping stays comparable.
    pub const UNCOUNTED: u32 = BASE + 0x800;
    /// Side effects after a call: `[target u32, nth u32, address u32, value u32]`, 32 entries.
    pub const EFFECTS: u32 = BASE + 0xb00;
    /// Journal of the t0..t3 words of calls whose callee reads them (0x28 bytes per call).
    pub const JOURNAL: u32 = BASE + 0xd00;
    /// First free fixture address (up to `BASE + 0xe000`; objects, vtables, strings).
    pub const FIXTURE: u32 = BASE + 0x2000;
    /// Ordinal of the virtual fake `index`.
    const VIRTUAL: u32 = 128;
    const MAX_CALLS: u32 = 120;

    /// Run a fake call: journal, answer, effect, unwind.
    pub fn gated(c: &mut Cpu, target: u32, ordinal: u32) {
        let uncounted = c.bus.read32(UNCOUNTED);
        if (0..uncounted).any(|i| c.bus.read32(UNCOUNTED + 4 + 4 * i) == target) {
            fakes::fake_call(c, target);
            return;
        }
        let n = c.bus.read32(CALLS);
        assert!(n < MAX_CALLS, "fixture runs away");
        c.bus.write32(CALLS, n + 1);
        let mask = c.bus.read32(MASKS + 4 * ordinal);
        let at = JOURNAL + n * 0x28;
        c.bus.write32(at, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            if mask >> i & 1 != 0 {
                if i >= 4 {
                    let value = c.g[reg][0];
                    c.bus.write64(at + 8 + (i as u32 - 4) * 8, value);
                }
            } else if i < 4 {
                c.g[reg][0] = 0;
            }
        }
        c.f[12] = 0;
        c.f[13] = 0;
        let nth = c.bus.read32(HITS + 4 * ordinal);
        c.bus.write32(HITS + 4 * ordinal, nth + 1);
        fakes::fake_call(c, target);
        for i in 0..c.bus.read32(ANSWER_COUNT) {
            let entry = ANSWERS + 16 * i;
            let wanted = c.bus.read32(entry + 4);
            if c.bus.read32(entry) == target && (wanted == u32::MAX || wanted == nth) {
                c.g[V0][0] = c.bus.read64(entry + 8);
            }
        }
        for i in 0..c.bus.read32(EFFECT_COUNT) {
            let entry = EFFECTS + 16 * i;
            let wanted = c.bus.read32(entry + 4);
            if c.bus.read32(entry) == target && (wanted == u32::MAX || wanted == nth) {
                let (address, value) = (c.bus.read32(entry + 8), c.bus.read32(entry + 12));
                c.bus.write32(address, value);
            }
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// The `miss` hook: virtual methods the fixture's vtables point at (`vslot`).
    pub fn vfake(c: &mut Cpu, target: u32) {
        let index = target.wrapping_sub(fakes::FAKE) / 0x10;
        assert!(
            target >= fakes::FAKE && index < 64,
            "call to unexpected target {target:#x}"
        );
        gated(c, target, VIRTUAL + index);
    }

    /// Leave `targets` out of the fake bookkeeping (see [`UNCOUNTED`]).
    pub fn uncount(c: &mut Cpu, targets: &[u32]) {
        assert!(targets.len() <= 15);
        c.bus.write32(UNCOUNTED, targets.len() as u32);
        for (i, &target) in targets.iter().enumerate() {
            c.bus.write32(UNCOUNTED + 4 + 4 * i as u32, target);
        }
    }

    /// Callee `target` answers `value` in `v0` at its `nth` call (`u32::MAX`: every call).
    pub fn answer(c: &mut Cpu, target: u32, nth: u32, value: u64) {
        let i = c.bus.read32(ANSWER_COUNT);
        assert!(i < 32);
        let entry = ANSWERS + 16 * i;
        c.bus.write32(entry, target);
        c.bus.write32(entry + 4, nth);
        c.bus.write64(entry + 8, value);
        c.bus.write32(ANSWER_COUNT, i + 1);
    }

    /// After callee `target`'s `nth` call (`u32::MAX`: every call) the word at `address`
    /// becomes `value` (the callee changed state its caller reads again).
    pub fn effect(c: &mut Cpu, target: u32, nth: u32, address: u32, value: u32) {
        let i = c.bus.read32(EFFECT_COUNT);
        assert!(i < 32);
        let entry = EFFECTS + 16 * i;
        c.bus.write32(entry, target);
        c.bus.write32(entry + 4, nth);
        c.bus.write32(entry + 8, address);
        c.bus.write32(entry + 12, value);
        c.bus.write32(EFFECT_COUNT, i + 1);
    }

    /// Override which registers the direct callee `target` is journalled with (bit 0..3 a0..a3,
    /// 4..7 t0..t3) for this fixture.
    pub fn read_mask(c: &mut Cpu, target: u32, mask: u32) {
        let ordinal = ORDINALS
            .iter()
            .position(|&t| t == target)
            .expect("not a faked callee");
        c.bus.write32(MASKS + 4 * ordinal as u32, mask);
    }

    /// A virtual method slot `{ delta; 0; FAKE + 0x10 * index }` at `table + slot`; the fake
    /// reads the registers in `mask`. Returns the fake's target address.
    pub fn vslot(c: &mut Cpu, table: u32, slot: u32, delta: i16, index: u32, mask: u32) -> u32 {
        assert!(index < 64);
        c.bus.write16(table + slot, delta as u16);
        c.bus.write16(table + slot + 2, 0);
        c.bus.write32(table + slot + 4, fakes::FAKE + 0x10 * index);
        c.bus.write32(MASKS + 4 * (VIRTUAL + index), mask);
        fakes::FAKE + 0x10 * index
    }

    /// A value whose upper word depends on the seed: 0, a pattern, or all ones (the lower
    /// word is `low`), so whole-register passing and sign extension are exercised.
    pub fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    /// Unwind in one seed of five, at a call index below `calls`.
    pub fn unwind_some(c: &mut Cpu, seed: u32, calls: u32) {
        if seed % 5 == 4 {
            c.bus.write32(UNWIND_AT, seed / 5 % calls.max(1));
        }
    }

    /// Leave the body's `v0` in `RESULT` when it returned (the oracle compares RAM).
    pub fn save_result(c: &mut Cpu, body: GuestFn) {
        let ra = c.g[RA][0] as u32;
        body(c);
        if c.pc == ra {
            let value = c.g[V0][0];
            c.bus.write64(RESULT, value);
        }
    }

    /// A machine for the boundary tests: the game image, scrambled registers, `gp`, the fake
    /// hooks armed and the control words reset. The caller then sets `a0..` and its fixture.
    pub fn machine(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        let mut rng = difftest::Rng(u64::from(MAGIC ^ entry) ^ u64::from(seed) << 32);
        difftest::scramble(c, &mut rng);
        c.g[GP][0] = u64::from(GAME_GP);
        c.hooks.miss = vfake;
        c.hooks.jump_out = fakes::fake_jump_out;
        c.hooks.syscall = fakes::fake_syscall;
        c.pc = entry;
        arm(c);
        for word in (0..0xd00).step_by(4) {
            c.bus.write32(BASE + word, 0);
        }
        c.bus.write32(UNWIND_AT, u32::MAX);
        for (ordinal, &mask) in DEFAULT_MASKS.iter().enumerate() {
            c.bus.write32(MASKS + 4 * ordinal as u32, mask);
        }
        for word in (0..0x1000).step_by(4) {
            c.bus.write32(JOURNAL + word, 0);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $generated:ident $ordinal:literal $target:literal;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                    }
                    // `UStr_Sprintf`, which the typed side does natively.
                    if $target == 0x002c_26d0 {
                        return fakes::fold(c, ssx3_ee::$shard::$generated);
                    }
                    gated(c, $target, $ordinal);
                }
            )*

            /// The targets of the fakes, by ordinal.
            const ORDINALS: &[u32] = &[$($target),*];

            /// Run the callee's port at `target`: the slot content `arm` hooked its fake over,
            /// never the generated body, so that a replay (no oracle) runs it too. For the
            /// tests that let a callee run for real underneath the gated fakes.
            pub fn run_port(c: &mut Cpu, target: u32) {
                match target {
                    $($target => fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated),)*
                    _ => panic!("no gated fake at {target:#x}"),
                }
            }

            /// Hook every fake into its override slot and open the gate.
            fn arm(c: &mut Cpu) {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    prev_cell($name),
                );)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_001a3dc8 s03 OVERRIDE_001A3DC8 f_001a3dc8__generated 0 0x001a_3dc8;
        fake_001a77a0 s03 OVERRIDE_001A77A0 f_001a77a0__generated 1 0x001a_77a0;
        fake_001a8500 s03 OVERRIDE_001A8500 f_001a8500__generated 2 0x001a_8500;
        fake_001a85d0 s03 OVERRIDE_001A85D0 f_001a85d0__generated 3 0x001a_85d0;
        fake_001a8770 s03 OVERRIDE_001A8770 f_001a8770__generated 4 0x001a_8770;
        fake_001a8918 s03 OVERRIDE_001A8918 f_001a8918__generated 5 0x001a_8918;
        fake_001a8a40 s03 OVERRIDE_001A8A40 f_001a8a40__generated 6 0x001a_8a40;
        fake_001a8ae8 s03 OVERRIDE_001A8AE8 f_001a8ae8__generated 7 0x001a_8ae8;
        fake_001a8b88 s03 OVERRIDE_001A8B88 f_001a8b88__generated 8 0x001a_8b88;
        fake_001a8e40 s03 OVERRIDE_001A8E40 f_001a8e40__generated 9 0x001a_8e40;
        fake_001a8f98 s03 OVERRIDE_001A8F98 f_001a8f98__generated 10 0x001a_8f98;
        fake_001a9090 s03 OVERRIDE_001A9090 f_001a9090__generated 11 0x001a_9090;
        fake_001a91b0 s03 OVERRIDE_001A91B0 f_001a91b0__generated 12 0x001a_91b0;
        fake_001a9268 s03 OVERRIDE_001A9268 f_001a9268__generated 13 0x001a_9268;
        fake_001a92d8 s03 OVERRIDE_001A92D8 f_001a92d8__generated 14 0x001a_92d8;
        fake_001a93d0 s03 OVERRIDE_001A93D0 f_001a93d0__generated 15 0x001a_93d0;
        fake_001a9438 s03 OVERRIDE_001A9438 f_001a9438__generated 16 0x001a_9438;
        fake_001a94e0 s03 OVERRIDE_001A94E0 f_001a94e0__generated 17 0x001a_94e0;
        fake_001a9578 s03 OVERRIDE_001A9578 f_001a9578__generated 18 0x001a_9578;
        fake_001a9638 s03 OVERRIDE_001A9638 f_001a9638__generated 19 0x001a_9638;
        fake_001a9668 s03 OVERRIDE_001A9668 f_001a9668__generated 20 0x001a_9668;
        fake_001a9710 s03 OVERRIDE_001A9710 f_001a9710__generated 21 0x001a_9710;
        fake_001a97b8 s03 OVERRIDE_001A97B8 f_001a97b8__generated 22 0x001a_97b8;
        fake_001a9930 s03 OVERRIDE_001A9930 f_001a9930__generated 23 0x001a_9930;
        fake_001a9bc0 s03 OVERRIDE_001A9BC0 f_001a9bc0__generated 24 0x001a_9bc0;
        fake_001a9c50 s03 OVERRIDE_001A9C50 f_001a9c50__generated 25 0x001a_9c50;
        fake_001a9cc0 s03 OVERRIDE_001A9CC0 f_001a9cc0__generated 26 0x001a_9cc0;
        fake_001ab478 s03 OVERRIDE_001AB478 f_001ab478__generated 27 0x001a_b478;
        fake_001addd0 s03 OVERRIDE_001ADDD0 f_001addd0__generated 28 0x001a_ddd0;
        fake_001afe08 s03 OVERRIDE_001AFE08 f_001afe08__generated 29 0x001a_fe08;
        fake_001b0f60 s03 OVERRIDE_001B0F60 f_001b0f60__generated 30 0x001b_0f60;
        fake_001b1f88 s03 OVERRIDE_001B1F88 f_001b1f88__generated 31 0x001b_1f88;
        fake_001b3f78 s03 OVERRIDE_001B3F78 f_001b3f78__generated 32 0x001b_3f78;
        fake_001b88f0 s03 OVERRIDE_001B88F0 f_001b88f0__generated 33 0x001b_88f0;
        fake_001ba3e0 s03 OVERRIDE_001BA3E0 f_001ba3e0__generated 34 0x001b_a3e0;
        fake_001bcb58 s03 OVERRIDE_001BCB58 f_001bcb58__generated 35 0x001b_cb58;
        fake_001bee30 s03 OVERRIDE_001BEE30 f_001bee30__generated 36 0x001b_ee30;
        fake_001bfbb8 s03 OVERRIDE_001BFBB8 f_001bfbb8__generated 37 0x001b_fbb8;
        fake_001c0540 s03 OVERRIDE_001C0540 f_001c0540__generated 38 0x001c_0540;
        fake_001c1c50 s03 OVERRIDE_001C1C50 f_001c1c50__generated 39 0x001c_1c50;
        fake_001c5630 s03 OVERRIDE_001C5630 f_001c5630__generated 40 0x001c_5630;
        fake_001c57c0 s03 OVERRIDE_001C57C0 f_001c57c0__generated 41 0x001c_57c0;
        fake_001c5838 s03 OVERRIDE_001C5838 f_001c5838__generated 42 0x001c_5838;
        fake_001c5860 s03 OVERRIDE_001C5860 f_001c5860__generated 43 0x001c_5860;
        fake_001c58e8 s03 OVERRIDE_001C58E8 f_001c58e8__generated 44 0x001c_58e8;
        fake_001ca150 s03 OVERRIDE_001CA150 f_001ca150__generated 45 0x001c_a150;
        fake_001cb030 s04 OVERRIDE_001CB030 f_001cb030__generated 46 0x001c_b030;
        fake_001cb418 s04 OVERRIDE_001CB418 f_001cb418__generated 47 0x001c_b418;
        fake_001ccf00 s04 OVERRIDE_001CCF00 f_001ccf00__generated 48 0x001c_cf00;
        fake_001ccf70 s04 OVERRIDE_001CCF70 f_001ccf70__generated 49 0x001c_cf70;
        fake_001cd020 s04 OVERRIDE_001CD020 f_001cd020__generated 50 0x001c_d020;
        fake_001cd088 s04 OVERRIDE_001CD088 f_001cd088__generated 51 0x001c_d088;
        fake_001ce3c8 s04 OVERRIDE_001CE3C8 f_001ce3c8__generated 52 0x001c_e3c8;
        fake_001ce468 s04 OVERRIDE_001CE468 f_001ce468__generated 53 0x001c_e468;
        fake_001da510 s04 OVERRIDE_001DA510 f_001da510__generated 54 0x001d_a510;
        fake_001da528 s04 OVERRIDE_001DA528 f_001da528__generated 55 0x001d_a528;
        fake_001da530 s04 OVERRIDE_001DA530 f_001da530__generated 56 0x001d_a530;
        fake_001db718 s04 OVERRIDE_001DB718 f_001db718__generated 57 0x001d_b718;
        fake_00255fa0 s06 OVERRIDE_00255FA0 f_00255fa0__generated 58 0x0025_5fa0;
        fake_002591b8 s06 OVERRIDE_002591B8 f_002591b8__generated 59 0x0025_91b8;
        fake_0025b800 s06 OVERRIDE_0025B800 f_0025b800__generated 60 0x0025_b800;
        fake_0025da90 s06 OVERRIDE_0025DA90 f_0025da90__generated 61 0x0025_da90;
        fake_00260f80 s06 OVERRIDE_00260F80 f_00260f80__generated 62 0x0026_0f80;
        fake_00261058 s06 OVERRIDE_00261058 f_00261058__generated 63 0x0026_1058;
        fake_002613c8 s06 OVERRIDE_002613C8 f_002613c8__generated 64 0x0026_13c8;
        fake_00261408 s06 OVERRIDE_00261408 f_00261408__generated 65 0x0026_1408;
        fake_00261460 s06 OVERRIDE_00261460 f_00261460__generated 66 0x0026_1460;
        fake_00261ef8 s07 OVERRIDE_00261EF8 f_00261ef8__generated 67 0x0026_1ef8;
        fake_00262360 s07 OVERRIDE_00262360 f_00262360__generated 68 0x0026_2360;
        fake_002623b0 s07 OVERRIDE_002623B0 f_002623b0__generated 69 0x0026_23b0;
        fake_00262768 s07 OVERRIDE_00262768 f_00262768__generated 70 0x0026_2768;
        fake_00262938 s07 OVERRIDE_00262938 f_00262938__generated 71 0x0026_2938;
        fake_00262a38 s07 OVERRIDE_00262A38 f_00262a38__generated 72 0x0026_2a38;
        fake_00263128 s07 OVERRIDE_00263128 f_00263128__generated 73 0x0026_3128;
        fake_002633c8 s07 OVERRIDE_002633C8 f_002633c8__generated 74 0x0026_33c8;
        fake_00263490 s07 OVERRIDE_00263490 f_00263490__generated 75 0x0026_3490;
        fake_002636f0 s07 OVERRIDE_002636F0 f_002636f0__generated 76 0x0026_36f0;
        fake_0028b180 s07 OVERRIDE_0028B180 f_0028b180__generated 77 0x0028_b180;
        fake_00294f78 s08 OVERRIDE_00294F78 f_00294f78__generated 78 0x0029_4f78;
        fake_002c24d0 s08 OVERRIDE_002C24D0 f_002c24d0__generated 79 0x002c_24d0;
        fake_002c26d0 s08 OVERRIDE_002C26D0 f_002c26d0__generated 80 0x002c_26d0;
        fake_002c27c0 s08 OVERRIDE_002C27C0 f_002c27c0__generated 81 0x002c_27c0;
        fake_00317670 s10 OVERRIDE_00317670 f_00317670__generated 82 0x0031_7670;
        fake_00317d70 s10 OVERRIDE_00317D70 f_00317d70__generated 83 0x0031_7d70;
        fake_00317e30 s10 OVERRIDE_00317E30 f_00317e30__generated 84 0x0031_7e30;
        fake_00317e50 s10 OVERRIDE_00317E50 f_00317e50__generated 85 0x0031_7e50;
        fake_00317e98 s10 OVERRIDE_00317E98 f_00317e98__generated 86 0x0031_7e98;
        fake_00317fe8 s10 OVERRIDE_00317FE8 f_00317fe8__generated 87 0x0031_7fe8;
        fake_00318260 s10 OVERRIDE_00318260 f_00318260__generated 88 0x0031_8260;
        fake_003182d8 s10 OVERRIDE_003182D8 f_003182d8__generated 89 0x0031_82d8;
        fake_00318448 s10 OVERRIDE_00318448 f_00318448__generated 90 0x0031_8448;
        fake_003184e8 s10 OVERRIDE_003184E8 f_003184e8__generated 91 0x0031_84e8;
        fake_00318c18 s10 OVERRIDE_00318C18 f_00318c18__generated 92 0x0031_8c18;
        fake_00318e68 s10 OVERRIDE_00318E68 f_00318e68__generated 93 0x0031_8e68;
        fake_00397cc0 s13 OVERRIDE_00397CC0 f_00397cc0__generated 94 0x0039_7cc0;
        fake_0039a568 s13 OVERRIDE_0039A568 f_0039a568__generated 95 0x0039_a568;
        fake_0039a7a8 s13 OVERRIDE_0039A7A8 f_0039a7a8__generated 96 0x0039_a7a8;
        fake_0039c778 s13 OVERRIDE_0039C778 f_0039c778__generated 97 0x0039_c778;
        fake_0039c870 s13 OVERRIDE_0039C870 f_0039c870__generated 98 0x0039_c870;
        fake_0039d860 s13 OVERRIDE_0039D860 f_0039d860__generated 99 0x0039_d860;
        fake_0039e318 s13 OVERRIDE_0039E318 f_0039e318__generated 100 0x0039_e318;
        fake_0039e390 s13 OVERRIDE_0039E390 f_0039e390__generated 101 0x0039_e390;
        fake_0039e4c0 s13 OVERRIDE_0039E4C0 f_0039e4c0__generated 102 0x0039_e4c0;
        fake_0039e510 s13 OVERRIDE_0039E510 f_0039e510__generated 103 0x0039_e510;
        fake_0039f190 s13 OVERRIDE_0039F190 f_0039f190__generated 104 0x0039_f190;
        fake_0039f290 s13 OVERRIDE_0039F290 f_0039f290__generated 105 0x0039_f290;
        fake_0039f4c0 s13 OVERRIDE_0039F4C0 f_0039f4c0__generated 106 0x0039_f4c0;
        fake_0039f698 s13 OVERRIDE_0039F698 f_0039f698__generated 107 0x0039_f698;
        fake_0039fa88 s13 OVERRIDE_0039FA88 f_0039fa88__generated 108 0x0039_fa88;
        fake_003a0c50 s13 OVERRIDE_003A0C50 f_003a0c50__generated 109 0x003a_0c50;
        fake_003a0d00 s13 OVERRIDE_003A0D00 f_003a0d00__generated 110 0x003a_0d00;
        fake_003a1310 s13 OVERRIDE_003A1310 f_003a1310__generated 111 0x003a_1310;
        fake_003a1f18 s13 OVERRIDE_003A1F18 f_003a1f18__generated 112 0x003a_1f18;
        fake_003b5158 s13 OVERRIDE_003B5158 f_003b5158__generated 113 0x003b_5158;
        fake_003b5478 s13 OVERRIDE_003B5478 f_003b5478__generated 114 0x003b_5478;
        fake_003b5b68 s13 OVERRIDE_003B5B68 f_003b5b68__generated 115 0x003b_5b68;
        fake_003dbca0 s14 OVERRIDE_003DBCA0 f_003dbca0__generated 116 0x003d_bca0;
        fake_003e6448 s14 OVERRIDE_003E6448 f_003e6448__generated 117 0x003e_6448;
        fake_004166f4 s15 OVERRIDE_004166F4 f_004166f4__generated 118 0x0041_66f4;
        fake_00416810 s15 OVERRIDE_00416810 f_00416810__generated 119 0x0041_6810;
        fake_00417828 s15 OVERRIDE_00417828 f_00417828__generated 120 0x0041_7828;
    }

    const DEFAULT_MASKS: &[u32] = &[
        0x07, 0x0f, 0x07, 0x03, 0x01, 0x07, 0x03, 0x03, 0x07, 0x07, 0xf9, 0x7f, 0x1f, 0x05, 0x07,
        0x07, 0x07, 0x0f, 0x05, 0x05, 0x05, 0x05, 0x07, 0xf9, 0xff, 0x01, 0xeb, 0xff, 0x07, 0x0f,
        0x03, 0x03, 0x03, 0x07, 0x03, 0x03, 0x03, 0x03, 0xf1, 0x03, 0x01, 0x07, 0x0f, 0x03, 0x07,
        0x01, 0x1f, 0x03, 0x03, 0x03, 0x03, 0x03, 0x0f, 0x03, 0x0f, 0x03, 0x07, 0x01, 0x01, 0x00,
        0x01, 0x01, 0x00, 0x01, 0x01, 0x01, 0x01, 0x2f, 0x03, 0x03, 0x3f, 0x01, 0x03, 0x03, 0x03,
        0x27, 0x03, 0x00, 0x03, 0x01, 0xff, 0xff, 0x01, 0x0d, 0x0d, 0x05, 0x01, 0x03, 0x03, 0x07,
        0x03, 0x03, 0x07, 0x07, 0x0f, 0x07, 0x03, 0x03, 0x07, 0x03, 0x07, 0x03, 0x01, 0x01, 0x03,
        0x03, 0x03, 0x01, 0x01, 0x03, 0x03, 0x03, 0x03, 0x03, 0x00, 0x03, 0x01, 0x07, 0x03, 0x01,
        0xff,
    ];
}

#[cfg(test)]
mod t0 {
    use super::harness::*;
    use super::*;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::{A1, A2};

    const OBJ: u32 = FIXTURE;

    fn object(c: &mut Cpu, address: u32, words: u32) {
        for index in 0..words {
            c.bus
                .write32(address + 4 * index, 0xa5a5_0000 | (index * 4) & 0xffff);
        }
    }

    result_pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s03::f_001a8500__generated,
        net_fe_state_base_ctor_a
    );

    // Every guest call and store of the constructor: the base constructor receives `this`, the
    // engine and the parent whole (wide upper words); the allocation lands outside the object, on
    // the queue word itself, or on the sentinel's own neighbour (the typed side re-reads the
    // queue word after each store like the old body); any of the three calls unwinds.
    #[test]
    fn net_fe_state_base_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 30, &|c, seed| {
            machine(c, seed, 0x001a_8500);
            object(c, OBJ, 0x1c0);
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, 0x00c0_0001);
            c.g[A2][0] = wide(seed + 2, 0x00c0_0002);
            let node = [OBJ + 0x1000, OBJ + NETFE_QUEUE, OBJ + 0x6c8][seed as usize % 3];
            answer(c, EA_MEM_ALLOC_NAMED, 0, u64::from(node));
            unwind_some(c, seed, 3);
        });
    }

    // A no-op: the object and everything else stay untouched.
    #[test]
    fn net_fe_state_init_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a8768__generated,
            net_fe_state_init_a,
            8,
            &|c, seed| {
                machine(c, seed, 0x001a_8768);
                object(c, OBJ, 0x1c0);
                c.g[A0][0] = wide(seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_transition_in,
        new_transition_in,
        ssx3_ee::s03::f_001a8828__generated,
        net_fe_state_transition_in_a
    );

    // Always zero.
    #[test]
    fn net_fe_state_transition_in_boundary() {
        fakes::boundary_mapped(
            old_transition_in,
            new_transition_in,
            8,
            &|c, seed| {
                machine(c, seed, 0x001a_8828);
                c.g[A0][0] = wide(seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_handle_input,
        new_handle_input,
        ssx3_ee::s04::f_001de860__generated,
        net_fe_state_handle_input_a
    );

    // The word at +0x58: positive, with the sign bit (sign-extended result), zero.
    #[test]
    fn net_fe_state_handle_input_boundary() {
        fakes::boundary_mapped(
            old_handle_input,
            new_handle_input,
            12,
            &|c, seed| {
                machine(c, seed, 0x001d_e860);
                object(c, OBJ, 0x1c0);
                c.bus.write32(
                    OBJ + 0x58,
                    [0, 5, 0x8000_0001, 0xffff_ffff][seed as usize % 4],
                );
                c.g[A0][0] = wide(seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // A no-op.
    #[test]
    fn net_fe_state_v25_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s04::f_001de868__generated,
            net_fe_state_v25_a,
            8,
            &|c, seed| {
                machine(c, seed, 0x001d_e868);
                object(c, OBJ, 0x1c0);
                c.g[A0][0] = wide(seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_v29,
        new_v29,
        ssx3_ee::s04::f_001de870__generated,
        net_fe_state_v29_a
    );

    // Always one.
    #[test]
    fn net_fe_state_v29_boundary() {
        fakes::boundary_mapped(
            old_v29,
            new_v29,
            8,
            &|c, seed| machine(c, seed, 0x001d_e870),
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_v30,
        new_v30,
        ssx3_ee::s04::f_001de8a8__generated,
        net_fe_state_v30_a
    );

    // +0x40 zero (the second word is not looked at), +0x40 set with +0x48 zero, set, and negative.
    #[test]
    fn net_fe_state_v30_boundary() {
        fakes::boundary_mapped(
            old_v30,
            new_v30,
            16,
            &|c, seed| {
                machine(c, seed, 0x001d_e8a8);
                object(c, OBJ, 0x1c0);
                c.bus
                    .write32(OBJ + 0x40, [0, 1, 0x8000_0000, 7][seed as usize % 4]);
                c.bus.write32(
                    OBJ + 0x48,
                    [0, 3, 0xffff_ffff, 0x10000][seed as usize / 4 % 4],
                );
                c.g[A0][0] = wide(seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_get_selected_user,
        new_get_selected_user,
        ssx3_ee::s03::f_001a98b0__generated,
        net_fe_state_get_selected_user_a
    );

    // The first word of the embedded string: a pointer, a negative word, zero.
    #[test]
    fn net_fe_state_get_selected_user_boundary() {
        fakes::boundary_mapped(
            old_get_selected_user,
            new_get_selected_user,
            12,
            &|c, seed| {
                machine(c, seed, 0x001a_98b0);
                object(c, OBJ, 0x1c0);
                c.bus.write32(
                    OBJ + NETFE_USER,
                    [0, 0x0080_1234, 0x8000_0010, 0xffff_fff0][seed as usize % 4],
                );
                c.g[A0][0] = wide(seed, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_set_selected_user,
        new_set_selected_user,
        ssx3_ee::s03::f_001a9890__generated,
        net_fe_state_set_selected_user_a
    );

    // `this` and the name whole; the string assignment's answer comes back in `v0` (a pointer, a
    // negative word, a wide value) and the call can unwind.
    #[test]
    fn net_fe_state_set_selected_user_boundary() {
        fakes::boundary(
            old_set_selected_user,
            new_set_selected_user,
            24,
            &|c, seed| {
                machine(c, seed, 0x001a_9890);
                object(c, OBJ, 0x1c0);
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, 0x0045_1234);
                let answer_value = [0x0080_0100, 0xffff_ffff_8000_0000, 0, 1][seed as usize % 4];
                answer(c, C_BX_STRING_ASSIGN_CSTR, 0, answer_value);
                unwind_some(c, seed, 1);
            },
        );
    }
}

#[cfg(test)]
mod t1 {
    use super::harness::*;
    use super::*;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2};

    use crate::difftest::GAME_GP;

    // Fixture layout (all inside `FIXTURE`..`FIXTURE + 0xc000`): the state object, its vtable, the
    // buddy/lobby singletons, a queue, widgets and payloads, each at its own address.
    const OBJ: u32 = FIXTURE;
    const VT: u32 = FIXTURE + 0x1000;
    const BUDDY_A: u32 = FIXTURE + 0x1200;
    const BUDDY_B: u32 = FIXTURE + 0x1300;
    const LOBBY: u32 = FIXTURE + 0x1400;
    const SENT: u32 = FIXTURE + 0x2000;
    const SENT2: u32 = FIXTURE + 0x2040;
    const NODES: u32 = FIXTURE + 0x2100;
    const PAYLOADS: u32 = FIXTURE + 0x2400;
    const PAYLOAD_VT: u32 = FIXTURE + 0x2800;
    const PARAM: u32 = FIXTURE + 0x2c00;
    const OWNER: u32 = FIXTURE + 0x2d00;
    const BUDDY_GP: u32 = GAME_GP + 0x238;
    const LOBBY_GP: u32 = GAME_GP - 0xc8;

    /// The object's words are not zero (untouched fields stay visible in the RAM comparison and a
    /// stray dereference still lands in RAM).
    fn p1_fill(c: &mut Cpu, address: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(address + offset, 0x0090_0000 + offset);
        }
    }

    /// A circular list: `sentinel` and the `(node, payload)` pairs, linked `next@0 previous@4
    /// payload@8`.
    fn p1_list(c: &mut Cpu, sentinel: u32, nodes: &[(u32, u32)]) {
        let mut previous = sentinel;
        for &(node, payload) in nodes {
            c.bus.write32(previous, node);
            c.bus.write32(node + 4, previous);
            c.bus.write32(node + 8, payload);
            previous = node;
        }
        c.bus.write32(previous, sentinel);
        c.bus.write32(sentinel + 4, previous);
    }

    /// The buddy and lobby singletons for a seed, and what the buddy calls change in them:
    /// bit 0 no buddy manager at first; bit 1 creating one leaves a manager; bit 2 `IsConnected`
    /// answers non-zero (bit 3: only in the upper word); bit 4 `IsConnected` clears the manager;
    /// bit 5 reconnecting leaves a manager; bit 6 disconnecting the lobby leaves a manager.
    fn p1_buddy_world(c: &mut Cpu, seed: u32) {
        let bit = |n: u32| seed >> n & 1 != 0;
        c.bus.write32(LOBBY_GP, LOBBY);
        c.bus.write32(LOBBY, 0x77);
        c.bus.write32(BUDDY_GP, if bit(0) { 0 } else { BUDDY_A });
        effect(
            c,
            BUDDY_MAN_CREATE,
            u32::MAX,
            BUDDY_GP,
            if bit(1) { BUDDY_B } else { 0 },
        );
        answer(
            c,
            BUDDY_MAN_IS_CONNECTED,
            u32::MAX,
            match (bit(2), bit(3)) {
                (false, _) => 0,
                (true, false) => 1,
                (true, true) => 0x1_0000_0000,
            },
        );
        if bit(4) {
            effect(c, BUDDY_MAN_IS_CONNECTED, u32::MAX, BUDDY_GP, 0);
        }
        effect(
            c,
            BUDDY_MAN_RECONNECT,
            u32::MAX,
            BUDDY_GP,
            if bit(5) { BUDDY_B } else { 0 },
        );
        if bit(6) {
            effect(c, LOBBY_MAN_DISCONNECT, u32::MAX, BUDDY_GP, BUDDY_A);
        }
    }

    // ---- NetFEState_dtor ----

    // The queue empty, with one, two or three nodes (a null payload in the middle or alone), a
    // null or non-null heap block, whole-register deletion flags; a delete or a payload destructor
    // repoints the queue head at another (empty) sentinel, which the typed side must re-read for
    // its loop test and the final sentinel delete; every call unwinds.
    #[test]
    fn net_fe_state_base_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a85d0__generated,
            net_fe_state_base_dtor_a,
            150,
            &|c, seed| {
                machine(c, seed, 0x001a_85d0);
                read_mask(c, _BUILTIN_DELETE, 0x01);
                p1_fill(c, OBJ, 0x800);
                let node = |i: u32| NODES + 0x40 * i;
                let payload = |i: u32| PAYLOADS + 0x40 * i;
                let table = |i: u32| PAYLOAD_VT + 0x40 * i;
                let shape = seed / 3 % 5;
                let nodes: Vec<(u32, u32)> = match shape {
                    0 => vec![],
                    1 => vec![(node(0), payload(0))],
                    2 => vec![(node(0), payload(0)), (node(1), payload(1))],
                    3 => vec![(node(0), 0)],
                    _ => vec![(node(0), payload(0)), (node(1), 0), (node(2), payload(2))],
                };
                p1_list(c, SENT, &nodes);
                p1_list(c, SENT2, &[]);
                c.bus.write32(OBJ + NETFE_QUEUE, SENT);
                for (i, delta) in [8i16, -8, 16].into_iter().enumerate() {
                    let i = i as u32;
                    c.bus.write32(payload(i) + 4, table(i));
                    let target = vslot(c, table(i), 8, delta, 1 + i, 0x03);
                    // The payload destructor of the first node changes the queue head.
                    if i == 0 && seed / 15 % 3 == 1 {
                        effect(c, target, 0, OBJ + NETFE_QUEUE, SENT2);
                    }
                }
                if seed / 15 % 3 == 2 {
                    effect(c, _BUILTIN_DELETE, 0, OBJ + NETFE_QUEUE, SENT2);
                }
                c.bus.write32(
                    OBJ + NETFE_BUFFER,
                    if seed % 2 == 0 { 0 } else { 0x0090_1230 },
                );
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, [0, 1, 2, 3][seed as usize % 4]);
                unwind_some(c, seed, 12);
            },
        );
    }

    // ---- NetFEState_Update ----

    result_pair!(
        old_update,
        new_update,
        ssx3_ee::s03::f_001a8770__generated,
        net_fe_state_update_a
    );

    // Straight line: the two virtual hooks (each re-reads the vtable word), the base update, the
    // event dispatch with 0x114 and 0 (its answer comes back whole: zero, small, upper-word only,
    // negative); every call unwinds.
    #[test]
    fn net_fe_state_update_boundary() {
        fakes::boundary(old_update, new_update, 40, &|c, seed| {
            machine(c, seed, 0x001a_8770);
            p1_fill(c, OBJ, 0x800);
            c.bus.write32(OBJ + NETFE_VTABLE, VT);
            vslot(c, VT, UI_SLOT_V27, 8, 1, 0x01);
            vslot(c, VT, UI_SLOT_V28, -8, 2, 0x01);
            answer(
                c,
                NET_FE_STATE_ON_NET_EVENT,
                0,
                [0, 1, 0x1_0000_0000, 0xffff_ffff_ffff_fff0, 0x8000_0000][seed as usize % 5],
            );
            c.g[A0][0] = wide(seed, OBJ);
            unwind_some(c, seed, 4);
        });
    }

    // ---- NetFEState_OnActivate ----

    // The virtual hook, the base activation with the whole previous state, then the flag word
    // becomes 1 (it held garbage before); every call unwinds.
    #[test]
    fn net_fe_state_on_activate_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a87d0__generated,
            net_fe_state_on_activate_a,
            40,
            &|c, seed| {
                machine(c, seed, 0x001a_87d0);
                p1_fill(c, OBJ, 0x800);
                c.bus.write32(OBJ + NETFE_VTABLE, VT);
                vslot(c, VT, UI_SLOT_V32, [8, -8, 16][seed as usize % 3], 1, 0x01);
                c.bus.write32(OBJ + NETFE_ACTIVE, 0xdead_beef);
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, [0, 1, 7, 0xffff_ffff][seed as usize % 4]);
                unwind_some(c, seed, 2);
            },
        );
    }

    // ---- NetFEState_v32 ----

    // The slot-29 answer (0, 1, upper-word only, all ones) picks (online, offline) or the reverse;
    // the buddy session: no manager at first (created, maybe still none), connected or not (the
    // answer's upper word alone counts), reconnecting (maybe leaving no manager), the lobby
    // disconnected when no manager is left (which can bring one back, re-read for the presence).
    #[test]
    fn net_fe_state_v32_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a8830__generated,
            net_fe_state_v32_a,
            512,
            &|c, seed| {
                machine(c, seed, 0x001a_8830);
                p1_fill(c, OBJ, 0x800);
                c.bus.write32(OBJ + NETFE_VTABLE, VT);
                let selector = vslot(c, VT, UI_SLOT_V29, 8, 1, 0x01);
                answer(
                    c,
                    selector,
                    0,
                    [0, 1, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][(seed >> 7 & 3) as usize],
                );
                p1_buddy_world(c, seed);
                c.g[A0][0] = wide(seed, OBJ);
                unwind_some(c, seed, 6);
            },
        );
    }

    // ---- NetFEState_v26 ----

    result_pair!(
        old_v26,
        new_v26,
        ssx3_ee::s03::f_001a89b0__generated,
        net_fe_state_v26_a
    );

    // Mode off; each pass-through kind (0x31, 0x33, 0x4d, 0x4e), other kinds, kind 0; a live
    // lobby (first word non-zero), a dead one, no lobby; a null message (its kind word is read at
    // address 0xc), a plain and a whole-register message whose virtual destructor and the
    // disconnected popup run; every call unwinds.
    #[test]
    fn net_fe_state_v26_boundary() {
        fakes::boundary(old_v26, new_v26, 432, &|c, seed| {
            machine(c, seed, 0x001a_89b0);
            read_mask(c, NET_FE_STATE_SHOW_DISCONNECTED_POPUP, 0x01);
            p1_fill(c, OBJ, 0x800);
            let message = FIXTURE + 0x1800;
            let table = FIXTURE + 0x1900;
            p1_fill(c, message, 0x40);
            c.bus
                .write32(OBJ + 0x6a8, if seed % 3 == 0 { 0 } else { 0x0090_0001 });
            c.bus.write32(
                message + 0xc,
                [
                    0x31,
                    0x33,
                    0x4d,
                    0x4e,
                    0x32,
                    0x1234,
                    0,
                    0x55,
                    0x66,
                    0x77,
                    0x88,
                    0xffff_ffff,
                ][(seed / 3 % 12) as usize],
            );
            c.bus.write32(message + 8, table);
            vslot(c, table, 8, [8, -8, 16][(seed / 2 % 3) as usize], 1, 0x03);
            c.bus
                .write32(LOBBY_GP, if seed % 7 == 6 { 0 } else { LOBBY });
            c.bus
                .write32(LOBBY, [0, 0, 1, 0x8000_0000][(seed / 36 % 4) as usize]);
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = match seed / 144 % 3 {
                0 => 0,
                1 => u64::from(message),
                _ => wide(seed, message),
            };
            unwind_some(c, seed, 2);
        });
    }

    // ---- NetFEState_GotoNextState ----

    result_pair!(
        old_goto,
        new_goto,
        ssx3_ee::s03::f_001a8a40__generated,
        net_fe_state_goto_next_state_a
    );

    // No, one or two child states (the innermost one is asked); its answer is null, a pointer,
    // upper-word only or negative; the frame lookup answers "none" (0xffff), a frame, a value
    // whose upper word makes it differ from 0xffff although its low half matches, all ones,
    // zero; the lookup re-reads the screen and the switch re-reads the engine after callees
    // changed them; every call unwinds.
    #[test]
    fn net_fe_state_goto_next_state_boundary() {
        fakes::boundary(old_goto, new_goto, 360, &|c, seed| {
            machine(c, seed, 0x001a_8a40);
            let chain = [OBJ, FIXTURE + 0x1000, FIXTURE + 0x1800];
            let depth = (seed % 3) as usize;
            for (i, &state) in chain.iter().enumerate() {
                p1_fill(c, state, 0x100);
                c.bus.write32(
                    state + UISTATE_CHILD,
                    if i < depth { chain[i + 1] } else { 0 },
                );
            }
            let deepest = chain[depth];
            let table = FIXTURE + 0x2000;
            c.bus.write32(deepest + NETFE_VTABLE, table);
            let ask = vslot(
                c,
                table,
                UI_SLOT_V26,
                [8, -8, 16][(seed / 3 % 3) as usize],
                1,
                0x03,
            );
            answer(
                c,
                ask,
                0,
                [0, 0x00a1_2340, 0x1_0000_0000, 0xffff_ffff_8000_0010][(seed / 9 % 4) as usize],
            );
            c.bus.write32(deepest + UISTATE_SCREEN, FIXTURE + 0x2200);
            c.bus.write32(deepest + UISTATE_ENGINE, FIXTURE + 0x2300);
            answer(
                c,
                UI_SCREEN_LOOKUP_VALUE,
                0,
                [0xffff, 0x1234, 0x1_0000_ffff, 0xffff_ffff_ffff_ffff, 0][(seed / 36 % 5) as usize],
            );
            if seed % 2 == 1 {
                effect(c, STR_HASH, 0, deepest + UISTATE_SCREEN, FIXTURE + 0x2240);
            }
            if seed / 2 % 2 == 1 {
                effect(
                    c,
                    UI_SCREEN_LOOKUP_VALUE,
                    0,
                    deepest + UISTATE_SCREEN,
                    FIXTURE + 0x2280,
                );
            }
            if seed / 4 % 2 == 1 {
                effect(
                    c,
                    UI_SCREEN_START_THREAD,
                    0,
                    deepest + UISTATE_ENGINE,
                    FIXTURE + 0x2340,
                );
            }
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, FIXTURE + 0x2400);
            unwind_some(c, seed, 5);
        });
    }

    // ---- NetFEState_QueueNetEvent ----

    // A null event; an event whose item (virtual slot 2 of the table at +4) is null, a pointer,
    // upper-word only, negative; the new node comes from outside the queue or is the queue's own
    // last node; the allocation moves the sentinel's previous link and the item call repoints the
    // queue head, both re-read by the typed side; every call unwinds.
    #[test]
    fn net_fe_state_queue_net_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a8ae8__generated,
            net_fe_state_queue_net_event_a,
            240,
            &|c, seed| {
                machine(c, seed, 0x001a_8ae8);
                p1_fill(c, OBJ, 0x800);
                let existing = (0..seed % 3)
                    .map(|i| (NODES + 0x40 * i, 0))
                    .collect::<Vec<_>>();
                p1_list(c, SENT, &existing);
                p1_list(c, SENT2, &[(NODES + 0x200, 0)]);
                c.bus.write32(OBJ + NETFE_QUEUE, SENT);
                let event = FIXTURE + 0x1000;
                let table = FIXTURE + 0x1100;
                p1_fill(c, event, 0x40);
                c.bus.write32(event + 4, table);
                let item = vslot(c, table, 0x10, [8, -8, 0][(seed / 3 % 3) as usize], 1, 0x01);
                answer(
                    c,
                    item,
                    0,
                    [0, 0x00a1_2340, 0x1_0000_0000, 0xffff_ffff_8000_0010][(seed / 9 % 4) as usize],
                );
                let last = existing.last().map_or(SENT, |&(node, _)| node);
                let node = if seed / 36 % 2 == 0 {
                    NODES + 0x300
                } else {
                    last
                };
                answer(c, EA_MEM_ALLOC_NAMED, 0, u64::from(node));
                if seed / 72 % 3 == 1 {
                    effect(c, EA_MEM_ALLOC_NAMED, 0, SENT + 4, NODES + 0x340);
                }
                if seed / 72 % 3 == 2 {
                    effect(c, item, 0, OBJ + NETFE_QUEUE, SENT2);
                }
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = match seed / 216 % 2 {
                    0 => wide(seed, event),
                    _ => 0,
                };
                if seed % 40 == 39 {
                    c.g[A1][0] = 0;
                }
                unwind_some(c, seed, 2);
            },
        );
    }

    // ---- NetFEState_OpenKeyboard{Str,WStr,TextId} ----

    /// The three variants differ in the static-text callee: popup creation with `(kind, owner,
    /// ime flags, max length)`, the static text, the initial text; the keyboard pointer is
    /// re-read after the creation and after the static text, each of which changes it.
    fn p1_keyboard_fixture(c: &mut Cpu, seed: u32, entry: u32, set_static: u32) {
        machine(c, seed, entry);
        p1_fill(c, OBJ, 0x800);
        c.bus.write32(OBJ + NETFE_KEYBOARD, FIXTURE + 0x1000);
        if seed % 2 == 1 {
            effect(
                c,
                NET_FE_STATE_CREATE_KEYBOARD_POPUP,
                0,
                OBJ + NETFE_KEYBOARD,
                FIXTURE + 0x1100,
            );
        }
        if seed / 2 % 2 == 1 {
            effect(c, set_static, 0, OBJ + NETFE_KEYBOARD, FIXTURE + 0x1200);
        }
        c.g[A0][0] = wide(seed, OBJ);
        c.g[A1][0] = wide(seed + 1, 0x11);
        c.g[A2][0] = wide(seed + 2, 0x0045_2220);
        c.g[A3][0] = wide(seed + 3, 0x0045_3330);
        c.g[T0][0] = wide(seed + 4, 0x0050_0040);
        c.g[T1][0] = wide(seed + 5, 0x0051_0050);
        c.g[T2][0] = wide(seed + 6, 0x20);
        unwind_some(c, seed, 3);
    }

    #[test]
    fn net_fe_state_open_keyboard_str_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9090__generated,
            net_fe_state_open_keyboard_str_a,
            60,
            &|c, seed| p1_keyboard_fixture(c, seed, 0x001a_9090, C_KEYBOARD_POPUP_SET_STATIC_TEXT),
        );
    }

    #[test]
    fn net_fe_state_open_keyboard_wstr_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a90f0__generated,
            net_fe_state_open_keyboard_wstr_a,
            60,
            &|c, seed| {
                p1_keyboard_fixture(c, seed, 0x001a_90f0, C_KEYBOARD_POPUP_SET_STATIC_WIDE_TEXT)
            },
        );
    }

    #[test]
    fn net_fe_state_open_keyboard_text_id_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9150__generated,
            net_fe_state_open_keyboard_text_id_a,
            60,
            &|c, seed| {
                p1_keyboard_fixture(c, seed, 0x001a_9150, C_KEYBOARD_POPUP_SET_STATIC_TEXT_ID)
            },
        );
    }

    // ---- NetFEState_CreateKeyboardPopup ----

    // The popup comes from the constructor (a pointer or a whole register); the screen is read
    // only after the constructor (which can swap it) and before the keyboard pointer is stored;
    // the push call and the constructor change the keyboard pointer and screen the typed side
    // reads again; the flags go into the popup, the maximum length to its setter, the kind into
    // the state; every call unwinds.
    #[test]
    fn net_fe_state_create_keyboard_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a91b0__generated,
            net_fe_state_create_keyboard_popup_a,
            96,
            &|c, seed| {
                machine(c, seed, 0x001a_91b0);
                p1_fill(c, OBJ, 0x800);
                let screens = [FIXTURE + 0x1000, FIXTURE + 0x1100];
                let holders = [FIXTURE + 0x1200, FIXTURE + 0x1300];
                let lists = [FIXTURE + 0x1400, FIXTURE + 0x1500];
                let popups = [FIXTURE + 0x1600, FIXTURE + 0x1700, FIXTURE + 0x1800];
                for i in 0..2 {
                    p1_fill(c, screens[i], 0x100);
                    c.bus.write32(screens[i] + 0xd0, holders[i]);
                    p1_fill(c, holders[i], 0x40);
                    c.bus.write32(holders[i] + 0x10, lists[i]);
                }
                for popup in popups {
                    p1_fill(c, popup, 0x40);
                }
                c.bus.write32(OBJ + UISTATE_SCREEN, screens[0]);
                c.bus.write32(OBJ + UISTATE_ENGINE, FIXTURE + 0x1900);
                answer(
                    c,
                    C_KEYBOARD_POPUP_CTOR,
                    0,
                    match seed % 2 {
                        0 => u64::from(popups[0]),
                        _ => wide(seed, popups[0]),
                    },
                );
                if seed / 2 % 2 == 1 {
                    effect(
                        c,
                        C_KEYBOARD_POPUP_CTOR,
                        0,
                        OBJ + UISTATE_SCREEN,
                        screens[1],
                    );
                }
                if seed / 4 % 2 == 1 {
                    effect(
                        c,
                        UI_STATE_MGR_PUSH_POPUP,
                        0,
                        OBJ + NETFE_KEYBOARD,
                        popups[1],
                    );
                }
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, 0x77);
                c.g[A2][0] = wide(seed + 2, 0x0045_2220);
                c.g[A3][0] = wide(seed + 3, 0x0001_0203);
                c.g[T0][0] = wide(seed + 4, 0x40);
                unwind_some(c, seed, 4);
            },
        );
    }

    // ---- NetFEState_OnNetEvent ----

    result_pair!(
        old_net_event,
        new_net_event,
        ssx3_ee::s03::f_001a8b88__generated,
        net_fe_state_on_net_event_a
    );

    /// Net event ids the queued payloads carry: the sound-and-notify ids (0xec, 0x109), the
    /// notify-only ones (0xed, 0xef, 0xf1, 0x112, 0x113), ids the jump table ignores (0xee, 0xeb,
    /// 0x114, 0x300) and zero.
    const P1_EVENT_IDS: [u32; 12] = [
        0xec, 0xed, 0xef, 0xf1, 0x109, 0x112, 0x113, 0xee, 0xeb, 0x114, 0x300, 0,
    ];

    fn p1_net_event_fixture(c: &mut Cpu, seed: u32) {
        let class = seed % 14;
        let variant = seed / 14;
        machine(c, seed, 0x001a_8b88);
        read_mask(c, _BUILTIN_DELETE, 0x01);
        p1_fill(c, OBJ, 0x800);
        c.bus.write32(OBJ + NETFE_VTABLE, VT);
        vslot(c, VT, UI_SLOT_V27, 16, 1, 0x01);
        let ready = vslot(c, VT, UI_SLOT_V30, 8, 2, 0x01);
        let handler = vslot(c, VT, UI_SLOT_V31, -8, 3, 0x07);
        c.bus
            .write32(PARAM, [0x77, 0x8000_0001, 0][variant as usize % 3]);
        c.bus
            .write32(BUDDY_GP, if variant % 2 == 0 { BUDDY_A } else { 0 });
        if variant / 2 % 2 == 1 {
            effect(c, BUDDY_MAN_CLEAR_LOGIN, 0, BUDDY_GP, BUDDY_B);
        }
        answer(
            c,
            SSX_AUDIO_SYSTEM_GET_INSTANCE,
            u32::MAX,
            [0x0090_0100, 0x1234_5678_0090_0100][variant as usize % 2],
        );
        // What message arrives and whether a net event is already deferred.
        let (message, deferred): (u64, u32) = match class {
            0 => (
                [
                    0x10,
                    0xc7,
                    0x117,
                    0x200,
                    0xffff_ffff_ffff_fff0,
                    0x1_0000_0010,
                    0xffff_ffff_8000_0000,
                    0x1_0000_0117,
                ][variant as usize % 8],
                0,
            ),
            1 | 2 => (0x115, [0, 5][variant as usize % 2]),
            3 => (0x116, 0),
            4 => (0x116, 0x0090_0000),
            5 | 6 => ([0xc8, 0x114, 0x100, 0x1_0000_0115][variant as usize % 4], 1),
            13 => (
                [
                    0x1_0000_00c8,
                    0x1_0000_0115,
                    0x1_0000_0116,
                    0xffff_ffff_0000_0114,
                ][variant as usize % 4],
                variant / 4 % 2,
            ),
            _ => ([0x114, 0xc8, 0x100, 0xd0][(variant / 3 % 4) as usize], 0),
        };
        c.bus.write32(OBJ + NETFE_DEFERRED, deferred);
        // Whether the state is ready (slot 30): zero, or non-zero in the whole register only.
        let nonzero = [1u64, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][(variant / 4 % 3) as usize];
        let ready_value = match class {
            1 | 2 | 7 => {
                if variant / 12 % 2 == 0 {
                    0
                } else {
                    nonzero
                }
            }
            3 | 5 | 8 => 0,
            _ => nonzero,
        };
        answer(c, ready, u32::MAX, ready_value);
        // The queue.
        let count = match class {
            7 => 0,
            8 => 1,
            9..=12 => 1 + variant % 3,
            _ => variant % 3,
        };
        let nodes: Vec<(u32, u32)> = (0..count)
            .map(|i| {
                let payload = if i == 1 && variant % 4 == 3 {
                    0
                } else {
                    PAYLOADS + 0x40 * i
                };
                (NODES + 0x40 * i, payload)
            })
            .collect();
        p1_list(c, SENT, &nodes);
        p1_list(c, SENT2, &[]);
        c.bus.write32(OBJ + NETFE_QUEUE, SENT);
        for i in 0..3u32 {
            let payload = PAYLOADS + 0x40 * i;
            c.bus
                .write32(payload, P1_EVENT_IDS[((variant * 5 + i * 7) % 12) as usize]);
            c.bus.write32(payload + 4, PAYLOAD_VT + 0x40 * i);
            vslot(
                c,
                PAYLOAD_VT + 0x40 * i,
                8,
                [8, -8, 16][i as usize],
                4 + i,
                0x03,
            );
        }
        // Queueing an event can make an empty queue non-empty.
        if class == 7 && variant % 3 == 1 {
            p1_list(c, SENT, &[(NODES, PAYLOADS)]);
            c.bus.write32(SENT, SENT);
            effect(c, NET_FE_STATE_QUEUE_NET_EVENT, 0, SENT, NODES);
        }
        // State flags and the owner that can veto draining.
        c.bus.write32(
            OBJ + UISTATE_FLAGS,
            if class == 10 {
                [2, 4, 6, 7][variant as usize % 4]
            } else {
                [0, 1, 8, 0x30][variant as usize % 4]
            },
        );
        c.bus.write32(OWNER + 0xbc, 0x1234);
        c.bus
            .write32(OWNER + 0x170, if variant / 8 % 2 == 0 { 0 } else { 5 });
        c.bus.write32(
            OBJ + NETFE_OWNER,
            [0, 0xffff_ff44, OWNER, OWNER][(variant / 4 % 4) as usize],
        );
        // Callees that change the queue under the loop.
        if class == 11 {
            effect(c, ready, 0, OBJ + NETFE_QUEUE, SENT2);
        }
        if class == 12 {
            if variant % 2 == 0 {
                effect(c, handler, 0, OBJ + NETFE_QUEUE, SENT2);
            } else {
                effect(c, _BUILTIN_DELETE, 0, OBJ + NETFE_QUEUE, SENT2);
            }
        }
        c.g[A0][0] = wide(seed, OBJ);
        c.g[A1][0] = message;
        c.g[A2][0] = wide(seed + 1, PARAM);
        unwind_some(c, seed, 12);
    }

    // Out-of-range messages (also ones only the whole register distinguishes) go to slot 31; the
    // 0x115/0x116 shortcut and deferred messages: the buddy manager's login cleared and the
    // manager disconnected (the manager re-read after the first call; none), the readiness
    // query (zero: deferred = 1; non-zero in the whole register: slot 31 with the first word of
    // the parameter or with 0x115, deferred = 0); a message without a deferral: 0x114 is not
    // queued, others are (the queue can become non-empty by that), an empty queue, a not-ready
    // state, the state flags with the owner (no owner, owner with +0xbc wrapping to zero, owner
    // with and without +0x170) and the drain: one to three nodes whose payload ids select sound
    // and notify, notify only or nothing, a null payload (id read at address 0), payload
    // destructors, and the queue head replaced under the loop by a handler, a delete or the
    // readiness query; every call unwinds.
    #[test]
    fn net_fe_state_on_net_event_boundary() {
        fakes::boundary(old_net_event, new_net_event, 336, &p1_net_event_fixture);
    }

    // ---- NetFEState_HandleNetEvent ----

    result_pair!(
        old_handle,
        new_handle,
        ssx3_ee::s03::f_001a8e40__generated,
        net_fe_state_handle_net_event_a
    );

    /// Messages of the dispatch: out of range below and above, each case of the jump table, a
    /// whole register whose low word selects a case, and the in-range ones that do nothing.
    const P1_MESSAGES: [u64; 18] = [
        0xdb,
        0xdc,
        0xdd,
        0xde,
        0xdf,
        0xe0,
        0xe1,
        0xe2,
        0xef,
        0x102,
        0x102,
        0x113,
        0x115,
        0x116,
        0x117,
        0x1_0000_00dc,
        0x1_0000_00dd,
        0xffff_ffff_0000_0102,
    ];

    /// Where this test's "run the real `ShowNetErrorPopup`" switch lives.
    const HANDLE_GATE: u32 = FIXTURE + 0x2f00;

    /// `ShowNetErrorPopup` for real (the generated twin, its own callees still the gated fakes) on
    /// the old side while [`HANDLE_GATE`] holds the magic: the typed `HandleNetEvent` calls the
    /// owned-result core, so the same callees run inside it.
    fn real_show_net_error_popup(c: &mut Cpu) {
        if c.bus.read32(HANDLE_GATE) == MAGIC {
            ssx3_ee::s03::f_001a9cc0__generated(c)
        } else {
            fakes::fall_back(
                c,
                fakes::prev_cell(real_show_net_error_popup),
                ssx3_ee::s03::f_001a9cc0__generated,
            )
        }
    }

    /// The old body's call to `ShowNetErrorPopup` itself (its entry) is not compared: the typed
    /// side has no such call, and everything inside it is.
    fn handle_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            NET_FE_STATE_SHOW_NET_ERROR_POPUP => fakes::Map::Drop(0),
            // The getter inside `ShowNetErrorPopup` is lent the old body's out-word (a stack
            // address, unread by the getter); the typed core has no out-word and passes 0.
            NET_FE_STATE_GET_POPUP if stack_pointer(record[2]) => {
                let mut record = *record;
                record[2] = 0;
                fakes::Map::As(record)
            }
            _ => fakes::kernel_map(c, record),
        }
    }

    /// A pointer into the fixture's stack window.
    fn stack_pointer(value: u64) -> bool {
        (crate::difftest::SP - 0x4000..crate::difftest::SP).contains(&(value as u32))
    }

    fn p1_handle_event_fixture(c: &mut Cpu, seed: u32) {
        let class = seed % 18;
        let variant = seed / 18;
        machine(c, seed, 0x001a_8e40);
        // The buddy manager: there in one variant of three.
        c.bus.write32(
            GAME_GP.wrapping_add_signed(ERR_BUDDY_MAN_GP),
            if variant % 3 == 2 {
                FIXTURE + 0x1c00
            } else {
                0
            },
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A9CC0),
            real_show_net_error_popup,
            fakes::prev_cell(real_show_net_error_popup),
        );
        c.bus.write32(HANDLE_GATE, MAGIC);
        read_mask(c, NET_FE_STATE_SHOW_DISCONNECTED_POPUP, 0x01);
        read_mask(c, NET_FE_STATE_ON_NET_TIMEOUT, 0x01);
        read_mask(c, NET_FE_STATE_SHOW_POPUP, 0x03);
        read_mask(c, NET_FE_STATE_SHOW_NET_ERROR_POPUP, 0x0f);
        let child = FIXTURE + 0x1000;
        let child_table = FIXTURE + 0x1100;
        let param = FIXTURE + 0x1200;
        let popup = FIXTURE + 0x1400;
        p1_fill(c, OBJ, 0x800);
        p1_fill(c, child, 0x40);
        p1_fill(c, param, 0x40);
        c.bus.write32(OBJ + UISTATE_ENGINE, FIXTURE + 0x1800);
        c.bus.write32(
            OBJ + UISTATE_CHILD,
            if variant % 3 == 0 { 0 } else { child },
        );
        c.bus.write32(child + NETFE_VTABLE, child_table);
        vslot(
            c,
            child_table,
            UI_SLOT_V24,
            [8, -8, 16][variant as usize % 3],
            1,
            0x07,
        );
        // The error code of the 0x102 message: "time" (class 9) runs the timeout handler, class 10
        // an unknown code (reconnect and session clean-up), "cdev", "maut" and a plain code.
        let code = if class == 10 {
            [0x7469_6d66, ERR_CODE_CDEV, ERR_CODE_MAUT, ERR_TEXTS[0].0][variant as usize % 4]
        } else if class != 9 && variant % 2 == 1 {
            0x7469_6d66
        } else {
            0x7469_6d65
        };
        c.bus.write32(param + 8, code);
        c.bus.write32(LOBBY_GP, LOBBY);
        answer(
            c,
            LOBBY_MAN_GET_KICK_REASON,
            0,
            [0, 1, 0x1_0000_0000][(variant / 3 % 3) as usize],
        );
        answer(
            c,
            EA_MEM_ALLOC_NAMED,
            0,
            [0x00a1_0000, 0x1234_5678_00a1_0000][variant as usize % 2],
        );
        let state = [0x00a2_0000, 0xffff_ffff_8000_0100, 0x1_0000_0000][(variant / 2 % 3) as usize];
        answer(c, C_FE_STATE_LOBBY_MENU_CTOR, 0, state);
        answer(c, C_FE_STATE_ONLINE_MAIN_MENU_CTOR, 0, state);
        answer(
            c,
            NET_FE_STATE_GET_POPUP,
            0,
            [u64::from(popup), wide(variant, popup)][variant as usize % 2],
        );
        c.g[A0][0] = wide(seed, OBJ);
        c.g[A1][0] = P1_MESSAGES[class as usize];
        c.g[A2][0] = wide(seed + 1, param);
        unwind_some(c, seed, 12);
    }

    // Every case of the jump table (0xdc lobby menu unless a kick reason is set, 0xef main menu,
    // 0x102 timeout or error popup, 0xdd/0xde/0xe0/0xe1 forwarded to the child when there is one,
    // 0x115/0x116 disconnected popup) and the ranges outside it; the kick reason, state and popup
    // answers vary in the whole register. The error popup is the real `ShowNetErrorPopup` on the
    // old side (its out-word lent on the stack, read back for the show call) against the typed
    // owned-result core, for an unknown code (reconnect and session clean-up), "cdev", "maut" and a
    // plain code; every call unwinds. Not reached here: "lock" and "down" (own tests above).
    #[test]
    fn net_fe_state_handle_net_event_boundary() {
        fakes::boundary_mapped(
            old_handle,
            new_handle,
            216,
            &p1_handle_event_fixture,
            handle_map,
            &[],
        );
    }

    // ---- NetFEState_OnNetTimeout ----

    // The popup fields and the timeout text; the buddy session as in slot 32 (no manager,
    // connected or not, reconnecting, lobby disconnect), then the buddy and lobby disconnects with
    // the manager re-read, the connection manager and the disconnect-all with its whole answer;
    // every call unwinds.
    #[test]
    fn net_fe_state_on_net_timeout_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a8f98__generated,
            net_fe_state_on_net_timeout_a,
            256,
            &|c, seed| {
                machine(c, seed, 0x001a_8f98);
                read_mask(c, NET_FE_STATE_SHOW_POPUP, 0x03);
                p1_fill(c, OBJ, 0x800);
                let popup = FIXTURE + 0x1400;
                p1_fill(c, popup, 0x200);
                answer(
                    c,
                    NET_FE_STATE_GET_POPUP,
                    0,
                    [u64::from(popup), wide(seed, popup)][(seed >> 7 & 1) as usize],
                );
                answer(
                    c,
                    NET_GET_CONN_MANAGER,
                    0,
                    [0x00a3_0000, 0xffff_ffff_8000_0200][(seed >> 7 & 1) as usize],
                );
                p1_buddy_world(c, seed);
                c.g[A0][0] = wide(seed, OBJ);
                unwind_some(c, seed, 13);
            },
        );
    }

    // ---- cFEStateAuthDNASError ----

    result_pair!(
        old_dnas_ctor,
        new_dnas_ctor,
        ssx3_ee::s03::f_001b6ab8__generated,
        c_fe_state_auth_dnas_error_ctor_a
    );

    // `this`, engine and parent reach the base constructor whole, the three texts (a3, t0, t1)
    // are stored at +0x6d0/+0x6d4/+0x6d8, the vtable and kind written after the call; the
    // constructor changes the fields the derived constructor then overwrites (they were garbage);
    // the base constructor can unwind.
    #[test]
    fn c_fe_state_auth_dnas_error_ctor_boundary() {
        fakes::boundary(old_dnas_ctor, new_dnas_ctor, 24, &|c, seed| {
            machine(c, seed, 0x001b_6ab8);
            p1_fill(c, OBJ, 0x800);
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, 0x00b0_0001);
            c.g[A2][0] = wide(seed + 2, 0x00b0_0002);
            c.g[A3][0] = wide(seed + 3, 0x00b0_0003);
            c.g[T0][0] = wide(seed + 4, 0x00b0_0004);
            c.g[T1][0] = wide(seed + 5, 0x00b0_0005);
            effect(c, NET_FE_STATE_CTOR, 0, OBJ + 0x6d0, 0x1111_1111);
            unwind_some(c, seed, 1);
        });
    }

    // The vtable is written before the base destructor, which gets `this` and the whole flags;
    // the base destructor can unwind.
    #[test]
    fn cfe_state_auth_dnas_error_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001b6b28__generated,
            cfe_state_auth_dnas_error_dtor_a,
            24,
            &|c, seed| {
                machine(c, seed, 0x001b_6b28);
                p1_fill(c, OBJ, 0x800);
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, [0, 1, 3, 0xffff_ffff][seed as usize % 4]);
                unwind_some(c, seed, 1);
            },
        );
    }

    // The engine is read before the name hash (the hash changes it, the creation still sees the
    // old one); the screen is null, a pointer, whole-register or upper-word only (the frame
    // starts only for a non-zero register); every call unwinds.
    #[test]
    fn cfe_state_auth_dnas_error_init_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001b6b50__generated,
            cfe_state_auth_dnas_error_init_a,
            72,
            &|c, seed| {
                machine(c, seed, 0x001b_6b50);
                p1_fill(c, OBJ, 0x800);
                c.bus.write32(OBJ + UISTATE_ENGINE, FIXTURE + 0x1000);
                if seed % 2 == 1 {
                    effect(c, STR_HASH, 0, OBJ + UISTATE_ENGINE, FIXTURE + 0x1100);
                }
                answer(
                    c,
                    UI_ENGINE_CREATE_SCREEN,
                    0,
                    [0, 0x00b1_2340, 0x1_0000_0000, 0xffff_ffff_8000_0100][(seed / 2 % 4) as usize],
                );
                c.g[A0][0] = wide(seed, OBJ);
                unwind_some(c, seed, 3);
            },
        );
    }

    // Each of the five names matches in its turn (the object's name is re-read before every
    // hash: a hash can change it, which makes the second name match), none matches, and one
    // hash matches only in the low word (the whole-register compare fails); the icon widget gets
    // its virtual show call, the last widget's flag word gets bit 3; every call unwinds.
    #[test]
    fn c_fe_state_auth_dnas_error_on_widget_created_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001b6bb8__generated,
            c_fe_state_auth_dnas_error_on_widget_created_a,
            216,
            &|c, seed| {
                machine(c, seed, 0x001b_6bb8);
                p1_fill(c, OBJ, 0x800);
                let widget = FIXTURE + 0x1000;
                let table = FIXTURE + 0x1100;
                p1_fill(c, widget, 0x100);
                c.bus.write32(widget + NETFE_VTABLE, table);
                vslot(
                    c,
                    table,
                    UI_SLOT_V9,
                    [8, -8, 16][seed as usize % 3],
                    1,
                    0x03,
                );
                let name = [0x1234_5678u32, 0x8000_1234][(seed / 3 % 2) as usize];
                c.bus.write32(widget + 0x38, name);
                let sign_extended = name as i32 as i64 as u64;
                // Stage `matching` (0..5) answers the name's value; 5..8 answer it only in the
                // low word at stage 4, 3 or 0; 8: no stage matches.
                let matching = seed / 6 % 9;
                for stage in 0..5u32 {
                    let low_only = matching >= 5
                        && matching < 8
                        && stage == [4, 3, 0][(matching - 5) as usize];
                    let value = if stage == matching {
                        sign_extended
                    } else if low_only {
                        sign_extended | 0x1234_5678_0000_0000
                    } else {
                        0x00c0_0000 + u64::from(stage)
                    };
                    answer(c, STR_HASH, stage, value);
                }
                // A hash changes the name: the next stage matches the new one.
                if seed % 2 == 1 && matching == 1 {
                    let renamed = 0x0abc_def0u32;
                    effect(c, STR_HASH, 0, widget + 0x38, renamed);
                    answer(c, STR_HASH, 1, u64::from(renamed));
                }
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, widget);
                unwind_some(c, seed, 5);
            },
        );
    }

    result_pair!(
        old_dnas_transition_in,
        new_dnas_transition_in,
        ssx3_ee::s03::f_001b6c98__generated,
        cfe_state_auth_dnas_error_transition_in_a
    );

    // Leaving (a zero register: nothing happens, answers 1) and entering (also with a register
    // only the upper word makes non-zero); each of the three texts empty, non-empty or non-empty
    // in the upper word only decides between hiding its widget (virtual call) and setting its
    // text; the frame lookups answer "none" (0xffff), a frame, or a value that differs from
    // 0xffff only in the upper word; every call unwinds.
    #[test]
    fn cfe_state_auth_dnas_error_transition_in_boundary() {
        fakes::boundary(
            old_dnas_transition_in,
            new_dnas_transition_in,
            324,
            &|c, seed| {
                machine(c, seed, 0x001b_6c98);
                p1_fill(c, OBJ, 0x800);
                c.bus.write32(OBJ + UISTATE_SCREEN, FIXTURE + 0x1000);
                let widgets = [FIXTURE + 0x1100, FIXTURE + 0x1200, FIXTURE + 0x1300];
                let tables = [FIXTURE + 0x1400, FIXTURE + 0x1500, FIXTURE + 0x1600];
                let fields = [DNAS_WIDGET_1, DNAS_WIDGET_0, DNAS_WIDGET_2];
                for i in 0..3usize {
                    p1_fill(c, widgets[i], 0x40);
                    c.bus.write32(widgets[i] + NETFE_VTABLE, tables[i]);
                    vslot(c, tables[i], UI_SLOT_V9, [8, -8, 16][i], 1 + i as u32, 0x03);
                    c.bus.write32(OBJ + fields[i], widgets[i]);
                }
                c.bus.write32(OBJ + DNAS_TEXT_0, FIXTURE + 0x1700);
                c.bus.write32(OBJ + DNAS_TEXT_1, FIXTURE + 0x1740);
                c.bus.write32(OBJ + DNAS_TEXT_2, FIXTURE + 0x1780);
                let length = |digit: u32| [0u64, 5, 0x1_0000_0000][digit as usize];
                // Calls to the string length: text 1 first, then text 0, then text 2.
                answer(c, U_STR_LEN_2, 0, length(seed % 3));
                answer(c, U_STR_LEN_2, 1, length(seed / 3 % 3));
                answer(c, U_STR_LEN_2, 2, length(seed / 9 % 3));
                let lookup = |digit: u32| [0xffffu64, 0x1234, 0x1_0000_ffff][digit as usize];
                answer(c, UI_SCREEN_LOOKUP_VALUE, 0, lookup(seed / 27 % 3));
                answer(c, UI_SCREEN_LOOKUP_VALUE, 1, lookup(seed / 81 % 3));
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = match seed / 243 % 2 {
                    0 => 0x1_0000_0000,
                    _ => wide(seed, 1),
                };
                if seed % 40 == 39 {
                    c.g[A1][0] = 0;
                }
                unwind_some(c, seed, 12);
            },
        );
    }

    result_pair!(
        old_dnas_v24,
        new_dnas_v24,
        ssx3_ee::s03::f_001b6e10__generated,
        c_fe_state_auth_dnas_error_v24_a
    );

    // The child's slot-24 method gets the two incoming words unchanged and its whole answer comes
    // back; it can unwind.
    #[test]
    fn c_fe_state_auth_dnas_error_v24_boundary() {
        fakes::boundary(old_dnas_v24, new_dnas_v24, 40, &|c, seed| {
            machine(c, seed, 0x001b_6e10);
            p1_fill(c, OBJ, 0x800);
            let child = FIXTURE + 0x1000;
            let table = FIXTURE + 0x1100;
            p1_fill(c, child, 0x40);
            c.bus.write32(OBJ + UISTATE_CHILD, child);
            c.bus.write32(child + NETFE_VTABLE, table);
            let method = vslot(
                c,
                table,
                UI_SLOT_V24,
                [8, -8, 16][seed as usize % 3],
                1,
                0x07,
            );
            answer(
                c,
                method,
                0,
                [0, 1, 0x1_0000_0000, 0xffff_ffff_8000_0000][(seed / 3 % 4) as usize],
            );
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, 0xd4);
            c.g[A2][0] = wide(seed + 2, FIXTURE + 0x1200);
            unwind_some(c, seed, 1);
        });
    }

    // Actions 0..4 and 9 and up (also only in the upper word, or all ones) go to the base handler
    // with the incoming words; 5 and 6 go to the child's slot 17 with `this` and 0xf; 7 and 8 do
    // nothing; every call unwinds.
    #[test]
    fn c_fe_state_auth_dnas_error_on_widget_action_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001b6e40__generated,
            c_fe_state_auth_dnas_error_on_widget_action_a,
            132,
            &|c, seed| {
                machine(c, seed, 0x001b_6e40);
                p1_fill(c, OBJ, 0x800);
                let child = FIXTURE + 0x1000;
                let table = FIXTURE + 0x1100;
                p1_fill(c, child, 0x40);
                c.bus.write32(OBJ + UISTATE_CHILD, child);
                c.bus.write32(child + NETFE_VTABLE, table);
                vslot(
                    c,
                    table,
                    UI_SLOT_V17,
                    [8, -8, 16][seed as usize % 3],
                    1,
                    0x07,
                );
                let action = [
                    0,
                    1,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    0x1_0000_0005,
                    0x1_0000_0000,
                    0xffff_ffff_ffff_ffff,
                ][(seed / 3 % 12) as usize];
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, FIXTURE + 0x1200);
                c.g[A2][0] = action;
                unwind_some(c, seed, 1);
            },
        );
    }

    result_pair!(
        old_dnas_notify,
        new_dnas_notify,
        ssx3_ee::s03::f_001b6ea8__generated,
        fe_state_auth_dnas_error_on_widget_notify_a
    );

    // Keys 0..7 answer 0x101, 8 and 9 answer 0x100, 10 and up (also only in the upper word) 0x101.
    #[test]
    fn fe_state_auth_dnas_error_on_widget_notify_boundary() {
        fakes::boundary_mapped(
            old_dnas_notify,
            new_dnas_notify,
            16,
            &|c, seed| {
                machine(c, seed, 0x001b_6ea8);
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, 0x33);
                c.g[A2][0] = [
                    0,
                    1,
                    7,
                    8,
                    9,
                    10,
                    11,
                    0x1_0000_0000,
                    0x1_0000_0008,
                    0xffff_ffff_ffff_ffff,
                    2,
                    3,
                    4,
                    5,
                    6,
                    12,
                ][seed as usize % 16];
            },
            fakes::kernel_map,
            &[],
        );
    }
}

#[cfg(test)]
mod t2 {
    use super::harness::*;
    use super::*;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    use crate::difftest::GAME_GP;

    // Fixture layout (all inside FIXTURE..FIXTURE + 0x2400).
    const THIS: u32 = FIXTURE;
    const ENGINE: u32 = FIXTURE + 0x800;
    const ENGINE2: u32 = FIXTURE + 0x840;
    const THIS_VT: u32 = FIXTURE + 0x900;
    const OWNER: u32 = FIXTURE + 0xb00;
    const OWNER2: u32 = FIXTURE + 0xb80;
    const OWNER_VT: u32 = FIXTURE + 0xc00;
    const OWNER_VT2: u32 = FIXTURE + 0xd00;
    const SENDER: u32 = FIXTURE + 0xe00;
    const SENDER2: u32 = FIXTURE + 0xe80;
    const POPUP: u32 = FIXTURE + 0x1000;
    const POPUP2: u32 = FIXTURE + 0x1400;
    const STATE: u32 = FIXTURE + 0x1800;
    const CONNECTION: u32 = FIXTURE + 0x1880;
    const CLOCK: u32 = FIXTURE + 0x1900;
    const UI_VT: u32 = FIXTURE + 0x1a00;
    const UI_A: u32 = FIXTURE + 0x1b00;
    const UI_B: u32 = FIXTURE + 0x1b80;
    const UI_C: u32 = FIXTURE + 0x1c00;
    const SCREEN: u32 = FIXTURE + 0x1d00;
    const SCREEN2: u32 = FIXTURE + 0x1e00;
    const SCREEN_OWNER: u32 = FIXTURE + 0x1f00;
    const SCREEN_OWNER2: u32 = FIXTURE + 0x1f80;
    const SCREEN_ENGINE: u32 = FIXTURE + 0x2000;
    const SCREEN_ENGINE2: u32 = FIXTURE + 0x2040;
    const MESSENGER: u32 = FIXTURE + 0x2100;
    const LIST: u32 = FIXTURE + 0x2200;
    const LIST_VT: u32 = FIXTURE + 0x2300;

    /// The event kinds the handlers look at, and some they do not (including values whose low word
    /// matches a kind but whose upper word does not).
    const KINDS: [u64; 16] = [
        0xf,
        0x14,
        0x15,
        0x16,
        0x10,
        0x11,
        0x12,
        0x13,
        0x17,
        0,
        0x100,
        0xffff_ffff_ffff_ffff,
        0x1_0000_000f,
        0x1_0000_0014,
        0x1_0000_0016,
        0xffff_ffff_0000_0015,
    ];

    fn fill_object(c: &mut Cpu, address: u32, bytes: u32, salt: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(address + offset, 0xa5a5_0000 ^ salt ^ offset);
        }
    }

    /// The state under test (`THIS`) with its vtable (slot 32 is a fake), engine, owner (whose slot
    /// 17 is a fake) and screen.
    fn scene(c: &mut Cpu, seed: u32) {
        fill_object(c, THIS, 0x800, seed);
        fill_object(c, SENDER, 0x40, seed);
        fill_object(c, SENDER2, 0x40, seed);
        fill_object(c, POPUP, 0x400, seed);
        fill_object(c, POPUP2, 0x400, seed);
        c.bus.write32(THIS + 0x8, THIS_VT);
        c.bus.write32(
            THIS + 0x10,
            [ENGINE, ENGINE, 0x8000_0100, 0xffff_fff0][seed as usize / 5 % 4],
        );
        c.bus.write32(THIS + 0x20, OWNER);
        c.bus.write32(THIS + 0x40, SCREEN);
        c.bus.write32(OWNER + 8, OWNER_VT);
        c.bus.write32(OWNER2 + 8, OWNER_VT2);
        let delta = [0i16, 0x20, -0x10, 0x7ff0, -0x8000][seed as usize % 5];
        vslot(c, THIS_VT, STATE_SLOT_V32, delta, 0, 0x07);
        vslot(c, OWNER_VT, STATE_SLOT_OWNER_NOTIFY, 8, 1, 0x0f);
        vslot(c, OWNER_VT2, STATE_SLOT_OWNER_NOTIFY, -4, 1, 0x0f);
    }

    /// `a0 = this`, `a1 = sender`, `a2 = kind`, a garbage `a3` the handlers must not forward.
    fn event_args(c: &mut Cpu, seed: u32, sender: u64, kind: u64) {
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = sender;
        c.g[A2][0] = kind;
        c.g[A3][0] = wide(seed + 7, 0x0bad_0003);
    }

    fn kind_for(seed: u32) -> u64 {
        KINDS[seed as usize % KINDS.len()]
    }

    fn sender_for(seed: u32) -> u64 {
        [wide(seed, SENDER), sx(0x8000_0040), 0, u64::from(SENDER2)][(seed / 16 % 4) as usize]
    }

    // OnChildEventDefault: kinds 0xf..0x12 and 0x14 call CloseTopStates (engine read whole,
    // sign-extended, unwind), 0x13 and 0x15 do nothing, 0x16 clears the popup word only when the
    // sender equals it as a whole register (popup words positive, negative; senders equal
    // sign-extended, equal zero-extended, different), out-of-range kinds (also with only the low
    // word in range) do nothing. Not reachable: nothing (every table entry is hit).
    #[test]
    fn net_fe_state_on_child_event_default_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a93d0__generated,
            net_fe_state_on_child_event_default_a,
            160,
            &|c, seed| {
                machine(c, seed, 0x001a_93d0);
                scene(c, seed);
                let popup_word = [POPUP, 0x8000_1234, 0, POPUP][(seed / 7 % 4) as usize];
                c.bus.write32(THIS + NETFE_POPUP, popup_word);
                let sender = [
                    sx(popup_word),
                    u64::from(popup_word),
                    sx(popup_word) ^ 0x1_0000_0000,
                    u64::from(SENDER),
                ][(seed / 3 % 4) as usize];
                event_args(c, seed, sender, kind_for(seed));
                unwind_some(c, seed, 1);
            },
        );
    }

    // OnMessengerPopupEvent: kind 0xf (also with a changed upper word: other path) runs the default
    // handler, allocates, constructs the character select state with the engine read after the
    // allocation (an effect changes it), switches state; every call can unwind.
    #[test]
    fn net_fe_state_on_messenger_popup_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9268__generated,
            net_fe_state_on_messenger_popup_event_a,
            160,
            &|c, seed| {
                machine(c, seed, 0x001a_9268);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                c.bus.write32(THIS + 0x10, ENGINE);
                if seed / 3 % 2 == 1 {
                    effect(c, EA_MEM_ALLOC_NAMED, 0, THIS + 0x10, ENGINE2);
                }
                unwind_some(c, seed, 4);
            },
        );
    }

    // OnChallengePopupEvent: kinds 0x15 (answer 2) and 0xf (answer 0) with the default handler;
    // 0x16 calls slot 32 of the state (delta varies), then notifies the owner (slot 17, delta
    // varies, a3 = owner) only while the answer word is still zero: it starts zero or not, and the
    // slot-32 fake sets it (nonzero / zero) or repoints the owner (the typed side re-reads both);
    // other kinds (also with a matching low word) take the default handler. Unwind at every call.
    #[test]
    fn net_fe_state_on_challenge_popup_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a92d8__generated,
            net_fe_state_on_challenge_popup_event_a,
            192,
            &|c, seed| {
                machine(c, seed, 0x001a_92d8);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                let initial = [0u32, 3, 0x8000_0000][(seed / 4 % 3) as usize];
                c.bus.write32(THIS + 0x6bc, initial);
                match seed / 12 % 4 {
                    1 => effect(c, fakes::FAKE, 0, THIS + 0x6bc, 0),
                    2 => effect(c, fakes::FAKE, 0, THIS + 0x6bc, 9),
                    3 => effect(c, fakes::FAKE, 0, THIS + 0x20, OWNER2),
                    _ => {}
                }
                unwind_some(c, seed, 3);
            },
        );
    }

    // OnMemCardLoginPopupEvent: kind 0x16 calls slot 32 (delta varies), allocates, constructs the
    // login state with the engine read after the allocation (an effect changes it), switches state
    // and runs the default handler; every other kind (also with a matching low word) is the default
    // handler alone. Unwind at every call.
    #[test]
    fn net_fe_state_on_mem_card_login_popup_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9438__generated,
            net_fe_state_on_mem_card_login_popup_event_a,
            192,
            &|c, seed| {
                machine(c, seed, 0x001a_9438);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                if seed / 5 % 2 == 1 {
                    effect(c, EA_MEM_ALLOC_NAMED, 0, THIS + 0x10, ENGINE2);
                }
                unwind_some(c, seed, 5);
            },
        );
    }

    // OnKeyboardPopupEvent: kind 0x15 and others run the default handler only; 0x16 calls slot 32
    // (delta varies), clears the keyboard word (+0x69c, set to a pointer first) and runs the default
    // handler. Unwind at every call.
    #[test]
    fn net_fe_state_on_keyboard_popup_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a94e0__generated,
            net_fe_state_on_keyboard_popup_event_a,
            160,
            &|c, seed| {
                machine(c, seed, 0x001a_94e0);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                c.bus.write32(THIS + NETFE_KEYBOARD, SENDER);
                unwind_some(c, seed, 2);
            },
        );
    }

    // OnSessionLostPopupEvent: other kinds are the default handler alone. Kinds 0xf and 0x14: the
    // default handler, the kick reason of the lobby (word at gp - 0xc8, also negative; answer zero,
    // nonzero, nonzero with a zero low word), the online guard word at gp + 0x1d98 (zero, set; an
    // effect changes it after the kick call, so it must be read after): chat room only for a kick
    // reason and a clear guard, else the main menu; engine read after the allocation (effect).
    // Unwind at every call.
    #[test]
    fn net_fe_state_on_session_lost_popup_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9578__generated,
            net_fe_state_on_session_lost_popup_event_a,
            240,
            &|c, seed| {
                machine(c, seed, 0x001a_9578);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                c.bus.write32(
                    GAME_GP.wrapping_sub(0xc8),
                    [0x0123_4560, 0x8000_0010][(seed / 2 % 2) as usize],
                );
                let guard = GAME_GP + 0x1d98;
                c.bus
                    .write32(guard, [0, 0x8000_0000, 0, 1][(seed / 5 % 4) as usize]);
                let answer_value: u64 =
                    [0, 3, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][(seed / 3 % 4) as usize];
                answer(c, LOBBY_MAN_GET_KICK_REASON, 0, answer_value);
                match seed / 20 % 3 {
                    1 => effect(c, LOBBY_MAN_GET_KICK_REASON, 0, guard, 0),
                    2 => effect(c, LOBBY_MAN_GET_KICK_REASON, 0, guard, 5),
                    _ => {}
                }
                if seed / 7 % 2 == 1 {
                    effect(c, EA_MEM_ALLOC_NAMED, 0, THIS + 0x10, ENGINE2);
                }
                unwind_some(c, seed, 5);
            },
        );
    }

    // OnChildEventIgnoreClose: kinds 0xf and 0x14 do nothing at all (no call); every other kind
    // (also with only the low word matching) forwards this, sender and kind to the default handler.
    #[test]
    fn net_fe_state_on_child_event_ignore_close_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9638__generated,
            net_fe_state_on_child_event_ignore_close_a,
            160,
            &|c, seed| {
                machine(c, seed, 0x001a_9638);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                unwind_some(c, seed, 1);
            },
        );
    }

    // OnDisconnectedPopupEvent: other kinds are the default handler alone. Kinds 0xf and 0x14: the
    // default handler, close all popups (engine read, also negative), the engine read again after
    // that call (effect), the left-state word at +0x58 set, the active state's flags or'ed with 0x80
    // (flags word with the sign bit, zero, ones), allocation with the engine read once more
    // afterwards (effect), the login state constructed and entered, the shown marker cleared.
    // Unwind at every call.
    #[test]
    fn net_fe_state_on_disconnected_popup_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9668__generated,
            net_fe_state_on_disconnected_popup_event_a,
            240,
            &|c, seed| {
                machine(c, seed, 0x001a_9668);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                c.bus.write32(THIS + NETFE_DISCONNECT_SHOWN, 7);
                c.bus.write32(
                    STATE + UI_STATE_FLAGS,
                    [0, 0x8000_0001, 0xffff_ffff, 0x100][(seed / 3 % 4) as usize],
                );
                answer(c, UI_STATE_MGR_GET_ACTIVE_STATE, 0, u64::from(STATE));
                if seed / 5 % 2 == 1 {
                    effect(c, UI_STATE_MGR_CLOSE_ALL_POPUPS, 0, THIS + 0x10, ENGINE2);
                }
                if seed / 9 % 2 == 1 {
                    effect(c, EA_MEM_ALLOC_NAMED, 0, THIS + 0x10, 0x8000_0200);
                }
                unwind_some(c, seed, 6);
            },
        );
    }

    // OnNetInterruptedPopupEvent: the same shape as the disconnected handler with the net config
    // state (alloc 0x91c); the same fixture variations and unwinds.
    #[test]
    fn net_fe_state_on_net_interrupted_popup_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9710__generated,
            net_fe_state_on_net_interrupted_popup_event_a,
            240,
            &|c, seed| {
                machine(c, seed, 0x001a_9710);
                scene(c, seed);
                event_args(c, seed, sender_for(seed), kind_for(seed));
                c.bus.write32(THIS + NETFE_DISCONNECT_SHOWN, 7);
                c.bus.write32(
                    STATE + UI_STATE_FLAGS,
                    [0, 0x8000_0001, 0xffff_ffff, 0x100][(seed / 3 % 4) as usize],
                );
                answer(c, UI_STATE_MGR_GET_ACTIVE_STATE, 0, u64::from(STATE));
                if seed / 5 % 2 == 1 {
                    effect(c, UI_STATE_MGR_CLOSE_ALL_POPUPS, 0, THIS + 0x10, ENGINE2);
                }
                if seed / 9 % 2 == 1 {
                    effect(c, EA_MEM_ALLOC_NAMED, 0, THIS + 0x10, 0x8000_0200);
                }
                unwind_some(c, seed, 6);
            },
        );
    }

    // OnChildEvent: a sender equal to the keyboard word (whole register: also with a changed upper
    // word, which is another sender) goes to the keyboard handler; otherwise the id word of the
    // sender (0x832..=0x83e each, the gaps, below and above the range, negative, wide) picks the
    // handler, defaulting to the default handler. Every handler receives this, sender and kind
    // (masks widened to a0..a2); the call can unwind.
    #[test]
    fn net_fe_state_on_child_event_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a97b8__generated,
            net_fe_state_on_child_event_a,
            240,
            &|c, seed| {
                machine(c, seed, 0x001a_97b8);
                scene(c, seed);
                for target in [
                    NET_FE_STATE_ON_KEYBOARD_POPUP_EVENT,
                    NET_FE_STATE_ON_MEM_CARD_LOGIN_POPUP_EVENT,
                    NET_FE_STATE_ON_MESSENGER_POPUP_EVENT,
                    NET_FE_STATE_ON_CHALLENGE_POPUP_EVENT,
                    NET_FE_STATE_ON_SESSION_LOST_POPUP_EVENT,
                    NET_FE_STATE_ON_CHILD_EVENT_IGNORE_CLOSE,
                    NET_FE_STATE_ON_DISCONNECTED_POPUP_EVENT,
                    NET_FE_STATE_ON_NET_INTERRUPTED_POPUP_EVENT,
                    NET_FE_STATE_ON_CHILD_EVENT_DEFAULT,
                ] {
                    read_mask(c, target, 0x07);
                }
                let ids: [u32; 20] = [
                    0x832,
                    0x833,
                    0x834,
                    0x835,
                    0x836,
                    0x837,
                    0x838,
                    0x839,
                    0x83a,
                    0x83b,
                    0x83c,
                    0x83d,
                    0x83e,
                    0x831,
                    0x83f,
                    0x0,
                    0x8000_0832,
                    0xffff_ffff,
                    0x7fff_0832,
                    0xffff_f832,
                ];
                c.bus
                    .write32(SENDER + UI_CHILD_ID, ids[seed as usize % ids.len()]);
                c.bus
                    .write32(SENDER2 + UI_CHILD_ID, ids[(seed as usize + 3) % ids.len()]);
                let keyboard = [SENDER, SENDER2, 0, 0x8000_0040][(seed / 20 % 4) as usize];
                c.bus.write32(THIS + NETFE_KEYBOARD, keyboard);
                let sender = [
                    u64::from(SENDER),
                    u64::from(SENDER2),
                    wide(seed, SENDER),
                    u64::from(SENDER) | 0x1_0000_0000,
                ][(seed / 80 % 4) as usize];
                event_args(c, seed, sender, kind_for(seed));
                unwind_some(c, seed, 1);
            },
        );
    }

    // MakePasswordMask: the string length answers 0 (a space and the terminator after it), 1, 5, 62,
    // 63, 64 and 100 (at most 63 stars; terminator after the whole length), negative (no star,
    // terminator before the text), and wide values (positive with a nonzero upper word: 63 stars,
    // terminator at the low word; negative with a low word: none). The object around the text is
    // pre-filled to see every store. The length call can unwind.
    #[test]
    fn net_fe_state_make_password_mask_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a98b8__generated,
            net_fe_state_make_password_mask_a,
            120,
            &|c, seed| {
                machine(c, seed, 0x001a_98b8);
                fill_object(c, THIS, 0x800, seed);
                let length: [u64; 12] = [
                    0,
                    1,
                    5,
                    62,
                    63,
                    64,
                    100,
                    0xffff_ffff_ffff_ffff,
                    0x1_0000_0003,
                    0xffff_ffff_0000_0005,
                    2,
                    3,
                ];
                answer(c, STRLEN, 0, length[seed as usize % length.len()]);
                c.g[A0][0] = wide(seed, THIS);
                c.g[A1][0] = wide(seed + 1, 0x0123_4560);
                c.g[A2][0] = wide(seed + 2, 0x55);
                unwind_some(c, seed, 1);
            },
        );
    }

    // ShowDisconnectedPopup: a marker already set (+0x6ac nonzero, also negative) does nothing; else
    // it is set, all popups are closed (engine read before the marker store), the shared popup is
    // fetched (answer is a fixture popup or a second one), the option text and body text are
    // hashed, the body wording depends on the first word of the connection manager (zero, set,
    // negative) and the popup is shown (ShowPopup masked to a0, a1). The seven calls can unwind.
    #[test]
    fn net_fe_state_show_disconnected_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9930__generated,
            net_fe_state_show_disconnected_popup_a,
            160,
            &|c, seed| {
                machine(c, seed, 0x001a_9930);
                scene(c, seed);
                read_mask(c, NET_FE_STATE_SHOW_POPUP, 0x03);
                c.g[A0][0] = wide(seed, THIS);
                c.g[A1][0] = wide(seed + 1, 0x0123_0001);
                c.bus.write32(
                    THIS + NETFE_DISCONNECT_SHOWN,
                    [0, 0, 0, 1, 0x8000_0000][(seed % 5) as usize],
                );
                answer(
                    c,
                    NET_FE_STATE_GET_POPUP,
                    0,
                    u64::from([POPUP, POPUP2][(seed / 5 % 2) as usize]),
                );
                answer(c, NET_GET_CONN_MANAGER, 0, u64::from(CONNECTION));
                c.bus.write32(
                    CONNECTION,
                    [0, 1, 0x8000_0000, 0xffff_ffff][(seed / 10 % 4) as usize],
                );
                unwind_some(c, seed, 7);
            },
        );
    }

    // FillYesNoList: the flags word (zero, bit 0, bit 7, ones, sign bit) gets bit 0 cleared and bit 7
    // set; entries hashed and added in order (flags 1 then 0); the selection argument is the value
    // compared to zero as a whole register (0, 1, 2, a nonzero value with a zero low word, ones);
    // the list's setVisible (delta varies, whole list address with upper bits) is called with 1. The
    // six calls can unwind.
    #[test]
    fn net_fe_state_fill_yes_no_list_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9a18__generated,
            net_fe_state_fill_yes_no_list_a,
            120,
            &|c, seed| {
                machine(c, seed, 0x001a_9a18);
                fill_list(c, seed);
                unwind_some(c, seed, 6);
            },
        );
    }

    // FillOnOffList: the same fixture as FillYesNoList with the on/off strings.
    #[test]
    fn net_fe_state_fill_on_off_list_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9ab8__generated,
            net_fe_state_fill_on_off_list_a,
            120,
            &|c, seed| {
                machine(c, seed, 0x001a_9ab8);
                fill_list(c, seed);
                unwind_some(c, seed, 6);
            },
        );
    }

    fn fill_list(c: &mut Cpu, seed: u32) {
        fill_object(c, LIST, 0x100, seed);
        c.bus.write32(LIST + 8, LIST_VT);
        c.bus.write32(
            LIST + UI_LIST_FLAGS,
            [0, 1, 0x80, 0xffff_ffff, 0x8000_0001, 0x7fff_fffe][seed as usize % 6],
        );
        let delta = [0i16, 0x10, -0x20, 0x7ff0][(seed / 6 % 4) as usize];
        vslot(c, LIST_VT, UI_SLOT_SET_VISIBLE, delta, 2, 0x03);
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = wide(seed / 3, LIST);
        c.g[A2][0] = [0, 1, 2, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][(seed / 24 % 5) as usize];
        c.g[A3][0] = wide(seed + 7, 0x0bad_0003);
    }

    // OpenMessenger: allocation, the messenger constructed with the engine read after the
    // allocation (effect) and `this`, its id word set, then pushed on the manager of the engine of
    // the owner behind the screen word (`this + 0x40`, repointed by an effect after the
    // constructor: it must be read after it; the screen's owner and engine words also whole,
    // sign-extended). The three calls can unwind.
    #[test]
    fn net_fe_state_open_messenger_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9b58__generated,
            net_fe_state_open_messenger_a,
            120,
            &|c, seed| {
                machine(c, seed, 0x001a_9b58);
                scene(c, seed);
                fill_object(c, SCREEN, 0x100, seed);
                fill_object(c, SCREEN2, 0x100, seed);
                fill_object(c, SCREEN_OWNER, 0x40, seed);
                fill_object(c, SCREEN_OWNER2, 0x40, seed);
                c.bus.write32(SCREEN + 0xd0, SCREEN_OWNER);
                c.bus.write32(SCREEN2 + 0xd0, SCREEN_OWNER2);
                c.bus.write32(
                    SCREEN_OWNER + 0x10,
                    [SCREEN_ENGINE, 0x8000_0100, 0xffff_fff0][(seed / 4 % 3) as usize],
                );
                c.bus.write32(SCREEN_OWNER2 + 0x10, SCREEN_ENGINE2);
                fill_object(c, MESSENGER, 0x40, seed);
                answer(c, C_FE_STATE_NET_MESSENGER_CTOR, 0, u64::from(MESSENGER));
                if seed / 12 % 2 == 1 {
                    effect(c, EA_MEM_ALLOC_NAMED, 0, THIS + 0x10, ENGINE2);
                }
                if seed / 3 % 2 == 1 {
                    effect(c, C_FE_STATE_NET_MESSENGER_CTOR, 0, THIS + 0x40, SCREEN2);
                }
                c.g[A0][0] = wide(seed, THIS);
                c.g[A1][0] = wide(seed + 1, 0x0123_0001);
                unwind_some(c, seed, 3);
            },
        );
    }

    result_pair!(
        old_get_popup,
        new_get_popup,
        ssx3_ee::s03::f_001a9c50__generated,
        net_fe_state_get_popup_a
    );

    // GetPopup: no popup yet (word zero): allocation, engine read after it (effect), the popup base
    // constructor with the engine and `this` (answer: a fixture popup, a negative word, a wide
    // value), the word stored, the popup's +0x178 cleared (through the constructor's whole result),
    // the word read again for the result. An existing popup: its option block (+0xbc) reset, the
    // word read after that call (an effect repoints it to a second popup), +0x178 cleared there.
    // Every call can unwind.
    #[test]
    fn net_fe_state_get_popup_boundary() {
        fakes::boundary(old_get_popup, new_get_popup, 120, &|c, seed| {
            machine(c, seed, 0x001a_9c50);
            scene(c, seed);
            c.g[A0][0] = wide(seed, THIS);
            c.g[A1][0] = wide(seed + 1, 0x0123_0001);
            let existing = seed % 2 == 1;
            c.bus
                .write32(THIS + NETFE_POPUP, if existing { POPUP } else { 0 });
            answer(
                c,
                C_FE_POPUP_CONFIRM_BASE_CTOR,
                0,
                [
                    u64::from(POPUP),
                    wide(1, POPUP),
                    wide(2, POPUP2),
                    u64::from(POPUP2),
                ][(seed / 2 % 4) as usize],
            );
            if seed / 8 % 2 == 1 {
                effect(
                    c,
                    C_FE_POPUP_CONFIRM_CFG_RESET,
                    0,
                    THIS + NETFE_POPUP,
                    POPUP2,
                );
            }
            if seed / 16 % 2 == 1 {
                effect(c, EA_MEM_ALLOC_NAMED, 0, THIS + 0x10, ENGINE2);
            }
            unwind_some(c, seed, 2);
        });
    }

    // UpdateMessageHints: the clock word (gp + 0x2a74 -> +0x18: small, large, near wrap), a screen
    // word, and each of the three objects present or absent (find answers). The challenge icon:
    // no stamp -> hidden; with a stamp, visible exactly when (now - stamp) % 60 >= 31 (differences
    // 29, 30, 31, 59, 60, and a stamp in the future: wrapping). The message icon and text: no stamp
    // -> both hidden; a stamp -> both blink from the stamp read again after the icon's call (an
    // effect changes it, flipping the answer). Calls can unwind at any of up to nine places.
    #[test]
    fn net_fe_state_update_message_hints_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001aa9b0__generated,
            net_fe_state_update_message_hints_a,
            240,
            &|c, seed| {
                machine(c, seed, 0x001a_a9b0);
                scene(c, seed);
                let now = [1000u32, 0xffff_ffe0, 59, 0x8000_0010][(seed % 4) as usize];
                c.bus.write32(GAME_GP + 0x2a74, CLOCK);
                c.bus.write32(CLOCK + 0x18, now);
                let word = [SCREEN, 0x8000_0040, 0][(seed / 3 % 3) as usize];
                c.bus.write32(THIS + NETFE_SCREEN, word);
                let stamps = |difference: u32| now.wrapping_sub(difference);
                let challenge = [
                    0,
                    stamps(29),
                    stamps(30),
                    stamps(31),
                    stamps(59),
                    stamps(60),
                    now.wrapping_add(7),
                ][(seed / 12 % 7) as usize];
                let message = [
                    0,
                    stamps(31),
                    stamps(30),
                    stamps(45),
                    stamps(120),
                    now.wrapping_add(31),
                ][(seed / 5 % 6) as usize];
                c.bus.write32(THIS + NETFE_CHALLENGE_STAMP, challenge);
                c.bus.write32(THIS + NETFE_MESSAGE_STAMP, message);
                for object in [UI_A, UI_B, UI_C] {
                    fill_object(c, object, 0x40, seed);
                    c.bus.write32(object + 8, UI_VT);
                }
                let delta = [0i16, 0x10, -0x8][(seed / 7 % 3) as usize];
                vslot(c, UI_VT, UI_SLOT_SET_VISIBLE, delta, 2, 0x03);
                let present = (seed / 2) as usize % 8;
                let find = |bit: usize, object: u32| {
                    if present >> bit & 1 == 1 {
                        u64::from(object)
                    } else {
                        0
                    }
                };
                answer(c, UI_SCREEN_FIND_OBJECT, 0, find(0, UI_A));
                answer(c, UI_SCREEN_FIND_OBJECT, 1, find(1, UI_B));
                answer(c, UI_SCREEN_FIND_OBJECT, 2, find(2, UI_C));
                if seed / 9 % 2 == 1 {
                    // After the message icon's call the stamp changes (the icon is the second
                    // setVisible call when the challenge icon is present, else the first).
                    let nth = if present & 1 == 1 { 1 } else { 0 };
                    effect(
                        c,
                        fakes::FAKE + 0x20,
                        nth,
                        THIS + NETFE_MESSAGE_STAMP,
                        now.wrapping_sub(40),
                    );
                }
                c.g[A0][0] = wide(seed, THIS);
                unwind_some(c, seed, 9);
            },
        );
    }

    // ---- UpdateMessageCount ----

    const COUNT_VT: u32 = FIXTURE + 0x2700;
    const COUNT_TEXT: u32 = FIXTURE + 0x2800;
    const COUNT_BUDDY_A: u32 = FIXTURE + 0x2900;
    const COUNT_BUDDY_B: u32 = FIXTURE + 0x2a00;
    const COUNT_LOBBY: u32 = FIXTURE + 0x2b00;
    /// Gate word and magic of the real text chain (`arm_real`).
    const REAL_GATE: u32 = BASE + 0xe010;
    const REAL_MAGIC: u32 = 0x4e31_3563;

    // The old body's private text chain runs for real (the callees' ports, under the unit's
    // gated fakes, so that a replay runs them too): `sprintf` (0x417828), `UIText_SetString`
    // (0x3a0c50) and, inside it, `strlen` (0x416810), the string copy (0x4166f4) and the
    // wide-string length (0x3dbca0). Their calls take no call index, answer or unwind point and
    // are not logged (the typed side formats the count and sets the text natively); the
    // callbacks, the free, the allocation and the converted text stay compared.
    macro_rules! real_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:literal)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(REAL_GATE) != REAL_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ssx3_ee::$module::$old);
                    }
                    run_port(c, $target);
                }
            )*

            fn arm_real(c: &mut Cpu) {
                fakes::hook(
                    std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                    real_sprintf,
                    fakes::prev_cell(real_sprintf),
                );
                $(fakes::hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$module::$slot),
                    $name,
                    fakes::prev_cell($name),
                );)*
                c.bus.write32(REAL_GATE, REAL_MAGIC);
            }
        };
    }

    fn real_sprintf(c: &mut Cpu) {
        if c.bus.read32(REAL_GATE) != REAL_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(real_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        fakes::fold(c, |c| run_port(c, 0x0041_7828))
    }

    /// The setter's internal calls the native owner does in Rust (`UIText_SetString`, its
    /// `SetAsciiString`, the ASCII conversion, `SetWideString`, the wide length and copies and
    /// `strlen`); the callbacks, free, allocation and line count stay compared.
    fn count_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x003a_0c50 | 0x003a_0c70 | 0x0039_7ad8 | 0x003a_0eb0 | 0x003d_bca0 | 0x003d_be20
            | 0x003d_be40 | 0x0041_6810 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    real_slots!(
        (
            real_set_string,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            real_strlen,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            0x0041_6810
        ),
        (
            real_copy,
            s15,
            OVERRIDE_004166F4,
            f_004166f4__generated,
            0x0041_66f4
        ),
        (
            real_wide_length,
            s14,
            OVERRIDE_003DBCA0,
            f_003dbca0__generated,
            0x003d_bca0
        ),
    );

    // UpdateMessageCount. Every exit and branch of the old body, from one fixture:
    // - no screen (1 in 29), the visibility method answering zero / non-zero / upper-word-only;
    // - the last poll 0, 1, 30, 59 (skip), 60, 61, long ago and in the future (poll) ticks back,
    //   the clock small, large and near the wrap;
    // - the buddy manager absent or present at first, `Create` leaving it or not, `IsConnected`
    //   answering zero / one / upper-word-only and clearing the manager, `Reconnect` leaving
    //   another manager or none (then the lobby is disconnected), twice (before and after the
    //   count);
    // - the unread count 0, 1, 7, negative, upper-word-only, and the message stamp zero or set
    //   (started when messages appear, cleared when none are left);
    // - the pending-challenge list empty, with 1 or 16 entries, negative, and a size under one
    //   word, and the challenge stamp zero or set;
    // - the text object absent, or present with its string and line words null or not: the count
    //   shown (setVisible(1), the formatted count set natively) or hidden with the one-space
    //   text (SetString on the constant), the setVisible delta 0 / 0x10 / -8.
    // Every call can unwind. Not reached: nothing.
    #[test]
    fn net_fe_state_update_message_count_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001aab68__generated,
            net_fe_state_update_message_count_a,
            300,
            &|c, seed| {
                machine(c, seed, 0x001a_ab68);
                crate::difftest::put_c_str(c, NETFE_COUNT_FORMAT, "%d");
                arm_real(c);
                scene(c, seed);
                for (target, mask) in [
                    (BUDDY_MAN_CREATE, 0x00),
                    (BUDDY_MAN_IS_CONNECTED, 0x01),
                    (BUDDY_MAN_RECONNECT, 0x01),
                    (BUDDY_MAN_UNREAD_COUNT, 0x01),
                    (LOBBY_MAN_DISCONNECT, 0x01),
                    (STR_HASH, 0x01),
                    (UI_SCREEN_FIND_OBJECT, 0x03),
                    (EA_MEM_FREE, 0x01),
                    (OPERATOR_NEW_NAMED, 0x0f),
                ] {
                    read_mask(c, target, mask);
                }
                let pick = |divisor: u32, modulus: u32| (seed / divisor % modulus) as usize;
                // The screen word, the visibility method and the clock.
                c.bus.write32(
                    THIS + NETFE_SCREEN,
                    if pick(1, 29) == 0 { 0 } else { SCREEN },
                );
                let visible = vslot(
                    c,
                    THIS_VT,
                    UI_SLOT_V29,
                    [0, 0x20, -0x10][pick(2, 3)],
                    5,
                    0x01,
                );
                answer(c, visible, 0, [1, 0x1_0000_0000, 1, 1, 0, 1, 1][pick(3, 7)]);
                let now = [1000u32, 0xffff_ffe0, 59, 0x8000_0010][pick(2, 4)];
                c.bus.write32(GAME_GP + 0x2a74, CLOCK);
                c.bus.write32(CLOCK + 0x18, now);
                let elapsed = [0u32, 1, 59, 60, 61, 30, 1000, 0xffff_fffb, 500, 60][pick(11, 10)];
                c.bus
                    .write32(THIS + NETFE_LAST_POLL, now.wrapping_sub(elapsed));
                // The buddy and lobby managers.
                c.bus.write32(GAME_GP - 0xc8, COUNT_LOBBY);
                fill_object(c, COUNT_BUDDY_A, 0x100, seed);
                fill_object(c, COUNT_BUDDY_B, 0x100, seed + 1);
                let begin = [0x1000u32, 0x8000_1000, 0xffff_fff0][pick(73, 3)];
                let span = [0u32, 4, 0x40, 0xffff_fffc, 0xffff_ffc0, 2][pick(43, 6)];
                for buddy in [COUNT_BUDDY_A, COUNT_BUDDY_B] {
                    c.bus.write32(buddy + BUDDY_CHALLENGES_BEGIN, begin);
                    c.bus
                        .write32(buddy + BUDDY_CHALLENGES_END, begin.wrapping_add(span));
                }
                let buddy_gp = GAME_GP + 0x238;
                c.bus
                    .write32(buddy_gp, if pick(7, 2) == 0 { 0 } else { COUNT_BUDDY_A });
                let manager = |bit: usize| if bit == 0 { 0 } else { COUNT_BUDDY_B };
                effect(c, BUDDY_MAN_CREATE, 0, buddy_gp, manager(pick(13, 2)));
                effect(c, BUDDY_MAN_CREATE, 1, buddy_gp, manager(pick(47, 2)));
                let connected = [0u64, 1, 0x1_0000_0000];
                answer(c, BUDDY_MAN_IS_CONNECTED, 0, connected[pick(17, 3)]);
                answer(c, BUDDY_MAN_IS_CONNECTED, 1, connected[pick(53, 3)]);
                if pick(19, 5) == 0 {
                    effect(c, BUDDY_MAN_IS_CONNECTED, 0, buddy_gp, 0);
                }
                if pick(59, 5) == 0 {
                    effect(c, BUDDY_MAN_IS_CONNECTED, 1, buddy_gp, 0);
                }
                for (nth, divisor) in [(0, 23), (1, 61)] {
                    match pick(divisor, 3) {
                        1 => effect(c, BUDDY_MAN_RECONNECT, nth, buddy_gp, COUNT_BUDDY_A),
                        2 => effect(c, BUDDY_MAN_RECONNECT, nth, buddy_gp, 0),
                        _ => {}
                    }
                }
                if pick(79, 4) == 0 {
                    effect(c, LOBBY_MAN_DISCONNECT, 0, buddy_gp, COUNT_BUDDY_A);
                }
                let counts = [
                    0u64,
                    1,
                    7,
                    0xffff_ffff_ffff_fffd,
                    0x1_0000_0000,
                    0xffff_ffff_8000_0000,
                    0x1_0000_0001,
                ];
                answer(c, BUDDY_MAN_UNREAD_COUNT, 0, counts[pick(31, 7)]);
                let stamps = [0u32, 0x777, 0x8000_0001];
                c.bus
                    .write32(THIS + NETFE_MESSAGE_STAMP, stamps[pick(37, 3)]);
                c.bus
                    .write32(THIS + NETFE_CHALLENGE_STAMP, stamps[pick(41, 3)]);
                // The count text object and its virtual methods (visible, dirty, style).
                fill_object(c, COUNT_TEXT, 0x100, seed);
                c.bus.write32(COUNT_TEXT + 8, COUNT_VT);
                if pick(71, 3) == 0 {
                    c.bus.write32(COUNT_TEXT + 0xac, 0);
                    c.bus.write32(COUNT_TEXT + 0xb4, 0);
                }
                vslot(
                    c,
                    COUNT_VT,
                    UI_SLOT_SET_VISIBLE,
                    [0, 0x10, -8][pick(67, 3)],
                    2,
                    0x03,
                );
                vslot(c, COUNT_VT, 0x28, 0, 3, 0x03);
                vslot(c, COUNT_VT, 0xc0, 0, 4, 0x03);
                let found = if pick(83, 5) == 0 {
                    0
                } else {
                    u64::from(COUNT_TEXT)
                };
                answer(c, UI_SCREEN_FIND_OBJECT, 0, found);
                c.g[A0][0] = wide(seed, THIS);
                unwind_some(c, seed, 12);
            },
            count_map,
            &[],
        );
    }

    // ShowWaitPlayerPopup: the popup answer (fixture popup, second popup), the fixed field stores
    // in their order, the hashed text id stored, ShowPopup (masked to a0, a1) with this and the
    // popup. The three calls can unwind.
    #[test]
    fn net_fe_state_show_wait_player_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001ab108__generated,
            net_fe_state_show_wait_player_popup_a,
            96,
            &|c, seed| {
                machine(c, seed, 0x001a_b108);
                scene(c, seed);
                read_mask(c, NET_FE_STATE_SHOW_POPUP, 0x03);
                c.g[A0][0] = wide(seed, THIS);
                c.g[A1][0] = wide(seed + 1, 0x0123_0001);
                answer(
                    c,
                    NET_FE_STATE_GET_POPUP,
                    0,
                    [u64::from(POPUP), u64::from(POPUP2), wide(seed, POPUP)]
                        [(seed / 3 % 3) as usize],
                );
                unwind_some(c, seed, 3);
            },
        );
    }

    result_pair!(
        old_ctor_2,
        new_ctor_2,
        ssx3_ee::s04::f_001de7b0__generated,
        net_fe_state_ctor_2_a
    );

    // ctor_2: the base constructor is called with `this` and two zeros (the incoming a1/a2 are
    // garbage and must not be forwarded); the stores; the allocation lands outside the object, on
    // the queue word itself, or on its neighbour (the typed side re-reads the queue word like the
    // old body); any of the three calls unwinds; `this` is returned whole.
    #[test]
    fn net_fe_state_ctor_2_boundary() {
        fakes::boundary(old_ctor_2, new_ctor_2, 30, &|c, seed| {
            machine(c, seed, 0x001d_e7b0);
            fill_object(c, THIS, 0x700, seed);
            c.g[A0][0] = wide(seed, THIS);
            c.g[A1][0] = wide(seed + 1, 0x00c0_0001);
            c.g[A2][0] = wide(seed + 2, 0x00c0_0002);
            let node = [THIS + 0x1000, THIS + NETFE_QUEUE, THIS + 0x6c8][seed as usize % 3];
            answer(c, EA_MEM_ALLOC_NAMED, 0, u64::from(node));
            unwind_some(c, seed, 3);
        });
    }
}

#[cfg(test)]
mod t3 {
    use super::harness::*;
    use super::*;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, RA};

    // Boundary tests of NetFEState_ShowNetErrorPopup (0x1a9cc0). The old body is the generated twin;
    // every callee is a gated fake (harness), the "lock" lookup is a synthetic virtual slot and the
    // "down" code runs the real string library (see `real_strings!`).

    use crate::difftest::GAME_GP;

    const ENTRY: u32 = 0x001a_9cc0;
    const THIS: u32 = FIXTURE;
    const POPUP: u32 = FIXTURE + 0x800;
    const OUT: u32 = FIXTURE + 0xa00;
    const MESSAGE: u32 = FIXTURE + 0xa40;
    const OWNER: u32 = FIXTURE + 0xa80;
    const BUDDY: u32 = FIXTURE + 0xb00;
    const BUDDY_B: u32 = FIXTURE + 0xb40;
    const LOBBY: u32 = FIXTURE + 0xb80;
    const COMM: u32 = FIXTURE + 0xbc0;
    const APP: u32 = FIXTURE + 0xc00;
    const LOCK_OBJECT: u32 = FIXTURE + 0xc40;
    const LOCK_TABLE: u32 = FIXTURE + 0xc80;
    const LOCK_TABLE_B: u32 = FIXTURE + 0xd00;
    const FIRST: u32 = FIXTURE + 0xd80;
    const SECOND: u32 = FIXTURE + 0xdc0;
    const OLD_BUFFER: u32 = FIXTURE + 0xe00;
    const OLD_BUFFER_B: u32 = FIXTURE + 0xe40;
    const NEW_BUFFER: u32 = FIXTURE + 0xe80;
    const TEXT_A: u32 = FIXTURE + 0x1000;

    fn gp_word(offset: i32) -> u32 {
        GAME_GP.wrapping_add(offset as u32)
    }

    fn pattern(c: &mut Cpu, at: u32, words: u32, salt: u32) {
        for index in 0..words {
            c.bus
                .write32(at + 4 * index, salt ^ (index * 0x0101_0101) ^ 0x5a5a_0000);
        }
    }

    fn bytes(c: &mut Cpu, at: u32, text: &[u8]) {
        for (index, &byte) in text.iter().enumerate() {
            c.bus.write8(at + index as u32, byte);
        }
        c.bus.write8(at + text.len() as u32, 0u8);
    }

    /// The common fixture: the net state, a popup the getter answers (whole register), the message
    /// with its code and two strings, the singletons the session code reads, wide arguments.
    fn fixture(c: &mut Cpu, seed: u32, code: u32) {
        machine(c, seed, ENTRY);
        pattern(c, THIS, 0x1c0, 0x1000_0000);
        pattern(c, POPUP, 0x80, 0x2000_0000);
        pattern(c, MESSAGE, 0x10, 0x3000_0000);
        pattern(c, BUDDY, 0x10, 0x4000_0000);
        c.bus.write32(THIS + ERR_NETFE_TEXT_BUFFER, 0);
        c.bus.write32(OUT, 0xdead_beef);
        c.bus.write32(MESSAGE + ERR_DATA_CODE, code);
        c.bus.write32(MESSAGE + ERR_DATA_SECOND, SECOND);
        c.bus.write32(MESSAGE + ERR_DATA_FIRST, FIRST);
        c.bus.write32(gp_word(ERR_BUDDY_MAN_GP), BUDDY);
        c.bus.write32(gp_word(ERR_LOBBY_MAN_GP), LOBBY);
        c.bus.write32(gp_word(ERR_COMM_SYSTEM_GP), COMM);
        c.bus.write32(gp_word(ERR_APP_GP), APP);
        bytes(c, FIRST, b"first");
        bytes(c, SECOND, b"second");
        answer(c, NET_FE_STATE_GET_POPUP, 0, wide(seed, POPUP));
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = wide(seed + 1, OUT);
        c.g[A2][0] = wide(seed + 2, OWNER);
        c.g[A3][0] = wide(seed + 1, MESSAGE);
    }

    /// The "lock" fixture: the app's text object with a synthetic lookup slot (`delta` and fake 0, or
    /// fake 1 behind a table the title hash switches to), lengths for the three length calls, the
    /// old/new buffer, and the effects the variant bits ask for.
    fn lock_fixture(c: &mut Cpu, seed: u32, variant: u32) {
        fixture(c, seed, ERR_CODE_LOCK);
        c.bus.write32(APP + ERR_APP_TEXT, LOCK_OBJECT);
        c.bus.write32(LOCK_OBJECT + ERR_TEXT_VTABLE, LOCK_TABLE);
        let delta: i16 = [0, 8, -8, 0x20][(variant % 4) as usize];
        let lookup = vslot(c, LOCK_TABLE, ERR_TEXT_LOOKUP, delta, 0, 0x03);
        let lookup_b = vslot(c, LOCK_TABLE_B, ERR_TEXT_LOOKUP, 0, 1, 0x03);
        answer(c, lookup, 0, wide(seed + 2, 0x0080_5000));
        answer(c, lookup_b, 0, wide(seed + 1, 0x0080_6000));
        let lengths: [[u64; 3]; 4] = [
            [0, 0, 0],
            [5, 7, 9],
            [0xffff_fff9, 3, 1],
            [0x1_0000_0003, 0x1234_0002, 0xffff_ffff_0000_0001],
        ];
        let [first, second, third] = lengths[(variant / 4 % 4) as usize];
        answer(c, U_STR_LEN, 0, first);
        answer(c, STRLEN, 0, second);
        answer(c, STRLEN, 1, third);
        let old_buffer = if variant / 16 % 2 == 1 { OLD_BUFFER } else { 0 };
        c.bus.write32(THIS + ERR_NETFE_TEXT_BUFFER, old_buffer);
        answer(c, OPERATOR_NEW_NAMED, 0, wide(seed, NEW_BUFFER));
        read_mask(c, U_STR_SPRINTF_ASCII_FMT_2, 0x1f);
        if variant / 32 % 2 == 1 {
            // the second length call leaves a buffer behind: it is freed although there was none
            effect(c, STRLEN, 1, THIS + ERR_NETFE_TEXT_BUFFER, OLD_BUFFER_B);
        }
        if variant / 64 % 2 == 1 {
            // the formatter changes the buffer word the popup text is read from afterwards
            effect(
                c,
                U_STR_SPRINTF_ASCII_FMT_2,
                0,
                THIS + ERR_NETFE_TEXT_BUFFER,
                0x1234_5678,
            );
        }
        if variant / 128 % 2 == 1 {
            // after the lock title hash the slot changes: the delta was read before, the function after
            effect(c, STR_HASH, 1, LOCK_TABLE + ERR_TEXT_LOOKUP, 0x10);
            effect(c, STR_HASH, 1, LOCK_TABLE + ERR_TEXT_LOOKUP + 4, lookup_b);
        }
    }

    /// Where this module's "run the real string library" switch lives (outside the words the
    /// harness clears, in the fixture area).
    const REAL_GATE: u32 = FIXTURE + 0x2f00;

    /// The string library and allocator entries the "down" code reaches, run for real (their
    /// ports, so that a replay runs them too) while [`REAL_GATE`] holds the magic (the gated
    /// fakes answer without touching the string).
    macro_rules! real_strings {
        ($($name:ident $shard:ident $slot:ident $generated:ident $target:literal;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(REAL_GATE) == MAGIC {
                        run_port(c, $target)
                    } else {
                        fakes::fall_back(c, fakes::prev_cell($name), ssx3_ee::$shard::$generated)
                    }
                }
            )*
            fn arm_real_strings() {
                $(fakes::hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    fakes::prev_cell($name),
                );)*
            }
        };
    }

    real_strings! {
        real_new s10 OVERRIDE_00317E30 f_00317e30__generated 0x0031_7e30;
        real_free s10 OVERRIDE_00317E98 f_00317e98__generated 0x0031_7e98;
        real_ctor_copy s10 OVERRIDE_00317FE8 f_00317fe8__generated 0x0031_7fe8;
        real_dtor s10 OVERRIDE_00318260 f_00318260__generated 0x0031_8260;
        real_find_char s10 OVERRIDE_00318C18 f_00318c18__generated 0x0031_8c18;
        real_set_at s10 OVERRIDE_00318E68 f_00318e68__generated 0x0031_8e68;
    }

    /// A `cBXString` buffer with its header (`rc` count, length, capacity) in front of `text`.
    fn bx_text(c: &mut Cpu, at: u32, text: &[u8], rc: u32) {
        c.bus.write32(at - 0xc, rc);
        c.bus.write32(at - 8, text.len() as u32);
        c.bus.write32(at - 4, text.len() as u32);
        bytes(c, at, text);
    }

    /// The old body's string calls (copy constructor, destructor, find, set, and what they call
    /// inside: buffer allocation, release, copy-before-write, `strchr`) are the typed side's
    /// owned-text cores: neither set is compared. The allocation, `memcpy` and free calls both
    /// sides make stay in the log.
    fn download_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            C_BX_STRING_CTOR_COPY
            | C_BX_STRING_DTOR
            | C_BX_STRING_FIND_CHAR
            | C_BX_STRING_SET_AT
            | 0x0031_8040
            | 0x0031_80b8
            | 0x0031_8120
            | 0x0041_6404 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, record),
        }
    }

    /// The "down" fixture: the message's string is a real `cBXString` buffer (count 1) chosen by
    /// `sequence`: no newline, one, a double one, several in a row, one at either end; the string
    /// library and allocator run for real on both sides.
    fn download_fixture(c: &mut Cpu, seed: u32, sequence: u32) {
        fixture(c, seed, ERR_CODE_DOWNLOAD);
        arm_real_strings();
        let (a0, a1, a2, a3, ra, sp, pc) = (
            c.g[A0][0],
            c.g[A1][0],
            c.g[A2][0],
            c.g[A3][0],
            c.g[RA][0],
            c.g[ssx3_ee_rt::cpu::reg::SP][0],
            c.pc,
        );
        fakes::test_allocator(c);
        c.g[A0][0] = a0;
        c.g[A1][0] = a1;
        c.g[A2][0] = a2;
        c.g[A3][0] = a3;
        c.g[RA][0] = ra;
        c.g[ssx3_ee_rt::cpu::reg::SP][0] = sp;
        c.pc = pc;
        c.bus.write32(REAL_GATE, MAGIC);
        let text: &[u8] = match sequence {
            0 => b"no newline here",
            1 => b"ab\ncd",
            2 => b"ab\n\ncd",
            3 => b"\n\n\nx\nyz\n\n",
            4 => b"\nstart",
            5 => b"end\n",
            _ => b"a\nb\n\nc\nd",
        };
        bx_text(c, TEXT_A, text, 1);
        c.bus.write32(MESSAGE + ERR_DATA_SECOND, TEXT_A);
    }

    /// Set up the session clean-up fixture: buddy manager state and callee answers.
    fn session_fixture(c: &mut Cpu, zero_buddy: bool, connected: u64, after_connected_zero: bool) {
        if zero_buddy {
            c.bus.write32(gp_word(ERR_BUDDY_MAN_GP), 0);
        }
        answer(c, BUDDY_MAN_IS_CONNECTED, 0, connected);
        if after_connected_zero {
            effect(c, BUDDY_MAN_IS_CONNECTED, 0, gp_word(ERR_BUDDY_MAN_GP), 0);
        }
    }

    // Every plain code (81) and "maut": the title, the options text, the body text id and (for
    // "maut") the replaced result; with and without a callee unwinding at its first four calls.
    // Not reached here: the special codes (see the other tests).
    #[test]
    fn net_fe_state_show_net_error_popup_codes_boundary() {
        let total = ERR_TEXTS.len() as u32 + 1;
        fakes::boundary(
            ssx3_ee::s03::f_001a9cc0__generated,
            net_fe_state_show_net_error_popup_a,
            total * 2,
            &|c, seed| {
                let index = (seed % total) as usize;
                let code = if index < ERR_TEXTS.len() {
                    ERR_TEXTS[index].0
                } else {
                    ERR_CODE_MAUT
                };
                fixture(c, seed, code);
                if seed / total == 1 {
                    c.bus.write32(UNWIND_AT, seed % 6);
                }
            },
        );
    }

    // Store order and late reads: the popup handed out through an output word that aliases the code
    // word (an unknown code then), the popup's own option word, its result word; and a callee that
    // changes the code between the getter and the switch ("auth" to "cdev"). Initial codes: a plain
    // one, "dnsf", an unknown one.
    #[test]
    fn net_fe_state_show_net_error_popup_aliasing_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9cc0__generated,
            net_fe_state_show_net_error_popup_a,
            24,
            &|c, seed| {
                let code = [0x6175_7468, ERR_CODE_DNSF, 0x7a7a_7a7a][(seed / 4 % 3) as usize];
                fixture(c, seed, code);
                match seed % 4 {
                    0 => c.g[A1][0] = wide(seed, MESSAGE + ERR_DATA_CODE),
                    1 => c.g[A1][0] = wide(seed, POPUP + ERR_POPUP_CFG),
                    2 => c.g[A1][0] = wide(seed, POPUP + ERR_POPUP_RESULT),
                    _ => effect(
                        c,
                        C_FE_POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
                        0,
                        MESSAGE + ERR_DATA_CODE,
                        ERR_CODE_CDEV,
                    ),
                }
            },
        );
    }

    // The reconnecting codes ("dnsf", two unknown codes) and "cdev" with the session clean-up in all
    // its branches: buddy manager missing or present, not connected / connected (also a value whose
    // upper word alone is set), the manager vanishing after the connected check, a reconnect that
    // leaves it missing, present or replaced, a create that makes it appear.
    #[test]
    fn net_fe_state_show_net_error_popup_session_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9cc0__generated,
            net_fe_state_show_net_error_popup_a,
            288,
            &|c, seed| {
                let code = [ERR_CODE_DNSF, 0x1234_5678, ERR_CODE_CDEV, 0][(seed % 4) as usize];
                fixture(c, seed, code);
                let connected = [0u64, 1, 1 << 32][(seed / 8 % 3) as usize];
                session_fixture(c, seed / 4 % 2 == 1, connected, seed / 24 % 2 == 1);
                match seed / 48 % 3 {
                    1 => effect(c, BUDDY_MAN_RECONNECT, 0, gp_word(ERR_BUDDY_MAN_GP), 0),
                    2 => effect(
                        c,
                        BUDDY_MAN_RECONNECT,
                        0,
                        gp_word(ERR_BUDDY_MAN_GP),
                        BUDDY_B,
                    ),
                    _ => {}
                }
                if seed / 144 % 2 == 1 {
                    effect(c, BUDDY_MAN_CREATE, 0, gp_word(ERR_BUDDY_MAN_GP), BUDDY);
                }
            },
        );
    }

    // The "lock" message in all its variants: the lookup slot's delta (zero, positive, negative,
    // larger), the three lengths (zero, small, a sum that wraps, wide answers), an old buffer that is
    // freed or absent, a length call that leaves a buffer behind, a formatter that changes the
    // buffer word, and a title hash that changes the slot (function read after, delta before).
    #[test]
    fn net_fe_state_show_net_error_popup_lock_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9cc0__generated,
            net_fe_state_show_net_error_popup_a,
            256,
            &|c, seed| lock_fixture(c, seed, seed),
        );
    }

    // The "down" message with the string library and allocator running for real on both sides:
    // no newline, a single one, a double one, several in a row, one at the start and at the end;
    // the owned text (share, detach before the first write, release) against the string calls.
    // Not reached: a source with a negative count (the shared empty string: `AssignCStr` on a
    // lent cell) and a rewritten text pointer between searches (only a synthetic fake did that).
    #[test]
    fn net_fe_state_show_net_error_popup_download_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a9cc0__generated,
            net_fe_state_show_net_error_popup_a,
            28,
            &|c, seed| download_fixture(c, seed, seed % 7),
            download_map,
            &[],
        );
    }

    // The "down" message with a callee unwinding at each of the first four gated calls.
    #[test]
    fn net_fe_state_show_net_error_popup_download_unwind_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a9cc0__generated,
            net_fe_state_show_net_error_popup_a,
            28,
            &|c, seed| {
                download_fixture(c, seed, 1 + seed % 3);
                c.bus.write32(UNWIND_AT, seed / 3 % 4);
            },
            download_map,
            &[],
        );
    }

    // A callee unwinding at every call index of three paths: "dnsf" with the full clean-up (missing
    // buddy manager, not connected, still missing after the reconnect), "cdev" with a connected
    // manager, "lock" with an old buffer to free ("down" has its own unwind test).
    #[test]
    fn net_fe_state_show_net_error_popup_unwind_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a9cc0__generated,
            net_fe_state_show_net_error_popup_a,
            48,
            &|c, seed| {
                match seed / 16 {
                    0 => {
                        fixture(c, seed, ERR_CODE_DNSF);
                        session_fixture(c, true, 0, false);
                    }
                    1 => {
                        fixture(c, seed, ERR_CODE_CDEV);
                        session_fixture(c, false, 1, false);
                    }
                    _ => lock_fixture(c, seed, 16),
                }
                c.bus.write32(UNWIND_AT, seed % 16);
            },
        );
    }
}

#[cfg(test)]
mod t4 {
    use super::harness::*;
    use super::*;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    // Part 4: popups and buddy actions of NetFEState.
    //
    // Fixture layout (all inside `FIXTURE..`): the net state `THIS` (0x700 bytes), the popup the net
    // state currently shows (`POPUP`) and the one a constructor/`GetPopup` hands back (`NEW_POPUP`), the
    // UI screen -> owner -> holder chain the push goes through, the keyboard popup, the lobby, the
    // buddy manager, the application object with its string table and a synthetic vtable for it.

    const THIS: u32 = FIXTURE;
    const POPUP: u32 = FIXTURE + 0x800;
    const SCREEN: u32 = FIXTURE + 0xa00;
    const OWNER: u32 = FIXTURE + 0xb00;
    const HOLDER: u32 = FIXTURE + 0xc00;
    const NEW_POPUP: u32 = FIXTURE + 0xd00;
    const POPUP2: u32 = FIXTURE + 0xf00;
    const KEYBOARD: u32 = FIXTURE + 0x1000;
    const KEYBOARD2: u32 = FIXTURE + 0x1600;
    const LOBBY: u32 = FIXTURE + 0x1c00;
    const BUDDY: u32 = FIXTURE + 0x1d00;
    const APP: u32 = FIXTURE + 0x1e00;
    const STRINGS: u32 = FIXTURE + 0x1f00;
    const STRING_VTABLE: u32 = FIXTURE + 0x2000;
    const OTHER_VTABLE: u32 = FIXTURE + 0x2100;
    const ALLOCATION: u32 = FIXTURE + 0x2200;

    /// The lobby peer-name temporary: the old body runs the register-level `cBXString`
    /// constructor (0x3182d8) and destructor (0x318260) on a private stack string; the typed body
    /// holds the text as an owned value, so its allocation/`strlen`/`memcpy`/free calls (the
    /// `ssx3_game_bx` cores, covered by their own boundary tests) take the place of the two calls.
    /// Neither set is compared; the typed side gets a `strlen` of 5 and a buffer in the fixture.
    fn peer_name_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            C_BX_STRING_CTOR_CSTR | C_BX_STRING_DTOR => fakes::Map::Drop(0),
            0x0041_6810 => fakes::Map::Drop(5),
            0x0031_7e30 => fakes::Map::Drop(u64::from(ALLOCATION + 0x100)),
            0x0041_605c | 0x0031_7e98 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, record),
        }
    }

    /// The buffer `peer_name_map` hands the typed side's owned text (header words and text): the
    /// old body's dropped constructor never writes it.
    fn peer_name_buffer() -> std::ops::Range<u32> {
        ALLOCATION + 0x100..ALLOCATION + 0x140
    }

    /// The calls [`peer_name_map`] drops stay out of the fakes' bookkeeping.
    fn uncount_peer_name(c: &mut Cpu) {
        uncount(
            c,
            &[
                C_BX_STRING_CTOR_CSTR,
                C_BX_STRING_DTOR,
                0x0041_6810,
                0x0031_7e30,
                0x0041_605c,
                0x0031_7e98,
            ],
        );
    }

    fn fill_words(c: &mut Cpu, address: u32, words: u32, tag: u32) {
        for index in 0..words {
            c.bus
                .write32(address + 4 * index, tag | ((index * 4) & 0xffff));
        }
    }

    /// The registers the callees of this part read, where the scanner's conservative answer would
    /// make the log depend on stale registers: `GetSession` callees take the manager (and the name),
    /// `ShowPopup(this, popup)`, the string temporaries `(string[, name or flags])`, the buddy action
    /// setup (`this, popup, name, extra, selection`: the old body reads `t0` only of `t0..t3`).
    fn masks(c: &mut Cpu) {
        read_mask(c, STR_HASH, 0x01);
        read_mask(c, NET_FE_STATE_GET_POPUP, 0x01);
        read_mask(c, NET_FE_STATE_SHOW_POPUP, 0x03);
        read_mask(c, BUDDY_MAN_CREATE, 0x00);
        read_mask(c, BUDDY_MAN_IS_CONNECTED, 0x01);
        read_mask(c, BUDDY_MAN_RECONNECT, 0x01);
        read_mask(c, LOBBY_MAN_DISCONNECT, 0x01);
        read_mask(c, BUDDY_MAN_IS_SAME_PRODUCT, 0x03);
        read_mask(c, C_BX_STRING_CTOR_CSTR, 0x03);
        read_mask(c, C_BX_STRING_ASSIGN, 0x03);
        read_mask(c, C_BX_STRING_DTOR, 0x03);
        read_mask(c, NET_FE_STATE_SETUP_BUDDY_ACTION_POPUP, 0x1f);
    }

    /// A machine with the net state, popups, UI chain and singletons of the fixture; `a0 = this`.
    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        machine(c, seed, entry);
        masks(c);
        fill_words(c, THIS, 0x1c0, 0xa5a5_0000);
        fill_words(c, POPUP, 0x80, 0x5a5a_0000);
        fill_words(c, HOLDER, 0x40, 0x3c3c_0000);
        fill_words(c, NEW_POPUP, 0x80, 0xc3c3_0000);
        fill_words(c, KEYBOARD, 0x120, 0x6666_0000);
        fill_words(c, KEYBOARD2, 0x120, 0x7777_0000);
        fill_words(c, LOBBY, 0x60, 0x9999_0000);
        c.bus.write32(THIS + NETFE_ENGINE, 0x00e0_0010 + seed);
        c.bus.write32(THIS + NETFE_SCREEN, SCREEN);
        c.bus.write32(SCREEN + 0xd0, OWNER);
        c.bus.write32(OWNER + 0x10, HOLDER);
        c.bus.write32(THIS + NETFE_KEYBOARD, KEYBOARD);
        c.bus.write32(THIS + NETFE_POPUP, POPUP);
        let buddy_word = global(c, BUDDY_GP);
        c.bus.write32(buddy_word, BUDDY);
        let lobby_word = global(c, LOBBY_GP);
        c.bus.write32(lobby_word, LOBBY);
        let app_word = global(c, APP_GP);
        c.bus.write32(app_word, APP);
        c.g[A0][0] = wide(seed, THIS);
    }

    /// The inlined session accessor's branches, from the low four bits of `seed`: the manager word
    /// is zero (the manager is created) or set; the manager is connected or not (reconnect); creating
    /// or reconnecting makes the manager appear; the lobby disconnect makes it appear.
    fn session_case(c: &mut Cpu, seed: u32) {
        let manager = global(c, BUDDY_GP);
        if seed & 1 == 0 {
            c.bus.write32(manager, 0);
        }
        answer(
            c,
            BUDDY_MAN_IS_CONNECTED,
            u32::MAX,
            u64::from((seed >> 1) & 1),
        );
        if (seed >> 2) & 1 != 0 {
            effect(c, BUDDY_MAN_CREATE, u32::MAX, manager, BUDDY);
            effect(c, BUDDY_MAN_RECONNECT, u32::MAX, manager, BUDDY);
        }
        if (seed >> 3) & 1 != 0 {
            effect(c, LOBBY_MAN_DISCONNECT, u32::MAX, manager, BUDDY);
        }
    }

    /// A true answer of a callee: nonzero in different ways (low word, upper word only, all ones).
    fn truth(seed: u32, on: bool) -> u64 {
        if on {
            [1, 0x1_0000_0000, u64::MAX, 0x8000_0000][seed as usize % 4]
        } else {
            0
        }
    }

    // ---- error popups ----

    const CHALLENGE_ERRORS: [u32; 16] = [
        0xed,
        0xee,
        0xef,
        0xf0,
        0xf1,
        0xf2,
        0xf3,
        0xfa,
        0x10c,
        0x111,
        0x112,
        0x113,
        0x114,
        0xec,
        0,
        0xffff_ffff,
    ];
    const SESSION_ERRORS: [u32; 16] = [
        0xee,
        0xef,
        0xf1,
        0xf8,
        0xf9,
        0xfa,
        0x10c,
        0x112,
        0x113,
        0x114,
        0xed,
        0,
        0xffff_fff0,
        0xf0,
        0x111,
        0xfb,
    ];

    fn error_fixture(c: &mut Cpu, seed: u32, entry: u32, errors: &[u32; 16]) {
        base(c, seed, entry);
        let error = errors[seed as usize % 16];
        c.g[A1][0] = wide(seed / 16, error);
        answer(c, NET_FE_STATE_GET_POPUP, u32::MAX, wide(seed / 3, POPUP));
        unwind_some(c, seed, 5);
    }

    // Every code of the jump table that has a message (0xed, 0xee, 0xf0, 0xf1, 0xf2, 0x10c, 0x112,
    // 0x113), codes inside the table's range without one (0xef, 0xf3, 0xfa, 0x111), codes below and
    // above it (0xec, 0x114, 0, all ones), the code in a register with garbage upper bits, a wide
    // popup pointer, and an unwind at any of the five calls (80 seeds: 16 codes x 5 unwind cases).
    #[test]
    fn net_fe_state_show_challenge_error_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001ab178__generated,
            net_fe_state_show_challenge_error_popup_a,
            80,
            &|c, seed| error_fixture(c, seed, 0x001a_b178, &CHALLENGE_ERRORS),
        );
    }

    // The session-lost table: 0xee, 0xf8 (one text), 0xf1, 0xfa, 0x10c, 0x113 (another), 0x112; codes
    // in the range without a message (0xef, 0xf9, 0x111, 0xfb), outside it (0xed, 0x114, 0, 0xf0 is
    // inside but unmapped), garbage upper bits, wide popup pointer, unwind at any call.
    #[test]
    fn net_fe_state_show_session_lost_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001ab288__generated,
            net_fe_state_show_session_lost_popup_a,
            80,
            &|c, seed| error_fixture(c, seed, 0x001a_b288, &SESSION_ERRORS),
        );
    }

    // The buddy list full popup: straight line; wide popup pointer; unwind at each of the five calls.
    #[test]
    fn net_fe_state_show_max_buddies_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001abed8__generated,
            net_fe_state_show_max_buddies_popup_a,
            40,
            &|c, seed| {
                base(c, seed, 0x001a_bed8);
                answer(c, NET_FE_STATE_GET_POPUP, u32::MAX, wide(seed / 5, POPUP));
                unwind_some(c, seed, 5);
            },
        );
    }

    // ---- buddy action popup ----

    // `GetPopup`'s answer goes to the setup call whole, `name`/`extra` pass through whole, the flag
    // word is set after `GetPopup` and before the setup call, the selection is zero; unwind at both
    // calls.
    #[test]
    fn net_fe_state_show_buddy_action_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001ab370__generated,
            net_fe_state_show_buddy_action_popup_a,
            40,
            &|c, seed| {
                base(c, seed, 0x001a_b370);
                c.g[A1][0] = wide(seed + 1, 0x00ab_0001);
                c.g[A2][0] = wide(seed + 2, 0x00cd_0002);
                answer(c, NET_FE_STATE_GET_POPUP, u32::MAX, wide(seed / 3, POPUP));
                unwind_some(c, seed, 2);
            },
        );
    }

    // Twelve cases: no state bit set (0 and bit 0 only: no refresh), no popup, no action flag,
    // wrong id (0x80a, 0x80d, and 0x8000080b whose sign-extended word differs), 0x80b and 0x80c with the
    // option count at 0x3f, 6 (refused), 5, 0 with the high bits set (refreshed, the high bits are
    // not part of the count); the selection answer is wide; in odd groups the selection call
    // replaces the net state's popup pointer (it is read again afterwards); unwind at both calls.
    #[test]
    fn net_fe_state_refresh_buddy_action_popup_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001ab3d0__generated,
            net_fe_state_refresh_buddy_action_popup_a,
            120,
            &|c, seed| {
                base(c, seed, 0x001a_b3d0);
                let case = seed % 12;
                let (flags, popup, action, id, count) = match case {
                    0 => (0u32, POPUP, 1u32, 0x80bu32, 0u8),
                    1 => (0x8000_0001, POPUP, 1, 0x80b, 0),
                    2 => (2, 0, 1, 0x80b, 0),
                    3 => (4, POPUP, 0, 0x80b, 0),
                    4 => (6, POPUP, 1, 0x80a, 0),
                    5 => (6, POPUP, 1, 0x80d, 0),
                    6 => (2, POPUP, 1, 0x8000_080b, 0),
                    7 => (2, POPUP, 1, 0x80b, 0x3f),
                    8 => (2, POPUP, 1, 0x80c, 0x46),
                    9 => (0x8000_0004, POPUP, 1, 0x80b, 0x45),
                    10 => (4, POPUP, 1, 0x80c, 0xc0),
                    _ => (6, POPUP, 0xffff_ffff, 0x80b, 0x00),
                };
                c.bus.write32(THIS + NETFE_STATE_FLAGS, flags);
                c.bus.write32(THIS + NETFE_POPUP, popup);
                c.bus.write32(THIS + NETFE_BUDDY_ACTION, action);
                c.bus.write32(POPUP + POPUP_ID, id);
                c.bus.write8(POPUP + POPUP_FLAGS, count);
                c.g[A1][0] = wide(seed + 1, 0x00ab_0001);
                c.g[A2][0] = wide(seed + 2, 0x00cd_0002);
                answer(c, C_FE_POPUP_CONFIRM_GET_SELECTION, u32::MAX, wide(seed, 3));
                if (seed / 12) % 2 == 1 {
                    effect(
                        c,
                        C_FE_POPUP_CONFIRM_GET_SELECTION,
                        u32::MAX,
                        THIS + NETFE_POPUP,
                        POPUP2,
                    );
                }
                unwind_some(c, seed, 2);
            },
        );
    }

    // ---- roster actions ----

    fn roster_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
        session_case(c, seed);
        c.g[A1][0] = wide(seed + 1, 0x00ab_0001);
        c.g[A2][0] = wide(
            seed + 2,
            [0u32, 1, 0x7fff_ffff, 0xffff_ffff][seed as usize % 4],
        );
        unwind_some(c, seed, 4);
    }

    // Sixteen session accessor cases (manager missing/present, connected or not, creation and
    // reconnect making the manager appear or not, the lobby disconnect making it appear or not) times
    // the five unwind cases; the flag word of the net state is cleared before the first call; the name
    // and flag go to the roster call whole, with kind 1.
    #[test]
    fn net_fe_state_toggle_block_user_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001abc50__generated,
            net_fe_state_toggle_block_user_a,
            80,
            &|c, seed| roster_fixture(c, seed, 0x001a_bc50),
        );
    }

    // The same with kind 0.
    #[test]
    fn net_fe_state_toggle_messenger_buddy_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001abe58__generated,
            net_fe_state_toggle_messenger_buddy_a,
            80,
            &|c, seed| roster_fixture(c, seed, 0x001a_be58),
        );
    }

    // `seed % 16`: the session accessor cases; bit 4: a message is waiting (the message popup is built
    // and pushed through the UI chain; the engine word is read after the allocation, which in odd
    // groups changes it) or not (the keyboard opens with seven arguments, the keyboard popup is
    // configured; in odd groups the key call replaces the keyboard pointer; in groups 2 and 3 the
    // first store lands on the net state's own keyboard word, which is read again afterwards);
    // unwind at any call.
    #[test]
    fn net_fe_state_read_or_send_message_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001abb30__generated,
            net_fe_state_read_or_send_message_a,
            160,
            &|c, seed| {
                base(c, seed, 0x001a_bb30);
                session_case(c, seed);
                let message = (seed / 16) % 2 == 1;
                let group = seed / 32;
                c.g[A1][0] = wide(seed + 1, 0x00ab_0001);
                answer(
                    c,
                    BUDDY_MAN_HAS_MESSAGE_FROM,
                    u32::MAX,
                    truth(seed, message),
                );
                answer(c, EA_MEM_ALLOC_NAMED, u32::MAX, wide(seed, ALLOCATION));
                answer(
                    c,
                    C_FE_STATE_READ_MESSAGE_POPUP_CTOR,
                    u32::MAX,
                    wide(seed / 7, NEW_POPUP),
                );
                if message {
                    if group % 2 == 1 {
                        effect(
                            c,
                            EA_MEM_ALLOC_NAMED,
                            u32::MAX,
                            THIS + NETFE_ENGINE,
                            0x00e0_9999,
                        );
                    }
                } else {
                    if group % 2 == 1 {
                        effect(
                            c,
                            C_KEYBOARD_POPUP_SET_KEY_ENABLED,
                            u32::MAX,
                            THIS + NETFE_KEYBOARD,
                            KEYBOARD2,
                        );
                    }
                    if group >= 2 {
                        c.bus.write32(THIS + NETFE_KEYBOARD, THIS + 0x260);
                        effect(
                            c,
                            C_KEYBOARD_POPUP_SET_KEY_ENABLED,
                            u32::MAX,
                            THIS + NETFE_KEYBOARD,
                            KEYBOARD,
                        );
                    }
                }
                unwind_some(c, seed, 8);
            },
        );
    }

    // `seed % 16`: the session accessor cases; bit 4: a challenge from the buddy is pending (the
    // received-challenge popup) or not (the string temporary, the lobby peer name, the challenge
    // popup); `seed / 32` picks the repeat word (0, 1, upper bit only, all ones: whole-register
    // test); the engine word is read after the allocation, which changes it in odd thirds; the
    // event and extra words pass whole; unwind at any call.
    #[test]
    fn net_fe_state_open_challenge_popup_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001abcd0__generated,
            net_fe_state_open_challenge_popup_a,
            128,
            &|c, seed| {
                base(c, seed, 0x001a_bcd0);
                uncount_peer_name(c);
                session_case(c, seed);
                let challenger = (seed / 16) % 2 == 1;
                c.g[A1][0] = wide(seed + 1, 0x00ab_0001);
                c.g[A2][0] = wide(seed + 2, 0x00cd_0002);
                c.g[A3][0] = wide(seed + 3, 0x00ef_0003);
                c.g[T0][0] = [0, 1, 0x1_0000_0000, u64::MAX][(seed / 32) as usize % 4];
                answer(
                    c,
                    BUDDY_MAN_HAS_CHALLENGER,
                    u32::MAX,
                    truth(seed, challenger),
                );
                answer(c, EA_MEM_ALLOC_NAMED, u32::MAX, wide(seed, ALLOCATION));
                answer(
                    c,
                    C_FE_STATE_CHALLENGE_RECEIVED_POPUP_CTOR,
                    u32::MAX,
                    wide(seed / 7, NEW_POPUP),
                );
                answer(
                    c,
                    C_FE_STATE_CHALLENGE_POPUP_CTOR,
                    u32::MAX,
                    wide(seed / 5, NEW_POPUP),
                );
                if (seed / 3) % 2 == 1 {
                    effect(
                        c,
                        EA_MEM_ALLOC_NAMED,
                        u32::MAX,
                        THIS + NETFE_ENGINE,
                        0x00e0_9999,
                    );
                }
                unwind_some(c, seed, 10);
            },
            peer_name_map,
            &[peer_name_buffer()],
        );
    }

    // ---- the buddy action popup setup ----

    struct SetupCase {
        flag: bool,
        online: bool,
        same_product: bool,
        challenger: [bool; 2],
        message: bool,
        buddy: bool,
        blocked: bool,
        session: u32,
        reorder: bool,
    }

    fn setup_fixture(c: &mut Cpu, seed: u32, case: &SetupCase) {
        base(c, seed, 0x001a_b478);
        uncount_peer_name(c);
        session_case(c, case.session);
        c.g[A1][0] = wide(seed + 1, POPUP);
        let long = "x".repeat(96);
        let name = ["", "Z", "Mac Fraser", &long][seed as usize / 2 % 4];
        for (i, byte) in name.bytes().chain([0]).enumerate() {
            c.bus.write8(BUDDY_NAME + i as u32, byte);
        }
        c.g[A2][0] = wide(seed + 2, BUDDY_NAME);
        c.g[A3][0] = if case.flag {
            [1, 0x1_0000_0000, u64::MAX][seed as usize % 3]
        } else {
            0
        };
        c.g[T0][0] = wide(seed, 0x1234_5670 + seed);
        answer(
            c,
            BUDDY_MAN_IS_SAME_PRODUCT,
            u32::MAX,
            truth(seed, case.same_product),
        );
        answer(
            c,
            BUDDY_MAN_IS_ONLINE,
            u32::MAX,
            truth(seed + 1, case.online),
        );
        answer(
            c,
            BUDDY_MAN_HAS_CHALLENGER,
            0,
            truth(seed + 2, case.challenger[0]),
        );
        answer(
            c,
            BUDDY_MAN_HAS_CHALLENGER,
            1,
            truth(seed + 3, case.challenger[1]),
        );
        answer(
            c,
            BUDDY_MAN_HAS_MESSAGE_FROM,
            u32::MAX,
            truth(seed + 4, case.message),
        );
        answer(c, BUDDY_MAN_IS_BUDDY, u32::MAX, truth(seed + 5, case.buddy));
        answer(
            c,
            BUDDY_MAN_IS_BLOCKED,
            u32::MAX,
            truth(seed + 6, case.blocked),
        );
        // the string table of the application object: delta and method of the slot at +0x20
        let app_word = global(c, APP_GP);
        let app = c.bus.read32(app_word);
        c.bus.write32(app + APP_STRINGS, STRINGS);
        c.bus.write32(STRINGS + 4, STRING_VTABLE);
        let delta = [0i16, 8, -8, 0x7ff0, -0x100][seed as usize % 5];
        let method = vslot(c, STRING_VTABLE, 0x20, delta, 0, 0x03);
        let moved = vslot(c, OTHER_VTABLE, 0x20, 0x30, 1, 0x03);
        for (method, at, text) in [
            (method, BUDDY_TEXTS, "Remove %S?"),
            (moved, BUDDY_TEXTS + 0x40, "Add %S to it?"),
        ] {
            put_units(c, at, text);
            answer(c, method, u32::MAX, u64::from(at));
        }
        if case.reorder {
            // The hash call of the first formatted message replaces the slot: the delta is read before
            // that call, the method after it. Hashes before it: the option texts of the path.
            let challenge_actions =
                !case.flag && case.online && (case.same_product || case.challenger[0]);
            let before = if case.flag || challenge_actions { 2 } else { 1 };
            effect(c, STR_HASH, before, STRING_VTABLE + 0x20, 0x30);
            effect(c, STR_HASH, before, STRING_VTABLE + 0x24, moved);
        }
    }

    /// The buddy's name and the localised texts.
    const BUDDY_NAME: u32 = FIXTURE + 0x3000;
    const BUDDY_TEXTS: u32 = FIXTURE + 0x3600;

    fn put_units(c: &mut Cpu, at: u32, text: &str) {
        for (i, unit) in text.encode_utf16().chain([0]).enumerate() {
            c.bus.write16(at + 2 * i as u32, unit);
        }
    }

    /// A name longer than the net state's text buffer is cut to it.
    #[test]
    fn a_long_buddy_name_stays_in_the_text_buffer() {
        let mut c = crate::difftest::fresh();
        // No unwind in the fakes' own log.
        fakes::machine(&mut c, 0, 0, 0);
        setup_fixture(&mut c, 0, &setup_case_of(0));
        for i in 0..0xff {
            c.bus.write8(BUDDY_NAME + i, b'a');
        }
        c.bus.write8(BUDDY_NAME + 0xff, 0);
        let app = global(&mut c, APP_GP);
        let app = c.bus.read32(app);
        let buffer = THIS + NETFE_TEXT_BUFFER_BLOCK;
        let after = c.bus.read32(THIS + NETFE_KEYBOARD);
        p4_format_name(
            &mut c,
            app as u64,
            buffer as u64,
            0x0046_2a20,
            BUDDY_NAME as u64,
        )
        .unwrap();
        let units = [0, 7, 0x7e, 0x7f].map(|i| c.bus.read16(buffer + 2 * i));
        assert_eq!(units, [b'R', b'a', b'a', 0].map(u16::from));
        assert_eq!(c.bus.read32(THIS + NETFE_KEYBOARD), after);
    }

    fn setup_case_of(seed: u32) -> SetupCase {
        SetupCase {
            flag: seed & 1 != 0,
            online: (seed >> 1) & 1 != 0,
            same_product: (seed >> 2) & 1 != 0,
            challenger: [(seed >> 3) & 1 != 0, ((seed / 5) & 1) != 0],
            message: (seed >> 4) & 1 != 0,
            buddy: (seed >> 5) & 1 != 0,
            blocked: (seed >> 6) & 1 != 0,
            session: seed / 7,
            reorder: (seed / 3) % 2 == 1,
        }
    }

    // No popup: nothing happens (the whole register is tested, so a popup with only upper bits would
    // not return early; its low half would be written through, which this fixture avoids).
    #[test]
    fn net_fe_state_setup_buddy_action_popup_null_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001ab478__generated,
            net_fe_state_setup_buddy_action_popup_a,
            8,
            &|c, seed| {
                base(c, seed, 0x001a_b478);
                c.g[A1][0] = 0;
                c.g[A2][0] = wide(seed + 2, 0x00c0_ffe0);
                c.g[A3][0] = u64::from(seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Seven independent branches in the seed bits: the explicit-action flag (a3), the buddy online,
    // the same product, the first challenge answer, a waiting message, the buddy/block answers; the
    // second challenge answer from `seed / 5`; the session accessor cases from `seed / 7`; the answers
    // are nonzero in different ways (low word, upper word only, all ones, sign bit); the vtable slot
    // of the string table has several deltas, and in a third of the seeds the first formatted
    // message's hash call replaces the slot (delta read before the call, method after it); name,
    // popup, flag and value words are whole registers; unwinds in a fifth of the seeds.
    #[test]
    fn net_fe_state_setup_buddy_action_popup_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001ab478__generated,
            net_fe_state_setup_buddy_action_popup_a,
            128,
            &|c, seed| {
                let case = setup_case_of(seed);
                setup_fixture(c, seed, &case);
                unwind_some(c, seed, 40);
            },
            peer_name_map,
            &[
                peer_name_buffer(),
                // The journalled `t0..t3` words of calls whose callee mask reads them are the
                // old frame's stale registers (the typed bridge passes zeros): the calls
                // themselves stay compared through the log.
                JOURNAL..JOURNAL + 0x1000,
            ],
        );
    }

    // An unwind at every call index of the explicit-action path (accept/ignore challenge texts,
    // the cancel entry), with a manager that is created and reconnected before each use.
    #[test]
    fn net_fe_state_setup_buddy_action_popup_unwind_flag_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001ab478__generated,
            net_fe_state_setup_buddy_action_popup_a,
            60,
            &|c, seed| {
                let case = SetupCase {
                    flag: true,
                    online: true,
                    same_product: true,
                    challenger: [true, false],
                    message: true,
                    buddy: true,
                    blocked: false,
                    session: 4,
                    reorder: false,
                };
                setup_fixture(c, seed, &case);
                c.bus.write32(UNWIND_AT, seed);
            },
            peer_name_map,
            &[peer_name_buffer(), JOURNAL..JOURNAL + 0x1000],
        );
    }

    // An unwind at every call index of the challenge-action path of the plain list (online, not the
    // same product, a challenger: the decision call and the text call).
    #[test]
    fn net_fe_state_setup_buddy_action_popup_unwind_plain_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001ab478__generated,
            net_fe_state_setup_buddy_action_popup_a,
            60,
            &|c, seed| {
                let case = SetupCase {
                    flag: false,
                    online: true,
                    same_product: false,
                    challenger: [true, true],
                    message: false,
                    buddy: false,
                    blocked: true,
                    session: 12,
                    reorder: true,
                };
                setup_fixture(c, seed, &case);
                c.bus.write32(UNWIND_AT, seed);
            },
            peer_name_map,
            &[peer_name_buffer(), JOURNAL..JOURNAL + 0x1000],
        );
    }
}

#[cfg(test)]
mod t5 {
    use super::harness::*;
    use super::*;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};

    use std::sync::atomic::AtomicUsize;

    // Fixture layout (FIXTURE .. FIXTURE + 0xc000): the agreement state, its engine, widgets, the
    // UI objects the lookups answer, vtables and text tables.
    const OBJ: u32 = FIXTURE;
    const ENGINE: u32 = FIXTURE + 0x800;
    const WIDGET: u32 = FIXTURE + 0x900;
    const POPUP: u32 = FIXTURE + 0xa00;
    const TEXT: u32 = FIXTURE + 0xb00;
    const SLIDER: u32 = FIXTURE + 0xc00;
    const OTHER: u32 = FIXTURE + 0xd00;
    const SCROLL: u32 = FIXTURE + 0xe00;
    const SCREEN_A: u32 = FIXTURE + 0xf00;
    const SCREEN_B: u32 = FIXTURE + 0xf80;
    const SCREEN_C: u32 = FIXTURE + 0xfc0;
    const VT_THIS: u32 = FIXTURE + 0x1000;
    const VT_SCROLL: u32 = FIXTURE + 0x1200;
    const VT_SLIDER: u32 = FIXTURE + 0x1400;
    const LIST_OLD: u32 = FIXTURE + 0x2000;
    const LIST_NEW: u32 = FIXTURE + 0x2400;
    const LIST_IDS: u32 = FIXTURE + 0x2800;
    const LIST_IDS_2: u32 = FIXTURE + 0x2c00;

    /// Fill `words` words at `address` with recognisable filler.
    fn object(c: &mut Cpu, address: u32, words: u32) {
        for index in 0..words {
            c.bus
                .write32(address + 4 * index, 0x5a5a_0000 | ((index * 4) & 0xffff));
        }
    }

    result_pair!(
        old_ctor_2,
        new_ctor_2,
        ssx3_ee::s03::f_001c03d0__generated,
        cfe_state_online_agreement_ctor_2_a
    );

    // `this`, the engine and the parent travel whole (wide upper words) to the base constructor,
    // which is the only call; the fields it leaves are overwritten and the call can unwind.
    #[test]
    fn cfe_state_online_agreement_ctor_2_boundary() {
        fakes::boundary(old_ctor_2, new_ctor_2, 24, &|c, seed| {
            machine(c, seed, 0x001c_03d0);
            object(c, OBJ, 0x1c0);
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, ENGINE);
            c.g[A2][0] = wide(seed + 2, 0x00c0_0002);
            unwind_some(c, seed, 1);
        });
    }

    result_pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s03::f_001c0418__generated,
        c_fe_state_online_agreement_ctor_a
    );

    // As the first constructor, the parent is a zero argument.
    #[test]
    fn c_fe_state_online_agreement_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 24, &|c, seed| {
            machine(c, seed, 0x001c_0418);
            object(c, OBJ, 0x1c0);
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, ENGINE);
            c.g[A2][0] = wide(seed + 2, 0x00c0_0002);
            unwind_some(c, seed, 1);
        });
    }

    result_pair!(
        old_ctor_3,
        new_ctor_3,
        ssx3_ee::s03::f_001c0460__generated,
        cfe_online_agreement_ctor_3_a
    );

    // No engine and no parent; the kind word stays what the filler left (it is not written).
    #[test]
    fn cfe_online_agreement_ctor_3_boundary() {
        fakes::boundary(old_ctor_3, new_ctor_3, 24, &|c, seed| {
            machine(c, seed, 0x001c_0460);
            object(c, OBJ, 0x1c0);
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, ENGINE);
            c.g[A2][0] = wide(seed + 2, 0x00c0_0002);
            unwind_some(c, seed, 1);
        });
    }

    // The screen is null, a pointer, nonzero only in its upper word (the old body compares the whole
    // register), or wide; the menu object is null, a pointer or wide, its flag word with and without
    // the bit. The engine is read before the first hash (a hash side effect changes it), the screen
    // again after the second hash and after the text load (effects change it), the load callee
    // reads only `this` (mask override), and every call unwinds in turn.
    #[test]
    fn fe_state_online_agreement_init_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001c04a8__generated,
            fe_state_online_agreement_init_a,
            48,
            &|c, seed| {
                machine(c, seed, 0x001c_04a8);
                object(c, OBJ, 0x1c0);
                object(c, TEXT, 0x60);
                c.bus.write32(
                    OBJ + AGREEMENT_ENGINE,
                    [ENGINE, 0x8040_1230, 0, ENGINE + 4][seed as usize % 4],
                );
                c.g[A0][0] = wide(seed, OBJ);
                let screen =
                    [0, u64::from(SCREEN_A), 1u64 << 32, wide(1, SCREEN_A)][seed as usize % 4];
                answer(c, UI_ENGINE_CREATE_SCREEN, 0, screen);
                let menu = [0, u64::from(TEXT), wide(2, TEXT)][(seed / 4) as usize % 3];
                answer(c, UI_SCREEN_FIND_OBJECT, 0, menu);
                c.bus.write32(
                    TEXT + AGREEMENT_TEXT_FLAGS,
                    [0, 8, 0x8000_0001, 0x1234_5670][(seed / 12) as usize % 4],
                );
                effect(c, STR_HASH, 0, OBJ + AGREEMENT_ENGINE, 0x00c0_ffee);
                effect(
                    c,
                    C_FE_STATE_ONLINE_AGREEMENT_LOAD_TERMS_TEXT,
                    0,
                    OBJ + AGREEMENT_SCREEN,
                    SCREEN_B,
                );
                if seed / 2 % 2 == 0 {
                    effect(c, STR_HASH, 1, OBJ + AGREEMENT_SCREEN, SCREEN_C);
                }
                read_mask(c, C_FE_STATE_ONLINE_AGREEMENT_LOAD_TERMS_TEXT, 0x01);
                unwind_some(c, seed, 6);
            },
        );
    }

    // The two private strings the old body formats and hashes natively now: the old side runs the
    // real `sprintf` (0x417828) and `StrHash` (0x317670) generated bodies on its stack buffer, so the
    // test proves `ui_boundaries::str_hash(_bytes)` equals the guest hash for every name; their
    // records (and the inner chain's) are not compared (the typed side no longer calls them), their
    // RAM effect stays in the whole-RAM diff outside the stack window. `EA_MemFree` and
    // `operator new` are the calls left.
    const TERMS_GATE: u32 = BASE + 0xe000;
    const TERMS_MAGIC: u32 = 0x4e31_3552;
    /// `sprintf`, only the old body calls it (the typed side formats natively).
    const TERMS_SPRINTF: u32 = 0x0041_7828;
    /// The inner chain of `sprintf` and `StrHash`.
    const TERMS_INNER: [u32; 5] = [
        0x0041_b658,
        0x0041_b728,
        0x0041_ca70,
        0x0041_8958,
        0x0031_7618,
    ];
    static PREV_TERMS_HASH: AtomicUsize = AtomicUsize::new(0);
    static PREV_TERMS_SPRINTF: AtomicUsize = AtomicUsize::new(0);
    static PREV_TERMS_STRLEN: AtomicUsize = AtomicUsize::new(0);
    static PREV_TERMS_COPY: AtomicUsize = AtomicUsize::new(0);

    /// The libc leaves the real `sprintf` chain calls (the unit's fakes would log them).
    fn terms_strlen(c: &mut Cpu) {
        if c.bus.read32(TERMS_GATE) != TERMS_MAGIC {
            return fakes::fall_back(c, &PREV_TERMS_STRLEN, ssx3_ee::s15::f_00416810__generated);
        }
        ssx3_ee::s15::f_00416810__generated(c)
    }

    fn terms_copy(c: &mut Cpu) {
        if c.bus.read32(TERMS_GATE) != TERMS_MAGIC {
            return fakes::fall_back(c, &PREV_TERMS_COPY, ssx3_ee::s15::f_004166f4__generated);
        }
        ssx3_ee::s15::f_004166f4__generated(c)
    }

    fn terms_hash(c: &mut Cpu) {
        if c.bus.read32(TERMS_GATE) != TERMS_MAGIC {
            return fakes::fall_back(c, &PREV_TERMS_HASH, ssx3_ee::s10::f_00317670__generated);
        }
        fakes::fold(c, ssx3_ee::s10::f_00317670__generated)
    }

    fn terms_sprintf(c: &mut Cpu) {
        if c.bus.read32(TERMS_GATE) != TERMS_MAGIC {
            return fakes::fall_back(c, &PREV_TERMS_SPRINTF, ssx3_ee::s15::f_00417828__generated);
        }
        fakes::fold(c, ssx3_ee::s15::f_00417828__generated)
    }

    fn terms_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            STR_HASH | TERMS_SPRINTF => fakes::Map::Drop(0),
            t if TERMS_INNER.contains(&t) => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    fn arm_terms(c: &mut Cpu) {
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
            terms_hash,
            &PREV_TERMS_HASH,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
            terms_sprintf,
            &PREV_TERMS_SPRINTF,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
            terms_strlen,
            &PREV_TERMS_STRLEN,
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
            terms_copy,
            &PREV_TERMS_COPY,
        );
        c.bus.write32(TERMS_GATE, TERMS_MAGIC);
    }

    /// `printf`'s sixteen zeros of padding (for the `%03d` numbers).
    const TERMS_ZEROES: u32 = 0x0049_a5b0;
    /// The numbered names' format, `kT_TOS%03d` (`P5TermsRun::Numbered`).
    const TERMS_FORMAT: u32 = 0x0046_5590;

    /// What the old body's real `sprintf` and `StrHash` read: newlib's locale state and padding,
    /// the format of the numbered names, and a name of our own in every 16-byte literal slot
    /// (`P5TermsRun::Literal`), so both hash the same terminated strings.
    fn terms_text(c: &mut Cpu) {
        crate::difftest::c_library(c);
        crate::difftest::put_c_str(c, TERMS_ZEROES, "0000000000000000");
        crate::difftest::put_c_str(c, TERMS_FORMAT, "kT_TOS%03d");
        for (index, run) in P5_TERMS_RUNS.iter().enumerate() {
            if let P5TermsRun::Literal(name) = *run {
                crate::difftest::put_c_str(c, name, &format!("kT_TOSL{index:02}"));
            }
        }
    }

    // The table has the 178 entries the count word says.
    #[test]
    fn agreement_terms_plan_has_the_table_size() {
        let total: u32 = P5_TERMS_RUNS
            .iter()
            .map(|run| match *run {
                P5TermsRun::Numbered(start, end) => end - start,
                P5TermsRun::Literal(_) => 1,
            })
            .sum();
        assert_eq!(total, AGREEMENT_TERMS_COUNT);
    }

    // No old table (no free), an old table (a pointer, a negative word: the free argument is the
    // whole sign-extended register), a free that clears the count (nothing is allocated), a free
    // that changes the count (the size follows it, the fill stays 178 entries), a wide allocation
    // answer (only its low word is stored), and a table that ends on the state's own table word
    // (the pointer is read again for every store). The free and the allocation can unwind.
    #[test]
    fn c_fe_state_online_agreement_load_terms_text_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001c0540__generated,
            c_fe_state_online_agreement_load_terms_text_a,
            49,
            &|c, seed| {
                machine(c, seed, 0x001c_0540);
                arm_terms(c);
                terms_text(c);
                object(c, OBJ, 0x1c0);
                c.g[A0][0] = wide(seed, OBJ);
                let list = [0, LIST_OLD, 0x8000_0010, LIST_OLD, LIST_OLD, 0, 0][seed as usize % 7];
                c.bus.write32(OBJ + AGREEMENT_TEXT_LIST, list);
                c.bus.write32(OBJ + AGREEMENT_TEXT_COUNT, 0x77);
                let table = match seed % 7 {
                    4 => wide(1, LIST_NEW),
                    5 => u64::from(OBJ + AGREEMENT_TEXT_LIST - 4 * 177),
                    _ => u64::from(LIST_NEW),
                };
                answer(c, OPERATOR_NEW_NAMED, 0, table);
                match seed % 7 {
                    3 => effect(c, EA_MEM_FREE, 0, OBJ + AGREEMENT_TEXT_COUNT, 0),
                    1 => effect(c, EA_MEM_FREE, 0, OBJ + AGREEMENT_TEXT_COUNT, 0x20),
                    _ => {}
                }
                unwind_some(c, seed, 2);
            },
            terms_map,
            &[],
        );
    }

    // An old table is freed with the pointer in `a0` (null, ordinary, negative); the vtable word is
    // replaced first; the deletion flags reach the base destructor whole; every call unwinds in turn.
    #[test]
    fn cfe_state_online_agreement_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001c0a28__generated,
            cfe_state_online_agreement_dtor_a,
            40,
            &|c, seed| {
                machine(c, seed, 0x001c_0a28);
                object(c, OBJ, 0x1c0);
                c.bus.write32(OBJ + AGREEMENT_VTABLE, 0xfeed_beef);
                c.bus.write32(
                    OBJ + AGREEMENT_TEXT_LIST,
                    [0, LIST_OLD, 0x8000_1000, 0xffff_fff0][seed as usize % 4],
                );
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, [0, 1, 3, u32::MAX][(seed / 4) as usize % 4]);
                unwind_some(c, seed, 2);
            },
        );
    }

    // Update: nothing to show (next equal to, above, or negative -- huge as an unsigned compare --
    // against the count), no table, the lookup answering null, and the full path (ids with the
    // sign bit; the next index is stored before the id is read, so a table placed on the index word
    // reads the stored index back). A lookup can change the index word or the table pointer (both
    // are read again afterwards). The base update runs in every case; every call unwinds in turn.
    #[test]
    fn c_fe_state_online_agreement_update_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001c0a80__generated,
            c_fe_state_online_agreement_update_a,
            96,
            &|c, seed| {
                machine(c, seed, 0x001c_0a80);
                object(c, OBJ, 0x1c0);
                object(c, TEXT, 0x60);
                for (index, id) in [
                    0x8000_0011u32,
                    0x22,
                    0xffff_fff0,
                    0x1234_5678,
                    0x7fff_ffff,
                    0x9,
                ]
                .into_iter()
                .enumerate()
                {
                    c.bus.write32(LIST_IDS + 4 * index as u32, id);
                    c.bus.write32(LIST_IDS_2 + 4 * index as u32, id ^ 0x100);
                }
                c.g[A0][0] = wide(seed, OBJ);
                c.bus.write32(OBJ + AGREEMENT_SCREEN, SCREEN_A);
                let case = seed % 6;
                let variant = seed / 6 % 4;
                let (next, count) = match case {
                    0 => (4, 4),
                    1 => (9, 4),
                    2 => (0xffff_fff0, 5),
                    _ => (2, 5),
                };
                c.bus.write32(OBJ + AGREEMENT_TEXT_NEXT, next);
                c.bus.write32(OBJ + AGREEMENT_TEXT_COUNT, count);
                c.bus.write32(
                    OBJ + AGREEMENT_TEXT_LIST,
                    if case == 3 { 0 } else { LIST_IDS },
                );
                if variant == 3 && case >= 4 {
                    // The table starts at the word before the table pointer: entry 3 is the index.
                    c.bus
                        .write32(OBJ + AGREEMENT_TEXT_LIST, OBJ + AGREEMENT_TEXT_LIST - 4);
                    c.bus.write32(OBJ + AGREEMENT_TEXT_NEXT, 3);
                    c.bus.write32(OBJ + AGREEMENT_TEXT_COUNT, 10);
                }
                let text = if case == 4 {
                    0
                } else if variant == 2 {
                    wide(1, TEXT)
                } else {
                    u64::from(TEXT)
                };
                answer(c, UI_SCREEN_FIND_OBJECT, 0, text);
                if variant == 1 {
                    effect(c, UI_SCREEN_FIND_OBJECT, 0, OBJ + AGREEMENT_TEXT_NEXT, 1);
                }
                if variant == 2 {
                    effect(
                        c,
                        UI_SCREEN_FIND_OBJECT,
                        0,
                        OBJ + AGREEMENT_TEXT_LIST,
                        LIST_IDS_2,
                    );
                }
                unwind_some(c, seed, 4);
            },
        );
    }

    result_pair!(
        old_on_widget_notify,
        new_on_widget_notify,
        ssx3_ee::s03::f_001c0b08__generated,
        fe_state_online_agreement_on_widget_notify_a
    );

    // Event 9 gives 0x100; anything else (including 9 with an upper word, 0 and negatives) 0x101.
    #[test]
    fn fe_state_online_agreement_on_widget_notify_boundary() {
        fakes::boundary_mapped(
            old_on_widget_notify,
            new_on_widget_notify,
            24,
            &|c, seed| {
                machine(c, seed, 0x001c_0b08);
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, WIDGET);
                c.g[A2][0] = [
                    9,
                    0x1_0000_0009,
                    0,
                    8,
                    0xffff_ffff_0000_0009,
                    10,
                    0xffff_ffff_ffff_fff7,
                    0x9_0000_0000,
                ][seed as usize % 8];
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_transition_in,
        new_transition_in,
        ssx3_ee::s03::f_001c0b20__generated,
        cfe_online_agreement_transition_in_a
    );

    // The state's setup slot (delta zero, positive, negative) runs first; the slider lookup answers
    // a pointer, null (the stores land in low memory and no visibility call is made) or a wide
    // pointer; the three label lengths take every side of the 25-character limit, including a whole
    // register over 24 whose low word is small. The scroll text is focused through its own vtable.
    // Every call unwinds in turn.
    #[test]
    fn cfe_online_agreement_transition_in_boundary() {
        fakes::boundary(old_transition_in, new_transition_in, 98, &|c, seed| {
            machine(c, seed, 0x001c_0b20);
            object(c, OBJ, 0x1c0);
            object(c, SLIDER, 0x60);
            object(c, SCROLL, 0x60);
            c.g[A0][0] = wide(seed, OBJ);
            c.bus.write32(OBJ + AGREEMENT_VTABLE, VT_THIS);
            c.bus.write32(OBJ + AGREEMENT_SCREEN, SCREEN_A);
            vslot(
                c,
                VT_THIS,
                AGREEMENT_SLOT_STATE_SETUP,
                [0i16, 16, -8, 0x40][seed as usize % 4],
                1,
                0x01,
            );
            c.bus.write32(SCROLL + AGREEMENT_VTABLE, VT_SCROLL);
            vslot(
                c,
                VT_SCROLL,
                AGREEMENT_SLOT_SET_FOCUS,
                [0i16, -4, 12][(seed / 4) as usize % 3],
                2,
                0x03,
            );
            c.bus.write32(SLIDER + AGREEMENT_VTABLE, VT_SLIDER);
            vslot(
                c,
                VT_SLIDER,
                AGREEMENT_SLOT_SET_VISIBLE,
                [0i16, 32, -16][(seed / 12) as usize % 3],
                3,
                0x03,
            );
            let slider = [u64::from(SLIDER), 0, wide(1, SLIDER)][(seed / 36) as usize % 3];
            answer(c, UI_SCREEN_FIND_OBJECT, 0, slider);
            answer(c, UI_SCREEN_FIND_OBJECT, 1, wide(2, OTHER));
            answer(c, UI_SCREEN_FIND_OBJECT, 2, u64::from(OTHER + 0x10));
            answer(c, UI_SCREEN_FIND_OBJECT, 3, wide(1, OTHER + 0x20));
            answer(c, UI_SCREEN_FIND_OBJECT, 4, u64::from(SCROLL));
            let lengths = [0u64, 5, 0x18, 0x19, 0x1a, 0x1_0000_0005, u64::MAX];
            for (index, divisor) in [1usize, 7, 49].into_iter().enumerate() {
                answer(
                    c,
                    STRLEN,
                    index as u32,
                    lengths[seed as usize / divisor % 7],
                );
            }
            unwind_some(c, seed, 20);
        });
    }

    // The widget's hash against the slider's: equal, equal as a sign-extended word, equal low word
    // only (not equal as registers), different, and equal with the flag word changed by the hash call
    // (the flag word is read after the call).
    #[test]
    fn c_fe_state_online_agreement_on_widget_created_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001c0ce0__generated,
            c_fe_state_online_agreement_on_widget_created_a,
            36,
            &|c, seed| {
                machine(c, seed, 0x001c_0ce0);
                object(c, OBJ, 0x1c0);
                object(c, WIDGET, 0x60);
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, WIDGET);
                let (item, answered) = match seed % 6 {
                    0 | 5 => (0x1234_5678u32, 0x1234_5678u64),
                    1 => (0x8000_0001, 0xffff_ffff_8000_0001),
                    2 => (0x8000_0001, 0x8000_0001),
                    3 => (0x1234, 0x1_0000_1234),
                    _ => (5, 6),
                };
                c.bus.write32(WIDGET + AGREEMENT_ITEM_HASH, item);
                c.bus.write32(
                    WIDGET + AGREEMENT_ITEM_FLAGS,
                    [0, 1, 0x8000_0000, 0xffff_0000, 0x40][(seed / 6) as usize % 5],
                );
                answer(c, STR_HASH, 0, answered);
                if seed % 6 == 5 {
                    effect(c, STR_HASH, 0, WIDGET + AGREEMENT_ITEM_FLAGS, 0x80);
                }
                unwind_some(c, seed, 1);
            },
        );
    }

    // No widget (zero, or nonzero only in its upper word); events outside 5..=6 (including whole
    // registers with the upper word set) go to the base handler with the incoming registers; events
    // 5 and 6 pick the next state by the saved step: login, world, create step 1 with flag 1 and 0,
    // create step 2, and out-of-range or negative steps (world). The engine word is read after the
    // allocation (an effect changes it); every call unwinds in turn. The fixture writes the jump
    // table.
    #[test]
    fn c_fe_state_online_agreement_on_widget_action_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001c0d28__generated,
            c_fe_state_online_agreement_on_widget_action_a,
            136,
            &|c, seed| {
                machine(c, seed, 0x001c_0d28);
                // The old body's switch on the saved step (cases 0..=4): the fixture writes
                // the table, which the oracle's overlay does not cover.
                crate::difftest::put_words(
                    c,
                    0x0046_5760,
                    &[0x1c0d7c, 0x1c0e34, 0x1c0da8, 0x1c0dd8, 0x1c0e08],
                );
                object(c, OBJ, 0x1c0);
                c.bus.write32(
                    OBJ + AGREEMENT_ENGINE,
                    [ENGINE, 0x8040_0000][seed as usize % 2],
                );
                c.bus.write32(
                    OBJ + AGREEMENT_RETURN_STATE,
                    [0x11u32, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x8000_0012]
                        [(seed / 8) as usize % 8],
                );
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = match seed % 17 {
                    0 => 0,
                    1 => 1u64 << 32,
                    _ => wide(seed + 1, WIDGET),
                };
                c.g[A2][0] = [
                    0,
                    4,
                    5,
                    6,
                    7,
                    0x1_0000_0005,
                    0xffff_ffff_0000_0006,
                    0x8000_0005,
                ][seed as usize % 8];
                if seed / 3 % 2 == 0 {
                    effect(
                        c,
                        EA_MEM_ALLOC_NAMED,
                        0,
                        OBJ + AGREEMENT_ENGINE,
                        0x00c0_0099,
                    );
                }
                unwind_some(c, seed, 3);
            },
        );
    }

    result_pair!(
        old_v31,
        new_v31,
        ssx3_ee::s03::f_001c0e88__generated,
        cfe_online_agreement_v31_a
    );

    // The whole call is forwarded (all four argument registers wide) and the answer comes back
    // unchanged (a pointer, a negative word, a wide value, zero); the call can unwind.
    #[test]
    fn cfe_online_agreement_v31_boundary() {
        fakes::boundary(old_v31, new_v31, 24, &|c, seed| {
            machine(c, seed, 0x001c_0e88);
            c.g[A0][0] = wide(seed, OBJ);
            c.g[A1][0] = wide(seed + 1, 0xdc);
            c.g[A2][0] = wide(seed + 2, WIDGET);
            c.g[A3][0] = wide(seed + 1, 0x0012_3456);
            read_mask(c, NET_FE_STATE_HANDLE_NET_EVENT, 0x0f);
            answer(
                c,
                NET_FE_STATE_HANDLE_NET_EVENT,
                0,
                [0, 0x0080_1000, 0xffff_ffff_8000_0000, 0x1234_5678_9abc_def0][seed as usize % 4],
            );
            unwind_some(c, seed, 1);
        });
    }

    // The help popup: wide popup pointer and hash answers (the title stores the low word only), a
    // call that unwinds at each of the eight calls. One fixed sequence of calls and arguments.
    #[test]
    fn fe_state_online_agreement_v25_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001c0ea8__generated,
            fe_state_online_agreement_v25_a,
            32,
            &|c, seed| {
                machine(c, seed, 0x001c_0ea8);
                object(c, OBJ, 0x1c0);
                object(c, POPUP, 0x60);
                c.g[A0][0] = wide(seed, OBJ);
                c.g[A1][0] = wide(seed + 1, POPUP);
                answer(c, STR_HASH, 0, 0x1234_5678_9abc_def0);
                answer(c, STR_HASH, 1, 0xffff_ffff_8000_0001);
                unwind_some(c, seed, 8);
            },
        );
    }
}

#[cfg(test)]
mod t6 {
    use super::harness::*;
    use super::*;
    use crate::difftest::fakes;
    use ssx3_ee_rt::cpu::reg::A1;

    // Boundary test of PS2SoundManager_Init (0x2a8cb0): the old body is the generated twin. The
    // allocation, timer service, virtual initialiser and `SND_Init` are gated fakes; the sound lock
    // and `SND_SpuMemGetFree` (with `SNDI_SpuMemGetFree` and the clamp inside it) run for real on
    // the old side, against the typed body's lock calls and the owned-result core over the same
    // SPU state block.

    const THIS: u32 = FIXTURE;
    const TABLE: u32 = FIXTURE + 0x400;
    const LIST: u32 = FIXTURE + 0x600;
    const REAL_GATE: u32 = FIXTURE + 0x2f00;
    /// The SPU memory state block: block count, the three limits, the block list pointer.
    const SPU_STATE: u32 = 0x0050_ad00;
    /// `gMutexLockFn` / `gMutexUnlockFn`: the hooks `SND_Lock` and `SND_Unlock` call.
    const LOCK_HOOK: u32 = 0x0044_c46c;
    const UNLOCK_HOOK: u32 = 0x0044_c470;
    /// `SND_DefaultLock` / `SND_DefaultUnlock` (the driver's recursive mutex).
    const DEFAULT_LOCK: u32 = 0x003b_5860;
    const DEFAULT_UNLOCK: u32 = 0x003b_5880;

    /// `SND_SpuMemGetFree` for real on the old side while [`REAL_GATE`] holds the magic.
    fn real_get_free(c: &mut Cpu) {
        if c.bus.read32(REAL_GATE) == MAGIC {
            ssx3_ee::s13::f_003b5b68__generated(c)
        } else {
            fakes::fall_back(
                c,
                fakes::prev_cell(real_get_free),
                ssx3_ee::s13::f_003b5b68__generated,
            )
        }
    }

    /// The old body's `SND_SpuMemGetFree` and what it calls (`SNDI_SpuMemGetFree`, the clamp)
    /// have no typed-side calls (the core reads the state block itself): not compared. The lock
    /// calls and their hooks are the same on both sides.
    fn init_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            0x003b_5b68 | 0x003c_4ec8 | 0x003c_4af8 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, record),
        }
    }

    fn word(seed: u32, index: u32) -> u32 {
        fakes::mix(u64::from(seed) << 16 | u64::from(index)) as u32
    }

    fn init_fixture(c: &mut Cpu, seed: u32) {
        machine(c, seed, 0x002a_8cb0);
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5B68),
            real_get_free,
            fakes::prev_cell(real_get_free),
        );
        c.bus.write32(REAL_GATE, MAGIC);
        // The sound driver's lock and unlock hooks, which `SND_Lock`/`SND_Unlock` call on both
        // sides: the driver's defaults, as the executable initialises them.
        c.bus.write32(LOCK_HOOK, DEFAULT_LOCK);
        c.bus.write32(UNLOCK_HOOK, DEFAULT_UNLOCK);
        read_mask(c, OPERATOR_NEW_NAMED, 0x0f);
        read_mask(c, SND_START_TIMER_SERVICE, 0x00);
        read_mask(c, SND_INIT, 0x07);
        for index in 0..0xd0 {
            c.bus.write32(THIS + 4 * index, word(seed, index));
        }
        c.bus.write32(THIS, TABLE);
        let delta: i16 = [0, 8, -8, 0x20][(seed % 4) as usize];
        vslot(c, TABLE, SM_SLOT_INIT, delta, 1, 0x03);
        answer(
            c,
            OPERATOR_NEW_NAMED,
            0,
            [
                0x00a1_0000,
                0xffff_ffff_8000_1000,
                0x1_00a1_0000,
                0x1234_5678_00a1_0000,
            ][(seed / 4 % 4) as usize],
        );
        // The SPU memory state: 0..=4 listed blocks (`{ address, length }` halfwords), limits that
        // clamp some gaps (a start above the first gap, an end below the last one).
        let blocks = (seed / 16) % 5;
        c.bus.write16(SPU_STATE + 0x1a98, blocks as u16);
        let start = word(seed, 0x100) & 0x1ff;
        let end = 0x1000 + (word(seed, 0x101) & 0x3fff);
        let work = if seed % 3 == 0 {
            0x800 + (word(seed, 0x102) & 0x7ff)
        } else {
            0x4000 + (word(seed, 0x102) & 0x3fff)
        };
        c.bus.write16(SPU_STATE + 0x1a9a, start as u16);
        c.bus.write16(SPU_STATE + 0x1a9c, end as u16);
        c.bus.write16(SPU_STATE + 0x1a9e, work as u16);
        c.bus.write32(SPU_STATE + 0x1aa0, LIST);
        let mut at = 0x141 + (word(seed, 0x103) & 0x3ff);
        for block in 0..4u32 {
            let length = 0x40 + (word(seed, 0x110 + block) & 0x3ff);
            c.bus.write16(LIST + 4 * block, at as u16);
            c.bus.write16(LIST + 4 * block + 2, length as u16);
            at += length + (word(seed, 0x120 + block) & 0x7ff);
        }
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = wide(seed + 1, 0x00be_ef00);
        unwind_some(c, seed, 4);
    }

    // Every value of the vtable slot's delta (zero, up, down, larger), the buffer answer in the
    // whole register, the free-block figure over zero to four listed blocks with clamping limits
    // (the state block is read for real on both sides), a callee unwinding at each of the four
    // gated calls. Not reached: a free list that wraps past the 16-bit limits.
    #[test]
    fn ps2_sound_manager_init_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002a8cb0__generated,
            ps2_sound_manager_init_a,
            160,
            &init_fixture,
            init_map,
            &[],
        );
    }
}
