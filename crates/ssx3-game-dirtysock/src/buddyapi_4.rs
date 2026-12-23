//! `buddyapi_4` (dirtysock): the buddy client's per-tick driver and two DirtyRpc wrappers.
//!
//! Rewritten here (`TYPED`):
//! - `DirtyRpc_Call` (0x003f4c68): forwards all eight register arguments and the two caller stack
//!   words, plus `a3` as the third stack word, to `DirtyRpc_Send` (0x003f4528).
//! - `DirtyRpc_InitRequest` (0x003f4c98): binds a request header to a cached client-table entry or
//!   searches the client table (`queue.beg`/`queue.end` in the `DirtyRpc` state block).
//!
//! Held out of `TYPED` under Rule 4 (implemented and boundary-tested here for the record):
//! `BuddyApi_Process` (0x003f17d8). Its private guest-stack frame carries the 0x20-byte user name
//! buffer at `frame+0` written by the legacy `TagFieldGetString` / `BuddyApi_StripUserName`
//! callees, read back by typed code (`lb name[0]`, `strlen(name)`) and passed across calls
//! (`HashFindStr`, `HashAddStr`, `TagFieldDupl`, ...); the 16-byte event record at `frame+0x20`
//! is built by typed code but its kind/code fields at `frame+0x24`/`frame+0x28` and the data
//! pointer at `frame+0xf0` are written by the legacy `NetSession_peek` callee and read back by
//! typed code and passed to the message callbacks / `BuddyApi_ParsePresence` / `BuddyApi_SendPacket`
//! / `BuddyApi_DispatchMessage`; and the 0xb8-byte old-entry copy at `frame+0x30` is filled by
//! typed code and passed to legacy `memcmp` (a one-call lent buffer, accepted on its own).
//! The old body stays installed.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves,
//! event back-edge delivery / dispatcher resume entries, and stale argument registers left for
//! callees that ignore them. Kernel services: none (the DirtyRpc wrappers' callees are guest
//! functions; no semaphore/thread/alarm calls are made here).

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const DIRTY_RPC_SEND: u32 = 0x003f_4528;
const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const PROTO_ARIES_NOP: u32 = 0x003f_5908;
const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_PEEK: u32 = 0x003f_5a70;
const PROTO_ARIES_RECV: u32 = 0x003f_5c38;
const BUDDY_API_DEBUG_PRINTF: u32 = 0x003e_fed0;
const BUDDY_API_DEBUG_PACKET: u32 = 0x003e_ff40;
const BUDDY_API_SEND_PACKET: u32 = 0x003f_00d8;
const BUDDY_API_SET_STATE: u32 = 0x003f_0610;
const BUDDY_API_SEND_PRESENCE: u32 = 0x003f_0568;
const BUDDY_API_DISPATCH_MESSAGE: u32 = 0x003f_0198;
const BUDDY_API_DISCONNECT: u32 = 0x003f_0b50;
const BUDDY_API_STRIP_USER_NAME: u32 = 0x003f_0150;
const BUDDY_API_PARSE_PRESENCE: u32 = 0x003f_02d0;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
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
const LIBC_STRCHR: u32 = 0x0041_6404;
const LIBC_STRCPY: u32 = 0x0041_66f4;
const LIBC_STRLEN: u32 = 0x0041_6810;
const LIBC_MEMSET: u32 = 0x0041_6210;
const LIBC_MEMCMP: u32 = 0x0041_5fc8;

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

/// `BuddyApi_Process`'s private guest frame (held under Rule 4).
const PROCESS_FRAME: u32 = 0x1a0;
const PROCESS_NAME: u32 = 0x00;
const PROCESS_MSG: u32 = 0x20;
const PROCESS_MSG_KIND: u32 = 0x24;
const PROCESS_MSG_CODE: u32 = 0x28;
const PROCESS_MSG_DATA: u32 = 0x2c;
const PROCESS_ENTRY_COPY: u32 = 0x30;
const PROCESS_ROSTER_DONE: u32 = 0xf4;
const PROCESS_PEEK_DATA: u32 = 0xf0;
const ROSTER_ENTRY_SIZE: u32 = 0xb8;
const ROSTER_ENTRY_COPY_END: u32 = 0xa0;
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
    let key = c.lw(r.wrapping_add(REQ_KEY));
    let found = find_client(c, module_tag, key);
    let (index, id) = found.unwrap_or_default();
    c.sw(r, index);
    c.sw(r.wrapping_add(REQ_ID), id);
    Ok(if found.is_some() { 1 } else { u64::MAX })
}

/// The index and the id of the first client of this module and function.
fn find_client(c: &mut Cpu, module: u64, function: u64) -> Option<(u64, u64)> {
    let end = c.lw(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_CLIENTS_END));
    let mut at = c.lw(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_CLIENTS));
    while at != end {
        let entry = at as u32;
        if c.lw(entry.wrapping_add(CLIENT_SERVER)) == module
            && c.lw(entry.wrapping_add(CLIENT_KEY)) == function
        {
            let index = c.lw(entry.wrapping_add(CLIENT_INDEX));
            return Some((index, c.lw(entry.wrapping_add(CLIENT_ID))));
        }
        at = sx(entry.wrapping_add(CLIENT_SIZE));
    }
    None
}

// --- Requests that wait for their answer. ------------------------------------------------------

/// Where most senders keep the answer in their frame.
pub(crate) const ANSWER: u32 = 0x20;

/// A request to a module on the I/O processor. The sender waits until it completes. Its frame
/// holds the request record and the two stack words of `DirtyRpc_Call`.
pub(crate) struct Request {
    sp: u32,
    record: u32,
}

impl Request {
    /// Where most senders keep the record in their frame.
    const RECORD: u32 = 0x10;

    pub(crate) fn new(c: &mut Cpu, sp: u32, module: &[u8; 4], function: &[u8; 4]) -> Self {
        Self::at(c, sp, Self::RECORD, module, function)
    }

    pub(crate) fn at(
        c: &mut Cpu,
        sp: u32,
        offset: u32,
        module: &[u8; 4],
        function: &[u8; 4],
    ) -> Self {
        let [module, function] = [module, function].map(|tag| sx(u32::from_be_bytes(*tag)));
        let (index, id) = find_client(c, module, function).unwrap_or_default();
        let record = sp.wrapping_add(offset);
        c.sw(record.wrapping_add(REQ_INDEX), index);
        c.sw(record.wrapping_add(REQ_SERVER), module);
        c.sw(record.wrapping_add(REQ_KEY), function);
        c.sw(record.wrapping_add(REQ_ID), id);
        Self { sp, record }
    }

    /// Send it with `args` in `a1`..`t3`. The answer goes to the word at `answer`, unless that
    /// is 0. Returns what the send returns.
    pub(crate) fn send(&self, c: &mut Cpu, answer: u32, args: [u64; 7]) -> R<u64> {
        const WAIT: u64 = 1;
        c.sw(self.sp, WAIT);
        c.sw(self.sp.wrapping_add(8), sx(answer));
        let [a1, a2, a3, t0, t1, t2, t3] = args;
        let record = sx(self.record);
        call_wide(c, DIRTY_RPC_CALL, [record, a1, a2, a3, t0, t1, t2, t3])
    }

    /// Send it and return its answer, which it writes to the word at `at` in the sender's frame.
    pub(crate) fn ask(&self, c: &mut Cpu, at: u32, args: [u64; 7]) -> R<u64> {
        let answer = answer_at(c, at, |c| self.send(c, at, args))?;
        Ok(sx(u32::from_le_bytes(answer)))
    }
}

/// What `request` writes to `at`, or zeros: a request that cannot be sent writes nothing.
pub(crate) fn answer_at<const N: usize>(
    c: &mut Cpu,
    at: u32,
    request: impl FnOnce(&mut Cpu) -> R<u64>,
) -> R<[u8; N]> {
    let bytes = at..at.wrapping_add(N as u32);
    bytes.clone().for_each(|at| c.sb(at, 0));
    request(c)?;
    let mut answer = [0; N];
    for (byte, at) in answer.iter_mut().zip(bytes) {
        *byte = c.lbu(at) as u8;
    }
    Ok(answer)
}

// --- BuddyApi_Process (0x003f17d8), held out of TYPED under Rule 4. ---------------------------

/// One received packet, 0x3f1a10..0x3f2174: debug log, link status, `PING`, `AUTH`, `RECV`,
/// `SEND`, `ADMN`, roster replies (`RGET`/`ROST`/`PGET`/`RADD`/`RDEL`), the roster-complete
/// `endr` report, then consume the packet. The private frame at `f` is the old 0x1a0-byte frame;
/// its legacy-written name buffer and peek record keep the old layout while this body is held.
#[allow(dead_code)]
fn process_packet(c: &mut Cpu, this: u32, f: u32, _tick: u64) -> R<()> {
    let name = f.wrapping_add(PROCESS_NAME);
    let msg = f.wrapping_add(PROCESS_MSG);
    let kind_at = f.wrapping_add(PROCESS_MSG_KIND);
    let code_at = f.wrapping_add(PROCESS_MSG_CODE);
    let data_at = f.wrapping_add(PROCESS_MSG_DATA);
    let copy = f.wrapping_add(PROCESS_ENTRY_COPY);
    let peek_data = f.wrapping_add(PROCESS_PEEK_DATA);
    let done_at = f.wrapping_add(PROCESS_ROSTER_DONE);

    // 0x3f1a10: copy the peeked data pointer into the event, log it when enabled.
    let peek_val = c.lw(peek_data);
    c.sw(data_at, peek_val);
    if c.lw(this.wrapping_add(BUDDY_DEBUG_FN)) != 0 {
        gcall(c, BUDDY_API_DEBUG_PACKET, [this, DEBUG_RECV_PREFIX, msg])?;
    }

    // 0x3f1a34: link status (kind -1).
    let s0 = c.lw(kind_at);
    if s0 == u64::MAX {
        if c.lw(code_at) == s0 {
            gcall(c, BUDDY_API_SET_STATE, [this, 5])?;
        }
        if c.lw(kind_at) == s0 {
            let code = c.lw(code_at);
            if code == 0xffff_ffff_fefe_fefe {
                gcall(c, BUDDY_API_SET_STATE, [this, 6])?;
            }
        }
    }

    // 0x3f1a8c: PING -> answer it.
    if c.lw(kind_at) == BUDDY_KIND_PING as u64 {
        let code = c.lw(code_at) as u32;
        let data = c.lw(data_at) as u32;
        let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
        gcall(
            c,
            PROTO_ARIES_SEND,
            [sess, BUDDY_KIND_PING, code, data, u32::MAX],
        )?;
    }

    // 0x3f1ac0: AUTH -> the login reply.
    if c.lw(kind_at) == BUDDY_KIND_AUTH as u64 {
        c.sw(msg, BUDDY_TYPE_AUTH as u64);
        let state_fn = c.lw(this.wrapping_add(BUDDY_STATE_FN)) as u32;
        let state_arg = c.lw(this.wrapping_add(BUDDY_STATE_ARG)) as u32;
        gcall(c, state_fn, [this, msg, state_arg])?;
        let code = c.lw(code_at);
        c.sw(this.wrapping_add(BUDDY_LOGIN_DEADLINE), 0);
        if code != 0 {
            gcall(c, BUDDY_API_DISCONNECT, [this])?;
        }
    }

    // 0x3f1b04: RECV -> deliver the chat message.
    if c.lw(kind_at) == BUDDY_KIND_RECV as u64 {
        if c.lw(this.wrapping_add(BUDDY_MESSAGE_FN)) != 0 {
            gcall(c, BUDDY_API_DISPATCH_MESSAGE, [this, msg])?;
        }
    }

    // 0x3f1b30: SEND -> complete the send op.
    if c.lw(kind_at) == BUDDY_KIND_SEND as u64 {
        let send_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_SEND + BUDDY_OP_FN));
        if send_fn != 0 {
            let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_SEND + BUDDY_OP_ARG)) as u32;
            c.sw(msg, BUDDY_TYPE_SEND as u64);
            gcall(c, send_fn as u32, [this, msg, arg])?;
            c.sw(this.wrapping_add(BUDDY_OP_SLOT_SEND + BUDDY_OP_FN), 0);
        }
    }

    // 0x3f1b68: ADMN -> the admin callback.
    if c.lw(kind_at) == BUDDY_KIND_ADMN as u64 {
        let msg_fn = c.lw(this.wrapping_add(BUDDY_MESSAGE_FN));
        if msg_fn != 0 {
            let arg = c.lw(this.wrapping_add(BUDDY_MESSAGE_ARG)) as u32;
            c.sw(msg, BUDDY_TYPE_ADMN as u64);
            gcall(c, msg_fn as u32, [this, msg, arg])?;
        }
    }

    // 0x3f1ba4: RGET -> the ignore-list size (list id 2 only).
    if c.lw(kind_at) == BUDDY_KIND_RGET as u64 {
        let data = c.lw(data_at) as u32;
        let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_ID])? as u32;
        let id = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
        if id == 2 {
            let data2 = c.lw(data_at) as u32;
            let field = call(c, TAG_FIELD_FIND, &[data2, BUDDY_TAG_SIZE])? as u32;
            let size = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
            c.sw(this.wrapping_add(BUDDY_ROSTER_LEFT), size);
            let done = (size < 1) as u64;
            c.sw(done_at, done);
        }
    }

    // 0x3f1c04: ROST -> one roster entry.
    if c.lw(kind_at) == BUDDY_KIND_ROST as u64 {
        let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST));
        if list != 0 {
            let data = c.lw(data_at) as u32;
            let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_ID])? as u32;
            let id = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
            let list_flag_i: u64 = ROSTER_FLAG_LIST_I;
            let mut flags: u64 = ROSTER_FLAG_LIST_B;
            if (id ^ 1) != 0 {
                flags = 0;
            }
            if (id ^ 2) == 0 {
                flags = list_flag_i;
            }
            if flags == list_flag_i {
                let left = c.lw(this.wrapping_add(BUDDY_ROSTER_LEFT));
                let left = sx((left as u32).wrapping_sub(1));
                c.sw(this.wrapping_add(BUDDY_ROSTER_LEFT), left);
                let mut done = c.lw(done_at);
                if left == 0 {
                    done = 1;
                }
                c.sw(done_at, done);
            }
            // 0x3f1c74: the user name.
            let data = c.lw(data_at) as u32;
            let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_USER])? as u32;
            gcall(
                c,
                TAG_FIELD_GET_STRING,
                [field, name, ROSTER_NAME_SIZE, BUDDY_STR_EMPTY],
            )?;
            gcall(c, BUDDY_API_STRIP_USER_NAME, [name])?;
            let mut skip = false;
            if c.lw(this.wrapping_add(BUDDY_ACCEPT_DOTTED)) == 0 {
                let dot = call(c, LIBC_STRCHR, &[name, b'.' as u32])?;
                if dot != 0 {
                    skip = true;
                }
            }
            if !skip {
                // 0x3f1cc8: the user's list node, created when new.
                let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                let mut node = call(c, LOBBY_HASH_FIND_STR, &[hash, name])?;
                if node == 0 {
                    let len = call(c, LIBC_STRLEN, &[name])?;
                    if len < ROSTER_NAME_SIZE as u64 {
                        let entry = call(c, LOBBY_MEM_ALLOC, &[ROSTER_ENTRY_SIZE])? as u32;
                        gcall(c, LIBC_MEMSET, [entry, 0, ROSTER_ENTRY_SIZE])?;
                        gcall(c, LIBC_STRCPY, [entry, name])?;
                        let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                        node = call(c, LOBBY_LIST_ADD, &[list, entry])?;
                        let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                        gcall(c, LOBBY_HASH_ADD_STR, [hash, entry, node as u32])?;
                    }
                }
                if node != 0 {
                    let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                    let entry = call(c, LOBBY_LIST_GET_DATA, &[list, node as u32])? as u32;
                    if entry != 0 {
                        let data = c.lw(data_at) as u32;
                        let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_GROUP])? as u32;
                        gcall(
                            c,
                            TAG_FIELD_GET_STRING,
                            [
                                field,
                                entry.wrapping_add(ROSTER_ENTRY_GROUP),
                                ROSTER_NAME_SIZE,
                                BUDDY_STR_EMPTY,
                            ],
                        )?;
                        if flags != 0 {
                            let old = c.lw(entry.wrapping_add(ROSTER_ENTRY_FLAGS));
                            let new = (old | flags) & ROSTER_FLAG_ROST_CLEARS;
                            c.sw(entry.wrapping_add(ROSTER_ENTRY_FLAGS), new);
                        }
                    }
                }
            }
        }
    }

    // 0x3f1da0: PGET -> refresh one entry's presence.
    if c.lw(kind_at) == BUDDY_KIND_PGET as u64 {
        if c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) != 0 {
            let data = c.lw(data_at) as u32;
            let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_USER])? as u32;
            gcall(
                c,
                TAG_FIELD_GET_STRING,
                [field, name, ROSTER_NAME_SIZE, BUDDY_STR_EMPTY],
            )?;
            gcall(c, BUDDY_API_STRIP_USER_NAME, [name])?;
            let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
            let node = call(c, LOBBY_HASH_FIND_STR, &[hash, name])?;
            if node != 0 {
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                let entry = call(c, LOBBY_LIST_GET_DATA, &[list, node as u32])? as u32;
                // 0x3f1dfc: copy the old entry into the frame (0xa0 bytes, then 0x18).
                let end = sx(entry.wrapping_add(ROSTER_ENTRY_COPY_END));
                let mut src: u64 = sx(entry);
                let mut dst: u64 = sx(copy);
                if (entry & 7) == 0 {
                    while src != end {
                        let s = src as u32;
                        let d = dst as u32;
                        let q0 = c.ld(s);
                        let q1 = c.ld(s.wrapping_add(8));
                        let q2 = c.ld(s.wrapping_add(0x10));
                        let q3 = c.ld(s.wrapping_add(0x18));
                        c.sd(d, q0);
                        c.sd(d.wrapping_add(8), q1);
                        c.sd(d.wrapping_add(0x10), q2);
                        c.sd(d.wrapping_add(0x18), q3);
                        src = sx((src as u32).wrapping_add(0x20));
                        dst = sx((dst as u32).wrapping_add(0x20));
                    }
                } else {
                    while src != end {
                        let s = src as u32;
                        let d = dst as u32;
                        let q = [
                            Addr(s).read_u64_unaligned(c),
                            Addr(s.wrapping_add(8)).read_u64_unaligned(c),
                            Addr(s.wrapping_add(0x10)).read_u64_unaligned(c),
                            Addr(s.wrapping_add(0x18)).read_u64_unaligned(c),
                        ];
                        for (i, w) in q.into_iter().enumerate() {
                            Addr(d.wrapping_add(8 * i as u32)).write_u64_unaligned(c, w);
                        }
                        src = sx((src as u32).wrapping_add(0x20));
                        dst = sx((dst as u32).wrapping_add(0x20));
                    }
                }
                {
                    let s = src as u32;
                    let d = dst as u32;
                    let q = [
                        Addr(s).read_u64_unaligned(c),
                        Addr(s.wrapping_add(8)).read_u64_unaligned(c),
                        Addr(s.wrapping_add(0x10)).read_u64_unaligned(c),
                    ];
                    for (i, w) in q.into_iter().enumerate() {
                        Addr(d.wrapping_add(8 * i as u32)).write_u64_unaligned(c, w);
                    }
                }
                gcall(c, BUDDY_API_PARSE_PRESENCE, [this, msg, entry])?;
                let cmp = call(c, LIBC_MEMCMP, &[copy, entry, ROSTER_ENTRY_SIZE])?;
                if cmp != 0 {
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
    }

    // 0x3f1f34: RADD -> the add reply.
    if c.lw(kind_at) == BUDDY_KIND_RADD as u64 {
        if c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) != 0 {
            let data = c.lw(data_at) as u32;
            c.sw(msg, BUDDY_TYPE_ADDU as u64);
            let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_ID])? as u32;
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
                if !adding {
                    index = index.wrapping_add(1);
                    continue;
                }
                if c.lw(entry.wrapping_add(ROSTER_ENTRY_OP_ID)) != req_id {
                    index = index.wrapping_add(1);
                    continue;
                }
                // Found: refused when the reply's code is nonzero.
                let code = c.lw(code_at);
                if code != 0 {
                    let add_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_FN));
                    if add_fn != 0 {
                        let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_ARG)) as u32;
                        c.sw(code_at, ADD_REFUSED);
                        c.sw(data_at, entry as u64);
                        gcall(c, add_fn as u32, [this, msg, arg])?;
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
                    let data = c.lw(data_at) as u32;
                    let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_FUSR])? as u32;
                    gcall(
                        c,
                        TAG_FIELD_GET_STRING,
                        [field, name, ROSTER_NAME_SIZE, BUDDY_STR_EMPTY],
                    )?;
                    gcall(c, BUDDY_API_STRIP_USER_NAME, [name])?;
                    let add_fn;
                    if c.lb(name) == 0 {
                        add_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_FN));
                    } else {
                        let len = call(c, LIBC_STRLEN, &[name])?;
                        if len >= ROSTER_NAME_SIZE as u64 {
                            add_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_FN));
                        } else {
                            let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                            let old_node = call(c, LOBBY_HASH_DEL_STR, &[hash, entry])?;
                            gcall(c, TAG_FIELD_STRNZCPY, [entry, ROSTER_NAME_SIZE, name])?;
                            let hash = c.lw(this.wrapping_add(BUDDY_ROSTER_HASH)) as u32;
                            gcall(c, LOBBY_HASH_ADD_STR, [hash, entry, old_node as u32])?;
                            add_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_FN));
                        }
                    }
                    if add_fn != 0 {
                        let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_ARG)) as u32;
                        c.sw(code_at, 0);
                        c.sw(data_at, entry as u64);
                        gcall(c, add_fn as u32, [this, msg, arg])?;
                    }
                    let flags = c.lw(entry.wrapping_add(ROSTER_ENTRY_FLAGS));
                    c.sw(entry.wrapping_add(ROSTER_ENTRY_OP_ID), 0);
                    let cleared = flags ^ ROSTER_FLAG_ADDING;
                    c.sw(entry.wrapping_add(ROSTER_ENTRY_FLAGS), cleared);
                    let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
                    gcall(c, LOBBY_LIST_MARK_DIRTY, [list, 1])?;
                }
                break;
            }
        }
    }

    // 0x3f20d4: RDEL -> the delete reply, then the roster-complete report.
    let mut done = c.lw(done_at);
    if c.lw(kind_at) == BUDDY_KIND_RDEL as u64 {
        let del_fn = c.lw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_FN));
        if del_fn != 0 {
            let data = c.lw(data_at) as u32;
            let field = call(c, TAG_FIELD_FIND, &[data, BUDDY_TAG_ID])? as u32;
            let id = call(c, TAG_FIELD_GET_NUMBER, &[field, 0])?;
            let del_id = c.lw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_ID));
            done = c.lw(done_at);
            if id == del_id {
                let arg = c.lw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_ARG)) as u32;
                c.sw(msg, BUDDY_TYPE_DELU as u64);
                gcall(c, del_fn as u32, [this, msg, arg])?;
                c.sw(this.wrapping_add(BUDDY_OP_SLOT_DEL + BUDDY_OP_FN), 0);
                done = c.lw(done_at);
            }
        }
    }
    if done != 0 {
        let roster_fn = c.lw(this.wrapping_add(BUDDY_ROSTER_FN));
        if roster_fn != 0 {
            let arg = c.lw(this.wrapping_add(BUDDY_ROSTER_ARG)) as u32;
            c.sw(kind_at, 0);
            c.sw(msg, BUDDY_TYPE_ENDR as u64);
            c.sw(code_at, 0);
            c.sw(data_at, 0);
            gcall(c, roster_fn as u32, [this, msg, arg])?;
        }
    }
    // 0x3f2174: consume the packet.
    let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
    gcall(c, PROTO_ARIES_RECV, [sess, 0, 0, 0, 0])?;
    Ok(())
}

/// `void BuddyApi_Process(BuddyApiT* self)` (0x3f17d8): the buddy client's per-tick driver.
///
/// Held out of `TYPED` under Rule 4 (legacy callee out-records in the private guest frame; see
/// the module header); implemented and boundary-tested for the record.
#[allow(dead_code)]
pub fn buddy_api_process(c: &mut Cpu, this: u32) -> R<()> {
    with_frame(c, PROCESS_FRAME, |c, f| {
        let msg = f.wrapping_add(PROCESS_MSG);
        let kind_at = f.wrapping_add(PROCESS_MSG_KIND);
        let code_at = f.wrapping_add(PROCESS_MSG_CODE);
        let data_at = f.wrapping_add(PROCESS_MSG_DATA);
        let _peek_data = f.wrapping_add(PROCESS_PEEK_DATA);
        let done_at = f.wrapping_add(PROCESS_ROSTER_DONE);

        // 0x3f17d8: tick and update the session.
        let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
        let tick = call(c, PROTO_ARIES_TICK, &[sess])?;
        let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
        gcall(c, PROTO_ARIES_NOP, [sess])?;
        // zero the event record
        c.sd(msg, 0);
        c.sd(msg.wrapping_add(8), 0);

        let state_fn = c.lw(this.wrapping_add(BUDDY_STATE_FN));
        let timeout: u64;
        if state_fn != 0 {
            let lookup = c.lw(this.wrapping_add(BUDDY_LOOKUP));
            if lookup == 0 {
                timeout = c.lw(this.wrapping_add(BUDDY_LOGIN_DEADLINE));
            } else {
                // 0x3f1838: poll the connector.
                let poll_fn = c.lw((lookup as u32).wrapping_add(0x8)) as u32;
                let poll = call(c, poll_fn, &[lookup as u32])?;
                if poll == 0 {
                    timeout = c.lw(this.wrapping_add(BUDDY_LOGIN_DEADLINE));
                } else {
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
                    timeout = c.lw(this.wrapping_add(BUDDY_LOGIN_DEADLINE));
                }
            }
        } else {
            timeout = c.lw(this.wrapping_add(BUDDY_LOGIN_DEADLINE));
        }

        // 0x3f18cc: the login deadline.
        if timeout != 0 && timeout < tick {
            gcall(c, BUDDY_API_SET_STATE, [this, 3])?;
            c.sw(this.wrapping_add(BUDDY_STATE_FN), 0);
        }

        // 0x3f18e8: link-up state: send the presence when due.
        let state = c.lw(this.wrapping_add(BUDDY_STATE));
        if state == 5 {
            let due = c.lw(this.wrapping_add(BUDDY_PRESENCE_DUE));
            if due != 0 && !(tick < due) {
                gcall(c, BUDDY_API_SEND_PRESENCE, [this])?;
            }
            let state = c.lw(this.wrapping_add(BUDDY_STATE));
            if state == 5 {
                // 0x3f195c: pending-op deadline scan.
                let mut index: u32 = 0;
                while (sx(index) as i64) < BUDDY_OP_COUNT {
                    let op = this
                        .wrapping_add(BUDDY_OPS)
                        .wrapping_add(index.wrapping_mul(BUDDY_OP_SIZE));
                    let op_fn = c.lw(op.wrapping_add(BUDDY_OP_FN));
                    if op_fn == 0 {
                        index = index.wrapping_add(1);
                        continue;
                    }
                    let deadline = c.lw(op.wrapping_add(BUDDY_OP_DEADLINE));
                    if deadline == 0 {
                        index = index.wrapping_add(1);
                        continue;
                    }
                    if !(deadline < tick) {
                        index = index.wrapping_add(1);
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
            let mut fn_addr: u64 = sx(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_FN));
            let mut arg_addr: u64 = sx(this.wrapping_add(BUDDY_OP_SLOT_ADD + BUDDY_OP_ARG));
            let end: u64 = sx(this.wrapping_add(BUDDY_OPS + 3 * BUDDY_OP_SIZE + BUDDY_OP_FN));
            loop {
                let tag = c.lw(arg_addr as u32 - (BUDDY_OP_ARG - BUDDY_OP_TAG));
                let op_fn = c.lw(fn_addr as u32);
                if op_fn != 0 {
                    let arg = c.lw(arg_addr as u32) as u32;
                    c.sw(msg, tag);
                    c.sw(code_at, OP_CANCELLED);
                    gcall(c, op_fn as u32, [this, msg, arg])?;
                    c.sw(fn_addr as u32, 0);
                }
                fn_addr = sx((fn_addr as u32).wrapping_add(BUDDY_OP_SIZE));
                let more = (fn_addr as i64) < (end as i64);
                arg_addr = sx((arg_addr as u32).wrapping_add(BUDDY_OP_SIZE));
                if !more {
                    break;
                }
            }
        }

        // 0x3f218c / 0x3f1a10: receive packet loop.
        loop {
            let sess = c.lw(this.wrapping_add(BUDDY_ARIES)) as u32;
            let len = call(
                c,
                PROTO_ARIES_PEEK,
                &[
                    sess,
                    f.wrapping_add(PROCESS_MSG_KIND),
                    f.wrapping_add(PROCESS_MSG_CODE),
                    f.wrapping_add(PROCESS_PEEK_DATA),
                ],
            )?;
            if (len as i64) >= 0 {
                c.sw(done_at, 0);
                process_packet(c, this, f, tick)?;
                continue;
            }
            break;
        }

        // 0x3f21a4: report a re-sorted roster.
        if c.lw(this.wrapping_add(BUDDY_ROSTER_FN)) != 0 {
            let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST)) as u32;
            let updated = call(c, LOBBY_LIST_SORT, &[list])?;
            if (updated as i64) > 0 {
                let list = c.lw(this.wrapping_add(BUDDY_ROSTER_LIST));
                c.sw(kind_at, 0);
                c.sw(msg, BUDDY_TYPE_ROST as u64);
                c.sw(data_at, list);
                c.sw(code_at, 0);
                let roster_fn = c.lw(this.wrapping_add(BUDDY_ROSTER_FN)) as u32;
                let arg = c.lw(this.wrapping_add(BUDDY_ROSTER_ARG)) as u32;
                gcall(c, roster_fn, [this, msg, arg])?;
            }
        }
        Ok(())
    })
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

/// Adapter of the held `BuddyApi_Process` (Rule 4); used by the boundary test only.
#[allow(dead_code)]
fn a_buddy_api_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_api_process(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `BuddyApi_Process` (0x003f17d8) is held out under Rule 4 (legacy out-records in the private
/// guest frame; see the module header); its old body stays installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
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
    const CFG_STRLEN: u32 = 0x68;
    const CFG_STRCHR: u32 = 0x6c;
    const CFG_GROUP_KIND: u32 = 0x70;
    const CFG_PEEK_COUNTER: u32 = 0x74;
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
        FIELD_BASE + slot * 0x10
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

    fn write_text(c: &mut Cpu, buf: u32, len: u32, kind: u32) {
        let text: &[u8] = match kind {
            0 => b"bob",
            1 => b"a.b",
            2 => b"",
            3 => b"abcdefghijklmnopqrstu",
            _ => b"zz",
        };
        if len == 0 {
            return;
        }
        let room = (len as usize).saturating_sub(1);
        let n = text.len().min(room);
        for (i, b) in text.iter().take(n).enumerate() {
            c.bus.write8(buf + i as u32, *b);
        }
        c.bus.write8(buf + n as u32, 0);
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
            let n = cfgv(c, CFG_PEEK_COUNTER);
            cfg(c, CFG_PEEK_COUNTER, n.wrapping_add(1));
            if n == 0 && cfgv(c, CFG_PEEK_HAS) != 0 {
                let kind_out = c.g[A1][0] as u32;
                let code_out = c.g[A2][0] as u32;
                let data_out = c.g[A3][0] as u32;
                let kind = cfgv(c, CFG_PKT_KIND);
                let code = cfgv(c, CFG_PKT_CODE);
                let data = cfgv(c, CFG_PKT_DATA);
                let len = cfgv(c, CFG_PEEK_LEN);
                c.sw(kind_out, kind as u64);
                c.sw(code_out, code as u64);
                c.sw(data_out, data as u64);
                c.g[V0][0] = sx(len);
                c.pc = c.g[RA][0] as u32;
            } else {
                c.g[V0][0] = sx(u32::MAX);
                c.pc = c.g[RA][0] as u32;
            }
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
            answer(c, 0);
        }
    );
    gated!(
        fake_003f02d0,
        s14,
        OVERRIDE_003F02D0,
        f_003f02d0__generated,
        |c| {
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
            let field = c.g[A0][0] as u32;
            let buf = c.g[A1][0] as u32;
            let len = c.g[A2][0] as u32;
            let kind = if field == field_ptr(SLOT_USER) {
                cfgv(c, CFG_NAME_KIND)
            } else if field == field_ptr(SLOT_FUSR) {
                cfgv(c, CFG_FUSR_KIND)
            } else if field == field_ptr(SLOT_GROUP) {
                cfgv(c, CFG_GROUP_KIND)
            } else {
                2
            };
            write_text(c, buf, len, kind);
            answer(c, 0);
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
            let v = cfgv(c, CFG_STRCHR);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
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
            let v = cfgv(c, CFG_STRLEN);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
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
            let v = cfgv(c, CFG_MEMCMP);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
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
                    // The same client outside the table.
                    let e = CLIENTS - (i + 1) * CLIENT_SIZE;
                    put32(c, e + CLIENT_INDEX, 0x40 + i);
                    put32(c, e + CLIENT_SERVER, mods[i as usize]);
                    put32(c, e + CLIENT_KEY, funcs[i as usize]);
                    put32(c, e + CLIENT_ID, 0x200 + i);
                }
                // An index that needs the whole word.
                put32(c, CLIENTS + CLIENT_SIZE + CLIENT_INDEX, 0x1_0002);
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

    // --- BuddyApi_Process boundary (held under Rule 4). ----------------------------------------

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
        for i in 0..0x100u32 {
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
        cfg(c, CFG_STRLEN, 3);
        cfg(c, CFG_STRCHR, 0);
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
        let name_kind = 0u32;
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
                    accept_dotted = 1;
                    strchr = 0;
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
        cfg(c, CFG_STRLEN, strlen);
        cfg(c, CFG_STRCHR, strchr);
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
        // Held under Rule 4 (legacy name buffer / peek out-record in the private frame); the
        // boundary runs the old body and the typed body over 48 scenarios x 2 variants. Branches:
        // state_fn/lookup/poll (0, >0, <0) connect/close, login deadline (zero/future/past),
        // state 5 presence due (zero/future/now), op deadlines (idle/zero/future/past),
        // cancel loop in states 6 and 3, peek loop no packet, all packet handlers (link up/down/
        // other, PING, AUTH code 0/1, RECV cb/no cb, SEND cb/no cb, ADMN, RGET id 2 size 0/3 and
        // other id, ROST existing/new/dotted skip/list 0/long name/unset group, PGET aligned/
        // unaligned same/changed/list 0/no node/no entry, RADD refused cb/no cb, accepted rename/
        // empty/long name/no cb/no entry/list 0, RDEL match/mismatch/no fn), endr, roster sort
        // >0 / <=0, and the post-loop rost report.
        fakes::boundary(
            old_buddy_api_process,
            new_buddy_api_process,
            96,
            &setup_process,
        );
    }
}
