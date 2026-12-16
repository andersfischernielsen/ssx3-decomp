//! `tagsunk_19` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-19`): the `LobbyMan` persona/room/peer/report request handlers.
//!
//! `LobbyMan` state, the posted `online::Event` records and the `std::list` node/head stay in
//! guest RAM at their real addresses and layouts, reached through the named offsets below. Calls
//! to every function outside this file stay guest calls by address (`call_full` forwards all
//! eight 64-bit register lanes the old bodies set) so the call logs match the generated twins'.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! passed across calls; the old register-level bodies stay installed in `ssx3-game`):
//!
//! - `LobbyMan_DeletePersona` (0x0025d428): its `0x260`-byte frame holds the `0x200`-byte `"dper"`
//!   tag record at `frame+0`, written by legacy `TagFieldSetString` (0x003ec180) and passed as
//!   `a3` to legacy `LobbyMan_SendRequest` (0x0025b608). Frontier: the `0x200`-byte tag buffer at
//!   `frame+0`.
//! - `LobbyMan_MoveToRoom` (0x0025d860): its `0x130`-byte frame holds the `0x100`-byte `"move"`
//!   tag record at `frame+0`, written by legacy `TagFieldSetString` calls and passed as `a3` to
//!   legacy `LobbyMan_SendRequest` (0x0025b608). Frontier: the `0x100`-byte tag buffer at
//!   `frame+0`.
//! - `LobbyMan_OnMoveToRoomReply` (0x0025d8f8): its `0x160`-byte frame holds the `0x100`-byte
//!   room-name string at `frame+0`, written by legacy `TagFieldGetString` (0x003ed378) and passed
//!   as `a1` to legacy `C_BxString_AssignCstr` (0x003184e8). Frontier: the string buffer at
//!   `frame+0`.
//! - `LobbyMan_OnCreateRoomReply` (0x0025db80): same `0x160`-byte frame, `0x100`-byte room-name
//!   string at `frame+0`, written by legacy `TagFieldGetString` (0x003ed378) and passed as `a1` to
//!   legacy `C_BxString_AssignCstr` (0x003184e8). Frontier: the string buffer at `frame+0`.
//! - `LobbyMan_OnPingReply` (0x0025dde0): its `0x80`-byte frame holds the `0x20`-byte user-name
//!   string at `frame+0`, written by legacy `TagFieldGetString` (0x003ed378) and passed as `a1` to
//!   legacy `C_BxString_CtorCstr` (0x003182d8). Frontier: the string buffer at `frame+0`.
//! - `LobbyMan_ReportUser` (0x0025df00): its `0x130`-byte frame holds the `0x100`-byte `"rept"`
//!   tag record at `frame+0`, written by legacy `TagFieldSetString` calls and passed as `a3` to
//!   legacy `LobbyMan_SendRequest` (0x0025b608). Frontier: the `0x100`-byte tag buffer at
//!   `frame+0`.
//!
//! The four installed bodies (`LobbyMan_OnDeletePersonaReply`, `LobbyMan_OnUserListChanged`,
//! `LobbyMan_PingSelectedRoomUser`, `LobbyMan_OnReportUserReply`) allocate no guest-stack scratch
//! at all; their event/head temporaries are Rust locals.
//!
//! Floats: the request timeout is the raw bits `0x41a00000` (20.0f) copied through `mtc1`; no float
//! arithmetic is performed here. Not reproduced on purpose: cycle charges, guest stack frames
//! and register saves (apart from the held bodies' old-size scratch frames), event back-edge
//! delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due), and the unreachable placement-new guard `node + 8 == 0` (allocation answer
//! `0xfffffff8`). Kernel services: none (all callees are guest functions).

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const C_BX_STRING_RELEASE: u32 = 0x0031_80b8;
const C_BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
const C_BX_STRING_ASSIGN: u32 = 0x0031_8448;
const C_BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;
const TAG_FIELD_FIND: u32 = 0x003e_b6d8;
const TAG_FIELD_GET_NUMBER: u32 = 0x003e_cf30;
const TAG_FIELD_GET_STRING: u32 = 0x003e_d378;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const LOBBY_API_PING: u32 = 0x003e_8dc0;
const LOBBY_MAN_GET_LANGUAGE: u32 = 0x0025_9198;
const LOBBY_MAN_LOOKUP_PEER_ADDR: u32 = 0x0025_a730;
const LOBBY_MAN_SEND_REQUEST: u32 = 0x0025_b608;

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
const DEFAULT_STRING: u32 = 0x004a_2f40;

/// Request names and the four-character request words (`"dper"`, `"move"`, `"rept"`).
const KEY_DPER: u32 = 0x0026_8d10;
const KEY_MOVE: u32 = 0x0026_8d38;
const KEY_REPT: u32 = 0x0026_8db0;
const KEY_PING: u32 = 0x0026_8d88;
const REQ_DPER: u32 = 0x6470_6572;
const REQ_MOVE: u32 = 0x6d6f_7665;
const REQ_REPT: u32 = 0x7265_7074;

/// `20.0f` timeout moved into `f12` through `mtc1`.
const TIMEOUT_20_BITS: u32 = 0x41a0_0000;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally (held bodies keep the old frame size so legacy-written buffers sit at the same
/// `frame+off` addresses).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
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

// --- LobbyMan_DeletePersona (0x25d428), held under Rule 4. -------------------------------------

/// `void LobbyMan_DeletePersona(LobbyMan* self, int idx)` (0x25d428): when connected, send
/// request 0xb ("dper") naming persona `idx`, store `idx` at `self+0x50`, and post the 0xd7
/// event. Held under Rule 4: the `0x200`-byte tag record at `frame+0` is written by legacy
/// `TagFieldSetString` and passed as `a3` to legacy `LobbyMan_SendRequest`.
pub fn lobby_man_delete_persona(c: &mut Cpu, this: u64, idx: u64) -> R<u64> {
    let s = this as u32;
    with_stack(c, 0x260, |c, frame| -> R<u64> {
        if rd32(c, s) == 0 {
            return Ok(0);
        }
        c.sb(frame, 0);
        let off = s
            .wrapping_add(L_PERSONA)
            .wrapping_add((idx as u32).wrapping_shl(2));
        let persona = c.lw(off);
        call_full(
            c,
            TAG_FIELD_SET_STRING,
            [sx(frame), 0x200, sx(TAG_PERS), persona, 0, 0, 0, 0],
        )?;
        c.f[12] = TIMEOUT_20_BITS;
        call_full(
            c,
            LOBBY_MAN_SEND_REQUEST,
            [this, 0xb, sx(REQ_DPER), sx(frame), sx(KEY_DPER), 0, 0, 0],
        )?;
        wr32(c, s.wrapping_add(L_DELETED_IDX), idx as u32);
        let event = alloc_named(c, 8, NET_EVENT_TAG)?;
        let head = rd32(c, s.wrapping_add(L_EVENT_HEAD));
        wr32(c, event, 0xd7);
        wr32(c, event.wrapping_add(4), NET_EVENT_VTABLE);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        splice(c, node, head);
        Ok(sx(head))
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

// --- LobbyMan_MoveToRoom (0x25d860), held under Rule 4. ---------------------------------------

/// `void LobbyMan_MoveToRoom(LobbyMan* self, const char* room, const char* password)`
/// (0x25d860): when connected, tag the room as NAME and, when given, the password as PASS, then
/// send request 0xc ("move"). Held under Rule 4: the `0x100`-byte tag record at `frame+0` is
/// written by legacy `TagFieldSetString` and passed as `a3` to legacy `LobbyMan_SendRequest`.
pub fn lobby_man_move_to_room(c: &mut Cpu, this: u64, room: u64, password: u64) -> R<u64> {
    let s = this as u32;
    with_stack(c, 0x130, |c, frame| -> R<u64> {
        if rd32(c, s) == 0 {
            return Ok(0);
        }
        c.sb(frame, 0);
        call_full(
            c,
            TAG_FIELD_SET_STRING,
            [sx(frame), 0x100, sx(TAG_NAME), room, 0, 0, 0, 0],
        )?;
        if password != 0 {
            call_full(
                c,
                TAG_FIELD_SET_STRING,
                [sx(frame), 0x100, sx(TAG_PASS), password, 0, 0, 0, 0],
            )?;
        }
        c.f[12] = TIMEOUT_20_BITS;
        let v = call_full(
            c,
            LOBBY_MAN_SEND_REQUEST,
            [this, 0xc, sx(REQ_MOVE), sx(frame), sx(KEY_MOVE), 0, 0, 0],
        )?;
        Ok(v)
    })
}

// --- LobbyMan_OnMoveToRoomReply (0x25d8f8), held under Rule 4. -------------------------------

/// `void LobbyMan_OnMoveToRoomReply(LobbyMan* self, Msg* msg)` (0x25d8f8): set `mState = 1`; on
/// success adopt the reply's NAME into `mRoomName` and post a 0xdc event; on failure release
/// `mRoomName` and post a 0x102 event carrying the reply status. Returns the head. Held under
/// Rule 4: the `0x100`-byte room name at `frame+0` is written by legacy `TagFieldGetString` and
/// passed as `a1` to legacy `C_BxString_AssignCstr`.
pub fn lobby_man_on_move_to_room_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    with_stack(c, 0x160, |c, frame| -> R<u64> {
        c.sw(this.wrapping_add(L_STATE), 1);
        let failed = rd32(c, msg.wrapping_add(8)) != 0;
        if failed {
            call_full(
                c,
                C_BX_STRING_RELEASE,
                [sx(this.wrapping_add(L_ROOM_NAME)), 0, 0, 0, 0, 0, 0, 0],
            )?;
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
        } else {
            let m12 = c.lw(msg.wrapping_add(0xc));
            let field = call_full(c, TAG_FIELD_FIND, [m12, sx(TAG_NAME), 0, 0, 0, 0, 0, 0])?;
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                [field, sx(frame), 0x100, sx(DEFAULT_STRING), 0, 0, 0, 0],
            )?;
            call_full(
                c,
                C_BX_STRING_ASSIGN_CSTR,
                [
                    sx(this.wrapping_add(L_ROOM_NAME)),
                    sx(frame),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let event = alloc_named(c, 8, NET_EVENT_TAG)?;
            let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
            wr32(c, event, 0xdc);
            wr32(c, event.wrapping_add(4), NET_EVENT_VTABLE);
            let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
            let probe = node.wrapping_add(8);
            if probe != 0 {
                wr32(c, probe, event);
            }
            splice(c, node, head);
            Ok(sx(head))
        }
    })
}

// --- LobbyMan_OnCreateRoomReply (0x25db80), held under Rule 4. -------------------------------

/// `void LobbyMan_OnCreateRoomReply(LobbyMan* self, Msg* msg)` (0x25db80): set `mState = 1`; on
/// success adopt the reply's NAME into `mRoomName` and post a 0xe4 event; on failure post a 0x102
/// event carrying the reply status. Returns the head. Held under Rule 4: the `0x100`-byte room
/// name at `frame+0` is written by legacy `TagFieldGetString` and passed as `a1` to legacy
/// `C_BxString_AssignCstr`.
pub fn lobby_man_on_create_room_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    with_stack(c, 0x160, |c, frame| -> R<u64> {
        c.sw(this.wrapping_add(L_STATE), 1);
        let status = rd32(c, msg.wrapping_add(8));
        if status != 0 {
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
            splice(c, node, head);
            Ok(sx(head))
        } else {
            let m12 = c.lw(msg.wrapping_add(0xc));
            let field = call_full(c, TAG_FIELD_FIND, [m12, sx(TAG_NAME), 0, 0, 0, 0, 0, 0])?;
            call_full(
                c,
                TAG_FIELD_GET_STRING,
                [field, sx(frame), 0x100, sx(DEFAULT_STRING), 0, 0, 0, 0],
            )?;
            call_full(
                c,
                C_BX_STRING_ASSIGN_CSTR,
                [
                    sx(this.wrapping_add(L_ROOM_NAME)),
                    sx(frame),
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let event = alloc_named(c, 8, NET_EVENT_TAG)?;
            let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
            wr32(c, event, 0xe4);
            wr32(c, event.wrapping_add(4), NET_EVENT_VTABLE);
            let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
            let probe = node.wrapping_add(8);
            if probe != 0 {
                wr32(c, probe, event);
            }
            splice(c, node, head);
            Ok(sx(head))
        }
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

// --- LobbyMan_OnPingReply (0x25dde0), held under Rule 4. -------------------------------------

/// `void LobbyMan_OnPingReply(LobbyMan* self, Msg* msg)` (0x25dde0): read NAME and its PING time
/// (0x7f90 on an error reply) and queue a 0xe5 event with the name string and ping time.
/// Returns the head. Held under Rule 4: the `0x20`-byte name string at `frame+0` is written by
/// legacy `TagFieldGetString` and passed as `a1` to legacy `C_BxString_CtorCstr`.
pub fn lobby_man_on_ping_reply(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    with_stack(c, 0x80, |c, frame| -> R<u64> {
        let m12 = c.lw(msg.wrapping_add(0xc));
        let field = call_full(c, TAG_FIELD_FIND, [m12, sx(TAG_NAME), 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            TAG_FIELD_GET_STRING,
            [field, sx(frame), 0x20, sx(DEFAULT_STRING), 0, 0, 0, 0],
        )?;
        let status = c.lw(msg.wrapping_add(8));
        let ping_time = if status != 0 {
            0x7f90u64
        } else {
            let m12b = c.lw(msg.wrapping_add(0xc));
            let field2 = call_full(c, TAG_FIELD_FIND, [m12b, sx(TAG_PING), 0, 0, 0, 0, 0, 0])?;
            call_full(c, TAG_FIELD_GET_NUMBER, [field2, 0, 0, 0, 0, 0, 0, 0])?
        };
        let event = alloc_named(c, 0x10, NET_EVENT_TAG)?;
        wr32(c, event.wrapping_add(4), PING_EVENT_VTABLE);
        wr32(c, event, 0xe5);
        call_full(
            c,
            C_BX_STRING_CTOR_CSTR,
            [sx(event.wrapping_add(8)), sx(frame), 0, 0, 0, 0, 0, 0],
        )?;
        let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
        wr32(c, event.wrapping_add(0xc), ping_time as u32);
        let node = alloc_named(c, 0xc, STL_BLOCK_TAG)?;
        let probe = node.wrapping_add(8);
        if probe != 0 {
            wr32(c, probe, event);
        }
        splice(c, node, head);
        Ok(sx(head))
    })
}

// --- LobbyMan_ReportUser (0x25df00), held under Rule 4. --------------------------------------

/// `void LobbyMan_ReportUser(LobbyMan* self, const char* name)` (0x25df00): when connected, tag
/// the reported name as PERS and the lobby language as LANG, then send request 0x10 ("rept").
/// Held under Rule 4: the `0x100`-byte tag record at `frame+0` is written by legacy
/// `TagFieldSetString` and passed as `a3` to legacy `LobbyMan_SendRequest`.
pub fn lobby_man_report_user(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    let s = this as u32;
    with_stack(c, 0x130, |c, frame| -> R<u64> {
        if rd32(c, s) == 0 {
            return Ok(0);
        }
        c.sb(frame, 0);
        call_full(
            c,
            TAG_FIELD_SET_STRING,
            [sx(frame), 0x100, sx(TAG_PERS), name, 0, 0, 0, 0],
        )?;
        let lang = call_full(c, LOBBY_MAN_GET_LANGUAGE, [0, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            TAG_FIELD_SET_STRING,
            [sx(frame), 0x100, sx(TAG_LANG), lang, 0, 0, 0, 0],
        )?;
        c.f[12] = TIMEOUT_20_BITS;
        let v = call_full(
            c,
            LOBBY_MAN_SEND_REQUEST,
            [this, 0x10, sx(REQ_REPT), sx(frame), sx(KEY_REPT), 0, 0, 0],
        )?;
        Ok(v)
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

// Test-only adapters of the held entries (Rule 4); used by the boundary tests only.
#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_delete_persona(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_delete_persona(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_move_to_room(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_move_to_room(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_on_move_to_room_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_move_to_room_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_on_create_room_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_create_room_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_on_ping_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_ping_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
fn a_lobby_man_report_user(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_report_user(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// The six held entries listed in the module header are left out of `TYPED` under Rule 4; their
/// old bodies stay installed in `ssx3-game`.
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
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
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
    const CFG_SETSTR_CNT: u32 = 0x50;
    const CFG_SETSTR_RET: u32 = 0x58;
    const CFG_FIND_CNT: u32 = 0x60;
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
    const J_SEND: u32 = JOURNAL;
    const J_SETSTR: u32 = JOURNAL + 0x40; // 4 entries x 0x20 bytes
    const J_GETSTR: u32 = JOURNAL + 0x100;
    const J_GETNUM: u32 = JOURNAL + 0x120;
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
    const FIELD: u32 = DATA + 0x25000;
    const STR_ROOM: u32 = DATA + 0x26000;
    const STR_PASS: u32 = DATA + 0x26100;
    const STR_NAME: u32 = DATA + 0x26200;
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
        fake_set_string s14 OVERRIDE_003EC180 f_003ec180__generated |c| {
            let n = c.bus.read32(CFG + CFG_SETSTR_CNT);
            c.bus.write32(CFG + CFG_SETSTR_CNT, n.wrapping_add(1));
            record(c, J_SETSTR + 0x20 * (n % 4), &[A0, A1, A2, A3]);
            let v = c.bus.read64(CFG + CFG_SETSTR_RET);
            answer(c, v)
        };
        fake_field_find s14 OVERRIDE_003EB6D8 f_003eb6d8__generated |c| {
            let n = c.bus.read32(CFG + CFG_FIND_CNT);
            c.bus.write32(CFG + CFG_FIND_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG + CFG_FIND_RES + 8 * (n % 4));
            answer(c, v)
        };
        fake_get_string s14 OVERRIDE_003ED378 f_003ed378__generated |c| {
            record(c, J_GETSTR, &[A0, A1, A2, A3]);
            let v = c.bus.read64(CFG + CFG_GETSTR_RET);
            answer(c, v)
        };
        fake_get_number s14 OVERRIDE_003ECF30 f_003ecf30__generated |c| {
            record(c, J_GETNUM, &[A0, A1]);
            let v = c.bus.read64(CFG + CFG_GETNUM_RET);
            answer(c, v)
        };
        fake_assign s10 OVERRIDE_00318448 f_00318448__generated |c| {
            let v = c.bus.read64(CFG + CFG_ASSIGN_RET);
            answer(c, v)
        };
        fake_assign_cstr s10 OVERRIDE_003184E8 f_003184e8__generated |c| {
            let v = c.bus.read64(CFG + CFG_ASSIGN_RET);
            answer(c, v)
        };
        fake_ctor_cstr s10 OVERRIDE_003182D8 f_003182d8__generated |c| {
            let v = c.bus.read64(CFG + CFG_CTOR_RET);
            answer(c, v)
        };
        fake_release s10 OVERRIDE_003180B8 f_003180b8__generated |c| {
            let v = c.bus.read64(CFG + CFG_RELEASE_RET);
            answer(c, v)
        };
        fake_send_request s06 OVERRIDE_0025B608 f_0025b608__generated |c| {
            record(c, J_SEND, &[A0, A1, A2, A3, T0]);
            let v = c.bus.read64(CFG + CFG_SEND_RET);
            answer(c, v)
        };
        fake_get_language s06 OVERRIDE_00259198 f_00259198__generated |c| {
            let v = c.bus.read64(CFG + CFG_LANG_RET);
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

    // --- LobbyMan_DeletePersona (held under Rule 4). ------------------------------------------
    // Branches: disconnected (`self+0 == 0`: no calls, v0 = 0) and connected (TagFieldSetString
    // with the persona name from self+0x70+4*idx, LobbyMan_SendRequest with the whole self lane,
    // store idx at self+0x50, post 0xd7 event with 8-byte event + 12-byte list node, and both
    // head-next shapes HEAD / TAIL). The placement-new guard `node + 8 == 0` needs an allocation
    // answer of 0xfffffff8 and is not exercised.

    pair!(
        old_delete_persona,
        new_delete_persona,
        ssx3_ee::s06::f_0025d428__generated,
        a_lobby_man_delete_persona
    );

    #[test]
    fn lobby_man_delete_persona_boundary() {
        fakes::boundary(old_delete_persona, new_delete_persona, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_d428);
            fill(c, &mut r, OBJ, 0x300 / 4);
            arm_list_fixture(c, &mut r, seed);
            put32(c, OBJ, if seed % 4 == 0 { 0 } else { 1 + (seed % 3) });
            put32(c, OBJ + L_EVENT_HEAD, HEAD);
            c.g[A0][0] = with_hi(hi_sel(seed, 0), OBJ);
            let idx = (seed % 4) as u32;
            c.g[A1][0] = with_hi(hi_sel(seed, 1), idx);
            arm(c);
        });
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

    // --- LobbyMan_MoveToRoom (held under Rule 4). ---------------------------------------------
    // Branches: disconnected (`self+0 == 0`: no calls, v0 = 0); connected without password (one
    // TagFieldSetString + LobbyMan_SendRequest); connected with password (two
    // TagFieldSetString calls); whole (possibly noncanonical) room/password/self lanes and
    // noncanonical SendRequest answer preserved in v0. No placement-new branch here.

    pair!(
        old_move_to_room,
        new_move_to_room,
        ssx3_ee::s06::f_0025d860__generated,
        a_lobby_man_move_to_room
    );

    #[test]
    fn lobby_man_move_to_room_boundary() {
        fakes::boundary(old_move_to_room, new_move_to_room, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_d860);
            fill(c, &mut r, OBJ, 0x100 / 4);
            arm_list_fixture(c, &mut r, seed);
            put32(c, OBJ, if seed % 3 == 0 { 0 } else { 1 + (seed % 4) });
            put32(c, OBJ + L_LOBBY_API, API_PTR);
            c.g[A0][0] = with_hi(hi_sel(seed, 0), OBJ);
            c.g[A1][0] = with_hi(hi_sel(seed, 1), STR_ROOM);
            c.g[A2][0] = if seed / 3 % 2 == 0 {
                0
            } else {
                with_hi(hi_sel(seed, 2), STR_PASS)
            };
            arm(c);
        });
    }

    // --- LobbyMan_OnMoveToRoomReply (held under Rule 4). --------------------------------------
    // Branches: success (TagFieldFind NAME with whole field answer forwarded to
    // TagFieldGetString, C_BxString_AssignCstr, 0xdc event) and failure
    // (C_BxString_Release, 0x102 event with the reloaded status), both head-next shapes
    // HEAD / TAIL. The placement-new guard `node + 8 == 0` is not exercised.

    pair!(
        old_on_move_to_room_reply,
        new_on_move_to_room_reply,
        ssx3_ee::s06::f_0025d8f8__generated,
        a_lobby_man_on_move_to_room_reply
    );

    #[test]
    fn lobby_man_on_move_to_room_reply_boundary() {
        fakes::boundary(
            old_on_move_to_room_reply,
            new_on_move_to_room_reply,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_d8f8);
                fill(c, &mut r, OBJ, 0x120 / 4);
                fill(c, &mut r, MSG, 0x40 / 4);
                fill(c, &mut r, FIELD, 0x40 / 4);
                arm_list_fixture(c, &mut r, seed);
                put32(c, OBJ, 0x3c3c_3c3c);
                put32(c, OBJ + L_EVENT_HEAD, HEAD);
                put32(c, MSG + 0xc, FIELD);
                let status = match seed % 6 {
                    0 | 1 => 0,
                    2 => 0x40 + seed,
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

    // --- LobbyMan_OnCreateRoomReply (held under Rule 4). --------------------------------------
    // Branches: success (TagFieldFind NAME with whole field answer forwarded to
    // TagFieldGetString, C_BxString_AssignCstr, 0xe4 event) and failure (0x102 event with the
    // initial status word, no field/release calls), both head-next shapes HEAD / TAIL. The
    // placement-new guard `node + 8 == 0` is not exercised.

    pair!(
        old_on_create_room_reply,
        new_on_create_room_reply,
        ssx3_ee::s06::f_0025db80__generated,
        a_lobby_man_on_create_room_reply
    );

    #[test]
    fn lobby_man_on_create_room_reply_boundary() {
        fakes::boundary(
            old_on_create_room_reply,
            new_on_create_room_reply,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_db80);
                fill(c, &mut r, OBJ, 0x120 / 4);
                fill(c, &mut r, MSG, 0x40 / 4);
                fill(c, &mut r, FIELD, 0x40 / 4);
                arm_list_fixture(c, &mut r, seed);
                put32(c, OBJ, 0x7a7a_7a7a);
                put32(c, OBJ + L_EVENT_HEAD, HEAD);
                put32(c, MSG + 0xc, FIELD);
                let status = match seed % 6 {
                    0 | 1 => 0,
                    2 => 0x50 + seed,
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

    // --- LobbyMan_OnPingReply (held under Rule 4). --------------------------------------------
    // Branches: error status (0x7f90 ping time, no PING field lookup) and success (TagFieldFind
    // PING then TagFieldGetNumber with the whole field answer in a0, 0 in a1); first
    // TagFieldFind NAME answer forwarded whole to TagFieldGetString; common 0xe5 ping event with
    // the ping time at +0xc and list node; head-next HEAD / TAIL. The placement-new guard
    // `node + 8 == 0` is not exercised.

    pair!(
        old_on_ping_reply,
        new_on_ping_reply,
        ssx3_ee::s06::f_0025dde0__generated,
        a_lobby_man_on_ping_reply
    );

    #[test]
    fn lobby_man_on_ping_reply_boundary() {
        fakes::boundary(old_on_ping_reply, new_on_ping_reply, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_dde0);
            fill(c, &mut r, OBJ, 0x100 / 4);
            fill(c, &mut r, MSG, 0x40 / 4);
            fill(c, &mut r, FIELD, 0x40 / 4);
            arm_list_fixture(c, &mut r, seed);
            put32(c, OBJ + L_EVENT_HEAD, HEAD);
            put32(c, MSG + 0xc, FIELD);
            let status = match seed % 6 {
                0 | 1 => 0,
                2 => 0x30 + seed,
                3 => 0xffff_ffff,
                4 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            put32(c, MSG + 8, status);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(MSG);
            arm(c);
        });
    }

    // --- LobbyMan_ReportUser (held under Rule 4). ---------------------------------------------
    // Branches: disconnected (`self+0 == 0`: no calls, v0 = 0) and connected (two
    // TagFieldSetString calls: PERS with the whole name pointer, then LANG with the whole
    // LobbyMan_GetLanguage answer; LobbyMan_SendRequest with the whole self lane; noncanonical
    // SendRequest answer preserved in v0).

    pair!(
        old_report_user,
        new_report_user,
        ssx3_ee::s06::f_0025df00__generated,
        a_lobby_man_report_user
    );

    #[test]
    fn lobby_man_report_user_boundary() {
        fakes::boundary(old_report_user, new_report_user, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_df00);
            fill(c, &mut r, OBJ, 0x100 / 4);
            arm_list_fixture(c, &mut r, seed);
            put32(c, OBJ, if seed % 4 == 0 { 0 } else { 1 + (seed % 3) });
            c.g[A0][0] = with_hi(hi_sel(seed, 0), OBJ);
            c.g[A1][0] = with_hi(hi_sel(seed, 1), STR_NAME);
            arm(c);
        });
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
