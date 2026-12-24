//! UI compatibility fields stay in guest RAM; vectors, colours and traversal
//! cursors are Rust values. Pointer colour sources are reloaded after the copy.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::GameModule;

pub type UiVec3 = [f32; 3];
pub type UiColor = [f32; 4];

const NODE_PREV: u32 = 0;
const NODE_NEXT: u32 = 4;
const NODE_VTABLE: u32 = 8;
const OBJECT_ANIMATION: u32 = 0x0c;
const OBJECT_PLAYBACK: u32 = 0x10;
const OBJECT_ATTRIBUTES: u32 = 0x14;
const OBJECT_MISC: u32 = 0x18;
const OBJECT_COLOR: u32 = 0x1c;
const OBJECT_ANGLE: u32 = 0x2c;
const OBJECT_HASH: u32 = 0x38;
const OBJECT_EVENTS: u32 = 0x3c;
const OBJECT_PARENT: u32 = 0x40;
const OBJECT_POSITION: u32 = 0x44;
const OBJECT_SCALE: u32 = 0x50;
const OBJECT_SCREEN: u32 = 0x5c;
const OBJECT_SIZE: u32 = 0x60;
const OBJECT_SOUND: u32 = 0x6c;
const OBJECT_VTABLE: u32 = 0x0049_4bd8;
const ZERO_VECTOR: u32 = 0x004f_f0d8;
const VECTOR_ATTRIBUTES: u32 = 0x74;
const VECTOR_TRIANGLES: u32 = 0x78;
const VECTOR_COLORS: u32 = 0x7c;
const VECTOR_POSITIONS: u32 = 0x80;
const VECTOR_RENDER_POSITIONS: u32 = 0x84;
const VECTOR_UV: u32 = 0x88;
const VECTOR_VERTICES: u32 = 0x8c;
const VECTOR_VTABLE: u32 = 0x0049_41b8;
const STATE_NAME: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_PAD: u32 = 0x14;
const STATE_PAD_MASK: u32 = 0x15;
const STATE_ATTRIBUTES: u32 = 0x1c;
const STATE_PARENT: u32 = 0x20;
const STATE_SCREENS: u32 = 0x24;
const STATE_SCREEN: u32 = 0x40;
const STATE_USER: u32 = 0x44;
const STATE_VTABLE: u32 = 0x0049_46c8;
const ENGINE_INPUT: u32 = 0x0c;
const SCREEN_OBJECT_DATA: u32 = 0x38;
const SCREEN_OBJECT_ARRAY: u32 = 0x3c;
const SCREEN_ROOT: u32 = 0x40;
const SCROLL_ATTRIBUTES: u32 = 0x74;
const SCROLL_LIST: u32 = 0x8c;
const SCROLL_BAR: u32 = 0xb8;
const SCROLL_LINE_OFFSETS: u32 = 0xbc;
const SCROLL_STRING: u32 = 0xc0;
const SCROLL_SELECTION: u32 = 0xc4;
const SCROLL_LINES_OFFSET: u32 = 0xc6;
const SCROLL_LINE_SIZE: u32 = 0xc8;
const SCROLL_PIXEL_OFFSET: u32 = 0xcc;
const SCROLL_VTABLE: u32 = 0x0049_4278;
const OVERLAY_PDA: u32 = 0x50;
const APP_GAME: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const GAME_TRANSITION: u32 = 0x64;
const TRANSITION_MODE: u32 = 0x10;
const MANAGER_STATES: u32 = 0x18;

const LIST_CTOR: u32 = 0x0039_77e8;
const LIST_FIRST: u32 = 0x0039_7840;
const NODE_IS_SENTINEL: u32 = 0x0039_7718;
const BASE_CTOR: u32 = 0x0039_fb30;
const SCROLL_SET_NAV: u32 = 0x003a_1310;
const TRANSITION_FORCE_OFF: u32 = 0x002e_a820;
const HASH: u32 = 0x0031_7670;
const FIND_STATE: u32 = 0x0039_f9d8;
const PDA_NAME: u32 = 0x004a_20d0;
const GET_SIZE_SLOT: u32 = 0xa0;
const SET_SIZE_SLOT: u32 = 0xa8;
const SET_COLOR_SLOT: u32 = 0x58;
const GET_SIZE: u32 = 0x003a_4c90;
const SET_SIZE: u32 = 0x003a_4cb0;
const VECTOR_GET_SIZE: u32 = 0x003a_3d70;
const VECTOR_SET_SIZE: u32 = 0x003a_3e38;
const SET_COLOR: u32 = 0x003a_4af8;
const VECTOR_SET_COLOR: u32 = 0x003a_3398;

fn at(object: u64, field: u32) -> u32 {
    (object as u32).wrapping_add(field)
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for i in 0..arguments.len().max(4) {
        c.g[A0 + i][0] = arguments.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn resolve_virtual(c: &mut Cpu, object: u64, slot: u32) -> (u64, u32) {
    let table = c.lw(at(object, NODE_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

fn virtual_call(c: &mut Cpu, object: u64, slot: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    let (adjusted, target) = resolve_virtual(c, object, slot);
    let mut args = [0; 8];
    args[0] = adjusted;
    args[1..1 + arguments.len()].copy_from_slice(arguments);
    call(c, target, &args[..1 + arguments.len()])
}

fn object_flag(c: &mut Cpu, object: u32, enabled: bool, bit: u32) {
    let flags = c.lw(object.wrapping_add(OBJECT_ATTRIBUTES)) as u32;
    let flags = (flags & !(1 << bit)) | ((enabled as u32) << bit);
    c.sw(object.wrapping_add(OBJECT_ATTRIBUTES), flags as u64);
}

pub fn ui_object_v06(c: &mut Cpu, object: u32, enabled: bool) {
    object_flag(c, object, enabled, 3);
}

pub fn ui_object_v08(c: &mut Cpu, object: u32, enabled: bool) {
    object_flag(c, object, enabled, 5);
}

pub fn ui_object_set_visible(c: &mut Cpu, object: u32, visible: bool) {
    object_flag(c, object, visible, 6);
}

fn read_pair(c: &mut Cpu, source: u32) -> u64 {
    if source & 3 == 0 {
        let low = c.lw(source) as u32;
        let high = c.lw(source.wrapping_add(4)) as u32;
        return low as u64 | (high as u64) << 32;
    }
    let mut bytes = [0; 8];
    for (offset, byte) in bytes.iter_mut().enumerate() {
        *byte = c.bus.read8(source.wrapping_add(offset as u32));
    }
    u64::from_le_bytes(bytes)
}

fn write_pair(c: &mut Cpu, destination: u32, value: u64) {
    if destination & 3 == 0 {
        c.sw(destination, value);
        c.sw(destination.wrapping_add(4), value >> 32);
        return;
    }
    for (offset, byte) in value.to_le_bytes().into_iter().enumerate() {
        c.bus.write8(destination.wrapping_add(offset as u32), byte);
    }
}

fn read_color(c: &mut Cpu, source: u32) -> UiColor {
    let low = read_pair(c, source);
    let high = read_pair(c, source.wrapping_add(8));
    [
        f32::from_bits(low as u32),
        f32::from_bits((low >> 32) as u32),
        f32::from_bits(high as u32),
        f32::from_bits((high >> 32) as u32),
    ]
}

fn write_color(c: &mut Cpu, destination: u32, color: UiColor) {
    let low = color[0].to_bits() as u64 | (color[1].to_bits() as u64) << 32;
    let high = color[2].to_bits() as u64 | (color[3].to_bits() as u64) << 32;
    write_pair(c, destination, low);
    write_pair(c, destination.wrapping_add(8), high);
}

pub fn ui_object_set_color(c: &mut Cpu, object: u32, color: UiColor) {
    write_color(c, object.wrapping_add(OBJECT_COLOR), color);
}

pub fn ui_object_set_color_ptr(c: &mut Cpu, object: u32, source: u32) {
    let color = read_color(c, source);
    ui_object_set_color(c, object, color);
}

fn vector_color(c: &mut Cpu, vector: u32, mut source: impl FnMut(&mut Cpu) -> UiColor) {
    let color = source(c);
    ui_object_set_color(c, vector, color);
    if c.lw(vector.wrapping_add(VECTOR_COLORS)) == 0 {
        return;
    }
    // The compatibility source can overlap the object colour just written.
    let color = source(c);
    let packed = color.map(|component| {
        let scaled = FpuF32(component.to_bits()) * FpuF32(0x437f_0000);
        f32::from_bits(FpuF32::from_i32(scaled.to_i32()).0)
    });
    if (c.lw(vector.wrapping_add(VECTOR_ATTRIBUTES)) as u32) >> 17 == 0 {
        return;
    }
    let mut index = 0u32;
    loop {
        let colors = c.lw(vector.wrapping_add(VECTOR_COLORS)) as u32;
        write_color(c, colors.wrapping_add(index.wrapping_mul(16)), packed);
        index = index.wrapping_add(1);
        // A vertex colour destination can alias the count or the array pointer.
        let count = (c.lw(vector.wrapping_add(VECTOR_ATTRIBUTES)) as u32) >> 17;
        if index >= count {
            break;
        }
    }
}

pub fn ui_vector_set_color(c: &mut Cpu, vector: u32, color: UiColor) {
    vector_color(c, vector, |_| color);
}

pub fn ui_vector_set_color_ptr(c: &mut Cpu, vector: u32, source: u32) {
    vector_color(c, vector, |c| read_color(c, source));
}

pub fn ui_vector_ctor(c: &mut Cpu, object: u64, screen: u64, parent: u64) -> Result<u64, Unwound> {
    call(c, BASE_CTOR, &[object, screen, parent])?;
    let flags = c.lw(at(object, VECTOR_ATTRIBUTES)) as u32;
    c.sw(at(object, NODE_VTABLE), VECTOR_VTABLE as u64);
    c.sw(at(object, VECTOR_ATTRIBUTES), (flags & 0x1_fffc) as u64);
    for field in [
        VECTOR_TRIANGLES,
        VECTOR_COLORS,
        VECTOR_POSITIONS,
        VECTOR_RENDER_POSITIONS,
        VECTOR_UV,
        VECTOR_VERTICES,
    ] {
        c.sw(at(object, field), 0);
    }
    Ok(object)
}

fn read_vec3(c: &mut Cpu, source: u32) -> UiVec3 {
    let low = read_pair(c, source);
    let z = c.lw(source.wrapping_add(8)) as u32;
    [
        f32::from_bits(low as u32),
        f32::from_bits((low >> 32) as u32),
        f32::from_bits(z),
    ]
}

fn write_vec3(c: &mut Cpu, destination: u32, vector: UiVec3) {
    let low = vector[0].to_bits() as u64 | (vector[1].to_bits() as u64) << 32;
    write_pair(c, destination, low);
    c.sw(destination.wrapping_add(8), vector[2].to_bits() as u64);
}

pub fn ui_object_get_vec3_at60(c: &mut Cpu, object: u32) -> UiVec3 {
    read_vec3(c, object.wrapping_add(OBJECT_SIZE))
}

pub fn ui_object_get_vec3_at60_ptr(c: &mut Cpu, object: u32, destination: u32) {
    let vector = ui_object_get_vec3_at60(c, object);
    write_vec3(c, destination, vector);
}

pub fn ui_object_set_vec3_at60(c: &mut Cpu, object: u32, vector: UiVec3) {
    write_vec3(c, object.wrapping_add(OBJECT_SIZE), vector);
}

pub fn ui_object_set_vec3_at60_ptr(c: &mut Cpu, object: u32, source: u32) {
    let vector = read_vec3(c, source);
    ui_object_set_vec3_at60(c, object, vector);
}

// Only an unknown legacy virtual implementation needs a guest-pointer buffer.
// The synchronous Vec3 ABI uses 12 bytes, the Color ABI 16; neither pointer
// escapes the call. A nonlocal unwind owns its SP and must not be overwritten.
fn legacy_value_buffer<R>(
    c: &mut Cpu,
    body: impl FnOnce(&mut Cpu, u32) -> Result<R, Unwound>,
) -> Result<R, Unwound> {
    let old_sp = c.g[SP][0];
    let buffer = (old_sp as u32).wrapping_sub(0x10);
    c.g[SP][0] = sx(buffer);
    let result = body(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = old_sp;
    }
    result
}

fn legacy_get_vec3_bridge(
    c: &mut Cpu,
    object: u64,
    target: u32,
    initial: UiVec3,
) -> Result<UiVec3, Unwound> {
    legacy_value_buffer(c, |c, buffer| {
        write_vec3(c, buffer, initial);
        call(c, target, &[object, sx(buffer)])?;
        Ok(read_vec3(c, buffer))
    })
}

fn legacy_set_vec3(c: &mut Cpu, object: u64, target: u32, vector: UiVec3) -> Flow {
    legacy_value_buffer(c, |c, buffer| {
        write_vec3(c, buffer, vector);
        call(c, target, &[object, sx(buffer)])?;
        Ok(())
    })
}

fn legacy_set_color(c: &mut Cpu, object: u64, target: u32, color: UiColor) -> Flow {
    legacy_value_buffer(c, |c, buffer| {
        write_color(c, buffer, color);
        call(c, target, &[object, sx(buffer)])?;
        Ok(())
    })
}

/// `initial` is the previous in/out value, including any lanes a method leaves
/// untouched. Resolves slot 20 now; a later setter resolves its own live table.
pub fn ui_object_get_vec3_virtual(
    c: &mut Cpu,
    object: u64,
    initial: UiVec3,
) -> Result<UiVec3, Unwound> {
    let (adjusted, target) = resolve_virtual(c, object, GET_SIZE_SLOT);
    match target {
        GET_SIZE => Ok(ui_object_get_vec3_at60(c, adjusted as u32)),
        VECTOR_GET_SIZE => Ok(
            crate::ui_runtime_support::ui_vector_get_size(c, adjusted as u32).unwrap_or(initial),
        ),
        _ => legacy_get_vec3_bridge(c, adjusted, target, initial),
    }
}

pub fn ui_object_set_vec3_virtual(c: &mut Cpu, object: u64, vector: UiVec3) -> Flow {
    let (adjusted, target) = resolve_virtual(c, object, SET_SIZE_SLOT);
    match target {
        SET_SIZE => {
            ui_object_set_vec3_at60(c, adjusted as u32, vector);
            Ok(())
        }
        VECTOR_SET_SIZE => {
            crate::ui_runtime_support::ui_vector_set_size(c, adjusted as u32, vector);
            Ok(())
        }
        _ => legacy_set_vec3(c, adjusted, target, vector),
    }
}

pub fn ui_object_set_color_virtual(c: &mut Cpu, object: u64, color: UiColor) -> Flow {
    let (adjusted, target) = resolve_virtual(c, object, SET_COLOR_SLOT);
    match target {
        SET_COLOR => {
            ui_object_set_color(c, adjusted as u32, color);
            Ok(())
        }
        VECTOR_SET_COLOR => {
            ui_vector_set_color(c, adjusted as u32, color);
            Ok(())
        }
        _ => legacy_set_color(c, adjusted, target, color),
    }
}

pub fn ui_list_first(c: &mut Cpu, list: u32) -> u64 {
    let node = c.lw(list.wrapping_add(NODE_NEXT));
    if c.lw(at(node, NODE_NEXT)) == node {
        0
    } else {
        node
    }
}

pub fn ui_state_update(c: &mut Cpu, state: u64) -> Flow {
    let engine = c.lw(at(state, STATE_ENGINE));
    let mut mask = c.lb(at(state, STATE_PAD_MASK)) as i8 as i32;
    let pad = c.lw(at(engine, ENGINE_INPUT));
    c.sb(at(state, STATE_PAD), 0);
    loop {
        let index = c.lbu(at(state, STATE_PAD));
        virtual_call(c, pad, 0x160, &[index])?;
        let available = virtual_call(c, pad, 0x168, &[])? != 0;
        let handle = available
            && (virtual_call(c, pad, 0x148, &[])? != 0
                || (virtual_call(c, pad, 0x140, &[])? != 0 && mask & 1 != 0));
        if handle {
            if virtual_call(c, state, 0x40, &[pad])? == 0 {
                let mut screen = call(c, LIST_FIRST, &[sx(at(state, STATE_SCREENS))])?;
                if screen != 0 {
                    loop {
                        if c.lw(at(screen, OBJECT_ATTRIBUTES)) & 1 != 0
                            && virtual_call(c, screen, 0x20, &[pad])? != 0
                        {
                            break;
                        }
                        screen = c.lw(at(screen, NODE_NEXT));
                        if call(c, NODE_IS_SENTINEL, &[screen])? != 0 {
                            break;
                        }
                    }
                }
            }
            virtual_call(c, state, 0x48, &[pad])?;
            break;
        }
        mask >>= 1;
        let next = (c.lbu(at(state, STATE_PAD)) as u32).wrapping_add(1);
        c.sb(at(state, STATE_PAD), next as u64);
        if (next as i8) >= 2 {
            break;
        }
    }
    c.sb(at(state, STATE_PAD), u8::MAX as u64);
    Ok(())
}

pub fn cov_state_overlay_init(c: &mut Cpu, state: u64, app: u32) -> Flow {
    c.sw(at(state, OVERLAY_PDA), 0);
    let game = c.lw(app.wrapping_add(APP_GAME));
    if game != 0 {
        let transition =
            sx(c.read_object::<GameModule, _>(game as u32, |g| g.cut_scene_transition_man));
        let mode = c.lw(at(transition, TRANSITION_MODE));
        if mode != 0 {
            call(c, TRANSITION_FORCE_OFF, &[transition])?;
            if mode == 1 || mode == 3 {
                c.sw(at(state, OVERLAY_PDA), 1);
            }
        }
    }
    let engine = c.lw(at(state, STATE_ENGINE));
    let states = sx(at(engine, MANAGER_STATES));
    let hash = call(c, HASH, &[PDA_NAME as u64])?;
    let object = call(c, FIND_STATE, &[states, hash])?;
    if object != 0 {
        virtual_call(c, object, 0xc0, &[3, 0, object])?;
    }
    Ok(())
}

pub fn ui_state_ctor_2(c: &mut Cpu, state: u64, engine: u64, parent: u64) -> Result<u64, Unwound> {
    c.sb(at(state, STATE_PAD), u8::MAX as u64);
    c.sw(at(state, NODE_NEXT), state);
    c.sw(at(state, NODE_PREV), state);
    c.sw(at(state, STATE_NAME), 0);
    c.sw(at(state, STATE_ENGINE), engine);
    c.sb(at(state, STATE_PAD_MASK), 0x0f);
    c.sh(at(state, STATE_ATTRIBUTES), 0x218);
    c.sw(at(state, STATE_PARENT), parent);
    c.sw(at(state, NODE_VTABLE), STATE_VTABLE as u64);
    call(c, LIST_CTOR, &[sx(at(state, STATE_SCREENS))])?;
    c.sb(at(state, STATE_USER), u8::MAX as u64);
    c.sw(at(state, STATE_SCREEN), 0);
    Ok(state)
}

pub fn c_ui_text_scroll_ctor(
    c: &mut Cpu,
    object: u64,
    screen: u64,
    parent: u64,
) -> Result<u64, Unwound> {
    call(c, BASE_CTOR, &[object, screen, parent])?;
    let attributes = c.lbu(at(object, SCROLL_ATTRIBUTES));
    c.sw(at(object, NODE_VTABLE), SCROLL_VTABLE as u64);
    c.sb(at(object, SCROLL_ATTRIBUTES), attributes & 0xc6);
    call(c, LIST_CTOR, &[sx(at(object, SCROLL_LIST))])?;
    for field in [SCROLL_BAR, SCROLL_LINE_OFFSETS, SCROLL_STRING] {
        c.sw(at(object, field), 0);
    }
    for field in [SCROLL_SELECTION, SCROLL_LINES_OFFSET, SCROLL_LINE_SIZE] {
        c.sh(at(object, field), 0);
    }
    c.sw(at(object, SCROLL_PIXEL_OFFSET), 0);
    call(c, SCROLL_SET_NAV, &[object, 0])?;
    Ok(object)
}

pub fn ui_object_ctor(c: &mut Cpu, object: u64, screen: u64, parent: u64) -> u64 {
    let attributes = c.lw(at(object, OBJECT_ATTRIBUTES)) as u32;
    let attributes = ((((attributes | 1) & !0x1fb4) | 0x4a) & 0xfff8_1fff) | 0x12000;
    c.sw(at(object, NODE_VTABLE), OBJECT_VTABLE as u64);
    c.sw(at(object, OBJECT_ATTRIBUTES), attributes as u64);
    c.sw(at(object, NODE_NEXT), object);
    c.sw(at(object, NODE_PREV), object);
    c.sw(at(object, OBJECT_ANIMATION), 0);
    c.sb(at(object, OBJECT_PLAYBACK), 0);
    c.sw(at(object, OBJECT_MISC), 0);
    ui_object_set_color(c, object as u32, [f32::from_bits(0x3f80_0000); 4]);
    let zero = read_vec3(c, ZERO_VECTOR);
    write_vec3(c, at(object, OBJECT_ANGLE), zero);
    c.sw(at(object, OBJECT_PARENT), parent);
    c.sw(at(object, OBJECT_HASH), 0);
    c.sw(at(object, OBJECT_EVENTS), 0);
    let zero = read_vec3(c, ZERO_VECTOR);
    write_vec3(c, at(object, OBJECT_POSITION), zero);
    c.sw(at(object, OBJECT_SCALE + 8), 0x3f80_0000);
    c.sw(at(object, OBJECT_SCREEN), screen);
    c.sw(at(object, OBJECT_SCALE), 0x3f80_0000);
    c.sw(at(object, OBJECT_SCALE + 4), 0x3f80_0000);
    let zero = read_vec3(c, ZERO_VECTOR);
    write_vec3(c, at(object, OBJECT_SIZE), zero);
    c.sw(at(object, OBJECT_SOUND), 4);
    c.sw(at(object, OBJECT_SOUND + 4), 6);
    object
}

pub fn ui_screen_find_object(c: &mut Cpu, screen: u32, hash: u64) -> u64 {
    let objects = c.lw(screen.wrapping_add(SCREEN_OBJECT_ARRAY)) as u32;
    if objects == 0 {
        return 0;
    }
    let data = c.lw(screen.wrapping_add(SCREEN_OBJECT_DATA)) as u32;
    let count = c.lw(data);
    let mut index = 0u32;
    if count != 0 {
        loop {
            let object = c.lw(objects.wrapping_add(index.wrapping_mul(4)));
            index = index.wrapping_add(1);
            if object != 0 && c.lw(at(object, OBJECT_HASH)) == hash {
                return object;
            }
            if sx(index) >= count {
                break;
            }
        }
    }
    0
}

pub fn ui_state_render(c: &mut Cpu, state: u64) -> Flow {
    let mut screen = call(c, LIST_FIRST, &[sx(at(state, STATE_SCREENS))])?;
    if screen == 0 {
        return Ok(());
    }
    virtual_call(c, state, 0x70, &[])?;
    loop {
        let root = sx(at(screen, SCREEN_ROOT));
        if c.lw(at(root, OBJECT_ATTRIBUTES)) & (1 << 6) != 0 {
            c.f[12] = 0;
            c.f[13] = 0;
            virtual_call(c, root, 0x88, &[])?;
        }
        screen = c.lw(at(screen, NODE_NEXT));
        if call(c, NODE_IS_SENTINEL, &[screen])? != 0 {
            break;
        }
    }
    Ok(())
}

pub fn ui_state_on_net_event() -> i32 {
    0
}

macro_rules! flag_adapter {
    ($name:ident, $core:ident) => {
        fn $name(c: &mut Cpu) {
            let object = abi::arg(c, 0);
            let enabled = abi::arg64(c, 1) != 0;
            $core(c, object, enabled);
            abi::ret(c);
        }
    };
}

flag_adapter!(ui_object_v06_a, ui_object_v06);
flag_adapter!(ui_object_v08_a, ui_object_v08);
flag_adapter!(ui_object_set_visible_a, ui_object_set_visible);

macro_rules! pointer_adapter {
    ($name:ident, $core:ident) => {
        fn $name(c: &mut Cpu) {
            let (object, pointer) = (abi::arg(c, 0), abi::arg(c, 1));
            $core(c, object, pointer);
            abi::ret(c);
        }
    };
}

pointer_adapter!(ui_object_set_color_a, ui_object_set_color_ptr);
pointer_adapter!(ui_vector_set_color_a, ui_vector_set_color_ptr);
pointer_adapter!(ui_object_get_vec3_at60_a, ui_object_get_vec3_at60_ptr);
pointer_adapter!(ui_object_set_vec3_at60_a, ui_object_set_vec3_at60_ptr);

macro_rules! constructor_adapter {
    ($name:ident, $core:ident) => {
        fn $name(c: &mut Cpu) {
            let arguments = [abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2)];
            let ra = c.g[RA][0];
            if let Ok(result) = $core(c, arguments[0], arguments[1], arguments[2]) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

constructor_adapter!(ui_vector_ctor_a, ui_vector_ctor);
constructor_adapter!(ui_state_ctor_2_a, ui_state_ctor_2);
constructor_adapter!(c_ui_text_scroll_ctor_a, c_ui_text_scroll_ctor);

fn ui_object_ctor_a(c: &mut Cpu) {
    let arguments = [abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2)];
    c.g[V0][0] = ui_object_ctor(c, arguments[0], arguments[1], arguments[2]);
    abi::ret(c);
}

fn ui_list_first_a(c: &mut Cpu) {
    let list = abi::arg(c, 0);
    c.g[V0][0] = ui_list_first(c, list);
    abi::ret(c);
}

fn ui_state_update_a(c: &mut Cpu) {
    let state = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if ui_state_update(c, state).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn cov_state_overlay_init_a(c: &mut Cpu) {
    let state = abi::arg64(c, 0);
    let app = c.lw(abi::r32(c, GP).wrapping_sub(0x848)) as u32;
    let ra = c.g[RA][0];
    if cov_state_overlay_init(c, state, app).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ui_screen_find_object_a(c: &mut Cpu) {
    let (screen, hash) = (abi::arg(c, 0), abi::arg64(c, 1));
    c.g[V0][0] = ui_screen_find_object(c, screen, hash);
    abi::ret(c);
}

pub fn ui_state_render_a(c: &mut Cpu) {
    let state = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if ui_state_render(c, state).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ui_state_on_net_event_a(c: &mut Cpu) {
    abi::set_ret(c, ui_state_on_net_event() as u32);
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_4a28, ui_object_v06_a, "UIObject_v06"),
    (0x003a_4a68, ui_object_v08_a, "UIObject_v08"),
    (0x003a_4a88, ui_object_set_visible_a, "UIObject_SetVisible"),
    (0x003a_4af8, ui_object_set_color_a, "UIObject_SetColor"),
    (0x003a_3398, ui_vector_set_color_a, "UIVector_SetColor"),
    (0x003a_3280, ui_vector_ctor_a, "UIVector_ctor"),
    (
        0x003a_4c90,
        ui_object_get_vec3_at60_a,
        "UIObject_GetVec3At60",
    ),
    (
        0x003a_4cb0,
        ui_object_set_vec3_at60_a,
        "UIObject_SetVec3At60",
    ),
    (0x0039_7840, ui_list_first_a, "UIList_First"),
    (0x0039_e510, ui_state_update_a, "UIState_Update"),
    (
        0x0020_a380,
        cov_state_overlay_init_a,
        "cOVStateOverlay_Init",
    ),
    (0x0039_e318, ui_state_ctor_2_a, "UIState_ctor_2"),
    (0x003a_1148, c_ui_text_scroll_ctor_a, "cUITextScroll_ctor"),
    (0x0039_fb30, ui_object_ctor_a, "cUIThing_cUIThing"),
    (0x0039_d860, ui_screen_find_object_a, "UIScreen_FindObject"),
    (0x0039_e6b8, ui_state_render_a, "UIState_Render"),
    (0x003a_5b40, ui_state_on_net_event_a, "UIState_OnNetEvent"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, DATA};
    use ssx3_ee_rt::cpu::reg::T3;

    const GATE: u32 = DATA + 0x3f058;
    const MAGIC: u32 = 0x6e12_000b;
    const BASE: u32 = DATA + 0x98000;
    const RESULT: u32 = BASE;
    const COUNTER: u32 = BASE + 8;
    const MODE: u32 = BASE + 0x0c;
    const ENTRY: u32 = BASE + 0x10;
    const UNWIND: u32 = BASE + 0x14;
    const PORT_COUNT: u32 = BASE + 0x18;
    const INPUT_COUNT: u32 = BASE + 0x1c;
    const FIRST_RESULT: u32 = BASE + 0x20;
    const FIND_RESULT: u32 = BASE + 0x28;
    const VALUE_RESULT: u32 = BASE + 0x40;
    const VALUE_STATUS: u32 = BASE + 0x50;
    const VALUE_INITIAL: u32 = BASE + 0x60;
    const LEGACY_BRIDGE_GATE: u32 = BASE + 0x70;
    const VALUE_UNWOUND_SP: u32 = crate::difftest::SP - 0x300;
    const JOURNAL: u32 = BASE + 0x400;
    const OBJECT: u32 = BASE + 0x1000;
    const STATE: u32 = BASE + 0x1200;
    const ENGINE: u32 = BASE + 0x1300;
    const ENGINE_2: u32 = BASE + 0x1400;
    const PAD: u32 = BASE + 0x1500;
    const SCREEN_1: u32 = BASE + 0x1700;
    const SCREEN_2: u32 = BASE + 0x1900;
    const END: u32 = BASE + 0x1b00;
    const APP: u32 = BASE + 0x1c00;
    const GAME: u32 = BASE + 0x1d00;
    const TRANSITION: u32 = BASE + 0x1e00;
    const SOURCE: u32 = BASE + 0x2000;
    const COLORS: u32 = BASE + 0x2100;
    const OBJECTS: u32 = BASE + 0x2200;
    const OBJECT_DATA: u32 = BASE + 0x2300;
    const VALUE_OBJECT_2: u32 = BASE + 0x2400;
    const STATE_TABLE: u32 = BASE + 0x3000;
    const STATE_TABLE_2: u32 = BASE + 0x3100;
    const PAD_TABLE: u32 = BASE + 0x3200;
    const PAD_TABLE_2: u32 = BASE + 0x3400;
    const SCREEN_TABLE: u32 = BASE + 0x3600;
    const ROOT_TABLE: u32 = BASE + 0x3700;
    const ROOT_TABLE_2: u32 = BASE + 0x3800;
    const OVERLAY_TABLE: u32 = BASE + 0x3900;
    const VALUE_TABLE: u32 = BASE + 0x3a00;
    const VALUE_TABLE_2: u32 = BASE + 0x3b00;

    // Actual targets: FEUIInput 0x46d1d0 slots 40/41/44/45;
    // UIState 0x4946c8 slots 8/9/14/24; UIScreen 0x494670 slot 4;
    // UIGroup 0x4949e8 slot 17.
    const SET_PORT: u32 = 0x0018_0478;
    const HAS_BINDING: u32 = 0x0018_0498;
    const DIRECT_INPUT: u32 = 0x001d_d560;
    const ANY_INPUT: u32 = 0x0018_0300;
    const STATE_INPUT: u32 = 0x003a_5ab8;
    const STATE_POST_INPUT: u32 = 0x0039_e508;
    const STATE_PRE_RENDER: u32 = 0x003a_5ad0;
    const SCREEN_INPUT: u32 = 0x0039_d758;
    const ROOT_RENDER: u32 = 0x0039_8868;
    const OVERLAY_EVENT: u32 = 0x003a_5b40;
    // Real UIVector slots 20/21; faked only for the generic fallback helper.
    const LEGACY_GET_SIZE: u32 = 0x003a_3d70;
    const LEGACY_SET_SIZE: u32 = 0x003a_3e38;

    fn wide(pointer: u32, seed: u32) -> u64 {
        let high = [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4];
        (high as u64) << 32 | pointer as u64
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[usize], floats: &[usize]) -> u32 {
        let index = c.bus.read32(COUNTER);
        assert!(index < 24, "unbounded widget fixture");
        c.bus.write32(COUNTER, index + 1);
        let record = JOURNAL + index * 0x80;
        c.bus.write32(record, target);
        for &argument in arguments {
            c.bus
                .write64(record + 8 + argument as u32 * 8, c.g[A0 + argument][0]);
        }
        for &float in floats {
            c.bus
                .write32(record + 0x48 + (float - 12) as u32 * 4, c.f[float]);
        }
        record
    }

    fn snapshot(c: &mut Cpu, record: u32, object: u32, fields: &[u32]) {
        assert!(fields.len() <= 10);
        for (i, &field) in fields.iter().enumerate() {
            let value = c.bus.read32(object.wrapping_add(field));
            c.bus.write32(record + 0x58 + i as u32 * 4, value);
        }
    }

    fn finish(c: &mut Cpu, target: u32, result: Option<u64>) {
        let index = c.bus.read32(COUNTER) - 1;
        fakes::fake_call(c, target);
        if let Some(result) = result {
            c.g[V0][0] = result;
        }
        for register in A0..=T3 {
            c.g[register][0] = 0x8765_4321_0000_0000 | target as u64 | register as u64;
        }
        for float in 12..16 {
            c.f[float] = 0x3f00_0000 ^ target ^ float as u32;
        }
        if c.bus.read32(UNWIND) == index {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $generated:ident
            $target:ident [$($argument:literal),*] [$($float:literal),*]
            |$c:ident, $record:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$generated);
                    }
                    if matches!($target, LEGACY_GET_SIZE | LEGACY_SET_SIZE)
                        && $c.bus.read32(LEGACY_BRIDGE_GATE) != MAGIC
                    {
                        return ssx3_ee::$shard::$generated($c);
                    }
                    let $record = record($c, $target, &[$($argument),*], &[$($float),*]);
                    let result: Option<u64> = $body;
                    finish($c, $target, result);
                }
            )*
            fn arm(c: &mut Cpu) {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    prev_cell($name),
                );)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // None of these interfaces consumes t0-t3 or f14-f15. The recorder accepts
    // all eight arguments/four float lanes; Render consumes f12/f13 explicitly.
    gated_fakes! {
        fake_base_ctor s13 OVERRIDE_0039FB30 f_0039fb30__generated
            BASE_CTOR [0, 1, 2] [] |c, rec| {
                let object = c.g[A0][0] as u32;
                snapshot(c, rec, object, &[NODE_VTABLE, VECTOR_ATTRIBUTES]);
                c.bus.write32(object + VECTOR_ATTRIBUTES, 0xfedc_ba9b);
                c.bus.write32(object + NODE_VTABLE, OBJECT_VTABLE);
                Some(c.g[A0][0])
            };
        fake_list_ctor s13 OVERRIDE_003977E8 f_003977e8__generated
            LIST_CTOR [0] [] |c, rec| {
                if c.bus.read32(ENTRY) == 0x0039_e318 {
                    snapshot(c, rec, STATE, &[NODE_PREV, NODE_NEXT, NODE_VTABLE,
                        STATE_NAME, STATE_ENGINE, STATE_PAD, STATE_ATTRIBUTES, STATE_PARENT]);
                    c.bus.write32(STATE + STATE_SCREEN, 0xfedc_ba98);
                    c.bus.write8(STATE + STATE_USER, 0x55);
                } else {
                    snapshot(c, rec, OBJECT, &[NODE_VTABLE, SCROLL_ATTRIBUTES]);
                    c.bus.write32(OBJECT + SCROLL_BAR, 0x1234_5678);
                    c.bus.write16(OBJECT + SCROLL_SELECTION, 0x3456);
                }
                None
            };
        fake_nav s13 OVERRIDE_003A1310 f_003a1310__generated
            SCROLL_SET_NAV [0, 1] [] |c, rec| {
                snapshot(c, rec, OBJECT, &[SCROLL_BAR, SCROLL_LINE_OFFSETS, SCROLL_STRING,
                    SCROLL_SELECTION, SCROLL_LINE_SIZE, SCROLL_PIXEL_OFFSET]);
                c.bus.write32(OBJECT + SCROLL_STRING, 0xface_1234);
                None
            };
        fake_first s13 OVERRIDE_00397840 f_00397840__generated
            LIST_FIRST [0] [] |c, _rec| Some(c.bus.read64(FIRST_RESULT));
        fake_sentinel s13 OVERRIDE_00397718 f_00397718__generated
            NODE_IS_SENTINEL [0] [] |c, _rec| {
                if c.bus.read32(ENTRY) == 0x0039_e6b8 {
                    c.bus.write32(SCREEN_2 + SCREEN_ROOT + OBJECT_ATTRIBUTES, 1 << 6);
                }
                Some((c.g[A0][0] as u32 == END) as u64)
            };
        fake_port s02 OVERRIDE_00180478 f_00180478__generated
            SET_PORT [0, 1] [] |c, rec| {
                snapshot(c, rec, STATE, &[STATE_PAD, STATE_PAD_MASK]);
                let count = c.bus.read32(PORT_COUNT);
                c.bus.write32(PORT_COUNT, count + 1);
                if c.bus.read32(MODE) == 3 && count == 0 {
                    c.bus.write8(STATE + STATE_PAD, 1);
                }
                c.bus.write8(STATE + STATE_PAD_MASK, 0);
                c.bus.write32(ENGINE + ENGINE_INPUT, OBJECT);
                c.bus.write32(PAD + NODE_VTABLE, PAD_TABLE_2);
                None
            };
        fake_binding s02 OVERRIDE_00180498 f_00180498__generated
            HAS_BINDING [0] [] |c, _rec| {
                let mode = c.bus.read32(MODE);
                Some((mode != 0 && (mode != 5 || c.bus.read32(PORT_COUNT) == 2)) as u64)
            };
        fake_direct s04 OVERRIDE_001DD560 f_001dd560__generated
            DIRECT_INPUT [0] [] |c, _rec| {
                Some(matches!(c.bus.read32(MODE), 1 | 6 | 11) as u64)
            };
        fake_any s02 OVERRIDE_00180300 f_00180300__generated
            ANY_INPUT [0] [] |c, _rec| Some((c.bus.read32(MODE) != 3) as u64);
        fake_state_input s13 OVERRIDE_003A5AB8 f_003a5ab8__generated
            STATE_INPUT [0, 1] [] |c, rec| {
                snapshot(c, rec, STATE, &[STATE_PAD, STATE_PAD_MASK]);
                c.bus.write32(STATE + NODE_VTABLE, STATE_TABLE_2);
                Some((c.bus.read32(MODE) == 6) as u64)
            };
        fake_screen_input s13 OVERRIDE_0039D758 f_0039d758__generated
            SCREEN_INPUT [0, 1] [] |c, _rec| {
                let count = c.bus.read32(INPUT_COUNT);
                c.bus.write32(INPUT_COUNT, count + 1);
                c.bus.write32(SCREEN_1 + NODE_NEXT, SCREEN_2);
                c.bus.write32(STATE + NODE_VTABLE, STATE_TABLE_2);
                let mode = c.bus.read32(MODE);
                Some((mode != 10 && (mode != 9 || count != 0)) as u64)
            };
        fake_post s13 OVERRIDE_0039E508 f_0039e508__generated
            STATE_POST_INPUT [0, 1] [] |c, rec| {
                snapshot(c, rec, STATE, &[STATE_PAD, STATE_PAD_MASK]);
                c.bus.write8(STATE + STATE_PAD, 0x73);
                None
            };
        fake_pre_render s13 OVERRIDE_003A5AD0 f_003a5ad0__generated
            STATE_PRE_RENDER [0] [] |c, _rec| {
                let visible = c.bus.read32(MODE) & 1 != 0;
                c.bus.write32(SCREEN_1 + SCREEN_ROOT + OBJECT_ATTRIBUTES, (visible as u32) << 6);
                c.bus.write32(SCREEN_1 + SCREEN_ROOT + NODE_VTABLE, ROOT_TABLE_2);
                if c.bus.read32(ENTRY) == GET_SIZE {
                    c.bus.write32(OBJECT + NODE_VTABLE, VALUE_TABLE_2);
                    c.bus.write32(OBJECT + OBJECT_SIZE, 0x1234_5678);
                }
                None
            };
        fake_root_render s13 OVERRIDE_00398868 f_00398868__generated
            ROOT_RENDER [0] [12, 13] |c, _rec| {
                c.bus.write32(SCREEN_1 + NODE_NEXT, SCREEN_2);
                c.bus.write32(SCREEN_2 + SCREEN_ROOT + OBJECT_ATTRIBUTES, 0);
                None
            };
        fake_force_off s09 OVERRIDE_002EA820 f_002ea820__generated
            TRANSITION_FORCE_OFF [0] [] |c, rec| {
                snapshot(c, rec, STATE, &[OVERLAY_PDA, STATE_ENGINE]);
                c.bus.write32(TRANSITION + TRANSITION_MODE, 7);
                c.bus.write32(STATE + STATE_ENGINE, ENGINE_2);
                None
            };
        fake_hash s10 OVERRIDE_00317670 f_00317670__generated
            HASH [0] [] |c, _rec| {
                c.bus.write32(STATE + STATE_ENGINE, OBJECT);
                Some(0x1234_5678_fedc_ba98)
            };
        fake_find s13 OVERRIDE_0039F9D8 f_0039f9d8__generated
            FIND_STATE [0, 1] [] |c, _rec| Some(c.bus.read64(FIND_RESULT));
        fake_overlay_event s13 OVERRIDE_003A5B40 f_003a5b40__generated
            OVERLAY_EVENT [0, 1, 2] [] |c, rec| {
                snapshot(c, rec, STATE, &[OVERLAY_PDA]);
                None
            };
        fake_legacy_get_size s13 OVERRIDE_003A3D70 f_003a3d70__generated
            LEGACY_GET_SIZE [0] [] |c, rec| {
                let out = c.g[A0 + 1][0] as u32;
                let sp = c.g[SP][0] as u32;
                assert_eq!(out, sp);
                assert_eq!(out & 15, 0);
                // The shared journal keeps the genuine output pointer (with
                // its standard stack normalization), not an invented arity.
                c.bus.write32(rec + 0x48, out.wrapping_sub(sp));
                for lane in 0..3 {
                    let initial = c.bus.read32(out + lane * 4);
                    c.bus.write32(rec + 0x50 + lane * 4, initial);
                }
                let writes = [0, 1, 3][c.bus.read32(MODE) as usize % 3];
                for lane in 0..writes {
                    let value = c.bus.read32(SOURCE + lane * 4);
                    c.bus.write32(out + lane * 4, value);
                    c.bus.write32(OBJECT + OBJECT_SIZE + lane * 4, value ^ 0x8000_0000);
                }
                c.bus.write32(OBJECT + NODE_VTABLE, VALUE_TABLE_2);
                if c.bus.read32(UNWIND) == c.bus.read32(COUNTER) - 1 {
                    c.g[SP][0] = sx(VALUE_UNWOUND_SP);
                }
                Some(0)
            };
        fake_legacy_set_size s13 OVERRIDE_003A3E38 f_003a3e38__generated
            LEGACY_SET_SIZE [0] [] |c, rec| {
                let source = c.g[A0 + 1][0] as u32;
                let object = c.g[A0][0] as u32;
                let sp = c.g[SP][0] as u32;
                assert_eq!(source, sp);
                assert_eq!(source & 15, 0);
                c.bus.write32(rec + 0x48, source.wrapping_sub(sp));
                for lane in 0..3 {
                    let value = c.bus.read32(source + lane * 4);
                    c.bus.write32(rec + 0x50 + lane * 4, value);
                    c.bus.write32(object + OBJECT_SIZE + lane * 4, value);
                }
                if c.bus.read32(UNWIND) == c.bus.read32(COUNTER) - 1 {
                    c.g[SP][0] = sx(VALUE_UNWOUND_SP);
                }
                Some(0)
            };
    }

    macro_rules! real_value_leaves {
        ($($name:ident $slot:ident $generated:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::s13::$generated);
                    }
                    ssx3_ee::s13::$generated(c);
                }
            )*
            fn arm_value_leaves() {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::s13::$slot),
                    $name,
                    prev_cell($name),
                );)*
            }
        };
    }

    real_value_leaves! {
        real_get_size OVERRIDE_003A4C90 f_003a4c90__generated;
        real_set_size OVERRIDE_003A4CB0 f_003a4cb0__generated;
        real_set_color OVERRIDE_003A4AF8 f_003a4af8__generated;
        real_vector_set_color OVERRIDE_003A3398 f_003a3398__generated;
    }

    fn table(c: &mut Cpu, base: u32, slot: u32, target: u32, delta: i16) {
        c.bus.write16(base + slot, delta as u16);
        c.bus.write32(base + slot + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x6e12_000b_0000_0000 ^ entry as u64, 0);
        fill(c, &mut rng, BASE, 0x4000);
        arm(c);
        c.pc = entry;
        c.bus.write32(ENTRY, entry);
        c.bus.write32(MODE, seed % 12);
        c.bus.write32(COUNTER, 0);
        c.bus.write32(PORT_COUNT, 0);
        c.bus.write32(INPUT_COUNT, 0);
        c.bus.write32(UNWIND, u32::MAX);
        c.bus.write32(LEGACY_BRIDGE_GATE, 0);
        c.bus.write64(FIRST_RESULT, wide(SCREEN_1, seed));
        c.bus.write64(FIND_RESULT, wide(OBJECT, seed));
        c.g[A0][0] = wide(OBJECT, seed);
        c.g[A0 + 1][0] = wide(ENGINE, seed + 1);
        c.g[A0 + 2][0] = wide(SCREEN_1, seed + 2);
        c.bus.write32(STATE + STATE_ENGINE, ENGINE);
        c.bus.write32(ENGINE + ENGINE_INPUT, PAD);
        c.bus.write32(STATE + NODE_VTABLE, STATE_TABLE);
        c.bus.write32(PAD + NODE_VTABLE, PAD_TABLE);
        c.bus.write32(SCREEN_1 + NODE_VTABLE, SCREEN_TABLE);
        c.bus.write32(SCREEN_2 + NODE_VTABLE, SCREEN_TABLE);
        c.bus
            .write32(SCREEN_1 + SCREEN_ROOT + NODE_VTABLE, ROOT_TABLE);
        c.bus
            .write32(SCREEN_2 + SCREEN_ROOT + NODE_VTABLE, ROOT_TABLE);
        c.bus.write32(OBJECT + NODE_VTABLE, OVERLAY_TABLE);
        c.bus.write32(SCREEN_1 + NODE_NEXT, SCREEN_2);
        c.bus.write32(SCREEN_2 + NODE_NEXT, END);
        for slot in [0x40, 0x48, 0x70] {
            let target = match slot {
                0x40 => STATE_INPUT,
                0x48 => STATE_POST_INPUT,
                _ => STATE_PRE_RENDER,
            };
            table(c, STATE_TABLE, slot, target, -4);
            table(c, STATE_TABLE_2, slot, target, 12);
        }
        for (slot, target) in [
            (0x140, ANY_INPUT),
            (0x148, DIRECT_INPUT),
            (0x160, SET_PORT),
            (0x168, HAS_BINDING),
        ] {
            table(c, PAD_TABLE, slot, target, 4);
            table(c, PAD_TABLE_2, slot, target, -8);
        }
        table(c, SCREEN_TABLE, 0x20, SCREEN_INPUT, -4);
        table(c, ROOT_TABLE, 0x88, ROOT_RENDER, 8);
        table(c, ROOT_TABLE_2, 0x88, ROOT_RENDER, -12);
        table(c, OVERLAY_TABLE, 0xc0, OVERLAY_EVENT, 4);
    }

    fn result(c: &mut Cpu) {
        if c.pc == crate::difftest::RA {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! oracle {
        ($old:ident, $new:ident, $shard:ident, $generated:ident, $adapter:ident, $result:expr) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::$shard::$generated(c);
                if $result {
                    result(c);
                }
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                if $result {
                    result(c);
                }
            }
        };
    }

    oracle!(
        old_enabled,
        new_enabled,
        s13,
        f_003a4a28__generated,
        ui_object_v06_a,
        false
    );
    oracle!(
        old_static,
        new_static,
        s13,
        f_003a4a68__generated,
        ui_object_v08_a,
        false
    );
    oracle!(
        old_visible,
        new_visible,
        s13,
        f_003a4a88__generated,
        ui_object_set_visible_a,
        false
    );
    oracle!(
        old_color,
        new_color,
        s13,
        f_003a4af8__generated,
        ui_object_set_color_a,
        false
    );
    oracle!(
        old_vector_color,
        new_vector_color,
        s13,
        f_003a3398__generated,
        ui_vector_set_color_a,
        false
    );
    oracle!(
        old_vector_ctor,
        new_vector_ctor,
        s13,
        f_003a3280__generated,
        ui_vector_ctor_a,
        true
    );
    oracle!(
        old_get_vec,
        new_get_vec,
        s13,
        f_003a4c90__generated,
        ui_object_get_vec3_at60_a,
        false
    );
    oracle!(
        old_set_vec,
        new_set_vec,
        s13,
        f_003a4cb0__generated,
        ui_object_set_vec3_at60_a,
        false
    );
    oracle!(
        old_first,
        new_first,
        s13,
        f_00397840__generated,
        ui_list_first_a,
        true
    );
    oracle!(
        old_update,
        new_update,
        s13,
        f_0039e510__generated,
        ui_state_update_a,
        false
    );
    oracle!(
        old_overlay,
        new_overlay,
        s05,
        f_0020a380__generated,
        cov_state_overlay_init_a,
        false
    );
    oracle!(
        old_state_ctor,
        new_state_ctor,
        s13,
        f_0039e318__generated,
        ui_state_ctor_2_a,
        true
    );
    oracle!(
        old_scroll_ctor,
        new_scroll_ctor,
        s13,
        f_003a1148__generated,
        c_ui_text_scroll_ctor_a,
        true
    );
    oracle!(
        old_object_ctor,
        new_object_ctor,
        s13,
        f_0039fb30__generated,
        ui_object_ctor_a,
        true
    );
    oracle!(
        old_find_object,
        new_find_object,
        s13,
        f_0039d860__generated,
        ui_screen_find_object_a,
        true
    );
    oracle!(
        old_render,
        new_render,
        s13,
        f_0039e6b8__generated,
        ui_state_render_a,
        false
    );
    oracle!(
        old_net_event,
        new_net_event,
        s13,
        f_003a5b40__generated,
        ui_state_on_net_event_a,
        true
    );

    fn flags(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A0 + 1][0] = [0, 1, 2, 1 << 32, u64::MAX][seed as usize % 5];
    }

    #[test]
    fn ui_object_v06_boundary() {
        // False, canonical true and high-word-only/noncanonical true.
        fakes::boundary_mapped(
            old_enabled,
            new_enabled,
            20,
            &|c, s| flags(c, s, 0x003a_4a28),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ui_object_v08_boundary() {
        fakes::boundary_mapped(
            old_static,
            new_static,
            20,
            &|c, s| flags(c, s, 0x003a_4a68),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ui_object_set_visible_boundary() {
        fakes::boundary_mapped(
            old_visible,
            new_visible,
            20,
            &|c, s| flags(c, s, 0x003a_4a88),
            fakes::kernel_map,
            &[],
        );
    }

    fn color_source(seed: u32) -> u32 {
        [
            SOURCE,
            OBJECT + OBJECT_COLOR,
            OBJECT + OBJECT_COLOR + 4,
            OBJECT + OBJECT_COLOR - 4,
            SOURCE + 1,
        ][seed as usize % 5]
    }

    fn value_color(c: &mut Cpu) {
        let (object, source) = (abi::arg(c, 0), abi::arg(c, 1));
        let color = read_color(c, source);
        ui_object_set_color(c, object, color);
        abi::ret(c);
    }

    #[test]
    fn ui_object_set_color_boundary() {
        // Unaligned input, exact/self and forward/backward overlap; arbitrary
        // bits include NaNs, signed zero and denormals without host arithmetic.
        for new in [new_color as GuestFn, value_color] {
            fakes::boundary_mapped(
                old_color,
                new,
                30,
                &|c, seed| {
                    setup(c, seed, 0x003a_4af8);
                    c.g[A0 + 1][0] = wide(color_source(seed), seed + 1);
                },
                fakes::kernel_map,
                &[],
            );
        }
    }

    fn vector_color_setup(c: &mut Cpu, seed: u32, aliases: bool) {
        setup(c, seed, 0x003a_3398);
        let mode = seed % 8;
        let source = if aliases {
            color_source(seed) & !3
        } else {
            SOURCE
        };
        c.g[A0 + 1][0] = wide(source, seed + 1);
        let colors = match mode {
            0 => 0,
            5 => OBJECT + VECTOR_ATTRIBUTES,
            6 => OBJECT + OBJECT_COLOR,
            _ => COLORS,
        };
        c.bus.write32(OBJECT + VECTOR_COLORS, colors);
        c.bus.write32(
            OBJECT + VECTOR_ATTRIBUTES,
            (if mode == 1 { 0 } else { 3 }) << 17,
        );
        let values = [
            [0x3f00_0000, 0x3f80_0000, 0x3e80_0000, 0x0000_0000],
            [0xbf00_0000, 0x4000_0000, 0x8000_0000, 0x7f7f_ffff],
            [0x0000_0001, 0x7fc0_0001, 0xff80_0000, 0x3f7f_ffff],
        ][seed as usize % 3];
        for (i, value) in values.into_iter().enumerate() {
            c.bus.write32(source + i as u32 * 4, value);
        }
        if mode == 5 {
            // First output clears the live vertex count. Its second lane also
            // overwrites +0x78, but no later input is speculatively read.
            c.bus.write32(source, 0);
        }
    }

    fn value_vector_color(c: &mut Cpu) {
        let (object, source) = (abi::arg(c, 0), abi::arg(c, 1));
        let color = read_color(c, source);
        ui_vector_set_color(c, object, color);
        abi::ret(c);
    }

    #[test]
    fn ui_vector_set_color_boundary() {
        // No colour array, zero/multiple vertices, self/shifted input aliases,
        // destinations overlapping attributes, and PS2 multiply/truncate bits.
        fakes::boundary_mapped(
            old_vector_color,
            new_vector_color,
            48,
            &|c, seed| {
                vector_color_setup(c, seed, true);
            },
            fakes::kernel_map,
            &[],
        );
        fakes::boundary_mapped(
            old_vector_color,
            value_vector_color,
            24,
            &|c, seed| {
                vector_color_setup(c, seed, false);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ui_vector_ctor_boundary() {
        // Base callback changes the attributes; success and base unwind.
        fakes::boundary(old_vector_ctor, new_vector_ctor, 16, &|c, seed| {
            setup(c, seed, 0x003a_3280);
            if seed & 4 != 0 {
                c.bus.write32(UNWIND, 0);
            }
        });
    }

    fn vec_alias(seed: u32) -> u32 {
        [
            SOURCE,
            OBJECT + OBJECT_SIZE,
            OBJECT + OBJECT_SIZE + 4,
            OBJECT + OBJECT_SIZE - 4,
        ][seed as usize % 4]
    }

    fn value_get_vec(c: &mut Cpu) {
        let (object, out) = (abi::arg(c, 0), abi::arg(c, 1));
        let vector = ui_object_get_vec3_at60(c, object);
        write_vec3(c, out, vector);
        abi::ret(c);
    }

    fn value_set_vec(c: &mut Cpu) {
        let (object, source) = (abi::arg(c, 0), abi::arg(c, 1));
        let vector = read_vec3(c, source);
        ui_object_set_vec3_at60(c, object, vector);
        abi::ret(c);
    }

    #[test]
    fn ui_object_get_vec3_at60_boundary() {
        // All input lanes are read before any overlapping output store.
        for new in [new_get_vec as GuestFn, value_get_vec] {
            fakes::boundary_mapped(
                old_get_vec,
                new,
                24,
                &|c, seed| {
                    setup(c, seed, 0x003a_4c90);
                    c.g[A0 + 1][0] = wide(vec_alias(seed), seed + 1);
                },
                fakes::kernel_map,
                &[],
            );
        }
    }

    #[test]
    fn ui_object_set_vec3_at60_boundary() {
        for new in [new_set_vec as GuestFn, value_set_vec] {
            fakes::boundary_mapped(
                old_set_vec,
                new,
                24,
                &|c, seed| {
                    setup(c, seed, 0x003a_4cb0);
                    c.g[A0 + 1][0] = wide(vec_alias(seed), seed + 1);
                },
                fakes::kernel_map,
                &[],
            );
        }
    }

    #[test]
    fn ui_list_first_boundary() {
        // Empty sentinel, nonempty list and sign-extended node pointers.
        fakes::boundary_mapped(
            old_first,
            new_first,
            16,
            &|c, seed| {
                setup(c, seed, 0x0039_7840);
                c.bus.write32(OBJECT + NODE_NEXT, SCREEN_1);
                c.bus.write32(
                    SCREEN_1 + NODE_NEXT,
                    if seed & 1 == 0 { SCREEN_1 } else { SCREEN_2 },
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn update_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0039_e510);
        let mode = seed % 12;
        c.g[A0][0] = wide(STATE, seed);
        c.bus
            .write8(STATE + STATE_PAD_MASK, if mode == 4 { 0 } else { 0xff });
        c.bus
            .write32(SCREEN_1 + OBJECT_ATTRIBUTES, if mode == 8 { 0 } else { 1 });
        c.bus.write32(SCREEN_2 + OBJECT_ATTRIBUTES, 1);
        if mode == 7 {
            c.bus.write64(FIRST_RESULT, 0);
        }
        if mode == 9 {
            c.bus.write32(SCREEN_1 + NODE_NEXT, END);
        }
        if seed >= 24 {
            c.bus.write32(UNWIND, seed / 12 - 2);
        }
    }

    #[test]
    fn ui_state_update_boundary() {
        // Unbound pads, direct/any input, masked input, second pad, state
        // consumption, empty list, inactive screens, early/list-end consumption;
        // callbacks replace tables/links/mask/engine and unwind at each call.
        fakes::boundary(old_update, new_update, 144, &update_setup);
    }

    #[test]
    fn cov_state_overlay_init_boundary() {
        // Missing game, mode 0/1/2/3/negative/wide compare, missing result,
        // live engine reload after ForceOff, saved manager across hash, unwinds.
        fakes::boundary(old_overlay, new_overlay, 60, &|c, seed| {
            setup(c, seed, 0x0020_a380);
            c.g[A0][0] = wide(STATE, seed);
            c.g[GP][0] = (APP + 0x848 + 0x100) as u64;
            c.bus.write32(APP + 0x100, APP);
            c.bus
                .write32(APP + APP_GAME, if seed % 6 == 0 { 0 } else { GAME });
            c.bus.write32(GAME + GAME_TRANSITION, TRANSITION);
            let mode = [0, 0, 1, 2, 3, 0xffff_ffff][seed as usize % 6];
            c.bus.write32(TRANSITION + TRANSITION_MODE, mode);
            if seed & 1 == 0 {
                c.bus.write64(FIND_RESULT, 0);
            }
            if seed >= 12 {
                c.bus.write32(UNWIND, seed / 12 - 1);
            }
        });
    }

    #[test]
    fn ui_state_ctor_2_boundary() {
        // Full-width arguments/result, live ctor observation, post-call stores.
        fakes::boundary(old_state_ctor, new_state_ctor, 16, &|c, seed| {
            setup(c, seed, 0x0039_e318);
            c.g[A0][0] = wide(STATE, seed);
            if seed & 4 != 0 {
                c.bus.write32(UNWIND, 0);
            }
        });
    }

    #[test]
    fn c_ui_text_scroll_ctor_boundary() {
        // Base/list/nav mutation and each unwind point, signed/wide arguments.
        fakes::boundary(old_scroll_ctor, new_scroll_ctor, 24, &|c, seed| {
            setup(c, seed, 0x003a_1148);
            if seed >= 8 {
                c.bus.write32(UNWIND, seed / 8 - 1);
            }
        });
    }

    #[test]
    fn ui_object_ctor_boundary() {
        fakes::boundary_mapped(
            old_object_ctor,
            new_object_ctor,
            24,
            &|c, seed| {
                setup(c, seed, 0x0039_fb30);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ui_screen_find_object_boundary() {
        // Missing array, empty array, null entries, first/later match, miss;
        // noncanonical high hash words must not match a sign-extended lw.
        fakes::boundary_mapped(
            old_find_object,
            new_find_object,
            36,
            &|c, seed| {
                setup(c, seed, 0x0039_d860);
                let mode = seed % 6;
                c.g[A0][0] = wide(SCREEN_1, seed);
                c.g[A0 + 1][0] = if seed & 8 == 0 {
                    sx(0x8765_4321)
                } else {
                    0x1234_5678_8765_4321
                };
                c.bus.write32(
                    SCREEN_1 + SCREEN_OBJECT_ARRAY,
                    if mode == 0 { 0 } else { OBJECTS },
                );
                c.bus.write32(SCREEN_1 + SCREEN_OBJECT_DATA, OBJECT_DATA);
                c.bus.write32(OBJECT_DATA, if mode == 1 { 0 } else { 3 });
                c.bus.write32(OBJECTS, if mode == 2 { 0 } else { OBJECT });
                c.bus.write32(OBJECTS + 4, SCREEN_2);
                c.bus.write32(OBJECTS + 8, 0);
                c.bus.write32(
                    OBJECT + OBJECT_HASH,
                    if mode == 3 { 0x8765_4321 } else { 1 },
                );
                c.bus.write32(
                    SCREEN_2 + OBJECT_HASH,
                    if mode == 4 { 0x8765_4321 } else { 2 },
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ui_state_render_boundary() {
        // Empty list, hidden/visible roots, pre-render table/visibility edits,
        // sentinel mutations before the next visibility read, each unwind.
        fakes::boundary(old_render, new_render, 48, &|c, seed| {
            setup(c, seed, 0x0039_e6b8);
            c.g[A0][0] = wide(STATE, seed);
            if seed % 6 == 0 {
                c.bus.write64(FIRST_RESULT, 0);
            }
            if seed >= 12 {
                c.bus.write32(UNWIND, seed / 6 - 2);
            }
        });
    }

    #[test]
    fn ui_state_on_net_event_boundary() {
        fakes::boundary_mapped(
            old_net_event,
            new_net_event,
            8,
            &|c, seed| {
                setup(c, seed, 0x003a_5b40);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn value_setup(c: &mut Cpu, seed: u32) {
        crate::difftest::elf_image(c);
        setup(c, seed, GET_SIZE);
        arm_value_leaves();
        let family = seed % 4;
        let delta = [-20i16, 0, 4, 12][(seed / 4) as usize % 4];
        c.bus.write32(OBJECT + NODE_VTABLE, VALUE_TABLE);
        // These are copies of the real UIObject, UITextScroll, UIGroup and
        // UIVector slot families, with nonzero adjustment thunks exercised.
        let (get, set, color) = if family == 3 {
            (LEGACY_GET_SIZE, LEGACY_SET_SIZE, VECTOR_SET_COLOR)
        } else {
            (GET_SIZE, SET_SIZE, SET_COLOR)
        };
        table(c, VALUE_TABLE, GET_SIZE_SLOT, get, delta);
        table(c, VALUE_TABLE, SET_SIZE_SLOT, set, delta);
        table(c, VALUE_TABLE, SET_COLOR_SLOT, color, delta);
        // A callback changes the table before the next setter.
        table(
            c,
            VALUE_TABLE_2,
            SET_SIZE_SLOT,
            if seed & 4 == 0 {
                SET_SIZE
            } else {
                LEGACY_SET_SIZE
            },
            (VALUE_OBJECT_2 - OBJECT) as i16 + delta,
        );
        c.g[A0 + 1][0] = wide(SOURCE, seed + 1);
        let adjusted = OBJECT.wrapping_add(delta as u32);
        let adjusted_2 = VALUE_OBJECT_2.wrapping_add(delta as u32);
        for (object, points) in [(adjusted, BASE + 0x2600), (adjusted_2, BASE + 0x2800)] {
            c.bus.write32(
                object + VECTOR_ATTRIBUTES,
                if seed & 16 == 0 { 4 << 17 } else { 0 },
            );
            c.bus.write32(
                object + VECTOR_COLORS,
                if seed & 8 == 0 { 0 } else { COLORS },
            );
            c.bus.write32(object + VECTOR_POSITIONS, points);
            for (vertex, xyz) in [
                [2.0f32, 3.0, 7.0],
                [8.0, -1.0, 7.0],
                [-2.0, 9.0, 7.0],
                [4.0, 2.0, 7.0],
            ]
            .into_iter()
            .enumerate()
            {
                for (lane, value) in xyz.into_iter().enumerate() {
                    c.bus.write32(
                        points + vertex as u32 * 12 + lane as u32 * 4,
                        value.to_bits(),
                    );
                }
            }
        }
        let bits = [0x3fa0_0000, 0xc020_0000, 0x3f40_0000, 0x3f80_0000];
        let initial_bits = [0x7fc0_1234, 0x8000_0000, 0x3f12_3456];
        for (lane, value) in bits.into_iter().enumerate() {
            c.bus.write32(SOURCE + lane as u32 * 4, value);
            if lane < 3 {
                c.bus
                    .write32(adjusted + OBJECT_SIZE + lane as u32 * 4, value);
                c.bus
                    .write32(adjusted_2 + OBJECT_SIZE + lane as u32 * 4, value);
                c.bus.write32(
                    VALUE_INITIAL + lane as u32 * 4,
                    initial_bits[(lane + seed as usize) % 3],
                );
            }
        }
    }

    fn value_get_setup(c: &mut Cpu, seed: u32) {
        value_setup(c, seed);
        if seed & 4 == 0 {
            let delta = [-20i16, 0, 4, 12][(seed / 4) as usize % 4];
            c.bus
                .write32(OBJECT.wrapping_add(delta as u32) + VECTOR_POSITIONS, 0);
        }
    }

    fn legacy_value_setup(c: &mut Cpu, seed: u32) {
        value_setup(c, seed);
        c.bus.write32(LEGACY_BRIDGE_GATE, MAGIC);
        c.bus.write32(MODE, seed % 3);
        let delta = [-20i16, 0, 4, 12][(seed / 3) as usize % 4];
        table(c, VALUE_TABLE, GET_SIZE_SLOT, VECTOR_GET_SIZE, delta);
        table(c, VALUE_TABLE, SET_SIZE_SLOT, VECTOR_SET_SIZE, delta);
        if seed >= 12 {
            c.bus.write32(UNWIND, 0);
        }
    }

    fn internal_value_map(c: &mut Cpu, call: &[u64; 7]) -> Map {
        match call[0] as u32 {
            // Only these composed, real old leaves have become internal Rust
            // calls. Unknown legacy virtual calls keep their entire journal.
            GET_SIZE | SET_SIZE | VECTOR_GET_SIZE | VECTOR_SET_SIZE | SET_COLOR
            | VECTOR_SET_COLOR => Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    #[derive(Clone, Copy)]
    enum ValueOperation {
        Get,
        Set,
        Color,
        GetThenSet,
    }

    fn old_value_call(c: &mut Cpu, object: u64, slot: u32, buffer: u32) -> Flow {
        let table = c.lw(at(object, NODE_VTABLE)) as u32;
        let delta = c.lh(table.wrapping_add(slot));
        let target = c.lw(table.wrapping_add(slot + 4)) as u32;
        call(
            c,
            target,
            &[sx((object as u32).wrapping_add(delta as u32)), sx(buffer)],
        )?;
        Ok(())
    }

    fn old_value(c: &mut Cpu, operation: ValueOperation) {
        let object = abi::arg64(c, 0);
        let source = abi::arg(c, 1);
        let ra = c.g[RA][0];
        let old_sp = c.g[SP][0];
        let buffer = (old_sp as u32).wrapping_sub(0x20);
        c.g[SP][0] = sx(buffer);
        let outcome: Flow = (|| {
            match operation {
                ValueOperation::Get | ValueOperation::GetThenSet => {
                    let initial = read_vec3(c, VALUE_INITIAL);
                    write_vec3(c, buffer, initial);
                    old_value_call(c, object, GET_SIZE_SLOT, buffer)?;
                    if matches!(operation, ValueOperation::GetThenSet) {
                        virtual_call(c, STATE as u64, 0x70, &[])?;
                        old_value_call(c, object, SET_SIZE_SLOT, buffer)?;
                    }
                    let value = read_vec3(c, buffer);
                    write_vec3(c, VALUE_RESULT, value);
                }
                ValueOperation::Set => {
                    let value = read_vec3(c, source);
                    write_vec3(c, buffer, value);
                    old_value_call(c, object, SET_SIZE_SLOT, buffer)?;
                }
                ValueOperation::Color => {
                    let value = read_color(c, source);
                    write_color(c, buffer, value);
                    old_value_call(c, object, SET_COLOR_SLOT, buffer)?;
                }
            }
            Ok(())
        })();
        finish_value(c, outcome, ra, old_sp);
    }

    fn finish_value(c: &mut Cpu, outcome: Flow, ra: u64, old_sp: u64) {
        c.bus.write32(VALUE_STATUS, outcome.is_ok() as u32);
        if outcome.is_ok() {
            c.g[SP][0] = old_sp;
            c.g[RA][0] = ra;
            abi::ret(c);
        } else {
            assert_eq!(c.g[SP][0], sx(VALUE_UNWOUND_SP));
        }
    }

    fn old_get_virtual(c: &mut Cpu) {
        old_value(c, ValueOperation::Get);
    }

    fn old_set_virtual(c: &mut Cpu) {
        old_value(c, ValueOperation::Set);
    }

    fn old_color_virtual(c: &mut Cpu) {
        old_value(c, ValueOperation::Color);
    }

    fn old_get_then_set_virtual(c: &mut Cpu) {
        old_value(c, ValueOperation::GetThenSet);
    }

    fn new_get_virtual(c: &mut Cpu) {
        let object = abi::arg64(c, 0);
        let (ra, old_sp) = (c.g[RA][0], c.g[SP][0]);
        let initial = read_vec3(c, VALUE_INITIAL);
        let outcome = ui_object_get_vec3_virtual(c, object, initial).map(|value| {
            write_vec3(c, VALUE_RESULT, value);
        });
        finish_value(c, outcome, ra, old_sp);
    }

    fn new_set_virtual(c: &mut Cpu) {
        let object = abi::arg64(c, 0);
        let source = abi::arg(c, 1);
        let (ra, old_sp) = (c.g[RA][0], c.g[SP][0]);
        let value = read_vec3(c, source);
        let outcome = ui_object_set_vec3_virtual(c, object, value);
        finish_value(c, outcome, ra, old_sp);
    }

    fn new_color_virtual(c: &mut Cpu) {
        let object = abi::arg64(c, 0);
        let source = abi::arg(c, 1);
        let (ra, old_sp) = (c.g[RA][0], c.g[SP][0]);
        let value = read_color(c, source);
        let outcome = ui_object_set_color_virtual(c, object, value);
        finish_value(c, outcome, ra, old_sp);
    }

    fn new_get_then_set_virtual(c: &mut Cpu) {
        let object = abi::arg64(c, 0);
        let (ra, old_sp) = (c.g[RA][0], c.g[SP][0]);
        let outcome: Flow = (|| {
            let initial = read_vec3(c, VALUE_INITIAL);
            let value = ui_object_get_vec3_virtual(c, object, initial)?;
            virtual_call(c, STATE as u64, 0x70, &[])?;
            ui_object_set_vec3_virtual(c, object, value)?;
            write_vec3(c, VALUE_RESULT, value);
            Ok(())
        })();
        finish_value(c, outcome, ra, old_sp);
    }

    fn new_color_legacy_buffer(c: &mut Cpu) {
        let object = abi::arg64(c, 0);
        let source = abi::arg(c, 1);
        let (ra, old_sp) = (c.g[RA][0], c.g[SP][0]);
        let value = read_color(c, source);
        let (adjusted, target) = resolve_virtual(c, object, SET_COLOR_SLOT);
        let outcome = legacy_set_color(c, adjusted, target, value);
        finish_value(c, outcome, ra, old_sp);
    }

    fn new_get_legacy_buffer(c: &mut Cpu) {
        let object = abi::arg64(c, 0);
        let (ra, old_sp) = (c.g[RA][0], c.g[SP][0]);
        let initial = read_vec3(c, VALUE_INITIAL);
        let (adjusted, target) = resolve_virtual(c, object, GET_SIZE_SLOT);
        let outcome = legacy_get_vec3_bridge(c, adjusted, target, initial).map(|value| {
            write_vec3(c, VALUE_RESULT, value);
        });
        finish_value(c, outcome, ra, old_sp);
    }

    fn new_set_legacy_buffer(c: &mut Cpu) {
        let object = abi::arg64(c, 0);
        let source = abi::arg(c, 1);
        let (ra, old_sp) = (c.g[RA][0], c.g[SP][0]);
        let value = read_vec3(c, source);
        let (adjusted, target) = resolve_virtual(c, object, SET_SIZE_SLOT);
        let outcome = legacy_set_vec3(c, adjusted, target, value);
        finish_value(c, outcome, ra, old_sp);
    }

    #[test]
    fn ui_object_get_vec3_virtual_boundary() {
        // Compose real UIObject/UITextScroll/UIGroup/UIVector leaves: the
        // vector's null geometry preserves every initial bit; nonnull counts
        // 0/4 overwrite the result. No t0-t3/f14-f15 are interface inputs.
        fakes::boundary_mapped(
            old_get_virtual,
            new_get_virtual,
            32,
            &value_get_setup,
            internal_value_map,
            &[],
        );
        // Exercise the actual production generic fallback directly with the
        // real Vec3 family target, not a production test-only dispatch flag.
        // The gated legacy fake performs no write, a partial write or a full
        // write, and can unwind after those writes. Keep its external journal.
        fakes::boundary_mapped(
            old_get_virtual,
            new_get_legacy_buffer,
            24,
            &legacy_value_setup,
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ui_object_set_vec3_virtual_boundary() {
        fakes::boundary_mapped(
            old_set_virtual,
            new_set_virtual,
            32,
            &value_setup,
            internal_value_map,
            &[],
        );
        // A real UIState-family callback replaces the table and changes object
        // size between the getter and setter. The next setter resolves the new
        // target/adjustment, while its input remains the Rust-owned getter value.
        fakes::boundary_mapped(
            old_get_then_set_virtual,
            new_get_then_set_virtual,
            32,
            &value_setup,
            internal_value_map,
            &[],
        );
        fakes::boundary_mapped(
            old_set_virtual,
            new_set_legacy_buffer,
            24,
            &legacy_value_setup,
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ui_object_set_color_virtual_boundary() {
        // Both existing real slot-11 targets execute their actual old bodies;
        // counts 0/4, optional vertex arrays, signed deltas and exact float bits.
        fakes::boundary_mapped(
            old_color_virtual,
            new_color_virtual,
            32,
            &value_setup,
            internal_value_map,
            &[],
        );
        // No other colour implementation is in the inspected closure. Exercise
        // the generic 16-byte fallback adapter using those same real families;
        // these calls remain external and are NOT removed from either journal.
        fakes::boundary_mapped(
            old_color_virtual,
            new_color_legacy_buffer,
            16,
            &value_setup,
            fakes::kernel_map,
            &[],
        );
    }
}
