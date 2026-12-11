//! Profile-screen decisions over the live memory-card and UI layouts.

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
    pub const SCREEN: u32 = 0x40;
    pub const PLAYER: u32 = 0x44;
    pub const MESSAGE: u32 = 0x19c;
    pub const KEYBOARD: u32 = 0x1a4;
    pub const BUSY: u32 = 0x1a8;
    pub const DONE: u32 = 0x1ac;
    pub const PREVIOUS_SELECTION: u32 = 0x1bc;
    pub const CARD_STATE: u32 = 0x1c0;
    pub const PLAYER_SLOT: u32 = 0x1cc;
    pub const CARD_OP_PENDING: u32 = 0x1dc;
    pub const ERROR_POPUP: u32 = 0x204;
    pub const STATUS_POPUP: u32 = 0x210;
    pub const DISPLAY_STATE: u32 = 0x214;
    pub const DELETE_ENABLED: u32 = 0x220;
    pub const CONFIRM_ENABLED: u32 = 0x224;
    pub const PAD_SLOT: u32 = 0x22c;
    pub const SELECTED_PROFILE: u32 = 0x230;
    pub const HIDDEN: u32 = 0x234;
    pub const EXIT_MODE: u32 = 0x27c;
    pub const SET_DISPLAY_STATE: u32 = 0x118;
    pub const SHOW_MESSAGE: u32 = 0x120;
    pub const IS_READY: u32 = 0x150;
}

mod widget {
    pub const VTABLE: u32 = 8;
    pub const ID: u32 = 0x18;
    pub const ENABLE: u32 = 0x38;
    pub const STATIC: u32 = 0x40;
    pub const VISIBLE: u32 = 0x48;
    pub const TEXT_ENABLED: u32 = 0xc8;
}

mod manager {
    pub const POLL_FULL: u32 = 0x11c;
    pub const SLOT: u32 = 0x428;
    pub const CARD: u32 = 0x434;
}

const PROFILE_MODE_GP: u32 = 0x1b08;
const APP_GP: u32 = 0x848;
const PROFILE_TABLE: u32 = 0x0046_bfd0;
const SELECT_TABLE: u32 = 0x0046_c158;
const SELECT_DTOR_TABLE: u32 = 0x0046_d0d0;
const BIO_TABLE: u32 = 0x0046_b160;
const RACE_OPTIONS: u32 = 0x0053_5bc8;
const TRACK_INDEX: u32 = 0x0053_5c08;
const HASH: u32 = 0x0031_7670;
const FIND: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const UI_CTOR: u32 = 0x0039_e2a0;
const UI_DTOR: u32 = 0x0039_e390;
const UI_RENDER: u32 = 0x0039_e6b8;
const CARD_CTOR: u32 = 0x001d_53b0;
const CARD_DTOR: u32 = 0x001d_5428;
const CARD_SHUTDOWN: u32 = 0x001d_58b8;
const GET_MANAGER: u32 = 0x0022_7f80;
const GET_BACKEND: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_PAD: u32 = 0x0014_7318;
const GET_PAD_MASK: u32 = 0x001a_1cd0;
const REFRESH_PROFILES: u32 = 0x0018_f2b8;
const REFRESH_SLOTS: u32 = 0x0018_f9d8;
const SETUP_TITLES: u32 = 0x0019_02c0;
const SHOW_NEW: u32 = 0x0019_0540;
const SHOW_LOAD: u32 = 0x0019_0670;
const SHOW_SAVE: u32 = 0x0019_0768;
const SET_TEXT_ID: u32 = 0x003a_1000;
const SWITCH_STATE: u32 = 0x0039_f400;
const SWITCH_CLOSE: u32 = 0x0039_f4c0;
const SET_GAME_MODE: u32 = 0x0014_4df0;
const SET_GAME_EVENT: u32 = 0x0014_51e8;
const GET_TRACK: u32 = 0x0014_6d98;
const ALLOC: u32 = 0x0031_7d70;
const NEW_ARRAY: u32 = 0x0031_7e30;
const FREE: u32 = 0x0031_7e98;
const PRE_GAME_CTOR: u32 = 0x0023_2720;
const TITLE_CTOR: u32 = 0x0019_4738;
const APP_NEXT: u32 = 0x0031_6ef8;
const BEGIN_SAVE: u32 = 0x0023_cae8;
const STATUS_TEXT: u32 = 0x0024_1e18;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn read(c: &mut Cpu, object: u64, offset: u32) -> u64 {
    c.lw(field(object, offset))
}

fn global(c: &Cpu, offset: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(offset)
}

// Only write the arguments this call prepares. In particular GetInterface's
// backend continuation does not have an all-return a2/a3 kill certificate.
fn bridge(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn method(c: &mut Cpu, object: u64, table_offset: u32, slot: u32) -> (u64, u32) {
    let table = read(c, object, table_offset) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx(field(object, delta)), target)
}

fn find(c: &mut Cpu, this: u64, name: u32) -> Result<u64, Unwound> {
    let hash = bridge(c, HASH, &[sx(name)])?;
    let screen = read(c, this, state::SCREEN);
    bridge(c, FIND, &[screen, hash])
}

fn widget_flag(c: &mut Cpu, object: u64, slot: u32, value: u64) -> Flow {
    let (receiver, target) = method(c, object, widget::VTABLE, slot);
    bridge(c, target, &[receiver, value])?;
    Ok(())
}

fn visible(c: &mut Cpu, this: u64, name: u32, value: u64) -> Flow {
    let object = find(c, this, name)?;
    // These sites load the function into a2, unlike the saved-object sites.
    let (receiver, target) = method(c, object, widget::VTABLE, widget::VISIBLE);
    bridge(c, target, &[receiver, value, sx(target)])?;
    Ok(())
}

fn create_screen(c: &mut Cpu, this: u64, name: u32) -> Flow {
    let engine = read(c, this, state::ENGINE);
    let hash = bridge(c, HASH, &[sx(name)])?;
    let screen = bridge(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, state::SCREEN), screen);
    if screen != 0 {
        bridge(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(())
}

pub fn select_profile_init(c: &mut Cpu, this: u64) -> Flow {
    create_screen(c, this, 0x0045_e240)
}

pub fn profile_load_on_widget_notify(c: &mut Cpu, this: u64, message: u64) -> Result<u64, Unwound> {
    let app = c.lw(global(c, APP_GP));
    let manager = bridge(c, GET_MANAGER, &[app])?;
    let reject = match message {
        6 => {
            let card = read(c, manager, manager::CARD);
            let slot = read(c, manager, manager::SLOT);
            let (receiver, target) = method(c, card, 0, 0x1b0);
            bridge(c, target, &[receiver, slot, card])? == 0
        }
        8 => c.lw(global(c, PROFILE_MODE_GP)) == 2 || read(c, this, state::DELETE_ENABLED) == 0,
        9 => true,
        _ => false,
    };
    Ok(if reject { 0x100 } else { 0x101 })
}

pub fn profile_load_v37(c: &mut Cpu, this: u64, selected: u64) -> Flow {
    if read(c, this, state::HIDDEN) != selected {
        let off = selected ^ 1;
        visible(c, this, 0x004a_15e0, off)?;
        if c.lw(global(c, PROFILE_MODE_GP)) == 2 {
            visible(c, this, 0x004a_15d8, off)?;
        } else {
            for name in [0x004a_15d0, 0x004a_1458, 0x004a_1460] {
                visible(c, this, name, off)?;
            }
        }
        c.sw(field(this, state::HIDDEN), selected);
    }
    Ok(())
}

pub fn profile_load_v38(c: &mut Cpu, this: u64, selected: u64) -> Flow {
    let off = selected ^ 1;
    if c.lw(global(c, PROFILE_MODE_GP)) != 2 {
        visible(c, this, 0x004a_1458, off)?;
        visible(c, this, 0x004a_1460, off)?;
    }
    c.sw(field(this, state::DELETE_ENABLED), off);
    Ok(())
}

pub fn profile_load_v26(c: &mut Cpu, this: u64) -> Flow {
    let target = if read(c, this, state::DISPLAY_STATE) == 3 {
        REFRESH_PROFILES
    } else {
        REFRESH_SLOTS
    };
    bridge(c, target, &[this])?;
    Ok(())
}

pub fn profile_load_v33(c: &mut Cpu, this: u64) -> Flow {
    if read(c, this, state::DONE) == 0 {
        let mode = read(c, this, state::EXIT_MODE);
        match mode {
            0 => {
                let engine = read(c, this, state::ENGINE);
                let selection = read(c, this, state::PREVIOUS_SELECTION);
                let owner = read(c, engine, 0);
                let (receiver, target) = method(c, owner, 4, 0x28);
                let next = bridge(c, target, &[receiver, this, selection, owner])?;
                if next != 0 {
                    let engine = read(c, this, state::ENGINE);
                    bridge(c, SWITCH_CLOSE, &[sx(field(engine, 0x18)), next])?;
                }
            }
            1 => {
                // Cached interfaces may return a3 live. Here it crosses only
                // the no-read BE lookup/query context before SetGameMode
                // (0x144df0) overwrites a3 and a2 before its first call.
                let backend = bridge(c, GET_BACKEND, &[])?;
                let race = bridge(c, GET_INTERFACE, &[backend, 0])?;
                let backend = bridge(c, GET_BACKEND, &[])?;
                let player = bridge(c, GET_INTERFACE, &[backend, 1])?;
                bridge(c, SET_GAME_MODE, &[race, 4])?;
                bridge(c, SET_GAME_EVENT, &[race, 0x0c])?;
                let track = bridge(c, GET_TRACK, &[player, 0])?;
                c.sw(global(c, 0x1f38), mode);
                c.sw(TRACK_INDEX, track);
                let (receiver, target) = method(c, race, 0x0c, 8);
                bridge(c, target, &[receiver])?;
                let allocation = bridge(c, ALLOC, &[8, 0x0045_ce60, 0x100, 0])?;
                let state = bridge(c, PRE_GAME_CTOR, &[allocation])?;
                let app = c.lw(global(c, APP_GP));
                bridge(c, APP_NEXT, &[app, state])?;
            }
            2 => {
                c.sw(global(c, 0x1718), 0);
                let allocation = bridge(c, ALLOC, &[0x4c, 0x0045_e290, 0, 0])?;
                let engine = read(c, this, state::ENGINE);
                let next = bridge(c, TITLE_CTOR, &[allocation, engine])?;
                let engine = read(c, this, state::ENGINE);
                bridge(c, SWITCH_STATE, &[sx(field(engine, 0x18)), next])?;
            }
            _ => {}
        }
    }
    c.sw(field(this, state::DONE), 1);
    Ok(())
}

pub fn rider_bio_ctor(c: &mut Cpu, this: u64, engine: u64, rider: u64) -> Result<u64, Unwound> {
    let rider = rider as u8 as i8 as i64 as u64;
    bridge(c, UI_CTOR, &[this, engine])?;
    c.sw(field(this, state::ID), 0x0f);
    c.sw(field(this, state::VTABLE), BIO_TABLE as u64);
    c.sb(field(this, state::PLAYER), rider);
    let engine = read(c, this, state::ENGINE);
    let owner = read(c, engine, 0);
    let mask = bridge(c, GET_PAD_MASK, &[owner, rider])?;
    c.sb(field(this, state::PAD_MASK), mask);
    Ok(this)
}

pub fn select_profile_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    bridge(c, UI_CTOR, &[this, 0])?;
    c.sw(field(this, state::VTABLE), SELECT_TABLE as u64);
    Ok(this)
}

pub fn select_profile_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, state::VTABLE), SELECT_DTOR_TABLE as u64);
    bridge(c, UI_DTOR, &[this, flags])?;
    Ok(())
}

pub fn profile_load_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, state::VTABLE), PROFILE_TABLE as u64);
    bridge(c, CARD_DTOR, &[this, flags])?;
    Ok(())
}

pub fn select_profile_on_widget_action(c: &mut Cpu, this: u64, item: u64, action: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    let color: Option<crate::widget_support::UiColor> = match action {
        1 => Some([1.0, 0.0, 1.0, 0.0]),
        2 => Some([1.0; 4]),
        5 => Some([1.0, 1.0, 0.0, 0.0]),
        _ => None,
    };
    if let Some(color) = color {
        crate::widget_support::ui_object_set_color_virtual(c, item, color)?;
    }
    let slot = match action {
        5 => 0x20,
        6 => 0x28,
        _ => return Ok(()),
    };
    let engine = read(c, this, state::ENGINE);
    let id = read(c, item, widget::ID);
    let owner = read(c, engine, 0);
    let (receiver, target) = method(c, owner, 4, slot);
    let next = bridge(c, target, &[receiver, this, id, owner])?;
    if next != 0 {
        let engine = read(c, this, state::ENGINE);
        bridge(c, SWITCH_STATE, &[sx(field(engine, 0x18)), next])?;
    }
    Ok(())
}

pub fn profile_load_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    mode: u64,
    flags: u64,
) -> Result<u64, Unwound> {
    bridge(c, CARD_CTOR, &[this, engine, 0, flags])?;
    let flags = flags as u8;
    c.sw(field(this, state::ID), 0x23);
    c.sw(field(this, state::VTABLE), PROFILE_TABLE as u64);
    c.sw(global(c, PROFILE_MODE_GP), mode);
    c.sw(field(this, state::PLAYER_SLOT), 0);
    c.sw(field(this, state::SELECTED_PROFILE), 0);
    c.sw(field(this, state::HIDDEN), 0);
    c.sw(field(this, state::EXIT_MODE), 0);
    c.sb(field(this, state::PAD_MASK), u64::from(flags));
    c.sw(field(this, state::PAD_SLOT), 0);
    let mut remaining = flags;
    for _ in 0..3 {
        if remaining & 1 != 0 {
            break;
        }
        remaining >>= 1;
        // A live compatibility word, not a local count: an aliased store above
        // is allowed to have changed it.
        let index = read(c, this, state::PAD_SLOT);
        c.sw(
            field(this, state::PAD_SLOT),
            sx((index as u32).wrapping_add(1)),
        );
    }
    let backend = bridge(c, GET_BACKEND, &[])?;
    let player = bridge(c, GET_INTERFACE, &[backend, 1])?;
    let backend = bridge(c, GET_BACKEND, &[])?;
    bridge(c, GET_INTERFACE, &[backend, 0])?;
    // At 0x18ed60 the remaining GetPad calls read a1 only. Neither this
    // continuation nor GetPad reads a2/a3 before return; this is not a kill
    // certificate for any upstream caller that receives them live.
    let count = if c.lb(RACE_OPTIONS + 0x49) == 2 { 2 } else { 1 };
    for index in 0..count {
        let pad = bridge(c, GET_PAD, &[player, index])?;
        if pad == read(c, this, state::PAD_SLOT) {
            c.sw(field(this, state::PLAYER_SLOT), index);
            break;
        }
    }
    let index = c.lb(field(this, state::PLAYER_SLOT));
    c.sb(field(this, state::PLAYER), index);
    Ok(this)
}

pub fn profile_load_init(c: &mut Cpu, this: u64) -> Flow {
    create_screen(c, this, 0x0045_e250)?;
    bridge(c, SETUP_TITLES, &[this])?;
    let target = match c.lw(global(c, PROFILE_MODE_GP)) {
        1 => Some(SHOW_NEW),
        2 => Some(SHOW_LOAD),
        3 => Some(SHOW_SAVE),
        _ => None,
    };
    if let Some(target) = target {
        bridge(c, target, &[this])?;
    }
    Ok(())
}

pub fn profile_load_render(c: &mut Cpu, this: u64) -> Flow {
    bridge(c, UI_RENDER, &[this])?;
    Ok(())
}

pub fn profile_load_v39(c: &mut Cpu, this: u64, first: u64, second: u64) -> Flow {
    let confirm = find(c, this, 0x004a_15e0)?;
    let (name, off) = if c.lw(global(c, PROFILE_MODE_GP)) == 2 {
        (0x004a_15d8, first ^ 1)
    } else {
        (0x004a_15d0, second ^ 1)
    };
    visible(c, this, name, off)?;
    c.sw(field(this, state::CONFIRM_ENABLED), off);
    widget_flag(c, confirm, widget::VISIBLE, off)?;
    Ok(())
}

// 0x0018f2b8 remains legacy. GetCardErrorText has a legitimate no-write
// branch, but this caller supplies an uninitialized private frame. The card's
// title/date/time virtual outputs also lack owned-result APIs. Do not turn
// those historical bytes into a made-up empty string or a guest scratch frame.

fn find_player(c: &mut Cpu, this: u64, index: u32) -> Result<u64, Unwound> {
    let name = [b'p', b'l', b'a', b'y', b'e', b'r', b'0' + index as u8];
    let hash = sx(crate::ui_boundaries::str_hash_bytes(&name));
    let screen = read(c, this, state::SCREEN);
    bridge(c, FIND, &[screen, hash])
}

pub fn profile_load_refresh_slots(c: &mut Cpu, this: u64) -> Flow {
    let app = c.lw(global(c, APP_GP));
    let manager = bridge(c, GET_MANAGER, &[app])?;
    let (receiver, target) = method(c, this, state::VTABLE, state::IS_READY);
    if bridge(c, target, &[receiver])? != 0 {
        let card = read(c, manager, manager::CARD);
        let (receiver, target) = method(c, card, 0, 0x1a8);
        if bridge(c, target, &[receiver, card])? != 0 {
            let (receiver, target) = method(c, this, state::VTABLE, state::SET_DISPLAY_STATE);
            bridge(c, target, &[receiver, 3])?;
            bridge(c, REFRESH_PROFILES, &[this])?;
            return Ok(());
        }
    }
    for index in 1..=6 {
        let object = find_player(c, this, index)?;
        widget_flag(c, object, widget::TEXT_ENABLED, 0)?;
        widget_flag(c, object, widget::STATIC, 1)?;
    }
    Ok(())
}

pub fn profile_load_shutdown(c: &mut Cpu, this: u64) -> Flow {
    bridge(c, CARD_SHUTDOWN, &[this])?;
    c.sw(field(this, state::KEYBOARD), 0);
    Ok(())
}

pub fn profile_load_begin_card_op(c: &mut Cpu, this: u64) -> Flow {
    if read(c, this, state::CONFIRM_ENABLED) == 0 {
        return Ok(());
    }
    let app = c.lw(global(c, APP_GP));
    let manager = bridge(c, GET_MANAGER, &[app])?;
    let player = read(c, this, state::PLAYER_SLOT);
    bridge(c, BEGIN_SAVE, &[manager, 1, player])?;
    let popup = read(c, this, state::STATUS_POPUP);
    c.sw(field(this, state::CARD_STATE), 3);
    c.sw(field(this, state::BUSY), 1);
    c.sw(field(this, state::CARD_OP_PENDING), 1);
    if popup != 0 || read(c, this, state::ERROR_POPUP) != 0 {
        return Ok(());
    }
    c.sw(field(this, state::MESSAGE), 0x16);
    // This is the game's actual heap allocation, not storage for native locals.
    let buffer = bridge(c, NEW_ARRAY, &[0x640, 0x0045_e2a0, 0x100, 0])?;
    let app = c.lw(global(c, APP_GP));
    let manager = bridge(c, GET_MANAGER, &[app])?;
    bridge(c, STATUS_TEXT, &[manager, buffer, 0x320])?;
    let (receiver, target) = method(c, this, state::VTABLE, state::SHOW_MESSAGE);
    bridge(c, target, &[receiver, buffer, 1, 1, 0, 0, 1])?;
    c.sw(field(this, state::STATUS_POPUP), 1);
    if buffer != 0 {
        bridge(c, FREE, &[buffer])?;
    }
    Ok(())
}

// 0x0018fd90 remains legacy as a whole. Its empty-name arm uses a localized
// wide-to-ASCII printf format, then passes the private result to SetNameBySlot
// and UStr_FromAscii. Those registered owners expose pointer-only inputs;
// no owned formatter/name producer exists. Retaining an arbitrary fixed ABI
// buffer, truncating a localized name, or quietly skipping this arm is not valid.

pub fn profile_load_setup_titles(c: &mut Cpu, this: u64) -> Flow {
    for name in [
        0x0045_e318,
        0x0045_e330,
        0x0045_e348,
        0x0045_e358,
        0x004a_15d0,
        0x004a_15d8,
        0x004a_1458,
    ] {
        let object = find(c, this, name)?;
        // The original uses a2 for this object at these sites.
        let (receiver, target) = method(c, object, widget::VTABLE, widget::VISIBLE);
        bridge(c, target, &[receiver, 0, object])?;
    }
    for index in 1..=6 {
        let text = [b'0' + index as u8];
        let hash = sx(crate::ui_boundaries::str_hash_bytes(&text));
        let screen = read(c, this, state::SCREEN);
        let object = bridge(c, FIND, &[screen, hash])?;
        crate::text_support::set_string_bytes(c, object, &text)?;
        let object = find_player(c, this, index)?;
        c.sw(field(object, widget::ID), u64::from(index - 1));
    }
    for (name, enabled) in [(0x004a_1600, 0), (0x004a_1608, 1)] {
        let object = find(c, this, name)?;
        let (receiver, target) = method(c, object, widget::VTABLE, widget::ENABLE);
        bridge(c, target, &[receiver, enabled, sx(target)])?;
    }
    Ok(())
}

pub fn profile_load_show_new_title(c: &mut Cpu, this: u64) -> Flow {
    for (name, text) in [(0x0045_e318, 0x0045_e368), (0x0045_e348, 0x0045_e378)] {
        let object = find(c, this, name)?;
        widget_flag(c, object, widget::VISIBLE, 1)?;
        let hash = bridge(c, HASH, &[text])?;
        bridge(c, SET_TEXT_ID, &[object, hash])?;
    }
    visible(c, this, 0x004a_15d0, 1)?;
    visible(c, this, 0x004a_1458, 1)?;
    c.sw(field(this, state::CONFIRM_ENABLED), 1);
    c.sw(field(this, state::DELETE_ENABLED), 1);
    Ok(())
}

pub fn profile_load_show_load_title(c: &mut Cpu, this: u64) -> Flow {
    for (name, on) in [
        (0x0045_e330, 1),
        (0x0045_e358, 1),
        (0x004a_15d8, 1),
        (0x004a_1460, 0),
    ] {
        visible(c, this, name, on)?;
    }
    let app = c.lw(global(c, APP_GP));
    c.sw(field(this, state::DELETE_ENABLED), 0);
    c.sw(field(this, state::CONFIRM_ENABLED), 1);
    let manager = bridge(c, GET_MANAGER, &[app])?;
    c.sw(field(manager, manager::POLL_FULL), 0);
    Ok(())
}

pub fn profile_load_show_save_title(c: &mut Cpu, this: u64) -> Flow {
    for name in [0x0045_e318, 0x0045_e348, 0x004a_15d0, 0x004a_1458] {
        visible(c, this, name, 1)?;
    }
    c.sw(field(this, state::CONFIRM_ENABLED), 1);
    c.sw(field(this, state::DELETE_ENABLED), 1);
    Ok(())
}

pub fn profile_load_ctor_2(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    bridge(c, CARD_CTOR, &[this, 0, 0])?;
    c.sw(field(this, state::VTABLE), PROFILE_TABLE as u64);
    Ok(this)
}

macro_rules! flow_adapter {
    ($adapter:ident, $core:ident $(, $name:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $name = abi::arg64(c, $index);)*
            if $core(c $(, $name)*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

macro_rules! value_adapter {
    ($adapter:ident, $core:ident $(, $name:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $name = abi::arg64(c, $index);)*
            if let Ok(value) = $core(c $(, $name)*) {
                c.g[V0][0] = value;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

flow_adapter!(select_profile_init_adapter, select_profile_init, this = 0);
value_adapter!(
    profile_load_on_widget_notify_adapter,
    profile_load_on_widget_notify,
    this = 0,
    message = 2
);
flow_adapter!(
    profile_load_v37_adapter,
    profile_load_v37,
    this = 0,
    selected = 1
);
flow_adapter!(
    profile_load_v38_adapter,
    profile_load_v38,
    this = 0,
    selected = 1
);
flow_adapter!(profile_load_v26_adapter, profile_load_v26, this = 0);
flow_adapter!(profile_load_v33_adapter, profile_load_v33, this = 0);
value_adapter!(
    rider_bio_ctor_adapter,
    rider_bio_ctor,
    this = 0,
    engine = 1,
    rider = 2
);
value_adapter!(
    select_profile_ctor_2_adapter,
    select_profile_ctor_2,
    this = 0
);
flow_adapter!(
    select_profile_dtor_adapter,
    select_profile_dtor,
    this = 0,
    flags = 1
);
flow_adapter!(
    profile_load_dtor_adapter,
    profile_load_dtor,
    this = 0,
    flags = 1
);
flow_adapter!(
    select_profile_on_widget_action_adapter,
    select_profile_on_widget_action,
    this = 0,
    item = 1,
    action = 2
);

pub fn profile_load_ctor_adapter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let engine = abi::arg64(c, 1);
    let mode = abi::arg64(c, 2);
    let flags = abi::arg64(c, 3);
    if let Ok(value) = profile_load_ctor(c, this, engine, mode, flags) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

flow_adapter!(profile_load_init_adapter, profile_load_init, this = 0);
flow_adapter!(profile_load_render_adapter, profile_load_render, this = 0);
flow_adapter!(
    profile_load_v39_adapter,
    profile_load_v39,
    this = 0,
    first = 1,
    second = 2
);
flow_adapter!(
    profile_load_refresh_slots_adapter,
    profile_load_refresh_slots,
    this = 0
);
flow_adapter!(
    profile_load_shutdown_adapter,
    profile_load_shutdown,
    this = 0
);
flow_adapter!(
    profile_load_begin_card_op_adapter,
    profile_load_begin_card_op,
    this = 0
);
flow_adapter!(
    profile_load_setup_titles_adapter,
    profile_load_setup_titles,
    this = 0
);
flow_adapter!(
    profile_load_show_new_title_adapter,
    profile_load_show_new_title,
    this = 0
);
flow_adapter!(
    profile_load_show_load_title_adapter,
    profile_load_show_load_title,
    this = 0
);
flow_adapter!(
    profile_load_show_save_title_adapter,
    profile_load_show_save_title,
    this = 0
);
value_adapter!(profile_load_ctor_2_adapter, profile_load_ctor_2, this = 0);

/// Qualification, including the inherited backend frontier, is batch-wide.
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0018_ead8,
        select_profile_init_adapter,
        "FEScreenSelectProfile_Init",
    ),
    (
        0x0018_eeb8,
        profile_load_on_widget_notify_adapter,
        "cFEStateProfileLoad_OnWidgetNotify",
    ),
    (
        0x0018_ef70,
        profile_load_v37_adapter,
        "cFEStateProfileLoad_v37",
    ),
    (
        0x0018_f0b8,
        profile_load_v38_adapter,
        "cFEStateProfileLoad_v38",
    ),
    (
        0x0018_f278,
        profile_load_v26_adapter,
        "cFEStateProfileLoad_v26",
    ),
    (
        0x0018_faf0,
        profile_load_v33_adapter,
        "cFEStateProfileLoad_v33",
    ),
    (0x0019_0858, rider_bio_ctor_adapter, "cFEStateRiderBio_ctor"),
    (
        0x001d_e1b8,
        select_profile_ctor_2_adapter,
        "FEScreenSelectProfile_ctor_2",
    ),
    (
        0x001d_e1f0,
        select_profile_dtor_adapter,
        "FEScreenSelectProfile_dtor",
    ),
    (
        0x001d_e218,
        profile_load_dtor_adapter,
        "cFEStateProfileLoad_dtor",
    ),
    (
        0x0018_eca0,
        profile_load_ctor_adapter,
        "cFEStateProfileLoad_ctor",
    ),
    (
        0x0018_edc8,
        profile_load_init_adapter,
        "cFEStateProfileLoad_Init",
    ),
    (
        0x0018_ee98,
        profile_load_render_adapter,
        "cFEStateProfileLoad_Render",
    ),
    (
        0x0018_f168,
        profile_load_v39_adapter,
        "cFEStateProfileLoad_v39",
    ),
    (
        0x0018_fc70,
        profile_load_shutdown_adapter,
        "cFEStateProfileLoad_Shutdown",
    ),
    (
        0x0018_fc98,
        profile_load_begin_card_op_adapter,
        "cFEStateProfileLoad_BeginCardOp",
    ),
    (
        0x0019_0540,
        profile_load_show_new_title_adapter,
        "cFEStateProfileLoad_ShowNewProfileTitle",
    ),
    (
        0x0019_0670,
        profile_load_show_load_title_adapter,
        "cFEStateProfileLoad_ShowLoadTitle",
    ),
    (
        0x0019_0768,
        profile_load_show_save_title_adapter,
        "cFEStateProfileLoad_ShowSaveTitle",
    ),
    (
        0x001d_e240,
        profile_load_ctor_2_adapter,
        "cFEStateProfileLoad_ctor_2",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const DATA: u32 = 0x010c_0000;
    const GATE: u32 = 0x010c_f000;
    const MAGIC: u32 = 0x4e31_3405;
    const BASE: u32 = DATA + 0x10000;
    const THIS: u32 = BASE;
    const ENGINE_A: u32 = BASE + 0x1000;
    const ENGINE_B: u32 = BASE + 0x1200;
    const OWNER: u32 = BASE + 0x1400;
    const SCREEN_A: u32 = BASE + 0x1600;
    const SCREEN_B: u32 = BASE + 0x1800;
    const MANAGER_A: u32 = BASE + 0x2000;
    const MANAGER_B: u32 = BASE + 0x2800;
    const CARD: u32 = BASE + 0x3000;
    const RACE: u32 = BASE + 0x3400;
    const PLAYER: u32 = BASE + 0x3600;
    const TABLE_A: u32 = BASE + 0x3800;
    const TABLE_B: u32 = BASE + 0x3a00;
    const OBJECTS: u32 = BASE + 0x4000;
    const BUFFER: u32 = BASE + 0xc000;
    const TEXT_STORAGE: u32 = BASE + 0xd000;
    const ENTRY: u32 = BASE + 0xe000;
    const SEED: u32 = BASE + 0xe004;
    const COUNT: u32 = BASE + 0xe008;
    const LOOKUPS: u32 = BASE + 0xe00c;
    const ALLOCATIONS: u32 = BASE + 0xe010;
    const MANAGERS: u32 = BASE + 0xe014;
    const INTERFACES: u32 = BASE + 0xe018;
    const UNWIND_AT: u32 = BASE + 0xe01c;
    const MUTATE: u32 = BASE + 0xe020;
    const READY_ANSWER: u32 = BASE + 0xe028;
    const CARD_ANSWER: u32 = BASE + 0xe030;
    const SCREEN_ANSWER: u32 = BASE + 0xe038;
    const NEXT_ANSWER: u32 = BASE + 0xe040;
    const BUFFER_ANSWER: u32 = BASE + 0xe048;
    const PAD_ANSWER_0: u32 = BASE + 0xe050;
    const PAD_ANSWER_1: u32 = BASE + 0xe058;
    const RESULT: u32 = BASE + 0xe060;
    const JOURNAL: u32 = BASE + 0x10000;
    const UI_TABLE: u32 = 0x0049_4588;
    const OWNER_TABLE: u32 = 0x0046_d810;
    const CARD_TABLE: u32 = 0x0048_6f78;
    const RACE_TABLE: u32 = 0x0045_ae58;
    const PLAYER_TABLE: u32 = 0x0045_ae28;
    const READY: u32 = 0x001d_9880;
    const DISPLAY: u32 = 0x001d_9470;
    const MESSAGE: u32 = 0x001d_8530;
    const CARD_PRESENT: u32 = 0x002d_3810;
    const CARD_USABLE: u32 = 0x002d_3840;
    const ENABLE: u32 = 0x003a_4a48;
    const STATIC: u32 = 0x003a_4a68;
    const SHOW: u32 = 0x003a_4a88;
    const COLOR: u32 = 0x003a_4af8;
    const TEXT_ENABLED: u32 = 0x003a_5ea8;
    const NEXT: u32 = 0x001a_0830;
    const PREVIOUS: u32 = 0x001a_16c0;
    const COMMIT: u32 = 0x0014_4928;
    const DIRTY: u32 = 0x003a_4a08;
    const STYLE: u32 = 0x003a_5e88;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const FORMAT: u32 = 0x0041_7828;
    const VFPRINTF: u32 = 0x0041_b658;
    const SET_STRING: u32 = 0x003a_0c50;
    const SET_ASCII: u32 = 0x003a_0c70;
    const ASCII_WIDE: u32 = 0x0039_7ad8;
    const SET_WIDE: u32 = 0x003a_0eb0;
    const STRLEN: u32 = 0x0041_6810;
    const WIDE_LENGTH: u32 = 0x003d_bca0;
    const WIDE_COPY: u32 = 0x003d_be20;
    const WIDE_NCOPY: u32 = 0x003d_be40;

    const MOVE_SCREEN: u32 = 1;
    const MOVE_ENGINE: u32 = 2;
    const CHANGE_MODE: u32 = 4;
    const CHANGE_TABLE: u32 = 8;
    const CHANGE_PAD: u32 = 16;
    const CHANGE_POPUP: u32 = 32;

    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn private_stack(pointer: u64) -> bool {
        (difftest::SP - 0x1000..difftest::SP).contains(&(pointer as u32))
    }

    // Real interfaces: scalar methods consume no floats. These counts describe
    // reads, not all-return kill summaries. Bridges leave unprepared lanes live.
    fn arguments(target: u32) -> usize {
        match target {
            GET_BACKEND => 0,
            CREATE_SCREEN | ALLOC | NEW_ARRAY => 4,
            PLAY_FRAME | CARD_CTOR | BEGIN_SAVE | STATUS_TEXT | NEXT | PREVIOUS => 3,
            MESSAGE => 7,
            UI_CTOR | UI_DTOR | CARD_DTOR | GET_INTERFACE | GET_PAD | GET_PAD_MASK | FIND
            | SET_TEXT_ID | SWITCH_STATE | SWITCH_CLOSE | SET_GAME_MODE | SET_GAME_EVENT
            | GET_TRACK | TITLE_CTOR | APP_NEXT | DISPLAY | CARD_USABLE | ENABLE | STATIC
            | SHOW | TEXT_ENABLED | DIRTY | STYLE => 2,
            _ => 1,
        }
    }

    fn internal(target: u32, pointer: u64) -> bool {
        matches!(
            target,
            FORMAT
                | VFPRINTF
                | SET_STRING
                | SET_ASCII
                | ASCII_WIDE
                | SET_WIDE
                | STRLEN
                | WIDE_LENGTH
                | COLOR
        ) || (target == HASH && private_stack(pointer))
    }

    fn map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        let destination = call[1] as u32;
        // The real Cpy -> NCpy chain has already copied the private converted
        // label into its persistent allocation. Only this owned-source work
        // disappears; FreeStrings, allocation and CountLines remain external.
        let owned_copy = matches!(target, WIDE_COPY | WIDE_NCOPY)
            && c.bus.read32(ENTRY) == 0x0019_02c0
            && private_stack(call[2])
            && (TEXT_STORAGE..TEXT_STORAGE + 6 * 0x100).contains(&destination)
            && (destination - TEXT_STORAGE) % 0x100 == 0
            && (target == WIDE_COPY || call[3] == 0x7fff_ffff);
        if internal(target, call[1]) || owned_copy {
            return fakes::Map::Drop(0);
        }
        let mut record = [0; 7];
        record[0] = call[0];
        let count = arguments(target).min(4);
        if count != 0 {
            record[1..=count].copy_from_slice(&call[1..=count]);
        }
        fakes::Map::As(record)
    }

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$module::$old);
                    }
                    fake(c, $target);
                }
            )*
            fn install_fakes() {
                $(fakes::hook(
                    addr_of_mut!(ee::$module::$slot), $name, fakes::prev_cell($name),
                );)*
                install_real();
            }
        };
    }

    fake_slots!(
        (hash_f, s10, OVERRIDE_00317670, f_00317670__generated, HASH),
        (find_f, s13, OVERRIDE_0039D860, f_0039d860__generated, FIND),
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
            ui_ctor_f,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            UI_CTOR
        ),
        (
            ui_dtor_f,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            UI_DTOR
        ),
        (
            render_f,
            s13,
            OVERRIDE_0039E6B8,
            f_0039e6b8__generated,
            UI_RENDER
        ),
        (
            card_ctor_f,
            s04,
            OVERRIDE_001D53B0,
            f_001d53b0__generated,
            CARD_CTOR
        ),
        (
            card_dtor_f,
            s04,
            OVERRIDE_001D5428,
            f_001d5428__generated,
            CARD_DTOR
        ),
        (
            shutdown_f,
            s04,
            OVERRIDE_001D58B8,
            f_001d58b8__generated,
            CARD_SHUTDOWN
        ),
        (
            manager_f,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            GET_MANAGER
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
            pad_f,
            s01,
            OVERRIDE_00147318,
            f_00147318__generated,
            GET_PAD
        ),
        (
            mask_f,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            GET_PAD_MASK
        ),
        (
            profiles_f,
            s02,
            OVERRIDE_0018F2B8,
            f_0018f2b8__generated,
            REFRESH_PROFILES
        ),
        (
            slots_f,
            s02,
            OVERRIDE_0018F9D8,
            f_0018f9d8__generated,
            REFRESH_SLOTS
        ),
        (
            titles_f,
            s02,
            OVERRIDE_001902C0,
            f_001902c0__generated,
            SETUP_TITLES
        ),
        (
            new_f,
            s02,
            OVERRIDE_00190540,
            f_00190540__generated,
            SHOW_NEW
        ),
        (
            load_f,
            s02,
            OVERRIDE_00190670,
            f_00190670__generated,
            SHOW_LOAD
        ),
        (
            save_f,
            s02,
            OVERRIDE_00190768,
            f_00190768__generated,
            SHOW_SAVE
        ),
        (
            text_id_f,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            SET_TEXT_ID
        ),
        (
            switch_f,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            SWITCH_STATE
        ),
        (
            close_f,
            s13,
            OVERRIDE_0039F4C0,
            f_0039f4c0__generated,
            SWITCH_CLOSE
        ),
        (
            mode_f,
            s01,
            OVERRIDE_00144DF0,
            f_00144df0__generated,
            SET_GAME_MODE
        ),
        (
            event_f,
            s01,
            OVERRIDE_001451E8,
            f_001451e8__generated,
            SET_GAME_EVENT
        ),
        (
            track_f,
            s01,
            OVERRIDE_00146D98,
            f_00146d98__generated,
            GET_TRACK
        ),
        (
            alloc_f,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            ALLOC
        ),
        (
            array_f,
            s10,
            OVERRIDE_00317E30,
            f_00317e30__generated,
            NEW_ARRAY
        ),
        (free_f, s10, OVERRIDE_00317E98, f_00317e98__generated, FREE),
        (
            pre_game_f,
            s06,
            OVERRIDE_00232720,
            f_00232720__generated,
            PRE_GAME_CTOR
        ),
        (
            title_f,
            s02,
            OVERRIDE_00194738,
            f_00194738__generated,
            TITLE_CTOR
        ),
        (
            app_f,
            s10,
            OVERRIDE_00316EF8,
            f_00316ef8__generated,
            APP_NEXT
        ),
        (
            save_op_f,
            s06,
            OVERRIDE_0023CAE8,
            f_0023cae8__generated,
            BEGIN_SAVE
        ),
        (
            status_f,
            s06,
            OVERRIDE_00241E18,
            f_00241e18__generated,
            STATUS_TEXT
        ),
        (
            ready_f,
            s04,
            OVERRIDE_001D9880,
            f_001d9880__generated,
            READY
        ),
        (
            display_f,
            s04,
            OVERRIDE_001D9470,
            f_001d9470__generated,
            DISPLAY
        ),
        (
            message_f,
            s04,
            OVERRIDE_001D8530,
            f_001d8530__generated,
            MESSAGE
        ),
        (
            present_f,
            s09,
            OVERRIDE_002D3810,
            f_002d3810__generated,
            CARD_PRESENT
        ),
        (
            usable_f,
            s09,
            OVERRIDE_002D3840,
            f_002d3840__generated,
            CARD_USABLE
        ),
        (
            enable_f,
            s13,
            OVERRIDE_003A4A48,
            f_003a4a48__generated,
            ENABLE
        ),
        (
            static_f,
            s13,
            OVERRIDE_003A4A68,
            f_003a4a68__generated,
            STATIC
        ),
        (show_f, s13, OVERRIDE_003A4A88, f_003a4a88__generated, SHOW),
        (
            text_enabled_f,
            s13,
            OVERRIDE_003A5EA8,
            f_003a5ea8__generated,
            TEXT_ENABLED
        ),
        (next_f, s03, OVERRIDE_001A0830, f_001a0830__generated, NEXT),
        (
            previous_f,
            s03,
            OVERRIDE_001A16C0,
            f_001a16c0__generated,
            PREVIOUS
        ),
        (
            commit_f,
            s01,
            OVERRIDE_00144928,
            f_00144928__generated,
            COMMIT
        ),
        (
            dirty_f,
            s13,
            OVERRIDE_003A4A08,
            f_003a4a08__generated,
            DIRTY
        ),
        (
            style_f,
            s13,
            OVERRIDE_003A5E88,
            f_003a5e88__generated,
            STYLE
        ),
        (
            free_text_f,
            s13,
            OVERRIDE_003A0B38,
            f_003a0b38__generated,
            FREE_TEXT
        ),
        (
            count_lines_f,
            s13,
            OVERRIDE_003A0B90,
            f_003a0b90__generated,
            COUNT_LINES
        ),
    );

    macro_rules! real_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$module::$old);
                    }
                    ee::$module::$old(c);
                }
            )*
            fn install_real() {
                $(fakes::hook(
                    addr_of_mut!(ee::$module::$slot), $name, fakes::prev_cell($name),
                );)*
                fakes::hook(
                    addr_of_mut!(ee::s15::OVERRIDE_0041B658),
                    vfprintf_f,
                    fakes::prev_cell(vfprintf_f),
                );
            }
        };
    }

    // Compose the whole old private-name/text chain. Only its internal calls
    // disappear; callbacks, free/allocation/count calls and copied RAM remain.
    real_slots!(
        (format_old, s15, OVERRIDE_00417828, f_00417828__generated),
        (string_old, s13, OVERRIDE_003A0C50, f_003a0c50__generated),
        (ascii_old, s13, OVERRIDE_003A0C70, f_003a0c70__generated),
        (convert_old, s13, OVERRIDE_00397AD8, f_00397ad8__generated),
        (wide_old, s13, OVERRIDE_003A0EB0, f_003a0eb0__generated),
        (length_old, s15, OVERRIDE_00416810, f_00416810__generated),
        (
            wide_length_old,
            s14,
            OVERRIDE_003DBCA0,
            f_003dbca0__generated
        ),
        (copy_old, s14, OVERRIDE_003DBE20, f_003dbe20__generated),
        (ncopy_old, s14, OVERRIDE_003DBE40, f_003dbe40__generated),
        (color_old, s13, OVERRIDE_003A4AF8, f_003a4af8__generated),
    );

    fn vfprintf_f(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(vfprintf_f),
                ee::s15::f_0041b658__generated,
            );
        }
        let file = c.g[A0][0] as u32;
        let format = c.g[A1][0] as u32;
        let arguments = c.g[A2][0] as u32;
        let number = c.bus.read64(arguments) as u32 as i32;
        // All formats reaching this boundary are the actual "%d"/"player%d"
        // rodata. The real sprintf wrapper supplies FILE and va_list layouts.
        let mut bytes = Vec::new();
        let mut cursor = format;
        while c.bus.read8(cursor) != 0 {
            bytes.push(c.bus.read8(cursor));
            cursor += 1;
        }
        assert!(bytes == b"%d" || bytes == b"player%d");
        let output = if bytes == b"%d" {
            number.to_string()
        } else {
            format!("player{number}")
        };
        let destination = c.bus.read32(file);
        for (index, byte) in output.bytes().enumerate() {
            c.bus.write8(destination + index as u32, byte);
        }
        c.bus.write32(file, destination + output.len() as u32);
        c.g[V0][0] = output.len() as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake(c: &mut Cpu, target: u32) {
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let flags = c.bus.read32(MUTATE);
        let a = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        if target == HASH && private_stack(a[0]) {
            let result = sx(crate::ui_boundaries::str_hash(c, a[0] as u32));
            fakes::fake_call(c, target);
            c.g[V0][0] = result;
            return;
        }
        let index = c.bus.read32(COUNT);
        assert!(index < 256, "unbounded profile fixture");
        c.bus.write32(COUNT, index + 1);
        let record = JOURNAL + index * 0x80;
        c.bus.write32(record, target);
        for (lane, &value) in a.iter().take(arguments(target)).enumerate() {
            c.bus.write64(record + 8 + lane as u32 * 8, value);
        }
        if matches!(target, UI_DTOR | CARD_DTOR) {
            let table = c.bus.read32(THIS + state::VTABLE);
            c.bus.write32(record + 0x50, table);
        }
        if target == MESSAGE {
            // MemCardStateBase 0x46bfd0 +0x120 -> 0x1d8530 consumes
            // a0-a3,t0-t2. The generic oracle cannot see the last three.
            let pointer = a[1] as u32;
            let text = if pointer == 0 {
                0
            } else {
                c.bus.read32(pointer)
            };
            c.bus.write32(record + 0x50, text);
        }
        if target == SHOW {
            let enabled = c.bus.read32(THIS + state::CONFIRM_ENABLED);
            c.bus.write32(record + 0x50, enabled);
        }
        fakes::fake_call(c, target);
        let mut answer = 0xabcd_1234_0000_0000 | target as u64;
        match target {
            HASH => {
                answer = sx(crate::ui_boundaries::str_hash(c, a[0] as u32));
                if flags & MOVE_SCREEN != 0 {
                    c.bus.write32(THIS + state::SCREEN, SCREEN_B);
                }
                if flags & MOVE_ENGINE != 0 {
                    c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                }
            }
            FIND => {
                let n = c.bus.read32(LOOKUPS);
                c.bus.write32(LOOKUPS, n + 1);
                answer = wide(OBJECTS + n * 0x200, seed + n);
                if flags & CHANGE_MODE != 0 && n == 0 {
                    let gp = difftest::GAME_GP;
                    let old = c.bus.read32(gp - PROFILE_MODE_GP);
                    c.bus
                        .write32(gp - PROFILE_MODE_GP, if old == 2 { 3 } else { 2 });
                }
            }
            CREATE_SCREEN => {
                answer = c.bus.read64(SCREEN_ANSWER);
                if flags & MOVE_ENGINE != 0 {
                    c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                }
            }
            UI_CTOR | CARD_CTOR => {
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
                c.bus.write32(THIS + state::SCREEN, SCREEN_B);
            }
            GET_PAD_MASK => {
                answer = 0x1234_abcd_89ef_00a5;
                c.bus.write32(THIS + state::ENGINE, ENGINE_A);
            }
            GET_MANAGER => {
                let n = c.bus.read32(MANAGERS);
                c.bus.write32(MANAGERS, n + 1);
                answer = wide(if n & 1 == 0 { MANAGER_A } else { MANAGER_B }, seed + n);
                if flags & CHANGE_POPUP != 0 {
                    c.bus.write32(THIS + state::STATUS_POPUP, 7);
                }
            }
            GET_BACKEND => answer = wide(PLAYER, seed),
            GET_INTERFACE => {
                let n = c.bus.read32(INTERFACES);
                c.bus.write32(INTERFACES, n + 1);
                answer = wide(if a[1] == 0 { RACE } else { PLAYER }, seed + n);
            }
            GET_PAD => {
                answer = c.bus.read64(if a[1] == 0 {
                    PAD_ANSWER_0
                } else {
                    PAD_ANSWER_1
                });
                if flags & CHANGE_PAD != 0 {
                    c.bus.write32(THIS + state::PAD_SLOT, answer as u32);
                }
            }
            READY => answer = c.bus.read64(READY_ANSWER),
            CARD_PRESENT | CARD_USABLE => answer = c.bus.read64(CARD_ANSWER),
            DISPLAY => c.bus.write32(THIS + state::DISPLAY_STATE, a[1] as u32),
            NEXT | PREVIOUS => {
                answer = c.bus.read64(NEXT_ANSWER);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
            }
            GET_TRACK => answer = 0xdead_beef_8765_4321,
            ALLOC | PRE_GAME_CTOR | TITLE_CTOR => {
                answer = wide(BUFFER, seed + 1);
                c.bus.write32(THIS + state::ENGINE, ENGINE_B);
            }
            NEW_ARRAY => {
                if entry == 0x0018_fc98 {
                    answer = c.bus.read64(BUFFER_ANSWER);
                } else {
                    let n = c.bus.read32(ALLOCATIONS);
                    c.bus.write32(ALLOCATIONS, n + 1);
                    answer = wide(TEXT_STORAGE + n * 0x100, seed + n);
                }
            }
            STATUS_TEXT => {
                if a[1] != 0 {
                    c.bus.write32(a[1] as u32, 0x0053_0054);
                    c.bus.write16(a[1] as u32 + 4, 0);
                }
                if flags & CHANGE_TABLE != 0 {
                    c.bus.write32(THIS + state::VTABLE, PROFILE_TABLE);
                }
            }
            SET_TEXT_ID => c.bus.write32(a[0] as u32 + 0xb0, a[1] as u32),
            COUNT_LINES => {
                let object = a[0] as u32;
                let text = c.bus.read32(object + 0xb4);
                let label_and_nul = c.bus.read32(text);
                let capacity = c.bus.read16(object + 0xb8);
                c.bus.write32(record + 0x50, label_and_nul);
                c.bus.write16(record + 0x54, capacity);
                answer = 1;
            }
            SHOW | STATIC | TEXT_ENABLED | ENABLE => {
                if flags & MOVE_SCREEN != 0 {
                    c.bus.write32(THIS + state::SCREEN, SCREEN_A);
                }
                if flags & CHANGE_TABLE != 0 {
                    c.bus.write32(OBJECTS + widget::VTABLE, TABLE_B);
                }
            }
            CARD_SHUTDOWN => c.bus.write32(THIS + state::KEYBOARD, 0xfeed_beef),
            _ => {}
        }
        // Exercise both genuinely preserved lanes and destructive callbacks;
        // this is not used as an argument-kill certificate.
        if seed & 1 != 0 && !matches!(target, GET_BACKEND | GET_INTERFACE) {
            for (lane, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[register][0] =
                    fakes::mix((target as u64) << 32 ^ (index as u64) << 8 ^ lane as u64);
            }
        }
        c.g[V0][0] = answer;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        c.pc = entry;
        c.g[GP][0] = difftest::GAME_GP as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(ENGINE_A, seed + 1);
        c.g[A2][0] = 0x1234_5678_0000_0001;
        c.g[A3][0] = 0x8765_4321_0000_00a5;
        for (index, register) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = 0xfedc_ba98_7654_3210 ^ index as u64;
        }
        for index in 12..=15 {
            c.f[index] = 0x3f00_0000 ^ seed ^ index as u32;
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        for word in [COUNT, LOOKUPS, ALLOCATIONS, MANAGERS, INTERFACES] {
            c.bus.write32(word, 0);
        }
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MUTATE, 0);
        c.bus.write32(difftest::GAME_GP - APP_GP, ENGINE_A);
        c.bus.write32(difftest::GAME_GP - PROFILE_MODE_GP, 1);
        c.bus.write32(THIS + state::VTABLE, PROFILE_TABLE);
        c.bus.write32(THIS + state::ENGINE, ENGINE_A);
        c.bus.write32(THIS + state::SCREEN, SCREEN_A);
        c.bus.write32(ENGINE_A, OWNER);
        c.bus.write32(ENGINE_B, OWNER);
        c.bus.write32(OWNER + 4, OWNER_TABLE);
        for manager in [MANAGER_A, MANAGER_B] {
            c.bus.write32(manager + manager::SLOT, 1);
            c.bus.write32(manager + manager::CARD, CARD);
            c.bus.write32(manager + manager::POLL_FULL, 0x1234_5678);
        }
        c.bus.write32(CARD, CARD_TABLE);
        c.bus.write32(RACE + 0x0c, RACE_TABLE);
        c.bus.write32(PLAYER + 0x0c, PLAYER_TABLE);
        for offset in (0..0x100).step_by(4) {
            let word = c.bus.read32(UI_TABLE + offset);
            c.bus.write32(TABLE_A + offset, word);
            c.bus.write32(TABLE_B + offset, word);
        }
        // Same concrete UIText implementation, with a different legitimate
        // this adjustment. Every invocation resolves the live object's table.
        c.bus.write16(TABLE_B + widget::VISIBLE, (-4i16) as u16);
        for index in 0..64 {
            let object = OBJECTS + index * 0x200;
            c.bus.write32(object + widget::VTABLE, TABLE_A);
            c.bus.write32(object + widget::ID, index);
        }
        c.bus.write64(READY_ANSWER, 1);
        c.bus.write64(CARD_ANSWER, 1);
        c.bus.write64(SCREEN_ANSWER, wide(SCREEN_A, seed + 1));
        c.bus.write64(NEXT_ANSWER, wide(BUFFER, seed + 2));
        c.bus.write64(BUFFER_ANSWER, wide(BUFFER, seed + 1));
        c.bus.write64(PAD_ANSWER_0, 0);
        c.bus.write64(PAD_ANSWER_1, 1);
        c.bus.write32(THIS + state::DELETE_ENABLED, 1);
        c.bus.write32(THIS + state::CONFIRM_ENABLED, 1);
        c.bus.write32(THIS + state::PLAYER_SLOT, 2);
        c.bus.write32(THIS + state::DISPLAY_STATE, 3);
        c.bus.write32(THIS + state::HIDDEN, 0);
        c.bus.write32(THIS + state::DONE, 0);
        c.bus.write32(THIS + state::EXIT_MODE, 0);
        c.bus.write32(THIS + state::STATUS_POPUP, 0);
        c.bus.write32(THIS + state::ERROR_POPUP, 0);
        c.bus.write8(RACE_OPTIONS + 0x49, 2);
        assert_eq!(c.bus.read32(PROFILE_TABLE + state::IS_READY + 4), READY);
        assert_eq!(
            c.bus.read32(PROFILE_TABLE + state::SET_DISPLAY_STATE + 4),
            DISPLAY
        );
        assert_eq!(
            c.bus.read32(PROFILE_TABLE + state::SHOW_MESSAGE + 4),
            MESSAGE
        );
        assert_eq!(c.bus.read32(UI_TABLE + widget::VISIBLE + 4), SHOW);
        assert_eq!(c.bus.read32(UI_TABLE + 0x58 + 4), COLOR);
        assert_eq!(
            c.bus.read32(UI_TABLE + widget::TEXT_ENABLED + 4),
            TEXT_ENABLED
        );
        assert_eq!(c.bus.read32(OWNER_TABLE + 0x20 + 4), NEXT);
        assert_eq!(c.bus.read32(OWNER_TABLE + 0x28 + 4), PREVIOUS);
        assert_eq!(c.bus.read32(CARD_TABLE + 0x1a8 + 4), CARD_PRESENT);
        assert_eq!(c.bus.read32(CARD_TABLE + 0x1b0 + 4), CARD_USABLE);
        assert_eq!(c.bus.read32(RACE_TABLE + 8 + 4), COMMIT);
    }

    fn boundary(old: GuestFn, new: GuestFn, entry: u32, seeds: u32, fixture: fn(&mut Cpu, u32)) {
        install_fakes();
        fakes::boundary_mapped(
            old,
            new,
            seeds,
            &|c, seed| {
                setup(c, seed, entry);
                fixture(c, seed);
            },
            map,
            &[],
        );
    }

    macro_rules! result_oracle {
        ($old:ident, $new:ident, $module:ident, $generated:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ee::$module::$generated(c);
                if c.pc == difftest::RA {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                if c.pc == difftest::RA {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    result_oracle!(
        notify_old,
        notify_new,
        s02,
        f_0018eeb8__generated,
        profile_load_on_widget_notify_adapter
    );
    result_oracle!(
        bio_old,
        bio_new,
        s02,
        f_00190858__generated,
        rider_bio_ctor_adapter
    );
    result_oracle!(
        select_ctor_old,
        select_ctor_new,
        s04,
        f_001de1b8__generated,
        select_profile_ctor_2_adapter
    );
    result_oracle!(
        profile_ctor_old,
        profile_ctor_new,
        s02,
        f_0018eca0__generated,
        profile_load_ctor_adapter
    );
    result_oracle!(
        profile_ctor2_old,
        profile_ctor2_new,
        s04,
        f_001de240__generated,
        profile_load_ctor_2_adapter
    );

    #[test]
    fn select_profile_init_boundary() {
        // Screen failure/success, wide handles, owner captured before hash,
        // callback mutations and early unwind at every call.
        boundary(
            ee::s02::f_0018ead8__generated,
            select_profile_init_adapter,
            0x0018_ead8,
            24,
            |c, seed| {
                if seed % 3 == 0 {
                    c.bus.write64(SCREEN_ANSWER, 0);
                }
                c.bus.write32(MUTATE, MOVE_SCREEN | MOVE_ENGINE);
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, seed % 3);
                }
            },
        );
    }

    #[test]
    fn profile_load_on_widget_notify_boundary() {
        // 6: usable/unusable (including noncanonical wide truth); 8: mode2,
        // delete off/on; 9; other messages, including high-word-only variants.
        boundary(notify_old, notify_new, 0x0018_eeb8, 96, |c, seed| {
            let messages = [0, 6, 8, 9, 0x8000_0000_0000_0006, 0xffff_ffff_0000_0008];
            c.g[A2][0] = messages[seed as usize % messages.len()];
            c.bus.write32(
                difftest::GAME_GP - PROFILE_MODE_GP,
                if seed / 6 % 3 == 0 { 2 } else { 3 },
            );
            c.bus.write32(THIS + state::DELETE_ENABLED, (seed / 18) % 2);
            c.bus.write64(
                CARD_ANSWER,
                [0, 1, 0x1234_5678_0000_0000][seed as usize / 6 % 3],
            );
            if seed >= 72 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
        });
    }

    #[test]
    fn profile_load_v37_boundary() {
        // Equal/no-write, both mode families, wide XOR/comparison, callbacks
        // changing mode/screen/table and all call frontiers.
        boundary(
            ee::s02::f_0018ef70__generated,
            profile_load_v37_adapter,
            0x0018_ef70,
            96,
            |c, seed| {
                c.g[A1][0] = [0, 1, 0x1234_0000_0000_0000, u64::MAX][seed as usize % 4];
                c.bus.write32(THIS + state::HIDDEN, (seed / 4) % 2);
                c.bus.write32(
                    difftest::GAME_GP - PROFILE_MODE_GP,
                    if seed / 8 % 2 == 0 { 2 } else { 3 },
                );
                c.bus.write32(
                    MUTATE,
                    MOVE_SCREEN | CHANGE_TABLE | if seed / 16 % 2 == 0 { CHANGE_MODE } else { 0 },
                );
                if seed >= 64 {
                    c.bus.write32(UNWIND_AT, seed % 12);
                }
            },
        );
    }

    #[test]
    fn profile_load_v38_boundary() {
        // Mode2 still stores; non-boolean, wide and negative values stay XOR,
        // not !bool. Mode mutation after entry must not re-decide the branch.
        boundary(
            ee::s02::f_0018f0b8__generated,
            profile_load_v38_adapter,
            0x0018_f0b8,
            48,
            |c, seed| {
                c.g[A1][0] = [0, 1, 2, u64::MAX, 0x1234_5678_0000_0000][seed as usize % 5];
                c.bus.write32(
                    difftest::GAME_GP - PROFILE_MODE_GP,
                    if seed / 5 % 2 == 0 { 2 } else { 1 },
                );
                c.bus.write32(MUTATE, MOVE_SCREEN | CHANGE_MODE);
                if seed >= 30 {
                    c.bus.write32(UNWIND_AT, seed % 6);
                }
            },
        );
    }

    #[test]
    fn profile_load_v26_boundary() {
        // Both targets; signed loaded state, and unwind propagation.
        boundary(
            ee::s02::f_0018f278__generated,
            profile_load_v26_adapter,
            0x0018_f278,
            18,
            |c, seed| {
                c.bus.write32(
                    THIS + state::DISPLAY_STATE,
                    [0, 3, u32::MAX][seed as usize % 3],
                );
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    #[test]
    fn profile_load_v33_boundary() {
        // Already done; exit0 with null/wide next state and engine mutation;
        // exit1 all backend/race/allocation calls; exit2 and unknown modes.
        boundary(
            ee::s02::f_0018faf0__generated,
            profile_load_v33_adapter,
            0x0018_faf0,
            144,
            |c, seed| {
                c.bus
                    .write32(THIS + state::DONE, if seed % 12 == 0 { 9 } else { 0 });
                c.bus.write32(
                    THIS + state::EXIT_MODE,
                    [0, 1, 2, 3, u32::MAX][seed as usize % 5],
                );
                c.bus.write32(THIS + state::PREVIOUS_SELECTION, 0x8765_4321);
                if seed / 5 % 2 == 0 {
                    c.bus.write64(NEXT_ANSWER, 0);
                }
                if seed >= 80 {
                    c.bus.write32(UNWIND_AT, seed % 13);
                }
            },
        );
    }

    #[test]
    fn rider_bio_ctor_boundary() {
        // Byte sign extension, full this result, base callback changes engine,
        // truncating only the returned pad-mask byte, and both unwind sites.
        boundary(bio_old, bio_new, 0x0019_0858, 40, |c, seed| {
            c.g[A2][0] = [0, 1, 0x7f, 0x80, 0xff, 0x1234_5678_0000_0180][seed as usize % 6];
            if seed >= 24 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
        });
    }

    #[test]
    fn select_profile_ctor_2_boundary() {
        // Whole-register this return, zero engine argument, callback and unwind.
        boundary(
            select_ctor_old,
            select_ctor_new,
            0x001d_e1b8,
            16,
            |c, seed| {
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    #[test]
    fn select_profile_dtor_boundary() {
        // Table store precedes the base destructor; flags keep all 64 bits.
        boundary(
            ee::s04::f_001de1f0__generated,
            select_profile_dtor_adapter,
            0x001d_e1f0,
            20,
            |c, seed| {
                c.g[A1][0] = [0, 1, 3, 0x1234_5678_8000_0003][seed as usize % 4];
                if seed >= 16 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    #[test]
    fn profile_load_dtor_boundary() {
        // Same destructor-flag and table-before-call coverage for MemCardStateBase.
        boundary(
            ee::s04::f_001de218__generated,
            profile_load_dtor_adapter,
            0x001d_e218,
            20,
            |c, seed| {
                c.g[A1][0] = [0, 1, 3, 0xfedc_ba98_0000_0003][seed as usize % 4];
                if seed >= 16 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    #[test]
    fn select_profile_on_widget_action_boundary() {
        // Null row, all colour arms, owner slots4/5, null/wide answers, other
        // actions, high-word mismatches and engine reread after the owner call.
        // The real old colour setter is composed, not replaced by a no-op fake.
        boundary(
            ee::s02::f_0018eb40__generated,
            select_profile_on_widget_action_adapter,
            0x0018_eb40,
            96,
            |c, seed| {
                c.g[A1][0] = if seed % 9 == 0 {
                    0
                } else {
                    wide(OBJECTS, seed + 1)
                };
                c.g[A2][0] = [0, 1, 2, 5, 6, 7, 0x1234_5678_0000_0005][seed as usize % 7];
                if seed / 7 % 2 == 0 {
                    c.bus.write64(NEXT_ANSWER, 0);
                }
                if seed >= 70 {
                    c.bus.write32(UNWIND_AT, seed % 2);
                }
            },
        );
    }

    #[test]
    fn profile_load_ctor_boundary() {
        // Trailing clear-bit counts0..3, one/two pads, no match/first/second,
        // wide false matches, pad callback mutation, full flags/base argument
        // and full this return; every external failure frontier.
        boundary(
            profile_ctor_old,
            profile_ctor_new,
            0x0018_eca0,
            160,
            |c, seed| {
                let flags = [0u64, 1, 2, 4, 8, 0x8000_0000_0000_0080];
                c.g[A2][0] = [1, 2, 3, 0xffff_ffff_8000_0001][seed as usize % 4];
                c.g[A3][0] = flags[seed as usize % flags.len()];
                c.bus
                    .write8(RACE_OPTIONS + 0x49, if seed / 6 % 2 == 0 { 2 } else { 1 });
                let pad = [0, 1, 2, 3][seed as usize / 12 % 4];
                c.bus.write64(
                    PAD_ANSWER_0,
                    if seed / 48 % 2 == 0 {
                        pad
                    } else {
                        0x1234_0000_0000_0000 | pad
                    },
                );
                c.bus.write64(PAD_ANSWER_1, pad);
                if seed / 24 % 2 != 0 {
                    c.bus.write32(MUTATE, CHANGE_PAD);
                }
                if seed >= 112 {
                    c.bus.write32(UNWIND_AT, seed % 7);
                }
            },
        );
    }

    #[test]
    fn profile_load_init_boundary() {
        // Missing/present screen, all three titles and unmatched modes;
        // cached engine across hash, mode reread after SetupTitles, failures.
        boundary(
            ee::s02::f_0018edc8__generated,
            profile_load_init_adapter,
            0x0018_edc8,
            80,
            |c, seed| {
                c.bus.write32(
                    difftest::GAME_GP - PROFILE_MODE_GP,
                    [0, 1, 2, 3, u32::MAX][seed as usize % 5],
                );
                if seed / 5 % 2 == 0 {
                    c.bus.write64(SCREEN_ANSWER, 0);
                }
                c.bus.write32(MUTATE, MOVE_SCREEN | MOVE_ENGINE);
                if seed >= 50 {
                    c.bus.write32(UNWIND_AT, seed % 5);
                }
            },
        );
    }

    #[test]
    fn profile_load_render_boundary() {
        // Wide self forwarding and unwind.
        boundary(
            ee::s02::f_0018ee98__generated,
            profile_load_render_adapter,
            0x0018_ee98,
            12,
            |c, seed| {
                if seed >= 9 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    #[test]
    fn profile_load_v39_boundary() {
        // Mode chosen after first lookup; selection from a1 versus a2;
        // non-boolean/wide XOR, confirm retained across callbacks, store
        // before second virtual lookup and a changed table/this delta.
        boundary(
            ee::s02::f_0018f168__generated,
            profile_load_v39_adapter,
            0x0018_f168,
            96,
            |c, seed| {
                c.g[A1][0] = [0, 1, 0x1234_5678_0000_0001][seed as usize % 3];
                c.g[A2][0] = [1, 0, u64::MAX][seed as usize / 3 % 3];
                c.bus.write32(
                    difftest::GAME_GP - PROFILE_MODE_GP,
                    if seed / 9 % 2 == 0 { 2 } else { 1 },
                );
                c.bus.write32(
                    MUTATE,
                    MOVE_SCREEN | CHANGE_TABLE | if seed / 18 % 2 == 0 { CHANGE_MODE } else { 0 },
                );
                if seed >= 72 {
                    c.bus.write32(UNWIND_AT, seed % 6);
                }
            },
        );
    }

    #[test]
    fn profile_load_refresh_slots_boundary() {
        // Screen not ready, card absent, both ready -> state3/refresh.
        // Otherwise all six player-name hashes, text/static order, live
        // screen rereads, wide predicate answers and unwind points.
        boundary(
            ee::s02::f_0018f9d8__generated,
            profile_load_refresh_slots_adapter,
            0x0018_f9d8,
            96,
            |c, seed| {
                c.bus.write64(
                    READY_ANSWER,
                    [0, 1, 0x1234_0000_0000_0000][seed as usize % 3],
                );
                c.bus.write64(CARD_ANSWER, [0, 1][seed as usize / 3 % 2]);
                c.bus.write32(MUTATE, MOVE_SCREEN);
                if seed >= 60 {
                    c.bus.write32(UNWIND_AT, seed % 21);
                }
            },
        );
    }

    #[test]
    fn profile_load_shutdown_boundary() {
        // Clear follows (and must not happen on unwind from) base shutdown.
        boundary(
            ee::s02::f_0018fc70__generated,
            profile_load_shutdown_adapter,
            0x0018_fc70,
            16,
            |c, seed| {
                c.bus.write32(THIS + state::KEYBOARD, 0x8765_4321);
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    #[test]
    fn profile_load_begin_card_op_boundary() {
        // Disabled, existing status/error popup, new popup; true allocation
        // failure; status output aliasing the live popup words; two managers
        // and callback mutations; all seven ShowMessage arguments including
        // t0-t2, free/nonfree paths and every failure frontier.
        boundary(
            ee::s02::f_0018fc98__generated,
            profile_load_begin_card_op_adapter,
            0x0018_fc98,
            120,
            |c, seed| {
                c.bus.write32(
                    THIS + state::CONFIRM_ENABLED,
                    if seed % 6 == 0 { 0 } else { 1 },
                );
                c.bus.write32(
                    THIS + state::STATUS_POPUP,
                    if seed % 6 == 1 { 3 } else { 0 },
                );
                c.bus
                    .write32(THIS + state::ERROR_POPUP, if seed % 6 == 2 { 9 } else { 0 });
                c.bus.write64(
                    BUFFER_ANSWER,
                    match seed % 6 {
                        3 => 0,
                        4 => wide(THIS + 0x208, seed),
                        _ => wide(BUFFER, seed),
                    },
                );
                if seed / 6 % 2 != 0 {
                    c.bus.write32(MUTATE, CHANGE_POPUP);
                }
                if seed >= 78 {
                    c.bus.write32(UNWIND_AT, seed % 7);
                }
            },
        );
    }

    #[test]
    fn profile_load_setup_titles_boundary() {
        // All seven hides, six numeric labels and row ids, both button flags.
        // Compose the real old sprintf/ASCII/conversion/length/copy chain,
        // retaining all external callbacks, allocations and persistent text.
        boundary(
            ee::s02::f_001902c0__generated,
            profile_load_setup_titles_adapter,
            0x0019_02c0,
            128,
            |c, seed| {
                c.bus.write32(MUTATE, MOVE_SCREEN | CHANGE_TABLE);
                if seed >= 24 {
                    c.bus.write32(UNWIND_AT, seed - 24);
                }
            },
        );
    }

    #[test]
    fn profile_load_show_new_title_boundary() {
        // Both text ids, all visible flags, final field stores, changed
        // screen/table and every call frontier.
        boundary(
            ee::s02::f_00190540__generated,
            profile_load_show_new_title_adapter,
            0x0019_0540,
            54,
            |c, seed| {
                c.bus.write32(MUTATE, MOVE_SCREEN | CHANGE_TABLE);
                if seed >= 30 {
                    c.bus.write32(UNWIND_AT, seed % 16);
                }
            },
        );
    }

    #[test]
    fn profile_load_show_load_title_boundary() {
        // Four visible flags and post-callback manager/full-card stores;
        // screen mutation and every call frontier.
        boundary(
            ee::s02::f_00190670__generated,
            profile_load_show_load_title_adapter,
            0x0019_0670,
            42,
            |c, seed| {
                c.bus.write32(MUTATE, MOVE_SCREEN | CHANGE_TABLE);
                if seed >= 24 {
                    c.bus.write32(UNWIND_AT, seed % 13);
                }
            },
        );
    }

    #[test]
    fn profile_load_show_save_title_boundary() {
        // Four visible calls, exact final store order, table/screen mutation,
        // and every call frontier.
        boundary(
            ee::s02::f_00190768__generated,
            profile_load_show_save_title_adapter,
            0x0019_0768,
            42,
            |c, seed| {
                c.bus.write32(MUTATE, MOVE_SCREEN | CHANGE_TABLE);
                if seed >= 24 {
                    c.bus.write32(UNWIND_AT, seed % 12);
                }
            },
        );
    }

    #[test]
    fn profile_load_ctor_2_boundary() {
        // Both base arguments zero; table follows the call, full-width this
        // result and no table store after unwind.
        boundary(
            profile_ctor2_old,
            profile_ctor2_new,
            0x001d_e240,
            16,
            |c, seed| {
                if seed >= 12 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }
}
