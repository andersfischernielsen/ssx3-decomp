//! Load-screen lifecycle and the progressive-display confirmation popup, and the race load-screen
//! widget text (`SetupQPWidget`, `UpdatePlayerRanking`, `ShowMPPlayerStats`, `SetupResultWidget`:
//! owned text values, no stack buffers).
//!
//! `TYPED` installs the typed bodies; `CANDIDATES` (test only) lists the ones still held.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, A1, A3, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};
use ssx3_game_sys::wprintf::{ustr_sprintf_ascii_checked, ustr_sprintf_checked, WArg};

const STATE_VTABLE: u32 = 8;
const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const VERIFY_CHANGED: u32 = 0x48;
const VERIFY_COUNTDOWN: u32 = 0x4c;
const WIDGET_NAME: u32 = 0x38;
const GRAPHICS_VTABLE: u32 = 0x10d8;
const SET_ENABLED: u32 = 0x40;
const SET_VISIBLE: u32 = 0x48;
const NEW_RACE_MODE: u32 = 0x0053_5c11;
const SORT_VALUES: u32 = 0x0053_6640;
const SORT_STANDINGS: u32 = 0x0053_6708;

const HASH: u32 = 0x0031_7670;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_SCREEN: u32 = 0x0039_c870;
const FIND_OBJECT: u32 = 0x0039_d860;
const SET_STRING: u32 = 0x003a_0c50;
const SET_TEXT_ID: u32 = 0x003a_1000;
const STATE_DTOR: u32 = 0x0039_e390;
const STATE_UPDATE: u32 = 0x0039_e510;
const DELETE: u32 = 0x0031_7e50;
const ALLOCATE: u32 = 0x0031_7d70;
const MEM_CARD_CTOR: u32 = 0x0018_6a08;
const SWITCH_STATE: u32 = 0x0039_f400;
const SHOW_MP_STATS: u32 = 0x0024_72c0;
const RESULT_WIDGET: u32 = 0x0024_7ab0;
const STATIC_INIT_DESTRUCT: u32 = 0x0024_2eb8;
const LOAD_PERCENTAGE: u32 = 0x38;
const STATE_HINT: u32 = 0x48;
const HINT_TEXTURE: u32 = 0x10;
const WIDGET_TEXTURE: u32 = 0x78;
const WIDGET_TEXTURE_FLAGS: u32 = 0x7c;
const GET_TRACK_PEAK: u32 = 0x0014_4c98;
const GET_TRACK_NAME: u32 = 0x0014_4bf0;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

// Unlike gcall's compact u32 ABI, these UI boundaries carry whole registers.
// Unspecified lanes stay transparent: no-read is not an all-return kill.
fn bridge(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &value) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, table_field: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, table_field)) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta)), target)
}

fn widget_flag(c: &mut Cpu, object: u64, slot: u32, value: u64) -> Flow {
    let (receiver, target) = virtual_target(c, object, STATE_VTABLE, slot);
    bridge(c, target, &[receiver, value])?;
    Ok(())
}

fn transition_in(c: &mut Cpu, this: u64, progress_slot: u32) -> Result<u32, Unwound> {
    let object = find(c, this, 0x004a_2bc8)?;
    // Retail reads the global even when the object lookup failed.
    let progress = c.lw(progress_slot);
    if object != 0 {
        let value = FpuF32(c.lw(field(progress, LOAD_PERCENTAGE)) as u32).to_i32();
        // The immutable format at 0x4a2bd0 is "%3d%%".
        let text: Vec<u16> = format!("{value:>3}%").encode_utf16().collect();
        crate::ui_runtime_support::ui_text_set_wide_string(c, object, &text)?;
    }
    Ok(0)
}

pub fn hint_transition_in(c: &mut Cpu, this: u64, progress_slot: u32) -> Result<u32, Unwound> {
    transition_in(c, this, progress_slot)
}

fn destroy_state(
    c: &mut Cpu,
    this: u64,
    flags: u64,
    destructor_context: u64,
    table: Option<u32>,
) -> Flow {
    if let Some(table) = table {
        c.sw(field(this, STATE_VTABLE), u64::from(table));
    }
    // UIState_dtor's installed owner forwards a3 to list destructors. a2 is
    // overwritten by DeleteAll before its first consumed use.
    c.g[A0][0] = this;
    c.g[A1][0] = flags;
    c.g[A3][0] = destructor_context;
    call_ptr(c, STATE_DTOR, JOB_RA)
}

pub fn load_state_dtor(c: &mut Cpu, this: u64, flags: u64, destructor_context: u64) -> Flow {
    destroy_state(c, this, flags, destructor_context, Some(0x0047_c608))
}

fn create_screen(c: &mut Cpu, this: u64, name: u64) -> Result<u64, Unwound> {
    // The engine is captured before hashing; callbacks can replace this field.
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = bridge(c, HASH, &[name])?;
    let screen = bridge(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        bridge(c, PLAY_SCREEN, &[screen, 0, 0])?;
    }
    Ok(screen)
}

pub fn load_state_init(c: &mut Cpu, this: u64, backend_context: u64) -> Flow {
    c.g[A3][0] = backend_context;
    let library = bridge(c, GET_BE, &[])?;
    bridge(c, GET_INTERFACE, &[library, 0])?;
    let multiplayer = c.lb(NEW_RACE_MODE) == 2;
    let name = if multiplayer {
        0x0047_be40
    } else {
        0x0047_be50
    };
    if create_screen(c, this, name)? != 0 && multiplayer {
        bridge(c, SHOW_MP_STATS, &[this, 0])?;
        bridge(c, SHOW_MP_STATS, &[this, 1])?;
    }
    Ok(())
}

pub fn load_state_on_widget_created(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    backend_context: u64,
) -> Flow {
    c.g[A3][0] = backend_context;
    let library = bridge(c, GET_BE, &[])?;
    bridge(c, GET_INTERFACE, &[library, 0])?;
    if c.lb(NEW_RACE_MODE) != 2 {
        bridge(c, RESULT_WIDGET, &[this, widget])?;
    }
    Ok(())
}

pub fn load_transition_in(c: &mut Cpu, this: u64, progress_slot: u32) -> Result<u32, Unwound> {
    transition_in(c, this, progress_slot)
}

pub fn lodge_dtor(c: &mut Cpu, this: u64, flags: u64, destructor_context: u64) -> Flow {
    destroy_state(c, this, flags, destructor_context, Some(0x0047_c538))
}

pub fn lodge_init(c: &mut Cpu, this: u64) -> Flow {
    create_screen(c, this, 0x0047_bfa0)?;
    Ok(())
}

pub fn lodge_transition_in(c: &mut Cpu, this: u64, progress_slot: u32) -> Result<u32, Unwound> {
    transition_in(c, this, progress_slot)
}

fn sort_keys(c: &mut Cpu, left: u64, right: u64, table: u32) -> (u64, u64) {
    let left_index = c.lw(left as u32) as u32;
    let right_index = c.lw(right as u32) as u32;
    let left = c.lw(table.wrapping_add(left_index.wrapping_shl(2)));
    let right = c.lw(table.wrapping_add(right_index.wrapping_shl(2)));
    (left, right)
}

pub fn compare_by_score(c: &mut Cpu, left: u64, right: u64) -> i32 {
    let (left, right) = sort_keys(c, left, right, SORT_VALUES);
    // sltu compares the sign-extended lw values as *unsigned* 64-bit words.
    if right < left {
        -1
    } else {
        i32::from(left != right)
    }
}

pub fn compare_by_time(c: &mut Cpu, left: u64, right: u64) -> i32 {
    let (left, right) = sort_keys(c, left, right, SORT_VALUES);
    if left < right {
        -1
    } else {
        i32::from(left != right)
    }
}

pub fn compare_standings(c: &mut Cpu, left: u64, right: u64) -> i32 {
    let (left, right) = sort_keys(c, left, right, SORT_STANDINGS);
    if (right as i64) < (left as i64) {
        1
    } else {
        -1
    }
}

pub fn stream_pause_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(this as u32, 0x0047_db28);
    if flags & 1 != 0 {
        bridge(c, DELETE, &[this, flags & 1])?;
    }
    Ok(())
}

fn find(c: &mut Cpu, this: u64, name: u64) -> Result<u64, Unwound> {
    let hash = bridge(c, HASH, &[name])?;
    let screen = c.lw(field(this, STATE_SCREEN));
    bridge(c, FIND_OBJECT, &[screen, hash])
}

fn is_widget(c: &mut Cpu, widget: u64, name: u64) -> Result<bool, Unwound> {
    let id = c.lw(field(widget, WIDGET_NAME));
    let hash = bridge(c, HASH, &[name])?;
    Ok(id == hash)
}

fn locale_string(c: &mut Cpu, name: u64) -> Result<u64, Unwound> {
    let app = c.lw(global(c, -0x848));
    let locale = c.lw(field(app, 0x8c));
    let table = c.lw(field(locale, 4)) as u32;
    let delta = c.lh(table.wrapping_add(0x20));
    let receiver = sx((locale as u32).wrapping_add(delta as u32));
    let hash = bridge(c, HASH, &[name])?;
    // The target, unlike the receiver/table, is fetched after hashing.
    let target = c.lw(table.wrapping_add(0x24)) as u32;
    bridge(c, target, &[receiver, hash])
}

fn wide_string(c: &mut Cpu, pointer: u64) -> Vec<u16> {
    let mut address = pointer as u32;
    let mut result = Vec::new();
    loop {
        let code = c.lhu(address) as u16;
        if code == 0 {
            return result;
        }
        result.push(code);
        address = address.wrapping_add(2);
    }
}

fn ascii_string(c: &mut Cpu, pointer: u64) -> Vec<u8> {
    let mut address = pointer as u32;
    let mut result = Vec::new();
    loop {
        let byte = c.lbu(address) as u8;
        if byte == 0 {
            return result;
        }
        result.push(byte);
        address = address.wrapping_add(1);
    }
}

fn peak_line(c: &mut Cpu, widget: u64) -> Flow {
    let peak = bridge(c, GET_TRACK_PEAK, &[])?;
    let name = match peak {
        0 => Some(0x0047_ba58),
        1 => Some(0x0047_ba68),
        2 => Some(0x0047_ba78),
        _ => None,
    };
    let mut text = if let Some(name) = name {
        let prefix = locale_string(c, name)?;
        let track = bridge(c, GET_TRACK_NAME, &[])?;
        // "%s-%S": read both strings only after the track-name callback.
        let mut text = if prefix as u32 == 0 {
            "(null)".encode_utf16().collect()
        } else {
            wide_string(c, prefix)
        };
        text.push(u16::from(b'-'));
        let suffix = if track as u32 == 0 {
            b"(null)".to_vec()
        } else {
            ascii_string(c, track)
        };
        text.extend(crate::ui_runtime_support::ui_ascii_to_wide_bytes(&suffix));
        text
    } else {
        Vec::new()
    };
    // Keep an owned value, not the historical zeroed 200-byte guest buffer.
    text.push(0);
    crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text)
}

pub fn setup_mp_widget(c: &mut Cpu, widget: u64, backend_context: u64) -> Flow {
    c.g[A3][0] = backend_context;
    let library = bridge(c, GET_BE, &[])?;
    bridge(c, GET_INTERFACE, &[library, 0])?;
    if is_widget(c, widget, 0x0047_ba48)? {
        return peak_line(c, widget);
    }
    let mode = c.lb(0x0053_5c10);
    let name = match mode {
        0 | 4 => Some(0x0047_ba88),
        1 => Some(0x0047_baa0),
        2 => Some(0x0047_bab0),
        3 => Some(0x0047_bac0),
        5 | 6 => Some(0x0047_bad0),
        _ => None,
    };
    if let Some(name) = name {
        if is_widget(c, widget, name)? {
            widget_flag(c, widget, SET_VISIBLE, 1)?;
        }
    }
    Ok(())
}

// --- Race load-screen widgets (cluster n47) -------------------------------------------------
//
// `cGameLoadState_SetupQPWidget`, `cGameLoadState_UpdatePlayerRanking`,
// `cFELoadState_ShowMPPlayerStats` and `cFELoadState_SetupResultWidget`. Their text is built as
// owned Rust values (`ssx3_game_sys::printf` for the narrow `%d`/time lines, `wprintf` for the
// UTF-16 ones) and handed to the owned text setters, instead of the old private stack buffers.
// The widget-name templates (`"1_rank"` with one patched byte, the stat/bar names) are owned byte
// strings hashed natively; names that are rodata literals keep their `GetHashValue32` call.
// Not reproduced on purpose: the stack copies of the two 17-word track tables (read from rodata
// at the track index, so an out-of-range track reads rodata and not the neighbouring stack), the
// 0x30-byte text buffer overflow of `SetupResultWidget` for a rider name of 24 or more units, and
// the copy of the format strings through the stack.

const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const GET_TRACK: u32 = 0x0014_4be0;
const GET_TRACK_KIND: u32 = 0x0014_4d18;
const GET_RANK: u32 = 0x0014_8950;
const GET_STATS_RECORD: u32 = 0x0015_5270;
const GET_RIDER_NAME: u32 = 0x0014_ee58;
const SET_BAR_VALUE: u32 = 0x0039_c428;
const GAME_MODE_MAN: u32 = 0x0023_7cf8;
const FIX_UNSIGNED: u32 = 0x0041_39f8;
const FORMAT_MIN_SEC: u32 = 0x0020_a1a8;
/// The seven rider statistics of a rider (`BEStat` getters), in the order of the stat lines.
const STAT_GETTERS: [u32; 7] = [
    0x0014_84e0,
    0x0014_8680,
    0x0014_8410,
    0x0014_8750,
    0x0014_88f0,
    0x0014_8820,
    0x0014_85b0,
];
const GAME_MODE: u32 = 0x0053_5c10;
const RIDER_RECORDS: u32 = 0x0053_08b8;
const NET_STATE: u32 = 0x0053_4b30;
const NET_STATS: u32 = 0x0053_4fd8;
const RANK_BY_PLAYER: u32 = 0x0053_6730;
const INT_FORMAT: u32 = 0x004a_2c28;
const NET_HOST_POINTER_OFFSET: i32 = -0x238;
const WORLD_BACKEND: u32 = 0x78;
const BAR_VALUE_FIELD: u32 = 0x80;
const TRACK_STATS_A: u32 = 0x0047_bae0;
const TRACK_STATS_B: u32 = 0x0047_bb28;
const QP_PEAK_NAME: u64 = 0x0047_bb70;
const QP_MODE_ICONS: [u64; 7] = [
    0x0047_bb80,
    0x0047_bb98,
    0x0047_bba8,
    0x0047_bbb8,
    0x0047_bb80,
    0x0047_bbc8,
    0x0047_bbc8,
];
const QP_MODE_LINES: [Option<u64>; 8] = [
    Some(0x004a_2be0),
    Some(0x004a_2be8),
    Some(0x004a_2bf0),
    Some(0x004a_2bf8),
    None,
    Some(0x0047_bbd8),
    Some(0x0047_bbe8),
    None,
];

/// `GetInterface(GetBE(), index)`.
fn interface(c: &mut Cpu, index: u64) -> Result<u64, Unwound> {
    let library = bridge(c, GET_BE, &[])?;
    bridge(c, GET_INTERFACE, &[library, index])
}

/// `GetInterface(world->backend, 7)`: the result is never used.
fn world_interface(c: &mut Cpu) -> Result<u64, Unwound> {
    let app = c.lw(global(c, -0x848));
    let backend = c.lw(field(app, WORLD_BACKEND));
    bridge(c, GET_INTERFACE, &[backend, 7])
}

/// Bit 1 of a rider's 12-byte record (`D_005308B8[rider].b1`).
fn rider_flagged(c: &mut Cpu, rider: u64) -> bool {
    let word = c.lw(RIDER_RECORDS.wrapping_add((rider as u32).wrapping_mul(12)));
    (word as u32 >> 1) & 1 != 0
}

fn find_hash(c: &mut Cpu, this: u64, hash: u64) -> Result<u64, Unwound> {
    let screen = c.lw(field(this, STATE_SCREEN));
    bridge(c, FIND_OBJECT, &[screen, hash])
}

/// Find a widget by an owned name (hashed natively; the old body hashed its stack copy).
fn find_owned(c: &mut Cpu, this: u64, name: &[u8]) -> Result<u64, Unwound> {
    let hash = sx(crate::ui_boundaries::str_hash_bytes(name));
    find_hash(c, this, hash)
}

fn format_wide(c: &mut Cpu, format: &[u16], args: &[WArg]) -> Vec<u16> {
    match ustr_sprintf_checked(format, args) {
        Ok(text) => text,
        Err(_) => {
            let pc = c.pc;
            c.fatal(pc, "load screen: UTF-16 format fault");
            Vec::new()
        }
    }
}

fn format_wide_ascii(c: &mut Cpu, format: &[u8], args: &[WArg]) -> Vec<u16> {
    match ustr_sprintf_ascii_checked(format, args) {
        Ok(text) => text,
        Err(_) => {
            let pc = c.pc;
            c.fatal(pc, "load screen: UTF-16 format fault");
            Vec::new()
        }
    }
}

/// `sprintf(buf, "%d", value)` as owned bytes (the format is the rodata word at `0x4a2c28`).
fn int_text(c: &mut Cpu, value: u64) -> Vec<u8> {
    sprintf_guest_format(c, INT_FORMAT, &[Arg::Int(value)])
}

/// `"%d"` into UTF-16 (the same rodata format, widened).
fn int_text_wide(c: &mut Cpu, value: u32) -> Vec<u16> {
    let format = ascii_string(c, u64::from(INT_FORMAT));
    format_wide_ascii(c, &format, &[WArg::Int(value)])
}

fn activate(c: &mut Cpu, widget: u64) -> Flow {
    widget_flag(c, widget, SET_VISIBLE, 1)
}

/// The track-peak line (`"%s-%S"`: the localized peak name, then the track name), for peaks 0..2;
/// any other peak leaves the line empty. The old body zeroed a 200-byte buffer first.
fn qp_peak_line(c: &mut Cpu, widget: u64, interface0: u64) -> Flow {
    let peak = bridge(c, GET_TRACK_PEAK, &[interface0])?;
    let name = match peak {
        0 => Some(0x0047_ba58),
        1 => Some(0x0047_ba68),
        2 => Some(0x0047_ba78),
        _ => None,
    };
    let mut text = Vec::new();
    if let Some(name) = name {
        let prefix = locale_string(c, name)?;
        let track = bridge(c, GET_TRACK_NAME, &[interface0])?;
        let prefix = (prefix as u32 != 0).then(|| wide_string(c, prefix));
        let track = (track as u32 != 0).then(|| ascii_string(c, track));
        let format = ascii_string(c, 0x004a_2bd8);
        text = format_wide_ascii(
            c,
            &format,
            &[WArg::Wide(prefix.as_deref()), WArg::Ascii(track.as_deref())],
        );
    }
    crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text)
}

/// A statistics line: `sprintf(buf, Loc("kT_..."), table[track])`.
fn qp_track_table_line(c: &mut Cpu, widget: u64, interface0: u64, table: u32) -> Flow {
    let format = locale_string(c, 0x0047_bc30)?;
    let format = wide_string(c, format);
    let track = bridge(c, GET_TRACK, &[interface0])?;
    let value = c.lw(table.wrapping_add((track as u32) << 2));
    let text = format_wide(c, &format, &[WArg::Int(value as u32)]);
    crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text)
}

/// `void cGameLoadState_SetupQPWidget(cGameLoadState* this, cUIText* widget)` (0x2464e8): the
/// quick-play load screen. One widget, picked by its name hash: the track-peak line, the
/// game-mode icon (shown through vtable slot 9), the track-location icon, the two statistics
/// lines, the rider's short name, the rider's rating line, or the hint texture.
pub fn setup_qp_widget(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let interface0 = interface(c, 0)?;
    if is_widget(c, widget, QP_PEAK_NAME)? {
        return qp_peak_line(c, widget, interface0);
    }
    let mode = c.lb(GAME_MODE) as i64;
    if (0..7).contains(&mode) && is_widget(c, widget, QP_MODE_ICONS[mode as usize])? {
        return activate(c, widget);
    }
    let mode = c.lb(GAME_MODE) as i64;
    let line = usize::try_from(mode)
        .ok()
        .and_then(|mode| QP_MODE_LINES.get(mode).copied().flatten());
    if let Some(name) = line {
        if is_widget(c, widget, name)? {
            return activate(c, widget);
        }
    }
    let track = bridge(c, GET_TRACK, &[interface0])?;
    let kind = bridge(c, GET_TRACK_KIND, &[interface0, track])?;
    let location = match kind {
        0 => Some(0x004a_2c00),
        1 => Some(0x0047_bbf8),
        2 => Some(0x0047_bc08),
        _ => None,
    };
    if let Some(name) = location {
        if is_widget(c, widget, name)? {
            return activate(c, widget);
        }
    }
    if is_widget(c, widget, 0x0047_bc18)? {
        return qp_track_table_line(c, widget, interface0, TRACK_STATS_B);
    }
    if is_widget(c, widget, 0x0047_bc48)? {
        return qp_track_table_line(c, widget, interface0, TRACK_STATS_A);
    }
    if is_widget(c, widget, 0x0047_bc60)? {
        let interface1 = interface(c, 1)?;
        let interface2 = interface(c, 2)?;
        let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, 0])?;
        let name = bridge(c, GET_RIDER_NAME, &[interface2, rider])?;
        return crate::text_support::set_string(c, widget, name);
    }
    if is_widget(c, widget, 0x0047_bc70)? {
        let interface1 = interface(c, 1)?;
        let interface3 = interface(c, 3)?;
        let format = locale_string(c, 0x0047_bc80)?;
        let format = wide_string(c, format);
        let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, 0])?;
        let rank = bridge(c, GET_RANK, &[interface3, rider])?;
        let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, 0])?;
        let value = if rider_flagged(c, rider) {
            1
        } else {
            rank as u32
        };
        let text = format_wide(c, &format, &[WArg::Int(value)]);
        return crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text);
    }
    if is_widget(c, widget, 0x004a_2c08)? {
        let hint = c.lw(field(this, STATE_HINT));
        if hint != 0 {
            let texture = c.lw(field(hint, HINT_TEXTURE));
            if texture != 0 {
                c.sw(field(widget, WIDGET_TEXTURE), texture);
                c.sw(field(widget, WIDGET_TEXTURE_FLAGS), 0);
            }
        }
    }
    Ok(())
}

/// One rank-screen string for the stat levels of the network case: the seven statistic values
/// and the rank shown for them.
fn ranking_stats(
    c: &mut Cpu,
    player: i64,
    idx: u64,
    rank: u64,
    interface3: u64,
) -> Result<([i32; 7], u64), Unwound> {
    let network = c.lw(global(c, NET_HOST_POINTER_OFFSET)) != 0;
    let hosted = c.lw(NET_STATE + 4) != 0;
    if network && (player == 1 || hosted) {
        if hosted {
            return Ok(([40; 7], 8));
        }
        if rider_flagged(c, idx) {
            return Ok(([5; 7], rank));
        }
        let mut stats = [0i32; 7];
        let mut sum = 0i32;
        for (i, stat) in stats.iter_mut().enumerate() {
            *stat = c.lbu(NET_STATS + i as u32) as i32;
            sum += *stat;
        }
        return Ok((stats, u64::from((sum / 35) as u32)));
    }
    if rider_flagged(c, idx) {
        return Ok(([5; 7], rank));
    }
    let mut stats = [0i32; 7];
    for (stat, getter) in stats.iter_mut().zip(STAT_GETTERS) {
        *stat = bridge(c, getter, &[interface3, idx])? as u32 as i32;
    }
    Ok((stats, rank))
}

/// `void cGameLoadState_UpdatePlayerRanking(cGameLoadState* this, char player)` (0x246cf8):
/// the multiplayer ranking panel of one player: the rank number, the seven statistic levels
/// (label text, then the bar) and the player's picture.
pub fn update_player_ranking(c: &mut Cpu, this: u64, player: i8) -> Flow {
    interface(c, 0)?;
    if c.lb(NEW_RACE_MODE) != 2 {
        return Ok(());
    }
    let player = i64::from(player);
    let mut stat_name = [0u8; 4];
    for (i, byte) in stat_name.iter_mut().enumerate() {
        *byte = c.lbu(0x004a_2c10 + i as u32) as u8;
    }
    let mut picture_name = [0u8; 2];
    for (i, byte) in picture_name.iter_mut().enumerate() {
        *byte = c.lbu(0x004a_2c18 + i as u32) as u8;
    }
    let mut bar_name = [0u8; 5];
    for (i, byte) in bar_name.iter_mut().enumerate() {
        *byte = c.lbu(0x004a_2c20 + i as u32) as u8;
    }
    picture_name[0] = (player + 0x30) as u8;
    stat_name[0] = (player + 0x31) as u8;
    // The old body compares the sign-extended byte unsigned (`0 < player`): any nonzero.
    let flag = u64::from(player != 0);
    let interface1 = interface(c, 1)?;
    let idx = bridge(c, GET_HUMAN_RIDER, &[interface1, flag])?;
    let interface3 = interface(c, 3)?;
    let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, flag])?;
    let mut rank = bridge(c, GET_RANK, &[interface3, rider])?;
    let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, flag])?;
    if rider_flagged(c, rider) {
        rank = 1;
    }
    world_interface(c)?;
    let (stats, rank) = ranking_stats(c, player, idx, rank, interface3)?;
    let rank_name = if player == 0 {
        0x0047_bc98
    } else {
        0x0047_bca8
    };
    let hash = bridge(c, HASH, &[rank_name])?;
    let object = find_hash(c, this, hash)?;
    let rank_text = int_text(c, rank);
    if object != 0 {
        crate::text_support::set_string_bytes(c, object, &rank_text)?;
    }
    for (i, &value) in stats.iter().enumerate() {
        stat_name[2] = b'0' + i as u8;
        let label = find_owned(c, this, &stat_name)?;
        bar_name[0] = (player + 0x30) as u8;
        bar_name[1] = b'0' + i as u8;
        let bar = find_owned(c, this, &bar_name)?;
        if label == 0 || bar == 0 {
            continue;
        }
        let format = locale_string(c, 0x0047_bcb8)?;
        let format = wide_string(c, format);
        let text = format_wide(c, &format, &[WArg::Int((value / 5) as u32)]);
        activate(c, label)?;
        crate::ui_runtime_support::ui_text_set_wide_string(c, label, &text)?;
        c.sw(field(bar, BAR_VALUE_FIELD), 0x37);
        bridge(c, SET_BAR_VALUE, &[bar, sx(value as u32)])?;
    }
    let picture = find_owned(c, this, &picture_name)?;
    let info = c.lw(field(this, STATE_HINT));
    if info != 0 && picture != 0 {
        let image = c.lw((info as u32)
            .wrapping_add((player as u32) << 2)
            .wrapping_add(0x10));
        if image != 0 {
            c.sw(field(picture, WIDGET_TEXTURE), image);
            c.sw(field(picture, WIDGET_TEXTURE_FLAGS), 0);
        }
    }
    Ok(())
}

/// The widget name `template` with its first byte replaced by `'2'` for the second player.
fn mp_name(c: &mut Cpu, template: u32, second: bool) -> Vec<u8> {
    let mut name = ascii_string(c, u64::from(template));
    if second {
        if let Some(first) = name.first_mut() {
            *first = b'2';
        }
    }
    name
}

/// An unsigned word as `(float)(unsigned)` does it (`cvt.s.w`, halving a value with the top bit).
fn unsigned_to_float(value: u32) -> FpuF32 {
    if (value as i32) >= 0 {
        FpuF32::from_i32(value as i32)
    } else {
        let half = FpuF32::from_i32(((value >> 1) | (value & 1)) as i32);
        half + half
    }
}

/// One counter line of the multiplayer panel: find the widget, set `"%d"` of the record field.
fn mp_stat_line(c: &mut Cpu, this: u64, name: &[u8], record: u64, field_offset: u32) -> Flow {
    let object = find_owned(c, this, name)?;
    if object != 0 {
        let value = c.lw(field(record, field_offset));
        let text = int_text(c, value);
        crate::text_support::set_string_bytes(c, object, &text)?;
    }
    Ok(())
}

/// `void cFELoadState_ShowMPPlayerStats(cFELoadState* this, char player)` (0x2472c0): the
/// multiplayer result panel of one player: rank number, level, race time or score, the six
/// counters of the last completed event and the player's picture.
pub fn show_mp_player_stats(c: &mut Cpu, this: u64, side: i8) -> Flow {
    let second = side == 1;
    let mut player = i64::from(side) as u64;
    let rank_number_name = mp_name(c, 0x0047_be60, second);
    let rank_name = mp_name(c, 0x004a_2c40, second);
    let time_name = mp_name(c, 0x004a_2c48, second);
    let knockdowns_name = mp_name(c, 0x0047_be78, second);
    let wipeouts_name = mp_name(c, 0x0047_be88, second);
    let tricks_name = mp_name(c, 0x004a_2c50, second);
    let handplants_name = mp_name(c, 0x0047_be98, second);
    let ubertricks_name = mp_name(c, 0x0047_bea8, second);
    let ubergrinds_name = mp_name(c, 0x0047_beb8, second);
    world_interface(c)?;
    if c.lw(NET_STATE + 8) == 0 && c.lw(NET_STATE) != 0 {
        player = u64::from(player < 1);
    }
    // Unsigned compare of the sign-extended byte in the old body: any nonzero.
    let flag = u64::from(player != 0);
    let interface1 = interface(c, 1)?;
    interface(c, 0)?;
    let interface3 = interface(c, 3)?;
    bridge(c, GAME_MODE_MAN, &[])?;
    let interface8 = interface(c, 8)?;
    let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, flag])?;
    let record = bridge(c, GET_STATS_RECORD, &[interface8, rider])?;

    let object = find_owned(c, this, &rank_number_name)?;
    let rank_row = c.lw(RANK_BY_PLAYER.wrapping_add((player as u32) << 2));
    let text = int_text(c, sx((rank_row as u32).wrapping_add(1)));
    if object != 0 {
        crate::text_support::set_string_bytes(c, object, &text)?;
    }

    let object = find_owned(c, this, &rank_name)?;
    if object != 0 {
        world_interface(c)?;
        let rank = if c.lw(NET_STATE) != 0 && c.lw(NET_STATE + 4) != 0 {
            8
        } else {
            let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, flag])?;
            bridge(c, GET_RANK, &[interface3, rider])?
        };
        let format = locale_string(c, 0x0047_bc80)?;
        let format = wide_string(c, format);
        let text = format_wide(c, &format, &[WArg::Int(rank as u32)]);
        crate::ui_runtime_support::ui_text_set_wide_string(c, object, &text)?;
    }

    let object = find_owned(c, this, &time_name)?;
    if object != 0 {
        let mode = c.lb(GAME_MODE);
        let text = if mode == 0 || mode == 5 {
            let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, flag])?;
            let ticks = c.lw(SORT_VALUES.wrapping_add((rider as u32) << 2)) as u32;
            let scale = FpuF32(c.lw(global(c, -0x5008)) as u32);
            let seconds = unsigned_to_float(ticks) * scale;
            c.f[12] = seconds.0;
            let whole = bridge(c, FIX_UNSIGNED, &[])?;
            let hash = bridge(c, HASH, &[0x004a_2c58])?;
            let marker = find_hash(c, this, hash)?;
            if marker != 0 {
                activate(c, marker)?;
            }
            let formatted = bridge(c, FORMAT_MIN_SEC, &[whole])?;
            ascii_string(c, formatted)
        } else {
            let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, flag])?;
            let score = c.lw(SORT_VALUES.wrapping_add((rider as u32) << 2));
            let hash = bridge(c, HASH, &[0x004a_2c60])?;
            let marker = find_hash(c, this, hash)?;
            if marker != 0 {
                activate(c, marker)?;
            }
            int_text(c, score)
        };
        crate::text_support::set_string_bytes(c, object, &text)?;
    }

    mp_stat_line(c, this, &knockdowns_name, record, 0x2c)?;
    mp_stat_line(c, this, &wipeouts_name, record, 0x28)?;
    mp_stat_line(c, this, &tricks_name, record, 0x14)?;
    mp_stat_line(c, this, &handplants_name, record, 0xc)?;
    mp_stat_line(c, this, &ubertricks_name, record, 0x18)?;
    mp_stat_line(c, this, &ubergrinds_name, record, 0x20)?;

    let mut picture_name = [0u8; 2];
    for (i, byte) in picture_name.iter_mut().enumerate() {
        *byte = c.lbu(0x004a_2c18 + i as u32) as u8;
    }
    picture_name[0] = (side as i64 + 0x30) as u8;
    let picture = find_owned(c, this, &picture_name)?;
    let info = c.lw(field(this, STATE_HINT));
    if info != 0 && picture != 0 {
        let image = c.lw((info as u32)
            .wrapping_add((player as u32) << 2)
            .wrapping_add(0x10));
        if image != 0 {
            c.sw(field(picture, WIDGET_TEXTURE), image);
            c.sw(field(picture, WIDGET_TEXTURE_FLAGS), 0);
        }
    }
    Ok(())
}

/// `void cFELoadState_SetupResultWidget(cFELoadState* this, cUIText* widget)` (0x247ab0): one
/// text of the result screen, picked by the widget's name hash: the rider's name, the localized
/// rank, five counters of the saved result record, the race time (`mm:ss`) and the score.
pub fn setup_result_widget(c: &mut Cpu, _this: u64, widget: u64) -> Flow {
    let interface1 = interface(c, 1)?;
    let interface2 = interface(c, 2)?;
    let interface3 = interface(c, 3)?;
    let interface8 = interface(c, 8)?;
    let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, 0])?;
    let record = bridge(c, GET_STATS_RECORD, &[interface8, rider])?;
    if is_widget(c, widget, 0x0047_bec8)? {
        let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, 0])?;
        let name = bridge(c, GET_RIDER_NAME, &[interface2, rider])?;
        let name = ascii_string(c, name);
        let text = crate::ui_runtime_support::ui_ascii_to_wide_bytes(&name);
        return crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text);
    }
    if is_widget(c, widget, 0x0047_bed8)? {
        let format = locale_string(c, 0x0047_bc80)?;
        let format = wide_string(c, format);
        let rider = bridge(c, GET_HUMAN_RIDER, &[interface1, 0])?;
        let rank = bridge(c, GET_RANK, &[interface3, rider])?;
        let text = format_wide(c, &format, &[WArg::Int(rank as u32)]);
        return crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text);
    }
    const COUNTERS: [(u64, u32); 5] = [
        (0x0047_bee8, 0x2c),
        (0x0047_bf00, 0x28),
        (0x0047_bf18, 0x18),
        (0x0047_bf30, 0x20),
        (0x0047_bf48, 0x0c),
    ];
    for (name, offset) in COUNTERS {
        if is_widget(c, widget, name)? {
            let value = c.lw(field(record, offset));
            let text = int_text_wide(c, value as u32);
            return crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text);
        }
    }
    if is_widget(c, widget, 0x0047_bf60)? {
        let seconds = FpuF32(c.lw(field(record, 0x48)) as u32).to_i32();
        let (minutes, rest) = (seconds / 60, seconds % 60);
        let text = sprintf_guest_format(
            c,
            0x0047_bf78,
            &[
                Arg::Double(f64::from(minutes as f32)),
                Arg::Double(f64::from(rest as f32)),
            ],
        );
        return crate::text_support::set_string_bytes(c, widget, &text);
    }
    if is_widget(c, widget, 0x0047_bf88)? {
        let value = c.lw(field(record, 0x88));
        let text = int_text_wide(c, value as u32);
        return crate::ui_runtime_support::ui_text_set_wide_string(c, widget, &text);
    }
    Ok(())
}

fn verify_controls(c: &mut Cpu, this: u64) -> Flow {
    let message = find(c, this, 0x004a_2ac0)?;
    if message != 0 {
        let changed = c.lb(field(this, VERIFY_CHANGED)) != 0;
        let text = if changed { 0x0047_b930 } else { 0x0047_b8f8 };
        bridge(c, SET_STRING, &[message, text])?;
    }
    let label = find(c, this, 0x004a_2ac8)?;
    if label != 0 {
        let id = bridge(c, HASH, &[0x0047_b968])?;
        bridge(c, SET_TEXT_ID, &[label, id])?;
    }
    let button = find(c, this, 0x004a_2ad0)?;
    if button != 0 {
        widget_flag(c, button, SET_VISIBLE, 0)?;
        // Reload the table: SetVisible can replace it.
        widget_flag(c, button, SET_ENABLED, 1)?;
    }
    Ok(())
}

pub fn progressive_init(c: &mut Cpu, this: u64) -> Flow {
    create_screen(c, this, 0x004a_2ad8)?;
    verify_controls(c, this)?;
    let ticks = ssx3_game_base::tick::ticks_from_frames60(c, 300);
    c.sw(field(this, VERIFY_COUNTDOWN), u64::from(ticks));
    Ok(())
}

pub fn progressive_on_widget_notify(action: u64) -> u32 {
    if action == 6 {
        0x101
    } else {
        0
    }
}

pub fn hint_init(c: &mut Cpu, this: u64, counter_address: u32) -> Flow {
    create_screen(c, this, 0x0047_bdd8)?;
    let counter = c.lb(counter_address) as i32;
    let mut number = counter.wrapping_add(1);
    if number == 12 {
        let next = (c.lbu(counter_address) as u8).wrapping_add(1);
        c.sb(counter_address, u64::from(next));
        number = i32::from(next as i8).wrapping_add(1);
    }
    // These are the two fixed retail sprintf templates, not a length-limited
    // emulation of the historical 0x40-byte scratch buffers.
    let title = format!("kT_FEHINTTitle{number}");
    let body = format!("kT_FEHINTDES{number}");
    let next = (c.lb(counter_address) as i32).wrapping_add(1) % 15;
    c.sb(counter_address, next as u64);

    let title_widget = find(c, this, 0x0047_be10)?;
    if title_widget != 0 {
        let id = crate::ui_boundaries::str_hash_bytes(title.as_bytes());
        bridge(c, SET_TEXT_ID, &[title_widget, sx(id)])?;
    }
    let body_widget = find(c, this, 0x0047_be20)?;
    if body_widget != 0 {
        let id = crate::ui_boundaries::str_hash_bytes(body.as_bytes());
        bridge(c, SET_TEXT_ID, &[body_widget, sx(id)])?;
    }
    let bitmap = find(c, this, 0x0047_be30)?;
    if bitmap != 0 {
        let hint = c.lw(field(this, STATE_HINT));
        if hint != 0 {
            let texture = c.lw(field(hint, HINT_TEXTURE));
            if texture != 0 {
                c.sw(field(bitmap, WIDGET_TEXTURE), texture);
                c.sw(field(bitmap, WIDGET_TEXTURE_FLAGS), 0);
            }
        }
    }
    Ok(())
}

pub fn progressive_dtor(c: &mut Cpu, this: u64, flags: u64, destructor_context: u64) -> Flow {
    destroy_state(c, this, flags, destructor_context, None)
}

pub fn progressive_update(c: &mut Cpu, this: u64, graphics_slot: u32) -> Flow {
    let countdown = c.lw(field(this, VERIFY_COUNTDOWN)) as u32;
    if countdown != 0 {
        let next = countdown.wrapping_sub(1);
        c.sw(field(this, VERIFY_COUNTDOWN), u64::from(next));
        if next == 0 && c.lb(field(this, VERIFY_CHANGED)) == 0 {
            c.sb(field(this, VERIFY_CHANGED), 1);
            verify_controls(c, this)?;
            let graphics = c.lw(graphics_slot);
            let (receiver, target) = virtual_target(c, graphics, GRAPHICS_VTABLE, SET_ENABLED);
            bridge(c, target, &[receiver, 0, graphics])?;
        }
    }
    bridge(c, STATE_UPDATE, &[this])?;
    Ok(())
}

pub fn progressive_on_widget_action(c: &mut Cpu, this: u64, item: u64, action: u64) -> Flow {
    if item == 0 || action != 5 {
        return Ok(());
    }
    let item_hash = c.lw(field(item, WIDGET_NAME));
    if item_hash != bridge(c, HASH, &[0x004a_2ac8])? {
        return Ok(());
    }
    // Retail constructs the result even when allocation returns null.
    let allocation = bridge(c, ALLOCATE, &[0x248, 0x0047_b978, 0, 0])?;
    let engine = c.lw(field(this, STATE_ENGINE));
    let state = bridge(c, MEM_CARD_CTOR, &[allocation, engine])?;
    let engine = c.lw(field(this, STATE_ENGINE));
    bridge(c, SWITCH_STATE, &[sx(field(engine, 0x18)), state])?;
    Ok(())
}

pub fn global_ctors(c: &mut Cpu) -> Flow {
    bridge(c, STATIC_INIT_DESTRUCT, &[1, 0xffff])?;
    Ok(())
}

pub fn global_dtors(c: &mut Cpu) -> Flow {
    bridge(c, STATIC_INIT_DESTRUCT, &[0, 0xffff])?;
    Ok(())
}

pub fn hint_on_widget_created() {}

pub fn lodge_on_widget_created() {}

fn finish_void(c: &mut Cpu, ra: u64, result: Flow) {
    if result.is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

macro_rules! destructor_adapter {
    ($adapter:ident, $core:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (this, flags, context, ra) = (
                abi::arg64(c, 0),
                abi::arg64(c, 1),
                abi::arg64(c, 3),
                c.g[RA][0],
            );
            let result = $core(c, this, flags, context);
            finish_void(c, ra, result);
        }
    };
}

destructor_adapter!(load_state_dtor_a, load_state_dtor);
destructor_adapter!(lodge_dtor_a, lodge_dtor);
destructor_adapter!(progressive_dtor_a, progressive_dtor);

macro_rules! transition_adapter {
    ($adapter:ident, $core:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (this, slot, ra) = (abi::arg64(c, 0), global(c, 0x2a74), c.g[RA][0]);
            if let Ok(result) = $core(c, this, slot) {
                abi::set_ret(c, result);
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

transition_adapter!(hint_transition_in_a, hint_transition_in);
transition_adapter!(load_transition_in_a, load_transition_in);
transition_adapter!(lodge_transition_in_a, lodge_transition_in);

pub fn load_state_init_a(c: &mut Cpu) {
    let (this, context, ra) = (abi::arg64(c, 0), abi::arg64(c, 3), c.g[RA][0]);
    let result = load_state_init(c, this, context);
    finish_void(c, ra, result);
}

pub fn load_state_on_widget_created_a(c: &mut Cpu) {
    let (this, widget, context, ra) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 3),
        c.g[RA][0],
    );
    let result = load_state_on_widget_created(c, this, widget, context);
    finish_void(c, ra, result);
}

macro_rules! unary_adapter {
    ($adapter:ident, $core:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (this, ra) = (abi::arg64(c, 0), c.g[RA][0]);
            let result = $core(c, this);
            finish_void(c, ra, result);
        }
    };
}

unary_adapter!(lodge_init_a, lodge_init);
unary_adapter!(progressive_init_a, progressive_init);

pub fn hint_init_a(c: &mut Cpu) {
    let (this, counter, ra) = (abi::arg64(c, 0), global(c, -0x4b8), c.g[RA][0]);
    let result = hint_init(c, this, counter);
    finish_void(c, ra, result);
}

pub fn setup_mp_widget_a(c: &mut Cpu) {
    let (widget, context, ra) = (abi::arg64(c, 1), abi::arg64(c, 3), c.g[RA][0]);
    let result = setup_mp_widget(c, widget, context);
    finish_void(c, ra, result);
}

pub fn setup_qp_widget_a(c: &mut Cpu) {
    let (this, widget, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    let result = setup_qp_widget(c, this, widget);
    finish_void(c, ra, result);
}

pub fn update_player_ranking_a(c: &mut Cpu) {
    let (this, player, ra) = (abi::arg64(c, 0), abi::arg64(c, 1) as u8 as i8, c.g[RA][0]);
    let result = update_player_ranking(c, this, player);
    finish_void(c, ra, result);
}

pub fn show_mp_player_stats_a(c: &mut Cpu) {
    let (this, player, ra) = (abi::arg64(c, 0), abi::arg64(c, 1) as u8 as i8, c.g[RA][0]);
    let result = show_mp_player_stats(c, this, player);
    finish_void(c, ra, result);
}

pub fn setup_result_widget_a(c: &mut Cpu) {
    let (this, widget, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    let result = setup_result_widget(c, this, widget);
    finish_void(c, ra, result);
}

macro_rules! comparison_adapter {
    ($adapter:ident, $core:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            let (left, right) = (abi::arg64(c, 0), abi::arg64(c, 1));
            let result = $core(c, left, right);
            c.g[V0][0] = result as i64 as u64;
            abi::ret(c);
        }
    };
}

comparison_adapter!(compare_by_score_a, compare_by_score);
comparison_adapter!(compare_by_time_a, compare_by_time);
comparison_adapter!(compare_standings_a, compare_standings);

pub fn stream_pause_dtor_a(c: &mut Cpu) {
    let (this, flags, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    let result = stream_pause_dtor(c, this, flags);
    finish_void(c, ra, result);
}

pub fn progressive_on_widget_notify_a(c: &mut Cpu) {
    let result = progressive_on_widget_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}

pub fn progressive_update_a(c: &mut Cpu) {
    let (this, slot, ra) = (abi::arg64(c, 0), global(c, 0x2a90), c.g[RA][0]);
    let result = progressive_update(c, this, slot);
    finish_void(c, ra, result);
}

pub fn progressive_on_widget_action_a(c: &mut Cpu) {
    let (this, item, action, ra) = (
        abi::arg64(c, 0),
        abi::arg64(c, 1),
        abi::arg64(c, 2),
        c.g[RA][0],
    );
    let result = progressive_on_widget_action(c, this, item, action);
    finish_void(c, ra, result);
}

pub fn global_ctors_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = global_ctors(c);
    finish_void(c, ra, result);
}

pub fn global_dtors_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = global_dtors(c);
    finish_void(c, ra, result);
}

pub fn hint_on_widget_created_a(c: &mut Cpu) {
    hint_on_widget_created();
    abi::ret(c);
}

pub fn lodge_on_widget_created_a(c: &mut Cpu) {
    lodge_on_widget_created();
    abi::ret(c);
}

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0024_5ae0,
        hint_transition_in_a,
        "cFELoadHintState_TransitionIn",
    ),
    (0x0024_5b58, load_state_dtor_a, "cFELoadState_dtor"),
    (0x0024_5b80, load_state_init_a, "cFELoadState_Init"),
    (
        0x0024_5c60,
        load_transition_in_a,
        "cFELoadState_TransitionIn",
    ),
    (
        0x0024_5cd0,
        load_state_on_widget_created_a,
        "cFELoadState_OnWidgetCreated",
    ),
    (0x0024_5d28, lodge_dtor_a, "cFELoadStateInLodge_dtor"),
    (0x0024_5d50, lodge_init_a, "cFELoadStateInLodge_Init"),
    (
        0x0024_5dc0,
        lodge_transition_in_a,
        "cFELoadStateInLodge_TransitionIn",
    ),
    (
        0x0024_5e30,
        compare_by_score_a,
        "GameModeMan_CompareByScore",
    ),
    (0x0024_5e78, compare_by_time_a, "GameModeMan_CompareByTime"),
    (
        0x0024_5ec0,
        compare_standings_a,
        "GameModeMan_CompareStandings",
    ),
    (0x0024_5f00, stream_pause_dtor_a, "GenericStreamPause_dtor"),
    (
        0x0024_5f50,
        progressive_init_a,
        "cFEStateProgressiveVerifyPS2_Init",
    ),
    (
        0x0024_6268,
        progressive_on_widget_notify_a,
        "cFEStateProgressiveVerifyPS2_OnWidgetNotify",
    ),
    (0x0024_5950, hint_init_a, "cFELoadHintState_Init"),
    (
        0x0024_5f30,
        progressive_dtor_a,
        "cFEStateProgressiveVerifyPS2_dtor",
    ),
    (
        0x0024_6098,
        progressive_update_a,
        "cFEStateProgressiveVerifyPS2_Update",
    ),
    (
        0x0024_61e0,
        progressive_on_widget_action_a,
        "cFEStateProgressiveVerifyPS2_OnWidgetAction",
    ),
    (
        0x0024_6278,
        setup_mp_widget_a,
        "cGameLoadState_SetupMPWidget",
    ),
    (0x0024_7e20, global_ctors_a, "SSXApp_GlobalCtors"),
    (0x0024_7e40, global_dtors_a, "SSXApp_GlobalDtors"),
    (
        0x0024_5b50,
        hint_on_widget_created_a,
        "cFELoadHintState_OnWidgetCreated",
    ),
    (
        0x0024_5db8,
        lodge_on_widget_created_a,
        "cFELoadStateInLodge_OnWidgetCreated",
    ),
    (
        0x0024_64e8,
        setup_qp_widget_a,
        "cGameLoadState_SetupQPWidget",
    ),
    (
        0x0024_6cf8,
        update_player_ranking_a,
        "cGameLoadState_UpdatePlayerRanking",
    ),
    (
        0x0024_72c0,
        show_mp_player_stats_a,
        "cFELoadState_ShowMPPlayerStats",
    ),
    (
        0x0024_7ab0,
        setup_result_widget_a,
        "cFELoadState_SetupResultWidget",
    ),
];

pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0024_5c60,
        load_transition_in_a,
        "cFELoadState_TransitionIn",
    ),
    (
        0x0024_5dc0,
        lodge_transition_in_a,
        "cFELoadStateInLodge_TransitionIn",
    ),
    (
        0x0024_6278,
        setup_mp_widget_a,
        "cGameLoadState_SetupMPWidget",
    ),
    (0x0024_5b58, load_state_dtor_a, "cFELoadState_dtor"),
    (0x0024_5d28, lodge_dtor_a, "cFELoadStateInLodge_dtor"),
    (0x0024_5d50, lodge_init_a, "cFELoadStateInLodge_Init"),
    (
        0x0024_5e30,
        compare_by_score_a,
        "GameModeMan_CompareByScore",
    ),
    (0x0024_5e78, compare_by_time_a, "GameModeMan_CompareByTime"),
    (
        0x0024_5ec0,
        compare_standings_a,
        "GameModeMan_CompareStandings",
    ),
    (0x0024_5f00, stream_pause_dtor_a, "GenericStreamPause_dtor"),
    (
        0x0024_6268,
        progressive_on_widget_notify_a,
        "cFEStateProgressiveVerifyPS2_OnWidgetNotify",
    ),
    (
        0x0024_5f30,
        progressive_dtor_a,
        "cFEStateProgressiveVerifyPS2_dtor",
    ),
    (
        0x0024_61e0,
        progressive_on_widget_action_a,
        "cFEStateProgressiveVerifyPS2_OnWidgetAction",
    ),
    (
        0x0024_5b50,
        hint_on_widget_created_a,
        "cFELoadHintState_OnWidgetCreated",
    ),
    (
        0x0024_5db8,
        lodge_on_widget_created_a,
        "cFELoadStateInLodge_OnWidgetCreated",
    ),
    (
        0x0024_64e8,
        setup_qp_widget_a,
        "cGameLoadState_SetupQPWidget",
    ),
    (
        0x0024_6cf8,
        update_player_ranking_a,
        "cGameLoadState_UpdatePlayerRanking",
    ),
    (
        0x0024_72c0,
        show_mp_player_stats_a,
        "cFELoadState_ShowMPPlayerStats",
    ),
    (
        0x0024_7ab0,
        setup_result_widget_a,
        "cFELoadState_SetupResultWidget",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A2, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const DATA: u32 = 0x0104_0000;
    const GATE: u32 = 0x0104_f000;
    const MAGIC: u32 = 0x4e31_3403;
    const THIS: u32 = DATA + 0x10000;
    const ENGINE: u32 = DATA + 0x11000;
    const ENGINE_B: u32 = DATA + 0x12000;
    const SCREEN: u32 = DATA + 0x13000;
    const SCREEN_B: u32 = DATA + 0x14000;
    const WIDGET: u32 = DATA + 0x15000;
    const WIDGET_B: u32 = DATA + 0x16000;
    const TABLE: u32 = DATA + 0x17000;
    const TABLE_B: u32 = DATA + 0x18000;
    const GRAPHICS: u32 = DATA + 0x19000;
    const GRAPHICS_TABLE: u32 = DATA + 0x1b000;
    const ALLOCATION: u32 = DATA + 0x1c000;
    const CONTROL: u32 = DATA + 0x1d000;
    const ENTRY: u32 = CONTROL;
    const COUNT: u32 = CONTROL + 4;
    const FIND_COUNT: u32 = CONTROL + 8;
    const FIND_MASK: u32 = CONTROL + 12;
    const SCREEN_ANSWER: u32 = CONTROL + 16;
    const ALLOCATION_ANSWER: u32 = CONTROL + 24;
    const UNWIND_AT: u32 = CONTROL + 32;
    const MUTATE: u32 = CONTROL + 36;
    const RESULT: u32 = CONTROL + 40;
    const JOURNAL: u32 = DATA + 0x20000;
    const GRAPHICS_ENABLE: u32 = 0x0037_6578;
    const VISIBLE: u32 = 0x003a_4a88;
    const ENABLED: u32 = 0x003a_4a68;
    const TEXT: u32 = DATA + 0x2c000;
    const OLD_TEXT: u32 = TEXT + 0x400;
    const OLD_TEXT_B: u32 = TEXT + 0x600;
    const OLD_LINES: u32 = TEXT + 0x800;
    const PROGRESS: u32 = DATA + 0x2d000;
    const HINT: u32 = DATA + 0x2e000;
    const LOCALE: u32 = DATA + 0x31000;
    const LOCALE_TABLE: u32 = DATA + 0x31100;
    const LOCALE_TABLE_B: u32 = DATA + 0x31200;
    const LOCALIZED: u32 = DATA + 0x31300;
    const TRACK_NAME: u32 = DATA + 0x31400;
    const PEAK: u32 = CONTROL + 48;
    const LOCALE_ANSWER: u32 = CONTROL + 56;
    const REAL_STRING: u32 = CONTROL + 80;
    const TRACK_NUM: u32 = CONTROL + 88;
    const KIND_ANSWER: u32 = CONTROL + 96;
    const RECORD: u32 = DATA + 0x32000;
    const NAME_TEXT: u32 = DATA + 0x32100;
    const TIME_TEXT: u32 = DATA + 0x32200;
    const TRACK_ANSWER: u32 = CONTROL + 64;
    const LOCALE_GET: u32 = 0x0019_5eb8;
    const DIRTY: u32 = 0x003a_4a08;
    const STYLE: u32 = 0x003a_5e88;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const EA_MEM_FREE: u32 = 0x0031_7e98;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const TEXT_ALLOCATE: u32 = 0x0031_7e30;

    fn wide(pointer: u32, seed: u32) -> u64 {
        u64::from(pointer) | [0, 0x1234_5678_0000_0000, 0xffff_ffff_0000_0000][seed as usize % 3]
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $generated:path, $target:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                if $target == HASH
                    && (difftest::SP - 0x4000..difftest::SP).contains(&(c.g[A0][0] as u32))
                {
                    // Compose the actual hash of the old sprintf's private
                    // output; the owned native side hashes its Rust bytes.
                    return ee::s10::f_00317670__generated(c);
                }
                fake_body(c, $target);
            }
        };
    }

    fake!(get_be, PREV_BE, ee::s01::f_0014dc80__generated, GET_BE);
    fake!(
        get_interface,
        PREV_INTERFACE,
        ee::s01::f_0014dd58__generated,
        GET_INTERFACE
    );
    fake!(hash, PREV_HASH, ee::s10::f_00317670__generated, HASH);
    fake!(
        create,
        PREV_CREATE,
        ee::s13::f_00397cc0__generated,
        CREATE_SCREEN
    );
    fake!(play, PREV_PLAY, ee::s13::f_0039c870__generated, PLAY_SCREEN);
    fake!(
        find_object,
        PREV_FIND,
        ee::s13::f_0039d860__generated,
        FIND_OBJECT
    );
    // `UIText_SetString` is a plain fake, except while `REAL_STRING` is set: the widget tests of
    // the load screen run the real old setter and map its private internals away.
    static PREV_STRING: AtomicUsize = AtomicUsize::new(0);
    fn set_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_STRING, ee::s13::f_003a0c50__generated);
        }
        if c.bus.read32(REAL_STRING) != 0 {
            return ee::s13::f_003a0c50__generated(c);
        }
        fake_body(c, SET_STRING);
    }
    fake!(set_id, PREV_ID, ee::s13::f_003a1000__generated, SET_TEXT_ID);
    fake!(
        state_dtor,
        PREV_DTOR,
        ee::s13::f_0039e390__generated,
        STATE_DTOR
    );
    fake!(
        state_update,
        PREV_UPDATE,
        ee::s13::f_0039e510__generated,
        STATE_UPDATE
    );
    fake!(delete, PREV_DELETE, ee::s10::f_00317e50__generated, DELETE);
    fake!(
        allocate,
        PREV_ALLOCATE,
        ee::s10::f_00317d70__generated,
        ALLOCATE
    );
    fake!(
        memcard,
        PREV_MEMCARD,
        ee::s02::f_00186a08__generated,
        MEM_CARD_CTOR
    );
    fake!(
        switch,
        PREV_SWITCH,
        ee::s13::f_0039f400__generated,
        SWITCH_STATE
    );
    fake!(
        show_mp,
        PREV_SHOW_MP,
        ee::s06::f_002472c0__generated,
        SHOW_MP_STATS
    );
    fake!(
        result_widget,
        PREV_RESULT,
        ee::s06::f_00247ab0__generated,
        RESULT_WIDGET
    );
    fake!(
        static_init,
        PREV_STATIC,
        ee::s06::f_00242eb8__generated,
        STATIC_INIT_DESTRUCT
    );
    fake!(
        visible,
        PREV_VISIBLE,
        ee::s13::f_003a4a88__generated,
        VISIBLE
    );
    fake!(
        enabled,
        PREV_ENABLED,
        ee::s13::f_003a4a68__generated,
        ENABLED
    );
    fake!(
        graphics_enable,
        PREV_GRAPHICS,
        ee::s12::f_00376578__generated,
        GRAPHICS_ENABLE
    );
    fake!(dirty, PREV_DIRTY, ee::s13::f_003a4a08__generated, DIRTY);
    fake!(style, PREV_STYLE, ee::s13::f_003a5e88__generated, STYLE);
    fake!(
        free_allocation,
        PREV_FREE_ALLOCATION,
        ee::s10::f_00317e98__generated,
        EA_MEM_FREE
    );
    fake!(
        count_lines,
        PREV_COUNT_LINES,
        ee::s13::f_003a0b90__generated,
        COUNT_LINES
    );
    fake!(
        text_allocate,
        PREV_TEXT_ALLOCATE,
        ee::s10::f_00317e30__generated,
        TEXT_ALLOCATE
    );
    fake!(
        get_peak,
        PREV_GET_PEAK,
        ee::s01::f_00144c98__generated,
        GET_TRACK_PEAK
    );
    fake!(
        get_track_name,
        PREV_GET_TRACK_NAME,
        ee::s01::f_00144bf0__generated,
        GET_TRACK_NAME
    );
    fake!(
        get_locale,
        PREV_GET_LOCALE,
        ee::s02::f_00195eb8__generated,
        LOCALE_GET
    );
    fake!(
        get_rider,
        PREV_GET_RIDER,
        ee::s01::f_00146e98__generated,
        GET_HUMAN_RIDER
    );
    fake!(
        get_track,
        PREV_GET_TRACK,
        ee::s01::f_00144be0__generated,
        GET_TRACK
    );
    fake!(
        get_kind,
        PREV_GET_KIND,
        ee::s01::f_00144d18__generated,
        GET_TRACK_KIND
    );
    fake!(
        get_rank,
        PREV_GET_RANK,
        ee::s01::f_00148950__generated,
        GET_RANK
    );
    fake!(
        stats_record,
        PREV_STATS_RECORD,
        ee::s01::f_00155270__generated,
        GET_STATS_RECORD
    );
    fake!(
        rider_name,
        PREV_RIDER_NAME,
        ee::s01::f_0014ee58__generated,
        GET_RIDER_NAME
    );
    fake!(
        set_bar,
        PREV_SET_BAR,
        ee::s13::f_0039c428__generated,
        SET_BAR_VALUE
    );
    fake!(
        game_mode_man,
        PREV_GAME_MODE_MAN,
        ee::s06::f_00237cf8__generated,
        GAME_MODE_MAN
    );
    fake!(
        fix_unsigned,
        PREV_FIX_UNSIGNED,
        ee::s15::f_004139f8__generated,
        FIX_UNSIGNED
    );
    fake!(
        min_sec,
        PREV_MIN_SEC,
        ee::s05::f_0020a1a8__generated,
        FORMAT_MIN_SEC
    );
    fake!(
        stat0,
        PREV_STAT0,
        ee::s01::f_001484e0__generated,
        STAT_GETTERS[0]
    );
    fake!(
        stat1,
        PREV_STAT1,
        ee::s01::f_00148680__generated,
        STAT_GETTERS[1]
    );
    fake!(
        stat2,
        PREV_STAT2,
        ee::s01::f_00148410__generated,
        STAT_GETTERS[2]
    );
    fake!(
        stat3,
        PREV_STAT3,
        ee::s01::f_00148750__generated,
        STAT_GETTERS[3]
    );
    fake!(
        stat4,
        PREV_STAT4,
        ee::s01::f_001488f0__generated,
        STAT_GETTERS[4]
    );
    fake!(
        stat5,
        PREV_STAT5,
        ee::s01::f_00148820__generated,
        STAT_GETTERS[5]
    );
    fake!(
        stat6,
        PREV_STAT6,
        ee::s01::f_001485b0__generated,
        STAT_GETTERS[6]
    );

    macro_rules! real {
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

    real!(
        real_format,
        PREV_REAL_FORMAT,
        ee::s08::f_002c27c0__generated
    );
    real!(
        real_vformat,
        PREV_REAL_VFORMAT,
        ee::s14::f_003dc450__generated
    );
    real!(
        real_number,
        PREV_REAL_NUMBER,
        ee::s14::f_003dc148__generated
    );
    real!(real_int, PREV_REAL_INT, ee::s14::f_003dc038__generated);
    real!(real_uint, PREV_REAL_UINT, ee::s14::f_003dbfd8__generated);
    real!(
        real_from_ascii,
        PREV_REAL_FROM_ASCII,
        ee::s14::f_003dbe90__generated
    );
    real!(
        real_length_ascii,
        PREV_REAL_ASCII_LENGTH,
        ee::s15::f_00416810__generated
    );
    real!(
        real_length,
        PREV_REAL_LENGTH,
        ee::s14::f_003dbca0__generated
    );
    real!(real_copy, PREV_REAL_COPY, ee::s14::f_003dbe20__generated);
    real!(real_ncopy, PREV_REAL_NCOPY, ee::s14::f_003dbe40__generated);
    real!(
        real_free_text,
        PREV_REAL_FREE_TEXT,
        ee::s13::f_003a0b38__generated
    );
    real!(
        real_set_wide,
        PREV_REAL_SET_WIDE,
        ee::s13::f_003a0e90__generated
    );
    real!(
        real_set_internal,
        PREV_REAL_SET_INTERNAL,
        ee::s13::f_003a0eb0__generated
    );
    // `sprintf` runs real on the old side; the widget tests (`REAL_STRING` set) fold it, as the
    // typed side formats natively, so its soft-float subtree stays out of the comparison.
    static PREV_REAL_SPRINTF: AtomicUsize = AtomicUsize::new(0);
    fn real_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, &PREV_REAL_SPRINTF, ee::s15::f_00417828__generated);
        }
        if c.bus.read32(REAL_STRING) != 0 {
            return fakes::fold(c, ee::s15::f_00417828__generated);
        }
        ee::s15::f_00417828__generated(c);
    }
    real!(
        real_hash_elf,
        PREV_REAL_HASH_ELF,
        ee::s10::f_00317618__generated
    );
    real!(
        real_memset,
        PREV_REAL_MEMSET,
        ee::s15::f_00416210__generated
    );
    real!(
        real_ustr_copy,
        PREV_REAL_USTR_COPY,
        ee::s08::f_002c2508__generated
    );
    real!(
        real_ustr_from_ascii,
        PREV_REAL_USTR_FROM_ASCII,
        ee::s08::f_002c2540__generated
    );
    real!(
        real_ustr_sprintf,
        PREV_REAL_USTR_SPRINTF,
        ee::s08::f_002c26d0__generated
    );
    real!(
        real_strcpy,
        PREV_REAL_STRCPY,
        ee::s15::f_004166f4__generated
    );
    real!(
        real_extend,
        PREV_REAL_EXTEND,
        ee::s15::f_00413af8__generated
    );

    fn fake_body(c: &mut Cpu, target: u32) {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let float_argument = c.f[12];
        let index = c.bus.read32(COUNT);
        assert!(index < 160);
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x50;
        c.bus.write32(at, target);
        let count = match target {
            GET_BE | GET_INTERFACE | GET_TRACK_PEAK | GET_TRACK_NAME => 0,
            CREATE_SCREEN | ALLOCATE | TEXT_ALLOCATE => 4,
            PLAY_SCREEN => 3,
            STATE_DTOR => 2,
            FIND_OBJECT | SET_STRING | SET_TEXT_ID | MEM_CARD_CTOR | SWITCH_STATE
            | SHOW_MP_STATS | RESULT_WIDGET | STATIC_INIT_DESTRUCT | VISIBLE | ENABLED
            | GRAPHICS_ENABLE | DIRTY | STYLE | LOCALE_GET | GET_HUMAN_RIDER | GET_RANK
            | GET_STATS_RECORD | GET_RIDER_NAME | SET_BAR_VALUE | GET_TRACK_KIND => 2,
            FIX_UNSIGNED | GAME_MODE_MAN => 0,
            target if STAT_GETTERS.contains(&target) => 2,
            _ => 1,
        };
        for (i, &value) in args.iter().take(count).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, value);
        }
        if target == FIX_UNSIGNED {
            // The float argument is the only lane the callee reads.
            c.bus.write32(at + 8, float_argument);
        }
        if target == GET_INTERFACE {
            // a0 and incoming a2 are overwritten before dispatch. a1 is the
            // interface selector; incoming a3 is no-read, but can return live.
            c.bus.write64(at + 8, args[1]);
        }
        if target == STATE_DTOR {
            c.bus.write64(at + 24, args[3]);
            let table = c.bus.read32(THIS + STATE_VTABLE);
            c.bus.write32(at + 32, table);
        }
        if target == EA_MEM_FREE {
            let flags = c.bus.read32(WIDGET + 0xa8);
            let capacity = c.bus.read32(WIDGET + 0xac);
            let string = c.bus.read32(WIDGET + 0xb4);
            c.bus.write32(at + 24, flags);
            c.bus.write32(at + 28, capacity);
            c.bus.write32(at + 32, string);
        }
        if target == COUNT_LINES {
            // The real legacy formatter/copy and the owned native producer must
            // produce the same persistent string, including the terminating NUL.
            let source = c.bus.read32(WIDGET + 0xb4);
            let mut hash = 0u64;
            for i in 0..64 {
                let code = c.bus.read16(source + 2 * i);
                hash = hash.wrapping_mul(65599).wrapping_add(u64::from(code));
                if code == 0 {
                    break;
                }
            }
            c.bus.write64(at + 24, hash);
        }
        fakes::fake_call(c, target);
        let mutation = c.bus.read32(MUTATE) != 0;
        let mut answer = wide(ALLOCATION, index);
        match target {
            GET_BE => answer = wide(ENGINE, index),
            GET_INTERFACE => answer = wide(ENGINE_B, index),
            HASH => {
                answer = sx(crate::ui_boundaries::str_hash(c, args[0] as u32));
                if mutation {
                    c.bus.write32(THIS + STATE_ENGINE, ENGINE_B);
                    c.bus.write32(THIS + STATE_SCREEN, SCREEN_B);
                    c.bus.write8(THIS + VERIFY_CHANGED, (index & 1) as u8);
                    c.bus.write32(WIDGET + WIDGET_NAME, 0xbad0_0000 | index);
                    c.bus.write32(LOCALE + 4, LOCALE_TABLE_B);
                    c.bus.write16(LOCALE_TABLE + 0x20, 20);
                    if matches!(args[0], 0x0047_ba58 | 0x0047_ba68 | 0x0047_ba78) {
                        c.bus.write16(LOCALE_TABLE_B + 0x20, 40);
                    }
                }
            }
            CREATE_SCREEN => answer = c.bus.read64(SCREEN_ANSWER),
            FIND_OBJECT => {
                let i = c.bus.read32(FIND_COUNT);
                c.bus.write32(FIND_COUNT, i + 1);
                answer = if c.bus.read32(FIND_MASK) & (1 << i) == 0 {
                    0
                } else {
                    wide(if i % 2 == 0 { WIDGET } else { WIDGET_B }, i)
                };
            }
            ALLOCATE => {
                answer = c.bus.read64(ALLOCATION_ANSWER);
                if mutation {
                    c.bus.write32(THIS + STATE_ENGINE, ENGINE_B);
                }
            }
            MEM_CARD_CTOR => {
                if mutation {
                    c.bus.write32(THIS + STATE_ENGINE, ENGINE);
                }
            }
            TEXT_ALLOCATE => answer = wide(TEXT, index),
            EA_MEM_FREE if mutation && args[0] as u32 == c.bus.read32(WIDGET + 0xac) => {
                // FreeStrings must reload the text pointer after freeing the
                // line array, not cache it across this external callback.
                c.bus.write32(WIDGET + 0xb4, OLD_TEXT_B);
            }
            COUNT_LINES => answer = 1,
            GET_TRACK_PEAK => answer = c.bus.read64(PEAK),
            LOCALE_GET => answer = c.bus.read64(LOCALE_ANSWER),
            GET_HUMAN_RIDER => answer = u64::from(index % 4),
            GET_RANK => answer = u64::from(index * 7 % 45),
            GET_TRACK => answer = c.bus.read64(TRACK_NUM),
            GET_TRACK_KIND => answer = c.bus.read64(KIND_ANSWER),
            GET_STATS_RECORD => answer = u64::from(RECORD),
            GET_RIDER_NAME => answer = u64::from(NAME_TEXT),
            FORMAT_MIN_SEC => answer = u64::from(TIME_TEXT),
            FIX_UNSIGNED => answer = u64::from(float_argument >> 12),
            target if STAT_GETTERS.contains(&target) => {
                // A signed char result, sign-extended.
                answer = (index as u8).wrapping_mul(37) as i8 as i64 as u64;
            }
            GET_TRACK_NAME => {
                answer = c.bus.read64(TRACK_ANSWER);
                if mutation {
                    c.bus.write16(LOCALIZED, 0x1234);
                    c.bus.write8(TRACK_NAME, 0x80);
                }
            }
            SET_TEXT_ID if mutation => {
                c.bus.write32(THIS + STATE_HINT, HINT + 8);
            }
            VISIBLE if mutation => {
                c.bus.write32(WIDGET + STATE_VTABLE, TABLE_B);
                c.bus.write32(WIDGET_B + STATE_VTABLE, TABLE_B);
            }
            _ => {}
        }
        // Cached backend getters really preserve the forwarded lanes. A no-read
        // proof is not an all-return kill certificate.
        if !matches!(target, GET_BE | GET_INTERFACE) {
            for (i, reg) in [A0, A1, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[reg][0] =
                    fakes::mix(u64::from(target) << 32 ^ u64::from(index) << 8 ^ i as u64);
            }
        }
        c.g[V0][0] = answer;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn install() {
        macro_rules! hook {
            ($slot:path, $fake:ident, $previous:ident) => {
                fakes::hook(addr_of_mut!($slot), $fake, &$previous);
            };
        }
        hook!(ee::s01::OVERRIDE_0014DC80, get_be, PREV_BE);
        hook!(ee::s01::OVERRIDE_0014DD58, get_interface, PREV_INTERFACE);
        hook!(ee::s10::OVERRIDE_00317670, hash, PREV_HASH);
        hook!(ee::s13::OVERRIDE_00397CC0, create, PREV_CREATE);
        hook!(ee::s13::OVERRIDE_0039C870, play, PREV_PLAY);
        hook!(ee::s13::OVERRIDE_0039D860, find_object, PREV_FIND);
        hook!(ee::s13::OVERRIDE_003A0C50, set_string, PREV_STRING);
        hook!(ee::s13::OVERRIDE_003A1000, set_id, PREV_ID);
        hook!(ee::s13::OVERRIDE_0039E390, state_dtor, PREV_DTOR);
        hook!(ee::s13::OVERRIDE_0039E510, state_update, PREV_UPDATE);
        hook!(ee::s10::OVERRIDE_00317E50, delete, PREV_DELETE);
        hook!(ee::s10::OVERRIDE_00317D70, allocate, PREV_ALLOCATE);
        hook!(ee::s02::OVERRIDE_00186A08, memcard, PREV_MEMCARD);
        hook!(ee::s13::OVERRIDE_0039F400, switch, PREV_SWITCH);
        hook!(ee::s06::OVERRIDE_002472C0, show_mp, PREV_SHOW_MP);
        hook!(ee::s06::OVERRIDE_00247AB0, result_widget, PREV_RESULT);
        hook!(ee::s06::OVERRIDE_00242EB8, static_init, PREV_STATIC);
        hook!(ee::s13::OVERRIDE_003A4A88, visible, PREV_VISIBLE);
        hook!(ee::s13::OVERRIDE_003A4A68, enabled, PREV_ENABLED);
        hook!(ee::s12::OVERRIDE_00376578, graphics_enable, PREV_GRAPHICS);
        hook!(ee::s13::OVERRIDE_003A4A08, dirty, PREV_DIRTY);
        hook!(ee::s13::OVERRIDE_003A5E88, style, PREV_STYLE);
        hook!(
            ee::s13::OVERRIDE_003A0B38,
            real_free_text,
            PREV_REAL_FREE_TEXT
        );
        hook!(
            ee::s10::OVERRIDE_00317E98,
            free_allocation,
            PREV_FREE_ALLOCATION
        );
        hook!(ee::s13::OVERRIDE_003A0B90, count_lines, PREV_COUNT_LINES);
        hook!(
            ee::s10::OVERRIDE_00317E30,
            text_allocate,
            PREV_TEXT_ALLOCATE
        );
        hook!(ee::s08::OVERRIDE_002C27C0, real_format, PREV_REAL_FORMAT);
        hook!(ee::s14::OVERRIDE_003DC450, real_vformat, PREV_REAL_VFORMAT);
        hook!(ee::s14::OVERRIDE_003DC148, real_number, PREV_REAL_NUMBER);
        hook!(ee::s14::OVERRIDE_003DC038, real_int, PREV_REAL_INT);
        hook!(ee::s14::OVERRIDE_003DBFD8, real_uint, PREV_REAL_UINT);
        hook!(
            ee::s14::OVERRIDE_003DBE90,
            real_from_ascii,
            PREV_REAL_FROM_ASCII
        );
        hook!(
            ee::s15::OVERRIDE_00416810,
            real_length_ascii,
            PREV_REAL_ASCII_LENGTH
        );
        hook!(ee::s14::OVERRIDE_003DBCA0, real_length, PREV_REAL_LENGTH);
        hook!(ee::s14::OVERRIDE_003DBE20, real_copy, PREV_REAL_COPY);
        hook!(ee::s14::OVERRIDE_003DBE40, real_ncopy, PREV_REAL_NCOPY);
        hook!(
            ee::s13::OVERRIDE_003A0E90,
            real_set_wide,
            PREV_REAL_SET_WIDE
        );
        hook!(
            ee::s13::OVERRIDE_003A0EB0,
            real_set_internal,
            PREV_REAL_SET_INTERNAL
        );
        hook!(ee::s15::OVERRIDE_00417828, real_sprintf, PREV_REAL_SPRINTF);
        hook!(
            ee::s10::OVERRIDE_00317618,
            real_hash_elf,
            PREV_REAL_HASH_ELF
        );
        hook!(ee::s15::OVERRIDE_00416210, real_memset, PREV_REAL_MEMSET);
        hook!(ee::s01::OVERRIDE_00144C98, get_peak, PREV_GET_PEAK);
        hook!(
            ee::s01::OVERRIDE_00144BF0,
            get_track_name,
            PREV_GET_TRACK_NAME
        );
        hook!(ee::s02::OVERRIDE_00195EB8, get_locale, PREV_GET_LOCALE);
        hook!(ee::s01::OVERRIDE_00146E98, get_rider, PREV_GET_RIDER);
        hook!(ee::s01::OVERRIDE_00144BE0, get_track, PREV_GET_TRACK);
        hook!(ee::s01::OVERRIDE_00144D18, get_kind, PREV_GET_KIND);
        hook!(ee::s01::OVERRIDE_00148950, get_rank, PREV_GET_RANK);
        hook!(ee::s01::OVERRIDE_00155270, stats_record, PREV_STATS_RECORD);
        hook!(ee::s01::OVERRIDE_0014EE58, rider_name, PREV_RIDER_NAME);
        hook!(ee::s13::OVERRIDE_0039C428, set_bar, PREV_SET_BAR);
        hook!(
            ee::s06::OVERRIDE_00237CF8,
            game_mode_man,
            PREV_GAME_MODE_MAN
        );
        hook!(ee::s15::OVERRIDE_004139F8, fix_unsigned, PREV_FIX_UNSIGNED);
        hook!(ee::s05::OVERRIDE_0020A1A8, min_sec, PREV_MIN_SEC);
        hook!(ee::s01::OVERRIDE_001484E0, stat0, PREV_STAT0);
        hook!(ee::s01::OVERRIDE_00148680, stat1, PREV_STAT1);
        hook!(ee::s01::OVERRIDE_00148410, stat2, PREV_STAT2);
        hook!(ee::s01::OVERRIDE_00148750, stat3, PREV_STAT3);
        hook!(ee::s01::OVERRIDE_001488F0, stat4, PREV_STAT4);
        hook!(ee::s01::OVERRIDE_00148820, stat5, PREV_STAT5);
        hook!(ee::s01::OVERRIDE_001485B0, stat6, PREV_STAT6);
        hook!(
            ee::s08::OVERRIDE_002C2508,
            real_ustr_copy,
            PREV_REAL_USTR_COPY
        );
        hook!(
            ee::s08::OVERRIDE_002C2540,
            real_ustr_from_ascii,
            PREV_REAL_USTR_FROM_ASCII
        );
        hook!(
            ee::s08::OVERRIDE_002C26D0,
            real_ustr_sprintf,
            PREV_REAL_USTR_SPRINTF
        );
        hook!(ee::s15::OVERRIDE_004166F4, real_strcpy, PREV_REAL_STRCPY);
        hook!(ee::s15::OVERRIDE_00413AF8, real_extend, PREV_REAL_EXTEND);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, u64::from(entry) ^ 0x4e31_3403_0000_0000, 0);
        difftest::elf_image(c);
        install();
        c.pc = entry;
        for offset in (0x10000..0x30000).step_by(4) {
            c.bus.write32(DATA + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ENTRY, entry);
        c.bus
            .write32(UNWIND_AT, if seed < 32 { u32::MAX } else { seed % 12 });
        c.bus.write32(MUTATE, (seed / 16) & 1);
        c.bus.write32(THIS + STATE_ENGINE, ENGINE);
        c.bus.write32(THIS + STATE_SCREEN, SCREEN);
        c.bus.write32(FIND_MASK, seed % 8);
        c.bus.write64(
            SCREEN_ANSWER,
            [0, wide(SCREEN, seed), 0x1_0000_0000][seed as usize % 3],
        );
        c.bus.write64(
            ALLOCATION_ANSWER,
            if seed % 3 == 0 {
                0
            } else {
                wide(ALLOCATION, seed)
            },
        );
        c.bus.write8(NEW_RACE_MODE, (seed % 4) as u8);
        c.bus.write8(THIS + VERIFY_CHANGED, (seed / 8 % 2) as u8);
        c.bus.write32(
            THIS + VERIFY_COUNTDOWN,
            [0, 1, 2, u32::MAX][seed as usize % 4],
        );
        let gp_graphics = global(c, 0x2a90);
        c.bus.write32(gp_graphics, GRAPHICS);
        c.bus.write32(GRAPHICS + GRAPHICS_VTABLE, GRAPHICS_TABLE);
        c.bus.write16(GRAPHICS_TABLE + SET_ENABLED, (-12i16) as u16);
        c.bus
            .write32(GRAPHICS_TABLE + SET_ENABLED + 4, GRAPHICS_ENABLE);
        assert_eq!(c.bus.read32(0x0049_3260 + SET_ENABLED + 4), GRAPHICS_ENABLE);
        for (table, delta) in [(TABLE, 8i16), (TABLE_B, -16)] {
            for (slot, target) in [
                (SET_VISIBLE, VISIBLE),
                (SET_ENABLED, ENABLED),
                (0x28, DIRTY),
                (0xc0, STYLE),
            ] {
                c.bus.write16(table + slot, delta as u16);
                c.bus.write32(table + slot + 4, target);
                assert_eq!(c.bus.read32(0x0049_4588 + slot + 4), target);
            }
        }
        for widget in [WIDGET, WIDGET_B] {
            c.bus.write32(widget + STATE_VTABLE, TABLE);
        }
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(WIDGET, seed + 1);
        c.g[A2][0] = [5, 6, 0, 0x1_0000_0006, u64::MAX][seed as usize % 5];
        c.g[A3][0] = wide(0x8123_4567, seed);
    }

    macro_rules! boundary {
        ($test:ident, $old:path, $new:ident, $entry:expr) => {
            #[test]
            fn $test() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    64,
                    &|c, seed| setup(c, seed, $entry),
                    scalar_map,
                    &[],
                );
            }
        };
    }

    fn dtor_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A1][0] = [0, 1, 2, 3, 0x1_0000_0001, u64::MAX][seed as usize % 6];
    }

    fn scalar_map(_c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let count = match record[0] as u32 {
            GET_TRACK_PEAK | GET_TRACK_NAME => 0,
            HASH | DELETE | FREE_TEXT | EA_MEM_FREE | COUNT_LINES | STATE_UPDATE => 1,
            FIND_OBJECT | SET_STRING | SET_TEXT_ID | VISIBLE | ENABLED | GRAPHICS_ENABLE
            | DIRTY | STYLE | LOCALE_GET | MEM_CARD_CTOR | SWITCH_STATE => 2,
            PLAY_SCREEN => 3,
            CREATE_SCREEN | ALLOCATE | TEXT_ALLOCATE => 4,
            GET_HUMAN_RIDER | GET_RANK | GET_STATS_RECORD | GET_RIDER_NAME | SET_BAR_VALUE
            | GET_TRACK_KIND => 2,
            GET_TRACK | FORMAT_MIN_SEC => 1,
            FIX_UNSIGNED | GAME_MODE_MAN => 0,
            target if STAT_GETTERS.contains(&target) => 2,
            // Do not project backend or opaque continuation bridges.
            _ => return fakes::Map::Keep,
        };
        let mut call = *record;
        call[1 + count..5].fill(0);
        fakes::Map::As(call)
    }

    fn transition_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let stack = |word: u64| (difftest::SP - 0x4000..difftest::SP).contains(&(word as u32));
        match record[0] as u32 {
            // Copies into the producer's private frame, or from it into the
            // owned setter's exact allocation. Other copy contexts stay visible.
            0x003d_be20 | 0x003d_be40
                if stack(record[1]) || record[1] as u32 == TEXT && stack(record[2]) =>
            {
                fakes::Map::Drop(0)
            }
            // These soft-float helpers only read/write private parsed-double
            // structures; the formatter still computes the actual old result.
            0x0041_1b08 if stack(record[1]) => fakes::Map::Drop(0),
            0x0041_1c38 | 0x0041_23e8 if stack(record[1]) && stack(record[2]) => {
                fakes::Map::Drop(0)
            }
            // Dirty/style/FreeStrings/EA_MemFree/allocate/count remain external.
            0x002c_27c0 | 0x003d_c450 | 0x003d_c148 | 0x003d_c038 | 0x003d_bfd8 | 0x003d_be90
            | 0x0041_6810 | 0x003d_bca0 | 0x003a_0e90 | 0x003a_0eb0 | 0x0041_2608 | 0x0041_2550
            | 0x0041_2500 | 0x0041_6210 => fakes::Map::Drop(0),
            _ => scalar_map(c, record),
        }
    }

    fn text_storage_setup(c: &mut Cpu, seed: u32) {
        let mask = seed / 2 % 4;
        c.bus.write32(WIDGET + 0xa8, 3);
        c.bus.write32(
            WIDGET + 0xac,
            if mask & 1 == 0 {
                0
            } else if seed / 8 % 2 == 0 {
                OLD_LINES
            } else {
                OLD_TEXT
            },
        );
        c.bus
            .write32(WIDGET + 0xb4, if mask & 2 == 0 { 0 } else { OLD_TEXT });
        c.bus.write16(WIDGET + 0xb8, 17);
        c.bus.write16(WIDGET + 0xba, 9);
        c.bus.write32(OLD_LINES, OLD_TEXT);
        for pointer in [OLD_TEXT, OLD_TEXT_B] {
            c.bus.write16(pointer, b'O' as u16);
            c.bus.write16(pointer + 2, 0);
        }
    }

    fn transition_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        text_storage_setup(c, seed);
        c.bus.write32(MUTATE, 0);
        c.bus.write32(FIND_MASK, seed & 1);
        c.bus.write32(
            WIDGET + STATE_VTABLE,
            if seed / 22 % 2 == 0 { TABLE } else { TABLE_B },
        );
        let slot = global(c, 0x2a74);
        c.bus.write32(slot, PROGRESS);
        let values = [
            0.0,
            -0.0,
            1.99,
            -1.99,
            99.9,
            100.0,
            -999.0,
            12345.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ];
        c.bus.write32(
            PROGRESS + LOAD_PERCENTAGE,
            values[(seed / 2) as usize % values.len()].to_bits(),
        );
        c.bus
            .write32(UNWIND_AT, if seed < 48 { u32::MAX } else { seed / 4 % 8 });
        assert_eq!(c.bus.read32(0x004a_2bd0), u32::from_le_bytes(*b"%3d%"));
    }

    macro_rules! transition_boundary {
        ($test:ident, $old:path, $new:ident, $entry:expr) => {
            #[test]
            fn $test() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(
                    old,
                    new,
                    80,
                    &|c, seed| transition_setup(c, seed, $entry),
                    transition_map,
                    &[],
                );
            }
        };
    }

    // Missing/found text, positive/negative/truncated/saturating percentages,
    // whole lookup results, signed adjustments, prior/aliased text allocations,
    // and early unwind (including each of the two persistent frees).
    transition_boundary!(
        hint_transition_in_boundary,
        ee::s06::f_00245ae0__generated,
        hint_transition_in_a,
        0x0024_5ae0
    );
    transition_boundary!(
        load_transition_in_boundary,
        ee::s06::f_00245c60__generated,
        load_transition_in_a,
        0x0024_5c60
    );
    transition_boundary!(
        lodge_transition_in_boundary,
        ee::s06::f_00245dc0__generated,
        lodge_transition_in_a,
        0x0024_5dc0
    );

    // Deletion flag clear/set, wide flags/this/context, and unwinding in the base.
    #[test]
    fn load_state_dtor_boundary() {
        fakes::boundary(
            ee::s06::f_00245b58__generated,
            load_state_dtor_a,
            64,
            &|c, seed| dtor_setup(c, seed, 0x0024_5b58),
        );
    }

    // MP/non-MP, null/noncanonical-wide screen, captured engine, both stat calls,
    // callbacks that replace live fields, and unwind at every call index.
    boundary!(
        load_state_init_boundary,
        ee::s06::f_00245b80__generated,
        load_state_init_a,
        0x0024_5b80
    );
    boundary!(
        load_state_on_widget_created_boundary,
        ee::s06::f_00245cd0__generated,
        load_state_on_widget_created_a,
        0x0024_5cd0
    );

    #[test]
    fn lodge_dtor_boundary() {
        fakes::boundary(
            ee::s06::f_00245d28__generated,
            lodge_dtor_a,
            64,
            &|c, seed| dtor_setup(c, seed, 0x0024_5d28),
        );
    }

    boundary!(
        lodge_init_boundary,
        ee::s06::f_00245d50__generated,
        lodge_init_a,
        0x0024_5d50
    );

    fn compare_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(if seed % 7 == 0 { THIS } else { THIS + 4 }, seed + 1);
        c.bus.write32(THIS, 0);
        c.bus.write32(THIS + 4, 1);
        let values = [0, 1, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff];
        for table in [SORT_VALUES, SORT_STANDINGS] {
            c.bus.write32(table, values[seed as usize % 5]);
            c.bus.write32(table + 4, values[(seed / 5) as usize % 5]);
        }
    }

    macro_rules! result_boundary {
        ($test:ident, $old:path, $new:ident, $entry:expr, $setup:ident) => {
            #[test]
            fn $test() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(
                    old,
                    new,
                    64,
                    &|c, seed| $setup(c, seed, $entry),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    // Ties, both orderings, signed extrema, sltu's sign-extension discontinuity,
    // and aliased index pointers. The whole returned v0 is compared.
    result_boundary!(
        compare_by_score_boundary,
        ee::s06::f_00245e30__generated,
        compare_by_score_a,
        0x0024_5e30,
        compare_setup
    );
    result_boundary!(
        compare_by_time_boundary,
        ee::s06::f_00245e78__generated,
        compare_by_time_a,
        0x0024_5e78,
        compare_setup
    );
    result_boundary!(
        compare_standings_boundary,
        ee::s06::f_00245ec0__generated,
        compare_standings_a,
        0x0024_5ec0,
        compare_setup
    );

    #[test]
    fn stream_pause_dtor_boundary() {
        fakes::boundary(
            ee::s06::f_00245f00__generated,
            stream_pause_dtor_a,
            64,
            &|c, seed| dtor_setup(c, seed, 0x0024_5f00),
        );
    }

    // All eight combinations of optional message/label/button; both mode strings;
    // callback table/engine/screen/mode replacement; creation failure and unwinds.
    boundary!(
        progressive_init_boundary,
        ee::s06::f_00245f50__generated,
        progressive_init_a,
        0x0024_5f50
    );

    fn hint_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let target = record[0] as u32;
        if target == HASH && (difftest::SP - 0x4000..difftest::SP).contains(&(record[1] as u32)) {
            return fakes::Map::Drop(0);
        }
        match target {
            // The real old newlib producer remains the oracle. Its private
            // FILE, va_list, digit conversion and stack copies are internal;
            // no text callback, persistent allocation or setter is dropped.
            0x0031_7618 | 0x0041_7828 | 0x0041_b658 | 0x0041_b728 | 0x0041_ca70 | 0x0041_8958
            | 0x0041_6810 | 0x0041_605c | 0x0041_c788 | 0x0041_c938 | 0x0041_ec70 | 0x0041_65a8 => {
                fakes::Map::Drop(0)
            }
            // __umoddi3/__udivdi3 are the fixed decimal producer's pure
            // arithmetic leaves: no guest calls or persistent RAM writes.
            0x0042_dad8 | 0x0041_1538 if c.bus.read32(ENTRY) == 0x0024_5950 => fakes::Map::Drop(0),
            _ => scalar_map(c, record),
        }
    }

    // Counter skip-at-11, modulo-15 wrap, negative/overflow byte values; all
    // optional title/body/bitmap combinations; null hint/texture; aliases and
    // callback replacement of the live screen/hint fields; creation failure.
    #[test]
    fn hint_init_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_00245950__generated,
            hint_init_a,
            128,
            &|c, seed| {
                setup(c, seed, 0x0024_5950);
                let counter = global(c, -0x4b8);
                c.bus.write8(
                    counter,
                    [0, 10, 11, 12, 14, 15, 127, 128, 254, 255][(seed / 8) as usize % 10],
                );
                c.bus.write32(FIND_MASK, seed % 8);
                let hint = match seed / 24 % 3 {
                    0 => 0,
                    1 => HINT,
                    _ => WIDGET + 0x68,
                };
                c.bus.write32(THIS + STATE_HINT, hint);
                c.bus.write32(
                    HINT + HINT_TEXTURE,
                    if seed / 8 % 3 == 0 { 0 } else { 0x8123_4567 },
                );
                c.bus.write32(WIDGET + WIDGET_TEXTURE, 0x8012_3456);
                c.bus
                    .write32(UNWIND_AT, if seed < 80 { u32::MAX } else { seed % 8 });
                assert_eq!(c.bus.read32(0x0047_bde8), u32::from_le_bytes(*b"kT_F"));
            },
            hint_map,
            &[],
        );
    }

    // Three peaks plus out-of-range/wide answers, all seven modes plus signed
    // out-of-range values, matching/missing ids, callback string/table changes,
    // non-ASCII bytes, adjusted receivers, and early unwind.
    #[test]
    fn setup_mp_widget_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_00246278__generated,
            setup_mp_widget_a,
            160,
            &|c, seed| {
                setup(c, seed, 0x0024_6278);
                text_storage_setup(c, seed);
                c.bus.write32(FIND_MASK, 1);
                c.bus.write32(MUTATE, (seed / 4) & 1);
                c.bus.write32(
                    WIDGET + STATE_VTABLE,
                    if seed / 6 & 1 == 0 { TABLE } else { TABLE_B },
                );
                let app = global(c, -0x848);
                c.bus.write32(app, ENGINE);
                c.bus.write32(ENGINE + 0x8c, LOCALE);
                c.bus.write32(LOCALE + 4, LOCALE_TABLE);
                for (table, delta) in [(LOCALE_TABLE, -12i16), (LOCALE_TABLE_B, 24)] {
                    c.bus.write16(table + 0x20, delta as u16);
                    c.bus.write32(table + 0x24, LOCALE_GET);
                }
                assert_eq!(c.bus.read32(0x0046_bf98 + 0x24), LOCALE_GET);
                for (i, code) in [b'P' as u16, 0x3042, 0].into_iter().enumerate() {
                    c.bus.write16(LOCALIZED + 2 * i as u32, code);
                }
                for (i, byte) in [b'T', 0x80, 0xff, 0].into_iter().enumerate() {
                    c.bus.write8(TRACK_NAME + i as u32, byte);
                }
                c.bus.write64(
                    LOCALE_ANSWER,
                    [
                        u64::from(LOCALIZED),
                        0,
                        0x1_0000_0000,
                        wide(LOCALIZED, seed),
                    ][(seed / 2) as usize % 4],
                );
                c.bus.write64(
                    TRACK_ANSWER,
                    [
                        u64::from(TRACK_NAME),
                        0,
                        0x1_0000_0000,
                        wide(TRACK_NAME, seed),
                    ][(seed / 2 + 1) as usize % 4],
                );
                if seed == 0 {
                    c.bus.write16(LOCALIZED, 0);
                }
                if seed == 24 {
                    c.bus.write64(TRACK_ANSWER, u64::from(TRACK_NAME));
                    c.bus.write8(TRACK_NAME, 0);
                }
                c.bus.write64(
                    PEAK,
                    [0, 1, 2, 3, u64::MAX, 0x1_0000_0000][(seed / 2) as usize % 6],
                );
                let mode = (seed / 12) % 9;
                c.bus
                    .write8(0x0053_5c10, if mode == 8 { 255 } else { mode as u8 });
                let name = if seed < 36 {
                    0x0047_ba48
                } else {
                    [
                        0x0047_ba88,
                        0x0047_baa0,
                        0x0047_bab0,
                        0x0047_bac0,
                        0x0047_ba88,
                        0x0047_bad0,
                        0x0047_bad0,
                        0,
                        0,
                    ][mode as usize]
                };
                let hash = if name == 0 {
                    0
                } else {
                    crate::ui_boundaries::str_hash(c, name)
                };
                c.bus.write32(WIDGET + WIDGET_NAME, hash ^ (seed & 1));
                c.bus
                    .write32(UNWIND_AT, if seed < 112 { u32::MAX } else { seed % 9 });
            },
            transition_map,
            &[],
        );
    }

    result_boundary!(
        progressive_on_widget_notify_boundary,
        ee::s06::f_00246268__generated,
        progressive_on_widget_notify_a,
        0x0024_6268,
        setup
    );

    #[test]
    fn progressive_dtor_boundary() {
        fakes::boundary(
            ee::s06::f_00245f30__generated,
            progressive_dtor_a,
            64,
            &|c, seed| dtor_setup(c, seed, 0x0024_5f30),
        );
    }

    // Zero/counting/expiry/already-changed, signed countdown wrap, every optional
    // widget, callback mode changes, graphics virtual call, and early unwind.
    #[test]
    fn progressive_update_boundary() {
        fakes::boundary(
            ee::s06::f_00246098__generated,
            progressive_update_a,
            160,
            &|c, seed| {
                setup(c, seed, 0x0024_6098);
                c.bus.write32(
                    THIS + VERIFY_COUNTDOWN,
                    [0, 1, 2, u32::MAX][seed as usize % 4],
                );
                c.bus.write32(FIND_MASK, (seed / 4) % 8);
                c.bus.write8(THIS + VERIFY_CHANGED, (seed / 32 % 2) as u8);
                c.bus.write32(
                    UNWIND_AT,
                    if seed < 96 { u32::MAX } else { (seed / 4) % 12 },
                );
            },
        );
    }

    // Null item, other/full-width action, unequal/equal hash, null allocation,
    // wide constructor result, and engine rereads after allocator/constructor.
    #[test]
    fn progressive_on_widget_action_boundary() {
        fakes::boundary(
            ee::s06::f_002461e0__generated,
            progressive_on_widget_action_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x0024_61e0);
                c.g[A1][0] = if seed % 8 == 0 { 0 } else { wide(WIDGET, seed) };
                c.g[A2][0] = [5, 5, 7, 0x1_0000_0005][seed as usize % 4];
                let hash = crate::ui_boundaries::str_hash(c, 0x004a_2ac8);
                c.bus
                    .write32(WIDGET + WIDGET_NAME, hash ^ u32::from(seed % 5 == 0));
                c.bus
                    .write32(UNWIND_AT, if seed < 48 { u32::MAX } else { seed % 4 });
            },
        );
    }

    boundary!(
        global_ctors_boundary,
        ee::s06::f_00247e20__generated,
        global_ctors_a,
        0x0024_7e20
    );
    boundary!(
        global_dtors_boundary,
        ee::s06::f_00247e40__generated,
        global_dtors_a,
        0x0024_7e40
    );

    #[test]
    fn hint_on_widget_created_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_00245b50__generated,
            hint_on_widget_created_a,
            16,
            &|c, seed| setup(c, seed, 0x0024_5b50),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn lodge_on_widget_created_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_00245db8__generated,
            lodge_on_widget_created_a,
            16,
            &|c, seed| setup(c, seed, 0x0024_5db8),
            fakes::kernel_map,
            &[],
        );
    }

    // --- The race load-screen widgets (cluster n47) ---------------------------------------------

    /// The old frame's private text producers and consumers: the typed side formats natively, so
    /// their records (and the newlib/soft-float internals of the real producers) are dropped. The
    /// backend getters are compared by their real arguments only (the old body clobbers the
    /// other lanes before the first call).
    fn widget_map(c: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        let target = record[0] as u32;
        let stack = |word: u64| (difftest::SP - 0x4000..difftest::SP).contains(&(word as u32));
        match target {
            GET_BE => {
                let mut call = *record;
                call[1..5].fill(0);
                return fakes::Map::As(call);
            }
            GET_INTERFACE => {
                let mut call = *record;
                call[3..5].fill(0);
                return fakes::Map::As(call);
            }
            HASH if stack(record[1]) => return fakes::Map::Drop(0),
            0x002c_2508 | 0x002c_2540 | 0x002c_26d0 | 0x0041_66f4 | 0x0041_3af8 | 0x0041_7828
            | 0x0041_3068 | 0x0041_2778 | 0x003a_0c50 | 0x003a_0c70 | 0x0039_7ad8 | 0x0031_7618
            | 0x0041_b658 | 0x0041_b728 | 0x0041_ca70 | 0x0041_8958 | 0x0041_605c | 0x0041_c788
            | 0x0041_c938 | 0x0041_ec70 | 0x0041_65a8 | 0x0042_dad8 | 0x0041_1538 => {
                return fakes::Map::Drop(0)
            }
            _ => {}
        }
        // The dirty/style setters read no `a2`/`a3`.
        if matches!(target, DIRTY | STYLE) {
            let mut call = *record;
            call[3..5].fill(0);
            return fakes::Map::As(no_floats(call));
        }
        match transition_map(c, record) {
            fakes::Map::Keep => fakes::Map::As(no_floats(*record)),
            fakes::Map::As(call) => fakes::Map::As(no_floats(call)),
            other => other,
        }
    }

    /// `FixUnsigned` is the only callee on these paths that takes a float (`f12`, the seconds);
    /// every other callee reads none, so the stale `f12`/`f13` the old body's real text and
    /// float code leave (and the typed side's own) are not arguments.
    fn no_floats(mut call: [u64; 7]) -> [u64; 7] {
        if call[0] as u32 != FIX_UNSIGNED {
            call[5] = 0;
            call[6] = 0;
        }
        call
    }

    /// The world, the locale chain, the rider and result tables and the backend state shared by
    /// the four widget tests (`bits` is a seed-derived word whose bits pick the flags).
    fn widget_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        text_storage_setup(c, seed);
        let bits = seed.wrapping_mul(0x9e37_79b1) >> 8;
        c.bus.write32(REAL_STRING, 1);
        c.bus.write32(MUTATE, u32::from(seed % 5 == 4));
        c.bus.write32(FIND_MASK, seed.wrapping_mul(0x9e37_79b1) | 3);
        c.bus.write32(
            WIDGET + STATE_VTABLE,
            if seed / 7 % 2 == 0 { TABLE } else { TABLE_B },
        );
        let app = global(c, -0x848);
        c.bus.write32(app, ENGINE);
        c.bus.write32(ENGINE + 0x8c, LOCALE);
        c.bus.write32(ENGINE + WORLD_BACKEND, ENGINE_B);
        c.bus.write32(LOCALE + 4, LOCALE_TABLE);
        for (table, delta) in [(LOCALE_TABLE, -12i16), (LOCALE_TABLE_B, 24)] {
            c.bus.write16(table + 0x20, delta as u16);
            c.bus.write32(table + 0x24, LOCALE_GET);
        }
        // "L%d": the localized strings double as the numeric formats.
        for (i, code) in [b'L' as u16, b'%' as u16, b'd' as u16, 0]
            .into_iter()
            .enumerate()
        {
            c.bus.write16(LOCALIZED + 2 * i as u32, code);
        }
        c.bus.write64(LOCALE_ANSWER, u64::from(LOCALIZED));
        for (i, byte) in [b'T', 0x80, 0xff, 0].into_iter().enumerate() {
            c.bus.write8(TRACK_NAME + i as u32, byte);
        }
        c.bus.write64(TRACK_ANSWER, u64::from(TRACK_NAME));
        for (i, &byte) in b"Rider\0".iter().enumerate() {
            c.bus.write8(NAME_TEXT + i as u32, byte);
        }
        for (i, &byte) in b"01:02\0".iter().enumerate() {
            c.bus.write8(TIME_TEXT + i as u32, byte);
        }
        for (offset, value) in [
            (0xc, 3u32),
            (0x14, 5),
            (0x18, 7),
            (0x20, 11),
            (0x28, 13),
            (0x2c, 17),
            (0x88, 123_456),
        ] {
            c.bus.write32(RECORD + offset, value ^ (seed & 0x7f0));
        }
        let seconds = [0.0f32, 59.9, 61.0, 3725.5, -5.0, 1.0e12, f32::NAN];
        c.bus.write32(
            RECORD + 0x48,
            seconds[(seed / 3) as usize % seconds.len()].to_bits(),
        );
        // Per-player pictures (`this->hint->image[player]`, player a signed byte).
        c.bus
            .write32(THIS + STATE_HINT, if seed % 3 == 0 { 0 } else { HINT });
        for k in -130i32..130 {
            let at = (HINT as i32 + 0x10 + 4 * k) as u32;
            c.bus.write32(
                at,
                if k % 3 == 0 {
                    0
                } else {
                    0x8123_4000 + k as u32
                },
            );
            let at = (RANK_BY_PLAYER as i32 + 4 * k) as u32;
            c.bus.write32(at, (k as u32) ^ bits);
        }
        // The network state and the rider tables.
        let net_host = global(c, NET_HOST_POINTER_OFFSET);
        c.bus.write32(net_host, bits & 1);
        c.bus.write32(NET_STATE + 4, (bits >> 1) & 1);
        c.bus.write32(NET_STATE, (bits >> 2) & 1);
        c.bus.write32(NET_STATE + 8, (bits >> 4) & 1);
        c.bus.write32(NET_STATE + 12, (bits >> 3) & 1);
        for i in 0..7u32 {
            c.bus
                .write8(NET_STATS + i, (bits >> (i * 3)) as u8 ^ (seed as u8));
        }
        for i in 0..4u32 {
            c.bus.write32(
                RIDER_RECORDS + 12 * i,
                ((bits >> (5 + i)) & 1) << 1 | (bits & 0x30),
            );
            c.bus.write32(
                SORT_VALUES + 4 * i,
                [0, 216_000, 0xffff_fff0, 12_345 + seed][((bits >> i) & 3) as usize],
            );
        }
        c.bus
            .write64(TRACK_NUM, [0u64, 3, 16, 7, 1][(seed / 5) as usize % 5]);
        c.bus.write64(
            KIND_ANSWER,
            [0u64, 1, 2, 3, u64::MAX][(seed / 9) as usize % 5],
        );
        c.bus
            .write32(UNWIND_AT, if seed < 160 { u32::MAX } else { seed % 14 });
    }

    fn widget_id(c: &mut Cpu, key: u32) {
        let id = if key == 0 {
            0x1234_5678
        } else {
            crate::ui_boundaries::str_hash(c, key)
        };
        c.bus.write32(WIDGET + WIDGET_NAME, id);
    }

    // Every widget of the quick-play screen (21 names, one that is none), each with the game
    // mode / location kind / peak that reaches it (three seeds in four; the others take
    // arbitrary values, including out-of-range modes and kinds), the three peaks plus
    // out-of-range ones, null and non-ASCII strings, the hint with and without texture, the
    // rider flag, and early unwinds at every callee. The track index stays inside the tables:
    // the old body read the neighbouring stack for any other.
    #[test]
    fn setup_qp_widget_boundary() {
        const CASES: [(u32, i8, u64); 21] = [
            (0x0047_bb70, 0, 0),
            (0x0047_bb80, 4, 0),
            (0x0047_bb98, 1, 0),
            (0x0047_bba8, 2, 0),
            (0x0047_bbb8, 3, 0),
            (0x0047_bbc8, 6, 0),
            (0x004a_2be0, 0, 0),
            (0x004a_2be8, 1, 0),
            (0x004a_2bf0, 2, 0),
            (0x004a_2bf8, 3, 0),
            (0x0047_bbd8, 5, 0),
            (0x0047_bbe8, 6, 0),
            (0x004a_2c00, 4, 0),
            (0x0047_bbf8, 4, 1),
            (0x0047_bc08, 4, 2),
            (0x0047_bc18, 4, 3),
            (0x0047_bc48, 7, 3),
            (0x0047_bc60, 8, 3),
            (0x0047_bc70, -1, 5),
            (0x004a_2c08, 100, 9),
            (0, 3, 3),
        ];
        fakes::boundary_mapped(
            ee::s06::f_002464e8__generated,
            setup_qp_widget_a,
            256,
            &|c, seed| {
                widget_setup(c, seed, 0x0024_64e8);
                let (key, mode, kind) = CASES[seed as usize % CASES.len()];
                widget_id(c, key);
                let good = (seed / 21) % 4 != 0;
                let mode = if good { mode } else { (seed / 3) as i8 };
                c.bus.write8(GAME_MODE, mode as u8);
                let kind = if good {
                    kind
                } else {
                    [0, 1, 2, 3, u64::MAX][(seed / 5) as usize % 5]
                };
                c.bus.write64(KIND_ANSWER, kind);
                c.bus.write64(
                    PEAK,
                    [0u64, 1, 2, 3, u64::MAX, 0x1_0000_0000][(seed / 21) as usize % 6],
                );
                c.bus.write64(
                    TRACK_ANSWER,
                    [u64::from(TRACK_NAME), 0, u64::from(TRACK_NAME)][(seed / 4) as usize % 3],
                );
                c.bus.write64(
                    LOCALE_ANSWER,
                    [u64::from(LOCALIZED), 0, u64::from(LOCALIZED)][(seed / 8) as usize % 3],
                );
                c.bus.write32(
                    HINT + HINT_TEXTURE,
                    if seed % 6 < 2 { 0 } else { 0x8123_4567 },
                );
            },
            widget_map,
            &[],
        );
    }

    // Player 0, 1, 2, -1, -128, 127 and a wide register; a mode other than 2 (nothing happens);
    // network and host flags, ranked and unranked riders (the five/forty/rank-8/sum branches and
    // the seven getters), found and missing labels, bars and pictures, null and present
    // picture textures, signed statistic values, and early unwinds.
    #[test]
    fn update_player_ranking_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_00246cf8__generated,
            update_player_ranking_a,
            256,
            &|c, seed| {
                widget_setup(c, seed, 0x0024_6cf8);
                c.g[A1][0] = [
                    0u64,
                    1,
                    2,
                    0xff,
                    0x80,
                    0x7f,
                    0x1_0000_0001,
                    0xdead_beef_0000_0001,
                ][seed as usize % 8];
                c.bus
                    .write8(NEW_RACE_MODE, if seed % 16 == 15 { 0 } else { 2 });
                c.bus.write32(MUTATE, u32::from(seed % 7 == 6));
            },
            widget_map,
            &[],
        );
    }

    // Player 0, 1, 2, -1, -128, 127 and a wide register; the network flags that swap the player
    // and the rank-8 case; time mode (0 and 5, with the unsigned-to-float step for scores of
    // 2^31 and up) and score mode (every other value); found and missing widgets; a missing
    // picture table; and early unwinds.
    #[test]
    fn show_mp_player_stats_boundary() {
        fakes::boundary_mapped(
            ee::s06::f_002472c0__generated,
            show_mp_player_stats_a,
            256,
            &|c, seed| {
                widget_setup(c, seed, 0x0024_72c0);
                c.g[A1][0] = [
                    0u64,
                    1,
                    2,
                    0xff,
                    0x80,
                    0x7f,
                    0x1_0000_0001,
                    0xdead_beef_0000_0001,
                ][seed as usize % 8];
                c.bus.write8(
                    GAME_MODE,
                    [0u8, 5, 1, 3, 255, 6, 2, 0][(seed / 8) as usize % 8],
                );
                c.bus.write32(MUTATE, u32::from(seed % 7 == 6));
            },
            widget_map,
            &[],
        );
    }

    // Every widget of the result screen (nine names and one that is none); the time arm with
    // zero, fractional, over-a-minute, negative, huge and NaN seconds; a missing hint is not
    // part of this function.
    #[test]
    fn setup_result_widget_boundary() {
        const KEYS: [u32; 10] = [
            0x0047_bec8,
            0x0047_bed8,
            0x0047_bee8,
            0x0047_bf00,
            0x0047_bf18,
            0x0047_bf30,
            0x0047_bf48,
            0x0047_bf60,
            0x0047_bf88,
            0,
        ];
        fakes::boundary_mapped(
            ee::s06::f_00247ab0__generated,
            setup_result_widget_a,
            320,
            &|c, seed| {
                widget_setup(c, seed, 0x0024_7ab0);
                widget_id(c, KEYS[seed as usize % KEYS.len()]);
                c.bus.write32(MUTATE, u32::from(seed % 13 == 12));
            },
            widget_map,
            // The old real `vsprintf`'s float digit buffer: the owned formatter does not use it.
            &[0x0052_adf0..0x0052_afa0],
        );
    }
}
