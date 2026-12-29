//! Pause-menu state. Shared screens and widgets retain their compatibility layout;
//! names, positions and pulse colours are native values.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use crate::ui_boundaries::{str_hash, str_hash_bytes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;

const VTABLE: u32 = 8;
const STATE_NAME: u32 = 0x0c;
const ENGINE: u32 = 0x10;
const ATTRIBUTES: u32 = 0x1c;
const TRANSITION: u32 = 0x48;
const PAUSE_MENU: u32 = 0x4c;
const PDA: u32 = 0x54;
const CHAT: u32 = 0x58;
const OVERLAY_ID: u32 = 0x98;
const ITEMS: u32 = 0x9c;
const ITEM_COUNT: u32 = 0xbc;
const SCREEN: u32 = 0xc0;
const ICON_ANIMATION: u32 = 0xc4;
const PULSE: u32 = 0xc8;
const PULSE_STEP: u32 = 0xcc;
const BUSY: u32 = 0xd0;
const FIRST_TRANSITION: u32 = 0xd4;
const ENABLED: u32 = 0xd8;
const MODE: u32 = 0x110;
const WIDGET_ID: u32 = 0x18;
const WIDGET_COLOR: u32 = 0x1c;
const WIDGET_POSITION: u32 = 0x44;
const MENU_SELECTION: u32 = 0x95;
const ENGINE_LOCALE: u32 = 0x10;
const ENGINE_SOUND: u32 = 0x14;
const STATE_STACK: u32 = 0x18;
const APP_BACKEND: u32 = 0x78;
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_ENGINE: u32 = 0x48;
#[cfg(test)]
const GAME_STATE: u32 = 0x214;
#[cfg(test)]
const GAME_RESTART_BLOCKED: u32 = 0x224;
const HUD_REPLAY: u32 = 0x64;
const HUD_REQUEST: u32 = 0x68;
const AUDIO_PAUSED: u32 = 0x5fb4;
const AUDIO_QUIET: u32 = 0x5828;
const AUDIO_STREAM: u32 = 0x118;
const AUDIO_MUSIC: u32 = 0x5560;
const ANIMATION_END: u32 = 0x0c;
const ANIMATION_NEXT: u32 = 0x0e;
const APP_GLOBAL: i32 = -0x848;
const SELECTED_GLOBAL: i32 = -0xc88;
const HUD_GLOBAL: i32 = -0x204;
const SCREEN_DEPTH_GLOBAL: i32 = -0x69c;
const SCREEN_ID_GLOBAL: i32 = -0x6a0;
const DEFAULT_SOUND_GLOBAL: i32 = 0x2968;
const UI_CTOR: u32 = 0x0039_e2a0;
const UI_DTOR: u32 = 0x0039_e390;
const INIT: u32 = 0x001f_8168;
const FIND_OBJECT: u32 = 0x0039_d860;
const FIND_FRAME: u32 = 0x0039_c778;
const PLAY_FRAME: u32 = 0x0039_c870;
const ACTIVATE: u32 = 0x0039_e4c0;
const BASE_INIT: u32 = 0x0020_a380;
const BASE_SHUTDOWN: u32 = 0x0020_a430;
const BASE_UPDATE: u32 = 0x0020_e900;
const ADD_PDA: u32 = 0x0020_d110;
const REMOVE_PDA: u32 = 0x0020_d190;
const GET_INTERFACE: u32 = 0x0014_dd58;
const CAN_RESTART: u32 = 0x0023_1ab8;
const SET_TEXT_ID: u32 = 0x003a_1000;
const SET_TEXT: u32 = 0x003a_0c50;
const SET_SELECTION: u32 = 0x0039_b960;
const GET_AUDIO: u32 = 0x0028_b180;
const PAUSE_AUDIO: u32 = 0x0028_9b70;
const RESUME_AUDIO: u32 = 0x0028_9bb8;
const STOP_REPLAY: u32 = 0x0025_8790;
const POP_STATE: u32 = 0x0039_f190;
const CHANGE_OVERLAY: u32 = 0x0020_ab50;
const ICON_ANIM: u32 = 0x001f_8df8;
const ICON_NAMES: u32 = 0x0044_1c30;
const TEXT_NAMES: u32 = 0x0044_1bc0;
const HELP_NAMES: u32 = 0x0044_1bf8;
const SCREEN_HISTORY: u32 = 0x0053_66e8;
const SCREEN_IDS: u32 = 0x0044_28f0;
const ONLINE: u32 = 0x0053_4b30;
const PAUSE_VTABLE: u32 = 0x0047_3170;
const OVERLAY_VTABLE: u32 = 0x0047_4e08;
const COLOR_SELECTED: u32 = 0x004c_8af8;
const COLOR_DISABLED_SELECTED: u32 = 0x004c_8ae8;
const COLOR_NORMAL: u32 = 0x004c_8b18;
const COLOR_DISABLED: u32 = 0x004c_8b08;
const VISIBLE_SLOT: u32 = 0x48;
const STATIC_SLOT: u32 = 0x40;
const COLOR_SLOT: u32 = 0x58;
const SOUND_SLOT: u32 = 0x10;
const LOCALE_SLOT: u32 = 0x20;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn global(globals: u32, offset: i32) -> u32 {
    globals.wrapping_add_signed(offset)
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for i in 0..arguments.len().max(4) {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_call(
    c: &mut Cpu,
    object: u64,
    vtable_offset: u32,
    slot: u32,
    arguments: &[u64],
) -> Result<u64, Unwound> {
    let table = c.lw(field(object, vtable_offset)) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    let mut args = [0; 8];
    args[0] = sx((object as u32).wrapping_add(delta as u32));
    args[1..1 + arguments.len()].copy_from_slice(arguments);
    call(c, target, &args[..1 + arguments.len()])
}

fn find(c: &mut Cpu, this: u64, hash: u32) -> Result<u64, Unwound> {
    let screen = c.lw(field(this, SCREEN));
    call(c, FIND_OBJECT, &[screen, sx(hash)])
}

fn read_name(c: &mut Cpu, address: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut cursor = address;
    loop {
        let byte = c.lbu(cursor) as u8;
        if byte == 0 {
            return bytes;
        }
        bytes.push(byte);
        cursor = cursor.wrapping_add(1);
    }
}

fn icon_name(c: &mut Cpu, index: u32, suffix: &[u8]) -> Vec<u8> {
    let pointer = c.lw(ICON_NAMES.wrapping_add(index.wrapping_mul(4))) as u32;
    let mut bytes = read_name(c, pointer);
    bytes.extend_from_slice(suffix);
    bytes
}

fn color(c: &mut Cpu, widget: u64, focused: bool, enabled: bool) -> Flow {
    let source = match (focused, enabled) {
        (true, true) => COLOR_SELECTED,
        (true, false) => COLOR_DISABLED_SELECTED,
        (false, true) => COLOR_NORMAL,
        (false, false) => COLOR_DISABLED,
    };
    virtual_call(c, widget, VTABLE, COLOR_SLOT, &[source as u64])?;
    Ok(())
}

pub fn on_activate(c: &mut Cpu, this: u64, previous: u64, globals: u32) -> Flow {
    for index in 0..8u32 {
        let widget = find(c, this, str_hash_bytes(&[b'0' + index as u8]))?;
        if index as i64 >= c.lw(field(this, ITEM_COUNT)) as i64 {
            break;
        }
        if widget != 0 {
            let selected = c.lbu(global(globals, SELECTED_GLOBAL)) as u32;
            let item = c.lw(field(this, ITEMS + index * 4)) as u32;
            let enabled = c.lw(field(this, ENABLED.wrapping_add(item.wrapping_mul(4)))) != 0;
            color(c, widget, index == selected, enabled)?;
        }
    }
    call(c, ACTIVATE, &[this, previous])?;
    Ok(())
}

pub fn on_widget_notify(notification: u64) -> u32 {
    match notification {
        6 => 0,
        8 | 9 => 0x100,
        _ => 0x101,
    }
}

fn copy_items(c: &mut Cpu, this: u64, table: u32) {
    let mut index = 0u32;
    while (index as i64) < c.lw(field(this, ITEM_COUNT)) as i64 {
        let value = c.lw(table.wrapping_add(index.wrapping_mul(4)));
        c.sw(
            field(this, ITEMS.wrapping_add(index.wrapping_mul(4))),
            value,
        );
        index = index.wrapping_add(1);
    }
}

pub fn init_mode(c: &mut Cpu, this: u64, mode: u32) -> Flow {
    let (count, table) = match mode {
        1 => (6, 0x0047_8160),
        2 => (6, 0x0047_8178),
        3 => (7, 0x0047_8140),
        4 => (5, 0x0047_8190),
        5 => (5, 0x0047_81a8),
        _ => unreachable!(),
    };
    c.sw(field(this, ITEM_COUNT), count);
    copy_items(c, this, table);
    c.sw(field(this, MODE), mode as u64);
    // Init's actual interface is unary; the old copy-loop's a1/a2 are dead.
    call(c, INIT, &[this])?;
    Ok(())
}

pub fn init_mode6(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    c.sw(field(this, ITEM_COUNT), 3);
    let app = c.lw(global(globals, APP_GLOBAL));
    let game = c.lw(field(app, APP_GAME));
    let table = if call(c, CAN_RESTART, &[game])? != 0 {
        0x0047_81c0
    } else {
        c.sw(field(this, ITEM_COUNT), 2);
        global(globals, -0x888)
    };
    copy_items(c, this, table);
    c.sw(field(this, MODE), 6);
    call(c, INIT, &[this])?;
    Ok(())
}

pub fn resume_game_audio(c: &mut Cpu, audio: u64) -> Flow {
    if c.lw(field(audio, AUDIO_PAUSED)) == 0 {
        return Ok(());
    }
    call(c, 0x002b_3a98, &[sx(field(audio, AUDIO_STREAM))])?;
    call(c, 0x0029_ce70, &[audio])?;
    let quiet = c.lw(field(audio, AUDIO_QUIET));
    c.sw(field(audio, AUDIO_PAUSED), 0);
    if quiet != 0 {
        call(c, 0x002b_11b0, &[sx(field(audio, AUDIO_MUSIC)), 0])?;
        call(c, 0x002a_4550, &[audio])?;
        c.sw(field(audio, AUDIO_QUIET), 0);
    }
    Ok(())
}

pub fn play_icon_anim(c: &mut Cpu, this: u64, index: u32, focused: bool) -> Flow {
    let name = icon_name(c, index, if focused { b"_S" } else { b"_R" });
    let screen = c.lw(field(this, SCREEN));
    let frame = call(c, FIND_FRAME, &[screen, sx(str_hash_bytes(&name))])?;
    if frame == 0xffff {
        return Ok(());
    }
    if focused {
        if c.lw(field(this, ICON_ANIMATION)) == 0 {
            let screen = c.lw(field(this, SCREEN));
            let animation = call(c, PLAY_FRAME, &[screen, frame, 1])?;
            c.sw(field(this, ICON_ANIMATION), animation);
        }
    } else {
        let animation = c.lw(field(this, ICON_ANIMATION));
        c.sh(field(animation, ANIMATION_END), frame);
        let animation = c.lw(field(this, ICON_ANIMATION));
        c.sh(field(animation, ANIMATION_NEXT), 0xffff);
        c.sw(field(this, ICON_ANIMATION), 0);
    }
    Ok(())
}

pub fn init(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let name = str_hash(c, 0x0046_f818);
    let engine = c.lw(field(this, ENGINE));
    c.sw(field(this, STATE_NAME), sx(name));
    let name = str_hash(c, 0x0046_f830);
    let screen = call(c, 0x0039_7cc0, &[engine, this, sx(name), 0])?;
    c.sw(field(this, SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    call(c, ADD_PDA, &[])?;
    call(c, BASE_INIT, &[this])?;
    for index in 0..8u32 {
        let widget = find(c, this, str_hash_bytes(&[b'0' + index as u8]))?;
        if widget == 0 {
            continue;
        }
        if (index as i64) < c.lw(field(this, ITEM_COUNT)) as i64 {
            let item = c.lw(field(this, ITEMS + index * 4)) as u32;
            let name = c.lw(TEXT_NAMES.wrapping_add(item.wrapping_mul(4)));
            let hash = sx(str_hash(c, name as u32));
            let engine = c.lw(field(this, ENGINE));
            let locale = c.lw(field(engine, ENGINE_LOCALE));
            let localized = virtual_call(c, locale, 4, LOCALE_SLOT, &[hash, locale])?;
            if localized != 0 {
                call(c, SET_TEXT_ID, &[widget, hash])?;
            } else {
                let item = c.lw(field(this, ITEMS + index * 4)) as u32;
                let name = c.lw(TEXT_NAMES.wrapping_add(item.wrapping_mul(4)));
                call(c, SET_TEXT, &[widget, name])?;
            }
            let item = c.lw(field(this, ITEMS + index * 4));
            c.sw(field(widget, WIDGET_ID), item);
        } else {
            virtual_call(c, widget, VTABLE, VISIBLE_SLOT, &[0])?;
            virtual_call(c, widget, VTABLE, STATIC_SLOT, &[1])?;
        }
    }
    let step = c.lw(global(globals, -0x5544));
    c.sw(field(this, FIRST_TRANSITION), 1);
    c.sw(field(this, PULSE_STEP), step);
    c.sw(field(this, PULSE), 0);
    c.sw(field(this, BUSY), 0);
    for index in (0..14).rev() {
        c.sw(field(this, ENABLED + index * 4), 1);
    }
    let app = c.lw(global(globals, APP_GLOBAL));
    let game = c.lw(field(app, APP_GAME));
    if c.read_object::<GameModule, _>(game as u32, |g| g.current_state_id) == 0xb {
        c.sw(field(this, ENABLED + 6 * 4), 0);
    }
    let app = c.lw(global(globals, APP_GLOBAL));
    let backend = c.lw(field(app, APP_BACKEND));
    call(c, GET_INTERFACE, &[backend, 7])?;
    if c.lw(ONLINE) == 0 {
        let app = c.lw(global(globals, APP_GLOBAL));
        let game = c.lw(field(app, APP_GAME));
        let can_restart = call(c, CAN_RESTART, &[game])? != 0;
        let app = c.lw(global(globals, APP_GLOBAL));
        let game = c.lw(field(app, APP_GAME));
        if !can_restart
            || c.read_object::<GameModule, _>(game as u32, |g| g.controller_unplugged) != 0
        {
            for index in 0..14 {
                c.sw(field(this, ENABLED + index * 4), 0);
                if index == 1 {
                    c.sw(field(this, ENABLED + 4), 1);
                }
            }
        }
    }
    let hash = str_hash(c, 0x004a_2470);
    let menu = find(c, this, hash)?;
    let selection = c.lbu(global(globals, SELECTED_GLOBAL));
    if menu != 0 {
        call(c, SET_SELECTION, &[menu, selection])?;
    }
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, PAUSE_AUDIO, &[audio])?;
    Ok(())
}

// Prototype only: 0x001f88f4 forwards incoming a3 to 0x0020a430's still-open
// ForceOn/ClosePDA continuation; the unary fake does not prove that contract.
pub fn shutdown(c: &mut Cpu, this: u64) -> Flow {
    c.sw(field(this, ICON_ANIMATION), 0);
    call(c, BASE_SHUTDOWN, &[this])?;
    Ok(())
}

fn stop_replay(c: &mut Cpu, globals: u32) -> Flow {
    let hud = c.lw(global(globals, HUD_GLOBAL));
    if hud != 0 {
        call(c, STOP_REPLAY, &[hud, 0])?;
        let hud = c.lw(global(globals, HUD_GLOBAL));
        c.sw(field(hud, HUD_REPLAY), u64::MAX);
        c.sw(field(hud, HUD_REQUEST), u64::MAX);
    }
    Ok(())
}

fn pop_history(c: &mut Cpu, globals: u32) {
    let depth = (c.lw(global(globals, SCREEN_DEPTH_GLOBAL)) as u32).wrapping_sub(1);
    c.sw(global(globals, SCREEN_DEPTH_GLOBAL), sx(depth));
    let index = c.lw(SCREEN_HISTORY.wrapping_add(depth.wrapping_mul(4))) as u32;
    let id = c.lw(SCREEN_IDS.wrapping_add(index.wrapping_mul(4)));
    c.sw(global(globals, SCREEN_ID_GLOBAL), id);
}

fn pop_state(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, ENGINE));
    call(c, POP_STATE, &[sx(field(engine, STATE_STACK)), 1])?;
    Ok(())
}

fn play_exit(c: &mut Cpu, this: u64) -> Flow {
    let hash = str_hash(c, 0x0046_f850);
    let screen = c.lw(field(this, SCREEN));
    let frame = call(c, FIND_FRAME, &[screen, sx(hash)])?;
    let screen = c.lw(field(this, SCREEN));
    call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
    c.sw(field(this, BUSY), 1);
    Ok(())
}

pub fn on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u32, globals: u32) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match event {
        5 => {
            let engine = c.lw(field(this, ENGINE));
            let sound = c.lw(field(engine, ENGINE_SOUND));
            let sound = if sound == 0 {
                sx(global(globals, DEFAULT_SOUND_GLOBAL))
            } else {
                sound
            };
            let hash = str_hash(c, 0x004a_2470);
            let menu = find(c, this, hash)?;
            let item = c.lw(field(widget, WIDGET_ID)) as u32;
            if c.lw(field(this, ENABLED.wrapping_add(item.wrapping_mul(4)))) == 0 {
                virtual_call(c, sound, 0, SOUND_SLOT, &[4])?;
                return Ok(());
            }
            virtual_call(c, sound, 0, SOUND_SLOT, &[6])?;
            let selection = c.lbu(field(menu, MENU_SELECTION));
            c.sb(global(globals, SELECTED_GLOBAL), selection);
            play_exit(c, this)?;
            let item = c.lw(field(widget, WIDGET_ID)) as u32;
            match item {
                1 => {
                    stop_replay(c, globals)?;
                    call(c, REMOVE_PDA, &[])?;
                    pop_state(c, this)?;
                    pop_history(c, globals);
                    let audio = call(c, GET_AUDIO, &[])?;
                    call(c, RESUME_AUDIO, &[audio])?;
                }
                4 => {
                    let app = c.lw(global(globals, APP_GLOBAL));
                    let game = c.lw(field(app, APP_GAME));
                    let owner = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ui_engine));
                    let allocation = call(c, 0x0031_7d70, &[0x80, 0x0046_f860, 0, 0])?;
                    let popup = call(c, 0x0019_5ff0, &[allocation, owner, 0, 0])?;
                    let flags = c.lw(field(popup, ATTRIBUTES));
                    c.sw(field(popup, ATTRIBUTES), (flags & !0x3f00) | 0x100);
                    call(
                        c,
                        0x0039_f320,
                        &[sx(field(owner, STATE_STACK)), popup, 0, 0],
                    )?;
                }
                2 | 3 | 5..=13 => {
                    let overlay = match item {
                        2 => {
                            c.sw(global(globals, -0x9e8), 1);
                            0x17
                        }
                        3 => 7,
                        5 | 13 => 0x18,
                        6 => 0x1c,
                        7 => 0x19,
                        8 => 0x1a,
                        9 => 0x1b,
                        10 => 0x20,
                        11 => {
                            c.sw(global(globals, -0xb5c), 2);
                            0x21
                        }
                        12 => 0x22,
                        _ => unreachable!(),
                    };
                    call(c, CHANGE_OVERLAY, &[overlay])?;
                }
                _ => {}
            }
        }
        6 => {
            stop_replay(c, globals)?;
            call(c, REMOVE_PDA, &[])?;
            // This path reads the engine and first history word before publishing
            // the new depth; either live field can alias the words being updated.
            let depth = (c.lw(global(globals, SCREEN_DEPTH_GLOBAL)) as u32).wrapping_sub(1);
            let engine = c.lw(field(this, ENGINE));
            let index = c.lw(SCREEN_HISTORY.wrapping_add(depth.wrapping_mul(4))) as u32;
            c.sw(global(globals, SCREEN_DEPTH_GLOBAL), sx(depth));
            let id = c.lw(SCREEN_IDS.wrapping_add(index.wrapping_mul(4)));
            c.sw(global(globals, SCREEN_ID_GLOBAL), id);
            call(c, POP_STATE, &[sx(field(engine, STATE_STACK)), 1])?;
            let audio = call(c, GET_AUDIO, &[])?;
            call(c, RESUME_AUDIO, &[audio])?;
        }
        1 | 2 => {
            if c.lw(field(this, BUSY)) == 0 {
                let item = c.lw(field(widget, WIDGET_ID)) as u32;
                let enabled = c.lw(field(this, ENABLED.wrapping_add(item.wrapping_mul(4)))) != 0;
                color(c, widget, event == 1, enabled)?;
                if c.lw(field(this, BUSY)) == 0 {
                    let item = c.lw(field(widget, WIDGET_ID));
                    call(c, ICON_ANIM, &[this, item, u64::from(event == 1)])?;
                }
            } else if event == 2 {
                return Ok(());
            }
            if event == 1 {
                let hash = str_hash(c, 0x004a_2480);
                let text = find(c, this, hash)?;
                if text != 0 {
                    let item = c.lw(field(widget, WIDGET_ID)) as u32;
                    let name = c.lw(HELP_NAMES.wrapping_add(item.wrapping_mul(4)));
                    let hash = str_hash(c, name as u32);
                    call(c, SET_TEXT_ID, &[text, sx(hash)])?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn ctor(
    c: &mut Cpu,
    this: u64,
    owner: u64,
    overlay: u64,
    derived: bool,
) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, if derived { owner } else { 0 }])?;
    c.sw(field(this, OVERLAY_ID), if derived { overlay } else { 0 });
    c.sw(field(this, TRANSITION), 0);
    c.sw(field(this, VTABLE), OVERLAY_VTABLE as u64);
    c.sw(field(this, PAUSE_MENU), 0);
    c.sw(field(this, PDA), 0);
    let empty = c.lhu(0x004a_2088);
    c.sw(field(this, VTABLE), PAUSE_VTABLE as u64);
    c.sh(field(this, CHAT), empty);
    if derived {
        c.sw(field(this, ICON_ANIMATION), 0);
    }
    Ok(this)
}

pub fn dtor(c: &mut Cpu, this: u64, flags: u64, context: u64) -> Flow {
    c.sw(field(this, VTABLE), OVERLAY_VTABLE as u64);
    call(c, UI_DTOR, &[this, flags, context])?;
    Ok(())
}

pub fn transition_in(c: &mut Cpu, this: u64) -> Result<u32, Unwound> {
    if c.lw(field(this, FIRST_TRANSITION)) != 0 {
        c.sw(field(this, FIRST_TRANSITION), 0);
        for index in 0..14 {
            let name = icon_name(c, index, b" group");
            let widget = find(c, this, str_hash_bytes(&name))?;
            if widget != 0 {
                virtual_call(c, widget, VTABLE, VISIBLE_SLOT, &[0, widget])?;
            }
        }
        for index in 0..8u32 {
            if (index as i64) >= c.lw(field(this, ITEM_COUNT)) as i64 {
                continue;
            }
            let item = c.lw(field(this, ITEMS + index * 4)) as u32;
            let name = icon_name(c, item, b" group");
            let widget = find(c, this, str_hash_bytes(&name))?;
            if widget != 0 {
                virtual_call(c, widget, VTABLE, VISIBLE_SLOT, &[1])?;
                let y = FpuF32::from_i32(index as i32) * FpuF32::from_f32(40.0);
                c.sw(field(widget, WIDGET_POSITION), 0);
                c.sw(field(widget, WIDGET_POSITION + 4), y.0 as u64);
                c.sw(field(widget, WIDGET_POSITION + 8), 0);
            }
        }
    }
    Ok(0)
}

pub fn update(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let mode = c.lw(field(this, MODE));
    if matches!(mode, 1 | 2 | 4) && (call(c, 0x001e_3408, &[])? as i64) > 0 {
        let phase = FpuF32(c.lw(field(this, PULSE)) as u32);
        let step = FpuF32(c.lw(field(this, PULSE_STEP)) as u32);
        let phase = phase + step;
        c.sw(field(this, PULSE), phase.0 as u64);
        if FpuF32::ONE.le(phase) {
            c.sw(field(this, PULSE), FpuF32::ONE.0 as u64);
            c.sw(field(this, PULSE_STEP), (-step).0 as u64);
        } else if phase.lt(FpuF32::ZERO) {
            c.sw(field(this, PULSE), 0);
            c.sw(field(this, PULSE_STEP), (-step).0 as u64);
        }
        let hash = str_hash(c, 0x004a_2478);
        let widget = find(c, this, hash)?;
        if widget != 0 {
            let phase = c.lw(field(this, PULSE)) as u32;
            let mut color = [0.0; 4];
            for (index, value) in color.iter_mut().enumerate() {
                *value =
                    f32::from_bits(c.lw(field(widget, WIDGET_COLOR + index as u32 * 4)) as u32);
            }
            color[0] = f32::from_bits(phase);
            crate::widget_support::ui_object_set_color_virtual(c, widget, color)?;
        }
    }
    call(c, BASE_UPDATE, &[this])?;
    let hud = c.lw(global(globals, HUD_GLOBAL));
    if hud != 0 && (c.lw(field(hud, HUD_REQUEST)) == 0 || c.lw(field(hud, HUD_REPLAY)) == 0) {
        stop_replay(c, globals)?;
        play_exit(c, this)?;
        call(c, REMOVE_PDA, &[])?;
        pop_state(c, this)?;
        pop_history(c, globals);
    }
    Ok(())
}

pub fn on_deactivate() {}

pub fn handle_input() -> u32 {
    0
}

macro_rules! state_adapter {
    ($adapter:ident, $body:ident $(, $extra:expr)*) => {
        fn $adapter(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let ra = c.g[RA][0];
            if $body(c, this $(, $extra)*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

#[cfg(test)]
fn on_activate_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let previous = abi::arg64(c, 1);
    let globals = c.g[GP][0] as u32;
    let ra = c.g[RA][0];
    if on_activate(c, this, previous, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn on_widget_notify_a(c: &mut Cpu) {
    let result = on_widget_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}

state_adapter!(init_mode1_a, init_mode, 1);
state_adapter!(init_mode2_a, init_mode, 2);
state_adapter!(init_mode3_a, init_mode, 3);
state_adapter!(init_mode4_a, init_mode, 4);
state_adapter!(init_mode5_a, init_mode, 5);
#[cfg(test)]
state_adapter!(resume_audio_a, resume_game_audio);
#[cfg(test)]
state_adapter!(shutdown_a, shutdown);

fn init_mode6_a(c: &mut Cpu) {
    let globals = c.g[GP][0] as u32;
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if init_mode6(c, this, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn play_icon_anim_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let index = abi::arg(c, 1);
    let focused = abi::arg64(c, 2) != 0;
    let ra = c.g[RA][0];
    if play_icon_anim(c, this, index, focused).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

#[cfg(test)]
fn init_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let globals = c.g[GP][0] as u32;
    let ra = c.g[RA][0];
    if init(c, this, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

#[cfg(test)]
fn on_widget_action_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let widget = abi::arg64(c, 1);
    let event = abi::arg(c, 2);
    let globals = c.g[GP][0] as u32;
    let ra = c.g[RA][0];
    if on_widget_action(c, this, widget, event, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = ctor(c, this, 0, 0, false) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ctor_2_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let owner = abi::arg64(c, 1);
    let overlay = abi::arg64(c, 2);
    let ra = c.g[RA][0];
    if let Ok(result) = ctor(c, this, owner, overlay, true) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn dtor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let flags = abi::arg64(c, 1);
    let context = abi::arg64(c, 2);
    let ra = c.g[RA][0];
    if dtor(c, this, flags, context).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn transition_in_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = transition_in(c, this) {
        abi::set_ret(c, result);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

#[cfg(test)]
fn update_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let globals = c.g[GP][0] as u32;
    let ra = c.g[RA][0];
    if update(c, this, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn on_deactivate_a(c: &mut Cpu) {
    on_deactivate();
    abi::ret(c);
}

fn handle_input_a(c: &mut Cpu) {
    abi::set_ret(c, handle_input());
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001f_8908,
        on_widget_notify_a,
        "OVScreenPauseFreeride_OnWidgetNotify",
    ),
    (0x001f_8ee0, init_mode1_a, "OVScreenPauseFreeride_InitMode1"),
    (0x001f_8f48, init_mode2_a, "OVScreenPauseFreeride_InitMode2"),
    (0x001f_8fb0, init_mode3_a, "OVScreenPauseFreeride_InitMode3"),
    (0x001f_9018, init_mode4_a, "OVScreenPauseFreeride_InitMode4"),
    (0x001f_9080, init_mode5_a, "OVScreenPauseFreeride_InitMode5"),
    (0x001f_90e8, init_mode6_a, "OVScreenPauseFreeride_InitMode6"),
    (
        0x001f_8df8,
        play_icon_anim_a,
        "OVScreenPauseFreeride_PlayIconAnim",
    ),
    (0x0022_14f8, ctor_a, "OVScreenPauseFreeride_ctor"),
    (0x0022_1558, ctor_2_a, "OVScreenPauseFreeride_ctor_2"),
    (0x0022_15c8, dtor_a, "OVScreenPauseFreeride_dtor"),
    (
        0x001f_8448,
        transition_in_a,
        "OVScreenPauseFreeride_TransitionIn",
    ),
    (
        0x001f_8720,
        on_deactivate_a,
        "OVScreenPauseFreeride_OnDeactivate",
    ),
    (
        0x001f_8df0,
        handle_input_a,
        "OVScreenPauseFreeride_HandleInput",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f130;
    const MAGIC: u32 = 0x6e13_0004;
    const BASE: u32 = DATA + 0x260000;
    const THIS: u32 = BASE;
    const OWNER: u32 = BASE + 0x200;
    const OTHER_OWNER: u32 = BASE + 0x300;
    const APP: u32 = BASE + 0x400;
    const GAME: u32 = BASE + 0x500;
    const WIDGET: u32 = BASE + 0x800;
    const OTHER_WIDGET: u32 = BASE + 0xa00;
    const TABLE: u32 = BASE + 0xc00;
    const OTHER_TABLE: u32 = BASE + 0xd00;
    const LOCALE: u32 = BASE + 0xe00;
    const LOCALE_TABLE: u32 = BASE + 0xf00;
    const SOUND: u32 = BASE + 0x1000;
    const SOUND_TABLE: u32 = BASE + 0x1100;
    const HUD: u32 = BASE + 0x1200;
    const OTHER_HUD: u32 = BASE + 0x1300;
    const ANIMATION: u32 = BASE + 0x1400;
    const POPUP: u32 = BASE + 0x1500;
    const AUDIO: u32 = BASE + 0x2000;
    const GLOBALS: u32 = BASE + 0x10000;
    const ENTRY: u32 = BASE + 0x8000;
    const SEED: u32 = ENTRY + 4;
    const COUNT: u32 = ENTRY + 8;
    const FIND_COUNT: u32 = ENTRY + 12;
    const UNWIND_AT: u32 = ENTRY + 16;
    const RESULT: u32 = ENTRY + 24;
    const FINAL_PC: u32 = ENTRY + 32;
    const SCENARIO: u32 = ENTRY + 36;
    const JOURNAL: u32 = BASE + 0x9000;
    const HASH: u32 = 0x0031_7670;
    const HASH_ELF: u32 = 0x0031_7618;
    const SPRINTF: u32 = 0x0041_7828;
    const VFPRINTF: u32 = 0x0041_b658;
    const MEMSET: u32 = 0x0041_6210;
    const SET_COLOR: u32 = 0x003a_4af8;
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const SET_STATIC: u32 = 0x003a_4a68;
    const LOCALE_GET: u32 = 0x0019_5eb8;
    const SOUND_PLAY: u32 = 0x001a_2f70;

    #[derive(Default)]
    struct ProducerTrace {
        external: Vec<[u64; 7]>,
        depth: usize,
    }

    fn compose(c: &mut Cpu, target: u32) {
        let nested = c.state::<ProducerTrace>().depth != 0;
        if !nested {
            let mut preceding = ssx3_ee_rt::prof::trace::take();
            let producer = preceding.pop().expect("missing producer entry");
            assert_eq!(producer[0] as u32, target);
            c.state::<ProducerTrace>().external.extend(preceding);
            // Isolate each real producer so a long transition's formatter subtrees
            // cannot exhaust the profiler's cap and hide subsequent callbacks.
            ssx3_ee_rt::prof::trace::start();
        }
        c.state::<ProducerTrace>().depth += 1;
        match target {
            SPRINTF => ee::s15::f_00417828__generated(c),
            HASH => ee::s10::f_00317670__generated(c),
            MEMSET => ee::s15::f_00416210__generated(c),
            SET_COLOR => ee::s13::f_003a4af8__generated(c),
            _ => unreachable!(),
        }
        c.state::<ProducerTrace>().depth -= 1;
        if !nested {
            let _internal = ssx3_ee_rt::prof::trace::take();
            ssx3_ee_rt::prof::trace::start();
        }
    }

    fn finish(c: &mut Cpu) {
        c.bus.write32(FINAL_PC, c.pc);
        let mut external = std::mem::take(&mut c.state::<ProducerTrace>().external);
        external.extend(ssx3_ee_rt::prof::trace::take());
        // Reappend every preserved external trace to the boundary recorder, in order.
        // Its ordinary fake-call journal is kept too, just as in boundary_mapped.
        let arguments = [A0, A1, A2, A3].map(|register| c.g[register][0]);
        let floats = [c.f[12], c.f[13]];
        let result = c.g[V0][0];
        let secondary = c.g[ssx3_ee_rt::cpu::reg::V1][0];
        let pc = c.pc;
        for record in external {
            for index in 0..4 {
                c.g[A0 + index][0] = record[index + 1];
            }
            c.f[12] = record[5] as u32;
            c.f[13] = record[6] as u32;
            fakes::fake_call(c, record[0] as u32);
        }
        for (index, value) in arguments.into_iter().enumerate() {
            c.g[A0 + index][0] = value;
        }
        [c.f[12], c.f[13]] = floats;
        c.g[V0][0] = result;
        c.g[ssx3_ee_rt::cpu::reg::V1][0] = secondary;
        c.pc = pc;
    }

    fn map(_: &mut Cpu, _: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

    fn next(c: &mut Cpu, address: u32) -> u32 {
        let value = c.bus.read32(address);
        c.bus.write32(address, value + 1);
        value
    }

    fn wide(seed: u32, low: u32) -> u64 {
        match seed % 3 {
            0 => low as u64,
            1 => 0x1234_5678_0000_0000 | low as u64,
            _ => 0xffff_ffff_0000_0000 | low as u64,
        }
    }

    fn clobber(c: &mut Cpu) {
        for (index, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = 0x8765_4321_8000_1200 | index as u64;
        }
    }

    fn external(c: &mut Cpu, target: u32, args: &[u64]) {
        let n = next(c, COUNT);
        assert!(n < 128, "unbounded fixture at {target:#x}");
        let row = JOURNAL + n * 0x30;
        c.bus.write32(row, target);
        for (i, &value) in args.iter().enumerate() {
            c.bus.write64(row + 8 + i as u32 * 8, value);
        }
        if target == POP_STATE {
            let depth = c.bus.read32(global(GLOBALS, SCREEN_DEPTH_GLOBAL));
            let id = c.bus.read32(global(GLOBALS, SCREEN_ID_GLOBAL));
            c.bus.write32(row + 0x28, depth);
            c.bus.write32(row + 0x2c, id);
        }
        fakes::fake_call(c, target);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_1300 | n << 4;
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        if matches!(target, HASH | SPRINTF | MEMSET)
            || (target == SET_COLOR && c.bus.read32(ENTRY) == 0x001f_8728)
        {
            compose(c, target);
            return;
        }
        if target == HASH_ELF {
            ee::s10::f_00317618__generated(c);
            return;
        }
        if target == VFPRINTF {
            ee::s15::f_0041b658__generated(c);
            return;
        }
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let scenario = c.bus.read32(SCENARIO);
        let arity = match target {
            GET_AUDIO | ADD_PDA | REMOVE_PDA | 0x001e_3408 => 0,
            INIT | BASE_INIT | BASE_SHUTDOWN | BASE_UPDATE | CAN_RESTART | PAUSE_AUDIO
            | RESUME_AUDIO | CHANGE_OVERLAY | 0x002b_3a98 | 0x0029_ce70 | 0x002a_4550 => 1,
            FIND_OBJECT | FIND_FRAME | ACTIVATE | SET_TEXT_ID | SET_TEXT | SET_SELECTION
            | STOP_REPLAY | POP_STATE | SET_VISIBLE | SET_STATIC | SET_COLOR | SOUND_PLAY
            | GET_INTERFACE | LOCALE_GET | 0x002b_11b0 | UI_CTOR => 2,
            UI_DTOR | ICON_ANIM | PLAY_FRAME => 3,
            0x0039_7cc0 | 0x0031_7d70 | 0x0019_5ff0 | 0x0039_f320 => 4,
            _ => panic!("missing fake at {target:#x}"),
        };
        external(c, target, &args[..arity]);
        let answer = match target {
            FIND_OBJECT => {
                let index = next(c, FIND_COUNT);
                let present = scenario & 3 != 0 && (scenario & 3 == 1 || index % 2 == scenario % 2);
                // Update performs only one lookup. Vary its receiver across seeds.
                let which = if entry == 0x001f_8728 {
                    seed >> 3
                } else {
                    index
                };
                let widget = if which % 2 == 0 { WIDGET } else { OTHER_WIDGET };
                if entry == 0x001f_85c0 && seed & 8 != 0 {
                    c.bus.write32(THIS + ITEM_COUNT, 3);
                    c.bus
                        .write8(global(GLOBALS, SELECTED_GLOBAL), (index % 8) as u8);
                }
                if present { wide(seed / 4, widget) } else { 0 }
            }
            FIND_FRAME => {
                if seed & 2 != 0 {
                    c.bus.write32(THIS + SCREEN, OTHER_OWNER);
                }
                if scenario & 4 == 0 {
                    0xffff
                } else if scenario & 16 != 0 {
                    0x1234_5678_0000_ffff
                } else {
                    wide(seed, 0x35)
                }
            }
            PLAY_FRAME => {
                c.bus.write32(THIS + SCREEN, OTHER_OWNER);
                wide(seed, ANIMATION)
            }
            CAN_RESTART => {
                if entry == 0x001f_90e8 && seed & 16 != 0 {
                    c.bus
                        .write32(THIS + ITEM_COUNT, [0, u32::MAX, 1, 2][seed as usize % 4]);
                }
                if scenario & 8 == 0 {
                    0
                } else {
                    0x1234_0000_0000
                }
            }
            LOCALE_GET => {
                let index = c.bus.read32(FIND_COUNT);
                if seed & 1 != 0 {
                    c.bus.write32(THIS + ENGINE, OTHER_OWNER);
                    c.bus.write32(
                        THIS + ITEMS + (index.saturating_sub(1) % 8) * 4,
                        (index + 2) % 14,
                    );
                }
                if (seed + index) & 1 != 0 {
                    wide(seed, WIDGET)
                } else {
                    0
                }
            }
            GET_AUDIO => wide(seed, AUDIO),
            0x0039_7cc0 => {
                if scenario & 16 != 0 {
                    0
                } else {
                    wide(seed, OWNER)
                }
            }
            0x0031_7d70 | 0x0019_5ff0 => wide(seed, POPUP),
            0x001e_3408 => [0, 2, u64::MAX, 0x1234_0000_0000][scenario as usize % 4],
            STOP_REPLAY => {
                c.bus.write32(global(GLOBALS, HUD_GLOBAL), OTHER_HUD);
                0
            }
            SET_COLOR => {
                // Undo the signed adjustment of the selected widget.
                let receiver = args[0] as u32;
                let delta = if seed & 1 == 0 { 4 } else { -4 };
                let other = receiver.abs_diff(OTHER_WIDGET) == 4;
                let widget = receiver.wrapping_add_signed(if other { delta } else { -delta });
                for i in 0..4 {
                    let value = c.bus.read32(args[1] as u32 + i * 4);
                    c.bus.write32(widget + WIDGET_COLOR + i * 4, value);
                }
                if entry == 0x001f_8948 && seed & 16 != 0 {
                    c.bus.write32(THIS + BUSY, 1);
                    c.bus.write32(OTHER_WIDGET + WIDGET_ID, 3);
                }
                0
            }
            SOUND_PLAY => {
                if seed & 16 != 0 {
                    c.bus.write8(WIDGET + MENU_SELECTION, 7);
                    c.bus.write8(OTHER_WIDGET + MENU_SELECTION, 7);
                }
                0
            }
            UI_CTOR => {
                c.bus.write32(THIS + ICON_ANIMATION, ANIMATION);
                c.bus.write32(THIS + ENGINE, OWNER);
                c.bus.write32(THIS + PDA, 0xdead_beef);
                0xaaaa_5555_dead_beef
            }
            0x0029_ce70 => {
                if seed & 4 != 0 {
                    c.bus.write32(AUDIO + AUDIO_QUIET, 0);
                }
                0
            }
            _ => 0x1234_5678_8765_4321,
        };
        clobber(c);
        c.g[V0][0] = answer;
    }

    macro_rules! fake_slots {
        ($(($name:ident, $section:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$section::$old);
                    }
                    fake(c, $target);
                }
            )*
            fn install() {
                $(fakes::hook(
                    addr_of_mut!(ee::$section::$slot),
                    $name,
                    fakes::prev_cell($name),
                );)*
            }
        };
    }

    fake_slots!(
        (hash, s10, OVERRIDE_00317670, f_00317670__generated, HASH),
        (
            hash_elf,
            s10,
            OVERRIDE_00317618,
            f_00317618__generated,
            HASH_ELF
        ),
        (
            format,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            SPRINTF
        ),
        (
            vformat,
            s15,
            OVERRIDE_0041B658,
            f_0041b658__generated,
            VFPRINTF
        ),
        (
            memset,
            s15,
            OVERRIDE_00416210,
            f_00416210__generated,
            MEMSET
        ),
        (
            find_object,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            FIND_OBJECT
        ),
        (
            find_frame,
            s13,
            OVERRIDE_0039C778,
            f_0039c778__generated,
            FIND_FRAME
        ),
        (
            play_frame,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            PLAY_FRAME
        ),
        (
            activate,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            ACTIVATE
        ),
        (
            init_fake,
            s04,
            OVERRIDE_001F8168,
            f_001f8168__generated,
            INIT
        ),
        (
            can_restart,
            s06,
            OVERRIDE_00231AB8,
            f_00231ab8__generated,
            CAN_RESTART
        ),
        (
            base_init,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            BASE_INIT
        ),
        (
            base_shutdown,
            s05,
            OVERRIDE_0020A430,
            f_0020a430__generated,
            BASE_SHUTDOWN
        ),
        (
            base_update,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            BASE_UPDATE
        ),
        (
            add_pda,
            s05,
            OVERRIDE_0020D110,
            f_0020d110__generated,
            ADD_PDA
        ),
        (
            remove_pda,
            s05,
            OVERRIDE_0020D190,
            f_0020d190__generated,
            REMOVE_PDA
        ),
        (
            interface,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            GET_INTERFACE
        ),
        (
            text_id,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            SET_TEXT_ID
        ),
        (
            text,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            SET_TEXT
        ),
        (
            selection,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            SET_SELECTION
        ),
        (
            audio,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            GET_AUDIO
        ),
        (
            pause_audio,
            s07,
            OVERRIDE_00289B70,
            f_00289b70__generated,
            PAUSE_AUDIO
        ),
        (
            resume_audio,
            s07,
            OVERRIDE_00289BB8,
            f_00289bb8__generated,
            RESUME_AUDIO
        ),
        (
            stop,
            s06,
            OVERRIDE_00258790,
            f_00258790__generated,
            STOP_REPLAY
        ),
        (
            pop,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            POP_STATE
        ),
        (
            change,
            s05,
            OVERRIDE_0020AB50,
            f_0020ab50__generated,
            CHANGE_OVERLAY
        ),
        (
            icon,
            s04,
            OVERRIDE_001F8DF8,
            f_001f8df8__generated,
            ICON_ANIM
        ),
        (
            ui_ctor,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            UI_CTOR
        ),
        (
            ui_dtor,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            UI_DTOR
        ),
        (
            color_fake,
            s13,
            OVERRIDE_003A4AF8,
            f_003a4af8__generated,
            SET_COLOR
        ),
        (
            visible,
            s13,
            OVERRIDE_003A4A88,
            f_003a4a88__generated,
            SET_VISIBLE
        ),
        (
            static_fake,
            s13,
            OVERRIDE_003A4A68,
            f_003a4a68__generated,
            SET_STATIC
        ),
        (
            locale,
            s02,
            OVERRIDE_00195EB8,
            f_00195eb8__generated,
            LOCALE_GET
        ),
        (
            sound,
            s03,
            OVERRIDE_001A2F70,
            f_001a2f70__generated,
            SOUND_PLAY
        ),
        (
            allocate,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
        ),
        (
            popup,
            s02,
            OVERRIDE_00195FF0,
            f_00195ff0__generated,
            0x0019_5ff0
        ),
        (
            push,
            s13,
            OVERRIDE_0039F320,
            f_0039f320__generated,
            0x0039_f320
        ),
        (
            add_screen,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            unread,
            s04,
            OVERRIDE_001E3408,
            f_001e3408__generated,
            0x001e_3408
        ),
        (
            stream,
            s08,
            OVERRIDE_002B3A98,
            f_002b3a98__generated,
            0x002b_3a98
        ),
        (
            audio_resume,
            s08,
            OVERRIDE_0029CE70,
            f_0029ce70__generated,
            0x0029_ce70
        ),
        (
            music,
            s08,
            OVERRIDE_002B11B0,
            f_002b11b0__generated,
            0x002b_11b0
        ),
        (
            music_resume,
            s08,
            OVERRIDE_002A4550,
            f_002a4550__generated,
            0x002a_4550
        ),
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        install();
        *c.state::<ProducerTrace>() = ProducerTrace::default();
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(SCENARIO, seed);
        c.bus.write32(COUNT, 0);
        c.bus.write32(FIND_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.g[GP][0] = GLOBALS as u64;
        c.g[A0][0] = wide(seed, THIS);
        c.g[A1][0] = wide(seed + 1, OTHER_WIDGET);
        c.g[A2][0] = seed as u64;
        c.g[A3][0] = 0x9876_5432_1234_5678;
        c.pc = entry;
        c.bus.write32(THIS + ENGINE, OWNER);
        c.bus.write32(THIS + SCREEN, OWNER);
        c.bus.write32(THIS + ICON_ANIMATION, ANIMATION);
        c.bus.write32(THIS + BUSY, 0);
        c.bus.write32(THIS + ITEM_COUNT, seed % 10);
        c.bus.write32(THIS + FIRST_TRANSITION, seed & 1);
        c.bus.write32(THIS + MODE, seed % 7);
        for i in 0..8 {
            c.bus.write32(THIS + ITEMS + i * 4, (i + seed) % 14);
        }
        for i in 0..14 {
            c.bus.write32(THIS + ENABLED + i * 4, (i + seed) & 1);
        }
        for owner in [OWNER, OTHER_OWNER] {
            c.bus.write32(owner + ENGINE_LOCALE, LOCALE);
            c.bus
                .write32(owner + ENGINE_SOUND, if seed & 4 == 0 { SOUND } else { 0 });
        }
        c.bus.write32(LOCALE + 4, LOCALE_TABLE);
        c.bus.write32(LOCALE_TABLE + LOCALE_SLOT + 4, LOCALE_GET);
        c.bus.write32(SOUND, SOUND_TABLE);
        c.bus.write32(SOUND_TABLE + SOUND_SLOT + 4, SOUND_PLAY);
        c.bus
            .write32(global(GLOBALS, DEFAULT_SOUND_GLOBAL), SOUND_TABLE);
        let delta = if seed & 1 == 0 { 4i16 } else { -4 };
        // Picking the other widget's table must change the receiver.
        for (table, object, delta) in [(TABLE, WIDGET, delta), (OTHER_TABLE, OTHER_WIDGET, -delta)]
        {
            c.bus.write32(object + VTABLE, table);
            c.bus.write32(object + WIDGET_ID, seed % 14);
            c.bus.write8(object + MENU_SELECTION, seed as u8);
            for (slot, target) in [
                (VISIBLE_SLOT, SET_VISIBLE),
                (STATIC_SLOT, SET_STATIC),
                (COLOR_SLOT, SET_COLOR),
            ] {
                crate::slot(c, table, slot, target, delta);
            }
            for i in 0..4 {
                c.bus.write32(
                    object + WIDGET_COLOR + i * 4,
                    (0.25 + i as f32 * 0.125).to_bits(),
                );
            }
        }
        c.bus.write32(global(GLOBALS, APP_GLOBAL), APP);
        c.bus.write32(APP + APP_GAME, GAME);
        c.bus.write32(APP + APP_BACKEND, OWNER);
        c.bus.write32(GAME + GAME_ENGINE, OWNER);
        c.bus
            .write32(GAME + GAME_STATE, if seed & 1 == 0 { 0xb } else { 0 });
        c.bus.write32(GAME + GAME_RESTART_BLOCKED, seed & 4);
        c.bus.write32(
            global(GLOBALS, HUD_GLOBAL),
            if seed & 8 == 0 { HUD } else { 0 },
        );
        c.bus.write32(HUD + HUD_REQUEST, seed & 1);
        c.bus.write32(HUD + HUD_REPLAY, seed & 2);
        c.bus
            .write32(global(GLOBALS, SCREEN_DEPTH_GLOBAL), 1 + seed % 4);
        c.bus
            .write8(global(GLOBALS, SELECTED_GLOBAL), (seed % 8) as u8);
        c.bus.write32(global(GLOBALS, -0x5544), 0.05f32.to_bits());
        c.bus.write32(global(GLOBALS, -0x888), 1);
        c.bus.write32(global(GLOBALS, -0x884), 3);
        c.bus.write32(AUDIO + AUDIO_PAUSED, seed & 1);
        c.bus.write32(AUDIO + AUDIO_QUIET, seed & 2);
    }

    /// Fixture names of the fourteen icons (`ICON_NAMES` holds one `char*` per item).
    const ICON_TEXT: u32 = BASE + 0x1800;

    /// The rodata the old bodies' real `sprintf` reads: the widget-number format, the icon
    /// animation and group formats, and the icon name table (own names). On hash words the
    /// formatted names overrun the old stack buffers.
    fn names(c: &mut Cpu) {
        for (format, text) in [
            (0x004a_2138, "%d"),
            (0x004a_2488, "%s_S"),
            (0x004a_2490, "%s_R"),
            (0x0046_f840, "%s group"),
        ] {
            difftest::put_c_str(c, format, text);
        }
        for index in 0..14u32 {
            let name = ICON_TEXT + 8 * index;
            difftest::put_c_str(c, name, &format!("icon{index}"));
            c.bus.write32(ICON_NAMES + 4 * index, name);
        }
    }

    macro_rules! pairs {
        ($(($old:ident, $new:ident, $section:ident, $generated:ident, $adapter:ident, $returns:expr)),* $(,)?) => {$(
            fn $old(c: &mut Cpu) {
                ee::$section::$generated(c);
                if $returns { c.bus.write64(RESULT, c.g[V0][0]); }
                finish(c);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                if $returns { c.bus.write64(RESULT, c.g[V0][0]); }
                finish(c);
            }
        )*};
    }

    pairs!(
        (
            old_activate,
            new_activate,
            s04,
            f_001f85c0__generated,
            on_activate_a,
            false
        ),
        (
            old_notify,
            new_notify,
            s04,
            f_001f8908__generated,
            on_widget_notify_a,
            true
        ),
        (
            old_mode1,
            new_mode1,
            s04,
            f_001f8ee0__generated,
            init_mode1_a,
            false
        ),
        (
            old_mode2,
            new_mode2,
            s04,
            f_001f8f48__generated,
            init_mode2_a,
            false
        ),
        (
            old_mode3,
            new_mode3,
            s04,
            f_001f8fb0__generated,
            init_mode3_a,
            false
        ),
        (
            old_mode4,
            new_mode4,
            s04,
            f_001f9018__generated,
            init_mode4_a,
            false
        ),
        (
            old_mode5,
            new_mode5,
            s04,
            f_001f9080__generated,
            init_mode5_a,
            false
        ),
        (
            old_mode6,
            new_mode6,
            s04,
            f_001f90e8__generated,
            init_mode6_a,
            false
        ),
        (
            old_resume,
            new_resume,
            s07,
            f_00289bb8__generated,
            resume_audio_a,
            false
        ),
        (
            old_icon,
            new_icon,
            s04,
            f_001f8df8__generated,
            play_icon_anim_a,
            false
        ),
        (
            old_init,
            new_init,
            s04,
            f_001f8168__generated,
            init_a,
            false
        ),
        (
            old_shutdown,
            new_shutdown,
            s04,
            f_001f88e8__generated,
            shutdown_a,
            false
        ),
        (
            old_action,
            new_action,
            s04,
            f_001f8948__generated,
            on_widget_action_a,
            false
        ),
        (old_ctor, new_ctor, s05, f_002214f8__generated, ctor_a, true),
        (
            old_ctor2,
            new_ctor2,
            s05,
            f_00221558__generated,
            ctor_2_a,
            true
        ),
        (
            old_dtor,
            new_dtor,
            s05,
            f_002215c8__generated,
            dtor_a,
            false
        ),
        (
            old_transition,
            new_transition,
            s04,
            f_001f8448__generated,
            transition_in_a,
            true
        ),
        (
            old_update,
            new_update,
            s04,
            f_001f8728__generated,
            update_a,
            false
        ),
        (
            old_deactivate,
            new_deactivate,
            s04,
            f_001f8720__generated,
            on_deactivate_a,
            false
        ),
        (
            old_input,
            new_input,
            s04,
            f_001f8df0__generated,
            handle_input_a,
            true
        ),
    );

    fn boundary(old: GuestFn, new: GuestFn, entry: u32, seeds: u32) {
        exercise(old, new, seeds, &|c, seed| setup(c, seed, entry));
    }

    fn exercise(old: GuestFn, new: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        fakes::boundary_mapped(old, new, seeds, setup, map, &[]);
        // A separate pass leaves the complete normal-path branch matrix intact.
        if seeds > 8 {
            fakes::boundary_mapped(
                old,
                new,
                8,
                &|c, seed| {
                    setup(c, seed);
                    c.bus.write32(UNWIND_AT, seed % 4);
                },
                map,
                &[],
            );
        }
    }

    // Empty/truncated/full item lists, missing widgets, all four colours, callback
    // mutation of selection/count and noncanonical whole-register previous states.
    #[test]
    fn on_activate_boundary() {
        exercise(old_activate, new_activate, 32, &|c, seed| {
            setup(c, seed, 0x001f_85c0);
            names(c);
        });
    }

    // Full-width notification comparisons, including a low word 6 with nonzero high bits.
    #[test]
    fn on_widget_notify_boundary() {
        exercise(old_notify, new_notify, 32, &|c, seed| {
            setup(c, seed, 0x001f_8908);
            c.g[A2][0] = if seed < 16 {
                seed as u64
            } else {
                0x1234_0000_0000 | (seed % 16) as u64
            };
        });
    }

    #[test]
    fn init_mode1_boundary() {
        boundary(old_mode1, new_mode1, 0x001f_8ee0, 12);
    }

    #[test]
    fn init_mode2_boundary() {
        boundary(old_mode2, new_mode2, 0x001f_8f48, 12);
    }

    #[test]
    fn init_mode3_boundary() {
        boundary(old_mode3, new_mode3, 0x001f_8fb0, 12);
    }

    #[test]
    fn init_mode4_boundary() {
        boundary(old_mode4, new_mode4, 0x001f_9018, 12);
    }

    #[test]
    fn init_mode5_boundary() {
        boundary(old_mode5, new_mode5, 0x001f_9080, 12);
    }

    // Both restart tables, high-word-only true predicates and callbacks changing the
    // live count to negative, zero, one or two before the copy.
    #[test]
    fn init_mode6_boundary() {
        boundary(old_mode6, new_mode6, 0x001f_90e8, 32);
    }

    // Already resumed, paused/quiet, paused/audible and a callback clearing quiet.
    #[test]
    fn resume_game_audio_boundary() {
        exercise(old_resume, new_resume, 16, &|c, seed| {
            setup(c, seed, 0x0028_9bb8);
            c.g[A0][0] = wide(seed, AUDIO);
        });
    }

    // Focus/release, missing frame, running/new animation, full-width frame answers,
    // and screen replacement before PlayFrame.
    #[test]
    fn play_icon_anim_boundary() {
        exercise(old_icon, new_icon, 32, &|c, seed| {
            setup(c, seed, 0x001f_8df8);
            names(c);
            c.g[A1][0] = seed as u64 % 14;
            c.g[A2][0] = u64::from(seed & 1 != 0);
            if seed & 2 != 0 {
                c.bus.write32(THIS + ICON_ANIMATION, 0);
            }
            if seed & 1 == 0 {
                c.bus.write32(THIS + ICON_ANIMATION, ANIMATION);
            }
        });
    }

    // Screen allocation succeeds/fails, missing/present/hidden widgets, both locale
    // paths, callbacks changing items/engine, game-state and restart restrictions.
    // ONLINE = 1/high-bit-only bypasses restart restrictions; game state 0xb must
    // still disable item 6 independently.
    #[test]
    fn init_boundary() {
        exercise(old_init, new_init, 40, &|c, seed| {
            let (fixture_seed, online) = if seed < 32 {
                (seed, 0)
            } else {
                (
                    [1, 9, 13, 2][((seed - 32) % 4) as usize],
                    if seed < 36 { 1 } else { 0x8000_0000 },
                )
            };
            setup(c, fixture_seed, 0x001f_8168);
            c.bus.write32(ONLINE, online);
        });
    }

    #[test]
    fn shutdown_boundary() {
        boundary(old_shutdown, new_shutdown, 0x001f_88e8, 12);
    }

    // Each event and selected item, both enable flags, sound fallback, busy guards,
    // callback changes, null widget and out-of-range events/items.
    #[test]
    fn on_widget_action_boundary() {
        exercise(old_action, new_action, 96, &|c, seed| {
            setup(c, seed, 0x001f_8948);
            let (event, item) = if seed < 32 {
                (5, seed % 16)
            } else {
                ((seed - 32) % 10, seed % 14)
            };
            c.g[A2][0] = event as u64;
            c.bus.write32(OTHER_WIDGET + WIDGET_ID, item);
            c.bus.write32(
                THIS + ENABLED + item * 4,
                u32::from(seed < 16 || seed & 1 != 0),
            );
            c.bus.write32(THIS + BUSY, u32::from(seed & 8 != 0));
            if seed == 95 {
                c.g[A1][0] = 0;
            }
            if seed == 88 {
                c.g[A0][0] = wide(seed, global(GLOBALS, SCREEN_DEPTH_GLOBAL) - ENGINE);
            }
        });
    }

    #[test]
    fn ctor_boundary() {
        boundary(old_ctor, new_ctor, 0x0022_14f8, 12);
    }

    #[test]
    fn ctor_2_boundary() {
        boundary(old_ctor2, new_ctor2, 0x0022_1558, 12);
    }

    #[test]
    fn dtor_boundary() {
        boundary(old_dtor, new_dtor, 0x0022_15c8, 12);
    }

    // First/repeated transition, missing groups, count limits and packed xyz stores.
    #[test]
    fn transition_in_boundary() {
        exercise(old_transition, new_transition, 24, &|c, seed| {
            setup(c, seed, 0x001f_8448);
            names(c);
        });
    }

    // All modes, no/unread messages, pulse lower/interior/upper bounds, HUD absent,
    // pending/idle, and replay callbacks replacing the HUD pointer.
    #[test]
    fn update_boundary() {
        exercise(old_update, new_update, 64, &|c, seed| {
            setup(c, seed, 0x001f_8728);
            let phase = [-0.125f32, 0.0, 0.5, 0.95, 1.0, 1.125][seed as usize % 6];
            let step = if seed & 1 != 0 { 0.125f32 } else { -0.125 };
            c.bus.write32(THIS + PULSE, phase.to_bits());
            c.bus.write32(THIS + PULSE_STEP, step.to_bits());
        });
    }

    #[test]
    fn on_deactivate_boundary() {
        boundary(old_deactivate, new_deactivate, 0x001f_8720, 8);
    }

    #[test]
    fn handle_input_boundary() {
        boundary(old_input, new_input, 0x001f_8df0, 8);
    }
}
