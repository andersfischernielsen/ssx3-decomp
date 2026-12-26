//! Title and main-menu states. Shared UI fields retain their guest layout;
//! dispatch, timers, selections and callback results are ordinary Rust values.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::read_input;

const STATE_VTABLE: u32 = 8;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_PLAYER: u32 = 0x14;
const STATE_PLAYER_MASK: u32 = 0x15;
const STATE_FLAGS: u32 = 0x1c;
const STATE_MODE: u32 = 0x1d;
const STATE_SCREEN: u32 = 0x40;
const TITLE_TIMER: u32 = 0x48;
const MENU_ADVANCE: u32 = 0x48;
const MENU_SAVED_ITEM: u32 = 0x4c;
const MENU_SAVED_PLAYER: u32 = 0x50;
const MENU_CHEAT_COUNT: u32 = 0x54;
const MENU_PAD_COUNT: u32 = 0x55;
const POPUP_MODE: u32 = 0x48;
const WIDGET_VTABLE: u32 = 8;
const WIDGET_ACTION: u32 = 0x18;
const WIDGET_HASH: u32 = 0x38;
const WIDGET_COLOR: u32 = 0x1c;
const WIDGET_SELECTION: u32 = 0x95;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_INPUT: u32 = 0x0c;
const ENGINE_STATE_STACK: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const INTERFACE_VTABLE: u32 = 0x0c;
/// `SSXApp::Inputs[2]` (`cInput*`, its pad at `+0`).
const APP_INPUTS: u32 = 0xb0;
const APP_LIBRARY: u32 = 0x78;
// The pad's guest layout, for the fixtures (`ssx3_game_input::pad`).
#[cfg(test)]
const LIST_ITEM_STRIDE: u32 = 0x1c;
#[cfg(test)]
const LIST_ITEM_ACTIVE: u32 = 0x10;

const TITLE_VTABLE: u32 = 0x0046_bab8;
const MENU_VTABLE: u32 = 0x0046_b9e8;
const BONUS_VTABLE: u32 = 0x0046_b918;
const BASE_STATE_VTABLE: u32 = 0x0046_d0d0;
const POPUP_VTABLE: u32 = 0x0046_9518;
const TITLE_SCREEN_NAME: u32 = 0x004a_17c8;
const TITLE_WIDGET_NAME: u32 = 0x004a_17d0;
const TITLE_TEXT_NAME: u32 = 0x0045_db90;
const MENU_SCREEN_NAME: u32 = 0x0046_0030;
const MENU_WIDGETS: [(u32, u64); 5] = [
    (0x0046_0050, 11),
    (0x0046_0060, 9),
    (0x0046_0040, 22),
    (0x0046_0070, 5),
    (0x004a_17d8, 49),
];
const POPUP_WIDGETS: [u32; 4] = [0x004a_17e0, 0x0046_00a0, 0x004a_1458, 0x004a_1460];
const CHEAT_WIDGETS: [u32; 3] = [0x0046_0060, 0x0046_0040, 0x004a_17e8];

const TITLE_WAIT: i32 = -0x1930;
const APP: i32 = -0x0848;
const ATTRACT_FLAGS: i32 = -0x1724;
const MENU_GLOBAL: i32 = -0x0704;
const RULES: u32 = 0x0053_08b8;
const RESET_WORD: u32 = 0x0053_4b30;

const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const FIND_OBJECT: u32 = 0x0039_d860;
const STATE_UPDATE: u32 = 0x0039_e510;
const STATE_CTOR: u32 = 0x0039_e2a0;
const STATE_CTOR_WITH_OWNER: u32 = 0x0039_e318;
const STATE_DTOR: u32 = 0x0039_e390;
const SET_USER_DATA: u32 = 0x003a_0330;
const SWITCH_STATE: u32 = 0x0039_f400;
const PUSH_POPUP: u32 = 0x0039_f290;
const PUSH_SPECIAL: u32 = 0x0039_f320;
const SELECT_ITEM: u32 = 0x0039_b960;
const SET_ITEM_STATE: u32 = 0x0039_ffa0;
const DISABLE_WIDGET: u32 = 0x0019_4498;
const GET_AUDIO: u32 = 0x0028_b180;
const SET_MUSIC_SCREEN: u32 = 0x0028_f140;
const MEMSET: u32 = 0x003e_6448;
const RESET_NETWORK: [u32; 5] = [
    0x0026_6cd8,
    0x0026_1008,
    0x0025_b688,
    0x0025_6c50,
    0x0025_5898,
];
const GET_LIBRARY: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const SET_ONLINE: u32 = 0x001a_86e8;
const SET_GAME_PATH: u32 = 0x0014_5108;
const CREATE_NETWORK: [u32; 4] = [0x0025_5860, 0x0025_b650, 0x0026_0f80, 0x0026_6ca0];
const ALLOC: u32 = 0x0031_7d70;
const OPTIONS_CTOR: u32 = 0x0018_87a0;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn pointer(object: u64, offset: u32) -> u64 {
    sx(field(object, offset))
}

fn global(c: &Cpu, offset: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(offset as u32)
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_call(
    c: &mut Cpu,
    object: u64,
    table_offset: u32,
    slot: u32,
    arguments: &[u64],
) -> Result<u64, Unwound> {
    let table = c.lw(field(object, table_offset));
    let delta = c.lh(field(table, slot));
    let target = c.lw(field(table, slot + 4)) as u32;
    let mut args = [pointer(object, delta as u32), 0, 0, 0];
    args[1..1 + arguments.len()].copy_from_slice(arguments);
    call(c, target, &args[..1 + arguments.len()])
}

/// Held prototype: SET_MUSIC_SCREEN a3 reaches an unowned consumer before a proven kill.
pub fn title_init(c: &mut Cpu, this: u64) -> Flow {
    c.sw(field(this, TITLE_TIMER), 0);
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = call(c, STR_HASH, &[TITLE_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, SET_MUSIC_SCREEN, &[audio, 0])?;
    Ok(())
}

pub fn title_transition_in(c: &mut Cpu, this: u64) -> Result<u32, Unwound> {
    let remaining = c.lw(global(c, TITLE_WAIT));
    if remaining != 0 {
        let next = (remaining as u32).wrapping_sub(1);
        c.sw(global(c, TITLE_WAIT), next as u64);
        if next != 0 {
            return Ok(0);
        }
    }
    for (name, slot) in [(TITLE_TEXT_NAME, 0x38), (TITLE_WIDGET_NAME, 0x48)] {
        let hash = call(c, STR_HASH, &[name as u64])?;
        let screen = c.lw(field(this, STATE_SCREEN));
        let object = call(c, FIND_OBJECT, &[screen, hash])?;
        if object != 0 {
            virtual_call(c, object, WIDGET_VTABLE, slot, &[1])?;
        }
    }
    Ok(1)
}

pub fn title_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, STATE_UPDATE, &[this])?;
    let timer = (c.lw(field(this, TITLE_TIMER)) as u32).wrapping_add(1);
    c.sw(field(this, TITLE_TIMER), timer as u64);
    let limit = ssx3_game_base::tick::ticks_from_frames60(c, 1800) as i64;
    if timer as i32 as i64 > limit {
        let flags = c.lw(global(c, ATTRACT_FLAGS));
        c.sw(field(this, TITLE_TIMER), 0);
        c.sw(global(c, ATTRACT_FLAGS), flags | 4);
        return Ok(());
    }

    // Any button held on either player's pad keeps the title up.
    let app = c.lw(global(c, APP));
    let inputs = field(app, APP_INPUTS);
    for player in 0..2 {
        let input = c.lw(inputs.wrapping_add(player * 4));
        let pad = read_input(c, input as u32, |i| i.pad);
        let held = ssx3_game_input::pad::read(c, pad, |p| {
            (0..p.count).any(|i| p.button(i).is_some_and(|b| b.held != 0))
        });
        if held {
            c.sw(field(this, TITLE_TIMER), 0);
        }
    }
    Ok(())
}

pub fn title_on_widget_created(c: &mut Cpu, item: u64) -> Flow {
    let name = c.lw(field(item, WIDGET_HASH));
    let expected = call(c, STR_HASH, &[TITLE_WIDGET_NAME as u64])?;
    if name == expected {
        c.sw(field(item, WIDGET_ACTION), 0);
        call(c, SET_USER_DATA, &[item, 0, 0])?;
    }
    Ok(())
}

fn next_state(c: &mut Cpu, this: u64, item: u64, slot: u32) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let action = c.lw(field(item, WIDGET_ACTION));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let state = virtual_call(c, custom, CUSTOM_VTABLE, slot, &[this, action])?;
    if state != 0 {
        let engine = c.lw(field(this, STATE_ENGINE));
        call(
            c,
            SWITCH_STATE,
            &[pointer(engine, ENGINE_STATE_STACK), state],
        )?;
    }
    Ok(())
}

pub fn title_on_widget_action(c: &mut Cpu, this: u64, item: u64, event: u64) -> Flow {
    if event == 5 {
        next_state(c, this, item, 0x20)?;
    }
    Ok(())
}

pub fn title_on_widget_notify(event: u64) -> u32 {
    if event == 6 { 0x101 } else { 0x100 }
}

pub fn main_menu_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call(c, STATE_CTOR, &[this, engine])?;
    c.sw(field(this, STATE_KIND), 2);
    c.sw(field(this, STATE_VTABLE), MENU_VTABLE as u64);
    c.sw(field(this, MENU_ADVANCE), 0);
    c.sw(field(this, MENU_SAVED_ITEM), 0);
    Ok(this)
}

pub fn main_menu_on_widget_created(c: &mut Cpu, item: u64) -> Flow {
    for (name, action) in MENU_WIDGETS {
        let current = c.lw(field(item, WIDGET_HASH));
        let expected = call(c, STR_HASH, &[name as u64])?;
        if current == expected {
            c.sw(field(item, WIDGET_ACTION), action);
            break;
        }
    }
    Ok(())
}

fn count_pads(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let input = c.lw(field(engine, ENGINE_INPUT));
    c.sb(field(this, MENU_PAD_COUNT), 0);
    for port in 0..2 {
        virtual_call(c, input, WIDGET_VTABLE, 0x160, &[port])?;
        if virtual_call(c, input, WIDGET_VTABLE, 0x168, &[])? != 0 {
            let count = c.lbu(field(this, MENU_PAD_COUNT));
            c.sb(
                field(this, MENU_PAD_COUNT),
                (count as u8).wrapping_add(1) as u64,
            );
        }
    }
    Ok(())
}

pub fn main_menu_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, STATE_UPDATE, &[this])?;
    count_pads(c, this)?;
    let hash = call(c, STR_HASH, &[0x004a_1398])?;
    let screen = c.lw(field(this, STATE_SCREEN));
    let item = call(c, FIND_OBJECT, &[screen, hash])?;
    if item != 0
        && c.lbu(field(item, WIDGET_SELECTION)) == 2
        && (c.lb(field(this, MENU_PAD_COUNT)) as i64) < 2
    {
        call(c, SELECT_ITEM, &[item, 1])?;
    }
    Ok(())
}

pub fn main_menu_on_widget_notify(c: &mut Cpu, this: u64, event: u64) -> u32 {
    match event {
        6 => {
            if c.lw(field(this, MENU_ADVANCE)) == 0 {
                1
            } else {
                0x101
            }
        }
        9 => 0x100,
        _ => 0x101,
    }
}

pub fn bonus_material_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call(c, STATE_CTOR, &[this, engine])?;
    c.sw(field(this, STATE_KIND), 5);
    c.sw(field(this, STATE_VTABLE), BONUS_VTABLE as u64);
    Ok(this)
}

pub fn title_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, STATE_VTABLE), BASE_STATE_VTABLE as u64);
    call(c, STATE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn main_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    title_dtor(c, this, flags)
}

pub fn title_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, STATE_CTOR, &[this, 0])?;
    c.sw(field(this, STATE_VTABLE), TITLE_VTABLE as u64);
    Ok(this)
}

pub fn main_menu_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, STATE_CTOR, &[this, 0])?;
    c.sw(field(this, STATE_VTABLE), MENU_VTABLE as u64);
    Ok(this)
}

fn find_widget(c: &mut Cpu, this: u64, name: u32) -> Result<u64, Unwound> {
    let hash = call(c, STR_HASH, &[name as u64])?;
    let screen = c.lw(field(this, STATE_SCREEN));
    call(c, FIND_OBJECT, &[screen, hash])
}

pub fn main_menu_on_render(c: &mut Cpu, this: u64) -> Flow {
    let item = find_widget(c, this, 0x0046_0040)?;
    if item != 0 {
        if (c.lb(field(this, MENU_PAD_COUNT)) as i64) < 2 {
            call(c, DISABLE_WIDGET, &[item])?;
        } else if c.lbu(field(this, STATE_MODE)) & 0x3f == 5 {
            virtual_call(c, item, WIDGET_VTABLE, 0xc8, &[0])?;
            virtual_call(c, item, WIDGET_VTABLE, 0x40, &[0])?;
            let mut color = [0.0; 4];
            for (i, component) in color.iter_mut().enumerate() {
                *component = f32::from_bits(c.lw(field(item, WIDGET_COLOR + i as u32 * 4)) as u32);
            }
            color[0] = 1.0;
            crate::widget_support::ui_object_set_color_virtual(c, item, color)?;
        }
    }
    if c.lw(global(c, MENU_GLOBAL)) == 0 {
        let item = find_widget(c, this, 0x004a_17d8)?;
        if item != 0 {
            call(c, DISABLE_WIDGET, &[item])?;
        }
    }
    Ok(())
}

/// Held prototype: network-return argument lanes remain unproven; not registered.
pub fn main_menu_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = call(c, STR_HASH, &[MENU_SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, MEMSET, &[RULES as u64, 0, 0x20])?;
    c.sw(field(this, MENU_ADVANCE), 0);
    c.sb(field(this, MENU_CHEAT_COUNT), 0);
    for target in RESET_NETWORK {
        call(c, target, &[])?;
    }
    let app = c.lw(global(c, APP));
    let library = c.lw(field(app, APP_LIBRARY));
    let interface = call(c, GET_INTERFACE, &[library, 7])?;
    c.sw(RESET_WORD, 0);
    virtual_call(c, interface, INTERFACE_VTABLE, 8, &[])?;
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, SET_MUSIC_SCREEN, &[audio, 1])?;
    count_pads(c, this)
}

fn set_widgets(c: &mut Cpu, this: u64, names: &[u32], slot: u32, value: u64) -> Flow {
    for &name in names {
        let item = find_widget(c, this, name)?;
        if item != 0 {
            virtual_call(c, item, WIDGET_VTABLE, slot, &[value])?;
        }
    }
    Ok(())
}

fn open_player_popup(c: &mut Cpu, this: u64, item: u64) -> Flow {
    let player = c.lb(field(this, STATE_PLAYER));
    c.sw(field(this, MENU_SAVED_PLAYER), player);
    let popup = call(c, ALLOC, &[0x4c, 0x0046_0080, 0, 0])?;
    let engine = c.lw(field(this, STATE_ENGINE));
    call(c, STATE_CTOR_WITH_OWNER, &[popup, engine, this])?;
    let player = c.lw(field(this, MENU_SAVED_PLAYER));
    let engine = c.lw(field(this, STATE_ENGINE));
    c.sw(field(popup, STATE_VTABLE), POPUP_VTABLE as u64);
    c.sb(
        field(popup, STATE_PLAYER_MASK),
        1u32.wrapping_shl(player as u32 & 31) as u64,
    );
    c.sb(field(popup, POPUP_MODE), 0);
    call(c, PUSH_POPUP, &[pointer(engine, ENGINE_STATE_STACK), popup])?;
    c.sw(field(this, MENU_SAVED_ITEM), item);
    set_widgets(c, this, &POPUP_WIDGETS, 0x48, 0)
}

/// Held prototype: SET_ONLINE still omits inherited a1/a3; not registered.
pub fn main_menu_on_widget_action(c: &mut Cpu, this: u64, item: u64, event: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match event {
        5 => {
            call(c, SET_ONLINE, &[0])?;
            let library = call(c, GET_LIBRARY, &[])?;
            let interface = call(c, GET_INTERFACE, &[library, 0])?;
            let action = c.lw(field(item, WIDGET_ACTION));
            match action {
                11 | 9 | 22 | 49 => {
                    let path = match action {
                        11 => 0,
                        9 => 1,
                        _ => 2,
                    };
                    call(c, SET_GAME_PATH, &[interface, path])?;
                    if action == 49 {
                        for target in CREATE_NETWORK {
                            call(c, target, &[])?;
                        }
                    }
                    c.sw(field(this, MENU_ADVANCE), 1);
                }
                5 => c.sw(field(this, MENU_ADVANCE), 1),
                _ => {}
            }
            virtual_call(c, interface, INTERFACE_VTABLE, 8, &[])?;
            if c.lw(field(item, WIDGET_ACTION)) == 22 && c.lw(field(this, MENU_ADVANCE)) == 0 {
                open_player_popup(c, this, item)?;
            } else {
                next_state(c, this, item, 0x20)?;
            }
        }
        6 => next_state(c, this, item, 0x28)?,
        7 => {
            let allocation = call(c, ALLOC, &[0x54, 0x0045_d698, 0x100, 0])?;
            let engine = c.lw(field(this, STATE_ENGINE));
            let options = call(c, OPTIONS_CTOR, &[allocation, engine, 1])?;
            let flags = c.lw(field(options, STATE_FLAGS));
            c.sw(field(options, STATE_FLAGS), (flags & !0x3f00) | 0x100);
            let engine = c.lw(field(this, STATE_ENGINE));
            call(
                c,
                PUSH_SPECIAL,
                &[pointer(engine, ENGINE_STATE_STACK), options, 0, 0],
            )?;
        }
        8 => {
            let count = (c.lbu(field(this, MENU_CHEAT_COUNT)) as u8).wrapping_add(1);
            c.sb(field(this, MENU_CHEAT_COUNT), count as u64);
            if count as i8 >= 7 {
                set_widgets(c, this, &CHEAT_WIDGETS, 0x40, 0)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Held prototype: its a3 omission relies on the held OnWidgetAction native owner.
pub fn main_menu_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    if event != 22 {
        return Ok(());
    }
    if virtual_call(c, child, WIDGET_VTABLE, 0xb8, &[0])? != 0 {
        let player = c.lb(field(this, MENU_SAVED_PLAYER));
        let item = c.lw(field(this, MENU_SAVED_ITEM));
        c.sb(field(this, STATE_PLAYER), player);
        c.sw(field(this, MENU_ADVANCE), 1);
        call(c, SET_ITEM_STATE, &[item, 2])?;
        let item = c.lw(field(this, MENU_SAVED_ITEM));
        virtual_call(c, this, STATE_VTABLE, 0x98, &[item, 5])?;
    }
    set_widgets(c, this, &POPUP_WIDGETS, 0x48, 1)
}

pub fn title_on_child_event() {}

macro_rules! void_adapter {
    ($name:ident, $body:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let this = abi::arg64(c, 0);
            if $body(c, this).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

macro_rules! result_adapter {
    ($name:ident, $body:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let this = abi::arg64(c, 0);
            if let Ok(result) = $body(c, this) {
                c.g[V0][0] = result as u64;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

#[cfg(test)]
void_adapter!(title_init_a, title_init);
result_adapter!(title_transition_in_a, title_transition_in);
void_adapter!(title_update_a, title_update);
void_adapter!(main_menu_update_a, main_menu_update);
void_adapter!(main_menu_render_a, main_menu_on_render);
#[cfg(test)]
void_adapter!(main_menu_init_a, main_menu_init);

fn title_widget_created_a(c: &mut Cpu) {
    let item = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if title_on_widget_created(c, item).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

macro_rules! event_adapter {
    ($name:ident, $body:ident) => {
        fn $name(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let object = abi::arg64(c, 1);
            let event = abi::arg64(c, 2);
            let ra = c.g[RA][0];
            if $body(c, this, object, event).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

event_adapter!(title_widget_action_a, title_on_widget_action);
#[cfg(test)]
event_adapter!(main_menu_widget_action_a, main_menu_on_widget_action);
#[cfg(test)]
event_adapter!(main_menu_child_event_a, main_menu_on_child_event);

fn title_child_event_a(c: &mut Cpu) {
    title_on_child_event();
    abi::ret(c);
}

fn title_widget_notify_a(c: &mut Cpu) {
    let event = abi::arg64(c, 2);
    abi::set_ret(c, title_on_widget_notify(event));
    abi::ret(c);
}

fn main_menu_ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let engine = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = main_menu_ctor(c, this, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn main_menu_widget_notify_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let event = abi::arg64(c, 2);
    let result = main_menu_on_widget_notify(c, this, event);
    abi::set_ret(c, result);
    abi::ret(c);
}

fn bonus_material_ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let engine = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = bonus_material_ctor(c, this, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

macro_rules! dtor_adapter {
    ($name:ident, $body:ident) => {
        fn $name(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let flags = abi::arg64(c, 1);
            let ra = c.g[RA][0];
            if $body(c, this, flags).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

dtor_adapter!(title_dtor_a, title_dtor);
dtor_adapter!(main_menu_dtor_a, main_menu_dtor);
result_adapter!(title_ctor_2_a, title_ctor_2);
result_adapter!(main_menu_ctor_2_a, main_menu_ctor_2);

fn main_menu_widget_created_a(c: &mut Cpu) {
    let item = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if main_menu_on_widget_created(c, item).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_47f8,
        title_transition_in_a,
        "cFEStateTitle_TransitionIn",
    ),
    (0x0019_48a8, title_update_a, "cFEStateTitle_Update"),
    (
        0x0019_4988,
        title_widget_created_a,
        "cFEStateTitle_OnWidgetCreated",
    ),
    (
        0x0019_49e0,
        title_widget_action_a,
        "cFEStateTitle_OnWidgetAction",
    ),
    (
        0x0019_4a48,
        title_widget_notify_a,
        "cFEStateTitle_OnWidgetNotify",
    ),
    (0x0019_4a60, main_menu_ctor_a, "cFEStateMainMenu_ctor"),
    (
        0x0019_4d18,
        main_menu_widget_created_a,
        "cFEStateMainMenu_OnWidgetCreated",
    ),
    (0x0019_4dd0, main_menu_update_a, "cFEStateMainMenu_Update"),
    (
        0x0019_52e8,
        main_menu_widget_notify_a,
        "cFEStateMainMenu_OnWidgetNotify",
    ),
    (
        0x0019_5498,
        bonus_material_ctor_a,
        "cFEStateBonusMaterial_ctor",
    ),
    (0x001d_e6c8, title_dtor_a, "cFEStateTitle_dtor"),
    (0x001d_e728, main_menu_dtor_a, "cFEStateMainMenu_dtor"),
    (0x001d_e690, title_ctor_2_a, "cFEStateTitle_ctor_2"),
    (0x001d_e6f0, main_menu_ctor_2_a, "cFEStateMainMenu_ctor_2"),
    (0x0019_4bf0, main_menu_render_a, "cFEStateMainMenu_OnRender"),
    // Title Init (00194778), main-menu Init (00194aa8), OnWidgetAction
    // (00194ea8) and its caller OnChildEvent (00195328) are held for unresolved lanes.
    (
        0x0019_4980,
        title_child_event_a,
        "cFEStateTitle_OnChildEvent",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f110;
    const MAGIC: u32 = 0x6e13_0002;
    const BASE: u32 = DATA + 0x220000;
    const SELF: u32 = BASE;
    const ENGINE: u32 = BASE + 0x100;
    const ENGINE2: u32 = BASE + 0x180;
    const SCREEN: u32 = BASE + 0x200;
    const WIDGET: u32 = BASE + 0x400;
    const WIDGET2: u32 = BASE + 0x600;
    const CUSTOM: u32 = BASE + 0x800;
    const CUSTOM_TABLE: u32 = BASE + 0x900;
    const TABLE: u32 = BASE + 0xa00;
    const TABLE2: u32 = BASE + 0xc00;
    const INPUT: u32 = BASE + 0xe00;
    const INPUT_TABLE: u32 = BASE + 0xf00;
    const INPUT_TABLE2: u32 = BASE + 0x8000;
    const STATE_TABLE: u32 = BASE + 0x9000;
    const STATE_TABLE2: u32 = BASE + 0x9200;
    const APP_OBJECT: u32 = BASE + 0x1200;
    const LISTS: u32 = BASE + 0x1400;
    const INTERFACE: u32 = BASE + 0x1800;
    const INTERFACE_TABLE: u32 = BASE + 0x1900;
    const POPUP: u32 = BASE + 0x1c00;
    const COUNT: u32 = BASE + 0x2000;
    const UNWIND_AT: u32 = COUNT + 4;
    const MODE: u32 = COUNT + 8;
    const SEED: u32 = COUNT + 12;
    const HASH_INDEX: u32 = COUNT + 16;
    const FIND_INDEX: u32 = COUNT + 20;
    const QUERY_INDEX: u32 = COUNT + 24;
    const ENTRY: u32 = COUNT + 28;
    const RESULT: u32 = COUNT + 32;
    const SCREEN_RESULT: u32 = COUNT + 40;
    const NEXT_RESULT: u32 = COUNT + 48;
    const ALLOCATION_RESULT: u32 = COUNT + 56;
    const OPTIONS_RESULT: u32 = COUNT + 64;
    const FIND_MASK: u32 = COUNT + 72;
    const CHILD_RESULT: u32 = COUNT + 80;
    const HASH_RESULTS: u32 = BASE + 0x2100;
    const JOURNAL: u32 = BASE + 0x3000;
    const SET_FOCUS: u32 = 0x003a_4a48;
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const CREATE_STATE: u32 = 0x001a_0830;
    const SET_PORT: u32 = 0x0018_0478;
    const HAS_BINDING: u32 = 0x0018_0498;
    const SET_STATIC: u32 = 0x003a_4a68;
    const TEXT_VTABLE: u32 = 0x0049_4588;
    const TEXT_V25: u32 = 0x003a_5ea8;
    const SET_COLOR: u32 = 0x003a_4af8;
    const NETWORK_COMMIT: u32 = 0x0014_e130;
    const RACE_COMMIT: u32 = 0x0014_4928;
    const PREVIOUS_STATE: u32 = 0x001a_16c0;
    const POPUP_RESULT: u32 = 0x001e_04f8;
    const WIDGET_ACTION_CALLBACK: u32 = 0x0019_4ea8;

    fn wide(seed: u32, low: u32) -> u64 {
        (([0, 1, 0x8000_0000, u32::MAX][seed as usize % 4] as u64) << 32) | low as u64
    }

    fn record(c: &mut Cpu, target: u32, arity: usize) -> [u64; 4] {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 64, "unbounded menu fixture");
        c.bus.write32(COUNT, n + 1);
        let row = JOURNAL + n * 0x40;
        c.bus.write32(row, target);
        for (i, &arg) in args.iter().take(arity).enumerate() {
            c.bus.write64(row + 8 + i as u32 * 8, arg);
        }
        // These interfaces do not consume the remaining argument registers.
        for i in arity..4 {
            c.g[A0 + i][0] = 0;
        }
        fakes::fake_call(c, target);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = 0x7654_3210_8000_0100 + i as u64;
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_1300 | n << 4;
        }
        args
    }

    macro_rules! fake {
        ($name:ident, $old:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $old);
                }
                $body
            }
        };
    }

    fake!(hash, ssx3_ee::s10::f_00317670__generated, |c| {
        record(c, STR_HASH, 1);
        let i = c.bus.read32(HASH_INDEX);
        c.bus.write32(HASH_INDEX, i + 1);
        c.g[V0][0] = c.bus.read64(HASH_RESULTS + (i % 8) * 8);
        if c.bus.read32(MODE) & 1 != 0 {
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        }
        if c.bus.read32(MODE) & 8 != 0 {
            c.bus.write32(WIDGET + WIDGET_HASH, 0xfeed_0000 + i);
        }
        if c.bus.read32(MODE) & 16 != 0 {
            c.bus.write32(WIDGET + WIDGET_HASH, 0x8123_4001 + i);
        }
    });
    fake!(create_screen, ssx3_ee::s13::f_00397cc0__generated, |c| {
        record(c, CREATE_SCREEN, 4);
        c.g[V0][0] = c.bus.read64(SCREEN_RESULT);
    });
    fake!(start_screen, ssx3_ee::s13::f_0039c870__generated, |c| {
        record(c, START_SCREEN, 3);
    });
    fake!(get_audio, ssx3_ee::s07::f_0028b180__generated, |c| {
        record(c, GET_AUDIO, 0);
        c.g[V0][0] = wide(c.bus.read32(SEED), BASE + 0x1700);
    });
    fake!(music_screen, ssx3_ee::s07::f_0028f140__generated, |c| {
        record(c, SET_MUSIC_SCREEN, 2);
    });
    fake!(find_object, ssx3_ee::s13::f_0039d860__generated, |c| {
        record(c, FIND_OBJECT, 2);
        let i = c.bus.read32(FIND_INDEX);
        c.bus.write32(FIND_INDEX, i + 1);
        let seed = c.bus.read32(SEED);
        let present = (c.bus.read32(FIND_MASK) >> (i % 4)) & 1 != 0;
        c.g[V0][0] = if present { wide(seed, WIDGET) } else { 0 };
        if c.bus.read32(MODE) & 2 != 0 {
            c.bus.write32(SELF + STATE_SCREEN, SCREEN + 0x80);
        }
    });
    fake!(set_focus, ssx3_ee::s13::f_003a4a48__generated, |c| {
        record(c, SET_FOCUS, 2);
        if c.bus.read32(MODE) & 2 != 0 {
            c.bus.write32(WIDGET + WIDGET_VTABLE, TABLE2);
            c.bus.write32(SELF + STATE_SCREEN, SCREEN);
        }
    });
    fake!(set_visible, ssx3_ee::s13::f_003a4a88__generated, |c| {
        record(c, SET_VISIBLE, 2);
    });
    fake!(state_update, ssx3_ee::s13::f_0039e510__generated, |c| {
        record(c, STATE_UPDATE, 1);
        if c.bus.read32(MODE) & 4 != 0 {
            let timer = c.bus.read32(SELF + TITLE_TIMER);
            c.bus.write32(SELF + TITLE_TIMER, timer.wrapping_add(1));
            c.bus.write32(global(c, APP), APP_OBJECT);
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        }
    });
    fake!(set_user_data, ssx3_ee::s13::f_003a0330__generated, |c| {
        let args = record(c, SET_USER_DATA, 3);
        let action = c.bus.read32(field(args[0], WIDGET_ACTION));
        c.bus.write32(JOURNAL + 0x1100, action);
    });
    fake!(create_state, ssx3_ee::s03::f_001a0830__generated, |c| {
        record(c, CREATE_STATE, 3);
        c.g[V0][0] = c.bus.read64(NEXT_RESULT);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        c.bus.write32(WIDGET + WIDGET_ACTION, 0x8123_4001);
    });
    fake!(switch_state, ssx3_ee::s13::f_0039f400__generated, |c| {
        record(c, SWITCH_STATE, 2);
    });
    fake!(state_ctor, ssx3_ee::s13::f_0039e2a0__generated, |c| {
        let args = record(c, STATE_CTOR, 2);
        for i in 0..0x58 {
            c.bus.write8((args[0] as u32).wrapping_add(i), 0xa5);
        }
        c.bus.write32(field(args[0], STATE_ENGINE), args[1] as u32);
    });
    fake!(set_port, ssx3_ee::s02::f_00180478__generated, |c| {
        record(c, SET_PORT, 2);
        if c.bus.read32(MODE) & 32 != 0 {
            c.bus.write32(INPUT + WIDGET_VTABLE, INPUT_TABLE2);
        }
    });
    fake!(has_binding, ssx3_ee::s02::f_00180498__generated, |c| {
        record(c, HAS_BINDING, 1);
        let i = c.bus.read32(QUERY_INDEX);
        c.bus.write32(QUERY_INDEX, i + 1);
        let seed = c.bus.read32(SEED);
        c.g[V0][0] = if (seed / 2 >> i) & 1 == 0 {
            0
        } else {
            1u64 << 32
        };
        if c.bus.read32(MODE) & 64 != 0 {
            c.bus.write8(SELF + MENU_PAD_COUNT, 0x80);
        }
        c.bus.write32(INPUT + WIDGET_VTABLE, INPUT_TABLE);
    });
    fake!(select_item, ssx3_ee::s13::f_0039b960__generated, |c| {
        record(c, SELECT_ITEM, 2);
        let count = c.bus.read8(SELF + MENU_PAD_COUNT);
        c.bus.write8(JOURNAL + 0x1110, count);
    });
    fake!(state_dtor, ssx3_ee::s13::f_0039e390__generated, |c| {
        let args = record(c, STATE_DTOR, 2);
        let vtable = c.bus.read32(field(args[0], STATE_VTABLE));
        c.bus.write32(JOURNAL + 0x1118, vtable);
    });
    fake!(disable_widget, ssx3_ee::s02::f_00194498__generated, |c| {
        record(c, DISABLE_WIDGET, 1);
        if c.bus.read32(MODE) & 128 != 0 {
            c.bus.write32(global(c, MENU_GLOBAL), 0);
        }
    });
    fake!(text_v25, ssx3_ee::s13::f_003a5ea8__generated, |c| {
        let args = record(c, TEXT_V25, 2);
        assert_eq!(args[1], 0, "UIText slot25 enable");
        c.bus.write32(WIDGET + WIDGET_VTABLE, TABLE2);
    });
    fake!(set_static, ssx3_ee::s13::f_003a4a68__generated, |c| {
        record(c, SET_STATIC, 2);
        for i in 0..4 {
            c.bus
                .write32(WIDGET + WIDGET_COLOR + i * 4, 0x3e80_0000 + i * 0x80000);
        }
        c.bus.write32(global(c, MENU_GLOBAL), 0);
    });
    fake!(real_color, ssx3_ee::s13::f_003a4af8__generated, |c| {
        ssx3_ee::s13::f_003a4af8__generated(c);
    });
    fake!(memset, ssx3_ee::s14::f_003e6448__generated, |c| {
        let args = record(c, MEMSET, 3);
        assert_eq!(args[2], 0x20);
        for i in 0..args[2] as u32 {
            c.bus
                .write8((args[0] as u32).wrapping_add(i), args[1] as u8);
        }
    });
    fake!(get_interface, ssx3_ee::s01::f_0014dd58__generated, |c| {
        let args = record(c, GET_INTERFACE, 2);
        let (base, target) = if args[1] == 7 {
            (0x0045_ad98, NETWORK_COMMIT)
        } else {
            assert_eq!(args[1], 0);
            (0x0045_ae58, RACE_COMMIT)
        };
        assert_eq!(c.bus.read32(base + 12), target);
        table(c, INTERFACE_TABLE, 8, target, -4);
        c.bus.write32(INTERFACE + INTERFACE_VTABLE, INTERFACE_TABLE);
        c.g[V0][0] = wide(c.bus.read32(SEED), INTERFACE);
    });
    fake!(network_commit, ssx3_ee::s01::f_0014e130__generated, |c| {
        record(c, NETWORK_COMMIT, 1);
        let reset = c.bus.read32(RESET_WORD);
        c.bus.write32(JOURNAL + 0x1120, reset);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
    });

    macro_rules! no_arg_fake {
        ($name:ident, $old:path, $target:expr) => {
            fake!($name, $old, |c| {
                record(c, $target, 0);
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
                c.bus.write32(global(c, APP), APP_OBJECT);
            });
        };
    }

    no_arg_fake!(
        reset_voice,
        ssx3_ee::s07::f_00266cd8__generated,
        0x0026_6cd8
    );
    no_arg_fake!(
        reset_lobby,
        ssx3_ee::s06::f_00261008__generated,
        0x0026_1008
    );
    no_arg_fake!(reset_game, ssx3_ee::s06::f_0025b688__generated, 0x0025_b688);
    no_arg_fake!(
        destroy_game,
        ssx3_ee::s06::f_00256c50__generated,
        0x0025_6c50
    );
    no_arg_fake!(
        destroy_comm,
        ssx3_ee::s06::f_00255898__generated,
        0x0025_5898
    );
    no_arg_fake!(
        create_comm,
        ssx3_ee::s06::f_00255860__generated,
        0x0025_5860
    );
    no_arg_fake!(
        create_game,
        ssx3_ee::s06::f_0025b650__generated,
        0x0025_b650
    );
    no_arg_fake!(
        create_lobby,
        ssx3_ee::s06::f_00260f80__generated,
        0x0026_0f80
    );
    no_arg_fake!(
        create_voice,
        ssx3_ee::s07::f_00266ca0__generated,
        0x0026_6ca0
    );

    fake!(get_library, ssx3_ee::s01::f_0014dc80__generated, |c| {
        record(c, GET_LIBRARY, 0);
        c.g[V0][0] = wide(c.bus.read32(SEED) + 1, BASE + 0x1b00);
    });
    fake!(set_online, ssx3_ee::s03::f_001a86e8__generated, |c| {
        record(c, SET_ONLINE, 1);
    });
    fake!(game_path, ssx3_ee::s01::f_00145108__generated, |c| {
        record(c, SET_GAME_PATH, 2);
    });
    fake!(race_commit, ssx3_ee::s01::f_00144928__generated, |c| {
        record(c, RACE_COMMIT, 1);
        let advance = c.bus.read32(SELF + MENU_ADVANCE);
        c.bus.write32(JOURNAL + 0x1128, advance);
        let mode = c.bus.read32(MODE);
        if mode & 256 != 0 {
            c.bus.write32(SELF + MENU_ADVANCE, 0);
        }
        if mode & 512 != 0 {
            c.bus.write32(WIDGET + WIDGET_ACTION, 22);
        }
        c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
    });
    fake!(previous_state, ssx3_ee::s03::f_001a16c0__generated, |c| {
        record(c, PREVIOUS_STATE, 3);
        c.g[V0][0] = c.bus.read64(NEXT_RESULT);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
    });
    fake!(allocate, ssx3_ee::s10::f_00317d70__generated, |c| {
        record(c, ALLOC, 4);
        c.g[V0][0] = c.bus.read64(ALLOCATION_RESULT);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
    });
    fake!(
        state_ctor_with_owner,
        ssx3_ee::s13::f_0039e318__generated,
        |c| {
            let args = record(c, STATE_CTOR_WITH_OWNER, 3);
            c.bus.write32(field(args[0], STATE_ENGINE), args[1] as u32);
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            if c.bus.read32(MODE) & 1024 != 0 {
                c.bus.write32(SELF + MENU_SAVED_PLAYER, 31);
            }
        }
    );
    fake!(push_popup, ssx3_ee::s13::f_0039f290__generated, |c| {
        let args = record(c, PUSH_POPUP, 2);
        for (i, offset) in [STATE_VTABLE, STATE_PLAYER_MASK, POPUP_MODE]
            .into_iter()
            .enumerate()
        {
            let value = c.bus.read32(field(args[1], offset));
            c.bus.write32(JOURNAL + 0x1130 + i as u32 * 4, value);
        }
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
    });
    fake!(options_ctor, ssx3_ee::s02::f_001887a0__generated, |c| {
        record(c, OPTIONS_CTOR, 3);
        c.g[V0][0] = c.bus.read64(OPTIONS_RESULT);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
    });
    fake!(push_special, ssx3_ee::s13::f_0039f320__generated, |c| {
        let args = record(c, PUSH_SPECIAL, 4);
        let flags = c.bus.read32(field(args[1], STATE_FLAGS));
        c.bus.write32(JOURNAL + 0x1140, flags);
    });
    fake!(popup_result, ssx3_ee::s04::f_001e04f8__generated, |c| {
        record(c, POPUP_RESULT, 2);
        c.g[V0][0] = c.bus.read64(CHILD_RESULT);
        c.bus.write32(SELF + MENU_SAVED_PLAYER, 0xffffff80);
    });
    fake!(set_item_state, ssx3_ee::s13::f_0039ffa0__generated, |c| {
        record(c, SET_ITEM_STATE, 2);
        let player = c.bus.read8(SELF + STATE_PLAYER);
        let advance = c.bus.read32(SELF + MENU_ADVANCE);
        c.bus.write8(JOURNAL + 0x1148, player);
        c.bus.write32(JOURNAL + 0x114c, advance);
        c.bus.write32(SELF + MENU_SAVED_ITEM, WIDGET2);
        c.bus.write32(SELF + STATE_VTABLE, STATE_TABLE2);
    });
    fake!(
        widget_action_callback,
        ssx3_ee::s02::f_00194ea8__generated,
        |c| {
            record(c, WIDGET_ACTION_CALLBACK, 3);
            c.bus.write32(SELF + STATE_SCREEN, SCREEN + 0x80);
        }
    );

    fn table(c: &mut Cpu, base: u32, slot: u32, target: u32, delta: i16) {
        c.bus.write16(base + slot, delta as u16);
        c.bus.write32(base + slot + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        macro_rules! install {
            ($slot:path, $fake:ident) => {
                hook(addr_of_mut!($slot), $fake, prev_cell($fake));
            };
        }
        install!(ssx3_ee::s10::OVERRIDE_00317670, hash);
        install!(ssx3_ee::s13::OVERRIDE_00397CC0, create_screen);
        install!(ssx3_ee::s13::OVERRIDE_0039C870, start_screen);
        install!(ssx3_ee::s07::OVERRIDE_0028B180, get_audio);
        install!(ssx3_ee::s07::OVERRIDE_0028F140, music_screen);
        install!(ssx3_ee::s13::OVERRIDE_0039D860, find_object);
        install!(ssx3_ee::s13::OVERRIDE_003A4A48, set_focus);
        install!(ssx3_ee::s13::OVERRIDE_003A4A88, set_visible);
        install!(ssx3_ee::s13::OVERRIDE_0039E510, state_update);
        install!(ssx3_ee::s13::OVERRIDE_003A0330, set_user_data);
        install!(ssx3_ee::s03::OVERRIDE_001A0830, create_state);
        install!(ssx3_ee::s13::OVERRIDE_0039F400, switch_state);
        install!(ssx3_ee::s13::OVERRIDE_0039E2A0, state_ctor);
        install!(ssx3_ee::s02::OVERRIDE_00180478, set_port);
        install!(ssx3_ee::s02::OVERRIDE_00180498, has_binding);
        install!(ssx3_ee::s13::OVERRIDE_0039B960, select_item);
        install!(ssx3_ee::s13::OVERRIDE_0039E390, state_dtor);
        install!(ssx3_ee::s02::OVERRIDE_00194498, disable_widget);
        install!(ssx3_ee::s13::OVERRIDE_003A5EA8, text_v25);
        install!(ssx3_ee::s13::OVERRIDE_003A4A68, set_static);
        install!(ssx3_ee::s13::OVERRIDE_003A4AF8, real_color);
        install!(ssx3_ee::s14::OVERRIDE_003E6448, memset);
        install!(ssx3_ee::s01::OVERRIDE_0014DD58, get_interface);
        install!(ssx3_ee::s01::OVERRIDE_0014E130, network_commit);
        install!(ssx3_ee::s07::OVERRIDE_00266CD8, reset_voice);
        install!(ssx3_ee::s06::OVERRIDE_00261008, reset_lobby);
        install!(ssx3_ee::s06::OVERRIDE_0025B688, reset_game);
        install!(ssx3_ee::s06::OVERRIDE_00256C50, destroy_game);
        install!(ssx3_ee::s06::OVERRIDE_00255898, destroy_comm);
        install!(ssx3_ee::s06::OVERRIDE_00255860, create_comm);
        install!(ssx3_ee::s06::OVERRIDE_0025B650, create_game);
        install!(ssx3_ee::s06::OVERRIDE_00260F80, create_lobby);
        install!(ssx3_ee::s07::OVERRIDE_00266CA0, create_voice);
        install!(ssx3_ee::s01::OVERRIDE_0014DC80, get_library);
        install!(ssx3_ee::s03::OVERRIDE_001A86E8, set_online);
        install!(ssx3_ee::s01::OVERRIDE_00145108, game_path);
        install!(ssx3_ee::s01::OVERRIDE_00144928, race_commit);
        install!(ssx3_ee::s03::OVERRIDE_001A16C0, previous_state);
        install!(ssx3_ee::s10::OVERRIDE_00317D70, allocate);
        install!(ssx3_ee::s13::OVERRIDE_0039E318, state_ctor_with_owner);
        install!(ssx3_ee::s13::OVERRIDE_0039F290, push_popup);
        install!(ssx3_ee::s02::OVERRIDE_001887A0, options_ctor);
        install!(ssx3_ee::s13::OVERRIDE_0039F320, push_special);
        install!(ssx3_ee::s04::OVERRIDE_001E04F8, popup_result);
        install!(ssx3_ee::s13::OVERRIDE_0039FFA0, set_item_state);
        install!(ssx3_ee::s02::OVERRIDE_00194EA8, widget_action_callback);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(FIND_MASK, seed / 3);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        c.bus.write32(SELF + STATE_VTABLE, STATE_TABLE);
        c.bus.write32(SELF + MENU_SAVED_ITEM, WIDGET);
        c.bus.write32(SELF + MENU_SAVED_PLAYER, seed);
        assert_eq!(c.bus.read32(MENU_VTABLE + 0x9c), WIDGET_ACTION_CALLBACK);
        table(c, STATE_TABLE, 0x98, WIDGET_ACTION_CALLBACK, -4);
        table(c, STATE_TABLE2, 0x98, WIDGET_ACTION_CALLBACK, 12);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE2 + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE + ENGINE_INPUT, INPUT);
        c.bus.write32(ENGINE2 + ENGINE_INPUT, INPUT);
        c.bus.write32(INPUT + WIDGET_VTABLE, INPUT_TABLE);
        for (slot, target) in [(0x160, SET_PORT), (0x168, HAS_BINDING)] {
            assert_eq!(c.bus.read32(0x0046_d1d0 + slot + 4), target);
            table(c, INPUT_TABLE, slot, target, -4);
            table(c, INPUT_TABLE2, slot, target, 12);
        }
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, CUSTOM_TABLE);
        assert_eq!(c.bus.read32(0x0046_d810 + 0x24), CREATE_STATE);
        table(c, CUSTOM_TABLE, 0x20, CREATE_STATE, -8);
        assert_eq!(c.bus.read32(0x0046_d810 + 0x2c), PREVIOUS_STATE);
        table(c, CUSTOM_TABLE, 0x28, PREVIOUS_STATE, 12);
        c.bus.write32(SELF + STATE_SCREEN, SCREEN);
        c.bus.write32(global(c, APP), APP_OBJECT);
        c.bus.write32(APP_OBJECT + APP_LIBRARY, BASE + 0x1b00);
        for column in 0..2 {
            let owner = LISTS + column * 0x100;
            c.bus.write32(APP_OBJECT + APP_INPUTS + column * 4, owner);
            c.bus.write32(owner, owner + 0x10);
        }
        c.bus.write32(WIDGET + WIDGET_VTABLE, TABLE);
        assert_eq!(c.bus.read32(POPUP_VTABLE + 0xbc), POPUP_RESULT);
        table(c, TABLE, 0xb8, POPUP_RESULT, -4);
        // FE.LUI's 07main_men / "3multi play" is class 0x17 (UIText).
        for (slot, target) in [
            (0x38, SET_FOCUS),
            (0x40, SET_STATIC),
            (0x48, SET_VISIBLE),
            (0x58, SET_COLOR),
            (0xc8, TEXT_V25),
        ] {
            assert_eq!(c.bus.read32(TEXT_VTABLE + slot + 4), target);
            table(c, TABLE, slot, target, -4);
            table(c, TABLE2, slot, target, 12);
        }
        c.bus.write64(SCREEN_RESULT, wide(seed, SCREEN));
        c.bus.write64(NEXT_RESULT, wide(seed, POPUP));
        c.bus.write64(ALLOCATION_RESULT, wide(seed + 1, POPUP));
        c.bus.write64(OPTIONS_RESULT, wide(seed + 2, POPUP + 0x100));
        c.bus.write32(POPUP + 0x100 + STATE_FLAGS, 0xdead_beef);
        for i in 0..8 {
            c.bus.write64(HASH_RESULTS + i * 8, sx(0x8123_4000 + i));
        }
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed + 1, WIDGET);
        c.g[A2][0] = 5;
        c.g[A3][0] = wide(seed + 2, POPUP);
    }

    fn unwind(c: &mut Cpu, seed: u32, calls: u32) {
        if seed % 5 == 4 {
            let index = fakes::mix((seed ^ MAGIC) as u64) as u32 % calls;
            c.bus.write32(UNWIND_AT, index);
        }
    }

    fn save_result(c: &mut Cpu, body: GuestFn) {
        let ra = c.g[RA][0] as u32;
        body(c);
        if c.pc == ra {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! result_wrappers {
        ($old:ident, $new:ident, $oracle:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                save_result(c, $oracle);
            }
            fn $new(c: &mut Cpu) {
                save_result(c, $adapter);
            }
        };
    }

    // Missing/present and noncanonical-wide screens; a hash callback changes
    // the engine after its snapshot. Every external call can unwind.
    #[test]
    fn title_init_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00194778__generated,
            title_init_a,
            60,
            &|c, seed| {
                setup(c, seed, 0x0019_4778);
                c.bus.write32(MODE, 1);
                c.bus.write32(SELF + TITLE_TIMER, seed + 100);
                let screen = match seed % 4 {
                    0 => 0,
                    1 => SCREEN as u64,
                    2 => wide(seed + 1, SCREEN),
                    _ => 1u64 << 32,
                };
                c.bus.write64(SCREEN_RESULT, screen);
                unwind(c, seed, 5);
            },
        );
    }

    result_wrappers!(
        old_title_transition,
        new_title_transition,
        ssx3_ee::s02::f_001947f8__generated,
        title_transition_in_a
    );

    // Waiting, first/last tick, wrapped countdown; all missing/present widget
    // combinations, changed screen/vtable, signed this deltas and unwinds.
    #[test]
    fn title_transition_in_boundary() {
        fakes::boundary(
            old_title_transition,
            new_title_transition,
            96,
            &|c, seed| {
                setup(c, seed, 0x0019_47f8);
                c.bus.write32(MODE, 2);
                c.bus.write32(
                    global(c, TITLE_WAIT),
                    [0, 1, 2, u32::MAX][seed as usize % 4],
                );
                unwind(c, seed, 6);
            },
        );
    }

    // Both sides of the idle threshold, signed overflow, zero/negative lists,
    // inactive entries and activity in either column (including sticky found).
    // The base update mutates the timer and app pointer before the live reads.
    #[test]
    fn title_update_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_001948a8__generated,
            title_update_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x0019_48a8);
                c.bus.write32(MODE, 4);
                let timer = [0, 1798, 1799, 1800, 0x7fff_fffe, u32::MAX][seed as usize % 6];
                c.bus.write32(SELF + TITLE_TIMER, timer);
                c.bus.write32(global(c, APP), 0);
                c.bus.write32(global(c, ATTRACT_FLAGS), 0x8123_4000);
                for column in 0..2 {
                    let list = LISTS + column * 0x100 + 0x10;
                    let count = [0, 1, 3, u32::MAX][((seed / 6 + column) % 4) as usize];
                    c.bus.write32(list, count);
                    for i in 0..3 {
                        let active = u32::from((seed / 24 + column + i) % 4 == 0);
                        c.bus
                            .write32(list + i * LIST_ITEM_STRIDE + LIST_ITEM_ACTIVE, active);
                    }
                }
                if seed % 2 == 1 {
                    // Live typed inputs hold the pads; the guest words are stale.
                    for player in 0..2 {
                        let input = LISTS + player * 0x100;
                        c.object::<ssx3_game_base::input::Input>(input);
                        c.bus.write32(input, 0x1357_9bdf);
                        c.bus.write32(input + 4, 0x2468_ace0);
                    }
                }
                unwind(c, seed, 1);
            },
        );
    }

    // Match/miss, noncanonical-wide hash with matching low word, name mutation
    // during hashing, user-data callback observing the store, and both unwinds.
    #[test]
    fn title_widget_created_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00194988__generated,
            title_widget_created_a,
            48,
            &|c, seed| {
                setup(c, seed, 0x0019_4988);
                c.bus.write32(MODE, 8);
                c.bus.write32(
                    WIDGET + WIDGET_HASH,
                    if seed % 3 == 0 { 0x1234 } else { 0x8123_4000 },
                );
                c.bus.write32(WIDGET + WIDGET_ACTION, 0x1234_5678);
                if seed % 3 == 2 {
                    c.bus.write64(HASH_RESULTS, 0x0000_0000_8123_4000);
                }
                unwind(c, seed, 2);
            },
        );
    }

    // Ignored/wide events, null and noncanonical-wide next states. The factory
    // clobbers arguments and changes the engine before the state-stack lookup.
    #[test]
    fn title_widget_action_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_001949e0__generated,
            title_widget_action_a,
            64,
            &|c, seed| {
                setup(c, seed, 0x0019_49e0);
                c.g[A2][0] = [5, 6, 0x1_0000_0005, u64::MAX][seed as usize % 4];
                c.bus.write32(WIDGET + WIDGET_ACTION, 0x8123_4567);
                let result = match seed / 4 % 4 {
                    0 => 0,
                    1 => POPUP as u64,
                    2 => wide(seed + 1, POPUP),
                    _ => 1u64 << 32,
                };
                c.bus.write64(NEXT_RESULT, result);
                unwind(c, seed, 2);
            },
        );
    }

    result_wrappers!(
        old_title_notify,
        new_title_notify,
        ssx3_ee::s02::f_00194a48__generated,
        title_widget_notify_a
    );

    // Both results, negative and upper-only/noncanonical event values.
    #[test]
    fn title_widget_notify_boundary() {
        fakes::boundary_mapped(
            old_title_notify,
            new_title_notify,
            24,
            &|c, seed| {
                setup(c, seed, 0x0019_4a48);
                c.g[A2][0] = [0, 5, 6, 9, u64::MAX, 0x1_0000_0006][seed as usize % 6];
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_wrappers!(
        old_menu_ctor,
        new_menu_ctor,
        ssx3_ee::s02::f_00194a60__generated,
        main_menu_ctor_a
    );

    // Full-width this/engine, initialized base fields, override/clear writes,
    // full-width pointer result and base-constructor unwinding.
    #[test]
    fn main_menu_ctor_boundary() {
        fakes::boundary(old_menu_ctor, new_menu_ctor, 24, &|c, seed| {
            setup(c, seed, 0x0019_4a60);
            c.g[A1][0] = wide(seed + 1, ENGINE);
            unwind(c, seed, 1);
        });
    }

    // Five first-match branches, no match, a later match after hashing mutates
    // the widget's name, wide unequal hashes, and unwinds at each hash.
    #[test]
    fn main_menu_widget_created_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00194d18__generated,
            main_menu_widget_created_a,
            80,
            &|c, seed| {
                setup(c, seed, 0x0019_4d18);
                let mode = seed % 8;
                let name = if mode < 5 {
                    0x8123_4000 + mode
                } else {
                    0xfeed_beef
                };
                c.bus.write32(WIDGET + WIDGET_HASH, name);
                c.bus.write32(WIDGET + WIDGET_ACTION, 0xdead_beef);
                if mode == 6 {
                    c.bus.write32(MODE, 16);
                } else if mode == 7 {
                    c.bus.write32(WIDGET + WIDGET_HASH, 0x8123_4000);
                    c.bus.write64(HASH_RESULTS, 0x0000_0000_8123_4000);
                }
                unwind(c, seed, 5);
            },
        );
    }

    // Both input ports, four availability combinations, missing/present menu,
    // matching/nonmatching selection and signed count; callbacks replace the
    // engine/table and can mutate the count. Every call site can unwind.
    #[test]
    fn main_menu_update_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00194dd0__generated,
            main_menu_update_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x0019_4dd0);
                c.bus
                    .write32(MODE, 4 | 32 | if seed % 7 == 0 { 64 } else { 0 });
                c.bus.write8(SELF + MENU_PAD_COUNT, 0xff);
                c.bus
                    .write8(WIDGET + WIDGET_SELECTION, if seed % 2 == 0 { 2 } else { 1 });
                unwind(c, seed, 8);
            },
        );
    }

    result_wrappers!(
        old_menu_notify,
        new_menu_notify,
        ssx3_ee::s02::f_001952e8__generated,
        main_menu_widget_notify_a
    );

    // Continue/back/ignored events, null/nonzero advance word, and wide keys.
    #[test]
    fn main_menu_widget_notify_boundary() {
        fakes::boundary_mapped(
            old_menu_notify,
            new_menu_notify,
            32,
            &|c, seed| {
                setup(c, seed, 0x0019_52e8);
                c.g[A2][0] = [6, 9, 0, 0x1_0000_0006][seed as usize % 4];
                c.bus.write32(
                    SELF + MENU_ADVANCE,
                    [0, 1, 0x8000_0000, u32::MAX][(seed / 4 % 4) as usize],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    result_wrappers!(
        old_bonus_ctor,
        new_bonus_ctor,
        ssx3_ee::s02::f_00195498__generated,
        bonus_material_ctor_a
    );

    #[test]
    fn bonus_material_ctor_boundary() {
        fakes::boundary(old_bonus_ctor, new_bonus_ctor, 24, &|c, seed| {
            setup(c, seed, 0x0019_5498);
            c.g[A1][0] = wide(seed + 1, ENGINE);
            unwind(c, seed, 1);
        });
    }

    // Each destructor forwards all flag bits; the base observes the new vtable.
    #[test]
    fn title_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s04::f_001de6c8__generated,
            title_dtor_a,
            24,
            &|c, seed| {
                setup(c, seed, 0x001d_e6c8);
                c.g[A1][0] = wide(seed + 1, seed % 4);
                unwind(c, seed, 1);
            },
        );
    }

    #[test]
    fn main_menu_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s04::f_001de728__generated,
            main_menu_dtor_a,
            24,
            &|c, seed| {
                setup(c, seed, 0x001d_e728);
                c.g[A1][0] = wide(seed + 1, seed % 4);
                unwind(c, seed, 1);
            },
        );
    }

    result_wrappers!(
        old_title_ctor_2,
        new_title_ctor_2,
        ssx3_ee::s04::f_001de690__generated,
        title_ctor_2_a
    );

    #[test]
    fn title_ctor_2_boundary() {
        fakes::boundary(old_title_ctor_2, new_title_ctor_2, 24, &|c, seed| {
            setup(c, seed, 0x001d_e690);
            unwind(c, seed, 1);
        });
    }

    result_wrappers!(
        old_menu_ctor_2,
        new_menu_ctor_2,
        ssx3_ee::s04::f_001de6f0__generated,
        main_menu_ctor_2_a
    );

    #[test]
    fn main_menu_ctor_2_boundary() {
        fakes::boundary(old_menu_ctor_2, new_menu_ctor_2, 24, &|c, seed| {
            setup(c, seed, 0x001d_e6f0);
            unwind(c, seed, 1);
        });
    }

    fn render_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        if record[0] as u32 == SET_COLOR {
            // Only the real old value setter has become an internal native call.
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, record)
        }
    }

    // Missing widgets, signed pad counts, both mode branches and global flag
    // values. Virtual callbacks replace the table and color before live reads.
    // Compose the actual old color setter; retain every external observation.
    #[test]
    fn main_menu_render_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s02::f_00194bf0__generated,
            main_menu_render_a,
            128,
            &|c, seed| {
                setup(c, seed, 0x0019_4bf0);
                c.bus.write32(MODE, 128);
                c.bus
                    .write8(SELF + MENU_PAD_COUNT, [0, 1, 2, 0xff][seed as usize % 4]);
                c.bus
                    .write8(SELF + STATE_MODE, if seed / 4 % 2 == 0 { 0xc5 } else { 6 });
                c.bus.write32(global(c, MENU_GLOBAL), seed / 8 % 2);
                for i in 0..4 {
                    c.bus
                        .write32(WIDGET + WIDGET_COLOR + i * 4, 0x7fc0_0001 + i);
                }
                unwind(c, seed, 9);
            },
            render_map,
            &[],
        );
    }

    // Missing/present and upper-only screens; both ports and all availability
    // combinations. Reset/interface callbacks repoint live engine/app state;
    // their journal observes initialized fields and every call can unwind.
    #[test]
    fn main_menu_init_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00194aa8__generated,
            main_menu_init_a,
            100,
            &|c, seed| {
                setup(c, seed, 0x0019_4aa8);
                c.bus.write32(MODE, 1 | 32);
                c.bus.write64(
                    SCREEN_RESULT,
                    match seed % 4 {
                        0 => 0,
                        1 => SCREEN as u64,
                        2 => wide(seed + 1, SCREEN),
                        _ => 1u64 << 32,
                    },
                );
                c.bus.write32(SELF + MENU_ADVANCE, 0xdead_beef);
                c.bus.write8(SELF + MENU_CHEAT_COUNT, 0xff);
                c.bus.write32(RESET_WORD, 0xdead_beef);
                for i in 0..0x20 {
                    c.bus.write8(RULES + i, 0xa5);
                }
                unwind(c, seed, 17);
            },
        );
    }

    // Every event/action arm, online fallthrough, ignored/out-of-range/wide keys,
    // both next-state results, popup selection after callback mutation, signed
    // cheat thresholds/wrap, missing/present widgets and call-site unwinding.
    #[test]
    fn main_menu_widget_action_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00194ea8__generated,
            main_menu_widget_action_a,
            192,
            &|c, seed| {
                setup(c, seed, 0x0019_4ea8);
                let case = seed % 32;
                let event = match case {
                    1 => 4,
                    2 => 0x1_0000_0005,
                    3..=5 => 6,
                    6 | 27 => 7,
                    7..=11 | 26 | 28..=31 => 8,
                    _ => 5,
                };
                c.g[A2][0] = event;
                if case == 0 {
                    c.g[A1][0] = 0;
                }
                let action = match case {
                    12 => 11,
                    13 => 9,
                    14 | 22 | 25 => 22,
                    15 => 49,
                    16 => 5,
                    18 => 3,
                    19 => 50,
                    20 => 0x8000_0000,
                    21 => u32::MAX,
                    _ => 0,
                };
                c.bus.write32(WIDGET + WIDGET_ACTION, action);
                c.bus.write32(SELF + MENU_ADVANCE, seed / 32 % 2);
                c.bus
                    .write8(SELF + STATE_PLAYER, [0, 1, 0x80, 0xff][seed as usize % 4]);
                let count = match case {
                    7 => 5,
                    8 => 6,
                    9 => 7,
                    10 => 0x7f,
                    11 => 0xff,
                    _ => 8,
                };
                c.bus.write8(SELF + MENU_CHEAT_COUNT, count);
                let result = match case {
                    3 => 0,
                    5 => 1u64 << 32,
                    _ if seed / 32 % 2 == 0 => 0,
                    _ => wide(seed + 1, POPUP),
                };
                c.bus.write64(NEXT_RESULT, result);
                if matches!(case, 22 | 23 | 25) {
                    c.bus
                        .write32(MODE, 256 | 1024 | if case == 23 { 512 } else { 0 });
                }
                c.bus
                    .write32(FIND_MASK, if seed / 32 % 3 == 0 { 0 } else { 0xf });
                unwind(c, seed, 20);
            },
        );
    }

    // Ignored close/cancel/wide messages, absent/present/upper-only popup
    // answers, and all visibility combinations. Callbacks change the saved
    // item, player, screen and state vtable before their live reads; unwinds.
    #[test]
    fn main_menu_child_event_boundary() {
        fakes::boundary(
            ssx3_ee::s02::f_00195328__generated,
            main_menu_child_event_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x0019_5328);
                c.g[A2][0] = [22, 21, 0x1_0000_0016, 22][seed as usize % 4];
                c.bus.write64(
                    CHILD_RESULT,
                    match seed / 4 % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 1u64 << 32,
                        _ => u64::MAX,
                    },
                );
                c.bus.write32(FIND_MASK, seed / 4);
                unwind(c, seed, 15);
            },
        );
    }

    // This leaf intentionally leaves all volatile registers and RAM untouched.
    #[test]
    fn title_child_event_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s02::f_00194980__generated,
            title_child_event_a,
            12,
            &|c, seed| setup(c, seed, 0x0019_4980),
            fakes::kernel_map,
            &[],
        );
    }
}
