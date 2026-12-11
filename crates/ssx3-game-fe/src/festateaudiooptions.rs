//! Audio-option widget actions and the request-line screen's live compatibility state.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const STATE_VTABLE: u32 = 0x08;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_CONTROLS: u32 = 0x15;
const STATE_FLAGS: u32 = 0x1c;
const STATE_SCREEN: u32 = 0x40;
const STATE_PLAYER: u32 = 0x44;
const WIDGET_SELECTION: u32 = 0x18;
const WIDGET_NAME: u32 = 0x38;
const WIDGET_TEXT_ID: u32 = 0x78;
const WIDGET_TEXT: u32 = 0x7c;
const AUDIO_OPTIONS: u32 = 0x4c;
const AUDIO_SELECTED_TEXT: u32 = 0x5c;
const AUDIO_NORMAL_TEXT: u32 = 0x60;
const AUDIO_TOGGLES: u32 = 0x64;
const AUDIO_CHARACTER: u32 = 0x70;
const AUDIO_IN_STORE: u32 = 0x74;
const AUDIO_MODE: u32 = 0x78;
const AUDIO_PLAYLIST_AVAILABLE: u32 = 0x7c;
const REQUEST_COUNT: u32 = 0x14c;
const REQUEST_FIRST: u32 = 0x150;
const REQUEST_CHARACTER: u32 = 0x48;
const REQUEST_SONG_ORDER: u32 = 0x4c;
const REQUEST_PLAYLIST: u32 = 0x158;
const REQUEST_OWNED_SONGS: u32 = 0x160;
const REQUEST_MONEY: u32 = 0x168;
const REQUEST_IN_STORE: u32 = 0x16c;
const REQUEST_MENU: u32 = 0x170;
const REQUEST_TITLES: u32 = 0x174;
const REQUEST_CHECKMARKS: u32 = 0x194;
const REQUEST_CURRENT_TITLE: u32 = 0x1b4;
const REQUEST_CURRENT_ARTIST: u32 = 0x1b8;
const REQUEST_FREE_MARKERS: u32 = 0x1bc;
const REQUEST_ARTIST: u32 = 0x1d4;
const REQUEST_COST_TEXT: u32 = 0x1d8;
const REQUEST_COST: u32 = 0x1dc;
const REQUEST_CASH: u32 = 0x1e0;
const REQUEST_COUNT_TEXT: u32 = 0x1e4;
const REQUEST_HELP: u32 = 0x1e8;
const REQUEST_UP: u32 = 0x1ec;
const REQUEST_DOWN: u32 = 0x1f0;
const REQUEST_SELECT_TEXT: u32 = 0x1f4;
const REQUEST_SELECT_ICON: u32 = 0x1f8;
const REQUEST_PREVIEW_TEXT: u32 = 0x1fc;
const REQUEST_PREVIEW_ICON: u32 = 0x200;
const REQUEST_CHECKBOX: u32 = 0x204;
const REQUEST_EMPTY_BOX: u32 = 0x208;
const REQUEST_DOLLAR_SIGN: u32 = 0x20c;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATES: u32 = 0x18;
const ENGINE_TEXTURES: u32 = 0x58;
const APP_RACE: u32 = 0x84;
const AUDIO_FE_SONG_COUNT: u32 = 0x504;
const SHOW_SLOT: u32 = 0x48;
const ENABLE_SLOT: u32 = 0x30;
const NET_EVENT_SLOT: u32 = 0xc0;
const NEXT_STATE_SLOT: u32 = 0x28;

const HASH: u32 = 0x0031_7670;
const FIND_STATE: u32 = 0x0039_f9d8;
const STATE_SHUTDOWN: u32 = 0x0039_e4a0;
const BASE_ACTIVATE: u32 = 0x0018_6518;
const SONG_NAMES: u32 = 0x0019_7bc8;
const SONG_ICONS: u32 = 0x0019_7ca0;
const SCROLL_ARROWS: u32 = 0x0019_7db8;
const SONG_COUNT: u32 = 0x0019_8118;
const REFRESH_LIST: u32 = 0x0019_7b88;
const NOW_PLAYING: u32 = 0x0019_7e70;
const BUTTON_TEXT: u32 = 0x0019_8340;
const HELP_TEXT: u32 = 0x0019_81f8;
const HUD_NAME: u32 = 0x004a_18a8;
const BE_GET: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const SET_AUDIO_MODE: u32 = 0x0015_87f8;
const AUDIO_GET: u32 = 0x0028_b180;
const AUDIO_SET_MODE: u32 = 0x0028_bf78;
const ALLOC: u32 = 0x0031_7d70;
const REQUEST_CTOR: u32 = 0x0019_6b90;
const PUSH_SPECIAL: u32 = 0x0039_f320;
const SWITCH_STATE: u32 = 0x0039_f400;
const POP_STATE: u32 = 0x0039_f190;
const FIND_WIDGET: u32 = 0x0039_d860;
const SET_TEXT: u32 = 0x003a_1000;
const STATE_CTOR: u32 = 0x0039_e2a0;
const PLAYER_CONTROL_MASK: u32 = 0x001a_1cd0;
const FILL: u32 = 0x003e_6448;
const FIND_RESOURCE: u32 = 0x0039_8380;
const GET_CHARACTER: u32 = 0x0014_7488;
const GET_MONEY: u32 = 0x0015_0928;
const GET_OWNED_SONGS: u32 = 0x0015_8728;
const GET_PLAYLIST: u32 = 0x0015_8750;
const GENERATE_PLAYLIST: u32 = 0x0019_7ad8;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const RESET_SCROLL: u32 = 0x0039_b760;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn pointer(object: u64, offset: u32) -> u64 {
    sx(field(object, offset))
}

// Pointers and song bitsets cross these interfaces in whole 64-bit registers.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, vtable_offset: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, vtable_offset));
    let entry = field(table, slot);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(4)) as u32;
    (sx((object as u32).wrapping_add(delta)), target)
}

fn widget_flag(c: &mut Cpu, widget: u64, slot: u32, enabled: bool) -> Flow {
    let (adjusted, target) = virtual_target(c, widget, STATE_VTABLE, slot);
    call(c, target, &[adjusted, u64::from(enabled), widget])?;
    Ok(())
}

fn racing(c: &mut Cpu, app_slot: u32) -> bool {
    let app = c.lw(app_slot);
    c.lw(field(app, APP_RACE)) != 0
}

pub fn update_scroll_arrows(c: &mut Cpu, this: u64) -> Flow {
    let first = c.lw(field(this, REQUEST_FIRST));
    let up = c.lw(field(this, REQUEST_UP));
    widget_flag(c, up, SHOW_SLOT, first != 0)?;
    let first = c.lw(field(this, REQUEST_FIRST)) as u32;
    let count = c.lw(field(this, REQUEST_COUNT)) as i64;
    let has_more = (first.wrapping_add(8) as i32 as i64) < count;
    let down = c.lw(field(this, REQUEST_DOWN));
    widget_flag(c, down, SHOW_SLOT, has_more)
}

pub fn refresh_list(c: &mut Cpu, this: u64) -> Flow {
    for target in [SONG_NAMES, SONG_ICONS, SCROLL_ARROWS, SONG_COUNT] {
        call(c, target, &[this])?;
    }
    Ok(())
}

pub fn on_widget_notify(c: &mut Cpu, this: u64, event: u64, channel: u64) -> u32 {
    if event == 6 && sx((channel as u32).wrapping_sub(2)) < 3 {
        let accepted = match channel {
            2 | 3 => c.lw(field(this, AUDIO_PLAYLIST_AVAILABLE)) == 0,
            4 => {
                c.lw(field(this, AUDIO_IN_STORE)) == 0
                    && c.lw(field(this, AUDIO_PLAYLIST_AVAILABLE)) == 0
            }
            _ => false,
        };
        return if accepted { 0x10 } else { 0x101 };
    }
    if sx((event as u32).wrapping_sub(8)) < 2 {
        0
    } else {
        0x101
    }
}

fn notify_hud(c: &mut Cpu, this: u64, event: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let manager = pointer(engine, ENGINE_STATES);
    let name = call(c, HASH, &[HUD_NAME as u64])?;
    let hud = call(c, FIND_STATE, &[manager, name])?;
    if hud != 0 {
        let (adjusted, target) = virtual_target(c, hud, STATE_VTABLE, NET_EVENT_SLOT);
        call(c, target, &[adjusted, event, 0, hud])?;
    }
    Ok(())
}

pub fn shutdown(c: &mut Cpu, this: u64, app_slot: u32) -> Flow {
    if racing(c, app_slot) {
        notify_hud(c, this, 4)?;
    }
    call(c, STATE_SHUTDOWN, &[this])?;
    Ok(())
}

pub fn on_activate(c: &mut Cpu, this: u64, payload: u64) -> Flow {
    call(c, BASE_ACTIVATE, &[this, payload])?;
    c.sw(field(this, REQUEST_FIRST), 0);
    call(c, REFRESH_LIST, &[this])?;
    call(c, NOW_PLAYING, &[this])?;
    call(c, BUTTON_TEXT, &[this, 0])?;
    call(c, HELP_TEXT, &[this, 0])?;
    Ok(())
}

pub fn on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let name = c.lw(field(widget, WIDGET_NAME));
    // The duplicate "2box" lookup is present in retail, including its second call.
    for (text_name, index) in [
        (0x004a_1830, 0),
        (0x004a_1838, 2),
        (0x004a_1840, 1),
        (0x004a_1840, 1),
        (0x004a_1848, 3),
    ] {
        let expected = call(c, HASH, &[text_name])?;
        if name == expected {
            let mode = c.lw(field(this, AUDIO_MODE));
            c.sw(field(this, AUDIO_OPTIONS + index * 4), widget);
            let text_offset = if mode == index as u64 {
                AUDIO_SELECTED_TEXT
            } else {
                AUDIO_NORMAL_TEXT
            };
            let text = c.lw(field(this, text_offset));
            c.sw(field(widget, WIDGET_TEXT_ID), u64::MAX);
            c.sw(field(widget, WIDGET_TEXT), text);
            return Ok(());
        }
    }
    for (text_name, index, cached) in [
        (0x0046_0420, 0, None),
        (0x0046_0430, 2, None),
        (0x0046_0440, 1, Some(AUDIO_TOGGLES + 4)),
        (0x0046_0450, 4, Some(AUDIO_TOGGLES)),
        (0x0046_0460, 3, Some(AUDIO_TOGGLES + 8)),
    ] {
        let expected = call(c, HASH, &[text_name])?;
        if name == expected {
            if let Some(offset) = cached {
                c.sw(field(this, offset), widget);
            }
            c.sw(field(widget, WIDGET_SELECTION), index);
            return Ok(());
        }
    }
    Ok(())
}

fn apply_audio_mode(c: &mut Cpu, this: u64) -> Flow {
    let be = call(c, BE_GET, &[])?;
    let rewards = call(c, BE_INTERFACE, &[be, 13])?;
    let player = c.lb(field(this, STATE_PLAYER));
    let character = c.lw(field(this, AUDIO_CHARACTER));
    let mode = c.lw(field(this, AUDIO_MODE));
    call(c, SET_AUDIO_MODE, &[rewards, player, character, mode])?;
    let audio = call(c, AUDIO_GET, &[])?;
    let mode = c.lw(field(this, AUDIO_MODE));
    call(c, AUDIO_SET_MODE, &[audio, mode])?;
    Ok(())
}

pub fn on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u64, app_slot: u32) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match event {
        5 => {
            let index = c.lw(field(widget, WIDGET_SELECTION));
            match index {
                0..=3 => {
                    if (index == 1 || index == 3)
                        && c.lw(field(this, AUDIO_PLAYLIST_AVAILABLE)) == 0
                    {
                        return Ok(());
                    }
                    let old_mode = c.lw(field(this, AUDIO_MODE)) as u32;
                    let options = pointer(this, AUDIO_OPTIONS);
                    let text = c.lw(field(this, AUDIO_NORMAL_TEXT));
                    let previous = c.lw(field(options, old_mode.wrapping_mul(4)));
                    c.sw(field(previous, WIDGET_TEXT_ID), u64::MAX);
                    c.sw(field(previous, WIDGET_TEXT), text);
                    let selected = c.lw(field(widget, WIDGET_SELECTION));
                    let text = c.lw(field(this, AUDIO_SELECTED_TEXT));
                    c.sw(field(this, AUDIO_MODE), selected);
                    let current = c.lw(field(options, (selected as u32).wrapping_mul(4)));
                    c.sw(field(current, WIDGET_TEXT_ID), u64::MAX);
                    c.sw(field(current, WIDGET_TEXT), text);
                    apply_audio_mode(c, this)?;
                }
                4 => {
                    if c.lw(field(this, AUDIO_IN_STORE)) == 0
                        && c.lw(field(this, AUDIO_PLAYLIST_AVAILABLE)) == 0
                    {
                        return Ok(());
                    }
                    let allocation = call(c, ALLOC, &[0x210, 0x0046_0470, 0, 0])?;
                    let engine = c.lw(field(this, STATE_ENGINE));
                    let player = c.lb(field(this, STATE_PLAYER));
                    let in_store = c.lw(field(this, AUDIO_IN_STORE));
                    let request = call(c, REQUEST_CTOR, &[allocation, engine, player, in_store])?;
                    if racing(c, app_slot) {
                        let flags = c.lw(field(request, STATE_FLAGS));
                        c.sw(field(request, STATE_FLAGS), (flags & !0x3f00) | 0x100);
                        let engine = c.lw(field(this, STATE_ENGINE));
                        call(
                            c,
                            PUSH_SPECIAL,
                            &[pointer(engine, ENGINE_STATES), request, 0, 0],
                        )?;
                    } else {
                        let engine = c.lw(field(this, STATE_ENGINE));
                        call(c, SWITCH_STATE, &[pointer(engine, ENGINE_STATES), request])?;
                    }
                }
                _ => {}
            }
        }
        6 => {
            apply_audio_mode(c, this)?;
            if racing(c, app_slot) {
                let engine = c.lw(field(this, STATE_ENGINE));
                call(c, POP_STATE, &[pointer(engine, ENGINE_STATES), 1])?;
            } else {
                let engine = c.lw(field(this, STATE_ENGINE));
                let index = c.lw(field(widget, WIDGET_SELECTION));
                let custom = c.lw(field(engine, ENGINE_CUSTOM));
                let (adjusted, target) = virtual_target(c, custom, 4, NEXT_STATE_SLOT);
                let next = call(c, target, &[adjusted, this, index, custom])?;
                if next != 0 {
                    let engine = c.lw(field(this, STATE_ENGINE));
                    call(c, SWITCH_STATE, &[pointer(engine, ENGINE_STATES), next])?;
                }
            }
        }
        1 => {
            let name = call(c, HASH, &[0x0046_0488])?;
            let screen = c.lw(field(this, STATE_SCREEN));
            let description = call(c, FIND_WIDGET, &[screen, name])?;
            if description == 0 {
                return Ok(());
            }
            let index = c.lw(field(widget, WIDGET_SELECTION));
            let mut disabled = [false; 3];
            let text = match index {
                0 => Some(0x0046_0498),
                2 => Some(0x0046_04b0),
                1 | 3 => {
                    if c.lw(field(this, AUDIO_PLAYLIST_AVAILABLE)) != 0 {
                        Some(if index == 1 { 0x0046_0510 } else { 0x0046_0528 })
                    } else if racing(c, app_slot) {
                        disabled[if index == 1 { 1 } else { 2 }] = true;
                        Some(0x0046_04c0)
                    } else if c.lw(field(this, AUDIO_IN_STORE)) != 0 {
                        Some(0x0046_04e0)
                    } else {
                        Some(0x0046_04f8)
                    }
                }
                4 => {
                    if c.lw(field(this, AUDIO_IN_STORE)) != 0
                        || c.lw(field(this, AUDIO_PLAYLIST_AVAILABLE)) != 0
                    {
                        Some(0x0046_0540)
                    } else if racing(c, app_slot) {
                        disabled[0] = true;
                        Some(0x0046_04c0)
                    } else {
                        Some(0x0046_04f8)
                    }
                }
                _ => None,
            };
            if let Some(text) = text {
                let text_id = call(c, HASH, &[text])?;
                call(c, SET_TEXT, &[description, text_id])?;
            }
            if racing(c, app_slot) {
                for (i, flag) in disabled.into_iter().enumerate() {
                    let toggle = c.lw(field(this, AUDIO_TOGGLES + i as u32 * 4));
                    widget_flag(c, toggle, ENABLE_SLOT, flag)?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn request_line_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    player: u64,
    in_store: u64,
) -> Result<u64, Unwound> {
    let player_byte = player as u8 as i8 as i64 as u64;
    call(
        c,
        STATE_CTOR,
        &[this, engine, sx((player as u32) << 24), in_store],
    )?;
    c.sw(field(this, STATE_KIND), 17);
    c.sw(field(this, STATE_VTABLE), 0x0046_9378);
    c.sb(field(this, STATE_PLAYER), player_byte);
    let engine = c.lw(field(this, STATE_ENGINE));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    if custom != 0 {
        let controls = call(c, PLAYER_CONTROL_MASK, &[custom, player_byte])?;
        c.sb(field(this, STATE_CONTROLS), controls);
    }
    call(c, FILL, &[pointer(this, REQUEST_SONG_ORDER), 0, 0x100])?;
    c.sw(field(this, REQUEST_COUNT), 0);
    c.sw(field(this, REQUEST_FIRST), 0);
    c.sw(field(this, REQUEST_MENU), 0);
    for i in 0..8 {
        c.sw(field(this, REQUEST_TITLES + i * 4), 0);
        c.sw(field(this, REQUEST_CHECKMARKS + i * 4), 0);
    }
    c.sw(field(this, REQUEST_CURRENT_TITLE), 0);
    c.sw(field(this, REQUEST_CURRENT_ARTIST), 0);
    for i in (0..6).rev() {
        c.sw(field(this, REQUEST_FREE_MARKERS + i * 4), 0);
    }
    c.sw(field(this, REQUEST_IN_STORE), in_store);
    for offset in [
        REQUEST_ARTIST,
        REQUEST_COST,
        REQUEST_COST_TEXT,
        REQUEST_CASH,
        REQUEST_COUNT_TEXT,
        REQUEST_HELP,
        REQUEST_UP,
        REQUEST_DOWN,
        REQUEST_SELECT_TEXT,
        REQUEST_SELECT_ICON,
        REQUEST_PREVIEW_TEXT,
        REQUEST_PREVIEW_ICON,
    ] {
        c.sw(field(this, offset), 0);
    }
    c.sd(field(this, REQUEST_PLAYLIST), 0);
    for (name, destination) in [
        (0x0045_da48, REQUEST_CHECKBOX),
        (0x0045_da38, REQUEST_EMPTY_BOX),
        (0x0045_da58, REQUEST_DOLLAR_SIGN),
    ] {
        let engine = c.lw(field(this, STATE_ENGINE));
        let hash = call(c, HASH, &[name])?;
        let resource = call(c, FIND_RESOURCE, &[pointer(engine, ENGINE_TEXTURES), hash])?;
        c.sw(field(this, destination), resource);
    }
    let be = call(c, BE_GET, &[])?;
    let players = call(c, BE_INTERFACE, &[be, 1])?;
    let player = c.lb(field(this, STATE_PLAYER));
    let character = call(c, GET_CHARACTER, &[players, player])?;
    c.sw(field(this, REQUEST_CHARACTER), character);
    let be = call(c, BE_GET, &[])?;
    let economy = call(c, BE_INTERFACE, &[be, 11])?;
    let character = c.lw(field(this, REQUEST_CHARACTER));
    let player = c.lb(field(this, STATE_PLAYER));
    let money = call(c, GET_MONEY, &[economy, player, character])?;
    c.sw(field(this, REQUEST_MONEY), money);
    let be = call(c, BE_GET, &[])?;
    let rewards = call(c, BE_INTERFACE, &[be, 13])?;
    let player = c.lb(field(this, STATE_PLAYER));
    let character = c.lw(field(this, REQUEST_CHARACTER));
    let owned = call(c, GET_OWNED_SONGS, &[rewards, player, character])?;
    let player = c.lb(field(this, STATE_PLAYER));
    let character = c.lw(field(this, REQUEST_CHARACTER));
    c.sd(field(this, REQUEST_OWNED_SONGS), owned);
    let playlist = call(c, GET_PLAYLIST, &[rewards, player, character])?;
    c.sd(field(this, REQUEST_PLAYLIST), playlist);
    let audio = call(c, AUDIO_GET, &[])?;
    let count = c.lw(field(audio, AUDIO_FE_SONG_COUNT));
    c.sw(field(this, REQUEST_COUNT), count);
    call(c, GENERATE_PLAYLIST, &[this])?;
    Ok(this)
}

pub fn request_line_init(c: &mut Cpu, this: u64, app_slot: u32) -> Flow {
    let screen_name = if racing(c, app_slot) {
        notify_hud(c, this, 3)?;
        0x0046_0578
    } else {
        0x004a_18b0
    };
    let engine = c.lw(field(this, STATE_ENGINE));
    let name = call(c, HASH, &[screen_name])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    let count = c.lbu(field(this, REQUEST_COUNT));
    let menu = c.lw(field(this, REQUEST_MENU));
    call(c, RESET_SCROLL, &[menu, count])?;
    Ok(())
}

pub fn transition_in(c: &mut Cpu, this: u64, first_time: u64) -> Result<u32, Unwound> {
    if first_time != 0 {
        call(c, SCROLL_ARROWS, &[this])?;
        call(c, BUTTON_TEXT, &[this, 0])?;
        call(c, HELP_TEXT, &[this, 0])?;
    }
    Ok(0)
}

macro_rules! void_adapter {
    ($name:ident, $body:ident, [$($arg:literal),*]) => {
        fn $name(c: &mut Cpu) {
            let args = [$(abi::arg64(c, $arg)),*];
            let ra = c.g[RA][0];
            if $body(c, $(args[$arg]),*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

void_adapter!(scroll_a, update_scroll_arrows, [0]);
void_adapter!(refresh_a, refresh_list, [0]);
void_adapter!(activate_a, on_activate, [0, 1]);
void_adapter!(created_a, on_widget_created, [0, 1]);

fn notify_a(c: &mut Cpu) {
    let (this, event, channel) = (abi::arg64(c, 0), abi::arg64(c, 2), abi::arg64(c, 3));
    let result = on_widget_notify(c, this, event, channel);
    abi::set_ret(c, result);
    abi::ret(c);
}

fn shutdown_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    let ra = c.g[RA][0];
    if shutdown(c, this, app_slot).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn action_a(c: &mut Cpu) {
    let (this, widget, event) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    let ra = c.g[RA][0];
    if on_widget_action(c, this, widget, event, app_slot).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ctor_a(c: &mut Cpu) {
    let args = [
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        abi::arg64(c, 3),
    ];
    let ra = c.g[RA][0];
    if let Ok(result) = request_line_ctor(c, args[0], args[1], args[2], args[3]) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn init_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    let ra = c.g[RA][0];
    if request_line_init(c, this, app_slot).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn transition_a(c: &mut Cpu) {
    let (this, first_time) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = transition_in(c, this, first_time) {
        abi::set_ret(c, result);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        SCROLL_ARROWS,
        scroll_a,
        "cFEStateRequestLine_UpdateScrollArrows",
    ),
    (REFRESH_LIST, refresh_a, "cFEStateRequestLine_RefreshList"),
    (0x0019_6b08, notify_a, "cFEStateAudioOptions_OnWidgetNotify"),
    (0x0019_6e80, shutdown_a, "cFEStateRequestLine_Shutdown"),
    (0x0019_6f00, activate_a, "cFEStateRequestLine_OnActivate"),
    (
        0x0019_6540,
        created_a,
        "cFEStateAudioOptions_OnWidgetCreated",
    ),
    (0x0019_66e0, action_a, "cFEStateAudioOptions_OnWidgetAction"),
    (REQUEST_CTOR, ctor_a, "cFEStateRequestLine_ctor"),
    (0x0019_6db0, init_a, "cFEStateRequestLine_Init"),
    (
        0x0019_6f50,
        transition_a,
        "cFEStateRequestLine_TransitionIn",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f030;
    const MAGIC: u32 = 0x6e12_0001;
    const BASE: u32 = DATA + 0x70000;
    const SELF: u32 = BASE;
    const WIDGET: u32 = BASE + 0x400;
    const UP: u32 = BASE + 0x600;
    const DOWN: u32 = BASE + 0x800;
    const ENGINE: u32 = BASE + 0xa00;
    const ENGINE2: u32 = BASE + 0xc00;
    const APP: u32 = BASE + 0xe00;
    const HUD: u32 = BASE + 0x1000;
    const WIDGET_TABLE: u32 = BASE + 0x1200;
    const HUD_TABLE: u32 = BASE + 0x1400;
    const COUNT: u32 = BASE + 0x1800;
    const UNWIND_AT: u32 = BASE + 0x1804;
    const FLAGS: u32 = BASE + 0x1808;
    const FOUND_STATE: u32 = BASE + 0x1810;
    const RESULT: u32 = BASE + 0x1818;
    const HASH_INDEX: u32 = BASE + 0x1820;
    const HASH_MATCH: u32 = BASE + 0x1824;
    const FOUND_WIDGET: u32 = BASE + 0x1828;
    const NEXT_ANSWER: u32 = BASE + 0x1830;
    const SCREEN_ANSWER: u32 = BASE + 0x1838;
    const CUSTOM: u32 = BASE + 0x1600;
    const CUSTOM_TABLE: u32 = BASE + 0x1700;
    const REQUEST: u32 = BASE + 0x3000;
    const DESCRIPTION: u32 = BASE + 0x3300;
    const AUDIO: u32 = BASE + 0x3400;
    const OPTION: u32 = BASE + 0x1a00;
    const JOURNAL: u32 = BASE + 0x2000;
    const MUTATE_SCROLL: u32 = 1;
    const MUTATE_ENGINE: u32 = 2;
    const SCRIPT_HASH: u32 = 4;
    const WIDE_HASH: u32 = 8;
    const MUTATE_ACTION: u32 = 16;
    const CHANGE_RACE: u32 = 32;
    const MUTATE_CTOR: u32 = 64;
    const SHOW: u32 = 0x003a_4a88;
    const NET_EVENT: u32 = 0x003a_5b40;
    const ENABLE: u32 = 0x003a_4a28;
    const NEXT_STATE: u32 = 0x001a_16c0;

    fn wide(seed: u32, value: u32) -> u64 {
        value as u64
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    // Supplied arguments have an independent full-width journal. None of these
    // concrete interfaces consumes t0-t3 or f14-f15.
    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 4] {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 64);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x30;
        c.bus.write32(at, target);
        for (i, &arg) in args.iter().take(argc).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, arg);
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        args
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $generated:path, $body:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                ($body)(c);
            }
        };
    }

    fake!(
        show,
        PREV_SHOW,
        ee::s13::f_003a4a88__generated,
        |c: &mut Cpu| {
            record(c, SHOW, 2);
            if c.bus.read32(FLAGS) & MUTATE_SCROLL != 0 {
                c.bus.write32(SELF + REQUEST_FIRST, 3);
                c.bus.write32(SELF + REQUEST_COUNT, 12);
                c.bus.write32(SELF + REQUEST_DOWN, DOWN + 0x100);
            }
        }
    );
    fake!(
        hash,
        PREV_HASH,
        ee::s10::f_00317670__generated,
        |c: &mut Cpu| {
            let args = record(c, HASH, 1);
            c.g[V0][0] = sx((args[0] as u32) ^ 0x8123_4000);
            let n = c.bus.read32(HASH_INDEX);
            c.bus.write32(HASH_INDEX, n + 1);
            if c.bus.read32(FLAGS) & SCRIPT_HASH != 0 {
                c.g[V0][0] = if n == c.bus.read32(HASH_MATCH) {
                    if c.bus.read32(FLAGS) & WIDE_HASH != 0 {
                        0x0000_0000_8123_4000
                    } else {
                        sx(0x8123_4000)
                    }
                } else {
                    sx(0x8123_5000 + n)
                };
                c.bus.write32(WIDGET + WIDGET_NAME, 0xfeed_0000 + n);
            }
            if c.bus.read32(FLAGS) & MUTATE_ENGINE != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            }
        }
    );
    fake!(
        find_state,
        PREV_FIND_STATE,
        ee::s13::f_0039f9d8__generated,
        |c: &mut Cpu| {
            record(c, FIND_STATE, 2);
            c.g[V0][0] = c.bus.read64(FOUND_STATE);
        }
    );
    fake!(
        net_event,
        PREV_NET_EVENT,
        ee::s13::f_003a5b40__generated,
        |c: &mut Cpu| {
            record(c, NET_EVENT, 4);
        }
    );

    macro_rules! simple_fake {
        ($name:ident, $previous:ident, $generated:path, $target:ident, $argc:literal) => {
            fake!($name, $previous, $generated, |c: &mut Cpu| {
                record(c, $target, $argc);
            });
        };
    }

    simple_fake!(
        song_names,
        PREV_SONG_NAMES,
        ee::s02::f_00197bc8__generated,
        SONG_NAMES,
        1
    );
    simple_fake!(
        song_icons,
        PREV_SONG_ICONS,
        ee::s02::f_00197ca0__generated,
        SONG_ICONS,
        1
    );
    simple_fake!(
        scroll,
        PREV_SCROLL,
        ee::s02::f_00197db8__generated,
        SCROLL_ARROWS,
        1
    );
    simple_fake!(
        song_count,
        PREV_SONG_COUNT,
        ee::s02::f_00198118__generated,
        SONG_COUNT,
        1
    );
    fake!(
        refresh,
        PREV_REFRESH,
        ee::s02::f_00197b88__generated,
        |c: &mut Cpu| {
            let args = record(c, REFRESH_LIST, 1);
            let first = c.bus.read32(field(args[0], REQUEST_FIRST));
            c.bus.write32(JOURNAL + 0xc04, first);
        }
    );
    simple_fake!(
        now_playing,
        PREV_NOW_PLAYING,
        ee::s02::f_00197e70__generated,
        NOW_PLAYING,
        1
    );
    simple_fake!(
        buttons,
        PREV_BUTTONS,
        ee::s03::f_00198340__generated,
        BUTTON_TEXT,
        2
    );
    simple_fake!(
        help,
        PREV_HELP,
        ee::s02::f_001981f8__generated,
        HELP_TEXT,
        2
    );
    fake!(
        base_activate,
        PREV_BASE_ACTIVATE,
        ee::s02::f_00186518__generated,
        |c: &mut Cpu| {
            let args = record(c, BASE_ACTIVATE, 2);
            let first = c.bus.read32(field(args[0], REQUEST_FIRST));
            c.bus.write32(JOURNAL + 0xc00, first);
        }
    );
    simple_fake!(
        base_shutdown,
        PREV_BASE_SHUTDOWN,
        ee::s13::f_0039e4a0__generated,
        STATE_SHUTDOWN,
        1
    );
    simple_fake!(
        be_get,
        PREV_BE_GET,
        ee::s01::f_0014dc80__generated,
        BE_GET,
        0
    );
    simple_fake!(
        be_interface,
        PREV_BE_INTERFACE,
        ee::s01::f_0014dd58__generated,
        BE_INTERFACE,
        2
    );
    simple_fake!(
        set_audio_mode,
        PREV_SET_AUDIO_MODE,
        ee::s01::f_001587f8__generated,
        SET_AUDIO_MODE,
        4
    );
    simple_fake!(
        push_special,
        PREV_PUSH_SPECIAL,
        ee::s13::f_0039f320__generated,
        PUSH_SPECIAL,
        4
    );
    simple_fake!(
        switch_state,
        PREV_SWITCH_STATE,
        ee::s13::f_0039f400__generated,
        SWITCH_STATE,
        2
    );
    simple_fake!(
        pop_state,
        PREV_POP_STATE,
        ee::s13::f_0039f190__generated,
        POP_STATE,
        2
    );
    fake!(
        audio_get,
        PREV_AUDIO_GET,
        ee::s07::f_0028b180__generated,
        |c: &mut Cpu| {
            record(c, AUDIO_GET, 0);
            c.g[V0][0] = AUDIO as u64;
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + AUDIO_MODE, 2);
            }
        }
    );
    fake!(
        audio_set_mode,
        PREV_AUDIO_SET_MODE,
        ee::s07::f_0028bf78__generated,
        |c: &mut Cpu| {
            record(c, AUDIO_SET_MODE, 2);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
                c.bus.write32(WIDGET + WIDGET_SELECTION, 3);
            }
        }
    );
    fake!(
        allocate,
        PREV_ALLOCATE,
        ee::s10::f_00317d70__generated,
        |c: &mut Cpu| {
            record(c, ALLOC, 4);
            c.g[V0][0] = wide(1, REQUEST);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
                c.bus.write8(SELF + STATE_PLAYER, 0x80);
                c.bus.write32(SELF + AUDIO_IN_STORE, 0x8000_0001);
            }
        }
    );
    fake!(
        request_ctor,
        PREV_REQUEST_CTOR,
        ee::s02::f_00196b90__generated,
        |c: &mut Cpu| {
            record(c, REQUEST_CTOR, 4);
            c.g[V0][0] = wide(2, REQUEST);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE);
            }
        }
    );
    fake!(
        find_widget,
        PREV_FIND_WIDGET,
        ee::s13::f_0039d860__generated,
        |c: &mut Cpu| {
            record(c, FIND_WIDGET, 2);
            c.g[V0][0] = c.bus.read64(FOUND_WIDGET);
        }
    );
    fake!(
        set_text,
        PREV_SET_TEXT,
        ee::s13::f_003a1000__generated,
        |c: &mut Cpu| {
            record(c, SET_TEXT, 2);
            if c.bus.read32(FLAGS) & CHANGE_RACE != 0 {
                let race = c.bus.read32(APP + APP_RACE);
                c.bus.write32(APP + APP_RACE, race ^ 1);
            }
        }
    );
    fake!(
        enable,
        PREV_ENABLE,
        ee::s13::f_003a4a28__generated,
        |c: &mut Cpu| {
            record(c, ENABLE, 2);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + AUDIO_TOGGLES + 4, UP);
                c.bus.write32(SELF + AUDIO_TOGGLES + 8, DOWN + 0x100);
            }
        }
    );
    fake!(
        next_state,
        PREV_NEXT_STATE,
        ee::s03::f_001a16c0__generated,
        |c: &mut Cpu| {
            record(c, NEXT_STATE, 4);
            c.g[V0][0] = c.bus.read64(NEXT_ANSWER);
            if c.bus.read32(FLAGS) & MUTATE_ACTION != 0 {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE);
            }
        }
    );
    fake!(
        state_ctor,
        PREV_STATE_CTOR,
        ee::s13::f_0039e2a0__generated,
        |c: &mut Cpu| {
            let args = record(c, STATE_CTOR, 2);
            for offset in 0..0x48 {
                c.bus.write8(field(args[0], offset), 0xa5);
            }
            c.bus.write32(field(args[0], STATE_ENGINE), args[1] as u32);
        }
    );
    simple_fake!(
        control_mask,
        PREV_CONTROL_MASK,
        ee::s03::f_001a1cd0__generated,
        PLAYER_CONTROL_MASK,
        2
    );
    fake!(
        fill,
        PREV_FILL,
        ee::s14::f_003e6448__generated,
        |c: &mut Cpu| {
            let args = record(c, FILL, 3);
            assert_eq!(args[2], 0x100);
            for offset in 0..args[2] as u32 {
                c.bus.write8(field(args[0], offset), args[1] as u8);
            }
        }
    );
    fake!(
        find_resource,
        PREV_FIND_RESOURCE,
        ee::s13::f_00398380__generated,
        |c: &mut Cpu| {
            record(c, FIND_RESOURCE, 2);
            if c.bus.read32(FLAGS) & MUTATE_CTOR != 0 {
                let engine = if c.bus.read32(HASH_INDEX) & 1 == 0 {
                    ENGINE
                } else {
                    ENGINE2
                };
                c.bus.write32(SELF + STATE_ENGINE, engine);
            }
        }
    );
    fake!(
        get_character,
        PREV_GET_CHARACTER,
        ee::s01::f_00147488__generated,
        |c: &mut Cpu| {
            record(c, GET_CHARACTER, 2);
            c.g[V0][0] = 0x1234_5678_8123_abcd;
            if c.bus.read32(FLAGS) & MUTATE_CTOR != 0 {
                c.bus.write8(SELF + STATE_PLAYER, 0xfe);
            }
        }
    );
    simple_fake!(
        get_money,
        PREV_GET_MONEY,
        ee::s01::f_00150928__generated,
        GET_MONEY,
        3
    );
    fake!(
        get_owned,
        PREV_GET_OWNED,
        ee::s01::f_00158728__generated,
        |c: &mut Cpu| {
            record(c, GET_OWNED_SONGS, 3);
            c.g[V0][0] = 0xfedc_ba98_7654_3210;
            if c.bus.read32(FLAGS) & MUTATE_CTOR != 0 {
                c.bus.write8(SELF + STATE_PLAYER, 0x7f);
                c.bus.write32(SELF + REQUEST_CHARACTER, 0x8123_abce);
            }
        }
    );
    fake!(
        get_playlist,
        PREV_GET_PLAYLIST,
        ee::s01::f_00158750__generated,
        |c: &mut Cpu| {
            record(c, GET_PLAYLIST, 3);
            c.g[V0][0] = 0x0123_4567_89ab_cdef;
        }
    );
    simple_fake!(
        generate_playlist,
        PREV_GENERATE_PLAYLIST,
        ee::s02::f_00197ad8__generated,
        GENERATE_PLAYLIST,
        1
    );
    fake!(
        create_screen,
        PREV_CREATE_SCREEN,
        ee::s13::f_00397cc0__generated,
        |c: &mut Cpu| {
            record(c, CREATE_SCREEN, 4);
            c.g[V0][0] = c.bus.read64(SCREEN_ANSWER);
            c.bus.write32(SELF + REQUEST_MENU, DESCRIPTION);
            c.bus.write32(SELF + REQUEST_COUNT, 0x1234_5681);
        }
    );
    fake!(
        start_screen,
        PREV_START_SCREEN,
        ee::s13::f_0039c870__generated,
        |c: &mut Cpu| {
            record(c, START_SCREEN, 3);
            c.bus.write32(SELF + REQUEST_MENU, WIDGET);
            c.bus.write32(SELF + REQUEST_COUNT, 0xfedc_baff);
        }
    );
    simple_fake!(
        reset_scroll,
        PREV_RESET_SCROLL,
        ee::s13::f_0039b760__generated,
        RESET_SCROLL,
        2
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        macro_rules! hook {
            ($slot:path, $fake:ident, $previous:ident) => {
                fakes::hook(addr_of_mut!($slot), $fake, &$previous);
            };
        }
        hook!(ee::s13::OVERRIDE_003A4A88, show, PREV_SHOW);
        hook!(ee::s10::OVERRIDE_00317670, hash, PREV_HASH);
        hook!(ee::s13::OVERRIDE_0039F9D8, find_state, PREV_FIND_STATE);
        hook!(ee::s13::OVERRIDE_003A5B40, net_event, PREV_NET_EVENT);
        hook!(ee::s02::OVERRIDE_00197BC8, song_names, PREV_SONG_NAMES);
        hook!(ee::s02::OVERRIDE_00197CA0, song_icons, PREV_SONG_ICONS);
        hook!(ee::s02::OVERRIDE_00197DB8, scroll, PREV_SCROLL);
        hook!(ee::s02::OVERRIDE_00198118, song_count, PREV_SONG_COUNT);
        hook!(ee::s02::OVERRIDE_00197B88, refresh, PREV_REFRESH);
        hook!(ee::s02::OVERRIDE_00197E70, now_playing, PREV_NOW_PLAYING);
        hook!(ee::s03::OVERRIDE_00198340, buttons, PREV_BUTTONS);
        hook!(ee::s02::OVERRIDE_001981F8, help, PREV_HELP);
        hook!(
            ee::s02::OVERRIDE_00186518,
            base_activate,
            PREV_BASE_ACTIVATE
        );
        hook!(
            ee::s13::OVERRIDE_0039E4A0,
            base_shutdown,
            PREV_BASE_SHUTDOWN
        );
        hook!(ee::s01::OVERRIDE_0014DC80, be_get, PREV_BE_GET);
        hook!(ee::s01::OVERRIDE_0014DD58, be_interface, PREV_BE_INTERFACE);
        hook!(
            ee::s01::OVERRIDE_001587F8,
            set_audio_mode,
            PREV_SET_AUDIO_MODE
        );
        hook!(ee::s07::OVERRIDE_0028B180, audio_get, PREV_AUDIO_GET);
        hook!(
            ee::s07::OVERRIDE_0028BF78,
            audio_set_mode,
            PREV_AUDIO_SET_MODE
        );
        hook!(ee::s10::OVERRIDE_00317D70, allocate, PREV_ALLOCATE);
        hook!(ee::s02::OVERRIDE_00196B90, request_ctor, PREV_REQUEST_CTOR);
        hook!(ee::s13::OVERRIDE_0039F320, push_special, PREV_PUSH_SPECIAL);
        hook!(ee::s13::OVERRIDE_0039F400, switch_state, PREV_SWITCH_STATE);
        hook!(ee::s13::OVERRIDE_0039F190, pop_state, PREV_POP_STATE);
        hook!(ee::s13::OVERRIDE_0039D860, find_widget, PREV_FIND_WIDGET);
        hook!(ee::s13::OVERRIDE_003A1000, set_text, PREV_SET_TEXT);
        hook!(ee::s13::OVERRIDE_003A4A28, enable, PREV_ENABLE);
        hook!(ee::s03::OVERRIDE_001A16C0, next_state, PREV_NEXT_STATE);
        hook!(ee::s13::OVERRIDE_0039E2A0, state_ctor, PREV_STATE_CTOR);
        hook!(ee::s03::OVERRIDE_001A1CD0, control_mask, PREV_CONTROL_MASK);
        hook!(ee::s14::OVERRIDE_003E6448, fill, PREV_FILL);
        hook!(
            ee::s13::OVERRIDE_00398380,
            find_resource,
            PREV_FIND_RESOURCE
        );
        hook!(
            ee::s01::OVERRIDE_00147488,
            get_character,
            PREV_GET_CHARACTER
        );
        hook!(ee::s01::OVERRIDE_00150928, get_money, PREV_GET_MONEY);
        hook!(ee::s01::OVERRIDE_00158728, get_owned, PREV_GET_OWNED);
        hook!(ee::s01::OVERRIDE_00158750, get_playlist, PREV_GET_PLAYLIST);
        hook!(
            ee::s02::OVERRIDE_00197AD8,
            generate_playlist,
            PREV_GENERATE_PLAYLIST
        );
        hook!(
            ee::s13::OVERRIDE_00397CC0,
            create_screen,
            PREV_CREATE_SCREEN
        );
        hook!(ee::s13::OVERRIDE_0039C870, start_screen, PREV_START_SCREEN);
        hook!(ee::s13::OVERRIDE_0039B760, reset_scroll, PREV_RESET_SCROLL);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        c.bus.write32(SELF + REQUEST_UP, UP);
        c.bus.write32(SELF + REQUEST_DOWN, DOWN);
        c.bus.write32(SELF + 0x40, DESCRIPTION);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE2 + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + 4, CUSTOM_TABLE);
        c.bus
            .write16(CUSTOM_TABLE + NEXT_STATE_SLOT, (-4i16) as u16);
        c.bus
            .write32(CUSTOM_TABLE + NEXT_STATE_SLOT + 4, NEXT_STATE);
        c.bus.write64(FOUND_WIDGET, DESCRIPTION as u64);
        c.bus.write64(NEXT_ANSWER, wide(seed, REQUEST));
        c.bus.write64(SCREEN_ANSWER, wide(seed, DESCRIPTION));
        c.bus.write32(AUDIO + AUDIO_FE_SONG_COUNT, 0x8000_0040);
        for i in 0..4 {
            let option = OPTION + i * 0x100;
            c.bus.write32(SELF + AUDIO_OPTIONS + i * 4, option);
            c.bus.write32(option + STATE_VTABLE, WIDGET_TABLE);
        }
        for (i, toggle) in [UP, DOWN, DOWN + 0x100].into_iter().enumerate() {
            c.bus.write32(SELF + AUDIO_TOGGLES + i as u32 * 4, toggle);
        }
        c.bus.write32((c.g[GP][0] as u32).wrapping_sub(0x848), APP);
        c.bus.write32(APP + APP_RACE, seed & 1);
        c.bus.write32(HUD + STATE_VTABLE, HUD_TABLE);
        c.bus.write16(HUD_TABLE + NET_EVENT_SLOT, (-8i16) as u16);
        c.bus.write32(HUD_TABLE + NET_EVENT_SLOT + 4, NET_EVENT);
        for widget in [UP, DOWN, DOWN + 0x100] {
            c.bus.write32(widget + STATE_VTABLE, WIDGET_TABLE);
        }
        assert_eq!(c.bus.read32(0x0049_41b8 + SHOW_SLOT + 4), SHOW);
        assert_eq!(c.bus.read32(0x0049_41b8 + ENABLE_SLOT + 4), ENABLE);
        assert_eq!(c.bus.read32(0x0046_9378 + NET_EVENT_SLOT + 4), NET_EVENT);
        assert_eq!(c.bus.read32(0x0046_d810 + NEXT_STATE_SLOT + 4), NEXT_STATE);
        c.bus.write16(WIDGET_TABLE + SHOW_SLOT, (-4i16) as u16);
        c.bus.write32(WIDGET_TABLE + SHOW_SLOT + 4, SHOW);
        c.bus.write16(WIDGET_TABLE + ENABLE_SLOT, 4);
        c.bus.write32(WIDGET_TABLE + ENABLE_SLOT + 4, ENABLE);
        c.bus.write64(FOUND_STATE, wide(seed, HUD));
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed + 1, WIDGET);
        c.g[A2][0] = seed as u64;
        c.g[A3][0] = (seed % 8) as u64;
    }

    fn sometimes_unwind(c: &mut Cpu, seed: u32, calls: u32) {
        if seed % 5 == 4 {
            c.bus.write32(UNWIND_AT, seed / 5 % calls);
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
        ($old:ident, $new:ident, $generated:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                save_result(c, $generated);
            }
            fn $new(c: &mut Cpu) {
                save_result(c, $adapter);
            }
        };
    }

    // Both arrows, signed addition overflow, and a first callback replacing the
    // down arrow/count/first position. Both virtual calls can unwind.
    #[test]
    fn scroll_arrows_boundary() {
        fakes::boundary(ee::s02::f_00197db8__generated, scroll_a, 40, &|c, seed| {
            setup(c, seed, SCROLL_ARROWS);
            let (first, count) = [
                (0, 0),
                (0, 9),
                (1, 9),
                (2, 20),
                (0xffff_ffff, 8),
                (0x7fff_ffff, 9),
            ][seed as usize % 6];
            c.bus.write32(SELF + REQUEST_FIRST, first);
            c.bus.write32(SELF + REQUEST_COUNT, count);
            if seed % 3 == 2 {
                c.bus.write32(FLAGS, MUTATE_SCROLL);
            }
            sometimes_unwind(c, seed, 2);
        });
    }

    // Four calls in order, preserving the original whole-register this after clobbers.
    #[test]
    fn refresh_list_boundary() {
        fakes::boundary(ee::s02::f_00197b88__generated, refresh_a, 24, &|c, seed| {
            setup(c, seed, REFRESH_LIST);
            sometimes_unwind(c, seed, 4);
        });
    }

    result_wrappers!(
        old_notify,
        new_notify,
        ee::s02::f_00196b08__generated,
        notify_a
    );

    // All channels, both busy flags, Back/OK, ignored events and noncanonical-wide ids.
    #[test]
    fn widget_notify_boundary() {
        fakes::boundary_mapped(
            old_notify,
            new_notify,
            256,
            &|c, seed| {
                setup(c, seed, 0x0019_6b08);
                c.g[A2][0] = [6, 8, 9, 7, 0x1_0000_0008, 0x1_0000_0006, u64::MAX, 10]
                    [(seed / 32) as usize % 8];
                c.g[A3][0] = [2, 3, 4, 1, 5, 0x1_0000_0002, u64::MAX, 0][seed as usize % 8];
                c.bus.write32(SELF + AUDIO_IN_STORE, (seed / 8) & 1);
                c.bus
                    .write32(SELF + AUDIO_PLAYLIST_AVAILABLE, (seed / 16) & 1);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // In/out of a race, HUD absent/present, cached manager before hashing, and
    // arbitrary unwind sites (including the base shutdown).
    #[test]
    fn shutdown_boundary() {
        fakes::boundary(
            ee::s02::f_00196e80__generated,
            shutdown_a,
            40,
            &|c, seed| {
                setup(c, seed, 0x0019_6e80);
                c.bus.write32(FLAGS, MUTATE_ENGINE);
                if seed % 4 == 1 {
                    c.bus.write64(FOUND_STATE, 0);
                }
                sometimes_unwind(c, seed, 4);
            },
        );
    }

    // Base activation receives the whole incoming payload before the reset;
    // every following callback clobbers args.
    #[test]
    fn activate_boundary() {
        fakes::boundary(
            ee::s02::f_00196f00__generated,
            activate_a,
            32,
            &|c, seed| {
                setup(c, seed, 0x0019_6f00);
                c.g[A1][0] = [0, 7, 0x0000_0001_0000_0000, 0x1234_5678_8123_abcd, u64::MAX]
                    [seed as usize % 5];
                c.bus.write32(SELF + REQUEST_FIRST, 0x1234_5678);
                sometimes_unwind(c, seed, 5);
            },
        );
    }

    // Every hash arm, the duplicate lookup reached with scripted hash answers,
    // selected/normal icons, no match, cached pre-callback name and a wide nonmatch.
    #[test]
    fn widget_created_boundary() {
        fakes::boundary(
            ee::s02::f_00196540__generated,
            created_a,
            100,
            &|c, seed| {
                setup(c, seed, 0x0019_6540);
                c.bus.write32(
                    FLAGS,
                    SCRIPT_HASH | if seed % 13 == 12 { WIDE_HASH } else { 0 },
                );
                c.bus.write32(HASH_MATCH, seed % 11);
                c.bus.write32(WIDGET + WIDGET_NAME, 0x8123_4000);
                c.bus.write32(SELF + AUDIO_MODE, (seed / 11) % 4);
                c.bus.write32(SELF + AUDIO_SELECTED_TEXT, 0x8123_abcd);
                c.bus.write32(SELF + AUDIO_NORMAL_TEXT, 0xfedc_ba98);
                if seed % 17 == 16 {
                    c.g[A1][0] = wide(seed + 1, SELF);
                    c.bus.write32(SELF + WIDGET_NAME, 0x8123_4000);
                }
                sometimes_unwind(c, seed, 10);
            },
        );
    }

    // Null/ignored events, every option and description arm, unavailable playlists,
    // store/race combinations, absent descriptions/next states, callback mutations
    // of live fields and volatile registers, and unwind at each call depth.
    #[test]
    fn widget_action_boundary() {
        fakes::boundary(ee::s02::f_001966e0__generated, action_a, 288, &|c, seed| {
            setup(c, seed, 0x0019_66e0);
            let case = seed % 144;
            c.g[A2][0] = if case < 64 {
                1
            } else if case < 112 {
                5
            } else {
                6
            };
            c.bus.write32(WIDGET + WIDGET_SELECTION, case % 8);
            c.bus.write32(SELF + AUDIO_MODE, (case / 8) % 4);
            c.bus.write32(SELF + AUDIO_IN_STORE, (case / 8) & 1);
            c.bus
                .write32(SELF + AUDIO_PLAYLIST_AVAILABLE, (case / 16) & 1);
            c.bus.write32(APP + APP_RACE, (case / 32) & 1);
            c.bus.write8(
                SELF + STATE_PLAYER,
                [0, 0x7f, 0x80, 0xff][seed as usize % 4],
            );
            c.bus.write32(SELF + AUDIO_CHARACTER, 0x8123_abcd);
            c.bus.write32(SELF + AUDIO_SELECTED_TEXT, 0xabcd_1234);
            c.bus.write32(SELF + AUDIO_NORMAL_TEXT, 0x1234_abcd);
            if (64..112).contains(&case) && case % 16 == 0 {
                // Clearing the previous icon changes the selected widget's index.
                c.bus.write32(SELF + AUDIO_MODE, 0);
                c.bus.write32(SELF + AUDIO_OPTIONS, WIDGET - 0x64);
                c.bus.write32(SELF + AUDIO_NORMAL_TEXT, 2);
            }
            c.bus.write32(REQUEST + 0x1c, 0xfedc_ba98);
            if seed >= 144 {
                c.bus
                    .write32(FLAGS, MUTATE_ACTION | CHANGE_RACE | MUTATE_ENGINE);
            }
            if seed % 19 == 18 {
                c.bus.write64(FOUND_WIDGET, 0);
            }
            if seed % 7 == 6 {
                c.bus.write64(NEXT_ANSWER, 0);
            }
            if seed % 29 == 28 {
                c.g[A1][0] = 0;
            }
            if seed % 31 == 30 {
                c.g[A2][0] = 0x1_0000_0001;
            }
            sometimes_unwind(c, seed, 9);
        });
    }

    result_wrappers!(old_ctor, new_ctor, ee::s02::f_00196b90__generated, ctor_a);

    // Optional custom module, signed-byte player, full-width this/engine/in-store,
    // 64-bit song lists, cached engines during hash callbacks, live identity reloads,
    // complete field initialization and every external-call unwind depth.
    #[test]
    fn request_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 120, &|c, seed| {
            setup(c, seed, REQUEST_CTOR);
            c.g[A1][0] = wide(seed + 1, ENGINE);
            c.g[A2][0] = wide(seed + 2, [0, 0x7f, 0x80, 0xff][seed as usize % 4]);
            c.g[A3][0] = wide(seed, 0x8123_abcd);
            if seed % 3 == 0 {
                c.bus.write32(ENGINE + ENGINE_CUSTOM, 0);
            }
            if seed % 3 != 0 {
                c.bus.write32(FLAGS, MUTATE_ENGINE | MUTATE_CTOR);
            }
            sometimes_unwind(c, seed, 21);
        });
    }

    // Both screen names, HUD absent/present, null and noncanonical-wide screens,
    // cached engines before hashing, and menu/count mutations by both UI callbacks.
    #[test]
    fn request_init_boundary() {
        fakes::boundary(ee::s02::f_00196db0__generated, init_a, 64, &|c, seed| {
            setup(c, seed, 0x0019_6db0);
            c.bus.write32(FLAGS, MUTATE_ENGINE);
            if seed % 4 == 1 {
                c.bus.write64(FOUND_STATE, 0);
            }
            if seed % 3 == 0 {
                c.bus.write64(SCREEN_ANSWER, 0);
            }
            sometimes_unwind(c, seed, 7);
        });
    }

    result_wrappers!(
        old_transition,
        new_transition,
        ee::s02::f_00196f50__generated,
        transition_a
    );

    // Zero and whole-register nonzero first-time flags; the three callbacks can unwind.
    #[test]
    fn transition_in_boundary() {
        fakes::boundary(old_transition, new_transition, 32, &|c, seed| {
            setup(c, seed, 0x0019_6f50);
            c.g[A1][0] = [0, 1, 0x1_0000_0000, u64::MAX][seed as usize % 4];
            sometimes_unwind(c, seed, 3);
        });
    }
}
