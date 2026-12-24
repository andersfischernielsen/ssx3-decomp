//! `tagsunk_19` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-19`): the `LobbyMan` persona/room/peer/report request handlers.
//!
//! `LobbyMan` state, the posted `online::Event` records and the `std::list` node/head stay in guest
//! RAM at their real addresses and layouts, reached through the named offsets below. The calls that
//! stay are made by address. The tag-field readers run natively.
//!
//! `LobbyMan_DeletePersona`, `LobbyMan_MoveToRoom` and `LobbyMan_ReportUser` own their tag record
//! until the send. The room and ping replies read their name into Rust and lend it to the one call
//! that copies it. The other installed bodies use no guest-stack scratch.
//!
//! Floats: the request timeout is the raw bits `0x41a00000` (20.0f) copied through `mtc1`; no float
//! arithmetic is performed here. Not reproduced on purpose: cycle charges, guest stack frames and
//! register saves (apart from the frames the lent texts lie in), event back-edge delivery timing
//! (native code charges no cycles), and the unreachable placement-new guard `node + 8 == 0`
//! (allocation answer `0xfffffff8`). Kernel services: none (all callees are guest functions).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::tags::TagRecord;
use crate::tagsunk_2::{call_wide, request_frame, send_request};
use crate::tagsunk_17::{
    C_BX_STRING_ASSIGN_CSTR, C_BX_STRING_CTOR_CSTR, alloc_event, event_list, post_error,
    post_plain_event, post_reply_error, queue_event, reply_number, reply_status, reply_string,
    reply_text, set_string,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const C_BX_STRING_RELEASE: u32 = 0x0031_80b8;
const C_BX_STRING_ASSIGN: u32 = 0x0031_8448;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_API_PING: u32 = 0x003e_8dc0;
const LOBBY_MAN_GET_LANGUAGE: u32 = 0x0025_9198;
const LOBBY_MAN_LOOKUP_PEER_ADDR: u32 = 0x0025_a730;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `LobbyMan` fields used here (`include/online/lobbyman.h`).
const L_STATE: u32 = 0x00;
const L_DELETED_IDX: u32 = 0x50;
const L_LOBBY_API: u32 = 0x54;
const L_ROOM_LIST: u32 = 0x60;
const L_NUM_PERSONAS: u32 = 0x6c;
const L_PERSONA: u32 = 0x70;
const L_ROOM_NAME: u32 = 0x84;
const L_EVENT_HEAD: u32 = 0xf0;

/// Allocator tags, allocator flags, and posted-event vtables.
const NET_EVENT_TAG: u32 = 0x0048_0488;
const STL_BLOCK_TAG: u32 = 0x0048_04a8;
const NET_EVENT_VTABLE: u32 = 0x0048_12b0;
const ERROR_EVENT_VTABLE: u32 = 0x0048_1290;
const PING_EVENT_VTABLE: u32 = 0x0048_1170;
const ALLOC_FLAGS: u32 = 0x2000_0000;

/// Tag keys and the default empty string passed to `TagFieldGetString`.
const TAG_NAME: u32 = 0x004a_2f58;
const TAG_PERS: u32 = 0x004a_3108;
const TAG_PASS: u32 = 0x004a_3040;
const TAG_LANG: u32 = 0x004a_2fe0;
const TAG_PING: u32 = 0x004a_3168;

/// Reply callbacks of the requests, and the ping's.
const DELETE_PERSONA_CALLBACK: u32 = 0x0026_8d10;
const MOVE_TO_ROOM_CALLBACK: u32 = 0x0026_8d38;
const REPORT_USER_CALLBACK: u32 = 0x0026_8db0;
const KEY_PING: u32 = 0x0026_8d88;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Splice `node` into the pending-message list before `head`'s prev link (the old generated
/// insert sequence: node[0] = head, node[4] = head->prev, head->prev->next = node, head->prev =
/// node). Returns nothing; callers return `head` as the old body's leftover `v0`.
fn splice(c: &mut Cpu, node: u32, head: u32) {
    wr32(c, node, head);
    let next = rd32(c, head.wrapping_add(4));
    wr32(c, node.wrapping_add(4), next);
    let prev = rd32(c, head.wrapping_add(4));
    wr32(c, prev, node);
    wr32(c, head.wrapping_add(4), node);
}

/// Allocate the `size`-byte event/node object with `tag` and the allocator flags.
fn alloc_named(c: &mut Cpu, size: u32, tag: u32) -> R<u32> {
    let v = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [size as u64, sx(tag), ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    Ok(v as u32)
}

// --- LobbyMan_DeletePersona (0x25d428). --------------------------------------------------------

/// `void* LobbyMan_DeletePersona(LobbyMan* self, int index)` (0x25d428).
/// Ask for the persona in slot `index` to be deleted, while the lobby is up, and remember the slot
/// for the reply.
pub fn lobby_man_delete_persona(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    const FRAME: u32 = 0x260;
    const STATE_DELETE_PERSONA: u32 = 0xb;
    const EVENT_DELETING_PERSONA: u32 = 0xd7;
    let lobby = this as u32;
    request_frame(c, FRAME, |c, sp| {
        if rd32(c, lobby.wrapping_add(L_STATE)) == 0 {
            return Ok(0);
        }
        let slot = lobby.wrapping_add((index as u32).wrapping_shl(2));
        let name = c.lw(slot.wrapping_add(L_PERSONA));
        let mut record = TagRecord::new(0x200);
        c.g[V0][0] = record.set_string(c, TAG_PERS.into(), name)?;
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_DELETE_PERSONA,
            u32::from_be_bytes(*b"dper"),
            DELETE_PERSONA_CALLBACK,
        )?;
        wr32(c, lobby.wrapping_add(L_DELETED_IDX), index as u32);
        post_plain_event(c, lobby, EVENT_DELETING_PERSONA)
    })
}

// --- LobbyMan_OnDeletePersonaReply (0x25d538). ------------------------------------------------

/// `void LobbyMan_OnDeletePersonaReply(LobbyMan* self, sMessage* msg)` (0x25d538): set
/// `mState = 1`; on success (`msg+8 == 0`) decrement the persona count, shift the persona names
/// down from the stored index, and post a 0xd8 event with `self+0xf0`'s head; on failure post a
/// 0x102 event carrying the reply status. Returns the old body's leftover `v0` (the head).
pub fn lobby_man_on_delete_persona_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    c.sw(this.wrapping_add(L_STATE), 1);
    let status = rd32(c, msg.wrapping_add(8));
    if status == 0 {
        let count = rd32(c, this.wrapping_add(L_NUM_PERSONAS)).wrapping_sub(1);
        let idx = rd32(c, this.wrapping_add(L_DELETED_IDX));
        c.sw(this.wrapping_add(L_NUM_PERSONAS), count as u64);
        if (sx(idx) as i64) < (sx(count) as i64) {
            let mut i = idx;
            let mut dst = this.wrapping_add(L_PERSONA).wrapping_add(i.wrapping_shl(2));
            let mut src = this
                .wrapping_add(L_PERSONA + 4)
                .wrapping_add(i.wrapping_shl(2));
            loop {
                call_full(c, C_BX_STRING_ASSIGN, [sx(dst), sx(src), 0, 0, 0, 0, 0, 0])?;
                i = i.wrapping_add(1);
                let count_now = rd32(c, this.wrapping_add(L_NUM_PERSONAS));
                src = src.wrapping_add(4);
                let more = (sx(i) as i64) < (sx(count_now) as i64);
                dst = dst.wrapping_add(4);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x0025_d5a0);
                    }
                    continue;
                }
                break;
            }
        }
        let event = alloc_named(c, 8, NET_EVENT_TAG)?;
        let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
        wr32(c, event, 0xd8);
        wr32(c, event.wrapping_add(4), NET_EVENT_VTABLE);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        splice(c, node, head);
        Ok(sx(head))
    } else {
        let event = alloc_named(c, 0xc, NET_EVENT_TAG)?;
        let st = rd32(c, msg.wrapping_add(8));
        let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
        wr32(c, event.wrapping_add(8), st);
        wr32(c, event, 0x102);
        wr32(c, event.wrapping_add(4), ERROR_EVENT_VTABLE);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        splice(c, node, head);
        Ok(sx(head))
    }
}

// --- LobbyMan_OnUserListChanged (0x25d6c0). ---------------------------------------------------

/// `void LobbyMan_OnUserListChanged(LobbyMan* self)` (0x25d6c0): post the 0xdf "user list
/// changed" event onto the lobby message list at `self+0xf0`. Returns the head.
pub fn lobby_man_on_user_list_changed(c: &mut Cpu, this: u32) -> R<u64> {
    let event = alloc_named(c, 8, NET_EVENT_TAG)?;
    let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
    wr32(c, event, 0xdf);
    wr32(c, event.wrapping_add(4), NET_EVENT_VTABLE);
    let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
    let probe = node.wrapping_add(8);
    if probe != 0 {
        wr32(c, probe, event);
    }
    splice(c, node, head);
    Ok(sx(head))
}

// --- LobbyMan_MoveToRoom (0x25d860). -----------------------------------------------------------

/// `int LobbyMan_MoveToRoom(LobbyMan* self, const char* name, const char* password)` (0x25d860).
/// Enter a room, with a password if there is one, while the lobby is up.
pub fn lobby_man_move_to_room(c: &mut Cpu, this: u64, name: u64, password: u64) -> R<u64> {
    const FRAME: u32 = 0x130;
    const STATE_MOVE_TO_ROOM: u32 = 0xc;
    request_frame(c, FRAME, |c, sp| {
        if rd32(c, (this as u32).wrapping_add(L_STATE)) == 0 {
            return Ok(0);
        }
        let mut record = TagRecord::new(0x100);
        c.g[V0][0] = record.set_string(c, TAG_NAME.into(), name)?;
        if password != 0 {
            c.g[V0][0] = record.set_string(c, TAG_PASS.into(), password)?;
        }
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_MOVE_TO_ROOM,
            u32::from_be_bytes(*b"move"),
            MOVE_TO_ROOM_CALLBACK,
        )
    })
}

// --- LobbyMan_OnMoveToRoomReply (0x25d8f8). ---------------------------------------------------

/// `void LobbyMan_OnMoveToRoomReply(LobbyMan* self, sMessage* msg)` (0x25d8f8): the player is in
/// the named room, or in none.
pub fn lobby_man_on_move_to_room_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const EVENT_ROOM_ENTERED: u32 = 0xdc;
    request_frame(c, ROOM_REPLY_FRAME, |c, sp| {
        wr32(c, this.wrapping_add(L_STATE), 1);
        let status = reply_status(c, msg);
        if status == 0 {
            return enter_room(c, this, msg, sp, EVENT_ROOM_ENTERED);
        }
        c.g[V0][0] = status;
        gcall(c, C_BX_STRING_RELEASE, [this.wrapping_add(L_ROOM_NAME)])?;
        post_reply_error(c, this, msg)
    })
}

const ROOM_REPLY_FRAME: u32 = 0x160;

fn enter_room(c: &mut Cpu, this: u32, msg: u32, sp: u32, event_type: u32) -> R<u64> {
    let name = reply_text(c, msg, TAG_NAME);
    c.g[V0][0] = name.result;
    let string = this.wrapping_add(L_ROOM_NAME);
    set_string(c, C_BX_STRING_ASSIGN_CSTR, string, sp, name.text())?;
    post_plain_event(c, this, event_type)
}

// --- LobbyMan_OnCreateRoomReply (0x25db80). ---------------------------------------------------

/// `void LobbyMan_OnCreateRoomReply(LobbyMan* self, sMessage* msg)` (0x25db80): the player is in
/// the room it made. A failure keeps the old room name.
pub fn lobby_man_on_create_room_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const EVENT_ROOM_CREATED: u32 = 0xe4;
    request_frame(c, ROOM_REPLY_FRAME, |c, sp| {
        wr32(c, this.wrapping_add(L_STATE), 1);
        let status = reply_status(c, msg);
        if status == 0 {
            return enter_room(c, this, msg, sp, EVENT_ROOM_CREATED);
        }
        c.g[V0][0] = 1;
        post_error(c, this, status)
    })
}

// --- LobbyMan_PingSelectedRoomUser (0x25dd68). ------------------------------------------------

/// `void LobbyMan_PingSelectedRoomUser(LobbyMan* self, int index)` (0x25dd68): when the lobby is
/// active and the room list at `self+0x60` has an entry at `index`, ping that user by name at
/// their peer address (5000 ms, reply key `KEY_PING`, user data `self`). Returns the ping call's
/// answer (or 0 when inactive/absent).
pub fn lobby_man_ping_selected_room_user(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    let s = this as u32;
    if rd32(c, s) == 0 {
        return Ok(0);
    }
    let list = c.lw(s.wrapping_add(L_ROOM_LIST));
    let entry = call_full(c, LOBBY_LIST_GET_AT, [list, index, 0, 0, 0, 0, 0, 0])?;
    if entry == 0 {
        return Ok(0);
    }
    let entry_lo = entry as u32;
    let name = sx(entry_lo.wrapping_add(8));
    let addr = c.lw(entry_lo.wrapping_add(0x30));
    let peer = call_full(
        c,
        LOBBY_MAN_LOOKUP_PEER_ADDR,
        [this, name, addr, 0, 0, 0, 0, 0],
    )?;
    let api = c.lw(s.wrapping_add(L_LOBBY_API));
    let v = call_full(
        c,
        LOBBY_API_PING,
        [api, name, peer, 0x1388, sx(KEY_PING), this, 0, 0],
    )?;
    Ok(v)
}

// --- LobbyMan_OnPingReply (0x25dde0). ---------------------------------------------------------

/// `void LobbyMan_OnPingReply(LobbyMan* self, sMessage* msg)` (0x25dde0): report the ping of one
/// player, or a time that stands for no answer.
pub fn lobby_man_on_ping_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const FRAME: u32 = 0x80;
    const EVENT_PING: u32 = 0xe5;
    const EVENT_SIZE: u32 = 0x10;
    const NO_ANSWER: u64 = 0x7f90;
    request_frame(c, FRAME, |c, sp| {
        let name = reply_string(c, msg, TAG_NAME, 0x20);
        c.g[V0][0] = name.result;
        let ping = if reply_status(c, msg) != 0 {
            NO_ANSWER
        } else {
            let ping = reply_number(c, msg, TAG_PING, 0);
            c.g[V0][0] = ping;
            ping
        };
        let event = alloc_event(c, EVENT_SIZE)?;
        wr32(c, event.wrapping_add(4), PING_EVENT_VTABLE);
        wr32(c, event, EVENT_PING);
        c.g[V0][0] = EVENT_PING.into();
        let string = event.wrapping_add(8);
        set_string(c, C_BX_STRING_CTOR_CSTR, string, sp, name.text())?;
        let head = event_list(c, this);
        c.sw(event.wrapping_add(0xc), ping);
        queue_event(c, head, event)
    })
}

// --- LobbyMan_ReportUser (0x25df00). -----------------------------------------------------------

/// `int LobbyMan_ReportUser(LobbyMan* self, const char* name)` (0x25df00).
/// Report a player, with the language of the lobby, while it is up.
pub fn lobby_man_report_user(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    const FRAME: u32 = 0x130;
    const STATE_REPORT_USER: u32 = 0x10;
    request_frame(c, FRAME, |c, sp| {
        if rd32(c, (this as u32).wrapping_add(L_STATE)) == 0 {
            return Ok(0);
        }
        let mut record = TagRecord::new(0x100);
        c.g[V0][0] = record.set_string(c, TAG_PERS.into(), name)?;
        let language = call_wide(c, LOBBY_MAN_GET_LANGUAGE, [])?;
        c.g[V0][0] = record.set_string(c, TAG_LANG.into(), language)?;
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_REPORT_USER,
            u32::from_be_bytes(*b"rept"),
            REPORT_USER_CALLBACK,
        )
    })
}

// --- LobbyMan_OnReportUserReply (0x25df98). ---------------------------------------------------

/// `void LobbyMan_OnReportUserReply(LobbyMan* self, Msg* msg)` (0x25df98): set `mState = 1`; on
/// success post a 0xe8 event; on failure post a 0x102 event carrying the reply status. Returns
/// the head.
pub fn lobby_man_on_report_user_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    c.sw(this.wrapping_add(L_STATE), 1);
    let status = rd32(c, msg.wrapping_add(8));
    let (node, head) = if status == 0 {
        let event = alloc_named(c, 8, NET_EVENT_TAG)?;
        let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
        wr32(c, event, 0xe8);
        wr32(c, event.wrapping_add(4), NET_EVENT_VTABLE);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        (node, head)
    } else {
        let event = alloc_named(c, 0xc, NET_EVENT_TAG)?;
        let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
        wr32(c, event, 0x102);
        wr32(c, event.wrapping_add(4), ERROR_EVENT_VTABLE);
        wr32(c, event.wrapping_add(8), status);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        (node, head)
    };
    splice(c, node, head);
    Ok(sx(head))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_on_report_user_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_report_user_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_delete_persona_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_delete_persona_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_user_list_changed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_user_list_changed(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_man_ping_selected_room_user(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_ping_selected_room_user(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_delete_persona(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_delete_persona(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_move_to_room(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_move_to_room(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_man_report_user(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_report_user(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_move_to_room_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_move_to_room_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_create_room_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_create_room_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_man_on_ping_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_ping_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_d538,
        a_lobby_man_on_delete_persona_reply,
        "LobbyMan_OnDeletePersonaReply",
    ),
    (
        0x0025_d6c0,
        a_lobby_man_on_user_list_changed,
        "LobbyMan_OnUserListChanged",
    ),
    (
        0x0025_dd68,
        a_lobby_man_ping_selected_room_user,
        "LobbyMan_PingSelectedRoomUser",
    ),
    (
        0x0025_df98,
        a_lobby_man_on_report_user_reply,
        "LobbyMan_OnReportUserReply",
    ),
    (
        0x0025_d428,
        a_lobby_man_delete_persona,
        "LobbyMan_DeletePersona",
    ),
    (0x0025_d860, a_lobby_man_move_to_room, "LobbyMan_MoveToRoom"),
    (0x0025_df00, a_lobby_man_report_user, "LobbyMan_ReportUser"),
    (
        0x0025_d8f8,
        a_lobby_man_on_move_to_room_reply,
        "LobbyMan_OnMoveToRoomReply",
    ),
    (
        0x0025_db80,
        a_lobby_man_on_create_room_reply,
        "LobbyMan_OnCreateRoomReply",
    ),
    (
        0x0025_dde0,
        a_lobby_man_on_ping_reply,
        "LobbyMan_OnPingReply",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_19`).
    const GATE: u32 = DATA + 0x2a00;
    const MAGIC: u32 = 0x5e21_0031;

    // Fixture words and journals: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_RES: u32 = 0x08; // 8 x u64
    const CFG_SEND_RET: u32 = 0x48;
    const CFG_SETSTR_RET: u32 = 0x58;
    const CFG_FIND_RES: u32 = 0x68; // 4 x u64
    const CFG_GETSTR_RET: u32 = 0x88;
    const CFG_GETNUM_RET: u32 = 0x90;
    const CFG_LANG_RET: u32 = 0x98;
    const CFG_ASSIGN_RET: u32 = 0xa0;
    const CFG_CTOR_RET: u32 = 0xa8;
    const CFG_RELEASE_RET: u32 = 0xb0;
    const CFG_LIST_RET: u32 = 0xb8;
    const CFG_LOOKUP_RET: u32 = 0xc0;
    const CFG_PING_RET: u32 = 0xc8;

    const JOURNAL: u32 = DATA + 0x10400;
    const J_LIST: u32 = JOURNAL + 0x140;
    const J_LOOKUP: u32 = JOURNAL + 0x160;
    const J_PING: u32 = JOURNAL + 0x180;

    const OBJ: u32 = DATA + 0x11000; // LobbyMan (0x300 bytes)
    const MSG: u32 = DATA + 0x11400; // sMessage (0x100 bytes)
    const EVENT_OBJ: u32 = DATA + 0x20000;
    const NODE_OBJ: u32 = DATA + 0x21000;
    const HEAD: u32 = DATA + 0x22000;
    const TAIL: u32 = DATA + 0x23000;
    const ENTRY: u32 = DATA + 0x24000;
    const LIST_PTR: u32 = DATA + 0x27000;
    const API_PTR: u32 = DATA + 0x27100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick_full(r: &mut Rng, seed: u32) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => u64::MAX,
            2 => 0x0000_0001_0000_0000,
            3 => 0x8000_0000_0000_0001,
            4 => 0xdead_beef_1234_5678,
            _ => full64(r),
        }
    }

    fn with_hi(hi: u64, lo: u32) -> u64 {
        hi | lo as u64
    }

    fn hi_sel(seed: u32, salt: u32) -> u64 {
        match (seed.wrapping_add(salt)) % 4 {
            0 => 0,
            1 => 0x1234_5678_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => 0x8000_0000_0000_0000,
        }
    }

    /// Deterministic fake answer: set `v0`, clobber a0-a3 (caller-saved) and return to `ra`.
    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// Journal selected whole 64-bit registers into RAM at `at` (8 bytes each).
    fn record(c: &mut Cpu, at: u32, regs: &[usize]) {
        for (i, r) in regs.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, c.g[*r][0]);
        }
    }

    fn init_list(c: &mut Cpu, seed: u32) {
        put32(c, HEAD, HEAD);
        put32(c, HEAD + 4, if seed % 3 == 0 { HEAD } else { TAIL });
        put32(c, TAIL, TAIL);
        put32(c, TAIL + 4, HEAD);
    }

    fn arm_list_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, EVENT_OBJ, 0x40 / 4);
        fill(c, r, NODE_OBJ, 0x40 / 4);
        fill(c, r, HEAD, 0x40 / 4);
        fill(c, r, TAIL, 0x40 / 4);
        init_list(c, seed);
        put64(c, CFG + CFG_ALLOC_RES, EVENT_OBJ as u64);
        put64(c, CFG + CFG_ALLOC_RES + 8, NODE_OBJ as u64);
        put64(c, CFG + CFG_SETSTR_RET, pick_full(r, seed ^ 1));
        put64(c, CFG + CFG_GETSTR_RET, pick_full(r, seed ^ 2));
        put64(c, CFG + CFG_GETNUM_RET, pick_full(r, seed ^ 3));
        put64(c, CFG + CFG_LANG_RET, pick_full(r, seed ^ 4));
        put64(c, CFG + CFG_ASSIGN_RET, pick_full(r, seed ^ 5));
        put64(c, CFG + CFG_CTOR_RET, pick_full(r, seed ^ 6));
        put64(c, CFG + CFG_RELEASE_RET, pick_full(r, seed ^ 7));
        let find0 = pick_full(r, seed ^ 8);
        let find1 = pick_full(r, seed ^ 9);
        put64(c, CFG + CFG_FIND_RES, find0);
        put64(c, CFG + CFG_FIND_RES + 8, find1);
        put64(c, CFG + CFG_FIND_RES + 16, pick_full(r, seed ^ 10));
        put64(c, CFG + CFG_FIND_RES + 24, pick_full(r, seed ^ 11));
        put64(c, CFG + CFG_SEND_RET, pick_full(r, seed ^ 12));
        put64(c, CFG + CFG_PING_RET, pick_full(r, seed ^ 13));
        put64(c, CFG + CFG_LOOKUP_RET, pick_full(r, seed ^ 14));
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(0x100 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x400 / 4) {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(CFG + CFG_ALLOC_CNT);
            c.bus.write32(CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG + CFG_ALLOC_RES + 8 * (n % 8));
            answer(c, v)
        };
        fake_assign s10 OVERRIDE_00318448 f_00318448__generated |c| {
            let v = c.bus.read64(CFG + CFG_ASSIGN_RET);
            answer(c, v)
        };
        fake_list_get_at s14 OVERRIDE_003EE560 f_003ee560__generated |c| {
            record(c, J_LIST, &[A0, A1]);
            let v = c.bus.read64(CFG + CFG_LIST_RET);
            answer(c, v)
        };
        fake_lookup_peer s06 OVERRIDE_0025A730 f_0025a730__generated |c| {
            record(c, J_LOOKUP, &[A0, A1, A2]);
            let v = c.bus.read64(CFG + CFG_LOOKUP_RET);
            answer(c, v)
        };
        fake_ping s14 OVERRIDE_003E8DC0 f_003e8dc0__generated |c| {
            record(c, J_PING, &[A0, A1, A2, A3, T0, T1]);
            let v = c.bus.read64(CFG + CFG_PING_RET);
            answer(c, v)
        };
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- LobbyMan_OnDeletePersonaReply. -------------------------------------------------------
    // Branches: failure (nonzero status, including sign-extended negative words; 0x102 event
    // with the reloaded status) and success (decrement self+0x6c; shift loop with 0, 1 or more
    // C_BxString_Assign calls, including a negative -1/-2 stored index compared as signed 64-bit;
    // 0xd8 event); both head-next shapes HEAD / TAIL. The placement-new guard `node + 8 == 0` is
    // not exercised.

    pair!(
        old_on_delete_persona_reply,
        new_on_delete_persona_reply,
        ssx3_ee::s06::f_0025d538__generated,
        a_lobby_man_on_delete_persona_reply
    );

    #[test]
    fn lobby_man_on_delete_persona_reply_boundary() {
        fakes::boundary(
            old_on_delete_persona_reply,
            new_on_delete_persona_reply,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_d538);
                fill(c, &mut r, OBJ, 0x120 / 4);
                fill(c, &mut r, MSG, 0x40 / 4);
                arm_list_fixture(c, &mut r, seed);
                put32(c, OBJ, 0x5a5a_5a5a);
                put32(c, OBJ + L_EVENT_HEAD, HEAD);
                let count = (seed / 3) % 5;
                put32(c, OBJ + L_NUM_PERSONAS, count);
                let idx = match (seed / 15) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff,
                    _ => 0xffff_fffe,
                };
                put32(c, OBJ + L_DELETED_IDX, idx);
                let status = match seed % 6 {
                    0 | 1 => 0,
                    2 => 1,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                put32(c, MSG + 8, status);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(MSG);
                arm(c);
            },
        );
    }

    // --- LobbyMan_OnUserListChanged. ----------------------------------------------------------
    // Branches: the straight event-post path (0xdf event + list node, head-next HEAD / TAIL).
    // The placement-new guard `node + 8 == 0` is not exercised.

    pair!(
        old_on_user_list_changed,
        new_on_user_list_changed,
        ssx3_ee::s06::f_0025d6c0__generated,
        a_lobby_man_on_user_list_changed
    );

    #[test]
    fn lobby_man_on_user_list_changed_boundary() {
        fakes::boundary(
            old_on_user_list_changed,
            new_on_user_list_changed,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_d6c0);
                fill(c, &mut r, OBJ, 0x100 / 4);
                arm_list_fixture(c, &mut r, seed);
                put32(c, OBJ + L_EVENT_HEAD, HEAD);
                c.g[A0][0] = with_hi(hi_sel(seed, 0), OBJ);
                arm(c);
            },
        );
    }

    // --- LobbyMan_PingSelectedRoomUser. -------------------------------------------------------
    // Branches: inactive (`self+0 == 0`: no calls, v0 = 0); active with no entry (Lobby_ListGetAt
    // returns 0: v0 = 0); active entry (Lobby_ListGetAt with the whole index lane, then
    // LobbyMan_LookupPeerAddr with whole self and noncanonical whole field answer, then
    // LobbyApi_Ping with that whole peer answer in a2, self in t1 and the key in t0; v0 is the
    // whole noncanonical ping answer).

    pair!(
        old_ping_selected_room_user,
        new_ping_selected_room_user,
        ssx3_ee::s06::f_0025dd68__generated,
        a_lobby_man_ping_selected_room_user
    );

    #[test]
    fn lobby_man_ping_selected_room_user_boundary() {
        fakes::boundary(
            old_ping_selected_room_user,
            new_ping_selected_room_user,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_dd68);
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, ENTRY, 0x100 / 4);
                arm_list_fixture(c, &mut r, seed);
                put32(c, OBJ, if seed % 4 == 0 { 0 } else { 1 + (seed % 3) });
                put32(c, OBJ + L_LOBBY_API, API_PTR);
                put32(c, OBJ + L_ROOM_LIST, LIST_PTR);
                put32(c, ENTRY + 0x30, r.next_u32());
                let entry_ret = if seed % 8 == 5 {
                    0
                } else {
                    match seed % 4 {
                        1 => with_hi(0x1234_5678_0000_0000, ENTRY),
                        2 => with_hi(0xffff_ffff_0000_0000, ENTRY),
                        3 => with_hi(0x8000_0000_0000_0000, ENTRY),
                        _ => with_hi(0, ENTRY),
                    }
                };
                put64(c, CFG + CFG_LIST_RET, entry_ret);
                let peer = with_hi(
                    if seed % 2 == 0 {
                        0x1234_5678_0000_0000
                    } else {
                        0xffff_ffff_0000_0000
                    },
                    r.next_u32(),
                );
                put64(c, CFG + CFG_LOOKUP_RET, peer);
                let ping = match seed % 4 {
                    0 => 0,
                    1 => with_hi(0xdead_beef_0000_0000, r.next_u32()),
                    2 => u64::MAX,
                    _ => with_hi(0x8000_0000_0000_0000, r.next_u32()),
                };
                put64(c, CFG + CFG_PING_RET, ping);
                c.g[A0][0] = with_hi(hi_sel(seed, 0), OBJ);
                c.g[A1][0] = with_hi(hi_sel(seed, 1), r.next_u32());
                arm(c);
            },
        );
    }

    // --- LobbyMan_OnReportUserReply. ----------------------------------------------------------
    // Branches: success (0xe8 event with the head) and failure (0x102 event carrying the initial
    // status word), both head-next shapes HEAD / TAIL. The placement-new guard `node + 8 == 0`
    // is not exercised.

    pair!(
        old_on_report_user_reply,
        new_on_report_user_reply,
        ssx3_ee::s06::f_0025df98__generated,
        a_lobby_man_on_report_user_reply
    );

    #[test]
    fn lobby_man_on_report_user_reply_boundary() {
        fakes::boundary(
            old_on_report_user_reply,
            new_on_report_user_reply,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_df98);
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, MSG, 0x40 / 4);
                arm_list_fixture(c, &mut r, seed);
                put32(c, OBJ, 0x6b6b_6b6b);
                put32(c, OBJ + L_EVENT_HEAD, HEAD);
                let status = match seed % 6 {
                    0 | 1 => 0,
                    2 => 0x20 + seed,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                put32(c, MSG + 8, status);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(MSG);
                arm(c);
            },
        );
    }
}

// The requests, with the shared fixture.
#[cfg(all(test, feature = "ee-reference"))]
mod request_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        LOBBY, NAMES, answer, boundary, interrupt, name, poke, put32, setup, text,
    };

    /// The states that matter: down, and up with an empty low half.
    fn state(c: &mut Cpu, case: u32) {
        put32(c, LOBBY + L_STATE, case * 0x1_0000);
    }

    // Each slot, every kind of name, and an index with an upper half. The send changes the slot
    // that is remembered.
    #[test]
    fn lobby_man_delete_persona_boundary() {
        const NORMAL: u32 = NAMES + 2;
        const CALLS: u32 = 3;
        boundary(
            s06::f_0025d428__generated,
            a_lobby_man_delete_persona,
            NORMAL + 2 * CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_d428, 0x200);
                let slot = seed % 4;
                c.g[A1][0] = 0x1234_5678_0000_0000 | u64::from(slot);
                let persona = name(c, seed, 0, 0x200) as u32;
                put32(c, LOBBY + L_PERSONA + 4 * slot, persona);
                poke(c, 0, LOBBY + L_DELETED_IDX, 9);
                match seed.checked_sub(NAMES) {
                    None => {}
                    Some(case @ 0..=1) => state(c, case),
                    Some(_) => interrupt(c, seed - NORMAL, CALLS),
                }
            },
        );
    }

    // Every kind of name against every kind of password, null and null in the low half included.
    #[test]
    fn lobby_man_move_to_room_boundary() {
        const NORMAL: u32 = NAMES * NAMES + 2;
        boundary(
            s06::f_0025d860__generated,
            a_lobby_man_move_to_room,
            NORMAL + 4,
            &|c, seed| {
                setup(c, seed, 0x0025_d860, 0x100);
                c.g[A1][0] = name(c, seed, 0, 0x100);
                c.g[A2][0] = name(c, seed / NAMES, 1, 0x100);
                match seed.checked_sub(NAMES * NAMES) {
                    None => {}
                    Some(case @ 0..=1) => state(c, case),
                    Some(_) => {
                        let n = seed - NORMAL;
                        c.g[A1][0] = name(c, 2, 0, 0x100);
                        c.g[A2][0] = name(c, n / 2 * 2, 1, 0x100);
                        interrupt(c, n, 1);
                    }
                }
            },
        );
    }

    #[test]
    fn lobby_man_report_user_boundary() {
        const NORMAL: u32 = NAMES + 2;
        const CALLS: u32 = 2;
        boundary(
            s06::f_0025df00__generated,
            a_lobby_man_report_user,
            NORMAL + 2 * CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_df00, 0x100);
                c.g[A1][0] = name(c, seed, 0, 0x100);
                let language = text(c, 1, b"en");
                answer(c, 0, 0x7654_3210_0000_0000 | sx(language));
                match seed.checked_sub(NAMES) {
                    None => {}
                    Some(case @ 0..=1) => state(c, case),
                    Some(_) => {
                        c.g[A1][0] = name(c, 2, 0, 0x100);
                        interrupt(c, seed - NORMAL, CALLS);
                    }
                }
            },
        );
    }
}

#[cfg(all(test, feature = "ee-reference"))]
mod reply_tests {
    use super::*;
    use crate::ssx3_ee::s06;
    use crate::tagsunk_17::lobby_fixture::{
        INFO, LIST_HEAD, OLD_LIST, ROUNDS, VALUES, boundary, interrupt, poke, reply, value,
    };

    const CALLS: u32 = 3;

    /// Every kind of name, then two changing errors, then each call of both paths interrupted.
    fn room_reply(c: &mut Cpu, seed: u32, entry: u32, error_calls: u32) {
        let name = value(if seed < VALUES { seed } else { 2 }, 0x100);
        let n = seed.checked_sub(VALUES);
        let failed = n.is_some_and(|n| n < 2 || n >= 2 + ROUNDS * CALLS);
        let status = if failed { 0x8000_0002 } else { 0 };
        reply(c, seed, entry, status, &[("NAME", name.as_deref())]);
        match n {
            None => {}
            Some(n) if n < 2 => poke(c, n, INFO + 8, 0x6655_4433),
            Some(n) if n < 2 + ROUNDS * CALLS => interrupt(c, n - 2, CALLS),
            Some(n) => interrupt(c, n - 2 - ROUNDS * CALLS, error_calls),
        }
    }

    #[test]
    fn lobby_man_on_move_to_room_reply_boundary() {
        boundary(
            s06::f_0025d8f8__generated,
            a_lobby_man_on_move_to_room_reply,
            VALUES + 2 + ROUNDS * CALLS + ROUNDS * 3,
            &|c, seed| room_reply(c, seed, 0x0025_d8f8, 3),
        );
    }

    #[test]
    fn lobby_man_on_create_room_reply_boundary() {
        boundary(
            s06::f_0025db80__generated,
            a_lobby_man_on_create_room_reply,
            VALUES + 2 + ROUNDS * CALLS + ROUNDS * 2,
            &|c, seed| room_reply(c, seed, 0x0025_db80, 2),
        );
    }

    // Every kind of name with and without an answer, and every kind of time.
    #[test]
    fn lobby_man_on_ping_reply_boundary() {
        const PINGS: [Option<&[u8]>; 5] = [
            None,
            Some(b""),
            Some(b"250"),
            Some(b"-1"),
            Some(b"$80000000"),
        ];
        const NORMAL: u32 = 2 * VALUES;
        boundary(
            s06::f_0025dde0__generated,
            a_lobby_man_on_ping_reply,
            NORMAL + 2 * ROUNDS * CALLS,
            &|c, seed| {
                let name = value(if seed < NORMAL { seed } else { 2 }, 0x20);
                let stop = seed.checked_sub(NORMAL);
                let failed = match stop {
                    None => seed / VALUES == 1,
                    Some(n) => n / (ROUNDS * CALLS) == 1,
                };
                let fields = [
                    ("NAME", name.as_deref()),
                    ("PING", PINGS[seed as usize % PINGS.len()]),
                ];
                reply(c, seed, 0x0025_dde0, u32::from(failed) << 31, &fields);
                poke(c, 1, LIST_HEAD, OLD_LIST);
                if let Some(n) = stop {
                    interrupt(c, n % (ROUNDS * CALLS), CALLS);
                }
            },
        );
    }
}
