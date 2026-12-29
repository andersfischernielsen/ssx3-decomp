//! Concrete front-end input-query and menu-direction contracts.
//!
//! `cFEInput::getState(char)` replaces incoming a2 at 0x17fe00 with its own
//! `this`. Reference `include/input/input.h` binds the concrete nonvariadic
//! `cInput::getState(int)` to cInput_getState__FPvi (0x320c48); there is no
//! logical a2/a3 parameter. The listed source body's return continuation
//! consumes neither lane. Its full v0 survives despite the bool declaration.
//! Menu direction scans replace a2/a3 at 0x39aba8/ac or 0x39ac94/98 before
//! owner callbacks; their other
//! edge is the native, two-argument `UIList_GetAt`. Their continuations read
//! only the result and live menu/widget fields, never an incoming a2/a3.
//!
//! Genuine legacy edges still replace only their explicit argument prefix:
//! a callback's current opaque higher lanes are not entry snapshots.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const INPUT_BINDING: u32 = 0x18;
const EVAL_BOOL: u32 = 0x0032_0c48;
const FLAGS: u32 = 0x14;
const SCREEN: u32 = 0x5c;
const CHILDREN: u32 = 0x74;
const MENU_FLAGS: u32 = 0x90;
const CURRENT_ROW: u32 = 0x95;
const ROW_COUNT: u32 = 0x96;
const SCREEN_OWNER: u32 = 0xd0;
const VTABLE: u32 = 8;
const MENU_EVENT_SLOT: u32 = 0xa0;
const LIST_GET_AT: u32 = 0x0039_7870;
const PASSIVE: u64 = 0x20;
const WRAP: u64 = 0x80;
const SCROLL_MENU: u64 = 4;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Read a mapped UI key, preserving the binding evaluator's whole answer.
pub fn cfe_input_get_state(c: &mut Cpu, input: u64, key: i8) -> Result<u64, Unwound> {
    let state = if (0..8).contains(&key) {
        0x72 + key as u64
    } else {
        0
    };
    let binding = c.lw(field(input, INPUT_BINDING));
    // a2 is the old entry kill, not a third logical evaluator parameter.
    legacy_call(c, EVAL_BOOL, &[binding, state, input])
}

fn input_adapter(c: &mut Cpu) {
    let (input, key, ra) = (abi::arg64(c, 0), abi::arg64(c, 1) as i8, c.g[RA][0]);
    if let Ok(value) = cfe_input_get_state(c, input, key) {
        c.g[V0][0] = value;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn row_selectable(c: &mut Cpu, menu: u64, row: u8) -> Result<bool, Unwound> {
    if c.lw(field(menu, MENU_FLAGS)) & SCROLL_MENU != 0 {
        let screen = c.lw(field(menu, SCREEN));
        let owner = c.lw(field(screen, SCREEN_OWNER));
        let table = c.lw(field(owner, VTABLE));
        let delta = c.lh(field(table, MENU_EVENT_SLOT));
        let target = c.lw(field(table, MENU_EVENT_SLOT + 4));
        let adjusted = sx((owner as u32).wrapping_add(delta as u32));
        // The this-adjustment also left the freshly loaded owner in t0.
        Ok(legacy_call(
            c,
            target as u32,
            &[adjusted, menu, 1, u64::from(row), owner],
        )? != 0)
    } else {
        let item = legacy_call(c, LIST_GET_AT, &[sx(field(menu, CHILDREN)), u64::from(row)])?;
        Ok(c.lw(field(item, FLAGS)) & PASSIVE == 0)
    }
}

/// Find the next highlightable row, using a captured byte-sized retry budget.
pub fn ui_menu_find_next_selectable(c: &mut Cpu, menu: u64) -> Result<u8, Unwound> {
    let mut row = (c.lbu(field(menu, CURRENT_ROW)) as u8).wrapping_add(1);
    let mut remaining = c.lbu(field(menu, ROW_COUNT)) as u8;
    loop {
        if row < c.lbu(field(menu, ROW_COUNT)) as u8 {
            if row_selectable(c, menu, row)? {
                return Ok(row);
            }
            row = row.wrapping_add(1);
        } else if c.lw(field(menu, FLAGS)) & WRAP == 0 {
            return Ok(c.lbu(field(menu, CURRENT_ROW)) as u8);
        } else {
            row = 0;
        }
        remaining = remaining.wrapping_sub(1);
        if remaining == u8::MAX {
            return Ok(0);
        }
    }
}

fn next_adapter(c: &mut Cpu) {
    let (menu, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if let Ok(row) = ui_menu_find_next_selectable(c, menu) {
        abi::set_ret(c, u32::from(row));
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// Find the previous row. Only 0xff triggers wrapping, not a live upper bound.
pub fn ui_menu_find_prev_selectable(c: &mut Cpu, menu: u64) -> Result<u8, Unwound> {
    let mut row = (c.lbu(field(menu, CURRENT_ROW)) as u8).wrapping_sub(1);
    let mut remaining = c.lbu(field(menu, ROW_COUNT)) as u8;
    loop {
        if row != u8::MAX {
            if row_selectable(c, menu, row)? {
                return Ok(row);
            }
            row = row.wrapping_sub(1);
        } else if c.lw(field(menu, FLAGS)) & WRAP == 0 {
            return Ok(c.lbu(field(menu, CURRENT_ROW)) as u8);
        } else {
            row = (c.lbu(field(menu, ROW_COUNT)) as u8).wrapping_sub(1);
        }
        remaining = remaining.wrapping_sub(1);
        if remaining == u8::MAX {
            return Ok(0);
        }
    }
}

fn previous_adapter(c: &mut Cpu) {
    let (menu, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if let Ok(row) = ui_menu_find_prev_selectable(c, menu) {
        abi::set_ret(c, u32::from(row));
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0017_fdf0, input_adapter, "FEUIInput_IsDirection"),
    (0x0039_ab50, next_adapter, "UIMenu_FindNextSelectable"),
    (0x0039_ac48, previous_adapter, "UIMenu_FindPrevSelectable"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use fakes::{Map, fall_back, hook, prev_cell};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use ssx3_ee_rt::funcs::call_indirect;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f0b0;
    const MAGIC: u32 = 0x6e12_001a;
    const BASE: u32 = DATA + 0x1a0000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const PRESERVE: u32 = BASE + 8;
    const REPEAT: u32 = BASE + 12;
    const OUTCOME: u32 = BASE + 16;
    const RESULT: u32 = BASE + 24;
    const FIRST_RESULT: u32 = BASE + 32;
    const UNWIND_PC: u32 = BASE + 40;
    const CALLBACK_RESULT: u32 = BASE + 48;
    const MUTATE: u32 = BASE + 56;
    const ACCEPT_AT: u32 = BASE + 60;
    const NEW_COUNT: u32 = BASE + 64;
    const NEW_CURRENT: u32 = BASE + 68;
    const NEW_FLAGS: u32 = BASE + 72;
    const ITEM_ALIAS: u32 = BASE + 76;
    const NEW_MODE: u32 = BASE + 80;
    const SELF: u32 = BASE + 0x1000;
    const BINDING: u32 = BASE + 0x2000;
    const BINDING2: u32 = BASE + 0x2200;
    const SCREEN_ONE: u32 = BASE + 0x3000;
    const SCREEN_TWO: u32 = BASE + 0x3200;
    const OWNER_ONE: u32 = BASE + 0x4000;
    const OWNER_TWO: u32 = BASE + 0x4200;
    const TABLE_ONE: u32 = BASE + 0x5000;
    const TABLE_TWO: u32 = BASE + 0x5200;
    const ITEM: u32 = BASE + 0x6000;
    const JOURNAL: u32 = BASE + 0x10000;
    const ARGUMENTS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    const OWNER_CALLBACK: u32 = 0x003a_5b20;
    const MUTATE_COUNT: u32 = 1;
    const MUTATE_CURRENT: u32 = 2;
    const MUTATE_FLAGS: u32 = 4;
    const MUTATE_OWNER: u32 = 8;
    const MUTATE_MODE: u32 = 16;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | (u64::from([0, 0x8123_4567, u32::MAX][seed as usize % 3]) << 32)
    }

    // At genuine legacy calls, not after return: this also closes the
    // boundary helper's t0-t3/f14-f15 observation gap.
    fn record(c: &mut Cpu, target: u32) -> ([u64; 8], u32) {
        let arguments = ARGUMENTS.map(|reg| c.g[reg][0]);
        let index = c.bus.read32(COUNT);
        assert!(index < 512, "bounded input-contract fixture");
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
        let arguments = ARGUMENTS.map(|reg| c.g[reg][0]);
        let floats = [c.f[12], c.f[13], c.f[14], c.f[15]];
        fakes::fake_call(c, target);
        if c.bus.read32(PRESERVE) != 0 {
            for (reg, argument) in ARGUMENTS.into_iter().zip(arguments) {
                c.g[reg][0] = argument;
            }
            c.f[12..16].copy_from_slice(&floats);
        } else {
            for (i, reg) in ARGUMENTS.into_iter().enumerate() {
                c.g[reg][0] = fakes::mix(u64::from(target) ^ u64::from(index) << 32 ^ i as u64);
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

    fn eval_bool(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(eval_bool), ee::s10::f_00320c48__generated);
        }
        let (arguments, index) = record(c, EVAL_BOOL);
        let at = JOURNAL + index * 0x80;
        let binding_word = c.bus.read32(arguments[0] as u32);
        c.bus.write32(at + 0x58, binding_word);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(SELF + INPUT_BINDING, BINDING2);
            c.bus.write32(BINDING2, 0x8123_4567 ^ index);
        }
        let result = c.bus.read64(CALLBACK_RESULT);
        finish_callback(c, EVAL_BOOL, index, result);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        for at in [COUNT, REPEAT, OUTCOME, UNWIND_PC, MUTATE] {
            c.bus.write32(at, 0);
        }
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(PRESERVE, seed / 16 % 2);
        c.bus.write64(RESULT, 0);
        c.bus.write64(FIRST_RESULT, 0);
        c.bus.write64(
            CALLBACK_RESULT,
            [0, 1, 0x8000_0000_0000_0000, u64::MAX][(seed as usize / 16 + seed as usize / 4) % 4],
        );
        c.g[A0][0] = wide(seed / 3, SELF);
        for (i, reg) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = wide(seed + i as u32, 0x8000_0010 ^ seed ^ i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3e80_0000 ^ seed.rotate_left(9) ^ i as u32;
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

    fn run_input(c: &mut Cpu, implementation: GuestFn) {
        let (input, key, ra) = (abi::arg64(c, 0), abi::arg64(c, 1), c.g[RA][0]);
        implementation(c);
        if c.pc == ra as u32 && c.bus.read32(REPEAT) != 0 {
            c.bus.write64(FIRST_RESULT, c.g[V0][0]);
            c.g[A0][0] = input;
            c.g[A1][0] = key;
            c.g[RA][0] = ra;
            c.pc = 0x0017_fdf0;
            implementation(c);
        }
        let expected_calls = if c.bus.read32(REPEAT) != 0 && c.bus.read32(UNWIND_AT) != 0 {
            2
        } else {
            1
        };
        assert_eq!(c.bus.read32(COUNT), expected_calls);
        finish(c, ra as u32);
    }

    fn old_input(c: &mut Cpu) {
        run_input(c, ee::s02::f_0017fdf0__generated);
    }

    fn new_input(c: &mut Cpu) {
        run_input(c, input_adapter);
    }

    thread_local! {
        /// Set by the get-state fixture: the jump-table fragments of the old body under test run
        /// as generated code (their override slots hold the halting stub of
        /// `docs/porting/fragments.tsv`, the owner being typed).
        static INPUT_FRAGMENTS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    macro_rules! input_fragments {
        ($(($name:ident, $slot:ident, $generated:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if INPUT_FRAGMENTS.with(|on| on.get()) {
                        ee::s02::$generated(c)
                    } else {
                        fall_back(c, prev_cell($name), ee::s02::$generated)
                    }
                }
            )*
            /// The fragments of `CFEInput_GetState` back in their slots (gated).
            fn install_input_fragments() {
                $(hook(addr_of_mut!(ee::s02::$slot), $name, prev_cell($name));)*
                INPUT_FRAGMENTS.with(|on| on.set(true));
            }
        };
    }
    input_fragments!(
        (input_fragment_2c, OVERRIDE_0017FE2C, f_0017fe2c__generated),
        (input_fragment_34, OVERRIDE_0017FE34, f_0017fe34__generated),
        (input_fragment_3c, OVERRIDE_0017FE3C, f_0017fe3c__generated),
        (input_fragment_44, OVERRIDE_0017FE44, f_0017fe44__generated),
        (input_fragment_4c, OVERRIDE_0017FE4C, f_0017fe4c__generated),
        (input_fragment_54, OVERRIDE_0017FE54, f_0017fe54__generated),
        (input_fragment_5c, OVERRIDE_0017FE5C, f_0017fe5c__generated),
        (input_fragment_64, OVERRIDE_0017FE64, f_0017fe64__generated),
    );

    // The generator split the one listed source function's switch labels
    // into separate entries. Execute those real entries, without faking the
    // switch result or studying unrelated neighboring implementations.
    fn input_switch(c: &mut Cpu, target: u32, start: u32, end: u32) {
        assert!(
            (start, end) == (0x0017_fdf0, 0x0017_fe2c)
                || ((0x0017_fe2c..0x0017_fe7c).contains(&start) && end <= 0x0017_fe7c)
        );
        assert!(matches!(
            target,
            0x0017_fe2c
                | 0x0017_fe34
                | 0x0017_fe3c
                | 0x0017_fe44
                | 0x0017_fe4c
                | 0x0017_fe54
                | 0x0017_fe5c
                | 0x0017_fe64
                | 0x0017_fe68
        ));
        c.pc = target;
        call_indirect(c, target);
    }

    fn input_map(c: &mut Cpu, record: &[u64; 7]) -> Map {
        if matches!(
            record[0] as u32,
            0x0017_fe2c
                | 0x0017_fe34
                | 0x0017_fe3c
                | 0x0017_fe44
                | 0x0017_fe4c
                | 0x0017_fe54
                | 0x0017_fe5c
                | 0x0017_fe64
                | 0x0017_fe68
        ) {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, record)
        }
    }

    #[test]
    fn cfe_input_get_state_boundary() {
        // All eight keys; signed/out-of-range keys and wide incoming key
        // words; whole 64-bit results; binding aliases this; a second query
        // after a live binding mutation; preserving/clobbering callbacks;
        // unwind from the first or the second evaluator call.
        fakes::boundary_mapped(
            old_input,
            new_input,
            128,
            &|c, seed| {
                setup(c, seed, 0x0017_fdf0);
                hook(
                    addr_of_mut!(ee::s10::OVERRIDE_00320C48),
                    eval_bool,
                    prev_cell(eval_bool),
                );
                c.hooks.jump_out = input_switch;
                install_input_fragments();
                // The old body's jump table over the key (`0x45d530`, eight words: key k loads
                // state 0x72 + k at `0x17fe2c + 8k`). Its targets are function starts of the
                // generated code, so the oracle does not lay them over the synthetic image.
                let table: [u32; 8] = std::array::from_fn(|k| 0x0017_fe2c + 8 * k as u32);
                difftest::put_words(c, 0x0045_d530, &table);
                let keys: [i8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 127, -128, -1, -64, 64, 15, -2];
                let key = keys[seed as usize % keys.len()];
                c.g[A1][0] = wide(seed / 5, 0x1234_5600 | u32::from(key as u8));
                let binding = if seed % 3 == 0 { SELF } else { BINDING };
                c.bus.write32(SELF + INPUT_BINDING, binding);
                c.bus.write32(binding, 0x7654_3210 ^ seed);
                c.bus.write32(BINDING2, 0x8123_4567);
                let variant = seed / 16;
                c.bus.write32(REPEAT, u32::from(variant >= 2));
                c.bus.write32(MUTATE, u32::from(variant >= 2));
                if variant == 4 || variant == 6 {
                    c.bus.write32(UNWIND_AT, 0);
                } else if variant == 5 || variant == 7 {
                    c.bus.write32(UNWIND_AT, 1);
                }
            },
            input_map,
            &[],
        );
    }

    fn mutate_menu(c: &mut Cpu, index: u32) {
        if index != 0 {
            return;
        }
        let mutation = c.bus.read32(MUTATE);
        if mutation & MUTATE_COUNT != 0 {
            let count = c.bus.read32(NEW_COUNT) as u8;
            c.bus.write8(SELF + ROW_COUNT, count);
        }
        if mutation & MUTATE_CURRENT != 0 {
            let current = c.bus.read32(NEW_CURRENT) as u8;
            c.bus.write8(SELF + CURRENT_ROW, current);
        }
        if mutation & MUTATE_FLAGS != 0 {
            let flags = c.bus.read32(NEW_FLAGS);
            c.bus.write32(SELF + FLAGS, flags);
        }
        if mutation & MUTATE_OWNER != 0 {
            c.bus.write32(SELF + SCREEN, SCREEN_TWO);
            c.bus.write32(SCREEN_TWO + SCREEN_OWNER, OWNER_TWO);
            c.bus.write32(OWNER_ONE + VTABLE, TABLE_TWO);
            c.bus.write16(TABLE_ONE + MENU_EVENT_SLOT, (-48i16) as u16);
        }
        if mutation & MUTATE_MODE != 0 {
            let mode = c.bus.read32(NEW_MODE);
            c.bus.write32(SELF + MENU_FLAGS, mode);
        }
    }

    fn menu_callback(c: &mut Cpu, target: u32) {
        let (_, index) = record(c, target);
        let at = JOURNAL + index * 0x80;
        let flags = c.bus.read32(SELF + FLAGS);
        let mode = c.bus.read32(SELF + MENU_FLAGS);
        let current = c.bus.read8(SELF + CURRENT_ROW);
        let count = c.bus.read8(SELF + ROW_COUNT);
        c.bus.write32(at + 0x58, flags);
        c.bus.write32(at + 0x5c, mode);
        c.bus.write8(at + 0x60, current);
        c.bus.write8(at + 0x61, count);
        let accepted = index >= c.bus.read32(ACCEPT_AT);
        mutate_menu(c, index);
        let result = if target == LIST_GET_AT {
            let item = match c.bus.read32(ITEM_ALIAS) {
                1 => SELF,
                2 => SELF + 0x80,
                _ => ITEM + (index % 2) * 0x100,
            };
            let flags = c.bus.read32(item + FLAGS);
            c.bus.write32(
                item + FLAGS,
                (flags & !(PASSIVE as u32)) | if accepted { 0 } else { PASSIVE as u32 },
            );
            wide(index, item)
        } else if accepted {
            c.bus.read64(CALLBACK_RESULT)
        } else {
            0
        };
        finish_callback(c, target, index, result);
    }

    fn list_get_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(list_get_at), ee::s13::f_00397870__generated);
        }
        menu_callback(c, LIST_GET_AT);
    }

    fn owner_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(owner_callback), ee::s13::f_003a5b20__generated);
        }
        menu_callback(c, OWNER_CALLBACK);
    }

    fn slot(c: &mut Cpu, table: u32, delta: i16) {
        c.bus.write16(table + MENU_EVENT_SLOT, delta as u16);
        c.bus.write16(table + MENU_EVENT_SLOT + 2, 0);
        c.bus.write32(table + MENU_EVENT_SLOT + 4, OWNER_CALLBACK);
    }

    fn menu_setup(c: &mut Cpu, seed: u32, entry: u32, forward: bool) {
        setup(c, seed, entry);
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_00397870),
            list_get_at,
            prev_cell(list_get_at),
        );
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A5B20),
            owner_callback,
            prev_cell(owner_callback),
        );
        let case = seed % 32;
        let variant = seed / 32;
        c.bus.write32(PRESERVE, u32::from(variant % 2 == 0));
        c.bus.write32(
            UNWIND_AT,
            match variant {
                2 => 0,
                3 => 1,
                4 => 2,
                5 => 250,
                _ => u32::MAX,
            },
        );
        c.bus.write64(
            CALLBACK_RESULT,
            [1, 0x8000_0000_0000_0000, u64::MAX][seed as usize % 3],
        );
        c.bus.write32(ITEM_ALIAS, 0);
        c.bus.write32(NEW_COUNT, 0);
        c.bus.write32(NEW_CURRENT, 197);
        c.bus.write32(NEW_FLAGS, 0);
        c.bus.write32(NEW_MODE, 0);
        let mut current = if forward { 0u8 } else { 3u8 };
        let mut count = 4u8;
        let mut wrap = false;
        let mut owner = false;
        let mut accept_at = 0;
        let mut mutation = 0;
        match case {
            0 => {
                current = 0;
                count = 0;
            }
            1 => current = if forward { 3 } else { 0 },
            2 => {
                current = if forward { 3 } else { 0 };
                wrap = true;
                owner = true;
            }
            3 => current = if forward { 255 } else { 1 },
            4 => {}
            5 => accept_at = 1,
            6 => accept_at = u32::MAX,
            7 => {
                wrap = true;
                accept_at = u32::MAX;
            }
            8 => owner = true,
            9 => {
                owner = true;
                accept_at = 1;
            }
            10 => {
                owner = true;
                accept_at = u32::MAX;
            }
            11 => {
                owner = true;
                wrap = true;
                accept_at = u32::MAX;
            }
            12 => {
                current = 0;
                count = 0;
                wrap = true;
            }
            13 => {
                current = 0;
                count = 1;
                wrap = true;
            }
            14 => {
                current = if forward { 254 } else { 0 };
                count = 255;
                wrap = true;
                owner = true;
            }
            15 => {
                owner = true;
                accept_at = u32::MAX;
                mutation = MUTATE_COUNT | MUTATE_CURRENT;
            }
            16 => {
                accept_at = 1;
                mutation = MUTATE_CURRENT;
            }
            17 => {
                current = if forward { 2 } else { 1 };
                owner = true;
                wrap = true;
                accept_at = u32::MAX;
                mutation = MUTATE_FLAGS | MUTATE_CURRENT;
            }
            18 => {
                current = if forward { 2 } else { 1 };
                accept_at = 1;
                mutation = MUTATE_FLAGS;
                c.bus.write32(NEW_FLAGS, WRAP as u32);
            }
            19 => {
                owner = true;
                accept_at = 1;
                mutation = MUTATE_OWNER;
            }
            20 => {
                owner = true;
                accept_at = 1;
                mutation = MUTATE_MODE;
            }
            21 => {
                accept_at = 1;
                mutation = MUTATE_MODE;
                c.bus.write32(NEW_MODE, SCROLL_MENU as u32);
            }
            22 => {
                current = if forward { 255 } else { 2 };
                count = 1;
                owner = true;
                wrap = true;
                accept_at = 1;
            }
            23 | 24 => {
                wrap = true;
                accept_at = 1;
                c.bus.write32(ITEM_ALIAS, case - 22);
            }
            25 => {
                current = if forward { 0 } else { 2 };
                count = 2;
                owner = true;
                wrap = true;
                accept_at = u32::MAX;
                mutation = MUTATE_COUNT;
                c.bus.write32(NEW_COUNT, 250);
            }
            26 => {
                current = if forward { 0 } else { 2 };
                count = 250;
                accept_at = 1;
                mutation = MUTATE_COUNT;
                c.bus.write32(NEW_COUNT, 1);
            }
            27 | 28 => {
                current = if forward { 0 } else { 254 };
                count = 255;
                owner = case == 27;
                wrap = true;
                accept_at = u32::MAX;
            }
            29 => {
                current = 200;
                count = 3;
            }
            30 => {
                owner = true;
                accept_at = 1;
                mutation = MUTATE_OWNER;
            }
            31 => {
                current = if forward { 255 } else { 2 };
                count = 0;
                wrap = true;
                owner = true;
                accept_at = 1;
            }
            _ => unreachable!(),
        }
        c.bus.write32(MUTATE, mutation);
        c.bus.write32(ACCEPT_AT, accept_at);
        c.bus
            .write32(SELF + FLAGS, if wrap { WRAP as u32 } else { 0 });
        c.bus.write32(
            SELF + MENU_FLAGS,
            if owner { SCROLL_MENU as u32 } else { 0 },
        );
        c.bus.write8(SELF + CURRENT_ROW, current);
        c.bus.write8(SELF + ROW_COUNT, count);
        c.bus.write32(SELF + SCREEN, SCREEN_ONE);
        c.bus.write32(SCREEN_ONE + SCREEN_OWNER, OWNER_ONE);
        c.bus.write32(SCREEN_TWO + SCREEN_OWNER, OWNER_TWO);
        c.bus.write32(OWNER_ONE + VTABLE, TABLE_ONE);
        c.bus.write32(OWNER_TWO + VTABLE, TABLE_TWO);
        slot(c, TABLE_ONE, [-28, 20, -4][seed as usize % 3]);
        slot(c, TABLE_TWO, 36);
        if case == 30 {
            c.bus.write32(SELF + SCREEN, SELF);
            c.bus.write32(SELF + SCREEN_OWNER, SELF);
            c.bus.write32(SELF + VTABLE, TABLE_ONE);
        }
        for item in [ITEM, ITEM + 0x100] {
            c.bus.write32(item + FLAGS, 0x8123_4500);
        }
    }

    fn run_menu(c: &mut Cpu, implementation: GuestFn) {
        let ra = c.g[RA][0] as u32;
        implementation(c);
        finish(c, ra);
    }

    fn old_next(c: &mut Cpu) {
        run_menu(c, ee::s13::f_0039ab50__generated);
    }

    fn new_next(c: &mut Cpu) {
        run_menu(c, next_adapter);
    }

    #[test]
    fn ui_menu_find_next_selectable_boundary() {
        // Empty/one/255 rows; byte overflow; wrap/no-wrap; passive retries
        // and exhaustion; both list and owner acceptance (including high-only
        // true); signed deltas and wide menu/pointer answers; live count,
        // current, wrap, mode and owner-chain changes; widget/owner/menu
        // aliases; preserving/clobbering callbacks and unwinds at 0/1/2/250.
        // A byte retry budget bounds every fixture, including all-reject.
        fakes::boundary(old_next, new_next, 192, &|c, seed| {
            menu_setup(c, seed, 0x0039_ab50, true);
        });
    }

    fn old_previous(c: &mut Cpu) {
        run_menu(c, ee::s13::f_0039ac48__generated);
    }

    fn new_previous(c: &mut Cpu) {
        run_menu(c, previous_adapter);
    }

    #[test]
    fn ui_menu_find_prev_selectable_boundary() {
        // The same cases exercise previous-row underflow and zero-count wrap
        // to 0xff, plus rows beyond the live count (no upper-bound check).
        // First/later/last retry unwinds cover both genuine call sites.
        fakes::boundary(old_previous, new_previous, 192, &|c, seed| {
            menu_setup(c, seed, 0x0039_ac48, false);
        });
    }
}
