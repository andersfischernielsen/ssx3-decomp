//! Camera input queries and front-end cache/file maintenance.
//!
//! Input-map owners replace incoming a3 before their first guest edge. The
//! cache, manager and inbox edges still need their separate continuation
//! proofs; their remaining legacy calls therefore replace only explicit lanes.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::read_input;

const INPUT_BINDING: u32 = 0x18;
const INPUT_MAP_BOOL: u32 = 0x0032_1108;
const FREE_BOLT_SLOT: u32 = 0x0019_d4b8;
const BOLT_BANK_COUNT: u32 = 10;
const BOLT_SLOTS_PER_BANK: u32 = 256;
const BOLT_COUNTS: u32 = 0xb4008;
const BOLT_CACHE_BUFFER: u32 = 0x004a_1968;
const FRONT_END_INTERFACE: u32 = 0x004a_289c;
const INTERFACE_VTABLE: u32 = 0x10d8;
const FRAME_SLOT: u32 = 0x390;
const UNREGISTER_SLOT: u32 = 0x190;
const REGISTER_SLOT: u32 = 0x170;
const GET_FILE_STATE: u32 = 0x001a_39c0;
const SET_FILE_STATE: u32 = 0x001a_39d8;
const LOAD_FILE_SLOT: u32 = 0x001a_3cd8;
const FILE_STATUS: u32 = 0x003d_f980;
const FILE_RELEASE: u32 = 0x003d_f9d8;
const FILE_SLOT_COUNT: u32 = 5;
const FILE_SLOT_BYTES: u32 = 0x11c;
const FILE_DATA: u32 = 0x100;
const FILE_HANDLE: u32 = 0x104;
const FILE_ID: u32 = 0x110;
const FILE_KEEP_UNTIL: u32 = 0x118;
const DATA_HEADER_OFFSET: u32 = 0x14;
const RESOURCE_NAME: u64 = 0x004a_1a18;
const GET_INBOX: u32 = 0x001e_39f8;
const INBOX_READ_MASK: u32 = 0xc8;
const INBOX_COUNT: u32 = 0xcc;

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

macro_rules! bool_query {
    ($core:ident, $adapter:ident, $action:expr) => {
        pub fn $core(c: &mut Cpu, input: u32) -> Result<u64, Unwound> {
            let binding = c.lw(input.wrapping_add(INPUT_BINDING)) as u32;
            input_binding_eval_bool(c, binding, $action)
        }

        fn $adapter(c: &mut Cpu) {
            let (input, ra) = (abi::arg(c, 0), c.g[RA][0]);
            if let Ok(result) = $core(c, input) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

bool_query!(feui_input_is_cam_zoom, is_zoom_adapter, 0x90);
bool_query!(feui_input_is_cam_pan, is_pan_adapter, 0x92);
bool_query!(feui_input_is_cam_rotate, is_rotate_adapter, 0x91);

macro_rules! float_query {
    ($core:ident, $adapter:ident, $action:expr) => {
        pub fn $core(c: &mut Cpu, input: u32) -> Result<FpuF32, Unwound> {
            let binding = c.lw(input.wrapping_add(INPUT_BINDING)) as u32;
            ssx3_game_camera::camera::input_binding_eval_float(c, binding, $action)
        }

        fn $adapter(c: &mut Cpu) {
            let (input, ra) = (abi::arg(c, 0), c.g[RA][0]);
            if let Ok(result) = $core(c, input) {
                abi::set_fret(c, result);
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

float_query!(feui_input_get_cam_zoom, get_zoom_adapter, 0x90);
float_query!(feui_input_get_cam_pan, get_pan_adapter, 0x92);
float_query!(feui_input_get_cam_rotate, get_rotate_adapter, 0x91);

pub fn bolt_file_cache_shutdown(c: &mut Cpu, cache: u64) -> Flow {
    for bank in 0..BOLT_BANK_COUNT {
        for index in 0..BOLT_SLOTS_PER_BANK {
            legacy_call(
                c,
                FREE_BOLT_SLOT,
                &[cache, u64::from(bank), u64::from(index)],
            )?;
        }
        c.sw(field(cache, BOLT_COUNTS + bank * 4), 1);
    }
    let buffer = c.lw(BOLT_CACHE_BUFFER);
    if buffer != 0 {
        ssx3_game_mem::delete::builtin_delete(c, buffer)?;
    }
    c.sw(BOLT_CACHE_BUFFER, 0);
    Ok(())
}

fn shutdown_adapter(c: &mut Cpu) {
    let (cache, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if bolt_file_cache_shutdown(c, cache).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn interface_slot(c: &mut Cpu, interface: u64, slot: u32) -> (u64, u32) {
    let table = c.lw(field(interface, INTERFACE_VTABLE));
    let delta = c.lh(field(table, slot)) as u32;
    let target = c.lw(field(table, slot + 4)) as u32;
    (sx((interface as u32).wrapping_add(delta)), target)
}

fn current_frame(c: &mut Cpu, interface: u64) -> Result<i64, Unwound> {
    let (adjusted, target) = interface_slot(c, interface, FRAME_SLOT);
    // The original also leaves the freshly loaded receiver in a1.
    Ok(legacy_call(c, target, &[adjusted, interface])? as i64)
}

pub fn fe_async_manager_update(c: &mut Cpu, manager: u64) -> Flow {
    for index in 0..FILE_SLOT_COUNT {
        let offset = index * FILE_SLOT_BYTES;
        let id_at = field(manager, offset + FILE_ID);
        let data_at = field(manager, offset + FILE_DATA);
        let keep_at = field(manager, offset + FILE_KEEP_UNTIL);
        let first = legacy_call(c, GET_FILE_STATE, &[manager, u64::from(index)])?;
        let check_expiry =
            first == 0 || legacy_call(c, GET_FILE_STATE, &[manager, u64::from(index)])? == 1;
        let mut interface_for_query = None;
        if check_expiry {
            let interface = c.lw(FRONT_END_INTERFACE);
            let frame = current_frame(c, interface)?;
            if (c.lw(keep_at) as i64) < frame {
                let data = c.lw(data_at);
                let interface = c.lw(FRONT_END_INTERFACE);
                if data != 0 {
                    let id = c.lw(id_at);
                    let (adjusted, target) = interface_slot(c, interface, UNREGISTER_SLOT);
                    legacy_call(c, target, &[adjusted, id, interface])?;
                    // Unregister can replace or clear the data pointer.
                    let data = c.lw(data_at);
                    if data != 0 {
                        ssx3_game_mem::delete::ea_mem_free(c, data)?;
                    }
                    c.sw(data_at, 0);
                    c.sw(keep_at, 0);
                    c.sw(id_at, u64::MAX);
                } else {
                    // No call consumed the original load into a2. Supply that
                    // concrete interface value at the next legacy boundary.
                    interface_for_query = Some(interface);
                }
            }
        }
        let state = match interface_for_query {
            Some(interface) => {
                legacy_call(c, GET_FILE_STATE, &[manager, u64::from(index), interface])?
            }
            None => legacy_call(c, GET_FILE_STATE, &[manager, u64::from(index)])?,
        };
        if state == 1 {
            let interface = c.lw(FRONT_END_INTERFACE);
            let frame = current_frame(c, interface)?;
            if (c.lw(keep_at) as i64) < frame {
                legacy_call(c, LOAD_FILE_SLOT, &[manager, u64::from(index)])?;
            }
        }
        if legacy_call(c, GET_FILE_STATE, &[manager, u64::from(index)])? == 2 {
            let handle_at = field(manager, offset + FILE_HANDLE);
            let handle = c.lw(handle_at);
            if legacy_call(c, FILE_STATUS, &[handle])? == 1 {
                legacy_call(c, SET_FILE_STATE, &[manager, u64::from(index), 3])?;
                let handle = c.lw(handle_at);
                legacy_call(c, FILE_RELEASE, &[handle, 0, 0])?;
                let interface = c.lw(FRONT_END_INTERFACE);
                let data = c.lw(data_at);
                let header = c.lw(field(data, DATA_HEADER_OFFSET));
                let resource = sx((data as u32).wrapping_add(header as u32));
                let (adjusted, target) = interface_slot(c, interface, REGISTER_SLOT);
                let id = legacy_call(
                    c,
                    target,
                    &[
                        adjusted,
                        resource,
                        RESOURCE_NAME,
                        0,
                        0,
                        u64::MAX,
                        data,
                        interface,
                    ],
                )?;
                c.sw(id_at, id);
            }
        }
    }
    Ok(())
}

fn update_adapter(c: &mut Cpu) {
    let (manager, ra) = (abi::arg64(c, 0), c.g[RA][0]);
    if fe_async_manager_update(c, manager).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn message_center_get_unread_count(c: &mut Cpu) -> Result<u32, Unwound> {
    let inbox = legacy_call(c, GET_INBOX, &[])?;
    let count = c.lbu(field(inbox, INBOX_COUNT)) as u32;
    if count == 0 {
        return Ok(0);
    }
    let read = c.lw(field(inbox, INBOX_READ_MASK));
    let mut unread = 0;
    for index in 0..count {
        let bit = sx(1u32.wrapping_shl(index & 31));
        if read & bit == 0 {
            unread += 1;
        }
    }
    Ok(unread)
}

fn unread_adapter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(count) = message_center_get_unread_count(c) {
        abi::set_ret(c, count);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn input_binding_eval_bool(c: &mut Cpu, binding: u32, state: u64) -> Result<u64, Unwound> {
    let (pad, map) = read_input(c, binding, |i| (sx(i.pad), sx(i.map)));
    // Installed inputmap::eval_bool -> eval_float unconditionally calls
    // gcall(VM_INIT, [vm]), killing a3 before any entry-lane read or error.
    legacy_call(c, INPUT_MAP_BOOL, &[map, pad, state, 0])
}

fn binding_bool_adapter(c: &mut Cpu) {
    let (binding, state, ra) = (abi::arg(c, 0), abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(result) = input_binding_eval_bool(c, binding, state) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0018_0240, is_zoom_adapter, "FEUIInput_IsCamZoom"),
    (0x0018_0260, is_pan_adapter, "FEUIInput_IsCamPan"),
    (0x0018_0280, is_rotate_adapter, "FEUIInput_IsCamRotate"),
    (0x0018_02a0, get_zoom_adapter, "FEUIInput_GetCamZoom"),
    (0x0018_02c0, get_pan_adapter, "FEUIInput_GetCamPan"),
    (0x0018_02e0, get_rotate_adapter, "FEUIInput_GetCamRotate"),
    (0x0032_0c48, binding_bool_adapter, "InputBinding_EvalBool"),
];

// Keep these candidates uninstalled until their unowned descendants' incoming
// lanes and complete call continuations have been proved separately.
pub const PENDING_CONTINUATION_PROOFS: &[(u32, GuestFn, &str)] = &[
    (0x0019_cf40, shutdown_adapter, "BoltFile_CacheShutdown"),
    (0x001a_39f0, update_adapter, "FEAsyncManager_Update"),
    (0x001e_3408, unread_adapter, "MessageCenter_GetUnreadCount"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes};
    use fakes::{Map, fall_back, hook, prev_cell};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use ssx3_game_base::input::Input;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x3f220;
    const MAGIC: u32 = 0x6e13_0013;
    const BASE: u32 = DATA + 0x540000;
    const CALLS: u32 = BASE;
    const BYTES: u32 = BASE + 4;
    const UNWIND_AT: u32 = BASE + 8;
    const PRESERVE: u32 = BASE + 12;
    const MUTATE: u32 = BASE + 16;
    const REPEAT: u32 = BASE + 20;
    const RESULT: u32 = BASE + 24;
    const FIRST_RESULT: u32 = BASE + 32;
    const OUTCOME: u32 = BASE + 40;
    const UNWOUND_PC: u32 = BASE + 44;
    const ANSWER: u32 = BASE + 48;
    const FLOAT_ANSWER: u32 = BASE + 56;
    const ACTIVE_SLOT: u32 = BASE + 60;
    const STATUS_ANSWER: u32 = BASE + 64;
    const FRAME_ANSWER: u32 = BASE + 72;
    const FRAME_CALLS: u32 = BASE + 80;
    const MODE: u32 = BASE + 84;
    const BINDING_PAD: u32 = 0;
    const BINDING_MAP: u32 = 4;
    const OBJECT: u32 = BASE + 0x1000;
    const BINDING: u32 = BASE + 0x1800;
    const BINDING_TWO: u32 = BASE + 0x1900;
    const INBOX: u32 = BASE + 0x1c00;
    const CACHE: u32 = (BASE + 0x2000).wrapping_sub(BOLT_COUNTS);
    const MANAGER: u32 = BASE + 0x2200;
    const INTERFACE: u32 = BASE + 0x3000;
    const INTERFACE_TWO: u32 = BASE + 0x4200;
    const TABLE: u32 = BASE + 0x5400;
    const TABLE_TWO: u32 = BASE + 0x5800;
    const DATA_ONE: u32 = BASE + 0x6000;
    const DATA_TWO: u32 = BASE + 0x6200;
    const JOURNAL: u32 = BASE + 0x8000;
    const FIXTURE_END: u32 = DATA + 0x560000;
    const BINDING_BOOL: u32 = 0x0032_0c48;
    const BINDING_FLOAT: u32 = 0x0032_0bf0;
    const INPUT_MAP_FLOAT: u32 = 0x0032_0fa8;
    const DELETE: u32 = 0x0031_7e50;
    const MEM_FREE: u32 = 0x0031_7e98;
    const LOCK: u32 = 0x003e_5700;
    const FREE_INTERNAL: u32 = 0x0031_9b48;
    const UNLOCK: u32 = 0x003e_5760;
    const FILE_STATE: u32 = 0x114;
    // An abstract instance of the documented front-end interface: the
    // frame(), unregister(id), and register(data,name,0,0,-1) slots.
    const FRAME_CALLBACK: u32 = fakes::FAKE + 0x100;
    const UNREGISTER_CALLBACK: u32 = fakes::FAKE + 0x110;
    const REGISTER_CALLBACK: u32 = fakes::FAKE + 0x120;
    const ARGUMENTS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low) | (u64::from([0, 0x8123_4567, u32::MAX][seed as usize % 3]) << 32)
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[u64]) -> u32 {
        let index = c.bus.read32(CALLS);
        let bytes = c.bus.read32(BYTES);
        let at = JOURNAL + bytes;
        let next = at + 8 + arguments.len() as u32 * 8;
        assert!(next <= FIXTURE_END, "journal exceeds this unit's fixture");
        c.bus.write32(CALLS, index + 1);
        c.bus.write32(BYTES, next - JOURNAL);
        c.bus.write32(at, target);
        c.bus.write32(at + 4, arguments.len() as u32);
        for (i, &argument) in arguments.iter().enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
        }
        index
    }

    fn answer(c: &mut Cpu, target: u32, index: u32, result: u64) {
        fakes::fake_call(c, target);
        if c.bus.read32(PRESERVE) == 0 {
            for (i, register) in ARGUMENTS.into_iter().enumerate() {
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

    fn map_input(c: &mut Cpu, target: u32) {
        // The installed owners consume three word-sized inputs, not a3
        // or the incoming float lanes (the non-configured map methods).
        let arguments = [A0, A1, A2].map(|reg| u64::from(c.g[reg][0] as u32));
        let index = record(c, target, &arguments);
        if c.bus.read32(MUTATE) != 0 {
            c.bus.write32(OBJECT + INPUT_BINDING, BINDING_TWO);
            // The binding's words, typed when an input lives there (as the setters do).
            ssx3_game_base::input::with_input(c, BINDING_TWO, |i| {
                i.pad = 0x8000_0042;
                i.map = 0x8123_4560;
            });
        }
        let result = c.bus.read64(ANSWER);
        let float = c.bus.read32(FLOAT_ANSWER);
        answer(c, target, index, result);
        c.f[0] = float;
    }

    macro_rules! gated {
        ($name:ident, $generated:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                ($body)(c);
            }
        };
    }

    gated!(map_bool, ee::s10::f_00321108__generated, |c| {
        map_input(c, INPUT_MAP_BOOL)
    });
    gated!(map_float, ee::s10::f_00320fa8__generated, |c| {
        map_input(c, INPUT_MAP_FLOAT)
    });
    gated!(old_bool_producer, ee::s10::f_00320c48__generated, |c| {
        ee::s10::f_00320c48__generated(c)
    });
    gated!(old_float_producer, ee::s10::f_00320bf0__generated, |c| {
        ee::s10::f_00320bf0__generated(c)
    });

    fn compose_free(c: &mut Cpu, delete: bool) {
        let (block, ra) = (c.g[A0][0], c.g[RA][0]);
        let result = if delete {
            ssx3_game_mem::delete::builtin_delete(c, block)
        } else {
            ssx3_game_mem::delete::ea_mem_free(c, block)
        };
        if result.is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    }

    gated!(delete_owner, ee::s10::f_00317e50__generated, |c| {
        compose_free(c, true)
    });
    gated!(free_owner, ee::s10::f_00317e98__generated, |c| {
        compose_free(c, false)
    });

    fn memory_edge(c: &mut Cpu, target: u32) {
        let argument = c.g[A0][0];
        let index = record(c, target, &[argument]);
        if target == FREE_INTERNAL && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(BOLT_CACHE_BUFFER, DATA_TWO);
        }
        answer(c, target, index, 0);
    }

    gated!(lock, ee::s14::f_003e5700__generated, |c| {
        memory_edge(c, LOCK)
    });
    gated!(free_internal, ee::s10::f_00319b48__generated, |c| {
        memory_edge(c, FREE_INTERNAL)
    });
    gated!(unlock, ee::s14::f_003e5760__generated, |c| {
        memory_edge(c, UNLOCK)
    });

    gated!(
        free_bolt_slot,
        ee::s03::f_0019d4b8__generated,
        |c: &mut Cpu| {
            let arguments = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
            let index = record(c, FREE_BOLT_SLOT, &arguments);
            let bank = arguments[1] as u32;
            let slot = arguments[2] as u32;
            assert!(bank < BOLT_BANK_COUNT && slot < BOLT_SLOTS_PER_BANK);
            // A callback changes the eventual allocation to delete and the count
            // the outer loop must overwrite only after the bank's last callback.
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(
                    BOLT_CACHE_BUFFER,
                    if bank & 1 == 0 { DATA_ONE } else { DATA_TWO },
                );
                let cache = arguments[0] as u32;
                c.bus.write32(
                    cache.wrapping_add(BOLT_COUNTS + bank * 4),
                    0x8000_0000 | slot,
                );
            }
            answer(c, FREE_BOLT_SLOT, index, 0);
        }
    );

    gated!(get_state, ee::s03::f_001a39c0__generated, |c: &mut Cpu| {
        let manager = c.g[A0][0];
        let slot = c.g[A1][0] as u32;
        assert!(slot < FILE_SLOT_COUNT);
        let index = record(c, GET_FILE_STATE, &[manager, u64::from(slot)]);
        c.bus.write32(ACTIVE_SLOT, slot);
        let state = c
            .bus
            .read32((manager as u32).wrapping_add(slot * FILE_SLOT_BYTES + FILE_STATE));
        answer(c, GET_FILE_STATE, index, sx(state));
    });
    gated!(set_state, ee::s03::f_001a39d8__generated, |c: &mut Cpu| {
        let arguments = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
        let index = record(c, SET_FILE_STATE, &arguments);
        let slot = arguments[1] as u32;
        let at = (arguments[0] as u32).wrapping_add(slot * FILE_SLOT_BYTES);
        c.bus.write32(at + FILE_STATE, arguments[2] as u32);
        if c.bus.read32(MUTATE) & 4 != 0 {
            c.bus.write32(at + FILE_HANDLE, 0x7654_0000 | slot);
        }
        answer(c, SET_FILE_STATE, index, 0);
    });
    gated!(load_slot, ee::s03::f_001a3cd8__generated, |c: &mut Cpu| {
        let arguments = [c.g[A0][0], c.g[A1][0]];
        let index = record(c, LOAD_FILE_SLOT, &arguments);
        let slot = arguments[1] as u32;
        let at = (arguments[0] as u32).wrapping_add(slot * FILE_SLOT_BYTES);
        c.bus.write32(at + FILE_STATE, 2);
        c.bus.write32(at + FILE_DATA, DATA_ONE);
        c.bus.write32(at + FILE_HANDLE, 0x1234_0000 | slot);
        answer(c, LOAD_FILE_SLOT, index, 0);
    });
    gated!(
        file_status,
        ee::s14::f_003df980__generated,
        |c: &mut Cpu| {
            let handle = c.g[A0][0];
            let index = record(c, FILE_STATUS, &[handle]);
            let result = c.bus.read64(STATUS_ANSWER);
            answer(c, FILE_STATUS, index, result);
        }
    );
    gated!(
        file_release,
        ee::s14::f_003df9d8__generated,
        |c: &mut Cpu| {
            let arguments = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
            let index = record(c, FILE_RELEASE, &arguments);
            if c.bus.read32(MUTATE) & 8 != 0 {
                let slot = c.bus.read32(ACTIVE_SLOT);
                c.bus
                    .write32(MANAGER + slot * FILE_SLOT_BYTES + FILE_DATA, DATA_TWO);
                c.bus.write32(FRONT_END_INTERFACE, INTERFACE_TWO);
            }
            answer(c, FILE_RELEASE, index, 0);
        }
    );
    gated!(get_inbox, ee::s04::f_001e39f8__generated, |c: &mut Cpu| {
        let index = record(c, GET_INBOX, &[]);
        if c.bus.read32(MUTATE) != 0 {
            let count = c.bus.read8(INBOX + INBOX_COUNT);
            c.bus.write8(INBOX + INBOX_COUNT, count.wrapping_add(1));
            let read = c.bus.read32(INBOX + INBOX_READ_MASK);
            c.bus.write32(INBOX + INBOX_READ_MASK, !read);
        }
        answer(c, GET_INBOX, index, u64::from(INBOX));
    });

    fn virtual_callback(c: &mut Cpu, target: u32) {
        let slot = c.bus.read32(ACTIVE_SLOT);
        let at = MANAGER + slot * FILE_SLOT_BYTES;
        match target {
            FRAME_CALLBACK => {
                let this = c.g[A0][0];
                let index = record(c, target, &[this]);
                let round = c.bus.read32(FRAME_CALLS);
                c.bus.write32(FRAME_CALLS, round + 1);
                if c.bus.read32(MUTATE) & 1 != 0 {
                    c.bus
                        .write32(at + FILE_KEEP_UNTIL, if round & 1 == 0 { 99 } else { 101 });
                    c.bus.write32(FRONT_END_INTERFACE, INTERFACE_TWO);
                }
                let frame = c.bus.read64(FRAME_ANSWER);
                answer(c, target, index, frame);
            }
            UNREGISTER_CALLBACK => {
                let arguments = [c.g[A0][0], c.g[A1][0]];
                let index = record(c, target, &arguments);
                match c.bus.read32(MODE) % 3 {
                    1 => c.bus.write32(at + FILE_DATA, 0),
                    2 => c.bus.write32(at + FILE_DATA, DATA_TWO),
                    _ => {}
                }
                answer(c, target, index, 0);
            }
            REGISTER_CALLBACK => {
                // Six logical parameters, including the fifth/sixth GPRs.
                let arguments = [A0, A1, A2, A3, T0, T1].map(|r| c.g[r][0]);
                let index = record(c, target, &arguments);
                if c.bus.read32(MUTATE) & 16 != 0 {
                    c.bus.write32(at + FILE_ID, 0xdead_beef);
                    c.bus.write32(
                        MANAGER + ((slot + 1) % FILE_SLOT_COUNT) * FILE_SLOT_BYTES + FILE_STATE,
                        2,
                    );
                }
                answer(c, target, index, wide(slot, 0x8000_0100 | slot));
            }
            _ => panic!("unexpected abstract interface target {target:#x}"),
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        for at in [
            CALLS,
            BYTES,
            MUTATE,
            REPEAT,
            OUTCOME,
            UNWOUND_PC,
            FRAME_CALLS,
            MODE,
        ] {
            c.bus.write32(at, 0);
        }
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(PRESERVE, seed / 8 % 2);
        c.bus.write64(RESULT, 0);
        c.bus.write64(FIRST_RESULT, 0);
        c.bus.write64(
            ANSWER,
            [0, 1, 0x8000_0000_0000_0001, u64::MAX][seed as usize % 4],
        );
        c.bus.write32(
            FLOAT_ANSWER,
            [0, 0x8000_0000, 0x3f00_0000, 0xbf80_0000, 1, 0x7f7f_ffff][seed as usize % 6],
        );
        c.bus.write64(STATUS_ANSWER, 1);
        c.bus.write64(FRAME_ANSWER, 100);
        for (i, register) in ARGUMENTS.into_iter().enumerate() {
            c.g[register][0] = wide(seed + i as u32, 0x8123_0000 | seed << 4 | i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3e80_0000 ^ seed.rotate_left(9) ^ i as u32;
        }
        c.hooks.miss = virtual_callback;
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00321108),
            map_bool,
            prev_cell(map_bool),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320FA8),
            map_float,
            prev_cell(map_float),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320C48),
            old_bool_producer,
            prev_cell(old_bool_producer),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320BF0),
            old_float_producer,
            prev_cell(old_float_producer),
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_0019D4B8),
            free_bolt_slot,
            prev_cell(free_bolt_slot),
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001A39C0),
            get_state,
            prev_cell(get_state),
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001A39D8),
            set_state,
            prev_cell(set_state),
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001A3CD8),
            load_slot,
            prev_cell(load_slot),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF980),
            file_status,
            prev_cell(file_status),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF9D8),
            file_release,
            prev_cell(file_release),
        );
        hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E39F8),
            get_inbox,
            prev_cell(get_inbox),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            delete_owner,
            prev_cell(delete_owner),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            free_owner,
            prev_cell(free_owner),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E5700),
            lock,
            prev_cell(lock),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00319B48),
            free_internal,
            prev_cell(free_internal),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E5760),
            unlock,
            prev_cell(unlock),
        );
    }

    fn call_map(_c: &mut Cpu, record: &[u64; 7]) -> Map {
        let target = record[0] as u32;
        if matches!(target, BINDING_BOOL | BINDING_FLOAT | DELETE | MEM_FREE) {
            // These are composed real producers, not faked-away effects.
            return Map::Drop(0);
        }
        let count = match target {
            INPUT_MAP_BOOL | INPUT_MAP_FLOAT | FREE_BOLT_SLOT | SET_FILE_STATE | FILE_RELEASE => 3,
            GET_FILE_STATE | LOAD_FILE_SLOT | UNREGISTER_CALLBACK => 2,
            FILE_STATUS | FRAME_CALLBACK | LOCK | FREE_INTERNAL | UNLOCK => 1,
            GET_INBOX => 0,
            REGISTER_CALLBACK => 4,
            _ => return Map::Keep,
        };
        let mut mapped = *record;
        for i in count..4 {
            mapped[1 + i] = 0;
        }
        if matches!(target, INPUT_MAP_BOOL | INPUT_MAP_FLOAT) {
            for argument in &mut mapped[1..4] {
                *argument = u64::from(*argument as u32);
            }
        }
        Map::As(mapped)
    }

    fn finish(c: &mut Cpu, ra: u64, float: bool, value: bool) {
        if c.pc == ra as u32 {
            c.bus.write32(OUTCOME, 1);
            if float {
                c.bus.write32(RESULT, c.f[0]);
            } else if value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWOUND_PC, c.pc);
        }
    }

    fn run_query(c: &mut Cpu, implementation: GuestFn, entry: u32, float: bool) {
        let (object, state, ra) = (c.g[A0][0], c.g[A1][0], c.g[RA][0]);
        implementation(c);
        if c.pc == ra as u32 && c.bus.read32(REPEAT) != 0 {
            c.bus.write64(
                FIRST_RESULT,
                if float { u64::from(c.f[0]) } else { c.g[V0][0] },
            );
            c.g[A0][0] = object;
            c.g[A1][0] = state;
            c.g[RA][0] = ra;
            c.pc = entry;
            implementation(c);
        }
        finish(c, ra, float, true);
    }

    macro_rules! query_test {
        ($test:ident, $old:ident, $new:ident, $entry:expr, $generated:path, $adapter:ident, $float:expr) => {
            fn $old(c: &mut Cpu) {
                run_query(c, $generated, $entry, $float);
            }
            fn $new(c: &mut Cpu) {
                run_query(c, $adapter, $entry, $float);
            }
            #[test]
            fn $test() {
                // Binding aliases input; distinct binding; live replacement on a
                // second call; preserving/clobbering callbacks; first/second-call
                // unwind; full result bits, including signed zero for floats.
                fakes::boundary_mapped(
                    $old,
                    $new,
                    96,
                    &|c, seed| {
                        setup(c, seed, $entry);
                        let binding = if seed % 3 == 0 { OBJECT } else { BINDING };
                        c.bus.write32(OBJECT + INPUT_BINDING, binding);
                        c.bus.write32(binding + BINDING_PAD, 0x8000_0040 | seed);
                        c.bus.write32(binding + BINDING_MAP, 0x8123_4500 | seed);
                        c.g[A0][0] = wide(seed, OBJECT);
                        c.bus.write32(REPEAT, u32::from(seed >= 24));
                        c.bus.write32(MUTATE, u32::from(seed >= 24));
                        if seed >= 48 {
                            c.bus.write32(UNWIND_AT, seed % 2);
                        }
                    },
                    call_map,
                    &[],
                );
            }
        };
    }

    query_test!(
        feui_input_is_cam_zoom_boundary,
        old_is_zoom,
        new_is_zoom,
        0x0018_0240,
        ee::s02::f_00180240__generated,
        is_zoom_adapter,
        false
    );
    query_test!(
        feui_input_is_cam_pan_boundary,
        old_is_pan,
        new_is_pan,
        0x0018_0260,
        ee::s02::f_00180260__generated,
        is_pan_adapter,
        false
    );
    query_test!(
        feui_input_is_cam_rotate_boundary,
        old_is_rotate,
        new_is_rotate,
        0x0018_0280,
        ee::s02::f_00180280__generated,
        is_rotate_adapter,
        false
    );
    query_test!(
        feui_input_get_cam_zoom_boundary,
        old_get_zoom,
        new_get_zoom,
        0x0018_02a0,
        ee::s02::f_001802a0__generated,
        get_zoom_adapter,
        true
    );
    query_test!(
        feui_input_get_cam_pan_boundary,
        old_get_pan,
        new_get_pan,
        0x0018_02c0,
        ee::s02::f_001802c0__generated,
        get_pan_adapter,
        true
    );
    query_test!(
        feui_input_get_cam_rotate_boundary,
        old_get_rotate,
        new_get_rotate,
        0x0018_02e0,
        ee::s02::f_001802e0__generated,
        get_rotate_adapter,
        true
    );

    fn run_void(c: &mut Cpu, implementation: GuestFn) {
        let ra = c.g[RA][0];
        implementation(c);
        finish(c, ra, false, false);
    }

    fn old_shutdown(c: &mut Cpu) {
        run_void(c, ee::s03::f_0019cf40__generated);
    }
    fn new_shutdown(c: &mut Cpu) {
        run_void(c, shutdown_adapter);
    }

    #[test]
    fn bolt_file_cache_shutdown_boundary() {
        // Every one of the ten banks and 256 indices; null/non-null allocation;
        // callback mutations of counts/global; unwind early, at a bank end,
        // at the last slot, or within the composed native delete owner.
        fakes::boundary_mapped(
            old_shutdown,
            new_shutdown,
            20,
            &|c, seed| {
                setup(c, seed, 0x0019_cf40);
                c.g[A0][0] = wide(seed, CACHE);
                c.bus
                    .write32(BOLT_CACHE_BUFFER, if seed % 2 == 0 { 0 } else { DATA_ONE });
                c.bus.write32(MUTATE, u32::from(seed % 4 >= 2));
                for bank in 0..BOLT_BANK_COUNT {
                    c.bus.write32(
                        CACHE.wrapping_add(BOLT_COUNTS + bank * 4),
                        0x8000_0100 | bank,
                    );
                }
                if seed >= 8 {
                    c.bus.write32(
                        UNWIND_AT,
                        [0, 255, 256, 2559, 2560, 2561, 2562, u32::MAX][(seed - 8) as usize % 8],
                    );
                }
            },
            call_map,
            &[],
        );
    }

    fn old_update(c: &mut Cpu) {
        run_void(c, ee::s03::f_001a39f0__generated);
    }
    fn new_update(c: &mut Cpu) {
        run_void(c, update_adapter);
    }

    fn set_interface(c: &mut Cpu, interface: u32, table: u32, delta: i16) {
        c.bus.write32(interface + INTERFACE_VTABLE, table);
        for (slot, target) in [
            (FRAME_SLOT, FRAME_CALLBACK),
            (UNREGISTER_SLOT, UNREGISTER_CALLBACK),
            (REGISTER_SLOT, REGISTER_CALLBACK),
        ] {
            c.bus.write16(table + slot, delta as u16);
            c.bus.write32(table + slot + 4, target);
        }
    }

    #[test]
    fn fe_async_manager_update_boundary() {
        // Free/wanted/loading/loaded/invalid states; signed frame expiry,
        // equality and non-expiry; absent/present/replaced/cleared data;
        // wanted->loading->loaded in one update; pending/done/wide status;
        // mutations at frame/unregister/state/release/register callbacks;
        // call-index unwinds across the first 64 external edges.
        fakes::boundary_mapped(
            old_update,
            new_update,
            256,
            &|c, seed| {
                setup(c, seed, 0x001a_39f0);
                c.g[A0][0] = wide(seed, MANAGER);
                c.bus.write32(FRONT_END_INTERFACE, INTERFACE);
                set_interface(c, INTERFACE, TABLE, 16);
                set_interface(c, INTERFACE_TWO, TABLE_TWO, -16);
                c.bus.write32(DATA_ONE + DATA_HEADER_OFFSET, 0x24);
                c.bus.write32(DATA_TWO + DATA_HEADER_OFFSET, 0xffff_fff0);
                c.bus.write32(MUTATE, (seed / 8) & 31);
                c.bus.write32(MODE, seed / 5);
                c.bus.write64(
                    STATUS_ANSWER,
                    [0, 1, 2, 0x8000_0000_0000_0001][seed as usize / 5 % 4],
                );
                c.bus.write64(
                    FRAME_ANSWER,
                    [100, 0, u64::MAX, 0x8000_0000_0000_0000][seed as usize / 20 % 4],
                );
                for slot in 0..FILE_SLOT_COUNT {
                    let at = MANAGER + slot * FILE_SLOT_BYTES;
                    c.bus.write32(at + FILE_STATE, (seed + slot) % 5);
                    c.bus.write32(
                        at + FILE_DATA,
                        if (seed + slot) % 3 == 0 { 0 } else { DATA_ONE },
                    );
                    c.bus.write32(at + FILE_HANDLE, 0x8000_0200 | slot);
                    c.bus.write32(at + FILE_ID, 0x8000_0300 | slot);
                    c.bus.write32(
                        at + FILE_KEEP_UNTIL,
                        [99, 100, 101, 0xffff_ffff][(seed + slot) as usize % 4],
                    );
                }
                if seed >= 64 {
                    c.bus.write32(UNWIND_AT, (seed - 64) % 64);
                }
            },
            call_map,
            &[],
        );
    }

    fn old_unread(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ee::s04::f_001e3408__generated(c);
        finish(c, ra, false, true);
    }
    fn new_unread(c: &mut Cpu) {
        let ra = c.g[RA][0];
        unread_adapter(c);
        finish(c, ra, false, true);
    }

    #[test]
    fn message_center_get_unread_count_boundary() {
        // Empty/all-read/all-unread/mixed masks; bit 31 and the original
        // modulo-32 shifts for counts above 32 up to 255; getter mutation;
        // preserved/clobbered incoming lanes and getter unwind.
        fakes::boundary_mapped(
            old_unread,
            new_unread,
            128,
            &|c, seed| {
                setup(c, seed, 0x001e_3408);
                let counts = [0, 1, 2, 31, 32, 33, 63, 64, 127, 128, 254, 255];
                c.bus
                    .write8(INBOX + INBOX_COUNT, counts[seed as usize % counts.len()]);
                c.bus.write32(
                    INBOX + INBOX_READ_MASK,
                    [0, u32::MAX, 0x8000_0000, 0x7fff_ffff, 0xa5a5_5a5a][seed as usize / 3 % 5],
                );
                c.bus.write32(MUTATE, seed / 24 % 2);
                if seed >= 96 {
                    c.bus.write32(UNWIND_AT, 0);
                }
            },
            call_map,
            &[],
        );
    }

    fn old_binding(c: &mut Cpu) {
        run_query(c, ee::s10::f_00320c48__generated, BINDING_BOOL, false);
    }
    fn new_binding(c: &mut Cpu) {
        run_query(c, binding_bool_adapter, BINDING_BOOL, false);
    }

    #[test]
    fn input_binding_eval_bool_boundary() {
        // Null/high-bit pad/map words; wide states/results; first/second
        // map-call unwind; repeated evaluation after a live binding edit.
        fakes::boundary_mapped(
            old_binding,
            new_binding,
            96,
            &|c, seed| {
                setup(c, seed, BINDING_BOOL);
                c.g[A0][0] = wide(seed, BINDING_TWO);
                c.g[A1][0] = wide(
                    seed / 3,
                    [0, 0x90, 0x8000_0091, u32::MAX][seed as usize % 4],
                );
                c.bus.write32(
                    BINDING_TWO + BINDING_PAD,
                    [0, 0x8000_0000, 0x7654_3210][seed as usize % 3],
                );
                c.bus.write32(
                    BINDING_TWO + BINDING_MAP,
                    [0x8000_0000, 0, 0x8123_4560][seed as usize % 3],
                );
                if seed % 2 == 1 {
                    // A live typed input holds the words; the guest words are stale.
                    c.object::<Input>(BINDING_TWO);
                    c.bus.write32(BINDING_TWO + BINDING_PAD, 0x1357_9bdf);
                    c.bus.write32(BINDING_TWO + BINDING_MAP, 0x2468_ace0);
                }
                c.bus.write32(REPEAT, u32::from(seed >= 24));
                c.bus.write32(MUTATE, u32::from(seed >= 24));
                if seed >= 48 {
                    c.bus.write32(UNWIND_AT, seed % 2);
                }
            },
            call_map,
            &[],
        );
    }
}
