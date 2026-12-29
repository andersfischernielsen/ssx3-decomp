//! Trophy/rewards rooms, relogin dispatch and memory-card callbacks.
//!
//! `TYPED` installs the typed bodies; entries in `OPEN_OWNED_INTERFACES` stay on the old body.
//! A bridge call only prepares the lanes the old body prepared; the orchestrator audits the
//! argument lanes of `BELibrary_GetInterface` and the virtual targets.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;
use ssx3_game_replay::replaycache_6::replay_write_save_block_value;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_ascii_units, ustr_sprintf_guest_format};

const VTABLE: u32 = 8;
const STATE_ID: u32 = 0x0c;
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
const PROFILE: u32 = 0x44;
const IMAGE: u32 = 0x48;
const INFO: u32 = 0x4c;
const CHARACTER: u32 = 0x50;
const PEAK: u32 = 0x54;
const KIND: u32 = 0x58;
const PENDING: u32 = 0x5c;
const TEXTURES: u32 = 0x60;
const REQUESTS: u32 = 0x74;
const SELECTION: u32 = 0x9c;
const REWARD_PLAYER: u32 = 0x15;
const REWARD_CHARACTER: u32 = 0x48;
const REWARD_CONTEXT: u32 = 0x4c;
const WIDGET_DATA: u32 = 0x18;
const WIDGET_NAME: u32 = 0x38;
const IMAGE_TEXTURE: u32 = 0x78;
const IMAGE_UNKNOWN: u32 = 0x7c;
const APP_MODULE: u32 = 0x7c;
const MODULE_BANKS: u32 = 0x1a70;
const GRAPHICS_VTABLE: u32 = 0x10d8;
const GRAPHICS_IMPORT_TEXTURE: u32 = 0x170;
const GRAPHICS_RELEASE_TEXTURE: u32 = 0x190;
const VISIBLE: u32 = 0x48;
const DISABLED: u32 = 0x40;
const CUSTOM_VTABLE: u32 = 4;
const PREVIOUS_STATE: u32 = 0x28;
const NEXT_STATE: u32 = 0x20;
const STATE_MANAGER: u32 = 0x18;

const APP_GLOBAL: u32 = 0x848;
const GRAPHICS_GLOBAL: u32 = 0x854;
const MEMCARD_GLOBAL: u32 = 0x10c8;
const REPLAY_LOADED_GLOBAL: u32 = 0x1738;
const LOBBY_GLOBAL: u32 = 0xc8;
const NET_OPTIONS: u32 = 0x0053_4b30;
const MEDALS: u32 = 0x0045_aad8;
const EVENT_NAMES: u32 = 0x0044_1600;
const EVENT_BOXES: u32 = 0x0044_1618;

const MC_CONTEXT: u32 = 0x98;
const MC_TITLE_FLAGS: u32 = 0x58;
const MC_ERROR: u32 = 0x1b4;
const MC_TYPE: u32 = 0x1bc;
const MC_CURSOR: u32 = 0x1d0;
const MC_BUFFER: u32 = 0x1d4;
const MC_LOAD_BE: u32 = 0x200;
const MC_BUFFER_STATE: u32 = 0x228;
const MANAGER_ACTIVE: u32 = 0x434;

const HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const STATE_CTOR: u32 = 0x0039_e2a0;
const STATE_DTOR: u32 = 0x0039_e390;
const STATE_UPDATE: u32 = 0x0039_e510;
const STATE_ACTIVATE: u32 = 0x0039_e4c0;
const SWITCH: u32 = 0x0039_f400;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_MANAGER: u32 = 0x0022_7f80;
const FREE: u32 = 0x0031_7e98;
const ALLOCATE: u32 = 0x0031_7d70;
const SET_TEXT: u32 = 0x003a_0c50;
const SET_TEXT_ID: u32 = 0x003a_1000;
const SHOW_IMAGE: u32 = 0x001d_47a0;
const SHOW_INFO: u32 = 0x001d_4890;
const SET_STAT: u32 = 0x001c_e9e0;
const QUERY_REWARD: u32 = 0x001c_ed90;
const EVENT_COUNT: u32 = 0x001c_e6f0;
const PEAK_INFO: u32 = 0x0015_6a90;
const TROPHY_INFO: u32 = 0x0015_6ae0;
const REQUEST_IMAGE: u32 = 0x0019_da10;
const RELEASE_IMAGE: u32 = 0x0019_dc20;
const IMAGE_READY: u32 = 0x0019_e238;
const IMAGE_DATA: u32 = 0x0019_e2b0;
const GET_AUDIO: u32 = 0x0028_b180;
const REPLAY_SIZE: u32 = 0x0014_e048;
const RELEASE_REPLAY: u32 = 0x0015_2728;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn global(c: &mut Cpu, base: u32, back: u32) -> u64 {
    c.lw(base.wrapping_sub(back))
}

// Only explicitly prepared lanes are written. Unprepared lanes remain bridge
// state, not opaque Rust locals or an assumed caller-saved kill.
fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (i, &argument) in arguments.iter().enumerate() {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, vtable_offset: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, vtable_offset));
    let delta = c.lh(field(table, slot)) as u32;
    let target = c.lw(field(table, slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta)), target)
}

fn visible(c: &mut Cpu, object: u64, enabled: bool) -> Flow {
    let (this, target) = virtual_target(c, object, VTABLE, VISIBLE);
    call(c, target, &[this, u64::from(enabled)])?;
    Ok(())
}

fn interface(c: &mut Cpu, kind: u64) -> Result<u64, Unwound> {
    let backend = call(c, GET_BE, &[])?;
    call(c, GET_INTERFACE, &[backend, kind])
}

fn initialize_screen(c: &mut Cpu, this: u64, name: u64) -> Flow {
    let engine = c.lw(field(this, ENGINE));
    let hash = call(c, HASH, &[name])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(())
}

pub fn trophy_init(c: &mut Cpu, this: u64) -> Flow {
    initialize_screen(c, this, 0x0046_76c8)
}

pub fn trophy_notify(event: u64) -> u32 {
    if matches!(event, 6 | 8 | 9) {
        0x100
    } else {
        0x101
    }
}

pub fn trophy_action(c: &mut Cpu, this: u64, widget: u64, event: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match event {
        1 => {
            let selected = c.lw(field(widget, WIDGET_DATA));
            c.sw(field(this, SELECTION), selected);
            let selected = c.lw(field(widget, WIDGET_DATA));
            call(c, SHOW_IMAGE, &[this, selected])?;
            let selected = c.lw(field(widget, WIDGET_DATA));
            call(c, SHOW_INFO, &[this, selected])?;
        }
        6 => {
            let image = c.lw(field(this, IMAGE));
            if image != 0 {
                visible(c, image, false)?;
            }
            let engine = c.lw(field(this, ENGINE));
            let custom = c.lw(field(engine, 0));
            let peak = c.lw(field(this, PEAK));
            let (adjusted, target) = virtual_target(c, custom, CUSTOM_VTABLE, PREVIOUS_STATE);
            let next = call(c, target, &[adjusted, this, peak, custom])?;
            if next != 0 {
                let engine = c.lw(field(this, ENGINE));
                call(c, SWITCH, &[sx(field(engine, STATE_MANAGER)), next])?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn trophy_update(c: &mut Cpu, this: u64) -> Flow {
    if (c.lw(field(this, PENDING)) as i64) > 0 {
        call(c, 0x001d_4a20, &[this])?;
    }
    call(c, STATE_UPDATE, &[this])?;
    Ok(())
}

pub fn trophy_show_info(c: &mut Cpu, this: u64, selection: u64) -> Flow {
    let info = c.lw(field(this, INFO));
    if info != 0 {
        visible(c, info, selection != 0)?;
        if selection != 0 {
            let kind = c.lw(field(this, KIND));
            let profile = c.lb(field(this, PROFILE));
            let character = c.lw(field(this, CHARACTER));
            let peak = c.lw(field(this, PEAK));
            let info = c.lw(field(this, INFO));
            call(
                c,
                SET_STAT,
                &[
                    info,
                    profile,
                    character,
                    peak,
                    kind,
                    sx((selection as u32).wrapping_sub(1)),
                ],
            )?;
        }
    }
    Ok(())
}

fn image_banks(c: &mut Cpu, globals: u32) -> u64 {
    let app = global(c, globals, APP_GLOBAL);
    let module = c.lw(field(app, APP_MODULE));
    sx(field(module, MODULE_BANKS))
}

pub fn trophy_release_images(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let banks = image_banks(c, globals);
    for i in 0..5 {
        let request = field(this, REQUESTS + 4 * i);
        let texture = c.lw(request.wrapping_sub(0x14));
        let graphics = global(c, globals, GRAPHICS_GLOBAL);
        if (texture as i64) >= 0 {
            let (adjusted, target) =
                virtual_target(c, graphics, GRAPHICS_VTABLE, GRAPHICS_RELEASE_TEXTURE);
            call(c, target, &[adjusted, texture, graphics])?;
        }
        let handle = c.lw(request);
        c.sw(request.wrapping_sub(0x14), u64::MAX);
        if (handle as i64) >= 0 {
            let character = c.lw(field(this, CHARACTER));
            call(c, RELEASE_IMAGE, &[banks, character, handle])?;
        }
        c.sw(request, u64::MAX);
    }
    Ok(())
}

pub fn rewards_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    profile: u64,
    context: u64,
) -> Result<u64, Unwound> {
    let profile = profile as i8 as i64 as u64;
    call(c, STATE_CTOR, &[this, engine])?;
    c.sw(field(this, STATE_ID), 0x2e);
    c.sw(field(this, VTABLE), 0x0046_95e8);
    c.sb(field(this, PROFILE), profile);
    let engine = c.lw(field(this, ENGINE));
    let custom = c.lw(field(engine, 0));
    let player = call(c, 0x001a_1cd0, &[custom, profile])?;
    c.sw(field(this, REWARD_CONTEXT), context);
    c.sb(field(this, REWARD_PLAYER), player);
    let players = interface(c, 1)?;
    let profile = c.lb(field(this, PROFILE));
    let character = call(c, 0x0014_7488, &[players, profile])?;
    c.sw(field(this, REWARD_CHARACTER), character);
    Ok(this)
}

pub fn rewards_init(c: &mut Cpu, this: u64) -> Flow {
    initialize_screen(c, this, 0x0046_7738)?;
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, 0x0028_f140, &[audio, 6])?;
    Ok(())
}

pub fn rewards_action(c: &mut Cpu, this: u64, widget: u64, event: u64) -> Flow {
    if widget != 0 && matches!(event, 5 | 6) {
        let engine = c.lw(field(this, ENGINE));
        let data = c.lw(field(widget, WIDGET_DATA));
        let custom = c.lw(field(engine, 0));
        let slot = if event == 5 {
            NEXT_STATE
        } else {
            PREVIOUS_STATE
        };
        let (adjusted, target) = virtual_target(c, custom, CUSTOM_VTABLE, slot);
        let next = call(c, target, &[adjusted, this, data, custom])?;
        if event == 5 || next != 0 {
            let engine = c.lw(field(this, ENGINE));
            call(c, SWITCH, &[sx(field(engine, STATE_MANAGER)), next])?;
        }
    }
    Ok(())
}

pub fn list_notify(event: u64) -> u32 {
    if matches!(event, 8 | 9) { 0x100 } else { 0x101 }
}

// SetCountText remains legacy: its sprintf/UIText chain needs one composed owned
// text boundary, not a private guest buffer or a fake output-pointer contract.

pub fn relogin_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call(c, 0x001b_ee30, &[this, engine])?;
    c.sw(field(this, STATE_ID), 0x34);
    c.sw(field(this, VTABLE), 0x0046_8050);
    Ok(this)
}

pub fn relogin_init(c: &mut Cpu, this: u64) -> Flow {
    initialize_screen(c, this, 0x0046_7778)
}

pub fn relogin_widget(c: &mut Cpu, widget: u64) -> Flow {
    let name = c.lw(field(widget, WIDGET_NAME));
    if call(c, HASH, &[0x0046_7790])? == name {
        let text = call(c, HASH, &[0x0046_1cc0])?;
        call(c, SET_TEXT_ID, &[widget, text])?;
    }
    Ok(())
}

pub fn relogin_child(c: &mut Cpu, this: u64, child: u64, event: u64) -> Result<u64, Unwound> {
    let target = if c.lw(field(child, WIDGET_DATA)) == 0x102 {
        0x001a_9668
    } else {
        0x001b_f6c0
    };
    call(c, target, &[this, child, event])
}

pub fn relogin_v33(c: &mut Cpu, this: u64, child: u64, event: u64) -> Flow {
    call(c, 0x001a_97b8, &[this, child, event])?;
    if !matches!(event, 0x0f | 0x14) {
        return Ok(());
    }
    let engine = c.lw(field(this, ENGINE));
    call(c, 0x0039_f698, &[sx(field(engine, STATE_MANAGER))])?;
    let engine = c.lw(field(this, ENGINE));
    let state = call(c, 0x0039_fa88, &[sx(field(engine, STATE_MANAGER))])?;
    let flags = c.lw(field(state, 0x1c));
    c.sw(field(state, 0x1c), flags | 0x80);
    let lobby = call(c, 0x0025_91b8, &[])?;
    call(c, 0x0026_36f0, &[lobby, 0])?;
    let allocation = call(c, ALLOCATE, &[0x91c, 0x0046_0bf0, 0, 0])?;
    let engine = c.lw(field(this, ENGINE));
    let state = call(c, 0x001b_3f78, &[allocation, engine])?;
    call(c, 0x001a_8a40, &[this, state])?;
    Ok(())
}

fn memcard_construct(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    mode: u64,
    context: u64,
) -> Result<u64, Unwound> {
    call(c, STATE_CTOR, &[this, engine])?;
    c.sw(field(this, MC_CONTEXT), context);
    c.sw(field(this, IMAGE), 0);
    c.sw(field(this, VTABLE), 0x0047_4e08);
    c.sw(field(this, INFO), 0);
    c.sw(field(this, PEAK), 0);
    let flags = c.lhu(0x004a_1390);
    c.sw(field(this, VTABLE), 0x0046_c980);
    c.sh(field(this, MC_TITLE_FLAGS), flags);
    call(c, 0x001d_5488, &[this, mode, 0x004a_0000])?;
    Ok(this)
}

pub fn memcard_ctor_context(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    mode: u64,
    context: u64,
) -> Result<u64, Unwound> {
    memcard_construct(c, this, engine, mode, context)
}

pub fn memcard_ctor(c: &mut Cpu, this: u64, engine: u64, mode: u64) -> Result<u64, Unwound> {
    memcard_construct(c, this, engine, mode, 0)
}

pub fn memcard_dtor(c: &mut Cpu, this: u64, flags: u64, globals: u32) -> Flow {
    c.sw(field(this, VTABLE), 0x0046_c980);
    c.sw(globals.wrapping_sub(MEMCARD_GLOBAL), 0);
    c.sw(field(this, VTABLE), 0x0047_4e08);
    call(c, STATE_DTOR, &[this, flags, this])?;
    Ok(())
}

pub fn memcard_shutdown(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let save = interface(c, 5)?;
    if c.lw(field(this, MC_TYPE)) == 1
        && c.lw(field(this, MC_BUFFER_STATE)) == 2
        && c.lw(field(this, MC_ERROR)) == 0
    {
        call(c, RELEASE_REPLAY, &[save])?;
        c.sw(field(this, MC_BUFFER), 0);
        c.sw(field(this, MC_CURSOR), 0);
        c.sw(field(this, MC_BUFFER_STATE), 0);
    }
    call(c, 0x0015_2700, &[save])?;
    let app = global(c, globals, APP_GLOBAL);
    let manager = call(c, GET_MANAGER, &[app])?;
    if c.lw(field(manager, MANAGER_ACTIVE)) != 0 {
        call(c, 0x0024_10a0, &[manager])?;
        call(c, 0x0023_d5e8, &[manager])?;
        call(c, 0x0023_c860, &[manager])?;
    }
    if c.lw(field(this, MC_BUFFER_STATE)) == 1 {
        let buffer = c.lw(field(this, MC_BUFFER));
        c.sw(field(this, MC_BUFFER_STATE), 0);
        if buffer != 0 {
            call(c, FREE, &[buffer])?;
        }
        c.sw(field(this, MC_BUFFER), 0);
        c.sw(field(this, MC_CURSOR), 0);
    }
    call(c, 0x0020_a430, &[this])?;
    Ok(())
}

// InstallCallbacks is `install_callbacks` below.

pub fn trophy_activate(c: &mut Cpu, this: u64) -> Flow {
    call(c, STATE_ACTIVATE, &[this])?;
    Ok(())
}

pub fn trophy_widget(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let name = c.lw(field(widget, WIDGET_NAME));
    if name == call(c, HASH, &[0x004a_1fe8])? {
        c.sw(field(this, IMAGE), widget);
        let selected = c.lw(field(this, SELECTION));
        call(c, SHOW_IMAGE, &[this, selected])?;
        return Ok(());
    }
    if name == call(c, HASH, &[0x004a_1ff0])? {
        c.sw(field(this, INFO), widget);
        return visible(c, widget, false);
    }
    if name == call(c, HASH, &[0x0046_6e60])? {
        let title = match c.lw(field(this, KIND)) {
            0 => Some(0x0046_7708),
            1 => Some(0x0046_7720),
            2 => Some(0x0046_76f0),
            3 => Some(0x0046_76d8),
            _ => None,
        };
        let title = if let Some(title) = title {
            call(c, HASH, &[title])?
        } else {
            0
        };
        call(c, SET_TEXT_ID, &[widget, title])?;
        return Ok(());
    }
    for i in 0..6u32 {
        let label = c.lw(EVENT_NAMES + 4 * i);
        if name == call(c, HASH, &[label])? {
            let peak = c.lw(field(this, PEAK));
            let kind = c.lw(field(this, KIND));
            let count = call(c, EVENT_COUNT, &[peak, kind])?;
            c.sw(field(widget, WIDGET_DATA), u64::from(i));
            if (count as i64) < i64::from(i) {
                visible(c, widget, false)?;
                let (adjusted, target) = virtual_target(c, widget, VTABLE, DISABLED);
                call(c, target, &[adjusted, 1])?;
            } else if i == 0 {
                let rewards = interface(c, 13)?;
                let peak = c.lw(field(this, PEAK));
                let kind = c.lw(field(this, KIND));
                let description = call(c, PEAK_INFO, &[rewards, peak, kind])?;
                let text = c.lw(description as u32);
                call(c, SET_TEXT, &[widget, text])?;
            } else {
                let peak = c.lw(field(this, PEAK));
                let kind = c.lw(field(this, KIND));
                call(c, 0x001c_e758, &[widget, peak, kind, sx(i - 1)])?;
            }
        } else {
            let box_name = c.lw(EVENT_BOXES + 4 * i);
            if name == call(c, HASH, &[box_name])? {
                let peak = c.lw(field(this, PEAK));
                let kind = c.lw(field(this, KIND));
                let count = call(c, EVENT_COUNT, &[peak, kind])?;
                if (count as i64) < i64::from(i) {
                    visible(c, widget, false)?;
                    let (adjusted, target) = virtual_target(c, widget, VTABLE, DISABLED);
                    call(c, target, &[adjusted, 1])?;
                }
            }
        }
    }
    Ok(())
}

pub fn trophy_show_image(c: &mut Cpu, this: u64, selection: u64) -> Flow {
    let mut texture = u64::MAX;
    if (selection as i64) >= 0 {
        if selection == 0 {
            let rewards = interface(c, 13)?;
            let profile = c.lb(field(this, PROFILE));
            let character = c.lw(field(this, CHARACTER));
            let peak = c.lw(field(this, PEAK));
            let kind = c.lw(field(this, KIND));
            if call(c, 0x0015_7bf0, &[rewards, profile, character, peak, kind])? != 0 {
                texture = c.lw(field(this, TEXTURES));
            }
        } else {
            let profile = c.lb(field(this, PROFILE));
            let character = c.lw(field(this, CHARACTER));
            let peak = c.lw(field(this, PEAK));
            let kind = c.lw(field(this, KIND));
            let medal = call(
                c,
                QUERY_REWARD,
                &[
                    profile,
                    character,
                    peak,
                    kind,
                    sx((selection as u32).wrapping_sub(1)),
                ],
            )?;
            if medal != u64::MAX {
                let offset = (medal as u32).wrapping_add(1).wrapping_mul(4);
                texture = c.lw(field(this, TEXTURES.wrapping_add(offset)));
            }
        }
    }
    let image = c.lw(field(this, IMAGE));
    let present = (texture as i64) >= 0;
    visible(c, image, present)?;
    if present {
        let image = c.lw(field(this, IMAGE));
        c.sw(field(image, IMAGE_TEXTURE), texture);
        c.sw(field(image, IMAGE_UNKNOWN), 0);
    }
    Ok(())
}

pub fn trophy_request_images(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let rewards = interface(c, 13)?;
    let peak = c.lw(field(this, PEAK));
    let kind = c.lw(field(this, KIND));
    let banks = image_banks(c, globals);
    let description = call(c, PEAK_INFO, &[rewards, peak, kind])?;
    let image = c.lw(field(description, 4));
    let character = c.lw(field(this, CHARACTER));
    let request = call(c, REQUEST_IMAGE, &[banks, character, image, 10, 1, 0])?;
    c.sw(field(this, REQUESTS), request);
    c.sw(field(this, PENDING), 1);
    for i in 0..4 {
        let kind = c.lw(field(this, KIND));
        let description = call(c, TROPHY_INFO, &[rewards, kind, i])?;
        let image = c.lw(field(description, 4));
        if image != 0 {
            let character = c.lw(field(this, CHARACTER));
            let request = call(c, REQUEST_IMAGE, &[banks, character, image, 10, 1, 0])?;
            c.sw(field(this, REQUESTS + (i as u32 + 1) * 4), request);
            let count = c.lw(field(this, PENDING));
            c.sw(field(this, PENDING), sx((count as u32).wrapping_add(1)));
        }
    }
    Ok(())
}

pub fn trophy_load_textures(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let banks = image_banks(c, globals);
    for i in 0..5 {
        let at = field(this, REQUESTS + 4 * i);
        let request = c.lw(at);
        if (request as i64) < 0 {
            continue;
        }
        let character = c.lw(field(this, CHARACTER));
        if call(c, IMAGE_READY, &[banks, character, request])? == 0 {
            continue;
        }
        let character = c.lw(field(this, CHARACTER));
        let request = c.lw(at);
        let image = call(c, IMAGE_DATA, &[banks, character, request])?;
        let graphics = global(c, globals, GRAPHICS_GLOBAL);
        let offset = c.lw(field(image, 0x14));
        let data = sx((image as u32).wrapping_add(offset as u32));
        let (adjusted, target) =
            virtual_target(c, graphics, GRAPHICS_VTABLE, GRAPHICS_IMPORT_TEXTURE);
        let texture = call(c, target, &[adjusted, data, 0x004a_1ff8, 0, 1, u64::MAX])?;
        c.sw(at.wrapping_sub(0x14), texture);
        let request = c.lw(at);
        let character = c.lw(field(this, CHARACTER));
        call(c, RELEASE_IMAGE, &[banks, character, request])?;
        c.sw(at, u64::MAX);
        let count = c.lw(field(this, PENDING));
        let selection = c.lw(field(this, SELECTION));
        c.sw(field(this, PENDING), sx((count as u32).wrapping_sub(1)));
        call(c, SHOW_IMAGE, &[this, selection])?;
    }
    Ok(())
}

pub fn rewards_widget(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let name = c.lw(field(widget, WIDGET_NAME));
    for (label, kind) in [
        (0x004a_2000, 5),
        (0x004a_2008, 6),
        (0x004a_2010, 3),
        (0x004a_2018, 7),
        (0x0046_7748, 4),
        (0x0046_7758, 8),
    ] {
        if name == call(c, HASH, &[label])? {
            c.sw(field(widget, WIDGET_DATA), kind);
            return Ok(());
        }
    }
    for (label, kind) in [
        (0x0046_74a8, 5),
        (0x0046_74b8, 3),
        (0x0046_74c8, 7),
        (0x0046_74d8, 4),
        (0x0046_74e8, 8),
        (0x0046_7768, 6),
    ] {
        if name == call(c, HASH, &[label])? {
            call(c, 0x001d_4f90, &[this, kind, widget])?;
            return Ok(());
        }
    }
    Ok(())
}

pub fn relogin_v31(
    c: &mut Cpu,
    this: u64,
    event: u64,
    payload: u64,
    globals: u32,
) -> Result<u64, Unwound> {
    match event {
        0xc9 => {
            let lobby = global(c, globals, LOBBY_GLOBAL);
            call(c, 0x0025_c610, &[lobby])?;
        }
        0xd4 => {
            let lobby = global(c, globals, LOBBY_GLOBAL);
            let context = c.lw(field(lobby, 0x80));
            call(c, 0x0025_cd50, &[lobby, context])?;
        }
        0x101 => {
            let memory = call(c, ALLOCATE, &[0x6d0, 0x0045_ff28, 0, 0])?;
            let engine = c.lw(field(this, ENGINE));
            let state = call(c, 0x001b_fbb8, &[memory, engine])?;
            call(c, 0x001a_8a40, &[this, state])?;
        }
        0x111 => {
            let app = global(c, globals, APP_GLOBAL);
            let backend = c.lw(field(app, 0x78));
            call(c, GET_INTERFACE, &[backend, 7])?;
            let lobby = global(c, globals, LOBBY_GLOBAL);
            let teams = c.lw(NET_OPTIONS + 8);
            let rules = c.lw(NET_OPTIONS + 4);
            call(
                c,
                0x0025_fd50,
                &[
                    lobby,
                    rules,
                    u64::from(teams == 0),
                    u64::from(teams != 0),
                    u64::from(NET_OPTIONS + 0x330),
                    u64::from(NET_OPTIONS + 0x3dc),
                ],
            )?;
        }
        _ => return call(c, 0x001b_f228, &[this, event, payload]),
    }
    Ok(0)
}

pub fn memcard_read_chunk(c: &mut Cpu, size: u64, globals: u32) -> Result<u32, Unwound> {
    let instance = global(c, globals, MEMCARD_GLOBAL);
    if c.lw(field(instance, MC_TYPE)) != 1 {
        return Ok(1);
    }
    if c.lw(field(instance, MC_LOAD_BE)) != 0 {
        c.sw(field(instance, MC_LOAD_BE), 0);
        let buffer = c.lw(field(instance, MC_CURSOR));
        let backend = call(c, GET_BE, &[])?;
        let bytes = call(c, REPLAY_SIZE, &[backend])?;
        let cursor = c.lw(field(instance, MC_CURSOR));
        let crc = call(
            c,
            0x003e_62d0,
            &[cursor, sx((bytes as u32).wrapping_sub(4)), 0xfbea],
        )?;
        let backend = call(c, GET_BE, &[])?;
        let bytes = call(c, REPLAY_SIZE, &[backend])?;
        let instance = global(c, globals, MEMCARD_GLOBAL);
        let cursor = c.lw(field(instance, MC_CURSOR));
        let tail = sx((cursor as u32).wrapping_add((bytes as u32).wrapping_sub(4)));
        c.sw(field(instance, MC_CURSOR), tail);
        // The trailer may be unaligned: byte loads preserve lwl/lwr's grouping.
        let stored = u32::from_le_bytes(std::array::from_fn(|i| {
            c.lbu((tail as u32).wrapping_add(i as u32)) as u8
        }));
        let cursor = c.lw(field(instance, MC_CURSOR));
        c.sw(
            field(instance, MC_CURSOR),
            sx((cursor as u32).wrapping_add(4)),
        );
        if crc != sx(stored) {
            let save = interface(c, 5)?;
            call(c, RELEASE_REPLAY, &[save])?;
            let instance = global(c, globals, MEMCARD_GLOBAL);
            c.sw(field(instance, MC_BUFFER_STATE), 0);
            c.sw(field(instance, MC_BUFFER), 0);
            c.sw(field(instance, MC_CURSOR), 0);
            return Ok(0);
        }
        c.sw(globals.wrapping_sub(REPLAY_LOADED_GLOBAL), 1);
        let backend = call(c, GET_BE, &[])?;
        call(c, 0x0014_e0c0, &[backend, buffer])?;
    }
    if (size as i64) > 0 {
        let count = if (size as i64) < 0x4001 { size } else { 0x4000 };
        let app = global(c, globals, APP_GLOBAL);
        let manager = call(c, GET_MANAGER, &[app])?;
        let instance = global(c, globals, MEMCARD_GLOBAL);
        let cursor = c.lw(field(instance, MC_CURSOR));
        call(c, 0x0024_1200, &[manager, cursor, count])?;
        let instance = global(c, globals, MEMCARD_GLOBAL);
        let cursor = c.lw(field(instance, MC_CURSOR));
        c.sw(
            field(instance, MC_CURSOR),
            sx((cursor as u32).wrapping_add(count as u32)),
        );
    }
    Ok(1)
}

// SetEventName, WriteSaveData, WriteReplaySaveBlock and SetEventStatText are typed below.

pub fn trophy_query_reward(
    c: &mut Cpu,
    profile: u64,
    character: u64,
    peak: u64,
    kind: u64,
    challenge: u64,
) -> Result<u64, Unwound> {
    let rewards = interface(c, 13)?;
    match kind {
        2 => call(
            c,
            if challenge == 0 {
                0x0015_89b0
            } else {
                0x0015_8a50
            },
            &[rewards, profile, character, peak],
        ),
        3 => call(c, 0x0015_8af0, &[rewards, profile, character, peak]),
        _ => {
            let offset = (peak as u32)
                .wrapping_mul(40)
                .wrapping_add((kind as u32).wrapping_mul(10))
                .wrapping_add((challenge as u32).wrapping_mul(2));
            let entry = MEDALS.wrapping_add(offset);
            let event = c.lb(entry);
            let track = c.lb(entry.wrapping_add(1));
            call(c, 0x0015_8910, &[rewards, profile, character, event, track])
        }
    }
}

// ---------------------------------------------------------------------------------------------
// MemCardStateBase_InstallCallbacks and cFEStateTrophyRoom_SetEventStatText (n37, list D).

const MC_CALLBACK_MANAGER_MODE: u32 = 0xb4;
const MC_SAVE_NAME: u32 = 0x11c;
const MC_FIELD_19C: u32 = 0x19c;
const MC_FIELD_1C0: u32 = 0x1c0;
const MC_FIELD_214: u32 = 0x214;
const MC_FIELD_9C: u32 = 0x9c;
/// `D_004A14C8`: `"%s-%s*"`, the save-name format (an ASCII string).
const SAVE_NAME_FORMAT: u32 = 0x004a_14c8;
/// `"BASLUS-20772"`: what `MCManager_GetProductCode` widens.
const PRODUCT_CODE: u32 = 0x0047_c3a8;
/// `"REP"`, `"GAM"`, `"SET"`: what `MCManager_GetSaveTypeTag` widens for mode 0, 1, 2.
const SAVE_TAG_NEW: u32 = 0x004a_2ca8;
const SAVE_TAG_CURRENT: u32 = 0x004a_2cb0;
const SAVE_TAG_OTHER: u32 = 0x004a_2cb8;
const MANAGER_REGISTER_CALLBACKS: u32 = 0x0023_d5a8;
const MANAGER_SET_SIZE_A: u32 = 0x0023_cc58;
const MANAGER_SET_SIZE_B: u32 = 0x0023_caa0;
const MANAGER_SET_KIND: u32 = 0x0023_c8f0;
const SYSTEM_SAVE_SIZE: u32 = 0x0015_2948;
const PROFILE_SAVE_SIZE: u32 = 0x0015_2ba8;

/// The callback table the old body writes into the card manager (`app`, offset, function), in its
/// store order.
const MC_CALLBACKS: [(u32, u32); 40] = [
    (0x68, 0x001d_dd48),
    (0x74, 0x001d_dd78),
    (0x84, 0x001d_ddb8),
    (0x44, 0x001d_68e8),
    (0x08, 0x001d_5f38),
    (0x40, 0x001d_7010),
    (0x70, 0x001d_dd68),
    (0x1c, 0x001d_5c28),
    (0x78, 0x001d_dd38),
    (0x88, 0x001d_dda8),
    (0x48, 0x001d_7318),
    (0x50, 0x001d_7420),
    (0x4c, 0x001d_7548),
    (0x54, 0x001d_7688),
    (0x00, 0x001d_59a0),
    (0x18, 0x001d_5df0),
    (0x38, 0x001d_72a8),
    (0x20, 0x001d_5f40),
    (0x28, 0x001d_67c8),
    (0x24, 0x001d_6ad0),
    (0x64, 0x001d_dd28),
    (0x6c, 0x001d_dd58),
    (0x3c, 0x001d_6d88),
    (0x04, 0x001d_5d78),
    (0x7c, 0x001d_dd88),
    (0x58, 0x001d_77e8),
    (0x80, 0x001d_dd98),
    (0x10, 0x001d_6c28),
    (0x0c, 0x001d_66b0),
    (0x60, 0x001d_7998),
    (0x30, 0x001d_7ed0),
    (0x34, 0x001d_8020),
    (0x8c, 0x001d_7190),
    (0x90, 0x001d_8160),
    (0xa0, 0x001d_7c68),
    (0x94, 0x001d_83a8),
    (0x98, 0x001d_8358),
    (0x9c, 0x001d_8240),
    (0x5c, 0x001d_7b18),
    (0xa8, 0x001d_7d70),
];

/// The words of the card state the old body clears, in its store order (after `+0x19c = 0x19`,
/// `+0x1a8 = 0` and `+0x1bc = mode`).
const MC_CLEARED: [u32; 31] = [
    0x1ac, 0x1b0, 0x1b4, 0x1b8, 0x1c4, 0x1cc, 0x1d8, 0x1dc, 0x1e0, 0x1e4, 0x1e8, 0x1ec, 0x1f0,
    0x1f4, 0x1f8, 0x1fc, 0x200, 0x204, 0x208, 0x20c, 0x210, 0x218, 0x21c, 0x1a0, 0x1a4, 0x220,
    0x224, 0x228, 0x1d4, 0x1d0, 0x1c8,
];

/// The bytes of the guest C string at `at`, up to its NUL.
fn ascii_at(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let byte = c.lbu(at.wrapping_add(out.len() as u32)) as u8;
        if byte == 0 || out.len() >= 0x400 {
            return out;
        }
        out.push(byte);
    }
}

/// `MemCardStateBase_InstallCallbacks(this, mode)` (0x1d5488): make `this` the memory-card
/// state (`gp - 0x10c8`), register the 40 card callbacks in the card manager, clear the state's
/// words, size the card manager's save for `mode` (2: system save, 1: replay, else profile),
/// and write the save name `"<product code>-<save type tag>*"` into `this + 0x11c`.
///
/// The name is a Rust value: `MCManager_GetSaveTypeTag` (0x241d40) and `MCManager_GetProductCode`
/// (0x241aa0) widen constant ASCII text into the old stack buffers, and `UStr_Sprintf` formats
/// them. A save-type mode outside 0..=2 leaves the old tag buffer uninitialised: halt.
pub fn install_callbacks(c: &mut Cpu, this: u64, mode: u64, globals: u32) -> Flow {
    let app = global(c, globals, APP_GLOBAL);
    c.sw(globals.wrapping_sub(MEMCARD_GLOBAL), this);
    c.sw(field(this, MC_FIELD_1C0), 0);
    c.sw(field(this, MC_FIELD_214), 0);
    let manager = call(c, GET_MANAGER, &[app])?;
    for (offset, function) in MC_CALLBACKS {
        c.sw(field(manager, offset), u64::from(function));
    }
    c.sw(field(this, MC_FIELD_19C), 0x19);
    c.sw(field(this, 0x1a8), 0);
    c.sw(field(this, MC_TYPE), mode);
    for offset in MC_CLEARED {
        c.sw(field(this, offset), 0);
    }
    c.sh(field(this, MC_FIELD_9C), 0);
    call(c, MANAGER_REGISTER_CALLBACKS, &[manager])?;
    interface(c, 5)?;
    match c.lw(field(this, MC_TYPE)) as u32 {
        2 => {
            let size = call(c, SYSTEM_SAVE_SIZE, &[])?;
            call(c, MANAGER_SET_SIZE_A, &[manager, size])?;
            call(c, MANAGER_SET_SIZE_B, &[manager, size])?;
            call(c, MANAGER_SET_KIND, &[manager, 2])?;
        }
        1 => {
            call(c, MANAGER_SET_SIZE_A, &[manager, 0x80000])?;
            call(c, MANAGER_SET_SIZE_B, &[manager, 0x80000])?;
            call(c, MANAGER_SET_KIND, &[manager, 0])?;
        }
        _ => {
            let size = call(c, PROFILE_SAVE_SIZE, &[])?;
            call(c, MANAGER_SET_SIZE_A, &[manager, size])?;
            call(c, MANAGER_SET_SIZE_B, &[manager, size])?;
            call(c, MANAGER_SET_KIND, &[manager, 1])?;
        }
    }
    let tag = match c.lw(field(manager, MC_CALLBACK_MANAGER_MODE)) as u32 as i32 {
        0 => SAVE_TAG_NEW,
        1 => SAVE_TAG_CURRENT,
        2 => SAVE_TAG_OTHER,
        _ => {
            c.fatal(
                0x001d_5488,
                "MemCardStateBase_InstallCallbacks: no save type tag for the manager's mode",
            );
            return Ok(());
        }
    };
    let tag = ascii_at(c, tag);
    let product = ascii_at(c, PRODUCT_CODE);
    let format = ascii_at(c, SAVE_NAME_FORMAT);
    let tag = crate::ui_runtime_support::ui_ascii_to_wide_bytes(&tag);
    let product = crate::ui_runtime_support::ui_ascii_to_wide_bytes(&product);
    let name = ustr_sprintf_ascii_units(
        &format,
        &[
            WArg::Wide(Some(product.as_slice())),
            WArg::Wide(Some(tag.as_slice())),
        ],
    );
    let destination = field(this, MC_SAVE_NAME);
    for (k, &unit) in name.iter().enumerate() {
        c.sh(destination.wrapping_add(2 * k as u32), u64::from(unit));
    }
    c.sh(destination.wrapping_add(2 * name.len() as u32), 0);
    Ok(())
}

const STAT_ECONOMY_MONEY: u32 = 0x0015_09c0;
const STAT_DOLLAR_STRING: u32 = 0x0019_8af0;
const STAT_TOTAL_COLLECT: u32 = 0x0015_3390;
const STAT_CURRENT_COLLECT: u32 = 0x0015_3688;
const STAT_MISSION_COUNT: u32 = 0x0015_4368;
const STAT_MISSIONS_DONE: u32 = 0x0015_44d0;
const STAT_TRACK_HIGH_SCORE: u32 = 0x0015_8960;
const STAT_NAME_EARNED: u32 = 0x0046_6ce0;
const STAT_NAME_COLLECT: u32 = 0x0046_6cf8;
const STAT_NAME_CHALLENGES: u32 = 0x0046_6d10;
const STAT_TIME_FORMAT: u32 = 0x0046_6d28;
const STAT_NAME_TIME: u32 = 0x0046_6d38;
const STAT_NAME_SCORE: u32 = 0x0046_6d50;
/// `D_004A1EE0`: `"%S"`.
const STAT_STRING_FORMAT: u32 = 0x004a_1ee0;
const APP_LOCALE: u32 = 0x8c;
const LOCALE_TABLE: u32 = 4;
const LOCALE_STRING_SLOT: u32 = 0x20;

/// The localised string `name` (`Loc(name)`): `StrHash(name)`, then the locale's string slot
/// (the receiver is adjusted before the hash, the slot's function is read after it).
fn localised(c: &mut Cpu, globals: u32, name: u32) -> Result<u64, Unwound> {
    let app = global(c, globals, APP_GLOBAL);
    let locale = c.lw(field(app, APP_LOCALE));
    let table = c.lw(field(locale, LOCALE_TABLE));
    let delta = c.lh(field(table, LOCALE_STRING_SLOT));
    let receiver = sx((locale as u32).wrapping_add(delta as u32));
    let hash = call(c, HASH, &[u64::from(name)])?;
    let target = c.lw(field(table, LOCALE_STRING_SLOT + 4)) as u32;
    call(c, target, &[receiver, hash])
}

/// `cFEStateTrophyRoom_SetEventStatText(text, profile, character, peak, kind, index)` (0x1ce9e0):
/// set the text widget `text` to one event statistic, the localised line formatted with it.
/// Kind 3: money earned (`%s` of the price string); kind 2: collectables (index 0) or missions
/// completed (index != 0), `current` and `total`; kind 0: best time (`%S` of `mm:ss`); kind 1:
/// best score. Any other kind only asks for the reward interface. A missing localised line
/// leaves the widget alone.
///
/// The old private stack buffers (the formatted number, the line) are Rust values. The
/// formatted time and the price are not the registers the old `UStr_Sprintf` read: they are
/// handed over as `%S` (kind 0, an ASCII `sprintf` result) and `%s` (kind 3, a wide result), the
/// way the localised lines use them; a line that reads them the other way halts with the
/// formatter's message. A result that would overrun the old 0xd0-byte line buffer is not
/// reproduced.
#[allow(clippy::too_many_arguments)]
pub fn set_event_stat_text(
    c: &mut Cpu,
    text: u64,
    profile: u64,
    character: u64,
    peak: u64,
    kind: u64,
    index: u64,
    globals: u32,
) -> Flow {
    let rewards = interface(c, 13)?;
    let line: Vec<u16> = match kind {
        3 => {
            let economy = interface(c, 11)?;
            let money = call(c, STAT_ECONOMY_MONEY, &[economy, profile, character])?;
            let format = localised(c, globals, STAT_NAME_EARNED)?;
            let price = call(c, STAT_DOLLAR_STRING, &[money])? as u32;
            let price = (price != 0).then(|| ascii_at(c, price));
            let string_format = ascii_at(c, STAT_STRING_FORMAT);
            let amount = ustr_sprintf_ascii_units(&string_format, &[WArg::Ascii(price.as_deref())]);
            if format == 0 {
                return Ok(());
            }
            ustr_sprintf_guest_format(c, format as u32, &[WArg::Wide(Some(amount.as_slice()))])
        }
        2 => {
            let missions = interface(c, 10)?;
            let (current, total, name) = if index == 0 {
                let total = call(c, STAT_TOTAL_COLLECT, &[missions, peak])?;
                let current = call(
                    c,
                    STAT_CURRENT_COLLECT,
                    &[missions, profile, character, peak],
                )?;
                (current, total, STAT_NAME_COLLECT)
            } else {
                let total = call(c, STAT_MISSION_COUNT, &[missions, peak])?;
                let current = call(c, STAT_MISSIONS_DONE, &[missions, profile, character, peak])?;
                (current, total, STAT_NAME_CHALLENGES)
            };
            let format = localised(c, globals, name)?;
            if format == 0 {
                return Ok(());
            }
            ustr_sprintf_guest_format(
                c,
                format as u32,
                &[WArg::Int(current as u32), WArg::Int(total as u32)],
            )
        }
        0 | 1 => {
            let entry = MEDALS
                .wrapping_add((peak as u32).wrapping_mul(40))
                .wrapping_add((kind as u32).wrapping_mul(10))
                .wrapping_add((index as u32) << 1);
            let medal = c.lb(entry);
            let track = c.lb(entry.wrapping_add(1));
            let score = call(
                c,
                STAT_TRACK_HIGH_SCORE,
                &[rewards, profile, character, medal, track],
            )?;
            if kind == 1 {
                let format = localised(c, globals, STAT_NAME_SCORE)?;
                if format == 0 {
                    return Ok(());
                }
                ustr_sprintf_guest_format(c, format as u32, &[WArg::Int(score as u32)])
            } else {
                let time = score as u32;
                let to_double =
                    |value: u32| Arg::Double(f64::from(FpuF32::from_i32(value as i32).to_f32()));
                let clock = sprintf_guest_format(
                    c,
                    STAT_TIME_FORMAT,
                    &[to_double(time / 60), to_double(time % 60)],
                );
                let format = localised(c, globals, STAT_NAME_TIME)?;
                if format == 0 {
                    return Ok(());
                }
                ustr_sprintf_guest_format(c, format as u32, &[WArg::Ascii(Some(clock.as_slice()))])
            }
        }
        _ => return Ok(()),
    };
    crate::ui_runtime_support::ui_text_set_wide_string(c, text, &line)
}

// ---------------------------------------------------------------------------------------------
// cFEStateTrophyRoom_SetEventName, MemCardUI_WriteSaveData, MemCardUI_WriteReplaySaveBlock (n47).

/// Localised-name keys (`.rodata` strings) of the trophy-room line captions.
const NAME_EARNINGS: u32 = 0x0046_6bb8;
const NAME_COLLECTIBLES: u32 = 0x0046_6bd0;
const NAME_BIG_CHALLENGES: u32 = 0x0046_6be8;
/// `"<Peak> %s"` ASCII formats of the rival-time caption, by peak.
const NAME_RIVAL_TIME_FORMATS: [u32; 3] = [0x0046_6c00, 0x0046_6c10, 0x0046_6c20];
const NAME_RACE_CAPS: u32 = 0x0046_6c30;
/// The rival-points captions (ASCII, set as they are), by peak.
const NAME_RIVAL_JAMS: [u32; 3] = [0x0046_6c40, 0x0046_6c50, 0x0046_6c60];
/// The localised event names of the medal types 6 to 11 (`StrHash` keys).
const NAME_EVENTS: [u32; 6] = [
    0x0046_6c70,
    0x0046_6c80,
    0x0046_6c90,
    0x0046_6ca8,
    0x0046_6cb8,
    0x0046_6cc8,
];
const TRACK_NAME: u32 = 0x0014_4c60;

/// The text widget `text` shows the localised string `StrHash(key)` names.
fn set_text_by_key(c: &mut Cpu, text: u64, key: u32) -> Flow {
    let hash = call(c, HASH, &[u64::from(key)])?;
    call(c, SET_TEXT_ID, &[text, hash])?;
    Ok(())
}

/// The units of the guest wide string at `at`, up to its NUL.
fn wide_at(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut out = Vec::new();
    loop {
        let unit = c.lhu(at.wrapping_add(2 * out.len() as u32)) as u16;
        if unit == 0 || out.len() >= 0x400 {
            return out;
        }
        out.push(unit);
    }
}

/// `cFEStateTrophyRoom_SetEventName(text, peak, kind, index)` (0x1ce758): the caption of one
/// trophy-room line. Kind 3 is the localised "earnings", kind 2 "collectibles" (index 0) or
/// "big challenges"; any other kind looks the medal entry `peak * 40 + kind * 10 + index * 2`
/// up in the medals table (type, track): type 4 the rival-time caption (the peak's `"<Peak> %s"`
/// format filled with the localised "race" text, set as UTF-16), type 5 the peak's ASCII jam
/// caption, types 6 to 11 a localised event name, anything else the track's location name.
///
/// The formatted caption is a Rust value. A peak outside 0..=2 with a type-4 entry leaves the
/// old format buffer uninitialised: halt.
pub fn set_event_name(
    c: &mut Cpu,
    text: u64,
    peak: u64,
    kind: u64,
    index: u64,
    globals: u32,
) -> Flow {
    if kind == 3 {
        return set_text_by_key(c, text, NAME_EARNINGS);
    }
    if kind == 2 {
        let key = if index == 0 {
            NAME_COLLECTIBLES
        } else {
            NAME_BIG_CHALLENGES
        };
        return set_text_by_key(c, text, key);
    }
    let rewards = interface(c, 0)?;
    let entry = MEDALS
        .wrapping_add((peak as u32).wrapping_mul(40))
        .wrapping_add((kind as u32).wrapping_mul(10))
        .wrapping_add((index as u32) << 1);
    let medal = c.lb(entry) as i64;
    let track = c.lb(entry.wrapping_add(1));
    match medal {
        4 => {
            let Some(&format) = NAME_RIVAL_TIME_FORMATS
                .get(peak as usize)
                .filter(|_| peak < 3)
            else {
                c.fatal(
                    0x001c_e758,
                    "cFEStateTrophyRoom_SetEventName: no rival-time format for the peak",
                );
                return Ok(());
            };
            let format = ascii_at(c, format);
            let race = localised(c, globals, NAME_RACE_CAPS)? as u32;
            let race = (race != 0).then(|| wide_at(c, race));
            let line = ustr_sprintf_ascii_units(&format, &[WArg::Wide(race.as_deref())]);
            crate::ui_runtime_support::ui_text_set_wide_string(c, text, &line)
        }
        5 => {
            if let Some(&caption) = NAME_RIVAL_JAMS.get(peak as usize).filter(|_| peak < 3) {
                call(c, SET_TEXT, &[text, u64::from(caption)])?;
            }
            Ok(())
        }
        6..=11 => set_text_by_key(c, text, NAME_EVENTS[(medal - 6) as usize]),
        _ => {
            let name = call(c, TRACK_NAME, &[rewards, track])?;
            call(c, SET_TEXT, &[text, name])?;
            Ok(())
        }
    }
}

const ALLOCATE_TAGGED: u32 = 0x0031_7e30;
const SETTINGS_WRITE_START: u32 = 0x0024_12a0;
const WRITE_FILE: u32 = 0x0024_1000;
const WRITE_CHUNK: u32 = 0x0024_1138;
const REPLAY_BEGIN_SAVE: u32 = 0x0027_0e68;
const REPLAY_DATA_SIZE: u32 = 0x0014_e048;
const REPLAY_WRITE_DATA: u32 = 0x0014_e050;
const ALLOC_READ_BUFFER: u32 = 0x001d_9948;
const BUILD_PROFILE_SAVE: u32 = 0x0015_2950;
const PROFILE_SAVE_SIZE_OF: u32 = 0x0015_2ba8;
/// `"%s%s%04d"`: product code, save type tag, file number.
const SAVE_TITLE_FORMAT: u32 = 0x0046_77a8;
/// `"Temp String"`, the allocation tag of the popup's message buffer.
const TEMP_STRING: u32 = 0x0045_e2a0;
const GAME_REPLAY_HOLDER: u32 = 0x84;
const MC_REPLAY_ALLOC: u32 = 0x1c8;
const MC_PLAYER: u32 = 0x1cc;
const MC_SAVE_BUFFER: u32 = 0x1d4;
const MC_AUTOSAVE: u32 = 0x208;
const MC_STATUS_POPUP: u32 = 0x210;
const MC_POPUP_TYPE: u32 = 0x19c;
const MANAGER_FILE_CURSOR: u32 = 0xf8;
const POPUP_SLOT: u32 = 0x120;
const MESSAGE_BYTES: u32 = 0x640;

/// The save file's title: `"<product code><save type tag><file number + 1>"`, an owned value
/// (the old body widened the pieces into stack buffers for `UStr_Sprintf`).
fn save_title(c: &mut Cpu, manager: u64, tag_mode: u32) -> Vec<u16> {
    let tag = crate::festatesmisc_7::save_type_tag_value(c, tag_mode).unwrap_or_default();
    let format = ascii_at(c, SAVE_TITLE_FORMAT);
    let product = crate::festatesmisc_7::product_code_value(c);
    let number = (c.lw(field(manager, MANAGER_FILE_CURSOR)) as u32).wrapping_add(1);
    ustr_sprintf_ascii_units(
        &format,
        &[
            WArg::Wide(Some(product.as_slice())),
            WArg::Wide(Some(tag.as_slice())),
            WArg::Int(number),
        ],
    )
}

/// Store `units` and a NUL at `at`.
fn store_wide(c: &mut Cpu, at: u32, units: &[u16]) {
    for (k, &unit) in units.iter().enumerate() {
        c.sh(at.wrapping_add(2 * k as u32), u64::from(unit));
    }
    c.sh(at.wrapping_add(2 * units.len() as u32), 0);
}

/// `MCManager_WriteSaveByNameW(manager, title, data, size)` with the title lent for the call
/// (the callee reads it while it runs).
fn write_file(c: &mut Cpu, manager: u64, title: &[u16], data: u64, size: u64) -> Flow {
    let bytes = (2 * (title.len() as u32 + 1)).max(0x100);
    ssx3_game_base::scratch::lend(c, bytes, |c, buffer| {
        store_wide(c, buffer, title);
        call(c, WRITE_FILE, &[manager, u64::from(buffer), data, size])?;
        Ok(())
    })
}

/// `MemCardUI_WriteSaveData()` (0x1d59a0): start the save of the current card operation, then
/// raise the "saving" popup unless one is up or autosave is on. Type 2 starts the settings write;
/// type 1 begins the replay save, sizes and fills the card state's read buffer and writes it
/// under the title; any other type writes the player's profile under the title. The popup is
/// state 0x16 with the manager's status line in a heap message buffer, lent to the card state's
/// popup slot (a virtual call: a real boundary), freed afterwards.
pub fn write_save_data(c: &mut Cpu, globals: u32) -> Flow {
    let app = global(c, globals, APP_GLOBAL);
    let manager = call(c, GET_MANAGER, &[app])?;
    let instance = global(c, globals, MEMCARD_GLOBAL);
    match c.lw(field(instance, MC_TYPE)) {
        2 => {
            call(c, SETTINGS_WRITE_START, &[manager])?;
        }
        1 => {
            let app = global(c, globals, APP_GLOBAL);
            let holder = c.lw(field(app, GAME_REPLAY_HOLDER));
            // The game module is typed state: its block can be stale.
            let replay = sx(c.read_object::<GameModule, _>(holder as u32, |g| g.replay));
            c.sw(field(instance, MC_REPLAY_ALLOC), 1);
            call(c, REPLAY_BEGIN_SAVE, &[replay])?;
            let backend = call(c, GET_BE, &[])?;
            let size = call(c, REPLAY_DATA_SIZE, &[backend])?;
            let state = global(c, globals, MEMCARD_GLOBAL);
            call(c, ALLOC_READ_BUFFER, &[state, size])?;
            let backend = call(c, GET_BE, &[])?;
            let state = global(c, globals, MEMCARD_GLOBAL);
            let buffer = c.lw(field(state, MC_SAVE_BUFFER));
            call(c, REPLAY_WRITE_DATA, &[backend, buffer])?;
            let title = save_title(c, manager, 0);
            let state = global(c, globals, MEMCARD_GLOBAL);
            let data = c.lw(field(state, MC_SAVE_BUFFER));
            write_file(c, manager, &title, data, size)?;
        }
        _ => {
            let app = global(c, globals, APP_GLOBAL);
            let manager = call(c, GET_MANAGER, &[app])?;
            let saves = interface(c, 5)?;
            let state = global(c, globals, MEMCARD_GLOBAL);
            let player = c.lw(field(state, MC_PLAYER));
            let data = call(c, BUILD_PROFILE_SAVE, &[saves, player])?;
            let size = call(c, PROFILE_SAVE_SIZE_OF, &[])?;
            let title = save_title(c, manager, 1);
            write_file(c, manager, &title, data, size)?;
        }
    }
    let state = global(c, globals, MEMCARD_GLOBAL);
    if c.lw(field(state, MC_STATUS_POPUP)) != 0 || c.lw(field(state, MC_AUTOSAVE)) != 0 {
        return Ok(());
    }
    c.sw(field(state, MC_POPUP_TYPE), 0x16);
    let message = call(
        c,
        ALLOCATE_TAGGED,
        &[u64::from(MESSAGE_BYTES), u64::from(TEMP_STRING), 0x100, 0],
    )?;
    let status = crate::festatesmisc_7::status_text_value(c, manager)?;
    if message != 0 {
        store_wide(c, message as u32, &status);
    }
    let state = global(c, globals, MEMCARD_GLOBAL);
    let (this, target) = virtual_target(c, state, VTABLE, POPUP_SLOT);
    // The popup slot reads the message while it runs: `t0`, `t1` = 0 and `t2` = 1 are consumed.
    call(c, target, &[this, message, 1, 1, 0, 0, 1])?;
    let state = global(c, globals, MEMCARD_GLOBAL);
    c.sw(field(state, MC_STATUS_POPUP), 1);
    if message != 0 {
        call(c, FREE, &[message])?;
    }
    Ok(())
}

/// `bool MemCardUI_WriteReplaySaveBlock(key)` (0x1d5d78): for the replay card type, ask the
/// replay for its next save block and hand it to the manager's chunk writer; true when a block
/// was written. The block is an owned result (`replay_write_save_block_value`), not two
/// out-pointers on the stack. `key` is stored and overwritten in the old frame, never read.
pub fn write_replay_save_block(c: &mut Cpu, _key: u64, globals: u32) -> Result<u64, Unwound> {
    let instance = global(c, globals, MEMCARD_GLOBAL);
    if c.lw(field(instance, MC_TYPE)) != 1 {
        return Ok(0);
    }
    let app = global(c, globals, APP_GLOBAL);
    let manager = call(c, GET_MANAGER, &[app])?;
    let app = global(c, globals, APP_GLOBAL);
    let holder = c.lw(field(app, GAME_REPLAY_HOLDER));
    // The game module is typed state: its block can be stale.
    let replay = sx(c.read_object::<GameModule, _>(holder as u32, |g| g.replay));
    match replay_write_save_block_value(c, replay as u32)? {
        Some((buffer, size)) => {
            call(c, WRITE_CHUNK, &[manager, sx(buffer), sx(size)])?;
            Ok(1)
        }
        None => Ok(0),
    }
}

// Explicit adapters keep all argument extraction at the compatibility boundary.
macro_rules! adapter {
    ($name:ident, $body:ident, [$($arg:ident:$index:literal),*], $result:ident) => {
        pub fn $name(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            let ra = c.g[RA][0];
            if let Ok(value) = $body(c, $($arg),*) {
                adapter!(@result c, value, $result);
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
    ($name:ident, $body:ident, [$($arg:ident:$index:literal),*], globals, $result:ident) => {
        pub fn $name(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            let globals = c.g[GP][0] as u32;
            let ra = c.g[RA][0];
            if let Ok(value) = $body(c, $($arg,)* globals) {
                adapter!(@result c, value, $result);
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
    (@result $c:ident, $value:ident, void) => { let () = $value; };
    (@result $c:ident, $value:ident, wide) => { $c.g[V0][0] = $value; };
    (@result $c:ident, $value:ident, word) => { abi::set_ret($c, $value); };
}

adapter!(trophy_init_a, trophy_init, [this:0], void);
pub fn trophy_notify_a(c: &mut Cpu) {
    let result = trophy_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}
adapter!(trophy_action_a, trophy_action, [this:0, widget:1, event:2], void);
adapter!(trophy_update_a, trophy_update, [this:0], void);
adapter!(trophy_show_info_a, trophy_show_info, [this:0, selection:1], void);
adapter!(trophy_release_images_a, trophy_release_images, [this:0], globals, void);
adapter!(rewards_ctor_a, rewards_ctor, [this:0, engine:1, profile:2, context:3], wide);
adapter!(rewards_init_a, rewards_init, [this:0], void);
adapter!(rewards_action_a, rewards_action, [this:0, widget:1, event:2], void);
pub fn rewards_notify_a(c: &mut Cpu) {
    let result = list_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}
adapter!(relogin_ctor_a, relogin_ctor, [this:0, engine:1], wide);
adapter!(relogin_init_a, relogin_init, [this:0], void);
adapter!(relogin_widget_a, relogin_widget, [widget:1], void);
adapter!(relogin_child_a, relogin_child, [this:0, child:1, event:2], wide);
adapter!(relogin_v33_a, relogin_v33, [this:0, child:1, event:2], void);
adapter!(memcard_ctor_context_a, memcard_ctor_context, [this:0, engine:1, mode:2, context:3], wide);
adapter!(memcard_ctor_a, memcard_ctor, [this:0, engine:1, mode:2], wide);
adapter!(memcard_dtor_a, memcard_dtor, [this:0, flags:1], globals, void);
pub fn memcard_notify_a(c: &mut Cpu) {
    let result = list_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}
adapter!(memcard_shutdown_a, memcard_shutdown, [this:0], globals, void);
adapter!(trophy_activate_a, trophy_activate, [this:0], void);
adapter!(trophy_widget_a, trophy_widget, [this:0, widget:1], void);
adapter!(trophy_show_image_a, trophy_show_image, [this:0, selection:1], void);
adapter!(trophy_request_images_a, trophy_request_images, [this:0], globals, void);
adapter!(trophy_load_textures_a, trophy_load_textures, [this:0], globals, void);
adapter!(rewards_widget_a, rewards_widget, [this:0, widget:1], void);
adapter!(relogin_v31_a, relogin_v31, [this:0, event:1, payload:2], globals, wide);
adapter!(memcard_read_chunk_a, memcard_read_chunk, [size:0], globals, word);
adapter!(trophy_query_reward_a, trophy_query_reward, [profile:0, character:1, peak:2, kind:3, challenge:4], wide);
adapter!(install_callbacks_a, install_callbacks, [this:0, mode:1], globals, void);
adapter!(set_event_name_a, set_event_name, [text:0, peak:1, kind:2, index:3], globals, void);
adapter!(write_save_data_a, write_save_data, [], globals, void);
adapter!(write_replay_save_block_a, write_replay_save_block, [key:0], globals, wide);
adapter!(set_event_stat_text_a, set_event_stat_text, [text:0, profile:1, character:2, peak:3, kind:4, index:5], globals, void);

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001d_43f0,
        trophy_widget_a,
        "cFEStateTrophyRoom_OnWidgetCreated",
    ),
    (
        0x001d_4698,
        trophy_action_a,
        "cFEStateTrophyRoom_OnWidgetAction",
    ),
    (
        0x001d_4918,
        trophy_request_images_a,
        "cFEStateTrophyRoom_RequestTrophyImages",
    ),
    (
        0x001d_4b20,
        trophy_release_images_a,
        "cFEStateTrophyRoom_ReleaseTrophyImages",
    ),
    (
        0x001d_4660,
        trophy_notify_a,
        "cFEStateTrophyRoom_OnWidgetNotify",
    ),
    (
        0x001d_4f68,
        rewards_notify_a,
        "cFEStateRewardsRoom_OnWidgetNotify",
    ),
    (
        0x001d_5460,
        memcard_notify_a,
        "MemCardStateBase_OnWidgetNotify",
    ),
    (
        0x001c_e9e0,
        set_event_stat_text_a,
        "cFEStateTrophyRoom_SetEventStatText",
    ),
    (
        0x001d_5488,
        install_callbacks_a,
        "MemCardStateBase_InstallCallbacks",
    ),
    (
        0x001c_e758,
        set_event_name_a,
        "cFEStateTrophyRoom_SetEventName",
    ),
    (0x001d_59a0, write_save_data_a, "MemCardUI_WriteSaveData"),
    (
        0x001d_5d78,
        write_replay_save_block_a,
        "MemCardUI_WriteReplaySaveBlock",
    ),
];

/// Entries deliberately left on the existing implementation, without a partial
/// adapter that could accidentally be installed.
pub const OPEN_OWNED_INTERFACES: &[(u32, &str)] = &[
    (
        0x001d_4f90,
        "SetCountText: compose sprintf and the complete owned UIText producer",
    ),
    (
        0x001d_5df0,
        "BeginLoad: Replay_GetSaveBuffer.a1 mismatch after the sole semantic repair",
    ),
    (
        0x001d_5f40,
        "ApplyLoadedData: SoundMode.a1-a3 mismatch after the sole semantic repair",
    ),
];

/// Rewritten in n37 (list D); the orchestrator installs them after the boundary tests pass.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const DATA: u32 = 0x0114_0000;
    const GATE: u32 = 0x0114_f000;
    const MAGIC: u32 = 0x4e31_3407;
    const BASE: u32 = DATA + 0x10000;
    const STATE: u32 = BASE;
    const STATE2: u32 = BASE + 0x800;
    const UI_ENGINE: u32 = BASE + 0x1000;
    const UI_ENGINE2: u32 = BASE + 0x1400;
    const CUSTOM: u32 = BASE + 0x1800;
    const WIDGET: u32 = BASE + 0x2000;
    const WIDGET2: u32 = BASE + 0x2400;
    const TEXT_TABLE: u32 = BASE + 0x2800;
    const ICON_TABLE: u32 = BASE + 0x2a00;
    const CUSTOM_TABLE: u32 = BASE + 0x2c00;
    const APP: u32 = BASE + 0x3000;
    const MODULE: u32 = BASE + 0x4000;
    const GRAPHICS: u32 = BASE + 0x7000;
    const GRAPHICS_TABLE: u32 = BASE + 0x8200;
    const MANAGER: u32 = BASE + 0x9000;
    const SAVE: u32 = BASE + 0xa000;
    const DESCRIPTION: u32 = BASE + 0xb000;
    const BUFFER: u32 = BASE + 0xc000;
    const RESULT: u32 = BASE + 0xf000;
    const CONTROL: u32 = BASE + 0x11000;
    const COUNT: u32 = CONTROL;
    const MUTATE: u32 = CONTROL + 4;
    const UNWIND: u32 = CONTROL + 8;
    const INPUT_WIDGET: u32 = CONTROL + 12;
    const ANSWERS: u32 = CONTROL + 0x100;
    const JOURNAL: u32 = BASE + 0x12000;
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const SET_DISABLED: u32 = 0x003a_4a68;
    const CUSTOM_NEXT: u32 = 0x001a_0830;
    const CUSTOM_PREVIOUS: u32 = 0x001a_16c0;
    const IMPORT_TEXTURE: u32 = 0x0037_c8c0;
    const RELEASE_TEXTURE: u32 = 0x0037_cb50;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | [0, 0x8765_4321_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3]
    }

    fn ignored_argument(record: &[u64; 7], argument: usize) -> fakes::Map {
        let mut normalized = *record;
        normalized[1 + argument] = 0;
        fakes::Map::As(normalized)
    }

    // Map both fake journals and profiler entry records, without changing Cpu.
    // The installed widget_support leaf reads object/bool and RAM only.
    // Action overwrites a2 before custom dispatch; ShowInfo prepares all six
    // stat arguments or returns; ShowImage only stores compatibility fields
    // and returns. None consumes this incoming a2 after the preserving leaf.
    fn visibility_contract(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        if record[0] == u64::from(SET_VISIBLE) {
            ignored_argument(record, 2)
        } else {
            fakes::Map::Keep
        }
    }

    // Installed profile_support::get_instance_adapter extracts no input.
    // The cached path preserves a0; the cold path replaces it before alloc.
    // Every GetBE continuation here prepares a0=the returned backend before
    // GetDataSize, GetInterface or LoadFromData. Preservation is not a kill.
    fn read_chunk_contract(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        if record[0] == u64::from(GET_BE) {
            ignored_argument(record, 0)
        } else {
            fakes::Map::Keep
        }
    }

    // Installed ui_boundaries::str_hash reads only the string and RAM.
    // Further hashes and no-input GetBE preserve a1 without reading it.
    // Every other guest edge prepares its own a1, or the branch just returns.
    fn trophy_widget_contract(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        if record[0] == u64::from(HASH) {
            ignored_argument(record, 1)
        } else {
            fakes::Map::Keep
        }
    }

    // The RAM journal includes the identified consumed lanes, including t0/t1.
    // This fake-side recorder temporarily clears unused a2/a3 only for the
    // two UI leaves and established concrete backend query. Per-case maps
    // above also handle profiler records. Inputs are restored from this
    // execution only, never the other side; returning differences survive.
    // Other unclosed lanes stay strict. Float lanes are untouched.
    fn record(c: &mut Cpu, target: u32, count: usize) -> [u64; 8] {
        let args = [A0, A1, A2, A3, T0, T1, T2, T3].map(|r| c.g[r][0]);
        let n = c.bus.read32(COUNT);
        assert!(n < 128);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x80;
        c.bus.write32(at, target);
        for (i, &argument) in args.iter().take(count).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
        }
        if matches!(target, SET_VISIBLE | SET_DISABLED | GET_INTERFACE) {
            for i in count..4 {
                c.g[A0 + i][0] = 0;
            }
        }
        fakes::fake_call(c, target);
        for (r, &argument) in [A0, A1, A2, A3, T0, T1, T2, T3].iter().zip(&args) {
            c.g[*r][0] = argument;
        }
        // Make callback-visible stores observable without journaling private
        // temporaries or volatile, unconsumed registers.
        for (i, offset) in [
            IMAGE,
            INFO,
            PENDING,
            SELECTION,
            MC_BUFFER_STATE,
            MC_CURSOR,
            MC_BUFFER,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(STATE + offset);
            c.bus.write32(at + 0x48 + i as u32 * 4, value);
        }
        let table = c.bus.read32(STATE + VTABLE);
        c.bus.write32(at + 0x64, table);
        let memcard = c.bus.read32(GAME_GP - MEMCARD_GLOBAL);
        c.bus.write32(at + 0x68, memcard);
        if n == c.bus.read32(UNWIND) {
            c.pc = 0xdead_7000 + n * 4;
        }
        args
    }

    fn answer(c: &mut Cpu, target: u32, id: u32, args: [u64; 8]) {
        c.g[V0][0] = c.bus.read64(ANSWERS + id * 8);
        let mutation = c.bus.read32(MUTATE);
        match target {
            HASH => {
                // This models a real hash, not a call-index-only answer: changing
                // the name or lookup order therefore changes the boundary.
                c.g[V0][0] = sx((args[0] as u32).wrapping_mul(3).wrapping_add(0x7100_0000));
                if mutation & 1 != 0 {
                    c.bus.write32(STATE + ENGINE, UI_ENGINE2);
                    c.bus.write32(WIDGET + WIDGET_NAME, 0x1234_5678);
                }
            }
            STATE_CTOR | 0x001b_ee30 => {
                c.bus.write32(field(args[0], ENGINE), args[1] as u32);
            }
            SET_VISIBLE if mutation & 2 != 0 => {
                c.bus.write32(STATE + IMAGE, WIDGET2);
                c.bus.write32(STATE + INFO, WIDGET2);
                c.bus.write8(STATE + PROFILE, 0x81);
                c.bus.write32(STATE + CHARACTER, 0x123);
                c.bus.write32(STATE + PEAK, 2);
                c.bus.write32(STATE + KIND, 3);
            }
            SHOW_IMAGE if mutation & 4 != 0 => {
                let widget = c.bus.read32(INPUT_WIDGET);
                c.bus.write32(widget + WIDGET_DATA, 4);
            }
            FREE if mutation & 8 != 0 => {
                c.bus.write32(GAME_GP - MEMCARD_GLOBAL, STATE2);
            }
            IMAGE_READY if mutation & 32 != 0 => {
                let i = (args[2] as u32) & 7;
                if i < 5 {
                    c.bus.write32(STATE + REQUESTS + 4 * i, 0x50 + i);
                }
                c.bus.write32(STATE + CHARACTER, 0x333);
            }
            IMAGE_DATA if mutation & 32 != 0 => {
                let i = (args[2] as u32) & 7;
                if i < 5 {
                    c.bus.write32(STATE + REQUESTS + 4 * i, 0x60 + i);
                }
            }
            RELEASE_IMAGE if mutation & 32 != 0 => {
                c.bus.write32(STATE + PENDING, 0x7fff_ffff);
                c.bus.write32(STATE + SELECTION, 3);
            }
            REQUEST_IMAGE if mutation & 32 != 0 => {
                c.bus.write32(STATE + PENDING, 0x7fff_ffff);
            }
            RELEASE_TEXTURE if mutation & 32 != 0 => {
                let i = (args[1] as u32) & 7;
                if i < 5 {
                    c.bus.write32(STATE + REQUESTS + 4 * i, 0x70 + i);
                }
                c.bus.write32(STATE + CHARACTER, 0x321);
            }
            0x001a_97b8 | 0x0039_f698 | 0x0039_fa88 | CUSTOM_NEXT | CUSTOM_PREVIOUS
                if mutation & 64 != 0 =>
            {
                c.bus.write32(STATE + ENGINE, UI_ENGINE2);
            }
            TROPHY_INFO => {
                c.g[V0][0] = u64::from(DESCRIPTION + (args[2] as u32 + 1) * 0x20);
                if mutation & 128 != 0 {
                    c.bus
                        .write32(STATE + KIND, (args[2] as u32).wrapping_add(1));
                }
            }
            _ => {}
        }
    }

    macro_rules! fake_interfaces {
        ($(($name:ident, $previous:ident, $shard:ident, $slot:ident, $old:ident, $target:expr, $argc:expr, $id:expr)),* $(,)?) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, &$previous, ee::$shard::$old);
                    }
                    let args = record(c, $target, $argc);
                    answer(c, $target, $id, args);
                }
            )*
            fn install() {
                $(fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, &$previous);)*
            }
        };
    }

    fake_interfaces! {
        (hash, P_HASH, s10, OVERRIDE_00317670, f_00317670__generated, HASH, 1, 0),
        (create, P_CREATE, s13, OVERRIDE_00397CC0, f_00397cc0__generated, CREATE_SCREEN, 4, 1),
        (play, P_PLAY, s13, OVERRIDE_0039C870, f_0039c870__generated, PLAY_FRAME, 3, 2),
        (state_ctor, P_CTOR, s13, OVERRIDE_0039E2A0, f_0039e2a0__generated, STATE_CTOR, 2, 3),
        (state_dtor, P_DTOR, s13, OVERRIDE_0039E390, f_0039e390__generated, STATE_DTOR, 2, 4),
        (update, P_UPDATE, s13, OVERRIDE_0039E510, f_0039e510__generated, STATE_UPDATE, 1, 5),
        (activate, P_ACTIVATE, s13, OVERRIDE_0039E4C0, f_0039e4c0__generated, STATE_ACTIVATE, 1, 6),
        (switch, P_SWITCH, s13, OVERRIDE_0039F400, f_0039f400__generated, SWITCH, 2, 7),
        (backend, P_BE, s01, OVERRIDE_0014DC80, f_0014dc80__generated, GET_BE, 0, 8),
        (get_interface, P_INTERFACE, s01, OVERRIDE_0014DD58, f_0014dd58__generated, GET_INTERFACE, 2, 9),
        (manager, P_MANAGER, s05, OVERRIDE_00227F80, f_00227f80__generated, GET_MANAGER, 1, 10),
        (free, P_FREE, s10, OVERRIDE_00317E98, f_00317e98__generated, FREE, 1, 11),
        (allocate, P_ALLOCATE, s10, OVERRIDE_00317D70, f_00317d70__generated, ALLOCATE, 4, 12),
        (set_text, P_TEXT, s13, OVERRIDE_003A0C50, f_003a0c50__generated, SET_TEXT, 2, 13),
        (set_text_id, P_TEXT_ID, s13, OVERRIDE_003A1000, f_003a1000__generated, SET_TEXT_ID, 2, 14),
        (show_image, P_IMAGE, s04, OVERRIDE_001D47A0, f_001d47a0__generated, SHOW_IMAGE, 2, 15),
        (show_info, P_INFO, s04, OVERRIDE_001D4890, f_001d4890__generated, SHOW_INFO, 2, 16),
        (set_stat, P_STAT, s04, OVERRIDE_001CE9E0, f_001ce9e0__generated, SET_STAT, 6, 17),
        (query_reward, P_REWARD, s04, OVERRIDE_001CED90, f_001ced90__generated, QUERY_REWARD, 5, 18),
        (count_events, P_EVENTS, s04, OVERRIDE_001CE6F0, f_001ce6f0__generated, EVENT_COUNT, 2, 19),
        (peak_info, P_PEAK, s01, OVERRIDE_00156A90, f_00156a90__generated, PEAK_INFO, 3, 20),
        (trophy_info, P_TROPHY, s01, OVERRIDE_00156AE0, f_00156ae0__generated, TROPHY_INFO, 3, 21),
        (request, P_REQUEST, s03, OVERRIDE_0019DA10, f_0019da10__generated, REQUEST_IMAGE, 6, 22),
        (release, P_RELEASE, s03, OVERRIDE_0019DC20, f_0019dc20__generated, RELEASE_IMAGE, 3, 23),
        (ready, P_READY, s03, OVERRIDE_0019E238, f_0019e238__generated, IMAGE_READY, 3, 24),
        (image_data, P_DATA, s03, OVERRIDE_0019E2B0, f_0019e2b0__generated, IMAGE_DATA, 3, 25),
        (audio, P_AUDIO, s07, OVERRIDE_0028B180, f_0028b180__generated, GET_AUDIO, 0, 26),
        (replay_size, P_REPLAY_SIZE, s01, OVERRIDE_0014E048, f_0014e048__generated, REPLAY_SIZE, 1, 27),
        (release_replay, P_RELEASE_REPLAY, s01, OVERRIDE_00152728, f_00152728__generated, RELEASE_REPLAY, 1, 28),
        (player, P_PLAYER, s03, OVERRIDE_001A1CD0, f_001a1cd0__generated, 0x001a_1cd0, 2, 31),
        (character, P_CHARACTER, s01, OVERRIDE_00147488, f_00147488__generated, 0x0014_7488, 2, 32),
        (login_ctor, P_LOGIN_CTOR, s03, OVERRIDE_001BEE30, f_001bee30__generated, 0x001b_ee30, 2, 33),
        (disconnect, P_DISCONNECT, s03, OVERRIDE_001A9668, f_001a9668__generated, 0x001a_9668, 3, 34),
        (login_child, P_LOGIN_CHILD, s03, OVERRIDE_001BF6C0, f_001bf6c0__generated, 0x001b_f6c0, 3, 35),
        (net_child, P_NET_CHILD, s03, OVERRIDE_001A97B8, f_001a97b8__generated, 0x001a_97b8, 3, 36),
        (pop, P_POP, s13, OVERRIDE_0039F698, f_0039f698__generated, 0x0039_f698, 1, 37),
        (current_state, P_CURRENT, s13, OVERRIDE_0039FA88, f_0039fa88__generated, 0x0039_fa88, 1, 38),
        (lobby, P_LOBBY, s06, OVERRIDE_002591B8, f_002591b8__generated, 0x0025_91b8, 0, 39),
        (lobby_mode, P_MODE, s07, OVERRIDE_002636F0, f_002636f0__generated, 0x0026_36f0, 2, 40),
        (error_ctor, P_ERROR_CTOR, s03, OVERRIDE_001B3F78, f_001b3f78__generated, 0x001b_3f78, 2, 41),
        (push, P_PUSH, s03, OVERRIDE_001A8A40, f_001a8a40__generated, 0x001a_8a40, 2, 42),
        (callbacks, P_CALLBACKS, s04, OVERRIDE_001D5488, f_001d5488__generated, 0x001d_5488, 2, 43),
        (close, P_CLOSE, s01, OVERRIDE_00152700, f_00152700__generated, 0x0015_2700, 1, 44),
        (stop, P_STOP, s06, OVERRIDE_002410A0, f_002410a0__generated, 0x0024_10a0, 1, 45),
        (lose, P_LOSE, s06, OVERRIDE_0023D5E8, f_0023d5e8__generated, 0x0023_d5e8, 1, 46),
        (manager_release, P_MANAGER_RELEASE, s06, OVERRIDE_0023C860, f_0023c860__generated, 0x0023_c860, 1, 47),
        (shutdown, P_SHUTDOWN, s05, OVERRIDE_0020A430, f_0020a430__generated, 0x0020_a430, 1, 48),
        (event_name, P_EVENT_NAME, s04, OVERRIDE_001CE758, f_001ce758__generated, 0x001c_e758, 4, 60),
        (count_text, P_COUNT_TEXT, s04, OVERRIDE_001D4F90, f_001d4f90__generated, 0x001d_4f90, 3, 61),
        (connect, P_CONNECT, s06, OVERRIDE_0025C610, f_0025c610__generated, 0x0025_c610, 1, 62),
        (authenticate, P_AUTHENTICATE, s06, OVERRIDE_0025CD50, f_0025cd50__generated, 0x0025_cd50, 2, 63),
        (menu_ctor, P_MENU_CTOR, s03, OVERRIDE_001BFBB8, f_001bfbb8__generated, 0x001b_fbb8, 2, 64),
        (net_options, P_NET_OPTIONS, s06, OVERRIDE_0025FD50, f_0025fd50__generated, 0x0025_fd50, 6, 65),
        (default_net, P_DEFAULT_NET, s03, OVERRIDE_001BF228, f_001bf228__generated, 0x001b_f228, 3, 66),
        (crc, P_CRC, s14, OVERRIDE_003E62D0, f_003e62d0__generated, 0x003e_62d0, 3, 67),
        (load_backend, P_LOAD_BACKEND, s01, OVERRIDE_0014E0C0, f_0014e0c0__generated, 0x0014_e0c0, 2, 68),
        (read_chunk, P_READ_CHUNK, s06, OVERRIDE_00241200, f_00241200__generated, 0x0024_1200, 3, 69),
        (import_texture, P_IMPORT, s12, OVERRIDE_0037C8C0, f_0037c8c0__generated, IMPORT_TEXTURE, 6, 70),
        (release_texture, P_RELEASE_TEXTURE, s12, OVERRIDE_0037CB50, f_0037cb50__generated, RELEASE_TEXTURE, 2, 71),
        (next, P_NEXT, s03, OVERRIDE_001A0830, f_001a0830__generated, CUSTOM_NEXT, 3, 72),
        (previous, P_PREVIOUS, s03, OVERRIDE_001A16C0, f_001a16c0__generated, CUSTOM_PREVIOUS, 3, 73),
        (show, P_SHOW, s13, OVERRIDE_003A4A88, f_003a4a88__generated, SET_VISIBLE, 2, 74),
        (disable, P_DISABLE, s13, OVERRIDE_003A4A68, f_003a4a68__generated, SET_DISABLED, 2, 75),
        (collectibles_medal, P_COLLECTIBLES, s01, OVERRIDE_001589B0, f_001589b0__generated, 0x0015_89b0, 4, 76),
        (mission_medal, P_MISSION, s01, OVERRIDE_00158A50, f_00158a50__generated, 0x0015_8a50, 4, 77),
        (earnings_medal, P_EARNINGS, s01, OVERRIDE_00158AF0, f_00158af0__generated, 0x0015_8af0, 4, 78),
        (track_medal, P_TRACK, s01, OVERRIDE_00158910, f_00158910__generated, 0x0015_8910, 5, 79),
        (peak_medal, P_PEAK_MEDAL, s01, OVERRIDE_00157BF0, f_00157bf0__generated, 0x0015_7bf0, 5, 80),
        (load_textures, P_LOAD_TEXTURES, s04, OVERRIDE_001D4A20, f_001d4a20__generated, 0x001d_4a20, 1, 81),
        (audio_state, P_AUDIO_STATE, s07, OVERRIDE_0028F140, f_0028f140__generated, 0x0028_f140, 2, 82),
    }

    fn set_answer(c: &mut Cpu, id: u32, value: u64) {
        c.bus.write64(ANSWERS + id * 8, value);
    }

    fn hash_value(label: u32) -> u32 {
        label.wrapping_mul(3).wrapping_add(0x7100_0000)
    }

    fn set_slot(c: &mut Cpu, table: u32, slot: u32, target: u32, delta: i16) {
        c.bus.write16(table + slot, delta as u16);
        c.bus.write32(table + slot + 4, target);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, 0x7f14_7000_0000_0000 ^ u64::from(entry), 0);
        difftest::elf_image(c);
        for offset in 0..0x20000 {
            c.bus.write8(BASE + offset, 0);
        }
        install();
        c.pc = entry;
        c.g[GP][0] = u64::from(GAME_GP);
        c.g[A0][0] = wide(seed, STATE);
        c.g[A1][0] = wide(seed + 1, WIDGET);
        c.g[A2][0] = wide(seed + 2, 1);
        c.g[A3][0] = wide(seed + 3, 0x345);
        c.g[T0][0] = wide(seed + 4, 2);
        c.g[T1][0] = wide(seed + 5, 3);
        c.g[T2][0] = wide(seed + 6, 4);
        c.g[T3][0] = wide(seed + 7, 5);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND, u32::MAX);
        c.bus.write32(INPUT_WIDGET, WIDGET);
        for i in 0..83 {
            set_answer(c, i, wide(seed + i, 0x50 + i));
        }
        for state in [STATE, STATE2] {
            for offset in 0..0x800 {
                c.bus
                    .write8(state + offset, fakes::mix(u64::from(seed ^ offset)) as u8);
            }
            c.bus.write32(state + ENGINE, UI_ENGINE);
            c.bus.write32(state + IMAGE, WIDGET);
            c.bus.write32(state + INFO, WIDGET);
            c.bus.write8(state + PROFILE, 0x83);
            c.bus.write32(state + CHARACTER, 3);
            c.bus.write32(state + PEAK, 1);
            c.bus.write32(state + KIND, 2);
            c.bus.write32(state + PENDING, 5);
            c.bus.write32(state + SELECTION, 1);
            c.bus.write32(state + MC_TYPE, 0);
            c.bus.write32(state + MC_ERROR, 0);
            c.bus.write32(state + MC_BUFFER_STATE, 0);
            c.bus.write32(state + MC_BUFFER, BUFFER);
            c.bus.write32(state + MC_CURSOR, BUFFER);
            c.bus.write32(state + MC_LOAD_BE, 0);
            for i in 0..5 {
                c.bus.write32(state + TEXTURES + 4 * i, 0x40 + i);
                c.bus.write32(state + REQUESTS + 4 * i, 0x20 + i);
            }
        }
        for engine in [UI_ENGINE, UI_ENGINE2] {
            c.bus.write32(engine, CUSTOM);
        }
        for widget in [WIDGET, WIDGET2] {
            let table = if matches!(entry, 0x001d_4698 | 0x001d_47a0) {
                ICON_TABLE
            } else {
                TEXT_TABLE
            };
            c.bus.write32(widget + VTABLE, table);
            c.bus.write32(widget + WIDGET_DATA, 2);
            c.bus.write32(widget + WIDGET_NAME, 0x1234);
        }
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, CUSTOM_TABLE);
        c.bus.write32(GRAPHICS + GRAPHICS_VTABLE, GRAPHICS_TABLE);
        let delta = [0, 4, -4][seed as usize % 3];
        set_slot(c, TEXT_TABLE, VISIBLE, SET_VISIBLE, delta);
        set_slot(c, TEXT_TABLE, DISABLED, SET_DISABLED, -delta);
        // UIIcon_ctor (0x3a4e38) installs this table and initializes the same
        // texture/unknown words (+0x78/+0x7c) written by ShowTrophyImage.
        set_slot(c, ICON_TABLE, VISIBLE, SET_VISIBLE, delta);
        set_slot(c, ICON_TABLE, DISABLED, SET_DISABLED, -delta);
        set_slot(c, CUSTOM_TABLE, NEXT_STATE, CUSTOM_NEXT, delta);
        set_slot(c, CUSTOM_TABLE, PREVIOUS_STATE, CUSTOM_PREVIOUS, -delta);
        set_slot(
            c,
            GRAPHICS_TABLE,
            GRAPHICS_IMPORT_TEXTURE,
            IMPORT_TEXTURE,
            delta,
        );
        set_slot(
            c,
            GRAPHICS_TABLE,
            GRAPHICS_RELEASE_TEXTURE,
            RELEASE_TEXTURE,
            -delta,
        );
        c.bus.write32(GAME_GP - APP_GLOBAL, APP);
        c.bus.write32(GAME_GP - GRAPHICS_GLOBAL, GRAPHICS);
        c.bus.write32(GAME_GP - MEMCARD_GLOBAL, STATE);
        c.bus.write32(GAME_GP - LOBBY_GLOBAL, SAVE);
        c.bus.write32(APP + APP_MODULE, MODULE);
        c.bus.write32(APP + 0x78, SAVE);
        c.bus.write32(SAVE + 0x80, 0x314);
        c.bus.write32(NET_OPTIONS + 4, 0x8765_4321);
        c.bus.write32(NET_OPTIONS + 8, 1);
        for i in 0..5 {
            c.bus.write32(DESCRIPTION + i * 0x20, BUFFER + i * 0x20);
            c.bus.write32(DESCRIPTION + i * 0x20 + 4, 0x314 + i);
        }
        c.bus.write32(DESCRIPTION + 0x14, 0x24);
        set_answer(c, 1, wide(seed, WIDGET2));
        set_answer(c, 8, wide(seed, SAVE));
        set_answer(c, 9, wide(seed, SAVE));
        set_answer(c, 10, wide(seed, MANAGER));
        set_answer(c, 12, wide(seed, WIDGET2));
        set_answer(c, 18, 1);
        set_answer(c, 19, 3);
        set_answer(c, 20, wide(seed, DESCRIPTION));
        set_answer(c, 24, 1);
        set_answer(c, 25, wide(seed, DESCRIPTION));
        set_answer(c, 26, wide(seed, SAVE));
        set_answer(c, 27, 12);
        set_answer(c, 38, wide(seed, WIDGET2));
        set_answer(c, 39, wide(seed, SAVE));
        set_answer(c, 41, wide(seed, WIDGET2));
        set_answer(c, 64, wide(seed, WIDGET2));
        set_answer(c, 65, wide(seed, 0x987));
        set_answer(c, 67, sx(0x8123_4567));
        set_answer(c, 70, wide(seed, 0x543));
        set_answer(c, 72, wide(seed, WIDGET2));
        set_answer(c, 73, wide(seed, WIDGET2));
        set_answer(c, 80, 1);
        c.bus.write32(BUFFER + 8, 0x8123_4567);
    }

    fn result(c: &mut Cpu, f: GuestFn) {
        f(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    macro_rules! returns {
        ($old:ident, $new:ident, $generated:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                result(c, ee::s04::$generated);
            }
            fn $new(c: &mut Cpu) {
                result(c, $adapter);
            }
        };
    }

    returns!(
        old_rewards_ctor,
        new_rewards_ctor,
        f_001d4bc8__generated,
        rewards_ctor_a
    );
    returns!(
        old_relogin_ctor,
        new_relogin_ctor,
        f_001d5038__generated,
        relogin_ctor_a
    );
    returns!(
        old_relogin_child,
        new_relogin_child,
        f_001d5240__generated,
        relogin_child_a
    );
    returns!(
        old_mc_ctor_context,
        new_mc_ctor_context,
        f_001d5330__generated,
        memcard_ctor_context_a
    );
    returns!(
        old_mc_ctor,
        new_mc_ctor,
        f_001d53b0__generated,
        memcard_ctor_a
    );
    returns!(old_v31, new_v31, f_001d5138__generated, relogin_v31_a);
    returns!(
        old_read_chunk,
        new_read_chunk,
        f_001d5c28__generated,
        memcard_read_chunk_a
    );
    returns!(
        old_query,
        new_query,
        f_001ced90__generated,
        trophy_query_reward_a
    );

    // Missing/successful screens, wide return handles, the engine cached before
    // hashing, compatibility-store timing and failure to return from either call.
    #[test]
    fn trophy_init_boundary() {
        fakes::boundary(
            ee::s04::f_001d4368__generated,
            trophy_init_a,
            18,
            &|c, seed| {
                base(c, seed, 0x001d_4368);
                set_answer(
                    c,
                    1,
                    if seed % 3 == 0 {
                        0
                    } else {
                        wide(seed, WIDGET2)
                    },
                );
                c.bus.write32(MUTATE, 1);
                if seed >= 15 {
                    c.bus.write32(UNWIND, seed % 3);
                }
            },
        );
    }

    returns!(
        old_trophy_notify,
        new_trophy_notify,
        f_001d4660__generated,
        trophy_notify_a
    );

    // Includes noncanonical high words: a low word of 6/8 is not necessarily 6/8.
    #[test]
    fn trophy_notify_boundary() {
        let events = [0, 5, 6, 7, 8, 9, 10, u64::MAX, 0x1_0000_0006, 0x1_0000_0008];
        fakes::boundary_mapped(
            old_trophy_notify,
            new_trophy_notify,
            events.len() as u32,
            &|c, seed| {
                base(c, seed, 0x001d_4660);
                c.g[A2][0] = events[seed as usize % events.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Null widget/image; ignored and accepted messages; nullable next state;
    // callback-mutated item data, engine rereads and an aliased selection word.
    #[test]
    fn trophy_action_boundary() {
        let events = [0, 1, 6, 7, 0x1_0000_0001, 0x1_0000_0006];
        fakes::boundary_mapped(
            ee::s04::f_001d4698__generated,
            trophy_action_a,
            42,
            &|c, seed| {
                base(c, seed, 0x001d_4698);
                c.g[A2][0] = events[seed as usize % events.len()];
                if seed % 7 == 0 {
                    c.g[A1][0] = 0;
                }
                if seed % 7 == 1 {
                    c.bus.write32(STATE + IMAGE, 0);
                }
                if seed % 7 == 2 {
                    set_answer(c, 73, 0);
                }
                if seed % 7 >= 3 {
                    c.bus.write32(MUTATE, 4 | 64);
                }
                if seed % 7 == 6 {
                    let widget = STATE + SELECTION - WIDGET_DATA;
                    c.g[A1][0] = wide(seed, widget);
                    c.bus.write32(INPUT_WIDGET, widget);
                    c.bus.write32(widget + WIDGET_DATA, 2);
                }
            },
            visibility_contract,
            &[],
        );
    }

    // Signed lw counts, including i32::MIN, distinguish pending work from none.
    #[test]
    fn trophy_update_boundary() {
        fakes::boundary(
            ee::s04::f_001d4760__generated,
            trophy_update_a,
            15,
            &|c, seed| {
                base(c, seed, 0x001d_4760);
                c.bus.write32(
                    STATE + PENDING,
                    [0, 1, 5, u32::MAX, 0x8000_0000][seed as usize % 5],
                );
            },
        );
    }

    // Absent info, hide/show, noncanonical selections, and a visibility callback
    // which repoints all inputs. SET_STAT's consumed t0/t1 are recorded in RAM.
    #[test]
    fn trophy_show_info_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001d4890__generated,
            trophy_show_info_a,
            24,
            &|c, seed| {
                base(c, seed, 0x001d_4890);
                c.g[A1][0] = [0, 1, 4, u64::MAX, 0x1_0000_0000, 0x1_0000_0001][seed as usize % 6];
                if seed / 6 == 0 {
                    c.bus.write32(STATE + INFO, 0);
                }
                if seed / 6 >= 2 {
                    c.bus.write32(MUTATE, 2);
                }
            },
            visibility_contract,
            &[],
        );
    }

    // Mixed missing texture/request slots, signed handles and callback mutation
    // before request/character rereads. All five persistent slots are checked.
    #[test]
    fn trophy_release_images_boundary() {
        fakes::boundary(
            ee::s04::f_001d4b20__generated,
            trophy_release_images_a,
            18,
            &|c, seed| {
                base(c, seed, 0x001d_4b20);
                for i in 0..5 {
                    if (seed + i) % 3 == 0 {
                        c.bus.write32(STATE + TEXTURES + 4 * i, u32::MAX);
                    }
                    if (seed + i) % 3 == 1 {
                        c.bus.write32(STATE + REQUESTS + 4 * i, 0x8000_0000);
                    }
                }
                if seed % 2 != 0 {
                    c.bus.write32(MUTATE, 32);
                }
            },
        );
    }

    // The profile is sign-extended from its low byte; the context/this retain
    // their ABI width until their specified byte/word compatibility stores.
    #[test]
    fn rewards_ctor_boundary() {
        fakes::boundary(old_rewards_ctor, new_rewards_ctor, 18, &|c, seed| {
            base(c, seed, 0x001d_4bc8);
            c.g[A1][0] = wide(seed + 1, UI_ENGINE);
            c.g[A2][0] = wide(
                seed + 2,
                [0, 0x7f, 0x80, 0xff, 0x180, 0xffff_ffff][seed as usize % 6],
            );
            c.g[A3][0] = wide(seed + 3, 0x9876_5432);
        });
    }

    // Audio state 6 is selected even if screen creation returns null.
    #[test]
    fn rewards_init_boundary() {
        fakes::boundary(
            ee::s04::f_001d4c60__generated,
            rewards_init_a,
            12,
            &|c, seed| {
                base(c, seed, 0x001d_4c60);
                if seed % 2 == 0 {
                    set_answer(c, 1, 0);
                }
                c.bus.write32(MUTATE, 1);
            },
        );
    }

    // Case 5 switches even to null, unlike case 6. Includes ignored/wide events,
    // null widgets and an engine changed by the real-class custom dispatch.
    #[test]
    fn rewards_action_boundary() {
        let events = [0, 4, 5, 6, 7, 0x1_0000_0005, 0x1_0000_0006];
        fakes::boundary(
            ee::s04::f_001d4ea8__generated,
            rewards_action_a,
            42,
            &|c, seed| {
                base(c, seed, 0x001d_4ea8);
                c.g[A2][0] = events[seed as usize % events.len()];
                if seed / 7 == 0 {
                    c.g[A1][0] = 0;
                }
                if seed / 7 % 2 != 0 {
                    set_answer(c, 72, 0);
                    set_answer(c, 73, 0);
                }
                c.bus.write32(MUTATE, 64);
            },
        );
    }

    returns!(
        old_rewards_notify,
        new_rewards_notify,
        f_001d4f68__generated,
        rewards_notify_a
    );

    #[test]
    fn rewards_notify_boundary() {
        let events = [0, 6, 7, 8, 9, 10, u64::MAX, 0x1_0000_0008];
        fakes::boundary_mapped(
            old_rewards_notify,
            new_rewards_notify,
            events.len() as u32,
            &|c, seed| {
                base(c, seed, 0x001d_4f68);
                c.g[A2][0] = events[seed as usize % events.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn relogin_ctor_boundary() {
        fakes::boundary(old_relogin_ctor, new_relogin_ctor, 9, &|c, seed| {
            base(c, seed, 0x001d_5038);
            c.g[A1][0] = wide(seed + 1, UI_ENGINE);
        });
    }

    #[test]
    fn relogin_init_boundary() {
        fakes::boundary(
            ee::s04::f_001d5078__generated,
            relogin_init_a,
            12,
            &|c, seed| {
                base(c, seed, 0x001d_5078);
                if seed % 2 == 0 {
                    set_answer(c, 1, 0);
                }
                c.bus.write32(MUTATE, 1);
            },
        );
    }

    // Cached name matches/nonmatches; changing the widget's name in the first
    // hash callback must not change the already-made comparison.
    #[test]
    fn relogin_widget_boundary() {
        fakes::boundary(
            ee::s04::f_001d50e0__generated,
            relogin_widget_a,
            12,
            &|c, seed| {
                base(c, seed, 0x001d_50e0);
                if seed % 2 != 0 {
                    c.bus.write32(WIDGET + WIDGET_NAME, hash_value(0x0046_7790));
                }
                c.bus.write32(MUTATE, 1);
            },
        );
    }

    #[test]
    fn relogin_child_boundary() {
        fakes::boundary(old_relogin_child, new_relogin_child, 18, &|c, seed| {
            base(c, seed, 0x001d_5240);
            c.bus.write32(
                WIDGET + WIDGET_DATA,
                [0, 0x102, 0x103, u32::MAX, 0x8000_0000, 0x102][seed as usize % 6],
            );
            c.g[A2][0] = wide(seed, seed % 7);
        });
    }

    // Both special messages and default; wide lookalikes fall through. The
    // pop/current-state callbacks can change the engine before the next reread.
    #[test]
    fn relogin_v33_boundary() {
        fakes::boundary(
            ee::s04::f_001d5280__generated,
            relogin_v33_a,
            24,
            &|c, seed| {
                base(c, seed, 0x001d_5280);
                c.g[A2][0] = [0, 15, 20, 0x1_0000_000f, 0x1_0000_0014, u64::MAX][seed as usize % 6];
                if seed % 2 != 0 {
                    c.bus.write32(MUTATE, 64);
                }
                if seed / 6 >= 2 {
                    set_answer(c, 12, 0);
                }
            },
        );
    }

    // Unlike the historical hand port, both generated constructors first install
    // 0x474e08, then 0x46c980. The callback sees the completed persistent layout.
    #[test]
    fn memcard_ctor_context_boundary() {
        fakes::boundary(old_mc_ctor_context, new_mc_ctor_context, 12, &|c, seed| {
            base(c, seed, 0x001d_5330);
            c.g[A1][0] = wide(seed + 1, UI_ENGINE);
            c.g[A2][0] = wide(seed + 2, seed % 4);
            c.g[A3][0] = wide(seed + 3, 0x8765_4321);
            c.bus
                .write16(0x004a_1390, (0x1234u32.wrapping_mul(seed)) as u16);
        });
    }

    #[test]
    fn memcard_ctor_boundary() {
        fakes::boundary(old_mc_ctor, new_mc_ctor, 12, &|c, seed| {
            base(c, seed, 0x001d_53b0);
            c.g[A1][0] = wide(seed + 1, UI_ENGINE);
            c.g[A2][0] = wide(seed + 2, seed % 4);
            c.bus
                .write16(0x004a_1390, (0x9876u32.wrapping_mul(seed)) as u16);
        });
    }

    // Deletion flags are genuine forwarded inputs, not caller-saved debris.
    #[test]
    fn memcard_dtor_boundary() {
        fakes::boundary(
            ee::s04::f_001d5428__generated,
            memcard_dtor_a,
            12,
            &|c, seed| {
                base(c, seed, 0x001d_5428);
                c.g[A1][0] = wide(seed, [0, 1, 2, u32::MAX][seed as usize % 4]);
            },
        );
    }

    returns!(
        old_mc_notify,
        new_mc_notify,
        f_001d5460__generated,
        memcard_notify_a
    );

    #[test]
    fn memcard_notify_boundary() {
        let events = [0, 6, 7, 8, 9, 10, u64::MAX, 0x1_0000_0009];
        fakes::boundary_mapped(
            old_mc_notify,
            new_mc_notify,
            events.len() as u32,
            &|c, seed| {
                base(c, seed, 0x001d_5460);
                c.g[A2][0] = events[seed as usize % events.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Release-replay prerequisites independently fail; active/inactive manager;
    // free/null buffers. Free may repoint the global, but Shutdown owns `this`.
    #[test]
    fn memcard_shutdown_boundary() {
        fakes::boundary(
            ee::s04::f_001d58b8__generated,
            memcard_shutdown_a,
            48,
            &|c, seed| {
                base(c, seed, 0x001d_58b8);
                c.bus.write32(STATE + MC_TYPE, seed % 2);
                c.bus.write32(STATE + MC_BUFFER_STATE, seed / 2 % 3);
                c.bus.write32(STATE + MC_ERROR, seed / 6 % 2);
                c.bus.write32(MANAGER + MANAGER_ACTIVE, seed / 12 % 2);
                if seed / 24 != 0 {
                    c.bus.write32(STATE + MC_BUFFER, 0);
                }
                c.bus.write32(MUTATE, 8);
            },
        );
    }

    #[test]
    fn trophy_activate_boundary() {
        fakes::boundary(
            ee::s04::f_001d43d0__generated,
            trophy_activate_a,
            9,
            &|c, seed| {
                base(c, seed, 0x001d_43d0);
                c.g[A1][0] = wide(seed, 0x1234_5678);
            },
        );
    }

    // All three fixed widget names, all six label/box names and no match; title
    // kinds 0..3/default; signed/wide counts and disabled/visible entries.
    #[test]
    fn trophy_widget_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001d43f0__generated,
            trophy_widget_a,
            96,
            &|c, seed| {
                base(c, seed, 0x001d_43f0);
                let labels = [
                    0x004a_1fe8,
                    0x004a_1ff0,
                    0x0046_6e60,
                    c.bus.read32(EVENT_NAMES),
                    c.bus.read32(EVENT_NAMES + 4),
                    c.bus.read32(EVENT_NAMES + 8),
                    c.bus.read32(EVENT_NAMES + 12),
                    c.bus.read32(EVENT_NAMES + 16),
                    c.bus.read32(EVENT_NAMES + 20),
                    c.bus.read32(EVENT_BOXES),
                    c.bus.read32(EVENT_BOXES + 4),
                    c.bus.read32(EVENT_BOXES + 8),
                    c.bus.read32(EVENT_BOXES + 12),
                    c.bus.read32(EVENT_BOXES + 16),
                    c.bus.read32(EVENT_BOXES + 20),
                    0,
                ];
                let name = labels[seed as usize % labels.len()];
                if matches!(seed % 16, 0 | 9..=14) {
                    for widget in [WIDGET, WIDGET2] {
                        c.bus.write32(widget + VTABLE, ICON_TABLE);
                    }
                }
                c.bus.write32(WIDGET + WIDGET_NAME, hash_value(name));
                c.bus.write32(
                    STATE + KIND,
                    [0, 1, 2, 3, 4, u32::MAX][seed as usize / 16 % 6],
                );
                set_answer(
                    c,
                    19,
                    [0, 3, u64::MAX, 0x1_0000_0001][seed as usize / 8 % 4],
                );
                c.bus.write32(MUTATE, 1 | 2);
            },
            trophy_widget_contract,
            &[],
        );
    }

    // Whole-register negative/zero/index tests and -1 comparison before low-word
    // indexing; missing medals/textures and image replacement during visibility.
    #[test]
    fn trophy_show_image_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001d47a0__generated,
            trophy_show_image_a,
            72,
            &|c, seed| {
                base(c, seed, 0x001d_47a0);
                c.g[A1][0] =
                    [0, 1, 4, u64::MAX, 0x1_0000_0001, 0xffff_ffff_0000_0001][seed as usize % 6];
                set_answer(
                    c,
                    18,
                    [u64::MAX, 0, 1, 2, 3, 0x1_0000_0000][seed as usize / 6 % 6],
                );
                set_answer(c, 80, u64::from(seed % 2));
                if seed / 36 != 0 {
                    for i in 0..5 {
                        c.bus.write32(STATE + TEXTURES + 4 * i, u32::MAX);
                    }
                }
                c.bus.write32(MUTATE, 2);
            },
            visibility_contract,
            &[],
        );
    }

    // Optional trophy names, callback-mutated count and a kind reread on each
    // iteration. RequestImage consumes t0/t1; both are journaled in RAM.
    #[test]
    fn trophy_request_images_boundary() {
        fakes::boundary(
            ee::s04::f_001d4918__generated,
            trophy_request_images_a,
            18,
            &|c, seed| {
                base(c, seed, 0x001d_4918);
                for i in 0..4 {
                    if (seed + i) % 3 == 0 {
                        c.bus.write32(DESCRIPTION + (i + 1) * 0x20 + 4, 0);
                    }
                }
                c.bus.write32(MUTATE, 32 | 128);
            },
        );
    }

    // Negative/pending/ready requests and callbacks that mutate request, rider,
    // count and selection before their next reread. Texture import's real
    // PS2GraphicsMan slot consumes t0/t1 and records them.
    #[test]
    fn trophy_load_textures_boundary() {
        fakes::boundary(
            ee::s04::f_001d4a20__generated,
            trophy_load_textures_a,
            18,
            &|c, seed| {
                base(c, seed, 0x001d_4a20);
                for i in 0..5 {
                    if (seed + i) % 3 == 0 {
                        c.bus.write32(STATE + REQUESTS + 4 * i, u32::MAX);
                    }
                }
                if seed % 3 == 0 {
                    set_answer(c, 24, 0);
                }
                c.bus.write32(MUTATE, 32);
            },
        );
    }

    // All six kind buttons, all six count labels, no match; mutations after the
    // initial widget-name read must not change the comparison chain.
    #[test]
    fn rewards_widget_boundary() {
        let names = [
            0x004a_2000,
            0x004a_2008,
            0x004a_2010,
            0x004a_2018,
            0x0046_7748,
            0x0046_7758,
            0x0046_74a8,
            0x0046_74b8,
            0x0046_74c8,
            0x0046_74d8,
            0x0046_74e8,
            0x0046_7768,
            0,
        ];
        fakes::boundary(
            ee::s04::f_001d4cd8__generated,
            rewards_widget_a,
            39,
            &|c, seed| {
                base(c, seed, 0x001d_4cd8);
                c.bus.write32(
                    WIDGET + WIDGET_NAME,
                    hash_value(names[seed as usize % names.len()]),
                );
                c.bus.write32(MUTATE, 1);
            },
        );
    }

    // Login_OnNetEvent forwards a2 to NetFEState_HandleNetEvent (0x1a8e40),
    // which saves the payload in s1 and consumes it in callbacks. Net-options'
    // t0/t1 point at their real global fields and are recorded, not guessed.
    #[test]
    fn relogin_v31_boundary() {
        let events = [
            0xc9,
            0xd4,
            0x101,
            0x111,
            0,
            0x1_0000_00c9,
            u64::MAX,
            0x1_0000_0101,
        ];
        fakes::boundary(old_v31, new_v31, 24, &|c, seed| {
            base(c, seed, 0x001d_5138);
            c.g[A1][0] = events[seed as usize % events.len()];
            c.g[A2][0] = wide(seed + 2, 0x7fff_fffc);
            c.bus
                .write32(NET_OPTIONS + 8, [0, 1, 0x8000_0000][seed as usize / 8 % 3]);
            if seed % 2 == 0 {
                set_answer(c, 12, 0);
            }
        });
    }

    // Non-replay, no-BE and load-BE; zero/negative/clamped/wide sizes; byte-aligned
    // CRC trailers, mismatches and a noncanonical high-word CRC result.
    #[test]
    fn memcard_read_chunk_boundary() {
        fakes::boundary_mapped(
            old_read_chunk,
            new_read_chunk,
            96,
            &|c, seed| {
                base(c, seed, 0x001d_5c28);
                c.g[A0][0] = [0, u64::MAX, 1, 0x4000, 0x4001, 0x1_0000_0001][seed as usize % 6];
                c.bus
                    .write32(STATE + MC_TYPE, if seed % 8 == 0 { 0 } else { 1 });
                c.bus.write32(STATE + MC_LOAD_BE, seed / 6 % 2);
                let buffer = BUFFER + seed / 12 % 4;
                c.bus.write32(STATE + MC_CURSOR, buffer);
                for (i, byte) in 0x8123_4567u32.to_le_bytes().into_iter().enumerate() {
                    c.bus.write8(buffer + 8 + i as u32, byte);
                }
                if seed / 24 % 2 != 0 {
                    set_answer(c, 67, 0x8123_4567);
                }
            },
            read_chunk_contract,
            &[],
        );
    }

    // Collectibles, big challenges, earnings, and table-selected track medals.
    // Compare kind/challenge as whole ABI words, calculate only the table offset
    // as wrapping words, and forward the signed byte pair including consumed t0.
    #[test]
    fn trophy_query_reward_boundary() {
        fakes::boundary(old_query, new_query, 48, &|c, seed| {
            base(c, seed, 0x001c_ed90);
            c.g[A0][0] = wide(seed, 2);
            c.g[A1][0] = wide(seed + 1, 3);
            c.g[A2][0] = wide(seed + 2, seed % 3);
            c.g[A3][0] = [0, 1, 2, 3, u64::MAX, 0x1_0000_0002][seed as usize % 6];
            c.g[T0][0] = [0, 1, 0x1_0000_0000, 0x1_0000_0001][seed as usize / 6 % 4];
            let offset = (c.g[A2][0] as u32)
                .wrapping_mul(40)
                .wrapping_add((c.g[A3][0] as u32).wrapping_mul(10))
                .wrapping_add((c.g[T0][0] as u32).wrapping_mul(2));
            c.bus.write8(MEDALS.wrapping_add(offset), 0x80 + seed as u8);
            c.bus.write8(
                MEDALS.wrapping_add(offset).wrapping_add(1),
                0xf0 - seed as u8,
            );
        });
    }
}

/// Boundary tests of the n37 list D rewrites against their generated twins. The old side runs the
/// real formatter chains folded (`fakes::fold`: `UStr_Sprintf`, `UStr_SprintfAsciiFmt_2`,
/// `sprintf`, `fptodp`; their RAM effect stays in the diff); the typed side formats natively. The
/// old widening helpers (`MCManager_GetSaveTypeTag`, `GetProductCode`, `UStr_FromAscii`) and the
/// real `UIText_SetWideString` chain run for real on the old side and their entries are dropped by
/// `map`: the typed side does the same work in Rust (the text setter's outside calls, the dirty and
/// style slots, `FreeText`, the allocation and `CountLines`, stay faked and compared).
#[cfg(test)]
mod n37_tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1};
    use std::ptr::addr_of_mut;

    const BASE: u32 = 0x0118_0000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x4e31_3737;
    const COUNT: u32 = BASE + 4;
    const UNWIND: u32 = BASE + 8;
    const ANSWERS: u32 = BASE + 0x40;
    const JOURNAL: u32 = BASE + 0x200;
    const APP: u32 = BASE + 0x1000;
    const LOCALE: u32 = BASE + 0x1100;
    const TABLE: u32 = BASE + 0x1200;
    const WIDGET: u32 = BASE + 0x2000;
    const WIDGET_TABLE: u32 = BASE + 0x2400;
    const TEXT: u32 = BASE + 0x3000;
    const FORMATS: u32 = BASE + 0x4000;
    const PRICES: u32 = BASE + 0x5000;
    const MANAGER_OBJECT: u32 = BASE + 0x6000;
    const STATE: u32 = BASE + 0x7000;
    const REENT: u32 = BASE + 0x8000;
    const SLOT_LOCALE: u32 = fakes::FAKE + 0x10;
    const SLOT_DIRTY: u32 = fakes::FAKE + 0x20;
    const SLOT_STYLE: u32 = fakes::FAKE + 0x30;
    const SLOT_POPUP: u32 = fakes::FAKE + 0x40;
    const REENT_PTR: u32 = 0x0045_4944;
    const MB_LEN: u32 = 0x0045_5140;
    /// `vfprintf_FloatToStr`'s digit buffer and the two buffered-write iov blocks: statics only
    /// the old `sprintf` chain writes.
    const OLD_PRINTF_STATICS: std::ops::Range<u32> = 0x0052_adf0..0x0052_afa0;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | [0, 0x8765_4321_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3]
    }

    fn answer_index(target: u32) -> Option<u32> {
        Some(match target {
            0x0019_8af0 => 0,
            0x0015_3390 => 1,
            0x0015_3688 => 2,
            0x0015_4368 => 3,
            0x0015_44d0 => 4,
            0x0015_8960 => 5,
            0x0031_7e30 => 6,
            0x003a_0b90 => 7,
            0x0022_7f80 => 8,
            SLOT_LOCALE => 9,
            _ => return None,
        })
    }

    /// A fake callee: counted, answered from the fixture, and (at the seed's index) unwinding.
    /// `GetTrackHighScore`'s fifth argument is journalled in RAM: the boundary record keeps
    /// only `a0..a3`.
    fn fake_body(c: &mut Cpu, target: u32) {
        let t0 = c.g[T0][0];
        let n = c.bus.read32(COUNT);
        assert!(n < 64);
        c.bus.write32(COUNT, n + 1);
        if target == 0x0015_8960 {
            c.bus.write64(JOURNAL + 8 * n, t0);
        }
        fakes::fake_call(c, target);
        if let Some(k) = answer_index(target) {
            c.g[V0][0] = c.bus.read64(ANSWERS + 8 * k);
        }
        if n == c.bus.read32(UNWIND) {
            c.pc = 0xdead_0000 + 4 * n;
        }
    }

    fn miss(c: &mut Cpu, target: u32) {
        fake_body(c, target);
    }

    macro_rules! fakes_table {
        ($($kind:ident $name:ident $shard:ident $slot:ident $generated:ident $target:expr;)*) => {
            $(fakes_table!(@one $kind $name $shard $generated $target);)*
            fn install() {
                $(fakes::hook(
                    addr_of_mut!(ee::$shard::$slot),
                    $name,
                    fakes::prev_cell($name),
                );)*
            }
        };
        (@one fake $name:ident $shard:ident $generated:ident $target:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$generated);
                }
                fake_body(c, $target);
            }
        };
        (@one fold $name:ident $shard:ident $generated:ident $target:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$generated);
                }
                fakes::fold(c, ee::$shard::$generated);
            }
        };
    }

    fakes_table! {
        fake get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated 0x0014_dc80;
        fake get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 0x0014_dd58;
        fake money s01 OVERRIDE_001509C0 f_001509c0__generated 0x0015_09c0;
        fake collect_total s01 OVERRIDE_00153390 f_00153390__generated 0x0015_3390;
        fake collect_current s01 OVERRIDE_00153688 f_00153688__generated 0x0015_3688;
        fake mission_count s01 OVERRIDE_00154368 f_00154368__generated 0x0015_4368;
        fake missions_done s01 OVERRIDE_001544D0 f_001544d0__generated 0x0015_44d0;
        fake high_score s01 OVERRIDE_00158960 f_00158960__generated 0x0015_8960;
        fake system_size s01 OVERRIDE_00152948 f_00152948__generated 0x0015_2948;
        fake profile_size s01 OVERRIDE_00152BA8 f_00152ba8__generated 0x0015_2ba8;
        fake dollar_string s03 OVERRIDE_00198AF0 f_00198af0__generated 0x0019_8af0;
        fake str_hash s10 OVERRIDE_00317670 f_00317670__generated 0x0031_7670;
        fake allocate s10 OVERRIDE_00317E30 f_00317e30__generated 0x0031_7e30;
        fake free_text s13 OVERRIDE_003A0B38 f_003a0b38__generated 0x003a_0b38;
        fake count_lines s13 OVERRIDE_003A0B90 f_003a0b90__generated 0x003a_0b90;
        fake get_manager s05 OVERRIDE_00227F80 f_00227f80__generated 0x0022_7f80;
        fake register_callbacks s06 OVERRIDE_0023D5A8 f_0023d5a8__generated 0x0023_d5a8;
        fake set_size_a s06 OVERRIDE_0023CC58 f_0023cc58__generated 0x0023_cc58;
        fake set_size_b s06 OVERRIDE_0023CAA0 f_0023caa0__generated 0x0023_caa0;
        fake set_kind s06 OVERRIDE_0023C8F0 f_0023c8f0__generated 0x0023_c8f0;
        fake set_string s13 OVERRIDE_003A0C50 f_003a0c50__generated 0x003a_0c50;
        fake set_text_id s13 OVERRIDE_003A1000 f_003a1000__generated 0x003a_1000;
        fake track_name s01 OVERRIDE_00144C60 f_00144c60__generated 0x0014_4c60;
        fake settings_start s06 OVERRIDE_002412A0 f_002412a0__generated 0x0024_12a0;
        fake begin_save s07 OVERRIDE_00270E68 f_00270e68__generated 0x0027_0e68;
        fake data_size s01 OVERRIDE_0014E048 f_0014e048__generated 0x0014_e048;
        fake write_data s01 OVERRIDE_0014E050 f_0014e050__generated 0x0014_e050;
        fake alloc_read_buffer s04 OVERRIDE_001D9948 f_001d9948__generated 0x001d_9948;
        fake build_profile s01 OVERRIDE_00152950 f_00152950__generated 0x0015_2950;
        fake write_file s06 OVERRIDE_00241000 f_00241000__generated 0x0024_1000;
        fake write_chunk s06 OVERRIDE_00241138 f_00241138__generated 0x0024_1138;
        fake free_block s10 OVERRIDE_00317E98 f_00317e98__generated 0x0031_7e98;
        fold ascii_format_2 s08 OVERRIDE_002C27C0 f_002c27c0__generated 0x002c_27c0;
        fold ustr_sprintf s08 OVERRIDE_002C26D0 f_002c26d0__generated 0x002c_26d0;
        fold narrow_sprintf s15 OVERRIDE_00417828 f_00417828__generated 0x0041_7828;
        fold float_to_double s15 OVERRIDE_00413AF8 f_00413af8__generated 0x0041_3af8;
    }

    /// The argument lanes the typed side prepares per callee; stale lanes past them, and the
    /// float lanes (the old `UStr_Sprintf` path leaves `f12` behind), are not compared.
    fn lanes(target: u32) -> Option<usize> {
        Some(match target {
            0x0014_dc80 | 0x0015_2948 | 0x0015_2ba8 => 0,
            0x0019_8af0 | 0x0031_7670 | 0x003a_0b38 | 0x003a_0b90 | 0x0022_7f80 | 0x0023_d5a8
            | 0x0024_12a0 | 0x0027_0e68 | 0x0014_e048 | 0x0031_7e98 | 0x0027_0fc0 => 1,
            0x0014_dd58 | 0x0015_3390 | 0x0015_4368 | SLOT_LOCALE | SLOT_DIRTY | SLOT_STYLE
            | 0x0023_cc58 | 0x0023_caa0 | 0x0023_c8f0 | 0x003a_0c50 | 0x003a_1000 | 0x0014_4c60
            | 0x0014_e050 | 0x001d_9948 | 0x0015_2950 => 2,
            0x0024_1138 | 0x003e_6574 => 3,
            0x0024_1000 | SLOT_POPUP => 4,
            0x0015_09c0 => 3,
            0x0015_3688 | 0x0015_44d0 | 0x0015_8960 | 0x0031_7e30 => 4,
            _ => return None,
        })
    }

    fn map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let target = record[0] as u32;
        if matches!(
            target,
            0x003a_0e90
                | 0x003a_0eb0
                | 0x003d_bca0
                | 0x003d_be20
                | 0x003d_be40
                | 0x0024_1d40
                | 0x0024_1aa0
                | 0x002c_2540
        ) {
            return fakes::Map::Drop(0);
        }
        let Some(count) = lanes(target) else {
            return fakes::Map::Keep;
        };
        let mut call = *record;
        call[1 + count..5].fill(0);
        call[5] = 0;
        call[6] = 0;
        fakes::Map::As(call)
    }

    fn put16(c: &mut Cpu, at: u32, text: &str) {
        let mut at = at;
        for unit in text.encode_utf16() {
            c.bus.write16(at, unit);
            at += 2;
        }
        c.bus.write16(at, 0);
    }

    fn put8(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (k, &byte) in bytes.iter().enumerate() {
            c.bus.write8(at + k as u32, byte);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, 0x4e31_3737_0000_0000 ^ u64::from(entry), 0);
        difftest::elf_image(c);
        install();
        c.hooks.miss = miss;
        c.pc = entry;
        for offset in (0..0x1_0000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND, u32::MAX);
        c.bus.write32(GAME_GP - APP_GLOBAL, APP);
        c.bus.write32(APP + APP_LOCALE, LOCALE);
        c.bus.write32(LOCALE + LOCALE_TABLE, TABLE);
        let delta = [0u16, 4, 0xfffc][seed as usize % 3];
        c.bus.write16(TABLE + LOCALE_STRING_SLOT, delta);
        c.bus.write32(TABLE + LOCALE_STRING_SLOT + 4, SLOT_LOCALE);
        // The text widget: the dirty (0x28) and style (0xc0) slots, a stale text id.
        c.bus.write32(WIDGET + 8, WIDGET_TABLE);
        c.bus.write16(
            WIDGET_TABLE + 0x28,
            [0u16, 8, 0xfff8][(seed / 3) as usize % 3],
        );
        c.bus.write32(WIDGET_TABLE + 0x2c, SLOT_DIRTY);
        c.bus.write16(
            WIDGET_TABLE + 0xc0,
            [0u16, 0xfff0, 16][(seed / 9) as usize % 3],
        );
        c.bus.write32(WIDGET_TABLE + 0xc4, SLOT_STYLE);
        c.bus.write32(WIDGET + 0xb0, 0x1234);
        // `sprintf`'s locale state, as `ssx3_game_sys::printf`'s own oracle sets it.
        c.bus.write32(REENT_PTR, REENT);
        c.bus.write32(REENT + 0x34, 0);
        c.bus.write32(MB_LEN, 1);
        // Fake answers every target may use.
        c.bus.write64(ANSWERS + 8 * 6, u64::from(TEXT));
        c.bus.write64(ANSWERS + 8 * 7, 1);
    }

    const KINDS: [u64; 8] = [3, 2, 2, 0, 1, 4, 0x1_0000_0003, u64::MAX];
    const NUMBERS: [u64; 7] = [0, 1, 7, 100, 0xffff_fff0, 0x1_0000_0005, u64::MAX];
    const TIMES: [u64; 10] = [
        0,
        59,
        60,
        61,
        3599,
        5999,
        123_456,
        1_006_632_967,
        0xffff_ffff,
        0x1_0000_0007,
    ];
    const PEAKS: [u64; 6] = [0, 1, 2, 3, 0x1_0000_0002, 5];
    const MONEY_LINES: [&str; 5] = ["Earned %s", "%s", "no conversion", "[%12s]", "%-8s|"];
    const COUNT_LINES: [&str; 5] = ["%d/%d", "Found %d of %d", "%d", "plain", "%5d of %-5d|"];
    const TIME_LINES: [&str; 5] = ["Time %S", "%S", "none", "[%12S]", "%-9S|"];
    const SCORE_LINES: [&str; 5] = ["Score %d", "%d", "x", "%08d", "%x"];

    fn stat_setup(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x001c_e9e0);
        // The price's `"%S"` and the clock's `mm:ss` format (own text), which the old body
        // formats into its frame buffers: on hash words the text runs over its saved `ra`.
        difftest::put_c_str(c, STAT_STRING_FORMAT, "%S");
        difftest::put_c_str(c, STAT_TIME_FORMAT, "%02.0f:%02.0f");
        let h = fakes::mix(u64::from(seed) ^ 0x3737);
        let pick = |shift: u32, n: usize| ((h >> shift) as usize) % n;
        let kind = KINDS[seed as usize % 8];
        let variant = (seed as usize / 8) % 7;
        let lines: &[&str] = match kind {
            3 => &MONEY_LINES,
            2 => &COUNT_LINES,
            0 => &TIME_LINES,
            1 => &SCORE_LINES,
            _ => &[],
        };
        let format = if variant < lines.len() {
            put16(c, FORMATS, lines[variant]);
            wide(seed, FORMATS)
        } else if variant == lines.len() {
            0
        } else {
            0x1_0000_0000
        };
        c.bus.write64(ANSWERS + 8 * 9, format);
        put8(c, PRICES, b"$12,345");
        put8(c, PRICES + 0x40, b"");
        put8(c, PRICES + 0x80, b"caf\xe9");
        let price = [PRICES, PRICES + 0x40, PRICES + 0x80, 0][pick(8, 4)];
        c.bus
            .write64(ANSWERS, if price == 0 { 0 } else { wide(seed, price) });
        for k in 1..5 {
            c.bus
                .write64(ANSWERS + 8 * k, NUMBERS[pick(12 + 4 * k as u32, 7)]);
        }
        c.bus.write64(ANSWERS + 8 * 5, TIMES[pick(40, 10)]);
        let index = match kind {
            2 => [0, 1, 5, 0x1_0000_0000, 0x8000_0000, 3][pick(20, 6)],
            _ => [0, 1, 2, 3, 4, 0x1_0000_0001][pick(20, 6)],
        };
        if seed >= 168 {
            c.bus.write32(UNWIND, (seed - 168) % 9);
        }
        c.g[A0][0] = wide(seed, WIDGET);
        c.g[A1][0] = wide(seed + 1, 1 + pick(24, 3) as u32);
        c.g[A2][0] = wide(seed + 2, 7 + pick(28, 3) as u32);
        c.g[A3][0] = PEAKS[pick(32, 6)];
        c.g[T0][0] = kind;
        c.g[T1][0] = index;
    }

    // Kinds 3, 2 (collectables and challenges), 0, 1 and two that do nothing (4, a kind with high
    // register bits, -1); per kind five localised lines (padded and justified fields, `%%`-free,
    // no conversion), a missing line and a line pointer whose low word is zero; prices (plain, empty,
    // a byte above 0x7f, null); times from 0 to 0xffffffff (minutes past the 24-bit float range
    // truncate), peaks with high bits, and every call unwinding in turn. Not reached: a line the
    // formatter faults on or whose conversions do not match its arguments (the typed side halts).
    #[test]
    fn set_event_stat_text_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001ce9e0__generated,
            set_event_stat_text_a,
            224,
            &stat_setup,
            map,
            &[OLD_PRINTF_STATICS],
        );
    }

    const MODES: [u64; 8] = [
        0,
        1,
        2,
        3,
        0x1_0000_0002,
        u64::MAX,
        0x8000_0001,
        0x1_0000_0001,
    ];

    fn save_name_parts(c: &mut Cpu) {
        for (at, word) in [
            (PRODUCT_CODE, "TEST-PRODUCT"),
            (SAVE_TAG_NEW, "New"),
            (SAVE_TAG_CURRENT, "Now"),
            (SAVE_TAG_OTHER, "Alt"),
        ] {
            difftest::put_c_str(c, at, word);
        }
    }

    fn callbacks_setup(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x001d_5488);
        save_name_parts(c);
        difftest::put_c_str(c, SAVE_NAME_FORMAT, "%s-%s*");
        for offset in (0..0x230).step_by(4) {
            c.bus.write32(
                STATE + offset,
                fakes::mix(u64::from(seed) << 16 ^ u64::from(offset)) as u32,
            );
        }
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(
                MANAGER_OBJECT + offset,
                fakes::mix(u64::from(seed) << 24 ^ u64::from(offset) ^ 0x55) as u32,
            );
        }
        c.bus.write32(MANAGER_OBJECT + 0xb4, (seed / 8) % 3);
        c.bus.write64(ANSWERS + 8 * 8, wide(seed, MANAGER_OBJECT));
        if seed >= 40 {
            c.bus.write32(UNWIND, (seed - 40) % 9);
        }
        c.g[A0][0] = wide(seed, STATE);
        c.g[A1][0] = MODES[seed as usize % 8];
    }

    // Modes 2, 1 and the rest (profile sizes), including high register bits and a mode whose
    // low word is 2; the three save-type tags of the manager's mode (0, 1, 2); the whole card state
    // and manager object start random, so every cleared word and callback slot is observed; every
    // call unwinding in turn. Not reached: a manager mode outside 0..=2 (the old tag buffer is
    // uninitialised stack; the typed side halts).
    #[test]
    fn install_callbacks_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001d5488__generated,
            install_callbacks_a,
            64,
            &callbacks_setup,
            map,
            &[],
        );
    }

    // ----------------------------------------------------------------------- n47 list f5b

    const GAME_OBJECT: u32 = BASE + 0x7400;
    const POPUP_TABLE: u32 = BASE + 0x7800;
    const REPLAY: u32 = BASE + 0x9000;
    const SAVE_BUFFER: u32 = BASE + 0xa000;
    const REPLAY_SOURCE: u32 = BASE + 0x2_0000;
    const REPLAY_BLOCK: u32 = BASE + 0x3_0000;

    /// The old body's text callees that the typed side replaces (the slot name, the status line,
    /// the string copy), and `Replay_WriteSaveBlock` itself (the typed side runs its owned core:
    /// the flush and copy it calls are the same real code on both sides and stay compared).
    fn map47(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            0x0024_1dc8 | 0x0024_1e18 | 0x002c_2508 | 0x002c_24d0 | 0x0027_10a8 => {
                fakes::Map::Drop(0)
            }
            _ => map(c, record),
        }
    }

    /// The game's app object (`+0x84` the replay holder, `+0x28` the replay) and the card state.
    fn card_wiring(c: &mut Cpu, seed: u32) {
        c.bus.write32(APP + 0x84, GAME_OBJECT);
        c.bus.write32(GAME_OBJECT + 0x28, REPLAY);
        c.bus.write32(GAME_GP - MEMCARD_GLOBAL, STATE);
        c.bus.write64(ANSWERS + 8 * 8, wide(seed, MANAGER_OBJECT));
        // The card state's popup slot: `{ delta; target }` at `+0x120`.
        c.bus.write32(STATE + VTABLE, POPUP_TABLE);
        c.bus.write16(
            POPUP_TABLE + 0x120,
            [0u16, 8, 0xfff8][(seed / 7) as usize % 3],
        );
        c.bus.write32(POPUP_TABLE + 0x124, SLOT_POPUP);
        c.bus.write32(STATE + 0x1d4, SAVE_BUFFER);
    }

    const STATUS_FORMATS: [&str; 5] = ["%s", "[%s]", "Memory card %s", "none", ">%s<"];
    const MANAGER_STATES: [u32; 36] = [
        0x1f,
        0x21,
        0x20,
        0x22,
        0x31,
        0x32,
        0x33,
        0x35,
        0x36,
        0x34,
        2,
        3,
        6,
        0,
        1,
        4,
        5,
        0x30,
        0x37,
        0x1e,
        0x23,
        7,
        0xd,
        0xf,
        0x10,
        0x11,
        0x12,
        0xa,
        0xb,
        0x27,
        0x28,
        0x19,
        0x1a,
        0x2c,
        0x1d,
        u32::MAX,
    ];

    fn event_name_setup(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x001c_e758);
        // The peaks' rival-time formats (own text), widened into the old frame's buffer: on hash
        // words they run over its saved `ra`.
        for (k, &at) in NAME_RIVAL_TIME_FORMATS.iter().enumerate() {
            difftest::put_c_str(c, at, &format!("Peak{} %s", k + 1));
        }
        let h = fakes::mix(u64::from(seed) ^ 0x4e47_4e41);
        let pick = |shift: u32, n: usize| ((h >> shift) as usize) % n;
        let kind = [
            0u64,
            1,
            2,
            3,
            4,
            0x1_0000_0003,
            0x1_0000_0002,
            7,
            0,
            1,
            u64::MAX,
        ][pick(0, 11)];
        let medal = [
            4i8, 4, 4, 5, 5, 6, 7, 8, 9, 10, 11, 0, 1, 3, 12, 0x7f, -128, -1,
        ][pick(8, 18)];
        // A type-4 entry with a peak outside 0..=2 leaves the old format buffer uninitialised
        // (the typed side halts): not exercised.
        let peak = if medal == 4 {
            [0u64, 1, 2][pick(16, 3)]
        } else {
            [0, 1, 2, 3, 0x1_0000_0001, u64::MAX, 5][pick(16, 7)]
        };
        let index = [0u64, 1, 2, 3, 0x1_0000_0000, 0x8000_0000][pick(20, 6)];
        let entry = MEDALS
            .wrapping_add((peak as u32).wrapping_mul(40))
            .wrapping_add((kind as u32).wrapping_mul(10))
            .wrapping_add((index as u32) << 1);
        c.bus.write8(entry, medal as u8);
        c.bus.write8(
            entry.wrapping_add(1),
            [0u8, 1, 5, 0x7f, 0x80, 0xff][pick(24, 6)],
        );
        let race = ["RACE", "", "Race", "a longer race caption", "%d %s"][pick(28, 5)];
        put16(c, FORMATS, race);
        let caps = [
            wide(seed, FORMATS),
            wide(seed + 1, FORMATS),
            0,
            0x1_0000_0000,
        ][pick(32, 4)];
        c.bus.write64(ANSWERS + 8 * 9, caps);
        if seed >= 192 {
            c.bus.write32(UNWIND, (seed - 192) % 9);
        }
        c.g[A0][0] = wide(seed, WIDGET);
        c.g[A1][0] = peak;
        c.g[A2][0] = kind;
        c.g[A3][0] = index;
    }

    // Kinds 3 and 2 (index zero and not, including a high-bit index), and the medals table's
    // types 4 (all three peaks, the race caption present, empty, a `%d %s` text, a null pointer
    // and a pointer whose low word is zero), 5 (three peaks, and peaks that match none), 6 to 11
    // and the location-name types (0, 1, 3, 12, 0x7f, -128, -1) with tracks above 0x7f; kinds
    // with high register bits and -1; every call unwinding in turn. Not reached: a type-4 entry
    // with a peak outside 0..=2 (the old format buffer is uninitialised stack; the typed side
    // halts).
    #[test]
    fn set_event_name_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001ce758__generated,
            set_event_name_a,
            288,
            &event_name_setup,
            map47,
            &[OLD_PRINTF_STATICS],
        );
    }

    fn save_data_setup(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x001d_59a0);
        save_name_parts(c);
        difftest::put_c_str(c, SAVE_TITLE_FORMAT, "%s-%s%04d");
        difftest::put_c_str(c, 0x004a_29e8, "");
        difftest::put_c_str(c, 0x004a_2c28, "%d");
        card_wiring(c, seed);
        let h = fakes::mix(u64::from(seed) ^ 0x4e47_5344);
        let pick = |shift: u32, n: usize| ((h >> shift) as usize) % n;
        let mode = [2u32, 1, 0, 3, 1, 2, 0xffff_ffff, 0][seed as usize % 8];
        c.bus.write32(STATE + MC_TYPE, mode);
        c.bus.write32(STATE + MC_PLAYER, h as u32);
        c.bus
            .write32(STATE + MC_STATUS_POPUP, [0u32, 0, 1][pick(8, 3)]);
        c.bus
            .write32(STATE + MC_AUTOSAVE, [0u32, 0, 0, 1][pick(12, 4)]);
        c.bus.write32(STATE + MC_POPUP_TYPE, 0x5555);
        c.bus.write32(
            MANAGER_OBJECT + MANAGER_FILE_CURSOR,
            [0u32, 1, 9, 98, 0xffff_ffff, 12345][pick(16, 6)],
        );
        c.bus.write32(
            MANAGER_OBJECT + 0x130,
            MANAGER_STATES[(seed as usize / 8) % MANAGER_STATES.len()],
        );
        c.bus.write32(
            MANAGER_OBJECT + 0x428,
            [0u32, 1, 5, 99, u32::MAX][pick(20, 5)],
        );
        let format = (seed as usize / 3) % STATUS_FORMATS.len();
        put16(c, FORMATS, STATUS_FORMATS[format]);
        c.bus.write64(ANSWERS + 8 * 9, wide(seed, FORMATS));
        if seed >= 288 {
            c.bus.write32(UNWIND, (seed - 288) % 24);
        }
    }

    // Card types 2 (settings), 1 (replay: the replay read buffer, the title with the file
    // number), 0, 3 and -1 (profile), each with the popup raised (state 0x16, the message in the
    // heap buffer, the popup slot with its delta, the flag set, the buffer freed) and with it
    // skipped (a popup up or autosave on); every manager state of the status line (checking,
    // no card, formatting, saving, loading, deleting, the empty line); file numbers up to the
    // wrap; every call unwinding in turn.
    #[test]
    fn write_save_data_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001d59a0__generated,
            write_save_data_a,
            432,
            &save_data_setup,
            map47,
            // The old body's real status-line formatter runs below the fixture's frame window:
            // its deeper callee frames are scratch the typed side's owned text never lays out.
            &[
                OLD_PRINTF_STATICS,
                difftest::SP - 0x2000..difftest::SP - 0x1000,
            ],
        );
    }

    fn replay_block_setup(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x001d_5d78);
        card_wiring(c, seed);
        let mode = if seed % 5 == 0 {
            [0u32, 2, 0xffff_ffff][(seed / 5) as usize % 3]
        } else {
            1
        };
        c.bus.write32(STATE + MC_TYPE, mode);
        for k in 0..0x4000u32 {
            c.bus
                .write8(REPLAY_SOURCE + k, (k as u8).wrapping_mul(7) ^ seed as u8);
        }
        let (state, source, left) = match (seed / 5) % 6 {
            // The last state: nothing is written.
            0 => (0xb, 0, 0),
            // Advance: the state moves to the last one at once; nothing used.
            1 => (10, 0, 0),
            // Past the last state: the flush fills the block.
            2 => (12, REPLAY_SOURCE, 0x4000),
            3 => (0x8000_0000, REPLAY_SOURCE, 0x6000),
            // The last state with data pending: still nothing.
            4 => (0xb, REPLAY_SOURCE, 0x100),
            // A partial flush, then the advance finishes the block.
            _ => (10, REPLAY_SOURCE, 0x100),
        };
        c.bus.write32(REPLAY + 0x638, state);
        c.bus.write32(REPLAY + 0x63c, REPLAY_BLOCK);
        c.bus.write32(REPLAY + 0x644, source);
        c.bus.write32(REPLAY + 0x648, left);
        c.bus
            .write32(REPLAY + 0x64c, fakes::mix(u64::from(seed)) as u32);
        c.bus.write32(REPLAY + 0x650, 0);
        if seed >= 96 {
            c.bus.write32(UNWIND, (seed - 96) % 6);
        }
        c.g[A0][0] = wide(seed, 0x1234);
    }

    // Card type 1 with the replay in every state the loop can leave without a step (finished,
    // advancing, past the end with a full block, partial flush then advance, finished with data
    // pending), the block's size 0, 0x100 and 0x4000; the other card types (nothing); every call
    // unwinding in turn. Not reached: the replay's per-state steps (the replay crate's own test
    // covers them).
    #[test]
    fn write_replay_save_block_boundary() {
        fakes::boundary_mapped(
            ee::s04::f_001d5d78__generated,
            write_replay_save_block_a,
            144,
            &replay_block_setup,
            map47,
            &[],
        );
    }

    /// What the calls of a run saw: each call's target and `a0`.
    fn call_log(c: &mut Cpu) -> Vec<(u32, u32)> {
        let n = c.bus.read32(fakes::LOG_COUNT);
        (0..n)
            .map(|i| {
                let at = fakes::LOG_START + 0x220 * i;
                (c.bus.read32(at), c.bus.read64(at + 0x10 + 16 * 4) as u32)
            })
            .collect()
    }

    /// One run with the replay behind the game module either in its block, or live in the typed
    /// module while the block holds a stale pointer.
    fn replay_run(
        setup: fn(&mut Cpu, u32),
        seed: u32,
        entry: fn(&mut Cpu),
        stale: bool,
    ) -> (Vec<(u32, u32)>, u32) {
        let mut c = difftest::fresh();
        setup(&mut c, seed);
        if stale {
            c.bus.write32(GAME_OBJECT + 0x28, BASE + 0xb000);
            c.object::<GameModule>(GAME_OBJECT).replay = REPLAY;
        }
        entry(&mut c);
        let v0 = c.g[V0][0] as u32;
        (call_log(&mut c), v0)
    }

    // The replay is read from the live game module, not from its stale block: the calls and the
    // result match a run whose block is right. (Card type 1: seed 1; the replay is saved in the
    // block loop: seed 11.)
    #[test]
    fn write_save_data_reads_live_game_module() {
        let truth = replay_run(save_data_setup, 1, write_save_data_a, false);
        assert!(truth.0.iter().any(|&(_, a0)| a0 == REPLAY));
        assert_eq!(
            replay_run(save_data_setup, 1, write_save_data_a, true),
            truth
        );
    }

    #[test]
    fn write_replay_save_block_reads_live_game_module() {
        let truth = replay_run(replay_block_setup, 11, write_replay_save_block_a, false);
        assert!(!truth.0.is_empty());
        assert_eq!(
            replay_run(replay_block_setup, 11, write_replay_save_block_a, true),
            truth
        );
    }
}
