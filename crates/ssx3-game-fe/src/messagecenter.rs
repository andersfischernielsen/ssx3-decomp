//! Request-line menu actions over the live front-end compatibility layout.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::with_audio;

mod state {
    pub const KIND: u32 = 0x0c;
    pub const ENGINE: u32 = 0x10;
    pub const FLAGS: u32 = 0x1c;
    pub const PLAYER: u32 = 0x44;
    pub const CHARACTER: u32 = 0x48;
    pub const SONGS: u32 = 0x4c;
    pub const COUNT: u32 = 0x14c;
    pub const FIRST: u32 = 0x150;
    pub const PLAYLIST: u32 = 0x158;
    pub const OWNED: u32 = 0x160;
    pub const MONEY: u32 = 0x168;
    pub const IN_STORE: u32 = 0x16c;
    pub const MENU: u32 = 0x170;
    pub const TITLES: u32 = 0x174;
    pub const CHECKMARKS: u32 = 0x194;
    pub const CURRENT_TITLE: u32 = 0x1b4;
    pub const CURRENT_ARTIST: u32 = 0x1b8;
    pub const FREE_MARKERS: u32 = 0x1bc;
    pub const ARTIST: u32 = 0x1d4;
    pub const COST_TEXT: u32 = 0x1d8;
    pub const COST: u32 = 0x1dc;
    pub const CASH: u32 = 0x1e0;
    pub const COUNT_TEXT: u32 = 0x1e4;
    pub const HELP: u32 = 0x1e8;
    pub const UP: u32 = 0x1ec;
    pub const DOWN: u32 = 0x1f0;
    pub const SELECT_TEXT: u32 = 0x1f4;
    pub const SELECT_ICON: u32 = 0x1f8;
    pub const PREVIEW_TEXT: u32 = 0x1fc;
    pub const PREVIEW_ICON: u32 = 0x200;
}

const OBJECT_VTABLE: u32 = 8;
const OBJECT_NAME: u32 = 0x38;
const ITEM_INDEX: u32 = 0x18;
const ITEM_ORDER: u32 = 0x0a;
const MENU_CURRENT: u32 = 0xa0;
const POPUP_ACCEPTED: u32 = 0x6c;
const POPUP_PARAMETERS: u32 = 0x48;
const ENGINE_STATES: u32 = 0x18;
const APP_RACE: u32 = 0x84;
const APP_LOCALE: u32 = 0x8c;
const LOCALE_VTABLE: u32 = 4;
const LOOKUP_SLOT: u32 = 0x20;
const SHOW_SLOT: u32 = 0x48;
const AUDIO_PLAYER: u32 = 0x118;
const AUDIO_PLAYER_VTABLE: u32 = 0x5558;
const MUSIC_POST_EVENT_SLOT: u32 = 0x18;
const GAME_PATH: u32 = 0x0053_5c11;
const MONEY_OPTIONS: u32 = 0x0053_5610;
const MONEY_OUTPUT: u32 = 0x004c_6310;
const TITLE_KEYS: u32 = 0x0044_11a0;
const CHECKMARK_KEYS: u32 = 0x0044_11c0;
const FREE_MARKER_KEYS: u32 = 0x0044_1200;

const HASH: u32 = 0x0031_7670;
const WIDE_LENGTH: u32 = 0x003d_bca0;
const ALLOCATE: u32 = 0x0031_7e30;
const ALLOCATE_NAMED: u32 = 0x0031_7d70;
const FORMAT_WIDE: u32 = 0x002c_26d0;
const SET_WIDE: u32 = 0x003a_0e90;
const SET_STRING: u32 = 0x003a_0c50;
const SET_TEXT_ID: u32 = 0x003a_1000;
const FREE: u32 = 0x0031_7e98;
const STRLEN: u32 = 0x0041_6810;
const BE_GET: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const BUY: u32 = 0x0015_8558;
const SET_PLAYLIST: u32 = 0x0015_8848;
const SET_OWNED: u32 = 0x0015_8820;
const AUDIO_GET: u32 = 0x0028_b180;
const AUDIO_SET_PLAYLIST: u32 = 0x0028_c2d0;
const AUDIO_PLAY: u32 = 0x0028_cf98;
const MUSIC_PLAY: u32 = 0x002b_4978;
const MUSIC_TITLE: u32 = 0x002b_40f0;
const MUSIC_ARTIST: u32 = 0x002b_4120;
const POPUP_CTOR: u32 = 0x001c_aba8;
const POPUP_FREE: u32 = 0x001c_a900;
const POPUP_PRICE: u32 = 0x001c_a980;
const PUSH_POPUP: u32 = 0x0039_f290;
const POP_STATE: u32 = 0x0039_f190;
const SWITCH_STATE: u32 = 0x0039_f400;
const AUDIO_OPTIONS_CTOR: u32 = 0x0019_5ff0;
const REFRESH: u32 = 0x0019_7b88;
const SONG_ICONS: u32 = 0x0019_7ca0;
const NOW_PLAYING: u32 = 0x0019_7e70;
const SONG_COUNT: u32 = 0x0019_8118;
const HELP_TEXT: u32 = 0x0019_81f8;
const BUTTON_TEXT: u32 = 0x0019_8340;
const UPDATE_MONEY: u32 = 0x0019_85b0;
const SLOT_ICONS: u32 = 0x0019_85f0;
const SONG_INFO: u32 = 0x0019_86d0;
const BUY_SONG: u32 = 0x0019_88d8;
const OPEN_POPUP: u32 = 0x0019_8988;
const SONG_TITLE: u32 = 0x0019_8a88;
const SONG_ARTIST: u32 = 0x0019_8ab8;
const SONG_PRICE: u32 = 0x0019_8ae8;
const FORMAT_MONEY: u32 = 0x0019_8af0;
const EMPTY: u64 = 0x004a_1408;
const COUNT_FORMAT: u64 = 0x0046_05d8;
const ALLOCATION_NAME: u64 = 0x0046_0688;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn pointer(object: u64, offset: u32) -> u64 {
    sx(field(object, offset))
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for i in 0..arguments.len().max(4) {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// Prepare only explicit arguments at a remaining ABI call. Omitted lanes stay
// in the Cpu; they are never captured, restored, or carried as native locals.
fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    for (i, &argument) in arguments.iter().enumerate() {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn show(c: &mut Cpu, object: u64, visible: bool) -> Flow {
    let table = c.lw(field(object, OBJECT_VTABLE));
    let delta = c.lh(field(table, SHOW_SLOT)) as u32;
    let target = c.lw(field(table, SHOW_SLOT + 4)) as u32;
    call(
        c,
        target,
        &[sx((object as u32).wrapping_add(delta)), u64::from(visible)],
    )?;
    Ok(())
}

fn locale_format(c: &mut Cpu, app_slot: u32, key: u64) -> Result<u64, Unwound> {
    let app = c.lw(app_slot);
    let locale = c.lw(field(app, APP_LOCALE));
    let table = c.lw(field(locale, LOCALE_VTABLE));
    let delta = c.lh(field(table, LOOKUP_SLOT)) as u32;
    let adjusted = sx((locale as u32).wrapping_add(delta));
    let hash = call(c, HASH, &[key])?;
    let target = c.lw(field(table, LOOKUP_SLOT + 4)) as u32;
    call(c, target, &[adjusted, hash])
}

fn song_at(c: &mut Cpu, this: u64, row: u32) -> u64 {
    let first = c.lw(field(this, state::FIRST)) as u32;
    let index = first.wrapping_add(row);
    c.lw(field(
        this,
        state::SONGS.wrapping_add(index.wrapping_mul(4)),
    ))
}

fn song_bit(song: u64) -> u64 {
    1u64 << (song & 63)
}

pub fn on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    match event {
        0x15 => {
            if c.lw(field(child, state::KIND)) != 7 {
                let flags = c.lw(field(this, state::FLAGS));
                c.sw(field(this, state::FLAGS), flags & !8);
            }
        }
        0x16 => {
            let flags = c.lw(field(this, state::FLAGS));
            if flags & 8 == 0 {
                c.sw(field(this, state::FLAGS), flags | 8);
            }
            if c.lw(field(child, state::KIND)) != 7 || c.lw(field(child, POPUP_ACCEPTED)) == 0 {
                return Ok(());
            }
            let menu = c.lw(field(this, state::MENU));
            let item = c.lw(field(menu, MENU_CURRENT));
            let row = c.lw(field(item, ITEM_INDEX)) as u32;
            let song = song_at(c, this, row);
            call(c, BUY_SONG, &[this, song])?;
            call(c, REFRESH, &[this])?;
            call(c, SONG_INFO, &[this, song])?;
            call(c, UPDATE_MONEY, &[this])?;
            call(c, SLOT_ICONS, &[this])?;
            call(c, BUTTON_TEXT, &[this, song])?;
            call(c, HELP_TEXT, &[this, song])?;
        }
        _ => {}
    }
    Ok(())
}

pub fn update_song_count(c: &mut Cpu, this: u64, app_slot: u32) -> Flow {
    let format = locale_format(c, app_slot, COUNT_FORMAT)?;
    let length = call(c, WIDE_LENGTH, &[format])? as u32;
    let bytes = length.wrapping_add(5).wrapping_mul(2);
    let buffer = call(c, ALLOCATE, &[sx(bytes), ALLOCATION_NAME, 0x100, 0])?;
    let count = c.ld(field(this, state::PLAYLIST)).count_ones();
    legacy_call(c, FORMAT_WIDE, &[buffer, format, u64::from(count)])?;
    let label = c.lw(field(this, state::COUNT_TEXT));
    call(c, SET_WIDE, &[label, buffer])?;
    if buffer != 0 {
        call(c, FREE, &[buffer])?;
    }
    Ok(())
}

pub fn update_money(c: &mut Cpu, this: u64) -> Flow {
    if c.lw(field(this, state::CASH)) != 0 {
        let money = c.lw(field(this, state::MONEY));
        let text = call(c, FORMAT_MONEY, &[money])?;
        let label = c.lw(field(this, state::CASH));
        call(c, SET_STRING, &[label, text])?;
    }
    Ok(())
}

pub fn update_slot_icons(c: &mut Cpu, this: u64) -> Flow {
    let count = c.ld(field(this, state::OWNED)).count_ones();
    for index in 0..6 {
        let icon = c.lw(field(this, state::FREE_MARKERS + 4 * index));
        if icon != 0 {
            let in_store = c.lw(field(this, state::IN_STORE)) != 0;
            show(c, icon, in_store && count < 6 - index)?;
        }
    }
    Ok(())
}

pub fn buy_song(c: &mut Cpu, this: u64, song: u64) -> Flow {
    let paid = c.ld(field(this, state::OWNED)).count_ones() >= 6;
    let backend = call(c, BE_GET, &[])?;
    let interface = call(c, BE_INTERFACE, &[backend, 0x0d])?;
    let player = c.lb(field(this, state::PLAYER));
    let character = c.lw(field(this, state::CHARACTER));
    let money = call(
        c,
        BUY,
        &[interface, player, character, song, u64::from(paid)],
    )?;
    let owned = c.ld(field(this, state::OWNED));
    let playlist = c.ld(field(this, state::PLAYLIST));
    let bit = song_bit(song);
    c.sw(field(this, state::MONEY), money);
    c.sd(field(this, state::OWNED), owned | bit);
    c.sd(field(this, state::PLAYLIST), playlist | bit);
    Ok(())
}

pub fn open_buy_popup(c: &mut Cpu, this: u64, song: u64) -> Flow {
    let allocation = call(c, ALLOCATE_NAMED, &[0x70, 0x0046_0790, 0, 0])?;
    let engine = c.lw(field(this, state::ENGINE));
    let player = c.lb(field(this, state::PLAYER));
    let popup = call(c, POPUP_CTOR, &[allocation, engine, this, player])?;
    let count = c.ld(field(this, state::OWNED)).count_ones();
    let title = call(c, SONG_TITLE, &[this, song])?;
    let parameters = pointer(popup, POPUP_PARAMETERS);
    if count < 6 {
        call(c, POPUP_FREE, &[parameters, title, u64::from(6 - count)])?;
    } else {
        let price = call(c, SONG_PRICE, &[this, song])?;
        let money = c.lw(field(this, state::MONEY));
        call(c, POPUP_PRICE, &[parameters, title, price, money])?;
    }
    let engine = c.lw(field(this, state::ENGINE));
    call(c, PUSH_POPUP, &[pointer(engine, ENGINE_STATES), popup])?;
    Ok(())
}

pub fn compare_items(c: &mut Cpu, left: u32, right: u32) -> i32 {
    let left = c.lw(left);
    let right = c.lw(right);
    let left = c.lh(field(left, ITEM_ORDER)) as u32;
    let right = c.lh(field(right, ITEM_ORDER)) as u32;
    left.wrapping_sub(right) as i32
}

pub fn on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u64, app_slot: u32) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match event {
        5 => {
            let row = c.lw(field(widget, ITEM_INDEX)) as u32;
            let first = c.lw(field(this, state::FIRST)) as u32;
            let count = c.lw(field(this, state::COUNT)) as i64;
            let index = first.wrapping_add(row);
            if index as i32 as i64 >= count {
                return Ok(());
            }
            let song = c.lw(field(
                this,
                state::SONGS.wrapping_add(index.wrapping_mul(4)),
            ));
            let bit = song_bit(song);
            if c.ld(field(this, state::OWNED)) & bit == 0 {
                if c.lw(field(this, state::IN_STORE)) != 0 {
                    let price = call(c, SONG_PRICE, &[this, song])?;
                    let money = c.lw(field(this, state::MONEY)) as i64;
                    if money >= price as i64 || c.ld(field(this, state::OWNED)).count_ones() < 6 {
                        call(c, OPEN_POPUP, &[this, song])?;
                    }
                }
            } else {
                let playlist = c.ld(field(this, state::PLAYLIST));
                if playlist == 0 || playlist & !bit != 0 {
                    c.sd(field(this, state::PLAYLIST), playlist ^ bit);
                    call(c, SONG_ICONS, &[this])?;
                    call(c, SONG_COUNT, &[this])?;
                }
            }
            call(c, BUTTON_TEXT, &[this, song])?;
        }
        6 => {
            let backend = call(c, BE_GET, &[])?;
            let interface = call(c, BE_INTERFACE, &[backend, 0x0d])?;
            let player = c.lb(field(this, state::PLAYER));
            let character = c.lw(field(this, state::CHARACTER));
            let playlist = c.ld(field(this, state::PLAYLIST));
            call(c, SET_PLAYLIST, &[interface, player, character, playlist])?;
            let player = c.lb(field(this, state::PLAYER));
            let character = c.lw(field(this, state::CHARACTER));
            let owned = c.ld(field(this, state::OWNED));
            call(c, SET_OWNED, &[interface, player, character, owned])?;
            let audio = legacy_call(c, AUDIO_GET, &[])?;
            let playlist = c.ld(field(this, state::PLAYLIST));
            legacy_call(c, AUDIO_SET_PLAYLIST, &[audio, playlist])?;
            if c.lw(field(this, state::IN_STORE)) != 0 {
                let audio = legacy_call(c, AUDIO_GET, &[])?;
                let table = c.lw(field(audio, AUDIO_PLAYER_VTABLE));
                let player = pointer(audio, AUDIO_PLAYER);
                let delta = c.lh(field(table, MUSIC_POST_EVENT_SLOT)) as u32;
                let target = c.lw(field(table, MUSIC_POST_EVENT_SLOT + 4));
                // The native music/song/PATH contracts close a2/a3/t0/t1.
                // PATHI_copyevent's full t2/t3 stay at this remaining ABI
                // boundary; no register snapshot or float argument is needed.
                legacy_call(
                    c,
                    target as u32,
                    &[sx((player as u32).wrapping_add(delta)), 0x0a],
                )?;
            }
            let app = c.lw(app_slot);
            if c.lw(field(app, APP_RACE)) != 0 {
                let engine = c.lw(field(this, state::ENGINE));
                call(c, POP_STATE, &[pointer(engine, ENGINE_STATES), 1])?;
            } else {
                let allocation = call(c, ALLOCATE_NAMED, &[0x80, 0x0046_0650, 0, 0])?;
                let engine = c.lw(field(this, state::ENGINE));
                let player = c.lb(field(this, state::PLAYER));
                let in_store = c.lw(field(this, state::IN_STORE));
                let next = call(
                    c,
                    AUDIO_OPTIONS_CTOR,
                    &[allocation, engine, player, in_store],
                )?;
                if next != 0 {
                    let engine = c.lw(field(this, state::ENGINE));
                    call(c, SWITCH_STATE, &[pointer(engine, ENGINE_STATES), next])?;
                }
            }
        }
        1 => {
            let row = c.lw(field(widget, ITEM_INDEX)) as u32;
            let song = song_at(c, this, row);
            call(c, SONG_INFO, &[this, song])?;
            call(c, HELP_TEXT, &[this, song])?;
            call(c, BUTTON_TEXT, &[this, song])?;
        }
        _ => {}
    }
    Ok(())
}

pub fn on_widget_notify(
    c: &mut Cpu,
    this: u64,
    event: u64,
    row: u64,
    app_slot: u32,
) -> Result<u32, Unwound> {
    match event {
        6 => {
            let song = song_at(c, this, row as u32);
            let bit = song_bit(song);
            let playlist = c.ld(field(this, state::PLAYLIST));
            let in_store = c.lw(field(this, state::IN_STORE)) != 0;
            if playlist & !bit == 0 {
                return Ok(if !in_store || c.ld(field(this, state::OWNED)) & bit != 0 {
                    0x10
                } else {
                    0x101
                });
            }
            if !in_store {
                return Ok(if c.ld(field(this, state::OWNED)) & bit != 0 {
                    0x101
                } else {
                    0x10
                });
            }
            let price = call(c, SONG_PRICE, &[this, song])?;
            let money = c.lw(field(this, state::MONEY)) as i64;
            if money < price as i64 && c.ld(field(this, state::OWNED)).count_ones() >= 6 {
                return Ok(0x10);
            }
        }
        9 => return Ok(0),
        8 => {
            let first = c.lw(field(this, state::FIRST)) as u32;
            let count = c.lw(field(this, state::COUNT)) as i64;
            let index = first.wrapping_add(row as u32);
            if (index as i32 as i64) < count {
                let app = c.lw(app_slot);
                let racing = c.lw(field(app, APP_RACE)) != 0;
                let song = c.lw(field(
                    this,
                    state::SONGS.wrapping_add(index.wrapping_mul(4)),
                ));
                if racing {
                    if c.ld(field(this, state::OWNED)) & song_bit(song) == 0 {
                        return Ok(0x10);
                    }
                    let audio = call(c, AUDIO_GET, &[])?;
                    with_audio(c, audio as u32, |a| {
                        a.music_current_song_num = song as i32;
                    });
                    let audio = call(c, AUDIO_GET, &[])?;
                    call(c, AUDIO_PLAY, &[audio, 0, 0, u64::MAX, 1])?;
                    call(c, NOW_PLAYING, &[this])?;
                } else {
                    let audio = call(c, AUDIO_GET, &[])?;
                    call(c, MUSIC_PLAY, &[pointer(audio, AUDIO_PLAYER), song])?;
                }
            }
        }
        4 => {
            c.sw(field(this, state::FIRST), row);
            call(c, REFRESH, &[this])?;
        }
        _ => {}
    }
    Ok(0x101)
}

pub fn update_help_text(c: &mut Cpu, this: u64, song: u64) -> Flow {
    if c.lw(field(this, state::HELP)) == 0 {
        return Ok(());
    }
    let bit = song_bit(song);
    let key = if c.ld(field(this, state::OWNED)) & bit != 0 {
        if c.ld(field(this, state::PLAYLIST)) & !bit == 0 {
            0x0046_06b0
        } else {
            0x0046_06c8
        }
    } else if c.lw(field(this, state::IN_STORE)) != 0 {
        let price = call(c, SONG_PRICE, &[this, song])?;
        let money = c.lw(field(this, state::MONEY)) as i64;
        if money >= price as i64 || c.ld(field(this, state::OWNED)).count_ones() < 6 {
            0x0046_06e0
        } else {
            0x0046_06f8
        }
    } else {
        let backend = call(c, BE_GET, &[])?;
        call(c, BE_INTERFACE, &[backend, 0])?;
        if c.lb(GAME_PATH) == 0 {
            0x0046_0710
        } else {
            0x0046_0720
        }
    };
    let hash = call(c, HASH, &[key])?;
    let label = c.lw(field(this, state::HELP));
    call(c, SET_TEXT_ID, &[label, hash])?;
    Ok(())
}

pub fn show_song_info(c: &mut Cpu, this: u64, song: u64, app_slot: u32) -> Flow {
    if c.lw(field(this, state::ARTIST)) != 0 {
        let format = locale_format(c, app_slot, 0x0046_0770)?;
        let artist = call(c, SONG_ARTIST, &[this, song])?;
        let format_length = call(c, WIDE_LENGTH, &[format])? as u32;
        let artist_length = call(c, STRLEN, &[artist])? as u32;
        let bytes = format_length
            .wrapping_add(artist_length)
            .wrapping_add(1)
            .wrapping_mul(2);
        let buffer = call(c, ALLOCATE, &[sx(bytes), ALLOCATION_NAME, 0x100, 0])?;
        legacy_call(c, FORMAT_WIDE, &[buffer, format, artist])?;
        let label = c.lw(field(this, state::ARTIST));
        show(c, label, true)?;
        let label = c.lw(field(this, state::ARTIST));
        call(c, SET_WIDE, &[label, buffer])?;
        if buffer != 0 {
            call(c, FREE, &[buffer])?;
        }
    }
    let label = c.lw(field(this, state::COST_TEXT));
    if label == 0 {
        return Ok(());
    }
    let owned = c.ld(field(this, state::OWNED));
    if owned & song_bit(song) != 0 {
        call(c, SET_STRING, &[label, EMPTY])?;
        let cost = c.lw(field(this, state::COST));
        show(c, cost, false)?;
    } else {
        if owned.count_ones() < 6 {
            let hash = call(c, HASH, &[0x0046_0780])?;
            let label = c.lw(field(this, state::COST_TEXT));
            call(c, SET_TEXT_ID, &[label, hash])?;
        } else {
            let price = call(c, SONG_PRICE, &[this, song])?;
            let price = call(c, FORMAT_MONEY, &[price])?;
            let label = c.lw(field(this, state::COST_TEXT));
            call(c, SET_STRING, &[label, price])?;
        }
        if c.lw(field(this, state::IN_STORE)) != 0 {
            let cost = c.lw(field(this, state::COST));
            show(c, cost, true)?;
        }
    }
    Ok(())
}

pub fn get_song_title(c: &mut Cpu, song: u64) -> Result<u64, Unwound> {
    let audio = call(c, AUDIO_GET, &[])?;
    call(c, MUSIC_TITLE, &[pointer(audio, AUDIO_PLAYER), song])
}

pub fn get_song_artist(c: &mut Cpu, song: u64) -> Result<u64, Unwound> {
    let audio = call(c, AUDIO_GET, &[])?;
    call(c, MUSIC_ARTIST, &[pointer(audio, AUDIO_PLAYER), song])
}

pub fn get_song_price() -> u64 {
    5000
}

pub fn format_money(c: &mut Cpu, amount: u64) -> Result<u64, Unwound> {
    let backend = call(c, BE_GET, &[])?;
    call(c, BE_INTERFACE, &[backend, 4])?;
    let format = (c.lwu(MONEY_OPTIONS) >> 22) & 7;
    let prefix = format != 1 && format != 3;
    let separator = match format {
        0 => b',',
        2 => b'.',
        _ => b' ',
    };
    let mut offset = 0u32;
    if prefix {
        c.sb(MONEY_OUTPUT, u64::from(b'$'));
        c.sb(MONEY_OUTPUT + 1, u64::from(b' '));
        offset = 2;
    }
    // The branch tests all 64 bits, but negation and %d use the low signed word.
    let decimal = if (amount as i64) < 0 {
        c.sb(MONEY_OUTPUT + offset, u64::from(b'-'));
        offset += 1;
        (0u32.wrapping_sub(amount as u32) as i32).to_string()
    } else {
        (amount as i32).to_string()
    };
    for (index, byte) in decimal.bytes().enumerate() {
        c.sb(MONEY_OUTPUT + offset, u64::from(byte));
        offset += 1;
        let left = decimal.len() - index - 1;
        if left != 0 && left % 3 == 0 {
            c.sb(MONEY_OUTPUT + offset, u64::from(separator));
            offset += 1;
        }
    }
    if !prefix {
        c.sb(MONEY_OUTPUT + offset, u64::from(b' '));
        c.sb(MONEY_OUTPUT + offset + 1, u64::from(b'$'));
        offset += 2;
    }
    c.sb(MONEY_OUTPUT + offset, 0);
    Ok(sx(MONEY_OUTPUT))
}

pub fn on_widget_created(c: &mut Cpu, this: u64, widget: u64, globals: u32) -> Flow {
    let name = c.lw(field(widget, OBJECT_NAME));
    const KEYS: &[u64] = &[
        0x0046_0588,
        0x0046_0598,
        0x0046_0488,
        0x004a_18b8,
        0x0046_05a8,
        0x0046_05b8,
        0x0046_05c8,
        0x004a_18c0,
        0x004a_18c8,
        0x004a_18d0,
        0x0046_05f0,
        0x0046_0600,
        0x0046_0610,
        0x0046_0620,
        0x0045_db90,
        0x0046_0630,
        0x0046_0640,
    ];
    for (index, &key) in KEYS.iter().enumerate() {
        if name != call(c, HASH, &[key])? {
            continue;
        }
        match index {
            0 | 1 => {
                let offset = if index == 0 {
                    state::CURRENT_TITLE
                } else {
                    state::CURRENT_ARTIST
                };
                c.sw(field(this, offset), widget);
                call(c, SET_STRING, &[widget, EMPTY])?;
            }
            2 => c.sw(field(this, state::HELP), widget),
            3 => c.sw(field(this, state::UP), widget),
            4 => c.sw(field(this, state::DOWN), widget),
            5 | 7 => show(c, widget, false)?,
            6 => {
                let format = locale_format(c, globals.wrapping_sub(0x848), COUNT_FORMAT)?;
                let length = call(c, WIDE_LENGTH, &[format])? as u32;
                let bytes = length.wrapping_add(5).wrapping_mul(2);
                let buffer = call(c, ALLOCATE, &[sx(bytes), 0x0046_0470, 0x100, 0])?;
                let count = c.ld(field(this, state::PLAYLIST)).count_ones();
                legacy_call(c, FORMAT_WIDE, &[buffer, format, u64::from(count)])?;
                c.sw(field(this, state::COUNT_TEXT), widget);
                call(c, SET_WIDE, &[widget, buffer])?;
                if buffer != 0 {
                    call(c, FREE, &[buffer])?;
                }
            }
            8 => {
                c.sw(field(this, state::ARTIST), widget);
                show(c, widget, false)?;
            }
            9 => {
                if c.lw(field(this, state::IN_STORE)) == 0 {
                    show(c, widget, false)?;
                }
                c.sw(field(this, state::COST), widget);
            }
            10 => {
                c.sw(field(this, state::COST_TEXT), widget);
                call(c, SET_STRING, &[widget, EMPTY])?;
                if c.lw(field(this, state::IN_STORE)) == 0 {
                    show(c, widget, false)?;
                }
            }
            11 => {
                if c.lw(field(this, state::IN_STORE)) == 0 {
                    show(c, widget, false)?;
                }
            }
            12 => {
                let money = c.lw(field(this, state::MONEY));
                c.sw(field(this, state::CASH), widget);
                let text = call(c, FORMAT_MONEY, &[money])?;
                let label = c.lw(field(this, state::CASH));
                call(c, SET_STRING, &[label, text])?;
                if c.lw(field(this, state::IN_STORE)) == 0 {
                    show(c, widget, false)?;
                }
            }
            13 => {
                if c.lw(field(this, state::IN_STORE)) == 0
                    || c.ld(field(this, state::OWNED)).count_ones() >= 6
                {
                    show(c, widget, false)?;
                }
            }
            14 => c.sw(field(this, state::MENU), widget),
            15 => {
                c.sw(field(this, state::SELECT_TEXT), widget);
                show(c, widget, false)?;
            }
            16 => {
                c.sw(field(this, state::PREVIEW_TEXT), widget);
                show(c, widget, true)?;
            }
            _ => unreachable!(),
        }
        return Ok(());
    }
    let key = c.lw(globals.wrapping_sub(0x1850));
    if name == call(c, HASH, &[key])? {
        c.sw(field(this, state::SELECT_ICON), widget);
        let label = c.lw(field(this, state::SELECT_TEXT));
        return show(c, label, false);
    }
    let key = c.lw(globals.wrapping_sub(0x184c));
    if name == call(c, HASH, &[key])? {
        c.sw(field(this, state::PREVIEW_ICON), widget);
        return show(c, widget, true);
    }
    for index in 0..8 {
        let key = c.lw(TITLE_KEYS + 4 * index);
        if name == call(c, HASH, &[key])? {
            c.sw(field(this, state::TITLES + 4 * index), widget);
            show(c, widget, false)?;
            c.sw(field(widget, ITEM_INDEX), u64::from(index));
            return Ok(());
        }
        let key = c.lw(CHECKMARK_KEYS + 4 * index);
        if name == call(c, HASH, &[key])? {
            c.sw(field(this, state::CHECKMARKS + 4 * index), widget);
            show(c, widget, false)?;
            c.sw(field(widget, ITEM_INDEX), u64::from(index));
            return Ok(());
        }
    }
    for index in 0..6 {
        let key = c.lw(FREE_MARKER_KEYS + 4 * index);
        if name == call(c, HASH, &[key])? {
            c.sw(field(this, state::FREE_MARKERS + 4 * index), widget);
            let in_store = c.lw(field(this, state::IN_STORE)) != 0;
            let visible = in_store && c.ld(field(this, state::OWNED)).count_ones() < 6 - index;
            show(c, widget, visible)?;
        }
    }
    Ok(())
}

macro_rules! flow_adapter {
    ($name:ident, $body:expr) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            if ($body)(c).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

flow_adapter!(child_adapter, |c: &mut Cpu| {
    let (this, child, event) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    on_child_event(c, this, child, event)
});
flow_adapter!(count_adapter, |c: &mut Cpu| {
    let this = abi::arg64(c, 0);
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    update_song_count(c, this, app_slot)
});
flow_adapter!(money_adapter, |c: &mut Cpu| {
    let this = abi::arg64(c, 0);
    update_money(c, this)
});
flow_adapter!(slots_adapter, |c: &mut Cpu| {
    let this = abi::arg64(c, 0);
    update_slot_icons(c, this)
});
flow_adapter!(buy_adapter, |c: &mut Cpu| {
    let (this, song) = (abi::arg64(c, 0), abi::arg64(c, 1));
    buy_song(c, this, song)
});
flow_adapter!(popup_adapter, |c: &mut Cpu| {
    let (this, song) = (abi::arg64(c, 0), abi::arg64(c, 1));
    open_buy_popup(c, this, song)
});

fn compare_adapter(c: &mut Cpu) {
    let (left, right) = (abi::arg(c, 0), abi::arg(c, 1));
    c.g[V0][0] = sx(compare_items(c, left, right) as u32);
    abi::ret(c);
}

flow_adapter!(action_adapter, |c: &mut Cpu| {
    let (this, widget, event) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    on_widget_action(c, this, widget, event, app_slot)
});

fn notify_adapter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, event, row) = (abi::arg64(c, 0), abi::arg64(c, 2), abi::arg64(c, 3));
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    if let Ok(result) = on_widget_notify(c, this, event, row, app_slot) {
        c.g[V0][0] = sx(result);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

flow_adapter!(help_adapter, |c: &mut Cpu| {
    let (this, song) = (abi::arg64(c, 0), abi::arg64(c, 1));
    update_help_text(c, this, song)
});
flow_adapter!(info_adapter, |c: &mut Cpu| {
    let (this, song) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    show_song_info(c, this, song, app_slot)
});

macro_rules! value_adapter {
    ($name:ident, $body:expr) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            if let Ok(result) = ($body)(c) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

value_adapter!(title_adapter, |c: &mut Cpu| {
    let song = abi::arg64(c, 1);
    get_song_title(c, song)
});
value_adapter!(artist_adapter, |c: &mut Cpu| {
    let song = abi::arg64(c, 1);
    get_song_artist(c, song)
});

fn price_adapter(c: &mut Cpu) {
    c.g[V0][0] = get_song_price();
    abi::ret(c);
}

value_adapter!(format_adapter, |c: &mut Cpu| {
    let amount = abi::arg64(c, 0);
    format_money(c, amount)
});
flow_adapter!(created_adapter, |c: &mut Cpu| {
    let (this, widget) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let globals = c.g[GP][0] as u32;
    on_widget_created(c, this, widget, globals)
});

/// FE_FormatMoney called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_format_adapter(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00198af0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(format_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if let Ok(result) = (|c: &mut Cpu| {
            let amount = ssx3_ee_rt::cpu::sx(x0);
            format_money(c, amount)
        })(c)
        {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_79d8,
        child_adapter,
        "cFEStateRequestLine_OnChildEvent",
    ),
    (0x0019_88d8, buy_adapter, "cFEStateRequestLine_BuySong"),
    (
        0x0019_7500,
        action_adapter,
        "cFEStateRequestLine_OnWidgetAction",
    ),
    (
        0x0019_81f8,
        help_adapter,
        "cFEStateRequestLine_UpdateHelpText",
    ),
    (
        0x0019_86d0,
        info_adapter,
        "cFEStateRequestLine_ShowSongInfo",
    ),
    (0x0019_8af0, format_adapter, "FE_FormatMoney"),
    (
        0x0019_6f98,
        created_adapter,
        "cFEStateRequestLine_OnWidgetCreated",
    ),
    (
        SONG_COUNT,
        count_adapter,
        "cFEStateRequestLine_UpdateSongCount",
    ),
    (
        UPDATE_MONEY,
        money_adapter,
        "cFEStateRequestLine_UpdateMoney",
    ),
    (
        SLOT_ICONS,
        slots_adapter,
        "cFEStateRequestLine_UpdateSlotIcons",
    ),
    (
        OPEN_POPUP,
        popup_adapter,
        "cFEStateRequestLine_OpenBuyPopup",
    ),
    (
        0x0019_8da0,
        compare_adapter,
        "cFEStateCharEquip_CompareItems",
    ),
    (
        0x0019_77d0,
        notify_adapter,
        "cFEStateRequestLine_OnWidgetNotify",
    ),
    (
        SONG_TITLE,
        title_adapter,
        "cFEStateRequestLine_GetSongTitle",
    ),
    (
        SONG_ARTIST,
        artist_adapter,
        "cFEStateRequestLine_GetSongArtist",
    ),
    (
        SONG_PRICE,
        price_adapter,
        "cFEStateRequestLine_GetSongPrice",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use ssx3_game_base::audio::SsxAudio;

    const GATE: u32 = DATA + 0x3f160;
    const MAGIC: u32 = 0x6e13_0007;
    const BASE: u32 = DATA + 0x2c0000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const ENTRY: u32 = BASE + 8;
    const FLAGS: u32 = BASE + 12;
    const MATCH: u32 = BASE + 16;
    const HASH_COUNT: u32 = BASE + 20;
    const SHOW_COUNT: u32 = BASE + 24;
    const SEED: u32 = BASE + 28;
    const PRICE_ANSWER: u32 = BASE + 32;
    const RESULT: u32 = BASE + 40;
    const OUTCOME: u32 = BASE + 48;
    const ALLOCATION_ANSWER: u32 = BASE + 56;
    const NEXT_ANSWER: u32 = BASE + 64;
    const AUDIO_CALLS: u32 = BASE + 72;
    const SELF: u32 = BASE + 0x200;
    const ENGINE: u32 = BASE + 0x500;
    const ENGINE2: u32 = BASE + 0x600;
    const APP: u32 = BASE + 0x700;
    const LOCALE: u32 = BASE + 0x800;
    const WIDGET_TABLE: u32 = BASE + 0x900;
    const OTHER_WIDGET_TABLE: u32 = BASE + 0xa00;
    const LOCALE_TABLE: u32 = BASE + 0xb00;
    const OTHER_LOCALE_TABLE: u32 = BASE + 0xc00;
    const CHILD: u32 = BASE + 0xd00;
    const MENU: u32 = BASE + 0xe00;
    const ITEM: u32 = BASE + 0xf00;
    const WIDGETS: u32 = BASE + 0x1000;
    const WIDGET: u32 = WIDGETS;
    const REPLACEMENT: u32 = WIDGETS + 0x100;
    const AUDIO: u32 = BASE + 0x4000;
    const AUDIO_CURRENT: u32 = 0x508;
    const MUSIC_TABLE: u32 = BASE + 0x9800;
    const JOURNAL: u32 = BASE + 0xa000;
    const ASCII: u32 = BASE + 0xd000;
    const WIDE_FORMAT: u32 = BASE + 0xd100;
    const BUFFER: u32 = BASE + 0xd200;
    const POPUP: u32 = BASE + 0xd400;
    const BACKEND: u32 = BASE + 0xd600;
    const INTERFACE: u32 = BASE + 0xd700;
    /// An audio system with a block of its own: the journal is inside `AUDIO`'s.
    const LIVE_AUDIO: u32 = BASE + 0x1_0000;
    const SHOW: u32 = 0x003a_4a88;
    const LOOKUP: u32 = 0x0019_5eb8;
    const MUSIC_POST_EVENT: u32 = 0x002b_3b88;
    const SPRINTF: u32 = 0x0041_7828;
    const VFPRINTF: u32 = 0x0041_b658;
    const MUTATE: u32 = 1;
    const ALIAS: u32 = 2;
    const REPEAT_FREE: u32 = 4;
    /// The audio getter answers [`LIVE_AUDIO`].
    const TYPED_AUDIO: u32 = 8;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn next(c: &mut Cpu, at: u32) -> u32 {
        let value = c.bus.read32(at);
        c.bus.write32(at, value + 1);
        value
    }

    fn observe(c: &mut Cpu, target: u32, argc: usize) -> ([u64; 8], u32) {
        let consumed = if target == MUSIC_POST_EVENT {
            // audio_update_support kills a2; song_instance_support and the
            // completed song_contract_support proof close a3/t0/t1. Only
            // PATHI_copyevent's full t2/t3 remain additional integer inputs.
            0b1100_0011
        } else {
            (1u16 << argc) - 1
        };
        let arguments = std::array::from_fn::<_, 8, _>(|index| {
            if consumed & (1 << index) != 0 {
                c.g[A0 + index][0]
            } else {
                0
            }
        });
        let index = next(c, COUNT);
        assert!(index < 96, "bounded request-line fixture at {target:#x}");
        let at = JOURNAL + index * 0x60;
        c.bus.write32(at, target);
        for (i, &argument) in arguments.iter().enumerate() {
            if consumed & (1 << i) != 0 {
                c.bus.write64(at + 8 + i as u32 * 8, argument);
            }
        }
        (arguments, index)
    }

    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 8] {
        let (arguments, index) = observe(c, target, argc);
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ i as u64);
        }
        c.f[14] = fakes::mix(u64::from(target) ^ u64::from(index)) as u32;
        c.f[15] = !c.f[14];
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        arguments
    }

    fn map_action_inputs(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let mut observed = *call;
        match call[0] as u32 {
            AUDIO_GET => observed[1..5].fill(0),
            MUSIC_POST_EVENT => observed[3..5].fill(0),
            _ => return fakes::Map::Keep,
        }
        fakes::Map::As(observed)
    }

    #[derive(Default)]
    struct ProducerTrace {
        captured: usize,
        depth: usize,
        internal: Vec<std::ops::Range<usize>>,
        mapping: bool,
        cursor: usize,
    }

    fn compose_money_producer(c: &mut Cpu, target: u32) {
        let preceding = ssx3_ee_rt::prof::trace::take_cycles().len();
        let start = {
            let trace = c.state::<ProducerTrace>();
            trace.captured += preceding;
            trace.depth += 1;
            trace
                .captured
                .checked_sub(1)
                .expect("missing producer entry")
        };
        match target {
            SPRINTF => ssx3_game_base::difftest::fakes::deleted_body(c),
            STRLEN => ssx3_game_base::difftest::fakes::deleted_body(c),
            _ => unreachable!(),
        }
        let nested = ssx3_ee_rt::prof::trace::take_cycles().len();
        let trace = c.state::<ProducerTrace>();
        trace.captured += nested;
        trace.depth -= 1;
        trace.internal.push(start..trace.captured);
    }

    fn finish_trace(c: &mut Cpu) {
        let remaining = ssx3_ee_rt::prof::trace::take_cycles().len();
        let trace = c.state::<ProducerTrace>();
        trace.captured += remaining;
        trace.mapping = true;
    }

    fn map_money_producers(c: &mut Cpu, _: &[u64; 7]) -> fakes::Map {
        let trace = c.state::<ProducerTrace>();
        if !trace.mapping {
            return fakes::Map::Keep;
        }
        let index = trace.cursor;
        trace.cursor += 1;
        assert!(index < trace.captured);
        if trace.internal.iter().any(|range| range.contains(&index)) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let entry = c.bus.read32(ENTRY);
        if entry == 0x0019_7500 && target == AUDIO_GET {
            let (_, index) = observe(c, target, 0);
            // The real producer, not a configurable fake clobber policy,
            // determines which lanes reach the playlist/music continuation:
            // its port.
            fakes::fall_back(c);
            if index == c.bus.read32(UNWIND_AT) {
                c.pc = 0xdead_0000 | index << 4;
            }
            return;
        }
        if entry == FORMAT_MONEY && matches!(target, SPRINTF | STRLEN) {
            return compose_money_producer(c, target);
        }
        if target == VFPRINTF {
            assert!(c.state::<ProducerTrace>().depth > 0);
            return ssx3_game_base::difftest::fakes::deleted_body(c);
        }
        let seed = c.bus.read32(SEED);
        let flags = c.bus.read32(FLAGS);
        let mutate = flags & MUTATE != 0;
        let argc = match target {
            BE_GET | AUDIO_GET => 0,
            HASH | WIDE_LENGTH | STRLEN | FREE | FORMAT_MONEY | REFRESH | SONG_ICONS
            | SONG_COUNT | UPDATE_MONEY | SLOT_ICONS | NOW_PLAYING => 1,
            SHOW | LOOKUP | SET_STRING | SET_WIDE | SET_TEXT_ID | BE_INTERFACE | SONG_TITLE
            | SONG_ARTIST | SONG_PRICE | BUY_SONG | OPEN_POPUP | SONG_INFO | HELP_TEXT
            | BUTTON_TEXT | AUDIO_SET_PLAYLIST | MUSIC_PLAY | MUSIC_TITLE | MUSIC_ARTIST
            | PUSH_POPUP | POP_STATE | SWITCH_STATE => 2,
            FORMAT_WIDE | POPUP_FREE => 3,
            ALLOCATE | ALLOCATE_NAMED | POPUP_CTOR | POPUP_PRICE | SET_PLAYLIST | SET_OWNED
            | AUDIO_OPTIONS_CTOR => 4,
            BUY | AUDIO_PLAY => 5,
            MUSIC_POST_EVENT => 2,
            _ => panic!("missing request-line fake {target:#x}"),
        };
        let args = record(c, target, argc);
        let result = match target {
            HASH => {
                let index = next(c, HASH_COUNT);
                if mutate {
                    c.bus.write32(LOCALE + LOCALE_VTABLE, OTHER_LOCALE_TABLE);
                    c.bus.write16(LOCALE_TABLE + LOOKUP_SLOT, 0x34);
                    c.bus.write32(LOCALE_TABLE + LOOKUP_SLOT + 4, LOOKUP);
                    c.bus.write32(SELF + state::HELP, REPLACEMENT);
                    if entry == 0x0019_6f98 {
                        c.bus.write32(WIDGET + OBJECT_NAME, 0x1234);
                    }
                }
                if entry == 0x0019_6f98
                    && (index == c.bus.read32(MATCH) || (flags & REPEAT_FREE != 0 && index >= 35))
                {
                    sx(0x8123_4567)
                } else {
                    wide(seed, 0x7234_0000 ^ (args[0] as u32).rotate_left(7))
                }
            }
            LOOKUP => wide(seed + 1, WIDE_FORMAT),
            WIDE_LENGTH => wide(seed + 2, 6),
            STRLEN => wide(seed + 1, 7),
            ALLOCATE => {
                if mutate {
                    c.bus.write64(SELF + state::PLAYLIST, 0x8000_0000_0000_001f);
                    c.bus.write32(SELF + state::COUNT_TEXT, REPLACEMENT);
                    c.bus.write32(SELF + state::ARTIST, REPLACEMENT);
                }
                c.bus.read64(ALLOCATION_ANSWER)
            }
            FORMAT_WIDE => {
                let output = args[0] as u32;
                if output != 0 {
                    assert!((BASE..BASE + 0x20000).contains(&output));
                    c.bus.write32(
                        output,
                        if flags & ALIAS != 0 {
                            REPLACEMENT
                        } else {
                            args[1] as u32 ^ args[2] as u32
                        },
                    );
                    c.bus.write32(output + 4, 0);
                }
                0
            }
            SET_STRING | SET_WIDE | SET_TEXT_ID => {
                let object = args[0] as u32;
                assert!((WIDGETS..WIDGETS + 0x3000).contains(&object));
                c.bus.write32(
                    object + 0x78,
                    if target == SET_TEXT_ID {
                        args[1] as u32
                    } else {
                        u32::MAX
                    },
                );
                c.bus.write32(object + 0x7c, args[1] as u32);
                if mutate {
                    let in_store = c.bus.read32(COUNT) & 1 == 0;
                    c.bus.write32(SELF + state::IN_STORE, u32::from(in_store));
                }
                0
            }
            SHOW => {
                let index = next(c, SHOW_COUNT);
                if mutate {
                    c.bus.write64(SELF + state::OWNED, u64::MAX);
                    c.bus.write32(SELF + state::ARTIST, REPLACEMENT);
                    c.bus.write32(SELF + state::COST_TEXT, REPLACEMENT);
                    c.bus.write32(SELF + state::IN_STORE, index & 1);
                    for row in 0..6 {
                        c.bus.write32(
                            SELF + state::FREE_MARKERS + row * 4,
                            if row & 1 == 0 {
                                WIDGETS + 0x2000 + row * 0x100
                            } else {
                                0
                            },
                        );
                    }
                }
                0
            }
            FREE => {
                if mutate {
                    c.bus.write32(SELF + state::COST_TEXT, REPLACEMENT);
                    c.bus.write32(SELF + state::ENGINE, ENGINE2);
                }
                0
            }
            BE_GET => {
                if mutate && entry == BUY_SONG {
                    c.bus.write64(SELF + state::OWNED, 1 << 40);
                    c.bus.write32(SELF + state::CHARACTER, u32::MAX);
                }
                wide(seed + 1, BACKEND)
            }
            BE_INTERFACE => {
                if mutate {
                    c.bus.write8(SELF + state::PLAYER, 0xfd);
                }
                wide(seed + 2, INTERFACE)
            }
            BUY => {
                if mutate {
                    c.bus.write64(SELF + state::OWNED, 1 << 61);
                    c.bus.write64(SELF + state::PLAYLIST, 1 << 60);
                }
                wide(seed + 1, 0xffff_8123)
            }
            ALLOCATE_NAMED => {
                if mutate {
                    c.bus.write32(SELF + state::ENGINE, ENGINE2);
                }
                wide(seed + 1, POPUP)
            }
            POPUP_CTOR => {
                if mutate {
                    c.bus.write64(SELF + state::OWNED, 0xff);
                }
                wide(seed + 2, POPUP)
            }
            SONG_TITLE | SONG_ARTIST | MUSIC_TITLE | MUSIC_ARTIST => {
                if mutate && target == SONG_TITLE {
                    c.bus.write64(SELF + state::OWNED, 0);
                    c.bus.write32(SELF + state::MONEY, u32::MAX);
                }
                wide(seed + 1, ASCII)
            }
            SONG_PRICE => {
                if mutate {
                    c.bus.write32(SELF + state::MONEY, 7000);
                    c.bus.write64(SELF + state::OWNED, 0x3f);
                }
                c.bus.read64(PRICE_ANSWER)
            }
            FORMAT_MONEY => {
                if mutate {
                    c.bus.write32(SELF + state::CASH, REPLACEMENT);
                    c.bus.write32(SELF + state::COST_TEXT, REPLACEMENT);
                }
                wide(seed + 2, ASCII)
            }
            SET_PLAYLIST => {
                if mutate {
                    c.bus.write8(SELF + state::PLAYER, 0xfe);
                    c.bus.write32(SELF + state::CHARACTER, 0x8000_0001);
                    c.bus.write64(SELF + state::OWNED, 1 << 63);
                    c.bus.write64(SELF + state::PLAYLIST, 1 << 62);
                }
                0
            }
            AUDIO_GET => {
                let index = next(c, AUDIO_CALLS);
                if mutate && entry == 0x0019_77d0 && index == 1 {
                    c.bus.write32(AUDIO + AUDIO_CURRENT, 0x9876_5432);
                }
                let audio = if flags & TYPED_AUDIO != 0 {
                    LIVE_AUDIO
                } else {
                    AUDIO
                };
                wide(seed + 1, audio)
            }
            BUY_SONG | REFRESH | SONG_INFO => {
                if mutate {
                    c.bus.write32(SELF + state::FIRST, 3);
                    c.bus.write32(ITEM + ITEM_INDEX, 5);
                    c.bus.write32(WIDGET + ITEM_INDEX, 4);
                    for index in 0..12 {
                        c.bus
                            .write32(SELF + state::SONGS + index * 4, 0x8000_0040 + index);
                    }
                }
                0
            }
            AUDIO_OPTIONS_CTOR => {
                if mutate {
                    c.bus.write32(SELF + state::ENGINE, ENGINE2);
                }
                c.bus.read64(NEXT_ANSWER)
            }
            _ => 0,
        };
        c.g[V0][0] = result;
    }

    macro_rules! fake_targets {
        ($(($name:ident, $previous:ident, $generated:path, $slot:path, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*
            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $name);)*
            }
        };
    }

    fake_targets!(
        (
            fake_show,
            P_SHOW,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s13::OVERRIDE_003A4A88,
            SHOW
        ),
        (
            fake_lookup,
            P_LOOKUP,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s02::OVERRIDE_00195EB8,
            LOOKUP
        ),
        (
            fake_hash,
            P_HASH,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s10::OVERRIDE_00317670,
            HASH
        ),
        (
            fake_wide_length,
            P_WIDE_LENGTH,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s14::OVERRIDE_003DBCA0,
            WIDE_LENGTH
        ),
        (
            fake_allocate,
            P_ALLOCATE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s10::OVERRIDE_00317E30,
            ALLOCATE
        ),
        (
            fake_format,
            P_FORMAT,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s08::OVERRIDE_002C26D0,
            FORMAT_WIDE
        ),
        (
            fake_set_wide,
            P_SET_WIDE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s13::OVERRIDE_003A0E90,
            SET_WIDE
        ),
        (
            fake_free,
            P_FREE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s10::OVERRIDE_00317E98,
            FREE
        ),
        (
            fake_money,
            P_MONEY,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_00198AF0,
            FORMAT_MONEY
        ),
        (
            fake_string,
            P_STRING,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s13::OVERRIDE_003A0C50,
            SET_STRING
        ),
        (
            fake_buy_song,
            P_BUY_SONG,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_001988D8,
            BUY_SONG
        ),
        (
            fake_refresh,
            P_REFRESH,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s02::OVERRIDE_00197B88,
            REFRESH
        ),
        (
            fake_info,
            P_INFO,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_001986D0,
            SONG_INFO
        ),
        (
            fake_update_money,
            P_UPDATE_MONEY,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_001985B0,
            UPDATE_MONEY
        ),
        (
            fake_slots,
            P_SLOTS,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_001985F0,
            SLOT_ICONS
        ),
        (
            fake_buttons,
            P_BUTTONS,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_00198340,
            BUTTON_TEXT
        ),
        (
            fake_help,
            P_HELP,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s02::OVERRIDE_001981F8,
            HELP_TEXT
        ),
        (
            fake_backend,
            P_BACKEND,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s01::OVERRIDE_0014DC80,
            BE_GET
        ),
        (
            fake_interface,
            P_INTERFACE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s01::OVERRIDE_0014DD58,
            BE_INTERFACE
        ),
        (
            fake_buy,
            P_BUY,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s01::OVERRIDE_00158558,
            BUY
        ),
        (
            fake_named_alloc,
            P_NAMED_ALLOC,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s10::OVERRIDE_00317D70,
            ALLOCATE_NAMED
        ),
        (
            fake_popup_ctor,
            P_POPUP_CTOR,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s04::OVERRIDE_001CABA8,
            POPUP_CTOR
        ),
        (
            fake_title,
            P_TITLE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_00198A88,
            SONG_TITLE
        ),
        (
            fake_price,
            P_PRICE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_00198AE8,
            SONG_PRICE
        ),
        (
            fake_popup_free,
            P_POPUP_FREE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s04::OVERRIDE_001CA900,
            POPUP_FREE
        ),
        (
            fake_popup_price,
            P_POPUP_PRICE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s04::OVERRIDE_001CA980,
            POPUP_PRICE
        ),
        (
            fake_push,
            P_PUSH,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s13::OVERRIDE_0039F290,
            PUSH_POPUP
        ),
        (
            fake_icons,
            P_ICONS,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s02::OVERRIDE_00197CA0,
            SONG_ICONS
        ),
        (
            fake_count,
            P_COUNT,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s02::OVERRIDE_00198118,
            SONG_COUNT
        ),
        (
            fake_popup,
            P_POPUP,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_00198988,
            OPEN_POPUP
        ),
        (
            fake_playlist,
            P_PLAYLIST,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s01::OVERRIDE_00158848,
            SET_PLAYLIST
        ),
        (
            fake_owned,
            P_OWNED,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s01::OVERRIDE_00158820,
            SET_OWNED
        ),
        (
            fake_audio,
            P_AUDIO,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s07::OVERRIDE_0028B180,
            AUDIO_GET
        ),
        (
            fake_audio_playlist,
            P_AUDIO_PLAYLIST,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s07::OVERRIDE_0028C2D0,
            AUDIO_SET_PLAYLIST
        ),
        (
            fake_post_event,
            P_POST_EVENT,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s08::OVERRIDE_002B3B88,
            MUSIC_POST_EVENT
        ),
        (
            fake_pop,
            P_POP,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s13::OVERRIDE_0039F190,
            POP_STATE
        ),
        (
            fake_audio_options,
            P_AUDIO_OPTIONS,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s02::OVERRIDE_00195FF0,
            AUDIO_OPTIONS_CTOR
        ),
        (
            fake_switch,
            P_SWITCH,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s13::OVERRIDE_0039F400,
            SWITCH_STATE
        ),
        (
            fake_audio_play,
            P_AUDIO_PLAY,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s07::OVERRIDE_0028CF98,
            AUDIO_PLAY
        ),
        (
            fake_now_playing,
            P_NOW_PLAYING,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s02::OVERRIDE_00197E70,
            NOW_PLAYING
        ),
        (
            fake_music_play,
            P_MUSIC_PLAY,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s08::OVERRIDE_002B4978,
            MUSIC_PLAY
        ),
        (
            fake_text_id,
            P_TEXT_ID,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s13::OVERRIDE_003A1000,
            SET_TEXT_ID
        ),
        (
            fake_artist,
            P_ARTIST,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s03::OVERRIDE_00198AB8,
            SONG_ARTIST
        ),
        (
            fake_strlen,
            P_STRLEN,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s15::OVERRIDE_00416810,
            STRLEN
        ),
        (
            fake_music_title,
            P_MUSIC_TITLE,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s08::OVERRIDE_002B40F0,
            MUSIC_TITLE
        ),
        (
            fake_music_artist,
            P_MUSIC_ARTIST,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s08::OVERRIDE_002B4120,
            MUSIC_ARTIST
        ),
        (
            fake_sprintf,
            P_SPRINTF,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s15::OVERRIDE_00417828,
            SPRINTF
        ),
        (
            fake_vfprintf,
            P_VFPRINTF,
            ssx3_game_base::difftest::fakes::deleted_body,
            ee::s15::OVERRIDE_0041B658,
            VFPRINTF
        ),
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC) ^ u64::from(entry), 0);
        c.pc = entry;
        for offset in (0..0xe000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MATCH, u32::MAX);
        c.bus.write64(PRICE_ANSWER, 5000);
        c.bus.write64(ALLOCATION_ANSWER, wide(seed + 1, BUFFER));
        c.bus.write64(NEXT_ANSWER, wide(seed + 2, POPUP));
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp.wrapping_sub(0x848), APP);
        c.bus.write32(gp.wrapping_add(0x410), AUDIO);
        c.bus.write32(gp.wrapping_sub(0x1850), 0x004a_18a0);
        c.bus.write32(gp.wrapping_sub(0x184c), 0x004a_18a4);
        c.bus.write32(APP + APP_LOCALE, LOCALE);
        c.bus.write32(LOCALE + LOCALE_VTABLE, LOCALE_TABLE);
        c.bus.write16(LOCALE_TABLE + LOOKUP_SLOT, (-12i16) as u16);
        c.bus.write32(LOCALE_TABLE + LOOKUP_SLOT + 4, LOOKUP);
        c.bus.write16(OTHER_LOCALE_TABLE + LOOKUP_SLOT, 0x18);
        c.bus.write32(OTHER_LOCALE_TABLE + LOOKUP_SLOT + 4, LOOKUP);
        c.bus.write16(WIDGET_TABLE + SHOW_SLOT, (-4i16) as u16);
        c.bus.write32(WIDGET_TABLE + SHOW_SLOT + 4, SHOW);
        c.bus.write16(OTHER_WIDGET_TABLE + SHOW_SLOT, 12);
        c.bus.write32(OTHER_WIDGET_TABLE + SHOW_SLOT + 4, SHOW);
        c.bus.write32(AUDIO + AUDIO_PLAYER_VTABLE, MUSIC_TABLE);
        c.bus
            .write16(MUSIC_TABLE + MUSIC_POST_EVENT_SLOT, (-8i16) as u16);
        c.bus
            .write32(MUSIC_TABLE + MUSIC_POST_EVENT_SLOT + 4, MUSIC_POST_EVENT);
        for index in 0..48 {
            let widget = WIDGETS + index * 0x100;
            c.bus.write32(
                widget + OBJECT_VTABLE,
                if index & 1 == 0 {
                    WIDGET_TABLE
                } else {
                    OTHER_WIDGET_TABLE
                },
            );
        }
        c.bus.write32(SELF + state::ENGINE, ENGINE);
        c.bus.write32(SELF + state::COUNT, 12);
        c.bus.write32(SELF + state::MENU, MENU);
        c.bus.write32(MENU + MENU_CURRENT, ITEM);
        c.bus.write32(CHILD + state::KIND, 7);
        c.bus.write32(CHILD + POPUP_ACCEPTED, 1);
        c.bus.write32(WIDGET + OBJECT_NAME, 0x8123_4567);
        for offset in [
            state::ARTIST,
            state::COST_TEXT,
            state::COST,
            state::CASH,
            state::COUNT_TEXT,
            state::HELP,
            state::SELECT_TEXT,
        ] {
            c.bus.write32(SELF + offset, WIDGET);
        }
        for index in -2i32..16 {
            c.bus.write32(
                SELF.wrapping_add(state::SONGS)
                    .wrapping_add((index as u32).wrapping_mul(4)),
                (index as u32).wrapping_add(9),
            );
        }
        c.bus.write8(SELF + state::PLAYER, 0x81);
        c.bus.write32(SELF + state::CHARACTER, 0x8000_0002);
        for index in 0..6 {
            c.bus.write32(
                SELF + state::FREE_MARKERS + index * 4,
                WIDGETS + 0x1000 + index * 0x100,
            );
        }
        for (index, byte) in b"Artist\0".iter().copied().enumerate() {
            c.bus.write8(ASCII + index as u32, byte);
        }
        for (index, word) in [b'%' as u16, b'd' as u16, 0].into_iter().enumerate() {
            c.bus.write16(WIDE_FORMAT + index as u32 * 2, word);
        }
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed + 1, WIDGET);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        for (index, register) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(u64::from(seed) ^ index as u64 ^ 0x9182_3456);
        }
    }

    fn outcome(c: &mut Cpu, body: GuestFn, returns_value: bool) {
        let ra = c.g[RA][0] as u32;
        body(c);
        let returned = c.pc == ra;
        c.bus.write32(OUTCOME, if returned { 1 } else { c.pc });
        if returned && returns_value {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! pair {
        ($(($new:ident, $adapter:ident, $returns:expr)),* $(,)?) => {$(
            fn $new(c: &mut Cpu) { outcome(c, $adapter, $returns); }
        )*};
    }

    pair!(
        (new_child, child_adapter, false),
        (new_count, count_adapter, false),
        (new_money, money_adapter, false),
        (new_slots, slots_adapter, false),
        (new_buy, buy_adapter, false),
        (new_popup, popup_adapter, false),
        (new_compare, compare_adapter, true),
        (new_action, action_adapter, false),
        (new_notify, notify_adapter, true),
        (new_help, help_adapter, false),
        (new_info, info_adapter, false),
        (new_title, title_adapter, true),
        (new_artist, artist_adapter, true),
        (new_price, price_adapter, true),
        (new_created, created_adapter, false),
    );

    // Unknown events; popup/non-popup enters and exits; canceled/accepted purchases;
    // flag already set/clear; cached song across callbacks; every purchase-call unwind.
    #[test]
    fn on_child_event_boundary() {
        fakes::boundary(new_child, 40, &|c, seed| {
            setup(c, seed, 0x0019_79d8);
            let event = [0, 0x15, 0x15, 0x16, 0x16, 0x16, 0x16, 0x1000_0016][seed as usize % 8];
            c.g[A1][0] = wide(seed + 1, CHILD);
            c.g[A2][0] = event;
            c.bus.write32(
                SELF + state::FLAGS,
                if seed & 1 == 0 {
                    0x8000_0000
                } else {
                    0xffff_ffff
                },
            );
            if seed % 8 == 2 || seed % 8 == 4 {
                c.bus.write32(CHILD + state::KIND, 6);
            }
            if seed % 8 == 5 {
                c.bus.write32(CHILD + POPUP_ACCEPTED, 0);
            }
            c.bus.write32(SELF + state::FIRST, 1);
            c.bus.write32(ITEM + ITEM_INDEX, 2);
            if (8..16).contains(&seed) {
                c.bus.write32(FLAGS, MUTATE);
            }
            if seed >= 16 {
                c.g[A2][0] = 0x16;
                c.bus.write32(CHILD + state::KIND, 7);
                c.bus.write32(CHILD + POPUP_ACCEPTED, 1);
                c.bus.write32(UNWIND_AT, (seed - 16) % 8);
            }
        });
    }

    // Zero/all/high-bit masks, null allocation, output/state alias, locale-vtable
    // mutation during hashing, post-allocation playlist mutation and all seven unwinds.
    #[test]
    fn update_song_count_boundary() {
        fakes::boundary(new_count, 32, &|c, seed| {
            setup(c, seed, SONG_COUNT);
            c.bus.write64(
                SELF + state::PLAYLIST,
                [0, u64::MAX, 1 << 63, 0x1234_5678_abcd_0123][seed as usize % 4],
            );
            if seed & 4 != 0 {
                c.bus.write32(FLAGS, MUTATE);
                c.bus.write32(LOCALE_TABLE + LOOKUP_SLOT + 4, 0);
            }
            if seed % 8 == 2 {
                c.bus.write64(ALLOCATION_ANSWER, 0);
            }
            if seed % 8 == 3 {
                c.bus.write32(FLAGS, MUTATE | ALIAS);
                c.bus
                    .write64(ALLOCATION_ANSWER, wide(seed, SELF + state::COUNT_TEXT));
            }
            if seed >= 16 {
                c.bus.write32(UNWIND_AT, (seed - 16) % 8);
            }
        });
    }

    // Missing cash label, signed/wide money inputs, full-width returned text,
    // callback replacement of the cash label and both unwind sites.
    #[test]
    fn update_money_boundary() {
        fakes::boundary(new_money, 16, &|c, seed| {
            setup(c, seed, UPDATE_MONEY);
            c.bus.write32(
                SELF + state::MONEY,
                [0, 5000, u32::MAX, 0x8000_0000][seed as usize % 4],
            );
            if seed % 4 == 0 {
                c.bus.write32(SELF + state::CASH, 0);
            }
            if seed & 4 != 0 {
                c.bus.write32(FLAGS, MUTATE);
            }
            if seed >= 8 {
                c.bus.write32(UNWIND_AT, (seed - 8) % 3);
            }
        });
    }

    // Each free-slot threshold, high-bit population count, null icons, both store
    // modes, live future-icon/store changes versus cached count, and every unwind.
    #[test]
    fn update_slot_icons_boundary() {
        fakes::boundary(new_slots, 40, &|c, seed| {
            setup(c, seed, SLOT_ICONS);
            let count = seed % 8;
            let owned = if count == 7 {
                u64::MAX
            } else {
                ((1u64 << count) - 1).rotate_right(3)
            };
            c.bus.write64(SELF + state::OWNED, owned);
            c.bus
                .write32(SELF + state::IN_STORE, u32::from(seed & 8 == 0));
            if seed < 16 && seed & 1 != 0 {
                c.bus.write32(SELF + state::FREE_MARKERS + 4, 0);
                c.bus.write32(SELF + state::FREE_MARKERS + 12, 0);
            }
            if (16..24).contains(&seed) || seed >= 32 {
                c.bus.write32(FLAGS, MUTATE);
            }
            if (24..32).contains(&seed) {
                c.bus.write32(UNWIND_AT, seed - 24);
            }
        });
    }

    // Free/paid threshold, all 64 mask bits, wrapped shift indices, signed player,
    // full-width song/handle forwarding, callback mask changes and every unwind.
    #[test]
    fn buy_song_boundary() {
        fakes::boundary(new_buy, 32, &|c, seed| {
            setup(c, seed, BUY_SONG);
            let count = seed % 8;
            c.bus
                .write64(SELF + state::OWNED, ((1u64 << count) - 1).rotate_left(60));
            c.bus.write64(SELF + state::PLAYLIST, 1 << 32);
            c.g[A1][0] = [0, 63, 64, u64::MAX, 0x1234_5678_0000_0007][seed as usize % 5];
            if seed & 8 != 0 {
                c.bus.write32(FLAGS, MUTATE);
            }
            if seed >= 16 {
                c.bus.write32(UNWIND_AT, (seed - 16) % 4);
            }
        });
    }

    // Free/paid popup arms, live engine/player/money reads, count captured after
    // construction but before title callback, wide values and all seven unwinds.
    #[test]
    fn open_buy_popup_boundary() {
        fakes::boundary(new_popup, 40, &|c, seed| {
            setup(c, seed, OPEN_POPUP);
            c.bus.write64(
                SELF + state::OWNED,
                [0, 0x1f, 0x3f, u64::MAX][seed as usize % 4],
            );
            c.bus.write32(SELF + state::MONEY, 0x8000_0001);
            c.g[A1][0] = wide(seed + 1, 63);
            if seed & 8 != 0 {
                c.bus.write32(FLAGS, MUTATE);
            }
            if seed >= 16 {
                c.bus.write32(UNWIND_AT, (seed - 16) % 8);
            }
        });
    }

    // Signed sort keys, equal/reversed inputs, both extrema and aliased pointers.
    #[test]
    fn compare_items_boundary() {
        fakes::boundary_mapped(
            new_compare,
            16,
            &|c, seed| {
                setup(c, seed, 0x0019_8da0);
                c.g[A0][0] = u64::from(ITEM);
                c.g[A1][0] = u64::from(ITEM + 4);
                c.bus.write32(ITEM, WIDGET);
                c.bus
                    .write32(ITEM + 4, if seed & 4 == 0 { REPLACEMENT } else { WIDGET });
                c.bus.write16(
                    WIDGET + ITEM_ORDER,
                    [0, 1, 0x7fff, 0x8000][seed as usize % 4],
                );
                c.bus.write16(
                    REPLACEMENT + ITEM_ORDER,
                    [1, 0, 0x8000, 0x7fff][seed as usize % 4],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn setup_selection(c: &mut Cpu, owned: u64, playlist: u64, store: bool, money: u32) {
        c.bus.write64(SELF + state::OWNED, owned);
        c.bus.write64(SELF + state::PLAYLIST, playlist);
        c.bus.write32(SELF + state::IN_STORE, u32::from(store));
        c.bus.write32(SELF + state::MONEY, money);
    }

    // Null/unknown actions; signed/wrapping list bounds; free/paid/poor buys;
    // empty, last-song, add and remove playlist cases; highlight; race pop versus
    // options construction (including null); live callback changes; all 11 exit unwinds.
    #[test]
    fn on_widget_action_boundary() {
        const BIT: u64 = 1 << 9;
        const CASES: &[(u64, u64, u64, bool, u32, bool)] = &[
            (0, 0, 0, false, 0, false),
            (1, 0, 0, false, 0, false),
            (5, 0, 0, false, 0, false),
            (5, 0x1f, 0, true, 0, false),
            (5, 0x3f, 0, true, 0, false),
            (5, 0x3f, 0, true, 5000, false),
            (5, 0x3f, 0, true, 5001, false),
            (5, BIT, 0, false, 0, false),
            (5, BIT, BIT, false, 0, false),
            (5, BIT, BIT | 1 << 63, false, 0, false),
            (5, BIT, 1 << 63, false, 0, false),
            (6, 0, 1 << 63, false, 0, true),
            (6, u64::MAX, 1 << 63, true, 0, true),
            (6, u64::MAX, 1 << 63, false, 0, false),
            (6, u64::MAX, 1 << 63, true, 0, false),
            (6, u64::MAX, 1 << 63, false, 0, false),
            (5, 0, 0, false, 0, false),
            (5, 0, 0, true, 0, false),
            (1, BIT, 0, false, 0, false),
            (0x1234_5678_0000_0005, 0, 0, true, 5000, false),
        ];
        fakes::boundary_mapped(
            new_action,
            CASES.len() as u32 * 2,
            &|c, seed| {
                setup(c, seed, 0x0019_7500);
                let case = seed as usize % CASES.len();
                let (event, owned, playlist, store, money, racing) = CASES[case];
                c.g[A2][0] = event;
                setup_selection(c, owned, playlist, store, money);
                c.bus.write32(APP + APP_RACE, u32::from(racing));
                if case == 0 {
                    c.g[A1][0] = 0;
                }
                if case == 15 {
                    c.bus.write64(NEXT_ANSWER, 0);
                }
                if case == 16 {
                    c.bus.write32(SELF + state::COUNT, 0xffff_ffff);
                }
                if case == 17 {
                    c.bus.write32(SELF + state::FIRST, 0x7fff_fffc);
                    c.bus.write32(WIDGET + ITEM_INDEX, 0x8000_0005);
                }
                if case == 18 {
                    c.bus.write32(SELF + state::FIRST, u32::MAX);
                }
                if seed as usize >= CASES.len() {
                    c.bus.write32(FLAGS, MUTATE);
                }
            },
            map_action_inputs,
            &[],
        );
        fakes::boundary_mapped(
            new_action,
            16,
            &|c, seed| {
                setup(c, seed, 0x0019_7500);
                c.g[A2][0] = 6;
                setup_selection(c, u64::MAX, 1 << 63, true, 0);
                c.bus.write32(UNWIND_AT, seed);
            },
            map_action_inputs,
            &[],
        );
    }

    // Notification status arms, including the empty/last playlist mask; free/paid
    // affordability; signed bounds and row wrapping; race-owned/unowned and menu
    // previews; full fifth playback argument; scroll, unknown and cancel; unwinds.
    #[test]
    fn on_widget_notify_boundary() {
        const BIT: u64 = 1 << 9;
        const CASES: &[(u64, u64, u64, bool, u32, bool)] = &[
            (6, BIT, 0, false, 0, false),
            (6, BIT, BIT, true, 0, false),
            (6, 0, BIT, true, 0, false),
            (6, 0, 0, false, 0, false),
            (6, BIT, BIT | 1, false, 0, false),
            (6, 0, BIT | 1, false, 0, false),
            (6, 0x1f, BIT | 1, true, 0, false),
            (6, 0x3f, BIT | 1, true, 0, false),
            (6, 0x3f, BIT | 1, true, 5000, false),
            (6, 0x3f, BIT | 1, true, u32::MAX, false),
            (8, BIT, 0, false, 0, true),
            (8, 0, 0, false, 0, true),
            (8, 0, 0, false, 0, false),
            (8, BIT, 0, false, 0, true),
            (4, 0, 0, false, 0, false),
            (9, 0, 0, false, 0, false),
            (0x1234_5678_0000_0006, BIT, 0, false, 0, false),
            (7, 0, 0, false, 0, false),
            (8, 0, 0, false, 0, false),
            (6, 0x3f, BIT | 1, true, 7000, false),
        ];
        fakes::boundary(new_notify, CASES.len() as u32 * 2, &|c, seed| {
            setup(c, seed, 0x0019_77d0);
            let case = seed as usize % CASES.len();
            let (event, owned, playlist, store, money, racing) = CASES[case];
            setup_selection(c, owned, playlist, store, money);
            c.g[A2][0] = event;
            c.g[A3][0] = wide(seed + 1, 0);
            c.bus.write32(APP + APP_RACE, u32::from(racing));
            if case == 13 {
                c.bus.write32(SELF + state::COUNT, 0xffff_ffff);
            }
            if case == 14 {
                c.g[A3][0] = 0x1234_5678_ffff_fffe;
            }
            if case == 18 {
                c.bus.write32(SELF + state::FIRST, 0x7fff_fffc);
                c.g[A3][0] = 0xffff_ffff_8000_0005;
            }
            if case == 19 {
                c.bus.write64(PRICE_ANSWER, 0x1234_5678_0000_0001);
            }
            if seed as usize >= CASES.len() {
                c.bus.write32(FLAGS, MUTATE);
            }
        });
        fakes::boundary(new_notify, 8, &|c, seed| {
            setup(c, seed, 0x0019_77d0);
            setup_selection(c, BIT, 0, false, 0);
            c.bus.write32(APP + APP_RACE, 1);
            c.g[A2][0] = 8;
            c.g[A3][0] = 0;
            c.bus.write32(UNWIND_AT, seed % 5);
        });
    }

    /// A song picked in a race becomes the live audio system's current song.
    #[test]
    fn on_widget_notify_sets_the_typed_song() {
        let mut c = difftest::fresh();
        setup(&mut c, 0, 0x0019_77d0);
        setup_selection(&mut c, 1 << 9, 0, false, 0);
        c.bus.write32(APP + APP_RACE, 1);
        c.g[A2][0] = 8;
        c.g[A3][0] = 0;
        let first = c.bus.read32(SELF + state::FIRST);
        let song = c.bus.read32(SELF + state::SONGS + 4 * first);
        c.bus.write32(FLAGS, TYPED_AUDIO);
        c.object::<SsxAudio>(LIVE_AUDIO).music_current_song_num = !song as i32;
        new_notify(&mut c);
        let current = c.object::<SsxAudio>(LIVE_AUDIO).music_current_song_num;
        assert_eq!(current as u32, song);
    }

    // Missing label; both owned help strings; affordable, free and unaffordable
    // store strings; both global game paths; wide signed prices, live label
    // replacement during hashing, and every external-call unwind.
    #[test]
    fn update_help_text_boundary() {
        const BIT: u64 = 1 << 9;
        const CASES: &[(u64, u64, bool, u32, u8)] = &[
            (BIT, 0, false, 0, 0),
            (BIT, BIT, false, 0, 0),
            (BIT, BIT | 1 << 63, false, 0, 0),
            (0x1f, 0, true, 0, 0),
            (0x3f, 0, true, 0, 0),
            (0x3f, 0, true, 5000, 0),
            (0x3f, 0, true, u32::MAX, 0),
            (0, 0, false, 0, 0),
            (0, 0, false, 0, 1),
            (0, 0, false, 0, 0xff),
        ];
        fakes::boundary(new_help, 40, &|c, seed| {
            setup(c, seed, HELP_TEXT);
            let (owned, playlist, store, money, path) = CASES[seed as usize % CASES.len()];
            setup_selection(c, owned, playlist, store, money);
            c.bus.write8(GAME_PATH, path);
            c.g[A1][0] = wide(seed + 1, 9);
            if seed == 0 {
                c.bus.write32(SELF + state::HELP, 0);
            }
            if (10..20).contains(&seed) {
                c.bus.write32(FLAGS, MUTATE);
            }
            if (20..30).contains(&seed) {
                c.bus.write64(
                    PRICE_ANSWER,
                    [u64::MAX, 0x1234_5678_0000_0000][seed as usize % 2],
                );
            }
            if seed >= 30 {
                c.bus.write32(UNWIND_AT, (seed - 30) % 5);
            }
        });
    }

    // Optional artist/price labels; owned, free and paid cost; both store modes;
    // null allocation; an output aliasing the live artist/price fields; vtable/
    // widget/state mutation during callbacks, full-width text and all 14 unwinds.
    #[test]
    fn show_song_info_boundary() {
        fakes::boundary(new_info, 48, &|c, seed| {
            setup(c, seed, SONG_INFO);
            c.g[A1][0] = wide(seed + 1, 9);
            let owned = [1 << 9, 0x1f, 0x3f][seed as usize % 3];
            setup_selection(c, owned, 0, seed & 4 != 0, 5000);
            if seed & 8 != 0 {
                c.bus.write32(SELF + state::ARTIST, 0);
            }
            if seed & 16 != 0 {
                c.bus.write32(SELF + state::COST_TEXT, 0);
            }
            if seed >= 32 {
                c.bus.write32(FLAGS, MUTATE);
                c.bus.write32(LOCALE_TABLE + LOOKUP_SLOT + 4, 0);
                c.bus.write32(SELF + state::ARTIST, WIDGET);
                c.bus.write32(SELF + state::COST_TEXT, WIDGET);
            }
            if seed % 12 == 3 {
                c.bus.write64(ALLOCATION_ANSWER, 0);
            }
            if seed % 12 == 4 {
                c.bus.write32(FLAGS, MUTATE | ALIAS);
                c.bus
                    .write64(ALLOCATION_ANSWER, wide(seed, SELF + state::ARTIST));
            }
        });
        fakes::boundary(new_info, 16, &|c, seed| {
            setup(c, seed, SONG_INFO);
            c.g[A1][0] = 9;
            setup_selection(c, 0x3f, 0, true, 5000);
            c.bus.write32(UNWIND_AT, seed);
        });
    }

    // Zero, negative and noncanonical whole-register song ids; wide audio/text
    // handles and return values; both query-call unwinds.
    #[test]
    fn get_song_title_boundary() {
        fakes::boundary(new_title, 16, &|c, seed| {
            setup(c, seed, SONG_TITLE);
            c.g[A1][0] = [0, 63, u64::MAX, 0x1234_5678_8000_0001][seed as usize % 4];
            if seed >= 8 {
                c.bus.write32(UNWIND_AT, (seed - 8) % 3);
            }
        });
    }

    #[test]
    fn get_song_artist_boundary() {
        fakes::boundary(new_artist, 16, &|c, seed| {
            setup(c, seed, SONG_ARTIST);
            c.g[A1][0] = [0, 63, u64::MAX, 0x1234_5678_8000_0001][seed as usize % 4];
            if seed >= 8 {
                c.bus.write32(UNWIND_AT, (seed - 8) % 3);
            }
        });
    }

    #[test]
    fn get_song_price_boundary() {
        fakes::boundary_mapped(
            new_price,
            4,
            &|c, seed| {
                setup(c, seed, SONG_PRICE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_format(c: &mut Cpu) {
        outcome(c, format_adapter, true);
        finish_trace(c);
    }

    // Compose the actual old sprintf/strlen chain, dropping only its captured
    // private subtree. All eight formats, grouping boundaries, signed extrema,
    // noncanonical high words and the two retained backend-call unwinds.
    #[test]
    fn format_money_boundary() {
        const AMOUNTS: &[u64] = &[
            0,
            1,
            999,
            1000,
            999_999,
            1_000_000,
            0x7fff_ffff,
            u64::MAX,
            0xffff_ffff_8000_0000,
            0x0000_0000_8000_0000,
            0x1234_5678_ffff_ffff,
            0xffff_ffff_0000_0000,
        ];
        fakes::boundary_mapped(
            new_format,
            AMOUNTS.len() as u32 * 8 + 4,
            &|c, seed| {
                setup(c, seed, FORMAT_MONEY);
                // The old body prints the amount with the `sprintf` format at 0x4a12c0 (game
                // data), the "%d" the typed side does in Rust.
                difftest::put_c_str(c, 0x004a_12c0, "%d");
                let format = seed % 8;
                let options = c.bus.read32(MONEY_OPTIONS);
                c.bus
                    .write32(MONEY_OPTIONS, (options & !(7 << 22)) | format << 22);
                c.g[A0][0] = AMOUNTS[seed as usize / 8 % AMOUNTS.len()];
                if seed >= AMOUNTS.len() as u32 * 8 {
                    c.bus.write32(UNWIND_AT, seed % 2);
                }
            },
            map_money_producers,
            &[],
        );
    }

    // Every primary/dynamic/array name and unmatched name, store toggles and free
    // thresholds, repeated matches in the six-marker walk, cached widget name,
    // live locale/label/state changes, and hash/action unwinds.
    #[test]
    fn on_widget_created_boundary() {
        fakes::boundary(new_created, 96, &|c, seed| {
            setup(c, seed, 0x0019_6f98);
            let matched = seed % 42;
            c.bus
                .write32(MATCH, if matched == 41 { u32::MAX } else { matched });
            let store = seed < 42;
            let owned = [0, 0x1f, 0x3f, u64::MAX][seed as usize / 21 % 4];
            setup_selection(c, owned, 0x8000_0000_0000_0001, store, 5000);
            if seed >= 84 {
                c.bus.write32(
                    MATCH,
                    [6, 9, 10, 12, 13, 17, 18, 19, 34, 35, 40, 41][(seed - 84) as usize],
                );
                c.bus.write32(FLAGS, MUTATE);
                c.bus.write32(LOCALE_TABLE + LOOKUP_SLOT + 4, 0);
            }
            if seed == 84 {
                c.bus.write32(FLAGS, MUTATE | ALIAS);
                c.bus
                    .write64(ALLOCATION_ANSWER, wide(seed, SELF + state::COUNT_TEXT));
            }
            if seed == 88 {
                setup_selection(c, 0x3f, 0, true, 5000);
            }
            if seed == 95 {
                c.bus.write32(FLAGS, REPEAT_FREE | MUTATE);
            }
        });
        fakes::boundary(new_created, 42, &|c, seed| {
            setup(c, seed, 0x0019_6f98);
            c.bus.write32(UNWIND_AT, seed);
        });
        fakes::boundary(new_created, 42, &|c, seed| {
            setup(c, seed, 0x0019_6f98);
            c.bus.write32(MATCH, seed);
            c.bus.write32(UNWIND_AT, seed + 1);
            setup_selection(c, 0x3f, 1 << 63, false, 5000);
        });
    }
}
