//! Uber-trick menu state over its shared UI layout.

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

const VTABLE: u32 = 8;
const STATE_CODE: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_SCREENS: u32 = 0x24;
const STATE_SCREEN: u32 = 0x40;
const STATE_USER: u32 = 0x44;
const LEFT_MENU: u32 = 0x4c;
const RIGHT_MENU: u32 = 0x50;
const CREDITS_SCROLL: u32 = 0x48;
const CREDITS_FIRST: u32 = 0x58;
const CREDITS_LAST: u32 = 0x5c;
const CREDITS_POSITION: u32 = 0x60;
const CREDITS_SPEED: u32 = 0x64;
const APP_MODULE: u32 = 0x7c;
const MODULE_PREVIEWS: u32 = 0xb0;
const APP_GP_OFFSET: u32 = 0x848;
const VISIBLE_SLOT: u32 = 0x48;
const ACTIVE_SLOT: u32 = 0x38;

const LIST_FIRST: u32 = 0x0039_7840;
const HASH: u32 = 0x0031_7670;
const FIND_OBJECT: u32 = 0x0039_d860;
const PREVIEW_VISIBLE: u32 = 0x001a_0570;
const STATE_SHUTDOWN: u32 = 0x0039_e4a0;
const REFRESH_TRICKS: u32 = 0x0018_3de0;
const SELECT_LEFT: u32 = 0x0018_3b08;
const STATE_ACTIVATE: u32 = 0x0039_e4c0;
const STATE_CTOR: u32 = 0x0039_e2a0;
const STATE_DTOR: u32 = 0x0039_e390;
const UBER_VTABLE: u32 = 0x0046_d0d0;
const CREDITS_VTABLE: u32 = 0x0046_bdf8;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_CHARACTER: u32 = 0x0014_7488;
const REQUEST_CHARACTER: u32 = 0x001a_0508;
const FIND_MENU: u32 = 0x0039_8380;
const GET_AUDIO: u32 = 0x0028_b180;
const AUDIO_MODE: u32 = 0x0028_f140;
const INTERFACE_VTABLE: u32 = 0x0c;
const INTERFACE_RESET_SLOT: u32 = 0x10;
const CAMERA: u32 = 0x10;
const CAMERA_FOV_GP_OFFSET: u32 = 0x59f4;
const ANIMATION_LEFT: u32 = 0x58;
const ANIMATION_RIGHT: u32 = 0x54;
const ANIMATION_EXECUTE: u32 = 0x5c;
const SHOW_COST: u32 = 0x0018_4668;
const SHOW_BUY: u32 = 0x0018_4780;
const MENU_SELECTED: u32 = 0xa0;
const WIDGET_HASH: u32 = 0x38;
const WIDGET_DATA: u32 = 0x18;
const POPUP_ACCEPTED: u32 = 0x6c;
const POPUP_AMOUNT: u32 = 0x48;
const SPEND_POINTS: u32 = 0x0015_0b48;
const BUY_TRICK: u32 = 0x0014_fe08;
const UPDATE_COST: u32 = 0x0018_4520;
const SET_UNICODE: u32 = 0x003a_1000;
const SET_ASCII: u32 = 0x003a_0c50;
const INTERFACE_COMMIT_SLOT: u32 = 8;
const WIDGET_PARENT: u32 = 0x40;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_MENU_LIST: u32 = 0x58;
const ENGINE_SOUND: u32 = 0x14;
const ENGINE_STATES: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const PREVIOUS_STATE_SLOT: u32 = 0x28;
const SOUND_VTABLE: u32 = 0;
const PLAY_SOUND_SLOT: u32 = 0x10;
const SOUND_GP_OFFSET: u32 = 0x2968;
const GAME_PATH: u32 = 0x0053_5c11;
const PREVIEW_READY: u32 = 0x48;
const PREVIEW_ANGLE_GP_OFFSET: u32 = 0x59f0;
const PREVIEW_AXES: [u32; 3] = [0x004f_f140, 0x004f_f150, 0x004f_f160];
const RIDER_KIND: u32 = 0;
const RIDER_ANIMATION: u32 = 0x0c;
const RIDER_MODELS: u32 = 0xcb4;
const RIDER_TEXTURES: u32 = 0xcb8;
const RIDER_ANIMATION_PENDING: u32 = 0xccc;
const RIDER_MENU_ACTIVE: u32 = 0xcd0;
const TRICK_ENTRY_BYTES: u32 = 8;
const TRICK_ANIMATION: u32 = 0;
const TRICK_ID: u32 = 4;
const TRICK_COST: u32 = 6;

const SELECT_RIGHT: u32 = 0x0018_3c08;
const SELECT_INDEX: u32 = 0x0039_b960;
const CAN_ASSIGN: u32 = 0x0015_0048;
const IS_LOCKED: u32 = 0x0014_ffb8;
const ASSIGN_TRICK: u32 = 0x0014_fd80;
const GET_POINTS: u32 = 0x0015_0928;
const GET_TRICK_TABLE: u32 = 0x0014_ff90;
const TRICK_NAME: u32 = 0x0011_6938;
const ALLOCATE: u32 = 0x0031_7d70;
const BUY_POPUP_CTOR: u32 = 0x001c_aba8;
const BUY_POPUP_INIT: u32 = 0x001c_af58;
const PUSH_STATE: u32 = 0x0039_f290;
const SWITCH_STATE: u32 = 0x0039_f400;
const GET_PREVIEW: u32 = 0x001a_0548;
const RESET_ANIMATION: u32 = 0x0031_1a50;
const PLAY_ANIMATION: u32 = 0x0031_28e8;
const BASE_UPDATE: u32 = 0x0039_e510;
const SHOW_EXECUTE: u32 = 0x0018_4828;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for i in 0..arguments.len().max(4) {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_call(c: &mut Cpu, object: u64, slot: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    virtual_call_at(c, object, VTABLE, slot, arguments)
}

fn virtual_call_at(
    c: &mut Cpu,
    object: u64,
    vtable: u32,
    slot: u32,
    arguments: &[u64],
) -> Result<u64, Unwound> {
    let table = c.lw(field(object, vtable)) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    let mut args = [0; 8];
    args[0] = sx((object as u32).wrapping_add(delta));
    args[1..1 + arguments.len()].copy_from_slice(arguments);
    call(c, target, &args[..1 + arguments.len()])
}

fn show_named(c: &mut Cpu, this: u64, visible: u64, names: &[u32]) -> Flow {
    let screen = call(c, LIST_FIRST, &[sx(field(this, STATE_SCREENS))])?;
    for &name in names {
        let hash = call(c, HASH, &[name as u64])?;
        let widget = call(c, FIND_OBJECT, &[screen, hash])?;
        if widget != 0 {
            virtual_call(c, widget, VISIBLE_SLOT, &[visible])?;
        }
    }
    Ok(())
}

pub fn show_buy_buttons(c: &mut Cpu, this: u64, visible: u64) -> Flow {
    show_named(c, this, visible, &[0x004a_1458, 0x004a_1460])
}

pub fn shutdown(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let app = c.lw(globals.wrapping_sub(APP_GP_OFFSET));
    let module = c.lw(field(app, APP_MODULE));
    if module != 0 {
        let user = c.lb(field(this, STATE_USER));
        call(
            c,
            PREVIEW_VISIBLE,
            &[sx(field(module, MODULE_PREVIEWS)), user, 0],
        )?;
    }
    call(c, STATE_SHUTDOWN, &[this])?;
    Ok(())
}

pub fn transition_in(c: &mut Cpu, this: u64, entering: u64) -> Result<u64, Unwound> {
    if entering != 0 {
        call(c, REFRESH_TRICKS, &[this])?;
    }
    Ok(0)
}

pub fn on_activate(c: &mut Cpu, this: u64, previous: u64) -> Flow {
    call(c, SELECT_LEFT, &[this])?;
    let left = c.lw(field(this, LEFT_MENU));
    if left != 0 {
        virtual_call(c, left, ACTIVE_SLOT, &[1])?;
    }
    let right = c.lw(field(this, RIGHT_MENU));
    if right != 0 {
        virtual_call(c, right, ACTIVE_SLOT, &[0])?;
    }
    call(c, STATE_ACTIVATE, &[this, previous])?;
    Ok(())
}

pub fn on_widget_notify(c: &mut Cpu, this: u64, widget: u64, message: u64) -> u64 {
    let right = c.lw(field(this, RIGHT_MENU));
    if (widget == right && message == 9) || (widget != right && (8..10).contains(&message)) {
        0x100
    } else {
        0x101
    }
}

pub fn credits_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    call(c, STATE_CTOR, &[this, engine])?;
    c.sw(field(this, CREDITS_POSITION), (-100i64) as u64);
    c.sw(field(this, VTABLE), CREDITS_VTABLE as u64);
    c.sw(field(this, CREDITS_SPEED), 1);
    c.sw(field(this, STATE_CODE), 0x24);
    c.sw(field(this, CREDITS_FIRST), 0);
    c.sw(field(this, CREDITS_LAST), 0);
    c.sw(field(this, CREDITS_SCROLL), 0);
    Ok(this)
}

pub fn uber_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, VTABLE), UBER_VTABLE as u64);
    call(c, STATE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn show_cost(c: &mut Cpu, this: u64, visible: u64) -> Flow {
    show_named(
        c,
        this,
        visible,
        &[0x0045_d9b8, 0x0045_d9d8, 0x0045_d9c8, 0x0045_d9e8],
    )
}

pub fn show_execute_info(c: &mut Cpu, this: u64, visible: u64) -> Flow {
    show_named(
        c,
        this,
        visible,
        &[
            0x0045_d9f8,
            0x0045_da08,
            0x0045_da18,
            0x0045_d960,
            0x0045_d970,
            0x0045_d980,
        ],
    )
}

fn front_end(c: &mut Cpu, globals: u32) -> u64 {
    let app = c.lw(globals.wrapping_sub(APP_GP_OFFSET));
    c.lw(field(app, APP_MODULE))
}

pub fn init(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = call(c, HASH, &[0x0045_da28])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    let library = call(c, GET_BE, &[])?;
    let player = call(c, GET_INTERFACE, &[library, 1])?;
    let user = c.lb(field(this, STATE_USER));
    let character = call(c, GET_CHARACTER, &[player, user])? as u8 as i8;
    virtual_call_at(c, player, INTERFACE_VTABLE, INTERFACE_RESET_SLOT, &[])?;
    let module = front_end(c, globals);
    let user = c.lb(field(this, STATE_USER));
    call(
        c,
        REQUEST_CHARACTER,
        &[
            sx(field(module, MODULE_PREVIEWS)),
            user,
            sx(character as i32 as u32),
            0,
        ],
    )?;
    let module = front_end(c, globals);
    let user = c.lb(field(this, STATE_USER));
    call(
        c,
        PREVIEW_VISIBLE,
        &[sx(field(module, MODULE_PREVIEWS)), user, 0],
    )?;
    let module = front_end(c, globals);
    ssx3_game_camera::camera::preview::snap_to_default_chase_view(
        c,
        field(module, CAMERA),
        [0.0, 660.0, 80.0, 1.0].map(|v: f32| VuF32(v.to_bits())),
        [0.0, 0.0, 80.0, 1.0].map(|v: f32| VuF32(v.to_bits())),
    )?;
    let fov = c.lwu(globals.wrapping_sub(CAMERA_FOV_GP_OFFSET));
    ssx3_game_base::race::camera_base(c, field(module, CAMERA), |cam| cam.fov = fov as u32);
    let mut engine = c.lw(field(this, STATE_ENGINE));
    for (name, destination) in [
        (0x0045_da38, ANIMATION_LEFT),
        (0x0045_da48, ANIMATION_RIGHT),
        (0x0045_da58, ANIMATION_EXECUTE),
    ] {
        let hash = call(c, HASH, &[name])?;
        let animation = call(c, FIND_MENU, &[sx(field(engine, ENGINE_MENU_LIST)), hash])?;
        // The next engine is read before this store, which can alias the engine field.
        if destination != ANIMATION_EXECUTE {
            engine = c.lw(field(this, STATE_ENGINE));
        }
        c.sw(field(this, destination), animation);
    }
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, AUDIO_MODE, &[audio, 5])?;
    call(c, SHOW_COST, &[this, 0])?;
    call(c, SHOW_BUY, &[this, 0])?;
    Ok(())
}

pub fn update(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    if c.lw(field(this, PREVIEW_READY)) == 0 {
        let rider = preview(c, this, globals)?;
        if c.lw(field(rider, RIDER_KIND)) < 10
            && c.lw(field(rider, RIDER_TEXTURES)) != 0
            && c.lw(field(rider, RIDER_MODELS)) != 0
        {
            let animation = c.lw(field(rider, RIDER_ANIMATION));
            c.sw(field(rider, RIDER_ANIMATION_PENDING), 1);
            if animation != 0 {
                call(c, RESET_ANIMATION, &[animation])?;
                c.f[12] = (-1.0f32).to_bits();
                call(c, PLAY_ANIMATION, &[animation, 0x1b4, 0])?;
            }
            // This is a one-time initialization flag, not a tick counter.
            c.sw(field(this, PREVIEW_READY), 1);
            let (sin, cos) = sin_cos(FpuF32::ZERO);
            let rotation =
                Quaternion::IDENTITY.multiply(Quaternion::axis_angle(c, PREVIEW_AXES[0], sin, cos));
            let (sin, cos) = sin_cos(FpuF32::ZERO);
            let axis = Quaternion::axis_angle(c, PREVIEW_AXES[1], sin, cos);
            let angle = FpuF32(c.lwu(globals.wrapping_sub(PREVIEW_ANGLE_GP_OFFSET)) as u32);
            let rotation = rotation.multiply(axis);
            let (sin, cos) = sin_cos(angle);
            let rotation = rotation.multiply(Quaternion::axis_angle(c, PREVIEW_AXES[2], sin, cos));
            let (_, call_angle) = quarter_turns(angle);
            c.f[12] = call_angle.0;
            preview_support::set_transform(
                c,
                rider,
                PreviewTransform {
                    position: [-228.0, -205.0, 63.0, 1.0],
                    rotation: rotation.0.map(|value| f32::from_bits(value.0)),
                },
            )?;
            let module = front_end(c, globals);
            let user = c.lb(field(this, STATE_USER));
            call(
                c,
                PREVIEW_VISIBLE,
                &[sx(field(module, MODULE_PREVIEWS)), user, 1],
            )?;
        }
    }
    call(c, BASE_UPDATE, &[this])?;
    Ok(())
}

fn interface(c: &mut Cpu, kind: u64) -> Result<u64, Unwound> {
    let library = call(c, GET_BE, &[])?;
    call(c, GET_INTERFACE, &[library, kind])
}

fn find_widget(c: &mut Cpu, this: u64, name: u32) -> Result<u64, Unwound> {
    let hash = call(c, HASH, &[name as u64])?;
    let screen = c.lw(field(this, STATE_SCREEN));
    call(c, FIND_OBJECT, &[screen, hash])
}

fn set_label(c: &mut Cpu, text: u64, name: u32) -> Flow {
    let hash = call(c, HASH, &[name as u64])?;
    call(c, SET_UNICODE, &[text, hash])?;
    Ok(())
}

pub fn on_child_event(c: &mut Cpu, this: u64, child: u64, message: u64) -> Flow {
    if message != 0x16 {
        return Ok(());
    }
    if c.lw(field(child, POPUP_ACCEPTED)) != 0 {
        let player = interface(c, 1)?;
        let user = c.lb(field(this, STATE_USER));
        let character = call(c, GET_CHARACTER, &[player, user])?;
        let points = interface(c, 0xb)?;
        let amount = c.lw(field(child, POPUP_AMOUNT));
        let user = c.lb(field(this, STATE_USER));
        call(c, SPEND_POINTS, &[points, user, character, amount])?;
        let left = c.lw(field(this, LEFT_MENU));
        let right = c.lw(field(this, RIGHT_MENU));
        let left = c.lw(field(left, MENU_SELECTED));
        let right = c.lw(field(right, MENU_SELECTED));
        let category = c.lb(field(left, WIDGET_DATA));
        let selection = c.lb(field(right, WIDGET_DATA));
        let tricks = interface(c, 6)?;
        let user = c.lb(field(this, STATE_USER));
        call(c, BUY_TRICK, &[tricks, user, category, selection])?;
        virtual_call_at(c, tricks, INTERFACE_VTABLE, INTERFACE_COMMIT_SLOT, &[])?;
        let text = find_widget(c, this, 0x0045_d930)?;
        if text != 0 {
            set_label(c, text, 0x0045_da70)?;
        }
        call(c, UPDATE_COST, &[this])?;
    }
    call(c, REFRESH_TRICKS, &[this])?;
    Ok(())
}

pub fn on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    // Hashing is an observable callback; re-read the name before each call and
    // keep the original six rounds even when none of the labels matches.
    for _ in 0..6 {
        for (name, label, selection) in [
            (0x004a_1468, 0x004a_1470, 1),
            (0x004a_1478, 0x004a_1480, 3),
            (0x0045_da88, 0x0045_da98, 2),
            (0x004a_1488, 0x004a_1490, 0),
            (0x004a_1498, 0x0045_daa8, 4),
            (0x004a_14a0, 0x0045_dab8, 9),
        ] {
            let widget_hash = c.lw(field(widget, WIDGET_HASH));
            let hash = call(c, HASH, &[name])?;
            if widget_hash == hash {
                call(c, SET_ASCII, &[widget, label])?;
                c.sw(field(widget, WIDGET_DATA), selection);
                return Ok(());
            }
        }
    }
    for (name, destination) in [
        (0x004a_14a8, WIDGET_DATA),
        (0x0045_dac8, LEFT_MENU),
        (0x0045_da18, RIGHT_MENU),
    ] {
        let widget_hash = c.lw(field(widget, WIDGET_HASH));
        let hash = call(c, HASH, &[name])?;
        if widget_hash == hash {
            if destination == WIDGET_DATA {
                c.sw(field(widget, WIDGET_DATA), u64::MAX);
            } else {
                c.sw(field(this, destination), widget);
            }
            break;
        }
    }
    Ok(())
}

pub fn credits_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    uber_dtor(c, this, flags)
}

fn back(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let next = virtual_call_at(
        c,
        custom,
        CUSTOM_VTABLE,
        PREVIOUS_STATE_SLOT,
        &[this, 0, custom],
    )?;
    if next != 0 {
        let engine = c.lw(field(this, STATE_ENGINE));
        call(c, SWITCH_STATE, &[sx(field(engine, ENGINE_STATES)), next])?;
    }
    Ok(())
}

fn play_error(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let sound = c.lw(field(engine, ENGINE_SOUND));
    let sound = if sound == 0 {
        sx(globals.wrapping_add(SOUND_GP_OFFSET))
    } else {
        sound
    };
    if sound != 0 {
        // The third register is also the receiver in the old virtual call.
        virtual_call_at(c, sound, SOUND_VTABLE, PLAY_SOUND_SLOT, &[4, sound])?;
    }
    Ok(())
}

fn selected_items(c: &mut Cpu, this: u64) -> (u64, u64) {
    let left = c.lw(field(this, LEFT_MENU));
    let right = c.lw(field(this, RIGHT_MENU));
    let left = c.lw(field(left, MENU_SELECTED));
    let right = c.lw(field(right, MENU_SELECTED));
    (left, right)
}

fn trick_query(
    c: &mut Cpu,
    this: u64,
    tricks: u64,
    category: u64,
    selection: u64,
    target: u32,
) -> Result<u64, Unwound> {
    let user = c.lb(field(this, STATE_USER));
    call(c, target, &[tricks, user, category, selection])
}

fn player_points(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let player = interface(c, 1)?;
    let user = c.lb(field(this, STATE_USER));
    let character = call(c, GET_CHARACTER, &[player, user])? as u8 as i8;
    virtual_call_at(c, player, INTERFACE_VTABLE, INTERFACE_RESET_SLOT, &[])?;
    let points = interface(c, 0xb)?;
    let user = c.lb(field(this, STATE_USER));
    call(c, GET_POINTS, &[points, user, sx(character as i32 as u32)])
}

fn trick_table(c: &mut Cpu, this: u64, tricks: u64, category: u64) -> Result<u64, Unwound> {
    // The remaining backend ABI requires an output-count address. The count is
    // not consumed by this menu; only this external call owns the bounded buffer.
    lend(c, 0x10, |c, output| {
        c.sw(output, 0);
        let user = c.lb(field(this, STATE_USER));
        call(c, GET_TRICK_TABLE, &[tricks, user, category, sx(output)])
    })
}

fn trick_entry(table: u64, selection: u64) -> u64 {
    sx((table as u32).wrapping_add((selection as u32).wrapping_mul(TRICK_ENTRY_BYTES)))
}

fn preview(c: &mut Cpu, this: u64, globals: u32) -> Result<u64, Unwound> {
    let module = front_end(c, globals);
    let user = c.lb(field(this, STATE_USER));
    call(c, GET_PREVIEW, &[sx(field(module, MODULE_PREVIEWS)), user])
}

fn choose_trick(c: &mut Cpu, this: u64, globals: u32) -> Flow {
    let (left, right) = selected_items(c, this);
    if left == 0 || right == 0 {
        return Ok(());
    }
    let category = c.lb(field(left, WIDGET_DATA));
    let selection = c.lb(field(right, WIDGET_DATA));
    let tricks = interface(c, 6)?;
    interface(c, 0)?;
    let can_assign = trick_query(c, this, tricks, category, selection, CAN_ASSIGN)?;
    if can_assign != 0 && trick_query(c, this, tricks, category, selection, IS_LOCKED)? == 0 {
        trick_query(c, this, tricks, category, selection, ASSIGN_TRICK)?;
        virtual_call_at(c, tricks, INTERFACE_VTABLE, INTERFACE_COMMIT_SLOT, &[])?;
        call(c, REFRESH_TRICKS, &[this])?;
    } else if c.lb(GAME_PATH) != 0 {
        play_error(c, this, globals)?;
    } else if trick_query(c, this, tricks, category, selection, IS_LOCKED)? != 0 {
        let points = player_points(c, this)?;
        let table = trick_table(c, this, tricks, category)?;
        let entry = trick_entry(table, selection);
        let id = c.lhu(field(entry, TRICK_ID));
        let name = call(c, TRICK_NAME, &[id])?;
        let cost = c.lhu(field(entry, TRICK_COST));
        if (points as i64) >= cost as i64 {
            let allocation = call(c, ALLOCATE, &[0x70, 0x0045_dad8, 0x100, 0])?;
            let engine = c.lw(field(this, STATE_ENGINE));
            let user = c.lb(field(this, STATE_USER));
            let popup = call(c, BUY_POPUP_CTOR, &[allocation, engine, this, user])?;
            let cost = c.lhu(field(entry, TRICK_COST));
            call(c, BUY_POPUP_INIT, &[popup, name, cost, points])?;
            let engine = c.lw(field(this, STATE_ENGINE));
            call(c, PUSH_STATE, &[sx(field(engine, ENGINE_STATES)), popup])?;
        } else {
            play_error(c, this, globals)?;
        }
    }
    Ok(())
}

fn describe_trick(c: &mut Cpu, this: u64, text: u64, left: u64, right: u64) -> Flow {
    let category = c.lb(field(left, WIDGET_DATA));
    let selection = c.lb(field(right, WIDGET_DATA));
    let tricks = interface(c, 6)?;
    interface(c, 0)?;
    let can_assign = trick_query(c, this, tricks, category, selection, CAN_ASSIGN)?;
    if can_assign != 0 && trick_query(c, this, tricks, category, selection, IS_LOCKED)? == 0 {
        set_label(c, text, 0x0045_da70)?;
    } else if c.lb(GAME_PATH) != 0 {
        set_label(c, text, 0x0045_db48)?;
    } else if trick_query(c, this, tricks, category, selection, IS_LOCKED)? != 0 {
        let points = player_points(c, this)?;
        let table = trick_table(c, this, tricks, category)?;
        let entry = trick_entry(table, selection);
        let cost = c.lhu(field(entry, TRICK_COST));
        set_label(
            c,
            text,
            if (points as i64) < cost as i64 {
                0x0045_db30
            } else {
                0x0045_db18
            },
        )?;
    }
    call(c, UPDATE_COST, &[this])?;
    Ok(())
}

pub fn on_widget_action(c: &mut Cpu, this: u64, widget: u64, message: u64, globals: u32) -> Flow {
    // The original dispatch subtracts and shifts a word, ignoring the upper word.
    match message as u32 {
        5 => {
            let parent = c.lw(field(widget, WIDGET_PARENT));
            let left = c.lw(field(this, LEFT_MENU));
            if parent == left {
                let widget_hash = c.lw(field(widget, WIDGET_HASH));
                let hash = call(c, HASH, &[0x004a_14a8])?;
                if widget_hash == hash {
                    back(c, this)?;
                } else {
                    let left = c.lw(field(this, LEFT_MENU));
                    virtual_call(c, left, ACTIVE_SLOT, &[0])?;
                    let right = c.lw(field(this, RIGHT_MENU));
                    call(c, SELECT_INDEX, &[right, 0])?;
                    let right = c.lw(field(this, RIGHT_MENU));
                    virtual_call(c, right, ACTIVE_SLOT, &[1])?;
                    call(c, SELECT_RIGHT, &[this])?;
                    call(c, SHOW_COST, &[this, 1])?;
                    call(c, SHOW_BUY, &[this, 1])?;
                }
            } else if parent == c.lw(field(this, RIGHT_MENU)) {
                choose_trick(c, this, globals)?;
            }
        }
        6 => {
            let parent = c.lw(field(widget, WIDGET_PARENT));
            let right = c.lw(field(this, RIGHT_MENU));
            if parent == right {
                let left = c.lw(field(this, LEFT_MENU));
                virtual_call(c, left, ACTIVE_SLOT, &[1])?;
                let right = c.lw(field(this, RIGHT_MENU));
                virtual_call(c, right, ACTIVE_SLOT, &[0])?;
                let right = c.lw(field(this, RIGHT_MENU));
                let selected = c.lw(field(right, MENU_SELECTED));
                if selected != 0 {
                    crate::widget_support::ui_object_set_color_virtual(
                        c,
                        selected,
                        [1.0, 0.0, 0.0, 0.0],
                    )?;
                }
                let right = c.lw(field(this, RIGHT_MENU));
                call(c, SELECT_INDEX, &[right, 0xff])?;
                call(c, SELECT_LEFT, &[this])?;
                call(c, SHOW_COST, &[this, 0])?;
                call(c, SHOW_BUY, &[this, 0])?;
            } else {
                back(c, this)?;
            }
        }
        7 => {
            let parent = c.lw(field(widget, WIDGET_PARENT));
            if parent == c.lw(field(this, RIGHT_MENU)) {
                let (left, right) = selected_items(c, this);
                if left != 0 && right != 0 {
                    let tricks = interface(c, 6)?;
                    // This path reads both indices after the interface callbacks.
                    let selection = c.lb(field(right, WIDGET_DATA));
                    let category = c.lb(field(left, WIDGET_DATA));
                    let table = trick_table(c, this, tricks, category)?;
                    if c.lw(field(this, PREVIEW_READY)) != 0 {
                        let rider = preview(c, this, globals)?;
                        let animation = c.lw(field(rider, RIDER_ANIMATION));
                        let entry = trick_entry(table, selection);
                        let id = c.lhu(field(entry, TRICK_ANIMATION));
                        c.f[12] = (-1.0f32).to_bits();
                        call(c, PLAY_ANIMATION, &[animation, id, 0])?;
                    }
                }
            }
        }
        1 => {
            let rider = preview(c, this, globals)?;
            c.sw(field(rider, RIDER_MENU_ACTIVE), 1);
            let parent = c.lw(field(widget, WIDGET_PARENT));
            let left = c.lw(field(this, LEFT_MENU));
            let right = c.lw(field(this, RIGHT_MENU));
            if parent == left {
                let show = right != 0 && c.lw(field(widget, WIDGET_DATA)) != u64::MAX;
                call(c, SHOW_EXECUTE, &[this, u64::from(show)])?;
                if show {
                    call(c, REFRESH_TRICKS, &[this])?;
                }
                let text = find_widget(c, this, 0x0045_d920)?;
                if text != 0 {
                    set_label(c, text, if show { 0x0045_dae8 } else { 0x0045_db00 })?;
                }
            } else if right != 0 && parent == right {
                let text = find_widget(c, this, 0x0045_d930)?;
                let (left, right) = selected_items(c, this);
                if left != 0 && right != 0 && text != 0 {
                    describe_trick(c, this, text, left, right)?;
                }
            }
        }
        2 => {
            let rider = preview(c, this, globals)?;
            c.sw(field(rider, RIDER_MENU_ACTIVE), 0);
        }
        _ => {}
    }
    Ok(())
}

pub fn v13(_c: &mut Cpu) {}

macro_rules! second_argument {
    ($c:ident, pair) => {
        abi::arg64($c, 1)
    };
    ($c:ident, globals) => {
        $c.g[GP][0] as u32
    };
}

macro_rules! adapter {
    ($name:ident, $body:ident, $kind:ident) => {
        fn $name(c: &mut Cpu) {
            let (first, second) = (abi::arg64(c, 0), second_argument!(c, $kind));
            let ra = c.g[RA][0];
            if $body(c, first, second).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

adapter!(show_buy_buttons_a, show_buy_buttons, pair);
#[cfg(test)]
adapter!(shutdown_a, shutdown, globals);
#[cfg(test)]
adapter!(on_activate_a, on_activate, pair);
adapter!(uber_dtor_a, uber_dtor, pair);
adapter!(show_cost_a, show_cost, pair);
adapter!(show_execute_info_a, show_execute_info, pair);
#[cfg(test)]
adapter!(init_a, init, globals);
adapter!(update_a, update, globals);
adapter!(credits_dtor_a, credits_dtor, pair);

fn on_child_event_a(c: &mut Cpu) {
    let (this, child, message, ra) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        c.g[RA][0],
    );
    if on_child_event(c, this, child, message).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

adapter!(on_widget_created_a, on_widget_created, pair);

fn on_widget_action_a(c: &mut Cpu) {
    let (this, widget, message, globals, ra) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        c.g[GP][0] as u32,
        c.g[RA][0],
    );
    if on_widget_action(c, this, widget, message, globals).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn v13_a(c: &mut Cpu) {
    v13(c);
    abi::ret(c);
}

fn transition_in_a(c: &mut Cpu) {
    let (this, entering, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = transition_in(c, this, entering) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn on_widget_notify_a(c: &mut Cpu) {
    let (this, widget, message) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let result = on_widget_notify(c, this, widget, message);
    c.g[V0][0] = result;
    abi::ret(c);
}

fn credits_ctor_a(c: &mut Cpu) {
    let (this, engine, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = credits_ctor(c, this, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_4f40,
        on_child_event_a,
        "cFEStateUberTrick_OnChildEvent",
    ),
    (
        0x0018_5268,
        on_widget_action_a,
        "cFEStateUberTrick_OnWidgetAction",
    ),
    (
        0x0018_4780,
        show_buy_buttons_a,
        "cFEStateUberTrick_ShowBuyButtons",
    ),
    (
        0x0018_4bb8,
        transition_in_a,
        "cFEStateUberTrick_TransitionIn",
    ),
    (
        0x0018_59d8,
        on_widget_notify_a,
        "cFEStateUberTrick_OnWidgetNotify",
    ),
    (0x0018_5a18, credits_ctor_a, "cFEOptionsCredits_ctor"),
    (0x001d_d8f0, uber_dtor_a, "cFEStateUberTrick_dtor"),
    (0x0018_4668, show_cost_a, "cFEStateUberTrick_ShowCost"),
    (
        0x0018_4828,
        show_execute_info_a,
        "cFEStateUberTrick_ShowExecuteInfo",
    ),
    (
        0x0018_5080,
        on_widget_created_a,
        "cFEStateUberTrick_OnWidgetCreated",
    ),
    (0x0018_5a70, credits_dtor_a, "cFEOptionsCredits_dtor"),
    (0x001d_d918, v13_a, "cFEStateUberTrick_v13"),
    (0x0018_4c60, update_a, "cFEStateUberTrick_Update"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f150;
    const MAGIC: u32 = 0x6e13_0006;
    const OBJECT: u32 = DATA + 0x2a0000;
    const LEFT: u32 = DATA + 0x2a1000;
    const RIGHT: u32 = DATA + 0x2a2000;
    const WIDGET: u32 = DATA + 0x2a3000;
    const TABLE: u32 = DATA + 0x2a4000;
    const APP: u32 = DATA + 0x2a5000;
    const MODULE: u32 = DATA + 0x2a6000;
    const MODULE2: u32 = DATA + 0x2a6800;
    const ENGINE: u32 = DATA + 0x2a7000;
    const ENGINE2: u32 = DATA + 0x2a7800;
    const PLAYER: u32 = DATA + 0x2a8000;
    const PLAYER_TABLE: u32 = DATA + 0x2a8800;
    const LEFT_ITEM: u32 = DATA + 0x2a9000;
    const RIGHT_ITEM: u32 = DATA + 0x2a9800;
    const TRICKS: u32 = DATA + 0x2ac000;
    const TRICKS_TABLE: u32 = DATA + 0x2ac800;
    const CUSTOM: u32 = DATA + 0x2ad000;
    const CUSTOM_TABLE: u32 = DATA + 0x2ad400;
    const SOUND: u32 = DATA + 0x2ad800;
    const SOUND_TABLE: u32 = DATA + 0x2adc00;
    const RIDER: u32 = DATA + 0x2ae000;
    const TRICK_TABLE: u32 = DATA + 0x2b8000;
    const POPUP: u32 = DATA + 0x2af800;
    const CONTROL: u32 = DATA + 0x2aa000;
    const COUNT: u32 = CONTROL;
    const FIND_COUNT: u32 = CONTROL + 4;
    const PRESENT: u32 = CONTROL + 8;
    const UNWIND: u32 = CONTROL + 12;
    const MUTATE: u32 = CONTROL + 16;
    const SEED: u32 = CONTROL + 20;
    const HASH_MUTATION_AT: u32 = CONTROL + 24;
    const HASH_MUTATION_VALUE: u32 = CONTROL + 28;
    const ASSIGN_RESULT: u32 = CONTROL + 32;
    const LOCKED_FIRST: u32 = CONTROL + 40;
    const LOCKED_SECOND: u32 = CONTROL + 48;
    const LOCKED_CALLS: u32 = CONTROL + 56;
    const POINTS_RESULT: u32 = CONTROL + 64;
    const PREVIOUS_RESULT: u32 = CONTROL + 72;
    const ALLOCATION_RESULT: u32 = CONTROL + 80;
    const POPUP_RESULT: u32 = CONTROL + 88;
    const ACTION_TEST: u32 = CONTROL + 96;
    const UPDATE_TEST: u32 = CONTROL + 100;
    const PREVIEW_RESULT: u32 = CONTROL + 104;
    const RATE_TEST: u32 = CONTROL + 112;
    const JOURNAL: u32 = DATA + 0x2b0000;
    const UPDATE_JOURNAL: u32 = DATA + 0x2b2000;
    const RATE_MANAGER: u32 = DATA + 0x2bb000;
    const RESULT: u32 = DATA + 0x2bf000;
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const SET_ACTIVE: u32 = 0x003a_4a48;
    const RESET_PLAYER: u32 = 0x0014_5b20;
    const CAMERA_SET: u32 = 0x0015_e050;
    const CAMERA_CTOR: u32 = 0x0017_6d68;
    const CAMERA_ANGLES: u32 = 0x0016_6640;
    const CAMERA_BUILD: u32 = 0x0016_6f90;
    const CAMERA_VIEW: u32 = 0x0016_73a0;
    const CAMERA_DTOR: u32 = 0x0017_6da8;
    const COMMIT_TRICKS: u32 = 0x0014_f960;
    const PREVIOUS: u32 = 0x001a_16c0;
    const SOUND_PLAY: u32 = 0x001a_2e58;
    const SET_COLOR: u32 = 0x003a_4af8;
    const SIN_COS: u32 = 0x0031_be50;
    const SET_TRANSFORM: u32 = 0x0019_f3e8;
    const APPLY_TRANSFORM: u32 = 0x0019_f2d0;
    const RIDER_POSITION: u32 = 0xc30;

    fn fake(c: &mut Cpu, target: u32, arity: usize) {
        let index = c.bus.read32(COUNT);
        c.bus.write32(COUNT, index + 1);
        let args = [A0, A1, A2, A3].map(|r| c.g[r][0]);
        let record = JOURNAL + index * 0x60;
        c.bus.write32(record, target);
        for (i, &arg) in args.iter().take(arity).enumerate() {
            let value = if (matches!(
                target,
                CAMERA_CTOR | CAMERA_ANGLES | CAMERA_BUILD | CAMERA_VIEW | CAMERA_DTOR
            ) || target == GET_TRICK_TABLE && i == 3)
                && (crate::difftest::SP - 0x10000..crate::difftest::SP + 0x100)
                    .contains(&(arg as u32))
            {
                0
            } else {
                arg
            };
            c.bus.write64(record + 8 + i as u32 * 8, value);
        }
        for (i, offset) in [
            VTABLE,
            LEFT_MENU,
            RIGHT_MENU,
            CREDITS_POSITION,
            CREDITS_SPEED,
        ]
        .into_iter()
        .enumerate()
        {
            let word = c.bus.read32(OBJECT + offset);
            c.bus.write32(record + 0x28 + i as u32 * 4, word);
        }
        if c.bus.read32(UPDATE_TEST) != 0 {
            let record = UPDATE_JOURNAL + index * 0x40;
            c.bus.write32(record, target);
            for (i, address) in [
                OBJECT + PREVIEW_READY,
                RIDER + RIDER_ANIMATION_PENDING,
                RIDER + RIDER_ANIMATION,
            ]
            .into_iter()
            .enumerate()
            {
                let word = c.bus.read32(address);
                c.bus.write32(record + 4 + i as u32 * 4, word);
            }
            if target == APPLY_TRANSFORM {
                for i in 0..8 {
                    let word = c.bus.read32(RIDER + RIDER_POSITION + i * 4);
                    c.bus.write32(record + 0x10 + i * 4, word);
                }
            }
        }
        for reg in A0 + arity..=A3 {
            c.g[reg][0] = 0;
        }
        if c.bus.read32(RATE_TEST) == 0 {
            fakes::fake_call(c, target);
        } else {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
        match target {
            LIST_FIRST => c.g[V0][0] = LEFT as u64,
            HASH => {
                let mut bytes = Vec::new();
                let mut address = args[0] as u32;
                while c.bus.read8(address) != 0 {
                    bytes.push(c.bus.read8(address));
                    address += 1;
                }
                c.g[V0][0] = sx(crate::ui_boundaries::str_hash_bytes(&bytes));
                if index == c.bus.read32(HASH_MUTATION_AT) {
                    let hash = c.bus.read32(HASH_MUTATION_VALUE);
                    c.bus.write32(WIDGET + WIDGET_HASH, hash);
                }
            }
            FIND_OBJECT => {
                let n = c.bus.read32(FIND_COUNT);
                c.bus.write32(FIND_COUNT, n + 1);
                c.g[V0][0] = if c.bus.read32(PRESENT) & (1 << n) == 0 {
                    0
                } else {
                    WIDGET as u64
                };
            }
            CREATE_SCREEN => {
                c.g[V0][0] = if c.bus.read32(SEED) % 2 == 0 {
                    0
                } else {
                    LEFT as u64
                }
            }
            GET_BE => c.g[V0][0] = APP as u64,
            GET_INTERFACE => {
                c.g[V0][0] = if args[1] == 6 {
                    TRICKS as u64
                } else {
                    PLAYER as u64
                }
            }
            GET_CHARACTER => {
                c.g[V0][0] =
                    [0, 7, 0x1234_5678_0000_0080, u64::MAX][c.bus.read32(SEED) as usize % 4]
            }
            CAMERA_CTOR => {
                for offset in (0..0x390).step_by(4) {
                    c.bus.write32((args[0] as u32).wrapping_add(offset), 0);
                }
            }
            CAMERA_ANGLES => {
                for (i, offset) in [0x20, 0x24, 0x28, 0x2c, 0x40, 0x44, 0x48, 0x4c]
                    .into_iter()
                    .enumerate()
                {
                    let value = c.bus.read32((args[0] as u32).wrapping_add(offset));
                    c.bus.write32(record + 0x40 + i as u32 * 4, value);
                }
            }
            CAMERA_VIEW => {
                for (i, rotation) in [0x3e00_0000, 0x3e80_0000, 0xbe00_0000, 0x3f40_0000]
                    .into_iter()
                    .enumerate()
                {
                    let position = c
                        .bus
                        .read32((args[1] as u32).wrapping_add(0x40 + 4 * i as u32));
                    c.bus
                        .write32((args[0] as u32).wrapping_add(4 * i as u32), position);
                    c.bus
                        .write32((args[0] as u32).wrapping_add(0x10 + 4 * i as u32), rotation);
                }
            }
            GET_PREVIEW => {
                c.g[V0][0] = if c.bus.read32(UPDATE_TEST) != 0 {
                    c.bus.read64(PREVIEW_RESULT)
                } else {
                    RIDER as u64
                }
            }
            CAN_ASSIGN => c.g[V0][0] = c.bus.read64(ASSIGN_RESULT),
            IS_LOCKED => {
                let n = c.bus.read32(LOCKED_CALLS);
                c.bus.write32(LOCKED_CALLS, n + 1);
                c.g[V0][0] = c
                    .bus
                    .read64(if n == 0 { LOCKED_FIRST } else { LOCKED_SECOND });
            }
            GET_POINTS => c.g[V0][0] = c.bus.read64(POINTS_RESULT),
            GET_TRICK_TABLE => {
                c.g[V0][0] = TRICK_TABLE as u64;
                c.bus.write32(args[3] as u32, 6);
            }
            PREVIOUS => c.g[V0][0] = c.bus.read64(PREVIOUS_RESULT),
            ALLOCATE => c.g[V0][0] = c.bus.read64(ALLOCATION_RESULT),
            BUY_POPUP_CTOR => c.g[V0][0] = c.bus.read64(POPUP_RESULT),
            _ => {}
        }
        if c.bus.read32(MUTATE) != 0 {
            match target {
                HASH => c.bus.write32(OBJECT + STATE_ENGINE, ENGINE2),
                RESET_PLAYER => c.bus.write8(OBJECT + STATE_USER, 0xff),
                PREVIEW_VISIBLE => c.bus.write8(OBJECT + STATE_USER, 1),
                CAMERA_DTOR => {
                    c.bus.write32(GAME_GP - CAMERA_FOV_GP_OFFSET, 0x3f10_0000);
                    c.bus.write32(OBJECT + STATE_ENGINE, ENGINE);
                }
                FIND_MENU => c.bus.write32(OBJECT + STATE_ENGINE, ENGINE),
                GET_INTERFACE if c.bus.read32(ACTION_TEST) != 0 => {
                    c.bus.write8(LEFT_ITEM + WIDGET_DATA, 1);
                    c.bus.write8(RIGHT_ITEM + WIDGET_DATA, 2);
                }
                GET_TRICK_TABLE => c.bus.write32(OBJECT + PREVIEW_READY, 1),
                ALLOCATE | BUY_POPUP_CTOR => {
                    c.bus.write32(OBJECT + STATE_ENGINE, ENGINE2);
                    c.bus
                        .write16(TRICK_TABLE + 2 * TRICK_ENTRY_BYTES + TRICK_COST, 234);
                }
                PREVIOUS => c.bus.write32(OBJECT + STATE_ENGINE, ENGINE2),
                _ => {}
            }
            if c.bus.read32(UPDATE_TEST) != 0 {
                match target {
                    RESET_ANIMATION => {
                        c.bus.write32(RIDER + RIDER_ANIMATION, RIGHT);
                        c.bus.write32(RIDER + RIDER_ANIMATION_PENDING, 0x3456);
                    }
                    PLAY_ANIMATION => {
                        c.bus
                            .write32(GAME_GP - PREVIEW_ANGLE_GP_OFFSET, (-2.4f32).to_bits());
                        c.bus.write32(PREVIEW_AXES[2], 0.25f32.to_bits());
                        c.bus.write32(PREVIEW_AXES[2] + 4, (-0.5f32).to_bits());
                        c.bus.write32(PREVIEW_AXES[2] + 8, 0.75f32.to_bits());
                        c.bus.write32(OBJECT + PREVIEW_READY, 7);
                    }
                    APPLY_TRANSFORM => {
                        c.bus.write32(APP + APP_MODULE, MODULE2);
                        c.bus.write8(OBJECT + STATE_USER, 0xff);
                        c.bus.write32(OBJECT + PREVIEW_READY, 3);
                        c.f[12] = 0x3f40_0000;
                    }
                    _ => {}
                }
            }
        }
        if c.bus.read32(MUTATE) != 0 && target == SELECT_LEFT {
            c.bus.write32(OBJECT + LEFT_MENU, RIGHT);
            c.bus.write32(OBJECT + RIGHT_MENU, LEFT);
        }
        if c.bus.read32(MUTATE) != 0 && target == SET_ACTIVE && index % 2 == 1 {
            c.bus.write32(OBJECT + RIGHT_MENU, WIDGET);
        }
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (index as u64) << 32 ^ i as u64);
        }
        if index == c.bus.read32(UNWIND) {
            c.pc = 0xdead_1306;
        }
    }

    macro_rules! fakes {
        ($(($name:ident, $previous:ident, $shard:ident, $slot:ident, $old:ident, $target:expr, $arity:expr)),* $(,)?) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, &$previous, ssx3_ee::$shard::$old);
                    }
                    fake(c, $target, $arity);
                }
            )*
            fn arm(c: &mut Cpu) {
                $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $name, &$previous);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fakes!(
        (
            first,
            P_FIRST,
            s13,
            OVERRIDE_00397840,
            f_00397840__generated,
            LIST_FIRST,
            1
        ),
        (
            hash,
            P_HASH,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            HASH,
            1
        ),
        (
            find,
            P_FIND,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            FIND_OBJECT,
            2
        ),
        (
            visible,
            P_VISIBLE,
            s13,
            OVERRIDE_003A4A88,
            f_003a4a88__generated,
            SET_VISIBLE,
            2
        ),
        (
            active,
            P_ACTIVE,
            s13,
            OVERRIDE_003A4A48,
            f_003a4a48__generated,
            SET_ACTIVE,
            2
        ),
        (
            preview,
            P_PREVIEW,
            s03,
            OVERRIDE_001A0570,
            f_001a0570__generated,
            PREVIEW_VISIBLE,
            3
        ),
        (
            shutdown,
            P_SHUTDOWN,
            s13,
            OVERRIDE_0039E4A0,
            f_0039e4a0__generated,
            STATE_SHUTDOWN,
            1
        ),
        (
            refresh,
            P_REFRESH,
            s02,
            OVERRIDE_00183DE0,
            f_00183de0__generated,
            REFRESH_TRICKS,
            1
        ),
        (
            select,
            P_SELECT,
            s02,
            OVERRIDE_00183B08,
            f_00183b08__generated,
            SELECT_LEFT,
            1
        ),
        (
            activate,
            P_ACTIVATE,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            STATE_ACTIVATE,
            2
        ),
        (
            ctor,
            P_CTOR,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            STATE_CTOR,
            2
        ),
        (
            dtor,
            P_DTOR,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            STATE_DTOR,
            2
        ),
        (
            create_screen,
            P_CREATE,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            CREATE_SCREEN,
            4
        ),
        (
            play_frame,
            P_PLAY_FRAME,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            PLAY_FRAME,
            3
        ),
        (
            backend,
            P_BE,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            GET_BE,
            0
        ),
        (
            interface,
            P_INTERFACE,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            GET_INTERFACE,
            2
        ),
        (
            character,
            P_CHARACTER,
            s01,
            OVERRIDE_00147488,
            f_00147488__generated,
            GET_CHARACTER,
            2
        ),
        (
            reset_player,
            P_RESET_PLAYER,
            s01,
            OVERRIDE_00145B20,
            f_00145b20__generated,
            RESET_PLAYER,
            1
        ),
        (
            request,
            P_REQUEST,
            s03,
            OVERRIDE_001A0508,
            f_001a0508__generated,
            REQUEST_CHARACTER,
            4
        ),
        (
            find_menu,
            P_FIND_MENU,
            s13,
            OVERRIDE_00398380,
            f_00398380__generated,
            FIND_MENU,
            2
        ),
        (
            audio,
            P_AUDIO,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            GET_AUDIO,
            0
        ),
        (
            audio_mode,
            P_AUDIO_MODE,
            s07,
            OVERRIDE_0028F140,
            f_0028f140__generated,
            AUDIO_MODE,
            2
        ),
        (
            show_cost,
            P_SHOW_COST,
            s02,
            OVERRIDE_00184668,
            f_00184668__generated,
            SHOW_COST,
            2
        ),
        (
            show_buy,
            P_SHOW_BUY,
            s02,
            OVERRIDE_00184780,
            f_00184780__generated,
            SHOW_BUY,
            2
        ),
        (
            camera_ctor,
            P_CAMERA_CTOR,
            s02,
            OVERRIDE_00176D68,
            f_00176d68__generated,
            CAMERA_CTOR,
            1
        ),
        (
            camera_angles,
            P_CAMERA_ANGLES,
            s02,
            OVERRIDE_00166640,
            f_00166640__generated,
            CAMERA_ANGLES,
            2
        ),
        (
            camera_build,
            P_CAMERA_BUILD,
            s02,
            OVERRIDE_00166F90,
            f_00166f90__generated,
            CAMERA_BUILD,
            1
        ),
        (
            camera_view,
            P_CAMERA_VIEW,
            s02,
            OVERRIDE_001673A0,
            f_001673a0__generated,
            CAMERA_VIEW,
            2
        ),
        (
            camera_dtor,
            P_CAMERA_DTOR,
            s02,
            OVERRIDE_00176DA8,
            f_00176da8__generated,
            CAMERA_DTOR,
            2
        ),
        (
            spend,
            P_SPEND,
            s01,
            OVERRIDE_00150B48,
            f_00150b48__generated,
            SPEND_POINTS,
            4
        ),
        (
            buy,
            P_BUY,
            s01,
            OVERRIDE_0014FE08,
            f_0014fe08__generated,
            BUY_TRICK,
            4
        ),
        (
            commit,
            P_COMMIT,
            s01,
            OVERRIDE_0014F960,
            f_0014f960__generated,
            COMMIT_TRICKS,
            1
        ),
        (
            update_cost,
            P_UPDATE_COST,
            s02,
            OVERRIDE_00184520,
            f_00184520__generated,
            UPDATE_COST,
            1
        ),
        (
            unicode,
            P_UNICODE,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            SET_UNICODE,
            2
        ),
        (
            ascii,
            P_ASCII,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            SET_ASCII,
            2
        ),
        (
            select_right,
            P_SELECT_RIGHT,
            s02,
            OVERRIDE_00183C08,
            f_00183c08__generated,
            SELECT_RIGHT,
            1
        ),
        (
            select_index,
            P_SELECT_INDEX,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            SELECT_INDEX,
            2
        ),
        (
            assignable,
            P_ASSIGNABLE,
            s01,
            OVERRIDE_00150048,
            f_00150048__generated,
            CAN_ASSIGN,
            4
        ),
        (
            locked,
            P_LOCKED,
            s01,
            OVERRIDE_0014FFB8,
            f_0014ffb8__generated,
            IS_LOCKED,
            4
        ),
        (
            assign,
            P_ASSIGN,
            s01,
            OVERRIDE_0014FD80,
            f_0014fd80__generated,
            ASSIGN_TRICK,
            4
        ),
        (
            get_points,
            P_POINTS,
            s01,
            OVERRIDE_00150928,
            f_00150928__generated,
            GET_POINTS,
            3
        ),
        (
            get_table,
            P_TABLE,
            s01,
            OVERRIDE_0014FF90,
            f_0014ff90__generated,
            GET_TRICK_TABLE,
            4
        ),
        (
            trick_name,
            P_TRICK_NAME,
            s00,
            OVERRIDE_00116938,
            f_00116938__generated,
            TRICK_NAME,
            1
        ),
        (
            allocate,
            P_ALLOCATE,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            ALLOCATE,
            4
        ),
        (
            popup_ctor,
            P_POPUP_CTOR,
            s04,
            OVERRIDE_001CABA8,
            f_001caba8__generated,
            BUY_POPUP_CTOR,
            4
        ),
        (
            popup_init,
            P_POPUP_INIT,
            s04,
            OVERRIDE_001CAF58,
            f_001caf58__generated,
            BUY_POPUP_INIT,
            4
        ),
        (
            push,
            P_PUSH,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            PUSH_STATE,
            2
        ),
        (
            switch,
            P_SWITCH,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            SWITCH_STATE,
            2
        ),
        (
            get_preview,
            P_PREVIEW_RIDER,
            s03,
            OVERRIDE_001A0548,
            f_001a0548__generated,
            GET_PREVIEW,
            2
        ),
        (
            play_animation,
            P_PLAY_ANIMATION,
            s10,
            OVERRIDE_003128E8,
            f_003128e8__generated,
            PLAY_ANIMATION,
            3
        ),
        (
            show_execute,
            P_SHOW_EXECUTE,
            s02,
            OVERRIDE_00184828,
            f_00184828__generated,
            SHOW_EXECUTE,
            2
        ),
        (
            previous,
            P_PREVIOUS,
            s03,
            OVERRIDE_001A16C0,
            f_001a16c0__generated,
            PREVIOUS,
            4
        ),
        (
            sound,
            P_SOUND,
            s03,
            OVERRIDE_001A2E58,
            f_001a2e58__generated,
            SOUND_PLAY,
            3
        ),
        (
            reset_animation,
            P_RESET_ANIMATION,
            s10,
            OVERRIDE_00311A50,
            f_00311a50__generated,
            RESET_ANIMATION,
            1
        ),
        (
            apply_transform,
            P_APPLY_TRANSFORM,
            s03,
            OVERRIDE_0019F2D0,
            f_0019f2d0__generated,
            APPLY_TRANSFORM,
            1
        ),
        (
            base_update,
            P_BASE_UPDATE,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            BASE_UPDATE,
            1
        ),
    );

    static P_CAMERA: AtomicUsize = AtomicUsize::new(0);
    fn camera_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &P_CAMERA, ssx3_ee::s01::f_0015e050__generated);
        }
        ssx3_ee::s01::f_0015e050__generated(c);
    }

    static P_COLOR: AtomicUsize = AtomicUsize::new(0);
    fn color_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &P_COLOR, ssx3_ee::s13::f_003a4af8__generated);
        }
        ssx3_ee::s13::f_003a4af8__generated(c);
    }

    static P_SIN_COS: AtomicUsize = AtomicUsize::new(0);
    fn sin_cos_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &P_SIN_COS, ssx3_ee::s10::f_0031be50__generated);
        }
        ssx3_ee::s10::f_0031be50__generated(c);
    }

    static P_TRANSFORM: AtomicUsize = AtomicUsize::new(0);
    fn transform_old(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &P_TRANSFORM, ssx3_ee::s03::f_0019f3e8__generated);
        }
        ssx3_ee::s03::f_0019f3e8__generated(c);
    }

    fn internal_calls(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            CAMERA_SET | SET_COLOR | SIN_COS | SET_TRANSFORM => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        crate::difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm(c);
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0015E050),
            camera_old,
            &P_CAMERA,
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A4AF8),
            color_old,
            &P_COLOR,
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
            sin_cos_old,
            &P_SIN_COS,
        );
        hook(
            addr_of_mut!(ssx3_ee::s03::OVERRIDE_0019F3E8),
            transform_old,
            &P_TRANSFORM,
        );
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[A0][0] = 0x1234_5678_0000_0000 | OBJECT as u64;
        c.g[A1][0] = [0, 1, 0xffff_ffff_0000_0000, u64::MAX][seed as usize % 4];
        c.bus.write32(COUNT, 0);
        c.bus.write32(FIND_COUNT, 0);
        c.bus.write32(
            PRESENT,
            if seed < 64 {
                seed.wrapping_mul(0x9e37) >> 8 & 63
            } else {
                63
            },
        );
        c.bus
            .write32(UNWIND, if seed < 64 { u32::MAX } else { seed - 64 });
        if seed >= 64 && entry == 0x0018_4bb8 {
            c.g[A1][0] = 1;
        }
        c.bus.write32(MUTATE, seed / 4 % 2);
        c.bus.write32(SEED, seed);
        c.bus.write32(HASH_MUTATION_AT, u32::MAX);
        c.bus.write32(HASH_MUTATION_VALUE, 0);
        c.bus.write32(ACTION_TEST, 0);
        c.bus.write32(UPDATE_TEST, 0);
        c.bus.write64(PREVIEW_RESULT, RIDER as u64);
        c.bus.write32(RATE_TEST, 0);
        c.bus.write64(ASSIGN_RESULT, 0);
        c.bus.write64(LOCKED_FIRST, 0);
        c.bus.write64(LOCKED_SECOND, 0);
        c.bus.write32(LOCKED_CALLS, 0);
        c.bus.write64(POINTS_RESULT, 500);
        c.bus.write64(
            PREVIOUS_RESULT,
            if seed % 2 == 0 {
                0
            } else {
                0x1234_5678_0000_0042
            },
        );
        c.bus.write64(ALLOCATION_RESULT, POPUP as u64);
        c.bus
            .write64(POPUP_RESULT, 0x1234_5678_0000_0000 | POPUP as u64);
        c.bus.write32(OBJECT + STATE_ENGINE, ENGINE);
        c.bus.write32(
            OBJECT + LEFT_MENU,
            if seed < 64 && seed % 3 == 0 { 0 } else { LEFT },
        );
        c.bus.write32(
            OBJECT + RIGHT_MENU,
            if seed < 64 && seed % 3 == 1 { 0 } else { RIGHT },
        );
        c.bus
            .write8(OBJECT + STATE_USER, [0, 1, 0xff, 0x80][seed as usize % 4]);
        c.bus.write32(GAME_GP - APP_GP_OFFSET, APP);
        c.bus.write32(
            APP + APP_MODULE,
            if seed < 64 && seed % 2 == 0 {
                0
            } else {
                MODULE
            },
        );
        c.bus.write32(PLAYER + INTERFACE_VTABLE, PLAYER_TABLE);
        c.bus.write16(PLAYER_TABLE + INTERFACE_RESET_SLOT, 0);
        c.bus
            .write32(PLAYER_TABLE + INTERFACE_RESET_SLOT + 4, RESET_PLAYER);
        c.bus.write32(TRICKS + INTERFACE_VTABLE, TRICKS_TABLE);
        c.bus.write16(TRICKS_TABLE + INTERFACE_COMMIT_SLOT, 0);
        c.bus
            .write32(TRICKS_TABLE + INTERFACE_COMMIT_SLOT + 4, COMMIT_TRICKS);
        c.bus.write32(LEFT + MENU_SELECTED, LEFT_ITEM);
        c.bus.write32(RIGHT + MENU_SELECTED, RIGHT_ITEM);
        c.bus.write32(WIDGET + MENU_SELECTED, RIGHT_ITEM);
        c.bus.write8(
            LEFT_ITEM + WIDGET_DATA,
            [0, 1, 0x80, 0xff][seed as usize % 4],
        );
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE2 + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, CUSTOM_TABLE);
        c.bus.write16(CUSTOM_TABLE + PREVIOUS_STATE_SLOT, 0);
        c.bus
            .write32(CUSTOM_TABLE + PREVIOUS_STATE_SLOT + 4, PREVIOUS);
        c.bus.write32(ENGINE + ENGINE_SOUND, SOUND);
        c.bus.write32(ENGINE2 + ENGINE_SOUND, SOUND);
        c.bus.write32(SOUND + SOUND_VTABLE, SOUND_TABLE);
        c.bus
            .write32(GAME_GP + SOUND_GP_OFFSET + SOUND_VTABLE, SOUND_TABLE);
        c.bus.write16(SOUND_TABLE + PLAY_SOUND_SLOT, 0);
        c.bus.write32(SOUND_TABLE + PLAY_SOUND_SLOT + 4, SOUND_PLAY);
        c.bus.write32(RIDER + RIDER_ANIMATION, LEFT);
        c.bus.write32(LEFT_ITEM + VTABLE, TABLE);
        c.bus.write32(RIGHT_ITEM + VTABLE, TABLE);
        c.bus.write16(TABLE + 0x58, 0);
        c.bus.write32(TABLE + 0x5c, SET_COLOR);
        for index in -128i32..=127 {
            let entry = TRICK_TABLE.wrapping_add((index as u32).wrapping_mul(TRICK_ENTRY_BYTES));
            c.bus
                .write16(entry + TRICK_ANIMATION, (0x1b4i32 + index) as u16);
            c.bus.write16(entry + TRICK_ID, (0x100i32 + index) as u16);
            c.bus.write16(entry + TRICK_COST, 200);
        }
        c.bus.write8(
            RIGHT_ITEM + WIDGET_DATA,
            [3, 0, 0x80, 0xff][seed as usize % 4],
        );
        for object in [LEFT, RIGHT, WIDGET] {
            c.bus.write32(object + VTABLE, TABLE);
        }
        for (slot, target) in [(VISIBLE_SLOT, SET_VISIBLE), (ACTIVE_SLOT, SET_ACTIVE)] {
            c.bus.write16(
                TABLE + slot,
                [0, 0x10, (-0x10i16) as u16][seed as usize % 3],
            );
            c.bus.write32(TABLE + slot + 4, target);
        }
    }

    fn update_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0018_4c60);
        // The `.lit4` constants of the real old `Math_SinCos` the old side composes (`gp -
        // 0x2ec0`: 2/pi, pi/2 and the sine polynomial, the values the typed core uses). On hash
        // words the old range reduction leaves a different remainder in `f12`, which the next
        // calls observe.
        {
            use ssx3_game_util::math_sincos::{HALF_PI, SIN_POLY, TWO_OVER_PI};
            let words = [
                TWO_OVER_PI,
                HALF_PI,
                SIN_POLY[0],
                SIN_POLY[1],
                SIN_POLY[2],
                SIN_POLY[3],
            ];
            crate::difftest::put_words(c, 0x004a_0230, &words.map(|v| v.0));
        }
        c.bus.write32(UPDATE_TEST, 1);
        c.bus.write32(MUTATE, seed / 8 % 2);
        c.bus.write32(APP + APP_MODULE, MODULE);
        c.bus.write8(
            OBJECT + STATE_USER,
            [0, 1, 0xff, 0x80][seed as usize / 8 % 4],
        );
        c.bus.write64(
            PREVIEW_RESULT,
            RIDER as u64
                | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][(seed as usize / 8) % 3],
        );
        let mode = if seed >= 64 { 6 } else { seed % 8 };
        c.bus.write32(
            OBJECT + PREVIEW_READY,
            if mode != 0 {
                0
            } else if seed / 8 % 2 == 0 {
                1
            } else {
                u32::MAX
            },
        );
        c.bus.write32(
            RIDER + RIDER_KIND,
            match mode {
                1 => 10,
                2 => u32::MAX,
                _ => {
                    if seed / 8 % 2 == 0 {
                        0
                    } else {
                        9
                    }
                }
            },
        );
        c.bus.write32(RIDER + RIDER_TEXTURES, u32::from(mode != 3));
        c.bus.write32(RIDER + RIDER_MODELS, u32::from(mode != 4));
        c.bus
            .write32(RIDER + RIDER_ANIMATION, if mode == 5 { 0 } else { LEFT });
        c.bus.write32(RIDER + RIDER_ANIMATION_PENDING, 0x1357);
        let angle =
            [1.0821042f32, 0.0, -1.7453294, 2.4, -2.4, 6.0, -6.0, 0.125][(seed as usize / 8) % 8];
        c.bus
            .write32(GAME_GP - PREVIEW_ANGLE_GP_OFFSET, angle.to_bits());
        for (axis_index, axis) in PREVIEW_AXES.into_iter().enumerate() {
            for lane in 0..3 {
                let value = if seed / 16 % 2 == 0 {
                    f32::from(u8::from(axis_index == lane as usize))
                } else {
                    (axis_index as f32 + 1.0) * 0.125 - (lane as f32 + 1.0) * 0.25
                };
                c.bus.write32(axis + lane * 4, value.to_bits());
            }
        }
    }

    macro_rules! boundary {
        ($test:ident, $shard:ident, $old:ident, $typed:ident, $entry:expr, $seeds:expr, $returns:expr) => {
            #[test]
            fn $test() {
                fn old(c: &mut Cpu) {
                    ssx3_ee::$shard::$old(c);
                    if $returns {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                fn native(c: &mut Cpu) {
                    $typed(c);
                    if $returns {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                fakes::boundary(old, native, $seeds, &|c, seed| setup(c, seed, $entry));
            }
        };
    }

    // Both widgets present/absent, wide truth values, signed adjustments and each call's unwind.
    boundary!(
        show_buy_buttons_boundary,
        s02,
        f_00184780__generated,
        show_buy_buttons_a,
        0x0018_4780,
        84,
        false
    );
    // Null/live module, signed player ids, preview and base shutdown unwinds.
    boundary!(
        shutdown_boundary,
        s02,
        f_00184b70__generated,
        shutdown_a,
        0x0018_4b70,
        72,
        false
    );
    // Entering/leaving, including a high-word-only true value and refresh unwinding.
    boundary!(
        transition_in_boundary,
        s02,
        f_00184bb8__generated,
        transition_in_a,
        0x0018_4bb8,
        72,
        true
    );
    // Null menus, live repointing by callbacks, signed this deltas and call unwinds.
    boundary!(
        on_activate_boundary,
        s02,
        f_00184be0__generated,
        on_activate_a,
        0x0018_4be0,
        80,
        false
    );

    #[test]
    fn on_widget_notify_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s02::f_001859d8__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn native(c: &mut Cpu) {
            on_widget_notify_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        // The right menu consumes only 9; other menus consume exactly 8 and 9.
        // Includes noncanonical high words in both the widget and the message.
        fakes::boundary_mapped(
            old,
            native,
            28,
            &|c, seed| {
                setup(c, seed, 0x0018_59d8);
                c.bus.write32(OBJECT + RIGHT_MENU, RIGHT);
                c.g[A1][0] = [
                    RIGHT as u64,
                    LEFT as u64,
                    0x1234_0000_0000 | RIGHT as u64,
                    0,
                ][seed as usize % 4];
                c.g[A2][0] = [0, 7, 8, 9, 10, u64::MAX, 0x100_0000_0009][(seed / 4) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Base constructor unwind, all initialized fields, and a full-width self result.
    boundary!(
        credits_ctor_boundary,
        s02,
        f_00185a18__generated,
        credits_ctor_a,
        0x0018_5a18,
        68,
        true
    );
    // Flags pass through in full; vtable is installed before the base destructor.
    boundary!(
        uber_dtor_boundary,
        s04,
        f_001dd8f0__generated,
        uber_dtor_a,
        0x001d_d8f0,
        68,
        false
    );
    // Independent missing/present objects, wide visibility and unwind before every subsequent callback.
    boundary!(
        show_cost_boundary,
        s02,
        f_00184668__generated,
        show_cost_a,
        0x0018_4668,
        84,
        false
    );
    boundary!(
        show_execute_info_boundary,
        s02,
        f_00184828__generated,
        show_execute_info_a,
        0x0018_4828,
        90,
        false
    );

    #[test]
    fn init_boundary() {
        // Screen failure/success; signed character narrowing; live user, engine and FOV reads.
        // The real old camera producer is composed; its external algorithm calls and vector
        // inputs remain journaled, including all their unwind continuations.
        fakes::boundary_mapped(
            ssx3_ee::s02::f_001849b0__generated,
            init_a,
            100,
            &|c, seed| {
                setup(c, seed, 0x0018_49b0);
                c.bus.write32(APP + APP_MODULE, MODULE);
                c.bus.write32(0x004c_53a0, 0x3f80_0000);
            },
            internal_calls,
            &[],
        );
    }

    #[test]
    fn update_boundary() {
        // Already initialized, invalid/negative rider kinds, missing textures/models,
        // null/live animation, signed users and wide rider pointers. Real old sin/cos
        // and transform producers are composed; all external calls, flags, and eight
        // produced transform words remain journaled. Callbacks repoint the animation
        // and module and change the angle/axis/user/readiness; each external call unwinds.
        fakes::boundary_mapped(
            ssx3_ee::s02::f_00184c60__generated,
            update_a,
            80,
            &update_setup,
            internal_calls,
            &[],
        );
    }

    #[test]
    fn update_initializes_preview_once_at_every_rate() {
        use ssx3_game_base::tick;

        let run = |hz: u32, via_adapter: bool| {
            let mut c = crate::difftest::fresh();
            update_setup(&mut c, 6);
            c.bus.write32(MUTATE, 0);
            c.bus.write32(UNWIND, u32::MAX);
            c.bus.write32(RATE_TEST, 1);
            // Keep the rate fixture inside this module's assigned range.
            c.bus.write32(tick::APPMAN_PTR, RATE_MANAGER);
            c.bus.write32(RATE_MANAGER + tick::APPMAN_RATE, hz);
            c.bus
                .write32(RATE_MANAGER + tick::APPMAN_STEP, tick::step_bits(hz));
            let this = c.g[A0][0];
            for frame in 0..hz / 60 {
                if via_adapter {
                    // Each ABI invocation supplies this anew: callees deliberately clobber a0.
                    c.g[A0][0] = this;
                    update_a(&mut c);
                } else {
                    update(&mut c, this, GAME_GP).expect("preview update must return");
                }
                assert_ne!(
                    c.g[A0][0], this,
                    "fixture must retain caller-saved clobbers"
                );
                assert_eq!(
                    c.bus.read32(OBJECT + PREVIEW_READY),
                    1,
                    "{hz} Hz frame {frame}"
                );
                assert_eq!(c.bus.read32(COUNT), 6 + frame, "{hz} Hz frame {frame}");
                let last = JOURNAL + (5 + frame) * 0x60;
                assert_eq!(c.bus.read32(last), BASE_UPDATE);
                assert_eq!(c.bus.read64(last + 8), this);
            }
            let transform: [u32; 8] =
                std::array::from_fn(|i| c.bus.read32(RIDER + RIDER_POSITION + 4 * i as u32));
            let targets = [
                GET_PREVIEW,
                RESET_ANIMATION,
                PLAY_ANIMATION,
                APPLY_TRANSFORM,
                PREVIEW_VISIBLE,
                BASE_UPDATE,
            ];
            let mut calls = [0; 6];
            for index in 0..c.bus.read32(COUNT) {
                let target = c.bus.read32(JOURNAL + index * 0x60);
                if let Some(i) = targets.iter().position(|&entry| entry == target) {
                    calls[i] += 1;
                }
            }
            assert_eq!(calls, [1, 1, 1, 1, 1, hz / 60], "{hz} Hz");
            assert_eq!(c.bus.read32(OBJECT + PREVIEW_READY), 1, "{hz} Hz");
            assert_eq!(c.bus.read32(RIDER + RIDER_ANIMATION_PENDING), 1, "{hz} Hz");
            transform
        };
        let at_60 = run(60, false);
        for hz in [60, 120, 240] {
            assert_eq!(run(hz, false), at_60, "{hz} Hz native");
            assert_eq!(run(hz, true), at_60, "{hz} Hz adapter");
        }
    }

    #[test]
    fn on_child_event_boundary() {
        // All message exits, accepted/cancelled purchase, missing/present label,
        // full-width character forwarding and unwind at every call.
        fakes::boundary(
            ssx3_ee::s02::f_00184f40__generated,
            on_child_event_a,
            100,
            &|c, seed| {
                setup(c, seed, 0x0018_4f40);
                c.bus.write32(OBJECT + LEFT_MENU, LEFT);
                c.bus.write32(OBJECT + RIGHT_MENU, RIGHT);
                c.g[A1][0] = WIDGET as u64;
                c.g[A2][0] = [0x15, 0x16, 0x100_0000_0016, 0x16][seed as usize % 4];
                c.bus
                    .write32(WIDGET + POPUP_ACCEPTED, u32::from(seed % 8 != 3));
                c.bus.write32(
                    WIDGET + POPUP_AMOUNT,
                    [0, 150, 0xffff_ffff][seed as usize % 3],
                );
                if seed >= 64 {
                    c.g[A2][0] = 0x16;
                    c.bus.write32(WIDGET + POPUP_ACCEPTED, 1);
                    c.bus.write32(PRESENT, 1);
                }
            },
        );
    }

    #[test]
    fn on_widget_created_boundary() {
        // Every text/menu/back/unknown name, the complete unmatched loop,
        // callback mutation of the next name comparison, and callee unwinds.
        let names = [
            0x004a_1468,
            0x004a_1478,
            0x0045_da88,
            0x004a_1488,
            0x004a_1498,
            0x004a_14a0,
            0x004a_14a8,
            0x0045_dac8,
            0x0045_da18,
            0,
        ];
        fakes::boundary(
            ssx3_ee::s02::f_00185080__generated,
            on_widget_created_a,
            120,
            &|c, seed| {
                setup(c, seed, 0x0018_5080);
                c.g[A1][0] = 0x1234_5678_0000_0000 | WIDGET as u64;
                let name = names[seed as usize % names.len()];
                let mut bytes = Vec::new();
                let mut address = name;
                if address != 0 {
                    while c.bus.read8(address) != 0 {
                        bytes.push(c.bus.read8(address));
                        address += 1;
                    }
                }
                let hash = if name == 0 {
                    0x1234_5678
                } else {
                    crate::ui_boundaries::str_hash_bytes(&bytes)
                };
                c.bus.write32(WIDGET + WIDGET_HASH, hash);
                if seed / 10 % 2 == 1 {
                    c.bus.write32(HASH_MUTATION_AT, 0);
                    let mut bytes = Vec::new();
                    let mut address = 0x004a_1478;
                    while c.bus.read8(address) != 0 {
                        bytes.push(c.bus.read8(address));
                        address += 1;
                    }
                    c.bus.write32(
                        HASH_MUTATION_VALUE,
                        crate::ui_boundaries::str_hash_bytes(&bytes),
                    );
                }
                if seed >= 64 {
                    c.bus.write32(WIDGET + WIDGET_HASH, 0x1234_5678);
                    c.bus.write32(HASH_MUTATION_AT, u32::MAX);
                }
                if seed == 104 {
                    let mut bytes = Vec::new();
                    let mut p = 0x004a_1468;
                    while c.bus.read8(p) != 0 {
                        bytes.push(c.bus.read8(p));
                        p += 1;
                    }
                    c.bus.write32(
                        WIDGET + WIDGET_HASH,
                        crate::ui_boundaries::str_hash_bytes(&bytes),
                    );
                    c.bus.write32(UNWIND, 1);
                }
            },
        );
    }

    // This destructor deliberately reinstalls the uber-trick vtable, not the credits one.
    boundary!(
        credits_dtor_boundary,
        s02,
        f_00185a70__generated,
        credits_dtor_a,
        0x0018_5a70,
        68,
        false
    );

    #[test]
    fn on_widget_action_boundary() {
        // Every dispatch entry (including ignored and high-word messages), both menu
        // parents, all missing-selection guards, back/switch, active/colour changes,
        // assignable/locked/offline checks, all labels, preview play/no-play, both
        // affordability outcomes and full-width point/constructor results. Mutating
        // callees alter selection data, engine, user, cost and preview readiness.
        // The last cases unwind the complete purchase chain one call at a time.
        fakes::boundary_mapped(
            ssx3_ee::s02::f_00185268__generated,
            on_widget_action_a,
            928,
            &|c, seed| {
                setup(c, seed, 0x0018_5268);
                c.bus.write32(ACTION_TEST, 1);
                c.bus.write32(OBJECT + LEFT_MENU, LEFT);
                c.bus.write32(OBJECT + RIGHT_MENU, RIGHT);
                c.bus.write32(OBJECT + STATE_SCREEN, LEFT);
                c.bus.write32(APP + APP_MODULE, MODULE);
                c.bus.write32(PRESENT, u32::MAX);
                c.bus.write32(UNWIND, u32::MAX);
                c.bus.write32(OBJECT + PREVIEW_READY, seed % 2);
                c.bus.write8(
                    LEFT_ITEM + WIDGET_DATA,
                    [1, 0x80, 0xff, 0][seed as usize % 4],
                );
                c.bus.write8(
                    RIGHT_ITEM + WIDGET_DATA,
                    [2, 0x80, 0xff, 0][seed as usize % 4],
                );
                c.bus.write8(GAME_PATH, 0);
                c.g[A1][0] = 0x8765_4321_0000_0000 | WIDGET as u64;
                c.g[A2][0] = 5;
                c.bus.write32(WIDGET + WIDGET_PARENT, RIGHT);
                c.bus.write32(WIDGET + WIDGET_DATA, 0);
                if seed < 8 {
                    c.bus
                        .write32(WIDGET + WIDGET_PARENT, if seed < 4 { LEFT } else { RIGHT });
                    c.g[A2][0] = if seed % 4 < 2 { 5 } else { 6 };
                    let mut bytes = Vec::new();
                    let mut p = 0x004a_14a8;
                    while c.bus.read8(p) != 0 {
                        bytes.push(c.bus.read8(p));
                        p += 1;
                    }
                    let hash = crate::ui_boundaries::str_hash_bytes(&bytes);
                    c.bus.write32(
                        WIDGET + WIDGET_HASH,
                        if seed % 2 == 0 { hash } else { hash ^ 1 },
                    );
                    if seed == 7 {
                        c.bus.write32(MUTATE, 0);
                        c.bus.write32(RIGHT + MENU_SELECTED, 0);
                    }
                } else if seed >= 664 {
                    // The other events: an item under neither menu, then each call stopped.
                    c.g[A2][0] = [5, 6, 7, 1][seed as usize % 4];
                    if seed < 672 {
                        c.bus.write32(WIDGET + WIDGET_PARENT, 0);
                    } else {
                        let parent = if (seed - 672) % 8 < 4 { LEFT } else { RIGHT };
                        c.bus.write32(WIDGET + WIDGET_PARENT, parent);
                        c.bus.write32(UNWIND, (seed - 672) / 8);
                    }
                } else if seed < 40 || seed >= 112 {
                    // From 152 on every purchase case is stopped at each of its first 64 calls.
                    let mode = match seed {
                        0..112 => seed % 8,
                        112..152 => 1,
                        _ => (seed - 152) / 64,
                    };
                    c.bus.write64(
                        ASSIGN_RESULT,
                        if mode % 2 == 0 { 0x1234_0000_0000 } else { 0 },
                    );
                    c.bus
                        .write64(LOCKED_FIRST, if mode == 0 { 0 } else { 0x4321_0000_0000 });
                    c.bus.write64(LOCKED_SECOND, if mode == 3 { 0 } else { 1 });
                    c.bus.write8(GAME_PATH, u8::from(mode == 2));
                    c.bus.write64(
                        POINTS_RESULT,
                        match mode {
                            4 => 199,
                            5 => (-1i64) as u64,
                            6 => 200,
                            7 => 0x1000_0000_0000_0000,
                            _ => 500,
                        },
                    );
                    if seed < 40 {
                        if seed / 8 == 3 {
                            c.bus.write32(LEFT + MENU_SELECTED, 0);
                        }
                        if seed / 8 == 4 {
                            c.bus.write32(RIGHT + MENU_SELECTED, 0);
                        }
                        if seed == 9 {
                            c.bus.write32(ENGINE + ENGINE_SOUND, 0);
                        }
                        if seed == 10 {
                            c.g[A2][0] |= 0x1234_0000_0000;
                        }
                        if seed == 17 {
                            c.bus.write64(ALLOCATION_RESULT, 0);
                        }
                    } else {
                        let stop = if seed < 152 {
                            seed - 112
                        } else {
                            (seed - 152) % 64
                        };
                        c.bus.write32(UNWIND, stop);
                    }
                } else if seed < 56 {
                    c.g[A2][0] = 7;
                    if seed == 43 {
                        c.bus.write32(MUTATE, 0);
                        c.bus.write32(OBJECT + PREVIEW_READY, 0);
                    }
                    if seed % 4 == 0 {
                        c.bus.write32(LEFT + MENU_SELECTED, 0);
                    }
                    if seed % 4 == 1 {
                        c.bus.write32(RIGHT + MENU_SELECTED, 0);
                    }
                    if seed % 4 == 2 {
                        c.bus.write32(WIDGET + WIDGET_PARENT, LEFT);
                    }
                } else if seed < 72 {
                    c.g[A2][0] = 1;
                    c.bus.write32(WIDGET + WIDGET_PARENT, LEFT);
                    if seed % 4 == 0 {
                        c.bus.write32(OBJECT + RIGHT_MENU, 0);
                    }
                    if seed % 4 == 1 {
                        c.bus.write32(WIDGET + WIDGET_DATA, u32::MAX);
                    }
                    if seed % 4 == 2 {
                        c.bus.write32(PRESENT, 0);
                    }
                } else if seed < 104 {
                    c.g[A2][0] = 1;
                    let mode = seed % 8;
                    c.bus.write64(ASSIGN_RESULT, u64::from(mode % 2 == 0));
                    c.bus.write64(LOCKED_FIRST, u64::from(mode != 0));
                    c.bus.write64(LOCKED_SECOND, u64::from(mode != 3));
                    c.bus.write8(GAME_PATH, u8::from(mode == 2));
                    c.bus
                        .write64(POINTS_RESULT, if mode == 4 { 199 } else { 500 });
                    if seed / 8 == 10 {
                        c.bus.write32(LEFT + MENU_SELECTED, 0);
                    }
                    if seed / 8 == 11 {
                        c.bus.write32(RIGHT + MENU_SELECTED, 0);
                    }
                    if seed / 8 == 12 {
                        c.bus.write32(PRESENT, 0);
                    }
                } else {
                    c.g[A2][0] =
                        [0, 2, 3, 4, 8, 0x100_0000_0002, u64::MAX, 6][(seed - 104) as usize];
                    c.bus.write32(WIDGET + WIDGET_PARENT, LEFT_ITEM);
                }
            },
            internal_calls,
            &[],
        );
    }

    // No calls, no RAM writes and no invented return value.
    #[test]
    fn v13_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s04::f_001dd918__generated,
            v13_a,
            8,
            &|c, seed| setup(c, seed, 0x001d_d918),
            fakes::kernel_map,
            &[],
        );
    }
}
