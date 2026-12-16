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
//! Held under Rule 4 (the old register-level bodies stay in `ssx3-game`):
//! - `LobbyApi_ProcessPings` (0x003e7c40): the legacy `ProtoPingResponse` (0x003e7500) writes its
//!   response record into the private `0x440`-byte frame; typed code reads back the callback
//!   pointer at `frame+0x168` (and calls it), the callback argument at `frame+0x16c`, the ping
//!   word at `frame+0`, the field handles at `frame+4`/`frame+0x138`/`frame+0x148` (the last passed
//!   to `TagFieldSetString`/`TagFieldSetNumber`), and `frame+0x168` is passed to the callback;
//!   legacy `TagFieldGetString` writes the 0x20-byte name buffer at `frame+0x110` that is passed
//!   to `strcasecmp` and `LobbyApi_PopPingRequest`; legacy `TagFieldSetString`/`TagFieldSetNumber`
//!   build the 0x200-byte tag record at `frame+0x190` across calls.
//! - `LobbyApi_Connect` (0x003e8260): legacy `TagFieldStrnzcpy` (0x003ebb60) copies the login tag
//!   into the private `0x100`-byte stack buffer at `frame+0`, which is then passed as `a3` to
//!   legacy `ProtoAriesSend` (0x003f5910).
//! - `LobbyApi_SelectList` (0x003e8368): the 7-byte name string at `frame+0` is filled by typed
//!   code from `.rodata`, extended by legacy `strcat` (0x004162d0), read back with `lb` and
//!   passed as the `a3` payload to legacy `ProtoAriesSend` at `0x003e84a4`/`0x003e8574`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the outgoing event scratch above), event delivery timing (the 60 Hz boundary
//! fixtures never make an event due), stale argument lanes for callees that do not read them.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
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

/// A list slot is 0x14 bytes: hash (`+0`), list (`+4`), notify callback (`+8`), its arg (`+0xc`).
const LOBBY_SLOT_SIZE: u32 = 0x14;
const LOBBY_SLOT_LIST: u32 = 0x04;
const LOBBY_SLOT_NOTIFY: u32 = 0x08;
const LOBBY_SLOT_ARG: u32 = 0x0c;

/// A queued request node's next link (`+0x40`).
const LOBBY_REQ_NEXT: u32 = 0x40;

/// State tags and the terminate event's constant value.
const STATE_OFFLINE: u32 = 0x6f66_666c;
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

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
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
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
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
    gated_fake!(fake_3ebb60, s14, f_003ebb60__generated, ans_zero);
    gated_fake!(fake_3ec180, s14, f_003ec180__generated, ans_zero);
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
}
