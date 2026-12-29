//! Small UI runtime boundaries. Text and geometry fields retain their legacy
//! layouts; converted strings, vector results and wrapping cursors are Rust values.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use crate::widget_support::UiVec3;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const TRANSITION_MODE: u32 = 0x10;
const TRANSITION_REGULAR_VIEW: u32 = 0x20;
const GRAPHICS_MANAGER: u32 = 0x004a_5b80;
const GRAPHICS_VTABLE: u32 = 0x10d8;
const GRAPHICS_RESTORE_SLOT: u32 = 0x148;
const SCREEN_ROOT: u32 = 0x40;
const OBJECT_VTABLE: u32 = 0x08;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_ENGINE: u32 = 0x5c;
const OBJECT_SCALE_X: u32 = 0x50;
const OBJECT_SIZE: u32 = 0x60;
const TEXT_FLAGS: u32 = 0x74;
const TEXT_LINES: u32 = 0xa8;
const TEXT_LINE_ARRAY: u32 = 0xac;
const TEXT_ID: u32 = 0xb0;
const TEXT_STRING: u32 = 0xb4;
const TEXT_CAPACITY: u32 = 0xb8;
const TEXT_LINE_CAPACITY: u32 = 0xba;
const ENGINE_CUSTOM: u32 = 0xd0;
const CUSTOM_OWNER: u32 = 0x10;
const OWNER_LOCALE: u32 = 0x10;
const LOCALE_VTABLE: u32 = 0x04;
const LOCALE_STRING_SLOT: u32 = 0x20;
const DIRTY_SLOT: u32 = 0x28;
const STYLE_SLOT: u32 = 0xc0;
const LINE_BREAK: u32 = 0x004a_47a8;
const VECTOR_FLAGS: u32 = 0x74;
const VECTOR_POINTS: u32 = 0x80;
const DEFAULT_VECTOR: u32 = 0x004f_f0d8;
const TEXT_LABEL: u32 = 0x0049_4088;
const LINES_LABEL: u32 = 0x0049_4098;
const SCROLL_LABEL: u32 = 0x0049_4078;
const GROUP_INPUT: u32 = 0x0039_8798;
const WRAPPED_STRING: u32 = 0x003a_0d00;
const FREE_TEXT: u32 = 0x003a_0b38;
const COUNT_LINES: u32 = 0x003a_0b90;
const ALLOCATE: u32 = 0x0031_7e30;
const FREE: u32 = 0x0031_7e98;
const WIDE_COPY: u32 = 0x003d_be20;
const SCROLL_FONT: u32 = 0x003a_12d0;
const ADD_LINE: u32 = 0x003a_1bf8;
const CHAR_WIDTH: u32 = 0x0039_2c60;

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

fn virtual_target(c: &mut Cpu, object: u64, vtable: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, vtable)) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

fn flag(c: &mut Cpu, object: u64, slot: u32) -> Flow {
    let (adjusted, target) = virtual_target(c, object, OBJECT_VTABLE, slot);
    call(c, target, &[adjusted, 1])?;
    Ok(())
}

fn force_off_at(c: &mut Cpu, object: u64, graphics_global: u32) -> Flow {
    if c.lw(field(object, TRANSITION_MODE)) != 0 {
        c.sw(field(object, TRANSITION_MODE), 0);
        let graphics = c.lw(graphics_global);
        let (adjusted, target) =
            virtual_target(c, graphics, GRAPHICS_VTABLE, GRAPHICS_RESTORE_SLOT);
        call(
            c,
            target,
            &[
                adjusted,
                sx(field(object, TRANSITION_REGULAR_VIEW)),
                graphics,
            ],
        )?;
    }
    Ok(())
}

pub fn cut_scene_transition_man_force_off(c: &mut Cpu, object: u64) -> Flow {
    force_off_at(c, object, GRAPHICS_MANAGER)
}

/// ASCII bytes above 0x7f are sign-extended, as in the original `char` conversion.
pub fn ui_ascii_to_wide_bytes(bytes: &[u8]) -> Vec<u16> {
    bytes
        .iter()
        .copied()
        .take_while(|&byte| byte != 0)
        .map(|byte| byte as i8 as i16 as u16)
        .collect()
}

pub fn ui_ascii_to_wide(c: &mut Cpu, mut destination: u32, mut source: u32) {
    loop {
        let byte = c.bus.read8(source);
        if byte == 0 {
            c.sh(destination, 0);
            return;
        }
        source = source.wrapping_add(1);
        c.sh(destination, byte as i8 as i16 as u16 as u64);
        destination = destination.wrapping_add(2);
    }
}

pub fn ui_screen_handle_input(c: &mut Cpu, screen: u64, input: u64) -> Result<u64, Unwound> {
    call(c, GROUP_INPUT, &[sx(field(screen, SCREEN_ROOT)), input])
}

fn refresh_text_at(c: &mut Cpu, object: u64, delimiter_address: u32) -> Flow {
    let id = c.lw(field(object, TEXT_ID));
    if id == 0 {
        return Ok(());
    }
    let engine = c.lw(field(object, OBJECT_ENGINE));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let owner = c.lw(field(custom, CUSTOM_OWNER));
    let locale = c.lw(field(owner, OWNER_LOCALE));
    if locale == 0 {
        return Ok(());
    }
    let (adjusted, target) = virtual_target(c, locale, LOCALE_VTABLE, LOCALE_STRING_SLOT);
    let string = call(c, target, &[adjusted, id, locale])?;
    if string != 0 {
        if c.lw(field(object, OBJECT_FLAGS)) & 0x80 != 0
            || c.lw(field(object, TEXT_FLAGS)) & 0x40 != 0
        {
            call(c, WRAPPED_STRING, &[object, string])?;
        } else {
            set_wide_internal(c, object, WideSource::Guest(string), delimiter_address)?;
        }
    }
    flag(c, object, DIRTY_SLOT)
}

pub fn ui_text_refresh_text(c: &mut Cpu, object: u64) -> Flow {
    refresh_text_at(c, object, LINE_BREAK)
}

pub fn ui_text_set_wide_string_ptr(c: &mut Cpu, object: u64, source: u64) -> Flow {
    c.sw(field(object, TEXT_ID), 0);
    ui_text_set_wide_string_internal_ptr(c, object, source)
}

/// Stops at the first NUL; a slice without a terminator is also accepted.
pub fn ui_text_set_wide_string(c: &mut Cpu, object: u64, source: &[u16]) -> Flow {
    c.sw(field(object, TEXT_ID), 0);
    ui_text_set_wide_string_internal(c, object, source)
}

#[derive(Clone, Copy)]
enum WideSource<'a> {
    Guest(u64),
    Value(&'a [u16]),
}

impl WideSource<'_> {
    fn length(self, c: &mut Cpu) -> u64 {
        match self {
            Self::Guest(pointer) => sx(ustr_len(c, pointer as u32)),
            Self::Value(value) => sx(u32::try_from(
                value.iter().position(|&x| x == 0).unwrap_or(value.len()),
            )
            .expect("UI string exceeds guest address space")),
        }
    }

    fn copy_to(self, c: &mut Cpu, destination: u64) -> Flow {
        match self {
            Self::Guest(source) => {
                call(c, WIDE_COPY, &[destination, source])?;
            }
            Self::Value(value) => {
                let mut offset = 0u32;
                for &code in value.iter().take_while(|&&code| code != 0) {
                    c.sh(field(destination, offset), u64::from(code));
                    offset = offset.wrapping_add(2);
                }
                c.sh(field(destination, offset), 0);
            }
        }
        Ok(())
    }
}

fn set_wide_internal(
    c: &mut Cpu,
    object: u64,
    source: WideSource<'_>,
    delimiter_address: u32,
) -> Flow {
    flag(c, object, DIRTY_SLOT)?;
    flag(c, object, STYLE_SLOT)?;
    call(c, FREE_TEXT, &[object])?;
    // Guest input is deliberately read only after both callbacks and deletion.
    let length = source.length(c);
    if (length as i64) >= 801 {
        return Ok(());
    }
    let capacity = (length as u32).wrapping_add(1);
    c.sh(field(object, TEXT_CAPACITY), u64::from(capacity));
    let text = call(
        c,
        ALLOCATE,
        &[sx(capacity.wrapping_mul(2)), TEXT_LABEL as u64, 0x100, 0],
    )?;
    c.sw(field(object, TEXT_STRING), text);
    source.copy_to(c, text)?;
    let lines = call(c, COUNT_LINES, &[object])?;
    c.sw(field(object, TEXT_LINES), lines);
    if (lines as i64) < 2 {
        return Ok(());
    }
    let array = call(
        c,
        ALLOCATE,
        &[
            sx((lines as u32).wrapping_mul(4)),
            LINES_LABEL as u64,
            0x100,
            0,
        ],
    )?;
    let text = c.lw(field(object, TEXT_STRING));
    let capacity = c.lhu(field(object, TEXT_LINES));
    c.sw(field(object, TEXT_LINE_ARRAY), array);
    c.sh(field(object, TEXT_LINE_CAPACITY), capacity);
    c.sw(array as u32, text);
    let mut text = text as u32;
    let mut entry = field(array, 4);
    loop {
        let code = c.lhu(text) as u16;
        if code == 0 {
            break;
        }
        let delimiter = c.lhu(delimiter_address) as u16;
        let next = c.lhu(text.wrapping_add(2)) as u16;
        if code == delimiter && next == code {
            c.sh(text, 0);
            text = text.wrapping_add(4);
        } else if code == 0x0d {
            c.sh(text, 0);
            text = text.wrapping_add(2);
        } else {
            text = text.wrapping_add(2);
            continue;
        }
        c.sw(entry, sx(text));
        entry = entry.wrapping_add(4);
    }
    Ok(())
}

pub fn ui_text_set_wide_string_internal_ptr(c: &mut Cpu, object: u64, source: u64) -> Flow {
    set_wide_internal(c, object, WideSource::Guest(source), LINE_BREAK)
}

pub fn ui_text_set_wide_string_internal(c: &mut Cpu, object: u64, source: &[u16]) -> Flow {
    set_wide_internal(c, object, WideSource::Value(source), LINE_BREAK)
}

fn char_width(c: &mut Cpu, font: u64, code: u16) -> Result<FpuF32, Unwound> {
    call(c, CHAR_WIDTH, &[font, u64::from(code)])?;
    Ok(FpuF32(c.f[0]))
}

fn line_pointer(buffer: u64, start: u64) -> u64 {
    sx(field(buffer, (start as u32).wrapping_mul(2)))
}

fn scroll_set_wide(c: &mut Cpu, object: u64, source: WideSource<'_>) -> Flow {
    flag(c, object, DIRTY_SLOT)?;
    let font = call(c, SCROLL_FONT, &[object])?;
    if font == 0 {
        return Ok(());
    }
    let length = source.length(c);
    // This allocation is a real guest AddLine input, not storage for native locals.
    let buffer = call(
        c,
        ALLOCATE,
        &[
            sx((length as u32).wrapping_add(1).wrapping_mul(2)),
            SCROLL_LABEL as u64,
            0x100,
            0,
        ],
    )?;
    source.copy_to(c, buffer)?;
    let (mut index, mut start, mut last_space) = (0u64, 0u64, u64::MAX);
    let mut width = FpuF32::ZERO;
    while (index as i64) < (length as i64) {
        let current = line_pointer(buffer, index) as u32;
        let code = c.lhu(current) as u16;
        if code == b'\\' as u16 && c.lhu(current.wrapping_add(2)) as u16 == code {
            c.sh(current, 0);
            index = sx((index as u32).wrapping_add(2));
            last_space = u64::MAX;
            call(c, ADD_LINE, &[object, line_pointer(buffer, start)])?;
            width = FpuF32::ZERO;
            start = index;
            continue;
        }
        let advance = char_width(c, font, code)?;
        let scale = FpuF32(c.lwu(field(object, OBJECT_SCALE_X)) as u32);
        let limit = FpuF32(c.lwu(field(object, OBJECT_SIZE)) as u32);
        let advance = advance * scale;
        // The width callback can change the very character being measured.
        let code = c.lhu(current) as u16;
        width = width + advance;
        if code == b' ' as u16 {
            last_space = index;
        }
        if limit.lt(width) {
            if (last_space as i64) <= -1 {
                last_space = sx((index as u32).wrapping_sub(1));
            }
            if (last_space as i64) > 0 {
                if (last_space as i64) < (start as i64) {
                    (c.hooks.fatal)(c, 0x003a_1d30, "UI scroll width cannot fit one character");
                    return Err(Unwound);
                }
                c.sh(line_pointer(buffer, last_space) as u32, 0);
                index = last_space;
                width = FpuF32::ZERO;
                call(c, ADD_LINE, &[object, line_pointer(buffer, start)])?;
                last_space = u64::MAX;
                start = sx((index as u32).wrapping_add(1));
            }
        }
        index = sx((index as u32).wrapping_add(1));
    }
    if start != index {
        call(c, ADD_LINE, &[object, line_pointer(buffer, start)])?;
    }
    if buffer != 0 {
        call(c, FREE, &[buffer])?;
    }
    Ok(())
}

pub fn text_scroll_set_wide_string_ptr(c: &mut Cpu, object: u64, source: u64) -> Flow {
    scroll_set_wide(c, object, WideSource::Guest(source))
}

pub fn text_scroll_set_wide_string(c: &mut Cpu, object: u64, source: &[u16]) -> Flow {
    scroll_set_wide(c, object, WideSource::Value(source))
}

fn read_vec3(c: &mut Cpu, source: u32) -> UiVec3 {
    // Packed vectors have a 12-byte stride, not an eight-byte alignment.
    let x = c.lwu(source) as u32;
    let y = c.lwu(source.wrapping_add(4)) as u32;
    let z = c.lwu(source.wrapping_add(8)) as u32;
    [f32::from_bits(x), f32::from_bits(y), f32::from_bits(z)]
}

fn write_vec3(c: &mut Cpu, destination: u32, value: UiVec3) {
    c.sw(destination, u64::from(value[0].to_bits()));
    c.sw(destination.wrapping_add(4), u64::from(value[1].to_bits()));
    c.sw(destination.wrapping_add(8), u64::from(value[2].to_bits()));
}

fn vector_size(
    c: &mut Cpu,
    object: u32,
    initialize: impl FnOnce(&mut Cpu, UiVec3),
) -> Option<UiVec3> {
    if c.lw(object.wrapping_add(VECTOR_POINTS)) == 0 {
        return None;
    }
    let default = read_vec3(c, DEFAULT_VECTOR);
    initialize(c, default);
    // Compatibility output can alias either of these fields.
    let count = (c.lw(object.wrapping_add(VECTOR_FLAGS)) as u32) >> 17;
    let (mut min_x, mut min_y) = (FpuF32(0x447a_0000), FpuF32(0x447a_0000));
    let (mut max_x, mut max_y) = (FpuF32(0xc47a_0000), FpuF32(0xc47a_0000));
    if count != 0 {
        let points = c.lw(object.wrapping_add(VECTOR_POINTS)) as u32;
        for index in 0..count {
            let point = points.wrapping_add(index * 12);
            let x = FpuF32(c.lwu(point) as u32);
            if x.lt(min_x) {
                min_x = x;
            }
            if max_x.lt(x) {
                max_x = x;
            }
            let y = FpuF32(c.lwu(point.wrapping_add(4)) as u32);
            if y.lt(min_y) {
                min_y = y;
            }
            if max_y.lt(y) {
                max_y = y;
            }
        }
    }
    Some([
        (max_x - min_x).to_f32(),
        (max_y - min_y).to_f32(),
        default[2],
    ])
}

/// A vector without geometry leaves the compatibility output untouched.
pub fn ui_vector_get_size(c: &mut Cpu, object: u32) -> Option<UiVec3> {
    vector_size(c, object, |_, _| {})
}

pub fn ui_vector_get_size_ptr(c: &mut Cpu, object: u32, destination: u32) {
    if let Some(size) = vector_size(c, object, |c, value| write_vec3(c, destination, value)) {
        c.sw(destination, u64::from(size[0].to_bits()));
        c.sw(destination.wrapping_add(4), u64::from(size[1].to_bits()));
    }
}

#[derive(Clone, Copy)]
enum VectorSource {
    Guest(u32),
    Value(UiVec3),
}

impl VectorSource {
    fn component(self, c: &mut Cpu, index: usize) -> FpuF32 {
        match self {
            Self::Guest(pointer) => FpuF32(c.lwu(pointer.wrapping_add(index as u32 * 4)) as u32),
            Self::Value(value) => FpuF32(value[index].to_bits()),
        }
    }

    fn read(self, c: &mut Cpu) -> UiVec3 {
        match self {
            Self::Guest(pointer) => read_vec3(c, pointer),
            Self::Value(value) => value,
        }
    }
}

fn vector_set_size(c: &mut Cpu, object: u32, source: VectorSource) {
    if (c.lw(object.wrapping_add(VECTOR_FLAGS)) as u32) >> 17 == 4 {
        for index in 1..4 {
            let points = c.lw(object.wrapping_add(VECTOR_POINTS)) as u32;
            let origin = read_vec3(c, points);
            write_vec3(c, points.wrapping_add(index * 12), origin);
        }
        for (offset, component) in [(0x0c, 0), (0x28, 1), (0x18, 0), (0x1c, 1)] {
            let points = c.lw(object.wrapping_add(VECTOR_POINTS)) as u32;
            let value = source.component(c, component);
            let previous = FpuF32(c.lwu(points.wrapping_add(offset)) as u32);
            c.sw(points.wrapping_add(offset), u64::from((previous + value).0));
        }
    }
    let value = source.read(c);
    write_vec3(c, object.wrapping_add(OBJECT_SIZE), value);
}

pub fn ui_vector_set_size(c: &mut Cpu, object: u32, size: UiVec3) {
    vector_set_size(c, object, VectorSource::Value(size));
}

pub fn ui_vector_set_size_ptr(c: &mut Cpu, object: u32, source: u32) {
    vector_set_size(c, object, VectorSource::Guest(source));
}

pub fn ustr_len(c: &mut Cpu, mut source: u32) -> u32 {
    let mut length = 0u32;
    while c.lhu(source) != 0 {
        source = source.wrapping_add(2);
        length = length.wrapping_add(1);
    }
    length
}

fn force_off_a(c: &mut Cpu) {
    let (object, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    let global = (c.g[GP][0] as u32).wrapping_add(0x2a90);
    if force_off_at(c, object, global).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ascii_to_wide_a(c: &mut Cpu) {
    let (destination, source) = (abi::arg(c, 0), abi::arg(c, 1));
    ui_ascii_to_wide(c, destination, source);
    abi::ret(c);
}

fn screen_input_a(c: &mut Cpu) {
    let (object, input, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = ui_screen_handle_input(c, object, input) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn refresh_text_a(c: &mut Cpu) {
    let (object, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    let delimiter = (c.g[GP][0] as u32).wrapping_add(0x16b8);
    if refresh_text_at(c, object, delimiter).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn wide_string_a(c: &mut Cpu) {
    let (object, source, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    let delimiter = (c.g[GP][0] as u32).wrapping_add(0x16b8);
    c.sw(field(object, TEXT_ID), 0);
    if set_wide_internal(c, object, WideSource::Guest(source), delimiter).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn wide_string_internal_a(c: &mut Cpu) {
    let (object, source, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    let delimiter = (c.g[GP][0] as u32).wrapping_add(0x16b8);
    if set_wide_internal(c, object, WideSource::Guest(source), delimiter).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn scroll_wide_string_a(c: &mut Cpu) {
    let (object, source, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if text_scroll_set_wide_string_ptr(c, object, source).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn vector_get_size_a(c: &mut Cpu) {
    let (object, destination) = (abi::arg(c, 0), abi::arg(c, 1));
    ui_vector_get_size_ptr(c, object, destination);
    abi::ret(c);
}

fn vector_set_size_a(c: &mut Cpu) {
    let (object, source) = (abi::arg(c, 0), abi::arg(c, 1));
    ui_vector_set_size_ptr(c, object, source);
    abi::ret(c);
}

fn wide_length_a(c: &mut Cpu) {
    let source = abi::arg(c, 0);
    let length = ustr_len(c, source);
    abi::set_ret(c, length);
    abi::ret(c);
}

/// cCutSceneTransitionMan_ForceOff called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_force_off_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ea820;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(force_off_a)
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
        let (object, ra) = (ssx3_ee_rt::cpu::sx(x0), c.g[RA][0]);
        let global = (c.g[GP][0] as u32).wrapping_add(0x2a90);
        if force_off_at(c, object, global).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_a820, force_off_a, "cCutSceneTransitionMan_ForceOff"),
    (0x0039_7ad8, ascii_to_wide_a, "UI_AsciiToWide"),
    (0x0039_d758, screen_input_a, "UIScreen_HandleInput"),
    (0x003a_0528, refresh_text_a, "UIText_RefreshText"),
    (0x003a_0e90, wide_string_a, "UIText_SetWideString"),
    (
        0x003a_0eb0,
        wide_string_internal_a,
        "UIText_SetWideStringInternal",
    ),
    (
        0x003a_1d30,
        scroll_wide_string_a,
        "cUITextScroll_SetWideString",
    ),
    (0x003a_3d70, vector_get_size_a, "UIVector_v20"),
    (0x003a_3e38, vector_set_size_a, "UIVector_v21"),
    (0x003d_bca0, wide_length_a, "UStr_Len"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use fakes::{Map, fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T3};

    const GATE: u32 = DATA + 0x3f074;
    const MAGIC: u32 = 0x6e12_0012;
    const BASE: u32 = DATA + 0xd0000;
    const RESULT: u32 = BASE;
    const COUNT: u32 = BASE + 0x20;
    const UNWIND_AT: u32 = BASE + 0x24;
    const MODE: u32 = BASE + 0x28;
    const FONT_RESULT: u32 = BASE + 0x30;
    const LOCALE_RESULT: u32 = BASE + 0x38;
    const LINE_RESULT: u32 = BASE + 0x40;
    const ALLOCATION_RESULT: u32 = BASE + 0x50;
    const WIDTH_RESULT: u32 = BASE + 0x58;
    const SELF: u32 = BASE + 0x1000;
    const GRAPHICS: u32 = BASE + 0x3000;
    const GRAPHICS_TABLE: u32 = BASE + 0x4800;
    const POINTS: u32 = BASE + 0x5000;
    const VECTOR_INPUT: u32 = BASE + 0x5200;
    const VECTOR_OUT: u32 = BASE + 0x5300;
    const TABLE: u32 = BASE + 0x7000;
    const TABLE2: u32 = BASE + 0x7100;
    const ENGINE: u32 = BASE + 0x7200;
    const CUSTOM: u32 = BASE + 0x7300;
    const OWNER: u32 = BASE + 0x7400;
    const LOCALE: u32 = BASE + 0x7500;
    const LOCALE_TABLE: u32 = BASE + 0x7600;
    const FONT: u32 = BASE + 0x7700;
    const INPUT: u32 = BASE + 0x8000;
    const BUFFER: u32 = BASE + 0x9000;
    const ALT_TEXT: u32 = BASE + 0xa000;
    const LINE_ARRAY: u32 = BASE + 0xb000;
    const JOURNAL: u32 = BASE + 0x10000;

    const MUTATE_CALLBACKS: u32 = 1;
    const MUTATE_ALLOCATION: u32 = 2;
    const MUTATE_WIDTH: u32 = 4;
    const OWNED_SOURCE: u32 = 8;
    const NULL_BUFFER: u32 = 16;
    const MUTATE_LINES: u32 = 32;
    const OVERSIZE_GLYPH: u32 = 64;

    const RESTORE: u32 = 0x0037_79e0;
    const DIRTY: u32 = 0x003a_4a08;
    const STYLE: u32 = 0x003a_5e88;
    const GET_STRING: u32 = 0x0019_5eb8;
    const INTERNAL: u32 = 0x003a_0eb0;
    const WIDE_LENGTH: u32 = 0x003d_bca0;
    const WIDE_NCOPY: u32 = 0x003d_be40;

    fn wide(low: u32, seed: u32) -> u64 {
        u64::from(low) | ([0, 0x1234_5678, u32::MAX][seed as usize % 3] as u64) << 32
    }

    fn write_wide(c: &mut Cpu, destination: u32, value: &[u16]) {
        for (i, &code) in value.iter().enumerate() {
            c.bus.write16(destination + i as u32 * 2, code);
        }
        c.bus.write16(destination + value.len() as u32 * 2, 0);
    }

    fn read_wide(c: &mut Cpu, source: u32) -> Vec<u16> {
        let mut result = Vec::new();
        for i in 0..1024 {
            let code = c.bus.read16(source.wrapping_add(i * 2));
            if code == 0 {
                return result;
            }
            result.push(code);
        }
        panic!("unterminated UI fixture");
    }

    fn hash_wide(c: &mut Cpu, source: u32) -> u64 {
        read_wide(c, source)
            .into_iter()
            .fold(0x1234u64, |hash, code| {
                hash.rotate_left(7) ^ u64::from(code)
            })
    }

    // Record the declared integer interfaces, including high words and zeros,
    // independently of same_call. No fixture supplies extra integer/float lanes;
    // this journal does not assert their continuation liveness.
    fn record(c: &mut Cpu, target: u32, arguments: usize) -> ([u64; 8], u32) {
        let args = std::array::from_fn(|i| c.g[A0 + i][0]);
        let n = c.bus.read32(COUNT);
        assert!(n < 128, "unbounded UI fixture");
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x90;
        c.bus.write32(at, target);
        for (i, &arg) in args.iter().take(arguments).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, arg);
        }
        for (i, offset) in [
            OBJECT_FLAGS,
            TEXT_FLAGS,
            TEXT_ID,
            TEXT_STRING,
            TEXT_CAPACITY,
            TEXT_LINES,
            TEXT_LINE_ARRAY,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(SELF + offset);
            c.bus.write32(at + 0x50 + i as u32 * 4, value);
        }
        (args, at)
    }

    fn finish(c: &mut Cpu, target: u32, result: Option<u64>) {
        let n = c.bus.read32(COUNT) - 1;
        fakes::fake_call(c, target);
        if let Some(result) = result {
            c.g[V0][0] = result;
        }
        for register in A0..=T3 {
            c.g[register][0] = fakes::mix(u64::from(target) ^ u64::from(n) << 32 ^ register as u64);
        }
        for register in 12..16 {
            c.f[register] = 0x3f00_0000 ^ target ^ register as u32;
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    macro_rules! fake {
        ($name:ident, $generated:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                ($body)(c);
            }
        };
    }

    fake!(
        restore,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, RESTORE, 3);
            let mode = c.bus.read32(SELF + TRANSITION_MODE);
            c.bus.write32(RESULT, mode);
            finish(c, RESTORE, None);
        }
    );

    fake!(
        group_input,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, GROUP_INPUT, 2);
            finish(c, GROUP_INPUT, Some(0x1234_5678_89ab_cdef));
        }
    );

    fake!(
        dirty,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, DIRTY, 2);
            if c.bus.read32(MODE) & MUTATE_CALLBACKS != 0 {
                c.bus.write32(SELF + OBJECT_VTABLE, TABLE2);
                c.bus.write16(INPUT, b'D' as u16);
            }
            finish(c, DIRTY, None);
        }
    );

    fake!(
        style,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, STYLE, 2);
            if c.bus.read32(MODE) & MUTATE_CALLBACKS != 0 {
                c.bus.write16(INPUT + 2, b'S' as u16);
            }
            finish(c, STYLE, None);
        }
    );

    fake!(
        get_string,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, GET_STRING, 2);
            if c.bus.read32(MODE) & MUTATE_CALLBACKS != 0 {
                c.bus.write32(SELF + OBJECT_VTABLE, TABLE2);
                c.bus.write32(SELF + OBJECT_FLAGS, 0x80);
            }
            let result = c.bus.read64(LOCALE_RESULT);
            finish(c, GET_STRING, Some(result));
        }
    );

    fake!(
        wrapped,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (args, at) = record(c, WRAPPED_STRING, 2);
            let hash = hash_wide(c, args[1] as u32);
            c.bus.write64(at + 0x78, hash);
            c.bus.write32(SELF + OBJECT_VTABLE, TABLE2);
            finish(c, WRAPPED_STRING, None);
        }
    );

    fake!(
        free_text,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, FREE_TEXT, 1);
            for offset in [TEXT_STRING, TEXT_LINE_ARRAY] {
                c.bus.write32(SELF + offset, 0);
            }
            for offset in [TEXT_CAPACITY, TEXT_LINE_CAPACITY] {
                c.bus.write16(SELF + offset, 0);
            }
            if c.bus.read32(MODE) & MUTATE_CALLBACKS != 0 {
                c.bus.write16(INPUT + 4, b'F' as u16);
            }
            finish(c, FREE_TEXT, None);
        }
    );

    fake!(
        allocate,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (args, _) = record(c, ALLOCATE, 4);
            let lines = args[1] as u32 == LINES_LABEL;
            let result = if lines {
                if c.bus.read32(MODE) & MUTATE_LINES != 0 {
                    c.bus.write32(SELF + TEXT_STRING, ALT_TEXT);
                    c.bus.write32(SELF + TEXT_LINES, 0x1_0003);
                }
                wide(LINE_ARRAY, 1)
            } else {
                if c.bus.read32(MODE) & MUTATE_ALLOCATION != 0 {
                    c.bus.write16(INPUT, b'X' as u16);
                }
                if c.bus.read32(MODE) & NULL_BUFFER != 0 {
                    0
                } else {
                    c.bus.read64(ALLOCATION_RESULT)
                }
            };
            finish(c, ALLOCATE, Some(result));
        }
    );

    fake!(
        copy_wide,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            if c.bus.read32(MODE) & OWNED_SOURCE != 0 {
                // An eliminated internal copy executes the actual old producer.
                return ssx3_game_base::difftest::fakes::deleted_body(c);
            }
            let (args, at) = record(c, WIDE_COPY, 2);
            let hash = hash_wide(c, args[1] as u32);
            c.bus.write64(at + 0x78, hash);
            let (mut destination, mut source) = (args[0] as u32, args[1] as u32);
            for _ in 0..1024 {
                let code = c.bus.read16(source);
                c.bus.write16(destination, code);
                if code == 0 {
                    break;
                }
                source = source.wrapping_add(2);
                destination = destination.wrapping_add(2);
            }
            finish(c, WIDE_COPY, Some(args[0]));
        }
    );

    fake!(
        count_lines,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (_, at) = record(c, COUNT_LINES, 1);
            let text = c.bus.read32(SELF + TEXT_STRING);
            let hash = hash_wide(c, text);
            c.bus.write64(at + 0x78, hash);
            let result = c.bus.read64(LINE_RESULT);
            finish(c, COUNT_LINES, Some(result));
        }
    );

    fake!(
        font,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SCROLL_FONT, 1);
            if c.bus.read32(MODE) & MUTATE_CALLBACKS != 0 {
                c.bus.write16(INPUT + 2, b'G' as u16);
            }
            let result = c.bus.read64(FONT_RESULT);
            finish(c, SCROLL_FONT, Some(result));
        }
    );

    fake!(
        width,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (args, _) = record(c, CHAR_WIDTH, 2);
            if c.bus.read32(MODE) & MUTATE_WIDTH != 0 {
                c.bus.write32(SELF + OBJECT_SCALE_X, 1.5f32.to_bits());
                c.bus.write32(SELF + OBJECT_SIZE, 2.0f32.to_bits());
                if args[1] == b'B' as u64 {
                    c.bus.write16(BUFFER + 2, b' ' as u16);
                }
            }
            let result = if c.bus.read32(MODE) & OVERSIZE_GLYPH != 0 {
                if args[1] == b'C' as u64 {
                    3.0f32.to_bits()
                } else {
                    1.0f32.to_bits()
                }
            } else {
                c.bus.read32(WIDTH_RESULT)
            };
            finish(c, CHAR_WIDTH, None);
            c.f[0] = result;
        }
    );

    fake!(
        add_line,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let (args, at) = record(c, ADD_LINE, 2);
            let hash = hash_wide(c, args[1] as u32);
            c.bus.write64(at + 0x78, hash);
            let length = ustr_len(c, args[1] as u32);
            c.bus.write32(at + 0x80, length);
            finish(c, ADD_LINE, None);
        }
    );

    fake!(
        free,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, FREE, 1);
            finish(c, FREE, None);
        }
    );

    fake!(
        real_length,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    fake!(
        real_internal,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    fake!(
        real_ncopy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    fn slot(c: &mut Cpu, table: u32, offset: u32, target: u32, delta: i16) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write32(table + offset + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        macro_rules! install {
            ($slot:path, $fake:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!($slot)),
                    $fake,
                    prev_cell($fake),
                );
            };
        }
        install!(ee::s12::OVERRIDE_003779E0, restore);
        install!(ee::s13::OVERRIDE_00398798, group_input);
        install!(ee::s13::OVERRIDE_003A4A08, dirty);
        install!(ee::s13::OVERRIDE_003A5E88, style);
        install!(ee::s02::OVERRIDE_00195EB8, get_string);
        install!(ee::s13::OVERRIDE_003A0D00, wrapped);
        install!(ee::s13::OVERRIDE_003A0B38, free_text);
        install!(ee::s10::OVERRIDE_00317E30, allocate);
        install!(ee::s14::OVERRIDE_003DBE20, copy_wide);
        install!(ee::s13::OVERRIDE_003A0B90, count_lines);
        install!(ee::s13::OVERRIDE_003A12D0, font);
        install!(ee::s13::OVERRIDE_00392C60, width);
        install!(ee::s13::OVERRIDE_003A1BF8, add_line);
        install!(ee::s10::OVERRIDE_00317E98, free);
        install!(ee::s14::OVERRIDE_003DBCA0, real_length);
        install!(ee::s13::OVERRIDE_003A0EB0, real_internal);
        install!(ee::s14::OVERRIDE_003DBE40, real_ncopy);
        for offset in (0..0x18000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write64(FONT_RESULT, wide(FONT, seed));
        c.bus.write64(LOCALE_RESULT, wide(INPUT, seed + 1));
        c.bus.write64(LINE_RESULT, 3);
        c.bus.write64(ALLOCATION_RESULT, wide(BUFFER, seed + 2));
        c.bus.write32(WIDTH_RESULT, 1.25f32.to_bits());
        c.bus.write32(SELF + OBJECT_VTABLE, TABLE);
        for (table, delta) in [(TABLE, 4), (TABLE2, -8)] {
            slot(c, table, DIRTY_SLOT, DIRTY, delta);
            slot(c, table, STYLE_SLOT, STYLE, delta);
        }
        c.bus.write32(SELF + OBJECT_ENGINE, ENGINE);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + CUSTOM_OWNER, OWNER);
        c.bus.write32(OWNER + OWNER_LOCALE, LOCALE);
        c.bus.write32(LOCALE + LOCALE_VTABLE, LOCALE_TABLE);
        slot(c, LOCALE_TABLE, LOCALE_STRING_SLOT, GET_STRING, -12);
        c.bus.write32(SELF + OBJECT_SCALE_X, 1.0f32.to_bits());
        c.bus.write32(SELF + OBJECT_SIZE, 8.0f32.to_bits());
        c.bus.write32(SELF + TEXT_ID, 0x8123_4567);
        c.bus.write32(SELF + TEXT_STRING, ALT_TEXT);
        c.bus.write32(SELF + TEXT_LINE_ARRAY, LINE_ARRAY);
        c.bus.write16(SELF + TEXT_CAPACITY, 17);
        c.bus.write16(SELF + TEXT_LINE_CAPACITY, 3);
        c.bus.write16(LINE_BREAK, b'\\' as u16);
        let gp = c.g[GP][0] as u32;
        c.bus.write16(gp.wrapping_add(0x16b8), b'\\' as u16);
        c.bus.write32(gp.wrapping_add(0x2a90), GRAPHICS);
        c.bus.write32(GRAPHICS + GRAPHICS_VTABLE, GRAPHICS_TABLE);
        slot(c, GRAPHICS_TABLE, GRAPHICS_RESTORE_SLOT, RESTORE, -16);
        write_wide(c, INPUT, &[65, 66, 92, 92, 67, 13, 68]);
        write_wide(c, ALT_TEXT, &[88, 13, 89]);
        c.g[A0][0] = wide(SELF, seed);
        c.g[A1][0] = wide(INPUT, seed + 1);
        c.g[A2][0] = wide(0x8765_4321, seed + 2);
        c.g[A3][0] = wide(0x8123_4567, seed);
        c.pc = entry;
    }

    fn map_internal(c: &mut Cpu, record: &[u64; 7]) -> Map {
        match record[0] as u32 {
            WIDE_LENGTH | INTERNAL => Map::Drop(0),
            WIDE_COPY | WIDE_NCOPY if c.bus.read32(MODE) & OWNED_SOURCE != 0 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    fn store_result(c: &mut Cpu) {
        if c.pc == difftest::RA {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! oracle {
        ($new:ident, $adapter:ident, $result:expr) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                if $result {
                    store_result(c);
                }
            }
        };
    }

    oracle!(new_force, force_off_a, false);
    oracle!(new_ascii, ascii_to_wide_a, false);
    oracle!(new_input, screen_input_a, true);
    oracle!(new_refresh, refresh_text_a, false);
    oracle!(new_wide, wide_string_a, false);
    oracle!(new_internal, wide_string_internal_a, false);
    oracle!(new_scroll, scroll_wide_string_a, false);
    oracle!(new_get_size, vector_get_size_a, false);
    oracle!(new_set_size, vector_set_size_a, false);
    oracle!(new_length, wide_length_a, true);

    #[test]
    fn cut_scene_transition_man_force_off_boundary() {
        // Off/active, nonzero signed modes, adjusted virtual this, and unwind.
        fakes::boundary(new_force, 24, &|c, seed| {
            setup(c, seed, 0x002e_a820);
            c.bus
                .write32(SELF + TRANSITION_MODE, [0, 1, u32::MAX][seed as usize % 3]);
            if seed % 5 == 0 {
                let global = BASE + 0x2000;
                c.g[GP][0] = sx(global.wrapping_sub(0x2a90));
                c.bus.write32(global, GRAPHICS);
            }
            if seed % 4 == 0 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    fn owned_ascii(c: &mut Cpu) {
        let (destination, source) = (abi::arg(c, 0), abi::arg(c, 1));
        let mut bytes = Vec::new();
        for i in 0..256 {
            let byte = c.bus.read8(source + i);
            bytes.push(byte);
            if byte == 0 {
                break;
            }
        }
        let value = ui_ascii_to_wide_bytes(&bytes);
        write_wide(c, destination, &value);
        abi::ret(c);
    }

    #[test]
    fn ui_ascii_to_wide_boundary() {
        // Empty/all signed bytes; pointer overlap writes the future input byte.
        fakes::boundary_mapped(
            new_ascii,
            32,
            &|c, seed| {
                setup(c, seed, 0x0039_7ad8);
                let source = INPUT;
                let destination = if seed % 4 == 0 { source } else { BUFFER };
                for i in 0..32 {
                    c.bus.write8(source + i, ((i + seed) % 255 + 1) as u8);
                }
                c.bus.write8(source + seed % 32, 0);
                c.g[A0][0] = wide(destination, seed);
                c.g[A1][0] = wide(source, seed + 1);
            },
            map_internal,
            &[],
        );
        fakes::boundary_mapped(
            owned_ascii,
            32,
            &|c, seed| {
                setup(c, seed, 0x0039_7ad8);
                for (i, byte) in [0x7f, 0x80, 0xff, 0x41, 0, 0x42].into_iter().enumerate() {
                    c.bus.write8(INPUT + i as u32, byte);
                }
                c.g[A0][0] = u64::from(BUFFER);
                c.g[A1][0] = u64::from(INPUT);
            },
            map_internal,
            &[],
        );
    }

    #[test]
    fn ui_screen_handle_input_boundary() {
        // Noncanonical high input/result words and a callee that clobbers all
        // volatile arguments; preserve its complete answer, including unwind.
        fakes::boundary(new_input, 24, &|c, seed| {
            setup(c, seed, 0x0039_d758);
            if seed % 3 == 0 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    #[test]
    fn ui_text_refresh_text_boundary() {
        // No id/locale/string, both wrapping flags, unwrapped text, callback
        // mutations of the live flags/vtable, and all external-call unwinds.
        fakes::boundary_mapped(
            new_refresh,
            96,
            &|c, seed| {
                setup(c, seed, 0x003a_0528);
                match seed % 8 {
                    0 => c.bus.write32(SELF + TEXT_ID, 0),
                    1 => c.bus.write32(OWNER + OWNER_LOCALE, 0),
                    2 => c.bus.write64(LOCALE_RESULT, 0),
                    3 => c.bus.write32(SELF + OBJECT_FLAGS, 0x80),
                    4 => c.bus.write32(SELF + TEXT_FLAGS, 0x40),
                    5 => c.bus.write32(MODE, MUTATE_CALLBACKS),
                    _ => {}
                }
                if seed >= 48 {
                    c.bus.write32(UNWIND_AT, (seed - 48) % 10);
                }
            },
            map_internal,
            &[],
        );
    }

    fn text_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        match seed % 9 {
            0 => write_wide(c, INPUT, &[]),
            1 => {
                c.bus.write64(LINE_RESULT, 1);
                write_wide(c, INPUT, &[65, 92, 66]);
            }
            2 => write_wide(c, INPUT, &[65, 92, 92, 66, 13, 67]),
            3 => {
                write_wide(c, INPUT, &vec![65; 800]);
                c.bus.write64(LINE_RESULT, 1);
            }
            4 => {
                write_wide(c, INPUT, &vec![65; 801]);
                c.bus.write64(LINE_RESULT, 1);
            }
            5 => c.bus.write32(MODE, MUTATE_CALLBACKS | MUTATE_ALLOCATION),
            6 => c.bus.write32(MODE, MUTATE_LINES),
            7 => {
                // Wrapper's id reset and deletion both alias this input.
                c.g[A1][0] = wide(SELF + TEXT_ID, seed + 1);
                c.bus.write32(SELF + TEXT_STRING, 0);
            }
            _ => {
                // CountLines compares the whole signed answer, not its low word.
                c.bus.write64(LINE_RESULT, 0xffff_ffff_0000_0003);
            }
        }
        if seed % 18 == 2 {
            let delimiter = BASE + 0x6000;
            c.g[GP][0] = sx(delimiter.wrapping_sub(0x16b8));
            c.bus.write16(delimiter, b'@' as u16);
            write_wide(c, INPUT, &[65, 64, 64, 66, 13, 67]);
        } else if seed % 18 == 17 {
            c.bus.write64(LINE_RESULT, 0x1234_5678_0000_0001);
        }
        if seed >= 54 {
            c.bus.write32(UNWIND_AT, (seed - 54) % 8);
        }
    }

    fn owned_text(c: &mut Cpu, clear_id: bool) {
        let object = abi::arg64(c, 0);
        let source = abi::arg(c, 1);
        let mut value = read_wide(c, source);
        if object >> 32 == 0 {
            value.extend_from_slice(&[0, 0xffff]);
        }
        let ra = c.g[RA][0];
        let result = if clear_id {
            ui_text_set_wide_string(c, object, &value)
        } else {
            ui_text_set_wide_string_internal(c, object, &value)
        };
        if result.is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    fn owned_wide(c: &mut Cpu) {
        owned_text(c, true);
    }

    fn owned_internal(c: &mut Cpu) {
        owned_text(c, false);
    }

    fn owned_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.bus.write32(MODE, OWNED_SOURCE);
        if seed % 3 == 0 {
            write_wide(c, INPUT, &[]);
        } else if seed % 3 == 1 {
            write_wide(c, INPUT, &[65, 13, 66, 92, 92, 67]);
        }
        if seed >= 12 {
            c.bus.write32(UNWIND_AT, seed % 8);
        }
    }

    #[test]
    fn ui_text_set_wide_string_boundary() {
        // Compose the actual private setter and length, not fake answers.
        fakes::boundary_mapped(
            new_wide,
            108,
            &|c, seed| {
                text_setup(c, seed, 0x003a_0e90);
            },
            map_internal,
            &[],
        );
        fakes::boundary_mapped(
            owned_wide,
            24,
            &|c, seed| {
                owned_setup(c, seed, 0x003a_0e90);
            },
            map_internal,
            &[],
        );
    }

    #[test]
    fn ui_text_set_wide_string_internal_boundary() {
        // Empty/800/801 length, one/multiple/signed-wide line counts, both line
        // separators, live allocator mutations, pointer aliasing and unwinds.
        fakes::boundary_mapped(
            new_internal,
            108,
            &|c, seed| {
                text_setup(c, seed, 0x003a_0eb0);
            },
            map_internal,
            &[],
        );
        fakes::boundary_mapped(
            owned_internal,
            24,
            &|c, seed| {
                owned_setup(c, seed, 0x003a_0eb0);
            },
            map_internal,
            &[],
        );
    }

    fn scroll_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x003a_1d30);
        match seed % 10 {
            0 => c.bus.write64(FONT_RESULT, 0),
            1 => write_wide(c, INPUT, &[]),
            2 => write_wide(c, INPUT, &[65, 66, 67]),
            3 => write_wide(c, INPUT, &[65, 92, 92]),
            4 => write_wide(c, INPUT, &[65, 92, 66]),
            5 => {
                write_wide(c, INPUT, &[65, 32, 66, 67, 32, 68]);
                c.bus.write32(SELF + OBJECT_SIZE, 2.0f32.to_bits());
            }
            6 => {
                write_wide(c, INPUT, &[65, 66, 67, 68, 69]);
                c.bus.write32(SELF + OBJECT_SIZE, 2.0f32.to_bits());
            }
            7 => c.bus.write32(MODE, MUTATE_CALLBACKS | MUTATE_ALLOCATION),
            8 => c.bus.write32(MODE, MUTATE_WIDTH),
            _ => {
                write_wide(c, INPUT, &[]);
                c.bus.write32(MODE, NULL_BUFFER);
            }
        }
        if seed >= 50 {
            c.bus.write32(UNWIND_AT, seed / 10 - 5);
        }
    }

    fn owned_scroll(c: &mut Cpu) {
        let (object, source, ra) = (abi::arg64(c, 0), abi::arg(c, 1), c.g[RA][0]);
        let mut value = read_wide(c, source);
        if object >> 32 == 0 {
            value.extend_from_slice(&[0, 0xffff]);
        }
        if text_scroll_set_wide_string(c, object, &value).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    #[test]
    fn text_scroll_set_wide_string_boundary() {
        // Missing font/empty/null allocation, explicit breaks and trailing break,
        // whitespace and no-whitespace wrapping (including last<=0), callback
        // changes to input/scaling/characters, final line/free and call unwinds.
        fakes::boundary_mapped(new_scroll, 160, &scroll_setup, map_internal, &[]);
        fakes::boundary_mapped(
            owned_scroll,
            24,
            &|c, seed| {
                owned_setup(c, seed, 0x003a_1d30);
                c.bus.write32(SELF + OBJECT_SIZE, 2.0f32.to_bits());
            },
            map_internal,
            &[],
        );
        // Two small glyphs fit; the next glyph alone exceeds the line width.
        // The old body then repeatedly rewinds before that glyph.
        let mut c = difftest::fresh();
        setup(&mut c, 0, 0x003a_1d30);
        c.bus.write32(MODE, OVERSIZE_GLYPH);
        c.bus.write32(SELF + OBJECT_SIZE, 2.0f32.to_bits());
        write_wide(&mut c, INPUT, &[65, 66, 67, 68]);
        c.hooks.fatal = |c, entry, message| {
            assert_eq!(message, "UI scroll width cannot fit one character");
            c.bus.write32(RESULT, entry);
        };
        assert!(text_scroll_set_wide_string_ptr(&mut c, SELF as u64, INPUT as u64).is_err());
        assert_eq!(c.bus.read32(RESULT), 0x003a_1d30);
    }

    fn geometry(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.bus.write32(SELF + VECTOR_POINTS, POINTS);
        c.bus
            .write32(SELF + VECTOR_FLAGS, ((seed % 6) << 17) | 0x1234);
        for index in 0..6 {
            let x = [-1500.0, -3.0, 4.0, 1500.0, -0.0, 0.0][index as usize];
            let y = [1500.0, 7.0, -9.0, -1500.0, 0.0, -0.0][index as usize];
            write_vec3(c, POINTS + index * 12, [x, y, f32::from_bits(0x1234_5678)]);
        }
        write_vec3(c, VECTOR_INPUT, [1.25, -2.5, 0.75]);
        write_vec3(c, VECTOR_OUT, [17.0, 18.0, 19.0]);
        c.g[A1][0] = wide(VECTOR_OUT, seed + 1);
    }

    fn value_get_size(c: &mut Cpu) {
        let object = abi::arg(c, 0);
        let destination = abi::arg(c, 1);
        if let Some(value) = ui_vector_get_size(c, object) {
            write_vec3(c, destination, value);
        }
        abi::ret(c);
    }

    #[test]
    fn ui_vector_get_size_boundary() {
        // Missing/empty geometry, either extrema branch, beyond sentinel bounds,
        // signed zeros, and output overlapping points/count/pointer fields.
        fakes::boundary_mapped(
            new_get_size,
            60,
            &|c, seed| {
                geometry(c, seed, 0x003a_3d70);
                match seed % 5 {
                    0 => c.bus.write32(SELF + VECTOR_POINTS, 0),
                    1 => c.g[A1][0] = wide(POINTS, seed),
                    2 => c.g[A1][0] = wide(SELF + VECTOR_FLAGS, seed),
                    3 => {
                        // The initial default zeroes the count before clearing the pointer.
                        c.g[A1][0] = wide(SELF + VECTOR_FLAGS + 4, seed);
                        c.bus.write32(SELF + VECTOR_FLAGS, 0);
                    }
                    _ => {}
                }
            },
            map_internal,
            &[],
        );
        fakes::boundary_mapped(
            value_get_size,
            24,
            &|c, seed| {
                geometry(c, seed, 0x003a_3d70);
                let destination = VECTOR_OUT + (seed % 2) * 4;
                write_vec3(c, destination, [17.0, 18.0, 19.0]);
                c.g[A1][0] = wide(destination, seed + 1);
                if seed % 7 == 0 {
                    c.bus.write32(SELF + VECTOR_POINTS, 0);
                }
            },
            map_internal,
            &[],
        );
    }

    fn value_set_size(c: &mut Cpu) {
        let object = abi::arg(c, 0);
        let source = abi::arg(c, 1);
        let size = read_vec3(c, source);
        ui_vector_set_size(c, object, size);
        abi::ret(c);
    }

    #[test]
    fn ui_vector_set_size_boundary() {
        // Four-vertex path and other counts, source overwritten by origin copies,
        // source changed by x/y additions, and final object/source overlap.
        fakes::boundary_mapped(
            new_set_size,
            48,
            &|c, seed| {
                geometry(c, seed, 0x003a_3e38);
                let source = [
                    VECTOR_INPUT,
                    POINTS,
                    POINTS + 12,
                    POINTS + 0x18,
                    SELF + OBJECT_SIZE,
                    SELF + OBJECT_SIZE - 4,
                ][seed as usize % 6];
                c.g[A1][0] = wide(source, seed);
                if seed % 2 == 0 {
                    c.bus.write32(SELF + VECTOR_FLAGS, 4 << 17);
                }
            },
            map_internal,
            &[],
        );
        fakes::boundary_mapped(
            value_set_size,
            24,
            &|c, seed| {
                geometry(c, seed, 0x003a_3e38);
                let source = VECTOR_INPUT + (seed % 2) * 4;
                write_vec3(c, source, [1.25, -2.5, 0.75]);
                c.g[A1][0] = wide(source, seed);
                if seed % 2 == 0 {
                    c.bus.write32(SELF + VECTOR_FLAGS, 4 << 17);
                }
            },
            map_internal,
            &[],
        );
    }

    #[test]
    fn ustr_len_boundary() {
        // Empty/nonempty, high-bit UTF-16 units and noncanonical input high words.
        fakes::boundary_mapped(
            new_length,
            32,
            &|c, seed| {
                setup(c, seed, 0x003d_bca0);
                let value: Vec<_> = (0..seed % 17).map(|i| 0x8000 | i as u16).collect();
                write_wide(c, INPUT, &value);
                c.g[A0][0] = wide(INPUT, seed);
            },
            map_internal,
            &[],
        );
    }
}
