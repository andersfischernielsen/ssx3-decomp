//! n15 writer 7: the online "read message" popup, the challenge popup, the account-creation
//! step 2 wizard and the net news state (`cFEStateReadMessagePopup`, `cFEStateChallengePopup`,
//! `cFEStateCreateStep2`, `cFEStateNetNews`).
//!
//! Typed state and structured control flow over the persistent guest layouts the legacy UI code
//! still reads. Every external method (the UI library, the lobby/buddy managers, string and
//! list-box helpers) stays an address bridge with the registers the old body prepared; a few
//! calls need a guest pointer to a value the old frame held (a colour, a text buffer, a one-word
//! vector slot) and get a short buffer below the live stack for the duration of the call.
//!
//! Registration is deliberately deferred until the n15 boundary/argument qualification: `TYPED`
//! stays empty and the authored adapters are `CANDIDATES`.

use crate::abi;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

// --- Shared guest layouts -----------------------------------------------------------------

/// `cUIState` / `NetFEState` header.
mod state {
    pub const VTABLE: u32 = 0x08;
    pub const ID: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const PARENT: u32 = 0x20;
    pub const SCREEN: u32 = 0x40;
}

/// Vtable entry: `{ i16 delta; i16; u32 fn }`.
const SLOT_FN: u32 = 4;

/// Widgets (`cUIObject`): flags and the virtual `visible` slot.
mod widget {
    pub const VTABLE: u32 = 0x08;
    pub const FLAGS: u32 = 0x14;
    pub const SET_VISIBLE_SLOT: u32 = 0x48;
}

// --- Globals (gp-relative) ----------------------------------------------------------------

/// The buddy (messenger) manager, `D_004A3328`.
const BUDDY_MANAGER: i32 = 0x238;
/// The lobby manager, `D_004A3028`.
const LOBBY_MANAGER: i32 = -0xc8;
/// The application object.
const APP: i32 = -0x848;

// --- Address bridges ----------------------------------------------------------------------

const NET_STATE_CTOR: u32 = 0x001a_8500;
const NET_STATE_DTOR: u32 = 0x001a_85d0;
const NET_STATE_INIT: u32 = 0x001a_8768;
const NET_STATE_UPDATE: u32 = 0x001a_8770;
const NET_STATE_ON_ACTIVATE: u32 = 0x001a_87d0;
const NET_STATE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
const NET_STATE_GOTO_NEXT_STATE: u32 = 0x001a_8a40;
const NET_STATE_HANDLE_NET_EVENT: u32 = 0x001a_8e40;
const NET_STATE_OPEN_KEYBOARD_STR: u32 = 0x001a_9090;
const NET_STATE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
const NET_STATE_SHOW_DISCONNECTED_POPUP: u32 = 0x001a_9930;
const NET_STATE_FILL_YES_NO_LIST: u32 = 0x001a_9a18;
const NET_STATE_OPEN_MESSENGER: u32 = 0x001a_9b58;
const NET_STATE_SHOW_POPUP: u32 = 0x001a_9bc0;
const NET_STATE_GET_POPUP: u32 = 0x001a_9c50;
const NET_STATE_SHOW_WAIT_PLAYER_POPUP: u32 = 0x001a_b108;
const NET_STATE_SHOW_CHALLENGE_ERROR_POPUP: u32 = 0x001a_b178;
const NET_FE_CLEAR_PLAYER_STATS: u32 = 0x001a_f930;
const NET_FE_SHOW_PLAYER_STATS: u32 = 0x001a_fa60;
const NET_FE_SHOW_PLAYER_CONN_QUALITY: u32 = 0x001a_fd88;

const SELECT_PERSONA_CTOR: u32 = 0x001a_d130;
const ONLINE_CHARACTER_SELECT_CTOR: u32 = 0x001b_0f60;
const NET_ACCOUNT_MEM_CTOR: u32 = 0x001b_6ed0;
const CREATE_STEP1_CTOR: u32 = 0x001b_88f0;
const CREATE_DUPLICATE_CTOR: u32 = 0x001b_bd08;
const ONLINE_AGREEMENT_CTOR: u32 = 0x001c_0418;
const NET_SSX_WORLD_CTOR: u32 = 0x001c_1c50;
const EVENT_SELECT_CTOR: u32 = 0x0018_6610;
const POPUP_CONFIRM_CFG_CTOR: u32 = 0x001c_55f8;
const POPUP_CONFIRM_CFG_DTOR: u32 = 0x001c_5750;
const POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID: u32 = 0x001c_57c0;
const KEYBOARD_SET_KEY_ENABLED: u32 = 0x001c_e3c8;
const KEYBOARD_SET_FUNCTION_KEYS_ENABLED: u32 = 0x001c_e468;
const NET_HELP_SET_BUTTON_HELP: u32 = 0x001d_a510;
const NET_HELP_SET_NUM_BUTTONS: u32 = 0x001d_a528;
const NET_HELP_SET_BODY_TEXT: u32 = 0x001d_a530;
const VECTOR_INSERT_AUX: u32 = 0x001d_b918;

const BE_NEW_RACE_GET_TRACK_NAME: u32 = 0x0014_4bf0;
const BE_NEW_RACE_GET_TRACK_PEAK: u32 = 0x0014_4c98;
const BE_NEW_RACE_SET_NUM_AI_RIDERS: u32 = 0x0014_4d98;
const BE_NEW_RACE_SET_EVENT_TYPE: u32 = 0x0014_4df0;
const BE_NEW_RACE_SET_EVENT: u32 = 0x0014_51e8;
const BE_NEW_RACE_GET_EVENT_NAME: u32 = 0x0014_5340;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

const LOBBY_CONNECT: u32 = 0x0025_b6d8;
const LOBBY_DISCONNECT: u32 = 0x0025_b800;
const LOBBY_CREATE_ACCOUNT: u32 = 0x0025_b9c8;
const LOBBY_LOGIN: u32 = 0x0025_c610;
const LOBBY_REQUEST_NEWS: u32 = 0x0025_e0c8;
const LOBBY_LOOKUP_USER: u32 = 0x0025_e6d0;
const LOBBY_SEND_CHALLENGE: u32 = 0x0025_f4c0;
const LOBBY_CANCEL_CHALLENGE: u32 = 0x0025_f628;
const LOBBY_RESET_ACCOUNT_INFO: u32 = 0x0026_0f10;
const BUDDY_CREATE: u32 = 0x0026_0f80;
const BUDDY_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_SEND_MESSAGE: u32 = 0x0026_2690;
const BUDDY_SET_PRESENCE: u32 = 0x0026_2768;
const BUDDY_GET_MESSAGE_COUNT: u32 = 0x0026_2938;
const BUDDY_DELETE_MESSAGE_AT: u32 = 0x0026_35a8;
const BUDDY_GET_MESSAGE: u32 = 0x0026_3630;

const USTR_SPRINTF: u32 = 0x002c_26d0;
const STR_HASH: u32 = 0x0031_7670;
const ALLOC_NAMED: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const MEM_FREE: u32 = 0x0031_7e98;
const BX_STRING_CTOR_COPY: u32 = 0x0031_7fe8;
const BX_STRING_RELEASE: u32 = 0x0031_80b8;
const BX_STRING_DTOR: u32 = 0x0031_8260;
const BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const BX_STRING_FIND_CHAR: u32 = 0x0031_8c18;
const BX_STRING_SET_AT: u32 = 0x0031_8e68;

const UI_CREATE_SCREEN: u32 = 0x0039_7cc0;
const UI_LIST_ADD_ITEM_ASCII: u32 = 0x0039_a3f8;
const UI_LIST_ADD_ITEM_STR_ID: u32 = 0x0039_a568;
const UI_LIST_CLEAR: u32 = 0x0039_a670;
const UI_LIST_GET_SELECTED_VALUE: u32 = 0x0039_a738;
const UI_LIST_FIND_ITEM_BY_VALUE: u32 = 0x0039_a768;
const UI_LIST_SET_SELECTION: u32 = 0x0039_a7a8;
const UI_LIST_SET_ITEM_TEXT: u32 = 0x0039_a7f0;
const UI_LIST_SET_MODE: u32 = 0x0039_a8d8;
const UI_MENU_SET_SELECTION: u32 = 0x0039_b960;
const UI_START_THREAD: u32 = 0x0039_c870;
const UI_FIND_OBJECT: u32 = 0x0039_d860;
const UI_PUSH_POPUP: u32 = 0x0039_f290;
const UI_SWITCH_STATE_IMMEDIATE: u32 = 0x0039_f320;
const UI_CLOSE_UNPINNED_POPUPS: u32 = 0x0039_f600;
const UI_CLOSE_ALL_POPUPS: u32 = 0x0039_f698;
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
const UI_TEXT_SET_WIDE_STRING: u32 = 0x003a_0e90;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
const UI_SCROLL_SET_NAV_BUTTONS: u32 = 0x003a_1310;
const UI_SCROLL_CLEAR_LINES: u32 = 0x003a_18c0;
const UI_SCROLL_SET_STRING: u32 = 0x003a_19f8;
const UI_SCROLL_TRIM_AND_SCROLL: u32 = 0x001a_83d8;

const MEM_MOVE: u32 = 0x0041_610c;
const STR_CAT: u32 = 0x0041_62d0;
const STR_CPY: u32 = 0x0041_66f4;
const STR_LEN: u32 = 0x0041_6810;
const SPRINTF: u32 = 0x0041_7828;
const STR_CASE_CMP: u32 = 0x0041_aa88;

/// The empty-string literal `D_004A1408`.
const EMPTY_STRING: u64 = 0x004a_1408;
/// The allocation tag `D_00461A08`.
const MESSAGE_TAG: u64 = 0x0046_1a08;
/// The message object's vtable (`0x470000 - 0x2740`).
const MESSAGE_VTABLE: u64 = 0x0046_d8c0;

// --- Helpers ------------------------------------------------------------------------------

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addu base, field` as a 64-bit sign-extended pointer.
fn offset(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw base + field` (sign-extended, as the old body's loads left it).
fn read(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn write(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// Whole-register bridge to a guest function. Only the supplied lanes are written (a0..a3, then
/// t0..t3); the others stay as the typed side's own registers hold them.
fn bridge(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole(args))?.v0)
}

/// `(this + delta, fn)` of slot `slot` of the vtable pointer stored at `object + table_field`.
fn method(c: &mut Cpu, object: u64, table_field: u32, slot: u32) -> (u64, u32) {
    let table = read(c, object, table_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + SLOT_FN)) as u32;
    (offset(object, delta as u32), target)
}

/// A virtual call with `object`'s own vtable word at `table_field`.
fn call_method(
    c: &mut Cpu,
    object: u64,
    table_field: u32,
    slot: u32,
    args: &[u64],
) -> Result<u64, Unwound> {
    let (receiver, target) = method(c, object, table_field, slot);
    let mut all = [0u64; 8];
    all[0] = receiver;
    all[1..1 + args.len()].copy_from_slice(args);
    bridge(c, target, &all[..=args.len()])
}

/// A virtual call whose function pointer also stays live in lane `target_lane` (the compiled code
/// loads it into a1/a2 instead of a temporary); `args` fill the lanes below it.
fn call_method_target_lane(
    c: &mut Cpu,
    object: u64,
    table_field: u32,
    slot: u32,
    args: &[u64],
    target_lane: usize,
) -> Result<u64, Unwound> {
    let (receiver, target) = method(c, object, table_field, slot);
    let mut all = [0u64; 8];
    all[0] = receiver;
    all[1..1 + args.len()].copy_from_slice(args);
    all[target_lane] = sx(target);
    bridge(c, target, &all[..(args.len() + 1).max(target_lane + 1)])
}

/// The length of the C string at `address` (the callers size their buffers from it).
fn cstr_len(c: &mut Cpu, address: u32) -> u32 {
    let mut n = 0u32;
    while c.lbu(address.wrapping_add(n)) != 0 {
        n = n.wrapping_add(1);
    }
    n
}

/// `((end - begin) >> 2)` of a pointer vector, sign-extended (`subu`, `sra`).
fn vector_count(end: u64, begin: u64) -> u64 {
    sx((((end as u32).wrapping_sub(begin as u32)) as i32 >> 2) as u32)
}

/// `((a - b) >> 2) << 2` on the low words, sign-extended (an element count in bytes).
fn word_aligned_diff(a: u64, b: u64) -> u64 {
    sx((((a as u32).wrapping_sub(b as u32)) as i32 >> 2).wrapping_shl(2) as u32)
}

/// Copy 16 bytes (four words), loading all of them before the first store.
fn copy16(c: &mut Cpu, source: u32, destination: u32) {
    let w = [
        c.lw(source),
        c.lw(source.wrapping_add(4)),
        c.lw(source.wrapping_add(8)),
        c.lw(source.wrapping_add(12)),
    ];
    for (i, word) in w.into_iter().enumerate() {
        c.sw(destination.wrapping_add(4 * i as u32), word);
    }
}

/// The buddy manager session setup the popups share: create the manager when there is none,
/// reconnect it when it is not connected, and fall back to the lobby manager's disconnect while
/// it is still missing. Answers the manager word the caller's next call takes in `a0`.
fn buddy_session(c: &mut Cpu) -> Result<u64, Unwound> {
    let slot = global(c, BUDDY_MANAGER);
    if c.lw(slot) == 0 {
        bridge(c, BUDDY_CREATE, &[])?;
    }
    let manager = c.lw(slot);
    let connected = bridge(c, BUDDY_IS_CONNECTED, &[manager])?;
    if connected == 0 {
        let manager = c.lw(slot);
        bridge(c, BUDDY_RECONNECT, &[manager])?;
    }
    let mut manager = c.lw(slot);
    if manager == 0 {
        let lobby = c.lw(global(c, LOBBY_MANAGER));
        bridge(c, LOBBY_DISCONNECT, &[lobby])?;
        manager = c.lw(slot);
    }
    Ok(manager)
}

// --- Adapters ------------------------------------------------------------------------------

// --- cFEStateReadMessagePopup -------------------------------------------------------------

mod rmp {
    pub const VTABLE: u64 = 0x0046_7e18;
    pub const KEYBOARD: u32 = 0x69c;
    pub const NAME: u32 = 0x6d0;
    pub const MESSAGE_FLAG: u32 = 0x6d4;
    pub const VECTOR: u32 = 0x6d8;
    pub const BEGIN: u32 = 0x6dc;
    pub const END: u32 = 0x6e0;
    pub const CAPACITY_END: u32 = 0x6e4;
    pub const SCROLL_FLAG: u32 = 0x6e8;
    pub const COLOUR: u32 = 0x6ec;
    /// The keyboard popup's typed text buffer.
    pub const KEYBOARD_TEXT: u32 = 0x74;
    pub const PUBLISH_SLOT: u32 = 0x100;
}

const RMP_ADD_MESSAGE: u32 = 0x001a_7dd8;
const RMP_ADD_SENT_MESSAGE: u32 = 0x001a_7ed8;
const RMP_LOAD_MESSAGES: u32 = 0x001a_7f78;
const RMP_REFRESH_TEXT: u32 = 0x001a_81f0;

const RMP_ROOT_NAME: u64 = 0x0046_19a0;
const RMP_HEADER_NAME: u64 = 0x0046_1a18;
const RMP_HEADER_FORMAT: u64 = 0x0046_1a28;
const RMP_SCROLL_NAME: u64 = 0x0046_19f8;
const RMP_SEPARATOR: u64 = 0x004a_1a50;

/// `cFEStateReadMessagePopup::cFEStateReadMessagePopup(this, a1, a2, text)`.
pub fn rmp_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, text: u64) -> Result<u64, Unwound> {
    bridge(c, NET_STATE_CTOR, &[this, a1, a2])?;
    write(c, this, state::VTABLE, rmp::VTABLE);
    bridge(c, BX_STRING_CTOR_CSTR, &[offset(this, rmp::NAME), text])?;
    write(c, this, rmp::SCROLL_FLAG, 1);
    write(c, this, state::ID, 0x49);
    write(c, this, rmp::MESSAGE_FLAG, 0);
    for field in [rmp::BEGIN, rmp::END, rmp::CAPACITY_END] {
        write(c, this, field, 0);
    }
    for i in 0..4 {
        write(c, this, rmp::COLOUR + 4 * i, 0x3f80_0000);
    }
    Ok(this)
}

/// `~cFEStateReadMessagePopup(this, flags)`: delete every queued message (last first), release
/// the vector storage and the name, then the base destructor.
pub fn rmp_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    write(c, this, state::VTABLE, rmp::VTABLE);
    let begin = read(c, this, rmp::BEGIN);
    let end = read(c, this, rmp::END);
    if begin != end {
        let mut last = end;
        let mut item = c.lw((end as u32).wrapping_sub(4));
        loop {
            last = sx((last as u32).wrapping_sub(4));
            write(c, this, rmp::END, last);
            if item != 0 {
                // The object stays in a2 (the receiver is `a2 + delta`).
                call_method(c, item, 0xc, 8, &[3, item])?;
            }
            let begin = read(c, this, rmp::BEGIN);
            let end = read(c, this, rmp::END);
            if begin == end {
                break;
            }
            item = c.lw((end as u32).wrapping_sub(4));
            last = end;
        }
    }
    // Erase the (now empty) range, then free the storage.
    let vector = offset(this, rmp::VECTOR);
    let last = read(c, this, rmp::END);
    let tail = read(c, vector, 8);
    let first = read(c, this, rmp::BEGIN);
    let moved = word_aligned_diff(tail, last);
    bridge(c, MEM_MOVE, &[first, last, moved])?;
    let new_end = read(c, this, rmp::END);
    let removed = sx((last as u32).wrapping_sub(first as u32));
    let begin = read(c, this, rmp::BEGIN);
    let new_end = sx((new_end as u32).wrapping_sub(removed as u32));
    let capacity_end = read(c, this, rmp::CAPACITY_END);
    write(c, this, rmp::END, new_end);
    let storage = read(c, vector, 4);
    if storage != 0 {
        let slots = vector_count(capacity_end, begin);
        if slots == 1 {
            bridge(c, BUILTIN_DELETE, &[storage])?;
        } else {
            bridge(c, MEM_FREE, &[storage])?;
        }
    }
    bridge(c, BX_STRING_DTOR, &[offset(this, rmp::NAME), 2])?;
    bridge(c, NET_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `Init(this)`: build the screen and wire the message list and its navigation widgets.
pub fn rmp_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = read(c, this, state::ENGINE);
    let hash = bridge(c, STR_HASH, &[RMP_ROOT_NAME])?;
    let screen = bridge(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    write(c, this, state::SCREEN, screen);
    if screen != 0 {
        bridge(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    let find = |c: &mut Cpu, name: u64| -> Result<u64, Unwound> {
        let hash = bridge(c, STR_HASH, &[name])?;
        let screen = read(c, this, state::SCREEN);
        bridge(c, UI_FIND_OBJECT, &[screen, hash])
    };
    let list = find(c, 0x0046_19b8)?;
    let flags = read(c, list, widget::FLAGS) | 1;
    write(c, list, widget::FLAGS, flags);
    let previous = find(c, 0x0046_19c8)?;
    let next = find(c, 0x0046_19d8)?;
    let third = find(c, 0x0046_19e8)?;
    write(c, list, 0x80, next);
    write(c, list, 0x7c, previous);
    write(c, list, 0x88, 2);
    write(c, list, 0x84, third);
    let scroll = find(c, RMP_SCROLL_NAME)?;
    if scroll != 0 {
        let flags = read(c, scroll, 0x74) | 1;
        write(c, scroll, 0x74, flags);
        bridge(c, UI_SCROLL_SET_NAV_BUTTONS, &[scroll, 1])?;
        call_method(c, scroll, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1])?;
        let flags = read(c, scroll, widget::FLAGS);
        let table = read(c, scroll, widget::VTABLE) as u32;
        write(c, scroll, widget::FLAGS, flags | 0x80);
        // The `sColourF(1, 0, 0, 0)` argument lives in a guest buffer for the call.
        let delta = c.lh(table.wrapping_add(0x58));
        let target = c.lw(table.wrapping_add(0x5c)) as u32;
        lend(c, 16, |c, colour| -> Result<u64, Unwound> {
            c.sw(colour, 0x3f80_0000);
            for i in 1..4 {
                c.sw(colour + 4 * i, 0);
            }
            bridge(c, target, &[offset(scroll, delta as u32), sx(colour)])
        })?;
        copy16(c, at(this, rmp::COLOUR), at(scroll, 0xa8));
        write(c, scroll, 0xb8, list);
    }
    Ok(())
}

pub fn rmp_update(c: &mut Cpu, this: u64) -> Flow {
    bridge(c, NET_STATE_UPDATE, &[this])?;
    Ok(())
}

/// `v32`: publish "online" presence through the buddy manager.
pub fn rmp_v32(c: &mut Cpu) -> Flow {
    let manager = buddy_session(c)?;
    bridge(c, BUDDY_SET_PRESENCE, &[manager, 1, 10, 0, 0, 0])?;
    Ok(())
}

pub fn rmp_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64, a3: u64) -> Flow {
    match action {
        6 => {
            let parent = read(c, this, state::PARENT);
            // `a3` still holds the parent state pointer the receiver was computed from.
            call_method(c, parent, state::VTABLE, 0x88, &[this, 0x14, parent])?;
        }
        5 => {
            let text = read(c, this, rmp::NAME);
            bridge(
                c,
                NET_STATE_OPEN_KEYBOARD_STR,
                &[this, 0, text, EMPTY_STRING, 0, 0, 0x3f],
            )?;
            let keyboard = read(c, this, rmp::KEYBOARD);
            write(c, keyboard, 0x43c, 0);
            let keyboard = read(c, this, rmp::KEYBOARD);
            bridge(c, KEYBOARD_SET_KEY_ENABLED, &[keyboard, 0x4b, 1, 2])?;
            let keyboard = read(c, this, rmp::KEYBOARD);
            bridge(c, KEYBOARD_SET_FUNCTION_KEYS_ENABLED, &[keyboard, 1])?;
            let keyboard = read(c, this, rmp::KEYBOARD);
            write(c, keyboard, 0x438, 1);
        }
        7 => {}
        13 => {
            let keyboard = read(c, this, rmp::KEYBOARD);
            bridge(
                c,
                RMP_ADD_SENT_MESSAGE,
                &[this, offset(keyboard, rmp::KEYBOARD_TEXT)],
            )?;
            buddy_session(c)?;
            let keyboard = read(c, this, rmp::KEYBOARD);
            let manager = c.lw(global(c, BUDDY_MANAGER));
            let name = read(c, this, rmp::NAME);
            bridge(
                c,
                BUDDY_SEND_MESSAGE,
                &[manager, name, offset(keyboard, rmp::KEYBOARD_TEXT)],
            )?;
            bridge(c, RMP_REFRESH_TEXT, &[this])?;
        }
        _ => {
            bridge(c, NET_STATE_ON_WIDGET_ACTION, &[this, widget, action, a3])?;
        }
    }
    Ok(())
}

pub fn rmp_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    _widget: u64,
    notification: u64,
    value: u64,
) -> Result<u32, Unwound> {
    if notification != 4 {
        return Ok(0x101);
    }
    write(c, this, rmp::MESSAGE_FLAG, value);
    bridge(c, RMP_REFRESH_TEXT, &[this])?;
    Ok(0)
}

pub fn rmp_v31(c: &mut Cpu, this: u64, event: u64, a2: u64, a3: u64) -> Result<u64, Unwound> {
    if event != 0x109 {
        return bridge(c, NET_STATE_HANDLE_NET_EVENT, &[this, event, a2, a3]);
    }
    bridge(c, RMP_LOAD_MESSAGES, &[this])?;
    bridge(c, RMP_REFRESH_TEXT, &[this])?;
    Ok(0)
}

pub fn rmp_transition_in(c: &mut Cpu, this: u64) -> Result<u32, Unwound> {
    call_method(c, this, state::VTABLE, rmp::PUBLISH_SLOT, &[])?;
    bridge(c, RMP_LOAD_MESSAGES, &[this])?;
    bridge(c, RMP_REFRESH_TEXT, &[this])?;
    Ok(1)
}

/// `AddMessage(this, message)`: keep at most 31 queued messages (the oldest is deleted), then
/// append.
pub fn rmp_add_message(c: &mut Cpu, this: u64, message: u64) -> Flow {
    let vector = offset(this, rmp::VECTOR);
    let end = read(c, this, rmp::END);
    let begin = read(c, this, rmp::BEGIN);
    if vector_count(end, begin) >= 0x1f {
        let mut front = read(c, this, rmp::BEGIN);
        loop {
            let oldest = c.lw(front as u32);
            if oldest != 0 {
                let next = sx((front as u32).wrapping_add(4));
                let mut end = read(c, this, rmp::END);
                if next != end {
                    let tail = read(c, vector, 8);
                    let bytes = word_aligned_diff(tail, next);
                    bridge(c, MEM_MOVE, &[front, next, bytes])?;
                    end = read(c, this, rmp::END);
                }
                write(c, this, rmp::END, sx((end as u32).wrapping_sub(4)));
                call_method(c, oldest, 0xc, 8, &[3])?;
            }
            let end = read(c, this, rmp::END);
            let begin = read(c, this, rmp::BEGIN);
            if vector_count(end, begin) < 0x1f {
                break;
            }
            if oldest == 0 {
                // The old loop re-reads an unchanged null front forever.
                (c.hooks.fatal)(
                    c,
                    0x001a_7e18,
                    "message queue front is null while the queue is full",
                );
                return Err(Unwound);
            }
            front = read(c, this, rmp::BEGIN);
        }
    }
    let end = read(c, this, rmp::END);
    let capacity_end = read(c, this, rmp::CAPACITY_END);
    if end != capacity_end {
        let finish = read(c, vector, 8);
        if finish != 0 {
            c.sw(finish as u32, message);
        }
        let end = read(c, this, rmp::END);
        write(c, this, rmp::END, sx((end as u32).wrapping_add(4)));
    } else {
        // `&message` is handed to the vector's insert helper: one guest word for the call.
        lend(c, 16, |c, slot| {
            c.sw(slot, message);
            bridge(c, VECTOR_INSERT_AUX, &[vector, end, sx(slot)])
        })?;
    }
    Ok(())
}

/// `AddSentMessage(this, text)`: queue a message "from" the local user.
pub fn rmp_add_sent_message(c: &mut Cpu, this: u64, text: u64) -> Flow {
    let message = bridge(c, ALLOC_NAMED, &[0x10, MESSAGE_TAG, 0x2000_0000, 0])?;
    let session = c.lw(global(c, LOBBY_MANAGER));
    write(c, message, 0xc, MESSAGE_VTABLE);
    let from = read(c, session, 0x80);
    bridge(c, BX_STRING_CTOR_CSTR, &[message, from])?;
    bridge(c, BX_STRING_CTOR_CSTR, &[offset(message, 4), text])?;
    bridge(c, BX_STRING_CTOR_CSTR, &[offset(message, 8), EMPTY_STRING])?;
    bridge(c, RMP_ADD_MESSAGE, &[this, message])?;
    Ok(())
}

/// `LoadMessages(this)`: copy the buddy manager's messages from this popup's peer into the queue,
/// then delete them from the manager.
pub fn rmp_load_messages(c: &mut Cpu, this: u64) -> Flow {
    let mut i: u64 = 0;
    loop {
        let manager = buddy_session(c)?;
        let count = bridge(c, BUDDY_GET_MESSAGE_COUNT, &[manager])?;
        if (i as i64) >= (count as i64) {
            break;
        }
        // The loop body repeats the session setup before fetching the message.
        let manager = buddy_session(c)?;
        let item = bridge(c, BUDDY_GET_MESSAGE, &[manager, i])?;
        if item != 0 {
            let sender = c.lw(item as u32);
            let name = read(c, this, rmp::NAME);
            let different = bridge(c, STR_CASE_CMP, &[sender, name])?;
            if different == 0 {
                let message = bridge(c, ALLOC_NAMED, &[0x10, MESSAGE_TAG, 0x2000_0000, 0])?;
                write(c, message, 0xc, MESSAGE_VTABLE);
                bridge(c, BX_STRING_CTOR_COPY, &[message, item])?;
                bridge(
                    c,
                    BX_STRING_CTOR_COPY,
                    &[offset(message, 4), offset(item, 4)],
                )?;
                bridge(
                    c,
                    BX_STRING_CTOR_COPY,
                    &[offset(message, 8), offset(item, 8)],
                )?;
                bridge(c, RMP_ADD_MESSAGE, &[this, message])?;
            }
        }
        i = sx((i as u32).wrapping_add(1));
    }
    let manager = buddy_session(c)?;
    let total = bridge(c, BUDDY_GET_MESSAGE_COUNT, &[manager])?;
    let mut i = sx((total as u32).wrapping_sub(1));
    while (i as i64) >= 0 {
        let manager = buddy_session(c)?;
        let item = bridge(c, BUDDY_GET_MESSAGE, &[manager, i])?;
        if item != 0 {
            let sender = c.lw(item as u32);
            let name = read(c, this, rmp::NAME);
            let different = bridge(c, STR_CASE_CMP, &[sender, name])?;
            if different == 0 {
                let manager = buddy_session(c)?;
                bridge(c, BUDDY_DELETE_MESSAGE_AT, &[manager, i])?;
            }
        }
        i = sx((i as u32).wrapping_sub(1));
    }
    Ok(())
}

/// `RefreshText(this)`: the "from" caption of the newest message and the scrolling history list.
pub fn rmp_refresh_text(c: &mut Cpu, this: u64) -> Flow {
    if read(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let hash = bridge(c, STR_HASH, &[RMP_HEADER_NAME])?;
    let screen = read(c, this, state::SCREEN);
    let caption = bridge(c, UI_FIND_OBJECT, &[screen, hash])?;
    if caption != 0 {
        let begin = read(c, this, rmp::BEGIN);
        let end = read(c, this, rmp::END);
        let count = vector_count(end, begin);
        let app = c.lw(global(c, APP));
        if count != 0 {
            let entry = c.lw(begin as u32);
            let locale = read(c, app, 0x8c);
            let name = read(c, this, rmp::NAME);
            let table = read(c, locale, 4) as u32;
            let delta = c.lh(table.wrapping_add(0x20));
            let receiver = offset(locale, delta as u32);
            let format_hash = bridge(c, STR_HASH, &[RMP_HEADER_FORMAT])?;
            let target = c.lw(table.wrapping_add(0x24)) as u32;
            let format = bridge(c, target, &[receiver, format_hash])?;
            let description = read(c, entry, 8);
            // The caption text is built in a guest buffer the two callees share.
            lend(c, 0x100, |c, text_buffer| -> Result<u64, Unwound> {
                bridge(
                    c,
                    USTR_SPRINTF,
                    &[sx(text_buffer), format, name, description, EMPTY_STRING],
                )?;
                bridge(c, UI_TEXT_SET_WIDE_STRING, &[caption, sx(text_buffer)])
            })?;
            call_method(c, caption, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1])?;
        }
    }
    let hash = bridge(c, STR_HASH, &[RMP_SCROLL_NAME])?;
    let screen = read(c, this, state::SCREEN);
    let list = bridge(c, UI_FIND_OBJECT, &[screen, hash])?;
    if list == 0 {
        return Ok(());
    }
    let line_count = c.lhu(at(list, 0xc8));
    let top = c.lhu(at(list, 0xc4));
    let selected = c.lhu(at(list, 0xc6));
    bridge(c, UI_SCROLL_CLEAR_LINES, &[list])?;
    let begin = read(c, this, rmp::BEGIN);
    let end = read(c, this, rmp::END);
    if vector_count(end, begin) != 0 {
        let mut index: u64 = 0;
        let mut begin = read(c, this, rmp::BEGIN);
        loop {
            let entry = c.lw(at(begin, (index as u32).wrapping_shl(2)));
            index = sx((index as u32).wrapping_add(1));
            let name = c.lw(entry as u32);
            let extension = c.lw(at(entry, 4));
            // The line is built with strcpy/strcat: size its buffer from the pieces.
            let bytes = cstr_len(c, name as u32)
                + cstr_len(c, RMP_SEPARATOR as u32)
                + cstr_len(c, extension as u32)
                + 1;
            lend(c, bytes.max(0x100), |c, line| -> Flow {
                bridge(c, STR_CPY, &[sx(line), name])?;
                bridge(c, STR_CAT, &[sx(line), RMP_SEPARATOR])?;
                let extension = read(c, entry, 4);
                bridge(c, STR_CAT, &[sx(line), extension])?;
                bridge(c, UI_SCROLL_SET_STRING, &[list, sx(line)])?;
                Ok(())
            })?;
            let end = read(c, this, rmp::END);
            let first = read(c, this, rmp::BEGIN);
            if index < vector_count(end, first) {
                begin = read(c, this, rmp::BEGIN);
                continue;
            }
            break;
        }
    }
    let flag = read(c, this, rmp::SCROLL_FLAG);
    bridge(
        c,
        UI_SCROLL_TRIM_AND_SCROLL,
        &[list, 0x28, 8, line_count, top, selected, flag, 0],
    )?;
    write(c, this, rmp::SCROLL_FLAG, 0);
    Ok(())
}

// --- cFEStateChallengePopup ---------------------------------------------------------------

mod chal {
    pub const VTABLE: u64 = 0x0046_8e38;
    /// Waiting-for-challenge flag.
    pub const WAITING: u32 = 0x6d0;
    /// First-open flag (the menu selection is only reset the first time).
    pub const FIRST_OPEN: u32 = 0x6d4;
    /// The preset table entry (`0x441268`...): four option words.
    pub const PRESET: u32 = 0x6d8;
    pub const AI_LIST: u32 = 0x6dc;
    pub const NUM_AI_LIST: u32 = 0x6e0;
    pub const OPTION_B_LIST: u32 = 0x6e4;
    pub const OPTION_A_LIST: u32 = 0x6e8;
    pub const OPTION_C_LIST: u32 = 0x6ec;
    /// `cUIObject` slot 0x40: the "static" (disabled) setter.
    pub const SET_STATIC_SLOT: u32 = 0x40;
    /// `cUIState` slot 0x100 (the presence publisher), 0x108 (child event).
    pub const PUBLISH_SLOT: u32 = 0x100;
    pub const CHILD_EVENT_SLOT: u32 = 0x108;
    /// A `BENewRaceInterface`'s own vtable word and its slot 8 ("commit").
    pub const INTERFACE_TABLE: u32 = 0xc;
    pub const COMMIT_SLOT: u32 = 8;
}

/// `D_004A1D98`/`D_004A1D9C`: the selected AI count (kept as bytes and words by different readers).
const GP_AI_COUNT: i32 = 0x1d9c;
const GP_CHALLENGE_FLAG: i32 = 0x1d98;
const GP_SESSION_FLAG: i32 = -0x1f38;
/// `D_00535C08` and `D_00535C12`: the new-race event type/mode bytes.
const NEW_RACE_EVENT_TYPE: u32 = 0x0053_5c08;
const NEW_RACE_MODE: u32 = 0x0053_5c12;
/// `D_00534B30 + 4`: the "AI on" selection; the same word is the "locked" setting flag.
const RACE_SETTING_AI: u32 = 0x0053_4b34;
/// `D_005308B8`: the race option bits (word at `+0x18`); `D_005308D0` the saved copy.
const RACE_OPTIONS: u32 = 0x0053_08b8;
const RACE_OPTIONS_BITS: u32 = 0x18;
const RACE_OPTIONS_SAVED: u32 = 0x0053_08d0;
/// The mode table `0x463xxx` of preset option strings, indexed by the race mode byte.
const CHALLENGE_MODE_PRESETS: [u32; 6] = [
    0x0044_1268,
    0x0044_1278,
    0x0044_1298,
    0x0044_1288,
    0x0044_12b8,
    0x0044_12a8,
];
const MENU_CHALLENGE_STATE_TAG: u64 = 0x0046_0c38;
const ONLINE_CHARACTER_SELECT_TAG: u64 = 0x0046_1c60;
const EMPTY_TEXT_LITERAL: u64 = 0x004a_1390;

const CHAL_APPLY_SETTINGS: u32 = 0x001a_e680;
const CHAL_SET_SETTINGS_LOCKED: u32 = 0x001a_ec60;
const CHAL_INIT_SETTING_LISTS: u32 = 0x001a_f098;
const CHAL_UPDATE_INFORM_ARROWS: u32 = 0x001a_f208;
const CHAL_SHOW_WAITING: u32 = 0x001a_f568;
const CHAL_SHOW_SET_OPTIONS: u32 = 0x001a_f688;
const CHAL_FILL_CHALLENGE_TEXT: u32 = 0x001a_f728;

/// The preset table the mode byte picks (a jump table in the old body; unsigned compare, so a
/// negative byte falls to the default).
fn challenge_preset(mode: u64) -> u32 {
    if mode < 6 {
        CHALLENGE_MODE_PRESETS[mode as usize]
    } else {
        CHALLENGE_MODE_PRESETS[0]
    }
}

/// The race-interface "commit" virtual (`iface->v01()`).
fn commit_interface(c: &mut Cpu, interface: u64) -> Result<u64, Unwound> {
    call_method(c, interface, chal::INTERFACE_TABLE, chal::COMMIT_SLOT, &[])
}

/// `BELibrary_GetInterface(BELibrary_GetInstance(), 0)`: the new-race interface.
fn new_race_interface(c: &mut Cpu) -> Result<u64, Unwound> {
    let library = bridge(c, BE_GET_INSTANCE, &[])?;
    bridge(c, BE_GET_INTERFACE, &[library, 0])
}

/// `new_race_interface` where the old body left `a0` holding a value it had built earlier (a mask
/// or a constant): `GetInstance` takes no argument, but the register is live.
fn new_race_interface_a0(c: &mut Cpu, a0: u64) -> Result<u64, Unwound> {
    let library = bridge(c, BE_GET_INSTANCE, &[a0])?;
    bridge(c, BE_GET_INTERFACE, &[library, 0])
}

/// The interface of kind 7 (race settings) of the application's backend library.
fn race_settings_interface(c: &mut Cpu) -> Result<u64, Unwound> {
    let app = c.lw(global(c, APP));
    let library = read(c, app, 0x78);
    bridge(c, BE_GET_INTERFACE, &[library, 7])
}

/// `StrHash(literal)` then `UIScreen_FindObject(this->screen, hash)`.
fn find_object(c: &mut Cpu, this: u64, name: u64) -> Result<u64, Unwound> {
    let hash = bridge(c, STR_HASH, &[name])?;
    let screen = read(c, this, state::SCREEN);
    bridge(c, UI_FIND_OBJECT, &[screen, hash])
}

/// `find_object` where `a1` still held a value the old body loaded in a branch delay slot.
fn find_object_a1(c: &mut Cpu, this: u64, name: u64, a1: Option<u64>) -> Result<u64, Unwound> {
    let hash = match a1 {
        Some(a1) => bridge(c, STR_HASH, &[name, a1])?,
        None => bridge(c, STR_HASH, &[name])?,
    };
    let screen = read(c, this, state::SCREEN);
    bridge(c, UI_FIND_OBJECT, &[screen, hash])
}

/// The word of a list box's selected value, as a Rust bool-ish 64-bit value.
fn selected_value(c: &mut Cpu, list: u64) -> Result<u64, Unwound> {
    bridge(c, UI_LIST_GET_SELECTED_VALUE, &[list])
}

/// Replace the bits `1 << shift` of the race option word by the low bit of `value`.
fn set_option_bit(c: &mut Cpu, shift: u32, value: u64) {
    let word = c.lw(at(RACE_OPTIONS as u64, RACE_OPTIONS_BITS)) as u32;
    let word = (word & !(1u32 << shift)) | (((value as u32) & 1) << shift);
    c.sw(at(RACE_OPTIONS as u64, RACE_OPTIONS_BITS), u64::from(word));
}

/// `cFEStateChallengePopup::cFEStateChallengePopup(this, a1, a2)`.
pub fn chal_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Result<u64, Unwound> {
    bridge(c, NET_STATE_CTOR, &[this, a1, a2])?;
    write(c, this, chal::PRESET, u64::from(CHALLENGE_MODE_PRESETS[0]));
    write(c, this, state::ID, 0x3f);
    write(c, this, state::VTABLE, chal::VTABLE);
    write(c, this, chal::WAITING, 0);
    write(c, this, chal::AI_LIST, 0);
    c.sw(global(c, GP_CHALLENGE_FLAG), 0);
    let interface = new_race_interface_a0(c, 0x3f)?;
    c.sw(global(c, GP_SESSION_FLAG), 1);
    c.sw(NEW_RACE_EVENT_TYPE, 0);
    bridge(c, BE_NEW_RACE_SET_EVENT_TYPE, &[interface, 0])?;
    bridge(c, BE_NEW_RACE_SET_EVENT, &[interface, 0])?;
    commit_interface(c, interface)?;
    write(c, this, chal::FIRST_OPEN, 1);
    Ok(this)
}

/// `Init(this)`: the screen, the interface defaults and the challenge text.
pub fn chal_init(c: &mut Cpu, this: u64) -> Flow {
    call_method(c, this, state::VTABLE, chal::PUBLISH_SLOT, &[])?;
    let engine = read(c, this, state::ENGINE);
    let hash = bridge(c, STR_HASH, &[0x0046_30c8])?;
    let screen = bridge(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    write(c, this, state::SCREEN, screen);
    if screen != 0 {
        bridge(c, UI_START_THREAD, &[screen, 0, 0])?;
        let interface = new_race_interface(c)?;
        let ai = c.lw(global(c, GP_AI_COUNT));
        bridge(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, &[interface, ai])?;
        commit_interface(c, interface)?;
        let screen = read(c, this, state::SCREEN);
        bridge(c, CHAL_FILL_CHALLENGE_TEXT, &[this, interface, screen])?;
        bridge(c, CHAL_SHOW_SET_OPTIONS, &[this])?;
        let lobby = c.lw(global(c, LOBBY_MANAGER));
        let user = read(c, lobby, 0x98);
        bridge(c, LOBBY_LOOKUP_USER, &[lobby, user])?;
        let screen = read(c, this, state::SCREEN);
        bridge(c, NET_FE_CLEAR_PLAYER_STATS, &[screen])?;
        if read(c, this, chal::FIRST_OPEN) != 0 {
            write(c, this, chal::FIRST_OPEN, 0);
        } else {
            let menu = find_object(c, this, 0x0046_30e0)?;
            bridge(c, UI_MENU_SET_SELECTION, &[menu, 6])?;
        }
    }
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    if c.lw(at(lobby, 0)) == 0 {
        bridge(c, NET_STATE_SHOW_DISCONNECTED_POPUP, &[this])?;
    }
    Ok(())
}

pub fn chal_transition_in(c: &mut Cpu, this: u64) -> Result<u32, Unwound> {
    call_method_target_lane(c, this, state::VTABLE, chal::PUBLISH_SLOT, &[], 1)?;
    Ok(1)
}

/// `OnActivate(this, a1)`: refresh the setting lists from the saved race settings.
pub fn chal_on_activate(c: &mut Cpu, this: u64, a1: u64) -> Flow {
    bridge(c, NET_STATE_ON_ACTIVATE, &[this, a1])?;
    race_settings_interface(c)?;
    let list = read(c, this, chal::AI_LIST);
    let ai = c.lw(RACE_SETTING_AI);
    bridge(c, UI_LIST_SET_SELECTION, &[list, ai ^ 1])?;
    new_race_interface(c)?;
    let mode = c.lb(NEW_RACE_MODE);
    let preset = challenge_preset(mode);
    write(c, this, chal::PRESET, u64::from(preset));
    let ai = c.lw(RACE_SETTING_AI);
    bridge(c, CHAL_INIT_SETTING_LISTS, &[this, ai])?;
    let waiting = read(c, this, chal::WAITING);
    bridge(c, CHAL_SET_SETTINGS_LOCKED, &[this, waiting])?;
    Ok(())
}

pub fn chal_update(c: &mut Cpu, this: u64) -> Flow {
    bridge(c, NET_STATE_UPDATE, &[this])?;
    Ok(())
}

/// `OnWidgetNotify(this, widget, key)`: keys 8 and 9 answer 0x100, everything else 0x101.
pub fn chal_on_widget_notify(key: u64) -> u32 {
    if (8..10).contains(&key) { 0x100 } else { 0x101 }
}

/// `OnWidgetCreated(this, widget)`: wire each named widget to its role.
pub fn chal_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    const CHAIN: [u64; 16] = [
        0x0046_1520,
        0x0046_3108,
        0x0046_3118,
        0x0046_3130,
        0x0046_3140,
        0x0046_3168,
        0x0046_3190,
        0x0046_31b8,
        0x0046_31c8,
        0x0046_31e8,
        0x0046_31f8,
        0x0046_3210,
        0x0046_3238,
        0x0046_3248,
        0x0046_3260,
        0x0046_30e0,
    ];
    const ID_TEXT: u32 = 0x18;
    const SLOT_SET_ENABLED: u32 = 0xc8;
    const SLOT_LIST_SHOW: u32 = 0xc0;
    let visible =
        |c: &mut Cpu| call_method(c, widget, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1]);
    let set_text_id = |c: &mut Cpu, name: u64| -> Result<u64, Unwound> {
        let hash = bridge(c, STR_HASH, &[name])?;
        bridge(c, UI_TEXT_SET_TEXT_ID, &[widget, hash])
    };
    let add_id = |c: &mut Cpu, name: u64, value: u64| -> Result<u64, Unwound> {
        let hash = bridge(c, STR_HASH, &[name])?;
        bridge(c, UI_LIST_ADD_ITEM_STR_ID, &[widget, hash, value])
    };
    let list_ready = |c: &mut Cpu| -> Result<u64, Unwound> {
        visible(c)?;
        call_method(c, widget, widget::VTABLE, SLOT_LIST_SHOW, &[1])
    };
    for (index, literal) in CHAIN.into_iter().enumerate() {
        let identity = read(c, widget, 0x38);
        let hash = bridge(c, STR_HASH, &[literal])?;
        if identity != hash {
            continue;
        }
        match index {
            0 | 2 | 7 => {
                visible(c)?;
            }
            1 => {
                let lobby = c.lw(global(c, LOBBY_MANAGER));
                let user = read(c, lobby, 0x98);
                bridge(c, UI_TEXT_SET_STRING, &[widget, user])?;
                visible(c)?;
            }
            3 => {
                write(c, widget, ID_TEXT, 7);
                call_method(c, widget, widget::VTABLE, SLOT_SET_ENABLED, &[1])?;
            }
            4 => {
                set_text_id(c, 0x0046_3150)?;
                visible(c)?;
            }
            5 => {
                set_text_id(c, 0x0046_3178)?;
                visible(c)?;
            }
            6 => {
                set_text_id(c, 0x0046_31a0)?;
                visible(c)?;
            }
            8 => {
                set_text_id(c, 0x0046_31d8)?;
                write(c, widget, ID_TEXT, 9);
                call_method(c, widget, widget::VTABLE, SLOT_SET_ENABLED, &[1])?;
                visible(c)?;
                call_method(c, widget, widget::VTABLE, SLOT_SET_ENABLED, &[1])?;
            }
            9 => {
                set_text_id(c, 0x0046_2c88)?;
                write(c, widget, ID_TEXT, 10);
                visible(c)?;
            }
            10 => {
                add_id(c, 0x0045_dcc8, 1)?;
                add_id(c, 0x0045_fcd8, 0)?;
                list_ready(c)?;
                write(c, this, chal::AI_LIST, widget);
            }
            11 => {
                add_id(c, 0x0046_3228, 0)?;
                for (text, value) in [
                    (0x004a_14f8u64, 1u64),
                    (0x004a_1500, 2),
                    (0x004a_1508, 3),
                    (0x004a_1510, 4),
                ] {
                    bridge(c, UI_LIST_ADD_ITEM_ASCII, &[widget, text, value])?;
                }
                list_ready(c)?;
                write(c, this, chal::NUM_AI_LIST, widget);
                let ai = c.lbu(global(c, GP_AI_COUNT));
                bridge(c, UI_LIST_SET_SELECTION, &[widget, ai])?;
            }
            12..=14 => {
                add_id(c, 0x0045_dcc8, 0)?;
                add_id(c, 0x0045_fcd8, 1)?;
                list_ready(c)?;
                let field = [
                    chal::OPTION_B_LIST,
                    chal::OPTION_A_LIST,
                    chal::OPTION_C_LIST,
                ][index - 12];
                write(c, this, field, widget);
            }
            _ => {
                let flags = read(c, widget, widget::FLAGS) | 0x80;
                write(c, widget, widget::FLAGS, flags);
            }
        }
        return Ok(());
    }
    Ok(())
}

/// `ApplySettings(this)`: commit the list selections into the race settings.
pub fn chal_apply_settings(c: &mut Cpu, this: u64) -> Flow {
    if read(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let interface = race_settings_interface(c)?;
    let list = read(c, this, chal::AI_LIST);
    let value = selected_value(c, list)?;
    c.sw(RACE_SETTING_AI, u64::from(0 < value));
    commit_interface(c, interface)?;
    let list = read(c, this, chal::OPTION_A_LIST);
    let value = selected_value(c, list)?;
    set_option_bit(c, 6, value);
    let list = read(c, this, chal::OPTION_B_LIST);
    let value = selected_value(c, list)?;
    set_option_bit(c, 8, value);
    let list = read(c, this, chal::OPTION_C_LIST);
    let value = selected_value(c, list)?;
    set_option_bit(c, 7, value);
    let interface = new_race_interface_a0(c, 0xffff_ffff_ffff_ff7f)?;
    let list = read(c, this, chal::NUM_AI_LIST);
    let count = selected_value(c, list)?;
    bridge(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, &[interface, count])?;
    commit_interface(c, interface)?;
    Ok(())
}

/// `OnWidgetAction(this, widget, action)`.
pub fn chal_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    if ((action as u32).wrapping_sub(1)) >= 9 {
        bridge(c, NET_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
        return Ok(());
    }
    match action as u32 {
        1 => {
            bridge(c, CHAL_UPDATE_INFORM_ARROWS, &[this, widget, 1])?;
        }
        2 => {
            bridge(c, CHAL_UPDATE_INFORM_ARROWS, &[this, widget, 0])?;
        }
        5 => {
            let id = read(c, widget, 0x18);
            match id {
                9 => {
                    if read(c, this, chal::WAITING) == 0 {
                        chal_send_challenge(c, this, widget)?;
                    }
                }
                7 => {
                    bridge(c, CHAL_APPLY_SETTINGS, &[this])?;
                    c.sw(global(c, -0xb4c), 1);
                    c.sw(global(c, -0xb5c), 0);
                    c.sw(global(c, -0xb58), 0);
                    let state_object =
                        bridge(c, ALLOC_NAMED, &[0x33c, MENU_CHALLENGE_STATE_TAG, 0x100, 0])?;
                    let engine = read(c, this, state::ENGINE);
                    let state_object = bridge(c, EVENT_SELECT_CTOR, &[state_object, engine, 1])?;
                    let flags = read(c, state_object, 0x1c);
                    let flags = (flags as u32 & 0xffff_c0ff) | 0x100;
                    write(c, state_object, 0x1c, u64::from(flags));
                    let engine = read(c, this, state::ENGINE);
                    bridge(
                        c,
                        UI_SWITCH_STATE_IMMEDIATE,
                        &[offset(engine, 0x18), state_object, 0, 0],
                    )?;
                }
                10 => {
                    let waiting = read(c, this, chal::WAITING) != 0;
                    if waiting {
                        let lobby = c.lw(global(c, LOBBY_MANAGER));
                        bridge(c, LOBBY_CANCEL_CHALLENGE, &[lobby, 0, 1])?;
                    }
                    let engine = read(c, this, state::ENGINE);
                    if waiting {
                        bridge(c, UI_CLOSE_UNPINNED_POPUPS, &[offset(engine, 0x18)])?;
                    } else {
                        // `a1 = 0` was loaded before the skipped cancel call.
                        bridge(c, UI_CLOSE_UNPINNED_POPUPS, &[offset(engine, 0x18), 0])?;
                    }
                }
                _ => {}
            }
        }
        6 => {
            let lobby = c.lw(global(c, LOBBY_MANAGER));
            let waiting = read(c, this, chal::WAITING);
            bridge(c, LOBBY_CANCEL_CHALLENGE, &[lobby, 0, waiting])?;
            let engine = read(c, this, state::ENGINE);
            bridge(c, UI_CLOSE_UNPINNED_POPUPS, &[offset(engine, 0x18)])?;
        }
        9 => chal_setting_changed(c, this, widget)?,
        // 7: nothing; 3, 4 and 8 fall to the base handler.
        7 => {}
        _ => {
            bridge(c, NET_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
        }
    }
    Ok(())
}

/// Accepting the popup with the "challenge" button: send the challenge with the chosen settings.
fn chal_send_challenge(c: &mut Cpu, this: u64, _widget: u64) -> Flow {
    bridge(c, CHAL_APPLY_SETTINGS, &[this])?;
    bridge(c, CHAL_SHOW_WAITING, &[this])?;
    let interface = race_settings_interface(c)?;
    let list = read(c, this, chal::AI_LIST);
    let value = selected_value(c, list)?;
    c.sw(RACE_SETTING_AI, u64::from(0 < value));
    commit_interface(c, interface)?;
    let list = read(c, this, chal::AI_LIST);
    let ai_on = selected_value(c, list)?;
    if ai_on != 0 {
        let bits = c.lw(at(RACE_OPTIONS as u64, RACE_OPTIONS_BITS)) as u32 | 0x1c0;
        c.sw(at(RACE_OPTIONS as u64, RACE_OPTIONS_BITS), u64::from(bits));
        let interface = new_race_interface(c)?;
        bridge(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, &[interface, 0])?;
        commit_interface(c, interface)?;
    } else {
        let list = read(c, this, chal::OPTION_A_LIST);
        let value = selected_value(c, list)?;
        set_option_bit(c, 6, value);
        let list = read(c, this, chal::OPTION_B_LIST);
        let value = selected_value(c, list)?;
        set_option_bit(c, 8, value);
        let list = read(c, this, chal::OPTION_C_LIST);
        let value = selected_value(c, list)?;
        set_option_bit(c, 7, value);
        let interface = new_race_interface_a0(c, 0xffff_ffff_ffff_ff7f)?;
        let list = read(c, this, chal::NUM_AI_LIST);
        let count = selected_value(c, list)?;
        bridge(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, &[interface, count])?;
        commit_interface(c, interface)?;
    }
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    let user = read(c, lobby, 0x98);
    let flags = c.lb(at(this, 0x14));
    bridge(c, LOBBY_SEND_CHALLENGE, &[lobby, user, flags])?;
    Ok(())
}

/// A setting widget changed (action 9): store its selection.
fn chal_setting_changed(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let ai_list = read(c, this, chal::AI_LIST);
    if widget == ai_list {
        let interface = race_settings_interface(c)?;
        let list = read(c, this, chal::AI_LIST);
        let value = selected_value(c, list)?;
        c.sw(RACE_SETTING_AI, u64::from(0 < value));
        commit_interface(c, interface)?;
        let list = read(c, this, chal::AI_LIST);
        let value = selected_value(c, list)?;
        bridge(c, CHAL_INIT_SETTING_LISTS, &[this, u64::from(0 < value)])?;
        let waiting = read(c, this, chal::WAITING);
        bridge(c, CHAL_SET_SETTINGS_LOCKED, &[this, waiting])?;
        return Ok(());
    }
    if widget == read(c, this, chal::OPTION_A_LIST) {
        let value = selected_value(c, widget)?;
        set_option_bit(c, 6, value);
        return Ok(());
    }
    if widget == read(c, this, chal::OPTION_B_LIST) {
        let value = selected_value(c, widget)?;
        set_option_bit(c, 8, value);
        return Ok(());
    }
    if widget == read(c, this, chal::OPTION_C_LIST) {
        let value = selected_value(c, widget)?;
        set_option_bit(c, 7, value);
        return Ok(());
    }
    if widget == read(c, this, chal::NUM_AI_LIST) {
        // `a0` still holds the jump-table entry the action dispatch loaded (case 9).
        let interface = new_race_interface_a0(c, 0x001a_ea50)?;
        let list = read(c, this, chal::NUM_AI_LIST);
        let count = selected_value(c, list)?;
        bridge(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, &[interface, count])?;
        let list = read(c, this, chal::NUM_AI_LIST);
        let count = selected_value(c, list)?;
        c.sw(global(c, GP_AI_COUNT), count);
        commit_interface(c, interface)?;
    }
    Ok(())
}

/// `v32`: publish "challenge" presence (the lobby user's name rides in `a3`).
pub fn chal_v32(c: &mut Cpu) -> Flow {
    buddy_session(c)?;
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    let manager = c.lw(global(c, BUDDY_MANAGER));
    let user = read(c, lobby, 0x98);
    bridge(c, BUDDY_SET_PRESENCE, &[manager, 1, 7, user, 0, 0])?;
    Ok(())
}

/// `SetSettingsLocked(this, on)`: lock or unlock every setting widget and its list box.
pub fn chal_set_settings_locked(c: &mut Cpu, this: u64, on: u64) -> Flow {
    if read(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    race_settings_interface(c)?;
    let locked = c.lw(RACE_SETTING_AI);
    // (hash literal, list-box field, preset word offset, list-first order)
    const SECTIONS: [(u64, u32, u32, bool); 4] = [
        (0x0046_32b8, chal::NUM_AI_LIST, 0, true),
        (0x0046_32d0, chal::OPTION_B_LIST, 4, false),
        (0x0046_32e0, chal::OPTION_A_LIST, 0xc, false),
        (0x0046_32f0, chal::OPTION_C_LIST, 8, false),
    ];
    // `a1 = on` is loaded in the delay slot after every lookup, so a missing widget leaves it live
    // for the next lookup's hash call.
    let widget = find_object_a1(c, this, 0x0046_32a8, None)?;
    let mut carried = None;
    if widget != 0 {
        set_static(c, widget, on)?;
    } else {
        carried = Some(on);
    }
    for (name, field, preset_word, list_first) in SECTIONS {
        let widget = find_object_a1(c, this, name, carried)?;
        carried = None;
        if widget == 0 {
            carried = Some(on);
            continue;
        }
        if list_first {
            let list = read(c, this, field);
            set_static_listed(c, list, on)?;
            set_static(c, widget, on)?;
        } else {
            set_static(c, widget, on)?;
            let list = read(c, this, field);
            set_static_listed(c, list, on)?;
        }
        if on == 0 {
            if list_first {
                let flag = preset_flag(c, this, preset_word, locked);
                set_static_flagged(c, widget, flag)?;
                let list = read(c, this, field);
                let flag = preset_flag(c, this, preset_word, locked);
                set_static_flagged(c, list, flag)?;
            } else {
                let list = read(c, this, field);
                let flag = preset_flag(c, this, preset_word, locked);
                set_static_flagged(c, list, flag)?;
                let flag = preset_flag(c, this, preset_word, locked);
                set_static_flagged(c, widget, flag)?;
            }
        }
    }
    let widget = find_object_a1(c, this, 0x0046_3130, carried)?;
    if widget != 0 {
        set_static(c, widget, on)?;
    }
    let list = read(c, this, chal::AI_LIST);
    set_static_listed(c, list, on)?;
    Ok(())
}

/// The flagged `setStatic` of a locked setting: the old call has `a1 = a3 = flag` and `a2` holding
/// the address of the function slot it loaded the target from.
fn set_static_flagged(c: &mut Cpu, object: u64, flag: u64) -> Flow {
    let table = read(c, object, widget::VTABLE) as u32;
    let delta = c.lh(table.wrapping_add(chal::SET_STATIC_SLOT));
    let slot_address = table.wrapping_add(chal::SET_STATIC_SLOT + SLOT_FN);
    let target = c.lw(slot_address) as u32;
    bridge(
        c,
        target,
        &[offset(object, delta as u32), flag, sx(slot_address), flag],
    )?;
    Ok(())
}

fn set_static(c: &mut Cpu, object: u64, value: u64) -> Flow {
    call_method(c, object, widget::VTABLE, chal::SET_STATIC_SLOT, &[value])?;
    Ok(())
}

/// `set_static` on a list box the old body held in a2 (the receiver is `a2 + delta`).
fn set_static_listed(c: &mut Cpu, object: u64, value: u64) -> Flow {
    call_method(
        c,
        object,
        widget::VTABLE,
        chal::SET_STATIC_SLOT,
        &[value, object],
    )?;
    Ok(())
}

/// `1` when the preset word is clear or the settings are locked (the widget is then disabled).
fn preset_flag(c: &mut Cpu, this: u64, word: u32, locked: u64) -> u64 {
    let preset = read(c, this, chal::PRESET);
    let value = read(c, preset, word);
    u64::from(value == 0 || locked != 0)
}

/// `InitSettingLists(this, all)`.
pub fn chal_init_setting_lists(c: &mut Cpu, this: u64, all: u64) -> Flow {
    let interface = new_race_interface(c)?;
    if all != 0 {
        for field in [
            chal::OPTION_B_LIST,
            chal::OPTION_A_LIST,
            chal::OPTION_C_LIST,
        ] {
            let list = read(c, this, field);
            bridge(c, UI_LIST_SET_SELECTION, &[list, 1])?;
        }
        let list = read(c, this, chal::NUM_AI_LIST);
        bridge(c, UI_LIST_SET_SELECTION, &[list, 0])?;
        return Ok(());
    }
    for (field, preset_word, shift) in [
        (chal::OPTION_B_LIST, 4u32, 8u32),
        (chal::OPTION_A_LIST, 0xc, 6),
        (chal::OPTION_C_LIST, 8, 7),
    ] {
        let preset = read(c, this, chal::PRESET);
        let enabled = read(c, preset, preset_word);
        let list = read(c, this, field);
        let selection = if enabled != 0 {
            let saved = c.lw(RACE_OPTIONS_SAVED);
            sx(((saved as u32) as i32 >> shift) as u32) & 1
        } else {
            1
        };
        bridge(c, UI_LIST_SET_SELECTION, &[list, selection])?;
    }
    let mode = c.lb(NEW_RACE_MODE);
    if mode != 0 {
        bridge(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, &[interface, 0])?;
        commit_interface(c, interface)?;
        let list = read(c, this, chal::NUM_AI_LIST);
        bridge(c, UI_LIST_SET_SELECTION, &[list, 0])?;
    } else {
        let list = read(c, this, chal::NUM_AI_LIST);
        let ai = c.lbu(global(c, GP_AI_COUNT));
        bridge(c, UI_LIST_SET_SELECTION, &[list, ai])?;
    }
    Ok(())
}

/// `UpdateInformArrows(this, item, on)`: show or hide the arrow pair of the list `item` is.
pub fn chal_update_inform_arrows(c: &mut Cpu, this: u64, item: u64, on: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    const GROUPS: [(u64, u64, u64); 5] = [
        (0x0046_31f8, 0x0046_3300, 0x0046_3310),
        (0x0046_3210, 0x0046_3320, 0x0046_3330),
        (0x0046_3238, 0x0046_3340, 0x0046_3350),
        (0x0046_3248, 0x0046_3360, 0x0046_3370),
        (0x0046_3260, 0x0046_3380, 0x0046_3390),
    ];
    let mut first = 0u64;
    let mut second = 0u64;
    for (list, up, down) in GROUPS {
        let identity = read(c, item, 0x38);
        let hash = bridge(c, STR_HASH, &[list])?;
        if identity != hash {
            continue;
        }
        first = find_object(c, this, up)?;
        second = find_object(c, this, down)?;
        break;
    }
    if first != 0 {
        call_method(c, first, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[on])?;
    }
    if second != 0 {
        call_method(c, second, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[on])?;
    }
    Ok(())
}

/// `v33(this, child, event)`: popups close on events 0x0f and 0x14.
pub fn chal_v33(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if event == 0xf || event == 0x14 {
        let engine = read(c, this, state::ENGINE);
        bridge(c, UI_CLOSE_ALL_POPUPS, &[offset(engine, 0x18)])?;
    } else {
        bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
    }
    Ok(())
}

/// `OnChildEvent(this, child, event)`: the keyboard-style child (id 0x835) goes to `v33`.
pub fn chal_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    // The old body keeps the receiver in `a3` across both calls.
    if read(c, child, 0x18) == 0x835 {
        call_method(
            c,
            this,
            state::VTABLE,
            chal::CHILD_EVENT_SLOT,
            &[child, event, this],
        )?;
    } else {
        bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event, this])?;
    }
    Ok(())
}

/// `v31(this, event, data)`: net events.
pub fn chal_v31(c: &mut Cpu, this: u64, event: u64, data: u64) -> Result<u64, Unwound> {
    match (event as u32).wrapping_sub(0xe3) {
        0 => {
            let screen = read(c, this, state::SCREEN);
            bridge(c, NET_FE_SHOW_PLAYER_STATS, &[screen, data])?;
        }
        2 => {
            let screen = read(c, this, state::SCREEN);
            bridge(c, NET_FE_SHOW_PLAYER_CONN_QUALITY, &[screen, data])?;
        }
        0xa | 0xb | 0xd | 0xe | 0xf | 0x29 | 0x2f | 0x30 => {
            bridge(c, CHAL_SHOW_SET_OPTIONS, &[this])?;
            bridge(c, NET_STATE_SHOW_CHALLENGE_ERROR_POPUP, &[this, event])?;
        }
        0xc => {}
        0x10 => {
            let state_object = bridge(
                c,
                ALLOC_NAMED,
                &[0x6e4, ONLINE_CHARACTER_SELECT_TAG, 0x100, 0],
            )?;
            let engine = read(c, this, state::ENGINE);
            let state_object = bridge(c, ONLINE_CHARACTER_SELECT_CTOR, &[state_object, engine])?;
            bridge(c, NET_STATE_GOTO_NEXT_STATE, &[this, state_object])?;
        }
        0x2d => {
            bridge(c, NET_STATE_SHOW_WAIT_PLAYER_POPUP, &[this])?;
        }
        _ => return bridge(c, NET_STATE_HANDLE_NET_EVENT, &[this, event]),
    }
    Ok(0)
}

/// `ShowWaitingForChallenge(this)`: "waiting for <user>" caption and a locked settings page.
pub fn chal_show_waiting_for_challenge(c: &mut Cpu, this: u64) -> Flow {
    write(c, this, chal::WAITING, 1);
    let text = find_object(c, this, 0x0046_3468)?;
    let app = c.lw(global(c, APP));
    if text == 0 {
        return Ok(());
    }
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    let locale = read(c, app, 0x8c);
    let user = read(c, lobby, 0x98);
    let table = read(c, locale, 4) as u32;
    let delta = c.lh(table.wrapping_add(0x20));
    let receiver = offset(locale, delta as u32);
    let hash = bridge(c, STR_HASH, &[0x0046_3480])?;
    let target = c.lw(table.wrapping_add(0x24)) as u32;
    let format = bridge(c, target, &[receiver, hash])?;
    lend(c, 0x400, |c, buffer| -> Flow {
        bridge(c, USTR_SPRINTF, &[sx(buffer), format, user])?;
        bridge(c, UI_TEXT_SET_WIDE_STRING, &[text, sx(buffer)])?;
        Ok(())
    })?;
    let status = find_object(c, this, 0x0046_31c8)?;
    // The compiled call keeps the function pointer in a2.
    call_method_target_lane(c, status, widget::VTABLE, chal::SET_STATIC_SLOT, &[1], 2)?;
    let menu = find_object(c, this, 0x0046_30e0)?;
    bridge(c, UI_MENU_SET_SELECTION, &[menu, 7])?;
    bridge(c, CHAL_SET_SETTINGS_LOCKED, &[this, 1])?;
    Ok(())
}

/// `ShowSetOptions(this)`.
pub fn chal_show_set_options(c: &mut Cpu, this: u64) -> Flow {
    write(c, this, chal::WAITING, 0);
    let text = find_object(c, this, 0x0046_3468)?;
    if text != 0 {
        let hash = bridge(c, STR_HASH, &[0x0046_3498])?;
        bridge(c, UI_TEXT_SET_TEXT_ID, &[text, hash])?;
        let status = find_object(c, this, 0x0046_31c8)?;
        call_method_target_lane(c, status, widget::VTABLE, chal::SET_STATIC_SLOT, &[0], 2)?;
        bridge(c, CHAL_SET_SETTINGS_LOCKED, &[this, 0])?;
    }
    Ok(())
}

/// `FillChallengeText(this, race, screen)`: the peak, event and track captions.
pub fn chal_fill_challenge_text(c: &mut Cpu, this: u64, race: u64, screen: u64) -> Flow {
    if screen == 0 {
        return Ok(());
    }
    let find = |c: &mut Cpu, name: u64, a1: Option<u64>| -> Result<u64, Unwound> {
        let hash = match a1 {
            Some(a1) => bridge(c, STR_HASH, &[name, a1])?,
            None => bridge(c, STR_HASH, &[name])?,
        };
        bridge(c, UI_FIND_OBJECT, &[screen, hash])
    };
    let caption = find(c, 0x0046_34b8, None)?;
    // A peak that is none of 0/1/2 skips the string call with `a1 = 0x4a0000` still loaded.
    let mut carried = None;
    if race == 0 {
        bridge(c, UI_TEXT_SET_STRING, &[caption, EMPTY_TEXT_LITERAL])?;
    } else {
        let peak = bridge(c, BE_NEW_RACE_GET_TRACK_PEAK, &[race])?;
        let text = match peak {
            0 => Some(0x004a_14f8u64),
            1 => Some(0x004a_1500),
            2 => Some(0x004a_1508),
            _ => None,
        };
        if let Some(text) = text {
            bridge(c, UI_TEXT_SET_STRING, &[caption, text])?;
        } else {
            carried = Some(0x004a_0000);
        }
    }
    let caption = find(c, 0x0046_34c8, carried)?;
    if race == 0 {
        bridge(c, UI_TEXT_SET_STRING, &[caption, EMPTY_TEXT_LITERAL])?;
    } else {
        if c.lb(NEW_RACE_MODE) != 0 {
            let interface = new_race_interface(c)?;
            bridge(c, BE_NEW_RACE_SET_NUM_AI_RIDERS, &[interface, 0])?;
            commit_interface(c, interface)?;
            let list = read(c, this, chal::NUM_AI_LIST);
            bridge(c, UI_LIST_SET_SELECTION, &[list, 0])?;
            let list = read(c, this, chal::NUM_AI_LIST);
            set_static_listed(c, list, 1)?;
        }
        let name = bridge(c, BE_NEW_RACE_GET_EVENT_NAME, &[race])?;
        bridge(c, UI_TEXT_SET_STRING, &[caption, name])?;
    }
    let caption = find(c, 0x0046_34d8, None)?;
    if race == 0 {
        bridge(c, UI_TEXT_SET_STRING, &[caption, EMPTY_TEXT_LITERAL])?;
    } else {
        let name = bridge(c, BE_NEW_RACE_GET_TRACK_NAME, &[race])?;
        bridge(c, UI_TEXT_SET_STRING, &[caption, name])?;
    }
    Ok(())
}

// --- cFEStateCreateStep2 ------------------------------------------------------------------

mod cs2 {
    pub const VTABLE: u64 = 0x0046_85b0;
    /// The account record (`lobby + 0x260`) being filled in.
    pub const ACCOUNT: u32 = 0x6d0;
    /// Set once `Init` has run (the widget actions are ignored before).
    pub const READY: u32 = 0x6d4;
    /// The age-popup answer flag.
    pub const CREATED_FLAG: u32 = 0x6d8;
    pub const SPARE: u32 = 0x6dc;
    pub const ANIMATION: u32 = 0x6a8;
    /// Account record fields.
    pub const ACCOUNT_STRING: u32 = 0x10;
    pub const ACCOUNT_MONTH: u32 = 0x28;
    pub const ACCOUNT_DAY: u32 = 0x2c;
    pub const ACCOUNT_YEAR: u32 = 0x30;
    pub const ACCOUNT_GENDER: u32 = 0x34;
    pub const ACCOUNT_LEGAL: u32 = 0x40;
    /// The popup object's configuration block.
    pub const POPUP_COUNT: u32 = 0xbc;
    pub const POPUP_TITLE_KIND: u32 = 0xc0;
    pub const POPUP_TITLE_ID: u32 = 0xc4;
    pub const POPUP_CLEAR: u32 = 0x164;
    pub const POPUP_ANSWER_ID: u32 = 0x150;
}

const CS2_SET_MONTH: u32 = 0x001b_b2d0;
const CS2_SET_DAY: u32 = 0x001b_b340;
const CS2_SET_YEAR: u32 = 0x001b_b3b0;
const CS2_SET_GENDER: u32 = 0x001b_b440;
const CS2_SET_LEGAL: u32 = 0x001b_b4b0;
const CS2_FILL_GENDER_LIST: u32 = 0x001b_b520;
const CS2_FILL_MONTH_LIST: u32 = 0x001b_b5d0;
const CS2_FILL_YEAR_LIST: u32 = 0x001b_b798;
const CS2_FILL_DAY_LIST: u32 = 0x001b_b840;
const CS2_IS_LEAP_YEAR: u32 = 0x001b_b968;
const CS2_GET_DAYS_IN_MONTH: u32 = 0x001b_b9b0;
const CS2_SUBMIT_ACCOUNT: u32 = 0x001b_a9f8;
const CS2_ON_SUBMIT_RESULT: u32 = 0x001b_ac90;
const CS2_ON_ERROR_POPUP_EVENT: u32 = 0x001b_ade8;
const CS2_ON_CREATED_POPUP_EVENT: u32 = 0x001b_aed8;
const CS2_ON_AGE_POPUP_EVENT: u32 = 0x001b_b098;
const CS2_ON_PARENT_EMAIL_ENTERED: u32 = 0x001b_b0e8;
const CS2_ON_SAVE_ACCOUNT_ANSWER: u32 = 0x001b_b158;
const CS2_CHECK_AGE: u32 = 0x001b_bac8;
const CS2_VALIDATE_FIELDS: u32 = 0x001b_baa8;
const CS2_CHECK_LEGAL_ACCEPTED: u32 = 0x001b_bc40;

/// The widget names (`D_004A1BD8`...): month, day, year lists, gender and legal boxes.
const CS2_MONTH_NAME: u64 = 0x004a_1bd8;
const CS2_DAY_NAME: u64 = 0x004a_1be0;
const CS2_YEAR_NAME: u64 = 0x004a_1be8;
const CS2_GENDER_NAME: u64 = 0x0046_4a18;
const CS2_LEGAL_NAME: u64 = 0x0046_4a08;
/// `"%d"` (`D_004A12C0`).
const FORMAT_DECIMAL: u64 = 0x004a_12c0;
const CS2_CONFIRM_TEXT: u64 = 0x0046_1618;
const CS2_FIRST_YEAR: u64 = 0x7c1;

/// The confirmation popup the wizard shows: `count` options, title, option texts, optionally
/// clearing `+0x164`, then the answer event id.
fn show_confirm_popup(
    c: &mut Cpu,
    this: u64,
    count: u64,
    title: u64,
    options: &[u64],
    clear: bool,
    answer_id: u64,
) -> Flow {
    show_confirm_popup_with(c, &[this], count, title, options, clear, answer_id)
}

/// `show_confirm_popup` where the old body had more live argument lanes at the `GetPopup` call
/// (`popup_args[0]` is the state, the others a1..).
fn show_confirm_popup_with(
    c: &mut Cpu,
    popup_args: &[u64],
    count: u64,
    title: u64,
    options: &[u64],
    clear: bool,
    answer_id: u64,
) -> Flow {
    let this = popup_args[0];
    let popup = bridge(c, NET_STATE_GET_POPUP, popup_args)?;
    write(c, popup, cs2::POPUP_COUNT, count);
    let sub = offset(popup, cs2::POPUP_COUNT);
    let hash = bridge(c, STR_HASH, &[title])?;
    write(c, popup, cs2::POPUP_TITLE_KIND, 3);
    write(c, popup, cs2::POPUP_TITLE_ID, hash);
    for (index, &name) in options.iter().enumerate() {
        let hash = bridge(c, STR_HASH, &[name])?;
        bridge(
            c,
            POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID,
            &[sub, index as u64, hash],
        )?;
    }
    if clear {
        write(c, popup, cs2::POPUP_CLEAR, 0);
    }
    write(c, popup, cs2::POPUP_ANSWER_ID, answer_id);
    bridge(c, NET_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// The "save account failed" popup followed by the lobby login with the typed credentials.
fn show_login_failed_popup(c: &mut Cpu, this: u64) -> Flow {
    show_confirm_popup(c, this, 1, 0x0046_2c70, &[0x0046_2c88], false, 0x80e)?;
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    let account = read(c, this, cs2::ACCOUNT);
    let name = read(c, account, 0);
    bridge(c, BX_STRING_ASSIGN_CSTR, &[offset(lobby, 0x48), name])?;
    let account = read(c, this, cs2::ACCOUNT);
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    let password = read(c, account, 4);
    bridge(c, BX_STRING_ASSIGN_CSTR, &[offset(lobby, 0x4c), password])?;
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    bridge(c, LOBBY_LOGIN, &[lobby])?;
    Ok(())
}

pub fn cs2_ctor(c: &mut Cpu, this: u64, a1: u64) -> Result<u64, Unwound> {
    bridge(c, NET_STATE_CTOR, &[this, a1, 0])?;
    write(c, this, state::ID, 0x4e);
    write(c, this, state::VTABLE, cs2::VTABLE);
    write(c, this, cs2::ANIMATION, 0);
    Ok(this)
}

pub fn cs2_init(c: &mut Cpu, this: u64) -> Flow {
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    write(c, this, cs2::READY, 0);
    let engine = read(c, this, state::ENGINE);
    write(c, this, cs2::ACCOUNT, sx(at(lobby, 0x260)));
    let hash = bridge(c, STR_HASH, &[0x0046_49f8])?;
    let screen = bridge(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    write(c, this, state::SCREEN, screen);
    if screen != 0 {
        bridge(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    let account = read(c, this, cs2::ACCOUNT);
    write(c, account, 0x40, 0);
    write(c, this, cs2::SPARE, 0);
    for target in [
        CS2_SET_MONTH,
        CS2_SET_DAY,
        CS2_SET_YEAR,
        CS2_SET_GENDER,
        CS2_SET_LEGAL,
    ] {
        bridge(c, target, &[this])?;
    }
    bridge(c, NET_STATE_INIT, &[this])?;
    write(c, this, cs2::READY, 1);
    Ok(())
}

pub fn cs2_update(c: &mut Cpu, this: u64) -> Flow {
    bridge(c, NET_STATE_UPDATE, &[this])?;
    Ok(())
}

/// `OnWidgetCreated(this, box)`: fill the date and gender lists as their boxes appear.
pub fn cs2_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let matches = |c: &mut Cpu, name: u64| -> Result<bool, Unwound> {
        let identity = read(c, widget, 0x38);
        let hash = bridge(c, STR_HASH, &[name])?;
        Ok(identity == hash)
    };
    if matches(c, 0x0046_4a08)? {
        bridge(c, NET_STATE_FILL_YES_NO_LIST, &[this, widget, 0])?;
    } else if matches(c, CS2_MONTH_NAME)? {
        bridge(c, CS2_FILL_MONTH_LIST, &[this, widget, 1])?;
    } else if matches(c, CS2_DAY_NAME)? {
        bridge(c, CS2_FILL_DAY_LIST, &[this, widget, 1, CS2_FIRST_YEAR, 1])?;
    } else if matches(c, CS2_YEAR_NAME)? {
        bridge(c, CS2_FILL_YEAR_LIST, &[this, widget, CS2_FIRST_YEAR])?;
    } else if matches(c, CS2_GENDER_NAME)? {
        bridge(c, CS2_FILL_GENDER_LIST, &[this, widget, 1])?;
    }
    Ok(())
}

/// The day list for the account's current month/year/day, from the account record.
fn refill_days(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let account = read(c, this, cs2::ACCOUNT);
    let day = read(c, account, cs2::ACCOUNT_DAY);
    let month = read(c, account, cs2::ACCOUNT_MONTH);
    let year = read(c, account, cs2::ACCOUNT_YEAR);
    bridge(c, CS2_FILL_DAY_LIST, &[this, widget, month, year, day])?;
    Ok(())
}

pub fn cs2_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    match action {
        6 => {
            let p = bridge(c, ALLOC_NAMED, &[0x6f4, 0x0046_2ed0, 0, 0])?;
            let engine = read(c, this, state::ENGINE);
            let next = bridge(c, CREATE_STEP1_CTOR, &[p, engine, 1])?;
            bridge(c, NET_STATE_GOTO_NEXT_STATE, &[this, next])?;
        }
        5 => {
            let identity = read(c, widget, 0x38);
            let hash = bridge(c, STR_HASH, &[0x0046_4a28])?;
            if identity == hash && bridge(c, CS2_VALIDATE_FIELDS, &[this])? != 0 {
                bridge(c, CS2_SUBMIT_ACCOUNT, &[this, 1])?;
            }
        }
        8 => {
            let p = bridge(c, ALLOC_NAMED, &[0x6dc, 0x0046_4860, 0x100, 0])?;
            let engine = read(c, this, state::ENGINE);
            let next = bridge(c, ONLINE_AGREEMENT_CTOR, &[p, engine])?;
            write(c, next, 0x18, 0x16);
            bridge(c, NET_STATE_GOTO_NEXT_STATE, &[this, next])?;
        }
        9 => {
            if read(c, this, cs2::READY) == 0 {
                return Ok(());
            }
            // A missing day list leaves `a1 = v0 = 0` (loaded after the lookup) live for the next
            // check's hash call.
            let identity = read(c, widget, 0x38);
            let hash = bridge(c, STR_HASH, &[CS2_MONTH_NAME])?;
            let mut carried = None;
            if identity == hash {
                let value = bridge(c, UI_LIST_GET_SELECTED_VALUE, &[widget])?;
                let account = read(c, this, cs2::ACCOUNT);
                write(c, account, cs2::ACCOUNT_MONTH, value);
                let day_hash = bridge(c, STR_HASH, &[CS2_DAY_NAME])?;
                let screen = read(c, this, state::SCREEN);
                let days = bridge(c, UI_FIND_OBJECT, &[screen, day_hash])?;
                if days != 0 {
                    refill_days(c, this, days)?;
                } else {
                    carried = Some(days);
                }
            }
            let identity = read(c, widget, 0x38);
            let hash = match carried {
                Some(a1) => bridge(c, STR_HASH, &[CS2_YEAR_NAME, a1])?,
                None => bridge(c, STR_HASH, &[CS2_YEAR_NAME])?,
            };
            let mut carried = None;
            if identity == hash {
                let account = read(c, this, cs2::ACCOUNT);
                let year = c.lbu(at(widget, 0x319)) as u32;
                write(
                    c,
                    account,
                    cs2::ACCOUNT_YEAR,
                    u64::from(year.wrapping_add(0x76c)),
                );
                let account = read(c, this, cs2::ACCOUNT);
                let year = read(c, account, cs2::ACCOUNT_YEAR);
                lend(c, 16, |c, text| -> Flow {
                    bridge(c, SPRINTF, &[sx(text), FORMAT_DECIMAL, year])?;
                    bridge(c, UI_LIST_SET_ITEM_TEXT, &[widget, 0, sx(text), 0])?;
                    Ok(())
                })?;
                let account = read(c, this, cs2::ACCOUNT);
                bridge(
                    c,
                    BX_STRING_RELEASE,
                    &[offset(account, cs2::ACCOUNT_STRING)],
                )?;
                let day_hash = bridge(c, STR_HASH, &[CS2_DAY_NAME])?;
                let screen = read(c, this, state::SCREEN);
                let days = bridge(c, UI_FIND_OBJECT, &[screen, day_hash])?;
                if days != 0 {
                    refill_days(c, this, days)?;
                } else {
                    carried = Some(days);
                }
            }
            let identity = read(c, widget, 0x38);
            let hash = match carried {
                Some(a1) => bridge(c, STR_HASH, &[CS2_DAY_NAME, a1])?,
                None => bridge(c, STR_HASH, &[CS2_DAY_NAME])?,
            };
            if identity == hash {
                let value = bridge(c, UI_LIST_GET_SELECTED_VALUE, &[widget])?;
                let account = read(c, this, cs2::ACCOUNT);
                write(c, account, cs2::ACCOUNT_DAY, value);
            }
            let identity = read(c, widget, 0x38);
            let hash = bridge(c, STR_HASH, &[CS2_GENDER_NAME])?;
            if identity == hash {
                let value = bridge(c, UI_LIST_GET_SELECTED_VALUE, &[widget])?;
                let account = read(c, this, cs2::ACCOUNT);
                write(c, account, cs2::ACCOUNT_GENDER, value);
            }
            let identity = read(c, widget, 0x38);
            let hash = bridge(c, STR_HASH, &[CS2_LEGAL_NAME])?;
            if identity == hash {
                let value = bridge(c, UI_LIST_GET_SELECTED_VALUE, &[widget])?;
                let account = read(c, this, cs2::ACCOUNT);
                write(c, account, cs2::ACCOUNT_LEGAL, u64::from(value ^ 1 < 1));
            }
        }
        _ => {
            bridge(c, NET_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
        }
    }
    Ok(())
}

/// `v25(this, menu)`: the help popup layout of the wizard page.
pub fn cs2_v25(c: &mut Cpu, _this: u64, menu: u64) -> Flow {
    bridge(c, NET_HELP_SET_NUM_BUTTONS, &[menu, 5])?;
    let hash = bridge(c, STR_HASH, &[0x0046_48a8])?;
    write(c, menu, 0x54, hash);
    for (index, name) in [(0u64, 0x0046_48c8u64), (1, 0x0046_48e0), (2, 0x0046_48f8)] {
        let hash = bridge(c, STR_HASH, &[name])?;
        bridge(c, NET_HELP_SET_BODY_TEXT, &[menu, index, hash])?;
    }
    for (index, name, key) in [
        (0u64, 0x0045_fe60u64, 3u64),
        (1, 0x0045_fe40, 4),
        (2, 0x0046_2c50, 0),
        (3, 0x0046_14e8, 1),
        (4, 0x0046_4910, 2),
    ] {
        let hash = bridge(c, STR_HASH, &[name])?;
        bridge(c, NET_HELP_SET_BUTTON_HELP, &[menu, index, hash, key])?;
    }
    let hash = bridge(c, STR_HASH, &[0x0046_4930])?;
    write(c, menu, 0x64, hash);
    Ok(())
}

/// `SubmitAccount(this, existing)`: the "please wait" popup and the connect/create request.
pub fn cs2_submit_account(c: &mut Cpu, this: u64, existing: u64) -> Flow {
    let popup = bridge(c, NET_STATE_GET_POPUP, &[this])?;
    write(c, popup, cs2::POPUP_COUNT, 0);
    let hash = bridge(c, STR_HASH, &[0x0046_4a38])?;
    write(c, popup, cs2::POPUP_CLEAR, 0);
    write(c, popup, cs2::POPUP_TITLE_ID, hash);
    write(c, popup, cs2::POPUP_TITLE_KIND, 3);
    write(c, popup, cs2::POPUP_ANSWER_ID, 0x820);
    bridge(c, NET_STATE_SHOW_POPUP, &[this, popup, 0x820])?;
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    if existing == 0 {
        bridge(c, LOBBY_CREATE_ACCOUNT, &[lobby, offset(lobby, 0x260)])?;
    } else {
        bridge(c, LOBBY_CONNECT, &[lobby, 0])?;
    }
    Ok(())
}

/// `OnChildEvent(this, child, event)`: route popup answers by the child's id.
pub fn cs2_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    let id = read(c, child, 0x18);
    let target = match (id as u32).wrapping_sub(0x80e) {
        0 => CS2_ON_ERROR_POPUP_EVENT,
        0x11 => CS2_ON_SAVE_ACCOUNT_ANSWER,
        0x13 => CS2_ON_PARENT_EMAIL_ENTERED,
        0x14 => CS2_ON_AGE_POPUP_EVENT,
        0x1e => CS2_ON_CREATED_POPUP_EVENT,
        _ => NET_STATE_ON_CHILD_EVENT,
    };
    // `a3` carries the receiver (the old body keeps it in `a3` for the whole dispatch).
    bridge(c, target, &[this, child, event, this])?;
    Ok(())
}

/// `v31(this, event, data)`: lobby/net events of the wizard page; answers -1 when handled.
pub fn cs2_v31(c: &mut Cpu, this: u64, event: u64, data: u64) -> Result<u64, Unwound> {
    match event {
        0xcb => {
            show_confirm_popup(
                c,
                this,
                2,
                0x0046_4ad0,
                &[0x0045_dcc8, 0x0045_fcd8],
                true,
                0x81f,
            )?;
        }
        0xc9 => {
            let lobby = c.lw(global(c, LOBBY_MANAGER));
            bridge(c, LOBBY_CREATE_ACCOUNT, &[lobby, offset(lobby, 0x260)])?;
        }
        0xd4 => {
            let lobby = c.lw(global(c, LOBBY_MANAGER));
            bridge(c, LOBBY_RESET_ACCOUNT_INFO, &[lobby])?;
            let p = bridge(c, ALLOC_NAMED, &[0x6d8, 0x0046_2d68, 0, 0])?;
            let engine = read(c, this, state::ENGINE);
            let next = bridge(c, SELECT_PERSONA_CTOR, &[p, engine])?;
            bridge(c, NET_STATE_GOTO_NEXT_STATE, &[this, next])?;
        }
        0x102 => {
            bridge(c, CS2_ON_SUBMIT_RESULT, &[this, data])?;
        }
        _ => return bridge(c, NET_STATE_HANDLE_NET_EVENT, &[this, event]),
    }
    Ok(u64::MAX)
}

/// `OnSubmitResult(this, message)`: the lobby's answer to the account request.
pub fn cs2_on_submit_result(c: &mut Cpu, this: u64, message: u64) -> Flow {
    let kind = read(c, message, 8);
    match kind {
        0x6475_706c => {
            let p = bridge(c, ALLOC_NAMED, &[0x6e0, 0x0046_3090, 0, 0])?;
            let engine = read(c, this, state::ENGINE);
            let next = bridge(c, CREATE_DUPLICATE_CTOR, &[p, engine, 1])?;
            bridge(c, NET_STATE_GOTO_NEXT_STATE, &[this, next])?;
        }
        0x746f_6f79 => {
            let code = read(c, message, 0xc);
            // The move `a2 = a1` at entry keeps the message live in a2 until the first real call.
            bridge(c, CS2_CHECK_AGE, &[this, code, message])?;
        }
        0x706d_616c => {
            let account = read(c, this, cs2::ACCOUNT);
            let text = read(c, account, cs2::ACCOUNT_STRING);
            let length = c.lw((text as u32).wrapping_sub(8));
            if length == 0 {
                bridge(c, CS2_CHECK_AGE, &[this, 0x11, message])?;
            } else {
                show_confirm_popup_with(
                    c,
                    &[this, message, message],
                    1,
                    0x0046_2338,
                    &[0x0046_1618],
                    false,
                    0x822,
                )?;
            }
        }
        _ => {
            let event = read(c, message, 0);
            bridge(c, NET_STATE_HANDLE_NET_EVENT, &[this, event, message])?;
        }
    }
    Ok(())
}

/// `OnErrorPopupEvent(this, child, event)`: popups close on events 0x0f and 0x14, which also
/// drops the lobby session and opens the account-memory popup.
pub fn cs2_on_error_popup_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if event != 0xf && event != 0x14 {
        bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
        return Ok(());
    }
    bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
    let manager = buddy_session(c)?;
    bridge(c, BUDDY_DISCONNECT, &[manager])?;
    let lobby = c.lw(global(c, LOBBY_MANAGER));
    bridge(c, LOBBY_DISCONNECT, &[lobby])?;
    let p = bridge(c, ALLOC_NAMED, &[0xb10, 0x0046_2d10, 0, 0])?;
    let engine = read(c, this, state::ENGINE);
    let memory = bridge(c, NET_ACCOUNT_MEM_CTOR, &[p, engine, this, 0, 0, 0])?;
    write(c, memory, 0x18, 0x832);
    let screen = read(c, this, state::SCREEN);
    let holder = read(c, screen, 0xd0);
    let stack = read(c, holder, 0x10);
    bridge(c, UI_PUSH_POPUP, &[offset(stack, 0x18), memory])?;
    Ok(())
}

/// `OnCreatedPopupEvent(this, child, event)`.
pub fn cs2_on_created_popup_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    let index = (event as u32).wrapping_sub(0xf);
    match index {
        0 | 1 | 5 => {
            write(c, this, cs2::CREATED_FLAG, 0);
            bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
        }
        2 => {
            write(c, this, cs2::CREATED_FLAG, 1);
            bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
        }
        7 => {
            bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
            if read(c, this, cs2::CREATED_FLAG) != 0 {
                show_confirm_popup(
                    c,
                    this,
                    2,
                    0x0046_2d80,
                    &[0x0045_dcc8, 0x0045_fcd8],
                    true,
                    0x81f,
                )?;
            } else {
                show_login_failed_popup(c, this)?;
            }
            write(c, this, cs2::CREATED_FLAG, 0);
        }
        _ => {
            bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
        }
    }
    Ok(())
}

/// `OnAgePopupEvent(this, child, event)`: after the age popup closes, ask again.
pub fn cs2_on_age_popup_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if event == 0x16 {
        bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0x16])?;
        bridge(c, CS2_CHECK_AGE, &[this, 0x11])?;
    } else {
        bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
    }
    Ok(())
}

/// `OnParentEmailEntered(this, keyboard, event)`.
pub fn cs2_on_parent_email_entered(c: &mut Cpu, this: u64, keyboard: u64, event: u64) -> Flow {
    if event != 0xf {
        bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, keyboard, event])?;
        return Ok(());
    }
    bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, keyboard, 0xf])?;
    let account = read(c, this, cs2::ACCOUNT);
    let email = read(c, keyboard, 0x2b0);
    bridge(
        c,
        BX_STRING_ASSIGN_CSTR,
        &[offset(account, cs2::ACCOUNT_STRING), email],
    )?;
    bridge(c, CS2_SUBMIT_ACCOUNT, &[this, 0])?;
    Ok(())
}

/// `OnSaveAccountAnswer(this, child, event)`.
pub fn cs2_on_save_account_answer(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    match event {
        0xf => {
            bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0xf])?;
            let p = bridge(c, ALLOC_NAMED, &[0xb10, 0x0046_2d10, 0, 0])?;
            let account = read(c, this, cs2::ACCOUNT);
            let engine = read(c, this, state::ENGINE);
            let name = read(c, account, 0);
            let password = read(c, account, 4);
            let memory = bridge(
                c,
                NET_ACCOUNT_MEM_CTOR,
                &[p, engine, this, 1, name, password],
            )?;
            write(c, memory, 0x18, 0x82c);
            let screen = read(c, this, state::SCREEN);
            let holder = read(c, screen, 0xd0);
            let stack = read(c, holder, 0x10);
            bridge(c, UI_PUSH_POPUP, &[offset(stack, 0x18), memory])?;
        }
        0x10 | 0x14 => {
            bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
            show_login_failed_popup(c, this)?;
        }
        _ => {
            bridge(c, NET_STATE_ON_CHILD_EVENT, &[this, child, event])?;
        }
    }
    Ok(())
}

/// Select the account's month in the month list.
fn select_value(c: &mut Cpu, this: u64, name: u64, field: u32, flag: bool) -> Flow {
    let hash = bridge(c, STR_HASH, &[name])?;
    let screen = read(c, this, state::SCREEN);
    let list = bridge(c, UI_FIND_OBJECT, &[screen, hash])?;
    if list == 0 {
        return Ok(());
    }
    let account = read(c, this, cs2::ACCOUNT);
    let value = read(c, account, field);
    let value = if flag { u64::from(0 < value) } else { value };
    let found = find_item_by_value(c, list, value)?;
    bridge(c, UI_LIST_SET_SELECTION, &[list, found])?;
    Ok(())
}

/// `FindItemByValue(list, value, &index)`: the callee fills a guest byte; its answer is read
/// once (0 when the value is not found).
fn find_item_by_value(c: &mut Cpu, list: u64, value: u64) -> Result<u64, Unwound> {
    lend(c, 16, |c, out| -> Result<u64, Unwound> {
        c.sb(out, 0);
        bridge(c, UI_LIST_FIND_ITEM_BY_VALUE, &[list, value, sx(out)])?;
        Ok(c.lbu(out))
    })
}

pub fn cs2_set_month_selection(c: &mut Cpu, this: u64) -> Flow {
    select_value(c, this, CS2_MONTH_NAME, cs2::ACCOUNT_MONTH, false)
}

pub fn cs2_set_day_selection(c: &mut Cpu, this: u64) -> Flow {
    select_value(c, this, CS2_DAY_NAME, cs2::ACCOUNT_DAY, false)
}

pub fn cs2_set_gender_selection(c: &mut Cpu, this: u64) -> Flow {
    select_value(c, this, CS2_GENDER_NAME, cs2::ACCOUNT_GENDER, false)
}

pub fn cs2_set_legal_selection(c: &mut Cpu, this: u64) -> Flow {
    select_value(c, this, CS2_LEGAL_NAME, cs2::ACCOUNT_LEGAL, true)
}

pub fn cs2_set_year_selection(c: &mut Cpu, this: u64) -> Flow {
    let hash = bridge(c, STR_HASH, &[CS2_YEAR_NAME])?;
    let screen = read(c, this, state::SCREEN);
    let list = bridge(c, UI_FIND_OBJECT, &[screen, hash])?;
    if list == 0 {
        return Ok(());
    }
    let account = read(c, this, cs2::ACCOUNT);
    let year = read(c, account, cs2::ACCOUNT_YEAR);
    lend(c, 16, |c, text| -> Flow {
        bridge(c, SPRINTF, &[sx(text), FORMAT_DECIMAL, year])?;
        bridge(c, UI_LIST_SET_ITEM_TEXT, &[list, 0, sx(text), 0])?;
        Ok(())
    })?;
    let account = read(c, this, cs2::ACCOUNT);
    let year = c.lbu(at(account, cs2::ACCOUNT_YEAR));
    let selection = sx((year as u32).wrapping_sub(0x6c)) & 0xff;
    bridge(c, UI_LIST_SET_SELECTION, &[list, selection])?;
    Ok(())
}

/// `FillGenderList(this, box, flag)`.
pub fn cs2_fill_gender_list(c: &mut Cpu, _this: u64, list: u64, flag: u64) -> Flow {
    let flags = read(c, list, widget::FLAGS) as u32;
    write(c, list, widget::FLAGS, u64::from((flags & !1) | 0x80));
    for (name, value) in [(0x0046_4b10u64, 0u64), (0x0046_4b20, 1)] {
        let hash = bridge(c, STR_HASH, &[name])?;
        bridge(c, UI_LIST_ADD_ITEM_STR_ID, &[list, hash, value])?;
    }
    let found = find_item_by_value(c, list, u64::from(flag < 1))?;
    bridge(c, UI_LIST_SET_SELECTION, &[list, found])?;
    call_method(c, list, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1])?;
    Ok(())
}

/// `FillMonthList(this, box, flag)`: twelve months, January selected.
pub fn cs2_fill_month_list(c: &mut Cpu, _this: u64, list: u64, _flag: u64) -> Flow {
    let flags = read(c, list, widget::FLAGS) as u32;
    write(c, list, widget::FLAGS, u64::from((flags & !1) | 0x80));
    for month in 1..=12u64 {
        let hash = bridge(c, STR_HASH, &[0x0046_4b20 + 0x10 * month])?;
        bridge(c, UI_LIST_ADD_ITEM_STR_ID, &[list, hash, month])?;
    }
    let found = find_item_by_value(c, list, 1)?;
    bridge(c, UI_LIST_SET_SELECTION, &[list, found])?;
    bridge(c, UI_LIST_SET_SELECTION, &[list, 1])?;
    call_method(c, list, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1])?;
    Ok(())
}

/// `FillYearList(this, box, year)`: one entry showing the year, selected by offset.
pub fn cs2_fill_year_list(c: &mut Cpu, _this: u64, list: u64, year: u64) -> Flow {
    bridge(c, UI_LIST_CLEAR, &[list])?;
    let flags = read(c, list, widget::FLAGS) as u32;
    write(c, list, widget::FLAGS, u64::from((flags & !1) | 0x80));
    bridge(c, UI_LIST_SET_MODE, &[list, 0x67])?;
    lend(c, 16, |c, text| -> Flow {
        bridge(c, SPRINTF, &[sx(text), FORMAT_DECIMAL, year])?;
        bridge(c, UI_LIST_SET_ITEM_TEXT, &[list, 0, sx(text), 0])?;
        Ok(())
    })?;
    let selection = sx((year as u32).wrapping_sub(0x6c)) & 0xff;
    bridge(c, UI_LIST_SET_SELECTION, &[list, selection])?;
    call_method(c, list, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1])?;
    Ok(())
}

/// `FillDayList(this, box, month, year, selected)`: one entry per day of the month; a selection
/// past the month's end is clamped (and stored back into the account record).
pub fn cs2_fill_day_list(
    c: &mut Cpu,
    this: u64,
    list: u64,
    month: u64,
    year: u64,
    selected: u64,
) -> Flow {
    let days = bridge(c, CS2_GET_DAYS_IN_MONTH, &[this, month, year])?;
    bridge(c, UI_LIST_CLEAR, &[list])?;
    let flags = read(c, list, widget::FLAGS) as u32;
    write(c, list, widget::FLAGS, u64::from((flags & !1) | 0x80));
    let limit = sx((days as u32).wrapping_add(1));
    let mut selected = selected;
    let mut day: u64 = 1;
    while (day as i64) < (limit as i64) {
        lend(c, 16, |c, text| -> Result<u64, Unwound> {
            bridge(c, SPRINTF, &[sx(text), FORMAT_DECIMAL, day])?;
            bridge(c, UI_LIST_ADD_ITEM_ASCII, &[list, sx(text), day])
        })?;
        day = sx((day as u32).wrapping_add(1));
    }
    if (days as i64) < (selected as i64) {
        let account = read(c, this, cs2::ACCOUNT);
        selected = days;
        write(c, account, cs2::ACCOUNT_DAY, days);
    }
    let found = find_item_by_value(c, list, selected)?;
    bridge(c, UI_LIST_SET_SELECTION, &[list, found])?;
    call_method(c, list, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1])?;
    Ok(())
}

/// Leap year test on the low word (signed remainders, as the old `div` computed them).
pub fn cs2_is_leap_year(year: u64) -> u64 {
    if year & 3 != 0 {
        return 0;
    }
    let year = year as u32 as i32;
    if year.wrapping_rem(100) != 0 {
        return 1;
    }
    u64::from(year.wrapping_rem(400) == 0)
}

/// Days of `month` in `year` (the month numbering skips the 31/30 pattern after July).
pub fn cs2_get_days_in_month(
    c: &mut Cpu,
    this: u64,
    month: u64,
    year: u64,
) -> Result<u64, Unwound> {
    if month == 2 {
        let leap = bridge(c, CS2_IS_LEAP_YEAR, &[this, year])?;
        return Ok(if leap != 0 { 0x1d } else { 0x1c });
    }
    let shifted = if (month as i64) < 8 {
        month
    } else {
        sx((month as u32).wrapping_add(1))
    };
    Ok(if (shifted as u32 as i32).wrapping_rem(2) == 1 {
        0x1f
    } else {
        0x1e
    })
}

/// `IsEmailFormatValid(this, text)`: contains one `@` and a `.`.
pub fn cs2_is_email_format_valid(c: &mut Cpu, _this: u64, text: u64) -> Result<u64, Unwound> {
    let length = bridge(c, STR_LEN, &[text])?;
    let mut has_dot = false;
    let mut has_at = false;
    let mut index: u64 = 0;
    if (length as i64) > 0 {
        loop {
            let character = c.lb(at(text, index as u32));
            if character == 0x40 {
                has_at = true;
            } else if character ^ 0x2e == 0 {
                has_dot = true;
            }
            index = sx((index as u32).wrapping_add(1));
            if (index as i64) >= (length as i64) {
                break;
            }
        }
    }
    Ok(u64::from(has_at && has_dot))
}

pub fn cs2_validate_fields(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let answer = bridge(c, CS2_CHECK_LEGAL_ACCEPTED, &[this])?;
    Ok(u64::from(0 < answer))
}

/// `CheckAge(this, code)`: 0 after showing a popup, 1 when the age is accepted.
pub fn cs2_check_age(c: &mut Cpu, this: u64, code: u64) -> Result<u64, Unwound> {
    // The old frame held a `cFEPopupConfirm` configuration object the legacy ctor/dtor manage.
    lend(c, 0xd0, |c, config| -> Result<u64, Unwound> {
        bridge(c, POPUP_CONFIRM_CFG_CTOR, &[sx(config)])?;
        if (code as i64) < 13 {
            show_confirm_popup(c, this, 1, 0x0046_4bf0, &[CS2_CONFIRM_TEXT], false, 0x80d)?;
            bridge(c, POPUP_CONFIRM_CFG_DTOR, &[sx(config), 2])?;
            return Ok(0);
        }
        if (code as i64) < 18 {
            let popup = bridge(c, NET_STATE_GET_POPUP, &[this])?;
            write(c, popup, 0x180, 0x32);
            write(c, popup, cs2::POPUP_COUNT, u64::MAX);
            let hash = bridge(c, STR_HASH, &[0x0046_4c08])?;
            let sub = offset(popup, cs2::POPUP_COUNT);
            write(c, popup, 0xc8, 3);
            write(c, popup, 0xcc, hash);
            let hash = bridge(c, STR_HASH, &[0x0046_4c08])?;
            write(c, popup, 0xd4, hash);
            write(c, popup, 0xd0, 3);
            let account = read(c, this, cs2::ACCOUNT);
            let email = read(c, account, cs2::ACCOUNT_STRING);
            write(c, popup, 0xd8, 2);
            write(c, popup, 0xdc, email);
            // `a1 = 2` was loaded for the `+0xd8` store and is still live.
            let hash = bridge(c, STR_HASH, &[0x0046_4c20, 2])?;
            write(c, popup, cs2::POPUP_TITLE_KIND, 3);
            write(c, popup, cs2::POPUP_TITLE_ID, hash);
            let hash = bridge(c, STR_HASH, &[CS2_CONFIRM_TEXT])?;
            bridge(c, POPUP_CONFIRM_CFG_SET_OPTION_TEXT_ID, &[sub, 0, hash])?;
            write(c, popup, cs2::POPUP_ANSWER_ID, 0x821);
            bridge(c, NET_STATE_SHOW_POPUP, &[this, popup])?;
            bridge(c, POPUP_CONFIRM_CFG_DTOR, &[sx(config), 2])?;
            return Ok(0);
        }
        bridge(c, POPUP_CONFIRM_CFG_DTOR, &[sx(config), 2])?;
        Ok(1)
    })
}

/// `CheckLegalAccepted(this)`: 0 after showing a popup when the legal box is unchecked.
pub fn cs2_check_legal_accepted(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    lend(c, 0xd0, |c, config| -> Result<u64, Unwound> {
        bridge(c, POPUP_CONFIRM_CFG_CTOR, &[sx(config)])?;
        let account = read(c, this, cs2::ACCOUNT);
        if read(c, account, cs2::ACCOUNT_LEGAL) != 0 {
            bridge(c, POPUP_CONFIRM_CFG_DTOR, &[sx(config), 2])?;
            return Ok(1);
        }
        show_confirm_popup(c, this, 1, 0x0046_4c38, &[CS2_CONFIRM_TEXT], false, 0x80d)?;
        bridge(c, POPUP_CONFIRM_CFG_DTOR, &[sx(config), 2])?;
        Ok(0)
    })
}

// --- cFEStateNetNews ------------------------------------------------------------------------

mod news {
    pub const VTABLE: u64 = 0x0046_8168;
    pub const STATE_FLAGS: u32 = 0x1c;
    pub const SCROLL_FOCUS_SLOT: u32 = 0x38;
    /// The text box's three navigation pointers and its two fixed string fields.
    pub const NAV_A: u32 = 0x7c;
    pub const NAV_B: u32 = 0x80;
    pub const NAV_C: u32 = 0x84;
    pub const TITLE_TEXT: u32 = 0x8c;
    pub const BODY_TEXT: u32 = 0xa5;
    pub const BODY_OWNER: u32 = 0xb8;
}

/// Names longer than this are cut to an empty string.
const NEWS_FIELD_MAX: u64 = 0x18;
const NEWS_TITLE_SOURCE: u32 = 0x0046_5720;
const NEWS_BODY_SOURCE: u32 = 0x0046_5730;

pub fn news_ctor(c: &mut Cpu, this: u64, a1: u64) -> Result<u64, Unwound> {
    bridge(c, NET_STATE_CTOR, &[this, a1, 0])?;
    write(c, this, state::ID, 0x43);
    write(c, this, state::VTABLE, news::VTABLE);
    Ok(this)
}

pub fn news_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    bridge(c, NET_STATE_CTOR, &[this, 0, 0])?;
    write(c, this, state::VTABLE, news::VTABLE);
    Ok(this)
}

pub fn news_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = read(c, this, state::ENGINE);
    let hash = bridge(c, STR_HASH, &[0x004a_1c30])?;
    let screen = bridge(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    write(c, this, state::SCREEN, screen);
    if screen != 0 {
        bridge(c, UI_START_THREAD, &[screen, 0, 0])?;
        let lobby = c.lw(global(c, LOBBY_MANAGER));
        bridge(c, LOBBY_REQUEST_NEWS, &[lobby, 1])?;
    }
    Ok(())
}

/// `v32`: publish "reading news" presence.
pub fn news_v32(c: &mut Cpu) -> Flow {
    let manager = buddy_session(c)?;
    bridge(c, BUDDY_SET_PRESENCE, &[manager, 1, 4, 0, 0, 0])?;
    Ok(())
}

pub fn news_update(c: &mut Cpu, this: u64) -> Flow {
    bridge(c, NET_STATE_UPDATE, &[this])?;
    Ok(())
}

/// `TransitionIn(this, entering)`: wire the news text box to its scroll arrows and focus it.
pub fn news_transition_in(c: &mut Cpu, this: u64, entering: u64) -> Result<u32, Unwound> {
    if entering == 0 {
        return Ok(0);
    }
    let find = |c: &mut Cpu, name: u64, a1: Option<u64>| -> Result<u64, Unwound> {
        let hash = match a1 {
            Some(a1) => bridge(c, STR_HASH, &[name, a1])?,
            None => bridge(c, STR_HASH, &[name])?,
        };
        let screen = read(c, this, state::SCREEN);
        bridge(c, UI_FIND_OBJECT, &[screen, hash])
    };
    let news_box = find(c, 0x0046_5f28, None)?;
    let up = find(c, 0x0046_19c8, None)?;
    let down = find(c, 0x0046_19d8, None)?;
    let third = find(c, 0x0046_19e8, None)?;
    write(c, news_box, news::NAV_A, up);
    write(c, news_box, news::NAV_B, down);
    // `a1 = source` is loaded in the delay slot of the length test; when the copy is skipped it is
    // still live for the next call.
    let mut carried = None;
    for (source, field) in [
        (NEWS_TITLE_SOURCE, news::TITLE_TEXT),
        (NEWS_BODY_SOURCE, news::BODY_TEXT),
    ] {
        let length = match carried {
            Some(a1) => bridge(c, STR_LEN, &[u64::from(source), a1])?,
            None => bridge(c, STR_LEN, &[u64::from(source)])?,
        };
        if length < NEWS_FIELD_MAX + 1 {
            bridge(c, STR_CPY, &[offset(news_box, field), u64::from(source)])?;
            carried = None;
        } else {
            c.sb(at(news_box, field), 0);
            carried = Some(u64::from(source));
        }
    }
    write(c, news_box, news::NAV_C, third);
    let text = find(c, 0x0046_5f38, carried)?;
    write(c, text, news::BODY_OWNER, news_box);
    // The compiled call keeps the function pointer in a2 (still live for the second call).
    call_method_target_lane(c, text, widget::VTABLE, news::SCROLL_FOCUS_SLOT, &[1], 2)?;
    if news_box != 0 {
        call_method(c, news_box, widget::VTABLE, widget::SET_VISIBLE_SLOT, &[1])?;
    }
    Ok(0)
}

pub fn news_on_widget_created(c: &mut Cpu, _this: u64, item: u64) -> Flow {
    let identity = read(c, item, 0x38);
    let hash = bridge(c, STR_HASH, &[0x0046_5f48])?;
    if identity == hash {
        call_method(c, item, widget::VTABLE, news::SCROLL_FOCUS_SLOT, &[1])?;
    }
    Ok(())
}

pub fn news_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match action {
        6 => {
            let p = bridge(c, ALLOC_NAMED, &[0x6d0, 0x0046_11a8, 0, 0])?;
            let engine = read(c, this, state::ENGINE);
            let next = bridge(c, NET_SSX_WORLD_CTOR, &[p, engine])?;
            bridge(c, NET_STATE_GOTO_NEXT_STATE, &[this, next])?;
        }
        5 => {}
        8 => {
            if read(c, this, news::STATE_FLAGS) & 6 == 0 {
                bridge(c, NET_STATE_OPEN_MESSENGER, &[this])?;
            }
        }
        _ => {
            bridge(c, NET_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
        }
    }
    Ok(())
}

pub fn news_on_widget_notify(notification: u64) -> u32 {
    if notification == 4 { 0 } else { 0x101 }
}

/// `v31(this, event, data)`: the news text arrives as event 0xe2; line breaks become spaces
/// (a doubled break becomes a carriage-return pair).
pub fn news_v31(c: &mut Cpu, this: u64, event: u64, data: u64) -> Result<u64, Unwound> {
    if event != 0xe2 {
        return bridge(c, NET_STATE_HANDLE_NET_EVENT, &[this, event, data]);
    }
    let hash = bridge(c, STR_HASH, &[0x0046_5f38])?;
    let screen = read(c, this, state::SCREEN);
    let text = bridge(c, UI_FIND_OBJECT, &[screen, hash])?;
    if text == 0 {
        return Ok(0);
    }
    // The wrapper's `cBXString` lives in a guest word for the legacy string methods.
    lend(c, 16, |c, string| -> Result<u64, Unwound> {
        bridge(c, BX_STRING_CTOR_COPY, &[sx(string), offset(data, 8)])?;
        loop {
            let position = bridge(c, BX_STRING_FIND_CHAR, &[sx(string), 0xa, 0])?;
            let data_pointer = c.lw(string);
            if position == u64::MAX {
                break;
            }
            let next = sx((position as u32).wrapping_add(1));
            let following = c.lb(at(data_pointer, next as u32));
            if following != 0xa {
                bridge(c, BX_STRING_SET_AT, &[sx(string), position, 0x20])?;
            } else {
                bridge(c, BX_STRING_SET_AT, &[sx(string), position, 0xd])?;
                bridge(c, BX_STRING_SET_AT, &[sx(string), next, 0xd])?;
            }
        }
        let characters = c.lw(string);
        bridge(c, UI_SCROLL_SET_STRING, &[text, characters])?;
        bridge(c, BX_STRING_DTOR, &[sx(string), 2])?;
        Ok(0)
    })
}

/// `v25(this, popup)`: the help popup layout of the news page.
pub fn news_v25(c: &mut Cpu, _this: u64, popup: u64) -> Flow {
    bridge(c, NET_HELP_SET_NUM_BUTTONS, &[popup, 3])?;
    let hash = bridge(c, STR_HASH, &[0x0046_5f58])?;
    write(c, popup, 0x54, hash);
    let hash = bridge(c, STR_HASH, &[0x0046_5f70])?;
    bridge(c, NET_HELP_SET_BODY_TEXT, &[popup, 0, hash])?;
    for (index, name, key) in [
        (0u64, 0x0046_5f90u64, 3u64),
        (1, 0x0046_14e8, 1),
        (2, 0x0046_1458, 2),
    ] {
        let hash = bridge(c, STR_HASH, &[name])?;
        bridge(c, NET_HELP_SET_BUTTON_HELP, &[popup, index, hash, key])?;
    }
    Ok(())
}

// --- Adapters (candidates; nothing is registered yet) ----------------------------------

pub fn rmp_ctor_a(c: &mut Cpu) {
    adapt(c, rmp_ctor_a_entry)
}

fn rmp_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let text = a.d(3);
    Ok(Out::raw(rmp_ctor(c, this, a1, a2, text)?))
}

pub fn rmp_dtor_a(c: &mut Cpu) {
    adapt(c, rmp_dtor_a_entry)
}

fn rmp_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    rmp_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn rmp_init_a(c: &mut Cpu) {
    adapt(c, rmp_init_a_entry)
}

fn rmp_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    rmp_init(c, this)?;
    Ok(Out::VOID)
}

pub fn rmp_update_a(c: &mut Cpu) {
    adapt(c, rmp_update_a_entry)
}

fn rmp_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    rmp_update(c, this)?;
    Ok(Out::VOID)
}

pub fn rmp_v32_a(c: &mut Cpu) {
    adapt(c, rmp_v32_a_entry)
}

fn rmp_v32_a_entry(c: &mut Cpu, _: &Args) -> Done {
    rmp_v32(c)?;
    Ok(Out::VOID)
}

pub fn rmp_on_widget_action_a(c: &mut Cpu) {
    adapt(c, rmp_on_widget_action_a_entry)
}

fn rmp_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    let a3 = a.d(3);
    rmp_on_widget_action(c, this, widget, action, a3)?;
    Ok(Out::VOID)
}

pub fn rmp_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, rmp_on_widget_notify_a_entry)
}

fn rmp_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let notification = a.d(2);
    let value = a.d(3);
    Ok(Out::word(rmp_on_widget_notify(
        c,
        this,
        widget,
        notification,
        value,
    )?))
}

pub fn rmp_v31_a(c: &mut Cpu) {
    adapt(c, rmp_v31_a_entry)
}

fn rmp_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(rmp_v31(c, this, event, a2, a3)?))
}

pub fn rmp_transition_in_a(c: &mut Cpu) {
    adapt(c, rmp_transition_in_a_entry)
}

fn rmp_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::word(rmp_transition_in(c, this)?))
}

pub fn rmp_add_message_a(c: &mut Cpu) {
    adapt(c, rmp_add_message_a_entry)
}

fn rmp_add_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let message = a.d(1);
    rmp_add_message(c, this, message)?;
    Ok(Out::VOID)
}

pub fn rmp_add_sent_message_a(c: &mut Cpu) {
    adapt(c, rmp_add_sent_message_a_entry)
}

fn rmp_add_sent_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    rmp_add_sent_message(c, this, text)?;
    Ok(Out::VOID)
}

pub fn rmp_load_messages_a(c: &mut Cpu) {
    adapt(c, rmp_load_messages_a_entry)
}

fn rmp_load_messages_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    rmp_load_messages(c, this)?;
    Ok(Out::VOID)
}

pub fn rmp_refresh_text_a(c: &mut Cpu) {
    adapt(c, rmp_refresh_text_a_entry)
}

fn rmp_refresh_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    rmp_refresh_text(c, this)?;
    Ok(Out::VOID)
}

pub fn chal_ctor_a(c: &mut Cpu) {
    adapt(c, chal_ctor_a_entry)
}

fn chal_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(chal_ctor(c, this, a1, a2)?))
}

pub fn chal_init_a(c: &mut Cpu) {
    adapt(c, chal_init_a_entry)
}

fn chal_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chal_init(c, this)?;
    Ok(Out::VOID)
}

pub fn chal_transition_in_a(c: &mut Cpu) {
    adapt(c, chal_transition_in_a_entry)
}

fn chal_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::word(chal_transition_in(c, this)?))
}

pub fn chal_on_activate_a(c: &mut Cpu) {
    adapt(c, chal_on_activate_a_entry)
}

fn chal_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    chal_on_activate(c, this, a1)?;
    Ok(Out::VOID)
}

pub fn chal_update_a(c: &mut Cpu) {
    adapt(c, chal_update_a_entry)
}

fn chal_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chal_update(c, this)?;
    Ok(Out::VOID)
}

pub fn chal_on_widget_created_a(c: &mut Cpu) {
    adapt(c, chal_on_widget_created_a_entry)
}

fn chal_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    chal_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn chal_apply_settings_a(c: &mut Cpu) {
    adapt(c, chal_apply_settings_a_entry)
}

fn chal_apply_settings_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chal_apply_settings(c, this)?;
    Ok(Out::VOID)
}

pub fn chal_on_widget_action_a(c: &mut Cpu) {
    adapt(c, chal_on_widget_action_a_entry)
}

fn chal_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    chal_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn chal_v32_a(c: &mut Cpu) {
    adapt(c, chal_v32_a_entry)
}

fn chal_v32_a_entry(c: &mut Cpu, _: &Args) -> Done {
    chal_v32(c)?;
    Ok(Out::VOID)
}

pub fn chal_set_settings_locked_a(c: &mut Cpu) {
    adapt(c, chal_set_settings_locked_a_entry)
}

fn chal_set_settings_locked_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let on = a.d(1);
    chal_set_settings_locked(c, this, on)?;
    Ok(Out::VOID)
}

pub fn chal_init_setting_lists_a(c: &mut Cpu) {
    adapt(c, chal_init_setting_lists_a_entry)
}

fn chal_init_setting_lists_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let all = a.d(1);
    chal_init_setting_lists(c, this, all)?;
    Ok(Out::VOID)
}

pub fn chal_update_inform_arrows_a(c: &mut Cpu) {
    adapt(c, chal_update_inform_arrows_a_entry)
}

fn chal_update_inform_arrows_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    let on = a.d(2);
    chal_update_inform_arrows(c, this, item, on)?;
    Ok(Out::VOID)
}

pub fn chal_v33_a(c: &mut Cpu) {
    adapt(c, chal_v33_a_entry)
}

fn chal_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    chal_v33(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn chal_on_child_event_a(c: &mut Cpu) {
    adapt(c, chal_on_child_event_a_entry)
}

fn chal_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    chal_on_child_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn chal_v31_a(c: &mut Cpu) {
    adapt(c, chal_v31_a_entry)
}

fn chal_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let data = a.d(2);
    Ok(Out::raw(chal_v31(c, this, event, data)?))
}

pub fn chal_show_waiting_a(c: &mut Cpu) {
    adapt(c, chal_show_waiting_a_entry)
}

fn chal_show_waiting_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chal_show_waiting_for_challenge(c, this)?;
    Ok(Out::VOID)
}

pub fn chal_show_set_options_a(c: &mut Cpu) {
    adapt(c, chal_show_set_options_a_entry)
}

fn chal_show_set_options_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    chal_show_set_options(c, this)?;
    Ok(Out::VOID)
}

pub fn chal_fill_challenge_text_a(c: &mut Cpu) {
    adapt(c, chal_fill_challenge_text_a_entry)
}

fn chal_fill_challenge_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let race = a.d(1);
    let screen = a.d(2);
    chal_fill_challenge_text(c, this, race, screen)?;
    Ok(Out::VOID)
}

pub fn cs2_ctor_a(c: &mut Cpu) {
    adapt(c, cs2_ctor_a_entry)
}

fn cs2_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(cs2_ctor(c, this, a1)?))
}

pub fn cs2_init_a(c: &mut Cpu) {
    adapt(c, cs2_init_a_entry)
}

fn cs2_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    cs2_init(c, this)?;
    Ok(Out::VOID)
}

pub fn cs2_update_a(c: &mut Cpu) {
    adapt(c, cs2_update_a_entry)
}

fn cs2_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    cs2_update(c, this)?;
    Ok(Out::VOID)
}

pub fn cs2_on_widget_created_a(c: &mut Cpu) {
    adapt(c, cs2_on_widget_created_a_entry)
}

fn cs2_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    cs2_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn cs2_on_widget_action_a(c: &mut Cpu) {
    adapt(c, cs2_on_widget_action_a_entry)
}

fn cs2_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    cs2_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn cs2_v25_a(c: &mut Cpu) {
    adapt(c, cs2_v25_a_entry)
}

fn cs2_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let menu = a.d(1);
    cs2_v25(c, this, menu)?;
    Ok(Out::VOID)
}

pub fn cs2_submit_account_a(c: &mut Cpu) {
    adapt(c, cs2_submit_account_a_entry)
}

fn cs2_submit_account_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let existing = a.d(1);
    cs2_submit_account(c, this, existing)?;
    Ok(Out::VOID)
}

pub fn cs2_on_child_event_a(c: &mut Cpu) {
    adapt(c, cs2_on_child_event_a_entry)
}

fn cs2_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    cs2_on_child_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn cs2_v31_a(c: &mut Cpu) {
    adapt(c, cs2_v31_a_entry)
}

fn cs2_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let data = a.d(2);
    Ok(Out::raw(cs2_v31(c, this, event, data)?))
}

pub fn cs2_on_submit_result_a(c: &mut Cpu) {
    adapt(c, cs2_on_submit_result_a_entry)
}

fn cs2_on_submit_result_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let message = a.d(1);
    cs2_on_submit_result(c, this, message)?;
    Ok(Out::VOID)
}

pub fn cs2_on_error_popup_event_a(c: &mut Cpu) {
    adapt(c, cs2_on_error_popup_event_a_entry)
}

fn cs2_on_error_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    cs2_on_error_popup_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn cs2_on_created_popup_event_a(c: &mut Cpu) {
    adapt(c, cs2_on_created_popup_event_a_entry)
}

fn cs2_on_created_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    cs2_on_created_popup_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn cs2_on_age_popup_event_a(c: &mut Cpu) {
    adapt(c, cs2_on_age_popup_event_a_entry)
}

fn cs2_on_age_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    cs2_on_age_popup_event(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn cs2_on_parent_email_entered_a(c: &mut Cpu) {
    adapt(c, cs2_on_parent_email_entered_a_entry)
}

fn cs2_on_parent_email_entered_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let keyboard = a.d(1);
    let event = a.d(2);
    cs2_on_parent_email_entered(c, this, keyboard, event)?;
    Ok(Out::VOID)
}

pub fn cs2_on_save_account_answer_a(c: &mut Cpu) {
    adapt(c, cs2_on_save_account_answer_a_entry)
}

fn cs2_on_save_account_answer_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    cs2_on_save_account_answer(c, this, child, event)?;
    Ok(Out::VOID)
}

pub fn cs2_set_month_selection_a(c: &mut Cpu) {
    adapt(c, cs2_set_month_selection_a_entry)
}

fn cs2_set_month_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    cs2_set_month_selection(c, this)?;
    Ok(Out::VOID)
}

pub fn cs2_set_day_selection_a(c: &mut Cpu) {
    adapt(c, cs2_set_day_selection_a_entry)
}

fn cs2_set_day_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    cs2_set_day_selection(c, this)?;
    Ok(Out::VOID)
}

pub fn cs2_set_year_selection_a(c: &mut Cpu) {
    adapt(c, cs2_set_year_selection_a_entry)
}

fn cs2_set_year_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    cs2_set_year_selection(c, this)?;
    Ok(Out::VOID)
}

pub fn cs2_set_gender_selection_a(c: &mut Cpu) {
    adapt(c, cs2_set_gender_selection_a_entry)
}

fn cs2_set_gender_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    cs2_set_gender_selection(c, this)?;
    Ok(Out::VOID)
}

pub fn cs2_set_legal_selection_a(c: &mut Cpu) {
    adapt(c, cs2_set_legal_selection_a_entry)
}

fn cs2_set_legal_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    cs2_set_legal_selection(c, this)?;
    Ok(Out::VOID)
}

pub fn cs2_fill_gender_list_a(c: &mut Cpu) {
    adapt(c, cs2_fill_gender_list_a_entry)
}

fn cs2_fill_gender_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let list = a.d(1);
    let flag = a.d(2);
    cs2_fill_gender_list(c, this, list, flag)?;
    Ok(Out::VOID)
}

pub fn cs2_fill_month_list_a(c: &mut Cpu) {
    adapt(c, cs2_fill_month_list_a_entry)
}

fn cs2_fill_month_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let list = a.d(1);
    let flag = a.d(2);
    cs2_fill_month_list(c, this, list, flag)?;
    Ok(Out::VOID)
}

pub fn cs2_fill_year_list_a(c: &mut Cpu) {
    adapt(c, cs2_fill_year_list_a_entry)
}

fn cs2_fill_year_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let list = a.d(1);
    let year = a.d(2);
    cs2_fill_year_list(c, this, list, year)?;
    Ok(Out::VOID)
}

pub fn cs2_fill_day_list_a(c: &mut Cpu) {
    adapt(c, cs2_fill_day_list_a_entry)
}

fn cs2_fill_day_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let list = a.d(1);
    let month = a.d(2);
    let year = a.d(3);
    let selected = a.d(4);
    cs2_fill_day_list(c, this, list, month, year, selected)?;
    Ok(Out::VOID)
}

pub fn cs2_get_days_in_month_a(c: &mut Cpu) {
    adapt(c, cs2_get_days_in_month_a_entry)
}

fn cs2_get_days_in_month_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let month = a.d(1);
    let year = a.d(2);
    Ok(Out::raw(cs2_get_days_in_month(c, this, month, year)?))
}

pub fn cs2_is_email_format_valid_a(c: &mut Cpu) {
    adapt(c, cs2_is_email_format_valid_a_entry)
}

fn cs2_is_email_format_valid_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let text = a.d(1);
    Ok(Out::raw(cs2_is_email_format_valid(c, this, text)?))
}

pub fn cs2_validate_fields_a(c: &mut Cpu) {
    adapt(c, cs2_validate_fields_a_entry)
}

fn cs2_validate_fields_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(cs2_validate_fields(c, this)?))
}

pub fn cs2_check_age_a(c: &mut Cpu) {
    adapt(c, cs2_check_age_a_entry)
}

fn cs2_check_age_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let code = a.d(1);
    Ok(Out::raw(cs2_check_age(c, this, code)?))
}

pub fn cs2_check_legal_accepted_a(c: &mut Cpu) {
    adapt(c, cs2_check_legal_accepted_a_entry)
}

fn cs2_check_legal_accepted_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(cs2_check_legal_accepted(c, this)?))
}

pub fn news_ctor_a(c: &mut Cpu) {
    adapt(c, news_ctor_a_entry)
}

fn news_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(news_ctor(c, this, a1)?))
}

pub fn news_ctor_2_a(c: &mut Cpu) {
    adapt(c, news_ctor_2_a_entry)
}

fn news_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(news_ctor_2(c, this)?))
}

pub fn news_init_a(c: &mut Cpu) {
    adapt(c, news_init_a_entry)
}

fn news_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    news_init(c, this)?;
    Ok(Out::VOID)
}

pub fn news_v32_a(c: &mut Cpu) {
    adapt(c, news_v32_a_entry)
}

fn news_v32_a_entry(c: &mut Cpu, _: &Args) -> Done {
    news_v32(c)?;
    Ok(Out::VOID)
}

pub fn news_update_a(c: &mut Cpu) {
    adapt(c, news_update_a_entry)
}

fn news_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    news_update(c, this)?;
    Ok(Out::VOID)
}

pub fn news_transition_in_a(c: &mut Cpu) {
    adapt(c, news_transition_in_a_entry)
}

fn news_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let entering = a.d(1);
    Ok(Out::word(news_transition_in(c, this, entering)?))
}

pub fn news_on_widget_created_a(c: &mut Cpu) {
    adapt(c, news_on_widget_created_a_entry)
}

fn news_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let _this = a.d(0);
    let item = a.d(1);
    news_on_widget_created(c, _this, item)?;
    Ok(Out::VOID)
}

pub fn news_on_widget_action_a(c: &mut Cpu) {
    adapt(c, news_on_widget_action_a_entry)
}

fn news_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    news_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn news_v31_a(c: &mut Cpu) {
    adapt(c, news_v31_a_entry)
}

fn news_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let data = a.d(2);
    Ok(Out::raw(news_v31(c, this, event, data)?))
}

pub fn news_v25_a(c: &mut Cpu) {
    adapt(c, news_v25_a_entry)
}

fn news_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let popup = a.d(1);
    news_v25(c, this, popup)?;
    Ok(Out::VOID)
}

/// `OnWidgetCreated` of the read-message popup does nothing.
pub fn rmp_on_widget_created_a(c: &mut Cpu) {
    abi::ret(c);
}

/// The challenge popup's notify answer depends on the notification (`a2`) only.
pub fn chal_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, chal_on_widget_notify_a_entry)
}

fn chal_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    abi::set_ret(c, chal_on_widget_notify(a.d(2)));
    Ok(Out::VOID)
}

/// The news state's notify answer depends on the notification (`a2`) only.
pub fn news_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, news_on_widget_notify_a_entry)
}

fn news_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    abi::set_ret(c, news_on_widget_notify(a.d(2)));
    Ok(Out::VOID)
}

/// A leap-year test on `a1` (a leaf; the receiver is not read).
pub fn cs2_is_leap_year_a(c: &mut Cpu) {
    c.g[V0][0] = cs2_is_leap_year(abi::arg64(c, 1));
    abi::ret(c);
}

/// The authored adapters, one per assigned address (test-only until the qualification).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x001a_77a0, rmp_ctor_a, "cFEStateReadMessagePopup_ctor"),
    (0x001a_7848, rmp_dtor_a, "cFEStateReadMessagePopup_dtor"),
    (0x001a_7970, rmp_init_a, "cFEStateReadMessagePopup_Init"),
    (0x001a_7b20, rmp_update_a, "cFEStateReadMessagePopup_Update"),
    (0x001a_7b40, rmp_v32_a, "cFEStateReadMessagePopup_v32"),
    (
        0x001a_7bb0,
        rmp_on_widget_created_a,
        "cFEStateReadMessagePopup_OnWidgetCreated",
    ),
    (
        0x001a_7bb8,
        rmp_on_widget_action_a,
        "cFEStateReadMessagePopup_OnWidgetAction",
    ),
    (
        0x001a_7d10,
        rmp_on_widget_notify_a,
        "cFEStateReadMessagePopup_OnWidgetNotify",
    ),
    (0x001a_7d40, rmp_v31_a, "cFEStateReadMessagePopup_v31"),
    (
        0x001a_7d90,
        rmp_transition_in_a,
        "cFEStateReadMessagePopup_TransitionIn",
    ),
    (
        0x001a_7dd8,
        rmp_add_message_a,
        "cFEStateReadMessagePopup_AddMessage",
    ),
    (
        0x001a_7ed8,
        rmp_add_sent_message_a,
        "cFEStateReadMessagePopup_AddSentMessage",
    ),
    (
        0x001a_7f78,
        rmp_load_messages_a,
        "cFEStateReadMessagePopup_LoadMessages",
    ),
    (
        0x001a_81f0,
        rmp_refresh_text_a,
        "cFEStateReadMessagePopup_RefreshText",
    ),
    (0x001a_ddd0, chal_ctor_a, "cFEStateChallengePopup_ctor"),
    (0x001a_de88, chal_init_a, "cFEStateChallengePopup_Init"),
    (
        0x001a_dfb8,
        chal_transition_in_a,
        "cFEStateChallengePopup_TransitionIn",
    ),
    (
        0x001a_dfe8,
        chal_on_activate_a,
        "cFEStateChallengePopup_OnActivate",
    ),
    (0x001a_e0e0, chal_update_a, "cFEStateChallengePopup_Update"),
    (
        0x001a_e100,
        chal_on_widget_notify_a,
        "cFEStateChallengePopup_OnWidgetNotify",
    ),
    (
        0x001a_e128,
        chal_on_widget_created_a,
        "cFEStateChallengePopup_OnWidgetCreated",
    ),
    (
        0x001a_e680,
        chal_apply_settings_a,
        "cFEStateChallengePopup_ApplySettings",
    ),
    (
        0x001a_e7a0,
        chal_on_widget_action_a,
        "cFEStateChallengePopup_OnWidgetAction",
    ),
    (0x001a_ebf0, chal_v32_a, "cFEStateChallengePopup_v32"),
    (
        0x001a_ec60,
        chal_set_settings_locked_a,
        "cFEStateChallengePopup_SetSettingsLocked",
    ),
    (
        0x001a_f098,
        chal_init_setting_lists_a,
        "cFEStateChallengePopup_InitSettingLists",
    ),
    (
        0x001a_f208,
        chal_update_inform_arrows_a,
        "cFEStateChallengePopup_UpdateInformArrows",
    ),
    (0x001a_f3e0, chal_v33_a, "cFEStateChallengePopup_v33"),
    (
        0x001a_f428,
        chal_on_child_event_a,
        "cFEStateChallengePopup_OnChildEvent",
    ),
    (0x001a_f470, chal_v31_a, "cFEStateChallengePopup_v31"),
    (
        0x001a_f568,
        chal_show_waiting_a,
        "cFEStateChallengePopup_ShowWaitingForChallenge",
    ),
    (
        0x001a_f688,
        chal_show_set_options_a,
        "cFEStateChallengePopup_ShowSetOptions",
    ),
    (
        0x001a_f728,
        chal_fill_challenge_text_a,
        "cFEStateChallengePopup_FillChallengeText",
    ),
    (0x001b_a3e0, cs2_ctor_a, "cFEStateCreateStep2_ctor"),
    (0x001b_a428, cs2_init_a, "cFEStateCreateStep2_Init"),
    (0x001b_a4e0, cs2_update_a, "cFEStateCreateStep2_Update"),
    (
        0x001b_a500,
        cs2_on_widget_created_a,
        "cFEStateCreateStep2_OnWidgetCreated",
    ),
    (
        0x001b_a618,
        cs2_on_widget_action_a,
        "cFEStateCreateStep2_OnWidgetAction",
    ),
    (0x001b_a8b8, cs2_v25_a, "cFEStateCreateStep2_v25"),
    (
        0x001b_a9f8,
        cs2_submit_account_a,
        "cFEStateCreateStep2_SubmitAccount",
    ),
    (
        0x001b_aa88,
        cs2_on_child_event_a,
        "cFEStateCreateStep2_OnChildEvent",
    ),
    (0x001b_ab28, cs2_v31_a, "cFEStateCreateStep2_v31"),
    (
        0x001b_ac90,
        cs2_on_submit_result_a,
        "cFEStateCreateStep2_OnSubmitResult",
    ),
    (
        0x001b_ade8,
        cs2_on_error_popup_event_a,
        "cFEStateCreateStep2_OnErrorPopupEvent",
    ),
    (
        0x001b_aed8,
        cs2_on_created_popup_event_a,
        "cFEStateCreateStep2_OnCreatedPopupEvent",
    ),
    (
        0x001b_b098,
        cs2_on_age_popup_event_a,
        "cFEStateCreateStep2_OnAgePopupEvent",
    ),
    (
        0x001b_b0e8,
        cs2_on_parent_email_entered_a,
        "cFEStateCreateStep2_OnParentEmailEntered",
    ),
    (
        0x001b_b158,
        cs2_on_save_account_answer_a,
        "cFEStateCreateStep2_OnSaveAccountAnswer",
    ),
    (
        0x001b_b2d0,
        cs2_set_month_selection_a,
        "cFEStateCreateStep2_SetMonthSelection",
    ),
    (
        0x001b_b340,
        cs2_set_day_selection_a,
        "cFEStateCreateStep2_SetDaySelection",
    ),
    (
        0x001b_b3b0,
        cs2_set_year_selection_a,
        "cFEStateCreateStep2_SetYearSelection",
    ),
    (
        0x001b_b440,
        cs2_set_gender_selection_a,
        "cFEStateCreateStep2_SetGenderSelection",
    ),
    (
        0x001b_b4b0,
        cs2_set_legal_selection_a,
        "cFEStateCreateStep2_SetLegalSelection",
    ),
    (
        0x001b_b520,
        cs2_fill_gender_list_a,
        "cFEStateCreateStep2_FillGenderList",
    ),
    (
        0x001b_b5d0,
        cs2_fill_month_list_a,
        "cFEStateCreateStep2_FillMonthList",
    ),
    (
        0x001b_b798,
        cs2_fill_year_list_a,
        "cFEStateCreateStep2_FillYearList",
    ),
    (
        0x001b_b840,
        cs2_fill_day_list_a,
        "cFEStateCreateStep2_FillDayList",
    ),
    (
        0x001b_b968,
        cs2_is_leap_year_a,
        "cFEStateCreateStep2_IsLeapYear",
    ),
    (
        0x001b_b9b0,
        cs2_get_days_in_month_a,
        "cFEStateCreateStep2_GetDaysInMonth",
    ),
    (
        0x001b_ba18,
        cs2_is_email_format_valid_a,
        "cFEStateCreateStep2_IsEmailFormatValid",
    ),
    (
        0x001b_baa8,
        cs2_validate_fields_a,
        "cFEStateCreateStep2_ValidateFields",
    ),
    (0x001b_bac8, cs2_check_age_a, "cFEStateCreateStep2_CheckAge"),
    (
        0x001b_bc40,
        cs2_check_legal_accepted_a,
        "cFEStateCreateStep2_CheckLegalAccepted",
    ),
    (0x001c_5018, news_ctor_a, "cFEStateNetNews_ctor"),
    (0x001c_5058, news_ctor_2_a, "cFEStateNetNews_ctor_2"),
    (0x001c_5098, news_init_a, "cFEStateNetNews_Init"),
    (0x001c_5108, news_v32_a, "cFEStateNetNews_v32"),
    (0x001c_5178, news_update_a, "cFEStateNetNews_Update"),
    (
        0x001c_5198,
        news_transition_in_a,
        "cFEStateNetNews_TransitionIn",
    ),
    (
        0x001c_5310,
        news_on_widget_created_a,
        "cFEStateNetNews_OnWidgetCreated",
    ),
    (
        0x001c_5368,
        news_on_widget_action_a,
        "cFEStateNetNews_OnWidgetAction",
    ),
    (
        0x001c_5420,
        news_on_widget_notify_a,
        "cFEStateNetNews_OnWidgetNotify",
    ),
    (0x001c_5430, news_v31_a, "cFEStateNetNews_v31"),
    (0x001c_5540, news_v25_a, "cFEStateNetNews_v25"),
];

/// Nothing is registered by this unit yet: every candidate waits for the batch qualification.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001a_77a0, rmp_ctor_a, "cFEStateReadMessagePopup_ctor"),
    (0x001a_7848, rmp_dtor_a, "cFEStateReadMessagePopup_dtor"),
    (0x001a_7970, rmp_init_a, "cFEStateReadMessagePopup_Init"),
    (0x001a_7b20, rmp_update_a, "cFEStateReadMessagePopup_Update"),
    (0x001a_7b40, rmp_v32_a, "cFEStateReadMessagePopup_v32"),
    (
        0x001a_7bb0,
        rmp_on_widget_created_a,
        "cFEStateReadMessagePopup_OnWidgetCreated",
    ),
    (
        0x001a_7bb8,
        rmp_on_widget_action_a,
        "cFEStateReadMessagePopup_OnWidgetAction",
    ),
    (
        0x001a_7d10,
        rmp_on_widget_notify_a,
        "cFEStateReadMessagePopup_OnWidgetNotify",
    ),
    (0x001a_7d40, rmp_v31_a, "cFEStateReadMessagePopup_v31"),
    (
        0x001a_7d90,
        rmp_transition_in_a,
        "cFEStateReadMessagePopup_TransitionIn",
    ),
    (
        0x001a_7dd8,
        rmp_add_message_a,
        "cFEStateReadMessagePopup_AddMessage",
    ),
    (
        0x001a_7ed8,
        rmp_add_sent_message_a,
        "cFEStateReadMessagePopup_AddSentMessage",
    ),
    (
        0x001a_7f78,
        rmp_load_messages_a,
        "cFEStateReadMessagePopup_LoadMessages",
    ),
    (
        0x001a_81f0,
        rmp_refresh_text_a,
        "cFEStateReadMessagePopup_RefreshText",
    ),
    (0x001a_ddd0, chal_ctor_a, "cFEStateChallengePopup_ctor"),
    (0x001a_de88, chal_init_a, "cFEStateChallengePopup_Init"),
    (
        0x001a_dfb8,
        chal_transition_in_a,
        "cFEStateChallengePopup_TransitionIn",
    ),
    (
        0x001a_dfe8,
        chal_on_activate_a,
        "cFEStateChallengePopup_OnActivate",
    ),
    (0x001a_e0e0, chal_update_a, "cFEStateChallengePopup_Update"),
    (
        0x001a_e100,
        chal_on_widget_notify_a,
        "cFEStateChallengePopup_OnWidgetNotify",
    ),
    (
        0x001a_e128,
        chal_on_widget_created_a,
        "cFEStateChallengePopup_OnWidgetCreated",
    ),
    (
        0x001a_e680,
        chal_apply_settings_a,
        "cFEStateChallengePopup_ApplySettings",
    ),
    (
        0x001a_e7a0,
        chal_on_widget_action_a,
        "cFEStateChallengePopup_OnWidgetAction",
    ),
    (0x001a_ebf0, chal_v32_a, "cFEStateChallengePopup_v32"),
    (
        0x001a_ec60,
        chal_set_settings_locked_a,
        "cFEStateChallengePopup_SetSettingsLocked",
    ),
    (
        0x001a_f098,
        chal_init_setting_lists_a,
        "cFEStateChallengePopup_InitSettingLists",
    ),
    (
        0x001a_f208,
        chal_update_inform_arrows_a,
        "cFEStateChallengePopup_UpdateInformArrows",
    ),
    (0x001a_f3e0, chal_v33_a, "cFEStateChallengePopup_v33"),
    (
        0x001a_f428,
        chal_on_child_event_a,
        "cFEStateChallengePopup_OnChildEvent",
    ),
    (0x001a_f470, chal_v31_a, "cFEStateChallengePopup_v31"),
    (
        0x001a_f568,
        chal_show_waiting_a,
        "cFEStateChallengePopup_ShowWaitingForChallenge",
    ),
    (
        0x001a_f688,
        chal_show_set_options_a,
        "cFEStateChallengePopup_ShowSetOptions",
    ),
    (
        0x001a_f728,
        chal_fill_challenge_text_a,
        "cFEStateChallengePopup_FillChallengeText",
    ),
    (0x001b_a3e0, cs2_ctor_a, "cFEStateCreateStep2_ctor"),
    (0x001b_a428, cs2_init_a, "cFEStateCreateStep2_Init"),
    (0x001b_a4e0, cs2_update_a, "cFEStateCreateStep2_Update"),
    (
        0x001b_a500,
        cs2_on_widget_created_a,
        "cFEStateCreateStep2_OnWidgetCreated",
    ),
    (
        0x001b_a618,
        cs2_on_widget_action_a,
        "cFEStateCreateStep2_OnWidgetAction",
    ),
    (0x001b_a8b8, cs2_v25_a, "cFEStateCreateStep2_v25"),
    (
        0x001b_a9f8,
        cs2_submit_account_a,
        "cFEStateCreateStep2_SubmitAccount",
    ),
    (
        0x001b_aa88,
        cs2_on_child_event_a,
        "cFEStateCreateStep2_OnChildEvent",
    ),
    (0x001b_ab28, cs2_v31_a, "cFEStateCreateStep2_v31"),
    (
        0x001b_ac90,
        cs2_on_submit_result_a,
        "cFEStateCreateStep2_OnSubmitResult",
    ),
    (
        0x001b_ade8,
        cs2_on_error_popup_event_a,
        "cFEStateCreateStep2_OnErrorPopupEvent",
    ),
    (
        0x001b_aed8,
        cs2_on_created_popup_event_a,
        "cFEStateCreateStep2_OnCreatedPopupEvent",
    ),
    (
        0x001b_b098,
        cs2_on_age_popup_event_a,
        "cFEStateCreateStep2_OnAgePopupEvent",
    ),
    (
        0x001b_b0e8,
        cs2_on_parent_email_entered_a,
        "cFEStateCreateStep2_OnParentEmailEntered",
    ),
    (
        0x001b_b158,
        cs2_on_save_account_answer_a,
        "cFEStateCreateStep2_OnSaveAccountAnswer",
    ),
    (
        0x001b_b2d0,
        cs2_set_month_selection_a,
        "cFEStateCreateStep2_SetMonthSelection",
    ),
    (
        0x001b_b340,
        cs2_set_day_selection_a,
        "cFEStateCreateStep2_SetDaySelection",
    ),
    (
        0x001b_b3b0,
        cs2_set_year_selection_a,
        "cFEStateCreateStep2_SetYearSelection",
    ),
    (
        0x001b_b440,
        cs2_set_gender_selection_a,
        "cFEStateCreateStep2_SetGenderSelection",
    ),
    (
        0x001b_b4b0,
        cs2_set_legal_selection_a,
        "cFEStateCreateStep2_SetLegalSelection",
    ),
    (
        0x001b_b520,
        cs2_fill_gender_list_a,
        "cFEStateCreateStep2_FillGenderList",
    ),
    (
        0x001b_b5d0,
        cs2_fill_month_list_a,
        "cFEStateCreateStep2_FillMonthList",
    ),
    (
        0x001b_b798,
        cs2_fill_year_list_a,
        "cFEStateCreateStep2_FillYearList",
    ),
    (
        0x001b_b840,
        cs2_fill_day_list_a,
        "cFEStateCreateStep2_FillDayList",
    ),
    (
        0x001b_b968,
        cs2_is_leap_year_a,
        "cFEStateCreateStep2_IsLeapYear",
    ),
    (
        0x001b_b9b0,
        cs2_get_days_in_month_a,
        "cFEStateCreateStep2_GetDaysInMonth",
    ),
    (
        0x001b_ba18,
        cs2_is_email_format_valid_a,
        "cFEStateCreateStep2_IsEmailFormatValid",
    ),
    (
        0x001b_baa8,
        cs2_validate_fields_a,
        "cFEStateCreateStep2_ValidateFields",
    ),
    (0x001b_bac8, cs2_check_age_a, "cFEStateCreateStep2_CheckAge"),
    (
        0x001b_bc40,
        cs2_check_legal_accepted_a,
        "cFEStateCreateStep2_CheckLegalAccepted",
    ),
    (0x001c_5018, news_ctor_a, "cFEStateNetNews_ctor"),
    (0x001c_5058, news_ctor_2_a, "cFEStateNetNews_ctor_2"),
    (0x001c_5098, news_init_a, "cFEStateNetNews_Init"),
    (0x001c_5108, news_v32_a, "cFEStateNetNews_v32"),
    (0x001c_5178, news_update_a, "cFEStateNetNews_Update"),
    (
        0x001c_5198,
        news_transition_in_a,
        "cFEStateNetNews_TransitionIn",
    ),
    (
        0x001c_5310,
        news_on_widget_created_a,
        "cFEStateNetNews_OnWidgetCreated",
    ),
    (
        0x001c_5368,
        news_on_widget_action_a,
        "cFEStateNetNews_OnWidgetAction",
    ),
    (
        0x001c_5420,
        news_on_widget_notify_a,
        "cFEStateNetNews_OnWidgetNotify",
    ),
    (0x001c_5430, news_v31_a, "cFEStateNetNews_v31"),
    (0x001c_5540, news_v25_a, "cFEStateNetNews_v25"),
];

// --- Boundary tests: each candidate against its generated twin ---------------------------------
//
// Every callee (the UI library, lobby/buddy managers, string helpers and the other functions of
// this unit) is a gated fake in its override slot: it journals the whole registers its callee
// reads, answers from the call index and the fixture seed, clobbers the caller-saved registers,
// can mutate live words (so a reread order that differs from the old body shows), and can unwind
// at a chosen call. Virtual calls go to synthetic tables at `fakes::FAKE` targets (recorded by
// the oracle's own call log). Fixtures live in this unit's data range.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3};

    const DATA: u32 = 0x0118_0000;
    const GATE: u32 = 0x0118_f000;
    const MAGIC: u32 = 0x4e31_3507;

    const THIS: u32 = DATA;
    const THIS_TABLE: u32 = DATA + 0x0800;
    const PARENT: u32 = DATA + 0x0900;
    const PARENT_TABLE: u32 = DATA + 0x0a00;
    const ENGINE_A: u32 = DATA + 0x0b00;
    const ENGINE_B: u32 = DATA + 0x0c00;
    const SCREEN_A: u32 = DATA + 0x0d00;
    const SCREEN_B: u32 = DATA + 0x0e00;
    const HOLDER: u32 = DATA + 0x0f00;
    const LOBBY: u32 = DATA + 0x1000;
    const APP: u32 = DATA + 0x1400;
    const LOCALE: u32 = DATA + 0x1500;
    const LOCALE_TABLE: u32 = DATA + 0x1600;
    const KEYBOARD: u32 = DATA + 0x1700;
    const POPUP: u32 = DATA + 0x1c00;
    const BUDDY: u32 = DATA + 0x2000;
    const IFACE: u32 = DATA + 0x2100;
    const IFACE_TABLE: u32 = DATA + 0x2200;
    const SETTINGS: u32 = DATA + 0x2300;
    const LIB: u32 = DATA + 0x2400;
    const PRESET_A: u32 = DATA + 0x2500;
    const PRESET_B: u32 = DATA + 0x2540;
    const ACCOUNT_B: u32 = DATA + 0x2600;
    const WIDGET: u32 = DATA + 0x2800;
    const WIDGET_TABLE: u32 = DATA + 0x4800;
    const MESSAGES: u32 = DATA + 0x4900;
    const BUDDY_ITEMS: u32 = DATA + 0x4a00;
    const MSG_TABLE: u32 = DATA + 0x4b00;
    const VEC_A: u32 = DATA + 0x4c00;
    const STRINGS: u32 = DATA + 0x4e00;
    const NEW_OBJECTS: u32 = DATA + 0x5000;
    const TEXT_COPY: u32 = DATA + 0x5800;
    const SCRATCH: u32 = DATA + 0x5c00;
    const MUT: u32 = DATA + 0x7000;
    const CONTROL: u32 = DATA + 0x7800;
    const JOURNAL: u32 = DATA + 0x8000;

    const CALL_COUNT: u32 = CONTROL;
    const SEED: u32 = CONTROL + 4;
    const UNWIND_AT: u32 = CONTROL + 8;
    const ALLOC_COUNT: u32 = CONTROL + 12;
    const MUT_COUNT: u32 = CONTROL + 16;
    const RESULT: u32 = CONTROL + 24;
    const MAX_CALLS: u32 = 64;
    /// What a pointer into the live stack window is journaled as.
    const STACK_MARK: u64 = 0x57ac_0000_0000_0000;

    // The ELF's real addresses of the race/setting globals the typed code reads.
    const SETTING_AI: u32 = 0x0053_4b34;
    const MODE_BYTE: u32 = 0x0053_5c12;
    const OPTION_WORD: u32 = 0x0053_08b8 + 0x18;
    const SAVED_OPTIONS: u32 = 0x0053_08d0;
    const GLOBAL_AI: u32 = 0x004a_4e8c;
    const GLOBAL_BUDDY: u32 = 0x004a_3328;
    const GLOBAL_LOBBY: u32 = 0x004a_3028;
    const GLOBAL_APP: u32 = 0x004a_28a8;

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
            }
        };
    }

    gated_fakes!(
        (
            fake_00144bf0,
            ee::s01::OVERRIDE_00144BF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4bf0
        ),
        (
            fake_00144c98,
            ee::s01::OVERRIDE_00144C98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4c98
        ),
        (
            fake_00144d98,
            ee::s01::OVERRIDE_00144D98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4d98
        ),
        (
            fake_00144df0,
            ee::s01::OVERRIDE_00144DF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4df0
        ),
        (
            fake_001451e8,
            ee::s01::OVERRIDE_001451E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_51e8
        ),
        (
            fake_00145340,
            ee::s01::OVERRIDE_00145340,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5340
        ),
        (
            fake_0014dc80,
            ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_00186610,
            ee::s02::OVERRIDE_00186610,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0018_6610
        ),
        (
            fake_001a77a0,
            ee::s03::OVERRIDE_001A77A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_77a0
        ),
        (
            fake_001a7848,
            ee::s03::OVERRIDE_001A7848,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7848
        ),
        (
            fake_001a7970,
            ee::s03::OVERRIDE_001A7970,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7970
        ),
        (
            fake_001a7b20,
            ee::s03::OVERRIDE_001A7B20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7b20
        ),
        (
            fake_001a7b40,
            ee::s03::OVERRIDE_001A7B40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7b40
        ),
        (
            fake_001a7bb0,
            ee::s03::OVERRIDE_001A7BB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7bb0
        ),
        (
            fake_001a7bb8,
            ee::s03::OVERRIDE_001A7BB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7bb8
        ),
        (
            fake_001a7d10,
            ee::s03::OVERRIDE_001A7D10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7d10
        ),
        (
            fake_001a7d40,
            ee::s03::OVERRIDE_001A7D40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7d40
        ),
        (
            fake_001a7d90,
            ee::s03::OVERRIDE_001A7D90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7d90
        ),
        (
            fake_001a7dd8,
            ee::s03::OVERRIDE_001A7DD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7dd8
        ),
        (
            fake_001a7ed8,
            ee::s03::OVERRIDE_001A7ED8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7ed8
        ),
        (
            fake_001a7f78,
            ee::s03::OVERRIDE_001A7F78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7f78
        ),
        (
            fake_001a81f0,
            ee::s03::OVERRIDE_001A81F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_81f0
        ),
        (
            fake_001a83d8,
            ee::s03::OVERRIDE_001A83D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_83d8
        ),
        (
            fake_001a8500,
            ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            ee::s03::OVERRIDE_001A85D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_85d0
        ),
        (
            fake_001a8768,
            ee::s03::OVERRIDE_001A8768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8768
        ),
        (
            fake_001a8770,
            ee::s03::OVERRIDE_001A8770,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8770
        ),
        (
            fake_001a87d0,
            ee::s03::OVERRIDE_001A87D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_87d0
        ),
        (
            fake_001a8918,
            ee::s03::OVERRIDE_001A8918,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8918
        ),
        (
            fake_001a8a40,
            ee::s03::OVERRIDE_001A8A40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8a40
        ),
        (
            fake_001a8e40,
            ee::s03::OVERRIDE_001A8E40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8e40
        ),
        (
            fake_001a9090,
            ee::s03::OVERRIDE_001A9090,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9090
        ),
        (
            fake_001a97b8,
            ee::s03::OVERRIDE_001A97B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_97b8
        ),
        (
            fake_001a9930,
            ee::s03::OVERRIDE_001A9930,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9930
        ),
        (
            fake_001a9a18,
            ee::s03::OVERRIDE_001A9A18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9a18
        ),
        (
            fake_001a9b58,
            ee::s03::OVERRIDE_001A9B58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9b58
        ),
        (
            fake_001a9bc0,
            ee::s03::OVERRIDE_001A9BC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9bc0
        ),
        (
            fake_001a9c50,
            ee::s03::OVERRIDE_001A9C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9c50
        ),
        (
            fake_001ab108,
            ee::s03::OVERRIDE_001AB108,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_b108
        ),
        (
            fake_001ab178,
            ee::s03::OVERRIDE_001AB178,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_b178
        ),
        (
            fake_001ad130,
            ee::s03::OVERRIDE_001AD130,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_d130
        ),
        (
            fake_001addd0,
            ee::s03::OVERRIDE_001ADDD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_ddd0
        ),
        (
            fake_001ade88,
            ee::s03::OVERRIDE_001ADE88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_de88
        ),
        (
            fake_001adfb8,
            ee::s03::OVERRIDE_001ADFB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_dfb8
        ),
        (
            fake_001adfe8,
            ee::s03::OVERRIDE_001ADFE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_dfe8
        ),
        (
            fake_001ae0e0,
            ee::s03::OVERRIDE_001AE0E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_e0e0
        ),
        (
            fake_001ae100,
            ee::s03::OVERRIDE_001AE100,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_e100
        ),
        (
            fake_001ae128,
            ee::s03::OVERRIDE_001AE128,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_e128
        ),
        (
            fake_001ae680,
            ee::s03::OVERRIDE_001AE680,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_e680
        ),
        (
            fake_001ae7a0,
            ee::s03::OVERRIDE_001AE7A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_e7a0
        ),
        (
            fake_001aebf0,
            ee::s03::OVERRIDE_001AEBF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_ebf0
        ),
        (
            fake_001aec60,
            ee::s03::OVERRIDE_001AEC60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_ec60
        ),
        (
            fake_001af098,
            ee::s03::OVERRIDE_001AF098,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f098
        ),
        (
            fake_001af208,
            ee::s03::OVERRIDE_001AF208,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f208
        ),
        (
            fake_001af3e0,
            ee::s03::OVERRIDE_001AF3E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f3e0
        ),
        (
            fake_001af428,
            ee::s03::OVERRIDE_001AF428,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f428
        ),
        (
            fake_001af470,
            ee::s03::OVERRIDE_001AF470,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f470
        ),
        (
            fake_001af568,
            ee::s03::OVERRIDE_001AF568,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f568
        ),
        (
            fake_001af688,
            ee::s03::OVERRIDE_001AF688,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f688
        ),
        (
            fake_001af728,
            ee::s03::OVERRIDE_001AF728,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f728
        ),
        (
            fake_001af930,
            ee::s03::OVERRIDE_001AF930,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_f930
        ),
        (
            fake_001afa60,
            ee::s03::OVERRIDE_001AFA60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_fa60
        ),
        (
            fake_001afd88,
            ee::s03::OVERRIDE_001AFD88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_fd88
        ),
        (
            fake_001b0f60,
            ee::s03::OVERRIDE_001B0F60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_0f60
        ),
        (
            fake_001b6ed0,
            ee::s03::OVERRIDE_001B6ED0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_6ed0
        ),
        (
            fake_001b88f0,
            ee::s03::OVERRIDE_001B88F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_88f0
        ),
        (
            fake_001ba3e0,
            ee::s03::OVERRIDE_001BA3E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a3e0
        ),
        (
            fake_001ba428,
            ee::s03::OVERRIDE_001BA428,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a428
        ),
        (
            fake_001ba4e0,
            ee::s03::OVERRIDE_001BA4E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a4e0
        ),
        (
            fake_001ba500,
            ee::s03::OVERRIDE_001BA500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a500
        ),
        (
            fake_001ba618,
            ee::s03::OVERRIDE_001BA618,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a618
        ),
        (
            fake_001ba8b8,
            ee::s03::OVERRIDE_001BA8B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a8b8
        ),
        (
            fake_001ba9f8,
            ee::s03::OVERRIDE_001BA9F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a9f8
        ),
        (
            fake_001baa88,
            ee::s03::OVERRIDE_001BAA88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_aa88
        ),
        (
            fake_001bab28,
            ee::s03::OVERRIDE_001BAB28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ab28
        ),
        (
            fake_001bac90,
            ee::s03::OVERRIDE_001BAC90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ac90
        ),
        (
            fake_001bade8,
            ee::s03::OVERRIDE_001BADE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ade8
        ),
        (
            fake_001baed8,
            ee::s03::OVERRIDE_001BAED8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_aed8
        ),
        (
            fake_001bb098,
            ee::s03::OVERRIDE_001BB098,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b098
        ),
        (
            fake_001bb0e8,
            ee::s03::OVERRIDE_001BB0E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b0e8
        ),
        (
            fake_001bb158,
            ee::s03::OVERRIDE_001BB158,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b158
        ),
        (
            fake_001bb2d0,
            ee::s03::OVERRIDE_001BB2D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b2d0
        ),
        (
            fake_001bb340,
            ee::s03::OVERRIDE_001BB340,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b340
        ),
        (
            fake_001bb3b0,
            ee::s03::OVERRIDE_001BB3B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b3b0
        ),
        (
            fake_001bb440,
            ee::s03::OVERRIDE_001BB440,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b440
        ),
        (
            fake_001bb4b0,
            ee::s03::OVERRIDE_001BB4B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b4b0
        ),
        (
            fake_001bb520,
            ee::s03::OVERRIDE_001BB520,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b520
        ),
        (
            fake_001bb5d0,
            ee::s03::OVERRIDE_001BB5D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b5d0
        ),
        (
            fake_001bb798,
            ee::s03::OVERRIDE_001BB798,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b798
        ),
        (
            fake_001bb840,
            ee::s03::OVERRIDE_001BB840,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b840
        ),
        (
            fake_001bb968,
            ee::s03::OVERRIDE_001BB968,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b968
        ),
        (
            fake_001bb9b0,
            ee::s03::OVERRIDE_001BB9B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_b9b0
        ),
        (
            fake_001bba18,
            ee::s03::OVERRIDE_001BBA18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ba18
        ),
        (
            fake_001bbaa8,
            ee::s03::OVERRIDE_001BBAA8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_baa8
        ),
        (
            fake_001bbac8,
            ee::s03::OVERRIDE_001BBAC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_bac8
        ),
        (
            fake_001bbc40,
            ee::s03::OVERRIDE_001BBC40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_bc40
        ),
        (
            fake_001bbd08,
            ee::s03::OVERRIDE_001BBD08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_bd08
        ),
        (
            fake_001c0418,
            ee::s03::OVERRIDE_001C0418,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_0418
        ),
        (
            fake_001c1c50,
            ee::s03::OVERRIDE_001C1C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_1c50
        ),
        (
            fake_001c5018,
            ee::s03::OVERRIDE_001C5018,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5018
        ),
        (
            fake_001c5058,
            ee::s03::OVERRIDE_001C5058,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5058
        ),
        (
            fake_001c5098,
            ee::s03::OVERRIDE_001C5098,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5098
        ),
        (
            fake_001c5108,
            ee::s03::OVERRIDE_001C5108,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5108
        ),
        (
            fake_001c5178,
            ee::s03::OVERRIDE_001C5178,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5178
        ),
        (
            fake_001c5198,
            ee::s03::OVERRIDE_001C5198,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5198
        ),
        (
            fake_001c5310,
            ee::s03::OVERRIDE_001C5310,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5310
        ),
        (
            fake_001c5368,
            ee::s03::OVERRIDE_001C5368,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5368
        ),
        (
            fake_001c5420,
            ee::s03::OVERRIDE_001C5420,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5420
        ),
        (
            fake_001c5430,
            ee::s03::OVERRIDE_001C5430,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5430
        ),
        (
            fake_001c5540,
            ee::s03::OVERRIDE_001C5540,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5540
        ),
        (
            fake_001c55f8,
            ee::s03::OVERRIDE_001C55F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_55f8
        ),
        (
            fake_001c5750,
            ee::s03::OVERRIDE_001C5750,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5750
        ),
        (
            fake_001c57c0,
            ee::s03::OVERRIDE_001C57C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_57c0
        ),
        (
            fake_001ce3c8,
            ee::s04::OVERRIDE_001CE3C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_e3c8
        ),
        (
            fake_001ce468,
            ee::s04::OVERRIDE_001CE468,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_e468
        ),
        (
            fake_001da510,
            ee::s04::OVERRIDE_001DA510,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a510
        ),
        (
            fake_001da528,
            ee::s04::OVERRIDE_001DA528,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a528
        ),
        (
            fake_001da530,
            ee::s04::OVERRIDE_001DA530,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a530
        ),
        (
            fake_001db918,
            ee::s04::OVERRIDE_001DB918,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b918
        ),
        (
            fake_0025b6d8,
            ee::s06::OVERRIDE_0025B6D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b6d8
        ),
        (
            fake_0025b800,
            ee::s06::OVERRIDE_0025B800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b800
        ),
        (
            fake_0025b9c8,
            ee::s06::OVERRIDE_0025B9C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b9c8
        ),
        (
            fake_0025c610,
            ee::s06::OVERRIDE_0025C610,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_c610
        ),
        (
            fake_0025e0c8,
            ee::s06::OVERRIDE_0025E0C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_e0c8
        ),
        (
            fake_0025e6d0,
            ee::s06::OVERRIDE_0025E6D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_e6d0
        ),
        (
            fake_0025f4c0,
            ee::s06::OVERRIDE_0025F4C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f4c0
        ),
        (
            fake_0025f628,
            ee::s06::OVERRIDE_0025F628,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f628
        ),
        (
            fake_00260f10,
            ee::s06::OVERRIDE_00260F10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_0f10
        ),
        (
            fake_00260f80,
            ee::s06::OVERRIDE_00260F80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_0f80
        ),
        (
            fake_002613c8,
            ee::s06::OVERRIDE_002613C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_13c8
        ),
        (
            fake_00261408,
            ee::s06::OVERRIDE_00261408,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_1408
        ),
        (
            fake_00261460,
            ee::s06::OVERRIDE_00261460,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_1460
        ),
        (
            fake_00262690,
            ee::s07::OVERRIDE_00262690,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2690
        ),
        (
            fake_00262768,
            ee::s07::OVERRIDE_00262768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2768
        ),
        (
            fake_00262938,
            ee::s07::OVERRIDE_00262938,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2938
        ),
        (
            fake_002635a8,
            ee::s07::OVERRIDE_002635A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_35a8
        ),
        (
            fake_00263630,
            ee::s07::OVERRIDE_00263630,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_3630
        ),
        (
            fake_002c26d0,
            ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
        ),
        (
            fake_00317670,
            ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ),
        (
            fake_00317d70,
            ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7d70
        ),
        (
            fake_00317e50,
            ee::s10::OVERRIDE_00317E50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e50
        ),
        (
            fake_00317e98,
            ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e98
        ),
        (
            fake_00317fe8,
            ee::s10::OVERRIDE_00317FE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7fe8
        ),
        (
            fake_003180b8,
            ee::s10::OVERRIDE_003180B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_80b8
        ),
        (
            fake_00318260,
            ee::s10::OVERRIDE_00318260,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260
        ),
        (
            fake_003182d8,
            ee::s10::OVERRIDE_003182D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_82d8
        ),
        (
            fake_003184e8,
            ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ),
        (
            fake_00318c18,
            ee::s10::OVERRIDE_00318C18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8c18
        ),
        (
            fake_00318e68,
            ee::s10::OVERRIDE_00318E68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8e68
        ),
        (
            fake_00397cc0,
            ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039a3f8,
            ee::s13::OVERRIDE_0039A3F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a3f8
        ),
        (
            fake_0039a568,
            ee::s13::OVERRIDE_0039A568,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a568
        ),
        (
            fake_0039a670,
            ee::s13::OVERRIDE_0039A670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a670
        ),
        (
            fake_0039a738,
            ee::s13::OVERRIDE_0039A738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a738
        ),
        (
            fake_0039a768,
            ee::s13::OVERRIDE_0039A768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a768
        ),
        (
            fake_0039a7a8,
            ee::s13::OVERRIDE_0039A7A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a7a8
        ),
        (
            fake_0039a7f0,
            ee::s13::OVERRIDE_0039A7F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a7f0
        ),
        (
            fake_0039a8d8,
            ee::s13::OVERRIDE_0039A8D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a8d8
        ),
        (
            fake_0039b960,
            ee::s13::OVERRIDE_0039B960,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b960
        ),
        (
            fake_0039c870,
            ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c870
        ),
        (
            fake_0039d860,
            ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ),
        (
            fake_0039f290,
            ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ),
        (
            fake_0039f320,
            ee::s13::OVERRIDE_0039F320,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f320
        ),
        (
            fake_0039f600,
            ee::s13::OVERRIDE_0039F600,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f600
        ),
        (
            fake_0039f698,
            ee::s13::OVERRIDE_0039F698,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f698
        ),
        (
            fake_003a0c50,
            ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a0e90,
            ee::s13::OVERRIDE_003A0E90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0e90
        ),
        (
            fake_003a1000,
            ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_003a1310,
            ee::s13::OVERRIDE_003A1310,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1310
        ),
        (
            fake_003a18c0,
            ee::s13::OVERRIDE_003A18C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_18c0
        ),
        (
            fake_003a19f8,
            ee::s13::OVERRIDE_003A19F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_19f8
        ),
        (
            fake_0041610c,
            ee::s15::OVERRIDE_0041610C,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_610c
        ),
        (
            fake_004162d0,
            ee::s15::OVERRIDE_004162D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_62d0
        ),
        (
            fake_004166f4,
            ee::s15::OVERRIDE_004166F4,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_66f4
        ),
        (
            fake_00416810,
            ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6810
        ),
        (
            fake_00417828,
            ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
        (
            fake_0041aa88,
            ee::s15::OVERRIDE_0041AA88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_aa88
        ),
    );
    fn lanes(target: u32) -> u8 {
        match target {
            0x00144bf0 => 0x00,
            0x00144c98 => 0x00,
            0x00144d98 => 0x02,
            0x00144df0 => 0x03,
            0x001451e8 => 0x03,
            0x00145340 => 0x00,
            0x0014dc80 => 0x00,
            0x0014dd58 => 0x0a,
            0x00186610 => 0x0b,
            0x001a7dd8 => 0x0f,
            0x001a7ed8 => 0x03,
            0x001a7f78 => 0x0f,
            0x001a81f0 => 0xe9,
            0x001a83d8 => 0xff,
            0x001a8500 => 0x07,
            0x001a85d0 => 0x0b,
            0x001a8768 => 0x00,
            0x001a8770 => 0x0f,
            0x001a87d0 => 0x0f,
            0x001a8918 => 0x07,
            0x001a8a40 => 0x0f,
            0x001a8e40 => 0x0f,
            0x001a9090 => 0x7f,
            0x001a97b8 => 0x07,
            0x001a9930 => 0xf9,
            0x001a9a18 => 0x0e,
            0x001a9b58 => 0x01,
            0x001a9bc0 => 0xff,
            0x001a9c50 => 0x09,
            0x001ab108 => 0xf9,
            0x001ab178 => 0xfb,
            0x001ad130 => 0x03,
            0x001ae680 => 0x09,
            0x001aec60 => 0x0b,
            0x001af098 => 0x0b,
            0x001af208 => 0x0f,
            0x001af568 => 0xf9,
            0x001af688 => 0x09,
            0x001af728 => 0x0f,
            0x001af930 => 0x09,
            0x001afa60 => 0xff,
            0x001afd88 => 0xfb,
            0x001b0f60 => 0x03,
            0x001b6ed0 => 0xff,
            0x001b88f0 => 0x07,
            0x001ba9f8 => 0xfb,
            0x001bac90 => 0xfb,
            0x001bade8 => 0xc7,
            0x001baed8 => 0x0f,
            0x001bb098 => 0xf7,
            0x001bb0e8 => 0xf7,
            0x001bb158 => 0xf7,
            0x001bb2d0 => 0x01,
            0x001bb340 => 0x01,
            0x001bb3b0 => 0xf9,
            0x001bb440 => 0x01,
            0x001bb4b0 => 0x01,
            0x001bb520 => 0x0e,
            0x001bb5d0 => 0x0a,
            0x001bb798 => 0xfe,
            0x001bb840 => 0xff,
            0x001bb968 => 0x02,
            0x001bb9b0 => 0x06,
            0x001bbaa8 => 0xf9,
            0x001bbac8 => 0xfb,
            0x001bbc40 => 0xf9,
            0x001bbd08 => 0x07,
            0x001c0418 => 0x03,
            0x001c1c50 => 0x03,
            0x001c55f8 => 0x09,
            0x001c5750 => 0x0f,
            0x001c57c0 => 0x07,
            0x001ce3c8 => 0x0f,
            0x001ce468 => 0x03,
            0x001da510 => 0x0f,
            0x001da528 => 0x03,
            0x001da530 => 0x07,
            0x001db918 => 0x0f,
            0x0025b6d8 => 0xe3,
            0x0025b800 => 0x09,
            0x0025b9c8 => 0xf3,
            0x0025c610 => 0x21,
            0x0025e0c8 => 0x23,
            0x0025e6d0 => 0x2f,
            0x0025f4c0 => 0x0f,
            0x0025f628 => 0x27,
            0x00260f10 => 0x0d,
            0x00260f80 => 0x00,
            0x002613c8 => 0x01,
            0x00261408 => 0x01,
            0x00261460 => 0x01,
            0x00262690 => 0x27,
            0x00262768 => 0x3f,
            0x00262938 => 0x01,
            0x002635a8 => 0x0b,
            0x00263630 => 0x03,
            0x002c26d0 => 0xff,
            0x00317670 => 0x01,
            0x00317d70 => 0x0d,
            0x00317e50 => 0x0d,
            0x00317e98 => 0x0d,
            0x00317fe8 => 0x0f,
            0x003180b8 => 0x0d,
            0x00318260 => 0x0f,
            0x003182d8 => 0x0f,
            0x003184e8 => 0x0f,
            0x00318c18 => 0x0f,
            0x00318e68 => 0x0f,
            0x00397cc0 => 0x0f,
            0x0039a3f8 => 0x07,
            0x0039a568 => 0x0f,
            0x0039a670 => 0x0f,
            0x0039a738 => 0x01,
            0x0039a768 => 0x07,
            0x0039a7a8 => 0x03,
            0x0039a7f0 => 0x0f,
            0x0039a8d8 => 0x03,
            0x0039b960 => 0x0b,
            0x0039c870 => 0x0f,
            0x0039d860 => 0x03,
            0x0039f290 => 0x03,
            0x0039f320 => 0x0f,
            0x0039f600 => 0x09,
            0x0039f698 => 0x09,
            0x003a0c50 => 0x0f,
            0x003a0e90 => 0x0f,
            0x003a1000 => 0x0b,
            0x003a1310 => 0x03,
            0x003a18c0 => 0x0f,
            0x003a19f8 => 0x0f,
            0x0041610c => 0x0f,
            0x004162d0 => 0x0f,
            0x004166f4 => 0x07,
            0x00416810 => 0x07,
            0x00417828 => 0xff,
            0x0041aa88 => 0x0f,
            _ => 0x0f,
        }
    }

    fn hash_of(literal: u32) -> u32 {
        0x4000_0000 | (literal & 0x00ff_ffff)
    }

    fn widget(index: u32) -> u32 {
        WIDGET + 0x400 * (index & 7)
    }

    fn mark(value: u64) -> u64 {
        if (difftest::SP - 0x4000..difftest::SP).contains(&(value as u32)) {
            STACK_MARK
        } else {
            value
        }
    }

    fn c_string_length(c: &mut Cpu, address: u32) -> u64 {
        let mut n = 0u32;
        while n < 0x80 && c.bus.read8(address.wrapping_add(n)) != 0 {
            n += 1;
        }
        n as u64
    }

    /// The callee-side effects the old body and the typed one read back (all deterministic).
    fn effects(c: &mut Cpu, target: u32, n: u32, a: [u64; 4]) {
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (target as u64) << 8 ^ n as u64);
        match target {
            // `out` byte of the list box value search.
            UI_LIST_FIND_ITEM_BY_VALUE => {
                c.bus.write8(a[2] as u32, (h % 13) as u8);
            }
            // The copy constructor points the string at the fixture text.
            BX_STRING_CTOR_COPY
                if (difftest::SP - 0x4000..difftest::SP).contains(&(a[0] as u32)) =>
            {
                c.bus.write32(a[0] as u32, TEXT_COPY);
            }
            BX_STRING_SET_AT => {
                let data = c.bus.read32(a[0] as u32);
                c.bus.write8(data.wrapping_add(a[1] as u32), a[2] as u8);
            }
            STR_CPY | STR_CAT => {
                let mut destination = a[0] as u32;
                if target == STR_CAT {
                    while c.bus.read8(destination) != 0 {
                        destination += 1;
                    }
                }
                for i in 0..0x40u32 {
                    let byte = c.bus.read8((a[1] as u32).wrapping_add(i));
                    c.bus.write8(destination.wrapping_add(i), byte);
                    if byte == 0 {
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    fn answer(c: &mut Cpu, target: u32, n: u32, a: [u64; 4]) -> u64 {
        let seed = c.bus.read32(SEED);
        let h = fakes::mix((seed as u64) << 40 ^ (target as u64) << 8 ^ n as u64);
        match target {
            STR_HASH => hash_of(a[0] as u32) as u64,
            UI_FIND_OBJECT => {
                if h % 7 == 0 {
                    0
                } else {
                    widget(((a[1] as u32) >> 4) ^ seed) as u64
                }
            }
            ALLOC_NAMED => {
                let k = c.bus.read32(ALLOC_COUNT);
                c.bus.write32(ALLOC_COUNT, k + 1);
                (NEW_OBJECTS + 0x100 * (k & 7)) as u64
            }
            UI_CREATE_SCREEN => {
                if h % 4 == 0 {
                    0
                } else {
                    SCREEN_B as u64
                }
            }
            BE_GET_INSTANCE => LIB as u64,
            BE_GET_INTERFACE => {
                if a[1] == 7 {
                    SETTINGS as u64
                } else {
                    IFACE as u64
                }
            }
            NET_STATE_GET_POPUP => POPUP as u64,
            BUDDY_IS_CONNECTED => ((seed >> 2) & 1) as u64,
            BUDDY_GET_MESSAGE_COUNT => ((seed / 4) % 4) as u64,
            BUDDY_GET_MESSAGE => {
                if h % 5 == 0 {
                    0
                } else {
                    (BUDDY_ITEMS + 0x40 * (a[1] as u32 & 3)) as u64
                }
            }
            STR_CASE_CMP => h & 1,
            UI_LIST_GET_SELECTED_VALUE => [0, 1, 2, 3, 0x1_0000_0001][(h % 5) as usize],
            STR_LEN => c_string_length(c, a[0] as u32),
            // Short months keep the day-list loop (two guest calls per day) well inside the call budget.
            CS2_GET_DAYS_IN_MONTH => h % 5,
            CS2_IS_LEAP_YEAR => h & 1,
            CS2_CHECK_LEGAL_ACCEPTED => [0, 1, 2, 0x1_0000_0000][(h % 4) as usize],
            CS2_VALIDATE_FIELDS => [0, 1][(h & 1) as usize],
            NET_STATE_HANDLE_NET_EVENT => 0x1234_5678_0000_0000 | (h as u32) as u64,
            BE_NEW_RACE_GET_TRACK_PEAK => [0, 1, 2, 3, 0x1_0000_0001][(h % 5) as usize],
            BX_STRING_FIND_CHAR => {
                let data = c.bus.read32(a[0] as u32);
                let mut found = u64::MAX;
                for i in (a[2] as u32)..0x20 {
                    if c.bus.read8(data.wrapping_add(i)) == a[1] as u8 {
                        found = i as u64;
                        break;
                    }
                }
                found
            }
            LOBBY_LOOKUP_USER | LOBBY_SEND_CHALLENGE | LOBBY_CANCEL_CHALLENGE => h,
            _ => (SCRATCH + (h as u32 & 0x3f0)) as u64,
        }
    }

    fn mutate(c: &mut Cpu, n: u32) {
        let count = c.bus.read32(MUT_COUNT);
        let seed = c.bus.read32(SEED) as u64;
        for i in 0..count {
            let at = MUT + 12 * i;
            let (address, first, second) =
                (c.bus.read32(at), c.bus.read32(at + 4), c.bus.read32(at + 8));
            let pick = fakes::mix(seed << 16 ^ (n as u64) << 4 ^ i as u64) & 1;
            c.bus
                .write32(address, if pick == 0 { first } else { second });
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let record = JOURNAL + n * 0x60;
        c.bus.write32(record, target);
        let mask = lanes(target);
        let registers = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, register) in registers.into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                let value = mark(c.g[register][0]);
                c.bus.write64(record + 8 + 8 * i as u32, value);
            }
        }
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        effects(c, target, n, args);
        fakes::fake_call(c, target);
        let value = answer(c, target, n, args);
        mutate(c, n);
        let seed = c.bus.read32(SEED) as u64;
        for (i, register) in registers.into_iter().enumerate() {
            c.g[register][0] =
                fakes::mix(seed << 48 ^ (target as u64) << 16 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// A vtable at `base`: `{ i16 delta; i16; fn }` entries at the given offsets, every function a
    /// distinct synthetic target (so a wrong slot or receiver shows in the oracle's call log).
    fn table(c: &mut Cpu, base: u32, id: u32, slots: &[u32]) {
        for &slot in slots {
            let delta = ((((slot / 4) % 5) as i32 - 2) * 4) as i16;
            c.bus.write16(base + slot, delta as u16);
            c.bus.write16(base + slot + 2, 0);
            c.bus.write32(
                base + slot + 4,
                fakes::FAKE + 0x100 * id + 0x10 * (slot / 8),
            );
        }
    }

    fn put_string(c: &mut Cpu, address: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(address + i as u32, byte);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    fn put_tables(c: &mut Cpu) {
        difftest::put_words(
            c,
            0x0046_30f0,
            &[
                0x001a_e0a4,
                0x001a_e074,
                0x001a_e080,
                0x001a_e068,
                0x001a_e098,
                0x001a_e08c,
            ],
        );
        difftest::put_words(
            c,
            0x0046_3280,
            &[
                0x001a_ebac,
                0x001a_ebc0,
                0x001a_ebd4,
                0x001a_ebd4,
                0x001a_e7e0,
                0x001a_ea2c,
                0x001a_ebdc,
                0x001a_ebd4,
                0x001a_ea50,
            ],
        );
        let mut event = [0x001a_f53cu32; 0x31];
        event[0] = 0x001a_f514;
        event[2] = 0x001a_f528;
        for i in [0xa, 0xb, 0xd, 0xe, 0xf, 0x29, 0x2f, 0x30] {
            event[i] = 0x001a_f4e8;
        }
        event[0xc] = 0x001a_f550;
        event[0x10] = 0x001a_f4b0;
        event[0x2d] = 0x001a_f504;
        difftest::put_words(c, 0x0046_33a0, &event);
        let mut child = [0x001b_ab10u32; 0x1f];
        child[0] = 0x001b_aaf0;
        child[0x11] = 0x001b_aac0;
        child[0x13] = 0x001b_aad0;
        child[0x14] = 0x001b_aae0;
        child[0x1e] = 0x001b_ab00;
        difftest::put_words(c, 0x0046_4a50, &child);
        difftest::put_words(
            c,
            0x0046_4af0,
            &[
                0x001b_af18,
                0x001b_af18,
                0x001b_af2c,
                0x001b_b078,
                0x001b_b078,
                0x001b_af18,
                0x001b_b078,
                0x001b_af44,
            ],
        );
    }

    fn pick<T: Copy>(seed: u32, salt: u32, items: &[T]) -> T {
        items[(fakes::mix((seed as u64) << 8 ^ salt as u64) as usize) % items.len()]
    }

    fn wide(address: u32, seed: u32) -> u64 {
        u64::from(address) | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3]
    }

    /// Register one mutation: the word at `address` flips between `first` and `second`.
    fn add_mutation(c: &mut Cpu, address: u32, first: u32, second: u32) {
        let n = c.bus.read32(MUT_COUNT);
        assert!(n < 16);
        let at = MUT + 12 * n;
        c.bus.write32(at, address);
        c.bus.write32(at + 4, first);
        c.bus.write32(at + 8, second);
        c.bus.write32(address, first);
        c.bus.write32(MUT_COUNT, n + 1);
    }

    /// The shared world: objects, tables, globals. Class setups then fix the state they read.
    fn setup_world(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        put_tables(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x7000).step_by(4) {
            c.bus.write32(DATA + offset, rng.next_u32());
        }
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(ALLOC_COUNT, 0);
        c.bus.write32(MUT_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 3 == 1 {
                1 + seed % 5
            } else {
                u32::MAX
            },
        );
        // Vtables.
        table(c, THIS_TABLE, 1, &[0x100, 0x108]);
        table(c, PARENT_TABLE, 2, &[0x88]);
        table(c, WIDGET_TABLE, 3, &[0x38, 0x40, 0x48, 0xc0, 0xc8]);
        table(c, IFACE_TABLE, 4, &[0x8]);
        table(c, MSG_TABLE, 5, &[0x8]);
        table(c, LOCALE_TABLE, 6, &[0x20]);
        // The object graph.
        c.bus.write32(THIS + 0x08, THIS_TABLE);
        c.bus.write32(THIS + 0x10, ENGINE_A);
        c.bus.write32(THIS + 0x20, PARENT);
        c.bus.write32(THIS + 0x40, SCREEN_A);
        c.bus.write32(THIS + 0x69c, KEYBOARD);
        c.bus.write32(PARENT + 0x08, PARENT_TABLE);
        for screen in [SCREEN_A, SCREEN_B] {
            c.bus.write32(screen + 0xd0, HOLDER);
        }
        c.bus.write32(HOLDER + 0x10, ENGINE_B);
        c.bus.write32(IFACE + 0xc, IFACE_TABLE);
        c.bus.write32(SETTINGS + 0xc, IFACE_TABLE);
        c.bus.write32(APP + 0x78, LIB);
        c.bus.write32(APP + 0x8c, LOCALE);
        c.bus.write32(LOCALE + 0x4, LOCALE_TABLE);
        for i in 0..8 {
            let w = widget(i);
            c.bus.write32(w + 0x08, WIDGET_TABLE);
            c.bus.write32(w + 0x38, rng.next_u32() & 0x3fff_ffff);
            c.bus
                .write32(w + 0x18, pick(seed, 100 + i, &[0u32, 7, 9, 10, 0x835]));
        }
        for i in 0..4 {
            let message = MESSAGES + 0x40 * i;
            c.bus.write32(message + 0xc, MSG_TABLE);
            c.bus.write32(message, STRINGS + 0x20 * i);
            c.bus.write32(message + 4, STRINGS + 0x80 + 0x20 * i);
            c.bus.write32(message + 8, STRINGS + 0x100 + 0x20 * i);
            let item = BUDDY_ITEMS + 0x40 * i;
            c.bus.write32(item, STRINGS + 0x20 * ((i + seed) % 4));
            c.bus.write32(item + 4, STRINGS + 0x80 + 0x20 * i);
            c.bus.write32(item + 8, STRINGS + 0x100 + 0x20 * i);
        }
        for i in 0..4 {
            put_string(
                c,
                STRINGS + 0x20 * i,
                ["alice", "bob", "alice", "carol"][i as usize],
            );
            put_string(
                c,
                STRINGS + 0x80 + 0x20 * i,
                ["txt", "png", ".x", "y"][i as usize],
            );
            put_string(
                c,
                STRINGS + 0x100 + 0x20 * i,
                ["hello", "there", "x", "yy"][i as usize],
            );
        }
        put_string(
            c,
            TEXT_COPY,
            ["a\nb\n\nc", "no break", "\n\n\nx", "x\ny\nz"][seed as usize % 4],
        );
        // Globals (gp-relative words live in the game's data).
        let buddy = if (seed >> 1) & 1 == 0 { BUDDY } else { 0 };
        c.bus.write32(GLOBAL_BUDDY, buddy);
        c.bus.write32(GLOBAL_LOBBY, LOBBY);
        c.bus.write32(GLOBAL_APP, APP);
        c.bus
            .write32(GLOBAL_AI, pick(seed, 1, &[0u32, 1, 2, 3, 4, 0x1_02]));
        c.bus
            .write32(SETTING_AI, pick(seed, 2, &[0u32, 1, 0xffff_ffff, 2]));
        c.bus.write32(MODE_BYTE & !3, 0);
        c.bus
            .write8(MODE_BYTE, pick(seed, 3, &[0u8, 1, 2, 3, 4, 5, 6, 0xff]));
        c.bus.write32(OPTION_WORD, rng.next_u32());
        c.bus.write32(SAVED_OPTIONS, rng.next_u32());
        c.bus.write32(LOBBY, pick(seed, 4, &[0u32, 1, 0x1234]));
        c.bus.write32(LOBBY + 0x80, STRINGS + 0x120);
        c.bus.write32(LOBBY + 0x98, STRINGS + 0x20);
        // The lobby's account record (what `Init` points `+0x6d0` at).
        let account = LOBBY + 0x260;
        c.bus.write32(account, STRINGS + 0x20);
        c.bus.write32(account + 4, STRINGS + 0x60);
        c.bus.write32(account + 0x10, STRINGS + 0x188);
        c.bus.write32(STRINGS + 0x180, pick(seed, 5, &[0u32, 4]));
        c.bus
            .write32(account + 0x28, pick(seed, 6, &[1u32, 2, 7, 8, 12]));
        c.bus
            .write32(account + 0x2c, pick(seed, 7, &[1u32, 15, 31, 40]));
        c.bus.write32(
            account + 0x30,
            pick(seed, 8, &[0x7c1u32, 0x7d0, 0x7d4, 0x76c]),
        );
        c.bus.write32(account + 0x34, pick(seed, 9, &[0u32, 1]));
        c.bus.write32(account + 0x40, pick(seed, 10, &[0u32, 1, 2]));
        rng
    }

    /// Standard register arguments: `a0 = this` (sometimes with a noncanonical upper word).
    fn this_register(c: &mut Cpu, seed: u32) {
        c.g[A0][0] = wide(THIS, seed);
    }

    /// The state vectors of the read-message popup: `count` messages in `VEC_A`.
    fn message_vector(c: &mut Cpu, count: u32, spare: u32, null_at: Option<u32>) {
        c.bus.write32(THIS + 0x6d8, THIS + 0x6d8 + 0x100);
        if count == 0 && spare == u32::MAX {
            for field in [0x6dc, 0x6e0, 0x6e4] {
                c.bus.write32(THIS + field, 0);
            }
            return;
        }
        c.bus.write32(THIS + 0x6dc, VEC_A);
        c.bus.write32(THIS + 0x6e0, VEC_A + 4 * count);
        c.bus
            .write32(THIS + 0x6e4, VEC_A + 4 * (count + spare.min(0x20)));
        for i in 0..count {
            let item = if null_at == Some(i) {
                0
            } else {
                MESSAGES + 0x40 * (i % 4)
            };
            c.bus.write32(VEC_A + 4 * i, item);
        }
    }

    /// The challenge popup's own fields (lists in widgets 0..4, preset table).
    fn challenge_state(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        c.bus.write32(THIS + 0x6d0, pick(seed, 20, &[0u32, 1, 2]));
        c.bus.write32(THIS + 0x6d4, pick(seed, 21, &[0u32, 1]));
        let preset = if (seed >> 3) & 1 == 0 {
            PRESET_A
        } else {
            PRESET_B
        };
        c.bus.write32(THIS + 0x6d8, preset);
        for table in [PRESET_A, PRESET_B] {
            for word in 0..4 {
                c.bus.write32(table + 4 * word, rng.next_u32() & 1);
            }
        }
        for (field, w) in [(0x6dc, 0), (0x6e0, 1), (0x6e4, 2), (0x6e8, 3), (0x6ec, 4)] {
            c.bus.write32(THIS + field, widget(w));
        }
        if seed % 11 == 0 {
            c.bus.write32(THIS + 0x40, 0);
        }
    }

    /// The account-wizard fields.
    fn wizard_state(c: &mut Cpu, seed: u32) {
        let account = if (seed >> 4) & 1 == 0 {
            LOBBY + 0x260
        } else {
            ACCOUNT_B
        };
        if account == ACCOUNT_B {
            for word in 0..0x20 {
                let value = c.bus.read32(LOBBY + 0x260 + 4 * word);
                c.bus.write32(ACCOUNT_B + 4 * word, value);
            }
        }
        c.bus.write32(THIS + 0x6d0, account);
        c.bus.write32(THIS + 0x6d4, pick(seed, 30, &[0u32, 1, 1]));
        c.bus.write32(THIS + 0x6d8, pick(seed, 31, &[0u32, 1]));
        c.bus.write32(THIS + 0x6dc, 0);
        if seed % 13 == 0 {
            c.bus.write32(THIS + 0x40, 0);
        }
    }

    /// Per-entry fixture: object state, registers, mutations.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = setup_world(c, seed, entry);
        this_register(c, seed);
        c.g[A1][0] = rng.next_u32() as u64;
        c.g[A2][0] = rng.next_u32() as u64;
        c.g[A3][0] = rng.next_u32() as u64;
        match entry {
            // --- cFEStateReadMessagePopup ---
            0x001a_77a0 => {
                c.g[A3][0] = wide(STRINGS + 0x20, seed);
            }
            0x001a_7848 => {
                // 0..3 queued messages (some null), storage present or absent, capacity of one or more slots.
                let count = [0u32, 1, 2, 3][(seed % 4) as usize];
                let spare = pick(seed, 40, &[0u32, 1, 8]);
                if count == 0 && (seed >> 2) & 1 == 0 {
                    message_vector(c, 0, u32::MAX, None);
                } else {
                    message_vector(
                        c,
                        count,
                        spare,
                        if seed % 5 == 4 && count > 0 {
                            Some(count - 1)
                        } else {
                            None
                        },
                    );
                }
                c.bus.write32(THIS + 0x6d0, STRINGS);
                c.g[A1][0] = pick(seed, 41, &[0u64, 1, 3, 0x1_0000_0001]);
            }
            0x001a_7970 => {
                add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
                add_mutation(c, THIS + 0x6ec, 0x3f80_0000, 0x4000_0000);
            }
            0x001a_7b20 | 0x001a_7b40 | 0x001a_7bb0 | 0x001a_7d90 => {
                if entry == 0x001a_7b40 {
                    add_mutation(c, GLOBAL_BUDDY, BUDDY, 0);
                }
            }
            0x001a_7bb8 => {
                let action = pick(
                    seed,
                    42,
                    &[
                        5u64,
                        6,
                        7,
                        13,
                        13,
                        0,
                        4,
                        8,
                        0x1_0000_000d,
                        0xffff_ffff_ffff_fffd,
                    ],
                );
                c.g[A2][0] = action;
                add_mutation(c, GLOBAL_BUDDY, BUDDY, 0);
                c.bus.write32(THIS + 0x6d0, STRINGS + 0x40);
                c.bus.write32(THIS + 0x20, PARENT);
            }
            0x001a_7d10 => {
                c.g[A2][0] = pick(seed, 43, &[4u64, 4, 4, 5, 0x1_0000_0004, 0]);
                c.bus.write32(THIS + 0x6d4, 0);
            }
            0x001a_7d40 => {
                c.g[A1][0] = pick(seed, 44, &[0x109u64, 0x10a, 0x1_0000_0109, 0]);
                message_vector(c, 0, u32::MAX, None);
            }
            0x001a_7dd8 => {
                let count = [0u32, 3, 29, 30, 31, 32, 33][(seed % 7) as usize];
                let spare = pick(seed, 45, &[0u32, 0, 1, 6]);
                message_vector(c, count, spare, None);
                c.g[A1][0] = wide(MESSAGES + 0x40, seed);
            }
            0x001a_7ed8 => {
                c.g[A1][0] = wide(STRINGS + 0x60, seed);
            }
            0x001a_7f78 => {
                message_vector(c, 0, 4, None);
                add_mutation(c, GLOBAL_BUDDY, BUDDY, 0);
            }
            0x001a_81f0 => {
                let count = [0u32, 1, 2, 3][((seed / 2) % 4) as usize];
                message_vector(c, count, 2, None);
                c.bus.write32(THIS + 0x6d0, STRINGS + 0x40);
                c.bus.write32(THIS + 0x6e8, pick(seed, 46, &[0u32, 1, 5]));
                if seed % 6 == 5 {
                    c.bus.write32(THIS + 0x40, 0);
                }
                add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
            }
            // --- cFEStateChallengePopup ---
            0x001a_ddd0..=0x001a_f728 => {
                challenge_state(c, seed, &mut rng);
                challenge_entry(c, seed, entry, &mut rng);
            }
            // --- cFEStateCreateStep2 ---
            0x001b_a3e0..=0x001b_bc40 => {
                wizard_state(c, seed);
                wizard_entry(c, seed, entry, &mut rng);
            }
            // --- cFEStateNetNews ---
            0x001c_5018..=0x001c_5540 => {
                news_entry(c, seed, entry, &mut rng);
            }
            _ => panic!("no fixture for {entry:#x}"),
        }
    }

    fn challenge_entry(c: &mut Cpu, seed: u32, entry: u32, rng: &mut difftest::Rng) {
        match entry {
            0x001a_ddd0 => {}
            0x001a_de88 => {
                add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
            }
            0x001a_dfb8 | 0x001a_e0e0 | 0x001a_ebf0 | 0x001a_f688 => {
                if entry == 0x001a_ebf0 {
                    add_mutation(c, GLOBAL_BUDDY, BUDDY, 0);
                }
                if entry == 0x001a_f688 {
                    add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
                }
            }
            0x001a_dfe8 => {
                c.bus.write8(
                    MODE_BYTE,
                    pick(seed, 50, &[0u8, 1, 2, 3, 4, 5, 6, 0x80, 0xff]),
                );
            }
            0x001a_e100 => {
                c.g[A2][0] = pick(seed, 51, &[0u64, 7, 8, 9, 10, 11, 0x1_0000_0008, u64::MAX]);
            }
            0x001a_e128 => {
                // One of the sixteen named widgets, or none of them.
                const NAMES: [u32; 16] = [
                    0x0046_1520,
                    0x0046_3108,
                    0x0046_3118,
                    0x0046_3130,
                    0x0046_3140,
                    0x0046_3168,
                    0x0046_3190,
                    0x0046_31b8,
                    0x0046_31c8,
                    0x0046_31e8,
                    0x0046_31f8,
                    0x0046_3210,
                    0x0046_3238,
                    0x0046_3248,
                    0x0046_3260,
                    0x0046_30e0,
                ];
                let which = (seed % 17) as usize;
                let w = widget(5);
                c.bus.write32(
                    w + 0x38,
                    if which < 16 {
                        hash_of(NAMES[which])
                    } else {
                        0x3fff_ffff
                    },
                );
                c.g[A1][0] = wide(w, seed);
                c.bus.write32(w + 0x18, 0);
            }
            0x001a_e680 => {
                add_mutation(c, THIS + 0x6dc, widget(0), widget(0));
            }
            0x001a_e7a0 => {
                let case = seed % 18;
                let action =
                    [1u64, 2, 3, 4, 5, 5, 5, 5, 6, 7, 8, 9, 9, 9, 9, 9, 9, 10][case as usize];
                let sub = (seed / 18) % 12;
                let w = widget(5);
                c.g[A2][0] = if action == 5 && sub == 11 {
                    0x1_0000_0005
                } else {
                    action
                };
                let id = [9u32, 7, 10, 3][(sub % 4) as usize];
                c.bus.write32(w + 0x18, id);
                c.g[A1][0] = if sub == 10 && case % 2 == 0 {
                    0
                } else if action == 9 {
                    // one of the five lists, or an unrelated widget
                    wide(widget([0u32, 1, 2, 3, 4, 6][(sub % 6) as usize]), seed)
                } else {
                    wide(w, seed)
                };
                c.bus.write32(THIS + 0x6d0, pick(seed, 52, &[0u32, 1]));
            }
            0x001a_ec60 => {
                c.g[A1][0] = pick(seed, 53, &[0u64, 1, 0x1_0000_0000, 2]);
            }
            0x001a_f098 => {
                c.g[A1][0] = pick(seed, 54, &[0u64, 1, 0x1_0000_0000, 5]);
            }
            0x001a_f208 => {
                // Items named like the five list boxes, or none, or no item at all.
                const LISTS: [u32; 5] = [
                    0x0046_31f8,
                    0x0046_3210,
                    0x0046_3238,
                    0x0046_3248,
                    0x0046_3260,
                ];
                let which = (seed % 7) as usize;
                let w = widget(5);
                if which < 5 {
                    c.bus.write32(w + 0x38, hash_of(LISTS[which]));
                } else {
                    c.bus.write32(w + 0x38, 0x3fff_ffff);
                }
                c.g[A1][0] = if which == 6 { 0 } else { wide(w, seed) };
                c.g[A2][0] = pick(seed, 55, &[0u64, 1, 0x1_0000_0001]);
            }
            0x001a_f3e0 => {
                c.g[A2][0] = pick(seed, 56, &[0xfu64, 0x14, 0x10, 0x1_0000_000f, 0]);
            }
            0x001a_f428 => {
                let w = widget(5);
                c.bus
                    .write32(w + 0x18, pick(seed, 57, &[0x835u32, 0x834, 0x836, 0]));
                c.g[A1][0] = wide(w, seed);
            }
            0x001a_f470 => {
                c.g[A1][0] = pick(
                    seed,
                    58,
                    &[
                        0xe3u64,
                        0xe5,
                        0xed,
                        0xee,
                        0xef,
                        0xf0,
                        0xf1,
                        0xf2,
                        0xf3,
                        0x10c,
                        0x110,
                        0x112,
                        0x113,
                        0xe4,
                        0x100,
                        0x1_0000_00e3,
                        0xe2,
                        0x114,
                        0xffff_ffff_ffff_fff0,
                    ],
                );
            }
            0x001a_f568 => {
                add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
            }
            0x001a_f728 => {
                c.g[A1][0] = if seed % 4 == 0 { 0 } else { wide(IFACE, seed) };
                c.g[A2][0] = if seed % 5 == 4 {
                    0
                } else {
                    wide(SCREEN_A, seed)
                };
            }
            _ => panic!("no challenge fixture for {entry:#x}"),
        }
        let _ = rng;
    }

    fn wizard_entry(c: &mut Cpu, seed: u32, entry: u32, rng: &mut difftest::Rng) {
        match entry {
            0x001b_a3e0 | 0x001b_a4e0 => {}
            0x001b_a428 => {
                add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
            }
            0x001b_a500 => {
                const NAMES: [u32; 5] = [
                    0x0046_4a08,
                    0x004a_1bd8,
                    0x004a_1be0,
                    0x004a_1be8,
                    0x0046_4a18,
                ];
                let which = (seed % 6) as usize;
                let w = widget(5);
                c.bus.write32(
                    w + 0x38,
                    if which < 5 {
                        hash_of(NAMES[which])
                    } else {
                        0x3fff_ffff
                    },
                );
                c.g[A1][0] = wide(w, seed);
            }
            0x001b_a618 => {
                let case = seed % 36;
                let action = match case {
                    0..=2 => 5u64,
                    3 => 6,
                    4 => 8,
                    5..=28 => 9,
                    29 => 0,
                    30 => 3,
                    31 => 7,
                    32 => 0x1_0000_0006,
                    _ => 9,
                };
                const NAMES: [u32; 6] = [
                    0x004a_1bd8,
                    0x004a_1be8,
                    0x004a_1be0,
                    0x0046_4a18,
                    0x0046_4a08,
                    0x0046_4a28,
                ];
                let which = if action == 5 {
                    5
                } else {
                    (case as usize + 5) % 6
                };
                let w = widget(5);
                c.bus.write32(w + 0x38, hash_of(NAMES[which]));
                c.g[A1][0] = wide(w, seed);
                c.g[A2][0] = action;
                c.bus
                    .write32(THIS + 0x6d4, if (seed / 36) % 2 == 0 { 1 } else { 0 });
                add_mutation(c, THIS + 0x6d0, LOBBY + 0x260, ACCOUNT_B);
                for word in 0..0x20 {
                    let value = c.bus.read32(LOBBY + 0x260 + 4 * word);
                    c.bus.write32(ACCOUNT_B + 4 * word, value);
                }
            }
            0x001b_a8b8 => {
                c.g[A1][0] = wide(widget(5), seed);
            }
            0x001b_a9f8 => {
                c.g[A1][0] = pick(seed, 60, &[0u64, 1, 0x1_0000_0001]);
            }
            0x001b_aa88 => {
                let w = widget(5);
                c.bus.write32(
                    w + 0x18,
                    pick(
                        seed,
                        61,
                        &[
                            0x80eu32, 0x81f, 0x821, 0x822, 0x82c, 0x800, 0x82d, 0x82e, 0x7ff,
                        ],
                    ),
                );
                c.g[A1][0] = wide(w, seed);
            }
            0x001b_ab28 => {
                c.g[A1][0] = pick(
                    seed,
                    62,
                    &[
                        0xcbu64,
                        0xc9,
                        0xd4,
                        0x102,
                        0xca,
                        0x1_0000_00cb,
                        0x100,
                        0xffff_ffff_ffff_ffcb,
                    ],
                );
                c.g[A2][0] = wide(BUDDY_ITEMS, seed);
            }
            0x001b_ac90 => {
                let message = BUDDY_ITEMS;
                c.bus.write32(
                    message + 8,
                    pick(
                        seed,
                        63,
                        &[
                            0x6475_706cu32,
                            0x746f_6f79,
                            0x706d_616c,
                            0x1234_5678,
                            0xe475_706c,
                        ],
                    ),
                );
                c.bus.write32(
                    message + 0xc,
                    pick(seed, 64, &[0u32, 12, 13, 17, 18, 0xffff_ffff, 99]),
                );
                c.g[A1][0] = wide(message, seed);
            }
            0x001b_ade8 | 0x001b_aed8 | 0x001b_b098 | 0x001b_b0e8 | 0x001b_b158 => {
                let events: &[u64] = match entry {
                    0x001b_ade8 => &[0xf, 0x14, 0x10, 0x1_0000_000f, 0],
                    0x001b_aed8 => &[
                        0xf,
                        0x10,
                        0x11,
                        0x12,
                        0x13,
                        0x14,
                        0x15,
                        0x16,
                        0x17,
                        0x1_0000_0016,
                        0xe,
                    ],
                    0x001b_b098 => &[0x16, 0x15, 0x1_0000_0016, 0],
                    0x001b_b0e8 => &[0xf, 0x10, 0x1_0000_000f],
                    _ => &[0xf, 0x10, 0x14, 0x11, 0x1_0000_0010, 0],
                };
                c.g[A2][0] = pick(seed, 65, events);
                c.g[A1][0] = wide(widget(5), seed);
                c.bus.write32(widget(5) + 0x2b0, STRINGS + 0x60);
                c.bus.write32(THIS + 0x6d8, pick(seed, 66, &[0u32, 1]));
                add_mutation(c, GLOBAL_BUDDY, BUDDY, 0);
            }
            0x001b_b2d0..=0x001b_b4b0 => {
                add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
            }
            0x001b_b520 | 0x001b_b5d0 | 0x001b_b798 | 0x001b_b840 => {
                c.g[A1][0] = wide(widget(5), seed);
                c.bus.write32(widget(5) + 0x14, rng.next_u32());
                c.g[A2][0] = match entry {
                    0x001b_b520 => pick(seed, 67, &[0u64, 1, 0x1_0000_0000, 2]),
                    0x001b_b5d0 => rng.next_u32() as u64,
                    0x001b_b798 => {
                        pick(seed, 68, &[0x7c1u64, 0x7d0, 0x76c, 0x1_0000_07c1, 0x7ffff])
                    }
                    _ => pick(seed, 69, &[1u64, 2, 7, 8, 12, 13, 0, 0x1_0000_0002]),
                };
                if entry == 0x001b_b840 {
                    c.g[A3][0] = pick(seed, 70, &[0x7c1u64, 0x7d0, 0x7d4, 0x76c, 0x1_0000_07d0]);
                    c.g[T0][0] = pick(
                        seed,
                        71,
                        &[1u64, 15, 28, 31, 40, 0x1_0000_0003, 0xffff_ffff_ffff_fff0],
                    );
                }
            }
            0x001b_b968 => {
                c.g[A1][0] = pick(
                    seed,
                    72,
                    &[
                        1900u64,
                        2000,
                        2004,
                        2001,
                        1996,
                        2100,
                        400,
                        0xffff_ffff_ffff_fffc,
                        0x1_0000_07d4,
                        0,
                        100,
                        7,
                    ],
                );
            }
            0x001b_b9b0 => {
                c.g[A1][0] = pick(
                    seed,
                    73,
                    &[
                        1u64,
                        2,
                        2,
                        3,
                        7,
                        8,
                        9,
                        12,
                        13,
                        0,
                        0xffff_ffff_ffff_fff0,
                        0x1_0000_0002,
                    ],
                );
                c.g[A2][0] = pick(seed, 74, &[2000u64, 2001, 0x1_0000_07d0]);
            }
            0x001b_ba18 => {
                let strings = [
                    "a@b.c", "a@b", "ab.c", "", "@.", "x.y@z", ".@", "plain", "a@@b.c",
                ];
                let which = (seed % 9) as usize;
                put_string(c, STRINGS + 0x1c0, strings[which]);
                c.g[A1][0] = wide(STRINGS + 0x1c0, seed);
            }
            0x001b_baa8 => {}
            0x001b_bac8 => {
                c.g[A1][0] = pick(
                    seed,
                    75,
                    &[
                        0u64,
                        5,
                        12,
                        13,
                        17,
                        18,
                        40,
                        0xffff_ffff_ffff_fff0,
                        0x1_0000_0005,
                    ],
                );
            }
            0x001b_bc40 => {}
            _ => panic!("no wizard fixture for {entry:#x}"),
        }
    }

    fn news_entry(c: &mut Cpu, seed: u32, entry: u32, _rng: &mut difftest::Rng) {
        match entry {
            0x001c_5018 | 0x001c_5058 | 0x001c_5178 | 0x001c_5108 => {
                if entry == 0x001c_5108 {
                    add_mutation(c, GLOBAL_BUDDY, BUDDY, 0);
                }
            }
            0x001c_5098 => {
                add_mutation(c, THIS + 0x10, ENGINE_A, ENGINE_B);
            }
            0x001c_5198 => {
                c.g[A1][0] = pick(seed, 80, &[0u64, 1, 1, 0x1_0000_0000]);
                // The two source strings sit 16 bytes apart in the game's data: the first one's
                // tail is the second string, so its length is 16 plus the second's.
                let body = [
                    "Body text",
                    "123456789012345678901234",
                    "1234567890123456789012345",
                    "x",
                ][(seed % 4) as usize];
                put_string(c, 0x0046_5730, body);
                for i in 0..16u32 {
                    c.bus.write8(0x0046_5720 + i, b'a' + i as u8);
                }
                add_mutation(c, THIS + 0x40, SCREEN_A, SCREEN_B);
            }
            0x001c_5310 => {
                let w = widget(5);
                let hit = seed % 2 == 0;
                c.bus.write32(
                    w + 0x38,
                    if hit {
                        hash_of(0x0046_5f48)
                    } else {
                        0x3fff_ffff
                    },
                );
                c.g[A1][0] = wide(w, seed);
            }
            0x001c_5368 => {
                let w = widget(5);
                c.g[A1][0] = if seed % 7 == 6 { 0 } else { wide(w, seed) };
                c.g[A2][0] = pick(seed, 81, &[5u64, 6, 8, 0, 7, 9, 0x1_0000_0006, 4]);
                c.bus.write32(
                    THIS + 0x1c,
                    pick(seed, 82, &[0u32, 2, 4, 6, 8, 0xffff_ffff]),
                );
            }
            0x001c_5420 => {
                c.g[A2][0] = pick(seed, 83, &[4u64, 5, 0x1_0000_0004, 0, u64::MAX]);
            }
            0x001c_5430 => {
                c.g[A1][0] = pick(seed, 84, &[0xe2u64, 0xe2, 0xe1, 0x1_0000_00e2, 0]);
                c.g[A2][0] = wide(BUDDY_ITEMS, seed);
            }
            0x001c_5540 => {
                c.g[A1][0] = wide(widget(5), seed);
            }
            _ => panic!("no news fixture for {entry:#x}"),
        }
    }

    macro_rules! result_pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    fn boundary(new: fn(&mut Cpu), entry: u32, seeds: u32) {
        fakes::boundary(new, seeds, &|c, seed| setup(c, seed, entry));
    }

    fn leaf_boundary(new: fn(&mut Cpu), entry: u32, seeds: u32) {
        fakes::boundary_mapped(
            new,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(new_001a77a0, rmp_ctor_a);
    result_pair!(new_001a7d10, rmp_on_widget_notify_a);
    result_pair!(new_001a7d40, rmp_v31_a);
    result_pair!(new_001a7d90, rmp_transition_in_a);
    result_pair!(new_001addd0, chal_ctor_a);
    result_pair!(new_001adfb8, chal_transition_in_a);
    result_pair!(new_001ae100, chal_on_widget_notify_a);
    result_pair!(new_001af470, chal_v31_a);
    result_pair!(new_001ba3e0, cs2_ctor_a);
    result_pair!(new_001bab28, cs2_v31_a);
    result_pair!(new_001bb968, cs2_is_leap_year_a);
    result_pair!(new_001bb9b0, cs2_get_days_in_month_a);
    result_pair!(new_001bba18, cs2_is_email_format_valid_a);
    result_pair!(new_001bbaa8, cs2_validate_fields_a);
    result_pair!(new_001bbac8, cs2_check_age_a);
    result_pair!(new_001bbc40, cs2_check_legal_accepted_a);
    result_pair!(new_001c5018, news_ctor_a);
    result_pair!(new_001c5058, news_ctor_2_a);
    result_pair!(new_001c5198, news_transition_in_a);
    result_pair!(new_001c5420, news_on_widget_notify_a);
    result_pair!(new_001c5430, news_v31_a);

    // The base constructor's whole argument words reach it; the text pointer has a noncanonical upper
    // word in some seeds; the fields and the four colour floats are compared in RAM.
    #[test]
    fn rmp_ctor_boundary() {
        boundary(new_001a77a0, 0x001a_77a0, 36);
    }

    // Vectors of 0..3 messages (a null slot in some), no storage / storage of one slot / of many;
    // flags with an upper word; the virtual deleters, the erase/free calls and the unwind at each call.
    #[test]
    fn rmp_dtor_boundary() {
        boundary(rmp_dtor_a, 0x001a_7848, 36);
    }

    // Screen made or not (fake answers 0 for one call in four), widgets found or null, the colour
    // buffer's call, the colour copy with mutated source words and the screen word flipped.
    #[test]
    fn rmp_init_boundary() {
        boundary(rmp_init_a, 0x001a_7970, 36);
    }

    // Single path (forwards the receiver); wide receiver words, call answers and unwinds vary.
    #[test]
    fn rmp_update_boundary() {
        boundary(rmp_update_a, 0x001a_7b20, 36);
    }

    // Session manager absent/present, connected or not (callee answers), the lobby fallback; the global
    // flips after every call so each reread is checked.
    #[test]
    fn rmp_v32_boundary() {
        boundary(rmp_v32_a, 0x001a_7b40, 36);
    }

    // Single path: returns at once (leaf oracle; nothing to compare beyond the register state).
    #[test]
    fn rmp_on_widget_created_boundary() {
        leaf_boundary(rmp_on_widget_created_a, 0x001a_7bb0, 36);
    }

    // Actions 5 (keyboard), 6 (parent virtual), 7, 13 (send), default (0, 4, 8, wide 13) with a3 forwarded.
    #[test]
    fn rmp_on_widget_action_boundary() {
        boundary(rmp_on_widget_action_a, 0x001a_7bb8, 60);
    }

    // Notification 4 (wide and non-4 answers 0x101) and its value store.
    #[test]
    fn rmp_on_widget_notify_boundary() {
        boundary(new_001a7d10, 0x001a_7d10, 36);
    }

    // Event 0x109 (load + refresh, answer 0) and the forwarded net event (whole 64-bit answer).
    #[test]
    fn rmp_v31_boundary() {
        boundary(new_001a7d40, 0x001a_7d40, 36);
    }

    // Single path: the virtual publisher (slot 0x100, receiver delta), load, refresh; answer 1.
    #[test]
    fn rmp_transition_in_boundary() {
        boundary(new_001a7d90, 0x001a_7d90, 36);
    }

    // Queues of 0, 3, 29..33 messages (full queues delete the oldest through its virtual deleter, the
    // erase call shifts) and room / no room for the new one (the insert helper with the one-word slot).
    #[test]
    fn rmp_add_message_boundary() {
        boundary(rmp_add_message_a, 0x001a_7dd8, 56);
    }

    // Single path: allocation, three string constructors (lobby name, text, empty), AddMessage; wide text pointer.
    #[test]
    fn rmp_add_sent_message_boundary() {
        boundary(rmp_add_sent_message_a, 0x001a_7ed8, 36);
    }

    // 0..3 buddy messages, null and non-null items, matching and non-matching senders, the copy
    // constructors, the session fallback flipped between calls.
    #[test]
    fn rmp_load_messages_boundary() {
        boundary(rmp_load_messages_a, 0x001a_7f78, 36);
    }

    // Null screen; 0..3 entries with or without the caption widget; locale virtual call; sprintf and the
    // strcpy/strcat line buffers; the scroll flag word consumed and cleared; screen flipped between calls.
    #[test]
    fn rmp_refresh_text_boundary() {
        boundary(rmp_refresh_text_a, 0x001a_81f0, 48);
    }

    // Single path: base constructor, preset/id/vtable stores, race interface defaults, commit virtual; returns this whole.
    #[test]
    fn chal_ctor_boundary() {
        boundary(new_001addd0, 0x001a_ddd0, 36);
    }

    // Screen made or not; first-open flag set or clear (menu selection); lobby connected or not.
    #[test]
    fn chal_init_boundary() {
        boundary(chal_init_a, 0x001a_de88, 48);
    }

    // Single path: the virtual publisher (slot 0x100), answer 1.
    #[test]
    fn chal_transition_in_boundary() {
        boundary(new_001adfb8, 0x001a_dfb8, 36);
    }

    // All six mode bytes plus a negative and a too-large one (the preset table indexes).
    #[test]
    fn chal_on_activate_boundary() {
        boundary(chal_on_activate_a, 0x001a_dfe8, 54);
    }

    // Single path (forwards the receiver).
    #[test]
    fn chal_update_boundary() {
        boundary(chal_update_a, 0x001a_e0e0, 36);
    }

    // Keys 0, 7, 8, 9 (answer 0x100) and 10, 11, wide and -1 (answer 0x101).
    #[test]
    fn chal_on_widget_notify_boundary() {
        leaf_boundary(new_001ae100, 0x001a_e100, 36);
    }

    // Each of the sixteen named widgets and a non-matching one, with the name read before every hash.
    #[test]
    fn chal_on_widget_created_boundary() {
        boundary(chal_on_widget_created_a, 0x001a_e128, 68);
    }

    // Screen present/absent (this+0x6d8 untouched), list answers 0/1/2/3/wide-1; every option bit write; commit virtuals.
    #[test]
    fn chal_apply_settings_boundary() {
        boundary(chal_apply_settings_a, 0x001a_e680, 36);
    }

    // All table actions (1, 2, 3, 4, 5, 6, 7, 8, 9, 10), the widget ids 9 / 7 / 10 / other under
    // action 5, each of the five lists and an unrelated widget under 9, null widget, wide action words.
    #[test]
    fn chal_on_widget_action_boundary() {
        boundary(chal_on_widget_action_a, 0x001a_e7a0, 216);
    }

    // Session manager absent/present, connected or not, lobby fallback; the global flips between calls (rereads).
    #[test]
    fn chal_v32_boundary() {
        boundary(chal_v32_a, 0x001a_ebf0, 36);
    }

    // Screen present/absent; on = 0, 1 and wide; locked and preset words clear/set; null widgets.
    #[test]
    fn chal_set_settings_locked_boundary() {
        boundary(chal_set_settings_locked_a, 0x001a_ec60, 48);
    }

    // all = 0, 1, wide; the three saved option bits; mode byte zero / nonzero / negative.
    #[test]
    fn chal_init_setting_lists_boundary() {
        boundary(chal_init_setting_lists_a, 0x001a_f098, 48);
    }

    // Items named like each of the five lists, an unnamed item, and no item; on = 0/1/wide.
    #[test]
    fn chal_update_inform_arrows_boundary() {
        boundary(chal_update_inform_arrows_a, 0x001a_f208, 56);
    }

    // Events 0x0f, 0x14 (close all popups), other and wide (forwarded).
    #[test]
    fn chal_v33_boundary() {
        boundary(chal_v33_a, 0x001a_f3e0, 36);
    }

    // Child ids 0x835 (virtual call with a3 = this) and others (forwarded).
    #[test]
    fn chal_on_child_event_boundary() {
        boundary(chal_on_child_event_a, 0x001a_f428, 36);
    }

    // Every distinct jump-table class plus default and wide / negative events (low-word dispatch, whole
    // word forwarded to the default).
    #[test]
    fn chal_v31_boundary() {
        boundary(new_001af470, 0x001a_f470, 76);
    }

    // Caption widget found or not, locale virtual, sprintf buffer, static/menu/settings-lock calls; screen flipped.
    #[test]
    fn chal_show_waiting_for_challenge_boundary() {
        boundary(chal_show_waiting_a, 0x001a_f568, 36);
    }

    // Caption widget found or not; flag store, text id, static call, settings-lock call; screen flipped.
    #[test]
    fn chal_show_set_options_boundary() {
        boundary(chal_show_set_options_a, 0x001a_f688, 36);
    }

    // Race 0 / non-zero, screen 0 / present, every peak answer (0, 1, 2, other, wide), mode byte clear/set.
    #[test]
    fn chal_fill_challenge_text_boundary() {
        boundary(chal_fill_challenge_text_a, 0x001a_f728, 36);
    }

    // Single path: base constructor (a2 = 0), id and vtable, animation word; returns this whole.
    #[test]
    fn cs2_ctor_boundary() {
        boundary(new_001ba3e0, 0x001b_a3e0, 36);
    }

    // Screen made or not; the five selection setters and the base init run in order; ready flag set last; screen flipped.
    #[test]
    fn cs2_init_boundary() {
        boundary(cs2_init_a, 0x001b_a428, 36);
    }

    // Single path (forwards the receiver).
    #[test]
    fn cs2_update_boundary() {
        boundary(cs2_update_a, 0x001b_a4e0, 36);
    }

    // Each of the five named widgets and a stranger (name read before each hash).
    #[test]
    fn cs2_on_widget_created_boundary() {
        boundary(cs2_on_widget_created_a, 0x001b_a500, 36);
    }

    // Actions 5 (submit, validation answers 0/1), 6, 8, 9 (all five widgets and a stranger, ready flag
    // set / clear), others and a wide 6; the account record flipped between two copies.
    #[test]
    fn cs2_on_widget_action_boundary() {
        boundary(cs2_on_widget_action_a, 0x001b_a618, 72);
    }

    // Single path: the help popup layout (five button helps, three body texts, two hash stores).
    #[test]
    fn cs2_v25_boundary() {
        boundary(cs2_v25_a, 0x001b_a8b8, 24);
    }

    // Existing flag 0 (create account) and non-zero/wide (connect); popup fields written in the old order, a2 = 0x820 reaches ShowPopup.
    #[test]
    fn cs2_submit_account_boundary() {
        boundary(cs2_submit_account_a, 0x001b_a9f8, 36);
    }

    // Each id class of the jump table (0x80e, 0x81f, 0x821, 0x822, 0x82c) and the default (ids below/above the table); a3 = receiver.
    #[test]
    fn cs2_on_child_event_boundary() {
        boundary(cs2_on_child_event_a, 0x001b_aa88, 36);
    }

    // Events 0xcb, 0xc9, 0xd4, 0x102, other, wide and negative (answer -1 or the forwarded answer).
    #[test]
    fn cs2_v31_boundary() {
        boundary(new_001bab28, 0x001b_ab28, 48);
    }

    // All three message kinds plus unknown and negative; empty / non-empty account string header.
    #[test]
    fn cs2_on_submit_result_boundary() {
        boundary(cs2_on_submit_result_a, 0x001b_ac90, 60);
    }

    // Events 0x0f / 0x14 (session teardown, account memory popup) and others.
    #[test]
    fn cs2_on_error_popup_event_boundary() {
        boundary(cs2_on_error_popup_event_a, 0x001b_ade8, 40);
    }

    // Every table class of events 0x0f..0x16 plus others; the created flag set / clear.
    #[test]
    fn cs2_on_created_popup_event_boundary() {
        boundary(cs2_on_created_popup_event_a, 0x001b_aed8, 66);
    }

    // Event 0x16 (forward with a2 = 0x16, ask again with 0x11), other events, wide.
    #[test]
    fn cs2_on_age_popup_event_boundary() {
        boundary(cs2_on_age_popup_event_a, 0x001b_b098, 36);
    }

    #[test]
    fn cs2_on_parent_email_entered_boundary() {
        boundary(cs2_on_parent_email_entered_a, 0x001b_b0e8, 36);
    }

    #[test]
    fn cs2_on_save_account_answer_boundary() {
        boundary(cs2_on_save_account_answer_a, 0x001b_b158, 48);
    }

    // Screen present, list found or not, the out byte answered by the callee; screen flipped.
    #[test]
    fn cs2_set_month_selection_boundary() {
        boundary(cs2_set_month_selection_a, 0x001b_b2d0, 36);
    }

    #[test]
    fn cs2_set_day_selection_boundary() {
        boundary(cs2_set_day_selection_a, 0x001b_b340, 36);
    }

    #[test]
    fn cs2_set_year_selection_boundary() {
        boundary(cs2_set_year_selection_a, 0x001b_b3b0, 36);
    }

    #[test]
    fn cs2_set_gender_selection_boundary() {
        boundary(cs2_set_gender_selection_a, 0x001b_b440, 36);
    }

    #[test]
    fn cs2_set_legal_selection_boundary() {
        boundary(cs2_set_legal_selection_a, 0x001b_b4b0, 36);
    }

    // Flag 0 / 1 / wide / 2; both entries added; out byte answered by the callee.
    #[test]
    fn cs2_fill_gender_list_boundary() {
        boundary(cs2_fill_gender_list_a, 0x001b_b520, 36);
    }

    // Twelve months added with their string ids, out byte, forced selection of January.
    #[test]
    fn cs2_fill_month_list_boundary() {
        boundary(cs2_fill_month_list_a, 0x001b_b5d0, 36);
    }

    // Years 1985, 2000, 1900 and wide/odd words; the selection byte is (year - 0x6c) & 0xff.
    #[test]
    fn cs2_fill_year_list_boundary() {
        boundary(cs2_fill_year_list_a, 0x001b_b798, 36);
    }

    // Months 1..12, 0, 13 and a wide one; years; the selection clamp when the month is shorter.
    #[test]
    fn cs2_fill_day_list_boundary() {
        boundary(cs2_fill_day_list_a, 0x001b_b840, 72);
    }

    // Years divisible by 4 / 100 / 400, negative and wide years.
    #[test]
    fn cs2_is_leap_year_boundary() {
        leaf_boundary(new_001bb968, 0x001b_b968, 48);
    }

    // February (leap answers 0/1), months before and after July, wide and negative months.
    #[test]
    fn cs2_get_days_in_month_boundary() {
        leaf_boundary(new_001bb9b0, 0x001b_b9b0, 48);
    }

    // Nine strings: both marks, one mark, empty, double mark.
    #[test]
    fn cs2_is_email_format_valid_boundary() {
        boundary(new_001bba18, 0x001b_ba18, 36);
    }

    // Check answers 0, 1, 2 and wide 0x1_0000_0000 (non-zero test on the whole word).
    #[test]
    fn cs2_validate_fields_boundary() {
        boundary(new_001bbaa8, 0x001b_baa8, 36);
    }

    // Codes below 13 (popup), 13..17 (parent popup), 18 and above (accepted), negative and wide.
    #[test]
    fn cs2_check_age_boundary() {
        boundary(new_001bbac8, 0x001b_bac8, 54);
    }

    // Legal flag 0 (popup) / 1 / 2.
    #[test]
    fn cs2_check_legal_accepted_boundary() {
        boundary(new_001bbc40, 0x001b_bc40, 36);
    }

    // Single path: base constructor (a2 = 0), id and vtable; returns this whole.
    #[test]
    fn news_ctor_boundary() {
        boundary(new_001c5018, 0x001c_5018, 36);
    }

    // Single path: base constructor (a1 = a2 = 0), vtable; returns this whole.
    #[test]
    fn news_ctor_2_boundary() {
        boundary(new_001c5058, 0x001c_5058, 36);
    }

    // Screen made or not (news request only when made); engine flipped between calls.
    #[test]
    fn news_init_boundary() {
        boundary(news_init_a, 0x001c_5098, 36);
    }

    // Session manager absent/present, connected or not, lobby fallback; the global flips between calls.
    #[test]
    fn news_v32_boundary() {
        boundary(news_v32_a, 0x001c_5108, 36);
    }

    // Single path (forwards the receiver).
    #[test]
    fn news_update_boundary() {
        boundary(news_update_a, 0x001c_5178, 36);
    }

    // Not entering; entering with the first source string short/long and the second short/long.
    #[test]
    fn news_transition_in_boundary() {
        boundary(new_001c5198, 0x001c_5198, 48);
    }

    // Widget with and without the focus-box name.
    #[test]
    fn news_on_widget_created_boundary() {
        boundary(news_on_widget_created_a, 0x001c_5310, 36);
    }

    // Actions 5, 6, 8 (messenger only when the state flags clear), 0, 7, 9, wide; null widget.
    #[test]
    fn news_on_widget_action_boundary() {
        boundary(news_on_widget_action_a, 0x001c_5368, 56);
    }

    // Key 4 (0), other keys, wide and -1 (0x101).
    #[test]
    fn news_on_widget_notify_boundary() {
        leaf_boundary(new_001c5420, 0x001c_5420, 36);
    }

    // Event 0xe2: the text's newlines become spaces or carriage-return pairs; other events forward.
    #[test]
    fn news_v31_boundary() {
        boundary(new_001c5430, 0x001c_5430, 40);
    }

    // Single path: the help popup layout (three button helps, one body text, one hash store).
    #[test]
    fn news_v25_boundary() {
        boundary(news_v25_a, 0x001c_5540, 36);
    }
}
