//! The `cFEStateNetMessenger` family (buddy list, find-user popups, roster upkeep), the blank
//! screen and popup-confirm option tables, and the NetFE player-statistics and connection-quality
//! helpers. Guest layouts stay where the remaining register-level readers see them; locals,
//! control flow and the buddy/name bookkeeping are native.
//!
//! `TYPED` lists what is installed; `CANDIDATES` (tests only) adds what is still being
//! qualified. n47: `UpdateScrollBar` is typed with the track's size as a lent vector (a real
//! boundary: the virtual `getSize` writes it). `FindNextPending` (owned `cBXString` copy, the
//! cell lent only to `FindNameStr`) and `FormatRoomName` (owned name/extension, native text
//! leaves) are typed too, and so are `v34`/`v35` (the toggles' status word is an owned value),
//! `RefreshRosterEntries` (owned roster status), `ShowBuddyPresence` and `ShowPlayerStats`
//! (owned wide text; only text lent to one setter call).

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_bx::bxstring::{bx_string_ctor_copy_value, bx_string_dtor_value};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared layouts and callees.

/// Offsets of the shared UI object header.
const VTABLE: u32 = 0x08;
/// `cFEStateNetMessenger` (a `NetFEState`): fields past the base state.
const M_ENGINE: u32 = 0x10;
const M_FLAGS: u32 = 0x1c;
const M_CHILD: u32 = 0x20;
const M_SCREEN: u32 = 0x40;
const M_ROSTER_SELECTION: u32 = 0x69c;
const M_ERROR_POPUP: u32 = 0x6a0;
const M_BUSY: u32 = 0x6ac;
const M_FIND_NAME: u32 = 0x6d0;
const M_PENDING_NAME: u32 = 0x6d4;
const M_PRESENCE_MARK: u32 = 0x6d8;
const M_LAST_UPDATE: u32 = 0x6dc;
const M_SELECTED_NAME: u32 = 0x6e0;
const M_LIST_BEGIN: u32 = 0x6e8;
const M_LIST_END: u32 = 0x6ec;
const M_LIST_CAP: u32 = 0x6f0;
const M_LIST_TOP: u32 = 0x6f4;
const M_LIST_SELECTED: u32 = 0x6f8;
/// The popup description `NetFEState_GetPopup` hands out.
const P_OPTIONS: u32 = 0xbc;
const P_OPTION_PTR: u32 = 0xc4;
const P_KIND: u32 = 0x14c;
const P_ACTION: u32 = 0x150;
/// UI widget fields.
const W_FLAGS: u32 = 0x14;
const W_ID: u32 = 0x18;
const W_NAME_HASH: u32 = 0x38;
const W_SET_VISIBLE: u32 = 0x48;

const HASH: u32 = 0x0031_7670;
const NETFE_CTOR: u32 = 0x001a_8500;
const NETFE_DTOR: u32 = 0x001a_85d0;
const NETFE_UPDATE: u32 = 0x001a_8770;
const NETFE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
const NETFE_HANDLE_EVENT: u32 = 0x001a_8e40;
const NETFE_ADD_SCREEN_TEXT: u32 = 0x001a_9150;
const NETFE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
const NETFE_SET_SELECTED_USER: u32 = 0x001a_9890;
const NETFE_GET_SELECTED_USER: u32 = 0x001a_98b0;
const NETFE_SHOW_POPUP: u32 = 0x001a_9bc0;
const NETFE_GET_POPUP: u32 = 0x001a_9c50;
const POPUP_CFG_SET_STRING: u32 = 0x001c_5780;
const POPUP_CFG_SET_TEXT_ID: u32 = 0x001c_57c0;
const BX_STRING_DTOR: u32 = 0x0031_8260;
const BX_STRING_ASSIGN: u32 = 0x0031_8448;
const BX_STRING_FROM_ASCII: u32 = 0x0031_84e8;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const MEM_FREE: u32 = 0x0031_7e98;
const SET_TEXT_ID: u32 = 0x003a_1000;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const MENU_SET_OPTION: u32 = 0x001d_a510;
const MENU_SET_COUNT: u32 = 0x001d_a528;
const MENU_SET_CAPTION: u32 = 0x001d_a530;
const BUILD_BUDDY_LIST: u32 = 0x001a_5898;
const CLEAR_NAME_LIST: u32 = 0x001a_5450;
const REFRESH_PLAYER_LIST: u32 = 0x001a_6978;
const SET_PLAYER_MENU_SELECTION: u32 = 0x001a_6c40;
const SESSION_START_PRESENCE: u32 = 0x0026_2768;
const SESSION_IS_PENDING: u32 = 0x0026_2400;
const SESSION_IS_BUDDY: u32 = 0x0026_2438;
const SESSION_PEER_RANK: u32 = 0x0026_2468;
const SESSION_ENTRY_INDEX: u32 = 0x0026_24f8;
const SESSION_ENTRY_COUNT: u32 = 0x0026_2598;
const SESSION_GET_NAME: u32 = 0x0026_25c8;
const SESSION_SEND_TEXT: u32 = 0x0026_2690;
const SESSION_HAS_MESSAGE: u32 = 0x0026_2a38;
const SESSION_IS_BLOCKED: u32 = 0x0026_23b0;
const SESSION_HAS_CHALLENGER: u32 = 0x0026_3128;
const SESSION_PEER_NAME: u32 = 0x0026_3308;
const SESSION_IS_CONNECTED: u32 = 0x0026_3338;
const SESSION_PRESENCE: u32 = 0x0026_33f8;
const SESSION_FIND_USER: u32 = 0x0025_e6d0;
const FORMAT_WIDE: u32 = 0x002c_26d0;
const GET_OBJECT_BY_HASH: u32 = 0x0039_d860;
const SET_ASCII_STRING: u32 = 0x003a_0c50;
const MENU_SET_ROWS: u32 = 0x0039_b760;
const MENU_SELECT: u32 = 0x0039_b960;
const ROSTER_ENABLE_KEY: u32 = 0x001c_e3c8;
const MEM_ALLOC: u32 = 0x0031_7d70;
const BX_STRING_FROM_PEER: u32 = 0x0031_7fe8;
const BX_STRING_COPY: u32 = 0x0031_82d8;
const STRLEN: u32 = 0x0041_6810;
const STRCMP: u32 = 0x0041_aa88;
const VECTOR_ERASE: u32 = 0x0041_610c;
const VECTOR_INSERT: u32 = 0x001d_b778;
const UPDATE_SCROLL_BAR: u32 = 0x001a_5128;
const FIND_USER: u32 = 0x001a_4810;
const SUBMIT_KEYBOARD_INPUT: u32 = 0x001a_4750;
const SHOW_USER_FOUND: u32 = 0x001a_4ce8;
const SHOW_LOOKING_FOR_SELF: u32 = 0x001a_4d90;
const SHOW_FIND_USER_ERROR: u32 = 0x001a_4e28;
const ON_FIND_USER_RESULT: u32 = 0x001a_4fb0;
const GET_LIST_INDEX: u32 = 0x001a_4740;
const GET_BUDDY_STATUS: u32 = 0x001a_4670;
const FIND_NEXT_PENDING: u32 = 0x001a_52b0;
const ADD_NEW_BUDDIES: u32 = 0x001a_54d8;
const HAS_NAME: u32 = 0x001a_56d0;
const HIGHLIGHT_ROW: u32 = 0x001a_5fb8;
const SHOW_BUDDY_INFO: u32 = 0x001a_6070;
const SET_ROW_ICON: u32 = 0x001a_63c8;
const SET_ROW_NAME: u32 = 0x001a_6618;
const SET_ROW_COLOUR: u32 = 0x001a_66a8;
const UPDATE_NEXT_ICONS: u32 = 0x001a_6ca0;
const REMOVE_STALE_NAMES: u32 = 0x001a_6e70;
const SET_ROW: u32 = 0x001a_71b0;
const SHOW_BUDDY_PRESENCE: u32 = 0x001a_7390;
const SHOW_BUDDY_ACTION_POPUP: u32 = 0x001a_b370;
const REFRESH_BUDDY_ACTION_POPUP: u32 = 0x001a_b3d0;
const SET_QUALITY_ICONS: u32 = 0x001a_ad50;
const POPUP_CFG_RESET: u32 = 0x001c_5630;
const MENU_COUNT: u32 = 0x96;
const MENU_SELECTED: u32 = 0x95;
const MENU_SCROLL: u32 = 0x98;
const SESSION_CREATE: u32 = 0x0026_0f80;
const SESSION_IS_READY: u32 = 0x0026_1460;
const SESSION_OPEN: u32 = 0x0026_13c8;
const SESSION_ATTACH: u32 = 0x0025_b800;
const EMPTY_STRING_GP: i32 = 0xda0;
const SESSION_GP: i32 = 0x238;
const SESSION_NAME_GP: i32 = -0xc8;
const TIMER_GP: i32 = 0x2a74;
const MESSENGER_VTABLE: u32 = 0x0046_7f28;
const FIND_NAME_STR: u32 = 0x001a_5800;
const SESSION_PENDING_COUNT: u32 = 0x0026_2938;
const SESSION_PENDING_NAME: u32 = 0x0026_3630;
/// The room names `NetFE_FormatRoomName` knows (the `gp`-relative pointers to their file names)
/// with the localised text each shows (a string literal hashed for the locale lookup).
const ROOM_NAME_TEXTS: [(i32, u32); 4] = [
    (-0x1690, 0x0046_3a78),
    (-0x168c, 0x0046_3a90),
    (-0x1688, 0x0046_3aa8),
    (-0x1684, 0x0046_3ac0),
];
/// The world object (`gp - 0x848`), its locale object (`+0x8c`), the locale's vtable (`+4`) and
/// the lookup slot (`+0x20`) of that table.
const WORLD_GP: i32 = -0x848;
const WORLD_LOCALE: u32 = 0x8c;
const LOCALE_LOOKUP: u32 = 0x20;

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `base + field` as an address held in a register (a 32-bit `addu`).
fn address(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// A call into code that is still register level. Whole registers travel (a handle or pointer
/// answered by a previous call keeps its upper word); `a0`..`a3` not supplied are zero.
fn bridge(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// `slot` of the object's vtable (`{ i16 delta; i16; u32 fn }`); `this = object + delta`. The
/// table, delta and target are read right before the call, after the arguments were computed.
fn vcall(c: &mut Cpu, object: u64, slot: u32, args: &[u64]) -> R<u64> {
    let table = rd(c, object, VTABLE) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    let mut all = [0u64; 8];
    all[0] = address(object, delta);
    all[1..=args.len()].copy_from_slice(args);
    bridge(c, target, &all[..=args.len()])
}

fn hash(c: &mut Cpu, string: u32) -> R<u64> {
    bridge(c, HASH, &[sx(string)])
}

/// The inlined session singleton accessor (`GetSession`): create it, open it, attach it, and
/// answer the pointer. The global is re-read after every call, as the compiled code does.
fn session(c: &mut Cpu) -> R<u64> {
    let slot = global(c, SESSION_GP);
    if c.lw(slot) == 0 {
        bridge(c, SESSION_CREATE, &[])?;
    }
    let current = c.lw(slot);
    let ready = bridge(c, SESSION_IS_READY, &[current])?;
    if ready == 0 {
        let current = c.lw(slot);
        bridge(c, SESSION_OPEN, &[current])?;
    }
    if c.lw(slot) == 0 {
        let name = c.lw(global(c, SESSION_NAME_GP));
        bridge(c, SESSION_ATTACH, &[name])?;
    }
    Ok(c.lw(slot))
}

// ---------------------------------------------------------------------------------------------
// Lifecycle.

/// `cFEStateNetMessenger_ctor`: the base constructor answers nothing the body keeps; the empty
/// string global is read after it returns.
pub fn net_messenger_ctor(c: &mut Cpu, this: u64, engine: u64, owner: u64) -> R<u64> {
    bridge(c, NETFE_CTOR, &[this, engine, owner])?;
    let empty = c.lw(global(c, EMPTY_STRING_GP));
    wr(c, this, VTABLE, MESSENGER_VTABLE as u64);
    wr(c, this, M_SELECTED_NAME, empty);
    wr(c, this, M_LIST_SELECTED, u64::MAX);
    wr(c, this, 0x0c, 0x46);
    wr(c, this, M_FIND_NAME, empty);
    wr(c, this, M_PENDING_NAME, empty);
    for field in [
        M_LAST_UPDATE,
        M_LIST_BEGIN,
        M_LIST_END,
        M_LIST_CAP,
        M_LIST_TOP,
    ] {
        wr(c, this, field, 0);
    }
    Ok(this)
}

/// `cFEStateNetMessenger_v32`: make sure the session exists and is attached, then start its
/// presence publication (`1`, `10`, nothing else).
pub fn net_messenger_v32(c: &mut Cpu) -> Flow {
    let session = session(c)?;
    bridge(c, SESSION_START_PRESENCE, &[session, 1, 10, 0, 0, 0])?;
    Ok(())
}

/// `cFEStateNetMessenger_dtor`.
pub fn net_messenger_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, VTABLE, MESSENGER_VTABLE as u64);
    let child = rd(c, this, M_CHILD);
    // `a1` still holds the deletion flags and `a2` the child pointer at this call.
    vcall(c, child, 0x100, &[flags, child])?;
    bridge(c, CLEAR_NAME_LIST, &[this])?;
    let begin = rd(c, this, M_LIST_BEGIN);
    let capacity = rd(c, this, M_LIST_CAP);
    let count = (capacity as u32).wrapping_sub(begin as u32) as i32 >> 2;
    if begin != 0 {
        if count == 1 {
            bridge(c, OPERATOR_DELETE, &[begin])?;
        } else {
            bridge(c, MEM_FREE, &[begin])?;
        }
    }
    for field in [M_SELECTED_NAME, M_PENDING_NAME, M_FIND_NAME] {
        bridge(c, BX_STRING_DTOR, &[address(this, field), 2])?;
    }
    bridge(c, NETFE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEStateNetMessenger_Init`: the screen, then the buddy list and the player list.
pub fn net_messenger_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, M_ENGINE);
    let name = hash(c, 0x0046_1448)?;
    let screen = bridge(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, M_SCREEN, screen);
    if screen != 0 {
        bridge(c, PLAY_FRAME, &[screen, 0, 0])?;
        bridge(c, BUILD_BUDDY_LIST, &[this])?;
        bridge(c, REFRESH_PLAYER_LIST, &[this])?;
    }
    Ok(())
}

/// `cFEStateNetMessenger_Update`: the player list is refreshed at most once a second.
pub fn net_messenger_update(c: &mut Cpu, this: u64) -> Flow {
    let timer = c.lw(global(c, TIMER_GP));
    let last = rd(c, this, M_LAST_UPDATE);
    let now = rd(c, timer, 0x18);
    let since = (now as u32).wrapping_sub(last as u32);
    // `sltiu`: only a gap from one tick to just under a second skips it.
    let second = ssx3_game_base::tick::ticks_from_frames60(c, 60);
    if sx(since.wrapping_sub(1)) >= u64::from(second - 1) {
        wr(c, this, M_LAST_UPDATE, now);
        bridge(c, REFRESH_PLAYER_LIST, &[this])?;
    }
    bridge(c, NETFE_UPDATE, &[this])?;
    Ok(())
}

/// `cFEStateNetMessenger_v25`: the menu layout (five option slots, five widgets).
pub fn net_messenger_v25(c: &mut Cpu, menu: u64) -> Flow {
    bridge(c, MENU_SET_COUNT, &[menu, 5])?;
    let title = hash(c, 0x0046_1458)?;
    wr(c, menu, 0x54, title);
    for (slot, string) in [(0, 0x0046_1470), (1, 0x0046_1488), (2, 0x0046_14a0)] {
        let id = hash(c, string)?;
        bridge(c, MENU_SET_CAPTION, &[menu, slot, id])?;
    }
    for (slot, string, action) in [
        (0, 0x0045_fe60, 3),
        (1, 0x0046_14b8, 0),
        (2, 0x0046_14d0, 2),
        (3, 0x0046_14e8, 1),
        (4, 0x0046_1500, 6),
    ] {
        let id = hash(c, string)?;
        bridge(c, MENU_SET_OPTION, &[menu, slot, id, action])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Input.

/// `cFEStateNetMessenger_HandleInput`: a handled input re-selects the stored row.
pub fn net_messenger_handle_input(c: &mut Cpu, this: u64, input: u64) -> R<u64> {
    if vcall(c, input, 0xd8, &[])? == 0 {
        return Ok(0);
    }
    let selected = rd(c, this, M_LIST_SELECTED);
    bridge(c, SET_PLAYER_MENU_SELECTION, &[this, selected])?;
    Ok(1)
}

/// `cFEStateNetMessenger_OnWidgetCreated`: the text widgets get their fixed captions.
pub fn net_messenger_on_widget_created(c: &mut Cpu, text: u64) -> Flow {
    let id = rd(c, text, W_NAME_HASH);
    if id == hash(c, 0x0046_1520)? {
        return set_caption_visible(c, text, 0x0046_1458);
    }
    let id = rd(c, text, W_NAME_HASH);
    if id == hash(c, 0x0046_1530)? {
        return set_caption_visible(c, text, 0x0046_1540);
    }
    let id = rd(c, text, W_NAME_HASH);
    if id == hash(c, 0x0046_1558)? {
        vcall(c, text, W_SET_VISIBLE, &[1])?;
        let flags = rd(c, text, W_FLAGS);
        wr(c, text, W_FLAGS, flags | 0x80);
        return Ok(());
    }
    let id = rd(c, text, W_NAME_HASH);
    if id == hash(c, 0x0046_1570)? {
        vcall(c, text, W_SET_VISIBLE, &[0])?;
        let caption = hash(c, 0x0046_1580)?;
        bridge(c, SET_TEXT_ID, &[text, caption])?;
        return Ok(());
    }
    let id = rd(c, text, W_NAME_HASH);
    if id == hash(c, 0x0046_1590)? {
        let flags = rd(c, text, W_FLAGS);
        wr(c, text, W_FLAGS, flags | 1);
    }
    Ok(())
}

fn set_caption_visible(c: &mut Cpu, text: u64, caption: u32) -> Flow {
    let id = hash(c, caption)?;
    bridge(c, SET_TEXT_ID, &[text, id])?;
    vcall(c, text, W_SET_VISIBLE, &[1])?;
    Ok(())
}

/// `cFEStateNetMessenger_OnWidgetNotify`: kind 4 scrolls the list to `value`.
pub fn net_messenger_on_widget_notify(c: &mut Cpu, this: u64, kind: u64, value: u64) -> R<u32> {
    if kind != 4 {
        return Ok(0x101);
    }
    wr(c, this, M_LIST_TOP, value);
    bridge(c, REFRESH_PLAYER_LIST, &[this])?;
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// Widget actions, find-user popups and child events.

/// The guest memory lent (`scratch::lend`) for the few words a legacy callee reads or fills
/// through a pointer, for one call only (the pointer is the callee's ABI, the values are Rust's).
const WORDS_LENT: u32 = 0x20;

/// Write `words` at `at`, for a callee that reads them through a pointer.
fn put_words(c: &mut Cpu, at: u32, words: &[u32]) {
    for (i, &word) in words.iter().enumerate() {
        c.sw(at.wrapping_add(4 * i as u32), u64::from(word));
    }
}

/// The hash a `sprintf` template produces for a persona widget (the old body hashed its private
/// `%02d` text; the owned string hashes to the same value).
fn name_hash(prefix: &str, index: u32) -> u64 {
    sx(crate::ui_boundaries::str_hash_bytes(
        format!("{prefix}{index:02}").as_bytes(),
    ))
}

/// `cFEStateNetMessenger_OnWidgetAction`.
pub fn net_messenger_on_widget_action(c: &mut Cpu, this: u64, widget: u64, message: u64) -> Flow {
    // `sltiu (message - 1), 13` on the sign-extended difference.
    let index = (message as u32).wrapping_sub(1);
    let message_kind = if index < 13 { index + 1 } else { 0 };
    match message_kind {
        6 => {
            let child = rd(c, this, M_CHILD);
            // The old body loads the receiver into `a3` (`lw a3, 0x20(s1)`) and leaves it there
            // for the call: `a1 = this`, `a2 = 0x14`, `a3 = child`.
            vcall(c, child, 0x88, &[this, 0x14, child])?;
            Ok(())
        }
        8 => {
            let caption = hash(c, 0x0046_1540)?;
            bridge(
                c,
                NETFE_ADD_SCREEN_TEXT,
                &[this, 0, caption, 0x004a_1408, 0, 1, 0x10],
            )?;
            let object = rd(c, this, M_ROSTER_SELECTION);
            wr(c, object, 0x438, 1);
            let object = rd(c, this, M_ROSTER_SELECTION);
            wr(c, object, 0x58, 1);
            let object = rd(c, this, M_ROSTER_SELECTION);
            bridge(c, ROSTER_ENABLE_KEY, &[object, 0x4b, 1, 2])?;
            let object = rd(c, this, M_ROSTER_SELECTION);
            bridge(c, ROSTER_ENABLE_KEY, &[object, 0x35, 0, 2])?;
            Ok(())
        }
        5 => {
            let entry = rd(c, widget, W_ID);
            if (entry as i64) < 0 {
                return Ok(());
            }
            let session = session(c)?;
            let user = bridge(c, SESSION_GET_NAME, &[session, entry])?;
            if user == 0 {
                return Ok(());
            }
            bridge(c, NETFE_SET_SELECTED_USER, &[this, user])?;
            let selected = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            bridge(c, SHOW_BUDDY_ACTION_POPUP, &[this, selected, 0])?;
            Ok(())
        }
        13 => {
            bridge(c, SUBMIT_KEYBOARD_INPUT, &[this])?;
            Ok(())
        }
        1 => {
            // The row whose widget this is: `persona%02d`.
            for row in 0..15u32 {
                let id = rd(c, widget, W_NAME_HASH);
                if id == name_hash("persona", row) {
                    let top = rd(c, this, M_LIST_TOP);
                    let slot = sx(row.wrapping_add(top as u32));
                    bridge(c, SHOW_BUDDY_INFO, &[this, slot])?;
                    bridge(c, HIGHLIGHT_ROW, &[this, u64::from(row)])?;
                    let end = rd(c, this, M_LIST_END);
                    let begin = rd(c, this, M_LIST_BEGIN);
                    let top = rd(c, this, M_LIST_TOP);
                    let count = (end as u32).wrapping_sub(begin as u32) as i32 >> 2;
                    let slot = sx(row.wrapping_add(top as u32));
                    bridge(c, UPDATE_SCROLL_BAR, &[this, slot, sx(count as u32)])?;
                    bridge(c, SET_ROW_COLOUR, &[this, u64::from(row), 1])?;
                    break;
                }
            }
            bridge(c, NETFE_ON_WIDGET_ACTION, &[this, widget, message])?;
            Ok(())
        }
        2 => {
            for row in 0..15u32 {
                let id = rd(c, widget, W_NAME_HASH);
                if id == name_hash("persona", row) {
                    // `ps2X%02d`: the matching row's marker is hidden and the widget reset to
                    // colour 1.0, 0, 0, 0.
                    let marker = hash_of(&format!("ps2X{row:02}"));
                    let screen = rd(c, this, M_SCREEN);
                    let object = bridge(c, GET_OBJECT_BY_HASH, &[screen, marker])?;
                    if object != 0 {
                        vcall(c, object, W_SET_VISIBLE, &[0])?;
                    }
                    lend(c, WORDS_LENT, |c, colour| {
                        put_words(c, colour, &[0x3f80_0000, 0, 0, 0]);
                        vcall(c, widget, 0x58, &[sx(colour)])
                    })?;
                    bridge(c, SET_ROW_COLOUR, &[this, u64::from(row), 0])?;
                    break;
                }
            }
            bridge(c, NETFE_ON_WIDGET_ACTION, &[this, widget, message])?;
            Ok(())
        }
        _ => {
            bridge(c, NETFE_ON_WIDGET_ACTION, &[this, widget, message])?;
            Ok(())
        }
    }
}

fn hash_of(text: &str) -> u64 {
    sx(crate::ui_boundaries::str_hash_bytes(text.as_bytes()))
}

/// `cFEStateNetMessenger_GetBuddyStatus`: 0 for a buddy the session answers for, 2 for one
/// that is connected, 1 otherwise.
pub fn net_messenger_get_buddy_status(c: &mut Cpu, index: u64) -> R<u32> {
    let first = session(c)?;
    if bridge(c, SESSION_IS_PENDING, &[first, index])? != 0 {
        return Ok(0);
    }
    let second = session(c)?;
    let connected = bridge(c, SESSION_IS_CONNECTED, &[second, index])?;
    Ok(if connected != 0 { 2 } else { 1 })
}

/// `cFEStateNetMessenger_GetListIndex`: the row's index in the whole list.
pub fn net_messenger_get_list_index(c: &mut Cpu, this: u64, row: u64) -> u32 {
    (rd(c, this, M_LIST_TOP) as u32).wrapping_add(row as u32)
}

/// `cFEStateNetMessenger_SubmitKeyboardInput`: a typed name either looks a user up (kind 1) or
/// is sent to the selected buddy (kind 2).
pub fn net_messenger_submit_keyboard_input(c: &mut Cpu, this: u64) -> Flow {
    let object = rd(c, this, M_ROSTER_SELECTION);
    let kind = rd(c, object, W_ID);
    if kind == 1 {
        bridge(c, FIND_USER, &[this, address(object, 0x74)])?;
    } else if kind == 2 {
        let session = session(c)?;
        let selected = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
        let object = rd(c, this, M_ROSTER_SELECTION);
        bridge(
            c,
            SESSION_SEND_TEXT,
            &[session, selected, address(object, 0x74)],
        )?;
    }
    Ok(())
}

/// The prompt for a name that is too short (shared by the find-user paths).
fn show_name_too_short(c: &mut Cpu, this: u64) -> Flow {
    let popup = bridge(c, NETFE_GET_POPUP, &[this])?;
    wr(c, popup, P_OPTIONS, 1);
    let options = address(popup, P_OPTIONS);
    let text = hash(c, 0x0046_15f8)?;
    wr(c, popup, 0xc0, 3);
    wr(c, popup, P_OPTION_PTR, text);
    let ok = hash(c, 0x0046_1618)?;
    bridge(c, POPUP_CFG_SET_TEXT_ID, &[options, 0, ok])?;
    wr(c, popup, P_KIND, 3);
    wr(c, popup, P_ACTION, 0x806);
    bridge(c, NETFE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `cFEStateNetMessenger_FindUser`: names shorter than three characters are refused, others are
/// looked up (the popup stays up while the lookup runs).
pub fn net_messenger_find_user(c: &mut Cpu, this: u64, name: u64) -> Flow {
    let length = bridge(c, STRLEN, &[name])?;
    if (length as i64) < 3 {
        return show_name_too_short(c, this);
    }
    let popup = bridge(c, NETFE_GET_POPUP, &[this])?;
    wr(c, popup, P_OPTIONS, 0);
    let text = hash(c, 0x0046_1628)?;
    wr(c, popup, 0x164, 0);
    wr(c, popup, P_OPTION_PTR, text);
    wr(c, popup, P_ACTION, 0x807);
    wr(c, popup, P_KIND, 3);
    wr(c, popup, 0xc0, 3);
    bridge(c, NETFE_SHOW_POPUP, &[this, popup])?;
    bridge(
        c,
        BX_STRING_FROM_ASCII,
        &[address(this, M_PENDING_NAME), name],
    )?;
    let session_name = c.lw(global(c, SESSION_NAME_GP));
    bridge(c, SESSION_FIND_USER, &[session_name, name])?;
    Ok(())
}

/// `cFEStateNetMessenger_v33`: the confirm action (15) opens the buddy popup for the found
/// user, if it differs from the session's own name.
pub fn net_messenger_v33(c: &mut Cpu, this: u64, event: u64, kind: u64) -> Flow {
    if kind != 0xf {
        bridge(c, NETFE_ON_CHILD_EVENT, &[this, event, kind])?;
        return Ok(());
    }
    let session_name = c.lw(global(c, SESSION_NAME_GP));
    let own = rd(c, session_name, 0x80);
    let found = rd(c, this, M_FIND_NAME);
    if bridge(c, STRCMP, &[own, found])? == 0 {
        return Ok(());
    }
    let found = rd(c, this, M_FIND_NAME);
    bridge(c, NETFE_SET_SELECTED_USER, &[this, found])?;
    let selected = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
    bridge(c, SHOW_BUDDY_ACTION_POPUP, &[this, selected, 0])?;
    Ok(())
}

/// `cFEStateNetMessenger_OnChildEvent`: the three popup results have their own handlers.
pub fn net_messenger_on_child_event(c: &mut Cpu, this: u64, event: u64, extra: u64) -> Flow {
    let slot = match rd(c, event, W_ID) {
        0x809 => 0x108,
        0x80b => 0x110,
        0x80c => 0x118,
        _ => {
            bridge(c, NETFE_ON_CHILD_EVENT, &[this, event, extra])?;
            return Ok(());
        }
    };
    vcall(c, this, slot, &[event, extra])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Find-user results and the session event dispatcher.

/// `cFEStateNetMessenger_ShowUserFound`: remember the found user and show the confirmation.
pub fn net_messenger_show_user_found(c: &mut Cpu, this: u64, found: u64) -> Flow {
    bridge(
        c,
        BX_STRING_ASSIGN,
        &[address(this, M_FIND_NAME), address(found, 0x8)],
    )?;
    let mark = rd(c, found, 0x10);
    wr(c, this, M_PRESENCE_MARK, mark);
    let popup = bridge(c, NETFE_GET_POPUP, &[this])?;
    wr(c, popup, P_OPTIONS, 1);
    let options = address(popup, P_OPTIONS);
    let text = hash(c, 0x0046_1648)?;
    wr(c, popup, 0xcc, text);
    wr(c, popup, 0xc8, 3);
    let name = rd(c, this, M_FIND_NAME);
    bridge(c, POPUP_CFG_SET_STRING, &[options, 0, name])?;
    wr(c, popup, P_KIND, 3);
    wr(c, popup, P_ACTION, 0x809);
    bridge(c, NETFE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `cFEStateNetMessenger_ShowLookingForSelf`.
pub fn net_messenger_show_looking_for_self(c: &mut Cpu, this: u64) -> Flow {
    let popup = bridge(c, NETFE_GET_POPUP, &[this])?;
    wr(c, popup, P_OPTIONS, 1);
    let options = address(popup, P_OPTIONS);
    let text = hash(c, 0x0046_1660)?;
    wr(c, popup, 0xc8, 3);
    wr(c, popup, 0xcc, text);
    let ok = hash(c, 0x0046_1618)?;
    bridge(c, POPUP_CFG_SET_TEXT_ID, &[options, 0, ok])?;
    wr(c, popup, P_KIND, 3);
    wr(c, popup, P_ACTION, 0x808);
    bridge(c, NETFE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `cFEStateNetMessenger_ShowFindUserError`: a name that is too short ("inam") or unknown
/// ("iper", with the name formatted into the object's text buffer) gets its popup.
pub fn net_messenger_show_find_user_error(c: &mut Cpu, this: u64, message: u64) -> Flow {
    let kind = rd(c, message, 0x8);
    if kind == 0x696e_616d {
        return show_name_too_short(c, this);
    }
    if kind != 0x6970_6572 {
        let event = rd(c, message, 0);
        bridge(c, NETFE_HANDLE_EVENT, &[this, event, message])?;
        return Ok(());
    }
    let buffer = address(this, 0x9c);
    let locale_slot = c.lw(global(c, -0x848));
    let locale = rd(c, locale_slot, 0x8c);
    // The table and delta are read before the key is hashed, the target after it.
    let table = rd(c, locale, 4) as u32;
    let delta = c.lh(table.wrapping_add(0x20)) as u32;
    let key = hash(c, 0x0046_1678)?;
    let target = c.lw(table.wrapping_add(0x24)) as u32;
    let text = bridge(c, target, &[address(locale, delta), key])?;
    let name = rd(c, this, M_PENDING_NAME);
    bridge(c, FORMAT_WIDE, &[buffer, text, name])?;
    let popup = bridge(c, NETFE_GET_POPUP, &[this])?;
    wr(c, popup, P_OPTIONS, 1);
    let options = address(popup, P_OPTIONS);
    let caption = hash(c, 0x0046_1690)?;
    wr(c, popup, P_OPTION_PTR, buffer);
    wr(c, popup, 0xc0, 1);
    wr(c, popup, 0xc8, 3);
    wr(c, popup, 0xcc, caption);
    let ok = hash(c, 0x0046_1618)?;
    bridge(c, POPUP_CFG_SET_TEXT_ID, &[options, 0, ok])?;
    wr(c, popup, P_KIND, 3);
    wr(c, popup, P_ACTION, 0x80a);
    bridge(c, NETFE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `cFEStateNetMessenger_OnFindUserResult`: while the lookup popup is showing, the result is
/// reported by it; anything else is an ordinary session event.
pub fn net_messenger_on_find_user_result(c: &mut Cpu, this: u64, event: u64, message: u64) -> Flow {
    if rd(c, this, M_FLAGS) & 6 != 0 {
        let popup = rd(c, this, M_ERROR_POPUP);
        if rd(c, popup, W_ID) == 0x807 {
            bridge(c, SHOW_FIND_USER_ERROR, &[this, message, message])?;
            return Ok(());
        }
    }
    bridge(c, NETFE_HANDLE_EVENT, &[this, event, message])?;
    Ok(())
}

/// The shared tail of the session events that refresh the lists.
fn refresh_buddies(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, M_BUSY) != 0 {
        return Ok(0);
    }
    bridge(c, ADD_NEW_BUDDIES, &[this])?;
    bridge(c, FIND_NEXT_PENDING, &[this])?;
    bridge(c, REFRESH_PLAYER_LIST, &[this])?;
    let selected = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
    bridge(c, REFRESH_BUDDY_ACTION_POPUP, &[this, selected, 0])?;
    Ok(0)
}

/// `cFEStateNetMessenger_v31`: the session event dispatcher (events 0xe3..=0x113).
pub fn net_messenger_v31(c: &mut Cpu, this: u64, event: u64, message: u64) -> R<u64> {
    let index = (event as u32).wrapping_sub(0xe3);
    let kind = if index < 0x31 { 0xe3 + index } else { 0 };
    match kind {
        0x107 => {
            bridge(c, BUILD_BUDDY_LIST, &[this])?;
            refresh_buddies(c, this)
        }
        0xea | 0xec | 0xed | 0xef | 0xf1 | 0x106 | 0x109 | 0x10a | 0x10b | 0x112 | 0x113 => {
            refresh_buddies(c, this)
        }
        0x10e => {
            bridge(c, SHOW_LOOKING_FOR_SELF, &[this])?;
            Ok(0)
        }
        0xe3 => {
            bridge(c, SHOW_USER_FOUND, &[this, message])?;
            Ok(0)
        }
        0x102 => {
            bridge(c, ON_FIND_USER_RESULT, &[this, event, message])?;
            Ok(0)
        }
        _ => {
            let selected = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            bridge(c, REFRESH_BUDDY_ACTION_POPUP, &[this, selected, 0])?;
            bridge(c, NETFE_HANDLE_EVENT, &[this, event, message])
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The name list: lookup, clearing and growth.

/// The number of names the list holds (`(end - begin) >> 2`, sign-extended).
fn list_count(c: &mut Cpu, this: u64) -> u64 {
    let end = rd(c, this, M_LIST_END);
    let begin = rd(c, this, M_LIST_BEGIN);
    sx(((end as u32).wrapping_sub(begin as u32) as i32 >> 2) as u32)
}

/// The index of the first name that equals `key` under the legacy string compare. `key` yields
/// the second compare operand right before each compare (the callee may change it); the list's
/// begin pointer is re-read after every compare, exactly as the old loop did.
fn find_name_index(c: &mut Cpu, this: u64, key: impl Fn(&mut Cpu) -> u64) -> R<Option<u64>> {
    if list_count(c, this) == 0 {
        return Ok(None);
    }
    let mut begin = rd(c, this, M_LIST_BEGIN);
    let mut index = 0u64;
    loop {
        let offset = sx((index as u32) << 2);
        let second = key(c);
        let entry = c.lw(at(begin, offset as u32));
        let first = c.lw(entry as u32);
        if bridge(c, STRCMP, &[first, second])? == 0 {
            return Ok(Some(index));
        }
        let end = rd(c, this, M_LIST_END);
        index = sx((index as u32).wrapping_add(1));
        let current = rd(c, this, M_LIST_BEGIN);
        let count = sx(((end as u32).wrapping_sub(current as u32) as i32 >> 2) as u32);
        if index >= count {
            return Ok(None);
        }
        begin = rd(c, this, M_LIST_BEGIN);
    }
}

/// `cFEStateNetMessenger_HasName`.
pub fn net_messenger_has_name(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    Ok(find_name_index(c, this, |_| name)?.is_some() as u64)
}

/// `cFEStateNetMessenger_FindName`: the index of `name`, or -1.
pub fn net_messenger_find_name(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    Ok(find_name_index(c, this, |_| name)?.unwrap_or(u64::MAX))
}

/// `cFEStateNetMessenger_FindNameStr`: `name` points at a string object whose first word is the
/// character pointer, re-read for every compare.
pub fn net_messenger_find_name_str(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    Ok(find_name_index(c, this, |c| c.lw(name as u32))?.unwrap_or(u64::MAX))
}

/// `cFEStateNetMessenger_ClearNameList`: destroy the names from the back, then let the vector
/// erase the (now empty) range.
pub fn net_messenger_clear_name_list(c: &mut Cpu, this: u64) -> Flow {
    loop {
        let begin = rd(c, this, M_LIST_BEGIN);
        let end = rd(c, this, M_LIST_END);
        if begin == end {
            break;
        }
        let name = c.lw(at(end, 0u32.wrapping_sub(4)));
        wr(c, this, M_LIST_END, sx((end as u32).wrapping_sub(4)));
        if name != 0 {
            bridge(c, BX_STRING_DTOR, &[name, 3])?;
        }
    }
    let first = rd(c, this, M_LIST_BEGIN);
    let last = rd(c, this, M_LIST_END);
    bridge(c, VECTOR_ERASE, &[first, last, 0])?;
    let end = rd(c, this, M_LIST_END);
    let erased = sx((last as u32).wrapping_sub(first as u32));
    wr(
        c,
        this,
        M_LIST_END,
        sx((end as u32).wrapping_sub(erased as u32)),
    );
    Ok(())
}

/// `vector<cBXString*>::push_back` as the buddy lists inline it: construct in place when there
/// is room, otherwise let the legacy insert grow the storage (it reads the value through a
/// pointer to a temporary).
fn push_name(c: &mut Cpu, this: u64, name: u64) -> Flow {
    let end = rd(c, this, M_LIST_END);
    let capacity = rd(c, this, M_LIST_CAP);
    let vector = address(this, 0x6e4);
    if end == capacity {
        lend(c, WORDS_LENT, |c, value| {
            put_words(c, value, &[name as u32]);
            bridge(c, VECTOR_INSERT, &[vector, end, sx(value)])
        })?;
    } else {
        let slot = rd(c, vector, 8);
        if slot != 0 {
            c.sw(slot as u32, name);
        }
        let end = rd(c, this, M_LIST_END);
        wr(c, this, M_LIST_END, sx((end as u32).wrapping_add(4)));
    }
    Ok(())
}

/// A new `cBXString` copy of `name` (or of the session's name string for `from_object`).
fn new_name(c: &mut Cpu, constructor: u32, name: u64) -> R<u64> {
    let memory = bridge(c, MEM_ALLOC, &[4, 0x0046_1798, 0x2000_0000, 0])?;
    bridge(c, constructor, &[memory, name])
}

/// `cFEStateNetMessenger_AddNewBuddies`: every roster entry the session reports as new and the
/// list does not have yet is appended.
pub fn net_messenger_add_new_buddies(c: &mut Cpu, this: u64) -> Flow {
    let first = session(c)?;
    if rd(c, first, 0xe8) == 0 {
        return Ok(());
    }
    let mut index = 0u64;
    loop {
        let current = session(c)?;
        let count = bridge(c, SESSION_ENTRY_COUNT, &[current])?;
        if (index as i64) >= (count as i64) {
            break;
        }
        let current = session(c)?;
        let name = bridge(c, SESSION_GET_NAME, &[current, index])?;
        if name != 0 {
            let current = session(c)?;
            if bridge(c, SESSION_IS_BUDDY, &[current, name])? != 0
                && bridge(c, HAS_NAME, &[this, name])? == 0
            {
                let string = new_name(c, BX_STRING_COPY, name)?;
                push_name(c, this, string)?;
            }
        }
        index = sx((index as u32).wrapping_add(1));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The buddy list.

/// Roster names that pass `accept` (called with the roster index and entry; the session lookups it
/// makes are its own) are appended, in index order, for every roster index below `total`.
fn append_roster_names(
    c: &mut Cpu,
    this: u64,
    total: u64,
    accept: impl Fn(&mut Cpu, u64, u64) -> R<bool>,
) -> Flow {
    let mut index = 0u64;
    while (index as i64) < (total as i64) {
        let current = session(c)?;
        let name = bridge(c, SESSION_GET_NAME, &[current, index])?;
        if name != 0 && accept(c, index, name)? {
            let string = new_name(c, BX_STRING_COPY, name)?;
            push_name(c, this, string)?;
        }
        index = sx((index as u32).wrapping_add(1));
    }
    Ok(())
}

fn roster_is_member(c: &mut Cpu, name: u64) -> R<bool> {
    let current = session(c)?;
    Ok(bridge(c, SESSION_HAS_CHALLENGER, &[current, name])? != 0)
}

fn roster_is_pending(c: &mut Cpu, index: u64) -> R<bool> {
    let current = session(c)?;
    Ok(bridge(c, SESSION_IS_PENDING, &[current, index])? != 0)
}

/// `cFEStateNetMessenger_BuildBuddyList`: rebuild the name list from the session: the peers it
/// lists, then the roster entries that are online (with a presence name), pending, and finally
/// the remaining ones.
pub fn net_messenger_build_buddy_list(c: &mut Cpu, this: u64) -> Flow {
    let first = session(c)?;
    if rd(c, first, 0xe8) == 0 {
        return Ok(());
    }
    bridge(c, CLEAR_NAME_LIST, &[this])?;
    let current = session(c)?;
    let total = bridge(c, SESSION_ENTRY_COUNT, &[current])?;
    if total == 0 {
        return Ok(());
    }
    let mut index = 0u64;
    loop {
        let current = session(c)?;
        let end = rd(c, current, 0xc0);
        let begin = rd(c, current, 0xbc);
        let count = sx(((end as u32).wrapping_sub(begin as u32) as i32 >> 2) as u32);
        if (index as i64) >= (count as i64) {
            break;
        }
        let current = session(c)?;
        let peer = bridge(c, SESSION_PEER_NAME, &[current, index])?;
        if peer != 0 {
            let current = session(c)?;
            let key = c.lw(peer as u32);
            if (bridge(c, SESSION_PEER_RANK, &[current, key])? as i64) >= 0 {
                let string = new_name(c, BX_STRING_FROM_PEER, peer)?;
                push_name(c, this, string)?;
            }
        }
        index = sx((index as u32).wrapping_add(1));
    }
    // Entries with a presence name that neither group claims.
    append_roster_names(c, this, total, |c, index, name| {
        if c.lb(at(name, 0xa7)) == 0 {
            return Ok(false);
        }
        if roster_is_member(c, name)? {
            return Ok(false);
        }
        Ok(!roster_is_pending(c, index)?)
    })?;
    // Pending entries.
    append_roster_names(c, this, total, |c, index, name| {
        if !roster_is_pending(c, index)? {
            return Ok(false);
        }
        Ok(!roster_is_member(c, name)?)
    })?;
    // Everything else.
    append_roster_names(c, this, total, |c, index, name| {
        if c.lb(at(name, 0xa7)) != 0 {
            return Ok(false);
        }
        if roster_is_member(c, name)? {
            return Ok(false);
        }
        Ok(!roster_is_pending(c, index)?)
    })?;
    if rd(c, this, M_SCREEN) != 0 {
        let id = hash(c, 0x0046_1590)?;
        let screen = rd(c, this, M_SCREEN);
        let menu = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
        let begin = rd(c, this, M_LIST_BEGIN);
        let end = rd(c, this, M_LIST_END);
        let shown = c.lbu(at(menu, MENU_COUNT));
        let count = sx(((end as u32).wrapping_sub(begin as u32) as i32 >> 2) as u32);
        if shown != count {
            bridge(c, MENU_SET_ROWS, &[menu, count & 0xff])?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The player rows.

/// Row colours: `lwc1` words of the `.sdata` constants at `gp - 0x596c ..= gp - 0x594c`.
const COLOUR_ONE: u32 = 0x3f80_0000;
const ROW_HIGHLIGHT: [u32; 2] = [0x3f1b_9b9c, 0x3e78_f8fa];
const ROW_CONNECTED: [u32; 3] = [0x3f09_898a, 0x3f3d_bdbe, 0x3f5f_dfe1];
const ROW_OFFLINE: u32 = 0x3f00_8081;
const ROW_DEFAULT: [u32; 3] = [0x3e9c_9c9d, 0x3f0b_8b8c, 0x3f33_b3b4];
/// The widget slot that takes a colour through a pointer.
const W_SET_COLOUR: u32 = 0x58;

/// The screen object named `{prefix}{row:02}` (the old body formatted the name with `sprintf`
/// into a private buffer and hashed it).
fn row_object(c: &mut Cpu, this: u64, prefix: &str, row: u32) -> R<u64> {
    let id = name_hash(prefix, row);
    let screen = rd(c, this, M_SCREEN);
    bridge(c, GET_OBJECT_BY_HASH, &[screen, id])
}

fn set_colour(c: &mut Cpu, object: u64, colour: [u32; 4]) -> Flow {
    lend(c, WORDS_LENT, |c, pointer| {
        put_words(c, pointer, &colour);
        vcall(c, object, W_SET_COLOUR, &[sx(pointer)])
    })?;
    Ok(())
}

/// `cFEStateNetMessenger_HighlightRow`: show the marker of the selected row only.
pub fn net_messenger_highlight_row(c: &mut Cpu, this: u64, selected: u64) -> Flow {
    for row in 0..15u32 {
        let difference = u64::from(row) ^ selected;
        let marker = row_object(c, this, "ps2X", row)?;
        let is_selected = (difference < 1) as u64;
        if marker != 0 {
            vcall(c, marker, W_SET_VISIBLE, &[is_selected])?;
        }
        bridge(c, SET_ROW_COLOUR, &[this, selected, is_selected])?;
    }
    Ok(())
}

/// `cFEStateNetMessenger_SetRowName`.
pub fn net_messenger_set_row_name(c: &mut Cpu, this: u64, row: u64, text: u64, extra: u64) -> Flow {
    if rd(c, this, M_SCREEN) == 0 || row >= 0xf {
        return Ok(());
    }
    let object = row_object(c, this, "persona", row as u32)?;
    if object == 0 {
        return Ok(());
    }
    bridge(c, SET_ASCII_STRING, &[object, text])?;
    wr(c, object, W_ID, extra);
    Ok(())
}

/// `cFEStateNetMessenger_SetPlayerMenuSelection`.
pub fn net_messenger_set_player_menu_selection(c: &mut Cpu, this: u64, index: u64) -> Flow {
    if rd(c, this, M_SCREEN) == 0 || (index as i64) < 0 {
        return Ok(());
    }
    let id = hash(c, 0x0046_1590)?;
    let screen = rd(c, this, M_SCREEN);
    let menu = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if menu == 0 {
        return Ok(());
    }
    bridge(c, MENU_SELECT, &[menu, index & 0xff])?;
    Ok(())
}

/// `cFEStateNetMessenger_SetRowIcon`: one of the message (1), blocked (0) and challenge (2)
/// icons is shown for the row, all three are hidden for any other state.
pub fn net_messenger_set_row_icon(c: &mut Cpu, this: u64, row: u64, state: u64) -> Flow {
    if rd(c, this, M_SCREEN) == 0 || row >= 0xf {
        return Ok(());
    }
    let row = row as u32;
    let message = row_object(c, this, "IconMessage", row)?;
    let blocked = row_object(c, this, "IconBlocked", row)?;
    let challenge = row_object(c, this, "IconChallenge", row)?;
    let shown = match state {
        1 => [1, 0, 0],
        0 => [0, 1, 0],
        2 => [0, 0, 1],
        _ => [0, 0, 0],
    };
    for (icon, visible) in [message, blocked, challenge].into_iter().zip(shown) {
        if icon != 0 {
            vcall(c, icon, W_SET_VISIBLE, &[visible])?;
        }
    }
    Ok(())
}

/// `cFEStateNetMessenger_SetRowColour`: a highlighted row is orange/white, other rows are
/// coloured by the buddy's status (or cleared when the row is past the list).
pub fn net_messenger_set_row_colour(c: &mut Cpu, this: u64, row: u64, highlighted: u64) -> Flow {
    if rd(c, this, M_SCREEN) == 0 || row >= 0xf {
        return Ok(());
    }
    let row_number = row as u32;
    let persona = row_object(c, this, "persona", row_number)?;
    let overlay = row_object(c, this, "overlay", row_number)?;
    if highlighted != 0 {
        set_colour(
            c,
            overlay,
            [COLOUR_ONE, ROW_HIGHLIGHT[0], ROW_HIGHLIGHT[1], 0],
        )?;
        set_colour(c, persona, [COLOUR_ONE; 4])?;
        return Ok(());
    }
    let position = bridge(c, GET_LIST_INDEX, &[this, row])?;
    let count = list_count(c, this);
    if position >= count {
        return set_colour(c, overlay, [0; 4]);
    }
    set_colour(c, persona, [COLOUR_ONE, 0, 0, 0])?;
    let current = session(c)?;
    let begin = rd(c, this, M_LIST_BEGIN);
    let entry = c.lw(at(begin, (position as u32) << 2));
    let index = bridge(c, SESSION_ENTRY_INDEX, &[current, entry])?;
    let colour = match bridge(c, GET_BUDDY_STATUS, &[this, index])? {
        2 => [
            COLOUR_ONE,
            ROW_CONNECTED[0],
            ROW_CONNECTED[1],
            ROW_CONNECTED[2],
        ],
        0 => [COLOUR_ONE, ROW_OFFLINE, ROW_OFFLINE, ROW_OFFLINE],
        _ => [COLOUR_ONE, ROW_DEFAULT[0], ROW_DEFAULT[1], ROW_DEFAULT[2]],
    };
    set_colour(c, overlay, colour)
}

// ---------------------------------------------------------------------------------------------
// Refreshing the player list.

fn set_text(c: &mut Cpu, object: u64, string: u32) -> Flow {
    let id = hash(c, string)?;
    bridge(c, SET_TEXT_ID, &[object, id])?;
    Ok(())
}

/// `cFEStateNetMessenger_RemoveStaleNames`: drop, from the back, every name the session no
/// longer has a roster entry for.
pub fn net_messenger_remove_stale_names(c: &mut Cpu, this: u64) -> Flow {
    let count = list_count(c, this);
    let mut index = sx((count as u32).wrapping_sub(1));
    if (index as i64) < 0 {
        return Ok(());
    }
    let vector = address(this, 0x6e4);
    let mut begin = rd(c, this, M_LIST_BEGIN);
    loop {
        let offset = sx((index as u32) << 2);
        let entry = c.lw(at(begin, offset as u32));
        let current = session(c)?;
        let found = bridge(c, SESSION_ENTRY_INDEX, &[current, entry])?;
        if (found as i64) < 0 {
            let begin_now = rd(c, this, M_LIST_BEGIN);
            let end = rd(c, this, M_LIST_END);
            let position = sx((offset as u32).wrapping_add(begin_now as u32));
            let next = sx((position as u32).wrapping_add(4));
            if next != end {
                let vector_end = c.lw(at(vector, 8));
                let tail = sx(((vector_end as u32).wrapping_sub(next as u32) as i32 >> 2) as u32);
                let bytes = sx((tail as u32) << 2);
                bridge(c, VECTOR_ERASE, &[position, next, bytes])?;
            }
            let end = rd(c, this, M_LIST_END);
            wr(c, this, M_LIST_END, sx((end as u32).wrapping_sub(4)));
        }
        index = sx((index as u32).wrapping_sub(1));
        if (index as i64) < 0 {
            break;
        }
        begin = rd(c, this, M_LIST_BEGIN);
    }
    Ok(())
}

/// `cFEStateNetMessenger_UpdateNextIcons`: the "next" icons follow the pending selection.
pub fn net_messenger_update_next_icons(c: &mut Cpu, this: u64) -> Flow {
    if rd(c, this, M_SCREEN) == 0 {
        return Ok(());
    }
    bridge(c, FIND_NEXT_PENDING, &[this])?;
    let selected = rd(c, this, M_LIST_SELECTED);
    // `nor`, then `srl 31`: one for a selection that is not negative.
    let has = u64::from((!(selected as u32)) >> 31);
    for string in [0x004a_1a20, 0x0046_1570] {
        let id = hash(c, string)?;
        let screen = rd(c, this, M_SCREEN);
        let object = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
        if object != 0 {
            vcall(c, object, W_SET_VISIBLE, &[has])?;
        }
    }
    let id = hash(c, 0x0046_1840)?;
    let screen = rd(c, this, M_SCREEN);
    let challenge = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    let id = hash(c, 0x0046_1858)?;
    let screen = rd(c, this, M_SCREEN);
    let message = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if challenge == 0 || message == 0 {
        return Ok(());
    }
    if has == 0 {
        vcall(c, challenge, W_SET_VISIBLE, &[0])?;
        vcall(c, message, W_SET_VISIBLE, &[0])?;
        return Ok(());
    }
    let current = session(c)?;
    let first = rd(c, current, 0xbc);
    let last = rd(c, current, 0xc0);
    let pending = sx(((last as u32).wrapping_sub(first as u32) as i32 >> 2) as u32);
    if pending != 0 {
        vcall(c, challenge, W_SET_VISIBLE, &[has])?;
        vcall(c, message, W_SET_VISIBLE, &[0])?;
    } else {
        vcall(c, message, W_SET_VISIBLE, &[has])?;
        vcall(c, challenge, W_SET_VISIBLE, &[0])?;
    }
    Ok(())
}

/// `cFEStateNetMessenger_RefreshPlayerList`: drop stale names, then fill the visible rows from
/// the first one the list scrolled to; the menu, selection and the unused rows follow.
pub fn net_messenger_refresh_player_list(c: &mut Cpu, this: u64) -> Flow {
    if rd(c, this, M_SCREEN) == 0 {
        return Ok(());
    }
    bridge(c, REMOVE_STALE_NAMES, &[this])?;
    bridge(c, UPDATE_NEXT_ICONS, &[this])?;
    let begin = rd(c, this, M_LIST_BEGIN);
    let end = rd(c, this, M_LIST_END);
    let total = sx(((end as u32).wrapping_sub(begin as u32) as i32 >> 2) as u32);
    let mut first = rd(c, this, M_LIST_TOP);
    if total >= 0x10 {
        let remaining = sx((total as u32).wrapping_sub(first as u32));
        // `0xe < remaining` is `sltu`: a negative difference is large.
        if remaining <= 0xe {
            first = sx((total as u32).wrapping_sub(0xf));
        }
    }
    let mut filled = 0u64;
    let mut row = 0u64;
    if first < total {
        let mut begin = begin;
        loop {
            let entry = c.lw(at(begin, (first as u32) << 2));
            let current = session(c)?;
            let index = bridge(c, SESSION_ENTRY_INDEX, &[current, entry])?;
            if (index as i64) < 0 {
                bridge(c, SET_ROW, &[this, row, 0, u64::MAX])?;
            } else {
                filled = sx((filled as u32).wrapping_add(1));
                let current = session(c)?;
                let name = bridge(c, SESSION_GET_NAME, &[current, index])?;
                bridge(c, SET_ROW, &[this, row, name, index])?;
                bridge(c, SET_ROW_COLOUR, &[this, row, 0])?;
            }
            row = sx((row as u32).wrapping_add(1));
            first = sx((first as u32).wrapping_add(1));
            if (row as i64) >= 15 {
                break;
            }
            let current_begin = rd(c, this, M_LIST_BEGIN);
            let count = list_count_from(c, this, current_begin);
            if first >= count {
                break;
            }
            begin = current_begin;
        }
    }
    let id = hash(c, 0x0046_1590)?;
    let screen = rd(c, this, M_SCREEN);
    let menu = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if menu != 0 {
        let count = list_count(c, this);
        let shown = c.lbu(at(menu, MENU_COUNT));
        if shown != count {
            bridge(c, MENU_SET_ROWS, &[menu, count & 0xff])?;
            if list_count(c, this) == 0 {
                bridge(c, MENU_SET_ROWS, &[menu, 1])?;
            }
        }
        let selected = c.lbu(at(menu, MENU_SELECTED));
        let shown_row = bridge(c, SHOW_BUDDY_INFO, &[this, selected])?;
        if shown_row != 0 && list_count(c, this) != 0 {
            let selected = c.lbu(at(menu, MENU_SELECTED));
            let scroll = c.lbu(at(menu, MENU_SCROLL));
            bridge(
                c,
                HIGHLIGHT_ROW,
                &[this, sx((selected as u32).wrapping_sub(scroll as u32))],
            )?;
            let scroll = c.lbu(at(menu, MENU_SCROLL));
            let selected = c.lbu(at(menu, MENU_SELECTED));
            bridge(
                c,
                SET_ROW_COLOUR,
                &[this, sx((selected as u32).wrapping_sub(scroll as u32)), 1],
            )?;
        } else {
            bridge(c, HIGHLIGHT_ROW, &[this, u64::MAX])?;
        }
    }
    row = filled;
    while (row as i64) < 15 {
        bridge(c, SET_ROW, &[this, row, 0, u64::MAX])?;
        bridge(c, SET_ROW_COLOUR, &[this, row, 0])?;
        row = sx((row as u32).wrapping_add(1));
    }
    Ok(())
}

/// The list count with the begin pointer the caller already read.
fn list_count_from(c: &mut Cpu, this: u64, begin: u64) -> u64 {
    let end = rd(c, this, M_LIST_END);
    sx(((end as u32).wrapping_sub(begin as u32) as i32 >> 2) as u32)
}

/// The scroll track (`ScrollVector`) and thumb (`ScrollButton`) widgets of the player list screen.
const SCROLL_TRACK_NAME: u32 = 0x0046_1778;
const SCROLL_THUMB_NAME: u32 = 0x0046_1788;
/// Widget slot `getSize(sVec3*)` and the widget's position vector.
const W_GET_SIZE: u32 = 0xa0;
const W_POSITION: u32 = 0x44;

/// `cFEStateNetMessenger_UpdateScrollBar(this, position, count)` (0x1a5128): put the scroll thumb
/// at `position` of `count` along the track: `thumb = track.position + (-2, position * step, 0)`
/// with `step = (track height - 15) / (count - 1, or count below 2)`, then show both. Nothing
/// happens without a screen, for `position < 0`, `count < position`, `count <= 0` or a missing
/// widget. PS2 FPU arithmetic; the thumb's z becomes the track's z, as the old body copied it.
pub fn net_messenger_update_scroll_bar(c: &mut Cpu, this: u64, position: u64, count: u64) -> Flow {
    if rd(c, this, M_SCREEN) == 0 {
        return Ok(());
    }
    if (position as i64) < 0 || (count as i64) < (position as i64) || (count as i64) <= 0 {
        return Ok(());
    }
    let id = hash(c, SCROLL_TRACK_NAME)?;
    let screen = rd(c, this, M_SCREEN);
    let track = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    let id = hash(c, SCROLL_THUMB_NAME)?;
    let screen = rd(c, this, M_SCREEN);
    let thumb = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if thumb == 0 || track == 0 {
        return Ok(());
    }
    // `getSize` writes the track's size through the pointer it is lent (a real boundary: a
    // virtual slot); only the height is read back.
    let height = lend(c, WORDS_LENT, |c, size| -> R<FpuF32> {
        put_words(c, size, &[0; 3]);
        vcall(c, track, W_GET_SIZE, &[sx(size)])?;
        Ok(FpuF32(c.lw(size + 4) as u32))
    })?;
    let x = FpuF32(rd(c, track, W_POSITION) as u32);
    let y = FpuF32(rd(c, track, W_POSITION + 4) as u32);
    let z = rd(c, track, W_POSITION + 8);
    let steps = if (count as i64) < 2 {
        count
    } else {
        count.wrapping_sub(1)
    };
    let step = (height + FpuF32::from_f32(-15.0)).div(FpuF32::from_i32(steps as i32));
    let thumb_y = y + FpuF32::from_i32(position as i32) * step;
    let thumb_x = x + FpuF32::from_f32(-2.0);
    wr(c, thumb, W_POSITION, u64::from(thumb_x.0));
    wr(c, thumb, W_POSITION + 4, u64::from(thumb_y.0));
    wr(c, thumb, W_POSITION + 8, z);
    vcall(c, thumb, W_SET_VISIBLE, &[1])?;
    vcall(c, track, W_SET_VISIBLE, &[1])?;
    Ok(())
}

/// `cFEStateNetMessenger_SetRow`: one row's icon, name and colour.
pub fn net_messenger_set_row(c: &mut Cpu, this: u64, row: u64, name: u64, extra: u64) -> Flow {
    if row >= 0xf {
        return Ok(());
    }
    if name == 0 {
        bridge(c, SET_ROW_ICON, &[this, row, 3])?;
        bridge(c, SET_ROW_NAME, &[this, row, 0x004a_1390, extra])?;
        bridge(c, SET_ROW_COLOUR, &[this, row, 1])?;
        return Ok(());
    }
    let current = session(c)?;
    let icon = if bridge(c, SESSION_HAS_CHALLENGER, &[current, name])? != 0 {
        2
    } else {
        let current = session(c)?;
        if bridge(c, SESSION_IS_BLOCKED, &[current, name])? != 0 {
            0
        } else {
            let current = session(c)?;
            if bridge(c, SESSION_HAS_MESSAGE, &[current, name])? != 0 {
                1
            } else {
                3
            }
        }
    };
    bridge(c, SET_ROW_ICON, &[this, row, icon])?;
    bridge(c, SET_ROW_NAME, &[this, row, name, extra])?;
    Ok(())
}

/// `cFEStateNetMessenger_ShowBuddyInfo`: the name and presence texts for list row `index`.
/// Answers 1 when a buddy is shown, 0 otherwise.
pub fn net_messenger_show_buddy_info(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    if rd(c, this, M_SCREEN) == 0 {
        return Ok(0);
    }
    let id = hash(c, 0x0046_17a8)?;
    let screen = rd(c, this, M_SCREEN);
    let name_text = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    let id = hash(c, 0x0046_1558)?;
    let screen = rd(c, this, M_SCREEN);
    let status_text = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    // The twin tests the status widget (0x1a60d8) and then the name widget (0x1a60dc).
    if status_text == 0 || name_text == 0 {
        return Ok(0);
    }
    let end = rd(c, this, M_LIST_END);
    let begin = rd(c, this, M_LIST_BEGIN);
    let count = sx(((end as u32).wrapping_sub(begin as u32) as i32 >> 2) as u32);
    if count == 0 {
        bridge(c, SET_ASCII_STRING, &[name_text, 0x004a_1390])?;
        let current = session(c)?;
        if rd(c, current, 0xe8) != 0 {
            set_text(c, status_text, 0x0046_17b8)?;
        } else {
            set_text(c, status_text, 0x0046_17c8)?;
            session(c)?;
        }
        return Ok(0);
    }
    if (index as i64) >= (count as i64) {
        return Ok(0);
    }
    let entry = c.lw(at(begin, (index as u32) << 2));
    let current = session(c)?;
    let id = bridge(c, SESSION_ENTRY_INDEX, &[current, entry])?;
    let current = session(c)?;
    let name = bridge(c, SESSION_GET_NAME, &[current, id])?;
    if name == 0 {
        return Ok(0);
    }
    bridge(
        c,
        BX_STRING_FROM_ASCII,
        &[address(this, M_SELECTED_NAME), name],
    )?;
    bridge(c, SET_ASCII_STRING, &[name_text, name])?;
    vcall(c, name_text, W_SET_VISIBLE, &[1])?;
    vcall(c, status_text, W_SET_VISIBLE, &[1])?;
    let current = session(c)?;
    if bridge(c, SESSION_IS_CONNECTED, &[current, id])? == 0 {
        set_text(c, status_text, 0x0046_17e0)?;
    } else {
        let current = session(c)?;
        let presence = bridge(c, SESSION_PRESENCE, &[current, id])?;
        bridge(c, SHOW_BUDDY_PRESENCE, &[this, name, presence])?;
    }
    Ok(1)
}

// ---------------------------------------------------------------------------------------------
// NetFE statistics widgets, the blank screen and the popup option tables.

const MEMSET: u32 = 0x0041_6210;
const BLANK_VTABLE: u32 = 0x0046_b6f8;
const POPUP_CFG_VTABLE: u32 = 0x0046_cca8;
const POPUP_CFG_DEFAULT_VECTOR: u32 = 0x004f_f0d8;

/// `.sdata` bits at `gp - 0x5948 ..= gp - 0x5910`: the connection-quality bar colours (green,
/// yellow, red; alpha first).
const QUALITY_GREEN: [u32; 3] = [0x3e61_47ae, 0x3f0a_3d71, 0x3dcc_cccd];
const QUALITY_YELLOW: [u32; 3] = [0x3f73_3333, 0x3f51_eb85, 0x3e4c_cccd];
const QUALITY_RED: [u32; 3] = [0x3f4c_cccd, 0x3e23_d70a, 0x3ca3_d70a];

/// `NetFE_SetQualityIcons`: `ping` selects how many of the five bars of `slot` light up and
/// in which colour (the bars are widgets `quality{slot + 1}{a..e}`).
pub fn net_fe_set_quality_icons(c: &mut Cpu, screen: u64, slot: u64, ping: u64) -> Flow {
    if screen == 0 {
        return Ok(());
    }
    let slot_number = (slot as u32).wrapping_add(1) as i32;
    let mut bars = [0u64; 5];
    for (letter, bar) in bars.iter_mut().enumerate() {
        let name = format!("quality{slot_number}{}", (b'a' + letter as u8) as char);
        let id = sx(crate::ui_boundaries::str_hash_bytes(name.as_bytes()));
        let object = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
        // A missing bar leaves its slot unwritten; the old loop below then used whatever
        // the stack held there.
        *bar = object;
    }
    let low = ping as u32;
    let (lit, colour) = if low.wrapping_sub(0xc9) < 0x63 {
        (
            4,
            [
                COLOUR_ONE,
                QUALITY_GREEN[0],
                QUALITY_GREEN[1],
                QUALITY_GREEN[2],
            ],
        )
    } else if low.wrapping_sub(0x12d) < 0x63 {
        (
            3,
            [
                COLOUR_ONE,
                QUALITY_YELLOW[0],
                QUALITY_YELLOW[1],
                QUALITY_YELLOW[2],
            ],
        )
    } else if low.wrapping_sub(0x191) < 0x63 {
        (
            2,
            [
                COLOUR_ONE,
                QUALITY_YELLOW[0],
                QUALITY_YELLOW[1],
                QUALITY_YELLOW[2],
            ],
        )
    } else if (ping as i64) < 501 {
        (
            5,
            [
                COLOUR_ONE,
                QUALITY_GREEN[0],
                QUALITY_GREEN[1],
                QUALITY_GREEN[2],
            ],
        )
    } else {
        (
            1,
            [COLOUR_ONE, QUALITY_RED[0], QUALITY_RED[1], QUALITY_RED[2]],
        )
    };
    for (index, &bar) in bars.iter().enumerate() {
        if bar == 0 {
            (c.hooks.fatal)(c, 0x001a_ad50, "connection quality bar widget missing");
            return Err(Unwound);
        }
        if index < lit {
            vcall(c, bar, W_SET_VISIBLE, &[1])?;
            set_colour(c, bar, colour)?;
        } else {
            vcall(c, bar, W_SET_VISIBLE, &[0])?;
        }
    }
    Ok(())
}

/// `FEScreenBlank_ctor`.
pub fn fe_screen_blank_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    bridge(c, NETFE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, VTABLE, BLANK_VTABLE as u64);
    Ok(this)
}

/// `FEScreenBlank_ctor_2`: the same, constructing the base with no engine or owner.
pub fn fe_screen_blank_ctor_2(c: &mut Cpu, this: u64, a3: u64) -> R<u64> {
    bridge(c, NETFE_CTOR, &[this, 0, 0, a3])?;
    wr(c, this, VTABLE, BLANK_VTABLE as u64);
    Ok(this)
}

/// `FEScreenBlank_dtor`: restore the vtable, then the base destructor answers.
pub fn fe_screen_blank_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, VTABLE, BLANK_VTABLE as u64);
    bridge(c, NETFE_DTOR, &[this, flags, a2, a3])
}

/// `FEScreenBlank_Init`: create and start the screen; answers what the start answered.
pub fn fe_screen_blank_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, M_ENGINE);
    let name = hash(c, 0x004a_1a78)?;
    let screen = bridge(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, M_SCREEN, screen);
    if screen == 0 {
        return Ok(screen);
    }
    bridge(c, PLAY_FRAME, &[screen, 0, 0])
}

/// `NetFE_ClearPlayerStats`: blank the six statistics texts.
pub fn net_fe_clear_player_stats(c: &mut Cpu, screen: u64) -> Flow {
    if screen == 0 {
        return Ok(());
    }
    for string in [
        0x0046_3108,
        0x0046_34e8,
        0x0046_34f8,
        0x0046_3508,
        0x0046_3520,
        0x0046_3538,
    ] {
        let id = hash(c, string)?;
        let text = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
        if text != 0 {
            bridge(c, SET_ASCII_STRING, &[text, 0x004a_1390])?;
        }
    }
    Ok(())
}

/// `NetFE_ShowPlayerConnQuality`: the connection caption and the bars for the message's ping.
pub fn net_fe_show_player_conn_quality(c: &mut Cpu, screen: u64, message: u64) -> Flow {
    let id = hash(c, 0x0046_3538)?;
    let text = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if text == 0 {
        return Ok(());
    }
    set_text(c, text, 0x0046_35c0)?;
    let ping = rd(c, message, 0xc);
    bridge(c, SET_QUALITY_ICONS, &[screen, 0, ping])?;
    Ok(())
}

// --- the popup confirm option tables -----------------------------------------------------------

/// `cFEPopupConfirm_CfgReset`: clear every option slot and restore the defaults.
pub fn popup_cfg_reset(c: &mut Cpu, this: u64) -> Flow {
    for field in [0x4, 0xc, 0x14, 0x1c] {
        bridge(c, MEMSET, &[address(this, field), 0, 8])?;
    }
    let mut option = address(this, 0x24);
    let mut confirm = address(this, 0x54);
    for _ in 0..5 {
        bridge(c, MEMSET, &[option, 0, 8])?;
        option = sx((option as u32).wrapping_add(8));
        bridge(c, MEMSET, &[confirm, 0, 0xc])?;
        confirm = sx((confirm as u32).wrapping_add(0xc));
    }
    bridge(c, MEMSET, &[address(this, 0x4c), 0, 8])?;
    for (field, value) in [
        (0x98, 0),
        (0xbc, 1),
        (0xa8, 1),
        (0x94, 0),
        (0xb8, 0),
        (0xb0, 0),
        (0, 0),
        (0x90, 0),
    ] {
        wr(c, this, field, value);
    }
    // The default 12-byte vector: an unaligned doubleword and a word.
    let first = c.lw(POPUP_CFG_DEFAULT_VECTOR);
    let second = c.lw(POPUP_CFG_DEFAULT_VECTOR + 4);
    let third = c.lw(POPUP_CFG_DEFAULT_VECTOR + 8);
    wr(c, this, 0x9c, first);
    wr(c, this, 0xa0, second);
    wr(c, this, 0xa4, third);
    wr(c, this, 0xac, u64::MAX);
    wr(c, this, 0xb4, 0);
    wr(c, this, 0xc0, 0);
    Ok(())
}

/// `cFEPopupConfirm_CfgCtor`.
pub fn popup_cfg_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, 0xc8, POPUP_CFG_VTABLE as u64);
    bridge(c, POPUP_CFG_RESET, &[this])?;
    Ok(this)
}

/// `cFEPopupConfirm_CfgDtor`: only a deleting destructor frees the object.
pub fn popup_cfg_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, 0xc8, POPUP_CFG_VTABLE as u64);
    if flags & 1 != 0 {
        bridge(c, OPERATOR_DELETE, &[this, flags & 1])?;
    }
    Ok(())
}

fn option_slot(this: u64, index: u64) -> u32 {
    (this as u32).wrapping_add((index as u32) << 3)
}

fn set_option(c: &mut Cpu, this: u64, index: u64, value: u64, kind: u64) {
    let slot = option_slot(this, index);
    c.sw(slot.wrapping_add(0x28), value);
    c.sw(slot.wrapping_add(0x24), kind);
}

/// `cFEPopupConfirm_CfgSetOptionString`.
pub fn popup_cfg_set_option_string(c: &mut Cpu, this: u64, index: u64, value: u64) {
    set_option(c, this, index, value, 2);
}

/// `cFEPopupConfirm_CfgSetOptionWideString`.
pub fn popup_cfg_set_option_wide_string(c: &mut Cpu, this: u64, index: u64, value: u64) {
    set_option(c, this, index, value, 1);
}

/// `cFEPopupConfirm_CfgSetOptionTextId`.
pub fn popup_cfg_set_option_text_id(c: &mut Cpu, this: u64, index: u64, value: u64) {
    set_option(c, this, index, value, 3);
}

/// `cFEPopupConfirm_CfgGetOption`: the address of option `index`.
pub fn popup_cfg_get_option(this: u64, index: u64) -> u32 {
    option_slot(this, index).wrapping_add(0x24)
}

fn confirm_slot(this: u64, index: u64) -> u32 {
    (this as u32).wrapping_add((index as u32).wrapping_mul(12))
}

fn set_confirm(c: &mut Cpu, this: u64, index: u64, value: u64, extra: u64, kind: u64) {
    let slot = confirm_slot(this, index);
    c.sw(slot.wrapping_add(0x58), value);
    c.sw(slot.wrapping_add(0x54), kind);
    c.sw(slot.wrapping_add(0x5c), extra);
}

/// `cFEPopupConfirm_CfgSetOptionConfirmWide`.
pub fn popup_cfg_set_option_confirm_wide(
    c: &mut Cpu,
    this: u64,
    index: u64,
    value: u64,
    extra: u64,
) {
    set_confirm(c, this, index, value, extra, 1);
}

/// `cFEPopupConfirm_CfgClearOptionConfirm`.
pub fn popup_cfg_clear_option_confirm(c: &mut Cpu, this: u64, index: u64) {
    c.sw(confirm_slot(this, index).wrapping_add(0x54), 0);
}

/// `cFEPopupConfirm_CfgSetOptionConfirmTextId`.
pub fn popup_cfg_set_option_confirm_text_id(
    c: &mut Cpu,
    this: u64,
    index: u64,
    value: u64,
    extra: u64,
) {
    set_confirm(c, this, index, value, extra, 3);
}

/// `cFEPopupConfirm_CfgGetOptionConfirm`: the address of confirm slot `index`.
pub fn popup_cfg_get_option_confirm(this: u64, index: u64) -> u32 {
    confirm_slot(this, index).wrapping_add(0x54)
}

// ---------------------------------------------------------------------------------------------
// n47: bodies whose old frames held private scratch.

/// `cFEStateNetMessenger_FindNextPending(this)` (0x1a52b0): the first pending buddy (a message,
/// else a challenge) is looked up in the name list and its index recorded at `+0x6f8` (-1 when
/// nothing is pending). The old frame's `cBXString` copy of the name is an owned text value
/// (`ssx3_game_bx` cores); the search compares that text, as `FindNameStr` read it through the
/// cell. The session accessor is inlined at every use, as compiled.
pub fn net_messenger_find_next_pending(c: &mut Cpu, this: u64) -> Flow {
    let mut name = 0u64;
    let first = session(c)?;
    let begin = rd(c, first, 0xbc);
    let end = rd(c, first, 0xc0);
    if ((end as u32).wrapping_sub(begin as u32) as i32 >> 2) != 0 {
        let current = session(c)?;
        name = bridge(c, SESSION_PEER_NAME, &[current, 0])?;
    }
    if name == 0 {
        let current = session(c)?;
        if (bridge(c, SESSION_PENDING_COUNT, &[current])? as i64) > 0 {
            let current = session(c)?;
            name = bridge(c, SESSION_PENDING_NAME, &[current, 0])?;
        }
    }
    if name == 0 {
        wr(c, this, M_LIST_SELECTED, u64::MAX);
        return Ok(());
    }
    // `cBXString` copy of the peer's name (its text pointer is the first word of the object).
    let source = c.lw(name as u32) as u32;
    let text = bx_string_ctor_copy_value(c, source)?;
    // `FindNameStr` reads the text pointer through the cell it is lent (a legacy-style call).
    let found = lend(c, WORDS_LENT, |c, cell| {
        put_words(c, cell, &[text]);
        bridge(c, FIND_NAME_STR, &[this, sx(cell)])
    })?;
    wr(c, this, M_LIST_SELECTED, found);
    bx_string_dtor_value(c, text)?;
    Ok(())
}

const NETFE_READ_OR_SEND_MESSAGE: u32 = 0x001a_bb30;
const NETFE_OPEN_CHALLENGE_POPUP: u32 = 0x001a_bcd0;
const NETFE_SHOW_MAX_BUDDIES_POPUP: u32 = 0x001a_bed8;

/// Show the "buddy list full" popup, or forward the child event, by the toggle's status word.
fn toggle_followup(c: &mut Cpu, this: u64, event: u64, status: u32, kind: u64) -> Flow {
    if status == 1 {
        // The old body leaves the event in `a1`; the callee reads only `this`.
        bridge(c, NETFE_SHOW_MAX_BUDDIES_POPUP, &[this, event])?;
    } else {
        bridge(c, NETFE_ON_CHILD_EVENT, &[this, event, kind])?;
    }
    Ok(())
}

/// `cFEStateNetMessenger_v34` (0x1a49a0): the user-actions popup result: 15 challenges, 16 reads
/// or writes a message, 17 toggles the buddy entry, 18 toggles the block entry (the toggles'
/// status word is an owned value: 1 means the list is full); other kinds go to the base.
pub fn net_messenger_v34(c: &mut Cpu, this: u64, event: u64, kind: u64) -> Flow {
    match kind {
        0x10 => {
            bridge(c, NETFE_ON_CHILD_EVENT, &[this, event, 0x10])?;
            let user = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            bridge(c, NETFE_READ_OR_SEND_MESSAGE, &[this, user, event, 0x10])?;
        }
        0xf => {
            let user = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            bridge(c, NETFE_OPEN_CHALLENGE_POPUP, &[this, user, event, 0xf, 1])?;
        }
        0x11 => {
            let user = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            let (_, status) = crate::feasyncfile_2::toggle_messenger_buddy_value(c, this, user)?;
            toggle_followup(c, this, event, status, 0x11)?;
            bridge(c, BUILD_BUDDY_LIST, &[this])?;
            bridge(c, REFRESH_PLAYER_LIST, &[this])?;
        }
        0x12 => {
            let user = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            let (_, status) = crate::feasyncfile_2::toggle_block_user_value(c, this, user)?;
            toggle_followup(c, this, event, status, 0x12)?;
            bridge(c, BUILD_BUDDY_LIST, &[this])?;
        }
        _ => {
            bridge(c, NETFE_ON_CHILD_EVENT, &[this, event, kind])?;
        }
    }
    Ok(())
}

/// `cFEStateNetMessenger_v35` (0x1a4b20): the same for the other popup: 15 reads or writes a
/// message, 16 toggles the buddy entry, 17 toggles the block entry.
pub fn net_messenger_v35(c: &mut Cpu, this: u64, event: u64, kind: u64) -> Flow {
    match kind {
        0xf => {
            bridge(c, NETFE_ON_CHILD_EVENT, &[this, event, 0xf])?;
            let user = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            bridge(c, NETFE_READ_OR_SEND_MESSAGE, &[this, user, event, 0xf])?;
        }
        0x10 => {
            let user = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            let (_, status) = crate::feasyncfile_2::toggle_messenger_buddy_value(c, this, user)?;
            toggle_followup(c, this, event, status, 0x10)?;
            bridge(c, BUILD_BUDDY_LIST, &[this])?;
            bridge(c, REFRESH_PLAYER_LIST, &[this])?;
        }
        0x11 => {
            let user = bridge(c, NETFE_GET_SELECTED_USER, &[this])?;
            let (_, status) = crate::feasyncfile_2::toggle_block_user_value(c, this, user)?;
            toggle_followup(c, this, event, status, 0x11)?;
            bridge(c, BUILD_BUDDY_LIST, &[this])?;
            bridge(c, REFRESH_PLAYER_LIST, &[this])?;
        }
        _ => {
            bridge(c, NETFE_ON_CHILD_EVENT, &[this, event, kind])?;
        }
    }
    Ok(())
}

/// `cFEStateNetMessenger_RefreshRosterEntries` (0x1a6f70): every temporary roster entry with no
/// challenge and no message waiting is moved to the temporary list (kind 2). The status word of
/// `BuddyMan_ChangeRosterEntry` is an owned value nothing reads (the old frame word was never
/// initialised: zero here). The session accessor runs before every callee, as inlined.
pub fn net_messenger_refresh_roster_entries(c: &mut Cpu) -> Flow {
    let current = session(c)?;
    let count = bridge(c, SESSION_ENTRY_COUNT, &[current])?;
    if (count as i64) <= 0 {
        return Ok(());
    }
    let mut index: i32 = 0;
    loop {
        let current = session(c)?;
        let name = bridge(c, SESSION_GET_NAME, &[current, sx(index as u32)])?;
        if name != 0 {
            let current = session(c)?;
            let temporary = bridge(c, SESSION_IS_PENDING, &[current, sx(index as u32)])?;
            if temporary != 0 {
                let current = session(c)?;
                let challenger = bridge(c, SESSION_HAS_CHALLENGER, &[current, name])?;
                let current = session(c)?;
                let message = bridge(c, SESSION_HAS_MESSAGE, &[current, name])?;
                if challenger == 0 && message == 0 {
                    let current = session(c)?;
                    ssx3_game_dirtysock::tagsunk_23::buddy_man_change_roster_entry_value(
                        c, current, name, 2, 0,
                    )?;
                }
            }
        }
        index = index.wrapping_add(1);
        if !((sx(index as u32) as i64) < (count as i64)) {
            return Ok(());
        }
    }
}

const SET_UNICODE_STRING: u32 = 0x003a_0e90;
const PING_PLAYER: u32 = 0x0025_dd08;
const TEXT_GET_FONT: u32 = 0x003a_04f0;
/// `" "`-style separator text (two characters) the presence line puts between name and tags.
const PRESENCE_SEPARATOR: u32 = 0x004a_1390;
/// The `%s%d` format of the statistics lines (a `char*` format of `UStr_SprintfAsciiFmt`).
const STATS_FORMAT: u32 = 0x004a_1a88;
/// Presence tag keys: state, (unused number), three strings.
const TAG_STATE: u32 = 0x004a_1a28;
const TAG_STRING_1: u32 = 0x004a_1a38;
const TAG_DEFAULT: u32 = 0x004a_1408;
const PRESENCE_VIEW_FIND: i64 = 0x20;

/// The guest memory lent (`scratch::lend`) for `units` and their terminator.
fn units_lent(units: &[u16]) -> u32 {
    2 * (units.len() as u32 + 1) + 0x10
}

/// Write `units` and a terminator at `at`, for a register-level call that reads them.
fn put_units(c: &mut Cpu, at: u32, units: &[u16]) {
    for (i, unit) in units.iter().enumerate() {
        c.sh(at.wrapping_add(2 * i as u32), u64::from(*unit));
    }
    c.sh(at.wrapping_add(2 * units.len() as u32), 0);
}

/// The UTF-16 units of the guest string at `at`, up to its NUL.
fn guest_units(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut units = Vec::new();
    while units.len() < 0x4000 {
        let unit = c.lhu(at.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    units
}

/// The localised text for the key literal at `literal`: the locale object's lookup slot with the
/// literal's hash (the object and table are read before the hash call, the method after it).
fn locale_text(c: &mut Cpu, literal: u32) -> R<u64> {
    let world = c.lw(global(c, WORLD_GP));
    let object = rd(c, world, WORLD_LOCALE);
    let table = rd(c, object, 4) as u32;
    let delta = c.lh(table.wrapping_add(LOCALE_LOOKUP)) as u32;
    let receiver = address(object, delta);
    let id = hash(c, literal)?;
    let method = c.lw(table.wrapping_add(LOCALE_LOOKUP + 4)) as u32;
    bridge(c, method, &[receiver, id])
}

/// `cUIText::setUnicodeString(widget, text)`: the text is lent to the call.
fn set_unicode(c: &mut Cpu, widget: u64, units: &[u16]) -> R<()> {
    lend(c, units_lent(units), |c, buffer| -> R<()> {
        put_units(c, buffer, units);
        bridge(c, SET_UNICODE_STRING, &[widget, sx(buffer)])?;
        Ok(())
    })
}

/// An old-code fault of the owned wide formatter: halt with its message.
fn text_fault<T>(c: &mut Cpu, pc: u32, fault: ssx3_game_sys::wprintf::OwnedFault) -> R<T> {
    c.fatal(pc, &format!("UStr_Sprintf: {fault:?}"));
    Err(Unwound)
}

/// `NetFE_ShowPlayerStats(screen, msg)` (0x1afa60): remember the opponent's statistics, ping the
/// player, and fill the five text widgets (name, rank, games played, win ratio, disconnects), in
/// that order. The `cBXString` copy of the opponent's name is an owned value; each line's text is
/// formatted natively (`%s%d`-style formats over the localised label) and lent to
/// `setUnicodeString`.
pub fn net_fe_show_player_stats(c: &mut Cpu, screen: u64, msg: u64) -> Flow {
    use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_checked};
    const PC: u32 = 0x001a_fa60;
    let stats = |field: u32| at(msg, 0x18 + field);
    // `cBXString nameStr(LobbyMan_mLobbyMan->mOpponent)`: a copy of the opponent cell at +0x98
    // (the same shared text, one more reference).
    let lobby = c.lw(global(c, SESSION_NAME_GP));
    let opponent = rd(c, lobby, 0x98) as u32;
    let name = bx_string_ctor_copy_value(c, opponent)?;
    // The statistics block (20 bytes at msg+0x18) is copied into the lobby manager.
    let lobby = c.lw(global(c, SESSION_NAME_GP));
    for i in 0..20 {
        let byte = c.lbu(stats(i));
        c.sb(at(lobby, 0xcc + i), byte);
    }
    let lobby = c.lw(global(c, SESSION_NAME_GP));
    let address_word = rd(c, msg, 0x14);
    bridge(c, PING_PLAYER, &[lobby, sx(name), address_word])?;

    let id = hash(c, 0x0046_3108)?;
    let widget = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if widget != 0 {
        bridge(c, SET_ASCII_STRING, &[widget, sx(name)])?;
    }

    // One line: the localised label, then the number(s) (`%s%d`-style formats).
    let label_line = |c: &mut Cpu, key: u32, label: u32, field: u32| -> Flow {
        let id = hash(c, key)?;
        let widget = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
        if widget == 0 {
            return Ok(());
        }
        let text = locale_text(c, label)? as u32;
        let value = c.lw(stats(field)) as u32;
        let label_units = guest_units(c, text);
        let format = guest_c_string(c, STATS_FORMAT);
        let units = match ustr_sprintf_ascii_checked(
            &format,
            &[WArg::Wide(Some(&label_units)), WArg::Int(value)],
        ) {
            Ok(units) => units,
            Err(fault) => return text_fault(c, PC, fault),
        };
        set_unicode(c, widget, &units)
    };
    // Rank, then games played.
    label_line(c, 0x0046_34e8, 0x0046_3550, 0)?;
    label_line(c, 0x0046_34f8, 0x0046_3568, 8)?;

    // Win ratio: wins / games as a percentage.
    let id = hash(c, 0x0046_3508)?;
    let widget = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if widget != 0 {
        let wins = rd(c, msg, 0x1c);
        let games = rd(c, msg, 0x20);
        let hundred = FpuF32::from_f32(100.0);
        let percent = if (wins as i64) < (games as i64) {
            FpuF32::from_i32(wins as u32 as i32).div(FpuF32::from_i32(games as u32 as i32))
                * hundred
        } else if wins != 0 {
            hundred
        } else {
            FpuF32(0)
        };
        let text = locale_text(c, 0x0046_3580)? as u32;
        let label_units = guest_units(c, text);
        let wins = c.lw(stats(4)) as u32;
        let games = c.lw(stats(8)) as u32;
        // `fptodp`: the single widened to a double.
        let double = f64::from(f32::from_bits(percent.0));
        let format = guest_c_string(c, 0x0046_3590);
        let units = match ustr_sprintf_ascii_checked(
            &format,
            &[
                WArg::Wide(Some(&label_units)),
                WArg::Int(wins),
                WArg::Int(games),
                WArg::Double(double),
            ],
        ) {
            Ok(units) => units,
            Err(fault) => return text_fault(c, PC, fault),
        };
        set_unicode(c, widget, &units)?;
    }
    // Disconnects.
    label_line(c, 0x0046_3520, 0x0046_35a8, 12)?;
    bx_string_dtor_value(c, name)?;
    Ok(())
}

/// `cFEStateNetMessenger_ShowBuddyPresence(this, name, mode)` (0x1a7390): the presence line of
/// the peer record `name` (its tag text at +0x54). Mode 0 shows `name + sep + tags`, wrapped to
/// the name widget (the overflow goes to the status widget); other modes show the status text of
/// the presence state (localised keys, the room name, or a localised format over the room). The
/// tag fields and the UTF-8 decode, the strings and the formats are owned values; only the
/// wrapped line is lent to `Font_FindLineBreakW` and its pieces to `setUnicodeString`.
pub fn net_messenger_show_buddy_presence(c: &mut Cpu, this: u64, name: u64, mode: u64) -> Flow {
    use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_checked};
    const PC: u32 = 0x001a_7390;
    if rd(c, this, M_SCREEN) == 0 || name == 0 {
        return Ok(());
    }
    let id = hash(c, 0x0046_17a8)?;
    let screen = rd(c, this, M_SCREEN);
    let name_widget = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    let id = hash(c, 0x0046_1558)?;
    let screen = rd(c, this, M_SCREEN);
    let status_widget = bridge(c, GET_OBJECT_BY_HASH, &[screen, id])?;
    if status_widget == 0 {
        return Ok(());
    }
    let tags = at(name, 0x54);
    // The state number; the second number and the three strings the old body also read are
    // pure reads of the tag text, of which only the first string (the room) is used.
    let field = ssx3_game_dirtysock::tags::tag_field_find(c, tags, TAG_STATE);
    let state = ssx3_game_dirtysock::tags_3::tag_field_get_number(c, field, u64::MAX);
    let field = ssx3_game_dirtysock::tags::tag_field_find(c, tags, TAG_STRING_1);
    let room = ssx3_game_dirtysock::tags_3::string_value(c, field, PRESENCE_VIEW_FIND, TAG_DEFAULT);
    if mode == 0 {
        let mut line = guest_c_string(c, name as u32);
        line.extend(guest_c_string(c, PRESENCE_SEPARATOR));
        line.extend(guest_c_string(c, tags));
        let wide = ssx3_game_dirtysock::lobbyutil_3::utf8_decode_to_ucs2_bytes(c, 0x60, &line);
        // `getSize(float[4])` (virtual slot at +0xa0) fills the lent vector; only x is read.
        let table = rd(c, name_widget, VTABLE) as u32;
        let delta = c.lh(table.wrapping_add(0xa0)) as u32;
        let target = c.lw(table.wrapping_add(0xa4)) as u32;
        let receiver = address(name_widget, delta);
        let width_bits = lend(c, WORDS_LENT, |c, cell| -> R<u32> {
            put_words(c, cell, &[0; 4]);
            bridge(c, target, &[receiver, sx(cell)])?;
            Ok(c.lw(cell) as u32)
        })?;
        let scale_bits = rd(c, name_widget, 0x50) as u32;
        let font = bridge(c, TEXT_GET_FONT, &[name_widget])?;
        // The wrapped line and the rest are lent to the setters (and the source to the wrapper).
        return lend(c, units_lent(&wide), |c, source| {
            put_units(c, source, &wide);
            lend(c, 0x60 * 2 + 0x10, |c, wrapped| -> R<()> {
                let rest = ssx3_game_render::font_5::font_find_line_break_w(
                    c,
                    font as u32,
                    sx(source),
                    wrapped,
                    0x30,
                    FpuF32(scale_bits),
                    FpuF32(width_bits),
                );
                bridge(c, SET_UNICODE_STRING, &[name_widget, sx(wrapped)])?;
                if rest != 0 {
                    bridge(c, SET_UNICODE_STRING, &[status_widget, rest])?;
                } else {
                    bridge(
                        c,
                        SET_ASCII_STRING,
                        &[status_widget, sx(PRESENCE_SEPARATOR)],
                    )?;
                }
                Ok(())
            })
        });
    }
    // Plain status texts by state (state 3 and 7..9 are composed below).
    let id_literal = match state {
        0 => Some(0x0046_1868),
        1 => Some(0x0046_17e0),
        2 => Some(0x0046_1880),
        4 => Some(0x0046_1898),
        5 => Some(0x0046_18b0),
        6 => Some(0x0046_18e0),
        10 => Some(0x0046_18c8),
        _ => None,
    };
    if let Some(literal) = id_literal {
        let id = hash(c, literal)?;
        bridge(c, SET_TEXT_ID, &[status_widget, id])?;
        return Ok(());
    }
    match state {
        3 => {
            let text = locale_text(c, 0x0046_18f8)? as u32;
            let separator = [
                c.lbu(PRESENCE_SEPARATOR) as u8,
                c.lbu(PRESENCE_SEPARATOR + 1) as u8,
            ];
            let separator: Vec<u8> = separator.iter().copied().take_while(|&b| b != 0).collect();
            let room_units = net_fe_format_room_name_bytes(c, room.text())?;
            let mut out = guest_units(c, text);
            out.extend(separator.iter().map(|&b| b as i8 as i16 as u16));
            out.extend(room_units);
            set_unicode(c, status_widget, &out)
        }
        7..=9 => {
            let literal = match state {
                8 => 0x0046_1910,
                7 => 0x0046_1930,
                _ => 0x0046_1950,
            };
            let text = locale_text(c, literal)? as u32;
            let format = guest_units(c, text);
            let units = match ustr_sprintf_checked(&format, &[WArg::Ascii(Some(room.text()))]) {
                Ok(units) => units,
                Err(fault) => return text_fault(c, PC, fault),
            };
            set_unicode(c, status_widget, &units)
        }
        _ => Ok(()),
    }
}

/// The characters of the C string at `at` (without the terminator).
fn guest_c_string(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut text = Vec::new();
    while text.len() < 0x1_0000 {
        let byte = c.lbu(at.wrapping_add(text.len() as u32)) as u8;
        if byte == 0 {
            break;
        }
        text.push(byte);
    }
    text
}

/// `NetFE_FormatRoomName(src, out)` (0x1b25e0): a room file name `name.ext` becomes the display
/// text in the wide buffer `out`: the four built-in names (elite, advanced, intermediate,
/// beginner) their localised text, any other name itself, then the extension with a leading space.
/// Nothing for a null `src`. The old frame's `name`, `ext` and wide-extension buffers are Rust
/// values; `strcmp`, `UStr_Copy`, `UStr_FromAscii`, `UIAsciiToUnicode` and `UStr_Cat` are leaf
/// libraries over guest text and run natively (the name comparison reads the built-in names from
/// guest memory). The loops are the old ones, including their reads past a missing '.'.
pub fn net_fe_format_room_name(c: &mut Cpu, src: u64, out: u64) -> Flow {
    if src == 0 {
        return Ok(());
    }
    let units = net_fe_format_room_name_value(c, src)?;
    let mut dst = out as u32;
    for unit in units {
        c.sh(dst, u64::from(unit));
        dst = dst.wrapping_add(2);
    }
    c.sh(dst, 0);
    Ok(())
}

/// The owned result of [`net_fe_format_room_name`]: the display text's UTF-16 units without the
/// terminator (empty for a null `src`, where the old body wrote nothing: callers of the pointer
/// form skip the store then).
pub fn net_fe_format_room_name_value(c: &mut Cpu, src: u64) -> R<Vec<u16>> {
    if src == 0 {
        return Ok(Vec::new());
    }
    let src = src as u32;
    room_name_units(c, &|c, i| c.lbu(src.wrapping_add(i)) as u8)
}

/// [`net_fe_format_room_name_value`] for a name held as owned bytes (reads past its end give
/// zero bytes, where the old buffer held stale stack: an undefined read).
pub fn net_fe_format_room_name_bytes(c: &mut Cpu, text: &[u8]) -> R<Vec<u16>> {
    room_name_units(c, &|_, i| text.get(i as usize).copied().unwrap_or(0))
}

fn room_name_units(c: &mut Cpu, byte_at: &dyn Fn(&mut Cpu, u32) -> u8) -> R<Vec<u16>> {
    let mut name = Vec::new();
    let mut i = 0u32;
    while i < 127 && byte_at(c, i) != 0x2e {
        name.push(byte_at(c, i));
        i += 1;
    }
    // `ext` is a space and the rest of the file name after the dot (at most 127 characters).
    let mut ext = vec![b' '];
    let mut k = i + 1;
    while ext.len() < 128 && byte_at(c, k) != 0 {
        ext.push(byte_at(c, k));
        k += 1;
    }
    // `strcmp` stops at the first NUL (a file name can hold one before its dot).
    let key: Vec<u8> = name.iter().copied().take_while(|&byte| byte != 0).collect();
    let mut known = None;
    for (offset, literal) in ROOM_NAME_TEXTS {
        let pointer = c.lw(global(c, offset)) as u32;
        if guest_c_string(c, pointer) == key {
            known = Some(literal);
            break;
        }
    }
    let mut units: Vec<u16> = Vec::new();
    match known {
        Some(literal) => {
            let world = c.lw(global(c, WORLD_GP));
            let object = rd(c, world, WORLD_LOCALE);
            let table = rd(c, object, 4) as u32;
            let delta = c.lh(table.wrapping_add(LOCALE_LOOKUP)) as u32;
            let receiver = address(object, delta);
            let id = hash(c, literal)?;
            let method = c.lw(table.wrapping_add(LOCALE_LOOKUP + 4)) as u32;
            let text = bridge(c, method, &[receiver, id])? as u32;
            let mut at = text;
            loop {
                let unit = c.lhu(at) as u16;
                if unit == 0 {
                    break;
                }
                units.push(unit);
                at = at.wrapping_add(2);
            }
        }
        None => units.extend(key.iter().map(|&b| b as i8 as i16 as u16)),
    }
    units.extend(ext.iter().map(|&b| b as i8 as i16 as u16));
    Ok(units)
}

// ---------------------------------------------------------------------------------------------
// Register adapters (not installed: see `CANDIDATES`).

pub fn net_messenger_ctor_a(c: &mut Cpu) {
    adapt(c, net_messenger_ctor_a_entry)
}

fn net_messenger_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let owner = a.d(2);
    Ok(Out::raw(net_messenger_ctor(c, this, engine, owner)?))
}

pub fn net_messenger_v32_a(c: &mut Cpu) {
    adapt(c, net_messenger_v32_a_entry)
}

fn net_messenger_v32_a_entry(c: &mut Cpu, _: &Args) -> Done {
    net_messenger_v32(c)?;
    Ok(Out::VOID)
}

pub fn net_messenger_dtor_a(c: &mut Cpu) {
    adapt(c, net_messenger_dtor_a_entry)
}

fn net_messenger_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    net_messenger_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn net_messenger_init_a(c: &mut Cpu) {
    adapt(c, net_messenger_init_a_entry)
}

fn net_messenger_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_init(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_update_a(c: &mut Cpu) {
    adapt(c, net_messenger_update_a_entry)
}

fn net_messenger_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_update(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_v25_a(c: &mut Cpu) {
    adapt(c, net_messenger_v25_a_entry)
}

fn net_messenger_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    net_messenger_v25(c, menu)?;
    Ok(Out::VOID)
}

pub fn net_messenger_handle_input_a(c: &mut Cpu) {
    adapt(c, net_messenger_handle_input_a_entry)
}

fn net_messenger_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let input = a.d(1);
    Ok(Out::raw(net_messenger_handle_input(c, this, input)?))
}

pub fn net_messenger_on_widget_created_a(c: &mut Cpu) {
    adapt(c, net_messenger_on_widget_created_a_entry)
}

fn net_messenger_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    net_messenger_on_widget_created(c, text)?;
    Ok(Out::VOID)
}

pub fn net_messenger_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, net_messenger_on_widget_notify_a_entry)
}

fn net_messenger_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let kind = a.d(2);
    let value = a.d(3);
    Ok(Out::word(net_messenger_on_widget_notify(
        c, this, kind, value,
    )?))
}

pub fn net_messenger_on_widget_action_a(c: &mut Cpu) {
    adapt(c, net_messenger_on_widget_action_a_entry)
}

fn net_messenger_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let message = a.d(2);
    net_messenger_on_widget_action(c, this, widget, message)?;
    Ok(Out::VOID)
}

pub fn net_messenger_get_buddy_status_a(c: &mut Cpu) {
    adapt(c, net_messenger_get_buddy_status_a_entry)
}

fn net_messenger_get_buddy_status_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(1);
    Ok(Out::word(net_messenger_get_buddy_status(c, index)?))
}

pub fn net_messenger_get_list_index_a(c: &mut Cpu) {
    adapt(c, net_messenger_get_list_index_a_entry)
}

fn net_messenger_get_list_index_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    Ok(Out::word(net_messenger_get_list_index(c, this, row)))
}

pub fn net_messenger_submit_keyboard_input_a(c: &mut Cpu) {
    adapt(c, net_messenger_submit_keyboard_input_a_entry)
}

fn net_messenger_submit_keyboard_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_submit_keyboard_input(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_find_user_a(c: &mut Cpu) {
    adapt(c, net_messenger_find_user_a_entry)
}

fn net_messenger_find_user_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    net_messenger_find_user(c, this, name)?;
    Ok(Out::VOID)
}

pub fn net_messenger_v33_a(c: &mut Cpu) {
    adapt(c, net_messenger_v33_a_entry)
}

fn net_messenger_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let kind = a.d(2);
    net_messenger_v33(c, this, event, kind)?;
    Ok(Out::VOID)
}

pub fn net_messenger_on_child_event_a(c: &mut Cpu) {
    adapt(c, net_messenger_on_child_event_a_entry)
}

fn net_messenger_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let extra = a.d(2);
    net_messenger_on_child_event(c, this, event, extra)?;
    Ok(Out::VOID)
}

pub fn net_messenger_show_user_found_a(c: &mut Cpu) {
    adapt(c, net_messenger_show_user_found_a_entry)
}

fn net_messenger_show_user_found_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let found = a.d(1);
    net_messenger_show_user_found(c, this, found)?;
    Ok(Out::VOID)
}

pub fn net_messenger_show_looking_for_self_a(c: &mut Cpu) {
    adapt(c, net_messenger_show_looking_for_self_a_entry)
}

fn net_messenger_show_looking_for_self_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_show_looking_for_self(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_show_find_user_error_a(c: &mut Cpu) {
    adapt(c, net_messenger_show_find_user_error_a_entry)
}

fn net_messenger_show_find_user_error_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let message = a.d(1);
    net_messenger_show_find_user_error(c, this, message)?;
    Ok(Out::VOID)
}

pub fn net_messenger_on_find_user_result_a(c: &mut Cpu) {
    adapt(c, net_messenger_on_find_user_result_a_entry)
}

fn net_messenger_on_find_user_result_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let message = a.d(2);
    net_messenger_on_find_user_result(c, this, event, message)?;
    Ok(Out::VOID)
}

pub fn net_messenger_v31_a(c: &mut Cpu) {
    adapt(c, net_messenger_v31_a_entry)
}

fn net_messenger_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let message = a.d(2);
    Ok(Out::raw(net_messenger_v31(c, this, event, message)?))
}

pub fn net_messenger_clear_name_list_a(c: &mut Cpu) {
    adapt(c, net_messenger_clear_name_list_a_entry)
}

fn net_messenger_clear_name_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_clear_name_list(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_add_new_buddies_a(c: &mut Cpu) {
    adapt(c, net_messenger_add_new_buddies_a_entry)
}

fn net_messenger_add_new_buddies_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_add_new_buddies(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_has_name_a(c: &mut Cpu) {
    adapt(c, net_messenger_has_name_a_entry)
}

fn net_messenger_has_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    Ok(Out::raw(net_messenger_has_name(c, this, name)?))
}

pub fn net_messenger_find_name_a(c: &mut Cpu) {
    adapt(c, net_messenger_find_name_a_entry)
}

fn net_messenger_find_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    Ok(Out::raw(net_messenger_find_name(c, this, name)?))
}

pub fn net_messenger_find_name_str_a(c: &mut Cpu) {
    adapt(c, net_messenger_find_name_str_a_entry)
}

fn net_messenger_find_name_str_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    Ok(Out::raw(net_messenger_find_name_str(c, this, name)?))
}

pub fn net_messenger_build_buddy_list_a(c: &mut Cpu) {
    adapt(c, net_messenger_build_buddy_list_a_entry)
}

fn net_messenger_build_buddy_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_build_buddy_list(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_highlight_row_a(c: &mut Cpu) {
    adapt(c, net_messenger_highlight_row_a_entry)
}

fn net_messenger_highlight_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selected = a.d(1);
    net_messenger_highlight_row(c, this, selected)?;
    Ok(Out::VOID)
}

pub fn net_messenger_show_buddy_info_a(c: &mut Cpu) {
    adapt(c, net_messenger_show_buddy_info_a_entry)
}

fn net_messenger_show_buddy_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(net_messenger_show_buddy_info(c, this, index)?))
}

pub fn net_messenger_set_row_icon_a(c: &mut Cpu) {
    adapt(c, net_messenger_set_row_icon_a_entry)
}

fn net_messenger_set_row_icon_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    let state = a.d(2);
    net_messenger_set_row_icon(c, this, row, state)?;
    Ok(Out::VOID)
}

pub fn net_messenger_set_row_name_a(c: &mut Cpu) {
    adapt(c, net_messenger_set_row_name_a_entry)
}

fn net_messenger_set_row_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    let text = a.d(2);
    let extra = a.d(3);
    net_messenger_set_row_name(c, this, row, text, extra)?;
    Ok(Out::VOID)
}

pub fn net_messenger_set_row_colour_a(c: &mut Cpu) {
    adapt(c, net_messenger_set_row_colour_a_entry)
}

fn net_messenger_set_row_colour_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    let highlighted = a.d(2);
    net_messenger_set_row_colour(c, this, row, highlighted)?;
    Ok(Out::VOID)
}

pub fn net_messenger_refresh_player_list_a(c: &mut Cpu) {
    adapt(c, net_messenger_refresh_player_list_a_entry)
}

fn net_messenger_refresh_player_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_refresh_player_list(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_set_player_menu_selection_a(c: &mut Cpu) {
    adapt(c, net_messenger_set_player_menu_selection_a_entry)
}

fn net_messenger_set_player_menu_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    net_messenger_set_player_menu_selection(c, this, index)?;
    Ok(Out::VOID)
}

pub fn net_messenger_update_next_icons_a(c: &mut Cpu) {
    adapt(c, net_messenger_update_next_icons_a_entry)
}

fn net_messenger_update_next_icons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_update_next_icons(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_remove_stale_names_a(c: &mut Cpu) {
    adapt(c, net_messenger_remove_stale_names_a_entry)
}

fn net_messenger_remove_stale_names_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_remove_stale_names(c, this)?;
    Ok(Out::VOID)
}

pub fn net_messenger_update_scroll_bar_a(c: &mut Cpu) {
    adapt(c, net_messenger_update_scroll_bar_a_entry)
}

fn net_messenger_update_scroll_bar_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let position = a.d(1);
    let count = a.d(2);
    net_messenger_update_scroll_bar(c, this, position, count)?;
    Ok(Out::VOID)
}

pub fn net_messenger_set_row_a(c: &mut Cpu) {
    adapt(c, net_messenger_set_row_a_entry)
}

fn net_messenger_set_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let row = a.d(1);
    let name = a.d(2);
    let extra = a.d(3);
    net_messenger_set_row(c, this, row, name, extra)?;
    Ok(Out::VOID)
}

pub fn net_fe_set_quality_icons_a(c: &mut Cpu) {
    adapt(c, net_fe_set_quality_icons_a_entry)
}

fn net_fe_set_quality_icons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let screen = a.d(0);
    let slot = a.d(1);
    let ping = a.d(2);
    net_fe_set_quality_icons(c, screen, slot, ping)?;
    Ok(Out::VOID)
}

pub fn fe_screen_blank_ctor_a(c: &mut Cpu) {
    adapt(c, fe_screen_blank_ctor_a_entry)
}

fn fe_screen_blank_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(fe_screen_blank_ctor(c, this, a1, a2, a3)?))
}

pub fn fe_screen_blank_init_a(c: &mut Cpu) {
    adapt(c, fe_screen_blank_init_a_entry)
}

fn fe_screen_blank_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_screen_blank_init(c, this)?))
}

pub fn net_fe_clear_player_stats_a(c: &mut Cpu) {
    adapt(c, net_fe_clear_player_stats_a_entry)
}

fn net_fe_clear_player_stats_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let screen = a.d(0);
    net_fe_clear_player_stats(c, screen)?;
    Ok(Out::VOID)
}

pub fn net_fe_show_player_conn_quality_a(c: &mut Cpu) {
    adapt(c, net_fe_show_player_conn_quality_a_entry)
}

fn net_fe_show_player_conn_quality_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let screen = a.d(0);
    let message = a.d(1);
    net_fe_show_player_conn_quality(c, screen, message)?;
    Ok(Out::VOID)
}

pub fn popup_cfg_reset_a(c: &mut Cpu) {
    adapt(c, popup_cfg_reset_a_entry)
}

fn popup_cfg_reset_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    popup_cfg_reset(c, this)?;
    Ok(Out::VOID)
}

pub fn popup_cfg_ctor_a(c: &mut Cpu) {
    adapt(c, popup_cfg_ctor_a_entry)
}

fn popup_cfg_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(popup_cfg_ctor(c, this)?))
}

pub fn popup_cfg_dtor_a(c: &mut Cpu) {
    adapt(c, popup_cfg_dtor_a_entry)
}

fn popup_cfg_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    popup_cfg_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn popup_cfg_set_option_string_a(c: &mut Cpu) {
    adapt(c, popup_cfg_set_option_string_a_entry)
}

fn popup_cfg_set_option_string_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let value = a.d(2);
    popup_cfg_set_option_string(c, this, index, value);
    Ok(Out::VOID)
}

pub fn popup_cfg_set_option_wide_string_a(c: &mut Cpu) {
    adapt(c, popup_cfg_set_option_wide_string_a_entry)
}

fn popup_cfg_set_option_wide_string_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let value = a.d(2);
    popup_cfg_set_option_wide_string(c, this, index, value);
    Ok(Out::VOID)
}

pub fn popup_cfg_set_option_text_id_a(c: &mut Cpu) {
    adapt(c, popup_cfg_set_option_text_id_a_entry)
}

fn popup_cfg_set_option_text_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let value = a.d(2);
    popup_cfg_set_option_text_id(c, this, index, value);
    Ok(Out::VOID)
}

pub fn popup_cfg_set_option_confirm_wide_a(c: &mut Cpu) {
    adapt(c, popup_cfg_set_option_confirm_wide_a_entry)
}

fn popup_cfg_set_option_confirm_wide_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let value = a.d(2);
    let extra = a.d(3);
    popup_cfg_set_option_confirm_wide(c, this, index, value, extra);
    Ok(Out::VOID)
}

pub fn popup_cfg_clear_option_confirm_a(c: &mut Cpu) {
    adapt(c, popup_cfg_clear_option_confirm_a_entry)
}

fn popup_cfg_clear_option_confirm_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    popup_cfg_clear_option_confirm(c, this, index);
    Ok(Out::VOID)
}

pub fn popup_cfg_set_option_confirm_text_id_a(c: &mut Cpu) {
    adapt(c, popup_cfg_set_option_confirm_text_id_a_entry)
}

fn popup_cfg_set_option_confirm_text_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let value = a.d(2);
    let extra = a.d(3);
    popup_cfg_set_option_confirm_text_id(c, this, index, value, extra);
    Ok(Out::VOID)
}

pub fn fe_screen_blank_ctor_2_a(c: &mut Cpu) {
    adapt(c, fe_screen_blank_ctor_2_a_entry)
}

fn fe_screen_blank_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a3 = a.d(3);
    Ok(Out::raw(fe_screen_blank_ctor_2(c, this, a3)?))
}

pub fn fe_screen_blank_dtor_a(c: &mut Cpu) {
    adapt(c, fe_screen_blank_dtor_a_entry)
}

fn fe_screen_blank_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(fe_screen_blank_dtor(c, this, flags, a2, a3)?))
}

pub fn popup_cfg_get_option_a(c: &mut Cpu) {
    adapt(c, popup_cfg_get_option_a_entry)
}

fn popup_cfg_get_option_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let value = popup_cfg_get_option(a.d(0), a.d(1));
    abi::set_ret(c, value);
    Ok(Out::VOID)
}

pub fn popup_cfg_get_option_confirm_a(c: &mut Cpu) {
    adapt(c, popup_cfg_get_option_confirm_a_entry)
}

fn popup_cfg_get_option_confirm_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let value = popup_cfg_get_option_confirm(a.d(0), a.d(1));
    abi::set_ret(c, value);
    Ok(Out::VOID)
}

pub fn net_messenger_find_next_pending_a(c: &mut Cpu) {
    adapt(c, net_messenger_find_next_pending_a_entry)
}

fn net_messenger_find_next_pending_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    net_messenger_find_next_pending(c, this)?;
    Ok(Out::VOID)
}

pub fn net_fe_format_room_name_a(c: &mut Cpu) {
    adapt(c, net_fe_format_room_name_a_entry)
}

fn net_fe_format_room_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let src = a.d(0);
    let out = a.d(1);
    net_fe_format_room_name(c, src, out)?;
    Ok(Out::VOID)
}

pub fn net_messenger_v34_a(c: &mut Cpu) {
    adapt(c, net_messenger_v34_a_entry)
}

fn net_messenger_v34_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let kind = a.d(2);
    net_messenger_v34(c, this, event, kind)?;
    Ok(Out::VOID)
}

pub fn net_messenger_v35_a(c: &mut Cpu) {
    adapt(c, net_messenger_v35_a_entry)
}

fn net_messenger_v35_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let kind = a.d(2);
    net_messenger_v35(c, this, event, kind)?;
    Ok(Out::VOID)
}

pub fn net_messenger_refresh_roster_entries_a(c: &mut Cpu) {
    adapt(c, net_messenger_refresh_roster_entries_a_entry)
}

fn net_messenger_refresh_roster_entries_a_entry(c: &mut Cpu, _: &Args) -> Done {
    net_messenger_refresh_roster_entries(c)?;
    Ok(Out::VOID)
}

pub fn net_messenger_show_buddy_presence_a(c: &mut Cpu) {
    adapt(c, net_messenger_show_buddy_presence_a_entry)
}

fn net_messenger_show_buddy_presence_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    let mode = a.d(2);
    net_messenger_show_buddy_presence(c, this, name, mode)?;
    Ok(Out::VOID)
}

pub fn net_fe_show_player_stats_a(c: &mut Cpu) {
    adapt(c, net_fe_show_player_stats_a_entry)
}

fn net_fe_show_player_stats_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let screen = a.d(0);
    let msg = a.d(1);
    net_fe_show_player_stats(c, screen, msg)?;
    Ok(Out::VOID)
}

/// The installed replacements (each has a passing boundary test).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_7390,
        net_messenger_show_buddy_presence_a,
        "cFEStateNetMessenger_ShowBuddyPresence",
    ),
    (
        0x001a_fa60,
        net_fe_show_player_stats_a,
        "NetFE_ShowPlayerStats",
    ),
    (
        0x001a_52b0,
        net_messenger_find_next_pending_a,
        "cFEStateNetMessenger_FindNextPending",
    ),
    (
        0x001b_25e0,
        net_fe_format_room_name_a,
        "NetFE_FormatRoomName",
    ),
    (0x001a_49a0, net_messenger_v34_a, "cFEStateNetMessenger_v34"),
    (0x001a_4b20, net_messenger_v35_a, "cFEStateNetMessenger_v35"),
    (
        0x001a_6f70,
        net_messenger_refresh_roster_entries_a,
        "cFEStateNetMessenger_RefreshRosterEntries",
    ),
    (
        0x001a_3dc8,
        net_messenger_ctor_a,
        "cFEStateNetMessenger_ctor",
    ),
    (0x001a_3e30, net_messenger_v32_a, "cFEStateNetMessenger_v32"),
    (
        0x001a_3ea0,
        net_messenger_dtor_a,
        "cFEStateNetMessenger_dtor",
    ),
    (
        0x001a_3f68,
        net_messenger_init_a,
        "cFEStateNetMessenger_Init",
    ),
    (
        0x001a_3fe0,
        net_messenger_update_a,
        "cFEStateNetMessenger_Update",
    ),
    (0x001a_4040, net_messenger_v25_a, "cFEStateNetMessenger_v25"),
    (
        0x001a_4170,
        net_messenger_handle_input_a,
        "cFEStateNetMessenger_HandleInput",
    ),
    (
        0x001a_41c0,
        net_messenger_on_widget_created_a,
        "cFEStateNetMessenger_OnWidgetCreated",
    ),
    (
        0x001a_4300,
        net_messenger_on_widget_notify_a,
        "cFEStateNetMessenger_OnWidgetNotify",
    ),
    (
        0x001a_4330,
        net_messenger_on_widget_action_a,
        "cFEStateNetMessenger_OnWidgetAction",
    ),
    (
        0x001a_4670,
        net_messenger_get_buddy_status_a,
        "cFEStateNetMessenger_GetBuddyStatus",
    ),
    (
        0x001a_4740,
        net_messenger_get_list_index_a,
        "cFEStateNetMessenger_GetListIndex",
    ),
    (
        0x001a_4750,
        net_messenger_submit_keyboard_input_a,
        "cFEStateNetMessenger_SubmitKeyboardInput",
    ),
    (
        0x001a_4810,
        net_messenger_find_user_a,
        "cFEStateNetMessenger_FindUser",
    ),
    (0x001a_4928, net_messenger_v33_a, "cFEStateNetMessenger_v33"),
    (
        0x001a_4c58,
        net_messenger_on_child_event_a,
        "cFEStateNetMessenger_OnChildEvent",
    ),
    (
        0x001a_4ce8,
        net_messenger_show_user_found_a,
        "cFEStateNetMessenger_ShowUserFound",
    ),
    (
        0x001a_4d90,
        net_messenger_show_looking_for_self_a,
        "cFEStateNetMessenger_ShowLookingForSelf",
    ),
    (
        0x001a_4e28,
        net_messenger_show_find_user_error_a,
        "cFEStateNetMessenger_ShowFindUserError",
    ),
    (
        0x001a_4fb0,
        net_messenger_on_find_user_result_a,
        "cFEStateNetMessenger_OnFindUserResult",
    ),
    (0x001a_5010, net_messenger_v31_a, "cFEStateNetMessenger_v31"),
    (
        0x001a_5128,
        net_messenger_update_scroll_bar_a,
        "cFEStateNetMessenger_UpdateScrollBar",
    ),
    (
        0x001a_5450,
        net_messenger_clear_name_list_a,
        "cFEStateNetMessenger_ClearNameList",
    ),
    (
        0x001a_54d8,
        net_messenger_add_new_buddies_a,
        "cFEStateNetMessenger_AddNewBuddies",
    ),
    (
        0x001a_56d0,
        net_messenger_has_name_a,
        "cFEStateNetMessenger_HasName",
    ),
    (
        0x001a_5768,
        net_messenger_find_name_a,
        "cFEStateNetMessenger_FindName",
    ),
    (
        0x001a_5800,
        net_messenger_find_name_str_a,
        "cFEStateNetMessenger_FindNameStr",
    ),
    (
        0x001a_5898,
        net_messenger_build_buddy_list_a,
        "cFEStateNetMessenger_BuildBuddyList",
    ),
    (
        0x001a_5fb8,
        net_messenger_highlight_row_a,
        "cFEStateNetMessenger_HighlightRow",
    ),
    (
        0x001a_6070,
        net_messenger_show_buddy_info_a,
        "cFEStateNetMessenger_ShowBuddyInfo",
    ),
    (
        0x001a_63c8,
        net_messenger_set_row_icon_a,
        "cFEStateNetMessenger_SetRowIcon",
    ),
    (
        0x001a_6618,
        net_messenger_set_row_name_a,
        "cFEStateNetMessenger_SetRowName",
    ),
    (
        0x001a_66a8,
        net_messenger_set_row_colour_a,
        "cFEStateNetMessenger_SetRowColour",
    ),
    (
        0x001a_6978,
        net_messenger_refresh_player_list_a,
        "cFEStateNetMessenger_RefreshPlayerList",
    ),
    (
        0x001a_6c40,
        net_messenger_set_player_menu_selection_a,
        "cFEStateNetMessenger_SetPlayerMenuSelection",
    ),
    (
        0x001a_6ca0,
        net_messenger_update_next_icons_a,
        "cFEStateNetMessenger_UpdateNextIcons",
    ),
    (
        0x001a_6e70,
        net_messenger_remove_stale_names_a,
        "cFEStateNetMessenger_RemoveStaleNames",
    ),
    (
        0x001a_71b0,
        net_messenger_set_row_a,
        "cFEStateNetMessenger_SetRow",
    ),
    (
        0x001a_ad50,
        net_fe_set_quality_icons_a,
        "NetFE_SetQualityIcons",
    ),
    (0x001a_bf70, fe_screen_blank_ctor_a, "FEScreenBlank_ctor"),
    (0x001a_bfa8, fe_screen_blank_init_a, "FEScreenBlank_Init"),
    (
        0x001a_f930,
        net_fe_clear_player_stats_a,
        "NetFE_ClearPlayerStats",
    ),
    (
        0x001a_fd88,
        net_fe_show_player_conn_quality_a,
        "NetFE_ShowPlayerConnQuality",
    ),
    (0x001c_55f8, popup_cfg_ctor_a, "cFEPopupConfirm_CfgCtor"),
    (0x001c_5630, popup_cfg_reset_a, "cFEPopupConfirm_CfgReset"),
    (0x001c_5750, popup_cfg_dtor_a, "cFEPopupConfirm_CfgDtor"),
    (
        0x001c_5780,
        popup_cfg_set_option_string_a,
        "cFEPopupConfirm_CfgSetOptionString",
    ),
    (
        0x001c_57a0,
        popup_cfg_set_option_wide_string_a,
        "cFEPopupConfirm_CfgSetOptionWideString",
    ),
    (
        0x001c_57c0,
        popup_cfg_set_option_text_id_a,
        "cFEPopupConfirm_CfgSetOptionTextId",
    ),
    (
        0x001c_5800,
        popup_cfg_get_option_a,
        "cFEPopupConfirm_CfgGetOption",
    ),
    (
        0x001c_5838,
        popup_cfg_set_option_confirm_wide_a,
        "cFEPopupConfirm_CfgSetOptionConfirmWide",
    ),
    (
        0x001c_5860,
        popup_cfg_clear_option_confirm_a,
        "cFEPopupConfirm_CfgClearOptionConfirm",
    ),
    (
        0x001c_5878,
        popup_cfg_set_option_confirm_text_id_a,
        "cFEPopupConfirm_CfgSetOptionConfirmTextId",
    ),
    (
        0x001c_58d0,
        popup_cfg_get_option_confirm_a,
        "cFEPopupConfirm_CfgGetOptionConfirm",
    ),
    (
        0x001d_e8c8,
        fe_screen_blank_ctor_2_a,
        "FEScreenBlank_ctor_2",
    ),
    (0x001d_e918, fe_screen_blank_dtor_a, "FEScreenBlank_dtor"),
];

/// The authored replacements the boundary tests cover. Entries not listed here are left on the
/// legacy bodies (see the n15 report for their frontiers).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (
        0x001a_52b0,
        net_messenger_find_next_pending_a,
        "cFEStateNetMessenger_FindNextPending",
    ),
    (
        0x001b_25e0,
        net_fe_format_room_name_a,
        "NetFE_FormatRoomName",
    ),
    (0x001a_49a0, net_messenger_v34_a, "cFEStateNetMessenger_v34"),
    (0x001a_4b20, net_messenger_v35_a, "cFEStateNetMessenger_v35"),
    (
        0x001a_6f70,
        net_messenger_refresh_roster_entries_a,
        "cFEStateNetMessenger_RefreshRosterEntries",
    ),
    (
        0x001a_3dc8,
        net_messenger_ctor_a,
        "cFEStateNetMessenger_ctor",
    ),
    (0x001a_3e30, net_messenger_v32_a, "cFEStateNetMessenger_v32"),
    (
        0x001a_3ea0,
        net_messenger_dtor_a,
        "cFEStateNetMessenger_dtor",
    ),
    (
        0x001a_3f68,
        net_messenger_init_a,
        "cFEStateNetMessenger_Init",
    ),
    (
        0x001a_3fe0,
        net_messenger_update_a,
        "cFEStateNetMessenger_Update",
    ),
    (0x001a_4040, net_messenger_v25_a, "cFEStateNetMessenger_v25"),
    (
        0x001a_4170,
        net_messenger_handle_input_a,
        "cFEStateNetMessenger_HandleInput",
    ),
    (
        0x001a_41c0,
        net_messenger_on_widget_created_a,
        "cFEStateNetMessenger_OnWidgetCreated",
    ),
    (
        0x001a_4300,
        net_messenger_on_widget_notify_a,
        "cFEStateNetMessenger_OnWidgetNotify",
    ),
    (
        0x001a_4330,
        net_messenger_on_widget_action_a,
        "cFEStateNetMessenger_OnWidgetAction",
    ),
    (
        0x001a_4670,
        net_messenger_get_buddy_status_a,
        "cFEStateNetMessenger_GetBuddyStatus",
    ),
    (
        0x001a_4740,
        net_messenger_get_list_index_a,
        "cFEStateNetMessenger_GetListIndex",
    ),
    (
        0x001a_4750,
        net_messenger_submit_keyboard_input_a,
        "cFEStateNetMessenger_SubmitKeyboardInput",
    ),
    (
        0x001a_4810,
        net_messenger_find_user_a,
        "cFEStateNetMessenger_FindUser",
    ),
    (0x001a_4928, net_messenger_v33_a, "cFEStateNetMessenger_v33"),
    (
        0x001a_4c58,
        net_messenger_on_child_event_a,
        "cFEStateNetMessenger_OnChildEvent",
    ),
    (
        0x001a_4ce8,
        net_messenger_show_user_found_a,
        "cFEStateNetMessenger_ShowUserFound",
    ),
    (
        0x001a_4d90,
        net_messenger_show_looking_for_self_a,
        "cFEStateNetMessenger_ShowLookingForSelf",
    ),
    (
        0x001a_4e28,
        net_messenger_show_find_user_error_a,
        "cFEStateNetMessenger_ShowFindUserError",
    ),
    (
        0x001a_4fb0,
        net_messenger_on_find_user_result_a,
        "cFEStateNetMessenger_OnFindUserResult",
    ),
    (0x001a_5010, net_messenger_v31_a, "cFEStateNetMessenger_v31"),
    (
        0x001a_5128,
        net_messenger_update_scroll_bar_a,
        "cFEStateNetMessenger_UpdateScrollBar",
    ),
    (
        0x001a_5450,
        net_messenger_clear_name_list_a,
        "cFEStateNetMessenger_ClearNameList",
    ),
    (
        0x001a_54d8,
        net_messenger_add_new_buddies_a,
        "cFEStateNetMessenger_AddNewBuddies",
    ),
    (
        0x001a_56d0,
        net_messenger_has_name_a,
        "cFEStateNetMessenger_HasName",
    ),
    (
        0x001a_5768,
        net_messenger_find_name_a,
        "cFEStateNetMessenger_FindName",
    ),
    (
        0x001a_5800,
        net_messenger_find_name_str_a,
        "cFEStateNetMessenger_FindNameStr",
    ),
    (
        0x001a_5898,
        net_messenger_build_buddy_list_a,
        "cFEStateNetMessenger_BuildBuddyList",
    ),
    (
        0x001a_5fb8,
        net_messenger_highlight_row_a,
        "cFEStateNetMessenger_HighlightRow",
    ),
    (
        0x001a_6070,
        net_messenger_show_buddy_info_a,
        "cFEStateNetMessenger_ShowBuddyInfo",
    ),
    (
        0x001a_63c8,
        net_messenger_set_row_icon_a,
        "cFEStateNetMessenger_SetRowIcon",
    ),
    (
        0x001a_6618,
        net_messenger_set_row_name_a,
        "cFEStateNetMessenger_SetRowName",
    ),
    (
        0x001a_66a8,
        net_messenger_set_row_colour_a,
        "cFEStateNetMessenger_SetRowColour",
    ),
    (
        0x001a_6978,
        net_messenger_refresh_player_list_a,
        "cFEStateNetMessenger_RefreshPlayerList",
    ),
    (
        0x001a_6c40,
        net_messenger_set_player_menu_selection_a,
        "cFEStateNetMessenger_SetPlayerMenuSelection",
    ),
    (
        0x001a_6ca0,
        net_messenger_update_next_icons_a,
        "cFEStateNetMessenger_UpdateNextIcons",
    ),
    (
        0x001a_6e70,
        net_messenger_remove_stale_names_a,
        "cFEStateNetMessenger_RemoveStaleNames",
    ),
    (
        0x001a_71b0,
        net_messenger_set_row_a,
        "cFEStateNetMessenger_SetRow",
    ),
    (
        0x001a_ad50,
        net_fe_set_quality_icons_a,
        "NetFE_SetQualityIcons",
    ),
    (0x001a_bf70, fe_screen_blank_ctor_a, "FEScreenBlank_ctor"),
    (0x001a_bfa8, fe_screen_blank_init_a, "FEScreenBlank_Init"),
    (
        0x001a_f930,
        net_fe_clear_player_stats_a,
        "NetFE_ClearPlayerStats",
    ),
    (
        0x001a_fd88,
        net_fe_show_player_conn_quality_a,
        "NetFE_ShowPlayerConnQuality",
    ),
    (0x001c_55f8, popup_cfg_ctor_a, "cFEPopupConfirm_CfgCtor"),
    (0x001c_5630, popup_cfg_reset_a, "cFEPopupConfirm_CfgReset"),
    (0x001c_5750, popup_cfg_dtor_a, "cFEPopupConfirm_CfgDtor"),
    (
        0x001c_5780,
        popup_cfg_set_option_string_a,
        "cFEPopupConfirm_CfgSetOptionString",
    ),
    (
        0x001c_57a0,
        popup_cfg_set_option_wide_string_a,
        "cFEPopupConfirm_CfgSetOptionWideString",
    ),
    (
        0x001c_57c0,
        popup_cfg_set_option_text_id_a,
        "cFEPopupConfirm_CfgSetOptionTextId",
    ),
    (
        0x001c_5800,
        popup_cfg_get_option_a,
        "cFEPopupConfirm_CfgGetOption",
    ),
    (
        0x001c_5838,
        popup_cfg_set_option_confirm_wide_a,
        "cFEPopupConfirm_CfgSetOptionConfirmWide",
    ),
    (
        0x001c_5860,
        popup_cfg_clear_option_confirm_a,
        "cFEPopupConfirm_CfgClearOptionConfirm",
    ),
    (
        0x001c_5878,
        popup_cfg_set_option_confirm_text_id_a,
        "cFEPopupConfirm_CfgSetOptionConfirmTextId",
    ),
    (
        0x001c_58d0,
        popup_cfg_get_option_confirm_a,
        "cFEPopupConfirm_CfgGetOptionConfirm",
    ),
    (
        0x001d_e8c8,
        fe_screen_blank_ctor_2_a,
        "FEScreenBlank_ctor_2",
    ),
    (0x001d_e918, fe_screen_blank_dtor_a, "FEScreenBlank_dtor"),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests against the generated bodies. Every callee at a real address is a gated fake
// (see `gated!`); virtual targets land on `miss`. `sprintf` is a gated fake that formats the
// three templates the old bodies use; the old body's private `sprintf`/hash chain is dropped
// from its call log (`map`) because the typed side hashes the owned text.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    const DATA: u32 = 0x0100_0000;
    const GATE: u32 = DATA + 0xf000;
    const MAGIC: u32 = 0x4e31_3501;
    const CALLS: u32 = GATE + 4;
    const UNWIND_AT: u32 = GATE + 8;
    const ANSWER_COUNT: u32 = GATE + 12;
    const RESULT: u32 = GATE + 0x10;
    const CONFIG: u32 = GATE + 0x20;
    const ANSWERS: u32 = GATE + 0x100;
    const MUTATIONS: u32 = GATE + 0x300;
    const JOURNAL: u32 = GATE + 0x400;

    const THIS: u32 = DATA + 0x14000;
    const VT_THIS: u32 = DATA + 0x14800;
    const ENGINE: u32 = DATA + 0x14a00;
    const CHILD: u32 = DATA + 0x14c00;
    const VT_CHILD: u32 = DATA + 0x14e00;
    const SCREEN: u32 = DATA + 0x15000;
    const OBJ_A: u32 = DATA + 0x15400;
    const OBJ_B: u32 = DATA + 0x15800;
    const SESSION: u32 = DATA + 0x15c00;
    const POPUP: u32 = DATA + 0x16000;
    const WIDGETS: u32 = DATA + 0x16400;
    const VT_WIDGET: u32 = DATA + 0x17400;
    const NAMES: u32 = DATA + 0x17800;
    const LIST: u32 = DATA + 0x18000;
    const LIST_ENTRIES: u32 = DATA + 0x18100;
    const STRINGS: u32 = DATA + 0x18600;
    const HEAP: u32 = DATA + 0x19000;
    const MESSAGE: u32 = DATA + 0x1a000;
    const TIMER: u32 = DATA + 0x1a400;
    const NAME_HOLDER: u32 = DATA + 0x1a800;
    const LOCALE_HOLDER: u32 = DATA + 0x1ac00;
    const LOCALE: u32 = DATA + 0x1b000;
    const VT_LOCALE: u32 = DATA + 0x1b400;
    const FOUND: u32 = DATA + 0x1b800;

    fn gp(offset: i32) -> u32 {
        difftest::GAME_GP.wrapping_add(offset as u32)
    }

    /// newlib's state as it starts, for an old body whose real code reaches `fcvt`: the C
    /// library (`difftest::c_library`), the reent's `dtoa` and `fcvt` words empty (`_result`,
    /// `_result_k`, `_p5s`, `_freelist`, `_cvtlen`, `_cvtbuf`), and `malloc`'s empty bins
    /// (`av_`: every bin linked to itself, `top` the initial `bin_at(0)`) with its default
    /// statistics (`trim_threshold` 128 KiB, `top_pad` 0, `sbrk_base` -1, the footprints 0).
    fn newlib_state(c: &mut Cpu) {
        const REENT: u32 = 0x0045_4658;
        const AV: u32 = 0x0045_4ce8;
        difftest::c_library(c);
        for offset in (0x40..0x58).step_by(4) {
            c.bus.write32(REENT + offset, 0);
        }
        c.bus.write32(AV, 0);
        c.bus.write32(AV + 4, 0);
        for bin in (0..128).map(|i| AV + 8 * i) {
            c.bus.write32(bin + 8, bin);
            c.bus.write32(bin + 0xc, bin);
        }
        c.bus.write64(0x0045_50f0, 0x2_0000);
        c.bus.write64(0x0045_50f8, 0);
        c.bus.write32(0x0045_5100, u32::MAX);
        c.bus.write32(0x0045_5104, 0);
        c.bus.write64(0x0045_5108, 0);
        c.bus.write64(0x0045_5110, 0);
        c.bus.write32(0x0045_5118, 0);
    }

    fn stacky(value: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(value as u32))
    }

    /// The virtual target the fake vtables use for `slot`.
    fn virtual_target(slot: u32) -> u32 {
        fakes::FAKE + 0x10 * (slot / 8)
    }

    macro_rules! gated {
        ($(($fake:ident, $slot:path, $old:path, $target:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake_body(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
                fakes::hook(
                    0x0031_7670,
                    fake_hash);
                fakes::hook(
                    0x0041_7828,
                    fake_sprintf);
            }
        };
    }

    gated!(
        (
            fake_001a4670,
            ee::s03::OVERRIDE_001A4670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4670
        ),
        (
            fake_001a4740,
            ee::s03::OVERRIDE_001A4740,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4740
        ),
        (
            fake_001a4750,
            ee::s03::OVERRIDE_001A4750,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4750
        ),
        (
            fake_001a4810,
            ee::s03::OVERRIDE_001A4810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4810
        ),
        (
            fake_001a4ce8,
            ee::s03::OVERRIDE_001A4CE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4ce8
        ),
        (
            fake_001a4d90,
            ee::s03::OVERRIDE_001A4D90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4d90
        ),
        (
            fake_001a4e28,
            ee::s03::OVERRIDE_001A4E28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4e28
        ),
        (
            fake_001a4fb0,
            ee::s03::OVERRIDE_001A4FB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_4fb0
        ),
        (
            fake_001a5128,
            ee::s03::OVERRIDE_001A5128,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_5128
        ),
        (
            fake_001a52b0,
            ee::s03::OVERRIDE_001A52B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_52b0
        ),
        (
            fake_001a5450,
            ee::s03::OVERRIDE_001A5450,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_5450
        ),
        (
            fake_001a54d8,
            ee::s03::OVERRIDE_001A54D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_54d8
        ),
        (
            fake_001a56d0,
            ee::s03::OVERRIDE_001A56D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_56d0
        ),
        (
            fake_001a5898,
            ee::s03::OVERRIDE_001A5898,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_5898
        ),
        (
            fake_001a5fb8,
            ee::s03::OVERRIDE_001A5FB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_5fb8
        ),
        (
            fake_001a6070,
            ee::s03::OVERRIDE_001A6070,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_6070
        ),
        (
            fake_001a63c8,
            ee::s03::OVERRIDE_001A63C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_63c8
        ),
        (
            fake_001a6618,
            ee::s03::OVERRIDE_001A6618,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_6618
        ),
        (
            fake_001a66a8,
            ee::s03::OVERRIDE_001A66A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_66a8
        ),
        (
            fake_001a6978,
            ee::s03::OVERRIDE_001A6978,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_6978
        ),
        (
            fake_001a6c40,
            ee::s03::OVERRIDE_001A6C40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_6c40
        ),
        (
            fake_001a6ca0,
            ee::s03::OVERRIDE_001A6CA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_6ca0
        ),
        (
            fake_001a6e70,
            ee::s03::OVERRIDE_001A6E70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_6e70
        ),
        (
            fake_001a71b0,
            ee::s03::OVERRIDE_001A71B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_71b0
        ),
        (
            fake_001a7390,
            ee::s03::OVERRIDE_001A7390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_7390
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
            fake_001a8770,
            ee::s03::OVERRIDE_001A8770,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8770
        ),
        (
            fake_001a8918,
            ee::s03::OVERRIDE_001A8918,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8918
        ),
        (
            fake_001a8e40,
            ee::s03::OVERRIDE_001A8E40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8e40
        ),
        (
            fake_001a9150,
            ee::s03::OVERRIDE_001A9150,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9150
        ),
        (
            fake_001a97b8,
            ee::s03::OVERRIDE_001A97B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_97b8
        ),
        (
            fake_001a9890,
            ee::s03::OVERRIDE_001A9890,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9890
        ),
        (
            fake_001a98b0,
            ee::s03::OVERRIDE_001A98B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_98b0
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
            fake_001aad50,
            ee::s03::OVERRIDE_001AAD50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_ad50
        ),
        (
            fake_001abb30,
            ee::s03::OVERRIDE_001ABB30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_bb30
        ),
        (
            fake_001abcd0,
            ee::s03::OVERRIDE_001ABCD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_bcd0
        ),
        (
            fake_001abed8,
            ee::s03::OVERRIDE_001ABED8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_bed8
        ),
        (
            fake_002620d8,
            ee::s07::OVERRIDE_002620D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_20d8
        ),
        (
            fake_003f14d8,
            ee::s14::OVERRIDE_003F14D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003f_14d8
        ),
        (
            fake_001ab370,
            ee::s03::OVERRIDE_001AB370,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_b370
        ),
        (
            fake_001ab3d0,
            ee::s03::OVERRIDE_001AB3D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_b3d0
        ),
        (
            fake_001c5630,
            ee::s03::OVERRIDE_001C5630,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5630
        ),
        (
            fake_001c5780,
            ee::s03::OVERRIDE_001C5780,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5780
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
            fake_001db778,
            ee::s04::OVERRIDE_001DB778,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_b778
        ),
        (
            fake_0025b800,
            ee::s06::OVERRIDE_0025B800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b800
        ),
        (
            fake_0025e6d0,
            ee::s06::OVERRIDE_0025E6D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_e6d0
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
            fake_00261460,
            ee::s06::OVERRIDE_00261460,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_1460
        ),
        (
            fake_002623b0,
            ee::s07::OVERRIDE_002623B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_23b0
        ),
        (
            fake_00262400,
            ee::s07::OVERRIDE_00262400,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2400
        ),
        (
            fake_00262438,
            ee::s07::OVERRIDE_00262438,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2438
        ),
        (
            fake_00262468,
            ee::s07::OVERRIDE_00262468,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2468
        ),
        (
            fake_002624f8,
            ee::s07::OVERRIDE_002624F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_24f8
        ),
        (
            fake_00262598,
            ee::s07::OVERRIDE_00262598,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2598
        ),
        (
            fake_002625c8,
            ee::s07::OVERRIDE_002625C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_25c8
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
            fake_00262a38,
            ee::s07::OVERRIDE_00262A38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2a38
        ),
        (
            fake_00263128,
            ee::s07::OVERRIDE_00263128,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_3128
        ),
        (
            fake_00263308,
            ee::s07::OVERRIDE_00263308,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_3308
        ),
        (
            fake_00263338,
            ee::s07::OVERRIDE_00263338,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_3338
        ),
        (
            fake_002633f8,
            ee::s07::OVERRIDE_002633F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_33f8
        ),
        (
            fake_002c26d0,
            ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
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
            fake_00318448,
            ee::s10::OVERRIDE_00318448,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8448
        ),
        (
            fake_003184e8,
            ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ),
        (
            fake_00397cc0,
            ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039b760,
            ee::s13::OVERRIDE_0039B760,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b760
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
            fake_003a0c50,
            ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a1000,
            ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_0041610c,
            ee::s15::OVERRIDE_0041610C,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_610c
        ),
        (
            fake_00416210,
            ee::s15::OVERRIDE_00416210,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6210
        ),
        (
            fake_00416810,
            ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6810
        ),
        (
            fake_0041aa88,
            ee::s15::OVERRIDE_0041AA88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_aa88
        ),
        (
            fake_003a0e90,
            ee::s13::OVERRIDE_003A0E90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0e90
        ),
        (
            fake_003a04f0,
            ee::s13::OVERRIDE_003A04F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_04f0
        ),
        (
            fake_0025dd08,
            ee::s06::OVERRIDE_0025DD08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_dd08
        ),
    );

    /// Set by the n47 text tests: the old bodies' private text producers (tag lookups, the UTF-8
    /// decode, the wide formatters, `fptodp`) run real code, folded (the typed side does their
    /// work in Rust).
    const FOLD_FLAG: u32 = GATE + 0x1c;

    /// Runs `body` for real and unrecorded: the gate steps every fake aside while it runs, so
    /// every callee inside is real code.
    fn fold_real(c: &mut Cpu, body: fn(&mut Cpu)) {
        c.bus.write32(GATE, 0);
        fakes::fold(c, body);
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! folded {
        ($(($fake:ident, $slot:path, $old:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC || c.bus.read32(FOLD_FLAG) == 0 {
                        return fakes::fall_back(c);
                    }
                    fold_real(c, $old);
                }
            )*

            fn install_folds() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
            }
        };
    }

    folded!(
        (
            fold_003eb6d8,
            ee::s14::OVERRIDE_003EB6D8,
            ssx3_game_base::difftest::fakes::deleted_body
        ),
        (
            fold_003ecf30,
            ee::s14::OVERRIDE_003ECF30,
            ssx3_game_base::difftest::fakes::deleted_body
        ),
        (
            fold_003ed378,
            ee::s14::OVERRIDE_003ED378,
            ssx3_game_base::difftest::fakes::deleted_body
        ),
        (
            fold_003efa48,
            ee::s14::OVERRIDE_003EFA48,
            ssx3_game_base::difftest::fakes::deleted_body
        ),
        (
            fold_00413af8,
            ee::s15::OVERRIDE_00413AF8,
            ssx3_game_base::difftest::fakes::deleted_body
        ),
        (
            fold_002c2718,
            ee::s08::OVERRIDE_002C2718,
            ssx3_game_base::difftest::fakes::deleted_body
        ),
        (
            fold_002c26d0,
            ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body
        ),
    );

    fn fake_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        if stacky(c.g[A0][0]) {
            // The hash of the old body's private `sprintf` text: the real leaf runs; the typed
            // side hashes its owned text instead.
            return ssx3_game_base::difftest::fakes::deleted_body(c);
        }
        fake_body(c, HASH);
    }

    fn read_text(c: &mut Cpu, mut address: u32) -> Vec<u8> {
        let mut text = Vec::new();
        loop {
            let byte = c.bus.read8(address);
            if byte == 0 || text.len() > 64 {
                return text;
            }
            text.push(byte);
            address += 1;
        }
    }

    /// `sprintf` for the `%d`, `%02d` and `%c` templates of the old bodies.
    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let buffer = c.g[A0][0] as u32;
        let format = read_text(c, c.g[A1][0] as u32);
        let arguments = [c.g[A2][0] as u32, c.g[A3][0] as u32];
        let (mut out, mut argument, mut i) = (Vec::new(), 0, 0);
        while i < format.len() {
            if format[i] != b'%' {
                out.push(format[i]);
                i += 1;
                continue;
            }
            i += 1;
            let zero = format[i] == b'0';
            if zero {
                i += 1;
            }
            let mut width = 0;
            while format[i].is_ascii_digit() {
                width = width * 10 + (format[i] - b'0') as usize;
                i += 1;
            }
            let conversion = format[i];
            i += 1;
            let value = arguments[argument];
            argument += 1;
            match conversion {
                b'd' if zero => out.extend(format!("{:01$}", value as i32, width).bytes()),
                b'd' => out.extend(format!("{}", value as i32).bytes()),
                b'c' => out.push(value as u8),
                other => panic!("sprintf template conversion {}", other as char),
            }
        }
        for (k, byte) in out.iter().chain(&[0u8]).enumerate() {
            c.bus.write8(buffer + k as u32, *byte);
        }
        c.g[V0][0] = out.len() as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `EndOfHeap` as a firmware call (the typed stub's): the same fixed heap end.
    fn end_of_heap_firmware(c: &mut Cpu, call: ssx3_ee_rt::Firmware) -> Option<i64> {
        match call {
            ssx3_ee_rt::Firmware::EndOfHeap => Some(0x01e0_0000),
            _ => fakes::record_firmware(c, call),
        }
    }

    /// Inside a folded producer the old formatter's newlib reentrancy lookup asks `GetThreadId`
    /// (syscall at 0x423c94): the one running thread, so the real code runs on. Every other
    /// syscall is the usual fake.
    fn g5_syscall(c: &mut Cpu, at: u32) {
        if c.bus.read32(FOLD_FLAG) != 0 {
            match at {
                0x0042_3c94 => {
                    c.g[V0][0] = 0;
                    return;
                }
                // Signal/iSignal/Wait/PollSema (newlib's malloc lock): the semaphore never
                // blocks, the answer is the id.
                0x0042_3dc4 | 0x0042_3dd4 | 0x0042_3de4 | 0x0042_3df4 => {
                    c.g[V0][0] = c.g[A0][0];
                    return;
                }
                // EndOfHeap: a fixed heap end, far above the break (`_sbrk` at 0x4244a0 only
                // compares the new break against it).
                0x0042_3d84 => {
                    c.g[V0][0] = 0x01e0_0000;
                    return;
                }
                _ => {}
            }
        }
        fakes::fake_syscall(c, at)
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake_body(c, target);
    }

    /// How many words of a stack temporary the callee reads through a pointer argument.
    fn temporary_words(target: u32) -> u32 {
        if target == virtual_target(W_SET_COLOUR) {
            4
        } else if target == VECTOR_INSERT {
            1
        } else {
            0
        }
    }

    /// The calls whose `t0`.. words are consumed arguments.
    fn t_arguments(target: u32) -> u32 {
        match target {
            NETFE_ADD_SCREEN_TEXT => 3,
            SESSION_START_PRESENCE => 2,
            _ => 0,
        }
    }

    /// Answers the fakes give when the fixture forces none: small, deterministic functions of
    /// the call's own arguments, so both sides see the same values.
    fn default_answer(c: &mut Cpu, target: u32, a: [u64; 4]) -> Option<u64> {
        let word = a[1] as u32;
        let pick = |k: u32| NAMES + 0x100 * (1 + k % 5);
        Some(match target {
            HASH => sx(crate::ui_boundaries::str_hash(c, a[0] as u32)),
            SESSION_IS_READY => 1,
            SESSION_OPEN | SESSION_ATTACH | SESSION_CREATE => {
                if c.bus.read32(CONFIG + 8) != 0 && c.bus.read32(gp(SESSION_GP)) == 0 {
                    c.bus.write32(gp(SESSION_GP), SESSION);
                }
                0
            }
            SESSION_ENTRY_COUNT => 3,
            SESSION_GET_NAME => {
                if word % 5 == 4 {
                    0
                } else {
                    u64::from(pick(word))
                }
            }
            SESSION_PEER_NAME => {
                if word % 4 == 3 {
                    0
                } else {
                    u64::from(NAMES + 0x80 * (word % 4))
                }
            }
            SESSION_ENTRY_INDEX => sx(((word >> 6) & 7).wrapping_sub(2)),
            SESSION_IS_PENDING | SESSION_IS_CONNECTED => u64::from(word & 1),
            SESSION_IS_BUDDY | SESSION_HAS_MESSAGE => u64::from((word >> 8) & 1),
            SESSION_HAS_CHALLENGER => u64::from((word >> 9) & 1),
            SESSION_IS_BLOCKED => u64::from((word >> 10) & 1),
            SESSION_PEER_RANK => sx((word & 7).wrapping_sub(3)),
            SESSION_PRESENCE => u64::from(0x77 + word),
            NETFE_GET_POPUP => u64::from(POPUP),
            NETFE_GET_SELECTED_USER => u64::from(NAMES + 0x40 * (1 + c.bus.read32(CONFIG) % 3)),
            0x003f_14d8 | 0x0026_20d8 => 0,
            MEM_ALLOC => u64::from(HEAP + 0x20 * c.bus.read32(CALLS)),
            BX_STRING_FROM_PEER | BX_STRING_COPY => a[0],
            GET_OBJECT_BY_HASH => match word % 7 {
                0 => 0,
                k => u64::from(WIDGETS + 0x200 * (k - 1)),
            },
            GET_LIST_INDEX => u64::from((word & 3) + (c.bus.read32(CONFIG) & 3)),
            GET_BUDDY_STATUS => u64::from(word & 3),
            _ => return None,
        })
    }

    fn fake_body(c: &mut Cpu, target: u32) {
        // The old body's private `cBXString` temporary (constructor and destructor on a stack
        // object): the map drops both from the log and the typed side has an owned text, so
        // neither is counted or journalled.
        if matches!(target, BX_STRING_FROM_PEER | BX_STRING_DTOR) && stacky(c.g[A0][0]) {
            let (object, name) = (c.g[A0][0], c.g[A1][0]);
            // As the real constructor and destructor: share the peer's text and take a
            // reference (`text - 0xc`), and drop it again. An unwind between them leaves the
            // reference taken on both sides.
            if target == BX_STRING_FROM_PEER {
                let text = c.bus.read32(name as u32);
                c.bus.write32(object as u32, text);
                let rc = c.bus.read32(text.wrapping_sub(0xc));
                if (rc as i32) >= 0 {
                    c.bus.write32(text.wrapping_sub(0xc), rc.wrapping_add(1));
                }
            } else {
                let text = c.bus.read32(object as u32);
                if text != 0x0048_dcd4 {
                    let rc = c.bus.read32(text.wrapping_sub(0xc));
                    c.bus.write32(text.wrapping_sub(0xc), rc.wrapping_sub(1));
                }
            }
            fakes::fake_call(c, target);
            if target == BX_STRING_FROM_PEER {
                c.g[V0][0] = object;
            }
            return;
        }
        let n = c.bus.read32(CALLS);
        assert!(n < 200, "unbounded front-end fixture");
        c.bus.write32(CALLS, n + 1);
        let record = JOURNAL + n * 0x40;
        c.bus.write32(record, target);
        let lanes = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        // Consumed words beyond a3, and the contents of temporaries the callee reads through a
        // stack pointer (the pointer itself differs between the two sides).
        let extra = [c.g[T0][0], c.g[T1][0], c.g[T2][0], c.g[T3][0]];
        for (k, word) in extra.iter().enumerate().take(t_arguments(target) as usize) {
            c.bus.write32(record + 4 + 4 * k as u32, *word as u32);
        }
        let mut temporary = 0;
        for lane in lanes {
            if stacky(lane) && temporary < 2 {
                for word in 0..temporary_words(target) {
                    let value = c.bus.read32(lane as u32 + 4 * word);
                    c.bus
                        .write32(record + 0x10 + 0x10 * temporary + 4 * word, value);
                }
                temporary += 1;
            }
        }
        // The text handed to `setUnicodeString` is compared by a digest of its units (the two
        // sides lay it out at different stack addresses).
        if target == SET_UNICODE_STRING {
            let text = lanes[1] as u32;
            let mut digest = 0u32;
            for i in 0..0x400u32 {
                let unit = c.bus.read16(text.wrapping_add(2 * i)) as u32;
                if unit == 0 {
                    break;
                }
                digest = digest.rotate_left(7) ^ unit;
            }
            c.bus.write32(record + 0x38, digest);
        }
        let nth = (0..n)
            .filter(|&k| c.bus.read32(JOURNAL + k * 0x40) == target)
            .count() as u32;
        fakes::fake_call(c, target);
        // Fixture answers: the first matching forced entry, else the default function.
        let mut answer = None;
        for k in 0..c.bus.read32(ANSWER_COUNT) {
            let entry = ANSWERS + 16 * k;
            if c.bus.read32(entry) == target
                && (c.bus.read32(entry + 4) == nth || c.bus.read32(entry + 4) == u32::MAX)
            {
                answer = Some(c.bus.read64(entry + 8));
                break;
            }
        }
        if answer.is_none() {
            answer = default_answer(c, target, lanes);
        }
        if let Some(value) = answer {
            c.g[V0][0] = value;
        }
        // `AddRosterEntry` reports its error through the lent word (the fixture's choice).
        if target == 0x0026_20d8 && stacky(lanes[3]) {
            let status = c.bus.read32(CONFIG + 0x10);
            c.bus.write32(lanes[3] as u32, status);
        }
        // The `cBXString` constructor from a peer name stores the name's text pointer in the
        // stack object it is lent (the caller reads it back).
        if target == BX_STRING_FROM_PEER && stacky(lanes[0]) {
            let text = c.bus.read32(lanes[1] as u32);
            c.bus.write32(lanes[0] as u32, text);
        }
        // `getSize(sVec3*)` writes the size through the pointer it is lent.
        if target == virtual_target(W_GET_SIZE) && stacky(lanes[1]) {
            let seed = c.bus.read32(CONFIG);
            let height = [120.0f32, 15.0, 0.0, -20.0, 3.0e38, 1.0][seed as usize % 6];
            c.bus.write32(lanes[1] as u32, 0x4100_0000 ^ seed);
            c.bus.write32(lanes[1] as u32 + 4, height.to_bits());
            c.bus.write32(lanes[1] as u32 + 8, 0x4200_0000);
        }
        // Mutations: callbacks that change state the caller read before or reads after.
        for k in 0..16 {
            let entry = MUTATIONS + 16 * k;
            if c.bus.read32(entry + 4) != 0 && c.bus.read32(entry) == n {
                let (address, value) = (c.bus.read32(entry + 4), c.bus.read32(entry + 8));
                c.bus.write32(address, value);
            }
        }
        for (k, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ k as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// Calls dropped from the old body's log: its private `sprintf` and the real hash of its
    /// output (the typed side hashes owned text).
    fn map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            0x0031_7618 | 0x0041_7828 => fakes::Map::Drop(0),
            HASH if stacky(record[1]) => fakes::Map::Drop(0),
            // The old body's private `cBXString` temporary: the typed side shares and releases the
            // text natively (the refcount word is compared as RAM).
            BX_STRING_FROM_PEER | BX_STRING_DTOR if stacky(record[1]) => fakes::Map::Drop(0),
            // The toggles and `ChangeRosterEntry` run for real on the old side; the typed side
            // runs the owned cores, which make the same calls beneath them.
            0x001a_be58 | 0x001a_bc50 | 0x0026_1ef8 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    struct Fx<'a> {
        c: &'a mut Cpu,
        seed: u32,
    }

    impl<'a> Fx<'a> {
        fn new(c: &'a mut Cpu, seed: u32, entry: u32) -> Fx<'a> {
            fakes::machine(c, seed, 0x4e31_3501_0000_0000 ^ u64::from(entry), 0);
            difftest::elf_image(c);
            if entry == 0x001a_7390 {
                for (at, text) in [
                    (0x004a_1390, " "),
                    (0x004a_1a28, "LOCID"),
                    (0x004a_1a30, "SSX3ID"),
                    (0x004a_1a38, "SZ1"),
                    (0x004a_1a40, "SZ2"),
                    (0x004a_1a48, "SZ3"),
                    (0x004a_1408, ""),
                ] {
                    difftest::put_c_str(c, at, text);
                }
                for (k, name) in ["elite", "adv", "inter", "begin"].into_iter().enumerate() {
                    let x = 0x0046_1a00 + 16 * k as u32;
                    difftest::put_c_str(c, x, name);
                    c.bus.write32(0x004a_1a60 + 4 * k as u32, x);
                }
            }
            if matches!(entry, 0x001a_5fb8 | 0x001a_4330 | 0x001a_66a8) {
                difftest::put_c_str(c, 0x0046_15a0, "persona%02d");
                difftest::put_c_str(c, 0x0046_15b0, "ps2X%02d");
                difftest::put_c_str(c, 0x0046_1830, "overlay%02d");
                difftest::put_words(c, 0x0049_d784, &ROW_HIGHLIGHT);
                difftest::put_words(
                    c,
                    0x0049_d798,
                    &[ROW_OFFLINE, ROW_DEFAULT[0], ROW_DEFAULT[1], ROW_DEFAULT[2]],
                );
            }
            match entry {
                // SetRowIcon: the three icon names the old body formats.
                0x001a_63c8 => {
                    difftest::put_c_str(c, 0x0046_17f8, "IconMessage%02d");
                    difftest::put_c_str(c, 0x0046_1808, "IconBlocked%02d");
                    difftest::put_c_str(c, 0x0046_1818, "IconChallenge%02d");
                }
                // SetRowName: the row's name.
                0x001a_6618 => difftest::put_c_str(c, 0x0046_15a0, "persona%02d"),
                // SetQualityIcons: the icon names and the meter colours the old body loads from
                // `.sdata` (the typed side's constants; green and yellow twice, as in the game).
                0x001a_ad50 => {
                    difftest::put_c_str(c, 0x0046_2678, "quality%d%c");
                    let colours = [
                        QUALITY_GREEN,
                        QUALITY_GREEN,
                        QUALITY_YELLOW,
                        QUALITY_YELLOW,
                        QUALITY_RED,
                    ];
                    difftest::put_words(c, gp(-0x5948), &colours.concat());
                }
                // ShowPlayerStats: the formats of the real `UStr_SprintfAsciiFmt`, the digit
                // strings its `USTR_vsprintf` widens first, and the newlib state its `%f` path
                // (`fcvt`, `_dtoa_r`, `malloc`) starts from.
                0x001a_fa60 => {
                    difftest::put_c_str(c, 0x004a_1a88, "%s %d");
                    difftest::put_c_str(c, 0x0046_3590, "%s %d / %d     %02.2f%%");
                    difftest::put_c_str(c, 0x0049_5bc0, "0123456789abcdef");
                    difftest::put_c_str(c, 0x0049_5bd8, "0123456789ABCDEF");
                    newlib_state(c);
                }
                _ => {}
            }
            install_fakes();
            install_folds();
            c.hooks.miss = miss;
            c.hooks.syscall = g5_syscall;
            c.hooks.firmware = end_of_heap_firmware;
            c.pc = entry;
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(UNWIND_AT, u32::MAX);
            let mut fx = Fx { c, seed };
            fx.world();
            fx
        }

        fn w(&mut self, address: u32, value: u32) {
            self.c.bus.write32(address, value);
        }

        fn answer(&mut self, target: u32, nth: u32, value: u64) {
            let k = self.c.bus.read32(ANSWER_COUNT);
            assert!(k < 24);
            let entry = ANSWERS + 16 * k;
            self.c.bus.write32(entry, target);
            self.c.bus.write32(entry + 4, nth);
            self.c.bus.write64(entry + 8, value);
            self.c.bus.write32(ANSWER_COUNT, k + 1);
        }

        /// After fake call `call`, store `value` at `address`.
        fn mutate(&mut self, call: u32, address: u32, value: u32) {
            let k = (0..16)
                .find(|&k| self.c.bus.read32(MUTATIONS + 16 * k + 4) == 0)
                .expect("mutation slots");
            let entry = MUTATIONS + 16 * k;
            self.c.bus.write32(entry, call);
            self.c.bus.write32(entry + 4, address);
            self.c.bus.write32(entry + 8, value);
        }

        /// The call index at which a fake unwinds, for the seeds `>= first`.
        fn unwind_from(&mut self, first: u32, modulus: u32) {
            if self.seed >= first {
                self.w(UNWIND_AT, (self.seed - first) % modulus);
            }
        }

        fn table(&mut self, table: u32, slots: &[u32]) {
            for &slot in slots {
                let delta = ((slot / 8 % 3) as i16 - 1) * 4;
                self.c.bus.write16(table + slot, delta as u16);
                self.w(table + slot + 4, virtual_target(slot));
            }
        }

        fn arg(&mut self, index: usize, value: u64) {
            self.c.g[A0 + index][0] = value;
        }

        /// The messenger, its sub-objects and the globals every function reads.
        fn world(&mut self) {
            let seed = self.seed;
            self.table(VT_THIS, &[0x108, 0x110, 0x118]);
            self.table(VT_CHILD, &[0x100, 0x88]);
            self.table(VT_WIDGET, &[0x48, 0x58, 0xa0, 0xd8]);
            self.table(VT_LOCALE, &[0x20]);
            for (field, value) in [
                (0x08, VT_THIS),
                (M_ENGINE, ENGINE),
                (M_FLAGS, [0, 2, 4, 6][seed as usize % 4]),
                (M_CHILD, CHILD),
                (M_SCREEN, SCREEN),
                (M_ROSTER_SELECTION, OBJ_A),
                (M_ERROR_POPUP, OBJ_B),
                (M_FIND_NAME, STRINGS),
                (M_PENDING_NAME, STRINGS + 0x20),
                (M_SELECTED_NAME, STRINGS + 0x40),
                (M_LIST_BEGIN, LIST),
                (M_LIST_END, LIST + 4 * (1 + seed % 4)),
                (M_LIST_CAP, LIST + 0x20),
                (M_LIST_TOP, seed % 3),
                (M_LIST_SELECTED, [u32::MAX, 0, 1, 2][seed as usize / 2 % 4]),
            ] {
                self.w(THIS + field, value);
            }
            for (base, table) in [(CHILD, VT_CHILD), (OBJ_A, VT_WIDGET), (OBJ_B, VT_WIDGET)] {
                self.w(base + 8, table);
            }
            for i in 0..8u32 {
                let widget = WIDGETS + 0x200 * i;
                self.w(widget + 8, VT_WIDGET);
                self.w(widget + W_ID, i);
                self.w(widget + W_NAME_HASH, 0x1000 + i);
                self.c.bus.write8(widget + 0x95, (seed + i) as u8 % 4);
                self.c.bus.write8(widget + 0x96, 2 + (seed + i) as u8 % 3);
                self.c.bus.write8(widget + 0x98, (seed / 2) as u8 % 2);
            }
            for i in 0..8u32 {
                self.w(LIST + 4 * i, LIST_ENTRIES + 0x40 * i);
                self.w(LIST_ENTRIES + 0x40 * i, STRINGS + 0x20 * i);
                self.c
                    .bus
                    .write8(NAMES + 0x100 * i + 0xa7, (seed + i) as u8 & 1);
                self.c
                    .bus
                    .write8(NAMES + 0x80 * i + 0xa7, (seed + i) as u8 & 1);
            }
            self.w(OBJ_A + W_ID, 1 + seed % 2);
            self.w(OBJ_B + W_ID, [0x807, 0x806][seed as usize / 4 % 2]);
            for i in 0..0x100u32 {
                self.c.bus.write8(STRINGS + i, b"ab cd\0xy"[i as usize % 8]);
            }
            self.w(SESSION + 0xe8, 1 + seed % 2);
            self.w(SESSION + 0xbc, STRINGS);
            self.w(SESSION + 0xc0, STRINGS + 4 * (seed % 3));
            self.w(gp(SESSION_GP), SESSION);
            self.w(gp(SESSION_NAME_GP), NAME_HOLDER);
            self.w(NAME_HOLDER + 0x80, STRINGS + 0x60);
            self.w(gp(EMPTY_STRING_GP), STRINGS + 0x70);
            self.w(gp(TIMER_GP), TIMER);
            self.w(TIMER + 0x18, 1000 + seed * 7);
            self.w(
                THIS + M_LAST_UPDATE,
                1000 + seed * 7 - [0, 1, 30, 59, 60, 61, 1000][seed as usize % 7],
            );
            self.w(gp(-0x848), LOCALE_HOLDER);
            self.w(LOCALE_HOLDER + 0x8c, LOCALE);
            self.w(LOCALE + 4, VT_LOCALE);
            self.w(MESSAGE, 0x1234);
            self.w(
                MESSAGE + 8,
                [0x696e_616d, 0x6970_6572, 7][seed as usize % 3],
            );
            self.w(MESSAGE + 0xc, 150 + seed * 29);
            self.w(FOUND + 8, STRINGS + 0x10);
            self.w(FOUND + 0x10, 7 + seed);
            self.w(CONFIG, seed);
            self.w(CONFIG + 8, 0);
            // `this` and the common arguments.
            self.arg(
                0,
                [
                    u64::from(THIS),
                    0x1234_5678_0000_0000 | u64::from(THIS),
                    0xffff_ffff_0000_0000 | u64::from(THIS),
                ][seed as usize % 3],
            );
        }
    }

    macro_rules! boundary_test {
        ($name:ident, $old:path, $typed:ident, $entry:expr, $seeds:expr, $result:expr, $setup:expr) => {
            boundary_test!($name, $old, $typed, $entry, $seeds, $result, $setup, map);
        };
        ($name:ident, $old:path, $typed:ident, $entry:expr, $seeds:expr, $result:expr, $setup:expr, $map:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $typed(c);
                    if $result {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| {
                        let mut fx = Fx::new(c, seed, $entry);
                        let setup: fn(&mut Fx, u32) = $setup;
                        setup(&mut fx, seed);
                    },
                    $map,
                    &[],
                );
            }
        };
    }

    // ---- helpers --------------------------------------------------------------------------

    /// The session accessor's paths: present or absent (created by the first, second or third
    /// call), ready or not.
    fn session_variant(fx: &mut Fx, k: u32) {
        if k >= 2 {
            fx.w(gp(SESSION_GP), 0);
        }
        fx.w(CONFIG + 8, u32::from(k == 2 || k == 3));
        if k % 2 == 1 {
            fx.answer(SESSION_IS_READY, u32::MAX, 0);
        }
    }

    fn name_id(text: &str) -> u32 {
        crate::ui_boundaries::str_hash_bytes(text.as_bytes())
    }

    fn widget(k: u32) -> u64 {
        u64::from(WIDGETS + 0x200 * k)
    }

    fn wide(value: u32, seed: u32) -> u64 {
        u64::from(value) | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3]
    }

    // UpdateScrollBar: positions and counts around every early exit (negative, past the count,
    // zero count, wide values), the screen or either widget missing, the count below two, and
    // an unwind at each call. The track's height comes from the `getSize` fake (the vector the
    // typed side lends, the old body's frame buffer); track and thumb positions are floats of
    // both signs and a huge one; the thumb's z must end up as the track's.
    boundary_test!(
        update_scroll_bar_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_update_scroll_bar_a,
        0x001a_5128,
        96,
        false,
        |fx, seed| {
            let cases: [(u64, u64); 12] = [
                (0, 5),
                (2, 5),
                (5, 5),
                (1, 1),
                (0, 1),
                (3, 2),
                (u64::MAX, 4),
                (6, 5),
                (0, 0),
                (0x1_0000_0002, 0x1_0000_0006),
                (1, u64::MAX),
                (0xffff_ffff_0000_0001, 4),
            ];
            let (position, count) = cases[seed as usize % cases.len()];
            fx.arg(1, position);
            fx.arg(2, count);
            if seed % 13 == 12 {
                fx.w(THIS + M_SCREEN, 0);
            }
            let (track, thumb) = match seed / 12 % 4 {
                1 => (0, widget(2)),
                2 => (widget(1), 0),
                _ => (widget(1), widget(2)),
            };
            fx.answer(GET_OBJECT_BY_HASH, 0, track);
            fx.answer(GET_OBJECT_BY_HASH, 1, thumb);
            let x = [10.0f32, -4.5, 0.0, 1.0e30][seed as usize / 3 % 4];
            let y = [50.0f32, -7.25, 3.0e38, 0.5][seed as usize / 5 % 4];
            let base = WIDGETS + 0x200 + W_POSITION;
            fx.w(base, x.to_bits());
            fx.w(base + 4, y.to_bits());
            fx.w(base + 8, 0x4048_0000);
            fx.w(WIDGETS + 0x400 + W_POSITION + 8, 0x1234_5678);
            fx.unwind_from(48, 8);
        }
    );

    /// The old body's private stack words are never initialised: zero the window so both sides
    /// read the same (an undefined old read, see the brief).
    fn zero_stack(fx: &mut Fx) {
        for i in 0..0x100u32 {
            fx.w(difftest::SP - 0x400 + 4 * i, 0);
        }
    }

    // v34: kinds 15, 16, 17, 18 and others (low and wide); the toggles' status word is 0, 1 or 2
    // (1: the full-list popup); the session accessor's four variants (both toggles run their real
    // generated bodies on the old side, over the `Find`/`AddRosterEntry` fakes: the absent-entry
    // path of `ChangeRosterEntry`); unwind at any call. The present-entry paths of the core are
    // covered by the core's own boundary test.
    boundary_test!(
        v34_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_v34_a,
        0x001a_49a0,
        192,
        false,
        |fx, seed| {
            zero_stack(fx);
            let kinds: [u64; 8] = [0xf, 0x10, 0x11, 0x12, 0x13, 0, 0x1_0000_0011, u64::MAX];
            fx.arg(1, widget(seed % 5));
            fx.arg(2, kinds[seed as usize % 8]);
            fx.w(CONFIG + 0x10, [0, 1, 2][seed as usize / 8 % 3]);
            session_variant(fx, seed / 24 % 4);
            fx.unwind_from(160, 6);
        }
    );

    // v35: kinds 15, 16, 17 and others; same variations.
    boundary_test!(
        v35_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_v35_a,
        0x001a_4b20,
        192,
        false,
        |fx, seed| {
            zero_stack(fx);
            let kinds: [u64; 8] = [0xf, 0x10, 0x11, 0x12, 0x0, 0x1_0000_0010, 0x20, u64::MAX];
            fx.arg(1, widget(seed % 5));
            fx.arg(2, kinds[seed as usize % 8]);
            fx.w(CONFIG + 0x10, [0, 1, 2][seed as usize / 8 % 3]);
            session_variant(fx, seed / 24 % 4);
            fx.unwind_from(160, 6);
        }
    );

    // RefreshRosterEntries: entry counts 0, 1, 2, 3, 4 and negative; per entry a name or none, a
    // temporary entry or not, a challenge, a message (all from the default answers' bit
    // patterns, shifted per seed through the count); the session accessor variants; unwind.
    boundary_test!(
        refresh_roster_entries_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_refresh_roster_entries_a,
        0x001a_6f70,
        144,
        false,
        |fx, seed| {
            zero_stack(fx);
            let counts: [u64; 6] = [0, 1, 2, 3, 4, u64::MAX];
            fx.answer(SESSION_ENTRY_COUNT, u32::MAX, counts[seed as usize % 6]);
            fx.w(CONFIG + 0x10, seed / 6 % 3);
            session_variant(fx, seed / 6 % 4);
            fx.unwind_from(96, 9);
        }
    );

    // ---- lifecycle -------------------------------------------------------------------------

    // Wide `this`, engine and owner words; the base constructor unwinding.
    boundary_test!(
        ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_ctor_a,
        0x001a_3dc8,
        24,
        true,
        |fx, seed| {
            fx.arg(1, wide(ENGINE, seed + 1));
            fx.arg(2, wide(THIS + 0x40, seed + 2));
            fx.unwind_from(12, 2);
        }
    );

    // Session present/absent, created by each of the three calls or never (attach), ready
    // or not; every unwind point.
    boundary_test!(
        v32_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_v32_a,
        0x001a_3e30,
        64,
        false,
        |fx, seed| {
            session_variant(fx, seed % 6);
            fx.unwind_from(24, 5);
        }
    );

    // No/one/many names, deleting and plain destructor flags (wide), the child's virtual
    // destructor with its flag and child arguments, and every unwind point.
    boundary_test!(
        dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_dtor_a,
        0x001a_3ea0,
        48,
        false,
        |fx, seed| {
            match seed % 3 {
                0 => fx.w(THIS + M_LIST_BEGIN, 0),
                1 => fx.w(THIS + M_LIST_CAP, LIST + 4),
                _ => {}
            }
            fx.arg(1, [0, 1, 2, 0x1_0000_0001, u64::MAX][seed as usize % 5]);
            fx.unwind_from(24, 8);
        }
    );

    // Created/null/wide-only screen answers and an unwind at each call.
    boundary_test!(
        init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_init_a,
        0x001a_3f68,
        48,
        false,
        |fx, seed| {
            fx.answer(
                CREATE_SCREEN,
                u32::MAX,
                [
                    0,
                    u64::from(SCREEN),
                    0x1_0000_0000 | u64::from(SCREEN),
                    0x1_0000_0000,
                ][seed as usize % 4],
            );
            fx.unwind_from(16, 7);
        }
    );

    /// Typed only: the player list is asked for again after a second at any rate, not before.
    #[test]
    fn net_messenger_refresh_follows_the_rate() {
        for hz in [60u32, 120, 240] {
            for (since, due) in [(1, false), (hz - 1, false), (hz, true), (hz + 1, true)] {
                let mut c = difftest::fresh();
                Fx::new(&mut c, 0, 0x001a_3fe0);
                ssx3_game_base::tick::set_for_test(&mut c, hz);
                let app = c.bus.read32(gp(TIMER_GP));
                c.bus.write32(app + 0x18, 5000);
                c.bus.write32(THIS + M_LAST_UPDATE, 5000 - since);
                net_messenger_update(&mut c, THIS as u64).unwrap();
                let asked = c.bus.read32(JOURNAL) == REFRESH_PLAYER_LIST;
                assert_eq!(asked, due, "{hz} Hz, {since} ticks");
            }
        }
    }

    // The refresh window (0, 1, 30, 59, 60, 61, 1000 ticks) and unwinds.
    boundary_test!(
        update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_update_a,
        0x001a_3fe0,
        56,
        false,
        |fx, _seed| {
            fx.unwind_from(21, 4);
        }
    );

    // The menu layout with wide menu words and unwinds in every call.
    boundary_test!(
        v25_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_v25_a,
        0x001a_4040,
        48,
        false,
        |fx, seed| {
            fx.arg(1, wide(WIDGETS, seed));
            fx.unwind_from(12, 16);
        }
    );

    // ---- input and widgets ---------------------------------------------------------------

    // Handled/unhandled input (including a nonzero answer with a zero low word), the stored row
    // passed on, and unwinds.
    boundary_test!(
        handle_input_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_handle_input_a,
        0x001a_4170,
        36,
        true,
        |fx, seed| {
            fx.arg(1, wide(OBJ_B, seed + 1));
            fx.answer(
                virtual_target(0xd8),
                u32::MAX,
                [0, 1, 0x1_0000_0000, 0x1234_5678_0000_0001][seed as usize % 4],
            );
            fx.unwind_from(24, 2);
        }
    );

    // Each of the five widget names and none; the re-read of the widget id after a callback
    // changed it (the second compare then matches); unwinds.
    boundary_test!(
        on_widget_created_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_on_widget_created_a,
        0x001a_41c0,
        96,
        false,
        |fx, seed| {
            let names = [
                "TextTitle",
                "TextFindUser",
                "TextBuddyLocation",
                "TextEqGoToNext",
                "playerMenu",
            ];
            let at = [
                0x0046_1520,
                0x0046_1530,
                0x0046_1558,
                0x0046_1570,
                0x0046_1590,
            ];
            for (at, name) in at.into_iter().zip(names) {
                difftest::put_c_str(fx.c, at, name);
            }
            let case = seed % 6;
            let id = if case < 5 {
                name_id(names[case as usize])
            } else {
                0x1234
            };
            fx.w(WIDGETS + W_NAME_HASH, id);
            fx.w(WIDGETS + W_FLAGS, 0x5a5a_0000 | seed);
            fx.arg(1, wide(WIDGETS, seed));
            if seed / 6 % 3 == 1 {
                fx.w(WIDGETS + W_NAME_HASH, 0x4321);
                fx.mutate(0, WIDGETS + W_NAME_HASH, name_id(names[1]));
            }
            fx.unwind_from(60, 6);
        }
    );

    // Kind 4 (and 4 in the high word only, 0, 5) with arbitrary values; unwinds.
    boundary_test!(
        on_widget_notify_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_on_widget_notify_a,
        0x001a_4300,
        32,
        true,
        |fx, seed| {
            fx.arg(2, [4, 5, 0x1_0000_0004, 0][seed as usize % 4]);
            fx.arg(3, 0x1234_5678_9abc_def0 ^ u64::from(seed));
            fx.unwind_from(24, 2);
        }
    );

    // Every message of the table (1, 2, 5, 6, 8, 13), the default ones (0, 3, 4, 7, 9, 14, wide);
    // rows with and without a matching widget name; roster lookups that fail; unwinds.
    boundary_test!(
        on_widget_action_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_on_widget_action_a,
        0x001a_4330,
        192,
        false,
        |fx, seed| {
            let messages = [
                1,
                2,
                5,
                6,
                8,
                13,
                0,
                3,
                4,
                7,
                9,
                14,
                0x1_0000_0001,
                0x1_0000_0006,
            ];
            let message = messages[seed as usize % messages.len()];
            fx.arg(1, wide(WIDGETS + 0x200, seed));
            fx.arg(2, message);
            let row = seed / 14 % 16;
            let persona = if row < 15 {
                name_id(&format!("persona{row:02}"))
            } else {
                0x7777
            };
            fx.w(WIDGETS + 0x200 + W_NAME_HASH, persona);
            fx.w(
                WIDGETS + 0x200 + W_ID,
                [u32::MAX, 3, 0, 7][seed as usize / 3 % 4],
            );
            if seed / 5 % 3 == 0 {
                fx.answer(SESSION_GET_NAME, u32::MAX, 0);
            }
            fx.unwind_from(100, 11);
        }
    );

    // ---- queries ---------------------------------------------------------------------------

    // Pending (0), connected (2) and plain (1) buddies; the session paths.
    boundary_test!(
        get_buddy_status_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_get_buddy_status_a,
        0x001a_4670,
        64,
        true,
        |fx, seed| {
            session_variant(fx, seed % 6);
            fx.arg(1, wide(seed % 5, seed));
            fx.answer(SESSION_IS_PENDING, u32::MAX, u64::from(seed / 6 % 2));
            fx.answer(SESSION_IS_CONNECTED, u32::MAX, u64::from(seed / 12 % 3));
            fx.unwind_from(32, 6);
        }
    );

    // The row added to the stored top index (32-bit wrap with wide rows).
    #[test]
    fn get_list_index_boundary() {
        fn new(c: &mut Cpu) {
            net_messenger_get_list_index_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            new,
            24,
            &|c, seed| {
                let mut fx = Fx::new(c, seed, 0x001a_4740);
                fx.w(
                    THIS + M_LIST_TOP,
                    [0, 3, 0x7fff_ffff, 0xffff_fffe][seed as usize % 4],
                );
                fx.arg(
                    1,
                    [0, 1, 0xffff_ffff, 0x1_0000_0002, 0x7fff_ffff][seed as usize / 4 % 5],
                );
            },
            map,
            &[],
        );
    }

    // Kind 1 (find user), 2 (send to the selected buddy) and others; session paths; unwinds.
    boundary_test!(
        submit_keyboard_input_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_submit_keyboard_input_a,
        0x001a_4750,
        64,
        false,
        |fx, seed| {
            fx.w(OBJ_A + W_ID, [1, 2, 3, 0, 2, 2][seed as usize % 6]);
            session_variant(fx, seed / 6 % 6);
            fx.unwind_from(36, 7);
        }
    );

    // Short names (0, 2, negative) and long ones (3, wide-only non-negative); unwinds.
    boundary_test!(
        find_user_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_find_user_a,
        0x001a_4810,
        64,
        false,
        |fx, seed| {
            fx.arg(1, wide(STRINGS + 0x80, seed));
            fx.answer(
                STRLEN,
                u32::MAX,
                [0, 2, 3, 4, u64::MAX, 0x1_0000_0001, 0x1_0000_0000 | 2][seed as usize % 7],
            );
            fx.unwind_from(28, 9);
        }
    );

    // Confirm (15, wide-only 15 and others), same/different own name, unwinds.
    boundary_test!(
        v33_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_v33_a,
        0x001a_4928,
        64,
        false,
        |fx, seed| {
            fx.arg(1, wide(WIDGETS, seed));
            fx.arg(
                2,
                [0xf, 0x10, 0x1_0000_000f, 0, 0xf, 0xf][seed as usize % 6],
            );
            fx.answer(
                STRCMP,
                u32::MAX,
                [0, 1, 0x1_0000_0000][seed as usize / 6 % 3],
            );
            fx.unwind_from(24, 6);
        }
    );

    // The three popup results (0x809, 0x80b, 0x80c) and others, with wide extra words.
    boundary_test!(
        on_child_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_on_child_event_a,
        0x001a_4c58,
        48,
        false,
        |fx, seed| {
            fx.w(
                WIDGETS + W_ID,
                [0x809, 0x80b, 0x80c, 0x80a, 0x7ff, 0xffff_f80b][seed as usize % 6],
            );
            fx.arg(1, wide(WIDGETS, seed + 2));
            fx.arg(2, 0x1357_9bdf_0000_0000 | u64::from(seed));
            fx.unwind_from(24, 2);
        }
    );

    // ---- popups ----------------------------------------------------------------------------

    // The found user: string assignment, mark, popup configuration; unwinds.
    boundary_test!(
        show_user_found_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_show_user_found_a,
        0x001a_4ce8,
        32,
        false,
        |fx, seed| {
            fx.arg(1, wide(FOUND, seed));
            fx.answer(
                NETFE_GET_POPUP,
                u32::MAX,
                [u64::from(POPUP), 0x1234_5678_0000_0000 | u64::from(POPUP)][seed as usize % 2],
            );
            fx.unwind_from(12, 6);
        }
    );

    boundary_test!(
        show_looking_for_self_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_show_looking_for_self_a,
        0x001a_4d90,
        24,
        false,
        |fx, _seed| {
            fx.unwind_from(8, 6);
        }
    );

    // "inam", "iper" and other messages. A callback changes the locale vtable between its
    // reads (delta before the key is hashed, target after it).
    boundary_test!(
        show_find_user_error_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_show_find_user_error_a,
        0x001a_4e28,
        96,
        false,
        |fx, seed| {
            fx.arg(1, wide(MESSAGE, seed));
            if seed % 3 == 1 && seed / 3 % 2 == 1 {
                fx.mutate(0, VT_LOCALE + 0x20, 0x0008);
                fx.mutate(0, VT_LOCALE + 0x24, fakes::FAKE + 0x700);
            }
            fx.unwind_from(48, 9);
        }
    );

    // Popup showing with the lookup flag, other flags and popups, unwinds.
    boundary_test!(
        on_find_user_result_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_on_find_user_result_a,
        0x001a_4fb0,
        64,
        false,
        |fx, seed| {
            fx.arg(1, 0x2222_3333_0000_0000 | u64::from(seed));
            fx.arg(2, wide(MESSAGE, seed + 1));
            fx.unwind_from(40, 5);
        }
    );

    // Every event of the table, unknown and wide events; busy or not; the common tail's
    // calls; HandleNetEvent's whole answer.
    boundary_test!(
        v31_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_v31_a,
        0x001a_5010,
        160,
        true,
        |fx, seed| {
            let events = [
                0xe3,
                0x102,
                0x10e,
                0x107,
                0xea,
                0xec,
                0xed,
                0xef,
                0xf1,
                0x106,
                0x109,
                0x10a,
                0x10b,
                0x112,
                0x113,
                0xe4,
                0x10c,
                0x114,
                0xe2,
                0x1_0000_00e3,
                0,
            ];
            fx.arg(1, events[seed as usize % events.len()]);
            fx.arg(2, wide(FOUND, seed));
            fx.w(THIS + M_BUSY, seed / 21 % 2);
            fx.unwind_from(100, 9);
        }
    );

    // ---- the name list ---------------------------------------------------------------------

    // Empty and filled lists, null names, the insert path through the erase call; unwinds.
    boundary_test!(
        clear_name_list_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_clear_name_list_a,
        0x001a_5450,
        48,
        false,
        |fx, seed| {
            if seed % 4 == 0 {
                fx.w(THIS + M_LIST_END, LIST);
            }
            if seed % 3 == 1 {
                fx.w(LIST + 4, 0);
            }
            fx.unwind_from(24, 6);
        }
    );

    // A session that is off, roster entries that are missing/not buddies/known, a full or roomy
    // vector (the insert goes through the legacy call), unwinds.
    boundary_test!(
        add_new_buddies_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_add_new_buddies_a,
        0x001a_54d8,
        96,
        false,
        |fx, seed| {
            if seed % 5 == 0 {
                fx.w(SESSION + 0xe8, 0);
            }
            let end = LIST + 4 * (1 + seed % 4);
            fx.w(
                THIS + M_LIST_CAP,
                if seed % 2 == 1 { end } else { LIST + 0x20 },
            );
            fx.answer(HAS_NAME, u32::MAX, [0, 1, 0, 0][seed as usize / 3 % 4]);
            fx.answer(SESSION_ENTRY_COUNT, 0, [3, 0, 2, 4][seed as usize / 4 % 4]);
            fx.unwind_from(48, 14);
        }
    );

    // A match at every position or none, empty list, wide name; a callback that moves the list
    // after the first compare.
    macro_rules! find_test {
        ($name:ident, $old:path, $typed:ident, $entry:expr, $indirect:expr) => {
            boundary_test!($name, $old, $typed, $entry, 96, true, |fx, seed| {
                let count = seed % 5;
                fx.w(THIS + M_LIST_END, LIST + 4 * count);
                fx.arg(
                    1,
                    if $indirect {
                        wide(FOUND + 0x20, seed)
                    } else {
                        wide(STRINGS + 0x80, seed)
                    },
                );
                fx.w(FOUND + 0x20, STRINGS + 0x90);
                if seed / 5 % 6 < 4 {
                    fx.answer(STRCMP, seed / 5 % 6, 0);
                }
                // Loop terminator: the walk stops when the index reaches the list count, which
                // is `count` rounds with the fixture list; the begin mutation moves begin two
                // entries up, so it is only used with `count >= 2` (count - 2 >= 0 stays a
                // valid unsigned bound; a negative one would never end).
                if seed / 30 % 3 == 1 && count >= 2 {
                    fx.mutate(0, THIS + M_LIST_BEGIN, LIST + 8);
                }
                if seed / 30 % 3 == 2 {
                    fx.mutate(0, THIS + M_LIST_END, LIST + 4);
                }
                fx.unwind_from(90, 3);
            });
        };
    }

    find_test!(
        has_name_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_has_name_a,
        0x001a_56d0,
        false
    );
    find_test!(
        find_name_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_find_name_a,
        0x001a_5768,
        false
    );
    find_test!(
        find_name_str_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_find_name_str_a,
        0x001a_5800,
        true
    );

    // Session off, roster sizes 0..4 (and negative), screen present or not, the menu row count
    // equal or not, filtered names; unwinds in many places.
    boundary_test!(
        build_buddy_list_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_build_buddy_list_a,
        0x001a_5898,
        128,
        false,
        |fx, seed| {
            if seed % 8 == 0 {
                fx.w(SESSION + 0xe8, 0);
            }
            if seed % 7 == 3 {
                fx.w(THIS + M_SCREEN, 0);
            }
            fx.answer(
                SESSION_ENTRY_COUNT,
                0,
                [0, 1, 3, 4, u64::MAX, 2][seed as usize / 2 % 6],
            );
            fx.w(
                THIS + M_LIST_CAP,
                if seed % 3 == 0 {
                    LIST + 4 * (1 + seed % 4)
                } else {
                    LIST + 0x20
                },
            );
            fx.unwind_from(64, 29);
        }
    );

    // ---- rows ------------------------------------------------------------------------------

    // Selection in 0..15, -1 and wide values; objects present or not; unwinds.
    boundary_test!(
        highlight_row_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_highlight_row_a,
        0x001a_5fb8,
        64,
        false,
        |fx, seed| {
            let selected = [0, 5, 14, 15, u64::MAX, 0x1_0000_0003, 3, 7][seed as usize % 8];
            fx.arg(1, selected);
            fx.unwind_from(40, 44);
        }
    );

    // No screen, empty list, index out of range, unnamed and named buddies, online and offline
    // ones, no session roster; unwinds.
    boundary_test!(
        show_buddy_info_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_show_buddy_info_a,
        0x001a_6070,
        128,
        true,
        |fx, seed| {
            if seed % 11 == 0 {
                fx.w(THIS + M_SCREEN, 0);
            }
            if seed % 4 == 1 {
                fx.w(THIS + M_LIST_END, LIST);
            }
            fx.arg(
                1,
                [0, 1, 2, 5, u64::MAX, 0x1_0000_0001][seed as usize / 2 % 6],
            );
            fx.answer(
                GET_OBJECT_BY_HASH,
                0,
                [widget(0), 0, widget(2)][seed as usize % 3],
            );
            fx.answer(
                GET_OBJECT_BY_HASH,
                1,
                [widget(1), widget(3), 0][seed as usize / 3 % 3],
            );
            if seed % 5 == 2 {
                fx.answer(SESSION_GET_NAME, u32::MAX, 0);
            }
            fx.unwind_from(80, 20);
        }
    );

    // Each icon state, bad rows and states, missing icon widgets; unwinds.
    boundary_test!(
        set_row_icon_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_set_row_icon_a,
        0x001a_63c8,
        96,
        false,
        |fx, seed| {
            fx.arg(1, [0, 4, 14, 15, 0x1_0000_0003, 2][seed as usize % 6]);
            fx.arg(
                2,
                [0, 1, 2, 3, u64::MAX, 0x1_0000_0001, 5][seed as usize / 2 % 7],
            );
            for k in 0..3 {
                fx.answer(
                    GET_OBJECT_BY_HASH,
                    k,
                    if seed / (3 + k) % 3 == 0 {
                        0
                    } else {
                        widget(k)
                    },
                );
            }
            if seed % 17 == 5 {
                fx.w(THIS + M_SCREEN, 0);
            }
            fx.unwind_from(60, 10);
        }
    );

    boundary_test!(
        set_row_name_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_set_row_name_a,
        0x001a_6618,
        64,
        false,
        |fx, seed| {
            fx.arg(1, [0, 4, 14, 15, 0x1_0000_0003, 2][seed as usize % 6]);
            fx.arg(2, wide(STRINGS + 0x40, seed));
            fx.arg(3, 0x1234_5678_9abc_def0 ^ u64::from(seed));
            fx.answer(
                GET_OBJECT_BY_HASH,
                0,
                [widget(0), 0, widget(1)][seed as usize / 2 % 3],
            );
            if seed % 13 == 4 {
                fx.w(THIS + M_SCREEN, 0);
            }
            fx.unwind_from(40, 4);
        }
    );

    // Selected rows, rows past the list, every buddy status, missing objects; unwinds.
    boundary_test!(
        set_row_colour_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_set_row_colour_a,
        0x001a_66a8,
        128,
        false,
        |fx, seed| {
            fx.arg(1, [0, 1, 3, 14, 15, 0x1_0000_0002][seed as usize % 6]);
            fx.arg(2, [0, 1, 0x1_0000_0000, 0][seed as usize / 6 % 4]);
            fx.w(CONFIG, seed / 24 % 4);
            fx.answer(
                GET_OBJECT_BY_HASH,
                0,
                if seed % 29 == 7 { 0 } else { widget(0) },
            );
            fx.answer(GET_OBJECT_BY_HASH, 1, widget(1));
            fx.answer(
                GET_BUDDY_STATUS,
                u32::MAX,
                [0, 1, 2, 3, u64::MAX, 6][seed as usize / 4 % 6],
            );
            fx.w(THIS + M_LIST_END, LIST + 4 * (seed / 3 % 6));
            fx.unwind_from(80, 12);
        }
    );

    // Short and long lists, scrolled and empty-menu cases, missing menu, shown or not shown
    // rows, unwinds.
    boundary_test!(
        refresh_player_list_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_refresh_player_list_a,
        0x001a_6978,
        160,
        false,
        |fx, seed| {
            let sizes = [0, 1, 3, 4, 15, 16, 18, 20, 5, 16];
            let count = sizes[seed as usize % sizes.len()];
            fx.w(THIS + M_LIST_END, LIST + 4 * count);
            fx.w(
                THIS + M_LIST_TOP,
                [0, 2, 3, 17, 5, u32::MAX][seed as usize / 10 % 6],
            );
            if seed % 19 == 4 {
                fx.w(THIS + M_SCREEN, 0);
            }
            fx.answer(
                GET_OBJECT_BY_HASH,
                0,
                [widget(0), 0, widget(2)][seed as usize / 7 % 3],
            );
            fx.answer(
                SHOW_BUDDY_INFO,
                u32::MAX,
                [0, 1, 0x1_0000_0000][seed as usize / 3 % 3],
            );
            fx.unwind_from(120, 61);
        }
    );

    boundary_test!(
        set_player_menu_selection_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_set_player_menu_selection_a,
        0x001a_6c40,
        48,
        false,
        |fx, seed| {
            fx.arg(
                1,
                [u64::MAX, 0, 5, 0x1ff, 0x1_0000_0003, 0x8000_0000][seed as usize % 6],
            );
            fx.answer(GET_OBJECT_BY_HASH, 0, [widget(0), 0][seed as usize / 6 % 2]);
            if seed % 9 == 2 {
                fx.w(THIS + M_SCREEN, 0);
            }
            fx.unwind_from(32, 3);
        }
    );

    // Selection or none, the "next" widgets present or missing, pending entries or none.
    boundary_test!(
        update_next_icons_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_update_next_icons_a,
        0x001a_6ca0,
        128,
        false,
        |fx, seed| {
            for k in 0..4 {
                fx.answer(
                    GET_OBJECT_BY_HASH,
                    k,
                    if seed / (1 + k) % 3 == 0 {
                        0
                    } else {
                        widget(k)
                    },
                );
            }
            if seed % 17 == 3 {
                fx.w(THIS + M_SCREEN, 0);
            }
            session_variant(fx, seed / 6 % 6);
            fx.unwind_from(80, 14);
        }
    );

    // Stale names at every position, the last element (no shifting), none at all; unwinds.
    boundary_test!(
        remove_stale_names_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_remove_stale_names_a,
        0x001a_6e70,
        96,
        false,
        |fx, seed| {
            fx.w(THIS + M_LIST_END, LIST + 4 * (seed % 7));
            session_variant(fx, seed / 7 % 6);
            fx.unwind_from(60, 16);
        }
    );

    // Rows out of range, an unnamed row, each icon decision; unwinds.
    boundary_test!(
        set_row_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_set_row_a,
        0x001a_71b0,
        128,
        false,
        |fx, seed| {
            fx.arg(1, [0, 4, 14, 15, 0x1_0000_0003, 9][seed as usize % 6]);
            fx.arg(
                2,
                [
                    0,
                    u64::from(NAMES + 0x100),
                    wide(NAMES + 0x200, seed),
                    u64::from(NAMES + 0x300),
                ][seed as usize / 6 % 4],
            );
            fx.arg(3, 0x1234_5678_9abc_def0 ^ u64::from(seed));
            for (k, target) in [
                SESSION_HAS_CHALLENGER,
                SESSION_IS_BLOCKED,
                SESSION_HAS_MESSAGE,
            ]
            .into_iter()
            .enumerate()
            {
                fx.answer(target, u32::MAX, u64::from(seed / (24u32 << k as u32) % 2));
            }
            session_variant(fx, seed / 100 % 4);
            fx.unwind_from(64, 9);
        }
    );

    // ---- NetFE widgets, blank screen, popup tables ------------------------------------------

    // Every ping band (and its edges, negative and wide values), all five bars present; slots
    // with wide words; unwinds in the loops.
    boundary_test!(
        set_quality_icons_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_fe_set_quality_icons_a,
        0x001a_ad50,
        160,
        false,
        |fx, seed| {
            let pings = [
                0,
                150,
                200,
                201,
                250,
                299,
                300,
                301,
                399,
                400,
                401,
                499,
                500,
                501,
                1000,
                0xffff_fffb,
                0x1_0000_00ff,
                0x7fff_ffff,
            ];
            fx.arg(
                0,
                [u64::from(SCREEN), 0, 0x1234_0000_0000 | u64::from(SCREEN)]
                    [seed as usize / 18 % 3],
            );
            fx.arg(1, [0, 1, 2, 0xffff_ffff][seed as usize % 4]);
            fx.arg(2, pings[seed as usize % pings.len()]);
            for k in 0..5 {
                fx.answer(GET_OBJECT_BY_HASH, k, widget(k));
            }
            fx.unwind_from(100, 31);
        }
    );

    // The base constructor's answer is ignored, the object is answered whole; wide words.
    boundary_test!(
        fe_screen_blank_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_screen_blank_ctor_a,
        0x001a_bf70,
        24,
        true,
        |fx, seed| {
            fx.arg(1, 0x1111_2222_3333_4444);
            fx.arg(2, wide(ENGINE, seed));
            fx.arg(3, 0x5555_6666_7777_8888);
            fx.unwind_from(12, 2);
        }
    );

    // Screen created (wide), not created, started or not; the start's answer is the result.
    boundary_test!(
        fe_screen_blank_init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_screen_blank_init_a,
        0x001a_bfa8,
        48,
        true,
        |fx, seed| {
            fx.answer(
                CREATE_SCREEN,
                u32::MAX,
                [
                    0,
                    u64::from(SCREEN),
                    0x1_0000_0000 | u64::from(SCREEN),
                    0x1_0000_0000,
                ][seed as usize % 4],
            );
            fx.answer(
                PLAY_FRAME,
                u32::MAX,
                [0, 5, 0x1_2345_6789][seed as usize / 4 % 3],
            );
            fx.mutate(0, THIS + M_ENGINE, ENGINE + 0x100);
            fx.unwind_from(24, 3);
        }
    );

    // The six statistics texts present or missing, no screen; unwinds.
    boundary_test!(
        clear_player_stats_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_fe_clear_player_stats_a,
        0x001a_f930,
        96,
        false,
        |fx, seed| {
            fx.arg(
                0,
                [u64::from(SCREEN), 0, wide(SCREEN, seed)][seed as usize % 3],
            );
            for k in 0..6 {
                fx.answer(
                    GET_OBJECT_BY_HASH,
                    k,
                    if (seed >> k) & 1 == 0 { 0 } else { widget(k) },
                );
            }
            fx.unwind_from(48, 13);
        }
    );

    // Text present or missing, pings from the message; unwinds.
    boundary_test!(
        show_player_conn_quality_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_fe_show_player_conn_quality_a,
        0x001a_fd88,
        48,
        false,
        |fx, seed| {
            fx.arg(0, wide(SCREEN, seed));
            fx.arg(1, wide(MESSAGE, seed + 1));
            fx.answer(GET_OBJECT_BY_HASH, 0, [widget(0), 0][seed as usize % 2]);
            fx.unwind_from(24, 5);
        }
    );

    // The blank screen's second constructor, destructor (whole base answer; wide flags).
    boundary_test!(
        fe_screen_blank_ctor_2_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_screen_blank_ctor_2_a,
        0x001d_e8c8,
        24,
        true,
        |fx, _seed| {
            fx.arg(3, 0x5555_6666_7777_8888);
            fx.unwind_from(12, 2);
        }
    );

    boundary_test!(
        fe_screen_blank_dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_screen_blank_dtor_a,
        0x001d_e918,
        24,
        true,
        |fx, seed| {
            fx.arg(1, [0, 1, 0x1_0000_0001, u64::MAX][seed as usize % 4]);
            fx.arg(2, 0x1111_2222_3333_4444);
            fx.arg(3, 0x5555_6666_7777_8888);
            fx.unwind_from(12, 2);
        }
    );

    // The option table reset (twelve memsets), with its vector copy.
    boundary_test!(
        popup_cfg_reset_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_reset_a,
        0x001c_5630,
        48,
        false,
        |fx, seed| {
            fx.w(POPUP_CFG_DEFAULT_VECTOR, 0x3f80_0000 ^ seed);
            fx.w(POPUP_CFG_DEFAULT_VECTOR + 4, 0x4000_0000 ^ seed);
            fx.w(POPUP_CFG_DEFAULT_VECTOR + 8, 0x4040_0000 ^ seed);
            fx.arg(0, wide(THIS, seed));
            fx.unwind_from(24, 14);
        }
    );

    boundary_test!(
        popup_cfg_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_ctor_a,
        0x001c_55f8,
        24,
        true,
        |fx, _seed| {
            fx.unwind_from(12, 2);
        }
    );

    // A deleting and a non-deleting destructor (flag bit 0), wide flags.
    boundary_test!(
        popup_cfg_dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_dtor_a,
        0x001c_5750,
        32,
        false,
        |fx, seed| {
            fx.arg(
                1,
                [0, 1, 2, 3, 0x1_0000_0001, 0x1_0000_0000][seed as usize % 6],
            );
            fx.unwind_from(16, 2);
        }
    );

    // The option and confirm slots: kinds, wide indices and values.
    macro_rules! slot_test {
        ($name:ident, $old:path, $typed:ident, $entry:expr, $result:expr) => {
            boundary_test!($name, $old, $typed, $entry, 32, $result, |fx, seed| {
                fx.arg(
                    1,
                    [0, 1, 4, 0x1_0000_0003, 0xffff_ffff, 2][seed as usize % 6],
                );
                fx.arg(2, 0x1234_5678_9abc_def0 ^ u64::from(seed));
                fx.arg(3, 0x0fed_cba9_8765_4321 ^ u64::from(seed));
                for i in 0..0x30u32 {
                    fx.w(THIS + 0x20 + 4 * i, 0x1111_1111 * (1 + i % 5));
                }
            });
        };
    }

    slot_test!(
        popup_cfg_set_option_string_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_set_option_string_a,
        0x001c_5780,
        false
    );
    slot_test!(
        popup_cfg_set_option_wide_string_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_set_option_wide_string_a,
        0x001c_57a0,
        false
    );
    slot_test!(
        popup_cfg_set_option_text_id_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_set_option_text_id_a,
        0x001c_57c0,
        false
    );
    slot_test!(
        popup_cfg_get_option_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_get_option_a,
        0x001c_5800,
        true
    );
    slot_test!(
        popup_cfg_set_option_confirm_wide_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_set_option_confirm_wide_a,
        0x001c_5838,
        false
    );
    slot_test!(
        popup_cfg_clear_option_confirm_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_clear_option_confirm_a,
        0x001c_5860,
        false
    );
    slot_test!(
        popup_cfg_set_option_confirm_text_id_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_set_option_confirm_text_id_a,
        0x001c_5878,
        false
    );
    slot_test!(
        popup_cfg_get_option_confirm_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        popup_cfg_get_option_confirm_a,
        0x001c_58d0,
        true
    );

    // ---- n47: bodies with private scratch --------------------------------------------------

    const NAME_CELL: u32 = DATA + 0x1c000;
    const NAME_TEXT: u32 = DATA + 0x1c100;
    const ROOM_SRC: u32 = DATA + 0x1c400;
    const ROOM_OUT: u32 = DATA + 0x1c800;
    const ROOM_NAMES: u32 = DATA + 0x1d000;
    const ROOM_WIDE: u32 = DATA + 0x1d200;

    /// `FindNameStr` runs for real on both sides; its `strcmp` reads only `a0`/`a1`, and `a2`/`a3`
    /// and the float registers are whatever the caller left (stale in the old frame, zero from
    /// the typed bridge).
    fn pending_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        if record[0] as u32 == STRCMP {
            let mut record = *record;
            record[3..].fill(0);
            return fakes::Map::As(record);
        }
        if record[0] as u32 == FIND_NAME_STR {
            // No float arguments, and only `this` and the cell.
            let mut record = *record;
            record[5..].fill(0);
            return fakes::Map::As(record);
        }
        map(c, record)
    }

    // Peer name from the manager (cell with a real shared text) or the pending challenge or
    // none; the pending count of every sign; the session accessor's paths; `FindNameStr`
    // answers of both signs; the text's count 1..3; unwinds in every call.
    boundary_test!(
        find_next_pending_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_messenger_find_next_pending_a,
        0x001a_52b0,
        96,
        false,
        |fx, seed| {
            fx.w(NAME_CELL, NAME_TEXT);
            fx.w(NAME_TEXT - 0xc, [1, 2, 3][seed as usize % 3]);
            fx.w(NAME_TEXT - 8, 2);
            fx.w(NAME_TEXT - 4, 8);
            fx.w(NAME_TEXT, 0x0000_6261);
            session_variant(fx, seed / 4 % 6);
            fx.answer(
                SESSION_PEER_NAME,
                0,
                [0, u64::from(NAME_CELL)][seed as usize / 2 % 2],
            );
            fx.answer(
                SESSION_PENDING_COUNT,
                0,
                [0, 1, 7, u64::MAX][seed as usize / 3 % 4],
            );
            fx.answer(
                SESSION_PENDING_NAME,
                0,
                [0, u64::from(NAME_CELL), 0, u64::from(NAME_CELL)][seed as usize / 5 % 4],
            );
            fx.answer(
                FIND_NAME_STR,
                0,
                [u64::MAX, 0, 3, 0xffff_ffff_0000_0002][seed as usize % 4],
            );
            fx.unwind_from(64, 8);
        },
        pending_map
    );

    fn put_text(fx: &mut Fx, at: u32, text: &[u8]) {
        for (i, &byte) in text.iter().chain(std::iter::once(&0)).enumerate() {
            fx.c.bus.write8(at + i as u32, byte);
        }
    }

    /// `NetFE_FormatRoomName`: the old body's `strcmp`, `UStr_Copy`, `UStr_FromAscii`,
    /// `UIAsciiToUnicode` and `UStr_Cat` are leaf libraries the typed body runs natively over
    /// owned values; their effects (the output buffer) stay compared as RAM.
    fn room_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            0x0041_65a8 | 0x002c_2508 | 0x002c_2540 | 0x0039_7ad8 | 0x002c_2688 => {
                fakes::Map::Drop(0)
            }
            _ => map(c, record),
        }
    }

    // The four built-in names (localised text), other names, no dot, an empty name, a dot first,
    // several dots, names and extensions at and over the buffer limits, a null source; the
    // locale lookup unwinding at the hash and at the call.
    boundary_test!(
        format_room_name_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_fe_format_room_name_a,
        0x001b_25e0,
        96,
        false,
        |fx, seed| {
            let long: Vec<u8> = (0..140).map(|i| b'a' + (i % 20) as u8).collect();
            let mut dotted = vec![b'q'; 127];
            dotted.extend_from_slice(b".ext");
            let mut late = vec![b'z'; 126];
            late.extend_from_slice(b".tail-of-the-name");
            let cases: [&[u8]; 12] = [
                b"elite.rm",
                b"adv.rm",
                b"inter.rm",
                b"begin.rm",
                b"other.rm",
                b"noextension",
                b"",
                b"a.b.c.d",
                b".x",
                &long,
                &dotted,
                &late,
            ];
            for (i, name) in [&b"elite"[..], b"adv", b"inter", b"begin"]
                .into_iter()
                .enumerate()
            {
                put_text(fx, ROOM_NAMES + 0x40 * i as u32, name);
                fx.w(gp(-0x1690 + 4 * i as i32), ROOM_NAMES + 0x40 * i as u32);
            }
            put_text(fx, ROOM_SRC, cases[seed as usize % 12]);
            // The localised text: a wide string.
            for (i, unit) in [0x48u16, 0x69, 0xe9, 0].into_iter().enumerate() {
                fx.c.bus.write16(ROOM_WIDE + 2 * i as u32, unit);
            }
            fx.answer(virtual_target(0x20), 0, u64::from(ROOM_WIDE));
            fx.arg(
                0,
                if seed % 13 == 12 {
                    0
                } else {
                    u64::from(ROOM_SRC)
                },
            );
            fx.arg(1, u64::from(ROOM_OUT));
            fx.unwind_from(72, 2);
        },
        room_map
    );

    // ---- n47 g5: ShowPlayerStats and ShowBuddyPresence ---------------------------------------

    const G5_FONT: u32 = DATA + 0x1e000;
    const G5_GLYPHS: u32 = DATA + 0x1e100;
    const G5_DEFAULT_GLYPH: u32 = DATA + 0x1e700;
    const G5_LABEL: u32 = DATA + 0x1e800;
    const G5_PEER: u32 = DATA + 0x1f000;
    /// The old real formatter's float digit buffer and newlib statics (not compared).
    const G5_SKIP: &[std::ops::Range<u32>] = &[
        // The old real formatter's float digit buffer and its `_dtoa` blocks: `malloc` carves
        // them from the newlib heap that starts at the break below (`end`).
        0x0052_adf0..0x0052_f000,
        // newlib statics and the malloc state (`__malloc_av_`, ...).
        0x0045_4000..0x0045_5000,
        // The rest of the malloc state (`__malloc_av_` bins at 0x455100.., the top pad and
        // `_sbrk`'s current break word at 0x45516c).
        0x0045_5000..0x0045_5200,
        // The old real formatter's callee frames below the compared stack window.
        (crate::difftest::SP - 0x4000)..(crate::difftest::SP - 0x1000),
    ];

    /// The old body's real producers whose work the typed side does in Rust (their entries are
    /// not compared), and the integer-only callees' float registers (stale on the old side,
    /// whatever the last fake left on the typed one).
    fn g5_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            // strcpy, strcat, Font_FindLineBreakW, FormatRoomName and the leaf string libraries.
            0x0041_66f4 | 0x0041_62d0 | 0x0039_2680 | 0x001b_25e0 => fakes::Map::Drop(0),
            _ => match room_map(c, record) {
                fakes::Map::Keep => {
                    let mut record = *record;
                    record[5] = 0;
                    record[6] = 0;
                    fakes::Map::As(record)
                }
                other => other,
            },
        }
    }

    fn put_wide(fx: &mut Fx, at: u32, units: &[u16]) {
        for (i, unit) in units.iter().chain(std::iter::once(&0)).enumerate() {
            fx.c.bus.write16(at + 2 * i as u32, *unit);
        }
    }

    fn wide_str(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    /// A window of widgets `GetObjectByHashName` answers, one per call: bit `k` of `mask` set
    /// means call `k` finds widget `k + 1`.
    fn answer_widgets(fx: &mut Fx, mask: u32, calls: u32) {
        for k in 0..calls {
            let found = if mask >> k & 1 == 1 { widget(1 + k) } else { 0 };
            fx.answer(GET_OBJECT_BY_HASH, k, found);
        }
    }

    // ShowPlayerStats: the five widgets present or missing in every combination class, ranks and
    // counts of both signs and wide, win ratios below, at and above one (and zero games, zero
    // wins), labels with and without text, the opponent's text shared once to three times, the
    // locale lookup and every other call unwinding.
    #[test]
    fn show_player_stats_boundary() {
        fakes::boundary_mapped(
            net_fe_show_player_stats_a,
            128,
            &|c, seed| {
                let mut fx = Fx::new(c, seed, 0x001a_fa60);
                zero_stack(&mut fx);
                fx.w(FOLD_FLAG, 1);
                // `_sbrk`'s break starts at the bss end, as in the game.
                fx.w(0x0045_516c, 0x0052_adf0);
                fx.w(NAME_HOLDER + 0x98, NAME_TEXT);
                fx.w(NAME_TEXT - 0xc, 1 + seed % 3);
                fx.w(NAME_TEXT - 8, 2);
                fx.w(NAME_TEXT - 4, 8);
                fx.w(NAME_TEXT, 0x0000_6261);
                let stats: [(u32, u32, u32, u32); 12] = [
                    (5, 3, 10, 0),
                    (0, 0, 0, 0),
                    (1, 10, 10, 2),
                    (100_000, 7, 3, 5),
                    (u32::MAX, 0xffff_fffb, 4, 1),
                    (2, 0, 5, 0),
                    (7, 5, 0, 3),
                    (3, 1, 3, 9),
                    (0x7fff_ffff, 1, 1_000_000, 1),
                    (9, 0xffff_fffd, 1, 0),
                    (4, 100, 3, 8),
                    (6, 2, 8, 0xffff),
                ];
                let (rank, wins, games, disconnects) = stats[seed as usize % 12];
                fx.w(MESSAGE + 0x14, 0x0a00_0000 + seed);
                for (i, value) in [rank, wins, games, disconnects, 0x1234 + seed]
                    .into_iter()
                    .enumerate()
                {
                    fx.w(MESSAGE + 0x18 + 4 * i as u32, value);
                }
                let labels = ["Rank", "Gam\u{e9}s", "", "W %"];
                put_wide(&mut fx, G5_LABEL, &wide_str(labels[seed as usize / 12 % 4]));
                fx.answer(virtual_target(0x20), u32::MAX, u64::from(G5_LABEL));
                let masks = [
                    0b11111, 0b11111, 0b01111, 0b11110, 0b10101, 0b01010, 0b00000, 0b11011,
                ];
                answer_widgets(&mut fx, masks[seed as usize / 3 % 8], 5);
                fx.arg(0, wide(SCREEN, seed));
                fx.arg(1, wide(MESSAGE, seed / 2));
                fx.unwind_from(64, 30);
            },
            g5_map,
            G5_SKIP,
        );
    }

    /// A small font: printable ASCII by direct index, a default glyph for the rest.
    fn g5_font(fx: &mut Fx, pad: u32) {
        fx.w(G5_FONT, 0x60);
        fx.w(G5_FONT + 4, G5_GLYPHS);
        fx.w(G5_FONT + 8, G5_DEFAULT_GLYPH);
        fx.w(G5_FONT + 0xc, 0x20);
        fx.w(G5_FONT + 0x10, 0x7e);
        fx.w(G5_FONT + 0x28, pad);
        for i in 0..0x60u32 {
            let glyph = G5_GLYPHS + 0xc * i;
            fx.c.bus.write16(glyph, 0x20 + i as u16);
            fx.c.bus.write8(glyph + 2, 3 + (i % 4) as u8);
            fx.c.bus.write8(glyph + 8, 3 + (i % 5) as u8);
            fx.c.bus.write8(glyph + 9, (i % 2) as u8);
        }
        fx.c.bus.write8(G5_DEFAULT_GLYPH + 2, 5);
        fx.c.bus.write8(G5_DEFAULT_GLYPH + 8, 6);
    }

    // ShowBuddyPresence: every state (0..10, past the table, a missing field), mode zero (wrapped
    // line: fits whole / wraps into the status widget, UTF-8 names, glyphs by index, binary
    // search and default), a mode nonzero only in its upper word, other modes; room names known,
    // unknown, without extension, empty and with dots; the screen, the name or the status widget
    // missing; unwinds in every call. The text each setter gets is compared by digest. The old
    // body's reads past a room name without a dot see the zeroed stack window, as the typed
    // side's reads past its owned text.
    #[test]
    fn show_buddy_presence_boundary() {
        fakes::boundary_mapped(
            net_messenger_show_buddy_presence_a,
            416,
            &|c, seed| {
                let mut fx = Fx::new(c, seed, 0x001a_7390);
                zero_stack(&mut fx);
                fx.w(FOLD_FLAG, 1);
                let state = seed % 13;
                // Decorrelated choices from the seed.
                let r = seed.wrapping_mul(2_654_435_761) >> 12;
                let rooms = [
                    "elite.rm",
                    "adv.rm",
                    "inter.rm",
                    "begin.rm",
                    "custom.rm",
                    "noext",
                    "",
                    ".x",
                ];
                let room = rooms[r as usize % 8];
                let mut tags = String::new();
                if state != 12 {
                    tags += &format!("LOCID={state}\n");
                }
                tags += "SSX3ID=7\nSZ1=";
                tags += room;
                tags += "\nSZ2=zz\nSZ3=yy\n";
                let names = [
                    "Rider",
                    "R\u{e9}mi the Long Named Rider",
                    "A B C D E F G",
                    "x",
                ];
                let name = names[r as usize / 8 % 4];
                for (i, byte) in name.bytes().chain(std::iter::once(0)).enumerate() {
                    fx.c.bus.write8(G5_PEER + i as u32, byte);
                }
                for (i, byte) in tags.bytes().chain(std::iter::once(0)).enumerate() {
                    fx.c.bus.write8(G5_PEER + 0x54 + i as u32, byte);
                }
                let modes: [u64; 4] = [1, 0, 0x1_0000_0000, 5];
                let mode = modes[seed as usize / 13 % 4];
                fx.arg(1, u64::from(G5_PEER));
                fx.arg(2, mode);
                let variant = [0, 0, 0, 0, 1, 2, 3, 4][seed as usize / 52 % 8];
                match variant {
                    1 => fx.w(THIS + M_SCREEN, 0),
                    2 => fx.arg(1, 0),
                    _ => {}
                }
                g5_font(&mut fx, [0, 0xc000_0000, 0x3f80_0000][r as usize / 160 % 3]);
                let scale =
                    [0x3f80_0000u32, 0x3e80_0000, 0x4040_0000, 0, 0xbf80_0000][r as usize / 32 % 5];
                // The name widget is the first lookup, the status widget the second.
                let t1 = if mode == 0 || r % 7 != 3 {
                    widget(1)
                } else {
                    0
                };
                let t2 = if variant == 3 { 0 } else { widget(2) };
                fx.answer(GET_OBJECT_BY_HASH, 0, t1);
                fx.answer(GET_OBJECT_BY_HASH, 1, t2);
                fx.w(WIDGETS + 0x200 + 0x50, scale);
                fx.answer(0x003a_04f0, u32::MAX, u64::from(G5_FONT));
                let formats = [
                    "is being challenged by %S",
                    "is challenging %S",
                    "is racing %S",
                ];
                put_wide(&mut fx, G5_LABEL, &wide_str(formats[r as usize / 480 % 3]));
                fx.answer(virtual_target(0x20), u32::MAX, u64::from(G5_LABEL));
                if variant == 4 {
                    fx.w(UNWIND_AT, seed % 9);
                }
            },
            g5_map,
            G5_SKIP,
        );
    }
}
