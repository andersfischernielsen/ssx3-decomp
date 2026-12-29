//! Character-setup lifecycle, widget actions and rider previews.
//!
//! Shared state retains its live UI layout. Preview rotations, camera vectors and trigonometric
//! results are Rust values; no local guest scratch or guest frames remain.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::preview_support::{self, PreviewTransform};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_util::math_sincos::{quarter_turns, sin_cos};

const STATE_VTABLE: u32 = 0x08;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_PAD_MASK: u32 = 0x15;
const STATE_FLAGS: u32 = 0x1c;
const STATE_SCREEN: u32 = 0x40;
const STATE_PLAYER: u32 = 0x44;
const PREVIEW_FIRST_FRAME: u32 = 0x48;
const PREVIEW_ACTIVE: u32 = 0x4c;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATE_STACK: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 0x04;
const CUSTOM_NEXT_SLOT: u32 = 0x20;
const CUSTOM_PREVIOUS_SLOT: u32 = 0x28;
const VIRTUAL_FUNCTION: u32 = 0x04;
const WIDGET_VTABLE: u32 = 0x08;
const WIDGET_SELECTION: u32 = 0x18;
const WIDGET_VISIBLE_SLOT: u32 = 0x48;
const WIDGET_ENABLED_SLOT: u32 = 0x40;
const INTERFACE_VTABLE: u32 = 0x0c;
const INTERFACE_RESET_SLOT: u32 = 0x10;
const APP_FRONT_END: u32 = 0x7c;
const FRONT_END_CAMERA: u32 = 0x10;
const FRONT_END_RIDERS: u32 = 0xb0;
const RIDER_KIND: u32 = 0;
const RIDER_ANIMATION: u32 = 0x0c;
const RIDER_MODELS: u32 = 0xcb4;
const RIDER_TEXTURES: u32 = 0xcb8;
const RIDER_ANIMATION_PENDING: u32 = 0xccc;
const APP_GLOBAL: i32 = -0x848;
const PREVIEW_FOV: i32 = -0x5a0c;
const PREVIEW_ANGLE: i32 = -0x5a08;
const BOARD_HEIGHT: i32 = -0x5a04;
const GAME_PATH: u32 = 0x0053_5c11;
const PREVIEW_AXES: [u32; 3] = [0x004f_f140, 0x004f_f150, 0x004f_f160];
const CHAR_SETUP_VTABLE: u32 = 0x0046_d0d0;
const RIDER_DETAIL_VTABLE: u32 = 0x0046_cd90;
const SCREEN_NAME: u32 = 0x0045_d7c0;
const TITLE_NAME: u32 = 0x004a_1410;
const PLAYER_TITLES: [u32; 2] = [0x0045_d7d0, 0x0045_d7f0];
const OPTION_NAMES: [u32; 4] = [0x0045_d810, 0x0045_d820, 0x0045_d830, 0x0045_d840];
const LOCKED_OPTION_NAME: u32 = 0x0045_d850;
const PREVIEW_NAME: u32 = 0x0045_d860;
const OPTIONS_LABEL: u32 = 0x0045_d698;

const UPDATE: u32 = 0x0018_2c38;
const WIDGET_NOTIFY: u32 = 0x0018_2c68;
const SET_PREVIEW_ACTIVE: u32 = 0x0018_31d0;
const RIDER_DETAIL_CTOR: u32 = 0x0018_3238;
const CHAR_SETUP_DTOR: u32 = 0x001d_d8a0;
const UPDATE_PREVIEW: u32 = 0x0018_2ec0;
const INIT: u32 = 0x0018_2928;
const SHUTDOWN: u32 = 0x0018_2c08;
const WIDGET_ACTION: u32 = 0x0018_2c80;
const INIT_PREVIEW: u32 = 0x0018_2db8;
const BASE_UPDATE: u32 = 0x0039_e510;
const BASE_SHUTDOWN: u32 = 0x0039_e4a0;
const BASE_DTOR: u32 = 0x0039_e390;
const CHAR_SETUP_CTOR: u32 = 0x0018_28c0;
const GET_PAD_MASK: u32 = 0x001a_1cd0;
const GET_PREVIEW: u32 = 0x001a_0548;
const SET_VISIBLE: u32 = 0x0019_e538;
const RESET_ANIMATION: u32 = 0x0031_1a50;
const PLAY_ANIMATION: u32 = 0x0031_28e8;
const PREVIEW_SPEAK: u32 = 0x001a_0358;
const HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const GET_LIBRARY: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_CHARACTER: u32 = 0x0014_7488;
const HIDE_PREVIEW: u32 = 0x001a_0570;
const REQUEST_CHARACTER: u32 = 0x001a_0508;
const GET_AUDIO: u32 = 0x0028_b180;
const SET_AUDIO_MODE: u32 = 0x0028_f140;
const FIND_WIDGET: u32 = 0x0039_d860;
const SET_UNICODE: u32 = 0x003a_1000;
const SET_ASCII: u32 = 0x003a_0c50;
const GET_CHARACTER_NAME: u32 = 0x0014_eec8;
const SWITCH_STATE: u32 = 0x0039_f400;
const PUSH_OPTIONS: u32 = 0x0039_f320;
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

fn front_end(c: &mut Cpu) -> u64 {
    let app = c.lw(global(c, APP_GLOBAL));
    c.lw(field(app, APP_FRONT_END))
}

// Keep whole-register results: null tests and forwarded constructor results are 64-bit.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, vtable: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, vtable));
    let entry = field(table, slot);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(VIRTUAL_FUNCTION)) as u32;
    (sx((object as u32).wrapping_add(delta)), target)
}

pub fn update(c: &mut Cpu, this: u64) -> Flow {
    call(c, BASE_UPDATE, &[this])?;
    call(c, UPDATE_PREVIEW, &[this])?;
    Ok(())
}

pub fn on_widget_notify(event: u64) -> u32 {
    if event == 9 { 0x100 } else { 0x101 }
}

pub fn set_preview_active(c: &mut Cpu, this: u64, active: u64) -> Flow {
    let manager = front_end(c);
    if manager == 0 {
        return Ok(());
    }
    let player = c.lb(field(this, STATE_PLAYER));
    let rider = call(
        c,
        GET_PREVIEW,
        &[pointer(manager, FRONT_END_RIDERS), player],
    )?;
    if active == 0 {
        call(c, SET_VISIBLE, &[rider, 0])?;
    }
    c.sw(field(this, PREVIEW_ACTIVE), active);
    if active == 0 {
        c.sw(field(this, PREVIEW_FIRST_FRAME), 1);
    }
    Ok(())
}

pub fn rider_detail_ctor(c: &mut Cpu, this: u64, engine: u64, player: i8) -> Result<u64, Unwound> {
    let player_word = sx(player as i32 as u32);
    call(c, CHAR_SETUP_CTOR, &[this, engine, player_word])?;
    c.sw(field(this, STATE_KIND), 13);
    c.sw(field(this, STATE_VTABLE), RIDER_DETAIL_VTABLE as u64);
    c.sb(field(this, STATE_PLAYER), player_word);
    let engine = c.lw(field(this, STATE_ENGINE));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let mask = call(c, GET_PAD_MASK, &[custom, player_word])?;
    c.sb(field(this, STATE_PAD_MASK), mask);
    c.sw(field(this, PREVIEW_ACTIVE), 0);
    Ok(this)
}

pub fn dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(field(this, STATE_VTABLE), CHAR_SETUP_VTABLE as u64);
    call(c, BASE_DTOR, &[this, flags])?;
    Ok(())
}

#[derive(Clone, Copy)]
pub(crate) struct Quaternion(pub(crate) [VuF32; 4]);

impl Quaternion {
    pub(crate) const IDENTITY: Self = Self([VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE]);

    pub(crate) fn axis_angle(c: &mut Cpu, axis: u32, sin: FpuF32, cos: FpuF32) -> Self {
        Self([
            VuF32((sin * FpuF32(c.lwu(axis) as u32)).0),
            VuF32((sin * FpuF32(c.lwu(axis + 4) as u32)).0),
            VuF32((sin * FpuF32(c.lwu(axis + 8) as u32)).0),
            VuF32(cos.0),
        ])
    }

    pub(crate) fn multiply(self, rhs: Self) -> Self {
        let [ax, ay, az, aw] = self.0;
        let [bx, by, bz, bw] = rhs.0;
        let cross = [
            VuF32::msub(ay * bz, by, az),
            VuF32::msub(az * bx, bz, ax),
            VuF32::msub(ax * by, bx, ay),
        ];
        let xyz = [ax, ay, az].map(|a| a * bw);
        let xyz = [
            VuF32::madd(xyz[0], bx, aw),
            VuF32::madd(xyz[1], by, aw),
            VuF32::madd(xyz[2], bz, aw),
        ];
        Self([
            VuF32::madd(xyz[0], cross[0], VuF32::ONE),
            VuF32::madd(xyz[1], cross[1], VuF32::ONE),
            VuF32::madd(xyz[2], cross[2], VuF32::ONE),
            VuF32::msub(
                VuF32::msub(aw * bw - ax * bx, VuF32::ONE, ay * by),
                VuF32::ONE,
                az * bz,
            ),
        ])
    }
}

fn update_preview(c: &mut Cpu, this: u64) -> Flow {
    let manager = front_end(c);
    let player = c.lb(field(this, STATE_PLAYER));
    let rider = call(
        c,
        GET_PREVIEW,
        &[pointer(manager, FRONT_END_RIDERS), player],
    )?;
    if c.lw(field(rider, RIDER_KIND)) >= 10
        || c.lw(field(rider, RIDER_TEXTURES)) == 0
        || c.lw(field(rider, RIDER_MODELS)) == 0
        || c.lw(field(this, PREVIEW_ACTIVE)) == 0
    {
        return Ok(());
    }
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let rotation =
        Quaternion::IDENTITY.multiply(Quaternion::axis_angle(c, PREVIEW_AXES[0], sin, cos));
    let (sin, cos) = sin_cos(FpuF32::ZERO);
    let axis = Quaternion::axis_angle(c, PREVIEW_AXES[1], sin, cos);
    let angle = FpuF32(c.lwu(global(c, PREVIEW_ANGLE)) as u32);
    let rotation = rotation.multiply(axis);
    let (sin, cos) = sin_cos(angle);
    let rotation = rotation.multiply(Quaternion::axis_angle(c, PREVIEW_AXES[2], sin, cos));
    let rotation = rotation.0.map(|v| f32::from_bits(v.0));
    // The following legacy calls observe the range-reduced angle left by Math_SinCos.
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
    let height = c.lwu(global(c, BOARD_HEIGHT)) as u32;
    preview_support::set_transform2(
        c,
        rider,
        PreviewTransform {
            position: [0.0, f32::from_bits(height), 0.0, 1.0],
            rotation,
        },
    )?;
    if c.lw(field(this, PREVIEW_FIRST_FRAME)) != 0 {
        let animation = c.lw(field(rider, RIDER_ANIMATION));
        if animation != 0 {
            call(c, RESET_ANIMATION, &[animation])?;
            c.f[12] = 0xbf80_0000;
            call(c, PLAY_ANIMATION, &[animation, 0x1b3, 0])?;
        }
        c.sw(field(rider, RIDER_ANIMATION_PENDING), 0);
        c.sw(field(this, PREVIEW_FIRST_FRAME), 0);
        call(c, PREVIEW_SPEAK, &[rider])?;
    }
    call(c, SET_VISIBLE, &[rider, 1])?;
    Ok(())
}

fn find_widget(c: &mut Cpu, this: u64, name: u32) -> Result<u64, Unwound> {
    let hash = call(c, HASH, &[name as u64])?;
    let screen = c.lw(field(this, STATE_SCREEN));
    call(c, FIND_WIDGET, &[screen, hash])
}

fn widget_flag(c: &mut Cpu, widget: u64, slot: u32, enabled: u64) -> Flow {
    let (adjusted, target) = virtual_target(c, widget, WIDGET_VTABLE, slot);
    call(c, target, &[adjusted, enabled])?;
    Ok(())
}

pub fn init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = call(c, HASH, &[SCREEN_NAME as u64])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, INIT_PREVIEW, &[this])?;
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 1])?;
    let player = c.lb(field(this, STATE_PLAYER));
    let character = call(c, GET_CHARACTER, &[interface, player])?;
    let (adjusted, reset) = virtual_target(c, interface, INTERFACE_VTABLE, INTERFACE_RESET_SLOT);
    call(c, reset, &[adjusted])?;
    let manager = front_end(c);
    let player = c.lb(field(this, STATE_PLAYER));
    call(
        c,
        HIDE_PREVIEW,
        &[pointer(manager, FRONT_END_RIDERS), player, 0],
    )?;
    let manager = front_end(c);
    let player = c.lb(field(this, STATE_PLAYER));
    call(
        c,
        REQUEST_CHARACTER,
        &[pointer(manager, FRONT_END_RIDERS), player, character, 0],
    )?;
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, SET_AUDIO_MODE, &[audio, 1])?;
    let title = find_widget(c, this, TITLE_NAME)?;
    if title != 0 {
        let library = call(c, GET_LIBRARY, &[])?;
        call(c, GET_INTERFACE, &[library, 0])?;
        if c.lb(GAME_PATH) == 2 {
            let player = c.lb(field(this, STATE_PLAYER));
            let name = match player {
                0 => Some(PLAYER_TITLES[0]),
                1 => Some(PLAYER_TITLES[1]),
                _ => None,
            };
            if let Some(name) = name {
                let hash = call(c, HASH, &[name as u64])?;
                call(c, SET_UNICODE, &[title, hash])?;
            }
        }
    }
    for (selection, name) in OPTION_NAMES.into_iter().enumerate() {
        let widget = find_widget(c, this, name)?;
        if widget != 0 {
            widget_flag(c, widget, WIDGET_VISIBLE_SLOT, 1)?;
            c.sw(field(widget, WIDGET_SELECTION), selection as u64);
        }
    }
    let widget = find_widget(c, this, LOCKED_OPTION_NAME)?;
    if widget != 0 {
        widget_flag(c, widget, WIDGET_VISIBLE_SLOT, 0)?;
        widget_flag(c, widget, WIDGET_ENABLED_SLOT, 1)?;
    }
    Ok(())
}

pub fn shutdown(c: &mut Cpu, this: u64) -> Flow {
    call(c, SET_PREVIEW_ACTIVE, &[this, 0])?;
    call(c, BASE_SHUTDOWN, &[this])?;
    Ok(())
}

pub fn on_widget_action(c: &mut Cpu, this: u64, item: u64, event: u64) -> Flow {
    if item == 0 {
        return Ok(());
    }
    match event {
        5 | 6 => {
            let engine = c.lw(field(this, STATE_ENGINE));
            let selection = c.lw(field(item, WIDGET_SELECTION));
            let custom = c.lw(field(engine, ENGINE_CUSTOM));
            let slot = if event == 5 {
                CUSTOM_NEXT_SLOT
            } else {
                CUSTOM_PREVIOUS_SLOT
            };
            let (adjusted, target) = virtual_target(c, custom, CUSTOM_VTABLE, slot);
            let next = call(c, target, &[adjusted, this, selection, custom])?;
            if next != 0 {
                let engine = c.lw(field(this, STATE_ENGINE));
                call(
                    c,
                    SWITCH_STATE,
                    &[pointer(engine, ENGINE_STATE_STACK), next],
                )?;
            } else if event == 6 {
                return Ok(());
            }
            call(c, SET_PREVIEW_ACTIVE, &[this, 0])?;
        }
        7 => {
            let memory = call(c, ALLOC, &[0x54, OPTIONS_LABEL as u64, 0x100, 0])?;
            let engine = c.lw(field(this, STATE_ENGINE));
            let options = call(c, OPTIONS_CTOR, &[memory, engine, 1])?;
            let flags = c.lw(field(options, STATE_FLAGS));
            c.sw(field(options, STATE_FLAGS), (flags & !0x3f00) | 0x100);
            let engine = c.lw(field(this, STATE_ENGINE));
            call(
                c,
                PUSH_OPTIONS,
                &[pointer(engine, ENGINE_STATE_STACK), options, 0, 0],
            )?;
        }
        _ => {}
    }
    Ok(())
}

fn init_preview(c: &mut Cpu, this: u64) -> Flow {
    let text = find_widget(c, this, PREVIEW_NAME)?;
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 1])?;
    let player = c.lb(field(this, STATE_PLAYER));
    let character = call(c, GET_CHARACTER, &[interface, player])? as i8;
    let library = call(c, GET_LIBRARY, &[])?;
    let interface = call(c, GET_INTERFACE, &[library, 2])?;
    let name = call(
        c,
        GET_CHARACTER_NAME,
        &[interface, sx(character as i32 as u32), 0],
    )?;
    call(c, SET_ASCII, &[text, name])?;
    let manager = front_end(c);
    ssx3_game_camera::camera::preview::snap_to_default_chase_view(
        c,
        field(manager, FRONT_END_CAMERA),
        [VuF32::ZERO, VuF32::from_f32(200.0), VuF32::ZERO, VuF32::ONE],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    )?;
    let fov = c.lwu(global(c, PREVIEW_FOV));
    ssx3_game_base::race::camera_base(c, field(manager, FRONT_END_CAMERA), |cam| {
        cam.fov = fov as u32
    });
    call(c, SET_PREVIEW_ACTIVE, &[this, 1])?;
    c.sw(field(this, PREVIEW_FIRST_FRAME), 1);
    call(c, UPDATE_PREVIEW, &[this])?;
    Ok(())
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

void_adapter!(update_a, update, [0]);
void_adapter!(set_active_a, set_preview_active, [0, 1]);
void_adapter!(dtor_a, dtor, [0, 1]);
void_adapter!(init_a, init, [0]);
void_adapter!(shutdown_a, shutdown, [0]);
void_adapter!(widget_action_a, on_widget_action, [0, 1, 2]);
void_adapter!(update_preview_a, update_preview, [0]);
void_adapter!(init_preview_a, init_preview, [0]);

fn notify_a(c: &mut Cpu) {
    let result = on_widget_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}

fn rider_detail_ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let engine = abi::arg64(c, 1);
    let player = abi::arg64(c, 2) as i8;
    let ra = c.g[RA][0];
    if let Ok(result) = rider_detail_ctor(c, this, engine, player) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (UPDATE, update_a, "cFEStateCharSetup_Update"),
    (
        WIDGET_NOTIFY,
        notify_a,
        "cFEStateRiderDetail_OnWidgetNotify",
    ),
    (
        SET_PREVIEW_ACTIVE,
        set_active_a,
        "cFEStateCharSetup_SetRiderPreviewActive",
    ),
    (
        RIDER_DETAIL_CTOR,
        rider_detail_ctor_a,
        "cFEStateRiderDetail_ctor",
    ),
    (CHAR_SETUP_DTOR, dtor_a, "cFEStateCharSetup_dtor"),
    (
        UPDATE_PREVIEW,
        update_preview_a,
        "cFEStateCharSetup_UpdateRiderPreview",
    ),
    (INIT, init_a, "cFEStateCharSetup_Init"),
    (SHUTDOWN, shutdown_a, "cFEStateCharSetup_Shutdown"),
    (
        WIDGET_ACTION,
        widget_action_a,
        "cFEStateCharSetup_OnWidgetAction",
    ),
    (
        INIT_PREVIEW,
        init_preview_a,
        "cFEStateCharSetup_InitRiderPreview",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, GAME_GP, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f034;
    const MAGIC: u32 = 0x6e12_0002;
    const BASE: u32 = DATA + 0x74000;
    const SELF: u32 = BASE;
    const ENGINE: u32 = BASE + 0x100;
    const ENGINE2: u32 = BASE + 0x180;
    const CUSTOM: u32 = BASE + 0x200;
    const CUSTOM_TABLE: u32 = BASE + 0x300;
    const APP: u32 = BASE + 0x400;
    const MANAGER: u32 = BASE + 0x500;
    const MANAGER2: u32 = BASE + 0x600;
    const SCREEN: u32 = BASE + 0x700;
    const SCREEN2: u32 = BASE + 0x780;
    const RIDER: u32 = BASE + 0x1000;
    const ANIMATION: u32 = BASE + 0x1d00;
    const ANIMATION2: u32 = BASE + 0x1d80;
    const INTERFACE: u32 = BASE + 0x1e00;
    const OTHER_INTERFACE: u32 = BASE + 0x1e80;
    const INTERFACE_TABLE: u32 = BASE + 0x1f00;
    const WIDGET_TABLE: u32 = BASE + 0x2000;
    const WIDGET_TABLE2: u32 = BASE + 0x2100;
    const WIDGETS: u32 = BASE + 0x2200;
    const OPTIONS: u32 = BASE + 0x2a00;
    const LIBRARY: u32 = BASE + 0x2b00;
    const AUDIO: u32 = BASE + 0x2c00;
    const NAME: u32 = BASE + 0x2d00;
    const SEED: u32 = BASE + 0x2f00;
    const ENTRY: u32 = BASE + 0x2f04;
    const COUNT: u32 = BASE + 0x2f08;
    const UNWIND_AT: u32 = BASE + 0x2f0c;
    const RESULT: u32 = BASE + 0x2f10;
    const TRANSFORM_CALLS: u32 = BASE + 0x2f18;
    const JOURNAL: u32 = BASE + 0x3000;
    const FACTORY_NEXT: u32 = 0x001a_0830;
    const FACTORY_PREVIOUS: u32 = 0x001a_16c0;
    const RESET_INTERFACE: u32 = 0x0014_5b20;
    const WIDGET_VISIBLE: u32 = 0x003a_4a88;
    const WIDGET_ENABLED: u32 = 0x003a_4a68;
    const SET_TRANSFORM: u32 = 0x0019_f3e8;
    const SET_BOARD_TRANSFORM: u32 = 0x0019_f548;
    const APPLY_TRANSFORM: u32 = 0x0019_f2d0;
    const FIRST_TRANSFORM: u32 = 0xc30;
    const SECOND_TRANSFORM: u32 = 0xc50;
    const SIN_COS: u32 = 0x0031_be50;
    const SET_CAMERA: u32 = 0x0015_e050;
    const CAMERA_ALGORITHM_CTOR: u32 = 0x0017_6d68;
    const CAMERA_ALGORITHM_DTOR: u32 = 0x0017_6da8;
    const CAMERA_COMPUTE_ANGLES: u32 = 0x0016_6640;
    const CAMERA_BUILD_VIEW: u32 = 0x0016_6f90;
    const CAMERA_GET_VIEW: u32 = 0x0016_73a0;
    const ALGORITHM_LOOK: u32 = 0x20;
    const ALGORITHM_POSITION: u32 = 0x40;
    const CAMERA_VIEW_BASE_MATRIX: u32 = 0x004c_53a0;

    fn wide(seed: u32, low: u32) -> u64 {
        low as u64
            | match (seed / 8) % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn seed(c: &mut Cpu) -> u32 {
        c.bus.read32(SEED)
    }

    fn mutating(c: &mut Cpu) -> bool {
        seed(c) / 8 % 2 != 0
    }

    // Every interface here consumes at most a0-a3 and f12: none consumes t0-t3 or
    // f14-f15. All explicitly supplied integer arguments remain in the shared journal,
    // including the factory's a3 receiver scratch. Only unread trailing registers are
    // cleared. Buffer contents are recorded below rather than their stack addresses.
    fn record(c: &mut Cpu, target: u32, argc: usize) -> ([u64; 4], u32) {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 48);
        c.bus.write32(COUNT, n + 1);
        c.bus.write32(JOURNAL + n * 0x50, target);
        for i in argc..4 {
            c.g[A0 + i][0] = 0;
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        (args, n)
    }

    fn snapshot(c: &mut Cpu, n: u32, offset: u32, source: u32, words: u32) {
        for i in 0..words {
            let value = c.bus.read32(source + i * 4);
            c.bus.write32(JOURNAL + n * 0x50 + offset + i * 4, value);
        }
    }

    macro_rules! fake_callees {
        ($(
            $name:ident, $previous:ident, $slot:path, $generated:path,
            $target:expr, $argc:expr, |$c:ident, $args:ident, $n:ident| $body:block;
        )*) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back($c, &$previous, $generated);
                    }
                    let ($args, $n) = record($c, $target, $argc);
                    let _ = (&$args, $n);
                    $body
                }
            )*
            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $name, &$previous);)*
            }
        };
    }

    fake_callees! {
        base_update_f, PREV_BASE_UPDATE, ee::s13::OVERRIDE_0039E510,
        ee::s13::f_0039e510__generated, BASE_UPDATE, 1, |c, args, n| {
            c.bus.write32(SELF + 0x24, args[0] as u32);
        };
        preview_update_f, PREV_PREVIEW_UPDATE, ee::s02::OVERRIDE_00182EC0,
        ee::s02::f_00182ec0__generated, UPDATE_PREVIEW, 1, |c, args, n| {
            snapshot(c, n, 0x10, args[0] as u32 + PREVIEW_FIRST_FRAME, 2);
        };
        active_f, PREV_ACTIVE, ee::s02::OVERRIDE_001831D0,
        ee::s02::f_001831d0__generated, SET_PREVIEW_ACTIVE, 2, |c, args, n| {
            c.bus.write32(args[0] as u32 + PREVIEW_ACTIVE, args[1] as u32);
            c.bus.write32(args[0] as u32 + PREVIEW_FIRST_FRAME, 0xfeed);
        };
        base_ctor_f, PREV_BASE_CTOR, ee::s02::OVERRIDE_001828C0,
        ee::s02::f_001828c0__generated, CHAR_SETUP_CTOR, 3, |c, args, n| {
            let engine = if mutating(c) { ENGINE2 } else { args[1] as u32 };
            c.bus.write32(args[0] as u32 + STATE_ENGINE, engine);
            c.bus.write32(args[0] as u32 + PREVIEW_ACTIVE, 0xface);
            c.g[V0][0] = args[0];
        };
        pad_f, PREV_PAD, ee::s03::OVERRIDE_001A1CD0,
        ee::s03::f_001a1cd0__generated, GET_PAD_MASK, 2, |c, args, n| {
            c.g[V0][0] = fakes::mix(args[0] ^ args[1]) & 0xffff;
        };
        dtor_f, PREV_DTOR, ee::s13::OVERRIDE_0039E390,
        ee::s13::f_0039e390__generated, BASE_DTOR, 2, |c, args, n| {
            snapshot(c, n, 0x10, args[0] as u32 + STATE_VTABLE, 1);
        };
        rider_f, PREV_RIDER, ee::s03::OVERRIDE_001A0548,
        ee::s03::f_001a0548__generated, GET_PREVIEW, 2, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, RIDER);
        };
        visible_f, PREV_VISIBLE, ee::s03::OVERRIDE_0019E538,
        ee::s03::f_0019e538__generated, SET_VISIBLE, 2, |c, args, n| {
            if mutating(c) {
                c.bus.write32(SELF + PREVIEW_ACTIVE, 0x4567);
                c.bus.write32(SELF + PREVIEW_FIRST_FRAME, 0x89ab);
            }
        };
        apply_transform_f, PREV_APPLY_TRANSFORM, ee::s03::OVERRIDE_0019F2D0,
        ee::s03::f_0019f2d0__generated, APPLY_TRANSFORM, 1, |c, args, n| {
            let index = c.bus.read32(TRANSFORM_CALLS);
            assert!(index < 2);
            c.bus.write32(TRANSFORM_CALLS, index + 1);
            let offset = if index == 0 { FIRST_TRANSFORM } else { SECOND_TRANSFORM };
            snapshot(c, n, 0x10, field(args[0], offset), 8);
            if index == 0 {
                if mutating(c) {
                    c.bus.write32(RIDER + FIRST_TRANSFORM + 0x10, 0x3e80_0000);
                    c.bus.write32(GAME_GP.wrapping_add(BOARD_HEIGHT as u32), 0x4500_0000);
                }
                c.f[12] = 0x3f40_0000;
            } else if mutating(c) {
                let s = seed(c);
                c.bus.write32(SELF + PREVIEW_FIRST_FRAME, (s / 16) & 1);
                c.bus.write32(RIDER + RIDER_ANIMATION, ANIMATION2);
            }
        };
        reset_animation_f, PREV_RESET_ANIMATION, ee::s10::OVERRIDE_00311A50,
        ee::s10::f_00311a50__generated, RESET_ANIMATION, 1, |c, args, n| {
            c.bus.write32(RIDER + RIDER_ANIMATION, ANIMATION);
        };
        play_animation_f, PREV_PLAY_ANIMATION, ee::s10::OVERRIDE_003128E8,
        ee::s10::f_003128e8__generated, PLAY_ANIMATION, 3, |c, args, n| {
            c.bus.write32(RIDER + RIDER_ANIMATION_PENDING, 0x3456);
        };
        speak_f, PREV_SPEAK, ee::s03::OVERRIDE_001A0358,
        ee::s03::f_001a0358__generated, PREVIEW_SPEAK, 1, |c, args, n| {
            snapshot(c, n, 0x10, SELF + PREVIEW_FIRST_FRAME, 1);
            snapshot(c, n, 0x14, RIDER + RIDER_ANIMATION_PENDING, 1);
        };
        hash_f, PREV_HASH, ee::s10::OVERRIDE_00317670,
        ee::s10::f_00317670__generated, HASH, 1, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, args[0] as u32 ^ 0x1234_5678);
            if mutating(c) {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            }
        };
        create_screen_f, PREV_CREATE_SCREEN, ee::s13::OVERRIDE_00397CC0,
        ee::s13::f_00397cc0__generated, CREATE_SCREEN, 4, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = if s % 4 == 0 { 0 } else { wide(s, SCREEN) };
        };
        start_screen_f, PREV_START_SCREEN, ee::s13::OVERRIDE_0039C870,
        ee::s13::f_0039c870__generated, START_SCREEN, 3, |c, args, n| {};
        init_preview_f, PREV_INIT_PREVIEW, ee::s02::OVERRIDE_00182DB8,
        ee::s02::f_00182db8__generated, INIT_PREVIEW, 1, |c, args, n| {
            c.bus.write32(SELF + STATE_SCREEN, SCREEN2);
        };
        library_f, PREV_LIBRARY, ee::s01::OVERRIDE_0014DC80,
        ee::s01::f_0014dc80__generated, GET_LIBRARY, 0, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, LIBRARY);
        };
        interface_f, PREV_INTERFACE, ee::s01::OVERRIDE_0014DD58,
        ee::s01::f_0014dd58__generated, GET_INTERFACE, 2, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, if args[1] == 1 { INTERFACE } else { OTHER_INTERFACE });
        };
        character_f, PREV_CHARACTER, ee::s01::OVERRIDE_00147488,
        ee::s01::f_00147488__generated, GET_CHARACTER, 2, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, [0, 7, 0x80, 0xff][s as usize % 4]);
            if mutating(c) {
                c.bus.write32(SELF + STATE_SCREEN, SCREEN2);
            }
        };
        interface_reset_f, PREV_INTERFACE_RESET, ee::s01::OVERRIDE_00145B20,
        ee::s01::f_00145b20__generated, RESET_INTERFACE, 1, |c, args, n| {
            if mutating(c) {
                c.bus.write32(APP + APP_FRONT_END, MANAGER2);
            }
        };
        hide_preview_f, PREV_HIDE_PREVIEW, ee::s03::OVERRIDE_001A0570,
        ee::s03::f_001a0570__generated, HIDE_PREVIEW, 3, |c, args, n| {
            if mutating(c) {
                c.bus.write32(APP + APP_FRONT_END, MANAGER);
                c.bus.write8(SELF + STATE_PLAYER, 1);
            }
        };
        request_character_f, PREV_REQUEST_CHARACTER, ee::s03::OVERRIDE_001A0508,
        ee::s03::f_001a0508__generated, REQUEST_CHARACTER, 4, |c, args, n| {};
        audio_f, PREV_AUDIO, ee::s07::OVERRIDE_0028B180,
        ee::s07::f_0028b180__generated, GET_AUDIO, 0, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, AUDIO);
        };
        audio_mode_f, PREV_AUDIO_MODE, ee::s07::OVERRIDE_0028F140,
        ee::s07::f_0028f140__generated, SET_AUDIO_MODE, 2, |c, args, n| {};
        widget_f, PREV_WIDGET, ee::s13::OVERRIDE_0039D860,
        ee::s13::f_0039d860__generated, FIND_WIDGET, 2, |c, args, n| {
            let name = args[1] as u32 ^ 0x1234_5678;
            let index = if name == TITLE_NAME {
                0
            } else if let Some(i) = OPTION_NAMES.iter().position(|v| *v == name) {
                i as u32 + 1
            } else if name == LOCKED_OPTION_NAME {
                5
            } else {
                assert_eq!(name, PREVIEW_NAME);
                6
            };
            let s = seed(c);
            let missing = c.bus.read32(ENTRY) == INIT && (s % 7 == index || s % 11 == 10);
            c.g[V0][0] = if missing { 0 } else { wide(s, WIDGETS + index * 0x100) };
            if mutating(c) {
                c.bus.write32(SELF + STATE_SCREEN, SCREEN2);
            }
        };
        unicode_f, PREV_UNICODE, ee::s13::OVERRIDE_003A1000,
        ee::s13::f_003a1000__generated, SET_UNICODE, 2, |c, args, n| {};
        widget_visible_f, PREV_WIDGET_VISIBLE, ee::s13::OVERRIDE_003A4A88,
        ee::s13::f_003a4a88__generated, WIDGET_VISIBLE, 2, |c, args, n| {
            if mutating(c) {
                c.bus.write32(WIDGETS + 0x500 + WIDGET_VTABLE, WIDGET_TABLE2);
            }
        };
        widget_enabled_f, PREV_WIDGET_ENABLED, ee::s13::OVERRIDE_003A4A68,
        ee::s13::f_003a4a68__generated, WIDGET_ENABLED, 2, |c, args, n| {};
        shutdown_f, PREV_SHUTDOWN, ee::s13::OVERRIDE_0039E4A0,
        ee::s13::f_0039e4a0__generated, BASE_SHUTDOWN, 1, |c, args, n| {};
        next_f, PREV_NEXT, ee::s03::OVERRIDE_001A0830,
        ee::s03::f_001a0830__generated, FACTORY_NEXT, 4, |c, args, n| {
            factory_result(c);
        };
        previous_f, PREV_PREVIOUS, ee::s03::OVERRIDE_001A16C0,
        ee::s03::f_001a16c0__generated, FACTORY_PREVIOUS, 4, |c, args, n| {
            factory_result(c);
        };
        switch_f, PREV_SWITCH, ee::s13::OVERRIDE_0039F400,
        ee::s13::f_0039f400__generated, SWITCH_STATE, 2, |c, args, n| {};
        alloc_f, PREV_ALLOC, ee::s10::OVERRIDE_00317D70,
        ee::s10::f_00317d70__generated, ALLOC, 4, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = if s / 12 % 2 == 0 { 0 } else { wide(s, OPTIONS) };
            if mutating(c) {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            }
        };
        options_ctor_f, PREV_OPTIONS_CTOR, ee::s02::OVERRIDE_001887A0,
        ee::s02::f_001887a0__generated, OPTIONS_CTOR, 3, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, OPTIONS);
            c.bus.write32(OPTIONS + STATE_FLAGS, fakes::mix(s as u64) as u32);
            if mutating(c) {
                c.bus.write32(SELF + STATE_ENGINE, ENGINE);
            }
        };
        push_f, PREV_PUSH, ee::s13::OVERRIDE_0039F320,
        ee::s13::f_0039f320__generated, PUSH_OPTIONS, 4, |c, args, n| {
            snapshot(c, n, 0x10, OPTIONS + STATE_FLAGS, 1);
        };
        character_name_f, PREV_CHARACTER_NAME, ee::s01::OVERRIDE_0014EEC8,
        ee::s01::f_0014eec8__generated, GET_CHARACTER_NAME, 3, |c, args, n| {
            let s = seed(c);
            c.g[V0][0] = wide(s, NAME);
        };
        ascii_f, PREV_ASCII, ee::s13::OVERRIDE_003A0C50,
        ee::s13::f_003a0c50__generated, SET_ASCII, 2, |c, args, n| {
            if mutating(c) {
                c.bus.write32(APP + APP_FRONT_END, MANAGER2);
            }
        };
        camera_ctor_f, PREV_CAMERA_CTOR, ee::s02::OVERRIDE_00176D68,
        ee::s02::f_00176d68__generated, CAMERA_ALGORITHM_CTOR, 1, |c, args, n| {
            for offset in (0..0x390).step_by(4) {
                c.bus.write32(args[0] as u32 + offset, 0);
            }
        };
        camera_angles_f, PREV_CAMERA_ANGLES, ee::s02::OVERRIDE_00166640,
        ee::s02::f_00166640__generated, CAMERA_COMPUTE_ANGLES, 2, |c, args, n| {
            snapshot(c, n, 0x10, field(args[0], ALGORITHM_LOOK), 4);
            snapshot(c, n, 0x20, field(args[0], ALGORITHM_POSITION), 4);
        };
        camera_build_f, PREV_CAMERA_BUILD, ee::s02::OVERRIDE_00166F90,
        ee::s02::f_00166f90__generated, CAMERA_BUILD_VIEW, 1, |c, args, n| {};
        camera_get_view_f, PREV_CAMERA_GET_VIEW, ee::s02::OVERRIDE_001673A0,
        ee::s02::f_001673a0__generated, CAMERA_GET_VIEW, 2, |c, args, n| {
            let s = seed(c);
            let rotation = [
                ((s % 3) as f32 * 0.125).to_bits(),
                0x3e80_0000,
                0xbe00_0000,
                0x3f40_0000,
            ];
            for i in 0..4 {
                let position = c.bus.read32(field(args[1], ALGORITHM_POSITION + i * 4));
                c.bus.write32(args[0] as u32 + i * 4, position);
                c.bus.write32(args[0] as u32 + 0x10 + i * 4, rotation[i as usize]);
            }
        };
        camera_dtor_f, PREV_CAMERA_DTOR, ee::s02::OVERRIDE_00176DA8,
        ee::s02::f_00176da8__generated, CAMERA_ALGORITHM_DTOR, 2, |c, args, n| {
            if mutating(c) {
                c.bus.write32(APP + APP_FRONT_END, MANAGER);
                c.bus.write32(GAME_GP.wrapping_add(PREVIEW_FOV as u32), 0x3f10_0000);
            }
        };
    }

    fn factory_result(c: &mut Cpu) {
        let s = seed(c);
        c.g[V0][0] = if s / 12 % 2 == 0 { 0 } else { wide(s, OPTIONS) };
        if mutating(c) {
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        }
    }

    macro_rules! compose_old {
        ($name:ident, $previous:ident, $generated:path) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                $generated(c);
            }
        };
    }

    compose_old!(
        transform_old,
        PREV_TRANSFORM,
        ee::s03::f_0019f3e8__generated
    );
    compose_old!(
        board_transform_old,
        PREV_BOARD_TRANSFORM,
        ee::s03::f_0019f548__generated
    );
    compose_old!(sin_cos_old, PREV_SIN_COS, ee::s10::f_0031be50__generated);
    compose_old!(camera_old, PREV_CAMERA, ee::s01::f_0015e050__generated);

    fn preview_internal_call(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        // Compose real old setters, trigonometry and camera snap. Only their now-internal
        // entries disappear; external arguments and produced compatibility state remain.
        match record[0] as u32 {
            SET_TRANSFORM | SET_BOARD_TRANSFORM | SIN_COS | SET_CAMERA => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        install_fakes();
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_0019F3E8),
            transform_old,
            &PREV_TRANSFORM,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_0019F548),
            board_transform_old,
            &PREV_BOARD_TRANSFORM,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_0031BE50),
            sin_cos_old,
            &PREV_SIN_COS,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0015E050),
            camera_old,
            &PREV_CAMERA,
        );
        c.pc = entry;
        for offset in (0..0x4000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed, ENGINE);
        c.g[A2][0] = [0, 1, 0x80, 0xff, 0x1234_5681][seed as usize % 5];
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        c.bus.write32(SELF + STATE_SCREEN, SCREEN);
        c.bus.write8(
            SELF + STATE_PLAYER,
            [0, 1, 2, 0x80, 0xff][seed as usize % 5],
        );
        c.bus.write32(SELF + PREVIEW_FIRST_FRAME, 0x1234);
        c.bus.write32(SELF + PREVIEW_ACTIVE, 0x5678);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(ENGINE2 + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, CUSTOM_TABLE);
        for (slot, target) in [
            (CUSTOM_NEXT_SLOT, FACTORY_NEXT),
            (CUSTOM_PREVIOUS_SLOT, FACTORY_PREVIOUS),
        ] {
            c.bus.write16(
                CUSTOM_TABLE + slot,
                if seed & 1 == 0 { 0x10 } else { 0xfff0 },
            );
            c.bus
                .write32(CUSTOM_TABLE + slot + VIRTUAL_FUNCTION, target);
        }
        c.bus.write32(GAME_GP.wrapping_add(APP_GLOBAL as u32), APP);
        c.bus.write32(APP + APP_FRONT_END, MANAGER);
        c.bus.write32(INTERFACE + INTERFACE_VTABLE, INTERFACE_TABLE);
        c.bus.write16(INTERFACE_TABLE + INTERFACE_RESET_SLOT, 0x10);
        c.bus.write32(
            INTERFACE_TABLE + INTERFACE_RESET_SLOT + VIRTUAL_FUNCTION,
            RESET_INTERFACE,
        );
        for table in [WIDGET_TABLE, WIDGET_TABLE2] {
            for (slot, target) in [
                (WIDGET_VISIBLE_SLOT, WIDGET_VISIBLE),
                (WIDGET_ENABLED_SLOT, WIDGET_ENABLED),
            ] {
                c.bus.write16(
                    table + slot,
                    if table == WIDGET_TABLE { 0x10 } else { 0xfff0 },
                );
                c.bus.write32(table + slot + VIRTUAL_FUNCTION, target);
            }
        }
        for i in 0..7 {
            c.bus
                .write32(WIDGETS + i * 0x100 + WIDGET_VTABLE, WIDGET_TABLE);
            c.bus
                .write32(WIDGETS + i * 0x100 + WIDGET_SELECTION, 0xa5a5_0000 | i);
        }
        c.bus.write32(RIDER + RIDER_KIND, 0);
        c.bus.write32(RIDER + RIDER_TEXTURES, 1);
        c.bus.write32(RIDER + RIDER_MODELS, 1);
        c.bus.write32(RIDER + RIDER_ANIMATION, ANIMATION);
        c.bus.write32(RIDER + RIDER_ANIMATION_PENDING, 0x1357);
        c.bus
            .write8(GAME_PATH, if (seed / 5) & 1 == 0 { 2 } else { 0 });
        for (i, axis) in PREVIEW_AXES.into_iter().enumerate() {
            for lane in 0..3 {
                let value = (((seed % 7) as f32 - 3.0) * 0.125
                    + (i as u32 + lane + 1) as f32 * 0.25)
                    .to_bits();
                c.bus.write32(axis + lane * 4, value);
            }
        }
        for i in 0..16 {
            c.bus.write32(
                CAMERA_VIEW_BASE_MATRIX + i * 4,
                if i % 5 == 0 { 0x3f80_0000 } else { 0 },
            );
        }
        let angle = [0.0f32, 1.7453294, -1.7453294, 2.4, -2.4, 6.0, -6.0][seed as usize % 7];
        c.bus
            .write32(GAME_GP.wrapping_add(PREVIEW_ANGLE as u32), angle.to_bits());
        c.bus
            .write32(GAME_GP.wrapping_add(BOARD_HEIGHT as u32), 0x461c_4000);
        c.bus
            .write32(GAME_GP.wrapping_add(PREVIEW_FOV as u32), 0x3edf_66f3);
    }

    fn boundary(
        old: GuestFn,
        typed: GuestFn,
        entry: u32,
        seeds: u32,
        extra: &dyn Fn(&mut Cpu, u32),
    ) {
        let fixture = |c: &mut Cpu, seed| {
            setup(c, seed, entry);
            extra(c, seed);
            if seed >= seeds / 2 {
                c.bus.write32(UNWIND_AT, (seed - seeds / 2) % 40);
            }
        };
        if matches!(entry, UPDATE_PREVIEW | INIT_PREVIEW) {
            fakes::boundary_mapped(old, typed, seeds, &fixture, preview_internal_call, &[]);
        } else {
            fakes::boundary(old, typed, seeds, &fixture);
        }
    }

    #[test]
    fn update_boundary() {
        // Base update followed by preview update, and unwinding from either call.
        boundary(
            ee::s02::f_00182c38__generated,
            update_a,
            UPDATE,
            96,
            &|_, _| {},
        );
    }

    fn notify_old(c: &mut Cpu) {
        ee::s02::f_00182c68__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn notify_typed(c: &mut Cpu) {
        notify_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn on_widget_notify_boundary() {
        // Nine, other keys, and noncanonical whole-register values with low word nine.
        fakes::boundary_mapped(
            notify_old,
            notify_typed,
            32,
            &|c, seed| {
                setup(c, seed, WIDGET_NOTIFY);
                c.g[A2][0] = [9, 0, 8, 10, 0x1_0000_0009, u64::MAX][seed as usize % 6];
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn set_preview_active_boundary() {
        // Missing manager, zero/nonzero/wide-only active values, signed player ids;
        // visibility callbacks change flags before the compatibility writes.
        boundary(
            ee::s02::f_001831d0__generated,
            set_active_a,
            SET_PREVIEW_ACTIVE,
            120,
            &|c, seed| {
                c.g[A1][0] = [0, 1, 0x1_0000_0000, u64::MAX][seed as usize % 4];
                if seed % 5 == 0 {
                    c.bus.write32(APP + APP_FRONT_END, 0);
                }
            },
        );
    }

    fn ctor_old(c: &mut Cpu) {
        ee::s02::f_00183238__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn ctor_typed(c: &mut Cpu) {
        rider_detail_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn rider_detail_ctor_boundary() {
        // Signed-byte truncation, live engine reload after the base ctor, full return pointer.
        boundary(ctor_old, ctor_typed, RIDER_DETAIL_CTOR, 96, &|_, _| {});
    }

    #[test]
    fn dtor_boundary() {
        // Vtable installed before base destruction; retain all deletion-flag bits.
        boundary(
            ee::s04::f_001dd8a0__generated,
            dtor_a,
            CHAR_SETUP_DTOR,
            96,
            &|c, seed| {
                c.g[A1][0] = [0, 1, 3, 0x1234_5678_0000_0001][seed as usize % 4];
            },
        );
    }

    /// The `.lit4` constants of the real old `Math_SinCos` the old side composes (`gp - 0x2ec0`:
    /// 2/pi, pi/2 and the sine polynomial, the values the typed core uses). On hash words the old
    /// range reduction leaves a different remainder in `f12`, which the next calls observe.
    fn sin_cos_constants(c: &mut Cpu) {
        use ssx3_game_util::math_sincos::{HALF_PI, SIN_POLY, TWO_OVER_PI};
        let words = [
            TWO_OVER_PI,
            HALF_PI,
            SIN_POLY[0],
            SIN_POLY[1],
            SIN_POLY[2],
            SIN_POLY[3],
        ];
        difftest::put_words(c, 0x004a_0230, &words.map(|v| v.0));
    }

    #[test]
    fn update_preview_boundary() {
        // Invalid kinds (including a negative lw), missing textures/models, inactive,
        // ordinary update, first frame with/without an animation; real trigonometry covers
        // both angle signs/quadrants. Callbacks mutate height, live transform rotation,
        // first-frame state and animation pointers.
        boundary(
            ee::s02::f_00182ec0__generated,
            update_preview_a,
            UPDATE_PREVIEW,
            192,
            &|c, seed| {
                sin_cos_constants(c);
                match seed % 8 {
                    0 => c.bus.write32(RIDER + RIDER_KIND, 10),
                    1 => c.bus.write32(RIDER + RIDER_KIND, u32::MAX),
                    2 => c.bus.write32(RIDER + RIDER_TEXTURES, 0),
                    3 => c.bus.write32(RIDER + RIDER_MODELS, 0),
                    4 => c.bus.write32(SELF + PREVIEW_ACTIVE, 0),
                    5 => c.bus.write32(SELF + PREVIEW_FIRST_FRAME, 0),
                    6 => c.bus.write32(RIDER + RIDER_ANIMATION, 0),
                    _ => {}
                }
            },
        );
    }

    #[test]
    fn init_boundary() {
        // Null/non-null screens, each widget missing/present, player 0/1/other and both
        // game paths; live manager/player/screen and visibility-vtable changes.
        boundary(
            ee::s02::f_00182928__generated,
            init_a,
            INIT,
            240,
            &|_, _| {},
        );
    }

    #[test]
    fn shutdown_boundary() {
        // Preview disabled before base shutdown, with unwinds at either call.
        boundary(
            ee::s02::f_00182c08__generated,
            shutdown_a,
            SHUTDOWN,
            96,
            &|_, _| {},
        );
    }

    #[test]
    fn on_widget_action_boundary() {
        // Null item, 5/6 with null/non-null factory results, 7 with null/non-null
        // allocations, ignored and wide events, signed deltas and live engine reloads.
        const EVENTS: [u64; 12] = [5, 6, 7, 5, 6, 7, 0, 4, 8, 0x1_0000_0005, u64::MAX, 7];
        boundary(
            ee::s02::f_00182c80__generated,
            widget_action_a,
            WIDGET_ACTION,
            240,
            &|c, seed| {
                c.g[A1][0] = if seed % 13 == 0 {
                    0
                } else {
                    wide(seed, WIDGETS)
                };
                c.g[A2][0] = EVENTS[seed as usize % EVENTS.len()];
            },
        );
    }

    #[test]
    fn init_preview_boundary() {
        // Positive/negative character bytes and player indices, exact constant camera vectors,
        // live manager and FOV after callbacks, first-frame store before the final update.
        boundary(
            ee::s02::f_00182db8__generated,
            init_preview_a,
            INIT_PREVIEW,
            144,
            &|_, _| {},
        );
    }
}
