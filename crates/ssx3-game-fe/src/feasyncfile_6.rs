//! n15 writer 6: the account/login/lobby front-end states (`cFEUseExistingAccount`,
//! `NetConfigAuthPopup`, `cFEStateLobbyMenu`, `cFEStateLogin`), `FE_SetOnlineMode`,
//! `cUITextScroll_TrimAndScroll` and the `cSetupMan` receive stubs.
//!
//! Guest layouts stay where the legacy readers see them (named offsets below). Calls into code
//! that is still register-level go through `call`, which prepares a0..a3 (then t0..t3) from the
//! supplied whole-register values and zeroes the unsupplied a-lanes: every lane the old body left
//! set for a callee that reads it is supplied explicitly, volatile leftovers are not
//! reproduced. The entries of `TYPED` are installed. `cFEStateLobbyMenu_RefreshRoomLists`
//! (0x1be0a8) keeps its three `cBXString` locals (name, base, extension) and the `Left`/`Right`
//! temporaries as owned text values (`ssx3_game_bx::bxstring`'s `*_value` cores).

use crate::abi;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_bx::bxstring::{
    bx_string_alloc_copy_value, bx_string_assign_cstr_value, bx_string_assign_value,
    bx_string_dtor_value, bx_string_temp_to_value,
};
use ssx3_game_sys::wprintf::{OwnedFault, WArg, ustr_sprintf_ascii_checked, ustr_sprintf_checked};

type Call<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Guest layout and callee addresses.
// ---------------------------------------------------------------------------------------------

/// `NetFEState` (base of the account/login/lobby states).
mod state {
    pub const VTABLE: u32 = 0x08;
    pub const KIND: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    pub const KEYBOARD: u32 = 0x69c;
    pub const POPUP: u32 = 0x6a0;
    pub const FIELD_6A8: u32 = 0x6a8;
}

/// `cFEStateNet` popup (`cFEPopupConfirm`) configuration fields.
mod popup {
    pub const CONFIG: u32 = 0xbc;
    pub const TITLE_KIND: u32 = 0xc0;
    pub const TITLE_ID: u32 = 0xc4;
    pub const CHOICE_KIND: u32 = 0xd0;
    pub const CHOICE_ID: u32 = 0xd4;
    pub const EVENT: u32 = 0x150;
    pub const FLAG_164: u32 = 0x164;
    pub const FLAG_168: u32 = 0x168;
    pub const SIZE_180: u32 = 0x180;
}

/// `cFEUseExistingAccount` fields (after the `NetFEState` base).
mod account {
    pub const PASSWORD_TEXT: u32 = 0x6a4;
    pub const MASK: u32 = 0x5c;
    pub const FLAG_6D0: u32 = 0x6d0;
    pub const PENDING_LOGIN: u32 = 0x6d4;
    pub const MODE: u32 = 0x6d8;
    pub const EMAIL: u32 = 0x6dc;
    pub const WIDGET_6E0: u32 = 0x6e0;
}

/// `cUITextScroll` fields.
mod scroll {
    pub const SELECTED: u32 = 0xc4;
    pub const OFFSET: u32 = 0xc6;
    pub const LINES: u32 = 0xc8;
}

const WIDGET_ID: u32 = 0x18;
const WIDGET_HASH: u32 = 0x38;

// gp-relative globals.
const GP_ONLINE_MODE: i32 = -0x1680;
const GP_LOBBY_MAN: i32 = -0xc8;
const GP_BUDDY_MAN: i32 = 0x238;
const GP_APP: i32 = -0x848;
const APP_STRING_TABLE: u32 = 0x8c;
const GP_EMPTY_STRING_SLOT: i32 = 0xda0;
/// `LobbyMan` account fields: name at +0x48, password at +0x4c (C strings, `cBXString`s).
const LOBBY_NAME: u32 = 0x48;
const LOBBY_PASSWORD: u32 = 0x4c;

const ACCOUNT_VTABLE: u32 = 0x0046_9068;
const EMPTY_STRING: u32 = 0x004a_1408;
const OPTION_OK: u32 = 0x0046_1618;

// Callees (register-level code; the old body's `jal` targets).
const STR_HASH: u32 = 0x0031_7670;
const STRLEN: u32 = 0x0041_6810;
const ALLOC_NAMED: u32 = 0x0031_7d70;
const ASSIGN_CSTR: u32 = 0x0031_84e8;
const BXSTRING_DTOR: u32 = 0x0031_8260;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const FIND_OBJECT: u32 = 0x0039_d860;
const PUSH_POPUP: u32 = 0x0039_f290;
const TEXT_SET_STRING: u32 = 0x003a_0c50;
const REMOVE_LINE: u32 = 0x003a_1f90;
const NET_STATE_CTOR: u32 = 0x001a_8500;
const NET_STATE_DTOR: u32 = 0x001a_85d0;
const NET_STATE_INIT: u32 = 0x001a_8768;
const NET_STATE_UPDATE: u32 = 0x001a_8770;
const NET_STATE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
const NET_STATE_GOTO_NEXT: u32 = 0x001a_8a40;
const NET_STATE_HANDLE_NET_EVENT: u32 = 0x001a_8e40;
const NET_STATE_OPEN_KEYBOARD: u32 = 0x001a_9150;
const NET_STATE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
const NET_STATE_MASK_PASSWORD: u32 = 0x001a_98b8;
const NET_STATE_SHOW_POPUP: u32 = 0x001a_9bc0;
const NET_STATE_GET_POPUP: u32 = 0x001a_9c50;
const SELECT_PERSONA_CTOR: u32 = 0x001a_d130;
const ACCOUNT_MEM_CTOR: u32 = 0x001b_6ed0;
const POPUP_CFG_OPTION_TEXT: u32 = 0x001c_57c0;
const KEYBOARD_SET_KEY: u32 = 0x001c_e3c8;
const LOBBY_CONNECT: u32 = 0x0025_b6d8;
const LOBBY_DISCONNECT: u32 = 0x0025_b800;
const LOBBY_LOGIN: u32 = 0x0025_c610;
const LOBBY_SEND_LOST_EMAIL: u32 = 0x0025_c1e0;
const LOBBY_SEND_LOST_NAME: u32 = 0x0025_c3f8;
const BUDDY_CREATE: u32 = 0x0026_0f80;
const BUDDY_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_IS_CONNECTED: u32 = 0x0026_1460;
const ON_KEYBOARD_DONE: u32 = 0x001a_cdd0;
const CHECK_ACCOUNT_NAME: u32 = 0x001a_c360;
const CHECK_PASSWORD: u32 = 0x001a_c2b8;
const CHECK_EMAIL: u32 = 0x001a_c448;
const VALIDATE_FIELDS: u32 = 0x001a_c408;
const ON_ABORT_POPUP: u32 = 0x001a_ca88;
const ON_EMAIL_POPUP: u32 = 0x001a_c9c0;
const ON_LOGIN_POPUP: u32 = 0x001a_cb48;
const ON_SAVE_ANSWER: u32 = 0x001a_ccd0;

// ---------------------------------------------------------------------------------------------
// Helpers.
// ---------------------------------------------------------------------------------------------

/// `base + field` as a guest address (the low word of the register lane).
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`/`addu` result of a lane and a field offset (a sign-extended word).
fn lane(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw field(base)`: the sign-extended word.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw value, field(base)`: the low word of the lane.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// The gp-relative global's address.
fn global(c: &Cpu, offset: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(offset as u32)
}

/// `lw offset(gp)`.
fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let a = global(c, offset);
    c.lw(a)
}

/// `jal target` with whole-register arguments: a0..a3 are set (unsupplied lanes are zero),
/// then t0..t3 for the fifth to eighth argument; the callee's whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Call<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// A gcc 2.9x virtual method: `obj`'s vtable pointer is at `table_field`; slot `slot` is
/// `{ i16 delta; i16; fn }` and is called with `this = obj + delta` then `rest`.
fn vcall(c: &mut Cpu, obj: u64, table_field: u32, slot: u32, rest: &[u64]) -> Call<u64> {
    let table = rd(c, obj, table_field) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    let mut args = vec![sx((obj as u32).wrapping_add(delta))];
    args.extend_from_slice(rest);
    call(c, target, &args)
}

/// `GetHashValue32(name)`: the callee's whole `v0`.
fn hash(c: &mut Cpu, name: u32) -> Call<u64> {
    call(c, STR_HASH, &[name as u64])
}

/// The localized string for the key `name`: the application's string table (at +0x8c of the app
/// global) answers through slot 4 of its vtable (at +4). The delta is read before the hash
/// call and the slot's function after it, as the old bodies did.
fn localized(c: &mut Cpu, name: u32) -> Call<u64> {
    let app = gp_word(c, GP_APP);
    let strings = rd(c, app, APP_STRING_TABLE);
    let table = rd(c, strings, 4) as u32;
    let delta = c.lh(table.wrapping_add(0x20)) as u32;
    let key = hash(c, name)?;
    let target = c.lw(table.wrapping_add(0x24)) as u32;
    call(c, target, &[lane(strings, delta), key])
}

/// `EA_MemAllocNamed(size, name, 0, 0)`.
fn alloc(c: &mut Cpu, size: u32, name: u32) -> Call<u64> {
    call(c, ALLOC_NAMED, &[size as u64, name as u64, 0, 0])
}

/// `cFEStateNet::GetPopup`: the reusable confirmation popup of `this`, its configuration reset.
fn get_popup(c: &mut Cpu, this: u64) -> Call<u64> {
    call(c, NET_STATE_GET_POPUP, &[this])
}

fn show_popup(c: &mut Cpu, this: u64, popup: u64) -> Call<u64> {
    call(c, NET_STATE_SHOW_POPUP, &[this, popup])
}

/// `cFEPopupConfirm::CfgSetOptionTextId(popup + 0xbc, index, text_id)`.
fn popup_option(c: &mut Cpu, popup: u64, index: u64, text_id: u64) -> Call<u64> {
    call(
        c,
        POPUP_CFG_OPTION_TEXT,
        &[lane(popup, popup::CONFIG), index, text_id],
    )
}

/// The one-button message popup the account checks share: GetPopup, one option, the title hash
/// of `title` and the option text `option`, event `kind`, ShowPopup. The stores sit where the
/// old body made them relative to the hash calls.
fn message_popup(c: &mut Cpu, this: u64, title: u32, option: u32, kind: u32) -> Call<()> {
    let popup = get_popup(c, this)?;
    wr(c, popup, popup::CONFIG, 1);
    let title_id = hash(c, title)?;
    wr(c, popup, popup::TITLE_KIND, 3);
    wr(c, popup, popup::TITLE_ID, title_id);
    let option_id = hash(c, option)?;
    popup_option(c, popup, 0, option_id)?;
    wr(c, popup, popup::EVENT, kind as u64);
    show_popup(c, this, popup)?;
    Ok(())
}

/// The "retry/cancel" popup shared by the login answer and the login popup event.
fn retry_popup(c: &mut Cpu, this: u64) -> Call<()> {
    let popup = get_popup(c, this)?;
    wr(c, popup, popup::CONFIG, 2);
    let first = hash(c, 0x0045_dcc8)?;
    popup_option(c, popup, 0, first)?;
    let second = hash(c, 0x0045_fcd8)?;
    popup_option(c, popup, 1, second)?;
    wr(c, popup, popup::EVENT, 0x81e);
    let title_id = hash(c, 0x0046_2d80)?;
    wr(c, popup, popup::FLAG_168, 0);
    wr(c, popup, popup::FLAG_164, 0);
    wr(c, popup, popup::TITLE_ID, title_id);
    wr(c, popup, popup::TITLE_KIND, 3);
    show_popup(c, this, popup)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cUITextScroll / FE_SetOnlineMode.
// ---------------------------------------------------------------------------------------------

/// `cUITextScroll_TrimAndScroll(this, keep, sel, total, pos, sel_index, scroll_to_end, trim)`
/// (0x1a83d8): trims the oldest lines down to `keep` (when `trim`) and clamps the scroller's
/// offset (+0xc6) and selection (+0xc4) to the line count (+0xc8).
#[allow(clippy::too_many_arguments)]
pub fn text_scroll_trim_and_scroll(
    c: &mut Cpu,
    this: u64,
    keep: u64,
    sel: u64,
    total: u64,
    pos: u64,
    sel_index: u64,
    scroll_to_end: u64,
    trim: u64,
) -> Flow {
    if this == 0 {
        return Ok(());
    }
    // `total == pos + 1` is a whole-register compare against the sign-extended sum.
    let to_end = total == lane(pos, 1) || scroll_to_end != 0;
    let at_start = pos < 1;
    let lines = c.lhu(at(this, scroll::LINES)) as u32;
    let excess = lines.wrapping_sub(keep as u32);
    let mut removed = 0u32;
    if (excess as i32) > 0 && trim != 0 {
        for _ in 0..excess {
            call(c, REMOVE_LINE, &[this, 0])?;
        }
        removed = excess;
    }
    if to_end {
        let lines = c.lhu(at(this, scroll::LINES)) as u32;
        let offset = if sel < lines as u64 {
            lines.wrapping_sub(sel as u32)
        } else {
            0
        };
        c.sh(at(this, scroll::OFFSET), offset as u64);
        let lines = c.lhu(at(this, scroll::LINES)) as u32;
        c.sh(at(this, scroll::SELECTED), lines.wrapping_sub(1) as u64);
        return Ok(());
    }
    if at_start {
        c.sh(at(this, scroll::SELECTED), 0);
        c.sh(at(this, scroll::OFFSET), 0);
        return Ok(());
    }
    let new_top = (pos as u32).wrapping_sub(removed);
    let new_sel = (sel_index as u32).wrapping_sub(removed);
    if (new_top as i32) > 0 {
        let offset = if (new_sel as i32) > 0 { new_sel } else { 0 };
        c.sh(at(this, scroll::OFFSET), offset as u64);
        c.sh(at(this, scroll::SELECTED), new_top as u64);
    } else {
        c.sh(at(this, scroll::OFFSET), 0);
        c.sh(at(this, scroll::SELECTED), 0);
    }
    Ok(())
}

/// The buddy session prologue several states share: create the buddy manager when it is missing
/// and reconnect it when it dropped. Answers the buddy global as the old bodies read it next.
fn revive_buddy(c: &mut Cpu) -> Call<u64> {
    if gp_word(c, GP_BUDDY_MAN) == 0 {
        call(c, BUDDY_CREATE, &[])?;
    }
    let buddy = gp_word(c, GP_BUDDY_MAN);
    let connected = call(c, BUDDY_IS_CONNECTED, &[buddy])?;
    let mut buddy = gp_word(c, GP_BUDDY_MAN);
    if connected == 0 {
        let target = gp_word(c, GP_BUDDY_MAN);
        call(c, BUDDY_RECONNECT, &[target])?;
        buddy = gp_word(c, GP_BUDDY_MAN);
    }
    Ok(buddy)
}

/// `LobbyMan_Disconnect(lobby)` when the revived buddy global is still null.
fn disconnect_lobby_without_buddy(c: &mut Cpu, buddy: u64) -> Flow {
    if buddy == 0 {
        let lobby = gp_word(c, GP_LOBBY_MAN);
        call(c, LOBBY_DISCONNECT, &[lobby])?;
    }
    Ok(())
}

/// `FE_SetOnlineMode(on)` (0x1a86e8): remembers the mode; going offline with a connected buddy
/// session reconnects it if needed and then disconnects buddy and lobby.
pub fn fe_set_online_mode(c: &mut Cpu, on: u64) -> Flow {
    let slot = global(c, GP_ONLINE_MODE);
    c.sw(slot, on);
    if on != 0 {
        return Ok(());
    }
    let buddy = gp_word(c, GP_BUDDY_MAN);
    if buddy == 0 {
        return Ok(());
    }
    if call(c, BUDDY_IS_CONNECTED, &[buddy])? == 0 {
        return Ok(());
    }
    let buddy = revive_buddy(c)?;
    disconnect_lobby_without_buddy(c, buddy)?;
    let buddy = gp_word(c, GP_BUDDY_MAN);
    call(c, BUDDY_DISCONNECT, &[buddy])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEUseExistingAccount.
// ---------------------------------------------------------------------------------------------

const HELP_SET_BUTTON: u32 = 0x001d_a510;
const HELP_SET_BUTTON_COUNT: u32 = 0x001d_a528;
const HELP_SET_BODY: u32 = 0x001d_a530;

/// `cFEUseExistingAccount_ctor(this, ui)` (0x1ac010): returns `this`.
pub fn use_existing_account_ctor(c: &mut Cpu, this: u64, ui: u64) -> Call<u64> {
    call(c, NET_STATE_CTOR, &[this, ui, 0])?;
    let empty = gp_word(c, GP_EMPTY_STRING_SLOT);
    wr(c, this, state::VTABLE, ACCOUNT_VTABLE as u64);
    wr(c, this, account::EMAIL, empty);
    wr(c, this, state::KIND, 0x35);
    wr(c, this, account::FLAG_6D0, 0);
    wr(c, this, account::WIDGET_6E0, 0);
    wr(c, this, state::FIELD_6A8, 0);
    Ok(this)
}

/// `cFEUseExistingAccount_dtor(this, flags)` (0x1ac068).
pub fn use_existing_account_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, state::VTABLE, ACCOUNT_VTABLE as u64);
    call(c, BXSTRING_DTOR, &[lane(this, account::EMAIL), 2])?;
    call(c, NET_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEUseExistingAccount_Init(this)` (0x1ac0b8): builds the account screen and clears the
/// remembered account name and password.
pub fn use_existing_account_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_2b20)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let lobby = gp_word(c, GP_LOBBY_MAN);
    call(
        c,
        ASSIGN_CSTR,
        &[lane(lobby, LOBBY_NAME), EMPTY_STRING as u64],
    )?;
    let lobby = gp_word(c, GP_LOBBY_MAN);
    call(
        c,
        ASSIGN_CSTR,
        &[lane(lobby, LOBBY_PASSWORD), EMPTY_STRING as u64],
    )?;
    call(c, NET_STATE_INIT, &[this])?;
    Ok(())
}

/// `cFEUseExistingAccount_Update(this)` (0x1ac150): the base update; the incoming argument
/// lanes pass through to it and its `v0` is the result.
pub fn use_existing_account_update(c: &mut Cpu, a: [u64; 4]) -> Call<u64> {
    call(c, NET_STATE_UPDATE, &a)
}

/// Whether the widget's name hash (+0x38, read before the call) equals the hash of `name`.
fn widget_is(c: &mut Cpu, widget: u64, name: u32) -> Call<bool> {
    let current = rd(c, widget, WIDGET_HASH);
    let wanted = hash(c, name)?;
    Ok(current == wanted)
}

/// `cFEUseExistingAccount_OnWidgetCreated(this, widget)` (0x1ac170): classifies the screen
/// widgets by name hash (field kind at +0x18) and keeps the password text widget.
pub fn use_existing_account_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    if widget_is(c, widget, 0x0046_2b38)? {
        wr(c, widget, WIDGET_ID, 0);
    } else if widget_is(c, widget, 0x0046_2b48)? {
        wr(c, widget, WIDGET_ID, 1);
    } else if widget_is(c, widget, 0x0046_2b58)? {
        wr(c, this, account::WIDGET_6E0, widget);
        wr(c, widget, WIDGET_ID, 2);
        let object = rd(c, this, account::WIDGET_6E0);
        vcall(c, object, state::VTABLE, 0xc8, &[1, object])?;
        let object = rd(c, this, account::WIDGET_6E0);
        vcall(c, object, state::VTABLE, 0x40, &[1, object])?;
    } else if widget_is(c, widget, 0x0046_2b70)? {
        wr(c, widget, WIDGET_ID, 3);
    } else if widget_is(c, widget, 0x0046_2b88)? || widget_is(c, widget, 0x0046_2ba0)? {
        call(c, TEXT_SET_STRING, &[widget, EMPTY_STRING as u64])?;
    } else if widget_is(c, widget, 0x004a_1a80)? {
        wr(c, widget, WIDGET_ID, 4);
    }
    Ok(())
}

/// `cFEUseExistingAccount_CheckPassword(this)` (0x1ac2b8): 1 when the remembered password is
/// not empty, otherwise shows the "enter a password" popup and answers 0.
pub fn use_existing_account_check_password(c: &mut Cpu, this: u64) -> Call<u64> {
    let lobby = gp_word(c, GP_LOBBY_MAN);
    let text = rd(c, lobby, LOBBY_PASSWORD);
    if call(c, STRLEN, &[text])? != 0 {
        return Ok(1);
    }
    message_popup(c, this, 0x0046_2bb0, OPTION_OK, 0x80d)?;
    Ok(0)
}

/// `cFEUseExistingAccount_CheckAccountName(this)` (0x1ac360): as `CheckPassword`, for the name.
pub fn use_existing_account_check_account_name(c: &mut Cpu, this: u64) -> Call<u64> {
    let lobby = gp_word(c, GP_LOBBY_MAN);
    let text = rd(c, lobby, LOBBY_NAME);
    if call(c, STRLEN, &[text])? != 0 {
        return Ok(1);
    }
    message_popup(c, this, 0x0046_2bd0, OPTION_OK, 0x80d)?;
    Ok(0)
}

/// `cFEUseExistingAccount_ValidateFields(this)` (0x1ac408): 1 when the name and the password
/// checks both pass (whole-register tests of their answers).
pub fn use_existing_account_validate_fields(c: &mut Cpu, this: u64) -> Call<u64> {
    let name = call(c, CHECK_ACCOUNT_NAME, &[this])?;
    let mut valid = false;
    if name != 0 {
        valid = call(c, CHECK_PASSWORD, &[this])? != 0;
    }
    Ok(valid as u64)
}

/// `cFEUseExistingAccount_CheckEmail(this)` (0x1ac448): 1 when the email string (a `cBXString`
/// whose length word sits eight bytes before the characters) is not empty.
pub fn use_existing_account_check_email(c: &mut Cpu, this: u64) -> Call<u64> {
    let email = rd(c, this, account::EMAIL);
    let length = c.lw((email as u32).wrapping_sub(8));
    if length != 0 {
        return Ok(1);
    }
    message_popup(c, this, 0x0046_2bf0, OPTION_OK, 0x80d)?;
    Ok(0)
}

/// `cFEUseExistingAccount_v25(this, popup)` (0x1ac4f0): the help popup's text and buttons.
pub fn use_existing_account_v25(c: &mut Cpu, _this: u64, popup: u64) -> Flow {
    call(c, HELP_SET_BUTTON_COUNT, &[popup, 3])?;
    let title = hash(c, 0x0046_2c08)?;
    wr(c, popup, 0x54, title);
    let body = hash(c, 0x0046_2c28)?;
    call(c, HELP_SET_BODY, &[popup, 0, body])?;
    let help = hash(c, 0x0045_fe60)?;
    call(c, HELP_SET_BUTTON, &[popup, 0, help, 3])?;
    let help = hash(c, 0x0046_2c50)?;
    call(c, HELP_SET_BUTTON, &[popup, 1, help, 0])?;
    let help = hash(c, 0x0046_14e8)?;
    call(c, HELP_SET_BUTTON, &[popup, 2, help, 1])?;
    Ok(())
}

/// `cFEUseExistingAccount_OnWidgetNotify(this, widget, notification)` (0x1ac5a8).
pub fn use_existing_account_on_widget_notify(notification: u64) -> u32 {
    if notification ^ 9 == 0 { 0x100 } else { 0x101 }
}

/// `cFEUseExistingAccount_OnWidgetAction(this, item, action)` (0x1ac5c0): accept (5) runs the
/// button of the item (kind at +0x18), 6 opens the account-memory popup, 13 finishes a keyboard
/// entry; anything else goes to the base state.
pub fn use_existing_account_on_widget_action(
    c: &mut Cpu,
    this: u64,
    item: u64,
    action: u64,
) -> Flow {
    match action {
        6 => {
            let memory = alloc(c, 0xb10, 0x0046_2d10)?;
            let engine = rd(c, this, state::ENGINE);
            let popup = call(c, ACCOUNT_MEM_CTOR, &[memory, engine, this, 0, 0, 0])?;
            wr(c, popup, WIDGET_ID, 0x832);
            push_account_popup(c, this, popup)?;
        }
        5 => match rd(c, item, WIDGET_ID) as u32 {
            4 => {
                if call(c, VALIDATE_FIELDS, &[this])? != 0 {
                    message_popup(c, this, 0x0046_2c70, 0x0046_2c88, 0x80e)?;
                    start_login(c, this, 4)?;
                }
            }
            2 => {
                if call(c, CHECK_ACCOUNT_NAME, &[this])? != 0 {
                    let popup = get_popup(c, this)?;
                    wr(c, popup, popup::CONFIG, 0);
                    let title = hash(c, 0x0046_2c98)?;
                    wr(c, popup, popup::FLAG_164, 0);
                    wr(c, popup, popup::TITLE_ID, title);
                    wr(c, popup, popup::TITLE_KIND, 3);
                    wr(c, popup, popup::EVENT, 0x812);
                    call(c, NET_STATE_SHOW_POPUP, &[this, popup, 3])?;
                    start_login(c, this, 2)?;
                }
            }
            3 => {
                let popup = get_popup(c, this)?;
                wr(c, popup, popup::SIZE_180, 0x32);
                wr(c, popup, popup::CONFIG, u32::MAX as u64);
                let first = hash(c, 0x0046_2cb8)?;
                wr(c, popup, popup::TITLE_KIND, 3);
                wr(c, popup, popup::TITLE_ID, first);
                let second = hash(c, 0x0046_2cd0)?;
                wr(c, popup, popup::CHOICE_KIND, 3);
                wr(c, popup, popup::CHOICE_ID, second);
                let option = hash(c, OPTION_OK)?;
                popup_option(c, popup, 0, option)?;
                wr(c, popup, popup::EVENT, 0x80f);
                show_popup(c, this, popup)?;
            }
            0 => edit_field(c, this, 0x0046_2b88, LOBBY_NAME, 0x0046_2ce8, 0, 6)?,
            1 => edit_field(c, this, 0x0046_2ba0, LOBBY_PASSWORD, 0x0046_2d00, 1, 7)?,
            _ => {}
        },
        13 => {
            call(c, ON_KEYBOARD_DONE, &[this])?;
        }
        _ => {
            call(c, NET_STATE_ON_WIDGET_ACTION, &[this, item, action])?;
        }
    }
    Ok(())
}

/// The accept button's tail: remember the login mode and start connecting.
fn start_login(c: &mut Cpu, this: u64, mode: u64) -> Flow {
    let lobby = gp_word(c, GP_LOBBY_MAN);
    wr(c, this, account::MODE, mode);
    call(c, LOBBY_CONNECT, &[lobby, 0])?;
    Ok(())
}

/// Pushes the popup state onto the screen's popup list (`screen+0xd0 -> +0x10`, list at +0x18).
fn push_account_popup(c: &mut Cpu, this: u64, popup: u64) -> Flow {
    let screen = rd(c, this, state::SCREEN);
    let owner = rd(c, screen, 0xd0);
    let list = rd(c, owner, 0x10);
    call(c, PUSH_POPUP, &[lane(list, 0x18), popup])?;
    Ok(())
}

/// The name/password buttons: the keyboard popup for the text widget `widget_name` with the
/// current text of the lobby field `lobby_field`, then the key-enable setup.
fn edit_field(
    c: &mut Cpu,
    this: u64,
    widget_name: u32,
    lobby_field: u32,
    prompt: u32,
    mode: u64,
    keyboard_kind: u64,
) -> Flow {
    let name = hash(c, widget_name)?;
    let screen = rd(c, this, state::SCREEN);
    let object = call(c, FIND_OBJECT, &[screen, name])?;
    if object == 0 {
        return Ok(());
    }
    let lobby = gp_word(c, GP_LOBBY_MAN);
    let current = rd(c, lobby, lobby_field);
    let prompt = hash(c, prompt)?;
    call(
        c,
        NET_STATE_OPEN_KEYBOARD,
        &[this, object, prompt, current, mode, keyboard_kind, 0x10],
    )?;
    if mode == 0 {
        let keyboard = rd(c, this, state::KEYBOARD);
        wr(c, keyboard, 0x58, 1);
        let keyboard = rd(c, this, state::KEYBOARD);
        call(c, KEYBOARD_SET_KEY, &[keyboard, 0x4b, 1, 2])?;
    }
    let keyboard = rd(c, this, state::KEYBOARD);
    call(c, KEYBOARD_SET_KEY, &[keyboard, 0x35, 0, 2])?;
    Ok(())
}

/// `cFEUseExistingAccount_OnChildEvent(this, child, kind)` (0x1ac920): routes the popup events
/// by the child's kind word; the callee's `v0` is the result.
pub fn use_existing_account_on_child_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    kind: u64,
) -> Call<u64> {
    let target = match rd(c, child, WIDGET_ID) {
        0x80e => ON_ABORT_POPUP,
        0x80f => ON_EMAIL_POPUP,
        0x81e => ON_SAVE_ANSWER,
        0x82c => ON_LOGIN_POPUP,
        _ => NET_STATE_ON_CHILD_EVENT,
    };
    call(c, target, &[this, child, kind])
}

/// `cFEUseExistingAccount_OnEmailPopupEvent(this, child, kind)` (0x1ac9c0).
pub fn use_existing_account_on_email_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    kind: u64,
) -> Flow {
    if kind != 0xf {
        call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        return Ok(());
    }
    call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0xf])?;
    let text = rd(c, child, 0x2b0);
    call(c, ASSIGN_CSTR, &[lane(this, account::EMAIL), text])?;
    let popup = get_popup(c, this)?;
    wr(c, popup, popup::CONFIG, 0);
    let title = hash(c, 0x0046_2d48)?;
    wr(c, popup, popup::TITLE_KIND, 3);
    wr(c, popup, popup::FLAG_164, 0);
    wr(c, popup, popup::TITLE_ID, title);
    wr(c, popup, popup::EVENT, 0x810);
    show_popup(c, this, popup)?;
    if call(c, CHECK_EMAIL, &[this])? != 0 {
        start_login(c, this, 3)?;
    }
    Ok(())
}

/// The buddy/lobby reconnect-and-disconnect sequence of the abort popups.
fn drop_online_session(c: &mut Cpu) -> Flow {
    let buddy = revive_buddy(c)?;
    disconnect_lobby_without_buddy(c, buddy)?;
    let buddy = gp_word(c, GP_BUDDY_MAN);
    call(c, BUDDY_DISCONNECT, &[buddy])?;
    let lobby = gp_word(c, GP_LOBBY_MAN);
    call(c, LOBBY_DISCONNECT, &[lobby])?;
    Ok(())
}

/// `cFEUseExistingAccount_OnAbortPopupEvent(this, child, kind)` (0x1aca88): a close (15) or
/// cancel (20) drops the online session before the base handling.
pub fn use_existing_account_on_abort_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    kind: u64,
) -> Flow {
    if kind == 0xf || kind == 0x14 {
        drop_online_session(c)?;
    }
    call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
    Ok(())
}

/// `cFEUseExistingAccount_OnLoginPopupEvent(this, child, kind)` (0x1acb48).
pub fn use_existing_account_on_login_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    kind: u64,
) -> Flow {
    match kind {
        0xf | 0x10 => {
            wr(c, this, account::PENDING_LOGIN, 0);
            call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
            let memory = alloc(c, 0x6d8, 0x0046_2d68)?;
            let engine = rd(c, this, state::ENGINE);
            let persona = call(c, SELECT_PERSONA_CTOR, &[memory, engine])?;
            call(c, NET_STATE_GOTO_NEXT, &[this, persona])?;
        }
        0x11 => {
            wr(c, this, account::PENDING_LOGIN, 1);
            call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0x11])?;
        }
        0x16 => {
            if rd(c, this, account::PENDING_LOGIN) != 0 {
                retry_popup(c, this)?;
            }
            wr(c, this, account::PENDING_LOGIN, 0);
            call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0x16])?;
        }
        _ => {
            call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        }
    }
    Ok(())
}

/// `cFEUseExistingAccount_OnSaveAccountAnswer(this, child, kind)` (0x1accd0).
pub fn use_existing_account_on_save_account_answer(
    c: &mut Cpu,
    this: u64,
    child: u64,
    kind: u64,
) -> Flow {
    match kind {
        0xf => {
            call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0xf])?;
            let memory = alloc(c, 0xb10, 0x0046_2d10)?;
            let lobby = gp_word(c, GP_LOBBY_MAN);
            let engine = rd(c, this, state::ENGINE);
            let password = rd(c, lobby, LOBBY_PASSWORD);
            let name = rd(c, lobby, LOBBY_NAME);
            let popup = call(
                c,
                ACCOUNT_MEM_CTOR,
                &[memory, engine, this, 1, name, password],
            )?;
            wr(c, popup, WIDGET_ID, 0x82c);
            push_account_popup(c, this, popup)?;
        }
        0x10 | 0x14 => {
            let memory = alloc(c, 0x6d8, 0x0046_2d68)?;
            let engine = rd(c, this, state::ENGINE);
            let persona = call(c, SELECT_PERSONA_CTOR, &[memory, engine])?;
            call(c, NET_STATE_GOTO_NEXT, &[this, persona])?;
        }
        _ => {
            call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        }
    }
    Ok(())
}

/// `cFEUseExistingAccount_OnKeyboardDone(this)` (0x1acdd0): copies the finished keyboard text
/// into the name (kind 6) or password (kind 7) field and its widget.
pub fn use_existing_account_on_keyboard_done(c: &mut Cpu, this: u64) -> Flow {
    let keyboard = rd(c, this, state::KEYBOARD);
    match rd(c, keyboard, WIDGET_ID) {
        6 => {
            let text = lane(keyboard, 0x74);
            let name = hash(c, 0x0046_2b88)?;
            let screen = rd(c, this, state::SCREEN);
            let object = call(c, FIND_OBJECT, &[screen, name])?;
            if object != 0 {
                call(c, TEXT_SET_STRING, &[object, text])?;
            }
            let length = call(c, STRLEN, &[text])?;
            let widget = rd(c, this, account::WIDGET_6E0);
            let hidden = if length == 0 { 1 } else { 0 };
            vcall(c, widget, state::VTABLE, 0x40, &[hidden, widget])?;
            let lobby = gp_word(c, GP_LOBBY_MAN);
            call(c, ASSIGN_CSTR, &[lane(lobby, LOBBY_NAME), text])?;
        }
        7 => {
            let text = lane(keyboard, 0x74);
            let name = hash(c, 0x0046_2ba0)?;
            let screen = rd(c, this, state::SCREEN);
            let object = call(c, FIND_OBJECT, &[screen, name])?;
            if object != 0 {
                call(c, NET_STATE_MASK_PASSWORD, &[this, text])?;
                let mask_text = rd(c, this, account::PASSWORD_TEXT);
                call(c, TEXT_SET_STRING, &[mask_text, lane(this, account::MASK)])?;
            }
            let lobby = gp_word(c, GP_LOBBY_MAN);
            call(c, ASSIGN_CSTR, &[lane(lobby, LOBBY_PASSWORD), text])?;
        }
        _ => {}
    }
    Ok(())
}

/// `cFEUseExistingAccount_v31(this, id, a2)` (0x1acef8): the net-event handler. 0xc9 continues
/// the pending login mode, 0xcf/0xd2 report an error, 0xd4 offers a retry; other ids are the
/// base handler's, whose result is returned.
pub fn use_existing_account_v31(c: &mut Cpu, this: u64, id: u64, a2: u64) -> Call<u64> {
    match id {
        0xc9 => {
            match rd(c, this, account::MODE) {
                3 => {
                    let lobby = gp_word(c, GP_LOBBY_MAN);
                    let email = rd(c, this, account::EMAIL);
                    call(c, LOBBY_SEND_LOST_EMAIL, &[lobby, email])?;
                }
                2 => {
                    let lobby = gp_word(c, GP_LOBBY_MAN);
                    let name = rd(c, lobby, LOBBY_NAME);
                    call(c, LOBBY_SEND_LOST_NAME, &[lobby, name])?;
                }
                4 => {
                    let lobby = gp_word(c, GP_LOBBY_MAN);
                    call(c, LOBBY_LOGIN, &[lobby])?;
                }
                _ => {}
            }
            Ok(0)
        }
        0xcf => {
            message_popup(c, this, 0x0046_2d98, OPTION_OK, 0x811)?;
            Ok(0)
        }
        0xd2 => {
            message_popup(c, this, 0x0046_2db0, OPTION_OK, 0x813)?;
            Ok(0)
        }
        0xd4 => {
            retry_popup(c, this)?;
            Ok(0)
        }
        _ => call(c, NET_STATE_HANDLE_NET_EVENT, &[this, id, a2]),
    }
}

// ---------------------------------------------------------------------------------------------
// NetConfigAuthPopup.
// ---------------------------------------------------------------------------------------------

/// `NetConfigAuthPopup` fields (after the `NetFEState` base).
mod auth_popup {
    pub const PARENT: u32 = 0x20;
    pub const DNAS: u32 = 0x6d0;
    pub const TITLE: u32 = 0x6d4;
    pub const HIDDEN_A: u32 = 0x6d8;
    pub const HIDDEN_B: u32 = 0x6dc;
    pub const HIDDEN_C: u32 = 0x6e0;
    pub const PHASE: u32 = 0x6e4;
    pub const FIELD_6F4: u32 = 0x6f4;
    pub const FIELD_6F8: u32 = 0x6f8;
    pub const BUFFER: u32 = 0x6fc;
}

/// The DNAS authentication object (`cFEStateAuthDNASCreate` data) the popup drives.
mod dnas {
    pub const STATE: u32 = 0;
    pub const RESULT: u32 = 0x14;
    pub const HAS_ACCOUNT: u32 = 0x1c;
    pub const USER: u32 = 0x450;
    pub const PASSWORD: u32 = 0x650;
    pub const EXTRA: u32 = 0x850;
}

/// The parent state's account strings (heap `UStr`s the popup replaces).
mod parent {
    pub const USER: u32 = 0x710;
    pub const PASSWORD: u32 = 0x714;
    pub const EXTRA: u32 = 0x718;
}

const AUTH_POPUP_VTABLE: u32 = 0x0046_89f0;
const PROFILE_FLAGS: u32 = 0x0053_5610;
const MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const USTR_LEN: u32 = 0x003d_bca0;
const USTR_CPY: u32 = 0x003d_be20;
const TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
const DNAS_CTOR: u32 = 0x0025_61b8;
const DNAS_DTOR: u32 = 0x0025_61e0;
const DNAS_START: u32 = 0x0025_6258;
const DNAS_BEGIN_AUTH: u32 = 0x0025_62d0;
const DNAS_FREE_BUFFERS: u32 = 0x0025_63a8;
const DNAS_UPDATE: u32 = 0x0025_63f8;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const USTR_BUFFER_NAME: u32 = 0x0046_4220;
const POPUP_EVENT_SLOT: u32 = 0x88;
const SET_VISIBLE_SLOT: u32 = 0x48;

/// `operator new[](bytes, name, 0x100, 0)`.
fn new_buffer(c: &mut Cpu, bytes: u64) -> Call<u64> {
    call(
        c,
        OPERATOR_NEW_NAMED,
        &[bytes, USTR_BUFFER_NAME as u64, 0x100, 0],
    )
}

/// `NetConfigAuthPopup_ctor(this, a1, a2)` (0x1b6288): returns `this`. The status buffer holds
/// the localized title (`(length + 5)` UTF-16 units).
pub fn net_config_auth_popup_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Call<u64> {
    call(c, NET_STATE_CTOR, &[this, a1, a2])?;
    wr(c, this, auth_popup::FIELD_6F4, 2);
    wr(c, this, state::KIND, 0x44);
    wr(c, this, state::VTABLE, AUTH_POPUP_VTABLE as u64);
    wr(c, this, auth_popup::FIELD_6F8, 0x1e);
    wr(c, this, auth_popup::DNAS, 0);
    wr(c, this, auth_popup::TITLE, 0);
    wr(c, this, auth_popup::PHASE, 0);
    wr(c, this, auth_popup::BUFFER, 0);
    let text = localized(c, 0x0046_4208)?;
    let length = call(c, USTR_LEN, &[text])?;
    let old = rd(c, this, auth_popup::BUFFER);
    if old != 0 {
        call(c, MEM_FREE, &[old])?;
        wr(c, this, auth_popup::BUFFER, 0);
    }
    let bytes = sx((length as u32).wrapping_add(5).wrapping_shl(1));
    let buffer = new_buffer(c, bytes)?;
    wr(c, this, auth_popup::BUFFER, buffer);
    wr(c, this, state::FIELD_6A8, 0);
    Ok(this)
}

/// `NetConfigAuthPopup_dtor(this, flags)` (0x1b6368).
pub fn net_config_auth_popup_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, state::VTABLE, AUTH_POPUP_VTABLE as u64);
    let auth = rd(c, this, auth_popup::DNAS);
    if auth != 0 {
        call(c, DNAS_FREE_BUFFERS, &[auth])?;
        let auth = rd(c, this, auth_popup::DNAS);
        if auth != 0 {
            call(c, DNAS_DTOR, &[auth, 3])?;
        }
    }
    let buffer = rd(c, this, auth_popup::BUFFER);
    if buffer != 0 {
        call(c, MEM_FREE, &[buffer])?;
        wr(c, this, auth_popup::BUFFER, 0);
    }
    call(c, NET_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `NetConfigAuthPopup_Init(this)` (0x1b63e8): the DNAS screen, its status widget hidden, and
/// the authentication object started in the profile's network mode (bits 22..24 of the profile
/// flags word, anything above 3 meaning 0).
pub fn net_config_auth_popup_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_4238)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
        let name = hash(c, 0x0046_4250)?;
        let screen = rd(c, this, state::SCREEN);
        let object = call(c, FIND_OBJECT, &[screen, name])?;
        if object != 0 {
            vcall(c, object, state::VTABLE, SET_VISIBLE_SLOT, &[0, object])?;
        }
    }
    let memory = call(c, ALLOC_NAMED, &[0xa50, 0x0046_4260u32 as u64, 0x100, 0])?;
    let auth = call(c, DNAS_CTOR, &[memory])?;
    wr(c, this, auth_popup::DNAS, auth);
    wr(c, this, auth_popup::PHASE, 1);
    let library = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[library, 4])?;
    let flags = c.lw(PROFILE_FLAGS) as u32;
    let mode = match (flags >> 22) & 7 {
        mode @ 0..=3 => mode as u64,
        _ => 0,
    };
    let auth = rd(c, this, auth_popup::DNAS);
    call(c, DNAS_START, &[auth, mode])?;
    Ok(())
}

/// `NetConfigAuthPopup_OnWidgetCreated(this, widget)` (0x1b65c0): keeps the status text widgets
/// and hides all but the title.
pub fn net_config_auth_popup_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    if widget_is(c, widget, 0x0046_31e8)? {
        wr(c, this, auth_popup::HIDDEN_A, widget);
        vcall(c, widget, state::VTABLE, SET_VISIBLE_SLOT, &[0])?;
    } else if widget_is(c, widget, 0x0046_4278)? {
        wr(c, this, auth_popup::TITLE, widget);
        let title = hash(c, 0x0046_4288)?;
        let text = rd(c, this, auth_popup::TITLE);
        call(c, TEXT_SET_TEXT_ID, &[text, title])?;
    } else if widget_is(c, widget, 0x004a_1ba0)? {
        wr(c, this, auth_popup::HIDDEN_B, widget);
        vcall(c, widget, state::VTABLE, SET_VISIBLE_SLOT, &[0])?;
    } else if widget_is(c, widget, 0x0046_42a0)? {
        wr(c, this, auth_popup::HIDDEN_C, widget);
        vcall(c, widget, state::VTABLE, SET_VISIBLE_SLOT, &[0])?;
    }
    Ok(())
}

/// `NetConfigAuthPopup_HandleInput(this, input)` (0x1b66b8): while waiting for the answer
/// (phase 2) a press of either of the input's virtual buttons (slots 5 and 6) cancels it.
/// Always 1.
pub fn net_config_auth_popup_handle_input(c: &mut Cpu, this: u64, input: u64) -> Call<u64> {
    if rd(c, this, auth_popup::PHASE) == 2 {
        let mut pressed = vcall(c, input, state::VTABLE, 0x28, &[])? != 0;
        if !pressed {
            pressed = vcall(c, input, state::VTABLE, 0x30, &[])? != 0;
        }
        if pressed {
            let auth = rd(c, this, auth_popup::DNAS);
            wr(c, auth, dnas::RESULT, 1);
            wr(c, this, auth_popup::PHASE, 4);
        }
    }
    Ok(1)
}

/// `NetConfigAuthPopup_v24(this, a1, a2)` (0x1b6740): forwards to slot 0x18 (+0xc0) of the
/// parent state at +0x20 (which is also passed as the fourth argument); its `v0` is the result.
pub fn net_config_auth_popup_v24(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Call<u64> {
    let parent = rd(c, this, auth_popup::PARENT);
    vcall(c, parent, state::VTABLE, 0xc0, &[a1, a2, parent])
}

/// `NetConfigAuthPopup_OnWidgetAction(this, item, action)` (0x1b6770): everything but 13 goes to
/// the base state.
pub fn net_config_auth_popup_on_widget_action(
    c: &mut Cpu,
    this: u64,
    item: u64,
    action: u64,
) -> Flow {
    if action != 0xd {
        call(c, NET_STATE_ON_WIDGET_ACTION, &[this, item, action])?;
    }
    Ok(())
}

/// Tells the parent state (+0x20) that the popup finished with `event` (slot 0x11, +0x88): the
/// receiver is passed again as a3, `this` as the first argument.
fn parent_popup_event(c: &mut Cpu, this: u64, event: u64) -> Flow {
    let parent = rd(c, this, auth_popup::PARENT);
    vcall(
        c,
        parent,
        state::VTABLE,
        POPUP_EVENT_SLOT,
        &[this, event, parent],
    )?;
    Ok(())
}

/// `NetConfigAuthPopup_Update(this)` (0x1b6798): the authentication phases. Phase 1 waits for
/// the DNAS object (state >= 3), shows the widgets and begins; phase 2 waits for state 5; phase
/// 3 hands the account strings to the parent (or reports failure); phase 4 reports the cancel.
/// Then the DNAS object and the base state update.
pub fn net_config_auth_popup_update(c: &mut Cpu, this: u64) -> Flow {
    match rd(c, this, auth_popup::PHASE) {
        1 => {
            let auth = rd(c, this, auth_popup::DNAS);
            if (rd(c, auth, dnas::STATE) as i32) >= 3 {
                for field in [
                    auth_popup::HIDDEN_A,
                    auth_popup::HIDDEN_B,
                    auth_popup::HIDDEN_C,
                    auth_popup::TITLE,
                ] {
                    let widget = rd(c, this, field);
                    vcall(c, widget, state::VTABLE, SET_VISIBLE_SLOT, &[1, widget])?;
                }
                let title = hash(c, 0x0046_4208)?;
                let text = rd(c, this, auth_popup::TITLE);
                call(c, TEXT_SET_TEXT_ID, &[text, title])?;
                let name = hash(c, 0x0046_4250)?;
                let screen = rd(c, this, state::SCREEN);
                let object = call(c, FIND_OBJECT, &[screen, name])?;
                if object != 0 {
                    vcall(c, object, state::VTABLE, SET_VISIBLE_SLOT, &[1, object])?;
                }
                wr(c, this, auth_popup::PHASE, 2);
                let auth = rd(c, this, auth_popup::DNAS);
                call(c, DNAS_BEGIN_AUTH, &[auth])?;
            }
        }
        2 => {
            let auth = rd(c, this, auth_popup::DNAS);
            if rd(c, auth, dnas::STATE) == 5 {
                wr(c, this, auth_popup::PHASE, 3);
            }
        }
        3 => {
            let auth = rd(c, this, auth_popup::DNAS);
            if rd(c, auth, dnas::HAS_ACCOUNT) != 0 {
                let user = lane(auth, dnas::USER);
                let password = lane(auth, dnas::PASSWORD);
                let extra = lane(auth, dnas::EXTRA);
                let parent = rd(c, this, auth_popup::PARENT);
                let old = rd(c, parent, parent::USER);
                if old != 0 {
                    call(c, MEM_FREE, &[old])?;
                    wr(c, parent, parent::USER, 0);
                }
                let length = call(c, USTR_LEN, &[user])?;
                let bytes = sx((length as u32).wrapping_add(1).wrapping_shl(1));
                let first = new_buffer(c, bytes)?;
                let old = rd(c, parent, parent::PASSWORD);
                wr(c, parent, parent::USER, first);
                if old != 0 {
                    call(c, MEM_FREE, &[old])?;
                    wr(c, parent, parent::PASSWORD, 0);
                }
                let length = call(c, USTR_LEN, &[password])?;
                let bytes = sx((length as u32).wrapping_add(1).wrapping_shl(1));
                let second = new_buffer(c, bytes)?;
                let old = rd(c, parent, parent::EXTRA);
                wr(c, parent, parent::PASSWORD, second);
                if old != 0 {
                    call(c, MEM_FREE, &[old])?;
                    wr(c, parent, parent::EXTRA, 0);
                }
                let length = call(c, USTR_LEN, &[extra])?;
                let bytes = sx((length as u32).wrapping_add(1).wrapping_shl(1));
                let third = new_buffer(c, bytes)?;
                let destination = rd(c, parent, parent::USER);
                wr(c, parent, parent::EXTRA, third);
                call(c, USTR_CPY, &[destination, user])?;
                let destination = rd(c, parent, parent::PASSWORD);
                call(c, USTR_CPY, &[destination, password])?;
                let destination = rd(c, parent, parent::EXTRA);
                call(c, USTR_CPY, &[destination, extra])?;
                parent_popup_event(c, this, 0x10)?;
            } else {
                parent_popup_event(c, this, 0xf)?;
            }
        }
        4 => {
            let auth = rd(c, this, auth_popup::DNAS);
            if rd(c, auth, dnas::STATE) == 5 {
                parent_popup_event(c, this, 0x14)?;
            }
        }
        _ => {}
    }
    let auth = rd(c, this, auth_popup::DNAS);
    call(c, DNAS_UPDATE, &[auth])?;
    call(c, NET_STATE_UPDATE, &[this])?;
    Ok(())
}

/// `NetConfigAuthPopup_OnWidgetNotify(this, widget, key)` (0x1b6a90): keys 8 and 9 answer 0x100.
pub fn net_config_auth_popup_on_widget_notify(key: u64) -> u32 {
    if (8..10).contains(&key) { 0x100 } else { 0x101 }
}

/// `NetConfigAuthPopup_TransitionIn/TransitionOut` (0x1e0c10, 0x1e0c18): always 1.
pub fn net_config_auth_popup_transition() -> u32 {
    1
}

/// `NetConfigAuthPopup_v29` (0x1e0c28): always 0.
pub fn net_config_auth_popup_v29() -> u32 {
    0
}

// ---------------------------------------------------------------------------------------------
// cFEStateLobbyMenu.
//
// RefreshRoomLists (0x1be0a8) holds its `cBXString` locals as owned text values.
// UpdatePlayersInRoom (0x1be3a8) and FillPlayerList (0x1be540) format the localized "players
// in room" text into an owned value for the wide text setter.
// ---------------------------------------------------------------------------------------------

/// `cFEStateLobbyMenu` fields (after the `NetFEState` base).
mod lobby {
    pub const MENU: u32 = 0x6d0;
    pub const TABS: u32 = 0x6d4;
    pub const COUNT_TEXT: u32 = 0x704;
    pub const LISTS: u32 = 0x708;
    pub const IDS: u32 = 0x718;
    pub const ARROW_UP: u32 = 0x728;
    pub const ARROW_DOWN: u32 = 0x72c;
    pub const TAB_GROUP: u32 = 0x730;
    pub const EMPTY_TEXT: u32 = 0x740;
    pub const SELECTED_VALUE: u32 = 0x750;
    pub const CHANGED: u32 = 0x760;
    pub const CURRENT_TAB: u32 = 0x764;
    pub const ROOM_VALUE: u32 = 0x768;
    pub const DEFAULT_NAME: u32 = 0x76c;
    pub const NEEDS_PASSWORD: u32 = 0x770;
    pub const ROOM_ID: u32 = 0x774;
    pub const FIRST_PLAYER: u32 = 0x778;
    pub const PLAYER_TOTAL: u32 = 0x77c;
    pub const MESSAGE_BUFFER: u32 = 0x780;
    pub const ROOM_NAME: u32 = 0xb80;
    pub const ROWS: u32 = 0x6d8;
    pub const ROW_COUNT: u32 = 10;
    pub const LIST_COUNT: u32 = 4;
    /// A room list box's entry count (a byte).
    pub const BOX_ENTRIES: u32 = 0x318;
    /// A room list box's selected value byte.
    pub const BOX_VALUE: u32 = 0x319;
}

const LOBBY_VTABLE: u32 = 0x0046_a7f8;
const LIST_GET_VALUE: u32 = 0x0039_a738;
const LIST_GET_DATA: u32 = 0x0039_a708;
const LIST_SET_SELECTION: u32 = 0x0039_a7a8;
const MENU_SET_SELECTION: u32 = 0x0039_b960;
const MENU_SET_NAV: u32 = 0x0039_ab00;
const MENU_RESET_SCROLL: u32 = 0x0039_b760;
const LOBBY_ROOM_FLAGGED: u32 = 0x0025_f180;
const LOBBY_PEEK_ROOM: u32 = 0x0025_d770;
const LOBBY_MOVE_TO_INDEX: u32 = 0x0025_d800;
const LOBBY_MOVE_TO_ROOM: u32 = 0x0025_d860;
const LOBBY_ROOM_NAME: u32 = 0x0025_f150;
const LOBBY_CREATE_ROOM: u32 = 0x0025_dac0;
const BUDDY_SET_PRESENCE: u32 = 0x0026_2768;
const OPEN_MESSENGER: u32 = 0x001a_9b58;
const ONLINE_MAIN_MENU_CTOR: u32 = 0x001b_fbb8;
const CREATE_ROOM_POPUP_CTOR: u32 = 0x001b_e7d8;
const CHAT_ROOM_CTOR: u32 = 0x001b_1f88;
const USTR_SPRINTF: u32 = 0x002c_26d0;
const LOBBY_REFRESH_ROOM_LISTS: u32 = 0x001b_e0a8;
const LOBBY_ROOM_COUNT: u32 = 0x0025_f120;
const LIST_CLEAR: u32 = 0x0039_a670;
const LIST_ADD_ASCII: u32 = 0x0039_a3f8;
const LIST_ADD_STRING_ID: u32 = 0x0039_a568;
const STRCMP: u32 = 0x0041_65a8;
const STRCHR: u32 = 0x0041_6404;
const LOBBY_UPDATE_ARROWS: u32 = 0x001b_e720;
const LOBBY_UPDATE_PLAYERS: u32 = 0x001b_e3a8;
const LOBBY_REFRESH_PLAYERS: u32 = 0x001b_e510;
const LOBBY_FILL_PLAYERS: u32 = 0x001b_e540;
const LOBBY_SHOW_ROOM_TAB: u32 = 0x001b_df60;
const LOBBY_CLAMP_SELECTIONS: u32 = 0x001b_e038;
const LOBBY_ENTER_ROOM: u32 = 0x001b_d460;
const LOBBY_REQUEST_JOIN: u32 = 0x001b_d540;
const LOBBY_CREATE_ROOM_FN: u32 = 0x001b_d610;
const LOBBY_KEYBOARD_DONE: u32 = 0x001b_d428;
const LOBBY_ON_NET_RESULT: u32 = 0x001b_d848;
const LOBBY_ON_JOIN_RESULT: u32 = 0x001b_d8c8;
const LOBBY_ON_CREATE_RESULT: u32 = 0x001b_da88;
const LOBBY_ON_CREATE_POPUP: u32 = 0x001b_dcf8;
const LOBBY_PROMPT_PASSWORD: u32 = 0x001b_dd60;

/// `lw (base + 4 * index) + field`: an element of an inline pointer array.
fn element(c: &mut Cpu, this: u64, array: u32, index: u32) -> u64 {
    rd(c, this, array.wrapping_add(index.wrapping_shl(2)))
}

/// Writes a zero into every element of the arrays the constructor clears.
fn clear_array(c: &mut Cpu, this: u64, array: u32, count: u32) {
    for index in 0..count {
        wr(c, this, array.wrapping_add(4 * index), 0);
    }
}

/// `cFEStateLobbyMenu_ctor(this, ui)` (0x1bcb58): returns `this`.
pub fn lobby_menu_ctor(c: &mut Cpu, this: u64, ui: u64) -> Call<u64> {
    call(c, NET_STATE_CTOR, &[this, ui, 0])?;
    let empty = gp_word(c, GP_EMPTY_STRING_SLOT);
    wr(c, this, state::VTABLE, LOBBY_VTABLE as u64);
    wr(c, this, lobby::ROOM_NAME, empty);
    wr(c, this, state::KIND, 0x3c);
    wr(c, this, lobby::DEFAULT_NAME, empty);
    wr(c, this, lobby::FIRST_PLAYER, 0);
    wr(c, this, lobby::MENU, 0);
    wr(c, this, lobby::TABS, 0);
    clear_array(c, this, lobby::ROWS, lobby::ROW_COUNT);
    wr(c, this, lobby::COUNT_TEXT, 0);
    for array in [
        lobby::LISTS,
        lobby::IDS,
        lobby::TAB_GROUP,
        lobby::EMPTY_TEXT,
        lobby::SELECTED_VALUE,
    ] {
        clear_array(c, this, array, lobby::LIST_COUNT);
    }
    wr(c, this, lobby::ARROW_UP, 0);
    wr(c, this, lobby::ARROW_DOWN, 0);
    Ok(this)
}

/// `cFEStateLobbyMenu_Init(this)` (0x1bcc30): the lobby screen, then slot 0x1c (+0xe0).
pub fn lobby_menu_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_4da0)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
        vcall(c, this, state::VTABLE, 0xe0, &[])?;
    }
    Ok(())
}

/// `cFEStateLobbyMenu_v32()` (0x1bcca8): revive the buddy session and publish the presence.
pub fn lobby_menu_v32(c: &mut Cpu) -> Flow {
    let buddy = revive_buddy(c)?;
    disconnect_lobby_without_buddy(c, buddy)?;
    let buddy = gp_word(c, GP_BUDDY_MAN);
    call(c, BUDDY_SET_PRESENCE, &[buddy, 1, 2, 0, 0, 0])?;
    Ok(())
}

/// `cFEStateLobbyMenu_TransitionIn(this, reset)` (0x1bcd18): with `reset` rebuilds every list;
/// otherwise, when a refresh is pending, refreshes the lists and reselects the current tab.
/// Always answers 0.
pub fn lobby_menu_transition_in(c: &mut Cpu, this: u64, reset: u64) -> Call<u64> {
    if reset != 0 {
        vcall(c, this, state::VTABLE, 0x100, &[])?;
        wr(c, this, lobby::CHANGED, 0);
        call(c, LOBBY_REFRESH_ROOM_LISTS, &[this])?;
        call(c, LOBBY_UPDATE_ARROWS, &[this])?;
        let room = rd(c, this, lobby::IDS);
        call(c, LOBBY_UPDATE_PLAYERS, &[this, room])?;
    } else if rd(c, this, lobby::CHANGED) != 0 {
        call(c, LOBBY_REFRESH_ROOM_LISTS, &[this])?;
        let tab = rd(c, this, lobby::CURRENT_TAB);
        if (tab as i32) < 4 {
            let tab = tab as u32;
            let selected = rd(c, this, lobby::ROOM_VALUE);
            let list = element(c, this, lobby::LISTS, tab);
            let entries = c.lbu(at(list, lobby::BOX_ENTRIES));
            if (selected as i32 as i64) >= entries as i64 {
                wr(c, this, lobby::ROOM_VALUE, entries.wrapping_sub(1));
            }
            let value = c.lbu(at(this, lobby::ROOM_VALUE));
            call(c, LIST_SET_SELECTION, &[list, value])?;
        }
        let menu = rd(c, this, lobby::TABS);
        let tab = c.lbu(at(this, lobby::CURRENT_TAB));
        call(c, MENU_SET_SELECTION, &[menu, tab])?;
        let tab = rd(c, this, lobby::CURRENT_TAB) as u32;
        let room = element(c, this, lobby::IDS, tab);
        call(c, LOBBY_UPDATE_PLAYERS, &[this, room])?;
        call(c, LOBBY_UPDATE_ARROWS, &[this])?;
        let tab = rd(c, this, lobby::CURRENT_TAB) as u32;
        let room = element(c, this, lobby::IDS, tab);
        call(c, LOBBY_SHOW_ROOM_TAB, &[this, room])?;
    }
    Ok(0)
}

/// `cFEStateLobbyMenu_Update` (0x1bce18): the base update; the incoming argument lanes pass
/// through to it and its `v0` is the result.
pub fn lobby_menu_update(c: &mut Cpu, a: [u64; 4]) -> Call<u64> {
    call(c, NET_STATE_UPDATE, &a)
}

/// What a lobby widget does once its name hash matched.
#[derive(Clone, Copy)]
enum Widget {
    /// Remember it in a field.
    Keep(u32),
    /// Remember it and set its kind word (+0x18).
    Kind(u32, u64),
    /// Remember it and set it visible or hidden.
    Visible(u32, u64),
    /// Remember it and clear its enabled flag (bit 0 of +0x14).
    Disable(u32),
}

/// The widgets named in the lobby screen (after the menu and the text label), in the order the
/// old body tested them.
const LOBBY_WIDGETS: [(u32, Widget); 20] = [
    (0x004a_1bf0, Widget::Keep(0x704)),
    (0x0046_4e00, Widget::Kind(0x700, 4)),
    (0x0046_4e10, Widget::Kind(0x718, 0)),
    (0x0046_4e20, Widget::Kind(0x71c, 1)),
    (0x0046_4e30, Widget::Kind(0x720, 2)),
    (0x0046_4e40, Widget::Kind(0x724, 3)),
    (0x0046_4e50, Widget::Visible(0x730, 1)),
    (0x0046_4e60, Widget::Visible(0x734, 0)),
    (0x0046_4e70, Widget::Visible(0x738, 0)),
    (0x0046_4e80, Widget::Visible(0x73c, 0)),
    (0x0046_4e90, Widget::Keep(0x728)),
    (0x0046_4ea0, Widget::Keep(0x72c)),
    (0x0046_4eb0, Widget::Disable(0x708)),
    (0x0046_4ec8, Widget::Disable(0x70c)),
    (0x0046_4ee0, Widget::Disable(0x710)),
    (0x0046_4ef8, Widget::Disable(0x714)),
    (0x0046_4f10, Widget::Visible(0x740, 0)),
    (0x0046_4f20, Widget::Visible(0x744, 0)),
    (0x0046_4f30, Widget::Visible(0x748, 0)),
    (0x0046_4f40, Widget::Visible(0x74c, 0)),
];

/// `cFEStateLobbyMenu_OnWidgetCreated(this, widget)` (0x1bce38): classifies the screen widgets
/// by the name hash read once at entry (+0x38). The last fallback matches `TextPlayer0..9`
/// (hashed natively instead of formatting the name into a stack buffer).
pub fn lobby_menu_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, WIDGET_HASH);
    if hash(c, 0x0046_4db0)? == id {
        wr(c, this, lobby::TABS, widget);
        return Ok(());
    }
    if hash(c, 0x0046_4dc0)? == id {
        wr(c, this, lobby::MENU, widget);
        call(c, MENU_SET_NAV, &[widget, 1])?;
        let menu = rd(c, this, lobby::MENU);
        vcall(c, menu, state::VTABLE, 0x38, &[1, menu])?;
        let menu = rd(c, this, lobby::MENU);
        call(c, MENU_RESET_SCROLL, &[menu, 1])?;
        let menu = rd(c, this, lobby::MENU);
        let flags = rd(c, menu, 0x14);
        wr(c, menu, 0x14, flags & !0x80);
        let menu = rd(c, this, lobby::MENU);
        let flags = rd(c, menu, 0x14);
        wr(c, menu, 0x14, flags | 1);
        return Ok(());
    }
    if hash(c, 0x0046_4dd0)? == id {
        let text = hash(c, 0x0046_4de8)?;
        call(c, TEXT_SET_TEXT_ID, &[widget, text])?;
        return Ok(());
    }
    for &(name, action) in &LOBBY_WIDGETS {
        if hash(c, name)? != id {
            continue;
        }
        match action {
            Widget::Keep(field) => wr(c, this, field, widget),
            Widget::Kind(field, kind) => {
                wr(c, this, field, widget);
                wr(c, widget, WIDGET_ID, kind);
            }
            Widget::Visible(field, visible) => {
                wr(c, this, field, widget);
                vcall(c, widget, state::VTABLE, 0x48, &[visible])?;
            }
            Widget::Disable(field) => {
                wr(c, this, field, widget);
                let flags = rd(c, widget, 0x14);
                wr(c, widget, 0x14, flags & !1);
            }
        }
        return Ok(());
    }
    for row in 0..lobby::ROW_COUNT {
        let name = format!("TextPlayer{row}");
        if sx(crate::ui_boundaries::str_hash_bytes(name.as_bytes())) == id {
            wr(c, this, lobby::ROWS + 4 * row, widget);
            wr(c, widget, WIDGET_ID, row as u64);
            break;
        }
    }
    Ok(())
}

/// `cFEStateLobbyMenu_OnWidgetAction(this, item, action)` (0x1bd1b8): keys on the low word of
/// the action (5..13): accept, back, tab/list changes and the keyboard result; everything else
/// is the base state's.
pub fn lobby_menu_on_widget_action(c: &mut Cpu, this: u64, item: u64, action: u64) -> Flow {
    match (action as u32).wrapping_sub(5) {
        0 => {
            // Accept: the create-room button, or the room selected through a join button.
            if item == rd(c, this, 0x700) {
                let memory = alloc(c, 0x6e8, 0x0046_4f60)?;
                let engine = rd(c, this, state::ENGINE);
                let popup = call(c, CREATE_ROOM_POPUP_CTOR, &[memory, engine, this])?;
                wr(c, popup, WIDGET_ID, 0x823);
                push_account_popup(c, this, popup)?;
            }
            let mut list = 0;
            for index in 0..lobby::LIST_COUNT {
                if item == element(c, this, lobby::IDS, index) {
                    list = element(c, this, lobby::LISTS, index);
                    break;
                }
            }
            if list == 0 {
                return Ok(());
            }
            if call(c, LIST_GET_VALUE, &[list])? == u64::MAX {
                return Ok(());
            }
            let room = call(c, LIST_GET_VALUE, &[list])?;
            call(c, LOBBY_ENTER_ROOM, &[this, room, 0])?;
        }
        1 => {
            let memory = alloc(c, 0x6d0, 0x0045_ff28)?;
            let engine = rd(c, this, state::ENGINE);
            let next = call(c, ONLINE_MAIN_MENU_CTOR, &[memory, engine])?;
            call(c, NET_STATE_GOTO_NEXT, &[this, next])?;
        }
        2 => {
            wr(c, this, lobby::CHANGED, 1);
            let tabs = rd(c, this, lobby::TABS);
            let info = rd(c, tabs, 0xa0);
            let current = rd(c, info, 0x18);
            wr(c, this, lobby::CURRENT_TAB, current);
            if (current as i32) < 4 {
                let list = element(c, this, lobby::LISTS, current as u32);
                let value = c.lbu(at(list, lobby::BOX_VALUE));
                wr(c, this, lobby::ROOM_VALUE, value);
            }
            call(c, NET_STATE_ON_WIDGET_ACTION, &[this, item, action])?;
        }
        3 => {
            if rd(c, this, 0x1c) & 6 == 0 {
                call(c, OPEN_MESSENGER, &[this])?;
            }
        }
        4 => {
            // Tab button: remember the item's value and show whether its room is flagged.
            let mut found = None;
            for index in 0..lobby::LIST_COUNT {
                if item == element(c, this, lobby::LISTS, index) {
                    found = Some(index);
                    break;
                }
            }
            if let Some(index) = found {
                let value = c.lbu(at(item, lobby::BOX_VALUE));
                wr(c, this, lobby::SELECTED_VALUE + 4 * index, value);
                wr(c, this, 0x778, 0);
                let room = call(c, LIST_GET_VALUE, &[item])?;
                wr(c, this, lobby::ROOM_ID, room);
                let lobby_man = gp_word(c, GP_LOBBY_MAN);
                let flagged = call(c, LOBBY_ROOM_FLAGGED, &[lobby_man, room])?;
                let text = rd(c, this, lobby::EMPTY_TEXT + 4 * index);
                vcall(c, text, state::VTABLE, 0x48, &[flagged, text])?;
                let room = rd(c, this, lobby::ROOM_ID);
                let lobby_man = gp_word(c, GP_LOBBY_MAN);
                call(c, LOBBY_PEEK_ROOM, &[lobby_man, room])?;
            }
        }
        8 => {
            call(c, LOBBY_KEYBOARD_DONE, &[this])?;
        }
        _ => {
            call(c, NET_STATE_ON_WIDGET_ACTION, &[this, item, action])?;
        }
    }
    Ok(())
}

/// `cFEStateLobbyMenu_OnKeyboardDone(this)` (0x1bd428): the room password typed on the keyboard
/// (kind 8) is used to join the room whose name is remembered at +0xb80.
pub fn lobby_menu_on_keyboard_done(c: &mut Cpu, this: u64) -> Flow {
    let keyboard = rd(c, this, state::KEYBOARD);
    if rd(c, keyboard, WIDGET_ID) == 8 {
        let name = rd(c, this, lobby::ROOM_NAME);
        call(c, LOBBY_REQUEST_JOIN, &[this, name, lane(keyboard, 0x74)])?;
    }
    Ok(())
}

/// The "joining" popup both room entries show: ShowPopup also receives the popup event as a2.
fn joining_popup(c: &mut Cpu, this: u64) -> Flow {
    let popup = get_popup(c, this)?;
    wr(c, popup, popup::CONFIG, 0);
    let title = hash(c, 0x0046_4fa8)?;
    wr(c, popup, popup::FLAG_164, 0);
    wr(c, popup, popup::TITLE_ID, title);
    wr(c, popup, popup::TITLE_KIND, 3);
    wr(c, popup, popup::EVENT, 0x829);
    call(c, NET_STATE_SHOW_POPUP, &[this, popup, 0x829])?;
    Ok(())
}

/// Remembers whether a room password was given (a non-empty string) and answers it back.
fn room_password(c: &mut Cpu, this: u64, password: u64) -> Call<u64> {
    let mut given = 0;
    if password != 0 && call(c, STRLEN, &[password])? != 0 {
        given = 1;
    }
    wr(c, this, lobby::NEEDS_PASSWORD, given);
    Ok(if given != 0 { password } else { 0 })
}

/// `cFEStateLobbyMenu_EnterRoom(this, room, password)` (0x1bd460): joins the room by index.
pub fn lobby_menu_enter_room(c: &mut Cpu, this: u64, room: u64, password: u64) -> Flow {
    joining_popup(c, this)?;
    let password = room_password(c, this, password)?;
    let lobby_man = gp_word(c, GP_LOBBY_MAN);
    call(c, LOBBY_MOVE_TO_INDEX, &[lobby_man, room, password])?;
    let lobby_man = gp_word(c, GP_LOBBY_MAN);
    let name = call(c, LOBBY_ROOM_NAME, &[lobby_man, room])?;
    call(c, ASSIGN_CSTR, &[lane(this, lobby::ROOM_NAME), name])?;
    Ok(())
}

/// `cFEStateLobbyMenu_RequestJoinRoom(this, name, password)` (0x1bd540): joins the room by name.
pub fn lobby_menu_request_join_room(c: &mut Cpu, this: u64, name: u64, password: u64) -> Flow {
    joining_popup(c, this)?;
    let password = room_password(c, this, password)?;
    let lobby_man = gp_word(c, GP_LOBBY_MAN);
    call(c, LOBBY_MOVE_TO_ROOM, &[lobby_man, name, password])?;
    call(c, ASSIGN_CSTR, &[lane(this, lobby::ROOM_NAME), name])?;
    Ok(())
}

/// `cFEStateLobbyMenu_CreateRoom(this, name, a2, extra)` (0x1bd610): an empty name is reported;
/// otherwise the creating popup is shown and the room created (the extra string only when it is
/// not empty).
pub fn lobby_menu_create_room(c: &mut Cpu, this: u64, name: u64, a2: u64, extra: u64) -> Flow {
    if call(c, STRLEN, &[name])? == 0 {
        message_popup(c, this, 0x0046_4fc0, OPTION_OK, 0x824)?;
        return Ok(());
    }
    let popup = get_popup(c, this)?;
    wr(c, popup, popup::CONFIG, 0);
    let title = hash(c, 0x0046_4fd8)?;
    wr(c, popup, popup::FLAG_164, 0);
    wr(c, popup, popup::EVENT, 0x828);
    wr(c, popup, popup::TITLE_ID, title);
    wr(c, popup, popup::TITLE_KIND, 3);
    call(c, NET_STATE_SHOW_POPUP, &[this, popup, 0x828])?;
    let lobby_man = gp_word(c, GP_LOBBY_MAN);
    let extra_length = call(c, STRLEN, &[extra])?;
    let extra = if extra_length != 0 { extra } else { 0 };
    call(c, LOBBY_CREATE_ROOM, &[lobby_man, a2, name, extra])?;
    Ok(())
}

/// `cFEStateLobbyMenu_v31(this, id, a2, a3)` (0x1bd738): net events by the low word of `id`: 0xe0
/// refreshes the player list, 0xdf follows the tab selection, 0xdc/0xe4 open the chat room,
/// 0x102 is a room result; the rest is the base handler's (its `v0` is returned).
pub fn lobby_menu_v31(c: &mut Cpu, this: u64, id: u64, a2: u64, a3: u64) -> Call<u64> {
    match id as u32 {
        0xe0 => {
            let room = rd(c, this, lobby::ROOM_ID);
            // The dispatch only computes `id - 0xdc`: `a2`/`a3` reach the refresh untouched.
            call(c, LOBBY_REFRESH_PLAYERS, &[this, room, a2, a3])?;
        }
        0xdf => {
            let tabs = rd(c, this, lobby::TABS);
            let info = rd(c, tabs, 0xa0);
            let current = rd(c, info, 0x18);
            wr(c, this, lobby::CURRENT_TAB, current);
            if (current as i32) < 4 {
                let list = element(c, this, lobby::LISTS, current as u32);
                let data = call(c, LIST_GET_DATA, &[list])?;
                call(c, ASSIGN_CSTR, &[lane(this, lobby::DEFAULT_NAME), data])?;
            }
            call(c, LOBBY_REFRESH_ROOM_LISTS, &[this])?;
            call(c, LOBBY_CLAMP_SELECTIONS, &[this])?;
        }
        0xdc | 0xe4 => {
            let memory = alloc(c, 0x73c, 0x0045_ff10)?;
            let engine = rd(c, this, state::ENGINE);
            let next = call(c, CHAT_ROOM_CTOR, &[memory, engine])?;
            call(c, NET_STATE_GOTO_NEXT, &[this, next])?;
        }
        0x102 => {
            call(c, LOBBY_ON_NET_RESULT, &[this, id, a2])?;
        }
        _ => return call(c, NET_STATE_HANDLE_NET_EVENT, &[this, id, a2]),
    }
    Ok(0)
}

/// `cFEStateLobbyMenu_OnNetResult(this, a1, a2)` (0x1bd848): while a popup is up (state flags
/// 6), the create (0x828) and join (0x829) popups take the message in `a2`; everything else is
/// the base handler's.
pub fn lobby_menu_on_net_result(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Call<u64> {
    if rd(c, this, 0x1c) & 6 != 0 {
        let popup = rd(c, this, state::POPUP);
        match rd(c, popup, WIDGET_ID) {
            0x828 => return call(c, LOBBY_ON_CREATE_RESULT, &[this, a2]),
            // `a3 = lw 0x18(popup)` (the kind) is set before the branch and `a2` is untouched,
            // so both lanes reach the result handler (which hands `a3` on to its `UStr_Sprintf`).
            0x829 => return call(c, LOBBY_ON_JOIN_RESULT, &[this, a2, a2, 0x829]),
            _ => {}
        }
    }
    call(c, NET_STATE_HANDLE_NET_EVENT, &[this, a1, a2])
}

/// The base handler for a room message: `HandleNetEvent(this, *msg, msg)`.
fn unhandled_message(c: &mut Cpu, this: u64, message: u64) -> Flow {
    let event = rd(c, message, 0);
    call(c, NET_STATE_HANDLE_NET_EVENT, &[this, event, message])?;
    Ok(())
}

/// `cFEStateLobbyMenu_OnJoinRoomResult(this, message)` (0x1bd8c8): room full / moderated, or
/// a password request (when none was given), by the message kind word at +8.
pub fn lobby_menu_on_join_room_result(c: &mut Cpu, this: u64, message: u64) -> Flow {
    match rd(c, message, 8) as u32 {
        0x6675_6c6c | 0x7572_6f6d => message_popup(c, this, 0x0046_50a0, OPTION_OK, 0x82b)?,
        0x7061_7373 => {
            if rd(c, this, lobby::NEEDS_PASSWORD) != 0 {
                return unhandled_message(c, this, message);
            }
            let name = rd(c, this, lobby::ROOM_NAME);
            let format = localized(c, 0x0046_50b8)?;
            let buffer = lane(this, lobby::MESSAGE_BUFFER);
            call(c, USTR_SPRINTF, &[buffer, format, name])?;
            let popup = get_popup(c, this)?;
            wr(c, popup, popup::TITLE_ID, buffer);
            wr(c, popup, popup::TITLE_KIND, 1);
            wr(c, popup, popup::CONFIG, 2);
            let first = hash(c, 0x0046_50d0)?;
            popup_option(c, popup, 0, first)?;
            let second = hash(c, 0x0046_2c88)?;
            popup_option(c, popup, 1, second)?;
            wr(c, popup, popup::EVENT, 0x82a);
            show_popup(c, this, popup)?;
        }
        _ => return unhandled_message(c, this, message),
    }
    Ok(())
}

/// `cFEStateLobbyMenu_OnCreateRoomResult(this, message)` (0x1bda88): full (0x825), duplicate
/// (0x826) and filtered (0x827) room names, by the message kind word at +8.
pub fn lobby_menu_on_create_room_result(c: &mut Cpu, this: u64, message: u64) -> Flow {
    let (title, event) = match rd(c, message, 8) as u32 {
        0x6675_6c6c => (0x0046_50f0, 0x825),
        0x6475_706c => (0x0046_5108, 0x826),
        0x6669_6c74 => (0x0046_5128, 0x827),
        _ => return unhandled_message(c, this, message),
    };
    message_popup(c, this, title, OPTION_OK, event)?;
    Ok(())
}

/// `cFEStateLobbyMenu_OnWidgetNotify(this, widget, message, a3)` (0x1bdc18): the tab menu's
/// selection changes (5) refresh the shown tab; the room menu's (4) stores `a3` as the first
/// player. Always 0x101.
pub fn lobby_menu_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    message: u64,
    a3: u64,
) -> Call<u32> {
    if widget == rd(c, this, lobby::TABS) {
        if message == 5 {
            let selected = rd(c, widget, 0xa0);
            call(c, LOBBY_SHOW_ROOM_TAB, &[this, selected])?;
            let selected = rd(c, widget, 0xa0);
            call(c, LOBBY_UPDATE_PLAYERS, &[this, selected])?;
        }
    } else if widget == rd(c, this, lobby::MENU) && message == 4 {
        wr(c, this, lobby::FIRST_PLAYER, a3);
        let room = rd(c, this, lobby::ROOM_ID);
        call(c, LOBBY_REFRESH_PLAYERS, &[this, room])?;
    }
    Ok(0x101)
}

/// `cFEStateLobbyMenu_onWidgetPair` (0x1bdca0): answers 0x101 whatever the pair; the old body's
/// only other effect was a dead read of the matching list's entry count.
pub fn lobby_menu_on_widget_pair() -> u32 {
    0x101
}

/// `cFEStateLobbyMenu_OnCreateRoomPopupEvent(this, child, kind)` (0x1bdcf8): a confirmed
/// create-room popup (kind 15) creates the room from the popup's fields.
pub fn lobby_menu_on_create_room_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    kind: u64,
) -> Flow {
    if kind != 0xf {
        call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        return Ok(());
    }
    call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0xf])?;
    let extra = rd(c, child, 0x6e4);
    let name = rd(c, child, 0x6dc);
    let a2 = rd(c, child, 0x6e0);
    call(c, LOBBY_CREATE_ROOM_FN, &[this, name, a2, extra])?;
    Ok(())
}

/// `cFEStateLobbyMenu_PromptRoomPassword(this, child, kind)` (0x1bdd60): after the base handling
/// of a confirmed popup (kind 15), opens the password keyboard and disables its caps key.
pub fn lobby_menu_prompt_room_password(c: &mut Cpu, this: u64, child: u64, kind: u64) -> Flow {
    if kind != 0xf {
        call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        return Ok(());
    }
    call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0xf])?;
    let title = hash(c, 0x0046_50d0)?;
    call(
        c,
        NET_STATE_OPEN_KEYBOARD,
        &[this, 0, title, EMPTY_STRING as u64, 0, 8, 0x3f],
    )?;
    let keyboard = rd(c, this, state::KEYBOARD);
    call(c, KEYBOARD_SET_KEY, &[keyboard, 0x35, 0, 2])?;
    Ok(())
}

/// `cFEStateLobbyMenu_OnChildEvent(this, child, kind)` (0x1bdde8): routes the popup events by
/// the child's kind word; the callee's `v0` is the result.
pub fn lobby_menu_on_child_event(c: &mut Cpu, this: u64, child: u64, kind: u64) -> Call<u64> {
    let target = match rd(c, child, WIDGET_ID) {
        0x823 => LOBBY_ON_CREATE_POPUP,
        0x82a => LOBBY_PROMPT_PASSWORD,
        _ => NET_STATE_ON_CHILD_EVENT,
    };
    call(c, target, &[this, child, kind])
}

/// `cFEStateLobbyMenu_v25(this, popup)` (0x1bde48): the help popup's text and six buttons.
pub fn lobby_menu_v25(c: &mut Cpu, _this: u64, popup: u64) -> Flow {
    call(c, HELP_SET_BUTTON_COUNT, &[popup, 6])?;
    let title = hash(c, 0x0046_5148)?;
    wr(c, popup, 0x54, title);
    let body = hash(c, 0x0046_5160)?;
    call(c, HELP_SET_BODY, &[popup, 0, body])?;
    for (index, name, flags) in [
        (0, 0x0045_fe60, 3),
        (1, 0x0045_fe40, 4),
        (2, 0x0046_5178, 8),
        (3, 0x0046_5198, 0),
        (4, 0x0046_1458, 2),
        (5, 0x0046_14e8, 1),
    ] {
        let help = hash(c, name)?;
        call(c, HELP_SET_BUTTON, &[popup, index, help, flags])?;
    }
    Ok(())
}

/// `cFEStateLobbyMenu_ShowRoomTab(this, id)` (0x1bdf60): hides every tab group, then shows the
/// one whose id (+0x718..) is `id`.
pub fn lobby_menu_show_room_tab(c: &mut Cpu, this: u64, id: u64) -> Flow {
    call(c, LOBBY_HIDE_ROOM_TABS, &[this])?;
    for index in 0..lobby::LIST_COUNT {
        if id == element(c, this, lobby::IDS, index) {
            let tab = element(c, this, lobby::TAB_GROUP, index);
            vcall(c, tab, state::VTABLE, 0x48, &[1, tab])?;
            break;
        }
    }
    Ok(())
}

/// `cFEStateLobbyMenu_HideRoomTabs(this)` (0x1bdfd8): hides the four tab groups.
pub fn lobby_menu_hide_room_tabs(c: &mut Cpu, this: u64) -> Flow {
    for index in 0..lobby::LIST_COUNT {
        let tab = element(c, this, lobby::TAB_GROUP, index);
        vcall(c, tab, state::VTABLE, 0x48, &[0, tab])?;
    }
    Ok(())
}

/// `cFEStateLobbyMenu_ClampRoomSelections(this)` (0x1be038): keeps each list's selected value
/// below its entry count and re-selects it when the list is not empty.
pub fn lobby_menu_clamp_room_selections(c: &mut Cpu, this: u64) -> Flow {
    for index in 0..lobby::LIST_COUNT {
        let list = element(c, this, lobby::LISTS, index);
        let selected = element(c, this, lobby::SELECTED_VALUE, index);
        let entries = c.lbu(at(list, lobby::BOX_ENTRIES));
        if selected >= entries {
            wr(
                c,
                this,
                lobby::SELECTED_VALUE + 4 * index,
                entries.wrapping_sub(1),
            );
        }
        let list = element(c, this, lobby::LISTS, index);
        if c.lbu(at(list, lobby::BOX_ENTRIES)) != 0 {
            let value = c.lbu(at(this, lobby::SELECTED_VALUE + 4 * index));
            call(c, LIST_SET_SELECTION, &[list, value])?;
        }
    }
    Ok(())
}

/// `cFEStateLobbyMenu_RefreshPlayerList(this, room)` (0x1be510); `a2`/`a3` are the caller's
/// untouched lanes that the old body hands on to `FillPlayerList`.
pub fn lobby_menu_refresh_player_list(c: &mut Cpu, this: u64, room: u64, a2: u64, a3: u64) -> Flow {
    // Nothing touches `a2`/`a3` before the call: the caller's lanes reach `FillPlayerList`
    // (which hands `a3` on to its variadic `UStr_Sprintf`).
    call(c, LOBBY_FILL_PLAYERS, &[this, room, a2, a3])?;
    call(c, LOBBY_UPDATE_ARROWS, &[this])?;
    Ok(())
}

/// `cFEStateLobbyMenu_UpdatePlayerScrollArrows(this)` (0x1be720): the up arrow shows when the
/// list does not start at the first player, the down arrow when more than ten players follow.
pub fn lobby_menu_update_player_scroll_arrows(c: &mut Cpu, this: u64) -> Flow {
    let first = rd(c, this, lobby::FIRST_PLAYER);
    let up = rd(c, this, lobby::ARROW_UP);
    let visible = if first == 0 { 0 } else { 1 };
    vcall(c, up, state::VTABLE, 0x48, &[visible, up])?;
    let first = rd(c, this, lobby::FIRST_PLAYER);
    let total = rd(c, this, lobby::PLAYER_TOTAL);
    let down = rd(c, this, lobby::ARROW_DOWN);
    let more = (lane(first, 10) as i64) < (total as i64);
    vcall(c, down, state::VTABLE, 0x48, &[more as u64, down])?;
    Ok(())
}

/// `LobbyMan` players and the rows of the player list.
const LOBBY_PLAYER_COUNT: u32 = 0x0025_f1b0;
const LOBBY_PLAYER_NAME: u32 = 0x0025_f1e0;
/// The key of the localized "%d in Room" format.
const PLAYERS_IN_ROOM_KEY: u32 = 0x0046_51c8;
/// The room menu's player-count byte.
const MENU_PLAYER_COUNT: u32 = 0x96;
/// A UI object's `setVisible(flag)` and `setStatic(flag)` virtual slots (`{delta, fn}` pairs).
const SLOT_VISIBLE: u32 = 0x48;
const SLOT_STATIC: u32 = 0x40;
const SLOT_V25: u32 = 0xc8;
/// Longest guest string the owned formatter reads (the old buffers were far smaller).
const TEXT_LIMIT: u32 = 0x4000;

/// The UTF-16 units of the guest string at `at`, up to its NUL.
fn units_at(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut units = Vec::new();
    loop {
        let unit = c.lhu(at.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 || units.len() >= TEXT_LIMIT as usize {
            return units;
        }
        units.push(unit);
    }
}

/// The bytes of the guest C string at `at`, up to its NUL.
fn bytes_at(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = c.lbu(at.wrapping_add(bytes.len() as u32)) as u8;
        if byte == 0 || bytes.len() >= TEXT_LIMIT as usize {
            return bytes;
        }
        bytes.push(byte);
    }
}

/// An old-code fault of the owned formatter: halt with its message.
fn text_fault<T>(c: &mut Cpu, pc: u32, fault: OwnedFault) -> Call<T> {
    c.fatal(pc, &format!("UStr_Sprintf: {fault:?}"));
    Err(Unwound)
}

/// `UStr_Sprintf(buffer, format, count)` on a private stack buffer: the localized "%d in Room"
/// text (the guest format at `format`) as an owned value. The old buffer held 40 units; a longer
/// text overran it and is not reproduced.
fn count_text(c: &mut Cpu, pc: u32, format: u32, count: u32) -> Call<Vec<u16>> {
    let format = units_at(c, format);
    ustr_sprintf_checked(&format, &[WArg::Int(count)]).or_else(|fault| text_fault(c, pc, fault))
}

/// A player row's two flags: `setVisible(visible)` and `setStatic(other)`.
fn row_flags(c: &mut Cpu, this: u64, index: u32, visible: u64, other: u64) -> Flow {
    let row = element(c, this, lobby::ROWS, index);
    vcall(c, row, state::VTABLE, SLOT_VISIBLE, &[visible, row])?;
    let row = element(c, this, lobby::ROWS, index);
    vcall(c, row, state::VTABLE, SLOT_STATIC, &[other, row])?;
    Ok(())
}

/// `cFEStateLobbyMenu_UpdatePlayersInRoom(this, id)` (0x1be3a8): shows the empty-text object of
/// every room list but the one whose id is `id` (hidden when the list is empty, else shown when
/// the lobby flags its selected room), then refreshes the player list for the selected room; with
/// no room selected the "%d in Room" text is formatted with 0 and the list is cleared (-1).
pub fn lobby_menu_update_players_in_room(c: &mut Cpu, this: u64, id: u64) -> Flow {
    let mut selected = u64::MAX;
    for index in 0..lobby::LIST_COUNT {
        let list_id = element(c, this, lobby::IDS, index);
        if id != list_id {
            let object = element(c, this, lobby::EMPTY_TEXT, index);
            vcall(c, object, state::VTABLE, SLOT_VISIBLE, &[0, object])?;
            continue;
        }
        let list = element(c, this, lobby::LISTS, index);
        if c.lbu(at(list, lobby::BOX_ENTRIES)) == 0 {
            continue;
        }
        selected = call(c, LIST_GET_VALUE, &[list])?;
        let lobby_man = gp_word(c, GP_LOBBY_MAN);
        let flagged = call(c, LOBBY_ROOM_FLAGGED, &[lobby_man, selected])?;
        let object = element(c, this, lobby::EMPTY_TEXT, index);
        vcall(c, object, state::VTABLE, SLOT_VISIBLE, &[flagged, object])?;
    }
    if selected != u64::MAX {
        wr(c, this, lobby::ROOM_ID, selected);
        wr(c, this, lobby::FIRST_PLAYER, 0);
        call(c, LOBBY_REFRESH_PLAYERS, &[this, selected])?;
        let lobby_man = gp_word(c, GP_LOBBY_MAN);
        call(c, LOBBY_PEEK_ROOM, &[lobby_man, selected])?;
    } else {
        let format = localized(c, PLAYERS_IN_ROOM_KEY)?;
        let text = count_text(c, LOBBY_UPDATE_PLAYERS, format as u32, 0)?;
        let object = rd(c, this, lobby::COUNT_TEXT);
        crate::ui_runtime_support::ui_text_set_wide_string(c, object, &text)?;
        call(c, LOBBY_REFRESH_PLAYERS, &[this, u64::MAX])?;
        let lobby_man = gp_word(c, GP_LOBBY_MAN);
        call(c, LOBBY_PEEK_ROOM, &[lobby_man, u64::MAX])?;
    }
    Ok(())
}

/// `cFEStateLobbyMenu_FillPlayerList(this, room)` (0x1be540): with no room (-1) the player total
/// is cleared and the ten rows hidden. Otherwise the total comes from the lobby manager, the
/// "%d in Room" text is formatted with it, the menu keeps its low byte, and each row shows the
/// player `first + index` (its name, its number in the widget id slot) or is hidden.
pub fn lobby_menu_fill_player_list(c: &mut Cpu, this: u64, room: u64) -> Flow {
    if room == u64::MAX {
        wr(c, this, lobby::PLAYER_TOTAL, 0);
        for index in 0..lobby::ROW_COUNT {
            row_flags(c, this, index, 0, 1)?;
        }
        return Ok(());
    }
    let lobby_man = gp_word(c, GP_LOBBY_MAN);
    let total = call(c, LOBBY_PLAYER_COUNT, &[lobby_man])?;
    wr(c, this, lobby::PLAYER_TOTAL, total);
    let format = localized(c, PLAYERS_IN_ROOM_KEY)?;
    let count = rd(c, this, lobby::PLAYER_TOTAL);
    let text = count_text(c, LOBBY_FILL_PLAYERS, format as u32, count as u32)?;
    let object = rd(c, this, lobby::COUNT_TEXT);
    crate::ui_runtime_support::ui_text_set_wide_string(c, object, &text)?;
    let low = c.lbu(at(this, lobby::PLAYER_TOTAL));
    let menu = rd(c, this, lobby::MENU);
    c.sb(at(menu, MENU_PLAYER_COUNT), low);
    for index in 0..lobby::ROW_COUNT {
        let first = rd(c, this, lobby::FIRST_PLAYER);
        let total = rd(c, this, lobby::PLAYER_TOTAL);
        let player = sx((first as u32).wrapping_add(index));
        if (player as i64) < (total as i64) {
            let name = call(c, LOBBY_PLAYER_NAME, &[lobby_man, player])?;
            let row = element(c, this, lobby::ROWS, index);
            call(c, TEXT_SET_STRING, &[row, name])?;
            let row = element(c, this, lobby::ROWS, index);
            wr(c, row, WIDGET_ID, player);
            row_flags(c, this, index, 1, 0)?;
        } else {
            row_flags(c, this, index, 0, 1)?;
        }
    }
    Ok(())
}

/// The `gp`-relative words holding the four room-type names (`C` strings) the room file base
/// names are compared with: list 0 to list 3.
const ROOM_TYPE_NAMES: [i32; 4] = [-0x1684, -0x1688, -0x168c, -0x1690];
/// The key of the text shown in a room list that has no entry.
const NO_ROOMS_KEY: u32 = 0x0046_51b0;

/// `cBXString_Left(&tmp, &name, count)` (0x3190a8) on a value: the first `count` characters of the
/// text `name` (a negative count is 0, a longer one is clamped to the length).
fn room_left(c: &mut Cpu, name: u32, count: u64) -> Call<u32> {
    let mut n = count;
    if (n as i64) >= 0 {
        let len = c.lw(name.wrapping_sub(8));
        if (len as i64) < (n as i64) {
            n = len;
        }
    } else {
        n = 0;
    }
    let tmp = bx_string_alloc_copy_value(c, name, n, 0, 0)?;
    bx_string_temp_to_value(c, tmp)
}

/// `cBXString_Right(&tmp, &name, count)` (0x319028) on a value: the last `count` characters of
/// the text `name` (a negative count is 0, a longer one is clamped to the length).
fn room_right(c: &mut Cpu, name: u32, count: u64) -> Call<u32> {
    let mut n = count;
    if (n as i64) < 0 {
        n = 0;
    } else {
        let len = c.lw(name.wrapping_sub(8));
        if (len as i64) < (n as i64) {
            n = len;
        }
    }
    let len = c.lw(name.wrapping_sub(8));
    let start = sx((len as u32).wrapping_sub(n as u32));
    let tmp = bx_string_alloc_copy_value(c, name, n, start, 0)?;
    bx_string_temp_to_value(c, tmp)
}

/// `cFEStateLobbyMenu_RefreshRoomLists(this)` (0x1be0a8): empties the four room list boxes, then
/// files every room the lobby manager knows into the list its name's base (the part before the
/// first '.') names, with the extension as the entry text and the room index as its value; a
/// list that got nothing shows the "no rooms" text as a static entry. Finally the selections are
/// clamped.
///
/// The three `cBXString` locals of the old frame (name, base, extension) and the `Left`/`Right`
/// temporaries are owned text values; the per-list counts (uninitialised words of the old frame)
/// start at zero, so the old `counts[type] == 0` visibility branch (after the increment) cannot be
/// taken and is not written.
pub fn lobby_menu_refresh_room_lists(c: &mut Cpu, this: u64) -> Flow {
    let lobby_man = gp_word(c, GP_LOBBY_MAN);
    let rooms = call(c, LOBBY_ROOM_COUNT, &[lobby_man])?;
    let empty = gp_word(c, GP_EMPTY_STRING_SLOT) as u32;
    let (mut name, mut base, mut ext) = (empty, empty, empty);
    for index in 0..lobby::LIST_COUNT {
        let list = element(c, this, lobby::LISTS, index);
        call(c, LIST_CLEAR, &[list])?;
    }
    let mut counts = [0u32; 4];
    let mut index = 0u64;
    while (index as i64) < (rooms as i64) {
        let room_name = call(c, LOBBY_ROOM_NAME, &[lobby_man, index])?;
        name = bx_string_assign_cstr_value(c, name, room_name)?;
        let found = call(c, STRCHR, &[sx(name), 0x2e])?;
        let dot = if found == 0 {
            u64::MAX
        } else {
            sx((found as u32).wrapping_sub(name))
        };
        let left = room_left(c, name, dot)?;
        base = bx_string_assign_value(c, base, left)?;
        bx_string_dtor_value(c, left)?;
        let name_len = c.lw(name.wrapping_sub(8));
        let count = sx((name_len as u32).wrapping_sub(1).wrapping_sub(dot as u32));
        let right = room_right(c, name, count)?;
        ext = bx_string_assign_value(c, ext, right)?;
        bx_string_dtor_value(c, right)?;
        let mut kind = None;
        for (candidate, slot) in ROOM_TYPE_NAMES.into_iter().enumerate() {
            let type_name = gp_word(c, slot);
            if call(c, STRCMP, &[sx(base), type_name])? == 0 {
                kind = Some(candidate as u32);
                break;
            }
        }
        if let Some(kind) = kind {
            let list = element(c, this, lobby::LISTS, kind);
            counts[kind as usize] = counts[kind as usize].wrapping_add(1);
            call(c, LIST_ADD_ASCII, &[list, sx(ext), index])?;
            vcall(c, list, state::VTABLE, SLOT_STATIC, &[0])?;
        }
        index += 1;
    }
    for kind in 0..lobby::LIST_COUNT {
        if counts[kind as usize] == 0 {
            let key = hash(c, NO_ROOMS_KEY)?;
            let list = element(c, this, lobby::LISTS, kind);
            call(c, LIST_ADD_STRING_ID, &[list, key, u64::MAX])?;
            let list = element(c, this, lobby::LISTS, kind);
            vcall(c, list, state::VTABLE, SLOT_STATIC, &[1])?;
        }
    }
    call(c, LOBBY_CLAMP_SELECTIONS, &[this])?;
    bx_string_dtor_value(c, ext)?;
    bx_string_dtor_value(c, base)?;
    bx_string_dtor_value(c, name)?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEStateLogin.
//
// OnWidgetCreated (0x1bef60) formats the localized "name: account" text with the owned
// UStr_SprintfAsciiFmt engine into a Rust value for the wide text setter.
// ---------------------------------------------------------------------------------------------

const LOGIN_VTABLE: u32 = 0x0046_8388;
const LOGIN_BUFFER: u32 = 0x6d0;
const LOGIN_DISCONNECTED: u32 = 0x6b0;
/// The remembered login (name at +0, password at +0x11), a C string pair in the profile.
const SAVED_ACCOUNT: u32 = 0x0053_6760;
const NET_CONFIG_CTOR: u32 = 0x001b_3f78;
const NET_CONN_MANAGER: u32 = 0x0025_91b8;
const NET_DISCONNECT_ALL: u32 = 0x0026_36f0;
const CREATE_STEP1_CTOR: u32 = 0x001b_88f0;
const USE_EXISTING_CTOR: u32 = 0x001a_c010;
const ONLINE_AGREEMENT_CTOR: u32 = 0x001c_0418;
const USTR_SPRINTF_ASCII_2: u32 = 0x002c_27c0;
const LOBBY_HIDE_ROOM_TABS: u32 = 0x001b_dfd8;

/// `cFEStateLogin_ctor(this, ui)` (0x1bee30): returns `this`.
pub fn login_ctor(c: &mut Cpu, this: u64, ui: u64) -> Call<u64> {
    call(c, NET_STATE_CTOR, &[this, ui, 0])?;
    wr(c, this, state::KIND, 0x33);
    wr(c, this, state::VTABLE, LOGIN_VTABLE as u64);
    wr(c, this, LOGIN_BUFFER, 0);
    wr(c, this, state::FIELD_6A8, 0);
    Ok(this)
}

/// `cFEStateLogin_dtor(this, flags)` (0x1bee78).
pub fn login_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, state::VTABLE, LOGIN_VTABLE as u64);
    let buffer = rd(c, this, LOGIN_BUFFER);
    if buffer != 0 {
        call(c, MEM_FREE, &[buffer])?;
        wr(c, this, LOGIN_BUFFER, 0);
    }
    call(c, NET_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEStateLogin_Init(this)` (0x1beed0): the login screen.
pub fn login_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_52b0)?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, NET_STATE_INIT, &[this])?;
    Ok(())
}

/// `cFEStateLogin_Update` (0x1bef40): the base update; the incoming argument lanes pass through
/// to it and its `v0` is the result.
pub fn login_update(c: &mut Cpu, a: [u64; 4]) -> Call<u64> {
    call(c, NET_STATE_UPDATE, &a)
}

/// `cFEStateLogin_v31(this, id, a2)` (0x1bf228): net events. 0xc8 reports the failure, 0xc9
/// remembers the saved account and logs in, 0xd4 goes to the persona selection; the rest is the
/// base handler's (its `v0` is returned).
pub fn login_v31(c: &mut Cpu, this: u64, id: u64, a2: u64) -> Call<u64> {
    match id {
        0xc8 => {
            message_popup(c, this, 0x0046_2c70, 0x0046_2c88, 0x80e)?;
            Ok(0)
        }
        0xc9 => {
            let lobby_man = gp_word(c, GP_LOBBY_MAN);
            call(
                c,
                ASSIGN_CSTR,
                &[lane(lobby_man, LOBBY_NAME), SAVED_ACCOUNT as u64],
            )?;
            let lobby_man = gp_word(c, GP_LOBBY_MAN);
            call(
                c,
                ASSIGN_CSTR,
                &[
                    lane(lobby_man, LOBBY_PASSWORD),
                    (SAVED_ACCOUNT + 0x11) as u64,
                ],
            )?;
            let lobby_man = gp_word(c, GP_LOBBY_MAN);
            call(c, LOBBY_LOGIN, &[lobby_man])?;
            Ok(0)
        }
        0xd4 => {
            let memory = alloc(c, 0x6d8, 0x0046_2d68)?;
            let engine = rd(c, this, state::ENGINE);
            let persona = call(c, SELECT_PERSONA_CTOR, &[memory, engine])?;
            call(c, NET_STATE_GOTO_NEXT, &[this, persona])?;
            Ok(0)
        }
        _ => call(c, NET_STATE_HANDLE_NET_EVENT, &[this, id, a2]),
    }
}

/// `cFEStateLogin_v33(this, child, kind)` (0x1bf378): a close (15) or cancel (20) drops the
/// online session before the base handling.
pub fn login_v33(c: &mut Cpu, this: u64, child: u64, kind: u64) -> Flow {
    if kind == 0xf || kind == 0x14 {
        drop_online_session(c)?;
    }
    call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
    Ok(())
}

/// `cFEStateLogin_OnAccountMemPopupEvent(this, child, kind)` (0x1bf438): after the base handling
/// of a confirmed popup (kind 15), re-announces the four login widgets to the state's virtual
/// slot 0x12 (+0x90) and, when the menu's item has bit 5 set, selects the second entry.
pub fn login_on_account_mem_popup_event(c: &mut Cpu, this: u64, child: u64, kind: u64) -> Flow {
    if kind != 0xf {
        call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        return Ok(());
    }
    call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, 0xf])?;
    for name in [0x0046_52c0, 0x0046_5330, 0x0046_52e0, 0x0046_52f0] {
        let id = hash(c, name)?;
        let screen = rd(c, this, state::SCREEN);
        let object = call(c, FIND_OBJECT, &[screen, id])?;
        if object != 0 {
            vcall(c, this, state::VTABLE, 0x90, &[object])?;
        }
    }
    let id = hash(c, 0x0045_db90)?;
    let screen = rd(c, this, state::SCREEN);
    let menu = call(c, FIND_OBJECT, &[screen, id])?;
    if menu != 0 {
        let item = rd(c, menu, 0xa0);
        if item != 0 && (rd(c, item, 0x14) >> 5) & 1 != 0 {
            call(c, MENU_SET_SELECTION, &[menu, 1])?;
        }
    }
    Ok(())
}

/// `cFEStateLogin_OnDisconnectPopupEvent(this, child, kind)` (0x1bf5a8): a confirmed popup
/// (kind 15) goes to the network configuration state and, when that state was entered, drops the
/// whole online session.
pub fn login_on_disconnect_popup_event(c: &mut Cpu, this: u64, child: u64, kind: u64) -> Flow {
    if kind != 0xf {
        call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        return Ok(());
    }
    wr(c, this, LOGIN_DISCONNECTED, 1);
    let memory = alloc(c, 0x91c, 0x0046_0bf0)?;
    let engine = rd(c, this, state::ENGINE);
    let next = call(c, NET_CONFIG_CTOR, &[memory, engine])?;
    if call(c, NET_STATE_GOTO_NEXT, &[this, next])? != 0 {
        drop_online_session(c)?;
        let connections = call(c, NET_CONN_MANAGER, &[])?;
        call(c, NET_DISCONNECT_ALL, &[connections, 0])?;
    }
    Ok(())
}

/// `cFEStateLogin_OnChildEvent(this, child, kind)` (0x1bf6c0): routes the popup events by the
/// child's kind word (0x80e: the state's own virtual slot 0x21 (+0x108), which also receives
/// `this` as a3).
pub fn login_on_child_event(c: &mut Cpu, this: u64, child: u64, kind: u64) -> Flow {
    match rd(c, child, WIDGET_ID) {
        0x82c => {
            call(c, LOGIN_ON_ACCOUNT_MEM_POPUP, &[this, child, kind])?;
        }
        0x80e => {
            vcall(c, this, state::VTABLE, 0x108, &[child, kind, this])?;
        }
        0x848 => {
            call(c, LOGIN_ON_DISCONNECT_POPUP, &[this, child, kind])?;
        }
        _ => {
            call(c, NET_STATE_ON_CHILD_EVENT, &[this, child, kind])?;
        }
    }
    Ok(())
}

const LOGIN_ON_ACCOUNT_MEM_POPUP: u32 = 0x001b_f438;
const LOGIN_ON_DISCONNECT_POPUP: u32 = 0x001b_f5a8;

/// `cFEStateLogin_OnWidgetAction(this, item, action)` (0x1bf758): accept (5) by the item's kind
/// (0: connect with the application's saved account, 1: use an existing account, 2: create an
/// account, 3: the account-memory popup), 6 shows the "log in as" popup, 8 the online agreement.
pub fn login_on_widget_action(c: &mut Cpu, this: u64, item: u64, action: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match action {
        6 => login_account_popup(c, this)?,
        5 => match rd(c, item, WIDGET_ID) {
            0 => {
                let app = gp_word(c, GP_APP);
                let lobby_man = gp_word(c, GP_LOBBY_MAN);
                let name = rd(c, app, 0xc4);
                call(c, ASSIGN_CSTR, &[lane(lobby_man, LOBBY_NAME), name])?;
                let app = gp_word(c, GP_APP);
                let lobby_man = gp_word(c, GP_LOBBY_MAN);
                let password = rd(c, app, 0xc8);
                call(c, ASSIGN_CSTR, &[lane(lobby_man, LOBBY_PASSWORD), password])?;
                let lobby_man = gp_word(c, GP_LOBBY_MAN);
                call(c, LOBBY_CONNECT, &[lobby_man, 0])?;
            }
            1 => {
                let memory = alloc(c, 0x6e4, 0x0046_5348)?;
                let engine = rd(c, this, state::ENGINE);
                let next = call(c, USE_EXISTING_CTOR, &[memory, engine])?;
                call(c, NET_STATE_GOTO_NEXT, &[this, next])?;
            }
            2 => {
                let memory = alloc(c, 0x6f4, 0x0046_2ed0)?;
                let engine = rd(c, this, state::ENGINE);
                let next = call(c, CREATE_STEP1_CTOR, &[memory, engine, 1])?;
                call(c, NET_STATE_GOTO_NEXT, &[this, next])?;
            }
            3 => {
                let memory = alloc(c, 0xb10, 0x0046_2d10)?;
                let engine = rd(c, this, state::ENGINE);
                let popup = call(c, ACCOUNT_MEM_CTOR, &[memory, engine, this, 3, 0, 0])?;
                wr(c, popup, WIDGET_ID, 0x82c);
                push_account_popup(c, this, popup)?;
            }
            _ => {}
        },
        8 => {
            let memory = call(c, ALLOC_NAMED, &[0x6dc, 0x0046_4860, 0x100, 0])?;
            let engine = rd(c, this, state::ENGINE);
            let next = call(c, ONLINE_AGREEMENT_CTOR, &[memory, engine])?;
            wr(c, next, WIDGET_ID, 0x12);
            call(c, NET_STATE_GOTO_NEXT, &[this, next])?;
        }
        _ => {
            call(c, NET_STATE_ON_WIDGET_ACTION, &[this, item, action])?;
        }
    }
    Ok(())
}

/// The "log in as <name> <account>" confirmation popup of the login screen: its title is the two
/// localized strings and the separator formatted into a heap buffer kept at +0x6d0, or the
/// plain title text when that allocation failed.
fn login_account_popup(c: &mut Cpu, this: u64) -> Flow {
    let old = rd(c, this, LOGIN_BUFFER);
    if old != 0 {
        call(c, MEM_FREE, &[old])?;
        wr(c, this, LOGIN_BUFFER, 0);
    }
    let first = localized(c, 0x0046_5360)?;
    let second = localized(c, 0x0046_5380)?;
    let first_length = call(c, USTR_LEN, &[first])?;
    let second_length = call(c, USTR_LEN, &[second])?;
    let separator_length = call(c, STRLEN, &[0x0046_5398])?;
    let units = (first_length as u32)
        .wrapping_add(second_length as u32)
        .wrapping_add(separator_length as u32)
        .wrapping_add(1);
    let buffer = call(
        c,
        OPERATOR_NEW_NAMED,
        &[sx(units.wrapping_shl(1)), 0x0046_1cd8, 0x100, 0],
    )?;
    wr(c, this, LOGIN_BUFFER, buffer);
    let popup = get_popup(c, this)?;
    let buffer = rd(c, this, LOGIN_BUFFER);
    if buffer != 0 {
        call(
            c,
            USTR_SPRINTF_ASCII_2,
            &[buffer, 0x0046_5398, first, second],
        )?;
        let buffer = rd(c, this, LOGIN_BUFFER);
        wr(c, popup, popup::TITLE_KIND, 1);
        wr(c, popup, popup::TITLE_ID, buffer);
    } else {
        let title = hash(c, 0x0046_5380)?;
        wr(c, popup, popup::TITLE_ID, title);
        wr(c, popup, popup::TITLE_KIND, 3);
    }
    wr(c, popup, popup::CONFIG, 2);
    let option = hash(c, 0x0045_dcc8)?;
    popup_option(c, popup, 0, option)?;
    let option = hash(c, 0x0045_fcd8)?;
    popup_option(c, popup, 1, option)?;
    wr(c, popup, popup::FLAG_168, 1);
    wr(c, popup, popup::EVENT, 0x848);
    show_popup(c, this, popup)?;
    Ok(())
}

const LOGIN_ON_WIDGET_CREATED: u32 = 0x001b_ef60;

/// `UStr_SprintfAsciiFmt(buffer, "%s %S", text, saved_account)` on a private stack buffer (the
/// format is the literal at 0x4a1bf8): the localized label and the remembered account name as an
/// owned value. The old buffer held 64 units; a longer text overran it and is not reproduced.
fn account_text(c: &mut Cpu, text: u32) -> Call<Vec<u16>> {
    let label = (text != 0).then(|| units_at(c, text));
    let account = bytes_at(c, SAVED_ACCOUNT);
    ustr_sprintf_ascii_checked(
        b"%s %S",
        &[
            WArg::Wide(label.as_deref()),
            WArg::Ascii(Some(account.as_slice())),
        ],
    )
    .or_else(|fault| text_fault(c, LOGIN_ON_WIDGET_CREATED, fault))
}

/// The "label: account" text of the login widgets (the localized label `key`, the remembered
/// account name), shown; with no remembered account the widget is made static and hidden again.
fn login_account_text(c: &mut Cpu, widget: u64, key: u32) -> Flow {
    let label = localized(c, key)?;
    let text = account_text(c, label as u32)?;
    crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text)?;
    vcall(c, widget, state::VTABLE, SLOT_VISIBLE, &[1])?;
    if call(c, STRLEN, &[SAVED_ACCOUNT as u64])? == 0 {
        vcall(c, widget, state::VTABLE, SLOT_V25, &[1])?;
        vcall(c, widget, state::VTABLE, SLOT_STATIC, &[1])?;
        vcall(c, widget, state::VTABLE, SLOT_VISIBLE, &[0])?;
    }
    Ok(())
}

/// A login widget that is shown only while an account is remembered.
fn login_account_visibility(c: &mut Cpu, widget: u64) -> Flow {
    let remembered = call(c, STRLEN, &[SAVED_ACCOUNT as u64])? != 0;
    vcall(c, widget, state::VTABLE, SLOT_VISIBLE, &[remembered as u64])?;
    Ok(())
}

/// `cFEStateLogin_OnWidgetCreated(this, widget)` (0x1bef60): by the hash of the widget's name
/// (+0x38): the account label (kind 0) and the delete label (kind 3) show "label account"; the
/// two account fields show only with a remembered account; the three buttons get kinds 2, 1, 3
/// and are shown. Each name is hashed after the widget's hash word was read, as the old body did.
pub fn login_on_widget_created(c: &mut Cpu, _this: u64, widget: u64) -> Flow {
    let name = rd(c, widget, WIDGET_HASH);
    if name == hash(c, 0x0046_52c0)? {
        wr(c, widget, WIDGET_ID, 0);
        return login_account_text(c, widget, 0x0046_52d0);
    }
    let name = rd(c, widget, WIDGET_HASH);
    if name == hash(c, 0x0046_52e0)? {
        return login_account_visibility(c, widget);
    }
    let name = rd(c, widget, WIDGET_HASH);
    if name == hash(c, 0x0046_52f0)? {
        return login_account_visibility(c, widget);
    }
    for (name_key, kind) in [(0x0046_5300, 2), (0x0046_5318, 1)] {
        let name = rd(c, widget, WIDGET_HASH);
        if name == hash(c, name_key)? {
            wr(c, widget, WIDGET_ID, kind);
            vcall(c, widget, state::VTABLE, SLOT_VISIBLE, &[1])?;
            return Ok(());
        }
    }
    let name = rd(c, widget, WIDGET_HASH);
    if name == hash(c, 0x0046_5330)? {
        wr(c, widget, WIDGET_ID, 3);
        return login_account_text(c, widget, 0x0046_2f08);
    }
    Ok(())
}

/// `cFEStateLogin_v25(this, popup)` (0x1bfae0): the help popup's text and four buttons.
pub fn login_v25(c: &mut Cpu, _this: u64, popup: u64) -> Flow {
    call(c, HELP_SET_BUTTON_COUNT, &[popup, 4])?;
    let title = hash(c, 0x0046_53a8)?;
    wr(c, popup, 0x54, title);
    let body = hash(c, 0x0046_53c8)?;
    call(c, HELP_SET_BODY, &[popup, 0, body])?;
    for (index, name, flags) in [
        (0, 0x0045_fe60, 3),
        (1, 0x0046_2c50, 0),
        (2, 0x0046_14e8, 1),
        (3, 0x0046_4910, 2),
    ] {
        let help = hash(c, name)?;
        call(c, HELP_SET_BUTTON, &[popup, index, help, flags])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cSetupMan receive stubs.
// ---------------------------------------------------------------------------------------------

const SET_REMOTE_CHARACTER: u32 = 0x0026_4d80;
const MESSAGE_NAME: u32 = 0x0048_0488;
const NODE_NAME: u32 = 0x0048_04a8;
const MESSAGE_VTABLE: u32 = 0x0048_12b0;
const LOBBY_MESSAGES: u32 = 0xf0;
const SETUP_ALLOC_FLAGS: u64 = 0x2000_0000;

/// The inlined `postMsg(lobby, id)`: allocates the message `{id, vtable}` and appends a node
/// holding it to the lobby manager's circular message list (+0xf0).
fn post_setup_message(c: &mut Cpu, message: u64) -> Flow {
    let lobby_man = gp_word(c, GP_LOBBY_MAN);
    let record = call(
        c,
        ALLOC_NAMED,
        &[8, MESSAGE_NAME as u64, SETUP_ALLOC_FLAGS, 0],
    )?;
    wr(c, record, 0, message);
    wr(c, record, 4, MESSAGE_VTABLE as u64);
    let list = rd(c, lobby_man, LOBBY_MESSAGES);
    let node = call(
        c,
        ALLOC_NAMED,
        &[0xc, NODE_NAME as u64, SETUP_ALLOC_FLAGS, 0],
    )?;
    // The placement-new null check of the node's payload field.
    if lane(node, 8) != 0 {
        wr(c, node, 8, record);
    }
    wr(c, node, 0, list);
    let tail = rd(c, list, 4);
    wr(c, node, 4, tail);
    let tail = rd(c, list, 4);
    wr(c, tail, 0, node);
    wr(c, list, 4, node);
    Ok(())
}

/// `cSetupMan_ClientRecvMsg0(this, a1, a2, a3)` (0x269240).
pub fn setup_man_client_recv_msg0(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> Flow {
    wr(c, this, 0, a2);
    // `a2 = a3` sits in the call's delay slot; `a3` itself is still the caller's lane.
    call(c, SET_REMOTE_CHARACTER, &[this, a1, a3, a3])?;
    post_setup_message(c, 0xf3)
}

/// `cSetupMan_ClientRecvMsg2(this, a1, a2)` (0x269300).
pub fn setup_man_client_recv_msg2(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> Flow {
    wr(c, this, 0, a2);
    // `a2 = 0` is the delay slot; the caller's `a3` lane reaches the callee untouched.
    call(c, SET_REMOTE_CHARACTER, &[this, a1, 0, a3])?;
    post_setup_message(c, 0xf5)
}

// ---------------------------------------------------------------------------------------------
// Register adapters (the thin layer an override table would install) and the authored list.
// ---------------------------------------------------------------------------------------------

pub fn text_scroll_trim_and_scroll_a(c: &mut Cpu) {
    adapt(c, text_scroll_trim_and_scroll_a_entry)
}

fn text_scroll_trim_and_scroll_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let a4 = a.d(4);
    let a5 = a.d(5);
    let a6 = a.d(6);
    let a7 = a.d(7);
    text_scroll_trim_and_scroll(c, a0, a1, a2, a3, a4, a5, a6, a7)?;
    Ok(Out::VOID)
}

pub fn fe_set_online_mode_a(c: &mut Cpu) {
    adapt(c, fe_set_online_mode_a_entry)
}

fn fe_set_online_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    fe_set_online_mode(c, a0)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_ctor_a(c: &mut Cpu) {
    adapt(c, use_existing_account_ctor_a_entry)
}

fn use_existing_account_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(use_existing_account_ctor(c, a0, a1)?))
}

pub fn use_existing_account_dtor_a(c: &mut Cpu) {
    adapt(c, use_existing_account_dtor_a_entry)
}

fn use_existing_account_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    use_existing_account_dtor(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_init_a(c: &mut Cpu) {
    adapt(c, use_existing_account_init_a_entry)
}

fn use_existing_account_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    use_existing_account_init(c, a0)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_update_a(c: &mut Cpu) {
    adapt(c, use_existing_account_update_a_entry)
}

fn use_existing_account_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let lanes = [a.d(0), a.d(1), a.d(2), a.d(3)];
    Ok(Out::raw(use_existing_account_update(c, lanes)?))
}

pub fn use_existing_account_on_widget_created_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_widget_created_a_entry)
}

fn use_existing_account_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    use_existing_account_on_widget_created(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_check_password_a(c: &mut Cpu) {
    adapt(c, use_existing_account_check_password_a_entry)
}

fn use_existing_account_check_password_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    Ok(Out::raw(use_existing_account_check_password(c, a0)?))
}

pub fn use_existing_account_check_account_name_a(c: &mut Cpu) {
    adapt(c, use_existing_account_check_account_name_a_entry)
}

fn use_existing_account_check_account_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    Ok(Out::raw(use_existing_account_check_account_name(c, a0)?))
}

pub fn use_existing_account_validate_fields_a(c: &mut Cpu) {
    adapt(c, use_existing_account_validate_fields_a_entry)
}

fn use_existing_account_validate_fields_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    Ok(Out::raw(use_existing_account_validate_fields(c, a0)?))
}

pub fn use_existing_account_check_email_a(c: &mut Cpu) {
    adapt(c, use_existing_account_check_email_a_entry)
}

fn use_existing_account_check_email_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    Ok(Out::raw(use_existing_account_check_email(c, a0)?))
}

pub fn use_existing_account_v25_a(c: &mut Cpu) {
    adapt(c, use_existing_account_v25_a_entry)
}

fn use_existing_account_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    use_existing_account_v25(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_widget_notify_a_entry)
}

fn use_existing_account_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a2 = a.d(2);
    abi::set_ret(c, use_existing_account_on_widget_notify(a2));
    Ok(Out::VOID)
}

pub fn use_existing_account_on_widget_action_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_widget_action_a_entry)
}

fn use_existing_account_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    use_existing_account_on_widget_action(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_on_child_event_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_child_event_a_entry)
}

fn use_existing_account_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(use_existing_account_on_child_event(
        c, a0, a1, a2,
    )?))
}

pub fn use_existing_account_on_email_popup_event_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_email_popup_event_a_entry)
}

fn use_existing_account_on_email_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    use_existing_account_on_email_popup_event(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_on_abort_popup_event_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_abort_popup_event_a_entry)
}

fn use_existing_account_on_abort_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    use_existing_account_on_abort_popup_event(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_on_login_popup_event_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_login_popup_event_a_entry)
}

fn use_existing_account_on_login_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    use_existing_account_on_login_popup_event(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_on_save_account_answer_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_save_account_answer_a_entry)
}

fn use_existing_account_on_save_account_answer_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    use_existing_account_on_save_account_answer(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_on_keyboard_done_a(c: &mut Cpu) {
    adapt(c, use_existing_account_on_keyboard_done_a_entry)
}

fn use_existing_account_on_keyboard_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    use_existing_account_on_keyboard_done(c, a0)?;
    Ok(Out::VOID)
}

pub fn use_existing_account_v31_a(c: &mut Cpu) {
    adapt(c, use_existing_account_v31_a_entry)
}

fn use_existing_account_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(use_existing_account_v31(c, a0, a1, a2)?))
}

pub fn net_config_auth_popup_ctor_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_ctor_a_entry)
}

fn net_config_auth_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(net_config_auth_popup_ctor(c, a0, a1, a2)?))
}

pub fn net_config_auth_popup_dtor_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_dtor_a_entry)
}

fn net_config_auth_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    net_config_auth_popup_dtor(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn net_config_auth_popup_init_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_init_a_entry)
}

fn net_config_auth_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    net_config_auth_popup_init(c, a0)?;
    Ok(Out::VOID)
}

pub fn net_config_auth_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_on_widget_created_a_entry)
}

fn net_config_auth_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    net_config_auth_popup_on_widget_created(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn net_config_auth_popup_handle_input_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_handle_input_a_entry)
}

fn net_config_auth_popup_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(net_config_auth_popup_handle_input(c, a0, a1)?))
}

pub fn net_config_auth_popup_v24_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_v24_a_entry)
}

fn net_config_auth_popup_v24_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(net_config_auth_popup_v24(c, a0, a1, a2)?))
}

pub fn net_config_auth_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_on_widget_action_a_entry)
}

fn net_config_auth_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    net_config_auth_popup_on_widget_action(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn net_config_auth_popup_update_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_update_a_entry)
}

fn net_config_auth_popup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    net_config_auth_popup_update(c, a0)?;
    Ok(Out::VOID)
}

pub fn net_config_auth_popup_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_on_widget_notify_a_entry)
}

fn net_config_auth_popup_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a2 = a.d(2);
    abi::set_ret(c, net_config_auth_popup_on_widget_notify(a2));
    Ok(Out::VOID)
}

pub fn lobby_menu_ctor_a(c: &mut Cpu) {
    adapt(c, lobby_menu_ctor_a_entry)
}

fn lobby_menu_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(lobby_menu_ctor(c, a0, a1)?))
}

pub fn lobby_menu_init_a(c: &mut Cpu) {
    adapt(c, lobby_menu_init_a_entry)
}

fn lobby_menu_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    lobby_menu_init(c, a0)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_v32_a(c: &mut Cpu) {
    adapt(c, lobby_menu_v32_a_entry)
}

fn lobby_menu_v32_a_entry(c: &mut Cpu, _: &Args) -> Done {
    lobby_menu_v32(c)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_transition_in_a(c: &mut Cpu) {
    adapt(c, lobby_menu_transition_in_a_entry)
}

fn lobby_menu_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(lobby_menu_transition_in(c, a0, a1)?))
}

pub fn lobby_menu_update_a(c: &mut Cpu) {
    adapt(c, lobby_menu_update_a_entry)
}

fn lobby_menu_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let lanes = [a.d(0), a.d(1), a.d(2), a.d(3)];
    Ok(Out::raw(lobby_menu_update(c, lanes)?))
}

pub fn lobby_menu_on_widget_created_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_widget_created_a_entry)
}

fn lobby_menu_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    lobby_menu_on_widget_created(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_on_widget_action_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_widget_action_a_entry)
}

fn lobby_menu_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    lobby_menu_on_widget_action(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_on_keyboard_done_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_keyboard_done_a_entry)
}

fn lobby_menu_on_keyboard_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    lobby_menu_on_keyboard_done(c, a0)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_enter_room_a(c: &mut Cpu) {
    adapt(c, lobby_menu_enter_room_a_entry)
}

fn lobby_menu_enter_room_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    lobby_menu_enter_room(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_request_join_room_a(c: &mut Cpu) {
    adapt(c, lobby_menu_request_join_room_a_entry)
}

fn lobby_menu_request_join_room_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    lobby_menu_request_join_room(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_create_room_a(c: &mut Cpu) {
    adapt(c, lobby_menu_create_room_a_entry)
}

fn lobby_menu_create_room_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    lobby_menu_create_room(c, a0, a1, a2, a3)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_v31_a(c: &mut Cpu) {
    adapt(c, lobby_menu_v31_a_entry)
}

fn lobby_menu_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(lobby_menu_v31(c, a0, a1, a2, a3)?))
}

pub fn lobby_menu_on_net_result_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_net_result_a_entry)
}

fn lobby_menu_on_net_result_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(lobby_menu_on_net_result(c, a0, a1, a2)?))
}

pub fn lobby_menu_on_join_room_result_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_join_room_result_a_entry)
}

fn lobby_menu_on_join_room_result_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    lobby_menu_on_join_room_result(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_on_create_room_result_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_create_room_result_a_entry)
}

fn lobby_menu_on_create_room_result_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    lobby_menu_on_create_room_result(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_widget_notify_a_entry)
}

fn lobby_menu_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::word(lobby_menu_on_widget_notify(c, a0, a1, a2, a3)?))
}

pub fn lobby_menu_on_widget_pair_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_widget_pair_a_entry)
}

fn lobby_menu_on_widget_pair_a_entry(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, lobby_menu_on_widget_pair());
    Ok(Out::VOID)
}

pub fn lobby_menu_on_create_room_popup_event_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_create_room_popup_event_a_entry)
}

fn lobby_menu_on_create_room_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    lobby_menu_on_create_room_popup_event(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_prompt_room_password_a(c: &mut Cpu) {
    adapt(c, lobby_menu_prompt_room_password_a_entry)
}

fn lobby_menu_prompt_room_password_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    lobby_menu_prompt_room_password(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_on_child_event_a(c: &mut Cpu) {
    adapt(c, lobby_menu_on_child_event_a_entry)
}

fn lobby_menu_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(lobby_menu_on_child_event(c, a0, a1, a2)?))
}

pub fn lobby_menu_v25_a(c: &mut Cpu) {
    adapt(c, lobby_menu_v25_a_entry)
}

fn lobby_menu_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    lobby_menu_v25(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_show_room_tab_a(c: &mut Cpu) {
    adapt(c, lobby_menu_show_room_tab_a_entry)
}

fn lobby_menu_show_room_tab_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    lobby_menu_show_room_tab(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_hide_room_tabs_a(c: &mut Cpu) {
    adapt(c, lobby_menu_hide_room_tabs_a_entry)
}

fn lobby_menu_hide_room_tabs_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    lobby_menu_hide_room_tabs(c, a0)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_clamp_room_selections_a(c: &mut Cpu) {
    adapt(c, lobby_menu_clamp_room_selections_a_entry)
}

fn lobby_menu_clamp_room_selections_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    lobby_menu_clamp_room_selections(c, a0)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_refresh_player_list_a(c: &mut Cpu) {
    adapt(c, lobby_menu_refresh_player_list_a_entry)
}

fn lobby_menu_refresh_player_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    lobby_menu_refresh_player_list(c, a0, a1, a2, a3)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_update_player_scroll_arrows_a(c: &mut Cpu) {
    adapt(c, lobby_menu_update_player_scroll_arrows_a_entry)
}

fn lobby_menu_update_player_scroll_arrows_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    lobby_menu_update_player_scroll_arrows(c, a0)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_update_players_in_room_a(c: &mut Cpu) {
    adapt(c, lobby_menu_update_players_in_room_a_entry)
}

fn lobby_menu_update_players_in_room_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    lobby_menu_update_players_in_room(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_fill_player_list_a(c: &mut Cpu) {
    adapt(c, lobby_menu_fill_player_list_a_entry)
}

fn lobby_menu_fill_player_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    lobby_menu_fill_player_list(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn lobby_menu_refresh_room_lists_a(c: &mut Cpu) {
    adapt(c, lobby_menu_refresh_room_lists_a_entry)
}

fn lobby_menu_refresh_room_lists_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    lobby_menu_refresh_room_lists(c, a0)?;
    Ok(Out::VOID)
}

pub fn login_on_widget_created_a(c: &mut Cpu) {
    adapt(c, login_on_widget_created_a_entry)
}

fn login_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    login_on_widget_created(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn login_ctor_a(c: &mut Cpu) {
    adapt(c, login_ctor_a_entry)
}

fn login_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(login_ctor(c, a0, a1)?))
}

pub fn login_dtor_a(c: &mut Cpu) {
    adapt(c, login_dtor_a_entry)
}

fn login_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    login_dtor(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn login_init_a(c: &mut Cpu) {
    adapt(c, login_init_a_entry)
}

fn login_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    login_init(c, a0)?;
    Ok(Out::VOID)
}

pub fn login_update_a(c: &mut Cpu) {
    adapt(c, login_update_a_entry)
}

fn login_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let lanes = [a.d(0), a.d(1), a.d(2), a.d(3)];
    Ok(Out::raw(login_update(c, lanes)?))
}

pub fn login_v31_a(c: &mut Cpu) {
    adapt(c, login_v31_a_entry)
}

fn login_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(login_v31(c, a0, a1, a2)?))
}

pub fn login_v33_a(c: &mut Cpu) {
    adapt(c, login_v33_a_entry)
}

fn login_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    login_v33(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn login_on_account_mem_popup_event_a(c: &mut Cpu) {
    adapt(c, login_on_account_mem_popup_event_a_entry)
}

fn login_on_account_mem_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    login_on_account_mem_popup_event(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn login_on_disconnect_popup_event_a(c: &mut Cpu) {
    adapt(c, login_on_disconnect_popup_event_a_entry)
}

fn login_on_disconnect_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    login_on_disconnect_popup_event(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn login_on_child_event_a(c: &mut Cpu) {
    adapt(c, login_on_child_event_a_entry)
}

fn login_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    login_on_child_event(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn login_on_widget_action_a(c: &mut Cpu) {
    adapt(c, login_on_widget_action_a_entry)
}

fn login_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    login_on_widget_action(c, a0, a1, a2)?;
    Ok(Out::VOID)
}

pub fn login_v25_a(c: &mut Cpu) {
    adapt(c, login_v25_a_entry)
}

fn login_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    login_v25(c, a0, a1)?;
    Ok(Out::VOID)
}

pub fn net_config_auth_popup_transition_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_transition_a_entry)
}

fn net_config_auth_popup_transition_a_entry(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, net_config_auth_popup_transition());
    Ok(Out::VOID)
}

/// `NetConfigAuthPopup_v32` (0x1e0c20) does nothing (`jr ra; nop`).
pub fn net_config_auth_popup_v32_a(c: &mut Cpu) {
    abi::ret(c);
}
pub fn net_config_auth_popup_v29_a(c: &mut Cpu) {
    adapt(c, net_config_auth_popup_v29_a_entry)
}

fn net_config_auth_popup_v29_a_entry(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, net_config_auth_popup_v29());
    Ok(Out::VOID)
}

pub fn setup_man_client_recv_msg0_a(c: &mut Cpu) {
    adapt(c, setup_man_client_recv_msg0_a_entry)
}

fn setup_man_client_recv_msg0_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    setup_man_client_recv_msg0(c, a0, a1, a2, a3)?;
    Ok(Out::VOID)
}

pub fn setup_man_client_recv_msg2_a(c: &mut Cpu) {
    adapt(c, setup_man_client_recv_msg2_a_entry)
}

fn setup_man_client_recv_msg2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    setup_man_client_recv_msg2(c, a0, a1, a2, a3)?;
    Ok(Out::VOID)
}

/// The authored adapters (address, adapter, name). Registration waits for the n15 qualification.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_83d8,
        text_scroll_trim_and_scroll_a,
        "cUITextScroll_TrimAndScroll",
    ),
    (0x001a_86e8, fe_set_online_mode_a, "FE_SetOnlineMode"),
    (
        0x001a_c010,
        use_existing_account_ctor_a,
        "cFEUseExistingAccount_ctor",
    ),
    (
        0x001a_c068,
        use_existing_account_dtor_a,
        "cFEUseExistingAccount_dtor",
    ),
    (
        0x001a_c0b8,
        use_existing_account_init_a,
        "cFEUseExistingAccount_Init",
    ),
    (
        0x001a_c150,
        use_existing_account_update_a,
        "cFEUseExistingAccount_Update",
    ),
    (
        0x001a_c170,
        use_existing_account_on_widget_created_a,
        "cFEUseExistingAccount_OnWidgetCreated",
    ),
    (
        0x001a_c2b8,
        use_existing_account_check_password_a,
        "cFEUseExistingAccount_CheckPassword",
    ),
    (
        0x001a_c360,
        use_existing_account_check_account_name_a,
        "cFEUseExistingAccount_CheckAccountName",
    ),
    (
        0x001a_c408,
        use_existing_account_validate_fields_a,
        "cFEUseExistingAccount_ValidateFields",
    ),
    (
        0x001a_c448,
        use_existing_account_check_email_a,
        "cFEUseExistingAccount_CheckEmail",
    ),
    (
        0x001a_c4f0,
        use_existing_account_v25_a,
        "cFEUseExistingAccount_v25",
    ),
    (
        0x001a_c5a8,
        use_existing_account_on_widget_notify_a,
        "cFEUseExistingAccount_OnWidgetNotify",
    ),
    (
        0x001a_c5c0,
        use_existing_account_on_widget_action_a,
        "cFEUseExistingAccount_OnWidgetAction",
    ),
    (
        0x001a_c920,
        use_existing_account_on_child_event_a,
        "cFEUseExistingAccount_OnPopupEvent",
    ),
    (
        0x001a_c9c0,
        use_existing_account_on_email_popup_event_a,
        "cFEUseExistingAccount_OnEmailPopupEvent",
    ),
    (
        0x001a_ca88,
        use_existing_account_on_abort_popup_event_a,
        "cFEUseExistingAccount_OnAbortPopupEvent",
    ),
    (
        0x001a_cb48,
        use_existing_account_on_login_popup_event_a,
        "cFEUseExistingAccount_OnLoginPopupEvent",
    ),
    (
        0x001a_ccd0,
        use_existing_account_on_save_account_answer_a,
        "cFEUseExistingAccount_OnSaveAccountAnswer",
    ),
    (
        0x001a_cdd0,
        use_existing_account_on_keyboard_done_a,
        "cFEUseExistingAccount_OnKeyboardDone",
    ),
    (
        0x001a_cef8,
        use_existing_account_v31_a,
        "cFEUseExistingAccount_v31",
    ),
    (
        0x001b_6288,
        net_config_auth_popup_ctor_a,
        "NetConfigAuthPopup_ctor",
    ),
    (
        0x001b_6368,
        net_config_auth_popup_dtor_a,
        "NetConfigAuthPopup_dtor",
    ),
    (
        0x001b_63e8,
        net_config_auth_popup_init_a,
        "NetConfigAuthPopup_Init",
    ),
    (
        0x001b_65c0,
        net_config_auth_popup_on_widget_created_a,
        "NetConfigAuthPopup_OnWidgetCreated",
    ),
    (
        0x001b_66b8,
        net_config_auth_popup_handle_input_a,
        "NetConfigAuthPopup_HandleInput",
    ),
    (
        0x001b_6740,
        net_config_auth_popup_v24_a,
        "NetConfigAuthPopup_v24",
    ),
    (
        0x001b_6770,
        net_config_auth_popup_on_widget_action_a,
        "NetConfigAuthPopup_OnWidgetAction",
    ),
    (
        0x001b_6798,
        net_config_auth_popup_update_a,
        "NetConfigAuthPopup_Update",
    ),
    (
        0x001b_6a90,
        net_config_auth_popup_on_widget_notify_a,
        "NetConfigAuthPopup_OnWidgetNotify",
    ),
    (0x001b_cb58, lobby_menu_ctor_a, "cFEStateLobbyMenu_ctor"),
    (0x001b_cc30, lobby_menu_init_a, "cFEStateLobbyMenu_Init"),
    (0x001b_cca8, lobby_menu_v32_a, "cFEStateLobbyMenu_v32"),
    (
        0x001b_cd18,
        lobby_menu_transition_in_a,
        "cFEStateLobbyMenu_TransitionIn",
    ),
    (0x001b_ce18, lobby_menu_update_a, "cFEStateLobbyMenu_Update"),
    (
        0x001b_ce38,
        lobby_menu_on_widget_created_a,
        "cFEStateLobbyMenu_OnWidgetCreated",
    ),
    (
        0x001b_d1b8,
        lobby_menu_on_widget_action_a,
        "cFEStateLobbyMenu_OnWidgetAction",
    ),
    (
        0x001b_d428,
        lobby_menu_on_keyboard_done_a,
        "cFEStateLobbyMenu_OnKeyboardDone",
    ),
    (
        0x001b_d460,
        lobby_menu_enter_room_a,
        "cFEStateLobbyMenu_EnterRoom",
    ),
    (
        0x001b_d540,
        lobby_menu_request_join_room_a,
        "cFEStateLobbyMenu_RequestJoinRoom",
    ),
    (
        0x001b_d610,
        lobby_menu_create_room_a,
        "cFEStateLobbyMenu_CreateRoom",
    ),
    (0x001b_d738, lobby_menu_v31_a, "cFEStateLobbyMenu_v31"),
    (
        0x001b_d848,
        lobby_menu_on_net_result_a,
        "cFEStateLobbyMenu_OnNetResult",
    ),
    (
        0x001b_d8c8,
        lobby_menu_on_join_room_result_a,
        "cFEStateLobbyMenu_OnJoinRoomResult",
    ),
    (
        0x001b_da88,
        lobby_menu_on_create_room_result_a,
        "cFEStateLobbyMenu_OnCreateRoomResult",
    ),
    (
        0x001b_dc18,
        lobby_menu_on_widget_notify_a,
        "cFEStateLobbyMenu_OnWidgetNotify",
    ),
    (
        0x001b_dca0,
        lobby_menu_on_widget_pair_a,
        "cFEStateLobbyMenu_onWidgetPair",
    ),
    (
        0x001b_dcf8,
        lobby_menu_on_create_room_popup_event_a,
        "cFEStateLobbyMenu_OnCreateRoomPopupEvent",
    ),
    (
        0x001b_dd60,
        lobby_menu_prompt_room_password_a,
        "cFEStateLobbyMenu_PromptRoomPassword",
    ),
    (
        0x001b_dde8,
        lobby_menu_on_child_event_a,
        "cFEStateLobbyMenu_OnChildEvent",
    ),
    (0x001b_de48, lobby_menu_v25_a, "cFEStateLobbyMenu_v25"),
    (
        0x001b_df60,
        lobby_menu_show_room_tab_a,
        "cFEStateLobbyMenu_ShowRoomTab",
    ),
    (
        0x001b_dfd8,
        lobby_menu_hide_room_tabs_a,
        "cFEStateLobbyMenu_HideRoomTabs",
    ),
    (
        0x001b_e038,
        lobby_menu_clamp_room_selections_a,
        "cFEStateLobbyMenu_ClampRoomSelections",
    ),
    (
        0x001b_e510,
        lobby_menu_refresh_player_list_a,
        "cFEStateLobbyMenu_RefreshPlayerList",
    ),
    (
        0x001b_e720,
        lobby_menu_update_player_scroll_arrows_a,
        "cFEStateLobbyMenu_UpdatePlayerScrollArrows",
    ),
    (0x001b_ee30, login_ctor_a, "cFEStateLogin_ctor"),
    (0x001b_ee78, login_dtor_a, "cFEStateLogin_dtor"),
    (0x001b_eed0, login_init_a, "cFEStateLogin_Init"),
    (0x001b_ef40, login_update_a, "cFEStateLogin_Update"),
    (0x001b_f228, login_v31_a, "cFEStateLogin_v31"),
    (0x001b_f378, login_v33_a, "cFEStateLogin_v33"),
    (
        0x001b_f438,
        login_on_account_mem_popup_event_a,
        "cFEStateLogin_OnAccountMemPopupEvent",
    ),
    (
        0x001b_f5a8,
        login_on_disconnect_popup_event_a,
        "cFEStateLogin_OnDisconnectPopupEvent",
    ),
    (
        0x001b_f6c0,
        login_on_child_event_a,
        "cFEStateLogin_OnChildEvent",
    ),
    (
        0x001b_f758,
        login_on_widget_action_a,
        "cFEStateLogin_OnWidgetAction",
    ),
    (0x001b_fae0, login_v25_a, "cFEStateLogin_v25"),
    (
        0x001e_0c10,
        net_config_auth_popup_transition_a,
        "NetConfigAuthPopup_TransitionIn",
    ),
    (
        0x001e_0c18,
        net_config_auth_popup_transition_a,
        "NetConfigAuthPopup_TransitionOut",
    ),
    (
        0x001e_0c20,
        net_config_auth_popup_v32_a,
        "NetConfigAuthPopup_v32",
    ),
    (
        0x001e_0c28,
        net_config_auth_popup_v29_a,
        "NetConfigAuthPopup_v29",
    ),
    (
        0x0026_9240,
        setup_man_client_recv_msg0_a,
        "cSetupMan_ClientRecvMsg0",
    ),
    (
        0x0026_9300,
        setup_man_client_recv_msg2_a,
        "cSetupMan_ClientRecvMsg2",
    ),
];

/// The replacements of this unit: (address, adapter, name). Empty until the combined n15
/// boundary and argument audit qualifies the candidates.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_83d8,
        text_scroll_trim_and_scroll_a,
        "cUITextScroll_TrimAndScroll",
    ),
    (0x001a_86e8, fe_set_online_mode_a, "FE_SetOnlineMode"),
    (
        0x001a_c010,
        use_existing_account_ctor_a,
        "cFEUseExistingAccount_ctor",
    ),
    (
        0x001a_c068,
        use_existing_account_dtor_a,
        "cFEUseExistingAccount_dtor",
    ),
    (
        0x001a_c0b8,
        use_existing_account_init_a,
        "cFEUseExistingAccount_Init",
    ),
    (
        0x001a_c150,
        use_existing_account_update_a,
        "cFEUseExistingAccount_Update",
    ),
    (
        0x001a_c170,
        use_existing_account_on_widget_created_a,
        "cFEUseExistingAccount_OnWidgetCreated",
    ),
    (
        0x001a_c2b8,
        use_existing_account_check_password_a,
        "cFEUseExistingAccount_CheckPassword",
    ),
    (
        0x001a_c360,
        use_existing_account_check_account_name_a,
        "cFEUseExistingAccount_CheckAccountName",
    ),
    (
        0x001a_c408,
        use_existing_account_validate_fields_a,
        "cFEUseExistingAccount_ValidateFields",
    ),
    (
        0x001a_c448,
        use_existing_account_check_email_a,
        "cFEUseExistingAccount_CheckEmail",
    ),
    (
        0x001a_c4f0,
        use_existing_account_v25_a,
        "cFEUseExistingAccount_v25",
    ),
    (
        0x001a_c5a8,
        use_existing_account_on_widget_notify_a,
        "cFEUseExistingAccount_OnWidgetNotify",
    ),
    (
        0x001a_c5c0,
        use_existing_account_on_widget_action_a,
        "cFEUseExistingAccount_OnWidgetAction",
    ),
    (
        0x001a_c920,
        use_existing_account_on_child_event_a,
        "cFEUseExistingAccount_OnPopupEvent",
    ),
    (
        0x001a_c9c0,
        use_existing_account_on_email_popup_event_a,
        "cFEUseExistingAccount_OnEmailPopupEvent",
    ),
    (
        0x001a_ca88,
        use_existing_account_on_abort_popup_event_a,
        "cFEUseExistingAccount_OnAbortPopupEvent",
    ),
    (
        0x001a_cb48,
        use_existing_account_on_login_popup_event_a,
        "cFEUseExistingAccount_OnLoginPopupEvent",
    ),
    (
        0x001a_ccd0,
        use_existing_account_on_save_account_answer_a,
        "cFEUseExistingAccount_OnSaveAccountAnswer",
    ),
    (
        0x001a_cdd0,
        use_existing_account_on_keyboard_done_a,
        "cFEUseExistingAccount_OnKeyboardDone",
    ),
    (
        0x001a_cef8,
        use_existing_account_v31_a,
        "cFEUseExistingAccount_v31",
    ),
    (
        0x001b_6288,
        net_config_auth_popup_ctor_a,
        "NetConfigAuthPopup_ctor",
    ),
    (
        0x001b_6368,
        net_config_auth_popup_dtor_a,
        "NetConfigAuthPopup_dtor",
    ),
    (
        0x001b_63e8,
        net_config_auth_popup_init_a,
        "NetConfigAuthPopup_Init",
    ),
    (
        0x001b_65c0,
        net_config_auth_popup_on_widget_created_a,
        "NetConfigAuthPopup_OnWidgetCreated",
    ),
    (
        0x001b_66b8,
        net_config_auth_popup_handle_input_a,
        "NetConfigAuthPopup_HandleInput",
    ),
    (
        0x001b_6740,
        net_config_auth_popup_v24_a,
        "NetConfigAuthPopup_v24",
    ),
    (
        0x001b_6770,
        net_config_auth_popup_on_widget_action_a,
        "NetConfigAuthPopup_OnWidgetAction",
    ),
    (
        0x001b_6a90,
        net_config_auth_popup_on_widget_notify_a,
        "NetConfigAuthPopup_OnWidgetNotify",
    ),
    (0x001b_cb58, lobby_menu_ctor_a, "cFEStateLobbyMenu_ctor"),
    (0x001b_cc30, lobby_menu_init_a, "cFEStateLobbyMenu_Init"),
    (0x001b_cca8, lobby_menu_v32_a, "cFEStateLobbyMenu_v32"),
    (
        0x001b_cd18,
        lobby_menu_transition_in_a,
        "cFEStateLobbyMenu_TransitionIn",
    ),
    (0x001b_ce18, lobby_menu_update_a, "cFEStateLobbyMenu_Update"),
    (
        0x001b_d1b8,
        lobby_menu_on_widget_action_a,
        "cFEStateLobbyMenu_OnWidgetAction",
    ),
    (
        0x001b_d428,
        lobby_menu_on_keyboard_done_a,
        "cFEStateLobbyMenu_OnKeyboardDone",
    ),
    (
        0x001b_d460,
        lobby_menu_enter_room_a,
        "cFEStateLobbyMenu_EnterRoom",
    ),
    (
        0x001b_d540,
        lobby_menu_request_join_room_a,
        "cFEStateLobbyMenu_RequestJoinRoom",
    ),
    (
        0x001b_d610,
        lobby_menu_create_room_a,
        "cFEStateLobbyMenu_CreateRoom",
    ),
    (0x001b_d738, lobby_menu_v31_a, "cFEStateLobbyMenu_v31"),
    (
        0x001b_d848,
        lobby_menu_on_net_result_a,
        "cFEStateLobbyMenu_OnNetResult",
    ),
    (
        0x001b_d8c8,
        lobby_menu_on_join_room_result_a,
        "cFEStateLobbyMenu_OnJoinRoomResult",
    ),
    (
        0x001b_da88,
        lobby_menu_on_create_room_result_a,
        "cFEStateLobbyMenu_OnCreateRoomResult",
    ),
    (
        0x001b_dc18,
        lobby_menu_on_widget_notify_a,
        "cFEStateLobbyMenu_OnWidgetNotify",
    ),
    (
        0x001b_dca0,
        lobby_menu_on_widget_pair_a,
        "cFEStateLobbyMenu_onWidgetPair",
    ),
    (
        0x001b_dcf8,
        lobby_menu_on_create_room_popup_event_a,
        "cFEStateLobbyMenu_OnCreateRoomPopupEvent",
    ),
    (
        0x001b_dd60,
        lobby_menu_prompt_room_password_a,
        "cFEStateLobbyMenu_PromptRoomPassword",
    ),
    (
        0x001b_dde8,
        lobby_menu_on_child_event_a,
        "cFEStateLobbyMenu_OnChildEvent",
    ),
    (0x001b_de48, lobby_menu_v25_a, "cFEStateLobbyMenu_v25"),
    (
        0x001b_df60,
        lobby_menu_show_room_tab_a,
        "cFEStateLobbyMenu_ShowRoomTab",
    ),
    (
        0x001b_dfd8,
        lobby_menu_hide_room_tabs_a,
        "cFEStateLobbyMenu_HideRoomTabs",
    ),
    (
        0x001b_e038,
        lobby_menu_clamp_room_selections_a,
        "cFEStateLobbyMenu_ClampRoomSelections",
    ),
    (
        0x001b_e510,
        lobby_menu_refresh_player_list_a,
        "cFEStateLobbyMenu_RefreshPlayerList",
    ),
    (
        0x001b_e720,
        lobby_menu_update_player_scroll_arrows_a,
        "cFEStateLobbyMenu_UpdatePlayerScrollArrows",
    ),
    (0x001b_ee30, login_ctor_a, "cFEStateLogin_ctor"),
    (0x001b_ee78, login_dtor_a, "cFEStateLogin_dtor"),
    (0x001b_eed0, login_init_a, "cFEStateLogin_Init"),
    (0x001b_ef40, login_update_a, "cFEStateLogin_Update"),
    (0x001b_f228, login_v31_a, "cFEStateLogin_v31"),
    (0x001b_f378, login_v33_a, "cFEStateLogin_v33"),
    (
        0x001b_f438,
        login_on_account_mem_popup_event_a,
        "cFEStateLogin_OnAccountMemPopupEvent",
    ),
    (
        0x001b_f5a8,
        login_on_disconnect_popup_event_a,
        "cFEStateLogin_OnDisconnectPopupEvent",
    ),
    (
        0x001b_f6c0,
        login_on_child_event_a,
        "cFEStateLogin_OnChildEvent",
    ),
    (
        0x001b_f758,
        login_on_widget_action_a,
        "cFEStateLogin_OnWidgetAction",
    ),
    (0x001b_fae0, login_v25_a, "cFEStateLogin_v25"),
    (
        0x001e_0c10,
        net_config_auth_popup_transition_a,
        "NetConfigAuthPopup_TransitionIn",
    ),
    (
        0x001e_0c18,
        net_config_auth_popup_transition_a,
        "NetConfigAuthPopup_TransitionOut",
    ),
    (
        0x001e_0c20,
        net_config_auth_popup_v32_a,
        "NetConfigAuthPopup_v32",
    ),
    (
        0x001e_0c28,
        net_config_auth_popup_v29_a,
        "NetConfigAuthPopup_v29",
    ),
    (
        0x0026_9240,
        setup_man_client_recv_msg0_a,
        "cSetupMan_ClientRecvMsg0",
    ),
    (
        0x0026_9300,
        setup_man_client_recv_msg2_a,
        "cSetupMan_ClientRecvMsg2",
    ),
    (
        0x001b_e3a8,
        lobby_menu_update_players_in_room_a,
        "cFEStateLobbyMenu_UpdatePlayersInRoom",
    ),
    (
        0x001b_e540,
        lobby_menu_fill_player_list_a,
        "cFEStateLobbyMenu_FillPlayerList",
    ),
    (
        0x001b_e0a8,
        lobby_menu_refresh_room_lists_a,
        "cFEStateLobbyMenu_RefreshRoomLists",
    ),
    (
        0x001b_ef60,
        login_on_widget_created_a,
        "cFEStateLogin_OnWidgetCreated",
    ),
    (
        0x001b_6798,
        net_config_auth_popup_update_a,
        "NetConfigAuthPopup_Update",
    ),
    (
        0x001b_ce38,
        lobby_menu_on_widget_created_a,
        "cFEStateLobbyMenu_OnWidgetCreated",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2};

    // The unit's private test range (0x01140000..0x01150000): objects, controls and journals.
    const OWN: u32 = 0x0114_0000;
    const GATE: u32 = 0x0114_f000;
    const MAGIC: u32 = 0x4e31_3506;

    const THIS: u32 = OWN;
    const WIDGET: u32 = OWN + 0x1000;
    const POPUP: u32 = OWN + 0x1400;
    const LOBBY_MAN: u32 = OWN + 0x1800;
    const APP: u32 = OWN + 0x1a00;
    const STRINGS: u32 = OWN + 0x1b00;
    const STR_TABLE: u32 = OWN + 0x1b40;
    const BUDDY: u32 = OWN + 0x1c00;
    const UI_VT: u32 = OWN + 0x1d00;
    const PARENT: u32 = OWN + 0x2000;
    const SCREEN: u32 = OWN + 0x2800;
    const SCREEN_OWNER: u32 = OWN + 0x2c00;
    const LIST_HEAD: u32 = OWN + 0x2d00;
    const KEYBOARD: u32 = OWN + 0x2e00;
    const EMAIL_STRING: u32 = OWN + 0x3008;
    const DNAS: u32 = OWN + 0x3800;
    const OBJECTS: u32 = OWN + 0x4400;
    const BOXES: u32 = OWN + 0x6800;
    const MESSAGE: u32 = OWN + 0x7800;
    const MESSAGE_LIST: u32 = OWN + 0x8000;
    const TEXT_A: u32 = OWN + 0x8100;
    const TEXT_B: u32 = OWN + 0x8200;

    // Controls: call counter, unwind index, forced answers, mutations and the journal.
    const CALLS: u32 = OWN + 0xe000;
    const UNWIND_AT: u32 = OWN + 0xe004;
    const ANSWER_SET: u32 = OWN + 0xe100;
    const ANSWERS: u32 = OWN + 0xe200;
    const TARGET_ANSWERS: u32 = OWN + 0xe400;
    const MUTATIONS: u32 = OWN + 0xe500;
    const JOURNAL: u32 = OWN + 0xe800;
    const RESULT: u32 = OWN + 0xefe0;
    const SPRINTF: u32 = 0x0041_7828;
    /// The UI vtable slots the states and widgets are called through.
    const SLOTS: [u32; 12] = [
        0x28, 0x30, 0x38, 0x40, 0x48, 0x88, 0x90, 0xc0, 0xc8, 0xe0, 0x100, 0x108,
    ];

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
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_001a8500,
            ssx3_ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            ssx3_ee::s03::OVERRIDE_001A85D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_85d0
        ),
        (
            fake_001a8768,
            ssx3_ee::s03::OVERRIDE_001A8768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8768
        ),
        (
            fake_001a8770,
            ssx3_ee::s03::OVERRIDE_001A8770,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8770
        ),
        (
            fake_001a8918,
            ssx3_ee::s03::OVERRIDE_001A8918,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8918
        ),
        (
            fake_001a8a40,
            ssx3_ee::s03::OVERRIDE_001A8A40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8a40
        ),
        (
            fake_001a8e40,
            ssx3_ee::s03::OVERRIDE_001A8E40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8e40
        ),
        (
            fake_001a9150,
            ssx3_ee::s03::OVERRIDE_001A9150,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9150
        ),
        (
            fake_001a97b8,
            ssx3_ee::s03::OVERRIDE_001A97B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_97b8
        ),
        (
            fake_001a98b8,
            ssx3_ee::s03::OVERRIDE_001A98B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_98b8
        ),
        (
            fake_001a9b58,
            ssx3_ee::s03::OVERRIDE_001A9B58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9b58
        ),
        (
            fake_001a9bc0,
            ssx3_ee::s03::OVERRIDE_001A9BC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9bc0
        ),
        (
            fake_001a9c50,
            ssx3_ee::s03::OVERRIDE_001A9C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9c50
        ),
        (
            fake_001ac010,
            ssx3_ee::s03::OVERRIDE_001AC010,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_c010
        ),
        (
            fake_001ac2b8,
            ssx3_ee::s03::OVERRIDE_001AC2B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_c2b8
        ),
        (
            fake_001ac360,
            ssx3_ee::s03::OVERRIDE_001AC360,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_c360
        ),
        (
            fake_001ac408,
            ssx3_ee::s03::OVERRIDE_001AC408,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_c408
        ),
        (
            fake_001ac448,
            ssx3_ee::s03::OVERRIDE_001AC448,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_c448
        ),
        (
            fake_001ac9c0,
            ssx3_ee::s03::OVERRIDE_001AC9C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_c9c0
        ),
        (
            fake_001aca88,
            ssx3_ee::s03::OVERRIDE_001ACA88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_ca88
        ),
        (
            fake_001acb48,
            ssx3_ee::s03::OVERRIDE_001ACB48,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_cb48
        ),
        (
            fake_001accd0,
            ssx3_ee::s03::OVERRIDE_001ACCD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_ccd0
        ),
        (
            fake_001acdd0,
            ssx3_ee::s03::OVERRIDE_001ACDD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_cdd0
        ),
        (
            fake_001ad130,
            ssx3_ee::s03::OVERRIDE_001AD130,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_d130
        ),
        (
            fake_001b1f88,
            ssx3_ee::s03::OVERRIDE_001B1F88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1f88
        ),
        (
            fake_001b3f78,
            ssx3_ee::s03::OVERRIDE_001B3F78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_3f78
        ),
        (
            fake_001b6ed0,
            ssx3_ee::s03::OVERRIDE_001B6ED0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_6ed0
        ),
        (
            fake_001b88f0,
            ssx3_ee::s03::OVERRIDE_001B88F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_88f0
        ),
        (
            fake_001bd428,
            ssx3_ee::s03::OVERRIDE_001BD428,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_d428
        ),
        (
            fake_001bd460,
            ssx3_ee::s03::OVERRIDE_001BD460,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_d460
        ),
        (
            fake_001bd540,
            ssx3_ee::s03::OVERRIDE_001BD540,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_d540
        ),
        (
            fake_001bd610,
            ssx3_ee::s03::OVERRIDE_001BD610,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_d610
        ),
        (
            fake_001bd848,
            ssx3_ee::s03::OVERRIDE_001BD848,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_d848
        ),
        (
            fake_001bd8c8,
            ssx3_ee::s03::OVERRIDE_001BD8C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_d8c8
        ),
        (
            fake_001bda88,
            ssx3_ee::s03::OVERRIDE_001BDA88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_da88
        ),
        (
            fake_001bdcf8,
            ssx3_ee::s03::OVERRIDE_001BDCF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_dcf8
        ),
        (
            fake_001bdd60,
            ssx3_ee::s03::OVERRIDE_001BDD60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_dd60
        ),
        (
            fake_001bdf60,
            ssx3_ee::s03::OVERRIDE_001BDF60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_df60
        ),
        (
            fake_001bdfd8,
            ssx3_ee::s03::OVERRIDE_001BDFD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_dfd8
        ),
        (
            fake_001be038,
            ssx3_ee::s03::OVERRIDE_001BE038,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_e038
        ),
        (
            fake_001be0a8,
            ssx3_ee::s03::OVERRIDE_001BE0A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_e0a8
        ),
        (
            fake_001be3a8,
            ssx3_ee::s03::OVERRIDE_001BE3A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_e3a8
        ),
        (
            fake_001be510,
            ssx3_ee::s03::OVERRIDE_001BE510,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_e510
        ),
        (
            fake_001be540,
            ssx3_ee::s03::OVERRIDE_001BE540,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_e540
        ),
        (
            fake_001be720,
            ssx3_ee::s03::OVERRIDE_001BE720,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_e720
        ),
        (
            fake_001be7d8,
            ssx3_ee::s03::OVERRIDE_001BE7D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_e7d8
        ),
        (
            fake_001bf438,
            ssx3_ee::s03::OVERRIDE_001BF438,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_f438
        ),
        (
            fake_001bf5a8,
            ssx3_ee::s03::OVERRIDE_001BF5A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_f5a8
        ),
        (
            fake_001bfbb8,
            ssx3_ee::s03::OVERRIDE_001BFBB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_fbb8
        ),
        (
            fake_001c0418,
            ssx3_ee::s03::OVERRIDE_001C0418,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_0418
        ),
        (
            fake_001c57c0,
            ssx3_ee::s03::OVERRIDE_001C57C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_57c0
        ),
        (
            fake_001ce3c8,
            ssx3_ee::s04::OVERRIDE_001CE3C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_e3c8
        ),
        (
            fake_001da510,
            ssx3_ee::s04::OVERRIDE_001DA510,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a510
        ),
        (
            fake_001da528,
            ssx3_ee::s04::OVERRIDE_001DA528,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a528
        ),
        (
            fake_001da530,
            ssx3_ee::s04::OVERRIDE_001DA530,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a530
        ),
        (
            fake_002561b8,
            ssx3_ee::s06::OVERRIDE_002561B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_61b8
        ),
        (
            fake_002561e0,
            ssx3_ee::s06::OVERRIDE_002561E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_61e0
        ),
        (
            fake_00256258,
            ssx3_ee::s06::OVERRIDE_00256258,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_6258
        ),
        (
            fake_002562d0,
            ssx3_ee::s06::OVERRIDE_002562D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_62d0
        ),
        (
            fake_002563a8,
            ssx3_ee::s06::OVERRIDE_002563A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_63a8
        ),
        (
            fake_002563f8,
            ssx3_ee::s06::OVERRIDE_002563F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_63f8
        ),
        (
            fake_002591b8,
            ssx3_ee::s06::OVERRIDE_002591B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_91b8
        ),
        (
            fake_0025b6d8,
            ssx3_ee::s06::OVERRIDE_0025B6D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b6d8
        ),
        (
            fake_0025b800,
            ssx3_ee::s06::OVERRIDE_0025B800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b800
        ),
        (
            fake_0025c1e0,
            ssx3_ee::s06::OVERRIDE_0025C1E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_c1e0
        ),
        (
            fake_0025c3f8,
            ssx3_ee::s06::OVERRIDE_0025C3F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_c3f8
        ),
        (
            fake_0025c610,
            ssx3_ee::s06::OVERRIDE_0025C610,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_c610
        ),
        (
            fake_0025d770,
            ssx3_ee::s06::OVERRIDE_0025D770,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d770
        ),
        (
            fake_0025d800,
            ssx3_ee::s06::OVERRIDE_0025D800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d800
        ),
        (
            fake_0025d860,
            ssx3_ee::s06::OVERRIDE_0025D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d860
        ),
        (
            fake_0025dac0,
            ssx3_ee::s06::OVERRIDE_0025DAC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_dac0
        ),
        (
            fake_0025f150,
            ssx3_ee::s06::OVERRIDE_0025F150,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f150
        ),
        (
            fake_0025f180,
            ssx3_ee::s06::OVERRIDE_0025F180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f180
        ),
        (
            fake_00260f80,
            ssx3_ee::s06::OVERRIDE_00260F80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_0f80
        ),
        (
            fake_002613c8,
            ssx3_ee::s06::OVERRIDE_002613C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_13c8
        ),
        (
            fake_00261408,
            ssx3_ee::s06::OVERRIDE_00261408,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_1408
        ),
        (
            fake_00261460,
            ssx3_ee::s06::OVERRIDE_00261460,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_1460
        ),
        (
            fake_00262768,
            ssx3_ee::s07::OVERRIDE_00262768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_2768
        ),
        (
            fake_002636f0,
            ssx3_ee::s07::OVERRIDE_002636F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_36f0
        ),
        (
            fake_00264d80,
            ssx3_ee::s07::OVERRIDE_00264D80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_4d80
        ),
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
        ),
        (
            fake_002c27c0,
            ssx3_ee::s08::OVERRIDE_002C27C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_27c0
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ),
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7d70
        ),
        (
            fake_00317e30,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e30
        ),
        (
            fake_00317e98,
            ssx3_ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e98
        ),
        (
            fake_00318260,
            ssx3_ee::s10::OVERRIDE_00318260,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260
        ),
        (
            fake_003184e8,
            ssx3_ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039a708,
            ssx3_ee::s13::OVERRIDE_0039A708,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a708
        ),
        (
            fake_0039a738,
            ssx3_ee::s13::OVERRIDE_0039A738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a738
        ),
        (
            fake_0039a7a8,
            ssx3_ee::s13::OVERRIDE_0039A7A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a7a8
        ),
        (
            fake_0039ab00,
            ssx3_ee::s13::OVERRIDE_0039AB00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_ab00
        ),
        (
            fake_0039b760,
            ssx3_ee::s13::OVERRIDE_0039B760,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b760
        ),
        (
            fake_0039b960,
            ssx3_ee::s13::OVERRIDE_0039B960,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b960
        ),
        (
            fake_0039c870,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c870
        ),
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ),
        (
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_003a1f90,
            ssx3_ee::s13::OVERRIDE_003A1F90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1f90
        ),
        (
            fake_003dbca0,
            ssx3_ee::s14::OVERRIDE_003DBCA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_bca0
        ),
        (
            fake_003dbe20,
            ssx3_ee::s14::OVERRIDE_003DBE20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_be20
        ),
        (
            fake_00416810,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6810
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
    );

    /// The `miss` hook: virtual methods point at `FAKE + slot`, outside the function table.
    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    /// The fifth to eighth argument registers the callee really reads (journaled).
    fn consumed_extended(target: u32) -> u32 {
        match target {
            NET_STATE_OPEN_KEYBOARD => 3,
            ACCOUNT_MEM_CTOR | BUDDY_SET_PRESENCE => 2,
            _ => 0,
        }
    }

    /// Log the call (arguments through the oracle, extended arguments in the journal), then
    /// answer from the forced tables or the target's default; optionally mutate guest memory
    /// after the call and unwind at the chosen call index.
    fn fake(c: &mut Cpu, target: u32) {
        // The old body's private sprintf + StrHash-on-a-stack-buffer pairs (hashed natively by the
        // typed side) are internal: they only write the text / return the real hash. They take
        // no call index, journal slot, forced answer, mutation or unwind point, so both sides see
        // identical indices and journals.
        let stack = (difftest::SP - 0x4000..difftest::SP).contains(&(c.g[A0][0] as u32));
        let internal = target == SPRINTF || (target == STR_HASH && stack);
        let n = if internal {
            u32::MAX
        } else {
            c.bus.read32(CALLS)
        };
        if !internal {
            assert!(n < 96, "unbounded front-end fixture");
            c.bus.write32(CALLS, n + 1);
            if n < 32 {
                let record = JOURNAL + n * 0x40;
                c.bus.write32(record, target);
                for i in 0..consumed_extended(target) {
                    c.bus.write64(record + 8 + 8 * i, c.g[T0 + i as usize][0]);
                }
            }
        }
        fakes::fake_call(c, target);
        match target {
            NET_STATE_GET_POPUP => c.g[V0][0] = POPUP as u64,
            STR_HASH => {
                let string = c.g[A0][0] as u32;
                let value = crate::ui_boundaries::str_hash(c, string);
                c.g[V0][0] = sx(value);
            }
            SPRINTF => {
                // Only "...%d" formats are used: write the text the old body hashes next.
                let (destination, format, number) =
                    (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
                let mut text = Vec::new();
                let mut at = format;
                loop {
                    let byte = c.lbu(at) as u8;
                    if byte == 0 {
                        break;
                    }
                    if byte == b'%' {
                        text.extend_from_slice(format!("{}", number as i32).as_bytes());
                        at = at.wrapping_add(2);
                        continue;
                    }
                    text.push(byte);
                    at = at.wrapping_add(1);
                }
                text.push(0);
                for (i, byte) in text.iter().enumerate() {
                    c.sb(destination.wrapping_add(i as u32), *byte as u64);
                }
                c.g[V0][0] = 0;
            }
            _ => {}
        }
        if internal {
            return;
        }
        for k in 0..16 {
            let entry = TARGET_ANSWERS + 16 * k;
            if c.bus.read32(entry) == target && c.bus.read32(entry + 4) != 0 {
                c.g[V0][0] = c.bus.read64(entry + 8);
            }
        }
        if n < 64 && c.bus.read32(ANSWER_SET + 4 * n) != 0 {
            c.g[V0][0] = c.bus.read64(ANSWERS + 8 * n);
        }
        for k in 0..8 {
            let entry = MUTATIONS + 16 * k;
            if c.bus.read32(entry) == n + 1 {
                let (address, value) = (c.bus.read32(entry + 4), c.bus.read32(entry + 8));
                c.bus.write32(address, value);
            }
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// Whole-register pointer lanes: canonical, high-word garbage, or sign-extended high word.
    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn put(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    /// Argument registers a0..a3, t0..t3.
    fn args(c: &mut Cpu, values: &[u64]) {
        for (i, &value) in values.iter().enumerate() {
            c.g[A0 + i][0] = value;
        }
    }

    /// The address of pooled UI object `k`: its vtable (+8) is the shared UI vtable.
    fn obj(k: u32) -> u32 {
        OBJECTS + 0x200 * (k % 16)
    }

    fn box_at(k: u32) -> u32 {
        BOXES + 0x400 * (k % 4)
    }

    /// Force the answer of the `n`-th call.
    fn force_nth(c: &mut Cpu, n: u32, value: u64) {
        put(c, ANSWER_SET + 4 * n, 1);
        c.bus.write64(ANSWERS + 8 * n, value);
    }

    /// Force the answer of every call of `target` (slot `k`).
    fn force_target(c: &mut Cpu, k: u32, target: u32, value: u64) {
        let entry = TARGET_ANSWERS + 16 * k;
        put(c, entry, target);
        put(c, entry + 4, 1);
        c.bus.write64(entry + 8, value);
    }

    /// After call `after` (1-based) store `value` at `address` (slot `k`).
    fn mutate(c: &mut Cpu, k: u32, after: u32, address: u32, value: u32) {
        let entry = MUTATIONS + 16 * k;
        put(c, entry, after);
        put(c, entry + 4, address);
        put(c, entry + 8, value);
    }

    /// The name hash of the literal at `literal` (the ELF image is loaded).
    fn name_hash(c: &mut Cpu, literal: u32) -> u32 {
        crate::ui_boundaries::str_hash(c, literal)
    }

    /// Makes a widget's hash field (+0x38) the hash of `literal`.
    fn name_widget(c: &mut Cpu, widget: u32, literal: u32) {
        let value = name_hash(c, literal);
        put(c, widget + WIDGET_HASH, value);
    }

    fn unwind_at(c: &mut Cpu, call: u32) {
        put(c, UNWIND_AT, call);
    }

    /// The machine: random registers and objects, the game image (strings, tables), gated
    /// fakes for every register-level callee, and the global objects wired.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        difftest::elf_image(c);
        c.hooks.miss = miss;
        install_fakes();
        put(c, GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x8000).step_by(4) {
            put(c, OWN + offset, rng.next_u32());
        }
        put(c, CALLS, 0);
        put(
            c,
            UNWIND_AT,
            if seed % 6 == 5 {
                (seed / 6) % 7
            } else {
                u32::MAX
            },
        );
        for n in 0..64 {
            put(c, ANSWER_SET + 4 * n, 0);
        }
        for k in 0..16 {
            put(c, TARGET_ANSWERS + 16 * k + 4, 0);
            put(c, MUTATIONS + 16 * k, 0);
        }
        // The UI vtable: every slot the fixtures call through is {delta, FAKE + slot}.
        for slot in SLOTS {
            let delta = ((slot / 8) % 5) as i16 * 4 - 8;
            c.bus.write16(UI_VT + slot, delta as u16);
            put(c, UI_VT + slot + 4, fakes::FAKE + slot);
        }
        for k in 0..16 {
            put(c, obj(k) + 8, UI_VT);
            put(c, obj(k) + 0xa0, obj(k + 3));
            put(c, obj(k) + 0x14, rng.next_u32());
        }
        for k in 0..4 {
            c.sb(box_at(k) + 0x318, (rng.next_u32() % 6) as u64);
            c.sb(box_at(k) + 0x319, (rng.next_u32() % 5) as u64);
        }
        for object in [THIS, WIDGET, PARENT, KEYBOARD] {
            put(c, object + 8, UI_VT);
        }
        // The state: engine, parent, screen -> popup list owner, keyboard popup.
        put(c, THIS + state::ENGINE, OWN + 0x7000);
        put(c, THIS + auth_popup::PARENT, PARENT);
        put(c, THIS + state::SCREEN, SCREEN);
        put(c, SCREEN + 0xd0, SCREEN_OWNER);
        put(c, SCREEN_OWNER + 0x10, LIST_HEAD);
        put(c, THIS + state::KEYBOARD, KEYBOARD);
        put(c, THIS + state::POPUP, obj(15));
        // Globals: the lobby manager, the application (string table), the buddy manager.
        let gp = difftest::GAME_GP;
        put(c, gp.wrapping_sub(0xc8), LOBBY_MAN);
        put(c, gp.wrapping_sub(0x848), APP);
        put(c, gp + 0x238, BUDDY);
        put(c, APP + APP_STRING_TABLE, STRINGS);
        put(c, STRINGS + 4, STR_TABLE);
        c.bus.write16(STR_TABLE + 0x20, 12);
        put(c, STR_TABLE + 0x24, fakes::FAKE + 0x20);
        put(c, LOBBY_MAN + 0xf0, MESSAGE_LIST);
        put(c, MESSAGE_LIST, MESSAGE_LIST);
        put(c, MESSAGE_LIST + 4, MESSAGE_LIST);
        put(c, APP + 0xc4, TEXT_A);
        put(c, APP + 0xc8, TEXT_B);
        put(c, EMAIL_STRING - 8, rng.next_u32() % 3);
        rng
    }

    macro_rules! bt {
        ($name:ident, $old:path, $adapter:path, $entry:expr, $seeds:expr, $returns:expr, $map:expr,
         |$c:ident, $rng:ident, $seed:ident| $body:block) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $adapter(c);
                    if $returns {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|$c: &mut Cpu, seed: u32| {
                        let mut rng = base($c, seed, $entry);
                        let $rng = &mut rng;
                        let $seed = seed;
                        $body
                    },
                    $map,
                    &[],
                );
            }
        };
    }

    const GAME: u32 = difftest::GAME_GP;

    /// Buddy-session fixture shared by every body that revives/drops the online session: the
    /// buddy global may be missing or vanish and return across calls, IsConnected answers
    /// differ per call (indexes 0..2) and the lobby global may be replaced.
    fn buddy_session(c: &mut Cpu, bits: u32, calls_before: u32) {
        let first = calls_before;
        force_nth(c, first, if bits & 1 != 0 { 0 } else { 0x1_0000_0000 });
        force_nth(c, first + 1, if bits & 2 != 0 { 0 } else { 1 });
        force_nth(c, first + 2, if bits & 2 != 0 { 0 } else { 1 });
        if bits & 4 != 0 {
            mutate(c, 0, first + 1, GAME + 0x238, 0);
            mutate(
                c,
                1,
                first + 2,
                GAME + 0x238,
                if bits & 8 != 0 { BUDDY } else { 0 },
            );
        }
        if bits & 16 != 0 {
            mutate(
                c,
                2,
                first + 3,
                GAME + 0x238,
                if bits & 32 != 0 { 0 } else { BUDDY },
            );
            mutate(c, 3, first + 4, GAME - 0xc8, LOBBY_MAN + 0x100);
        }
        if bits & 64 != 0 {
            put(c, GAME + 0x238, 0);
        }
    }

    // Trim/scroll: null scroller, wide flags, every ordering of keep/sel/pos/total, the
    // scroll-to-end by total == pos + 1 or by the flag, the first-line case, the trim loop and
    // both clamp directions (wrap-around sel, newTop <= 0, newSel <= 0).
    bt!(
        text_scroll_trim_and_scroll_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        text_scroll_trim_and_scroll_a,
        0x001a_83d8,
        160,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let lines = rng.next_u32() % 9;
            c.bus.write16(THIS + scroll::LINES, lines as u16);
            let pos = (rng.next_u32() % 5) as u64;
            let total = match rng.next_u32() % 4 {
                0 => pos + 1,
                1 => (pos + 1) | 0x1_0000_0000,
                _ => (rng.next_u32() % 7) as u64,
            };
            let sel = match rng.next_u32() % 6 {
                0 => 0xffff_ffff_ffff_fff0,
                _ => (rng.next_u32() % 11) as u64,
            };
            let flag = |rng: &mut Rng| match rng.next_u32() % 4 {
                0 => 0,
                1 => 0x1_0000_0000,
                _ => 1,
            };
            let this = if seed % 13 == 0 { 0 } else { wide(THIS, seed) };
            let keep = (rng.next_u32() % 10) as u64 | (seed as u64 % 5) << 32;
            let (to_end, trim) = (flag(rng), flag(rng));
            let sel_index = (rng.next_u32() % 8) as u64;
            args(c, &[this, keep, sel, total, pos, sel_index, to_end, trim]);
        }
    );

    // Offline with the buddy session: every branch of the revive sequence (missing buddy,
    // not connected, vanishing/returning buddy global, lobby global replaced).
    bt!(
        fe_set_online_mode_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_set_online_mode_a,
        0x001a_86e8,
        192,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let bits = rng.next_u32();
            let on = match seed % 12 {
                0 => 1,
                1 => 0x1_0000_0000,
                _ => 0,
            };
            args(c, &[on]);
            if seed % 12 == 2 {
                put(c, GAME + 0x238, 0);
            }
            // The first IsConnected (call 0) decides whether the sequence runs at all.
            force_nth(c, 0, if seed % 12 == 3 { 0 } else { 0x1_0000_0000 });
            buddy_session(c, bits >> 1, 1);
        }
    );

    bt!(
        use_existing_account_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_ctor_a,
        0x001a_c010,
        24,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
        }
    );

    bt!(
        use_existing_account_dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_dtor_a,
        0x001a_c068,
        30,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let flags = [0, 1, 2, u64::MAX, 0x1_0000_0001][seed as usize % 5];
            args(c, &[wide(THIS, seed), flags]);
        }
    );

    // The engine is read before the hash call and the lobby global again for each assign.
    bt!(
        use_existing_account_init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_init_a,
        0x001a_c0b8,
        48,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(c, &[wide(THIS, seed)]);
            let screen = [
                0,
                obj(2) as u64,
                0x1_0000_0000,
                0x1_0000_0000 | obj(3) as u64,
            ];
            force_nth(c, 1, screen[seed as usize % 4]);
            mutate(c, 0, 1, THIS + state::ENGINE, rng.next_u32());
            mutate(c, 1, 4, GAME - 0xc8, LOBBY_MAN + 0x100);
        }
    );

    bt!(
        use_existing_account_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_update_a,
        0x001a_c150,
        24,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    (rng.next_u32() as u64) << 32 | rng.next_u32() as u64,
                    rng.next_u32() as u64,
                    u64::MAX,
                ],
            );
        }
    );

    // Every widget name of the chain (and none); the hash field is re-read for each compare, so
    // a mutation after the first hash call changes later answers.
    bt!(
        use_existing_account_on_widget_created_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_widget_created_a,
        0x001a_c170,
        96,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let names = [
                0x0046_2b38,
                0x0046_2b48,
                0x0046_2b58,
                0x0046_2b70,
                0x0046_2b88,
                0x0046_2ba0,
                0x004a_1a80,
            ];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
            put(c, THIS + account::WIDGET_6E0, obj(4));
            if seed as usize % 8 < 7 {
                name_widget(c, WIDGET, names[seed as usize % 8]);
            }
            if seed % 5 == 4 {
                let moved = name_hash(c, names[(seed as usize / 5) % 7]);
                mutate(c, 0, 1, WIDGET + WIDGET_HASH, moved);
            }
        }
    );

    // Empty / non-empty password text (a wide non-zero answer counts as non-empty).
    bt!(
        use_existing_account_check_password_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_check_password_a,
        0x001a_c2b8,
        32,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed)]);
            force_nth(c, 0, [0, 1, 0x1_0000_0000][seed as usize % 3]);
        }
    );

    bt!(
        use_existing_account_check_account_name_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_check_account_name_a,
        0x001a_c360,
        32,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed)]);
            force_nth(c, 0, [0, 1, 0x1_0000_0000][seed as usize % 3]);
        }
    );

    // Name check fails / password check fails / both pass, with whole-register answers.
    bt!(
        use_existing_account_validate_fields_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_validate_fields_a,
        0x001a_c408,
        48,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            let answers = [0, 1, 0x1_0000_0000, u64::MAX];
            args(c, &[wide(THIS, seed)]);
            force_nth(c, 0, answers[seed as usize % 4]);
            force_nth(c, 1, answers[(seed as usize / 4) % 4]);
        }
    );

    // The length word of the email string is 0, 1, 2 (random) or negative.
    bt!(
        use_existing_account_check_email_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_check_email_a,
        0x001a_c448,
        32,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed)]);
            put(c, THIS + account::EMAIL, EMAIL_STRING);
            put(
                c,
                EMAIL_STRING - 8,
                [0, 1, 2, 0xffff_ffff][seed as usize % 4],
            );
        }
    );

    bt!(
        use_existing_account_v25_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_v25_a,
        0x001a_c4f0,
        24,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
        }
    );

    bt!(
        use_existing_account_on_widget_notify_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_widget_notify_a,
        0x001a_c5a8,
        24,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            let key = [9, 0, 1, 0x1_0000_0009, u64::MAX, 8][seed as usize % 6];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed), key]);
        }
    );

    // Accept (5) on every item kind with found/missing objects and passing/failing checks,
    // account memory (6), keyboard done (13), wide actions that dispatch to the base state.
    bt!(
        use_existing_account_on_widget_action_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_widget_action_a,
        0x001a_c5c0,
        192,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let case = seed % 16;
            let variant = seed / 16;
            let (action, kind) = match case {
                0..=5 => (5, case),
                6 => (6, 0),
                7 => (13, 0),
                8 => (0x1_0000_0005, 4),
                9 => (7, 0),
                _ => (5, 7 + case % 3),
            };
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + variant), action]);
            put(c, WIDGET + WIDGET_ID, kind);
            if kind == 2 || kind == 4 {
                force_nth(c, 0, [0, 1, 0x1_0000_0000][variant as usize % 3]);
            }
            let object = if variant & 1 == 0 { obj(5) as u64 } else { 0 };
            force_target(c, 0, FIND_OBJECT, object);
            put(c, KEYBOARD + 0x58, rng.next_u32());
        }
    );

    // The child's kind word picks the handler (or the base); the answer is the callee's v0.
    bt!(
        use_existing_account_on_child_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_child_event_a,
        0x001a_c920,
        48,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            let kinds = [0x80e, 0x80f, 0x81e, 0x82c, 0x80d, 0x810];
            args(
                c,
                &[
                    wide(THIS, seed),
                    wide(WIDGET, seed + 1),
                    rng.next_u32() as u64,
                ],
            );
            put(c, WIDGET + WIDGET_ID, kinds[seed as usize % 6]);
        }
    );

    bt!(
        use_existing_account_on_email_popup_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_email_popup_event_a,
        0x001a_c9c0,
        96,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let kind = [0xf, 0x1_0000_000f, 5, 0xf][seed as usize % 4];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), kind]);
            // CheckEmail is the sixth call of the confirmed path.
            force_nth(c, 5, [0, 1, 0x1_0000_0000, 1][(seed as usize / 4) % 4]);
        }
    );

    // Close (15), cancel (20), a wide close and another kind, over the buddy-session fixtures.
    bt!(
        use_existing_account_on_abort_popup_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_abort_popup_event_a,
        0x001a_ca88,
        192,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let kind = [0xf, 0x14, 0x1_0000_000f, 3][seed as usize % 4];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), kind]);
            buddy_session(c, rng.next_u32(), 0);
        }
    );

    bt!(
        use_existing_account_on_login_popup_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_login_popup_event_a,
        0x001a_cb48,
        96,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let kinds = [0xf, 0x10, 0x11, 0x16, 0x12, 0x1_0000_0010, 0, 0x16, 0x16];
            args(
                c,
                &[
                    wide(THIS, seed),
                    wide(WIDGET, seed + 1),
                    kinds[seed as usize % 9],
                ],
            );
            put(
                c,
                THIS + account::PENDING_LOGIN,
                [0, 1, rng.next_u32()][(seed as usize / 9) % 3],
            );
        }
    );

    // Account memory (15), persona selection (16/20), wide kinds and the base fallthrough.
    bt!(
        use_existing_account_on_save_account_answer_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_save_account_answer_a,
        0x001a_ccd0,
        72,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let kinds = [0xf, 0x10, 0x14, 0x11, 0x1_0000_000f, 0x1_0000_0010];
            args(
                c,
                &[
                    wide(THIS, seed),
                    wide(WIDGET, seed + 1),
                    kinds[seed as usize % 6],
                ],
            );
        }
    );

    // Name (6) and password (7) keyboard results with a found/missing screen object and an
    // empty/non-empty text; the widget at +0x6e0 is a UI object.
    bt!(
        use_existing_account_on_keyboard_done_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_on_keyboard_done_a,
        0x001a_cdd0,
        96,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed)]);
            put(
                c,
                KEYBOARD + WIDGET_ID,
                [6, 7, 8, 6, 7, 5][seed as usize % 6],
            );
            put(c, THIS + account::WIDGET_6E0, obj(1));
            force_target(
                c,
                0,
                FIND_OBJECT,
                if seed & 4 == 0 { obj(5) as u64 } else { 0 },
            );
            force_target(c, 1, STRLEN, if seed & 8 == 0 { 0 } else { 1 });
        }
    );

    // Net events: 0xc9 over every login mode (2, 3, 4 and others), popup errors, the retry popup,
    // a wide id (no match) and the base handler's answer.
    bt!(
        use_existing_account_v31_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        use_existing_account_v31_a,
        0x001a_cef8,
        96,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            let ids = [0xc9, 0xcf, 0xd2, 0xd4, 0xc9, 0x1_0000_00cf, 0xc8, 0xc9];
            args(
                c,
                &[
                    wide(THIS, seed),
                    ids[seed as usize % 8],
                    rng.next_u32() as u64,
                ],
            );
            put(
                c,
                THIS + account::MODE,
                [2, 3, 4, 5, 0][(seed as usize / 8) % 5],
            );
        }
    );

    // The title lookup answers a short text length; a mutation after that call (UStr_Len) can
    // leave a stale buffer pointer for the free branch.
    bt!(
        net_config_auth_popup_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_ctor_a,
        0x001b_6288,
        48,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    wide(WIDGET, seed + 1),
                    rng.next_u32() as u64,
                ],
            );
            force_target(c, 0, USTR_LEN, [0, 3, 0x1_0000_0007, 12][seed as usize % 4]);
            if seed % 3 == 0 {
                mutate(c, 0, 4, THIS + auth_popup::BUFFER, obj(7));
            }
        }
    );

    // Authentication object present/absent (and cleared by the buffer release), buffer set/null.
    bt!(
        net_config_auth_popup_dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_dtor_a,
        0x001b_6368,
        72,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let flags = [0, 1, 3, u64::MAX, 0x1_0000_0001][seed as usize % 5];
            args(c, &[wide(THIS, seed), flags]);
            put(
                c,
                THIS + auth_popup::DNAS,
                if seed % 3 == 0 { 0 } else { DNAS },
            );
            put(
                c,
                THIS + auth_popup::BUFFER,
                if seed % 4 < 2 {
                    0
                } else {
                    rng.next_u32() & !3 | OWN
                },
            );
            if seed % 5 == 4 {
                mutate(c, 0, 1, THIS + auth_popup::DNAS, 0);
            }
        }
    );

    // Screen created or not, status widget found or not, every profile mode (0..7: 4..7 mean 0).
    bt!(
        net_config_auth_popup_init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_init_a,
        0x001b_63e8,
        96,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(c, &[wide(THIS, seed)]);
            let mode = seed % 8;
            put(
                c,
                PROFILE_FLAGS,
                mode << 22 | rng.next_u32() & 0x3f_ffff | rng.next_u32() & 0xfe00_0000,
            );
            // Calls: hash, CreateScreen (1), start, hash, FindObject (4).
            force_nth(
                c,
                1,
                [0, obj(2) as u64, 0x1_0000_0000, obj(2) as u64][(seed as usize / 8) % 4],
            );
            force_nth(c, 4, if seed & 16 == 0 { obj(3) as u64 } else { 0 });
        }
    );

    bt!(
        net_config_auth_popup_on_widget_created_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_on_widget_created_a,
        0x001b_65c0,
        60,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let names = [0x0046_31e8, 0x0046_4278, 0x004a_1ba0, 0x0046_42a0];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
            if seed as usize % 5 < 4 {
                name_widget(c, WIDGET, names[seed as usize % 5]);
            }
        }
    );

    // Phase 2 and a press of either button; every other phase; the DNAS object always present.
    bt!(
        net_config_auth_popup_handle_input_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_handle_input_a,
        0x001b_66b8,
        96,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
            put(
                c,
                THIS + auth_popup::PHASE,
                [2, 2, 2, 1, 3][seed as usize % 5],
            );
            put(c, THIS + auth_popup::DNAS, DNAS);
            let answers = [0, 1, 0x1_0000_0000];
            force_target(c, 0, fakes::FAKE + 0x28, answers[(seed as usize / 5) % 3]);
            force_target(c, 1, fakes::FAKE + 0x30, answers[(seed as usize / 15) % 3]);
        }
    );

    bt!(
        net_config_auth_popup_v24_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_v24_a,
        0x001b_6740,
        24,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    (rng.next_u32() as u64) << 31 | 5,
                    rng.next_u32() as u64,
                ],
            );
        }
    );

    bt!(
        net_config_auth_popup_on_widget_action_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_on_widget_action_a,
        0x001b_6770,
        36,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let action = [0xd, 5, 0x1_0000_000d, 0][seed as usize % 4];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), action]);
        }
    );

    // Phases 1..4 (and others) over DNAS states below/above the thresholds, with and without an
    // account (the strings are copied to the parent), buffers present/absent in the parent.
    bt!(
        net_config_auth_popup_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_update_a,
        0x001b_6798,
        240,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(c, &[wide(THIS, seed)]);
            let phase = [1, 2, 3, 4, 0, 7, 3, 1][seed as usize % 8];
            put(c, THIS + auth_popup::PHASE, phase);
            put(c, THIS + auth_popup::DNAS, DNAS);
            put(
                c,
                DNAS + dnas::STATE,
                [2, 3, 5, 4, 5, 6][(seed as usize / 8) % 6],
            );
            put(
                c,
                DNAS + dnas::HAS_ACCOUNT,
                [0, 1, 0x8000_0000][(seed as usize / 48) % 3],
            );
            for field in [parent::USER, parent::PASSWORD, parent::EXTRA] {
                let value = if rng.next_u32() & 1 == 0 { 0 } else { obj(9) };
                put(c, PARENT + field, value);
            }
            for object in [
                auth_popup::HIDDEN_A,
                auth_popup::HIDDEN_B,
                auth_popup::HIDDEN_C,
                auth_popup::TITLE,
            ] {
                put(c, THIS + object, obj(object >> 2));
            }
            force_target(c, 0, USTR_LEN, rng.next_u32() as u64 % 5);
            force_target(
                c,
                1,
                FIND_OBJECT,
                if seed & 32 == 0 { obj(6) as u64 } else { 0 },
            );
        }
    );

    bt!(
        net_config_auth_popup_on_widget_notify_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_on_widget_notify_a,
        0x001b_6a90,
        24,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            let key = [7, 8, 9, 10, 0x1_0000_0008, 0, u64::MAX][seed as usize % 7];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed), key]);
        }
    );

    // The four constant stubs.
    macro_rules! stub_test {
        ($name:ident, $old:path, $adapter:ident, $entry:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                    c.bus.write32(RESULT + 8, c.pc);
                }
                fakes::boundary_mapped(
                    new,
                    12,
                    &|c: &mut Cpu, seed: u32| {
                        base(c, seed, $entry);
                        args(c, &[wide(THIS, seed), wide(WIDGET, seed), seed as u64]);
                        c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    stub_test!(
        net_config_auth_popup_transition_in_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_transition_a,
        0x001e_0c10
    );
    stub_test!(
        net_config_auth_popup_transition_out_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_transition_a,
        0x001e_0c18
    );
    stub_test!(
        net_config_auth_popup_v32_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_v32_a,
        0x001e_0c20
    );
    stub_test!(
        net_config_auth_popup_v29_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_config_auth_popup_v29_a,
        0x001e_0c28
    );

    /// The lobby state's widget fields point at pooled UI objects, its lists at the list boxes.
    fn wire_lobby(c: &mut Cpu) {
        put(c, THIS + lobby::MENU, obj(0));
        put(c, THIS + lobby::TABS, obj(1));
        put(c, THIS + 0x700, obj(3));
        put(c, THIS + lobby::COUNT_TEXT, obj(5));
        for k in 0..4 {
            put(c, THIS + lobby::LISTS + 4 * k, box_at(k));
            put(c, THIS + lobby::IDS + 4 * k, 0x100 + k);
            put(c, THIS + lobby::TAB_GROUP + 4 * k, obj(8 + k));
            put(c, THIS + lobby::EMPTY_TEXT + 4 * k, obj(12 + k));
        }
        put(c, THIS + lobby::ARROW_UP, obj(6));
        put(c, THIS + lobby::ARROW_DOWN, obj(7));
    }

    /// The old body's stack `sprintf`/`StrHash(buffer)` pairs are internal to the typed side's
    /// native hashing: not compared.
    fn row_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let stack = (difftest::SP - 0x4000..difftest::SP).contains(&(r[1] as u32));
        if r[0] as u32 == SPRINTF || (r[0] as u32 == STR_HASH && stack) {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    bt!(
        lobby_menu_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_ctor_a,
        0x001b_cb58,
        24,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
        }
    );

    bt!(
        lobby_menu_init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_init_a,
        0x001b_cc30,
        48,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(c, &[wide(THIS, seed)]);
            force_nth(
                c,
                1,
                [0, obj(2) as u64, 0x1_0000_0000, obj(3) as u64][seed as usize % 4],
            );
            mutate(c, 0, 1, THIS + state::ENGINE, rng.next_u32());
        }
    );

    bt!(
        lobby_menu_v32_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_v32_a,
        0x001b_cca8,
        160,
        false,
        fakes::kernel_map,
        |c, rng, _seed| {
            buddy_session(c, rng.next_u32(), 0);
        }
    );

    // Reset (also wide), pending refresh or none, the current tab below/above 4 (and -1), the
    // room value above/below the list's entry count (including empty lists).
    bt!(
        lobby_menu_transition_in_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_transition_in_a,
        0x001b_cd18,
        192,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            wire_lobby(c);
            let reset = [0, 1, 0x1_0000_0000, 0, 0, 0][seed as usize % 6];
            args(c, &[wide(THIS, seed), reset]);
            put(c, THIS + lobby::CHANGED, [0, 1, 1][(seed as usize / 6) % 3]);
            put(
                c,
                THIS + lobby::CURRENT_TAB,
                [0, 1, 3, 4, 0xffff_ffff, 7][(seed as usize / 18) % 6],
            );
            put(
                c,
                THIS + lobby::ROOM_VALUE,
                [0, 2, 9, 0xffff_fffe, 5][(seed as usize / 3) % 5],
            );
            if seed & 32 != 0 {
                for k in 0..4 {
                    c.sb(box_at(k) + lobby::BOX_ENTRIES, rng.next_u32() as u64 % 2);
                }
            }
        }
    );

    bt!(
        lobby_menu_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_update_a,
        0x001b_ce18,
        24,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    rng.next_u32() as u64,
                    (rng.next_u32() as u64) << 32,
                    u64::MAX,
                ],
            );
        }
    );

    // Every widget name (menu, text label, the 20 table entries, TextPlayer0..9) and none.
    bt!(
        lobby_menu_on_widget_created_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_widget_created_a,
        0x001b_ce38,
        102,
        false,
        row_map,
        |c, _rng, seed| {
            wire_lobby(c);
            // The old body's row-name format (rodata; on hash words its sprintf overruns the
            // stack buffer). The typed side builds the same "TextPlayer<row>" names.
            difftest::put_c_str(c, 0x0046_4f50, "TextPlayer%d");
            unwind_at(c, u32::MAX);
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
            let case = seed % 34;
            match case {
                0 => name_widget(c, WIDGET, 0x0046_4db0),
                1 => name_widget(c, WIDGET, 0x0046_4dc0),
                2 => name_widget(c, WIDGET, 0x0046_4dd0),
                3..=22 => name_widget(c, WIDGET, LOBBY_WIDGETS[case as usize - 3].0),
                23..=32 => {
                    let name = format!("TextPlayer{}", case - 23);
                    let value = crate::ui_boundaries::str_hash_bytes(name.as_bytes());
                    put(c, WIDGET + WIDGET_HASH, value);
                }
                _ => {}
            }
        }
    );

    // Accept (create/join/none), back to the main menu, tab change, messenger (flags), the item
    // search, keyboard done, wide and unknown actions.
    bt!(
        lobby_menu_on_widget_action_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_widget_action_a,
        0x001b_d1b8,
        280,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            wire_lobby(c);
            let case = seed % 14;
            let variant = seed / 14;
            let action = [5, 5, 5, 6, 7, 7, 8, 8, 9, 9, 13, 10, 0x1_0000_0006, 4][case as usize];
            let item = if variant % 4 == 3 {
                wide(WIDGET, seed + 1)
            } else {
                WIDGET as u64
            };
            args(c, &[wide(THIS, seed), item, action]);
            let k = variant % 4;
            match case {
                0 => {
                    put(c, THIS + 0x700, WIDGET);
                    if variant & 1 != 0 {
                        put(c, THIS + lobby::IDS + 4 * k, WIDGET);
                    }
                }
                1 => put(c, THIS + lobby::IDS + 4 * k, WIDGET),
                3 | 11 | 12 | 13 => {}
                4 | 5 => put(
                    c,
                    obj(4) + 0x18,
                    [0, 2, 3, 4, 9, 0xffff_ffff][variant as usize % 6],
                ),
                6 | 7 => put(c, THIS + 0x1c, [0, 2, 6, 1, 4][variant as usize % 5]),
                8 | 9 => {
                    if variant & 4 == 0 {
                        put(c, THIS + lobby::LISTS + 4 * k, WIDGET);
                    }
                    force_target(
                        c,
                        0,
                        LOBBY_ROOM_FLAGGED,
                        [0, 1, 0x1_0000_0000][variant as usize % 3],
                    );
                }
                10 => put(c, KEYBOARD + WIDGET_ID, [8, 7, 9][variant as usize % 3]),
                _ => {}
            }
            if case < 2 {
                let room = [3, u64::MAX, 0x1_0000_ffff, 0x1_ffff_ffff][(variant as usize / 4) % 4];
                force_target(c, 1, LIST_GET_VALUE, room);
            }
            c.sb(WIDGET + lobby::BOX_VALUE, rng.next_u32() as u64 % 5);
        }
    );

    bt!(
        lobby_menu_on_keyboard_done_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_keyboard_done_a,
        0x001b_d428,
        36,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed)]);
            put(c, KEYBOARD + WIDGET_ID, [8, 7, 9][seed as usize % 3]);
        }
    );

    // A missing/empty/non-empty (also wide) password and an arbitrary room lane.
    bt!(
        lobby_menu_enter_room_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_enter_room_a,
        0x001b_d460,
        72,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let password = [
                0,
                TEXT_A as u64,
                TEXT_A as u64,
                0x1_0000_0000 | TEXT_B as u64,
            ][seed as usize % 4];
            args(
                c,
                &[
                    wide(THIS, seed),
                    (rng.next_u32() as u64) << 32 | 7,
                    password,
                ],
            );
            force_target(c, 0, STRLEN, [0, 1, 0x1_0000_0000][(seed as usize / 4) % 3]);
        }
    );

    bt!(
        lobby_menu_request_join_room_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_request_join_room_a,
        0x001b_d540,
        72,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let password = [
                0,
                TEXT_A as u64,
                TEXT_A as u64,
                0x1_0000_0000 | TEXT_B as u64,
            ][seed as usize % 4];
            args(c, &[wide(THIS, seed), wide(TEXT_B, seed), password]);
            force_target(c, 0, STRLEN, [0, 1, 0x1_0000_0000][(seed as usize / 4) % 3]);
        }
    );

    // Empty name (error popup), non-empty with an empty/non-empty extra string.
    bt!(
        lobby_menu_create_room_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_create_room_a,
        0x001b_d610,
        72,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    TEXT_A as u64,
                    (rng.next_u32() as u64) << 32 | 9,
                    wide(TEXT_B, seed),
                ],
            );
            force_nth(c, 0, [0, 1, 0x1_0000_0000][seed as usize % 3]);
            force_nth(c, 4, [0, 1, 0x1_0000_0000][(seed as usize / 3) % 3]);
        }
    );

    // Net events keyed by the low word of the id (also wide), over every tab/list state.
    bt!(
        lobby_menu_v31_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_v31_a,
        0x001b_d738,
        192,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            wire_lobby(c);
            let ids = [
                0xe0,
                0xdf,
                0xdc,
                0xe4,
                0x102,
                0x1_0000_00e0,
                0x1_0000_00df,
                5,
                0xdf,
            ];
            args(
                c,
                &[
                    wide(THIS, seed),
                    ids[seed as usize % 9],
                    rng.next_u32() as u64,
                ],
            );
            put(
                c,
                obj(4) + 0x18,
                [0, 1, 3, 4, 9, 0xffff_ffff][(seed as usize / 9) % 6],
            );
        }
    );

    bt!(
        lobby_menu_on_net_result_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_net_result_a,
        0x001b_d848,
        96,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[wide(THIS, seed), rng.next_u32() as u64, wide(MESSAGE, seed)],
            );
            put(
                c,
                THIS + 0x1c,
                [0, 2, 6, 1, 4, 0x1_0000, 6, 6][seed as usize % 8],
            );
            put(
                c,
                obj(15) + WIDGET_ID,
                [0x828, 0x829, 0x82a, 0x828, 0x829][(seed as usize / 8) % 5],
            );
        }
    );

    // Join result: full/moderated popups, a password request (none given / already given), others.
    bt!(
        lobby_menu_on_join_room_result_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_join_room_result_a,
        0x001b_d8c8,
        120,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(c, &[wide(THIS, seed), wide(MESSAGE, seed + 1)]);
            let kinds = [
                0x6675_6c6c,
                0x7572_6f6d,
                0x7061_7373,
                0x7061_7373,
                0x1234_5678,
                0x8000_0001,
            ];
            put(c, MESSAGE + 8, kinds[seed as usize % 6]);
            put(c, MESSAGE, rng.next_u32());
            put(
                c,
                THIS + lobby::NEEDS_PASSWORD,
                [0, 1, 0, 0x8000_0000][(seed as usize / 6) % 4],
            );
            put(c, THIS + lobby::ROOM_NAME, TEXT_A);
        }
    );

    bt!(
        lobby_menu_on_create_room_result_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_create_room_result_a,
        0x001b_da88,
        72,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(c, &[wide(THIS, seed), wide(MESSAGE, seed + 1)]);
            let kinds = [
                0x6675_6c6c,
                0x6475_706c,
                0x6669_6c74,
                0x1234_5678,
                0x8000_0001,
            ];
            put(c, MESSAGE + 8, kinds[seed as usize % 5]);
            put(c, MESSAGE, rng.next_u32());
        }
    );

    // The tab menu (5), the room menu (4), other widgets/messages; the answer is always 0x101.
    bt!(
        lobby_menu_on_widget_notify_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_widget_notify_a,
        0x001b_dc18,
        144,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            wire_lobby(c);
            let widget = [
                obj(1) as u64,
                obj(0) as u64,
                obj(2) as u64,
                wide(obj(1), 1),
                wide(obj(0), 2),
            ][seed as usize % 5];
            let message = [5, 4, 0, 0x1_0000_0005, 4, 5][(seed as usize / 5) % 6];
            args(
                c,
                &[
                    wide(THIS, seed),
                    widget,
                    message,
                    (rng.next_u32() as u64) << 32 | 3,
                ],
            );
        }
    );

    bt!(
        lobby_menu_on_widget_pair_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_widget_pair_a,
        0x001b_dca0,
        48,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            wire_lobby(c);
            let id = [0x100, 0x101, 0x102, 0x103, 9][seed as usize % 5];
            let message = [0, 1, 2, 0][(seed as usize / 5) % 4];
            args(c, &[wide(THIS, seed), id, message]);
        }
    );

    bt!(
        lobby_menu_on_create_room_popup_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_create_room_popup_event_a,
        0x001b_dcf8,
        60,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let kind = [0xf, 0x1_0000_000f, 5][seed as usize % 3];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), kind]);
        }
    );

    bt!(
        lobby_menu_prompt_room_password_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_prompt_room_password_a,
        0x001b_dd60,
        60,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let kind = [0xf, 0x1_0000_000f, 5][seed as usize % 3];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), kind]);
        }
    );

    bt!(
        lobby_menu_on_child_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_on_child_event_a,
        0x001b_dde8,
        48,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    wide(WIDGET, seed + 1),
                    rng.next_u32() as u64,
                ],
            );
            put(
                c,
                WIDGET + WIDGET_ID,
                [0x823, 0x82a, 0x80e, 0x823][seed as usize % 4],
            );
        }
    );

    bt!(
        lobby_menu_v25_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_v25_a,
        0x001b_de48,
        24,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
        }
    );

    // The id matches one of the four tab ids (also a wide lane) or none.
    bt!(
        lobby_menu_show_room_tab_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_show_room_tab_a,
        0x001b_df60,
        72,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            wire_lobby(c);
            let id = [0x100, 0x101, 0x102, 0x103, 0x104, 0x1_0000_0102][seed as usize % 6];
            args(c, &[wide(THIS, seed), id]);
        }
    );

    bt!(
        lobby_menu_hide_room_tabs_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_hide_room_tabs_a,
        0x001b_dfd8,
        36,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            wire_lobby(c);
            args(c, &[wide(THIS, seed)]);
        }
    );

    // Selected values above/below/equal to the entry count (also negative), empty lists, and a
    // list-box call that replaces a later list's selection.
    bt!(
        lobby_menu_clamp_room_selections_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_clamp_room_selections_a,
        0x001b_e038,
        120,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            wire_lobby(c);
            args(c, &[wide(THIS, seed)]);
            for k in 0..4 {
                let value =
                    [0, 1, 3, 7, 0xffff_ffff, 0x8000_0000, 5][(rng.next_u32() % 7) as usize];
                put(c, THIS + lobby::SELECTED_VALUE + 4 * k, value);
                c.sb(
                    box_at(k) + lobby::BOX_ENTRIES,
                    [0, 1, 2, 4, 5][(rng.next_u32() % 5) as usize],
                );
            }
            if seed & 1 != 0 {
                mutate(c, 0, 1, THIS + lobby::SELECTED_VALUE + 4, 9);
            }
        }
    );

    bt!(
        lobby_menu_refresh_player_list_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_refresh_player_list_a,
        0x001b_e510,
        36,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            wire_lobby(c);
            args(
                c,
                &[
                    wide(THIS, seed),
                    (rng.next_u32() as u64) << 32 | rng.next_u32() as u64,
                ],
            );
        }
    );

    // The up arrow follows "first player != 0", the down arrow "first + 10 < total".
    bt!(
        lobby_menu_update_player_scroll_arrows_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_update_player_scroll_arrows_a,
        0x001b_e720,
        96,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            wire_lobby(c);
            args(c, &[wide(THIS, seed)]);
            put(
                c,
                THIS + lobby::FIRST_PLAYER,
                [0, 3, 0xffff_fff0, 0, 5][seed as usize % 5],
            );
            put(
                c,
                THIS + lobby::PLAYER_TOTAL,
                [5, 12, 13, 100, 3, 0xffff_ff00][(seed as usize / 5) % 6],
            );
            if seed & 64 != 0 {
                mutate(c, 0, 1, THIS + lobby::FIRST_PLAYER, 40);
            }
        }
    );

    bt!(
        login_ctor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_ctor_a,
        0x001b_ee30,
        24,
        true,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
        }
    );

    bt!(
        login_dtor_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_dtor_a,
        0x001b_ee78,
        60,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let flags = [0, 1, 2, u64::MAX, 0x1_0000_0001][seed as usize % 5];
            args(c, &[wide(THIS, seed), flags]);
            put(
                c,
                THIS + LOGIN_BUFFER,
                if seed % 3 == 0 {
                    0
                } else {
                    rng.next_u32() | 0x100
                },
            );
        }
    );

    bt!(
        login_init_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_init_a,
        0x001b_eed0,
        48,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(c, &[wide(THIS, seed)]);
            force_nth(
                c,
                1,
                [0, obj(2) as u64, 0x1_0000_0000, obj(3) as u64][seed as usize % 4],
            );
            mutate(c, 0, 1, THIS + state::ENGINE, rng.next_u32());
        }
    );

    bt!(
        login_update_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_update_a,
        0x001b_ef40,
        24,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    rng.next_u32() as u64,
                    u64::MAX,
                    (rng.next_u32() as u64) << 32,
                ],
            );
        }
    );

    // The error popup (0xc8), saving the account and logging in (0xc9), persona selection
    // (0xd4), a wide id and the base handler's answer.
    bt!(
        login_v31_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_v31_a,
        0x001b_f228,
        72,
        true,
        fakes::kernel_map,
        |c, rng, seed| {
            let ids = [0xc8, 0xc9, 0xd4, 0x1_0000_00c8, 0xc7, 0xc9];
            args(
                c,
                &[
                    wide(THIS, seed),
                    ids[seed as usize % 6],
                    rng.next_u32() as u64,
                ],
            );
        }
    );

    bt!(
        login_v33_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_v33_a,
        0x001b_f378,
        192,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let kind = [0xf, 0x14, 0x1_0000_000f, 3][seed as usize % 4];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), kind]);
            buddy_session(c, rng.next_u32(), 0);
        }
    );

    // Confirmed popup (15): widgets found/missing, the menu item with/without bit 5.
    bt!(
        login_on_account_mem_popup_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_on_account_mem_popup_event_a,
        0x001b_f438,
        120,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            let kind = [0xf, 0x1_0000_000f, 5, 0xf][seed as usize % 4];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), kind]);
            force_target(
                c,
                0,
                FIND_OBJECT,
                if seed & 4 == 0 { obj(5) as u64 } else { 0 },
            );
            put(c, obj(8) + 0x14, if seed & 8 == 0 { 0x20 } else { 0 });
            put(c, obj(5) + 0xa0, if seed & 16 == 0 { obj(8) } else { 0 });
        }
    );

    // Confirmed popup (15) with the next state entered or not; buddy-session fixtures follow.
    bt!(
        login_on_disconnect_popup_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_on_disconnect_popup_event_a,
        0x001b_f5a8,
        240,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let kind = [0xf, 0x1_0000_000f, 0x14, 0x10, 0xf, 0xf][seed as usize % 6];
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1), kind]);
            force_nth(c, 2, [0, 1, 0x1_0000_0000, 1][(seed as usize / 6) % 4]);
            buddy_session(c, rng.next_u32(), 3);
        }
    );

    bt!(
        login_on_child_event_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_on_child_event_a,
        0x001b_f6c0,
        60,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    wide(WIDGET, seed + 1),
                    rng.next_u32() as u64,
                ],
            );
            put(
                c,
                WIDGET + WIDGET_ID,
                [0x82c, 0x80e, 0x848, 0x80f, 0x82c][seed as usize % 5],
            );
        }
    );

    // No item, every accept kind, the log-in-as popup (buffer allocated or failed, old buffer
    // present or not), the online agreement, wide and other actions.
    bt!(
        login_on_widget_action_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_on_widget_action_a,
        0x001b_f758,
        240,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            let case = seed % 12;
            let variant = seed / 12;
            let (action, kind) = match case {
                0..=4 => (5, case),
                5 => (5, 9),
                6 | 7 => (6, 0),
                8 => (8, 0),
                9 => (7, 0),
                10 => (5, 1),
                _ => (0x1_0000_0006, 0),
            };
            let item = if case == 10 {
                0
            } else {
                wide(WIDGET, seed + 1)
            };
            args(c, &[wide(THIS, seed), item, action]);
            put(c, WIDGET + WIDGET_ID, kind);
            put(
                c,
                THIS + LOGIN_BUFFER,
                if variant & 2 == 0 { 0 } else { obj(9) },
            );
            force_target(c, 0, USTR_LEN, rng.next_u32() as u64 % 5);
            force_target(c, 1, STRLEN, rng.next_u32() as u64 % 4);
            force_target(
                c,
                2,
                OPERATOR_NEW_NAMED,
                if variant & 1 == 0 { 0 } else { obj(10) as u64 },
            );
        }
    );

    bt!(
        login_v25_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        login_v25_a,
        0x001b_fae0,
        24,
        false,
        fakes::kernel_map,
        |c, _rng, seed| {
            args(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
        }
    );

    // Both receive stubs: the message record and the list node are appended to the lobby
    // manager's circular list (+0xf0); allocations answer different pointers per call.
    bt!(
        setup_man_client_recv_msg0_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        setup_man_client_recv_msg0_a,
        0x0026_9240,
        24,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    rng.next_u32() as u64,
                    (rng.next_u32() as u64) << 32 | rng.next_u32() as u64,
                    wide(WIDGET, seed),
                ],
            );
        }
    );

    bt!(
        setup_man_client_recv_msg2_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        setup_man_client_recv_msg2_a,
        0x0026_9300,
        24,
        false,
        fakes::kernel_map,
        |c, rng, seed| {
            args(
                c,
                &[
                    wide(THIS, seed),
                    rng.next_u32() as u64,
                    (rng.next_u32() as u64) << 32 | rng.next_u32() as u64,
                ],
            );
        }
    );
}

/// The three entries that used to hold a private `UStr_Sprintf`/`UStr_SprintfAsciiFmt` buffer for
/// the wide text setter (`UpdatePlayersInRoom` 0x1be3a8, `FillPlayerList` 0x1be540 and the login
/// state's `OnWidgetCreated` 0x1bef60), against their generated twins. The old side runs the real
/// formatter (`UStr_Sprintf`, `UStr_SprintfAsciiFmt`, folded: neither its entry nor its subtree
/// is compared) and the real wide setter chain (`0x3a0e90`, `0x3a0eb0`, `UStr_Len`, `UStr_Copy`:
/// their records are dropped, their RAM effect stays in the whole-RAM diff); the typed side formats
/// into a Rust value and calls the owned setter, which makes the same outer calls (the dirty and
/// style slots, `FreeText`, `Allocate`, `CountLines`). Every other callee is a gated fake
/// answering from the call index; the localisation function answers the format or label at
/// `LABEL`, `StrHash` answers the real hash and `strlen` the real length of the remembered
/// account.
#[cfg(test)]
mod text_tests {
    use super::*;
    use crate::difftest::{self, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2};

    // The unit's second private range (0x01150000..0x01160000), own gate and magic.
    const BASE: u32 = 0x0115_0000;
    const GATE: u32 = BASE + 0xf000;
    /// Non-zero while the old side's folded formatter runs: `strlen` is then the real body.
    const REAL: u32 = GATE + 4;
    const MAGIC: u32 = 0x4e33_3742;
    const THIS: u32 = BASE;
    const UI_VT: u32 = BASE + 0x1000;
    const OBJECTS: u32 = BASE + 0x2000;
    const BOXES: u32 = BASE + 0x6000;
    const APP: u32 = BASE + 0x7000;
    const STRINGS: u32 = BASE + 0x7100;
    const STR_TABLE: u32 = BASE + 0x7200;
    const LOBBY_MAN: u32 = BASE + 0x7300;
    const LABEL: u32 = BASE + 0x7400;
    const ANSWERS: u32 = BASE + 0x7800;

    const FREE_TEXT: u32 = 0x003a_0b38;
    const ALLOCATE: u32 = 0x0031_7e30;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const SET_WIDE: u32 = 0x003a_0e90;
    const SET_WIDE_INTERNAL: u32 = 0x003a_0eb0;
    const UNICODE_LEN: u32 = 0x003d_bca0;
    const UNICODE_COPY: u32 = 0x003d_be20;
    const UNICODE_CMP: u32 = 0x003d_be40;
    /// The localisation function the string table's slot 4 points at.
    const LOCALE_GET: u32 = fakes::FAKE + 0x20;

    macro_rules! hooks {
        ($(($name:ident, $slot:path, $old:path, |$c:ident| $body:expr)),* $(,)?) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back($c);
                    }
                    $body
                }
            )*

            fn install() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $name);)*
            }
        };
    }

    hooks!(
        (
            hook_hash,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, STR_HASH)
        ),
        (
            hook_strlen,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| if c.bus.read32(REAL) != 0 {
                ssx3_game_base::difftest::fakes::deleted_body(c)
            } else {
                fake(c, STRLEN)
            }
        ),
        (
            hook_list_value,
            ssx3_ee::s13::OVERRIDE_0039A738,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LIST_GET_VALUE)
        ),
        (
            hook_room_flagged,
            ssx3_ee::s06::OVERRIDE_0025F180,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_ROOM_FLAGGED)
        ),
        (
            hook_peek_room,
            ssx3_ee::s06::OVERRIDE_0025D770,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_PEEK_ROOM)
        ),
        (
            hook_refresh,
            ssx3_ee::s03::OVERRIDE_001BE510,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_REFRESH_PLAYERS)
        ),
        (
            hook_player_count,
            ssx3_ee::s06::OVERRIDE_0025F1B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_PLAYER_COUNT)
        ),
        (
            hook_player_name,
            ssx3_ee::s06::OVERRIDE_0025F1E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_PLAYER_NAME)
        ),
        (
            hook_set_string,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, TEXT_SET_STRING)
        ),
        (
            hook_free_text,
            ssx3_ee::s13::OVERRIDE_003A0B38,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, FREE_TEXT)
        ),
        (
            hook_allocate,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, ALLOCATE)
        ),
        (
            hook_count_lines,
            ssx3_ee::s13::OVERRIDE_003A0B90,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, COUNT_LINES)
        ),
        (
            hook_set_wide,
            ssx3_ee::s13::OVERRIDE_003A0E90,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| ssx3_game_base::difftest::fakes::deleted_body(c)
        ),
        (
            hook_set_wide_internal,
            ssx3_ee::s13::OVERRIDE_003A0EB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| ssx3_game_base::difftest::fakes::deleted_body(c)
        ),
        (
            hook_unicode_len,
            ssx3_ee::s14::OVERRIDE_003DBCA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| ssx3_game_base::difftest::fakes::deleted_body(c)
        ),
        (
            hook_unicode_copy,
            ssx3_ee::s14::OVERRIDE_003DBE20,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| ssx3_game_base::difftest::fakes::deleted_body(c)
        ),
        (
            hook_sprintf,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| {
                c.bus.write32(REAL, 1);
                fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                c.bus.write32(REAL, 0);
            }
        ),
        (
            hook_sprintf_ascii,
            ssx3_ee::s08::OVERRIDE_002C2718,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| {
                c.bus.write32(REAL, 1);
                fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                c.bus.write32(REAL, 0);
            }
        ),
    );

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    /// Log the call, answer from the call index, then the fixture's special answers.
    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        fakes::fake_call(c, target);
        match target {
            STR_HASH => {
                let value = crate::ui_boundaries::str_hash(c, a0 as u32);
                c.g[V0][0] = sx(value);
            }
            STRLEN => c.g[V0][0] = bytes_at(c, a0 as u32).len() as u64,
            COUNT_LINES => c.g[V0][0] = (c.g[V0][0] >> 4) % 4,
            LOCALE_GET => c.g[V0][0] = LABEL as u64,
            _ => {}
        }
        for k in 0..16 {
            let entry = ANSWERS + 16 * k;
            if c.bus.read32(entry) == target && c.bus.read32(entry + 4) != 0 {
                c.g[V0][0] = c.bus.read64(entry + 8);
            }
        }
    }

    /// The old side's wide setter chain is real code whose records are not compared (the typed
    /// side makes the owned setter's outer calls itself).
    fn map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            SET_WIDE | SET_WIDE_INTERNAL | UNICODE_LEN | UNICODE_COPY | UNICODE_CMP => {
                fakes::Map::Drop(0)
            }
            _ => fakes::kernel_map(c, call),
        }
    }

    /// Whole-register pointer lanes: canonical, high-word garbage, or sign-extended high word.
    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn put(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn put_wide(c: &mut Cpu, at: u32, text: &str) {
        let mut units: Vec<u16> = text.encode_utf16().collect();
        units.push(0);
        for (i, unit) in units.iter().enumerate() {
            c.bus.write16(at + 2 * i as u32, *unit);
        }
    }

    fn put_ascii(c: &mut Cpu, at: u32, text: &[u8]) {
        for (i, byte) in text.iter().chain(&[0]).enumerate() {
            c.bus.write8(at + i as u32, *byte);
        }
    }

    /// Force every answer of `target` (slot `k`).
    fn force(c: &mut Cpu, k: u32, target: u32, value: u64) {
        let entry = ANSWERS + 16 * k;
        put(c, entry, target);
        put(c, entry + 4, 1);
        c.bus.write64(entry + 8, value);
    }

    fn obj(k: u32) -> u32 {
        OBJECTS + 0x200 * (k % 32)
    }

    fn box_at(k: u32) -> u32 {
        BOXES + 0x400 * (k % 4)
    }

    /// Random registers and objects, the game image, the gated fakes and the globals wired.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 40);
        difftest::elf_image(c);
        c.hooks.miss = miss;
        install();
        put(c, GATE, MAGIC);
        put(c, REAL, 0);
        c.pc = entry;
        for offset in (0..0x7000).step_by(4) {
            put(c, BASE + offset, rng.next_u32());
        }
        for k in 0..16 {
            put(c, ANSWERS + 16 * k + 4, 0);
        }
        // The UI vtable: every slot is `{delta, FAKE + slot}`.
        for slot in (0..0x130).step_by(8) {
            let delta = ((slot / 8) % 5) as i16 * 4 - 8;
            c.bus.write16(UI_VT + slot, delta as u16);
            put(c, UI_VT + slot + 4, fakes::FAKE + slot);
        }
        for k in 0..32 {
            put(c, obj(k) + 8, UI_VT);
        }
        for k in 0..4 {
            c.sb(box_at(k) + lobby::BOX_ENTRIES, (rng.next_u32() % 4) as u64);
        }
        // Globals: the lobby manager and the application's string table (slot 4 = `LOCALE_GET`).
        let gp = difftest::GAME_GP;
        put(c, gp.wrapping_sub(0xc8), LOBBY_MAN);
        put(c, gp.wrapping_sub(0x848), APP);
        put(c, APP + APP_STRING_TABLE, STRINGS);
        put(c, STRINGS + 4, STR_TABLE);
        c.bus.write16(STR_TABLE + 0x20, 12);
        put(c, STR_TABLE + 0x24, LOCALE_GET);
        rng
    }

    /// The lobby state's rows, count text, menu, room lists and their tab text objects.
    fn wire_lobby(c: &mut Cpu) {
        put(c, THIS + state::VTABLE, UI_VT);
        put(c, THIS + lobby::MENU, obj(29));
        put(c, THIS + lobby::COUNT_TEXT, obj(30));
        for k in 0..lobby::ROW_COUNT {
            put(c, THIS + lobby::ROWS + 4 * k, obj(10 + k));
        }
        for k in 0..lobby::LIST_COUNT {
            put(c, THIS + lobby::LISTS + 4 * k, box_at(k));
            put(c, THIS + lobby::IDS + 4 * k, 0x100 + k);
            put(c, THIS + lobby::EMPTY_TEXT + 4 * k, obj(20 + k));
        }
    }

    const FORMATS: [&str; 3] = ["%d in Room", "%d", "Room %d players"];

    fn update_setup(c: &mut Cpu, seed: u32) {
        let mut rng = base(c, seed, 0x001b_e3a8);
        wire_lobby(c);
        put_wide(c, LABEL, FORMATS[(seed / 7) as usize % 3]);
        let case = seed % 7;
        // Matching id (each list), no match, a wide id that only matches in its low word, and a
        // sign-extended id; two lists with the same id; every list empty.
        let id = match case {
            0..=3 => 0x100 + case as u64,
            4 => 0x1ff,
            5 => 0x1_0000_0100,
            _ => 0xffff_ffff_0000_0101,
        };
        if rng.next_u32() % 3 == 1 {
            put(c, THIS + lobby::IDS + 8, 0x100);
        }
        if rng.next_u32() % 4 == 2 {
            for k in 0..4 {
                c.sb(box_at(k) + lobby::BOX_ENTRIES, 0);
            }
        } else {
            for k in 0..4 {
                c.sb(
                    box_at(k) + lobby::BOX_ENTRIES,
                    1 + (rng.next_u32() % 3) as u64,
                );
            }
        }
        match rng.next_u32() % 3 {
            1 => force(c, 0, LIST_GET_VALUE, u64::MAX),
            2 => force(c, 0, LIST_GET_VALUE, 0x1_0000_0003),
            _ => {}
        }
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = id;
    }

    // Branches reached: a matching list with entries (value, flag, visibility, refresh and
    // peek), a matching empty list (nothing, selected stays -1), the other lists hidden, two lists
    // with the same id (the later value wins), no match (the "%d in Room" text with 0), a
    // matching list whose value is -1 (the same else branch), a value that is not -1 in its low
    // word only; three formats; every fake call (virtual slots, text setter, refresh) can unwind.
    #[test]
    fn lobby_menu_update_players_in_room_boundary() {
        fakes::boundary_mapped(
            lobby_menu_update_players_in_room_a,
            168,
            &update_setup,
            map,
            &[],
        );
    }

    fn fill_setup(c: &mut Cpu, seed: u32) {
        let mut rng = base(c, seed, 0x001b_e540);
        wire_lobby(c);
        put_wide(c, LABEL, FORMATS[(seed / 7) as usize % 3]);
        // No room (-1), a room, -1 in the low word only, a wide room, room 0.
        let room = [
            u64::MAX,
            3,
            0xffff_ffff,
            0x1_0000_0005,
            0,
            u64::MAX,
            0xffff_fff0,
        ][seed as usize % 7];
        put(
            c,
            THIS + lobby::FIRST_PLAYER,
            [0, 3, 8, 0xffff_fffe, 0x7fff_fff8][rng.next_u32() as usize % 5],
        );
        put(
            c,
            THIS + lobby::PLAYER_TOTAL,
            seed.wrapping_mul(0x9e37_79b9),
        );
        force(
            c,
            0,
            LOBBY_PLAYER_COUNT,
            [0, 1, 5, 10, 13, 0x1_0000_0007, 0xffff_ffff, 0x1ff][rng.next_u32() as usize % 8],
        );
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = room;
    }

    // Branches reached: room -1 (total cleared, ten rows hidden and shown static), a room (total
    // from the lobby manager, text, the menu byte, each row either a player or hidden: first player
    // 0/3/8/negative/large against totals 0..13, a total whose low byte differs from its value),
    // -1 in the low word only, a wide room; three formats; unwinds at every call.
    #[test]
    fn lobby_menu_fill_player_list_boundary() {
        fakes::boundary_mapped(lobby_menu_fill_player_list_a, 168, &fill_setup, map, &[]);
    }

    const LOGIN_NAMES: [u32; 6] = [
        0x0046_52c0,
        0x0046_52e0,
        0x0046_52f0,
        0x0046_5300,
        0x0046_5318,
        0x0046_5330,
    ];

    fn login_setup(c: &mut Cpu, seed: u32) {
        let mut rng = base(c, seed, 0x001b_ef60);
        // The old body's "%s %S" format (rodata; the typed side formats with the same literal).
        difftest::put_c_str(c, 0x004a_1bf8, "%s %S");
        let widget = obj(0);
        let name = (seed % 9) as usize;
        let hash = if name < 6 {
            crate::ui_boundaries::str_hash(c, LOGIN_NAMES[name])
        } else {
            rng.next_u32()
        };
        put(c, widget + WIDGET_HASH, hash);
        // No remembered account, a short one, and one filling the whole name field.
        match rng.next_u32() % 3 {
            0 => put_ascii(c, SAVED_ACCOUNT, b""),
            1 => put_ascii(c, SAVED_ACCOUNT, b"Rider"),
            _ => put_ascii(c, SAVED_ACCOUNT, b"AAAAAAAAAAAAAAAA"),
        }
        put_wide(
            c,
            LABEL,
            ["Account", "Delete", ""][rng.next_u32() as usize % 3],
        );
        if rng.next_u32() % 4 == 3 {
            // A null label (`%s` prints "(null)").
            force(c, 0, LOCALE_GET, 0);
        }
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(widget, seed + 1);
        c.g[A2][0] = 0x55aa_55aa;
    }

    // Branches reached: all six name hashes and a name that matches none; the account label and
    // the delete label with and without a remembered account (visible, then static and hidden);
    // the two account fields with and without one; the three buttons; a null label; wide
    // widget lanes; unwinds at every call.
    #[test]
    fn login_on_widget_created_boundary() {
        fakes::boundary_mapped(login_on_widget_created_a, 144, &login_setup, map, &[]);
    }
}

/// Boundary test of `cFEStateLobbyMenu_RefreshRoomLists`: the old body runs for real, including
/// the register-level `cBXString` code it calls (`AssignCStr`, `FindChar`, `Left`, `Right`,
/// `operator=`, `dtor` and what they call); only the allocator and string leaves (`new`, `free`,
/// `memcpy`, `strlen`) and the callees outside the string library are faked. The typed side
/// holds the strings as owned text values, so the register-level `cBXString` entries are
/// not compared; the leaves, the real `strchr`/`strcmp` and every outside call are, with the
/// heap (a bump allocator both sides advance alike) and the strings in it.
#[cfg(test)]
mod room_tests {
    use super::*;
    use crate::difftest::{self, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, SP};

    // The unit's third private range (0x01160000..0x01170000), own gate and magic.
    const BASE: u32 = 0x0116_0000;
    const GATE: u32 = BASE + 0xf000;
    /// The next free heap address.
    const BUMP: u32 = GATE + 4;
    /// The answer of `LobbyMan_GetRoomCount` (a whole register).
    const ROOMS: u32 = GATE + 8;
    const MAGIC: u32 = 0x4e33_3744;
    const THIS: u32 = BASE;
    const UI_VT: u32 = BASE + 0x1000;
    const LISTS: u32 = BASE + 0x2000;
    const LOBBY_MAN: u32 = BASE + 0x1200;
    const NAMES: u32 = BASE + 0x3000;
    const TYPES: u32 = BASE + 0x3200;
    const HEAP: u32 = BASE + 0x4000;
    /// `D_0048DCD4`, the shared empty string of the string library.
    const BX_EMPTY: u32 = 0x0048_dcd4;

    macro_rules! hooks {
        ($(($name:ident, $slot:path, $old:path, |$c:ident| $body:expr)),* $(,)?) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back($c);
                    }
                    $body
                }
            )*

            fn install() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $name);)*
            }
        };
    }

    fn leaf_return(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    hooks!(
        (
            hook_new,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| {
                let size = c.g[A0][0] as u32;
                let at = c.bus.read32(BUMP);
                c.bus.write32(BUMP, at + ((size + 0xf) & !0xf));
                c.g[V0][0] = at as u64;
                leaf_return(c);
            }
        ),
        (
            hook_free,
            ssx3_ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| {
                c.g[V0][0] = 0;
                leaf_return(c);
            }
        ),
        (
            hook_memcpy,
            ssx3_ee::s15::OVERRIDE_0041605C,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| {
                let destination = c.g[A0][0] as u32;
                let source = c.g[A1][0] as u32;
                let count = u32::min(c.g[A2][0] as u32, 0x400);
                for i in 0..count {
                    let byte = c.bus.read8(source.wrapping_add(i));
                    c.bus.write8(destination.wrapping_add(i), byte);
                }
                c.g[V0][0] = c.g[A0][0];
                leaf_return(c);
            }
        ),
        (
            hook_strlen,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| {
                let at = c.g[A0][0] as u32;
                let mut n = 0u32;
                while n < 0x400 && c.bus.read8(at.wrapping_add(n)) != 0 {
                    n += 1;
                }
                c.g[V0][0] = n as u64;
                leaf_return(c);
            }
        ),
        (
            hook_hash,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, STR_HASH)
        ),
        (
            hook_room_count,
            ssx3_ee::s06::OVERRIDE_0025F120,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_ROOM_COUNT)
        ),
        (
            hook_room_name,
            ssx3_ee::s06::OVERRIDE_0025F150,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_ROOM_NAME)
        ),
        (
            hook_clear,
            ssx3_ee::s13::OVERRIDE_0039A670,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LIST_CLEAR)
        ),
        (
            hook_add_ascii,
            ssx3_ee::s13::OVERRIDE_0039A3F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LIST_ADD_ASCII)
        ),
        (
            hook_add_id,
            ssx3_ee::s13::OVERRIDE_0039A568,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LIST_ADD_STRING_ID)
        ),
        (
            hook_clamp,
            ssx3_ee::s03::OVERRIDE_001BE038,
            ssx3_game_base::difftest::fakes::deleted_body,
            |c| fake(c, LOBBY_CLAMP_SELECTIONS)
        ),
    );

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    /// Log the call and answer from the call index; the room count and room names are the
    /// fixture's.
    fn fake(c: &mut Cpu, target: u32) {
        let index = c.g[A1][0];
        fakes::fake_call(c, target);
        match target {
            LOBBY_ROOM_COUNT => c.g[V0][0] = c.bus.read64(ROOMS),
            LOBBY_ROOM_NAME => {
                let name = NAMES + 0x20 * (index as u32 % 8);
                c.g[V0][0] = wide(name, index as u32);
            }
            _ => {}
        }
    }

    /// The old body's `cBXString` calls the typed side folds into Rust: not compared.
    fn map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            // ctor_copy, Release, dtor, AllocBuffer, AllocBeforeWrite, AssignCopy, AllocCopy,
            // assign, AssignCStr, FindChar, Right, Left.
            0x0031_7fe8 | 0x0031_80b8 | 0x0031_8260 | 0x0031_8040 | 0x0031_8188 | 0x0031_83d8
            | 0x0031_81e8 | 0x0031_8448 | 0x0031_84e8 | 0x0031_8c18 | 0x0031_9028 | 0x0031_90a8 => {
                fakes::Map::Drop(0)
            }
            _ => fakes::kernel_map(c, call),
        }
    }

    /// Whole-register pointer lanes: canonical, high-word garbage, or sign-extended high word.
    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn put(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn put_ascii(c: &mut Cpu, at: u32, text: &[u8]) {
        for (i, byte) in text.iter().chain(&[0]).enumerate() {
            c.bus.write8(at + i as u32, *byte);
        }
    }

    fn list_at(k: u32) -> u32 {
        LISTS + 0x100 * k
    }

    /// The room file names: each of the four types, an empty extension, no dot, an unknown base,
    /// a leading dot, a second dot, and the empty name.
    const ROOM_NAMES: [&[u8]; 10] = [
        b"tour.abc",
        b"free.x",
        b"race.hello",
        b"chat.y",
        b"chat.",
        b"nodot",
        b"other.zzz",
        b".lead",
        b"tour.a.b",
        b"",
    ];

    fn room_setup(c: &mut Cpu, seed: u32) {
        let mut rng: Rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ 0x001b_e0a8, 0);
        c.hooks.miss = miss;
        install();
        put(c, GATE, MAGIC);
        put(c, BUMP, HEAP);
        c.pc = 0x001b_e0a8;
        for offset in (0..0x1000).step_by(4) {
            put(c, THIS + offset, rng.next_u32());
        }
        // The UI vtable: every slot is `{delta, FAKE + slot}`.
        for slot in (0..0x130).step_by(8) {
            let delta = ((slot / 8) % 5) as i16 * 4 - 8;
            c.bus.write16(UI_VT + slot, delta as u16);
            put(c, UI_VT + slot + 4, fakes::FAKE + slot);
        }
        for k in 0..lobby::LIST_COUNT {
            put(c, list_at(k) + 8, UI_VT);
            put(c, THIS + lobby::LISTS + 4 * k, list_at(k));
        }
        // Globals: the lobby manager, the shared empty string, the four type names.
        let gp = difftest::GAME_GP;
        put(c, gp.wrapping_sub(0xc8), LOBBY_MAN);
        put(c, gp + 0xda0, BX_EMPTY);
        put(c, BX_EMPTY - 0xc, 0xffff_ffff);
        put(c, BX_EMPTY - 8, 0);
        put(c, BX_EMPTY - 4, 0);
        c.bus.write8(BX_EMPTY, 0);
        for (k, name) in [b"tour", b"free", b"race", b"chat"].into_iter().enumerate() {
            put_ascii(c, TYPES + 0x10 * k as u32, name);
            put(
                c,
                gp.wrapping_add(ROOM_TYPE_NAMES[k] as u32),
                TYPES + 0x10 * k as u32,
            );
        }
        // The old frame's per-list counts are uninitialised stack: start them at zero (the
        // typed side counts from zero), which keeps the test off those undefined reads.
        let sp = c.g[SP][0] as u32;
        for k in 0..4 {
            put(c, sp.wrapping_sub(0x100).wrapping_add(0x30 + 4 * k), 0);
        }
        let rooms: u64 = match seed % 11 {
            10 => u64::MAX,
            n => [0u64, 1, 2, 3, 5, 6][n as usize % 6],
        };
        c.bus.write64(ROOMS, rooms);
        for slot in 0..8u32 {
            let pick = (rng.next_u32() as usize + seed as usize + slot as usize * 3) % 10;
            put_ascii(c, NAMES + 0x20 * slot, ROOM_NAMES[pick]);
        }
        c.g[A0][0] = wide(THIS, seed);
    }

    // Branches reached: no rooms, a negative count, and one to six rooms of random names from
    // the table above (every list gets entries or stays empty and shows the "no rooms" entry; a
    // name with no dot, a leading dot, an empty extension or base, two dots, the empty name;
    // a base that matches none); the name pointers with high-word garbage or a sign-extended
    // high word; shared and private buffers through `operator=` (the base and extension strings
    // are reused from room to room).
    #[test]
    fn lobby_menu_refresh_room_lists_boundary() {
        fakes::boundary_mapped(lobby_menu_refresh_room_lists_a, 132, &room_setup, map, &[]);
    }
}
