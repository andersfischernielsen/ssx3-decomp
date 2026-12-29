//! `tagsunk_20` (dirtysock): the lobby manager's news/lookup/snapshot/stat request handlers
//! (`crates/ssx3-game/src/game/dirtysock/tagsunk.rs`), native (cluster n21, list
//! `list-n21-dirtysock-tagsunk-20`).
//!
//! The `LobbyMan` object, the queued `online_Event` objects/list nodes, the message records and the
//! `gp`-relative globals stay in guest RAM at their addresses and layouts, accessed through the
//! named offsets below. The calls that stay are made by address. The tag-field readers run
//! natively. Whole 64-bit incoming lanes that the old bodies forward (a `LobbyMan*`, a name
//! pointer, `START`/`RANGE` values, the `t0`/`t1` journaled lanes, the sign-extended `lw` values
//! passed on) are kept as `u64`.
//!
//! `LobbyMan_OnNewsReply` and `LobbyMan_OnLookupUserReply` read their reply into Rust values and
//! lend each text to the one call that copies it.
//!
//! Floats: none; the request timeout `20.0f` is the raw bit pattern `0x41a0_0000` moved through
//! `mtc1 f12` in the old bodies and kept as raw bits here. Not reproduced on purpose: cycle
//! charges, guest stack frames/register saves (a text or record a callee reads is lent to that
//! call alone, `scratch::lend`, at its old frame offset), the dead stack stores after each list
//! splice, the unreachable
//! placement-new `node + 8 == 0` skip branch (only for pointer `0xfffffff8`), and stale
//! argument registers for callees that ignore them. Kernel services: none (all calls are guest
//! functions).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::tags::{TagRecord, write_text};
use crate::tags_3::string_value;
use crate::tagsunk_2::{call_wide, send_direct, send_request};
use crate::tagsunk_17::{
    C_BX_STRING_CTOR_CSTR, GameStats, TEXT_SIZE, alloc_event, event_list, post_error,
    post_plain_event, queue_event, reply_field, reply_number, reply_status, reply_text, set_string,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const LOBBY_API_CREATE_LIST: u32 = 0x003e_85b0;
const LOBBY_API_DESTROY_LIST: u32 = 0x003e_8688;
const LOBBY_API_CANCEL_REQUEST: u32 = 0x003e_8d70;
const LOBBY_API_STATUS: u32 = 0x003e_8f08;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const STR_CASE_CMP: u32 = 0x0041_aa88;
const LOBBY_MAN_ON_RANK_LIST_CHANGED: u32 = 0x0025_9a60;
const LOBBY_MAN_SEND_SNAPSHOT: u32 = 0x0025_e420;
const LOBBY_MAN_GET_RANK_LIST_COUNT: u32 = 0x0025_f338;
const BUDDY_MAN_CONNECT: u32 = 0x0026_1248;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp + 0x238`: `BuddyMan_mBuddyMan`; `gp + 0x90`: a lobby channel/sequence source word.
const GP_BUDDY_MAN: u32 = 0x238;
const GP_LOBBY_WORD: u32 = 0x90;

/// `LobbyMan` fields (`0x00` state, `+0x0c` news-seen flag, `+0x40` last request handle,
/// `+0x44` lookup pending, `+0x4c`/`+0x80` buddy connect words, `+0x54` `LobbyApi*`, `+0xf0`
/// event list head, `+0xf8` current slot, `+0x100` status word, `+0x104` slot limits,
/// `+0x178` request handles, `+0x1ec` snapshot list handles).
const L_STATE: u32 = 0x00;
const L_NEWS_SEEN: u32 = 0x0c;
const L_LAST_HANDLE: u32 = 0x40;
const L_LOOKUP_PENDING: u32 = 0x44;
const L_PASSWORD: u32 = 0x4c;
const L_LOBBY_API: u32 = 0x54;
const L_PERSONA: u32 = 0x80;
const L_EVENT_HEAD: u32 = 0xf0;
const L_CURRENT_SLOT: u32 = 0xf8;
const L_STATUS: u32 = 0x100;
const L_SLOT_LIMIT: u32 = 0x104;
const L_REQUEST_HANDLES: u32 = 0x178;
const L_LIST_HANDLES: u32 = 0x1ec;

/// Allocation/type tags and request type/timeout constants.
const ALLOC_TAG_EVENT: u32 = 0x0048_0488;
const ALLOC_TAG_NODE: u32 = 0x0048_04a8;
const ALLOC_FLAGS: u32 = 0x2000_0000;
const VT_NEWS_EVENT: u32 = 0x0048_1210;
const VT_NET_EVENT_ERR: u32 = 0x0048_1290;
const VT_LOOKUP_EVENT: u32 = 0x0048_1190;
const KEY_PERS: u32 = 0x004a_3108;
const KEY_STAT: u32 = 0x004a_3128;
const KEY_START: u32 = 0x004a_3198;
const KEY_RANGE: u32 = 0x004a_31a0;
const KEY_SEQN: u32 = 0x004a_31a8;
const KEY_INDEX: u32 = 0x004a_3188;
const KEY_CHAN: u32 = 0x004a_3190;
const KEY_RANK: u32 = 0x004a_31c0;
const KEY_ADDR: u32 = 0x004a_2fa0;
const KEY_ROOM: u32 = 0x004a_31c8;
const KEY_BUDDY_NAME: u32 = 0x0048_0890;
const KEY_BUDDY_PORT: u32 = 0x0048_08a0;
const KEY_BUDDY_RES: u32 = 0x0048_08b0;
const KEY_BUDDY_TIMEOUT: u32 = 0x0048_08c0;
const PRODUCT: u32 = 0x0048_13a0;
const REQ_NEWS_TEXT: u32 = 0x6e65_7731;
const REQ_NEWS_CONNECT: u32 = 0x6e65_7730;
const EVENT_NEWS_TEXT: u32 = 0xe2;
const EVENT_NEWS_READY: u32 = 0x111;
const EVENT_LOOKUP: u32 = 0x10e;
const EVENT_LOOKUP_RECORD: u32 = 0xe3;
const EVENT_ERROR: u32 = 0x102;
const REQ_SLOT: u32 = 0x736c_6f74;
const LOOKUP_USER_CALLBACK: u32 = 0x0026_8e28;
const SNAPSHOT_CALLBACK: u32 = 0x0026_8e00;
const USER_STATS_CALLBACK: u32 = 0x0026_8e50;
const RANK_LIST_CALLBACK: u32 = 0x0026_8ae0;
const BUDDY_PORT_HINT: u32 = 0x0000_34c1;
const BUDDY_TIMEOUT_HINT: u32 = 0x000d_2f00;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `target` with whole 64-bit register lanes (`a0`..`a3`, `t0`..`t3`), zeroing unlisted
/// lanes, and return the callee's whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, lanes: &[u64]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, r) in REGS.into_iter().enumerate() {
        c.g[r][0] = lanes.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Splice a 12-byte list node in front of the saved `head` (`node[0] = head`,
/// `node[4] = head->next`, `head->next->[0] = node`, `head->next = node`), re-reading the list
/// link after each store as the old sequence did.
fn splice_node(c: &mut Cpu, node: u32, head: u32) {
    c.sw(node, head as u64);
    let next = c.lw(head.wrapping_add(4));
    c.sw(node.wrapping_add(4), next);
    let first = c.lw(head.wrapping_add(4)) as u32;
    c.sw(first, node as u64);
    c.sw(head.wrapping_add(4), node as u64);
}

// --- LobbyMan_OnNewsReply (0x0025e138). -------------------------------------------------------

/// `void LobbyMan_OnNewsReply(LobbyMan* self, sMessage* msg)` (0x25e138): report the news text, or
/// connect the buddy list to the server that the reply names.
pub fn lobby_man_on_news_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const NEWS_EVENT_SIZE: u32 = 0xc;
    wr32(c, this.wrapping_add(L_STATE), 1);
    let status = reply_status(c, msg);
    c.g[V0][0] = status;
    if status == REQ_NEWS_TEXT.into() {
        c.g[V0][0] = status & !0xffff;
        let event = alloc_event(c, NEWS_EVENT_SIZE)?;
        let text = rd32(c, msg.wrapping_add(0xc));
        wr32(c, event, EVENT_NEWS_TEXT);
        wr32(c, event.wrapping_add(4), VT_NEWS_EVENT);
        c.g[V0][0] = VT_NEWS_EVENT.into();
        gcall(c, C_BX_STRING_CTOR_CSTR, [event.wrapping_add(8), text])?;
        let head = event_list(c, this);
        queue_event(c, head, event)
    } else if status == REQ_NEWS_CONNECT.into() {
        let buddies = c.lw(gp(c, GP_BUDDY_MAN));
        wr32(c, this.wrapping_add(L_NEWS_SEEN), 1);
        if call_wide(c, BUDDY_MAN_IS_CONNECTED, [buddies])? == 0 {
            connect_buddies(c, this, msg)?;
        }
        post_plain_event(c, this, EVENT_NEWS_READY)
    } else {
        Ok(REQ_NEWS_CONNECT.into())
    }
}

// `BuddyMan_Connect` copies the server name without a limit of its own. Both texts are lent to
// it at their places in the old frame.
fn connect_buddies(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const FRAME: u32 = 0x280;
    const SERVER_AT: u32 = 0x20;
    const RESOURCE_AT: u32 = 0x120;
    const MESSAGE_TIMEOUT: u32 = 0xa4;
    let server = reply_text(c, msg, KEY_BUDDY_NAME);
    let port = reply_number(c, msg, KEY_BUDDY_PORT, BUDDY_PORT_HINT.into());
    let resource = reply_field(c, msg, KEY_BUDDY_RES);
    let resource = string_value(c, resource, TEXT_SIZE, PRODUCT);
    let timeout = reply_number(c, msg, KEY_BUDDY_TIMEOUT, BUDDY_TIMEOUT_HINT.into());
    let buddies = c.lw(gp(c, GP_BUDDY_MAN));
    c.sw((buddies as u32).wrapping_add(MESSAGE_TIMEOUT), timeout);
    let persona = c.lw(this.wrapping_add(L_PERSONA));
    let password = c.lw(this.wrapping_add(L_PASSWORD));
    lend(c, FRAME, |c, at| {
        let server_at = at.wrapping_add(SERVER_AT);
        let resource_at = at.wrapping_add(RESOURCE_AT);
        write_text(c, server_at, server.text());
        write_text(c, resource_at, resource.text());
        c.g[V0][0] = timeout;
        let args = [
            buddies,
            sx(server_at),
            port,
            persona,
            password,
            sx(resource_at),
        ];
        call_wide(c, BUDDY_MAN_CONNECT, args)
    })
}

// --- LobbyMan_RequestStatsPage (0x0025e348). --------------------------------------------------

/// `void LobbyMan_RequestStatsPage(LobbyMan* self, int slot)` (0x25e348): switch the stats slot,
/// release a stale handle, then either request a fresh snapshot (0..limit) or notify that the
/// rank list changed. Returns the last call's whole `v0` (or 0 when inactive).
pub fn lobby_man_request_stats_page(c: &mut Cpu, this_full: u64, slot: u32) -> R<u64> {
    let this = this_full as u32;
    let state = c.lw(this);
    if state == 0 {
        return Ok(0);
    }
    let prev_slot = c.lw(this.wrapping_add(L_CURRENT_SLOT));
    let lobby = c.lw(this.wrapping_add(L_LOBBY_API));
    wr32(c, this.wrapping_add(L_CURRENT_SLOT), slot);
    let status = call_full(c, LOBBY_API_STATUS, &[lobby, REQ_SLOT as u64])?;
    wr32(c, this.wrapping_add(L_STATUS), status as u32);
    let count = call_full(c, LOBBY_MAN_GET_RANK_LIST_COUNT, &[this_full])?;
    let slot_off = sx(slot.wrapping_shl(2));
    let limit_at = this
        .wrapping_add(slot_off as u32)
        .wrapping_add(L_SLOT_LIMIT);
    let limit = c.lw(limit_at);
    let below_limit = count < limit;
    let list_base = this.wrapping_add(L_LIST_HANDLES);
    if below_limit {
        let cur_slot = rd32(c, this.wrapping_add(L_CURRENT_SLOT));
        let list_at = list_base.wrapping_add(cur_slot.wrapping_shl(2));
        let handle = c.lw(list_at);
        if handle != 0 {
            let lobby_now = c.lw(this.wrapping_add(L_LOBBY_API));
            call_full(c, LOBBY_API_DESTROY_LIST, &[lobby_now, 4, handle])?;
            let cur_slot = rd32(c, this.wrapping_add(L_CURRENT_SLOT));
            let list_at = list_base.wrapping_add(cur_slot.wrapping_shl(2));
            wr32(c, list_at, 0);
        }
        let v = call_full(c, LOBBY_MAN_SEND_SNAPSHOT, &[this_full, 0, 0x64, prev_slot])?;
        Ok(v)
    } else {
        let v = call_full(c, LOBBY_MAN_ON_RANK_LIST_CHANGED, &[this_full, 0])?;
        Ok(v)
    }
}

// --- LobbyMan_SendSnapshot (0x0025e420). -------------------------------------------------------

/// `int LobbyMan_SendSnapshot(LobbyMan* self, int start, int range, int previous)` (0x25e420).
/// Ask for part of a rank list, while the lobby is up. The current slot gets its list on first
/// use, and the request replaces the one of slot `previous`. Returns the slot's byte offset.
pub fn lobby_man_send_snapshot(
    c: &mut Cpu,
    this: u64,
    start: u64,
    range: u64,
    previous: u32,
) -> R<u64> {
    // The record is lent to the send at the bottom of the old frame.
    const FRAME: u32 = 0x160;
    const RECORD_SIZE: u32 = 0x100;
    // The rank list has the fifth list type of the lobby API.
    const RANK_LIST: u64 = 4;
    // The channel in the record is this many past the current one.
    const RANK_CHANNEL: u32 = 4;
    let lobby = this as u32;
    let slot_at =
        |base: u32, slot: u32| lobby.wrapping_add(base).wrapping_add(slot.wrapping_shl(2));
    if rd32(c, lobby.wrapping_add(L_STATE)) == 0 {
        return Ok(0);
    }
    let current = lobby.wrapping_add(L_CURRENT_SLOT);
    let slot = rd32(c, current);
    let list = slot_at(L_LIST_HANDLES, slot);
    if rd32(c, list) == 0 {
        c.g[V0][0] = sx(list);
        let api = c.lw(lobby.wrapping_add(L_LOBBY_API));
        let args = [api, RANK_LIST, sx(RANK_LIST_CALLBACK), this];
        let created = call_wide(c, LOBBY_API_CREATE_LIST, args)?;
        let slot = rd32(c, current);
        wr32(c, slot_at(L_LIST_HANDLES, slot), created as u32);
    }
    let mut record = TagRecord::new(RECORD_SIZE);
    let slot = c.lw(current);
    record.set_number(c, KEY_INDEX.into(), slot)?;
    let channel = rd32(c, gp(c, GP_LOBBY_WORD)).wrapping_add(RANK_CHANNEL);
    record.set_number(c, KEY_CHAN.into(), sx(channel))?;
    record.set_number(c, KEY_START.into(), start)?;
    record.set_number(c, KEY_RANGE.into(), range)?;
    let slot = c.lw(current);
    c.g[V0][0] = record.set_number(c, KEY_SEQN.into(), slot)?;
    let api = c.lw(lobby.wrapping_add(L_LOBBY_API));
    let request = c.lw(slot_at(L_REQUEST_HANDLES, previous));
    call_wide(c, LOBBY_API_CANCEL_REQUEST, [api, request])?;
    let state = rd32(c, lobby.wrapping_add(L_STATE));
    lend(c, FRAME, |c, at| {
        send_request(
            c,
            this,
            at,
            &record,
            state,
            u32::from_be_bytes(*b"snap"),
            SNAPSHOT_CALLBACK,
        )
    })?;
    let slot = rd32(c, current);
    let sent = rd32(c, lobby.wrapping_add(L_LAST_HANDLE));
    wr32(c, slot_at(L_REQUEST_HANDLES, slot), sent);
    Ok(sx(slot.wrapping_shl(2)))
}

// --- LobbyMan_OnSnapshotReply (0x0025e590). ---------------------------------------------------

/// `void LobbyMan_OnSnapshotReply(LobbyMan* self, Msg* msg)` (0x25e590): on success store
/// `START + RANGE` at `self + 0x104 + 4*SEQN`; on an error reply queue a 0x102 message carrying
/// the code. Returns the last call's `v0` (or the list head on the error path).
pub fn lobby_man_on_snapshot_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    let err = c.lw(msg.wrapping_add(8));
    if err == 0 {
        let rec = c.lw(msg.wrapping_add(0xc));
        let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_START as u64])?;
        let start = call_full(c, TAG_FIELD_GET_NUMBER, &[tag, 0])?;
        let rec = c.lw(msg.wrapping_add(0xc));
        let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_SEQN as u64])?;
        let seqn = call_full(c, TAG_FIELD_GET_NUMBER, &[tag, 0])?;
        let rec = c.lw(msg.wrapping_add(0xc));
        let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_RANGE as u64])?;
        let range = call_full(c, TAG_FIELD_GET_NUMBER, &[tag, 0])?;
        let seq_off = sx((seqn as u32).wrapping_shl(2));
        let sum = sx((start as u32).wrapping_add(range as u32));
        let at = this.wrapping_add(seq_off as u32);
        wr32(c, at.wrapping_add(L_SLOT_LIMIT), sum as u32);
        Ok(range)
    } else {
        let out = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            &[0xc, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
        )?;
        let out32 = out as u32;
        let head = c.lw(this.wrapping_add(L_EVENT_HEAD));
        wr32(c, out32, EVENT_ERROR);
        wr32(c, out32.wrapping_add(4), VT_NET_EVENT_ERR);
        wr32(c, out32.wrapping_add(8), err as u32);
        let node = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            &[0xc, ALLOC_TAG_NODE as u64, ALLOC_FLAGS as u64, 0],
        )?;
        let node32 = node as u32;
        let probe = node32.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, out32);
        }
        splice_node(c, node32, head as u32);
        Ok(sx(head as u32))
    }
}

// --- LobbyMan_LookupUser (0x0025e6d0). ---------------------------------------------------------

/// `int LobbyMan_LookupUser(LobbyMan* self, const char* name)` (0x25e6d0).
/// Look a player up, while the lobby is up. One's own name is answered at once with an event.
pub fn lobby_man_lookup_user(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    // The record is lent to the send at its place in the old frame.
    const FRAME: u32 = 0x160;
    const RECORD: u32 = 0x20;
    const RECORD_SIZE: u32 = 0x100;
    let lobby = this as u32;
    let state = c.lw(lobby.wrapping_add(L_STATE));
    if state == 0 {
        return Ok(0);
    }
    c.g[V0][0] = state;
    let persona = c.lw(lobby.wrapping_add(L_PERSONA));
    if call_wide(c, STR_CASE_CMP, [persona, name])? == 0 {
        return post_plain_event(c, lobby, EVENT_LOOKUP);
    }
    let mut record = TagRecord::new(RECORD_SIZE);
    c.g[V0][0] = record.set_string(c, KEY_PERS.into(), name)?;
    wr32(c, lobby.wrapping_add(L_LOOKUP_PENDING), 1);
    let state = rd32(c, lobby.wrapping_add(L_STATE));
    lend(c, FRAME, |c, at| {
        send_request(
            c,
            this,
            at.wrapping_add(RECORD),
            &record,
            state,
            u32::from_be_bytes(*b"user"),
            LOOKUP_USER_CALLBACK,
        )
    })
}

// --- LobbyMan_OnLookupUserReply (0x0025e7f0). -------------------------------------------------

/// `void LobbyMan_OnLookupUserReply(LobbyMan* self, sMessage* msg)` (0x25e7f0): report where a
/// player is and how well it does.
pub fn lobby_man_on_lookup_user_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    // Each text is lent to the string constructor that copies it, at its old frame offset.
    const FRAME: u32 = 0x3e0;
    const ROOM_AT: u32 = 0x100;
    const EVENT_SIZE: u32 = 0x2c;
    const NOT_SENT: u32 = u32::MAX;
    wr32(c, this.wrapping_add(L_LOOKUP_PENDING), 0);
    let status = reply_status(c, msg);
    if status != 0 {
        return post_error(c, this, status);
    }
    let name = reply_text(c, msg, KEY_PERS);
    let text = reply_text(c, msg, KEY_STAT);
    let stats = GameStats::from_text(c, text.text());
    let rank = reply_number(c, msg, KEY_RANK, u64::MAX);
    let address = reply_number(c, msg, KEY_ADDR, 0);
    let online = address as i64 > 0;
    let room = reply_text(c, msg, KEY_ROOM);
    c.g[V0][0] = room.result;
    let event = alloc_event(c, EVENT_SIZE)?;
    wr32(c, event.wrapping_add(4), VT_LOOKUP_EVENT);
    wr32(c, event, EVENT_LOOKUP_RECORD);
    c.g[V0][0] = EVENT_LOOKUP_RECORD.into();
    lend(c, FRAME, |c, sp| -> R<()> {
        let string = event.wrapping_add(8);
        set_string(c, C_BX_STRING_CTOR_CSTR, string, sp, name.text())?;
        let string = event.wrapping_add(0xc);
        let at = sp.wrapping_add(ROOM_AT);
        set_string(c, C_BX_STRING_CTOR_CSTR, string, at, room.text())
    })?;
    wr32(c, event.wrapping_add(0x10), online.into());
    c.sw(event.wrapping_add(0x14), address);
    let head = event_list(c, this);
    for (field, value) in [
        (0x18, rank as u32),
        (0x1c, stats.wins),
        (0x20, stats.games),
        (0x24, stats.disconnects),
        (0x28, NOT_SENT),
    ] {
        wr32(c, event.wrapping_add(field), value);
    }
    c.g[V0][0] = head;
    queue_event(c, head, event)
}

// --- LobbyMan_QueryUserStats (0x0025eaa0). -----------------------------------------------------

/// `int LobbyMan_QueryUserStats(LobbyMan* self, const char* name)` (0x25eaa0).
/// Ask for a player's online record, whatever the lobby's state.
pub fn lobby_man_query_user_stats(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    // The record is lent at the bottom of the old frame.
    const FRAME: u32 = 0x120;
    let mut record = TagRecord::new(0x100);
    c.g[V0][0] = record.set_string(c, KEY_PERS.into(), name)?;
    let command = u32::from_be_bytes(*b"onln");
    lend(c, FRAME, |c, at| {
        send_direct(c, this, at, &record, command, USER_STATS_CALLBACK, this)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_request_stats_page(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_request_stats_page(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_snapshot_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_snapshot_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_send_snapshot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_send_snapshot(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg(c, 3));
    done_u64(c, ra, r);
}

fn a_lobby_man_lookup_user(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_lookup_user(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_query_user_stats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_query_user_stats(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_news_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_news_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_lookup_user_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_lookup_user_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_e138,
        a_lobby_man_on_news_reply,
        "LobbyMan_OnNewsReply",
    ),
    (
        0x0025_e7f0,
        a_lobby_man_on_lookup_user_reply,
        "LobbyMan_OnLookupUserReply",
    ),
    (
        0x0025_e348,
        a_lobby_man_request_stats_page,
        "LobbyMan_RequestStatsPage",
    ),
    (
        0x0025_e590,
        a_lobby_man_on_snapshot_reply,
        "LobbyMan_OnSnapshotReply",
    ),
    (
        0x0025_e420,
        a_lobby_man_send_snapshot,
        "LobbyMan_SendSnapshot",
    ),
    (0x0025_e6d0, a_lobby_man_lookup_user, "LobbyMan_LookupUser"),
    (
        0x0025_eaa0,
        a_lobby_man_query_user_stats,
        "LobbyMan_QueryUserStats",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_20`).
    const GATE: u32 = DATA + 0x2a20;
    const MAGIC: u32 = 0x5e21_0033;

    // Private fixture/journals: DATA + 0x10000 .. 0x40000.
    const CFG: u32 = DATA + 0x10000;
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_SCRIPT: u32 = 0x10; // 8 u32
    const CFG_NUM_CNT: u32 = 0x30;
    const CFG_NUM_SCRIPT: u32 = 0x38; // 8 u64
    const CFG_STATUS_RET: u32 = 0x7c;
    const CFG_RANK_COUNT: u32 = 0x80;
    const CFG_SNAPSHOT_RET: u32 = 0x90;
    const CFG_RANKCHG_RET: u32 = 0xa0;

    const JOURNAL: u32 = DATA + 0x10200;
    const J_SEND_T0: u32 = 0x00;
    const J_CONNECT_T0: u32 = 0x08;
    const J_CONNECT_T1: u32 = 0x10;
    const J_ADD_T0: u32 = 0x18;

    const SELF: u32 = DATA + 0x11000;
    const MSG: u32 = DATA + 0x11200;
    const HEAD: u32 = DATA + 0x11400;
    const LOBBY_API_OBJ: u32 = DATA + 0x11600;
    const OUT_MSG: u32 = DATA + 0x12000;
    const NODE: u32 = DATA + 0x12200;
    const RECORD: u32 = DATA + 0x13000;
    const TAG_TOKEN: u32 = DATA + 0x30000;

    const E_STATS_PAGE: u32 = 0x0025_e348;
    const E_SNAPSHOT_REPLY: u32 = 0x0025_e590;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn begin(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, CFG + CFG_ALLOC_CNT, 0);
        put32(c, CFG + CFG_NUM_CNT, 0);
        put64(c, JOURNAL + J_SEND_T0, 0);
        put64(c, JOURNAL + J_CONNECT_T0, 0);
        put64(c, JOURNAL + J_CONNECT_T1, 0);
        put64(c, JOURNAL + J_ADD_T0, 0);
        arm(c);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ea_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_ALLOC_CNT);
        c.bus.write32(CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
        let v = c.bus.read32(CFG + CFG_ALLOC_SCRIPT + 4 * (n % 8));
        answer(c, sx(v));
    }

    fn fake_tag_find(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_find),
                ssx3_ee::s14::f_003eb6d8__generated,
            );
        }
        answer(c, sx(TAG_TOKEN));
    }

    fn fake_tag_get_number(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_get_number),
                ssx3_ee::s14::f_003ecf30__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_NUM_CNT);
        c.bus.write32(CFG + CFG_NUM_CNT, n.wrapping_add(1));
        let v = c.bus.read64(CFG + CFG_NUM_SCRIPT + 8 * (n % 8));
        answer(c, v);
    }

    fn fake_lobby_api_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_api_status),
                ssx3_ee::s14::f_003e8f08__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_STATUS_RET);
        answer(c, sx(v));
    }

    fn fake_lobby_api_destroy_list(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_api_destroy_list),
                ssx3_ee::s14::f_003e8688__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_lobby_man_get_rank_list_count(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_man_get_rank_list_count),
                ssx3_ee::s06::f_0025f338__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_RANK_COUNT);
        answer(c, v);
    }

    fn fake_lobby_man_on_rank_list_changed(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_man_on_rank_list_changed),
                ssx3_ee::s06::f_00259a60__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_RANKCHG_RET);
        answer(c, v);
    }

    fn fake_lobby_man_send_snapshot(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_man_send_snapshot),
                ssx3_ee::s06::f_0025e420__generated,
            );
        }
        let v = c.bus.read64(CFG + CFG_SNAPSHOT_RET);
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_ea_alloc,
            prev_cell(fake_ea_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EB6D8),
            fake_tag_find,
            prev_cell(fake_tag_find),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ECF30),
            fake_tag_get_number,
            prev_cell(fake_tag_get_number),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E8F08),
            fake_lobby_api_status,
            prev_cell(fake_lobby_api_status),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E8688),
            fake_lobby_api_destroy_list,
            prev_cell(fake_lobby_api_destroy_list),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025F338),
            fake_lobby_man_get_rank_list_count,
            prev_cell(fake_lobby_man_get_rank_list_count),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_00259A60),
            fake_lobby_man_on_rank_list_changed,
            prev_cell(fake_lobby_man_on_rank_list_changed),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025E420),
            fake_lobby_man_send_snapshot,
            prev_cell(fake_lobby_man_send_snapshot),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- LobbyMan_RequestStatsPage boundary. ---------------------------------------------------
    // Reached branches (96 seeds; inactive every 8th, then below/limit x stale-handle x slot/prev):
    // - inactive (`*self == 0`) early return;
    // - active below-limit path with a stale list handle destroyed (LOBBY_API_DESTROY_LIST) and
    //   cleared, and without a handle;
    // - active rank-list-changed path (count >= limit: equal, smaller low word with high word set,
    //   and u64::MAX);
    // - slot and previous-slot indices 0..2 selecting different limit/handle words; status word
    //   stored at self+0x100; full 64-bit `this` lane (with/without high bits) forwarded.

    #[test]
    fn lobby_man_request_stats_page_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025e348__generated,
            a_lobby_man_request_stats_page,
            96,
            &|c, seed| {
                begin(c, seed, E_STATS_PAGE);
                let inactive = seed % 8 == 0;
                let variant = seed / 8;
                let slot = (seed / 4) % 3;
                let prev_slot = (seed / 2) % 3;
                let below = variant % 2 == 0;
                let has_handle = (variant / 2) % 2 == 1;
                put32(c, SELF + L_STATE, if inactive { 0 } else { 1 });
                put32(c, SELF + L_LOBBY_API, LOBBY_API_OBJ);
                put32(c, SELF + L_CURRENT_SLOT, prev_slot);
                put32(c, SELF + L_STATUS, 0xabcd_ef01);
                let (count, limit) = if below {
                    (1u64, 0x100 + variant as u32)
                } else {
                    match (variant / 4) % 3 {
                        0 => (0x0000_0001_0000_0005u64, 0x100u32),
                        1 => (0x10u64, 0x10u32),
                        _ => (u64::MAX, 0x100u32),
                    }
                };
                put64(c, CFG + CFG_RANK_COUNT, count);
                put32(c, SELF + L_SLOT_LIMIT + 4 * slot, limit);
                for i in 0..4u32 {
                    put32(c, SELF + L_LIST_HANDLES + 4 * i, 0);
                    put32(c, SELF + L_REQUEST_HANDLES + 4 * i, 0x100 + i);
                }
                if has_handle {
                    put32(c, SELF + L_LIST_HANDLES + 4 * slot, DATA + 0x16200);
                }
                put32(c, CFG + CFG_STATUS_RET, 0x1234_0000 + seed);
                put64(c, CFG + CFG_SNAPSHOT_RET, variant as u64 + 0x2000);
                put64(c, CFG + CFG_RANKCHG_RET, variant as u64 + 0x3000);
                let hi = if seed % 2 == 0 {
                    0u64
                } else {
                    0x8000_0000_0000_0000u64
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = slot as u64;
            },
        );
    }

    // --- LobbyMan_OnSnapshotReply boundary. ----------------------------------------------------
    // Reached branches (48 seeds, alternating error code):
    // - success: three TagFieldFind/TagFieldGetNumber pairs (START/SEQN/RANGE), full 64-bit
    //   script values with low-word-only sum and shift, store at self+0x104+4*SEQN;
    // - error: 0x102 message allocation, node allocation, splice into self+0xf0 list.
    //   Not reached: `node+8 == 0`.

    #[test]
    fn lobby_man_on_snapshot_reply_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025e590__generated,
            a_lobby_man_on_snapshot_reply,
            48,
            &|c, seed| {
                begin(c, seed, E_SNAPSHOT_REPLY);
                let is_error = seed % 2 == 1;
                let variant = seed / 2;
                put32(c, SELF + L_STATE, 0);
                put32(c, SELF + L_EVENT_HEAD, HEAD);
                put32(c, HEAD, 0);
                put32(c, HEAD + 4, HEAD);
                put32(c, MSG + 0xc, RECORD);
                put32(c, CFG + CFG_ALLOC_SCRIPT, OUT_MSG);
                put32(c, CFG + CFG_ALLOC_SCRIPT + 4, NODE);
                if is_error {
                    put32(c, MSG + 8, 1 + (variant % 7) * 0x1000);
                } else {
                    put32(c, MSG + 8, 0);
                    let hi = if variant % 2 == 0 {
                        0u64
                    } else {
                        0xdead_beef_0000_0000u64
                    };
                    let start = hi | (10 + (variant % 9) as u64);
                    let seqn = hi | (variant % 4) as u64;
                    let range = if variant % 3 == 0 {
                        0xffff_ffff_0000_0000u64 | (20 + (variant % 7) as u64)
                    } else {
                        20 + (variant % 7) as u64
                    };
                    put64(c, CFG + CFG_NUM_SCRIPT, start);
                    put64(c, CFG + CFG_NUM_SCRIPT + 8, seqn);
                    put64(c, CFG + CFG_NUM_SCRIPT + 0x10, range);
                    for i in 0..4u32 {
                        put32(c, SELF + L_SLOT_LIMIT + 4 * i, 0x5a5a_0000 + i + seed);
                    }
                }
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
            },
        );
    }
}

// The requests, with the shared fixture.
#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        LOBBY, NAMES, answer, boundary, interrupt, name, poke, put32, setup,
    };

    // With and without a list for the slot, which each call changes. The numbers have both signs
    // and upper halves.
    #[test]
    fn lobby_man_send_snapshot_boundary() {
        const NUMBERS: [u64; 7] = [
            0,
            1,
            0xffff_ffff_ffff_ffff,
            0x1_0000_0000,
            0xffff_ffff,
            0x7fff_ffff,
            1200,
        ];
        const N: u32 = NUMBERS.len() as u32;
        const NORMAL: u32 = N * N + 2;
        const CALLS: u32 = 3;
        boundary(
            s06::f_0025e420__generated,
            a_lobby_man_send_snapshot,
            NORMAL + 2 * CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_e420, 0x100);
                c.g[A1][0] = NUMBERS[(seed % N) as usize];
                c.g[A2][0] = NUMBERS[(seed / N % N) as usize];
                c.g[A3][0] = 0x1234_5678_0000_0000 | u64::from(seed % 5);
                put32(
                    c,
                    crate::difftest::GAME_GP + GP_LOBBY_WORD,
                    seed.wrapping_sub(6),
                );
                put32(c, LOBBY + L_CURRENT_SLOT, seed % 7);
                put32(c, LOBBY + L_LIST_HANDLES + 4 * (seed % 7), seed / 2 % 2);
                for i in 0..3 {
                    // The high bit is lost in the slot's offset, but not in the record.
                    let slot = (seed + 3 + 5 * i) % 29 | (seed % 2) << 30;
                    poke(c, i, LOBBY + L_CURRENT_SLOT, slot);
                    poke(c, i, LOBBY + L_LOBBY_API, 0x8000_0010 + i);
                    poke(c, i, LOBBY + L_LAST_HANDLE, 0x8000_0020 + i);
                    poke(c, i, LOBBY + L_STATE, 0x8000_0030 + i);
                }
                match seed.checked_sub(NORMAL - 2) {
                    None => {}
                    Some(case @ 0..=1) => put32(c, LOBBY + L_STATE, case * 0x1_0000),
                    Some(_) => {
                        put32(c, LOBBY + L_LIST_HANDLES + 4 * (seed % 7), 0);
                        interrupt(c, seed - NORMAL, CALLS);
                    }
                }
            },
        );
    }

    // One's own name and others. The comparison leaves another state for the request. The field that
    // marks the lookup is stored apart from it.
    #[test]
    fn lobby_man_lookup_user_boundary() {
        const NORMAL: u32 = 2 * NAMES + 2;
        const OWN_CALLS: u32 = 3;
        const OTHER_CALLS: u32 = 2;
        boundary(
            s06::f_0025e6d0__generated,
            a_lobby_man_lookup_user,
            NORMAL + 2 * OWN_CALLS + 2 * OTHER_CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_e6d0, 0x100);
                c.g[A1][0] = name(c, seed, 0, 0x100);
                put32(c, LOBBY + L_PERSONA, 0x8765_4320);
                put32(c, LOBBY + L_LOOKUP_PENDING, 7);
                poke(c, 0, LOBBY + L_STATE, 0x8000_0002);
                answer(
                    c,
                    0,
                    if seed / NAMES == 0 {
                        0
                    } else {
                        1 << (seed % 64)
                    },
                );
                match seed.checked_sub(2 * NAMES) {
                    None => {}
                    Some(case @ 0..=1) => put32(c, LOBBY + L_STATE, case * 0x1_0000),
                    Some(_) => {
                        let n = seed - NORMAL;
                        if let Some(n) = n.checked_sub(2 * OWN_CALLS) {
                            answer(c, 0, 1 << 32);
                            interrupt(c, n, OTHER_CALLS);
                        } else {
                            answer(c, 0, 0);
                            interrupt(c, n, OWN_CALLS);
                        }
                    }
                }
            },
        );
    }

    #[test]
    fn lobby_man_query_user_stats_boundary() {
        boundary(
            s06::f_0025eaa0__generated,
            a_lobby_man_query_user_stats,
            NAMES + 3,
            &|c, seed| {
                setup(c, seed, 0x0025_eaa0, 0x100);
                c.g[A1][0] = name(c, seed, 0, 0x100);
                match seed.checked_sub(NAMES) {
                    None => {}
                    Some(0) => put32(c, LOBBY + L_STATE, 0),
                    Some(n) => {
                        c.g[A1][0] = name(c, 2, 0, 0x100);
                        interrupt(c, n - 1, 1);
                    }
                }
            },
        );
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;
    use crate::difftest::GAME_GP;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        INFO, LIST_HEAD, LOBBY, OLD_LIST, ROOM, ROUNDS, VALUES, answer, boundary, interrupt, poke,
        put32, reply, value,
    };

    // The news text, both ways to be connected, and every kind of server, resource, port and
    // timeout for a list that is not.
    #[test]
    fn lobby_man_on_news_reply_boundary() {
        const NUMBERS: [Option<&[u8]>; 5] = [
            None,
            Some(b"0"),
            Some(b"13505"),
            Some(b"-1"),
            Some(b"$deadbeef"),
        ];
        const CALLS: u32 = 4;
        // With a text, or connected already.
        const SHORT_CALLS: u32 = 3;
        const SERVERS: u32 = 5 * VALUES;
        const OTHERS: [(u32, u64); 6] = [
            (REQ_NEWS_TEXT, 0),
            (REQ_NEWS_CONNECT, 1),
            (REQ_NEWS_CONNECT, 1 << 32),
            (0, 0),
            (0x6e65_7732, 0),
            (0x8000_0000, 0),
        ];
        const NORMAL: u32 = SERVERS + OTHERS.len() as u32;
        boundary(
            s06::f_0025e138__generated,
            a_lobby_man_on_news_reply,
            NORMAL + ROUNDS * CALLS + 2 * ROUNDS * SHORT_CALLS,
            &|c, seed| {
                let server = value(seed, 0x100);
                let resource = value(seed + seed / VALUES, 0x100);
                let fields = [
                    ("BUDDYSERVERNAME", server.as_deref()),
                    ("BUDDYPORT", NUMBERS[seed as usize % 5]),
                    ("BUDDYRESOURCE", resource.as_deref()),
                    ("BUDDYMSGTIMEOUT", NUMBERS[seed as usize / 5 % 5]),
                ];
                let (status, connected) = match seed.checked_sub(SERVERS) {
                    Some(n) if seed < NORMAL => OTHERS[n as usize],
                    Some(_) if seed >= NORMAL + ROUNDS * CALLS => {
                        OTHERS[((seed - NORMAL - ROUNDS * CALLS) / (ROUNDS * SHORT_CALLS)) as usize]
                    }
                    _ => (REQ_NEWS_CONNECT, 0),
                };
                reply(c, seed, 0x0025_e138, status, &fields);
                put32(c, GAME_GP + GP_BUDDY_MAN, ROOM);
                if status == REQ_NEWS_CONNECT {
                    answer(c, 0, connected);
                    // The manager and the names are read once the list is known to be down.
                    poke(c, 0, GAME_GP + GP_BUDDY_MAN, ROOM + 0x100);
                    poke(c, 0, LOBBY + L_PERSONA, 0x8765_4321);
                    poke(c, 0, LOBBY + L_PASSWORD, 0x8765_1234);
                } else {
                    let record = c.bus.read32(INFO + 0xc);
                    poke(c, 0, INFO + 0xc, record + 5);
                    poke(c, 1, LIST_HEAD, OLD_LIST);
                }
                if let Some(n) = seed.checked_sub(NORMAL) {
                    match n.checked_sub(ROUNDS * CALLS) {
                        None => interrupt(c, n, CALLS),
                        Some(n) => interrupt(c, n % (ROUNDS * SHORT_CALLS), SHORT_CALLS),
                    }
                }
            },
        );
    }

    // Every kind of name, room and record, players on and off line, and errors.
    #[test]
    fn lobby_man_on_lookup_user_reply_boundary() {
        const RECORDS: [Option<&[u8]>; 5] = [
            // Words that nobody uses are read as well, up to the sixteenth.
            Some(b"10,11,12,13,14,15,16,17,18,19,1a,1b,1c,1d,1e,1f,20"),
            Some(b"1,2,3,4,5,6,7,8"),
            Some(b"0,0,-1,2,ffffffff,1,80000000"),
            Some(b"0,0,1"),
            Some(b""),
        ];
        const RANKS: [Option<&[u8]>; 3] = [None, Some(b"12"), Some(b"-2")];
        const ADDRESSES: [Option<&[u8]>; 6] = [
            None,
            Some(b"0"),
            Some(b"1"),
            Some(b"2147483647"),
            Some(b"-1"),
            Some(b"$80000000"),
        ];
        const NORMAL: u32 = 60;
        const CALLS: u32 = 4;
        const FAILED: u32 = NORMAL + ROUNDS * CALLS;
        boundary(
            s06::f_0025e7f0__generated,
            a_lobby_man_on_lookup_user_reply,
            FAILED + ROUNDS * 2 + 2,
            &|c, seed| {
                let n = seed as usize;
                let name = value(seed, 0x100);
                let mut room = value(seed + seed / VALUES, 0x100);
                if seed >= NORMAL {
                    // Its length may be taken for the event's address.
                    room = Some(b"room 101".to_vec());
                }
                let fields = [
                    ("PERS", name.as_deref()),
                    ("STAT", RECORDS[n % 5]),
                    ("RANK", RANKS[n % 3]),
                    ("ADDR", ADDRESSES[n % 6]),
                    ("ROOM", room.as_deref()),
                ];
                let status = if seed < FAILED { 0 } else { 0x8000_0003 };
                reply(c, seed, 0x0025_e7f0, status, &fields);
                // The game data the reply's readers need: the tag tables, the field names, the
                // record's template "l*" (0x4a2f30) and the hex digit tables of its numbers and
                // escapes (0x4961c0, 0x4962c0).
                crate::tags::tests::write_tag_tables(c);
                for (at, key) in [
                    (KEY_PERS, "PERS"),
                    (KEY_STAT, "STAT"),
                    (KEY_RANK, "RANK"),
                    (KEY_ADDR, "ADDR"),
                    (KEY_ROOM, "ROOM"),
                ] {
                    crate::difftest::put_c_str(c, at, key);
                }
                crate::difftest::put_c_str(c, 0x004a_2f30, "l*");
                for i in 0..256u32 {
                    let digit = (i as u8 as char).to_digit(16).unwrap_or(0);
                    c.bus.write8(0x0049_61c0 + i, (digit as u8) << 4);
                    c.bus.write8(0x0049_62c0 + i, digit as u8);
                }
                poke(c, 0, INFO + 8, 0x7788_99aa);
                if status == 0 {
                    poke(c, 2, LIST_HEAD, OLD_LIST);
                }
                match (seed.checked_sub(NORMAL), seed.checked_sub(FAILED)) {
                    (_, Some(n)) if n < ROUNDS * 2 => interrupt(c, n, 2),
                    (Some(n), None) => interrupt(c, n, CALLS),
                    _ => {}
                }
            },
        );
    }
}
