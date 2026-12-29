use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

const PLAYER_PAD_MASKS: u32 = 0x08;
const INPUT_BINDING: u32 = 0x18;
const PARENT_STATE: u32 = 0xd0;
const MAX_CHARS: u32 = 0xd4;
const INCLUDE_SPACE: u32 = 0xe0;
const SHIFT_ON: u32 = 0xe4;
const INPUT_TEXT: u32 = 0xec;
const CURSOR_POS: u32 = 0x16c;
const CURRENT_KEY: u32 = 0x170;
const STATE_VTABLE: u32 = 0x08;
const WIDGET_EVENT_SLOT: u32 = 0x98;
const SLOT_FUNCTION: u32 = 4;

const STRCPY: u32 = 0x0041_66f4;
const STRLEN: u32 = 0x0041_6810;
const EVAL_BOOL: u32 = 0x0032_0c48;
const KEY_PREFIX: &[u8] = b"keyboard_";
const CURSOR_PREFIX: &[u8] = b"cursor_";

// Keep whole-register results and the untouched ABI arguments of these forwarding calls.
fn call_wide(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    for (register, value) in [A0, A1, A2, A3].into_iter().zip(arguments) {
        c.g[register][0] = *value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn fe_module_get_player_pad_mask(c: &mut Cpu, module: u32, player: u64) -> u8 {
    let player = player as u8 as i8 as i32 as u32;
    c.lbu(module.wrapping_add(player).wrapping_add(PLAYER_PAD_MASKS)) as u8
}

pub fn keyboard_screen_set_text(c: &mut Cpu, screen: u32, text: u64) -> Flow {
    let buffer = sx(screen.wrapping_add(INPUT_TEXT));
    call_wide(c, STRCPY, &[buffer, text])?;
    let length = call_wide(c, STRLEN, &[buffer])?;
    c.sw(screen.wrapping_add(CURSOR_POS), length);
    Ok(())
}

pub fn keyboard_screen_cursor_left(c: &mut Cpu, screen: u32) {
    let key = c.lw(screen.wrapping_add(CURRENT_KEY)) as u32;
    let next = match key {
        0 | 10 | 20 | 30 => key.wrapping_add(9),
        39 if c.lw(screen.wrapping_add(INCLUDE_SPACE)) == 0 => 37,
        _ => key.wrapping_sub(1),
    };
    c.sw(screen.wrapping_add(CURRENT_KEY), next as u64);
}

fn advance_cursor(c: &mut Cpu, screen: u32) {
    let cursor = c.lw(screen.wrapping_add(CURSOR_POS)) as u32;
    let maximum = c.lw(screen.wrapping_add(MAX_CHARS)) as i64;
    let next = cursor.wrapping_add(1);
    if (sx(next) as i64) < maximum {
        c.sw(screen.wrapping_add(CURSOR_POS), next as u64);
    }
}

fn terminate_at_cursor(c: &mut Cpu, screen: u32) {
    let cursor = c.lw(screen.wrapping_add(CURSOR_POS)) as u32;
    c.sb(screen.wrapping_add(cursor).wrapping_add(INPUT_TEXT), 0);
}

pub fn keyboard_screen_type_key(c: &mut Cpu, screen: u32) -> Flow {
    let key = c.lw(screen.wrapping_add(CURRENT_KEY));
    if key < 10 {
        let cursor = c.lw(screen.wrapping_add(CURSOR_POS)) as u32;
        let character = (c.lbu(screen.wrapping_add(CURRENT_KEY)) as u8).wrapping_add(b'0');
        c.sb(
            screen.wrapping_add(cursor).wrapping_add(INPUT_TEXT),
            character as u64,
        );
        advance_cursor(c, screen);
    } else if sx((key as u32).wrapping_sub(10)) < 26 {
        let shifted = c.lw(screen.wrapping_add(SHIFT_ON)) != 0;
        let key_byte = c.lbu(screen.wrapping_add(CURRENT_KEY)) as u8;
        let cursor = c.lw(screen.wrapping_add(CURSOR_POS)) as u32;
        let character = (if shifted { b'A' } else { b'a' }).wrapping_add(key_byte.wrapping_sub(10));
        c.sb(
            screen.wrapping_add(INPUT_TEXT).wrapping_add(cursor),
            character as u64,
        );
        advance_cursor(c, screen);
        terminate_at_cursor(c, screen);
    } else {
        match key {
            36 => {
                let cursor = c.lw(screen.wrapping_add(CURSOR_POS));
                if (cursor as i64) > 0 {
                    c.sw(
                        screen.wrapping_add(CURSOR_POS),
                        (cursor as u32).wrapping_sub(1) as u64,
                    );
                }
                terminate_at_cursor(c, screen);
            }
            37 => {
                advance_cursor(c, screen);
                terminate_at_cursor(c, screen);
            }
            38 => {
                let cursor = c.lw(screen.wrapping_add(CURSOR_POS)) as u32;
                c.sb(
                    screen.wrapping_add(cursor).wrapping_add(INPUT_TEXT),
                    b' ' as u64,
                );
                advance_cursor(c, screen);
            }
            _ => {}
        }
    }

    // Text writes can alias the key, cursor, limit, or parent-state fields.
    let finished = c.lw(screen.wrapping_add(CURRENT_KEY)) == 39;
    let parent = c.lw(screen.wrapping_add(PARENT_STATE));
    let table = c.lw((parent as u32).wrapping_add(STATE_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(WIDGET_EVENT_SLOT)) as u32;
    let target = c.lw(table.wrapping_add(WIDGET_EVENT_SLOT + SLOT_FUNCTION)) as u32;
    let adjusted = sx((parent as u32).wrapping_add(delta));
    call_wide(
        c,
        target,
        &[adjusted, 0, if finished { 13 } else { 12 }, parent],
    )?;
    Ok(())
}

fn object_name(prefix: &[u8], key: u64) -> Vec<u8> {
    let mut name = Vec::with_capacity(prefix.len() + b"arrRight".len() + 1);
    name.extend_from_slice(prefix);
    if (key as i64) < 36 {
        let character = (key as u8).wrapping_add(if (key as i64) < 10 { b'0' } else { b'A' - 10 });
        if character != 0 {
            name.push(character);
        }
    } else {
        name.extend_from_slice(match key {
            36 => b"arrLeft",
            37 => b"arrRight",
            38 => b"spc",
            39 => b"end",
            _ => b"",
        });
    }
    name.push(0);
    name
}

/// NUL-terminated bytes; negative keys retain the original wrapping byte encoding.
pub fn keyboard_key_name(key: u64) -> Vec<u8> {
    object_name(KEY_PREFIX, key)
}

/// NUL-terminated bytes for a cursor object, without guest scratch storage.
pub fn keyboard_cursor_name(key: u64) -> Vec<u8> {
    object_name(CURSOR_PREFIX, key)
}

fn write_name(c: &mut Cpu, output: u32, name: &[u8]) {
    for (i, byte) in name.iter().copied().enumerate() {
        c.sb(output.wrapping_add(i as u32), byte as u64);
    }
}

fn eval_input(c: &mut Cpu, input: u32, action: u64) -> Result<u64, Unwound> {
    let binding = c.lw(input.wrapping_add(INPUT_BINDING));
    call_wide(c, EVAL_BOOL, &[binding, action])
}

fn fe_module_get_player_pad_mask_a(c: &mut Cpu) {
    let module = abi::arg(c, 0);
    let player = abi::arg64(c, 1);
    let mask = fe_module_get_player_pad_mask(c, module, player);
    abi::set_ret(c, mask as u32);
    abi::ret(c);
}

fn keyboard_screen_set_text_a(c: &mut Cpu) {
    let screen = abi::arg(c, 0);
    let text = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if keyboard_screen_set_text(c, screen, text).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn keyboard_screen_cursor_left_a(c: &mut Cpu) {
    let screen = abi::arg(c, 0);
    keyboard_screen_cursor_left(c, screen);
    abi::ret(c);
}

fn keyboard_screen_type_key_a(c: &mut Cpu) {
    let screen = abi::arg(c, 0);
    let ra = c.g[RA][0];
    if keyboard_screen_type_key(c, screen).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn keyboardscreen_get_key_object_name_a(c: &mut Cpu) {
    let key = abi::arg64(c, 1);
    let output = abi::arg(c, 2);
    write_name(c, output, &keyboard_key_name(key));
    abi::ret(c);
}

fn keyboard_screen_get_cursor_object_name_a(c: &mut Cpu) {
    let key = abi::arg64(c, 1);
    let output = abi::arg(c, 2);
    write_name(c, output, &keyboard_cursor_name(key));
    abi::ret(c);
}

macro_rules! input_query {
    ($core:ident, $adapter:ident, $action:expr) => {
        pub fn $core(c: &mut Cpu, input: u32) -> Result<u64, Unwound> {
            eval_input(c, input, $action)
        }

        fn $adapter(c: &mut Cpu) {
            let input = abi::arg(c, 0);
            let ra = c.g[RA][0];
            if let Ok(result) = $core(c, input) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

input_query!(feui_input_is_left, feui_input_is_left_a, 0x74);
input_query!(feui_input_is_right, feui_input_is_right_a, 0x75);
input_query!(feui_input_is_r_shift2, feui_input_is_r_shift2_a, 0x7f);
input_query!(feui_input_is_up, feui_input_is_up_a, 0x72);
input_query!(feui_input_is_down, feui_input_is_down_a, 0x73);

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_1cd0,
        fe_module_get_player_pad_mask_a,
        "FEModule_GetPlayerPadMask",
    ),
    (
        0x0018_05d8,
        keyboard_screen_set_text_a,
        "KeyboardScreen_SetText",
    ),
    (
        0x0018_0618,
        keyboard_screen_cursor_left_a,
        "KeyboardScreen_CursorLeft",
    ),
    (
        0x0018_0840,
        keyboard_screen_type_key_a,
        "KeyboardScreen_TypeKey",
    ),
    (
        0x0018_09b0,
        keyboardscreen_get_key_object_name_a,
        "KeyboardScreen_GetKeyObjectName",
    ),
    (
        0x0018_0a90,
        keyboard_screen_get_cursor_object_name_a,
        "KeyboardScreen_GetCursorObjectName",
    ),
    (0x0018_0080, feui_input_is_left_a, "FEUIInput_IsLeft"),
    (0x0018_00a0, feui_input_is_right_a, "FEUIInput_IsRight"),
    (0x0018_0160, feui_input_is_r_shift2_a, "FEUIInput_IsRShift2"),
    (0x0018_0040, feui_input_is_up_a, "FEUIInput_IsUp"),
    (0x0018_0060, feui_input_is_down_a, "FEUIInput_IsDown"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{Map, fall_back, hook};
    use crate::difftest::{self, DATA, fakes};
    use std::cell::{Cell, RefCell};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f050;
    const MAGIC: u32 = 0x6e12_0009;
    const BASE: u32 = DATA + 0x90000;
    const RESULT: u32 = BASE;
    const FINAL_PC: u32 = BASE + 8;
    const CALL_COUNT: u32 = BASE + 0x10;
    const UNWIND_AT: u32 = BASE + 0x14;
    const MUTATE: u32 = BASE + 0x18;
    const LENGTH_RESULT: u32 = BASE + 0x20;
    const INPUT_RESULT: u32 = BASE + 0x28;
    const JOURNAL: u32 = BASE + 0x100;
    const CALLBACK_STATE: u32 = BASE + 0x300;
    const THIS: u32 = BASE + 0x1000;
    const SOURCE: u32 = BASE + 0x1800;
    const OUTPUT: u32 = BASE + 0x1c00;
    const STATE: u32 = BASE + 0x2300;
    const OTHER_STATE: u32 = BASE + 0x2330;
    const TABLE: u32 = BASE + 0x2800;
    const STRCAT: u32 = 0x0041_62d0;
    // cUIState::onWidgetEvent, the inherited cUIScreen::mpState interface.
    const ON_WIDGET_EVENT: u32 = 0x003a_5b18;
    const UI_STATE_TABLE: u32 = 0x0049_46c8;

    thread_local! {
        static NAME_ACTIVE: Cell<bool> = const { Cell::new(false) };
        static INTERNAL_NAME_COPIES: RefCell<Vec<[u64; 7]>> = const { RefCell::new(Vec::new()) };
    }

    struct NameProducerScope(bool);

    impl NameProducerScope {
        fn enter() -> Self {
            Self(NAME_ACTIVE.with(|active| active.replace(true)))
        }
    }

    impl Drop for NameProducerScope {
        fn drop(&mut self) {
            NAME_ACTIVE.with(|active| active.set(self.0));
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        install_fakes();
        difftest::elf_image(c);
        if matches!(entry, 0x0018_09b0 | 0x0018_0a90) {
            for (at, name) in [
                (0x0045_d550, "keyboard_"),
                (0x004a_1368, "cursor_"),
                (0x004a_1350, "arrLeft"),
                (0x0045_d560, "arrRight"),
                (0x004a_1358, "spc"),
                (0x004a_1360, "end"),
            ] {
                difftest::put_c_str(c, at, name);
            }
        }
        NAME_ACTIVE.with(|active| active.set(false));
        INTERNAL_NAME_COPIES.with(|copies| copies.borrow_mut().clear());
        c.pc = entry;
        c.g[A0][0] = THIS as u64;
        c.g[A1][0] = 0x1234_5678_89ab_cdef;
        c.g[A2][0] = 0xfedc_ba98_7654_3210;
        c.g[A3][0] = 0x8765_4321_0123_4567;
        for (i, reg) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = 0x1357_0000_0000_0000 | ((seed as u64) << 16) | i as u64;
        }
        for i in 12..16 {
            c.f[i] = 0x3e80_0000 + i as u32;
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MUTATE, 0);
        c.bus.write64(LENGTH_RESULT, u64::MAX);
        c.bus.write64(INPUT_RESULT, 0);
        for offset in 0..0x400 {
            c.bus.write8(THIS + offset, 0x5a);
        }
        for offset in 0..0x100 {
            c.bus.write8(OUTPUT + offset, 0xa5);
        }
    }

    fn finish_call(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < 4, "unbounded keyboard-support fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let record = JOURNAL + n * 0x40;
        c.bus.write32(record, target);
        let argc = match target {
            STRCPY | EVAL_BOOL => 2,
            STRLEN => 1,
            ON_WIDGET_EVENT => 3,
            _ => panic!("unexpected keyboard-support target {target:#x}"),
        };
        let args = [A0, A1, A2, A3].map(|reg| c.g[reg][0]);
        for (i, value) in args[..argc].iter().copied().enumerate() {
            c.bus.write64(record + 8 + i as u32 * 8, value);
        }
        if target == ON_WIDGET_EVENT {
            for i in 0..0x400 {
                let byte = c.bus.read8(THIS + i);
                c.bus.write8(CALLBACK_STATE + i, byte);
            }
        }
        // These concrete libc, binding and onWidgetEvent interfaces consume no
        // t0-t3 or f14-f15 arguments. The full ordinary call journal stays intact.
        fakes::fake_call(c, target);
        let result = match target {
            STRCPY => {
                let (destination, source) = (args[0] as u32, args[1] as u32);
                let mut ended = false;
                for i in 0..0x400 {
                    let byte = c.bus.read8(source + i);
                    c.bus.write8(destination + i, byte);
                    if byte == 0 {
                        ended = true;
                        break;
                    }
                }
                assert!(ended, "unterminated strcpy fixture");
                if c.bus.read32(MUTATE) != 0 {
                    c.bus.write8(destination, 0x80);
                    c.bus.write8(destination + 1, 0);
                    c.bus.write32(THIS + CURSOR_POS, 0x8765_4321);
                }
                args[0]
            }
            STRLEN => {
                let string = args[0] as u32;
                let length = (0..0x400)
                    .find(|i| c.bus.read8(string + *i) == 0)
                    .expect("unterminated strlen fixture");
                if c.bus.read32(MUTATE) != 0 {
                    c.bus.write8(string, b'!');
                    c.bus.write32(THIS + CURSOR_POS, 0x1122_3344);
                }
                let forced = c.bus.read64(LENGTH_RESULT);
                if forced == u64::MAX {
                    length as u64
                } else {
                    forced
                }
            }
            EVAL_BOOL => {
                c.bus.write32(THIS + INPUT_BINDING, SOURCE + 0x100);
                c.bus.read64(INPUT_RESULT)
            }
            ON_WIDGET_EVENT => {
                c.bus.write32(THIS + CURRENT_KEY, 0x8123_4567);
                c.bus.write32(THIS + CURSOR_POS, 0x1234_5678);
                c.bus.write32(THIS + PARENT_STATE, 0);
                c.bus.write32(TABLE + WIDGET_EVENT_SLOT + SLOT_FUNCTION, 0);
                0xfedc_ba98_7654_3210
            }
            _ => unreachable!(),
        };
        c.g[V0][0] = result;
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        for i in 12..16 {
            c.f[i] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64) as u32;
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_1209 + n * 0x10;
        }
    }

    macro_rules! fake_callees {
        ($($fake:ident $previous:ident $shard:ident $slot:ident $old:ident $target:expr;)*) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);

                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, &$previous, ssx3_ee::$shard::$old);
                    }
                    finish_call(c, $target);
                }
            )*

            fn install_fakes() {
                $(
                    hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, &$previous);
                )*
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                    fake_strcpy,
                    &PREVIOUS_STRCPY,
                );
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_004162D0),
                    real_strcat,
                    &PREVIOUS_STRCAT,
                );
            }
        };
    }

    static PREVIOUS_STRCAT: AtomicUsize = AtomicUsize::new(0);
    static PREVIOUS_STRCPY: AtomicUsize = AtomicUsize::new(0);

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREVIOUS_STRCPY, ssx3_ee::s15::f_004166f4__generated);
        }
        if NAME_ACTIVE.with(Cell::get) {
            let call = [
                STRCPY as u64,
                c.g[A0][0],
                c.g[A1][0],
                c.g[A2][0],
                c.g[A3][0],
                c.f[12] as u64,
                c.f[13] as u64,
            ];
            INTERNAL_NAME_COPIES.with(|copies| copies.borrow_mut().push(call));
            ssx3_ee::s15::f_004166f4__generated(c);
            return;
        }
        finish_call(c, STRCPY);
    }

    fn real_strcat(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREVIOUS_STRCAT, ssx3_ee::s15::f_004162d0__generated);
        }
        // Compose the real old internal producer, not a fake string formatter.
        let _scope = NameProducerScope::enter();
        ssx3_ee::s15::f_004162d0__generated(c);
    }

    fake_callees! {
        fake_strlen PREVIOUS_STRLEN s15 OVERRIDE_00416810 f_00416810__generated STRLEN;
        fake_eval PREVIOUS_EVAL s10 OVERRIDE_00320C48 f_00320c48__generated EVAL_BOOL;
        fake_event PREVIOUS_EVENT s13 OVERRIDE_003A5B18 f_003a5b18__generated ON_WIDGET_EVENT;
    }

    fn map_names(_: &mut Cpu, call: &[u64; 7]) -> Map {
        if call[0] as u32 == STRCAT {
            Map::Drop(0)
        } else if call[0] as u32 == STRCPY
            && INTERNAL_NAME_COPIES.with(|copies| {
                let mut copies = copies.borrow_mut();
                let index = copies.iter().position(|copy| copy == call);
                if let Some(index) = index {
                    copies.remove(index);
                    true
                } else {
                    false
                }
            })
        {
            // Real-call traces are mapped after the producer scope has returned.
            Map::Drop(0)
        } else {
            Map::Keep
        }
    }

    fn record_pc(c: &mut Cpu) {
        c.bus.write32(FINAL_PC, c.pc);
    }

    fn old_mask(c: &mut Cpu) {
        ssx3_ee::s03::f_001a1cd0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        record_pc(c);
    }

    fn typed_mask(c: &mut Cpu) {
        fe_module_get_player_pad_mask_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        record_pc(c);
    }

    #[test]
    fn fe_module_get_player_pad_mask_boundary() {
        // Signed low-byte indexing, ignored high words, and both byte-value extremes.
        fakes::boundary_mapped(
            old_mask,
            typed_mask,
            32,
            &|c, seed| {
                setup(c, seed, 0x001a_1cd0);
                for i in 0..0x200 {
                    c.bus.write8(THIS - 0x100 + i, i as u8);
                }
                let slots = [0, 1, 127, 128, 255, 0x100, u64::MAX, 0x8123_4567_0000_0080];
                c.g[A1][0] = slots[seed as usize % slots.len()];
                let offset = c.g[A1][0] as u8 as i8 as i32 as u32;
                c.bus.write8(
                    THIS.wrapping_add(offset).wrapping_add(PLAYER_PAD_MASKS),
                    if seed & 1 == 0 { 0 } else { 255 },
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_set_text(c: &mut Cpu) {
        ssx3_ee::s02::f_001805d8__generated(c);
        record_pc(c);
    }

    fn typed_set_text(c: &mut Cpu) {
        keyboard_screen_set_text_a(c);
        record_pc(c);
    }

    #[test]
    fn keyboard_screen_set_text_boundary() {
        // Empty, signed bytes, embedded NUL, >64-byte untruncated copies, source
        // aliases, callee mutations/clobbers, wide lengths, and either call unwinding.
        fakes::boundary(old_set_text, typed_set_text, 72, &|c, seed| {
            setup(c, seed, 0x0018_05d8);
            let case = seed % 9;
            let length = [0, 1, 12, 64, 200, 3, 5, 11, 7][case as usize];
            for i in 0..length {
                c.bus
                    .write8(SOURCE + i, if i & 1 == 0 { 0x80 } else { b'a' });
            }
            c.bus.write8(SOURCE + length, 0);
            if case == 2 {
                c.bus.write8(SOURCE + 3, 0);
            }
            let source = if case == 5 {
                for i in 0..=length {
                    let byte = c.bus.read8(SOURCE + i);
                    c.bus.write8(THIS + INPUT_TEXT + i, byte);
                }
                THIS + INPUT_TEXT
            } else {
                SOURCE
            };
            c.g[A1][0] = 0x1234_5678_0000_0000 | source as u64;
            if case == 6 {
                c.bus.write32(MUTATE, 1);
            }
            if case == 7 {
                c.bus.write64(LENGTH_RESULT, 0x8123_4567_89ab_cdef);
            }
            if seed / 9 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            } else if seed / 9 == 2 {
                c.bus.write32(UNWIND_AT, 1);
            }
        });
    }

    fn old_left(c: &mut Cpu) {
        ssx3_ee::s02::f_00180618__generated(c);
        record_pc(c);
    }

    fn typed_left(c: &mut Cpu) {
        keyboard_screen_cursor_left_a(c);
        record_pc(c);
    }

    #[test]
    fn keyboard_screen_cursor_left_boundary() {
        // Every row wrap, both include-space branches, ordinary keys, signed/wrapping keys.
        let keys = [0, 10, 20, 30, 39, 39, 1, 38, u32::MAX, 0x8000_0000];
        fakes::boundary_mapped(
            old_left,
            typed_left,
            40,
            &|c, seed| {
                setup(c, seed, 0x0018_0618);
                c.bus
                    .write32(THIS + CURRENT_KEY, keys[seed as usize % keys.len()]);
                c.bus.write32(
                    THIS + INCLUDE_SPACE,
                    if seed % 10 == 4 { 0 } else { 0x8000_0000 },
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_type_key(c: &mut Cpu) {
        ssx3_ee::s02::f_00180840__generated(c);
        record_pc(c);
    }

    fn typed_type_key(c: &mut Cpu) {
        keyboard_screen_type_key_a(c);
        record_pc(c);
    }

    #[test]
    fn keyboard_screen_type_key_boundary() {
        // Digits/letters (both cases), cursor cap/advance, backspace at/above/below
        // zero, space without a terminator, finish/unknown keys, and callback unwind.
        // Aliases overwrite cursor, maximum, key, and parent before their live reloads;
        // the callback mutates all state and clobbers the volatile register file.
        let cases: &[(u32, u32, u32, u32)] = &[
            (0, 0, 4, 0),
            (9, 3, 4, 0),
            (10, 0, 4, 0),
            (35, 3, 4, 1),
            (10, 1, 8, 1),
            (35, 2, 8, 0),
            (36, 0, 4, 0),
            (36, 2, 4, 0),
            (36, (-4i32) as u32, 4, 0),
            (37, 0, 4, 0),
            (37, 3, 4, 0),
            (38, 0, 4, 0),
            (38, 3, 4, 0),
            (39, 0, 4, 0),
            (40, 0, 4, 0),
            (u32::MAX, 0, 4, 0),
            (0x8000_0000, 0, 4, 0),
            (0, CURSOR_POS - INPUT_TEXT, 160, 0),
            (10, CURSOR_POS - INPUT_TEXT, 160, 0),
            (9, MAX_CHARS.wrapping_sub(INPUT_TEXT), 4, 0),
            (38, CURRENT_KEY - INPUT_TEXT, 160, 0),
            (0, PARENT_STATE.wrapping_sub(INPUT_TEXT), 4, 0),
            (37, (-2i32) as u32, (-1i32) as u32, 0),
            (37, (-2i32) as u32, 0, 0),
        ];
        fakes::boundary(
            old_type_key,
            typed_type_key,
            cases.len() as u32 * 2,
            &|c, seed| {
                setup(c, seed, 0x0018_0840);
                // `cUIState`'s own vtable (game data, not in the synthetic image) has the event
                // slot with no `this` adjustment; the fixture's table below copies it.
                c.bus.write16(UI_STATE_TABLE + WIDGET_EVENT_SLOT, 0);
                c.bus.write32(
                    UI_STATE_TABLE + WIDGET_EVENT_SLOT + SLOT_FUNCTION,
                    ON_WIDGET_EVENT,
                );
                let (key, cursor, maximum, shift) = cases[seed as usize % cases.len()];
                c.bus.write32(THIS + CURRENT_KEY, key);
                c.bus.write32(THIS + CURSOR_POS, cursor);
                c.bus.write32(THIS + MAX_CHARS, maximum);
                c.bus.write32(THIS + SHIFT_ON, shift);
                c.bus.write32(THIS + PARENT_STATE, STATE);
                c.bus.write32(STATE + STATE_VTABLE, TABLE);
                c.bus.write32(OTHER_STATE + STATE_VTABLE, TABLE);
                c.bus.write16(
                    TABLE + WIDGET_EVENT_SLOT,
                    if seed & 1 == 0 { 0 } else { (-16i16) as u16 },
                );
                c.bus
                    .write32(TABLE + WIDGET_EVENT_SLOT + SLOT_FUNCTION, ON_WIDGET_EVENT);
                if seed >= cases.len() as u32 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
        );
    }

    fn old_key_name(c: &mut Cpu) {
        ssx3_ee::s02::f_001809b0__generated(c);
        record_pc(c);
    }

    fn typed_key_name(c: &mut Cpu) {
        keyboardscreen_get_key_object_name_a(c);
        record_pc(c);
    }

    fn old_cursor_name(c: &mut Cpu) {
        ssx3_ee::s02::f_00180a90__generated(c);
        record_pc(c);
    }

    fn typed_cursor_name(c: &mut Cpu) {
        keyboard_screen_get_cursor_object_name_a(c);
        record_pc(c);
    }

    fn names_boundary(old: GuestFn, typed: GuestFn, entry: u32) {
        // Every valid key, out-of-range keys, negative/wide comparisons, NUL and
        // high-byte characters, unaligned output, and output aliasing the receiver.
        let keys: Vec<u64> = (0..=40)
            .chain([
                u64::MAX,
                (-48i64) as u64,
                (-49i64) as u64,
                i64::MIN as u64,
                0x0000_0001_0000_0009,
                0x0000_0001_0000_0024,
                0xffff_ffff_0000_0024,
                i64::MAX as u64,
            ])
            .collect();
        fakes::boundary_mapped(
            old,
            typed,
            keys.len() as u32 * 3,
            &|c, seed| {
                setup(c, seed, entry);
                c.g[A1][0] = keys[seed as usize % keys.len()];
                c.g[A2][0] = match seed as usize / keys.len() {
                    0 => OUTPUT as u64,
                    1 => (OUTPUT + 1) as u64,
                    _ => THIS as u64,
                };
            },
            map_names,
            &[],
        );
    }

    #[test]
    fn keyboardscreen_get_key_object_name_boundary() {
        names_boundary(old_key_name, typed_key_name, 0x0018_09b0);
    }

    #[test]
    fn keyboard_screen_get_cursor_object_name_boundary() {
        names_boundary(old_cursor_name, typed_cursor_name, 0x0018_0a90);
    }

    fn input_boundary(old: GuestFn, typed: GuestFn, entry: u32) {
        fakes::boundary(old, typed, 24, &|c, seed| {
            setup(c, seed, entry);
            c.bus.write32(THIS + INPUT_BINDING, SOURCE);
            c.bus.write64(
                INPUT_RESULT,
                match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    _ => 0x8123_4567_0000_0000,
                },
            );
            if seed & 1 != 0 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    macro_rules! input_boundary_test {
        ($test:ident, $old_wrapper:ident, $typed_wrapper:ident, $old:ident, $typed:ident, $entry:expr) => {
            fn $old_wrapper(c: &mut Cpu) {
                ssx3_ee::s02::$old(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                record_pc(c);
            }

            fn $typed_wrapper(c: &mut Cpu) {
                $typed(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                record_pc(c);
            }

            #[test]
            fn $test() {
                // Zero/nonzero and wide results, binding mutation, volatile clobbers, unwind.
                input_boundary($old_wrapper, $typed_wrapper, $entry);
            }
        };
    }

    input_boundary_test!(
        feui_input_is_left_boundary,
        old_input_left,
        typed_input_left,
        f_00180080__generated,
        feui_input_is_left_a,
        0x0018_0080
    );
    input_boundary_test!(
        feui_input_is_right_boundary,
        old_input_right,
        typed_input_right,
        f_001800a0__generated,
        feui_input_is_right_a,
        0x0018_00a0
    );
    input_boundary_test!(
        feui_input_is_r_shift2_boundary,
        old_input_r_shift2,
        typed_input_r_shift2,
        f_00180160__generated,
        feui_input_is_r_shift2_a,
        0x0018_0160
    );
    input_boundary_test!(
        feui_input_is_up_boundary,
        old_input_up,
        typed_input_up,
        f_00180040__generated,
        feui_input_is_up_a,
        0x0018_0040
    );
    input_boundary_test!(
        feui_input_is_down_boundary,
        old_input_down,
        typed_input_down,
        f_00180060__generated,
        feui_input_is_down_a,
        0x0018_0060
    );
}
