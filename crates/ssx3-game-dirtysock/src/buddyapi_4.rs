//! `buddyapi_4` (dirtysock): the buddy client's per-tick driver and two DirtyRpc wrappers.
//!
//! Rewritten here (`TYPED`):
//! - `DirtyRpc_Call` (0x003f4c68): forwards all eight register arguments and the two caller stack
//!   words, plus `a3` as the third stack word, to `DirtyRpc_Send` (0x003f4528).
//! - `DirtyRpc_InitRequest` (0x003f4c98): binds a request header to a cached client-table entry or
//!   searches the client table (`queue.beg`/`queue.end` in the `DirtyRpc` state block).
//!
//! - `BuddyApi_Process` (0x003f17d8): the buddy client's per-tick driver, native. Its old 0x1a0
//!   frame held the event record, the user-name buffer and a copy of a roster entry; they are
//!   Rust values now: `Event` (lent to a callee as a fresh guest record, `with_event`; callbacks
//!   are registered function pointers, so the record is a real boundary), the names
//!   (`TagFieldGetString` through the owned `tags_3::string_value`, `BuddyApi_StripUserName`
//!   and the `strchr`/`strlen` checks on the owned text; a name is lent to `HashFindStr`,
//!   `strcpy` and `TagFieldStrnzcpy` as a NUL-terminated stack string, `with_name`), the roster
//!   entry copy (compared natively with the entry after `ParsePresence`, in place of the
//!   `memcmp` call) and the received packet (the owned `buddyapi_5::proto_aries_peek_value`
//!   core: `(result, word0, word1, data)`). Packet handlers do not re-read the record after a
//!   callback, so a callback that rewrites its event record is not seen (none does). The
//!   `strlen >= 0x20` checks are kept though a 32-byte name buffer holds at most 31 characters.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! event back-edge delivery / dispatcher resume entries, and stale argument registers left for
//! callees that ignore them. Kernel services: none (the DirtyRpc wrappers' callees are guest
//! functions; no semaphore/thread/alarm calls are made here).

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::tags_3::string_value;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const DIRTY_RPC_SEND: u32 = 0x003f_4528;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const PROTO_ARIES_NOP: u32 = 0x003f_5908;
const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_RECV: u32 = 0x003f_5c38;
const BUDDY_API_DEBUG_PRINTF: u32 = 0x003e_fed0;
const BUDDY_API_DEBUG_PACKET: u32 = 0x003e_ff40;
const BUDDY_API_SEND_PACKET: u32 = 0x003f_00d8;
const BUDDY_API_SET_STATE: u32 = 0x003f_0610;
const BUDDY_API_SEND_PRESENCE: u32 = 0x003f_0568;
const BUDDY_API_DISPATCH_MESSAGE: u32 = 0x003f_0198;
const BUDDY_API_DISCONNECT: u32 = 0x003f_0b50;
const BUDDY_API_PARSE_PRESENCE: u32 = 0x003f_02d0;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const TAG_FIELD_STRNZCPY: u32 = 0x003e_bb60;
const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
const LOBBY_HASH_ADD_STR: u32 = 0x003e_eb30;
const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
const LOBBY_LIST_ADD: u32 = 0x003e_e320;
const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_LIST_MARK_DIRTY: u32 = 0x003e_e600;
const LOBBY_LIST_SORT: u32 = 0x003e_e620;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const LIBC_STRCPY: u32 = 0x0041_66f4;
const LIBC_MEMSET: u32 = 0x0041_6210;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The DirtyRpc transport state block and the client-table fields `DirtyRpc_InitRequest` reads.
const DIRTY_RPC_STATE: u32 = 0x0051_f0c0;
const DIRTY_RPC_CLIENTS: u32 = 0x4d88;
const DIRTY_RPC_CLIENTS_END: u32 = 0x4d8c;

/// A request header (`Request`): the cached entry index, the server/module tag, the key/func tag
/// and the bound IOP id word.
const REQ_INDEX: u32 = 0x0;
const REQ_SERVER: u32 = 0x4;
const REQ_KEY: u32 = 0x8;
const REQ_ID: u32 = 0xc;

/// A client-table entry (16 bytes): entry index, module tag, function tag, IOP id.
const CLIENT_SIZE: u32 = 0x10;
const CLIENT_INDEX: u32 = 0x0;
const CLIENT_SERVER: u32 = 0x4;
const CLIENT_KEY: u32 = 0x8;
const CLIENT_ID: u32 = 0xc;
const DIRTY_RPC_MAX_CLIENTS: i64 = 129;

/// `BuddyApiT` fields read and written by `BuddyApi_Process`.
const BUDDY_LOOKUP: u32 = 0x00;
const BUDDY_ARIES: u32 = 0x04;
const BUDDY_STATE: u32 = 0x08;
const BUDDY_LOGIN_DEADLINE: u32 = 0x0c;
const BUDDY_PORT: u32 = 0x10;
const BUDDY_ACCEPT_DOTTED: u32 = 0x18;
const BUDDY_PRESENCE_DUE: u32 = 0x2c0;
const BUDDY_LOGIN: u32 = 0x394;
const BUDDY_ROSTER_HASH: u32 = 0x4a4;
const BUDDY_ROSTER_LIST: u32 = 0x4a8;
const BUDDY_MESSAGE_ARG: u32 = 0x4ac;
const BUDDY_MESSAGE_FN: u32 = 0x4b0;
const BUDDY_ROSTER_ARG: u32 = 0x4b4;
const BUDDY_ROSTER_FN: u32 = 0x4b8;
const BUDDY_ROSTER_LEFT: u32 = 0x4bc;
const BUDDY_STATE_ARG: u32 = 0x4c0;
const BUDDY_STATE_FN: u32 = 0x4c4;
const BUDDY_OPS: u32 = 0x4c8;
const BUDDY_OP_SIZE: u32 = 0x14;
const BUDDY_OP_TAG: u32 = 0x0;
const BUDDY_OP_ID: u32 = 0x4;
const BUDDY_OP_DEADLINE: u32 = 0x8;
const BUDDY_OP_ARG: u32 = 0xc;
const BUDDY_OP_FN: u32 = 0x10;
const BUDDY_OP_SLOT_ADD: u32 = BUDDY_OPS;
const BUDDY_OP_SLOT_DEL: u32 = BUDDY_OPS + BUDDY_OP_SIZE;
const BUDDY_OP_SLOT_SEND: u32 = BUDDY_OPS + 2 * BUDDY_OP_SIZE;
const BUDDY_OP_COUNT: i64 = 3;
const BUDDY_DEBUG_FN: u32 = 0x508;

const ROSTER_ENTRY_SIZE: u32 = 0xb8;
const ROSTER_NAME_SIZE: u32 = 0x20;
const ROSTER_ENTRY_GROUP: u32 = 0x20;
const ROSTER_ENTRY_PRODUCT: u32 = 0x40;
const ROSTER_ENTRY_PRESENCE: u32 = 0x54;
const ROSTER_ENTRY_LANG: u32 = 0xa4;
const ROSTER_ENTRY_SHOW: u32 = 0xa7;
const ROSTER_ENTRY_FLAGS: u32 = 0xa8;
const ROSTER_ENTRY_OP_ID: u32 = 0xac;
const ROSTER_FLAG_LIST_B: u64 = 0x4;
const ROSTER_FLAG_LIST_I: u64 = 0x200;
const ROSTER_FLAG_ADDING: u64 = 0x1_0000;
const ROSTER_FLAG_ROST_CLEARS: u64 = 0xffff_ffff_ffef_ffff;

/// Four-character codes and string/tag addresses used by `BuddyApi_Process`.
const BUDDY_KIND_AUTH: u32 = 0x4155_5448;
const BUDDY_KIND_RECV: u32 = 0x5245_4356;
const BUDDY_KIND_SEND: u32 = 0x5345_4e44;
const BUDDY_KIND_ADMN: u32 = 0x4144_4d4e;
const BUDDY_KIND_RGET: u32 = 0x5247_4554;
const BUDDY_KIND_ROST: u32 = 0x524f_5354;
const BUDDY_KIND_PGET: u32 = 0x5047_4554;
const BUDDY_KIND_RADD: u32 = 0x5241_4444;
const BUDDY_KIND_RDEL: u32 = 0x5244_454c;
const BUDDY_KIND_PING: u32 = 0x5049_4e47;
const BUDDY_TYPE_AUTH: u32 = 0x6175_7468;
const BUDDY_TYPE_SEND: u32 = 0x7365_6e64;
const BUDDY_TYPE_ADMN: u32 = 0x6164_6d6e;
const BUDDY_TYPE_ADDU: u32 = 0x6164_6475;
const BUDDY_TYPE_DELU: u32 = 0x6465_6c75;
const BUDDY_TYPE_ENDR: u32 = 0x656e_6472;
const BUDDY_TYPE_ROST: u32 = 0x726f_7374;
const BUDDY_TAG_ID: u32 = 0x004a_4b58;
const BUDDY_TAG_USER: u32 = 0x004a_4ae0;
const BUDDY_TAG_GROUP: u32 = 0x004a_4b68;
const BUDDY_TAG_SIZE: u32 = 0x004a_4b88;
const BUDDY_TAG_FUSR: u32 = 0x004a_4b90;
const BUDDY_STR_EMPTY: u32 = 0x004a_4ae8;
const DEBUG_RECV_PREFIX: u32 = 0x004a_4b80;
const FMT_CONNECTING: u32 = 0x0049_6ba0;
const FMT_PRESENCE: u32 = 0x0049_6bb8;
const OP_CANCELLED: u64 = 0xffff_ffff_ffff_fffc;
const ADD_REFUSED: u64 = 0xffff_ffff_ffff_fffe;

// --- Helpers. ----------------------------------------------------------------------------------

/// A guest call that returns the callee's whole `v0`.
fn call(c: &mut Cpu, f: u32, args: &[u32]) -> R<u64> {
    let _ = gcall(c, f, args)?;
    Ok(c.g[V0][0])
}

/// Call `f` with all eight register arguments whole (`a0`..`a3`, `t0`..`t3`); returns whole `v0`.
fn gcall_whole8(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    for i in 0..4 {
        c.g[A0 + i][0] = a[i];
    }
    for i in 0..4 {
        c.g[T0 + i][0] = a[4 + i];
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Subtract `size` from `sp` without alignment rounding, restore on a normal return.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- DirtyRpc_Call (0x003f4c68). ----------------------------------------------------------------

/// `int DirtyRpc_Call(a0..t3; stack +0, +8)` (0x3f4c68): `DirtyRpc_Send` with the same eight
/// register arguments, the caller's stack words `+0` and `+8` as its first two stack words and
/// `a3` again as its third; returns the callee's whole `v0`.
pub fn dirty_rpc_call(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<u64> {
    let old_sp = c.g[SP][0] as u32;
    let word0 = c.lw(old_sp);
    let word8 = c.lw(old_sp.wrapping_add(8));
    with_frame(c, 0x60, |c, frame| {
        c.sw(frame, word0);
        c.sw(frame.wrapping_add(8), word8);
        c.sw(frame.wrapping_add(0x10), a3);
        gcall_whole8(c, DIRTY_RPC_SEND, [a0, a1, a2, a3, t0, t1, t2, t3])
    })
}

// --- DirtyRpc_InitRequest (0x003f4c98). --------------------------------------------------------

/// `int DirtyRpc_InitRequest(Request* req, int moduleTag, int funcTag)` (0x3f4c98): return 0 when
/// the cached entry (index below 129) still holds the cached id and module tag; otherwise store
/// the tags and scan the client table, returning 1 with the entry's index and id copied on a
/// match, or -1 with both cleared when there is none.
pub fn dirty_rpc_init_request(c: &mut Cpu, req: u64, module_tag: u64, func_tag: u64) -> R<u64> {
    let r = req as u32;
    let base = DIRTY_RPC_STATE;
    let cached_server = c.lw(r.wrapping_add(REQ_SERVER));
    let same_id = module_tag == cached_server;
    let idx = c.lw(r.wrapping_add(REQ_INDEX));
    'scan: {
        'stale: {
            if !same_id {
                break 'stale;
            }
            let cached_key = c.lw(r.wrapping_add(REQ_KEY));
            if func_tag != cached_key {
                c.sw(r.wrapping_add(REQ_KEY), func_tag);
                break 'scan;
            }
            let negative = (idx as i64) < 0;
            let too_big = !((idx as i64) < DIRTY_RPC_MAX_CLIENTS);
            let idx_shift = sx((idx as u32).wrapping_mul(CLIENT_SIZE));
            if negative {
                break 'stale;
            }
            if too_big {
                break 'stale;
            }
            let beg = c.lw(base.wrapping_add(DIRTY_RPC_CLIENTS));
            let handle_id = c.lw(r.wrapping_add(REQ_ID));
            let entry = sx((idx_shift as u32).wrapping_add(beg as u32));
            let entry_id = c.lw((entry as u32).wrapping_add(CLIENT_ID));
            if entry_id != handle_id {
                c.sw(r.wrapping_add(REQ_KEY), func_tag);
                break 'scan;
            }
            let entry_server = c.lw((entry as u32).wrapping_add(CLIENT_SERVER));
            if entry_server != module_tag {
                c.sw(r.wrapping_add(REQ_KEY), func_tag);
                break 'scan;
            }
            return Ok(0);
        }
        c.sw(r.wrapping_add(REQ_KEY), func_tag);
    }
    c.sw(r.wrapping_add(REQ_SERVER), module_tag);
    let end = c.lw(base.wrapping_add(DIRTY_RPC_CLIENTS_END));
    let mut cur = c.lw(base.wrapping_add(DIRTY_RPC_CLIENTS));
    if cur != end {
        let a0 = end;
        let a1 = module_tag;
        let mut v0 = c.lw((cur as u32).wrapping_add(CLIENT_SERVER));
        loop {
            // 0x3f4d30
            if v0 != a1 {
                cur = sx((cur as u32).wrapping_add(CLIENT_SIZE));
            } else {
                let entry_key = c.lw((cur as u32).wrapping_add(CLIENT_KEY));
                let handle_key = c.lw(r.wrapping_add(REQ_KEY));
                if entry_key == handle_key {
                    let entry_index = c.lw((cur as u32).wrapping_add(CLIENT_INDEX));
                    c.sw(r, entry_index);
                    let entry_id = c.lw((cur as u32).wrapping_add(CLIENT_ID));
                    c.sw(r.wrapping_add(REQ_ID), entry_id);
                    return Ok(1);
                }
                cur = sx((cur as u32).wrapping_add(CLIENT_SIZE));
            }
            // 0x3f4d4c
            if cur != a0 {
                v0 = c.lw((cur as u32).wrapping_add(CLIENT_SERVER));
                continue;
            }
            break;
        }
    }
    c.sw(r.wrapping_add(REQ_ID), 0);
    c.sw(r, 0);
    Ok(u64::MAX)
}

// --- BuddyApi_Process (0x003f17d8). -------------------------------------------------------------

/// The 16-byte event record the application callbacks and `BuddyApi_DeliverChatMessage` /
/// `ParsePresence` read: type tag, kind, code and data pointer. The old frame kept one record for
/// the whole call (the type word stays what the last event set); here it is a Rust value that is
/// lent to each callee as a fresh guest record.
#[derive(Clone, Copy, Default)]
struct Event {
    ty: u32,
    kind: u32,
    code: u32,
    data: u32,
}

/// What a callee that is handed an event gets: the old frame gave the record room up to the
/// roster-entry copy that followed it.
const EVENT_FRAME: u32 = 0x40;

/// Lend `ev` to one callee as a guest record (a real boundary: callbacks are registered function
/// pointers, and the other callees only read the record).
fn with_event<T>(c: &mut Cpu, ev: &Event, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    with_frame(c, EVENT_FRAME, |c, msg| {
        c.sw(msg, ev.ty as u64);
        c.sw(msg.wrapping_add(4), ev.kind as u64);
        c.sw(msg.wrapping_add(8), ev.code as u64);
        c.sw(msg.wrapping_add(0xc), ev.data as u64);
        f(c, msg)
    })
}

/// Lend a user name to one callee as a NUL-terminated guest string (names are at most 31 bytes).
fn with_name<T>(c: &mut Cpu, name: &[u8], f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    with_frame(c, ROSTER_NAME_SIZE, |c, buf| {
        for (i, b) in name.iter().enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        c.sb(buf.wrapping_add(name.len() as u32), 0);
        f(c, buf)
    })
}

/// `BuddyApi_StripUserName` on an owned name: cut at the first `@`, then at the first `/`.
fn strip_user_name(name: &mut Vec<u8>) {
    if let Some(at) = name.iter().position(|&b| b == b'@') {
        name.truncate(at);
    }
    if let Some(slash) = name.iter().position(|&b| b == b'/') {
        name.truncate(slash);
    }
}

/// A user-name field of the packet as an owned name: `TagFieldGetString` (32 bytes, default
/// `""`) then `BuddyApi_StripUserName`.
fn field_name(c: &mut Cpu, field: u32) -> Vec<u8> {
    let value = string_value(c, field, ROSTER_NAME_SIZE as i64, BUDDY_STR_EMPTY);
    let mut name = value.text().to_vec();
    strip_user_name(&mut name);
    name
}

/// One `ProtoAriesPeek`: the owned core's record (the result is the whole `v0`; the words and
/// the data pointer are meaningful when it is not -1).
struct Peeked {
    len: u64,
    kind: u32,
    code: u32,
    data: u32,
}

fn peek(c: &mut Cpu, sess: u32) -> R<Peeked> {
    // The owned core `proto_aries_peek_value` of `buddyapi_5` (the n47 list d8 adds it):
    // `(result, word0, word1, data)`.
    let (len, kind, code, data) = crate::buddyapi_5::proto_aries_peek_value(c, sess)?;
    Ok(Peeked {
        len,
        kind,
        code,
        data,
    })
}

/// One received packet, 0x3f1a10..0x3f2174: debug log, link status, `PING`, `AUTH`, `RECV`,
/// `SEND`, `ADMN`, roster replies (`RGET`/`ROST`/`PGET`/`RADD`/`RDEL`), the roster-complete
/// `endr` report, then consume the packet.
fn process_packet(c: &mut Cpu, this: u32, ev: &mut Event) -> R<()> {
    let mut roster_done: u32 = 0;

    // 0x3f1a10: log the packet when enabled.
    if c.lw(this.wrapping_add(BUDDY_DEBUG_FN)) != 0 {
        with_event(c, ev, |c, msg| {
            gcall(c, BUDDY_API_DEBUG_PACKET, [this, DEBUG_RECV_PREFIX, msg])?;
            Ok(())
        })?;
    }

    // 0x3f1a34: link status (kind -1).
    if ev.kind == u32::MAX {
        if ev.code == u32::MAX {
            gcall(c, BUDDY_API_SET_STATE, [this, 5])?;
        }
        if ev.code == 0xfefe_fefe {
            gcall(c, BUDDY_API_SET_STATE, [this, 6])?;
        }
    }

    // 0x3f1a8c: PING -> answer it.
    if ev.kind == BUDDY_KIND_PING {
        let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
        gcall(
            c,
            PROTO_ARIES_SEND,
            [sess, BUDDY_KIND_PING, ev.code, ev.data, u32::MAX],
        )?;
    }

    // 0x3f1ac0: AUTH -> the login reply.
    if ev.kind == BUDDY_KIND_AUTH {
        ev.ty = BUDDY_TYPE_AUTH;
        let state_fn = c.lw(this.wrapping_add(BUDDY_STATE_FN)) as u32;
        let state_arg = c.lw(this.wrapping_add(BUDDY_STATE_ARG)) as u32;
        with_event(c, ev, |c, msg| {
            gcall(c, state_fn, [this, msg, state_arg])?;
            Ok(())
        })?;
        c.sw(this.wrapping_add(BUDDY_LOGIN_DEADLINE), 0);
        if ev.code != 0 {
            gcall(c, BUDDY_API_DISCONNECT, [this])?;
        }
    }

    // 0x3f1b04: RECV -> deliver the chat message.
    if ev.kind == BUDDY_KIND_RECV && c.lw(this.wrapping_add(BUDDY_MESSAGE_FN)) != 0 {
        with_event(c, ev, |c, msg| {
            gcall(c, BUDDY_API_DISPATCH_MESSAGE, [this, msg])?;
            Ok(())
        })?;
    }

    // 0x3f1b30: SEND -> complete the send op.
    if ev.kind == BUDDY_KIND_SEND {
        let send_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_SEND + BUDDY_OP_FN)) as u32;
        if send_fn != 0 {
            let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_SEND + BUDDY_OP_ARG)) as u32;
            ev.ty = BUDDY_TYPE_SEND;
            with_event(c, ev, |c, msg| {
                gcall(c, send_fn, [this, msg, arg])?;
                Ok(())
            })?;
            c.sw(this.wrapping_add(BUDDY_OP_SLOT_SEND + BUDDY_OP_FN), 0);
        }
    }

    // 0x3f1b68: ADMN -> the admin callback.
    if ev.kind == BUDDY_KIND_ADMN {
        let msg_fn = c.lw(this.wrapping_add(BUDDY_MESSAGE_FN)) as u32;
        if msg_fn != 0 {
            let arg = c.lw(this.wrapping_add(BUDDY_MESSAGE_ARG)) as u32;
            ev.ty = BUDDY_TYPE_ADMN;
            with_event(c, ev, |c, msg| {
                gcall(c, msg_fn, [this, msg, arg])?;
                Ok(())
            })?;
        }
    }

    // 0x3f1ba4: RGET -> the ignore-list size (list id 2 only).
    if ev.kind == BUDDY_KIND_RGET {
        let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_ID])? as u32;
        let id = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
        if id == 2 {
            let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_SIZE])? as u32;
            let size = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
            c.sw(this.wrapping_add(BUDDY_ROSTER_LEFT), size);
            roster_done = (size < 1) as u32;
        }
    }

    // 0x3f1c04: ROST -> one roster entry.
    if ev.kind == BUDDY_KIND_ROST && c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) != 0 {
        let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_ID])? as u32;
        let id = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
        let mut flags: u64 = ROSTER_FLAG_LIST_B;
        if (id ^ 1) != 0 {
            flags = 0;
        }
        if (id ^ 2) == 0 {
            flags = ROSTER_FLAG_LIST_I;
        }
        if flags == ROSTER_FLAG_LIST_I {
            let left = (c.lw(this.wrapping_add(BUDDY_ROSTER_LEFT)) as u32).wrapping_sub(1);
            c.sw(this.wrapping_add(BUDDY_ROSTER_LEFT), sx(left));
            if left == 0 {
                roster_done = 1;
            }
        }
        // 0x3f1c74: the user name.
        let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_USER])? as u32;
        let name = field_name(c, field);
        let dotted = c.lw(this.wrapping_add(BUDDY_ACCEPT_DOTTED)) == 0 && name.contains(&b'.');
        if !dotted {
            // 0x3f1cc8: the user's list node, created when new.
            let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
            let mut node = with_name(c, &name, |c, buf| {
                call(c, LOBBY_HASH_FIND_STR, &[hash, buf])
            })?;
            if node == 0 && (name.len() as u64) < ROSTER_NAME_SIZE as u64 {
                let entry = call(c, LOBBY_MEM_ALLOC, &[ROSTER_ENTRY_SIZE])? as u32;
                gcall(c, LIBC_MEMSET, [entry, 0, ROSTER_ENTRY_SIZE])?;
                with_name(c, &name, |c, buf| gcall(c, LIBC_STRCPY, [entry, buf]))?;
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                node = call(c, LOBBY_LIST_ADD, &[list, entry])?;
                let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                gcall(c, LOBBY_HASH_ADD_STR, [hash, entry, node as u32])?;
            }
            if node != 0 {
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                let entry = call(c, LOBBY_LIST_GET_DATA, &[list, node as u32])? as u32;
                if entry != 0 {
                    let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_GROUP])? as u32;
                    let group = string_value(c, field, ROSTER_NAME_SIZE as i64, BUDDY_STR_EMPTY);
                    let group_at = entry.wrapping_add(ROSTER_ENTRY_GROUP);
                    for (i, b) in group.bytes.iter().enumerate() {
                        c.sb(group_at.wrapping_add(i as u32), *b as u64);
                    }
                    if flags != 0 {
                        let old = c.lw(entry.wrapping_add(ROSTER_ENTRY_FLAGS));
                        let new = (old | flags) & ROSTER_FLAG_ROST_CLEARS;
                        c.sw(entry.wrapping_add(ROSTER_ENTRY_FLAGS), new);
                    }
                }
            }
        }
    }

    // 0x3f1da0: PGET -> refresh one entry's presence.
    if ev.kind == BUDDY_KIND_PGET && c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) != 0 {
        let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_USER])? as u32;
        let name = field_name(c, field);
        let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
        let node = with_name(c, &name, |c, buf| {
            call(c, LOBBY_HASH_FIND_STR, &[hash, buf])
        })?;
        if node != 0 {
            let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
            let entry = call(c, LOBBY_LIST_GET_DATA, &[list, node as u32])? as u32;
            // 0x3f1dfc: keep the old entry to see whether the presence changed it.
            let before: Vec<u8> = (0..ROSTER_ENTRY_SIZE)
                .map(|i| c.lbu(entry.wrapping_add(i)) as u8)
                .collect();
            with_event(c, ev, |c, msg| {
                gcall(c, BUDDY_API_PARSE_PRESENCE, [this, msg, entry])?;
                Ok(())
            })?;
            let changed = (0..ROSTER_ENTRY_SIZE)
                .any(|i| c.lbu(entry.wrapping_add(i)) as u8 != before[i as usize]);
            if changed {
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                gcall(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
                let show = c.lb(entry.wrapping_add(ROSTER_ENTRY_SHOW));
                let product = entry.wrapping_add(ROSTER_ENTRY_PRODUCT);
                let presence = entry.wrapping_add(ROSTER_ENTRY_PRESENCE);
                let lang = entry.wrapping_add(ROSTER_ENTRY_LANG);
                gcall(
                    c,
                    BUDDY_API_DEBUG_PRINTF,
                    [
                        this,
                        FMT_PRESENCE,
                        entry,
                        show as u32,
                        product,
                        presence,
                        lang,
                    ],
                )?;
            }
        }
    }

    // 0x3f1f34: RADD -> the add reply.
    if ev.kind == BUDDY_KIND_RADD && c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) != 0 {
        ev.ty = BUDDY_TYPE_ADDU;
        let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_ID])? as u32;
        let req_id = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
        let mut index: u32 = 0;
        loop {
            // 0x3f20a8: the entry at `index`.
            let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
            let node = call(c, LOBBY_LIST_GET_AT, &[list, index])?;
            if node == 0 {
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                gcall(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
                break;
            }
            let entry = node as u32;
            let entry_flags = c.lw(entry.wrapping_add(ROSTER_ENTRY_FLAGS));
            let adding = (entry_flags & ROSTER_FLAG_ADDING) != 0;
            if !adding || c.lw(entry.wrapping_add(ROSTER_ENTRY_OP_ID)) != req_id {
                index = index.wrapping_add(1);
                continue;
            }
            // Found: refused when the reply's code is nonzero.
            if ev.code != 0 {
                let add_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_FN)) as u32;
                if add_fn != 0 {
                    let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_ARG)) as u32;
                    ev.code = ADD_REFUSED as u32;
                    ev.data = entry;
                    with_event(c, ev, |c, msg| {
                        gcall(c, add_fn, [this, msg, arg])?;
                        Ok(())
                    })?;
                }
                let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                let removed = call(c, LOBBY_HASH_DEL_STR, &[hash, entry])?;
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                gcall(c, LOBBY_LIST_REMOVE, [list, removed as u32])?;
                gcall(c, LOBBY_MEM_FREE, [entry])?;
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                gcall(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
            } else {
                // Accepted: optionally rename to FUSR, then notify and clear the wait.
                let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_FUSR])? as u32;
                let name = field_name(c, field);
                if !name.is_empty() && (name.len() as u64) < ROSTER_NAME_SIZE as u64 {
                    let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                    let old_node = call(c, LOBBY_HASH_DEL_STR, &[hash, entry])?;
                    with_name(c, &name, |c, buf| {
                        gcall(c, TAG_FIELD_STRNZCPY, [entry, ROSTER_NAME_SIZE, buf])
                    })?;
                    let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                    gcall(c, LOBBY_HASH_ADD_STR, [hash, entry, old_node as u32])?;
                }
                let add_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_FN)) as u32;
                if add_fn != 0 {
                    let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_ARG)) as u32;
                    ev.code = 0;
                    ev.data = entry;
                    with_event(c, ev, |c, msg| {
                        gcall(c, add_fn, [this, msg, arg])?;
                        Ok(())
                    })?;
                }
                let flags = c.lw(entry.wrapping_add(ROSTER_ENTRY_FLAGS));
                c.sw(entry.wrapping_add(ROSTER_ENTRY_OP_ID), 0);
                c.sw(
                    entry.wrapping_add(ROSTER_ENTRY_FLAGS),
                    flags ^ ROSTER_FLAG_ADDING,
                );
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                gcall(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
            }
            break;
        }
    }

    // 0x3f20d4: RDEL -> the delete reply, then the roster-complete report.
    if ev.kind == BUDDY_KIND_RDEL {
        let del_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_FN)) as u32;
        if del_fn != 0 {
            let field = call(c, TAG_FIELD_FIND, &[ev.data, BUDDY_TAG_ID])? as u32;
            let id = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
            let del_id = c.lw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_ID));
            if id == del_id {
                let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_ARG)) as u32;
                ev.ty = BUDDY_TYPE_DELU;
                with_event(c, ev, |c, msg| {
                    gcall(c, del_fn, [this, msg, arg])?;
                    Ok(())
                })?;
                c.sw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_FN), 0);
            }
        }
    }
    if roster_done != 0 {
        let roster_fn = c.lw(this.wrapping_add(BUDDY_ROSTER_FN)) as u32;
        if roster_fn != 0 {
            let arg = c.lw(this.wrapping_add(BUDDY_ROSTER_ARG)) as u32;
            ev.kind = 0;
            ev.ty = BUDDY_TYPE_ENDR;
            ev.code = 0;
            ev.data = 0;
            with_event(c, ev, |c, msg| {
                gcall(c, roster_fn, [this, msg, arg])?;
                Ok(())
            })?;
        }
    }
    // 0x3f2174: consume the packet.
    let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
    gcall(c, PROTO_ARIES_RECV, [sess, 0, 0, 0, 0])?;
    Ok(())
}

/// `void BuddyApi_Process(BuddyApiT* self)` (0x3f17d8): the buddy client's per-tick driver:
/// advance the connection (resolve, connect, login deadline, link-up presence and operation
/// deadlines, cancelling every pending operation when the link is down), then handle every
/// received packet and report a re-sorted roster.
pub fn buddy_api_process(c: &mut Cpu, this: u32) -> R<()> {
    let mut ev = Event::default();

    // 0x3f17d8: tick and update the session.
    let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
    let tick = call(c, PROTO_ARIES_TICK, &[sess])?;
    let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
    gcall(c, PROTO_ARIES_NOP, [sess])?;

    let state_fn = c.lw(this.wrapping_add(BUDDY_STATE_FN));
    if state_fn != 0 {
        let lookup = c.lw(this.wrapping_add(BUDDY_LOOKUP));
        if lookup != 0 {
            // 0x3f1838: poll the connector.
            let poll_fn = c.lw((lookup as u32).wrapping_add(0x8)) as u32;
            let poll = call(c, poll_fn, &[lookup as u32])?;
            if poll != 0 {
                if (poll as i64) > 0 {
                    let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
                    let lookup = c.lw(this) as u32;
                    let addr = c.lw(lookup.wrapping_add(4)) as u32;
                    let port = c.lw(this.wrapping_add(BUDDY_PORT)) as u32;
                    gcall(c, PROTO_ARIES_CONNECT, [sess, addr, port])?;
                    let lookup = c.lw(this) as u32;
                    let addr = c.lw(lookup.wrapping_add(4)) as u32;
                    let port = c.lw(this.wrapping_add(BUDDY_PORT)) as u32;
                    gcall(
                        c,
                        BUDDY_API_DEBUG_PRINTF,
                        [this, FMT_CONNECTING, addr, port],
                    )?;
                    let login = this.wrapping_add(BUDDY_LOGIN);
                    gcall(c, BUDDY_API_SEND_PACKET, [this, BUDDY_KIND_AUTH, login])?;
                }
                if (poll as i64) >= 0 {
                    let lookup = c.lw(this) as u32;
                    let release = c.lw(lookup.wrapping_add(0xc)) as u32;
                    gcall(c, release, [lookup])?;
                    c.sw(this, 0);
                } else {
                    gcall(c, BUDDY_API_SET_STATE, [this, 2])?;
                    c.sw(this.wrapping_add(BUDDY_STATE_FN), 0);
                    let lookup = c.lw(this) as u32;
                    let release = c.lw(lookup.wrapping_add(0xc)) as u32;
                    gcall(c, release, [lookup])?;
                    c.sw(this, 0);
                }
            }
        }
    }

    // 0x3f18cc: the login deadline.
    let timeout = c.lw(this.wrapping_add(BUDDY_LOGIN_DEADLINE));
    if timeout != 0 && timeout < tick {
        gcall(c, BUDDY_API_SET_STATE, [this, 3])?;
        c.sw(this.wrapping_add(BUDDY_STATE_FN), 0);
    }

    // 0x3f18e8: link-up state: send the presence when due.
    if c.lw(this.wrapping_add(BUDDY_STATE)) == 5 {
        let due = c.lw(this.wrapping_add(BUDDY_PRESENCE_DUE));
        if due != 0 && !(tick < due) {
            gcall(c, BUDDY_API_SEND_PRESENCE, [this])?;
        }
        if c.lw(this.wrapping_add(BUDDY_STATE)) == 5 {
            // 0x3f195c: pending-op deadline scan.
            for index in 0..BUDDY_OP_COUNT as u32 {
                let op = this
                    .wrapping_add(BUDDY_OPS)
                    .wrapping_add(index.wrapping_mul(BUDDY_OP_SIZE));
                if c.lw(op.wrapping_add(BUDDY_OP_FN)) == 0 {
                    continue;
                }
                let deadline = c.lw(op.wrapping_add(BUDDY_OP_DEADLINE));
                if deadline == 0 || !(deadline < tick) {
                    continue;
                }
                let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
                gcall(c, PROTO_ARIES_UNCONNECT, [sess])?;
                gcall(c, BUDDY_API_SET_STATE, [this, 6])?;
                break;
            }
        }
    }

    // 0x3f19a4: cancel every pending op in state 3 or 6.
    let state = c.lw(this.wrapping_add(BUDDY_STATE));
    if state == 6 || state == 3 {
        for index in 0..BUDDY_OP_COUNT as u32 {
            let op = this
                .wrapping_add(BUDDY_OPS)
                .wrapping_add(index.wrapping_mul(BUDDY_OP_SIZE));
            let tag = c.lw(op.wrapping_add(BUDDY_OP_TAG)) as u32;
            let op_fn = c.lw(op.wrapping_add(BUDDY_OP_FN)) as u32;
            if op_fn != 0 {
                let arg = c.lw(op.wrapping_add(BUDDY_OP_ARG)) as u32;
                ev.ty = tag;
                ev.code = OP_CANCELLED as u32;
                with_event(c, &ev, |c, msg| {
                    gcall(c, op_fn, [this, msg, arg])?;
                    Ok(())
                })?;
                c.sw(op.wrapping_add(BUDDY_OP_FN), 0);
            }
        }
    }

    // 0x3f218c / 0x3f1a10: receive packet loop.
    loop {
        let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
        let packet = peek(c, sess)?;
        if (packet.len as i64) < 0 {
            break;
        }
        ev.kind = packet.kind;
        ev.code = packet.code;
        ev.data = packet.data;
        process_packet(c, this, &mut ev)?;
    }

    // 0x3f21a4: report a re-sorted roster.
    if c.lw(this.wrapping_add(BUDDY_ROSTER_FN)) != 0 {
        let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
        let updated = call(c, LOBBY_LIST_SORT, &[list])?;
        if (updated as i64) > 0 {
            ev.kind = 0;
            ev.ty = BUDDY_TYPE_ROST;
            ev.data = list;
            ev.code = 0;
            let roster_fn = c.lw(this.wrapping_add(BUDDY_ROSTER_FN)) as u32;
            let arg = c.lw(this.wrapping_add(BUDDY_ROSTER_ARG)) as u32;
            with_event(c, &ev, |c, msg| {
                gcall(c, roster_fn, [this, msg, arg])?;
                Ok(())
            })?;
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_dirty_rpc_call(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dirty_rpc_call(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_u64(c, ra, r);
}

fn a_dirty_rpc_init_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dirty_rpc_init_request(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_buddy_api_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_process(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_17d8, a_buddy_api_process, "BuddyApi_Process"),
    (0x003f_4c68, a_dirty_rpc_call, "DirtyRpc_Call"),
    (
        0x003f_4c98,
        a_dirty_rpc_init_request,
        "DirtyRpc_InitRequest",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, SP as STACK};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP as SP_REG, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `buddyapi_4`).
    const GATE: u32 = DATA + 0x2730;
    const MAGIC: u32 = 0x5e21_0004;

    // Script/counter/result words: DATA + 0x10000 .. 0x10300.
    const CFG: u32 = DATA + 0x10000;
    const RESULT: u32 = DATA + 0x10200;
    const JOURNAL: u32 = DATA + 0x10300;

    // Config words used by the scripted fakes.
    const CFG_TICK: u32 = 0x00;
    const CFG_POLL: u32 = 0x04;
    const CFG_STATE: u32 = 0x08;
    const CFG_TIMEOUT: u32 = 0x0c;
    const CFG_PRES_DUE: u32 = 0x10;
    const CFG_PEEK_HAS: u32 = 0x14;
    const CFG_PKT_KIND: u32 = 0x18;
    const CFG_PKT_CODE: u32 = 0x1c;
    const CFG_PKT_DATA: u32 = 0x20;
    const CFG_PEEK_LEN: u32 = 0x24;
    const CFG_DEBUG_FN: u32 = 0x28;
    const CFG_SORT: u32 = 0x2c;
    const CFG_MEMCMP: u32 = 0x30;
    const CFG_FIND_MASK: u32 = 0x34;
    const CFG_ID: u32 = 0x38;
    const CFG_SIZE: u32 = 0x3c;
    const CFG_NAME_KIND: u32 = 0x40;
    const CFG_FUSR_KIND: u32 = 0x44;
    const CFG_HASH_FIND: u32 = 0x48;
    const CFG_HASH_DEL: u32 = 0x4c;
    const CFG_LIST_ADD: u32 = 0x50;
    const CFG_LIST_DATA: u32 = 0x54;
    const CFG_LIST_AT: u32 = 0x58;
    const CFG_ALLOC: u32 = 0x64;
    const CFG_GROUP_KIND: u32 = 0x70;
    const CFG_ACCEPT_DOTTED: u32 = 0x78;
    const CFG_ROSTER_LIST: u32 = 0x7c;
    const CFG_ROSTER_LEFT: u32 = 0x80;

    // Fixture objects: DATA + 0x18000 .. DATA + 0x38000.
    const BUDDY: u32 = DATA + 0x18000;
    const LOOKUP: u32 = DATA + 0x19000;
    const SESSION: u32 = DATA + 0x19100;
    const ENTRY: u32 = DATA + 0x1a000;
    const ENTRY_UNAL: u32 = DATA + 0x1a204;
    const ENTRY2: u32 = DATA + 0x1a400;
    const ENTRY_A: u32 = DATA + 0x1b000;
    const ENTRY_B: u32 = DATA + 0x1b100;
    const ENTRY_C: u32 = DATA + 0x1b200;
    const ROSTER: u32 = DATA + 0x1c000;
    const HASH: u32 = DATA + 0x1c100;
    const DATA_PKT: u32 = DATA + 0x1d000;
    const CLIENTS: u32 = DATA + 0x21000;
    const REQ: u32 = DATA + 0x22000;
    const FIELD_BASE: u32 = DATA + 0x30000;
    const CALLBACK_STATE: u32 = DATA + 0x36000;
    const CALLBACK_MSG: u32 = DATA + 0x36010;
    const CALLBACK_OP: u32 = DATA + 0x36020;
    const CALLBACK_ROST: u32 = DATA + 0x36030;
    const CALLBACK_RELEASE: u32 = DATA + 0x36040;
    const POLL_TARGET: u32 = 0x003f_5470;

    const SLOT_ID: u32 = 0;
    const SLOT_SIZE: u32 = 1;
    const SLOT_USER: u32 = 2;
    const SLOT_GROUP: u32 = 3;
    const SLOT_FUSR: u32 = 4;

    fn field_ptr(slot: u32) -> u32 {
        FIELD_BASE + slot * 0x40
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn cfg(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(CFG + off, v);
    }

    fn cfgv(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    /// The field text at `at` (a bare value ending at its NUL).
    fn write_text(c: &mut Cpu, at: u32, kind: u32) {
        let text: &[u8] = match kind {
            0 => b"bob",
            1 => b"a.b",
            2 => b"",
            3 => b"abcdefghijklmnopqrstu",
            5 => b"bob@host",
            6 => b"ann/res",
            7 => b"x@y/z",
            8 => b"abcdefghijklmnopqrstuvwxyz0123456789ABCD",
            _ => b"zz",
        };
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + text.len() as u32, 0);
    }

    // The receive side of the session `ProtoAriesPeek` reads.
    const SOCK_PENDING: u32 = 0x8;
    const SOCK_READ: u32 = 0xc;
    const SOCK_FILL: u32 = 0x10;
    const SOCK_SIZE: u32 = 0x14;
    const SOCK_BUF: u32 = 0x18;
    const PKT_BUF: u32 = DATA + 0x1e000;
    const JOURNAL_EVENTS: u32 = JOURNAL + 0x100;

    fn be32(c: &mut Cpu, a: u32) -> u32 {
        (0..4).fold(0u32, |v, i| (v << 8) | c.bus.read8(a + i) as u32)
    }

    fn put_be32(c: &mut Cpu, a: u32, v: u32) {
        for i in 0..4 {
            c.bus.write8(a + i, (v >> (24 - 8 * i)) as u8);
        }
    }

    /// Journal the event record `msg` a callee was handed (`target`, `this`, the four words, the
    /// callback argument), so the record contents are compared too.
    fn journal_event(c: &mut Cpu, target: u32, msg: u32) {
        let n = c.bus.read32(JOURNAL + 0xf0);
        if n < 16 {
            let at = JOURNAL_EVENTS + 0x20 * n;
            let words = [
                target,
                c.g[A0][0] as u32,
                c.bus.read32(msg),
                c.bus.read32(msg + 4),
                c.bus.read32(msg + 8),
                c.bus.read32(msg + 0xc),
                // `DispatchMessage(this, msg)` takes two arguments: its `a2` is a stale register.
                if target == 0x003f_0198 {
                    0
                } else {
                    c.g[A2][0] as u32
                },
            ];
            for (i, w) in words.into_iter().enumerate() {
                // A pointer into the stack window is a scratch buffer the two sides lay out at
                // different depths (as the call comparison treats them): journal a marker.
                let stacky = (crate::difftest::SP - 0x4000..crate::difftest::SP).contains(&w);
                c.bus
                    .write32(at + 4 * i as u32, if stacky { 0x5ac0_0000 } else { w });
            }
        }
        c.bus.write32(JOURNAL + 0xf0, n.wrapping_add(1));
    }

    /// The application callbacks (addresses with no function) get their record journaled.
    fn journal_miss(c: &mut Cpu, target: u32) {
        let msg = c.g[A1][0] as u32;
        if [CALLBACK_STATE, CALLBACK_MSG, CALLBACK_OP, CALLBACK_ROST].contains(&target) {
            journal_event(c, target, msg);
        }
        fakes::fake_call(c, target);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated!(
        fake_003f5d88,
        s14,
        OVERRIDE_003F5D88,
        f_003f5d88__generated,
        |c| {
            let v = cfgv(c, CFG_TICK);
            answer(c, v);
        }
    );
    gated!(
        fake_003f5908,
        s14,
        OVERRIDE_003F5908,
        f_003f5908__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003f5638,
        s14,
        OVERRIDE_003F5638,
        f_003f5638__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003f5738,
        s14,
        OVERRIDE_003F5738,
        f_003f5738__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003f5910,
        s14,
        OVERRIDE_003F5910,
        f_003f5910__generated,
        |c| {
            let v = c.g[T0][0];
            c.bus.write64(JOURNAL + 0x90, v);
            answer(c, 0);
        }
    );
    gated!(
        fake_003f5a70,
        s14,
        OVERRIDE_003F5A70,
        f_003f5a70__generated,
        |c| {
            // The typed side takes the record from the owned core: the real peek runs
            // unrecorded (the socket always has a receive pending, so it never starts one).
            fakes::fold(c, ssx3_ee::s14::f_003f5a70__generated);
        }
    );
    gated!(
        fake_003f5c38,
        s14,
        OVERRIDE_003F5C38,
        f_003f5c38__generated,
        |c| {
            let v = c.g[T0][0];
            c.bus.write64(JOURNAL + 0x98, v);
            // Consume the record the peek showed: step the read cursor past it.
            let sess = c.g[A0][0] as u32;
            let read = c.bus.read32(sess + SOCK_READ);
            let buf = c.bus.read32(sess + SOCK_BUF);
            let len = be32(c, buf.wrapping_add(read).wrapping_add(8));
            c.bus.write32(sess + SOCK_READ, read.wrapping_add(len));
            answer(c, 0);
        }
    );
    gated!(
        fake_003efed0,
        s14,
        OVERRIDE_003EFED0,
        f_003efed0__generated,
        |c| {
            let t0 = c.g[T0][0];
            let t1 = c.g[T1][0];
            let t2 = c.g[T2][0];
            c.bus.write64(JOURNAL + 0x60, t0);
            c.bus.write64(JOURNAL + 0x68, t1);
            c.bus.write64(JOURNAL + 0x70, t2);
            answer(c, 0);
        }
    );
    gated!(
        fake_003eff40,
        s14,
        OVERRIDE_003EFF40,
        f_003eff40__generated,
        |c| {
            let msg = c.g[A2][0] as u32;
            journal_event(c, 0x003e_ff40, msg);
            answer(c, 0);
        }
    );
    gated!(
        fake_003f00d8,
        s14,
        OVERRIDE_003F00D8,
        f_003f00d8__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003f0610,
        s14,
        OVERRIDE_003F0610,
        f_003f0610__generated,
        |c| {
            let this = c.g[A0][0] as u32;
            let state = c.g[A1][0] as u32;
            c.sw(this.wrapping_add(8), state as u64);
            answer(c, 0);
        }
    );
    gated!(
        fake_003f0568,
        s14,
        OVERRIDE_003F0568,
        f_003f0568__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003f0198,
        s14,
        OVERRIDE_003F0198,
        f_003f0198__generated,
        |c| {
            let msg = c.g[A1][0] as u32;
            journal_event(c, 0x003f_0198, msg);
            answer(c, 0);
        }
    );
    gated!(
        fake_003f0b50,
        s14,
        OVERRIDE_003F0B50,
        f_003f0b50__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003f0150,
        s14,
        OVERRIDE_003F0150,
        f_003f0150__generated,
        |c| {
            fakes::fold(c, ssx3_ee::s14::f_003f0150__generated);
        }
    );
    gated!(
        fake_003f02d0,
        s14,
        OVERRIDE_003F02D0,
        f_003f02d0__generated,
        |c| {
            let msg = c.g[A1][0] as u32;
            let entry = c.g[A2][0] as u32;
            journal_event(c, 0x003f_02d0, msg);
            // A presence that changes the entry (the scripted `changed` flag).
            if cfgv(c, CFG_MEMCMP) != 0 {
                let b = c.bus.read8(entry.wrapping_add(ROSTER_ENTRY_PRODUCT));
                c.bus
                    .write8(entry.wrapping_add(ROSTER_ENTRY_PRODUCT), b ^ 0x55);
            }
            answer(c, 0);
        }
    );
    gated!(
        fake_003f5470,
        s14,
        OVERRIDE_003F5470,
        f_003f5470__generated,
        |c| {
            let v = cfgv(c, CFG_POLL);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003eb6d8,
        s14,
        OVERRIDE_003EB6D8,
        f_003eb6d8__generated,
        |c| {
            let key = c.g[A1][0] as u32;
            let (slot, bit) = match key {
                BUDDY_TAG_ID => (SLOT_ID, 1u32),
                BUDDY_TAG_SIZE => (SLOT_SIZE, 2u32),
                BUDDY_TAG_USER => (SLOT_USER, 4u32),
                BUDDY_TAG_GROUP => (SLOT_GROUP, 8u32),
                BUDDY_TAG_FUSR => (SLOT_FUSR, 16u32),
                _ => (0u32, 0u32),
            };
            let mask = cfgv(c, CFG_FIND_MASK);
            let v = if bit != 0 && (mask & bit) != 0 {
                field_ptr(slot)
            } else {
                0
            };
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003ecf30,
        s14,
        OVERRIDE_003ECF30,
        f_003ecf30__generated,
        |c| {
            let field = c.g[A0][0] as u32;
            let def = c.g[A1][0] as u32;
            let v = if field == field_ptr(SLOT_ID) {
                cfgv(c, CFG_ID)
            } else if field == field_ptr(SLOT_SIZE) {
                cfgv(c, CFG_SIZE)
            } else {
                def
            };
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003ed378,
        s14,
        OVERRIDE_003ED378,
        f_003ed378__generated,
        |c| {
            // The typed side reads the field text itself: the real function runs unrecorded.
            fakes::fold(c, ssx3_ee::s14::f_003ed378__generated);
        }
    );
    gated!(
        fake_003ebb60,
        s14,
        OVERRIDE_003EBB60,
        f_003ebb60__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let len = (c.g[A1][0] as u32).min(0x100);
            let src = c.g[A2][0] as u32;
            if len > 0 {
                let mut i = 0u32;
                while i + 1 < len {
                    let b = c.bus.read8(src.wrapping_add(i));
                    if b == 0 {
                        break;
                    }
                    c.bus.write8(dst.wrapping_add(i), b);
                    i += 1;
                }
                c.bus.write8(dst.wrapping_add(i), 0);
            }
            answer(c, 0);
        }
    );
    gated!(
        fake_003eec88,
        s14,
        OVERRIDE_003EEC88,
        f_003eec88__generated,
        |c| {
            let v = cfgv(c, CFG_HASH_FIND);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003eeb30,
        s14,
        OVERRIDE_003EEB30,
        f_003eeb30__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003eed08,
        s14,
        OVERRIDE_003EED08,
        f_003eed08__generated,
        |c| {
            let v = cfgv(c, CFG_HASH_DEL);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003ee320,
        s14,
        OVERRIDE_003EE320,
        f_003ee320__generated,
        |c| {
            let v = cfgv(c, CFG_LIST_ADD);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003ee468,
        s14,
        OVERRIDE_003EE468,
        f_003ee468__generated,
        |c| {
            let node = c.g[A1][0] as u32;
            let v = if node == 0 { 0 } else { cfgv(c, CFG_LIST_DATA) };
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003ee560,
        s14,
        OVERRIDE_003EE560,
        f_003ee560__generated,
        |c| {
            let index = c.g[A1][0] as u32;
            let v = if index < 3 {
                c.bus.read32(CFG + CFG_LIST_AT + 4 * index)
            } else {
                0
            };
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_003ee480,
        s14,
        OVERRIDE_003EE480,
        f_003ee480__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003ee600,
        s14,
        OVERRIDE_003EE600,
        f_003ee600__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_003ee620,
        s14,
        OVERRIDE_003EE620,
        f_003ee620__generated,
        |c| {
            let v = cfgv(c, CFG_SORT);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_002591e8,
        s06,
        OVERRIDE_002591E8,
        f_002591e8__generated,
        |c| {
            let v = cfgv(c, CFG_ALLOC);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_00259210,
        s06,
        OVERRIDE_00259210,
        f_00259210__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated!(
        fake_00416404,
        s15,
        OVERRIDE_00416404,
        f_00416404__generated,
        |c| {
            // `BuddyApi_StripUserName` (0x3f0150..0x3f0198) calls it inside its own fold.
            let ra = c.g[RA][0] as u32;
            if (0x003f_0150..0x003f_0198).contains(&ra) {
                return ssx3_ee::s15::f_00416404__generated(c);
            }
            fakes::fold(c, ssx3_ee::s15::f_00416404__generated);
        }
    );
    gated!(
        fake_004166f4,
        s15,
        OVERRIDE_004166F4,
        f_004166f4__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            while i < 0x100 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
            answer(c, 0);
        }
    );
    gated!(
        fake_00416810,
        s15,
        OVERRIDE_00416810,
        f_00416810__generated,
        |c| {
            fakes::fold(c, ssx3_ee::s15::f_00416810__generated);
        }
    );
    gated!(
        fake_00416210,
        s15,
        OVERRIDE_00416210,
        f_00416210__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let len = (c.g[A2][0] as u32).min(0x200);
            for i in 0..len {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            c.g[V0][0] = sx(dst);
            c.pc = c.g[RA][0] as u32;
        }
    );
    gated!(
        fake_00415fc8,
        s15,
        OVERRIDE_00415FC8,
        f_00415fc8__generated,
        |c| {
            fakes::fold(c, ssx3_ee::s15::f_00415fc8__generated);
        }
    );
    gated!(
        fake_003f4528,
        s14,
        OVERRIDE_003F4528,
        f_003f4528__generated,
        |c| {
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                let v = c.g[r][0];
                c.bus.write64(JOURNAL + 8 * i as u32, v);
            }
            let sp = c.g[SP_REG][0] as u32;
            let w0 = c.lw(sp);
            let w8 = c.lw(sp.wrapping_add(8));
            let w16 = c.lw(sp.wrapping_add(0x10));
            c.bus.write64(JOURNAL + 0x40, w0);
            c.bus.write64(JOURNAL + 0x48, w8);
            c.bus.write64(JOURNAL + 0x50, w16);
            c.g[V0][0] = 0x0123_4567_89ab_cdef;
            c.pc = c.g[RA][0] as u32;
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            macro_rules! hook_fake {
                ($name:ident, $shard:ident, $slot:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                };
            }
            hook_fake!(fake_003f5d88, s14, OVERRIDE_003F5D88);
            hook_fake!(fake_003f5908, s14, OVERRIDE_003F5908);
            hook_fake!(fake_003f5638, s14, OVERRIDE_003F5638);
            hook_fake!(fake_003f5738, s14, OVERRIDE_003F5738);
            hook_fake!(fake_003f5910, s14, OVERRIDE_003F5910);
            hook_fake!(fake_003f5a70, s14, OVERRIDE_003F5A70);
            hook_fake!(fake_003f5c38, s14, OVERRIDE_003F5C38);
            hook_fake!(fake_003efed0, s14, OVERRIDE_003EFED0);
            hook_fake!(fake_003eff40, s14, OVERRIDE_003EFF40);
            hook_fake!(fake_003f00d8, s14, OVERRIDE_003F00D8);
            hook_fake!(fake_003f0610, s14, OVERRIDE_003F0610);
            hook_fake!(fake_003f0568, s14, OVERRIDE_003F0568);
            hook_fake!(fake_003f0198, s14, OVERRIDE_003F0198);
            hook_fake!(fake_003f0b50, s14, OVERRIDE_003F0B50);
            hook_fake!(fake_003f0150, s14, OVERRIDE_003F0150);
            hook_fake!(fake_003f02d0, s14, OVERRIDE_003F02D0);
            hook_fake!(fake_003f5470, s14, OVERRIDE_003F5470);
            hook_fake!(fake_003eb6d8, s14, OVERRIDE_003EB6D8);
            hook_fake!(fake_003ecf30, s14, OVERRIDE_003ECF30);
            hook_fake!(fake_003ed378, s14, OVERRIDE_003ED378);
            hook_fake!(fake_003ebb60, s14, OVERRIDE_003EBB60);
            hook_fake!(fake_003eec88, s14, OVERRIDE_003EEC88);
            hook_fake!(fake_003eeb30, s14, OVERRIDE_003EEB30);
            hook_fake!(fake_003eed08, s14, OVERRIDE_003EED08);
            hook_fake!(fake_003ee320, s14, OVERRIDE_003EE320);
            hook_fake!(fake_003ee468, s14, OVERRIDE_003EE468);
            hook_fake!(fake_003ee560, s14, OVERRIDE_003EE560);
            hook_fake!(fake_003ee480, s14, OVERRIDE_003EE480);
            hook_fake!(fake_003ee600, s14, OVERRIDE_003EE600);
            hook_fake!(fake_003ee620, s14, OVERRIDE_003EE620);
            hook_fake!(fake_002591e8, s06, OVERRIDE_002591E8);
            hook_fake!(fake_00259210, s06, OVERRIDE_00259210);
            hook_fake!(fake_00416404, s15, OVERRIDE_00416404);
            hook_fake!(fake_004166f4, s15, OVERRIDE_004166F4);
            hook_fake!(fake_00416810, s15, OVERRIDE_00416810);
            hook_fake!(fake_00416210, s15, OVERRIDE_00416210);
            hook_fake!(fake_00415fc8, s15, OVERRIDE_00415FC8);
            hook_fake!(fake_003f4528, s14, OVERRIDE_003F4528);
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- DirtyRpc_Call boundary. ---------------------------------------------------------------

    fn old_dirty_rpc_call(c: &mut Cpu) {
        ssx3_ee::s14::f_003f4c68__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_dirty_rpc_call(c: &mut Cpu) {
        a_dirty_rpc_call(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn dirty_rpc_call_boundary() {
        // Branches: whole-register forwarding of a0-a3 and t0-t3, caller stack words +0/+8 and a3
        // at +0x10, whole 64-bit v0 pass-through. The fake DirtyRpc_Send journals every forwarded
        // lane and the three stack words into RAM so the boundary oracle checks them.
        fakes::boundary(old_dirty_rpc_call, new_dirty_rpc_call, 24, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f4c68, 0);
            c.pc = 0x003f_4c68;
            c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
            put32(c, STACK, r.next_u32());
            put32(c, STACK + 8, r.next_u32());
            put32(c, STACK + 0x10, r.next_u32());
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                let lo = r.next_u32();
                let hi = if i == 3 || (seed + i as u32) % 3 == 0 {
                    r.next_u32()
                } else if (seed + i as u32) & 1 == 0 {
                    0
                } else {
                    u32::MAX
                };
                c.g[reg][0] = (hi as u64) << 32 | lo as u64;
            }
            arm(c);
        });
    }

    // --- DirtyRpc_InitRequest boundary. --------------------------------------------------------

    fn old_dirty_rpc_init_request(c: &mut Cpu) {
        ssx3_ee::s14::f_003f4c98__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_dirty_rpc_init_request(c: &mut Cpu) {
        a_dirty_rpc_init_request(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn dirty_rpc_init_request_boundary() {
        // Branches: cached entry accepted (return 0); stale on module mismatch, function-tag
        // mismatch, negative index, index >= 129, entry id mismatch, entry module mismatch;
        // client table empty (return -1); table walk skips mismatched module tags and a matching
        // module with wrong function tag, matches a function tag and copies the entry index and
        // id (return 1), or exhausts (return -1); whole 64-bit module/func tag comparisons
        // (noncanonical high words), idx 128 boundary and high-word pointer bits ignored.
        fakes::boundary_mapped(
            old_dirty_rpc_init_request,
            new_dirty_rpc_init_request,
            128,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f4c98, 0);
                c.pc = 0x003f_4c98;
                c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
                for i in 0..16u32 {
                    put32(c, CLIENTS + 4 * i, 0);
                }
                for i in 0..4u32 {
                    put32(c, REQ + 4 * i, 0);
                }
                let mods = [0x1111u32, 0x2222, 0x3333, 0x4444];
                let funcs = [0xaaaa_u32, 0xbbbb, 0xcccc, 0xdddd];
                for i in 0..4u32 {
                    let e = CLIENTS + i * CLIENT_SIZE;
                    put32(c, e + CLIENT_INDEX, i + 1);
                    put32(c, e + CLIENT_SERVER, mods[i as usize]);
                    put32(c, e + CLIENT_KEY, funcs[i as usize]);
                    put32(c, e + CLIENT_ID, 0x100 + i);
                }
                let case = seed % 16;
                let mut n_entries = 3u32;
                let mut req_idx = 0u32;
                let mut req_server = mods[0];
                let mut req_key = funcs[0];
                let mut req_id = 0x100u32;
                let mut module_tag = mods[0];
                let mut func_tag = funcs[0];
                let mut module_hi = 0u64;
                let mut func_hi = 0u64;
                let mut req_hi = 0u64;
                let mut custom_beg: Option<u32> = None;
                match case {
                    0 => {} // cached accepted
                    1 => {
                        // cached module mismatch -> search finds entry 1
                        req_server = mods[0];
                        module_tag = mods[1];
                        func_tag = funcs[1];
                        req_idx = 0;
                    }
                    2 => {
                        // cached key mismatch -> search finds entry 1
                        req_server = mods[1];
                        req_key = funcs[0];
                        module_tag = mods[1];
                        func_tag = funcs[1];
                        req_idx = 1;
                    }
                    3 => {
                        // stale by negative cached index -> search finds entry 0
                        req_idx = 0xffff_ffff;
                    }
                    4 => {
                        // stale by index 129 -> search finds entry 0
                        req_idx = 129;
                    }
                    5 => {
                        // cached entry's id word mismatch -> search finds entry 0
                        req_id = 0x999;
                    }
                    6 => {
                        // cached entry's module word mismatch -> search misses
                        put32(c, CLIENTS + CLIENT_SERVER, 0x7777);
                    }
                    7 => {
                        // search: empty table -> -1
                        n_entries = 0;
                        req_server = 0;
                        module_tag = 0x5555;
                        func_tag = 0x5555;
                        req_idx = 0;
                    }
                    8 => {
                        // search: match on entry 2 (skip 0 and 1)
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[2];
                        func_tag = funcs[2];
                    }
                    9 => {
                        // search: same module, wrong func, then end -> -1
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[1];
                        func_tag = 0x9999;
                    }
                    10 => {
                        // high-word module tag mismatch (whole-register compare) -> -1
                        req_server = 0;
                        req_idx = 0;
                        module_hi = 0x1_0000_0000u64;
                        module_tag = mods[0];
                        func_tag = funcs[0];
                    }
                    11 => {
                        // high-word func tag mismatch, stored low word matches entry 0 -> 1
                        module_tag = mods[0];
                        func_hi = 0x2_0000_0000u64;
                        func_tag = funcs[0];
                    }
                    12 => {
                        // high-word pointer bits ignored by address casts; cached accept
                        req_idx = 1;
                        req_server = mods[1];
                        req_key = funcs[1];
                        req_id = 0x101;
                        module_tag = mods[1];
                        func_tag = funcs[1];
                        req_hi = 0xdead_beef_0000_0000u64;
                    }
                    13 => {
                        // search match entry 0 copies index and id
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[0];
                        func_tag = funcs[0];
                    }
                    14 => {
                        // idx 128 boundary accepted, custom table base
                        req_idx = 128;
                        req_server = mods[0];
                        req_key = funcs[0];
                        req_id = 0x100;
                        module_tag = mods[0];
                        func_tag = funcs[0];
                        custom_beg = Some(CLIENTS.wrapping_sub(128 * CLIENT_SIZE));
                    }
                    _ => {
                        // search: entry 0 same module/wrong func, entry 1 matches
                        put32(c, CLIENTS + CLIENT_SIZE + CLIENT_SERVER, mods[0]);
                        put32(c, CLIENTS + CLIENT_SIZE + CLIENT_KEY, funcs[1]);
                        req_server = 0;
                        req_idx = 0;
                        module_tag = mods[0];
                        func_tag = funcs[1];
                    }
                }
                let beg = custom_beg.unwrap_or(CLIENTS);
                let end = if let Some(b) = custom_beg {
                    b + n_entries * CLIENT_SIZE
                } else {
                    CLIENTS + n_entries * CLIENT_SIZE
                };
                put32(c, DIRTY_RPC_STATE + DIRTY_RPC_CLIENTS, beg);
                put32(c, DIRTY_RPC_STATE + DIRTY_RPC_CLIENTS_END, end);
                put32(c, REQ + REQ_INDEX, req_idx);
                put32(c, REQ + REQ_SERVER, req_server);
                put32(c, REQ + REQ_KEY, req_key);
                put32(c, REQ + REQ_ID, req_id);
                c.g[A0][0] = req_hi | REQ as u64;
                c.g[A1][0] = module_tag as u64 | module_hi;
                c.g[A2][0] = func_tag as u64 | func_hi;
                c.g[A3][0] = 0;
                arm(c);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BuddyApi_Process boundary. ----------------------------------------

    fn reset_buddy(c: &mut Cpu) {
        for i in 0..(0x520u32 / 4) {
            put32(c, BUDDY + 4 * i, 0);
        }
        for i in 0..8u32 {
            put32(c, LOOKUP + 4 * i, 0);
        }
        for i in 0..4u32 {
            put32(c, ROSTER + 4 * i, 0);
            put32(c, HASH + 4 * i, 0);
        }
        c.bus.write8(DATA_PKT, 0);
        c.sw(LOOKUP + 4, 0x1234_5678);
        c.sw(LOOKUP + 8, POLL_TARGET as u64);
        c.sw(LOOKUP + 0xc, CALLBACK_RELEASE as u64);
    }

    fn init_entries(c: &mut Cpu) {
        for base in [ENTRY, ENTRY_UNAL, ENTRY2, ENTRY_A, ENTRY_B, ENTRY_C] {
            for i in 0..(0xc0u32 / 4) {
                put32(c, base + 4 * i, 0);
            }
        }
        put32(c, ENTRY_A + ROSTER_ENTRY_FLAGS, 0);
        put32(c, ENTRY_A + ROSTER_ENTRY_OP_ID, 1);
        put32(c, ENTRY_B + ROSTER_ENTRY_FLAGS, 0x1_0000);
        put32(c, ENTRY_B + ROSTER_ENTRY_OP_ID, 6);
        put32(c, ENTRY_C + ROSTER_ENTRY_FLAGS, 0x1_0000);
        put32(c, ENTRY_C + ROSTER_ENTRY_OP_ID, 7);
    }

    fn setup_process(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f17d8, 0);
        c.pc = 0x003f_17d8;
        c.hooks.miss = journal_miss;
        c.g[A0][0] = BUDDY as u64;
        c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
        // zero the old frame's stack window (stack words the old body never writes)
        for i in 0..0x200u32 {
            put32(c, STACK.wrapping_sub(0x400) + 4 * i, 0);
        }
        // default config
        for i in 0..0x100u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x200u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        reset_buddy(c);
        init_entries(c);

        let case = seed % 48;
        let variant = (seed / 48) & 1;
        let tick = 100u32;
        cfg(c, CFG_TICK, tick);
        cfg(c, CFG_GROUP_KIND, 0);
        cfg(c, CFG_FIND_MASK, 0x1f);
        cfg(c, CFG_ID, 1);
        cfg(c, CFG_SIZE, 1);
        cfg(c, CFG_NAME_KIND, 0);
        cfg(c, CFG_FUSR_KIND, 0);
        cfg(c, CFG_ALLOC, ENTRY2);
        cfg(c, CFG_LIST_ADD, 0x10);
        cfg(c, CFG_LIST_DATA, ENTRY);
        cfg(c, CFG_HASH_FIND, 0x20);
        cfg(c, CFG_HASH_DEL, 0x30);
        cfg(c, CFG_LIST_AT + 0x0, 0);
        cfg(c, CFG_LIST_AT + 0x4, 0);
        cfg(c, CFG_LIST_AT + 0x8, 0);
        cfg(c, CFG_PKT_DATA, DATA_PKT);
        cfg(c, CFG_PKT_KIND, 0x5858_5858);
        cfg(c, CFG_PKT_CODE, 0);
        cfg(c, CFG_PEEK_LEN, 4);
        cfg(c, CFG_STATE, 0);
        cfg(c, CFG_ROSTER_LIST, ROSTER);
        cfg(c, CFG_ROSTER_LEFT, 1);

        let mut state_fn = 0u32;
        let mut lookup = 0u32;
        let mut poll = 0i32;
        let mut timeout = 0u32;
        let mut state = 0u32;
        let mut pres_due = 0u32;
        let mut roster_fn = 0u32;
        let mut roster_left = 1u32;
        let mut accept_dotted = 0u32;
        let mut msg_fn = 0u32;
        let mut debug_fn = 0u32;
        let mut peek_has = 0u32;
        let mut pkt_kind = 0x5858_5858u32;
        let mut pkt_code = 0u32;
        let pkt_data = DATA_PKT;
        let mut peek_len = 4u32;
        let mut sort = 0i32;
        let mut memcmp = 0i32;
        let mut find_mask = 0x1fu32;
        let mut id = 1u32;
        let mut size = 1u32;
        let mut name_kind = 0u32;
        let mut fusr_kind = 0u32;
        let mut hash_find = 0x20u32;
        let hash_del = 0x30u32;
        let mut list_add = 0x10u32;
        let mut list_data = ENTRY;
        let mut list_at = [0u32; 3];
        let mut alloc = ENTRY2;
        let mut strlen = 3u32;
        let mut strchr = 0u32;
        let mut ops: [(u32, u32, u32); 3] = [(0, 0, 0); 3]; // (fn, deadline, arg)

        match case {
            // Pre-packet states and timeout/poll/cancel/roster-end branches.
            0 => {}
            1 => timeout = 200,
            2 => timeout = 50,
            3 => {
                state_fn = CALLBACK_STATE;
            }
            4 => {
                state_fn = CALLBACK_STATE;
                lookup = LOOKUP;
                poll = 0;
            }
            5 => {
                state_fn = CALLBACK_STATE;
                lookup = LOOKUP;
                poll = 1;
            }
            6 => {
                state_fn = CALLBACK_STATE;
                lookup = LOOKUP;
                poll = -1;
            }
            7 => {
                state = 5;
                pres_due = 0;
                ops = [(0, 0, 0); 3];
            }
            8 => {
                state = 5;
                pres_due = 50;
                ops = [(CALLBACK_OP, 0, 0x41), (CALLBACK_OP, 200, 0x42), (0, 0, 0)];
            }
            9 => {
                state = 5;
                pres_due = 200;
                ops = [(0, 0, 0), (CALLBACK_OP, 200, 0x52), (CALLBACK_OP, 50, 0x53)];
            }
            10 => {
                state = 6;
                ops = [(0, 0, 0), (CALLBACK_OP, 0, 0x62), (CALLBACK_OP, 0, 0x63)];
            }
            11 => {
                state = 3;
                ops = [(CALLBACK_OP, 0, 0x71), (0, 0, 0), (0, 0, 0)];
            }
            12 => {
                state = 5;
                pres_due = 200;
                roster_fn = CALLBACK_ROST;
                sort = 0;
            }
            13 => {
                state = 5;
                pres_due = 0;
                roster_fn = CALLBACK_ROST;
                sort = 1;
            }
            // Packet handlers.
            14 => {
                peek_has = 1;
                pkt_kind = 0xffff_ffff;
                pkt_code = 0xffff_ffff;
                peek_len = 0;
            }
            15 => {
                peek_has = 1;
                debug_fn = 1;
                pkt_kind = 0xffff_ffff;
                pkt_code = 0xfefe_fefe;
                peek_len = 5;
            }
            16 => {
                peek_has = 1;
                debug_fn = 1;
                pkt_kind = 0xffff_ffff;
                pkt_code = 7;
                peek_len = 5;
            }
            17 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_PING;
                pkt_code = 0xdead_beef;
                peek_len = 4;
            }
            18 => {
                peek_has = 1;
                state_fn = CALLBACK_STATE;
                timeout = 200;
                pkt_kind = BUDDY_KIND_AUTH;
                pkt_code = 0;
            }
            19 => {
                peek_has = 1;
                state_fn = CALLBACK_STATE;
                pkt_kind = BUDDY_KIND_AUTH;
                pkt_code = 1;
            }
            20 => {
                peek_has = 1;
                msg_fn = CALLBACK_MSG;
                pkt_kind = BUDDY_KIND_RECV;
            }
            21 => {
                peek_has = 1;
                msg_fn = 0;
                pkt_kind = BUDDY_KIND_RECV;
            }
            22 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_SEND;
                ops = [(0, 0, 0), (0, 0, 0), (CALLBACK_OP, 0, 0x222)];
            }
            23 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_SEND;
                ops = [(0, 0, 0), (0, 0, 0), (0, 0, 0)];
            }
            24 => {
                peek_has = 1;
                msg_fn = CALLBACK_MSG;
                pkt_kind = BUDDY_KIND_ADMN;
            }
            25 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RGET;
                find_mask = 0x3;
                id = 2;
                size = 0;
                roster_fn = CALLBACK_ROST;
                sort = 0;
            }
            26 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RGET;
                find_mask = 0x3;
                id = 2;
                size = if variant == 0 { 3 } else { 0 };
            }
            27 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RGET;
                find_mask = 0x3;
                id = 1;
                size = 3;
            }
            28 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_ROST;
                find_mask = 0x1d;
                id = 1;
                accept_dotted = 0;
                strchr = 0;
                hash_find = 0x20;
                list_data = ENTRY;
                if variant == 1 {
                    find_mask = 0x15; // GROUP missing
                }
            }
            29 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_ROST;
                find_mask = 0x0d; // ID|USER|GROUP
                id = 2;
                roster_left = 1;
                accept_dotted = 1;
                strchr = 0;
                hash_find = 0;
                strlen = 3;
                alloc = ENTRY2;
                list_add = 0x11;
                list_data = ENTRY2;
                if variant == 1 {
                    roster_left = 2;
                }
                roster_fn = CALLBACK_ROST;
                sort = 0;
            }
            30 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_ROST;
                find_mask = 0x1d;
                id = 3;
                accept_dotted = 0;
                strchr = 0x1234;
                hash_find = 0x20;
                list_data = ENTRY;
                if variant == 1 {
                    // A dotted name is accepted.
                    accept_dotted = 1;
                }
            }
            31 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_ROST;
                find_mask = 0x1d;
                id = 1;
                cfg(c, CFG_ROSTER_LIST, 0);
            }
            32 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_ROST;
                find_mask = 0x1d;
                id = 1;
                hash_find = 0;
                strlen = 0x20;
            }
            33 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_PGET;
                find_mask = 0x0c;
                hash_find = 0x20;
                list_data = ENTRY;
                memcmp = 0;
            }
            34 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_PGET;
                find_mask = 0x0c;
                hash_find = 0x20;
                list_data = ENTRY_UNAL;
                memcmp = 1;
            }
            35 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_PGET;
                find_mask = 0x0c;
                cfg(c, CFG_ROSTER_LIST, 0);
            }
            36 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_PGET;
                find_mask = 0x0c;
                hash_find = 0;
            }
            37 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_PGET;
                find_mask = 0x0c;
                hash_find = 0x20;
                list_data = 0;
            }
            38 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RADD;
                find_mask = 0x01;
                id = 7;
                pkt_code = 1;
                list_at = [ENTRY_A, ENTRY_B, ENTRY_C];
                ops = [(CALLBACK_OP, 0, 0x444), (0, 0, 0), (0, 0, 0)];
            }
            39 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RADD;
                find_mask = 0x01;
                id = 7;
                pkt_code = 1;
                list_at = [ENTRY_A, ENTRY_B, ENTRY_C];
                ops = [(0, 0, 0); 3];
            }
            40 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RADD;
                find_mask = 0x11; // ID + FUSR
                id = 7;
                pkt_code = 0;
                list_at = [ENTRY_A, ENTRY_C, 0];
                fusr_kind = 0;
                strlen = 3;
                ops = [(CALLBACK_OP, 0, 0x555), (0, 0, 0), (0, 0, 0)];
            }
            41 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RADD;
                find_mask = 0x11;
                id = 7;
                pkt_code = 0;
                list_at = [ENTRY_A, ENTRY_C, 0];
                if variant == 0 {
                    fusr_kind = 2; // empty
                    ops = [(CALLBACK_OP, 0, 0x666), (0, 0, 0), (0, 0, 0)];
                } else {
                    fusr_kind = 0;
                    strlen = 0x20;
                    ops = [(0, 0, 0); 3];
                }
            }
            42 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RADD;
                find_mask = 0x01;
                id = 7;
                pkt_code = 0;
                list_at = [0, 0, 0];
            }
            43 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RADD;
                find_mask = 0x01;
                id = 7;
                cfg(c, CFG_ROSTER_LIST, 0);
            }
            44 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RDEL;
                find_mask = 0x01;
                id = 9;
                ops = [(0, 0, 0), (CALLBACK_OP, 0, 0x777), (0, 0, 0)];
                put32(c, BUDDY + BUDDY_OP_SLOT_DEL + BUDDY_OP_ID, 9);
            }
            45 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RDEL;
                find_mask = 0x01;
                id = 8;
                ops = [(0, 0, 0), (CALLBACK_OP, 0, 0x777), (0, 0, 0)];
                put32(c, BUDDY + BUDDY_OP_SLOT_DEL + BUDDY_OP_ID, 9);
            }
            46 => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RDEL;
                find_mask = 0x01;
                id = 9;
                put32(c, BUDDY + BUDDY_OP_SLOT_DEL + BUDDY_OP_ID, 9);
            }
            _ => {
                peek_has = 1;
                pkt_kind = BUDDY_KIND_RADD;
                find_mask = 0x11;
                id = 7;
                pkt_code = 0;
                list_at = [ENTRY_A, ENTRY_C, 0];
                fusr_kind = 0;
                strlen = 3;
                ops = [(0, 0, 0); 3];
            }
        }

        // Names are real field text: a dotted name, a 40-character name (cut to 31) and names
        // with `@host` / `/resource` suffixes replace the scripted `strchr`/`strlen` answers
        // (`strlen >= 0x20` cannot happen with a 32-byte name buffer: that branch is unreached).
        if strchr != 0 {
            name_kind = 1;
        }
        if strlen >= 0x20 {
            name_kind = 8;
            fusr_kind = 8;
        }
        let strip_kind = [0u32, 5, 6, 7][((seed / 96) % 4) as usize];
        if name_kind == 0 {
            name_kind = strip_kind;
        }
        if fusr_kind == 0 {
            fusr_kind = strip_kind;
        }
        write_text(c, field_ptr(SLOT_USER), name_kind);
        write_text(c, field_ptr(SLOT_FUSR), fusr_kind);
        let group_kind = cfgv(c, CFG_GROUP_KIND);
        write_text(c, field_ptr(SLOT_GROUP), group_kind);

        // The received packet: one record in the session's receive buffer (with a receive
        // pending, so a peek of the drained buffer answers -1 and starts nothing).
        put32(c, SESSION + SOCK_PENDING, 1);
        put32(c, SESSION + SOCK_READ, 0);
        put32(c, SESSION + SOCK_SIZE, 0x100);
        put32(c, SESSION + SOCK_BUF, PKT_BUF);
        let fill = if peek_has != 0 { 12 + peek_len } else { 0 };
        put32(c, SESSION + SOCK_FILL, fill);
        if peek_has != 0 {
            put_be32(c, PKT_BUF, pkt_kind);
            put_be32(c, PKT_BUF + 4, pkt_code);
            put_be32(c, PKT_BUF + 8, 12 + peek_len);
            for i in 0..peek_len {
                c.bus.write8(PKT_BUF + 12 + i, b'a' + i as u8);
            }
        }

        // Write config and object state.
        cfg(c, CFG_POLL, poll as u32);
        cfg(c, CFG_STATE, state);
        cfg(c, CFG_TIMEOUT, timeout);
        cfg(c, CFG_PRES_DUE, pres_due);
        cfg(c, CFG_PEEK_HAS, peek_has);
        cfg(c, CFG_PKT_KIND, pkt_kind);
        cfg(c, CFG_PKT_CODE, pkt_code);
        cfg(c, CFG_PKT_DATA, pkt_data);
        cfg(c, CFG_PEEK_LEN, peek_len);
        cfg(c, CFG_DEBUG_FN, debug_fn);
        cfg(c, CFG_SORT, sort as u32);
        cfg(c, CFG_MEMCMP, memcmp as u32);
        cfg(c, CFG_FIND_MASK, find_mask);
        cfg(c, CFG_ID, id);
        cfg(c, CFG_SIZE, size);
        cfg(c, CFG_NAME_KIND, name_kind);
        cfg(c, CFG_FUSR_KIND, fusr_kind);
        cfg(c, CFG_HASH_FIND, hash_find);
        cfg(c, CFG_HASH_DEL, hash_del);
        cfg(c, CFG_LIST_ADD, list_add);
        cfg(c, CFG_LIST_DATA, list_data);
        for (i, v) in list_at.iter().copied().enumerate() {
            cfg(c, CFG_LIST_AT + 4 * i as u32, v);
        }
        cfg(c, CFG_ALLOC, alloc);
        cfg(c, CFG_ACCEPT_DOTTED, accept_dotted);
        cfg(c, CFG_ROSTER_LEFT, roster_left);

        put32(c, BUDDY + BUDDY_LOOKUP, lookup);
        put32(c, BUDDY + BUDDY_ARIES, SESSION);
        put32(c, BUDDY + BUDDY_STATE, state);
        put32(c, BUDDY + BUDDY_LOGIN_DEADLINE, timeout);
        put32(c, BUDDY + BUDDY_PORT, 0x1f90);
        put32(c, BUDDY + BUDDY_ACCEPT_DOTTED, accept_dotted);
        put32(c, BUDDY + BUDDY_PRESENCE_DUE, pres_due);
        put32(c, BUDDY + BUDDY_ROSTER_HASH, HASH);
        let roster_list_cfg = cfgv(c, CFG_ROSTER_LIST);
        put32(c, BUDDY + BUDDY_ROSTER_LIST, roster_list_cfg);
        put32(c, BUDDY + BUDDY_MESSAGE_ARG, 0x111);
        put32(c, BUDDY + BUDDY_MESSAGE_FN, msg_fn);
        put32(c, BUDDY + BUDDY_ROSTER_ARG, 0x222);
        put32(c, BUDDY + BUDDY_ROSTER_FN, roster_fn);
        put32(c, BUDDY + BUDDY_ROSTER_LEFT, roster_left);
        put32(c, BUDDY + BUDDY_STATE_ARG, 0x333);
        put32(c, BUDDY + BUDDY_STATE_FN, state_fn);
        put32(c, BUDDY + BUDDY_DEBUG_FN, debug_fn);
        for (i, (op_fn, deadline, arg)) in ops.iter().copied().enumerate() {
            let slot = BUDDY + BUDDY_OPS + i as u32 * BUDDY_OP_SIZE;
            put32(c, slot + BUDDY_OP_TAG, 0x6164_6475);
            put32(c, slot + BUDDY_OP_ID, 100 + i as u32);
            put32(c, slot + BUDDY_OP_DEADLINE, deadline);
            put32(c, slot + BUDDY_OP_ARG, arg);
            put32(c, slot + BUDDY_OP_FN, op_fn);
        }
        if (44..=46).contains(&case) {
            put32(c, BUDDY + BUDDY_OP_SLOT_DEL + BUDDY_OP_ID, 9);
        }
        // PGET copy source entries: mark show/fields for debug and parse.
        put32(c, ENTRY + ROSTER_ENTRY_FLAGS, 2);
        put32(c, ENTRY_UNAL + ROSTER_ENTRY_FLAGS, 2);
        c.bus.write8(ENTRY + ROSTER_ENTRY_SHOW, 3);
        c.bus.write8(ENTRY_UNAL + ROSTER_ENTRY_SHOW, 5);
        put32(c, ENTRY2 + ROSTER_ENTRY_FLAGS, 0);
        put32(c, ENTRY_A + ROSTER_ENTRY_OP_ID, 1);
        put32(c, ENTRY_B + ROSTER_ENTRY_OP_ID, 6);
        put32(c, ENTRY_C + ROSTER_ENTRY_OP_ID, 7);

        arm(c);
    }

    fn old_buddy_api_process(c: &mut Cpu) {
        ssx3_ee::s14::f_003f17d8__generated(c);
    }

    fn new_buddy_api_process(c: &mut Cpu) {
        a_buddy_api_process(c);
    }

    #[test]
    fn buddy_api_process_boundary() {
        // The old body against the native one over 48 scenarios x 2 variants x 4 name suffixes
        // (bare, `@host`, `/res`, both). Branches: state_fn/lookup/poll (0, >0, <0) connect/close,
        // login deadline (zero/future/past), state 5 presence due (zero/future/now), op deadlines
        // (idle/zero/future/past), cancel loop in states 6 and 3, peek loop no packet, all packet
        // handlers (link up/down/other, PING, AUTH code 0/1, RECV cb/no cb, SEND cb/no cb, ADMN,
        // RGET id 2 size 0/3 and other id, ROST existing/new/dotted skip/list 0/unset group, PGET
        // aligned/unaligned same/changed/list 0/no node/no entry, RADD refused cb/no cb, accepted
        // rename/empty/no cb/no entry/list 0, RDEL match/mismatch/no fn), endr, roster sort >0 /
        // <=0, and the post-loop rost report. The real `ProtoAriesPeek`, `TagFieldGetString`,
        // `BuddyApi_StripUserName`, `strchr`, `strlen` and `memcmp` run unrecorded on the old
        // side (`fakes::fold`); the typed side reads the same session buffer, field text and
        // entry bytes natively. The callbacks' event records are journaled. Not reached: the
        // `strlen >= 0x20` name branches (a 32-byte buffer holds at most 31 characters) and the
        // peek's own "start a receive" path (a receive is always pending).
        fakes::boundary(
            old_buddy_api_process,
            new_buddy_api_process,
            384,
            &setup_process,
        );
    }
}
