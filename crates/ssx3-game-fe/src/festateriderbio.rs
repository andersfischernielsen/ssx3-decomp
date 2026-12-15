//! Native rider-detail pages and uber-trick panel selection.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

mod state {
    pub const VTABLE: u32 = 0x08;
    pub const ID: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const INPUT_MASK: u32 = 0x15;
    pub const FLAGS: u32 = 0x1c;
    pub const SCREEN: u32 = 0x40;
    pub const PLAYER: u32 = 0x44;
    pub const TRICK_LIST: u32 = 0x48;
    pub const SELECTED_TRICK: u32 = 0x4c;
    pub const CHEAT_CHARACTERS: u32 = 0x50;
}

mod widget {
    pub const VTABLE: u32 = 0x08;
    pub const NAME_HASH: u32 = 0x0c;
    pub const ID: u32 = 0x18;
    pub const SHOW: u32 = 0x48;
}

mod popup {
    pub const KEYBOARD_MODE: u32 = 0x58;
    pub const ACCEPTED: u32 = 0x5c;
    pub const CHARACTER: u32 = 0x70;
    pub const CHARACTER_ACCEPTED: u32 = 0x74;
    pub const NAME: u32 = 0x74;
    pub const KEYBOARD_LAYOUT: u32 = 0x140;
}

mod engine {
    pub const OWNER: u32 = 0;
    pub const STACK: u32 = 0x18;
}

mod owner {
    pub const VTABLE: u32 = 0x04;
    pub const NEXT_STATE: u32 = 0x20;
    pub const PREVIOUS_STATE: u32 = 0x28;
}

mod player_interface {
    pub const VTABLE: u32 = 0x0c;
    pub const COMMIT: u32 = 0x08;
    pub const RESET: u32 = 0x10;
}

const APP: i32 = -0x848;
const APP_PROFILE: u32 = 0x7c;
const PROFILE_CHARACTERS: u32 = 0xb0;
const STR_HASH: u32 = 0x0031_7670;
const FIND_OBJECT: u32 = 0x0039_d860;
const SHOW_HALF_ALPHA: u32 = 0x0019_4498;
const UI_UPDATE: u32 = 0x0039_e510;
const PREVIEW_UPDATE: u32 = 0x0018_2ec0;
const UI_CTOR: u32 = 0x0039_e2a0;
const PLAYER_INPUT_MASK: u32 = 0x001a_1cd0;
const UI_DTOR: u32 = 0x0039_e390;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const PREVIEW_INIT: u32 = 0x0018_2db8;
const GET_BACKEND: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_CHARACTER: u32 = 0x0014_7488;
const SET_CHARACTER_VISIBLE: u32 = 0x001a_0570;
const SET_PREVIEW_CHARACTER: u32 = 0x001a_0508;
const GET_SOUND: u32 = 0x0028_b180;
const ENABLE_SOUND: u32 = 0x0028_f140;
const CHEAT_CHARACTER_COUNT: u32 = 0x0015_77a0;
const BASE_ACTIVATE: u32 = 0x0018_6518;
const UI_RENDER: u32 = 0x0039_e6b8;
const SET_ALT_CHARACTER: u32 = 0x0014_74a8;
const STRLEN: u32 = 0x0041_6810;
const SET_PLAYER_NAME: u32 = 0x0014_7138;
const PREVIEW_ACTIVE: u32 = 0x0018_31d0;
const ALLOC: u32 = 0x0031_7d70;
const KEYBOARD_CTOR: u32 = 0x001c_b030;
const KEYBOARD_SET_LIMIT: u32 = 0x001c_d088;
const KEYBOARD_SET_KEY: u32 = 0x001c_e3c8;
const KEYBOARD_SET_MODE: u32 = 0x001c_e408;
const PUSH_STATE: u32 = 0x0039_f290;
const GET_PLAYER_NAME: u32 = 0x0014_7170;
const KEYBOARD_SET_TEXT: u32 = 0x001c_b418;
const CHEAT_SELECT_CTOR: u32 = 0x0018_2220;
const SWITCH_STATE: u32 = 0x0039_f400;
const OPTIONS_CTOR: u32 = 0x0018_87a0;
const PUSH_SPECIAL: u32 = 0x0039_f320;
const RIDER_DETAIL_NAME: u32 = 0x0045_d870;
const CHEAT_WIDGET_NAME: u32 = 0x0045_d898;
const CHEAT_POPUP_NAME: u32 = 0x0045_d780;
const KEYBOARD_ALLOC_NAME: u32 = 0x0045_d8d8;
const CHEAT_ALLOC_NAME: u32 = 0x0045_d8e8;
const OPTIONS_ALLOC_NAME: u32 = 0x0045_d698;
const UBER_TRICK_VTABLE: u32 = 0x0046_ccc0;
const RIDER_DETAIL_DTOR_VTABLE: u32 = 0x0046_d0d0;

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

fn subobject(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

fn read(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn player(c: &mut Cpu, this: u64) -> u64 {
    c.lb(at(this, state::PLAYER))
}

// Keep whole pointer/handle results and all eight ABI arguments at legacy boundaries.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for (i, &argument) in args.iter().enumerate().skip(4) {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn method(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = read(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (subobject(object, delta as u32), target)
}

pub fn rider_detail_on_render(c: &mut Cpu, this: u64) -> Flow {
    if read(c, this, state::CHEAT_CHARACTERS) == 0 {
        let hash = call(c, STR_HASH, &[CHEAT_WIDGET_NAME as u64])?;
        let screen = read(c, this, state::SCREEN);
        let object = call(c, FIND_OBJECT, &[screen, hash])?;
        if object != 0 {
            call(c, SHOW_HALF_ALPHA, &[object])?;
        }
    }
    Ok(())
}

pub fn rider_detail_update(c: &mut Cpu, this: u64) -> Flow {
    call(c, UI_UPDATE, &[this])?;
    call(c, PREVIEW_UPDATE, &[this])?;
    Ok(())
}

pub fn uber_trick_ctor(c: &mut Cpu, this: u64, ui: u64, index: u64) -> Result<u64, Unwound> {
    let index = index as u8 as i8 as i64 as u64;
    call(c, UI_CTOR, &[this, ui])?;
    c.sw(at(this, state::ID), 0x12);
    c.sw(at(this, state::VTABLE), UBER_TRICK_VTABLE as u64);
    c.sb(at(this, state::PLAYER), index);
    let ui = read(c, this, state::ENGINE);
    let owner = read(c, ui, engine::OWNER);
    let mask = call(c, PLAYER_INPUT_MASK, &[owner, index])?;
    c.sb(at(this, state::INPUT_MASK), mask);
    c.sw(at(this, state::SELECTED_TRICK), 0);
    c.sw(at(this, state::CHEAT_CHARACTERS), 0);
    c.sw(at(this, state::TRICK_LIST), 0);
    Ok(this)
}

fn select_panel(c: &mut Cpu, this: u64, visibility: [u64; 4]) -> Flow {
    for (name, visible) in [0x0045_d900, 0x0045_d910, 0x0045_d920, 0x0045_d930]
        .into_iter()
        .zip(visibility)
    {
        let hash = call(c, STR_HASH, &[name])?;
        let screen = read(c, this, state::SCREEN);
        let object = call(c, FIND_OBJECT, &[screen, hash])?;
        if object != 0 {
            let (receiver, target) = method(c, object, widget::VTABLE, widget::SHOW);
            call(c, target, &[receiver, visible])?;
        }
    }
    Ok(())
}

pub fn uber_trick_select_left_panel(c: &mut Cpu, this: u64) -> Flow {
    select_panel(c, this, [0, 1, 1, 0])
}

pub fn uber_trick_select_right_panel(c: &mut Cpu, this: u64) -> Flow {
    select_panel(c, this, [1, 0, 0, 1])
}

pub fn rider_detail_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(at(this, state::VTABLE), RIDER_DETAIL_DTOR_VTABLE as u64);
    call(c, UI_DTOR, &[this, flags])?;
    Ok(())
}

pub fn rider_detail_init(c: &mut Cpu, this: u64) -> Flow {
    let ui = read(c, this, state::ENGINE);
    let hash = call(c, STR_HASH, &[RIDER_DETAIL_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[ui, this, hash, 0])?;
    c.sw(at(this, state::SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    call(c, PREVIEW_INIT, &[this])?;
    let backend = call(c, GET_BACKEND, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 1])?;
    let index = player(c, this);
    let character = call(c, GET_CHARACTER, &[interface, index])?;
    let (receiver, target) = method(
        c,
        interface,
        player_interface::VTABLE,
        player_interface::RESET,
    );
    call(c, target, &[receiver])?;

    let app_address = abi::r32(c, GP).wrapping_add(APP as u32);
    let app = c.lw(app_address);
    let index = player(c, this);
    let profile = read(c, app, APP_PROFILE);
    call(
        c,
        SET_CHARACTER_VISIBLE,
        &[subobject(profile, PROFILE_CHARACTERS), index, 0],
    )?;
    let app = c.lw(app_address);
    let index = player(c, this);
    let profile = read(c, app, APP_PROFILE);
    call(
        c,
        SET_PREVIEW_CHARACTER,
        &[subobject(profile, PROFILE_CHARACTERS), index, character, 0],
    )?;
    let sound = call(c, GET_SOUND, &[])?;
    call(c, ENABLE_SOUND, &[sound, 1])?;
    c.sw(at(this, state::CHEAT_CHARACTERS), 1);
    let backend = call(c, GET_BACKEND, &[])?;
    let rewards = call(c, GET_INTERFACE, &[backend, 0x0d])?;
    let index = player(c, this);
    let count = call(c, CHEAT_CHARACTER_COUNT, &[rewards, index, character])?;
    if count == 0 {
        c.sw(at(this, state::CHEAT_CHARACTERS), 0);
    }
    Ok(())
}

pub fn rider_detail_on_activate(c: &mut Cpu, this: u64, activation: u64) -> Flow {
    for (name, id) in [
        (0x0045_d888, 5),
        (0x0045_d898, 6),
        (0x0045_d8a8, 7),
        (0x0045_d8b8, 8),
        (0x0045_d8c8, 9),
    ] {
        let hash = call(c, STR_HASH, &[name])?;
        let screen = read(c, this, state::SCREEN);
        let object = call(c, FIND_OBJECT, &[screen, hash])?;
        if object != 0 {
            let (receiver, target) = method(c, object, widget::VTABLE, widget::SHOW);
            call(c, target, &[receiver, 1])?;
            c.sw(at(object, widget::ID), id);
        }
    }
    // The entry payload survives every widget callback as a whole register.
    call(c, BASE_ACTIVATE, &[this, activation])?;
    Ok(())
}

pub fn rider_detail_render(c: &mut Cpu, this: u64) -> Flow {
    call(c, UI_RENDER, &[this])?;
    Ok(())
}

pub fn rider_detail_on_child_event(c: &mut Cpu, this: u64, item: u64, message: u64) -> Flow {
    let backend = call(c, GET_BACKEND, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 1])?;
    if message != 0x16 {
        return Ok(());
    }
    let name = read(c, item, widget::NAME_HASH);
    let cheat_hash = call(c, STR_HASH, &[CHEAT_POPUP_NAME as u64])?;
    if name == cheat_hash {
        let accepted = read(c, item, popup::CHARACTER_ACCEPTED);
        let character = read(c, item, popup::CHARACTER);
        if accepted != 0 {
            let backend = call(c, GET_BACKEND, &[])?;
            let interface = call(c, GET_INTERFACE, &[backend, 1])?;
            let index = player(c, this);
            call(c, SET_ALT_CHARACTER, &[interface, index, character])?;
            let (receiver, target) = method(
                c,
                interface,
                player_interface::VTABLE,
                player_interface::COMMIT,
            );
            call(c, target, &[receiver])?;
        }
    } else if read(c, item, widget::NAME_HASH) == 0 {
        let accepted = read(c, item, popup::ACCEPTED);
        let name = subobject(item, popup::NAME);
        if accepted != 0 && call(c, STRLEN, &[name])? != 0 {
            let index = player(c, this);
            call(c, SET_PLAYER_NAME, &[interface, index, name])?;
            let (receiver, target) = method(
                c,
                interface,
                player_interface::VTABLE,
                player_interface::COMMIT,
            );
            call(c, target, &[receiver])?;
        }
    }
    call(c, PREVIEW_ACTIVE, &[this, 1])?;
    Ok(())
}

fn push_state(c: &mut Cpu, this: u64, next: u64, target: u32) -> Flow {
    let ui = read(c, this, state::ENGINE);
    call(c, target, &[subobject(ui, engine::STACK), next])?;
    Ok(())
}

fn open_keyboard(c: &mut Cpu, this: u64) -> Flow {
    let memory = call(c, ALLOC, &[0x444, KEYBOARD_ALLOC_NAME as u64, 0x100, 0])?;
    let ui = read(c, this, state::ENGINE);
    let keyboard = call(c, KEYBOARD_CTOR, &[memory, ui, this, 0, 0x0f])?;
    c.sw(at(keyboard, popup::KEYBOARD_LAYOUT), 0x37);
    call(c, KEYBOARD_SET_LIMIT, &[keyboard, 8])?;
    call(c, KEYBOARD_SET_KEY, &[keyboard, 0x4b, 1, 2])?;
    c.sw(at(keyboard, popup::KEYBOARD_MODE), 1);
    call(c, KEYBOARD_SET_MODE, &[keyboard, 1])?;
    for key in [0x0e, 0x27, 0x28, 0x34, 0x1a, 0x19, 0x35, 0x40, 0x41, 0x42] {
        call(c, KEYBOARD_SET_KEY, &[keyboard, key, 0, 2])?;
    }
    push_state(c, this, keyboard, PUSH_STATE)?;
    let backend = call(c, GET_BACKEND, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 1])?;
    let index = player(c, this);
    let name = call(c, GET_PLAYER_NAME, &[interface, index])?;
    call(c, KEYBOARD_SET_TEXT, &[keyboard, name])?;
    call(c, PREVIEW_ACTIVE, &[this, 0])?;
    Ok(())
}

fn open_cheat_characters(c: &mut Cpu, this: u64) -> Flow {
    let backend = call(c, GET_BACKEND, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 1])?;
    let index = player(c, this);
    let character = call(c, GET_CHARACTER, &[interface, index])?;
    let backend = call(c, GET_BACKEND, &[])?;
    let rewards = call(c, GET_INTERFACE, &[backend, 0x0d])?;
    let index = player(c, this);
    let count = call(c, CHEAT_CHARACTER_COUNT, &[rewards, index, character])?;
    if (count as i64) > 0 {
        let memory = call(c, ALLOC, &[0x1e4, CHEAT_ALLOC_NAME as u64, 0, 0])?;
        let index = player(c, this);
        let ui = read(c, this, state::ENGINE);
        let popup = call(c, CHEAT_SELECT_CTOR, &[memory, ui, this, index, character])?;
        let ui = read(c, this, state::ENGINE);
        let index = player(c, this);
        let owner = read(c, ui, engine::OWNER);
        let mask = call(c, PLAYER_INPUT_MASK, &[owner, index])?;
        c.sb(at(popup, state::INPUT_MASK), mask);
        push_state(c, this, popup, PUSH_STATE)?;
        call(c, PREVIEW_ACTIVE, &[this, 0])?;
    }
    Ok(())
}

pub fn rider_detail_on_widget_action(c: &mut Cpu, this: u64, item: u64, action: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match action {
        5 => {
            let id = read(c, item, widget::ID);
            match id {
                8 => open_keyboard(c, this)?,
                6 => open_cheat_characters(c, this)?,
                _ => {
                    let ui = read(c, this, state::ENGINE);
                    let owner = read(c, ui, engine::OWNER);
                    let (receiver, target) = method(c, owner, owner::VTABLE, owner::NEXT_STATE);
                    let next = call(c, target, &[receiver, this, id, owner])?;
                    if next != 0 {
                        push_state(c, this, next, SWITCH_STATE)?;
                    }
                }
            }
            // Opening either popup also hides the preview inside its branch.
            call(c, PREVIEW_ACTIVE, &[this, 0])?;
        }
        6 => {
            let ui = read(c, this, state::ENGINE);
            let id = read(c, item, widget::ID);
            let owner = read(c, ui, engine::OWNER);
            let (receiver, target) = method(c, owner, owner::VTABLE, owner::PREVIOUS_STATE);
            let next = call(c, target, &[receiver, this, id, owner])?;
            if next != 0 {
                push_state(c, this, next, SWITCH_STATE)?;
                call(c, PREVIEW_ACTIVE, &[this, 0])?;
            }
        }
        7 => {
            let memory = call(c, ALLOC, &[0x54, OPTIONS_ALLOC_NAME as u64, 0x100, 0])?;
            let ui = read(c, this, state::ENGINE);
            let options = call(c, OPTIONS_CTOR, &[memory, ui, 1])?;
            let flags = read(c, options, state::FLAGS);
            c.sw(at(options, state::FLAGS), (flags & !0x3f00) | 0x100);
            let ui = read(c, this, state::ENGINE);
            call(
                c,
                PUSH_SPECIAL,
                &[subobject(ui, engine::STACK), options, 0, 0],
            )?;
        }
        _ => {}
    }
    Ok(())
}

macro_rules! flow_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if $native(c $(, $arg)*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

flow_adapter!(on_render_a, rider_detail_on_render, this = 0);
flow_adapter!(update_a, rider_detail_update, this = 0);

fn ctor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let ui = abi::arg64(c, 1);
    let index = abi::arg64(c, 2);
    if let Ok(result) = uber_trick_ctor(c, this, ui, index) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

flow_adapter!(left_panel_a, uber_trick_select_left_panel, this = 0);
flow_adapter!(right_panel_a, uber_trick_select_right_panel, this = 0);

flow_adapter!(dtor_a, rider_detail_dtor, this = 0, flags = 1);
flow_adapter!(init_a, rider_detail_init, this = 0);
flow_adapter!(
    activate_a,
    rider_detail_on_activate,
    this = 0,
    activation = 1
);
flow_adapter!(render_a, rider_detail_render, this = 0);
flow_adapter!(
    child_event_a,
    rider_detail_on_child_event,
    this = 0,
    item = 1,
    message = 2
);
flow_adapter!(
    widget_action_a,
    rider_detail_on_widget_action,
    this = 0,
    item = 1,
    action = 2
);

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_3550, on_render_a, "cFEStateRiderDetail_OnRender"),
    (0x0018_35c8, update_a, "cFEStateRiderDetail_Update"),
    (0x0018_3a98, ctor_a, "cFEStateUberTrick_ctor"),
    (
        0x0018_3b08,
        left_panel_a,
        "cFEStateUberTrick_SelectLeftPanel",
    ),
    (
        0x0018_3c08,
        right_panel_a,
        "cFEStateUberTrick_SelectRightPanel",
    ),
    (0x001d_d8c8, dtor_a, "cFEStateRiderDetail_dtor"),
    (0x0018_32a8, init_a, "cFEStateRiderDetail_Init"),
    (0x0018_33d0, activate_a, "cFEStateRiderDetail_OnActivate"),
    (0x0018_35a8, render_a, "cFEStateRiderDetail_Render"),
    (
        0x0018_35f8,
        child_event_a,
        "cFEStateRiderDetail_OnChildEvent",
    ),
    (
        0x0018_3710,
        widget_action_a,
        "cFEStateRiderDetail_OnWidgetAction",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f040;
    const MAGIC: u32 = 0x6e12_0005;
    const THIS: u32 = DATA + 0x80000;
    const ITEM: u32 = THIS + 0x200;
    const ENGINE_A: u32 = THIS + 0x800;
    const ENGINE_B: u32 = THIS + 0x900;
    const ENGINE_C: u32 = THIS + 0xa00;
    const OWNER_A: u32 = THIS + 0xb00;
    const OWNER_B: u32 = THIS + 0xc00;
    const SCREEN_A: u32 = THIS + 0xd00;
    const SCREEN_B: u32 = THIS + 0xe00;
    const SCREEN_C: u32 = THIS + 0xf00;
    const OBJECTS: u32 = THIS + 0x1000;
    const INTERFACE_A: u32 = THIS + 0x1600;
    const INTERFACE_B: u32 = THIS + 0x1700;
    const APP_A: u32 = THIS + 0x1800;
    const APP_B: u32 = THIS + 0x1900;
    const PROFILE_A: u32 = THIS + 0x1a00;
    const PROFILE_B: u32 = THIS + 0x1b00;
    const UI_TABLE_A: u32 = THIS + 0x1c00;
    const INTERFACE_TABLE_A: u32 = THIS + 0x1e00;
    const INTERFACE_TABLE_B: u32 = THIS + 0x1e80;
    const OWNER_TABLE: u32 = THIS + 0x1f00;
    const POPUP: u32 = THIS + 0x2000;
    const ALLOCATION: u32 = THIS + 0x2500;
    const ENTRY: u32 = THIS + 0x2800;
    const CALL_COUNT: u32 = THIS + 0x2804;
    const LOOKUP_COUNT: u32 = THIS + 0x2808;
    const HASH_COUNT: u32 = THIS + 0x280c;
    const INTERFACE_COUNT: u32 = THIS + 0x2810;
    const SEED: u32 = THIS + 0x2814;
    const PRESENCE: u32 = THIS + 0x2818;
    const COUNT_ANSWER: u32 = THIS + 0x2820;
    const NEXT_ANSWER: u32 = THIS + 0x2828;
    const LENGTH_ANSWER: u32 = THIS + 0x2830;
    const SCREEN_ANSWER: u32 = THIS + 0x2838;
    const HASH_MUTATION: u32 = THIS + 0x2840;
    const RESULT: u32 = THIS + 0x2850;
    const CHARACTER_ANSWER: u32 = THIS + 0x2858;
    const UNWIND_AT: u32 = THIS + 0x2860;
    const NEW_HASH: u32 = THIS + 0x2864;
    const EXPECTED_ACTIVATION: u32 = THIS + 0x2870;
    const JOURNAL: u32 = THIS + 0x2c00;
    const CHEAT_HASH: u64 = 0xffff_ffff_8a12_bc34;
    const REAL_UI_TABLE: u32 = 0x0049_4bd8;
    const REAL_PLAYER_TABLE: u32 = 0x0045_ae28;
    const REAL_OWNER_TABLE: u32 = 0x0046_d810;
    const SHOW: u32 = 0x003a_4a88;
    const COMMIT: u32 = 0x0014_59b8;
    const RESET: u32 = 0x0014_5b20;
    const NEXT: u32 = 0x001a_0830;
    const PREVIOUS: u32 = 0x001a_16c0;

    macro_rules! gated_fakes {
        ($(($fake:ident, $module:ident, $slot:ident, $old:ident, $target:ident)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(
                            c,
                            fakes::prev_cell($fake),
                            ssx3_ee::$module::$old,
                        );
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    addr_of_mut!(ssx3_ee::$module::$slot),
                    $fake,
                    fakes::prev_cell($fake),
                );)*
            }
        };
    }

    gated_fakes!(
        (
            hash_f,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            STR_HASH
        ),
        (
            find_f,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            FIND_OBJECT
        ),
        (
            half_f,
            s02,
            OVERRIDE_00194498,
            f_00194498__generated,
            SHOW_HALF_ALPHA
        ),
        (
            update_f,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            UI_UPDATE
        ),
        (
            preview_update_f,
            s02,
            OVERRIDE_00182EC0,
            f_00182ec0__generated,
            PREVIEW_UPDATE
        ),
        (
            ctor_f,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            UI_CTOR
        ),
        (
            mask_f,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            PLAYER_INPUT_MASK
        ),
        (show_f, s13, OVERRIDE_003A4A88, f_003a4a88__generated, SHOW),
        (
            dtor_f,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            UI_DTOR
        ),
        (
            screen_f,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            CREATE_SCREEN
        ),
        (
            play_f,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            PLAY_FRAME
        ),
        (
            preview_init_f,
            s02,
            OVERRIDE_00182DB8,
            f_00182db8__generated,
            PREVIEW_INIT
        ),
        (
            backend_f,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            GET_BACKEND
        ),
        (
            interface_f,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            GET_INTERFACE
        ),
        (
            character_f,
            s01,
            OVERRIDE_00147488,
            f_00147488__generated,
            GET_CHARACTER
        ),
        (
            visible_f,
            s03,
            OVERRIDE_001A0570,
            f_001a0570__generated,
            SET_CHARACTER_VISIBLE
        ),
        (
            preview_character_f,
            s03,
            OVERRIDE_001A0508,
            f_001a0508__generated,
            SET_PREVIEW_CHARACTER
        ),
        (
            sound_f,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            GET_SOUND
        ),
        (
            enable_sound_f,
            s07,
            OVERRIDE_0028F140,
            f_0028f140__generated,
            ENABLE_SOUND
        ),
        (
            count_f,
            s01,
            OVERRIDE_001577A0,
            f_001577a0__generated,
            CHEAT_CHARACTER_COUNT
        ),
        (
            reset_f,
            s01,
            OVERRIDE_00145B20,
            f_00145b20__generated,
            RESET
        ),
        (
            activate_f,
            s02,
            OVERRIDE_00186518,
            f_00186518__generated,
            BASE_ACTIVATE
        ),
        (
            render_f,
            s13,
            OVERRIDE_0039E6B8,
            f_0039e6b8__generated,
            UI_RENDER
        ),
        (
            set_alt_f,
            s01,
            OVERRIDE_001474A8,
            f_001474a8__generated,
            SET_ALT_CHARACTER
        ),
        (
            strlen_f,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            STRLEN
        ),
        (
            set_name_f,
            s01,
            OVERRIDE_00147138,
            f_00147138__generated,
            SET_PLAYER_NAME
        ),
        (
            commit_f,
            s01,
            OVERRIDE_001459B8,
            f_001459b8__generated,
            COMMIT
        ),
        (
            preview_active_f,
            s02,
            OVERRIDE_001831D0,
            f_001831d0__generated,
            PREVIEW_ACTIVE
        ),
        (
            alloc_f,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            ALLOC
        ),
        (
            keyboard_f,
            s04,
            OVERRIDE_001CB030,
            f_001cb030__generated,
            KEYBOARD_CTOR
        ),
        (
            limit_f,
            s04,
            OVERRIDE_001CD088,
            f_001cd088__generated,
            KEYBOARD_SET_LIMIT
        ),
        (
            key_f,
            s04,
            OVERRIDE_001CE3C8,
            f_001ce3c8__generated,
            KEYBOARD_SET_KEY
        ),
        (
            mode_f,
            s04,
            OVERRIDE_001CE408,
            f_001ce408__generated,
            KEYBOARD_SET_MODE
        ),
        (
            push_f,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            PUSH_STATE
        ),
        (
            get_name_f,
            s01,
            OVERRIDE_00147170,
            f_00147170__generated,
            GET_PLAYER_NAME
        ),
        (
            text_f,
            s04,
            OVERRIDE_001CB418,
            f_001cb418__generated,
            KEYBOARD_SET_TEXT
        ),
        (
            cheat_ctor_f,
            s02,
            OVERRIDE_00182220,
            f_00182220__generated,
            CHEAT_SELECT_CTOR
        ),
        (
            switch_f,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            SWITCH_STATE
        ),
        (
            options_f,
            s02,
            OVERRIDE_001887A0,
            f_001887a0__generated,
            OPTIONS_CTOR
        ),
        (
            special_f,
            s13,
            OVERRIDE_0039F320,
            f_0039f320__generated,
            PUSH_SPECIAL
        ),
        (next_f, s03, OVERRIDE_001A0830, f_001a0830__generated, NEXT),
        (
            previous_f,
            s03,
            OVERRIDE_001A16C0,
            f_001a16c0__generated,
            PREVIOUS
        ),
    );

    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn app_global(c: &Cpu) -> u32 {
        abi::r32(c, GP).wrapping_add(APP as u32)
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < 48, "unbounded rider-detail fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let record = JOURNAL + n * 0x60;
        c.bus.write32(record, target);
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let argument_count = match target {
            GET_BACKEND | GET_SOUND => 0,
            CREATE_SCREEN
            | SET_PREVIEW_CHARACTER
            | KEYBOARD_SET_KEY
            | PUSH_SPECIAL
            | NEXT
            | PREVIOUS
            | ALLOC => 4,
            SET_ALT_CHARACTER
            | SET_PLAYER_NAME
            | CHEAT_CHARACTER_COUNT
            | PLAY_FRAME
            | SET_CHARACTER_VISIBLE
            | OPTIONS_CTOR => 3,
            FIND_OBJECT | UI_CTOR | PLAYER_INPUT_MASK | SHOW | UI_DTOR | GET_INTERFACE
            | GET_CHARACTER | ENABLE_SOUND | BASE_ACTIVATE | PREVIEW_ACTIVE
            | KEYBOARD_SET_LIMIT | KEYBOARD_SET_MODE | PUSH_STATE | GET_PLAYER_NAME
            | KEYBOARD_SET_TEXT | SWITCH_STATE => 2,
            KEYBOARD_CTOR | CHEAT_SELECT_CTOR => 5,
            _ => 1,
        };
        for i in 0..argument_count {
            c.bus.write64(record + 8 + 8 * i as u32, c.g[A0 + i][0]);
        }
        // The fifth arguments above explicitly record consumed t0. None of these
        // interfaces consumes incoming t1-t3 or f14-f15; all are clobbered below.
        if target == UI_DTOR {
            let vtable = c.bus.read32(THIS + state::VTABLE);
            c.bus.write32(record + 0x38, vtable);
        }
        if target == BASE_ACTIVATE {
            assert_eq!(
                c.g[A1][0],
                c.bus.read64(EXPECTED_ACTIVATION),
                "whole activation payload must survive widget callbacks",
            );
        }
        if matches!(
            target,
            KEYBOARD_SET_LIMIT | KEYBOARD_SET_MODE | PUSH_SPECIAL
        ) {
            let field = match target {
                KEYBOARD_SET_LIMIT => popup::KEYBOARD_LAYOUT,
                KEYBOARD_SET_MODE => popup::KEYBOARD_MODE,
                _ => state::FLAGS,
            };
            let value = c.bus.read32(POPUP + field);
            c.bus.write32(record + 0x38, value);
        }
        fakes::fake_call(c, target);
        let mut answer = 0x7654_3210_0000_0000 | target as u64;
        match target {
            STR_HASH => {
                let index = c.bus.read32(HASH_COUNT);
                c.bus.write32(HASH_COUNT, index + 1);
                answer = if entry == 0x0018_35f8 {
                    CHEAT_HASH
                } else {
                    0x1234_5678_8a00_0000 | index as u64
                };
                c.bus.write32(THIS + state::SCREEN, SCREEN_B);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                if c.bus.read32(HASH_MUTATION) != 0 {
                    let hash = c.bus.read32(NEW_HASH);
                    c.bus.write32(ITEM + widget::NAME_HASH, hash);
                }
            }
            FIND_OBJECT => {
                let index = c.bus.read32(LOOKUP_COUNT);
                c.bus.write32(LOOKUP_COUNT, index + 1);
                answer = if c.bus.read32(PRESENCE) & (1 << index) != 0 {
                    wide(OBJECTS + index * 0x100, seed + index)
                } else {
                    0
                };
                c.bus.write32(THIS + state::SCREEN, SCREEN_C);
            }
            UI_UPDATE | UI_CTOR => {
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                c.bus.write32(THIS + state::SCREEN, SCREEN_B);
            }
            SHOW => {
                c.bus.write32(THIS + state::SCREEN, SCREEN_A);
                let index = c.bus.read32(LOOKUP_COUNT);
                if index != 0 {
                    c.bus
                        .write32(OBJECTS + (index - 1) * 0x100 + widget::ID, 0xdead_beef);
                }
            }
            PLAYER_INPUT_MASK => {
                answer = 0xabcd_ef01_2345_67a5;
                c.bus.write32(THIS + state::ENGINE, ENGINE_C);
            }
            CREATE_SCREEN => {
                answer = c.bus.read64(SCREEN_ANSWER);
                c.bus.write32(THIS + state::ENGINE, ENGINE_C);
            }
            PREVIEW_INIT => {
                c.bus.write32(THIS + state::ENGINE, ENGINE_C);
                c.bus.write8(THIS + state::PLAYER, 0xff);
            }
            GET_BACKEND => answer = wide(APP_A, seed),
            GET_INTERFACE => {
                let index = c.bus.read32(INTERFACE_COUNT);
                c.bus.write32(INTERFACE_COUNT, index + 1);
                answer = wide(
                    if index % 2 == 0 {
                        INTERFACE_A
                    } else {
                        INTERFACE_B
                    },
                    seed + index,
                );
            }
            GET_CHARACTER => {
                answer = c.bus.read64(CHARACTER_ANSWER);
                c.bus.write8(THIS + state::PLAYER, 0x80);
                c.bus
                    .write32(INTERFACE_A + player_interface::VTABLE, INTERFACE_TABLE_B);
            }
            RESET => {
                let global = app_global(c);
                c.bus.write32(global, APP_A);
                c.bus.write8(THIS + state::PLAYER, 0xfd);
            }
            SET_CHARACTER_VISIBLE => {
                let global = app_global(c);
                c.bus.write32(global, APP_B);
                c.bus.write8(THIS + state::PLAYER, 0xfe);
            }
            SET_PREVIEW_CHARACTER => c.bus.write8(THIS + state::PLAYER, 0x7f),
            GET_SOUND => answer = wide(APP_B, seed),
            CHEAT_CHARACTER_COUNT => {
                answer = c.bus.read64(COUNT_ANSWER);
                c.bus.write32(THIS + state::ENGINE, ENGINE_A);
                c.bus.write8(THIS + state::PLAYER, 0x81);
            }
            SET_ALT_CHARACTER | SET_PLAYER_NAME => {
                c.bus
                    .write32(INTERFACE_A + player_interface::VTABLE, INTERFACE_TABLE_B);
                c.bus
                    .write32(INTERFACE_B + player_interface::VTABLE, INTERFACE_TABLE_B);
            }
            STRLEN => {
                answer = c.bus.read64(LENGTH_ANSWER);
                c.bus.write8(THIS + state::PLAYER, 0x82);
            }
            ALLOC => {
                answer = wide(ALLOCATION, seed);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                c.bus.write8(THIS + state::PLAYER, 0x83);
            }
            KEYBOARD_CTOR | CHEAT_SELECT_CTOR | OPTIONS_CTOR => {
                answer = wide(POPUP, seed + 1);
                c.bus.write32(THIS + state::ENGINE, ENGINE_C);
                c.bus.write8(THIS + state::PLAYER, 0x84);
            }
            PUSH_STATE => {
                c.bus.write32(THIS + state::ENGINE, ENGINE_A);
                c.bus.write8(THIS + state::PLAYER, 0x85);
            }
            GET_PLAYER_NAME => answer = wide(ITEM + popup::NAME, seed),
            NEXT | PREVIOUS => {
                answer = c.bus.read64(NEXT_ANSWER);
                c.bus.write32(THIS + state::ENGINE, ENGINE_C);
            }
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        for reg in 12..=15 {
            c.f[reg] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ reg as u64) as u32;
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn slot(c: &mut Cpu, table: u32, offset: u32, target: u32, delta: i16) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write32(table + offset + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x4000).step_by(4) {
            c.bus.write32(THIS + offset, rng.next_u32());
        }
        for field in [
            CALL_COUNT,
            HASH_COUNT,
            LOOKUP_COUNT,
            INTERFACE_COUNT,
            HASH_MUTATION,
        ] {
            c.bus.write32(field, 0);
        }
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(PRESENCE, seed & 0x1f);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write64(RESULT, 0);
        c.bus.write64(COUNT_ANSWER, 1);
        c.bus.write64(NEXT_ANSWER, 0);
        c.bus.write64(LENGTH_ANSWER, 4);
        c.bus.write64(SCREEN_ANSWER, SCREEN_A as u64);
        c.bus.write64(
            CHARACTER_ANSWER,
            [3, u64::MAX - 1, 0x1234_5678_0000_0007][seed as usize % 3],
        );
        c.bus.write32(THIS + state::ENGINE, ENGINE_A);
        c.bus.write32(THIS + state::SCREEN, SCREEN_A);
        c.bus.write32(THIS + state::CHEAT_CHARACTERS, 0);
        c.bus
            .write8(THIS + state::PLAYER, (seed.wrapping_mul(37)) as u8);
        c.bus.write32(THIS + widget::VTABLE, UI_TABLE_A);
        for (ui, owner) in [
            (ENGINE_A, OWNER_A),
            (ENGINE_B, OWNER_B),
            (ENGINE_C, OWNER_A),
        ] {
            c.bus.write32(ui + engine::OWNER, owner);
        }
        for owner in [OWNER_A, OWNER_B] {
            c.bus.write32(owner + owner::VTABLE, OWNER_TABLE);
        }
        for interface in [INTERFACE_A, INTERFACE_B] {
            c.bus
                .write32(interface + player_interface::VTABLE, INTERFACE_TABLE_A);
        }
        for i in 0..5 {
            c.bus
                .write32(OBJECTS + i * 0x100 + widget::VTABLE, UI_TABLE_A);
        }
        let delta = (seed as i16 % 5 - 2) * 4;
        for (offset, target) in [(widget::SHOW, SHOW)] {
            assert_eq!(c.bus.read32(REAL_UI_TABLE + offset + 4), target);
            slot(c, UI_TABLE_A, offset, target, delta);
        }
        for (offset, target) in [
            (player_interface::COMMIT, COMMIT),
            (player_interface::RESET, RESET),
        ] {
            assert_eq!(c.bus.read32(REAL_PLAYER_TABLE + offset + 4), target);
            slot(c, INTERFACE_TABLE_A, offset, target, delta);
            slot(c, INTERFACE_TABLE_B, offset, target, -delta + 4);
        }
        for (offset, target) in [(owner::NEXT_STATE, NEXT), (owner::PREVIOUS_STATE, PREVIOUS)] {
            assert_eq!(c.bus.read32(REAL_OWNER_TABLE + offset + 4), target);
            slot(c, OWNER_TABLE, offset, target, delta);
        }
        c.bus.write32(APP_A + APP_PROFILE, PROFILE_A);
        c.bus.write32(APP_B + APP_PROFILE, PROFILE_B);
        let global = app_global(c);
        c.bus.write32(global, APP_B);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(ITEM, seed + 1);
        c.g[A2][0] = 0;
    }

    fn boundary(old: GuestFn, new: GuestFn, entry: u32, seeds: u32, fixture: fn(&mut Cpu, u32)) {
        fakes::boundary(old, new, seeds, &|c, seed| {
            setup(c, seed, entry);
            fixture(c, seed);
        });
    }

    fn capture_old_ctor(c: &mut Cpu) {
        ssx3_ee::s02::f_00183a98__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn capture_new_ctor(c: &mut Cpu) {
        ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Flag set/clear, lookup missing/present, and each guest-call unwind.
    #[test]
    fn rider_detail_on_render_boundary() {
        boundary(
            ssx3_ee::s02::f_00183550__generated,
            on_render_a,
            0x0018_3550,
            24,
            |c, seed| {
                c.bus.write32(THIS + state::CHEAT_CHARACTERS, seed % 3);
                c.bus.write32(PRESENCE, (seed / 3) & 1);
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, (seed / 3) % 3);
                }
            },
        );
    }

    // Both calls, preserved whole `this`, and unwinds before/after the base update.
    #[test]
    fn rider_detail_update_boundary() {
        boundary(
            ssx3_ee::s02::f_001835c8__generated,
            update_a,
            0x0018_35c8,
            12,
            |c, seed| {
                if seed >= 6 {
                    c.bus.write32(UNWIND_AT, seed % 2);
                }
            },
        );
    }

    // Signed-byte indices, constructor-mutated engine, wide self/result, and both unwinds.
    #[test]
    fn uber_trick_ctor_boundary() {
        boundary(
            capture_old_ctor,
            capture_new_ctor,
            0x0018_3a98,
            24,
            |c, seed| {
                c.g[A1][0] = wide(ENGINE_A, seed + 1);
                c.g[A2][0] = [0, 0x7f, 0x80, 0xff, 0x100, 0x1234_5678_0000_0181][seed as usize % 6];
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, seed % 2);
                }
            },
        );
    }

    // All sixteen missing/present combinations, left visibility flags, live screens and deltas.
    #[test]
    fn uber_trick_select_left_panel_boundary() {
        boundary(
            ssx3_ee::s02::f_00183b08__generated,
            left_panel_a,
            0x0018_3b08,
            32,
            |c, seed| {
                if seed >= 16 {
                    c.bus.write32(UNWIND_AT, seed % 12);
                }
            },
        );
    }

    // The same lookup branches with the mirrored visibility flags.
    #[test]
    fn uber_trick_select_right_panel_boundary() {
        boundary(
            ssx3_ee::s02::f_00183c08__generated,
            right_panel_a,
            0x0018_3c08,
            32,
            |c, seed| {
                if seed >= 16 {
                    c.bus.write32(UNWIND_AT, seed % 12);
                }
            },
        );
    }

    // Every deletion-flag shape, write-before-call, and unwind.
    #[test]
    fn rider_detail_dtor_boundary() {
        boundary(
            ssx3_ee::s04::f_001dd8c8__generated,
            dtor_a,
            0x001d_d8c8,
            16,
            |c, seed| {
                c.g[A1][0] = [0, 1, 2, u64::MAX, 0x1234_5678_0000_0001][seed as usize % 5];
                if seed >= 8 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    // Missing/present/wide screens and zero/nonzero cheat count; all live player/profile loads.
    #[test]
    fn rider_detail_init_boundary() {
        boundary(
            ssx3_ee::s02::f_001832a8__generated,
            init_a,
            0x0018_32a8,
            48,
            |c, seed| {
                c.bus.write64(
                    SCREEN_ANSWER,
                    [0, SCREEN_A as u64, wide(SCREEN_B, 1), 0x1_0000_0000][seed as usize % 4],
                );
                c.bus.write64(
                    COUNT_ANSWER,
                    [0, 1, u64::MAX, 0x1_0000_0000][(seed / 4) as usize % 4],
                );
                if seed >= 16 {
                    c.bus.write32(UNWIND_AT, (seed - 16) % 16);
                }
            },
        );
    }

    // All thirty-two missing/present combinations; IDs follow show callbacks. Nonzero,
    // high-only and noncanonical whole-register activation payloads survive every callback.
    #[test]
    fn rider_detail_on_activate_boundary() {
        boundary(
            ssx3_ee::s02::f_001833d0__generated,
            activate_a,
            0x0018_33d0,
            48,
            |c, seed| {
                let activation =
                    [0, 5, 0x1_0000_0000, 0x1234_5678_0000_0009, u64::MAX][seed as usize % 5];
                c.g[A1][0] = activation;
                c.bus.write64(EXPECTED_ACTIVATION, activation);
                if seed >= 32 {
                    c.bus.write32(UNWIND_AT, seed - 32);
                }
            },
        );
    }

    // Wide receiver forwarding and unwind of the one render call.
    #[test]
    fn rider_detail_render_boundary() {
        boundary(
            ssx3_ee::s02::f_001835a8__generated,
            render_a,
            0x0018_35a8,
            12,
            |c, seed| {
                if seed >= 6 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    // Other message, rejected/accepted cheat popup, unrelated popup, rejected/empty/nonempty
    // keyboard, and hash mutation proving both the saved hash and the later live reload.
    #[test]
    fn rider_detail_on_child_event_boundary() {
        boundary(
            ssx3_ee::s02::f_001835f8__generated,
            child_event_a,
            0x0018_35f8,
            54,
            |c, seed| {
                let case = seed % 9;
                c.g[A2][0] = if case == 0 { 0x1_0000_0016 } else { 0x16 };
                c.bus.write32(
                    ITEM + widget::NAME_HASH,
                    match case {
                        1 | 2 | 8 => CHEAT_HASH as u32,
                        3 | 7 => 0x1020_3040,
                        _ => 0,
                    },
                );
                c.bus
                    .write32(ITEM + popup::CHARACTER_ACCEPTED, u32::from(case != 1));
                c.bus.write32(ITEM + popup::CHARACTER, 0xffff_ff83);
                c.bus.write32(ITEM + popup::ACCEPTED, u32::from(case != 4));
                c.bus.write64(LENGTH_ANSWER, u64::from(case != 5) * 7);
                if matches!(case, 7 | 8) {
                    c.bus.write32(HASH_MUTATION, 1);
                    c.bus
                        .write32(NEW_HASH, if case == 7 { 0 } else { 0x7654_3210 });
                }
                if seed >= 27 {
                    c.bus.write32(UNWIND_AT, (seed - 27) % 10);
                }
            },
        );
    }

    // Null item/unknown actions; keyboard; cheat count negative, zero, positive and wide;
    // next/previous states present/missing; options. Fifth constructor arguments are journaled.
    #[test]
    fn rider_detail_on_widget_action_boundary() {
        boundary(
            ssx3_ee::s02::f_00183710__generated,
            widget_action_a,
            0x0018_3710,
            96,
            |c, seed| {
                let case = seed % 16;
                let (action, id) = match case {
                    0 => (5, 8),
                    1 => (0, 8),
                    2 => (4, 8),
                    3 => (0x1_0000_0005, 8),
                    4 => (5, 8),
                    5..=9 => (5, 6),
                    10 => (5, 0x8000_0000),
                    11 => (5, 0xffff_ffff),
                    12 => (6, 0x7fff_ffff),
                    13 => (6, 0xffff_fffe),
                    14 => (7, 8),
                    _ => (8, 8),
                };
                c.g[A2][0] = action;
                if case == 0 {
                    c.g[A1][0] = 0;
                }
                c.bus.write32(ITEM + widget::ID, id);
                c.bus.write64(
                    COUNT_ANSWER,
                    match case {
                        5 => 0,
                        6 => u64::MAX,
                        7 => 1,
                        8 => 0x1_0000_0000,
                        9 => 0x8000_0000_0000_0001,
                        _ => 1,
                    },
                );
                c.bus.write64(
                    NEXT_ANSWER,
                    if matches!(case, 11 | 13) {
                        wide(POPUP, seed)
                    } else {
                        0
                    },
                );
                if seed >= 32 {
                    c.bus.write32(UNWIND_AT, (seed / 16 - 2) * 8 + seed % 8);
                }
            },
        );
    }
}
