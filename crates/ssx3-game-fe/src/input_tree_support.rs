//! Concrete UI node forwarding and menu input control flow.
//!
//! Group and Pair's flat traversal overrides are operator dispatch, not child
//! walks: they replace a2 with the full visitor, a1 with the full original this,
//! and call visitor slot +0x10. Their continuations read no argument lanes.
//! Incoming a3/t0-t3/f12-f15 reach that call unchanged.
//!
//! Menu never locally consumes incoming a3. Before its first local a3 kill
//! (0x39b2c0, or the corresponding later event block), however, it forwards that
//! lane not only to the selected onInput, but also to cUIInput queries and the
//! direction helpers. Those additional descendants are genuine legacy edges;
//! the seven onInput targets alone do not prove a closed a3 contract.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const VTABLE: u32 = 8;
const FLAGS: u32 = 0x14;
const SCREEN: u32 = 0x5c;
const CHILDREN: u32 = 0x74;
const MENU_FLAGS: u32 = 0x90;
const INPUT_MAP: u32 = 0x91;
const CURRENT_ROW: u32 = 0x95;
const ROW_OFFSET: u32 = 0x98;
const SELECTED: u32 = 0xa0;
const SCREEN_OWNER: u32 = 0xd0;
const STATE_SOUND: u32 = 0x14;
const PASSIVE: u64 = 1 << 5;
const FOCUS: u64 = 1 << 4;
const ENABLED: u64 = 1 << 3;
const GET_EVENT: u32 = 0x0039_ff78;
const PLAY_FRAME: u32 = 0x0039_c870;
const FIND_NEXT: u32 = 0x0039_ab50;
const FIND_PREVIOUS: u32 = 0x0039_ac48;
const SELECT_INDEX: u32 = 0x0039_ae98;
const LIST_GET_AT: u32 = 0x0039_7870;
const GET_STATE: u32 = 0x0039_ff50;
const GET_USER_DATA: u32 = 0x003a_0318;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

// Only an explicitly replaced argument prefix is written. In particular a
// callback may preserve OR clobber a higher lane before the next legacy edge.
fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_at(
    c: &mut Cpu,
    object: u64,
    table: u64,
    slot: u32,
    arguments: &[u64],
) -> Result<u64, Unwound> {
    assert!(arguments.len() < 8);
    let delta = c.lh(field(table, slot));
    let target = c.lw(field(table, slot + 4));
    let mut supplied = [0; 8];
    supplied[0] = sx((object as u32).wrapping_add(delta as u32));
    supplied[1..arguments.len() + 1].copy_from_slice(arguments);
    legacy_call(c, target as u32, &supplied[..arguments.len() + 1])
}

/// Compatibility entry for a mutable, full-width pointer-ABI list operator.
pub fn ui_group_accept(c: &mut Cpu, group: u64, visitor: u64) -> Result<u64, Unwound> {
    let table = c.lw(visitor as u32);
    virtual_at(c, visitor, table, 0x10, &[group, visitor])
}

/// Pair has the same flat operator call as Group; it does not flatten children.
pub fn ui_pair_accept(c: &mut Cpu, pair: u64, visitor: u64) -> Result<u64, Unwound> {
    let table = c.lw(visitor as u32);
    virtual_at(c, visitor, table, 0x10, &[pair, visitor])
}

fn group_adapter(c: &mut Cpu) {
    let (group, visitor, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(value) = ui_group_accept(c, group, visitor) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn pair_adapter(c: &mut Cpu) {
    let (pair, visitor, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(value) = ui_pair_accept(c, pair, visitor) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn input_state(
    c: &mut Cpu,
    menu: u64,
    input: u64,
    table: u64,
    mapping: u32,
    initial_selected: Option<u64>,
) -> Result<u64, Unwound> {
    let key = c.lb(field(menu, INPUT_MAP + mapping));
    if let Some(selected) = initial_selected {
        virtual_at(c, input, table, 0x10, &[key, selected])
    } else {
        virtual_at(c, input, table, 0x10, &[key])
    }
}

// A skipped play still leaves the event lookup's full result in a1. Return
// that real value so the next legacy caller can supply it without capturing
// a register-file continuation.
fn keyframer_event(c: &mut Cpu, object: u64, event: u64) -> Result<Option<u64>, Unwound> {
    let frame = legacy_call(c, GET_EVENT, &[object, event])?;
    if frame != 0xffff {
        let screen = c.lw(field(object, SCREEN));
        if screen != 0 {
            legacy_call(c, PLAY_FRAME, &[screen, frame, 1])?;
            return Ok(None);
        }
    }
    Ok(Some(frame))
}

fn menu_sound(
    c: &mut Cpu,
    menu: u64,
    sound: u64,
    default_listener: u64,
    pending_argument: Option<u64>,
) -> Result<bool, Unwound> {
    let state = if let Some(argument) = pending_argument {
        legacy_call(c, GET_STATE, &[menu, argument])?
    } else {
        legacy_call(c, GET_STATE, &[menu])?
    };
    let listener = c.lw(field(state, STATE_SOUND));
    let listener = if listener == 0 {
        default_listener
    } else {
        listener
    };
    if listener != 0 {
        let table = c.lw(listener as u32);
        virtual_at(c, listener, table, 0x10, &[sound, listener])?;
    }
    Ok(true)
}

fn menu_direction(
    c: &mut Cpu,
    menu: u64,
    input: u64,
    table: u64,
    previous_row: u64,
    forward: bool,
    default_listener: u64,
) -> Result<bool, Unwound> {
    let mapping = if forward { 3 } else { 2 };
    let direction = input_state(c, menu, input, table, mapping, None)?;
    let mut event = if forward { 7 } else { 6 };
    if direction != 0 && c.lw(field(menu, FLAGS)) & 1 == 0 {
        event += 2;
    }
    let pending_frame = keyframer_event(c, menu, event)?;
    let find = if forward { FIND_NEXT } else { FIND_PREVIOUS };
    let row = if let Some(frame) = pending_frame {
        legacy_call(c, find, &[menu, frame])?
    } else {
        legacy_call(c, find, &[menu])?
    };
    c.sb(field(menu, CURRENT_ROW), row);
    let changed = legacy_call(c, SELECT_INDEX, &[menu, previous_row])?;
    // The disabled-sound path precedes the old assignment of sound = 1.
    let sound = if c.lw(field(menu, MENU_FLAGS)) & 8 != 0 {
        0
    } else if changed != 0 {
        1
    } else {
        let selected = c.lw(field(menu, SELECTED));
        legacy_call(c, GET_USER_DATA, &[selected, 0])?
    };
    menu_sound(c, menu, sound, default_listener, None)
}

fn current_item(c: &mut Cpu, menu: u64) -> Result<u64, Unwound> {
    let row = c.lbu(field(menu, CURRENT_ROW)) as u32;
    let offset = c.lbu(field(menu, ROW_OFFSET)) as u32;
    legacy_call(
        c,
        LIST_GET_AT,
        &[sx(field(menu, CHILDREN)), sx(row.wrapping_sub(offset))],
    )
}

fn owner_widget_event(c: &mut Cpu, menu: u64, item: u64, event: u64) -> Result<(), Unwound> {
    let screen = c.lw(field(menu, SCREEN));
    let owner = c.lw(field(screen, SCREEN_OWNER));
    let table = c.lw(field(owner, VTABLE));
    virtual_at(c, owner, table, 0x98, &[item, event, owner])?;
    Ok(())
}

fn owner_menu_event(c: &mut Cpu, menu: u64, event: u64) -> Result<u64, Unwound> {
    let screen = c.lw(field(menu, SCREEN));
    let row = c.lbu(field(menu, CURRENT_ROW)) as u32;
    let owner = c.lw(field(screen, SCREEN_OWNER));
    let offset = c.lbu(field(menu, ROW_OFFSET)) as u32;
    let table = c.lw(field(owner, VTABLE));
    // The real fifth argument is the freshly loaded owner (old t0), not a
    // private local from before onWidgetEvent. The remaining t1-t3 stay live.
    virtual_at(
        c,
        owner,
        table,
        0xa0,
        &[menu, event, sx(row.wrapping_sub(offset)), owner],
    )
}

fn menu_focus_event(
    c: &mut Cpu,
    menu: u64,
    event: u64,
    sound_event: u64,
    default_listener: u64,
) -> Result<bool, Unwound> {
    let item = current_item(c, menu)?;
    owner_widget_event(c, menu, item, event)?;
    let response = owner_menu_event(c, menu, event + 1)?;
    if response & 0x100 != 0 {
        keyframer_event(c, item, sound_event)?;
    }
    let sound = if response & 1 != 0 {
        let selected = c.lw(field(menu, SELECTED));
        legacy_call(c, GET_USER_DATA, &[selected, 1])?
    } else if response & 0x10 != 0 {
        let selected = c.lw(field(menu, SELECTED));
        legacy_call(c, GET_USER_DATA, &[selected, 0])?
    } else {
        // All four focus continuations set a1 = 1 before testing bit 0x10.
        return menu_sound(c, menu, 0, default_listener, Some(1));
    };
    menu_sound(c, menu, sound, default_listener, None)
}

/// Handle a menu input using live guest widgets and Rust-owned control state.
///
/// `default_listener` is sx32(gp + 0x2968), the address of gUISoundNull.
/// Full-width object/input pointers, callback results and sound values remain
/// full-width wherever the old instructions did not explicitly narrow them.
pub fn ui_menu_handle_input(
    c: &mut Cpu,
    menu: u64,
    input: u64,
    default_listener: u64,
) -> Result<bool, Unwound> {
    let flags = c.lw(field(menu, FLAGS));
    if flags & PASSIVE != 0 {
        return Ok(false);
    }
    let selected = c.lw(field(menu, SELECTED));
    if selected == 0 || flags & FOCUS == 0 {
        return Ok(false);
    }
    let selected_flags = c.lw(field(selected, FLAGS));
    let initial_selected = if selected_flags & ENABLED != 0 && selected_flags & PASSIVE == 0 {
        let table = c.lw(field(selected, VTABLE));
        if virtual_at(c, selected, table, 0x78, &[input, selected])? != 0 {
            return Ok(true);
        }
        None
    } else {
        Some(selected)
    };

    let table = c.lw(field(input, VTABLE));
    let previous_row = c.lbu(field(menu, CURRENT_ROW));
    let down = input_state(c, menu, input, table, 3, initial_selected)?;
    let mut table = c.lw(field(input, VTABLE));
    let mut forward = down != 0 && c.lw(field(menu, FLAGS)) & 1 == 0;
    if !forward {
        let right = input_state(c, menu, input, table, 1, None)?;
        table = c.lw(field(input, VTABLE));
        forward = right != 0 && c.lw(field(menu, FLAGS)) & 1 != 0;
    }
    if forward {
        return menu_direction(c, menu, input, table, previous_row, true, default_listener);
    }

    let up = input_state(c, menu, input, table, 2, None)?;
    table = c.lw(field(input, VTABLE));
    let mut backward = up != 0 && c.lw(field(menu, FLAGS)) & 1 == 0;
    if !backward {
        let left = input_state(c, menu, input, table, 0, None)?;
        table = c.lw(field(input, VTABLE));
        backward = left != 0 && c.lw(field(menu, FLAGS)) & 1 != 0;
    }
    if backward {
        return menu_direction(c, menu, input, table, previous_row, false, default_listener);
    }

    // The input's vtable is reloaded only after a rejected query, just as at
    // 0x39b298/36c/440/514. The unary queries retain current a1 and higher lanes.
    for (slot, event, sound_event) in [(0x28, 5, 2), (0x30, 6, 3), (0x40, 8, 5), (0x38, 7, 4)] {
        if virtual_at(c, input, table, slot, &[])? != 0 {
            return menu_focus_event(c, menu, event, sound_event, default_listener);
        }
        table = c.lw(field(input, VTABLE));
    }
    if virtual_at(c, input, table, 0x20, &[])? == 0 {
        return Ok(false);
    }
    let item = current_item(c, menu)?;
    owner_widget_event(c, menu, item, 4)?;
    menu_sound(c, menu, 0, default_listener, None)
}

fn menu_adapter(c: &mut Cpu) {
    let (menu, input, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    let default_listener = sx((c.g[GP][0] as u32).wrapping_add(0x2968));
    if let Ok(accepted) = ui_menu_handle_input(c, menu, input, default_listener) {
        abi::set_ret(c, u32::from(accepted));
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_51a0, group_adapter, "cUIGroup_Accept"),
    (0x0039_bd38, pair_adapter, "UIPair_Accept"),
    (0x0039_b000, menu_adapter, "UIMenu_HandleInput"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use fakes::{fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f098;
    const MAGIC: u32 = 0x6e12_0018;
    const BASE: u32 = DATA + 0x150000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE: u32 = BASE + 8;
    const PRESERVE: u32 = BASE + 12;
    const CALLBACK_RESULT: u32 = BASE + 16;
    const OUTCOME: u32 = BASE + 24;
    const RESULT: u32 = BASE + 32;
    const UNWIND_PC: u32 = BASE + 40;
    const REPEAT: u32 = BASE + 44;
    const FIRST_RESULT: u32 = BASE + 48;
    const SELF: u32 = BASE + 0x1000;
    const VISITOR: u32 = BASE + 0x2000;
    const TABLE: u32 = BASE + 0x3000;
    const TABLE2: u32 = BASE + 0x3200;
    const JOURNAL: u32 = BASE + 0x10000;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | (u64::from([0, 0x1234_5678, u32::MAX][seed as usize % 3]) << 32)
    }

    fn record(c: &mut Cpu, target: u32) -> ([u64; 8], u32) {
        let arguments = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let index = c.bus.read32(COUNT);
        assert!(index < 64, "bounded UI tree input fixture");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x80;
        c.bus.write32(at, target);
        for (i, &argument) in arguments.iter().enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
        }
        for i in 0..4 {
            c.bus.write32(at + 0x48 + i * 4, c.f[12 + i as usize]);
        }
        (arguments, index)
    }

    fn finish_callback(c: &mut Cpu, target: u32, index: u32, result: u64) {
        let saved = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let floats = [c.f[12], c.f[13], c.f[14], c.f[15]];
        fakes::fake_call(c, target);
        if c.bus.read32(PRESERVE) != 0 {
            for (register, value) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(saved) {
                c.g[register][0] = value;
            }
            c.f[12..16].copy_from_slice(&floats);
        } else {
            for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[register][0] =
                    fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ i as u64);
            }
            for i in 0..4 {
                c.f[12 + i] =
                    fakes::mix(u64::from(target) ^ u64::from(index) << 24 ^ i as u64) as u32;
            }
        }
        c.g[V0][0] = result;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn operator_callback(c: &mut Cpu, target: u32) {
        let (arguments, index) = record(c, target);
        let visitor = arguments[2] as u32;
        let at = JOURNAL + index * 0x80;
        let visitor_table = c.bus.read32(visitor);
        let input = c.bus.read32(visitor + 4);
        c.bus.write32(at + 0x58, visitor_table);
        c.bus.write32(at + 0x5c, input);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(visitor, TABLE2);
            c.bus.write32(visitor + 4, index ^ 0x8123_4567);
            c.bus.write32(arguments[1] as u32 + FLAGS, index ^ 0x38);
        }
        let result = c.bus.read64(CALLBACK_RESULT);
        finish_callback(c, target, index, result);
    }

    macro_rules! operator_fake {
        ($fake:ident, $target:expr, $old:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake));
                }
                operator_callback(c, $target);
            }
        };
    }

    operator_fake!(
        input_operator,
        0x003a_4d00,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    operator_fake!(
        focus_operator,
        0x003a_4d70,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    fn slot(c: &mut Cpu, table: u32, offset: u32, delta: i16, target: u32) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write16(table + offset + 2, 0);
        c.bus.write32(table + offset + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        for at in [COUNT, MUTATE, OUTCOME, UNWIND_PC, REPEAT] {
            c.bus.write32(at, 0);
        }
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(PRESERVE, seed / 3 % 2);
        c.bus.write64(RESULT, 0);
        c.bus.write64(FIRST_RESULT, 0);
        c.bus.write64(
            CALLBACK_RESULT,
            [0, 1, 0x8000_0000_0000_0000, u64::MAX][seed as usize % 4],
        );
        for (i, reg) in [A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = wide(seed + i as u32, 0x8000_0010 ^ seed ^ i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3e80_0000 ^ seed.rotate_left(9) ^ i as u32;
        }
        c.g[A0][0] = wide(seed, SELF);
        c.g[A1][0] = wide(seed / 3, VISITOR);
    }

    fn operator_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        hook(0x003a_4d00, input_operator, prev_cell(input_operator));
        hook(0x003a_4d70, focus_operator, prev_cell(focus_operator));
        slot(
            c,
            TABLE,
            0x10,
            [-24, 20, -4][seed as usize % 3],
            0x003a_4d00,
        );
        slot(c, TABLE2, 0x10, -36, 0x003a_4d70);
        c.bus.write32(VISITOR, TABLE);
        c.bus.write32(VISITOR + 4, 0x8123_4567);
        c.bus.write32(REPEAT, u32::from(seed % 5 >= 2));
        c.bus.write32(MUTATE, u32::from(seed % 5 >= 2));
        if seed % 5 == 3 {
            c.bus.write32(UNWIND_AT, 0);
        } else if seed % 5 == 4 {
            c.bus.write32(UNWIND_AT, 1);
        }
    }

    fn finish(c: &mut Cpu, ra: u32) {
        if c.pc == ra {
            c.bus.write32(OUTCOME, 1);
            c.bus.write64(RESULT, c.g[V0][0]);
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    fn run_operator(c: &mut Cpu, implementation: GuestFn, entry: u32) {
        let (object, visitor, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
        implementation(c);
        if c.pc == ra as u32 && c.bus.read32(REPEAT) != 0 {
            c.bus.write64(FIRST_RESULT, c.g[V0][0]);
            c.g[A0][0] = object;
            c.g[A1][0] = visitor;
            c.g[RA][0] = ra;
            c.pc = entry;
            implementation(c);
        }
        finish(c, ra as u32);
    }

    fn new_group(c: &mut Cpu) {
        run_operator(c, group_adapter, 0x003a_51a0);
    }

    #[test]
    fn ui_group_accept_boundary() {
        // Signed deltas, wide this/visitor/results, mutable operator words,
        // preservation and clobber, and unwind on either of two visits.
        fakes::boundary(new_group, 60, &|c, seed| {
            operator_setup(c, seed, 0x003a_51a0);
        });
    }

    fn new_pair(c: &mut Cpu) {
        run_operator(c, pair_adapter, 0x0039_bd38);
    }

    #[test]
    fn ui_pair_accept_boundary() {
        // Pair independently retains the exact same mutable visitor contract.
        fakes::boundary(new_pair, 60, &|c, seed| {
            operator_setup(c, seed, 0x0039_bd38);
        });
    }

    const QUERY_COUNT: u32 = BASE + 0x80;
    const QUERY_RESULTS: u32 = BASE + 0x100;
    const INPUT_RESULTS: u32 = BASE + 0x180;
    const SELECTED_RESULT: u32 = BASE + 0x1c0;
    const OWNER_RESULT: u32 = BASE + 0x1c8;
    const CHANGE_RESULT: u32 = BASE + 0x1d0;
    const EVENT_RESULT: u32 = BASE + 0x1d8;
    const USER_RESULT: u32 = BASE + 0x1e0;
    const INPUT: u32 = BASE + 0x4000;
    const ITEM: u32 = BASE + 0x5000;
    const ITEM2: u32 = BASE + 0x5200;
    const INPUT_TABLE: u32 = BASE + 0x6000;
    const INPUT_TABLE2: u32 = BASE + 0x6200;
    const OWNER_TABLE: u32 = BASE + 0x6400;
    const OWNER_TABLE2: u32 = BASE + 0x6600;
    const ITEM_TABLE: u32 = BASE + 0x6800;
    const ITEM_TABLE2: u32 = BASE + 0x6a00;
    const SOUND_TABLE: u32 = BASE + 0x6c00;
    const SOUND_TABLE2: u32 = BASE + 0x6e00;
    const SCREEN_ONE: u32 = BASE + 0x7000;
    const SCREEN_TWO: u32 = BASE + 0x7200;
    const OWNER_ONE: u32 = BASE + 0x7400;
    const OWNER_TWO: u32 = BASE + 0x7600;
    const STATE: u32 = BASE + 0x7800;
    const LISTENER: u32 = BASE + 0x7a00;
    const DEFAULT_LISTENER: u32 = BASE + 0x7c00;
    const MUTATE_INPUT: u32 = 1;
    const MUTATE_OWNER: u32 = 2;
    const MUTATE_SELECTION: u32 = 4;
    const MUTATE_EVENT: u32 = 8;

    const BASE_INPUT: &[(u32, u32)] = &[
        (0x10, 0x001e_1138),
        (0x20, 0x001e_1148),
        (0x28, 0x001e_1150),
        (0x30, 0x001e_1158),
        (0x38, 0x001e_1160),
        (0x40, 0x001e_1168),
    ];
    const FE_INPUT: &[(u32, u32)] = &[
        (0x10, 0x0017_fdf0),
        (0x20, 0x0017_fea0),
        (0x28, 0x0017_fec0),
        (0x30, 0x0017_fee0),
        (0x38, 0x0017_ff00),
        (0x40, 0x0017_ff20),
    ];

    fn menu_callback(c: &mut Cpu, target: u32) {
        let (arguments, index) = record(c, target);
        let mutation = c.bus.read32(MUTATE);
        let result = if matches!(target, 0x001e_1138 | 0x0017_fdf0) {
            let query = c.bus.read32(QUERY_COUNT);
            assert!(query < 8);
            c.bus.write32(QUERY_COUNT, query + 1);
            if mutation & MUTATE_INPUT != 0 {
                c.bus.write32(INPUT + VTABLE, INPUT_TABLE2);
                let flags = c.bus.read32(SELF + FLAGS);
                c.bus.write32(SELF + FLAGS, flags ^ 1);
                // A late query must read its own map byte, not a saved array.
                c.bus.write8(SELF + INPUT_MAP + 2, 0x83);
            }
            c.bus.read64(QUERY_RESULTS + query * 8)
        } else if let Some(position) = BASE_INPUT
            .iter()
            .zip(FE_INPUT)
            .position(|(base, fe)| target == base.1 || target == fe.1)
        {
            c.bus.read64(INPUT_RESULTS + position as u32 * 8)
        } else {
            match target {
                0x003a_4bd8 | 0x003a_13e0 => {
                    if mutation & MUTATE_SELECTION != 0 {
                        c.bus.write32(SELF + SELECTED, ITEM2);
                        c.bus.write32(ITEM + VTABLE, ITEM_TABLE2);
                        c.bus.write32(ITEM + FLAGS, PASSIVE as u32);
                    }
                    c.bus.read64(SELECTED_RESULT)
                }
                GET_EVENT => {
                    if mutation & MUTATE_EVENT != 0 {
                        // The screen read follows this callback and may alias
                        // the currently selected item or the menu itself.
                        c.bus.write32(arguments[0] as u32 + SCREEN, SCREEN_TWO);
                    }
                    c.bus.read64(EVENT_RESULT)
                }
                PLAY_FRAME => 0x8000_0000_0000_0042,
                FIND_NEXT | FIND_PREVIOUS => {
                    if mutation & MUTATE_SELECTION != 0 {
                        c.bus.write32(SELF + SELECTED, ITEM2);
                        c.bus.write8(SELF + CURRENT_ROW, 0xf0);
                    }
                    0x8123_4567_0000_0086
                }
                SELECT_INDEX => c.bus.read64(CHANGE_RESULT),
                LIST_GET_AT => c.bus.read64(BASE + 0x1e8),
                0x003a_5b18 => {
                    if mutation & MUTATE_OWNER != 0 {
                        c.bus.write32(SELF + SCREEN, SCREEN_TWO);
                        c.bus.write32(SCREEN_TWO + SCREEN_OWNER, OWNER_TWO);
                        c.bus.write32(OWNER_TWO + VTABLE, OWNER_TABLE2);
                        c.bus.write8(SELF + CURRENT_ROW, 2);
                        c.bus.write8(SELF + ROW_OFFSET, 7);
                        c.bus.write32(SELF + SELECTED, ITEM2);
                    }
                    u64::MAX
                }
                0x003a_5b20 => c.bus.read64(OWNER_RESULT),
                GET_USER_DATA => {
                    let configured = c.bus.read64(USER_RESULT);
                    configured ^ arguments[1].wrapping_mul(0x8000_0000_0000_0001)
                }
                GET_STATE => {
                    if mutation & MUTATE_OWNER != 0 {
                        c.bus.write32(LISTENER, SOUND_TABLE2);
                    }
                    0xfedc_ba98_0000_0000 | u64::from(STATE)
                }
                0x001e_1078 | 0x001a_2e58 => arguments[1].rotate_left(17),
                _ => panic!("unexpected menu fixture edge {target:08x}"),
            }
        };
        finish_callback(c, target, index, result);
    }

    macro_rules! menu_fake {
        ($fake:ident, $target:expr, $old:path) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake));
                }
                menu_callback(c, $target);
            }
        };
    }

    menu_fake!(
        input_state_base,
        0x001e_1138,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_select_base,
        0x001e_1148,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_next_base,
        0x001e_1150,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_previous_base,
        0x001e_1158,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_option_base,
        0x001e_1160,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_misc_base,
        0x001e_1168,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_state_fe,
        0x0017_fdf0,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_select_fe,
        0x0017_fea0,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_next_fe,
        0x0017_fec0,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_previous_fe,
        0x0017_fee0,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_option_fe,
        0x0017_ff00,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        input_misc_fe,
        0x0017_ff20,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        selected_object,
        0x003a_4bd8,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        selected_scroll,
        0x003a_13e0,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        get_event,
        GET_EVENT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        play_frame,
        PLAY_FRAME,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        find_next,
        FIND_NEXT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        find_previous,
        FIND_PREVIOUS,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        select_index,
        SELECT_INDEX,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        get_at,
        LIST_GET_AT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        widget_event,
        0x003a_5b18,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        widget_menu,
        0x003a_5b20,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        get_user_data,
        GET_USER_DATA,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        get_state,
        GET_STATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        sound_base,
        0x001e_1078,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    menu_fake!(
        sound_fe,
        0x001a_2e58,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    fn install_menu_fakes() {
        for (target, fake, prev) in [
            (
                0x001e_1138,
                input_state_base as GuestFn,
                prev_cell(input_state_base),
            ),
            (0x001e_1148, input_select_base, prev_cell(input_select_base)),
            (0x001e_1150, input_next_base, prev_cell(input_next_base)),
            (
                0x001e_1158,
                input_previous_base,
                prev_cell(input_previous_base),
            ),
            (0x001e_1160, input_option_base, prev_cell(input_option_base)),
            (0x001e_1168, input_misc_base, prev_cell(input_misc_base)),
            (0x0017_fdf0, input_state_fe, prev_cell(input_state_fe)),
            (0x0017_fea0, input_select_fe, prev_cell(input_select_fe)),
            (0x0017_fec0, input_next_fe, prev_cell(input_next_fe)),
            (0x0017_fee0, input_previous_fe, prev_cell(input_previous_fe)),
            (0x0017_ff00, input_option_fe, prev_cell(input_option_fe)),
            (0x0017_ff20, input_misc_fe, prev_cell(input_misc_fe)),
            (0x003a_4bd8, selected_object, prev_cell(selected_object)),
            (0x003a_13e0, selected_scroll, prev_cell(selected_scroll)),
            (0x0039_ff78, get_event, prev_cell(get_event)),
            (0x0039_c870, play_frame, prev_cell(play_frame)),
            (0x0039_ab50, find_next, prev_cell(find_next)),
            (0x0039_ac48, find_previous, prev_cell(find_previous)),
            (0x0039_ae98, select_index, prev_cell(select_index)),
            (0x0039_7870, get_at, prev_cell(get_at)),
            (0x003a_5b18, widget_event, prev_cell(widget_event)),
            (0x003a_5b20, widget_menu, prev_cell(widget_menu)),
            (0x003a_0318, get_user_data, prev_cell(get_user_data)),
            (0x0039_ff50, get_state, prev_cell(get_state)),
            (0x001e_1078, sound_base, prev_cell(sound_base)),
            (0x001a_2e58, sound_fe, prev_cell(sound_fe)),
        ] {
            hook(target, fake, prev);
        }
    }

    fn menu_setup(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0039_b000);
        install_menu_fakes();
        c.g[A0][0] = wide(seed / 3, SELF);
        c.g[A1][0] = wide(seed, INPUT);
        c.g[GP][0] = sx(DEFAULT_LISTENER.wrapping_sub(0x2968));
        c.bus.write32(QUERY_COUNT, 0);
        for i in 0..8 {
            c.bus.write64(QUERY_RESULTS + i * 8, 0);
            c.bus.write64(INPUT_RESULTS + i * 8, 0);
        }
        for (at, value) in [
            (SELECTED_RESULT, 0),
            (OWNER_RESULT, 0),
            (CHANGE_RESULT, 0),
            (EVENT_RESULT, 0x81),
            (USER_RESULT, 0x1234_5678_89ab_cdef),
            (BASE + 0x1e8, wide(seed, ITEM)),
        ] {
            c.bus.write64(at, value);
        }
        // The game's own vtables (game data, not in the synthetic image) hold these entries with
        // no `this` adjustment; the fixture's tables copy them with adjustments of their own.
        for (real_table, entries, table, delta) in [
            (0x0046_dba8, BASE_INPUT, INPUT_TABLE, -12),
            (0x0046_d1d0, FE_INPUT, INPUT_TABLE2, 20),
        ] {
            for &(offset, target) in entries {
                slot(c, real_table, offset, 0, target);
                slot(c, table, offset, delta, target);
            }
        }
        for (real_table, offset, target) in [
            (0x0049_46c8, 0x98, 0x003a_5b18),
            (0x0049_46c8, 0xa0, 0x003a_5b20),
            (0x0046_dd60, 0x10, 0x001e_1078),
            (0x0046_9348, 0x10, 0x001a_2e58),
        ] {
            slot(c, real_table, offset, 0, target);
        }
        for (table, delta) in [(OWNER_TABLE, -16), (OWNER_TABLE2, 28)] {
            slot(c, table, 0x98, delta, 0x003a_5b18);
            slot(c, table, 0xa0, delta - 4, 0x003a_5b20);
        }
        slot(c, ITEM_TABLE, 0x78, -8, 0x003a_4bd8);
        slot(c, ITEM_TABLE2, 0x78, 16, 0x003a_13e0);
        slot(c, SOUND_TABLE, 0x10, -20, 0x001e_1078);
        slot(c, SOUND_TABLE2, 0x10, 24, 0x001a_2e58);
        c.bus.write32(SELF + FLAGS, (FOCUS | ENABLED) as u32);
        c.bus.write32(SELF + SELECTED, ITEM);
        c.bus.write32(SELF + MENU_FLAGS, 0);
        for i in 0..4 {
            c.bus.write8(SELF + INPUT_MAP + i, 0x80 + i as u8);
        }
        c.bus.write8(SELF + CURRENT_ROW, 7);
        c.bus.write8(SELF + ROW_OFFSET, 2);
        c.bus.write32(SELF + SCREEN, SCREEN_ONE);
        c.bus.write32(INPUT + VTABLE, INPUT_TABLE);
        for item in [ITEM, ITEM2] {
            c.bus.write32(item + FLAGS, ENABLED as u32);
            c.bus.write32(item + VTABLE, ITEM_TABLE);
            c.bus.write32(item + SCREEN, SCREEN_ONE);
        }
        c.bus.write32(SCREEN_ONE + SCREEN_OWNER, OWNER_ONE);
        c.bus.write32(SCREEN_TWO + SCREEN_OWNER, OWNER_TWO);
        c.bus.write32(OWNER_ONE + VTABLE, OWNER_TABLE);
        c.bus.write32(OWNER_TWO + VTABLE, OWNER_TABLE);
        c.bus.write32(STATE + STATE_SOUND, LISTENER);
        c.bus.write32(LISTENER, SOUND_TABLE);
        c.bus.write32(DEFAULT_LISTENER, SOUND_TABLE);
    }

    fn new_menu(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        menu_adapter(c);
        finish(c, ra);
    }

    #[test]
    fn ui_menu_handle_input_boundary() {
        // Every early return; selected enabled/disabled/passive/accepted;
        // both orientations of both directions, repeated direction query
        // true/false, changed/no-change/disabled direction sound; all four
        // focus events and select/no-input; owner flag bits 1/0x10/0x100;
        // missing event/screen/listener, default/null sound, high-only answers;
        // live input tables, menu flags, owner chains, indices and selection;
        // full a0-t3/f12-f15 journals, preserving and clobbering callbacks.
        // The second half also unwinds in early and late callbacks.
        fakes::boundary(new_menu, 480, &|c, seed| {
            menu_setup(c, seed);
            let case = seed % 24;
            let variant = seed / 24;
            let high = if variant % 2 == 0 { 1 } else { 1u64 << 40 };
            match case {
                0 => c.bus.write32(SELF + FLAGS, PASSIVE as u32),
                1 => c.bus.write32(SELF + SELECTED, 0),
                2 => c.bus.write32(SELF + FLAGS, ENABLED as u32),
                3 => c.bus.write64(SELECTED_RESULT, high),
                4 | 5 => {
                    // Vertical forward: first query chooses direction; third
                    // query either agrees (event 9) or disagrees (event 7).
                    c.bus.write64(QUERY_RESULTS, high);
                    c.bus
                        .write64(QUERY_RESULTS + 8, if case == 4 { high } else { 0 });
                }
                6 | 7 => {
                    c.bus.write32(SELF + FLAGS, (FOCUS | ENABLED | 1) as u32);
                    c.bus.write64(QUERY_RESULTS + 8, high);
                    c.bus
                        .write64(QUERY_RESULTS + 16, if case == 6 { high } else { 0 });
                }
                8 | 9 => {
                    c.bus.write64(QUERY_RESULTS + 16, high);
                    c.bus
                        .write64(QUERY_RESULTS + 24, if case == 8 { high } else { 0 });
                }
                10 | 11 => {
                    c.bus.write32(SELF + FLAGS, (FOCUS | ENABLED | 1) as u32);
                    c.bus.write64(QUERY_RESULTS + 24, high);
                    c.bus
                        .write64(QUERY_RESULTS + 32, if case == 10 { high } else { 0 });
                }
                12..=15 => {
                    let input_slot_index = [2, 3, 5, 4][(case - 12) as usize];
                    c.bus.write64(INPUT_RESULTS + input_slot_index * 8, high);
                }
                16 => c.bus.write64(INPUT_RESULTS + 8, high),
                17 => c.bus.write32(ITEM + FLAGS, 0),
                18 => c.bus.write32(ITEM + FLAGS, (ENABLED | PASSIVE) as u32),
                19 => {
                    // Selected aliases the menu; its first callback changes
                    // the very flags and selection the continuation uses.
                    c.bus.write32(SELF + VTABLE, ITEM_TABLE);
                    c.bus.write32(SELF + SELECTED, SELF);
                    c.bus.write64(INPUT_RESULTS + 2 * 8, high);
                }
                20 => {
                    c.bus.write64(QUERY_RESULTS, high);
                    c.bus.write32(MUTATE, MUTATE_INPUT);
                }
                21 => {
                    c.bus.write64(INPUT_RESULTS + 3 * 8, high);
                    c.bus.write32(MUTATE, MUTATE_INPUT | MUTATE_OWNER);
                }
                22 => {
                    c.bus.write64(QUERY_RESULTS, high);
                    c.bus.write32(MUTATE, MUTATE_SELECTION | MUTATE_EVENT);
                }
                _ => {
                    // A true up query on a horizontal menu must not move it.
                    c.bus.write32(SELF + FLAGS, (FOCUS | ENABLED | 1) as u32);
                    c.bus.write64(QUERY_RESULTS + 16, high);
                }
            }
            if case != 20 && case != 21 {
                let mutation = c.bus.read32(MUTATE);
                c.bus.write32(
                    MUTATE,
                    mutation
                        | if variant % 2 == 0 {
                            0
                        } else {
                            MUTATE_OWNER | MUTATE_SELECTION | MUTATE_EVENT
                        },
                );
            }
            c.bus
                .write64(CHANGE_RESULT, if variant % 3 == 0 { 0 } else { high });
            if variant % 3 == 2 {
                c.bus.write8(SELF + MENU_FLAGS, 8);
            }
            c.bus.write64(
                OWNER_RESULT,
                [0, 1, 0x10, 0x100, 0x101, 0x110, 0x111, 1 << 40][variant as usize % 8],
            );
            c.bus.write64(
                EVENT_RESULT,
                [0xffff, 0x81, 0x1234_5678_0000_ffff][variant as usize % 3],
            );
            if variant % 5 == 1 {
                c.bus.write32(SELF + SCREEN, 0);
                c.bus.write32(ITEM + SCREEN, 0);
                // Focus events require a screen independently of animation.
                if matches!(case, 12..=16 | 19 | 21) {
                    c.bus.write32(SELF + SCREEN, SCREEN_ONE);
                }
            }
            if variant % 3 != 0 {
                c.bus.write32(STATE + STATE_SOUND, 0);
            }
            if variant % 5 == 2 {
                c.bus.write32(STATE + STATE_SOUND, 0);
                c.g[GP][0] = sx(0u32.wrapping_sub(0x2968));
            }
            if variant >= 10 {
                c.bus.write64(OWNER_RESULT, 0x111);
                c.bus.write64(EVENT_RESULT, 0x81);
                c.bus.write32(SELF + SCREEN, SCREEN_ONE);
                c.bus.write32(ITEM + SCREEN, SCREEN_ONE);
                c.bus.write32(STATE + STATE_SOUND, LISTENER);
                c.g[GP][0] = sx(DEFAULT_LISTENER.wrapping_sub(0x2968));
                c.bus.write32(
                    UNWIND_AT,
                    [0, 1, 2, 4, 9, 10, 11, 13, 15, 16][(variant - 10) as usize],
                );
            }
        });
    }
}
