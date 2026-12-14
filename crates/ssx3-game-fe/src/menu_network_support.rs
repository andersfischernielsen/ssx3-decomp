//! BE phase changes and held prototypes for the front end's online-session continuations.
//!
//! Only the phase transition is installed. The other cores' passing boundaries omit unresolved
//! downstream argument lanes, so those cores remain prototypes with test-only adapters.

use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const BE_LIBRARY_GP: i32 = -0x1ef8;
const BE_PHASE_GP: i32 = -0x1efc;
const GAME_COMM_GP: i32 = -0x204;
const LOBBY_GP: i32 = -0xc8;
const COMM_SYSTEM_GP: i32 = -0x238;
const APP_GP: i32 = -0x848;
const BUDDY_GP: i32 = 0x238;
const SETUP_GP: i32 = 0x2dc;
const PRESENCE_GP: i32 = -0x172c;
const SERVER_ADDRESS_GP: i32 = -0xd8;
const CHALLENGE_TIME_GP: i32 = 0x2064;
const BE_STATES: u32 = 0x0053_08a8;
const SELECTED_SETUP: u32 = 0x0053_4b34;
const SELECTED_CHARACTER: u32 = 0x0053_4e58;
const STATE: u32 = 0;
const STATE_VTABLE: u32 = 4;
const STATE_EXIT: u32 = 0x18;
const STATE_ENTER: u32 = 0x20;
const CHANNEL_VTABLE: u32 = 8;
const CHANNEL_DISCONNECT: u32 = 0x10;
const DESTRUCTOR: u32 = 8;
const COMM_STATE: u32 = 0x20;
const COMM_ERROR: u32 = 0x28;
const CONNECT_TIMER: u32 = 4;
const SETUP_CHANNEL: u32 = 4;
const SETUP_PEER: u32 = 8;
const SETUP_CHALLENGER: u32 = 0xc;
const SETUP_TIMER: u32 = 0x10;
const APP_DT: u32 = 0x14;
const APP_BE: u32 = 0x78;
const INTERFACE_VTABLE: u32 = 0xc;
const LOBBY_ADDRESS: u32 = 4;
const LOBBY_SORT_PENDING: u32 = 0xc;
const LOBBY_DISCONNECT_PENDING: u32 = 0x10;
const LOBBY_LOOKUP_PENDING: u32 = 0x44;
const LOBBY_API: u32 = 0x54;
const LOBBY_LOOKUP: u32 = 0x58;
const LOBBY_USERS: u32 = 0x5c;
const LOBBY_ROOMS: u32 = 0x60;
const LOBBY_PERSONA: u32 = 0x8c;
const LOBBY_PEER_NAME: u32 = 0x98;
const LOBBY_TIMER: u32 = 0xe0;
const LOBBY_TIMER2: u32 = 0xe4;
const LOBBY_MESSAGES: u32 = 0xf0;
const BUDDY_ERROR: u32 = 0xd0;
const LOOKUP_ADDRESS: u32 = 4;
const LOOKUP_POLL: u32 = 8;
const LOOKUP_FREE: u32 = 0xc;
const NODE_NEXT: u32 = 0;
const NODE_PREVIOUS: u32 = 4;
const NODE_MESSAGE: u32 = 8;
const MESSAGE_VTABLE: u32 = 4;
const MESSAGE_PAYLOAD: u32 = 8;
const MESSAGE_TEXT: u32 = 0xc;
const MESSAGE_TABLE: u32 = 0x0048_12b0;
const ERROR_TABLE: u32 = 0x0048_1290;
const USER_TABLE: u32 = 0x0048_1270;
const TEXT_TABLE: u32 = 0x0048_11b0;
const MESSAGE_TAG: u32 = 0x0048_0488;
const NODE_TAG: u32 = 0x0048_04a8;
const MODULE_TAG: u32 = 0x0048_0ef0;
const RESET_LIBRARY: u32 = 0x0014_9a88;
const RESET_BAGT: u32 = 0x0014_fc40;
const ALLOCATE: u32 = 0x0031_7d70;
const DELETE: u32 = 0x0031_7e50;
const GAME_COMM_DTOR: u32 = 0x0025_6ee0;
const GAME_COMM_DESTROY: u32 = 0x0025_6c50;
const GAME_COMM_CREATE: u32 = 0x0025_6bf8;
const LOBBY_DISCONNECT: u32 = 0x0025_b800;
const LOBBY_DTOR: u32 = 0x0025_9628;
const LOBBY_CREATE_PEERS: u32 = 0x0025_a650;
const API_UPDATE: u32 = 0x003e_95c8;
const API_EVENT: u32 = 0x003e_8fb8;
const API_CONNECT: u32 = 0x003e_8260;
const API_RECORD: u32 = 0x003e_8a70;
const API_CALLBACK: u32 = 0x0026_8ba8;
const STRING_CTOR: u32 = 0x0031_82d8;
const BUDDY_CREATE: u32 = 0x0026_0f80;
const BUDDY_CONNECTED: u32 = 0x0026_1460;
const BUDDY_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_HAS_CHALLENGER: u32 = 0x0026_3128;
const BUDDY_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const BUDDY_UPDATE: u32 = 0x0026_1490;
const BUDDY_PRESENCE: u32 = 0x0026_2768;
const CANCEL_CHALLENGE: u32 = 0x0025_f628;
const CANCEL_QUICK_PLAY: u32 = 0x0025_eed8;
const GET_GAME_SETUP: u32 = 0x0025_91d0;
const ABORT_GAME_SETUP: u32 = 0x0026_3ba8;
const HAS_CHANNEL: u32 = 0x0025_5d38;
const CLOSE_CHANNEL: u32 = 0x0025_5cc8;
const CHANNEL_CONNECTED: u32 = 0x0025_5d50;
const CHANNEL_STATUS: u32 = 0x0025_5e40;
const SORT_LIST: u32 = 0x003e_e620;
const LOBBY_EVENT: u32 = 0x0017_d260;
const DISCONNECT_ALL: u32 = 0x0026_36f0;
const BE_INTERFACE: u32 = 0x0014_dd58;
const CREATE_SETUP: u32 = 0x0026_4030;
const SEND_HELLO: u32 = 0x0026_4cb8;
const UPDATE_SETUP: u32 = 0x0026_42b8;
const DESTROY_SETUP: u32 = 0x0026_4098;
const SET_CHARACTER: u32 = 0x0014_7338;
const BACKUP_SETUP: u32 = 0x0014_ebf8;
const LOAD_SCREEN_CTOR: u32 = 0x0023_2720;
const SET_NEXT_STATE: u32 = 0x0031_6ef8;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

fn singleton(c: &mut Cpu, offset: i32) -> u64 {
    c.lw(global(c, offset))
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for index in 0..arguments.len().max(4) {
        c.g[A0 + index][0] = arguments.get(index).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn virtual_target(c: &mut Cpu, object: u64, vtable: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(field(object, vtable)) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Held prototype: the reset-library boundary still omits unresolved `a3`.
pub fn be_reset_player_profile(c: &mut Cpu, profile: i8) -> Flow {
    let profile = profile as i64 as u64;
    let library = singleton(c, BE_LIBRARY_GP);
    if library != 0 {
        call(c, RESET_LIBRARY, &[library, profile])?;
    }
    call(c, RESET_BAGT, &[profile])?;
    Ok(())
}

pub fn be_library_set_phase(c: &mut Cpu, phase: u64) -> Flow {
    let previous = singleton(c, BE_PHASE_GP);
    if previous != phase {
        let object = c.lw(BE_STATES.wrapping_add((previous as u32).wrapping_mul(4)));
        let (this, target) = virtual_target(c, object, STATE_VTABLE, STATE_EXIT);
        call(c, target, &[this])?;
        c.sw(global(c, BE_PHASE_GP), phase);
        let object = c.lw(BE_STATES.wrapping_add((phase as u32).wrapping_mul(4)));
        let (this, target) = virtual_target(c, object, STATE_VTABLE, STATE_ENTER);
        call(c, target, &[this])?;
    }
    Ok(())
}

/// Held prototype: the concrete channel destructor's `a2`/`a3` contract remains unresolved.
pub fn c_comm_system_close_channel(c: &mut Cpu, system: u64, channel: u32) -> Flow {
    let slot = field(system, channel.wrapping_mul(4));
    let object = c.lw(slot);
    if c.lw(object as u32) != 0 {
        let (this, target) = virtual_target(c, object, CHANNEL_VTABLE, CHANNEL_DISCONNECT);
        call(c, target, &[this])?;
    }
    let object = c.lw(slot);
    if object != 0 {
        let (this, target) = virtual_target(c, object, CHANNEL_VTABLE, DESTRUCTOR);
        call(c, target, &[this, 3])?;
    }
    c.sw(slot, 0);
    Ok(())
}

/// Held prototype: the communication destructor's `a2`/`a3` contract remains unresolved.
pub fn c_game_comm_destroy(c: &mut Cpu) -> Flow {
    let communication = singleton(c, GAME_COMM_GP);
    if communication != 0 {
        call(c, GAME_COMM_DTOR, &[communication, 3])?;
        c.sw(global(c, GAME_COMM_GP), 0);
    }
    Ok(())
}

fn allocate(c: &mut Cpu, bytes: u64, tag: u32, flags: u64) -> Result<u64, Unwound> {
    call(c, ALLOCATE, &[bytes, sx(tag), flags, 0])
}

fn insert_message(c: &mut Cpu, head: u64, message: u64) -> Flow {
    let node = allocate(c, 12, NODE_TAG, 0x2000_0000)?;
    if (node as u32).wrapping_add(NODE_MESSAGE) != 0 {
        c.sw(field(node, NODE_MESSAGE), message);
    }
    c.sw(field(node, NODE_NEXT), head);
    let previous = c.lw(field(head, NODE_PREVIOUS));
    c.sw(field(node, NODE_PREVIOUS), previous);
    let previous = c.lw(field(head, NODE_PREVIOUS));
    c.sw(field(previous, NODE_NEXT), node);
    c.sw(field(head, NODE_PREVIOUS), node);
    Ok(())
}

fn post_message(c: &mut Cpu, lobby: u64, code: u64) -> Flow {
    let message = allocate(c, 8, MESSAGE_TAG, 0x2000_0000)?;
    let head = c.lw(field(lobby, LOBBY_MESSAGES));
    c.sw(message as u32, code);
    c.sw(field(message, MESSAGE_VTABLE), MESSAGE_TABLE as u64);
    insert_message(c, head, message)
}

fn post_error(c: &mut Cpu, lobby: u64, code: u64) -> Flow {
    let message = allocate(c, 12, MESSAGE_TAG, 0x2000_0000)?;
    let head = c.lw(field(lobby, LOBBY_MESSAGES));
    c.sw(field(message, MESSAGE_PAYLOAD), code);
    c.sw(message as u32, 0x102);
    c.sw(field(message, MESSAGE_VTABLE), ERROR_TABLE as u64);
    insert_message(c, head, message)
}

fn release_lookup(c: &mut Cpu, lobby: u64) -> Flow {
    let lookup = c.lw(field(lobby, LOBBY_LOOKUP));
    if lookup != 0 {
        let target = c.lw(field(lookup, LOOKUP_FREE)) as u32;
        call(c, target, &[lookup])?;
        c.sw(field(lobby, LOBBY_LOOKUP), 0);
    }
    Ok(())
}

fn ready_buddy(c: &mut Cpu) -> Flow {
    if singleton(c, BUDDY_GP) == 0 {
        call(c, BUDDY_CREATE, &[])?;
    }
    let buddy = singleton(c, BUDDY_GP);
    if call(c, BUDDY_CONNECTED, &[buddy])? == 0 {
        let buddy = singleton(c, BUDDY_GP);
        call(c, BUDDY_RECONNECT, &[buddy])?;
    }
    if singleton(c, BUDDY_GP) == 0 {
        let lobby = singleton(c, LOBBY_GP);
        call(c, LOBBY_DISCONNECT, &[lobby])?;
    }
    Ok(())
}

fn expired(c: &mut Cpu, object: u64, timer: u32) -> bool {
    FpuF32(c.bus.read32(field(object, timer))).lt(FpuF32::ZERO)
}

fn update_challenge_clock(c: &mut Cpu, lobby: u64) -> bool {
    let displayed = FpuF32(c.bus.read32(global(c, CHALLENGE_TIME_GP)));
    let remaining = FpuF32(c.bus.read32(field(lobby, LOBBY_TIMER)));
    if remaining.lt(displayed - FpuF32::ONE) {
        c.bus.write32(global(c, CHALLENGE_TIME_GP), remaining.0);
    }
    remaining.lt(FpuF32::ZERO)
}

fn update_lobby_state(c: &mut Cpu, lobby: u64, event: u64) -> Flow {
    if c.lw(field(lobby, LOBBY_DISCONNECT_PENDING)) != 0 {
        c.sw(field(lobby, LOBBY_DISCONNECT_PENDING), 0);
        call(c, LOBBY_DISCONNECT, &[lobby])?;
        return post_message(c, lobby, 0x115);
    }
    match c.lw(field(lobby, STATE)) {
        2 => {
            let lookup = c.lw(field(lobby, LOBBY_LOOKUP));
            let target = c.lw(field(lookup, LOOKUP_POLL)) as u32;
            let answer = call(c, target, &[lookup])?;
            if (answer as i64) > 0 {
                let lookup = c.lw(field(lobby, LOBBY_LOOKUP));
                let address = c.lw(field(lookup, LOOKUP_ADDRESS));
                let api = c.lw(field(lobby, LOBBY_API));
                c.sw(field(lobby, LOBBY_ADDRESS), address);
                c.sw(global(c, SERVER_ADDRESS_GP), address);
                c.sw(field(lobby, STATE), 3);
                c.bus.write32(field(lobby, LOBBY_TIMER), 30.0f32.to_bits());
                call(
                    c,
                    API_CONNECT,
                    &[api, address, 0x2af8, sx(API_CALLBACK), lobby],
                )?;
            } else if (answer as i64) < 0 {
                call(c, LOBBY_DISCONNECT, &[lobby])?;
                post_error(c, lobby, 0x646e_7366)?;
            }
            if answer != 0 {
                release_lookup(c, lobby)?;
            }
        }
        3 => {
            if event == 0x400 {
                let api = c.lw(field(lobby, LOBBY_API));
                let text = call(c, API_RECORD, &[api, 0x646f_776e])?;
                let message = allocate(c, 16, MESSAGE_TAG, 0x2000_0000)?;
                c.sw(message as u32, 0x102);
                c.sw(field(message, MESSAGE_VTABLE), TEXT_TABLE as u64);
                c.sw(field(message, MESSAGE_PAYLOAD), 0x646f_776e);
                call(c, STRING_CTOR, &[sx(field(message, MESSAGE_TEXT)), text])?;
                let head = c.lw(field(lobby, LOBBY_MESSAGES));
                insert_message(c, head, message)?;
                call(c, LOBBY_DISCONNECT, &[lobby])?;
            } else if expired(c, lobby, LOBBY_TIMER) {
                call(c, LOBBY_DISCONNECT, &[lobby])?;
                post_error(c, lobby, 0x7469_6d65)?;
                release_lookup(c, lobby)?;
            }
        }
        0x1a => {
            let buddy = singleton(c, BUDDY_GP);
            if c.lw(field(buddy, BUDDY_ERROR)) != 0 {
                call(c, BUDDY_DISCONNECT, &[buddy])?;
                let message = allocate(c, 12, MESSAGE_TAG, 0x2000_0000)?;
                let buddy = singleton(c, BUDDY_GP);
                let head = c.lw(field(lobby, LOBBY_MESSAGES));
                let error = c.lw(field(buddy, BUDDY_ERROR));
                c.sw(field(message, MESSAGE_VTABLE), USER_TABLE as u64);
                c.sw(field(message, MESSAGE_PAYLOAD), error);
                c.sw(message as u32, 0x103);
                insert_message(c, head, message)?;
            } else if call(c, BUDDY_CONNECTED, &[buddy])? != 0 {
                c.sw(field(lobby, STATE), 1);
                post_message(c, lobby, 0xda)?;
            }
        }
        0x16 | 0x19 => {}
        0x17 => {
            if update_challenge_clock(c, lobby) {
                ready_buddy(c)?;
                let buddy = singleton(c, BUDDY_GP);
                let name = c.lw(field(lobby, LOBBY_PEER_NAME));
                if call(c, BUDDY_HAS_CHALLENGER, &[buddy, name])? != 0 {
                    ready_buddy(c)?;
                    let buddy = singleton(c, BUDDY_GP);
                    let name = c.lw(field(lobby, LOBBY_PEER_NAME));
                    call(c, BUDDY_REMOVE_CHALLENGER, &[buddy, name])?;
                }
                post_message(c, lobby, 0x112)?;
                c.sw(field(lobby, STATE), 1);
            }
        }
        0x18 => {
            if update_challenge_clock(c, lobby) {
                post_message(c, lobby, 0x112)?;
                call(c, CANCEL_CHALLENGE, &[lobby, 0, 1])?;
            }
        }
        0x14 => {
            if expired(c, lobby, LOBBY_TIMER) {
                post_message(c, lobby, 0xe6)?;
                call(c, CANCEL_QUICK_PLAY, &[lobby])?;
            }
        }
        state => {
            if (state != 1 || c.lw(field(lobby, LOBBY_LOOKUP_PENDING)) != 0)
                && expired(c, lobby, LOBBY_TIMER)
            {
                call(c, LOBBY_DISCONNECT, &[lobby])?;
                post_error(c, lobby, 0x7469_6d65)?;
                c.sw(field(lobby, LOBBY_LOOKUP_PENDING), 0);
                release_lookup(c, lobby)?;
            }
        }
    }
    Ok(())
}

fn drain_messages(c: &mut Cpu, lobby: u64) -> Flow {
    loop {
        let head = c.lw(field(lobby, LOBBY_MESSAGES));
        if c.lw(head as u32) == head {
            return Ok(());
        }
        let first = c.lw(head as u32);
        let message = c.lw(field(first, NODE_MESSAGE));
        let head = c.lw(field(lobby, LOBBY_MESSAGES));
        let first = c.lw(head as u32);
        let next = c.lw(field(first, NODE_NEXT));
        let previous = c.lw(field(first, NODE_PREVIOUS));
        c.sw(field(previous, NODE_NEXT), next);
        c.sw(field(next, NODE_PREVIOUS), previous);
        call(c, DELETE, &[first])?;
        call(c, LOBBY_EVENT, &[lobby, message])?;
        if message != 0 {
            let (this, target) = virtual_target(c, message, MESSAGE_VTABLE, DESTRUCTOR);
            call(c, target, &[this, 3])?;
        }
    }
}

/// Held prototype: several downstream call and virtual-destructor lanes remain unresolved.
pub fn lobby_man_update(c: &mut Cpu, lobby: u64) -> Flow {
    let api = c.lw(field(lobby, LOBBY_API));
    if api != 0 {
        call(c, API_UPDATE, &[api])?;
        let api = c.lw(field(lobby, LOBBY_API));
        let event = call(c, API_EVENT, &[api])?;
        call(c, LOBBY_CREATE_PEERS, &[lobby])?;
        update_lobby_state(c, lobby, event)?;
        if c.lw(field(lobby, STATE)) != 0x19 {
            let setup = call(c, GET_GAME_SETUP, &[])?;
            if c.lw(setup as u32) != 0 {
                let setup = call(c, GET_GAME_SETUP, &[])?;
                call(c, ABORT_GAME_SETUP, &[setup, 0])?;
            } else {
                let communication = singleton(c, COMM_SYSTEM_GP);
                if call(c, HAS_CHANNEL, &[communication, 0])? != 0 {
                    let communication = singleton(c, COMM_SYSTEM_GP);
                    call(c, CLOSE_CHANNEL, &[communication, 0])?;
                }
            }
        }
        if c.lw(field(lobby, LOBBY_SORT_PENDING)) != 0 {
            let users = c.lw(field(lobby, LOBBY_USERS));
            call(c, SORT_LIST, &[users])?;
            let rooms = c.lw(field(lobby, LOBBY_ROOMS));
            call(c, SORT_LIST, &[rooms])?;
        }
        let app = singleton(c, APP_GP);
        let timer = FpuF32(c.bus.read32(field(lobby, LOBBY_TIMER)));
        let dt = FpuF32(c.bus.read32(field(app, APP_DT)));
        let timer2 = FpuF32(c.bus.read32(field(lobby, LOBBY_TIMER2)));
        c.bus.write32(field(lobby, LOBBY_TIMER), (timer - dt).0);
        let dt = FpuF32(c.bus.read32(field(app, APP_DT)));
        c.bus.write32(field(lobby, LOBBY_TIMER2), (timer2 - dt).0);
    }
    let buddy = singleton(c, BUDDY_GP);
    call(c, BUDDY_UPDATE, &[buddy])?;
    drain_messages(c, lobby)
}

/// Held prototype: disconnect, lobby destruction and communication cleanup have unresolved lanes.
pub fn lobby_man_destroy(c: &mut Cpu) -> Flow {
    let lobby = singleton(c, LOBBY_GP);
    if lobby != 0 {
        call(c, LOBBY_DISCONNECT, &[lobby])?;
        let lobby = singleton(c, LOBBY_GP);
        if lobby != 0 {
            call(c, LOBBY_DTOR, &[lobby, 3])?;
        }
        c.sw(global(c, LOBBY_GP), 0);
    }
    if singleton(c, GAME_COMM_GP) != 0 {
        call(c, GAME_COMM_DESTROY, &[])?;
    }
    Ok(())
}

/// Held prototype: disconnect-all's `a3` contract remains unresolved.
pub fn net_update_connect(c: &mut Cpu, connection: u64) -> Flow {
    let state = c.lw(field(connection, STATE));
    if state == 1 || state == 2 {
        let communication = singleton(c, COMM_SYSTEM_GP);
        let status = c.lw(field(communication, COMM_STATE));
        if state == 1 && status == 5 {
            c.sw(field(connection, STATE), 2);
            let lobby = singleton(c, LOBBY_GP);
            post_message(c, lobby, 0x105)?;
        } else if status == 6 {
            let error = c.lw(field(communication, COMM_ERROR));
            call(c, DISCONNECT_ALL, &[connection, error])?;
        } else if state == 1 {
            if expired(c, connection, CONNECT_TIMER) {
                call(c, DISCONNECT_ALL, &[connection, 0x2d3f_3f3f])?;
            } else {
                let timer = FpuF32(c.bus.read32(field(connection, CONNECT_TIMER)));
                let app = singleton(c, APP_GP);
                let dt = FpuF32(c.bus.read32(field(app, APP_DT)));
                c.bus
                    .write32(field(connection, CONNECT_TIMER), (timer - dt).0);
            }
        }
    }
    Ok(())
}

fn get_be_interface(c: &mut Cpu, interface: u64) -> Result<u64, Unwound> {
    let app = singleton(c, APP_GP);
    let library = c.lw(field(app, APP_BE));
    call(c, BE_INTERFACE, &[library, interface])
}

/// Held prototype: channel, setup, disconnect and cleanup boundaries have unresolved lanes.
pub fn net_update_game_setup(c: &mut Cpu, setup: u64) -> Flow {
    match c.lw(field(setup, STATE)) {
        1 => {
            let communication = singleton(c, COMM_SYSTEM_GP);
            let channel = c.lw(field(setup, SETUP_CHANNEL));
            let connected = call(c, CHANNEL_CONNECTED, &[communication, channel])?;
            let communication = singleton(c, COMM_SYSTEM_GP);
            if connected != 0 {
                if c.lw(field(setup, SETUP_CHALLENGER)) != 0 {
                    call(c, ABORT_GAME_SETUP, &[setup, 1])?;
                } else {
                    get_be_interface(c, 7)?;
                    let channel = c.lw(field(setup, SETUP_CHANNEL));
                    let options = c.lw(SELECTED_SETUP);
                    let peer = c.lw(field(setup, SETUP_PEER));
                    call(c, CREATE_SETUP, &[channel, peer, options])?;
                    let lobby = singleton(c, LOBBY_GP);
                    let manager = singleton(c, SETUP_GP);
                    let persona = c.lw(field(lobby, LOBBY_PERSONA));
                    call(c, SEND_HELLO, &[manager, persona])?;
                    c.sw(field(setup, STATE), 2);
                }
            } else {
                let channel = c.lw(field(setup, SETUP_CHANNEL));
                let error = call(c, CHANNEL_STATUS, &[communication, channel])?;
                if error != 0 || expired(c, setup, SETUP_TIMER) {
                    call(c, ABORT_GAME_SETUP, &[setup, 0])?;
                } else {
                    let timer = FpuF32(c.bus.read32(field(setup, SETUP_TIMER)));
                    let app = singleton(c, APP_GP);
                    let dt = FpuF32(c.bus.read32(field(app, APP_DT)));
                    c.bus.write32(field(setup, SETUP_TIMER), (timer - dt).0);
                }
            }
        }
        2 => {
            let communication = singleton(c, COMM_SYSTEM_GP);
            let channel = c.lw(field(setup, SETUP_CHANNEL));
            let error = call(c, CHANNEL_STATUS, &[communication, channel])?;
            let manager = singleton(c, SETUP_GP);
            if error != 0 {
                if c.lw(manager as u32) != 0xb {
                    let lobby = singleton(c, LOBBY_GP);
                    post_message(c, lobby, 0x113)?;
                }
                call(c, ABORT_GAME_SETUP, &[setup, 2])?;
                return Ok(());
            }
            let manager = singleton(c, SETUP_GP);
            call(c, UPDATE_SETUP, &[manager])?;
            let manager = singleton(c, SETUP_GP);
            match c.lw(manager as u32) {
                0xb => {
                    call(c, ABORT_GAME_SETUP, &[setup, 2])?;
                    return Ok(());
                }
                0xd => {}
                _ => return Ok(()),
            }
            call(c, DESTROY_SETUP, &[])?;
            let lobby = singleton(c, LOBBY_GP);
            call(c, LOBBY_DISCONNECT, &[lobby])?;
            c.sw(global(c, PRESENCE_GP), 0x34);
            ready_buddy(c)?;
            let lobby = singleton(c, LOBBY_GP);
            let buddy = singleton(c, BUDDY_GP);
            let name = c.lw(field(lobby, LOBBY_PEER_NAME));
            call(c, BUDDY_PRESENCE, &[buddy, 1, 9, name, 0, 0])?;
            let race = get_be_interface(c, 7)?;
            let player = get_be_interface(c, 1)?;
            let character = c.lw(SELECTED_CHARACTER);
            call(c, SET_CHARACTER, &[player, 0, character])?;
            let (this, target) = virtual_target(c, player, INTERFACE_VTABLE, DESTRUCTOR);
            call(c, target, &[this])?;
            call(c, BACKUP_SETUP, &[race, 0])?;
            if singleton(c, GAME_COMM_GP) != 0 {
                call(c, GAME_COMM_DESTROY, &[])?;
            }
            let peer = c.lw(field(setup, SETUP_PEER));
            let channel = c.lw(field(setup, SETUP_CHANNEL));
            call(c, GAME_COMM_CREATE, &[channel, peer])?;
            let module = allocate(c, 8, MODULE_TAG, 0x100)?;
            let module = call(c, LOAD_SCREEN_CTOR, &[module])?;
            let app = singleton(c, APP_GP);
            call(c, SET_NEXT_STATE, &[app, module])?;
            c.sw(field(setup, STATE), 0);
        }
        _ => {}
    }
    Ok(())
}

macro_rules! adapter {
    ($name:ident |$c:ident, $arguments:ident| $body:expr) => {
        fn $name($c: &mut Cpu) {
            let return_address = $c.g[RA][0];
            let $arguments = [$c.g[A0][0], $c.g[A1][0]];
            if $body.is_ok() {
                $c.g[RA][0] = return_address;
                $c.pc = return_address as u32;
            }
        }
    };
}

#[cfg(all(test, feature = "ee-reference"))]
adapter!(
    reset_adapter | c,
    a | be_reset_player_profile(c, a[1] as i8)
);
adapter!(phase_adapter | c, a | be_library_set_phase(c, a[0]));
#[cfg(all(test, feature = "ee-reference"))]
adapter!(
    close_adapter | c,
    a | c_comm_system_close_channel(c, a[0], a[1] as u32)
);
#[cfg(all(test, feature = "ee-reference"))]
adapter!(comm_destroy_adapter | c, _a | c_game_comm_destroy(c));
#[cfg(all(test, feature = "ee-reference"))]
adapter!(lobby_update_adapter | c, a | lobby_man_update(c, a[0]));
#[cfg(all(test, feature = "ee-reference"))]
adapter!(lobby_destroy_adapter | c, _a | lobby_man_destroy(c));
#[cfg(all(test, feature = "ee-reference"))]
adapter!(connect_adapter | c, a | net_update_connect(c, a[0]));
#[cfg(all(test, feature = "ee-reference"))]
adapter!(setup_adapter | c, a | net_update_game_setup(c, a[0]));

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0014_de68, phase_adapter, "BELibrary_SetPhase")];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{self, fill, DATA, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A2, A3, T0, T3};

    const GATE: u32 = DATA + 0x3f190;
    const MAGIC: u32 = 0x6e13_000a;
    const BASE: u32 = DATA + 0x320000;
    const ENTRY: u32 = BASE;
    const SEED: u32 = BASE + 4;
    const CASE: u32 = BASE + 8;
    const CALL_COUNT: u32 = BASE + 0xc;
    const UNWIND_AT: u32 = BASE + 0x10;
    const ALLOC_COUNT: u32 = BASE + 0x14;
    const FINISHED: u32 = BASE + 0x18;
    const POLL_ANSWER: u32 = BASE + 0x20;
    const EVENT_ANSWER: u32 = BASE + 0x28;
    const CONNECTED_ANSWER: u32 = BASE + 0x30;
    const STATUS_ANSWER: u32 = BASE + 0x38;
    const BUDDY_ANSWER: u32 = BASE + 0x40;
    const CHALLENGER_ANSWER: u32 = BASE + 0x48;
    const HAS_CHANNEL_ANSWER: u32 = BASE + 0x50;
    const MUTATE: u32 = BASE + 0x58;
    const TARGET_PHASE: u32 = BASE + 0x5c;
    const BUDDY_MODE: u32 = BASE + 0x60;
    const SETUP_STATE: u32 = BASE + 0x64;
    const EVENT_COUNT: u32 = BASE + 0x68;
    const PHASE_A: u32 = BASE + 0x1000;
    const PHASE_B: u32 = BASE + 0x1400;
    const PHASE_C: u32 = BASE + 0x1800;
    const PHASE_A2: u32 = BASE + 0x1c00;
    const PHASE_B2: u32 = BASE + 0x2000;
    const PHASE_C2: u32 = BASE + 0x2400;
    const LIBRARY: u32 = BASE + 0x2800;
    const CHANNEL: u32 = BASE + 0x2c00;
    const CHANNEL2: u32 = BASE + 0x3000;
    const SYSTEM: u32 = BASE + 0x3400;
    const SYSTEM2: u32 = BASE + 0x3500;
    const LOBBY: u32 = BASE + 0x3800;
    const LOBBY2: u32 = BASE + 0x3c00;
    const API: u32 = BASE + 0x4000;
    const API2: u32 = BASE + 0x4400;
    const LOOKUP: u32 = BASE + 0x4800;
    const LOOKUP2: u32 = BASE + 0x4c00;
    const APP: u32 = BASE + 0x5000;
    const APP2: u32 = BASE + 0x5400;
    const BUDDY: u32 = BASE + 0x5800;
    const BUDDY2: u32 = BASE + 0x5c00;
    const MANAGER: u32 = BASE + 0x6000;
    const MANAGER2: u32 = BASE + 0x6400;
    const CONNECTION: u32 = BASE + 0x6800;
    const GAME_SETUP: u32 = BASE + 0x6c00;
    const GAME_SETUP2: u32 = BASE + 0x6d00;
    const PLAYER: u32 = BASE + 0x7000;
    const RACE: u32 = BASE + 0x7400;
    const TABLE_A: u32 = BASE + 0x7800;
    const TABLE_B: u32 = BASE + 0x7900;
    const TABLE_C: u32 = BASE + 0x7a00;
    const TABLE_CHANNEL: u32 = BASE + 0x7b00;
    const TABLE_PLAYER: u32 = BASE + 0x7c00;
    const HEAD: u32 = BASE + 0x8000;
    const HEAD2: u32 = BASE + 0x8100;
    const NODE: u32 = BASE + 0x8200;
    const NODE2: u32 = BASE + 0x8300;
    const NODE3: u32 = BASE + 0x8400;
    const POOL: u32 = BASE + 0x9000;
    const MESSAGE: u32 = BASE + 0xa000;
    const MESSAGE2: u32 = BASE + 0xa100;
    const MESSAGE3: u32 = BASE + 0xa200;
    const TEXT: u32 = BASE + 0xa400;
    const JOURNAL: u32 = BASE + 0x10000;
    const RECORD_BYTES: u32 = 0x100;
    const RETURN_PC: u32 = 0x0010_0000;
    const PRE_EXIT: u32 = 0x0015_66e8;
    const PRE_ENTER: u32 = 0x0015_6750;
    const RACE_EXIT: u32 = 0x0015_3200;
    const RACE_ENTER: u32 = 0x0015_3258;
    const POST_EXIT: u32 = 0x0015_64b0;
    const POST_ENTER: u32 = 0x0015_6510;
    const CHANNEL_CLOSE: u32 = 0x0025_6998;
    const CHANNEL_DTOR: u32 = 0x0025_66e8;
    const LOOKUP_DONE: u32 = 0x003f_3860;
    const LOOKUP_DESTROY: u32 = 0x003f_3940;
    const MESSAGE_DTOR: u32 = 0x0026_7e18;
    const ERROR_DTOR: u32 = 0x0026_7e98;
    const USER_DTOR: u32 = 0x0026_7f28;
    const TEXT_DTOR: u32 = 0x0026_8398;
    const PLAYER_COMMIT: u32 = 0x0014_59b8;

    fn wide(value: u32, seed: u32) -> u64 {
        ([0, 0x1234_5678, 0x8000_0000, u32::MAX][seed as usize % 4] as u64) << 32 | value as u64
    }

    fn slot(c: &mut Cpu, table: u32, offset: u32, delta: i16, target: u32) {
        c.bus.write16(table + offset, delta as u16);
        c.bus.write32(table + offset + 4, target);
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[usize]) -> u32 {
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 128, "unbounded fixture call sequence");
        c.bus.write32(CALL_COUNT, index + 1);
        let at = JOURNAL + index * RECORD_BYTES;
        c.bus.write32(at, target);
        for &argument in arguments {
            c.bus
                .write64(at + 8 + argument as u32 * 8, c.g[A0 + argument][0]);
        }
        let addresses = [
            global(c, BE_LIBRARY_GP),
            global(c, BE_PHASE_GP),
            global(c, GAME_COMM_GP),
            global(c, LOBBY_GP),
            global(c, COMM_SYSTEM_GP),
            global(c, APP_GP),
            global(c, BUDDY_GP),
            global(c, SETUP_GP),
            global(c, PRESENCE_GP),
            global(c, SERVER_ADDRESS_GP),
            global(c, CHALLENGE_TIME_GP),
            BE_STATES,
            BE_STATES + 4,
            BE_STATES + 8,
            SYSTEM,
            SYSTEM + 4,
            SYSTEM + 8,
            SYSTEM + 12,
            LOBBY,
            LOBBY + LOBBY_DISCONNECT_PENDING,
            LOBBY + LOBBY_LOOKUP,
            LOBBY + LOBBY_LOOKUP_PENDING,
            LOBBY + LOBBY_TIMER,
            LOBBY + LOBBY_MESSAGES,
            GAME_SETUP,
            GAME_SETUP + SETUP_CHANNEL,
            GAME_SETUP + SETUP_PEER,
            HEAD,
            HEAD + 4,
            HEAD2,
            HEAD2 + 4,
            POOL,
            POOL + 4,
            POOL + 8,
        ];
        for (index, address) in addresses.into_iter().enumerate() {
            let value = c.bus.read32(address);
            c.bus.write32(at + 0x50 + index as u32 * 4, value);
        }
        at
    }

    fn fake_answer(c: &mut Cpu, target: u32, at: u32) -> u64 {
        let seed = c.bus.read32(SEED);
        let entry = c.bus.read32(ENTRY);
        let case = c.bus.read32(CASE);
        let mutate = c.bus.read32(MUTATE) != 0;
        match target {
            RESET_LIBRARY => {
                c.bus.write32(global(c, BE_LIBRARY_GP), LIBRARY + 0x100);
            }
            PRE_EXIT | RACE_EXIT | POST_EXIT => {
                if mutate {
                    let phase = c.bus.read32(TARGET_PHASE);
                    c.bus.write32(
                        BE_STATES + phase * 4,
                        [PHASE_A2, PHASE_B2, PHASE_C2][phase as usize],
                    );
                    c.bus.write32(global(c, BE_PHASE_GP), 0x55);
                }
            }
            CHANNEL_CLOSE => {
                let channel = c.bus.read32(TARGET_PHASE);
                if case % 3 == 1 {
                    c.bus.write32(SYSTEM + channel * 4, 0);
                } else if case % 3 == 2 {
                    c.bus.write32(SYSTEM + channel * 4, CHANNEL2);
                }
            }
            GAME_COMM_DTOR => {
                c.bus.write32(global(c, GAME_COMM_GP), API2);
            }
            ALLOCATE => {
                let index = c.bus.read32(ALLOC_COUNT);
                assert!(index < 32);
                c.bus.write32(ALLOC_COUNT, index + 1);
                if mutate {
                    c.bus.write32(global(c, APP_GP), APP2);
                }
                return wide(POOL + index * 0x40, seed + index);
            }
            API_UPDATE => {
                if mutate {
                    c.bus.write32(LOBBY + LOBBY_API, API2);
                }
            }
            API_EVENT => return c.bus.read64(EVENT_ANSWER),
            LOBBY_CREATE_PEERS => {
                if mutate {
                    c.bus.write32(global(c, APP_GP), APP2);
                }
            }
            LOOKUP_DONE => {
                if mutate {
                    c.bus.write32(LOBBY + LOBBY_LOOKUP, LOOKUP2);
                }
                return c.bus.read64(POLL_ANSWER);
            }
            LOOKUP_DESTROY => {
                if mutate {
                    c.bus.write32(LOBBY + LOBBY_LOOKUP, LOOKUP);
                }
            }
            API_RECORD => return wide(TEXT, seed),
            STRING_CTOR => {
                let destination = c.g[A0][0] as u32;
                let source = c.g[A1][0];
                c.bus.write32(destination, source as u32);
                if mutate {
                    c.bus.write32(LOBBY + LOBBY_MESSAGES, HEAD2);
                }
                return wide(destination, seed);
            }
            LOBBY_DISCONNECT => {
                if entry == 0x0025_b688 {
                    c.bus.write32(
                        global(c, LOBBY_GP),
                        match case % 3 {
                            0 => 0,
                            1 => LOBBY2,
                            _ => LOBBY,
                        },
                    );
                } else if entry == 0x0025_ac50 {
                    c.bus.write32(LOBBY + STATE, if mutate { 0x19 } else { 1 });
                    if mutate {
                        c.bus.write32(LOBBY + LOBBY_LOOKUP, LOOKUP2);
                    }
                } else if mutate {
                    c.bus.write32(global(c, LOBBY_GP), LOBBY2);
                }
            }
            LOBBY_DTOR => {
                c.bus.write32(global(c, LOBBY_GP), LOBBY2);
                if mutate {
                    c.bus.write32(global(c, GAME_COMM_GP), API2);
                }
            }
            BUDDY_CREATE => {
                if c.bus.read32(BUDDY_MODE) != 2 {
                    c.bus.write32(global(c, BUDDY_GP), BUDDY2);
                }
            }
            BUDDY_CONNECTED => return c.bus.read64(BUDDY_ANSWER),
            BUDDY_RECONNECT => {
                let mode = c.bus.read32(BUDDY_MODE);
                c.bus
                    .write32(global(c, BUDDY_GP), if mode == 2 { 0 } else { BUDDY2 });
            }
            BUDDY_DISCONNECT => {
                c.bus.write32(global(c, BUDDY_GP), BUDDY2);
                c.bus.write32(BUDDY2 + BUDDY_ERROR, 0x7654_3210);
            }
            BUDDY_HAS_CHALLENGER => return c.bus.read64(CHALLENGER_ANSWER),
            BUDDY_PRESENCE => {
                if mutate {
                    c.bus.write32(global(c, APP_GP), APP2);
                }
            }
            GET_GAME_SETUP => return wide(if mutate { GAME_SETUP2 } else { GAME_SETUP }, seed),
            HAS_CHANNEL => return c.bus.read64(HAS_CHANNEL_ANSWER),
            CANCEL_CHALLENGE | CANCEL_QUICK_PLAY => {
                c.bus.write32(LOBBY, if mutate { 0x19 } else { 1 });
            }
            SORT_LIST => {
                if mutate {
                    c.bus.write32(LOBBY + LOBBY_ROOMS, API2);
                    c.bus.write32(global(c, APP_GP), APP2);
                }
            }
            LOBBY_EVENT => {
                let message = c.g[A1][0] as u32;
                if message != 0 {
                    for offset in [0, 4, 8, 12] {
                        let value = c.bus.read32(message + offset);
                        c.bus.write32(at + 0xe0 + offset, value);
                    }
                }
                let index = c.bus.read32(EVENT_COUNT);
                c.bus.write32(EVENT_COUNT, index + 1);
                if mutate && index == 0 {
                    c.bus.write32(LOBBY + LOBBY_MESSAGES, HEAD2);
                }
            }
            CHANNEL_CONNECTED => {
                if mutate {
                    c.bus.write32(global(c, COMM_SYSTEM_GP), SYSTEM2);
                    c.bus.write32(GAME_SETUP + SETUP_CHANNEL, 0x8000_0042);
                }
                return c.bus.read64(CONNECTED_ANSWER);
            }
            CHANNEL_STATUS => {
                if mutate {
                    c.bus.write32(global(c, SETUP_GP), MANAGER2);
                }
                return c.bus.read64(STATUS_ANSWER);
            }
            BE_INTERFACE => {
                let interface = c.g[A1][0];
                if mutate {
                    c.bus.write32(global(c, APP_GP), APP2);
                    c.bus.write32(SELECTED_SETUP, 0x8765_4321);
                    c.bus.write32(SELECTED_CHARACTER, 0x8000_0035);
                }
                return wide(if interface == 7 { RACE } else { PLAYER }, seed);
            }
            CREATE_SETUP => {
                if mutate {
                    c.bus.write32(global(c, LOBBY_GP), LOBBY2);
                    c.bus.write32(global(c, SETUP_GP), MANAGER2);
                }
            }
            SEND_HELLO => {
                c.bus.write32(GAME_SETUP, 0x66);
            }
            UPDATE_SETUP => {
                c.bus.write32(global(c, SETUP_GP), MANAGER2);
                let state = c.bus.read32(SETUP_STATE);
                c.bus.write32(MANAGER2, state);
            }
            SET_CHARACTER => {
                if mutate {
                    c.bus.write32(PLAYER + INTERFACE_VTABLE, TABLE_PLAYER);
                }
            }
            BACKUP_SETUP => {
                if mutate {
                    c.bus.write32(global(c, GAME_COMM_GP), API2);
                    c.bus.write32(GAME_SETUP + SETUP_CHANNEL, 0x8000_0123);
                    c.bus.write32(GAME_SETUP + SETUP_PEER, 0x8765_4321);
                }
            }
            GAME_COMM_DESTROY => {
                c.bus.write32(global(c, GAME_COMM_GP), 0);
                if mutate {
                    c.bus.write32(GAME_SETUP + SETUP_PEER, 0x8000_0234);
                }
            }
            GAME_COMM_CREATE => {
                if mutate {
                    c.bus.write32(global(c, APP_GP), APP2);
                }
            }
            LOAD_SCREEN_CTOR => return wide(API2, seed),
            SET_NEXT_STATE => c.bus.write32(GAME_SETUP, 0x77),
            _ => {}
        }
        wide(0, seed)
    }

    fn finish_fake(c: &mut Cpu, target: u32, result: u64) {
        let index = c.bus.read32(CALL_COUNT) - 1;
        fakes::fake_call(c, target);
        c.g[V0][0] = result;
        if c.bus.read32(SEED) & 1 != 0 {
            for register in A0..=T3 {
                c.g[register][0] = 0xa123_b456_0000_0000 | (target as u64 + register as u64);
            }
        }
        for register in 12..16 {
            c.f[register] = 0x3f00_0000 ^ target ^ register as u32;
        }
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $override:ident $generated:ident
            $target:ident [$($argument:literal),*];)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                    }
                    let at = record(c, $target, &[$($argument),*]);
                    let result = fake_answer(c, $target, at);
                    finish_fake(c, $target, result);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$override),
                    $name,
                    prev_cell($name),
                );)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_reset_library s01 OVERRIDE_00149A88 f_00149a88__generated RESET_LIBRARY [0, 1];
        fake_reset_bagt s01 OVERRIDE_0014FC40 f_0014fc40__generated RESET_BAGT [0];
        fake_pre_exit s01 OVERRIDE_001566E8 f_001566e8__generated PRE_EXIT [0];
        fake_pre_enter s01 OVERRIDE_00156750 f_00156750__generated PRE_ENTER [0];
        fake_race_exit s01 OVERRIDE_00153200 f_00153200__generated RACE_EXIT [0];
        fake_race_enter s01 OVERRIDE_00153258 f_00153258__generated RACE_ENTER [0];
        fake_post_exit s01 OVERRIDE_001564B0 f_001564b0__generated POST_EXIT [0];
        fake_post_enter s01 OVERRIDE_00156510 f_00156510__generated POST_ENTER [0];
        fake_channel_close s06 OVERRIDE_00256998 f_00256998__generated CHANNEL_CLOSE [0];
        fake_channel_dtor s06 OVERRIDE_002566E8 f_002566e8__generated CHANNEL_DTOR [0, 1];
        fake_game_comm_dtor s06 OVERRIDE_00256EE0 f_00256ee0__generated GAME_COMM_DTOR [0, 1];
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated ALLOCATE [0, 1, 2, 3];
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated DELETE [0];
        fake_lobby_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated LOBBY_DISCONNECT [0];
        fake_lobby_dtor s06 OVERRIDE_00259628 f_00259628__generated LOBBY_DTOR [0, 1];
        fake_comm_destroy s06 OVERRIDE_00256C50 f_00256c50__generated GAME_COMM_DESTROY [];
        fake_api_update s14 OVERRIDE_003E95C8 f_003e95c8__generated API_UPDATE [0];
        fake_api_event s14 OVERRIDE_003E8FB8 f_003e8fb8__generated API_EVENT [0];
        fake_create_peers s06 OVERRIDE_0025A650 f_0025a650__generated LOBBY_CREATE_PEERS [0];
        fake_lookup_done s14 OVERRIDE_003F3860 f_003f3860__generated LOOKUP_DONE [0];
        fake_lookup_free s14 OVERRIDE_003F3940 f_003f3940__generated LOOKUP_DESTROY [0];
        fake_api_connect s14 OVERRIDE_003E8260 f_003e8260__generated API_CONNECT [0, 1, 2, 3, 4];
        fake_api_record s14 OVERRIDE_003E8A70 f_003e8a70__generated API_RECORD [0, 1];
        fake_string_ctor s10 OVERRIDE_003182D8 f_003182d8__generated STRING_CTOR [0, 1];
        fake_buddy_create s06 OVERRIDE_00260F80 f_00260f80__generated BUDDY_CREATE [];
        fake_buddy_connected s06 OVERRIDE_00261460 f_00261460__generated BUDDY_CONNECTED [0];
        fake_buddy_reconnect s06 OVERRIDE_002613C8 f_002613c8__generated BUDDY_RECONNECT [0];
        fake_buddy_disconnect s06 OVERRIDE_00261408 f_00261408__generated BUDDY_DISCONNECT [0];
        fake_buddy_challenger s07 OVERRIDE_00263128 f_00263128__generated BUDDY_HAS_CHALLENGER [0, 1];
        fake_buddy_remove s07 OVERRIDE_00263018 f_00263018__generated BUDDY_REMOVE_CHALLENGER [0, 1];
        fake_buddy_update s06 OVERRIDE_00261490 f_00261490__generated BUDDY_UPDATE [0];
        fake_buddy_presence s07 OVERRIDE_00262768 f_00262768__generated BUDDY_PRESENCE [0, 1, 2, 3, 4, 5];
        fake_cancel_challenge s06 OVERRIDE_0025F628 f_0025f628__generated CANCEL_CHALLENGE [0, 1, 2];
        fake_cancel_quick_play s06 OVERRIDE_0025EED8 f_0025eed8__generated CANCEL_QUICK_PLAY [0];
        fake_get_setup s06 OVERRIDE_002591D0 f_002591d0__generated GET_GAME_SETUP [];
        fake_abort_setup s07 OVERRIDE_00263BA8 f_00263ba8__generated ABORT_GAME_SETUP [0, 1];
        fake_has_channel s06 OVERRIDE_00255D38 f_00255d38__generated HAS_CHANNEL [0, 1];
        fake_close_channel s06 OVERRIDE_00255CC8 f_00255cc8__generated CLOSE_CHANNEL [0, 1];
        fake_sort s14 OVERRIDE_003EE620 f_003ee620__generated SORT_LIST [0];
        fake_event s02 OVERRIDE_0017D260 f_0017d260__generated LOBBY_EVENT [0, 1];
        fake_message_dtor s07 OVERRIDE_00267E18 f_00267e18__generated MESSAGE_DTOR [0, 1];
        fake_error_dtor s07 OVERRIDE_00267E98 f_00267e98__generated ERROR_DTOR [0, 1];
        fake_user_dtor s07 OVERRIDE_00267F28 f_00267f28__generated USER_DTOR [0, 1];
        fake_text_dtor s07 OVERRIDE_00268398 f_00268398__generated TEXT_DTOR [0, 1];
        fake_disconnect_all s07 OVERRIDE_002636F0 f_002636f0__generated DISCONNECT_ALL [0, 1];
        fake_channel_connected s06 OVERRIDE_00255D50 f_00255d50__generated CHANNEL_CONNECTED [0, 1];
        fake_channel_status s06 OVERRIDE_00255E40 f_00255e40__generated CHANNEL_STATUS [0, 1];
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated BE_INTERFACE [0, 1];
        fake_create_setup s07 OVERRIDE_00264030 f_00264030__generated CREATE_SETUP [0, 1, 2];
        fake_hello s07 OVERRIDE_00264CB8 f_00264cb8__generated SEND_HELLO [0, 1];
        fake_update_setup s07 OVERRIDE_002642B8 f_002642b8__generated UPDATE_SETUP [0];
        fake_destroy_setup s07 OVERRIDE_00264098 f_00264098__generated DESTROY_SETUP [];
        fake_character s01 OVERRIDE_00147338 f_00147338__generated SET_CHARACTER [0, 1, 2];
        fake_player_commit s01 OVERRIDE_001459B8 f_001459b8__generated PLAYER_COMMIT [0];
        fake_backup s01 OVERRIDE_0014EBF8 f_0014ebf8__generated BACKUP_SETUP [0, 1];
        fake_create_comm s06 OVERRIDE_00256BF8 f_00256bf8__generated GAME_COMM_CREATE [0, 1];
        fake_load_screen s06 OVERRIDE_00232720 f_00232720__generated LOAD_SCREEN_CTOR [0];
        fake_next_state s10 OVERRIDE_00316EF8 f_00316ef8__generated SET_NEXT_STATE [0, 1];
    }

    fn empty_list(c: &mut Cpu, head: u32) {
        c.bus.write32(head + NODE_NEXT, head);
        c.bus.write32(head + NODE_PREVIOUS, head);
    }

    fn append(c: &mut Cpu, head: u32, node: u32, message: u32) {
        let previous = c.bus.read32(head + NODE_PREVIOUS);
        c.bus.write32(node + NODE_NEXT, head);
        c.bus.write32(node + NODE_PREVIOUS, previous);
        c.bus.write32(node + NODE_MESSAGE, message);
        c.bus.write32(previous + NODE_NEXT, node);
        c.bus.write32(head + NODE_PREVIOUS, node);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        c.g[GP][0] = sx(GAME_GP);
        let mut random = difftest::Rng(0x513a_77e5 ^ seed as u64);
        fill(c, &mut random, BASE, 0x20000 / 4);
        for offset in (0..0x80).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(global(c, BE_LIBRARY_GP), LIBRARY);
        c.bus.write32(global(c, BE_PHASE_GP), 0);
        c.bus.write32(global(c, GAME_COMM_GP), API);
        c.bus.write32(global(c, LOBBY_GP), LOBBY);
        c.bus.write32(global(c, COMM_SYSTEM_GP), SYSTEM);
        c.bus.write32(global(c, APP_GP), APP);
        c.bus.write32(global(c, BUDDY_GP), BUDDY);
        c.bus.write32(global(c, SETUP_GP), MANAGER);
        c.bus.write32(global(c, PRESENCE_GP), 0x18);
        c.bus.write32(global(c, SERVER_ADDRESS_GP), 0x1234_5678);
        c.bus
            .write32(global(c, CHALLENGE_TIME_GP), 10.0f32.to_bits());
        assert_eq!(c.bus.read32(global(c, GAME_COMM_GP)), API);
        assert_eq!(c.bus.read32(global(c, LOBBY_GP)), LOBBY);
        assert_eq!(c.bus.read32(global(c, COMM_SYSTEM_GP)), SYSTEM);
        c.bus.write32(SELECTED_SETUP, 0x8000_0009);
        c.bus.write32(SELECTED_CHARACTER, 0x8000_0007);
        for (app, dt) in [(APP, 0.125f32), (APP2, 0.375f32)] {
            c.bus.write32(app + APP_DT, dt.to_bits());
            c.bus.write32(app + APP_BE, LIBRARY + app - APP);
        }
        for system in [SYSTEM, SYSTEM2] {
            c.bus.write32(system, CHANNEL);
            c.bus.write32(system + 4, CHANNEL);
            c.bus.write32(system + 8, CHANNEL);
            c.bus.write32(system + 12, CHANNEL);
            c.bus.write32(system + COMM_STATE, 0);
            c.bus.write32(system + COMM_ERROR, 0x8765_4321);
        }
        for (lobby, head) in [(LOBBY, HEAD), (LOBBY2, HEAD2)] {
            c.bus.write32(lobby, 1);
            c.bus.write32(lobby + LOBBY_DISCONNECT_PENDING, 0);
            c.bus.write32(lobby + LOBBY_SORT_PENDING, 0);
            c.bus.write32(lobby + LOBBY_LOOKUP_PENDING, 0);
            c.bus.write32(lobby + LOBBY_API, API);
            c.bus.write32(lobby + LOBBY_LOOKUP, LOOKUP);
            c.bus.write32(lobby + LOBBY_USERS, API);
            c.bus.write32(lobby + LOBBY_ROOMS, API + 0x80);
            c.bus.write32(lobby + LOBBY_PERSONA, TEXT + lobby - LOBBY);
            c.bus
                .write32(lobby + LOBBY_PEER_NAME, TEXT + 0x80 + lobby - LOBBY);
            c.bus.write32(lobby + LOBBY_TIMER, 3.25f32.to_bits());
            c.bus.write32(lobby + LOBBY_TIMER2, 17.0f32.to_bits());
            c.bus.write32(lobby + LOBBY_MESSAGES, head);
        }
        for (lookup, address) in [(LOOKUP, 0x8765_4321), (LOOKUP2, 0xfedc_ba98)] {
            c.bus.write32(lookup + LOOKUP_ADDRESS, address);
            c.bus.write32(lookup + LOOKUP_POLL, LOOKUP_DONE);
            c.bus.write32(lookup + LOOKUP_FREE, LOOKUP_DESTROY);
        }
        c.bus.write32(BUDDY + BUDDY_ERROR, 0);
        c.bus.write32(BUDDY2 + BUDDY_ERROR, 0);
        c.bus.write32(MANAGER, 0);
        c.bus.write32(MANAGER2, 0);
        for setup in [GAME_SETUP, GAME_SETUP2] {
            c.bus.write32(setup, 0);
            c.bus.write32(setup + SETUP_CHANNEL, 0x8000_0002);
            c.bus.write32(setup + SETUP_PEER, 0x8765_4321);
            c.bus.write32(setup + SETUP_CHALLENGER, 0);
            c.bus.write32(setup + SETUP_TIMER, 0.25f32.to_bits());
        }
        c.bus.write32(CONNECTION, 0);
        c.bus.write32(CONNECTION + CONNECT_TIMER, 0.25f32.to_bits());
        c.bus.write32(PLAYER + INTERFACE_VTABLE, 0x0045_ae28);
        slot(c, TABLE_PLAYER, DESTRUCTOR, -8, PLAYER_COMMIT);
        for (table, real, exit, enter) in [
            (TABLE_A, 0x0045_ac18, PRE_EXIT, PRE_ENTER),
            (TABLE_B, 0x0045_abe8, RACE_EXIT, RACE_ENTER),
            (TABLE_C, 0x0045_abb8, POST_EXIT, POST_ENTER),
        ] {
            assert_eq!(c.bus.read32(real + STATE_EXIT + 4), exit);
            assert_eq!(c.bus.read32(real + STATE_ENTER + 4), enter);
            slot(c, table, STATE_EXIT, -8, exit);
            slot(c, table, STATE_ENTER, 16, enter);
        }
        for (object, table) in [
            (PHASE_A, TABLE_A),
            (PHASE_B, TABLE_B),
            (PHASE_C, TABLE_C),
            (PHASE_A2, TABLE_A),
            (PHASE_B2, TABLE_B),
            (PHASE_C2, TABLE_C),
        ] {
            c.bus.write32(object + STATE_VTABLE, table);
        }
        for (index, object) in [PHASE_A, PHASE_B, PHASE_C].into_iter().enumerate() {
            c.bus.write32(BE_STATES + index as u32 * 4, object);
        }
        assert_eq!(
            c.bus.read32(0x0048_12d0 + CHANNEL_DISCONNECT + 4),
            CHANNEL_CLOSE
        );
        assert_eq!(c.bus.read32(0x0048_12d0 + DESTRUCTOR + 4), CHANNEL_DTOR);
        assert_eq!(c.bus.read32(0x0045_ae28 + DESTRUCTOR + 4), PLAYER_COMMIT);
        slot(c, TABLE_CHANNEL, CHANNEL_DISCONNECT, -8, CHANNEL_CLOSE);
        slot(c, TABLE_CHANNEL, DESTRUCTOR, 16, CHANNEL_DTOR);
        for channel in [CHANNEL, CHANNEL2] {
            c.bus.write32(channel, 1);
            c.bus.write32(channel + CHANNEL_VTABLE, TABLE_CHANNEL);
        }
        for (table, target) in [
            (MESSAGE_TABLE, MESSAGE_DTOR),
            (ERROR_TABLE, ERROR_DTOR),
            (USER_TABLE, USER_DTOR),
            (TEXT_TABLE, TEXT_DTOR),
        ] {
            assert_eq!(c.bus.read32(table + DESTRUCTOR + 4), target);
        }
        for (message, table) in [
            (MESSAGE, MESSAGE_TABLE),
            (MESSAGE2, ERROR_TABLE),
            (MESSAGE3, USER_TABLE),
        ] {
            c.bus.write32(message, 0x113);
            c.bus.write32(message + MESSAGE_VTABLE, table);
            c.bus.write32(message + MESSAGE_PAYLOAD, 0x1234_5678);
        }
        empty_list(c, HEAD);
        empty_list(c, HEAD2);
        c.g[RA][0] = RETURN_PC as u64;
        c.pc = entry;
        c.g[A0][0] = wide(LOBBY, seed);
        c.g[A1][0] = wide(0x8765_4380, seed + 1);
        c.g[A2][0] = wide(0x1234_5678, seed + 2);
        c.g[A3][0] = wide(0x7654_3210, seed + 3);
        for register in T0..=T3 {
            c.g[register][0] = wide(0x8765_0000 | register as u32, seed + register as u32);
        }
        for register in 12..16 {
            c.f[register] = 0x3f20_0000 | register as u32;
        }
        arm(c);
    }

    fn observe(c: &mut Cpu) {
        let seed = c.bus.read32(SEED);
        let expected = match c.bus.read32(ENTRY) {
            0x0025_6c50 => Some((seed % 3 != 0) as u32),
            0x0025_b688 => {
                let case = seed % 12;
                let calls = if case < 3 {
                    case % 2
                } else {
                    1 + (case % 3 != 0) as u32 + case % 2
                };
                Some(calls)
            }
            0x0026_3828 => Some(match seed % 14 {
                3 => 2,
                4 | 7 | 8 => 1,
                _ => 0,
            }),
            _ => None,
        };
        if let Some(expected) = expected {
            let unwind = c.bus.read32(UNWIND_AT);
            let expected = expected.min(unwind.saturating_add(1));
            assert_eq!(c.bus.read32(CALL_COUNT), expected, "fixture seed {seed}");
        }
        if c.pc == RETURN_PC {
            c.bus.write32(FINISHED, 1);
        }
    }

    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> Map {
        Map::Keep
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $shard:ident, $oracle:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::$shard::$oracle(c);
                observe(c);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                observe(c);
            }
        };
    }

    pair!(
        old_reset,
        new_reset,
        s01,
        f_0014de28__generated,
        reset_adapter
    );
    pair!(
        old_phase,
        new_phase,
        s01,
        f_0014de68__generated,
        phase_adapter
    );
    pair!(
        old_close,
        new_close,
        s06,
        f_00255cc8__generated,
        close_adapter
    );
    pair!(
        old_comm_destroy,
        new_comm_destroy,
        s06,
        f_00256c50__generated,
        comm_destroy_adapter
    );
    pair!(
        old_lobby_update,
        new_lobby_update,
        s06,
        f_0025ac50__generated,
        lobby_update_adapter
    );
    pair!(
        old_lobby_destroy,
        new_lobby_destroy,
        s06,
        f_0025b688__generated,
        lobby_destroy_adapter
    );
    pair!(
        old_connect,
        new_connect,
        s07,
        f_00263828__generated,
        connect_adapter
    );
    pair!(
        old_setup,
        new_setup,
        s07,
        f_00263cf0__generated,
        setup_adapter
    );

    #[test]
    fn be_reset_player_profile_boundary() {
        // Optional library, signed low byte, noncanonical upper words, both unwinds.
        fakes::boundary(old_reset, new_reset, 48, &|c, seed| {
            setup(c, seed, 0x0014_de28);
            c.bus.write32(
                global(c, BE_LIBRARY_GP),
                if seed % 2 == 0 { 0 } else { LIBRARY },
            );
            c.g[A1][0] = wide(
                [0, 1, 0x7f, 0x80, 0xff, 0x1234_5681][seed as usize % 6],
                seed,
            );
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1, u32::MAX][seed as usize / 12]);
        });
    }

    #[test]
    fn be_library_set_phase_boundary() {
        // Every pair of phases, exact 64-bit equality, exit mutations, both unwinds.
        fakes::boundary(old_phase, new_phase, 108, &|c, seed| {
            setup(c, seed, 0x0014_de68);
            let case = seed % 18;
            let phase = case % 3;
            c.bus.write32(global(c, BE_PHASE_GP), case / 3 % 3);
            c.bus.write32(TARGET_PHASE, phase);
            c.bus.write32(MUTATE, (seed / 18 % 2) as u32);
            c.g[A0][0] = if case < 9 {
                phase as u64
            } else {
                wide(phase, 1)
            };
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1][seed as usize / 36]);
        });
    }

    #[test]
    fn c_comm_system_close_channel_boundary() {
        // Open/closed, disconnect clears/replaces its slot, this deltas, both unwinds.
        fakes::boundary(old_close, new_close, 72, &|c, seed| {
            setup(c, seed, 0x0025_5cc8);
            let case = seed % 6;
            let channel = seed / 6 % 4;
            c.bus.write32(CASE, case);
            c.bus.write32(TARGET_PHASE, channel);
            c.bus.write32(CHANNEL, (case < 3) as u32);
            c.g[A0][0] = wide(SYSTEM, seed);
            c.g[A1][0] = wide(channel, seed + 1);
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, 1][seed as usize / 24]);
        });
    }

    #[test]
    fn c_game_comm_destroy_boundary() {
        // Null/present singleton, destructor mutation and unwind before the clear.
        fakes::boundary_mapped(
            old_comm_destroy,
            new_comm_destroy,
            24,
            &|c, seed| {
                setup(c, seed, 0x0025_6c50);
                c.bus
                    .write32(global(c, GAME_COMM_GP), if seed % 3 == 0 { 0 } else { API });
                c.bus
                    .write32(UNWIND_AT, if seed / 6 % 2 == 0 { u32::MAX } else { 0 });
            },
            keep,
            &[],
        );
    }

    fn lobby_fixture(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0025_ac50);
        let case = if seed < 84 {
            seed % 42
        } else {
            [4, 9, 20][(seed - 84) as usize % 3]
        };
        let mutate = seed / 42 % 2;
        c.bus.write32(CASE, case);
        c.bus.write32(MUTATE, mutate);
        c.g[A0][0] = wide(LOBBY, seed);
        c.bus.write64(BUDDY_ANSWER, 1);
        c.bus.write64(CHALLENGER_ANSWER, 1);
        if case % 3 != 0 {
            append(c, HEAD, NODE, MESSAGE);
        }
        if case % 3 == 2 {
            append(c, HEAD, NODE2, 0);
        }
        append(c, HEAD2, NODE3, MESSAGE3);
        match case {
            0 | 1 | 37 => c.bus.write32(LOBBY + LOBBY_API, 0),
            2 => c.bus.write32(LOBBY + LOBBY_DISCONNECT_PENDING, 0x8000_0000),
            3..=8 => {
                c.bus.write32(LOBBY, 2);
                c.bus.write64(
                    POLL_ANSWER,
                    [
                        0,
                        1,
                        1u64 << 32,
                        u64::MAX,
                        0x8000_0000_0000_0001,
                        0x0000_0000_ffff_ffff,
                    ][(case - 3) as usize],
                );
            }
            9..=12 => {
                c.bus.write32(LOBBY, 3);
                c.bus.write64(
                    EVENT_ANSWER,
                    match case {
                        9 => 0x400,
                        10 => 0x1234_5678_0000_0400,
                        _ => 0,
                    },
                );
                c.bus.write32(
                    LOBBY + LOBBY_TIMER,
                    if case == 11 { (-0.25f32).to_bits() } else { 0 },
                );
            }
            13..=15 => {
                c.bus.write32(LOBBY, 0x1a);
                if case == 13 {
                    c.bus.write32(BUDDY + BUDDY_ERROR, 0x8000_0000);
                }
                c.bus
                    .write64(BUDDY_ANSWER, if case == 14 { 0 } else { 1u64 << 32 });
            }
            16 => c.bus.write32(LOBBY, 0x16),
            17..=22 => {
                c.bus.write32(LOBBY, 0x17);
                c.bus.write32(
                    LOBBY + LOBBY_TIMER,
                    if case == 17 {
                        10.0f32.to_bits()
                    } else {
                        (-0.25f32).to_bits()
                    },
                );
                if case == 19 || case == 20 {
                    c.bus.write32(global(c, BUDDY_GP), 0);
                    c.bus.write32(BUDDY_MODE, if case == 20 { 2 } else { 1 });
                }
                c.bus.write64(BUDDY_ANSWER, if case >= 19 { 0 } else { 1 });
                c.bus.write64(
                    CHALLENGER_ANSWER,
                    match case {
                        21 => 0,
                        22 => 1u64 << 32,
                        _ => 1,
                    },
                );
            }
            23 | 24 => {
                c.bus.write32(LOBBY, 0x18);
                c.bus.write32(
                    LOBBY + LOBBY_TIMER,
                    if case == 23 {
                        10.0f32.to_bits()
                    } else {
                        (-0.25f32).to_bits()
                    },
                );
            }
            25 | 26 => {
                c.bus.write32(LOBBY, 0x14);
                c.bus.write32(
                    LOBBY + LOBBY_TIMER,
                    if case == 25 { 0 } else { (-0.25f32).to_bits() },
                );
            }
            27 | 36 => c.bus.write32(LOBBY, 0x19),
            28..=32 => {
                c.bus.write32(
                    LOBBY,
                    match case {
                        28 | 29 => 1,
                        30 => 0,
                        _ => 9,
                    },
                );
                c.bus
                    .write32(LOBBY + LOBBY_LOOKUP_PENDING, (case == 29) as u32);
                c.bus.write32(
                    LOBBY + LOBBY_TIMER,
                    if case == 31 {
                        1.0f32.to_bits()
                    } else {
                        (-0.25f32).to_bits()
                    },
                );
                if case == 32 {
                    c.bus.write32(LOBBY + LOBBY_LOOKUP, 0);
                    c.bus.write32(MUTATE, 0);
                }
            }
            33 => {}
            34 => {
                c.bus.write32(GAME_SETUP, 1);
                c.bus.write32(GAME_SETUP2, 2);
            }
            35 => c.bus.write64(HAS_CHANNEL_ANSWER, 1u64 << 32),
            38..=40 => {
                c.bus.write32(LOBBY, 9);
                c.bus.write32(
                    LOBBY + LOBBY_TIMER,
                    [0x8000_0000, 0x7f80_0001, 0x8000_0001][(case - 38) as usize],
                );
            }
            41 => {
                c.bus
                    .write32(global(c, APP_GP), LOBBY + LOBBY_TIMER - APP_DT);
            }
            _ => unreachable!(),
        }
        if case == 36 || case % 5 == 0 {
            c.bus.write32(LOBBY + LOBBY_SORT_PENDING, 0x8000_0000);
        }
        if seed >= 84 {
            c.bus.write32(UNWIND_AT, (seed - 84) / 3);
        }
    }

    #[test]
    fn lobby_man_update_boundary() {
        // All session states, full-width poll/event/truth results, both timeout
        // signs and signed zero, absent/present lookup and buddy, setup/channel
        // cleanup, sorting, aliased timer/dt, null/multiple messages, callback
        // list replacement, live field mutation, t0 callback journal and unwinds.
        fakes::boundary(old_lobby_update, new_lobby_update, 162, &lobby_fixture);
    }

    #[test]
    fn lobby_man_destroy_boundary() {
        // Missing lobby/comm; disconnect removes or replaces the singleton;
        // the destructor changes the comm singleton; unwind at every call.
        fakes::boundary_mapped(
            old_lobby_destroy,
            new_lobby_destroy,
            72,
            &|c, seed| {
                setup(c, seed, 0x0025_b688);
                let case = seed % 12;
                c.bus.write32(CASE, case);
                c.bus.write32(MUTATE, seed % 2);
                if case < 3 {
                    c.bus.write32(global(c, LOBBY_GP), 0);
                }
                if case % 2 == 0 {
                    c.bus.write32(global(c, GAME_COMM_GP), 0);
                }
                c.bus.write32(
                    UNWIND_AT,
                    match seed / 12 {
                        0 | 1 => u32::MAX,
                        index => index - 2,
                    },
                );
            },
            keep,
            &[],
        );
    }

    #[test]
    fn net_update_connect_boundary() {
        // Idle/invalid/connecting/connected; success message; comm failure;
        // timeout signs, signed zero, denormal and timer/dt alias; both alloc
        // unwinds and disconnect unwind.
        fakes::boundary_mapped(
            old_connect,
            new_connect,
            84,
            &|c, seed| {
                setup(c, seed, 0x0026_3828);
                let case = seed % 14;
                c.bus.write32(CASE, case);
                c.bus.write32(MUTATE, seed / 14 % 2);
                c.g[A0][0] = wide(CONNECTION, seed);
                let (state, status, timer) = match case {
                    0 => (0, 0, 0),
                    1 => (3, 0, 0),
                    2 => (u32::MAX, 6, 0),
                    3 => (1, 5, 0),
                    4 => (1, 6, 0),
                    5 => (1, 0, 0.25f32.to_bits()),
                    6 => (1, 0, 0),
                    7 => (1, 0, (-0.25f32).to_bits()),
                    8 => (2, 6, 0),
                    9 => (2, 5, 0),
                    10 => (2, 0, 0),
                    11 => (1, 0, 0x8000_0000),
                    12 => (1, 0, 0x8000_0001),
                    _ => (1, 0, 0.25f32.to_bits()),
                };
                c.bus.write32(CONNECTION, state);
                c.bus.write32(CONNECTION + CONNECT_TIMER, timer);
                c.bus.write32(SYSTEM + COMM_STATE, status);
                if case == 13 {
                    c.bus
                        .write32(global(c, APP_GP), CONNECTION + CONNECT_TIMER - APP_DT);
                }
                c.bus.write32(
                    UNWIND_AT,
                    match seed / 14 {
                        0 | 1 => u32::MAX,
                        index => index - 2,
                    },
                );
            },
            keep,
            &[],
        );
    }

    fn game_setup_fixture(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0026_3cf0);
        let case = if seed < 40 { seed % 20 } else { 13 + seed % 6 };
        c.bus.write32(CASE, case);
        c.bus
            .write32(MUTATE, if seed < 40 { seed / 20 } else { seed % 2 });
        c.g[A0][0] = wide(GAME_SETUP, seed);
        c.bus.write64(BUDDY_ANSWER, 1);
        let state = match case {
            0 => 0,
            1 => 3,
            2 => u32::MAX,
            3..=8 | 19 => 1,
            _ => 2,
        };
        c.bus.write32(GAME_SETUP, state);
        match case {
            3 => {
                c.bus.write64(CONNECTED_ANSWER, 1u64 << 32);
                c.bus.write32(GAME_SETUP + SETUP_CHALLENGER, 0x8000_0000);
            }
            4 => c.bus.write64(STATUS_ANSWER, 1u64 << 32),
            5 => c
                .bus
                .write32(GAME_SETUP + SETUP_TIMER, (-0.25f32).to_bits()),
            6 => c.bus.write32(GAME_SETUP + SETUP_TIMER, 0),
            7 => {}
            8 => c.bus.write64(CONNECTED_ANSWER, 1u64 << 32),
            9 | 10 => {
                c.bus.write64(STATUS_ANSWER, 1u64 << 32);
                let state = if case == 9 { 0xb } else { 9 };
                c.bus.write32(MANAGER, state);
                c.bus.write32(MANAGER2, state);
            }
            11 => c.bus.write32(SETUP_STATE, 0xb),
            12 => c.bus.write32(SETUP_STATE, 9),
            13..=18 => {
                c.bus.write32(SETUP_STATE, 0xd);
                if case == 14 || case == 15 {
                    c.bus.write32(global(c, BUDDY_GP), 0);
                    c.bus.write32(BUDDY_MODE, if case == 15 { 2 } else { 1 });
                    c.bus.write64(BUDDY_ANSWER, 0);
                }
                if case == 16 {
                    c.bus.write64(BUDDY_ANSWER, 1u64 << 32);
                }
                if case == 17 {
                    c.bus.write32(global(c, GAME_COMM_GP), 0);
                }
            }
            19 => c.bus.write32(GAME_SETUP + SETUP_TIMER, 0x8000_0000),
            _ => {}
        }
        if seed >= 40 {
            c.bus.write32(UNWIND_AT, (seed - 40) / 2);
        }
    }

    #[test]
    fn net_update_game_setup_boundary() {
        // Every state/exit, high-word-only booleans, connect success/challenger/
        // error/timeouts, error notices, setup progress/abort/launch, missing/
        // disconnected buddy, optional comm destruction, changing globals and
        // virtual table, full-width interface/module handles, t0-t1 presence
        // journal, and unwind before each step of the launch.
        fakes::boundary(old_setup, new_setup, 100, &game_setup_fixture);
    }
}
