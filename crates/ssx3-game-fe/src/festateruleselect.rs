//! Rule-selection state and bragging-rights rows over the live UI layout.
//!
//! Candidates are deliberately separate from installation.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::widget_support::UiColor;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const STATE_RULES: u32 = 0x48;
const STATE_ROW_COUNT: u32 = 0x50;
const STATE_DEPENDENCIES: u32 = 0x51;
const OBJECT_VTABLE: u32 = 8;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_ID: u32 = 0x18;
const OBJECT_HASH: u32 = 0x38;
const OBJECT_POPUP: u32 = 0x7c;
const OBJECT_TEXT_COLOR: u32 = 0x88;
const OBJECT_SELECTED_ROW: u32 = 0x95;
const ROW_ITEMS: u32 = 8;
const ROW_VISIBLE: u32 = 0x28;
const ROW_MASK: u32 = 0x2c;
const ROW_VTABLE: u32 = 0x30;
const ROW_STRIDE: u32 = 0x34;
const BRAGGING_ROWS: u32 = 0x6d0;
const ROW_METHODS: u32 = 0x0046_b078;
const BRAGGING_METHODS: u32 = 0x0046_af68;
const RULE_FLAGS: u32 = 0x0053_08b8;
const RULE_EXTRA_FLAGS: u32 = RULE_FLAGS + 0x18;
const RULE_VALUE: u32 = RULE_FLAGS + 0x1c;
const EVENT_TYPE: u32 = 0x0053_5c12;
const RULE_DEPENDENCY_TABLE: u32 = 0x0044_10c8;
const RULE_HELP_TABLE: u32 = 0x0044_1058;
const ROW_COLOR: u32 = 0x004c_66c8;
const SET_STATIC_SLOT: u32 = 0x40;
const SET_VISIBLE_SLOT: u32 = 0x48;
const LIST_STYLE_SLOT: u32 = 0xc0;
const TEXT_STYLE_SLOT: u32 = 0xc8;

const HASH: u32 = 0x0031_7670;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const PLAY_FRAME: u32 = 0x0039_c870;
const LOOKUP_FRAME: u32 = 0x0039_c778;
const SWITCH_STATE: u32 = 0x0039_f400;
const SWITCH_IMMEDIATE: u32 = 0x0039_f320;
const MEMSET: u32 = 0x003e_6448;
const ALLOCATE: u32 = 0x0031_7d70;
const OPTIONS_CTOR: u32 = 0x0018_87a0;
const SELECTED_VALUE: u32 = 0x0039_a738;
const SET_RULE: u32 = 0x0019_2088;
const APPLY_DEPENDENCIES: u32 = 0x0019_2380;
const UPDATE_VISIBILITY: u32 = 0x0019_2488;
const FILL_RULES: u32 = 0x0019_13b8;
const SET_TEXT: u32 = 0x003a_1000;
const LIST_CLEAR: u32 = 0x0039_a670;
const LIST_ADD_ID: u32 = 0x0039_a568;
const LIST_ADD_ASCII: u32 = 0x0039_a3f8;
const LIST_SET_SELECTION: u32 = 0x0039_a7a8;
const GET_RULE_VALUE: u32 = 0x0019_2240;
const RULE_KIND_TABLE: u32 = 0x0044_1008;
const RULE_TEXT_TABLE: u32 = 0x0044_1018;
const INIT_ROWS: u32 = 0x0019_26f0;
const ROW_ENABLED: u32 = 0x0019_2948;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

// Only genuine preparations are written. A bridge does not turn an omitted
// lane into zero, or pretend a no-read callee kills it on return.
fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (i, &argument) in arguments.iter().enumerate() {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, table_offset: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, table_offset)) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

fn object_flag(c: &mut Cpu, object: u64, slot: u32, value: u64) -> Flow {
    let (adjusted, target) = virtual_target(c, object, OBJECT_VTABLE, slot);
    call(c, target, &[adjusted, value])?;
    Ok(())
}

fn flow_state(c: &mut Cpu, this: u64, widget: u64, slot: u32) -> Result<u64, Unwound> {
    let engine = c.lw(field(this, STATE_ENGINE));
    let id = c.lw(field(widget, OBJECT_ID));
    let owner = c.lw(engine as u32);
    let (adjusted, target) = virtual_target(c, owner, 4, slot);
    call(c, target, &[adjusted, this, id, owner])
}

pub fn on_widget_action(c: &mut Cpu, this: u64, widget: u64, action: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match action {
        5 | 6 => {
            if action == 5 {
                let popup = c.lw(field(widget, OBJECT_POPUP));
                if c.lw(field(popup, OBJECT_ID)) != 0 {
                    return Ok(());
                }
            }
            let next = flow_state(c, this, widget, if action == 5 { 0x20 } else { 0x28 })?;
            if next != 0 {
                let engine = c.lw(field(this, STATE_ENGINE));
                call(c, SWITCH_STATE, &[sx(field(engine, 0x18)), next])?;
            }
            if action == 6 {
                call(c, MEMSET, &[RULE_FLAGS as u64, 0, 0x20])?;
            }
        }
        7 => {
            let allocation = call(c, ALLOCATE, &[0x54, 0x0045_d698, 0x100, 0])?;
            let engine = c.lw(field(this, STATE_ENGINE));
            let state = call(c, OPTIONS_CTOR, &[allocation, engine, 1])?;
            let flags = c.lw(field(state, 0x1c));
            c.sw(field(state, 0x1c), (flags & !0x3f00) | 0x100);
            let engine = c.lw(field(this, STATE_ENGINE));
            call(c, SWITCH_IMMEDIATE, &[sx(field(engine, 0x18)), state, 0, 0])?;
        }
        9 => {
            let rule = c.lw(field(widget, OBJECT_ID));
            let value = call(c, SELECTED_VALUE, &[widget])?;
            call(c, SET_RULE, &[this, rule, value])?;
            call(c, APPLY_DEPENDENCIES, &[this, widget])?;
        }
        _ => {}
    }
    Ok(())
}

pub fn widget_response(c: &mut Cpu, widget: u32) -> Result<u64, Unwound> {
    let id = c.lw(widget.wrapping_add(OBJECT_HASH));
    let hash = call(c, HASH, &[0x004a_13a0])?;
    Ok(if id == hash { 0x101 } else { 0x100 })
}

pub fn init_player_rows(c: &mut Cpu, this: u64) -> u64 {
    c.sw(field(this, ROW_VTABLE), ROW_METHODS as u64);
    for index in (0..8).rev() {
        c.sw(field(this, ROW_ITEMS + index * 4), 0);
    }
    for offset in [0, ROW_MASK, ROW_VISIBLE, 4] {
        c.sw(field(this, offset), 0);
    }
    this
}

pub fn set_rows_visible(c: &mut Cpu, this: u32, visible: u64) -> Flow {
    c.sw(this.wrapping_add(ROW_VISIBLE), visible);
    for index in 0..8 {
        let row = c.lw(this.wrapping_add(ROW_ITEMS + index * 4));
        if row != 0 {
            let (adjusted, target) = virtual_target(c, row, OBJECT_VTABLE, SET_STATIC_SLOT);
            // The old call also genuinely prepares the row in a2.
            call(c, target, &[adjusted, visible, row])?;
        }
    }
    Ok(())
}

pub fn is_row_enabled(c: &mut Cpu, this: u32, index: u32) -> bool {
    let mask = sx(((0x0100_0000u32.wrapping_shl(index & 31)) as i32 >> 24) as u32);
    c.lw(this.wrapping_add(ROW_MASK)) & mask != 0
}

pub fn bragging_rights_ctor(c: &mut Cpu, this: u64, owner: u64) -> Result<u64, Unwound> {
    call(c, 0x001a_8500, &[this, owner, 0])?;
    c.sw(field(this, OBJECT_VTABLE), BRAGGING_METHODS as u64);
    for index in 0..2 {
        call(
            c,
            INIT_ROWS,
            &[sx(field(this, BRAGGING_ROWS + index * ROW_STRIDE))],
        )?;
    }
    c.sw(field(this, 0x0c), 0x14);
    c.sw(field(this, 0x738), 0);
    Ok(this)
}

fn hash_guest(c: &mut Cpu, name: u32) -> u64 {
    sx(crate::ui_boundaries::str_hash(c, name))
}

fn find_hash(c: &mut Cpu, this: u64, hash: u64) -> Result<u64, Unwound> {
    let screen = c.lw(field(this, STATE_SCREEN));
    call(c, FIND_OBJECT, &[screen, hash])
}

fn find_guest(c: &mut Cpu, this: u64, name: u32) -> Result<u64, Unwound> {
    let hash = hash_guest(c, name);
    find_hash(c, this, hash)
}

fn find_bytes(c: &mut Cpu, this: u64, name: &[u8]) -> Result<u64, Unwound> {
    let hash = sx(crate::ui_boundaries::str_hash_bytes(name));
    find_hash(c, this, hash)
}

fn bytes<const N: usize>(c: &mut Cpu, address: u32) -> [u8; N] {
    std::array::from_fn(|i| c.lb(address.wrapping_add(i as u32)) as u8)
}

fn advance_names(index: u32, first: &mut [u8], second: &mut [u8]) {
    if index < 9 {
        first[0] = first[0].wrapping_add(1);
        second[0] = second[0].wrapping_add(1);
    } else {
        first[0] = index.wrapping_add(0x58) as u8;
        second[0] = first[0];
    }
}

pub fn init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = hash_guest(c, 0x0045_fb10);
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        call(c, PLAY_FRAME, &[screen, 0, 0])?;
    }
    c.sw(field(this, STATE_RULES), 0);
    let library = call(c, 0x0014_dc80, &[])?;
    // a2/a3 are deliberately not manufactured. Cached/default backend returns
    // preserve them; neither this continuation nor the ensuing memset reads
    // their incoming values before FillRuleList prepares its own lanes.
    call(c, 0x0014_dd58, &[library, 0])?;
    let gp = c.g[GP][0] as u32;
    let event = c.lb(EVENT_TYPE) as i64;
    let (rules, count) = match event {
        0 => (0x0044_1098, 11),
        1 => (0x0044_10a8, 10),
        2 => (gp.wrapping_sub(0x1a58), 8),
        3 => (gp.wrapping_sub(0x1a60), 8),
        4 => (0x0044_10b8, 11),
        5 => (gp.wrapping_sub(0x1a50), 8),
        _ => (0, 0),
    };
    if rules != 0 {
        c.sw(field(this, STATE_RULES), sx(rules));
    }
    for offset in (STATE_DEPENDENCIES..STATE_DEPENDENCIES + 15).rev() {
        c.sb(field(this, offset), 0);
    }
    c.sb(field(this, STATE_ROW_COUNT), count);
    call(c, MEMSET, &[RULE_FLAGS as u64, 0, 0x20])?;
    call(c, FILL_RULES, &[this, 0])?;
    let menu = find_guest(c, this, 0x004a_1398)?;
    if menu != 0 {
        let flags = c.lw(field(menu, OBJECT_FLAGS));
        c.sw(field(menu, OBJECT_FLAGS), flags | 0x80);
        call(c, 0x0039_b760, &[menu, count])?;
        call(c, 0x0039_b960, &[menu, 0])?;
        let help = find_guest(c, this, 0x0045_fb20)?;
        let mapping = c.lw(field(this, STATE_RULES));
        let rule = c.lb(mapping as u32) as u32;
        if help != 0 {
            let name = c.lw(RULE_HELP_TABLE.wrapping_add(rule.wrapping_mul(4))) as u32;
            let hash = hash_guest(c, name);
            call(c, 0x003a_1000, &[help, hash])?;
        }
    }
    let mut name = bytes::<3>(c, 0x004a_16a8);
    let mut label = bytes::<2>(c, 0x004a_13a0);
    for index in 0..11 {
        let row = find_bytes(c, this, &name)?;
        let flags = c.lw(field(row, OBJECT_FLAGS));
        c.sw(field(row, OBJECT_FLAGS), flags & !1);
        let item = find_bytes(c, this, &label)?;
        if index >= count as u32 {
            object_flag(c, item, SET_VISIBLE_SLOT, 0)?;
            object_flag(c, item, SET_STATIC_SLOT, 1)?;
        }
        advance_names(index, &mut label, &mut name);
    }
    Ok(())
}

fn rule_bit(rule: u32) -> Option<(u32, u32)> {
    Some(match rule {
        1 => (RULE_EXTRA_FLAGS, 2),
        3 => (RULE_FLAGS, 3),
        4 => (RULE_EXTRA_FLAGS, 0),
        5 => (RULE_EXTRA_FLAGS, 3),
        6 => (RULE_EXTRA_FLAGS, 4),
        7 => (RULE_FLAGS, 4),
        8 => (RULE_EXTRA_FLAGS, 1),
        9..=13 => (RULE_EXTRA_FLAGS, rule - 4),
        14 => (RULE_FLAGS, 5),
        _ => return None,
    })
}

pub fn get_rule_value(c: &mut Cpu, rule: u32) -> u64 {
    if rule == 2 {
        c.lw(RULE_VALUE)
    } else if let Some((address, bit)) = rule_bit(rule) {
        ((c.lw(address) as u32 >> bit) & 1) as u64
    } else {
        u64::MAX
    }
}

fn copy_row_color(c: &mut Cpu, object: u64) {
    let color = bytes::<16>(c, ROW_COLOR);
    for (offset, value) in color.into_iter().enumerate() {
        c.bus
            .write8(field(object, OBJECT_TEXT_COLOR + offset as u32), value);
    }
}

pub fn update_row_visibility(c: &mut Cpu, this: u64) -> Flow {
    let signed_count = c.lb(field(this, STATE_ROW_COUNT)) as i64;
    let count = if signed_count < 12 { signed_count } else { 11 };
    let mut name = bytes::<3>(c, 0x004a_16a8);
    let mut label = bytes::<3>(c, 0x004a_16b0);
    for index in 0..count.max(0) as u32 {
        let list = find_bytes(c, this, &name)?;
        let text = find_bytes(c, this, &label)?;
        if list != 0 && text != 0 {
            let id = c.lw(field(list, OBJECT_ID)) as u32;
            let show = (c.lb(field(this, id.wrapping_add(STATE_DEPENDENCIES))) as i64) > 0;
            object_flag(c, text, TEXT_STYLE_SLOT, show as u64)?;
            if show {
                copy_row_color(c, text);
            }
            object_flag(c, text, SET_STATIC_SLOT, show as u64)?;
            object_flag(c, list, LIST_STYLE_SLOT, show as u64)?;
            if show {
                copy_row_color(c, list);
            }
            object_flag(c, list, SET_STATIC_SLOT, show as u64)?;
        }
        advance_names(index, &mut name, &mut label);
    }
    Ok(())
}

/// One entry a rule kind puts into its option list box: a localized label (`addEntryByStringID`
/// with the hash of the guest string at the address, entry index) or a literal text
/// (`addEntryByAsciiString` with the guest string's address, value).
#[derive(Clone, Copy)]
enum Entry {
    Id(u32, u64),
    Ascii(u32, i64),
}

/// The entries of each rule kind (`D_00441008[rule]`, 0..=6; kind 0 has none).
const KIND_ENTRIES: [&[Entry]; 7] = [
    &[],
    &[Entry::Id(0x0045_df40, 0), Entry::Id(0x0045_e028, 1)],
    &[Entry::Id(0x0045_fa80, 0), Entry::Id(0x0045_dcc8, 1)],
    &[
        Entry::Id(0x0045_df40, 0),
        Entry::Ascii(0x004a_16b8, 90),
        Entry::Ascii(0x004a_16c0, 80),
        Entry::Ascii(0x004a_16c8, 70),
        Entry::Ascii(0x004a_16d0, 60),
    ],
    &[
        Entry::Ascii(0x004a_16d8, 10),
        Entry::Ascii(0x004a_16e0, 5),
        Entry::Ascii(0x004a_16e8, 3),
        Entry::Id(0x0045_df40, 0),
        Entry::Ascii(0x004a_16f0, -3),
        Entry::Ascii(0x004a_16f8, -5),
        Entry::Ascii(0x004a_1700, -10),
    ],
    &[
        Entry::Ascii(0x004a_13a0, 0),
        Entry::Ascii(0x004a_14f8, 0),
        Entry::Ascii(0x004a_1500, 0),
        Entry::Ascii(0x004a_1508, 0),
        Entry::Ascii(0x004a_1510, 0),
        Entry::Ascii(0x004a_1518, 0),
    ],
    &[
        Entry::Id(0x0045_fa90, 0),
        Entry::Id(0x0045_faa8, 0),
        Entry::Id(0x0045_fac0, 0),
    ],
];

/// `cFEStateRuleSelect_FillRuleList(this, first)` (0x1913b8): fills the eleven rule rows from the
/// rule at scroll row `first` on (each row: its list box and text widget by name `0b`/`0t`..;
/// the text gets the rule's label, the list box is cleared, tagged with the rule and given the
/// rule kind's entries, then selects the entry holding the rule's current value, or is hidden for
/// rule 0), then plays the `normal`/`greyedout` frame for the highlighted rule (the arrows hide
/// for rule 0) and refreshes the row visibility. `first` is the low byte of `a1`, signed; the
/// loop ends early at the first row past the rule count.
///
/// The old body asked `UIListBox_FindItemByValue` for the entry through a stack byte and called
/// `SetSelection` with that byte whether or not the value was found, so a miss selected whatever
/// the stack held. The native body uses the owned lookup and selects only a found entry; the
/// boundary fixtures keep to lists that contain the value (undefined old read, decided).
pub fn fill_rule_list(c: &mut Cpu, this: u64, first: i8) -> Flow {
    let mut name = bytes::<3>(c, 0x004a_16a8);
    let mut label = bytes::<3>(c, 0x004a_16b0);
    for index in 0..11u32 {
        let list = find_bytes(c, this, &name)?;
        let text = find_bytes(c, this, &label)?;
        if list != 0 && text != 0 {
            let row = (index as i32 + first as i32) as i8;
            if row as i64 >= c.lb(field(this, STATE_ROW_COUNT)) as i64 {
                break;
            }
            let rules = c.lw(field(this, STATE_RULES));
            let rule = c.lb(field(rules, row as i32 as u32));
            let kind = c.lb(RULE_KIND_TABLE.wrapping_add(rule as u32));
            let label_name = c.lw(RULE_TEXT_TABLE.wrapping_add((rule as u32) << 2)) as u32;
            let hash = hash_guest(c, label_name);
            call(c, SET_TEXT, &[text, hash])?;
            call(c, LIST_CLEAR, &[list])?;
            c.sw(field(list, OBJECT_ID), rule);
            if (kind as u64) < KIND_ENTRIES.len() as u64 {
                for entry in KIND_ENTRIES[kind as usize] {
                    match *entry {
                        Entry::Id(string, id) => {
                            let hash = hash_guest(c, string);
                            call(c, LIST_ADD_ID, &[list, hash, id])?;
                        }
                        Entry::Ascii(string, value) => {
                            call(c, LIST_ADD_ASCII, &[list, string as u64, value as u64])?;
                        }
                    }
                }
            }
            if rule != 0 {
                let value = call(c, GET_RULE_VALUE, &[this, rule])?;
                if let Some(entry) =
                    ssx3_game_ui::uilistbox::ui_list_box_find_item_by_value_value(c, list, value)
                {
                    call(c, LIST_SET_SELECTION, &[list, entry & 0xff])?;
                }
            } else {
                object_flag(c, list, SET_VISIBLE_SLOT, 0)?;
            }
        }
        advance_names(index, &mut name, &mut label);
    }
    let menu = find_guest(c, this, 0x004a_1398)?;
    let selected = if menu != 0 {
        c.lbu(field(menu, OBJECT_SELECTED_ROW))
    } else {
        0xff
    };
    let rules = c.lw(field(this, STATE_RULES));
    if c.lb(field(rules, selected as u32)) != 0 {
        play_label(c, this, true)?;
    } else {
        let left = find_guest(c, this, 0x0045_e270)?;
        let right = find_guest(c, this, 0x0045_e280)?;
        if left != 0 {
            object_flag(c, left, SET_VISIBLE_SLOT, 0)?;
        }
        if right != 0 {
            object_flag(c, right, SET_VISIBLE_SLOT, 0)?;
        }
        play_label(c, this, false)?;
    }
    call(c, UPDATE_VISIBILITY, &[this])?;
    Ok(())
}

pub fn fill_rule_list_a(c: &mut Cpu) {
    let (this, first, ra) = (abi::arg64(c, 0), abi::arg(c, 1) as u8 as i8, c.g[RA][0]);
    if fill_rule_list(c, this, first).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

// The base activation's indirect +0x68 edge still needs qualification. Keep
// its live lanes in the bridge; a unary fake does not close that frontier.
pub fn on_activate(c: &mut Cpu, this: u64) -> Flow {
    call(c, 0x0039_e4c0, &[this])?;
    Ok(())
}

fn play_label(c: &mut Cpu, this: u64, greyed: bool) -> Flow {
    let hash = if greyed {
        let name = bytes::<10>(c, 0x0045_fad8);
        sx(crate::ui_boundaries::str_hash_bytes(&name))
    } else {
        let name = bytes::<7>(c, 0x004a_1708);
        sx(crate::ui_boundaries::str_hash_bytes(&name))
    };
    let screen = c.lw(field(this, STATE_SCREEN));
    let frame = call(c, LOOKUP_FRAME, &[screen, hash])?;
    if frame != 0xffff {
        let screen = c.lw(field(this, STATE_SCREEN));
        call(c, PLAY_FRAME, &[screen, frame & 0xffff, 1])?;
    }
    Ok(())
}

pub fn on_widget_notify(c: &mut Cpu, this: u64, kind: u64, row_index: u32) -> Result<u64, Unwound> {
    match kind {
        4 => {
            let first = sx(row_index as u8 as i8 as i32 as u32);
            call(c, FILL_RULES, &[this, first])?;
            Ok(0x101)
        }
        9 => Ok(0x100),
        1 => {
            let mapping = c.lw(field(this, STATE_RULES));
            let rule = c.lb(field(mapping, row_index)) as u32;
            let left = find_guest(c, this, 0x0045_e270)?;
            let right = find_guest(c, this, 0x0045_e280)?;
            let disabled = (c.lb(field(this, rule.wrapping_add(STATE_DEPENDENCIES))) as i64) < 1;
            let help = find_guest(c, this, 0x0045_fb20)?;
            if disabled && help != 0 {
                let name = c.lw(RULE_HELP_TABLE.wrapping_add(rule.wrapping_mul(4))) as u32;
                let hash = hash_guest(c, name);
                call(c, 0x003a_1000, &[help, hash])?;
            }
            if rule == 0 || disabled {
                let visible = (rule != 0) as u64;
                if left != 0 {
                    object_flag(c, left, SET_VISIBLE_SLOT, visible)?;
                }
                if right != 0 {
                    object_flag(c, right, SET_VISIBLE_SLOT, visible)?;
                }
                play_label(c, this, rule != 0)?;
            }
            Ok(disabled as u64)
        }
        _ => Ok(0x101),
    }
}

pub fn set_rule_value(c: &mut Cpu, rule: u32, value: u64) {
    if rule == 2 {
        c.sw(RULE_VALUE, value);
    } else if let Some((address, bit)) = rule_bit(rule) {
        let previous = c.lw(address) as u32;
        c.sw(
            address,
            ((previous & !(1 << bit)) | ((value as u32 & 1) << bit)) as u64,
        );
    }
}

pub fn apply_rule_dependencies(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let rule = c.lw(field(widget, OBJECT_ID)) as u32;
    let mask =
        (c.lw(RULE_DEPENDENCY_TABLE.wrapping_add(rule.wrapping_mul(4))) as u32).wrapping_shl(1);
    let value = call(c, SELECTED_VALUE, &[widget])?;
    for index in 1..15 {
        if mask & (1 << index) == 0 {
            let address = field(this, STATE_DEPENDENCIES + index);
            let previous = c.lbu(address) as u8;
            if value == 0 {
                let next = previous.wrapping_sub(1);
                // This is the original signed-byte test, not unsigned saturation.
                c.sb(address, if next as i8 > 0 { next as u64 } else { 0 });
            } else {
                c.sb(address, previous.wrapping_add(1) as u64);
                call(c, SET_RULE, &[this, index as u64, 0])?;
            }
        }
    }
    call(c, UPDATE_VISIBILITY, &[this])?;
    Ok(())
}

pub fn update_row_colors(c: &mut Cpu, this: u64) -> Flow {
    let owner = c.lw(this as u32);
    if owner == 0 {
        return Ok(());
    }
    let selected = c.lb(field(owner, OBJECT_SELECTED_ROW)) as i64;
    let gp = c.g[GP][0] as u32;
    let constants: [f32; 5] = std::array::from_fn(|i| {
        f32::from_bits(c.lwu(gp.wrapping_sub(0x59cc).wrapping_add(i as u32 * 4)) as u32)
    });
    for index in 0..8 {
        let slot = field(this, ROW_ITEMS + index * 4);
        if c.lw(slot) == 0 {
            continue;
        }
        let enabled = call(c, ROW_ENABLED, &[this, index as u64])?;
        if enabled == 0 {
            continue;
        }
        let color: UiColor = if index as i64 == selected {
            [1.0; 4]
        } else {
            let row = c.lw(slot);
            if call(c, SELECTED_VALUE, &[row])? != 0 {
                [1.0, constants[0], constants[1], 0.0]
            } else {
                [1.0, constants[2], constants[3], constants[4]]
            }
        };
        let row = c.lw(slot);
        crate::widget_support::ui_object_set_color_virtual(c, row, color)?;
    }
    Ok(())
}

pub fn find_row_index(c: &mut Cpu, this: u32, value: u64) -> u64 {
    for index in 0..8 {
        if c.lw(this.wrapping_add(ROW_ITEMS + index * 4)) == value {
            return index as u64;
        }
    }
    u64::MAX
}

pub fn set_row_mask(c: &mut Cpu, this: u32, mask: u32) {
    c.sw(this.wrapping_add(ROW_MASK), mask as u64);
}

pub fn hide_unused_rows(c: &mut Cpu, this: u64, screen: u64) -> Flow {
    let mut left = bytes::<11>(c, 0x0045_fc88);
    let mut right = bytes::<12>(c, 0x0045_fc98);
    let mut left1 = bytes::<12>(c, 0x0045_fca8);
    let mut right1 = bytes::<13>(c, 0x0045_fcb8);
    let mut win1 = bytes::<4>(c, 0x004a_1740);
    let mut win2 = bytes::<4>(c, 0x004a_1748);
    let mut label = bytes::<2>(c, 0x004a_14f8);
    let mut box_name = bytes::<5>(c, 0x004a_1750);
    let mut names: [&mut [u8]; 8] = [
        &mut left,
        &mut right,
        &mut left1,
        &mut right1,
        &mut win1,
        &mut win2,
        &mut label,
        &mut box_name,
    ];
    for index in 0..8 {
        let mask = c.lw(field(this, ROW_MASK)) as u32;
        if (mask >> index) & 1 != 0 {
            continue;
        }
        let slot = field(this, ROW_ITEMS + index * 4);
        let row = c.lw(slot);
        if row == 0 {
            continue;
        }
        let (adjusted, target) = virtual_target(c, row, OBJECT_VTABLE, SET_STATIC_SLOT);
        call(c, target, &[adjusted, 1, row])?;
        let row = c.lw(slot);
        let (adjusted, target) = virtual_target(c, row, OBJECT_VTABLE, SET_VISIBLE_SLOT);
        call(c, target, &[adjusted, 0, row])?;
        for name in &mut names[..4] {
            name[0] = b'0' + index as u8;
        }
        for (name, offset) in [(4, 2), (5, 2), (6, 0), (7, 3)] {
            names[name][offset] = b'1' + index as u8;
        }
        for which in [0, 1, 2, 3, 6, 7, 4, 5] {
            let hash = sx(crate::ui_boundaries::str_hash_bytes(&names[which]));
            let object = call(c, FIND_OBJECT, &[screen, hash])?;
            if object != 0 {
                let (adjusted, target) = virtual_target(c, object, OBJECT_VTABLE, SET_VISIBLE_SLOT);
                call(c, target, &[adjusted, 0, object])?;
            }
        }
    }
    Ok(())
}

macro_rules! void_adapter {
    ($adapter:ident, $core:ident, $( $arg:ident : $kind:ident = $index:expr ),* $(,)?) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::$kind(c, $index);)*
            let ra = c.g[RA][0];
            if $core(c, $($arg),*).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

macro_rules! result_adapter {
    ($adapter:ident, $core:ident, $( $arg:ident : $kind:ident = $index:expr ),* $(,)?) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::$kind(c, $index);)*
            let ra = c.g[RA][0];
            if let Ok(value) = $core(c, $($arg),*) {
                c.g[V0][0] = value;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

void_adapter!(on_widget_action_a, on_widget_action, this:arg64=0, widget:arg64=1, action:arg64=2);
result_adapter!(widget_response_a, widget_response, widget:arg=1);
void_adapter!(set_rows_visible_a, set_rows_visible, this:arg=0, visible:arg64=1);
result_adapter!(bragging_rights_ctor_a, bragging_rights_ctor, this:arg64=0, owner:arg64=1);
void_adapter!(init_a, init, this:arg64=0);
void_adapter!(update_row_visibility_a, update_row_visibility, this:arg64=0);
void_adapter!(on_activate_a, on_activate, this:arg64=0);
result_adapter!(on_widget_notify_a, on_widget_notify, this:arg64=0, kind:arg64=2, row:arg=3);
void_adapter!(apply_rule_dependencies_a, apply_rule_dependencies, this:arg64=0, widget:arg64=1);
void_adapter!(update_row_colors_a, update_row_colors, this:arg64=0);
void_adapter!(hide_unused_rows_a, hide_unused_rows, this:arg64=0, screen:arg64=1);

pub fn init_player_rows_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    c.g[V0][0] = init_player_rows(c, this);
    abi::ret(c);
}

pub fn is_row_enabled_a(c: &mut Cpu) {
    let (this, index) = (abi::arg(c, 0), abi::arg(c, 1));
    c.g[V0][0] = is_row_enabled(c, this, index) as u64;
    abi::ret(c);
}

pub fn get_rule_value_a(c: &mut Cpu) {
    let rule = abi::arg(c, 1);
    c.g[V0][0] = get_rule_value(c, rule);
    abi::ret(c);
}

pub fn set_rule_value_a(c: &mut Cpu) {
    let (rule, value) = (abi::arg(c, 1), abi::arg64(c, 2));
    set_rule_value(c, rule, value);
    abi::ret(c);
}

pub fn find_row_index_a(c: &mut Cpu) {
    let (this, value) = (abi::arg(c, 0), abi::arg64(c, 1));
    c.g[V0][0] = find_row_index(c, this, value);
    abi::ret(c);
}

pub fn set_row_mask_a(c: &mut Cpu) {
    let (this, mask) = (abi::arg(c, 0), abi::arg(c, 1));
    set_row_mask(c, this, mask);
    abi::ret(c);
}

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_1c68,
        on_widget_action_a,
        "cFEStateRuleSelect_OnWidgetAction",
    ),
    (0x0019_1e08, widget_response_a, "cFEStateRuleSelect_v21"),
    (
        0x0019_26f0,
        init_player_rows_a,
        "cFEStateBraggingRights_InitPlayerRows",
    ),
    (
        0x0019_2740,
        set_rows_visible_a,
        "cFEStateBraggingRights_SetRowsVisible",
    ),
    (
        0x0019_2948,
        is_row_enabled_a,
        "cFEStateBraggingRights_IsRowEnabled",
    ),
    (
        0x0019_2d00,
        bragging_rights_ctor_a,
        "cFEStateBraggingRights_ctor",
    ),
    (0x0019_1938, init_a, "cFEStateRuleSelect_Init"),
    (
        0x0019_2240,
        get_rule_value_a,
        "cFEStateRuleSelect_GetRuleValue",
    ),
    (
        0x0019_2488,
        update_row_visibility_a,
        "cFEStateRuleSelect_UpdateRowVisibility",
    ),
    (0x0019_1c48, on_activate_a, "cFEStateRuleSelect_OnActivate"),
    (
        0x0019_1e48,
        on_widget_notify_a,
        "cFEStateRuleSelect_OnWidgetNotify",
    ),
    (
        0x0019_2088,
        set_rule_value_a,
        "cFEStateRuleSelect_SetRuleValue",
    ),
    (
        0x0019_2380,
        apply_rule_dependencies_a,
        "cFEStateRuleSelect_ApplyRuleDependencies",
    ),
    (
        0x0019_27b0,
        update_row_colors_a,
        "cFEStateBraggingRights_UpdateRowColors",
    ),
    (
        0x0019_2918,
        find_row_index_a,
        "cFEStateBraggingRights_FindRowIndex",
    ),
    (
        0x0019_2968,
        set_row_mask_a,
        "cFEStateBraggingRights_SetRowMask",
    ),
    (
        0x0019_2970,
        hide_unused_rows_a,
        "cFEStateBraggingRights_HideUnusedRows",
    ),
];

pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0019_13b8,
        fill_rule_list_a,
        "cFEStateRuleSelect_FillRuleList",
    ),
    (
        0x0019_1c68,
        on_widget_action_a,
        "cFEStateRuleSelect_OnWidgetAction",
    ),
    (0x0019_1e08, widget_response_a, "cFEStateRuleSelect_v21"),
    (
        0x0019_26f0,
        init_player_rows_a,
        "cFEStateBraggingRights_InitPlayerRows",
    ),
    (
        0x0019_2740,
        set_rows_visible_a,
        "cFEStateBraggingRights_SetRowsVisible",
    ),
    (
        0x0019_2948,
        is_row_enabled_a,
        "cFEStateBraggingRights_IsRowEnabled",
    ),
    (
        0x0019_2d00,
        bragging_rights_ctor_a,
        "cFEStateBraggingRights_ctor",
    ),
    (0x0019_1938, init_a, "cFEStateRuleSelect_Init"),
    (
        0x0019_2240,
        get_rule_value_a,
        "cFEStateRuleSelect_GetRuleValue",
    ),
    (
        0x0019_2488,
        update_row_visibility_a,
        "cFEStateRuleSelect_UpdateRowVisibility",
    ),
    (
        0x0019_1e48,
        on_widget_notify_a,
        "cFEStateRuleSelect_OnWidgetNotify",
    ),
    (
        0x0019_2088,
        set_rule_value_a,
        "cFEStateRuleSelect_SetRuleValue",
    ),
    (
        0x0019_2380,
        apply_rule_dependencies_a,
        "cFEStateRuleSelect_ApplyRuleDependencies",
    ),
    (
        0x0019_2918,
        find_row_index_a,
        "cFEStateBraggingRights_FindRowIndex",
    ),
    (
        0x0019_2968,
        set_row_mask_a,
        "cFEStateBraggingRights_SetRowMask",
    ),
    (
        0x0019_2970,
        hide_unused_rows_a,
        "cFEStateBraggingRights_HideUnusedRows",
    ),
];

pub const QUALIFICATION_FRONTIERS: &[(u32, &str)] = &[
    (
        0x0019_1c48,
        "UIState_OnActivate indirect +0x68 continuation: a2/a3 contract remains unproved",
    ),
    (
        0x0019_27b0,
        "Owned UiColor boundary covers UIObject/UIVector setters; other dynamic color targets remain open",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use fakes::{fall_back, hook, prev_cell, Map};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};
    use std::ptr::addr_of_mut;

    const DATA: u32 = 0x0110_0000;
    const GATE: u32 = DATA + 0xf000;
    const MAGIC: u32 = 0x4e31_3406;
    const SELF: u32 = DATA + 0x10000;
    const OBJECTS: u32 = DATA + 0x12000;
    const WIDGET: u32 = DATA + 0x18000;
    const POPUP: u32 = DATA + 0x18400;
    const ENGINE: u32 = DATA + 0x19000;
    const ENGINE2: u32 = DATA + 0x19400;
    const OWNER: u32 = DATA + 0x1a000;
    const SCREEN: u32 = DATA + 0x1b000;
    const OPTIONS: u32 = DATA + 0x1c000;
    const ALLOCATION: u32 = DATA + 0x1d000;
    const MAPPING: u32 = DATA + 0x1e000;
    const OTHER_ROW: u32 = DATA + 0x1f000;
    const MENU: u32 = OBJECTS + 0x5000;
    const HELP: u32 = OBJECTS + 0x5400;
    const LEFT_ARROW: u32 = OBJECTS + 0x5800;
    const RIGHT_ARROW: u32 = OBJECTS + 0x5c00;
    const DECORATION: u32 = OBJECTS + 0x6800;
    const CONTROL: u32 = DATA + 0x30000;
    const COUNT: u32 = CONTROL;
    const ENTRY: u32 = CONTROL + 4;
    const SEED: u32 = CONTROL + 8;
    const FIND_COUNT: u32 = CONTROL + 12;
    const SELECT_COUNT: u32 = CONTROL + 16;
    const RESULT: u32 = CONTROL + 24;
    const NEXT: u32 = CONTROL + 32;
    const SELECT_ANSWER: u32 = CONTROL + 40;
    const SCREEN_ANSWER: u32 = CONTROL + 48;
    const FRAME_ANSWER: u32 = CONTROL + 56;
    const ALLOC_ANSWER: u32 = CONTROL + 64;
    const OPTIONS_ANSWER: u32 = CONTROL + 72;
    const ACTIVATION_ANSWER: u32 = CONTROL + 80;
    const JOURNAL: u32 = DATA + 0x32000;
    const LIST_TABLE: u32 = 0x0049_4798;
    const TEXT_TABLE: u32 = 0x0049_4588;
    const VECTOR_TABLE: u32 = 0x0049_41b8;
    const MENU_TABLE: u32 = 0x0049_4928;
    const FLOW_TABLE: u32 = 0x0046_d810;
    const NEXT_STATE: u32 = 0x001a_0830;
    const PREVIOUS_STATE: u32 = 0x001a_16c0;
    const SET_STATIC: u32 = 0x003a_4a68;
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const LIST_STYLE: u32 = 0x003a_5708;
    const TEXT_STYLE: u32 = 0x003a_5ea8;
    const SET_TEXT: u32 = 0x003a_1000;
    const MENU_COUNT: u32 = 0x0039_b760;
    const MENU_SELECT: u32 = 0x0039_b960;
    const BASE_CTOR: u32 = 0x001a_8500;
    const ACTIVATE: u32 = 0x0039_e4c0;
    const GET_LIBRARY: u32 = 0x0014_dc80;
    const GET_INTERFACE: u32 = 0x0014_dd58;

    fn wide(seed: u32, pointer: u32) -> u64 {
        ([0, 0x1234_5678, u32::MAX, 0x8000_0000][seed as usize % 4] as u64) << 32 | pointer as u64
    }

    fn record(c: &mut Cpu, target: u32, arity: usize) -> [u64; 4] {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let count = c.bus.read32(COUNT);
        assert!(count < 512, "unbounded rule fixture");
        let row = JOURNAL + count * 0x40;
        c.bus.write32(row, target);
        for (i, &value) in args.iter().take(arity).enumerate() {
            c.bus.write64(row + 8 + i as u32 * 8, value);
        }
        c.bus.write32(COUNT, count + 1);
        fakes::fake_call(c, target);
        args
    }

    // Concrete flag/list implementations do not take t0-t3/f12-f15. Their
    // consumed GPR lanes are journaled at full width. Prefix-only activation/
    // factory fakes do not certify downstream lanes; map keeps their complete
    // general call records, and unknown dynamic classes remain unqualified.
    fn consumed(target: u32) -> Option<usize> {
        Some(match target {
            NEXT_STATE | PREVIOUS_STATE => 3,
            SWITCH_STATE => 2,
            SWITCH_IMMEDIATE | ALLOCATE | CREATE_SCREEN => 4,
            MEMSET | OPTIONS_CTOR | SET_RULE | BASE_CTOR | PLAY_FRAME => 3,
            FIND_OBJECT | LOOKUP_FRAME | SET_STATIC | SET_VISIBLE | LIST_STYLE | TEXT_STYLE
            | APPLY_DEPENDENCIES | FILL_RULES | SET_TEXT | MENU_COUNT | MENU_SELECT
            | LIST_SET_SELECTION | GET_RULE_VALUE => 2,
            LIST_ADD_ID | LIST_ADD_ASCII => 3,
            LIST_CLEAR => 1,
            SELECTED_VALUE | UPDATE_VISIBILITY | INIT_ROWS | ACTIVATE => 1,
            ROW_ENABLED | GET_INTERFACE => 2,
            GET_LIBRARY => 0,
            _ => return None,
        })
    }

    fn map(c: &mut Cpu, record: &[u64; 7]) -> Map {
        let target = record[0] as u32;
        // Compose real string hashing (including its stack-output helper) and
        // the existing owned UiColor setters. Other calls stay observable.
        if matches!(target, HASH | 0x0031_7618 | 0x003a_4af8 | 0x003a_3398) {
            return Map::Drop(0);
        }
        // Do not normalize the activation's unresolved indirect arguments.
        // Action also prepares/preserves every lane in the general journal.
        let entry = c.bus.read32(ENTRY);
        if matches!(entry, 0x0019_1c48 | 0x0019_1c68)
            || (entry == 0x0019_1938 && target == PLAY_FRAME)
        {
            return Map::Keep;
        }
        let Some(arity) = consumed(target) else {
            return Map::Keep;
        };
        let mut call = *record;
        call[1 + arity..5].fill(0);
        call[5..].fill(0);
        Map::As(call)
    }

    macro_rules! fake {
        ($name:ident, $old:path, $target:expr, $arity:expr, |$c:ident, $args:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $old);
                }
                let $args = record($c, $target, $arity);
                $body
            }
        };
    }

    fn chosen_state(c: &mut Cpu) {
        c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
        c.bus.write32(WIDGET + OBJECT_ID, 0x1234_5678);
        c.g[V0][0] = c.bus.read64(NEXT);
    }

    fake!(
        next_state,
        ee::s03::f_001a0830__generated,
        NEXT_STATE,
        3,
        |c, _args| {
            chosen_state(c);
        }
    );
    fake!(
        previous_state,
        ee::s03::f_001a16c0__generated,
        PREVIOUS_STATE,
        3,
        |c, _args| {
            chosen_state(c);
        }
    );
    fake!(
        switch,
        ee::s13::f_0039f400__generated,
        SWITCH_STATE,
        2,
        |c, args| {
            c.bus.write64(args[0] as u32, args[1]);
        }
    );
    fake!(
        switch_immediate,
        ee::s13::f_0039f320__generated,
        SWITCH_IMMEDIATE,
        4,
        |c, args| {
            c.bus.write64(args[0] as u32, args[1]);
        }
    );
    fake!(
        memset,
        ee::s14::f_003e6448__generated,
        MEMSET,
        3,
        |c, args| {
            assert_eq!(args[2], 0x20);
            for offset in 0..0x20 {
                c.bus
                    .write8((args[0] as u32).wrapping_add(offset), args[1] as u8);
            }
        }
    );
    fake!(
        allocate,
        ee::s10::f_00317d70__generated,
        ALLOCATE,
        4,
        |c, _args| {
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            c.g[V0][0] = c.bus.read64(ALLOC_ANSWER);
        }
    );
    fake!(
        options_ctor,
        ee::s02::f_001887a0__generated,
        OPTIONS_CTOR,
        3,
        |c, _args| {
            c.bus.write32(SELF + STATE_ENGINE, ENGINE);
            c.g[V0][0] = c.bus.read64(OPTIONS_ANSWER);
        }
    );
    fake!(
        selected_value,
        ee::s13::f_0039a738__generated,
        SELECTED_VALUE,
        1,
        |c, _args| {
            let count = c.bus.read32(SELECT_COUNT);
            c.bus.write32(SELECT_COUNT, count + 1);
            c.bus.write32(WIDGET + OBJECT_ID, 14);
            if c.bus.read32(ENTRY) == 0x0019_27b0 {
                let seed = c.bus.read32(SEED);
                if seed & 1 != 0 {
                    // The caller must reload this slot after the getter returns.
                    for index in 0..8 {
                        if c.bus.read32(SELF + ROW_ITEMS + index * 4) as u64 == c.g[A0][0] {
                            c.bus.write32(SELF + ROW_ITEMS + index * 4, OTHER_ROW);
                        }
                    }
                }
                c.g[V0][0] = if (seed + count) % 3 == 0 {
                    0
                } else {
                    wide(seed, 0)
                };
            } else {
                c.g[V0][0] = c.bus.read64(SELECT_ANSWER);
            }
        }
    );
    fake!(
        set_rule,
        ee::s02::f_00192088__generated,
        SET_RULE,
        3,
        |c, args| {
            set_rule_value(c, args[1] as u32, args[2]);
            if c.bus.read32(SEED) & 1 != 0 {
                // Mutation affects a later dependency byte, not the current local.
                c.bus.write8(SELF + STATE_DEPENDENCIES + 14, 127);
            }
        }
    );
    fake!(
        dependencies,
        ee::s02::f_00192380__generated,
        APPLY_DEPENDENCIES,
        2,
        |c, _args| {
            c.bus.write32(SELF + 0x4c, 0xface_0014);
        }
    );
    fake!(
        fill_rules,
        ee::s02::f_001913b8__generated,
        FILL_RULES,
        2,
        |c, _args| {
            // Keep the unresolved producer a bridge, not an invented scratch ABI.
            if c.bus.read32(SEED) & 1 != 0 {
                c.bus.write32(SELF + STATE_RULES, MAPPING);
            }
        }
    );
    fake!(
        visibility,
        ee::s02::f_00192488__generated,
        UPDATE_VISIBILITY,
        1,
        |c, _args| {
            c.bus.write32(SELF + 0x4c, 0xface_2488);
        }
    );
    fake!(
        base_ctor,
        ee::s03::f_001a8500__generated,
        BASE_CTOR,
        3,
        |c, args| {
            c.bus
                .write32((args[0] as u32) + STATE_ENGINE, args[1] as u32);
            c.bus.write32((args[0] as u32) + OBJECT_VTABLE, 0x1122_3344);
            c.bus.write32((args[0] as u32) + 0x738, 0x5566_7788);
        }
    );
    fake!(
        init_rows,
        ee::s02::f_001926f0__generated,
        INIT_ROWS,
        1,
        |c, args| {
            c.g[V0][0] = init_player_rows(c, args[0]);
        }
    );
    fake!(
        row_enabled,
        ee::s02::f_00192948__generated,
        ROW_ENABLED,
        2,
        |c, args| {
            c.g[V0][0] = is_row_enabled(c, args[0] as u32, args[1] as u32) as u64;
        }
    );
    fake!(
        activate,
        ee::s13::f_0039e4c0__generated,
        ACTIVATE,
        1,
        |c, _args| {
            c.g[V0][0] = c.bus.read64(ACTIVATION_ANSWER);
        }
    );
    fake!(
        get_library,
        ee::s01::f_0014dc80__generated,
        GET_LIBRARY,
        0,
        |c, _args| {
            c.g[V0][0] = wide(c.bus.read32(SEED), OWNER);
        }
    );
    fake!(
        get_interface,
        ee::s01::f_0014dd58__generated,
        GET_INTERFACE,
        2,
        |c, _args| {
            // The concrete backend has a proved no-read contract, not an a3 kill.
            c.g[V0][0] = wide(c.bus.read32(SEED), OWNER);
        }
    );
    fake!(
        create_screen,
        ee::s13::f_00397cc0__generated,
        CREATE_SCREEN,
        4,
        |c, _args| {
            c.bus.write32(SELF + STATE_ENGINE, ENGINE2);
            c.g[V0][0] = c.bus.read64(SCREEN_ANSWER);
        }
    );
    fake!(
        play_frame,
        ee::s13::f_0039c870__generated,
        PLAY_FRAME,
        3,
        |c, _args| {
            c.bus.write32(SELF + STATE_SCREEN, SCREEN);
        }
    );
    fake!(
        lookup_frame,
        ee::s13::f_0039c778__generated,
        LOOKUP_FRAME,
        2,
        |c, _args| {
            c.bus.write32(SELF + STATE_SCREEN, SCREEN);
            c.g[V0][0] = c.bus.read64(FRAME_ANSWER);
        }
    );
    fake!(
        set_text,
        ee::s13::f_003a1000__generated,
        SET_TEXT,
        2,
        |c, args| {
            let object = args[0] as u32;
            c.bus.write32(object + 0xb0, args[1] as u32);
            // UIText +0x28 is the two-argument UIObject_v05 leaf: it
            // cannot consume the hash helper's returned-live a3.
            let flags = c.bus.read32(object + OBJECT_FLAGS);
            c.bus.write32(object + OBJECT_FLAGS, flags & !4);
        }
    );
    fake!(
        menu_count,
        ee::s13::f_0039b760__generated,
        MENU_COUNT,
        2,
        |c, args| {
            c.bus.write32((args[0] as u32) + 0x98, args[1] as u32);
        }
    );
    fake!(
        menu_select,
        ee::s13::f_0039b960__generated,
        MENU_SELECT,
        2,
        |c, args| {
            c.bus.write32((args[0] as u32) + OBJECT_ID, args[1] as u32);
        }
    );

    fake!(
        list_clear,
        ee::s13::f_0039a670__generated,
        LIST_CLEAR,
        1,
        |_c, _args| {}
    );
    fake!(
        list_add_id,
        ee::s13::f_0039a568__generated,
        LIST_ADD_ID,
        3,
        |_c, _args| {}
    );
    fake!(
        list_add_ascii,
        ee::s13::f_0039a3f8__generated,
        LIST_ADD_ASCII,
        3,
        |_c, _args| {}
    );
    fake!(
        list_set_selection,
        ee::s13::f_0039a7a8__generated,
        LIST_SET_SELECTION,
        2,
        |_c, _args| {}
    );

    /// `UIListBox_FindItemByValue` is the owned lookup on the typed side: the old body's call
    /// runs the real producer, folded out of the comparison.
    fn find_value(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(find_value), ee::s13::f_0039a768__generated);
        }
        fakes::fold(c, ee::s13::f_0039a768__generated);
    }

    fn flag_effect(c: &mut Cpu, args: [u64; 4], offset: u32, bit: u32) {
        let address = (args[0] as u32).wrapping_add(offset);
        let flags = c.bus.read32(address);
        c.bus.write32(
            address,
            (flags & !(1 << bit)) | ((args[1] != 0) as u32) << bit,
        );
        let seed = c.bus.read32(SEED);
        if seed & 1 != 0 {
            match c.bus.read32(ENTRY) {
                0x0019_2740 => {
                    c.bus.write32(SELF + ROW_ITEMS + 7 * 4, OTHER_ROW);
                }
                0x0019_2970 => {
                    // Both the row pointer and mask are live across callbacks.
                    c.bus.write32(SELF + ROW_ITEMS, OTHER_ROW);
                    c.bus.write32(SELF + ROW_MASK, 0x80);
                }
                _ => {}
            }
        }
    }

    fake!(
        set_static,
        ee::s13::f_003a4a68__generated,
        SET_STATIC,
        2,
        |c, args| {
            flag_effect(c, args, OBJECT_FLAGS, 5);
        }
    );
    fake!(
        set_visible,
        ee::s13::f_003a4a88__generated,
        SET_VISIBLE,
        2,
        |c, args| {
            flag_effect(c, args, OBJECT_FLAGS, 6);
        }
    );
    fake!(
        list_style,
        ee::s13::f_003a5708__generated,
        LIST_STYLE,
        2,
        |c, args| {
            flag_effect(c, args, 0x74, 5);
        }
    );
    fake!(
        text_style,
        ee::s13::f_003a5ea8__generated,
        TEXT_STYLE,
        2,
        |c, args| {
            flag_effect(c, args, 0x74, 4);
        }
    );

    fn row(c: &mut Cpu, object: u32, table: u32) {
        c.bus.write32(object + OBJECT_VTABLE, table);
        c.bus.write32(object + OBJECT_FLAGS, 0x87fa_9805);
        c.bus.write32(object + 0x74, 0x0987_6543);
    }

    fn object_for_hash(c: &mut Cpu, hash: u64) -> u32 {
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let optional_bits = if entry == 0x0019_1938 { seed / 8 } else { seed };
        let optional = |object, bit| if optional_bits & bit == 0 { object } else { 0 };
        for (source, object, bit) in [
            (0x004a_1398, MENU, 4),
            (0x0045_fb20, HELP, 8),
            (0x0045_e270, LEFT_ARROW, 16),
            (0x0045_e280, RIGHT_ARROW, 32),
        ] {
            if hash == hash_guest(c, source) {
                return optional(object, bit);
            }
        }
        for index in 0..12 {
            let digit = if index < 10 {
                b'0' + index
            } else {
                b'a' + index - 10
            };
            for (name, object) in [
                (vec![digit, b'b', 0], OBJECTS + index as u32 * 0x400),
                (
                    vec![digit, b't', 0],
                    OBJECTS + 0x3000 + index as u32 * 0x200,
                ),
                (vec![digit, 0], OBJECTS + 0x3000 + index as u32 * 0x200),
            ] {
                if hash == sx(crate::ui_boundaries::str_hash_bytes(&name)) {
                    if (entry == 0x0019_2488 || entry == 0x0019_13b8)
                        && ((seed + index as u32) % 7 == 0
                            || (name.get(1) == Some(&b't') && (seed + index as u32) % 5 == 0))
                    {
                        return 0;
                    }
                    return object;
                }
            }
        }
        if entry == 0x0019_2970 {
            // Named decorations are UIVectors with inherited base flag slots.
            return if (seed + c.bus.read32(FIND_COUNT)) % 3 == 0 {
                0
            } else {
                DECORATION
            };
        }
        panic!("unresolved fixture widget hash {hash:x} at {entry:x}");
    }

    fake!(
        find_object,
        ee::s13::f_0039d860__generated,
        FIND_OBJECT,
        2,
        |c, args| {
            let count = c.bus.read32(FIND_COUNT);
            c.bus.write32(FIND_COUNT, count + 1);
            let answer = object_for_hash(c, args[1]);
            c.bus.write32(SELF + STATE_SCREEN, SCREEN);
            if c.bus.read32(ENTRY) == 0x0019_2488 && count % 2 == 1 && answer != 0 {
                // Mutate the list's rule id in the second lookup: it is read only
                // after both callbacks. Keep the actual list/text class tables.
                let index = count / 2;
                c.bus
                    .write32(OBJECTS + index * 0x400 + OBJECT_ID, (index + 3) % 15);
            }
            c.g[V0][0] = answer as u64;
        }
    );

    fn arm(c: &mut Cpu) {
        macro_rules! install {
            ($module:ident, $slot:ident, $fake:ident) => {
                hook(addr_of_mut!(ee::$module::$slot), $fake, prev_cell($fake));
            };
        }
        install!(s03, OVERRIDE_001A0830, next_state);
        install!(s03, OVERRIDE_001A16C0, previous_state);
        install!(s13, OVERRIDE_0039F400, switch);
        install!(s13, OVERRIDE_0039F320, switch_immediate);
        install!(s14, OVERRIDE_003E6448, memset);
        install!(s10, OVERRIDE_00317D70, allocate);
        install!(s02, OVERRIDE_001887A0, options_ctor);
        install!(s13, OVERRIDE_0039A738, selected_value);
        install!(s02, OVERRIDE_00192088, set_rule);
        install!(s02, OVERRIDE_00192380, dependencies);
        install!(s02, OVERRIDE_001913B8, fill_rules);
        install!(s02, OVERRIDE_00192488, visibility);
        install!(s03, OVERRIDE_001A8500, base_ctor);
        install!(s02, OVERRIDE_001926F0, init_rows);
        install!(s02, OVERRIDE_00192948, row_enabled);
        install!(s13, OVERRIDE_0039E4C0, activate);
        install!(s01, OVERRIDE_0014DC80, get_library);
        install!(s01, OVERRIDE_0014DD58, get_interface);
        install!(s13, OVERRIDE_00397CC0, create_screen);
        install!(s13, OVERRIDE_0039C870, play_frame);
        install!(s13, OVERRIDE_0039C778, lookup_frame);
        install!(s13, OVERRIDE_003A1000, set_text);
        install!(s13, OVERRIDE_0039B760, menu_count);
        install!(s13, OVERRIDE_0039B960, menu_select);
        install!(s13, OVERRIDE_003A4A68, set_static);
        install!(s13, OVERRIDE_003A4A88, set_visible);
        install!(s13, OVERRIDE_003A5708, list_style);
        install!(s13, OVERRIDE_003A5EA8, text_style);
        install!(s13, OVERRIDE_0039D860, find_object);
        install!(s13, OVERRIDE_0039A670, list_clear);
        install!(s13, OVERRIDE_0039A568, list_add_id);
        install!(s13, OVERRIDE_0039A3F8, list_add_ascii);
        install!(s13, OVERRIDE_0039A7A8, list_set_selection);
        install!(s13, OVERRIDE_0039A768, find_value);
        c.bus.write32(GATE, MAGIC);
        for offset in (0..0x100).step_by(4) {
            c.bus.write32(CONTROL + offset, 0);
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        difftest::elf_image(c);
        arm(c);
        c.pc = entry;
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed / 4, WIDGET);
        c.bus.write32(SELF + STATE_ENGINE, ENGINE);
        c.bus.write32(SELF + STATE_SCREEN, SCREEN);
        c.bus.write32(SELF + STATE_RULES, MAPPING);
        c.bus.write32(ENGINE, OWNER);
        c.bus.write32(OWNER + 4, FLOW_TABLE);
        c.bus.write32(WIDGET + OBJECT_POPUP, POPUP);
        c.bus.write32(WIDGET + OBJECT_ID, 5);
        c.bus.write32(OPTIONS + 0x1c, 0xfedc_ba98);
        row(c, WIDGET, LIST_TABLE);
        row(c, OTHER_ROW, VECTOR_TABLE);
        for index in 0..12 {
            let object = OBJECTS + index * 0x400;
            row(c, object, LIST_TABLE);
            c.bus.write32(object + OBJECT_ID, index % 15);
            row(c, OBJECTS + 0x3000 + index * 0x200, TEXT_TABLE);
        }
        row(c, MENU, MENU_TABLE);
        row(c, HELP, TEXT_TABLE);
        for object in [LEFT_ARROW, RIGHT_ARROW, DECORATION] {
            row(c, object, VECTOR_TABLE);
        }
        for index in 0..0x100 {
            c.bus.write8(MAPPING + index, (index % 15) as u8);
        }
        for index in 0..15 {
            c.bus.write8(
                SELF + STATE_DEPENDENCIES + index,
                [0, 1, 2, 127, 128, 255][(seed + index) as usize % 6],
            );
        }
        c.bus.write64(
            NEXT,
            match seed / 9 % 4 {
                0 => 0,
                1 => OPTIONS as u64,
                2 => wide(seed, OPTIONS),
                _ => 0x1234_5678_0000_0000,
            },
        );
        c.bus.write64(
            SELECT_ANSWER,
            match seed / 15 % 3 {
                0 => 0,
                1 => wide(seed, 2),
                _ => 0x1234_5678_0000_0000,
            },
        );
        c.bus.write64(
            SCREEN_ANSWER,
            match seed / 8 % 4 {
                0 => 0,
                1 => SCREEN as u64,
                2 => wide(seed, SCREEN),
                _ => 0x1234_5678_0000_0000,
            },
        );
        c.bus.write64(
            FRAME_ANSWER,
            [0xffff, 0x1234, 0x1234_5678_0000_ffff, u64::MAX][seed as usize / 8 % 4],
        );
        c.bus.write64(
            ALLOC_ANSWER,
            match seed % 5 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => wide(seed, ALLOCATION),
            },
        );
        c.bus.write64(
            OPTIONS_ANSWER,
            match seed % 7 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => wide(seed / 4, OPTIONS),
            },
        );
        c.bus
            .write64(ACTIVATION_ANSWER, 0x8765_4321_8000_0000 | seed as u64);

        // Actual class/table/slot evidence: UIListBox constructor 0x399768
        // installs 0x494798; UIText uses 0x494588. No table is fabricated.
        for (table, slot, target) in [
            (FLOW_TABLE, 0x20, NEXT_STATE),
            (FLOW_TABLE, 0x28, PREVIOUS_STATE),
            (LIST_TABLE, SET_STATIC_SLOT, SET_STATIC),
            (TEXT_TABLE, SET_STATIC_SLOT, SET_STATIC),
            (TEXT_TABLE, 0x28, 0x003a_4a08),
            (MENU_TABLE, SET_STATIC_SLOT, SET_STATIC),
            (VECTOR_TABLE, SET_VISIBLE_SLOT, SET_VISIBLE),
            (LIST_TABLE, LIST_STYLE_SLOT, LIST_STYLE),
            (TEXT_TABLE, TEXT_STYLE_SLOT, TEXT_STYLE),
            (LIST_TABLE, 0x58, 0x003a_4af8),
            (VECTOR_TABLE, 0x58, 0x003a_3398),
        ] {
            assert_eq!(c.bus.read16(table + slot), 0);
            assert_eq!(c.bus.read32(table + slot + 4), target);
        }
    }

    macro_rules! boundary {
        ($test:ident, $old:path, $typed:ident, $entry:expr, $returns:expr, $seeds:expr,
         |$c:ident, $seed:ident| $setup:block) => {
            #[test]
            fn $test() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    if $returns {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                fn typed(c: &mut Cpu) {
                    $typed(c);
                    if $returns {
                        c.bus.write64(RESULT, c.g[V0][0]);
                    }
                }
                fakes::boundary_mapped(
                    old,
                    typed,
                    $seeds,
                    &|$c, $seed| {
                        base($c, $seed, $entry);
                        $setup
                    },
                    map,
                    &[],
                );
            }
        };
    }

    // Null widget, busy accept, both state-factory outcomes, back/reset,
    // options and changed-value paths, unknown and high-word action ids.
    boundary!(
        on_widget_action_boundary,
        ee::s02::f_00191c68__generated,
        on_widget_action_a,
        0x0019_1c68,
        false,
        144,
        |c, seed| {
            c.g[A1][0] = if seed % 13 == 0 {
                0
            } else {
                wide(seed, WIDGET)
            };
            c.g[A2][0] = [5, 6, 7, 9, 0, 4, 8, 10, 0x1_0000_0005][seed as usize % 9];
            c.bus
                .write32(POPUP + OBJECT_ID, if seed / 36 % 3 == 0 { 1 } else { 0 });
        }
    );

    // Matching/nonmatching hash; the loaded hash is signed and compared in
    // full width. Widget/self high halves must not change addressing.
    boundary!(
        widget_response_boundary,
        ee::s02::f_00191e08__generated,
        widget_response_a,
        0x0019_1e08,
        true,
        32,
        |c, seed| {
            let hash = crate::ui_boundaries::str_hash(c, 0x004a_13a0);
            c.bus.write32(
                WIDGET + OBJECT_HASH,
                if seed & 1 == 0 { hash } else { hash ^ u32::MAX },
            );
        }
    );

    boundary!(
        init_player_rows_boundary,
        ee::s02::f_001926f0__generated,
        init_player_rows_a,
        0x0019_26f0,
        true,
        24,
        |c, seed| {
            for offset in (0..0x34).step_by(4) {
                c.bus.write32(SELF + offset, 0xdead_0000 | seed);
            }
        }
    );

    // Missing rows, every slot, whole-register booleans, and replacement of a
    // later slot by the first callback.
    boundary!(
        set_rows_visible_boundary,
        ee::s02::f_00192740__generated,
        set_rows_visible_a,
        0x0019_2740,
        false,
        48,
        |c, seed| {
            c.g[A1][0] = [0, 1, u64::MAX, 0x1234_0000_0000][seed as usize % 4];
            for index in 0..8 {
                c.bus.write32(
                    SELF + ROW_ITEMS + index * 4,
                    if (seed + index) % 3 == 0 {
                        0
                    } else if seed % 5 == 0 {
                        OBJECTS
                    } else {
                        OBJECTS + index * 0x400
                    },
                );
            }
        }
    );

    // Includes the signed mask for index 7, zero shifts 8..31 and the
    // hardware's low-five-bit shift wrapping.
    boundary!(
        is_row_enabled_boundary,
        ee::s02::f_00192948__generated,
        is_row_enabled_a,
        0x0019_2948,
        true,
        384,
        |c, seed| {
            c.g[A1][0] = wide(seed, seed % 64);
            c.bus.write32(
                SELF + ROW_MASK,
                [0, u32::MAX, 0x8000_0000, 0x80, 0x40, 0x100][seed as usize / 64 % 6],
            );
        }
    );

    boundary!(
        bragging_rights_ctor_boundary,
        ee::s02::f_00192d00__generated,
        bragging_rights_ctor_a,
        0x0019_2d00,
        true,
        32,
        |c, seed| {
            c.g[A1][0] = wide(seed / 4, ENGINE);
        }
    );

    // All six immutable event cases plus invalid signed event types; optional
    // screen/menu/help, callback-repointed rules, and all eleven row names.
    boundary!(
        init_boundary,
        ee::s02::f_00191938__generated,
        init_a,
        0x0019_1938,
        false,
        96,
        |c, seed| {
            c.bus
                .write8(EVENT_TYPE, [0, 1, 2, 3, 4, 5, 6, 255][seed as usize % 8]);
        }
    );

    boundary!(
        get_rule_value_boundary,
        ee::s02::f_00192240__generated,
        get_rule_value_a,
        0x0019_2240,
        true,
        180,
        |c, seed| {
            c.g[A1][0] = wide(seed, seed % 18);
            c.bus
                .write32(RULE_FLAGS, 0x8135_79bd ^ seed.wrapping_mul(0x0123_4567));
            c.bus.write32(
                RULE_EXTRA_FLAGS,
                0xfdb9_7531 ^ seed.wrapping_mul(0x0765_4321),
            );
            c.bus
                .write32(RULE_VALUE, [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4]);
        }
    );

    // Signed/nonpositive/over-eleven counts, missing either widget, both
    // style branches and lookup mutation of the list id before it is read.
    boundary!(
        update_row_visibility_boundary,
        ee::s02::f_00192488__generated,
        update_row_visibility_a,
        0x0019_2488,
        false,
        72,
        |c, seed| {
            c.bus.write8(
                SELF + STATE_ROW_COUNT,
                [0, 1, 8, 11, 12, 127, 128, 255][seed as usize % 8],
            );
        }
    );

    // Every row of the eleven (rows past the rule count end the loop, missing list or text widgets
    // skip a row, rule 0 hides its list), all seven rule kinds through the mapping (rule `row %
    // 15`), the found-entry selection (the lists hold the rule's value: 0, 1 and the rule-2
    // word, so the undefined old stack read of a miss is never reached), the highlighted rule
    // zero and nonzero (missing menu: 0xff), arrows present or missing, frame found or not.
    boundary!(
        fill_rule_list_boundary,
        ee::s02::f_001913b8__generated,
        fill_rule_list_a,
        0x0019_13b8,
        false,
        96,
        |c, seed| {
            c.g[A1][0] = [
                0,
                1,
                5,
                0x7f,
                0x80,
                0xff,
                0x1_0000_0003,
                0x1234_5678_8000_0002,
            ][seed as usize % 8];
            c.bus.write8(
                SELF + STATE_ROW_COUNT,
                [0, 3, 8, 11, 12, 127, 128, 255][seed as usize / 8 % 8],
            );
            c.bus.write8(
                MENU + OBJECT_SELECTED_ROW,
                [0, 1, 2, 5, 0xff][seed as usize % 5],
            );
            let value = [0, 1, 0x8000_0000, u32::MAX][seed as usize % 4];
            c.bus
                .write32(RULE_FLAGS, 0x8135_79bd ^ seed.wrapping_mul(0x0123_4567));
            c.bus.write32(
                RULE_EXTRA_FLAGS,
                0xfdb9_7531 ^ seed.wrapping_mul(0x0765_4321),
            );
            c.bus.write32(RULE_VALUE, value);
            for index in 0..12 {
                let list = OBJECTS + index * 0x400;
                c.bus.write8(list + 0x318, 3);
                for (entry, word) in [0, 1, value].into_iter().enumerate() {
                    c.bus.write32(list + 0xa4 + 0x14 * entry as u32, word);
                }
            }
        }
    );

    boundary!(
        on_activate_boundary,
        ee::s02::f_00191c48__generated,
        on_activate_a,
        0x0019_1c48,
        false,
        24,
        |_c, _seed| {}
    );

    // Refill with signed-byte narrowing, unrelated notifications, value
    // changes for rule zero/nonzero, disabled/enabled, optional decorations,
    // missing frame, and a wide answer whose low word alone equals 0xffff.
    boundary!(
        on_widget_notify_boundary,
        ee::s02::f_00191e48__generated,
        on_widget_notify_a,
        0x0019_1e48,
        true,
        192,
        |c, seed| {
            c.g[A2][0] = [1, 1, 4, 9, 0, 2, 5, 0x1_0000_0001][seed as usize % 8];
            let row = if seed % 8 == 2 {
                [0, 1, 7, 0x7f, 0x80, 0xff, 0x1234_5678, 0x8000_0004][seed as usize / 8 % 8]
            } else {
                seed % 15
            };
            c.g[A3][0] = wide(seed, row);
        }
    );

    boundary!(
        set_rule_value_boundary,
        ee::s02::f_00192088__generated,
        set_rule_value_a,
        0x0019_2088,
        false,
        216,
        |c, seed| {
            c.g[A1][0] = wide(seed, seed % 18);
            c.g[A2][0] = [0, 1, 2, 3, u64::MAX, 0x1234_5678_8000_0000][seed as usize / 18 % 6];
            c.bus.write32(RULE_FLAGS, 0x8123_4567 ^ seed);
            c.bus.write32(RULE_EXTRA_FLAGS, 0xfedc_ba98 ^ seed);
            c.bus.write32(RULE_VALUE, 0xcafe_beef);
        }
    );

    // Both selected-value outcomes (including nonzero high word), every
    // real dependency mask, byte underflow/overflow/sign boundaries, and a
    // setter callback changing a future dependency counter.
    boundary!(
        apply_rule_dependencies_boundary,
        ee::s02::f_00192380__generated,
        apply_rule_dependencies_a,
        0x0019_2380,
        false,
        90,
        |c, seed| {
            c.bus.write32(WIDGET + OBJECT_ID, seed % 15);
        }
    );

    // Null owner/items, disabled and selected rows, both selected values;
    // the getter can replace the current row before the colour call.
    boundary!(
        update_row_colors_boundary,
        ee::s02::f_001927b0__generated,
        update_row_colors_a,
        0x0019_27b0,
        false,
        96,
        |c, seed| {
            c.bus.write32(SELF, if seed % 11 == 0 { 0 } else { OWNER });
            c.bus.write8(
                OWNER + OBJECT_SELECTED_ROW,
                [0, 3, 7, 8, 255][seed as usize % 5],
            );
            c.bus.write32(
                SELF + ROW_MASK,
                [0, 0xff, 0x55, 0x80, 0x100][seed as usize % 5],
            );
            for index in 0..8 {
                c.bus.write32(
                    SELF + ROW_ITEMS + index * 4,
                    if (seed + index) % 4 == 0 {
                        0
                    } else if seed % 7 == 0 {
                        OBJECTS
                    } else {
                        OBJECTS + index * 0x400
                    },
                );
            }
        }
    );

    // First/last/duplicate/no match and exact wide equality (lw sign
    // extension does not match an arbitrary high-word query).
    boundary!(
        find_row_index_boundary,
        ee::s02::f_00192918__generated,
        find_row_index_a,
        0x0019_2918,
        true,
        72,
        |c, seed| {
            let key = [0, 0x8000_0000, u32::MAX][seed as usize % 3];
            for index in 0..8 {
                c.bus.write32(SELF + ROW_ITEMS + index * 4, 0x1234 + index);
            }
            if seed % 9 != 8 {
                c.bus.write32(SELF + ROW_ITEMS + (seed % 8) * 4, key);
            }
            if seed % 5 == 0 {
                c.bus.write32(SELF + ROW_ITEMS, key);
            }
            c.g[A1][0] = if seed & 1 == 0 {
                sx(key)
            } else {
                wide(seed, key)
            };
        }
    );

    boundary!(
        set_row_mask_boundary,
        ee::s02::f_00192968__generated,
        set_row_mask_a,
        0x0019_2968,
        false,
        24,
        |c, seed| {
            c.g[A1][0] = wide(seed, seed.wrapping_mul(0x1234_5678));
        }
    );

    // Enabled/disabled/missing rows and missing named decorations, exact
    // eight-template order; callbacks replace a row and change a later mask.
    boundary!(
        hide_unused_rows_boundary,
        ee::s02::f_00192970__generated,
        hide_unused_rows_a,
        0x0019_2970,
        false,
        48,
        |c, seed| {
            c.g[A1][0] = wide(seed / 4, SCREEN);
            c.bus
                .write32(SELF + ROW_MASK, [0, 0xff, 0x55, 0xaa][seed as usize % 4]);
            for index in 0..8 {
                c.bus.write32(
                    SELF + ROW_ITEMS + index * 4,
                    if (seed + index) % 3 == 0 {
                        0
                    } else if seed % 7 == 0 {
                        OBJECTS
                    } else {
                        OBJECTS + index * 0x400
                    },
                );
            }
        }
    );
}
