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
//! Guest memory is lent (`scratch::lend`) only to the call that reads it: the two stack words of
//! `DirtyRpc_Call` in `ProtoPingResponse`, the event record of `LobbyApi_SortLists` (filled by
//! typed code for one callback) and the discarded out record of `LobbyApi_FlushRequests` (lent to
//! each `LobbyApi_PopRequest` call and never read back or passed on). `ProtoPingResponse` keeps
//! its reply's first header word in Rust and re-reads the ping's reply pointer between the header
//! words, preserving aliasing.
//!
//! - `NetGameUtilQuery` (0x003e72a0): a `gmut`/`quer` request to the game finder; the request
//!   lends its record and answer word.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register saves
//! (apart from the lent memory above), event delivery timing (native code
//! charges no cycles; structured loop checks remain at the old heads), stale argument registers
//! left for callees that ignore them, and the dead `v0` leftovers of void functions apart from
//! the live values matched below. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::buddyapi::debug_print;
use crate::buddyapi_4::Request;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::tags::write_text;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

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
/// The size of a reply's header.
const PING_HEAD: i64 = 0x10;

/// Four-char codes and constants.
const TAG_PING: u32 = 0x7069_6e67;
const PING_MODULE: &[u8; 4] = b"ping";
const TAG_RESP: u32 = 0x7265_7370;
const TAG_DQUE: u64 = 0x4451_5545;
const PING_RESPONSE_RECORD: u32 = 0x0051_eee8;
const PING_RESPONSE_CALLBACK: u32 = 0x003e_74e8;
const PING_RESPONSE_SIZE: u32 = 0x800;
const DEFAULT_QUERY_NAME: u32 = 0x004a_4868;
/// A room's count of players, and its text.
const ROOM_COUNT: u32 = 0x10;
const ROOM_COUNT_TEXT: u32 = 0x14;
const REQ_ID_MASK: u64 = 0x7fff_ffff;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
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

/// `long NetGameUtilQuery(long ctx, const char* name, long a, long b)` (0x3e72a0): ask the game
/// finder about `name` (no name is the empty one), passing `a` and `b` along; returns the answer.
pub fn net_game_util_query(c: &mut Cpu, ctx: u64, name: u64, a: u64, b: u64) -> R<u64> {
    const MODULE: &[u8; 4] = b"gmut";
    const TEXT: u64 = u64::MAX;
    let name = if name != 0 {
        name
    } else {
        sx(DEFAULT_QUERY_NAME)
    };
    let args = [5, ctx, 0, name, TEXT, a, b];
    Request::new(c, MODULE, b"quer").ask(c, args)
}

// --- ProtoPingCreate, ProtoPingDestroy, ProtoPingRequest. --------------------------------------

/// `ProtoPing* ProtoPingCreate(void)` (0x3e7340): a pinger, whose handle the ping module writes
/// into the block.
pub fn proto_ping_create(c: &mut Cpu) -> R<u64> {
    const PING_SIZE: u64 = 0x854;
    /// The replies' buffer behind the pinger starts on a cache line.
    const PING_REPLIES: u32 = 0x14;
    let ping = call_wide(c, NET_RPC_ALLOC, [PING_SIZE])?;
    call_wide(c, MEMSET, [ping, 0, PING_SIZE])?;
    let at = ping as u32;
    let replies = at.wrapping_add(PING_REPLIES + 0x3f) & !0x3f;
    c.sw(at.wrapping_add(PING_BUFFER), sx(replies));
    let handle = at.wrapping_add(PING_HANDLE);
    Request::new(c, PING_MODULE, b"crea").send(c, handle, [1, 0, 0, 0, 0, 0, 0])?;
    Ok(ping)
}

/// `void ProtoPingDestroy(ProtoPing* ping)` (0x3e73e0). What the release leaves in `v0` stays.
pub fn proto_ping_destroy(c: &mut Cpu, ping: u64) -> R<u64> {
    let handle = c.lw((ping as u32).wrapping_add(PING_HANDLE));
    Request::new(c, PING_MODULE, b"dest").send(c, 0, [0, handle, 0, 0, 0, 0, 0])?;
    call_wide(c, NET_RPC_FREE, [ping])
}

/// `int ProtoPingRequest(ProtoPing* ping, int address, const void* data, int size)` (0x3e7450):
/// ping `address` with this data; returns the sequence number that the reply will have.
pub fn proto_ping_request(c: &mut Cpu, ping: u32, address: u64, data: u64, size: u64) -> R<u64> {
    let handle = c.lw(ping.wrapping_add(PING_HANDLE));
    let args = [1, handle, address, data, size, 0, 0];
    Request::new(c, PING_MODULE, b"requ").ask(c, args)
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
/// RPC into the ping's reply buffer and return the header word (0 when nothing was queued, or a
/// reply shorter than its header).
pub fn proto_ping_response(c: &mut Cpu, ping: u32, dst: u64, lenp: u64, out: u64) -> R<u64> {
    Ok(take_ping_reply(c, ping, &mut GuestReply { dst, lenp, out })?.0)
}

/// [`proto_ping_response`] with the reply as values (payload capped at `cap` bytes): the result
/// word (the header's first word, 0 when nothing was queued) and the reply, if one was taken.
pub fn proto_ping_reply(c: &mut Cpu, ping: u32, cap: i64) -> R<(u64, Option<PingReply>)> {
    let mut reply = PingReply {
        header: [0; 4],
        payload: Vec::new(),
        cap,
    };
    let (word, took) = take_ping_reply(c, ping, &mut reply)?;
    Ok((word, took.then_some(reply)))
}

/// Take the queued reply (if it holds at least the header) into `to`, then the re-arm tail: the
/// result word and whether a reply was taken.
fn take_ping_reply(c: &mut Cpu, ping: u32, to: &mut dyn ReplyTaker) -> R<(u64, bool)> {
    let mut took = false;
    // The header's first word, the result; 0 when no reply is taken.
    let mut word = 0;
    let count = c.lw(ping.wrapping_add(PING_COUNT)) as i64;
    // The original copied the text of a shorter reply with a negative length.
    if count >= PING_HEAD {
        let reply = c.lw(ping.wrapping_add(PING_BUFFER)) as u32;
        let header = sx(load_word_unaligned(c, reply));
        word = header;
        took = true;
        if to.wants_header() {
            to.header_word(c, 0, header as u32);
            for index in 1..4u32 {
                let reply = c.lw(ping.wrapping_add(PING_BUFFER)) as u32;
                let w = load_word_unaligned(c, reply.wrapping_add(4 * index));
                to.header_word(c, index, w);
            }
        }
        to.payload(c, ping)?;
    }
    if count > 0 {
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
                // The two stack words of `DirtyRpc_Call`.
                lend(c, 0x10, |c, sp| {
                    c.sw(sp, callback);
                    c.sw(sp.wrapping_add(8), sx(ping));
                    call_full(
                        c,
                        DIRTY_RPC_CALL,
                        [req, 1, a2, 0, 0, 0, t2, PING_RESPONSE_SIZE as u64],
                    )
                })?;
            }
        }
    }
    Ok((word, took))
}

// --- LobbyApi_DebugPrintf (0x003e76a8). --------------------------------------------------------

/// `void LobbyApi_DebugPrintf(LobbyApi* api, const char* format, ...)` (0x3e76a8): as
/// [`debug_print`], with the arguments in `a2`..`t3` and at `stack`.
pub fn lobby_api_debug_printf(
    c: &mut Cpu,
    api: u32,
    format: u32,
    regs: [u64; 6],
    stack: u32,
) -> R<u64> {
    let hook = [LOBBY_API_DEBUG_CB, LOBBY_API_DEBUG_ARG].map(|field| api.wrapping_add(field));
    debug_print(c, hook, format, &regs, stack)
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
    let out = out_full as u32;
    call_full(
        c,
        MEMSET,
        [out_full, 0, LOBBY_REQ_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    let head = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
    if head == 0 {
        let v0 = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
        return Ok((0u64 < v0) as u64);
    }
    let head_tag = c.lw((head as u32).wrapping_add(LOBBY_REQ_TAG));
    if head_tag != tag && tag != TAG_DQUE {
        let v0 = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
        return Ok((0u64 < v0) as u64);
    }
    let node = head as u32;
    let next = c.lw(node.wrapping_add(LOBBY_REQ_NEXT));
    let aligned = ((node | out) & 7) == 0;
    c.sw(api.wrapping_add(LOBBY_API_REQUESTS), next);
    if aligned {
        for block in 0..2u32 {
            let s = node.wrapping_add(0x20 * block);
            let d = out.wrapping_add(0x20 * block);
            let w = [
                c.ld(s),
                c.ld(s.wrapping_add(8)),
                c.ld(s.wrapping_add(0x10)),
                c.ld(s.wrapping_add(0x18)),
            ];
            c.sd(d, w[0]);
            c.sd(d.wrapping_add(8), w[1]);
            c.sd(d.wrapping_add(0x10), w[2]);
            c.sd(d.wrapping_add(0x18), w[3]);
            if block == 0 && event_due(c) {
                deliver_event_here(c, 0x003e_78bc);
            }
        }
    } else {
        for block in 0..2u32 {
            let s = node.wrapping_add(0x20 * block);
            let d = out.wrapping_add(0x20 * block);
            let w = [
                load_qword_unaligned(c, s),
                load_qword_unaligned(c, s.wrapping_add(8)),
                load_qword_unaligned(c, s.wrapping_add(0x10)),
                load_qword_unaligned(c, s.wrapping_add(0x18)),
            ];
            store_qword_unaligned(c, d, w[0]);
            store_qword_unaligned(c, d.wrapping_add(8), w[1]);
            store_qword_unaligned(c, d.wrapping_add(0x10), w[2]);
            store_qword_unaligned(c, d.wrapping_add(0x18), w[3]);
            if block == 0 && event_due(c) {
                deliver_event_here(c, 0x003e_7864);
            }
        }
    }
    let tail = c.lw(node.wrapping_add(LOBBY_REQ_NEXT));
    c.sw(out.wrapping_add(0x40), tail);
    call_full(c, LOBBY_MEM_FREE, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
    let v0 = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
    Ok((0u64 < v0) as u64)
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
    let head = c.lw(api.wrapping_add(LOBBY_API_REQUESTS));
    if head == 0 {
        return Ok(0);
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
        let aligned = ((node | out) & 7) == 0;
        c.sw(link, next);
        if aligned {
            for block in 0..2u32 {
                let s = node.wrapping_add(0x20 * block);
                let d = out.wrapping_add(0x20 * block);
                let w = [
                    c.ld(s),
                    c.ld(s.wrapping_add(8)),
                    c.ld(s.wrapping_add(0x10)),
                    c.ld(s.wrapping_add(0x18)),
                ];
                c.sd(d, w[0]);
                c.sd(d.wrapping_add(8), w[1]);
                c.sd(d.wrapping_add(0x10), w[2]);
                c.sd(d.wrapping_add(0x18), w[3]);
                if block == 0 && event_due(c) {
                    deliver_event_here(c, 0x003e_7a28);
                }
            }
        } else {
            for block in 0..2u32 {
                let s = node.wrapping_add(0x20 * block);
                let d = out.wrapping_add(0x20 * block);
                let w = [
                    load_qword_unaligned(c, s),
                    load_qword_unaligned(c, s.wrapping_add(8)),
                    load_qword_unaligned(c, s.wrapping_add(0x10)),
                    load_qword_unaligned(c, s.wrapping_add(0x18)),
                ];
                store_qword_unaligned(c, d, w[0]);
                store_qword_unaligned(c, d.wrapping_add(8), w[1]);
                store_qword_unaligned(c, d.wrapping_add(0x10), w[2]);
                store_qword_unaligned(c, d.wrapping_add(0x18), w[3]);
                if block == 0 && event_due(c) {
                    deliver_event_here(c, 0x003e_79d0);
                }
            }
        }
        let tail = c.lw(node.wrapping_add(LOBBY_REQ_NEXT));
        c.sw(out.wrapping_add(0x40), tail);
        call_full(c, LOBBY_MEM_FREE, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
        let count = c.lw(api.wrapping_add(LOBBY_API_PING_COUNT));
        let count_next = sx((count as u32).wrapping_sub(1));
        c.sw(api.wrapping_add(LOBBY_API_PING_COUNT), count_next);
        return Ok(1);
    }
    Ok(0)
}

// --- LobbyApi_FlushRequests (0x003e7ac0). ------------------------------------------------------

/// `void LobbyApi_FlushRequests(api)` (0x3e7ac0): pop and free requests with the `'DQUE'`
/// wildcard until the queue at `api+0x53c` is empty. The `out` record passed to
/// `LobbyApi_PopRequest` is a discarded buffer, lent to it for the loop.
pub fn lobby_api_flush_requests(c: &mut Cpu, api: u32) -> R<()> {
    /// What `LobbyApi_PopRequest` fills: one request record.
    const RECORD: u32 = 0x44;
    lend(c, RECORD, |c, out| {
        loop {
            call_full(
                c,
                LOBBY_API_POP_REQUEST,
                [sx(api), sx(out), TAG_DQUE, 0, 0, 0, 0, 0],
            )?;
            if c.g[V0][0] != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x003e_7ad8);
                }
                continue;
            }
            return Ok(());
        }
    })
}

// --- LobbyApi_UpdateRoomCount (0x003e7b00). ----------------------------------------------------

/// `void LobbyApi_UpdateRoomCount(api, room, count)` (0x3e7b00): look `room` up in slot 0's
/// hash; when its entry's count (`+0x10`) differs from `count`, store `count` with its text and
/// update the entry in slot 0's list.
pub fn lobby_api_update_room_count(c: &mut Cpu, api: u32, room: u64, count: u64) -> R<()> {
    let table = c.lw(api.wrapping_add(LOBBY_API_TABLES));
    if table == 0 {
        return Ok(());
    }
    let key = call_wide(c, LOBBY_HASH_FIND_INT, [table, room])?;
    if key == 0 {
        return Ok(());
    }
    let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
    let data = call_wide(c, LOBBY_LIST_GET_DATA, [list, key])?;
    if data == 0 {
        return Ok(());
    }
    let old = c.lw((data as u32).wrapping_add(ROOM_COUNT));
    c.g[V0][0] = old;
    if count != old {
        set_room_count(c, data as u32, count as u32 as i32);
        let list = c.lw(api.wrapping_add(LOBBY_API_TABLES2));
        call_wide(c, LOBBY_LIST_UPDATE, [list, key, data])?;
    }
    Ok(())
}

/// Set how many players are in a room. The text next to the count has 4 bytes, for which the
/// original printed any number, so it stops at 999 and at -99.
pub(crate) fn set_room_count(c: &mut Cpu, room: u32, count: i32) {
    c.sw(room.wrapping_add(ROOM_COUNT), sx(count as u32));
    let text = count.clamp(-99, 999).to_string();
    write_text(c, room.wrapping_add(ROOM_COUNT_TEXT), text.as_bytes());
}

/// Write how long a ping took, as the player sees it. The room's or the user's address follows the
/// 8 bytes of the text; the original ran over it for a time that does not fit.
pub(crate) fn set_ping_text(c: &mut Cpu, at: u32, text: &[u8]) {
    const SIZE: usize = 8;
    write_text(c, at, &text[..text.len().min(SIZE - 1)]);
}

// --- LobbyApi_SortLists (0x003e7ba0). ----------------------------------------------------------

/// `void LobbyApi_SortLists(api)` (0x3e7ba0): for each of the 8 list slots at `api+0x310` that
/// has a hash and a notify callback (`+8`), sort its list; when the sort reports a change, call
/// the callback with `api`, a `{2, slot, 0, list}` event record and the slot's argument (`+0xc`).
pub fn lobby_api_sort_lists(c: &mut Cpu, api: u32) -> R<()> {
    /// The event record `{2, slot, 0, list}` that the callback gets.
    const EVENT: u32 = 0x10;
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
                    lend(c, EVENT, |c, event| {
                        c.sw(event.wrapping_add(0xc), list_arg);
                        c.sw(event, 2);
                        c.sw(event.wrapping_add(4), sx(slot));
                        c.sw(event.wrapping_add(8), 0);
                        call_full(
                            c,
                            notify_fn as u32,
                            [sx(api), sx(event), slot_arg, 0, 0, 0, 0, 0],
                        )
                    })?;
                }
            }
        }
        if slot + 1 < 8 && event_due(c) {
            deliver_event_here(c, 0x003e_7bc8);
        }
    }
    set_ret(c, 0);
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

fn a_proto_ping_response(c: &mut Cpu) {
    adapt(c, e_proto_ping_response)
}

fn e_proto_ping_response(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(proto_ping_response(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_api_add_request(c: &mut Cpu) {
    adapt(c, e_lobby_api_add_request)
}

fn e_lobby_api_add_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_api_add_request(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_lobby_api_pop_request(c: &mut Cpu) {
    adapt(c, e_lobby_api_pop_request)
}

fn e_lobby_api_pop_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_api_pop_request(c, a.w(0), a.d(1), a.d(2))?))
}

fn a_lobby_api_pop_ping_request(c: &mut Cpu) {
    adapt(c, e_lobby_api_pop_ping_request)
}

fn e_lobby_api_pop_ping_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_api_pop_ping_request(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_lobby_api_flush_requests(c: &mut Cpu) {
    adapt(c, e_lobby_api_flush_requests)
}

fn e_lobby_api_flush_requests(c: &mut Cpu, a: &Args) -> Done {
    lobby_api_flush_requests(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_lobby_api_update_room_count(c: &mut Cpu) {
    adapt(c, e_lobby_api_update_room_count)
}

fn e_lobby_api_update_room_count(c: &mut Cpu, a: &Args) -> Done {
    lobby_api_update_room_count(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_lobby_api_sort_lists(c: &mut Cpu) {
    adapt(c, e_lobby_api_sort_lists)
}

fn e_lobby_api_sort_lists(c: &mut Cpu, a: &Args) -> Done {
    lobby_api_sort_lists(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_net_game_util_query(c: &mut Cpu) {
    adapt(c, e_net_game_util_query)
}

fn e_net_game_util_query(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_game_util_query(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_proto_ping_create(c: &mut Cpu) {
    adapt(c, e_proto_ping_create)
}

fn e_proto_ping_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(proto_ping_create(c)?))
}

fn a_proto_ping_destroy(c: &mut Cpu) {
    adapt(c, e_proto_ping_destroy)
}

fn e_proto_ping_destroy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(proto_ping_destroy(c, a.d(0))?))
}

fn a_proto_ping_request(c: &mut Cpu) {
    adapt(c, e_proto_ping_request)
}

fn e_proto_ping_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(proto_ping_request(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_api_debug_printf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let regs = std::array::from_fn(|i| arg64(c, 2 + i));
    let stack = c.g[SP][0] as u32;
    let r = lobby_api_debug_printf(c, arg(c, 0), arg(c, 1), regs, stack);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// ProtoPingCreate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_proto_ping_create(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e7340;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_proto_ping_create)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = proto_ping_create(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ProtoPingDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_proto_ping_destroy(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e73e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_proto_ping_destroy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = proto_ping_destroy(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ProtoPingRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_proto_ping_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e7450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_proto_ping_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = proto_ping_request(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_72a0, a_net_game_util_query, "NetGameUtilQuery"),
    (0x003e_7340, a_proto_ping_create, "ProtoPingCreate"),
    (0x003e_73e0, a_proto_ping_destroy, "ProtoPingDestroy"),
    (0x003e_7450, a_proto_ping_request, "ProtoPingRequest"),
    (
        0x003e_76a8,
        a_lobby_api_debug_printf,
        "LobbyApi_DebugPrintf",
    ),
    (0x003e_7500, a_proto_ping_response, "ProtoPingResponse"),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::vectors::value_or_stack;
    use crate::difftest::{DATA, Rng, SP as STACK, fill};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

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
    const J_INVDC: u32 = JOURNAL + 0x200;
    const J_STRCMP: u32 = JOURNAL + 0x280;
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
                    return fall_back($c);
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
        // The two sides lend the discarded record at different places on the stack.
        let out = value_or_stack(c.g[A1][0], &(STACK - 0x4000..STACK));
        journal(c, J_POPREQ, &[c.g[A0][0], out, c.g[A2][0]]);
        let v = next_script(c, CFG_CNT_POP, SCRIPT_POP, 0);
        c.g[V0][0] = sx(v);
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

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_one {
                ($module:ident, $addr:ident, $fake:ident) => {
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$module::$addr)),
                        $fake,
                    );
                };
            }
            hook_one!(s14, OVERRIDE_003F4C98, fake_003f4c98_init);
            hook_one!(s14, OVERRIDE_003F4C68, fake_003f4c68_call);
            hook_one!(s15, OVERRIDE_00416210, fake_00416210_memset);
            hook_one!(s15, OVERRIDE_0041605C, fake_0041605c_memcpy);
            hook_one!(s15, OVERRIDE_004247D8, fake_004247d8_invdc);
            hook_one!(s14, OVERRIDE_003F4DE8, fake_003f4de8_nettick);
            hook_one!(s06, OVERRIDE_002591E8, fake_002591e8_lalloc);
            hook_one!(s06, OVERRIDE_00259210, fake_00259210_lfree);
            hook_one!(s14, OVERRIDE_003E77F0, fake_003e77f0_popreq);
            hook_one!(s14, OVERRIDE_003EE620, fake_003ee620_listsort);
            hook_one!(s15, OVERRIDE_004165A8, fake_004165a8_strcmp);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn set_args(c: &mut Cpu, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = *v;
        }
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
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
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(JOURNAL + 0x700, c.g[V0][0]);
            }
        };
    }

    // --- ProtoPingResponse (installed). ---------------------------------------------------------
    // Branches: count <= 0 (0 / negative) with flagged 0/1 and quiet/stale/fresh tick; non-empty
    // count > 0 with out 0/nonzero, lenp 0/nonzero, cap take/keep (including negative signed
    // values), reply copy words, clear count/tick, send tail with pending false/true, invalidate
    // path, InitRequest + DirtyRpc_Call with stack args/t0..t3, and noncanonical full dst/out/lenp
    // lanes. The tail's `pending > 0` branch is unreachable in the old twin (count is cleared to 0
    // before the tail on every non-empty path and is <= 0 on the empty path).

    v0_pair!(new_proto_ping_response, a_proto_ping_response);

    #[test]
    fn proto_ping_response_boundary() {
        run(new_proto_ping_response, 0x003e_7500, 84, &|c, r, seed| {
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
                    // nonempty, negative lenp, signed compare, cap false.
                    count = 0x18;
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
                    // nonempty, one byte behind the header, cap true.
                    count = 0x11;
                    flag = 1;
                    len_val = 2;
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
        });
    }

    // --- LobbyApi_AddRequest (installed). ------------------------------------------------------
    // Branches: allocation failure (0), head null, head tag is 'ping', walk to tail with 1/2
    // non-ping nodes, walk stops before a 'ping' node; id wrap at 0x7fffffff/0xffffffff.

    v0_pair!(new_lobby_api_add_request, a_lobby_api_add_request);

    #[test]
    fn lobby_api_add_request_boundary() {
        run(new_lobby_api_add_request, 0x003e_7718, 42, &|c, r, seed| {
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
        });
    }

    // --- LobbyApi_PopRequest (installed). ------------------------------------------------------
    // Branches: queue empty (returns 0), head tag matches, wildcard 'DQUE', mismatch (returns 1),
    // aligned and unaligned copy paths, non-empty-after-free return, and noncanonical 64-bit tag
    // mismatch / noncanonical out pointer forwarded whole to memset.

    v0_pair!(new_lobby_api_pop_request, a_lobby_api_pop_request);

    #[test]
    fn lobby_api_pop_request_boundary() {
        run(new_lobby_api_pop_request, 0x003e_77f0, 64, &|c, r, seed| {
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
        });
    }

    // --- LobbyApi_PopPingRequest (installed). --------------------------------------------------
    // Branches: queue empty, non-ping head advance, ping addr match with strcmp equal/unequal,
    // addr mismatch with addr != -1 advance vs addr == -1 deadline path, deadline expired/not
    // expired (signed 64-bit compare), aligned/unaligned copy, chain advance then pop, full
    // 64-bit addr/now/name lanes.

    v0_pair!(new_lobby_api_pop_ping_request, a_lobby_api_pop_ping_request);

    #[test]
    fn lobby_api_pop_ping_request_boundary() {
        run(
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
    // out buffer (one token in the journal); args forwarded to PopRequest.

    v0_pair!(new_lobby_api_flush_requests, a_lobby_api_flush_requests);

    #[test]
    fn lobby_api_flush_requests_boundary() {
        run(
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

    // --- LobbyApi_SortLists (installed). -------------------------------------------------------
    // Branches: each of 8 slots with hash null, notify null, sort clean (0/negative),
    // sort changed (positive) invoking the notify callback with the {2, slot, 0, list} event;
    // callback target FAKE (miss) records args; slot args 0 and nonzero.

    v0_pair!(new_lobby_api_sort_lists, a_lobby_api_sort_lists);

    #[test]
    fn lobby_api_sort_lists_boundary() {
        run(new_lobby_api_sort_lists, 0x003e_7ba0, 64, &|c, r, seed| {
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
        });
    }
}

#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::net_fakes::*;

    const API: u32 = OTHER;

    fn ping(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        // Places on both sides of those where the replies move to the next cache line.
        let at = OBJECT + [0, 0x10, 0x2c, 0x3f, 0x2d, 0x30, 1][(seed % 7) as usize];
        s.always(BLOCK_ALLOC, pointer(r, at));
        match seed % 6 {
            // An answer that never comes: the original finds what the stack held.
            5 => clear_stack(c),
            4 => {
                no_clients(c);
                answers(s, 0x55);
            }
            n => answers(s, [0, 7, 0x8000_0001, u32::MAX][n as usize]),
        }
        // The handle, then the memory for the reply.
        c.bus.write32(OBJECT + PING_HANDLE, r.next_u32());
        let data = text(c, 0, &letters(0x40));
        let size = pick(r, &[0, 1, 0x20, u64::MAX]);
        let words = [pointer(r, OBJECT), rand64(r), pointer(r, data), size];
        args(c, &words);
    }

    #[test]
    fn proto_ping_create_boundary() {
        let old = (
            0x003e_7340,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        check(row(
            TYPED,
            old,
            24,
            ping,
            &[(&[BLOCK_ALLOC, CLEAR, SEND], None)],
        ));
    }

    #[test]
    fn proto_ping_destroy_boundary() {
        let old = (
            0x003e_73e0,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        check(row(TYPED, old, 18, ping, &[(&[SEND, BLOCK_FREE], None)]));
    }

    #[test]
    fn proto_ping_request_boundary() {
        let old = (
            0x003e_7450,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        check(row(TYPED, old, 24, ping, &[(&[SEND], Some(0))]));
    }

    #[test]
    fn net_game_util_query_boundary() {
        fn query(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            // `a` and `b` are plain words here, so the answer only writes its own word (the
            // shared `answers` also fills the memory behind the registers of a lent output).
            fn word_answer(s: &mut Script, word: u32) {
                s.effect(SEND, move |c, _| {
                    let at = c.bus.read32(c.g[SP][0] as u32 + 8);
                    if at != 0 {
                        c.bus.write32(at, word);
                    }
                });
            }
            match seed % 6 {
                // An answer that never comes: the original finds what the stack held.
                5 => clear_stack(c),
                4 => {
                    no_clients(c);
                    word_answer(s, 0x55);
                }
                n => word_answer(s, [0, 7, 0x8000_0001, u32::MAX][n as usize]),
            }
            let name = text(c, 0, b"Rider's game");
            let name = match seed % 4 {
                0 => 0,
                1 => pointer(r, name),
                2 => (7u64 << 32) | name as u64,
                _ => rand64(r) | 1,
            };
            args(c, &[rand64(r), name, rand64(r), rand64(r)]);
        }
        let old = (
            0x003e_72a0,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        check(row(TYPED, old, 24, query, &[(&[SEND], Some(0))]));
    }

    /// A reply shorter than its header is ignored: nothing is copied, and the next can come.
    #[test]
    fn proto_ping_response_ignores_a_short_reply() {
        const SIZES: [u32; 8] = [0, 1, 4, 0xf, 0x10, 0x11, 0x18, 0x7f];
        const ROOM: u32 = 0x40;
        fn reply(c: &mut Cpu, _: &mut Rng, _: &mut Script, seed: u32) {
            let words = [
                (PING_COUNT, SIZES[seed as usize]),
                // No request follows.
                (PING_FLAG, 1),
                (PING_TICK, 9),
                (PING_BUFFER, OTHER),
            ];
            for (offset, word) in words {
                c.bus.write32(OBJECT + offset, word);
            }
            c.bus.write32(OBJECT + 0x100, ROOM);
            (0..0x80).for_each(|n| c.bus.write8(OTHER + n, n as u8 + 1));
            (0..0x100).for_each(|n| c.bus.write8(LOBBY + 0x800 + n, 0xee));
            let out = LOBBY + 0x800 + ROOM + 0x10;
            args(c, &[OBJECT, LOBBY + 0x800, OBJECT + 0x100, out].map(sx));
        }
        let old = (
            0x003e_7500,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        let row = row(TYPED, old, SIZES.len() as u32, reply, &[]);
        for (seed, size) in (0..).zip(SIZES) {
            let (outcome, mut c) = alone(row, seed);
            let whole = size >= 0x10;
            assert_eq!(outcome.v0, if whole { 0x0403_0201 } else { 0 });
            // Without a reply the time of the last request stays.
            let state = [PING_COUNT, PING_TICK].map(|word| c.bus.read32(OBJECT + word));
            assert_eq!(state, [0, if size == 0 { 9 } else { 0 }]);
            let copied = if whole { ROOM.min(size - 0x10) } else { 0 };
            let room = c.bus.read32(OBJECT + 0x100);
            assert_eq!(room, if whole { copied } else { ROOM });
            let mut want = [0xee; 0x100];
            (0..copied).for_each(|n| want[n as usize] = n as u8 + 0x11);
            if whole {
                (0..0x10).for_each(|n| want[(ROOM + 0x10) as usize + n] = n as u8 + 1);
            }
            let bytes = LOBBY + 0x800..LOBBY + 0x900;
            let got: Vec<_> = bytes.map(|at| c.bus.read8(at)).collect();
            assert_eq!(got, want, "{size:#x}");
        }
    }

    /// An answer that never comes is 0, whatever the stack held.
    #[test]
    fn proto_ping_request_without_an_answer() {
        fn lost(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            ping(c, r, s, 5);
            dirty_stack(c);
        }
        let old = (
            0x003e_7450,
            ssx3_game_base::difftest::fakes::deleted_body as GuestFn,
        );
        let (outcome, _) = alone(row(TYPED, old, 1, lost, &[]), 0);
        assert_eq!((outcome.calls.len(), outcome.v0), (1, 0));
    }

    fn debug_printf(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        const LENGTHS: [usize; 4] = [0xfff, 0xffe, 0x1000, 0x1100];
        let hook = if seed % 4 == 3 { 0 } else { HOOK };
        c.bus.write32(API + LOBBY_API_DEBUG_CB, hook);
        let word = text(c, 1, b"rider");
        let format = match seed {
            0..=3 => text(c, 0, b"%s %d %x %c %u %i|%d %s %x\n"),
            4..=7 => text(c, 0, b""),
            // The longest texts, from an argument.
            _ => {
                text(c, 1, &letters(LENGTHS[seed as usize / 4 - 2]));
                text(c, 0, b"%s")
            }
        };
        let mut words = [sx(API), pointer(r, format), sx(word), 0, 0, 0, 0, 0];
        for word in &mut words[3..] {
            *word = sx(r.next_u32());
        }
        args(c, &words);
        let sp = c.g[SP][0] as u32;
        for (at, value) in [(0, r.next_u32()), (8, word), (0x10, r.next_u32())] {
            c.bus.write64(sp + at, sx(value));
        }
    }

    const DEBUG_PRINTF: Row = Row {
        entry: 0x003e_76a8,
        table: TYPED,
        // Up to the last length that the original has room for.
        seeds: 16,
        fixture: debug_printf,
        exits: &[(&[HOOK], None), (&[], Some(0))],
    };

    #[test]
    fn lobby_api_debug_printf_boundary() {
        check(DEBUG_PRINTF);
    }

    /// Longer texts are cut where the original's buffer ends.
    #[test]
    fn lobby_api_debug_printf_cuts_long_text() {
        for seed in [16, 20] {
            let (outcome, _) = alone(DEBUG_PRINTF, seed);
            assert_eq!(outcome.calls[0].lent, [letters(0xfff)]);
        }
    }

    // --- Room counts. ---

    const ROOM: u32 = OBJECT;

    fn room_count(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        crate::difftest::put_c_str(c, 0x004a_4870, "%d");
        const COUNTS: [u64; 8] = [
            7,
            0,
            999,
            (-99i64) as u64,
            // More than the text has room for.
            1000,
            (-100i64) as u64,
            0x7fff_ffff,
            0xffff_ffff_8000_0000,
        ];
        let count = COUNTS[(seed % 8) as usize];
        // As it was, or with bits that are not in the word.
        let (old, count) = match seed / 8 {
            4 => (count as u32, count),
            5 => (count as u32, count ^ 0x1_0000_0000),
            6 => (count as u32 ^ 0x1_0000, count),
            _ => (9, count),
        };
        c.bus.write32(ROOM + ROOM_COUNT, old);
        let table = if seed / 8 == 1 { 0 } else { r.next_u32() | 1 };
        c.bus.write32(API + LOBBY_API_TABLES, table);
        s.always(ROOM_KEY, if seed / 8 == 2 { 0 } else { rand64(r) });
        s.always(ROOM_DATA, if seed / 8 == 3 { 0 } else { pointer(r, ROOM) });
        args(c, &[pointer(r, API), rand64(r), count]);
    }

    /// The seeds with counts for which the original has room.
    fn short_room_count(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        room_count(c, r, s, seed / 4 * 8 + seed % 4);
    }

    const ROOM_COUNT_ROW: Row = Row {
        entry: 0x003e_7b00,
        table: TYPED,
        seeds: 28,
        fixture: short_room_count,
        exits: &[
            (&[], None),
            (&[ROOM_KEY], Some(0)),
            (&[ROOM_KEY, ROOM_DATA], Some(0)),
            (&[ROOM_KEY, ROOM_DATA], Some(7)),
            (&[ROOM_KEY, ROOM_DATA, LIST_UPDATE], None),
        ],
    };

    #[test]
    fn lobby_api_update_room_count_boundary() {
        check(ROOM_COUNT_ROW);
    }

    #[test]
    fn lobby_api_update_room_count_limits_the_text() {
        let texts: [&[u8; 4]; 6] = [b"999\0", b"-99\0", b"999\0", b"-99\0", b"999\0", b"-99\0"];
        for (seed, text) in (2..).zip(texts) {
            let row = Row {
                fixture: room_count,
                ..ROOM_COUNT_ROW
            };
            let (outcome, mut c) = alone(row, seed);
            assert_eq!(outcome.calls.len(), 3);
            let found: [u8; 4] =
                std::array::from_fn(|i| c.bus.read8(ROOM + ROOM_COUNT_TEXT + i as u32));
            assert_eq!(&found, text, "seed {seed}");
            let counts = [999, -99, 1000, -100, i32::MAX, i32::MIN];
            let count = c.bus.read32(ROOM + ROOM_COUNT) as i32;
            assert_eq!(count, counts[seed as usize - 2]);
        }
    }

    /// The byte after the text belongs to the room's next field.
    #[test]
    fn set_room_count_stays_in_its_text() {
        let mut c = crate::difftest::fresh();
        for count in [i32::MIN, -100, -99, -9, 0, 999, 1000, i32::MAX] {
            c.bus.write32(ROOM + ROOM_COUNT_TEXT + 4, 0xa5a5_a5a5);
            set_room_count(&mut c, ROOM, count);
            assert_eq!(c.bus.read32(ROOM + ROOM_COUNT_TEXT + 4), 0xa5a5_a5a5);
        }
    }
}
