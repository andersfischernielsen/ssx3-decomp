//! `lobbyapi_3` (dirtysock), native (cluster n21, list `list-n21-dirtysock-lobbyapi-3`):
//! the server-ping reset, terminate/create/reset/destroy lifecycle, connecting, the replies to
//! pings, callback setter and list create/destroy pair.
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
//! `LobbyApi_SelectList` (0x003e8368) builds the text of its `'sele'` packet (slot name and a
//! suffix) in a scratch frame of the old size (`0x180`) and lends it to the one `ProtoAriesSend`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the outgoing event scratch above), event delivery timing (the 60 Hz boundary
//! fixtures never make an event due), stale argument lanes for callees that do not read them.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::lobbyapi_2::set_ping_text;
use crate::tags::{TagRecord, append_text, strnzcpy_value, tag_field_find, write_text};
use crate::tags_2::poll;
use crate::tags_3::{string_value, tag_field_get_address};
use crate::tagsunk_2::{call_wide, request_frame};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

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
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_LIST_VISIBLE_COUNT: u32 = 0x003e_e558;
const LOBBY_LIST_MARK_DIRTY: u32 = 0x003e_e600;
const LOBBY_API_FLUSH_REQUESTS: u32 = 0x003e_7ac0;
const LOBBY_API_ADD_REQUEST: u32 = 0x003e_7718;
const LOBBY_API_POP_PING_REQUEST: u32 = 0x003e_7918;
const LOBBY_API_DEBUG_PRINTF: u32 = 0x003e_76a8;
const PROTO_PING_RESPONSE: u32 = 0x003e_7500;
const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const STRCASECMP: u32 = 0x0041_aa88;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `LobbyApi` fields (`0x550` bytes; the list slots reach up to `+0x3b0`).
const LOBBY_API_ARIES: u32 = 0x00;
const LOBBY_API_PING_CHAN: u32 = 0x04;
const LOBBY_API_EVENTS: u32 = 0x08;
const LOBBY_API_STATE_TAG: u32 = 0x0c;
const LOBBY_API_DEADLINE: u32 = 0x10;
const LOBBY_API_LAST_UPDATE: u32 = 0x14;
const LOBBY_API_SERVER_PING_A: u32 = 0x18;
const LOBBY_API_SERVER_PING_B: u32 = 0x1c;
const LOBBY_API_SERVER_PING_C: u32 = 0x20;
const LOBBY_API_TAG_BUF: u32 = 0x34;
const LOBBY_API_TABLES: u32 = 0x310;
const LOBBY_API_TABLES2: u32 = 0x314;
const LOBBY_API_PEER_PORT: u32 = 0x3b0;
const LOBBY_API_PEER_HOST: u32 = 0x3b4;
const LOBBY_API_DOWN_TEXT: u32 = 0x3b8;
/// How many answers to `snap` are due.
const LOBBY_API_SNAPSHOTS: u32 = 0x50c;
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
const STATE_REDIR: u32 = 0x7264_6972;
const STATE_CONNECTING: u32 = 0x636f_6e6e;
/// The `'sele'` packet kind.
const TAG_SELE: u64 = 0x7365_6c65;
/// The three named list slots' names (7 bytes each) and the suffixes appended on a select and a
/// deselect.
const SLOT_NAMES: [u32; 3] = [0x004a_48b0, 0x004a_48c0, 0x004a_48b8];
const SELECT_SUFFIX: u32 = 0x004a_48c8;
const DESELECT_SUFFIX: u32 = 0x004a_48d0;
const SELECT_LIST_ENTRY: u32 = 0x003e_8368;
const SELECT_LIST_END: u32 = 0x003e_85ac;
const STATE_TERM: u32 = 0x7465_726d;
const DISC_EVENT_TAG: u32 = 0x6469_7363;
const TAG_PING: u32 = 0x7069_6e67;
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

/// A room's ping text and address, and a user's name and ping text.
const ROOM_PING: u32 = 0x5c;
const ROOM_ADDRESS: u32 = 0x64;
const USER_NAME: u32 = 0x08;
const USER_PING: u32 = 0x28;

/// A ping request's address, name, callback and the callback's argument.
const REQUEST_ADDRESS: u32 = 0x08;
const REQUEST_NAME: u32 = 0x18;
const REQUEST_CALLBACK: u32 = 0x38;
const REQUEST_ARG: u32 = 0x3c;

pub(crate) const NO_TEXT: u32 = 0x004a_4888; // ""
const KEY_NAME: u32 = 0x004a_4880;
const KEY_ADDR: u32 = 0x004a_4890;
const KEY_PING: u32 = 0x004a_4898;
const KEY_ORIG: u32 = 0x004a_4878;
const CONNECTING_FORMAT: u32 = 0x0049_5f30;

/// The size of the buffers for names.
const NAME_SIZE: i64 = 0x20;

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

// --- LobbyApi_ProcessPings. --------------------------------------------------------------------

/// Give the four words of `event` to `callback`, lent at `at` in the caller's frame.
pub(crate) fn notify(
    c: &mut Cpu,
    api: u64,
    at: u32,
    event: [u32; 4],
    callback: u64,
    arg: u64,
) -> R<u64> {
    for (word, at) in event.into_iter().zip((at..).step_by(4)) {
        c.sw(at, sx(word));
    }
    call_wide(c, callback as u32, [api, sx(at), arg])
}

/// A list that is walked by index: its field in the lobby, the poll at the head of the loop.
const ROOMS: (u32, u32) = (LOBBY_API_TABLES2, 0x003e_7d88);
const USERS: (u32, u32) = (LOBBY_API_TABLES2 + LOBBY_SLOT_SIZE, 0x003e_7df8);

/// `void LobbyApi_ProcessPings(LobbyApi* api)` (0x3e7c40): take the replies to pings, tell who
/// asked, and show the time at the room with that address and the user with that name. Then tell
/// who asked for a ping that got no reply in time.
pub fn lobby_api_process_pings(c: &mut Cpu, api: u64) -> R<u64> {
    const FRAME: u32 = 0x440;
    const LENT_TEXT: u32 = 0x10;
    const LENT_NAME: u32 = 0x110;
    const LENT_REQUEST: u32 = 0x130;
    const LENT_EVENT: u32 = 0x180;
    const LENT_RECORD: u32 = 0x190;
    const LENT_LENGTH: u32 = 0x390;
    const TEXT_SIZE: u32 = 0x100;
    const RECORD_SIZE: u32 = 0x200;
    const REPLY_HEAD: u32 = 0x003e_7c88;
    const TIMEOUT_HEAD: u32 = 0x003e_7e98;
    /// The address that takes any request whose time is up.
    const ANY_LATE: u64 = u64::MAX;
    const LATE: u32 = u32::MAX;
    let object = api as u32;
    // The result of a ping for the one who asked, if the request has a callback.
    let tell = |c: &mut Cpu, sp: u32, name: Option<&[u8]>, status: u32, time: u64| {
        let request = sp.wrapping_add(LENT_REQUEST);
        let callback = c.lw(request.wrapping_add(REQUEST_CALLBACK));
        if callback == 0 {
            return Ok(());
        }
        let mut record = TagRecord::new(RECORD_SIZE);
        match name {
            Some(name) => record.set_bytes(c, KEY_NAME.into(), name)?,
            None => {
                let name = sx(request.wrapping_add(REQUEST_NAME));
                record.set_string(c, KEY_NAME.into(), name)?
            }
        };
        let address = c.lw(request.wrapping_add(REQUEST_ADDRESS));
        record.set_number(c, KEY_ADDR.into(), address)?;
        record.set_number(c, KEY_PING.into(), time)?;
        let text = sp.wrapping_add(LENT_RECORD);
        record.lend(c, text);
        let event = [0, TAG_PING, status, text];
        let arg = c.lw(request.wrapping_add(REQUEST_ARG));
        notify(c, api, sp.wrapping_add(LENT_EVENT), event, callback, arg)?;
        Ok(())
    };
    let entry = |c: &mut Cpu, (list, head): (u32, u32), index: u32| -> R<Option<u32>> {
        let list = c.lw(object.wrapping_add(list));
        let entry = call_wide(c, LOBBY_LIST_GET_AT, [list, sx(index)])? as u32;
        if entry != 0 {
            poll(c, head);
        }
        Ok((entry != 0).then_some(entry))
    };
    request_frame(c, FRAME, |c, sp| {
        let lent = |offset| sx(sp.wrapping_add(offset));
        let [text, name_at] = [LENT_TEXT, LENT_NAME].map(|offset| sp.wrapping_add(offset));
        let mut name = Vec::new();
        loop {
            let pinger = c.lw(object.wrapping_add(LOBBY_API_PING_CHAN));
            // The text ends where the reply does, if not before.
            (text..=text + TEXT_SIZE).for_each(|at| c.sb(at, 0));
            c.sw(lent(LENT_LENGTH) as u32, TEXT_SIZE.into());
            let args = [pinger, sx(text), lent(LENT_LENGTH), sx(sp)];
            // A reply that took 0 ms counts as none.
            if call_wide(c, PROTO_PING_RESPONSE, args)? == 0 {
                break;
            }
            poll(c, REPLY_HEAD);
            let [time, sender] = [sp, sp + 4].map(|at| c.lw(at));
            let origin = tag_field_find(c, text, KEY_ORIG);
            let address = tag_field_get_address(c, origin, sender);
            let field = tag_field_find(c, text, KEY_NAME);
            name = string_value(c, field, NAME_SIZE, NO_TEXT).text().to_vec();
            write_text(c, name_at, &name);

            let args = [api, lent(LENT_REQUEST), sx(name_at), address, 0];
            if call_wide(c, LOBBY_API_POP_PING_REQUEST, args)? != 0 {
                tell(c, sp, Some(&name), 0, time)?;
            }
            let shown = format!("{}ms", time as i32);
            if c.lw(object.wrapping_add(LOBBY_API_TABLES)) != 0 {
                let mut index = 0;
                while let Some(room) = entry(c, ROOMS, index)? {
                    if c.lw(room.wrapping_add(ROOM_ADDRESS)) == address {
                        set_ping_text(c, room.wrapping_add(ROOM_PING), shown.as_bytes());
                        let list = c.lw(object.wrapping_add(ROOMS.0));
                        let visible = call_wide(c, LOBBY_LIST_VISIBLE_COUNT, [list])?;
                        if i64::from(index) < visible as i64 {
                            let list = c.lw(object.wrapping_add(ROOMS.0));
                            call_wide(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
                        }
                    }
                    index += 1;
                }
            }
            if c.lw(object.wrapping_add(LOBBY_API_TABLES + LOBBY_SLOT_SIZE)) != 0 {
                let mut index = 0;
                while let Some(user) = entry(c, USERS, index)? {
                    let args = [sx(user.wrapping_add(USER_NAME)), sx(name_at)];
                    if call_wide(c, STRCASECMP, args)? == 0 {
                        set_ping_text(c, user.wrapping_add(USER_PING), shown.as_bytes());
                        let list = c.lw(object.wrapping_add(USERS.0));
                        call_wide(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
                    }
                    index += 1;
                }
            }
        }

        let connection = c.lw(object.wrapping_add(LOBBY_API_ARIES));
        let now = call_wide(c, PROTO_ARIES_TICK, [connection])?;
        write_text(c, name_at, &name);
        let args = [api, lent(LENT_REQUEST), sx(name_at), ANY_LATE, now];
        while call_wide(c, LOBBY_API_POP_PING_REQUEST, args)? != 0 {
            poll(c, TIMEOUT_HEAD);
            tell(c, sp, None, LATE, 0)?;
        }
        Ok(0)
    })
}

// --- LobbyApi_Connect. -------------------------------------------------------------------------

/// `int LobbyApi_Connect(LobbyApi* api, unsigned address, int port, Callback* callback, void* arg)`
/// (0x3e8260): ask the server at `address` which one to use. The callback hears when the
/// connection stands. Returns 0, or -1 when there is no memory for the request.
pub fn lobby_api_connect(
    c: &mut Cpu,
    api: u64,
    [address, port]: [u64; 2],
    [callback, arg]: [u64; 2],
) -> R<u64> {
    const FRAME: u32 = 0x140;
    const TEXT_SIZE: u32 = 0x100;
    /// How long the connection may take, in ms.
    const TIME_LIMIT: u32 = 120_000;
    let at = |offset: u32| (api as u32).wrapping_add(offset);
    request_frame(c, FRAME, |c, sp| {
        c.sw(at(LOBBY_API_PEER_HOST), address);
        c.sw(at(LOBBY_API_PEER_PORT), port);
        call_wide(c, LOBBY_API_FLUSH_REQUESTS, [api])?;
        c.sw(at(LOBBY_API_SNAPSHOTS), 0);
        call_wide(c, LOBBY_API_RESET_SERVER_PING_CALL, [api])?;
        let key = sx(u32::from_be_bytes(*b"skey"));
        if call_wide(c, LOBBY_API_ADD_REQUEST, [api, key, callback, arg])? == 0 {
            return Ok(u64::MAX);
        }
        let connection = c.lw(at(LOBBY_API_ARIES));
        call_wide(c, PROTO_ARIES_UNCONNECT, [connection])?;
        let connection = c.lw(at(LOBBY_API_ARIES));
        let peer = [LOBBY_API_PEER_HOST, LOBBY_API_PEER_PORT].map(|field| c.lw(at(field)));
        call_wide(c, PROTO_ARIES_CONNECT, [connection, peer[0], peer[1]])?;
        let peer = [LOBBY_API_PEER_HOST, LOBBY_API_PEER_PORT].map(|field| c.lw(at(field)));
        let args = [api, sx(CONNECTING_FORMAT), peer[0], peer[1]];
        call_wide(c, LOBBY_API_DEBUG_PRINTF, args)?;
        let hello = strnzcpy_value(c, TEXT_SIZE, at(LOBBY_API_TAG_BUF));
        write_text(c, sp, &hello[..hello.len() - 1]);
        let connection = c.lw(at(LOBBY_API_ARIES));
        let kind = sx(u32::from_be_bytes(*b"@dir"));
        call_wide(c, PROTO_ARIES_SEND, [connection, kind, 0, sx(sp), u64::MAX])?;
        c.sw(at(LOBBY_API_STATE_TAG), sx(u32::from_be_bytes(*b"rdir")));
        let connection = c.lw(at(LOBBY_API_ARIES));
        let now = call_wide(c, PROTO_ARIES_TICK, [connection])?;
        let connection = c.lw(at(LOBBY_API_ARIES));
        c.sw(
            at(LOBBY_API_DEADLINE),
            sx((now as u32).wrapping_add(TIME_LIMIT)),
        );
        let now = call_wide(c, PROTO_ARIES_TICK, [connection])?;
        c.sw(at(LOBBY_API_LAST_UPDATE), now);
        c.sb(at(LOBBY_API_DOWN_TEXT), 0);
        Ok(0)
    })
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

fn a_lobby_api_process_pings(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_process_pings(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_api_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [api, address, port, callback, arg] = [0, 1, 2, 3, 4].map(|n| arg64(c, n));
    let r = lobby_api_connect(c, api, [address, port], [callback, arg]);
    done_u64(c, ra, r);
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
    (0x003e_8260, a_lobby_api_connect, "LobbyApi_Connect"),
    (0x003e_8368, a_lobby_api_select_list, "LobbyApi_SelectList"),
    (0x003e_85b0, a_lobby_api_create_list, "LobbyApi_CreateList"),
    (
        0x003e_8688,
        a_lobby_api_destroy_list,
        "LobbyApi_DestroyList",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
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
    /// Set by a fixture whose typed body does the string copying in Rust: the old body's
    /// `strcat`/`strcpy` calls then run real code and are dropped from the comparison.
    const FOLD_FLAG: u32 = DATA + 0x12000;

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
    /// `ProtoAriesSend`: the text it is given is kept (outside the stack) for the comparison.
    const SENT_TEXT: u32 = DATA + 0x10100;
    fn ans_send(c: &mut Cpu) -> u64 {
        let text = c.g[A3][0] as u32;
        for i in 0..0x80 {
            let byte = c.bus.read8(text.wrapping_add(i));
            c.bus.write8(SENT_TEXT + i, byte);
            if byte == 0 {
                break;
            }
        }
        0
    }

    macro_rules! folding_fake {
        ($name:ident, $module:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                if c.bus.read32(FOLD_FLAG) != 0 {
                    fakes::fold(c, ssx3_ee::$module::$gen);
                } else {
                    ssx3_ee::$module::$gen(c);
                }
            }
        };
    }

    folding_fake!(fake_4162d0, s15, f_004162d0__generated);
    gated_fake!(fake_3f5910, s14, f_003f5910__generated, ans_send);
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
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004162D0),
                fake_4162d0,
                prev_cell(fake_4162d0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5910),
                fake_3f5910,
                prev_cell(fake_3f5910),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE770),
                fake_3ee770,
                prev_cell(fake_3ee770),
            );
        });
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(FOLD_FLAG, 0);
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

#[cfg(test)]
mod connection_tests {
    use super::*;
    use crate::buddyapi::guest_text;
    use crate::difftest::Rng;
    use crate::lobby_fakes::*;
    use crate::ssx3_ee::s14;

    const API: u32 = LOBBY;
    const ROOM_ENTRIES: u32 = OBJECT;
    const USER_ENTRIES: u32 = OBJECT + 0x400;
    const ENTRY_SIZE: u32 = 0x140;
    const ENTRIES: u32 = 3;
    /// What the lobby holds as its lists.
    const ROOM_LIST: u32 = 0x1111_0000;
    const USER_LIST: u32 = 0x2222_0000;

    fn entry(c: &mut Cpu) -> u64 {
        let [list, index] = [A0, A1].map(|r| c.g[r][0] as u32);
        let entries = match list {
            ROOM_LIST => ROOM_ENTRIES,
            USER_LIST => USER_ENTRIES,
            _ => panic!("list {list:#x}"),
        };
        if index < ENTRIES {
            sx(entries + index * ENTRY_SIZE)
        } else {
            0
        }
    }

    fn compare_names(c: &mut Cpu) -> u64 {
        let [a, b] = [A0, A1].map(|r| guest_text(c, c.g[r][0] as u32));
        u64::from(!a.eq_ignore_ascii_case(&b))
    }

    const REPLIES: [&[u8]; 6] = [
        b"NAME=Zoe ADDR=1.2.3.4",
        b"ORIG=1.2.3.4 NAME=mac",
        b"ORIG=5.6.7.8 NAME=\"a name that is longer than its room\"",
        b"",
        b"NAME=kaori ORIG=$01020304",
        b"NAME= ORIG=0",
    ];
    /// Times for whose text the original has room, but for the last two.
    const TIMES: [u32; 6] = [7, 0, 99_999, -9999i32 as u32, 100_000, i32::MIN as u32];

    /// Bits of a seed: how many replies, late requests, callbacks and lists there are.
    fn pings(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32, times: &'static [u32]) {
        for (k, name) in ["ORIG", "NAME", "", "ADDR", "PING", "%dms"]
            .into_iter()
            .enumerate()
        {
            crate::difftest::put_c_str(c, 0x004a_4878 + 8 * k as u32, name);
        }
        // Without a reply the original's name for late requests is what its stack held.
        clear_stack(c);
        let replies = seed % 4;
        let late = seed / 4 % 3;
        let mut found = vec![1; replies as usize];
        found.push(0);
        s.answers(PING_RESPONSE, &found);
        s.effect(PING_RESPONSE, move |c, time| {
            let [text, words] = [A1, A3].map(|r| c.g[r][0] as u32);
            let n = seed + time;
            if time < replies {
                put_text(c, text, &fields(REPLIES[n as usize % REPLIES.len()]));
                let sender = [0x0102_0304, 0x0506_0708][n as usize / 2 % 2];
                put(
                    c,
                    words,
                    &[(0, times[n as usize % times.len()]), (4, sender)],
                );
            }
        });

        // Each reply takes a request or not; then come the late ones.
        let mut requests: Vec<_> = (0..replies)
            .map(|n| u64::from(seed >> n & 1 == 0))
            .collect();
        requests.extend(vec![1; late as usize]);
        requests.push(0);
        s.answers(POP_PING, &requests);
        s.effect(POP_PING, move |c, time| {
            let request = c.g[A1][0] as u32;
            let callback = if (seed / 12 + time) % 3 == 2 {
                0
            } else {
                CALLBACK
            };
            let words = [
                (REQUEST_ADDRESS, 0x0a00_0001 + time),
                (REQUEST_CALLBACK, callback),
                (REQUEST_ARG, 0x55aa_0000 + time),
            ];
            put(c, request, &words);
            put_text(
                c,
                request + REQUEST_NAME,
                [&b"late one"[..], b""][time as usize % 2],
            );
        });

        let names: [&[u8]; 3] = [b"zoe", b"MAC", b"a name that is longer than its "];
        for (n, name) in (0..).zip(names) {
            let address = [0x0102_0304, 0x0506_0708, 0x0102_0304][n as usize];
            put(c, ROOM_ENTRIES + n * ENTRY_SIZE, &[(ROOM_ADDRESS, address)]);
            put_text(c, USER_ENTRIES + n * ENTRY_SIZE + USER_NAME, name);
        }
        let set = |set: bool| if set { r_word() } else { 0 };
        let lists = [
            (LOBBY_API_TABLES, set(seed / 16 % 4 != 1)),
            (LOBBY_API_TABLES2, ROOM_LIST),
            (LOBBY_API_TABLES + LOBBY_SLOT_SIZE, set(seed / 16 % 4 != 2)),
            (LOBBY_API_TABLES2 + LOBBY_SLOT_SIZE, USER_LIST),
        ];
        put(c, API, &lists);
        s.reply(LIST_AT, entry);
        s.always(LIST_VISIBLE, pick(r, &[0, 1, 2, u64::MAX]));
        s.reply(COMPARE_NAMES, compare_names);
        args(c, &[pointer(r, API)]);
    }

    const fn r_word() -> u32 {
        0x3333_0000
    }

    fn short_times(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        pings(c, r, s, seed, TIMES.split_at(4).0);
    }

    const PROCESS_PINGS_ROW: Row = Row {
        entry: 0x003e_7c40,
        old: s14::f_003e7c40__generated,
        table: TYPED,
        seeds: 96,
        fixture: short_times,
        exits: &[
            (&[PING_RESPONSE, TICK, POP_PING], Some(0)),
            (
                &[PING_RESPONSE, TICK, POP_PING, CALLBACK, POP_PING],
                Some(0),
            ),
        ],
    };

    #[test]
    fn lobby_api_process_pings_boundary() {
        check(PROCESS_PINGS_ROW);
    }

    /// A reply's text ends with it, and without a reply a late request is asked for with an empty
    /// name, whatever the stack held.
    #[test]
    fn lobby_api_process_pings_reads_no_old_stack() {
        fn unended(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            short_times(c, r, s, seed);
            dirty_stack(c);
            s.effect(PING_RESPONSE, |c, time| {
                if time == 0 {
                    let at = c.g[A1][0] as u32;
                    assert!((at..=at + 0x100).all(|at| c.bus.read8(at) == 0));
                    for (at, byte) in (at..).zip(*b"NAME=zoe") {
                        c.bus.write8(at, byte);
                    }
                }
            });
        }
        let row = Row {
            fixture: unended,
            ..PROCESS_PINGS_ROW
        };
        for (seed, name) in [(0, b"".to_vec()), (1, b"zoe".to_vec())] {
            let (outcome, _) = alone(row, seed);
            let mut pops = outcome.calls.iter().filter(|call| call.target == POP_PING);
            assert!(pops.all(|call| call.lent[0] == name));
        }
    }

    /// A time that is too long for its text ends before the address behind it.
    #[test]
    fn lobby_api_process_pings_limits_the_text() {
        fn long_times(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            pings(c, r, s, seed, TIMES.split_at(4).1);
            put(
                c,
                USER_ENTRIES + ENTRY_SIZE,
                &[(USER_PING + 8, 0x0a00_0009)],
            );
        }
        let row = Row {
            fixture: long_times,
            ..PROCESS_PINGS_ROW
        };
        // One reply, from the first room and the second user.
        let (_, mut c) = alone(row, 1);
        let ends = [
            (ROOM_ENTRIES + ROOM_PING, 0x0102_0304),
            (USER_ENTRIES + ENTRY_SIZE + USER_PING, 0x0a00_0009),
        ];
        for (at, address) in ends {
            assert_eq!(guest_text(&mut c, at), b"-214748");
            assert_eq!(c.bus.read32(at + 8), address);
        }
    }

    fn connect(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let hello: Vec<u8> = match seed % 4 {
            0 => fields(b"VERS=ssx3 SKU=PS2"),
            1 => Vec::new(),
            2 => letters(0xff),
            _ => letters(0x140),
        };
        put_text(c, API + LOBBY_API_TAG_BUF, &hello);
        if seed / 4 == 1 {
            s.always(ADD_REQUEST, 0);
        }
        s.answers(TICK, &[pick(r, &[5, 0x7fff_fff0, u64::MAX]), rand64(r)]);
        let words = [pointer(r, API), rand64(r), rand64(r), rand64(r), rand64(r)];
        args(c, &words);
    }

    #[test]
    fn lobby_api_connect_boundary() {
        const ASKED: &[u32] = &[
            FLUSH,
            RESET_PING,
            ADD_REQUEST,
            UNCONNECT,
            CONNECT,
            PRINT,
            SEND,
            TICK,
            TICK,
        ];
        check(Row {
            entry: 0x003e_8260,
            old: s14::f_003e8260__generated,
            table: TYPED,
            seeds: 24,
            fixture: connect,
            exits: &[
                (ASKED, Some(0)),
                (&[FLUSH, RESET_PING, ADD_REQUEST], Some(u64::MAX)),
            ],
        });
    }
}
