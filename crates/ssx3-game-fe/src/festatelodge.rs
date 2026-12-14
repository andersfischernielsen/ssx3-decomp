//! Native lodge and rider-detail menu states.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

mod state {
    pub const VTABLE: u32 = 8;
    pub const ID: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const PAD_MASK: u32 = 0x15;
    pub const PAD: u32 = 0x14;
    pub const FLAGS: u32 = 0x1c;
    pub const SCREEN: u32 = 0x40;
    pub const PLAYER: u32 = 0x44;
    pub const CHARACTER: u32 = 0x48;
    pub const CHEAT_CHARACTERS: u32 = 0x48;
    pub const CHILD: u32 = 0x4c;
    pub const CHILD_ID: u32 = 0x50;
    pub const CHILD_PENDING: u32 = 0x54;
    pub const WIDGET_ACTION: u32 = 0x98;
}

mod widget {
    pub const VTABLE: u32 = 8;
    pub const ID: u32 = 0x18;
    pub const CREATION_HASH: u32 = 0x38;
    pub const ENABLE: u32 = 0x40;
    pub const SHOW: u32 = 0x48;
}

const HASH: u32 = 0x0031_7670;
const ADD_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_PLAYER_CHARACTER: u32 = 0x0014_7488;
const GET_LODGE_CHARACTER: u32 = 0x0014_74c8;
const GET_SOUND: u32 = 0x0028_b180;
const ENABLE_SOUND: u32 = 0x0028_f140;
const UI_CTOR: u32 = 0x0039_e2a0;
const PLAYER_PAD_MASK: u32 = 0x001a_1cd0;
const CHEAT_COUNT: u32 = 0x0015_77a0;
const FIND_OBJECT: u32 = 0x0039_d860;
const SHOW_HALF_ALPHA: u32 = 0x0019_4498;
const GET_LEVEL: u32 = 0x0014_6d98;
const SET_TEXT: u32 = 0x003a_1000;
const ALLOC: u32 = 0x0031_7d70;
const CONFIRM_CTOR: u32 = 0x001d_99c8;
const PUSH_STATE: u32 = 0x0039_f290;
const SWITCH_STATE: u32 = 0x0039_f400;
const SAVE_CTOR: u32 = 0x0018_eca0;
const GET_FRAME: u32 = 0x0039_c778;
const POP_STATE: u32 = 0x0039_f190;
const REPLACE_STATE: u32 = 0x0039_f4c0;
const PUSH_SPECIAL: u32 = 0x0039_f320;
const MESSAGE_ID: u32 = 0x0c;
const SAVE_OPERATION: u32 = 0x27c;
const ACTION_ENABLED: u32 = 0x0044_1af8;
const APP_GLOBAL: i32 = -0x848;
const APP_LOCALE: u32 = 0x8c;
const LOCALE_VTABLE: u32 = 4;
const LOOKUP_STRING_SLOT: u32 = 0x20;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STACK: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const CUSTOM_PREVIOUS_CODE: u32 = 0x0c;
const CUSTOM_NEXT: u32 = 0x20;
const SET_ALT_CHARACTER: u32 = 0x0014_74a8;
const SET_PLAYER_NAME: u32 = 0x0014_7138;
const STRLEN: u32 = 0x0041_6810;
const GET_RIDER_SLOT: u32 = 0x0014_6e98;
const GET_RIDER_CHARACTER: u32 = 0x0014_7398;
const CHARACTER_NAME: u32 = 0x0014_eec8;
const SET_ASCII: u32 = 0x003a_0c50;
const PLAYER_VTABLE: u32 = 0x0c;
const PLAYER_COMMIT: u32 = 8;
const POPUP_CHARACTER: u32 = 0x70;
const POPUP_CHARACTER_ACCEPTED: u32 = 0x74;
const POPUP_NAME_ACCEPTED: u32 = 0x5c;
const POPUP_NAME: u32 = 0x74;
const CUSTOM_PREVIOUS: u32 = 0x28;
const KEYBOARD_CTOR: u32 = 0x001c_b030;
const KEYBOARD_MAX_LENGTH: u32 = 0x001c_d088;
const KEYBOARD_KEY_ENABLED: u32 = 0x001c_e3c8;
const KEYBOARD_DIGITS_DISABLED: u32 = 0x001c_e408;
const KEYBOARD_SET_TEXT: u32 = 0x001c_b418;
const GET_PLAYER_NAME: u32 = 0x0014_7170;
const CHEAT_SELECT_CTOR: u32 = 0x0018_2220;
const KEYBOARD_CURRENT_KEY: u32 = 0x140;
const KEYBOARD_HAS_DELETE: u32 = 0x58;
const MEMSET: u32 = 0x003e_6448;
const GET_ATTRIBUTE: u32 = 0x0014_8158;
const ATTRIBUTE_IDS: u32 = 0x0047_80b0;
const ATTRIBUTE_BASE: u32 = 0x4c;
const ATTRIBUTE_LEVEL: u32 = 0x68;
const ATTRIBUTE_PURCHASES: u32 = 0x84;
const ATTRIBUTE_VTABLE: u64 = 0x0047_3908;
const LODGE_VTABLE: u64 = 0x0047_3aa8;
const BASE_VTABLE: u64 = 0x0046_d0d0;
const UI_DTOR: u32 = 0x0039_e390;
const LODGE_SCREEN_NAME: u64 = 0x004a_2318;
const DETAIL_SCREEN_NAME: u64 = 0x0046_ef20;
const CHEAT_WIDGET_NAME: u64 = 0x0046_ef70;
const LODGE_SELECTION: u32 = 0x0044_1b14;
const DETAIL_VTABLE: u64 = 0x0047_39d8;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn read(c: &mut Cpu, object: u64, offset: u32) -> u64 {
    c.lw(field(object, offset))
}

fn player(c: &mut Cpu, this: u64) -> u64 {
    c.lb(field(this, state::PLAYER))
}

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
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta)), target)
}

/// Held prototype: inherited a3 reaches unowned callbacks through 0x0014dd58
/// and 0x0028f140. Passing boundaries do not qualify those callback contracts.
pub fn lodge_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = read(c, this, state::ENGINE);
    let hash = call(c, HASH, &[LODGE_SCREEN_NAME])?;
    let screen = call(c, ADD_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, state::SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    let backend = call(c, GET_BE, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 1])?;
    let player = player(c, this);
    let character = call(c, GET_LODGE_CHARACTER, &[interface, player])?;
    c.sw(field(this, state::CHARACTER), character);
    c.sw(LODGE_SELECTION, 0);
    let sound = call(c, GET_SOUND, &[])?;
    call(c, ENABLE_SOUND, &[sound, 1])?;
    c.sw(field(this, state::CHILD_PENDING), 0);
    c.sw(field(this, state::CHILD_ID), 0x12);
    c.sw(field(this, state::CHILD), 0);
    Ok(())
}

pub fn lodge_on_widget_notify(key: u64) -> u64 {
    if (7..10).contains(&key) {
        0x100
    } else {
        0x101
    }
}

pub fn rider_detail_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, engine])?;
    c.sw(field(this, state::ID), 0x28);
    c.sw(field(this, state::VTABLE), DETAIL_VTABLE);
    c.sb(field(this, state::PLAYER), 0);
    let engine = read(c, this, state::ENGINE);
    let owner = read(c, engine, 0);
    let mask = call(c, PLAYER_PAD_MASK, &[owner, 0])?;
    c.sb(field(this, state::PAD_MASK), mask);
    Ok(this)
}

/// Held prototype: 0x0014dd58's inherited a3 reaches unowned callbacks.
pub fn rider_detail_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = read(c, this, state::ENGINE);
    let hash = call(c, HASH, &[DETAIL_SCREEN_NAME])?;
    let screen = call(c, ADD_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, state::SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    c.sw(field(this, state::CHEAT_CHARACTERS), 1);
    let backend = call(c, GET_BE, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 1])?;
    let index = player(c, this);
    let character = call(c, GET_PLAYER_CHARACTER, &[interface, index])?;
    let backend = call(c, GET_BE, &[])?;
    let rewards = call(c, GET_INTERFACE, &[backend, 0x0d])?;
    let index = player(c, this);
    if call(c, CHEAT_COUNT, &[rewards, index, character])? == 0 {
        c.sw(field(this, state::CHEAT_CHARACTERS), 0);
    }
    Ok(())
}

pub fn rider_detail_on_render(c: &mut Cpu, this: u64) -> Flow {
    if read(c, this, state::CHEAT_CHARACTERS) == 0 {
        let hash = call(c, HASH, &[CHEAT_WIDGET_NAME])?;
        let screen = read(c, this, state::SCREEN);
        let object = call(c, FIND_OBJECT, &[screen, hash])?;
        if object != 0 {
            call(c, SHOW_HALF_ALPHA, &[object])?;
        }
    }
    Ok(())
}

pub fn rider_detail_on_widget_notify(key: u64) -> u64 {
    if (8..10).contains(&key) {
        0x100
    } else {
        0x101
    }
}

/// Held prototype: 0x0014dd58's inherited a3 reaches unowned callbacks.
pub fn lodge_on_widget_created(c: &mut Cpu, object: u64) -> Flow {
    let key = read(c, object, widget::CREATION_HASH);
    for (name, id) in [
        (0x0046_edc0, 0),
        (0x0046_edd0, 1),
        (0x0046_ede0, 2),
        (0x0046_edf0, 3),
        (0x0046_ee00, 4),
        (0x0046_ee10, 5),
        (0x0046_ee20, 8),
        (0x0046_ee30, 6),
        (0x0046_ee40, 7),
    ] {
        if key == call(c, HASH, &[name])? {
            c.sw(field(object, widget::ID), id);
            if id == 7 {
                let (receiver, target) = method(c, object, widget::VTABLE, widget::ENABLE);
                call(c, target, &[receiver, 1])?;
                let (receiver, target) = method(c, object, widget::VTABLE, widget::SHOW);
                call(c, target, &[receiver, 0])?;
            }
            return Ok(());
        }
    }
    if key == call(c, HASH, &[0x0046_ee50])? {
        let backend = call(c, GET_BE, &[])?;
        let interface = call(c, GET_INTERFACE, &[backend, 1])?;
        let level = call(c, GET_LEVEL, &[interface, 0])? as i64;
        let name = match level {
            17..=18 => 0x0046_ee60,
            19..=20 => 0x0046_ee78,
            _ => 0x0046_ee90,
        };
        let id = call(c, HASH, &[name])?;
        call(c, SET_TEXT, &[object, id])?;
    }
    Ok(())
}

fn localized_text(c: &mut Cpu, name: u64) -> Result<u64, Unwound> {
    let app = c.lw(abi::r32(c, GP).wrapping_add(APP_GLOBAL as u32));
    let locale = read(c, app, APP_LOCALE);
    let table = read(c, locale, LOCALE_VTABLE);
    let delta = c.lh(field(table, LOOKUP_STRING_SLOT)) as u32;
    let receiver = sx((locale as u32).wrapping_add(delta));
    let hash = call(c, HASH, &[name])?;
    let target = c.lw(field(table, LOOKUP_STRING_SLOT + 4)) as u32;
    call(c, target, &[receiver, hash])
}

// The remaining nine-argument constructor consumes one outgoing stack word.
// Only that external ABI slot lives in guest memory.
fn confirm_popup(
    c: &mut Cpu,
    allocation: u64,
    engine: u64,
    parent: u64,
    text: u64,
) -> Result<u64, Unwound> {
    use ssx3_ee_rt::cpu::reg::SP;
    let stack = c.g[SP][0];
    let outgoing = (stack as u32).wrapping_sub(16);
    c.g[SP][0] = sx(outgoing);
    c.sw(outgoing, 0);
    let result = call(
        c,
        CONFIRM_CTOR,
        &[allocation, engine, parent, text, 0, 0, 0, 0],
    );
    c.g[SP][0] = stack;
    result
}

/// Held prototype: 0x0014dd58's inherited a3 reaches unowned callbacks.
pub fn lodge_on_widget_action(c: &mut Cpu, this: u64, object: u64, message: u64) -> Flow {
    if object == 0 || message != 5 {
        return Ok(());
    }
    let id = read(c, object, widget::ID);
    if c.lw(ACTION_ENABLED.wrapping_add((id as u32).wrapping_mul(4))) == 0 {
        return Ok(());
    }
    let backend = call(c, GET_BE, &[])?;
    call(c, GET_INTERFACE, &[backend, 4])?;
    let id = read(c, object, widget::ID);
    if id == 0 && read(c, this, state::CHILD) == 0 {
        let text = localized_text(c, 0x0046_eea8)?;
        let allocation = call(c, ALLOC, &[0xbfc, 0x0046_eec0, 0x100, 0])?;
        let engine = read(c, this, state::ENGINE);
        let popup = confirm_popup(c, allocation, engine, this, text)?;
        let engine = read(c, this, state::ENGINE);
        c.sw(field(this, state::CHILD_ID), 0x10);
        call(c, PUSH_STATE, &[sx(field(engine, ENGINE_STACK)), popup])?;
    } else {
        let id = read(c, object, widget::ID);
        if id == 6 && read(c, this, state::CHILD) == 0 {
            let text = localized_text(c, 0x0046_eed0)?;
            let allocation = call(c, ALLOC, &[0xbfc, 0x0046_eec0, 0x100, 0])?;
            let engine = read(c, this, state::ENGINE);
            let popup = confirm_popup(c, allocation, engine, this, text)?;
            let engine = read(c, this, state::ENGINE);
            c.sw(field(this, state::CHILD_ID), id);
            call(c, PUSH_STATE, &[sx(field(engine, ENGINE_STACK)), popup])?;
        } else if id == 8 {
            let engine = read(c, this, state::ENGINE);
            let custom = read(c, engine, ENGINE_CUSTOM);
            c.sw(field(custom, CUSTOM_PREVIOUS_CODE), 0x27);
            let allocation = call(c, ALLOC, &[0x280, 0x0046_eef0, 0, 0])?;
            let pad = c.lb(field(this, state::PAD));
            let engine = read(c, this, state::ENGINE);
            let mask = 1u32.wrapping_shl(pad as u32) & 0xff;
            let next = call(c, SAVE_CTOR, &[allocation, engine, 3, mask as u64])?;
            let engine = read(c, this, state::ENGINE);
            call(c, SWITCH_STATE, &[sx(field(engine, ENGINE_STACK)), next])?;
        } else {
            let hash = call(c, HASH, &[0x0046_e050])?;
            let screen = read(c, this, state::SCREEN);
            let frame = call(c, GET_FRAME, &[screen, hash])?;
            let screen = read(c, this, state::SCREEN);
            call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
            let engine = read(c, this, state::ENGINE);
            let id = read(c, object, widget::ID);
            let custom = read(c, engine, ENGINE_CUSTOM);
            let (receiver, target) = method(c, custom, CUSTOM_VTABLE, CUSTOM_NEXT);
            let next = call(c, target, &[receiver, this, id, custom])?;
            if next != 0 {
                let engine = read(c, this, state::ENGINE);
                call(c, SWITCH_STATE, &[sx(field(engine, ENGINE_STACK)), next])?;
            }
        }
    }
    Ok(())
}

/// Held prototype: its inherited-a3 callback proof depends on held 0x001f3a38.
pub fn lodge_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    match event {
        0x0f => {
            let id = read(c, this, state::CHILD_ID);
            c.sw(field(this, state::CHILD_PENDING), 1);
            if matches!(id, 6 | 0x10 | 0x11) {
                let engine = read(c, this, state::ENGINE);
                call(c, POP_STATE, &[sx(field(engine, ENGINE_STACK)), 1])?;
            }
        }
        0x10 => {
            let engine = read(c, this, state::ENGINE);
            c.sw(field(this, state::CHILD_PENDING), 0);
            call(c, POP_STATE, &[sx(field(engine, ENGINE_STACK)), 1])?;
            match read(c, this, state::CHILD_ID) {
                0x10 => {
                    let table = read(c, this, state::VTABLE);
                    c.sw(field(this, state::CHILD), 1);
                    let delta = c.lh(field(table, state::WIDGET_ACTION)) as u32;
                    let receiver = sx((this as u32).wrapping_add(delta));
                    let hash = call(c, HASH, &[0x0046_edc0])?;
                    let screen = read(c, this, state::SCREEN);
                    let object = call(c, FIND_OBJECT, &[screen, hash])?;
                    let target = c.lw(field(table, state::WIDGET_ACTION + 4)) as u32;
                    call(c, target, &[receiver, object, 5])?;
                }
                0x11 => {
                    c.sw(field(this, state::CHILD), 1);
                    let hash = call(c, HASH, &[0x0046_e050])?;
                    let screen = read(c, this, state::SCREEN);
                    let frame = call(c, GET_FRAME, &[screen, hash])?;
                    let screen = read(c, this, state::SCREEN);
                    call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
                    let engine = read(c, this, state::ENGINE);
                    let custom = read(c, engine, ENGINE_CUSTOM);
                    let (receiver, target) = method(c, custom, CUSTOM_VTABLE, CUSTOM_NEXT);
                    let next = call(c, target, &[receiver, this, 6, custom])?;
                    if next != 0 {
                        let engine = read(c, this, state::ENGINE);
                        call(c, REPLACE_STATE, &[sx(field(engine, ENGINE_STACK)), next])?;
                    }
                }
                _ => {}
            }
        }
        0x16 if read(c, child, MESSAGE_ID) == 0 && read(c, this, state::CHILD_PENDING) != 0 => {
            match read(c, this, state::CHILD_ID) {
                id @ (0x10 | 0x11) => {
                    let allocation = call(c, ALLOC, &[0x280, 0x0046_eef0, 0x100, 0])?;
                    let engine = read(c, this, state::ENGINE);
                    let mask = c.lbu(field(this, state::PAD_MASK));
                    let popup = call(c, SAVE_CTOR, &[allocation, engine, 3, mask])?;
                    let flags = read(c, popup, state::FLAGS);
                    c.sw(field(popup, SAVE_OPERATION), if id == 0x10 { 1 } else { 2 });
                    c.sw(field(popup, state::FLAGS), (flags & !0x3f00) | 0x100);
                    let engine = read(c, this, state::ENGINE);
                    call(
                        c,
                        PUSH_SPECIAL,
                        &[sx(field(engine, ENGINE_STACK)), popup, 0, 1],
                    )?;
                }
                6 => {
                    let text = localized_text(c, 0x0046_ef08)?;
                    let allocation = call(c, ALLOC, &[0xbfc, 0x0046_eec0, 0x100, 0])?;
                    let engine = read(c, this, state::ENGINE);
                    let popup = confirm_popup(c, allocation, engine, this, text)?;
                    let engine = read(c, this, state::ENGINE);
                    c.sw(field(this, state::CHILD_ID), 0x11);
                    call(c, PUSH_STATE, &[sx(field(engine, ENGINE_STACK)), popup])?;
                }
                _ => {}
            }
        }
        _ => {}
    }
    Ok(())
}

/// Held prototype: 0x0014dd58's inherited a3 reaches unowned callbacks.
pub fn rider_detail_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    let backend = call(c, GET_BE, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 1])?;
    if event != 0x16 {
        return Ok(());
    }
    let id = read(c, child, MESSAGE_ID);
    if id == call(c, HASH, &[0x0046_ef40])? {
        let accepted = read(c, child, POPUP_CHARACTER_ACCEPTED);
        let character = read(c, child, POPUP_CHARACTER);
        if accepted != 0 {
            let backend = call(c, GET_BE, &[])?;
            let interface = call(c, GET_INTERFACE, &[backend, 1])?;
            let index = player(c, this);
            call(c, SET_ALT_CHARACTER, &[interface, index, character])?;
            let (receiver, target) = method(c, interface, PLAYER_VTABLE, PLAYER_COMMIT);
            call(c, target, &[receiver])?;
        }
    } else if read(c, child, MESSAGE_ID) == 0 && read(c, child, POPUP_NAME_ACCEPTED) != 0 {
        let name = sx(field(child, POPUP_NAME));
        if call(c, STRLEN, &[name])? != 0 {
            let index = player(c, this);
            call(c, SET_PLAYER_NAME, &[interface, index, name])?;
            let (receiver, target) = method(c, interface, PLAYER_VTABLE, PLAYER_COMMIT);
            call(c, target, &[receiver])?;
        }
    }
    Ok(())
}

/// Held prototype: the 0x00146e98 call's inherited a2/a3 contract is unresolved.
/// Keep the passing boundary, but do not install this core until that ABI is proved.
pub fn rider_detail_on_widget_created(c: &mut Cpu, object: u64) -> Flow {
    let key = read(c, object, widget::CREATION_HASH);
    for (name, id) in [
        (0x0046_ef50, 9),
        (0x0046_ef60, 10),
        (0x0046_ef70, 11),
        (0x0046_ef80, 12),
        (0x0046_ef90, 13),
        (0x0046_efa0, 14),
        (0x0046_efb0, 15),
    ] {
        if key == call(c, HASH, &[name])? {
            c.sw(field(object, widget::ID), id);
            return Ok(());
        }
    }
    if key == call(c, HASH, &[0x0046_efc0])? {
        let backend = call(c, GET_BE, &[])?;
        let interface = call(c, GET_INTERFACE, &[backend, 1])?;
        let slot = call(c, GET_RIDER_SLOT, &[interface, 0])?;
        let character = call(c, GET_RIDER_CHARACTER, &[interface, slot])? as u8 as i8 as i64 as u64;
        let backend = call(c, GET_BE, &[])?;
        let characters = call(c, GET_INTERFACE, &[backend, 2])?;
        let name = call(c, CHARACTER_NAME, &[characters, character, 0])?;
        call(c, SET_ASCII, &[object, name])?;
    }
    Ok(())
}

/// Held prototype: 0x0014dd58's inherited a3 reaches unowned callbacks.
pub fn rider_detail_on_widget_action(c: &mut Cpu, this: u64, object: u64, message: u64) -> Flow {
    if object == 0 {
        return Ok(());
    }
    let next = match message {
        5 => {
            let id = read(c, object, widget::ID);
            if c.lw(ACTION_ENABLED.wrapping_add((id as u32).wrapping_mul(4))) == 0 {
                return Ok(());
            }
            if id == 14 {
                let allocation = call(c, ALLOC, &[0x444, 0x0046_efd0, 0x100, 0])?;
                let mask = c.lbu(field(this, state::PAD_MASK));
                let engine = read(c, this, state::ENGINE);
                let popup = call(c, KEYBOARD_CTOR, &[allocation, engine, this, 0, mask])?;
                c.sb(field(popup, state::PLAYER), 0);
                c.sw(field(popup, KEYBOARD_CURRENT_KEY), 0x37);
                call(c, KEYBOARD_MAX_LENGTH, &[popup, 8])?;
                call(c, KEYBOARD_KEY_ENABLED, &[popup, 0x4b, 1, 2])?;
                c.sw(field(popup, KEYBOARD_HAS_DELETE), 1);
                call(c, KEYBOARD_DIGITS_DISABLED, &[popup, 1])?;
                for key in [0x0e, 0x27, 0x28, 0x34, 0x1a, 0x19, 0x35, 0x40, 0x41, 0x42] {
                    call(c, KEYBOARD_KEY_ENABLED, &[popup, key, 0, 2])?;
                }
                let engine = read(c, this, state::ENGINE);
                call(c, PUSH_STATE, &[sx(field(engine, ENGINE_STACK)), popup])?;
                let backend = call(c, GET_BE, &[])?;
                let interface = call(c, GET_INTERFACE, &[backend, 1])?;
                let index = player(c, this);
                let name = call(c, GET_PLAYER_NAME, &[interface, index])?;
                call(c, KEYBOARD_SET_TEXT, &[popup, name])?;
                return Ok(());
            }
            if id == 11 {
                let backend = call(c, GET_BE, &[])?;
                let interface = call(c, GET_INTERFACE, &[backend, 1])?;
                let index = player(c, this);
                let character = call(c, GET_PLAYER_CHARACTER, &[interface, index])?;
                let backend = call(c, GET_BE, &[])?;
                let rewards = call(c, GET_INTERFACE, &[backend, 0x0d])?;
                let index = player(c, this);
                if (call(c, CHEAT_COUNT, &[rewards, index, character])? as i64) > 0 {
                    let allocation = call(c, ALLOC, &[0x1e4, 0x0046_efe0, 0, 0])?;
                    let engine = read(c, this, state::ENGINE);
                    let index = player(c, this);
                    let popup = call(
                        c,
                        CHEAT_SELECT_CTOR,
                        &[allocation, engine, this, index, character],
                    )?;
                    let engine = read(c, this, state::ENGINE);
                    call(c, PUSH_STATE, &[sx(field(engine, ENGINE_STACK)), popup])?;
                }
                return Ok(());
            }
            let hash = call(c, HASH, &[0x0046_e050])?;
            let screen = read(c, this, state::SCREEN);
            let frame = call(c, GET_FRAME, &[screen, hash])?;
            let screen = read(c, this, state::SCREEN);
            call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
            let engine = read(c, this, state::ENGINE);
            let id = read(c, object, widget::ID);
            let custom = read(c, engine, ENGINE_CUSTOM);
            let (receiver, target) = method(c, custom, CUSTOM_VTABLE, CUSTOM_NEXT);
            call(c, target, &[receiver, this, id, custom])?
        }
        6 => {
            let engine = read(c, this, state::ENGINE);
            let custom = read(c, engine, ENGINE_CUSTOM);
            let (receiver, target) = method(c, custom, CUSTOM_VTABLE, CUSTOM_PREVIOUS);
            call(c, target, &[receiver, this, 0, custom])?
        }
        _ => return Ok(()),
    };
    if next != 0 {
        let engine = read(c, this, state::ENGINE);
        call(c, SWITCH_STATE, &[sx(field(engine, ENGINE_STACK)), next])?;
    }
    Ok(())
}

/// Held prototype: 0x0014dd58's inherited a3 reaches unowned callbacks.
pub fn buy_attrib_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, engine])?;
    c.sw(field(this, state::ID), 0x29);
    c.sw(field(this, state::VTABLE), ATTRIBUTE_VTABLE);
    c.sb(field(this, state::PLAYER), 0);
    let engine = read(c, this, state::ENGINE);
    let owner = read(c, engine, ENGINE_CUSTOM);
    let mask = call(c, PLAYER_PAD_MASK, &[owner, 0])?;
    c.sb(field(this, state::PAD_MASK), mask);
    let backend = call(c, GET_BE, &[])?;
    let interface = call(c, GET_INTERFACE, &[backend, 3])?;
    call(c, MEMSET, &[sx(field(this, ATTRIBUTE_PURCHASES)), 0, 0x1c])?;
    for index in 0..7 {
        let attribute = c.lw(ATTRIBUTE_IDS + index * 4);
        let value = call(c, GET_ATTRIBUTE, &[interface, 0, attribute])?;
        let attribute = c.lw(ATTRIBUTE_IDS + index * 4);
        c.sw(field(this, ATTRIBUTE_BASE + index * 4), value);
        let value = call(c, GET_ATTRIBUTE, &[interface, 0, attribute])?;
        let level = ((value as u32 as i32 / 5) as i8) as i64 as u64;
        c.sw(field(this, ATTRIBUTE_LEVEL + index * 4), level);
    }
    Ok(this)
}

pub fn lodge_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, state::VTABLE), BASE_VTABLE);
    call(c, UI_DTOR, &[this, flags])?;
    Ok(())
}

pub fn rider_detail_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    lodge_dtor(c, this, flags)
}

pub fn lodge_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, 0])?;
    c.sw(field(this, state::VTABLE), LODGE_VTABLE);
    Ok(this)
}

pub fn rider_detail_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, 0])?;
    c.sw(field(this, state::VTABLE), DETAIL_VTABLE);
    Ok(this)
}

macro_rules! state_adapter {
    ($adapter:ident, $body:ident) => {
        fn $adapter(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let ra = c.g[RA][0];
            if $body(c, this).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
state_adapter!(lodge_init_a, lodge_init);
state_adapter!(detail_init_a, rider_detail_init);
state_adapter!(detail_render_a, rider_detail_on_render);

fn lodge_notify_a(c: &mut Cpu) {
    c.g[V0][0] = lodge_on_widget_notify(abi::arg64(c, 2));
    abi::ret(c);
}

fn detail_notify_a(c: &mut Cpu) {
    c.g[V0][0] = rider_detail_on_widget_notify(abi::arg64(c, 2));
    abi::ret(c);
}

fn detail_ctor_a(c: &mut Cpu) {
    let (this, engine) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = rider_detail_ctor(c, this, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn lodge_created_a(c: &mut Cpu) {
    let object = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if lodge_on_widget_created(c, object).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn lodge_action_a(c: &mut Cpu) {
    let (this, object, message) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if lodge_on_widget_action(c, this, object, message).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn lodge_child_a(c: &mut Cpu) {
    let (this, child, event) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if lodge_on_child_event(c, this, child, event).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn detail_child_a(c: &mut Cpu) {
    let (this, child, event) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if rider_detail_on_child_event(c, this, child, event).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn detail_created_a(c: &mut Cpu) {
    let object = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if rider_detail_on_widget_created(c, object).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn detail_action_a(c: &mut Cpu) {
    let (this, object, message) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if rider_detail_on_widget_action(c, this, object, message).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn buy_attrib_ctor_a(c: &mut Cpu) {
    let (this, engine) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = buy_attrib_ctor(c, this, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

macro_rules! dtor_adapter {
    ($adapter:ident, $body:ident) => {
        fn $adapter(c: &mut Cpu) {
            let (this, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
            let ra = c.g[RA][0];
            if $body(c, this, flags).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

dtor_adapter!(lodge_dtor_a, lodge_dtor);
dtor_adapter!(detail_dtor_a, rider_detail_dtor);

macro_rules! ctor_adapter {
    ($adapter:ident, $body:ident) => {
        fn $adapter(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let ra = c.g[RA][0];
            if let Ok(result) = $body(c, this) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

ctor_adapter!(lodge_ctor_2_a, lodge_ctor_2);
ctor_adapter!(detail_ctor_2_a, rider_detail_ctor_2);

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001f_3840,
        lodge_created_a,
        "cFEStateLodge_OnWidgetCreated",
    ),
    (0x001f_3a38, lodge_action_a, "cFEStateLodge_OnWidgetAction"),
    (0x001f_3cf0, lodge_child_a, "cFEStateLodge_OnChildEvent"),
    (0x001f_4050, detail_init_a, "cFEStateLodgeRiderDetail_Init"),
    (
        0x001f_4108,
        detail_child_a,
        "cFEStateLodgeRiderDetail_OnChildEvent",
    ),
    (
        0x001f_4400,
        detail_action_a,
        "cFEStateLodgeRiderDetail_OnWidgetAction",
    ),
    (0x001f_4728, buy_attrib_ctor_a, "cFEStateBuyAttrib_ctor"),
    (0x001f_3cc8, lodge_notify_a, "cFEStateLodge_OnWidgetNotify"),
    (0x001f_3ff8, detail_ctor_a, "cFEStateLodgeRiderDetail_ctor"),
    (
        0x001f_4380,
        detail_render_a,
        "cFEStateLodgeRiderDetail_OnRender",
    ),
    (
        0x001f_43d8,
        detail_notify_a,
        "cFEStateLodgeRiderDetail_OnWidgetNotify",
    ),
    (0x0022_0d70, lodge_dtor_a, "cFEStateLodge_dtor"),
    (0x0022_0dd0, detail_dtor_a, "cFEStateLodgeRiderDetail_dtor"),
    (0x0022_0d38, lodge_ctor_2_a, "cFEStateLodge_ctor_2"),
    (
        0x0022_0d98,
        detail_ctor_2_a,
        "cFEStateLodgeRiderDetail_ctor_2",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f120;
    const MAGIC: u32 = 0x6e13_0003;
    const THIS: u32 = DATA + 0x240000;
    const ITEM: u32 = THIS + 0x200;
    const ENGINE_A: u32 = THIS + 0x800;
    const ENGINE_B: u32 = THIS + 0x900;
    const OWNER: u32 = THIS + 0xa00;
    const SCREEN: u32 = THIS + 0xb00;
    const OBJECT: u32 = THIS + 0xc00;
    const INTERFACE: u32 = THIS + 0x1000;
    const SEED: u32 = THIS + 0x2000;
    const ENTRY: u32 = THIS + 0x2004;
    const CALL_COUNT: u32 = THIS + 0x2008;
    const UNWIND_AT: u32 = THIS + 0x200c;
    const SCREEN_ANSWER: u32 = THIS + 0x2010;
    const COUNT_ANSWER: u32 = THIS + 0x2018;
    const CHARACTER_ANSWER: u32 = THIS + 0x2020;
    const PRESENCE: u32 = THIS + 0x2028;
    const RESULT: u32 = THIS + 0x2030;
    const JOURNAL: u32 = THIS + 0x3000;
    const LEVEL_ANSWER: u32 = THIS + 0x2040;
    const UI_TABLE_A: u32 = THIS + 0x1800;
    const UI_TABLE_B: u32 = THIS + 0x1900;
    const ENABLE: u32 = 0x003a_4a68;
    const SHOW: u32 = 0x003a_4a88;
    const APP: u32 = THIS + 0x1100;
    const LOCALE: u32 = THIS + 0x1200;
    const LOCALE_TABLE: u32 = THIS + 0x1a00;
    const CUSTOM_TABLE: u32 = THIS + 0x1b00;
    const POPUP: u32 = THIS + 0x6000;
    const ALLOCATION: u32 = THIS + 0x8000;
    const NEXT_ANSWER: u32 = THIS + 0x2048;
    const MUTATED_ID: u32 = THIS + 0x2050;
    const LOOKUP: u32 = 0x0019_5eb8;
    const NEXT: u32 = 0x001a_0830;
    const STATE_TABLE: u32 = THIS + 0x1c00;
    const CHILD_ID_ANSWER: u32 = THIS + 0x2054;
    const LODGE_ACTION: u32 = 0x001f_3a38;
    const PLAYER_TABLE_A: u32 = THIS + 0x1d00;
    const PLAYER_TABLE_B: u32 = THIS + 0x1e00;
    const LENGTH_ANSWER: u32 = THIS + 0x2058;
    const HASH_CHILD_ID: u32 = THIS + 0x2060;
    const COMMIT: u32 = 0x0014_59b8;
    const PREVIOUS: u32 = 0x001a_16c0;
    const ATTRIBUTE_CALL_COUNT: u32 = THIS + 0x2064;

    macro_rules! gated_fakes {
        ($(($fake:ident, $module:ident, $slot:ident, $old:ident, $target:ident)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ssx3_ee::$module::$old);
                    }
                    fake(c, $target);
                }
            )*
            fn install_fakes() {
                $(fakes::hook(addr_of_mut!(ssx3_ee::$module::$slot), $fake, fakes::prev_cell($fake));)*
            }
        };
    }

    gated_fakes!(
        (hash_f, s10, OVERRIDE_00317670, f_00317670__generated, HASH),
        (
            screen_f,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            ADD_SCREEN
        ),
        (
            play_f,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            PLAY_FRAME
        ),
        (be_f, s01, OVERRIDE_0014DC80, f_0014dc80__generated, GET_BE),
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
            GET_PLAYER_CHARACTER
        ),
        (
            lodge_character_f,
            s01,
            OVERRIDE_001474C8,
            f_001474c8__generated,
            GET_LODGE_CHARACTER
        ),
        (
            sound_f,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            GET_SOUND
        ),
        (
            enable_f,
            s07,
            OVERRIDE_0028F140,
            f_0028f140__generated,
            ENABLE_SOUND
        ),
        (
            ctor_f,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            UI_CTOR
        ),
        (
            pad_f,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            PLAYER_PAD_MASK
        ),
        (
            count_f,
            s01,
            OVERRIDE_001577A0,
            f_001577a0__generated,
            CHEAT_COUNT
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
            level_f,
            s01,
            OVERRIDE_00146D98,
            f_00146d98__generated,
            GET_LEVEL
        ),
        (
            text_f,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            SET_TEXT
        ),
        (
            enabled_f,
            s13,
            OVERRIDE_003A4A68,
            f_003a4a68__generated,
            ENABLE
        ),
        (shown_f, s13, OVERRIDE_003A4A88, f_003a4a88__generated, SHOW),
        (
            lookup_f,
            s02,
            OVERRIDE_00195EB8,
            f_00195eb8__generated,
            LOOKUP
        ),
        (
            alloc_f,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            ALLOC
        ),
        (
            confirm_f,
            s04,
            OVERRIDE_001D99C8,
            f_001d99c8__generated,
            CONFIRM_CTOR
        ),
        (
            push_f,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            PUSH_STATE
        ),
        (
            switch_f,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            SWITCH_STATE
        ),
        (
            save_f,
            s02,
            OVERRIDE_0018ECA0,
            f_0018eca0__generated,
            SAVE_CTOR
        ),
        (
            frame_f,
            s13,
            OVERRIDE_0039C778,
            f_0039c778__generated,
            GET_FRAME
        ),
        (next_f, s03, OVERRIDE_001A0830, f_001a0830__generated, NEXT),
        (
            pop_f,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            POP_STATE
        ),
        (
            replace_f,
            s13,
            OVERRIDE_0039F4C0,
            f_0039f4c0__generated,
            REPLACE_STATE
        ),
        (
            special_f,
            s13,
            OVERRIDE_0039F320,
            f_0039f320__generated,
            PUSH_SPECIAL
        ),
        (
            lodge_action_f,
            s04,
            OVERRIDE_001F3A38,
            f_001f3a38__generated,
            LODGE_ACTION
        ),
        (
            set_alt_f,
            s01,
            OVERRIDE_001474A8,
            f_001474a8__generated,
            SET_ALT_CHARACTER
        ),
        (
            set_name_f,
            s01,
            OVERRIDE_00147138,
            f_00147138__generated,
            SET_PLAYER_NAME
        ),
        (
            strlen_f,
            s15,
            OVERRIDE_00416810,
            f_00416810__generated,
            STRLEN
        ),
        (
            rider_slot_f,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            GET_RIDER_SLOT
        ),
        (
            rider_character_f,
            s01,
            OVERRIDE_00147398,
            f_00147398__generated,
            GET_RIDER_CHARACTER
        ),
        (
            character_name_f,
            s01,
            OVERRIDE_0014EEC8,
            f_0014eec8__generated,
            CHARACTER_NAME
        ),
        (
            ascii_f,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            SET_ASCII
        ),
        (
            commit_f,
            s01,
            OVERRIDE_001459B8,
            f_001459b8__generated,
            COMMIT
        ),
        (
            keyboard_f,
            s04,
            OVERRIDE_001CB030,
            f_001cb030__generated,
            KEYBOARD_CTOR
        ),
        (
            max_length_f,
            s04,
            OVERRIDE_001CD088,
            f_001cd088__generated,
            KEYBOARD_MAX_LENGTH
        ),
        (
            key_f,
            s04,
            OVERRIDE_001CE3C8,
            f_001ce3c8__generated,
            KEYBOARD_KEY_ENABLED
        ),
        (
            digits_f,
            s04,
            OVERRIDE_001CE408,
            f_001ce408__generated,
            KEYBOARD_DIGITS_DISABLED
        ),
        (
            keyboard_text_f,
            s04,
            OVERRIDE_001CB418,
            f_001cb418__generated,
            KEYBOARD_SET_TEXT
        ),
        (
            get_name_f,
            s01,
            OVERRIDE_00147170,
            f_00147170__generated,
            GET_PLAYER_NAME
        ),
        (
            cheat_ctor_f,
            s02,
            OVERRIDE_00182220,
            f_00182220__generated,
            CHEAT_SELECT_CTOR
        ),
        (
            previous_f,
            s03,
            OVERRIDE_001A16C0,
            f_001a16c0__generated,
            PREVIOUS
        ),
        (
            memset_f,
            s14,
            OVERRIDE_003E6448,
            f_003e6448__generated,
            MEMSET
        ),
        (
            attribute_f,
            s01,
            OVERRIDE_00148158,
            f_00148158__generated,
            GET_ATTRIBUTE
        ),
        (
            dtor_f,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            UI_DTOR
        ),
    );

    fn wide(address: u32, seed: u32) -> u64 {
        [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3] | address as u64
    }

    fn fake(c: &mut Cpu, target: u32) {
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 64, "unbounded lodge fixture");
        c.bus.write32(CALL_COUNT, index + 1);
        let record = JOURNAL + index * 0x60;
        c.bus.write32(record, target);
        let count = match target {
            GET_BE | GET_SOUND => 0,
            ADD_SCREEN | ALLOC | SAVE_CTOR | NEXT | PREVIOUS | PUSH_SPECIAL
            | KEYBOARD_KEY_ENABLED => 4,
            KEYBOARD_CTOR | CHEAT_SELECT_CTOR => 5,
            CONFIRM_CTOR => 8,
            PLAY_FRAME | CHEAT_COUNT | LODGE_ACTION | SET_ALT_CHARACTER | SET_PLAYER_NAME
            | CHARACTER_NAME | MEMSET | GET_ATTRIBUTE => 3,
            GET_INTERFACE
            | GET_PLAYER_CHARACTER
            | GET_LODGE_CHARACTER
            | ENABLE_SOUND
            | UI_CTOR
            | PLAYER_PAD_MASK
            | FIND_OBJECT
            | GET_LEVEL
            | SET_TEXT
            | ENABLE
            | SHOW
            | LOOKUP
            | PUSH_STATE
            | SWITCH_STATE
            | GET_FRAME
            | POP_STATE
            | REPLACE_STATE
            | GET_RIDER_SLOT
            | GET_RIDER_CHARACTER
            | SET_ASCII
            | KEYBOARD_MAX_LENGTH
            | KEYBOARD_DIGITS_DISABLED
            | KEYBOARD_SET_TEXT
            | GET_PLAYER_NAME
            | UI_DTOR => 2,
            _ => 1,
        };
        for i in 0..count {
            c.bus.write64(record + 8 + i as u32 * 8, c.g[A0 + i][0]);
        }
        if target == CONFIRM_CTOR {
            let stack = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
            let argument = c.bus.read32(stack);
            c.bus.write32(record + 0x50, argument);
        }
        if target == PUSH_SPECIAL {
            let flags = c.bus.read32(POPUP + state::FLAGS);
            let operation = c.bus.read32(POPUP + SAVE_OPERATION);
            c.bus.write32(record + 0x50, flags);
            c.bus.write32(record + 0x54, operation);
        }
        if matches!(target, KEYBOARD_MAX_LENGTH | KEYBOARD_DIGITS_DISABLED) {
            let key = c.bus.read32(POPUP + KEYBOARD_CURRENT_KEY);
            let delete = c.bus.read32(POPUP + KEYBOARD_HAS_DELETE);
            let player = c.bus.read8(POPUP + state::PLAYER);
            c.bus.write32(record + 0x50, key);
            c.bus.write32(record + 0x54, delete);
            c.bus.write8(record + 0x58, player);
        }
        if target == UI_DTOR {
            let table = c.bus.read32(THIS + state::VTABLE);
            c.bus.write32(record + 0x50, table);
        }
        if target == GET_ATTRIBUTE {
            let query = c.bus.read32(ATTRIBUTE_CALL_COUNT);
            let index = query / 2;
            let base = c.bus.read32(THIS + ATTRIBUTE_BASE + index * 4);
            let level = c.bus.read32(THIS + ATTRIBUTE_LEVEL + index * 4);
            c.bus.write32(record + 0x50, base);
            c.bus.write32(record + 0x54, level);
        }
        let argument = c.g[A0][0];
        fakes::fake_call(c, target);
        let seed = c.bus.read32(SEED);
        let mut answer = wide(OBJECT, seed);
        match target {
            HASH => {
                answer = 0xffff_ffff_8a12_bc34;
                if matches!(c.bus.read32(ENTRY), 0x001f_3840 | 0x001f_4218) {
                    answer = sx(0x8a00_0000 | argument as u32);
                    c.bus.write32(ITEM + widget::CREATION_HASH, 0xdead_beef);
                }
                if c.bus.read32(ENTRY) == 0x001f_4108 {
                    let id = c.bus.read32(HASH_CHILD_ID);
                    c.bus.write32(ITEM + MESSAGE_ID, id);
                }
                c.bus.write32(THIS + state::SCREEN, SCREEN);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                if matches!(c.bus.read32(ENTRY), 0x001f_3a38 | 0x001f_3cf0) {
                    c.bus.write16(LOCALE_TABLE + LOOKUP_STRING_SLOT, 0x28);
                    c.bus.write32(LOCALE + LOCALE_VTABLE, UI_TABLE_B);
                    c.bus.write32(THIS + state::VTABLE, UI_TABLE_B);
                    c.bus.write16(STATE_TABLE + state::WIDGET_ACTION, 0x30);
                }
            }
            ADD_SCREEN => answer = c.bus.read64(SCREEN_ANSWER),
            GET_BE | GET_SOUND => answer = wide(OWNER, seed),
            GET_INTERFACE => {
                answer = wide(INTERFACE, seed);
                if c.bus.read32(ENTRY) == 0x001f_3a38 {
                    let id = c.bus.read32(MUTATED_ID);
                    c.bus.write32(ITEM + widget::ID, id);
                }
            }
            GET_PLAYER_CHARACTER | GET_LODGE_CHARACTER => {
                answer = c.bus.read64(CHARACTER_ANSWER);
                c.bus.write8(THIS + state::PLAYER, 0x81);
            }
            CHEAT_COUNT => answer = c.bus.read64(COUNT_ANSWER),
            FIND_OBJECT => {
                answer = if c.bus.read32(PRESENCE) != 0 {
                    wide(OBJECT, seed)
                } else {
                    0
                };
            }
            UI_CTOR => c.bus.write32(THIS + state::ENGINE, ENGINE_B),
            GET_LEVEL => answer = c.bus.read64(LEVEL_ANSWER),
            ENABLE => c.bus.write32(ITEM + widget::VTABLE, UI_TABLE_B),
            LOOKUP => answer = wide(OBJECT, seed),
            ALLOC => {
                answer = wide(ALLOCATION, seed);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                c.bus.write8(THIS + state::PAD, 0x1f);
            }
            CONFIRM_CTOR | SAVE_CTOR | KEYBOARD_CTOR | CHEAT_SELECT_CTOR => {
                answer = wide(POPUP, seed);
                c.bus.write32(THIS + state::ENGINE, ENGINE_A);
                c.bus.write8(THIS + state::PLAYER, 0x83);
            }
            GET_FRAME => {
                answer = 0x1234_5678_89ab_cdef;
                c.bus.write32(THIS + state::SCREEN, OBJECT);
            }
            PLAY_FRAME => {
                if matches!(c.bus.read32(ENTRY), 0x001f_3a38 | 0x001f_4400) {
                    c.bus.write32(ITEM + widget::ID, 4);
                }
            }
            NEXT | PREVIOUS => {
                answer = c.bus.read64(NEXT_ANSWER);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
            }
            POP_STATE => {
                let id = c.bus.read32(CHILD_ID_ANSWER);
                c.bus.write32(THIS + state::CHILD_ID, id);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
            }
            STRLEN => {
                answer = c.bus.read64(LENGTH_ANSWER);
                c.bus.write8(THIS + state::PLAYER, 0x82);
            }
            SET_ALT_CHARACTER | SET_PLAYER_NAME => {
                c.bus.write32(INTERFACE + PLAYER_VTABLE, PLAYER_TABLE_B);
            }
            GET_RIDER_SLOT => answer = 0x1234_5678_89ab_cdef,
            GET_RIDER_CHARACTER => answer = c.bus.read64(CHARACTER_ANSWER),
            CHARACTER_NAME => answer = wide(OBJECT, seed),
            GET_PLAYER_NAME => answer = wide(ITEM + POPUP_NAME, seed),
            PUSH_STATE => {
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                c.bus.write8(THIS + state::PLAYER, 0x84);
            }
            MEMSET => {
                for offset in 0..0x1c {
                    c.bus.write8(argument as u32 + offset, 0);
                }
                answer = argument;
            }
            GET_ATTRIBUTE => {
                let query = c.bus.read32(ATTRIBUTE_CALL_COUNT);
                c.bus.write32(ATTRIBUTE_CALL_COUNT, query + 1);
                let id = ATTRIBUTE_IDS + (query / 2) * 4;
                c.bus.write32(id, 0x8100_0000 | query);
                let values = [i32::MIN, -640, -639, -5, -4, 0, 4, 5, 639, 640, i32::MAX];
                answer = wide(values[(query + seed) as usize % values.len()] as u32, seed);
            }
            _ => {}
        }
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix((target as u64) << 32 ^ (index as u64) << 8 ^ i as u64);
        }
        for register in 12..=15 {
            c.f[register] =
                fakes::mix((target as u64) << 32 ^ (index as u64) << 8 ^ register as u64) as u32;
        }
        c.g[V0][0] = answer;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        for offset in (0..0x5000).step_by(4) {
            c.bus.write32(THIS + offset, rng.next_u32());
        }
        c.bus.write32(SEED, seed);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(PRESENCE, seed & 1);
        c.bus.write64(RESULT, 0);
        c.bus.write64(
            SCREEN_ANSWER,
            if seed & 1 == 0 { 0 } else { wide(SCREEN, seed) },
        );
        c.bus.write64(
            COUNT_ANSWER,
            [0, 1, 0x1234_5678_0000_0000][seed as usize % 3],
        );
        c.bus.write64(
            CHARACTER_ANSWER,
            [3, u64::MAX - 1, 0x1234_5678_0000_0007][seed as usize % 3],
        );
        c.bus.write64(LEVEL_ANSWER, 17);
        c.bus.write64(
            NEXT_ANSWER,
            [0, POPUP as u64, 0x1234_5678_0000_0000][seed as usize % 3],
        );
        c.bus.write32(MUTATED_ID, 1);
        c.bus.write32(CHILD_ID_ANSWER, 0x10);
        c.bus.write64(LENGTH_ANSWER, 4);
        c.bus.write32(HASH_CHILD_ID, 0);
        c.bus.write32(ATTRIBUTE_CALL_COUNT, 0);
        c.bus.write32(THIS + state::ENGINE, ENGINE_A);
        c.bus.write32(THIS + state::SCREEN, SCREEN);
        c.bus.write32(THIS + state::CHEAT_CHARACTERS, seed % 3);
        c.bus
            .write8(THIS + state::PLAYER, seed.wrapping_mul(37) as u8);
        c.bus.write32(ENGINE_A, OWNER);
        c.bus.write32(ENGINE_B, OWNER);
        c.bus.write32(THIS + state::CHILD, 0);
        c.bus.write32(INTERFACE + PLAYER_VTABLE, PLAYER_TABLE_A);
        for (table, delta) in [(PLAYER_TABLE_A, -8i16), (PLAYER_TABLE_B, 12)] {
            c.bus.write16(table + PLAYER_COMMIT, delta as u16);
            c.bus.write32(table + PLAYER_COMMIT + 4, COMMIT);
        }
        assert_eq!(c.bus.read32(0x0045_ae28 + PLAYER_COMMIT + 4), COMMIT);
        c.bus.write32(THIS + state::VTABLE, STATE_TABLE);
        c.bus
            .write16(STATE_TABLE + state::WIDGET_ACTION, (-4i16) as u16);
        c.bus
            .write32(STATE_TABLE + state::WIDGET_ACTION + 4, LODGE_ACTION);
        assert_eq!(
            c.bus.read32(0x0047_3aa8 + state::WIDGET_ACTION + 4),
            LODGE_ACTION
        );
        c.bus.write32(POPUP + state::FLAGS, rng.next_u32());
        c.bus.write32(OWNER + CUSTOM_VTABLE, CUSTOM_TABLE);
        c.bus.write16(CUSTOM_TABLE + CUSTOM_NEXT, (-4i16) as u16);
        c.bus.write32(CUSTOM_TABLE + CUSTOM_NEXT + 4, NEXT);
        assert_eq!(c.bus.read32(0x0046_d810 + CUSTOM_NEXT + 4), NEXT);
        c.bus.write16(CUSTOM_TABLE + CUSTOM_PREVIOUS, 8);
        c.bus.write32(CUSTOM_TABLE + CUSTOM_PREVIOUS + 4, PREVIOUS);
        assert_eq!(c.bus.read32(0x0046_d810 + CUSTOM_PREVIOUS + 4), PREVIOUS);
        let global = abi::r32(c, GP).wrapping_add(APP_GLOBAL as u32);
        c.bus.write32(global, APP);
        c.bus.write32(APP + APP_LOCALE, LOCALE);
        c.bus.write32(LOCALE + LOCALE_VTABLE, LOCALE_TABLE);
        c.bus
            .write16(LOCALE_TABLE + LOOKUP_STRING_SLOT, (-8i16) as u16);
        c.bus.write32(LOCALE_TABLE + LOOKUP_STRING_SLOT + 4, LOOKUP);
        assert_eq!(c.bus.read32(0x0046_bf98 + LOOKUP_STRING_SLOT + 4), LOOKUP);
        c.bus.write32(ITEM + widget::VTABLE, UI_TABLE_A);
        for (table, delta) in [(UI_TABLE_A, 4i16), (UI_TABLE_B, -4)] {
            for (offset, target) in [(widget::ENABLE, ENABLE), (widget::SHOW, SHOW)] {
                assert_eq!(c.bus.read32(0x0049_4bd8 + offset + 4), target);
                c.bus.write16(table + offset, delta as u16);
                c.bus.write32(table + offset + 4, target);
            }
        }
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(ITEM, seed + 1);
        c.g[A2][0] = 0;
    }

    fn boundary(old: GuestFn, typed: GuestFn, entry: u32, seeds: u32, fixture: fn(&mut Cpu, u32)) {
        let fixture_setup = |c: &mut Cpu, seed| {
            setup(c, seed, entry);
            fixture(c, seed);
        };
        if matches!(entry, 0x001f_3cc8 | 0x001f_43d8) {
            fakes::boundary_mapped(old, typed, seeds, &fixture_setup, fakes::kernel_map, &[]);
        } else {
            fakes::boundary(old, typed, seeds, &fixture_setup);
        }
    }

    // Missing/present screen, signed player, live engine mutation, and every call unwind.
    #[test]
    fn lodge_init_boundary() {
        boundary(
            ssx3_ee::s04::f_001f3790__generated,
            lodge_init_a,
            0x001f_3790,
            36,
            |c, seed| {
                if seed >= 18 {
                    c.bus.write32(UNWIND_AT, seed % 9);
                }
            },
        );
    }

    fn notify_fixture(c: &mut Cpu, seed: u32) {
        c.g[A2][0] = [0, 6, 7, 8, 9, 10, u64::MAX, 0x1234_5678_0000_0008][seed as usize % 8];
    }

    // Both range edges, unrelated messages, and whole-register comparisons.
    #[test]
    fn lodge_notify_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s04::f_001f3cc8__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            lodge_notify_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        boundary(old, new, 0x001f_3cc8, 16, notify_fixture);
    }

    fn ctor_old(c: &mut Cpu) {
        ssx3_ee::s04::f_001f3ff8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn ctor_new(c: &mut Cpu) {
        detail_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Constructor-mutated engine, full-width this/result, mask truncation, both unwinds.
    #[test]
    fn rider_detail_ctor_boundary() {
        boundary(ctor_old, ctor_new, 0x001f_3ff8, 18, |c, seed| {
            c.g[A1][0] = wide(ENGINE_A, seed);
            if seed >= 9 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
        });
    }

    // Missing screen still initializes; rewards zero/nonzero/wide truth and all unwinds.
    #[test]
    fn rider_detail_init_boundary() {
        boundary(
            ssx3_ee::s04::f_001f4050__generated,
            detail_init_a,
            0x001f_4050,
            36,
            |c, seed| {
                if seed >= 18 {
                    c.bus.write32(UNWIND_AT, seed % 9);
                }
            },
        );
    }

    // Flag zero/nonzero, missing/present widget, live screen reads and all unwinds.
    #[test]
    fn rider_detail_render_boundary() {
        boundary(
            ssx3_ee::s04::f_001f4380__generated,
            detail_render_a,
            0x001f_4380,
            24,
            |c, seed| {
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, seed % 3);
                }
            },
        );
    }

    // Both range edges and noncanonical whole-register message values.
    #[test]
    fn rider_detail_notify_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s04::f_001f43d8__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            detail_notify_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        boundary(old, new, 0x001f_43d8, 16, notify_fixture);
    }

    // Every name, unmatched name, cached hash mutation, live virtual-table delta,
    // all level thresholds (including wide signed levels), and bounded unwinding.
    #[test]
    fn lodge_widget_created_boundary() {
        boundary(
            ssx3_ee::s04::f_001f3840__generated,
            lodge_created_a,
            0x001f_3840,
            72,
            |c, seed| {
                let choice = seed % 18;
                let name = if choice < 9 {
                    0x0046_edc0 + choice * 0x10
                } else {
                    0x0046_ee50
                };
                c.bus.write32(
                    ITEM + widget::CREATION_HASH,
                    if choice == 17 {
                        0xdead_beef
                    } else {
                        0x8a00_0000 | name
                    },
                );
                c.bus.write64(
                    LEVEL_ANSWER,
                    [16, 17, 18, 19, 20, 21, u64::MAX, 0x1234_5678_0000_0012]
                        [choice.saturating_sub(9) as usize % 8],
                );
                if seed >= 54 {
                    c.bus.write32(UNWIND_AT, seed % 15);
                }
            },
        );
    }

    // Null/widget/message/table guards; both confirmations; pending child; save
    // with wrapped pad shifts; ordinary navigation; whole next handles; callback
    // mutations; all eight constructor register words and its ninth stack word.
    #[test]
    fn lodge_widget_action_boundary() {
        boundary(
            ssx3_ee::s04::f_001f3a38__generated,
            lodge_action_a,
            0x001f_3a38,
            72,
            |c, seed| {
                let choice = seed % 12;
                let id = [0, 6, 8, 1, 0, 6, 2, 3, 4, 5, 7, 0][choice as usize];
                c.g[A2][0] = if choice == 10 {
                    0x1234_5678_0000_0005
                } else {
                    5
                };
                if choice == 11 {
                    c.g[A1][0] = 0;
                }
                c.bus.write32(ITEM + widget::ID, (id + 1) % 9);
                c.bus.write32(MUTATED_ID, id);
                if choice == 7 {
                    c.bus.write32(ACTION_ENABLED + ((id + 1) % 9) * 4, 0);
                }
                c.bus.write32(
                    THIS + state::CHILD,
                    if choice == 4 || choice == 5 { POPUP } else { 0 },
                );
                c.bus.write8(
                    THIS + state::PAD,
                    [0, 7, 8, 31, 32, 0xff][seed as usize % 6],
                );
                if seed >= 48 {
                    c.bus.write32(UNWIND_AT, seed % 9);
                }
            },
        );
    }

    // Every event; all pending/child-id branches; message guards; save modes 1/2;
    // post-pop state mutation; cached dispatch receiver; missing/present widget;
    // null/full-width replacement handles, confirmation ABI and each call unwind.
    #[test]
    fn lodge_child_event_boundary() {
        boundary(
            ssx3_ee::s04::f_001f3cf0__generated,
            lodge_child_a,
            0x001f_3cf0,
            96,
            |c, seed| {
                let choice = seed % 24;
                let event =
                    [0x0f, 0x10, 0x15, 0x16, 0x16, 0x1234_5678_0000_0010][choice as usize / 4];
                let id = [6, 0x10, 0x11, 0xffff_ffff][choice as usize % 4];
                c.g[A2][0] = event;
                c.bus
                    .write32(ITEM + MESSAGE_ID, if choice == 16 { 1 } else { 0 });
                c.bus.write32(THIS + state::CHILD_ID, id);
                c.bus.write32(
                    CHILD_ID_ANSWER,
                    if event == 0x10 {
                        [0x10, 0x11, 6, 0xffff_ffff][choice as usize % 4]
                    } else {
                        id
                    },
                );
                c.bus.write64(
                    NEXT_ANSWER,
                    [0, POPUP as u64, 0x1234_5678_0000_0000][(seed / 24) as usize % 3],
                );
                c.bus.write32(
                    THIS + state::CHILD_PENDING,
                    if choice == 17 { 0 } else { 1 },
                );
                c.bus.write8(THIS + state::PAD_MASK, 0x81);
                if seed >= 72 {
                    c.bus.write32(UNWIND_AT, seed % 9);
                }
            },
        );
    }

    // Ignored/wide events still acquire the backend; accepted/rejected character;
    // cached popup id plus reloaded id after hashing; canceled/empty/nonempty/wide
    // name lengths; signed player, live commit table and every call unwind.
    #[test]
    fn rider_detail_child_event_boundary() {
        boundary(
            ssx3_ee::s04::f_001f4108__generated,
            detail_child_a,
            0x001f_4108,
            48,
            |c, seed| {
                let choice = seed % 8;
                c.g[A2][0] = if choice == 6 {
                    0x1234_5678_0000_0016
                } else if choice == 7 {
                    0x15
                } else {
                    0x16
                };
                c.bus.write32(
                    ITEM + MESSAGE_ID,
                    if choice < 2 { 0x8a12_bc34 } else { 0x1234_5678 },
                );
                c.bus
                    .write32(HASH_CHILD_ID, if choice == 5 { 7 } else { 0 });
                c.bus.write32(ITEM + POPUP_CHARACTER, 0xffff_ff81);
                c.bus.write32(ITEM + POPUP_CHARACTER_ACCEPTED, choice & 1);
                c.bus
                    .write32(ITEM + POPUP_NAME_ACCEPTED, if choice == 2 { 0 } else { 1 });
                c.bus.write64(
                    LENGTH_ANSWER,
                    if choice == 3 {
                        0
                    } else if choice == 4 {
                        0x1234_5678_0000_0000
                    } else {
                        4
                    },
                );
                if seed >= 32 {
                    c.bus.write32(UNWIND_AT, seed % 7);
                }
            },
        );
    }

    // All ids plus display-name and unmatched widgets; cached creation hash,
    // full-width slot forwarding, signed-byte character conversion and unwinds.
    #[test]
    fn rider_detail_widget_created_boundary() {
        boundary(
            ssx3_ee::s04::f_001f4218__generated,
            detail_created_a,
            0x001f_4218,
            36,
            |c, seed| {
                let choice = seed % 9;
                c.bus.write32(
                    ITEM + widget::CREATION_HASH,
                    if choice == 8 {
                        0xdead_beef
                    } else {
                        0x8a00_0000 | (0x0046_ef50 + choice * 0x10)
                    },
                );
                c.bus.write64(
                    CHARACTER_ANSWER,
                    [0x7f, 0x80, 0xff, 0x1234_5678_0000_0181][seed as usize % 4],
                );
                if seed >= 27 {
                    c.bus.write32(UNWIND_AT, seed % 16);
                }
            },
        );
    }

    // Null/unknown/wide messages; disabled widget; keyboard (all ten disabled
    // keys); cheat counts negative/zero/positive/wide signed; fifth constructor
    // arguments; next/back handles, post-animation id mutation and every unwind.
    #[test]
    fn rider_detail_widget_action_boundary() {
        boundary(
            ssx3_ee::s04::f_001f4400__generated,
            detail_action_a,
            0x001f_4400,
            126,
            |c, seed| {
                let choice = if (84..105).contains(&seed) {
                    0
                } else if (105..114).contains(&seed) {
                    4
                } else if (114..120).contains(&seed) {
                    12
                } else if seed >= 120 {
                    6
                } else {
                    seed % 14
                };
                c.g[A2][0] =
                    [5, 5, 5, 5, 5, 5, 6, 6, 7, 0x1234_5678_0000_0005, 5, 5, 5, 5][choice as usize];
                c.bus.write32(
                    ITEM + widget::ID,
                    if choice == 0 {
                        14
                    } else if choice < 6 {
                        11
                    } else {
                        9
                    },
                );
                c.bus.write64(
                    COUNT_ANSWER,
                    [
                        1,
                        0,
                        u64::MAX,
                        1,
                        0x1234_5678_0000_0000,
                        0x8000_0000_0000_0001,
                    ][choice as usize % 6],
                );
                if choice == 10 {
                    c.bus.write32(ACTION_ENABLED + 9 * 4, 0);
                }
                if choice == 11 {
                    c.g[A1][0] = 0;
                }
                if seed >= 84 {
                    let unwind = if seed < 105 {
                        seed - 84
                    } else if seed < 114 {
                        seed - 105
                    } else if seed < 120 {
                        seed - 114
                    } else {
                        (seed - 120) % 2
                    };
                    c.bus.write32(UNWIND_AT, unwind);
                }
            },
        );
    }

    // Seven attributes, independent queries, table mutation between queries,
    // exact signed division and byte truncation, output order, wide result,
    // constructor-mutated engine, and every external-call unwind.
    #[test]
    fn buy_attrib_ctor_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s04::f_001f4728__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            buy_attrib_ctor_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        boundary(old, new, 0x001f_4728, 40, |c, seed| {
            c.g[A1][0] = wide(ENGINE_A, seed);
            if seed >= 20 {
                c.bus.write32(UNWIND_AT, seed % 19);
            }
        });
    }

    fn destructor_fixture(c: &mut Cpu, seed: u32) {
        c.g[A1][0] = [0, 1, 2, u64::MAX, 0x1234_5678_0000_0001][seed as usize % 5];
        if seed >= 5 {
            c.bus.write32(UNWIND_AT, 0);
        }
    }

    // Whole flags and self, base vtable visible to destructor, return and unwind.
    #[test]
    fn lodge_dtor_boundary() {
        boundary(
            ssx3_ee::s05::f_00220d70__generated,
            lodge_dtor_a,
            0x0022_0d70,
            10,
            destructor_fixture,
        );
    }

    // Same destructor interface on the rider-detail concrete state.
    #[test]
    fn rider_detail_dtor_boundary() {
        boundary(
            ssx3_ee::s05::f_00220dd0__generated,
            detail_dtor_a,
            0x0022_0dd0,
            10,
            destructor_fixture,
        );
    }

    // Null engine replaces caller payload; full-width result; call unwind.
    #[test]
    fn lodge_ctor_2_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s05::f_00220d38__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            lodge_ctor_2_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        boundary(old, new, 0x0022_0d38, 12, |c, seed| {
            if seed >= 6 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    // Rider-detail vtable, null engine, full-width result and call unwind.
    #[test]
    fn rider_detail_ctor_2_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s05::f_00220d98__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new(c: &mut Cpu) {
            detail_ctor_2_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        boundary(old, new, 0x0022_0d98, 12, |c, seed| {
            if seed >= 6 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }
}
