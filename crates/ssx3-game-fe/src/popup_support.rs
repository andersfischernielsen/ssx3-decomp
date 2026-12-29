//! Popup construction and keyboard state shared with legacy front-end readers.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use crate::widget_support::{UiColor, ui_object_set_color_virtual};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};

mod state {
    pub const VTABLE: u32 = 0x08;
    pub const KIND: u32 = 0x0c;
    pub const OWNER: u32 = 0x10;
    pub const CONTROL_MASK: u32 = 0x15;
}

mod cheat {
    pub const PLAYER: u32 = 0x44;
    pub const LAST_SELECTION: u32 = 0x68;
    pub const UNKNOWN_70: u32 = 0x70;
    pub const UNKNOWN_74: u32 = 0x74;
    pub const COUNT: u32 = 0x78;
    pub const IDS: u32 = 0x7c;
    pub const TEXTURES: u32 = 0xf4;
    pub const NAMES: u32 = 0x16c;
    pub const LIST_ENTRIES: u32 = 0x28;
    pub const LIST_COUNT: u32 = 0x50;
    pub const ENTRY_NAME: u32 = 0;
    pub const ENTRY_LABEL: u32 = 4;
    pub const ENTRY_ID: u32 = 0x0f;
    pub const ENTRY_BYTES: u32 = 0x10;
    pub const OWNER_TEXTURES: u32 = 0x58;
}

mod keyboard {
    pub const PANEL_48: u32 = 0x48;
    pub const PANEL_4C: u32 = 0x4c;
    pub const PANEL_50: u32 = 0x50;
    pub const PANEL_54: u32 = 0x54;
    pub const HAS_DELETE: u32 = 0x58;
    pub const UNKNOWN_5C: u32 = 0x5c;
    pub const MAX_LENGTH: u32 = 0x60;
    pub const MIN_LENGTH: u32 = 0x64;
    pub const OPTIONS: u32 = 0x68;
    pub const UNKNOWN_6C: u32 = 0x6c;
    pub const CONTEXT: u32 = 0x70;
    pub const TEXT: u32 = 0x74;
    pub const LENGTH: u32 = 0x134;
    pub const SELECTION: u32 = 0x138;
    pub const CURSOR: u32 = 0x13c;
    pub const CURRENT_KEY: u32 = 0x140;
    pub const KEY_MODE: u32 = 0x144;
    pub const LOWER_KEYS: u32 = 0x148;
    pub const UPPER_KEYS: u32 = 0x298;
    pub const DIRTY: u32 = 0x418;
    pub const ENTRY_WIDGET: u32 = 0x41c;
    pub const UNKNOWN_420: u32 = 0x420;
    pub const STRING: u32 = 0x424;
    pub const BUFFER: u32 = 0x428;
    pub const BUFFER_LENGTH: u32 = 0x42c;
    pub const BUFFER_CAPACITY: u32 = 0x430;
    pub const UNKNOWN_434: u32 = 0x434;
    pub const UNKNOWN_438: u32 = 0x438;
    pub const UNKNOWN_43C: u32 = 0x43c;
    pub const UNKNOWN_440: u32 = 0x440;
    pub const APP_FLAGS: u32 = 0x88;
}

mod music {
    #[cfg(test)]
    pub const SCREEN: u32 = 0x6290;
    #[cfg(test)]
    pub const FLAG: u32 = 0x534;
    pub const PLAYER: u32 = 0x118;
    pub const VTABLE: u32 = 0x5558;
    pub const SET_EVENT_SLOT: u32 = 0x20;
}

const UI_CTOR: u32 = 0x0039_e318;
const UI_CTOR_2: u32 = 0x0039_e2a0;
const STR_HASH: u32 = 0x0031_7670;
const FIND_TEXTURE: u32 = 0x0039_8380;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_REWARDS: u32 = 0x0015_a478;
const ITEM_UNLOCKED: u32 = 0x0015_7ee0;
const GET_CHAR_NAME: u32 = 0x0014_eec8;
const GET_PAD_MASK: u32 = 0x001a_1cd0;
const SET_SELECTION: u32 = 0x001a_0708;
const RELEASE_STRING: u32 = 0x0031_80b8;
const BUILD_KEYS: u32 = 0x001c_e2a8;
const STRCPY: u32 = 0x0041_66f4;
const STRLEN: u32 = 0x0041_6810;
const SET_KEY: u32 = 0x001c_e3c8;
const REFRESH_KEYS: u32 = 0x001c_d708;
const REFRESH_ENTRY: u32 = 0x001c_c848;
const SLOT_FACES: u32 = 0x0044_0f78;
const OBJECT_COLOR: u32 = 0x1c;
const SET_STATIC_SLOT: u32 = 0x40;

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

fn member(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

fn global(c: &Cpu, offset: u32) -> u32 {
    abi::r32(c, GP).wrapping_add(offset)
}

fn read(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

fn write(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 8);
    for i in 0..args.len().max(4) {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// These callers replace only a prefix of the argument registers. Preserve opaque
// trailing ABI arguments, including changes made by the preceding virtual call.
fn call_live(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 8);
    for (i, argument) in args.iter().copied().enumerate() {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn method(c: &mut Cpu, table: u32, object: u64, slot: u32) -> (u64, u32) {
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (member(object, delta as u32), target)
}

pub fn cheat_char_select_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    owner: u64,
    player: u8,
    slot: u64,
) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, engine, owner])?;
    write(c, this, state::KIND, 10);
    write(c, this, state::VTABLE, 0x0046_cf30);
    c.sb(at(this, cheat::PLAYER), player as u64);
    write(c, this, cheat::COUNT, 1);
    write(c, this, cheat::UNKNOWN_70, 0);
    write(c, this, cheat::IDS, 0);
    let owner = read(c, this, state::OWNER);
    let face = c.lw(SLOT_FACES.wrapping_add((slot as u32).wrapping_shl(2)));
    let hash = call(c, STR_HASH, &[face])?;
    let texture = call(
        c,
        FIND_TEXTURE,
        &[member(owner, cheat::OWNER_TEXTURES), hash],
    )?;
    write(c, this, cheat::TEXTURES, texture);
    let be = call(c, GET_BE, &[])?;
    // The old constructor stores this interface with sw and reloads it with lw.
    let rewards = sx(call(c, GET_INTERFACE, &[be, 13])? as u32);
    let list = call(c, GET_REWARDS, &[])?;
    let count = read(c, list, cheat::LIST_COUNT) as i64;
    let mut index = 0i32;
    while (index as i64) < count {
        let entries = read(c, list, cheat::LIST_ENTRIES);
        let entry = member(entries, (index as u32).wrapping_mul(cheat::ENTRY_BYTES));
        let player = c.lb(at(this, cheat::PLAYER));
        let id = c.lb(at(entry, cheat::ENTRY_ID));
        if call(c, ITEM_UNLOCKED, &[rewards, player, slot, id])? != 0 {
            let count = read(c, this, cheat::COUNT) as u32;
            let id = c.lb(at(entry, cheat::ENTRY_ID));
            let label = read(c, entry, cheat::ENTRY_LABEL);
            write(c, this, cheat::IDS.wrapping_add(count.wrapping_mul(4)), id);
            let owner = read(c, this, state::OWNER);
            let hash = call(c, STR_HASH, &[label])?;
            let texture = call(
                c,
                FIND_TEXTURE,
                &[member(owner, cheat::OWNER_TEXTURES), hash],
            )?;
            let count = read(c, this, cheat::COUNT) as u32;
            write(
                c,
                this,
                cheat::TEXTURES.wrapping_add(count.wrapping_mul(4)),
                texture,
            );
            let count = read(c, this, cheat::COUNT) as u32;
            let name = read(c, entry, cheat::ENTRY_NAME);
            write(
                c,
                this,
                cheat::NAMES.wrapping_add(count.wrapping_mul(4)),
                name,
            );
            let count = (read(c, this, cheat::COUNT) as u32).wrapping_add(1);
            write(c, this, cheat::COUNT, count as u64);
        }
        index = index.wrapping_add(1);
    }
    let be = call(c, GET_BE, &[])?;
    let players = call(c, GET_INTERFACE, &[be, 2])?;
    let name = call(c, GET_CHAR_NAME, &[players, slot, 0])?;
    write(c, this, cheat::NAMES, name);
    for index in 0..6 {
        write(c, this, cheat::LAST_SELECTION - index * 4, 0);
    }
    write(c, this, cheat::UNKNOWN_74, 0);
    let owner = read(c, this, state::OWNER);
    let player = c.lb(at(this, cheat::PLAYER));
    let module = read(c, owner, 0);
    let mask = call(c, GET_PAD_MASK, &[module, player])?;
    c.sb(at(this, state::CONTROL_MASK), mask);
    Ok(this)
}

pub fn options_ctor(c: &mut Cpu, this: u64, engine: u64, reset: u64) -> Result<u64, Unwound> {
    call(c, UI_CTOR_2, &[this, engine])?;
    write(c, this, state::KIND, 0x18);
    write(c, this, state::VTABLE, 0x0046_c7c0);
    if reset != 0 {
        let flow = sx(global(c, 0x1d90));
        call(c, SET_SELECTION, &[flow, 0x18, 0])?;
    }
    Ok(this)
}

pub fn show_clamp_alpha_half(c: &mut Cpu, this: u64) -> Flow {
    let table = read(c, this, state::VTABLE) as u32;
    let (object, target) = method(c, table, this, SET_STATIC_SLOT);
    call_live(c, target, &[object, 1])?;
    let mut color: UiColor = std::array::from_fn(|i| {
        f32::from_bits(c.bus.read32(at(this, OBJECT_COLOR + i as u32 * 4)))
    });
    if FpuF32(0x3f00_0000).lt(FpuF32(color[0].to_bits())) {
        color[0] = f32::from_bits(0x3f00_0000);
        ui_object_set_color_virtual(c, this, color)?;
    }
    Ok(())
}

pub fn keyboard_popup_ctor(
    c: &mut Cpu,
    this: u64,
    engine: u64,
    owner: u64,
    context: u64,
    control: u8,
) -> Result<u64, Unwound> {
    call(c, UI_CTOR, &[this, engine, owner])?;
    let string = c.lw(global(c, 0x0da0));
    c.sb(at(this, state::CONTROL_MASK), control as u64);
    write(c, this, keyboard::CONTEXT, context);
    for (field, value) in [
        (keyboard::DIRTY, 0),
        (keyboard::ENTRY_WIDGET, 0),
        (keyboard::UNKNOWN_420, 1),
        (keyboard::MIN_LENGTH, 0),
        (keyboard::UNKNOWN_6C, 0),
        (keyboard::OPTIONS, 1),
    ] {
        write(c, this, field, value);
    }
    c.sb(at(this, keyboard::TEXT), 0);
    for (field, value) in [
        (keyboard::LENGTH, 0),
        (keyboard::SELECTION, 0),
        (keyboard::CURSOR, 0),
        (keyboard::PANEL_54, 0),
        (keyboard::HAS_DELETE, 0),
        (state::VTABLE, 0x0046_bec8),
        (keyboard::CURRENT_KEY, 0x1d),
        (keyboard::STRING, string),
        (keyboard::MAX_LENGTH, 0x3f),
    ] {
        write(c, this, field, value);
    }
    call(c, RELEASE_STRING, &[member(this, keyboard::STRING)])?;
    let app = c.lw(global(c, 0x300));
    for (field, value) in [
        (keyboard::KEY_MODE, 2),
        (keyboard::UNKNOWN_434, 0x2b),
        (keyboard::UNKNOWN_43C, 1),
        (keyboard::BUFFER, 0),
        (keyboard::BUFFER_LENGTH, 0),
        (keyboard::BUFFER_CAPACITY, 0),
        (keyboard::UNKNOWN_438, 0),
        (keyboard::PANEL_48, 0),
        (keyboard::PANEL_4C, 0),
        (keyboard::PANEL_50, 0),
    ] {
        write(c, this, field, value);
    }
    if app != 0 {
        let flags = read(c, app, keyboard::APP_FLAGS);
        write(c, this, keyboard::OPTIONS, (flags as u32 >> 1 & 1) as u64);
    }
    call(c, BUILD_KEYS, &[this])?;
    write(c, this, keyboard::UNKNOWN_440, 0);
    write(c, this, keyboard::UNKNOWN_5C, 0);
    Ok(this)
}

pub fn keyboard_popup_set_text(c: &mut Cpu, this: u64, text: u64) -> Flow {
    let buffer = member(this, keyboard::TEXT);
    write(c, this, keyboard::DIRTY, 1);
    call_live(c, STRCPY, &[buffer, text])?;
    let length = call_live(c, STRLEN, &[buffer])?;
    write(c, this, keyboard::SELECTION, 0);
    write(c, this, keyboard::LENGTH, length);
    let cursor = call_live(c, STRLEN, &[buffer])?;
    let has_delete = read(c, this, keyboard::HAS_DELETE);
    write(c, this, keyboard::CURSOR, cursor);
    if has_delete != 0 {
        let length = call_live(c, STRLEN, &[buffer])?;
        call(c, SET_KEY, &[this, 0x4b, (length != 0) as u64, 2])?;
    }
    let length = call_live(c, STRLEN, &[buffer])?;
    let minimum = read(c, this, keyboard::MIN_LENGTH);
    let enabled = (length as i64 >= minimum as i64) as u64;
    call(c, SET_KEY, &[this, 0x37, enabled, 2])?;
    call_live(c, REFRESH_KEYS, &[this])?;
    if read(c, this, keyboard::ENTRY_WIDGET) != 0 {
        call_live(c, REFRESH_ENTRY, &[this, 0])?;
    }
    Ok(())
}

pub fn keyboard_popup_set_max_length(c: &mut Cpu, this: u64, maximum: i64) {
    write(c, this, keyboard::MAX_LENGTH, maximum.clamp(0, 63) as u64);
}

pub fn keyboard_popup_set_key_enabled(c: &mut Cpu, this: u64, index: u32, value: u64, mode: u64) {
    let offset = index.wrapping_mul(4);
    if mode == 0 || mode == 2 {
        write(c, this, keyboard::LOWER_KEYS.wrapping_add(offset), value);
    }
    if sx((mode as u32).wrapping_sub(1)) < 2 {
        write(c, this, keyboard::UPPER_KEYS.wrapping_add(offset), value);
    }
}

pub fn keyboard_popup_set_digit_keys_disabled(c: &mut Cpu, this: u64, disabled: u64) -> Flow {
    for index in 15..25 {
        call(c, SET_KEY, &[this, index, disabled ^ 1, 1])?;
    }
    Ok(())
}

pub fn set_fe_music_screen(c: &mut Cpu, this: u64, screen: u64) -> Flow {
    if read_audio(c, this as u32, |a| sx(a.front_end_music_mode as u32)) == screen {
        return Ok(());
    }
    with_audio(c, this as u32, |a| a.front_end_music_mode = screen as i32);
    let bank = match screen {
        0 => {
            if read_audio(c, this as u32, |a| sx(a.music_state as u32)) == u64::MAX {
                0
            } else {
                9
            }
        }
        1..=8 => screen,
        9 => 2,
        _ => return Ok(()),
    };
    let table = read(c, this, music::VTABLE) as u32;
    let player = member(this, music::PLAYER);
    let (object, target) = method(c, table, player, music::SET_EVENT_SLOT);
    call_live(c, target, &[object, bank, player])?;
    Ok(())
}

macro_rules! value_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

macro_rules! flow_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if $native(c $(, $arg)*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

fn cheat_ctor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let engine = abi::arg64(c, 1);
    let owner = abi::arg64(c, 2);
    let player = abi::arg(c, 3) as u8;
    let slot = abi::arg64(c, 4);
    if let Ok(result) = cheat_char_select_ctor(c, this, engine, owner, player, slot) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

value_adapter!(
    options_ctor_a,
    options_ctor,
    this = 0,
    engine = 1,
    reset = 2
);

flow_adapter!(show_clamp_a, show_clamp_alpha_half, this = 0);

fn keyboard_ctor_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let engine = abi::arg64(c, 1);
    let owner = abi::arg64(c, 2);
    let context = abi::arg64(c, 3);
    let control = abi::arg(c, 4) as u8;
    if let Ok(result) = keyboard_popup_ctor(c, this, engine, owner, context, control) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

flow_adapter!(set_text_a, keyboard_popup_set_text, this = 0, text = 1);

fn set_max_length_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let maximum = abi::arg64(c, 1) as i64;
    keyboard_popup_set_max_length(c, this, maximum);
    abi::ret(c);
}

fn set_key_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let index = abi::arg(c, 1);
    let value = abi::arg64(c, 2);
    let mode = abi::arg64(c, 3);
    keyboard_popup_set_key_enabled(c, this, index, value, mode);
    abi::ret(c);
}

flow_adapter!(
    set_digits_a,
    keyboard_popup_set_digit_keys_disabled,
    this = 0,
    disabled = 1
);
flow_adapter!(set_music_a, set_fe_music_screen, this = 0, screen = 1);

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_2220, cheat_ctor_a, "cFEStateCheatCharSelect_ctor"),
    (0x0018_87a0, options_ctor_a, "cFEStateOptions_ctor"),
    (0x0019_4498, show_clamp_a, "UIObject_ShowClampAlphaHalf"),
    (0x001c_b030, keyboard_ctor_a, "cKeyboardPopup_ctor"),
    (0x001c_b418, set_text_a, "cKeyboardPopup_SetText"),
    (0x001c_d088, set_max_length_a, "cKeyboardPopup_SetMaxLength"),
    (0x001c_e3c8, set_key_a, "cKeyboardPopup_SetKeyEnabled"),
    (
        0x001c_e408,
        set_digits_a,
        "cKeyboardPopup_SetDigitKeysDisabled",
    ),
    (0x0028_f140, set_music_a, "SSXAudioSystem_SetFEMusicScreen"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f068;
    const MAGIC: u32 = 0x6e12_000f;
    const FIX: u32 = DATA + 0xa8000;
    const THIS: u32 = FIX;
    const OWNER_A: u32 = FIX + 0x800;
    const OWNER_B: u32 = FIX + 0xa00;
    const OWNER_C: u32 = FIX + 0xc00;
    const LIST: u32 = FIX + 0xe00;
    const ENTRIES_A: u32 = FIX + 0xf00;
    const ENTRIES_B: u32 = FIX + 0x1000;
    const LABELS: u32 = FIX + 0x1100;
    const SOURCE: u32 = FIX + 0x1200;
    const APP: u32 = FIX + 0x1300;
    const TABLE_A: u32 = FIX + 0x1400;
    const TABLE_B: u32 = FIX + 0x1500;
    const TEST_GP: u32 = FIX + 0x1800;
    const ENTRY: u32 = FIX + 0x1800;
    const CASE: u32 = FIX + 0x1804;
    const CALL_COUNT: u32 = FIX + 0x1808;
    const UNWIND_AT: u32 = FIX + 0x180c;
    const UNLOCK_COUNT: u32 = FIX + 0x1810;
    const HASH_COUNT: u32 = FIX + 0x1814;
    const LENGTH_COUNT: u32 = FIX + 0x1818;
    const TEXTURE_COUNT: u32 = FIX + 0x181c;
    const RESULT: u32 = FIX + 0x1840;
    const ALPHA: u32 = FIX + 0x1850;
    const JOURNAL: u32 = FIX + 0x2800;
    const STATIC_METHOD: u32 = 0x003a_4a68;
    const COLOR_METHOD: u32 = 0x003a_4af8;
    const VECTOR_COLOR_METHOD: u32 = 0x003a_3398;
    const MUSIC_METHOD: u32 = 0x002b_3bc0;
    const REAL_OBJECT_TABLE: u32 = 0x0049_4278;
    const REAL_VECTOR_TABLE: u32 = 0x0049_41b8;
    const REAL_MUSIC_TABLE: u32 = 0x0048_38f8;
    const MUSIC_SYSTEM: u32 = DATA + 0xb0000;
    const SET_COLOR_SLOT: u32 = 0x58;
    const VECTOR_COLORS: u32 = 0x7c;
    const VECTOR_VERTICES: u32 = 0x8c;
    const COLORS: u32 = FIX + 0x1600;

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $old);
                    }
                    if matches!($address, COLOR_METHOD | VECTOR_COLOR_METHOD) {
                        return old_color_producer(c, $address);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));)*
            }
        };
    }

    gated_fakes!(
        (
            fake_ui_ctor,
            ssx3_ee::s13::OVERRIDE_0039E318,
            ssx3_ee::s13::f_0039e318__generated,
            UI_CTOR
        ),
        (
            fake_ui_ctor_2,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_ee::s13::f_0039e2a0__generated,
            UI_CTOR_2
        ),
        (
            fake_hash,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_ee::s10::f_00317670__generated,
            STR_HASH
        ),
        (
            fake_texture,
            ssx3_ee::s13::OVERRIDE_00398380,
            ssx3_ee::s13::f_00398380__generated,
            FIND_TEXTURE
        ),
        (
            fake_be,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_ee::s01::f_0014dc80__generated,
            GET_BE
        ),
        (
            fake_interface,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_ee::s01::f_0014dd58__generated,
            GET_INTERFACE
        ),
        (
            fake_rewards,
            ssx3_ee::s01::OVERRIDE_0015A478,
            ssx3_ee::s01::f_0015a478__generated,
            GET_REWARDS
        ),
        (
            fake_unlocked,
            ssx3_ee::s01::OVERRIDE_00157EE0,
            ssx3_ee::s01::f_00157ee0__generated,
            ITEM_UNLOCKED
        ),
        (
            fake_name,
            ssx3_ee::s01::OVERRIDE_0014EEC8,
            ssx3_ee::s01::f_0014eec8__generated,
            GET_CHAR_NAME
        ),
        (
            fake_pad_mask,
            ssx3_ee::s03::OVERRIDE_001A1CD0,
            ssx3_ee::s03::f_001a1cd0__generated,
            GET_PAD_MASK
        ),
        (
            fake_selection,
            ssx3_ee::s03::OVERRIDE_001A0708,
            ssx3_ee::s03::f_001a0708__generated,
            SET_SELECTION
        ),
        (
            fake_release_string,
            ssx3_ee::s10::OVERRIDE_003180B8,
            ssx3_ee::s10::f_003180b8__generated,
            RELEASE_STRING
        ),
        (
            fake_build_keys,
            ssx3_ee::s04::OVERRIDE_001CE2A8,
            ssx3_ee::s04::f_001ce2a8__generated,
            BUILD_KEYS
        ),
        (
            fake_strcpy,
            ssx3_ee::s15::OVERRIDE_004166F4,
            ssx3_ee::s15::f_004166f4__generated,
            STRCPY
        ),
        (
            fake_strlen,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_ee::s15::f_00416810__generated,
            STRLEN
        ),
        (
            fake_set_key,
            ssx3_ee::s04::OVERRIDE_001CE3C8,
            ssx3_ee::s04::f_001ce3c8__generated,
            SET_KEY
        ),
        (
            fake_refresh_keys,
            ssx3_ee::s04::OVERRIDE_001CD708,
            ssx3_ee::s04::f_001cd708__generated,
            REFRESH_KEYS
        ),
        (
            fake_refresh_entry,
            ssx3_ee::s04::OVERRIDE_001CC848,
            ssx3_ee::s04::f_001cc848__generated,
            REFRESH_ENTRY
        ),
        (
            fake_static,
            ssx3_ee::s13::OVERRIDE_003A4A68,
            ssx3_ee::s13::f_003a4a68__generated,
            STATIC_METHOD
        ),
        (
            fake_color,
            ssx3_ee::s13::OVERRIDE_003A4AF8,
            ssx3_ee::s13::f_003a4af8__generated,
            COLOR_METHOD
        ),
        (
            fake_vector_color,
            ssx3_ee::s13::OVERRIDE_003A3398,
            ssx3_ee::s13::f_003a3398__generated,
            VECTOR_COLOR_METHOD
        ),
        (
            fake_music,
            ssx3_ee::s08::OVERRIDE_002B3BC0,
            ssx3_ee::s08::f_002b3bc0__generated,
            MUSIC_METHOD
        ),
    );

    fn old_color_producer(c: &mut Cpu, target: u32) {
        match target {
            COLOR_METHOD => ssx3_ee::s13::f_003a4af8__generated(c),
            VECTOR_COLOR_METHOD => ssx3_ee::s13::f_003a3398__generated(c),
            _ => unreachable!("not a native color producer"),
        }
    }

    fn color_producer_map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            COLOR_METHOD | VECTOR_COLOR_METHOD => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn wide(address: u32, kind: u32) -> u64 {
        match kind % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn increment(c: &mut Cpu, counter: u32) -> u32 {
        let value = c.bus.read32(counter);
        c.bus.write32(counter, value + 1);
        value
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = increment(c, CALL_COUNT);
        assert!(n < 32, "unbounded popup boundary");
        let case = c.bus.read32(CASE);
        let entry = c.bus.read32(ENTRY);
        let record = JOURNAL + n * 0x80;
        c.bus.write32(record, target);
        let args = std::array::from_fn::<_, 4, _>(|i| c.g[A0 + i][0]);
        let argc = match target {
            GET_BE | GET_REWARDS => 0,
            ITEM_UNLOCKED | SET_KEY => 4,
            UI_CTOR | GET_CHAR_NAME | SET_SELECTION => 3,
            UI_CTOR_2 | FIND_TEXTURE | GET_INTERFACE | GET_PAD_MASK | STRCPY | REFRESH_ENTRY
            | STATIC_METHOD | COLOR_METHOD | VECTOR_COLOR_METHOD | MUSIC_METHOD => 2,
            _ => 1,
        };
        // These concrete callee interfaces consume no t0-t3 or f14-f15.
        // Whole-register arguments are recorded in addition to the unchanged call journal.
        for (i, argument) in args.into_iter().take(argc).enumerate() {
            c.bus.write64(record + 8 + i as u32 * 8, argument);
        }
        for (i, field) in [
            state::VTABLE,
            state::OWNER,
            cheat::COUNT,
            keyboard::DIRTY,
            keyboard::LENGTH,
            keyboard::SELECTION,
            keyboard::CURSOR,
            keyboard::OPTIONS,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(THIS + field);
            c.bus.write32(record + 0x30 + i as u32 * 4, value);
        }
        if matches!(target, COLOR_METHOD | VECTOR_COLOR_METHOD) {
            for i in 0..4 {
                let value = c.bus.read32(args[1] as u32 + i * 4);
                c.bus.write32(record + 0x50 + i * 4, value);
            }
        }
        let mut answer = 0x7654_3210_0000_0000 | target as u64;
        match target {
            UI_CTOR => {
                c.bus.write32(THIS + state::OWNER, OWNER_B);
                c.bus.write32(TEST_GP + 0xda0, LABELS + 0x60);
            }
            UI_CTOR_2 => {
                c.bus.write32(THIS + state::VTABLE, 0xfeed_beef);
            }
            STR_HASH => {
                let h = increment(c, HASH_COUNT);
                answer = 0x1234_5678_8000_0000 | h as u64;
                c.bus.write32(
                    THIS + state::OWNER,
                    if h & 1 == 0 { OWNER_C } else { OWNER_A },
                );
                c.bus
                    .write32(ENTRIES_B + cheat::ENTRY_NAME, LABELS + 0x70 + h * 4);
            }
            FIND_TEXTURE => {
                let t = increment(c, TEXTURE_COUNT);
                answer = 0x9876_5432_8000_0000 | t as u64 * 4;
                if t == 3 && case % 4 == 3 {
                    // The last name store aliases COUNT, so the increment must reload it.
                    c.bus.write32(THIS + cheat::COUNT, (-61i32) as u32);
                } else if t != 0 && case & 2 != 0 {
                    // The count is read again after the texture callback.
                    c.bus.write32(THIS + cheat::COUNT, 2 + t);
                }
            }
            GET_BE => answer = wide(OWNER_A, 1),
            GET_INTERFACE => answer = wide(OWNER_C + args[1] as u32 * 4, 1),
            GET_REWARDS => answer = wide(LIST, 1),
            ITEM_UNLOCKED => {
                let i = increment(c, UNLOCK_COUNT);
                answer = match case % 4 {
                    0 => 0,
                    1 => 1,
                    2 => (i & 1) as u64,
                    _ => 0x1000_0000_0000_0000,
                };
                c.bus.write32(LIST + cheat::LIST_ENTRIES, ENTRIES_B);
                c.bus.write8(THIS + cheat::PLAYER, (0x80 + i) as u8);
                c.bus.write32(THIS + state::OWNER, OWNER_B);
                // The selected entry's id and label are live after the query.
                let selected = if i == 0 {
                    ENTRIES_A
                } else {
                    ENTRIES_B + i * 0x10
                };
                c.bus.write8(selected + cheat::ENTRY_ID, (0xf0 + i) as u8);
                c.bus
                    .write32(selected + cheat::ENTRY_LABEL, LABELS + 0x40 + i * 4);
            }
            GET_CHAR_NAME => {
                answer = 0xabcd_ef01_8000_0123;
                c.bus.write32(THIS + state::OWNER, OWNER_C);
                c.bus.write8(THIS + cheat::PLAYER, 0xff);
            }
            GET_PAD_MASK => answer = 0x1234_5678_8765_43ab,
            SET_SELECTION => {
                c.bus.write32(THIS + state::OWNER, OWNER_C);
            }
            RELEASE_STRING => {
                c.bus
                    .write32(TEST_GP + 0x300, if case % 3 == 0 { 0 } else { APP });
                c.bus
                    .write32(APP + keyboard::APP_FLAGS, if case % 3 == 1 { 0 } else { 2 });
                c.bus.write32(THIS + keyboard::STRING, 0xfeed_0000 | case);
            }
            BUILD_KEYS => {
                c.bus.write32(THIS + keyboard::UNKNOWN_440, 0xaaaa_aaaa);
                c.bus.write32(THIS + keyboard::UNKNOWN_5C, 0xbbbb_bbbb);
            }
            STRCPY => {
                let mut copied = false;
                for i in 0..0xc0 {
                    let byte = c.bus.read8((args[1] as u32).wrapping_add(i));
                    c.bus.write8((args[0] as u32).wrapping_add(i), byte);
                    if byte == 0 {
                        copied = true;
                        break;
                    }
                }
                assert!(copied, "unbounded strcpy fixture");
                answer = args[0];
                c.bus.write32(THIS + keyboard::SELECTION, 0x1234_5678);
            }
            STRLEN => {
                let mut length = None;
                for i in 0..0xc0 {
                    if c.bus.read8(args[0] as u32 + i) == 0 {
                        length = Some(i);
                        break;
                    }
                }
                let length = length.expect("unbounded strlen fixture");
                let l = increment(c, LENGTH_COUNT);
                answer = match case % 4 {
                    0 => length as u64,
                    1 => 0,
                    2 => u64::MAX,
                    _ => 0x1000_0000_0000_0000 | length as u64,
                };
                if l == 1 {
                    c.bus
                        .write32(THIS + keyboard::HAS_DELETE, (case & 1) as u32);
                }
                c.bus.write32(
                    THIS + keyboard::MIN_LENGTH,
                    [0, 3, 0xffff_ffff, 0x7fff_ffff][(case as usize + l as usize) % 4],
                );
                c.bus.write8(THIS + keyboard::TEXT, b'Z');
                c.bus.write8(THIS + keyboard::TEXT + 1, 0);
            }
            SET_KEY => {
                let index = args[1] as u32;
                let value = args[2];
                let mode = args[3];
                if mode == 0 || mode == 2 {
                    c.bus
                        .write32(THIS + keyboard::LOWER_KEYS + index * 4, value as u32);
                }
                if sx((mode as u32).wrapping_sub(1)) < 2 {
                    c.bus
                        .write32(THIS + keyboard::UPPER_KEYS + index * 4, value as u32);
                }
            }
            REFRESH_KEYS => {
                c.bus
                    .write32(THIS + keyboard::ENTRY_WIDGET, (case >> 1) & 1);
            }
            REFRESH_ENTRY => {
                c.bus.write32(THIS + keyboard::CURSOR, 0xabcd_4321);
            }
            STATIC_METHOD => {
                let alpha = c.bus.read32(ALPHA);
                c.bus.write32(THIS + OBJECT_COLOR, alpha);
                for i in 1..4 {
                    c.bus
                        .write32(THIS + OBJECT_COLOR + 4 * i, 0x7fc0_0000 | (case << 8) | i);
                }
                c.bus.write32(THIS + state::VTABLE, TABLE_B);
            }
            COLOR_METHOD | VECTOR_COLOR_METHOD => {
                // This mutation must not affect the Rust-owned copy passed to setColour.
                c.bus.write32(THIS + OBJECT_COLOR + 4, 0x1357_2468);
            }
            MUSIC_METHOD => {
                c.bus.write32(record + 0x60, entry);
                let screen = c.bus.read32(MUSIC_SYSTEM + music::SCREEN);
                c.bus.write32(record + 0x64, screen);
                let flag = c.bus.read32(MUSIC_SYSTEM + music::FLAG);
                c.bus.write32(record + 0x68, flag);
            }
            _ => unreachable!("missing popup fake {target:#x}"),
        }
        fakes::fake_call(c, target);
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x9876) as u32;
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        install_fakes();
        difftest::elf_image(c);
        for offset in (0..0x4000).step_by(4) {
            c.bus.write32(FIX + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(CASE, seed % 12);
        // The first group completes every case; later groups unwind at each call position.
        c.bus.write32(
            UNWIND_AT,
            if seed / 12 == 0 {
                u32::MAX
            } else {
                (seed / 12 - 1) % 24
            },
        );
        c.g[GP][0] = TEST_GP as u64;
        c.g[A0][0] = wide(THIS, seed / 12);
        c.g[A1][0] = wide(OWNER_A, seed / 4);
        c.g[A2][0] = wide(OWNER_B, seed / 3);
        c.g[A3][0] = wide(0x80 + seed % 4, seed / 5);
        c.g[T0][0] = wide(seed % 4, seed / 7);
        for (i, register) in [T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(seed as u64 ^ i as u64 ^ 0x1234_5000);
        }
        for i in 12..16 {
            c.f[i] = fakes::mix(seed as u64 ^ i as u64) as u32;
        }
        c.bus.write32(THIS + state::OWNER, OWNER_A);
        c.bus.write32(OWNER_A, LABELS);
        c.bus.write32(OWNER_B, LABELS + 4);
        c.bus.write32(OWNER_C, LABELS + 8);
        c.bus.write32(
            LIST + cheat::LIST_COUNT,
            match seed % 12 {
                0 => 0,
                1 => u32::MAX,
                _ => 3,
            },
        );
        c.bus.write32(LIST + cheat::LIST_ENTRIES, ENTRIES_A);
        for entries in [ENTRIES_A, ENTRIES_B] {
            for i in 0..3 {
                c.bus.write32(entries + i * 0x10, LABELS + 0x20 + i * 4);
                c.bus.write32(entries + i * 0x10 + 4, LABELS + i * 4);
                c.bus.write8(entries + i * 0x10 + 0x0f, (0x7f + i) as u8);
            }
        }
        for (i, byte) in b"\x80xY\0".iter().copied().enumerate() {
            c.bus.write8(SOURCE + i as u32, byte);
            c.bus.write8(THIS + keyboard::TEXT + i as u32, byte);
        }
        c.bus.write32(TEST_GP + 0xda0, LABELS);
        c.bus.write32(TEST_GP + 0x300, APP);
        c.bus.write32(APP + keyboard::APP_FLAGS, 0xffff_ffff);
        c.pc = entry;
    }

    fn record_return(c: &mut Cpu) {
        if c.pc == difftest::RA {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    fn cheat_old(c: &mut Cpu) {
        ssx3_ee::s02::f_00182220__generated(c);
        record_return(c);
    }

    fn cheat_typed(c: &mut Cpu) {
        cheat_ctor_a(c);
        record_return(c);
    }

    #[test]
    fn cheat_char_select_ctor_boundary() {
        // Empty/negative lists, unlocked/locked/mixed entries, signed player/id bytes,
        // full-width slot/constructor handles, callback-repointed lists/owners/counts, unwinds.
        fakes::boundary(cheat_old, cheat_typed, 384, &|c, seed| {
            setup(c, seed, 0x0018_2220)
        });
    }

    fn options_old(c: &mut Cpu) {
        ssx3_ee::s02::f_001887a0__generated(c);
        record_return(c);
    }

    fn options_typed(c: &mut Cpu) {
        options_ctor_a(c);
        record_return(c);
    }

    #[test]
    fn options_ctor_boundary() {
        // Zero, nonzero and high-word-only reset arguments; full-width constructor result.
        fakes::boundary(options_old, options_typed, 96, &|c, seed| {
            setup(c, seed, 0x0018_87a0);
            c.g[A2][0] = [0, 1, 0x1000_0000_0000_0000, u64::MAX][seed as usize % 4];
        });
    }

    #[test]
    fn show_clamp_alpha_half_boundary() {
        // Changed vtable, signed this adjustments, all alpha compare edges, preserved
        // RGB payload bits and a static-call unwind. Compose both real old color
        // producers; only their now-internal calls leave the external call journal.
        fakes::boundary_mapped(
            ssx3_ee::s02::f_00194498__generated,
            show_clamp_a,
            192,
            &|c, seed| {
                setup(c, seed, 0x0019_4498);
                c.g[GP][0] = difftest::GAME_GP as u64;
                // The real vtables' slots the fixture's tables copy, written here: the
                // synthetic image has hash words there.
                c.bus.write32(REAL_OBJECT_TABLE + 0x44, STATIC_METHOD);
                c.bus.write32(REAL_OBJECT_TABLE + 0x5c, COLOR_METHOD);
                c.bus.write32(REAL_VECTOR_TABLE + 0x5c, VECTOR_COLOR_METHOD);
                c.bus.write32(THIS + state::VTABLE, TABLE_A);
                c.bus.write16(TABLE_A + SET_STATIC_SLOT, (-16i16) as u16);
                c.bus.write32(TABLE_A + SET_STATIC_SLOT + 4, STATIC_METHOD);
                let delta = if seed & 2 == 0 { 20i16 } else { -12i16 };
                c.bus.write16(TABLE_B + SET_COLOR_SLOT, delta as u16);
                c.bus.write32(
                    TABLE_B + SET_COLOR_SLOT + 4,
                    if seed & 1 == 0 {
                        COLOR_METHOD
                    } else {
                        VECTOR_COLOR_METHOD
                    },
                );
                let receiver = THIS.wrapping_add(delta as i32 as u32);
                c.bus.write32(receiver + VECTOR_COLORS, COLORS);
                c.bus.write32(receiver + VECTOR_VERTICES, seed / 12 % 4);
                c.bus.write32(
                    ALPHA,
                    [
                        0,
                        0x8000_0000,
                        1,
                        0x3eff_ffff,
                        0x3f00_0000,
                        0x3f00_0001,
                        0x3f80_0000,
                        0xbf80_0000,
                        0x7f80_0000,
                        0x7fc0_1234,
                        0xffc0_1234,
                        0x007f_ffff,
                    ][seed as usize % 12],
                );
            },
            color_producer_map,
            &[],
        );
    }

    fn keyboard_old(c: &mut Cpu) {
        ssx3_ee::s04::f_001cb030__generated(c);
        record_return(c);
    }

    fn keyboard_typed(c: &mut Cpu) {
        keyboard_ctor_a(c);
        record_return(c);
    }

    #[test]
    fn keyboard_popup_ctor_boundary() {
        // Null app and both option bits, globals changed by the base/string callbacks,
        // full-width context and constructor result, control-byte truncation, unwinds.
        fakes::boundary(keyboard_old, keyboard_typed, 192, &|c, seed| {
            setup(c, seed, 0x001c_b030);
            c.g[T0][0] = wide([0, 0x7f, 0x80, 0x1ff][seed as usize % 4], seed / 4);
        });
    }

    #[test]
    fn keyboard_popup_set_text_boundary() {
        // Empty/nonempty/full-width lengths, signed minimum comparisons, optional
        // delete/entry widgets, source aliases, callback mutations between repeated reads,
        // and all bounded call-unwind positions.
        fakes::boundary(
            ssx3_ee::s04::f_001cb418__generated,
            set_text_a,
            288,
            &|c, seed| {
                setup(c, seed, 0x001c_b418);
                c.g[A1][0] = wide(
                    match seed % 3 {
                        0 => SOURCE,
                        1 => THIS + keyboard::TEXT,
                        _ => THIS + keyboard::DIRTY,
                    },
                    seed / 3,
                );
                c.bus.write32(THIS + keyboard::HAS_DELETE, (seed >> 1) & 1);
                c.bus.write32(THIS + keyboard::ENTRY_WIDGET, seed & 1);
            },
        );
    }

    #[test]
    fn keyboard_popup_set_max_length_boundary() {
        // Signed 64-bit negatives, limits 0/63/64, and positive high-word-only inputs.
        fakes::boundary_mapped(
            ssx3_ee::s04::f_001cd088__generated,
            set_max_length_a,
            32,
            &|c, seed| {
                setup(c, seed, 0x001c_d088);
                c.g[A1][0] = [
                    i64::MIN as u64,
                    u64::MAX,
                    0,
                    1,
                    63,
                    64,
                    0x1000_0000_0000_0000,
                    0xffff_ffff_0000_003f,
                ][seed as usize % 8];
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn keyboard_popup_set_key_enabled_boundary() {
        // Each table/both/neither, signed/wrapping indices, full-width values and modes
        // whose low word selects upper keys although the whole register is not 1 or 2.
        fakes::boundary_mapped(
            ssx3_ee::s04::f_001ce3c8__generated,
            set_key_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x001c_e3c8);
                c.g[A1][0] = sx([0, 1, 75, u32::MAX, 0x4000_0001, 0xffff_fff0][seed as usize % 6]);
                c.g[A2][0] = 0xfedc_ba98_7654_3210 ^ seed as u64;
                c.g[A3][0] = [
                    0,
                    1,
                    2,
                    3,
                    u64::MAX,
                    0x1000_0000_0000_0000,
                    0x1000_0000_0000_0001,
                    0x1000_0000_0000_0002,
                ][seed as usize / 6 % 8];
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn keyboard_popup_set_digit_keys_disabled_boundary() {
        // All ten indices, 0/1/noncanonical input flags, full-width xor argument, unwinds.
        fakes::boundary(
            ssx3_ee::s04::f_001ce408__generated,
            set_digits_a,
            192,
            &|c, seed| {
                setup(c, seed, 0x001c_e408);
                c.g[A1][0] = [
                    0,
                    1,
                    2,
                    u64::MAX,
                    0x1234_5678_0000_0001,
                    0x8000_0000_0000_0000,
                ][seed as usize % 6];
            },
        );
    }

    #[test]
    fn set_fe_music_screen_boundary() {
        // All screen cases, both mode-zero banks, unchanged/changed current screens,
        // wide screen/this values, signed virtual adjustments and call unwinds.
        fakes::boundary(
            ssx3_ee::s07::f_0028f140__generated,
            set_music_a,
            168,
            &|c, seed| {
                setup(c, seed, 0x0028_f140);
                // The real music vtable's slot, written here: the synthetic image has a hash word
                // there.
                c.bus
                    .write32(REAL_MUSIC_TABLE + music::SET_EVENT_SLOT + 4, MUSIC_METHOD);
                let group = seed / 14;
                let screen = [
                    0,
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    u64::MAX,
                    0x1000_0000_0000_0001,
                ][seed as usize % 14];
                c.g[A0][0] = wide(MUSIC_SYSTEM, group);
                c.g[A1][0] = screen;
                c.bus
                    .write32(UNWIND_AT, if group % 4 == 2 { 0 } else { u32::MAX });
                c.bus.write32(
                    MUSIC_SYSTEM + music::SCREEN,
                    if group % 4 == 1 {
                        screen as u32
                    } else {
                        0xffff_fffe
                    },
                );
                c.bus.write32(
                    MUSIC_SYSTEM + music::FLAG,
                    [u32::MAX, 0, 42][(seed % 14 + group) as usize % 3],
                );
                c.bus.write32(MUSIC_SYSTEM + music::VTABLE, TABLE_A);
                c.bus.write16(
                    TABLE_A + music::SET_EVENT_SLOT,
                    [-16i16, 0, 20][group as usize % 3] as u16,
                );
                c.bus
                    .write32(TABLE_A + music::SET_EVENT_SLOT + 4, MUSIC_METHOD);
            },
        );
    }
}
