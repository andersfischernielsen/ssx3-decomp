//! Load-screen lifecycle and the progressive-display confirmation popup.
//!
//! Registration is deliberately deferred until the n14 boundary/argument audit.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, A1, A3, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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
];

pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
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
    fake!(
        set_string,
        PREV_STRING,
        ee::s13::f_003a0c50__generated,
        SET_STRING
    );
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
    real!(
        real_sprintf,
        PREV_REAL_SPRINTF,
        ee::s15::f_00417828__generated
    );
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

    fn fake_body(c: &mut Cpu, target: u32) {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let index = c.bus.read32(COUNT);
        assert!(index < 64);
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
            | GRAPHICS_ENABLE | DIRTY | STYLE | LOCALE_GET => 2,
            _ => 1,
        };
        for (i, &value) in args.iter().take(count).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, value);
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
}
