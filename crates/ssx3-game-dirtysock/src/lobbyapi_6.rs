//! `lobbyapi_6` (dirtysock): `LobbyApi_Update` (0x003e95c8), the per-frame lobby pump, native.
//!
//! The `LobbyApi` object, its record tables and the registered callbacks stay in guest RAM at
//! their layout (other lobby code is still register-level); its fields are reached through the
//! named offsets below, and every other function stays a `call_wide` call by address so the call
//! logs match the old body's (a callee that has a typed value core is used through it).
//!
//! The old `0x420` frame held the `ProtoAriesPeek` out-record, the `LobbyApi_PopRequest`
//! out-record, the `TagFieldGetString` buffer of the `'+pop'` list and the tag records built for
//! the sends. They are Rust values now:
//! - the peeked message (`tag`, `code`, `data`) comes from `proto_aries_peek_value` and lives in
//!   a local [`Message`] (the ping reply swaps its data for the owned echo record);
//! - the popped request comes from `lobby_api_pop_request_value`, of which only the handler and
//!   its argument are read;
//! - the `'+pop'` text is `string_value` and is parsed as a byte slice;
//! - the ping echo, the `'@dir'` and the `'skey'` packets are [`TagRecord`]s, written to a
//!   scratch frame only for the one `ProtoAriesSend` that takes them (the transport reads the
//!   pointer).
//!
//! Real boundary: the four-word notification record `{ type, kind, code, data }` is lent in a
//! `0x10`-byte frame to the registered callbacks and to the popped request's handler (guest
//! function pointers); the handler sees the record the generic callback was given.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the notification frame above), event back-edge timing (native code charges no
//! cycles; the checks stay at the old loop heads and never unwind), stale argument registers for
//! callees that ignore them, and the dead `v0` leftovers of this void pump. Kernel services:
//! none.

use crate::abi::arg64;
use crate::buddyapi_5::proto_aries_peek_value;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::lobbyapi_2::lobby_api_pop_request_value;
use crate::tags::{strnzcpy_value, TagRecord};
use crate::tags_3::string_value;
use crate::tagsunk_2::{call_wide, request_frame};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PROTO_ARIES_TICK: u32 = 0x003f_5d88;
const LOBBY_API_TERMINATE: u32 = 0x003e_7f70;
const LOBBY_API_PROCESS_PINGS: u32 = 0x003e_7c40;
const PROTO_ARIES_SEND: u32 = 0x003f_5910;
const PROTO_ARIES_STATUS: u32 = 0x003f_57c8;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_ADDRESS: u32 = 0x003e_cff8;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
const PROTO_ARIES_UNCONNECT: u32 = 0x003f_5738;
const LOBBY_API_PING_SERVER: u32 = 0x003e_9590;
const LOBBY_API_DEBUG_PRINTF: u32 = 0x003e_76a8;
const PROTO_ARIES_CONNECT: u32 = 0x003f_5638;
const TAG_FIELD_DECODE_HEX: u32 = 0x003e_d578;
const TAG_FIELD_GET_FLAGS: u32 = 0x003e_cfb0;
const TAG_FIELD_GET_DATE: u32 = 0x003e_db08;
const LOBBY_API_UPDATE_ROOM_COUNT: u32 = 0x003e_7b00;
const LOBBY_LIST_REMOVE: u32 = 0x003e_e480;
const LOBBY_HASH_POP_ANY: u32 = 0x003e_e9a0;
const LOBBY_HASH_FIND_INT: u32 = 0x003e_eee8;
const LOBBY_LIST_GET_DATA: u32 = 0x003e_e468;
const LOBBY_LIST_UPDATE: u32 = 0x003e_e3e0;
const LOBBY_LIST_ADD: u32 = 0x003e_e320;
const LOBBY_HASH_ADD_INT: u32 = 0x003e_eda0;
const LOBBY_HASH_DEL_INT: u32 = 0x003e_ef40;
const LOBBY_HASH_FIND_STR: u32 = 0x003e_ec88;
const LOBBY_HASH_ADD_STR: u32 = 0x003e_eb30;
const LOBBY_HASH_DEL_STR: u32 = 0x003e_ed08;
const LOBBY_API_SORT_LISTS: u32 = 0x003e_7ba0;
const PROTO_ARIES_RECV: u32 = 0x003f_5c38;
const MEMSET: u32 = 0x0041_6210;
const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const STRCPY: u32 = 0x0041_66f4;
const SPRINTF: u32 = 0x0041_7828;

// --- LobbyApi object fields. -------------------------------------------------------------------

const F_ARIES: u32 = 0x00;
const F_EVENTS: u32 = 0x08;
const F_STATE: u32 = 0x0c;
const F_TICK: u32 = 0x10;
const F_TICK2: u32 = 0x14;
const F_SERVER_PING_A: u32 = 0x18;
const F_SERVER_PING_B: u32 = 0x1c;
const F_KEY: u32 = 0x24;
const F_NAME: u32 = 0x134;
const F_PERS_STR: u32 = 0x174;
const F_USER_RI: u32 = 0x1b4;
const F_ROOM: u32 = 0x1b8;
const F_USER_RF: u32 = 0x1bc;
const F_USER_STR: u32 = 0x1c0;
const F_SESSION: u32 = 0x200;
const F_TABLES: u32 = 0x310;
const F_TABLE_LIST0: u32 = 0x314;
const F_USER_HASH: u32 = 0x324;
const F_USER_LIST: u32 = 0x328;
const F_RANK_HASH: u32 = 0x338;
const F_RANK_LIST: u32 = 0x33c;
const F_PEER_PORT: u32 = 0x3b0;
const F_PEER_HOST: u32 = 0x3b4;
const F_DOWN_STR: u32 = 0x3b8;
const F_SESS: u32 = 0x4b8;
const F_PASS_CODE: u32 = 0x4bc;
const F_AUTH_FIELD: u32 = 0x4fc;
const F_DIRECT_ADDR: u32 = 0x500;
const F_CONNECT_WORD: u32 = 0x504;
const F_CHAN: u32 = 0x508;
const F_CONNECT_WORD2: u32 = 0x50c;
const F_SLOTS: u32 = 0x510;
const F_CB: u32 = 0x514;
const F_CB_ARG: u32 = 0x518;
const F_MSG_CB: u32 = 0x51c;
const F_MSG_ARG: u32 = 0x520;
const F_TERM_CB: u32 = 0x52c;
const F_TERM_ARG: u32 = 0x530;
const F_PLAY_CB: u32 = 0x534;
const F_PLAY_ARG: u32 = 0x538;

/// The `+ses` session record inside the object (`F_SESSION`): name, self, host, opponent,
/// four players, auth text, then address, from, seed and date words.
const SESSION_SIZE: u64 = 0x110;
const SESSION_NAME: u32 = 0x00;
const SESSION_SELF: u32 = 0x20;
const SESSION_HOST: u32 = 0x40;
const SESSION_OPPO: u32 = 0x60;
const SESSION_PLAYER1: u32 = 0x80;
const SESSION_PLAYER2: u32 = 0x90;
const SESSION_PLAYER3: u32 = 0xa0;
const SESSION_PLAYER4: u32 = 0xb0;
const SESSION_ADDR: u32 = 0xc0;
const SESSION_FROM: u32 = 0xc4;
const SESSION_SEED: u32 = 0xc8;
const SESSION_WHEN: u32 = 0xcc;
const SESSION_AUTH: u32 = 0xd0;

// --- Tag keys, formats and four-character codes. -----------------------------------------------

const KEY_NAME: u64 = 0x004a_4880;
const KEY_EMPTY: u64 = 0x004a_4888;
const KEY_ADDR: u64 = 0x004a_4890;
const KEY_MASK: u64 = 0x004a_48e0;
const KEY_CHAN: u64 = 0x004a_48e8;
const KEY_TIME: u64 = 0x004a_4908;
const KEY_DIRECT: u64 = 0x004a_4910;
const KEY_PORT: u64 = 0x004a_4918;
const KEY_SESS: u64 = 0x004a_4920;
const KEY_DOWN: u64 = 0x004a_4928;
const KEY_SKEY: u64 = 0x004a_4930;
const KEY_MORE: u64 = 0x004a_4938;
const KEY_SLOTS: u64 = 0x004a_4940;
const KEY_PERS: u64 = 0x004a_4948;
const KEY_SELF: u64 = 0x004a_4950;
const KEY_HOST: u64 = 0x004a_4958;
const KEY_OPPO: u64 = 0x004a_4960;
const KEY_P1: u64 = 0x004a_4968;
const KEY_P2: u64 = 0x004a_4970;
const KEY_P3: u64 = 0x004a_4978;
const KEY_P4: u64 = 0x004a_4980;
const KEY_AUTH: u64 = 0x004a_4988;
const KEY_FROM: u64 = 0x004a_4990;
const KEY_SEED: u64 = 0x004a_4998;
const KEY_WHEN: u64 = 0x004a_49a0;
const KEY_F: u64 = 0x004a_49a8;
const KEY_N: u64 = 0x004a_49b0;
const KEY_RI: u64 = 0x004a_49b8;
const KEY_RT: u64 = 0x004a_49c0;
const KEY_R: u64 = 0x004a_49c8;
const KEY_RF: u64 = 0x004a_49d0;
const KEY_I: u64 = 0x004a_49d8;
const KEY_H: u64 = 0x004a_49e0;
const KEY_A: u64 = 0x004a_49e8;
const KEY_T: u64 = 0x004a_49f0;
const KEY_L: u64 = 0x004a_49f8;
const KEY_NO: u64 = 0x004a_4a00;
const KEY_YES: u64 = 0x004a_4a08;
const KEY_P: u64 = 0x004a_4a10;
const KEY_DASHES: u32 = 0x004a_4a18;
const FMT_DEC: u64 = 0x004a_4870;
const FMT_MS: u64 = 0x004a_4a20;
const KEY_Z: u64 = 0x004a_4a28;
const KEY_S: u64 = 0x004a_4a30;
const KEY_X: u64 = 0x004a_4a38;
const KEY_D: u64 = 0x004a_4a40;
const KEY_LIDENT: u64 = 0x004a_4a48;
const KEY_LCOUNT: u64 = 0x004a_4a50;
const KEY_IDENT: u64 = 0x004a_4a58;
const KEY_COUNT: u64 = 0x004a_4a60;
const KEY_FLAGS: u64 = 0x004a_4a68;
const FMT_CONNECTING: u64 = 0x0049_5f30;
const TEXT_PUBLIC_KEY: u64 = 0x0049_5fb0;
/// The public key `TagFieldSetBinary` encodes into the `'skey'` request.
const PUBLIC_KEY_SIZE: u64 = 10;

const TAG_OFFL: u64 = 0x6f66_666c;
const TAG_TERM: u64 = 0x7465_726d;
const TAG_RDIR: u64 = 0x7264_6972;
const TAG_ATDIR: u64 = 0x4064_6972;
const TAG_SKEY: u64 = 0x736b_6579;
const TAG_SELE: u64 = 0x7365_6c65;
const TAG_CONN: u64 = 0x636f_6e6e;
const TAG_IDLE: u64 = 0x6964_6c65;
const TAG_AUTH: u64 = 0x6175_7468;
const TAG_ACCT: u64 = 0x6163_6374;
const TAG_SNAP: u64 = 0x736e_6170;
const TAG_PERS: u64 = 0x7065_7273;
const TAG_PSES: u64 = 0x2b73_6573;
const TAG_PMSG: u64 = 0x2b6d_7367;
const TAG_PWHO: u64 = 0x2b77_686f;
const TAG_PROO: u64 = 0x2b72_6f6d;
const TAG_PPOP: u64 = 0x2b70_6f70;
const TAG_PUSR: u64 = 0x2b75_7372;
const TAG_PRNK: u64 = 0x2b72_6e6b;
const TAG_PSNP: u64 = 0x2b73_6e70;
const TAG_MOVE: u64 = 0x6d6f_7665;
const TAG_ROOM: u64 = 0x726f_6f6d;
const TAG_PNG: u64 = 0x7e70_6e67;
const TAG_TIME: u64 = 0x7469_6d65;
const TAG_ADDR: u64 = 0x6164_6472;
const TAG_CHAT: u64 = 0x6368_6174;
const TAG_CAST: u64 = 0x6361_7374;
const TAG_PRIV: u64 = 0x7072_6976;
const TAG_PLAY: u64 = 0x706c_6179;
const TAG_LPRT: u64 = 0x6c70_7274;
const TAG_LADR: u64 = 0x6c61_6472;
const FE_NOT_AUTH: u64 = 0xffff_ffff_fefe_fefe;

/// Size of a tag record the sends build, and of the frame it is lent in.
const TAG_RECORD_SIZE: u32 = 0x100;
/// The notification record `{ type, kind, code, data }`.
const EVENT_TYPE: u32 = 0x0;
const EVENT_KIND: u32 = 0x4;
const EVENT_CODE: u32 = 0x8;
const EVENT_DATA: u32 = 0xc;
const EVENT_SIZE: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

fn tfind(c: &mut Cpu, data: u64, key: u64) -> R<u64> {
    call_wide(c, TAG_FIELD_FIND, [data, key])
}
fn tgetnum(c: &mut Cpu, field: u64, default: u64) -> R<u64> {
    call_wide(c, TAG_FIELD_GET_NUMBER, [field, default])
}
fn tgetaddr(c: &mut Cpu, field: u64, default: u64) -> R<u64> {
    call_wide(c, TAG_FIELD_GET_ADDRESS, [field, default])
}
fn tgetflags(c: &mut Cpu, field: u64, default: u64) -> R<u64> {
    call_wide(c, TAG_FIELD_GET_FLAGS, [field, default])
}
fn tgetdate(c: &mut Cpu, field: u64, default: u64) -> R<u64> {
    call_wide(c, TAG_FIELD_GET_DATE, [field, default])
}
/// `TagFieldGetString(field, dst, len, "")` into guest memory the object owns.
fn tgetstr(c: &mut Cpu, field: u64, dst: u32, len: u64) -> R<u64> {
    call_wide(c, TAG_FIELD_GET_STRING, [field, sx(dst), len, KEY_EMPTY])
}

/// The field `key` of the message text as a number (`TagFieldGetNumber(TagFieldFind(..), def)`).
fn number(c: &mut Cpu, data: u64, key: u64, default: u64) -> R<u64> {
    let field = tfind(c, data, key)?;
    tgetnum(c, field, default)
}
fn flags(c: &mut Cpu, data: u64, key: u64, default: u64) -> R<u64> {
    let field = tfind(c, data, key)?;
    tgetflags(c, field, default)
}
fn address(c: &mut Cpu, data: u64, key: u64) -> R<u64> {
    let field = tfind(c, data, key)?;
    tgetaddr(c, field, 0)
}
fn text(c: &mut Cpu, data: u64, key: u64, dst: u32, len: u64) -> R<u64> {
    let field = tfind(c, data, key)?;
    tgetstr(c, field, dst, len)
}

/// An event check at an old loop head; a delivered event never unwinds the typed body.
fn edge(c: &mut Cpu, head: u32) {
    if event_due(c) {
        deliver_event_here(c, head);
    }
}

fn or_events(c: &mut Cpu, api: u32, bits: u32) {
    let events = c.lw(api.wrapping_add(F_EVENTS));
    c.sw(api.wrapping_add(F_EVENTS), sx((events as u32) | bits));
}

/// Copy `bytes` (a multiple of 8) through the old ldl/ldr pair grouping.
fn copy_qwords(c: &mut Cpu, dst: u32, src: u32, bytes: u32) {
    let mut off = 0u32;
    while off < bytes {
        let q = Addr(src.wrapping_add(off)).read_u64_unaligned(c);
        Addr(dst.wrapping_add(off)).write_u64_unaligned(c, q);
        off += 8;
    }
}

/// The owned record for text that already exists (the echo of a server ping).
fn text_record(mut copied: Vec<u8>) -> TagRecord {
    if copied.last() == Some(&0) {
        copied.pop();
    }
    TagRecord::Owned {
        bytes: copied,
        limit: TAG_RECORD_SIZE as usize,
    }
}

/// Send `record` (or the guest text at `data` when there is none) as `tag`/`code` through
/// `ProtoAriesSend`; the record is written to a scratch frame for that one call, as the
/// transport keeps the pointer. `len` is the fifth argument (`-1` measures the text).
fn send(c: &mut Cpu, api: u32, tag: u64, code: u64, payload: Payload, len: u64) -> R<()> {
    let aries = c.lw(api.wrapping_add(F_ARIES));
    match payload {
        Payload::Guest(data) => {
            call_wide(c, PROTO_ARIES_SEND, [aries, tag, code, data, len])?;
        }
        Payload::Record(record) => {
            request_frame(c, TAG_RECORD_SIZE + 0x10, |c, sp| {
                record.lend(c, sp);
                call_wide(c, PROTO_ARIES_SEND, [aries, tag, code, sx(sp), len])
            })?;
        }
    }
    Ok(())
}

enum Payload<'a> {
    /// Text the transport already holds.
    Guest(u64),
    /// A record built here.
    Record(&'a TagRecord),
}

/// The message a peek returned. The words are kept as the old frame held them: sign-extended
/// 32-bit values.
struct Message {
    tag: u64,
    code: u64,
    data: u64,
}

// --- LobbyApi_Update (0x003e95c8). -------------------------------------------------------------

/// `void LobbyApi_Update(LobbyApi* api)` (0x3e95c8): check the connect deadline, answer pings,
/// then pump the server messages through the state machine and the record tables.
pub fn lobby_api_update(c: &mut Cpu, this: u64) -> R<()> {
    let api = this as u32;

    // Entry: a null transport returns at once.
    if c.lw(api.wrapping_add(F_ARIES)) == 0 {
        return Ok(());
    }

    // Sample the tick, check the connect deadline.
    let now = call_wide(c, PROTO_ARIES_TICK, [])?;
    let mut state = c.lw(api.wrapping_add(F_STATE));
    if state != TAG_OFFL {
        let tick2 = c.lw(api.wrapping_add(F_TICK2));
        let delta = sx((now as u32).wrapping_sub(tick2 as u32));
        if tick2 != 0 && (delta as i64) > 5000 {
            let deadline = c.lw(api.wrapping_add(F_TICK));
            let sum = sx((deadline as u32).wrapping_add(delta as u32));
            c.sw(api.wrapping_add(F_TICK), sum);
        }
        let deadline = c.lw(api.wrapping_add(F_TICK));
        let remain = sx((deadline as u32).wrapping_sub(now as u32));
        if (remain as i64) < 0 {
            call_wide(c, LOBBY_API_TERMINATE, [this, TAG_TIME, 0x800])?;
        }
        state = c.lw(api.wrapping_add(F_STATE));
    }
    // Store the sampled tick; `term` and `offl` leave.
    c.sw(api.wrapping_add(F_TICK2), now);
    if state == TAG_TERM || state == TAG_OFFL {
        return Ok(());
    }

    // Ping traffic, then the peek/dispatch loop.
    call_wide(c, LOBBY_API_PROCESS_PINGS, [this])?;

    // The notification record is lent to the registered callbacks (a real boundary).
    request_frame(c, EVENT_SIZE, |c, ev| {
        let aries = c.lw(api.wrapping_add(F_ARIES));
        let mut peeked = proto_aries_peek_value(c, aries as u32)?;
        while (peeked.0 as i64) >= 0 {
            let (len, word0, word1, data) = peeked;
            edge(c, 0x003e_96b0);
            // Re-arm the message deadline.
            c.sw(
                api.wrapping_add(F_TICK),
                sx((now as u32).wrapping_add(0xea60)),
            );
            let mut message = Message {
                tag: sx(word0),
                code: sx(word1),
                data: sx(data),
            };
            if message.tag == TAG_PNG {
                answer_ping(c, api, &message, len)?;
            } else if dispatch(c, api, ev, &mut message, now)? {
                break;
            }
            // Drain the message, then peek the next one.
            let aries = c.lw(api.wrapping_add(F_ARIES));
            // The old caller zeroes a1..a3 and t0 (`move t0, zero` in the `jal` delay slot): t0 is
            // the record-length cap `ProtoAriesRecv` reads.
            call_wide(c, PROTO_ARIES_RECV, [aries, 0, 0, 0, 0])?;
            let aries = c.lw(api.wrapping_add(F_ARIES));
            peeked = proto_aries_peek_value(c, aries as u32)?;
        }

        // Sort the lists; re-arm the server ping timer when due.
        call_wide(c, LOBBY_API_SORT_LISTS, [this])?;
        let ping_a = c.lw(api.wrapping_add(F_SERVER_PING_A));
        if ping_a == 0 || now < ping_a {
            return Ok(());
        }
        call_wide(c, LOBBY_API_PING_SERVER, [this])?;
        c.sw(
            api.wrapping_add(F_SERVER_PING_A),
            sx((now as u32).wrapping_add(0x7530)),
        );
        Ok(())
    })
}

/// Answer the server's ping by echoing its payload, with the last measured ping time added
/// when there is one.
fn answer_ping(c: &mut Cpu, api: u32, message: &Message, len: u64) -> R<()> {
    let last = c.lw(api.wrapping_add(F_SERVER_PING_B));
    if last == u64::MAX {
        return send(
            c,
            api,
            message.tag,
            message.code,
            Payload::Guest(message.data),
            len,
        );
    }
    let mut record = text_record(strnzcpy_value(c, TAG_RECORD_SIZE, message.data as u32));
    let last = c.lw(api.wrapping_add(F_SERVER_PING_B));
    record.set_number(c, KEY_TIME, last)?;
    send(
        c,
        api,
        message.tag,
        message.code,
        Payload::Record(&record),
        u64::MAX,
    )
}

/// Take one non-ping message through the callbacks and the state machine. True when the pump
/// stops (the direct connection was started, which skips the drain).
fn dispatch(c: &mut Cpu, api: u32, ev: u32, message: &mut Message, now: u64) -> R<bool> {
    let this = sx(api);

    // Notify the generic callback.
    c.sw(ev.wrapping_add(EVENT_KIND), message.tag);
    c.sw(ev.wrapping_add(EVENT_CODE), message.code);
    c.sw(ev.wrapping_add(EVENT_DATA), message.data);
    c.sw(ev.wrapping_add(EVENT_TYPE), 0);
    let cb = c.lw(api.wrapping_add(F_CB));
    if cb != 0 {
        let arg = c.lw(api.wrapping_add(F_CB_ARG));
        call_wide(c, cb as u32, [this, sx(ev), arg])?;
    }

    // Pop the request matching the tag and call its handler with the same record.
    let (popped, _) = lobby_api_pop_request_value(c, api, None, message.tag)?;
    let (handler, handler_arg) = popped.map_or((0, 0), |request| {
        (sx(request.callback()), sx(request.callback_arg()))
    });
    if handler != 0 {
        call_wide(c, handler as u32, [this, sx(ev), handler_arg])?;
    }

    // `rdir` state: only the `@dir` response is taken, as a direct connection.
    if c.lw(api.wrapping_add(F_STATE)) == TAG_RDIR {
        if message.tag == TAG_ATDIR {
            if redirect(c, api, message)? {
                return Ok(true);
            }
        } else {
            message.tag = 0;
        }
    }

    // The message tag chain.
    if message.tag == u64::MAX && message.code == u64::MAX {
        request_session_key(c, api)?;
        message.tag = TAG_CONN;
        message.code = 0;
    }

    // Key exchange / list selection responses.
    let state = c.lw(api.wrapping_add(F_STATE));
    if state == TAG_SKEY
        && (message.tag == TAG_SKEY || message.tag == TAG_SELE)
        && message.code == 0
    {
        if message.tag == state {
            let field = tfind(c, message.data, KEY_SKEY)?;
            call_wide(
                c,
                TAG_FIELD_DECODE_HEX,
                [field, sx(api.wrapping_add(F_KEY)), 0x10],
            )?;
        }
        or_events(c, api, 1);
        let term_cb = c.lw(api.wrapping_add(F_TERM_CB));
        c.sw(api.wrapping_add(F_STATE), TAG_IDLE);
        message.tag = TAG_CONN;
        message.code = 0;
        c.sw(api.wrapping_add(F_SERVER_PING_A), now);
        if term_cb != 0 {
            let arg = c.lw(api.wrapping_add(F_TERM_ARG));
            c.sw(ev.wrapping_add(EVENT_TYPE), 3);
            c.sw(ev.wrapping_add(EVENT_KIND), TAG_CONN);
            c.sw(ev.wrapping_add(EVENT_CODE), 0);
            c.sw(ev.wrapping_add(EVENT_DATA), 0);
            call_wide(c, term_cb as u32, [this, sx(ev), arg])?;
        }
    }

    // Authentication failures.
    if message.tag == u64::MAX
        && message.code == FE_NOT_AUTH
        && c.lw(api.wrapping_add(F_STATE)) != TAG_CONN
    {
        call_wide(c, LOBBY_API_TERMINATE, [this, FE_NOT_AUTH, 0x800])?;
    }
    if message.code == TAG_AUTH {
        call_wide(c, LOBBY_API_TERMINATE, [this, TAG_AUTH, 2])?;
    }

    // Authentication, account, snapshot, selection and persona responses.
    if message.tag == TAG_AUTH && message.code == 0 {
        c.sw(api.wrapping_add(F_STATE), TAG_AUTH);
        or_events(c, api, 2);
        text(c, message.data, KEY_NAME, api.wrapping_add(F_NAME), 0x40)?;
        let addr = address(c, message.data, KEY_ADDR)?;
        c.sw(api.wrapping_add(F_AUTH_FIELD), addr);
    }
    if message.tag == TAG_ACCT && message.code == 0 {
        c.sw(api.wrapping_add(F_STATE), TAG_ACCT);
        or_events(c, api, 2);
    }
    if message.tag == TAG_SNAP {
        let pending = c.lw(api.wrapping_add(F_CONNECT_WORD2));
        let pending = sx((pending as u32).wrapping_sub(1));
        c.sw(api.wrapping_add(F_CONNECT_WORD2), pending);
        if pending == 0 && message.code == 0 {
            let channel = number(c, message.data, KEY_CHAN, 0)?;
            c.sw(api.wrapping_add(F_CHAN), channel);
        }
    }
    if message.tag == TAG_SELE && message.code == 0 {
        let more = number(c, message.data, KEY_MORE, 0)?;
        c.sw(api.wrapping_add(F_CONNECT_WORD), more);
        let slots = number(c, message.data, KEY_SLOTS, 0)?;
        c.sw(api.wrapping_add(F_SLOTS), slots);
    }
    if message.tag == TAG_PERS && message.code == 0 {
        text(
            c,
            message.data,
            KEY_PERS,
            api.wrapping_add(F_PERS_STR),
            0x40,
        )?;
        c.sw(api.wrapping_add(F_SERVER_PING_A), now);
    }

    if message.tag == TAG_PSES {
        session_record(c, api, ev, message.data)?;
    }
    if message.tag == TAG_PMSG {
        chat_message(c, api, ev, message.data)?;
    }
    if message.tag == TAG_PWHO {
        who_record(c, api, message.data)?;
    }
    if message.tag == TAG_PROO && c.lw(api.wrapping_add(F_TABLES)) != 0 {
        room_record(c, api, message.data)?;
    }
    if message.tag == TAG_PPOP && c.lw(api.wrapping_add(F_TABLES)) != 0 {
        population_list(c, api, message.data)?;
    }
    if message.tag == TAG_PUSR && c.lw(api.wrapping_add(F_USER_HASH)) != 0 {
        user_record(c, api, message.data)?;
    }
    if message.tag == TAG_PRNK && c.lw(api.wrapping_add(F_RANK_HASH)) != 0 {
        rank_record(c, api, message.data)?;
    }
    if message.tag == TAG_PSNP {
        snapshot_record(c, api, message.data)?;
    }
    if message.tag == TAG_MOVE || message.tag == TAG_ROOM {
        room_population(c, api, message)?;
    }
    if message.tag == TAG_MOVE {
        moved_room(c, api, message.data)?;
    }
    Ok(false)
}

/// The `'@dir'` response of the `rdir` state: remember the direct address and session, drop the
/// directory connection and, with an address, connect to it and announce the local address.
/// True when the connection was started.
fn redirect(c: &mut Cpu, api: u32, message: &mut Message) -> R<bool> {
    let this = sx(api);
    let aries = c.lw(api.wrapping_add(F_ARIES));
    let local_port = call_wide(c, PROTO_ARIES_STATUS, [aries, TAG_LPRT])?;
    let aries = c.lw(api.wrapping_add(F_ARIES));
    let local_addr = call_wide(c, PROTO_ARIES_STATUS, [aries, TAG_LADR])?;
    c.sw(api.wrapping_add(F_DIRECT_ADDR), local_addr);
    if tfind(c, message.data, KEY_DIRECT)? == 0 {
        let host = address(c, message.data, KEY_ADDR)?;
        c.sw(api.wrapping_add(F_PEER_HOST), host);
        let port = number(c, message.data, KEY_PORT, 0)?;
        c.sw(api.wrapping_add(F_PEER_PORT), port);
    }
    let session = number(c, message.data, KEY_SESS, 0)?;
    c.sw(api.wrapping_add(F_SESS), session);
    text(
        c,
        message.data,
        KEY_MASK,
        api.wrapping_add(F_PASS_CODE),
        0x40,
    )?;
    let aries = c.lw(api.wrapping_add(F_ARIES));
    call_wide(c, PROTO_ARIES_UNCONNECT, [aries])?;
    if c.lw(api.wrapping_add(F_PEER_HOST)) == 0 {
        // No host address: record the failure text.
        text(
            c,
            message.data,
            KEY_DOWN,
            api.wrapping_add(F_DOWN_STR),
            0x100,
        )?;
        or_events(c, api, 0x400);
        message.tag = 0;
        return Ok(false);
    }
    c.sw(api.wrapping_add(F_STATE), TAG_CONN);
    call_wide(c, LOBBY_API_PING_SERVER, [this])?;
    let host = c.lw(api.wrapping_add(F_PEER_HOST));
    let port = c.lw(api.wrapping_add(F_PEER_PORT));
    call_wide(
        c,
        LOBBY_API_DEBUG_PRINTF,
        [this, FMT_CONNECTING, host, port],
    )?;
    let aries = c.lw(api.wrapping_add(F_ARIES));
    let host = c.lw(api.wrapping_add(F_PEER_HOST));
    let port = c.lw(api.wrapping_add(F_PEER_PORT));
    call_wide(c, PROTO_ARIES_CONNECT, [aries, host, port])?;
    // Announce the local address and port.
    let mut record = TagRecord::new(TAG_RECORD_SIZE);
    let direct = c.lw(api.wrapping_add(F_DIRECT_ADDR));
    record.set_address(c, KEY_ADDR, direct)?;
    record.set_number(c, KEY_PORT, local_port)?;
    send(c, api, TAG_ADDR, 0, Payload::Record(&record), u64::MAX)?;
    Ok(true)
}

/// Ask for the session key: the `'skey'` request carries the public key.
fn request_session_key(c: &mut Cpu, api: u32) -> R<()> {
    let mut record = TagRecord::new(TAG_RECORD_SIZE);
    record.set_binary(c, KEY_SKEY, TEXT_PUBLIC_KEY, PUBLIC_KEY_SIZE)?;
    send(c, api, TAG_SKEY, 0, Payload::Record(&record), u64::MAX)?;
    c.sw(api.wrapping_add(F_CONNECT_WORD), 1);
    c.sw(api.wrapping_add(F_STATE), TAG_SKEY);
    Ok(())
}

/// `'+ses'`: the game session record.
fn session_record(c: &mut Cpu, api: u32, ev: u32, data: u64) -> R<()> {
    let session = api.wrapping_add(F_SESSION);
    call_wide(c, MEMSET, [sx(session), 0, SESSION_SIZE])?;
    for (key, offset, len) in [
        (KEY_NAME, SESSION_NAME, 0x20),
        (KEY_SELF, SESSION_SELF, 0x20),
        (KEY_HOST, SESSION_HOST, 0x20),
        (KEY_OPPO, SESSION_OPPO, 0x20),
        (KEY_P1, SESSION_PLAYER1, 0x10),
        (KEY_P2, SESSION_PLAYER2, 0x10),
        (KEY_P3, SESSION_PLAYER3, 0x10),
        (KEY_P4, SESSION_PLAYER4, 0x10),
        (KEY_AUTH, SESSION_AUTH, 0x40),
    ] {
        text(c, data, key, session.wrapping_add(offset), len)?;
    }
    let addr = address(c, data, KEY_ADDR)?;
    c.sw(session.wrapping_add(SESSION_ADDR), addr);
    let from = address(c, data, KEY_FROM)?;
    c.sw(session.wrapping_add(SESSION_FROM), from);
    let seed = number(c, data, KEY_SEED, 0)?;
    c.sw(session.wrapping_add(SESSION_SEED), seed);
    let field = tfind(c, data, KEY_WHEN)?;
    let when = tgetdate(c, field, 0)?;
    c.sw(session.wrapping_add(SESSION_WHEN), when);
    or_events(c, api, 0x200);
    let callback = c.lw(api.wrapping_add(F_PLAY_CB));
    if callback != 0 {
        c.sw(ev.wrapping_add(EVENT_TYPE), 4);
        c.sw(ev.wrapping_add(EVENT_KIND), TAG_PLAY);
        c.sw(ev.wrapping_add(EVENT_CODE), 0);
        c.sw(ev.wrapping_add(EVENT_DATA), data);
        let arg = c.lw(api.wrapping_add(F_PLAY_ARG));
        call_wide(c, callback as u32, [sx(api), sx(ev), arg])?;
    }
    Ok(())
}

/// `'+msg'`: a chat, broadcast or private message for the message callback.
fn chat_message(c: &mut Cpu, api: u32, ev: u32, data: u64) -> R<()> {
    if c.lw(api.wrapping_add(F_MSG_CB)) == 0 {
        return Ok(());
    }
    c.sw(ev.wrapping_add(EVENT_TYPE), 1);
    c.sw(ev.wrapping_add(EVENT_KIND), TAG_CHAT);
    c.sw(ev.wrapping_add(EVENT_CODE), 0);
    c.sw(ev.wrapping_add(EVENT_DATA), data);
    let message_flags = flags(c, data, KEY_F, 0)? as u32;
    c.sw(ev.wrapping_add(EVENT_CODE), sx(message_flags));
    if message_flags & 4 != 0 {
        c.sw(ev.wrapping_add(EVENT_KIND), TAG_CAST);
    }
    if message_flags & 0x10000 != 0 {
        c.sw(ev.wrapping_add(EVENT_KIND), TAG_PRIV);
    }
    let callback = c.lw(api.wrapping_add(F_MSG_CB));
    let arg = c.lw(api.wrapping_add(F_MSG_ARG));
    call_wide(c, callback as u32, [sx(api), sx(ev), arg])?;
    Ok(())
}

/// Free every entry of the table slot `hash`/`list` (the user and rank tables).
fn drain_table(c: &mut Cpu, api: u32, hash_field: u32, list_field: u32, head: u32) -> R<()> {
    loop {
        let hash = c.lw(api.wrapping_add(hash_field));
        let entry = call_wide(c, LOBBY_HASH_POP_ANY, [hash])?;
        if entry == 0 {
            return Ok(());
        }
        let list = c.lw(api.wrapping_add(list_field));
        edge(c, head);
        let record = call_wide(c, LOBBY_LIST_REMOVE, [list, entry])?;
        call_wide(c, LOBBY_MEM_FREE, [record])?;
    }
}

/// The player moved into room `room`: reset the room fields and empty the user table.
fn enter_room(
    c: &mut Cpu,
    api: u32,
    room: u64,
    count: u64,
    name: (u64, u64, u32),
    room_flags: (u64, u64),
    head: u32,
) -> R<()> {
    c.sw(api.wrapping_add(F_ROOM), room);
    call_wide(c, LOBBY_API_UPDATE_ROOM_COUNT, [sx(api), room, count])?;
    text(
        c,
        name.0,
        name.1,
        api.wrapping_add(F_USER_STR),
        u64::from(name.2),
    )?;
    let flags = flags(c, room_flags.0, room_flags.1, 0)?;
    c.sw(api.wrapping_add(F_USER_RF), flags);
    or_events(c, api, 8);
    if c.lw(api.wrapping_add(F_USER_HASH)) != 0 {
        drain_table(c, api, F_USER_HASH, F_USER_LIST, head)?;
        or_events(c, api, 0x40);
    }
    Ok(())
}

/// `'+who'`: the persona and the room the player is in.
fn who_record(c: &mut Cpu, api: u32, data: u64) -> R<()> {
    text(c, data, KEY_N, api.wrapping_add(F_PERS_STR), 0x40)?;
    let user_flags = flags(c, data, KEY_F, 0)?;
    c.sw(api.wrapping_add(F_USER_RI), user_flags);
    let room = number(c, data, KEY_RI, 0)?;
    let count = number(c, data, KEY_RT, 0)?;
    if room != c.lw(api.wrapping_add(F_ROOM)) {
        enter_room(
            c,
            api,
            room,
            count,
            (data, KEY_R, 0x40),
            (data, KEY_RF),
            0x003e_a078,
        )?;
    }
    Ok(())
}

/// A decimal number of the `'+pop'` text at `*at`, wrapping like the old 32-bit accumulator.
fn digits(text: &[u8], at: &mut usize) -> u64 {
    let mut value = 0u32;
    while let Some(&byte) = text.get(*at).filter(|byte| byte.is_ascii_digit()) {
        value = value.wrapping_mul(10).wrapping_add(u32::from(byte & 0xf));
        *at += 1;
    }
    sx(value)
}

/// `'+pop'`: the room population list, `id count` pairs of decimal numbers.
fn population_list(c: &mut Cpu, api: u32, data: u64) -> R<()> {
    let field = tfind(c, data, KEY_Z)?;
    let list = string_value(c, field as u32, 0x200, KEY_EMPTY as u32);
    let list = list.text();
    let mut at = 0usize;
    if list.is_empty() {
        return Ok(());
    }
    loop {
        let id = digits(list, &mut at);
        if id == 0 {
            break;
        }
        if at < list.len() {
            at += 1;
        }
        let room = c.lw(api.wrapping_add(F_ROOM));
        let count = digits(list, &mut at);
        if at < list.len() {
            at += 1;
        }
        if id != room {
            call_wide(c, LOBBY_API_UPDATE_ROOM_COUNT, [sx(api), id, count])?;
        }
        if at >= list.len() {
            break;
        }
        edge(c, 0x003e_a3b0);
    }
    Ok(())
}

/// `'+roo'`: a room record added, replaced or removed.
fn room_record(c: &mut Cpu, api: u32, data: u64) -> R<()> {
    let id = number(c, data, KEY_I, u64::MAX)?;
    if (id as i64) < 0 {
        return Ok(());
    }
    let tables = c.lw(api.wrapping_add(F_TABLES));
    if tfind(c, data, KEY_N)? == 0 {
        let entry = call_wide(c, LOBBY_HASH_FIND_INT, [tables, id])?;
        if entry != 0 {
            let tables = c.lw(api.wrapping_add(F_TABLES));
            call_wide(c, LOBBY_HASH_DEL_INT, [tables, id])?;
            let list = c.lw(api.wrapping_add(F_TABLE_LIST0));
            let record = call_wide(c, LOBBY_LIST_REMOVE, [list, entry])?;
            call_wide(c, LOBBY_MEM_FREE, [record])?;
            or_events(c, api, 0x20);
        }
        or_events(c, api, 0x20);
        return Ok(());
    }
    let room = call_wide(c, LOBBY_MEM_ALLOC, [0x68])?;
    let at = room as u32;
    call_wide(c, MEMSET, [room, 0, 0x68])?;
    c.sw(at, id);
    text(c, data, KEY_N, at.wrapping_add(0x1c), 0x20)?;
    text(c, data, KEY_H, at.wrapping_add(0x3c), 0x20)?;
    let room_flags = flags(c, data, KEY_F, u64::MAX)?;
    c.sw(at.wrapping_add(8), room_flags);
    let addr = address(c, data, KEY_A)?;
    c.sw(at.wrapping_add(0x64), addr);
    let users = number(c, data, KEY_T, 0)?;
    c.sw(at.wrapping_add(0x10), users);
    let limit = number(c, data, KEY_L, 0)?;
    c.sw(at.wrapping_add(0xc), limit);
    let users = c.lw(at.wrapping_add(0x10));
    call_wide(c, SPRINTF, [sx(at.wrapping_add(0x14)), FMT_DEC, users])?;
    let room_flags = c.lw(at.wrapping_add(8));
    let flag_text = if room_flags & 0x10000 == 0 {
        KEY_YES
    } else {
        KEY_NO
    };
    call_wide(c, STRCPY, [sx(at.wrapping_add(0x18)), flag_text])?;
    c.sb(at.wrapping_add(0x5c), 0);
    let ping = number(c, data, KEY_P, u64::MAX)?;
    if ping == 0 {
        let dashes = c.lw(KEY_DASHES);
        c.sw(at.wrapping_add(0x5c), dashes);
    } else if (ping as i64) > 0 {
        call_wide(c, SPRINTF, [sx(at.wrapping_add(0x5c)), FMT_MS, ping])?;
    }
    let tables = c.lw(api.wrapping_add(F_TABLES));
    let id = c.lw(at);
    let entry = call_wide(c, LOBBY_HASH_FIND_INT, [tables, id])?;
    if entry == 0 {
        let list = c.lw(api.wrapping_add(F_TABLE_LIST0));
        let node = call_wide(c, LOBBY_LIST_ADD, [list, room])?;
        let tables = c.lw(api.wrapping_add(F_TABLES));
        let id = c.lw(at);
        call_wide(c, LOBBY_HASH_ADD_INT, [tables, id, node])?;
        or_events(c, api, 0x20);
        return Ok(());
    }
    let list = c.lw(api.wrapping_add(F_TABLE_LIST0));
    let old = call_wide(c, LOBBY_LIST_GET_DATA, [list, entry])?;
    if old != 0 {
        let first = c.lb((old as u32).wrapping_add(0x5c));
        if (48..58).contains(&(first as i64)) {
            call_wide(
                c,
                STRCPY,
                [
                    sx(at.wrapping_add(0x5c)),
                    sx((old as u32).wrapping_add(0x5c)),
                ],
            )?;
        }
    }
    call_wide(c, LOBBY_MEM_FREE, [old])?;
    let list = c.lw(api.wrapping_add(F_TABLE_LIST0));
    call_wide(c, LOBBY_LIST_UPDATE, [list, entry, room])?;
    or_events(c, api, 0x20);
    Ok(())
}

/// `'+usr'`: a user record added, replaced or removed, then the room population.
fn user_record(c: &mut Cpu, api: u32, data: u64) -> R<()> {
    let id = number(c, data, KEY_I, u64::MAX)?;
    if (id as i64) < 0 {
        return Ok(());
    }
    if tfind(c, data, KEY_N)? == 0 {
        let hash = c.lw(api.wrapping_add(F_USER_HASH));
        let entry = call_wide(c, LOBBY_HASH_FIND_INT, [hash, id])?;
        if entry != 0 {
            let hash = c.lw(api.wrapping_add(F_USER_HASH));
            call_wide(c, LOBBY_HASH_DEL_INT, [hash, id])?;
            let list = c.lw(api.wrapping_add(F_USER_LIST));
            let record = call_wide(c, LOBBY_LIST_REMOVE, [list, entry])?;
            call_wide(c, LOBBY_MEM_FREE, [record])?;
        }
    } else {
        let user = call_wide(c, LOBBY_MEM_ALLOC, [0x138])?;
        let at = user as u32;
        call_wide(c, MEMSET, [user, 0, 0x138])?;
        c.sw(at, id);
        text(c, data, KEY_N, at.wrapping_add(8), 0x20)?;
        let addr = address(c, data, KEY_A)?;
        c.sw(at.wrapping_add(0x30), addr);
        text(c, data, KEY_P, at.wrapping_add(0x28), 8)?;
        let user_flags = flags(c, data, KEY_F, 0)?;
        c.sw(at.wrapping_add(4), user_flags);
        text(c, data, KEY_S, at.wrapping_add(0x38), 0x80)?;
        let rank = number(c, data, KEY_R, 0)?;
        c.sw(at.wrapping_add(0x34), rank);
        text(c, data, KEY_X, at.wrapping_add(0xb8), 0x80)?;
        let hash = c.lw(api.wrapping_add(F_USER_HASH));
        let id = c.lw(at);
        let entry = call_wide(c, LOBBY_HASH_FIND_INT, [hash, id])?;
        let kept = if entry == 0 {
            let list = c.lw(api.wrapping_add(F_USER_LIST));
            let node = call_wide(c, LOBBY_LIST_ADD, [list, user])?;
            let hash = c.lw(api.wrapping_add(F_USER_HASH));
            let id = c.lw(at);
            call_wide(c, LOBBY_HASH_ADD_INT, [hash, id, node])?;
            at
        } else {
            let list = c.lw(api.wrapping_add(F_USER_LIST));
            let old = call_wide(c, LOBBY_LIST_GET_DATA, [list, entry])?;
            copy_qwords(c, old as u32, at, 0x138);
            let list = c.lw(api.wrapping_add(F_USER_LIST));
            call_wide(c, LOBBY_LIST_UPDATE, [list, entry, old])?;
            call_wide(c, LOBBY_MEM_FREE, [user])?;
            old as u32
        };
        let user_flags = c.lw(kept.wrapping_add(4));
        if user_flags & 0x20_0000 != 0 {
            c.sw(api.wrapping_add(F_USER_RI), user_flags);
        }
    }
    let users = number(c, data, KEY_T, 0)?;
    let room = c.lw(api.wrapping_add(F_ROOM));
    call_wide(c, LOBBY_API_UPDATE_ROOM_COUNT, [sx(api), room, users])?;
    or_events(c, api, 0x40);
    Ok(())
}

/// `'+rnk'`: a ranking entry added, replaced or removed, or the whole table cleared.
fn rank_record(c: &mut Cpu, api: u32, data: u64) -> R<()> {
    if number(c, data, KEY_D, 0)? == u64::MAX - 1 {
        drain_table(c, api, F_RANK_HASH, F_RANK_LIST, 0x003e_a7d8)?;
        or_events(c, api, 0x80);
        return Ok(());
    }
    let rank = call_wide(c, LOBBY_MEM_ALLOC, [0xa8])?;
    let at = rank as u32;
    c.sw(at.wrapping_add(4), 0);
    let name = at.wrapping_add(8);
    let score = number(c, data, KEY_A, 0)?;
    c.sw(at, score);
    text(c, data, KEY_N, name, 0x20)?;
    text(c, data, KEY_S, at.wrapping_add(0x28), 0x80)?;
    if (c.lw(at) as i64) >= 8192 {
        c.sw(at, 0x1fff);
    }
    let hash = c.lw(api.wrapping_add(F_RANK_HASH));
    let entry = call_wide(c, LOBBY_HASH_FIND_STR, [hash, sx(name)])?;
    if entry != 0 {
        if (c.lw(at) as i64) <= 0 {
            let hash = c.lw(api.wrapping_add(F_RANK_HASH));
            let node = call_wide(c, LOBBY_HASH_DEL_STR, [hash, sx(name)])?;
            let list = c.lw(api.wrapping_add(F_RANK_LIST));
            let record = call_wide(c, LOBBY_LIST_REMOVE, [list, node])?;
            call_wide(c, LOBBY_MEM_FREE, [record])?;
            call_wide(c, LOBBY_MEM_FREE, [rank])?;
        } else {
            let list = c.lw(api.wrapping_add(F_RANK_LIST));
            let old = call_wide(c, LOBBY_LIST_GET_DATA, [list, entry])?;
            copy_qwords(c, old as u32, at, 0xa8);
            let list = c.lw(api.wrapping_add(F_RANK_LIST));
            call_wide(c, LOBBY_LIST_UPDATE, [list, entry, old])?;
            call_wide(c, LOBBY_MEM_FREE, [rank])?;
        }
    } else if (c.lw(at) as i64) <= 0 {
        call_wide(c, LOBBY_MEM_FREE, [rank])?;
    } else {
        let list = c.lw(api.wrapping_add(F_RANK_LIST));
        let node = call_wide(c, LOBBY_LIST_ADD, [list, rank])?;
        let hash = c.lw(api.wrapping_add(F_RANK_HASH));
        call_wide(c, LOBBY_HASH_ADD_STR, [hash, sx(name), node])?;
    }
    or_events(c, api, 0x80);
    Ok(())
}

/// `'+snp'`: a snapshot entry added or replaced in the table of the selected channel.
fn snapshot_record(c: &mut Cpu, api: u32, data: u64) -> R<()> {
    const SLOT_SIZE: u32 = 0x14;
    let channel = c.lw(api.wrapping_add(F_CHAN));
    if !(4..8).contains(&(channel as i64)) {
        return Ok(());
    }
    let tables = api.wrapping_add(F_TABLES);
    let lists = api.wrapping_add(F_TABLE_LIST0);
    let slot = |channel: u64| (channel as u32).wrapping_mul(SLOT_SIZE);
    if c.lw(tables.wrapping_add(slot(channel))) == 0 {
        return Ok(());
    }
    let snapshot = call_wide(c, LOBBY_MEM_ALLOC, [0xa8])?;
    let at = snapshot as u32;
    let rank = number(c, data, KEY_R, 0)?;
    c.sw(at.wrapping_add(4), rank);
    let score = number(c, data, KEY_P, 0)?;
    c.sw(at, score);
    let name = at.wrapping_add(8);
    text(c, data, KEY_N, name, 0x20)?;
    text(c, data, KEY_S, at.wrapping_add(0x28), 0x80)?;
    if (c.lw(at) as i64) >= 8192 {
        c.sw(at, 0x1fff);
    }
    let channel = c.lw(api.wrapping_add(F_CHAN));
    let hash = c.lw(tables.wrapping_add(slot(channel)));
    let entry = call_wide(c, LOBBY_HASH_FIND_STR, [hash, sx(name)])?;
    if entry != 0 {
        let channel = c.lw(api.wrapping_add(F_CHAN));
        let list = c.lw(lists.wrapping_add(slot(channel)));
        let old = call_wide(c, LOBBY_LIST_GET_DATA, [list, entry])?;
        copy_qwords(c, old as u32, at, 0xa8);
        let channel = c.lw(api.wrapping_add(F_CHAN));
        let list = c.lw(lists.wrapping_add(slot(channel)));
        call_wide(c, LOBBY_LIST_UPDATE, [list, entry, old])?;
        call_wide(c, LOBBY_MEM_FREE, [snapshot])?;
    } else {
        let channel = c.lw(api.wrapping_add(F_CHAN));
        let slot_at = tables.wrapping_add(slot(channel));
        let list = c.lw(slot_at.wrapping_add(4));
        let node = call_wide(c, LOBBY_LIST_ADD, [list, snapshot])?;
        let hash = c.lw(slot_at);
        call_wide(c, LOBBY_HASH_ADD_STR, [hash, sx(name), node])?;
    }
    or_events(c, api, 0x80);
    Ok(())
}

/// `'move'`/`'room'`: the population of the room named by `lident`.
fn room_population(c: &mut Cpu, api: u32, message: &Message) -> R<()> {
    if message.code != 0 {
        return Ok(());
    }
    let room = number(c, message.data, KEY_LIDENT, u64::MAX)?;
    if (room as i64) >= 0 {
        let count = number(c, message.data, KEY_LCOUNT, 0)?;
        call_wide(c, LOBBY_API_UPDATE_ROOM_COUNT, [sx(api), room, count])?;
    }
    Ok(())
}

/// `'move'`: the player changed room.
fn moved_room(c: &mut Cpu, api: u32, data: u64) -> R<()> {
    let room = number(c, data, KEY_IDENT, 0)?;
    let count = number(c, data, KEY_COUNT, 0)?;
    if room != c.lw(api.wrapping_add(F_ROOM)) {
        enter_room(
            c,
            api,
            room,
            count,
            (data, KEY_NAME, 0x40),
            (data, KEY_FLAGS),
            0x003e_ada0,
        )?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_lobby_api_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_api_update(c, arg64(c, 0));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x003e_95c8, a_lobby_api_update, "LobbyApi_Update")];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::a_lobby_api_update;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map};
    use crate::difftest::{fill, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_ee_rt::Cpu;

    const GATE: u32 = DATA + 0x2810;
    const MAGIC: u32 = 0x5e21_0012;

    const CFG: u32 = DATA + 0x10000;
    const JOURNAL: u32 = DATA + 0x13000;
    const PAYLOAD: u32 = DATA + 0x13080;
    const STR_BUF: u32 = DATA + 0x14000;
    const API: u32 = DATA + 0x15000;
    const ALLOC: u32 = DATA + 0x20000;
    const NODES: u32 = DATA + 0x2c000;
    const CB_TARGET: u32 = DATA + 0x3a000;
    const POP_TARGET: u32 = DATA + 0x3a100;
    /// The ProtoAries socket the pump reads (`+8` pending, `+0xc` read, `+0x10` fill, `+0x14`
    /// size, `+0x18` buffer) and its receive buffer of `{ word0, word1, length, payload }`
    /// records, as the real `ProtoAriesPeek`/`ProtoAriesRecv` read them.
    const ARIES_REF: u32 = DATA + 0x16000;
    const RECV_BUF: u32 = DATA + 0x16100;
    /// The request queue `LobbyApi_PopRequest` takes from (nodes of `0x80` bytes).
    const POPQ: u32 = DATA + 0x17000;
    /// The text every `TagFieldFind` answer points into: the `'+pop'` list the real
    /// `TagFieldGetString` copies.
    const FIELD_TEXT: u32 = DATA + 0x1a000;
    /// What the sends carried (tag, code, length word and the text at the data pointer).
    const SENDS: u32 = DATA + 0x13400;

    const CFG_TICK: u32 = CFG + 0x00;
    const CFG_FIND_SALT: u32 = CFG + 0x04;
    const CFG_CNT_FIND: u32 = CFG + 0x10;
    const CFG_CNT_NUM: u32 = CFG + 0x14;
    const CFG_CNT_FLAGS: u32 = CFG + 0x18;
    const CFG_CNT_ADDR: u32 = CFG + 0x1c;
    const CFG_CNT_DATE: u32 = CFG + 0x20;
    const CFG_CNT_STR: u32 = CFG + 0x24;
    const CFG_CNT_SEND: u32 = CFG + 0x28;
    const CFG_CNT_ALLOC: u32 = CFG + 0x30;
    const CFG_CNT_HASHPOP: u32 = CFG + 0x34;
    const CFG_CNT_FINDINT: u32 = CFG + 0x38;
    const CFG_CNT_FINDSTR: u32 = CFG + 0x3c;
    const CFG_CNT_LISTGET: u32 = CFG + 0x40;
    const CFG_CNT_STATUS: u32 = CFG + 0x44;
    const CFG_CNT_LISTADD: u32 = CFG + 0x48;
    const CFG_CNT_LISTREM: u32 = CFG + 0x4c;
    const CFG_RECV_T0: u32 = CFG + 0x50;

    const CFG_NUM: u32 = CFG + 0x80;
    const CFG_FLAGS: u32 = CFG + 0xa0;
    const CFG_ADDR: u32 = CFG + 0xc0;
    const CFG_DATE: u32 = CFG + 0xe0;
    const CFG_STATUS: u32 = CFG + 0x100;

    const F_ARIES: u32 = 0x00;
    const F_STATE: u32 = 0x0c;
    const F_TICK: u32 = 0x10;
    const F_TICK2: u32 = 0x14;
    const F_SERVER_PING_B: u32 = 0x1c;
    const F_TABLES: u32 = 0x310;
    const F_TABLE_LIST0: u32 = 0x314;
    const F_USER_HASH: u32 = 0x324;
    const F_USER_LIST: u32 = 0x328;
    const F_RANK_HASH: u32 = 0x338;
    const F_RANK_LIST: u32 = 0x33c;
    const F_PEER_PORT: u32 = 0x3b0;
    const F_PEER_HOST: u32 = 0x3b4;
    const F_CHAN: u32 = 0x508;
    const F_CONNECT_WORD2: u32 = 0x50c;
    const F_CB: u32 = 0x514;
    const F_CB_ARG: u32 = 0x518;
    const F_MSG_CB: u32 = 0x51c;
    const F_MSG_ARG: u32 = 0x520;
    const F_TERM_CB: u32 = 0x52c;
    const F_TERM_ARG: u32 = 0x530;
    const F_PLAY_CB: u32 = 0x534;
    const F_PLAY_ARG: u32 = 0x538;
    const F_ROOM: u32 = 0x1b8;

    const TAG_ATDIR: u64 = 0x4064_6972;
    const TAG_SKEY: u64 = 0x736b_6579;
    const TAG_SELE: u64 = 0x7365_6c65;
    const TAG_AUTH: u64 = 0x6175_7468;
    const TAG_ACCT: u64 = 0x6163_6374;
    const TAG_SNAP: u64 = 0x736e_6170;
    const TAG_PERS: u64 = 0x7065_7273;
    const TAG_PSES: u64 = 0x2b73_6573;
    const TAG_PMSG: u64 = 0x2b6d_7367;
    const TAG_PWHO: u64 = 0x2b77_686f;
    const TAG_PROO: u64 = 0x2b72_6f6d;
    const TAG_PPOP: u64 = 0x2b70_6f70;
    const TAG_PUSR: u64 = 0x2b75_7372;
    const TAG_PRNK: u64 = 0x2b72_6e6b;
    const TAG_PSNP: u64 = 0x2b73_6e70;
    const TAG_MOVE: u64 = 0x6d6f_7665;
    const TAG_ROOM: u64 = 0x726f_6f6d;
    const TAG_PNG: u64 = 0x7e70_6e67;
    const TAG_CONN: u64 = 0x636f_6e6e;
    const TAG_TIME: u64 = 0x7469_6d65;
    const TAG_OFFL: u64 = 0x6f66_666c;
    const TAG_IDLE: u64 = 0x6964_6c65;
    const TAG_RDIR: u64 = 0x7264_6972;
    const TAG_TERM: u64 = 0x7465_726d;

    const TAGS: [u64; 20] = [
        TAG_PSES, TAG_PMSG, TAG_PWHO, TAG_PROO, TAG_PPOP, TAG_PUSR, TAG_PRNK, TAG_PSNP, TAG_MOVE,
        TAG_ROOM, TAG_SKEY, TAG_SELE, TAG_AUTH, TAG_ACCT, TAG_SNAP, TAG_PERS, TAG_PNG, TAG_CONN,
        TAG_TIME, TAG_OFFL,
    ];

    /// `TagFieldGetString` of a missing field with the empty default: an empty string.
    fn empty_default(c: &mut Cpu) {
        let dst = c.g[A1][0] as u32;
        c.bus.write8(dst, 0);
        c.g[V0][0] = 0;
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fn next_counter(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n.wrapping_add(1));
        n
    }

    gated_fakes! {
        fake_tick s14 OVERRIDE_003F5D88 f_003f5d88__generated |c| {
            let v = c.bus.read32(CFG_TICK);
            answer(c, sx(v));
        };
        fake_terminate s14 OVERRIDE_003E7F70 f_003e7f70__generated |c| answer(c, 0);
        fake_process_pings s14 OVERRIDE_003E7C40 f_003e7c40__generated |c| answer(c, 0);
        // The record producers the typed side folds into `TagRecord`: the old body runs the
        // real ones, their subtrees are not compared (their result is in the sent text).
        fake_strnzcpy s14 OVERRIDE_003EBB60 f_003ebb60__generated |c| {
            fakes::fold(c, ssx3_ee::s14::f_003ebb60__generated)
        };
        fake_set_number s14 OVERRIDE_003EBE40 f_003ebe40__generated |c| {
            fakes::fold(c, ssx3_ee::s14::f_003ebe40__generated)
        };
        fake_send s14 OVERRIDE_003F5910 f_003f5910__generated |c| {
            // Journal the whole send: the words and the text the data pointer holds.
            let n = next_counter(c, CFG_CNT_SEND) % 8;
            let at = SENDS + n * 0x120;
            c.bus.write64(at, c.g[T0][0]);
            c.bus.write64(at + 8, c.g[A1][0]);
            c.bus.write64(at + 0x10, c.g[A2][0]);
            let src = c.g[A3][0] as u32;
            for i in 0..0x100u32 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(at + 0x20 + i, b);
                if b == 0 {
                    break;
                }
            }
            answer(c, 0);
        };
        // The real body: the typed side reads the queue itself (`lobby_api_pop_request_value`),
        // `pop_map` leaves the old call (and its zeroing of the stack record) out.
        fake_pop_request s14 OVERRIDE_003E77F0 f_003e77f0__generated |c| {
            ssx3_ee::s14::f_003e77f0__generated(c)
        };
        fake_status s14 OVERRIDE_003F57C8 f_003f57c8__generated |c| {
            let n = next_counter(c, CFG_CNT_STATUS);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_STATUS + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_find s14 OVERRIDE_003EB6D8 f_003eb6d8__generated |c| {
            let n = next_counter(c, CFG_CNT_FIND);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 5) == 0 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1a000 + 4 * (n % 64)));
            }
        };
        fake_get_address s14 OVERRIDE_003ECFF8 f_003ecff8__generated |c| {
            let n = next_counter(c, CFG_CNT_ADDR);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_ADDR + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_get_number s14 OVERRIDE_003ECF30 f_003ecf30__generated |c| {
            let n = next_counter(c, CFG_CNT_NUM);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_NUM + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_get_string s14 OVERRIDE_003ED378 f_003ed378__generated |c| {
            // The `'+pop'` list (a 0x200-byte buffer) is read by the typed side itself.
            if c.g[A2][0] as u32 == 0x200 {
                if c.g[A0][0] as u32 == 0 {
                    fakes::fold(c, empty_default)
                } else {
                    fakes::fold(c, ssx3_ee::s14::f_003ed378__generated)
                }
            } else {
                let n = next_counter(c, CFG_CNT_STR);
                let salt = c.bus.read32(CFG_FIND_SALT);
                let dst = c.g[A1][0] as u32;
                let len = c.g[A2][0] as u32;
                let pat: &[u8] = match (n + salt) % 8 {
                    5 => &b"x"[..],
                    6 | 7 => &b""[..],
                    _ => &b"12 34 56 78"[..],
                };
                if len > 0 && dst != 0 {
                    let max = (len - 1).min(15) as usize;
                    let k = pat.len().min(max);
                    for i in 0..k {
                        c.bus.write8(dst + i as u32, pat[i]);
                    }
                    c.bus.write8(dst + k as u32, 0);
                }
                answer(c, 0);
            }
        };
        fake_unconnect s14 OVERRIDE_003F5738 f_003f5738__generated |c| answer(c, 0);
        fake_ping_server s14 OVERRIDE_003E9590 f_003e9590__generated |c| answer(c, 0);
        fake_debug_printf s14 OVERRIDE_003E76A8 f_003e76a8__generated |c| answer(c, 0);
        fake_connect s14 OVERRIDE_003F5638 f_003f5638__generated |c| answer(c, 0);
        fake_set_address s14 OVERRIDE_003EBFC8 f_003ebfc8__generated |c| {
            fakes::fold(c, ssx3_ee::s14::f_003ebfc8__generated)
        };
        fake_set_binary s14 OVERRIDE_003EC300 f_003ec300__generated |c| {
            fakes::fold(c, ssx3_ee::s14::f_003ec300__generated)
        };
        fake_decode_hex s14 OVERRIDE_003ED578 f_003ed578__generated |c| answer(c, 0);
        fake_get_flags s14 OVERRIDE_003ECFB0 f_003ecfb0__generated |c| {
            let n = next_counter(c, CFG_CNT_FLAGS);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_FLAGS + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_get_date s14 OVERRIDE_003EDB08 f_003edb08__generated |c| {
            let n = next_counter(c, CFG_CNT_DATE);
            let salt = c.bus.read32(CFG_FIND_SALT);
            let v = c.bus.read32(CFG_DATE + 4 * ((n + salt) % 8));
            answer(c, sx(v));
        };
        fake_update_room_count s14 OVERRIDE_003E7B00 f_003e7b00__generated |c| answer(c, 0);
        fake_list_remove s14 OVERRIDE_003EE480 f_003ee480__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTREM);
            answer(c, sx(DATA + 0x1b000 + 4 * (n % 32)));
        };
        fake_hash_pop_any s14 OVERRIDE_003EE9A0 f_003ee9a0__generated |c| {
            let n = next_counter(c, CFG_CNT_HASHPOP);
            if n % 3 == 2 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1c000 + 0x10 * (n % 8)));
            }
        };
        fake_hash_find_int s14 OVERRIDE_003EEEE8 f_003eeee8__generated |c| {
            let n = next_counter(c, CFG_CNT_FINDINT);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 5) == 0 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1d000 + 0x10 * (n % 16)));
            }
        };
        fake_list_get_data s14 OVERRIDE_003EE468 f_003ee468__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTGET);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 11) == 9 {
                answer(c, 0);
            } else {
                let idx = (n + salt) % 8;
                answer(c, sx(NODES + idx * 0x200));
            }
        };
        fake_list_update s14 OVERRIDE_003EE3E0 f_003ee3e0__generated |c| answer(c, 0);
        fake_list_add s14 OVERRIDE_003EE320 f_003ee320__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTADD);
            answer(c, sx(DATA + 0x1e000 + 4 * (n % 32)));
        };
        fake_hash_add_int s14 OVERRIDE_003EEDA0 f_003eeda0__generated |c| answer(c, 0);
        fake_hash_del_int s14 OVERRIDE_003EEF40 f_003eef40__generated |c| answer(c, 0);
        fake_hash_find_str s14 OVERRIDE_003EEC88 f_003eec88__generated |c| {
            let n = next_counter(c, CFG_CNT_FINDSTR);
            let salt = c.bus.read32(CFG_FIND_SALT);
            if (n.wrapping_add(salt) % 5) == 1 {
                answer(c, 0);
            } else {
                answer(c, sx(DATA + 0x1d400 + 0x10 * (n % 16)));
            }
        };
        fake_hash_add_str s14 OVERRIDE_003EEB30 f_003eeb30__generated |c| answer(c, 0);
        fake_hash_del_str s14 OVERRIDE_003EED08 f_003eed08__generated |c| {
            let n = next_counter(c, CFG_CNT_LISTREM);
            answer(c, sx(DATA + 0x1b400 + 4 * (n % 32)));
        };
        fake_sort_lists s14 OVERRIDE_003E7BA0 f_003e7ba0__generated |c| answer(c, 0);
        // The real receive (it steps the read cursor past the record; its own peek is the real
        // one below) and the real peek, which the typed side calls as a core.
        fake_recv s14 OVERRIDE_003F5C38 f_003f5c38__generated |c| {
            // Record the late lane the real body reads as its length cap (t0).
            c.bus.write64(CFG_RECV_T0, c.g[T0][0]);
            ssx3_ee::s14::f_003f5c38__generated(c)
        };
        fake_peek s14 OVERRIDE_003F5A70 f_003f5a70__generated |c| {
            fakes::fold(c, ssx3_ee::s14::f_003f5a70__generated)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let len = (c.g[A2][0] as u32).min(0x400);
            for i in 0..len {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, 0);
        };
        fake_alloc s06 OVERRIDE_002591E8 f_002591e8__generated |c| {
            let n = next_counter(c, CFG_CNT_ALLOC);
            answer(c, sx(ALLOC + 0x400 * (n % 12)));
        };
        fake_free s06 OVERRIDE_00259210 f_00259210__generated |c| answer(c, 0);
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            for i in 0..0x100u32 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
            }
            answer(c, 0);
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let dst = c.g[A0][0] as u32;
            c.bus.write8(dst, b'0');
            c.bus.write8(dst.wrapping_add(1), 0);
            answer(c, 0);
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x003e_95c8, 0);
        // The tag-key strings (`"time"`, ...) the real record producers of the old side read.
        crate::difftest::elf_image(c);
        c.pc = 0x003e_95c8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.g[A0][0] = sx(API);

        // Fixture data.
        fill(c, &mut r, CFG, 0x200 / 4);
        fill(c, &mut r, JOURNAL, 0x40 / 4);
        fill(c, &mut r, PAYLOAD, 0x80 / 4);
        fill(c, &mut r, STR_BUF, 0x40 / 4);
        fill(c, &mut r, API, 0x560 / 4);
        fill(c, &mut r, ALLOC, 0x4000 / 4);
        fill(c, &mut r, NODES, 0x1000 / 4);
        for i in 0..8u32 {
            let node = NODES + i * 0x200 + 0x5c;
            if i % 2 == 0 {
                c.bus.write8(node, b'1');
                c.bus.write8(node + 1, b'2');
                c.bus.write8(node + 2, 0);
            } else {
                c.bus.write8(node, b'x');
                c.bus.write8(node + 1, 0);
            }
        }
        for (i, b) in b"payload\0".iter().enumerate() {
            c.bus.write8(STR_BUF + i as u32, *b);
        }

        let tick = 10000 + (seed % 7) * 1000;
        put32(c, CFG_TICK, tick);
        put32(c, CFG_FIND_SALT, seed);
        for i in 0..8u32 {
            let j = ((i as usize) + (seed as usize)) % 8;
            put32(
                c,
                CFG_NUM + 4 * i,
                [0u32, 1, 0xffff_ffff, 2, 0x1fff, 0x2000, 0x64, 0xffff_fffe][j],
            );
            put32(
                c,
                CFG_FLAGS + 4 * i,
                [
                    0u32,
                    4,
                    0x10000,
                    0x200000,
                    0x10004,
                    0x20,
                    0xffff_ffff,
                    0x200004,
                ][j],
            );
            put32(
                c,
                CFG_ADDR + 4 * i,
                [0u32, PAYLOAD, 0, STR_BUF, 0x1234, 0, API, 0][j],
            );
            put32(
                c,
                CFG_DATE + 4 * i,
                [
                    0u32,
                    1,
                    0xffff_ffff,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x1234_5678,
                    0,
                    2,
                ][j],
            );
            put32(
                c,
                CFG_STATUS + 4 * i,
                [0u32, 1, 0xffff_ffff, 0x1234, 0, 42, 0x8000_0000, 7][j],
            );
        }
        for off in [
            CFG_CNT_FIND,
            CFG_CNT_NUM,
            CFG_CNT_FLAGS,
            CFG_CNT_ADDR,
            CFG_CNT_DATE,
            CFG_CNT_STR,
            CFG_CNT_SEND,
            CFG_CNT_ALLOC,
            CFG_CNT_HASHPOP,
            CFG_CNT_FINDINT,
            CFG_CNT_FINDSTR,
            CFG_CNT_LISTGET,
            CFG_CNT_STATUS,
            CFG_CNT_LISTADD,
            CFG_CNT_LISTREM,
        ] {
            put32(c, off, 0);
        }

        let state = match seed % 10 {
            0 | 9 => TAG_RDIR,
            1 | 8 => TAG_SKEY,
            2 => TAG_OFFL,
            3 => TAG_TERM,
            4 => TAG_IDLE,
            5 => TAG_CONN,
            6 => TAG_AUTH,
            _ => TAG_ACCT,
        };
        put32(c, API + F_STATE, state as u32);
        put32(c, API + F_ARIES, if seed % 13 == 0 { 0 } else { ARIES_REF });
        match seed % 6 {
            0 => {
                put32(c, API + F_TICK2, 0);
                put32(c, API + F_TICK, tick + 100);
            }
            1 => {
                put32(c, API + F_TICK2, tick.wrapping_sub(10000));
                put32(c, API + F_TICK, tick);
            }
            2 => {
                put32(c, API + F_TICK2, tick.wrapping_sub(100));
                put32(c, API + F_TICK, tick.wrapping_sub(5));
            }
            3 => {
                put32(c, API + F_TICK2, tick.wrapping_add(100));
                put32(c, API + F_TICK, tick.wrapping_add(50));
            }
            4 => {
                put32(c, API + F_TICK2, tick.wrapping_sub(6000));
                put32(c, API + F_TICK, tick.wrapping_sub(30000));
            }
            _ => {
                put32(c, API + F_TICK2, 0);
                put32(c, API + F_TICK, tick);
            }
        }
        put32(
            c,
            API + F_SERVER_PING_B,
            if seed % 4 == 0 { 0xffff_ffff } else { 0x1234 },
        );
        put32(c, API + F_TABLES, if seed % 7 == 0 { 0 } else { PAYLOAD });
        put32(c, API + F_TABLE_LIST0, NODES);
        put32(
            c,
            API + F_USER_HASH,
            if seed % 9 == 0 { 0 } else { PAYLOAD },
        );
        put32(c, API + F_USER_LIST, NODES);
        put32(
            c,
            API + F_RANK_HASH,
            if seed % 8 == 0 { 0 } else { PAYLOAD },
        );
        put32(c, API + F_RANK_LIST, NODES);
        let chan = [0u32, 1, 4, 5, 6, 7, 8, 3][(seed as usize) % 8];
        put32(c, API + F_CHAN, chan);
        put32(c, API + F_CONNECT_WORD2, (seed / 3) % 3);
        put32(c, API + F_ROOM, (seed / 2) % 4);
        put32(
            c,
            API + F_PEER_HOST,
            if seed % 2 == 0 { 0 } else { 0x0a00_0001 + seed },
        );
        put32(c, API + F_PEER_PORT, 7000 + (seed % 100));
        put32(c, API + F_CB, if seed % 2 == 0 { CB_TARGET } else { 0 });
        put32(c, API + F_CB_ARG, 0x1000 + seed);
        put32(
            c,
            API + F_MSG_CB,
            if seed % 3 == 0 { CB_TARGET + 0x10 } else { 0 },
        );
        put32(c, API + F_MSG_ARG, 0x2000 + seed);
        put32(
            c,
            API + F_TERM_CB,
            if seed % 4 == 1 { CB_TARGET + 0x20 } else { 0 },
        );
        put32(c, API + F_TERM_ARG, 0x3000 + seed);
        put32(
            c,
            API + F_PLAY_CB,
            if seed % 5 == 2 { CB_TARGET + 0x30 } else { 0 },
        );
        put32(c, API + F_PLAY_ARG, 0x4000 + seed);
        if (4..8).contains(&chan) && seed % 2 == 0 {
            let slot = API + F_TABLES + chan * 0x14;
            put32(c, slot, PAYLOAD);
            put32(c, slot + 4, NODES);
        }

        // The received messages, as records of the socket's receive buffer.
        let n_msgs = 3 + (seed % 4);
        let mut tags = Vec::new();
        let mut at = 0u32;
        for i in 0..n_msgs {
            let (tag, code, text): (u32, u32, &[u8]) = if state == TAG_RDIR && i == 0 {
                (TAG_ATDIR as u32, 0, b"payload\0")
            } else if seed % 5 == 0 && i == n_msgs - 1 {
                let code = if seed % 10 == 0 {
                    0xffff_ffffu32
                } else {
                    0xfefe_fefeu32
                };
                (0xffff_ffffu32, code, b"payload\0")
            } else if seed % 3 == 0 && i == 1 {
                (TAG_PNG as u32, 0u32, b"payload\0")
            } else {
                let tag = TAGS[((seed as usize) * 5 + (i as usize) * 7) % TAGS.len()] as u32;
                let code = match (seed + i) % 4 {
                    0 => 0u32,
                    1 => 1u32,
                    2 => 0xffff_ffffu32,
                    _ => 0xfefe_fefeu32,
                };
                (tag, code, if i % 2 == 0 { b"payload\0" } else { b"p\0" })
            };
            let record = RECV_BUF + at;
            for (k, word) in [tag, code, 12 + text.len() as u32].into_iter().enumerate() {
                for (b, byte) in word.to_be_bytes().into_iter().enumerate() {
                    c.bus.write8(record + 4 * k as u32 + b as u32, byte);
                }
            }
            for (b, byte) in text.iter().enumerate() {
                c.bus.write8(record + 12 + b as u32, *byte);
            }
            tags.push(tag);
            at += 12 + text.len() as u32;
        }
        put32(c, ARIES_REF, 0x1234 + seed);
        // A receive is pending: draining the buffer starts none.
        put32(c, ARIES_REF + 0x8, 1);
        put32(c, ARIES_REF + 0xc, 0);
        put32(c, ARIES_REF + 0x10, at);
        put32(c, ARIES_REF + 0x14, 0x400);
        put32(c, ARIES_REF + 0x18, RECV_BUF);

        // The request queue: none, one request for a message of the script, or two (the
        // second stays queued behind a head that does not match).
        let node = |k: u32| POPQ + 0x80 * k;
        let queue_head = match seed % 4 {
            0 => 0,
            1 | 2 => node(0),
            _ => node(1),
        };
        for k in 0..2u32 {
            let n = node(k);
            for off in (0..0x44u32).step_by(4) {
                put32(c, n + off, 0);
            }
            put32(c, n, 0x100 + k);
            put32(c, n + 4, tags[((seed + k) as usize) % tags.len()]);
            put32(
                c,
                n + 0x38,
                if (seed + k) % 3 == 0 {
                    0
                } else {
                    POP_TARGET + 4 * k
                },
            );
            put32(c, n + 0x3c, 0x5000 + seed + k);
            put32(c, n + 0x40, if k == 0 { node(1) } else { 0 });
        }
        put32(c, API + 0x53c, queue_head);

        // The text the field lookups point into: a `'+pop'` list of `id count` pairs.
        let list: &[u8] = match seed % 3 {
            0 => b"7 3 12 40 5 6 ",
            1 => b"12 34 56 78 ",
            _ => b"0 1 ",
        };
        for k in 0..0x180u32 {
            c.bus
                .write8(FIELD_TEXT + k, list[(k as usize) % list.len()]);
        }
        c.bus.write8(FIELD_TEXT + 0x180, 0);

        arm(c);
    }

    /// `LobbyApi_PopRequest` is a boundary of the old body only through its real run: its entry
    /// and the zeroing of the old stack record are left out (the typed side takes the request
    /// as a value and has neither).
    fn pop_map(c: &mut Cpu, call: &[u64; 7]) -> Map {
        let sp = c.g[SP][0] as u32;
        match call[0] as u32 {
            0x003e_77f0 => Map::Drop(0),
            0x0041_6210
                if (sp.wrapping_sub(0x1000)..sp.wrapping_add(0x100))
                    .contains(&(call[1] as u32)) =>
            {
                Map::Drop(0)
            }
            _ => Map::Keep,
        }
    }

    // Branches: a null transport; the connect deadline (extended, expired, kept); `offl`/`term`
    // leaving; the ping echo with and without a measured ping; the `@dir` response in `rdir`
    // with and without a host (the connect, its `addr` record, the early stop); the key request
    // (`-1`/`-1`) and its `skey` record; the key exchange with and without the terminate
    // callback; the not-authenticated drop; `auth`, `acct`, `snap`, `sele`, `pers`; `+ses` with
    // and without its callback; `+msg` with and without flags; `+who`, `+roo` (add, replace,
    // remove), `+pop` (three lists), `+usr`, `+rnk` (add, replace, remove, clear), `+snp`;
    // `move`/`room`; a popped request with and without a handler; the sort and the ping timer.
    // Not reached: the unaligned `PopRequest` copy (the typed side never has an out record), and
    // a `ProtoAriesPeek` that has to start a receive (a receive is always pending here).
    #[test]
    fn lobby_api_update_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003e95c8__generated,
            a_lobby_api_update,
            64,
            &|c, seed| setup(c, seed),
            pop_map,
            &[],
        );
    }
}
