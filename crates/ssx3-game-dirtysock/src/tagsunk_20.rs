//! `tagsunk_20` (dirtysock): the lobby manager's news/lookup/snapshot/stat request handlers
//! (`crates/ssx3-game/src/game/dirtysock/tagsunk.rs`), native (cluster n21, list
//! `list-n21-dirtysock-tagsunk-20`).
//!
//! The `LobbyMan` object, the queued `online_Event` objects/list nodes, the message records and
//! the `gp`-relative globals stay in guest RAM at their addresses and layouts, accessed through
//! the named offsets below. Calls to every function outside this file stay `call_full` by
//! address (same-unit `LobbyMan_SendSnapshot`/`LobbyMan_GetRankListCount`/... included) so the
//! call logs match the generated twins'. Whole 64-bit incoming lanes that the old bodies forward
//! (a `LobbyMan*`, a name pointer, `START`/`RANGE` values, the `t0`/`t1` journaled lanes, the
//! sign-extended `lw` values passed on) are kept as `u64`.
//!
//! Held under Rule 4 (the old register-level bodies stay installed, not in `TYPED`; their typed
//! bodies and boundary tests are kept here for the record):
//! - `LobbyMan_OnNewsReply` (0x25e138): the legacy `TagFieldGetString` calls (0x3ed378) write the
//!   0x100-byte name buffer at `frame+0x20` and the 0x100-byte resource buffer at `frame+0x120`;
//!   both legacy-written buffers are passed as `a1`/`t1` to legacy `BuddyMan_Connect` (0x261248).
//! - `LobbyMan_SendSnapshot` (0x25e420): the typed body only clears `sb(frame, 0)` and the rest of
//!   the 0x100-byte `'snap'` record at `frame+0` is built across five legacy `TagFieldSetNumber`
//!   (0x3ebe40) calls and then passed as `a3` to legacy `LobbyMan_SendRequest` (0x25b608).
//! - `LobbyMan_LookupUser` (0x25e6d0): the legacy `TagFieldSetString` (0x3ec180) writes the
//!   0x100-byte `'user'` record at `frame+0x20`, which is then passed as `a3` to legacy
//!   `LobbyMan_SendRequest` (0x25b608).
//! - `LobbyMan_OnLookupUserReply` (0x25e7f0): legacy `TagFieldGetString` fills the buffers at
//!   `frame+0`, `frame+0x100` and `frame+0x220`; legacy `TagFieldGetBinary` fills the 0x40-byte
//!   stat record at `frame+0x320` and typed code reads its words at `frame+0x328`, `frame+0x32c`,
//!   `frame+0x330` and `frame+0x338` back into the 0xe3 message at `out+0x18..0x28`; the
//!   `frame+0` and `frame+0x100` buffers are passed across calls to `cBXString_ctor_cstr`
//!   (0x3182d8).
//! - `LobbyMan_QueryUserStats` (0x25eaa0): legacy `TagFieldSetString` writes the 0x100-byte
//!   `'onln'` record at `frame+0`, which is then passed as `a2` to legacy `LobbyApi_AddRequest`
//!   (0x3e8b10).
//!
//! Floats: none; the request timeout `20.0f` is the raw bit pattern `0x41a0_0000` moved through
//! `mtc1 f12` in the old bodies and kept as raw bits here. Not reproduced on purpose: cycle
//! charges, guest stack frames/register saves (apart from the scratch frames whose old offsets
//! are passed to legacy callees), the dead stack stores after each list splice, the unreachable
//! placement-new `node + 8 == 0` skip branch (only for pointer `0xfffffff8`), and stale
//! argument registers for callees that ignore them. Kernel services: none (all calls are guest
//! functions).

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const C_BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const LOBBY_API_ADD_REQUEST: u32 = 0x003e_8b10;
const LOBBY_API_CREATE_LIST: u32 = 0x003e_85b0;
const LOBBY_API_DESTROY_LIST: u32 = 0x003e_8688;
const LOBBY_API_CANCEL_REQUEST: u32 = 0x003e_8d70;
const LOBBY_API_STATUS: u32 = 0x003e_8f08;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_SET_NUMBER: u32 = 0x003e_be40;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
const TAG_FIELD_GET_BINARY: u32 = 0x003e_d678;
const STR_CASE_CMP: u32 = 0x0041_aa88;
const LOBBY_MAN_ON_RANK_LIST_CHANGED: u32 = 0x0025_9a60;
const LOBBY_MAN_SEND_REQUEST: u32 = 0x0025_b608;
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
#[cfg(test)]
const L_STATE: u32 = 0x00;
const L_NEWS_SEEN: u32 = 0x0c;
const L_LAST_HANDLE: u32 = 0x40;
const L_LOOKUP_PENDING: u32 = 0x44;
const L_CONNECT_A: u32 = 0x4c;
const L_LOBBY_API: u32 = 0x54;
const L_CONNECT_B: u32 = 0x80;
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
const VT_NET_EVENT: u32 = 0x0048_12b0;
const VT_NET_EVENT_ERR: u32 = 0x0048_1290;
const VT_LOOKUP_EVENT: u32 = 0x0048_1190;
const DEFAULT_TEXT: u32 = 0x004a_2f40;
const STAT_BINARY_FORMAT: u32 = 0x004a_2f30;
const KEY_NAME: u32 = 0x004a_3108;
const KEY_STAT: u32 = 0x004a_3128;
const KEY_START: u32 = 0x004a_3198;
const KEY_RANGE: u32 = 0x004a_31a0;
const KEY_SEQN: u32 = 0x004a_31a8;
const KEY_TAG_A: u32 = 0x004a_3188;
const KEY_TAG_B: u32 = 0x004a_3190;
const KEY_RANK: u32 = 0x004a_31c0;
const KEY_ADDR: u32 = 0x004a_2fa0;
const KEY_ONLINE: u32 = 0x004a_31c8;
const KEY_BUDDY_NAME: u32 = 0x0048_0890;
const KEY_BUDDY_PORT: u32 = 0x0048_08a0;
const KEY_BUDDY_RES: u32 = 0x0048_08b0;
const KEY_BUDDY_TIMEOUT: u32 = 0x0048_08c0;
const KEY_BUDDY_FMT: u32 = 0x0048_13a0;
const REQ_NEWS_TEXT: u32 = 0x6e65_7731;
const REQ_NEWS_CONNECT: u32 = 0x6e65_7730;
const EVENT_NEWS_TEXT: u32 = 0xe2;
const EVENT_NEWS_READY: u32 = 0x111;
const EVENT_LOOKUP: u32 = 0x10e;
const EVENT_LOOKUP_RECORD: u32 = 0xe3;
const EVENT_ERROR: u32 = 0x102;
const REQ_SLOT: u32 = 0x736c_6f74;
const REQ_USER: u32 = 0x7573_6572;
const REQ_SNAP: u32 = 0x736e_6170;
const REQ_ONLN: u32 = 0x6f6e_6c6e;
const REQ_USER_TAG: u32 = 0x0026_8e28;
const REQ_SNAP_TAG: u32 = 0x0026_8e00;
const REQ_ONLN_TAG: u32 = 0x0026_8e50;
const CREATE_LIST_PARAM: u32 = 0x0026_8ae0;
const TIMEOUT_20_BITS: u32 = 0x41a0_0000;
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// and left lowered when it unwinds, as the old prologue/epilogue pair did.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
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

// --- LobbyMan_OnNewsReply (0x0025e138), held under Rule 4. ------------------------------------

/// `void LobbyMan_OnNewsReply(LobbyMan* self, Msg* msg)` (0x25e138): mark the lobby active; on
/// "new1" queue a 0xe2 message carrying the news text; on "new0" connect the buddy manager when
/// it is not connected (its BUDDYMSGTIMEOUT goes to manager+0xa4) and queue a 0x111 message;
/// other codes return immediately. Held under Rule 4: legacy `TagFieldGetString` fills the
/// `frame+0x20` and `frame+0x120` buffers that are passed to legacy `BuddyMan_Connect`.
pub fn lobby_man_on_news_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    with_stack(c, 0x280, |c, frame| {
        wr32(c, this, 1);
        let code = c.lw(msg.wrapping_add(8));
        if code == REQ_NEWS_TEXT as u64 {
            let out = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                &[0xc, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let out32 = out as u32;
            let rec = c.lw(msg.wrapping_add(0xc));
            wr32(c, out32, EVENT_NEWS_TEXT);
            wr32(c, out32.wrapping_add(4), VT_NEWS_EVENT);
            call_full(c, C_BX_STRING_CTOR_CSTR, &[sx(out32.wrapping_add(8)), rec])?;
            let head = c.lw(this.wrapping_add(L_EVENT_HEAD));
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
        } else if code == REQ_NEWS_CONNECT as u64 {
            let buddy = c.lw(gp(c, GP_BUDDY_MAN));
            wr32(c, this.wrapping_add(L_NEWS_SEEN), 1);
            let connected = call_full(c, BUDDY_MAN_IS_CONNECTED, &[buddy])?;
            if connected == 0 {
                let rec = c.lw(msg.wrapping_add(0xc));
                let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_BUDDY_NAME as u64])?;
                let name_buf = frame.wrapping_add(0x20);
                call_full(
                    c,
                    TAG_FIELD_GET_STRING,
                    &[tag, sx(name_buf), 0x100, DEFAULT_TEXT as u64],
                )?;
                let rec = c.lw(msg.wrapping_add(0xc));
                let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_BUDDY_PORT as u64])?;
                let port = call_full(c, TAG_FIELD_GET_NUMBER, &[tag, BUDDY_PORT_HINT as u64])?;
                let rec = c.lw(msg.wrapping_add(0xc));
                let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_BUDDY_RES as u64])?;
                let res_buf = frame.wrapping_add(0x120);
                call_full(
                    c,
                    TAG_FIELD_GET_STRING,
                    &[tag, sx(res_buf), 0x100, KEY_BUDDY_FMT as u64],
                )?;
                let rec = c.lw(msg.wrapping_add(0xc));
                let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_BUDDY_TIMEOUT as u64])?;
                let timeout =
                    call_full(c, TAG_FIELD_GET_NUMBER, &[tag, BUDDY_TIMEOUT_HINT as u64])?;
                let buddy = c.lw(gp(c, GP_BUDDY_MAN));
                wr32(c, (buddy as u32).wrapping_add(0xa4), timeout as u32);
                let a3 = c.lw(this.wrapping_add(L_CONNECT_B));
                let t0 = c.lw(this.wrapping_add(L_CONNECT_A));
                call_full(
                    c,
                    BUDDY_MAN_CONNECT,
                    &[buddy, sx(name_buf), port, a3, t0, sx(res_buf)],
                )?;
            }
            let out = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                &[8, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let out32 = out as u32;
            let head = c.lw(this.wrapping_add(L_EVENT_HEAD));
            wr32(c, out32, EVENT_NEWS_READY);
            wr32(c, out32.wrapping_add(4), VT_NET_EVENT);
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
        } else {
            Ok(REQ_NEWS_CONNECT as u64)
        }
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

// --- LobbyMan_SendSnapshot (0x0025e420), held under Rule 4. -----------------------------------

/// `void LobbyMan_SendSnapshot(LobbyMan* self, int start, int range, int prev)` (0x25e420):
/// when active, create the current slot's list on first use, build the 0x100-byte `'snap'` tag
/// record with five legacy `TagFieldSetNumber` calls, cancel the previous slot's request, send
/// the new request and record its handle for the current slot. Held under Rule 4: the record
/// built across the legacy `TagFieldSetNumber` calls is passed to legacy `LobbyMan_SendRequest`.
pub fn lobby_man_send_snapshot(
    c: &mut Cpu,
    this_full: u64,
    start_full: u64,
    range_full: u64,
    prev: u32,
) -> R<u64> {
    with_stack(c, 0x160, |c, frame| {
        let this = this_full as u32;
        let active = c.lw(this);
        if active == 0 {
            return Ok(0);
        }
        let list_base = this.wrapping_add(L_LIST_HANDLES);
        let slot0 = rd32(c, this.wrapping_add(L_CURRENT_SLOT));
        let list_at = list_base.wrapping_add(slot0.wrapping_shl(2));
        let handle = c.lw(list_at);
        let slot_lane;
        if handle != 0 {
            slot_lane = c.lw(this.wrapping_add(L_CURRENT_SLOT));
        } else {
            let lobby = c.lw(this.wrapping_add(L_LOBBY_API));
            let created = call_full(
                c,
                LOBBY_API_CREATE_LIST,
                &[lobby, 4, sx(CREATE_LIST_PARAM), this_full],
            )?;
            let slot_now = rd32(c, this.wrapping_add(L_CURRENT_SLOT));
            let list_at = list_base.wrapping_add(slot_now.wrapping_shl(2));
            wr32(c, list_at, created as u32);
            slot_lane = c.lw(this.wrapping_add(L_CURRENT_SLOT));
        }
        let buf = frame;
        c.sb(buf, 0);
        call_full(
            c,
            TAG_FIELD_SET_NUMBER,
            &[sx(buf), 0x100, KEY_TAG_A as u64, slot_lane],
        )?;
        let chan_src = c.lw(gp(c, GP_LOBBY_WORD));
        let chan = sx((chan_src as u32).wrapping_add(4));
        call_full(
            c,
            TAG_FIELD_SET_NUMBER,
            &[sx(buf), 0x100, KEY_TAG_B as u64, chan],
        )?;
        call_full(
            c,
            TAG_FIELD_SET_NUMBER,
            &[sx(buf), 0x100, KEY_START as u64, start_full],
        )?;
        call_full(
            c,
            TAG_FIELD_SET_NUMBER,
            &[sx(buf), 0x100, KEY_RANGE as u64, range_full],
        )?;
        let slot_lane2 = c.lw(this.wrapping_add(L_CURRENT_SLOT));
        call_full(
            c,
            TAG_FIELD_SET_NUMBER,
            &[sx(buf), 0x100, KEY_SEQN as u64, slot_lane2],
        )?;
        let cancel_at = this
            .wrapping_add(L_REQUEST_HANDLES)
            .wrapping_add(prev.wrapping_shl(2));
        let old_handle = c.lw(cancel_at);
        let lobby = c.lw(this.wrapping_add(L_LOBBY_API));
        call_full(c, LOBBY_API_CANCEL_REQUEST, &[lobby, old_handle])?;
        let state = c.lw(this);
        c.f[12] = TIMEOUT_20_BITS;
        call_full(
            c,
            LOBBY_MAN_SEND_REQUEST,
            &[
                this_full,
                state,
                REQ_SNAP as u64,
                sx(buf),
                REQ_SNAP_TAG as u64,
            ],
        )?;
        let slot_now = rd32(c, this.wrapping_add(L_CURRENT_SLOT));
        let new_handle = rd32(c, this.wrapping_add(L_LAST_HANDLE));
        let store_at = this
            .wrapping_add(L_REQUEST_HANDLES)
            .wrapping_add(slot_now.wrapping_shl(2));
        wr32(c, store_at, new_handle);
        Ok(sx(slot_now.wrapping_shl(2)))
    })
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

// --- LobbyMan_LookupUser (0x0025e6d0), held under Rule 4. -------------------------------------

/// `void LobbyMan_LookupUser(LobbyMan* self, char* name)` (0x25e6d0): a name equal
/// (`strcasecmp`, 0x41aa88) to the persona name at `self + 0x80` posts a 0x10e notice; any other
/// name is tagged into the 0x100-byte `'user'` record at `frame+0x20`, sent as a "user" request
/// with the 20 s timeout, and marked pending at `self+0x44`. Held under Rule 4: legacy
/// `TagFieldSetString` fills the record passed to legacy `LobbyMan_SendRequest`.
pub fn lobby_man_lookup_user(c: &mut Cpu, this_full: u64, name_full: u64) -> R<u64> {
    with_stack(c, 0x160, |c, frame| {
        let this = this_full as u32;
        let state = c.lw(this);
        if state == 0 {
            return Ok(0);
        }
        let persona = c.lw(this.wrapping_add(L_CONNECT_B));
        let equal = call_full(c, STR_CASE_CMP, &[persona, name_full])?;
        if equal == 0 {
            let out = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                &[8, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let out32 = out as u32;
            let head = c.lw(this.wrapping_add(L_EVENT_HEAD));
            wr32(c, out32, EVENT_LOOKUP);
            wr32(c, out32.wrapping_add(4), VT_NET_EVENT);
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
        } else {
            let buf = frame.wrapping_add(0x20);
            c.sb(buf, 0);
            call_full(
                c,
                TAG_FIELD_SET_STRING,
                &[sx(buf), 0x100, KEY_NAME as u64, name_full],
            )?;
            wr32(c, this.wrapping_add(L_LOOKUP_PENDING), 1);
            let state_now = c.lw(this);
            c.f[12] = TIMEOUT_20_BITS;
            let v = call_full(
                c,
                LOBBY_MAN_SEND_REQUEST,
                &[
                    this_full,
                    state_now,
                    REQ_USER as u64,
                    sx(buf),
                    REQ_USER_TAG as u64,
                ],
            )?;
            Ok(v)
        }
    })
}

// --- LobbyMan_OnLookupUserReply (0x0025e7f0), held under Rule 4. ------------------------------

/// `void LobbyMan_OnLookupUserReply(LobbyMan* self, Msg* msg)` (0x25e7f0): clear the pending
/// flag; a successful reply builds the 0xe3 record message (name, text, online/count and the
/// five-word stat record) on the event list at `self+0xf0`; an error code builds a bare 0x102
/// message. Held under Rule 4: legacy `TagFieldGetString` fills the buffers at `frame+0`,
/// `frame+0x100`, `frame+0x220`, legacy `TagFieldGetBinary` fills the stat record at
/// `frame+0x320` whose words are read back into the message, and the string buffers are passed
/// to legacy `cBXString_ctor_cstr`.
pub fn lobby_man_on_lookup_user_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    with_stack(c, 0x3e0, |c, frame| {
        wr32(c, this.wrapping_add(L_LOOKUP_PENDING), 0);
        let err = c.lw(msg.wrapping_add(8));
        if err == 0 {
            let rec = c.lw(msg.wrapping_add(0xc));
            let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_NAME as u64])?;
            let buf0 = frame;
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                &[tag, sx(buf0), 0x100, DEFAULT_TEXT as u64],
            )?;
            let rec = c.lw(msg.wrapping_add(0xc));
            let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_STAT as u64])?;
            let stat_text = frame.wrapping_add(0x220);
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                &[tag, sx(stat_text), 0x100, DEFAULT_TEXT as u64],
            )?;
            let stats = frame.wrapping_add(0x320);
            call_full(
                c,
                TAG_FIELD_GET_BINARY,
                &[sx(stat_text), sx(stats), 0x40, STAT_BINARY_FORMAT as u64],
            )?;
            let st2 = c.lw(frame.wrapping_add(0x328));
            let st3 = c.lw(frame.wrapping_add(0x32c));
            let st4 = c.lw(frame.wrapping_add(0x330));
            let st6 = c.lw(frame.wrapping_add(0x338));
            let sum = sx((st2 as u32).wrapping_add(st3 as u32));
            let sum = sx((sum as u32).wrapping_add(st4 as u32));
            let rec = c.lw(msg.wrapping_add(0xc));
            let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_RANK as u64])?;
            let rec_id = call_full(c, TAG_FIELD_GET_NUMBER, &[tag, u64::MAX])?;
            let rec = c.lw(msg.wrapping_add(0xc));
            let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_ADDR as u64])?;
            let count = call_full(c, TAG_FIELD_GET_NUMBER, &[tag, 0])?;
            let rec = c.lw(msg.wrapping_add(0xc));
            let tag = call_full(c, TAG_FIELD_FIND, &[rec, KEY_ONLINE as u64])?;
            let online: u64 = if (count as i64) > 0 { 1 } else { 0 };
            let text = frame.wrapping_add(0x100);
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                &[tag, sx(text), 0x100, DEFAULT_TEXT as u64],
            )?;
            let out = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                &[0x2c, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let out32 = out as u32;
            wr32(c, out32, EVENT_LOOKUP_RECORD);
            wr32(c, out32.wrapping_add(4), VT_LOOKUP_EVENT);
            call_full(
                c,
                C_BX_STRING_CTOR_CSTR,
                &[sx(out32.wrapping_add(8)), sx(buf0)],
            )?;
            call_full(
                c,
                C_BX_STRING_CTOR_CSTR,
                &[sx(out32.wrapping_add(0xc)), sx(text)],
            )?;
            wr32(c, out32.wrapping_add(0x10), online as u32);
            wr32(c, out32.wrapping_add(0x14), count as u32);
            let head = c.lw(this.wrapping_add(L_EVENT_HEAD));
            let q1 = ((rec_id as u32) as u64) | ((st2 as u32) as u64) << 32;
            let q2 = ((sum as u32) as u64) | ((st6 as u32) as u64) << 32;
            Addr(out32.wrapping_add(0x18)).write_u64_unaligned(c, q1);
            Addr(out32.wrapping_add(0x20)).write_u64_unaligned(c, q2);
            wr32(c, out32.wrapping_add(0x28), 0xffff_ffff);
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
    })
}

// --- LobbyMan_QueryUserStats (0x0025eaa0), held under Rule 4. ---------------------------------

/// `void LobbyMan_QueryUserStats(LobbyMan* self, char* name)` (0x25eaa0): tag `name` under the
/// name key into the 0x100-byte `'onln'` record at `frame+0` and add the request to the lobby
/// API. Held under Rule 4: the legacy-written `'onln'` record is passed to legacy
/// `LobbyApi_AddRequest` (0x3e8b10).
pub fn lobby_man_query_user_stats(c: &mut Cpu, this_full: u64, name_full: u64) -> R<u64> {
    with_stack(c, 0x120, |c, buf| {
        let this = this_full as u32;
        c.sb(buf, 0);
        call_full(
            c,
            TAG_FIELD_SET_STRING,
            &[sx(buf), 0x100, KEY_NAME as u64, name_full],
        )?;
        let lobby = c.lw(this.wrapping_add(L_LOBBY_API));
        let v = call_full(
            c,
            LOBBY_API_ADD_REQUEST,
            &[
                lobby,
                REQ_ONLN as u64,
                sx(buf),
                REQ_ONLN_TAG as u64,
                this_full,
            ],
        )?;
        Ok(v)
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

/// Adapter of the held `LobbyMan_OnNewsReply` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_lobby_man_on_news_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_news_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// Adapter of the held `LobbyMan_SendSnapshot` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_lobby_man_send_snapshot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_send_snapshot(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg(c, 3));
    done_u64(c, ra, r);
}

/// Adapter of the held `LobbyMan_LookupUser` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_lobby_man_lookup_user(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_lookup_user(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// Adapter of the held `LobbyMan_OnLookupUserReply` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_lobby_man_on_lookup_user_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_lookup_user_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// Adapter of the held `LobbyMan_QueryUserStats` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_lobby_man_query_user_stats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_query_user_stats(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `LobbyMan_OnNewsReply` (0x25e138), `LobbyMan_SendSnapshot` (0x25e420), `LobbyMan_LookupUser`
/// (0x25e6d0), `LobbyMan_OnLookupUserReply` (0x25e7f0) and `LobbyMan_QueryUserStats` (0x25eaa0)
/// are held out under Rule 4 (legacy-written stack records/out-buffers; see the module header);
/// their old bodies stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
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
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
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
    const CFG_CMP: u32 = 0x78;
    const CFG_STATUS_RET: u32 = 0x7c;
    const CFG_RANK_COUNT: u32 = 0x80;
    const CFG_SEND_RET: u32 = 0x88;
    const CFG_SNAPSHOT_RET: u32 = 0x90;
    const CFG_CONNECTED: u32 = 0x98;
    const CFG_CREATE_LIST_RET: u32 = 0x9c;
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
    const ERR_MSG: u32 = DATA + 0x12400;
    const RECORD: u32 = DATA + 0x13000;
    const BUDDY: u32 = DATA + 0x14000;
    const TAG_TOKEN: u32 = DATA + 0x30000;

    const E_NEWS: u32 = 0x0025_e138;
    const E_STATS_PAGE: u32 = 0x0025_e348;
    const E_SEND_SNAPSHOT: u32 = 0x0025_e420;
    const E_SNAPSHOT_REPLY: u32 = 0x0025_e590;
    const E_LOOKUP_USER: u32 = 0x0025_e6d0;
    const E_LOOKUP_REPLY: u32 = 0x0025_e7f0;
    const E_QUERY_STATS: u32 = 0x0025_eaa0;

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

    fn fake_tag_get_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_get_string),
                ssx3_ee::s14::f_003ed378__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_tag_get_binary(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_get_binary),
                ssx3_ee::s14::f_003ed678__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_tag_set_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_set_string),
                ssx3_ee::s14::f_003ec180__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_tag_set_number(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tag_set_number),
                ssx3_ee::s14::f_003ebe40__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_c_bx_string_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_c_bx_string_ctor),
                ssx3_ee::s10::f_003182d8__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_str_case_cmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_str_case_cmp),
                ssx3_ee::s15::f_0041aa88__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_CMP);
        answer(c, v as u64);
    }

    fn fake_lobby_api_add_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_api_add_request),
                ssx3_ee::s14::f_003e8b10__generated,
            );
        }
        c.bus.write64(JOURNAL + J_ADD_T0, c.g[T0][0]);
        answer(c, 0);
    }

    fn fake_lobby_api_create_list(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_api_create_list),
                ssx3_ee::s14::f_003e85b0__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_CREATE_LIST_RET);
        answer(c, sx(v));
    }

    fn fake_lobby_api_cancel_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_api_cancel_request),
                ssx3_ee::s14::f_003e8d70__generated,
            );
        }
        answer(c, 0);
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

    fn fake_lobby_man_send_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lobby_man_send_request),
                ssx3_ee::s06::f_0025b608__generated,
            );
        }
        c.bus.write64(JOURNAL + J_SEND_T0, c.g[T0][0]);
        let v = c.bus.read64(CFG + CFG_SEND_RET);
        answer(c, v);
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

    fn fake_buddy_is_connected(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_buddy_is_connected),
                ssx3_ee::s06::f_00261460__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_CONNECTED);
        answer(c, v as u64);
    }

    fn fake_buddy_connect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_buddy_connect),
                ssx3_ee::s06::f_00261248__generated,
            );
        }
        c.bus.write64(JOURNAL + J_CONNECT_T0, c.g[T0][0]);
        c.bus.write64(JOURNAL + J_CONNECT_T1, c.g[T1][0]);
        answer(c, 0);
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
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ED378),
            fake_tag_get_string,
            prev_cell(fake_tag_get_string),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003ED678),
            fake_tag_get_binary,
            prev_cell(fake_tag_get_binary),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EC180),
            fake_tag_set_string,
            prev_cell(fake_tag_set_string),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EBE40),
            fake_tag_set_number,
            prev_cell(fake_tag_set_number),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_003182D8),
            fake_c_bx_string_ctor,
            prev_cell(fake_c_bx_string_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041AA88),
            fake_str_case_cmp,
            prev_cell(fake_str_case_cmp),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E8B10),
            fake_lobby_api_add_request,
            prev_cell(fake_lobby_api_add_request),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E85B0),
            fake_lobby_api_create_list,
            prev_cell(fake_lobby_api_create_list),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E8D70),
            fake_lobby_api_cancel_request,
            prev_cell(fake_lobby_api_cancel_request),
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
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025B608),
            fake_lobby_man_send_request,
            prev_cell(fake_lobby_man_send_request),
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
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_00261460),
            fake_buddy_is_connected,
            prev_cell(fake_buddy_is_connected),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_00261248),
            fake_buddy_connect,
            prev_cell(fake_buddy_connect),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- LobbyMan_OnNewsReply boundary (held under Rule 4). ------------------------------------
    // Reached branches (64 seeds = 4 reply codes x 2 connected flags x 8 variants):
    // - "new1" text path (alloc 0xc, cstring ctor, node alloc, splice);
    // - "new0" with BuddyMan_IsConnected nonzero (no tag lookups/connect; 0x111 message, splice);
    // - "new0" with IsConnected zero (four TagFieldFind/GetString/GetNumber pairs, timeout store
    //   at buddy+0xa4, BuddyMan_Connect with t0/t1 journaled, 0x111 message, splice);
    // - other codes ("new2"/0x2a) early return without calls.
    // Not reached: `node+8 == 0` (only pointer 0xfffffff8).

    #[test]
    fn lobby_man_on_news_reply_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025e138__generated,
            a_lobby_man_on_news_reply,
            64,
            &|c, seed| {
                begin(c, seed, E_NEWS);
                let mode = seed % 4;
                let connected = (seed / 4) % 2 != 0;
                let variant = seed / 8;
                let code = match mode {
                    0 => 0x6e65_7731,
                    1 => 0x6e65_7730,
                    2 => 0x6e65_7732,
                    _ => 0x2a,
                };
                put32(c, SELF + L_STATE, 0);
                put32(c, SELF + L_NEWS_SEEN, 0);
                let a3_val = if variant % 2 == 0 {
                    0x100 + seed
                } else {
                    0x8000_0000 | seed
                };
                let t0_val = if variant % 3 == 0 {
                    0xffff_ff00 | (seed & 0xff)
                } else {
                    0x200 + seed
                };
                put32(c, SELF + L_CONNECT_A, t0_val);
                put32(c, SELF + L_CONNECT_B, a3_val);
                put32(c, SELF + L_EVENT_HEAD, HEAD);
                put32(c, HEAD, 0);
                put32(c, HEAD + 4, HEAD);
                put32(c, GAME_GP + GP_BUDDY_MAN, BUDDY);
                put32(c, BUDDY, 0x1234);
                put32(c, MSG.wrapping_add(8), code);
                put32(c, MSG.wrapping_add(0xc), RECORD);
                put32(c, CFG + CFG_ALLOC_SCRIPT, OUT_MSG);
                put32(c, CFG + CFG_ALLOC_SCRIPT + 4, NODE);
                let hi = if variant % 2 == 0 {
                    0u64
                } else {
                    0x1234_5678_0000_0000u64
                };
                put64(c, CFG + CFG_NUM_SCRIPT, hi | (0x1000 + variant as u64));
                put64(
                    c,
                    CFG + CFG_NUM_SCRIPT + 8,
                    0xffff_ffff_0000_0000u64 | (0xd2f00 + variant as u64),
                );
                put32(c, CFG + CFG_CONNECTED, if connected { 1 } else { 0 });
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
            },
        );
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

    // --- LobbyMan_SendSnapshot boundary (held under Rule 4). -----------------------------------
    // Reached branches (64 seeds; inactive every 4th, then slot/prev 0..2):
    // - inactive (`*self == 0`) early return;
    // - active with the current slot's list present (no create) and absent
    //   (LOBBY_API_CREATE_LIST, storing the returned list handle in self+0x1ec+4*slot);
    // - five TagFieldSetNumber calls (slot, gp+0x90+4 with wraparound source values, start,
    //   range, slot again), LOBBY_API_CANCEL_REQUEST on self+0x178+4*prev, and
    //   LobbyMan_SendRequest with f12 = 20.0f and t0 journaled; handle stored from self+0x40.
    //   Not reached: `node+8 == 0`.

    #[test]
    fn lobby_man_send_snapshot_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025e420__generated,
            a_lobby_man_send_snapshot,
            64,
            &|c, seed| {
                begin(c, seed, E_SEND_SNAPSHOT);
                let inactive = seed % 4 == 0;
                let variant = seed / 4;
                let slot = variant % 3;
                let prev = (variant / 3) % 3;
                let has_list = variant % 2 == 0;
                let hi = if variant % 2 == 0 {
                    0u64
                } else {
                    0x8000_0000_0000_0000u64
                };
                put32(
                    c,
                    SELF + L_STATE,
                    if inactive { 0 } else { 1 + variant % 5 },
                );
                put32(c, SELF + L_CURRENT_SLOT, slot);
                put32(c, SELF + L_LOBBY_API, LOBBY_API_OBJ);
                put32(c, SELF + L_LAST_HANDLE, 0x200 + seed);
                let handles = [0x100u32, 0x8000_0101u32, 0xffff_ffffu32];
                for i in 0..4u32 {
                    put32(c, SELF + L_LIST_HANDLES + 4 * i, 0);
                    put32(c, SELF + L_REQUEST_HANDLES + 4 * i, handles[i as usize % 3]);
                }
                if has_list {
                    put32(c, SELF + L_LIST_HANDLES + 4 * slot, DATA + 0x17000);
                }
                let chan_src = match variant % 3 {
                    0 => 0x1234,
                    1 => 0xffff_fffc,
                    _ => 0x4000_0001,
                };
                put32(c, GAME_GP + GP_LOBBY_WORD, chan_src);
                put32(
                    c,
                    CFG + CFG_CREATE_LIST_RET,
                    DATA + 0x17200 + 0x10 * (variant % 4),
                );
                put64(c, CFG + CFG_SEND_RET, 0x1234 + variant as u64);
                let start = hi | (100 + seed as u64);
                let range = if variant % 3 == 0 {
                    hi | (200 + variant as u64)
                } else {
                    200 + variant as u64
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = start;
                c.g[A2][0] = range;
                c.g[A3][0] = prev as u64;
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

    // --- LobbyMan_LookupUser boundary (held under Rule 4). -------------------------------------
    // Reached branches (64 seeds; inactive every 4th, then equal/different x variants):
    // - inactive (`*self == 0`) early return;
    // - strcasecmp equal: 0x10e message allocation, node allocation, splice into self+0xf0;
    // - strcasecmp different: TagFieldSetString into the `frame+0x20` record, pending flag set at
    //   self+0x44, LobbyMan_SendRequest with full `this`/`name` lanes, f12 = 20.0f and t0 journaled.
    //   Not reached: `node+8 == 0`.

    #[test]
    fn lobby_man_lookup_user_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025e6d0__generated,
            a_lobby_man_lookup_user,
            64,
            &|c, seed| {
                begin(c, seed, E_LOOKUP_USER);
                let inactive = seed % 4 == 0;
                let equal = (seed / 4) % 2 == 0;
                let variant = seed / 8;
                put32(
                    c,
                    SELF + L_STATE,
                    if inactive { 0 } else { 1 + variant % 5 },
                );
                put32(c, SELF + L_LOOKUP_PENDING, 0x1234_5678);
                put32(c, SELF + L_CONNECT_B, DATA + 0x13200 + 4 * (variant % 4));
                put32(c, SELF + L_EVENT_HEAD, HEAD);
                put32(c, HEAD, 0);
                put32(c, HEAD + 4, HEAD);
                put32(c, CFG + CFG_ALLOC_SCRIPT, OUT_MSG);
                put32(c, CFG + CFG_ALLOC_SCRIPT + 4, NODE);
                put32(c, CFG + CFG_CMP, if equal { 0 } else { 1 + variant % 3 });
                put64(c, CFG + CFG_SEND_RET, 0x4000 + variant as u64);
                let hi = if variant % 2 == 0 {
                    0u64
                } else {
                    0x8000_0000_0000_0000u64
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = hi | (DATA + 0x13500 + 8 * (variant % 4)) as u64;
            },
        );
    }

    // --- LobbyMan_OnLookupUserReply boundary (held under Rule 4). ------------------------------
    // Reached branches (64 seeds; error every 4th):
    // - error reply: 0x102 message (error code stored at +8), node allocation and splice;
    // - success reply: five TagFieldFind, three TagFieldGetString, TagFieldGetBinary, two
    //   TagFieldGetNumber (rec_id and count), two cBXString_ctor_cstr, 0x2c message allocation,
    //   five-word stat copy from the fixture-seeded `frame+0x328..0x338` binary record into
    //   out+0x18..0x28, and node allocation/splice. Count variants cover zero, positive, positive
    //   high-word-only (online test full 64-bit signed) and negative high-word values.
    //   Not reached: `node+8 == 0`.

    #[test]
    fn lobby_man_on_lookup_user_reply_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025e7f0__generated,
            a_lobby_man_on_lookup_user_reply,
            64,
            &|c, seed| {
                begin(c, seed, E_LOOKUP_REPLY);
                let is_error = seed % 4 == 0;
                let variant = seed / 4;
                put32(c, SELF + L_LOOKUP_PENDING, 0x55);
                put32(c, SELF + L_EVENT_HEAD, HEAD);
                put32(c, HEAD, 0);
                put32(c, HEAD + 4, HEAD);
                put32(c, MSG + 0xc, RECORD);
                put32(
                    c,
                    CFG + CFG_ALLOC_SCRIPT,
                    if is_error { ERR_MSG } else { OUT_MSG },
                );
                put32(c, CFG + CFG_ALLOC_SCRIPT + 4, NODE);
                if is_error {
                    put32(c, MSG + 8, 1 + (variant % 9) * 3);
                } else {
                    put32(c, MSG + 8, 0);
                    let hi = if variant % 2 == 0 {
                        0u64
                    } else {
                        0xdead_beef_0000_0000u64
                    };
                    let rec_id = hi | (0x100 + variant as u64);
                    let count = match variant % 4 {
                        0 => 0u64,
                        1 => 7 + variant as u64,
                        2 => 0x0000_0001_0000_0000u64,
                        _ => 0xffff_ffff_0000_0005u64,
                    };
                    put64(c, CFG + CFG_NUM_SCRIPT, rec_id);
                    put64(c, CFG + CFG_NUM_SCRIPT + 8, count);
                    let frame = SP - 0x3e0;
                    put32(c, frame + 0x328, 0x1111_0000 ^ (variant * 0x101));
                    put32(c, frame + 0x32c, 0x2222_0001u32.wrapping_add(variant * 3));
                    put32(c, frame + 0x330, 0x3333_0002u32.wrapping_sub(variant));
                    put32(c, frame + 0x338, 0x4444_0003 ^ (variant * 0x10));
                }
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(MSG);
            },
        );
    }

    // --- LobbyMan_QueryUserStats boundary (held under Rule 4). ---------------------------------
    // Reached (32 seeds, varied high bits in the `this` and `name` argument lanes):
    // - TagFieldSetString into frame+0 with the full 64-bit name lane;
    // - LobbyApi_AddRequest with `'onln'`, the stack buffer, key `0x268e50` and full 64-bit `this`
    //   in t0 (journaled).

    #[test]
    fn lobby_man_query_user_stats_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025eaa0__generated,
            a_lobby_man_query_user_stats,
            32,
            &|c, seed| {
                begin(c, seed, E_QUERY_STATS);
                let this_hi = if seed % 2 == 0 {
                    0u64
                } else {
                    0x8000_0000_0000_0000u64
                };
                let name_hi = if seed % 4 < 2 {
                    0u64
                } else {
                    0xffff_ffff_0000_0000u64
                };
                put32(c, SELF + L_LOBBY_API, LOBBY_API_OBJ);
                c.g[A0][0] = this_hi | SELF as u64;
                c.g[A1][0] = name_hi | (DATA + 0x13200 + 4 * (seed % 4)) as u64;
            },
        );
    }
}
