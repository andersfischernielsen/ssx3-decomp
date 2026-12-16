//! `tagsunk_22` (dirtysock; `crates/ssx3-game/src/game/dirtysock/tagsunk.rs`), native (cluster
//! n21, list `list-n21-dirtysock-tagsunk-22`): the lobby rank-reply handler, the buddy manager
//! message-sender roster fill, the buddy manager connect entry point and the connection /
//! roster callbacks.
//!
//! The `LobbyMan` and `BuddyMan` objects, the `gp`-relative singletons and the event-list nodes
//! stay in guest RAM at their addresses and layouts because other areas are still
//! register-level; their fields are reached through the named offsets below. Calls to every
//! other function (and to `BuddyMan_AddMessageSendersToRoster`, which is in this file) stay
//! `call_ptr` by address so the call logs and the override-slot dispatch match the generated
//! bodies'.
//!
//! `BuddyMan_AddMessageSendersToRoster` is a dispatcher-shaped old body (`match pc`, entry
//! `0x2610d0`, loop resume point `0x2610e8` on an unwinding event). The typed body is a
//! structured loop with `back_edge_unwinds` at the old resume point; its adapter accepts both
//! the entry and the `0x2610e8` resume (carrying the open frame, the loop index in `s1` and the
//! manager word in `v0`) and sends any other `pc` to the generated body through `jump_out`. It
//! lends its old 0x40-byte frame base as the unused `int* out` record of the single legacy
//! `BuddyMan_ChangeRosterEntry` call; the callee writes that record, but neither typed nor old
//! code ever reads it back or passes it on.
//!
//! Held under Rule 4 (the old body stays): `BuddyMan_Connect` (0x00261248). Its old frame holds
//! two 16-byte legacy `cBXString` objects at `sp+0` and `sp+0x10`, initialised with the global
//! empty-string word `gp+0xda0` and then written through the legacy `cBXString_assign_cstr`
//! (0x3184e8) and `cBXString_AppendCStr` (0x318910) calls; the typed body reads their first
//! words back (`lw sp`, `lw sp+0x10`) and passes them across calls to legacy
//! `BuddyApi_Connect` (0x3f08e8) as `t0`/`t1`, and the objects are finally destroyed by legacy
//! `cBXString_dtor` (0x318260). The typed body and boundary test are kept here for the record,
//! but the entry is not in `TYPED` and its adapter is test-only.
//!
//! Floats: `BuddyMan_Connect` stores the constant `30.0f` (`0x41f00000`) into `miTimeout`
//! directly from the old constant word (no PS2 float arithmetic). Not reproduced on purpose:
//! cycle charges, guest stack frames/register saves (apart from the accepted scratch frame
//! above and the held `cBXString` frame), event back-edge delivery in the 60 Hz boundary
//! fixtures (the check is kept in the typed loop), the dead stack store after each list splice,
//! and the stale argument registers for callees that take no such argument. Kernel services:
//! none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BUDDY_MAN_CREATE: u32 = 0x0026_0f80;
const BUDDY_MAN_ADD_MESSAGE_SENDERS_TO_ROSTER: u32 = 0x0026_10d0;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_MAN_RECONNECT: u32 = 0x0026_13c8;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const BUDDY_MAN_GET_MESSAGE: u32 = 0x0026_3630;
const BUDDY_MAN_FIND_ROSTER_ENTRY: u32 = 0x0026_2468;
const BUDDY_MAN_CHANGE_ROSTER_ENTRY: u32 = 0x0026_1ef8;
const BUDDY_MAN_GET_MESSAGE_COUNT: u32 = 0x0026_2938;
const BUDDY_API_GET_ROSTER: u32 = 0x003f_0c90;
const LOBBY_LIST_SET_SORT: u32 = 0x003e_e5a0;
const BUDDY_MAN_SET_PRESENCE: u32 = 0x0026_2768;

const BUDDY_MAN_CREATE_API: u32 = 0x0026_14e8;
const LOBBY_MAN_GET_LANGUAGE: u32 = 0x0025_9198;
const BUDDY_API_CONFIG: u32 = 0x003f_0818;
const STRCMPY: u32 = 0x0041_66f4;
const CBX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;
const CBX_STRING_APPEND_CSTR: u32 = 0x0031_8910;
const BUDDY_API_CONNECT: u32 = 0x003f_08e8;
const CBX_STRING_DTOR: u32 = 0x0031_8260;

// --- Guest state and offsets. ------------------------------------------------------------------

const GP_SSX_APP: i32 = -0x848;
const GP_LOBBY_MAN: i32 = -0xc8;
const GP_BUDDY_MAN: i32 = 0x238;
const GP_EMPTY_STRING: i32 = 0xda0;
const RANKED_FLAG: u32 = 0x0053_4b34;

/// `LobbyMan`: the outbound message list head (`+0xf0`).
const LOBBY_EVENT_LIST: u32 = 0xf0;

/// `BuddyMan`: port (`+0x40`), user name (`+0x44`), password (`+0x64`), buddy API (`+0xc8`),
/// roster handle (`+0xcc`), last error (`+0xd0`), timeout float (`+0xd4`), state (`+0xd8`),
/// disconnected (`+0xdc`), logged-in (`+0xe0`), roster-complete flag (`+0xe8`) and the resource
/// cBXString (`+0xec`).
const BUDDY_API: u32 = 0xc8;
const BUDDY_ROSTER: u32 = 0xcc;
const BUDDY_ERROR: u32 = 0xd0;
const BUDDY_TIMEOUT: u32 = 0xd4;
const BUDDY_STATE: u32 = 0xd8;
const BUDDY_DISCONNECTED: u32 = 0xdc;
const BUDDY_LOGGED_IN: u32 = 0xe0;
const BUDDY_ROSTER_DONE: u32 = 0xe8;
const BUDDY_RESOURCE: u32 = 0xec;
const BUDDY_PORT: u32 = 0x40;
const BUDDY_USER: u32 = 0x44;
const BUDDY_PASSWORD: u32 = 0x64;

const NET_EVENT_TAG: u64 = 0x0048_0488;
const STL_BLOCK_TAG: u64 = 0x0048_04a8;
const VT_NET_EVENT: u64 = 0x0048_12b0;
const VT_NET_ERROR_EVENT: u64 = 0x0048_1290;
const ALLOC_FLAGS: u64 = 0x2000_0000;
const TIMEOUT_30: u32 = 0x41f0_0000;
const ROSTER_THUNK: u64 = 0x0026_8f68;
const ROSTER_COMPARE: u64 = 0x0026_34c0;
const CONNECT_THUNK: u64 = 0x0026_8f18;
const CONNECT_TIMEOUT: u64 = 30;

const ADDSEND_ENTRY: u32 = 0x0026_10d0;
const ADDSEND_BODY: u32 = 0x0026_10e8;
const ADDSEND_END: u32 = 0x0026_1248;
const ADDSEND_FRAME: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with up to eight whole 64-bit register lanes (`a0`..`a3`, `t0`..`t3`),
/// zeroing unlisted lanes, and return the callee's whole 64-bit `v0`.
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

/// Splice a 12-byte event node in front of `head`: `node[0] = head`, `node[4] = head[4]`,
/// `*(head[4]) = node`, `head[4] = node`; returns the sign-extended `head` word the old
/// epilogue left in `v0`.
fn splice_event_node(c: &mut Cpu, head: u32, node: u32) -> u64 {
    c.sw(node, head as u64);
    let next = c.lw(head.wrapping_add(4));
    c.sw(node.wrapping_add(4), next);
    let first = c.lw(head.wrapping_add(4)) as u32;
    c.sw(first, node as u64);
    c.sw(head.wrapping_add(4), node as u64);
    sx(head)
}

// --- LobbyMan_OnRankReply (0x00260c68). -------------------------------------------------------

/// `void LobbyMan_OnRankReply(LobbyMan* self, int* msg)` (0x260c68): fetch the BE interface for
/// id 7 (answer ignored), then post a kind-0x101 event when `msg[2] == 0`, or when it is
/// `'rank'` and the ranked-game flag is clear; otherwise post the kind-0x102 error event
/// carrying `msg[2]` followed by a kind-0x101 event. Returns the old final `v0` (the list head
/// word in `self+0xf0`, sign-extended).
pub fn lobby_man_on_rank_reply(c: &mut Cpu, self_: u32, msg: u32) -> R<u64> {
    let app = c.lw(gp(c, GP_SSX_APP)) as u32;
    let iface = c.lw(app.wrapping_add(0x78));
    call_full(c, BELIBRARY_GET_INTERFACE, &[iface, 7])?;
    let status = c.lw(msg.wrapping_add(8));
    let simple = status == 0 || (status as u32 == 0x7261_6e6b && c.lw(RANKED_FLAG) == 0);
    if simple {
        let event = call_full(c, EA_MEM_ALLOC_NAMED, &[8, NET_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let head = rd32(c, self_.wrapping_add(LOBBY_EVENT_LIST));
        wr32(c, event as u32, 0x101);
        wr32(c, (event as u32).wrapping_add(4), VT_NET_EVENT as u32);
        let node = call_full(c, EA_MEM_ALLOC_NAMED, &[0xc, STL_BLOCK_TAG, ALLOC_FLAGS, 0])?;
        let node32 = node as u32;
        if node32.wrapping_add(8) != 0 {
            c.sw(node32.wrapping_add(8), event);
        }
        return Ok(splice_event_node(c, head, node32));
    }

    let err_code = c.lw(msg.wrapping_add(8));
    let self_ec = self_.wrapping_add(0xec);
    let event1 = call_full(c, EA_MEM_ALLOC_NAMED, &[0xc, NET_EVENT_TAG, ALLOC_FLAGS, 0])?;
    let e1 = event1 as u32;
    c.sw(e1, 0x102);
    c.sw(e1.wrapping_add(4), VT_NET_ERROR_EVENT);
    c.sw(e1.wrapping_add(8), err_code);
    let head1 = rd32(c, self_ec.wrapping_add(4));
    let node1 = call_full(c, EA_MEM_ALLOC_NAMED, &[0xc, STL_BLOCK_TAG, ALLOC_FLAGS, 0])?;
    let n1 = node1 as u32;
    if n1.wrapping_add(8) != 0 {
        c.sw(n1.wrapping_add(8), event1);
    }
    splice_event_node(c, head1, n1);
    let event2 = call_full(c, EA_MEM_ALLOC_NAMED, &[8, NET_EVENT_TAG, ALLOC_FLAGS, 0])?;
    let e2 = event2 as u32;
    c.sw(e2.wrapping_add(4), VT_NET_EVENT);
    c.sw(e2, 0x101);
    let head2 = rd32(c, self_ec.wrapping_add(4));
    let node2 = call_full(c, EA_MEM_ALLOC_NAMED, &[0xc, STL_BLOCK_TAG, ALLOC_FLAGS, 0])?;
    let n2 = node2 as u32;
    if n2.wrapping_add(8) != 0 {
        c.sw(n2.wrapping_add(8), event2);
    }
    Ok(splice_event_node(c, head2, n2))
}

// --- BuddyMan_AddMessageSendersToRoster (0x002610d0). ----------------------------------------

/// Restore the saved `s0`/`s1`/`ra` and frame of `BuddyMan_AddMessageSendersToRoster`, leave
/// the old final `v0` (0) and return to the caller.
fn add_senders_finish(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(0x30));
    c.lq(S1, frame.wrapping_add(0x20));
    let ra = c.ld(frame.wrapping_add(0x10));
    c.g[V0][0] = 0;
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(ADDSEND_FRAME));
    c.pc = ra as u32;
}

/// `void BuddyMan_AddMessageSendersToRoster()` (0x2610d0): for each received message index
/// below `getNumMessages()`, get the message, look up its sender in the roster with
/// `findRosterEntry`, and when it is not there (`< 0`, whole signed 64-bit answer) move the
/// sender to list kind 2 with `changeRosterEntry(self, sender, 2, &out)`; every step re-fetches
/// the manager singleton through the old create/reconnect/disconnect accessor. Returns 0.
///
/// The old dispatcher resumes the loop body at `0x2610e8` after an unwinding event, with the
/// open `0x40` frame, the loop index in `s1` and the manager-singleton word in `v0`. `resume`
/// continues at that body with those values; a normal entry opens the frame (saving `s0`, `s1`
/// and `ra` at the old offsets).
pub fn buddy_man_add_message_senders_to_roster(c: &mut Cpu, resume: bool) -> R<()> {
    let (frame, mut s1, mut at_body, mut v0_body) = if resume {
        (c.g[SP][0] as u32, c.g[S1][0], true, c.g[V0][0])
    } else {
        let frame = (c.g[SP][0] as u32).wrapping_sub(ADDSEND_FRAME);
        c.g[SP][0] = sx(frame);
        c.sq(S1, frame.wrapping_add(0x20));
        c.sq(S0, frame.wrapping_add(0x30));
        c.g[S1][0] = 0;
        let ra = c.g[RA][0];
        c.sd(frame.wrapping_add(0x10), ra);
        (frame, 0u64, false, 0)
    };
    loop {
        if !at_body {
            // 0x2611e0: manager accessor before the loop bound.
            if c.lw(gp(c, GP_BUDDY_MAN)) == 0 {
                call_full(c, BUDDY_MAN_CREATE, &[])?;
            }
            let m = c.lw(gp(c, GP_BUDDY_MAN));
            let connected = call_full(c, BUDDY_MAN_IS_CONNECTED, &[m])?;
            let mut v0 = c.lw(gp(c, GP_BUDDY_MAN));
            if connected == 0 {
                let m = c.lw(gp(c, GP_BUDDY_MAN));
                call_full(c, BUDDY_MAN_RECONNECT, &[m])?;
                v0 = c.lw(gp(c, GP_BUDDY_MAN));
            }
            if v0 == 0 {
                let lobby = c.lw(gp(c, GP_LOBBY_MAN));
                call_full(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
            }
            let mgr = c.lw(gp(c, GP_BUDDY_MAN));
            let count = call_full(c, BUDDY_MAN_GET_MESSAGE_COUNT, &[mgr])?;
            if !((s1 as i64) < (count as i64)) {
                add_senders_finish(c, frame);
                return Ok(());
            }
            // 0x261220 back edge: the old body loads v0 before the event check and resumes
            // at the body with s1/v0 in their registers.
            let v0 = c.lw(gp(c, GP_BUDDY_MAN));
            c.g[V0][0] = v0;
            c.g[S1][0] = s1;
            if back_edge_unwinds(c, ADDSEND_BODY) {
                return Err(Unwound);
            }
            v0_body = c.g[V0][0];
        }
        at_body = false;
        if v0_body == 0 {
            call_full(c, BUDDY_MAN_CREATE, &[])?;
        }
        // 0x2610f8: manager accessor before getMessage; its final reload is a0.
        let m = c.lw(gp(c, GP_BUDDY_MAN));
        let connected = call_full(c, BUDDY_MAN_IS_CONNECTED, &[m])?;
        let mut v0 = c.lw(gp(c, GP_BUDDY_MAN));
        if connected == 0 {
            let m = c.lw(gp(c, GP_BUDDY_MAN));
            call_full(c, BUDDY_MAN_RECONNECT, &[m])?;
            v0 = c.lw(gp(c, GP_BUDDY_MAN));
        }
        if v0 == 0 {
            let lobby = c.lw(gp(c, GP_LOBBY_MAN));
            call_full(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
        }
        let get_mgr = c.lw(gp(c, GP_BUDDY_MAN));
        let msg = call_full(c, BUDDY_MAN_GET_MESSAGE, &[get_mgr, s1])?;
        // 0x261128: re-fetch the manager after getMessage.
        if c.lw(gp(c, GP_BUDDY_MAN)) == 0 {
            call_full(c, BUDDY_MAN_CREATE, &[])?;
        }
        // 0x261148: manager accessor before findRosterEntry.
        let m = c.lw(gp(c, GP_BUDDY_MAN));
        let connected = call_full(c, BUDDY_MAN_IS_CONNECTED, &[m])?;
        let mut v0 = c.lw(gp(c, GP_BUDDY_MAN));
        if connected == 0 {
            let m = c.lw(gp(c, GP_BUDDY_MAN));
            call_full(c, BUDDY_MAN_RECONNECT, &[m])?;
            v0 = c.lw(gp(c, GP_BUDDY_MAN));
        }
        if v0 == 0 {
            let lobby = c.lw(gp(c, GP_LOBBY_MAN));
            call_full(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
        }
        let find_mgr = c.lw(gp(c, GP_BUDDY_MAN));
        let sender = c.lw(msg as u32);
        let found = call_full(c, BUDDY_MAN_FIND_ROSTER_ENTRY, &[find_mgr, sender])?;
        if (found as i64) >= 0 {
            s1 = sx((s1 as u32).wrapping_add(1));
            c.g[S1][0] = s1;
            continue;
        }
        // 0x261188: manager accessor for the kind-2 move.
        if c.lw(gp(c, GP_BUDDY_MAN)) == 0 {
            call_full(c, BUDDY_MAN_CREATE, &[])?;
        }
        let m = c.lw(gp(c, GP_BUDDY_MAN));
        let connected = call_full(c, BUDDY_MAN_IS_CONNECTED, &[m])?;
        let mut v0 = c.lw(gp(c, GP_BUDDY_MAN));
        if connected == 0 {
            let m = c.lw(gp(c, GP_BUDDY_MAN));
            call_full(c, BUDDY_MAN_RECONNECT, &[m])?;
            v0 = c.lw(gp(c, GP_BUDDY_MAN));
        }
        let sender2 = if v0 != 0 {
            c.lw(msg as u32)
        } else {
            let lobby = c.lw(gp(c, GP_LOBBY_MAN));
            call_full(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
            c.lw(msg as u32)
        };
        let change_mgr = c.lw(gp(c, GP_BUDDY_MAN));
        call_full(
            c,
            BUDDY_MAN_CHANGE_ROSTER_ENTRY,
            &[change_mgr, sender2, 2, sx(frame)],
        )?;
        s1 = sx((s1 as u32).wrapping_add(1));
        c.g[S1][0] = s1;
    }
}

// --- BuddyMan_OnConnectEvent (0x002615c8). ----------------------------------------------------

/// `void BuddyMan_OnConnectEvent(BuddyMan* self, int* msg)` (0x2615c8): dispatch on `msg[0]`.
/// `'conn'` status 2/3/4 sets `mbDisconnected` (and `'conn'` 6 also clears `mbRosterDone`),
/// setting `miError` to 1 when it was 0; other statuses do nothing. `'auth'` with `msg[2] == 0`
/// fetches and sorts the roster into `mpRoster`, sets the presence and the logged-in/state
/// flags; an auth error posts a kind-0x104 event with the error and stores it in `miError`,
/// setting `mbDisconnected`. Returns the old final `v0` (1, the sign-extended error/`miError`,
/// 3 for an unknown `'conn'` status, or `'conn'` for an unknown message kind).
pub fn buddy_man_on_connect_event(c: &mut Cpu, self_full: u64, msg: u32) -> R<u64> {
    let self_ = self_full as u32;
    let kind = c.lw(msg);
    if kind == 0x6175_7468 {
        // 'auth'
        let err = c.lw(msg.wrapping_add(8));
        if err == 0 {
            let api = c.lw(self_.wrapping_add(BUDDY_API));
            let roster = call_full(c, BUDDY_API_GET_ROSTER, &[api, ROSTER_THUNK, self_full])?;
            c.sw(self_.wrapping_add(BUDDY_ROSTER), roster);
            call_full(c, LOBBY_LIST_SET_SORT, &[roster, 0, 0, ROSTER_COMPARE])?;
            call_full(c, BUDDY_MAN_SET_PRESENCE, &[self_full, 1, 0, 0, 0, 0])?;
            c.sw(self_.wrapping_add(BUDDY_STATE), 0);
            c.sw(self_.wrapping_add(BUDDY_LOGGED_IN), 1);
            return Ok(1);
        }
        let lobby = c.lw(gp(c, GP_LOBBY_MAN)) as u32;
        let event = call_full(c, EA_MEM_ALLOC_NAMED, &[8, NET_EVENT_TAG, ALLOC_FLAGS, 0])?;
        let ev = event as u32;
        c.sw(ev, 0x104);
        c.sw(ev.wrapping_add(4), VT_NET_EVENT);
        let head = rd32(c, lobby.wrapping_add(LOBBY_EVENT_LIST));
        let node = call_full(c, EA_MEM_ALLOC_NAMED, &[0xc, STL_BLOCK_TAG, ALLOC_FLAGS, 0])?;
        let n = node as u32;
        if n.wrapping_add(8) != 0 {
            c.sw(n.wrapping_add(8), event);
        }
        splice_event_node(c, head, n);
        let code = c.lw(msg.wrapping_add(8));
        c.sw(self_.wrapping_add(BUDDY_DISCONNECTED), 1);
        c.sw(self_.wrapping_add(BUDDY_ERROR), code);
        return Ok(code);
    }
    if kind != 0x636f_6e6e {
        return Ok(0x636f_6e6e);
    }
    let status = c.lw(msg.wrapping_add(4)) as u32;
    match status {
        2 | 3 | 4 | 6 => {
            let mi_error = c.lw(self_.wrapping_add(BUDDY_ERROR));
            if status == 6 {
                c.sw(self_.wrapping_add(BUDDY_ROSTER_DONE), 0);
            }
            c.sw(self_.wrapping_add(BUDDY_DISCONNECTED), 1);
            if mi_error == 0 {
                c.sw(self_.wrapping_add(BUDDY_ERROR), 1);
            }
            Ok(mi_error)
        }
        _ => Ok(3),
    }
}

// --- BuddyMan_OnRosterEvent (0x00261770). -----------------------------------------------------

/// `void BuddyMan_OnRosterEvent(BuddyMan* self, int* msg)` (0x261770): on the first `'endr'`
/// roster message (`self+0xe8 == 0`) add the stored message senders to the roster, set
/// `self+0xe8` and post a kind-0x107 event; otherwise post a kind-0x106 roster-changed event.
/// Returns the old final `v0` (the list head word, sign-extended).
pub fn buddy_man_on_roster_event(c: &mut Cpu, self_: u32, msg: u32) -> R<u64> {
    let kind = c.lw(msg);
    let first_endr = kind == 0x656e_6472 && c.lw(self_.wrapping_add(BUDDY_ROSTER_DONE)) == 0;
    let (event_type, lobby) = if first_endr {
        call_full(c, BUDDY_MAN_ADD_MESSAGE_SENDERS_TO_ROSTER, &[])?;
        c.sw(self_.wrapping_add(BUDDY_ROSTER_DONE), 1);
        let lobby = c.lw(gp(c, GP_LOBBY_MAN)) as u32;
        (0x107u32, lobby)
    } else {
        let lobby = c.lw(gp(c, GP_LOBBY_MAN)) as u32;
        (0x106u32, lobby)
    };
    let event = call_full(c, EA_MEM_ALLOC_NAMED, &[8, NET_EVENT_TAG, ALLOC_FLAGS, 0])?;
    let ev = event as u32;
    c.sw(ev, event_type as u64);
    c.sw(ev.wrapping_add(4), VT_NET_EVENT);
    let head = rd32(c, lobby.wrapping_add(LOBBY_EVENT_LIST));
    let node = call_full(c, EA_MEM_ALLOC_NAMED, &[0xc, STL_BLOCK_TAG, ALLOC_FLAGS, 0])?;
    let n = node as u32;
    if n.wrapping_add(8) != 0 {
        c.sw(n.wrapping_add(8), event);
    }
    Ok(splice_event_node(c, head, n))
}

// --- Roster add/remove replies (0x002618c0 / 0x00261970). -------------------------------------

/// Shared body of `BuddyMan_OnRosterAddReply` / `BuddyMan_OnRosterRemoveReply`: post an event of
/// `kind` to the lobby message list through an 8-byte event and a 12-byte node; returns the old
/// final `v0` (the list head word, sign-extended).
fn post_roster_reply_event(c: &mut Cpu, kind: u32) -> R<u64> {
    let lobby = c.lw(gp(c, GP_LOBBY_MAN)) as u32;
    let event = call_full(c, EA_MEM_ALLOC_NAMED, &[8, NET_EVENT_TAG, ALLOC_FLAGS, 0])?;
    let ev = event as u32;
    c.sw(ev, kind as u64);
    c.sw(ev.wrapping_add(4), VT_NET_EVENT);
    let head = rd32(c, lobby.wrapping_add(LOBBY_EVENT_LIST));
    let node = call_full(c, EA_MEM_ALLOC_NAMED, &[0xc, STL_BLOCK_TAG, ALLOC_FLAGS, 0])?;
    let n = node as u32;
    if n.wrapping_add(8) != 0 {
        c.sw(n.wrapping_add(8), event);
    }
    Ok(splice_event_node(c, head, n))
}

/// `void BuddyMan_OnRosterAddReply()` (0x2618c0): post a kind-0x10a roster-add event.
pub fn buddy_man_on_roster_add_reply(c: &mut Cpu) -> R<u64> {
    post_roster_reply_event(c, 0x10a)
}

/// `void BuddyMan_OnRosterRemoveReply()` (0x261970): post a kind-0x10b roster-remove event.
pub fn buddy_man_on_roster_remove_reply(c: &mut Cpu) -> R<u64> {
    post_roster_reply_event(c, 0x10b)
}

// --- BuddyMan_Connect (0x00261248, held under Rule 4). ---------------------------------------

/// `void BuddyMan_Connect(BuddyMan* self, char* name, int port, char* user, char* password,
/// char* resource)` (0x261248): create and configure the buddy API when absent, copy the
/// server/user/password strings into the object, store the port, clear the error/disconnected/
/// logged-in words, set the 30-second timeout and state 1, build the two stack `cBXString`
/// login strings, register with `BuddyApi_Connect` and destroy the strings.
///
/// Held under Rule 4: the two `cBXString` objects at the old frame's `sp+0` and `sp+0x10` are
/// written by legacy `cBXString_assign_cstr`/`AppendCStr` and their first words are read back
/// and passed across calls to legacy `BuddyApi_Connect` and `cBXString_dtor`.
pub fn buddy_man_connect(
    c: &mut Cpu,
    self_full: u64,
    name_full: u64,
    port_full: u64,
    user_full: u64,
    password_full: u64,
    resource_full: u64,
) -> R<()> {
    let self_ = self_full as u32;
    with_stack(c, 0x90, |c, base| -> R<()> {
        if c.lw(self_.wrapping_add(BUDDY_API)) == 0 {
            call_full(c, BUDDY_MAN_CREATE_API, &[self_full, resource_full])?;
            let lang = call_full(c, LOBBY_MAN_GET_LANGUAGE, &[])?;
            let api = c.lw(self_.wrapping_add(BUDDY_API));
            call_full(
                c,
                BUDDY_API_CONFIG,
                &[api, resource_full, 0x7373_7833, lang, 0],
            )?;
        }
        call_full(c, STRCMPY, &[self_full, name_full])?;
        c.sw(self_.wrapping_add(BUDDY_PORT), port_full);
        call_full(c, STRCMPY, &[sx(self_.wrapping_add(BUDDY_USER)), user_full])?;
        call_full(
            c,
            STRCMPY,
            &[sx(self_.wrapping_add(BUDDY_PASSWORD)), password_full],
        )?;
        let empty = c.lw(gp(c, GP_EMPTY_STRING));
        c.sw(self_.wrapping_add(BUDDY_ERROR), 0);
        c.sw(self_.wrapping_add(BUDDY_DISCONNECTED), 0);
        c.sw(self_.wrapping_add(BUDDY_LOGGED_IN), 0);
        c.sw(base, empty);
        c.sw(self_.wrapping_add(BUDDY_TIMEOUT), TIMEOUT_30 as u64);
        c.sw(self_.wrapping_add(BUDDY_STATE), 1);
        call_full(c, CBX_STRING_ASSIGN_CSTR, &[sx(base), user_full])?;
        call_full(c, CBX_STRING_APPEND_CSTR, &[sx(base), 0x004a_3330])?;
        call_full(c, CBX_STRING_APPEND_CSTR, &[sx(base), password_full])?;
        let empty = c.lw(gp(c, GP_EMPTY_STRING));
        let obj2 = base.wrapping_add(0x10);
        c.sw(obj2, empty);
        call_full(c, CBX_STRING_ASSIGN_CSTR, &[sx(obj2), 0x004a_3338])?;
        call_full(c, CBX_STRING_APPEND_CSTR, &[sx(obj2), resource_full])?;
        call_full(
            c,
            CBX_STRING_ASSIGN_CSTR,
            &[sx(self_.wrapping_add(BUDDY_RESOURCE)), resource_full],
        )?;
        let login = c.lw(base.wrapping_add(0x10));
        let api = c.lw(self_.wrapping_add(BUDDY_API));
        let login0 = c.lw(base);
        call_full(
            c,
            BUDDY_API_CONNECT,
            &[
                api,
                name_full,
                port_full,
                CONNECT_TIMEOUT,
                login0,
                login,
                CONNECT_THUNK,
                self_full,
            ],
        )?;
        call_full(c, CBX_STRING_DTOR, &[sx(obj2), 2])?;
        call_full(c, CBX_STRING_DTOR, &[sx(base), 2])?;
        Ok(())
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

fn a_lobby_man_on_rank_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_on_rank_reply(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_add_message_senders_to_roster(c: &mut Cpu) {
    match c.pc {
        ADDSEND_ENTRY => {
            let _ = buddy_man_add_message_senders_to_roster(c, false);
        }
        ADDSEND_BODY => {
            let _ = buddy_man_add_message_senders_to_roster(c, true);
        }
        pc => c.jump_out(pc, ADDSEND_ENTRY, ADDSEND_END),
    }
}

fn a_buddy_man_on_connect_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_on_connect_event(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_on_roster_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_on_roster_event(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_on_roster_add_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_on_roster_add_reply(c);
    done_u64(c, ra, r);
}

fn a_buddy_man_on_roster_remove_reply(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_on_roster_remove_reply(c);
    done_u64(c, ra, r);
}

/// Adapter of the held `BuddyMan_Connect` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_buddy_man_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_connect(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
///
/// `BuddyMan_Connect` (0x00261248) is held out under Rule 4 (the legacy `cBXString` objects in
/// the private guest frame; see the module header); its old body stays installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_0c68,
        a_lobby_man_on_rank_reply,
        "LobbyMan_OnRankReply",
    ),
    (
        0x0026_10d0,
        a_buddy_man_add_message_senders_to_roster,
        "BuddyMan_AddMessageSendersToRoster",
    ),
    (
        0x0026_15c8,
        a_buddy_man_on_connect_event,
        "BuddyMan_OnConnectEvent",
    ),
    (
        0x0026_1770,
        a_buddy_man_on_roster_event,
        "BuddyMan_OnRosterEvent",
    ),
    (
        0x0026_18c0,
        a_buddy_man_on_roster_add_reply,
        "BuddyMan_OnRosterAddReply",
    ),
    (
        0x0026_1970,
        a_buddy_man_on_roster_remove_reply,
        "BuddyMan_OnRosterRemoveReply",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_22`).
    const GATE: u32 = DATA + 0x2a40;
    const MAGIC: u32 = 0x5e21_0035;

    const RESULT: u32 = DATA + 0x10000; // u64 final v0
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x11000;

    // CFG words (fixture controls written by the test and counters updated by fakes).
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_CONN_CNT: u32 = 0x04;
    const CFG_GETMSG_CNT: u32 = 0x08;
    const CFG_FIND_CNT: u32 = 0x0c;
    const CFG_CREATE_CNT: u32 = 0x10;
    const CFG_RECONN_CNT: u32 = 0x14;
    const CFG_DISC_CNT: u32 = 0x18;
    const CFG_CHANGE_CNT: u32 = 0x1c;
    const CFG_ADDSEND_CNT: u32 = 0x20;
    const CFG_ASSIGN_CNT: u32 = 0x24;
    const CFG_APPEND_CNT: u32 = 0x28;
    const CFG_COUNT: u32 = 0x30; // u64 getMessageCount answer
    const CFG_CREATE_MGR: u32 = 0x38; // u32 written to gp+0x238 by Create
    const CFG_CONN_SCRIPT: u32 = 0x40; // 8 x u64 IsConnected answers
    const CFG_FIND_SCRIPT: u32 = 0x80; // 8 x u64 FindRosterEntry answers
    const CFG_RECONN_WRITE: u32 = 0xc0;
    const CFG_RECONN_MGR: u32 = 0xc4;
    const CFG_DISC_WRITE: u32 = 0xc8;
    const CFG_DISC_MGR: u32 = 0xcc;
    const CFG_ROSTER: u32 = 0xd0; // u64
    const CFG_LANG: u32 = 0xd8; // u64
    const CFG_CREATEAPI_API: u32 = 0xe0;
    const CFG_CREATEAPI_RET: u32 = 0xe8; // u64
    const CFG_PRESENCE_RET: u32 = 0xf0; // u64
    const CFG_SORT_RET: u32 = 0xf8; // u64
    const CFG_CONFIG_RET: u32 = 0x100; // u64
    const CFG_CONNECT_RET: u32 = 0x108; // u64
    const CFG_DTOR_RET: u32 = 0x110; // u64
    const CFG_ASSIGN_RET: u32 = 0x118; // u64
    const CFG_RECONN_RET: u32 = 0x120; // u64
    const CFG_DISC_RET: u32 = 0x128; // u64
    const CFG_CHANGE_RET: u32 = 0x130; // u64
    const CFG_ADDSEND_RET: u32 = 0x138; // u64
    const CFG_CHANGE_OUT: u32 = 0x140;
    const CFG_BE_RET: u32 = 0x148; // u64

    // Fixture objects, strings and the fake EA allocation heap: DATA + 0x20000 .. 0x24000.
    const SELF: u32 = DATA + 0x20000;
    const MSG: u32 = DATA + 0x20200;
    const LOBBY: u32 = DATA + 0x20300;
    const HEAD: u32 = DATA + 0x20400;
    const TAIL: u32 = HEAD + 0x80;
    const SSXAPP: u32 = DATA + 0x20500;
    const MGR: u32 = DATA + 0x20600;
    const MESSAGES: u32 = DATA + 0x20700;
    const HEAP: u32 = DATA + 0x22000;
    const STR_NAME: u32 = DATA + 0x23000;
    const STR_USER: u32 = DATA + 0x23100;
    const STR_PASS: u32 = DATA + 0x23200;
    const STR_RES: u32 = DATA + 0x23300;

    fn gpo(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg32(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn rnd64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_cfg(c: &mut Cpu, off: u32) {
        let v = cfg64(c, off);
        answer64(c, v);
    }

    fn write_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    fn full_lane(low: u32, seed: u32, r: &mut Rng) -> u64 {
        let hi = match seed % 4 {
            0 => 0u32,
            1 => r.next_u32(),
            2 => 0xdead_beef,
            _ => 0xffff_ffff,
        };
        ((hi as u64) << 32) | low as u64
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            answer_cfg(c, CFG_BE_RET);
        };
        fake_ea_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = cfg32(c, CFG_ALLOC_CNT);
            put32(c, CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
            let p = HEAP.wrapping_add(0x100 * (n % 8));
            answer64(c, p as u64);
        };
        fake_buddy_create s06 OVERRIDE_00260F80 f_00260f80__generated |c| {
            let n = cfg32(c, CFG_CREATE_CNT);
            put32(c, CFG + CFG_CREATE_CNT, n.wrapping_add(1));
            let mgr = cfg32(c, CFG_CREATE_MGR);
            put32(c, gpo(GP_BUDDY_MAN), mgr);
            answer64(c, mgr as u64);
        };
        fake_is_connected s06 OVERRIDE_00261460 f_00261460__generated |c| {
            let n = cfg32(c, CFG_CONN_CNT);
            put32(c, CFG + CFG_CONN_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_CONN_SCRIPT + 8 * (n % 8));
            answer64(c, v);
        };
        fake_reconnect s06 OVERRIDE_002613C8 f_002613c8__generated |c| {
            let n = cfg32(c, CFG_RECONN_CNT);
            put32(c, CFG + CFG_RECONN_CNT, n.wrapping_add(1));
            if cfg32(c, CFG_RECONN_WRITE) != 0 {
                let m = cfg32(c, CFG_RECONN_MGR);
                put32(c, gpo(GP_BUDDY_MAN), m);
            }
            answer_cfg(c, CFG_RECONN_RET);
        };
        fake_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated |c| {
            let n = cfg32(c, CFG_DISC_CNT);
            put32(c, CFG + CFG_DISC_CNT, n.wrapping_add(1));
            if cfg32(c, CFG_DISC_WRITE) != 0 {
                let m = cfg32(c, CFG_DISC_MGR);
                put32(c, gpo(GP_BUDDY_MAN), m);
            }
            answer_cfg(c, CFG_DISC_RET);
        };
        fake_get_message s07 OVERRIDE_00263630 f_00263630__generated |c| {
            let n = cfg32(c, CFG_GETMSG_CNT);
            put32(c, CFG + CFG_GETMSG_CNT, n.wrapping_add(1));
            let idx = c.g[A1][0] as u32;
            let p = MESSAGES.wrapping_add(0x20 * (idx % 4));
            answer64(c, p as u64);
        };
        fake_find_roster s07 OVERRIDE_00262468 f_00262468__generated |c| {
            let n = cfg32(c, CFG_FIND_CNT);
            put32(c, CFG + CFG_FIND_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_FIND_SCRIPT + 8 * (n % 8));
            answer64(c, v);
        };
        fake_change_roster s07 OVERRIDE_00261EF8 f_00261ef8__generated |c| {
            let n = cfg32(c, CFG_CHANGE_CNT);
            put32(c, CFG + CFG_CHANGE_CNT, n.wrapping_add(1));
            let out = c.g[A3][0] as u32;
            if out != 0 {
                let v = cfg32(c, CFG_CHANGE_OUT);
                c.bus.write32(out, v);
            }
            answer_cfg(c, CFG_CHANGE_RET);
        };
        fake_get_message_count s07 OVERRIDE_00262938 f_00262938__generated |c| {
            answer_cfg(c, CFG_COUNT);
        };
        fake_add_senders s06 OVERRIDE_002610D0 f_002610d0__generated |c| {
            let n = cfg32(c, CFG_ADDSEND_CNT);
            put32(c, CFG + CFG_ADDSEND_CNT, n.wrapping_add(1));
            answer_cfg(c, CFG_ADDSEND_RET);
        };
        fake_get_roster s14 OVERRIDE_003F0C90 f_003f0c90__generated |c| {
            answer_cfg(c, CFG_ROSTER);
        };
        fake_list_set_sort s14 OVERRIDE_003EE5A0 f_003ee5a0__generated |c| {
            answer_cfg(c, CFG_SORT_RET);
        };
        fake_set_presence s07 OVERRIDE_00262768 f_00262768__generated |c| {
            c.bus.write64(JOURNAL, c.g[T0][0]);
            c.bus.write64(JOURNAL + 8, c.g[T1][0]);
            answer_cfg(c, CFG_PRESENCE_RET);
        };
        fake_create_api s06 OVERRIDE_002614E8 f_002614e8__generated |c| {
            let self_ = c.g[A0][0] as u32;
            let api = cfg32(c, CFG_CREATEAPI_API);
            c.bus.write32(self_.wrapping_add(BUDDY_API), api);
            answer_cfg(c, CFG_CREATEAPI_RET);
        };
        fake_get_language s06 OVERRIDE_00259198 f_00259198__generated |c| {
            answer_cfg(c, CFG_LANG);
        };
        fake_config s14 OVERRIDE_003F0818 f_003f0818__generated |c| {
            c.bus.write64(JOURNAL + 0x40, c.g[A3][0]);
            c.bus.write64(JOURNAL + 0x48, c.g[T0][0]);
            answer_cfg(c, CFG_CONFIG_RET);
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            for i in 0..0x40u32 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
            }
            answer64(c, dst as u64);
        };
        fake_assign_cstr s10 OVERRIDE_003184E8 f_003184e8__generated |c| {
            let n = cfg32(c, CFG_ASSIGN_CNT);
            put32(c, CFG + CFG_ASSIGN_CNT, n.wrapping_add(1));
            let obj = c.g[A0][0] as u32;
            let w = 0x9000_0000u32.wrapping_add(n.wrapping_mul(0x100));
            c.bus.write32(obj, w);
            answer_cfg(c, CFG_ASSIGN_RET);
        };
        fake_append_cstr s10 OVERRIDE_00318910 f_00318910__generated |c| {
            let n = cfg32(c, CFG_APPEND_CNT);
            put32(c, CFG + CFG_APPEND_CNT, n.wrapping_add(1));
            let obj = c.g[A0][0] as u32;
            let w = 0x8000_0000u32.wrapping_add(n.wrapping_mul(0x200));
            c.bus.write32(obj, w);
            answer_cfg(c, CFG_ASSIGN_RET);
        };
        fake_connect_api s14 OVERRIDE_003F08E8 f_003f08e8__generated |c| {
            c.bus.write64(JOURNAL + 0x10, c.g[T0][0]);
            c.bus.write64(JOURNAL + 0x18, c.g[T1][0]);
            c.bus.write64(JOURNAL + 0x20, c.g[T2][0]);
            c.bus.write64(JOURNAL + 0x28, c.g[T3][0]);
            answer_cfg(c, CFG_CONNECT_RET);
        };
        fake_cbx_dtor s10 OVERRIDE_00318260 f_00318260__generated |c| {
            answer_cfg(c, CFG_DTOR_RET);
        };
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..0x60u32 {
            c.bus.write64(CFG + 8 * i, 0);
            c.bus.write64(JOURNAL + 8 * i, 0);
        }
        fill(c, &mut r, SELF, 0x200 / 4);
        fill(c, &mut r, MSG, 0x100 / 4);
        fill(c, &mut r, LOBBY, 0x100 / 4);
        fill(c, &mut r, HEAD, 0x40 / 4);
        fill(c, &mut r, TAIL, 0x40 / 4);
        fill(c, &mut r, SSXAPP, 0x100 / 4);
        fill(c, &mut r, MGR, 0x80 / 4);
        fill(c, &mut r, MESSAGES, 0x80 / 4);
        fill(c, &mut r, HEAP, 0x800 / 4);
        put32(c, SELF + LOBBY_EVENT_LIST, HEAD);
        put32(c, LOBBY + LOBBY_EVENT_LIST, HEAD);
        put32(c, HEAD + 4, TAIL);
        put32(c, TAIL, 0);
        put32(c, gpo(GP_LOBBY_MAN), LOBBY);
        put32(c, gpo(GP_BUDDY_MAN), MGR);
        put32(c, gpo(GP_SSX_APP), SSXAPP);
        put32(c, SSXAPP + 0x78, 0x8000_1234);
        put32(c, RANKED_FLAG, 0);
        put32(c, gpo(GP_EMPTY_STRING), 0x1234_5678);
        for i in 0..4u32 {
            put32(c, MESSAGES + 0x20 * i, DATA + 0x21000 + 0x10 * i);
        }
        for i in 0..8u32 {
            put64(c, CFG + CFG_CONN_SCRIPT + 8 * i, 0);
            put64(c, CFG + CFG_FIND_SCRIPT + 8 * i, 0);
        }
        r
    }

    // --- LobbyMan_OnRankReply. -------------------------------------------------------------
    // Branches: msg[2] == 0 (simple kind-0x101 path), msg[2] == 'rank' with the ranked flag
    // clear (simple) and set (error path), other status words (error path); error path posts
    // the kind-0x102 error event with the status word followed by a kind-0x101 event, splicing
    // both nodes; simple path posts one node. BE_GetInterface is called with a sign-extended
    // interface pointer and id 7; final v0 is the head word.

    wrapped!(old_rank_reply, ssx3_ee::s06::f_00260c68__generated);
    wrapped!(new_rank_reply, a_lobby_man_on_rank_reply);

    #[test]
    fn lobby_man_on_rank_reply_boundary() {
        fakes::boundary(old_rank_reply, new_rank_reply, 120, &|c, seed| {
            let mut r = base(c, seed, 0x0026_0c68);
            put64(c, CFG + CFG_BE_RET, rnd64(&mut r));
            let be = (r.next_u32() & 0x7fff_ffff) | 0x8000_0000;
            put32(c, SSXAPP + 0x78, be);
            let (status, flag) = match seed % 7 {
                0 => (0u32, r.next_u32()),
                1 => (0x7261_6e6b, 0),
                2 => (0x7261_6e6b, r.next_u32() | 1),
                3 => (0x7261_6e6b, 0x8000_0000),
                4 => (1, r.next_u32() | 1),
                5 => (0x8000_0000, r.next_u32() | 1),
                _ => (r.next_u32() | 0x8000_0000, r.next_u32()),
            };
            put32(c, MSG + 8, status);
            put32(c, RANKED_FLAG, flag);
            let self_full = ((r.next_u32() as u64) << 32) | SELF as u64;
            let msg_full = ((r.next_u32() as u64) << 32) | MSG as u64;
            c.g[A0][0] = self_full;
            c.g[A1][0] = msg_full;
            c.g[A2][0] = rnd64(&mut r);
            c.g[A3][0] = rnd64(&mut r);
            arm(c);
        });
    }

    // --- BuddyMan_AddMessageSendersToRoster. ----------------------------------------------
    // Branches: getMessageCount answers 0/1/2/3 (empty, one-step, multi-step message loops)
    // and negative signed 64-bit answers that must end the loop (including a negative answer
    // whose low word is 4); IsConnected answers zero, 1 and high-word-only nonzero (whole 64
    // test); manager singleton initially present or missing, Create leaving it missing or
    // setting it (with high-bit manager pointers), Reconnect/Disconnect changing it between
    // accessor steps, LobbyMan_Disconnect called when the manager is still missing; getMessage
    // returns messages 0..3; findRosterEntry answers found/not-found including the
    // noncanonical `0x0000_0000_ffff_ffff` (signed 64-bit positive, so found) and negative
    // high-word values; changeRosterEntry gets the sender name, kind 2, and the frame pointer
    // as its out record and is reached on the not-found branch. The dispatcher's event-unwind
    // back edge is not reached in the 60 Hz boundary fixture.

    wrapped!(old_add_senders, ssx3_ee::s06::f_002610d0__generated);
    wrapped!(new_add_senders, a_buddy_man_add_message_senders_to_roster);

    #[test]
    fn buddy_man_add_message_senders_to_roster_boundary() {
        fakes::boundary(old_add_senders, new_add_senders, 144, &|c, seed| {
            let mut r = base(c, seed, 0x0026_10d0);
            let init_mgr = if seed % 4 == 0 { 0 } else { MGR };
            put32(c, gpo(GP_BUDDY_MAN), init_mgr);
            let create_mgr = if (seed / 4) % 3 == 0 { 0 } else { MGR };
            put32(c, CFG + CFG_CREATE_MGR, create_mgr);
            put32(c, CFG + CFG_RECONN_WRITE, ((seed / 12) % 2) as u32);
            put32(
                c,
                CFG + CFG_RECONN_MGR,
                if (seed / 12) % 3 == 0 { 0 } else { MGR },
            );
            put32(c, CFG + CFG_DISC_WRITE, ((seed / 8) % 2) as u32);
            put32(
                c,
                CFG + CFG_DISC_MGR,
                if (seed / 8) % 4 == 0 { 0 } else { MGR },
            );
            for i in 0..8u32 {
                let conn = match ((seed as usize) + i as usize) % 4 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 1u64 << 32,
                    _ => 0xdead_beef_0000_0000u64,
                };
                put64(c, CFG + CFG_CONN_SCRIPT + 8 * i, conn);
                let find = match ((seed as usize) + i as usize) % 5 {
                    0 => sx((-1i32) as u32),
                    1 => 0u64,
                    2 => 0x0000_0000_ffff_ffffu64,
                    3 => 0xffff_ffff_0000_0000u64,
                    _ => 1u64,
                };
                put64(c, CFG + CFG_FIND_SCRIPT + 8 * i, find);
            }
            let count = match seed % 10 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff_ffff_ffff,
                5 => 0xffff_ffff_0000_0000,
                6 => 0x8000_0000_0000_0000,
                7 => 2,
                8 => 0xffff_ffff_0000_0004,
                _ => 0,
            };
            put64(c, CFG + CFG_COUNT, count);
            put32(c, CFG + CFG_CHANGE_OUT, r.next_u32());
            put64(c, CFG + CFG_CHANGE_RET, rnd64(&mut r));
            put64(c, CFG + CFG_ADDSEND_RET, rnd64(&mut r));
            put64(c, CFG + CFG_RECONN_RET, rnd64(&mut r));
            put64(c, CFG + CFG_DISC_RET, rnd64(&mut r));
            c.g[A0][0] = rnd64(&mut r);
            c.g[A1][0] = rnd64(&mut r);
            c.g[A2][0] = rnd64(&mut r);
            c.g[A3][0] = rnd64(&mut r);
            arm(c);
        });
    }

    // --- BuddyMan_OnConnectEvent. ----------------------------------------------------------
    // Branches: msg[0] == 'auth' with msg[2] == 0 (GetRoster with forward whole self, sort with
    // compare pointer, SetPresence with lanes 1 and t0/t1 zero journal, mState/mLoggedIn stores,
    // v0 = 1) and msg[2] nonzero (error event 0x104 with error word, node splice, miError/
    // mbDisconnected stores, v0 = sign-extended msg[2]); msg[0] == 'conn' statuses 2, 3, 4 and 6
    // with miError 0 and nonzero (including high-bit sign extension), status 6 clearing
    // mbRosterDone, and unknown statuses producing v0 = 3; unknown msg[0] producing v0 =
    // 'conn'. `self` high words are forwarded whole.

    wrapped!(old_on_connect, ssx3_ee::s06::f_002615c8__generated);
    wrapped!(new_on_connect, a_buddy_man_on_connect_event);

    #[test]
    fn buddy_man_on_connect_event_boundary() {
        fakes::boundary(old_on_connect, new_on_connect, 144, &|c, seed| {
            let mut r = base(c, seed, 0x0026_15c8);
            let self_full = full_lane(SELF, seed, &mut r);
            let api = match seed % 3 {
                0 => 0u32,
                1 => 0x8000_1234,
                _ => r.next_u32() | 0x8000_0000,
            };
            put32(c, SELF + BUDDY_API, api);
            put32(c, SELF + BUDDY_ERROR, 0);
            put32(c, SELF + BUDDY_DISCONNECTED, r.next_u32() | 1);
            put32(c, SELF + BUDDY_ROSTER_DONE, r.next_u32() | 1);
            put32(c, SELF + BUDDY_ROSTER, r.next_u32());
            put32(c, SELF + BUDDY_STATE, r.next_u32() | 1);
            put32(c, SELF + BUDDY_LOGGED_IN, r.next_u32() | 1);
            let roster = full_lane(r.next_u32(), seed / 2, &mut r);
            put64(c, CFG + CFG_ROSTER, roster);
            put64(c, CFG + CFG_SORT_RET, rnd64(&mut r));
            put64(c, CFG + CFG_PRESENCE_RET, rnd64(&mut r));
            let (kind, status, code) = match seed % 12 {
                0 => (0x6175_7468u32, r.next_u32(), 0u32),
                1 | 2 => (0x6175_7468, r.next_u32(), r.next_u32() | 0x8000_0000),
                3 => (0x6175_7468, r.next_u32(), 1),
                4 => {
                    put32(c, SELF + BUDDY_ERROR, 0);
                    (0x636f_6e6e, 2, r.next_u32())
                }
                5 => {
                    put32(c, SELF + BUDDY_ERROR, 0x8000_0000);
                    (0x636f_6e6e, 2, r.next_u32())
                }
                6 => {
                    put32(c, SELF + BUDDY_ERROR, r.next_u32() | 1);
                    (0x636f_6e6e, 3, r.next_u32())
                }
                7 => {
                    put32(c, SELF + BUDDY_ERROR, 0);
                    (0x636f_6e6e, 4, r.next_u32())
                }
                8 => {
                    put32(c, SELF + BUDDY_ERROR, 0);
                    put32(c, SELF + BUDDY_ROSTER_DONE, r.next_u32() | 1);
                    (0x636f_6e6e, 6, r.next_u32())
                }
                9 => {
                    put32(c, SELF + BUDDY_ERROR, 0x8000_0000);
                    put32(c, SELF + BUDDY_ROSTER_DONE, r.next_u32() | 1);
                    (0x636f_6e6e, 6, r.next_u32())
                }
                10 => (
                    0x636f_6e6e,
                    [0u32, 1, 5, 7, 0x8000_0002][(seed as usize / 12) % 5],
                    r.next_u32(),
                ),
                _ => (
                    [0x1234_5678u32, 0, 0x656e_6472, 0x8000_0000][(seed as usize / 12) % 4],
                    r.next_u32(),
                    r.next_u32(),
                ),
            };
            put32(c, MSG, kind);
            put32(c, MSG + 4, status);
            put32(c, MSG + 8, code);
            let msg_full = ((r.next_u32() as u64) << 32) | MSG as u64;
            c.g[A0][0] = self_full;
            c.g[A1][0] = msg_full;
            c.g[A2][0] = rnd64(&mut r);
            c.g[A3][0] = rnd64(&mut r);
            arm(c);
        });
    }

    // --- BuddyMan_OnRosterEvent. -----------------------------------------------------------
    // Branches: first 'endr' (mbRosterDone == 0) adds the message senders, sets mbRosterDone
    // and posts a 0x107 event; already-done 'endr' and non-'endr' messages post a 0x106 event;
    // both allocate an event and a node, splice into the lobby list, and return the head word.

    wrapped!(old_on_roster, ssx3_ee::s06::f_00261770__generated);
    wrapped!(new_on_roster, a_buddy_man_on_roster_event);

    #[test]
    fn buddy_man_on_roster_event_boundary() {
        fakes::boundary(old_on_roster, new_on_roster, 96, &|c, seed| {
            let mut r = base(c, seed, 0x0026_1770);
            let endr = seed % 3 != 2;
            let done = if endr {
                ((seed / 3) % 2) as u32
            } else {
                r.next_u32() | 1
            };
            put32(
                c,
                MSG,
                if endr {
                    0x656e_6472
                } else {
                    r.next_u32() | 0x8000_0000
                },
            );
            put32(c, SELF + BUDDY_ROSTER_DONE, done);
            put64(c, CFG + CFG_ADDSEND_RET, rnd64(&mut r));
            let self_full = ((r.next_u32() as u64) << 32) | SELF as u64;
            let msg_full = ((r.next_u32() as u64) << 32) | MSG as u64;
            c.g[A0][0] = self_full;
            c.g[A1][0] = msg_full;
            c.g[A2][0] = rnd64(&mut r);
            c.g[A3][0] = rnd64(&mut r);
            arm(c);
        });
    }

    // --- BuddyMan_OnRosterAddReply / OnRosterRemoveReply. ---------------------------------
    // Branches: both post their event (0x10a / 0x10b) with the net-event vtable through an
    // 8-byte allocation and a 12-byte node spliced into the lobby list; incoming arguments are
    // ignored; final v0 is the head word.

    wrapped!(old_on_add, ssx3_ee::s06::f_002618c0__generated);
    wrapped!(new_on_add, a_buddy_man_on_roster_add_reply);

    #[test]
    fn buddy_man_on_roster_add_reply_boundary() {
        fakes::boundary(old_on_add, new_on_add, 64, &|c, seed| {
            let mut r = base(c, seed, 0x0026_18c0);
            c.g[A0][0] = rnd64(&mut r);
            c.g[A1][0] = rnd64(&mut r);
            c.g[A2][0] = rnd64(&mut r);
            c.g[A3][0] = rnd64(&mut r);
            arm(c);
        });
    }

    wrapped!(old_on_remove, ssx3_ee::s06::f_00261970__generated);
    wrapped!(new_on_remove, a_buddy_man_on_roster_remove_reply);

    #[test]
    fn buddy_man_on_roster_remove_reply_boundary() {
        fakes::boundary(old_on_remove, new_on_remove, 64, &|c, seed| {
            let mut r = base(c, seed, 0x0026_1970);
            c.g[A0][0] = rnd64(&mut r);
            c.g[A1][0] = rnd64(&mut r);
            c.g[A2][0] = rnd64(&mut r);
            c.g[A3][0] = rnd64(&mut r);
            arm(c);
        });
    }

    // --- BuddyMan_Connect (held under Rule 4). --------------------------------------------
    // Branches: mpBuddyApi already present (no CreateApi/GetLanguage/Config) and empty (calls
    // CreateApi with whole self/resource, GetLanguage whose whole noncanonical answer is
    // forwarded into Config A3, Config with `ssx3` and t0 0); three strcpy calls with whole
    // name/user/password lanes and computed destination addresses; the two stack cBXString
    // objects initialised with gp+0xda0 and mutated by assign/append fakes, then their first
    // words read back into t0/t1 of BuddyApi_Connect and journaled; dtor calls; final v0 is the
    // last callee's answer. Held under Rule 4: the stack cBXString objects are legacy-written
    // and passed across calls.

    wrapped!(old_connect, ssx3_ee::s06::f_00261248__generated);
    wrapped!(new_connect, a_buddy_man_connect);

    #[test]
    fn buddy_man_connect_boundary() {
        fakes::boundary(old_connect, new_connect, 64, &|c, seed| {
            let mut r = base(c, seed, 0x0026_1248);
            write_cstr(c, STR_NAME, b"srv");
            write_cstr(c, STR_USER, b"usr");
            write_cstr(c, STR_PASS, b"pw");
            write_cstr(c, STR_RES, b"res");
            put32(
                c,
                SELF + BUDDY_API,
                if seed % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 0x8000_0000
                },
            );
            put32(c, CFG + CFG_CREATEAPI_API, r.next_u32() | 0x8000_0000);
            put64(c, CFG + CFG_CREATEAPI_RET, rnd64(&mut r));
            put64(c, CFG + CFG_LANG, rnd64(&mut r));
            put64(c, CFG + CFG_CONFIG_RET, rnd64(&mut r));
            put64(c, CFG + CFG_CONNECT_RET, rnd64(&mut r));
            put64(c, CFG + CFG_DTOR_RET, rnd64(&mut r));
            put64(c, CFG + CFG_ASSIGN_RET, rnd64(&mut r));
            put32(c, gpo(GP_EMPTY_STRING), r.next_u32() | 0x8000_0000);
            let self_full = full_lane(SELF, seed, &mut r);
            let name_full = full_lane(STR_NAME, seed / 2, &mut r);
            let port_full = full_lane(r.next_u32(), seed / 3, &mut r);
            let user_full = full_lane(STR_USER, seed / 4, &mut r);
            let password_full = full_lane(STR_PASS, seed, &mut r);
            let resource_full = full_lane(STR_RES, seed / 5, &mut r);
            c.g[A0][0] = self_full;
            c.g[A1][0] = name_full;
            c.g[A2][0] = port_full;
            c.g[A3][0] = user_full;
            c.g[T0][0] = password_full;
            c.g[T1][0] = resource_full;
            c.g[T2][0] = rnd64(&mut r);
            c.g[T3][0] = rnd64(&mut r);
            arm(c);
        });
    }
}
