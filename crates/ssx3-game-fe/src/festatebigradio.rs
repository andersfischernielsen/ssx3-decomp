//! Big Radio's live panels and rule records, with owned labels and lookup results.
//!
//! `TYPED` installs the typed bodies, `Init` and `OnNetMessage` among them (their argument lanes
//! are audited by the orchestrator, not held here).

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const VTABLE: u32 = 8;
const STATE_KIND: u32 = 0x0c;
const ENGINE: u32 = 0x10;
const FLAGS: u32 = 0x1c;
const SCREENS: u32 = 0x24;
const SCREEN: u32 = 0x40;
const POPUP: u32 = 0x6a0;
const PANELS: u32 = 0x6d0;
const PANEL_BYTES: u32 = 0x34;
const PANEL_TEXT: u32 = 4;
const PANEL_ITEMS: u32 = 8;
const PANEL_CONFIRMED: u32 = 0x28;
const RULES: u32 = 0x738;
const OBJECT_ATTRIBUTES: u32 = 0x14;
const OBJECT_PANEL: u32 = 0x18;
const OBJECT_HASH: u32 = 0x38;
const MENU_FLAGS: u32 = 0x90;
const MENU_SELECTION: u32 = 0x95;
const LIST_ENTRIES: u32 = 0x98;
const LIST_ENTRY_VALUE: u32 = 0x0c;
const LIST_ENTRY_BYTES: u32 = 0x14;
const LIST_COUNT: u32 = 0x318;
const SCREEN_OWNER: u32 = 0xd0;
const ENGINE_INPUT: u32 = 0x0c;
const ENGINE_STATES: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const POPUP_STATUS: u32 = 0x2b8;
const POPUP_OPTIONS: u32 = 0xbc;
const OPTION_COUNT: u32 = 0;
const OPTION_MODE: u32 = 4;
const OPTION_TITLE: u32 = 8;
const POPUP_EVENT: u32 = 0x150;
const POPUP_ENABLED: u32 = 0x168;
const MESSAGE_PANEL: u32 = 8;
const MESSAGE_INDEX: u32 = 0x0c;
const MESSAGE_VALUE: u32 = 0x10;
const ONLINE_GP: i32 = -0x1680;
const SETUP_GP: i32 = 0x2dc;
const LOBBY_GP: i32 = -0xc8;
const EVENT_KIND: u32 = 0x0053_5c12;
const RULE_RECORDS: u32 = 0x0053_08b8;
const RULE_RECORD_BYTES: u32 = 12;

const BE_INTERFACE: u32 = 0x0014_dd58;
const NET_ACTIVATE: u32 = 0x001a_87d0;
const SET_VISIBLE: u32 = 0x0019_2740;
const UPDATE_COLORS: u32 = 0x0019_27b0;
const FIND_ROW: u32 = 0x0019_2918;
const SET_MASK: u32 = 0x0019_2968;
const HIDE_ROWS: u32 = 0x0019_2970;
const FIND_FRAME: u32 = 0x0039_c778;
const GET_SELECTED_VALUE: u32 = 0x0039_a738;
const SET_SELECTION: u32 = 0x0039_a7a8;
const ADD_ASCII: u32 = 0x0039_a3f8;
const SELECT_MENU: u32 = 0x0039_b960;
const PUSH_POPUP: u32 = 0x0039_f290;
const TOP_STATE: u32 = 0x0039_fae8;
const REBUILD_POPUP: u32 = 0x001c_5dd8;
const NET_CTOR: u32 = 0x001a_8500;
const NET_EVENT: u32 = 0x001a_8b88;
const NET_CHILD: u32 = 0x001a_97b8;
const NET_CANCEL: u32 = 0x001a_94d8;
const NET_DEFAULT: u32 = 0x001a_8e40;
const NET_ESCALATE: u32 = 0x001a_b288;
const NET_REPLACE: u32 = 0x001a_8a40;
const GET_POPUP: u32 = 0x001a_9c50;
const POPUP_CTOR: u32 = 0x001d_9d48;
const LOBBY_CTOR: u32 = 0x001b_1f88;
const LOBBY_CHECK: u32 = 0x0025_da90;
const SEND_QUIT: u32 = 0x0026_5768;
const SEND_CONFIRM: u32 = 0x0026_5688;
const SEND_RESET: u32 = 0x0026_5700;
const SEND_SELECTION: u32 = 0x0026_5458;
const SEND_VALUE: u32 = 0x0026_5568;
const PLAYER_PROFILE: u32 = 0x0014_6e98;
const PLAYER_CONTROLLER: u32 = 0x0014_7318;
const PROFILE_NAME: u32 = 0x0014_ee58;
const SET_OPTION: u32 = 0x001c_57c0;
const UI_STATE_RENDER: u32 = 0x0039_e6b8;
const SET_POPUP_COUNT: u32 = 0x001d_a528;
const SET_POPUP_TEXT: u32 = 0x001d_a530;
const SET_POPUP_ACTION: u32 = 0x001d_a510;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn pointer(object: u64, offset: u32) -> u64 {
    sx(field(object, offset))
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

fn online(c: &mut Cpu) -> bool {
    c.lw(global(c, ONLINE_GP)) == 1
}

fn setup(c: &mut Cpu) -> u64 {
    c.lw(global(c, SETUP_GP))
}

fn panel(this: u64, index: u32) -> u64 {
    pointer(this, PANELS.wrapping_add(index.wrapping_mul(PANEL_BYTES)))
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for index in 0..arguments.len().max(4) {
        c.g[A0 + index][0] = arguments.get(index).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, table_offset: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, table_offset)) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

fn vcall(c: &mut Cpu, object: u64, slot: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    let (this, target) = virtual_target(c, object, VTABLE, slot);
    let mut args = [0; 8];
    args[0] = this;
    args[1..1 + arguments.len()].copy_from_slice(arguments);
    call(c, target, &args[..1 + arguments.len()])
}

fn hash(c: &mut Cpu, name: u32) -> u64 {
    sx(crate::ui_boundaries::str_hash(c, name))
}

fn find_named(c: &mut Cpu, this: u64, name: u32) -> u64 {
    let hash = hash(c, name);
    let screen = c.lw(field(this, SCREEN)) as u32;
    crate::widget_support::ui_screen_find_object(c, screen, hash)
}

fn play_label_hash(c: &mut Cpu, this: u64, hash: u64) -> Flow {
    let screen = c.lw(field(this, SCREEN));
    let frame = call(c, FIND_FRAME, &[screen, hash])?;
    // The sentinel comparison precedes the caller's u16 truncation.
    if frame != 0xffff {
        let screen = c.lw(field(this, SCREEN));
        crate::ui_boundaries::ui_screen_start_thread(c, screen, frame as u16, 1)?;
    }
    Ok(())
}

fn play_label(c: &mut Cpu, this: u64, label: u32) -> Flow {
    let hash = hash(c, label);
    play_label_hash(c, this, hash)
}

fn get_interface(c: &mut Cpu, kind: u64) -> Result<u64, Unwound> {
    let backend = crate::profile_support::be_library_get_instance(c)?;
    // Its installed owner is in ssx3-game, not a dependency of this crate.
    // Its concrete pre/race/post getters do not consume incoming a2/a3.
    call(c, BE_INTERFACE, &[backend, kind])
}

// Inline the old read-only producer rather than give a guest pointer to a Rust local.
// The old producer writes its out-byte only on success.
fn entry_index(c: &mut Cpu, list: u64, value: u64) -> Option<u8> {
    let mut index = 0u32;
    if c.lbu(field(list, LIST_COUNT)) != 0 {
        loop {
            let entry = field(
                list,
                LIST_ENTRIES + LIST_ENTRY_VALUE + index.wrapping_mul(LIST_ENTRY_BYTES),
            );
            if c.lw(entry) == value {
                return Some(index as u8);
            }
            index = index.wrapping_add(1);
            if i64::from(index as i32) >= c.lbu(field(list, LIST_COUNT)) as i64 {
                break;
            }
        }
    }
    None
}

pub fn on_activate(c: &mut Cpu, this: u64, previous: u64) -> Flow {
    if online(c) {
        call(c, NET_ACTIVATE, &[this, previous])?;
    } else {
        ui_state_on_activate(c, this)?;
        start_wait_anim(c, this)?;
        call(c, UPDATE_COLORS, &[panel(this, 0)])?;
        call(c, UPDATE_COLORS, &[panel(this, 1)])?;
    }
    Ok(())
}

pub fn start_wait_anim(c: &mut Cpu, this: u64) -> Flow {
    let first = c.lw(field(panel(this, 0), PANEL_CONFIRMED));
    let second = c.lw(field(panel(this, 1), PANEL_CONFIRMED));
    if first != 0 && second == 0 {
        play_label(c, this, 0x004a_1790)?;
    } else if first == 0 && second != 0 {
        play_label(c, this, 0x004a_1798)?;
    }
    Ok(())
}

pub fn on_child_event_quit(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if event == 15 {
        let setup = setup(c);
        if setup != 0 {
            call(c, SEND_QUIT, &[setup, 0xf9])?;
        }
        call(c, NET_CANCEL, &[this])?;
    } else {
        call(c, NET_CHILD, &[this, child, event])?;
    }
    Ok(())
}

pub fn net_on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u64) -> Flow {
    if widget != 0 && event == 7 {
        let allocation = ssx3_game_mem::allocate::ea_mem_alloc_named(c, 0x140, 0x100, 0)?;
        let engine = c.lw(field(this, ENGINE));
        let popup = call(c, POPUP_CTOR, &[allocation, engine, this])?;
        c.sw(field(popup, 0x50), 1);
        let (adjusted, target) = virtual_target(c, this, VTABLE, 0xc8);
        if target == 0x0019_3c00 {
            configure_popup(c, popup)?;
        } else {
            call(c, target, &[adjusted, popup])?;
        }
        let engine = c.lw(field(this, ENGINE));
        call(c, PUSH_POPUP, &[pointer(engine, ENGINE_STATES), popup])?;
    }
    Ok(())
}

fn popup_manager(c: &mut Cpu, this: u64) -> u64 {
    let screen = c.lw(field(this, SCREEN));
    let owner = c.lw(field(screen, SCREEN_OWNER));
    let engine = c.lw(field(owner, ENGINE));
    pointer(engine, ENGINE_STATES)
}

pub fn net_show_popup(c: &mut Cpu, this: u64, popup: u64) -> Flow {
    let manager = popup_manager(c, this);
    let top = call(c, TOP_STATE, &[manager])?;
    if c.lw(field(popup, POPUP_STATUS)) == 0 {
        if popup != top {
            let manager = popup_manager(c, this);
            call(c, PUSH_POPUP, &[manager, popup])?;
        }
    } else {
        let flags = c.lw(field(popup, FLAGS));
        c.sw(field(popup, FLAGS), (flags & !0x3f00) | 0x500);
        let popup = c.lw(field(this, POPUP));
        call(c, REBUILD_POPUP, &[popup])?;
    }
    Ok(())
}

pub fn online_main_menu_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call(c, NET_CTOR, &[this, engine, 0])?;
    c.sw(field(this, STATE_KIND), 0x3b);
    c.sw(field(this, VTABLE), 0x0046_ad48);
    Ok(this)
}

pub fn ui_state_on_activate(c: &mut Cpu, this: u64) -> Flow {
    let node = crate::widget_support::ui_list_first(c, field(this, SCREENS));
    if node != 0 {
        vcall(c, this, 0x68, &[pointer(node, 0x40)])?;
    }
    Ok(())
}

pub fn init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, ENGINE));
    let name = hash(c, 0x0045_fcc8);
    let screen = crate::ui_boundaries::ui_engine_create_screen(c, engine as u32, this, name, 0)?;
    c.sw(field(this, SCREEN), screen);
    if screen != 0 {
        crate::ui_boundaries::ui_screen_start_thread(c, screen, 0, 0)?;
    }
    if c.lw(field(this, FLAGS)) & 0x10 != 0 {
        call(c, SET_VISIBLE, &[panel(this, 0), 0])?;
        call(c, SET_VISIBLE, &[panel(this, 1), 0])?;
    }
    get_interface(c, 0)?;
    let kind = c.lb(EVENT_KIND) as i8;
    let count = match kind {
        0 => 6,
        1..=3 | 5 => 7,
        4 => 5,
        _ => 0,
    };
    if count != 0 {
        let offset = match kind {
            0 => -0x19e0,
            1 => -0x19d8,
            3 => -0x19d0,
            2 => -0x19c8,
            4 => -0x19c0,
            _ => -0x19b8,
        };
        let rules = global(c, offset);
        c.sw(field(this, RULES), sx(rules));
    }
    let mask = (1u64 << count) - 1;
    call(c, SET_MASK, &[panel(this, 0), mask])?;
    call(c, SET_MASK, &[panel(this, 1), mask])?;
    let screen = c.lw(field(this, SCREEN));
    call(c, HIDE_ROWS, &[panel(this, 0), screen])?;
    let screen = c.lw(field(this, SCREEN));
    call(c, HIDE_ROWS, &[panel(this, 1), screen])?;
    let suffix = c.lbu(0x004a_14f9) as u8;
    for row in 0..count {
        let name = [b'1' + row as u8, suffix];
        let hash = sx(crate::ui_boundaries::str_hash_bytes(&name));
        let screen = c.lw(field(this, SCREEN)) as u32;
        let text = crate::widget_support::ui_screen_find_object(c, screen, hash);
        if text != 0 {
            let rules = c.lw(field(this, RULES));
            let rule = c.lb(field(rules, row)) as u32;
            let label = c.lw(0x0044_1108u32.wrapping_add(rule.wrapping_mul(4))) as u32;
            let id = self::hash(c, label);
            crate::text_support::set_text_id(c, text, id)?;
        }
        for side in 0..2 {
            let rules = c.lw(field(this, RULES));
            let rule = c.lb(field(rules, row)) as i8;
            let item = c.lw(field(panel(this, side), PANEL_ITEMS + row * 4));
            match rule {
                1..=6 => {
                    for (label, value) in [(0x0045_fcd8, 0), (0x0045_dcc8, 1)] {
                        let id = self::hash(c, label);
                        crate::text_support::list_box_add_item_str_id(c, item, id, value)?;
                    }
                }
                0 | 7 => {
                    let id = self::hash(c, 0x0045_df40);
                    crate::text_support::list_box_add_item_str_id(c, item, id, 0)?;
                    let entries = if rule == 0 {
                        [
                            (0x004a_16e0, 5),
                            (0x004a_16d8, 10),
                            (0x004a_1758, 15),
                            (0x004a_1760, 20),
                        ]
                    } else {
                        [
                            (0x004a_1768, 3000),
                            (0x004a_1770, 5000),
                            (0x004a_1778, 10000),
                            (0x004a_1780, 15000),
                        ]
                    };
                    for (label, value) in entries {
                        call(c, ADD_ASCII, &[item, label, value])?;
                    }
                }
                _ => continue,
            }
            let rules = c.lw(field(this, RULES));
            let rule = c.lb(field(rules, row));
            let value = get_row_default(c, side as u64, rule);
            let index = entry_index(c, item, value).unwrap_or(0);
            call(c, SET_SELECTION, &[item, index as u64])?;
        }
    }
    let object = find_named(c, this, 0x004a_1580);
    if object != 0 {
        if online(c) {
            vcall(c, object, 0x48, &[1, object])?;
            for name in [0x0045_fce8, 0x0045_fcf8] {
                let object = find_named(c, this, name);
                if object != 0 {
                    vcall(c, object, 0x48, &[0, object])?;
                }
            }
        } else {
            vcall(c, object, 0x48, &[0, object])?;
        }
    }
    if online(c) {
        for name in [0x004a_1588, 0x0045_fd08] {
            let object = find_named(c, this, name);
            if object != 0 {
                vcall(c, object, 0x48, &[0, object])?;
            }
        }
    }
    Ok(())
}

pub fn render(c: &mut Cpu, this: u64) -> Flow {
    // By its slot, where the host adds the wide menu layout.
    call(c, UI_STATE_RENDER, &[this]).map(|_| ())
}

pub fn update(c: &mut Cpu, this: u64) -> Flow {
    let count = if online(c) { 1 } else { 2 };
    let engine = c.lw(field(this, ENGINE));
    let input = c.lw(field(engine, ENGINE_INPUT));
    let interface = get_interface(c, 1)?;
    for index in 0..count {
        let side = if online(c) { 0 } else { index };
        let controller = call(c, PLAYER_CONTROLLER, &[interface, side as u64])? as u8;
        // The input setter's target is also placed in a2 by the real call site.
        let (adjusted, target) = virtual_target(c, input, VTABLE, 0x160);
        call(c, target, &[adjusted, controller as u64, target as u64])?;
        if vcall(c, input, 0x140, &[])? != 0 && c.lw(field(panel(this, side), PANEL_CONFIRMED)) == 0
        {
            let menu = c.lw(panel(this, side) as u32);
            let (adjusted, target) = virtual_target(c, menu, VTABLE, 0x78);
            if target == 0x0039_b000 {
                let listener = sx(global(c, 0x2968));
                crate::input_tree_support::ui_menu_handle_input(c, adjusted, input, listener)?;
            } else {
                call(c, target, &[adjusted, input, menu])?;
            }
        } else if vcall(c, input, 0x30, &[])? != 0
            && c.lw(field(panel(this, side), PANEL_CONFIRMED)) != 0
        {
            let mut label = [
                c.lbu(0x004a_1788) as u8,
                c.lbu(0x004a_1789) as u8,
                c.lbu(0x004a_178a) as u8,
            ];
            let current = panel(this, side);
            call(c, SET_VISIBLE, &[current, 0])?;
            let screen = c.lw(field(this, SCREEN));
            call(c, HIDE_ROWS, &[current, screen])?;
            if side != 0 {
                label[0] = b'2';
            }
            let menu = c.lw(panel(this, side) as u32);
            call(c, SELECT_MENU, &[menu, 0])?;
            let hash = sx(crate::ui_boundaries::str_hash_bytes(&label));
            play_label_hash(c, this, hash)?;
            if online(c) {
                let setup = setup(c);
                call(c, SEND_RESET, &[setup])?;
            }
        }
    }
    Ok(())
}

pub fn on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let names = [
        0x004a_17a0,
        0x004a_17a8,
        0x0045_fd38,
        0x0045_fd48,
        0x0045_fd58,
        0x0045_fd68,
        0x0045_fd78,
        0x0045_fd88,
    ];
    for (index, name) in names.into_iter().enumerate() {
        // Unlike the grid loop, these comparisons load the hash before hashing.
        let widget_hash = c.lw(field(widget, OBJECT_HASH));
        let expected = hash(c, name);
        if widget_hash != expected {
            continue;
        }
        match index {
            0 | 1 => {
                let current = panel(this, index as u32);
                c.sw(current as u32, 0);
                vcall(c, widget, 0x38, &[1])?;
                c.sw(current as u32, widget);
                let attributes = c.lw(field(widget, OBJECT_ATTRIBUTES));
                let flags = c.lw(field(widget, MENU_FLAGS));
                c.sw(field(widget, OBJECT_ATTRIBUTES), attributes | 1);
                c.sw(field(widget, MENU_FLAGS), flags | 1);
            }
            2..=5 => {
                let players = get_interface(c, 1)?;
                let profiles = get_interface(c, 2)?;
                let side = u64::from(index >= 4);
                let profile = call(c, PLAYER_PROFILE, &[players, side])?;
                let name = call(c, PROFILE_NAME, &[profiles, profile])?;
                crate::text_support::set_string(c, widget, name)?;
            }
            6 | 7 => {
                c.sw(field(panel(this, (index - 6) as u32), PANEL_TEXT), widget);
            }
            _ => unreachable!(),
        }
        return Ok(());
    }
    for side in 0..2 {
        for row in 0..8 {
            let name = [b'1' + side as u8, b'1' + row as u8];
            let expected = sx(crate::ui_boundaries::str_hash_bytes(&name));
            if c.lw(field(widget, OBJECT_HASH)) == expected {
                c.sw(field(panel(this, side), PANEL_ITEMS + row * 4), widget);
                c.sw(field(widget, OBJECT_PANEL), side as u64);
                let attributes = c.lw(field(widget, OBJECT_ATTRIBUTES));
                // Cache the table before the attribute store: the fields may alias.
                let table = c.lw(field(widget, VTABLE)) as u32;
                c.sw(field(widget, OBJECT_ATTRIBUTES), attributes & !1);
                let delta = c.lh(table.wrapping_add(0xc0));
                let target = c.lw(table.wrapping_add(0xc4)) as u32;
                let adjusted = sx((widget as u32).wrapping_add(delta as u32));
                call(c, target, &[adjusted, 1])?;
            }
        }
    }
    Ok(())
}

fn next_state(c: &mut Cpu, this: u64, widget: u64, slot: u32) -> Flow {
    let engine = c.lw(field(this, ENGINE));
    let side = c.lw(field(widget, OBJECT_PANEL));
    let custom = c.lw(engine as u32);
    let (adjusted, target) = virtual_target(c, custom, CUSTOM_VTABLE, slot);
    let next = if target == 0x001a_16c0 {
        let globals = c.g[GP][0] as u32;
        crate::fereal_custom::feui_custom_v05(c, adjusted as u32, this as u32, side, globals)?
    } else {
        call(c, target, &[adjusted, this, side, custom])?
    };
    if next != 0 {
        let engine = c.lw(field(this, ENGINE));
        crate::ui_boundaries::ui_state_mgr_switch_state(c, pointer(engine, ENGINE_STATES), next)?;
    }
    Ok(())
}

pub fn on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u64) -> Flow {
    if sx((event as u32).wrapping_sub(1)) >= 9 {
        return Ok(());
    }
    match event as u32 {
        5 => {
            for side in 0..2 {
                let current = panel(this, side);
                if call(c, FIND_ROW, &[current, widget])? != u64::MAX {
                    if online(c) && side == 0 {
                        let setup = setup(c);
                        call(c, SEND_CONFIRM, &[setup])?;
                    }
                    call(c, SET_VISIBLE, &[current, 1])?;
                    start_wait_anim(c, this)?;
                    break;
                }
            }
            if !online(c)
                && c.lw(field(panel(this, 0), PANEL_CONFIRMED)) != 0
                && c.lw(field(panel(this, 1), PANEL_CONFIRMED)) != 0
            {
                next_state(c, this, widget, 0x20)?;
            }
        }
        6 => {
            if online(c) {
                let popup = call(c, GET_POPUP, &[this])?;
                let options = pointer(popup, POPUP_OPTIONS);
                c.sw(field(options, OPTION_COUNT), 2);
                let title = hash(c, 0x0045_fd98);
                c.sw(field(options, OPTION_MODE), 3);
                c.sw(field(options, OPTION_TITLE), title);
                let yes = hash(c, 0x0045_dcc8);
                call(c, SET_OPTION, &[options, 0, yes])?;
                let no = hash(c, 0x0045_fcd8);
                call(c, SET_OPTION, &[options, 1, no])?;
                c.sw(field(popup, POPUP_EVENT), 0x838);
                c.sw(field(popup, POPUP_ENABLED), 1);
                net_show_popup(c, this, popup)?;
            } else {
                next_state(c, this, widget, 0x28)?;
                for offset in 0..0x20 {
                    c.sb(RULE_RECORDS + offset, 0);
                }
            }
        }
        1 | 2 => {
            let side = c.lw(field(widget, OBJECT_PANEL)) as u32;
            call(c, UPDATE_COLORS, &[panel(this, side)])?;
        }
        7 => {
            if online(c) {
                // The jump-table dispatch left a2 (the incoming event) intact.
                net_on_widget_action(c, this, widget, event)?;
            }
        }
        9 => {
            if online(c) {
                let setup = setup(c);
                let slot = call(c, FIND_ROW, &[panel(this, 0), widget])?;
                let value = call(c, GET_SELECTED_VALUE, &[widget])?;
                call(c, SEND_VALUE, &[setup, slot, value])?;
            } else {
                let side = c.lw(field(widget, OBJECT_PANEL));
                let slot = call(c, FIND_ROW, &[panel(this, side as u32), widget])?;
                let rules = c.lw(field(this, RULES));
                let rule = c.lb(field(rules, slot as u32));
                if rule != u64::MAX {
                    let value = call(c, GET_SELECTED_VALUE, &[widget])?;
                    dispatch_row_action(c, side, rule, value);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn configure_popup(c: &mut Cpu, popup: u64) -> Flow {
    call(c, SET_POPUP_COUNT, &[popup, 4])?;
    let title = hash(c, 0x0045_fde8);
    c.sw(field(popup, 0x54), title);
    for (index, name) in [0x0045_fe00, 0x0045_fe20].into_iter().enumerate() {
        let id = hash(c, name);
        call(c, SET_POPUP_TEXT, &[popup, index as u64, id])?;
    }
    for (index, (name, action)) in [
        (0x0045_fe40, 4),
        (0x0045_fe60, 3),
        (0x0045_fe80, 0),
        (0x0045_fe98, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let id = hash(c, name);
        call(c, SET_POPUP_ACTION, &[popup, index as u64, id, action])?;
    }
    Ok(())
}

pub fn on_widget_notify(c: &mut Cpu, this: u64, control: u64, event: u64) -> Result<u64, Unwound> {
    let first = c.lw(panel(this, 0) as u32) == control;
    let current = if first {
        panel(this, 0)
    } else if c.lw(panel(this, 1) as u32) == control {
        panel(this, 1)
    } else {
        0
    };
    if sx((event as u32).wrapping_sub(5)) >= 5 {
        return Ok(0x101);
    }
    match event as u32 {
        8 | 9 => Ok(0x100),
        5 => {
            if online(c) && first {
                let selection = c.lbu(field(control, MENU_SELECTION));
                let setup = setup(c);
                call(c, SEND_SELECTION, &[setup, selection])?;
            }
            call(c, UPDATE_COLORS, &[current])?;
            Ok(0x101)
        }
        6 => {
            let ready = c.lw(field(panel(this, 0), PANEL_CONFIRMED)) != 0
                && c.lw(field(panel(this, 1), PANEL_CONFIRMED)) != 0;
            Ok(if ready { 0x101 } else { 1 })
        }
        7 => Ok(if online(c) { 0 } else { 0x101 }),
        _ => Ok(0x101),
    }
}

fn rule_field(player: u64, kind: u64) -> Option<(u32, Option<u32>)> {
    if kind >= 8 {
        return None;
    }
    let other = u32::from(player == 0);
    let side = if matches!(kind, 0..=2 | 7) {
        other
    } else {
        player as u32
    };
    let record = RULE_RECORDS.wrapping_add(side.wrapping_mul(RULE_RECORD_BYTES));
    match kind {
        0 => Some((record.wrapping_add(8), None)),
        7 => Some((record.wrapping_add(4), None)),
        _ => Some((record, Some([0, 3, 0, 4, 5, 1, 2][kind as usize]))),
    }
}

pub fn dispatch_row_action(c: &mut Cpu, player: u64, kind: u64, value: u64) {
    if let Some((address, bit)) = rule_field(player, kind) {
        if let Some(bit) = bit {
            let previous = c.lw(address);
            c.sw(address, (previous & !(1 << bit)) | ((value & 1) << bit));
        } else {
            c.sw(address, value);
        }
    }
}

pub fn get_row_default(c: &mut Cpu, player: u64, kind: u64) -> u64 {
    match rule_field(player, kind) {
        Some((address, Some(bit))) => (c.lw(address) >> bit) & 1,
        Some((address, None)) => c.lw(address),
        None => u64::MAX,
    }
}

pub fn net_event(c: &mut Cpu, this: u64, event: u64, payload: u64) -> Result<u64, Unwound> {
    if online(c) {
        call(c, NET_EVENT, &[this, event, payload])
    } else {
        Ok(0)
    }
}

pub fn on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if online(c) {
        if c.lw(field(child, OBJECT_PANEL)) == 0x838 {
            on_child_event_quit(c, this, child, event)?;
        } else {
            call(c, NET_CHILD, &[this, child, event])?;
        }
    }
    Ok(())
}

pub fn on_net_message(c: &mut Cpu, this: u64, message: u64, data: u64) -> Result<u64, Unwound> {
    let bounded = sx((message as u32).wrapping_sub(0xee)) < 0x26;
    match if bounded { message as u32 } else { 0 } {
        251 => {
            let side = c.lw(field(data, MESSAGE_PANEL)) as u32;
            let index = c.lbu(field(data, MESSAGE_INDEX));
            let menu = c.lw(panel(this, side) as u32);
            call(c, SELECT_MENU, &[menu, index])?;
        }
        252 => {
            let side = c.lw(field(data, MESSAGE_PANEL)) as u32;
            let index = c.lw(field(data, MESSAGE_INDEX)) as u32;
            let value = c.lw(field(data, MESSAGE_VALUE));
            let item = c.lw(field(
                panel(this, side),
                PANEL_ITEMS + index.wrapping_mul(4),
            ));
            if let Some(index) = entry_index(c, item, value) {
                call(c, SET_SELECTION, &[item, index as u64])?;
                let side = c.lw(field(data, MESSAGE_PANEL)) as u32;
                let slot = call(c, FIND_ROW, &[panel(this, side), item])?;
                let rules = c.lw(field(this, RULES));
                let kind = c.lb(field(rules, slot as u32));
                if kind != u64::MAX {
                    let side = c.lw(field(data, MESSAGE_PANEL));
                    let value = call(c, GET_SELECTED_VALUE, &[item])?;
                    dispatch_row_action(c, side, kind, value);
                }
            }
        }
        253 => {
            let side = c.lw(field(data, MESSAGE_PANEL)) as u32;
            call(c, SET_VISIBLE, &[panel(this, side), 1])?;
            start_wait_anim(c, this)?;
        }
        238 | 241 | 248 | 250 | 274 | 275 => {
            call(c, NET_ESCALATE, &[this, message])?;
        }
        268 => {
            let lobby = c.lw(global(c, LOBBY_GP));
            let in_lobby = call(c, LOBBY_CHECK, &[lobby])? != 0;
            let allocation = ssx3_game_mem::allocate::ea_mem_alloc_named(
                c,
                if in_lobby { 0x73c } else { 0x6d0 },
                0,
                0,
            )?;
            let engine = c.lw(field(this, ENGINE));
            let next = if in_lobby {
                call(c, LOBBY_CTOR, &[allocation, engine])?
            } else {
                online_main_menu_ctor(c, allocation, engine)?
            };
            call(c, NET_REPLACE, &[this, next])?;
        }
        254 => {
            let side = c.lw(field(data, MESSAGE_PANEL)) as u32;
            call(c, SET_VISIBLE, &[panel(this, side), 0])?;
            let side = c.lw(field(data, MESSAGE_PANEL)) as u32;
            let screen = c.lw(field(this, SCREEN));
            call(c, HIDE_ROWS, &[panel(this, side), screen])?;
            let side = c.lw(field(data, MESSAGE_PANEL)) as u32;
            let menu = c.lw(panel(this, side) as u32);
            call(c, SELECT_MENU, &[menu, 0])?;
            let side = c.lw(field(data, MESSAGE_PANEL));
            play_label(c, this, if side == 0 { 0x004a_1788 } else { 0x004a_17b0 })?;
        }
        _ => return call(c, NET_DEFAULT, &[this, message, data]),
    }
    Ok(0)
}

pub fn transition_in() -> u64 {
    0
}

macro_rules! adapter {
    ($name:ident, $body:ident, $count:expr, |$c:ident, $a:ident| $expression:expr) => {
        pub fn $name(c: &mut Cpu) {
            let args: [u64; $count] = std::array::from_fn(|i| abi::arg64(c, i));
            let ra = c.g[RA][0];
            let result = {
                let ($c, $a) = (&mut *c, args);
                $expression
            };
            if let Ok(result) = result {
                if let Some(result) = result {
                    c.g[V0][0] = result;
                }
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

adapter!(on_activate_adapter, on_activate, 2, |c, a| on_activate(
    c, a[0], a[1]
)
.map(|()| None));
adapter!(start_wait_anim_adapter, start_wait_anim, 1, |c, a| {
    start_wait_anim(c, a[0]).map(|()| None)
});
adapter!(
    on_child_event_quit_adapter,
    on_child_event_quit,
    3,
    |c, a| on_child_event_quit(c, a[0], a[1], a[2]).map(|()| None)
);
adapter!(
    net_on_widget_action_adapter,
    net_on_widget_action,
    3,
    |c, a| net_on_widget_action(c, a[0], a[1], a[2]).map(|()| None)
);
adapter!(net_show_popup_adapter, net_show_popup, 2, |c, a| {
    net_show_popup(c, a[0], a[1]).map(|()| None)
});
adapter!(
    online_main_menu_ctor_adapter,
    online_main_menu_ctor,
    2,
    |c, a| online_main_menu_ctor(c, a[0], a[1]).map(Some)
);
adapter!(
    ui_state_on_activate_adapter,
    ui_state_on_activate,
    1,
    |c, a| ui_state_on_activate(c, a[0]).map(|()| None)
);
adapter!(init_adapter, init, 1, |c, a| init(c, a[0]).map(|()| None));
adapter!(render_adapter, render, 1, |c, a| render(c, a[0])
    .map(|()| None));
adapter!(update_adapter, update, 1, |c, a| update(c, a[0])
    .map(|()| None));
adapter!(on_widget_created_adapter, on_widget_created, 2, |c, a| {
    on_widget_created(c, a[0], a[1]).map(|()| None)
});
adapter!(on_widget_action_adapter, on_widget_action, 3, |c, a| {
    on_widget_action(c, a[0], a[1], a[2]).map(|()| None)
});
adapter!(configure_popup_adapter, configure_popup, 2, |c, a| {
    configure_popup(c, a[1]).map(|()| None)
});
adapter!(on_widget_notify_adapter, on_widget_notify, 3, |c, a| {
    on_widget_notify(c, a[0], a[1], a[2]).map(Some)
});
adapter!(net_event_adapter, net_event, 3, |c, a| net_event(
    c, a[0], a[1], a[2]
)
.map(Some));
adapter!(on_child_event_adapter, on_child_event, 3, |c, a| {
    on_child_event(c, a[0], a[1], a[2]).map(|()| None)
});
adapter!(on_net_message_adapter, on_net_message, 3, |c, a| {
    on_net_message(c, a[0], a[1], a[2]).map(Some)
});

pub fn dispatch_row_action_adapter(c: &mut Cpu) {
    let (player, kind, value) = (abi::arg64(c, 1), abi::arg64(c, 2), abi::arg64(c, 3));
    dispatch_row_action(c, player, kind, value);
    abi::ret(c);
}

pub fn get_row_default_adapter(c: &mut Cpu) {
    let (player, kind) = (abi::arg64(c, 1), abi::arg64(c, 2));
    c.g[V0][0] = get_row_default(c, player, kind);
    abi::ret(c);
}

pub fn transition_in_adapter(c: &mut Cpu) {
    c.g[V0][0] = transition_in();
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0019_2d80, init_adapter, "cFEStateBraggingRights_Init"),
    (
        0x0019_41b0,
        on_net_message_adapter,
        "cFEStateBraggingRights_v31",
    ),
    (
        0x0019_4080,
        start_wait_anim_adapter,
        "cFEStateBraggingRights_StartWaitAnim",
    ),
    (0x0019_3318, render_adapter, "cFEStateBraggingRights_Render"),
    (
        0x0019_3c00,
        configure_popup_adapter,
        "cFEStateBraggingRights_v25",
    ),
    (
        0x0019_3de0,
        dispatch_row_action_adapter,
        "cFEStateBraggingRights_DispatchRowAction",
    ),
    (
        0x0019_3f38,
        get_row_default_adapter,
        "cFEStateBraggingRights_GetRowDefault",
    ),
    (
        0x0019_3310,
        transition_in_adapter,
        "cFEStateBraggingRights_TransitionIn",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const DATA: u32 = 0x0100_0000;
    const GATE: u32 = DATA + 0xf000;
    const MAGIC: u32 = 0x4e31_3402;
    const BASE: u32 = DATA + 0x10000;
    const SELF: u32 = BASE;
    const WIDGET: u32 = BASE + 0x1000;
    const MENU0: u32 = BASE + 0x2000;
    const MENU1: u32 = BASE + 0x2400;
    const UI: u32 = BASE + 0x3000;
    const UI2: u32 = BASE + 0x3400;
    const SCR: u32 = BASE + 0x4000;
    const SCR2: u32 = BASE + 0x4400;
    const OBJECT_DATA: u32 = BASE + 0x4800;
    const OBJECT_ARRAY: u32 = BASE + 0x4900;
    const BANK: u32 = BASE + 0x4a00;
    const CUSTOM: u32 = BASE + 0x5000;
    const OWNER: u32 = BASE + 0x5200;
    const INPUT: u32 = BASE + 0x5400;
    const BACKEND: u32 = BASE + 0x5800;
    const INTERFACE: u32 = BASE + 0x5900;
    const POP: u32 = BASE + 0x6000;
    const MESSAGE: u32 = BASE + 0x6800;
    const RULE_LIST: u32 = BASE + 0x6a00;
    const NAME: u32 = BASE + 0x7000;
    const ITEMS: u32 = BASE + 0x8000;
    const STATE_TABLE: u32 = BASE + 0xd000;
    const INPUT_TABLE: u32 = BASE + 0xd200;
    const MENU_TABLE: u32 = BASE + 0xd400;
    const TEXT: u32 = BASE + 0xd800;
    const ALLOCATION: u32 = BASE + 0x10000;
    const CONTROL: u32 = BASE + 0x14000;
    const COUNT: u32 = CONTROL;
    const SEED: u32 = CONTROL + 4;
    const UNWIND_AT: u32 = CONTROL + 8;
    const FRAME: u32 = CONTROL + 0x10;
    const TOP: u32 = CONTROL + 0x18;
    const RESULT: u32 = CONTROL + 0x20;
    const ALLOC_NEXT: u32 = CONTROL + 0x28;
    const MODE: u32 = CONTROL + 0x30;
    const FIND_RESULT: u32 = CONTROL + 0x38;
    const NEXT_RESULT: u32 = CONTROL + 0x40;
    const CONFIRM_RESULT: u32 = CONTROL + 0x48;
    const CANCEL_RESULT: u32 = CONTROL + 0x50;
    const WIDGET_NAME: u32 = CONTROL + 0x58;
    const JOURNAL: u32 = BASE + 0x18000;
    const HOST_RENDER: u32 = BASE + 0x17000;
    const HOST_RENDER_MAGIC: u32 = 0x4c41_594f;
    const MUTATE: u32 = 1;
    const ALLOCATE_NULL: u32 = 2;
    const REAL_FIND_ROW: u32 = 4;
    const INITIALIZING: u32 = 8;
    const HASH: u32 = 0x0031_7670;
    const MEM_ALLOC: u32 = 0x0031_9a90;
    const LOCK: u32 = 0x003e_5700;
    const UNLOCK: u32 = 0x003e_5760;
    const LIST_FIRST: u32 = 0x0039_7840;
    const CREATE_SCREEN: u32 = 0x0039_7cc0;
    const PLAY_FRAME: u32 = 0x0039_c870;
    const FIND_OBJECT: u32 = 0x0039_d860;
    const ALLOC: u32 = 0x0031_7d70;
    const FIND_ITEM: u32 = 0x0039_a768;
    const ADD_ID: u32 = 0x0039_a568;
    const SET_ID: u32 = 0x003a_1000;
    const SET_STRING: u32 = 0x003a_0c50;
    const BE_GET: u32 = 0x0014_dc80;
    const INPUT_SET: u32 = 0x0018_0478;
    const INPUT_CONFIRM: u32 = 0x0018_0300;
    const INPUT_CANCEL: u32 = 0x0017_fee0;
    const MENU_INPUT: u32 = 0x0039_b000;
    const MENU_FOCUS: u32 = 0x0039_a928;
    const ITEM_STYLE: u32 = 0x003a_5708;
    const OBJECT_SHOW: u32 = 0x003a_4a88;
    const TEXT_DIRTY: u32 = 0x003a_4a08;
    const TEXT_STYLE: u32 = 0x003a_5e88;
    const STATE_PRE_RENDER: u32 = 0x001d_f578;
    const STATE_RENDER_BEGIN: u32 = 0x003a_5ad0;
    const CUSTOM_NEXT: u32 = 0x001a_0830;
    const CUSTOM_BACK: u32 = 0x001a_16c0;
    const EVENT_SELECT_CTOR: u32 = 0x0018_6610;

    fn wide(seed: u32, low: u32) -> u64 {
        low as u64 | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3]
    }

    fn item(side: u32, row: u32) -> u32 {
        ITEMS + (side * 8 + row) * 0x400
    }

    // The full-width journal is independent of the boundary's seven-word call log.
    // Consumed arguments are not inferred from trailing-zero call-log matching.
    fn record(c: &mut Cpu, target: u32, inputs: &[usize]) -> [u64; 8] {
        let args = std::array::from_fn(|i| c.g[A0 + i][0]);
        let n = c.bus.read32(COUNT);
        assert!(n < 800);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x48;
        c.bus.write32(at, target);
        for &input in inputs {
            c.bus.write64(at + 8 + input as u32 * 8, args[input]);
        }
        fakes::fake_call(c, target);
        for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ index as u64);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        args
    }

    fn respond(c: &mut Cpu, target: u32) {
        let inputs: &[usize] = match target {
            LOCK | UNLOCK | UPDATE_COLORS | GET_SELECTED_VALUE | GET_POPUP | LOBBY_CHECK
            | SEND_CONFIRM | SEND_RESET | REBUILD_POPUP | PLAYER_CONTROLLER | STATE_PRE_RENDER
            | STATE_RENDER_BEGIN | INPUT_CONFIRM | INPUT_CANCEL => match target {
                STATE_PRE_RENDER | STATE_RENDER_BEGIN => &[],
                PLAYER_CONTROLLER => &[0, 1],
                _ => &[0],
            },
            SET_VISIBLE | SET_MASK | HIDE_ROWS | FIND_ROW | FIND_FRAME | SELECT_MENU
            | SET_SELECTION | SEND_QUIT | SEND_SELECTION | PUSH_POPUP | NET_ACTIVATE
            | NET_REPLACE | NET_ESCALATE | LOBBY_CTOR | SET_POPUP_COUNT | MENU_FOCUS
            | INPUT_SET | MENU_INPUT | OBJECT_SHOW | TEXT_DIRTY | TEXT_STYLE | ITEM_STYLE => {
                &[0, 1]
            }
            MEM_ALLOC | SET_POPUP_ACTION => &[0, 1, 2, 3],
            NET_CTOR | POPUP_CTOR | NET_CHILD | NET_EVENT | NET_DEFAULT | SEND_VALUE
            | SET_OPTION | SET_POPUP_TEXT | ADD_ASCII | EVENT_SELECT_CTOR => &[0, 1, 2],
            BE_INTERFACE => &[1],
            TOP_STATE => &[0],
            NET_CANCEL => &[],
            PLAYER_PROFILE | PROFILE_NAME => &[0, 1],
            CUSTOM_NEXT | CUSTOM_BACK => &[0, 1, 2],
            0x0031_7e98 | 0x0041_6810 | 0x0039_c7c0 | 0x0039_c518 | 0x001d_d580 | 0x0039_77e8
            | 0x0039_ced0 | 0x0039_7718 => &[0],
            0x0039_7910 | 0x0039_78f0 | 0x0039_c688 | 0x0039_e758 => &[0, 1],
            0x0039_fb30 => &[0, 1, 2],
            _ => panic!("unclassified Big Radio fake {target:08x}"),
        };
        let a = record(c, target, inputs);
        let seed = c.bus.read32(SEED);
        let mode = c.bus.read32(MODE);
        match target {
            MEM_ALLOC => {
                let next = c.bus.read32(ALLOC_NEXT);
                let allocation = if mode & INITIALIZING != 0 && a[0] == 0xd4 {
                    SCR
                } else {
                    next
                };
                c.bus.write32(ALLOC_NEXT, next + 0x800);
                c.g[V0][0] = if mode & ALLOCATE_NULL != 0 {
                    0
                } else {
                    wide(seed, allocation)
                };
            }
            SET_VISIBLE => {
                c.bus.write32(a[0] as u32 + PANEL_CONFIRMED, a[1] as u32);
                if mode & MUTATE != 0 {
                    c.bus.write32(SELF + SCREEN, SCR2);
                    c.bus.write32(MESSAGE + MESSAGE_PANEL, 1);
                }
            }
            SET_MASK => c.bus.write32(a[0] as u32 + 0x2c, a[1] as u32),
            FIND_ROW => {
                c.g[V0][0] = if mode & REAL_FIND_ROW != 0 {
                    let mut found = u64::MAX;
                    for row in 0..8 {
                        if c.lw(field(a[0], PANEL_ITEMS + row * 4)) == a[1] {
                            found = row as u64;
                            break;
                        }
                    }
                    found
                } else {
                    c.bus.read64(FIND_RESULT)
                };
            }
            FIND_FRAME => c.g[V0][0] = c.bus.read64(FRAME),
            POPUP_CTOR => {
                c.g[V0][0] = wide(seed, POP);
                if mode & MUTATE != 0 {
                    c.bus.write32(SELF + ENGINE, UI2);
                }
            }
            NET_CTOR | LOBBY_CTOR => {
                c.g[V0][0] = a[0];
                if mode & MUTATE != 0 {
                    c.bus.write32(SELF + ENGINE, UI2);
                }
            }
            BE_INTERFACE => c.g[V0][0] = wide(seed, INTERFACE),
            GET_POPUP => c.g[V0][0] = wide(seed, POP),
            TOP_STATE => c.g[V0][0] = c.bus.read64(TOP),
            LOBBY_CHECK => c.g[V0][0] = (seed & 1) as u64,
            NET_EVENT | NET_DEFAULT => c.g[V0][0] = wide(seed, 0x8123_4000 + seed),
            CUSTOM_NEXT | CUSTOM_BACK => c.g[V0][0] = c.bus.read64(NEXT_RESULT),
            EVENT_SELECT_CTOR => c.g[V0][0] = c.bus.read64(NEXT_RESULT),
            INPUT_CONFIRM => c.g[V0][0] = c.bus.read64(CONFIRM_RESULT),
            INPUT_CANCEL => c.g[V0][0] = c.bus.read64(CANCEL_RESULT),
            PLAYER_CONTROLLER => c.g[V0][0] = wide(seed, 0x80 + a[1] as u32),
            PLAYER_PROFILE => c.g[V0][0] = wide(seed, 2 + a[1] as u32),
            PROFILE_NAME => c.g[V0][0] = wide(seed, NAME),
            GET_SELECTED_VALUE => c.g[V0][0] = wide(seed, 5),
            ADD_ASCII => {
                let count = c.lbu(field(a[0], LIST_COUNT)) as u32;
                let at = field(a[0], LIST_ENTRIES + count * LIST_ENTRY_BYTES);
                c.sw(at + LIST_ENTRY_VALUE, a[2]);
                c.sb(field(a[0], LIST_COUNT), (count + 1) as u64);
                c.g[V0][0] = count as u64;
            }
            SET_SELECTION => {
                if (a[1] & 0xff) < c.lbu(field(a[0], LIST_COUNT)) {
                    c.sb(field(a[0], LIST_COUNT + 1), a[1]);
                }
                if mode & MUTATE != 0 {
                    c.bus.write32(MESSAGE + MESSAGE_PANEL, 1);
                    c.bus.write32(SELF + RULES, RULE_LIST + 8);
                }
            }
            MENU_FOCUS => {
                if mode & MUTATE != 0 {
                    c.bus.write32(WIDGET + OBJECT_ATTRIBUTES, 0xa5a5_0004);
                    c.bus.write32(WIDGET + MENU_FLAGS, 0x8123_4400);
                }
            }
            ITEM_STYLE => {
                if mode & MUTATE != 0 {
                    let name = c.bus.read32(WIDGET_NAME);
                    c.bus.write32(WIDGET + OBJECT_HASH, name);
                }
            }
            OBJECT_SHOW => {
                if mode & MUTATE != 0 {
                    c.bus.write32(SELF + SCREEN, SCR2);
                    let gp = c.g[GP][0] as u32;
                    c.bus.write32(gp.wrapping_add(ONLINE_GP as u32), 0);
                }
            }
            SET_POPUP_COUNT => c.sw(field(a[0], 0x48), a[1]),
            SET_POPUP_TEXT => c.sw(field(a[0], 0x58 + (a[1] as u32).wrapping_mul(4)), a[2]),
            SET_POPUP_ACTION => {
                let at = (a[1] as u32).wrapping_mul(4);
                c.sw(field(a[0], 0x68 + at), a[2]);
                c.sw(field(a[0], 0x84 + at), a[3]);
            }
            SET_OPTION => c.sw(field(a[0], 0x0c + (a[1] as u32).wrapping_mul(8)), a[2]),
            0x0039_7718 => c.g[V0][0] = 1,
            0x0041_6810 => c.g[V0][0] = 600,
            0x0039_c7c0 => c.g[V0][0] = 0,
            0x0039_c688 => {
                c.bus.write32(SCR + 0x38, OBJECT_DATA);
                c.bus.write32(SCR + 0x3c, OBJECT_ARRAY);
            }
            _ => {}
        }
    }

    macro_rules! fake_slots {
        ($(($fake:ident, $previous:ident, $slot:path, $generated:path, $target:expr)),* $(,)?) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, &$previous, $generated);
                    }
                    respond(c, $target);
                }
            )*
            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $fake, &$previous);)*
            }
        };
    }

    fake_slots!(
        (
            fake_alloc,
            PREV_ALLOC,
            ee::s10::OVERRIDE_00319A90,
            ee::s10::f_00319a90__generated,
            MEM_ALLOC
        ),
        (
            fake_lock,
            PREV_LOCK,
            ee::s14::OVERRIDE_003E5700,
            ee::s14::f_003e5700__generated,
            LOCK
        ),
        (
            fake_unlock,
            PREV_UNLOCK,
            ee::s14::OVERRIDE_003E5760,
            ee::s14::f_003e5760__generated,
            UNLOCK
        ),
        (
            fake_visible,
            PREV_VISIBLE,
            ee::s02::OVERRIDE_00192740,
            ee::s02::f_00192740__generated,
            SET_VISIBLE
        ),
        (
            fake_colors,
            PREV_COLORS,
            ee::s02::OVERRIDE_001927B0,
            ee::s02::f_001927b0__generated,
            UPDATE_COLORS
        ),
        (
            fake_row,
            PREV_ROW,
            ee::s02::OVERRIDE_00192918,
            ee::s02::f_00192918__generated,
            FIND_ROW
        ),
        (
            fake_mask,
            PREV_MASK,
            ee::s02::OVERRIDE_00192968,
            ee::s02::f_00192968__generated,
            SET_MASK
        ),
        (
            fake_hide,
            PREV_HIDE,
            ee::s02::OVERRIDE_00192970,
            ee::s02::f_00192970__generated,
            HIDE_ROWS
        ),
        (
            fake_frame,
            PREV_FRAME,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            FIND_FRAME
        ),
        (
            fake_value,
            PREV_VALUE,
            ee::s13::OVERRIDE_0039A738,
            ee::s13::f_0039a738__generated,
            GET_SELECTED_VALUE
        ),
        (
            fake_select,
            PREV_SELECT,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            SET_SELECTION
        ),
        (
            fake_ascii,
            PREV_ASCII,
            ee::s13::OVERRIDE_0039A3F8,
            ee::s13::f_0039a3f8__generated,
            ADD_ASCII
        ),
        (
            fake_menu_select,
            PREV_MENU_SELECT,
            ee::s13::OVERRIDE_0039B960,
            ee::s13::f_0039b960__generated,
            SELECT_MENU
        ),
        (
            fake_push,
            PREV_PUSH,
            ee::s13::OVERRIDE_0039F290,
            ee::s13::f_0039f290__generated,
            PUSH_POPUP
        ),
        (
            fake_top,
            PREV_TOP,
            ee::s13::OVERRIDE_0039FAE8,
            ee::s13::f_0039fae8__generated,
            TOP_STATE
        ),
        (
            fake_rebuild,
            PREV_REBUILD,
            ee::s03::OVERRIDE_001C5DD8,
            ee::s03::f_001c5dd8__generated,
            REBUILD_POPUP
        ),
        (
            fake_net_ctor,
            PREV_NET_CTOR,
            ee::s03::OVERRIDE_001A8500,
            ee::s03::f_001a8500__generated,
            NET_CTOR
        ),
        (
            fake_net_activate,
            PREV_NET_ACTIVATE,
            ee::s03::OVERRIDE_001A87D0,
            ee::s03::f_001a87d0__generated,
            NET_ACTIVATE
        ),
        (
            fake_net_child,
            PREV_NET_CHILD,
            ee::s03::OVERRIDE_001A97B8,
            ee::s03::f_001a97b8__generated,
            NET_CHILD
        ),
        (
            fake_net_cancel,
            PREV_NET_CANCEL,
            ee::s03::OVERRIDE_001A94D8,
            ee::s03::f_001a94d8__generated,
            NET_CANCEL
        ),
        (
            fake_net_event,
            PREV_NET_EVENT,
            ee::s03::OVERRIDE_001A8B88,
            ee::s03::f_001a8b88__generated,
            NET_EVENT
        ),
        (
            fake_net_default,
            PREV_NET_DEFAULT,
            ee::s03::OVERRIDE_001A8E40,
            ee::s03::f_001a8e40__generated,
            NET_DEFAULT
        ),
        (
            fake_net_escalate,
            PREV_NET_ESCALATE,
            ee::s03::OVERRIDE_001AB288,
            ee::s03::f_001ab288__generated,
            NET_ESCALATE
        ),
        (
            fake_net_replace,
            PREV_NET_REPLACE,
            ee::s03::OVERRIDE_001A8A40,
            ee::s03::f_001a8a40__generated,
            NET_REPLACE
        ),
        (
            fake_get_popup,
            PREV_GET_POPUP,
            ee::s03::OVERRIDE_001A9C50,
            ee::s03::f_001a9c50__generated,
            GET_POPUP
        ),
        (
            fake_popup_ctor,
            PREV_POPUP_CTOR,
            ee::s04::OVERRIDE_001D9D48,
            ee::s04::f_001d9d48__generated,
            POPUP_CTOR
        ),
        (
            fake_lobby_ctor,
            PREV_LOBBY_CTOR,
            ee::s03::OVERRIDE_001B1F88,
            ee::s03::f_001b1f88__generated,
            LOBBY_CTOR
        ),
        (
            fake_lobby_check,
            PREV_LOBBY_CHECK,
            ee::s06::OVERRIDE_0025DA90,
            ee::s06::f_0025da90__generated,
            LOBBY_CHECK
        ),
        (
            fake_send_quit,
            PREV_SEND_QUIT,
            ee::s07::OVERRIDE_00265768,
            ee::s07::f_00265768__generated,
            SEND_QUIT
        ),
        (
            fake_send_confirm,
            PREV_SEND_CONFIRM,
            ee::s07::OVERRIDE_00265688,
            ee::s07::f_00265688__generated,
            SEND_CONFIRM
        ),
        (
            fake_send_reset,
            PREV_SEND_RESET,
            ee::s07::OVERRIDE_00265700,
            ee::s07::f_00265700__generated,
            SEND_RESET
        ),
        (
            fake_send_selection,
            PREV_SEND_SELECTION,
            ee::s07::OVERRIDE_00265458,
            ee::s07::f_00265458__generated,
            SEND_SELECTION
        ),
        (
            fake_send_value,
            PREV_SEND_VALUE,
            ee::s07::OVERRIDE_00265568,
            ee::s07::f_00265568__generated,
            SEND_VALUE
        ),
        (
            fake_be_interface,
            PREV_BE_INTERFACE,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            BE_INTERFACE
        ),
        (
            fake_profile,
            PREV_PROFILE,
            ee::s01::OVERRIDE_00146E98,
            ee::s01::f_00146e98__generated,
            PLAYER_PROFILE
        ),
        (
            fake_controller,
            PREV_CONTROLLER,
            ee::s01::OVERRIDE_00147318,
            ee::s01::f_00147318__generated,
            PLAYER_CONTROLLER
        ),
        (
            fake_name,
            PREV_NAME,
            ee::s01::OVERRIDE_0014EE58,
            ee::s01::f_0014ee58__generated,
            PROFILE_NAME
        ),
        (
            fake_option,
            PREV_OPTION,
            ee::s03::OVERRIDE_001C57C0,
            ee::s03::f_001c57c0__generated,
            SET_OPTION
        ),
        (
            fake_popup_count,
            PREV_POPUP_COUNT,
            ee::s04::OVERRIDE_001DA528,
            ee::s04::f_001da528__generated,
            SET_POPUP_COUNT
        ),
        (
            fake_popup_text,
            PREV_POPUP_TEXT,
            ee::s04::OVERRIDE_001DA530,
            ee::s04::f_001da530__generated,
            SET_POPUP_TEXT
        ),
        (
            fake_popup_action,
            PREV_POPUP_ACTION,
            ee::s04::OVERRIDE_001DA510,
            ee::s04::f_001da510__generated,
            SET_POPUP_ACTION
        ),
        (
            fake_input_set,
            PREV_INPUT_SET,
            ee::s02::OVERRIDE_00180478,
            ee::s02::f_00180478__generated,
            INPUT_SET
        ),
        (
            fake_input_confirm,
            PREV_INPUT_CONFIRM,
            ee::s02::OVERRIDE_00180300,
            ee::s02::f_00180300__generated,
            INPUT_CONFIRM
        ),
        (
            fake_input_cancel,
            PREV_INPUT_CANCEL,
            ee::s02::OVERRIDE_0017FEE0,
            ee::s02::f_0017fee0__generated,
            INPUT_CANCEL
        ),
        (
            fake_focus,
            PREV_FOCUS,
            ee::s13::OVERRIDE_0039A928,
            ee::s13::f_0039a928__generated,
            MENU_FOCUS
        ),
        (
            fake_style,
            PREV_STYLE,
            ee::s13::OVERRIDE_003A5708,
            ee::s13::f_003a5708__generated,
            ITEM_STYLE
        ),
        (
            fake_show,
            PREV_SHOW,
            ee::s13::OVERRIDE_003A4A88,
            ee::s13::f_003a4a88__generated,
            OBJECT_SHOW
        ),
        (
            fake_dirty,
            PREV_DIRTY,
            ee::s13::OVERRIDE_003A4A08,
            ee::s13::f_003a4a08__generated,
            TEXT_DIRTY
        ),
        (
            fake_text_style,
            PREV_TEXT_STYLE,
            ee::s13::OVERRIDE_003A5E88,
            ee::s13::f_003a5e88__generated,
            TEXT_STYLE
        ),
        (
            fake_pre_render,
            PREV_PRE_RENDER,
            ee::s04::OVERRIDE_001DF578,
            ee::s04::f_001df578__generated,
            STATE_PRE_RENDER
        ),
        (
            fake_render_begin,
            PREV_RENDER_BEGIN,
            ee::s13::OVERRIDE_003A5AD0,
            ee::s13::f_003a5ad0__generated,
            STATE_RENDER_BEGIN
        ),
        (
            fake_custom_next,
            PREV_CUSTOM_NEXT,
            ee::s03::OVERRIDE_001A0830,
            ee::s03::f_001a0830__generated,
            CUSTOM_NEXT
        ),
        (
            fake_event_select_ctor,
            PREV_EVENT_SELECT_CTOR,
            ee::s02::OVERRIDE_00186610,
            ee::s02::f_00186610__generated,
            EVENT_SELECT_CTOR
        ),
        (
            fake_free,
            PREV_FREE,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            fake_strlen,
            PREV_STRLEN,
            ee::s15::OVERRIDE_00416810,
            ee::s15::f_00416810__generated,
            0x0041_6810
        ),
        (
            fake_primary,
            PREV_PRIMARY,
            ee::s13::OVERRIDE_0039C7C0,
            ee::s13::f_0039c7c0__generated,
            0x0039_c7c0
        ),
        (
            fake_destroy_playback,
            PREV_DESTROY_PLAYBACK,
            ee::s13::OVERRIDE_0039C518,
            ee::s13::f_0039c518__generated,
            0x0039_c518
        ),
        (
            fake_attributes,
            PREV_ATTRIBUTES,
            ee::s04::OVERRIDE_001DD580,
            ee::s04::f_001dd580__generated,
            0x001d_d580
        ),
        (
            fake_list_ctor,
            PREV_LIST_CTOR,
            ee::s13::OVERRIDE_003977E8,
            ee::s13::f_003977e8__generated,
            0x0039_77e8
        ),
        (
            fake_object_ctor,
            PREV_OBJECT_CTOR,
            ee::s13::OVERRIDE_0039FB30,
            ee::s13::f_0039fb30__generated,
            0x0039_fb30
        ),
        (
            fake_set_data,
            PREV_SET_DATA,
            ee::s13::OVERRIDE_0039C688,
            ee::s13::f_0039c688__generated,
            0x0039_c688
        ),
        (
            fake_add_screen,
            PREV_ADD_SCREEN,
            ee::s13::OVERRIDE_0039E758,
            ee::s13::f_0039e758__generated,
            0x0039_e758
        ),
        (
            fake_create_objects,
            PREV_CREATE_OBJECTS,
            ee::s13::OVERRIDE_0039CED0,
            ee::s13::f_0039ced0__generated,
            0x0039_ced0
        ),
        (
            fake_list_back,
            PREV_LIST_BACK,
            ee::s13::OVERRIDE_00397910,
            ee::s13::f_00397910__generated,
            0x0039_7910
        ),
        (
            fake_list_front,
            PREV_LIST_FRONT,
            ee::s13::OVERRIDE_003978F0,
            ee::s13::f_003978f0__generated,
            0x0039_78f0
        ),
        (
            fake_sentinel,
            PREV_SENTINEL,
            ee::s13::OVERRIDE_00397718,
            ee::s13::f_00397718__generated,
            0x0039_7718
        ),
    );

    // The callees that run for real under the fakes: the port the slot held before (`hook`
    // fills `$previous` after the ports are installed), never the generated body, so that a
    // replay runs them too. Gate open or closed, they run the same.
    macro_rules! real_slots {
        ($(($real:ident, $previous:ident, $slot:path, $generated:path)),* $(,)?) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);
                fn $real(c: &mut Cpu) {
                    fakes::fall_back(c, &$previous, $generated);
                }
            )*
            fn install_real() {
                $(fakes::hook(addr_of_mut!($slot), $real, &$previous);)*
            }
        };
    }

    real_slots!(
        (
            real_hash_elf,
            REAL_HASH_ELF,
            ee::s10::OVERRIDE_00317618,
            ee::s10::f_00317618__generated
        ),
        (
            real_hash,
            REAL_HASH,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated
        ),
        (
            real_alloc,
            REAL_ALLOC,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated
        ),
        (
            real_be_get,
            REAL_BE_GET,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated
        ),
        (
            real_first,
            REAL_FIRST,
            ee::s13::OVERRIDE_00397840,
            ee::s13::f_00397840__generated
        ),
        (
            real_create,
            REAL_CREATE,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated
        ),
        (
            real_play,
            REAL_PLAY,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated
        ),
        (
            real_find,
            REAL_FIND,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated
        ),
        (
            real_render,
            REAL_RENDER,
            ee::s13::OVERRIDE_0039E6B8,
            ee::s13::f_0039e6b8__generated
        ),
        (
            real_set_id,
            REAL_SET_ID,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated
        ),
        (
            real_add_id,
            REAL_ADD_ID,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated
        ),
        (
            real_set_string,
            REAL_SET_STRING,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated
        ),
        (
            real_set_ascii,
            REAL_SET_ASCII,
            ee::s13::OVERRIDE_003A0C70,
            ee::s13::f_003a0c70__generated
        ),
        (
            real_activate,
            REAL_ACTIVATE,
            ee::s13::OVERRIDE_0039E4C0,
            ee::s13::f_0039e4c0__generated
        ),
        (
            real_wait,
            REAL_WAIT,
            ee::s02::OVERRIDE_00194080,
            ee::s02::f_00194080__generated
        ),
        (
            real_quit,
            REAL_QUIT,
            ee::s02::OVERRIDE_00194440,
            ee::s02::f_00194440__generated
        ),
        (
            real_popup,
            REAL_POPUP,
            ee::s03::OVERRIDE_001A9BC0,
            ee::s03::f_001a9bc0__generated
        ),
        (
            real_net_action,
            REAL_NET_ACTION,
            ee::s03::OVERRIDE_001A8918,
            ee::s03::f_001a8918__generated
        ),
        (
            real_main_ctor,
            REAL_MAIN_CTOR,
            ee::s03::OVERRIDE_001BFBB8,
            ee::s03::f_001bfbb8__generated
        ),
        (
            real_default,
            REAL_DEFAULT,
            ee::s02::OVERRIDE_00193F38,
            ee::s02::f_00193f38__generated
        ),
        (
            real_dispatch,
            REAL_DISPATCH,
            ee::s02::OVERRIDE_00193DE0,
            ee::s02::f_00193de0__generated
        ),
        (
            real_lookup,
            REAL_LOOKUP,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated
        ),
        (
            real_configure,
            REAL_CONFIGURE,
            ee::s02::OVERRIDE_00193C00,
            ee::s02::f_00193c00__generated
        ),
        (
            real_zero,
            REAL_ZERO,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated
        ),
        (
            real_memset,
            REAL_MEMSET,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated
        ),
        (
            real_switch,
            REAL_SWITCH,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated
        ),
        (
            real_menu_input,
            REAL_MENU_INPUT,
            ee::s13::OVERRIDE_0039B000,
            ee::s13::f_0039b000__generated
        ),
        (
            real_custom_back,
            REAL_CUSTOM_BACK,
            ee::s03::OVERRIDE_001A16C0,
            ee::s03::f_001a16c0__generated
        ),
    );

    // Only composed internal producers disappear. External calls and their
    // independent journals are retained, including all popup option arguments.
    fn composed(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if [
            HASH,
            0x0031_7618,
            ALLOC,
            BE_GET,
            LIST_FIRST,
            CREATE_SCREEN,
            PLAY_FRAME,
            FIND_OBJECT,
            UI_STATE_RENDER,
            ADD_ID,
            SET_ID,
            SET_STRING,
            FIND_ITEM,
            0x003a_0c70,
            0x0039_e4c0,
            0x0019_4080,
            0x0019_4440,
            0x001a_9bc0,
            0x001a_8918,
            0x001b_fbb8,
            0x0019_3f38,
            0x0019_3de0,
            0x003e_6448,
            0x0041_6210,
            0x0039_f400,
            0x0019_3c00,
            MENU_INPUT,
            CUSTOM_BACK,
        ]
        .contains(&(call[0] as u32))
        {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// Own label strings of the rule rows (`LABELS` holds one `char*` per rule).
    const LABEL_TEXT: u32 = BASE + 0x7100;

    /// The executable's data these bodies read beyond `initialize`'s tables: the state's
    /// `UIState_Render` slot (`0x70`, the base render begin), `SetVisible` of the plain object
    /// table (`0x494bd8 + 0x48`), the focus slot (`0x38`) of the list table (`0x494798`) and of
    /// the menu table (a copy of the real menu vtable 0x494928 before), the
    /// row-name template `"1"` (`0x4a14f8`: digit, then the terminator), the six event layouts'
    /// rule rows (8 bytes each from `gp - 0x19e0`; own rules 0..8, 8 a row with no items) and the
    /// rule label table (`0x441108`, own names).
    fn real_data(c: &mut Cpu, seed: u32) {
        let adjustment = [0, 4, -4][seed as usize % 3];
        crate::slot(c, STATE_TABLE, 0x70, STATE_RENDER_BEGIN, adjustment);
        crate::slot(c, 0x0049_4bd8, 0x48, OBJECT_SHOW, 0);
        crate::slot(c, 0x0049_4798, 0x38, MENU_FOCUS, 0);
        crate::slot(c, MENU_TABLE, 0x38, MENU_FOCUS, adjustment);
        difftest::put_c_str(c, 0x004a_14f8, "1");
        for layout in 0..6u32 {
            let rules = global(c, -0x19e0 + 8 * layout as i32);
            for row in 0..8u32 {
                c.bus.write8(rules + row, ((row + layout) % 9) as u8);
            }
        }
        for rule in 0..9u32 {
            let label = LABEL_TEXT + 0x10 * rule;
            difftest::put_c_str(c, label, &format!("rule{rule}"));
            c.bus.write32(0x0044_1108 + 4 * rule, label);
        }
    }

    fn initialize(c: &mut Cpu, seed: u32, entry: u32) {
        install_fakes();
        install_real();
        difftest::elf_image(c);
        c.bus.write32(GATE, MAGIC);
        for at in (BASE..DATA + 0x40000).step_by(4) {
            c.bus.write32(at, 0);
        }
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed % 11 == 10 {
                seed / 11 % 8
            } else {
                u32::MAX
            },
        );
        c.bus.write64(
            FRAME,
            [0xffff, 7, 0x1234_0000_0000_ffff, u64::MAX][seed as usize % 4],
        );
        c.bus.write32(ALLOC_NEXT, ALLOCATION);
        c.bus
            .write64(NEXT_RESULT, if seed % 3 == 0 { 0 } else { wide(seed, POP) });
        c.bus
            .write64(TOP, if seed % 3 == 0 { wide(seed, POP) } else { 0 });
        c.bus
            .write64(FIND_RESULT, [u64::MAX, 0, 3][seed as usize % 3]);
        c.bus.write64(CONFIRM_RESULT, u64::from(seed & 1 != 0));
        c.bus.write64(CANCEL_RESULT, u64::from(seed & 2 != 0));
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed.wrapping_add(1), WIDGET);
        c.g[A2][0] = 7;
        c.g[A3][0] = wide(seed.wrapping_add(2), MESSAGE);
        for (index, register) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = 0x8912_3000_0000_0000 | seed as u64 | (index as u64) << 16;
        }
        c.f[12] = 0x3f00_0000;
        c.f[13] = 0xbf00_0000;
        c.f[14] = 0x4080_0000;
        c.f[15] = 0xc080_0000;
        c.pc = entry;
        c.g[GP][0] = difftest::GAME_GP as u64;
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_add(ONLINE_GP as u32), seed % 3);
        c.bus.write32(gp.wrapping_add(SETUP_GP as u32), BACKEND);
        c.bus.write32(gp.wrapping_add(LOBBY_GP as u32), BACKEND);
        c.bus.write32(gp.wrapping_sub(0x1f04), BACKEND);
        assert_eq!(c.lw(gp.wrapping_sub(0x1f04)), BACKEND as u64);
        c.bus.write32(SELF + VTABLE, STATE_TABLE);
        c.bus.write32(SELF + ENGINE, UI);
        c.bus.write32(SELF + SCREEN, SCR);
        c.bus.write32(SELF + POPUP, POP);
        c.bus.write32(SELF + STATE_KIND, 0x14);
        let adjustment = [0, 4, -4][seed as usize % 3];
        for (table, slot, delta, target) in [
            (STATE_TABLE, 0xc8, 0, 0x0019_3c00),
            (STATE_TABLE, 0x68, adjustment, STATE_PRE_RENDER),
            (INPUT_TABLE, 0x160, adjustment, INPUT_SET),
            (INPUT_TABLE, 0x140, adjustment, INPUT_CONFIRM),
            (INPUT_TABLE, 0x30, adjustment, INPUT_CANCEL),
            (MENU_TABLE, 0x78, adjustment, MENU_INPUT),
            (0x0049_4798, 0xc0, 0, ITEM_STYLE),
            (0x0049_4588, 0x28, 0, TEXT_DIRTY),
            (0x0049_4588, 0xc0, 0, TEXT_STYLE),
            (0x0046_d810, 0x20, 0, CUSTOM_NEXT),
            (0x0046_d810, 0x28, 0, CUSTOM_BACK),
        ] {
            crate::slot(c, table, slot, target, delta);
        }
        for ui in [UI, UI2] {
            c.bus.write32(ui, CUSTOM);
            c.bus.write32(ui + 4, BANK);
            c.bus.write32(ui + ENGINE_INPUT, INPUT);
            c.bus.write32(ui + 0xd0, OWNER);
            c.bus.write32(ui + ENGINE_STATES + 4, SCR2);
        }
        c.bus.write32(SCR2 + 4, SCR2);
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, 0x0046_d810);
        c.bus.write32(CUSTOM, UI);
        c.bus.write32(OWNER + ENGINE, UI);
        c.bus.write32(UI + ENGINE, 0);
        c.bus.write32(INPUT + VTABLE, INPUT_TABLE);
        c.bus.write32(BANK + 0x0c, 0x20);
        c.bus.write32(BANK + 0x20, 1);
        let screen_hash = hash(c, 0x0045_fcc8);
        c.bus.write32(BANK + 0x24, screen_hash as u32);
        c.bus.write32(BANK + 0x28, 0x100);
        for screen in [SCR, SCR2] {
            c.bus.write32(screen + SCREEN_OWNER, OWNER);
            c.bus.write32(screen + 0x38, OBJECT_DATA);
            c.bus.write32(screen + 0x3c, OBJECT_ARRAY);
            c.bus.write32(screen + 0x40 + OBJECT_ATTRIBUTES, 0);
        }
        c.bus.write32(OBJECT_DATA, 0);
        c.bus.write32(SELF + SCREENS + 4, SCR2);
        for side in 0..2 {
            let current = panel(SELF as u64, side) as u32;
            c.bus
                .write32(current, if side == 0 { MENU0 } else { MENU1 });
            c.bus.write32(current + PANEL_CONFIRMED, (seed >> side) & 1);
            for row in 0..8 {
                let item = item(side, row);
                c.bus.write32(current + PANEL_ITEMS + row * 4, item);
                c.bus.write32(item + VTABLE, 0x0049_4798);
                c.bus.write32(item + 0x5c, SCR);
                c.bus.write32(item + OBJECT_PANEL, side);
                c.bus.write8(item + LIST_COUNT, 3);
                for index in 0..3 {
                    c.bus.write32(
                        item + LIST_ENTRIES + LIST_ENTRY_VALUE + index * LIST_ENTRY_BYTES,
                        index * 5,
                    );
                }
            }
        }
        for menu in [MENU0, MENU1] {
            c.bus.write32(menu + VTABLE, MENU_TABLE);
            c.bus.write8(menu + MENU_SELECTION, 0x80 | seed as u8);
        }
        c.bus.write32(WIDGET + VTABLE, 0x0049_4798);
        c.bus.write32(WIDGET + OBJECT_PANEL, seed & 1);
        c.bus.write8(WIDGET + MENU_SELECTION, 0x83);
        c.bus.write32(WIDGET + 0x5c, SCR);
        c.bus.write32(WIDGET + OBJECT_ATTRIBUTES, 0x8123_4567);
        c.bus.write32(WIDGET + MENU_FLAGS, 0x89ab_cdef);
        c.bus.write32(TEXT + VTABLE, 0x0049_4588);
        c.bus.write32(POP + FLAGS, 0x8123_4567);
        c.bus.write32(POP + POPUP_STATUS, seed & 1);
        c.bus.write32(MESSAGE + MESSAGE_PANEL, seed & 1);
        c.bus.write32(MESSAGE + MESSAGE_INDEX, 1);
        c.bus.write32(MESSAGE + MESSAGE_VALUE, 5);
        c.bus.write32(SELF + RULES, RULE_LIST);
        for index in 0..16 {
            c.bus.write8(RULE_LIST + index, (index % 9) as u8);
        }
        c.bus.write8(NAME, b'A');
        c.bus.write8(NAME + 1, 0);
        for index in 0..8 {
            c.bus
                .write32(RULE_RECORDS + index * 4, 0x89ab_4000 | seed | index << 8);
        }
    }

    macro_rules! result_pair {
        ($old:ident, $new:ident, $generated:path, $adapter:path) => {
            fn $old(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                $generated(c);
                if c.pc == ra {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
            fn $new(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                $adapter(c);
                if c.pc == ra {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    result_pair!(
        old_ctor,
        new_ctor,
        ee::s03::f_001bfbb8__generated,
        online_main_menu_ctor_adapter
    );
    result_pair!(
        old_notify,
        new_notify,
        ee::s02::f_00193cf8__generated,
        on_widget_notify_adapter
    );
    result_pair!(
        old_default,
        new_default,
        ee::s02::f_00193f38__generated,
        get_row_default_adapter
    );
    result_pair!(
        old_net_event,
        new_net_event,
        ee::s02::f_00194138__generated,
        net_event_adapter
    );
    result_pair!(
        old_message,
        new_message,
        ee::s02::f_001941b0__generated,
        on_net_message_adapter
    );
    result_pair!(
        old_transition,
        new_transition,
        ee::s02::f_00193310__generated,
        transition_in_adapter
    );

    #[test]
    fn on_activate_boundary() {
        // Online forwarding; all panel-confirmation combinations; missing/wide frame.
        fakes::boundary_mapped(
            ee::s02::f_00193568__generated,
            on_activate_adapter,
            48,
            &|c, seed| {
                initialize(c, seed, 0x0019_3568);
                c.bus
                    .write32(SELF + PANELS + PANEL_CONFIRMED, (seed / 3) & 1);
                c.bus.write32(
                    SELF + PANELS + PANEL_BYTES + PANEL_CONFIRMED,
                    (seed / 6) & 1,
                );
            },
            composed,
            &[],
        );
    }

    #[test]
    fn start_wait_anim_boundary() {
        // No confirmation, either waiting label, both confirmed; 0xffff vs wide 0xffff.
        fakes::boundary_mapped(
            ee::s02::f_00194080__generated,
            start_wait_anim_adapter,
            36,
            &|c, seed| {
                initialize(c, seed, 0x0019_4080);
                c.bus
                    .write32(SELF + PANELS + PANEL_CONFIRMED, (seed / 3) & 1);
                c.bus.write32(
                    SELF + PANELS + PANEL_BYTES + PANEL_CONFIRMED,
                    (seed / 6) & 1,
                );
            },
            composed,
            &[],
        );
    }

    #[test]
    fn on_child_event_quit_boundary() {
        // Quit with/without setup; nonquit forwarding including a wide low-word 15.
        fakes::boundary_mapped(
            ee::s02::f_00194440__generated,
            on_child_event_quit_adapter,
            36,
            &|c, seed| {
                initialize(c, seed, 0x0019_4440);
                c.g[A2][0] = [15, 14, 0x1234_0000_0000_000f][seed as usize % 3];
                if seed & 1 != 0 {
                    c.bus.write32(global(c, SETUP_GP), 0);
                }
            },
            composed,
            &[],
        );
    }

    #[test]
    fn net_on_widget_action_boundary() {
        // Null widget, other message, allocation failure, popup callback/engine mutation.
        fakes::boundary_mapped(
            ee::s03::f_001a8918__generated,
            net_on_widget_action_adapter,
            48,
            &|c, seed| {
                initialize(c, seed, 0x001a_8918);
                c.g[A2][0] = if seed % 4 == 0 { 6 } else { 7 };
                if seed % 5 == 0 {
                    c.g[A1][0] = 0;
                }
                c.bus
                    .write32(MODE, if seed & 1 == 0 { MUTATE } else { ALLOCATE_NULL });
            },
            composed,
            &[],
        );
    }

    #[test]
    fn net_show_popup_boundary() {
        // Existing top, new top, active-popup rebuild; alias popup with state.
        fakes::boundary_mapped(
            ee::s03::f_001a9bc0__generated,
            net_show_popup_adapter,
            36,
            &|c, seed| {
                initialize(c, seed, 0x001a_9bc0);
                c.g[A1][0] = wide(seed, if seed % 4 == 0 { SELF } else { POP });
                if seed % 4 == 0 {
                    c.bus.write32(SELF + POPUP_STATUS, seed & 1);
                }
            },
            composed,
            &[],
        );
    }

    #[test]
    fn online_main_menu_ctor_boundary() {
        // Full-width returned self and parent, aliased engine, base-constructor mutations.
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            24,
            &|c, seed| {
                initialize(c, seed, 0x001b_fbb8);
                c.g[A1][0] = wide(seed + 1, if seed & 1 == 0 { UI } else { SELF });
                c.bus.write32(MODE, MUTATE);
            },
            composed,
            &[],
        );
    }

    #[test]
    fn ui_state_on_activate_boundary() {
        // Empty and nonempty screen list, production BraggingRights slot 0x68.
        fakes::boundary_mapped(
            ee::s13::f_0039e4c0__generated,
            ui_state_on_activate_adapter,
            24,
            &|c, seed| {
                initialize(c, seed, 0x0039_e4c0);
                if seed & 1 != 0 {
                    c.bus.write32(SELF + SCREENS + 4, SCR);
                    c.bus.write32(SCR + 4, SCR2);
                }
            },
            composed,
            &[],
        );
    }

    #[test]
    fn init_boundary() {
        // Six event layouts and invalid signed event; online/offline visibility,
        // optional widgets, failed allocation, ID/ASCII rows and lookup hit/miss.
        // Locale absence is exercised; localized allocations belong to
        // AddItemStrId's own boundary.
        fakes::boundary_mapped(
            ee::s02::f_00192d80__generated,
            init_adapter,
            42,
            &|c, seed| {
                initialize(c, seed, 0x0019_2d80);
                real_data(c, seed);
                c.bus.write32(
                    MODE,
                    INITIALIZING
                        | if seed & 1 == 0 { MUTATE } else { 0 }
                        | if seed >= 21 { ALLOCATE_NULL } else { 0 },
                );
                c.bus
                    .write32(SELF + FLAGS, if seed & 1 == 0 { 0x10 } else { 0 });
                c.bus
                    .write8(EVENT_KIND, [0, 1, 2, 3, 4, 5, 0xff][seed as usize % 7]);
                for side in 0..2 {
                    for row in 0..8 {
                        c.bus.write8(item(side, row) + LIST_COUNT, 0);
                    }
                }
                let names = [
                    0x004a_1580,
                    0x0045_fce8,
                    0x0045_fcf8,
                    0x004a_1588,
                    0x0045_fd08,
                ];
                for (index, name) in names.into_iter().enumerate() {
                    let object = TEXT + index as u32 * 0x100;
                    c.bus.write32(object + VTABLE, 0x0049_4bd8);
                    let name_hash = hash(c, name);
                    c.bus.write32(object + OBJECT_HASH, name_hash as u32);
                    c.bus.write32(OBJECT_ARRAY + index as u32 * 4, object);
                }
                for row in 0..7 {
                    let object = TEXT + (5 + row) * 0x100;
                    let name_hash = crate::ui_boundaries::str_hash_bytes(&[b'1' + row as u8]);
                    c.bus.write32(object + VTABLE, 0x0049_4588);
                    c.bus.write32(object + OBJECT_HASH, name_hash);
                    c.bus.write32(OBJECT_ARRAY + (5 + row) * 4, object);
                }
                c.bus
                    .write32(OBJECT_DATA, if seed % 3 == 0 { 0 } else { 12 });
            },
            composed,
            &[],
        );
    }

    #[test]
    fn render_boundary() {
        // Empty/nonempty screen lists; hidden roots avoid unrelated renderer work.
        fakes::boundary_mapped(
            ee::s02::f_00193318__generated,
            render_adapter,
            24,
            &|c, seed| {
                initialize(c, seed, 0x0019_3318);
                real_data(c, seed);
                if seed & 1 != 0 {
                    c.bus.write32(SELF + SCREENS + 4, SCR);
                    c.bus.write32(SCR + 4, SCR2);
                }
            },
            composed,
            &[],
        );
    }

    /// Stands in for what the host puts in the slot of `UIState_Render` (the wide menu layout).
    fn host_render(c: &mut Cpu) {
        if c.bus.read32(HOST_RENDER) != HOST_RENDER_MAGIC {
            fakes::fall_back(
                c,
                fakes::prev_cell(host_render),
                ee::s13::f_0039e6b8__generated,
            );
            return;
        }
        let state = c.g[A0][0];
        c.bus.write64(HOST_RENDER + 8, state);
        c.pc = c.g[RA][0] as u32;
    }

    // The host lays the screen out for a wide window in the slot of `UIState_Render`: a render
    // that runs the typed body directly leaves it at 4:3.
    #[test]
    fn render_goes_through_the_slot_of_the_base_render() {
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E6B8),
            host_render,
            fakes::prev_cell(host_render),
        );
        let mut c = difftest::fresh();
        c.bus.write32(HOST_RENDER, HOST_RENDER_MAGIC);
        c.g[A0][0] = u64::from(SELF);
        c.g[RA][0] = 0x0010_0000;
        render_adapter(&mut c);
        assert_eq!(c.pc, 0x0010_0000);
        assert_eq!(c.bus.read64(HOST_RENDER + 8), u64::from(SELF));
    }

    #[test]
    fn update_boundary() {
        // One/two panels, confirm/cancel/neither, already confirmed/unconfirmed,
        // both labels, frame sentinel, state rereads after row callbacks.
        fakes::boundary_mapped(
            ee::s02::f_00193338__generated,
            update_adapter,
            72,
            &|c, seed| {
                initialize(c, seed, 0x0019_3338);
                c.bus.write32(MODE, if seed % 5 == 0 { MUTATE } else { 0 });
                c.bus.write64(CONFIRM_RESULT, u64::from(seed / 3 & 1 != 0));
                c.bus.write64(CANCEL_RESULT, u64::from(seed / 6 & 1 != 0));
            },
            composed,
            &[],
        );
    }

    #[test]
    fn on_widget_created_boundary() {
        // Both menus and names, both text fields, every 2x8 grid slot,
        // unmatched widget; style callbacks change later grid comparisons.
        fakes::boundary_mapped(
            ee::s02::f_00193650__generated,
            on_widget_created_adapter,
            75,
            &|c, seed| {
                initialize(c, seed, 0x0019_3650);
                real_data(c, seed);
                let choice = seed % 25;
                let name_hash = if choice < 8 {
                    let name = [
                        0x004a_17a0,
                        0x004a_17a8,
                        0x0045_fd38,
                        0x0045_fd48,
                        0x0045_fd58,
                        0x0045_fd68,
                        0x0045_fd78,
                        0x0045_fd88,
                    ][choice as usize];
                    hash(c, name) as u32
                } else if choice < 24 {
                    let slot = choice - 8;
                    crate::ui_boundaries::str_hash_bytes(&[
                        b'1' + (slot / 8) as u8,
                        b'1' + (slot % 8) as u8,
                    ])
                } else {
                    0xdead_beef
                };
                c.bus.write32(WIDGET + OBJECT_HASH, name_hash);
                c.bus
                    .write32(WIDGET_NAME, crate::ui_boundaries::str_hash_bytes(b"28"));
                c.bus
                    .write32(MODE, if seed / 25 & 1 == 0 { MUTATE } else { 0 });
                if choice < 2 {
                    c.bus.write32(WIDGET + VTABLE, MENU_TABLE);
                }
                if (2..=5).contains(&choice) {
                    c.bus.write32(WIDGET + VTABLE, 0x0049_4588);
                }
            },
            composed,
            &[],
        );
    }

    #[test]
    fn on_widget_action_boundary() {
        // Every dispatch arm, online/offline, found/not-found, next-state
        // null/non-null, both confirmations, sentinel rules and callback mutations.
        fakes::boundary_mapped(
            ee::s02::f_001938f8__generated,
            on_widget_action_adapter,
            180,
            &|c, seed| {
                initialize(c, seed, 0x0019_38f8);
                c.g[A2][0] = wide(seed / 36, seed / 3 % 12);
                c.bus.write32(MODE, if seed % 5 == 0 { MUTATE } else { 0 });
                c.bus.write64(
                    FIND_RESULT,
                    [u64::MAX, 0, 1, 0xffff_ffff][(seed / 9) as usize % 4],
                );
                if seed / 12 & 1 != 0 {
                    c.bus.write8(RULE_LIST, 0xff);
                    c.bus.write8(RULE_LIST + 1, 0xff);
                }
            },
            composed,
            &[],
        );
    }

    #[test]
    fn configure_popup_boundary() {
        // Every title/option and all four action values; popup/state aliasing.
        fakes::boundary_mapped(
            ee::s02::f_00193c00__generated,
            configure_popup_adapter,
            24,
            &|c, seed| {
                initialize(c, seed, 0x0019_3c00);
                c.g[A1][0] = wide(seed, if seed & 1 == 0 { POP } else { SELF });
            },
            composed,
            &[],
        );
    }

    #[test]
    fn on_widget_notify_boundary() {
        // All messages, first/second/neither control, online/offline and
        // all ready combinations. Null panel reaches the legacy color callback.
        fakes::boundary_mapped(
            old_notify,
            new_notify,
            144,
            &|c, seed| {
                initialize(c, seed, 0x0019_3cf8);
                c.g[A1][0] = [MENU0 as u64, MENU1 as u64, WIDGET as u64][(seed / 3) as usize % 3];
                if seed % 5 == 4 {
                    c.g[A1][0] = wide(1, c.g[A1][0] as u32);
                }
                c.g[A2][0] = wide(seed / 36, seed / 9 % 12);
            },
            composed,
            &[],
        );
    }

    fn row_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        initialize(c, seed, entry);
        c.g[A1][0] = [0, 1, 0x1234_0000_0000_0001, 0x1234_0000_0000_0000][(seed / 10) as usize % 4];
        c.g[A2][0] = match seed % 10 {
            8 => u64::MAX,
            9 => 0x1234_0000_0000_0001,
            kind => kind as u64,
        };
        c.g[A3][0] = wide(seed, 0x89ab_7654 | (seed / 10) & 1);
    }

    #[test]
    fn dispatch_row_action_boundary() {
        // All eight rules; ignored invalid/wide kinds; full-width other-player
        // test and low-word own-player indexing; both bit values.
        fakes::boundary_mapped(
            ee::s02::f_00193de0__generated,
            dispatch_row_action_adapter,
            80,
            &|c, seed| row_fixture(c, seed, 0x0019_3de0),
            composed,
            &[],
        );
    }

    #[test]
    fn get_row_default_boundary() {
        // All eight rules, sign-extended word results, every flag and invalid kind.
        fakes::boundary_mapped(
            old_default,
            new_default,
            80,
            &|c, seed| row_fixture(c, seed, 0x0019_3f38),
            composed,
            &[],
        );
    }

    #[test]
    fn net_event_boundary() {
        // Online forwards three wide values and the entire v0; offline returns zero.
        fakes::boundary_mapped(
            old_net_event,
            new_net_event,
            24,
            &|c, seed| {
                initialize(c, seed, 0x0019_4138);
                c.g[A1][0] = wide(seed + 1, 251);
                c.g[A2][0] = wide(seed + 2, MESSAGE);
            },
            composed,
            &[],
        );
    }

    #[test]
    fn on_child_event_boundary() {
        // Offline noop, cancel-popup event (quit/nonquit) and base child handler.
        fakes::boundary_mapped(
            ee::s02::f_00194168__generated,
            on_child_event_adapter,
            48,
            &|c, seed| {
                initialize(c, seed, 0x0019_4168);
                c.g[A1][0] = wide(seed, POP);
                c.g[A2][0] = if seed / 3 & 1 == 0 { 15 } else { 14 };
                c.bus.write32(
                    POP + OBJECT_PANEL,
                    if seed / 6 & 1 == 0 { 0x838 } else { 0x839 },
                );
            },
            composed,
            &[],
        );
    }

    #[test]
    fn on_net_message_boundary() {
        // All special messages and default; lookup hit/miss/empty; null and wide
        // constructors; panel/rule rereads after selection and row callbacks.
        let messages = [
            251, 252, 253, 254, 238, 241, 248, 250, 274, 275, 268, 237, 276,
        ];
        fakes::boundary_mapped(
            old_message,
            new_message,
            156,
            &|c, seed| {
                initialize(c, seed, 0x0019_41b0);
                c.g[A1][0] = wide(seed / 39, messages[(seed / 3) as usize % messages.len()]);
                c.g[A2][0] = wide(seed, MESSAGE);
                c.bus.write32(
                    MODE,
                    (if seed / 39 & 1 != 0 { MUTATE } else { 0 })
                        | (if seed / 39 & 2 != 0 { ALLOCATE_NULL } else { 0 }),
                );
                c.bus
                    .write32(MESSAGE + MESSAGE_VALUE, if seed & 1 == 0 { 5 } else { 7 });
                if seed / 39 == 2 {
                    for side in 0..2 {
                        c.bus.write8(item(side, 1) + LIST_COUNT, 0);
                    }
                } else if seed / 39 == 3 {
                    c.bus.write32(MESSAGE + MESSAGE_VALUE, 0x8000_0005);
                    for side in 0..2 {
                        c.bus.write32(
                            item(side, 1) + LIST_ENTRIES + LIST_ENTRY_BYTES + LIST_ENTRY_VALUE,
                            0x8000_0005,
                        );
                    }
                }
                if seed / 39 & 2 != 0 {
                    c.bus.write8(RULE_LIST, 0xff);
                    c.bus.write8(RULE_LIST + 1, 0xff);
                    c.bus.write8(RULE_LIST + 3, 0xff);
                }
            },
            composed,
            &[],
        );
    }

    #[test]
    fn transition_in_boundary() {
        fakes::boundary_mapped(
            old_transition,
            new_transition,
            12,
            &|c, seed| {
                initialize(c, seed, 0x0019_3310);
            },
            composed,
            &[],
        );
    }
}
