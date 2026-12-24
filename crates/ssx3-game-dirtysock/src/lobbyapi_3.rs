//! `lobbyapi_3` (dirtysock), native (cluster n21, list `list-n21-dirtysock-lobbyapi-3`):
//! the server-ping reset, terminate/create/reset/destroy lifecycle, callback setter and list
//! create/destroy pair.
//!
//! The `LobbyApi` object stays in guest RAM at its address and layout because other areas and
//! register-level code still read it; fields and slot arrays are reached through the named
//! offsets below. Calls to every other function stay `call_full` by address (same-unit calls
//! included) so the call logs match the generated twins'; every register lane the old body passes
//! (including whole 64-bit pointer/answer words) is forwarded.
//!
//! `LobbyApi_Terminate` builds its 16-byte `{'disc', reason}` event record in a scratch frame of
//! the old size (`0x40`) below `sp` and lends it to the single terminate-callback call; the frame
//! is restored when the body completes (left lowered on an unwind, as the old epilogue did).
//!
//! `LobbyApi_ProcessPings`, `LobbyApi_Connect` and `LobbyApi_SelectList` keep their values in
//! Rust: the ping reply (`proto_ping_reply`), the popped request (`pop_ping_request`), the
//! decoded tag fields (`tag_field_find`/`tag_field_get_address`/`string_value`), the copied
//! login tag (`strnzcpy_value`), the slot names and the callback text records (`TagRecord`).
//! Buffers are lent in a frame of the old size only to the calls that take a pointer: the
//! payload to the tag readers, the name to `strcmp`/`strcasecmp`, the event and text records
//! to the registered reply callbacks, the login tag and the `'sele'` packet to
//! `ProtoAriesSend`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the outgoing event scratch above), event delivery timing (the 60 Hz boundary
//! fixtures never make an event due), stale argument lanes for callees that do not read them.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::lobbyapi_2::{pop_ping_request, proto_ping_reply};
use crate::tags::{append_text, strnzcpy_value, tag_field_find, write_text, TagRecord};
use crate::tags_3::{string_value, tag_field_get_address};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const LOBBY_HASH_POP_ANY: u32 = 0x003e_e9a0;
const LOBBY_HASH_DESTROY: u32 = 0x003e_e820;
const LOBBY_LIST_DESTROY: u32 = 0x003e_e260;
const PROTO_PING_DESTROY: u32 = 0x003e_73e0;
const PROTO_ARIES_DESTROY: u32 = 0x003f_55b8;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LIBC_MEMSET: u32 = 0x0041_6210;
const LIBC_STRCHR: u32 = 0x0041_6404;
const TAG_FIELD_STRNZCPY: u32 = 0x003e_bb60;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;
const PROTO_ARIES_CREATE: u32 = 0x003f_5478;
const PROTO_PING_CREATE: u32 = 0x003e_7340;
const LOBBY_API_RESET_CALL: u32 = 0x003e_80c0;
const LOBBY_API_RESET_SERVER_PING_CALL: u32 = 0x003e_7f58;
const LOBBY_HASH_CREATE: u32 = 0x003e_e778;
const LOBBY_LIST_CREATE: u32 = 0x003e_e1e8;
const LOBBY_LIST_SET_HASH: u32 = 0x003e_e768;
const LOBBY_LIST_GET_HASH: u32 = 0x003e_e770;
const LOBBY_API_FLUSH_REQUESTS: u32 = 0x003e_7ac0;
const LOBBY_API_ADD_REQUEST: u32 = 0x003e_7718;
const LOBBY_API_DEBUG_PRINTF: u32 = 0x003e_76a8;
const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_LIST_VISIBLE_COUNT: u32 = 0x003e_e558;
const LOBBY_LIST_MARK_DIRTY: u32 = 0x003e_e600;
const STR_CASE_CMP: u32 = 0x0041_aa88;
const SPRINTF: u32 = 0x0041_7828;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `LobbyApi` fields (`0x550` bytes; the list slots reach up to `+0x3b0`).
const LOBBY_API_ARIES: u32 = 0x00;
const LOBBY_API_PING_CHAN: u32 = 0x04;
const LOBBY_API_EVENTS: u32 = 0x08;
const LOBBY_API_STATE_TAG: u32 = 0x0c;
const LOBBY_API_SERVER_PING_A: u32 = 0x18;
const LOBBY_API_SERVER_PING_B: u32 = 0x1c;
const LOBBY_API_SERVER_PING_C: u32 = 0x20;
const LOBBY_API_TAG_BUF: u32 = 0x34;
const LOBBY_API_TABLES: u32 = 0x310;
const LOBBY_API_TABLES2: u32 = 0x314;
const LOBBY_API_REQUESTS: u32 = 0x53c;
const LOBBY_API_PING_COUNT: u32 = 0x540;
const LOBBY_API_DEBUG_ARG: u32 = 0x544;
const LOBBY_API_DEBUG_CB: u32 = 0x548;
const LOBBY_API_REQ_ID: u32 = 0x54c;
const LOBBY_API_CB_FUNC: u32 = 0x514;
const LOBBY_API_CB_ARG: u32 = 0x518;
const LOBBY_API_TERM_CB: u32 = 0x52c;
const LOBBY_API_TERM_ARG: u32 = 0x530;
const LOBBY_API_TICK: u32 = 0x10;
const LOBBY_API_TICK2: u32 = 0x14;
const LOBBY_API_USER_HASH: u32 = 0x324;
const LOBBY_API_USER_LIST: u32 = 0x328;
const LOBBY_API_PEER_PORT: u32 = 0x3b0;
const LOBBY_API_PEER_HOST: u32 = 0x3b4;
const LOBBY_API_CONNECTED: u32 = 0x3b8;
const LOBBY_API_CONNECT_WORD: u32 = 0x50c;

/// A list slot is 0x14 bytes: hash (`+0`), list (`+4`), notify callback (`+8`), its arg (`+0xc`).
const LOBBY_SLOT_SIZE: u32 = 0x14;
const LOBBY_SLOT_LIST: u32 = 0x04;
const LOBBY_SLOT_NOTIFY: u32 = 0x08;
const LOBBY_SLOT_ARG: u32 = 0x0c;

/// A queued request node's next link (`+0x40`).
const LOBBY_REQ_NEXT: u32 = 0x40;

/// State tags and the terminate event's constant value.
const STATE_OFFLINE: u32 = 0x6f66_666c;
const STATE_REDIR: u32 = 0x7264_6972;
const STATE_CONNECTING: u32 = 0x636f_6e6e;
const TAG_SKEY: u64 = 0x736b_6579;
const TAG_AT_DIR: u64 = 0x4064_6972;
const TAG_SELE: u64 = 0x7365_6c65;
const TAG_PING: u32 = 0x7069_6e67;
/// Debug format of `Connect` (`0x495f30`) and the string table of the lobby (`0x4a4878`..).
const CONNECT_FORMAT: u32 = 0x0049_5f30;
const KEY_ADDRESS: u32 = 0x004a_4878;
const KEY_NAME: u32 = 0x004a_4880;
const DEFAULT_NAME: u32 = 0x004a_4888;
const KEY_ADDR_NUMBER: u32 = 0x004a_4890;
const KEY_HEADER_NUMBER: u32 = 0x004a_4898;
const ENTRY_FORMAT: u32 = 0x004a_48a0;
/// The three named list slots' names (7 bytes each) and the suffixes appended on a select and a
/// deselect.
const SLOT_NAMES: [u32; 3] = [0x004a_48b0, 0x004a_48c0, 0x004a_48b8];
const SELECT_SUFFIX: u32 = 0x004a_48c8;
const DESELECT_SUFFIX: u32 = 0x004a_48d0;
const PROCESS_PINGS_ENTRY: u32 = 0x003e_7c40;
const PROCESS_PINGS_END: u32 = 0x003e_7f54;
const SELECT_LIST_ENTRY: u32 = 0x003e_8368;
const SELECT_LIST_END: u32 = 0x003e_85ac;
const STATE_TERM: u32 = 0x7465_726d;
const DISC_EVENT_TAG: u32 = 0x6469_7363;
const DISC_V0_NO_CALLBACK: u32 = 0x6469_0000;

/// The tag key `0x4a48a8` passed to `TagFieldSetString` ("VERS" + pad).
const TAG_KEY_VERS: u32 = 0x004a_48a8;

/// Resume heads / extents of the dispatcher-shaped bodies.
const RESET_ENTRY: u32 = 0x003e_80c0;
const RESET_SLOT_HEAD: u32 = 0x003e_8110;
const RESET_ENTRY_HEAD: u32 = 0x003e_8128;
const RESET_REQUEST_HEAD: u32 = 0x003e_8178;
const RESET_END: u32 = 0x003e_81c8;
const DESTROY_LIST_ENTRY: u32 = 0x003e_8688;
const DESTROY_LIST_REMOVE_HEAD: u32 = 0x003e_86e8;
const DESTROY_LIST_END: u32 = 0x003e_8774;
const DESTROY_LOOP_HEAD: u32 = 0x003e_81f0;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and
/// return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes and left
/// lowered when it unwinds, as the old prologue/epilogue pair did.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- LobbyApi_ResetServerPing. -----------------------------------------------------------------

/// `void LobbyApi_ResetServerPing(LobbyApi* api)` (0x3e7f58): clear `+0x20` and `+0x18`, set
/// `+0x1c` to -1. Leaves -1 in `v0`.
pub fn lobby_api_reset_server_ping(c: &mut Cpu, api: u32) -> u64 {
    c.sw(api.wrapping_add(LOBBY_API_SERVER_PING_C), 0);
    c.sw(api.wrapping_add(LOBBY_API_SERVER_PING_A), 0);
    c.sw(api.wrapping_add(LOBBY_API_SERVER_PING_B), 0xffff_ffff);
    u64::MAX
}

// --- LobbyApi_Terminate. -----------------------------------------------------------------------

/// `void LobbyApi_Terminate(LobbyApi* api, int reason, int flags)` (0x3e7f70): set state `'term'`,
/// OR `flags` into `api+8`, reset the server ping and, when a terminate callback is set at
/// `api+0x52c`, call it with `{3, 'disc', reason, 0}` and its argument at `api+0x530`. Returns the
/// value the old epilogue leaves in `v0` (`0x64690000` without a callback, the callback's `v0`
/// with one).
pub fn lobby_api_terminate(c: &mut Cpu, api: u64, reason: u64, flags: u64) -> R<u64> {
    with_frame(c, 0x40, |c, frame| -> R<u64> {
        let api32 = api as u32;
        c.sw(api32.wrapping_add(LOBBY_API_STATE_TAG), STATE_TERM as u64);
        let events = c.lw(api32.wrapping_add(LOBBY_API_EVENTS)) | flags;
        c.sw(api32.wrapping_add(LOBBY_API_EVENTS), events);
        let _ = call_full(
            c,
            LOBBY_API_RESET_SERVER_PING_CALL,
            [api, reason, flags, 0, 0, 0, 0, 0],
        )?;
        let callback = c.lw(api32.wrapping_add(LOBBY_API_TERM_CB));
        if callback == 0 {
            return Ok(DISC_V0_NO_CALLBACK as u64);
        }
        c.sw(frame, 3);
        c.sw(frame.wrapping_add(4), DISC_EVENT_TAG as u64);
        c.sw(frame.wrapping_add(8), reason);
        c.sw(frame.wrapping_add(0xc), 0);
        let term_arg = c.lw(api32.wrapping_add(LOBBY_API_TERM_ARG));
        let target = callback as u32;
        // The old body leaves the event tag in v0 across the callback call.
        c.g[V0][0] = DISC_EVENT_TAG as u64;
        let v0 = call_full(c, target, [api, sx(frame), term_arg, callback, 0, 0, 0, 0])?;
        Ok(v0)
    })
}

// --- LobbyApi_Create. --------------------------------------------------------------------------

/// `LobbyApi* LobbyApi_Create(const char* params, int debug_arg, void* debug_cb)` (0x3e7ff0):
/// allocate and zero a 0x550-byte object; copy `params` into the tag buffer at `+0x34` (as-is
/// when it contains `=`, else as the `VERS` tag value); create the ProtoAries connection and the
/// ping channel; store the debug callback and its argument; reset the object. Null when the
/// allocation fails, else the allocation result (whole 64-bit `v0`).
pub fn lobby_api_create(c: &mut Cpu, params: u64, debug_arg: u64, debug_cb: u64) -> R<u64> {
    let alloc = call_full(
        c,
        LOBBY_MEM_ALLOC,
        [0x550, debug_arg, debug_cb, 0, 0, 0, 0, 0],
    )?;
    if alloc == 0 {
        return Ok(0);
    }
    let _ = call_full(c, LIBC_MEMSET, [alloc, 0, 0x550, 0, 0, 0, 0, 0])?;
    let api = alloc as u32;
    if params != 0 {
        let eq = call_full(c, LIBC_STRCHR, [params, 0x3d, 0, 0, 0, 0, 0, 0])?;
        let tag_buf = api.wrapping_add(LOBBY_API_TAG_BUF);
        if eq != 0 {
            let _ = call_full(
                c,
                TAG_FIELD_STRNZCPY,
                [sx(tag_buf), 0x100, params, 0, 0, 0, 0, 0],
            )?;
        } else {
            let _ = call_full(
                c,
                TAG_FIELD_SET_STRING,
                [sx(tag_buf), 0x100, TAG_KEY_VERS as u64, params, 0, 0, 0, 0],
            )?;
        }
    }
    let aries = call_full(c, PROTO_ARIES_CREATE, [0x8000, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(api.wrapping_add(LOBBY_API_ARIES), aries);
    let ping = call_full(c, PROTO_PING_CREATE, [0, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(api.wrapping_add(LOBBY_API_DEBUG_ARG), debug_arg);
    c.sw(api.wrapping_add(LOBBY_API_DEBUG_CB), debug_cb);
    c.sw(api.wrapping_add(LOBBY_API_PING_CHAN), ping);
    let _ = call_full(c, LOBBY_API_RESET_CALL, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(alloc)
}

// --- LobbyApi_Reset. ---------------------------------------------------------------------------

/// `void LobbyApi_Reset(LobbyApi* api)` (0x3e80c0): enter state `'offl'`, unconnect ProtoAries,
/// pop every hash entry of every list slot (remove it from the list and free it), free every
/// queued request, reset the server ping and clear the request id and ping count. Returns the
/// whole `v0` left by the final `LobbyApi_ResetServerPing` call.
pub fn lobby_api_reset(c: &mut Cpu, api: u64) -> R<u64> {
    let api32 = api as u32;
    c.sw(
        api32.wrapping_add(LOBBY_API_STATE_TAG),
        STATE_OFFLINE as u64,
    );
    let aries = c.lw(api32.wrapping_add(LOBBY_API_ARIES));
    let _ = call_full(c, PROTO_ARIES_UNCONNECT, [aries, 0, 0, 0, 0, 0, 0, 0])?;
    let base_hash = api32.wrapping_add(LOBBY_API_TABLES);
    let base_list = api32.wrapping_add(LOBBY_API_TABLES2);
    for slot in 0..8u32 {
        let offset = slot.wrapping_mul(LOBBY_SLOT_SIZE);
        let hash_addr = base_hash.wrapping_add(offset);
        if c.lw(hash_addr) != 0 {
            let list_addr = base_list.wrapping_add(offset);
            loop {
                let hash = c.lw(hash_addr);
                let popped = call_full(c, LOBBY_HASH_POP_ANY, [hash, 0, 0, 0, 0, 0, 0, 0])?;
                if popped == 0 {
                    break;
                }
                c.g[V0][0] = sx(list_addr);
                c.g[A1][0] = popped;
                if back_edge_unwinds(c, RESET_ENTRY_HEAD) {
                    return Err(Unwound);
                }
                let list = c.lw(list_addr);
                let removed = call_full(c, LOBBY_LIST_REMOVE, [list, popped, 0, 0, 0, 0, 0, 0])?;
                let _ = call_full(c, LOBBY_MEM_FREE, [removed, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
        if slot + 1 < 8 {
            c.g[V0][0] = sx((slot + 1).wrapping_mul(LOBBY_SLOT_SIZE));
            if back_edge_unwinds(c, RESET_SLOT_HEAD) {
                return Err(Unwound);
            }
        }
    }
    let head0 = c.lw(api32.wrapping_add(LOBBY_API_REQUESTS));
    let mut head = if head0 == 0 {
        0
    } else {
        c.lw(api32.wrapping_add(LOBBY_API_REQUESTS))
    };
    while head != 0 {
        let next = c.lw((head as u32).wrapping_add(LOBBY_REQ_NEXT));
        c.sw(api32.wrapping_add(LOBBY_API_REQUESTS), next);
        let _ = call_full(c, LOBBY_MEM_FREE, [head, 0, 0, 0, 0, 0, 0, 0])?;
        let next_head = c.lw(api32.wrapping_add(LOBBY_API_REQUESTS));
        if next_head == 0 {
            break;
        }
        c.g[A0][0] = next_head;
        if back_edge_unwinds(c, RESET_REQUEST_HEAD) {
            return Err(Unwound);
        }
        head = next_head;
    }
    let v0 = call_full(
        c,
        LOBBY_API_RESET_SERVER_PING_CALL,
        [api, 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(api32.wrapping_add(LOBBY_API_REQ_ID), 0);
    c.sw(api32.wrapping_add(LOBBY_API_PING_COUNT), 0);
    Ok(v0)
}

// --- LobbyApi_Destroy. -------------------------------------------------------------------------

/// `void LobbyApi_Destroy(LobbyApi* api)` (0x3e81c8): reset the object, destroy the hash and list
/// of every slot that has a hash, destroy the ping channel and the ProtoAries connection, and
/// free the object. Returns the whole `v0` left by the final `Lobby_MemFree` call.
pub fn lobby_api_destroy(c: &mut Cpu, api: u64) -> R<u64> {
    let api32 = api as u32;
    let _ = call_full(c, LOBBY_API_RESET_CALL, [api, 0, 0, 0, 0, 0, 0, 0])?;
    for slot in 0..8u32 {
        let base = api32
            .wrapping_add(LOBBY_API_TABLES)
            .wrapping_add(slot.wrapping_mul(LOBBY_SLOT_SIZE));
        let hash = c.lw(base);
        if hash != 0 {
            let _ = call_full(c, LOBBY_HASH_DESTROY, [hash, 0, 0, 0, 0, 0, 0, 0])?;
            let list = c.lw(base.wrapping_add(LOBBY_SLOT_LIST));
            let _ = call_full(c, LOBBY_LIST_DESTROY, [list, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if slot < 7 && event_due(c) {
            deliver_event_here(c, DESTROY_LOOP_HEAD);
        }
    }
    let ping = c.lw(api32.wrapping_add(LOBBY_API_PING_CHAN));
    let _ = call_full(c, PROTO_PING_DESTROY, [ping, 0, 0, 0, 0, 0, 0, 0])?;
    let aries = c.lw(api32.wrapping_add(LOBBY_API_ARIES));
    let _ = call_full(c, PROTO_ARIES_DESTROY, [aries, 0, 0, 0, 0, 0, 0, 0])?;
    let v0 = call_full(c, LOBBY_MEM_FREE, [api, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(v0)
}

// --- LobbyApi_SetCallback. ---------------------------------------------------------------------

/// `void LobbyApi_SetCallback(LobbyApi* api, int i, void* func, void* arg)` (0x3e8248): store
/// `func`/`arg` in callback slot `i` (8 bytes each) at `api + i*8 + 0x514`/`+0x518`. Returns the
/// sign-extended slot base address the old epilogue leaves in `v0`.
pub fn lobby_api_set_callback(c: &mut Cpu, api: u32, index: u32, func: u32, arg: u32) -> u32 {
    let base = api.wrapping_add(index.wrapping_shl(3));
    c.sw(base.wrapping_add(LOBBY_API_CB_FUNC), func as u64);
    c.sw(base.wrapping_add(LOBBY_API_CB_ARG), arg as u64);
    base
}

// --- LobbyApi_CreateList. ----------------------------------------------------------------------

/// `void* LobbyApi_CreateList(LobbyApi* api, int i, void* notify, void* arg)` (0x3e85b0): store
/// the notify callback and its argument in slot `i`, create the slot's hash and list and attach
/// the hash to the list. Returns the reloaded list slot word (sign-extended), 0 for `i` >= 8
/// (unsigned 64-bit compare of the full argument).
pub fn lobby_api_create_list(c: &mut Cpu, api: u32, index: u64, notify: u64, arg: u64) -> R<u64> {
    if !(index < 8) {
        return Ok(0);
    }
    let offset = (index as u32).wrapping_mul(LOBBY_SLOT_SIZE);
    c.sw(
        api.wrapping_add(offset)
            .wrapping_add(LOBBY_API_TABLES + LOBBY_SLOT_NOTIFY),
        notify,
    );
    c.sw(
        api.wrapping_add(offset)
            .wrapping_add(LOBBY_API_TABLES + LOBBY_SLOT_ARG),
        arg,
    );
    let hash = call_full(
        c,
        LOBBY_HASH_CREATE,
        [0x3e8, 0x7d0, notify, arg, 0, 0, 0, 0],
    )?;
    let hash_slot = api.wrapping_add(LOBBY_API_TABLES).wrapping_add(offset);
    c.sw(hash_slot, hash);
    let list = call_full(c, LOBBY_LIST_CREATE, [0x64, 0x64, 0, 0, 0, 0, 0, 0])?;
    let list_slot = api.wrapping_add(LOBBY_API_TABLES2).wrapping_add(offset);
    c.sw(list_slot, list);
    let hash_word = c.lw(hash_slot);
    let _ = call_full(c, LOBBY_LIST_SET_HASH, [list, hash_word, 0, 0, 0, 0, 0, 0])?;
    Ok(c.lw(list_slot))
}

// --- LobbyApi_DestroyList. ---------------------------------------------------------------------

/// `void LobbyApi_DestroyList(LobbyApi* api, int i, void* list)` (0x3e8688): for an index below 8
/// (unsigned 64-bit compare) and a non-null list (whole 64-bit compare), pop every entry off the
/// list's hash (remove it from `list`, free it), destroy the hash and `list`, clear slot `i`'s
/// notify callback and argument and, when the slot holds `list` (whole 64-bit compare of the
/// reloaded word), its hash and list words. Returns the old epilogue's `v0`: 0 out of range, 1
/// for a null list, else the sign-extended notify-slot address.
pub fn lobby_api_destroy_list(c: &mut Cpu, api: u32, index: u64, list: u64) -> R<u64> {
    if !(index < 8) {
        return Ok(0);
    }
    if list == 0 {
        return Ok(1);
    }
    let hash = call_full(c, LOBBY_LIST_GET_HASH, [list, 0, 0, 0, 0, 0, 0, 0])?;
    let base_list = api.wrapping_add(LOBBY_API_TABLES2);
    let base_notify = api.wrapping_add(LOBBY_API_TABLES + LOBBY_SLOT_NOTIFY);
    let base_arg = api.wrapping_add(LOBBY_API_TABLES + LOBBY_SLOT_ARG);
    loop {
        let popped = call_full(c, LOBBY_HASH_POP_ANY, [hash, 0, 0, 0, 0, 0, 0, 0])?;
        if popped == 0 {
            break;
        }
        c.g[A0][0] = list;
        if back_edge_unwinds(c, DESTROY_LIST_REMOVE_HEAD) {
            return Err(Unwound);
        }
        let removed = call_full(c, LOBBY_LIST_REMOVE, [list, popped, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, LOBBY_MEM_FREE, [removed, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let _ = call_full(c, LOBBY_HASH_DESTROY, [hash, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, LOBBY_LIST_DESTROY, [list, 0, 0, 0, 0, 0, 0, 0])?;
    let offset = (index as u32).wrapping_mul(LOBBY_SLOT_SIZE);
    let list_slot = base_list.wrapping_add(offset);
    let stored_list = c.lw(list_slot);
    let notify_slot = base_notify.wrapping_add(offset);
    let arg_slot = base_arg.wrapping_add(offset);
    if stored_list == list {
        c.sw(api.wrapping_add(LOBBY_API_TABLES).wrapping_add(offset), 0);
        c.sw(list_slot, 0);
    }
    c.sw(notify_slot, 0);
    c.sw(arg_slot, 0);
    Ok(sx(notify_slot))
}

// --- LobbyApi_ProcessPings. --------------------------------------------------------------------

/// `void LobbyApi_ProcessPings(api)` (0x3e7c40): for each reply on the ping channel, pop the
/// `'ping'` request with the reply's name and address and call its reply callback (when set) with
/// `api`, a `{0, 'ping', 0, text}` event (text fields: name, address, the reply's first word) and
/// the request's argument; then print that word into the slot 0 entries with that address and the
/// user-list entries with that name. Afterwards pop every request whose deadline has passed and
/// call its callback the same way with -1 as the third event word and 0 as the number.
///
/// Boundary: the frame is lent for the payload (to the tag readers), the name (to the string
/// compares) and the event and text records (to the reply callbacks, registered function
/// pointers).
pub fn lobby_api_process_pings(c: &mut Cpu, api: u32) -> R<()> {
    const PAYLOAD: u32 = 0x10;
    const NAME: u32 = 0x110;
    with_frame(c, 0x440, |c, frame| {
        loop {
            let ping = c.lw(api.wrapping_add(LOBBY_API_PING_CHAN)) as u32;
            let (word, reply) = proto_ping_reply(c, ping, 0x100)?;
            let Some(reply) = reply.filter(|_| word != 0) else {
                break;
            };
            if event_due(c) {
                deliver_event_here(c, 0x003e_7c88);
            }
            // The payload text, for the tag readers.
            let payload = frame.wrapping_add(PAYLOAD);
            let mut bytes = reply.payload.clone();
            if bytes.len() < 0x100 {
                bytes.push(0);
            }
            for (i, &byte) in bytes.iter().enumerate() {
                c.sb(payload.wrapping_add(i as u32), byte.into());
            }
            let found = tag_field_find(c, payload, KEY_ADDRESS);
            let addr = tag_field_get_address(c, found, sx(reply.header[1]));
            let found = tag_field_find(c, payload, KEY_NAME);
            let name = string_value(c, found, 0x20, DEFAULT_NAME);
            let name_at = frame.wrapping_add(NAME);
            for (i, &byte) in name.bytes.iter().enumerate() {
                c.sb(name_at.wrapping_add(i as u32), byte.into());
            }
            let popped = pop_ping_request(c, api, None, sx(name_at), addr, 0)?;
            if let Some(request) = popped.filter(|request| request.callback() != 0) {
                let mut text = TagRecord::new(0x200);
                text.set_string(c, sx(KEY_NAME), sx(name_at))?;
                text.set_number(c, sx(KEY_ADDR_NUMBER), sx(request.address()))?;
                text.set_number(c, sx(KEY_HEADER_NUMBER), sx(reply.header[0]))?;
                reply_callback(c, api, frame, &request, 0, &text)?;
            }
            refresh_entries(c, api, addr, reply.header[0], name_at)?;
        }
        // The requests whose deadline has passed.
        let aries = c.lw(api.wrapping_add(LOBBY_API_ARIES));
        let now = call_full(c, PROTO_ARIES_TICK, [aries, 0, 0, 0, 0, 0, 0, 0])?;
        let name_at = frame.wrapping_add(NAME);
        loop {
            let popped = pop_ping_request(c, api, None, sx(name_at), u64::MAX, now)?;
            let Some(request) = popped else {
                break;
            };
            if event_due(c) {
                deliver_event_here(c, 0x003e_7e98);
            }
            if request.callback() == 0 {
                continue;
            }
            let mut text = TagRecord::new(0x200);
            text.set_bytes(c, sx(KEY_NAME), request.name())?;
            text.set_number(c, sx(KEY_ADDR_NUMBER), sx(request.address()))?;
            text.set_number(c, sx(KEY_HEADER_NUMBER), 0)?;
            reply_callback(c, api, frame, &request, 0xffff_ffff, &text)?;
        }
        Ok(())
    })
}

/// Call a ping request's reply callback with `{0, 'ping', number, text}` (lent in the frame) and
/// its argument.
fn reply_callback(
    c: &mut Cpu,
    api: u32,
    frame: u32,
    request: &crate::lobbyapi_2::PingRequest,
    number: u32,
    text: &TagRecord,
) -> R<u64> {
    let event = frame.wrapping_add(0x180);
    let text_at = frame.wrapping_add(0x190);
    text.lend(c, text_at);
    c.sw(event, 0);
    c.sw(event.wrapping_add(4), TAG_PING as u64);
    c.sw(event.wrapping_add(8), number as u64);
    c.sw(event.wrapping_add(0xc), sx(text_at));
    call_full(
        c,
        request.callback(),
        [
            sx(api),
            sx(event),
            sx(request.callback_arg()),
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// Print `header` into the slot 0 entries whose address (`+0x64`) is `addr` and into the user-list
/// entries whose name (`+8`) matches `name_at` (case-insensitively), marking their lists dirty.
fn refresh_entries(c: &mut Cpu, api: u32, addr: u64, header: u32, name_at: u32) -> R<()> {
    if c.lw(api.wrapping_add(LOBBY_API_TABLES)) != 0 {
        let mut index = 0u32;
        loop {
            let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
            let entry = call_full(c, LOBBY_LIST_GET_AT, [list, sx(index), 0, 0, 0, 0, 0, 0])?;
            if entry == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_7d88);
            }
            let entry = entry as u32;
            if c.lw(entry.wrapping_add(0x64)) == addr {
                call_full(
                    c,
                    SPRINTF,
                    [
                        sx(entry.wrapping_add(0x5c)),
                        sx(ENTRY_FORMAT),
                        sx(header),
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
                let count = call_full(c, LOBBY_LIST_VISIBLE_COUNT, [list, 0, 0, 0, 0, 0, 0, 0])?;
                if (sx(index) as i64) < (count as i64) {
                    let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
                    call_full(c, LOBBY_LIST_MARK_DIRTY, [list, 1, 0, 0, 0, 0, 0, 0])?;
                }
            }
            index += 1;
        }
    }
    if c.lw(api.wrapping_add(LOBBY_API_USER_HASH)) != 0 {
        let mut index = 0u32;
        loop {
            let list = c.lw(api.wrapping_add(LOBBY_API_USER_LIST));
            let entry = call_full(c, LOBBY_LIST_GET_AT, [list, sx(index), 0, 0, 0, 0, 0, 0])?;
            if entry == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_7df8);
            }
            let entry = entry as u32;
            let differs = call_full(
                c,
                STR_CASE_CMP,
                [sx(entry.wrapping_add(8)), sx(name_at), 0, 0, 0, 0, 0, 0],
            )?;
            if differs == 0 {
                call_full(
                    c,
                    SPRINTF,
                    [
                        sx(entry.wrapping_add(0x28)),
                        sx(ENTRY_FORMAT),
                        sx(header),
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let list = c.lw(api.wrapping_add(LOBBY_API_USER_LIST));
                call_full(c, LOBBY_LIST_MARK_DIRTY, [list, 1, 0, 0, 0, 0, 0, 0])?;
            }
            index += 1;
        }
    }
    Ok(())
}

// --- LobbyApi_Connect. -------------------------------------------------------------------------

/// `int LobbyApi_Connect(api, host, port, a3, t0)` (0x3e8260): remember `host`/`port` at
/// `+0x3b4`/`+0x3b0`, flush the queue, clear `+0x50c`, reset the server ping and queue a `'skey'`
/// request (`a3`, `t0`); then reconnect ProtoAries to the peer, send the tag buffer as an `'@dir'`
/// packet, enter `'rdir'` with a deadline 120000 ticks out and clear the byte at `+0x3b8`.
/// Returns 0, -1 when the request cannot be queued.
///
/// Boundary: the copied login tag is lent in the frame to the one `ProtoAriesSend`.
pub fn lobby_api_connect(c: &mut Cpu, api: u64, host: u64, port: u64, a3: u64, t0: u64) -> R<u64> {
    let api32 = api as u32;
    with_frame(c, 0x140, |c, frame| {
        c.sw(api32.wrapping_add(LOBBY_API_PEER_HOST), host);
        c.sw(api32.wrapping_add(LOBBY_API_PEER_PORT), port);
        call_full(c, LOBBY_API_FLUSH_REQUESTS, [api, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(api32.wrapping_add(LOBBY_API_CONNECT_WORD), 0);
        call_full(
            c,
            LOBBY_API_RESET_SERVER_PING_CALL,
            [api, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let queued = call_full(
            c,
            LOBBY_API_ADD_REQUEST,
            [api, TAG_SKEY, a3, t0, 0, 0, 0, 0],
        )?;
        if queued == 0 {
            return Ok(u64::MAX);
        }
        let aries = c.lw(api32.wrapping_add(LOBBY_API_ARIES));
        call_full(c, PROTO_ARIES_UNCONNECT, [aries, 0, 0, 0, 0, 0, 0, 0])?;
        let host = c.lw(api32.wrapping_add(LOBBY_API_PEER_HOST));
        let port = c.lw(api32.wrapping_add(LOBBY_API_PEER_PORT));
        let aries = c.lw(api32.wrapping_add(LOBBY_API_ARIES));
        call_full(c, PROTO_ARIES_CONNECT, [aries, host, port, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            LOBBY_API_DEBUG_PRINTF,
            [api, sx(CONNECT_FORMAT), host, port, 0, 0, 0, 0],
        )?;
        let login = strnzcpy_value(c, 0x100, api32.wrapping_add(LOBBY_API_TAG_BUF));
        for (i, &byte) in login.iter().enumerate() {
            c.sb(frame.wrapping_add(i as u32), byte.into());
        }
        let aries = c.lw(api32.wrapping_add(LOBBY_API_ARIES));
        call_full(
            c,
            PROTO_ARIES_SEND,
            [aries, TAG_AT_DIR, 0, sx(frame), u64::MAX, 0, 0, 0],
        )?;
        c.sw(api32.wrapping_add(LOBBY_API_STATE_TAG), STATE_REDIR as u64);
        let aries = c.lw(api32.wrapping_add(LOBBY_API_ARIES));
        let tick = call_full(c, PROTO_ARIES_TICK, [aries, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(
            api32.wrapping_add(LOBBY_API_TICK),
            sx((tick as u32).wrapping_add(120_000)),
        );
        let aries = c.lw(api32.wrapping_add(LOBBY_API_ARIES));
        let tick = call_full(c, PROTO_ARIES_TICK, [aries, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(api32.wrapping_add(LOBBY_API_TICK2), tick);
        c.sb(api32.wrapping_add(LOBBY_API_CONNECTED), 0);
        Ok(0)
    })
}

// --- LobbyApi_SelectList. ----------------------------------------------------------------------

/// `void* LobbyApi_SelectList(api, i, select)` (0x3e8368): for slot `i` (0-7; slots 0-2 have
/// names): with `select` set and no hash yet, create its hash and list; with it clear and a hash
/// present, empty and destroy them. After either change, unless the state is `'offl'`, `'rdir'` or
/// `'conn'`, announce a named slot in a `'sele'` packet. Returns the slot's list word, 0 for `i` of
/// 8 or more.
///
/// Boundary: the `'sele'` packet text is lent in the frame to the one `ProtoAriesSend`.
pub fn lobby_api_select_list(c: &mut Cpu, api: u64, index: u64, select: u64) -> R<u64> {
    if index >= 8 {
        return Ok(0);
    }
    let api32 = api as u32;
    with_frame(c, 0x180, |c, frame| {
        // The slot's name: seven bytes of the lobby string table; the slots after the third are
        // unnamed.
        let name: Vec<u8> = match SLOT_NAMES.get(index as usize) {
            Some(&at) => (0..7).map(|i| c.lbu(at + i) as u8).collect(),
            None => vec![0],
        };
        let hashes = api32.wrapping_add(LOBBY_API_TABLES);
        let lists = api32.wrapping_add(LOBBY_API_TABLES2);
        let slot = (index as u32).wrapping_mul(LOBBY_SLOT_SIZE);
        if select != 0 {
            if c.lw(hashes.wrapping_add(slot)) == 0 {
                let hash = call_full(c, LOBBY_HASH_CREATE, [0x3e8, 0x7d0, 0, 0, 0, 0, 0, 0])?;
                c.sw(hashes.wrapping_add(slot), hash);
                let list = call_full(c, LOBBY_LIST_CREATE, [0x64, 0x64, 0, 0, 0, 0, 0, 0])?;
                c.sw(lists.wrapping_add(slot), list);
                announce_slot(c, api32, frame, &name, SELECT_SUFFIX)?;
            }
        } else if c.lw(hashes.wrapping_add(slot)) != 0 {
            let list_at = lists.wrapping_add(slot);
            loop {
                let hash = c.lw(hashes.wrapping_add(slot));
                let popped = call_full(c, LOBBY_HASH_POP_ANY, [hash, 0, 0, 0, 0, 0, 0, 0])?;
                if popped == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003e_84d0);
                }
                let list = c.lw(list_at);
                let removed = call_full(c, LOBBY_LIST_REMOVE, [list, popped, 0, 0, 0, 0, 0, 0])?;
                call_full(c, LOBBY_MEM_FREE, [removed, 0, 0, 0, 0, 0, 0, 0])?;
            }
            let hash = c.lw(hashes.wrapping_add(slot));
            call_full(c, LOBBY_HASH_DESTROY, [hash, 0, 0, 0, 0, 0, 0, 0])?;
            c.sw(hashes.wrapping_add(slot), 0);
            let list = c.lw(list_at);
            call_full(c, LOBBY_LIST_DESTROY, [list, 0, 0, 0, 0, 0, 0, 0])?;
            c.sw(list_at, 0);
            announce_slot(c, api32, frame, &name, DESELECT_SUFFIX)?;
        }
        Ok(c.lw(lists.wrapping_add(slot)))
    })
}

/// Send the `'sele'` packet `name` + `suffix` for a slot change, unless the state is `'offl'`,
/// `'rdir'` or `'conn'` or the slot has no name.
fn announce_slot(c: &mut Cpu, api: u32, frame: u32, name: &[u8], suffix: u32) -> R<()> {
    let state = c.lw(api.wrapping_add(LOBBY_API_STATE_TAG)) as u32;
    if matches!(state, STATE_OFFLINE | STATE_REDIR | STATE_CONNECTING) {
        return Ok(());
    }
    let Some(&first) = name.first().filter(|&&byte| byte != 0) else {
        return Ok(());
    };
    // The old `strcat` appended after the first NUL of the seven copied bytes.
    let mut text = vec![first];
    text.extend(name[1..].iter().copied().take_while(|&byte| byte != 0));
    append_text(c, &mut text, suffix);
    write_text(c, frame, &text);
    let aries = c.lw(api.wrapping_add(LOBBY_API_ARIES));
    call_full(
        c,
        PROTO_ARIES_SEND,
        [aries, TAG_SELE, 0, sx(frame), u64::MAX, 0, 0, 0],
    )?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_api_process_pings(c: &mut Cpu) {
    if c.pc != PROCESS_PINGS_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, PROCESS_PINGS_ENTRY, PROCESS_PINGS_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = lobby_api_process_pings(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_lobby_api_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_connect(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_lobby_api_select_list(c: &mut Cpu) {
    if c.pc != SELECT_LIST_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, SELECT_LIST_ENTRY, SELECT_LIST_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = lobby_api_select_list(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_api_reset_server_ping(c: &mut Cpu) {
    let v = lobby_api_reset_server_ping(c, arg(c, 0));
    c.g[V0][0] = v;
    c.pc = c.g[RA][0] as u32;
}

fn a_lobby_api_terminate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_terminate(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_api_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_create(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_api_reset(c: &mut Cpu) {
    if c.pc != RESET_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, RESET_ENTRY, RESET_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = lobby_api_reset(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_api_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_destroy(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_api_set_callback(c: &mut Cpu) {
    let base = lobby_api_set_callback(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    c.g[V0][0] = sx(base);
    c.pc = c.g[RA][0] as u32;
}

fn a_lobby_api_create_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_create_list(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_lobby_api_destroy_list(c: &mut Cpu) {
    if c.pc != DESTROY_LIST_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, DESTROY_LIST_ENTRY, DESTROY_LIST_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = lobby_api_destroy_list(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_7c40,
        a_lobby_api_process_pings,
        "LobbyApi_ProcessPings",
    ),
    (0x003e_8260, a_lobby_api_connect, "LobbyApi_Connect"),
    (0x003e_8368, a_lobby_api_select_list, "LobbyApi_SelectList"),
    (
        0x003e_7f58,
        a_lobby_api_reset_server_ping,
        "LobbyApi_ResetServerPing",
    ),
    (0x003e_7f70, a_lobby_api_terminate, "LobbyApi_Terminate"),
    (0x003e_7ff0, a_lobby_api_create, "LobbyApi_Create"),
    (0x003e_80c0, a_lobby_api_reset, "LobbyApi_Reset"),
    (0x003e_81c8, a_lobby_api_destroy, "LobbyApi_Destroy"),
    (
        0x003e_8248,
        a_lobby_api_set_callback,
        "LobbyApi_SetCallback",
    ),
    (0x003e_85b0, a_lobby_api_create_list, "LobbyApi_CreateList"),
    (
        0x003e_8688,
        a_lobby_api_destroy_list,
        "LobbyApi_DestroyList",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyapi_3`).
    const GATE: u32 = DATA + 0x27e0;
    const MAGIC: u32 = 0x5e21_000f;

    // Fixture script/answer words: DATA + 0x10000 .. 0x10400.
    const RES: u32 = DATA + 0x10000;
    const POP_COUNTER: u32 = DATA + 0x10010;
    const POP_SCRIPT: u32 = DATA + 0x10040;
    const ANS_ALLOC: u32 = DATA + 0x10240;
    const ANS_STRCHR: u32 = DATA + 0x10248;
    const ANS_ARIES: u32 = DATA + 0x10250;
    const ANS_PING: u32 = DATA + 0x10258;
    const ANS_HASH: u32 = DATA + 0x10260;
    const ANS_LIST: u32 = DATA + 0x10268;
    const ANS_LISTREM: u32 = DATA + 0x10270;
    const ANS_FREE: u32 = DATA + 0x10278;
    const ANS_RESETPING: u32 = DATA + 0x10280;

    // Fixture objects: DATA + 0x15000 / 0x20000 .. 0x27000.
    const CB: u32 = DATA + 0x15000;
    const API: u32 = DATA + 0x20000;
    const ALLOC: u32 = DATA + 0x21000;
    const REQ0: u32 = DATA + 0x24000;
    const REQ1: u32 = DATA + 0x24080;
    const REQ2: u32 = DATA + 0x24100;
    const STR: u32 = DATA + 0x26000;

    // --- Gated fake callees. -------------------------------------------------------------------

    fn finish(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn ans_zero(_c: &mut Cpu) -> u64 {
        0
    }
    fn ans_alloc(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_ALLOC)
    }
    fn ans_strchr(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_STRCHR)
    }
    fn ans_aries(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_ARIES)
    }
    fn ans_ping(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_PING)
    }
    fn ans_hash(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_HASH)
    }
    fn ans_list(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_LIST)
    }
    fn ans_listrem(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_LISTREM)
    }
    fn ans_free(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_FREE)
    }
    fn ans_resetping(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_RESETPING)
    }
    fn ans_pop(c: &mut Cpu) -> u64 {
        let n = c.bus.read32(POP_COUNTER);
        c.bus.write32(POP_COUNTER, n.wrapping_add(1));
        if n < 64 {
            c.bus.read64(POP_SCRIPT + 8 * n)
        } else {
            0
        }
    }

    // Words of the `Connect`/`SelectList`/`ProcessPings` fixtures: DATA + 0x12000...
    const FOLD_FLAG: u32 = DATA + 0x12000;
    const ANS_ADD: u32 = DATA + 0x12008;
    const ANS_TICK: u32 = DATA + 0x12010;
    const ANS_COUNT: u32 = DATA + 0x12018;
    const CNT_TICK: u32 = DATA + 0x12020;
    const CNT_GETAT: u32 = DATA + 0x12024;
    const CNT_STRCASE: u32 = DATA + 0x12028;
    const SCRIPT_GETAT: u32 = DATA + 0x12040;
    const SCRIPT_STRCASE: u32 = DATA + 0x12140;

    fn counted(c: &mut Cpu, counter: u32, script: u32, default: u64) -> u64 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        if n < 16 {
            c.bus.read64(script + 8 * n)
        } else {
            default
        }
    }
    fn ans_add(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_ADD)
    }
    fn ans_tick(c: &mut Cpu) -> u64 {
        let n = c.bus.read32(CNT_TICK);
        c.bus.write32(CNT_TICK, n.wrapping_add(1));
        c.bus.read64(ANS_TICK).wrapping_add(7 * n as u64)
    }
    fn ans_count(c: &mut Cpu) -> u64 {
        c.bus.read64(ANS_COUNT)
    }
    fn ans_getat(c: &mut Cpu) -> u64 {
        counted(c, CNT_GETAT, SCRIPT_GETAT, 0)
    }
    fn ans_strcase(c: &mut Cpu) -> u64 {
        counted(c, CNT_STRCASE, SCRIPT_STRCASE, 1)
    }

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, $ans:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                let v = $ans(c);
                finish(c, v);
            }
        };
    }

    gated_fake!(fake_3e7f58, s14, f_003e7f58__generated, ans_resetping);
    gated_fake!(fake_3f5738, s14, f_003f5738__generated, ans_zero);
    gated_fake!(fake_3ee480, s14, f_003ee480__generated, ans_listrem);
    gated_fake!(fake_259210, s06, f_00259210__generated, ans_free);
    gated_fake!(fake_3ee9a0, s14, f_003ee9a0__generated, ans_pop);
    gated_fake!(fake_3ee820, s14, f_003ee820__generated, ans_zero);
    gated_fake!(fake_3ee260, s14, f_003ee260__generated, ans_zero);
    gated_fake!(fake_3e73e0, s14, f_003e73e0__generated, ans_zero);
    gated_fake!(fake_3f55b8, s14, f_003f55b8__generated, ans_zero);
    gated_fake!(fake_2591e8, s06, f_002591e8__generated, ans_alloc);
    gated_fake!(fake_416210, s15, f_00416210__generated, ans_zero);
    gated_fake!(fake_416404, s15, f_00416404__generated, ans_strchr);
    /// A tag function the typed side folds into Rust: with `FOLD_FLAG` set the old body runs the
    /// real thing (its calls are not compared), else it answers 0 like the other fakes.
    macro_rules! folding_fake {
        ($name:ident, $module:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                if c.bus.read32(FOLD_FLAG) != 0 {
                    fakes::fold(c, ssx3_ee::$module::$gen);
                } else {
                    finish(c, 0);
                }
            }
        };
    }

    folding_fake!(fake_3ebb60, s14, f_003ebb60__generated);
    folding_fake!(fake_3ec180, s14, f_003ec180__generated);
    folding_fake!(fake_3eb6d8, s14, f_003eb6d8__generated);
    folding_fake!(fake_3ecff8, s14, f_003ecff8__generated);
    folding_fake!(fake_3ed378, s14, f_003ed378__generated);
    folding_fake!(fake_3ebe40, s14, f_003ebe40__generated);
    folding_fake!(fake_3e7500, s14, f_003e7500__generated);
    folding_fake!(fake_3e7918, s14, f_003e7918__generated);
    folding_fake!(fake_4162d0, s15, f_004162d0__generated);

    gated_fake!(fake_3e7ac0, s14, f_003e7ac0__generated, ans_zero);
    gated_fake!(fake_3e7718, s14, f_003e7718__generated, ans_add);
    gated_fake!(fake_3e76a8, s14, f_003e76a8__generated, ans_zero);
    gated_fake!(fake_3f5638, s14, f_003f5638__generated, ans_zero);
    gated_fake!(fake_3f5910, s14, f_003f5910__generated, ans_zero);
    gated_fake!(fake_3f5d88, s14, f_003f5d88__generated, ans_tick);
    gated_fake!(fake_3ee560, s14, f_003ee560__generated, ans_getat);
    gated_fake!(fake_3ee558, s14, f_003ee558__generated, ans_count);
    gated_fake!(fake_3ee600, s14, f_003ee600__generated, ans_zero);
    gated_fake!(fake_41aa88, s15, f_0041aa88__generated, ans_strcase);
    gated_fake!(fake_417828, s15, f_00417828__generated, ans_zero);
    gated_fake!(fake_3f5478, s14, f_003f5478__generated, ans_aries);
    gated_fake!(fake_3e7340, s14, f_003e7340__generated, ans_ping);
    gated_fake!(fake_3e80c0, s14, f_003e80c0__generated, ans_zero);
    gated_fake!(fake_3ee778, s14, f_003ee778__generated, ans_hash);
    gated_fake!(fake_3ee1e8, s14, f_003ee1e8__generated, ans_list);
    gated_fake!(fake_3ee768, s14, f_003ee768__generated, ans_zero);
    gated_fake!(fake_3ee770, s14, f_003ee770__generated, ans_hash);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E7F58),
                fake_3e7f58,
                prev_cell(fake_3e7f58),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5738),
                fake_3f5738,
                prev_cell(fake_3f5738),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE480),
                fake_3ee480,
                prev_cell(fake_3ee480),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00259210),
                fake_259210,
                prev_cell(fake_259210),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE9A0),
                fake_3ee9a0,
                prev_cell(fake_3ee9a0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE820),
                fake_3ee820,
                prev_cell(fake_3ee820),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE260),
                fake_3ee260,
                prev_cell(fake_3ee260),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E73E0),
                fake_3e73e0,
                prev_cell(fake_3e73e0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F55B8),
                fake_3f55b8,
                prev_cell(fake_3f55b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002591E8),
                fake_2591e8,
                prev_cell(fake_2591e8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_416210,
                prev_cell(fake_416210),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416404),
                fake_416404,
                prev_cell(fake_416404),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EBB60),
                fake_3ebb60,
                prev_cell(fake_3ebb60),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EC180),
                fake_3ec180,
                prev_cell(fake_3ec180),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5478),
                fake_3f5478,
                prev_cell(fake_3f5478),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E7340),
                fake_3e7340,
                prev_cell(fake_3e7340),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E80C0),
                fake_3e80c0,
                prev_cell(fake_3e80c0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE778),
                fake_3ee778,
                prev_cell(fake_3ee778),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE1E8),
                fake_3ee1e8,
                prev_cell(fake_3ee1e8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE768),
                fake_3ee768,
                prev_cell(fake_3ee768),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE770),
                fake_3ee770,
                prev_cell(fake_3ee770),
            );
            macro_rules! hook_new {
                ($module:ident, $slot:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$module::$slot),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            hook_new!(s14, OVERRIDE_003EB6D8, fake_3eb6d8);
            hook_new!(s14, OVERRIDE_003ECFF8, fake_3ecff8);
            hook_new!(s14, OVERRIDE_003ED378, fake_3ed378);
            hook_new!(s14, OVERRIDE_003EBE40, fake_3ebe40);
            hook_new!(s14, OVERRIDE_003E7500, fake_3e7500);
            hook_new!(s14, OVERRIDE_003E7918, fake_3e7918);
            hook_new!(s15, OVERRIDE_004162D0, fake_4162d0);
            hook_new!(s14, OVERRIDE_003E7AC0, fake_3e7ac0);
            hook_new!(s14, OVERRIDE_003E7718, fake_3e7718);
            hook_new!(s14, OVERRIDE_003E76A8, fake_3e76a8);
            hook_new!(s14, OVERRIDE_003F5638, fake_3f5638);
            hook_new!(s14, OVERRIDE_003F5910, fake_3f5910);
            hook_new!(s14, OVERRIDE_003F5D88, fake_3f5d88);
            hook_new!(s14, OVERRIDE_003EE560, fake_3ee560);
            hook_new!(s14, OVERRIDE_003EE558, fake_3ee558);
            hook_new!(s14, OVERRIDE_003EE600, fake_3ee600);
            hook_new!(s15, OVERRIDE_0041AA88, fake_41aa88);
            hook_new!(s15, OVERRIDE_00417828, fake_417828);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RES, 0);
            c.bus.write32(FOLD_FLAG, 0);
            for counter in [POP_COUNTER, CNT_TICK, CNT_GETAT, CNT_STRCASE] {
                c.bus.write32(counter, 0);
            }
            fix(c, &mut r, seed);
        });
    }

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    // --- LobbyApi_ResetServerPing. -------------------------------------------------------------
    // Branches: leaf, no calls; all three server-ping words written around a prefilled object.

    v0_pair!(
        old_reset_ping,
        new_reset_ping,
        ssx3_ee::s14::f_003e7f58__generated,
        a_lobby_api_reset_server_ping
    );

    fn setup_reset_server_ping(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3e7f58, 0);
        c.pc = 0x003e_7f58;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        fill(c, &mut r, API, 0x40 / 4);
        c.g[A0][0] = sx(API);
    }

    #[test]
    fn lobby_api_reset_server_ping_boundary() {
        fakes::boundary_mapped(
            old_reset_ping,
            new_reset_ping,
            32,
            &setup_reset_server_ping,
            fakes::kernel_map,
            &[],
        );
    }

    // --- LobbyApi_Terminate. -------------------------------------------------------------------
    // Branches: callback null (v0 = 0x64690000); callback set (record built on stack and callback
    // called with api/event/term_arg/callback lanes; v0 is the callback's answer); state tag and
    // events OR with zero, low and high-word flags; reason full-width and sign/zero-extended.

    v0_pair!(
        old_terminate,
        new_terminate,
        ssx3_ee::s14::f_003e7f70__generated,
        a_lobby_api_terminate
    );

    fn setup_terminate(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, API, 0x560 / 4);
        let cb_word = match seed % 3 {
            0 => 0,
            1 => CB,
            _ => {
                if seed % 6 == 0 {
                    0xdead_beef
                } else {
                    CB
                }
            }
        };
        c.bus.write32(API.wrapping_add(LOBBY_API_TERM_CB), cb_word);
        c.bus
            .write32(API.wrapping_add(LOBBY_API_TERM_ARG), r.next_u32());
        let api_arg = match seed % 3 {
            0 => sx(API) as u64,
            1 => 0x0000_0001_0000_0000 | sx(API) as u64,
            _ => 0xffff_ffff_0000_0000 | sx(API) as u64,
        };
        let reason = match seed % 4 {
            0 => 0,
            1 => r.next_u32() as u64,
            2 => 0x0000_0001_0000_0000 | r.next_u32() as u64,
            _ => rand64(r),
        };
        let flags = match (seed / 4) % 5 {
            0 => 0,
            1 => r.next_u32() as u64,
            2 => 0x0000_0001_0000_0000 | r.next_u32() as u64,
            3 => u64::MAX,
            _ => rand64(r),
        };
        c.g[A0][0] = api_arg;
        c.g[A1][0] = reason;
        c.g[A2][0] = flags;
        c.g[A3][0] = rand64(r);
    }

    #[test]
    fn lobby_api_terminate_boundary() {
        run(
            old_terminate,
            new_terminate,
            0x003e_7f70,
            64,
            setup_terminate,
        );
    }

    // --- LobbyApi_Create. ----------------------------------------------------------------------
    // Branches: allocation null (returns 0, no stores), non-null with whole-register high bits;
    // params null (skips tag copy), non-null with strchr found (Strnzcpy branch) and not found
    // (TagFieldSetString branch, including high-word-only strchr and params lanes); debug/aries/
    // ping words stored; reset called with the full allocation result; returns the allocation
    // pointer whole 64 bits.

    v0_pair!(
        old_create,
        new_create,
        ssx3_ee::s14::f_003e7ff0__generated,
        a_lobby_api_create
    );

    fn setup_create(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, ALLOC, 0x560 / 4);
        fill(c, r, STR, 0x40 / 4);
        let params = match seed % 4 {
            0 => 0,
            1 => sx(STR) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => 0x0000_0001_0000_0000 | sx(STR) as u64,
        };
        let alloc = match (seed / 4) % 4 {
            0 => 0,
            1 => sx(ALLOC) as u64,
            2 => 0x0000_0001_0000_0000 | sx(ALLOC) as u64,
            _ => 0xffff_ffff_0000_0000 | sx(ALLOC) as u64,
        };
        let strchr = match (seed / 16) % 4 {
            0 => 0,
            1 => sx(STR + 4) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => rand64(r) | 1,
        };
        let aries = match (seed / 8) % 4 {
            0 => 0,
            1 => sx(API + 0x100) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => 0xffff_ffff_0000_0000 | sx(API + 0x120) as u64,
        };
        let ping = match (seed / 32) % 4 {
            0 => 0,
            1 => sx(API + 0x140) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => rand64(r),
        };
        c.bus.write64(ANS_ALLOC, alloc);
        c.bus.write64(ANS_STRCHR, strchr);
        c.bus.write64(ANS_ARIES, aries);
        c.bus.write64(ANS_PING, ping);
        c.g[A0][0] = params;
        c.g[A1][0] = rand64(r);
        c.g[A2][0] = rand64(r);
        c.g[A3][0] = rand64(r);
    }

    #[test]
    fn lobby_api_create_boundary() {
        run(old_create, new_create, 0x003e_7ff0, 128, setup_create);
    }

    // --- LobbyApi_Reset. -----------------------------------------------------------------------
    // Branches: every combination of empty/non-empty slot masks (none, all, alternating, hashed),
    // empty and multi-entry hash pops (scripted full-width nonzero entries including high-only
    // values, ending in zero), null/non-null list slots, request queue empty and chains of 1..3
    // nodes, full-width aries/api lanes, final ResetServerPing return value.

    v0_pair!(
        old_reset,
        new_reset,
        ssx3_ee::s14::f_003e80c0__generated,
        a_lobby_api_reset
    );

    fn setup_reset(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, API, 0x560 / 4);
        fill(c, r, REQ0, 0x48 / 4);
        fill(c, r, REQ1, 0x48 / 4);
        fill(c, r, REQ2, 0x48 / 4);
        let mask: u32 = match seed % 5 {
            0 => 0,
            1 => 0xff,
            2 => 0x55,
            3 => 0xaa,
            _ => seed.wrapping_mul(37) & 0xff,
        };
        for i in 0..8u32 {
            let slot = API
                .wrapping_add(LOBBY_API_TABLES)
                .wrapping_add(i.wrapping_mul(LOBBY_SLOT_SIZE));
            let present = (mask >> i) & 1 != 0;
            c.bus
                .write32(slot, if present { r.next_u32() | 1 } else { 0 });
            c.bus.write32(
                slot.wrapping_add(LOBBY_SLOT_LIST),
                if (seed + i) % 3 == 0 { 0 } else { r.next_u32() },
            );
        }
        let len = seed % 4;
        c.bus.write32(
            API.wrapping_add(LOBBY_API_REQUESTS),
            if len == 0 { 0 } else { REQ0 },
        );
        for (k, node) in [REQ0, REQ1, REQ2].iter().enumerate() {
            let next = if (k as u32) + 1 < len {
                [REQ0, REQ1, REQ2][k + 1]
            } else {
                0
            };
            c.bus.write32((*node).wrapping_add(LOBBY_REQ_NEXT), next);
        }
        c.bus.write32(POP_COUNTER, 0);
        for k in 0..64u32 {
            let v = if (k + seed) % 4 == 0 {
                0
            } else {
                let low = if k % 8 == 3 {
                    0
                } else {
                    (r.next_u32() as u64) | 1
                };
                0x0000_0001_0000_0000u64 | low
            };
            c.bus.write64(POP_SCRIPT + 8 * k, v);
        }
        let resetping = match seed % 4 {
            0 => 0,
            1 => sx(API + 0x200) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => rand64(r),
        };
        let listrem = match (seed / 4) % 4 {
            0 => 0,
            1 => sx(API + 0x240) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => rand64(r),
        };
        c.bus.write64(ANS_RESETPING, resetping);
        c.bus.write64(ANS_LISTREM, listrem);
        let api_arg = match seed % 3 {
            0 => sx(API) as u64,
            1 => 0x0000_0001_0000_0000 | sx(API) as u64,
            _ => 0xffff_ffff_0000_0000 | sx(API) as u64,
        };
        c.g[A0][0] = api_arg;
        c.g[A1][0] = rand64(r);
        c.g[A2][0] = rand64(r);
        c.g[A3][0] = rand64(r);
    }

    #[test]
    fn lobby_api_reset_boundary() {
        run(old_reset, new_reset, 0x003e_80c0, 96, setup_reset);
    }

    // --- LobbyApi_Destroy. ---------------------------------------------------------------------
    // Branches: Reset called; every slot hash zero/non-zero pattern; each non-empty slot destroys
    // its hash then reloads and destroys its list; ping/aries full-width words; final MemFree's
    // full-width answer returned (also the leftover v0); event loop check not due at 60 Hz.

    v0_pair!(
        old_destroy,
        new_destroy,
        ssx3_ee::s14::f_003e81c8__generated,
        a_lobby_api_destroy
    );

    fn setup_destroy(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, API, 0x560 / 4);
        let mask: u32 = match seed % 4 {
            0 => 0,
            1 => 0xff,
            2 => 0x5a,
            _ => seed.wrapping_mul(23) & 0xff,
        };
        for i in 0..8u32 {
            let slot = API
                .wrapping_add(LOBBY_API_TABLES)
                .wrapping_add(i.wrapping_mul(LOBBY_SLOT_SIZE));
            let present = (mask >> i) & 1 != 0;
            c.bus
                .write32(slot, if present { r.next_u32() | 1 } else { 0 });
            c.bus.write32(
                slot.wrapping_add(LOBBY_SLOT_LIST),
                if (seed + i) % 4 == 0 { 0 } else { r.next_u32() },
            );
        }
        let free = match seed % 4 {
            0 => 0,
            1 => sx(API + 0x180) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => rand64(r),
        };
        c.bus.write64(ANS_FREE, free);
        let api_arg = match seed % 3 {
            0 => sx(API) as u64,
            1 => 0x0000_0001_0000_0000 | sx(API) as u64,
            _ => 0xffff_ffff_0000_0000 | sx(API) as u64,
        };
        c.g[A0][0] = api_arg;
        c.g[A1][0] = rand64(r);
        c.g[A2][0] = rand64(r);
        c.g[A3][0] = rand64(r);
    }

    #[test]
    fn lobby_api_destroy_boundary() {
        run(old_destroy, new_destroy, 0x003e_81c8, 64, setup_destroy);
    }

    // --- LobbyApi_SetCallback. -----------------------------------------------------------------
    // Branches: leaf, no calls; index 0..7, 0x20 and 0xffffffff (wrapping address), high-word-only
    // bits in a1 ignored (32-bit shift), full random func/arg stored low, v0 slot base.

    v0_pair!(
        old_set_callback,
        new_set_callback,
        ssx3_ee::s14::f_003e8248__generated,
        a_lobby_api_set_callback
    );

    fn setup_set_callback(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3e8248, 0);
        c.pc = 0x003e_8248;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        fill(c, &mut r, API, 0x800 / 4);
        let idx = [0u32, 1, 2, 3, 4, 5, 6, 7, 0x20, 0xffff_ffff][(seed % 10) as usize];
        let idx_full: u64 = if seed % 7 == 0 {
            0x0000_0007_0000_0000u64 | idx as u64
        } else {
            idx as u64
        };
        c.g[A0][0] = sx(API);
        c.g[A1][0] = idx_full;
        c.g[A2][0] = rand64(&mut r);
        c.g[A3][0] = rand64(&mut r);
    }

    #[test]
    fn lobby_api_set_callback_boundary() {
        fakes::boundary_mapped(
            old_set_callback,
            new_set_callback,
            40,
            &setup_set_callback,
            fakes::kernel_map,
            &[],
        );
    }

    // --- LobbyApi_CreateList. ------------------------------------------------------------------
    // Branches: index in range 0..7 and out of range (8, 0xffffffffffffffff, high-word-only 1),
    // notify/arg full-width stored low and forwarded to HashCreate, full-width hash/list answers
    // (zero, canonical, high-word-only, high bits set), list reloaded after ListSetHash and
    // returned sign-extended.

    v0_pair!(
        old_create_list,
        new_create_list,
        ssx3_ee::s14::f_003e85b0__generated,
        a_lobby_api_create_list
    );

    fn setup_create_list(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, API, 0x800 / 4);
        let index: u64 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 7,
            4 => 8,
            5 => 0x0000_0001_0000_0001,
            6 => 0xffff_ffff_ffff_ffff,
            _ => (r.next_u32() as u64) | 8,
        };
        let notify = rand64(r);
        let arg = rand64(r);
        let hash = match (seed / 8) % 4 {
            0 => 0,
            1 => sx(API + 0x100) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => 0xffff_ffff_0000_0000 | sx(API + 0x120) as u64,
        };
        let list = match (seed / 32) % 5 {
            0 => 0,
            1 => sx(API + 0x140) as u64,
            2 => 0x0000_0001_0000_0000,
            3 => 0xffff_ffff_0000_0000 | sx(API + 0x160) as u64,
            _ => ((r.next_u32() as u64) << 32) | sx(API + 0x180) as u64,
        };
        c.bus.write64(ANS_HASH, hash);
        c.bus.write64(ANS_LIST, list);
        c.g[A0][0] = sx(API);
        c.g[A1][0] = index;
        c.g[A2][0] = notify;
        c.g[A3][0] = arg;
    }

    #[test]
    fn lobby_api_create_list_boundary() {
        run(
            old_create_list,
            new_create_list,
            0x003e_85b0,
            160,
            setup_create_list,
        );
    }

    // --- LobbyApi_DestroyList. -----------------------------------------------------------------
    // Branches: index out of range (returns 0), in range with list 0 (returns 1), in-range list
    // matching the reloaded slot word (clear hash/list/notify/arg), mismatching (clear notify/arg
    // only), including high-word-only and sign-extended negative list values; hash pop script
    // ending in zero with full-width nonzero entries; GetHash/ListRemove/MemFree full-width values;
    // returns notify slot address.

    v0_pair!(
        old_destroy_list,
        new_destroy_list,
        ssx3_ee::s14::f_003e8688__generated,
        a_lobby_api_destroy_list
    );

    fn setup_destroy_list(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, API, 0x560 / 4);
        let index: u64 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 7,
            4 => 8,
            5 => 0x0000_0001_0000_0001,
            6 => 0xffff_ffff_ffff_ffff,
            _ => (r.next_u32() as u64) | 8,
        };
        let list: u64 = if index < 8 {
            let offset = (index as u32).wrapping_mul(LOBBY_SLOT_SIZE);
            let slot_list = API.wrapping_add(LOBBY_API_TABLES2).wrapping_add(offset);
            let slot_hash = API.wrapping_add(LOBBY_API_TABLES).wrapping_add(offset);
            c.bus.write32(slot_hash, r.next_u32() | 1);
            match (seed / 8) % 6 {
                0 => 0,
                1 => {
                    let p = API + 0x100 + 4 * (seed % 8);
                    c.bus.write32(slot_list, p);
                    sx(p) as u64
                }
                2 => {
                    let p = API + 0x100 + 4 * (seed % 8);
                    c.bus.write32(slot_list, p);
                    sx(p + 4) as u64
                }
                3 => {
                    c.bus.write32(slot_list, 0);
                    0x0000_0001_0000_0000
                }
                4 => {
                    c.bus.write32(slot_list, 0xffff_fff0);
                    0xffff_ffff_ffff_fff0
                }
                _ => {
                    let p = r.next_u32();
                    c.bus.write32(slot_list, p);
                    ((p as u64) << 32) | (p.wrapping_add(1) as u64)
                }
            }
        } else {
            rand64(r)
        };
        c.bus.write32(POP_COUNTER, 0);
        for k in 0..64u32 {
            let v = if (k + seed) % 4 == 0 {
                0
            } else {
                let low = if k % 8 == 3 {
                    0
                } else {
                    (r.next_u32() as u64) | 1
                };
                0x0000_0001_0000_0000u64 | low
            };
            c.bus.write64(POP_SCRIPT + 8 * k, v);
        }
        let hash = match seed % 4 {
            0 => 0,
            1 => sx(API + 0x200) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => rand64(r),
        };
        let listrem = match (seed / 4) % 4 {
            0 => 0,
            1 => sx(API + 0x240) as u64,
            2 => 0x0000_0001_0000_0000,
            _ => rand64(r),
        };
        let free = match seed % 3 {
            0 => 0,
            1 => sx(API + 0x280) as u64,
            _ => rand64(r),
        };
        c.bus.write64(ANS_HASH, hash);
        c.bus.write64(ANS_LISTREM, listrem);
        c.bus.write64(ANS_FREE, free);
        c.g[A0][0] = sx(API);
        c.g[A1][0] = index;
        c.g[A2][0] = list;
        c.g[A3][0] = rand64(r);
    }

    #[test]
    fn lobby_api_destroy_list_boundary() {
        run(
            old_destroy_list,
            new_destroy_list,
            0x003e_8688,
            96,
            setup_destroy_list,
        );
    }

    // --- LobbyApi_Connect. ---------------------------------------------------------------------
    // Branches: AddRequest refuses (-1: nothing after it) / queues; the tag buffer empty, short or
    // 0x100 bytes without a NUL (the copy cuts at 0xff); host/port/a3/t0 whole lanes and a
    // noncanonical api lane forwarded; the two ProtoAriesTick answers stored. The login tag is
    // copied natively on the typed side (`TagFieldStrnzcpy` is folded on the old side).

    v0_pair!(
        old_connect,
        new_connect,
        ssx3_ee::s14::f_003e8260__generated,
        a_lobby_api_connect
    );

    fn setup_connect(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(FOLD_FLAG, 1);
        fill(c, r, API, 0x560 / 4);
        let tag = API + LOBBY_API_TAG_BUF;
        match seed % 3 {
            0 => c.bus.write8(tag, 0),
            1 => {
                for i in 0..8u32 {
                    c.bus.write8(tag + i, b'a' + i as u8);
                }
                c.bus.write8(tag + 8, 0);
            }
            _ => {
                for i in 0..0x100u32 {
                    c.bus.write8(tag + i, 0x41 + (i % 26) as u8);
                }
            }
        }
        let queued = match seed % 4 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            _ => sx(API),
        };
        c.bus.write64(ANS_ADD, queued);
        c.bus.write64(ANS_TICK, rand64(r) >> (seed % 3 * 8));
        let api = if seed % 5 == 0 {
            0x0000_0003_0000_0000 | sx(API)
        } else {
            sx(API)
        };
        c.g[A0][0] = api;
        c.g[A1][0] = rand64(r);
        c.g[A2][0] = rand64(r);
        c.g[A3][0] = rand64(r);
        c.g[T0][0] = rand64(r);
    }

    #[test]
    fn lobby_api_connect_boundary() {
        run(old_connect, new_connect, 0x003e_8260, 48, setup_connect);
    }

    // --- LobbyApi_SelectList. ------------------------------------------------------------------
    // Branches: index >= 8 (also by a high lane only); select with a hash already there (nothing)
    // or none (create a hash and list); deselect with no hash (nothing) or a hash (pop loop with
    // 0..2 entries, destroy both); every state (`offl`, `rdir`, `conn`, other) with named and
    // unnamed slots (0-2 named by the string table, 3-7 unnamed, a named slot with an empty
    // name); the returned list word.

    v0_pair!(
        old_select_list,
        new_select_list,
        ssx3_ee::s14::f_003e8368__generated,
        a_lobby_api_select_list
    );

    fn put_str(c: &mut Cpu, at: u32, text: &str) {
        for (i, b) in text.bytes().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + text.len() as u32, 0);
    }

    fn setup_select_list(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(FOLD_FLAG, 1);
        fill(c, r, API, 0x560 / 4);
        for (at, text) in [
            (0x004a_48b0u32, "rooms"),
            (0x004a_48b8, if seed % 7 == 0 { "" } else { "users" }),
            (0x004a_48c0, "stats"),
            (0x004a_48c8, "+on"),
            (0x004a_48d0, "+off"),
        ] {
            put_str(c, at, text);
        }
        let index = match seed % 11 {
            n @ 0..=7 => n as u64,
            8 => 8,
            9 => 0x0000_0001_0000_0003,
            _ => u64::MAX,
        };
        let select = match (seed / 11) % 3 {
            0 => 0,
            1 => 1,
            _ => 0x0000_0002_0000_0000,
        };
        let slot = API + 0x310 + (index as u32 % 8) * LOBBY_SLOT_SIZE;
        let hash = if (seed / 33) % 2 == 0 {
            0
        } else {
            0x1111_0000 + seed
        };
        c.bus.write32(slot, hash);
        c.bus
            .write32(slot + 4, if (seed / 66) % 2 == 0 { 0 } else { 0x2222_0000 });
        let state =
            [STATE_OFFLINE, STATE_REDIR, STATE_CONNECTING, 0x6964_6c65][(seed / 7) as usize % 4];
        c.bus.write32(API + LOBBY_API_STATE_TAG, state);
        for k in 0..64u32 {
            let v = if k % 3 == (seed % 3) {
                0
            } else {
                0x0000_0001_0000_0000 | (r.next_u32() as u64 | 1)
            };
            c.bus.write64(POP_SCRIPT + 8 * k, v);
        }
        c.bus.write64(ANS_HASH, 0x3333_0000 + seed as u64);
        c.bus.write64(ANS_LIST, 0x4444_0000 + seed as u64);
        c.bus.write64(ANS_LISTREM, rand64(r));
        c.bus.write64(ANS_FREE, rand64(r));
        c.g[A0][0] = sx(API);
        c.g[A1][0] = index;
        c.g[A2][0] = select;
        c.g[A3][0] = rand64(r);
    }

    #[test]
    fn lobby_api_select_list_boundary() {
        run(
            old_select_list,
            new_select_list,
            0x003e_8368,
            264,
            setup_select_list,
        );
    }

    // --- LobbyApi_ProcessPings. ----------------------------------------------------------------
    // One queued reply per run (`PING_FLAG` set, so the re-arm tail of `ProtoPingResponse` is
    // covered by its own test). Branches: the payload carries or lacks the `addr` and `name`
    // fields (the header's second word and the default name are used instead); the popped request
    // matches or not and has a callback or not; slot 0 and the user list present or not, entries
    // with and without the reply's address / name, visible count above and below the index; then
    // one expired and one live `'ping'` request, with and without callbacks. Folded on the old
    // side: `ProtoPingResponse`, `LobbyApi_PopPingRequest` and the tag readers and writers, whose
    // calls (and the `strcmp`/`Lobby_MemFree` calls the typed pop makes itself) are dropped.

    fn pings_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0025_9210 | 0x0041_65a8 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn old_process_pings(c: &mut Cpu) {
        ssx3_ee::s14::f_003e7c40__generated(c);
    }

    const PING: u32 = DATA + 0x28000;
    const PBUF: u32 = DATA + 0x28200;
    const NODE0: u32 = DATA + 0x28800;
    const NODE1: u32 = DATA + 0x28900;
    const ENTRY0: u32 = DATA + 0x29000;
    const ENTRY1: u32 = DATA + 0x29200;
    const USER0: u32 = DATA + 0x29400;
    const USER1: u32 = DATA + 0x29600;

    fn put_node(
        c: &mut Cpu,
        at: u32,
        addr: u32,
        deadline: u32,
        name: &str,
        cb: u32,
        arg: u32,
        next: u32,
    ) {
        c.bus.write32(at + 4, 0x7069_6e67);
        c.bus.write32(at + 8, addr);
        c.bus.write32(at + 0xc, deadline);
        put_str(c, at + 0x18, name);
        c.bus.write32(at + 0x38, cb);
        c.bus.write32(at + 0x3c, arg);
        c.bus.write32(at + 0x40, next);
    }

    fn setup_process_pings(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(FOLD_FLAG, 1);
        fill(c, r, API, 0x560 / 4);
        for (at, text) in [
            (0x004a_4878u32, "addr"),
            (0x004a_4880, "name"),
            (0x004a_4888, "?"),
            (0x004a_4890, "p"),
            (0x004a_4898, "w"),
            (0x004a_48a0, "%d"),
        ] {
            put_str(c, at, text);
        }
        let has_addr = seed % 2 == 0;
        let has_name = (seed / 2) % 2 == 0;
        let header1 = 0x0a00_0000 | (r.next_u32() & 0xffff);
        let wire_addr = 0x0302_0100u32;
        let addr = if has_addr { wire_addr } else { header1 };
        let name = if has_name { "bob" } else { "?" };
        let mut text = String::new();
        if has_addr {
            text.push_str("addr=3.2.1.0 ");
        }
        if has_name {
            text.push_str("name=bob");
        }
        // The reply: header (word 0 nonzero) and the payload, NUL-terminated.
        c.bus.write32(PBUF, r.next_u32() | 1);
        c.bus.write32(PBUF + 4, header1);
        c.bus.write32(PBUF + 8, r.next_u32());
        c.bus.write32(PBUF + 12, r.next_u32());
        put_str(c, PBUF + 0x10, &text);
        c.bus.write32(PING, 0x10 + text.len() as u32 + 1);
        c.bus.write32(PING + 4, 1);
        c.bus.write32(PING + 8, r.next_u32());
        c.bus.write32(PING + 0x10, PBUF);
        c.bus.write32(API + LOBBY_API_ARIES, 0x5000_0000);
        c.bus.write32(API + LOBBY_API_PING_CHAN, PING);
        // The queue: a request for the reply (or not), then a live or expired one.
        let matching = (seed / 4) % 3 != 0;
        let cb0 = if (seed / 12) % 2 == 0 { fakes::FAKE } else { 0 };
        let cb1 = if (seed / 24) % 2 == 0 { fakes::FAKE } else { 0 };
        let deadline1 = if (seed / 48) % 2 == 0 {
            100
        } else {
            0x7fff_ffff
        };
        put_node(
            c,
            NODE0,
            if matching { addr } else { addr.wrapping_add(1) },
            50,
            name,
            cb0,
            r.next_u32(),
            NODE1,
        );
        put_node(
            c,
            NODE1,
            0x0909_0909,
            deadline1,
            "late",
            cb1,
            r.next_u32(),
            0,
        );
        c.bus.write32(API + LOBBY_API_REQUESTS, NODE0);
        c.bus.write32(API + LOBBY_API_PING_COUNT, 2);
        c.bus.write64(ANS_TICK, 1000);
        // The lists.
        let slot0 = (seed / 96) % 2 == 0;
        let users = (seed / 192) % 2 == 0;
        c.bus
            .write32(API + LOBBY_API_TABLES, if slot0 { 0x1010_0000 } else { 0 });
        c.bus.write32(API + LOBBY_API_TABLES2, 0x1020_0000);
        c.bus.write32(
            API + LOBBY_API_USER_HASH,
            if users { 0x1030_0000 } else { 0 },
        );
        c.bus.write32(API + LOBBY_API_USER_LIST, 0x1040_0000);
        c.bus.write32(ENTRY0 + 0x64, addr);
        c.bus.write32(ENTRY1 + 0x64, addr ^ 0x100);
        put_str(c, USER0 + 8, "BOB");
        put_str(c, USER1 + 8, "carl");
        let mut script = Vec::new();
        if slot0 {
            script.extend([ENTRY0, ENTRY1, 0]);
        }
        if users {
            script.extend([USER0, USER1, 0]);
        }
        for k in 0..16u32 {
            let v = script.get(k as usize).copied().unwrap_or(0);
            c.bus.write64(SCRIPT_GETAT + 8 * k, sx(v));
            c.bus.write64(
                SCRIPT_STRCASE + 8 * k,
                if (k + seed) % 2 == 0 { 0 } else { 1 },
            );
        }
        c.bus
            .write64(ANS_COUNT, if (seed / 384) % 2 == 0 { 0 } else { 5 });
        c.bus.write64(ANS_FREE, 0);
        c.g[A0][0] = sx(API);
    }

    #[test]
    fn lobby_api_process_pings_boundary() {
        fakes::boundary_mapped(
            old_process_pings,
            a_lobby_api_process_pings,
            768,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003e_7c40, 0);
                c.pc = 0x003e_7c40;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                for counter in [POP_COUNTER, CNT_TICK, CNT_GETAT, CNT_STRCASE] {
                    c.bus.write32(counter, 0);
                }
                setup_process_pings(c, &mut r, seed);
            },
            pings_map,
            &[],
        );
    }
}
