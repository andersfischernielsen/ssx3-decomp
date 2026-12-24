//! `lobbyapi_2` (dirtysock, `src/dirtysock/lobby.cpp` / libc helpers): the NetGame utility
//! query, the `ProtoPing*` channel, `LobbyApi_DebugPrintf`, the request queue operations and the
//! room-count / list-sort helpers, native (cluster n21, list
//! `list-n21-dirtysock-lobbyapi-2`).
//!
//! The `LobbyApi` object and its request records stay in guest RAM at their addresses and
//! layouts while other areas are still register-level; their fields are reached through the
//! named offsets below. Calls to every other function stay `call_full` calls by address
//! (including same-unit functions in other files), with whole 64-bit register lanes forwarded
//! where the old bodies forward them, and the callee's whole 64-bit `v0` kept where the old body
//! keeps it.
//!
//! Stack scratch:
//! - `ProtoPingResponse`, `LobbyApi_SortLists`, `LobbyApi_FlushRequests` and the held functions
//!   allocate a scratch frame of the old size because they pass stack arguments / an outgoing
//!   event record / a discarded out buffer. The event record of `LobbyApi_SortLists` is filled by
//!   typed code and lent to one callback; the discarded out buffer of `LobbyApi_FlushRequests` is
//!   lent to each `LobbyApi_PopRequest` call and never read back or passed on.
//! - `ProtoPingResponse` stages its 16-byte reply header in its frame with the old unaligned
//!   word helpers and re-reads the ping's reply pointer between stores, preserving aliasing.
//!
//! The DirtyRpc functions (`NetGameUtilQuery`, `ProtoPingCreate`, `ProtoPingDestroy`,
//! `ProtoPingRequest`) bind a fresh request record (zeroed, not the stack leftovers the old body
//! handed to `DirtyRpc_InitRequest`) in a lent frame and pass it to the one `DirtyRpc_Call`; the
//! reply word / handle slot is a pointer the transport keeps in its waiter ring and writes
//! through (a real boundary), cleared before the call. `LobbyApi_DebugPrintf` formats its text
//! natively (`sprintf_slots`) and lends it to the registered debug callback only.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves
//! (apart from the scratch frames and stack arguments above), event delivery timing (native code
//! charges no cycles; structured loop checks remain at the old heads), stale argument registers
//! left for callees that ignore them, and the dead `v0` leftovers of void functions apart from
//! the live values matched below. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::sprintf_slots;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DIRTY_RPC_INIT_REQUEST: u32 = 0x003f_4c98;
const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
const NET_RPC_ALLOC: u32 = 0x0025_6bb0;
const NET_RPC_FREE: u32 = 0x0025_6bd8;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const MEMSET: u32 = 0x0041_6210;
const MEMCPY: u32 = 0x0041_605c;
const INVALID_DCACHE: u32 = 0x0042_47d8;
const NET_TICK: u32 = 0x003f_4de8;
const SPRINTF: u32 = 0x0041_7828;
const STRCMP: u32 = 0x0041_65a8;
const LOBBY_API_POP_REQUEST: u32 = 0x003e_77f0;
const LOBBY_HASH_FIND_INT: u32 = 0x003e_eee8;
const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
const LOBBY_LIST_UPDATE: u32 = 0x003e_e3e0;
const LOBBY_LIST_SORT: u32 = 0x003e_e620;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `LobbyApi`: the eight list slots (`0x14` bytes each) at `+0x310`, their hash and list tables
/// at `+0x310`/`+0x314`, the request queue head at `+0x53c`, the ping count at `+0x540`, the
/// debug callback argument/function at `+0x544`/`+0x548`, and the next request id at `+0x54c`.
const LOBBY_API_TABLES: u32 = 0x310;
const LOBBY_API_TABLES2: u32 = 0x314;
const LOBBY_API_REQUESTS: u32 = 0x53c;
const LOBBY_API_PING_COUNT: u32 = 0x540;
const LOBBY_API_DEBUG_ARG: u32 = 0x544;
const LOBBY_API_DEBUG_CB: u32 = 0x548;
const LOBBY_API_REQ_ID: u32 = 0x54c;
const LOBBY_SLOT_SIZE: u32 = 0x14;
const LOBBY_SLOT_HASH: u32 = 0x0;
const LOBBY_SLOT_LIST: u32 = 0x4;
const LOBBY_SLOT_NOTIFY: u32 = 0x8;
const LOBBY_SLOT_ARG: u32 = 0xc;

/// Request records (`0x44` bytes): id at `+0`, tag at `+4`, the two payload words at
/// `+0x38`/`+0x3c`, and the next pointer at `+0x40`.
const LOBBY_REQ_ID: u32 = 0x0;
const LOBBY_REQ_TAG: u32 = 0x4;
const LOBBY_REQ_ARG2: u32 = 0x38;
const LOBBY_REQ_ARG3: u32 = 0x3c;
const LOBBY_REQ_NEXT: u32 = 0x40;
const LOBBY_REQ_SIZE: u32 = 0x44;

/// Ping request fields (`name` pointer text at `+0x18` is compared by legacy `strcmp`).
const LOBBY_PINGREQ_ADDR: u32 = 0x8;
const LOBBY_PINGREQ_DEADLINE: u32 = 0xc;
const LOBBY_PINGREQ_NAME: u32 = 0x18;

/// `ProtoPing` object: reply count at `+0`, re-arm flag at `+4`, last tick at `+8`, handle at
/// `+0xc`, reply buffer pointer at `+0x10`.
const PING_COUNT: u32 = 0x0;
const PING_FLAG: u32 = 0x4;
const PING_TICK: u32 = 0x8;
const PING_HANDLE: u32 = 0xc;
const PING_BUFFER: u32 = 0x10;

/// Four-char codes and constants.
const TAG_PING: u32 = 0x7069_6e67;
const TAG_GMUT: u32 = 0x676d_7574;
const TAG_QUER: u32 = 0x7175_6572;
const TAG_CREA: u32 = 0x6372_6561;
const TAG_DEST: u32 = 0x6465_7374;
const TAG_REQU: u32 = 0x7265_7175;
const TAG_RESP: u32 = 0x7265_7370;
const TAG_DQUE: u64 = 0x4451_5545;
const PING_RESPONSE_RECORD: u32 = 0x0051_eee8;
const PING_RESPONSE_CALLBACK: u32 = 0x003e_74e8;
const PING_RESPONSE_SIZE: u32 = 0x800;
const DEFAULT_QUERY_NAME: u32 = 0x004a_4868;
const ROOM_COUNT_FORMAT: u32 = 0x004a_4870;
const PING_SIZE: u32 = 0x854;
const PING_ALIGN: u64 = 0xffff_ffff_ffff_ffc0;
const REQ_ID_MASK: u64 = 0x7fff_ffff;
const ALLOC_ONE: u64 = 1;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `size` bytes below `sp`, restoring `sp` on success only (the
/// old prologue/epilogue pair leaves the frame down when a callee unwinds).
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

/// A fresh `DirtyRpc` request record (`index`, `server`, `key`, `id`: four words) at `at`. The
/// old bodies handed `DirtyRpc_InitRequest` whatever their frame held there (it compares the
/// cached words and only rescans the client table on a mismatch); a zeroed record always takes
/// the scan, which is what the cache-miss path of the old code does.
fn fresh_request(c: &mut Cpu, at: u32) {
    for word in 0..4 {
        c.sw(at.wrapping_add(4 * word), 0);
    }
}

/// The old `lwl`/`lwr`/`swl`/`swr` pair at `addr`, returning the 32-bit word.
fn load_word_unaligned(c: &mut Cpu, addr: u32) -> u32 {
    c.lwl(T0, addr.wrapping_add(3));
    c.lwr(T0, addr);
    c.g[T0][0] as u32
}

/// Store a 32-bit word with the old `swl`/`swr` pair at `addr`.
fn store_word_unaligned(c: &mut Cpu, addr: u32, word: u32) {
    c.g[T0][0] = sx(word);
    c.swl(T0, addr.wrapping_add(3));
    c.swr(T0, addr);
}

/// The old `ldl`/`ldr` pair at `addr`, returning the whole 64-bit value.
fn load_qword_unaligned(c: &mut Cpu, addr: u32) -> u64 {
    c.ldl(T0, addr.wrapping_add(7));
    c.ldr(T0, addr);
    c.g[T0][0]
}

/// Store a 64-bit value with the old `sdl`/`sdr` pair at `addr`.
fn store_qword_unaligned(c: &mut Cpu, addr: u32, value: u64) {
    c.g[T0][0] = value;
    c.sdl(T0, addr.wrapping_add(7));
    c.sdr(T0, addr);
}

// --- NetGameUtilQuery (0x003e72a0). ------------------------------------------------------------

/// `long NetGameUtilQuery(long ctx, const char* name, long a, long b)` (0x3e72a0): bind a fresh
/// `gmut`/`quer` request and send it with the whole `ctx`, `name` (or the default query name),
/// `-1`, `a` and `b` lanes; the answer is the reply word the transport stores through the
/// pointer it is given (cleared first).
///
/// Boundary: the request record and the reply word live in a lent frame because
/// `DirtyRpc_Call` keeps the pointers in its waiter ring and the transport writes the reply
/// through them (nothing else reads them).
pub fn net_game_util_query(c: &mut Cpu, ctx: u64, name: u64, a: u64, b: u64) -> R<u64> {
    with_frame(c, 0x80, |c, frame| {
        let name_ptr = if name == 0 {
            sx(DEFAULT_QUERY_NAME)
        } else {
            name
        };
        let req = sx(frame.wrapping_add(0x10));
        fresh_request(c, frame.wrapping_add(0x10));
        call_full(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [req, TAG_GMUT as u64, TAG_QUER as u64, 0, 0, 0, 0, 0],
        )?;
        let reply_slot = sx(frame.wrapping_add(0x20));
        c.sw(frame.wrapping_add(0x20), 0);
        c.sw(frame, ALLOC_ONE);
        c.sw(frame.wrapping_add(8), reply_slot);
        call_full(
            c,
            DIRTY_RPC_CALL,
            [req, 5, ctx, 0, name_ptr, 0xffff_ffff_ffff_ffff, a, b],
        )?;
        Ok(c.lw(frame.wrapping_add(0x20)))
    })
}

// --- ProtoPingCreate (0x003e7340). -------------------------------------------------------------

/// `ProtoPing* ProtoPingCreate()` (0x3e7340): allocate and clear a ping object, point its reply
/// buffer at the 64-byte aligned part of the allocation, and issue the `ping`/`crea` request
/// that stores the channel handle in the object (`+0xc`).
///
/// Boundary: the request record is lent in the frame to the one `DirtyRpc_Call`, which keeps
/// the handle slot pointer in its waiter ring.
pub fn proto_ping_create(c: &mut Cpu) -> R<u64> {
    with_frame(c, 0x40, |c, frame| {
        let alloc = call_full(c, NET_RPC_ALLOC, [PING_SIZE as u64, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, MEMSET, [alloc, 0, PING_SIZE as u64, 0, 0, 0, 0, 0])?;
        let alloc_lo = alloc as u32;
        let aligned = sx(alloc_lo.wrapping_add(0x53)) & PING_ALIGN;
        c.sw(alloc_lo.wrapping_add(PING_BUFFER), aligned);
        let req = sx(frame.wrapping_add(0x10));
        fresh_request(c, frame.wrapping_add(0x10));
        call_full(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [req, TAG_PING as u64, TAG_CREA as u64, 0, 0, 0, 0, 0],
        )?;
        let handle_slot = sx(alloc_lo.wrapping_add(PING_HANDLE));
        c.sw(frame, ALLOC_ONE);
        c.sw(frame.wrapping_add(8), handle_slot);
        call_full(c, DIRTY_RPC_CALL, [req, 1, 0, 0, 0, 0, 0, 0])?;
        Ok(alloc)
    })
}

// --- ProtoPingDestroy (0x003e73e0). ------------------------------------------------------------

/// `void ProtoPingDestroy(ping)` (0x3e73e0): issue the `ping`/`dest` request for the object's
/// channel handle (no reply wanted), then free the object.
///
/// Boundary: the request record is lent in the frame to the one `DirtyRpc_Call`.
pub fn proto_ping_destroy(c: &mut Cpu, ping: u64) -> R<()> {
    with_frame(c, 0x40, |c, frame| {
        let req = sx(frame.wrapping_add(0x10));
        fresh_request(c, frame.wrapping_add(0x10));
        call_full(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [req, TAG_PING as u64, TAG_DEST as u64, 0, 0, 0, 0, 0],
        )?;
        let handle = c.lw((ping as u32).wrapping_add(PING_HANDLE));
        c.sw(frame, ALLOC_ONE);
        c.sw(frame.wrapping_add(8), 0);
        call_full(c, DIRTY_RPC_CALL, [req, 0, handle, 0, 0, 0, 0, 0])?;
        call_full(c, NET_RPC_FREE, [ping, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- ProtoPingRequest (0x003e7450). ------------------------------------------------------------

/// `u32 ProtoPingRequest(ping, a1, a2, a3)` (0x3e7450): issue the `ping`/`requ` request for the
/// object's channel handle with the whole `a1`..`a3` lanes; the answer is the reply word the
/// transport stores through the pointer it is given (cleared first).
///
/// Boundary: the request record and the reply word live in a lent frame because
/// `DirtyRpc_Call` keeps the pointers in its waiter ring and the transport writes the reply
/// through them.
pub fn proto_ping_request(c: &mut Cpu, ping: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    with_frame(c, 0x80, |c, frame| {
        let req = sx(frame.wrapping_add(0x10));
        fresh_request(c, frame.wrapping_add(0x10));
        call_full(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [req, TAG_PING as u64, TAG_REQU as u64, 0, 0, 0, 0, 0],
        )?;
        let handle = c.lw((ping as u32).wrapping_add(PING_HANDLE));
        let reply_slot = sx(frame.wrapping_add(0x20));
        c.sw(frame.wrapping_add(0x20), 0);
        c.sw(frame.wrapping_add(8), reply_slot);
        c.sw(frame, ALLOC_ONE);
        call_full(c, DIRTY_RPC_CALL, [req, 1, handle, a1, a2, a3, 0, 0])?;
        Ok(c.lw(frame.wrapping_add(0x20)))
    })
}

// --- ProtoPingResponse (0x003e7500). -----------------------------------------------------------

/// Where a taken ping reply goes: the guest buffers of [`proto_ping_response`], or Rust values
/// ([`proto_ping_reply`]). The reply buffer is read between the stores, as the old body did.
trait ReplyTaker {
    /// Is the 16-byte header wanted?
    fn wants_header(&self) -> bool;
    /// Header word `index` (0..4).
    fn header_word(&mut self, c: &mut Cpu, index: u32, word: u32);
    /// The payload (the reply's bytes after the header; the reply buffer is `ping+0x10`).
    fn payload(&mut self, c: &mut Cpu, ping: u32) -> R<()>;
}

/// The old destination: the header at `out`, the payload at `dst` (at most `*lenp` bytes, which
/// is lowered to the payload's size when that is smaller).
struct GuestReply {
    dst: u64,
    lenp: u64,
    out: u64,
}

impl ReplyTaker for GuestReply {
    fn wants_header(&self) -> bool {
        self.out != 0
    }

    fn header_word(&mut self, c: &mut Cpu, index: u32, word: u32) {
        let at = (self.out as u32).wrapping_add(4 * index);
        if index == 0 {
            c.sw(at, word.into());
        } else {
            store_word_unaligned(c, at, word);
        }
    }

    fn payload(&mut self, c: &mut Cpu, ping: u32) -> R<()> {
        let lenp = self.lenp;
        if lenp != 0 {
            let count_word = c.lw(ping);
            let len_word = c.lw(lenp as u32);
            let sub = sx((count_word as u32).wrapping_sub(0x10));
            let cap = (sub as i64) < (len_word as i64);
            let src_base = if cap {
                c.sw(lenp as u32, sub);
                c.lw(ping.wrapping_add(PING_BUFFER))
            } else {
                c.lw(ping.wrapping_add(PING_BUFFER))
            };
            let len = c.lw(lenp as u32);
            let src = sx((src_base as u32).wrapping_add(0x10));
            call_full(c, MEMCPY, [self.dst, src, len, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    }
}

/// A ping reply as values: the header words and the payload (at most `cap` bytes).
pub struct PingReply {
    pub header: [u32; 4],
    pub payload: Vec<u8>,
    cap: i64,
}

impl ReplyTaker for PingReply {
    fn wants_header(&self) -> bool {
        true
    }

    fn header_word(&mut self, _c: &mut Cpu, index: u32, word: u32) {
        self.header[index as usize] = word;
    }

    fn payload(&mut self, c: &mut Cpu, ping: u32) -> R<()> {
        let count_word = c.lw(ping);
        let sub = sx((count_word as u32).wrapping_sub(0x10));
        let len = if (sub as i64) < self.cap {
            sub as i64
        } else {
            self.cap
        };
        let src = c.lw(ping.wrapping_add(PING_BUFFER)).wrapping_add(0x10) as u32;
        self.payload = (0..len.max(0) as u32)
            .map(|i| c.lbu(src.wrapping_add(i)) as u8)
            .collect();
        Ok(())
    }
}

/// `u32 ProtoPingResponse(ping, dst, lenp, out)` (0x3e7500): take a queued ping reply, copy the
/// 16-byte header to `out` and the payload after it to `dst` (capping `*lenp`), clear the count
/// and tick, then unless flagged or pending or re-armed under 6 ticks ago issue the `ping/resp`
/// RPC into the ping's reply buffer and return the header word (0 when nothing was queued).
pub fn proto_ping_response(c: &mut Cpu, ping: u32, dst: u64, lenp: u64, out: u64) -> R<u64> {
    Ok(take_ping_reply(c, ping, &mut GuestReply { dst, lenp, out })?.0)
}

/// [`proto_ping_response`] with the reply as values (payload capped at `cap` bytes): the result
/// word (the header's first word, 0 when nothing was queued) and the reply, if one was queued.
pub fn proto_ping_reply(c: &mut Cpu, ping: u32, cap: i64) -> R<(u64, Option<PingReply>)> {
    let mut reply = PingReply {
        header: [0; 4],
        payload: Vec::new(),
        cap,
    };
    let (word, took) = take_ping_reply(c, ping, &mut reply)?;
    Ok((word, took.then_some(reply)))
}

/// Take the queued reply (if any) into `to`, then the re-arm tail: the result word and whether a
/// reply was queued.
fn take_ping_reply(c: &mut Cpu, ping: u32, to: &mut dyn ReplyTaker) -> R<(u64, bool)> {
    let mut took = false;
    let word = with_frame(c, 0x50, |c, frame| {
        c.sw(frame.wrapping_add(0x10), 0);
        let count = c.lw(ping.wrapping_add(PING_COUNT)) as i64;
        if count > 0 {
            took = true;
            let reply = c.lw(ping.wrapping_add(PING_BUFFER)) as u32;
            let word = load_word_unaligned(c, reply);
            store_word_unaligned(c, frame.wrapping_add(0x10), word);
            let header = c.lw(frame.wrapping_add(0x10));
            if to.wants_header() {
                to.header_word(c, 0, header as u32);
                for index in 1..4u32 {
                    let reply = c.lw(ping.wrapping_add(PING_BUFFER)) as u32;
                    let w = load_word_unaligned(c, reply.wrapping_add(4 * index));
                    to.header_word(c, index, w);
                }
            }
            to.payload(c, ping)?;
            c.sw(ping.wrapping_add(PING_COUNT), 0);
            c.sw(ping.wrapping_add(PING_TICK), 0);
        }
        let flagged = c.lw(ping.wrapping_add(PING_FLAG)) != 0;
        if !flagged {
            let pending = (c.lw(ping.wrapping_add(PING_COUNT)) as i64) > 0;
            if !pending {
                let quiet = c.lw(ping.wrapping_add(PING_TICK)) == 0;
                let mut send = true;
                if !quiet {
                    let tick = call_full(c, NET_TICK, [0; 8])?;
                    let stored = c.lw(ping.wrapping_add(PING_TICK));
                    let delta = sx((tick as u32).wrapping_sub(stored as u32));
                    let fresh = (delta as i64) < 6;
                    send = !fresh;
                }
                if send {
                    let tick = call_full(c, NET_TICK, [0; 8])?;
                    c.sw(ping.wrapping_add(PING_TICK), tick);
                    c.sw(ping.wrapping_add(PING_FLAG), 1);
                    let pending = c.lw(ping.wrapping_add(PING_COUNT)) != 0;
                    if !pending {
                        let replybuf = c.lw(ping.wrapping_add(PING_BUFFER));
                        let end = sx((replybuf as u32).wrapping_add(0x7ff));
                        call_full(c, INVALID_DCACHE, [replybuf, end, 0, 0, 0, 0, 0, 0])?;
                        c.sw(ping.wrapping_add(PING_COUNT), 0xffff_ffff);
                    }
                    let req = sx(PING_RESPONSE_RECORD);
                    call_full(
                        c,
                        DIRTY_RPC_INIT_REQUEST,
                        [req, TAG_PING as u64, TAG_RESP as u64, 0, 0, 0, 0, 0],
                    )?;
                    let callback = sx(PING_RESPONSE_CALLBACK);
                    let t2 = c.lw(ping.wrapping_add(PING_BUFFER));
                    let a2 = c.lw(ping.wrapping_add(PING_HANDLE));
                    c.sw(frame, callback);
                    c.sw(frame.wrapping_add(8), sx(ping));
                    call_full(
                        c,
                        DIRTY_RPC_CALL,
                        [req, 1, a2, 0, 0, 0, t2, PING_RESPONSE_SIZE as u64],
                    )?;
                }
            }
        }
        Ok(c.lw(frame.wrapping_add(0x10)))
    })?;
    Ok((word, took))
}

// --- LobbyApi_DebugPrintf (0x003e76a8). --------------------------------------------------------

/// `void LobbyApi_DebugPrintf(api, fmt, ...)` (0x3e76a8): format the text (at most `0xfff`
/// bytes; `regs` are the arguments in `a2`..`t3`, the rest are at `stack`, the caller's `sp`)
/// and give it to the debug callback at `api+0x548` with its argument from `api+0x544`.
///
/// Boundary: the text is written into a lent `0x1090`-byte frame only for the callback, a
/// registered guest function pointer that takes the buffer's address.
pub fn lobby_api_debug_printf(
    c: &mut Cpu,
    api: u32,
    fmt: u32,
    regs: [u64; 6],
    stack: u32,
) -> R<()> {
    const MAX_TEXT: usize = 0xfff;
    let mut text = sprintf_slots(c, fmt, &regs, stack);
    text.truncate(MAX_TEXT);
    let callback = c.lw(api.wrapping_add(LOBBY_API_DEBUG_CB));
    let target = callback as u32;
    if target == 0 {
        // The old body leaves the (null) callback word in `v0`.
        c.g[V0][0] = callback;
        return Ok(());
    }
    with_frame(c, 0x1090, |c, frame| {
        for (i, &byte) in text.iter().enumerate() {
            c.sb(frame.wrapping_add(i as u32), byte.into());
        }
        c.sb(frame.wrapping_add(text.len() as u32), 0);
        let debug_arg = c.lw(api.wrapping_add(LOBBY_API_DEBUG_ARG));
        call_full(c, target, [debug_arg, sx(frame), 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- LobbyApi_AddRequest (0x003e7718). ---------------------------------------------------------

/// `void* LobbyApi_AddRequest(api, tag, a2, a3)` (0x3e7718): allocate a `0x44`-byte request,
/// fill its tag/payload words, give it the next id from `api+0x54c`, and link it into the queue
/// at `api+0x53c` in front of the first `'ping'` request or at the tail. Returns the request,
/// or 0 when the allocation fails.
pub fn lobby_api_add_request(c: &mut Cpu, api: u32, tag: u32, a2: u32, a3: u32) -> R<u64> {
    let alloc = call_full(
        c,
        LOBBY_MEM_ALLOC,
        [LOBBY_REQ_SIZE as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if alloc == 0 {
        return Ok(alloc);
    }
    let req = alloc as u32;
    c.sw(req.wrapping_add(LOBBY_REQ_TAG), tag as u64);
    c.sw(req.wrapping_add(LOBBY_REQ_ARG2), a2 as u64);
    c.sw(req.wrapping_add(LOBBY_REQ_ARG3), a3 as u64);
    c.sw(req.wrapping_add(LOBBY_REQ_NEXT), 0);
    let id = c.lw(api.wrapping_add(LOBBY_API_REQ_ID));
    c.sw(req.wrapping_add(LOBBY_REQ_ID), id);
    let next_id = sx((id as u32).wrapping_add(1)) & REQ_ID_MASK;
    let head = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
    c.sw(api.wrapping_add(LOBBY_API_REQ_ID), next_id);
    if head == 0 {
        c.sw(api.wrapping_add(LOBBY_API_REQUESTS), req as u64);
        c.sw(req.wrapping_add(LOBBY_REQ_NEXT), 0);
        return Ok(alloc);
    }
    let head_tag = c.lw((head as u32).wrapping_add(LOBBY_REQ_TAG));
    if head_tag == TAG_PING as u64 {
        c.sw(api.wrapping_add(LOBBY_API_REQUESTS), req as u64);
        c.sw(req.wrapping_add(LOBBY_REQ_NEXT), head);
        return Ok(alloc);
    }
    let mut current = head as u32;
    loop {
        let next = c.lw(current.wrapping_add(LOBBY_REQ_NEXT));
        let link = current.wrapping_add(LOBBY_REQ_NEXT);
        if next == 0 {
            c.sw(link, req as u64);
            c.sw(req.wrapping_add(LOBBY_REQ_NEXT), 0);
            break;
        }
        let next_tag = c.lw((next as u32).wrapping_add(LOBBY_REQ_TAG));
        if next_tag == TAG_PING as u64 {
            c.sw(link, req as u64);
            c.sw(req.wrapping_add(LOBBY_REQ_NEXT), next);
            break;
        }
        current = c.lw(link) as u32;
        if event_due(c) {
            deliver_event_here(c, 0x003e_77a8);
        }
    }
    Ok(alloc)
}

// --- LobbyApi_PopRequest (0x003e77f0). ---------------------------------------------------------

/// `int LobbyApi_PopRequest(api, out, tag)` (0x3e77f0): zero the `0x44`-byte `out`, then inspect
/// only the queue head at `api+0x53c`: when its tag is `tag` or `tag` is the `'DQUE'` wildcard,
/// unlink it, copy it into `out` and free it. Returns whether the queue is non-empty afterwards.
pub fn lobby_api_pop_request(c: &mut Cpu, api: u32, out_full: u64, tag: u64) -> R<u64> {
    let (_, pending) = pop_request_inner(c, api, Some(out_full), tag)?;
    Ok(pending)
}

/// The first `0x40` bytes of a request taken off the queue by
/// [`lobby_api_pop_request_value`] (the reply callback at `+0x38` and its argument at `+0x3c`).
pub struct PoppedRequest {
    bytes: [u8; 0x40],
}

impl PoppedRequest {
    fn word(&self, at: u32) -> u32 {
        let at = at as usize;
        u32::from_le_bytes([
            self.bytes[at],
            self.bytes[at + 1],
            self.bytes[at + 2],
            self.bytes[at + 3],
        ])
    }

    /// The reply callback (0 when there is none).
    pub fn callback(&self) -> u32 {
        self.word(LOBBY_REQ_ARG2)
    }

    /// The callback's argument.
    pub fn callback_arg(&self) -> u32 {
        self.word(LOBBY_REQ_ARG3)
    }
}

/// [`lobby_api_pop_request`] with the taken request as a value, and whether the queue is
/// non-empty afterwards (the old result). With `out` the old `0x44`-byte record is also written
/// there (zeroed first, then the node's `0x40` bytes and its next link at `+0x40`); without it
/// the record exists only as the returned value.
pub fn lobby_api_pop_request_value(
    c: &mut Cpu,
    api: u32,
    out: Option<u32>,
    tag: u64,
) -> R<(Option<PoppedRequest>, u64)> {
    pop_request_inner(c, api, out.map(sx), tag)
}

/// Body of [`lobby_api_pop_request_value`] with the `out` lane whole (the old body forwards it
/// to `memset` as it came; the copy uses its low word).
fn pop_request_inner(
    c: &mut Cpu,
    api: u32,
    out_full: Option<u64>,
    tag: u64,
) -> R<(Option<PoppedRequest>, u64)> {
    let out = out_full.map(|o| o as u32);
    if let Some(out_full) = out_full {
        call_full(
            c,
            MEMSET,
            [out_full, 0, LOBBY_REQ_SIZE as u64, 0, 0, 0, 0, 0],
        )?;
    }
    let head = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
    if head == 0 {
        let v0 = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
        return Ok((None, (0u64 < v0) as u64));
    }
    let head_tag = c.lw((head as u32).wrapping_add(LOBBY_REQ_TAG));
    if head_tag != tag && tag != TAG_DQUE {
        let v0 = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
        return Ok((None, (0u64 < v0) as u64));
    }
    let node = head as u32;
    let next = c.lw(node.wrapping_add(LOBBY_REQ_NEXT));
    let aligned = ((node | out.unwrap_or(node)) & 7) == 0;
    let mut bytes = [0u8; 0x40];
    c.sw(api.wrapping_add(LOBBY_API_REQUESTS), next);
    for block in 0..2u32 {
        let s = node.wrapping_add(0x20 * block);
        let w = if aligned {
            [
                c.ld(s),
                c.ld(s.wrapping_add(8)),
                c.ld(s.wrapping_add(0x10)),
                c.ld(s.wrapping_add(0x18)),
            ]
        } else {
            [
                load_qword_unaligned(c, s),
                load_qword_unaligned(c, s.wrapping_add(8)),
                load_qword_unaligned(c, s.wrapping_add(0x10)),
                load_qword_unaligned(c, s.wrapping_add(0x18)),
            ]
        };
        keep_quads(&mut bytes, block, &w);
        if let Some(out) = out {
            let d = out.wrapping_add(0x20 * block);
            for (i, &q) in w.iter().enumerate() {
                let at = d.wrapping_add(8 * i as u32);
                if aligned {
                    c.sd(at, q);
                } else {
                    store_qword_unaligned(c, at, q);
                }
            }
        }
        if block == 0 && event_due(c) {
            deliver_event_here(c, if aligned { 0x003e_78bc } else { 0x003e_7864 });
        }
    }
    let tail = c.lw(node.wrapping_add(LOBBY_REQ_NEXT));
    if let Some(out) = out {
        c.sw(out.wrapping_add(0x40), tail);
    }
    call_full(c, LOBBY_MEM_FREE, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
    let v0 = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
    Ok((Some(PoppedRequest { bytes }), (0u64 < v0) as u64))
}

// --- LobbyApi_PopPingRequest (0x003e7918). -----------------------------------------------------

/// `int LobbyApi_PopPingRequest(api, out, name, addr, now)` (0x3e7918): find the first `'ping'`
/// request in the queue at `api+0x53c` whose address is `addr` and whose name compares equal to
/// `name`, or, when `addr` is -1, whose deadline is before `now`; unlink it, copy it into `out`,
/// free it and count it off `api+0x540`. Returns 1 when one was taken, else 0.
pub fn lobby_api_pop_ping_request(
    c: &mut Cpu,
    api: u32,
    out: u32,
    name: u64,
    addr: u64,
    now: u64,
) -> R<u64> {
    let taken = pop_ping_request(c, api, Some(out), name, addr, now)?;
    Ok(taken.is_some() as u64)
}

/// The first `0x40` bytes of a ping request taken off the queue (the node's fields: address at
/// `+8`, deadline at `+0xc`, name at `+0x18`, reply callback at `+0x38` and its argument at `+0x3c`).
pub struct PingRequest {
    bytes: [u8; 0x40],
}

impl PingRequest {
    fn word(&self, at: usize) -> u32 {
        u32::from_le_bytes([
            self.bytes[at],
            self.bytes[at + 1],
            self.bytes[at + 2],
            self.bytes[at + 3],
        ])
    }

    /// The pinged address.
    pub fn address(&self) -> u32 {
        self.word(LOBBY_PINGREQ_ADDR as usize)
    }

    /// The name text (up to its NUL, at most the 0x20 bytes the field holds).
    pub fn name(&self) -> &[u8] {
        let field = &self.bytes[LOBBY_PINGREQ_NAME as usize..LOBBY_PINGREQ_NAME as usize + 0x20];
        let end = field.iter().position(|&b| b == 0).unwrap_or(field.len());
        &field[..end]
    }

    /// The reply callback (0 when there is none).
    pub fn callback(&self) -> u32 {
        self.word(LOBBY_REQ_ARG2 as usize)
    }

    /// The callback's argument.
    pub fn callback_arg(&self) -> u32 {
        self.word(LOBBY_REQ_ARG3 as usize)
    }
}

/// [`lobby_api_pop_ping_request`] with the taken request as a value; with `out` the node is also
/// copied there (its `0x40` bytes and the next link at `+0x40`), as the old record copy did.
pub fn pop_ping_request(
    c: &mut Cpu,
    api: u32,
    out: Option<u32>,
    name: u64,
    addr: u64,
    now: u64,
) -> R<Option<PingRequest>> {
    let head = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
    if head == 0 {
        return Ok(None);
    }
    let mut link = api.wrapping_add(LOBBY_API_REQUESTS);
    loop {
        let node_full = c.lw(link);
        let node = node_full as u32;
        let tag = c.lw(node.wrapping_add(LOBBY_REQ_TAG));
        if tag != TAG_PING as u64 {
            let cur = c.lw(link) as u32;
            let next = c.lw(cur.wrapping_add(LOBBY_REQ_NEXT));
            link = cur.wrapping_add(LOBBY_REQ_NEXT);
            if next != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x003e_7970);
                }
                continue;
            }
            break;
        }
        let node_addr = c.lw(node.wrapping_add(LOBBY_PINGREQ_ADDR));
        let mut pop = false;
        if node_addr == addr {
            let cmp = call_full(
                c,
                STRCMP,
                [
                    name,
                    sx(node.wrapping_add(LOBBY_PINGREQ_NAME)),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            if cmp == 0 {
                pop = true;
            }
        }
        if !pop {
            if addr != 0xffff_ffff_ffff_ffff {
                let cur = c.lw(link) as u32;
                let next = c.lw(cur.wrapping_add(LOBBY_REQ_NEXT));
                link = cur.wrapping_add(LOBBY_REQ_NEXT);
                if next != 0 {
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_7970);
                    }
                    continue;
                }
                break;
            }
            let deadline = c.lw(node.wrapping_add(LOBBY_PINGREQ_DEADLINE));
            if (deadline as i64) < (now as i64) {
                // The old body set `pop` here; it is not read again before the pop tail.
            } else {
                let cur = c.lw(link) as u32;
                let next = c.lw(cur.wrapping_add(LOBBY_REQ_NEXT));
                link = cur.wrapping_add(LOBBY_REQ_NEXT);
                if next != 0 {
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_7970);
                    }
                    continue;
                }
                break;
            }
        }
        let next = c.lw(node.wrapping_add(LOBBY_REQ_NEXT));
        let aligned = ((node | out.unwrap_or(node)) & 7) == 0;
        let mut bytes = [0u8; 0x40];
        c.sw(link, next);
        if aligned {
            for block in 0..2u32 {
                let s = node.wrapping_add(0x20 * block);
                let w = [
                    c.ld(s),
                    c.ld(s.wrapping_add(8)),
                    c.ld(s.wrapping_add(0x10)),
                    c.ld(s.wrapping_add(0x18)),
                ];
                keep_quads(&mut bytes, block, &w);
                if let Some(out) = out {
                    let d = out.wrapping_add(0x20 * block);
                    c.sd(d, w[0]);
                    c.sd(d.wrapping_add(8), w[1]);
                    c.sd(d.wrapping_add(0x10), w[2]);
                    c.sd(d.wrapping_add(0x18), w[3]);
                }
                if block == 0 && event_due(c) {
                    deliver_event_here(c, 0x003e_7a28);
                }
            }
        } else {
            for block in 0..2u32 {
                let s = node.wrapping_add(0x20 * block);
                let w = [
                    load_qword_unaligned(c, s),
                    load_qword_unaligned(c, s.wrapping_add(8)),
                    load_qword_unaligned(c, s.wrapping_add(0x10)),
                    load_qword_unaligned(c, s.wrapping_add(0x18)),
                ];
                keep_quads(&mut bytes, block, &w);
                if let Some(out) = out {
                    let d = out.wrapping_add(0x20 * block);
                    store_qword_unaligned(c, d, w[0]);
                    store_qword_unaligned(c, d.wrapping_add(8), w[1]);
                    store_qword_unaligned(c, d.wrapping_add(0x10), w[2]);
                    store_qword_unaligned(c, d.wrapping_add(0x18), w[3]);
                }
                if block == 0 && event_due(c) {
                    deliver_event_here(c, 0x003e_79d0);
                }
            }
        }
        let tail = c.lw(node.wrapping_add(LOBBY_REQ_NEXT));
        if let Some(out) = out {
            c.sw(out.wrapping_add(0x40), tail);
        }
        call_full(c, LOBBY_MEM_FREE, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
        let count = c.lw(api.wrapping_add(LOBBY_API_PING_COUNT));
        let count_next = sx((count as u32).wrapping_sub(1));
        c.sw(api.wrapping_add(LOBBY_API_PING_COUNT), count_next);
        return Ok(Some(PingRequest { bytes }));
    }
    Ok(None)
}

/// Keep the four quadwords copied for `block` (32 bytes each) in a request's byte image.
fn keep_quads(bytes: &mut [u8; 0x40], block: u32, quads: &[u64; 4]) {
    for (i, quad) in quads.iter().enumerate() {
        let at = 0x20 * block as usize + 8 * i;
        bytes[at..at + 8].copy_from_slice(&quad.to_le_bytes());
    }
}

// --- LobbyApi_FlushRequests (0x003e7ac0). ------------------------------------------------------

/// `void LobbyApi_FlushRequests(api)` (0x3e7ac0): pop and free requests with the `'DQUE'`
/// wildcard until the queue at `api+0x53c` is empty. The `out` record passed to
/// `LobbyApi_PopRequest` is a discarded scratch buffer in a frame of the old size.
pub fn lobby_api_flush_requests(c: &mut Cpu, api: u32) -> R<()> {
    with_frame(c, 0x70, |c, frame| loop {
        call_full(
            c,
            LOBBY_API_POP_REQUEST,
            [sx(api), sx(frame), TAG_DQUE, 0, 0, 0, 0, 0],
        )?;
        if c.g[V0][0] != 0 {
            if event_due(c) {
                deliver_event_here(c, 0x003e_7ad8);
            }
            continue;
        }
        return Ok(());
    })
}

// --- LobbyApi_UpdateRoomCount (0x003e7b00). ----------------------------------------------------

/// `void LobbyApi_UpdateRoomCount(api, room, count)` (0x3e7b00): look `room` up in slot 0's
/// hash; when its entry's count (`+0x10`) differs from `count`, store `count`, print it into the
/// entry's text at `+0x14` and update the entry in slot 0's list.
pub fn lobby_api_update_room_count(c: &mut Cpu, api: u32, room: u64, count: u64) -> R<()> {
    let table = c.lw(api.wrapping_add(LOBBY_API_TABLES));
    if table == 0 {
        return Ok(());
    }
    let key = call_full(c, LOBBY_HASH_FIND_INT, [table, room, 0, 0, 0, 0, 0, 0])?;
    if key == 0 {
        return Ok(());
    }
    let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
    let data = call_full(c, LOBBY_LIST_GET_DATA, [list, key, 0, 0, 0, 0, 0, 0])?;
    if data == 0 {
        return Ok(());
    }
    let old = c.lw((data as u32).wrapping_add(0x10));
    c.g[V0][0] = old;
    if count != old {
        c.sw((data as u32).wrapping_add(0x10), count);
        call_full(
            c,
            SPRINTF,
            [
                sx((data as u32).wrapping_add(0x14)),
                sx(ROOM_COUNT_FORMAT),
                count,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
        call_full(c, LOBBY_LIST_UPDATE, [list, key, data, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- LobbyApi_SortLists (0x003e7ba0). ----------------------------------------------------------

/// `void LobbyApi_SortLists(api)` (0x3e7ba0): for each of the 8 list slots at `api+0x310` that
/// has a hash and a notify callback (`+8`), sort its list; when the sort reports a change, call
/// the callback with `api`, a `{2, slot, 0, list}` event record and the slot's argument (`+0xc`).
pub fn lobby_api_sort_lists(c: &mut Cpu, api: u32) -> R<()> {
    with_frame(c, 0x60, |c, frame| {
        for slot in 0..8u32 {
            let base = api
                .wrapping_add(LOBBY_API_TABLES)
                .wrapping_add(LOBBY_SLOT_SIZE.wrapping_mul(slot));
            let hash = c.lw(base.wrapping_add(LOBBY_SLOT_HASH));
            if hash != 0 {
                let notify = c.lw(base.wrapping_add(LOBBY_SLOT_NOTIFY));
                if notify != 0 {
                    let list = c.lw(base.wrapping_add(LOBBY_SLOT_LIST));
                    let changed = call_full(c, LOBBY_LIST_SORT, [list, 0, 0, 0, 0, 0, 0, 0])?;
                    if (changed as i64) > 0 {
                        let list_arg = c.lw(base.wrapping_add(LOBBY_SLOT_LIST));
                        let notify_fn = c.lw(base.wrapping_add(LOBBY_SLOT_NOTIFY));
                        let slot_arg = c.lw(base.wrapping_add(LOBBY_SLOT_ARG));
                        c.sw(frame.wrapping_add(0xc), list_arg);
                        c.sw(frame, 2);
                        c.sw(frame.wrapping_add(4), sx(slot));
                        c.sw(frame.wrapping_add(8), 0);
                        call_full(
                            c,
                            notify_fn as u32,
                            [sx(api), sx(frame), slot_arg, 0, 0, 0, 0, 0],
                        )?;
                    }
                }
            }
            if slot + 1 < 8 && event_due(c) {
                deliver_event_here(c, 0x003e_7bc8);
            }
        }
        set_ret(c, 0);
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

fn a_proto_ping_response(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_ping_response(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_lobby_api_add_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_add_request(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_u64(c, ra, r);
}

fn a_lobby_api_pop_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_pop_request(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_api_pop_ping_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_pop_ping_request(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_lobby_api_flush_requests(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_flush_requests(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_lobby_api_update_room_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_update_room_count(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_lobby_api_sort_lists(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_sort_lists(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_net_game_util_query(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_query(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_proto_ping_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_ping_create(c);
    done_u64(c, ra, r);
}

fn a_proto_ping_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_ping_destroy(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_proto_ping_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_ping_request(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_lobby_api_debug_printf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let regs = std::array::from_fn(|i| arg64(c, 2 + i));
    let stack = c.g[SP][0] as u32;
    let r = lobby_api_debug_printf(c, arg(c, 0), arg(c, 1), regs, stack);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_72a0, a_net_game_util_query, "NetGameUtilQuery"),
    (0x003e_7340, a_proto_ping_create, "ProtoPingCreate"),
    (0x003e_73e0, a_proto_ping_destroy, "ProtoPingDestroy"),
    (0x003e_7450, a_proto_ping_request, "ProtoPingRequest"),
    (0x003e_7500, a_proto_ping_response, "ProtoPingResponse"),
    (
        0x003e_76a8,
        a_lobby_api_debug_printf,
        "LobbyApi_DebugPrintf",
    ),
    (0x003e_7718, a_lobby_api_add_request, "LobbyApi_AddRequest"),
    (0x003e_77f0, a_lobby_api_pop_request, "LobbyApi_PopRequest"),
    (
        0x003e_7918,
        a_lobby_api_pop_ping_request,
        "LobbyApi_PopPingRequest",
    ),
    (
        0x003e_7ac0,
        a_lobby_api_flush_requests,
        "LobbyApi_FlushRequests",
    ),
    (
        0x003e_7b00,
        a_lobby_api_update_room_count,
        "LobbyApi_UpdateRoomCount",
    ),
    (0x003e_7ba0, a_lobby_api_sort_lists, "LobbyApi_SortLists"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyapi_2`).
    const GATE: u32 = DATA + 0x27d0;
    const MAGIC: u32 = 0x5e21_000e;

    // Config, journals, scripts and fixture objects: DATA + 0x10000 .. 0x40000.
    const CFG: u32 = DATA + 0x10000;
    const JOURNAL: u32 = DATA + 0x10200;
    const SCRIPT: u32 = DATA + 0x11000;
    const API: u32 = DATA + 0x20000;
    const PING: u32 = DATA + 0x20800;
    const REPLYBUF: u32 = DATA + 0x21000;
    const OUT: u32 = DATA + 0x22800;
    const DST: u32 = DATA + 0x22900;
    const LENP: u32 = DATA + 0x22a00;
    const NODES: u32 = DATA + 0x24000;
    const ENTRY: u32 = DATA + 0x25000;
    const ALLOC: u32 = DATA + 0x30000;
    const NAME: u32 = DATA + 0x33000;

    // Config offsets.
    const CFG_CNT_TICK: u32 = CFG + 0x00;
    const CFG_CNT_POP: u32 = CFG + 0x04;
    const CFG_CNT_SORT: u32 = CFG + 0x08;
    const CFG_CNT_STRCMP: u32 = CFG + 0x0c;
    const CFG_RPC_REPLY: u32 = CFG + 0x10;
    const CFG_RPC_RET: u32 = CFG + 0x14;
    const CFG_ALLOC: u32 = CFG + 0x18;
    const CFG_HASHFIND: u32 = CFG + 0x1c;
    const CFG_LISTGET: u32 = CFG + 0x20;

    // Script arrays (8 words each).
    const SCRIPT_TICK: u32 = SCRIPT + 0x00;
    const SCRIPT_POP: u32 = SCRIPT + 0x40;
    const SCRIPT_SORT: u32 = SCRIPT + 0x80;
    const SCRIPT_STRCMP: u32 = SCRIPT + 0xc0;

    // Journal slots.
    const J_RPC_CALL: u32 = JOURNAL + 0x000;
    const J_RPC_INIT: u32 = JOURNAL + 0x080;
    const J_MEMSET: u32 = JOURNAL + 0x0c0;
    const J_MEMCPY: u32 = JOURNAL + 0x100;
    const J_ALLOC: u32 = JOURNAL + 0x140;
    const J_FREE: u32 = JOURNAL + 0x180;
    const J_INVDC: u32 = JOURNAL + 0x200;
    const J_STRCMP: u32 = JOURNAL + 0x280;
    const J_SPRINTF: u32 = JOURNAL + 0x2c0;
    const J_HASHFIND: u32 = JOURNAL + 0x300;
    const J_LISTGET: u32 = JOURNAL + 0x340;
    const J_LISTUPD: u32 = JOURNAL + 0x380;
    const J_LISTSORT: u32 = JOURNAL + 0x3c0;
    const J_POPREQ: u32 = JOURNAL + 0x400;
    const J_LALLOC: u32 = JOURNAL + 0x440;
    const J_LFREE: u32 = JOURNAL + 0x480;
    const J_TICK: u32 = JOURNAL + 0x4c0;

    fn journal(c: &mut Cpu, at: u32, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at.wrapping_add(8 * i as u32), *v);
        }
    }

    fn reset_all(c: &mut Cpu) {
        c.bus.write32(CFG_CNT_TICK, 0);
        c.bus.write32(CFG_CNT_POP, 0);
        c.bus.write32(CFG_CNT_SORT, 0);
        c.bus.write32(CFG_CNT_STRCMP, 0);
    }

    fn r64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn next_script(c: &mut Cpu, counter: u32, script: u32, default: u32) -> u32 {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        if n < 8 {
            c.bus.read32(script.wrapping_add(4 * n))
        } else {
            default
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_003f4c98_init, s14, f_003f4c98__generated, |c| {
        journal(c, J_RPC_INIT, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_003f4c68_call, s14, f_003f4c68__generated, |c| {
        let sp = c.g[SP][0] as u32;
        let stack0 = c.lw(sp);
        let stack8 = c.lw(sp.wrapping_add(8));
        journal(
            c,
            J_RPC_CALL,
            &[
                c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
                c.g[T3][0], stack0, stack8,
            ],
        );
        if stack0 == 1 && (stack8 as u32) != 0 {
            let reply = c.bus.read32(CFG_RPC_REPLY);
            c.sw(stack8 as u32, reply as u64);
        }
        c.g[V0][0] = sx(c.bus.read32(CFG_RPC_RET));
    });

    gated_fake!(fake_00256bb0_alloc, s06, f_00256bb0__generated, |c| {
        journal(c, J_ALLOC, &[c.g[A0][0]]);
        let p = c.bus.read32(CFG_ALLOC);
        c.g[V0][0] = sx(p);
    });

    gated_fake!(fake_00256bd8_free, s06, f_00256bd8__generated, |c| {
        journal(c, J_FREE, &[c.g[A0][0]]);
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_00416210_memset, s15, f_00416210__generated, |c| {
        journal(c, J_MEMSET, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let a0 = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let n = c.g[A2][0] as u32;
        if a0 >= DATA && a0 < DATA + 0x40000 && n <= 0x2000 {
            for i in 0..n {
                c.sb(a0.wrapping_add(i), val as u64);
            }
        }
        c.g[V0][0] = c.g[A0][0];
    });

    gated_fake!(fake_0041605c_memcpy, s15, f_0041605c__generated, |c| {
        journal(c, J_MEMCPY, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = c.g[A0][0];
    });

    gated_fake!(fake_004247d8_invdc, s15, f_004247d8__generated, |c| {
        journal(c, J_INVDC, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_003f4de8_nettick, s14, f_003f4de8__generated, |c| {
        let v = next_script(c, CFG_CNT_TICK, SCRIPT_TICK, 0);
        journal(c, J_TICK, &[sx(v)]);
        c.g[V0][0] = sx(v);
    });

    // The old body formats through `vsprintf`; the typed side formats natively
    // (`sprintf_slots`), so this call is dropped from the comparison (`debug_map`). The text lands
    // in the stack window, which is not compared.
    gated_fake!(fake_004186c8_vsprintf, s15, f_004186c8__generated, |c| {
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_002591e8_lalloc, s06, f_002591e8__generated, |c| {
        journal(c, J_LALLOC, &[c.g[A0][0]]);
        let p = c.bus.read32(CFG_ALLOC);
        c.g[V0][0] = sx(p);
    });

    gated_fake!(fake_00259210_lfree, s06, f_00259210__generated, |c| {
        journal(c, J_LFREE, &[c.g[A0][0]]);
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_003e77f0_popreq, s14, f_003e77f0__generated, |c| {
        journal(c, J_POPREQ, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let v = next_script(c, CFG_CNT_POP, SCRIPT_POP, 0);
        c.g[V0][0] = sx(v);
    });

    gated_fake!(fake_003eeee8_hashfind, s14, f_003eeee8__generated, |c| {
        journal(c, J_HASHFIND, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = sx(c.bus.read32(CFG_HASHFIND));
    });

    gated_fake!(fake_003ee468_listget, s14, f_003ee468__generated, |c| {
        journal(c, J_LISTGET, &[c.g[A0][0], c.g[A1][0]]);
        c.g[V0][0] = sx(c.bus.read32(CFG_LISTGET));
    });

    gated_fake!(fake_003ee3e0_listupd, s14, f_003ee3e0__generated, |c| {
        journal(c, J_LISTUPD, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_003ee620_listsort, s14, f_003ee620__generated, |c| {
        journal(c, J_LISTSORT, &[c.g[A0][0]]);
        let v = next_script(c, CFG_CNT_SORT, SCRIPT_SORT, 0);
        c.g[V0][0] = sx(v);
    });

    gated_fake!(fake_004165a8_strcmp, s15, f_004165a8__generated, |c| {
        journal(c, J_STRCMP, &[c.g[A0][0], c.g[A1][0]]);
        let v = next_script(c, CFG_CNT_STRCMP, SCRIPT_STRCMP, 1);
        c.g[V0][0] = sx(v);
    });

    gated_fake!(fake_00417828_sprintf, s15, f_00417828__generated, |c| {
        journal(c, J_SPRINTF, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        c.g[V0][0] = 0;
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_one {
                ($module:ident, $addr:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$module::$addr),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            hook_one!(s14, OVERRIDE_003F4C98, fake_003f4c98_init);
            hook_one!(s14, OVERRIDE_003F4C68, fake_003f4c68_call);
            hook_one!(s06, OVERRIDE_00256BB0, fake_00256bb0_alloc);
            hook_one!(s06, OVERRIDE_00256BD8, fake_00256bd8_free);
            hook_one!(s15, OVERRIDE_00416210, fake_00416210_memset);
            hook_one!(s15, OVERRIDE_0041605C, fake_0041605c_memcpy);
            hook_one!(s15, OVERRIDE_004247D8, fake_004247d8_invdc);
            hook_one!(s14, OVERRIDE_003F4DE8, fake_003f4de8_nettick);
            hook_one!(s15, OVERRIDE_004186C8, fake_004186c8_vsprintf);
            hook_one!(s06, OVERRIDE_002591E8, fake_002591e8_lalloc);
            hook_one!(s06, OVERRIDE_00259210, fake_00259210_lfree);
            hook_one!(s14, OVERRIDE_003E77F0, fake_003e77f0_popreq);
            hook_one!(s14, OVERRIDE_003EEEE8, fake_003eeee8_hashfind);
            hook_one!(s14, OVERRIDE_003EE468, fake_003ee468_listget);
            hook_one!(s14, OVERRIDE_003EE3E0, fake_003ee3e0_listupd);
            hook_one!(s14, OVERRIDE_003EE620, fake_003ee620_listsort);
            hook_one!(s15, OVERRIDE_004165A8, fake_004165a8_strcmp);
            hook_one!(s15, OVERRIDE_00417828, fake_00417828_sprintf);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn set_args(c: &mut Cpu, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = *v;
        }
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            reset_all(c);
            fix(c, &mut r, seed);
        });
    }

    fn write32(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    fn write_script(c: &mut Cpu, script: u32, vals: &[u32]) {
        for i in 0..8u32 {
            let v = vals.get(i as usize).copied().unwrap_or(0);
            c.bus.write32(script + 4 * i, v);
        }
    }

    // --- Pairs that record RESULT (return value in v0), for the v0-returning functions. -------

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(JOURNAL + 0x700, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(JOURNAL + 0x700, c.g[V0][0]);
            }
        };
    }

    // --- NetGameUtilQuery (held). --------------------------------------------------------------
    // Branches: name 0 (default string) / nonzero (canonical and noncanonical high word); whole
    // 64-bit ctx/a/b lanes forwarded to DirtyRpc_Call.

    v0_pair!(
        old_net_game_util_query,
        new_net_game_util_query,
        ssx3_ee::s14::f_003e72a0__generated,
        a_net_game_util_query
    );

    #[test]
    fn net_game_util_query_boundary() {
        run(
            old_net_game_util_query,
            new_net_game_util_query,
            0x003e_72a0,
            32,
            &|c, r, seed| {
                write32(c, CFG_RPC_REPLY, r.next_u32());
                write32(c, CFG_RPC_RET, r.next_u32());
                let ctx = r64(r);
                let name = match seed % 4 {
                    0 => 0,
                    1 => sx(NAME),
                    2 => (0x0000_0007u64 << 32) | NAME as u64,
                    _ => r64(r) | 1,
                };
                let a = (0x1234_5678u64 << 32) | seed as u64;
                let b = r64(r);
                set_args(c, &[ctx, name, a, b]);
            },
        );
    }

    // --- ProtoPingCreate (held). ---------------------------------------------------------------
    // Calls: NET_RPC_ALLOC, MEMSET, DirtyRpc_InitRequest, DirtyRpc_Call (stack args + reply into
    // object handle slot). No branches; alloc alignment and reply word vary.

    v0_pair!(
        old_proto_ping_create,
        new_proto_ping_create,
        ssx3_ee::s14::f_003e7340__generated,
        a_proto_ping_create
    );

    #[test]
    fn proto_ping_create_boundary() {
        run(
            old_proto_ping_create,
            new_proto_ping_create,
            0x003e_7340,
            32,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, ALLOC, 0x400);
                write32(c, CFG_ALLOC, ALLOC + 0x40 * (seed % 4));
                write32(c, CFG_RPC_REPLY, r.next_u32());
                write32(c, CFG_RPC_RET, r.next_u32());
            },
        );
    }

    // --- ProtoPingDestroy (held). --------------------------------------------------------------
    // Calls: DirtyRpc_InitRequest, DirtyRpc_Call, NET_RPC_FREE; whole 64-bit ping pointer
    // forwarded to the free.

    v0_pair!(
        old_proto_ping_destroy,
        new_proto_ping_destroy,
        ssx3_ee::s14::f_003e73e0__generated,
        a_proto_ping_destroy
    );

    #[test]
    fn proto_ping_destroy_boundary() {
        run(
            old_proto_ping_destroy,
            new_proto_ping_destroy,
            0x003e_73e0,
            32,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, PING, 0x40);
                write32(c, PING + PING_HANDLE, r.next_u32());
                write32(c, CFG_RPC_REPLY, r.next_u32());
                write32(c, CFG_RPC_RET, r.next_u32());
                let ping = if seed % 4 == 0 {
                    (0x0000_0005u64 << 32) | PING as u64
                } else {
                    sx(PING)
                };
                set_args(c, &[ping]);
            },
        );
    }

    // --- ProtoPingRequest (held). --------------------------------------------------------------
    // Calls: DirtyRpc_InitRequest, DirtyRpc_Call with a1/a2/a3 forwarded whole as a3/t0/t1 and
    // stack arg + reply word; whole reply read back.

    v0_pair!(
        old_proto_ping_request,
        new_proto_ping_request,
        ssx3_ee::s14::f_003e7450__generated,
        a_proto_ping_request
    );

    #[test]
    fn proto_ping_request_boundary() {
        run(
            old_proto_ping_request,
            new_proto_ping_request,
            0x003e_7450,
            32,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, PING, 0x40);
                write32(c, PING + PING_HANDLE, r.next_u32());
                write32(c, CFG_RPC_REPLY, r.next_u32());
                write32(c, CFG_RPC_RET, r.next_u32());
                let ping = if seed % 5 == 0 {
                    (0x0000_0002u64 << 32) | PING as u64
                } else {
                    sx(PING)
                };
                let a1 = r64(r);
                let a2 = r64(r);
                let a3 = r64(r);
                set_args(c, &[ping, a1, a2, a3]);
            },
        );
    }

    // --- ProtoPingResponse (installed). ---------------------------------------------------------
    // Branches: count <= 0 (0 / negative) with flagged 0/1 and quiet/stale/fresh tick; non-empty
    // count > 0 with out 0/nonzero, lenp 0/nonzero, cap take/keep (including negative signed
    // values), reply copy words, clear count/tick, send tail with pending false/true, invalidate
    // path, InitRequest + DirtyRpc_Call with stack args/t0..t3, and noncanonical full dst/out/lenp
    // lanes. The tail's `pending > 0` branch is unreachable in the old twin (count is cleared to 0
    // before the tail on every non-empty path and is <= 0 on the empty path).

    v0_pair!(
        old_proto_ping_response,
        new_proto_ping_response,
        ssx3_ee::s14::f_003e7500__generated,
        a_proto_ping_response
    );

    #[test]
    fn proto_ping_response_boundary() {
        run(
            old_proto_ping_response,
            new_proto_ping_response,
            0x003e_7500,
            84,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, PING, 0x40);
                fill(c, r, REPLYBUF, 0x40);
                fill(c, r, OUT, 0x80);
                fill(c, r, DST, 0x40);
                fill(c, r, LENP, 0x40);
                write32(c, CFG_RPC_REPLY, r.next_u32());
                write32(c, CFG_RPC_RET, r.next_u32());
                write32(c, PING + PING_BUFFER, REPLYBUF);
                write32(c, PING + PING_HANDLE, r.next_u32());
                let mut dst = sx(DST);
                let mut out = sx(OUT);
                let mut lenp = sx(LENP);
                let count: u32;
                let flag: u32;
                let mut tick = 0u32;
                let mut len_val = 0u32;
                let mut have_len = false;
                let mut ticks: [u32; 2] = [0, 0];
                match seed % 14 {
                    0 => {
                        // empty, quiet, send, pending false -> invalidate path.
                        count = 0;
                        flag = 0;
                        tick = 0;
                        ticks[0] = 0x1111_0000 + seed;
                    }
                    1 => {
                        // empty, flagged: skip tail.
                        count = 0;
                        flag = 1;
                    }
                    2 => {
                        // empty negative, stale re-arm, send with pending true (non-zero count).
                        count = 0xffff_fffb;
                        flag = 0;
                        tick = 10;
                        ticks[0] = 20;
                        ticks[1] = 30;
                    }
                    3 => {
                        // empty negative, flagged: skip tail.
                        count = 0xffff_fffb;
                        flag = 1;
                    }
                    4 => {
                        // empty negative, not quiet, fresh tick: skip send.
                        count = 0xffff_fffb;
                        flag = 0;
                        tick = 10;
                        ticks[0] = 12;
                    }
                    5 => {
                        // nonempty, out set, no lenp, flagged: header copy only.
                        count = 0x20;
                        flag = 1;
                        lenp = 0;
                    }
                    6 => {
                        // nonempty, out null, lenp set no cap, send invalidate path.
                        count = 0x20;
                        flag = 0;
                        tick = 0;
                        out = 0;
                        len_val = 4;
                        have_len = true;
                        ticks[0] = 0x2222_0000 + seed;
                    }
                    7 => {
                        // nonempty, cap true (0x10 < 0x40), flagged.
                        count = 0x20;
                        flag = 1;
                        len_val = 0x40;
                        have_len = true;
                    }
                    8 => {
                        // nonempty, diff 0 > lenp value, cap true writing 0, send invalidate.
                        count = 0x10;
                        flag = 0;
                        tick = 0;
                        len_val = 0x20;
                        have_len = true;
                        ticks[0] = 0x3333_0000 + seed;
                    }
                    9 => {
                        // nonempty, negative lenp, signed compare, cap true.
                        count = 0x8;
                        flag = 1;
                        len_val = 0xffff_ffff;
                        have_len = true;
                    }
                    10 => {
                        // nonempty, cap equality (0x30 < 0x30 false): keep.
                        count = 0x40;
                        flag = 1;
                        len_val = 0x30;
                        have_len = true;
                    }
                    11 => {
                        // nonempty, cap just true.
                        count = 0x40;
                        flag = 1;
                        len_val = 0x31;
                        have_len = true;
                    }
                    12 => {
                        // nonempty small count, signed negative compare, cap true.
                        count = 3;
                        flag = 1;
                        len_val = 0xffff_ffff;
                        have_len = true;
                    }
                    _ => {
                        // noncanonical high words in dst/out/lenp; full lanes preserved.
                        count = 0x20;
                        flag = 1;
                        len_val = 0x20;
                        have_len = true;
                        dst = (3u64 << 32) | DST as u64;
                        out = (2u64 << 32) | OUT as u64;
                        lenp = (4u64 << 32) | LENP as u64;
                    }
                }
                write32(c, PING + PING_COUNT, count);
                write32(c, PING + PING_FLAG, flag);
                write32(c, PING + PING_TICK, tick);
                if have_len {
                    write32(c, LENP, len_val);
                } else if seed % 14 != 5 {
                    lenp = 0;
                }
                write_script(c, SCRIPT_TICK, &ticks);
                write32(c, CFG_CNT_TICK, 0);
                set_args(c, &[sx(PING), dst, lenp, out]);
            },
        );
    }

    // --- LobbyApi_DebugPrintf. -----------------------------------------------------------------
    // Branches: debug callback 0 (no callback call) / nonzero (FAKE callback with the argument
    // from +0x544 and the buffer pointer); noncanonical fmt lane. The old body's `vsprintf` is
    // dropped from the comparison (the typed side formats natively; the formatter has its own
    // oracle in `ssx3_game_sys::printf`), and the text itself lands in the stack window.

    fn debug_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0041_86c8 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    v0_pair!(
        old_lobby_api_debug_printf,
        new_lobby_api_debug_printf,
        ssx3_ee::s14::f_003e76a8__generated,
        a_lobby_api_debug_printf
    );

    #[test]
    fn lobby_api_debug_printf_boundary() {
        fakes::boundary_mapped(
            old_lobby_api_debug_printf,
            new_lobby_api_debug_printf,
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003e_76a8, 0);
                c.pc = 0x003e_76a8;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                reset_all(c);
                fill(c, &mut r, API, 0x160);
                let debug_arg = r.next_u32();
                write32(c, API + LOBBY_API_DEBUG_ARG, debug_arg);
                write32(
                    c,
                    API + LOBBY_API_DEBUG_CB,
                    if seed % 2 == 0 { FAKE } else { 0 },
                );
                let fmt = if seed % 3 == 0 {
                    (0x0000_0009u64 << 32) | ROOM_COUNT_FORMAT as u64
                } else {
                    sx(ROOM_COUNT_FORMAT)
                };
                let a2 = r64(&mut r);
                let a3 = r64(&mut r);
                let t0 = r64(&mut r);
                let t1 = r64(&mut r);
                let t2 = r64(&mut r);
                let t3 = r64(&mut r);
                set_args(c, &[sx(API), fmt, a2, a3, t0, t1, t2, t3]);
            },
            debug_map,
            &[],
        );
    }

    // --- LobbyApi_AddRequest (installed). ------------------------------------------------------
    // Branches: allocation failure (0), head null, head tag is 'ping', walk to tail with 1/2
    // non-ping nodes, walk stops before a 'ping' node; id wrap at 0x7fffffff/0xffffffff.

    v0_pair!(
        old_lobby_api_add_request,
        new_lobby_api_add_request,
        ssx3_ee::s14::f_003e7718__generated,
        a_lobby_api_add_request
    );

    #[test]
    fn lobby_api_add_request_boundary() {
        run(
            old_lobby_api_add_request,
            new_lobby_api_add_request,
            0x003e_7718,
            42,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, API, 0x160);
                fill(c, r, NODES, 0x200);
                fill(c, r, ALLOC, 0x80);
                let n0 = NODES;
                let n1 = NODES + 0x80;
                let n2 = NODES + 0x100;
                let ping = TAG_PING;
                let other = 0x4142_4344u32;
                let ids = [0u32, 5, 0x7fff_fffe, 0x7fff_ffff, 0xffff_ffff];
                write32(c, API + LOBBY_API_REQ_ID, ids[(seed as usize) % 5]);
                match seed % 6 {
                    0 => write32(c, API + LOBBY_API_REQUESTS, 0),
                    1 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, n0);
                    }
                    2 => {
                        write32(c, n0 + LOBBY_REQ_TAG, other);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, n0);
                    }
                    3 => {
                        write32(c, n0 + LOBBY_REQ_TAG, other);
                        write32(c, n0 + LOBBY_REQ_NEXT, n1);
                        write32(c, n1 + LOBBY_REQ_TAG, ping);
                        write32(c, n1 + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, n0);
                    }
                    4 => {
                        write32(c, n0 + LOBBY_REQ_TAG, other);
                        write32(c, n0 + LOBBY_REQ_NEXT, n1);
                        write32(c, n1 + LOBBY_REQ_TAG, other);
                        write32(c, n1 + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, n0);
                    }
                    _ => {
                        write32(c, n0 + LOBBY_REQ_TAG, other);
                        write32(c, n0 + LOBBY_REQ_NEXT, n1);
                        write32(c, n1 + LOBBY_REQ_TAG, other);
                        write32(c, n1 + LOBBY_REQ_NEXT, n2);
                        write32(c, n2 + LOBBY_REQ_TAG, ping);
                        write32(c, n2 + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, n0);
                    }
                }
                write32(
                    c,
                    CFG_ALLOC,
                    if seed % 7 == 0 {
                        0
                    } else {
                        ALLOC + 0x40 * (seed % 4)
                    },
                );
                let tag = 0x4451_5545u32;
                let a2 = r.next_u32();
                let a3 = r.next_u32();
                set_args(c, &[sx(API), sx(tag), sx(a2), sx(a3)]);
            },
        );
    }

    // --- LobbyApi_PopRequest (installed). ------------------------------------------------------
    // Branches: queue empty (returns 0), head tag matches, wildcard 'DQUE', mismatch (returns 1),
    // aligned and unaligned copy paths, non-empty-after-free return, and noncanonical 64-bit tag
    // mismatch / noncanonical out pointer forwarded whole to memset.

    v0_pair!(
        old_lobby_api_pop_request,
        new_lobby_api_pop_request,
        ssx3_ee::s14::f_003e77f0__generated,
        a_lobby_api_pop_request
    );

    #[test]
    fn lobby_api_pop_request_boundary() {
        run(
            old_lobby_api_pop_request,
            new_lobby_api_pop_request,
            0x003e_77f0,
            64,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, API, 0x160);
                fill(c, r, OUT, 0x80);
                fill(c, r, NODES, 0x800);
                let aligned = NODES;
                let unaligned = NODES + 0x104;
                let next_node = NODES + 0x200;
                let tag_a = 0x4142_4344u32;
                let tag_other = 0x4243_4445u32;
                let mut tag = tag_a as u64;
                let mut out = sx(OUT);
                match seed % 8 {
                    0 => write32(c, API + LOBBY_API_REQUESTS, 0),
                    1 => {
                        write32(c, aligned + LOBBY_REQ_TAG, tag_a);
                        write32(c, aligned + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, aligned);
                    }
                    2 => {
                        write32(c, aligned + LOBBY_REQ_TAG, tag_other);
                        write32(c, aligned + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, aligned);
                        tag = TAG_DQUE;
                    }
                    3 => {
                        write32(c, aligned + LOBBY_REQ_TAG, tag_other);
                        write32(c, aligned + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, aligned);
                        tag = tag_a as u64;
                    }
                    4 => {
                        write32(c, unaligned + LOBBY_REQ_TAG, tag_a);
                        write32(c, unaligned + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, unaligned);
                    }
                    5 => {
                        write32(c, aligned + LOBBY_REQ_TAG, tag_a);
                        write32(c, aligned + LOBBY_REQ_NEXT, next_node);
                        write32(c, API + LOBBY_API_REQUESTS, aligned);
                    }
                    6 => {
                        write32(c, unaligned + LOBBY_REQ_TAG, TAG_DQUE as u32);
                        write32(c, unaligned + LOBBY_REQ_NEXT, next_node + 4);
                        write32(c, API + LOBBY_API_REQUESTS, unaligned);
                        tag = TAG_DQUE;
                        out = (5u64 << 32) | OUT as u64;
                    }
                    _ => {
                        write32(c, aligned + LOBBY_REQ_TAG, TAG_DQUE as u32);
                        write32(c, aligned + LOBBY_REQ_NEXT, 0);
                        write32(c, API + LOBBY_API_REQUESTS, aligned);
                        tag = (3u64 << 32) | TAG_DQUE;
                    }
                }
                set_args(c, &[sx(API), out, tag]);
            },
        );
    }

    // --- LobbyApi_PopPingRequest (installed). --------------------------------------------------
    // Branches: queue empty, non-ping head advance, ping addr match with strcmp equal/unequal,
    // addr mismatch with addr != -1 advance vs addr == -1 deadline path, deadline expired/not
    // expired (signed 64-bit compare), aligned/unaligned copy, chain advance then pop, full
    // 64-bit addr/now/name lanes.

    v0_pair!(
        old_lobby_api_pop_ping_request,
        new_lobby_api_pop_ping_request,
        ssx3_ee::s14::f_003e7918__generated,
        a_lobby_api_pop_ping_request
    );

    #[test]
    fn lobby_api_pop_ping_request_boundary() {
        run(
            old_lobby_api_pop_ping_request,
            new_lobby_api_pop_ping_request,
            0x003e_7918,
            70,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, API, 0x160);
                fill(c, r, OUT, 0x80);
                fill(c, r, NODES, 0x800);
                write_script(c, SCRIPT_STRCMP, &[1, 1, 1, 1, 1, 1, 1, 1]);
                write32(c, API + LOBBY_API_PING_COUNT, 5 + (seed % 3));
                let n0 = NODES;
                let n1 = NODES + 0x80;
                let unaligned = NODES + 0x184;
                let unaligned2 = NODES + 0x284;
                let ping = TAG_PING;
                let other = 0x4142_4344u32;
                let neg1 = 0xffff_ffff_ffff_ffffu64;
                let mut addr = 0x100u64;
                let mut now = 0x10u64;
                let mut out = sx(OUT);
                fill(c, r, NAME, 0x10);
                let name = if seed % 3 == 0 {
                    (7u64 << 32) | NAME as u64
                } else {
                    sx(NAME)
                };
                let head: u32;
                match seed % 14 {
                    0 => {
                        head = 0;
                    }
                    1 => {
                        write32(c, n0 + LOBBY_REQ_TAG, other);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                    }
                    2 => {
                        write32(c, n0 + LOBBY_REQ_TAG, other);
                        write32(c, n0 + LOBBY_REQ_NEXT, n1);
                        write32(c, n1 + LOBBY_REQ_TAG, ping);
                        write32(c, n1 + LOBBY_PINGREQ_ADDR, 0x100);
                        write32(c, n1 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = 0x100;
                        write_script(c, SCRIPT_STRCMP, &[0]);
                    }
                    3 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0x100);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = 0x100;
                        out = (6u64 << 32) | OUT as u64;
                        write_script(c, SCRIPT_STRCMP, &[0]);
                    }
                    4 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0x100);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = 0x100;
                        write_script(c, SCRIPT_STRCMP, &[1]);
                    }
                    5 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0xffff_ffff);
                        write32(c, n0 + LOBBY_PINGREQ_DEADLINE, 0x20);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = neg1;
                        now = 0x10;
                        write_script(c, SCRIPT_STRCMP, &[1]);
                    }
                    6 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0xffff_ffff);
                        write32(c, n0 + LOBBY_PINGREQ_DEADLINE, 0xffff_ffe0);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = neg1;
                        now = 0x10;
                        write_script(c, SCRIPT_STRCMP, &[1]);
                    }
                    7 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0x100);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = (2u64 << 32) | 0x100;
                    }
                    8 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0x200);
                        write32(c, n0 + LOBBY_PINGREQ_DEADLINE, 0x20);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = neg1;
                        now = 0x10;
                    }
                    9 => {
                        write32(c, unaligned + LOBBY_REQ_TAG, ping);
                        write32(c, unaligned + LOBBY_PINGREQ_ADDR, 0x200);
                        write32(c, unaligned + LOBBY_PINGREQ_DEADLINE, 0xffff_ffe0);
                        write32(c, unaligned + LOBBY_REQ_NEXT, 0);
                        head = unaligned;
                        addr = neg1;
                        now = 0x10;
                    }
                    10 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0x9000_0000);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = 0xffff_ffff_9000_0000;
                        write_script(c, SCRIPT_STRCMP, &[0]);
                    }
                    11 => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0x100);
                        write32(c, n0 + LOBBY_REQ_NEXT, n1);
                        write32(c, n1 + LOBBY_REQ_TAG, ping);
                        write32(c, n1 + LOBBY_PINGREQ_ADDR, 0x100);
                        write32(c, n1 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = 0x100;
                        write_script(c, SCRIPT_STRCMP, &[1, 0]);
                    }
                    12 => {
                        write32(c, unaligned2 + LOBBY_REQ_TAG, ping);
                        write32(c, unaligned2 + LOBBY_PINGREQ_ADDR, 0x300);
                        write32(c, unaligned2 + LOBBY_PINGREQ_DEADLINE, 0x20);
                        write32(c, unaligned2 + LOBBY_REQ_NEXT, n1);
                        write32(c, n1 + LOBBY_REQ_TAG, ping);
                        write32(c, n1 + LOBBY_PINGREQ_ADDR, 0x300);
                        write32(c, n1 + LOBBY_PINGREQ_DEADLINE, 0xffff_ffe0);
                        write32(c, n1 + LOBBY_REQ_NEXT, 0);
                        head = unaligned2;
                        addr = neg1;
                        now = 0x10;
                    }
                    _ => {
                        write32(c, n0 + LOBBY_REQ_TAG, ping);
                        write32(c, n0 + LOBBY_PINGREQ_ADDR, 0x400);
                        write32(c, n0 + LOBBY_PINGREQ_DEADLINE, 0x7fff_ffff);
                        write32(c, n0 + LOBBY_REQ_NEXT, 0);
                        head = n0;
                        addr = neg1;
                        now = neg1;
                    }
                }
                write32(c, API + LOBBY_API_REQUESTS, head);
                set_args(c, &[sx(API), out, name, addr, now]);
            },
        );
    }

    // --- LobbyApi_FlushRequests (installed). ---------------------------------------------------
    // Branches: PopRequest returning 0 immediately, then 1..3 times before 0; discarded stack
    // out buffer at the old frame address; args forwarded to PopRequest.

    v0_pair!(
        old_lobby_api_flush_requests,
        new_lobby_api_flush_requests,
        ssx3_ee::s14::f_003e7ac0__generated,
        a_lobby_api_flush_requests
    );

    #[test]
    fn lobby_api_flush_requests_boundary() {
        run(
            old_lobby_api_flush_requests,
            new_lobby_api_flush_requests,
            0x003e_7ac0,
            32,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, API, 0x40);
                let ones = seed % 4;
                let mut script = [0u32; 8];
                for i in 0..ones as usize {
                    script[i] = 1;
                }
                write_script(c, SCRIPT_POP, &script);
                write32(c, CFG_CNT_POP, 0);
                set_args(c, &[sx(API)]);
            },
        );
    }

    // --- LobbyApi_UpdateRoomCount (installed). -------------------------------------------------
    // Branches: table0 null (no calls), hash miss, list-data null, same count (including signed
    // lw -1 vs full -1), different count (including noncanonical high word with equal low word,
    // and unsigned 0xffffffff vs signed lw -1), sprintf + list update; full 64-bit room/count
    // lanes journaled.

    v0_pair!(
        old_lobby_api_update_room_count,
        new_lobby_api_update_room_count,
        ssx3_ee::s14::f_003e7b00__generated,
        a_lobby_api_update_room_count
    );

    #[test]
    fn lobby_api_update_room_count_boundary() {
        run(
            old_lobby_api_update_room_count,
            new_lobby_api_update_room_count,
            0x003e_7b00,
            49,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, API, 0x160);
                fill(c, r, ENTRY, 0x100);
                let room = r64(r);
                let key = 0x2222_2222u32;
                let mut count = r64(r);
                let mut table0 = 1u32;
                let mut hash_ans = key;
                let mut list_ans = ENTRY;
                let mut old_count = 9u32;
                match seed % 7 {
                    0 => {
                        table0 = 0;
                    }
                    1 => {
                        hash_ans = 0;
                    }
                    2 => {
                        list_ans = 0;
                    }
                    3 => {
                        old_count = 7;
                        count = 7;
                    }
                    4 => {
                        old_count = 9;
                        count = (0xdead_beefu64 << 32) | 9u64;
                    }
                    5 => {
                        old_count = 0xffff_ffff;
                        count = 0xffff_ffffu64;
                    }
                    _ => {
                        old_count = 0xffff_ffff;
                        count = 0xffff_ffff_ffff_ffffu64;
                    }
                }
                write32(c, API + LOBBY_API_TABLES, table0);
                write32(c, API + LOBBY_API_TABLES2, 0x3333_3333);
                write32(c, ENTRY + 0x10, old_count);
                write32(c, CFG_HASHFIND, hash_ans);
                write32(c, CFG_LISTGET, list_ans);
                set_args(c, &[sx(API), room, count]);
            },
        );
    }

    // --- LobbyApi_SortLists (installed). -------------------------------------------------------
    // Branches: each of 8 slots with hash null, notify null, sort clean (0/negative),
    // sort changed (positive) invoking the notify callback with the {2, slot, 0, list} event;
    // callback target FAKE (miss) records args; slot args 0 and nonzero.

    v0_pair!(
        old_lobby_api_sort_lists,
        new_lobby_api_sort_lists,
        ssx3_ee::s14::f_003e7ba0__generated,
        a_lobby_api_sort_lists
    );

    #[test]
    fn lobby_api_sort_lists_boundary() {
        run(
            old_lobby_api_sort_lists,
            new_lobby_api_sort_lists,
            0x003e_7ba0,
            64,
            &|c, r, seed| {
                reset_all(c);
                fill(c, r, API, 0x160);
                let script: [u32; 8] = match seed % 4 {
                    0 => [0xffff_ffff; 8],
                    1 => [0, 0, 0, 0, 0, 0, 0, 0],
                    2 => [1, 0xffff_ffff, 2, 0, 1, 0xffff_fffe, 5, 0],
                    _ => [0x8000_0000, 1, 0, 0xffff_ffff, 1, 1, 0, 0],
                };
                write_script(c, SCRIPT_SORT, &script);
                write32(c, CFG_CNT_SORT, 0);
                for i in 0..8u32 {
                    let base = API
                        .wrapping_add(LOBBY_API_TABLES)
                        .wrapping_add(LOBBY_SLOT_SIZE * i);
                    let hash = if (seed + i) % 4 == 0 {
                        0
                    } else {
                        0x1111_0000u32.wrapping_add(i)
                    };
                    let notify = if (seed + i) % 4 == 1 { 0 } else { FAKE };
                    let list = NODES.wrapping_add(0x40 * i);
                    let arg = if (seed / 2 + i) % 3 == 0 {
                        0
                    } else {
                        r.next_u32()
                    };
                    write32(c, base + LOBBY_SLOT_HASH, hash);
                    write32(c, base + LOBBY_SLOT_LIST, list);
                    write32(c, base + LOBBY_SLOT_NOTIFY, notify);
                    write32(c, base + LOBBY_SLOT_ARG, arg);
                }
                set_args(c, &[sx(API)]);
            },
        );
    }
}
