//! Multiplayer circuit screen hooks and the front-end file manager's lifecycle.
//!
//! The manager is five file records and an archive handle, not a thread or semaphore.
//! Their compatibility layout remains for the existing request/update/cancel code.
//! Locals and iteration are native; no guest frames or cycle accounting remain here.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;
const ENGINE_CUSTOM: u32 = 0;
const ENGINE_STATE_STACK: u32 = 0x18;
const CUSTOM_VTABLE: u32 = 4;
const CUSTOM_NEXT_SLOT: u32 = 4;
const CUSTOM_PREVIOUS_SLOT: u32 = 5;
const WIDGET_FLAGS: u32 = 0x14;
const WIDGET_DATA: u32 = 0x18;
const WIDGET_NOT_READY: u32 = 1;
const WIDGET_READY: u32 = 0x80;

const ASYNC_SLOT_COUNT: u32 = 5;
const ASYNC_SLOT_SIZE: u32 = 0x11c;
const ASYNC_NAME: u32 = 0;
const ASYNC_DATA: u32 = 0x100;
const ASYNC_FILE: u32 = 0x104;
const ASYNC_TEXTURE_KIND: u32 = 0x108;
const ASYNC_STATE: u32 = 0x10c;
const ASYNC_F110: u32 = 0x110;
const ASYNC_F114: u32 = 0x114;
const ASYNC_CANCEL_FRAME: u32 = 0x118;
const MANAGER_ARCHIVE: u32 = 0x58c;

const SCREEN_NAME: u32 = 0x0046_13c8;
const CIRCUIT_NAME: u32 = 0x004a_19e8;
const ARCHIVE_NAME: u32 = 0x0046_1418;
const EMPTY_NAME: u32 = 0x004a_1408;

const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_FRAME: u32 = 0x0039_c870;
const FIND_OBJECT: u32 = 0x0039_d860;
const SELECTED_DATA: u32 = 0x0039_a708;
const LOOKUP_FRAME: u32 = 0x0039_c778;
const BASE_ACTIVATE: u32 = 0x0039_e4c0;
const PUSH_STATE: u32 = 0x0039_f400;
const EMPTY_INIT_HOOK: u32 = 0x001a_34a0;
const EMPTY_HOOK: u32 = 0x001a_34a8;
const PATH_EXISTS: u32 = 0x0031_7f38;
const MOUNT_ARCHIVE: u32 = 0x003d_ed50;
const UNMOUNT_ARCHIVE: u32 = 0x003d_edc0;
const DELETE: u32 = 0x0031_7e50;
const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
const IS_PEAK_LOCKED: u32 = 0x0014_6008;
const CANCEL_FILE: u32 = 0x001a_38c0;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn read_field(c: &mut Cpu, object: u64, offset: u32) -> u64 {
    c.lw(field(object, offset))
}

/// Whole-register moves and null/sentinel tests in these hooks must not narrow a
/// callee's answer. Only this legacy-call boundary touches its argument registers.
fn gcall_wide(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    assert!(args.len() <= 4);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn cfe_state_mp_circuit_on_create_screen(c: &mut Cpu, state: u64) -> Flow {
    let engine = read_field(c, state, STATE_ENGINE);
    let name = gcall_wide(c, STR_HASH, &[SCREEN_NAME as u64])?;
    let screen = gcall_wide(c, CREATE_SCREEN, &[engine, state, name, 0])?;
    c.sw(field(state, STATE_SCREEN), screen);
    if screen != 0 {
        gcall_wide(c, START_FRAME, &[screen, 0, 0])?;
    }
    let name = gcall_wide(c, STR_HASH, &[CIRCUIT_NAME as u64])?;
    let screen = read_field(c, state, STATE_SCREEN);
    let widget = gcall_wide(c, FIND_OBJECT, &[screen, name])?;
    if widget != 0 {
        let flags = read_field(c, widget, WIDGET_FLAGS) as u32;
        c.sw(
            field(widget, WIDGET_FLAGS),
            ((flags & !WIDGET_NOT_READY) | WIDGET_READY) as u64,
        );
        gcall_wide(c, EMPTY_INIT_HOOK, &[state, widget])?;
    }
    Ok(())
}

pub fn c_fe_state_mp_circuit_on_activate(c: &mut Cpu, state: u64, previous: u64) -> Flow {
    let name = gcall_wide(c, STR_HASH, &[CIRCUIT_NAME as u64])?;
    let screen = read_field(c, state, STATE_SCREEN);
    let widget = gcall_wide(c, FIND_OBJECT, &[screen, name])?;
    if widget != 0 {
        play_selected_frame(c, state, widget)?;
    }
    gcall_wide(c, EMPTY_HOOK, &[state])?;
    gcall_wide(c, BASE_ACTIVATE, &[state, previous])?;
    Ok(())
}

pub fn fe_async_manager_ctor(c: &mut Cpu, manager: u64) -> R<u64> {
    if gcall_wide(c, PATH_EXISTS, &[ARCHIVE_NAME as u64])? != 0 {
        let handle = sx(field(manager, MANAGER_ARCHIVE));
        gcall_wide(c, MOUNT_ARCHIVE, &[ARCHIVE_NAME as u64, 0, 100, handle])?;
    }
    Ok(manager)
}

pub fn fe_async_manager_dtor(c: &mut Cpu, manager: u64, flags: u64) -> Flow {
    if gcall_wide(c, PATH_EXISTS, &[ARCHIVE_NAME as u64])? != 0 {
        let handle = read_field(c, manager, MANAGER_ARCHIVE);
        gcall_wide(c, UNMOUNT_ARCHIVE, &[handle, 100])?;
    }
    if flags & 1 != 0 {
        gcall_wide(c, DELETE, &[manager])?;
    }
    Ok(())
}

pub fn feasync_manager_init(c: &mut Cpu, manager: u32) {
    for index in 0..ASYNC_SLOT_COUNT {
        let slot = manager.wrapping_add(index * ASYNC_SLOT_SIZE);
        // The name can alias a record: its byte is read before this record's stores.
        let empty = c.lbu(EMPTY_NAME);
        c.sw(slot.wrapping_add(ASYNC_DATA), 0);
        c.sb(slot.wrapping_add(ASYNC_NAME), empty);
        c.sw(slot.wrapping_add(ASYNC_FILE), u32::MAX as u64);
        c.sw(slot.wrapping_add(ASYNC_TEXTURE_KIND), 1);
        c.sw(slot.wrapping_add(ASYNC_STATE), 0);
        c.sw(slot.wrapping_add(ASYNC_F110), u32::MAX as u64);
        c.sw(slot.wrapping_add(ASYNC_F114), 0);
        c.sw(slot.wrapping_add(ASYNC_CANCEL_FRAME), u32::MAX as u64);
    }
}

fn play_selected_frame(c: &mut Cpu, state: u64, widget: u64) -> Flow {
    let selected = gcall_wide(c, SELECTED_DATA, &[widget])?;
    let name = gcall_wide(c, STR_HASH, &[selected])?;
    let screen = read_field(c, state, STATE_SCREEN);
    let frame = gcall_wide(c, LOOKUP_FRAME, &[screen, name])?;
    // The sentinel comparison precedes the halfword mask, and uses the whole answer.
    if frame != 0xffff {
        let screen = read_field(c, state, STATE_SCREEN);
        gcall_wide(c, START_FRAME, &[screen, frame & 0xffff, 1])?;
    }
    Ok(())
}

pub fn c_fe_state_mp_circuit_on_widget_action(
    c: &mut Cpu,
    state: u64,
    widget: u64,
    action: u64,
) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    match action {
        5 | 6 => {
            let engine = read_field(c, state, STATE_ENGINE);
            let data = read_field(c, widget, WIDGET_DATA);
            let custom = read_field(c, engine, ENGINE_CUSTOM);
            let table = read_field(c, custom, CUSTOM_VTABLE);
            let slot = if action == 5 {
                CUSTOM_NEXT_SLOT
            } else {
                CUSTOM_PREVIOUS_SLOT
            };
            let entry = field(table, slot * 8);
            let delta = c.lh(entry) as u32;
            let method = c.lw(entry.wrapping_add(4)) as u32;
            let adjusted = sx((custom as u32).wrapping_add(delta));
            // FEUICustom 0x1a0830/0x1a16c0 take (this, state, data).
            // The old a3 holds receiver scratch, not a fourth parameter; it
            // is also dead in the continuation, which reloads the engine.
            let next = gcall_wide(c, method, &[adjusted, state, data])?;
            if next != 0 {
                let engine = read_field(c, state, STATE_ENGINE);
                let stack = sx(field(engine, ENGINE_STATE_STACK));
                gcall_wide(c, PUSH_STATE, &[stack, next])?;
            }
        }
        9 => {
            play_selected_frame(c, state, widget)?;
            gcall_wide(c, EMPTY_HOOK, &[state])?;
        }
        _ => {}
    }
    Ok(())
}

pub fn c_fe_state_mp_circuit_empty_init_hook() {}

pub fn c_fe_state_mp_circuit_empty_hook() {}

pub fn c_fe_state_mp_circuit_get_max_rider_state_flags(c: &mut Cpu) -> R<u8> {
    let be = gcall_wide(c, GET_BE, &[])?;
    let interface = gcall_wide(c, GET_INTERFACE, &[be, 1])?;
    let mut best = 0u8;
    for second_player in [false, true] {
        let rider = gcall_wide(c, GET_HUMAN_RIDER, &[interface, second_player as u64])?;
        let mut count = 0u8;
        // The next peak is tested after each call: reaching 3 exits before calling it.
        for peak in 1..3 {
            let locked = gcall_wide(c, IS_PEAK_LOCKED, &[interface, rider, peak])?;
            count = count.wrapping_add(locked as u8);
        }
        best = best.max(count);
    }
    Ok(best)
}

pub fn fe_async_manager_cancel_all(c: &mut Cpu, manager: u64) -> Flow {
    for index in 0..ASYNC_SLOT_COUNT {
        gcall_wide(c, CANCEL_FILE, &[manager, index as u64])?;
    }
    Ok(())
}

pub fn c_fe_state_mp_circuit_on_widget_created() {}

fn adapt_void(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Flow) {
    let ra = c.g[RA][0];
    if body(c).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn on_create_screen_a(c: &mut Cpu) {
    let state = abi::arg64(c, 0);
    adapt_void(c, |c| cfe_state_mp_circuit_on_create_screen(c, state));
}

fn on_activate_a(c: &mut Cpu) {
    let (state, previous) = (abi::arg64(c, 0), abi::arg64(c, 1));
    adapt_void(c, |c| c_fe_state_mp_circuit_on_activate(c, state, previous));
}

fn manager_ctor_a(c: &mut Cpu) {
    let manager = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = fe_async_manager_ctor(c, manager) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn manager_dtor_a(c: &mut Cpu) {
    let (manager, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    adapt_void(c, |c| fe_async_manager_dtor(c, manager, flags));
}

fn manager_init_a(c: &mut Cpu) {
    let manager = abi::arg(c, 0);
    feasync_manager_init(c, manager);
    abi::ret(c);
}

fn on_widget_action_a(c: &mut Cpu) {
    let (state, widget, action) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    adapt_void(c, |c| {
        c_fe_state_mp_circuit_on_widget_action(c, state, widget, action)
    });
}

fn empty_init_hook_a(c: &mut Cpu) {
    c_fe_state_mp_circuit_empty_init_hook();
    abi::ret(c);
}

fn empty_hook_a(c: &mut Cpu) {
    c_fe_state_mp_circuit_empty_hook();
    abi::ret(c);
}

fn get_max_rider_state_flags_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(result) = c_fe_state_mp_circuit_get_max_rider_state_flags(c) {
        abi::set_ret(c, result as u32);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn manager_cancel_all_a(c: &mut Cpu) {
    let manager = abi::arg64(c, 0);
    adapt_void(c, |c| fe_async_manager_cancel_all(c, manager));
}

fn on_widget_created_a(c: &mut Cpu) {
    c_fe_state_mp_circuit_on_widget_created();
    abi::ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_3258,
        on_create_screen_a,
        "cFEStateMPCircuit_onCreateScreen",
    ),
    (0x001a_3308, on_activate_a, "cFEStateMPCircuit_OnActivate"),
    (0x001a_3590, manager_ctor_a, "FEAsyncManager_ctor"),
    (0x001a_35e8, manager_dtor_a, "FEAsyncManager_dtor"),
    (0x001a_3648, manager_init_a, "FEAsyncManager_Init"),
    (
        0x001a_33a0,
        on_widget_action_a,
        "cFEStateMPCircuit_OnWidgetAction",
    ),
    (
        0x001a_34a0,
        empty_init_hook_a,
        "cFEStateMPCircuit_EmptyInitHook",
    ),
    (0x001a_34a8, empty_hook_a, "cFEStateMPCircuit_EmptyHook"),
    (
        0x001a_34b8,
        get_max_rider_state_flags_a,
        "cFEStateMPCircuit_GetMaxRiderStateFlags",
    ),
    (
        0x001a_3698,
        manager_cancel_all_a,
        "FEAsyncManager_CancelAll",
    ),
    (
        0x001a_3300,
        on_widget_created_a,
        "cFEStateMPCircuit_OnWidgetCreated",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{self, Rng, DATA};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f018;
    const MAGIC: u32 = 0x6e11_0007;
    const BASE: u32 = DATA + 0x28000;
    const RESULT: u32 = BASE;
    const SEED: u32 = BASE + 0x10;
    const ENTRY: u32 = BASE + 0x14;
    const CALL_COUNT: u32 = BASE + 0x18;
    const UNWIND_AT: u32 = BASE + 0x1c;
    const STATE: u32 = BASE + 0x100;
    const MANAGER: u32 = BASE + 0x400;
    const ENGINE: u32 = BASE + 0xa00;
    const OTHER_ENGINE: u32 = BASE + 0xb00;
    const CUSTOM: u32 = BASE + 0xc00;
    const VTABLE: u32 = BASE + 0xd00;
    const WIDGET: u32 = BASE + 0xe00;
    const SCREEN: u32 = BASE + 0x1000;
    const OTHER_SCREEN: u32 = BASE + 0x1100;
    const FOUND: u32 = BASE + 0x1200;
    const INTERFACE: u32 = BASE + 0x1300;
    const COUNTS: u32 = BASE + 0x1400;
    const JOURNAL: u32 = BASE + 0x1800;
    const RECORD_SIZE: u32 = 0x30;

    // FEUICustom's actual table is 0x46d810: slot 4 creates the next state,
    // slot 5 creates the previous one. These are not synthetic method addresses.
    const FE_NEXT_STATE: u32 = 0x001a_0830;
    const FE_PREVIOUS_STATE: u32 = 0x001a_16c0;

    fn wide(value: u32, seed: u32) -> u64 {
        value as u64
            | if seed & 1 != 0 {
                (0x9abc_0123u64 ^ seed as u64) << 32
            } else {
                0
            }
    }

    fn counter_index(target: u32) -> u32 {
        match target {
            STR_HASH => 0,
            CREATE_SCREEN => 1,
            START_FRAME => 2,
            FIND_OBJECT => 3,
            SELECTED_DATA => 4,
            LOOKUP_FRAME => 5,
            BASE_ACTIVATE => 6,
            PUSH_STATE => 7,
            EMPTY_INIT_HOOK => 8,
            EMPTY_HOOK => 9,
            PATH_EXISTS => 10,
            MOUNT_ARCHIVE => 11,
            UNMOUNT_ARCHIVE => 12,
            DELETE => 13,
            GET_BE => 14,
            GET_INTERFACE => 15,
            GET_HUMAN_RIDER => 16,
            IS_PEAK_LOCKED => 17,
            CANCEL_FILE => 18,
            FE_NEXT_STATE => 19,
            FE_PREVIOUS_STATE => 20,
            _ => panic!("unfaked callee {target:#x}"),
        }
    }

    fn consumed(target: u32) -> &'static [usize] {
        // Ghidra: PathExists(0x317f38) has one parameter; its generated
        // ParseBigPath(0x3de4d0) call supplies (path, 1, out), whose callee
        // has three parameters and no incoming-a3 use. The constructor sets
        // a3 anew for MountBig; the destructor next calls two-/one-arg APIs.
        match target {
            GET_BE | EMPTY_INIT_HOOK | EMPTY_HOOK => &[],
            // BELibrary_GetInterface loads its library itself and only forwards the id.
            GET_INTERFACE => &[A1],
            STR_HASH | SELECTED_DATA | BASE_ACTIVATE | PATH_EXISTS | DELETE => &[A0],
            FIND_OBJECT | LOOKUP_FRAME | PUSH_STATE | UNMOUNT_ARCHIVE | GET_HUMAN_RIDER
            | CANCEL_FILE => &[A0, A1],
            CREATE_SCREEN | MOUNT_ARCHIVE => &[A0, A1, A2, A3],
            START_FRAME | IS_PEAK_LOCKED | FE_NEXT_STATE | FE_PREVIOUS_STATE => &[A0, A1, A2],
            _ => panic!("unknown ABI {target:#x}"),
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < 16);
        c.bus.write32(CALL_COUNT, n + 1);
        let counter = COUNTS + counter_index(target) * 4;
        let occurrence = c.bus.read32(counter);
        c.bus.write32(counter, occurrence + 1);

        let record = JOURNAL + n * RECORD_SIZE;
        c.bus.write32(record, target);
        for (i, &register) in consumed(target).iter().enumerate() {
            c.bus.write64(record + 8 + 8 * i as u32, c.g[register][0]);
        }
        // No called interface consumes t0-t3 or f14-f15. Whole consumed GPRs
        // are journalled above, including the virtual methods' widget data.
        let answer = match target {
            STR_HASH => {
                if entry == 0x001a_3258 && occurrence == 0 {
                    // onCreateScreen caches the engine BEFORE hashing.
                    c.bus.write32(STATE + STATE_ENGINE, OTHER_ENGINE);
                } else {
                    // Screen loads must remain after callbacks that can replace it.
                    c.bus.write32(STATE + STATE_SCREEN, OTHER_SCREEN);
                }
                wide(0x5678_1000 + occurrence, seed)
            }
            CREATE_SCREEN => match seed % 4 {
                0 => 0,
                1 | 2 => SCREEN as u64,
                _ => wide(SCREEN, 1),
            },
            FIND_OBJECT => {
                c.bus.write32(FOUND + WIDGET_FLAGS, 0x90ab_0301 ^ seed);
                let found = if entry == 0x001a_3258 {
                    seed % 4 >= 2
                } else {
                    seed % 6 != 0
                };
                if found {
                    wide(FOUND, seed)
                } else {
                    0
                }
            }
            SELECTED_DATA => {
                c.bus.write32(STATE + STATE_SCREEN, SCREEN);
                wide(WIDGET, seed)
            }
            LOOKUP_FRAME => {
                c.bus.write32(STATE + STATE_SCREEN, SCREEN);
                let variant = if entry == 0x001a_33a0 {
                    (seed / 8) % 6
                } else {
                    (seed / 2) % 6
                };
                match variant {
                    0 => 0xffff,
                    1 => 0x1234_5678_0000_ffff,
                    2 => 0,
                    3 => 0x1234_5678,
                    4 => 0x9abc_1234_0000_0007,
                    _ => u64::MAX,
                }
            }
            START_FRAME => {
                c.bus.write32(STATE + STATE_SCREEN, OTHER_SCREEN);
                0
            }
            PATH_EXISTS => {
                // The destructor must load the handle AFTER this call.
                c.bus.write32(MANAGER + MANAGER_ARCHIVE, 0x8765_4321 ^ seed);
                match seed % 3 {
                    0 => 0,
                    1 => 1,
                    _ => 0x1234_5678_0000_0000,
                }
            }
            MOUNT_ARCHIVE => {
                c.bus.write32(c.g[A3][0] as u32, 0x5a00_0000 | seed);
                1
            }
            UNMOUNT_ARCHIVE => {
                c.bus.write32(MANAGER + MANAGER_ARCHIVE, 0);
                1
            }
            GET_BE => wide(CUSTOM, seed),
            GET_INTERFACE => wide(INTERFACE, seed),
            GET_HUMAN_RIDER => {
                // The caller must retain the whole answer across both peak queries.
                0x1234_5678_0000_0000 | (occurrence as u64 + seed as u64 * 8)
            }
            IS_PEAK_LOCKED => {
                let answers = match seed % 5 {
                    0 => [0, 0, 0, 0, 0, 0],
                    1 => [1, 2, 3, 7, 8, 9],
                    2 => [200, 100, 255, 1, 1, 1],
                    3 => [255, 1, 0, 254, 1, 0],
                    _ => [u32::MAX, 0, 0, 128, 127, 0],
                };
                wide(answers[occurrence as usize], seed)
            }
            FE_NEXT_STATE | FE_PREVIOUS_STATE => {
                c.bus.write32(STATE + STATE_ENGINE, OTHER_ENGINE);
                match (seed / 2) % 3 {
                    0 => 0,
                    1 => 0x1234_5678_0000_0000,
                    _ => wide(FOUND, seed),
                }
            }
            CANCEL_FILE => {
                let index = c.g[A1][0] as u32;
                assert!(index < ASYNC_SLOT_COUNT);
                let slot = (c.g[A0][0] as u32) + index * ASYNC_SLOT_SIZE;
                let state = c.bus.read32(slot + ASYNC_STATE);
                c.bus.write32(record + 0x28, state);
                // A deterministic file-slot completion, not a kernel service.
                if (1..=3).contains(&state) {
                    c.bus.write32(slot + ASYNC_STATE, 0);
                }
                0
            }
            BASE_ACTIVATE | PUSH_STATE | EMPTY_INIT_HOOK | EMPTY_HOOK | DELETE => 0,
            _ => unreachable!(),
        };
        let return_pc = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        c.g[V0][0] = answer;
        // Test actual caller-saved clobbers, without overspecifying ignored args.
        for (i, register) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[register][0] = fakes::mix((target as u64) << 24 ^ n as u64 ^ i as u64);
        }
        c.f[12] = 0x3f00_0000 | n;
        c.f[13] = 0xbf00_0000 | n;
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            return_pc
        };
    }

    macro_rules! fakes {
        ($(($name:ident, $prev:ident, $slot:expr, $generated:expr, $target:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, &$prev, $generated);
                    }
                    fake(c, $target);
                }
            )*
            fn install_fakes() {
                $(fakes::hook(addr_of_mut!($slot), $name, &$prev);)*
            }
        };
    }

    fakes!(
        (
            hash,
            PREV_HASH,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_ee::s10::f_00317670__generated,
            STR_HASH
        ),
        (
            create_screen,
            PREV_CREATE,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_ee::s13::f_00397cc0__generated,
            CREATE_SCREEN
        ),
        (
            start_frame,
            PREV_START,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_ee::s13::f_0039c870__generated,
            START_FRAME
        ),
        (
            find_object,
            PREV_FIND,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_ee::s13::f_0039d860__generated,
            FIND_OBJECT
        ),
        (
            selected_data,
            PREV_SELECTED,
            ssx3_ee::s13::OVERRIDE_0039A708,
            ssx3_ee::s13::f_0039a708__generated,
            SELECTED_DATA
        ),
        (
            lookup_frame,
            PREV_LOOKUP,
            ssx3_ee::s13::OVERRIDE_0039C778,
            ssx3_ee::s13::f_0039c778__generated,
            LOOKUP_FRAME
        ),
        (
            base_activate,
            PREV_ACTIVATE,
            ssx3_ee::s13::OVERRIDE_0039E4C0,
            ssx3_ee::s13::f_0039e4c0__generated,
            BASE_ACTIVATE
        ),
        (
            push_state,
            PREV_PUSH,
            ssx3_ee::s13::OVERRIDE_0039F400,
            ssx3_ee::s13::f_0039f400__generated,
            PUSH_STATE
        ),
        (
            empty_init,
            PREV_EMPTY_INIT,
            ssx3_ee::s03::OVERRIDE_001A34A0,
            ssx3_ee::s03::f_001a34a0__generated,
            EMPTY_INIT_HOOK
        ),
        (
            empty,
            PREV_EMPTY,
            ssx3_ee::s03::OVERRIDE_001A34A8,
            ssx3_ee::s03::f_001a34a8__generated,
            EMPTY_HOOK
        ),
        (
            path_exists,
            PREV_EXISTS,
            ssx3_ee::s10::OVERRIDE_00317F38,
            ssx3_ee::s10::f_00317f38__generated,
            PATH_EXISTS
        ),
        (
            mount,
            PREV_MOUNT,
            ssx3_ee::s14::OVERRIDE_003DED50,
            ssx3_ee::s14::f_003ded50__generated,
            MOUNT_ARCHIVE
        ),
        (
            unmount,
            PREV_UNMOUNT,
            ssx3_ee::s14::OVERRIDE_003DEDC0,
            ssx3_ee::s14::f_003dedc0__generated,
            UNMOUNT_ARCHIVE
        ),
        (
            delete,
            PREV_DELETE,
            ssx3_ee::s10::OVERRIDE_00317E50,
            ssx3_ee::s10::f_00317e50__generated,
            DELETE
        ),
        (
            get_be,
            PREV_BE,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_ee::s01::f_0014dc80__generated,
            GET_BE
        ),
        (
            get_interface,
            PREV_INTERFACE,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_ee::s01::f_0014dd58__generated,
            GET_INTERFACE
        ),
        (
            get_human,
            PREV_HUMAN,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_ee::s01::f_00146e98__generated,
            GET_HUMAN_RIDER
        ),
        (
            peak_locked,
            PREV_PEAK,
            ssx3_ee::s01::OVERRIDE_00146008,
            ssx3_ee::s01::f_00146008__generated,
            IS_PEAK_LOCKED
        ),
        (
            cancel,
            PREV_CANCEL,
            ssx3_ee::s03::OVERRIDE_001A38C0,
            ssx3_ee::s03::f_001a38c0__generated,
            CANCEL_FILE
        ),
        (
            next_state,
            PREV_NEXT,
            ssx3_ee::s03::OVERRIDE_001A0830,
            ssx3_ee::s03::f_001a0830__generated,
            FE_NEXT_STATE
        ),
        (
            previous_state,
            PREV_PREVIOUS,
            ssx3_ee::s03::OVERRIDE_001A16C0,
            ssx3_ee::s03::f_001a16c0__generated,
            FE_PREVIOUS_STATE
        ),
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32, cases: u32, calls: u32) -> Rng {
        install_fakes();
        let mut r = fakes::machine(c, seed, 0x6e11_0007_0000_0000 ^ entry as u64, 0);
        difftest::fill(c, &mut r, BASE, 0x4000 / 4);
        for word in (COUNTS..COUNTS + 21 * 4).step_by(4) {
            c.bus.write32(word, 0);
        }
        for word in (JOURNAL..JOURNAL + 16 * RECORD_SIZE).step_by(4) {
            c.bus.write32(word, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(SEED, seed);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if calls != 0 && seed >= cases * 2 {
                (seed / cases + seed % cases) % calls
            } else {
                u32::MAX
            },
        );
        c.bus.write64(RESULT, 0);
        c.bus.write32(STATE + STATE_ENGINE, ENGINE);
        c.bus.write32(STATE + STATE_SCREEN, SCREEN);
        c.bus.write32(ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.bus.write32(CUSTOM + CUSTOM_VTABLE, VTABLE);
        c.bus.write32(OTHER_ENGINE + ENGINE_CUSTOM, CUSTOM);
        c.pc = entry;
        r
    }

    fn result_wrapper(c: &mut Cpu, body: GuestFn) {
        body(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Null/non-null screens and circuit widgets; wide answers, changing engine/screen,
    // ready-bit preservation and call-unwind prefixes.
    #[test]
    fn on_create_screen_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a3258__generated,
            on_create_screen_a,
            64,
            &|c, seed| {
                setup(c, seed, 0x001a_3258, 4, 6);
                c.g[A0][0] = wide(STATE, seed);
            },
        );
    }

    // Missing widget, missing frame, valid/zero frames and wide low-ffff non-sentinels;
    // previous-state forwarding, live screen replacement and early unwinds.
    #[test]
    fn on_activate_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a3308__generated,
            on_activate_a,
            96,
            &|c, seed| {
                setup(c, seed, 0x001a_3308, 12, 8);
                c.g[A0][0] = wide(STATE, seed);
                c.g[A1][0] = wide(FOUND, seed ^ 1);
            },
        );
    }

    fn old_ctor(c: &mut Cpu) {
        result_wrapper(c, ssx3_ee::s03::f_001a3590__generated);
    }

    fn new_ctor(c: &mut Cpu) {
        result_wrapper(c, manager_ctor_a);
    }

    // Archive absent/present (including a high-word-only true result), out-handle writes,
    // whole-width this return and unwinds at either legacy boundary.
    #[test]
    fn manager_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 36, &|c, seed| {
            setup(c, seed, 0x001a_3590, 6, 2);
            c.g[A0][0] = wide(MANAGER, seed);
        });
    }

    // Present/absent archive crossed with deleting/nondeleting flags, including high
    // flag words; reload the archive handle after exists, and stop on any unwind.
    #[test]
    fn manager_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a35e8__generated,
            manager_dtor_a,
            48,
            &|c, seed| {
                setup(c, seed, 0x001a_35e8, 12, 3);
                c.g[A0][0] = wide(MANAGER, seed);
                c.g[A1][0] = wide((seed / 3) % 4, seed);
            },
        );
    }

    // Every field in all five records is surrounded by randomized untouched data;
    // the archive handle and each name's remaining 255 bytes must remain intact.
    #[test]
    fn manager_init_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a3648__generated,
            manager_init_a,
            32,
            &|c, seed| {
                let mut r = setup(c, seed, 0x001a_3648, 1, 0);
                c.bus.write8(EMPTY_NAME, r.next_u32() as u8);
                c.g[A0][0] = wide(MANAGER, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Actions 5/6 use the real slot implementations with positive/negative this
    // deltas, signed widget data, null/wide state answers and a replaced engine.
    // Action 9 covers sentinel and masked frames. Others and null widgets do nothing.
    #[test]
    fn on_widget_action_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a33a0__generated,
            on_widget_action_a,
            192,
            &|c, seed| {
                let mut r = setup(c, seed, 0x001a_33a0, 48, 5);
                let actions = [5, 6, 9, 3, 7, 12, 0x1234_5678_0000_0005, u64::MAX];
                let action = actions[(seed % 8) as usize];
                let delta = if (seed / 8) & 1 == 0 { -28i16 } else { 36 };
                c.bus.write16(VTABLE + CUSTOM_NEXT_SLOT * 8, delta as u16);
                c.bus
                    .write32(VTABLE + CUSTOM_NEXT_SLOT * 8 + 4, FE_NEXT_STATE);
                c.bus
                    .write16(VTABLE + CUSTOM_PREVIOUS_SLOT * 8, (-delta) as u16);
                c.bus
                    .write32(VTABLE + CUSTOM_PREVIOUS_SLOT * 8 + 4, FE_PREVIOUS_STATE);
                c.bus.write32(WIDGET + WIDGET_DATA, r.next_u32());
                c.g[A0][0] = wide(STATE, seed);
                c.g[A1][0] = if (seed / 48) % 2 == 0 {
                    wide(WIDGET, seed ^ 1)
                } else {
                    0
                };
                c.g[A2][0] = action;
            },
        );
    }

    #[test]
    fn empty_init_hook_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a34a0__generated,
            empty_init_hook_a,
            8,
            &|c, seed| {
                setup(c, seed, 0x001a_34a0, 1, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn empty_hook_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a34a8__generated,
            empty_hook_a,
            8,
            &|c, seed| {
                setup(c, seed, 0x001a_34a8, 1, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_flags(c: &mut Cpu) {
        result_wrapper(c, ssx3_ee::s03::f_001a34b8__generated);
    }

    fn new_flags(c: &mut Cpu) {
        result_wrapper(c, get_max_rider_state_flags_a);
    }

    // Both riders, peaks 1 and 2; ties, either rider winning, byte overflow,
    // negative/wide callee answers, whole-width interface/rider forwarding and unwinds.
    #[test]
    fn get_max_rider_state_flags_boundary() {
        fakes::boundary(old_flags, new_flags, 120, &|c, seed| {
            setup(c, seed, 0x001a_34b8, 10, 10);
        });
    }

    // The five slot indices are retained in order, even when a callee clobbers
    // arguments. State values 0..4 model empty, pending, reading, ready and other;
    // each call can terminate the caller by unwinding.
    #[test]
    fn manager_cancel_all_boundary() {
        fakes::boundary(
            ssx3_ee::s03::f_001a3698__generated,
            manager_cancel_all_a,
            60,
            &|c, seed| {
                setup(c, seed, 0x001a_3698, 5, 5);
                for index in 0..ASYNC_SLOT_COUNT {
                    c.bus.write32(
                        MANAGER + index * ASYNC_SLOT_SIZE + ASYNC_STATE,
                        (seed + index) % 5,
                    );
                }
                c.g[A0][0] = wide(MANAGER, seed);
            },
        );
    }

    #[test]
    fn on_widget_created_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s03::f_001a3300__generated,
            on_widget_created_a,
            8,
            &|c, seed| {
                setup(c, seed, 0x001a_3300, 1, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
