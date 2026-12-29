//! Character selection, live menu widgets and owned preview values.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::festatecharsetup::Quaternion;
use crate::preview_support::{self, PreviewTransform};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;
use ssx3_game_util::math_sincos::{quarter_turns, sin_cos};

mod state {
    pub const VTABLE: u32 = 8;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    pub const PLAYER: u32 = 0x44;
    pub const PAD: u32 = 0x14;
    pub const ALT_CHARACTER: u32 = 0x4c;
    pub const FLAGS: u32 = 0x1c;
    pub const ZOOM: u32 = 0x58;
    pub const PITCH: u32 = 0x5c;
    pub const YAW: u32 = 0x60;
    pub const FIRST_FRAME: u32 = 0x80;
    pub const PREVIEW_ANIMATION_CHANGED: u32 = 0x54;
    pub const OUTFIT_ITEMS: u32 = 0x54;
    pub const OUTFIT_OWNER: u32 = 0x6c;
    pub const OUTFIT_LIMIT: u32 = 0x78;
    pub const OUTFIT_VALUES: u32 = 0xf4;
    pub const OUTFIT_NEXT: u32 = 0x48;
    pub const OUTFIT_PREVIOUS: u32 = 0x4c;
    pub const OUTFIT_DESCRIPTION: u32 = 0x50;
    pub const OUTFIT_CHOSEN: u32 = 0x70;
    pub const OUTFIT_ACCEPTED: u32 = 0x74;
    pub const OUTFIT_CHARACTERS: u32 = 0x7c;
    pub const OUTFIT_DESCRIPTIONS: u32 = 0x16c;
}

const ITEM_RESOURCE_ID: u32 = 0x78;
const ITEM_VALUE: u32 = 0x7c;
const ITEM_SELECTION: u32 = 0x98;
const WIDGET_HASH: u32 = 0x38;
const WIDGET_FLAGS: u32 = 0x14;
const WIDGET_ID: u32 = 0x18;
const WIDGET_VTABLE: u32 = 8;
const WIDGET_VISIBLE_SLOT: u32 = 0x48;
const CHARACTER_ORDER: u32 = 0x0044_0f68;
const CHARACTER_KEY: u32 = 0x004a_13a0;
const GET_CHARACTER_NAME: u32 = 0x0014_eec8;
const SET_STRING: u32 = 0x003a_0c50;
const SET_TEXT_ID: u32 = 0x003a_1000;
const FIND_WIDGET: u32 = 0x0039_d860;
const SET_SELECTION: u32 = 0x0039_b960;
const REQUEST_CHARACTER: u32 = 0x001a_0508;
const BASE_ACTIVATE: u32 = 0x0039_e4c0;
const RIDER_KIND: u32 = 0;
const RIDER_ANIMATION: u32 = 0x0c;
const RIDER_MODELS: u32 = 0xcb4;
const RIDER_TEXTURES: u32 = 0xcb8;
const RIDER_ANIMATION_PENDING: u32 = 0xccc;
const PREVIEW_AXES: [u32; 3] = [0x004f_f140, 0x004f_f150, 0x004f_f160];
const PREVIEW_DEGREES_SCALE: i32 = -0x5a14;
const BOARD_HEIGHT: i32 = -0x5a10;
const RESET_ANIMATION: u32 = 0x0031_1a50;
const PLAY_ANIMATION: u32 = 0x0031_28e8;
const RIDER_SELECTED: u32 = 0xc20;
const RIDER_SELECTION_TIME: u32 = 0xc1c;
const SET_PLAYER_PAD: u32 = 0x0014_72c8;
const SET_CHARACTER: u32 = 0x0014_7448;
const SET_ALT_CHARACTER: u32 = 0x0014_74a8;
const SET_PAD_MASK: u32 = 0x001a_1cb8;
const ALLOC: u32 = 0x0031_7d70;
const OPTIONS_CTOR: u32 = 0x0018_87a0;
const PROFILE_LOAD_CTOR: u32 = 0x0018_eca0;
const SWITCH_STATE: u32 = 0x0039_f400;
const PUSH_SPECIAL: u32 = 0x0039_f320;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STACK: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const NEXT_STATE_SLOT: u32 = 0x20;
const PREVIOUS_STATE_SLOT: u32 = 0x28;
const INTERFACE_VTABLE: u32 = 0x0c;
const INTERFACE_COMMIT_SLOT: u32 = 8;
const SET_MENU_COUNT: u32 = 0x0039_b760;
const POP_STATE: u32 = 0x0039_f190;
const CHEAT_ITEM_NAMES: u32 = 0x0044_0fa0;
const WIDGET_ENABLED_SLOT: u32 = 0x40;
const SELECTED_SIZE: u32 = 0x004c_66b8;
const NORMAL_SIZE: u32 = 0x004c_66a8;
const ATTRIBUTE_NAMES: u32 = 0x0045_d6e0;
const ATTRIBUTE_BAR_NAMES: u32 = 0x004a_13a8;
const TOTAL_ATTRIBUTE_NAME: u32 = 0x0045_d6f0;
const TOTAL_ATTRIBUTE_BAR: u32 = 0x004a_13b8;
const ATTRIBUTE_SCALE: i32 = -0x5a1c;
const TOTAL_ATTRIBUTE_SCALE: i32 = -0x5a18;
const ATTRIBUTE_FORMAT: i32 = -0x1d40;
const EXTEND_FLOAT: u32 = 0x0041_3af8;
const PLAY_VALUE: u32 = 0x0039_c428;
const ITEM_PLAYBACK_FLAGS: u32 = 0x80;
const ATTRIBUTE_QUERIES: [u32; 7] = [
    0x0014_8bc8,
    0x0014_8c68,
    0x0014_8b78,
    0x0014_8cb8,
    0x0014_8d58,
    0x0014_8d08,
    0x0014_8c18,
];
const APP_GLOBAL: i32 = -0x848;
const APP_FRONT_END: u32 = 0x7c;
const FRONT_END_CAMERA: u32 = 0x10;
const FRONT_END_RIDERS: u32 = 0xb0;
const FOV_GLOBAL: i32 = -0x5a28;
const GAME_PATH: u32 = 0x0053_5c11;
const HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const GET_LIBRARY: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_CHARACTER: u32 = 0x0014_7488;
const GET_PREVIEW: u32 = 0x001a_0548;
const SET_VISIBLE: u32 = 0x0019_e538;
const BASE_SHUTDOWN: u32 = 0x0039_e4a0;
const BASE_UPDATE: u32 = 0x0039_e510;
const BASE_DTOR: u32 = 0x0039_e390;
const BASE_RENDER: u32 = 0x0039_e6b8;
const UPDATE_ATTRIBUTES: u32 = 0x0018_1bd0;
const UPDATE_PREVIEW: u32 = 0x0018_1ef0;
const APPLY_OUTFIT: u32 = 0x0018_2870;
const CHAR_SELECT_TABLE: u32 = 0x0046_d0d0;
const SCREEN_NAME: u32 = 0x0045_d600;
const CHEAT_SCREEN_NAME: u32 = 0x0045_d780;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn pointer(object: u64, offset: u32) -> u64 {
    sx(field(object, offset))
}

fn global(c: &Cpu, offset: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(offset as u32)
}

fn front_end(c: &mut Cpu) -> u64 {
    let app = c.lw(global(c, APP_GLOBAL));
    c.lw(field(app, APP_FRONT_END))
}

fn player(c: &mut Cpu, this: u64) -> u64 {
    c.lb(field(this, state::PLAYER))
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    for (i, &argument) in arguments.iter().enumerate().skip(4) {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn method(c: &mut Cpu, object: u64, table_offset: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, table_offset)) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (pointer(object, delta), target)
}

fn create_screen(c: &mut Cpu, this: u64, name: u32) -> Flow {
    let engine = c.lw(field(this, state::ENGINE));
    let hash = call(c, HASH, &[name as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, state::SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    Ok(())
}

/// Held prototype: the 0x176da8 camera-destructor a2/a3 continuation is unproved.
pub fn init(c: &mut Cpu, this: u64) -> Flow {
    create_screen(c, this, SCREEN_NAME)?;
    let manager = front_end(c);
    ssx3_game_camera::camera::preview::snap_to_default_chase_view(
        c,
        field(manager, FRONT_END_CAMERA),
        [VuF32::ZERO, VuF32::from_f32(200.0), VuF32::ZERO, VuF32::ONE],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    )?;
    let fov = c.lwu(global(c, FOV_GLOBAL));
    ssx3_game_base::race::camera_base(c, field(manager, FRONT_END_CAMERA), |cam| {
        cam.fov = fov as u32
    });
    let manager = front_end(c);
    let index = player(c, this);
    let preview = call(c, GET_PREVIEW, &[pointer(manager, FRONT_END_RIDERS), index])?;
    call(c, SET_VISIBLE, &[preview, 0])?;
    c.sw(field(this, state::FIRST_FRAME), 1);
    c.sw(field(this, state::PITCH), 0xbf80_0000);
    c.sw(field(this, state::YAW), 0);
    c.sw(field(this, state::ZOOM), 0);
    Ok(())
}

/// Held prototype: GetInterface a3 and base-shutdown a1/a3 are unqualified.
pub fn shutdown(c: &mut Cpu, this: u64) -> Flow {
    let library = call(c, GET_LIBRARY, &[])?;
    call(c, GET_INTERFACE, &[library, 0])?;
    let manager = front_end(c);
    if manager != 0 && c.lb(GAME_PATH) != 0 {
        let index = player(c, this);
        let preview = call(c, GET_PREVIEW, &[pointer(manager, FRONT_END_RIDERS), index])?;
        call(c, SET_VISIBLE, &[preview, 0])?;
    }
    call(c, BASE_SHUTDOWN, &[this])?;
    Ok(())
}

/// Held prototype: GetInterface a3 survives into unresolved real callbacks.
pub fn transition_in(c: &mut Cpu, this: u64, active: u64) -> Result<u64, Unwound> {
    if active != 0 {
        let library = call(c, GET_LIBRARY, &[])?;
        let interface = call(c, GET_INTERFACE, &[library, 1])?;
        let index = player(c, this);
        let character = call(c, GET_CHARACTER, &[interface, index])? as i8 as i64 as u64;
        let index = player(c, this);
        call(c, UPDATE_ATTRIBUTES, &[this, index, character])?;
    }
    Ok(0)
}

/// Held prototype: its 0x181ef0 a3 certificate depends on the held native preview.
pub fn update(c: &mut Cpu, this: u64) -> Flow {
    call(c, UPDATE_PREVIEW, &[this])?;
    call(c, BASE_UPDATE, &[this])?;
    Ok(())
}

fn pad_call(c: &mut Cpu, pad: u64, slot: u32) -> Result<u64, Unwound> {
    let (receiver, target) = method(c, pad, 8, slot);
    call(c, target, &[receiver])
}

fn pad_axis(c: &mut Cpu, pad: u64, slot: u32) -> Result<FpuF32, Unwound> {
    pad_call(c, pad, slot)?;
    Ok(FpuF32(c.f[0]))
}

pub fn handle_input(c: &mut Cpu, this: u64, pad: u64) -> Result<u64, Unwound> {
    let mut changed = false;
    if pad_call(c, pad, 0x118)? != 0 {
        let axis = pad_axis(c, pad, 0x130)?;
        let hz = ssx3_game_base::tick::rate(c);
        let step = if hz == 60 {
            FpuF32::from_f32(3.0)
        } else {
            FpuF32::from_f32(3.0 * (60.0 / hz as f32))
        };
        let mut yaw = FpuF32(c.lwu(field(this, state::YAW)) as u32) + axis * step;
        let turn = FpuF32::from_f32(360.0);
        c.sw(field(this, state::YAW), yaw.0 as u64);
        while turn.le(yaw) {
            let next = yaw - turn;
            if next == yaw {
                (c.hooks.fatal)(c, 0x0018_1450, "character preview yaw cannot be reduced");
                return Err(Unwound);
            }
            yaw = next;
        }
        c.sw(field(this, state::YAW), yaw.0 as u64);
        while yaw.lt(FpuF32::ZERO) {
            let next = yaw + turn;
            if next == yaw {
                (c.hooks.fatal)(c, 0x0018_1450, "character preview yaw cannot be increased");
                return Err(Unwound);
            }
            yaw = next;
        }
        c.sw(field(this, state::YAW), yaw.0 as u64);
        changed = true;
    }
    if pad_call(c, pad, 0x108)? != 0 {
        let axis = pad_axis(c, pad, 0x120)?;
        let step = FpuF32(c.lwu(global(c, -0x5a24)) as u32);
        let zoom = FpuF32(c.lwu(field(this, state::ZOOM)) as u32) + axis * step;
        let zoom = if FpuF32::ZERO.le(zoom) {
            zoom.min(FpuF32::ONE)
        } else {
            FpuF32::ZERO
        };
        c.sw(field(this, state::ZOOM), zoom.0 as u64);
        changed = true;
    }
    if pad_call(c, pad, 0x110)? != 0 {
        let axis = pad_axis(c, pad, 0x128)?;
        let step = FpuF32(c.lwu(global(c, -0x5a20)) as u32);
        let pitch = FpuF32(c.lwu(field(this, state::PITCH)) as u32) + axis * step;
        let minimum = FpuF32::from_f32(-1.0);
        let pitch = if minimum.le(pitch) {
            pitch.min(FpuF32::ONE)
        } else {
            minimum
        };
        c.sw(field(this, state::PITCH), pitch.0 as u64);
        changed = true;
    }
    Ok(changed as u64)
}

pub fn cheat_init(c: &mut Cpu, this: u64) -> Flow {
    create_screen(c, this, CHEAT_SCREEN_NAME)
}

pub fn cheat_on_widget_notify(
    c: &mut Cpu,
    this: u64,
    message: u64,
    value: u64,
) -> Result<u64, Unwound> {
    match message {
        1 => Ok(((value as i64) < c.lw(field(this, state::OUTFIT_LIMIT)) as i64) as u64),
        5 => {
            call(c, APPLY_OUTFIT, &[this])?;
            Ok(0x101)
        }
        7..=9 => Ok(0x100),
        _ => Ok(0x101),
    }
}

pub fn cheat_apply_outfit(c: &mut Cpu, this: u64) -> Flow {
    let owner = c.lw(field(this, state::OUTFIT_OWNER));
    let index = c.lbu(field(owner, ITEM_SELECTION)) as u32;
    let mut values = field(this, state::OUTFIT_VALUES).wrapping_add(index * 4);
    for i in 0..6 {
        let item = c.lw(field(this, state::OUTFIT_ITEMS + i * 4));
        if item != 0 {
            let value = c.lw(values);
            c.sw(field(item, ITEM_RESOURCE_ID), u64::MAX);
            c.sw(field(item, ITEM_VALUE), value);
        }
        values = values.wrapping_add(4);
    }
    Ok(())
}

pub fn dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, state::VTABLE), CHAR_SELECT_TABLE as u64);
    call(c, BASE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn render(c: &mut Cpu, this: u64) -> Flow {
    call(c, BASE_RENDER, &[this])?;
    Ok(())
}

fn widget_visible(c: &mut Cpu, item: u64, visible: u64) -> Flow {
    let (receiver, target) = method(c, item, WIDGET_VTABLE, WIDGET_VISIBLE_SLOT);
    call(c, target, &[receiver, visible])?;
    Ok(())
}

fn hash_bytes(c: &mut Cpu, bytes: &[u8]) -> Result<u64, Unwound> {
    assert!(bytes.len() <= 16);
    // StrHash's remaining external pointer ABI needs only these initialized
    // bytes, for this call. No menu state or historical frame lives here.
    lend(c, 16, |c, buffer| {
        for (i, &byte) in bytes.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), byte as u64);
        }
        call(c, HASH, &[sx(buffer)])
    })
}

/// Held prototype: GetInterface a3 survives into unresolved real callbacks.
pub fn on_widget_created(c: &mut Cpu, this: u64, item: u64) -> Flow {
    let name = c.lw(field(item, WIDGET_HASH));
    if name == call(c, HASH, &[0x0045_d610])? {
        let flags = c.lw(field(item, WIDGET_FLAGS));
        c.sw(field(item, WIDGET_FLAGS), (flags & !1) | 0x80);
        return Ok(());
    }
    let library = call(c, GET_LIBRARY, &[])?;
    call(c, GET_INTERFACE, &[library, 0])?;
    if name == call(c, HASH, &[0x0045_d620])? && c.lb(GAME_PATH) == 2 {
        return widget_visible(c, item, 0);
    }
    if name == call(c, HASH, &[0x0045_d638])? {
        if c.lb(GAME_PATH) != 2 {
            return widget_visible(c, item, 0);
        }
        let title = match player(c, this) {
            0 => Some(0x0045_d658),
            1 => Some(0x0045_d678),
            _ => None,
        };
        if let Some(title) = title {
            let hash = call(c, HASH, &[title])?;
            call(c, SET_TEXT_ID, &[item, hash])?;
        }
        return Ok(());
    }
    let suffix = c.lbu(CHARACTER_KEY.wrapping_add(1)) as u8;
    for index in 0..10u32 {
        let hash = hash_bytes(c, &[b'0' + index as u8, suffix])?;
        if name == hash {
            let library = call(c, GET_LIBRARY, &[])?;
            let interface = call(c, GET_INTERFACE, &[library, 2])?;
            let character = c.lb(CHARACTER_ORDER + index);
            let text = call(c, GET_CHARACTER_NAME, &[interface, character, 0])?;
            call(c, SET_STRING, &[item, text])?;
            c.sw(field(item, WIDGET_ID), index as u64);
            return widget_visible(c, item, 0);
        }
    }
    Ok(())
}

/// Held prototype: the 0x19f2d0 ApplyTransform a3 continuation is unproved.
pub fn update_rider_preview(c: &mut Cpu, this: u64) -> Flow {
    let manager = front_end(c);
    let index = player(c, this);
    let rider = call(c, GET_PREVIEW, &[pointer(manager, FRONT_END_RIDERS), index])?;
    if c.lw(field(rider, RIDER_KIND)) >= 10
        || c.lw(field(rider, RIDER_TEXTURES)) == 0
        || c.lw(field(rider, RIDER_MODELS)) == 0
        || c.lw(field(this, state::FIRST_FRAME)) == 0
    {
        return Ok(());
    }

    let yaw = FpuF32(c.lwu(field(this, state::YAW)) as u32);
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let rotation =
        Quaternion::IDENTITY.multiply(Quaternion::axis_angle(c, PREVIEW_AXES[0], sin, cos));
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let axis = Quaternion::axis_angle(c, PREVIEW_AXES[1], sin, cos);
    let angle = (yaw + FpuF32::from_f32(100.0))
        * FpuF32(c.lwu(global(c, PREVIEW_DEGREES_SCALE)) as u32)
        * FpuF32::from_f32(0.5);
    let rotation = rotation.multiply(axis);
    let (sin, cos) = sin_cos(angle);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, PREVIEW_AXES[2], sin, cos));
    let rotation = rotation.0.map(|value| f32::from_bits(value.0));
    // Remaining legacy callbacks observe Math_SinCos's range-reduced argument.
    let (_, call_angle) = quarter_turns(angle);
    c.f[12] = call_angle.0;
    preview_support::set_transform(
        c,
        rider,
        PreviewTransform {
            position: [136.0, -250.0, -82.0, 1.0],
            rotation,
        },
    )?;
    if c.lw(field(this, state::PREVIEW_ANIMATION_CHANGED)) != 0 {
        let animation = c.lw(field(rider, RIDER_ANIMATION));
        if animation != 0 {
            call(c, RESET_ANIMATION, &[animation])?;
            c.f[12] = 0xbf80_0000;
            call(c, PLAY_ANIMATION, &[animation, 0x1b2, 0])?;
        }
        c.sw(field(rider, RIDER_ANIMATION_PENDING), 0);
        c.sw(field(this, state::PREVIEW_ANIMATION_CHANGED), 0);
    }
    let height = c.lwu(global(c, BOARD_HEIGHT)) as u32;
    preview_support::set_transform2(
        c,
        rider,
        PreviewTransform {
            position: [0.0, f32::from_bits(height), 0.0, 1.0],
            rotation,
        },
    )?;
    call(c, SET_VISIBLE, &[rider, 1])?;
    Ok(())
}

/// Held prototype: the 0x39e4c0 base-activation a2/a3 continuation is unproved.
pub fn on_activate(c: &mut Cpu, this: u64, activation: u64) -> Flow {
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 1])?;
    let index = player(c, this);
    let character = call(c, GET_CHARACTER, &[interface, index])?;
    for selection in 0..10u32 {
        if c.lb(CHARACTER_ORDER + selection) == character {
            let hash = call(c, HASH, &[0x004a_1398])?;
            let screen = c.lw(field(this, state::SCREEN));
            let menu = call(c, FIND_WIDGET, &[screen, hash])?;
            if menu != 0 {
                call(c, SET_SELECTION, &[menu, selection as u64])?;
            }
            break;
        }
    }
    let manager = front_end(c);
    let character = c.lb(CHARACTER_ORDER);
    let index = player(c, this);
    call(
        c,
        REQUEST_CHARACTER,
        &[pointer(manager, FRONT_END_RIDERS), index, character, 0],
    )?;
    let manager = front_end(c);
    let index = player(c, this);
    let preview = call(c, GET_PREVIEW, &[pointer(manager, FRONT_END_RIDERS), index])?;
    c.sw(field(preview, RIDER_ANIMATION_PENDING), 0);
    call(c, UPDATE_PREVIEW, &[this])?;
    call(c, BASE_ACTIVATE, &[this, activation])?;
    Ok(())
}

fn format_attribute(c: &mut Cpu, value: FpuF32) -> Result<Vec<u8>, Unwound> {
    c.f[12] = value.0;
    let double = call(c, EXTEND_FLOAT, &[])?;
    let format = sx(global(c, ATTRIBUTE_FORMAT));
    // The immutable "%.1f" format consumes exactly one double register word.
    // Only vfprintf's synchronous output pointer needs guest storage.
    let text = lend(c, 0x70, |c, output| -> Result<Option<Vec<u8>>, Unwound> {
        crate::text_layout::sprintf(
            c,
            output,
            format,
            crate::text_layout::SprintfArguments {
                integer: [double, 0, 0, 0, 0, 0],
                ..Default::default()
            },
        )?;
        let mut bytes = Vec::new();
        for offset in 0..0x70 {
            let byte = c.lbu(output.wrapping_add(offset)) as u8;
            if byte == 0 {
                return Ok(Some(bytes));
            }
            bytes.push(byte);
        }
        Ok(None)
    })?;
    if let Some(bytes) = text {
        return Ok(bytes);
    }
    (c.hooks.fatal)(
        c,
        UPDATE_ATTRIBUTES,
        "character attribute formatting exceeded its bounded ABI output",
    );
    Err(Unwound)
}

fn find_widget(c: &mut Cpu, this: u64, hash: u64) -> Result<u64, Unwound> {
    let screen = c.lw(field(this, state::SCREEN));
    call(c, FIND_WIDGET, &[screen, hash])
}

fn play_attribute(c: &mut Cpu, bar: u64, value: i32) -> Flow {
    c.sw(field(bar, ITEM_PLAYBACK_FLAGS), 0x37);
    call(c, PLAY_VALUE, &[bar, value as i64 as u64])?;
    Ok(())
}

/// `cFEStateCharSelect_UpdateAttributeBars` (0x181bd0). The 0x3a0b38 FreeStrings a2/a3
/// continuation is closed (`fe-text-args.tsv` CLOSED-N35-NO-READ).
pub fn update_attribute_bars(c: &mut Cpu, this: u64, player: i8, character: i8) -> Flow {
    let mut name: [u8; 9] = std::array::from_fn(|i| c.lbu(ATTRIBUTE_NAMES + i as u32) as u8);
    let mut bar_name: [u8; 8] = std::array::from_fn(|i| {
        if i < 4 {
            c.lbu(ATTRIBUTE_BAR_NAMES + i as u32) as u8
        } else {
            0
        }
    });
    let coefficient = FpuF32(c.lwu(global(c, ATTRIBUTE_SCALE)) as u32);
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 3])?;
    let player = player as i64 as u64;
    let character = character as i64 as u64;
    let mut attributes = [0i32; 7];
    for (attribute, query) in attributes.iter_mut().zip(ATTRIBUTE_QUERIES) {
        *attribute = call(c, query, &[interface, player, character])? as i32;
    }
    let mut total = 0i32;
    for (index, value) in attributes.into_iter().enumerate() {
        name[7] = b'0' + index as u8;
        let hash = hash_bytes(c, &name)?;
        let text = find_widget(c, this, hash)?;
        bar_name[0] = b'0' + index as u8;
        let hash = hash_bytes(c, &bar_name)?;
        let bar = find_widget(c, this, hash)?;
        if text == 0 || bar == 0 {
            continue;
        }
        total = total.wrapping_add(value);
        let bytes = format_attribute(c, FpuF32::from_i32(value) * coefficient)?;
        widget_visible(c, text, 1)?;
        crate::text_support::set_string_bytes(c, text, &bytes)?;
        play_attribute(c, bar, value.max(0))?;
    }
    total = total.wrapping_sub(total % 5);
    let hash = call(c, HASH, &[TOTAL_ATTRIBUTE_NAME as u64])?;
    let text = find_widget(c, this, hash)?;
    let coefficient = FpuF32(c.lwu(global(c, TOTAL_ATTRIBUTE_SCALE)) as u32);
    let bytes = format_attribute(c, FpuF32::from_i32(total) * coefficient)?;
    crate::text_support::set_string_bytes(c, text, &bytes)?;
    let hash = call(c, HASH, &[TOTAL_ATTRIBUTE_BAR as u64])?;
    let bar = find_widget(c, this, hash)?;
    play_attribute(c, bar, total / 7)?;
    let manager = front_end(c);
    call(
        c,
        REQUEST_CHARACTER,
        &[pointer(manager, FRONT_END_RIDERS), player, character, 0],
    )?;
    Ok(())
}

fn commit_interface(c: &mut Cpu, interface: u64) -> Flow {
    let (receiver, target) = method(c, interface, INTERFACE_VTABLE, INTERFACE_COMMIT_SLOT);
    call(c, target, &[receiver])?;
    Ok(())
}

fn select_character(c: &mut Cpu, this: u64, item: u64) -> Flow {
    let selected = c.lw(field(item, WIDGET_ID)) as u32;
    let index = player(c, this);
    let pad = c.lb(field(this, state::PAD));
    let character = c.lb(CHARACTER_ORDER.wrapping_add(selected));
    let alt_character = c.lw(field(this, state::ALT_CHARACTER));
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 1])?;
    call(c, SET_PLAYER_PAD, &[interface, index, pad])?;
    call(c, SET_CHARACTER, &[interface, index, character])?;
    call(c, SET_ALT_CHARACTER, &[interface, index, alt_character])?;
    commit_interface(c, interface)
}

fn commit_player(c: &mut Cpu, this: u64) -> Flow {
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 1])?;
    let index = player(c, this);
    let pad = c.lb(field(this, state::PAD));
    call(c, SET_PLAYER_PAD, &[interface, index, pad])?;
    commit_interface(c, interface)
}

fn factory(c: &mut Cpu, this: u64, item: u64, slot: u32) -> Result<u64, Unwound> {
    let engine = c.lw(field(this, state::ENGINE));
    let selection = c.lw(field(item, WIDGET_ID));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let (receiver, target) = method(c, custom, CUSTOM_VTABLE, slot);
    call(c, target, &[receiver, this, selection, custom])
}

fn switch_to(c: &mut Cpu, this: u64, next: u64) -> Flow {
    let engine = c.lw(field(this, state::ENGINE));
    call(c, SWITCH_STATE, &[pointer(engine, ENGINE_STACK), next])?;
    Ok(())
}

fn hide_preview(c: &mut Cpu, this: u64) -> Flow {
    let manager = front_end(c);
    let index = player(c, this);
    let preview = call(c, GET_PREVIEW, &[pointer(manager, FRONT_END_RIDERS), index])?;
    call(c, SET_VISIBLE, &[preview, 0])?;
    c.sw(field(this, state::FIRST_FRAME), 0);
    Ok(())
}

/// Held prototype: GetInterface a3 survives into unresolved real callbacks.
pub fn on_widget_action(c: &mut Cpu, this: u64, item: u64, event: u32) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match event {
        1 => {
            widget_visible(c, item, 1)?;
            let selected = c.lw(field(item, WIDGET_ID)) as u32;
            let index = player(c, this);
            let character = c.lb(CHARACTER_ORDER.wrapping_add(selected));
            call(c, UPDATE_ATTRIBUTES, &[this, index, character])?;
            select_character(c, this, item)?;
        }
        2 => widget_visible(c, item, 0)?,
        5 => {
            let manager = front_end(c);
            let index = player(c, this);
            let preview = call(c, GET_PREVIEW, &[pointer(manager, FRONT_END_RIDERS), index])?;
            c.sw(field(preview, RIDER_SELECTED), 1);
            c.sw(field(preview, RIDER_SELECTION_TIME), 0);
            select_character(c, this, item)?;
            let pad = c.lb(field(this, state::PAD)) as u32;
            let engine = c.lw(field(this, state::ENGINE));
            let index = player(c, this);
            let custom = c.lw(field(engine, ENGINE_CUSTOM));
            let mask = 1u32.wrapping_shl(pad & 31) & 0xff;
            call(c, SET_PAD_MASK, &[custom, index, mask as u64])?;
            let next = factory(c, this, item, NEXT_STATE_SLOT)?;
            if next != 0 {
                switch_to(c, this, next)?;
            }
            hide_preview(c, this)?;
        }
        6 => {
            let previous = factory(c, this, item, PREVIOUS_STATE_SLOT)?;
            if previous != 0 {
                switch_to(c, this, previous)?;
                hide_preview(c, this)?;
            }
        }
        7 => {
            commit_player(c, this)?;
            let memory = call(c, ALLOC, &[0x54, 0x0045_d698, 0x100, 0])?;
            let engine = c.lw(field(this, state::ENGINE));
            let options = call(c, OPTIONS_CTOR, &[memory, engine, 1])?;
            let flags = c.lw(field(options, state::FLAGS));
            c.sw(field(options, state::FLAGS), (flags & !0x3f00) | 0x100);
            let engine = c.lw(field(this, state::ENGINE));
            call(
                c,
                PUSH_SPECIAL,
                &[pointer(engine, ENGINE_STACK), options, 0, 0],
            )?;
            hide_preview(c, this)?;
        }
        8 => {
            commit_player(c, this)?;
            let memory = call(c, ALLOC, &[0x280, 0x0045_d6a8, 0x100, 0])?;
            let pad = c.lb(field(this, state::PAD)) as u32;
            let engine = c.lw(field(this, state::ENGINE));
            let mask = 1u32.wrapping_shl(pad & 31) & 0xff;
            let profile = call(c, PROFILE_LOAD_CTOR, &[memory, engine, 2, mask as u64])?;
            switch_to(c, this, profile)?;
            let engine = c.lw(field(this, state::ENGINE));
            let custom = c.lw(field(engine, ENGINE_CUSTOM));
            if custom != 0 {
                c.sw(field(custom, 0x0c), 9);
            }
            hide_preview(c, this)?;
        }
        _ => {}
    }
    Ok(())
}

fn widget_enabled(c: &mut Cpu, item: u64, enabled: u64) -> Flow {
    let (receiver, target) = method(c, item, WIDGET_VTABLE, WIDGET_ENABLED_SLOT);
    call(c, target, &[receiver, enabled])?;
    Ok(())
}

fn widget_size(c: &mut Cpu, item: u64, source: u32) -> Flow {
    let size = std::array::from_fn(|i| f32::from_bits(c.lwu(source + i as u32 * 4) as u32));
    crate::widget_support::ui_object_set_vec3_virtual(c, item, size)
}

pub fn cheat_on_widget_created(c: &mut Cpu, this: u64, item: u64) -> Flow {
    let name = c.lw(field(item, WIDGET_HASH));
    if name == call(c, HASH, &[0x004a_1400])? {
        c.sw(field(this, state::OUTFIT_OWNER), item);
        c.sw(field(item, WIDGET_ID), 0);
        let owner = c.lw(field(this, state::OUTFIT_OWNER));
        let flags = c.lw(field(owner, WIDGET_FLAGS));
        c.sw(field(owner, WIDGET_FLAGS), flags & !1);
        if (c.lw(field(this, state::OUTFIT_LIMIT)) as i64) >= 6 {
            let count = c.lbu(field(this, state::OUTFIT_LIMIT));
            let owner = c.lw(field(this, state::OUTFIT_OWNER));
            call(c, SET_MENU_COUNT, &[owner, count])?;
        }
        return Ok(());
    }
    for (key, destination) in [
        (0x0045_d790, state::OUTFIT_NEXT),
        (0x0045_d7a0, state::OUTFIT_PREVIOUS),
    ] {
        if name == call(c, HASH, &[key])? {
            c.sw(field(this, destination), item);
            let enabled = (c.lw(field(this, state::OUTFIT_LIMIT)) as i64 >= 7) as u64;
            return widget_visible(c, item, enabled);
        }
    }
    if name == call(c, HASH, &[0x0045_d7b0])? {
        c.sw(field(this, state::OUTFIT_DESCRIPTION), item);
        call(c, SET_STRING, &[item, 0x004a_1408])?;
        return Ok(());
    }
    for index in 0..6u32 {
        let key = c.lw(CHEAT_ITEM_NAMES + index * 4);
        if name != call(c, HASH, &[key])? {
            continue;
        }
        let slot = field(this, state::OUTFIT_ITEMS + index * 4);
        c.sw(slot, item);
        c.sw(field(item, WIDGET_ID), index as u64);
        if index == 0 {
            let item = c.lw(field(this, state::OUTFIT_ITEMS));
            widget_size(c, item, SELECTED_SIZE)?;
        }
        if (index as i64) >= c.lw(field(this, state::OUTFIT_LIMIT)) as i64 {
            let item = c.lw(slot);
            widget_visible(c, item, 0)?;
            let item = c.lw(slot);
            widget_enabled(c, item, 1)?;
        } else {
            let item = c.lw(slot);
            let value = c.lw(field(this, state::OUTFIT_VALUES + index * 4));
            c.sw(field(item, ITEM_RESOURCE_ID), u64::MAX);
            c.sw(field(item, ITEM_VALUE), value);
        }
    }
    Ok(())
}

/// Held prototype: GetInterface a3 survives into unresolved real callbacks.
pub fn cheat_on_widget_action(c: &mut Cpu, this: u64, item: u64, message: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match message {
        1 => {
            let owner = c.lw(field(this, state::OUTFIT_OWNER));
            let base = c.lw(field(item, WIDGET_ID)) as u32;
            let offset = c.lbu(field(owner, ITEM_SELECTION)) as u32;
            let index = base.wrapping_add(offset);
            widget_size(c, item, SELECTED_SIZE)?;
            let description = c.lw(field(this, state::OUTFIT_DESCRIPTION));
            let text =
                c.lw(field(this, state::OUTFIT_DESCRIPTIONS).wrapping_add(index.wrapping_mul(4)));
            call(c, SET_STRING, &[description, text])?;
        }
        2 => widget_size(c, item, NORMAL_SIZE)?,
        5 => {
            let owner = c.lw(field(this, state::OUTFIT_OWNER));
            let base = c.lw(field(item, WIDGET_ID)) as u32;
            let offset = c.lbu(field(owner, ITEM_SELECTION)) as u32;
            let index = base.wrapping_add(offset);
            if index == 0 {
                c.sw(field(this, state::OUTFIT_CHOSEN), 0);
            } else {
                let character =
                    c.lw(field(this, state::OUTFIT_CHARACTERS).wrapping_add(index.wrapping_mul(4)));
                c.sw(field(this, state::OUTFIT_CHOSEN), character);
            }
            let library = call(c, GET_LIBRARY, &[])?;
            let interface = call(c, GET_INTERFACE, &[library, 1])?;
            let index = player(c, this);
            let chosen = c.lw(field(this, state::OUTFIT_CHOSEN));
            call(c, SET_ALT_CHARACTER, &[interface, index, chosen])?;
            commit_interface(c, interface)?;
            // The engine load precedes the accepted store, including aliases.
            let engine = c.lw(field(this, state::ENGINE));
            c.sw(field(this, state::OUTFIT_ACCEPTED), 1);
            call(c, POP_STATE, &[pointer(engine, ENGINE_STACK), 1])?;
        }
        6 => {
            let engine = c.lw(field(this, state::ENGINE));
            c.sw(field(this, state::OUTFIT_CHOSEN), 0);
            call(c, POP_STATE, &[pointer(engine, ENGINE_STACK), 1])?;
        }
        _ => {}
    }
    Ok(())
}

macro_rules! void_adapter {
    ($adapter:ident, $body:ident, [$($index:literal),*]) => {
        fn $adapter(c: &mut Cpu) {
            let arguments = [$(abi::arg64(c, $index)),*];
            let ra = c.g[RA][0];
            if $body(c, $(arguments[$index]),*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

#[cfg(test)]
void_adapter!(init_a, init, [0]);
#[cfg(test)]
void_adapter!(shutdown_a, shutdown, [0]);
#[cfg(test)]
void_adapter!(update_a, update, [0]);
void_adapter!(cheat_init_a, cheat_init, [0]);
void_adapter!(cheat_apply_outfit_a, cheat_apply_outfit, [0]);
void_adapter!(dtor_a, dtor, [0, 1]);
void_adapter!(render_a, render, [0]);
#[cfg(test)]
void_adapter!(widget_created_a, on_widget_created, [0, 1]);
#[cfg(test)]
void_adapter!(preview_a, update_rider_preview, [0]);
#[cfg(test)]
void_adapter!(activate_a, on_activate, [0, 1]);
void_adapter!(cheat_created_a, cheat_on_widget_created, [0, 1]);
void_adapter!(cheat_action_a, cheat_on_widget_action, [0, 1, 2]);

fn widget_action_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let item = abi::arg64(c, 1);
    let event = abi::arg(c, 2);
    let ra = c.g[RA][0];
    if on_widget_action(c, this, item, event).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn cheat_notify_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let message = abi::arg64(c, 2);
    let value = abi::arg64(c, 3);
    let ra = c.g[RA][0];
    if let Ok(result) = cheat_on_widget_notify(c, this, message, value) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn transition_in_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let active = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = transition_in(c, this, active) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn handle_input_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let pad = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = handle_input(c, this, pad) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn attributes_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let player = abi::arg64(c, 1) as i8;
    let character = abi::arg64(c, 2) as i8;
    let ra = c.g[RA][0];
    if update_attribute_bars(c, this, player, character).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_12a8,
        transition_in_a,
        "cFEStateCharSelect_TransitionIn",
    ),
    (
        0x0018_17e8,
        widget_action_a,
        "cFEStateCharSelect_OnWidgetAction",
    ),
    (
        0x0018_2690,
        cheat_action_a,
        "cFEStateCheatCharSelect_OnWidgetAction",
    ),
    (
        0x0018_1450,
        handle_input_a,
        "cFEStateCharSelect_HandleInput",
    ),
    (
        0x0018_1bd0,
        attributes_a,
        "cFEStateCharSelect_UpdateAttributeBars",
    ),
    (0x0018_2420, cheat_init_a, "cFEStateCheatCharSelect_Init"),
    (
        0x0018_2808,
        cheat_notify_a,
        "cFEStateCheatCharSelect_OnWidgetNotify",
    ),
    (
        0x0018_2870,
        cheat_apply_outfit_a,
        "cFEStateCheatCharSelect_ApplyOutfit",
    ),
    (0x001d_d840, dtor_a, "cFEStateCharSelect_dtor"),
    (0x001d_d868, dtor_a, "cFEStateCheatCharSelect_dtor"),
    (0x0018_1400, render_a, "cFEStateCharSelect_Render"),
    (
        0x0018_2488,
        cheat_created_a,
        "cFEStateCheatCharSelect_OnWidgetCreated",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T3};

    const GATE: u32 = DATA + 0x3f170;
    const MAGIC: u32 = 0x6e13_0008;
    const BASE: u32 = DATA + 0x2e0000;
    const SEED: u32 = BASE;
    const ENTRY: u32 = BASE + 4;
    const COUNT: u32 = BASE + 8;
    const UNWIND_AT: u32 = BASE + 12;
    const RESULT: u32 = BASE + 16;
    const OUTCOME: u32 = BASE + 24;
    const CHARACTER_RESULT: u32 = BASE + 32;
    const FIND_INDEX: u32 = BASE + 40;
    const TEXT_ALLOCS: u32 = BASE + 44;
    const TRANSFORM_CALLS: u32 = BASE + 48;
    const PREVIEW_MODE: u32 = BASE + 52;
    const SELF: u32 = BASE + 0x100;
    const ENGINE: u32 = BASE + 0x800;
    const ENGINE2: u32 = BASE + 0x900;
    const SCREEN: u32 = BASE + 0xa00;
    const APP: u32 = BASE + 0xb00;
    const MANAGER: u32 = BASE + 0x1000;
    const MANAGER2: u32 = BASE + 0x2000;
    const RIDER: u32 = BASE + 0x3000;
    const LIBRARY: u32 = BASE + 0x4000;
    const INTERFACE: u32 = BASE + 0x4100;
    const PAD: u32 = BASE + 0x4200;
    const PAD_TABLE: u32 = BASE + 0x4400;
    const PAD_TABLE2: u32 = BASE + 0x4600;
    const OUTFIT_OWNER: u32 = BASE + 0x4800;
    const OUTFIT_ITEMS: u32 = BASE + 0x5000;
    const WIDGET: u32 = BASE + 0x6000;
    const WIDGET_TABLE: u32 = BASE + 0x6200;
    const WIDGET_TABLE2: u32 = BASE + 0x6400;
    const CHARACTER_NAME: u32 = BASE + 0x6600;
    const CUSTOM: u32 = BASE + 0x6800;
    const CUSTOM_TABLE: u32 = BASE + 0x6a00;
    const PLAYER_TABLE: u32 = BASE + 0x6c00;
    const OPTIONS: u32 = BASE + 0x7000;
    const FACTORY_NEXT: u32 = 0x001a_0830;
    const FACTORY_BACK: u32 = 0x001a_16c0;
    const COMMIT_PLAYER: u32 = 0x0014_59b8;
    const WIDGET2: u32 = BASE + 0x7400;
    const ANIMATION: u32 = BASE + 0x7600;
    const ANIMATION2: u32 = BASE + 0x7700;
    const SET_SIZE: u32 = 0x003a_4cb0;
    const SET_TRANSFORM: u32 = 0x0019_f3e8;
    const SET_BOARD_TRANSFORM: u32 = 0x0019_f548;
    const APPLY_TRANSFORM: u32 = 0x0019_f2d0;
    const SIN_COS: u32 = 0x0031_be50;
    const FIRST_TRANSFORM: u32 = 0xc30;
    const SECOND_TRANSFORM: u32 = 0xc50;
    const ATTRIBUTE_TEXTS: u32 = BASE + 0x8000;
    const ATTRIBUTE_BARS: u32 = BASE + 0x9000;
    const TEXT_TABLE: u32 = BASE + 0xa000;
    const TEXT_TABLE2: u32 = BASE + 0xa200;
    const TEXT_ALLOCATIONS: u32 = BASE + 0xb000;
    const DIRTY_TEXT: u32 = 0x003a_4a08;
    const STYLE_TEXT: u32 = 0x003a_5e88;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const ALLOCATE_TEXT: u32 = 0x0031_7e30;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const JOURNAL: u32 = BASE + 0x10000;
    const RECORD_BYTES: u32 = 0x100;
    const CAMERA_SNAP: u32 = 0x0015_e050;
    const CAMERA_CTOR: u32 = 0x0017_6d68;
    const CAMERA_ANGLES: u32 = 0x0016_6640;
    const CAMERA_BUILD: u32 = 0x0016_6f90;
    const CAMERA_GET_VIEW: u32 = 0x0016_73a0;
    const CAMERA_DTOR: u32 = 0x0017_6da8;
    const ALGORITHM_LOOK: u32 = 0x20;
    const ALGORITHM_POSITION: u32 = 0x40;

    fn wide(low: u32, seed: u32) -> u64 {
        low as u64 | ([0, 0x1234_5678, 0x8000_0000, u32::MAX][seed as usize % 4] as u64) << 32
    }

    fn snapshot(c: &mut Cpu, at: u32, source: u32, count: u32) {
        for i in 0..count {
            let value = c.bus.read32(source + i * 4);
            c.bus.write32(at + i * 4, value);
        }
    }

    fn record(c: &mut Cpu, target: u32, argc: usize) -> ([u64; 4], u32) {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 256, "unbounded character-select fixture");
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * RECORD_BYTES;
        c.bus.write32(at, target);
        for i in argc..4 {
            c.g[A0 + i][0] = 0;
        }
        fakes::fake_call(c, target);
        for register in A0..=T3 {
            c.g[register][0] = 0xabcd_1234_0000_0000 | target as u64 | (register as u64) << 24;
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        (args, at)
    }

    fn pad_button(c: &mut Cpu, bit: u32) {
        let seed = c.bus.read32(SEED);
        c.g[V0][0] = if seed & (1 << bit) == 0 {
            0
        } else {
            wide(1, seed)
        };
        c.bus.write32(PAD + 8, PAD_TABLE2);
    }

    fn pad_value(c: &mut Cpu, axis: u32) {
        let seed = c.bus.read32(SEED);
        let values: [f32; 6] = [-1.0, -0.5, 0.0, 0.5, 1.0, 2.0];
        c.f[0] = values[(seed as usize / 8 + axis as usize) % values.len()].to_bits();
        c.bus.write32(PAD + 8, PAD_TABLE);
    }

    fn hash_answer(c: &mut Cpu, address: u32) -> u64 {
        if c.bus.read32(ENTRY) == UPDATE_ATTRIBUTES {
            let mut answer = 0x3721_0000u32;
            for offset in 0..16 {
                let byte = c.bus.read8(address + offset);
                answer = answer.wrapping_mul(33).wrapping_add(byte as u32);
                if byte == 0 {
                    return sx(answer);
                }
            }
            panic!("unterminated attribute widget name");
        }
        if (difftest::SP - 0x10000..difftest::SP).contains(&address) {
            sx(0x3721_0000 | c.bus.read16(address) as u32)
        } else {
            sx(address ^ 0x1234_5678)
        }
    }

    fn attribute_answer(c: &mut Cpu, index: usize) {
        let seed = c.bus.read32(SEED);
        let values = [0, 1, 4, 5, 6, 12, 100, u32::MAX, 0x8000_0000, 0x7fff_ffff];
        c.g[V0][0] = wide(
            values[(seed as usize / 4 + index) % values.len()],
            seed + index as u32,
        );
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $generated:ident
            $target:expr, $argc:expr, |$c:ident, $args:ident, $at:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ee::$shard::$generated);
                    }
                    let ($args, $at) = record($c, $target, $argc);
                    let _ = (&$args, $at);
                    $body
                }
            )*
            fn install_fakes() {
                $(hook(std::ptr::addr_of_mut!(ee::$shard::$slot), $name, prev_cell($name));)*
            }
        };
    }

    gated_fakes! {
        hash_f s10 OVERRIDE_00317670 f_00317670__generated
        HASH, 1, |c, args, at| {
            c.g[V0][0] = hash_answer(c, args[0] as u32);
            if c.bus.read32(ENTRY) == UPDATE_ATTRIBUTES {
                for i in 0..16 {
                    let byte = c.bus.read8(args[0] as u32 + i);
                    c.bus.write8(at + 0x40 + i, byte);
                    if byte == 0 { break; }
                }
            }
            c.bus.write32(SELF + state::ENGINE, ENGINE2);
            c.bus.write32(WIDGET + WIDGET_HASH, 0x1234);
        };
        screen_f s13 OVERRIDE_00397CC0 f_00397cc0__generated
        CREATE_SCREEN, 4, |c, args, at| {
            let seed = c.bus.read32(SEED);
            c.g[V0][0] = if seed % 4 == 0 { 0 } else { wide(SCREEN, seed) };
        };
        play_f s13 OVERRIDE_0039C870 f_0039c870__generated
        PLAY_FRAME, 3, |c, args, at| {};
        preview_f s03 OVERRIDE_001A0548 f_001a0548__generated
        GET_PREVIEW, 2, |c, args, at| {
            let seed = c.bus.read32(SEED);
            c.g[V0][0] = wide(RIDER, seed);
        };
        visible_f s03 OVERRIDE_0019E538 f_0019e538__generated
        SET_VISIBLE, 2, |c, args, at| {
            snapshot(c, at + 0x20, SELF + state::ZOOM, 3);
            if c.bus.read32(ENTRY) == UPDATE_PREVIEW {
                snapshot(c, at + 0x40, SELF + state::PREVIEW_ANIMATION_CHANGED, 1);
                snapshot(c, at + 0x44, RIDER + RIDER_ANIMATION_PENDING, 1);
                snapshot(c, at + 0x48, TRANSFORM_CALLS, 1);
            }
            c.bus.write32(SELF + state::FIRST_FRAME, 0xfeed);
        };
        apply_transform_f s03 OVERRIDE_0019F2D0 f_0019f2d0__generated
        APPLY_TRANSFORM, 1, |c, args, at| {
            let index = c.bus.read32(TRANSFORM_CALLS);
            assert!(index < 2, "unbounded preview transform fixture");
            c.bus.write32(TRANSFORM_CALLS, index + 1);
            snapshot(c, at + 0x20, field(args[0], FIRST_TRANSFORM), 16);
            snapshot(c, at + 0x60, SELF + state::PREVIEW_ANIMATION_CHANGED, 1);
            snapshot(c, at + 0x64, RIDER + RIDER_ANIMATION_PENDING, 1);
            if index == 0 {
                c.bus.write32(RIDER + FIRST_TRANSFORM + 0x10, (-0.625f32).to_bits());
                c.bus.write32(SELF + state::YAW, 37.5f32.to_bits());
                c.bus.write32(global(c, BOARD_HEIGHT), 4100.5f32.to_bits());
                c.bus.write32(RIDER + RIDER_ANIMATION_PENDING, 0xabcd);
                match c.bus.read32(PREVIEW_MODE) {
                    1 => {
                        c.bus.write32(SELF + state::PREVIEW_ANIMATION_CHANGED, 1);
                        c.bus.write32(RIDER + RIDER_ANIMATION, ANIMATION2);
                    }
                    2 => {
                        c.bus.write32(SELF + state::PREVIEW_ANIMATION_CHANGED, 0);
                        c.bus.write32(RIDER + RIDER_ANIMATION, 0);
                    }
                    _ => {}
                }
                c.f[12] = 0.75f32.to_bits();
            } else {
                snapshot(c, at + 0x70, field(args[0], SECOND_TRANSFORM), 8);
                c.f[12] = 0.25f32.to_bits();
            }
        };
        reset_animation_f s10 OVERRIDE_00311A50 f_00311a50__generated
        RESET_ANIMATION, 1, |c, args, at| {
            c.bus.write32(RIDER + RIDER_ANIMATION, ANIMATION);
            c.bus.write32(global(c, BOARD_HEIGHT), (-90.5f32).to_bits());
        };
        play_animation_f s10 OVERRIDE_003128E8 f_003128e8__generated
        PLAY_ANIMATION, 3, |c, args, at| {
            c.bus.write32(RIDER + RIDER_ANIMATION_PENDING, 0x3456);
            c.bus.write32(SELF + state::PREVIEW_ANIMATION_CHANGED, 0x4567);
            c.bus.write32(global(c, BOARD_HEIGHT), 456.25f32.to_bits());
        };
        library_f s01 OVERRIDE_0014DC80 f_0014dc80__generated
        GET_LIBRARY, 0, |c, args, at| {
            c.g[V0][0] = wide(LIBRARY, c.bus.read32(SEED));
            if c.bus.read32(ENTRY) == UPDATE_ATTRIBUTES {
                c.bus.write32(global(c, ATTRIBUTE_SCALE), 0.875f32.to_bits());
            }
        };
        interface_f s01 OVERRIDE_0014DD58 f_0014dd58__generated
        GET_INTERFACE, 2, |c, args, at| {
            c.g[V0][0] = wide(INTERFACE, c.bus.read32(SEED));
            if c.bus.read32(ENTRY) == 0x0018_12a8 {
                c.bus.write8(SELF + state::PLAYER, 0x83);
            }
        };
        character_f s01 OVERRIDE_00147488 f_00147488__generated
        GET_CHARACTER, 2, |c, args, at| {
            c.g[V0][0] = if c.bus.read32(ENTRY) == 0x0018_1308 {
                c.bus.read64(CHARACTER_RESULT)
            } else {
                wide([0, 0x7f, 0x80, 0xff][c.bus.read32(SEED) as usize % 4], 1)
            };
            c.bus.write8(SELF + state::PLAYER, 0x82);
        };
        attributes_f s02 OVERRIDE_00181BD0 f_00181bd0__generated
        UPDATE_ATTRIBUTES, 3, |c, args, at| {
            snapshot(c, at + 0x20, SELF + state::FIRST_FRAME, 1);
            c.bus.write32(WIDGET + WIDGET_ID, 4);
            c.bus.write8(SELF + state::PLAYER, 0x85);
        };
        update_preview_f s02 OVERRIDE_00181EF0 f_00181ef0__generated
        UPDATE_PREVIEW, 1, |c, args, at| {
            c.bus.write32(SELF + state::FIRST_FRAME, 0x6789);
        };
        shutdown_f s13 OVERRIDE_0039E4A0 f_0039e4a0__generated
        BASE_SHUTDOWN, 1, |c, args, at| {
            snapshot(c, at + 0x20, SELF + state::FIRST_FRAME, 1);
        };
        update_f s13 OVERRIDE_0039E510 f_0039e510__generated
        BASE_UPDATE, 1, |c, args, at| {
            snapshot(c, at + 0x20, SELF + state::FIRST_FRAME, 1);
        };
        outfit_f s02 OVERRIDE_00182870 f_00182870__generated
        APPLY_OUTFIT, 1, |c, args, at| {
            c.bus.write32(SELF + state::OUTFIT_LIMIT, 0x4567);
        };
        dtor_f s13 OVERRIDE_0039E390 f_0039e390__generated
        BASE_DTOR, 2, |c, args, at| {
            snapshot(c, at + 0x20, field(args[0], state::VTABLE), 1);
        };
        render_f s13 OVERRIDE_0039E6B8 f_0039e6b8__generated
        BASE_RENDER, 1, |c, args, at| {};
        character_name_f s01 OVERRIDE_0014EEC8 f_0014eec8__generated
        GET_CHARACTER_NAME, 3, |c, args, at| {
            c.g[V0][0] = wide(CHARACTER_NAME, c.bus.read32(SEED));
        };
        text_id_f s13 OVERRIDE_003A1000 f_003a1000__generated
        SET_TEXT_ID, 2, |c, args, at| {};
        widget_visible_f s13 OVERRIDE_003A4A88 f_003a4a88__generated
        0x003a_4a88, 2, |c, args, at| {
            snapshot(c, at + 0x20, WIDGET + WIDGET_ID, 1);
            if c.bus.read32(ENTRY) == 0x0018_2488 {
                for i in 0..6 {
                    if c.bus.read32(SELF + state::OUTFIT_ITEMS + i * 4) == WIDGET {
                        c.bus.write32(SELF + state::OUTFIT_ITEMS + i * 4, WIDGET2);
                    }
                }
            }
        };
        widget_enabled_f s13 OVERRIDE_003A4A68 f_003a4a68__generated
        0x003a_4a68, 2, |c, args, at| {};
        menu_count_f s13 OVERRIDE_0039B760 f_0039b760__generated
        SET_MENU_COUNT, 2, |c, args, at| {
            snapshot(c, at + 0x20, WIDGET + WIDGET_FLAGS, 2);
        };
        pop_f s13 OVERRIDE_0039F190 f_0039f190__generated
        POP_STATE, 2, |c, args, at| {
            snapshot(c, at + 0x20, SELF + state::OUTFIT_CHOSEN, 2);
        };
        find_f s13 OVERRIDE_0039D860 f_0039d860__generated
        FIND_WIDGET, 2, |c, args, at| {
            let seed = c.bus.read32(SEED);
            if c.bus.read32(ENTRY) == UPDATE_ATTRIBUTES {
                let index = c.bus.read32(FIND_INDEX);
                c.bus.write32(FIND_INDEX, index + 1);
                let pair = index / 2;
                let missing = index < 14 && match seed % 4 {
                    1 => index % 2 == 0 && pair % 2 == 0,
                    2 => index % 2 == 1 && pair % 2 == 1,
                    3 => true,
                    _ => false,
                };
                let object = if index % 2 == 0 {
                    ATTRIBUTE_TEXTS + pair * 0x200
                } else {
                    ATTRIBUTE_BARS + pair * 0x200
                };
                c.g[V0][0] = if missing { 0 } else { wide(object, seed) };
            } else {
                c.g[V0][0] = if seed % 3 == 0 { 0 } else { wide(WIDGET, seed) };
            }
            c.bus.write32(SELF + state::SCREEN, SCREEN + 0x80);
        };
        selection_f s13 OVERRIDE_0039B960 f_0039b960__generated
        SET_SELECTION, 2, |c, args, at| {
            c.bus.write8(CHARACTER_ORDER, 0x85);
            c.bus.write32(APP + APP_FRONT_END, MANAGER2);
        };
        request_f s03 OVERRIDE_001A0508 f_001a0508__generated
        REQUEST_CHARACTER, 4, |c, args, at| {
            c.bus.write32(APP + APP_FRONT_END, MANAGER);
            c.bus.write8(SELF + state::PLAYER, 1);
        };
        activate_f s13 OVERRIDE_0039E4C0 f_0039e4c0__generated
        BASE_ACTIVATE, 2, |c, args, at| {
            snapshot(c, at + 0x20, RIDER + RIDER_ANIMATION_PENDING, 1);
        };
        player_pad_f s01 OVERRIDE_001472C8 f_001472c8__generated
        SET_PLAYER_PAD, 3, |c, args, at| {
            c.bus.write8(SELF + state::PAD, 3);
            c.bus.write8(SELF + state::PLAYER, 1);
            c.bus.write32(SELF + state::ALT_CHARACTER, 0x7654);
        };
        set_character_f s01 OVERRIDE_00147448 f_00147448__generated
        SET_CHARACTER, 3, |c, args, at| {};
        alt_character_f s01 OVERRIDE_001474A8 f_001474a8__generated
        SET_ALT_CHARACTER, 3, |c, args, at| {};
        commit_f s01 OVERRIDE_001459B8 f_001459b8__generated
        COMMIT_PLAYER, 1, |c, args, at| {
            c.bus.write32(SELF + state::ENGINE, ENGINE2);
            c.bus.write8(SELF + state::PAD, 7);
        };
        pad_mask_f s03 OVERRIDE_001A1CB8 f_001a1cb8__generated
        SET_PAD_MASK, 3, |c, args, at| {
            c.bus.write32(WIDGET + WIDGET_ID, 6);
        };
        next_f s03 OVERRIDE_001A0830 f_001a0830__generated
        FACTORY_NEXT, 4, |c, args, at| {
            c.g[V0][0] = if c.bus.read32(SEED) & 1 == 0 { 0 } else { wide(OPTIONS, 1) };
            c.bus.write32(SELF + state::ENGINE, ENGINE);
        };
        back_f s03 OVERRIDE_001A16C0 f_001a16c0__generated
        FACTORY_BACK, 4, |c, args, at| {
            c.g[V0][0] = if c.bus.read32(SEED) & 1 == 0 { 0 } else { wide(OPTIONS, 2) };
            c.bus.write32(SELF + state::ENGINE, ENGINE);
        };
        switch_f s13 OVERRIDE_0039F400 f_0039f400__generated
        SWITCH_STATE, 2, |c, args, at| {
            snapshot(c, at + 0x20, OPTIONS + state::FLAGS, 1);
            if c.bus.read32(ENTRY) == 0x0018_17e8 && c.bus.read32(SEED) & 2 != 0 {
                c.bus.write32(ENGINE + ENGINE_CUSTOM, 0);
            }
        };
        push_f s13 OVERRIDE_0039F320 f_0039f320__generated
        PUSH_SPECIAL, 4, |c, args, at| {
            snapshot(c, at + 0x20, OPTIONS + state::FLAGS, 1);
        };
        alloc_f s10 OVERRIDE_00317D70 f_00317d70__generated
        ALLOC, 4, |c, args, at| {
            c.g[V0][0] = if c.bus.read32(SEED) & 1 == 0 { 0 } else { wide(OPTIONS, 3) };
            c.bus.write32(SELF + state::ENGINE, ENGINE);
        };
        options_f s02 OVERRIDE_001887A0 f_001887a0__generated
        OPTIONS_CTOR, 3, |c, args, at| {
            c.g[V0][0] = wide(OPTIONS, 1);
            c.bus.write32(SELF + state::ENGINE, ENGINE2);
        };
        profile_f s02 OVERRIDE_0018ECA0 f_0018eca0__generated
        PROFILE_LOAD_CTOR, 4, |c, args, at| {
            c.g[V0][0] = wide(OPTIONS, 2);
            c.bus.write32(SELF + state::ENGINE, ENGINE);
        };
        pad_zoom_button_f s02 OVERRIDE_00180240 f_00180240__generated
        0x0018_0240, 1, |c, args, at| { pad_button(c, 1); };
        pad_pitch_button_f s02 OVERRIDE_00180260 f_00180260__generated
        0x0018_0260, 1, |c, args, at| { pad_button(c, 2); };
        pad_yaw_button_f s02 OVERRIDE_00180280 f_00180280__generated
        0x0018_0280, 1, |c, args, at| { pad_button(c, 0); };
        pad_zoom_f s02 OVERRIDE_001802A0 f_001802a0__generated
        0x0018_02a0, 1, |c, args, at| { pad_value(c, 0); };
        pad_pitch_f s02 OVERRIDE_001802C0 f_001802c0__generated
        0x0018_02c0, 1, |c, args, at| { pad_value(c, 1); };
        pad_yaw_f s02 OVERRIDE_001802E0 f_001802e0__generated
        0x0018_02e0, 1, |c, args, at| { pad_value(c, 2); };
        camera_ctor_f s02 OVERRIDE_00176D68 f_00176d68__generated
        CAMERA_CTOR, 1, |c, args, at| {
            for offset in (0..0x390).step_by(4) {
                c.bus.write32(args[0] as u32 + offset, 0);
            }
        };
        camera_angles_f s02 OVERRIDE_00166640 f_00166640__generated
        CAMERA_ANGLES, 2, |c, args, at| {
            snapshot(c, at + 0x20, field(args[0], ALGORITHM_LOOK), 4);
            snapshot(c, at + 0x30, field(args[0], ALGORITHM_POSITION), 4);
        };
        camera_build_f s02 OVERRIDE_00166F90 f_00166f90__generated
        CAMERA_BUILD, 1, |c, args, at| {};
        camera_view_f s02 OVERRIDE_001673A0 f_001673a0__generated
        CAMERA_GET_VIEW, 2, |c, args, at| {
            for i in 0..4 {
                let position = c.bus.read32(field(args[1], ALGORITHM_POSITION + i * 4));
                c.bus.write32(field(args[0], i * 4), position);
                c.bus.write32(field(args[0], 0x10 + i * 4), [0, 0, 0, 0x3f80_0000][i as usize]);
            }
        };
        camera_dtor_f s02 OVERRIDE_00176DA8 f_00176da8__generated
        CAMERA_DTOR, 2, |c, args, at| {
            c.bus.write32(APP + APP_FRONT_END, MANAGER2);
            c.bus.write32(global(c, FOV_GLOBAL), 0x3f10_0000);
            c.bus.write8(SELF + state::PLAYER, 0x81);
        };
        speed_f s01 OVERRIDE_00148BC8 f_00148bc8__generated
        0x0014_8bc8, 3, |c, args, at| { attribute_answer(c, 0); };
        spin_f s01 OVERRIDE_00148C68 f_00148c68__generated
        0x0014_8c68, 3, |c, args, at| { attribute_answer(c, 1); };
        edging_f s01 OVERRIDE_00148B78 f_00148b78__generated
        0x0014_8b78, 3, |c, args, at| { attribute_answer(c, 2); };
        stability_f s01 OVERRIDE_00148CB8 f_00148cb8__generated
        0x0014_8cb8, 3, |c, args, at| { attribute_answer(c, 3); };
        toughness_f s01 OVERRIDE_00148D58 f_00148d58__generated
        0x0014_8d58, 3, |c, args, at| { attribute_answer(c, 4); };
        trick_f s01 OVERRIDE_00148D08 f_00148d08__generated
        0x0014_8d08, 3, |c, args, at| { attribute_answer(c, 5); };
        boost_f s01 OVERRIDE_00148C18 f_00148c18__generated
        0x0014_8c18, 3, |c, args, at| { attribute_answer(c, 6); };
        extend_f s15 OVERRIDE_00413AF8 f_00413af8__generated
        EXTEND_FLOAT, 0, |c, args, at| {
            c.g[V0][0] = (f32::from_bits(c.f[12]) as f64).to_bits();
        };
        dirty_text_f s13 OVERRIDE_003A4A08 f_003a4a08__generated
        DIRTY_TEXT, 2, |c, args, at| {
            c.bus.write32(field(args[0], WIDGET_VTABLE), TEXT_TABLE2);
            c.bus.write32(APP + APP_FRONT_END, MANAGER2);
        };
        style_text_f s13 OVERRIDE_003A5E88 f_003a5e88__generated
        STYLE_TEXT, 2, |c, args, at| {};
        free_text_f s13 OVERRIDE_003A0B38 f_003a0b38__generated
        FREE_TEXT, 1, |c, args, at| {
            c.bus.write32(field(args[0], 0xb4), 0);
            c.bus.write32(field(args[0], 0xac), 0);
            c.bus.write16(field(args[0], 0xb8), 0);
            c.bus.write16(field(args[0], 0xba), 0);
        };
        allocate_text_f s10 OVERRIDE_00317E30 f_00317e30__generated
        ALLOCATE_TEXT, 4, |c, args, at| {
            let index = c.bus.read32(TEXT_ALLOCS);
            assert!(index < 16, "unbounded owned text allocation");
            c.bus.write32(TEXT_ALLOCS, index + 1);
            c.g[V0][0] = wide(TEXT_ALLOCATIONS + index * 0x100, c.bus.read32(SEED));
        };
        count_lines_f s13 OVERRIDE_003A0B90 f_003a0b90__generated
        COUNT_LINES, 1, |c, args, at| {
            let source = c.bus.read32(field(args[0], 0xb4));
            for i in 0..32 {
                let word = c.bus.read16(source + i * 2);
                c.bus.write16(at + 0x40 + i * 2, word);
                if word == 0 { break; }
            }
            c.bus.write32(global(c, TOTAL_ATTRIBUTE_SCALE), 0.125f32.to_bits());
            c.g[V0][0] = 1;
        };
        play_value_f s13 OVERRIDE_0039C428 f_0039c428__generated
        PLAY_VALUE, 2, |c, args, at| {
            snapshot(c, at + 0x20, field(args[0], ITEM_PLAYBACK_FLAGS), 1);
        };
    }

    fn ascii_f(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(ascii_f), ee::s13::f_003a0c50__generated);
        }
        if c.bus.read32(ENTRY) == UPDATE_ATTRIBUTES {
            return ee::s13::f_003a0c50__generated(c);
        }
        let (_, at) = record(c, SET_STRING, 2);
        c.bus.write32(WIDGET + WIDGET_VTABLE, WIDGET_TABLE2);
        snapshot(c, at + 0x20, WIDGET + WIDGET_ID, 1);
    }

    /// The typed side formats with the owned engine, so the old `sprintf` runs for real with its
    /// call subtree folded out of the comparison; its output stays in the RAM diff.
    fn old_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(old_sprintf), ee::s15::f_00417828__generated);
        }
        fakes::fold(c, ee::s15::f_00417828__generated);
    }

    macro_rules! composed {
        ($($name:ident $shard:ident $slot:ident $generated:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ee::$shard::$generated);
                    }
                    ee::$shard::$generated(c);
                }
            )*
            fn install_producers() {
                $(hook(std::ptr::addr_of_mut!(ee::$shard::$slot), $name, prev_cell($name));)*
                hook(
                    std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00417828),
                    old_sprintf,
                    prev_cell(old_sprintf),
                );
            }
        };
    }

    composed! {
        old_transform s03 OVERRIDE_0019F3E8 f_0019f3e8__generated;
        old_board_transform s03 OVERRIDE_0019F548 f_0019f548__generated;
        old_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated;
        old_memset s15 OVERRIDE_00416210 f_00416210__generated;
        old_ascii s13 OVERRIDE_003A0C70 f_003a0c70__generated;
        old_convert s13 OVERRIDE_00397AD8 f_00397ad8__generated;
        old_set_wide s13 OVERRIDE_003A0EB0 f_003a0eb0__generated;
        old_strlen s15 OVERRIDE_00416810 f_00416810__generated;
        old_wide_length s14 OVERRIDE_003DBCA0 f_003dbca0__generated;
        old_wide_copy s14 OVERRIDE_003DBE20 f_003dbe20__generated;
        old_wide_ncopy s14 OVERRIDE_003DBE40 f_003dbe40__generated;
    }

    fn camera_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(camera_old), ee::s01::f_0015e050__generated);
        }
        ee::s01::f_0015e050__generated(c);
    }

    fn size_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(size_old), ee::s13::f_003a4cb0__generated);
        }
        ee::s13::f_003a4cb0__generated(c);
    }

    fn internal(_c: &mut Cpu, record: &[u64; 7]) -> Map {
        match record[0] as u32 {
            CAMERA_SNAP | SET_SIZE | SET_TRANSFORM | SET_BOARD_TRANSFORM | SIN_COS => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    fn attribute_internal(c: &mut Cpu, record: &[u64; 7]) -> Map {
        match record[0] as u32 {
            0x0041_6210 | 0x0041_7828 | SET_STRING | 0x003a_0c70 | 0x0039_7ad8 | 0x003a_0eb0
            | 0x0041_6810 | 0x003d_bca0 | 0x003d_be20 | 0x003d_be40 => Map::Drop(0),
            _ => internal(c, record),
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        let mut random = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        difftest::fill(c, &mut random, BASE, 0x4000);
        for offset in (0x10000..0x20000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write64(RESULT, 0xface_feed_1234_5678);
        c.bus.write32(OUTCOME, 0);
        c.g[A0][0] = wide(SELF, seed);
        c.g[A1][0] = wide(ENGINE, seed + 1);
        c.g[A2][0] = wide(7, seed + 2);
        c.g[A3][0] = wide(0x1234, seed + 3);
        c.pc = entry;
        c.bus.write32(SELF + state::ENGINE, ENGINE);
        c.bus.write32(SELF + state::SCREEN, SCREEN);
        c.bus.write8(
            SELF + state::PAD,
            [0, 1, 7, 8, 0x80, 0xff][seed as usize % 6],
        );
        c.bus.write32(SELF + state::ALT_CHARACTER, 0x8765_4321);
        c.bus
            .write8(SELF + state::PLAYER, [0, 1, 0x80, 0xff][seed as usize % 4]);
        c.bus.write32(global(c, APP_GLOBAL), APP);
        c.bus.write32(APP + APP_FRONT_END, MANAGER);
        c.bus.write32(global(c, FOV_GLOBAL), 0x3edf_66f3);
        c.bus.write32(PAD + 8, PAD_TABLE);
        for (slot, target) in [
            (0x108, 0x0018_0240),
            (0x110, 0x0018_0260),
            (0x118, 0x0018_0280),
            (0x120, 0x0018_02a0),
            (0x128, 0x0018_02c0),
            (0x130, 0x0018_02e0),
        ] {
            for (table, delta) in [(PAD_TABLE, 16i16), (PAD_TABLE2, -16)] {
                c.bus.write16(table + slot, delta as u16);
                c.bus.write32(table + slot + 4, target);
            }
        }
        c.bus.write32(WIDGET + WIDGET_VTABLE, WIDGET_TABLE);
        c.bus.write32(WIDGET + WIDGET_ID, seed % 10);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE2 + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, CUSTOM_TABLE);
        for (slot, target) in [
            (NEXT_STATE_SLOT, FACTORY_NEXT),
            (PREVIOUS_STATE_SLOT, FACTORY_BACK),
        ] {
            c.bus.write16(CUSTOM_TABLE + slot, (-16i16) as u16);
            c.bus.write32(CUSTOM_TABLE + slot + 4, target);
        }
        c.bus.write32(INTERFACE + INTERFACE_VTABLE, PLAYER_TABLE);
        c.bus.write16(PLAYER_TABLE + INTERFACE_COMMIT_SLOT, 16);
        c.bus
            .write32(PLAYER_TABLE + INTERFACE_COMMIT_SLOT + 4, COMMIT_PLAYER);
        c.bus.write32(WIDGET2 + WIDGET_VTABLE, WIDGET_TABLE2);
        for (table, delta) in [(WIDGET_TABLE, 16i16), (WIDGET_TABLE2, -16)] {
            for (slot, target) in [
                (WIDGET_VISIBLE_SLOT, 0x003a_4a88),
                (WIDGET_ENABLED_SLOT, 0x003a_4a68),
                (0xa8, SET_SIZE),
            ] {
                c.bus.write16(table + slot, delta as u16);
                c.bus.write32(table + slot + 4, target);
            }
        }
        install_fakes();
        install_producers();
        hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_003A0C50),
            ascii_f,
            prev_cell(ascii_f),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0015E050),
            camera_old,
            prev_cell(camera_old),
        );
        hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_003A4CB0),
            size_old,
            prev_cell(size_old),
        );
    }

    fn capture(c: &mut Cpu, body: GuestFn, returns_value: bool) {
        body(c);
        c.bus.write32(OUTCOME, c.pc);
        if returns_value {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $shard:ident, $oracle:ident, $adapter:ident, $returns:literal) => {
            fn $old(c: &mut Cpu) {
                capture(c, ee::$shard::$oracle, $returns);
            }
            fn $new(c: &mut Cpu) {
                capture(c, $adapter, $returns);
            }
        };
    }

    pair!(
        old_init,
        new_init,
        s02,
        f_00181148__generated,
        init_a,
        false
    );
    pair!(
        old_shutdown,
        new_shutdown,
        s02,
        f_00181238__generated,
        shutdown_a,
        false
    );
    pair!(
        old_transition,
        new_transition,
        s02,
        f_001812a8__generated,
        transition_in_a,
        true
    );
    pair!(
        old_update,
        new_update,
        s02,
        f_00181420__generated,
        update_a,
        false
    );
    pair!(
        old_input,
        new_input,
        s02,
        f_00181450__generated,
        handle_input_a,
        true
    );
    pair!(
        old_cheat_init,
        new_cheat_init,
        s02,
        f_00182420__generated,
        cheat_init_a,
        false
    );
    pair!(
        old_notify,
        new_notify,
        s02,
        f_00182808__generated,
        cheat_notify_a,
        true
    );
    pair!(
        old_outfit,
        new_outfit,
        s02,
        f_00182870__generated,
        cheat_apply_outfit_a,
        false
    );
    pair!(
        old_dtor,
        new_dtor,
        s04,
        f_001dd840__generated,
        dtor_a,
        false
    );
    pair!(
        old_cheat_dtor,
        new_cheat_dtor,
        s04,
        f_001dd868__generated,
        dtor_a,
        false
    );
    pair!(
        old_render,
        new_render,
        s02,
        f_00181400__generated,
        render_a,
        false
    );
    pair!(
        old_created,
        new_created,
        s02,
        f_00181620__generated,
        widget_created_a,
        false
    );
    pair!(
        old_activate,
        new_activate,
        s02,
        f_00181308__generated,
        activate_a,
        false
    );
    pair!(
        old_action,
        new_action,
        s02,
        f_001817e8__generated,
        widget_action_a,
        false
    );
    pair!(
        old_cheat_created,
        new_cheat_created,
        s02,
        f_00182488__generated,
        cheat_created_a,
        false
    );
    pair!(
        old_cheat_action,
        new_cheat_action,
        s02,
        f_00182690__generated,
        cheat_action_a,
        false
    );
    pair!(
        old_attributes,
        new_attributes,
        s02,
        f_00181bd0__generated,
        attributes_a,
        false
    );
    pair!(
        old_preview,
        new_preview,
        s02,
        f_00181ef0__generated,
        preview_a,
        false
    );

    #[test]
    fn init_boundary() {
        // Null/non-null screens, full-width call results, cached engine across
        // hashing, real old camera composition, live FOV/manager/player reloads,
        // and unwind at every external call. No private guest vectors survive.
        fakes::boundary_mapped(
            old_init,
            new_init,
            48,
            &|c, seed| {
                setup(c, seed, 0x0018_1148);
                c.bus.write32(
                    UNWIND_AT,
                    if seed % 3 == 0 {
                        seed / 3 % 10
                    } else {
                        u32::MAX
                    },
                );
            },
            internal,
            &[],
        );
    }

    #[test]
    fn shutdown_boundary() {
        // Null manager, zero/nonzero signed game paths, live player reads and
        // unwinding at each of the five calls.
        fakes::boundary(old_shutdown, new_shutdown, 48, &|c, seed| {
            setup(c, seed, 0x0018_1238);
            c.bus
                .write32(APP + APP_FRONT_END, if seed % 4 == 0 { 0 } else { MANAGER });
            c.bus.write8(GAME_PATH, [0, 1, 2, 0xff][seed as usize % 4]);
            c.bus.write32(
                UNWIND_AT,
                if seed % 3 == 0 {
                    seed / 3 % 5
                } else {
                    u32::MAX
                },
            );
        });
    }

    #[test]
    fn transition_in_boundary() {
        // Whole-register activation truth, signed character-byte truncation,
        // player mutation between calls, all four unwind points and zero return.
        fakes::boundary(old_transition, new_transition, 40, &|c, seed| {
            setup(c, seed, 0x0018_12a8);
            c.g[A1][0] = [0, 1, 1u64 << 32, u64::MAX][seed as usize % 4];
            c.bus.write32(
                UNWIND_AT,
                if seed % 3 == 0 {
                    seed / 3 % 4
                } else {
                    u32::MAX
                },
            );
        });
    }

    #[test]
    fn update_boundary() {
        // Ordered preview/base updates, state mutation and both unwind sites.
        fakes::boundary(old_update, new_update, 12, &|c, seed| {
            setup(c, seed, 0x0018_1420);
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1][seed as usize % 3]);
        });
    }

    #[test]
    fn handle_input_boundary() {
        // All eight stick-activity combinations, both yaw wrap directions and
        // multiple turns, both clamp limits/interiors, signed this adjustments,
        // vtable changes between queries and every external unwind position.
        fakes::boundary(old_input, new_input, 96, &|c, seed| {
            setup(c, seed, 0x0018_1450);
            c.g[A1][0] = wide(PAD, seed + 1);
            c.bus.write32(
                SELF + state::YAW,
                [-1081.0f32, -1.0, 0.0, 359.0, 360.0, 1080.0][seed as usize / 8 % 6].to_bits(),
            );
            c.bus.write32(
                SELF + state::ZOOM,
                [-0.5f32, 0.0, 0.5, 1.5][seed as usize / 8 % 4].to_bits(),
            );
            c.bus.write32(
                SELF + state::PITCH,
                [-1.5f32, -1.0, 0.0, 1.5][seed as usize / 8 % 4].to_bits(),
            );
            c.bus.write32(
                UNWIND_AT,
                if seed / 48 == 0 {
                    u32::MAX
                } else {
                    seed / 8 % 6
                },
            );
        });
    }

    #[test]
    fn cheat_init_boundary() {
        // Both screen results, cached engine despite hash mutation, three
        // external unwind points and full-width screen forwarding.
        fakes::boundary(old_cheat_init, new_cheat_init, 24, &|c, seed| {
            setup(c, seed, 0x0018_2420);
            c.bus.write32(
                UNWIND_AT,
                if seed % 3 == 0 {
                    seed / 3 % 3
                } else {
                    u32::MAX
                },
            );
        });
    }

    #[test]
    fn cheat_notify_boundary() {
        // Every switch interval/edge; whole-register message and signed value
        // comparisons, and ApplyOutfit returning versus unwinding.
        fakes::boundary_mapped(
            old_notify,
            new_notify,
            64,
            &|c, seed| {
                setup(c, seed, 0x0018_2808);
                c.g[A2][0] =
                    [0, 1, 2, 4, 5, 6, 7, 8, 9, 10, u64::MAX, 0x1_0000_0001][seed as usize % 12];
                c.g[A3][0] = [0, 5, 6, 7, u64::MAX, 1 << 32, 1 << 63][seed as usize / 2 % 7];
                c.bus.write32(
                    SELF + state::OUTFIT_LIMIT,
                    [0, 6, 0x8000_0000, u32::MAX][seed as usize / 3 % 4],
                );
                c.bus
                    .write32(UNWIND_AT, if seed & 1 == 0 { 0 } else { u32::MAX });
            },
            internal,
            &[],
        );
    }

    #[test]
    fn cheat_apply_outfit_boundary() {
        // Null and populated slots, unsigned 0/1/255 selections, repeated
        // widget pointers and value/input aliasing. Loads precede both stores.
        fakes::boundary_mapped(
            old_outfit,
            new_outfit,
            32,
            &|c, seed| {
                setup(c, seed, 0x0018_2870);
                c.bus.write32(SELF + state::OUTFIT_OWNER, OUTFIT_OWNER);
                c.bus.write8(
                    OUTFIT_OWNER + ITEM_SELECTION,
                    [0, 1, 255][seed as usize % 3],
                );
                let index = c.bus.read8(OUTFIT_OWNER + ITEM_SELECTION) as u32;
                for i in 0..6 {
                    let item = if seed & (1 << i) == 0 {
                        0
                    } else if seed % 4 == 0 {
                        OUTFIT_ITEMS
                    } else {
                        OUTFIT_ITEMS + i * 0x100
                    };
                    c.bus.write32(SELF + state::OUTFIT_ITEMS + i * 4, item);
                    c.bus.write32(
                        SELF + state::OUTFIT_VALUES + (index + i) * 4,
                        0x7123_0000 + seed + i,
                    );
                }
                if seed % 5 == 0 {
                    c.bus.write32(
                        SELF + state::OUTFIT_ITEMS,
                        SELF + state::OUTFIT_VALUES + (index + 1) * 4 - ITEM_VALUE,
                    );
                }
            },
            internal,
            &[],
        );
    }

    fn dtor_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A1][0] = [0, 1, 3, 0x1234_5678_89ab_cdef, u64::MAX][seed as usize % 5];
        c.bus
            .write32(UNWIND_AT, if seed & 1 == 0 { 0 } else { u32::MAX });
    }

    #[test]
    fn dtor_boundary() {
        // Vtable compatibility write before destruction; whole deletion flags.
        fakes::boundary(old_dtor, new_dtor, 16, &|c, seed| {
            dtor_fixture(c, seed, 0x001d_d840)
        });
    }

    #[test]
    fn cheat_dtor_boundary() {
        // Independent destructor entry, same base vtable and flag ABI.
        fakes::boundary(old_cheat_dtor, new_cheat_dtor, 16, &|c, seed| {
            dtor_fixture(c, seed, 0x001d_d868)
        });
    }

    #[test]
    fn render_boundary() {
        // Whole-width state pointer; return and unwind from the base renderer.
        fakes::boundary(old_render, new_render, 12, &|c, seed| {
            setup(c, seed, 0x0018_1400);
            c.bus
                .write32(UNWIND_AT, if seed & 1 == 0 { 0 } else { u32::MAX });
        });
    }

    fn created_fixture(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0018_1620);
        c.g[A1][0] = wide(WIDGET, seed + 1);
        let kind = seed % 16;
        let name = match kind {
            0 => sx(0x0045_d610 ^ 0x1234_5678),
            1 => sx(0x0045_d620 ^ 0x1234_5678),
            2..=4 => sx(0x0045_d638 ^ 0x1234_5678),
            5..=14 => sx(0x3721_0000 | (b'0' as u32 + kind - 5)),
            _ => sx(0x7654_3210),
        };
        c.bus.write8(CHARACTER_KEY + 1, 0);
        c.bus.write32(WIDGET + WIDGET_HASH, name as u32);
        c.bus.write8(GAME_PATH, (seed / 16 % 3) as u8);
        c.bus.write8(
            SELF + state::PLAYER,
            match kind {
                2 => 0,
                3 => 1,
                _ => 0x80,
            },
        );
    }

    #[test]
    fn on_widget_created_boundary() {
        // Flag widget, multiplayer-only widgets, both player titles and
        // unsupported player, all ten digit names, missing name, callback
        // mutation of cached hash/vtable, signed deltas and call unwinds.
        fakes::boundary(old_created, new_created, 96, &created_fixture);
        fakes::boundary(old_created, new_created, 48, &|c, seed| {
            created_fixture(c, seed + 16);
            c.bus.write32(UNWIND_AT, seed % 12);
        });
    }

    #[test]
    fn on_activate_boundary() {
        // Every character-table index, unmatched and noncanonical whole-word
        // IDs, present/missing menu, live table/manager/player changes, preserved
        // activation payload, and each call unwinding.
        fakes::boundary(old_activate, new_activate, 72, &|c, seed| {
            setup(c, seed, 0x0018_1308);
            let value = if seed % 12 < 10 {
                c.lb(CHARACTER_ORDER + seed % 12)
            } else if seed % 12 == 10 {
                u64::MAX
            } else {
                1 << 32
            };
            c.bus.write64(CHARACTER_RESULT, value);
            c.g[A1][0] = wide(0x8754_3210, seed + 1);
            c.bus.write32(
                UNWIND_AT,
                if seed / 36 == 0 {
                    u32::MAX
                } else {
                    seed / 3 % 9
                },
            );
        });
    }

    fn action_fixture(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0018_17e8);
        c.g[A1][0] = if seed % 13 == 12 {
            0
        } else {
            wide(WIDGET, seed + 1)
        };
        c.g[A2][0] = wide(
            [1, 2, 3, 4, 5, 6, 7, 8, 0, 9, u32::MAX, 0x8000_0000, 5][seed as usize % 13],
            seed + 2,
        );
    }

    #[test]
    fn on_widget_action_boundary() {
        // All eight jump-table cases, default and null widget, wide event
        // truncation, signed pad bytes, live menu/player/engine updates,
        // allocation nullness, both factory answers and custom-owner nullness.
        fakes::boundary_mapped(old_action, new_action, 52, &action_fixture, internal, &[]);
        fakes::boundary_mapped(
            old_action,
            new_action,
            52,
            &|c, seed| {
                action_fixture(c, seed);
                c.bus.write32(UNWIND_AT, seed / 4 % 13);
            },
            internal,
            &[],
        );
    }

    fn cheat_created_fixture(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0018_2488);
        c.g[A1][0] = wide(WIDGET, seed + 1);
        let kind = seed % 11;
        let key = match kind {
            0 => 0x004a_1400,
            1 => 0x0045_d790,
            2 => 0x0045_d7a0,
            3 => 0x0045_d7b0,
            4..=9 => c.bus.read32(CHEAT_ITEM_NAMES + (kind - 4) * 4),
            _ => 0x1234,
        };
        c.bus.write32(WIDGET + WIDGET_HASH, key ^ 0x1234_5678);
        c.bus.write32(
            SELF + state::OUTFIT_LIMIT,
            [0, 1, 5, 6, 7, 256, u32::MAX][seed as usize / 11 % 7],
        );
        for i in 0..6 {
            c.bus.write32(SELF + state::OUTFIT_ITEMS + i * 4, WIDGET2);
            c.bus
                .write32(SELF + state::OUTFIT_VALUES + i * 4, 0x8765_0000 + i + seed);
        }
        for (address, xyz) in [
            (SELECTED_SIZE, [1.25f32, 1.5, 2.0]),
            (NORMAL_SIZE, [0.75f32, 1.0, 1.25]),
        ] {
            for (i, value) in xyz.into_iter().enumerate() {
                c.bus.write32(address + i as u32 * 4, value.to_bits());
            }
        }
    }

    #[test]
    fn cheat_on_widget_created_boundary() {
        // Menu, next/previous, description, each of six item names, unmatched
        // name, signed limit edges, byte truncation, live item reloads after
        // callbacks and real composed vector setters.
        fakes::boundary_mapped(
            old_cheat_created,
            new_cheat_created,
            77,
            &cheat_created_fixture,
            internal,
            &[],
        );
        fakes::boundary_mapped(
            old_cheat_created,
            new_cheat_created,
            33,
            &|c, seed| {
                cheat_created_fixture(c, seed + 33);
                c.bus.write32(UNWIND_AT, seed % 9);
            },
            internal,
            &[],
        );
    }

    #[test]
    fn cheat_on_widget_action_boundary() {
        // Every message, null item, noncanonical messages, wrapped index zero,
        // 255-byte owner selection, real size stores and all commit/pop unwinds.
        fakes::boundary_mapped(
            old_cheat_action,
            new_cheat_action,
            72,
            &|c, seed| {
                cheat_created_fixture(c, seed);
                c.pc = 0x0018_2690;
                c.bus.write32(ENTRY, c.pc);
                c.g[A1][0] = if seed % 9 == 8 {
                    0
                } else {
                    wide(WIDGET, seed + 1)
                };
                c.g[A2][0] = [1, 2, 5, 6, 0, 3, 0x1_0000_0001, u64::MAX, 5][seed as usize % 9];
                c.bus.write32(SELF + state::OUTFIT_OWNER, OUTFIT_OWNER);
                c.bus.write32(SELF + state::OUTFIT_DESCRIPTION, WIDGET2);
                let offset = [0, 1, 255][seed as usize / 9 % 3];
                c.bus.write8(OUTFIT_OWNER + ITEM_SELECTION, offset as u8);
                let base: u32 = [0, 1, u32::MAX, 5][seed as usize / 3 % 4];
                c.bus.write32(WIDGET + WIDGET_ID, base);
                let index = base.wrapping_add(offset);
                c.bus.write32(
                    (SELF + state::OUTFIT_DESCRIPTIONS).wrapping_add(index.wrapping_mul(4)),
                    CHARACTER_NAME,
                );
                c.bus.write32(
                    (SELF + state::OUTFIT_CHARACTERS).wrapping_add(index.wrapping_mul(4)),
                    0x8765_4321,
                );
                c.bus.write32(
                    UNWIND_AT,
                    if seed / 36 == 0 {
                        u32::MAX
                    } else {
                        seed / 3 % 6
                    },
                );
            },
            internal,
            &[],
        );
    }

    fn attribute_fixture(c: &mut Cpu, seed: u32) {
        setup(c, seed, UPDATE_ATTRIBUTES);
        c.g[A1][0] = wide([0, 1, 0x80, 0xff][seed as usize % 4], seed + 1);
        c.g[A2][0] = wide([0, 9, 0x80, 0xff][seed as usize / 4 % 4], seed + 2);
        c.bus.write32(FIND_INDEX, 0);
        c.bus.write32(TEXT_ALLOCS, 0);
        c.bus.write32(global(c, ATTRIBUTE_SCALE), 0.5f32.to_bits());
        c.bus
            .write32(global(c, TOTAL_ATTRIBUTE_SCALE), 0.25f32.to_bits());
        // The attribute format the ELF holds, and the C library state the old sprintf reads.
        difftest::put_c_str(c, global(c, ATTRIBUTE_FORMAT), "%.1f");
        difftest::c_library(c);
        // The widget names (own text): the text template whose byte 7 becomes the digit, the
        // four-byte bar template whose byte 0 does, and the two total names. The fake hash
        // reads them up to their terminator.
        difftest::put_c_str(c, ATTRIBUTE_NAMES, "attrTxt0");
        difftest::put_c_str(c, ATTRIBUTE_BAR_NAMES, "0br");
        difftest::put_c_str(c, TOTAL_ATTRIBUTE_NAME, "attrTotal");
        difftest::put_c_str(c, TOTAL_ATTRIBUTE_BAR, "totBar");
        for i in 0..8 {
            let object = ATTRIBUTE_TEXTS + i * 0x200;
            c.bus.write32(object + WIDGET_VTABLE, TEXT_TABLE);
            c.bus.write32(object + 0xb4, 0);
            c.bus.write32(object + 0xac, 0);
            c.bus.write16(object + 0xb8, 0);
            c.bus.write16(object + 0xba, 0);
        }
        for table in [TEXT_TABLE, TEXT_TABLE2] {
            for (slot, target) in [
                (0x28, DIRTY_TEXT),
                (0xc0, STYLE_TEXT),
                (WIDGET_VISIBLE_SLOT, 0x003a_4a88),
            ] {
                // cUIText's table (0x494588) holds these targets; the fixture uses its own.
                c.bus.write16(table + slot, 0);
                c.bus.write32(table + slot + 4, target);
            }
        }
    }

    /// The old printf chain's private statics: the `FloatToStr` digit buffer and the two
    /// `BufferedWrite` iov blocks. The owned engine does not use them and nothing reads them back.
    const PRINTF_STATICS: std::ops::Range<u32> = 0x0052_adf0..0x0052_afa0;

    #[test]
    fn update_attribute_bars_boundary() {
        // Seven signed-byte queries, missing either/both widgets, negative
        // clamping, wrapped totals and signed rounding, cached/fresh scales,
        // live screens/managers and the actual old formatter/text producers.
        // The old sprintf runs folded; only its private statics are not compared.
        fakes::boundary_mapped(
            old_attributes,
            new_attributes,
            40,
            &attribute_fixture,
            attribute_internal,
            &[PRINTF_STATICS],
        );
        fakes::boundary_mapped(
            old_attributes,
            new_attributes,
            130,
            &|c, seed| {
                attribute_fixture(c, seed * 4);
                c.bus.write32(UNWIND_AT, seed);
            },
            attribute_internal,
            &[PRINTF_STATICS],
        );
    }

    fn preview_fixture(c: &mut Cpu, seed: u32) {
        setup(c, seed, UPDATE_PREVIEW);
        // The old Math_SinCos reads its range-reduction and series constants from `.lit4`.
        {
            use ssx3_game_util::math_sincos::{HALF_PI, SIN_POLY, TWO_OVER_PI};
            difftest::put_words(c, 0x004a_0230, &[TWO_OVER_PI.0, HALF_PI.0]);
            difftest::put_words(c, 0x004a_0238, &SIN_POLY.map(|v| v.0));
        }
        c.bus.write32(TRANSFORM_CALLS, 0);
        c.bus.write32(PREVIEW_MODE, seed / 32 % 3);
        c.bus
            .write32(RIDER + RIDER_KIND, if seed / 8 % 2 == 0 { 0 } else { 9 });
        c.bus.write32(RIDER + RIDER_TEXTURES, BASE + 0x7800);
        c.bus.write32(RIDER + RIDER_MODELS, BASE + 0x7900);
        c.bus.write32(RIDER + RIDER_ANIMATION, ANIMATION2);
        c.bus.write32(RIDER + RIDER_ANIMATION_PENDING, 0x1357);
        c.bus.write32(
            SELF + state::FIRST_FRAME,
            [1, 0x8000_0000, u32::MAX][seed as usize / 8 % 3],
        );
        c.bus
            .write32(SELF + state::PREVIEW_ANIMATION_CHANGED, 0x8000_0000);
        let yaw = [
            0.0f32, 80.0, -100.0, 260.0, -460.0, 620.0, -820.0, -280.0, 80.001, -280.001, 1700.0,
            -1900.0,
        ][seed as usize / 8 % 12];
        c.bus.write32(SELF + state::YAW, yaw.to_bits());
        c.bus
            .write32(global(c, PREVIEW_DEGREES_SCALE), 0.017_453_292f32.to_bits());
        c.bus.write32(global(c, BOARD_HEIGHT), 123.5f32.to_bits());
        for (i, axis) in PREVIEW_AXES.into_iter().enumerate() {
            for lane in 0..3 {
                let value = if seed / 96 % 2 == 0 {
                    if i == lane { 1.0f32 } else { 0.0 }
                } else {
                    ((seed % 7) as f32 - 3.0) * 0.125 + (i + lane + 1) as f32 * -0.25
                };
                c.bus.write32(axis + lane as u32 * 4, value.to_bits());
            }
        }
    }

    #[test]
    fn update_rider_preview_boundary() {
        // Unsigned kind rejection, missing resources/inactive preview, unchanged
        // and changed animation with/without an owner. Real trig and transform
        // producers cover signed quadrant/wrap edges and non-unit axes. Callbacks
        // change live flags, animation pointers, FPU arguments, height and the
        // first RAM rotation; the second rotation remains an owned local value.
        fakes::boundary_mapped(
            old_preview,
            new_preview,
            192,
            &|c, seed| {
                preview_fixture(c, seed);
                match seed % 8 {
                    0 => c.bus.write32(RIDER + RIDER_KIND, 10),
                    1 => c.bus.write32(
                        RIDER + RIDER_KIND,
                        [u32::MAX, 0x8000_0000][seed as usize / 8 % 2],
                    ),
                    2 => c.bus.write32(RIDER + RIDER_TEXTURES, 0),
                    3 => c.bus.write32(RIDER + RIDER_MODELS, 0),
                    4 => c.bus.write32(SELF + state::FIRST_FRAME, 0),
                    5 => c.bus.write32(SELF + state::PREVIEW_ANIMATION_CHANGED, 0),
                    6 => c.bus.write32(RIDER + RIDER_ANIMATION, 0),
                    _ => {}
                }
            },
            internal,
            &[],
        );
        // Every external unwind: lookup, first transform, reset, play, second
        // transform and visibility. Reset mutates the owner's live animation
        // pointer, but Play must receive the previously captured owner.
        fakes::boundary_mapped(
            old_preview,
            new_preview,
            48,
            &|c, seed| {
                preview_fixture(c, seed * 8);
                c.bus.write32(PREVIEW_MODE, 1);
                c.bus.write32(UNWIND_AT, seed % 6);
            },
            internal,
            &[],
        );
    }
}
