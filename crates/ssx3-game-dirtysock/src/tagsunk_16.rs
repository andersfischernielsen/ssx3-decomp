//! `tagsunk_16` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-16`): the lobby manager's per-frame driver and its connect
//! entry point.
//!
//! `LobbyMan` state and the event/message records stay in guest RAM at their addresses and
//! layouts, reached through the named offsets below. Calls to every other function stay
//! `gcall`/`call_full` calls by address (same-file calls included) so the call logs match the
//! generated twins'. Every register lane the old body passes (whole 64-bit pointers/returns
//! and the `t0` self lane of `LobbyApi_Connect`) is passed explicitly.
//!
//! The event messages and list nodes are assembled in Rust locals and written to the
//! allocated guest objects; `post_event8`/`post_error_*`/`link_to_sentinel` reproduce the old
//! store order, sentinel snapshot and link writes. Floats use `FpuF32` bit-for-bit (the
//! countdown update `timer < countdown - 1.0f`, the `< 0` timeout checks and the two timer
//! decrements by `app+0x14`, including the re-read of `app+0x14` after the first store so an
//! alias sees the store).
//!
//! Rule 4: no private guest-stack scratch is used by either function; the old `sp+0`/
//! `sp+0x10` words only held values typed code itself computed and are Rust locals here.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, event
//! delivery timing at the drain loop's back edge (native code charges no cycles; the 60 Hz
//! boundary fixtures never make an event due), and stale trailing argument registers for
//! callees that ignore them. The placement-new skip branch (`node + 8 == 0`, only taken for
//! an allocator answer of `0xfffffff8`) is kept in the typed code but not exercised by the
//! fixtures. Kernel services: none (all callees are guest calls by address).

use crate::abi::{arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_API_UPDATE: u32 = 0x003e_95c8;
const LOBBY_API_GET_EVENT: u32 = 0x003e_8fb8;
const LOBBY_API_GET_RECORD: u32 = 0x003e_8a70;
const LOBBY_API_CONNECT: u32 = 0x003e_8260;
const LOBBY_MAN_CREATE_PEER_TABLE: u32 = 0x0025_a650;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const LOBBY_MAN_CREATE_LOBBY_API: u32 = 0x0025_a948;
const LOBBY_MAN_CANCEL_CHALLENGE: u32 = 0x0025_f628;
const LOBBY_MAN_CANCEL_QUICK_PLAY: u32 = 0x0025_eed8;
const BUDDY_MAN_DISCONNECT: u32 = 0x0026_1408;
const BUDDY_MAN_CREATE: u32 = 0x0026_0f80;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_MAN_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_MAN_HAS_CHALLENGER: u32 = 0x0026_3128;
const BUDDY_MAN_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const BUDDY_MAN_UPDATE: u32 = 0x0026_1490;
const NET_GET_GAME_SETUP: u32 = 0x0025_91d0;
const NET_ABORT_GAME_SETUP: u32 = 0x0026_3ba8;
const COMM_HAS_CHANNEL: u32 = 0x0025_5d38;
const COMM_CLOSE_CHANNEL: u32 = 0x0025_5cc8;
const LOBBY_LIST_SORT: u32 = 0x003e_e620;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const CBXSTRING_CTOR_CSTR: u32 = 0x0031_82d8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const LOBBY_MENU_EVENT_HOOK: u32 = 0x0017_d260;
const SOCKET_LOOKUP: u32 = 0x003f_3a98;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `LobbyMan` fields (`include/online/lobbyman.h`).
const LOBBY_STATE: u32 = 0x00; // mState
const LOBBY_ADDRESS: u32 = 0x04; // mAddress
const LOBBY_SORT_PENDING: u32 = 0x0c; // mSortPending
const LOBBY_DISCONNECT_PENDING: u32 = 0x10; // mDisconnectPending
const LOBBY_DIRECT: u32 = 0x14; // mDirect
const LOBBY_CHALLENGE_ACTIVE: u32 = 0x44; // mChallengeActive
const LOBBY_LOBBY_API: u32 = 0x54; // mpLobbyApi
const LOBBY_CONN: u32 = 0x58; // mpConn
const LOBBY_ROOM_LIST: u32 = 0x5c; // mpRoomList
const LOBBY_USER_LIST: u32 = 0x60; // mpUserList
const LOBBY_PEER_NAME: u32 = 0x98; // mPeerName
const LOBBY_TIMER: u32 = 0xe0; // mTimeout
const LOBBY_TIMER2: u32 = 0xe4; // mTimeout2
const LOBBY_HOST: u32 = 0xe8; // mHostName
const LOBBY_EVENT_LIST: u32 = 0xec; // mEventList
const LOBBY_EVENT_HEAD: u32 = 0xf0; // mEventList.mpHead

/// `gp`-relative globals.
const GP_BUDDY_MAN: u32 = 0x238;
const GP_CHALLENGE_COUNTDOWN: u32 = 0x2064;
const GP_APP: u32 = 0x848;
const GP_COMM_SYSTEM: u32 = 0x238;
const GP_LOBBY_MAN: u32 = 0xc8;
const GP_CONNECT_ADDR: u32 = 0xd8;

/// Event record types and vtables.
const EVENT_TAG_NET: u32 = 0x115;
const EVENT_TAG_CONNECTED: u32 = 0xda;
const EVENT_TAG_ERROR: u32 = 0x102;
const EVENT_TAG_BUDDY_ERROR: u32 = 0x103;
const EVENT_TAG_CHALLENGE_DONE: u32 = 0x112;
const EVENT_TAG_QUICKPLAY_DONE: u32 = 0xe6;
const EVENT_TAG_CONNECT: u32 = 0xc8;
const VT_EVENT: u32 = 0x4812b0;
const VT_ERROR_EVENT: u32 = 0x481290;
const VT_BUDDY_EVENT: u32 = 0x481270;
const VT_DOWN_EVENT: u32 = 0x4811b0;
const STATUS_DOWN: u32 = 0x646f_776e; // "down"
const STATUS_DNSF: u32 = 0x646e_7366; // "dnsf"
const STATUS_TIME: u32 = 0x7469_6d65; // "time"

/// Allocation names and the shared pool flag.
const ALLOC_NAME_EVENT: u32 = 0x0048_0488; // "NetEvent"
const ALLOC_NAME_NODE: u32 = 0x0048_04a8; // "StlBlock"
const ALLOC_FLAGS: u32 = 0x2000_0000;

/// Port and callback arg passed to `LobbyApi_Connect`, plus the fixed 30.0f timeout.
const CONNECT_PORT: u32 = 0x2af8;
const CONNECT_CALLBACK: u32 = 0x0027_0000u32.wrapping_sub(0x7458); // 0x268ba8
const CONNECT_TIMEOUT: u32 = 0x41f0_0000; // 30.0f

/// Loop back-edge head of the message-drain loop.
const DRAIN_LOOP_HEAD: u32 = 0x0025_b578;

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
fn gp_plus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

#[inline]
fn rd_gp_plus(c: &mut Cpu, off: u32) -> u32 {
    let a = gp_plus(c, off);
    rd32(c, a)
}

#[inline]
fn rd_gp_minus(c: &mut Cpu, off: u32) -> u32 {
    let a = gp_minus(c, off);
    rd32(c, a)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return
/// its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `EA_MemAllocNamed(size, name, 0x20000000, 0)`; returns the low 32-bit pointer.
fn alloc(c: &mut Cpu, size: u32, name: u32) -> R<u32> {
    let v = call_full(
        c,
        MEM_ALLOC_NAMED,
        [size as u64, name as u64, ALLOC_FLAGS as u64, 0, 0, 0, 0, 0],
    )?;
    Ok(v as u32)
}

/// Link `node` at the tail of the doubly linked list whose sentinel is `sentinel` (`next` at
/// `+0`, `prev` at `+4`), with the old snapshot and reload order.
fn link_to_sentinel(c: &mut Cpu, node: u32, sentinel: u32) {
    wr32(c, node, sentinel);
    let v1 = rd32(c, sentinel.wrapping_add(4));
    wr32(c, node.wrapping_add(4), v1);
    let a0 = rd32(c, sentinel.wrapping_add(4));
    wr32(c, a0, node);
    wr32(c, sentinel.wrapping_add(4), node);
}

/// Build an 8-byte `{tag, VT_EVENT}` message, allocate its 12-byte node and link it into
/// `self->mEventList`. Returns the sentinel pointer the old body leaves in `v0`.
fn post_event8(c: &mut Cpu, self_: u32, tag: u32) -> R<u32> {
    let msg = alloc(c, 8, ALLOC_NAME_EVENT)?;
    let sentinel = rd32(c, self_.wrapping_add(LOBBY_EVENT_HEAD));
    wr32(c, msg, tag);
    wr32(c, msg.wrapping_add(4), VT_EVENT);
    let node = alloc(c, 0xc, ALLOC_NAME_NODE)?;
    if sx(node.wrapping_add(8)) != 0 {
        wr32(c, node.wrapping_add(8), msg);
    }
    link_to_sentinel(c, node, sentinel);
    Ok(sentinel)
}

/// Build a 12-byte error message (size written at `+8`, tag, `{VT_ERROR_EVENT}`) whose fields
/// are stored in the old `+8, +0, +4` order, then allocate and link its node.
fn post_error_status_first(c: &mut Cpu, self_: u32, tag: u32, status: u32, vtable: u32) -> R<()> {
    let msg = alloc(c, 0xc, ALLOC_NAME_EVENT)?;
    let sentinel = rd32(c, self_.wrapping_add(LOBBY_EVENT_HEAD));
    wr32(c, msg.wrapping_add(8), status);
    wr32(c, msg, tag);
    wr32(c, msg.wrapping_add(4), vtable);
    let node = alloc(c, 0xc, ALLOC_NAME_NODE)?;
    if sx(node.wrapping_add(8)) != 0 {
        wr32(c, node.wrapping_add(8), msg);
    }
    link_to_sentinel(c, node, sentinel);
    Ok(())
}

/// The shared close path: if `self->mpConn` exists call its `+0xc` virtual method with the
/// connection as `this`, then clear the field.
fn close_conn(c: &mut Cpu, self_: u32) -> R<()> {
    let conn = rd32(c, self_.wrapping_add(LOBBY_CONN));
    if conn == 0 {
        return Ok(());
    }
    let vfn = rd32(c, conn.wrapping_add(0xc));
    let _ = call_full(c, vfn, [sx(conn), 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, self_.wrapping_add(LOBBY_CONN), 0);
    Ok(())
}

/// Countdown update shared by states 0x17 and 0x18: `f0 = countdown - 1.0f`, store `timer`
/// into `gp+0x2064` when `timer < f0`, and return `timer < 0.0f`.
fn bump_challenge_countdown(c: &mut Cpu, self_: u32) -> bool {
    let countdown = FpuF32(rd32(c, gp_plus(c, GP_CHALLENGE_COUNTDOWN)));
    let timer = FpuF32(rd32(c, self_.wrapping_add(LOBBY_TIMER)));
    let f0 = countdown - FpuF32::ONE;
    if timer.lt(f0) {
        let at = gp_plus(c, GP_CHALLENGE_COUNTDOWN);
        wr32(c, at, timer.0);
    }
    timer.lt(FpuF32::ZERO)
}

// --- LobbyMan_Update. --------------------------------------------------------------------------

/// `void LobbyMan_Update(LobbyMan* self)` (0x25ac50): pump the lobby API when present, run
/// the connection state machine, post reply/error messages onto the event list, update the
/// buddy manager and drain the event list through the UI hook. Returns the sentinel pointer
/// left in `v0` (the old epilogue's last load).
pub fn lobby_man_update(c: &mut Cpu, self_: u64) -> R<u32> {
    let s = self_ as u32;
    let api = rd32(c, s.wrapping_add(LOBBY_LOBBY_API));
    if api != 0 {
        let _ = call_full(c, LOBBY_API_UPDATE, [sx(api), 0, 0, 0, 0, 0, 0, 0])?;
        let api2 = rd32(c, s.wrapping_add(LOBBY_LOBBY_API));
        let event = call_full(c, LOBBY_API_GET_EVENT, [sx(api2), 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, LOBBY_MAN_CREATE_PEER_TABLE, [self_, 0, 0, 0, 0, 0, 0, 0])?;
        let disc = rd32(c, s.wrapping_add(LOBBY_DISCONNECT_PENDING));
        if disc != 0 {
            wr32(c, s.wrapping_add(LOBBY_DISCONNECT_PENDING), 0);
            let _ = call_full(c, LOBBY_MAN_DISCONNECT, [self_, 0, 0, 0, 0, 0, 0, 0])?;
            let _ = post_event8(c, s, EVENT_TAG_NET)?;
        } else {
            let state = rd32(c, s.wrapping_add(LOBBY_STATE));
            if state == 2 {
                let conn = rd32(c, s.wrapping_add(LOBBY_CONN));
                let vfn = rd32(c, conn.wrapping_add(8));
                let poll_ret = call_full(c, vfn, [sx(conn), 0, 0, 0, 0, 0, 0, 0])?;
                if (poll_ret as i64) <= 0 {
                    if (poll_ret as i64) < 0 {
                        let _ = call_full(c, LOBBY_MAN_DISCONNECT, [self_, 0, 0, 0, 0, 0, 0, 0])?;
                        post_error_status_first(
                            c,
                            s,
                            EVENT_TAG_ERROR,
                            STATUS_DNSF,
                            VT_ERROR_EVENT,
                        )?;
                        close_conn(c, s)?;
                    }
                    // poll_ret == 0: leave the state machine where it is.
                } else {
                    let conn2 = rd32(c, s.wrapping_add(LOBBY_CONN));
                    let addr = rd32(c, conn2.wrapping_add(4));
                    let api = rd32(c, s.wrapping_add(LOBBY_LOBBY_API));
                    wr32(c, s.wrapping_add(LOBBY_ADDRESS), addr);
                    let ga = gp_minus(c, GP_CONNECT_ADDR);
                    wr32(c, ga, addr);
                    wr32(c, s.wrapping_add(LOBBY_STATE), 3);
                    wr32(c, s.wrapping_add(LOBBY_TIMER), CONNECT_TIMEOUT);
                    let _ = call_full(
                        c,
                        LOBBY_API_CONNECT,
                        [
                            sx(api),
                            sx(addr),
                            CONNECT_PORT as u64,
                            sx(CONNECT_CALLBACK),
                            self_,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    close_conn(c, s)?;
                }
            } else if state == 3 {
                if event != 0x400 {
                    let timer = FpuF32(rd32(c, s.wrapping_add(LOBBY_TIMER)));
                    if timer.lt(FpuF32::ZERO) {
                        let _ = call_full(c, LOBBY_MAN_DISCONNECT, [self_, 0, 0, 0, 0, 0, 0, 0])?;
                        post_error_status_first(
                            c,
                            s,
                            EVENT_TAG_ERROR,
                            STATUS_TIME,
                            VT_ERROR_EVENT,
                        )?;
                        close_conn(c, s)?;
                    }
                } else {
                    let api = rd32(c, s.wrapping_add(LOBBY_LOBBY_API));
                    let record = call_full(
                        c,
                        LOBBY_API_GET_RECORD,
                        [sx(api), STATUS_DOWN as u64, 0, 0, 0, 0, 0, 0],
                    )?;
                    let msg = alloc(c, 0x10, ALLOC_NAME_EVENT)?;
                    wr32(c, msg, EVENT_TAG_ERROR);
                    wr32(c, msg.wrapping_add(4), VT_DOWN_EVENT);
                    wr32(c, msg.wrapping_add(8), STATUS_DOWN);
                    let _ = call_full(
                        c,
                        CBXSTRING_CTOR_CSTR,
                        [sx(msg.wrapping_add(0xc)), record, 0, 0, 0, 0, 0, 0],
                    )?;
                    let sentinel = rd32(c, s.wrapping_add(LOBBY_EVENT_HEAD));
                    let node = alloc(c, 0xc, ALLOC_NAME_NODE)?;
                    if sx(node.wrapping_add(8)) != 0 {
                        wr32(c, node.wrapping_add(8), msg);
                    }
                    link_to_sentinel(c, node, sentinel);
                    let _ = call_full(c, LOBBY_MAN_DISCONNECT, [self_, 0, 0, 0, 0, 0, 0, 0])?;
                }
            } else if state == 0x1a {
                let buddy = rd_gp_plus(c, GP_BUDDY_MAN);
                let err = rd32(c, buddy.wrapping_add(0xd0));
                if err != 0 {
                    let _ = call_full(c, BUDDY_MAN_DISCONNECT, [sx(buddy), 0, 0, 0, 0, 0, 0, 0])?;
                    let msg = alloc(c, 0xc, ALLOC_NAME_EVENT)?;
                    let buddy2 = rd_gp_plus(c, GP_BUDDY_MAN);
                    let status = rd32(c, buddy2.wrapping_add(0xd0));
                    let sentinel = rd32(c, s.wrapping_add(LOBBY_EVENT_HEAD));
                    wr32(c, msg.wrapping_add(4), VT_BUDDY_EVENT);
                    wr32(c, msg.wrapping_add(8), status);
                    wr32(c, msg, EVENT_TAG_BUDDY_ERROR);
                    let node = alloc(c, 0xc, ALLOC_NAME_NODE)?;
                    if sx(node.wrapping_add(8)) != 0 {
                        wr32(c, node.wrapping_add(8), msg);
                    }
                    link_to_sentinel(c, node, sentinel);
                } else {
                    let r = call_full(c, BUDDY_MAN_IS_CONNECTED, [sx(buddy), 0, 0, 0, 0, 0, 0, 0])?;
                    if r != 0 {
                        wr32(c, s.wrapping_add(LOBBY_STATE), 1);
                        let _ = post_event8(c, s, EVENT_TAG_CONNECTED)?;
                    }
                }
            } else if state == 0x16 {
                // State 0x16 has no handler; the old chain falls through to the state reload.
            } else if state == 0x17 {
                if bump_challenge_countdown(c, s) {
                    if rd_gp_plus(c, GP_BUDDY_MAN) == 0 {
                        let _ = call_full(c, BUDDY_MAN_CREATE, [0; 8])?;
                    }
                    let a0 = rd_gp_plus(c, GP_BUDDY_MAN);
                    let connected =
                        call_full(c, BUDDY_MAN_IS_CONNECTED, [sx(a0), 0, 0, 0, 0, 0, 0, 0])?;
                    let mut v0 = rd_gp_plus(c, GP_BUDDY_MAN);
                    if connected == 0 {
                        let a0r = rd_gp_plus(c, GP_BUDDY_MAN);
                        let _ = call_full(c, BUDDY_MAN_RECONNECT, [sx(a0r), 0, 0, 0, 0, 0, 0, 0])?;
                        v0 = rd_gp_plus(c, GP_BUDDY_MAN);
                    }
                    if v0 == 0 {
                        let lobby = rd_gp_minus(c, GP_LOBBY_MAN);
                        let _ =
                            call_full(c, LOBBY_MAN_DISCONNECT, [sx(lobby), 0, 0, 0, 0, 0, 0, 0])?;
                    }
                    let a0has = rd_gp_plus(c, GP_BUDDY_MAN);
                    let peer = rd32(c, s.wrapping_add(LOBBY_PEER_NAME));
                    let has = call_full(
                        c,
                        BUDDY_MAN_HAS_CHALLENGER,
                        [sx(a0has), sx(peer), 0, 0, 0, 0, 0, 0],
                    )?;
                    let v0b = rd_gp_plus(c, GP_BUDDY_MAN);
                    if has != 0 {
                        if v0b == 0 {
                            let _ = call_full(c, BUDDY_MAN_CREATE, [0; 8])?;
                        }
                        let a0c = rd_gp_plus(c, GP_BUDDY_MAN);
                        let connected2 =
                            call_full(c, BUDDY_MAN_IS_CONNECTED, [sx(a0c), 0, 0, 0, 0, 0, 0, 0])?;
                        let mut v0c = rd_gp_plus(c, GP_BUDDY_MAN);
                        if connected2 == 0 {
                            let a0r = rd_gp_plus(c, GP_BUDDY_MAN);
                            let _ =
                                call_full(c, BUDDY_MAN_RECONNECT, [sx(a0r), 0, 0, 0, 0, 0, 0, 0])?;
                            v0c = rd_gp_plus(c, GP_BUDDY_MAN);
                        }
                        if v0c == 0 {
                            let lobby = rd_gp_minus(c, GP_LOBBY_MAN);
                            let _ = call_full(
                                c,
                                LOBBY_MAN_DISCONNECT,
                                [sx(lobby), 0, 0, 0, 0, 0, 0, 0],
                            )?;
                        }
                        let a0rem = rd_gp_plus(c, GP_BUDDY_MAN);
                        let peer2 = rd32(c, s.wrapping_add(LOBBY_PEER_NAME));
                        let _ = call_full(
                            c,
                            BUDDY_MAN_REMOVE_CHALLENGER,
                            [sx(a0rem), sx(peer2), 0, 0, 0, 0, 0, 0],
                        )?;
                    }
                    let _ = post_event8(c, s, EVENT_TAG_CHALLENGE_DONE)?;
                    wr32(c, s.wrapping_add(LOBBY_STATE), 1);
                }
            } else if state == 0x18 {
                if bump_challenge_countdown(c, s) {
                    let _ = post_event8(c, s, EVENT_TAG_CHALLENGE_DONE)?;
                    let _ = call_full(c, LOBBY_MAN_CANCEL_CHALLENGE, [self_, 0, 1, 0, 0, 0, 0, 0])?;
                }
            } else if state == 0x14 {
                let timer = FpuF32(rd32(c, s.wrapping_add(LOBBY_TIMER)));
                if timer.lt(FpuF32::ZERO) {
                    let _ = post_event8(c, s, EVENT_TAG_QUICKPLAY_DONE)?;
                    let _ =
                        call_full(c, LOBBY_MAN_CANCEL_QUICK_PLAY, [self_, 0, 0, 0, 0, 0, 0, 0])?;
                }
            } else if state == 0x19 {
                // State 0x19 has no handler.
            } else {
                // States other than 1, and state 1 with an active challenge, run the timeout
                // test; state 1 alone leaves the state machine untouched.
                let v0 = state ^ 1;
                let mut v1 = 0u32;
                if v0 != 0 {
                    v1 = 1;
                } else if rd32(c, s.wrapping_add(LOBBY_CHALLENGE_ACTIVE)) != 0 {
                    v1 = 1;
                }
                if v1 != 0 {
                    let timer = FpuF32(rd32(c, s.wrapping_add(LOBBY_TIMER)));
                    if timer.lt(FpuF32::ZERO) {
                        let _ = call_full(c, LOBBY_MAN_DISCONNECT, [self_, 0, 0, 0, 0, 0, 0, 0])?;
                        post_error_status_first(
                            c,
                            s,
                            EVENT_TAG_ERROR,
                            STATUS_TIME,
                            VT_ERROR_EVENT,
                        )?;
                        wr32(c, s.wrapping_add(LOBBY_CHALLENGE_ACTIVE), 0);
                        close_conn(c, s)?;
                    }
                }
            }
        }

        // Housekeeping outside state 0x19, the list sort and the timer decrement.
        let house_state = rd32(c, s.wrapping_add(LOBBY_STATE));
        let sort_pending;
        if house_state == 0x19 {
            sort_pending = rd32(c, s.wrapping_add(LOBBY_SORT_PENDING));
        } else {
            let setup = call_full(c, NET_GET_GAME_SETUP, [0; 8])?;
            let setup_word = rd32(c, setup as u32);
            let comm = rd_gp_minus(c, GP_COMM_SYSTEM);
            if setup_word == 0 {
                let has = call_full(c, COMM_HAS_CHANNEL, [sx(comm), 0, 0, 0, 0, 0, 0, 0])?;
                let comm2 = rd_gp_minus(c, GP_COMM_SYSTEM);
                if has != 0 {
                    let _ = call_full(c, COMM_CLOSE_CHANNEL, [sx(comm2), 0, 0, 0, 0, 0, 0, 0])?;
                }
                sort_pending = rd32(c, s.wrapping_add(LOBBY_SORT_PENDING));
            } else {
                let setup2 = call_full(c, NET_GET_GAME_SETUP, [0; 8])?;
                let _ = call_full(c, NET_ABORT_GAME_SETUP, [setup2, 0, 0, 0, 0, 0, 0, 0])?;
                sort_pending = rd32(c, s.wrapping_add(LOBBY_SORT_PENDING));
            }
        }
        let app;
        if sort_pending != 0 {
            let list1 = rd32(c, s.wrapping_add(LOBBY_ROOM_LIST));
            let _ = call_full(c, LOBBY_LIST_SORT, [sx(list1), 0, 0, 0, 0, 0, 0, 0])?;
            let list2 = rd32(c, s.wrapping_add(LOBBY_USER_LIST));
            let _ = call_full(c, LOBBY_LIST_SORT, [sx(list2), 0, 0, 0, 0, 0, 0, 0])?;
            app = rd_gp_minus(c, GP_APP);
        } else {
            app = rd_gp_minus(c, GP_APP);
        }
        let f0 = FpuF32(rd32(c, s.wrapping_add(LOBBY_TIMER)));
        let f1 = FpuF32(rd32(c, app.wrapping_add(0x14)));
        let f2 = FpuF32(rd32(c, s.wrapping_add(LOBBY_TIMER2)));
        let r0 = f0 - f1;
        wr32(c, s.wrapping_add(LOBBY_TIMER), r0.0);
        let f1b = FpuF32(rd32(c, app.wrapping_add(0x14)));
        let r2 = f2 - f1b;
        wr32(c, s.wrapping_add(LOBBY_TIMER2), r2.0);
    }

    // Common tail: update BuddyMan and drain the event list through the UI hook.
    let buddy = rd_gp_plus(c, GP_BUDDY_MAN);
    let _ = call_full(c, BUDDY_MAN_UPDATE, [sx(buddy), 0, 0, 0, 0, 0, 0, 0])?;
    let list = s.wrapping_add(LOBBY_EVENT_LIST);
    let head_snapshot = rd32(c, s.wrapping_add(LOBBY_EVENT_HEAD));
    let sentinel_v0 = rd32(c, list.wrapping_add(4));
    let first = rd32(c, sentinel_v0);
    if first != head_snapshot {
        let mut v0_iter = rd32(c, list.wrapping_add(4));
        loop {
            let node1 = rd32(c, v0_iter);
            let sentinel_now = rd32(c, list.wrapping_add(4));
            let event = rd32(c, node1.wrapping_add(8));
            let node = rd32(c, sentinel_now);
            let next = rd32(c, node);
            let prev = rd32(c, node.wrapping_add(4));
            wr32(c, prev, next);
            wr32(c, next.wrapping_add(4), prev);
            let _ = call_full(c, BUILTIN_DELETE, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
            let _ = call_full(
                c,
                LOBBY_MENU_EVENT_HOOK,
                [self_, sx(event), 0, 0, 0, 0, 0, 0],
            )?;
            if event != 0 {
                let vtable = rd32(c, event.wrapping_add(4));
                let delta = c.lh(vtable.wrapping_add(8)) as u32;
                let vfn = rd32(c, vtable.wrapping_add(0xc));
                let this_ = event.wrapping_add(delta);
                let _ = call_full(c, vfn, [sx(this_), 3, 0, 0, 0, 0, 0, 0])?;
            }
            let v0_after = rd32(c, list.wrapping_add(4));
            let a0_after = rd32(c, s.wrapping_add(LOBBY_EVENT_HEAD));
            let v1_after = rd32(c, v0_after);
            if v1_after != a0_after {
                v0_iter = rd32(c, list.wrapping_add(4));
                if event_due(c) {
                    deliver_event_here(c, DRAIN_LOOP_HEAD);
                }
                continue;
            }
            break;
        }
    }
    Ok(rd32(c, s.wrapping_add(LOBBY_EVENT_HEAD)))
}

// --- LobbyMan_Connect. -------------------------------------------------------------------------

/// `void LobbyMan_Connect(LobbyMan* self, int direct)` (0x25b6d8): create the lobby API when
/// missing, store `direct` at `self+0x14`, then either connect directly to `gp-0xd8` on port
/// 0x2af8 with the 30.0f timer and state 3, or start a lookup of `self+0xe8` (state 2);
/// finally post the 0xc8 message and return the list sentinel left in `v0`.
pub fn lobby_man_connect(c: &mut Cpu, self_: u64, direct: u64) -> R<u32> {
    let s = self_ as u32;
    let api = rd32(c, s.wrapping_add(LOBBY_LOBBY_API));
    if api == 0 {
        let _ = call_full(c, LOBBY_MAN_CREATE_LOBBY_API, [self_, 0, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, s.wrapping_add(LOBBY_DIRECT), direct as u32);
    if direct == 0 {
        let host = rd32(c, s.wrapping_add(LOBBY_HOST));
        wr32(c, s.wrapping_add(LOBBY_STATE), 2);
        let sock = call_full(c, SOCKET_LOOKUP, [sx(host), 0, 0, 0, 0, 0, 0, 0])?;
        wr32(c, s.wrapping_add(LOBBY_CONN), sock as u32);
    } else {
        let addr = rd_gp_minus(c, GP_CONNECT_ADDR);
        let api = rd32(c, s.wrapping_add(LOBBY_LOBBY_API));
        wr32(c, s.wrapping_add(LOBBY_STATE), 3);
        wr32(c, s.wrapping_add(LOBBY_TIMER), CONNECT_TIMEOUT);
        wr32(c, s.wrapping_add(LOBBY_ADDRESS), addr);
        let _ = call_full(
            c,
            LOBBY_API_CONNECT,
            [
                sx(api),
                sx(addr),
                CONNECT_PORT as u64,
                sx(CONNECT_CALLBACK),
                self_,
                0,
                0,
                0,
            ],
        )?;
    }
    post_event8(c, s, EVENT_TAG_CONNECT)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_lobby_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_update(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_lobby_man_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_connect(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_ac50, a_lobby_man_update, "LobbyMan_Update"),
    (0x0025_b6d8, a_lobby_man_connect, "LobbyMan_Connect"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA};
    use ssx3_ee_rt::cpu::sx;

    /// Gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_16`).
    const GATE: u32 = DATA + 0x29d0;
    const MAGIC: u32 = 0x5e21_002e;

    // Fixture regions in DATA+0x10000..0x40000.
    const RESULT: u32 = DATA + 0x11000;
    const CFG: u32 = DATA + 0x11080;
    const JOURNAL: u32 = DATA + 0x11500;
    const SELF: u32 = DATA + 0x20000;
    const BUDDY: u32 = DATA + 0x21000;
    const LOBBYMAN: u32 = DATA + 0x21800;
    const CONN: u32 = DATA + 0x22000;
    const COMM: u32 = DATA + 0x22100;
    const SETUP: u32 = DATA + 0x22200;
    const APP: u32 = DATA + 0x22300;
    const HOST: u32 = DATA + 0x22400;
    const PEER: u32 = DATA + 0x22500;
    const LIST1: u32 = DATA + 0x22600;
    const LIST2: u32 = DATA + 0x22640;
    const SENT: u32 = DATA + 0x26000;
    const NODE_A: u32 = DATA + 0x31000;
    const NODE_B: u32 = DATA + 0x31100;
    const EVENT_A: u32 = DATA + 0x31200;
    const EVENT_B: u32 = DATA + 0x31300;
    const VTABLE: u32 = DATA + 0x31400;
    const RECORD: u32 = DATA + 0x32000;
    const ADDR: u32 = DATA + 0x32100;
    const API: u32 = DATA + 0x33000;

    const CFG_GETEVENT: u32 = CFG + 0x00; // u64
    const CFG_GETRECORD: u32 = CFG + 0x08; // u64
    const CFG_POLL: u32 = CFG + 0x10; // u64
    const CFG_ISCONN: u32 = CFG + 0x18; // u64
    const CFG_HASCHAL: u32 = CFG + 0x20; // u64
    const CFG_HASCHANNEL: u32 = CFG + 0x28; // u64
    const CFG_SOCKET: u32 = CFG + 0x30; // u64
    const CFG_CREATE_SETS: u32 = CFG + 0x38; // u32
    const CFG_ALLOC_CNT: u32 = CFG + 0x3c; // u32
    const CFG_ALLOC_ANS: u32 = CFG + 0x40; // 8 x u64
    const CFG_SETUP_CNT: u32 = CFG + 0x80; // u32
    const CFG_SETUP_ANS: u32 = CFG + 0x88; // 2 x u64

    /// Two real, otherwise-unused no-argument leaf functions used as fixture virtual
    /// callbacks (so the dropped-argument audit scans callees that read no input registers).
    const POLL_FAKE: u32 = 0x0025_9198;
    const CLOSE_FAKE: u32 = 0x0025_9390;
    /// Event virtual destructor slot target (a no-argument leaf as well).
    const EVENT_DTOR_TARGET: u32 = CLOSE_FAKE;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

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
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_lobby_api_update s14 OVERRIDE_003E95C8 f_003e95c8__generated |c| answer(c, 0);
        fake_lobby_api_get_event s14 OVERRIDE_003E8FB8 f_003e8fb8__generated |c| {
            let v = c.bus.read64(CFG_GETEVENT);
            answer(c, v)
        };
        fake_lobby_api_get_record s14 OVERRIDE_003E8A70 f_003e8a70__generated |c| {
            let v = c.bus.read64(CFG_GETRECORD);
            answer(c, v)
        };
        fake_lobby_api_connect s14 OVERRIDE_003E8260 f_003e8260__generated |c| {
            c.bus.write64(JOURNAL, c.g[T0][0]);
            answer(c, 0)
        };
        fake_lobby_man_create_peer_table s06 OVERRIDE_0025A650 f_0025a650__generated |c| answer(c, 0);
        fake_lobby_man_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated |c| answer(c, 0);
        fake_lobby_man_create_lobby_api s06 OVERRIDE_0025A948 f_0025a948__generated |c| answer(c, 0);
        fake_lobby_man_cancel_challenge s06 OVERRIDE_0025F628 f_0025f628__generated |c| answer(c, 0);
        fake_lobby_man_cancel_quick_play s06 OVERRIDE_0025EED8 f_0025eed8__generated |c| answer(c, 0);
        fake_buddy_man_disconnect s06 OVERRIDE_00261408 f_00261408__generated |c| answer(c, 0);
        fake_buddy_man_create s06 OVERRIDE_00260F80 f_00260f80__generated |c| {
            if c.bus.read32(CFG_CREATE_SETS) != 0 {
                let at = (c.g[GP][0] as u32).wrapping_add(GP_BUDDY_MAN);
                c.bus.write32(at, BUDDY);
            }
            answer(c, 0)
        };
        fake_buddy_man_is_connected s06 OVERRIDE_00261460 f_00261460__generated |c| {
            let v = c.bus.read64(CFG_ISCONN);
            answer(c, v)
        };
        fake_buddy_man_reconnect s06 OVERRIDE_002613C8 f_002613c8__generated |c| answer(c, 0);
        fake_buddy_man_has_challenger s07 OVERRIDE_00263128 f_00263128__generated |c| {
            let v = c.bus.read64(CFG_HASCHAL);
            answer(c, v)
        };
        fake_buddy_man_remove_challenger s07 OVERRIDE_00263018 f_00263018__generated |c| answer(c, 0);
        fake_buddy_man_update s06 OVERRIDE_00261490 f_00261490__generated |c| answer(c, 0);
        fake_net_get_game_setup s06 OVERRIDE_002591D0 f_002591d0__generated |c| {
            let n = c.bus.read32(CFG_SETUP_CNT);
            c.bus.write32(CFG_SETUP_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG_SETUP_ANS + 8 * (n & 1));
            answer(c, v)
        };
        fake_net_abort_game_setup s07 OVERRIDE_00263BA8 f_00263ba8__generated |c| answer(c, 0);
        fake_comm_has_channel s06 OVERRIDE_00255D38 f_00255d38__generated |c| {
            let v = c.bus.read64(CFG_HASCHANNEL);
            answer(c, v)
        };
        fake_comm_close_channel s06 OVERRIDE_00255CC8 f_00255cc8__generated |c| answer(c, 0);
        fake_lobby_list_sort s14 OVERRIDE_003EE620 f_003ee620__generated |c| answer(c, 0);
        fake_mem_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(CFG_ALLOC_CNT);
            c.bus.write32(CFG_ALLOC_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG_ALLOC_ANS + 8 * (n & 7));
            answer(c, v)
        };
        fake_cbxstring_ctor_cstr s10 OVERRIDE_003182D8 f_003182d8__generated |c| answer(c, 0);
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_lobby_menu_event_hook s02 OVERRIDE_0017D260 f_0017d260__generated |c| answer(c, 0);
        fake_socket_lookup s14 OVERRIDE_003F3A98 f_003f3a98__generated |c| {
            let v = c.bus.read64(CFG_SOCKET);
            answer(c, v)
        };
        fake_poll_callback s06 OVERRIDE_00259198 f_00259198__generated |c| {
            let v = c.bus.read64(CFG_POLL);
            answer(c, v)
        };
        fake_close_callback s06 OVERRIDE_00259390 f_00259390__generated |c| answer(c, 0);
    }

    // --- Shared fixture helpers. ---------------------------------------------------------------

    fn setup_alloc_slots(c: &mut Cpu, r: &mut Rng) {
        let slots = [
            DATA + 0x30000,
            DATA + 0x30100,
            DATA + 0x30200,
            DATA + 0x30300,
            DATA + 0x30400,
            DATA + 0x30500,
            DATA + 0x30600,
            DATA + 0x30700,
        ];
        for slot in slots {
            fill(c, r, slot, 0x30);
        }
        for (i, slot) in slots.iter().enumerate() {
            put64(c, CFG_ALLOC_ANS + 8 * i as u32, *slot as u64);
        }
        put32(c, CFG_ALLOC_CNT, 0);
    }

    fn setup_cfg_zero(c: &mut Cpu) {
        for off in (0u32..0x100).step_by(8) {
            put64(c, CFG + off, 0);
        }
    }

    // --- LobbyMan_Update. ----------------------------------------------------------------------

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s06::f_0025ac50__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_update(c: &mut Cpu) {
        a_lobby_man_update(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: no lobby API; disconnect-pending 0x115 post; states 2 (poll >0 connect, ==0,
    // <0 incl. noncanonical negative; close callback and null-connection arms), 3 (event 0x400
    // record/down message and ctor, other event with timer >=0 and <0 incl. denormal-negative,
    // timeout error and close callback), 0x1a (buddy error 0x103, not connected, connected 0xda),
    // 0x16, 0x17 (countdown store/no-store and expired/non-expired, buddy create/no-create,
    // reconnect/skip, lobby disconnect/skip, challenger true/false and nested arms),
    // 0x18 (countdown store/no-store, cancel challenge), 0x14 (cancel quickplay), 0x19, state 1
    // (idle and active-challenge timeout), other states fallback timeout, housekeeping
    // state-0x19 vs setup-live abort vs comm channel open/closed, list sort on/off, the timer
    // decrements and app+0x14 re-read, and the event-list drain (empty, one event==0, one
    // event!=0 with signed vtable delta and destructor, two nodes with back edge). Unreached:
    // node+8==0 skip (allocator answer 0xfffffff8), and the event-due back edge.
    #[test]
    fn lobby_man_update_boundary() {
        fakes::boundary(old_update, new_update, 256, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x25ac50, 0);
            c.pc = 0x0025_ac50;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            put64(c, RESULT, 0);
            put64(c, JOURNAL, 0xdead_beef_0000_0000);
            setup_cfg_zero(c);
            setup_alloc_slots(c, &mut r);

            let case = seed % 32;
            let variant = (seed / 32) % 8;
            let drain = variant % 4;
            let extra = ((variant / 4) & 1) != 0;
            let house_mode = (case + variant) % 4;

            // Defaults; state-specific cases below override what they need.
            let mut api_present = true;
            let mut discard = 0u32;
            let mut state = 0x19u32;
            let mut timer_bits = r.edge_f32();
            let timer2_bits = r.edge_f32();
            let mut countdown_bits = r.edge_f32();
            let mut flag44 = extra as u32;
            let mut conn_present = true;
            let mut buddy_present = true;
            let mut buddy_error = 0u32;
            let mut event_val = 0x123u64;
            let mut record_val = RECORD as u64;
            let mut poll_ret = 1u64;
            let mut isconn = 1u64;
            let mut haschal = 0u64;
            let mut create_sets = 0u32;
            let sort_pending = (variant & 2) != 0;

            match case {
                0 => {
                    api_present = false;
                }
                1 => {
                    state = 0x19;
                    discard = 1;
                }
                2 => {
                    state = 0x16;
                    discard = 1;
                }
                3 => {
                    state = 2;
                    poll_ret = 1;
                    conn_present = true;
                }
                4 => {
                    state = 2;
                    poll_ret = 0;
                    conn_present = true;
                }
                5 => {
                    state = 2;
                    poll_ret = if extra {
                        0x8000_0000_0000_0001u64
                    } else {
                        u64::MAX
                    };
                    conn_present = true;
                }
                6 => {
                    state = 3;
                    event_val = 0x400;
                    record_val = if extra {
                        0xdead_beef_0000_0000u64 | RECORD as u64
                    } else {
                        RECORD as u64
                    };
                }
                7 => {
                    state = 3;
                    event_val = 0x401;
                    timer_bits = 1.0f32.to_bits();
                    conn_present = true;
                }
                8 => {
                    state = 3;
                    event_val = 0x402;
                    timer_bits = (-1.0f32).to_bits();
                    conn_present = !extra;
                }
                9 => {
                    state = 0x1a;
                    buddy_present = true;
                    buddy_error = 0x42;
                }
                10 => {
                    state = 0x1a;
                    buddy_present = true;
                    buddy_error = 0;
                    isconn = 0;
                }
                11 => {
                    state = 0x1a;
                    buddy_present = true;
                    buddy_error = 0;
                    isconn = if extra { 0x8000_0000_0000_0001u64 } else { 1 };
                }
                12 => {
                    state = 0x16;
                }
                13 => {
                    state = 0x17;
                    timer_bits = 1.0f32.to_bits();
                    countdown_bits = if extra {
                        0.0f32.to_bits()
                    } else {
                        5.0f32.to_bits()
                    };
                }
                14 => {
                    state = 0x17;
                    timer_bits = (-1.0f32).to_bits();
                    countdown_bits = if extra {
                        (-10.0f32).to_bits()
                    } else {
                        5.0f32.to_bits()
                    };
                    buddy_present = true;
                    isconn = 1;
                    haschal = 0;
                }
                15 => {
                    state = 0x17;
                    timer_bits = (-1.0f32).to_bits();
                    countdown_bits = 5.0f32.to_bits();
                    buddy_present = false;
                    create_sets = 0;
                    isconn = 0;
                    haschal = 1;
                }
                16 => {
                    state = 0x17;
                    timer_bits = (-1.0f32).to_bits();
                    countdown_bits = 5.0f32.to_bits();
                    buddy_present = false;
                    create_sets = 1;
                    isconn = 1;
                    haschal = 1;
                }
                17 => {
                    state = 0x18;
                    timer_bits = 1.0f32.to_bits();
                    countdown_bits = if extra {
                        0.0f32.to_bits()
                    } else {
                        5.0f32.to_bits()
                    };
                }
                18 => {
                    state = 0x18;
                    timer_bits = (-1.0f32).to_bits();
                    countdown_bits = 5.0f32.to_bits();
                }
                19 => {
                    state = 0x14;
                    timer_bits = 1.0f32.to_bits();
                }
                20 => {
                    state = 0x14;
                    timer_bits = (-1.0f32).to_bits();
                }
                21 => {
                    state = 0x19;
                    conn_present = true;
                }
                22 => {
                    state = 0x5;
                    timer_bits = 1.0f32.to_bits();
                }
                23 => {
                    state = 0x5;
                    timer_bits = (-1.0f32).to_bits();
                    conn_present = !extra;
                }
                24 => {
                    state = 1;
                    flag44 = 0;
                    timer_bits = 1.0f32.to_bits();
                }
                25 => {
                    state = 1;
                    flag44 = 1;
                    timer_bits = (-1.0f32).to_bits();
                    conn_present = !extra;
                }
                26 => {
                    state = 1;
                    flag44 = 1;
                    timer_bits = 1.0f32.to_bits();
                }
                27 => {
                    state = 3;
                    event_val = 0x403;
                    timer_bits = 0.0f32.to_bits();
                    conn_present = false;
                }
                28 => {
                    state = 3;
                    event_val = 0x404;
                    timer_bits = 0x8000_0001; // negative denormal: PS2 key is zero
                }
                29 => {
                    state = 0x17;
                    timer_bits = 0x8000_0001;
                    countdown_bits = 5.0f32.to_bits();
                }
                30 => {
                    state = 0x14;
                    timer_bits = 0x7f80_0000; // exponent-255 edge bit pattern
                }
                31 => {
                    state = 0x17;
                    timer_bits = (-1.0f32).to_bits();
                    countdown_bits = 5.0f32.to_bits();
                    buddy_present = true;
                    isconn = 0;
                    haschal = 0;
                }
                _ => unreachable!(),
            }

            // Objects and their fields.
            fill(c, &mut r, SELF, 0x100);
            fill(c, &mut r, BUDDY, 0x80);
            fill(c, &mut r, LOBBYMAN, 0x40);
            fill(c, &mut r, CONN, 0x10);
            fill(c, &mut r, COMM, 0x10);
            fill(c, &mut r, SETUP, 0x10);
            fill(c, &mut r, APP, 0x10);
            fill(c, &mut r, SENT, 0x10);
            fill(c, &mut r, NODE_A, 0x40);
            fill(c, &mut r, NODE_B, 0x40);
            fill(c, &mut r, EVENT_A, 0x40);
            fill(c, &mut r, EVENT_B, 0x40);
            fill(c, &mut r, VTABLE, 0x40);
            fill(c, &mut r, RECORD, 0x20);
            fill(c, &mut r, ADDR, 0x40);
            fill(c, &mut r, HOST, 0x40);
            fill(c, &mut r, PEER, 0x40);
            for i in 0..0x40u32 {
                c.bus.write8(ADDR + i, b'A');
                c.bus.write8(HOST + i, b'H');
                c.bus.write8(PEER + i, b'P');
            }
            c.bus.write8(ADDR, 0);
            c.bus.write8(HOST, 0);
            c.bus.write8(PEER, 0);

            let buddy_ptr = if buddy_present { BUDDY } else { 0 };
            put32(c, BUDDY.wrapping_add(0xd0), buddy_error);
            put32(c, CONN.wrapping_add(4), ADDR);
            put32(c, CONN.wrapping_add(8), POLL_FAKE);
            put32(c, CONN.wrapping_add(0xc), CLOSE_FAKE);
            let setup_live = house_mode == 0 || house_mode == 3;
            put32(c, SETUP, if setup_live { 1 } else { 0 });
            let dt = r.edge_f32();
            put32(c, APP.wrapping_add(0x14), dt);

            put32(c, SELF, state);
            put32(c, SELF.wrapping_add(LOBBY_ADDRESS), r.next_u32());
            put32(
                c,
                SELF.wrapping_add(LOBBY_SORT_PENDING),
                sort_pending as u32,
            );
            put32(c, SELF.wrapping_add(LOBBY_DISCONNECT_PENDING), discard);
            put32(c, SELF.wrapping_add(LOBBY_DIRECT), r.next_u32());
            put32(c, SELF.wrapping_add(LOBBY_CHALLENGE_ACTIVE), flag44);
            put32(
                c,
                SELF.wrapping_add(LOBBY_LOBBY_API),
                if api_present { API } else { 0 },
            );
            put32(
                c,
                SELF.wrapping_add(LOBBY_CONN),
                if conn_present { CONN } else { 0 },
            );
            put32(c, SELF.wrapping_add(LOBBY_ROOM_LIST), LIST1);
            put32(c, SELF.wrapping_add(LOBBY_USER_LIST), LIST2);
            put32(c, SELF.wrapping_add(LOBBY_PEER_NAME), PEER);
            put32(c, SELF.wrapping_add(LOBBY_TIMER), timer_bits);
            put32(c, SELF.wrapping_add(LOBBY_TIMER2), timer2_bits);
            put32(c, SELF.wrapping_add(LOBBY_HOST), HOST);
            put32(c, SELF.wrapping_add(LOBBY_EVENT_HEAD), SENT);

            // Event list layout for the drain (empty / one zero / one event / two nodes).
            match drain {
                0 => {
                    put32(c, SENT, SENT);
                    put32(c, SENT.wrapping_add(4), SENT);
                }
                1 => {
                    put32(c, SENT, NODE_A);
                    put32(c, SENT.wrapping_add(4), NODE_A);
                    put32(c, NODE_A, SENT);
                    put32(c, NODE_A.wrapping_add(4), SENT);
                    put32(c, NODE_A.wrapping_add(8), 0);
                }
                2 => {
                    put32(c, SENT, NODE_A);
                    put32(c, SENT.wrapping_add(4), NODE_A);
                    put32(c, NODE_A, SENT);
                    put32(c, NODE_A.wrapping_add(4), SENT);
                    put32(c, NODE_A.wrapping_add(8), EVENT_A);
                    put32(c, EVENT_A.wrapping_add(4), VTABLE);
                    put16(c, VTABLE.wrapping_add(8), if extra { 0xfffc } else { 4 });
                    put32(c, VTABLE.wrapping_add(0xc), EVENT_DTOR_TARGET);
                }
                _ => {
                    put32(c, SENT, NODE_A);
                    put32(c, SENT.wrapping_add(4), NODE_B);
                    put32(c, NODE_A, NODE_B);
                    put32(c, NODE_A.wrapping_add(4), SENT);
                    put32(c, NODE_B, SENT);
                    put32(c, NODE_B.wrapping_add(4), NODE_A);
                    put32(c, NODE_A.wrapping_add(8), EVENT_A);
                    put32(c, NODE_B.wrapping_add(8), 0);
                    put32(c, EVENT_A.wrapping_add(4), VTABLE);
                    put16(c, VTABLE.wrapping_add(8), if extra { 0xfffc } else { 4 });
                    put32(c, VTABLE.wrapping_add(0xc), EVENT_DTOR_TARGET);
                }
            }

            // Globals.
            put32(c, GAME_GP + GP_BUDDY_MAN, buddy_ptr);
            put32(c, GAME_GP + GP_CHALLENGE_COUNTDOWN, countdown_bits);
            put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN), LOBBYMAN);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
            put32(c, GAME_GP.wrapping_sub(GP_CONNECT_ADDR), ADDR);

            // Scripted fake answers.
            put64(c, CFG_GETEVENT, event_val);
            put64(c, CFG_GETRECORD, record_val);
            put64(c, CFG_POLL, poll_ret);
            put64(c, CFG_ISCONN, isconn);
            put64(c, CFG_HASCHAL, haschal);
            put64(c, CFG_HASCHANNEL, if house_mode == 1 { 1 } else { 0 });
            put64(c, CFG_SOCKET, 0x1234_5678);
            put32(c, CFG_CREATE_SETS, create_sets);
            put32(c, CFG_SETUP_CNT, 0);
            put64(c, CFG_SETUP_ANS, SETUP as u64);
            put64(
                c,
                CFG_SETUP_ANS + 8,
                if extra {
                    0xdead_beef_0000_0000u64 | SETUP as u64
                } else {
                    SETUP as u64
                },
            );

            c.g[A0][0] = sx(SELF);
            arm(c);
        });
    }

    // --- LobbyMan_Connect. ---------------------------------------------------------------------

    fn old_connect(c: &mut Cpu) {
        ssx3_ee::s06::f_0025b6d8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_connect(c: &mut Cpu) {
        a_lobby_man_connect(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: API present/absent (CreateLobbyApi), direct == 0 (socket lookup with host
    // string) and nonzero including high-word-only (connect with gp-0xd8 address, port, callback
    // arg and t0=self journaled), direct stored low word, 30.0f timer, state 2/3, and the 0xc8
    // message with node link and sentinel result. Unreached: node+8==0 skip (answer 0xfffffff8).
    #[test]
    fn lobby_man_connect_boundary() {
        fakes::boundary(old_connect, new_connect, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x25b6d8, 0);
            c.pc = 0x0025_b6d8;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            put64(c, RESULT, 0);
            put64(c, JOURNAL, 0xdead_beef_0000_0000);
            setup_cfg_zero(c);
            setup_alloc_slots(c, &mut r);

            let direct = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => 0x0000_0001_0000_0000u64,
                _ => 0xffff_ffff_0000_0001u64,
            };
            let api_present = ((seed / 4) % 2) == 0;

            fill(c, &mut r, SELF, 0x100);
            fill(c, &mut r, SENT, 0x10);
            fill(c, &mut r, ADDR, 0x40);
            fill(c, &mut r, HOST, 0x40);
            for i in 0..0x40u32 {
                c.bus.write8(ADDR + i, b'A');
                c.bus.write8(HOST + i, b'H');
            }
            c.bus.write8(ADDR, 0);
            c.bus.write8(HOST, 0);
            put32(c, SENT, SENT);
            put32(c, SENT.wrapping_add(4), SENT);
            put32(c, SELF, r.next_u32());
            put32(c, SELF.wrapping_add(LOBBY_ADDRESS), r.next_u32());
            put32(c, SELF.wrapping_add(LOBBY_DIRECT), r.next_u32());
            put32(
                c,
                SELF.wrapping_add(LOBBY_LOBBY_API),
                if api_present { API } else { 0 },
            );
            put32(c, SELF.wrapping_add(LOBBY_CONN), r.next_u32());
            put32(c, SELF.wrapping_add(LOBBY_HOST), HOST);
            put32(c, SELF.wrapping_add(LOBBY_TIMER), r.edge_f32());
            put32(c, SELF.wrapping_add(LOBBY_EVENT_HEAD), SENT);
            put32(c, GAME_GP.wrapping_sub(GP_CONNECT_ADDR), ADDR);
            put64(c, CFG_SOCKET, 0x1234_5678);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = direct;
            arm(c);
        });
    }
}
