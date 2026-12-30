//! Text, scroll-line and list-item operations over the live UI compatibility layout.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, icall};

const OBJECT_VTABLE: u32 = 0x08;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_ENGINE: u32 = 0x5c;
const TEXT_SCALE_X: u32 = 0x50;
const TEXT_SCALE_Y: u32 = 0x54;
const TEXT_ID: u32 = 0xb0;
const TEXT_WIDE_STRING: u32 = 0xb4;
const SCROLL_LINES: u32 = 0xbc;
const SCROLL_TEXT_ID: u32 = 0xc0;
const SCROLL_FIRST_LINE: u32 = 0xc6;
const SCROLL_LINE_COUNT: u32 = 0xc8;
const ENGINE_CUSTOM: u32 = 0xd0;
const CUSTOM_LOCALE_OWNER: u32 = 0x10;
const LOCALE_OWNER_TABLE: u32 = 0x10;
const LOCALE_VTABLE: u32 = 0x04;
const GET_STRING_SLOT: u32 = 0x20;
const TEXT_DIRTY_SLOT: u32 = 0x28;
const VISIBLE_SLOT: u32 = 0x48;
const REFRESH_TEXT_SLOT: u32 = 0x80;
const TEXT_STYLE_SLOT: u32 = 0xc0;
const STATE_SCREENS: u32 = 0x24;
const NODE_NEXT: u32 = 0x04;
const LIST_ENTRY_ID: u32 = 0x98;
const LIST_ENTRY_WIDE_STRING: u32 = 0x9c;
const LIST_ENTRY_ASCII_STRING: u32 = 0xa0;
const LIST_ENTRY_DATA: u32 = 0xa4;
const LIST_ENTRY_STRIDE: u32 = 0x14;
const LIST_ENTRY_COUNT: u32 = 0x318;
const DEFAULT_SIZE: u32 = 0x004f_f0d8;
const ALLOCATION_LABEL: u32 = 0x0049_3de0;

const GET_FONT: u32 = 0x003a_04f0;
const SCROLL_SET_WIDE_STRING: u32 = 0x003a_1d30;
const FREE: u32 = 0x0031_7e98;
const WIDE_LENGTH: u32 = 0x003d_bca0;
const ALLOCATE: u32 = 0x0031_7e30;
const WIDE_COPY: u32 = 0x003d_be20;
const LIST_FIRST: u32 = 0x0039_7840;
const HASH: u32 = 0x0031_7670;
const FIND_OBJECT: u32 = 0x0039_d860;
const IS_SENTINEL: u32 = 0x0039_7718;
const ASCII_LENGTH: u32 = 0x0041_6810;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(
        c,
        target,
        &Args::whole_zeroed(&args[..args.len().min(4)], 4),
    )?
    .v0)
}

fn virtual_target(c: &mut Cpu, object: u64, offset: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, offset));
    let entry = field(table, slot);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(4)) as u32;
    (sx((object as u32).wrapping_add(delta)), target)
}

fn text_flag(c: &mut Cpu, this: u64, slot: u32, enabled: bool) -> Flow {
    let (adjusted, target) = virtual_target(c, this, OBJECT_VTABLE, slot);
    call(c, target, &[adjusted, u64::from(enabled)])?;
    Ok(())
}

fn locale(c: &mut Cpu, this: u64) -> u64 {
    let engine = c.lw(field(this, OBJECT_ENGINE));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let owner = c.lw(field(custom, CUSTOM_LOCALE_OWNER));
    c.lw(field(owner, LOCALE_OWNER_TABLE))
}

pub fn set_text_id(c: &mut Cpu, this: u64, id: u64) -> Flow {
    c.sw(field(this, TEXT_ID), id);
    text_flag(c, this, TEXT_DIRTY_SLOT, false)
}

/// A successful measurement writes two components; the no-font fallback writes three.
#[derive(Clone, Copy, Debug)]
pub struct TextSize {
    pub x: FpuF32,
    pub y: FpuF32,
    pub z: Option<FpuF32>,
}

pub fn get_text_size(c: &mut Cpu, this: u64) -> Result<TextSize, Unwound> {
    if c.lw(field(this, TEXT_WIDE_STRING)) == 0 || c.lw(field(this, OBJECT_FLAGS)) & 4 == 0 {
        let (adjusted, target) = virtual_target(c, this, OBJECT_VTABLE, REFRESH_TEXT_SLOT);
        call(c, target, &[adjusted])?;
    }
    let font = call(c, GET_FONT, &[this])?;
    let text = c.lw(field(this, TEXT_WIDE_STRING));
    if text != 0 && font != 0 {
        let scale_y = FpuF32(c.lwu(field(this, TEXT_SCALE_Y)) as u32);
        let scale_x = FpuF32(c.lwu(field(this, TEXT_SCALE_X)) as u32);
        let rectangle = crate::text_layout::font_measure_text_w(
            c,
            font as u32,
            text as u32,
            false,
            scale_x,
            scale_y,
        );
        Ok(TextSize {
            x: rectangle.x1,
            y: rectangle.y1,
            z: None,
        })
    } else {
        // All three words are read before any compatibility output is written.
        let xy = c.ld(DEFAULT_SIZE);
        let z = c.lwu(DEFAULT_SIZE + 8);
        Ok(TextSize {
            x: FpuF32(xy as u32),
            y: FpuF32((xy >> 32) as u32),
            z: Some(FpuF32(z as u32)),
        })
    }
}

pub fn scroll_set_text_id(c: &mut Cpu, this: u64, id: u64) -> Flow {
    c.sw(field(this, SCROLL_TEXT_ID), id);
    let table = locale(c, this);
    if table != 0 {
        let (adjusted, target) = virtual_target(c, table, LOCALE_VTABLE, GET_STRING_SLOT);
        let text = call(c, target, &[adjusted, id])?;
        if text != 0 {
            call(c, SCROLL_SET_WIDE_STRING, &[this, text])?;
        }
        text_flag(c, this, TEXT_DIRTY_SLOT, true)?;
    }
    Ok(())
}

pub fn scroll_clear_lines(c: &mut Cpu, this: u64) -> Flow {
    if c.lw(field(this, SCROLL_LINES)) != 0 {
        let mut index = 0u16;
        if c.lhu(field(this, SCROLL_LINE_COUNT)) != 0 {
            loop {
                let lines = c.lw(field(this, SCROLL_LINES));
                let line = c.lw(field(lines, u32::from(index) * 4));
                if line != 0 {
                    call(c, FREE, &[line])?;
                }
                index = index.wrapping_add(1);
                if u64::from(index) >= c.lhu(field(this, SCROLL_LINE_COUNT)) {
                    break;
                }
            }
        }
        let lines = c.lw(field(this, SCROLL_LINES));
        if lines != 0 {
            call(c, FREE, &[lines])?;
        }
        c.sw(field(this, SCROLL_LINES), 0);
    }
    c.sh(field(this, SCROLL_LINE_COUNT), 0);
    c.sh(field(this, SCROLL_FIRST_LINE), 0);
    Ok(())
}

fn entry_field(c: &mut Cpu, this: u64, offset: u32) -> u32 {
    let index = c.lbu(field(this, LIST_ENTRY_COUNT)) as u32;
    field(this, index * LIST_ENTRY_STRIDE + offset)
}

pub fn list_box_add_item_str_id(c: &mut Cpu, this: u64, id: u64, data: u64) -> Result<u8, Unwound> {
    let table = locale(c, this);
    if table != 0 {
        let (adjusted, target) = virtual_target(c, table, LOCALE_VTABLE, GET_STRING_SLOT);
        let text = call(c, target, &[adjusted, id])?;
        if text != 0 {
            let length = call(c, WIDE_LENGTH, &[text])?;
            let bytes = (length as u32).wrapping_add(1).wrapping_shl(1);
            let copy = call(c, ALLOCATE, &[sx(bytes), ALLOCATION_LABEL as u64, 0x100, 0])?;
            call(c, WIDE_COPY, &[copy, text])?;
            // The count byte aliases entry 32's id and can change between stores.
            let at = entry_field(c, this, LIST_ENTRY_ASCII_STRING);
            c.sw(at, 0);
            let at = entry_field(c, this, LIST_ENTRY_WIDE_STRING);
            c.sw(at, copy);
            let at = entry_field(c, this, LIST_ENTRY_DATA);
            c.sw(at, data);
            let at = entry_field(c, this, LIST_ENTRY_ID);
            c.sw(at, id);
        }
    }
    let index = c.lbu(field(this, LIST_ENTRY_COUNT)) as u8;
    c.sb(
        field(this, LIST_ENTRY_COUNT),
        u64::from(index.wrapping_add(1)),
    );
    Ok(index)
}

#[derive(Clone, Copy)]
enum ObjectName<'a> {
    Guest(u64),
    Bytes(&'a [u8]),
}

fn state_set_object_visible(c: &mut Cpu, this: u64, name: ObjectName<'_>, visible: bool) -> Flow {
    let mut node = call(c, LIST_FIRST, &[sx(field(this, STATE_SCREENS))])?;
    if node != 0 {
        loop {
            // Hashing remains inside the walk: callbacks can change the name bytes.
            let hash = match name {
                ObjectName::Guest(pointer) => call(c, HASH, &[pointer])?,
                ObjectName::Bytes(bytes) => sx(crate::ui_boundaries::str_hash_bytes(bytes)),
            };
            let object = call(c, FIND_OBJECT, &[node, hash])?;
            if object != 0 {
                text_flag(c, object, VISIBLE_SLOT, visible)?;
                break;
            }
            node = c.lw(field(node, NODE_NEXT));
            if call(c, IS_SENTINEL, &[node])? != 0 {
                break;
            }
        }
    }
    Ok(())
}

pub fn state_hide_object(c: &mut Cpu, this: u64, name: u64) -> Flow {
    state_set_object_visible(c, this, ObjectName::Guest(name), false)
}

pub fn state_show_object(c: &mut Cpu, this: u64, name: u64) -> Flow {
    state_set_object_visible(c, this, ObjectName::Guest(name), true)
}

pub fn state_hide_object_bytes(c: &mut Cpu, this: u64, name: &[u8]) -> Flow {
    state_set_object_visible(c, this, ObjectName::Bytes(name), false)
}

pub fn state_show_object_bytes(c: &mut Cpu, this: u64, name: &[u8]) -> Flow {
    state_set_object_visible(c, this, ObjectName::Bytes(name), true)
}

pub fn set_string(c: &mut Cpu, this: u64, text: u64) -> Flow {
    c.sw(field(this, TEXT_ID), 0);
    set_ascii_string(c, this, text)
}

pub fn set_ascii_string(c: &mut Cpu, this: u64, text: u64) -> Flow {
    text_flag(c, this, TEXT_DIRTY_SLOT, true)?;
    text_flag(c, this, TEXT_STYLE_SLOT, false)?;
    let length = call(c, ASCII_LENGTH, &[text])?;
    if ((length as u32).wrapping_add(1) as i32) < 512 {
        // The converter used to read this input after strlen returned, not before
        // either virtual callback. Its output is private and cannot alias the input.
        let mut bytes = Vec::new();
        let mut source = text as u32;
        loop {
            let byte = c.lbu(source) as u8;
            if byte == 0 {
                break;
            }
            bytes.push(byte);
            source = source.wrapping_add(1);
        }
        set_ascii_value(c, this, &bytes)?;
    }
    Ok(())
}

fn set_ascii_value(c: &mut Cpu, this: u64, bytes: &[u8]) -> Flow {
    let wide = crate::ui_runtime_support::ui_ascii_to_wide_bytes(bytes);
    crate::ui_runtime_support::ui_text_set_wide_string_internal(c, this, &wide)
}

/// Bytes stop at the first NUL; no terminator or guest scratch buffer is required.
pub fn set_string_bytes(c: &mut Cpu, this: u64, bytes: &[u8]) -> Flow {
    c.sw(field(this, TEXT_ID), 0);
    set_ascii_string_bytes(c, this, bytes)
}

pub fn set_ascii_string_bytes(c: &mut Cpu, this: u64, bytes: &[u8]) -> Flow {
    text_flag(c, this, TEXT_DIRTY_SLOT, true)?;
    text_flag(c, this, TEXT_STYLE_SLOT, false)?;
    let length = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let length = u32::try_from(length).expect("UI string exceeds guest address space");
    if (length.wrapping_add(1) as i32) < 512 {
        set_ascii_value(c, this, bytes)?;
    }
    Ok(())
}

fn void_adapter(c: &mut Cpu, this: u64, value: u64, body: fn(&mut Cpu, u64, u64) -> Flow) {
    let ra = c.g[RA][0];
    if body(c, this, value).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn set_text_id_a(c: &mut Cpu) {
    let (this, value) = (abi::arg64(c, 0), abi::arg64(c, 1));
    void_adapter(c, this, value, set_text_id);
}

fn get_text_size_a(c: &mut Cpu) {
    let (this, out, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(size) = get_text_size(c, this) {
        c.sw(out as u32, u64::from(size.x.0));
        c.sw(field(out, 4), u64::from(size.y.0));
        if let Some(z) = size.z {
            c.sw(field(out, 8), u64::from(z.0));
        }
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn scroll_set_text_id_a(c: &mut Cpu) {
    let (this, value) = (abi::arg64(c, 0), abi::arg64(c, 1));
    void_adapter(c, this, value, scroll_set_text_id);
}

fn scroll_clear_lines_a(c: &mut Cpu) {
    let (this, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if scroll_clear_lines(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn list_box_add_item_str_id_a(c: &mut Cpu) {
    let (this, id, data, ra) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        c.g[RA][0],
    );
    if let Ok(index) = list_box_add_item_str_id(c, this, id, data) {
        abi::set_ret(c, u32::from(index));
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn state_hide_object_a(c: &mut Cpu) {
    let (this, value) = (abi::arg64(c, 0), abi::arg64(c, 1));
    void_adapter(c, this, value, state_hide_object);
}

fn state_show_object_a(c: &mut Cpu) {
    let (this, value) = (abi::arg64(c, 0), abi::arg64(c, 1));
    void_adapter(c, this, value, state_show_object);
}

fn set_string_a(c: &mut Cpu) {
    let (this, value) = (abi::arg64(c, 0), abi::arg64(c, 1));
    void_adapter(c, this, value, set_string);
}

fn set_ascii_string_a(c: &mut Cpu) {
    let (this, value) = (abi::arg64(c, 0), abi::arg64(c, 1));
    void_adapter(c, this, value, set_ascii_string);
}

/// UIText_GetTextSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_text_size_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a1030;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_text_size_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (this, out, ra) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1), c.g[RA][0]);
        if let Ok(size) = get_text_size(c, this) {
            c.sw(out as u32, u64::from(size.x.0));
            c.sw(field(out, 4), u64::from(size.y.0));
            if let Some(z) = size.z {
                c.sw(field(out, 8), u64::from(z.0));
            }
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UIText_SetString called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_string_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a0c50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(set_string_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (this, value) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        void_adapter(c, this, value, set_string);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_1000, set_text_id_a, "UIText_SetTextId"),
    (0x003a_1030, get_text_size_a, "UIText_GetTextSize"),
    (0x003a_1f18, scroll_set_text_id_a, "cUITextScroll_SetTextId"),
    (
        0x003a_18c0,
        scroll_clear_lines_a,
        "cUITextScroll_ClearLines",
    ),
    (
        0x0039_a568,
        list_box_add_item_str_id_a,
        "UIListBox_AddItemStrId",
    ),
    (0x0039_e8b8, state_hide_object_a, "UIState_HideObject"),
    (0x0039_e948, state_show_object_a, "UIState_ShowObject"),
    (0x003a_0c50, set_string_a, "UIText_SetString"),
    (0x003a_0c70, set_ascii_string_a, "UIText_SetAsciiString"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f05c;
    const MAGIC: u32 = 0x6e12_000c;
    const BASE: u32 = DATA + 0x9c000;
    const SELF: u32 = BASE;
    const TABLE: u32 = BASE + 0x1600;
    const TABLE2: u32 = BASE + 0x1700;
    const ENGINE: u32 = BASE + 0x1800;
    const CUSTOM: u32 = BASE + 0x1900;
    const OWNER: u32 = BASE + 0x1a00;
    const LOCALE: u32 = BASE + 0x1b00;
    const LOCALE_TABLE: u32 = BASE + 0x1c00;
    const ASCII: u32 = BASE + 0x1d00;
    const WIDE: u32 = BASE + 0x2000;
    const COPY: u32 = BASE + 0x2100;
    const LINES: u32 = BASE + 0x2700;
    const LINES2: u32 = BASE + 0x2720;
    const NODE: u32 = BASE + 0x2800;
    const NODE2: u32 = BASE + 0x2820;
    const SENTINEL: u32 = BASE + 0x2840;
    const WIDGET: u32 = BASE + 0x2900;
    const FONT: u32 = BASE + 0x2a00;
    const GLYPH: u32 = BASE + 0x2b00;
    const COUNT: u32 = BASE + 0x2e00;
    const UNWIND_AT: u32 = BASE + 0x2e04;
    const FLAGS: u32 = BASE + 0x2e08;
    const ENTRY: u32 = BASE + 0x2e0c;
    const STRING_ANSWER: u32 = BASE + 0x2e10;
    const LENGTH_ANSWER: u32 = BASE + 0x2e18;
    const RESULT: u32 = BASE + 0x2e20;
    const FIND_INDEX: u32 = BASE + 0x2e28;
    const FIND_ON: u32 = BASE + 0x2e2c;
    const CONTENT_NEXT: u32 = BASE + 0x2e30;
    const FREE_INDEX: u32 = BASE + 0x2e34;
    const FIRST_ANSWER: u32 = BASE + 0x2e38;
    const FONT_ANSWER: u32 = BASE + 0x2e40;
    const TEXT_ALLOC_INDEX: u32 = BASE + 0x2e48;
    const TEXT_LINES_ANSWER: u32 = BASE + 0x2e50;
    const OUT: u32 = BASE + 0x2e60;
    const JOURNAL: u32 = BASE + 0x3000;
    const CONTENT: u32 = BASE + 0x3600;

    const CHANGE_TABLE: u32 = 1;
    const CHANGE_TEXT: u32 = 2;
    const CHANGE_LINES: u32 = 4;
    const CLEAR_LINES: u32 = 8;
    const CHANGE_COUNT: u32 = 16;
    const CHANGE_SEARCH: u32 = 32;
    const CHANGE_ASCII: u32 = 64;
    const SCRIPT_LENGTH: u32 = 128;
    const CHANGE_FONT: u32 = 256;
    const COMPOSE_HASH: u32 = 512;
    const COMPOSE_TEXT: u32 = 1024;
    const OWNED_INPUT: u32 = 2048;
    const CHANGE_LENGTH_SOURCE: u32 = 4096;
    const ASCII_TO_WIDE: u32 = 0x0039_7ad8;
    const SET_WIDE_STRING: u32 = 0x003a_0eb0;
    const WIDE_NCOPY: u32 = 0x003d_be40;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const TEXT_LINE_ARRAY: u32 = 0xac;
    const TEXT_CAPACITY: u32 = 0xb8;
    const TEXT_ARRAY_CAPACITY: u32 = 0xba;

    const DIRTY: u32 = 0x003a_4a08;
    const STYLE: u32 = 0x003a_5e88;
    const REFRESH: u32 = 0x003a_0528;
    const SHOW: u32 = 0x003a_4a88;
    const GET_STRING: u32 = 0x0019_5eb8;
    const HASH_ELF: u32 = 0x0031_7618;
    const MEASURE: u32 = 0x0039_21f0;
    const SET_ASCII: u32 = 0x003a_0c70;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn stack_pointer(value: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(value as u32))
    }

    // These concrete interfaces consume at most a0-a3 and f12/f13: none consumes
    // t0-t3 or f14-f15. Whole consumed GPRs are journaled independently, including zeros.
    // Stack-buffer addresses are normalized just like the oracle; their bytes are not.
    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 4] {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 16);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x50;
        c.bus.write32(at, target);
        for (i, &arg) in args.iter().take(argc).enumerate() {
            let value = if stack_pointer(arg) {
                0xfeed_0000_0000_0001
            } else {
                arg
            };
            c.bus.write64(at + 8 + i as u32 * 8, value);
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(u64::from(target) ^ u64::from(n) << 32 ^ i as u64);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        args
    }

    fn record_bytes(c: &mut Cpu, bytes: &[u8]) {
        let next = c.bus.read32(CONTENT_NEXT);
        assert!(next as usize + bytes.len() + 4 <= 0x900);
        c.bus.write32(CONTENT + next, bytes.len() as u32);
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(CONTENT + next + 4 + i as u32, b);
        }
        c.bus.write32(CONTENT_NEXT, next + 4 + bytes.len() as u32);
    }

    fn ascii_bytes(c: &mut Cpu, pointer: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        for i in 0..0x300 {
            let byte = c.bus.read8(field(pointer, i));
            bytes.push(byte);
            if byte == 0 {
                return bytes;
            }
        }
        panic!("unterminated ASCII fixture");
    }

    fn wide_bytes(c: &mut Cpu, pointer: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        for i in 0..512 {
            let code = c.bus.read16(field(pointer, i * 2));
            bytes.extend_from_slice(&code.to_le_bytes());
            if code == 0 {
                return bytes;
            }
        }
        panic!("unterminated wide fixture");
    }

    // Only the old-body oracle needs to materialize a Rust input value for its
    // legacy pointer ABI. Neither native setter nor native name walks use this.

    macro_rules! fake {
        ($name:ident, $previous:ident, $generated:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                ($body)(c);
            }
        };
    }

    fake!(
        dirty,
        PREV_DIRTY,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, DIRTY, 2);
            if c.bus.read32(FLAGS) & CHANGE_TABLE != 0 {
                c.bus.write32(SELF + OBJECT_VTABLE, TABLE2);
            }
        }
    );
    fake!(
        style,
        PREV_STYLE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, STYLE, 2);
            if c.bus.read32(FLAGS) & CHANGE_ASCII != 0 {
                c.bus.write8(ASCII, 0x80);
                c.bus.write8(ASCII + 1, 0xff);
            }
        }
    );
    fake!(
        refresh,
        PREV_REFRESH,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, REFRESH, 1);
            if c.bus.read32(FLAGS) & CHANGE_TEXT != 0 {
                c.bus.write32(SELF + TEXT_WIDE_STRING, WIDE);
                c.bus.write32(SELF + TEXT_SCALE_X, 1.5f32.to_bits());
            }
        }
    );
    fake!(
        font,
        PREV_FONT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, GET_FONT, 1);
            c.g[V0][0] = c.bus.read64(FONT_ANSWER);
            if c.bus.read32(FLAGS) & CHANGE_FONT != 0 {
                c.bus.write32(SELF + TEXT_WIDE_STRING, WIDE);
                c.bus.write32(SELF + TEXT_SCALE_Y, (-0.0f32).to_bits());
            }
        }
    );
    fake!(
        get_string,
        PREV_GET_STRING,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, GET_STRING, 2);
            c.g[V0][0] = c.bus.read64(STRING_ANSWER);
        }
    );
    fake!(
        scroll_string,
        PREV_SCROLL_STRING,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SCROLL_SET_WIDE_STRING, 2);
            c.bus.write32(SELF + OBJECT_VTABLE, TABLE2);
        }
    );
    fake!(
        free,
        PREV_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, FREE, 1);
            let n = c.bus.read32(FREE_INDEX);
            c.bus.write32(FREE_INDEX, n + 1);
            if n == 0 {
                let flags = c.bus.read32(FLAGS);
                if flags & CHANGE_LINES != 0 {
                    c.bus.write32(SELF + SCROLL_LINES, LINES2);
                    c.bus.write16(SELF + SCROLL_LINE_COUNT, 2);
                } else if flags & CLEAR_LINES != 0 {
                    c.bus.write32(SELF + SCROLL_LINES, 0);
                    c.bus.write16(SELF + SCROLL_LINE_COUNT, 1);
                }
            }
        }
    );
    fake!(
        wide_length,
        PREV_WIDE_LENGTH,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            if c.bus.read32(FLAGS) & COMPOSE_TEXT != 0 {
                return ssx3_game_base::difftest::fakes::deleted_body(c);
            }
            let args = record(c, WIDE_LENGTH, 1);
            let bytes = wide_bytes(c, args[0]);
            record_bytes(c, &bytes);
            c.g[V0][0] = c.bus.read64(LENGTH_ANSWER);
            if c.bus.read32(FLAGS) & CHANGE_COUNT != 0 {
                c.bus.write8(SELF + LIST_ENTRY_COUNT, 31);
            }
        }
    );
    fake!(
        allocate,
        PREV_ALLOCATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, ALLOCATE, 4);
            let flags = c.bus.read32(FLAGS);
            let destination = if flags & COMPOSE_TEXT != 0 {
                let n = c.bus.read32(TEXT_ALLOC_INDEX);
                c.bus.write32(TEXT_ALLOC_INDEX, n + 1);
                assert!(n < 2);
                if n == 0 { COPY } else { LINES }
            } else {
                COPY
            };
            c.g[V0][0] = wide(flags, destination);
            if c.bus.read32(FLAGS) & CHANGE_COUNT != 0 {
                c.bus.write8(SELF + LIST_ENTRY_COUNT, 32);
            }
        }
    );
    fake!(
        copy_wide,
        PREV_COPY_WIDE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            if c.bus.read32(FLAGS) & COMPOSE_TEXT != 0 {
                return ssx3_game_base::difftest::fakes::deleted_body(c);
            }
            let args = record(c, WIDE_COPY, 2);
            let bytes = wide_bytes(c, args[1]);
            record_bytes(c, &bytes);
            for (i, &byte) in bytes.iter().enumerate() {
                c.bus.write8(field(args[0], i as u32), byte);
            }
        }
    );
    fake!(
        first,
        PREV_FIRST,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, LIST_FIRST, 1);
            c.g[V0][0] = c.bus.read64(FIRST_ANSWER);
        }
    );
    fake!(
        hash,
        PREV_HASH,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            if c.bus.read32(FLAGS) & COMPOSE_HASH != 0 {
                return ssx3_game_base::difftest::fakes::deleted_body(c);
            }
            let args = record(c, HASH, 1);
            let bytes = ascii_bytes(c, args[0]);
            record_bytes(c, &bytes);
            c.g[V0][0] = wide(c.bus.read32(FIND_INDEX), 0x8765_4321);
        }
    );
    fake!(
        find,
        PREV_FIND,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, FIND_OBJECT, 2);
            let n = c.bus.read32(FIND_INDEX);
            c.bus.write32(FIND_INDEX, n + 1);
            c.g[V0][0] = if n == c.bus.read32(FIND_ON) {
                wide(n, WIDGET)
            } else {
                0
            };
            if c.bus.read32(FLAGS) & CHANGE_SEARCH != 0 {
                c.bus.write32(NODE + NODE_NEXT, NODE2);
                c.bus.write8(ASCII, b'Z');
            }
        }
    );
    fake!(
        sentinel,
        PREV_SENTINEL,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, IS_SENTINEL, 1);
            c.g[V0][0] = if args[0] as u32 == SENTINEL {
                0x1234_5678_0000_0000
            } else {
                0
            };
        }
    );
    fake!(
        show,
        PREV_SHOW,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SHOW, 2);
        }
    );
    fake!(
        ascii_length,
        PREV_ASCII_LENGTH,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            if c.bus.read32(FLAGS) & OWNED_INPUT != 0 {
                return ssx3_game_base::difftest::fakes::deleted_body(c);
            }
            let args = record(c, ASCII_LENGTH, 1);
            let bytes = ascii_bytes(c, args[0]);
            record_bytes(c, &bytes);
            c.g[V0][0] = if c.bus.read32(FLAGS) & SCRIPT_LENGTH != 0 {
                c.bus.read64(LENGTH_ANSWER)
            } else {
                (bytes.len() - 1) as u64
            };
            if c.bus.read32(FLAGS) & CHANGE_LENGTH_SOURCE != 0 {
                for (i, &byte) in [b'B', 13, b'C', 0].iter().enumerate() {
                    c.bus.write8(ASCII + i as u32, byte);
                }
            }
        }
    );
    fake!(
        ascii_to_wide,
        PREV_ASCII_TO_WIDE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    fake!(
        set_wide,
        PREV_SET_WIDE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    fake!(
        copy_wide_n,
        PREV_COPY_WIDE_N,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    fake!(
        free_text,
        PREV_FREE_TEXT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, FREE_TEXT, 1);
            c.bus.write32(field(args[0], TEXT_WIDE_STRING), 0);
            c.bus.write32(field(args[0], TEXT_LINE_ARRAY), 0);
            c.bus.write16(field(args[0], TEXT_CAPACITY), 0);
            c.bus.write16(field(args[0], TEXT_ARRAY_CAPACITY), 0);
        }
    );
    fake!(
        count_lines,
        PREV_COUNT_LINES,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, COUNT_LINES, 1);
            let text = c.bus.read32(field(args[0], TEXT_WIDE_STRING));
            let bytes = wide_bytes(c, u64::from(text));
            record_bytes(c, &bytes);
            c.g[V0][0] = c.bus.read64(TEXT_LINES_ANSWER);
        }
    );

    // Compose real internal producers; their external calls remain journaled.
    fake!(
        composed_ascii,
        PREV_COMPOSED_ASCII,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    fake!(
        composed_measure,
        PREV_COMPOSED_MEASURE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    fake!(
        composed_hash_elf,
        PREV_COMPOSED_HASH_ELF,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    fn internal_calls(_: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        match rec[0] as u32 {
            SET_ASCII | MEASURE => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn text_internal_calls(c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        match rec[0] as u32 {
            SET_ASCII | ASCII_TO_WIDE | SET_WIDE_STRING | WIDE_LENGTH | WIDE_COPY | WIDE_NCOPY => {
                fakes::Map::Drop(0)
            }
            ASCII_LENGTH if c.bus.read32(FLAGS) & OWNED_INPUT != 0 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn value_name_calls(_: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        // StrHash's direct call at 0x31767c reaches the leaf StrHashElf, not an
        // animation callback. Compose both real old producers and hide only that
        // internal hash chain; all list/search/visibility journals remain intact.
        if matches!(rec[0] as u32, HASH | HASH_ELF) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    fn slot(c: &mut Cpu, table: u32, offset: u32, delta: i16, target: u32) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write32(table + offset + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        macro_rules! hook {
            ($slot:path, $fake:ident, $previous:ident) => {
                fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            };
        }
        hook!(ee::s13::OVERRIDE_003A4A08, dirty, PREV_DIRTY);
        hook!(ee::s13::OVERRIDE_003A5E88, style, PREV_STYLE);
        hook!(ee::s13::OVERRIDE_003A0528, refresh, PREV_REFRESH);
        hook!(ee::s13::OVERRIDE_003A04F0, font, PREV_FONT);
        hook!(ee::s02::OVERRIDE_00195EB8, get_string, PREV_GET_STRING);
        hook!(
            ee::s13::OVERRIDE_003A1D30,
            scroll_string,
            PREV_SCROLL_STRING
        );
        hook!(ee::s10::OVERRIDE_00317E98, free, PREV_FREE);
        hook!(ee::s14::OVERRIDE_003DBCA0, wide_length, PREV_WIDE_LENGTH);
        hook!(ee::s10::OVERRIDE_00317E30, allocate, PREV_ALLOCATE);
        hook!(ee::s14::OVERRIDE_003DBE20, copy_wide, PREV_COPY_WIDE);
        hook!(ee::s14::OVERRIDE_003DBE40, copy_wide_n, PREV_COPY_WIDE_N);
        hook!(ee::s13::OVERRIDE_00397840, first, PREV_FIRST);
        hook!(ee::s10::OVERRIDE_00317670, hash, PREV_HASH);
        hook!(
            ee::s10::OVERRIDE_00317618,
            composed_hash_elf,
            PREV_COMPOSED_HASH_ELF
        );
        hook!(ee::s13::OVERRIDE_0039D860, find, PREV_FIND);
        hook!(ee::s13::OVERRIDE_00397718, sentinel, PREV_SENTINEL);
        hook!(ee::s13::OVERRIDE_003A4A88, show, PREV_SHOW);
        hook!(ee::s15::OVERRIDE_00416810, ascii_length, PREV_ASCII_LENGTH);
        hook!(
            ee::s13::OVERRIDE_00397AD8,
            ascii_to_wide,
            PREV_ASCII_TO_WIDE
        );
        hook!(ee::s13::OVERRIDE_003A0EB0, set_wide, PREV_SET_WIDE);
        hook!(ee::s13::OVERRIDE_003A0B38, free_text, PREV_FREE_TEXT);
        hook!(ee::s13::OVERRIDE_003A0B90, count_lines, PREV_COUNT_LINES);
        hook!(
            ee::s13::OVERRIDE_003A0C70,
            composed_ascii,
            PREV_COMPOSED_ASCII
        );
        hook!(
            ee::s12::OVERRIDE_003921F0,
            composed_measure,
            PREV_COMPOSED_MEASURE
        );
        for offset in (0..0x4000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(UNWIND_AT, seed % 10);
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed + 1, 0x8123_4567);
        c.g[A2][0] = wide(seed + 2, 0x8765_4321);
        c.bus.write32(SELF + OBJECT_VTABLE, TABLE);
        c.bus.write32(WIDGET + OBJECT_VTABLE, TABLE);
        for (table, delta) in [(TABLE, (seed as i16 % 3 - 1) * 16), (TABLE2, -24)] {
            slot(c, table, TEXT_DIRTY_SLOT, delta, DIRTY);
            slot(c, table, TEXT_STYLE_SLOT, delta, STYLE);
            slot(c, table, REFRESH_TEXT_SLOT, delta, REFRESH);
            slot(c, table, VISIBLE_SLOT, delta, SHOW);
        }
        c.bus.write32(SELF + OBJECT_ENGINE, ENGINE);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + CUSTOM_LOCALE_OWNER, OWNER);
        c.bus.write32(OWNER + LOCALE_OWNER_TABLE, LOCALE);
        c.bus.write32(LOCALE + LOCALE_VTABLE, LOCALE_TABLE);
        slot(c, LOCALE_TABLE, GET_STRING_SLOT, -8, GET_STRING);
        c.bus.write64(STRING_ANSWER, wide(seed, WIDE));
        c.bus.write64(LENGTH_ANSWER, wide(seed, 1));
        c.bus.write16(WIDE, b'A' as u16);
        c.bus.write16(WIDE + 2, 0);
        c.bus.write8(ASCII, b'A');
        c.bus.write8(ASCII + 1, 0);
        c.bus.write32(NODE + NODE_NEXT, NODE2);
        c.bus.write32(NODE2 + NODE_NEXT, SENTINEL);
        c.bus.write32(FIND_ON, seed % 3);
        c.bus.write64(FIRST_ANSWER, wide(seed, NODE));
        c.bus.write64(FONT_ANSWER, wide(seed, FONT));
        c.bus.write64(TEXT_LINES_ANSWER, 1);
        c.bus.write32(FONT, 1);
        c.bus.write32(FONT + 4, GLYPH);
        c.bus.write32(FONT + 0x0c, b'A' as u32);
        c.bus.write32(FONT + 0x10, b'A' as u32);
        c.bus.write16(GLYPH, b'A' as u16);
        c.bus.write8(GLYPH + 2, 7);
        c.bus.write8(GLYPH + 3, 11);
        c.bus.write8(GLYPH + 8, 8);
        c.bus.write8(GLYPH + 9, (-2i8) as u8);
        c.bus.write8(GLYPH + 10, 3);
        c.bus.write32(SELF + TEXT_WIDE_STRING, WIDE);
        c.bus.write32(SELF + OBJECT_FLAGS, 4);
        c.bus.write32(SELF + TEXT_SCALE_X, 1.25f32.to_bits());
        c.bus.write32(SELF + TEXT_SCALE_Y, 0.75f32.to_bits());
        c.bus.write32(FONT + 0x28, 0.5f32.to_bits());
        c.bus.write32(FONT + 0x2c, 1.5f32.to_bits());
    }

    #[test]
    fn set_text_id_boundary() {
        // Low-word id stores, whole incoming pointers, signed vtable adjustments and unwind.
        fakes::boundary(set_text_id_a, 32, &|c, seed| setup(c, seed, 0x003a_1000));
    }

    #[test]
    fn get_text_size_boundary() {
        // Missing/stale/cached text; refresh and font callbacks can produce text and scales.
        // Null fonts/strings take the three-word fallback; an empty string measures shadows.
        // Output can alias the object's scale fields.
        fakes::boundary_mapped(
            get_text_size_a,
            120,
            &|c, seed| {
                setup(c, seed, 0x003a_1030);
                c.g[A1][0] = wide(
                    seed,
                    if seed % 3 == 0 {
                        SELF + TEXT_SCALE_X
                    } else {
                        OUT
                    },
                );
                c.bus
                    .write32(SELF + OBJECT_FLAGS, if seed & 1 == 0 { 0 } else { 4 });
                c.bus.write32(
                    SELF + TEXT_WIDE_STRING,
                    if seed % 4 == 0 { 0 } else { WIDE },
                );
                if seed % 5 == 0 {
                    c.bus.write64(FONT_ANSWER, 0);
                }
                c.bus.write32(
                    FLAGS,
                    match seed % 4 {
                        0 => CHANGE_TEXT,
                        1 => CHANGE_FONT,
                        _ => 0,
                    },
                );
                if seed % 7 == 0 {
                    c.bus.write16(WIDE, 0);
                }
                if seed % 6 == 0 {
                    c.bus.write32(SELF + TEXT_SCALE_X, (-0.0f32).to_bits());
                }
            },
            internal_calls,
            &[],
        );
    }

    #[test]
    fn scroll_set_text_id_boundary() {
        // No locale, missing/present and noncanonical whole-register strings; live vtable
        // replacement by SetWideString and unwinds at lookup, copy and dirty notification.
        fakes::boundary(scroll_set_text_id_a, 64, &|c, seed| {
            setup(c, seed, 0x003a_1f18);
            if seed % 4 == 0 {
                c.bus.write32(OWNER + LOCALE_OWNER_TABLE, 0);
            }
            if seed % 4 == 1 {
                c.bus.write64(STRING_ANSWER, 0);
            }
        });
    }

    #[test]
    fn scroll_clear_lines_boundary() {
        // Null/empty arrays, null/present elements, and a free callback replacing the array,
        // shrinking the count or clearing the final pointer. Every free may unwind.
        fakes::boundary(scroll_clear_lines_a, 100, &|c, seed| {
            setup(c, seed, 0x003a_18c0);
            let mode = seed % 5;
            c.bus
                .write32(SELF + SCROLL_LINES, if mode == 0 { 0 } else { LINES });
            c.bus
                .write16(SELF + SCROLL_LINE_COUNT, if mode == 1 { 0 } else { 3 });
            c.bus.write16(SELF + SCROLL_FIRST_LINE, 0xfedc);
            c.bus.write32(LINES, WIDE);
            c.bus.write32(LINES + 4, 0);
            c.bus.write32(LINES + 8, COPY);
            c.bus.write32(LINES2 + 4, ASCII);
            c.bus.write32(
                FLAGS,
                match mode {
                    3 => CHANGE_LINES,
                    4 => CLEAR_LINES,
                    _ => 0,
                },
            );
        });
    }

    fn new_list(c: &mut Cpu) {
        list_box_add_item_str_id_a(c);
        if c.pc == c.g[RA][0] as u32 {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    #[test]
    fn list_box_add_item_str_id_boundary() {
        // Absent locale/string; index byte wrap; id writes alias index 32's count byte.
        // Callees mutate that count, return whole-register pointers, and clobber arguments.
        fakes::boundary(new_list, 160, &|c, seed| {
            setup(c, seed, 0x0039_a568);
            let index = [0, 1, 31, 32, 255][seed as usize % 5];
            c.bus.write8(SELF + LIST_ENTRY_COUNT, index);
            c.bus
                .write32(FLAGS, if seed & 1 == 0 { CHANGE_COUNT } else { 0 });
            if seed % 6 == 0 {
                c.bus.write32(OWNER + LOCALE_OWNER_TABLE, 0);
            } else if seed % 6 == 1 {
                c.bus.write64(STRING_ANSWER, 0);
            }
            c.bus.write64(
                LENGTH_ANSWER,
                wide(
                    seed,
                    [0, 1, 0x3fff_ffff, 0x7fff_ffff, u32::MAX][seed as usize % 5],
                ),
            );
        });
    }

    fn state_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A1][0] = wide(seed + 1, ASCII);
        if seed % 5 == 0 {
            c.bus.write64(FIRST_ANSWER, 0);
        }
        c.bus.write32(FLAGS, CHANGE_SEARCH);
        // The second screen is reached only by re-reading the changed link after FindObject.
        c.bus.write32(NODE + NODE_NEXT, SENTINEL);
    }

    fn state_bytes_new(c: &mut Cpu, visible: bool) {
        let this = abi::arg64(c, 0);
        let mut bytes = ascii_bytes(c, abi::arg64(c, 1));
        if c.bus.read32(FIND_ON) & 1 == 0 {
            bytes.pop();
        } else {
            bytes.extend_from_slice(b"not part of the name");
        }
        let ra = c.g[RA][0];
        let result = if visible {
            state_show_object_bytes(c, this, &bytes)
        } else {
            state_hide_object_bytes(c, this, &bytes)
        };
        if result.is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    fn new_hide_bytes(c: &mut Cpu) {
        state_bytes_new(c, false);
    }

    fn new_show_bytes(c: &mut Cpu) {
        state_bytes_new(c, true);
    }

    fn state_bytes_setup(c: &mut Cpu, seed: u32, entry: u32) {
        state_setup(c, seed, entry);
        c.bus.write32(FLAGS, COMPOSE_HASH | CHANGE_SEARCH);
        for (i, &byte) in [0x80, b'_', b's', 0xff, 0].iter().enumerate() {
            c.bus.write8(ASCII + i as u32, byte);
        }
        if seed % 4 == 0 {
            c.bus.write8(ASCII, 0);
        }
    }

    #[test]
    fn state_hide_object_boundary() {
        // Empty list, first/second match and sentinel exhaustion; live links/name mutation.
        fakes::boundary(state_hide_object_a, 120, &|c, seed| {
            state_setup(c, seed, 0x0039_e8b8)
        });
        // The real old hash consumes an adapter-owned copy of the value. Only that now-
        // internal hash call disappears; FindObject and visibility journals remain whole.
        fakes::boundary_mapped(
            new_hide_bytes,
            72,
            &|c, seed| state_bytes_setup(c, seed, 0x0039_e8b8),
            value_name_calls,
            &[],
        );
    }

    #[test]
    fn state_show_object_boundary() {
        // Same walk as Hide, with visible=true, including full-width name/hash/object results.
        fakes::boundary(state_show_object_a, 120, &|c, seed| {
            state_setup(c, seed, 0x0039_e948)
        });
        fakes::boundary_mapped(
            new_show_bytes,
            72,
            &|c, seed| state_bytes_setup(c, seed, 0x0039_e948),
            value_name_calls,
            &[],
        );
    }

    fn ascii_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A1][0] = wide(seed + 1, ASCII);
        let length = [0, 1, 2, 510, 511, 512][seed as usize % 6];
        for i in 0..length {
            c.bus.write8(ASCII + i, [b'A', 0x80, 0xff][i as usize % 3]);
        }
        c.bus.write8(ASCII + length, 0);
        c.bus.write32(FLAGS, COMPOSE_TEXT | CHANGE_TABLE);
        if seed % 6 == 2 {
            c.bus
                .write32(FLAGS, COMPOSE_TEXT | CHANGE_TABLE | CHANGE_ASCII);
        }
        if seed % 9 == 4 {
            let flags = c.bus.read32(FLAGS);
            c.bus.write32(FLAGS, flags | CHANGE_LENGTH_SOURCE);
            c.bus.write64(TEXT_LINES_ANSWER, 2);
        } else if seed % 9 == 3 {
            for (i, &byte) in [b'B', 13, b'C', 0].iter().enumerate() {
                c.bus.write8(ASCII + i as u32, byte);
            }
            c.bus.write64(TEXT_LINES_ANSWER, 2);
        }
        c.bus.write32(SELF + TEXT_ID, 0x4141);
        if entry == 0x003a_0c50 && seed % 7 == 0 {
            // SetString clears this word before its ASCII consumer reads it.
            c.g[A1][0] = wide(seed, SELF + TEXT_ID);
        } else if seed % 11 == 5 {
            // Conversion precedes the inner setter's FreeStrings callback, which
            // clears these bytes. An early or late input snapshot changes the result.
            c.g[A1][0] = wide(seed, SELF + TEXT_CAPACITY);
            c.bus.write16(SELF + TEXT_CAPACITY, 0x4241);
            c.bus.write16(SELF + TEXT_ARRAY_CAPACITY, 0);
        }
        if seed % 17 == 6 {
            c.bus.write64(TEXT_LINES_ANSWER, u64::MAX);
        } else if seed % 17 == 7 {
            c.bus.write64(TEXT_LINES_ANSWER, 0);
        }
    }

    fn bytes_new(c: &mut Cpu, clear_id: bool) {
        let this = abi::arg64(c, 0);
        let mut bytes = ascii_bytes(c, abi::arg64(c, 1));
        // Both terminated and unterminated native slices have the same value boundary.
        if c.bus.read32(FLAGS) & CHANGE_ASCII != 0 {
            bytes.pop();
        } else {
            bytes.extend_from_slice(b"ignored after NUL");
        }
        let ra = c.g[RA][0];
        let result = if clear_id {
            set_string_bytes(c, this, &bytes)
        } else {
            set_ascii_string_bytes(c, this, &bytes)
        };
        if result.is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    fn new_string_bytes(c: &mut Cpu) {
        bytes_new(c, true);
    }

    fn new_ascii_bytes(c: &mut Cpu) {
        bytes_new(c, false);
    }

    fn bytes_setup(c: &mut Cpu, seed: u32, entry: u32) {
        ascii_setup(c, seed, entry);
        c.g[A1][0] = wide(seed, ASCII);
        // Input snapshots intentionally do not alias mutable guest state.
        c.bus.write32(
            FLAGS,
            COMPOSE_TEXT
                | OWNED_INPUT
                | CHANGE_TABLE
                | if seed & 1 == 0 { CHANGE_ASCII } else { 0 },
        );
    }

    #[test]
    fn set_string_boundary() {
        // Compose actual old SetAsciiString, conversion, UTF-16 length and copy chains.
        // Keep dirty/style/free/allocation/line-count journals unchanged.
        // Empty/one/two/high bytes, 510/511 cutoff, text-id alias, and every callee unwind.
        fakes::boundary_mapped(
            set_string_a,
            120,
            &|c, seed| ascii_setup(c, seed, 0x003a_0c50),
            text_internal_calls,
            &[],
        );
        fakes::boundary_mapped(
            new_string_bytes,
            60,
            &|c, seed| bytes_setup(c, seed, 0x003a_0c50),
            text_internal_calls,
            &[],
        );
    }

    #[test]
    fn set_ascii_string_boundary() {
        // Real signed-byte conversion and its terminator reach the persistent allocation.
        // A strlen callback can change the input before conversion; owned input stays owned.
        // The signed addiu length comparison also accepts wrapped/negative fake results.
        fakes::boundary_mapped(
            set_ascii_string_a,
            160,
            &|c, seed| {
                ascii_setup(c, seed, 0x003a_0c70);
                if seed % 4 == 0 {
                    c.bus
                        .write32(FLAGS, COMPOSE_TEXT | CHANGE_TABLE | SCRIPT_LENGTH);
                    c.bus.write8(ASCII + 2, 0);
                    c.bus.write64(
                        LENGTH_ANSWER,
                        wide(
                            seed,
                            [0xffff_ffff, 0xffff_fffe, 0x7fff_ffff, 0x7fff_fffe]
                                [(seed as usize / 4) % 4],
                        ),
                    );
                }
            },
            text_internal_calls,
            &[],
        );
        fakes::boundary_mapped(
            new_ascii_bytes,
            60,
            &|c, seed| bytes_setup(c, seed, 0x003a_0c70),
            text_internal_calls,
            &[],
        );
    }
}
