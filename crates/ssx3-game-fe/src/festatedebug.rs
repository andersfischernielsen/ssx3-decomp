//! Native keyboard initialization/input and character-selection construction.
//!
//! The UI and state fields remain shared with legacy readers. Names and characters remain
//! Rust values through the native text boundary.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::keyboard_support::{keyboard_cursor_name, keyboard_key_name, keyboard_screen_set_text};
use crate::text_support::{set_string, set_string_bytes};
use crate::ui_boundaries::{str_hash, str_hash_bytes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const STATE_VTABLE: u32 = 0x08;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_PLAYER_MASK: u32 = 0x15;
const CHAR_PLAYER_COUNT: u32 = 0x44;
const CHAR_SELECTION: u32 = 0x48;
const CHAR_PREVIOUS_SELECTION: u32 = 0x4c;
const CHAR_ENABLED: u32 = 0x54;
const ENGINE_MODULE: u32 = 0;
const CHAR_SELECT_VTABLE: u32 = 0x0046_d000;

const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const MODULE_PLAYER_MASK: u32 = 0x001a_1cd0;
const FIND_OBJECT: u32 = 0x0039_d860;
const CURSOR_LEFT: u32 = 0x0018_0618;
const CURSOR_RIGHT: u32 = 0x0018_0678;
const CURSOR_UP: u32 = 0x0018_06d8;
const CURSOR_DOWN: u32 = 0x0018_0768;
const TYPE_KEY: u32 = 0x0018_0840;
const TOGGLE_CAPS: u32 = 0x0018_07c8;

const UI_VTABLE: u32 = 0x08;
const UI_VISIBLE_SLOT: u32 = 0x48;
const VIRTUAL_FUNCTION: u32 = 4;
const KEYBOARD_TEXT: u32 = 0xec;
const KEYBOARD_SELECTION: u32 = 0x170;
const INPUT_ACTIONS: [(u32, u32); 6] = [
    (0x98, CURSOR_LEFT),
    (0xa0, CURSOR_RIGHT),
    (0x88, CURSOR_UP),
    (0x90, CURSOR_DOWN),
    (0x28, TYPE_KEY),
    (0xd0, TOGGLE_CAPS),
];
const SPECIAL_KEY_NAMES: [u32; 3] = [0x0045_d570, 0x0045_d588, 0x0045_d5a0];
const SPECIAL_KEY_TEXT: [u32; 3] = [0x004a_1370, 0x004a_1378, 0x004a_1380];
const SPECIAL_CURSOR_NAMES: [u32; 3] = [0x0045_d5b0, 0x0045_d5c0, 0x0045_d5d0];
const INITIAL_CURSOR_NAME: u32 = 0x0045_d5e0;
const TEXT_FIELD_NAME: u32 = 0x0045_d5f0;
const EMPTY_TEXT: u32 = 0x004a_1388;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

// Pointer returns and virtual predicates are tested/forwarded as whole registers.
fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn fe_state_char_select_ctor(
    c: &mut Cpu,
    this: u64,
    owner: u64,
    count: i8,
) -> Result<u64, Unwound> {
    gcall_wide(c, UI_STATE_CTOR, &[this, owner])?;
    c.sw(field(this, STATE_VTABLE), CHAR_SELECT_VTABLE as u64);
    c.sw(field(this, STATE_KIND), 9);
    c.sw(field(this, CHAR_ENABLED), 1);
    c.sb(field(this, CHAR_PLAYER_COUNT), count as u8 as u64);
    c.sw(field(this, CHAR_SELECTION), 0);
    c.sw(field(this, CHAR_PREVIOUS_SELECTION), 0);
    let engine = c.lw(field(this, STATE_ENGINE));
    let module = c.lw(field(engine, ENGINE_MODULE));
    let mut mask = u8::MAX;
    for player in 0..count.max(0) {
        let used = gcall_wide(c, MODULE_PLAYER_MASK, &[module, player as u64])?;
        mask &= !(used as u8);
    }
    c.sb(field(this, STATE_PLAYER_MASK), mask as u64);
    Ok(this)
}

fn find_named(c: &mut Cpu, screen: u64, name: u64) -> Result<u64, Unwound> {
    let hash = str_hash(c, name as u32);
    gcall_wide(c, FIND_OBJECT, &[screen, sx(hash)])
}

fn find_named_bytes(c: &mut Cpu, screen: u64, name: &[u8]) -> Result<u64, Unwound> {
    gcall_wide(c, FIND_OBJECT, &[screen, sx(str_hash_bytes(name))])
}

fn set_visible(c: &mut Cpu, object: u64, visible: bool) -> Flow {
    let table = c.lw(field(object, UI_VTABLE));
    let entry = field(table, UI_VISIBLE_SLOT);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(VIRTUAL_FUNCTION)) as u32;
    let adjusted = sx((object as u32).wrapping_add(delta));
    gcall_wide(c, target, &[adjusted, u64::from(visible)])?;
    Ok(())
}

pub fn keyboard_screen_init_keys(c: &mut Cpu, this: u64, screen: u64) -> Flow {
    for (name, text) in SPECIAL_KEY_NAMES.into_iter().zip(SPECIAL_KEY_TEXT) {
        let object = find_named(c, screen, name as u64)?;
        if object != 0 {
            set_visible(c, object, true)?;
            set_string(c, object, text as u64)?;
        }
    }
    for name in SPECIAL_CURSOR_NAMES {
        let object = find_named(c, screen, name as u64)?;
        if object != 0 {
            set_visible(c, object, false)?;
        }
    }

    for (start, end, first) in [(10u32, 36u32, b'A'), (0, 10, b'0')] {
        for key in start..end {
            let character = first + (key - start) as u8;
            let name = keyboard_key_name(key as u64);
            let object = find_named_bytes(c, screen, &name)?;
            if object != 0 {
                set_string_bytes(c, object, &[character])?;
            }
            let name = keyboard_cursor_name(key as u64);
            let object = find_named_bytes(c, screen, &name)?;
            if object != 0 {
                set_visible(c, object, false)?;
            }
        }
    }

    let object = find_named(c, screen, INITIAL_CURSOR_NAME as u64)?;
    if object != 0 {
        set_visible(c, object, true)?;
    }
    keyboard_screen_set_text(c, this as u32, EMPTY_TEXT as u64)?;
    let object = find_named(c, screen, TEXT_FIELD_NAME as u64)?;
    if object != 0 {
        // Callbacks in the setter can still change this live compatibility string.
        set_string(c, object, sx(field(this, KEYBOARD_TEXT)))?;
    }
    Ok(())
}

pub fn keyboard_screen_handle_input(c: &mut Cpu, this: u64, input: u64) -> Result<u32, Unwound> {
    let selection = c.lw(field(this, KEYBOARD_SELECTION));
    let name = keyboard_cursor_name(selection);
    let cursor = find_named_bytes(c, this, &name)?;
    if cursor != 0 {
        set_visible(c, cursor, false)?;
    }

    for (slot, action) in INPUT_ACTIONS {
        // A query can replace the input's vtable; the next query sees that replacement.
        let table = c.lw(field(input, UI_VTABLE));
        let entry = field(table, slot);
        let delta = c.lh(entry) as u32;
        let target = c.lw(entry.wrapping_add(VIRTUAL_FUNCTION)) as u32;
        let adjusted = sx((input as u32).wrapping_add(delta));
        if gcall_wide(c, target, &[adjusted])? != 0 {
            gcall_wide(c, action, &[this])?;
            break;
        }
    }

    let selection = c.lw(field(this, KEYBOARD_SELECTION));
    let name = keyboard_cursor_name(selection);
    let cursor = find_named_bytes(c, this, &name)?;
    if cursor != 0 {
        set_visible(c, cursor, true)?;
    }
    Ok(1)
}

fn fe_state_char_select_ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let owner = abi::arg64(c, 1);
    let count = abi::arg(c, 2) as i8;
    let ra = c.g[RA][0];
    if let Ok(result) = fe_state_char_select_ctor(c, this, owner, count) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn keyboard_screen_init_keys_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let screen = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if keyboard_screen_init_keys(c, this, screen).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn keyboard_screen_handle_input_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let input = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = keyboard_screen_handle_input(c, this, input) {
        abi::set_ret(c, result);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_1090,
        fe_state_char_select_ctor_a,
        "cFEStateCharSelect_ctor",
    ),
    (
        0x0018_0b60,
        keyboard_screen_init_keys_a,
        "KeyboardScreen_InitKeys",
    ),
    (
        0x0018_0ef0,
        keyboard_screen_handle_input_a,
        "KeyboardScreen_HandleInput",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::cell::{Cell, RefCell};

    const GATE: u32 = DATA + 0x3f03c;
    const MAGIC: u32 = 0x6e12_0004;
    const BASE: u32 = DATA + 0x7c000;
    const STATE: u32 = BASE;
    const SCREEN: u32 = BASE + 0x180;
    const ENGINE: u32 = BASE + 0x188;
    const OTHER_ENGINE: u32 = BASE + 0x18c;
    const MODULE: u32 = BASE + 0x190;
    const OTHER_MODULE: u32 = BASE + 0x194;
    const WIDGET: u32 = BASE + 0x200;
    const OTHER_WIDGET: u32 = BASE + 0x300;
    const VISIBLE_TABLE: u32 = BASE + 0x400;
    const OTHER_VISIBLE_TABLE: u32 = BASE + 0x500;
    const INPUT: u32 = BASE + 0x600;
    const INPUT_TABLE: u32 = BASE + 0x610;
    const OTHER_INPUT_TABLE: u32 = BASE + 0x700;
    const TEXT_COPY: u32 = BASE + 0x800;
    // The fakes stand in for the real virtual targets of cUIText's table (0x494588) and
    // cUIInput's (0x46d1d0); the fixtures write their own tables.
    const KEY_PREFIX_TEXT: u32 = 0x0045_d550;
    const CURSOR_PREFIX_TEXT: u32 = 0x004a_1368;
    const ARROW_LEFT_TEXT: u32 = 0x004a_1350;
    const ARROW_RIGHT_TEXT: u32 = 0x0045_d560;
    const SPACE_TEXT: u32 = 0x004a_1358;
    const END_TEXT: u32 = 0x004a_1360;
    const STR_HASH: u32 = 0x0031_7670;
    const HASH_ELF: u32 = 0x0031_7618;
    const GET_KEY_NAME: u32 = 0x0018_09b0;
    const GET_CURSOR_NAME: u32 = 0x0018_0a90;
    const STRCAT: u32 = 0x0041_62d0;
    const SET_STRING: u32 = 0x003a_0c50;
    const SET_ASCII: u32 = 0x003a_0c70;
    const SET_KEYBOARD_TEXT: u32 = 0x0018_05d8;
    const STRCPY: u32 = 0x0041_66f4;
    const STRLEN: u32 = 0x0041_6810;
    const ASCII_TO_WIDE: u32 = 0x0039_7ad8;
    const SET_WIDE: u32 = 0x003a_0eb0;
    const WIDE_LENGTH: u32 = 0x003d_bca0;
    const WIDE_COPY: u32 = 0x003d_be20;
    const WIDE_NCOPY: u32 = 0x003d_be40;
    const FREE_TEXT: u32 = 0x003a_0b38;
    const ALLOCATE: u32 = 0x0031_7e30;
    const COUNT_LINES: u32 = 0x003a_0b90;
    const TEXT_DIRTY: u32 = 0x003a_4a08;
    const TEXT_STYLE: u32 = 0x003a_5e88;
    const TEXT_DIRTY_SLOT: u32 = 0x28;
    const TEXT_STYLE_SLOT: u32 = 0xc0;
    const TEXT_LINE_ARRAY: u32 = 0xac;
    const TEXT_ID: u32 = 0xb0;
    const TEXT_WIDE_STRING: u32 = 0xb4;
    const TEXT_CAPACITY: u32 = 0xb8;
    const TEXT_ARRAY_CAPACITY: u32 = 0xba;
    const INPUT_QUERIES: [u32; 6] = [
        0x0018_0080,
        0x0018_00a0,
        0x0018_0040,
        0x0018_0060,
        0x0017_fec0,
        0x0018_0160,
    ];
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const COUNT: u32 = BASE + 0x900;
    const SEED: u32 = COUNT + 4;
    const FIND_COUNT: u32 = COUNT + 8;
    const MODE: u32 = COUNT + 12;
    const QUERY_COUNT: u32 = COUNT + 16;
    const CURRENT_OBJECT: u32 = COUNT + 20;
    const UNWIND_AT: u32 = COUNT + 24;
    const RESULT: u32 = BASE + 0x940;
    const FINAL_PC: u32 = RESULT + 8;
    const JOURNAL: u32 = BASE + 0xa00;
    // All-present initialization has 409 external calls after composing the text producers.
    const JOURNAL_CAPACITY: u32 = 432;

    thread_local! {
        static NAME_ACTIVE: Cell<bool> = const { Cell::new(false) };
        static COMPOSED_CALLS: RefCell<Vec<[u64; 7]>> = const { RefCell::new(Vec::new()) };
    }

    macro_rules! gated {
        ($name:ident, $old:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name));
                }
                $body
            }
        };
    }

    fn record(c: &mut Cpu, target: u32, values: &[u64]) {
        let n = c.bus.read32(COUNT);
        assert!(n < JOURNAL_CAPACITY);
        assert!(values.len() <= 3);
        let row = JOURNAL + n * 0x20;
        c.bus.write32(row, target);
        c.bus.write32(row + 4, values.len() as u32);
        for (i, &value) in values.iter().enumerate() {
            c.bus.write64(row + 8 + i as u32 * 8, value);
        }
        c.bus.write32(COUNT, n + 1);
        fakes::fake_call(c, target);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_1200 | n << 4;
        }
    }

    fn clobber(c: &mut Cpu) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = 0x7654_3210_8000_0100 + i as u64;
        }
        c.f[12] = 0x3f80_0000;
        c.f[13] = 0xbf80_0000;
        c.f[14] = 0x4000_0000;
        c.f[15] = 0xc000_0000;
    }

    gated!(
        fake_ctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let this = c.g[A0][0];
            let owner = c.g[A1][0];
            record(c, UI_STATE_CTOR, &[this, owner]);
            c.bus.write32(field(this, STATE_ENGINE), owner as u32);
            c.bus.write32(field(this, STATE_VTABLE), 0xfeed_1234);
            c.bus.write32(field(this, STATE_KIND), 0xdead_5678);
            c.bus.write32(field(this, CHAR_ENABLED), 0xaaaa_5555);
            c.bus.write32(ENGINE + ENGINE_MODULE, MODULE);
            clobber(c);
            c.g[V0][0] = 0x1234_5678_dead_beef;
        }
    );

    gated!(
        fake_mask,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let module = c.g[A0][0];
            let player = c.g[A1][0];
            let seed = c.bus.read32(SEED);
            record(c, MODULE_PLAYER_MASK, &[module, player]);
            c.bus.write32(STATE + STATE_ENGINE, OTHER_ENGINE);
            c.bus.write32(ENGINE + ENGINE_MODULE, OTHER_MODULE);
            clobber(c);
            c.g[V0][0] = (seed.rotate_left(player as u32) as u8) as u64;
        }
    );

    fn string_bytes(c: &mut Cpu, address: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        for i in 0..32 {
            let byte = c.bus.read8(address.wrapping_add(i));
            if byte == 0 {
                return bytes;
            }
            bytes.push(byte);
        }
        panic!("unterminated test string at {address:#x}");
    }

    fn digest(bytes: &[u8]) -> u32 {
        bytes.iter().fold(0x811c_9dc5, |hash, &byte| {
            (hash ^ byte as u32).wrapping_mul(0x0100_0193)
        })
    }

    fn clear_text(c: &mut Cpu, this: u64) {
        c.bus.write32(field(this, TEXT_WIDE_STRING), 0);
        c.bus.write32(field(this, TEXT_LINE_ARRAY), 0);
        c.bus.write16(field(this, TEXT_CAPACITY), 0);
        c.bus.write16(field(this, TEXT_ARRAY_CAPACITY), 0);
    }

    gated!(
        fake_find,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let screen = c.g[A0][0];
            let hash = c.g[A1][0];
            let seed = c.bus.read32(SEED);
            let n = c.bus.read32(FIND_COUNT);
            record(c, FIND_OBJECT, &[screen, hash]);
            c.bus.write32(FIND_COUNT, n + 1);
            let present = match seed % 4 {
                0 => false,
                1 => true,
                2 => n % 2 == 0,
                _ => n % 2 != 0,
            };
            let object = if n % 2 == 0 { WIDGET } else { OTHER_WIDGET };
            let table = if (n + seed) % 2 == 0 {
                VISIBLE_TABLE
            } else {
                OTHER_VISIBLE_TABLE
            };
            c.bus.write32(object + UI_VTABLE, table);
            c.bus.write32(object + TEXT_ID, 0xface_0000 | n);
            clear_text(c, object as u64);
            c.bus.write32(CURRENT_OBJECT, object);
            if c.bus.read32(MODE) == 2 {
                c.bus
                    .write32(STATE + KEYBOARD_SELECTION, (seed + n * 11) % 40);
            }
            clobber(c);
            c.g[V0][0] = if present {
                wide_pointer(seed / 4, object)
            } else {
                0
            };
        }
    );

    gated!(
        real_hash,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    gated!(
        real_hash_elf,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    struct NameScope(bool);

    impl Drop for NameScope {
        fn drop(&mut self) {
            NAME_ACTIVE.with(|active| active.set(self.0));
        }
    }

    fn compose_name(c: &mut Cpu, old: GuestFn) {
        let _scope = NameScope(NAME_ACTIVE.with(|active| active.replace(true)));
        old(c);
    }

    fn capture_composed_call(c: &Cpu, target: u32) {
        COMPOSED_CALLS.with(|calls| {
            calls.borrow_mut().push([
                target as u64,
                c.g[A0][0],
                c.g[A1][0],
                c.g[A2][0],
                c.g[A3][0],
                c.f[12] as u64,
                c.f[13] as u64,
            ]);
        });
    }

    fn consume_composed_call(call: &[u64; 7]) -> bool {
        COMPOSED_CALLS.with(|calls| {
            let mut calls = calls.borrow_mut();
            if let Some(index) = calls.iter().position(|captured| captured == call) {
                calls.remove(index);
                true
            } else {
                false
            }
        })
    }

    gated!(
        real_key_name,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            compose_name(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
    );
    gated!(
        real_cursor_name,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            compose_name(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
    );
    gated!(
        real_strcat,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    gated!(
        real_set_string,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    gated!(
        real_set_ascii,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    gated!(
        real_set_text,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    gated!(
        fake_visible,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let object = c.g[A0][0];
            let visible = c.g[A1][0];
            record(c, SET_VISIBLE, &[object, visible]);
            c.bus.write32(field(object, 0x14), u32::from(visible != 0));
            c.bus.write32(STATE + STATE_ENGINE, OTHER_ENGINE);
            if c.bus.read32(MODE) == 2 {
                c.bus.write32(INPUT + UI_VTABLE, OTHER_INPUT_TABLE);
                let selected = c.bus.read32(STATE + KEYBOARD_SELECTION);
                c.bus
                    .write32(STATE + KEYBOARD_SELECTION, (selected + 3) % 40);
            }
            clobber(c);
        }
    );

    gated!(
        fake_dirty,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let this = c.g[A0][0];
            let enabled = c.g[A1][0];
            let object = c.bus.read32(CURRENT_OBJECT);
            let id = c.bus.read32(object + TEXT_ID);
            record(c, TEXT_DIRTY, &[this, enabled, id as u64]);
            let previous = c.bus.read32(object + UI_VTABLE);
            c.bus.write32(
                object + UI_VTABLE,
                if previous == VISIBLE_TABLE {
                    OTHER_VISIBLE_TABLE
                } else {
                    VISIBLE_TABLE
                },
            );
            if c.bus.read32(MODE) == 1 && c.bus.read32(FIND_COUNT) == 80 {
                // The final pointer setter must read this field after its callbacks, not snapshot it.
                let seed = c.bus.read32(SEED);
                c.bus.write8(
                    STATE + KEYBOARD_TEXT,
                    if seed & 1 == 0 { 0x80 } else { 0xff },
                );
                c.bus.write8(STATE + KEYBOARD_TEXT + 1, b'Z');
                c.bus.write8(STATE + KEYBOARD_TEXT + 2, 0);
            }
            clobber(c);
        }
    );

    gated!(
        fake_style,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let this = c.g[A0][0];
            let enabled = c.g[A1][0];
            record(c, TEXT_STYLE, &[this, enabled]);
            clobber(c);
        }
    );

    gated!(
        fake_strlen,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let address = c.g[A0][0] as u32;
            if c.bus.read32(MODE) == 1
                && (crate::difftest::SP - 0x4000..crate::difftest::SP).contains(&address)
            {
                // Only InitKeys' old one-byte stack value became a Rust-owned input.
                capture_composed_call(c, STRLEN);
                ssx3_game_base::difftest::fakes::deleted_body(c);
                return;
            }
            let bytes = string_bytes(c, address);
            record(c, STRLEN, &[digest(&bytes) as u64, bytes.len() as u64]);
            clobber(c);
            c.g[V0][0] = bytes.len() as u64;
        }
    );

    gated!(
        fake_strcpy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            if NAME_ACTIVE.with(Cell::get) {
                // strcat's copy belongs to the composed pure name producer, not SetText's ABI.
                capture_composed_call(c, STRCPY);
                ssx3_game_base::difftest::fakes::deleted_body(c);
                return;
            }
            let destination = c.g[A0][0];
            let source = c.g[A1][0];
            let bytes = string_bytes(c, source as u32);
            record(
                c,
                STRCPY,
                &[destination, digest(&bytes) as u64, bytes.len() as u64],
            );
            for (i, &byte) in bytes.iter().chain(std::iter::once(&0)).enumerate() {
                c.bus.write8(field(destination, i as u32), byte);
            }
            clobber(c);
            c.g[V0][0] = destination;
        }
    );

    gated!(
        real_ascii_to_wide,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    gated!(
        real_set_wide,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    gated!(
        real_wide_length,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    gated!(
        real_wide_copy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );
    gated!(
        real_wide_ncopy,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            ssx3_game_base::difftest::fakes::deleted_body(c);
        }
    );

    gated!(
        fake_free_text,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let this = c.g[A0][0];
            record(c, FREE_TEXT, &[this]);
            clear_text(c, this);
            clobber(c);
        }
    );

    gated!(
        fake_allocate,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let bytes = c.g[A0][0];
            let label = c.g[A1][0];
            let flags = c.g[A2][0];
            assert!(bytes > 0 && bytes <= 0x40);
            assert_eq!(label, 0x0049_4088);
            assert_eq!(flags, 0x100);
            assert_eq!(c.g[A3][0], 0);
            // All four consumed registers are also retained by the shared fake-call journal.
            record(c, ALLOCATE, &[bytes, label, flags]);
            let answer = wide_pointer(c.bus.read32(SEED) / 4, TEXT_COPY);
            clobber(c);
            c.g[V0][0] = answer;
        }
    );

    gated!(
        fake_count_lines,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let this = c.g[A0][0];
            let input = c.bus.read32(field(this, TEXT_WIDE_STRING));
            assert_eq!(input, TEXT_COPY);
            let mut bytes = Vec::new();
            for i in 0..32 {
                let word = c.bus.read16(input.wrapping_add(i * 2));
                bytes.extend_from_slice(&word.to_le_bytes());
                if word == 0 {
                    record(
                        c,
                        COUNT_LINES,
                        &[this, digest(&bytes) as u64, bytes.len() as u64],
                    );
                    clobber(c);
                    c.g[V0][0] = 1;
                    return;
                }
            }
            panic!("unterminated persistent wide string at {input:#x}");
        }
    );

    fn internal_calls(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            GET_KEY_NAME | GET_CURSOR_NAME | STRCAT | STR_HASH | HASH_ELF | SET_STRING
            | SET_ASCII | SET_KEYBOARD_TEXT | ASCII_TO_WIDE | SET_WIDE | WIDE_LENGTH
            | WIDE_COPY | WIDE_NCOPY => fakes::Map::Drop(0),
            // Keep normal SetText copies and live guest strlen calls observable.
            STRCPY | STRLEN if consume_composed_call(call) => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn query(c: &mut Cpu, index: usize) {
        let this = c.g[A0][0];
        let seed = c.bus.read32(SEED);
        let n = c.bus.read32(QUERY_COUNT);
        let selection = c.bus.read32(STATE + KEYBOARD_SELECTION);
        record(c, INPUT_QUERIES[index], &[this, selection as u64]);
        c.bus.write32(QUERY_COUNT, n + 1);
        c.bus
            .write32(STATE + KEYBOARD_SELECTION, (selection + 7) % 40);
        c.bus.write32(
            INPUT + UI_VTABLE,
            if n % 2 == 0 {
                INPUT_TABLE
            } else {
                OTHER_INPUT_TABLE
            },
        );
        let pressed = (seed / 4) % 8;
        let answer = if pressed == index as u32 || pressed == 7 {
            match seed / 32 {
                0 => 1,
                1 => 0x1234_5678_0000_0000,
                _ => u64::MAX,
            }
        } else {
            0
        };
        clobber(c);
        c.g[V0][0] = answer;
    }

    fn action(c: &mut Cpu, target: u32) {
        let this = c.g[A0][0];
        let selection = c.bus.read32(STATE + KEYBOARD_SELECTION);
        record(c, target, &[this, selection as u64]);
        c.bus
            .write32(STATE + KEYBOARD_SELECTION, (selection + 13) % 40);
        clobber(c);
    }

    gated!(
        fake_left_query,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            query(c, 0);
        }
    );
    gated!(
        fake_right_query,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            query(c, 1);
        }
    );
    gated!(
        fake_up_query,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            query(c, 2);
        }
    );
    gated!(
        fake_down_query,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            query(c, 3);
        }
    );
    gated!(
        fake_next_query,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            query(c, 4);
        }
    );
    gated!(
        fake_shift_query,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            query(c, 5);
        }
    );
    gated!(
        fake_left,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            action(c, CURSOR_LEFT);
        }
    );
    gated!(
        fake_right,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            action(c, CURSOR_RIGHT);
        }
    );
    gated!(
        fake_up,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            action(c, CURSOR_UP);
        }
    );
    gated!(
        fake_down,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            action(c, CURSOR_DOWN);
        }
    );
    gated!(
        fake_type,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            action(c, TYPE_KEY);
        }
    );
    gated!(
        fake_caps,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            action(c, TOGGLE_CAPS);
        }
    );

    fn arm(c: &mut Cpu, seed: u32) {
        NAME_ACTIVE.with(|active| active.set(false));
        COMPOSED_CALLS.with(|calls| calls.borrow_mut().clear());
        macro_rules! hooks {
            ($($slot:path => $fake:ident),* $(,)?) => {
                $(hook(
                    ssx3_game_base::ports::named(stringify!($slot)),
                    $fake,
                    prev_cell($fake),
                );)*
            };
        }
        hooks!(
            ssx3_ee::s13::OVERRIDE_0039E2A0 => fake_ctor,
            ssx3_ee::s03::OVERRIDE_001A1CD0 => fake_mask,
            ssx3_ee::s13::OVERRIDE_0039D860 => fake_find,
            ssx3_ee::s10::OVERRIDE_00317670 => real_hash,
            ssx3_ee::s10::OVERRIDE_00317618 => real_hash_elf,
            ssx3_ee::s02::OVERRIDE_001809B0 => real_key_name,
            ssx3_ee::s02::OVERRIDE_00180A90 => real_cursor_name,
            ssx3_ee::s15::OVERRIDE_004162D0 => real_strcat,
            ssx3_ee::s13::OVERRIDE_003A0C50 => real_set_string,
            ssx3_ee::s13::OVERRIDE_003A0C70 => real_set_ascii,
            ssx3_ee::s02::OVERRIDE_001805D8 => real_set_text,
            ssx3_ee::s13::OVERRIDE_003A4A88 => fake_visible,
            ssx3_ee::s13::OVERRIDE_003A4A08 => fake_dirty,
            ssx3_ee::s13::OVERRIDE_003A5E88 => fake_style,
            ssx3_ee::s15::OVERRIDE_00416810 => fake_strlen,
            ssx3_ee::s15::OVERRIDE_004166F4 => fake_strcpy,
            ssx3_ee::s13::OVERRIDE_00397AD8 => real_ascii_to_wide,
            ssx3_ee::s13::OVERRIDE_003A0EB0 => real_set_wide,
            ssx3_ee::s14::OVERRIDE_003DBCA0 => real_wide_length,
            ssx3_ee::s14::OVERRIDE_003DBE20 => real_wide_copy,
            ssx3_ee::s14::OVERRIDE_003DBE40 => real_wide_ncopy,
            ssx3_ee::s13::OVERRIDE_003A0B38 => fake_free_text,
            ssx3_ee::s10::OVERRIDE_00317E30 => fake_allocate,
            ssx3_ee::s13::OVERRIDE_003A0B90 => fake_count_lines,
            ssx3_ee::s02::OVERRIDE_00180080 => fake_left_query,
            ssx3_ee::s02::OVERRIDE_001800A0 => fake_right_query,
            ssx3_ee::s02::OVERRIDE_00180040 => fake_up_query,
            ssx3_ee::s02::OVERRIDE_00180060 => fake_down_query,
            ssx3_ee::s02::OVERRIDE_0017FEC0 => fake_next_query,
            ssx3_ee::s02::OVERRIDE_00180160 => fake_shift_query,
            ssx3_ee::s02::OVERRIDE_00180618 => fake_left,
            ssx3_ee::s02::OVERRIDE_00180678 => fake_right,
            ssx3_ee::s02::OVERRIDE_001806D8 => fake_up,
            ssx3_ee::s02::OVERRIDE_00180768 => fake_down,
            ssx3_ee::s02::OVERRIDE_00180840 => fake_type,
            ssx3_ee::s02::OVERRIDE_001807C8 => fake_caps,
        );
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(FIND_COUNT, 0);
        c.bus.write32(MODE, 0);
        c.bus.write32(QUERY_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
    }

    /// The strings the old name producers and InitKeys read from the image: the name parts
    /// are the typed side's (`keyboard_support::object_name`), the widget names and key
    /// labels are this fixture's own.
    fn ui_strings(c: &mut Cpu) {
        use crate::difftest::put_c_str;
        put_c_str(c, KEY_PREFIX_TEXT, "keyboard_");
        put_c_str(c, CURSOR_PREFIX_TEXT, "cursor_");
        put_c_str(c, ARROW_LEFT_TEXT, "arrLeft");
        put_c_str(c, ARROW_RIGHT_TEXT, "arrRight");
        put_c_str(c, SPACE_TEXT, "spc");
        put_c_str(c, END_TEXT, "end");
        for (i, name) in SPECIAL_KEY_NAMES.into_iter().enumerate() {
            put_c_str(c, name, &format!("special_key{i}"));
        }
        for (i, name) in SPECIAL_CURSOR_NAMES.into_iter().enumerate() {
            put_c_str(c, name, &format!("special_cur{i}"));
        }
        put_c_str(c, INITIAL_CURSOR_NAME, "cursor_first");
        put_c_str(c, TEXT_FIELD_NAME, "text_field");
        for (text, label) in SPECIAL_KEY_TEXT.into_iter().zip(["<-", "->", "_"]) {
            put_c_str(c, text, label);
        }
        put_c_str(c, EMPTY_TEXT, "");
    }

    fn ui_fixture(c: &mut Cpu, seed: u32) {
        crate::difftest::elf_image(c);
        ui_strings(c);
        for (slot, target) in [
            (UI_VISIBLE_SLOT, SET_VISIBLE),
            (TEXT_DIRTY_SLOT, TEXT_DIRTY),
            (TEXT_STYLE_SLOT, TEXT_STYLE),
        ] {
            for (table, delta) in [(VISIBLE_TABLE, -8i16), (OTHER_VISIBLE_TABLE, 8)] {
                c.bus.write16(table + slot, delta as u16);
                c.bus.write32(table + slot + 4, target);
            }
        }
        c.bus.write32(WIDGET + UI_VTABLE, VISIBLE_TABLE);
        c.bus.write32(OTHER_WIDGET + UI_VTABLE, OTHER_VISIBLE_TABLE);
        clear_text(c, WIDGET as u64);
        clear_text(c, OTHER_WIDGET as u64);
        c.bus.write8(STATE + KEYBOARD_TEXT, b'x');
        c.bus.write8(STATE + KEYBOARD_TEXT + 1, 0);
        c.g[A0][0] = wide_pointer(seed / 4, STATE);
        c.g[A1][0] = wide_pointer(seed / 12, SCREEN);
    }

    fn wide_pointer(seed: u32, pointer: u32) -> u64 {
        match seed % 3 {
            0 => sx(pointer),
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn ctor_typed(c: &mut Cpu) {
        fe_state_char_select_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(FINAL_PC, c.pc);
    }

    // Signed-byte truncation, negative/zero counts, single/multiple/maximal loops and wide
    // self/owner pointers. Mask calls repoint both engine links: the original module is latched.
    // None of these interfaces consumes t0-t3 or f14-f15; all consumed integer values are wide.
    #[test]
    fn fe_state_char_select_ctor_boundary() {
        fakes::boundary(ctor_typed, 64, &|c, seed| {
            let mut rng = fakes::machine(c, seed, 0x6e12_0004_0018_1090, 0);
            c.pc = 0x0018_1090;
            arm(c, seed);
            let counts = [0u8, 1, 2, 7, 127, 128, 255, 254];
            c.g[A0][0] = wide_pointer(seed, STATE);
            c.g[A1][0] = wide_pointer(seed / 3, ENGINE);
            c.g[A2][0] = (rng.next_u32() as u64 & !0xff) | counts[(seed % 8) as usize] as u64;
            c.bus.write32(STATE + STATE_ENGINE, OTHER_ENGINE);
            c.bus.write32(OTHER_ENGINE + ENGINE_MODULE, OTHER_MODULE);
            c.bus.write32(ENGINE + ENGINE_MODULE, OTHER_MODULE);
            c.bus.write32(STATE + CHAR_SELECTION, rng.next_u32());
            c.bus
                .write32(STATE + CHAR_PREVIOUS_SELECTION, rng.next_u32());
            c.bus.write32(MODULE, rng.next_u32());
            c.bus.write32(OTHER_MODULE, rng.next_u32());
        });
    }

    fn init_typed(c: &mut Cpu) {
        keyboard_screen_init_keys_a(c);
        c.bus.write32(FINAL_PC, c.pc);
    }

    // Compose actual names/hash, ASCII conversion, wide setters and UTF-16 length/copy chains.
    // Only owned-input strlen and name-descendant copies are internal: normal SetText copying
    // and guest-input strlen stay observable, as do find/visibility/dirty/style/free/alloc/count.
    // CountLines records the actual persistent UTF-16 bytes. Cover optional widgets, both loops,
    // vtable swaps, live keyboard text mutations and all final-stage unwinds.
    // No callee consumes t0-t3/f14-f15; all four allocation arguments are explicitly checked.
    #[test]
    fn keyboard_screen_init_keys_boundary() {
        fakes::boundary_mapped(
            init_typed,
            80,
            &|c, seed| {
                fakes::machine(c, seed, 0x6e12_0004_0018_0b60, 0);
                c.pc = 0x0018_0b60;
                let case = if seed < 32 { seed } else { 1 + (seed - 32) * 4 };
                arm(c, case);
                ui_fixture(c, case);
                c.bus.write32(MODE, 1);
                if seed >= 32 {
                    let sites = [
                        0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 100, 200, 396, 397, 398, 399, 400, 401, 402,
                        403, 404, 405, 406, 407, 408,
                    ];
                    c.bus
                        .write32(UNWIND_AT, sites[(seed as usize - 32) % sites.len()]);
                }
            },
            internal_calls,
            &[],
        );
    }

    fn input_typed(c: &mut Cpu) {
        keyboard_screen_handle_input_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(FINAL_PC, c.pc);
    }

    // Every first-pressed action, no key, simultaneous keys (left wins), both cursor-presence
    // branches independently, signed virtual deltas and wide predicate returns with low word 0.
    // Queries replace the vtable after each call and change the live selection; actions change
    // it again. Real naming/hash producers must agree on signed negative keys and their wrapping
    // bytes. Find/hide/query/action/final-show unwinds keep their external journals and final PC.
    // No callee consumes t0-t3/f14-f15.
    #[test]
    fn keyboard_screen_handle_input_boundary() {
        fakes::boundary_mapped(
            input_typed,
            128,
            &|c, seed| {
                fakes::machine(c, seed, 0x6e12_0004_0018_0ef0, 0);
                c.pc = 0x0018_0ef0;
                let case = if seed < 96 {
                    seed
                } else {
                    1 + ((seed - 96) % 8) * 4
                };
                arm(c, case);
                ui_fixture(c, case);
                c.bus.write32(MODE, 2);
                c.g[A1][0] = wide_pointer(case / 12, INPUT);
                let selected = match seed % 12 {
                    0 => u32::MAX,
                    1 => 0xffff_ffd0,
                    2 => 0xffff_ffcf,
                    _ => seed % 40,
                };
                c.bus.write32(STATE + KEYBOARD_SELECTION, selected);
                c.bus.write32(INPUT + UI_VTABLE, INPUT_TABLE);
                if seed >= 96 {
                    c.bus
                        .write32(UNWIND_AT, [0, 2, 3, 5][(seed as usize - 96) / 8]);
                }
                for ((slot, _), target) in INPUT_ACTIONS.into_iter().zip(INPUT_QUERIES) {
                    for (table, delta) in [(INPUT_TABLE, -16i16), (OTHER_INPUT_TABLE, 12)] {
                        c.bus.write16(table + slot, delta as u16);
                        c.bus.write32(table + slot + 4, target);
                    }
                }
            },
            internal_calls,
            &[],
        );
    }
}
