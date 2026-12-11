//! Credits scrolling, widget actions and front-end state lifecycle.
//!
//! Shared UI objects retain their compatibility layout; scrolling and selections use
//! native values. Activation/rendering remain legacy until their initial scratch
//! values and the marker/scale buffer's reuse have a proven native representation.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const STATE_VTABLE: u32 = 0x08;
const STATE_KIND: u32 = 0x0c;
const STATE_ENGINE: u32 = 0x10;
const STATE_SCREENS: u32 = 0x24;
const STATE_SCREEN: u32 = 0x40;
const STATE_EVENT_SELECT: u32 = 0x48;
const CREDITS_MARKER: u32 = 0x58;
const CREDITS_SCROLL: u32 = 0x60;
const CREDITS_SPEED: u32 = 0x64;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATE_MANAGER: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const CUSTOM_NEXT_STATE_SLOT: u32 = 0x28;
const OBJECT_VTABLE: u32 = 8;
const INPUT_UP_SLOT: u32 = 0x88;
const INPUT_DOWN_SLOT: u32 = 0x90;
const WIDGET_VISIBLE_SLOT: u32 = 0x48;
const WIDGET_FLAGS: u32 = 0x90;
const WIDGET_SELECTION: u32 = 0x95;
const VIRTUAL_FUNCTION: u32 = 4;
const FLOW_STATE_GP_OFFSET: u32 = 0x1d90;

const CREDITS_VTABLE: u32 = 0x0046_bdf8;
const EVENT_SELECT_VTABLE: u32 = 0x0046_bd28;
const CREDITS_SCREEN_NAME: u32 = 0x0045_db80;
const CREDITS_FLAGS_NAME: u32 = 0x0045_db90;
const CREDITS_MARKER_NAMES: [u32; 2] = [0x0045_dba0, 0x0045_dbb0];
const SELECTION_WIDGET_NAME: u32 = 0x004a_1398;

const UPDATE_STATE: u32 = 0x0039_e510;
const HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const FIND_WIDGET: u32 = 0x0039_d860;
const SWITCH_STATE: u32 = 0x0039_f400;
const FIRST_SCREEN: u32 = 0x0039_7840;
const SET_SELECTION: u32 = 0x001a_0708;
const STATE_CTOR: u32 = 0x0039_e2a0;
const EVENT_SELECT_CTOR: u32 = 0x0020_06b8;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

// Constructors, virtual results and forwarded pointers are whole 64-bit ABI values.
fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, vtable_offset: u32, slot: u32) -> (u32, u64) {
    let table = c.lw(field(object, vtable_offset));
    let entry = field(table, slot);
    let delta = c.lh(entry) as u32;
    let target = c.lw(entry.wrapping_add(VIRTUAL_FUNCTION)) as u32;
    (target, sx((object as u32).wrapping_add(delta)))
}

pub fn credits_update(c: &mut Cpu, this: u64) -> Flow {
    let scroll = c.lw(field(this, CREDITS_SCROLL)) as u32;
    let speed = c.lw(field(this, CREDITS_SPEED));
    let step = if ssx3_game_base::tick::ui_frame_due(c) {
        speed as u32
    } else {
        0
    };
    c.sw(
        field(this, CREDITS_SCROLL),
        scroll.wrapping_add(step) as u64,
    );
    gcall_wide(c, UPDATE_STATE, &[this, speed])?;
    Ok(())
}

fn update_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if credits_update(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn credits_handle_input(c: &mut Cpu, this: u64, pad: u64) -> Result<u32, Unwound> {
    let (target, adjusted) = virtual_target(c, pad, OBJECT_VTABLE, INPUT_UP_SLOT);
    if gcall_wide(c, target, &[adjusted])? != 0 {
        let speed = c.lw(field(this, CREDITS_SPEED)) as i64;
        if speed >= -7 {
            c.sw(
                field(this, CREDITS_SPEED),
                (speed as u32).wrapping_sub(1) as u64,
            );
        }
        return Ok(1);
    }
    let (target, adjusted) = virtual_target(c, pad, OBJECT_VTABLE, INPUT_DOWN_SLOT);
    if gcall_wide(c, target, &[adjusted])? == 0 {
        return Ok(0);
    }
    let speed = c.lw(field(this, CREDITS_SPEED)) as i64;
    if speed < 8 {
        c.sw(
            field(this, CREDITS_SPEED),
            (speed as u32).wrapping_add(1) as u64,
        );
    }
    Ok(1)
}

fn input_a(c: &mut Cpu) {
    let (this, pad) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = credits_handle_input(c, this, pad) {
        abi::set_ret(c, result);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn credits_widget_notify(event: u64) -> u32 {
    if matches!(event, 6 | 8 | 9) {
        0x100
    } else {
        0x101
    }
}

fn notify_a(c: &mut Cpu) {
    let result = credits_widget_notify(abi::arg64(c, 2));
    abi::set_ret(c, result);
    abi::ret(c);
}

pub fn credits_widget_action(c: &mut Cpu, this: u64, item: u64, event: u64) -> Flow {
    if item == 0 || event != 6 {
        return Ok(());
    }
    let engine = c.lw(field(this, STATE_ENGINE));
    let custom = c.lw(field(engine, ENGINE_CUSTOM));
    let (target, adjusted) = virtual_target(c, custom, CUSTOM_VTABLE, CUSTOM_NEXT_STATE_SLOT);
    let next = gcall_wide(c, target, &[adjusted, this, 0x24, custom])?;
    if next != 0 {
        let engine = c.lw(field(this, STATE_ENGINE));
        gcall_wide(
            c,
            SWITCH_STATE,
            &[sx(field(engine, ENGINE_STATE_MANAGER)), next],
        )?;
    }
    Ok(())
}

fn action_a(c: &mut Cpu) {
    let (this, item, event) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if credits_widget_action(c, this, item, event).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn state_deactivate(c: &mut Cpu, this: u64, flow_state: u32) -> Flow {
    let screen = gcall_wide(c, FIRST_SCREEN, &[sx(field(this, STATE_SCREENS))])?;
    if screen == 0 {
        return Ok(());
    }
    let hash = gcall_wide(c, HASH, &[SELECTION_WIDGET_NAME as u64])?;
    let widget = gcall_wide(c, FIND_WIDGET, &[screen, hash])?;
    if widget != 0 {
        let state = c.lb(field(this, STATE_KIND));
        let selection = c.lb(field(widget, WIDGET_SELECTION));
        gcall_wide(c, SET_SELECTION, &[sx(flow_state), state, selection])?;
    }
    Ok(())
}

fn deactivate_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let flow_state = (c.g[GP][0] as u32).wrapping_add(FLOW_STATE_GP_OFFSET);
    let ra = c.g[RA][0];
    if state_deactivate(c, this, flow_state).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn event_select_ctor(c: &mut Cpu, this: u64, engine: u64) -> Result<u64, Unwound> {
    gcall_wide(c, STATE_CTOR, &[this, engine])?;
    c.sw(field(this, STATE_KIND), 0x13);
    c.sw(field(this, STATE_VTABLE), EVENT_SELECT_VTABLE as u64);
    gcall_wide(c, EVENT_SELECT_CTOR, &[sx(field(this, STATE_EVENT_SELECT))])?;
    Ok(this)
}

fn event_ctor_a(c: &mut Cpu) {
    let (this, engine) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = event_select_ctor(c, this, engine) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn credits_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    gcall_wide(c, STATE_CTOR, &[this, 0])?;
    c.sw(field(this, STATE_VTABLE), CREDITS_VTABLE as u64);
    Ok(this)
}

fn credits_ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = credits_ctor(c, this) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn credits_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = c.lw(field(this, STATE_ENGINE));
    let hash = gcall_wide(c, HASH, &[CREDITS_SCREEN_NAME as u64])?;
    let screen = gcall_wide(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    c.sw(field(this, STATE_SCREEN), screen);
    if screen != 0 {
        gcall_wide(c, START_SCREEN, &[screen, 0, 0])?;
    }

    let hash = gcall_wide(c, HASH, &[CREDITS_FLAGS_NAME as u64])?;
    let screen = c.lw(field(this, STATE_SCREEN));
    let flags_widget = gcall_wide(c, FIND_WIDGET, &[screen, hash])?;
    if flags_widget != 0 {
        let flags = c.lw(field(flags_widget, WIDGET_FLAGS));
        c.sw(field(flags_widget, WIDGET_FLAGS), flags | 8);
    }

    for name in CREDITS_MARKER_NAMES {
        let hash = gcall_wide(c, HASH, &[name as u64])?;
        let screen = c.lw(field(this, STATE_SCREEN));
        let marker = gcall_wide(c, FIND_WIDGET, &[screen, hash])?;
        // Both lookups replace this same field, including a null second result.
        c.sw(field(this, CREDITS_MARKER), marker);
        if marker != 0 {
            let (target, adjusted) = virtual_target(c, marker, OBJECT_VTABLE, WIDGET_VISIBLE_SLOT);
            gcall_wide(c, target, &[adjusted, 0, marker])?;
        }
    }
    Ok(())
}

fn init_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if credits_init(c, this).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f038;
    const MAGIC: u32 = 0x6e12_0003;
    const BASE: u32 = DATA + 0x78000;
    const STATE: u32 = BASE + 0x100;
    const ENGINE: u32 = BASE + 0x400;
    const ENGINE2: u32 = BASE + 0x800;
    const CUSTOM: u32 = BASE + 0xc00;
    const PAD: u32 = BASE + 0x1000;
    const TABLE: u32 = BASE + 0x1400;
    const TABLE2: u32 = BASE + 0x1600;
    const WIDGET: u32 = BASE + 0x1800;
    const FLAGS_WIDGET: u32 = BASE + 0x1c00;
    const SCREEN: u32 = BASE + 0x2000;
    const SCREEN2: u32 = BASE + 0x2400;
    const COUNT: u32 = BASE + 0x2a00;
    const MUTATE: u32 = BASE + 0x2a08;
    const UNWIND_AT: u32 = BASE + 0x2a0c;
    const LOOKUP_INDEX: u32 = BASE + 0x2a10;
    const RESULT: u32 = BASE + 0x2b00;
    const UP_ANSWER: u32 = BASE + 0x2b10;
    const DOWN_ANSWER: u32 = BASE + 0x2b18;
    const NEXT_ANSWER: u32 = BASE + 0x2b20;
    const SCREEN_ANSWER: u32 = BASE + 0x2b28;
    const FIRST_ANSWER: u32 = BASE + 0x2b30;
    const AFTER_UP_SPEED: u32 = BASE + 0x2b38;
    const AFTER_DOWN_SPEED: u32 = BASE + 0x2b3c;
    const LOOKUP_ANSWERS: u32 = BASE + 0x2c00;
    const JOURNAL: u32 = BASE + 0x3000;
    const FE_INPUT_VTABLE: u32 = 0x0046_d1d0;
    const TEXT_SCROLL_VTABLE: u32 = 0x0049_4278;
    const FE_CUSTOM_VTABLE: u32 = 0x0046_d810;
    const UP: u32 = 0x0018_0040;
    const DOWN: u32 = 0x0018_0060;
    const SET_VISIBLE: u32 = 0x003a_4a88;
    const NEXT_STATE: u32 = 0x001a_16c0;

    fn wide(seed: u32, value: u32) -> u64 {
        value as u64
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    // The eight buffer-free interfaces here consume no t0-t3 or f14-f15.
    // Unary input/list/hash methods, the two-argument constructors/lookup/visibility/
    // state switch, and three-argument frame/selection methods were checked in the
    // generated callees. Keep supplied arguments too (Update's speed, virtual a2/a3).
    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 4] {
        let args = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        let n = c.bus.read32(COUNT);
        assert!(n < 32);
        c.bus.write32(COUNT, n + 1);
        let at = JOURNAL + n * 0x40;
        c.bus.write32(at, target);
        for (i, arg) in args.into_iter().enumerate() {
            if i < argc {
                c.bus.write64(at + 8 + i as u32 * 8, arg);
            } else {
                // Ignore only registers outside the callee's proven interface.
                c.g[A0 + i][0] = 0;
            }
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_1200 | n << 4;
        }
        args
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $generated:path, $body:expr) => {
            static $previous: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $generated);
                }
                ($body)(c);
            }
        };
    }

    fake!(
        update,
        PREV_UPDATE,
        ee::s13::f_0039e510__generated,
        |c: &mut Cpu| {
            let args = record(c, UPDATE_STATE, 2);
            let scroll = c.bus.read32(field(args[0], CREDITS_SCROLL));
            c.bus.write32(JOURNAL + 0xe00, scroll);
        }
    );

    fake!(
        create,
        PREV_CREATE,
        ee::s13::f_00397cc0__generated,
        |c: &mut Cpu| {
            record(c, CREATE_SCREEN, 4);
            c.g[V0][0] = c.bus.read64(SCREEN_ANSWER);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(STATE + STATE_SCREEN, SCREEN2);
            }
        }
    );
    fake!(
        start,
        PREV_START,
        ee::s13::f_0039c870__generated,
        |c: &mut Cpu| {
            record(c, START_SCREEN, 3);
            let stored_screen = c.bus.read32(STATE + STATE_SCREEN);
            c.bus.write32(JOURNAL + 0xe20, stored_screen);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(STATE + STATE_SCREEN, SCREEN2);
            }
        }
    );
    fake!(
        visible,
        PREV_VISIBLE,
        ee::s13::f_003a4a88__generated,
        |c: &mut Cpu| {
            record(c, SET_VISIBLE, 3);
            let marker = c.bus.read32(STATE + CREDITS_MARKER);
            let n = c.bus.read32(LOOKUP_INDEX);
            c.bus.write32(JOURNAL + 0xe30 + n * 4, marker);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(STATE + STATE_SCREEN, SCREEN2);
                c.bus.write32(STATE + CREDITS_MARKER, 0);
            }
        }
    );

    fake!(
        hash,
        PREV_HASH,
        ee::s10::f_00317670__generated,
        |c: &mut Cpu| {
            let args = record(c, HASH, 1);
            c.g[V0][0] = 0x9876_5432_0000_0000 | args[0].wrapping_mul(3) as u32 as u64;
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(STATE + STATE_ENGINE, ENGINE2);
                c.bus.write32(STATE + STATE_SCREEN, SCREEN2);
            }
        }
    );
    fake!(
        first,
        PREV_FIRST,
        ee::s13::f_00397840__generated,
        |c: &mut Cpu| {
            record(c, FIRST_SCREEN, 1);
            c.g[V0][0] = c.bus.read64(FIRST_ANSWER);
        }
    );
    fake!(
        lookup,
        PREV_LOOKUP,
        ee::s13::f_0039d860__generated,
        |c: &mut Cpu| {
            record(c, FIND_WIDGET, 2);
            let n = c.bus.read32(LOOKUP_INDEX);
            assert!(n < 3);
            c.bus.write32(LOOKUP_INDEX, n + 1);
            c.g[V0][0] = c.bus.read64(LOOKUP_ANSWERS + n * 8);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write8(STATE + STATE_KIND, 0xfe);
                c.bus.write8(WIDGET + WIDGET_SELECTION, 0x81);
                c.bus.write32(STATE + STATE_SCREEN, SCREEN2);
            }
        }
    );
    fake!(
        selection,
        PREV_SELECTION,
        ee::s03::f_001a0708__generated,
        |c: &mut Cpu| {
            record(c, SET_SELECTION, 3);
        }
    );
    fake!(
        base_ctor,
        PREV_BASE_CTOR,
        ee::s13::f_0039e2a0__generated,
        |c: &mut Cpu| {
            let args = record(c, STATE_CTOR, 2);
            let this = args[0] as u32;
            c.bus.write32(this + STATE_ENGINE, args[1] as u32);
            c.bus.write32(this + STATE_KIND, 0xabcd_1234);
            c.bus.write32(this + STATE_VTABLE, 0xfeed_1234);
            c.g[V0][0] = args[0] ^ 0x1234_5678_0000_0000;
        }
    );
    fake!(
        embedded_ctor,
        PREV_EMBEDDED_CTOR,
        ee::s05::f_002006b8__generated,
        |c: &mut Cpu| {
            // This currently ignores its object argument, but the caller supplies it.
            record(c, EVENT_SELECT_CTOR, 1);
            let vtable = c.bus.read32(STATE + STATE_VTABLE);
            let kind = c.bus.read32(STATE + STATE_KIND);
            c.bus.write32(JOURNAL + 0xe10, vtable);
            c.bus.write32(JOURNAL + 0xe14, kind);
        }
    );

    fake!(
        next_state,
        PREV_NEXT_STATE,
        ee::s03::f_001a16c0__generated,
        |c: &mut Cpu| {
            record(c, NEXT_STATE, 4);
            c.g[V0][0] = c.bus.read64(NEXT_ANSWER);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(STATE + STATE_ENGINE, ENGINE2);
            }
        }
    );
    fake!(
        switch,
        PREV_SWITCH,
        ee::s13::f_0039f400__generated,
        |c: &mut Cpu| {
            record(c, SWITCH_STATE, 2);
        }
    );

    fake!(
        up,
        PREV_UP,
        ee::s02::f_00180040__generated,
        |c: &mut Cpu| {
            record(c, UP, 1);
            c.g[V0][0] = c.bus.read64(UP_ANSWER);
            if c.bus.read32(MUTATE) != 0 {
                let speed = c.bus.read32(AFTER_UP_SPEED);
                c.bus.write32(STATE + CREDITS_SPEED, speed);
                c.bus.write32(PAD + OBJECT_VTABLE, TABLE2);
            }
        }
    );
    fake!(
        down,
        PREV_DOWN,
        ee::s02::f_00180060__generated,
        |c: &mut Cpu| {
            record(c, DOWN, 1);
            c.g[V0][0] = c.bus.read64(DOWN_ANSWER);
            if c.bus.read32(MUTATE) != 0 {
                let speed = c.bus.read32(AFTER_DOWN_SPEED);
                c.bus.write32(STATE + CREDITS_SPEED, speed);
            }
        }
    );

    fn slot(c: &mut Cpu, table: u32, offset: u32, delta: i16, target: u32) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write32(table + offset + VIRTUAL_FUNCTION, target);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, 0x6e12_0003_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        c.pc = entry;
        for i in 0..0x4000 {
            c.bus.write8(BASE + i, 0);
        }
        for i in 0..0x300 {
            c.bus
                .write8(STATE + i, fakes::mix(seed as u64 ^ i as u64) as u8);
        }
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(STATE + STATE_ENGINE, ENGINE);
        c.bus.write32(STATE + STATE_SCREEN, SCREEN);
        c.g[A0][0] = wide(seed, STATE);
        c.bus.write32(GATE, MAGIC);
    }

    // Positive/negative/wrapping scroll steps, signed-word boundaries, unwind and
    // preservation of one authored scroll step per 60 Hz frame at 120 Hz.
    #[test]
    fn update_boundary() {
        fakes::boundary(ee::s02::f_001863b8__generated, update_a, 36, &|c, seed| {
            base(c, seed, 0x0018_63b8);
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_0039E510),
                update,
                &PREV_UPDATE,
            );
            c.bus.write32(ssx3_game_base::tick::APPMAN_PTR, 0);
            c.bus.write32(
                STATE + CREDITS_SCROLL,
                [0, 7, u32::MAX, i32::MAX as u32][seed as usize % 4],
            );
            c.bus.write32(
                STATE + CREDITS_SPEED,
                [0, 1, (-8i32) as u32, i32::MIN as u32][seed as usize / 4 % 4],
            );
            if seed >= 32 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
        for speed in [-8i32, -1, 0, 1, 8] {
            let position = |hz: u32, ticks: u32| {
                let mut c = difftest::fresh();
                base(&mut c, 0, 0x0018_63b8);
                fakes::hook(
                    addr_of_mut!(ee::s13::OVERRIDE_0039E510),
                    update,
                    &PREV_UPDATE,
                );
                let app = BASE + 0x2800;
                c.bus.write32(ssx3_game_base::tick::APPMAN_PTR, app);
                c.bus.write32(app + ssx3_game_base::tick::APPMAN_RATE, hz);
                c.bus.write32(STATE + CREDITS_SCROLL, 0);
                c.bus.write32(STATE + CREDITS_SPEED, speed as u32);
                for tick in 1..=ticks {
                    c.bus
                        .write32(app + ssx3_game_base::tick::APPMAN_VSYNC, tick);
                    credits_update(&mut c, STATE as u64).unwrap();
                }
                c.bus.read32(STATE + CREDITS_SCROLL)
            };
            assert_eq!(position(60, 1), position(120, 2));
        }
    }

    fn input_old(c: &mut Cpu) {
        ee::s02::f_001863e8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn input_native(c: &mut Cpu) {
        input_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Neither input; each direction, its saturation threshold and signed extremes;
    // wide truthy results; negative this deltas; speed/table changes during callbacks.
    #[test]
    fn input_boundary() {
        fakes::boundary(input_old, input_native, 48, &|c, seed| {
            base(c, seed, 0x0018_63e8);
            fakes::hook(addr_of_mut!(ee::s02::OVERRIDE_00180040), up, &PREV_UP);
            fakes::hook(addr_of_mut!(ee::s02::OVERRIDE_00180060), down, &PREV_DOWN);
            assert_eq!(c.bus.read32(FE_INPUT_VTABLE + INPUT_UP_SLOT + 4), UP);
            assert_eq!(c.bus.read32(FE_INPUT_VTABLE + INPUT_DOWN_SLOT + 4), DOWN);
            let case = seed as usize % 8;
            c.g[A1][0] = wide(seed + 1, PAD);
            c.bus.write32(PAD + OBJECT_VTABLE, TABLE);
            slot(c, TABLE, INPUT_UP_SLOT, -12, UP);
            slot(c, TABLE, INPUT_DOWN_SLOT, 16, DOWN);
            slot(c, TABLE2, INPUT_DOWN_SLOT, -20, DOWN);
            let speed = [0i32, 7, -7, -8, i32::MAX, 8, i32::MIN, 9][case] as u32;
            c.bus.write32(STATE + CREDITS_SPEED, speed);
            c.bus.write32(AFTER_UP_SPEED, speed.wrapping_add(1));
            c.bus.write32(AFTER_DOWN_SPEED, speed.wrapping_sub(1));
            c.bus.write32(MUTATE, (seed / 8) % 2);
            let pressed = if seed % 3 == 0 { 1u64 << 32 } else { 1 };
            c.bus
                .write64(UP_ANSWER, if matches!(case, 2..=4) { pressed } else { 0 });
            c.bus
                .write64(DOWN_ANSWER, if case == 0 { 0 } else { pressed });
            if seed >= 40 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
        });
    }

    fn notify_old(c: &mut Cpu) {
        ee::s02::f_00186478__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn notify_native(c: &mut Cpu) {
        notify_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Below 6, 6, 7, 8/9, >=10 and noncanonical whole-register event values.
    #[test]
    fn notify_boundary() {
        fakes::boundary_mapped(
            notify_old,
            notify_native,
            32,
            &|c, seed| {
                base(c, seed, 0x0018_6478);
                c.g[A2][0] = [0, 5, 6, 7, 8, 9, 10, u64::MAX, 0x1_0000_0006, 0x1_0000_0008]
                    [seed as usize % 10];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Null item, other events, missing next state and successful switch. Whole-register
    // item/result checks, real virtual-slot targets/deltas, and a live engine reload.
    #[test]
    fn action_boundary() {
        fakes::boundary(ee::s02::f_001864b0__generated, action_a, 40, &|c, seed| {
            base(c, seed, 0x0018_64b0);
            fakes::hook(
                addr_of_mut!(ee::s03::OVERRIDE_001A16C0),
                next_state,
                &PREV_NEXT_STATE,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_0039F400),
                switch,
                &PREV_SWITCH,
            );
            assert_eq!(
                c.bus.read32(FE_CUSTOM_VTABLE + CUSTOM_NEXT_STATE_SLOT + 4),
                NEXT_STATE
            );
            c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
            c.bus.write32(CUSTOM + CUSTOM_VTABLE, TABLE);
            slot(c, TABLE, CUSTOM_NEXT_STATE_SLOT, -16, NEXT_STATE);
            let case = seed % 8;
            c.g[A1][0] = match case {
                0 => 0,
                5 => 1u64 << 32,
                _ => wide(seed + 1, WIDGET),
            };
            c.g[A2][0] = match case {
                1 => 5,
                6 => 0x1_0000_0006,
                7 => u64::MAX,
                _ => 6,
            };
            c.bus.write64(
                NEXT_ANSWER,
                match case {
                    2 => 0,
                    4 => 1u64 << 32,
                    _ => wide(seed + 2, SCREEN2),
                },
            );
            c.bus.write32(MUTATE, (seed / 8) % 2);
            if seed >= 32 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
        });
    }

    // No screen, no matching widget, and signed-byte state/selection forwarding.
    // The lookup mutates both fields to require their post-call reload.
    #[test]
    fn deactivate_boundary() {
        fakes::boundary(
            ee::s02::f_001865a8__generated,
            deactivate_a,
            36,
            &|c, seed| {
                base(c, seed, 0x0018_65a8);
                fakes::hook(addr_of_mut!(ee::s13::OVERRIDE_00397840), first, &PREV_FIRST);
                fakes::hook(addr_of_mut!(ee::s10::OVERRIDE_00317670), hash, &PREV_HASH);
                fakes::hook(
                    addr_of_mut!(ee::s13::OVERRIDE_0039D860),
                    lookup,
                    &PREV_LOOKUP,
                );
                fakes::hook(
                    addr_of_mut!(ee::s03::OVERRIDE_001A0708),
                    selection,
                    &PREV_SELECTION,
                );
                c.bus.write64(
                    FIRST_ANSWER,
                    if seed % 3 == 0 {
                        0
                    } else {
                        wide(seed + 1, SCREEN)
                    },
                );
                c.bus.write64(
                    LOOKUP_ANSWERS,
                    if seed % 3 == 1 {
                        0
                    } else {
                        wide(seed + 2, WIDGET)
                    },
                );
                c.bus
                    .write8(STATE + STATE_KIND, [0, 0x7f, 0x80, 0xff][seed as usize % 4]);
                c.bus.write8(
                    WIDGET + WIDGET_SELECTION,
                    [0xff, 0x80, 0x7f, 0][seed as usize / 4 % 4],
                );
                c.bus.write32(MUTATE, (seed / 3) % 2);
                if seed >= 30 {
                    c.bus.write32(UNWIND_AT, seed % 4);
                }
            },
        );
    }

    fn event_ctor_old(c: &mut Cpu) {
        ee::s02::f_00186610__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn event_ctor_native(c: &mut Cpu) {
        event_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Wide receiver/result and forwarded engine; base ctor clobbers volatile arguments;
    // embedded construction observes both installed compatibility fields.
    #[test]
    fn event_ctor_boundary() {
        fakes::boundary(event_ctor_old, event_ctor_native, 24, &|c, seed| {
            base(c, seed, 0x0018_6610);
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_0039E2A0),
                base_ctor,
                &PREV_BASE_CTOR,
            );
            fakes::hook(
                addr_of_mut!(ee::s05::OVERRIDE_002006B8),
                embedded_ctor,
                &PREV_EMBEDDED_CTOR,
            );
            c.g[A1][0] = wide(seed + 1, ENGINE);
            if seed >= 18 {
                c.bus.write32(UNWIND_AT, seed % 2);
            }
        });
    }

    fn credits_ctor_old(c: &mut Cpu) {
        ee::s04::f_001de4b0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn credits_ctor_native(c: &mut Cpu) {
        credits_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Default-owner construction, replacing a base-installed vtable and preserving the
    // whole receiver as the result, regardless of the base constructor's return value.
    #[test]
    fn credits_ctor_boundary() {
        fakes::boundary(credits_ctor_old, credits_ctor_native, 24, &|c, seed| {
            base(c, seed, 0x001d_e4b0);
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_0039E2A0),
                base_ctor,
                &PREV_BASE_CTOR,
            );
            c.g[A1][0] = wide(seed + 1, ENGINE);
            if seed >= 18 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    // Every nullable screen/flag/marker combination. Both marker lookups overwrite
    // the same field; callbacks repoint the engine/screen and clobber arguments.
    // A flags word aliases STATE_SCREEN, requiring the next lookup's live reload.
    #[test]
    fn init_boundary() {
        fakes::boundary(ee::s02::f_00185a98__generated, init_a, 64, &|c, seed| {
            base(c, seed, 0x0018_5a98);
            fakes::hook(addr_of_mut!(ee::s10::OVERRIDE_00317670), hash, &PREV_HASH);
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_00397CC0),
                create,
                &PREV_CREATE,
            );
            fakes::hook(addr_of_mut!(ee::s13::OVERRIDE_0039C870), start, &PREV_START);
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_0039D860),
                lookup,
                &PREV_LOOKUP,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003A4A88),
                visible,
                &PREV_VISIBLE,
            );
            assert_eq!(
                c.bus
                    .read32(TEXT_SCROLL_VTABLE + WIDGET_VISIBLE_SLOT + VIRTUAL_FUNCTION),
                SET_VISIBLE
            );
            c.bus.write32(WIDGET + OBJECT_VTABLE, TABLE);
            c.bus.write32(FLAGS_WIDGET + OBJECT_VTABLE, TABLE2);
            slot(c, TABLE, WIDGET_VISIBLE_SLOT, -12, SET_VISIBLE);
            slot(c, TABLE2, WIDGET_VISIBLE_SLOT, 16, SET_VISIBLE);
            c.bus.write32(FLAGS_WIDGET + WIDGET_FLAGS, 0x8000_0041);
            c.bus.write64(
                SCREEN_ANSWER,
                if seed & 1 == 0 {
                    0
                } else {
                    wide(seed + 1, SCREEN)
                },
            );
            let flags_widget = if seed / 16 == 2 {
                STATE + STATE_SCREEN - WIDGET_FLAGS
            } else {
                FLAGS_WIDGET
            };
            for (i, (bit, widget)) in [(2, flags_widget), (4, WIDGET), (8, FLAGS_WIDGET)]
                .into_iter()
                .enumerate()
            {
                c.bus.write64(
                    LOOKUP_ANSWERS + i as u32 * 8,
                    if seed & bit == 0 {
                        0
                    } else {
                        wide(seed + i as u32, widget)
                    },
                );
            }
            c.bus.write32(MUTATE, (seed / 16) % 2);
            if seed >= 48 {
                c.bus.write32(UNWIND_AT, seed % 11);
            }
        });
    }
}

// OnActivate (0x185ba0) and Render (0x185f40) remain installed as old bodies:
// their first Vec3 outputs can be untouched, and Render reuses one marker/scale
// vector across rows. Initial-value provenance and no-write reachability are open.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_63b8, update_a, "cFEOptionsCredits_Update"),
    (0x0018_63e8, input_a, "cFEOptionsCredits_HandleInput"),
    (0x0018_6478, notify_a, "cFEOptionsCredits_OnWidgetNotify"),
    (0x0018_64b0, action_a, "cFEOptionsCredits_OnWidgetAction"),
    (0x0018_65a8, deactivate_a, "cFEState_OnDeactivate"),
    (0x0018_6610, event_ctor_a, "cFEStateEventSelect_ctor"),
    (0x001d_e4b0, credits_ctor_a, "cFEOptionsCredits_ctor_2"),
    (0x0018_5a98, init_a, "cFEOptionsCredits_Init"),
];
