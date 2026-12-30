//! Online front-end states, part 4: `cFEStateSelectPersona`, `cFEStateOnlineCharacterSelect`,
//! `cFEStateNetCreateRoomPopup` and `cFEStateStats`. Guest layouts (state, popup, widget and
//! global words) stay where the register-level front end still reads them; locals, loops and
//! switches are native. Cycles, saved-register spills and guest stack frames are absent; the
//! few callee pointer buffers (a colour vector, a size vector a virtual slot fills) borrow the
//! stack for one call only, as `festatecharselect` does; formatted text is owned Rust.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{OwnedFault, WArg, ustr_sprintf_ascii_checked};

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
pub fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + field` sign-extended into a whole register (an interior pointer).
pub fn sub(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw base+field`, sign-extended.
pub fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
pub fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `gp + offset` (a global's address).
pub fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
pub fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
pub fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The UTF-16 units of the guest string at `at`, up to its NUL (bounded: the old formatter
/// halts on an unterminated string).
fn units_at(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut units = Vec::new();
    loop {
        let unit = c.lhu(at.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 || units.len() >= 0x1000 {
            return units;
        }
        units.push(unit);
    }
}

/// An old-code fault of the owned formatter: halt with its message.
fn text_fault<T>(c: &mut Cpu, pc: u32, fault: OwnedFault) -> Result<T, Unwound> {
    c.fatal(pc, &format!("UStr_Sprintf: {fault:?}"));
    Err(Unwound)
}

/// `GetHashValue32(string)`: the whole `v0`.
pub fn hash(c: &mut Cpu, string: u32) -> Result<u64, Unwound> {
    call(c, STR_HASH, &[string as u64])
}

/// A gcc 2.9x virtual call: the object's vtable pointer is at `object + vtable_field`, the slot
/// `{ i16 delta; i16; u32 fn }` at `slot`; `this = object + delta`, then up to three more
/// arguments.
pub fn virtual_call(
    c: &mut Cpu,
    object: u64,
    vtable_field: u32,
    slot: u32,
    args: &[u64],
) -> Result<u64, Unwound> {
    assert!(args.len() <= 3);
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    let mut full = [0u64; 4];
    full[0] = sx((object as u32).wrapping_add(delta as u32));
    for (i, &value) in args.iter().enumerate() {
        full[i + 1] = value;
    }
    call(c, target, &full[..args.len() + 1])
}

/// `ui->setVisible(visible)`: slot 0x48 of the widget's vtable at +8.
pub fn set_visible(c: &mut Cpu, widget: u64, visible: u64) -> Result<u64, Unwound> {
    virtual_call(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[visible])
}

/// The popup configuration shared by many states: `popup + 0xbc` (a `cFEPopupConfirm` block).
pub fn popup_config(popup: u64) -> u64 {
    sub(popup, popup::CONFIG)
}

// ---------------------------------------------------------------------------------------------
// Layouts.

/// `cFEState` / `NetFEState` fields.
pub mod state {
    pub const VTABLE: u32 = 0x08;
    pub const KIND: u32 = 0x0c;
    pub const MODE: u32 = 0x14;
    pub const ENGINE: u32 = 0x10;
    pub const PARENT: u32 = 0x20;
    pub const SCREEN: u32 = 0x40;
}

/// The popup object `NetFEState_GetPopup` hands out.
pub mod popup {
    pub const CONFIG: u32 = 0xbc;
    pub const BUTTONS: u32 = 0xc0;
    pub const TITLE: u32 = 0xc4;
    pub const COUNT: u32 = 0x14c;
    pub const ID: u32 = 0x150;
    pub const F164: u32 = 0x164;
    pub const F168: u32 = 0x168;
}

/// Widget fields (`cUIThing` / `cUIText`).
pub const WIDGET_VTABLE: u32 = 0x08;
pub const WIDGET_FLAGS: u32 = 0x14;
pub const WIDGET_ACTION_ID: u32 = 0x18;
pub const WIDGET_HASH: u32 = 0x38;
pub const WIDGET_SET_VISIBLE: u32 = 0x48;

/// gp-relative globals.
pub const GP_NET_GLOBALS: i32 = -0xc8; // D_004A3028
pub const GP_APP: i32 = -0x848; // D_004A28A8
pub const GP_NET_MANAGER: i32 = 0x2dc; // D_004A33CC
pub const GP_NET_STATE: i32 = 0x238; // D_004A3328

/// The net globals struct (`D_004A3028`).
pub mod net_globals {
    pub const COUNT: u32 = 0x6c;
    pub const NAMES: u32 = 0x70;
}

// ---------------------------------------------------------------------------------------------
// Guest callees (addresses of the register-level code this unit still calls).

pub const STR_HASH: u32 = 0x0031_7670;
pub const ALLOC_NAMED: u32 = 0x0031_7d70;
pub const STRLEN: u32 = 0x0041_6810;
pub const SPRINTF: u32 = 0x0041_7828;
pub const ADD_SCREEN: u32 = 0x0039_7cc0;
pub const PLAY_FRAME: u32 = 0x0039_c870;
pub const NET_FE_STATE_CTOR: u32 = 0x001a_8500;
pub const NET_FE_STATE_INIT: u32 = 0x001a_8768;
pub const NET_FE_STATE_UPDATE: u32 = 0x001a_8770;
pub const NET_FE_STATE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
pub const NET_FE_STATE_GOTO_NEXT: u32 = 0x001a_8a40;
pub const NET_FE_STATE_HANDLE_NET_EVENT: u32 = 0x001a_8e40;
pub const NET_FE_STATE_OPEN_KEYBOARD: u32 = 0x001a_9150;
pub const NET_FE_STATE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
pub const NET_FE_STATE_SHOW_POPUP: u32 = 0x001a_9bc0;
pub const NET_FE_STATE_GET_POPUP: u32 = 0x001a_9c50;
pub const NET_FE_STATE_SHOW_SESSION_LOST: u32 = 0x001a_b288;
pub const POPUP_SET_OPTION_TEXT: u32 = 0x001c_57c0;
pub const POPUP_SET_OPTION_CONFIRM: u32 = 0x001c_5878;
pub const MENU_SET_COUNT: u32 = 0x001d_a528;
pub const MENU_SET_TITLE: u32 = 0x001d_a530;
pub const MENU_SET_ITEM: u32 = 0x001d_a510;
pub const LIST_GET_ITEM: u32 = 0x0039_7870;
pub const TEXT_SET_ASCII: u32 = 0x003a_0c50;
pub const TEXT_SET_STRING_ID: u32 = 0x003a_1000;
pub const SCREEN_GET_OBJECT: u32 = 0x0039_d860;
pub const NET_ACCOUNT_MEM_CTOR: u32 = 0x001b_6ed0;
pub const UI_LIST_PUSH: u32 = 0x0039_f290;
pub const GLOBALS_SELECT_PERSONA: u32 = 0x0025_cd28;
pub const GLOBALS_REMOVE_PERSONA: u32 = 0x0025_d428;
pub const GLOBALS_ADD_PERSONA: u32 = 0x0025_d1b8;
pub const GLOBALS_RESET: u32 = 0x0025_b800;
pub const NET_STATE_ENSURE: u32 = 0x0026_0f80;
pub const NET_STATE_QUERY: u32 = 0x0026_1460;
pub const NET_STATE_OPEN: u32 = 0x0026_13c8;
pub const NET_STATE_CLOSE: u32 = 0x0026_1408;
pub const KEYBOARD_SET_FLAG: u32 = 0x001c_e3c8;
pub const CREATE_STEP1_CTOR: u32 = 0x001b_88f0;
pub const CREATE_DUPLICATE_CTOR: u32 = 0x001b_bd08;
pub const ONLINE_MAIN_MENU_CTOR: u32 = 0x001b_fbb8;
pub const SUBMIT_PERSONA: u32 = 0x001a_d208;
pub const FILL_PERSONA_LIST: u32 = 0x001a_d3e8;
pub const ON_SAVE_ACCOUNT_POPUP_EVENT: u32 = 0x001a_d930;
pub const ON_SUBMIT_RESULT: u32 = 0x001a_dc30;
pub const EMPTY_CHILD_HANDLER: u32 = 0x001a_94d8;
pub const CHAR_TO_LIST_INDEX: u32 = 0x001b_0f28;
pub const SHOW_OPPONENT_CHAR: u32 = 0x001b_1760;
pub const FILL_PLAYER_INFO: u32 = 0x001b_1808;
pub const SHIFT_FRAME_LAYER: u32 = 0x001b_1a08;
pub const SHOW_CHARACTER: u32 = 0x001b_1b10;
pub const SHOW_CHAR_STATS: u32 = 0x001b_1b98;
pub const ON_QUIT_POPUP_EVENT: u32 = 0x001b_1f18;
pub const VALIDATE_ROOM_NAME: u32 = 0x001b_ec78;
pub const STATS_REFRESH_RESULTS: u32 = 0x001c_3310;

// ---------------------------------------------------------------------------------------------
// cFEStateSelectPersona

pub mod persona {
    pub const KEYBOARD: u32 = 0x69c;
    pub const SUBMITTING: u32 = 0x6d0;
    pub const SELECTED: u32 = 0x6d4;
    pub const VTABLE_VALUE: u32 = 0x0047_0000 - 0x70b0;
    pub const KIND: u32 = 0x38;
    pub const ON_CHILD_EVENT_SLOT: u32 = 0x108;
    pub const SET_UI_STATE_SLOT: u32 = 0x90;
}

/// `cFEStateSelectPersona_ctor(this, ui)`: the net front-end base state (with a null third
/// argument), then the persona-select vtable and kind.
pub fn select_persona_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, ui, 0])?;
    wr(c, this, state::KIND, persona::KIND as u64);
    wr(c, this, state::VTABLE, persona::VTABLE_VALUE as u64);
    wr(c, this, persona::SUBMITTING, 0);
    Ok(this)
}

/// `cFEStateSelectPersona_Init(this)`: the persona screen, started at frame 0; then the base
/// state's init (whose answer is ours).
pub fn select_persona_init(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_0000 + 0x2dc8)?;
    let screen = call(c, ADD_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    call(c, NET_FE_STATE_INIT, &[this])
}

/// `cFEStateSelectPersona_Update(this)`: the base state's update.
pub fn select_persona_update(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_UPDATE, &[this])
}

/// `cFEStateSelectPersona_createPersona(this, name)`: a name shorter than three characters
/// asks again (popup 0x814); otherwise the name popup (0x815) and the new persona are made.
pub fn select_persona_submit(c: &mut Cpu, this: u64, name: u64) -> Flow {
    let length = call(c, STRLEN, &[name])?;
    if (length as i64) < 3 {
        let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
        wr(c, popup, popup::CONFIG, 1);
        let config = popup_config(popup);
        let title = hash(c, 0x0046_0000 + 0x15f8)?;
        wr(c, popup, popup::BUTTONS, 3);
        wr(c, popup, popup::TITLE, title);
        let text = hash(c, 0x0046_0000 + 0x1618)?;
        call(c, POPUP_SET_OPTION_TEXT, &[config, 0, text])?;
        wr(c, popup, popup::ID, 0x814);
        call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    } else {
        let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
        wr(c, popup, popup::CONFIG, 0);
        let title = hash(c, 0x0046_0000 + 0x2de0)?;
        wr(c, popup, popup::F164, 0);
        wr(c, popup, popup::TITLE, title);
        wr(c, popup, popup::BUTTONS, 3);
        wr(c, popup, popup::ID, 0x815);
        call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
        let globals = gp_word(c, GP_NET_GLOBALS);
        call(c, GLOBALS_ADD_PERSONA, &[globals, name])?;
    }
    Ok(())
}

/// `cFEStateSelectPersona_OnWidgetCreated(this, widget)`: fills the persona list, clears an
/// entry's action id, or sets one of two texts, by the widget's hash.
pub fn select_persona_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, WIDGET_HASH);
    let globals = gp_word(c, GP_NET_GLOBALS);
    if id == hash(c, 0x0046_0000 + 0x2e00)? {
        call(c, FILL_PERSONA_LIST, &[this, widget])?;
        return Ok(());
    }
    let id = rd(c, widget, WIDGET_HASH);
    if id == hash(c, 0x0046_0000 + 0x2e10)? {
        wr(c, widget, WIDGET_ACTION_ID, u64::MAX);
        return Ok(());
    }
    let id = rd(c, widget, WIDGET_HASH);
    if id == hash(c, 0x0046_0000 + 0x2e20)? {
        let name = rd(c, globals, 0x48);
        call(c, TEXT_SET_ASCII, &[widget, name])?;
        return Ok(());
    }
    let id = rd(c, widget, WIDGET_HASH);
    if id == hash(c, 0x0046_0000 + 0x2e30)? {
        let string = hash(c, 0x0046_0000 + 0x2e40)?;
        call(c, TEXT_SET_STRING_ID, &[widget, string])?;
    }
    Ok(())
}

/// `cFEStateSelectPersona_FillPersonaList(this, list)`: one row per persona name (shown),
/// then "new persona" rows up to four.
pub fn select_persona_fill_list(c: &mut Cpu, _this: u64, list: u64) -> Flow {
    let globals = gp_word(c, GP_NET_GLOBALS);
    let mut row: u64 = 0;
    let mut name_slot = sub(globals, net_globals::NAMES);
    if (rd(c, globals, net_globals::COUNT) as i64) > 0 {
        loop {
            let item = call(c, LIST_GET_ITEM, &[sub(list, 0x74), row])?;
            wr(c, item, WIDGET_ACTION_ID, row);
            row += 1;
            let name = c.lw(name_slot as u32);
            name_slot = sx((name_slot as u32).wrapping_add(4));
            call(c, TEXT_SET_ASCII, &[item, name])?;
            set_visible(c, item, 1)?;
            let count = rd(c, globals, net_globals::COUNT);
            if (row as i64) >= (count as i64) {
                break;
            }
        }
    }
    if (row as i64) < 4 {
        loop {
            let item = call(c, LIST_GET_ITEM, &[sub(list, 0x74), row])?;
            wr(c, item, WIDGET_ACTION_ID, row);
            row += 1;
            let string = hash(c, 0x0046_0000 + 0x2e58)?;
            call(c, TEXT_SET_STRING_ID, &[item, string])?;
            set_visible(c, item, 1)?;
            if (row as i64) >= 4 {
                break;
            }
        }
    }
    Ok(())
}

/// `cFEStateSelectPersona_v25(this, menu)`: the four-item option menu (the first item is
/// the persona confirmation).
pub fn select_persona_v25(c: &mut Cpu, menu: u64) -> Flow {
    call(c, MENU_SET_COUNT, &[menu, 4])?;
    let title = hash(c, 0x0046_0000 + 0x2e70)?;
    wr(c, menu, 0x54, title);
    let text = hash(c, 0x0046_0000 + 0x2e88)?;
    call(c, MENU_SET_TITLE, &[menu, 0, text])?;
    let text = hash(c, 0x0046_0000 + 0x2ea0)?;
    call(c, MENU_SET_TITLE, &[menu, 1, text])?;
    let text = hash(c, 0x0046_0000 - 0x1a0)?;
    call(c, MENU_SET_ITEM, &[menu, 0, text, 3])?;
    let text = hash(c, 0x0046_0000 + 0x2eb8)?;
    call(c, MENU_SET_ITEM, &[menu, 1, text, 2])?;
    let text = hash(c, 0x0046_0000 + 0x2c50)?;
    call(c, MENU_SET_ITEM, &[menu, 2, text, 0])?;
    let text = hash(c, 0x0046_0000 + 0x14e8)?;
    call(c, MENU_SET_ITEM, &[menu, 3, text, 1])?;
    Ok(())
}

/// The net-state preamble the persona list and the "new account" popups share: make sure the
/// net state exists and is open, reset the net globals, and close the state.
fn net_state_prepare(c: &mut Cpu) -> Flow {
    if gp_word(c, GP_NET_STATE) == 0 {
        call(c, NET_STATE_ENSURE, &[])?;
    }
    let net = gp_word(c, GP_NET_STATE);
    let open = call(c, NET_STATE_QUERY, &[net])?;
    let mut net = gp_word(c, GP_NET_STATE);
    if open == 0 {
        let current = gp_word(c, GP_NET_STATE);
        call(c, NET_STATE_OPEN, &[current])?;
        net = gp_word(c, GP_NET_STATE);
    }
    if net == 0 {
        let globals = gp_word(c, GP_NET_GLOBALS);
        call(c, GLOBALS_RESET, &[globals])?;
    }
    let net = gp_word(c, GP_NET_STATE);
    call(c, NET_STATE_CLOSE, &[net])?;
    let globals = gp_word(c, GP_NET_GLOBALS);
    call(c, GLOBALS_RESET, &[globals])?;
    Ok(())
}

/// Pushes a new `cFEStateNetAccountMem` (id 0x832) onto the state list of the screen's
/// owner.
fn push_account_mem_state(c: &mut Cpu, this: u64) -> Flow {
    let memory = call(c, ALLOC_NAMED, &[0xb10, 0x0046_0000 + 0x2d10, 0, 0])?;
    let engine = rd(c, this, state::ENGINE);
    let account = call(c, NET_ACCOUNT_MEM_CTOR, &[memory, engine, this, 0, 0, 0])?;
    wr(c, account, WIDGET_ACTION_ID, 0x832);
    let screen = rd(c, this, state::SCREEN);
    let owner = rd(c, screen, 0xd0);
    let list = rd(c, owner, 0x10);
    call(c, UI_LIST_PUSH, &[sub(list, 0x18), account])?;
    Ok(())
}

/// `cFEStateSelectPersona_OnWidgetAction(this, widget, action)`.
pub fn select_persona_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    let case = (action as u32).wrapping_sub(5);
    match case {
        // A list row (or the "new persona" row) was chosen.
        0 => {
            let row = rd(c, widget, WIDGET_ACTION_ID);
            let globals = gp_word(c, GP_NET_GLOBALS);
            if row == u64::MAX {
                let memory = call(c, ALLOC_NAMED, &[0x6f4, 0x0046_0000 + 0x2ed0, 0, 0])?;
                let engine = rd(c, this, state::ENGINE);
                let next = call(c, CREATE_STEP1_CTOR, &[memory, engine, 0])?;
                call(c, NET_FE_STATE_GOTO_NEXT, &[this, next])?;
                return Ok(());
            }
            let count = rd(c, globals, net_globals::COUNT);
            if (row as i64) < (count as i64) {
                call(c, GLOBALS_SELECT_PERSONA, &[globals, row])?;
                wr(c, this, persona::SUBMITTING, 1);
            } else {
                let title = hash(c, 0x0046_0000 + 0x2e58)?;
                call(
                    c,
                    NET_FE_STATE_OPEN_KEYBOARD,
                    &[this, widget, title, 0x004a_0000 + 0x1408, 0, u64::MAX, 0xc],
                )?;
                let keyboard = rd(c, this, persona::KEYBOARD);
                wr(c, keyboard, 0x58, 1);
                let keyboard = rd(c, this, persona::KEYBOARD);
                call(c, KEYBOARD_SET_FLAG, &[keyboard, 0x4b, 1, 2])?;
                let keyboard = rd(c, this, persona::KEYBOARD);
                call(c, KEYBOARD_SET_FLAG, &[keyboard, 0x35, 0, 2])?;
                wr(c, this, persona::SUBMITTING, 0);
            }
            Ok(())
        }
        // The account button: prepare the net state, then the account-memory screen.
        1 => {
            net_state_prepare(c)?;
            push_account_mem_state(c, this)
        }
        // Delete a persona: ask first (popup 0x816).
        3 => {
            let row = rd(c, widget, WIDGET_ACTION_ID);
            if (row as i64) < 0 {
                return Ok(());
            }
            let globals = gp_word(c, GP_NET_GLOBALS);
            let count = rd(c, globals, net_globals::COUNT);
            if (row as i64) >= (count as i64) {
                return Ok(());
            }
            wr(c, this, persona::SELECTED, row);
            let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
            wr(c, popup, popup::CONFIG, 2);
            let config = popup_config(popup);
            let title = hash(c, 0x0046_0000 + 0x2ee8)?;
            wr(c, popup, popup::BUTTONS, 3);
            wr(c, popup, popup::TITLE, title);
            let text = hash(c, 0x0046_0000 + 0x2f08)?;
            call(c, POPUP_SET_OPTION_TEXT, &[config, 0, text])?;
            let text = hash(c, 0x0046_0000 + 0x2c88)?;
            call(c, POPUP_SET_OPTION_TEXT, &[config, 1, text])?;
            let text = hash(c, 0x0046_0000 + 0x2f18)?;
            call(c, POPUP_SET_OPTION_CONFIRM, &[config, 0, text, 1])?;
            wr(c, popup, popup::F168, 1);
            wr(c, popup, popup::ID, 0x816);
            call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
            Ok(())
        }
        // The keyboard's name entry was accepted.
        8 => {
            let keyboard = rd(c, this, persona::KEYBOARD);
            call(c, SUBMIT_PERSONA, &[this, sub(keyboard, 0x74)])?;
            Ok(())
        }
        9 => Ok(()),
        _ => {
            call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
            Ok(())
        }
    }
}

/// `cFEStateSelectPersona_OnChildEvent(this, event, action)`: the delete popup (0x816) goes
/// to the virtual `v33`, the save-account popup (0x819) to its handler, others to the base.
pub fn select_persona_on_child_event(c: &mut Cpu, this: u64, event: u64, action: u64) -> Flow {
    match rd(c, event, WIDGET_ACTION_ID) {
        0x816 => {
            virtual_call(
                c,
                this,
                state::VTABLE,
                persona::ON_CHILD_EVENT_SLOT,
                &[event, action, this],
            )?;
        }
        0x819 => {
            call(c, ON_SAVE_ACCOUNT_POPUP_EVENT, &[this, event, action, this])?;
        }
        _ => {
            call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, action, this])?;
        }
    }
    Ok(())
}

/// `cFEStateSelectPersona_OnSaveAccountPopupEvent(this, event, action)`: a confirmed save
/// (action 0xf) opens the account-memory screen after the base handler.
pub fn select_persona_on_save_account_popup_event(
    c: &mut Cpu,
    this: u64,
    event: u64,
    action: u64,
) -> Flow {
    if action != 0xf {
        call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, action])?;
        return Ok(());
    }
    call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, 0xf])?;
    push_account_mem_state(c, this)
}

/// `cFEStateSelectPersona_v33(this, event, action)`: a confirmed delete (action 0xf) removes
/// the selected persona before the base handler.
pub fn select_persona_v33(c: &mut Cpu, this: u64, event: u64, action: u64) -> Flow {
    if action != 0xf {
        call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, action])?;
        return Ok(());
    }
    let globals = gp_word(c, GP_NET_GLOBALS);
    let selected = rd(c, this, persona::SELECTED);
    call(c, GLOBALS_REMOVE_PERSONA, &[globals, selected])?;
    call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, 0xf])?;
    Ok(())
}

/// `cFEStateSelectPersona_v31(this, code, extra)`: net events. Most codes are handled here
/// (answer -1); unknown ones go to the base state, whose answer is ours.
pub fn select_persona_v31(c: &mut Cpu, this: u64, code: u64, extra: u64) -> Result<u64, Unwound> {
    let case = (code as u32).wrapping_sub(0xd6);
    // The 0x104 / 0xd6 / 0xd8 arms fall through into each other, as the original switch does.
    let (popup_rows, close_list, bind_screen) = match case {
        0x2e => (true, true, true),   // 0x104
        0x00 => (false, true, true),  // 0xd6
        0x02 => (false, false, true), // 0xd8
        0x03 => {
            // 0xd9
            let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
            wr(c, popup, popup::CONFIG, 0);
            let title = hash(c, 0x0046_0000 + 0x2f58)?;
            wr(c, popup, popup::F164, 0);
            wr(c, popup, popup::TITLE, title);
            wr(c, popup, popup::BUTTONS, 3);
            wr(c, popup, popup::ID, 0x817);
            call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
            return Ok(u64::MAX);
        }
        0x2c => {
            // 0x102
            call(c, ON_SUBMIT_RESULT, &[this, extra])?;
            return Ok(u64::MAX);
        }
        0x3b => {
            // 0x111
            let memory = call(c, ALLOC_NAMED, &[0x6d0, 0x0046_0000 - 0xd8, 0, 0])?;
            let engine = rd(c, this, state::ENGINE);
            let menu = call(c, ONLINE_MAIN_MENU_CTOR, &[memory, engine])?;
            call(c, NET_FE_STATE_GOTO_NEXT, &[this, menu])?;
            return Ok(u64::MAX);
        }
        0x0b => return Ok(u64::MAX), // 0xe1
        _ => {
            return call(c, NET_FE_STATE_HANDLE_NET_EVENT, &[this, code, extra]);
        }
    };
    if popup_rows {
        net_state_prepare(c)?;
        let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
        wr(c, popup, popup::CONFIG, 1);
        let config = popup_config(popup);
        let title = hash(c, 0x0046_0000 + 0x2f78)?;
        wr(c, popup, popup::BUTTONS, 3);
        wr(c, popup, popup::TITLE, title);
        let text = hash(c, 0x0046_0000 + 0x1618)?;
        call(c, POPUP_SET_OPTION_TEXT, &[config, 0, text])?;
        wr(c, popup, popup::F164, 0);
        wr(c, popup, popup::ID, 0x819);
        call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    }
    if close_list {
        let engine = rd(c, this, state::ENGINE);
        call(c, 0x0039_f190, &[sub(engine, 0x18), 1])?;
    }
    if bind_screen {
        let table = rd(c, this, state::VTABLE);
        let delta = c.lh(at(table, persona::SET_UI_STATE_SLOT));
        let receiver = sx((this as u32).wrapping_add(delta as u32));
        let id = hash(c, 0x0046_0000 + 0x2e00)?;
        let screen = rd(c, this, state::SCREEN);
        let object = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
        let target = c.lw(at(table, persona::SET_UI_STATE_SLOT + 4)) as u32;
        call(c, target, &[receiver, object])?;
    }
    Ok(u64::MAX)
}

/// `cFEStateSelectPersona_OnSubmitResult(this, message)`: the answer to a persona request,
/// by the message's id (`dupl`: duplicate name, `inam`: invalid name, `filt`: filtered).
pub fn select_persona_on_submit_result(c: &mut Cpu, this: u64, message: u64) -> Flow {
    let id = rd(c, message, 8);
    if id == sx(0x6669_6c74) {
        return submit_result_filtered(c, this);
    }
    if sx(0x6669_6c74) < id {
        if id == sx(0x696e_616d) {
            return submit_result_invalid(c, this);
        }
    } else if id == sx(0x6475_706c) {
        let memory = call(c, ALLOC_NAMED, &[0x6e0, 0x0046_0000 + 0x3090, 0, 0])?;
        let engine = rd(c, this, state::ENGINE);
        let next = call(c, CREATE_DUPLICATE_CTOR, &[memory, engine, 0])?;
        call(c, NET_FE_STATE_GOTO_NEXT, &[this, next])?;
        return Ok(());
    }
    let first = rd(c, message, 0);
    call(c, NET_FE_STATE_HANDLE_NET_EVENT, &[this, first, message])?;
    Ok(())
}

fn submit_result_invalid(c: &mut Cpu, this: u64) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    wr(c, popup, popup::CONFIG, 1);
    let config = popup_config(popup);
    let title = hash(c, 0x0046_0000 + 0x15f8)?;
    wr(c, popup, popup::BUTTONS, 3);
    wr(c, popup, popup::TITLE, title);
    let text = hash(c, 0x0046_0000 + 0x1618)?;
    call(c, POPUP_SET_OPTION_TEXT, &[config, 0, text])?;
    wr(c, popup, popup::ID, 0x818);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

fn submit_result_filtered(c: &mut Cpu, this: u64) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    wr(c, popup, popup::CONFIG, 1);
    let config = popup_config(popup);
    let (title, id) = if rd(c, this, persona::SUBMITTING) == 0 {
        (hash(c, 0x0046_0000 + 0x30a8)?, 0x818)
    } else {
        (hash(c, 0x0046_0000 + 0x20c8)?, 0x83d)
    };
    wr(c, popup, popup::TITLE, title);
    wr(c, popup, popup::BUTTONS, 3);
    wr(c, popup, popup::ID, id);
    let text = hash(c, 0x0046_0000 + 0x1618)?;
    call(c, POPUP_SET_OPTION_TEXT, &[config, 0, text])?;
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEStateOnlineCharacterSelect

pub mod online {
    pub const SELECTED_LIST: u32 = 0x6d0;
    pub const SAVED_CHAR: u32 = 0x6d8;
    pub const LOCKED: u32 = 0x6dc;
    pub const CHAR_ID: u32 = 0x6e0;
    pub const KIND: u32 = 0x41;
    pub const VTABLE_VALUE: u32 = 0x0047_0000 - 0x73f0;
    /// `characterOrder[10]` (ids by list position).
    pub const CHARACTER_ORDER: u32 = 0x0044_0000 + 0xf68;
    /// `D_00534B30`: the lobby's player table; the opponent's character at +0x32c.
    pub const LOBBY: u32 = 0x0053_0000 + 0x4b30;
    pub const LOBBY_OPPONENT: u32 = 0x32c;
    pub const LOBBY_ALL_ZERO: u32 = 0x0053_0000 + 0x4b34;
    pub const OWN_STATS: u32 = 0x0053_0000 + 0x4fd8;
    pub const STAT_ROWS: u32 = 0x0044_0000 + 0x12c8;
    pub const SET_STATIC_SLOT: u32 = 0x40;
    pub const SET_COLOUR_SLOT: u32 = 0x58;
    pub const WIDGET_V06_SLOT: u32 = 0x30;
    pub const WIDGET_V24_SLOT: u32 = 0xc0;
    pub const CHARACTERS: u32 = 30;
}

pub const BE_GET_BE: u32 = 0x0014_dc80;
pub const BE_GET_INTERFACE: u32 = 0x0014_dd58;
pub const BE_PLAYER_NAME: u32 = 0x0014_eec8;
pub const BE_PLAYER_CHAR_ID: u32 = 0x0014_7488;
pub const BE_CLEAR_SELECTION: u32 = 0x0014_74a8;
pub const LIST_ADD_ENTRY_ASCII: u32 = 0x0039_a3f8;
pub const LIST_SELECTED_INDEX: u32 = 0x0039_a738;
pub const LIST_SET_SELECTED: u32 = 0x0039_a7a8;
pub const MANAGER_SELECT: u32 = 0x0026_5018;
pub const MANAGER_DESELECT: u32 = 0x0026_5140;
pub const MANAGER_PREVIEW: u32 = 0x0026_4f88;
pub const MANAGER_NOTIFY: u32 = 0x0026_5768;
pub const TEXT_SET_STRING: u32 = 0x003a_0e90;
pub const FORMAT_STRING: u32 = 0x002c_2718;
pub const STAT_VALUE_SET: u32 = 0x0039_c428;
pub const CHAT_ROOM_CTOR: u32 = 0x001b_1f88;
pub const LOBBY_CHECK: u32 = 0x0025_da90;
pub const CREATE_LOBBY_CTOR: u32 = 0x0019_2d00;

/// `cFEStateOnlineCharacterSelect_EmptyChildHandler`: nothing.
pub fn online_select_empty_child_handler() {}

/// `cFEStateOnlineCharacterSelect_CharToListIndex(character)`: its position in the
/// character order table, or -1.
pub fn online_select_char_to_list_index(c: &mut Cpu, character: u64) -> u64 {
    for index in 0..10u32 {
        if character != c.lb(online::CHARACTER_ORDER.wrapping_add(index)) {
            continue;
        }
        return index as u64;
    }
    u64::MAX
}

/// `cFEStateOnlineCharacterSelect_ctor(this, ui)`.
pub fn online_select_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, ui, 0])?;
    wr(c, this, state::VTABLE, online::VTABLE_VALUE as u64);
    wr(c, this, online::LOCKED, 1);
    wr(c, this, state::KIND, online::KIND as u64);
    wr(c, this, online::SAVED_CHAR, 0);
    Ok(this)
}

/// `cFEStateOnlineCharacterSelect_Init(this)`: the screen, then every character's stats row
/// hidden/initialised.
pub fn online_select_init(c: &mut Cpu, this: u64) -> Flow {
    wr(c, this, online::CHAR_ID, 0);
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_0000 + 0x3800)?;
    let screen = call(c, ADD_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    for index in 0..online::CHARACTERS as u64 {
        call(c, SHOW_CHAR_STATS, &[this, index, 1, 0])?;
    }
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_Update(this)`: the base state's update.
pub fn online_select_update(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_UPDATE, &[this])
}

/// `cFEStateOnlineCharacterSelect_onGainTransition(this, active)`: on gaining the screen,
/// show the list's character and the opponent's, and unlock.
pub fn online_select_on_gain_transition(
    c: &mut Cpu,
    this: u64,
    active: u64,
) -> Result<u64, Unwound> {
    if active == 0 {
        return Ok(0);
    }
    let list = rd(c, this, online::SELECTED_LIST);
    let index = call(c, LIST_SELECTED_INDEX, &[list])?;
    call(c, SHOW_CHARACTER, &[this, index, 0])?;
    let app = gp_word(c, GP_APP);
    let backend = rd(c, app, 0x78);
    call(c, BE_GET_INTERFACE, &[backend, 7])?;
    let opponent = c.lw(online::LOBBY + online::LOBBY_OPPONENT);
    if (opponent as i64) >= 0 {
        call(c, SHOW_OPPONENT_CHAR, &[this, opponent])?;
        let opponent = c.lw(online::LOBBY + online::LOBBY_OPPONENT);
        call(c, SHOW_CHARACTER, &[this, opponent, 1])?;
    }
    call(c, FILL_PLAYER_INFO, &[this])?;
    wr(c, this, online::LOCKED, 0);
    Ok(0)
}

/// `(1.0, 0, 0, 0)` handed to a widget's `setColour` (slot 0x58), which reads it by pointer.
fn set_red(c: &mut Cpu, widget: u64) -> Result<u64, Unwound> {
    lend(c, 0x10, |c, colour| {
        c.sw(colour, 1.0f32.to_bits() as u64);
        for word in 1..4 {
            c.sw(colour + 4 * word, 0);
        }
        virtual_call(
            c,
            widget,
            WIDGET_VTABLE,
            online::SET_COLOUR_SLOT,
            &[sx(colour)],
        )
    })
}

/// `cFEStateOnlineCharacterSelect_OnWidgetCreated(this, widget)`: the character list box is
/// filled and selects the saved character; the opponent's name box is made red.
pub fn online_select_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, WIDGET_HASH);
    if id == hash(c, 0x0046_0000 + 0x3818)? {
        let flags = rd(c, widget, WIDGET_FLAGS);
        wr(c, widget, WIDGET_FLAGS, flags & !1);
        let mut entry = online::CHARACTER_ORDER;
        loop {
            let library = call(c, BE_GET_BE, &[])?;
            let players = call(c, BE_GET_INTERFACE, &[library, 2])?;
            let character = c.lb(entry);
            let name = call(c, BE_PLAYER_NAME, &[players, character, 0])?;
            let character = c.lb(entry);
            entry += 1;
            call(c, LIST_ADD_ENTRY_ASCII, &[widget, name, character])?;
            if entry >= online::CHARACTER_ORDER + 10 {
                break;
            }
        }
        let flags = rd(c, widget, WIDGET_FLAGS);
        wr(c, widget, WIDGET_FLAGS, flags & !1);
        set_visible(c, widget, 1)?;
        let app = gp_word(c, GP_APP);
        let backend = rd(c, app, 0x78);
        let local = call(c, BE_GET_INTERFACE, &[backend, 1])?;
        let character = call(c, BE_PLAYER_CHAR_ID, &[local, 0])?;
        wr(c, this, online::CHAR_ID, character);
        let index = call(c, CHAR_TO_LIST_INDEX, &[character])?;
        call(c, LIST_SET_SELECTED, &[widget, index & 0xff])?;
        wr(c, this, online::SELECTED_LIST, widget);
        virtual_call(c, widget, WIDGET_VTABLE, online::WIDGET_V24_SLOT, &[1])?;
        return Ok(());
    }
    let id = rd(c, widget, WIDGET_HASH);
    if id == hash(c, 0x0046_0000 + 0x3830)? {
        call(c, TEXT_SET_ASCII, &[widget, 0x004a_0000 + 0x1390])?;
        set_red(c, widget)?;
    }
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_OnWidgetAction(this, widget, action)`: accept (5) locks the
/// choice in, back (6) asks to quit or unlocks, a list change (9) previews the character.
pub fn online_select_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match action {
        5 => {
            if rd(c, this, online::LOCKED) != 0 {
                return Ok(());
            }
            if gp_word(c, GP_NET_MANAGER) == 0 {
                return Ok(());
            }
            let list = rd(c, this, online::SELECTED_LIST);
            let index = call(c, LIST_SELECTED_INDEX, &[list])?;
            let saved = rd(c, this, online::CHAR_ID);
            let app = gp_word(c, GP_APP);
            if saved != index {
                let backend = rd(c, app, 0x78);
                let local = call(c, BE_GET_INTERFACE, &[backend, 1])?;
                call(c, BE_CLEAR_SELECTION, &[local, 0, 0])?;
                virtual_call(c, local, 0x0c, 8, &[])?;
            }
            let list = rd(c, this, online::SELECTED_LIST);
            let manager = gp_word(c, GP_NET_MANAGER);
            let index = call(c, LIST_SELECTED_INDEX, &[list])?;
            call(c, MANAGER_SELECT, &[manager, index])?;
            let own = c.lb(at(this, state::MODE));
            wr(c, this, online::SAVED_CHAR, own);
            virtual_call(c, widget, WIDGET_VTABLE, online::SET_STATIC_SLOT, &[1])?;
            call(c, SHIFT_FRAME_LAYER, &[this, 1, 0])?;
            wr(c, this, online::LOCKED, 1);
            Ok(())
        }
        6 => {
            if rd(c, this, online::LOCKED) == 0 {
                let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
                wr(c, popup, popup::CONFIG, 2);
                let config = popup_config(popup);
                let title = hash(c, 0x0046_0000 - 0x268)?;
                wr(c, popup, popup::BUTTONS, 3);
                wr(c, popup, popup::TITLE, title);
                let text = hash(c, 0x0046_0000 - 0x2338)?;
                call(c, POPUP_SET_OPTION_TEXT, &[config, 0, text])?;
                let text = hash(c, 0x0046_0000 - 0x328)?;
                call(c, POPUP_SET_OPTION_TEXT, &[config, 1, text])?;
                wr(c, popup, popup::ID, 0x838);
                wr(c, popup, popup::F168, 1);
                call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
            } else {
                let manager = gp_word(c, GP_NET_MANAGER);
                call(c, MANAGER_DESELECT, &[manager])?;
                virtual_call(c, widget, WIDGET_VTABLE, online::SET_STATIC_SLOT, &[0])?;
                call(c, SHIFT_FRAME_LAYER, &[this, 0, 0])?;
                wr(c, this, online::LOCKED, 0);
            }
            Ok(())
        }
        9 => {
            let id = rd(c, widget, WIDGET_HASH);
            if id == hash(c, 0x0046_0000 + 0x3818)? {
                let list = rd(c, this, online::SELECTED_LIST);
                let manager = gp_word(c, GP_NET_MANAGER);
                let index = call(c, LIST_SELECTED_INDEX, &[list])?;
                call(c, MANAGER_PREVIEW, &[manager, index])?;
                let list = rd(c, this, online::SELECTED_LIST);
                let index = call(c, LIST_SELECTED_INDEX, &[list])?;
                call(c, SHOW_CHARACTER, &[this, index, 0])?;
            }
            call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
            Ok(())
        }
        _ => {
            call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
            Ok(())
        }
    }
}

/// `cFEStateOnlineCharacterSelect_v25(this, menu)`: the three-item option menu.
pub fn online_select_v25(c: &mut Cpu, menu: u64) -> Flow {
    call(c, MENU_SET_COUNT, &[menu, 3])?;
    let title = hash(c, 0x0046_0000 + 0x3848)?;
    wr(c, menu, 0x54, title);
    let text = hash(c, 0x0046_0000 + 0x3868)?;
    call(c, MENU_SET_TITLE, &[menu, 0, text])?;
    let text = hash(c, 0x0046_0000 + 0x3890)?;
    call(c, MENU_SET_ITEM, &[menu, 0, text, 4])?;
    let text = hash(c, 0x0046_0000 + 0x38b0)?;
    call(c, MENU_SET_ITEM, &[menu, 1, text, 0])?;
    let text = hash(c, 0x0046_0000 + 0x14e8)?;
    call(c, MENU_SET_ITEM, &[menu, 2, text, 1])?;
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_HandleInput(this, widget)`: while locked (or when there is
/// no net manager) the widget's own `v06` decides, inverted; otherwise no.
pub fn online_select_handle_input(c: &mut Cpu, this: u64, widget: u64) -> Result<u64, Unwound> {
    let locked = rd(c, this, online::LOCKED);
    if locked == 0 && gp_word(c, GP_NET_MANAGER) != 0 {
        return Ok(0);
    }
    let answer = virtual_call(c, widget, WIDGET_VTABLE, online::WIDGET_V06_SLOT, &[])?;
    Ok(answer ^ 1)
}

/// `cFEStateOnlineCharacterSelect_v31(this, code, extra)`: net events.
pub fn online_select_v31(c: &mut Cpu, this: u64, code: u64, extra: u64) -> Result<u64, Unwound> {
    match (code as u32).wrapping_sub(0xe0) {
        // 0xf3: the opponent's character arrived.
        0x13 => {
            let app = gp_word(c, GP_APP);
            let backend = rd(c, app, 0x78);
            call(c, BE_GET_INTERFACE, &[backend, 7])?;
            let opponent = c.lw(online::LOBBY + online::LOBBY_OPPONENT);
            if (opponent as i64) >= 0 {
                call(c, SHOW_OPPONENT_CHAR, &[this, opponent])?;
                let opponent = c.lw(online::LOBBY + online::LOBBY_OPPONENT);
                call(c, SHOW_CHARACTER, &[this, opponent, 1])?;
            }
            Ok(0)
        }
        // 0xf5 / 0xf7: the opponent locked in / unlocked.
        0x15 => {
            call(c, SHIFT_FRAME_LAYER, &[this, 1, 1])?;
            Ok(0)
        }
        0x17 => {
            call(c, SHIFT_FRAME_LAYER, &[this, 0, 1])?;
            Ok(0)
        }
        // The session was lost or refused.
        0x0e | 0x11 | 0x18 | 0x1a | 0x32 | 0x33 => {
            call(c, NET_FE_STATE_SHOW_SESSION_LOST, &[this, code])?;
            Ok(0)
        }
        // 0xf6: the create-lobby screen.
        0x16 => {
            let memory = call(c, ALLOC_NAMED, &[0x73c, 0x0046_0000 + 0xcc8, 0, 0])?;
            let engine = rd(c, this, state::ENGINE);
            let next = call(c, CREATE_LOBBY_CTOR, &[memory, engine])?;
            call(c, NET_FE_STATE_GOTO_NEXT, &[this, next])?;
            Ok(0)
        }
        // 0x10c: the chat room if the lobby allows it, else the online main menu.
        0x2c => {
            let globals = gp_word(c, GP_NET_GLOBALS);
            let allowed = call(c, LOBBY_CHECK, &[globals])?;
            let blocked = gp_word(c, 0x1d98);
            let next = if allowed != 0 && blocked == 0 {
                let memory = call(c, ALLOC_NAMED, &[0x73c, 0x0046_0000 - 0xf0, 0, 0])?;
                let engine = rd(c, this, state::ENGINE);
                call(c, CHAT_ROOM_CTOR, &[memory, engine])?
            } else {
                let memory = call(c, ALLOC_NAMED, &[0x6d0, 0x0046_0000 - 0xd8, 0, 0])?;
                let engine = rd(c, this, state::ENGINE);
                call(c, ONLINE_MAIN_MENU_CTOR, &[memory, engine])?
            };
            call(c, NET_FE_STATE_GOTO_NEXT, &[this, next])?;
            Ok(0)
        }
        0x00 => Ok(0), // 0xe0
        _ => call(c, NET_FE_STATE_HANDLE_NET_EVENT, &[this, code, extra]),
    }
}

/// `cFEStateOnlineCharacterSelect_ShowOpponentChar(this, character)`: the opponent's name in
/// its text box.
pub fn online_select_show_opponent_char(c: &mut Cpu, this: u64, character: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let library = call(c, BE_GET_BE, &[])?;
    let players = call(c, BE_GET_INTERFACE, &[library, 2])?;
    let name = call(c, BE_PLAYER_NAME, &[players, character, 0])?;
    let id = hash(c, 0x0046_0000 + 0x3830)?;
    let screen = rd(c, this, state::SCREEN);
    let text = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    set_visible(c, text, 1)?;
    call(c, TEXT_SET_ASCII, &[text, name])?;
    Ok(())
}

/// One text box of the player info: the screen's object `label` shows `value`.
fn show_text(c: &mut Cpu, this: u64, label: u32, field: u32) -> Flow {
    let id = hash(c, label)?;
    let screen = rd(c, this, state::SCREEN);
    let text = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    let globals = gp_word(c, GP_NET_GLOBALS);
    if text != 0 {
        let value = rd(c, globals, field);
        call(c, TEXT_SET_ASCII, &[text, value])?;
        set_visible(c, text, 1)?;
    }
    Ok(())
}

/// One formatted text box of the player info: "<localised name><number>".
fn show_formatted(c: &mut Cpu, this: u64, label: u32, field: u32) -> Flow {
    let id = hash(c, label)?;
    let screen = rd(c, this, state::SCREEN);
    let text = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    let app = gp_word(c, GP_APP);
    if text == 0 {
        return Ok(());
    }
    let globals = gp_word(c, GP_NET_GLOBALS);
    let strings = rd(c, app, 0x8c);
    let table = rd(c, strings, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = sx((strings as u32).wrapping_add(delta as u32));
    let key = hash(c, 0x0046_0000 + 0x3550)?;
    let target = c.lw(at(table, 0x24)) as u32;
    let name = call(c, target, &[receiver, key])?;
    let number = rd(c, globals, field);
    // `UStr_SprintfAsciiFmt(buffer, "%s %d", name, number)` on a private buffer: an owned value
    // (the old buffer held 128 units; a longer text overran it and is not reproduced). The
    // text setter takes the units directly (`UIText_SetWideString`'s owned core).
    let label = (name as u32 != 0).then(|| units_at(c, name as u32));
    let units = ustr_sprintf_ascii_checked(
        b"%s %d",
        &[WArg::Wide(label.as_deref()), WArg::Int(number as u32)],
    )
    .or_else(|fault| text_fault(c, FILL_PLAYER_INFO, fault))?;
    crate::ui_runtime_support::ui_text_set_wide_string(c, text, &units)?;
    set_visible(c, text, 1)?;
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_FillPlayerInfo(this)`: the persona's name, id and two
/// formatted numbers.
pub fn online_select_fill_player_info(c: &mut Cpu, this: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    show_text(c, this, 0x0046_0000 + 0x3108, 0x80)?;
    show_text(c, this, 0x0046_0000 + 0x39a0, 0x98)?;
    show_formatted(c, this, 0x0046_0000 + 0x34e8, 0xb8)?;
    show_formatted(c, this, 0x0046_0000 + 0x39b8, 0xcc)?;
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_ShiftFrameLayer(this, forward, local)`: moves the frame
/// layer of the (own / opponent) frame object two steps; for the own frame the name box
/// turns red.
pub fn online_select_shift_frame_layer(c: &mut Cpu, this: u64, forward: u64, local: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let frame = if local != 0 {
        let id = hash(c, 0x0046_0000 + 0x39d0)?;
        let screen = rd(c, this, state::SCREEN);
        let frame = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
        let id = hash(c, 0x0046_0000 + 0x3830)?;
        let screen = rd(c, this, state::SCREEN);
        let name = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
        set_red(c, name)?;
        frame
    } else {
        let id = hash(c, 0x0046_0000 + 0x39e0)?;
        let screen = rd(c, this, state::SCREEN);
        call(c, SCREEN_GET_OBJECT, &[screen, id])?
    };
    if frame == 0 {
        return Ok(());
    }
    let flags = rd(c, frame, WIDGET_FLAGS);
    let layer = ((flags as u32) >> 8) & 0x1f;
    let layer = (if forward == 0 {
        layer.wrapping_sub(2)
    } else {
        layer.wrapping_add(2)
    }) & 0x1f;
    let word = (flags as u32 & !0x1f00) | (layer << 8);
    wr(c, frame, WIDGET_FLAGS, word as u64);
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_ShowCharacter(this, selected, active)`: every character's
/// stats row, the selected one lit; the opponent's name when `active`.
pub fn online_select_show_character(c: &mut Cpu, this: u64, selected: u64, active: u64) -> Flow {
    for index in 0..online::CHARACTERS as u64 {
        if index == selected && active != 0 {
            call(c, SHOW_OPPONENT_CHAR, &[this, index])?;
        }
        let lit = (index == selected) as u64;
        call(c, SHOW_CHAR_STATS, &[this, index, active, lit])?;
    }
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_ShowCharStats(this, index, local, visible)`: shows/hides one
/// character's stats object and, when visible, fills its seven stat bars and numbers.
pub fn online_select_show_char_stats(
    c: &mut Cpu,
    this: u64,
    index: u64,
    local: u64,
    visible: u64,
) -> Flow {
    if index >= 31 {
        return Ok(());
    }
    let row = c.lw(((index as u32) << 2).wrapping_add(online::STAT_ROWS));
    let suffix = if local != 0 {
        0x004a_0000 + 0x1b18
    } else {
        0x004a_0000 + 0x1b20
    };
    // "%s%s" of the row name and the side suffix: private text, hashed natively.
    let name = sprintf_guest_format(
        c,
        0x004a_0000 + 0x19f8,
        &[Arg::GuestStr(row as u32), Arg::GuestStr(suffix)],
    );
    let id = sx(crate::ui_boundaries::str_hash_bytes(&name));
    let screen = rd(c, this, state::SCREEN);
    let object = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if object != 0 {
        virtual_call(c, object, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[visible])?;
    }
    if visible == 0 {
        return Ok(());
    }
    let library = call(c, BE_GET_BE, &[])?;
    let rows = call(c, BE_GET_INTERFACE, &[library, 3])?;
    let app = gp_word(c, GP_APP);
    let backend = rd(c, app, 0x78);
    call(c, BE_GET_INTERFACE, &[backend, 7])?;
    let mut stats = [0u32; 7];
    let (bars, numbers) = if local != 0 {
        for (j, stat) in stats.iter_mut().enumerate() {
            *stat = c.lbu(online::OWN_STATS + j as u32) as u32;
        }
        (0x0044_0000 + 0x1350, 0x0044_0000 + 0x1378)
    } else {
        if c.lw(online::LOBBY_ALL_ZERO) != 0 {
            stats = [0x28; 7];
        } else {
            const GETTERS: [(usize, u32); 7] = [
                (0, 0x0014_8bc8),
                (1, 0x0014_8c68),
                (2, 0x0014_8b78),
                (3, 0x0014_8cb8),
                (4, 0x0014_8d58),
                (5, 0x0014_8d08),
                (6, 0x0014_8c18),
            ];
            for (slot, getter) in GETTERS {
                stats[slot] = call(c, getter, &[rows, 0, index])? as u32;
            }
        }
        (0x0044_0000 + 0x1340, 0x0044_0000 + 0x1360)
    };
    for (i, &stat) in stats.iter().enumerate() {
        let digit = 0x30 + i as u64;
        c.sb(bars, digit);
        let id = hash(c, bars)?;
        let screen = rd(c, this, state::SCREEN);
        let bar = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
        c.sb(numbers, digit);
        let id = hash(c, numbers)?;
        let screen = rd(c, this, state::SCREEN);
        let number = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
        if bar == 0 || number == 0 {
            continue;
        }
        let value = sx(stat);
        let tenth = sx(((stat as i32) / 5) as u32);
        // "%d": private text for `UIText_SetString` (which clears the text id first).
        let text = sprintf_guest_format(c, 0x004a_0000 + 0x12c0, &[Arg::Int(tenth)]);
        set_visible(c, bar, 1)?;
        crate::text_support::set_string_bytes(c, bar, &text)?;
        wr(c, number, 0x80, 0x37);
        call(c, STAT_VALUE_SET, &[number, value])?;
    }
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_OnChildEvent(this, event, action)`: popup 0x838 (quit) and
/// 0x835 (nothing to do) are ours, the rest is the base's.
pub fn online_select_on_child_event(c: &mut Cpu, this: u64, event: u64, action: u64) -> Flow {
    match rd(c, event, WIDGET_ACTION_ID) {
        0x835 => {
            call(c, EMPTY_CHILD_HANDLER, &[this])?;
        }
        0x838 => {
            call(c, ON_QUIT_POPUP_EVENT, &[this, event, action])?;
        }
        _ => {
            call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, action])?;
        }
    }
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_OnQuitPopupEvent(this, event, action)`: a confirmed quit
/// (0xf) tells the net manager first.
pub fn online_select_on_quit_popup_event(c: &mut Cpu, this: u64, event: u64, action: u64) -> Flow {
    if action != 0xf {
        call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, action])?;
        return Ok(());
    }
    let manager = gp_word(c, GP_NET_MANAGER);
    if manager != 0 {
        call(c, MANAGER_NOTIFY, &[manager, 0xf9])?;
    }
    call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, event, 0xf])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEStateNetCreateRoomPopup

pub mod room {
    pub const KEYBOARD: u32 = 0x69c;
    pub const ROOM_NAME_TEXT: u32 = 0x6d0;
    pub const PASSWORD_TEXT: u32 = 0x6d4;
    pub const LIST_BOX: u32 = 0x6d8;
    pub const ROOM_NAME: u32 = 0x6dc;
    pub const KIND_STRING: u32 = 0x6e0;
    pub const PASSWORD: u32 = 0x6e4;
    pub const KIND: u32 = 0x47;
    pub const VTABLE_VALUE: u32 = 0x0047_0000 - 0x5918;
    pub const GP_DEFAULT_TEXT: i32 = 0xda0;
    pub const GP_KIND_PUBLIC: i32 = -0x1690;
    pub const GP_KIND_PRIVATE: i32 = -0x168c;
    pub const GP_KIND_RANKED: i32 = -0x1684;
    pub const GP_KIND_CLAN: i32 = -0x1688;
    pub const PARENT_POPUP_EVENT_SLOT: u32 = 0x88;
    pub const PARENT_V24_SLOT: u32 = 0xc0;
}

pub const STRING_ASSIGN: u32 = 0x0031_84e8;
pub const LIST_ADD_ENTRY_STRING_ID: u32 = 0x0039_a568;

/// `cFEStateNetCreateRoomPopup_ctor(this, ui, extra)`: the net front-end base state (with the
/// caller's own second and third arguments), then the popup's vtable, kind and three text
/// fields set to the default text.
pub fn room_popup_ctor(c: &mut Cpu, this: u64, ui: u64, extra: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, ui, extra])?;
    let default_text = gp_word(c, room::GP_DEFAULT_TEXT);
    wr(c, this, state::VTABLE, room::VTABLE_VALUE as u64);
    wr(c, this, room::PASSWORD, default_text);
    wr(c, this, state::KIND, room::KIND as u64);
    wr(c, this, room::ROOM_NAME, default_text);
    wr(c, this, room::KIND_STRING, default_text);
    Ok(this)
}

/// `cFEStateNetCreateRoomPopup_Init(this)`: the popup's screen, started at frame 0; the answer
/// is the screen's (or whatever starting it answered).
pub fn room_popup_init(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_0000 + 0x51e0)?;
    let mut screen = call(c, ADD_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        screen = call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(screen)
}

/// `cFEStateNetCreateRoomPopup_Update(this)`: the base state's update.
pub fn room_popup_update(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_UPDATE, &[this])
}

/// `cFEStateNetCreateRoomPopup_OnWidgetCreated(this, widget)`: binds the room kind list, the
/// two text boxes, and numbers the four buttons, by the widget's hash.
pub fn room_popup_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, WIDGET_HASH);
    if id == hash(c, 0x0046_0000 + 0x51f8)? {
        for (string, index) in [(0x3ac0, 2), (0x3a90, 1), (0x3a78, 0), (0x3aa8, 3)] {
            let entry = hash(c, 0x0046_0000 + string)?;
            call(c, LIST_ADD_ENTRY_STRING_ID, &[widget, entry, index])?;
        }
        let kind = gp_word(c, room::GP_KIND_RANKED);
        call(c, STRING_ASSIGN, &[sub(this, room::KIND_STRING), kind])?;
        wr(c, this, room::LIST_BOX, widget);
        return Ok(());
    }
    if id == hash(c, 0x0046_0000 + 0x5208)? {
        call(c, TEXT_SET_ASCII, &[widget, 0x004a_0000 + 0x1408])?;
        wr(c, this, room::ROOM_NAME_TEXT, widget);
        return Ok(());
    }
    if id == hash(c, 0x0046_0000 + 0x2ba0)? {
        call(c, TEXT_SET_ASCII, &[widget, 0x004a_0000 + 0x1408])?;
        wr(c, this, room::PASSWORD_TEXT, widget);
        return Ok(());
    }
    for (string, number) in [(0x5218, 0), (0x5228, 1), (0x2b48, 2)] {
        if id == hash(c, 0x0046_0000 + string)? {
            wr(c, widget, WIDGET_ACTION_ID, number);
            return Ok(());
        }
    }
    if id == hash(c, 0x0046_0000 + 0x5238)? {
        wr(c, widget, WIDGET_ACTION_ID, 3);
    }
    Ok(())
}

/// `cFEStateNetCreateRoomPopup_v21()`: handled (0x101).
pub fn room_popup_v21() -> u64 {
    0x101
}

/// Tells the popup's parent state a popup event (`code`) happened.
fn notify_parent(c: &mut Cpu, this: u64, code: u64) -> Flow {
    let parent = rd(c, this, state::PARENT);
    virtual_call(
        c,
        parent,
        WIDGET_VTABLE,
        room::PARENT_POPUP_EVENT_SLOT,
        &[this, code, parent],
    )?;
    Ok(())
}

/// Opens the keyboard on one of the two text fields, then flags it.
fn open_keyboard(c: &mut Cpu, this: u64, text: u32, label: u32, value: u32, slot: u64) -> Flow {
    let title = hash(c, label)?;
    let target = rd(c, this, text);
    let initial = rd(c, this, value);
    call(
        c,
        NET_FE_STATE_OPEN_KEYBOARD,
        &[this, target, title, initial, 0, slot, 8],
    )?;
    let keyboard = rd(c, this, room::KEYBOARD);
    call(c, KEYBOARD_SET_FLAG, &[keyboard, 0x35, 0, 2])?;
    Ok(())
}

/// `cFEStateNetCreateRoomPopup_OnWidgetAction(this, widget, action)`.
pub fn room_popup_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    match action {
        // A button (by its number) was pressed.
        5 => {
            let button = rd(c, widget, WIDGET_ACTION_ID);
            if button == 2 {
                open_keyboard(
                    c,
                    this,
                    room::PASSWORD_TEXT,
                    0x0046_0000 + 0x5260,
                    room::PASSWORD,
                    2,
                )?;
            } else if (button as i64) < 3 {
                if button == 1 {
                    open_keyboard(
                        c,
                        this,
                        room::ROOM_NAME_TEXT,
                        0x0046_0000 + 0x5248,
                        room::ROOM_NAME,
                        1,
                    )?;
                }
            } else if button == 3 && call(c, VALIDATE_ROOM_NAME, &[this])? != 0 {
                notify_parent(c, this, 0xf)?;
            }
            Ok(())
        }
        // Back.
        6 => notify_parent(c, this, 0x14),
        // The kind list changed.
        9 => {
            if widget != rd(c, this, room::LIST_BOX) {
                return Ok(());
            }
            let selected = call(c, LIST_SELECTED_INDEX, &[widget])?;
            let kind = match selected {
                0 => room::GP_KIND_PUBLIC,
                1 => room::GP_KIND_PRIVATE,
                2 => room::GP_KIND_RANKED,
                3 => room::GP_KIND_CLAN,
                _ => return Ok(()),
            };
            let string = gp_word(c, kind);
            call(c, STRING_ASSIGN, &[sub(this, room::KIND_STRING), string])?;
            Ok(())
        }
        // The keyboard closed: copy its text into the field it was opened for, then (as the
        // original falls through) let the base state see the action too.
        13 => {
            let keyboard = rd(c, this, room::KEYBOARD);
            let (text, value) = match rd(c, keyboard, WIDGET_ACTION_ID) {
                1 => (room::ROOM_NAME_TEXT, room::ROOM_NAME),
                2 => (room::PASSWORD_TEXT, room::PASSWORD),
                _ => {
                    call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
                    return Ok(());
                }
            };
            call(c, STRING_ASSIGN, &[sub(this, value), sub(keyboard, 0x74)])?;
            let target = rd(c, this, text);
            let string = rd(c, this, value);
            call(c, TEXT_SET_ASCII, &[target, string])?;
            call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
            Ok(())
        }
        _ => {
            call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
            Ok(())
        }
    }
}

/// `cFEStateNetCreateRoomPopup_ValidateRoomName(this)`: 1 if the room name is not empty,
/// otherwise the "name required" popup (0x847) and 0.
pub fn room_popup_validate_room_name(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let name = rd(c, this, room::ROOM_NAME);
    if call(c, STRLEN, &[name])? != 0 {
        return Ok(1);
    }
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    wr(c, popup, popup::CONFIG, 1);
    let config = popup_config(popup);
    let title = hash(c, 0x0046_0000 + 0x4fc0)?;
    wr(c, popup, popup::BUTTONS, 3);
    wr(c, popup, popup::TITLE, title);
    let text = hash(c, 0x0046_0000 + 0x1618)?;
    call(c, POPUP_SET_OPTION_TEXT, &[config, 0, text])?;
    wr(c, popup, popup::COUNT, 3);
    wr(c, popup, popup::ID, 0x847);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(0)
}

/// `cFEStateNetCreateRoomPopup_v31(this, a1, a2)`: forwards to the parent state's virtual
/// slot 24.
pub fn room_popup_v31(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Result<u64, Unwound> {
    let parent = rd(c, this, state::PARENT);
    virtual_call(
        c,
        parent,
        WIDGET_VTABLE,
        room::PARENT_V24_SLOT,
        &[a1, a2, parent],
    )
}

/// `cFEStateNetCreateRoomPopup_v25(this, menu)`: the four-item option menu.
pub fn room_popup_v25(c: &mut Cpu, menu: u64) -> Flow {
    call(c, MENU_SET_COUNT, &[menu, 4])?;
    let title = hash(c, 0x0046_0000 + 0x5278)?;
    wr(c, menu, 0x54, title);
    let text = hash(c, 0x0046_0000 + 0x5290)?;
    call(c, MENU_SET_TITLE, &[menu, 0, text])?;
    let text = hash(c, 0x0046_0000 - 0x1a0)?;
    call(c, MENU_SET_ITEM, &[menu, 0, text, 3])?;
    let text = hash(c, 0x0046_0000 - 0x1c0)?;
    call(c, MENU_SET_ITEM, &[menu, 1, text, 4])?;
    let text = hash(c, 0x0046_0000 + 0x2c50)?;
    call(c, MENU_SET_ITEM, &[menu, 2, text, 0])?;
    let text = hash(c, 0x0046_0000 + 0x14e8)?;
    call(c, MENU_SET_ITEM, &[menu, 3, text, 1])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEStateStats

pub mod stats {
    pub const FIRST_ROW: u32 = 0x6e8;
    pub const CATEGORY: u32 = 0x6e0;
    pub const TIME_FORMAT: u32 = 0x6ec;
    pub const HEADER_BUTTON: u32 = 0x6d0;
    pub const NAME_BUTTON: u32 = 0x6d4;
    pub const TIME_BUTTON: u32 = 0x6d8;
    pub const LIST_BOX: u32 = 0x6dc;
    pub const FLAGS: u32 = 0x1c;
    pub const KIND: u32 = 0x42;
    pub const VTABLE_VALUE: u32 = 0x0047_0000 - 0x7d88;
    pub const TRANSITION_SLOT: u32 = 0x100;
    pub const SET_FOCUS_SLOT: u32 = 0x38;
    pub const GET_POSITION: u32 = 0x003a_0290;
    pub const GET_SIZE_SLOT: u32 = 0xa0;
    pub const TOOLTIP_POSITION: u32 = 0x44;
    pub const GLOBALS_RESULT_COUNT: u32 = 0x0025_f338;
    pub const GLOBALS_RESULT_ROW: u32 = 0x0025_f388;
    pub const SET_SELECTION: u32 = 0x0039_b760;
    pub const SET_PAGE_INDICATOR: u32 = 0x0039_ab00;
}

pub const STATS_SELECT_CATEGORY: u32 = 0x001c_3ee8;
pub const STATS_FILL_COURSE_LIST: u32 = 0x001c_49c8;
pub const STATS_RESET_RESULTS_PAGE: u32 = 0x001c_4b78;
pub const STATS_UPDATE_SCROLL_BAR: u32 = 0x001c_3d68;
pub const STATS_FORMAT_TIME: u32 = 0x001c_4f58;
pub const NET_FE_STATE_OPEN_MESSENGER: u32 = 0x001a_9b58;
pub const NET_STATE_PRIORITY: u32 = 0x0026_2768;

/// `cFEStateStats_ctor(this, ui)`: base state, vtable, kind, time format on, and five cleared
/// fields (the list/buttons block at 0x6d0..0x6e8).
pub fn stats_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, ui, 0])?;
    wr(c, this, state::VTABLE, stats::VTABLE_VALUE as u64);
    wr(c, this, stats::TIME_FORMAT, 1);
    wr(c, this, state::KIND, stats::KIND as u64);
    clear_stats_block(c, this);
    Ok(this)
}

/// `cFEStateStats_ctor_2(this)`: the same without the kind and time-format words, and with a
/// null second argument for the base state.
pub fn stats_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, 0x6e0, 0);
    wr(c, this, 0x6e4, 0);
    wr(c, this, state::VTABLE, stats::VTABLE_VALUE as u64);
    wr(c, this, 0x6e8, 0);
    for slot in 0..4 {
        wr(c, this, 0x6d0 + 4 * slot, 0);
    }
    Ok(this)
}

fn clear_stats_block(c: &mut Cpu, this: u64) {
    wr(c, this, 0x6e0, 0);
    wr(c, this, 0x6e4, 0);
    wr(c, this, 0x6e8, 0);
    // The four words below, from the top (0x6dc) down to 0x6d0.
    for slot in (0..4).rev() {
        wr(c, this, 0x6d0 + 4 * slot, 0);
    }
}

/// `cFEStateStats_Init(this)`: the stats screen; when it exists it is started and the results
/// page is filled.
pub fn stats_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, state::ENGINE);
    let name = hash(c, 0x0046_0000 + 0x5c68)?;
    let screen = call(c, ADD_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, state::SCREEN, screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
        call(c, STATS_REFRESH_RESULTS, &[this])?;
    }
    Ok(())
}

/// `cFEStateStats_v32()`: make sure the net state exists and is open, then (with priority 5)
/// ask it to start; the answer is the call's.
pub fn stats_v32(c: &mut Cpu) -> Result<u64, Unwound> {
    if gp_word(c, GP_NET_STATE) == 0 {
        call(c, NET_STATE_ENSURE, &[])?;
    }
    let net = gp_word(c, GP_NET_STATE);
    let open = call(c, NET_STATE_QUERY, &[net])?;
    let mut net = gp_word(c, GP_NET_STATE);
    if open == 0 {
        let current = gp_word(c, GP_NET_STATE);
        call(c, NET_STATE_OPEN, &[current])?;
        net = gp_word(c, GP_NET_STATE);
    }
    if net == 0 {
        let globals = gp_word(c, GP_NET_GLOBALS);
        call(c, GLOBALS_RESET, &[globals])?;
    }
    let net = gp_word(c, GP_NET_STATE);
    call(c, NET_STATE_PRIORITY, &[net, 1, 5, 0, 0, 0])
}

/// `cFEStateStats_Update(this)`: the base state's update.
pub fn stats_update(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_UPDATE, &[this])
}

/// A widget's `setColour(rgba)` (slot 0x58 reads the four floats by pointer).
fn set_colour(c: &mut Cpu, widget: u64, rgba: [f32; 4]) -> Result<u64, Unwound> {
    lend(c, 0x10, |c, colour| {
        for (i, component) in rgba.into_iter().enumerate() {
            c.sw(colour + 4 * i as u32, component.to_bits() as u64);
        }
        virtual_call(
            c,
            widget,
            WIDGET_VTABLE,
            online::SET_COLOUR_SLOT,
            &[sx(colour)],
        )
    })
}

/// `cFEStateStats_OnWidgetCreated(this, widget)`: by the widget's hash a button is tinted, shown,
/// hidden or focused, or one of the list/button handles is bound.
pub fn stats_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    #[derive(Clone, Copy)]
    enum Action {
        Red,
        Visible(u64),
        Focus,
        BindHeader,
        BindName,
        BindTime,
        BindList,
    }
    const CHECKS: [(u32, Action); 17] = [
        (0x0046_0000 + 0x5c78, Action::Red),
        (0x0046_0000 + 0x5c88, Action::Red),
        (0x0046_0000 + 0x5c98, Action::Visible(0)),
        (0x004a_0000 + 0x1c10, Action::Visible(1)),
        (0x0046_0000 + 0x5ca8, Action::Visible(0)),
        (0x0046_0000 + 0x5cb8, Action::Visible(0)),
        (0x0046_0000 + 0x5cc8, Action::Visible(0)),
        (0x0046_0000 + 0x5ce0, Action::Visible(1)),
        (0x004a_0000 + 0x1c18, Action::Visible(1)),
        (0x0046_0000 + 0x5cf0, Action::Focus),
        (0x0046_0000 + 0x5d00, Action::Focus),
        (0x0046_0000 + 0x5d10, Action::Focus),
        (0x004a_0000 + 0x1bb8, Action::Visible(1)),
        (0x0046_0000 + 0x5d20, Action::BindHeader),
        (0x0046_0000 + 0x5d30, Action::BindName),
        (0x0046_0000 + 0x5d40, Action::BindTime),
        (0x0046_0000 + 0x5d50, Action::BindList),
    ];
    for (string, action) in CHECKS {
        let id = rd(c, widget, WIDGET_HASH);
        if id != hash(c, string)? {
            continue;
        }
        match action {
            Action::Red => {
                let flags = rd(c, widget, WIDGET_FLAGS);
                wr(c, widget, WIDGET_FLAGS, flags & !1);
                set_colour(c, widget, [1.0, 0.0, 0.0, 0.0])?;
            }
            Action::Visible(visible) => {
                set_visible(c, widget, visible)?;
            }
            Action::Focus => {
                virtual_call(c, widget, WIDGET_VTABLE, stats::SET_FOCUS_SLOT, &[1])?;
            }
            Action::BindHeader => {
                let flags = rd(c, widget, WIDGET_FLAGS);
                wr(c, widget, WIDGET_FLAGS, flags & !1);
                virtual_call(c, widget, WIDGET_VTABLE, stats::SET_FOCUS_SLOT, &[1])?;
                wr(c, this, stats::HEADER_BUTTON, widget);
            }
            Action::BindName | Action::BindTime => {
                let field = if matches!(action, Action::BindName) {
                    stats::NAME_BUTTON
                } else {
                    stats::TIME_BUTTON
                };
                wr(c, this, field, widget);
                let flags = rd(c, widget, 0x90);
                wr(c, widget, 0x90, flags | 8);
            }
            Action::BindList => {
                call(c, stats::SET_SELECTION, &[widget, 0xa])?;
                wr(c, this, stats::LIST_BOX, widget);
                call(c, stats::SET_PAGE_INDICATOR, &[widget, 1])?;
                let list = rd(c, this, stats::LIST_BOX);
                virtual_call(c, list, WIDGET_VTABLE, stats::SET_FOCUS_SLOT, &[1])?;
            }
        }
        return Ok(());
    }
    // A numbered row/column widget: its name is one of three printf patterns with a digit.
    for digit in 0..10u64 {
        for pattern in [0x5d60, 0x5d70, 0x5d80] {
            let name = sprintf_guest_format(c, 0x0046_0000 + pattern, &[Arg::Int(digit)]);
            let id = rd(c, widget, WIDGET_HASH);
            if id == sx(crate::ui_boundaries::str_hash_bytes(&name)) {
                set_visible(c, widget, 1)?;
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `cFEStateStats_TransitionIn(this, active)`: runs the virtual `v32` (opening the net state)
/// and, when active, selects the first category. Answers 1.
pub fn stats_transition_in(c: &mut Cpu, this: u64, active: u64) -> Result<u64, Unwound> {
    virtual_call(c, this, state::VTABLE, stats::TRANSITION_SLOT, &[])?;
    if active != 0 {
        call(c, STATS_SELECT_CATEGORY, &[this, 0])?;
    }
    Ok(1)
}

/// `cFEStateStats_RefreshResults(this)`: the scroll position, then up to ten result rows
/// (name, number and time/score texts) from the net globals' list of results.
pub fn stats_refresh_results(c: &mut Cpu, this: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    let globals = gp_word(c, GP_NET_GLOBALS);
    let count = call(c, stats::GLOBALS_RESULT_COUNT, &[globals])?;
    let id = hash(c, 0x0046_0000 + 0x5d50)?;
    let screen = rd(c, this, state::SCREEN);
    let page = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if page != 0 && c.lbu(at(page, 0x96)) != count {
        call(c, stats::SET_SELECTION, &[page, count & 0xff])?;
        if count == 0 {
            call(c, stats::SET_SELECTION, &[page, 1])?;
        }
    }
    let mut row = rd(c, this, stats::FIRST_ROW);
    if (count as i64) >= 11 {
        let behind = sx((count as u32).wrapping_sub(row as u32));
        if (behind as i64) <= 9 {
            row = sx((count as u32).wrapping_sub(10));
        }
    }
    for position in 0..10u64 {
        let mut objects = [0u64; 3];
        for (object, pattern) in objects.iter_mut().zip([0x5d90, 0x5da0, 0x5db0]) {
            // "row name" text: private, hashed natively.
            let name = sprintf_guest_format(c, 0x0046_0000 + pattern, &[Arg::Int(position)]);
            let id = sx(crate::ui_boundaries::str_hash_bytes(&name));
            let screen = rd(c, this, state::SCREEN);
            *object = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
        }
        let [name_text, score_text, time_text] = objects;
        let globals = gp_word(c, GP_NET_GLOBALS);
        // `LobbyMan_GetRankListEntry`'s owned core: the result row and its time word, kept in
        // Rust (the score out-word is never read back).
        let result = ssx3_game_dirtysock::tagsunk_2::lobby_man_get_rank_list_entry_value(
            c,
            globals as u32,
            row,
        )?;
        let entry = result.entry;
        if entry != 0 && (count as i64) > 0 {
            if time_text != 0 {
                let seconds = result.first_word(c);
                let text = if rd(c, this, stats::TIME_FORMAT) != 0 {
                    format_time_text(c, seconds)
                } else {
                    sprintf_guest_format(c, 0x004a_0000 + 0x12c0, &[Arg::Int(seconds)])
                };
                crate::text_support::set_string_bytes(c, time_text, &text)?;
            }
            if name_text != 0 {
                call(c, TEXT_SET_ASCII, &[name_text, sub(entry, 8)])?;
            }
            if score_text != 0 {
                let value = rd(c, entry, 4);
                let text = sprintf_guest_format(c, 0x004a_0000 + 0x1c20, &[Arg::Int(value)]);
                crate::text_support::set_string_bytes(c, score_text, &text)?;
            }
        } else {
            let blank = sx(gp_addr(c, -0x1d60));
            call(c, TEXT_SET_ASCII, &[score_text, blank])?;
            call(c, TEXT_SET_ASCII, &[time_text, blank])?;
            call(c, TEXT_SET_ASCII, &[name_text, blank])?;
        }
        row = sx((row as u32).wrapping_add(1));
    }
    Ok(())
}

/// `cFEStateStats_v25(this, menu)`: the five-item option menu.
pub fn stats_v25(c: &mut Cpu, menu: u64) -> Flow {
    call(c, MENU_SET_COUNT, &[menu, 5])?;
    let title = hash(c, 0x0046_0000 + 0x5dc0)?;
    wr(c, menu, 0x54, title);
    let text = hash(c, 0x0046_0000 + 0x5dd8)?;
    call(c, MENU_SET_TITLE, &[menu, 0, text])?;
    let text = hash(c, 0x0046_0000 - 0x1a0)?;
    call(c, MENU_SET_ITEM, &[menu, 0, text, 3])?;
    let text = hash(c, 0x0046_0000 - 0x1c0)?;
    call(c, MENU_SET_ITEM, &[menu, 1, text, 4])?;
    let text = hash(c, 0x0046_0000 + 0x1458)?;
    call(c, MENU_SET_ITEM, &[menu, 2, text, 2])?;
    let text = hash(c, 0x0046_0000 + 0x5df8)?;
    call(c, MENU_SET_ITEM, &[menu, 3, text, 8])?;
    let text = hash(c, 0x0046_0000 + 0x14e8)?;
    call(c, MENU_SET_ITEM, &[menu, 4, text, 1])?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// cFEStateStats, continued

pub const STATS_FILL_EVENT_LIST: u32 = 0x001c_47a8;
pub const STATS_SET_EVENT_COURSE_VISIBLE: u32 = 0x001c_4538;
pub const STATS_FOCUS_NEXT_COLUMN: u32 = 0x001c_4d28;
pub const STATS_FOCUS_PREV_COLUMN: u32 = 0x001c_4e40;
pub const UI_STATE_POST_INPUT: u32 = 0x0039_e508;
pub const RESULTS_RESET_PAGE: u32 = 0x0025_e348;
pub const LIST_BOX_CLEAR: u32 = 0x0039_a670;
pub const LIST_BOX_SET_PAGE: u32 = 0x0039_b960;
pub const EVENT_NAME: u32 = 0x0014_53b8;

/// `(screen object named hash(label)).setVisible(visible)`, if there is one.
fn show_object(c: &mut Cpu, this: u64, label: u32, visible: u64) -> Flow {
    let id = hash(c, label)?;
    let screen = rd(c, this, state::SCREEN);
    let object = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if object != 0 {
        set_visible(c, object, visible)?;
    }
    Ok(())
}

/// The same without the null check (the original calls through whatever it found).
fn show_object_unchecked(c: &mut Cpu, this: u64, label: u32, visible: u64) -> Flow {
    let id = hash(c, label)?;
    let screen = rd(c, this, state::SCREEN);
    let object = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    set_visible(c, object, visible)?;
    Ok(())
}

/// Tints the screen object named `label` white, if there is one.
fn whiten_object(c: &mut Cpu, this: u64, label: u32) -> Flow {
    let id = hash(c, label)?;
    let screen = rd(c, this, state::SCREEN);
    let object = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if object != 0 {
        set_colour(c, object, [1.0; 4])?;
    }
    Ok(())
}

/// `text(label)` shows the string `string` (a string id), if the text object exists.
fn retitle_object(c: &mut Cpu, this: u64, label: u32, string: u32) -> Flow {
    let id = hash(c, label)?;
    let screen = rd(c, this, state::SCREEN);
    let object = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if object != 0 {
        let text = hash(c, string)?;
        call(c, TEXT_SET_STRING_ID, &[object, text])?;
    }
    Ok(())
}

/// `cFEStateStats_UpdateScrollBar(this, position, count)`: puts the scroll thumb at
/// `position` of `count` along the track.
pub fn stats_update_scroll_bar(c: &mut Cpu, this: u64, position: u64, count: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    if (position as i64) < 0 || (count as i64) < (position as i64) || (count as i64) <= 0 {
        return Ok(());
    }
    let id = hash(c, 0x0046_0000 + 0x5ce0)?;
    let screen = rd(c, this, state::SCREEN);
    let track = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    let id = hash(c, 0x004a_0000 + 0x1c18)?;
    let screen = rd(c, this, state::SCREEN);
    let thumb = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if thumb == 0 || track == 0 {
        return Ok(());
    }
    // Real boundary: the track's `getSize` virtual slot reports its size through a vector handed
    // to it by pointer; the lent buffer is read back after the call (an ABI view).
    let size_y = lend(c, 0x10, |c, size| -> Result<FpuF32, Unwound> {
        virtual_call(c, track, WIDGET_VTABLE, stats::GET_SIZE_SLOT, &[sx(size)])?;
        Ok(FpuF32(c.lw(size + 4) as u32))
    })?;
    let track_y = FpuF32(c.lw(at(track, stats::TOOLTIP_POSITION + 4)) as u32);
    let position_f = FpuF32::from_i32(position as i32);
    let steps = if (count as i64) < 2 {
        count
    } else {
        count.wrapping_sub(1)
    };
    let steps_f = FpuF32::from_i32(steps as i32);
    let step = (size_y + FpuF32::from_f32(-17.0)).div(steps_f);
    let y = track_y + position_f * step + FpuF32::from_f32(20.0);
    // The thumb's x and z are read and written back unchanged; only its y moves.
    wr(c, thumb, stats::TOOLTIP_POSITION + 4, y.0 as u64);
    set_visible(c, thumb, 1)?;
    set_visible(c, track, 1)?;
    Ok(())
}

/// `cFEStateStats_SelectCategory(this, category)`: 0 = overall, 1 = by course, 2 = by event:
/// tints the three category buttons, shows the matching header objects and fills the lists.
pub fn stats_select_category(c: &mut Cpu, this: u64, category: u64) -> Flow {
    let previous = rd(c, this, stats::CATEGORY);
    let screen = rd(c, this, state::SCREEN);
    wr(c, this, stats::CATEGORY, category);
    let changed = (previous ^ category) != 0;
    if screen == 0 {
        return Ok(());
    }
    // (tint order of the three category buttons, headers shown by the first two objects, the
    // title string, whether the event list is refilled)
    match category {
        2 => {
            wr(c, this, stats::TIME_FORMAT, 0);
            call(c, STATS_SET_EVENT_COURSE_VISIBLE, &[this, 1])?;
            for label in [0x5d10, 0x5cf0, 0x5d00] {
                whiten_object(c, this, 0x0046_0000 + label)?;
            }
            show_object(c, this, 0x0046_0000 + 0x5e58, 0)?;
            show_object(c, this, 0x004a_0000 + 0x1c28, 0)?;
            show_object(c, this, 0x0046_0000 + 0x5e68, 1)?;
            retitle_object(c, this, 0x0046_0000 + 0x5e78, 0x0046_0000 + 0x5e88)?;
            if changed {
                call(c, STATS_FILL_EVENT_LIST, &[this])?;
            }
        }
        0 => {
            wr(c, this, stats::TIME_FORMAT, 0);
            call(c, STATS_SET_EVENT_COURSE_VISIBLE, &[this, 0])?;
            for label in [0x5cf0, 0x5d10, 0x5d00] {
                whiten_object(c, this, 0x0046_0000 + label)?;
            }
            show_object(c, this, 0x0046_0000 + 0x5e58, 1)?;
            show_object(c, this, 0x004a_0000 + 0x1c28, 0)?;
            show_object(c, this, 0x0046_0000 + 0x5e68, 0)?;
            retitle_object(c, this, 0x0046_0000 + 0x5e78, 0x0046_0000 + 0x5e88)?;
            call(c, STATS_RESET_RESULTS_PAGE, &[this, 0])?;
        }
        1 => {
            wr(c, this, stats::TIME_FORMAT, category);
            call(c, STATS_SET_EVENT_COURSE_VISIBLE, &[this, 1])?;
            for label in [0x5d00, 0x5cf0, 0x5d10] {
                whiten_object(c, this, 0x0046_0000 + label)?;
            }
            show_object(c, this, 0x0046_0000 + 0x5e58, 0)?;
            show_object(c, this, 0x004a_0000 + 0x1c28, 1)?;
            show_object(c, this, 0x0046_0000 + 0x5e68, 0)?;
            retitle_object(c, this, 0x0046_0000 + 0x5e78, 0x0046_0000 + 0x5e98)?;
            if changed {
                call(c, STATS_FILL_EVENT_LIST, &[this])?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// `cFEStateStats_SetEventCourseVisible(this, on)`: shows or hides the event/course controls.
pub fn stats_set_event_course_visible(c: &mut Cpu, this: u64, on: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    for label in [
        0x5ea8, 0x5d30, 0x5c78, 0x5eb8, 0x5d40, 0x5c88, 0x5ec8, 0x5ed8,
    ] {
        show_object(c, this, 0x0046_0000 + label, on)?;
    }
    if on == 0 {
        show_object(c, this, 0x0046_0000 + 0x5e10, 0)?;
        show_object(c, this, 0x0046_0000 + 0x5e20, 0)?;
    }
    Ok(())
}

/// `cFEStateStats_FillEventList(this)`: the list box of events (mode 1: two entries, mode 2: four,
/// both from the id tables at 0x46db98 / 0x46db88), then the course list.
pub fn stats_fill_event_list(c: &mut Cpu, this: u64) -> Flow {
    let id = hash(c, 0x0046_0000 + 0x5c78)?;
    let screen = rd(c, this, state::SCREEN);
    let list = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if list == 0 {
        return Ok(());
    }
    let library = call(c, BE_GET_BE, &[])?;
    let names = call(c, BE_GET_INTERFACE, &[library, 0])?;
    let mode = rd(c, this, stats::CATEGORY);
    let (table, count) = match mode {
        0 => {
            call(c, LIST_BOX_CLEAR, &[list])?;
            virtual_call(c, list, WIDGET_VTABLE, online::SET_STATIC_SLOT, &[1])?;
            return Ok(());
        }
        1 => (0x0047_0000 - 0x2468, 2),
        2 => (0x0047_0000 - 0x2478, 4),
        _ => return Ok(()),
    };
    call(c, LIST_BOX_CLEAR, &[list])?;
    virtual_call(c, list, WIDGET_VTABLE, online::SET_STATIC_SLOT, &[0])?;
    for index in 0..count {
        let id = c.lw(table + 4 * index);
        if id == 4 {
            let text = hash(c, 0x0046_0000 + 0x5ee8)?;
            call(c, LIST_ADD_ENTRY_STRING_ID, &[list, text, 4])?;
        } else {
            let name = call(c, EVENT_NAME, &[names, id])?;
            call(c, LIST_ADD_ENTRY_ASCII, &[list, name, id])?;
        }
    }
    call(c, STATS_FILL_COURSE_LIST, &[this])?;
    Ok(())
}

/// The course table at 0x46d9b8: 29 entries of `{ id, name, key, mode }` words.
const COURSE_TABLE: u32 = 0x0047_0000 - 0x2648;
/// `cBE::getEventName`-style lookup of a course's name text (`BE_GET_INTERFACE(be, 0)` object).
const COURSE_NAME: u32 = 0x0014_4c60;

/// `cFEStateStats_FillCourseList(this)`: fills the course list box (the widget named at 0x465c88)
/// from the 29-entry table at 0x46d9b8: every entry whose key is the event list's selected value
/// and whose mode is the state's category is added with its name text. When the first such
/// entry's id is a valid course index the results page is reset and the selection moved to the
/// first row; the results are refreshed in every case.
///
/// The old body read the first match from a frame word that only a matching row wrote: with no
/// match it decided on stale stack and could reset the page for "course 0". The native body does
/// nothing there (the old behaviour on that path is undefined; the boundary test plants a
/// matching key and mode).
pub fn stats_fill_course_list(c: &mut Cpu, this: u64) -> Flow {
    let id = hash(c, 0x0046_0000 + 0x5c78)?;
    let screen = rd(c, this, state::SCREEN);
    let events = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if events == 0 {
        return Ok(());
    }
    let key = call(c, LIST_SELECTED_INDEX, &[events])?;
    let library = call(c, BE_GET_BE, &[])?;
    let names = call(c, BE_GET_INTERFACE, &[library, 0])?;
    let id = hash(c, 0x0046_0000 + 0x5c88)?;
    let screen = rd(c, this, state::SCREEN);
    let list = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
    if list == 0 {
        return Ok(());
    }
    call(c, LIST_BOX_CLEAR, &[list])?;
    let mut first: Option<u64> = None;
    for index in 0..29u32 {
        let entry = COURSE_TABLE + 16 * index;
        let (data, name, entry_key, mode) = (
            c.lw(entry),
            c.lw(entry + 4),
            c.lw(entry + 8),
            c.lw(entry + 12),
        );
        if entry_key != key || mode != rd(c, this, stats::CATEGORY) {
            continue;
        }
        let text = call(c, COURSE_NAME, &[names, name])?;
        call(c, LIST_ADD_ENTRY_ASCII, &[list, text, data])?;
        first.get_or_insert(data);
    }
    if let Some(first) = first
        && (first as i64) >= 0
        && (first as i64) < 29
    {
        call(c, STATS_RESET_RESULTS_PAGE, &[this, first])?;
        call(c, LIST_SET_SELECTED, &[list, 0])?;
        let id = hash(c, 0x0046_0000 + 0x5d50)?;
        let screen = rd(c, this, state::SCREEN);
        let page = call(c, SCREEN_GET_OBJECT, &[screen, id])?;
        call(c, LIST_BOX_SET_PAGE, &[page, 0])?;
    }
    call(c, STATS_REFRESH_RESULTS, &[this])?;
    Ok(())
}

/// `cFEStateStats_ResetResultsPage(this, key)`: back to the first row of the results for `key`.
pub fn stats_reset_results_page(c: &mut Cpu, this: u64, key: u64) -> Result<u64, Unwound> {
    wr(c, this, stats::FIRST_ROW, 0);
    let globals = gp_word(c, GP_NET_GLOBALS);
    call(c, RESULTS_RESET_PAGE, &[globals, key])
}

/// `cFEStateStats_OnWidgetNotify(this, widget, notification, value)`: a scroll notification (4)
/// moves the first row; 6 is refused (0x100); everything else is handled (0x101).
pub fn stats_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    _widget: u64,
    notification: u64,
    value: u64,
) -> Result<u64, Unwound> {
    if notification == 4 {
        wr(c, this, stats::FIRST_ROW, value);
        call(c, STATS_REFRESH_RESULTS, &[this])?;
        return Ok(0x101);
    }
    Ok(if notification == 6 { 0x100 } else { 0x101 })
}

/// `cFEStateStats_PostInput(this, pad)`: after the base state's, a pad press of up (17/slot 0x88)
/// or down moves the column focus (only while the focus is in the first three columns).
pub fn stats_post_input(c: &mut Cpu, this: u64, pad: u64) -> Flow {
    call(c, UI_STATE_POST_INPUT, &[this, pad])?;
    const PRESSES: [u32; 4] = [0x88, 0x90, 0xa0, 0x98];
    let mut any = false;
    for slot in PRESSES {
        if virtual_call(c, pad, WIDGET_VTABLE, slot, &[])? != 0 {
            any = true;
            break;
        }
    }
    if !any {
        return Ok(());
    }
    if rd(c, this, 0x6e4) >= 3 {
        return Ok(());
    }
    if virtual_call(c, pad, WIDGET_VTABLE, 0x88, &[])? != 0 {
        call(c, STATS_FOCUS_PREV_COLUMN, &[this])?;
    } else if virtual_call(c, pad, WIDGET_VTABLE, 0x90, &[])? != 0 {
        call(c, STATS_FOCUS_NEXT_COLUMN, &[this])?;
    }
    Ok(())
}

/// `cFEStateStats_v31(this, code, extra)`: net event 0xe1 refreshes the results and resets the
/// list; others go to the base state (whose answer is ours).
pub fn stats_v31(c: &mut Cpu, this: u64, code: u64, extra: u64) -> Result<u64, Unwound> {
    if code != 0xe1 {
        return call(c, NET_FE_STATE_HANDLE_NET_EVENT, &[this, code, extra]);
    }
    call(c, STATS_REFRESH_RESULTS, &[this])?;
    let list = rd(c, this, stats::LIST_BOX);
    call(c, LIST_BOX_SET_PAGE, &[list, 0])?;
    Ok(0)
}

/// `cFEStateStats_FocusNextColumn(this)` / `_FocusPrevColumn(this)`: plays the focus sound, then
/// moves the focus one of the four columns along (wrapping), skipping columns whose item is
/// not focusable (by calling itself again).
fn stats_focus_column(c: &mut Cpu, this: u64, forward: bool) -> Flow {
    let myself = if forward {
        STATS_FOCUS_NEXT_COLUMN
    } else {
        STATS_FOCUS_PREV_COLUMN
    };
    let engine = rd(c, this, state::ENGINE);
    let mut sound = rd(c, engine, 0x14);
    if sound == 0 {
        sound = sx(gp_addr(c, 0x2968));
    }
    if sound != 0 {
        virtual_call(c, sound, 0, 0x10, &[1])?;
    }
    let column = rd(c, this, 0x6e4);
    if column != 3 {
        let item = column_item(c, this, column);
        virtual_call(c, item, WIDGET_VTABLE, stats::SET_FOCUS_SLOT, &[0])?;
    }
    let column = rd(c, this, 0x6e4);
    let next = if forward {
        let next = sx((column as u32).wrapping_add(1));
        if next < 4 { next } else { 0 }
    } else {
        let next = sx((column as u32).wrapping_sub(1));
        if next < 4 { next } else { 3 }
    };
    wr(c, this, 0x6e4, next);
    let column = rd(c, this, 0x6e4);
    if column == 3 {
        let list = rd(c, this, stats::LIST_BOX);
        virtual_call(c, list, WIDGET_VTABLE, stats::SET_FOCUS_SLOT, &[1])?;
        call(c, myself, &[this])?;
        return Ok(());
    }
    let item = column_item(c, this, column);
    let flags = rd(c, item, WIDGET_FLAGS);
    if (flags >> 6) & 1 != 0 {
        virtual_call(c, item, WIDGET_VTABLE, stats::SET_FOCUS_SLOT, &[1])?;
    } else {
        call(c, myself, &[this])?;
    }
    Ok(())
}

/// The focusable item of a column (the words at 0x6d0 + 4 * column).
fn column_item(c: &mut Cpu, this: u64, column: u64) -> u64 {
    let slot = sx((this as u32).wrapping_add((column as u32) << 2));
    rd(c, slot, 0x6d0)
}

pub fn stats_focus_next_column(c: &mut Cpu, this: u64) -> Flow {
    stats_focus_column(c, this, true)
}

pub fn stats_focus_prev_column(c: &mut Cpu, this: u64) -> Flow {
    stats_focus_column(c, this, false)
}

/// The `sprintf` format (a literal's address) and integer words of `FormatTime(frames)`:
/// "h:mm:ss.ms" (hours only when nonzero) of a frame count, scaled by the game's tick duration
/// literal.
fn format_time_parts(c: &mut Cpu, frames: u64) -> (u32, Vec<u64>) {
    let tick = gp_addr(c, -0x590c);
    let tick = FpuF32(c.lw(tick) as u32);
    let seconds = FpuF32::from_i32(frames as i32) * tick;
    let whole = seconds.to_i32();
    let milli = ((seconds - FpuF32::from_i32(whole)) * FpuF32::from_f32(1000.0)).to_i32();
    let total_minutes = whole / 60;
    let hours = total_minutes / 60;
    let second = whole.wrapping_sub(total_minutes.wrapping_mul(60));
    let minute = total_minutes.wrapping_sub(hours.wrapping_mul(60));
    let word = |value: i32| sx(value as u32);
    if hours <= 0 {
        (
            0x0046_0000 + 0x5f18,
            vec![word(minute), word(second), word(milli)],
        )
    } else {
        (
            0x0046_0000 + 0x5f00,
            vec![word(hours), word(minute), word(second), word(milli)],
        )
    }
}

/// `cFEStateStats_FormatTime(this, buffer, frames)`: the text of [`format_time_parts`] written
/// into the caller's `buffer` (a real out-parameter of the register-level callers).
pub fn stats_format_time(c: &mut Cpu, _this: u64, buffer: u64, frames: u64) -> Flow {
    let (format, words) = format_time_parts(c, frames);
    let mut args = vec![buffer, format as u64];
    args.extend(words);
    call(c, SPRINTF, &args)?;
    Ok(())
}

/// The owned text `FormatTime(frames)` writes: typed callers keep it in Rust.
fn format_time_text(c: &mut Cpu, frames: u64) -> Vec<u8> {
    let (format, words) = format_time_parts(c, frames);
    let args: Vec<Arg> = words.into_iter().map(Arg::Int).collect();
    sprintf_guest_format(c, format, &args)
}

/// The tint/visibility pairs shared by the two button headers when a button is entered
/// (`entered`) or left: (button, three header objects).
const COURSE_HEADERS: [u32; 3] = [0x5ca8, 0x5c98, 0x5e10];
const EVENT_HEADERS: [u32; 3] = [0x5cc8, 0x5cb8, 0x5e20];

/// The default (base state) handling of a widget action.
fn stats_widget_default(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    call(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, action])?;
    Ok(())
}

/// Action 1 (a widget got the cursor), and the tail of action 9: category buttons select their
/// category, the course/event buttons light up their headers, a row shows its tooltip.
fn stats_widget_entered(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if rd(c, this, state::SCREEN) == 0 {
        return Ok(());
    }
    for (label, category) in [(0x5cf0, 0), (0x5d10, 2), (0x5d00, 1)] {
        let id = rd(c, widget, WIDGET_HASH);
        if id == hash(c, 0x0046_0000 + label)? {
            call(c, STATS_SELECT_CATEGORY, &[this, category])?;
            return stats_widget_default(c, this, widget, action);
        }
    }
    for (label, headers) in [(0x5c78, COURSE_HEADERS), (0x5c88, EVENT_HEADERS)] {
        let id = rd(c, widget, WIDGET_HASH);
        if id == hash(c, 0x0046_0000 + label)? {
            set_colour(c, widget, [1.0; 4])?;
            for header in headers {
                show_object_unchecked(c, this, 0x0046_0000 + header, 1)?;
            }
            return stats_widget_default(c, this, widget, action);
        }
    }
    // A numbered result row: move the tooltip next to it.
    for row in 0..10u64 {
        // "row name" text: private, hashed natively.
        let name = sprintf_guest_format(c, 0x0046_0000 + 0x5d60, &[Arg::Int(row)]);
        let id = rd(c, widget, WIDGET_HASH);
        if id != sx(crate::ui_boundaries::str_hash_bytes(&name)) {
            continue;
        }
        let label = hash(c, 0x004a_0000 + 0x1c10)?;
        let screen = rd(c, this, state::SCREEN);
        let tooltip = call(c, SCREEN_GET_OBJECT, &[screen, label])?;
        // `getAbsPosition`'s owned core: the world position stays a Rust value.
        let [x, y, z] = ssx3_game_ui::uithing::ui_object_get_world_position_value(c, widget as u32);
        // Real boundary: the widget's `getSize` virtual slot reports its size through a vector
        // handed to it by pointer; the lent buffer is read back after the call (an ABI view).
        let height = lend(c, 0x10, |c, size| -> Result<FpuF32, Unwound> {
            virtual_call(c, widget, WIDGET_VTABLE, stats::GET_SIZE_SLOT, &[sx(size)])?;
            Ok(FpuF32(c.lw(size + 4) as u32))
        })?;
        let y = FpuF32(y) - height + FpuF32::from_f32(14.0);
        let x = FpuF32(x) + FpuF32::from_f32(-40.0);
        wr(c, tooltip, stats::TOOLTIP_POSITION, x.0 as u64);
        wr(c, tooltip, stats::TOOLTIP_POSITION + 4, y.0 as u64);
        wr(c, tooltip, stats::TOOLTIP_POSITION + 8, sx(z));
        set_visible(c, tooltip, 1)?;
        let first = rd(c, this, stats::FIRST_ROW);
        let globals = gp_word(c, GP_NET_GLOBALS);
        let count = call(c, stats::GLOBALS_RESULT_COUNT, &[globals])?;
        let position = sx((row as u32).wrapping_add(first as u32));
        call(c, STATS_UPDATE_SCROLL_BAR, &[this, position, count])?;
        break;
    }
    stats_widget_default(c, this, widget, action)
}

/// Action 2 (a widget lost the cursor): a category button goes back to white (if it is the
/// current category), the course/event buttons turn red and hide their headers.
fn stats_widget_left(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    for (label, category) in [(0x5cf0, 0), (0x5d10, 2), (0x5d00, 1)] {
        let id = rd(c, widget, WIDGET_HASH);
        if id == hash(c, 0x0046_0000 + label)? {
            if rd(c, this, stats::CATEGORY) == category {
                set_colour(c, widget, [1.0; 4])?;
            }
            return stats_widget_default(c, this, widget, action);
        }
    }
    for (label, headers) in [(0x5c78, COURSE_HEADERS), (0x5c88, EVENT_HEADERS)] {
        let id = rd(c, widget, WIDGET_HASH);
        if id == hash(c, 0x0046_0000 + label)? {
            set_colour(c, widget, [1.0, 0.0, 0.0, 0.0])?;
            for header in headers {
                show_object_unchecked(c, this, 0x0046_0000 + header, 0)?;
            }
            break;
        }
    }
    stats_widget_default(c, this, widget, action)
}

/// `cFEStateStats_OnWidgetAction(this, widget, action)`.
pub fn stats_on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match (action as u32).wrapping_sub(1) {
        0 => stats_widget_entered(c, this, widget, action),
        1 => stats_widget_left(c, this, widget, action),
        // 5: nothing.
        4 => Ok(()),
        // 6: back to the online main menu.
        5 => {
            let memory = call(c, ALLOC_NAMED, &[0x6d0, 0x0046_0000 - 0xd8, 0, 0])?;
            let engine = rd(c, this, state::ENGINE);
            let menu = call(c, ONLINE_MAIN_MENU_CTOR, &[memory, engine])?;
            call(c, NET_FE_STATE_GOTO_NEXT, &[this, menu])?;
            Ok(())
        }
        // 8: open the messenger unless the state is busy.
        7 => {
            let busy = rd(c, this, stats::FLAGS) & 6;
            if busy == 0 {
                call(c, NET_FE_STATE_OPEN_MESSENGER, &[this])?;
            }
            Ok(())
        }
        // 9: a list changed: refill or reset, then the same as entering the widget.
        8 => {
            let id = rd(c, widget, WIDGET_HASH);
            if id == hash(c, 0x0046_0000 + 0x5c78)? {
                call(c, STATS_FILL_COURSE_LIST, &[this])?;
            } else {
                let id = rd(c, widget, WIDGET_HASH);
                if id == hash(c, 0x0046_0000 + 0x5c88)? {
                    let key = call(c, LIST_SELECTED_INDEX, &[widget])?;
                    call(c, STATS_RESET_RESULTS_PAGE, &[this, key])?;
                    call(c, STATS_REFRESH_RESULTS, &[this])?;
                }
            }
            stats_widget_entered(c, this, widget, action)
        }
        _ => stats_widget_default(c, this, widget, action),
    }
}

// ---------------------------------------------------------------------------------------------
// Register adapters (installed through `TYPED`).

pub fn select_persona_submit_a(c: &mut Cpu) {
    adapt(c, select_persona_submit_a_entry)
}

fn select_persona_submit_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    select_persona_submit(c, this, name)?;
    Ok(Out::VOID)
}

pub fn select_persona_on_widget_created_a(c: &mut Cpu) {
    adapt(c, select_persona_on_widget_created_a_entry)
}

fn select_persona_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    select_persona_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn select_persona_fill_list_a(c: &mut Cpu) {
    adapt(c, select_persona_fill_list_a_entry)
}

fn select_persona_fill_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let list = a.d(1);
    select_persona_fill_list(c, this, list)?;
    Ok(Out::VOID)
}

pub fn select_persona_v25_a(c: &mut Cpu) {
    adapt(c, select_persona_v25_a_entry)
}

fn select_persona_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    select_persona_v25(c, menu)?;
    Ok(Out::VOID)
}

pub fn select_persona_on_widget_action_a(c: &mut Cpu) {
    adapt(c, select_persona_on_widget_action_a_entry)
}

fn select_persona_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    select_persona_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn select_persona_on_child_event_a(c: &mut Cpu) {
    adapt(c, select_persona_on_child_event_a_entry)
}

fn select_persona_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let action = a.d(2);
    select_persona_on_child_event(c, this, event, action)?;
    Ok(Out::VOID)
}

pub fn select_persona_on_save_account_popup_event_a(c: &mut Cpu) {
    adapt(c, select_persona_on_save_account_popup_event_a_entry)
}

fn select_persona_on_save_account_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let action = a.d(2);
    select_persona_on_save_account_popup_event(c, this, event, action)?;
    Ok(Out::VOID)
}

pub fn select_persona_v33_a(c: &mut Cpu) {
    adapt(c, select_persona_v33_a_entry)
}

fn select_persona_v33_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let action = a.d(2);
    select_persona_v33(c, this, event, action)?;
    Ok(Out::VOID)
}

pub fn select_persona_on_submit_result_a(c: &mut Cpu) {
    adapt(c, select_persona_on_submit_result_a_entry)
}

fn select_persona_on_submit_result_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let message = a.d(1);
    select_persona_on_submit_result(c, this, message)?;
    Ok(Out::VOID)
}

pub fn online_select_init_a(c: &mut Cpu) {
    adapt(c, online_select_init_a_entry)
}

fn online_select_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    online_select_init(c, this)?;
    Ok(Out::VOID)
}

pub fn online_select_on_widget_created_a(c: &mut Cpu) {
    adapt(c, online_select_on_widget_created_a_entry)
}

fn online_select_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    online_select_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn online_select_on_widget_action_a(c: &mut Cpu) {
    adapt(c, online_select_on_widget_action_a_entry)
}

fn online_select_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    online_select_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn online_select_v25_a(c: &mut Cpu) {
    adapt(c, online_select_v25_a_entry)
}

fn online_select_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    online_select_v25(c, menu)?;
    Ok(Out::VOID)
}

pub fn online_select_show_opponent_char_a(c: &mut Cpu) {
    adapt(c, online_select_show_opponent_char_a_entry)
}

fn online_select_show_opponent_char_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let character = a.d(1);
    online_select_show_opponent_char(c, this, character)?;
    Ok(Out::VOID)
}

pub fn online_select_fill_player_info_a(c: &mut Cpu) {
    adapt(c, online_select_fill_player_info_a_entry)
}

fn online_select_fill_player_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    online_select_fill_player_info(c, this)?;
    Ok(Out::VOID)
}

pub fn online_select_shift_frame_layer_a(c: &mut Cpu) {
    adapt(c, online_select_shift_frame_layer_a_entry)
}

fn online_select_shift_frame_layer_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let forward = a.d(1);
    let local = a.d(2);
    online_select_shift_frame_layer(c, this, forward, local)?;
    Ok(Out::VOID)
}

pub fn online_select_show_character_a(c: &mut Cpu) {
    adapt(c, online_select_show_character_a_entry)
}

fn online_select_show_character_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selected = a.d(1);
    let active = a.d(2);
    online_select_show_character(c, this, selected, active)?;
    Ok(Out::VOID)
}

pub fn online_select_show_char_stats_a(c: &mut Cpu) {
    adapt(c, online_select_show_char_stats_a_entry)
}

fn online_select_show_char_stats_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let local = a.d(2);
    let visible = a.d(3);
    online_select_show_char_stats(c, this, index, local, visible)?;
    Ok(Out::VOID)
}

pub fn online_select_on_child_event_a(c: &mut Cpu) {
    adapt(c, online_select_on_child_event_a_entry)
}

fn online_select_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let action = a.d(2);
    online_select_on_child_event(c, this, event, action)?;
    Ok(Out::VOID)
}

pub fn online_select_on_quit_popup_event_a(c: &mut Cpu) {
    adapt(c, online_select_on_quit_popup_event_a_entry)
}

fn online_select_on_quit_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let action = a.d(2);
    online_select_on_quit_popup_event(c, this, event, action)?;
    Ok(Out::VOID)
}

pub fn room_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, room_popup_on_widget_created_a_entry)
}

fn room_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    room_popup_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn room_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, room_popup_on_widget_action_a_entry)
}

fn room_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    room_popup_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn room_popup_v25_a(c: &mut Cpu) {
    adapt(c, room_popup_v25_a_entry)
}

fn room_popup_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    room_popup_v25(c, menu)?;
    Ok(Out::VOID)
}

pub fn stats_init_a(c: &mut Cpu) {
    adapt(c, stats_init_a_entry)
}

fn stats_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    stats_init(c, this)?;
    Ok(Out::VOID)
}

pub fn stats_on_widget_created_a(c: &mut Cpu) {
    adapt(c, stats_on_widget_created_a_entry)
}

fn stats_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    stats_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn stats_refresh_results_a(c: &mut Cpu) {
    adapt(c, stats_refresh_results_a_entry)
}

fn stats_refresh_results_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    stats_refresh_results(c, this)?;
    Ok(Out::VOID)
}

pub fn stats_v25_a(c: &mut Cpu) {
    adapt(c, stats_v25_a_entry)
}

fn stats_v25_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    stats_v25(c, menu)?;
    Ok(Out::VOID)
}

pub fn stats_on_widget_action_a(c: &mut Cpu) {
    adapt(c, stats_on_widget_action_a_entry)
}

fn stats_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    stats_on_widget_action(c, this, widget, action)?;
    Ok(Out::VOID)
}

pub fn stats_update_scroll_bar_a(c: &mut Cpu) {
    adapt(c, stats_update_scroll_bar_a_entry)
}

fn stats_update_scroll_bar_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let position = a.d(1);
    let count = a.d(2);
    stats_update_scroll_bar(c, this, position, count)?;
    Ok(Out::VOID)
}

pub fn stats_select_category_a(c: &mut Cpu) {
    adapt(c, stats_select_category_a_entry)
}

fn stats_select_category_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let category = a.d(1);
    stats_select_category(c, this, category)?;
    Ok(Out::VOID)
}

pub fn stats_set_event_course_visible_a(c: &mut Cpu) {
    adapt(c, stats_set_event_course_visible_a_entry)
}

fn stats_set_event_course_visible_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let on = a.d(1);
    stats_set_event_course_visible(c, this, on)?;
    Ok(Out::VOID)
}

pub fn stats_fill_event_list_a(c: &mut Cpu) {
    adapt(c, stats_fill_event_list_a_entry)
}

fn stats_fill_event_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    stats_fill_event_list(c, this)?;
    Ok(Out::VOID)
}

pub fn stats_fill_course_list_a(c: &mut Cpu) {
    adapt(c, stats_fill_course_list_a_entry)
}

fn stats_fill_course_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    stats_fill_course_list(c, this)?;
    Ok(Out::VOID)
}

pub fn stats_post_input_a(c: &mut Cpu) {
    adapt(c, stats_post_input_a_entry)
}

fn stats_post_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let pad = a.d(1);
    stats_post_input(c, this, pad)?;
    Ok(Out::VOID)
}

pub fn stats_focus_next_column_a(c: &mut Cpu) {
    adapt(c, stats_focus_next_column_a_entry)
}

fn stats_focus_next_column_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    stats_focus_next_column(c, this)?;
    Ok(Out::VOID)
}

pub fn stats_focus_prev_column_a(c: &mut Cpu) {
    adapt(c, stats_focus_prev_column_a_entry)
}

fn stats_focus_prev_column_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    stats_focus_prev_column(c, this)?;
    Ok(Out::VOID)
}

pub fn stats_format_time_a(c: &mut Cpu) {
    adapt(c, stats_format_time_a_entry)
}

fn stats_format_time_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let buffer = a.d(1);
    let frames = a.d(2);
    stats_format_time(c, this, buffer, frames)?;
    Ok(Out::VOID)
}

pub fn select_persona_ctor_a(c: &mut Cpu) {
    adapt(c, select_persona_ctor_a_entry)
}

fn select_persona_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    Ok(Out::raw(select_persona_ctor(c, this, ui)?))
}

pub fn select_persona_init_a(c: &mut Cpu) {
    adapt(c, select_persona_init_a_entry)
}

fn select_persona_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(select_persona_init(c, this)?))
}

pub fn select_persona_update_a(c: &mut Cpu) {
    adapt(c, select_persona_update_a_entry)
}

fn select_persona_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(select_persona_update(c, this)?))
}

pub fn select_persona_v31_a(c: &mut Cpu) {
    adapt(c, select_persona_v31_a_entry)
}

fn select_persona_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let code = a.d(1);
    let extra = a.d(2);
    Ok(Out::raw(select_persona_v31(c, this, code, extra)?))
}

pub fn online_select_ctor_a(c: &mut Cpu) {
    adapt(c, online_select_ctor_a_entry)
}

fn online_select_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    Ok(Out::raw(online_select_ctor(c, this, ui)?))
}

pub fn online_select_update_a(c: &mut Cpu) {
    adapt(c, online_select_update_a_entry)
}

fn online_select_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(online_select_update(c, this)?))
}

pub fn online_select_on_gain_transition_a(c: &mut Cpu) {
    adapt(c, online_select_on_gain_transition_a_entry)
}

fn online_select_on_gain_transition_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    Ok(Out::raw(online_select_on_gain_transition(c, this, active)?))
}

pub fn online_select_handle_input_a(c: &mut Cpu) {
    adapt(c, online_select_handle_input_a_entry)
}

fn online_select_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(online_select_handle_input(c, this, widget)?))
}

pub fn online_select_v31_a(c: &mut Cpu) {
    adapt(c, online_select_v31_a_entry)
}

fn online_select_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let code = a.d(1);
    let extra = a.d(2);
    Ok(Out::raw(online_select_v31(c, this, code, extra)?))
}

pub fn room_popup_ctor_a(c: &mut Cpu) {
    adapt(c, room_popup_ctor_a_entry)
}

fn room_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    let extra = a.d(2);
    Ok(Out::raw(room_popup_ctor(c, this, ui, extra)?))
}

pub fn room_popup_init_a(c: &mut Cpu) {
    adapt(c, room_popup_init_a_entry)
}

fn room_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(room_popup_init(c, this)?))
}

pub fn room_popup_update_a(c: &mut Cpu) {
    adapt(c, room_popup_update_a_entry)
}

fn room_popup_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(room_popup_update(c, this)?))
}

pub fn room_popup_validate_room_name_a(c: &mut Cpu) {
    adapt(c, room_popup_validate_room_name_a_entry)
}

fn room_popup_validate_room_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(room_popup_validate_room_name(c, this)?))
}

pub fn room_popup_v31_a(c: &mut Cpu) {
    adapt(c, room_popup_v31_a_entry)
}

fn room_popup_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(room_popup_v31(c, this, a1, a2)?))
}

pub fn stats_ctor_a(c: &mut Cpu) {
    adapt(c, stats_ctor_a_entry)
}

fn stats_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    Ok(Out::raw(stats_ctor(c, this, ui)?))
}

pub fn stats_ctor_2_a(c: &mut Cpu) {
    adapt(c, stats_ctor_2_a_entry)
}

fn stats_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(stats_ctor_2(c, this)?))
}

pub fn stats_v32_a(c: &mut Cpu) {
    adapt(c, stats_v32_a_entry)
}

fn stats_v32_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(stats_v32(c)?))
}

pub fn stats_update_a(c: &mut Cpu) {
    adapt(c, stats_update_a_entry)
}

fn stats_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(stats_update(c, this)?))
}

pub fn stats_transition_in_a(c: &mut Cpu) {
    adapt(c, stats_transition_in_a_entry)
}

fn stats_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    Ok(Out::raw(stats_transition_in(c, this, active)?))
}

pub fn stats_reset_results_page_a(c: &mut Cpu) {
    adapt(c, stats_reset_results_page_a_entry)
}

fn stats_reset_results_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let key = a.d(1);
    Ok(Out::raw(stats_reset_results_page(c, this, key)?))
}

pub fn stats_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, stats_on_widget_notify_a_entry)
}

fn stats_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let notification = a.d(2);
    let value = a.d(3);
    Ok(Out::raw(stats_on_widget_notify(
        c,
        this,
        widget,
        notification,
        value,
    )?))
}

pub fn stats_v31_a(c: &mut Cpu) {
    adapt(c, stats_v31_a_entry)
}

fn stats_v31_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let code = a.d(1);
    let extra = a.d(2);
    Ok(Out::raw(stats_v31(c, this, code, extra)?))
}

pub fn online_select_empty_child_handler_a(c: &mut Cpu) {
    online_select_empty_child_handler();
    abi::ret(c);
}

pub fn online_select_char_to_list_index_a(c: &mut Cpu) {
    adapt(c, online_select_char_to_list_index_a_entry)
}

fn online_select_char_to_list_index_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let character = a.d(0);
    Ok(Out::raw(online_select_char_to_list_index(c, character)))
}

pub fn room_popup_v21_a(c: &mut Cpu) {
    c.g[V0][0] = room_popup_v21();
    abi::ret(c);
}

/// This unit's replacements: none yet. The orchestrator installs a candidate only after its
/// boundary test, its argument audit and the runtime gate pass.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_94d8,
        online_select_empty_child_handler_a,
        "cFEStateOnlineCharacterSelect_EmptyChildHandler",
    ),
    (
        0x001a_d130,
        select_persona_ctor_a,
        "cFEStateSelectPersona_ctor",
    ),
    (
        0x001a_d178,
        select_persona_init_a,
        "cFEStateSelectPersona_Init",
    ),
    (
        0x001a_d1e8,
        select_persona_update_a,
        "cFEStateSelectPersona_Update",
    ),
    (
        0x001a_d208,
        select_persona_submit_a,
        "cFEStateSelectPersona_SubmitPersona",
    ),
    (
        0x001a_d308,
        select_persona_on_widget_created_a,
        "cFEStateSelectPersona_OnWidgetCreated",
    ),
    (
        0x001a_d3e8,
        select_persona_fill_list_a,
        "cFEStateSelectPersona_FillPersonaList",
    ),
    (
        0x001a_d4f0,
        select_persona_v25_a,
        "cFEStateSelectPersona_v25",
    ),
    (
        0x001a_d5e8,
        select_persona_on_widget_action_a,
        "cFEStateSelectPersona_OnWidgetAction",
    ),
    (
        0x001a_d8c0,
        select_persona_on_child_event_a,
        "cFEStateSelectPersona_OnChildEvent",
    ),
    (
        0x001a_d930,
        select_persona_on_save_account_popup_event_a,
        "cFEStateSelectPersona_OnSaveAccountPopupEvent",
    ),
    (
        0x001a_d9c8,
        select_persona_v33_a,
        "cFEStateSelectPersona_v33",
    ),
    (
        0x001a_da30,
        select_persona_v31_a,
        "cFEStateSelectPersona_v31",
    ),
    (
        0x001a_dc30,
        select_persona_on_submit_result_a,
        "cFEStateSelectPersona_OnSubmitResult",
    ),
    (
        0x001b_0f28,
        online_select_char_to_list_index_a,
        "cFEStateOnlineCharacterSelect_CharToListIndex",
    ),
    (
        0x001b_0f60,
        online_select_ctor_a,
        "cFEStateOnlineCharacterSelect_ctor",
    ),
    (
        0x001b_0fb0,
        online_select_init_a,
        "cFEStateOnlineCharacterSelect_Init",
    ),
    (
        0x001b_1048,
        online_select_update_a,
        "cFEStateOnlineCharacterSelect_Update",
    ),
    (
        0x001b_1068,
        online_select_on_gain_transition_a,
        "cFEStateOnlineCharacterSelect_onGainTransition",
    ),
    (
        0x001b_10f8,
        online_select_on_widget_created_a,
        "cFEStateOnlineCharacterSelect_OnWidgetCreated",
    ),
    (
        0x001b_1280,
        online_select_on_widget_action_a,
        "cFEStateOnlineCharacterSelect_OnWidgetAction",
    ),
    (
        0x001b_14d8,
        online_select_v25_a,
        "cFEStateOnlineCharacterSelect_v25",
    ),
    (
        0x001b_1590,
        online_select_handle_input_a,
        "cFEStateOnlineCharacterSelect_HandleInput",
    ),
    (
        0x001b_15d8,
        online_select_v31_a,
        "cFEStateOnlineCharacterSelect_v31",
    ),
    (
        0x001b_1760,
        online_select_show_opponent_char_a,
        "cFEStateOnlineCharacterSelect_ShowOpponentChar",
    ),
    (
        0x001b_1a08,
        online_select_shift_frame_layer_a,
        "cFEStateOnlineCharacterSelect_ShiftFrameLayer",
    ),
    (
        0x001b_1b10,
        online_select_show_character_a,
        "cFEStateOnlineCharacterSelect_ShowCharacter",
    ),
    (
        0x001b_1ec0,
        online_select_on_child_event_a,
        "cFEStateOnlineCharacterSelect_OnChildEvent",
    ),
    (
        0x001b_1f18,
        online_select_on_quit_popup_event_a,
        "cFEStateOnlineCharacterSelect_OnQuitPopupEvent",
    ),
    (
        0x001b_e7d8,
        room_popup_ctor_a,
        "cFEStateNetCreateRoomPopup_ctor",
    ),
    (
        0x001b_e828,
        room_popup_init_a,
        "cFEStateNetCreateRoomPopup_Init",
    ),
    (
        0x001b_e890,
        room_popup_update_a,
        "cFEStateNetCreateRoomPopup_Update",
    ),
    (
        0x001b_e8b0,
        room_popup_on_widget_created_a,
        "cFEStateNetCreateRoomPopup_OnWidgetCreated",
    ),
    (
        0x001b_ea30,
        room_popup_v21_a,
        "cFEStateNetCreateRoomPopup_v21",
    ),
    (
        0x001b_ea38,
        room_popup_on_widget_action_a,
        "cFEStateNetCreateRoomPopup_OnWidgetAction",
    ),
    (
        0x001b_ec78,
        room_popup_validate_room_name_a,
        "cFEStateNetCreateRoomPopup_ValidateRoomName",
    ),
    (
        0x001b_ed28,
        room_popup_v31_a,
        "cFEStateNetCreateRoomPopup_v31",
    ),
    (
        0x001b_ed58,
        room_popup_v25_a,
        "cFEStateNetCreateRoomPopup_v25",
    ),
    (0x001c_2d18, stats_ctor_a, "cFEStateStats_ctor"),
    (0x001c_2d90, stats_ctor_2_a, "cFEStateStats_ctor_2"),
    (0x001c_2e00, stats_init_a, "cFEStateStats_Init"),
    (0x001c_2e70, stats_v32_a, "cFEStateStats_v32"),
    (0x001c_2ee0, stats_update_a, "cFEStateStats_Update"),
    (
        0x001c_32b8,
        stats_transition_in_a,
        "cFEStateStats_TransitionIn",
    ),
    (0x001c_3570, stats_v25_a, "cFEStateStats_v25"),
    (
        0x001c_3ee8,
        stats_select_category_a,
        "cFEStateStats_SelectCategory",
    ),
    (
        0x001c_4538,
        stats_set_event_course_visible_a,
        "cFEStateStats_SetEventCourseVisible",
    ),
    (
        0x001c_47a8,
        stats_fill_event_list_a,
        "cFEStateStats_FillEventList",
    ),
    (
        0x001c_4b78,
        stats_reset_results_page_a,
        "cFEStateStats_ResetResultsPage",
    ),
    (
        0x001c_4b98,
        stats_on_widget_notify_a,
        "cFEStateStats_OnWidgetNotify",
    ),
    (0x001c_4bd8, stats_post_input_a, "cFEStateStats_PostInput"),
    (0x001c_4cd8, stats_v31_a, "cFEStateStats_v31"),
    (
        0x001c_4d28,
        stats_focus_next_column_a,
        "cFEStateStats_FocusNextColumn",
    ),
    (
        0x001c_4e40,
        stats_focus_prev_column_a,
        "cFEStateStats_FocusPrevColumn",
    ),
    (0x001c_4f58, stats_format_time_a, "cFEStateStats_FormatTime"),
    (
        0x001b1b98,
        online_select_show_char_stats_a,
        "cFEStateOnlineCharacterSelect_ShowCharStats",
    ),
    (
        0x001c2f00,
        stats_on_widget_created_a,
        "cFEStateStats_OnWidgetCreated",
    ),
    (
        0x001b_1808,
        online_select_fill_player_info_a,
        "cFEStateOnlineCharacterSelect_FillPlayerInfo",
    ),
    (
        0x001c_3310,
        stats_refresh_results_a,
        "cFEStateStats_RefreshResults",
    ),
    (
        0x001c_3668,
        stats_on_widget_action_a,
        "cFEStateStats_OnWidgetAction",
    ),
    (
        0x001c_3d68,
        stats_update_scroll_bar_a,
        "cFEStateStats_UpdateScrollBar",
    ),
    (
        0x001c_49c8,
        stats_fill_course_list_a,
        "cFEStateStats_FillCourseList",
    ),
];

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_94d8,
        online_select_empty_child_handler_a,
        "cFEStateOnlineCharacterSelect_EmptyChildHandler",
    ),
    (
        0x001a_d130,
        select_persona_ctor_a,
        "cFEStateSelectPersona_ctor",
    ),
    (
        0x001a_d178,
        select_persona_init_a,
        "cFEStateSelectPersona_Init",
    ),
    (
        0x001a_d1e8,
        select_persona_update_a,
        "cFEStateSelectPersona_Update",
    ),
    (
        0x001a_d208,
        select_persona_submit_a,
        "cFEStateSelectPersona_SubmitPersona",
    ),
    (
        0x001a_d308,
        select_persona_on_widget_created_a,
        "cFEStateSelectPersona_OnWidgetCreated",
    ),
    (
        0x001a_d3e8,
        select_persona_fill_list_a,
        "cFEStateSelectPersona_FillPersonaList",
    ),
    (
        0x001a_d4f0,
        select_persona_v25_a,
        "cFEStateSelectPersona_v25",
    ),
    (
        0x001a_d5e8,
        select_persona_on_widget_action_a,
        "cFEStateSelectPersona_OnWidgetAction",
    ),
    (
        0x001a_d8c0,
        select_persona_on_child_event_a,
        "cFEStateSelectPersona_OnChildEvent",
    ),
    (
        0x001a_d930,
        select_persona_on_save_account_popup_event_a,
        "cFEStateSelectPersona_OnSaveAccountPopupEvent",
    ),
    (
        0x001a_d9c8,
        select_persona_v33_a,
        "cFEStateSelectPersona_v33",
    ),
    (
        0x001a_da30,
        select_persona_v31_a,
        "cFEStateSelectPersona_v31",
    ),
    (
        0x001a_dc30,
        select_persona_on_submit_result_a,
        "cFEStateSelectPersona_OnSubmitResult",
    ),
    (
        0x001b_0f28,
        online_select_char_to_list_index_a,
        "cFEStateOnlineCharacterSelect_CharToListIndex",
    ),
    (
        0x001b_0f60,
        online_select_ctor_a,
        "cFEStateOnlineCharacterSelect_ctor",
    ),
    (
        0x001b_0fb0,
        online_select_init_a,
        "cFEStateOnlineCharacterSelect_Init",
    ),
    (
        0x001b_1048,
        online_select_update_a,
        "cFEStateOnlineCharacterSelect_Update",
    ),
    (
        0x001b_1068,
        online_select_on_gain_transition_a,
        "cFEStateOnlineCharacterSelect_onGainTransition",
    ),
    (
        0x001b_10f8,
        online_select_on_widget_created_a,
        "cFEStateOnlineCharacterSelect_OnWidgetCreated",
    ),
    (
        0x001b_1280,
        online_select_on_widget_action_a,
        "cFEStateOnlineCharacterSelect_OnWidgetAction",
    ),
    (
        0x001b_14d8,
        online_select_v25_a,
        "cFEStateOnlineCharacterSelect_v25",
    ),
    (
        0x001b_1590,
        online_select_handle_input_a,
        "cFEStateOnlineCharacterSelect_HandleInput",
    ),
    (
        0x001b_15d8,
        online_select_v31_a,
        "cFEStateOnlineCharacterSelect_v31",
    ),
    (
        0x001b_1760,
        online_select_show_opponent_char_a,
        "cFEStateOnlineCharacterSelect_ShowOpponentChar",
    ),
    (
        0x001b_1808,
        online_select_fill_player_info_a,
        "cFEStateOnlineCharacterSelect_FillPlayerInfo",
    ),
    (
        0x001b_1a08,
        online_select_shift_frame_layer_a,
        "cFEStateOnlineCharacterSelect_ShiftFrameLayer",
    ),
    (
        0x001b_1b10,
        online_select_show_character_a,
        "cFEStateOnlineCharacterSelect_ShowCharacter",
    ),
    (
        0x001b_1b98,
        online_select_show_char_stats_a,
        "cFEStateOnlineCharacterSelect_ShowCharStats",
    ),
    (
        0x001b_1ec0,
        online_select_on_child_event_a,
        "cFEStateOnlineCharacterSelect_OnChildEvent",
    ),
    (
        0x001b_1f18,
        online_select_on_quit_popup_event_a,
        "cFEStateOnlineCharacterSelect_OnQuitPopupEvent",
    ),
    (
        0x001b_e7d8,
        room_popup_ctor_a,
        "cFEStateNetCreateRoomPopup_ctor",
    ),
    (
        0x001b_e828,
        room_popup_init_a,
        "cFEStateNetCreateRoomPopup_Init",
    ),
    (
        0x001b_e890,
        room_popup_update_a,
        "cFEStateNetCreateRoomPopup_Update",
    ),
    (
        0x001b_e8b0,
        room_popup_on_widget_created_a,
        "cFEStateNetCreateRoomPopup_OnWidgetCreated",
    ),
    (
        0x001b_ea30,
        room_popup_v21_a,
        "cFEStateNetCreateRoomPopup_v21",
    ),
    (
        0x001b_ea38,
        room_popup_on_widget_action_a,
        "cFEStateNetCreateRoomPopup_OnWidgetAction",
    ),
    (
        0x001b_ec78,
        room_popup_validate_room_name_a,
        "cFEStateNetCreateRoomPopup_ValidateRoomName",
    ),
    (
        0x001b_ed28,
        room_popup_v31_a,
        "cFEStateNetCreateRoomPopup_v31",
    ),
    (
        0x001b_ed58,
        room_popup_v25_a,
        "cFEStateNetCreateRoomPopup_v25",
    ),
    (0x001c_2d18, stats_ctor_a, "cFEStateStats_ctor"),
    (0x001c_2d90, stats_ctor_2_a, "cFEStateStats_ctor_2"),
    (0x001c_2e00, stats_init_a, "cFEStateStats_Init"),
    (0x001c_2e70, stats_v32_a, "cFEStateStats_v32"),
    (0x001c_2ee0, stats_update_a, "cFEStateStats_Update"),
    (
        0x001c_2f00,
        stats_on_widget_created_a,
        "cFEStateStats_OnWidgetCreated",
    ),
    (
        0x001c_32b8,
        stats_transition_in_a,
        "cFEStateStats_TransitionIn",
    ),
    (
        0x001c_3310,
        stats_refresh_results_a,
        "cFEStateStats_RefreshResults",
    ),
    (0x001c_3570, stats_v25_a, "cFEStateStats_v25"),
    (
        0x001c_3668,
        stats_on_widget_action_a,
        "cFEStateStats_OnWidgetAction",
    ),
    (
        0x001c_3d68,
        stats_update_scroll_bar_a,
        "cFEStateStats_UpdateScrollBar",
    ),
    (
        0x001c_3ee8,
        stats_select_category_a,
        "cFEStateStats_SelectCategory",
    ),
    (
        0x001c_4538,
        stats_set_event_course_visible_a,
        "cFEStateStats_SetEventCourseVisible",
    ),
    (
        0x001c_47a8,
        stats_fill_event_list_a,
        "cFEStateStats_FillEventList",
    ),
    (
        0x001c_4b78,
        stats_reset_results_page_a,
        "cFEStateStats_ResetResultsPage",
    ),
    (
        0x001c_4b98,
        stats_on_widget_notify_a,
        "cFEStateStats_OnWidgetNotify",
    ),
    (0x001c_4bd8, stats_post_input_a, "cFEStateStats_PostInput"),
    (0x001c_4cd8, stats_v31_a, "cFEStateStats_v31"),
    (
        0x001c_4d28,
        stats_focus_next_column_a,
        "cFEStateStats_FocusNextColumn",
    ),
    (
        0x001c_4e40,
        stats_focus_prev_column_a,
        "cFEStateStats_FocusPrevColumn",
    ),
    (0x001c_4f58, stats_format_time_a, "cFEStateStats_FormatTime"),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and vtable targets answered by the
// `miss` hook. Fixture ranges: 0x010c0000..0x010cf000 (control words, a state object, sixteen
// objects, a vtable, two net-globals blocks); gate word 0x010cf000, magic 0x4e313504.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    const GATE: u32 = 0x010c_f000;
    const MAGIC: u32 = 0x4e31_3504;
    const AREA: u32 = 0x010c_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const RESULT: u32 = AREA + 0x20;
    /// Set (to `MAGIC`) by the folded-text tests: the text producers the typed body folds into
    /// native Rust (`sprintf`, `StrHash`, `UIText_SetString`, `strlen`) run as the real old
    /// bodies instead of fakes, so both sides see the same private text.
    const REAL_TEXT: u32 = AREA + 0x30;
    /// `selected key + 1` the fake `UIListBox_GetSelected` answers when nonzero.
    const FORCED_KEY: u32 = AREA + 0x40;
    const THIS: u32 = AREA + 0x1000;
    const OBJECTS: u32 = AREA + 0x2000;
    const VTABLE: u32 = AREA + 0x6000;
    const NET_A: u32 = AREA + 0x7000;
    const NET_B: u32 = AREA + 0x7400;
    const MAX_CALLS: u32 = 900;
    const FAKE_BASE: u32 = fakes::FAKE;

    fn obj(k: u32) -> u32 {
        OBJECTS + 0x400 * (k % 16)
    }

    fn global(offset: i32) -> u32 {
        (GAME_GP as i32 + offset) as u32
    }

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    /// A pointer register: mostly canonical, sometimes with noncanonical upper words.
    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    // The fake string hash: of the address for a constant string, of the text a fake
    // `sprintf` wrote for a stack buffer (so old and typed agree whatever their stack layout).
    fn hash_word(x: u32) -> u32 {
        (fakes::mix(x as u64 ^ 0x5bd1_e995) as u32) | 0x100
    }

    fn hash_of(address: u32) -> u64 {
        sx(hash_word(address))
    }

    fn format_arguments(format: u32) -> usize {
        match format {
            0x004a_19f8 | 0x004a_1a88 => 2,
            0x0046_5f00 => 4,
            0x0046_5f18 => 3,
            _ => 1,
        }
    }

    fn text_of(format: u32, a2: u64, a3: u64, t0: u64, t1: u64) -> u32 {
        let words = [a2, a3, t0, t1];
        let mut value = fakes::mix(format as u64);
        for &word in &words[..format_arguments(format)] {
            value = fakes::mix(value ^ word.rotate_left(7));
        }
        value as u32
    }

    fn in_stack(address: u32) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&address)
    }

    fn pick(h: u64, pool: &[u64]) -> u64 {
        pool[(h >> 20) as usize % pool.len()]
    }

    fn pointer_answer(h: u64) -> u64 {
        let k = (h >> 40) as u32;
        match (h >> 8) % 12 {
            0 | 1 => 0,
            2..=7 => sx(obj(k)),
            8 | 9 => sx(obj(k + 1)),
            10 => 0x1234_5678_0000_0000 | obj(k) as u64,
            _ => 0xffff_ffff_0000_0000 | obj(k) as u64,
        }
    }

    fn answer(c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> u64 {
        let [a0, a1, a2, a3, t0, t1] = regs;
        match target {
            STR_HASH => {
                if in_stack(a0 as u32) {
                    let mut value = 0u32;
                    for i in 0..8 {
                        let byte = c.bus.read8((a0 as u32).wrapping_add(i));
                        if byte == 0 {
                            break;
                        }
                        value = value << 4 | (byte as char).to_digit(16).unwrap_or(0);
                    }
                    sx(hash_word(value ^ 0xa5a5))
                } else {
                    hash_of(a0 as u32)
                }
            }
            SPRINTF | FORMAT_STRING => {
                let number = text_of(a1 as u32, a2, a3, t0, t1);
                let text = format!("{number:08x}");
                for (i, byte) in text.bytes().enumerate() {
                    c.bus.write8((a0 as u32).wrapping_add(i as u32), byte);
                }
                c.bus.write8((a0 as u32).wrapping_add(8), 0);
                8
            }
            STRLEN => pick(h, &[0, 1, 2, 3, 4, 0x1_0000_0000, u64::MAX, 7]),
            // `UIText` line count of the string the setter just stored.
            0x003a_0b90 => pick(h, &[0, 1, 1, 2, 3]),
            LIST_SELECTED_INDEX => match c.bus.read32(FORCED_KEY) {
                0 => pick(h, &[0, 1, 2, 3, 4, u64::MAX, 7, 0x1_0000_0001]),
                forced => sx(forced - 1),
            },
            0x0025_f338 => pick(h, &[0, 1, 5, 10, 11, 12, 25, u64::MAX]),
            NET_STATE_QUERY | LOBBY_CHECK => pick(h, &[0, 1, 0x1_0000_0000, 1]),
            BE_PLAYER_CHAR_ID => {
                let table = c.lb(online::CHARACTER_ORDER + (h >> 30) as u32 % 11);
                pick(h, &[table, table, 99, u64::MAX, 0x1_0000_0000 | table])
            }
            CHAR_TO_LIST_INDEX => pick(h, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, u64::MAX, 0x1ff]),
            0x0014_8bc8 | 0x0014_8c68 | 0x0014_8b78 | 0x0014_8cb8 | 0x0014_8d58 | 0x0014_8d08
            | 0x0014_8c18 => pick(
                h,
                &[0, 1, 2, 5, 40, 100, 0x7fff_ffff, u64::MAX, 0x1_0000_0003],
            ),
            t if t < 0x1_0000 => pick(h, &[0, 1, 0x1_0000_0000, 2, u64::MAX, 0, 1]),
            _ => pointer_answer(h),
        }
    }

    /// What a callee may change behind the caller's back (live reloads must see it).
    fn mutate(c: &mut Cpu, h: u64) {
        let on = h & 0x100 != 0;
        match (h >> 56) % 10 {
            0 => c
                .bus
                .write32(THIS + state::SCREEN, if on { obj(6) } else { 0 }),
            1 => c
                .bus
                .write32(global(GP_NET_STATE), if on { obj(9) } else { 0 }),
            2 => c
                .bus
                .write32(global(GP_NET_MANAGER), if on { obj(10) } else { 0 }),
            3 => c
                .bus
                .write32(global(GP_NET_GLOBALS), if on { NET_A } else { NET_B }),
            4 => {
                let string = STRINGS[(h >> 12) as usize % STRINGS.len()];
                c.bus.write32(obj(1) + WIDGET_HASH, hash_word(string));
            }
            5 => c
                .bus
                .write32(THIS + state::ENGINE, if on { obj(5) } else { obj(4) }),
            _ => {}
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
        ];
        fakes::fake_call(c, target);
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        let value = answer(c, target, h, regs);
        if n % 3 == 1 {
            mutate(c, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    /// The old producers of private text (`sprintf`, `StrHash`, `UIText_SetString`, `strlen`)
    /// run for real in the folded-text tests.
    fn real_producer(c: &mut Cpu, address: u32) -> bool {
        matches!(
            address,
            0x0041_7828
                | STR_HASH
                | 0x003a_0c50
                | 0x0041_6810
                | FORMAT_STRING
                | TEXT_SET_STRING
                | 0x0025_f388
                | STATS_FORMAT_TIME
                | 0x003a_0290
        ) && c.bus.read32(REAL_TEXT) == MAGIC
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    if real_producer(c, $address) {
                        // The producers the typed side folds into Rust run for real with their
                        // whole call subtree unrecorded; the rest run real and stay recorded.
                        let private = match $address {
                            0x0041_7828 | FORMAT_STRING | 0x003a_0290 => true,
                            STR_HASH => in_stack(c.g[A0][0] as u32),
                            _ => false,
                        };
                        if private {
                            return fakes::fold(c, $old);
                        }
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
            fake_00144c60,
            ssx3_ee::s01::OVERRIDE_00144C60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4c60
        ),
        (
            fake_001453b8,
            ssx3_ee::s01::OVERRIDE_001453B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_53b8
        ),
        (
            fake_00147488,
            ssx3_ee::s01::OVERRIDE_00147488,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7488
        ),
        (
            fake_001474a8,
            ssx3_ee::s01::OVERRIDE_001474A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_74a8
        ),
        (
            fake_00148b78,
            ssx3_ee::s01::OVERRIDE_00148B78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_8b78
        ),
        (
            fake_00148bc8,
            ssx3_ee::s01::OVERRIDE_00148BC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_8bc8
        ),
        (
            fake_00148c18,
            ssx3_ee::s01::OVERRIDE_00148C18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_8c18
        ),
        (
            fake_00148c68,
            ssx3_ee::s01::OVERRIDE_00148C68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_8c68
        ),
        (
            fake_00148cb8,
            ssx3_ee::s01::OVERRIDE_00148CB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_8cb8
        ),
        (
            fake_00148d08,
            ssx3_ee::s01::OVERRIDE_00148D08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_8d08
        ),
        (
            fake_00148d58,
            ssx3_ee::s01::OVERRIDE_00148D58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_8d58
        ),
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
            fake_0014eec8,
            ssx3_ee::s01::OVERRIDE_0014EEC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_eec8
        ),
        (
            fake_00192d00,
            ssx3_ee::s02::OVERRIDE_00192D00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_2d00
        ),
        (
            fake_001a8500,
            ssx3_ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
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
            fake_001a94d8,
            ssx3_ee::s03::OVERRIDE_001A94D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_94d8
        ),
        (
            fake_001a97b8,
            ssx3_ee::s03::OVERRIDE_001A97B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_97b8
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
            fake_001ab288,
            ssx3_ee::s03::OVERRIDE_001AB288,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_b288
        ),
        (
            fake_001ad208,
            ssx3_ee::s03::OVERRIDE_001AD208,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_d208
        ),
        (
            fake_001ad3e8,
            ssx3_ee::s03::OVERRIDE_001AD3E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_d3e8
        ),
        (
            fake_001ad930,
            ssx3_ee::s03::OVERRIDE_001AD930,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_d930
        ),
        (
            fake_001adc30,
            ssx3_ee::s03::OVERRIDE_001ADC30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_dc30
        ),
        (
            fake_001b0f28,
            ssx3_ee::s03::OVERRIDE_001B0F28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_0f28
        ),
        (
            fake_001b1760,
            ssx3_ee::s03::OVERRIDE_001B1760,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1760
        ),
        (
            fake_001b1808,
            ssx3_ee::s03::OVERRIDE_001B1808,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1808
        ),
        (
            fake_001b1a08,
            ssx3_ee::s03::OVERRIDE_001B1A08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1a08
        ),
        (
            fake_001b1b10,
            ssx3_ee::s03::OVERRIDE_001B1B10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1b10
        ),
        (
            fake_001b1b98,
            ssx3_ee::s03::OVERRIDE_001B1B98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1b98
        ),
        (
            fake_001b1f18,
            ssx3_ee::s03::OVERRIDE_001B1F18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1f18
        ),
        (
            fake_001b1f88,
            ssx3_ee::s03::OVERRIDE_001B1F88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_1f88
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
            fake_001bbd08,
            ssx3_ee::s03::OVERRIDE_001BBD08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_bd08
        ),
        (
            fake_001bec78,
            ssx3_ee::s03::OVERRIDE_001BEC78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_ec78
        ),
        (
            fake_001bfbb8,
            ssx3_ee::s03::OVERRIDE_001BFBB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_fbb8
        ),
        (
            fake_001c3310,
            ssx3_ee::s03::OVERRIDE_001C3310,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_3310
        ),
        (
            fake_001c3d68,
            ssx3_ee::s03::OVERRIDE_001C3D68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_3d68
        ),
        (
            fake_001c3ee8,
            ssx3_ee::s03::OVERRIDE_001C3EE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_3ee8
        ),
        (
            fake_001c4538,
            ssx3_ee::s03::OVERRIDE_001C4538,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_4538
        ),
        (
            fake_001c47a8,
            ssx3_ee::s03::OVERRIDE_001C47A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_47a8
        ),
        (
            fake_001c49c8,
            ssx3_ee::s03::OVERRIDE_001C49C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_49c8
        ),
        (
            fake_001c4b78,
            ssx3_ee::s03::OVERRIDE_001C4B78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_4b78
        ),
        (
            fake_001c4d28,
            ssx3_ee::s03::OVERRIDE_001C4D28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_4d28
        ),
        (
            fake_001c4e40,
            ssx3_ee::s03::OVERRIDE_001C4E40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_4e40
        ),
        (
            fake_001c4f58,
            ssx3_ee::s03::OVERRIDE_001C4F58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_4f58
        ),
        (
            fake_001c57c0,
            ssx3_ee::s03::OVERRIDE_001C57C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_57c0
        ),
        (
            fake_001c5878,
            ssx3_ee::s03::OVERRIDE_001C5878,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5878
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
            fake_0025b800,
            ssx3_ee::s06::OVERRIDE_0025B800,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_b800
        ),
        (
            fake_0025cd28,
            ssx3_ee::s06::OVERRIDE_0025CD28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_cd28
        ),
        (
            fake_0025d1b8,
            ssx3_ee::s06::OVERRIDE_0025D1B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d1b8
        ),
        (
            fake_0025d428,
            ssx3_ee::s06::OVERRIDE_0025D428,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_d428
        ),
        (
            fake_0025da90,
            ssx3_ee::s06::OVERRIDE_0025DA90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_da90
        ),
        (
            fake_0025e348,
            ssx3_ee::s06::OVERRIDE_0025E348,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_e348
        ),
        (
            fake_0025f338,
            ssx3_ee::s06::OVERRIDE_0025F338,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f338
        ),
        (
            fake_0025f388,
            ssx3_ee::s06::OVERRIDE_0025F388,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_f388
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
            fake_00264f88,
            ssx3_ee::s07::OVERRIDE_00264F88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_4f88
        ),
        (
            fake_00265018,
            ssx3_ee::s07::OVERRIDE_00265018,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5018
        ),
        (
            fake_00265140,
            ssx3_ee::s07::OVERRIDE_00265140,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5140
        ),
        (
            fake_00265768,
            ssx3_ee::s07::OVERRIDE_00265768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5768
        ),
        (
            fake_002c2718,
            ssx3_ee::s08::OVERRIDE_002C2718,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2718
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
            fake_003184e8,
            ssx3_ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ),
        (
            fake_00397870,
            ssx3_ee::s13::OVERRIDE_00397870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7870
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039a3f8,
            ssx3_ee::s13::OVERRIDE_0039A3F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a3f8
        ),
        (
            fake_0039a568,
            ssx3_ee::s13::OVERRIDE_0039A568,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a568
        ),
        (
            fake_0039a670,
            ssx3_ee::s13::OVERRIDE_0039A670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a670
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
            fake_0039c428,
            ssx3_ee::s13::OVERRIDE_0039C428,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c428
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
            fake_0039e508,
            ssx3_ee::s13::OVERRIDE_0039E508,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e508
        ),
        (
            fake_0039f190,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f190
        ),
        (
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ),
        (
            fake_003a0290,
            ssx3_ee::s13::OVERRIDE_003A0290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0290
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a0e90,
            ssx3_ee::s13::OVERRIDE_003A0E90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0e90
        ),
        (
            fake_003ee560,
            ssx3_ee::s14::OVERRIDE_003EE560,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_e560
        ),
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_003a0b38,
            ssx3_ee::s13::OVERRIDE_003A0B38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0b38
        ),
        (
            fake_003a0b90,
            ssx3_ee::s13::OVERRIDE_003A0B90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0b90
        ),
        (
            fake_00317e30,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e30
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

    const STRINGS: &[u32] = &[
        0x0045dcc8, 0x0045fcd8, 0x0045fd98, 0x0045fe40, 0x0045fe60, 0x0045ff10, 0x0045ff28,
        0x00460cc8, 0x004612c0, 0x004612c8, 0x00461340, 0x00461350, 0x00461360, 0x00461378,
        0x00461390, 0x00461408, 0x00461458, 0x004614e8, 0x004615f8, 0x00461618, 0x00461684,
        0x00461688, 0x0046168c, 0x00461690, 0x004619f8, 0x00461a88, 0x00461b18, 0x00461b20,
        0x00461bb8, 0x00461c10, 0x00461c18, 0x00461c20, 0x00461c28, 0x00461d60, 0x00461d98,
        0x00461f00, 0x004620c8, 0x00462338, 0x00462468, 0x00462478, 0x00462968, 0x00462b48,
        0x00462ba0, 0x00462c50, 0x00462c88, 0x00462d10, 0x00462dc8, 0x00462de0, 0x00462e00,
        0x00462e10, 0x00462e20, 0x00462e30, 0x00462e40, 0x00462e58, 0x00462e70, 0x00462e88,
        0x00462ea0, 0x00462eb8, 0x00462ed0, 0x00462ee8, 0x00462f08, 0x00462f18, 0x00462f58,
        0x00462f78, 0x00463090, 0x004630a8, 0x00463108, 0x004634e8, 0x00463550, 0x00463800,
        0x00463818, 0x00463830, 0x00463848, 0x00463868, 0x00463890, 0x004638b0, 0x004639a0,
        0x004639b8, 0x004639d0, 0x004639e0, 0x00463a78, 0x00463a90, 0x00463aa8, 0x00463ac0,
        0x00464fc0, 0x004651e0, 0x004651f8, 0x00465208, 0x00465218, 0x00465228, 0x00465238,
        0x00465248, 0x00465260, 0x00465278, 0x00465290, 0x0046590c, 0x00465918, 0x00465c68,
        0x00465c78, 0x00465c88, 0x00465c98, 0x00465ca8, 0x00465cb8, 0x00465cc8, 0x00465ce0,
        0x00465cf0, 0x00465d00, 0x00465d10, 0x00465d20, 0x00465d30, 0x00465d40, 0x00465d50,
        0x00465d60, 0x00465d70, 0x00465d80, 0x00465d90, 0x00465da0, 0x00465db0, 0x00465dc0,
        0x00465dd8, 0x00465df8, 0x00465e10, 0x00465e20, 0x00465e58, 0x00465e68, 0x00465e78,
        0x00465e88, 0x00465e98, 0x00465ea8, 0x00465eb8, 0x00465ec8, 0x00465ed8, 0x00465ee8,
        0x00465f00, 0x00465f18, 0x004a12c0, 0x004a1390, 0x004a1408, 0x004a19f8, 0x004a1a88,
        0x004a1b18, 0x004a1b20, 0x004a1bb8, 0x004a1c10, 0x004a1c18, 0x004a1c20, 0x004a1c28,
    ];

    fn palette(rng: &mut Rng) -> u32 {
        match rng.next_u32() % 20 {
            0..=7 => obj(rng.next_u32()),
            8 => VTABLE,
            9..=11 => 0,
            12 | 13 => 1,
            14 => 2,
            15 => 3,
            16 => u32::MAX,
            17 => rng.next_u32() % 41,
            _ => 0x10 + rng.next_u32() % 64,
        }
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3504_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        difftest::c_library(c);
        difftest::put_c_str(c, 0x0046_5d60, "resultsItem0%d");
        difftest::put_c_str(c, 0x0046_5d70, "pointsItem0%d");
        difftest::put_c_str(c, 0x0046_5d80, "personaItem0%d");
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed >= 240 {
                fakes::late_stop(seed)
            } else if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 12
            },
        );
        // Words the old body reads from its own frame but never writes: both sides read zero.
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + off, 0);
        }
        for off in (0..0x800).step_by(4) {
            c.bus.write32(THIS + off, palette(&mut rng));
        }
        for k in 0..16 {
            for off in (0..0x400).step_by(4) {
                c.bus.write32(obj(k) + off, palette(&mut rng));
            }
            // Flag words are arbitrary integers; every object answers a virtual call.
            c.bus.write32(obj(k) + 0x14, rng.next_u32());
            c.bus.write32(obj(k) + 0x90, rng.next_u32());
            for off in [0, 4, 8, 0xc] {
                c.bus.write32(obj(k) + off, VTABLE);
            }
        }
        for slot in 0..0x80u32 {
            let delta = [0u16, 0, 0, 4, 0xfffc, 8][digit(seed, 100 + slot, 6)];
            c.bus.write16(VTABLE + 8 * slot, delta);
            c.bus
                .write32(VTABLE + 8 * slot + 4, FAKE_BASE + 0x10 * slot);
        }
        for net in [NET_A, NET_B] {
            for off in (0..0x400).step_by(4) {
                c.bus.write32(net + off, palette(&mut rng));
            }
            c.bus.write32(
                net + net_globals::COUNT,
                sel(seed, 90, &[0, 1, 2, 3, 4, 5, 12]),
            );
        }
        // The state, its engine, screen, parent and keyboard.
        c.bus.write32(THIS + state::VTABLE, VTABLE);
        c.bus.write32(THIS + state::ENGINE, obj(5));
        c.bus.write32(THIS + state::PARENT, obj(7));
        c.bus
            .write32(THIS + state::SCREEN, if seed % 5 == 4 { 0 } else { obj(6) });
        c.bus.write32(THIS + 0x69c, obj(8));
        c.bus.write32(
            obj(5) + 0x14,
            if digit(seed, 91, 3) == 0 { 0 } else { obj(11) },
        );
        c.bus.write32(obj(6) + 0xd0, obj(12));
        c.bus.write32(obj(12) + 0x10, obj(13));
        // Application, net globals and net manager (gp-relative words).
        c.bus.write32(global(GP_APP), obj(2));
        c.bus.write32(obj(2) + 0x78, obj(3));
        c.bus.write32(obj(2) + 0x8c, obj(4));
        c.bus.write32(global(GP_NET_GLOBALS), NET_A);
        c.bus.write32(
            global(GP_NET_STATE),
            if digit(seed, 92, 2) == 0 { 0 } else { obj(9) },
        );
        c.bus.write32(
            global(GP_NET_MANAGER),
            if digit(seed, 93, 2) == 0 { 0 } else { obj(10) },
        );
        c.bus.write32(global(0x1d98), digit(seed, 94, 2) as u32);
        for off in [0xda0, -0x1684, -0x1688, -0x168c, -0x1690] {
            c.bus.write32(global(off), palette(&mut rng));
        }
        c.bus.write32(
            online::LOBBY + online::LOBBY_OPPONENT,
            sel(seed, 95, &[u32::MAX, 0, 5, 0x8000_0000]),
        );
        c.bus
            .write32(online::LOBBY_ALL_ZERO, sel(seed, 96, &[0, 1, 5]));
        for j in 0..7 {
            c.bus
                .write8(online::OWN_STATS + j, digit(seed, 110 + j, 256) as u8);
        }
        // Default arguments: the state, a widget, an action and one more word.
        c.g[A0][0] = wide(THIS, seed, 1);
        c.g[A1][0] = wide(obj(1), seed, 2);
        c.g[A2][0] = sel(seed, 3, &[5, 6, 8, 9, 13, 0xf, 0x14, 0x1_0000_0005]);
        c.g[A3][0] = sel(seed, 4, &[0, 1, 4, 0x1_0000_0001]);
        tweak(c, entry, seed);
    }

    fn w(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn string_hash(offset: u32) -> u32 {
        hash_word(0x0046_0000 + offset)
    }

    /// Per-entry fixtures: the registers and words that steer each function through its
    /// branches (the generic fixture alone reaches the null/nonnull and flag ones).
    fn tweak(c: &mut Cpu, entry: u32, s: u32) {
        let widget = obj(1);
        let this = THIS;
        match entry {
            // Persona: the widget's hash picks one of the four texts (or none).
            0x001a_d308 => {
                let offset = [0x2e00, 0x2e10, 0x2e20, 0x2e30, 0x2e40, 0x1234][s as usize % 6];
                w(c, widget + WIDGET_HASH, string_hash(offset));
            }
            // Zero to six names; a name per row.
            0x001a_d3e8 => {
                let count = [0, 1, 2, 3, 4, 5, 6][s as usize % 7];
                w(c, NET_A + net_globals::COUNT, count);
                w(c, NET_B + net_globals::COUNT, count);
            }
            0x001a_d5e8 => {
                let actions: [u64; 15] = [
                    5,
                    5,
                    5,
                    6,
                    8,
                    8,
                    13,
                    14,
                    9,
                    7,
                    12,
                    4,
                    15,
                    0x1_0000_0005,
                    0xffff_ffff_0000_0008,
                ];
                c.g[A2][0] = actions[s as usize % 15];
                let count = digit(s, 5, 7) as u32;
                w(c, NET_A + net_globals::COUNT, count);
                w(c, NET_B + net_globals::COUNT, count);
                let row = [
                    u32::MAX,
                    0,
                    1,
                    count.wrapping_sub(1),
                    count,
                    count + 1,
                    0x8000_0000,
                    0x7fff_ffff,
                ][digit(s, 6, 8)];
                w(c, widget + WIDGET_ACTION_ID, row);
            }
            0x001a_d8c0 => {
                w(
                    c,
                    widget + WIDGET_ACTION_ID,
                    [0x816, 0x819, 5, 0x816, 0x819][s as usize % 5],
                );
                c.g[A2][0] = sel(s, 5, &[0xf, 0x14, 5, 0x1_0000_000f]);
            }
            0x001a_d930 | 0x001a_d9c8 | 0x001b_1f18 => {
                c.g[A2][0] = [0xf, 0x14, 0x1_0000_000f, 0, 0xf][s as usize % 5];
            }
            0x001a_da30 => {
                c.g[A1][0] = [
                    0xd6,
                    0xd8,
                    0xd9,
                    0x104,
                    0x102,
                    0x111,
                    0xe1,
                    0x100,
                    0xd7,
                    0x1_0000_00d6,
                    0xd5,
                    0x104,
                ][s as usize % 12];
                c.g[A2][0] = sx(widget);
            }
            0x001a_dc30 => {
                c.g[A1][0] = sx(widget);
                let id = [
                    0x6669_6c74,
                    0x6475_706c,
                    0x696e_616d,
                    0x6669_6c75,
                    0x6669_6c73,
                    0x8000_0000,
                    0x1234,
                ][s as usize % 7];
                w(c, widget + 8, id);
                w(c, this + persona::SUBMITTING, [0, 1, 0, 1][digit(s, 5, 4)]);
            }
            // Online character select.
            0x001b_0f28 => {
                let table: Vec<u64> = (0..10).map(|i| c.lb(online::CHARACTER_ORDER + i)).collect();
                let list = [
                    table[0],
                    table[1],
                    table[4],
                    table[9],
                    table[5],
                    0x1_0000_0000 | table[3],
                    99,
                    u64::MAX,
                    table[8],
                    table[2],
                    table[7],
                    table[6],
                ];
                c.g[A0][0] = list[s as usize % 12];
            }
            0x001b_1068 => {
                c.g[A1][0] = [0, 1, 0x1_0000_0000, u64::MAX][s as usize % 4];
            }
            0x001b_10f8 => {
                let id = [string_hash(0x3818), string_hash(0x3830), 0x77][s as usize % 3];
                w(c, widget + WIDGET_HASH, id);
            }
            0x001b_1280 => {
                c.g[A1][0] = if s % 9 == 8 { 0 } else { sx(widget) };
                c.g[A2][0] =
                    [5, 6, 9, 7, 0x1_0000_0005, 0x1_0000_0006, 3, 0, 5, 6, 9][s as usize % 11];
                w(c, this + online::LOCKED, [0, 1, 0, 2][digit(s, 6, 4)]);
                w(
                    c,
                    this + online::CHAR_ID,
                    [0, 1, 2, 3, u32::MAX, 5][digit(s, 7, 6)],
                );
                w(
                    c,
                    widget + WIDGET_HASH,
                    [string_hash(0x3818), 0x77][digit(s, 8, 2)],
                );
            }
            0x001b_1590 => {
                w(c, this + online::LOCKED, [0, 1, 5][s as usize % 3]);
            }
            0x001b_15d8 => {
                c.g[A1][0] = [
                    0xe0,
                    0xee,
                    0xf1,
                    0xf3,
                    0xf5,
                    0xf6,
                    0xf7,
                    0xf8,
                    0xfa,
                    0x10c,
                    0x112,
                    0x113,
                    0xe1,
                    0x100,
                    0x1_0000_00f3,
                    0x40,
                ][s as usize % 16];
                if s >= 8000 {
                    // Each of an event's first calls stopped.
                    c.bus.write32(UNWIND_AT, s / 16 % 5);
                }
            }
            0x001b_1a08 => {
                c.g[A1][0] = [0, 1, 0x1_0000_0000][s as usize % 3];
                c.g[A2][0] = sel(s, 5, &[0, 1, 0x1_0000_0001]);
            }
            0x001b_1b10 => {
                c.g[A1][0] = [0, 5, 29, 30, 31, 0x1_0000_0003, u64::MAX, 7][s as usize % 8];
                c.g[A2][0] = sel(s, 5, &[0, 1, 0x1_0000_0000]);
            }
            0x001b_1b98 => {
                for i in 0..31 {
                    let row = 0x0044_1500 + 16 * i;
                    c.bus.write32(online::STAT_ROWS + 4 * i, row);
                    difftest::put_c_str(c, row, &format!("stat{i}"));
                }
                for (at, text) in [
                    (0x004a_12c0, "%d"),
                    (0x004a_19f8, "%s%s"),
                    (0x004a_1b18, "L"),
                    (0x004a_1b20, "R"),
                ] {
                    difftest::put_c_str(c, at, text);
                }
                c.g[A1][0] = [0, 3, 29, 30, 31, 32, 0x1_0000_0003, u64::MAX][s as usize % 8];
                c.g[A2][0] = sel(s, 5, &[0, 1, 0x1_0000_0000]);
                c.g[A3][0] = sel(s, 6, &[0, 1, 0x1_0000_0000, 5]);
            }
            0x001b_1ec0 => {
                w(
                    c,
                    widget + WIDGET_ACTION_ID,
                    [0x835, 0x838, 0x839, 0, 0x838][s as usize % 5],
                );
                c.g[A2][0] = sel(s, 5, &[0xf, 0x14, 5]);
            }
            // Create-room popup.
            0x001b_e8b0 => {
                let offset = [
                    0x51f8, 0x5208, 0x2ba0, 0x5218, 0x5228, 0x2b48, 0x5238, 0x7777,
                ][s as usize % 8];
                w(c, widget + WIDGET_HASH, string_hash(offset));
            }
            0x001b_ea38 => {
                c.g[A2][0] = [
                    5,
                    5,
                    5,
                    5,
                    6,
                    9,
                    9,
                    9,
                    13,
                    13,
                    13,
                    7,
                    0x1_0000_0005,
                    0,
                    5,
                    9,
                ][s as usize % 16];
                w(
                    c,
                    widget + WIDGET_ACTION_ID,
                    [0, 1, 2, 3, 4, u32::MAX][digit(s, 5, 6)],
                );
                if s % 3 == 0 {
                    c.g[A1][0] = sx(widget);
                    w(c, this + room::LIST_BOX, widget);
                }
                w(c, obj(8) + WIDGET_ACTION_ID, [0, 1, 2, 3][digit(s, 6, 4)]);
            }
            // Stats.
            0x001c_2f00 => {
                const CHECKS: [u32; 17] = [
                    0x0046_5c78,
                    0x0046_5c88,
                    0x0046_5c98,
                    0x004a_1c10,
                    0x0046_5ca8,
                    0x0046_5cb8,
                    0x0046_5cc8,
                    0x0046_5ce0,
                    0x004a_1c18,
                    0x0046_5cf0,
                    0x0046_5d00,
                    0x0046_5d10,
                    0x004a_1bb8,
                    0x0046_5d20,
                    0x0046_5d30,
                    0x0046_5d40,
                    0x0046_5d50,
                ];
                // Real hashes: this test runs the real `StrHash` and `sprintf` (`REAL_TEXT`).
                let k = s as usize % 22;
                let id = if k < 17 {
                    crate::ui_boundaries::str_hash(c, CHECKS[k])
                } else if k < 20 {
                    let format = 0x0046_5d60 + 0x10 * (k as u32 - 17);
                    let name = sprintf_guest_format(c, format, &[Arg::Int(digit(s, 5, 10) as u64)]);
                    crate::ui_boundaries::str_hash_bytes(&name)
                } else {
                    0x77
                };
                w(c, widget + WIDGET_HASH, id);
            }
            0x001c_32b8 => {
                c.g[A1][0] = [0, 1, 0x1_0000_0000][s as usize % 3];
            }
            // The "%s %d" format of the old `UStr_SprintfAsciiFmt` calls (rodata; on hash words
            // the old text overruns its buffer).
            0x001b_1808 => difftest::put_c_str(c, 0x004a_1a88, "%s %d"),
            0x001c_3310 => {
                // The rodata the old body and its real callees read: the rank entry's repeated
                // long-word template ("l*", `TagFieldGetBinary`), the three row-name patterns,
                // the score and plain-time "%d", the clock formats with their tick, and the
                // empty text of blank rows (this fixture's own names).
                difftest::put_c_str(c, 0x004a_2f30, "l*");
                for (at, text) in [
                    (0x0046_5d90, "rowName%d"),
                    (0x0046_5da0, "rowScore%d"),
                    (0x0046_5db0, "rowTime%d"),
                    (0x004a_12c0, "%d"),
                    (0x004a_1c20, "%d"),
                    (0x0046_5f00, "%d:%02d:%02d.%03d"),
                    (0x0046_5f18, "%d:%02d.%03d"),
                    (GAME_GP - 0x1d60, ""),
                ] {
                    difftest::put_c_str(c, at, text);
                }
                difftest::put_floats(c, &[(GAME_GP - 0x590c, 1.0 / 60.0)]);
                // The real `LobbyMan_GetRankListEntry` runs on the old side: a lobby that is up
                // (or not), mode 0..2 and, behind every fake list answer, a parsable "l,l" text.
                for net in [NET_A, NET_B] {
                    w(c, net, [0, 1, 1, 1][digit(s, 7, 4)]);
                    w(c, net + 0xf8, digit(s, 8, 3) as u32);
                }
                for k in 0..16u32 {
                    let text: &[u8] = [&b"12,3\0"[..], b"7,9\0", b"\0", b"ff,10\0", b"-5,2\0"]
                        [digit(s, 200 + k, 5)];
                    for (i, &byte) in text.iter().enumerate() {
                        c.bus.write8(obj(k) + 0x28 + i as u32, byte);
                    }
                }
                w(
                    c,
                    this + stats::FIRST_ROW,
                    [0, 1, 5, 12, 0x7fff_ffff, u32::MAX][digit(s, 5, 6)],
                );
                w(c, this + stats::TIME_FORMAT, [0, 1][digit(s, 6, 2)]);
            }
            0x001c_3668 => {
                for (at, text) in [
                    (0x0046_5c78, "EventList"),
                    (0x0046_5c88, "CourseList"),
                    (0x0046_5cf0, "Txt_Overal"),
                    (0x0046_5d00, "Txt_Race"),
                    (0x0046_5d10, "Txt_FreeStyle"),
                    (0x0046_5d60, "resultsItem0%d"),
                ] {
                    difftest::put_c_str(c, at, text);
                }
                c.g[A1][0] = if s % 10 == 9 { 0 } else { sx(widget) };
                c.g[A2][0] = [
                    1,
                    1,
                    1,
                    2,
                    2,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    9,
                    9,
                    0,
                    10,
                    0x1_0000_0001,
                    0x1_0000_0009,
                    9,
                ][s as usize % 20];
                // This test runs the real `StrHash`/`sprintf` (`run_folded`): the widget's hash is
                // the real hash of the label it stands for.
                let real = |text: &[u8]| crate::ui_boundaries::str_hash_bytes(text);
                let id = match digit(s, 5, 12) {
                    0 | 8 => real(b"EventList"),
                    1 | 9 => real(b"CourseList"),
                    2 | 10 => real(b"Txt_Overal"),
                    3 => real(b"Txt_Race"),
                    4 | 11 => real(b"Txt_FreeStyle"),
                    5 | 6 => real(format!("resultsItem0{}", digit(s, 6, 10)).as_bytes()),
                    _ => 0x77,
                };
                w(c, widget + WIDGET_HASH, id);
                // A short parent chain for the real `getAbsPosition` (the palette would loop).
                w(c, widget + 0x40, [0, obj(2)][digit(s, 9, 2)]);
                w(c, obj(2) + 0x40, 0);
                w(c, this + stats::CATEGORY, [0, 1, 2, 3][digit(s, 7, 4)]);
                w(c, this + stats::FLAGS, [0, 2, 4, 6, 1, 8][digit(s, 8, 6)]);
            }
            0x001c_3d68 => {
                c.g[A1][0] = [u64::MAX, 0, 1, 5, 12, 3][s as usize % 6];
                c.g[A2][0] = [u64::MAX, 0, 1, 2, 5, 12][digit(s, 5, 6)];
            }
            0x001c_3ee8 => {
                c.g[A1][0] = [0, 1, 2, 3, 0x1_0000_0001, 1, 2, 0][s as usize % 8];
                w(c, this + stats::CATEGORY, [0, 1, 2, 3][digit(s, 5, 4)]);
            }
            0x001c_4538 => {
                c.g[A1][0] = [0, 1, 0x1_0000_0000][s as usize % 3];
            }
            0x001c_49c8 => {
                // Pairs (mode, key) that have rows in the course table.
                let pairs = [(0, 0), (1, 0), (1, 4), (2, 1), (2, 2), (2, 3), (2, 4)];
                let (mode, key) = pairs[digit(s, 5, 7)];
                // Give each query one or more course entries, including a single match.
                for i in 0..29u32 {
                    let (category, tag) = pairs[if i < 9 {
                        0
                    } else if i == 9 {
                        1
                    } else {
                        2 + (i as usize - 10) % 5
                    }];
                    difftest::put_words(c, COURSE_TABLE + 16 * i, &[i, 100 + i, tag, category]);
                }
                w(c, this + stats::CATEGORY, mode);
                w(c, FORCED_KEY, key + 1);
            }
            0x001c_47a8 => {
                // The event ids of the mode 2 and the mode 1 list: 4 is the entry with a text id.
                difftest::put_words(c, 0x0046_db88, &[6, 4, 7, 9]);
                difftest::put_words(c, 0x0046_db98, &[5, 4]);
                w(
                    c,
                    this + stats::CATEGORY,
                    [0, 1, 2, 3, u32::MAX][s as usize % 5],
                );
            }
            0x001c_4b98 => {
                c.g[A2][0] = [4, 6, 5, 0, 0x1_0000_0004, 4, 6][s as usize % 7];
            }
            0x001c_4bd8 => {
                w(c, this + 0x6e4, [0, 1, 2, 3, 4, u32::MAX][digit(s, 5, 6)]);
            }
            0x001c_4cd8 => {
                c.g[A1][0] = [0xe1, 0xe2, 0x1_0000_00e1, 0, 0xe1][s as usize % 5];
            }
            0x001c_4d28 | 0x001c_4e40 => {
                w(c, this + 0x6e4, [0, 1, 2, 3, 4, u32::MAX][s as usize % 6]);
            }
            0x001c_4f58 => {
                // Sixty ticks a second.
                difftest::put_floats(c, &[(GAME_GP - 0x590c, 1.0 / 60.0)]);
                c.g[A1][0] = sx(widget);
                c.g[A2][0] = [
                    0,
                    59,
                    60,
                    3599,
                    3600,
                    215_999,
                    216_000,
                    400_000,
                    0xffff_ffff,
                    0x1_0000_0007,
                    100,
                    7,
                ][s as usize % 12];
            }
            _ => {}
        }
    }

    fn run(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary(typed, seeds, &|c, seed| setup(c, seed, entry));
    }

    // Functions that call nothing (the oracle demands fake calls from the others).
    fn run_leaf(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    /// The old side's `sprintf` and private-text `StrHash` run for real inside `fakes::fold`
    /// (`REAL_TEXT`); only the setter's internal records are dropped here.
    fn folded_text(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            // The setter's internals that `set_string_bytes` does in Rust (its outer calls:
            // free, allocate, count lines, dirty/style callbacks, stay compared).
            0x003a_0c50 | 0x003a_0e90 | 0x0025_f388 | STATS_FORMAT_TIME | 0x003a_0c70
            | 0x0039_7ad8 | 0x003a_0eb0 | 0x0041_6810 | 0x003d_bca0 | 0x003d_be20 | 0x003d_be40 => {
                fakes::Map::Drop(0)
            }
            _ => fakes::Map::Keep,
        }
    }

    /// [`folded_text`], and `TagFieldGetBinary` (inside the old `LobbyMan_GetRankListEntry`):
    /// the typed side's owned rank-entry core reads the entry's time word in Rust.
    fn rank_entry_text(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            0x003e_d678 => fakes::Map::Drop(0),
            _ => folded_text(c, record),
        }
    }

    fn run_folded(entry: u32, typed: GuestFn, seeds: u32) {
        run_folded_with(entry, typed, seeds, folded_text);
    }

    fn run_folded_with(entry: u32, typed: GuestFn, seeds: u32, map: fakes::MapFn) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                setup(c, seed, entry);
                c.bus.write32(REAL_TEXT, MAGIC);
            },
            map,
            &[],
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                run($entry, $adapter, $seeds);
            }
        };
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run($entry, typed, $seeds);
            }
        };
    }

    macro_rules! leaf_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                run_leaf($entry, $adapter, $seeds);
            }
        };
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run_leaf($entry, typed, $seeds);
            }
        };
    }

    leaf_test!(
        online_select_empty_child_handler_boundary,
        0x001a_94d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_empty_child_handler_a,
        48
    );
    boundary_test!(
        select_persona_ctor_boundary,
        0x001a_d130,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_ctor_a,
        48,
        result
    );
    boundary_test!(
        select_persona_init_boundary,
        0x001a_d178,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_init_a,
        48,
        result
    );
    boundary_test!(
        select_persona_update_boundary,
        0x001a_d1e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_update_a,
        48,
        result
    );
    boundary_test!(
        select_persona_submit_boundary,
        0x001a_d208,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_submit_a,
        48
    );
    boundary_test!(
        select_persona_on_widget_created_boundary,
        0x001a_d308,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_on_widget_created_a,
        48
    );
    boundary_test!(
        select_persona_fill_list_boundary,
        0x001a_d3e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_fill_list_a,
        64
    );
    boundary_test!(
        select_persona_v25_boundary,
        0x001a_d4f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_v25_a,
        48
    );
    boundary_test!(
        select_persona_on_widget_action_boundary,
        0x001a_d5e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_on_widget_action_a,
        160
    );
    boundary_test!(
        select_persona_on_child_event_boundary,
        0x001a_d8c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_on_child_event_a,
        48
    );
    boundary_test!(
        select_persona_on_save_account_popup_event_boundary,
        0x001a_d930,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_on_save_account_popup_event_a,
        48
    );
    boundary_test!(
        select_persona_v33_boundary,
        0x001a_d9c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_v33_a,
        48
    );
    boundary_test!(
        select_persona_v31_boundary,
        0x001a_da30,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_v31_a,
        96,
        result
    );
    boundary_test!(
        select_persona_on_submit_result_boundary,
        0x001a_dc30,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_on_submit_result_a,
        64
    );
    leaf_test!(
        online_select_char_to_list_index_boundary,
        0x001b_0f28,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_char_to_list_index_a,
        48,
        result
    );
    boundary_test!(
        online_select_ctor_boundary,
        0x001b_0f60,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_ctor_a,
        32,
        result
    );
    boundary_test!(
        online_select_init_boundary,
        0x001b_0fb0,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_init_a,
        48
    );
    boundary_test!(
        online_select_update_boundary,
        0x001b_1048,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_update_a,
        48,
        result
    );
    boundary_test!(
        online_select_on_gain_transition_boundary,
        0x001b_1068,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_on_gain_transition_a,
        48,
        result
    );
    boundary_test!(
        online_select_on_widget_created_boundary,
        0x001b_10f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_on_widget_created_a,
        64
    );
    boundary_test!(
        online_select_on_widget_action_boundary,
        0x001b_1280,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_on_widget_action_a,
        160
    );
    boundary_test!(
        online_select_v25_boundary,
        0x001b_14d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_v25_a,
        48
    );
    boundary_test!(
        online_select_handle_input_boundary,
        0x001b_1590,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_handle_input_a,
        48,
        result
    );
    boundary_test!(
        online_select_v31_boundary,
        0x001b_15d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_v31_a,
        9760,
        result
    );
    boundary_test!(
        online_select_show_opponent_char_boundary,
        0x001b_1760,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_show_opponent_char_a,
        48
    );
    // Folded text: the "%s %d" `UStr_SprintfAsciiFmt` runs as the real old body (its subtree
    // unrecorded) and `UIText_SetWideString` as the real old setter; the typed side formats
    // natively and sets the units through the owned setter core. Branches: no screen, a missing
    // text object (each of the four boxes), the plain text boxes, the formatted boxes with a null
    // and a non-null localised name, and a callee unwinding at each external call.
    #[test]
    fn online_select_fill_player_info_boundary() {
        run_folded(0x001b_1808, online_select_fill_player_info_a, 64);
    }
    boundary_test!(
        online_select_shift_frame_layer_boundary,
        0x001b_1a08,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_shift_frame_layer_a,
        48
    );
    boundary_test!(
        online_select_show_character_boundary,
        0x001b_1b10,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_show_character_a,
        64
    );
    // Folded text: the "%s%s" name hashed natively; each stat's "%d" text set through the owned
    // `UIText_SetString` path. Branches: index >= 31 (nothing), a missing object, hidden
    // (`visible == 0`), own and opponent stats, the all-zero lobby (fixed 0x28 stats), missing
    // bar/number objects, and a callee unwinding at each external call. Not reached: a `%s`
    // row pointer that is null (the STAT_ROWS table is real `.data`).
    #[test]
    fn online_select_show_char_stats_boundary() {
        run_folded(0x001b_1b98, online_select_show_char_stats_a, 96);
    }
    boundary_test!(
        online_select_on_child_event_boundary,
        0x001b_1ec0,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_on_child_event_a,
        48
    );
    boundary_test!(
        online_select_on_quit_popup_event_boundary,
        0x001b_1f18,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_select_on_quit_popup_event_a,
        48
    );
    boundary_test!(
        room_popup_ctor_boundary,
        0x001b_e7d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_ctor_a,
        48,
        result
    );
    boundary_test!(
        room_popup_init_boundary,
        0x001b_e828,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_init_a,
        48,
        result
    );
    boundary_test!(
        room_popup_update_boundary,
        0x001b_e890,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_update_a,
        48,
        result
    );
    boundary_test!(
        room_popup_on_widget_created_boundary,
        0x001b_e8b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_on_widget_created_a,
        64
    );
    leaf_test!(
        room_popup_v21_boundary,
        0x001b_ea30,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_v21_a,
        48,
        result
    );
    boundary_test!(
        room_popup_on_widget_action_boundary,
        0x001b_ea38,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_on_widget_action_a,
        128
    );
    boundary_test!(
        room_popup_validate_room_name_boundary,
        0x001b_ec78,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_validate_room_name_a,
        48,
        result
    );
    boundary_test!(
        room_popup_v31_boundary,
        0x001b_ed28,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_v31_a,
        48,
        result
    );
    boundary_test!(
        room_popup_v25_boundary,
        0x001b_ed58,
        ssx3_game_base::difftest::fakes::deleted_body,
        room_popup_v25_a,
        48
    );
    boundary_test!(
        stats_ctor_boundary,
        0x001c_2d18,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_ctor_a,
        48,
        result
    );
    boundary_test!(
        stats_ctor_2_boundary,
        0x001c_2d90,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_ctor_2_a,
        48,
        result
    );
    boundary_test!(
        stats_init_boundary,
        0x001c_2e00,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_init_a,
        48
    );
    boundary_test!(
        stats_v32_boundary,
        0x001c_2e70,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_v32_a,
        48,
        result
    );
    boundary_test!(
        stats_update_boundary,
        0x001c_2ee0,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_update_a,
        48,
        result
    );
    // Folded text: the numbered row/column names ("%d" patterns) hashed natively. Branches: each
    // of the seventeen fixed hashes, a row hash of each pattern (hit), and no match (0x77).
    #[test]
    fn stats_on_widget_created_boundary() {
        run_folded(0x001c_2f00, stats_on_widget_created_a, 128);
    }
    boundary_test!(
        stats_transition_in_boundary,
        0x001c_32b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_transition_in_a,
        48,
        result
    );
    // Folded: `LobbyMan_GetRankListEntry`, `FormatTime`, the row-name `sprintf`/`StrHash` and the
    // text setters run as the real old bodies on the old side (their own records dropped), the
    // typed side reaches the same producers through owned cores. Branches: no screen, a page
    // object with a stale or zero count, ten rows with and without a found entry (lobby down,
    // modes 0..2, three template texts), the clock format and the plain "%d", missing row
    // objects, and a callee unwinding at each external call. Not reached: a template text that
    // does not fill both words (the entry's text is planted).
    #[test]
    fn stats_refresh_results_boundary() {
        run_folded_with(0x001c_3310, stats_refresh_results_a, 96, rank_entry_text);
    }
    boundary_test!(
        stats_v25_boundary,
        0x001c_3570,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_v25_a,
        48
    );
    // Folded: the row-name `sprintf`/`StrHash` and `getAbsPosition` run as the real old bodies on
    // the old side (their records dropped); the typed side hashes natively and reads the world
    // position through its owned core. `getSize` stays a lent buffer at a real virtual slot.
    // Branches: no widget, entered / left / other actions, each category and header button,
    // a numbered result row (parent chain of zero or one object), the base-state fall-through
    // and a callee unwinding at each external call.
    #[test]
    fn stats_on_widget_action_boundary() {
        run_folded(0x001c_3668, stats_on_widget_action_a, 200);
    }
    // The first match's id is the stale-stack read of the old body: the fixture always plants a
    // (mode, key) pair that has table rows (the key through `FORCED_KEY`), so that path is off.
    // Branches: a missing event list / course list, each mode 0..2 with its keys (one to
    // nine rows) and a callee unwinding at each call. Not reached: a first id outside 0..29
    // (the table has none).
    boundary_test!(
        stats_fill_course_list_boundary,
        0x001c_49c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_fill_course_list_a,
        96
    );
    boundary_test!(
        stats_update_scroll_bar_boundary,
        0x001c_3d68,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_update_scroll_bar_a,
        72
    );
    boundary_test!(
        stats_select_category_boundary,
        0x001c_3ee8,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_select_category_a,
        96
    );
    boundary_test!(
        stats_set_event_course_visible_boundary,
        0x001c_4538,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_set_event_course_visible_a,
        48
    );
    boundary_test!(
        stats_fill_event_list_boundary,
        0x001c_47a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_fill_event_list_a,
        64
    );
    boundary_test!(
        stats_reset_results_page_boundary,
        0x001c_4b78,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_reset_results_page_a,
        48,
        result
    );
    boundary_test!(
        stats_on_widget_notify_boundary,
        0x001c_4b98,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_on_widget_notify_a,
        48,
        result
    );
    boundary_test!(
        stats_post_input_boundary,
        0x001c_4bd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_post_input_a,
        64
    );
    boundary_test!(
        stats_v31_boundary,
        0x001c_4cd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_v31_a,
        48,
        result
    );
    boundary_test!(
        stats_focus_next_column_boundary,
        0x001c_4d28,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_focus_next_column_a,
        64
    );
    boundary_test!(
        stats_focus_prev_column_boundary,
        0x001c_4e40,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_focus_prev_column_a,
        64
    );
    boundary_test!(
        stats_format_time_boundary,
        0x001c_4f58,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_format_time_a,
        64
    );
}
