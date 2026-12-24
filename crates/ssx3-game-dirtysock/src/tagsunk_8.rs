//! `tagsunk_8` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-8`): the BuddyMan challenger/message removal helpers and the
//! network game-setup disconnect/start/abort/update state machine.
//!
//! The `BuddyMan`, `LobbyMan`, `cCommSystem`, `cSetupMan` and `NetGameSetup` objects stay in
//! guest RAM at their addresses and layouts, reached through the named offsets below. Calls to
//! every other function stay `gcall`/`call_lanes` calls by address so the call logs match the
//! generated twins' (same-unit functions included, including `Net_AbortGameSetup` from
//! `Net_UpdateGameSetup`). Whole 64-bit lanes the old bodies forward (pointers, indices and
//! stale incoming arguments) are preserved in [`call_lanes`].
//!
//! Accepted Rule 4 bridge: `Net_StartGameSetup` formats the peer address (`"%d.%d.%d.%d"`) into
//! a stack buffer of the old frame size (`0x180`) itself and lends that buffer to its single
//! `C_COMM_SYSTEM_CREATE_CHANNEL` call; the old `sprintf` call that wrote the same buffer is
//! folded out (dropped in the boundary map). The other list-node records and their list-head
//! spills become Rust locals; no legacy callee writes private stack scratch that is read back or
//! passed across calls.
//!
//! Floats: `Net_UpdateGameSetup` uses `c.lt.s` against zero for the connect timer and `sub.s` for
//! the countdown, both through `FpuF32`; `Net_StartGameSetup` only copies raw float words
//! (`lwc1`/`swc1`) without arithmetic. Not reproduced on purpose: cycle charges, guest stack
//! frames and register saves (apart from the address-string scratch frame), event back-edge
//! delivery in the loops (native code charges no cycles, so the 60 Hz fixtures never make an
//! event due), the unreachable placement-new `node + 8 == 0` skip branch, and stale argument
//! registers for callees that ignore them. Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDY_MAN_FIND_CHALLENGER_INDEX: u32 = 0x0026_2e20;
const LOBBY_MAN_SEND_DECLINE: u32 = 0x0025_fc28;
const MEM_MOVE: u32 = 0x0041_610c;
const BUDDY_MAN_IS_TEMP: u32 = 0x0026_2438;
const BUDDY_MAN_HAS_MESSAGE_FROM: u32 = 0x0026_2a38;
const BUDDY_MAN_FIND_ROSTER_ENTRY: u32 = 0x0026_2468;
const BUDDY_MAN_GET_ROSTER_ENTRY: u32 = 0x0026_25c8;
const BUDDY_API_DEL: u32 = 0x003f_11f8;
const STRCMP: u32 = 0x0041_65a8;
const BUDDY_MAN_CREATE: u32 = 0x0026_0f80;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_MAN_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_MAN_DISCONNECT: u32 = 0x0026_1408;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const C_COMM_SYSTEM_DISCONNECT: u32 = 0x0025_5fa0;
const C_COMM_SYSTEM_HAS_CHANNEL: u32 = 0x0025_5d38;
const C_COMM_SYSTEM_CLOSE_CHANNEL: u32 = 0x0025_5cc8;
const C_COMM_SYSTEM_IS_CHANNEL_CONNECTED: u32 = 0x0025_5d50;
const C_COMM_SYSTEM_GET_CHANNEL_STATUS: u32 = 0x0025_5e40;
const C_COMM_SYSTEM_CREATE_CHANNEL: u32 = 0x0025_5bf8;
const LOBBY_MAN_CLEAR_CHALLENGE_LOCK: u32 = 0x0025_f740;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const VOIP_MAN_START: u32 = 0x0026_6d58;
const VOIP_MAN_ACTIVATE: u32 = 0x0026_6e30;
const VOIP_MAN_DEACTIVATE: u32 = 0x0026_6e88;
const VOIP_MAN_STOP: u32 = 0x0026_6df8;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NEW_RACE_INT_SET_NUM_HUMAN_PLAYERS: u32 = 0x0014_4aa8;
const BE_NEW_PLAYER_INT_SET_PAD_INDEX_BY_SLOT: u32 = 0x0014_72c8;
const BE_NEW_PLAYER_INT_SET_CHARACTER: u32 = 0x0014_7338;
const BE_BACKUP_PLAYER_SETUP: u32 = 0x0014_ebf8;
const C_SETUP_MAN_CREATE: u32 = 0x0026_4030;
const C_SETUP_MAN_SEND_HELLO: u32 = 0x0026_4cb8;
const C_SETUP_MAN_DESTROY: u32 = 0x0026_4098;
const C_SETUP_MAN_UPDATE: u32 = 0x0026_42b8;
const NET_ABORT_GAME_SETUP: u32 = 0x0026_3ba8;
const BUDDY_MAN_SET_PRESENCE: u32 = 0x0026_2768;
const C_GAME_COMM_CREATE: u32 = 0x0025_6bf8;
const GAME_COMM_DESTROY: u32 = 0x0025_6c50;
const PRE_GAME_LOAD_SCREEN_CTOR: u32 = 0x0023_2720;
const APP_SET_NEXT_STATE: u32 = 0x0031_6ef8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `gp`-relative globals: the buddy manager (`+0x238`), setup manager (`+0x2dc`), voip manager
/// (`+0x304`), lobby manager (`-0xc8`), comm system (`-0x238`), game comm (`-0x204`), app
/// (`-0x848`), the network disconnect state word (`-0x172c`), the DSock initial timeout word
/// (`-0x4b74`) and the setup timeout word (`-0x1dc`).
const GP_BUDDY_MAN: u32 = 0x238;
const GP_SETUP_MAN: u32 = 0x2dc;
const GP_VOIP_MAN: u32 = 0x304;
const GP_LOBBY_MAN: u32 = 0xc8;
const GP_COMM_SYSTEM: u32 = 0x238;
const GP_GAME_COMM: u32 = 0x204;
const GP_APP: u32 = 0x848;
const GP_NET_DISCONNECT_STATE: u32 = 0x172c;
const GP_DSOCK_TIMEOUT: u32 = 0x4b74;
const GP_SETUP_TIMEOUT: u32 = 0x1dc;

/// `BuddyMan` fields: the two STL vectors, the buddy API pointer and the vtable words of a
/// challenger/message.
const BM_MESSAGES_BEGIN: u32 = 0xac;
const BM_MESSAGES_END: u32 = 0xb0;
const BM_CHALLENGERS_BEGIN: u32 = 0xbc;
const BM_CHALLENGERS_END: u32 = 0xc0;
const BM_BUDDY_API: u32 = 0xc8;
const CHALLENGER_VPTR: u32 = 0x3c;
const MESSAGE_VPTR: u32 = 0x0c;

/// `NetGameSetup`: state, channel handle, host/port word, the fifth argument and the timeout
/// float. Lobby fields read by the startup paths: the event head (`+0xf0`), the hello rank word
/// (`+0x8c`) and the presence field (`+0x98`).
const NET_SETUP_STATE: u32 = 0x0;
const NET_SETUP_CHANNEL: u32 = 0x4;
const NET_SETUP_PORT: u32 = 0x8;
const NET_SETUP_ARG4: u32 = 0x0c;
const NET_SETUP_TIMEOUT: u32 = 0x10;
const LOBBY_EVENT_HEAD: u32 = 0xf0;
const LOBBY_HELLO_RANK: u32 = 0x8c;
const LOBBY_PRESENCE_FIELD: u32 = 0x98;

/// `cCommSystem` state word.
const COMM_STATE: u32 = 0x20;
/// `cSetupMan` state word.
const SETUP_STATE: u32 = 0x0;

/// The DSock channel record (`0x530000 + 0x4b30`): active word, port word, timeout float and the
/// global words read around the setup (`+0x4b34` rank, `+0x4e58` character id, `+0x5610` voip
/// enable bit).
const DSOCK_CHANNEL_BASE: u32 = 0x0053_4b30;
const DSOCK_CHANNEL_PORT: u32 = 0x0c;
const DSOCK_CHANNEL_TIMEOUT: u32 = 0x10;
const DSOCK_CHANNEL_HOST: u32 = 0x08;
const DSOCK_CHANNEL_RANK: u32 = 0x0053_4b34;
const DSOCK_PLAYER_CHAR: u32 = 0x0053_4e58;
const DSOCK_VOIP_ENABLE: u32 = 0x0053_5610;

/// Event/list allocation tags, vtable and flags.
const NET_EVENT_TAG: u32 = 0x0048_0488;
const STL_BLOCK_TAG: u32 = 0x0048_04a8;
const NET_ERROR_EVENT_TAG: u32 = 0x0048_0ed0;
const PRE_GAME_LOAD_SCREEN_TAG: u32 = 0x0048_0ef0;
const NET_EVENT_VTABLE: u32 = 0x0048_12b0;
/// The disconnect notice's event vtable (`0x480000 + 0x1250`, distinct from `0x4812b0`).
const NET_DISCONNECT_VTABLE: u32 = 0x0048_1250;
const ALLOC_FLAGS: u32 = 0x2000_0000;
const NET_EVENT_TYPE_106: u32 = 0x116;
const NET_EVENT_TYPE_10C: u32 = 0x10c;
const NET_EVENT_TYPE_112: u32 = 0x112;
const NET_EVENT_TYPE_113: u32 = 0x113;

/// Loop back-edge heads (event checks).
const HAS_CHALLENGER_HEAD: u32 = 0x0026_3230;
const GET_CHALLENGER_HEAD: u32 = 0x0026_32c8;
const DELETE_MESSAGE_HEAD: u32 = 0x0026_3528;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_add(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_sub(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit lanes in `a0`..`a3`, `t0`..`t3` (missing lanes zero) and
/// return the callee's whole 64-bit `v0`.
fn call_lanes(c: &mut Cpu, target: u32, lanes: &[u64]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, r) in REGS.into_iter().enumerate() {
        c.g[r][0] = lanes.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally (an unwinding callee leaves the frame open, as the old epilogue did).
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

/// Interface slot 1 call (`vtable = *(iface + 0xc)`, `this = iface + delta`), with the old
/// body's register dance: only `a0` is set for the callee, the other lanes are zero.
fn start_iface_call(c: &mut Cpu, iface_full: u64) -> R<u64> {
    let base = iface_full as u32;
    let vptr = c.lw(base.wrapping_add(0x0c));
    let delta = c.lh((vptr as u32).wrapping_add(8));
    let target = c.lw((vptr as u32).wrapping_add(0x0c)) as u32;
    let adjusted = sx(base.wrapping_add(delta as u32));
    call_lanes(c, target, &[adjusted])
}

/// Format one 0..255 byte as decimal (matching `%d`).
fn write_decimal(c: &mut Cpu, at: &mut u32, v: u32) {
    if v >= 100 {
        c.sb(*at, (b'0' + (v / 100) as u8) as u64);
        *at = at.wrapping_add(1);
    }
    if v >= 10 {
        c.sb(*at, (b'0' + ((v / 10) % 10) as u8) as u64);
        *at = at.wrapping_add(1);
    }
    c.sb(*at, (b'0' + (v % 10) as u8) as u64);
    *at = at.wrapping_add(1);
}

/// Write `"b3.b2.b1.b0\0"` into `at` (the old `sprintf(buf, "%d.%d.%d.%d", ...)`).
fn write_dotted_ip(c: &mut Cpu, at: u32, b3: u32, b2: u32, b1: u32, b0: u32) {
    let mut p = at;
    write_decimal(c, &mut p, b3);
    c.sb(p, b'.' as u64);
    p = p.wrapping_add(1);
    write_decimal(c, &mut p, b2);
    c.sb(p, b'.' as u64);
    p = p.wrapping_add(1);
    write_decimal(c, &mut p, b1);
    c.sb(p, b'.' as u64);
    p = p.wrapping_add(1);
    write_decimal(c, &mut p, b0);
    c.sb(p, 0);
}

// --- BuddyMan challenge/message removal. ------------------------------------------------------

/// `void BuddyMan_declineChallenge(BuddyMan* self, const char* name)` (0x263018): find the named
/// challenger, send the lobby decline, erase its slot (memmove unless it is the last), release
/// the challenger through its `+0x3c` vtable slot with flags 3, and for a temporary buddy with
/// no pending message remove its roster entry through `BuddyApi_Del(api, entry, thunk, self,
/// 600)`. Returns the old body's whole `v0` (the last callee's answer, or 0).
pub fn buddy_man_remove_challenger(c: &mut Cpu, this_full: u64, name_full: u64) -> R<u64> {
    let this = this_full as u32;
    let index_full = call_lanes(c, BUDDY_MAN_FIND_CHALLENGER_INDEX, &[this_full, name_full])?;
    let lobby_full = c.lw(gp_sub(c, GP_LOBBY_MAN));
    if (index_full as i64) < 0 {
        return Ok(index_full);
    }
    call_lanes(c, LOBBY_MAN_SEND_DECLINE, &[lobby_full, name_full])?;
    let begin_full = c.lw(this.wrapping_add(BM_CHALLENGERS_BEGIN));
    let offset_full = sx((index_full as u32).wrapping_shl(2));
    let end_full = c.lw(this.wrapping_add(BM_CHALLENGERS_END));
    let slot_full = sx((begin_full as u32).wrapping_add(offset_full as u32));
    let next_full = sx((slot_full as u32).wrapping_add(4));
    let is_last = next_full == end_full;
    let item_full = c.lw(slot_full as u32);
    if !is_last {
        let vector_obj = sx((this_full as u32).wrapping_add(0xb8));
        let end_now = c.lw((vector_obj as u32).wrapping_add(8));
        let diff = (end_now as u32).wrapping_sub(next_full as u32);
        let bytes = sx((((diff as i32) >> 2) as u32) << 2);
        call_lanes(c, MEM_MOVE, &[slot_full, next_full, bytes])?;
    }
    let end_now = c.lw(this.wrapping_add(BM_CHALLENGERS_END));
    let new_end = sx((end_now as u32).wrapping_sub(4));
    let item_zero = item_full == 0;
    c.sw(this.wrapping_add(BM_CHALLENGERS_END), new_end);
    if !item_zero {
        let vptr = c.lw((item_full as u32).wrapping_add(CHALLENGER_VPTR));
        let delta = c.lh((vptr as u32).wrapping_add(8));
        let target = c.lw((vptr as u32).wrapping_add(0x0c)) as u32;
        let adjusted = sx((item_full as u32).wrapping_add(delta as u32));
        call_lanes(c, target, &[adjusted, 3])?;
    }
    let temp = call_lanes(c, BUDDY_MAN_IS_TEMP, &[this_full, name_full])?;
    if temp == 0 {
        return Ok(temp);
    }
    let has_message = call_lanes(c, BUDDY_MAN_HAS_MESSAGE_FROM, &[this_full, name_full])?;
    if has_message != 0 {
        return Ok(has_message);
    }
    let roster_index = call_lanes(c, BUDDY_MAN_FIND_ROSTER_ENTRY, &[this_full, name_full])?;
    let entry = call_lanes(c, BUDDY_MAN_GET_ROSTER_ENTRY, &[this_full, roster_index])?;
    if entry == 0 {
        return Ok(entry);
    }
    let api = c.lw(this.wrapping_add(BM_BUDDY_API));
    let thunk = sx(0x0027_0000u32.wrapping_sub(0x7070));
    call_lanes(
        c,
        BUDDY_API_DEL,
        &[api, entry, thunk, this_full, 0x258, 0, 0, 0],
    )
}

/// `bool BuddyMan_HasChallengerStr(BuddyMan* self, char** name)` (0x2631e0): scan the challenger
/// vector from begin to end comparing each challenger's name text (`strcmp`) with `*name`;
/// returns 1 on a match, 0 otherwise (including an empty vector).
pub fn buddy_man_has_challenger_str(c: &mut Cpu, this_full: u64, name_ptr_full: u64) -> R<u64> {
    let this = this_full as u32;
    let end_full = c.lw(this.wrapping_add(BM_CHALLENGERS_END));
    let begin_full = c.lw(this.wrapping_add(BM_CHALLENGERS_BEGIN));
    let diff = (end_full as u32).wrapping_sub(begin_full as u32);
    let count = sx(((diff as i32) >> 2) as u32);
    if count == 0 {
        return Ok(0);
    }
    let mut slot_full = begin_full;
    if slot_full == end_full {
        return Ok(0);
    }
    let mut challenger_full = c.lw(slot_full as u32);
    loop {
        let name_text = c.lw(name_ptr_full as u32);
        let challenger_name = c.lw(challenger_full as u32);
        // Reload both text pointers from memory each round, as the old head does.
        let same = call_lanes(c, STRCMP, &[challenger_name, name_text])?;
        slot_full = sx((slot_full as u32).wrapping_add(4));
        if same == 0 {
            return Ok(1);
        }
        let end_now = c.lw(this.wrapping_add(BM_CHALLENGERS_END));
        if slot_full == end_now {
            return Ok(0);
        }
        challenger_full = c.lw(slot_full as u32);
        if event_due(c) {
            deliver_event_here(c, HAS_CHALLENGER_HEAD);
        }
    }
}

/// `Buddy* BuddyMan_GetChallengerByName(BuddyMan* self, const char* name)` (0x263270): scan the
/// challenger vector comparing each challenger's name text with `name` (`strcmp`); return the
/// matching challenger pointer or 0.
pub fn buddy_man_get_challenger_by_name(c: &mut Cpu, this_full: u64, name_full: u64) -> R<u64> {
    let this = this_full as u32;
    let end_full = c.lw(this.wrapping_add(BM_CHALLENGERS_END));
    let begin_full = c.lw(this.wrapping_add(BM_CHALLENGERS_BEGIN));
    let diff = (end_full as u32).wrapping_sub(begin_full as u32);
    let count = sx(((diff as i32) >> 2) as u32);
    if count == 0 {
        return Ok(0);
    }
    let mut slot_full = begin_full;
    if slot_full == end_full {
        return Ok(0);
    }
    let mut challenger_full = c.lw(slot_full as u32);
    loop {
        let challenger_name = c.lw(challenger_full as u32);
        let same = call_lanes(c, STRCMP, &[challenger_name, name_full])?;
        slot_full = sx((slot_full as u32).wrapping_add(4));
        if same == 0 {
            return Ok(challenger_full);
        }
        let end_now = c.lw(this.wrapping_add(BM_CHALLENGERS_END));
        if slot_full == end_now {
            return Ok(0);
        }
        challenger_full = c.lw(slot_full as u32);
        if event_due(c) {
            deliver_event_here(c, GET_CHALLENGER_HEAD);
        }
    }
}

/// `void BuddyMan_removeMessage(BuddyMan* self, void* msg)` (0x263500): walk the message vector
/// backwards from the finish slot (the old scan reads the finish word first, then finish-4 down
/// to begin+4, never begin) comparing with `msg`; on a match shift the tail down (unless the
/// last element), decrement the finish by one slot and release the message through its `+0xc`
/// vtable slot with flags 3 unless it is null. Returns the old body's whole `v0`.
pub fn buddy_man_delete_message(c: &mut Cpu, this_full: u64, msg_full: u64) -> R<u64> {
    let this = this_full as u32;
    let end_full = c.lw(this.wrapping_add(BM_MESSAGES_END));
    let begin_full = c.lw(this.wrapping_add(BM_MESSAGES_BEGIN));
    if end_full == begin_full {
        return Ok(begin_full);
    }
    let mut slot_full = end_full;
    let mut item_full = c.lw(slot_full as u32);
    loop {
        if item_full != msg_full {
            let begin_now = c.lw(this.wrapping_add(BM_MESSAGES_BEGIN));
            slot_full = sx((slot_full as u32).wrapping_sub(4));
            if slot_full == begin_now {
                return Ok(begin_now);
            }
            item_full = c.lw(slot_full as u32);
            if event_due(c) {
                deliver_event_here(c, DELETE_MESSAGE_HEAD);
            }
            continue;
        }
        let end_now = c.lw(this.wrapping_add(BM_MESSAGES_END));
        let next_full = sx((slot_full as u32).wrapping_add(4));
        let mut v0 = end_now;
        if next_full != end_now {
            let end_for_len = c.lw(this.wrapping_add(BM_MESSAGES_END));
            let diff = (end_for_len as u32).wrapping_sub(next_full as u32);
            let bytes = sx((((diff as i32) >> 2) as u32) << 2);
            call_lanes(c, MEM_MOVE, &[slot_full, next_full, bytes])?;
            v0 = c.lw(this.wrapping_add(BM_MESSAGES_END));
        }
        let new_end = sx((v0 as u32).wrapping_sub(4));
        let item_zero = item_full == 0;
        c.sw(this.wrapping_add(BM_MESSAGES_END), new_end);
        if item_zero {
            return Ok(new_end);
        }
        let vptr = c.lw((item_full as u32).wrapping_add(MESSAGE_VPTR));
        let delta = c.lh((vptr as u32).wrapping_add(8));
        let target = c.lw((vptr as u32).wrapping_add(0x0c)) as u32;
        let adjusted = sx((item_full as u32).wrapping_add(delta as u32));
        return call_lanes(c, target, &[adjusted, 3]);
    }
}

// --- Network setup. ----------------------------------------------------------------------------

/// Allocate a `NetEvent` (8 bytes, tag `0x480488`, flags `0x20000000`) carrying `code`, set its
/// vtable to `0x4812b0`, allocate a 12-byte `StlBlock` list node (tag `0x4804a8`), link the node
/// ahead of the lobby event head (`lobby+0xf0`) and return the head word (as the old body's
/// whole `v0`).
fn post_event(c: &mut Cpu, lobby_full: u64, code: u32) -> R<u64> {
    let lobby = lobby_full as u32;
    let event = call_lanes(
        c,
        EA_MEM_ALLOC_NAMED,
        &[8, NET_EVENT_TAG as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let event_lo = event as u32;
    c.sw(event_lo, code as u64);
    c.sw(event_lo.wrapping_add(4), NET_EVENT_VTABLE as u64);
    let head = c.lw(lobby.wrapping_add(LOBBY_EVENT_HEAD));
    let node = call_lanes(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, STL_BLOCK_TAG as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let node_lo = node as u32;
    if sx(node_lo.wrapping_add(8)) != 0 {
        c.sw(node_lo.wrapping_add(8), event);
    }
    c.sw(node_lo, head);
    let next = c.lw((head as u32).wrapping_add(4));
    c.sw(node_lo.wrapping_add(4), next);
    let at = c.lw((head as u32).wrapping_add(4));
    c.sw(at as u32, node);
    let head2 = head;
    c.sw((head2 as u32).wrapping_add(4), node);
    Ok(head2)
}

/// `void Net_DisconnectAll(void* self, void* arg)` (0x2636f0): ensure the buddy manager exists
/// and is connected (create, reconnect, or else `LobbyMan_Disconnect`), disconnect the buddy
/// manager and lobby, and when the comm system state (`+0x20`) is not 1 disconnect it, post a
/// `0x116` event carrying `arg` unless `arg` is 0, and clear `self[0]`. Returns the old body's
/// whole `v0` (0 when the comm system is already idle, the disconnect answer when `arg == 0`,
/// else the old event head).
pub fn net_disconnect_all(c: &mut Cpu, self_full: u64, arg_full: u64) -> R<u64> {
    let self_lo = self_full as u32;
    let buddy_at = gp_add(c, GP_BUDDY_MAN);
    let buddy0 = c.lw(buddy_at);
    let created = buddy0 == 0;
    if created {
        call_lanes(c, BUDDY_MAN_CREATE, &[self_full, arg_full])?;
    }
    let buddy1 = c.lw(buddy_at);
    let connected = if created {
        call_lanes(c, BUDDY_MAN_IS_CONNECTED, &[buddy1])?
    } else {
        call_lanes(c, BUDDY_MAN_IS_CONNECTED, &[buddy1, arg_full])?
    };
    let mut buddy_now = c.lw(buddy_at);
    if connected == 0 {
        let buddy2 = c.lw(buddy_at);
        call_lanes(c, BUDDY_MAN_RECONNECT, &[buddy2])?;
        buddy_now = c.lw(buddy_at);
    }
    if buddy_now == 0 {
        let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN));
        call_lanes(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
    }
    let buddy3 = c.lw(buddy_at);
    call_lanes(c, BUDDY_MAN_DISCONNECT, &[buddy3])?;
    let lobby1 = c.lw(gp_sub(c, GP_LOBBY_MAN));
    call_lanes(c, LOBBY_MAN_DISCONNECT, &[lobby1])?;
    let comm = c.lw(gp_sub(c, GP_COMM_SYSTEM));
    let state = c.lw((comm as u32).wrapping_add(COMM_STATE));
    let v_after_xor = state ^ 1;
    if v_after_xor == 0 {
        return Ok(v_after_xor);
    }
    let disconnect_result = call_lanes(c, C_COMM_SYSTEM_DISCONNECT, &[comm])?;
    if arg_full == 0 {
        c.sw(self_lo, 0);
        return Ok(disconnect_result);
    }
    let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN));
    let event = call_lanes(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, NET_ERROR_EVENT_TAG as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let event_lo = event as u32;
    c.sw(event_lo, NET_EVENT_TYPE_106 as u64);
    c.sw(event_lo.wrapping_add(4), NET_DISCONNECT_VTABLE as u64);
    c.sw(event_lo.wrapping_add(8), arg_full);
    let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_HEAD));
    let node = call_lanes(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, STL_BLOCK_TAG as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let node_lo = node as u32;
    if sx(node_lo.wrapping_add(8)) != 0 {
        c.sw(node_lo.wrapping_add(8), event);
    }
    c.sw(node_lo, head);
    let next = c.lw((head as u32).wrapping_add(4));
    c.sw(node_lo.wrapping_add(4), next);
    let at = c.lw((head as u32).wrapping_add(4));
    c.sw(at as u32, node);
    let head2 = head;
    c.sw((head2 as u32).wrapping_add(4), node);
    c.sw(self_lo, 0);
    Ok(head2)
}

/// `void Net_StartGameSetup(self, ip, port, a3, t0)` (0x2639e0): configure the race/player
/// interfaces for two humans, publish the DSock channel record (`0x534b30`, port `0xe4a`),
/// format `ip` as a dotted quad into a stack frame buffer, open the comm channel, start VoIP
/// when the global enable bit is set, then mark the setup live (`self[0] = 1`) and copy the
/// timeout word to `self+0x10`. Returns the old body's whole `v0` (0 when VoIP is disabled, else
/// `cVoipMan_Activate`'s answer).
pub fn net_start_game_setup(
    c: &mut Cpu,
    self_full: u64,
    ip_full: u64,
    chan_full: u64,
    a3_full: u64,
    t0_full: u64,
) -> R<u64> {
    let self_lo = self_full as u32;
    c.sw(self_lo.wrapping_add(NET_SETUP_ARG4), t0_full);
    with_stack(c, 0x180, |c, frame| {
        let be1 = call_lanes(
            c,
            BE_LIBRARY_GET_INSTANCE,
            &[self_full, ip_full, chan_full, a3_full],
        )?;
        let player_iface = call_lanes(c, BE_LIBRARY_GET_INTERFACE, &[be1, 1])?;
        let be2 = call_lanes(c, BE_LIBRARY_GET_INSTANCE, &[])?;
        let race_iface = call_lanes(c, BE_LIBRARY_GET_INTERFACE, &[be2, 0])?;
        call_lanes(c, BE_NEW_RACE_INT_SET_NUM_HUMAN_PLAYERS, &[race_iface, 2])?;
        start_iface_call(c, race_iface)?;
        call_lanes(
            c,
            BE_NEW_PLAYER_INT_SET_PAD_INDEX_BY_SLOT,
            &[player_iface, 0, a3_full],
        )?;
        call_lanes(
            c,
            BE_NEW_PLAYER_INT_SET_PAD_INDEX_BY_SLOT,
            &[player_iface, 1],
        )?;
        start_iface_call(c, player_iface)?;
        let app = c.lw(gp_sub(c, GP_APP));
        let app_be = c.lw((app as u32).wrapping_add(0x78));
        let net_iface = call_lanes(c, BE_LIBRARY_GET_INTERFACE, &[app_be, 7])?;
        let timeout_initial = rd32(c, gp_sub(c, GP_DSOCK_TIMEOUT));
        let base = DSOCK_CHANNEL_BASE;
        c.sw(base, 1);
        c.sw(
            base.wrapping_add(DSOCK_CHANNEL_TIMEOUT),
            timeout_initial as u64,
        );
        c.sw(base.wrapping_add(DSOCK_CHANNEL_PORT), 0xe4a);
        c.sw(base.wrapping_add(DSOCK_CHANNEL_HOST), chan_full);
        start_iface_call(c, net_iface)?;
        start_iface_call(c, net_iface)?;
        c.sw(self_lo.wrapping_add(NET_SETUP_PORT), chan_full);
        let ip = ip_full as u32;
        let b3 = (ip >> 24) & 0xff;
        let b2 = (ip >> 16) & 0xff;
        let b1 = (ip >> 8) & 0xff;
        let b0 = ip & 0xff;
        write_dotted_ip(c, frame, b3, b2, b1, b0);
        let port = c.lhu(base.wrapping_add(DSOCK_CHANNEL_PORT));
        let comm = c.lw(gp_sub(c, GP_COMM_SYSTEM));
        let channel = call_lanes(
            c,
            C_COMM_SYSTEM_CREATE_CHANNEL,
            &[comm, sx(frame), port, chan_full],
        )?;
        c.sw(self_lo.wrapping_add(NET_SETUP_CHANNEL), channel);
        let be3 = call_lanes(c, BE_LIBRARY_GET_INSTANCE, &[])?;
        let _ = call_lanes(c, BE_LIBRARY_GET_INTERFACE, &[be3, 4])?;
        let voip_word = rd32(c, DSOCK_VOIP_ENABLE);
        let voip_bit = (((voip_word as i32) >> 18) as u32) & 1;
        let mut timeout = rd32(c, gp_sub(c, GP_SETUP_TIMEOUT));
        let result = if voip_bit == 0 {
            0u64
        } else {
            let voip1 = c.lw(gp_add(c, GP_VOIP_MAN));
            call_lanes(c, VOIP_MAN_START, &[voip1, ip_full])?;
            let voip2 = c.lw(gp_add(c, GP_VOIP_MAN));
            let r = call_lanes(c, VOIP_MAN_ACTIVATE, &[voip2])?;
            timeout = rd32(c, gp_sub(c, GP_SETUP_TIMEOUT));
            r
        };
        c.sw(self_lo, 1);
        c.sw(self_lo.wrapping_add(NET_SETUP_TIMEOUT), timeout as u64);
        Ok(result)
    })
}

/// `void Net_AbortGameSetup(int* self, int arg)` (0x263ba8): drop the pending setup session:
/// remove its comm channel and stop VoIP when the channel exists, destroy the setup manager,
/// reset the lobby challenge lock, clear `self[0]`, and post the abort notice (`0x10c` for
/// `arg == 1`, `0x112` for `arg == 0`; none for any other `arg`). Returns the old body's whole
/// `v0` (1 for other args, else the old lobby event head).
pub fn net_abort_game_setup(c: &mut Cpu, self_full: u64, arg_full: u64) -> R<u64> {
    let self_lo = self_full as u32;
    let session = c.lw(self_lo);
    let session_zero = session == 0;
    if !session_zero {
        let comm = c.lw(gp_sub(c, GP_COMM_SYSTEM));
        let chan = c.lw(self_lo.wrapping_add(NET_SETUP_CHANNEL));
        let has_channel = call_lanes(c, C_COMM_SYSTEM_HAS_CHANNEL, &[comm, chan])?;
        if has_channel != 0 {
            let comm2 = c.lw(gp_sub(c, GP_COMM_SYSTEM));
            let chan2 = c.lw(self_lo.wrapping_add(NET_SETUP_CHANNEL));
            call_lanes(c, C_COMM_SYSTEM_CLOSE_CHANNEL, &[comm2, chan2])?;
            let voip1 = c.lw(gp_add(c, GP_VOIP_MAN));
            call_lanes(c, VOIP_MAN_DEACTIVATE, &[voip1])?;
            let voip2 = c.lw(gp_add(c, GP_VOIP_MAN));
            call_lanes(c, VOIP_MAN_STOP, &[voip2])?;
        }
    }
    let setup = c.lw(gp_add(c, GP_SETUP_MAN));
    let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN));
    let mut lobby_after = lobby;
    if setup != 0 {
        if session_zero {
            call_lanes(c, C_SETUP_MAN_DESTROY, &[lobby, arg_full])?;
        } else {
            call_lanes(c, C_SETUP_MAN_DESTROY, &[lobby])?;
        }
        lobby_after = c.lw(gp_sub(c, GP_LOBBY_MAN));
    }
    call_lanes(c, LOBBY_MAN_CLEAR_CHALLENGE_LOCK, &[lobby_after, 0])?;
    c.sw(self_lo, 0);
    if arg_full != 1 {
        if arg_full != 0 {
            return Ok(1);
        }
        let lobby2 = c.lw(gp_sub(c, GP_LOBBY_MAN));
        return post_event(c, lobby2, NET_EVENT_TYPE_112);
    }
    let lobby2 = c.lw(gp_sub(c, GP_LOBBY_MAN));
    post_event(c, lobby2, NET_EVENT_TYPE_10C)
}

/// `void Net_UpdateGameSetup(NetGameSetup* self)` (0x263cf0): advance the game-setup state
/// machine in `self[0]`. State 0/negative returns 1, states above 2 return 2. State 1 waits for
/// the comm channel: connected with a challenger aborts with 1, connected without one creates
/// the setup manager and says hello (moving to state 2), otherwise it checks the channel status
/// and the connect timer (negative aborts with 0; otherwise subtracts the app frame time).
/// State 2 waits for the setup manager: a channel error posts `0x113` unless the setup state is
/// `0xb` and aborts with 2; otherwise it runs the setup update and on state `0xd` destroys the
/// setup, disconnects the lobby, sets presence, configures the character/network interfaces and
/// launches the pre-game load screen (clearing `self[0]`), on `0xb` aborts with 2, and on any
/// other state returns `0xb`. Returns the old body's whole `v0`.
pub fn net_update_game_setup(c: &mut Cpu, self_full: u64) -> R<u64> {
    let self_lo = self_full as u32;
    let state = c.lw(self_lo.wrapping_add(NET_SETUP_STATE));
    if state == 1 {
        let comm = c.lw(gp_sub(c, GP_COMM_SYSTEM));
        let chan = c.lw(self_lo.wrapping_add(NET_SETUP_CHANNEL));
        let connected = call_lanes(c, C_COMM_SYSTEM_IS_CHANNEL_CONNECTED, &[comm, chan])?;
        let comm_reload = c.lw(gp_sub(c, GP_COMM_SYSTEM));
        if connected != 0 {
            let challenger = c.lw(self_lo.wrapping_add(NET_SETUP_ARG4));
            if challenger != 0 {
                return call_lanes(c, NET_ABORT_GAME_SETUP, &[self_full, 1]);
            }
            let app = c.lw(gp_sub(c, GP_APP));
            let app_be = c.lw((app as u32).wrapping_add(0x78));
            let _ = call_lanes(c, BE_LIBRARY_GET_INTERFACE, &[app_be, 7])?;
            let chan2 = c.lw(self_lo.wrapping_add(NET_SETUP_CHANNEL));
            let host = c.lw(self_lo.wrapping_add(NET_SETUP_PORT));
            let rank = c.lw(DSOCK_CHANNEL_RANK);
            call_lanes(c, C_SETUP_MAN_CREATE, &[chan2, host, rank])?;
            let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN));
            let setup = c.lw(gp_add(c, GP_SETUP_MAN));
            let hello_arg = c.lw((lobby as u32).wrapping_add(LOBBY_HELLO_RANK));
            call_lanes(c, C_SETUP_MAN_SEND_HELLO, &[setup, hello_arg])?;
            c.sw(self_lo, 2);
            return Ok(2);
        }
        let chan_stat = c.lw(self_lo.wrapping_add(NET_SETUP_CHANNEL));
        let status = call_lanes(
            c,
            C_COMM_SYSTEM_GET_CHANNEL_STATUS,
            &[comm_reload, chan_stat],
        )?;
        if status != 0 {
            return call_lanes(c, NET_ABORT_GAME_SETUP, &[self_full, 0]);
        }
        let timer = FpuF32(c.bus.read32(self_lo.wrapping_add(NET_SETUP_TIMEOUT)));
        let expired = timer.lt(FpuF32::ZERO);
        if !expired {
            let app = c.lw(gp_sub(c, GP_APP));
            let frame_time = FpuF32(c.bus.read32((app as u32).wrapping_add(0x14)));
            let remaining = timer - frame_time;
            c.bus
                .write32(self_lo.wrapping_add(NET_SETUP_TIMEOUT), remaining.0);
            return Ok(app);
        }
        return call_lanes(c, NET_ABORT_GAME_SETUP, &[self_full, 0]);
    }
    if (state as i64) < 2 {
        return Ok(1);
    }
    if state != 2 {
        return Ok(2);
    }
    let comm = c.lw(gp_sub(c, GP_COMM_SYSTEM));
    let chan = c.lw(self_lo.wrapping_add(NET_SETUP_CHANNEL));
    let status = call_lanes(c, C_COMM_SYSTEM_GET_CHANNEL_STATUS, &[comm, chan])?;
    if status != 0 {
        let setup = c.lw(gp_add(c, GP_SETUP_MAN));
        let setup_state = c.lw((setup as u32).wrapping_add(SETUP_STATE));
        if setup_state != 0xb {
            let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN));
            let event = call_lanes(
                c,
                EA_MEM_ALLOC_NAMED,
                &[8, NET_EVENT_TAG as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let event_lo = event as u32;
            c.sw(event_lo, NET_EVENT_TYPE_113 as u64);
            c.sw(event_lo.wrapping_add(4), NET_EVENT_VTABLE as u64);
            let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_HEAD));
            let node = call_lanes(
                c,
                EA_MEM_ALLOC_NAMED,
                &[0xc, STL_BLOCK_TAG as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let node_lo = node as u32;
            if sx(node_lo.wrapping_add(8)) != 0 {
                c.sw(node_lo.wrapping_add(8), event);
            }
            c.sw(node_lo, head);
            let next = c.lw((head as u32).wrapping_add(4));
            c.sw(node_lo.wrapping_add(4), next);
            let at = c.lw((head as u32).wrapping_add(4));
            c.sw(at as u32, node);
            c.sw((head as u32).wrapping_add(4), node);
        }
        return call_lanes(c, NET_ABORT_GAME_SETUP, &[self_full, 2]);
    }
    let setup = c.lw(gp_add(c, GP_SETUP_MAN));
    call_lanes(c, C_SETUP_MAN_UPDATE, &[setup])?;
    let setup2 = c.lw(gp_add(c, GP_SETUP_MAN));
    let setup_state = c.lw((setup2 as u32).wrapping_add(SETUP_STATE));
    if setup_state == 0xd {
        call_lanes(c, C_SETUP_MAN_DESTROY, &[setup_state])?;
        let lobby = c.lw(gp_sub(c, GP_LOBBY_MAN));
        call_lanes(c, LOBBY_MAN_DISCONNECT, &[lobby])?;
        c.sw(gp_sub(c, GP_NET_DISCONNECT_STATE), 0x34);
        let buddy = c.lw(gp_add(c, GP_BUDDY_MAN));
        if buddy == 0 {
            call_lanes(c, BUDDY_MAN_CREATE, &[])?;
        }
        let buddy_a = c.lw(gp_add(c, GP_BUDDY_MAN));
        let connected = call_lanes(c, BUDDY_MAN_IS_CONNECTED, &[buddy_a])?;
        let mut buddy_now = c.lw(gp_add(c, GP_BUDDY_MAN));
        if connected == 0 {
            let buddy_b = c.lw(gp_add(c, GP_BUDDY_MAN));
            call_lanes(c, BUDDY_MAN_RECONNECT, &[buddy_b])?;
            buddy_now = c.lw(gp_add(c, GP_BUDDY_MAN));
        }
        let lobby_pre = c.lw(gp_sub(c, GP_LOBBY_MAN));
        let lobby_use = if buddy_now == 0 {
            let lobby_call = c.lw(gp_sub(c, GP_LOBBY_MAN));
            call_lanes(c, LOBBY_MAN_DISCONNECT, &[lobby_call])?;
            c.lw(gp_sub(c, GP_LOBBY_MAN))
        } else {
            lobby_pre
        };
        let buddy_c = c.lw(gp_add(c, GP_BUDDY_MAN));
        let presence = c.lw((lobby_use as u32).wrapping_add(LOBBY_PRESENCE_FIELD));
        call_lanes(
            c,
            BUDDY_MAN_SET_PRESENCE,
            &[buddy_c, 1, 9, presence, 0, 0, 0, 0],
        )?;
        let app = c.lw(gp_sub(c, GP_APP));
        let app_be = c.lw((app as u32).wrapping_add(0x78));
        let iface_a = call_lanes(c, BE_LIBRARY_GET_INTERFACE, &[app_be, 7])?;
        let app2 = c.lw(gp_sub(c, GP_APP));
        let app_be2 = c.lw((app2 as u32).wrapping_add(0x78));
        let iface_b = call_lanes(c, BE_LIBRARY_GET_INTERFACE, &[app_be2, 1])?;
        let char_id = c.lw(DSOCK_PLAYER_CHAR);
        call_lanes(c, BE_NEW_PLAYER_INT_SET_CHARACTER, &[iface_b, 0, char_id])?;
        start_iface_call(c, iface_b)?;
        call_lanes(c, BE_BACKUP_PLAYER_SETUP, &[iface_a, 0])?;
        let game_comm = c.lw(gp_sub(c, GP_GAME_COMM));
        if game_comm != 0 {
            call_lanes(c, GAME_COMM_DESTROY, &[])?;
        }
        let port = c.lw(self_lo.wrapping_add(NET_SETUP_PORT));
        let channel = c.lw(self_lo.wrapping_add(NET_SETUP_CHANNEL));
        call_lanes(c, C_GAME_COMM_CREATE, &[channel, port])?;
        let screen = call_lanes(
            c,
            EA_MEM_ALLOC_NAMED,
            &[8, PRE_GAME_LOAD_SCREEN_TAG as u64, 0x100, 0],
        )?;
        let ctor = call_lanes(c, PRE_GAME_LOAD_SCREEN_CTOR, &[screen])?;
        let app3 = c.lw(gp_sub(c, GP_APP));
        let ret = call_lanes(c, APP_SET_NEXT_STATE, &[app3, ctor])?;
        c.sw(self_lo, 0);
        return Ok(ret);
    }
    if setup_state == 0xb {
        return call_lanes(c, NET_ABORT_GAME_SETUP, &[self_full, 2]);
    }
    Ok(0xb)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_man_remove_challenger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_remove_challenger(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_has_challenger_str(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_has_challenger_str(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_get_challenger_by_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_get_challenger_by_name(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_buddy_man_delete_message(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_delete_message(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_net_disconnect_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_disconnect_all(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_net_start_game_setup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_start_game_setup(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_net_abort_game_setup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_abort_game_setup(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_net_update_game_setup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_update_game_setup(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_3018,
        a_buddy_man_remove_challenger,
        "BuddyMan_RemoveChallenger",
    ),
    (
        0x0026_31e0,
        a_buddy_man_has_challenger_str,
        "BuddyMan_HasChallengerStr",
    ),
    (
        0x0026_3270,
        a_buddy_man_get_challenger_by_name,
        "BuddyMan_GetChallengerByName",
    ),
    (
        0x0026_3500,
        a_buddy_man_delete_message,
        "BuddyMan_DeleteMessage",
    ),
    (0x0026_36f0, a_net_disconnect_all, "Net_DisconnectAll"),
    (0x0026_39e0, a_net_start_game_setup, "Net_StartGameSetup"),
    (0x0026_3ba8, a_net_abort_game_setup, "Net_AbortGameSetup"),
    (0x0026_3cf0, a_net_update_game_setup, "Net_UpdateGameSetup"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_8`).
    const GATE: u32 = DATA + 0x2ac0;
    const MAGIC: u32 = 0x5e21_003d;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x11000;

    // Private fixture ranges: DATA + 0x20000 .. DATA + 0x2c000.
    const OBJ: u32 = DATA + 0x20000;
    const OBJ2: u32 = DATA + 0x20400;
    const LIST: u32 = DATA + 0x21000;
    const ELEM_BASE: u32 = DATA + 0x22000;
    const VT: u32 = DATA + 0x23000;
    const STR: u32 = DATA + 0x24000;
    const HEAD: u32 = DATA + 0x25000;
    const TAIL: u32 = DATA + 0x25200;
    const APP: u32 = DATA + 0x26000;
    const IFACE_BASE: u32 = DATA + 0x27000;
    const BUDDY: u32 = DATA + 0x28000;
    const LOBBY: u32 = DATA + 0x28200;
    const COMM: u32 = DATA + 0x28400;
    const VOIP: u32 = DATA + 0x28500;
    const SETUP: u32 = DATA + 0x28600;
    const EVENT_BASE: u32 = DATA + 0x29000;
    const ROSTER_ENTRY: u32 = DATA + 0x2a000;
    const GAMECOMM: u32 = DATA + 0x2b000;

    // CFG fields (u64 fields 8-byte aligned).
    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_RES: u32 = 0x08; // 8 x u64
    const CFG_INST_CNT: u32 = 0x48;
    const CFG_INST_RES: u32 = 0x50; // 4 x u64
    const CFG_IFACE_CNT: u32 = 0x70;
    const CFG_IFACE_RES: u32 = 0x78; // 4 x u64
    const CFG_FIND_INDEX: u32 = 0x98; // u64
    const CFG_IS_TEMP: u32 = 0xa0; // u64
    const CFG_HAS_MSG: u32 = 0xa8; // u64
    const CFG_ROSTER_IDX: u32 = 0xb0; // u64
    const CFG_ROSTER_ENTRY: u32 = 0xb8; // u64
    const CFG_DEL_RET: u32 = 0xc0; // u64
    const CFG_STRCMP_MATCH: u32 = 0xc8; // u64
    const CFG_IS_CONNECTED: u32 = 0xd0; // u64
    const CFG_COMM_CONNECTED: u32 = 0xd8; // u64
    const CFG_COMM_STATUS: u32 = 0xe0; // u64
    const CFG_ABORT_RET: u32 = 0xe8; // u64
    const CFG_DISCONNECT_RET: u32 = 0xf0; // u64
    const CFG_HAS_CHANNEL: u32 = 0xf8; // u64
    const CFG_UPDATE_STATE: u32 = 0x100; // u32
    const CFG_CREATE_SETUP_PTR: u32 = 0x104; // u32
    const CFG_CREATE_BUDDY_PTR: u32 = 0x108; // u32
    const CFG_CHANNEL_RET: u32 = 0x110; // u64
    const CFG_VOIP_ACTIVATE_RET: u32 = 0x118; // u64
    const CFG_CTOR_RET: u32 = 0x120; // u64
    const CFG_APP_STATE_RET: u32 = 0x128; // u64
    const CFG_TIMEOUT_AFTER: u32 = 0x130; // u64

    const J_DEL_T0: u32 = JOURNAL + 0x20;
    const J_PRES_T0: u32 = JOURNAL + 0x28;
    const J_PRES_T1: u32 = JOURNAL + 0x30;
    const J_STR: u32 = JOURNAL + 0x40;

    const LIBC_SPRINTF: u32 = 0x0041_7828;
    const VTABLE_TARGET: u32 = 0x0025_8cb0;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    fn set_args(c: &mut Cpu, vals: [u64; 8]) {
        for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(vals) {
            c.g[r][0] = v;
        }
    }

    /// Fake answer: leaves the whole 64-bit `v0` and zeroes the scratch argument/temporary
    /// lanes so the callers' untouched lane values are deterministic on both sides.
    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn make_vtable(c: &mut Cpu, vt: u32, delta: i16, target: u32) {
        put16(c, vt + 8, delta as u16);
        put32(c, vt + 0xc, target);
    }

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
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_find_challenger s07 OVERRIDE_00262E20 f_00262e20__generated |c| {
            let v = cfg64(c, CFG_FIND_INDEX);
            answer(c, v)
        };
        fake_send_decline s06 OVERRIDE_0025FC28 f_0025fc28__generated |c| {
            answer(c, 0)
        };
        fake_memmove s15 OVERRIDE_0041610C f_0041610c__generated |c| {
            answer(c, 0)
        };
        fake_buddy_is_temp s07 OVERRIDE_00262438 f_00262438__generated |c| {
            let v = cfg64(c, CFG_IS_TEMP);
            answer(c, v)
        };
        fake_has_message_from s07 OVERRIDE_00262A38 f_00262a38__generated |c| {
            let v = cfg64(c, CFG_HAS_MSG);
            answer(c, v)
        };
        fake_find_roster_entry s07 OVERRIDE_00262468 f_00262468__generated |c| {
            let v = cfg64(c, CFG_ROSTER_IDX);
            answer(c, v)
        };
        fake_get_roster_entry s07 OVERRIDE_002625C8 f_002625c8__generated |c| {
            let v = cfg64(c, CFG_ROSTER_ENTRY);
            answer(c, v)
        };
        fake_buddy_api_del s14 OVERRIDE_003F11F8 f_003f11f8__generated |c| {
            c.bus.write64(J_DEL_T0, c.g[T0][0]);
            let v = cfg64(c, CFG_DEL_RET);
            answer(c, v)
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let a = c.g[A0][0];
            let m = cfg64(c, CFG_STRCMP_MATCH);
            answer(c, if a == m { 0 } else { 1 })
        };
        fake_buddy_create s06 OVERRIDE_00260F80 f_00260f80__generated |c| {
            let p = cfg32(c, CFG_CREATE_BUDDY_PTR);
            c.bus.write32(GAME_GP.wrapping_add(GP_BUDDY_MAN), p);
            answer(c, 0)
        };
        fake_buddy_is_connected s06 OVERRIDE_00261460 f_00261460__generated |c| {
            let v = cfg64(c, CFG_IS_CONNECTED);
            answer(c, v)
        };
        fake_buddy_reconnect s06 OVERRIDE_002613C8 f_002613c8__generated |c| {
            answer(c, 0)
        };
        fake_buddy_disconnect s06 OVERRIDE_00261408 f_00261408__generated |c| {
            answer(c, 0)
        };
        fake_lobby_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated |c| {
            answer(c, 0)
        };
        fake_comm_disconnect s06 OVERRIDE_00255FA0 f_00255fa0__generated |c| {
            let v = cfg64(c, CFG_DISCONNECT_RET);
            answer(c, v)
        };
        fake_comm_has_channel s06 OVERRIDE_00255D38 f_00255d38__generated |c| {
            let v = cfg64(c, CFG_HAS_CHANNEL);
            answer(c, v)
        };
        fake_comm_close_channel s06 OVERRIDE_00255CC8 f_00255cc8__generated |c| {
            answer(c, 0)
        };
        fake_comm_connected s06 OVERRIDE_00255D50 f_00255d50__generated |c| {
            let v = cfg64(c, CFG_COMM_CONNECTED);
            answer(c, v)
        };
        fake_comm_status s06 OVERRIDE_00255E40 f_00255e40__generated |c| {
            let v = cfg64(c, CFG_COMM_STATUS);
            answer(c, v)
        };
        fake_comm_create_channel s06 OVERRIDE_00255BF8 f_00255bf8__generated |c| {
            let src = c.g[A1][0] as u32;
            for i in 0..0x20u32 {
                let b = c.lbu(src.wrapping_add(i)) as u8;
                c.bus.write8(J_STR.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
            }
            let v = cfg64(c, CFG_CHANNEL_RET);
            answer(c, v)
        };
        fake_clear_challenge_lock s06 OVERRIDE_0025F740 f_0025f740__generated |c| {
            answer(c, 0)
        };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = cfg32(c, CFG_ALLOC_CNT);
            c.bus.write32(CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_ALLOC_RES + 8 * (n % 8));
            answer(c, v)
        };
        fake_voip_start s07 OVERRIDE_00266D58 f_00266d58__generated |c| {
            answer(c, 0)
        };
        fake_voip_activate s07 OVERRIDE_00266E30 f_00266e30__generated |c| {
            let after = cfg64(c, CFG_TIMEOUT_AFTER);
            c.bus.write32(GAME_GP.wrapping_sub(GP_SETUP_TIMEOUT), after as u32);
            let v = cfg64(c, CFG_VOIP_ACTIVATE_RET);
            answer(c, v)
        };
        fake_voip_deactivate s07 OVERRIDE_00266E88 f_00266e88__generated |c| {
            answer(c, 0)
        };
        fake_voip_stop s07 OVERRIDE_00266DF8 f_00266df8__generated |c| {
            answer(c, 0)
        };
        fake_bel_get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let n = cfg32(c, CFG_INST_CNT);
            c.bus.write32(CFG + CFG_INST_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_INST_RES + 8 * (n % 4));
            answer(c, v)
        };
        fake_bel_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let n = cfg32(c, CFG_IFACE_CNT);
            c.bus.write32(CFG + CFG_IFACE_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_IFACE_RES + 8 * (n % 4));
            answer(c, v)
        };
        fake_be_set_humans s01 OVERRIDE_00144AA8 f_00144aa8__generated |c| {
            answer(c, 0)
        };
        fake_be_set_pad s01 OVERRIDE_001472C8 f_001472c8__generated |c| {
            answer(c, 0)
        };
        fake_be_set_character s01 OVERRIDE_00147338 f_00147338__generated |c| {
            answer(c, 0)
        };
        fake_be_backup_player s01 OVERRIDE_0014EBF8 f_0014ebf8__generated |c| {
            answer(c, 0)
        };
        fake_setup_create s07 OVERRIDE_00264030 f_00264030__generated |c| {
            let p = cfg32(c, CFG_CREATE_SETUP_PTR);
            c.bus.write32(GAME_GP.wrapping_add(GP_SETUP_MAN), p);
            answer(c, 0)
        };
        fake_setup_send_hello s07 OVERRIDE_00264CB8 f_00264cb8__generated |c| {
            answer(c, 0)
        };
        fake_setup_destroy s07 OVERRIDE_00264098 f_00264098__generated |c| {
            answer(c, 0)
        };
        fake_setup_update s07 OVERRIDE_002642B8 f_002642b8__generated |c| {
            let setup = c.g[A0][0] as u32;
            let state = cfg32(c, CFG_UPDATE_STATE);
            c.bus.write32(setup, state);
            answer(c, 0)
        };
        fake_net_abort s07 OVERRIDE_00263BA8 f_00263ba8__generated |c| {
            let v = cfg64(c, CFG_ABORT_RET);
            answer(c, v)
        };
        fake_set_presence s07 OVERRIDE_00262768 f_00262768__generated |c| {
            c.bus.write64(J_PRES_T0, c.g[T0][0]);
            c.bus.write64(J_PRES_T1, c.g[T1][0]);
            answer(c, 0)
        };
        fake_game_comm_create s06 OVERRIDE_00256BF8 f_00256bf8__generated |c| {
            answer(c, 0)
        };
        fake_game_comm_destroy s06 OVERRIDE_00256C50 f_00256c50__generated |c| {
            answer(c, 0)
        };
        fake_pre_game_ctor s06 OVERRIDE_00232720 f_00232720__generated |c| {
            let v = cfg64(c, CFG_CTOR_RET);
            answer(c, v)
        };
        fake_app_set_next_state s10 OVERRIDE_00316EF8 f_00316ef8__generated |c| {
            let v = cfg64(c, CFG_APP_STATE_RET);
            answer(c, v)
        };
        fake_vtable_target s06 OVERRIDE_00258CB0 f_00258cb0__generated |c| {
            answer(c, 0)
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let buf = c.g[A0][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let a3 = c.g[A3][0] as u32;
            let t0 = c.g[T0][0] as u32;
            let t1 = c.g[T1][0] as u32;
            let s = format!("{}.{}.{}.{}", a2, a3, t0, t1);
            for (i, b) in s.bytes().enumerate() {
                c.sb(buf.wrapping_add(i as u32), b as u64);
            }
            c.sb(buf.wrapping_add(s.len() as u32), 0);
            answer(c, s.len() as u64)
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..0x200 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x80 / 4 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        r
    }

    fn run_calls(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    fn full_word(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    // --- BuddyMan_RemoveChallenger. -------------------------------------------------------------
    // Branches: FindChallengerIndex negative (-1 / 0x80000000) early return; nonnegative index
    // 0..count-1; SendDecline; last element (no memmove) and earlier element (memmove with its
    // byte count); null slot (no virtual release) and challenger release with positive/zero/
    // negative vtable deltas; IsTemp zero, nonzero, high-word-only nonzero; HasMessageFrom zero
    // and nonzero (including high-word-only, returned whole); FindRosterEntry -> GetRosterEntry
    // zero and nonzero (whole 64-bit index and pointer lanes forwarded); BuddyApi_Del with its
    // t0=600 journal and whole-64-bit answer.

    wrapped!(old_remove_challenger, ssx3_ee::s07::f_00263018__generated);
    wrapped!(new_remove_challenger, a_buddy_man_remove_challenger);

    #[test]
    fn buddy_man_remove_challenger_boundary() {
        run_calls(
            old_remove_challenger,
            new_remove_challenger,
            0x0026_3018,
            120,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x100 / 4);
                fill(c, r, LIST, 0x80 / 4);
                fill(c, r, ELEM_BASE, 0x200 / 4);
                fill(c, r, VT, 0x40 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN), LOBBY);
                let count = 1 + ((seed / 5) % 3);
                for i in 0..count {
                    let elem = if (seed.wrapping_add(i * 3)) % 4 == 0 {
                        0
                    } else {
                        ELEM_BASE + 0x80 * i
                    };
                    put32(c, LIST + 4 * i, elem);
                    if elem != 0 {
                        put32(c, elem + CHALLENGER_VPTR, VT);
                    }
                }
                put32(c, OBJ + BM_CHALLENGERS_BEGIN, LIST);
                put32(c, OBJ + BM_CHALLENGERS_END, LIST + 4 * count);
                let delta: i16 = match seed % 3 {
                    0 => -0x10,
                    1 => 0,
                    _ => 8,
                };
                make_vtable(c, VT, delta, VTABLE_TARGET);
                let negative = seed % 6 == 0;
                let idx = if negative { 0 } else { (seed / 6) % count };
                let index_full = if seed % 12 == 0 {
                    sx(0x8000_0000)
                } else if negative {
                    sx(0xffff_ffff)
                } else {
                    idx as u64
                };
                put64(c, CFG + CFG_FIND_INDEX, index_full);
                let is_temp = match (seed / 4) % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => sx(0xffff_ffff),
                    _ => (r.next_u32() as u64) | 1,
                };
                put64(c, CFG + CFG_IS_TEMP, is_temp);
                let has_msg = match (seed / 7) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0002_0000_0000,
                    _ => sx(0xdead_beef),
                };
                put64(c, CFG + CFG_HAS_MSG, has_msg);
                let roster_idx = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(0xffff_ffff),
                    _ => 0x0000_0003_0000_0007,
                };
                put64(c, CFG + CFG_ROSTER_IDX, roster_idx);
                let entry = match (seed / 3) % 4 {
                    0 => 0u64,
                    1 => ROSTER_ENTRY as u64,
                    2 => 0x0000_0002_0000_0000 | ROSTER_ENTRY as u64,
                    _ => sx(0x8000_0001),
                };
                put64(c, CFG + CFG_ROSTER_ENTRY, entry);
                let del_ret = match (seed / 2) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0002,
                    _ => full_word(r),
                };
                put64(c, CFG + CFG_DEL_RET, del_ret);
                let this_full = 0x0000_0006_0000_0000u64 | OBJ as u64;
                let name_full = 0x0000_0005_0000_0000u64 | STR as u64;
                set_args(c, [this_full, name_full, 0, 0, 0, 0, 0, 0]);
            },
        );
    }

    // --- BuddyMan_HasChallengerStr. -------------------------------------------------------------
    // Branches: empty vector (0), vector count 1..3 scanning with mismatch then match at first/
    // middle/last (loop stop) or no match (0); `*name` pointer dereferenced and passed whole in
    // the strcmp lanes.

    wrapped!(old_has_challenger_str, ssx3_ee::s07::f_002631e0__generated);
    wrapped!(new_has_challenger_str, a_buddy_man_has_challenger_str);

    #[test]
    fn buddy_man_has_challenger_str_boundary() {
        run_calls(
            old_has_challenger_str,
            new_has_challenger_str,
            0x0026_31e0,
            96,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x100 / 4);
                fill(c, r, LIST, 0x80 / 4);
                fill(c, r, ELEM_BASE, 0x300 / 4);
                fill(c, r, STR, 0x400 / 4);
                let count = (seed / 4) % 4;
                for i in 0..count {
                    let elem = ELEM_BASE + 0x80 * i;
                    let text = STR + 0x20 * (i + 1);
                    put32(c, LIST + 4 * i, elem);
                    put32(c, elem, text);
                }
                put32(c, OBJ + BM_CHALLENGERS_BEGIN, LIST);
                put32(c, OBJ + BM_CHALLENGERS_END, LIST + 4 * count);
                let name_buf = STR + 0x200;
                put32(c, name_buf, STR + 0x300);
                let match_ptr = if count > 0 && (seed / 2) % 3 != 0 {
                    let m = (seed / 3) % count;
                    (STR + 0x20 * (m + 1)) as u64
                } else {
                    0xdead_beefu64
                };
                put64(c, CFG + CFG_STRCMP_MATCH, match_ptr);
                let name_ptr_full = if seed % 2 == 0 {
                    0x0000_0004_0000_0000u64 | name_buf as u64
                } else {
                    name_buf as u64
                };
                set_args(c, [OBJ as u64, name_ptr_full, 0, 0, 0, 0, 0, 0]);
            },
        );
    }

    // --- BuddyMan_GetChallengerByName. ----------------------------------------------------------
    // Branches: empty vector (0), vector count 1..3 with match at first/middle/last (returns the
    // whole lw-loaded challenger pointer) or no match (0); name pointer forwarded whole in a1.

    wrapped!(
        old_get_challenger_by_name,
        ssx3_ee::s07::f_00263270__generated
    );
    wrapped!(
        new_get_challenger_by_name,
        a_buddy_man_get_challenger_by_name
    );

    #[test]
    fn buddy_man_get_challenger_by_name_boundary() {
        run_calls(
            old_get_challenger_by_name,
            new_get_challenger_by_name,
            0x0026_3270,
            96,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x100 / 4);
                fill(c, r, LIST, 0x80 / 4);
                fill(c, r, ELEM_BASE, 0x300 / 4);
                fill(c, r, STR, 0x400 / 4);
                let count = (seed / 4) % 4;
                for i in 0..count {
                    let elem = ELEM_BASE + 0x80 * i;
                    let text = STR + 0x20 * (i + 1);
                    put32(c, LIST + 4 * i, elem);
                    put32(c, elem, text);
                }
                put32(c, OBJ + BM_CHALLENGERS_BEGIN, LIST);
                put32(c, OBJ + BM_CHALLENGERS_END, LIST + 4 * count);
                let match_ptr = if count > 0 && (seed / 2) % 3 != 0 {
                    let m = (seed / 3) % count;
                    (STR + 0x20 * (m + 1)) as u64
                } else {
                    0xdead_beefu64
                };
                put64(c, CFG + CFG_STRCMP_MATCH, match_ptr);
                let name_full = 0x0000_0004_0000_0000u64 | (STR + 0x300) as u64;
                set_args(c, [OBJ as u64, name_full, 0, 0, 0, 0, 0, 0]);
            },
        );
    }

    // --- BuddyMan_DeleteMessage. ----------------------------------------------------------------
    // Branches: empty vector (returns begin); no match after scanning (returns begin); match at
    // the last real element (no memmove, virtual release); match in the middle (memmove with its
    // byte count + virtual release); match only at begin (never scanned -> no call); match a null
    // slot with msg 0 (item-zero branch skips release, memmove in the middle); match the finish
    // word (old initial read, negative byte count passed to memmove, then release); match at last
    // with item zero (no calls). Vtable deltas positive/zero/negative.

    wrapped!(old_delete_message, ssx3_ee::s07::f_00263500__generated);
    wrapped!(new_delete_message, a_buddy_man_delete_message);

    #[test]
    fn buddy_man_delete_message_boundary() {
        run_calls(
            old_delete_message,
            new_delete_message,
            0x0026_3500,
            96,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x100 / 4);
                fill(c, r, LIST, 0x100 / 4);
                fill(c, r, ELEM_BASE, 0x400 / 4);
                fill(c, r, VT, 0x80 / 4);
                let mode = seed % 8;
                let delta: i16 = match seed % 3 {
                    0 => -0x10,
                    1 => 0,
                    _ => 8,
                };
                make_vtable(c, VT, delta, VTABLE_TARGET);
                for i in 0..4u32 {
                    let elem = ELEM_BASE + 0x80 * i;
                    put32(c, elem + MESSAGE_VPTR, VT);
                }
                let (n, msg): (u32, u64) = match mode {
                    0 => {
                        put32(c, OBJ + BM_MESSAGES_BEGIN, LIST);
                        put32(c, OBJ + BM_MESSAGES_END, LIST);
                        set_args(c, [OBJ as u64, 0x1234, 0, 0, 0, 0, 0, 0]);
                        return;
                    }
                    1 => {
                        for i in 0..3u32 {
                            put32(c, LIST + 4 * i, ELEM_BASE + 0x80 * i);
                        }
                        put32(c, LIST + 12, 0x1111_1111);
                        (3, 0xdead_beefu64)
                    }
                    2 => {
                        for i in 0..3u32 {
                            put32(c, LIST + 4 * i, ELEM_BASE + 0x80 * i);
                        }
                        put32(c, LIST + 12, 0x1111_1111);
                        (3, (ELEM_BASE + 0x100) as u64)
                    }
                    3 => {
                        for i in 0..3u32 {
                            put32(c, LIST + 4 * i, ELEM_BASE + 0x80 * i);
                        }
                        put32(c, LIST + 12, 0x1111_1111);
                        (3, (ELEM_BASE + 0x80) as u64)
                    }
                    4 => {
                        put32(c, LIST, ELEM_BASE);
                        put32(c, LIST + 4, ELEM_BASE + 0x80);
                        put32(c, LIST + 8, ELEM_BASE + 0x100);
                        put32(c, LIST + 12, 0x1111_1111);
                        (3, ELEM_BASE as u64)
                    }
                    5 => {
                        put32(c, LIST, ELEM_BASE);
                        put32(c, LIST + 4, 0);
                        put32(c, LIST + 8, ELEM_BASE + 0x100);
                        put32(c, LIST + 12, 0x1111_1111);
                        (3, 0u64)
                    }
                    6 => {
                        put32(c, LIST, ELEM_BASE);
                        put32(c, LIST + 4, ELEM_BASE + 0x80);
                        put32(c, LIST + 8, ELEM_BASE + 0x180);
                        (2, (ELEM_BASE + 0x180) as u64)
                    }
                    _ => {
                        put32(c, LIST, ELEM_BASE);
                        put32(c, LIST + 4, 0);
                        put32(c, LIST + 8, 0x3333_3333);
                        put32(c, LIST + 12, 0x4444_4444);
                        (2, 0u64)
                    }
                };
                put32(c, OBJ + BM_MESSAGES_BEGIN, LIST);
                put32(c, OBJ + BM_MESSAGES_END, LIST + 4 * n);
                let msg_full = if mode == 1 {
                    // Noncanonical msg mismatch with full 64-bit comparison.
                    0x0000_0001_0000_0007u64
                } else {
                    msg
                };
                set_args(c, [OBJ as u64, msg_full, 0, 0, 0, 0, 0, 0]);
            },
        );
    }

    // --- Net_DisconnectAll. ---------------------------------------------------------------------
    // Branches: buddy manager absent (create, which writes its pointer) and present; connected
    // vs reconnect; buddy still null after reconnect (pre-lobby disconnect); comm state 1 (idle,
    // returns 0 without disconnect/store) vs other states; C_COMM_SYSTEM_DISCONNECT with arg 0
    // (returns its whole answer, clears self) and arg nonzero including high-word-only (posts a
    // 0x116 event, links the node, clears self, returns the old head); node pointer + 8 != 0
    // normal branch.

    wrapped!(old_disconnect_all, ssx3_ee::s07::f_002636f0__generated);
    wrapped!(new_disconnect_all, a_net_disconnect_all);

    #[test]
    fn net_disconnect_all_boundary() {
        run_calls(
            old_disconnect_all,
            new_disconnect_all,
            0x0026_36f0,
            112,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40 / 4);
                fill(c, r, BUDDY, 0x100 / 4);
                fill(c, r, LOBBY, 0x100 / 4);
                fill(c, r, COMM, 0x40 / 4);
                fill(c, r, HEAD, 0x40 / 4);
                fill(c, r, TAIL, 0x40 / 4);
                fill(c, r, EVENT_BASE, 0x200 / 4);
                put32(c, LOBBY + LOBBY_EVENT_HEAD, HEAD);
                put32(c, HEAD + 4, TAIL);
                put32(c, TAIL, 0x1234_5678);
                put64(c, CFG + CFG_ALLOC_RES, EVENT_BASE as u64);
                put64(c, CFG + CFG_ALLOC_RES + 8, (EVENT_BASE + 0x80) as u64);
                put32(c, CFG + CFG_CREATE_BUDDY_PTR, BUDDY);
                let mode = seed % 14;
                let (buddy0, connected, state, arg_full, create_ptr) = match mode {
                    0 => (BUDDY, 1u64, 1u32, 0u64, BUDDY),
                    1 => (BUDDY, 1, 1, 1, BUDDY),
                    2 => (0, 0, 2, 0, BUDDY),
                    3 => (BUDDY, 0, 0, 0x0000_0001_0000_0000u64, BUDDY),
                    4 => (0, 0, 1, 0, 0),
                    5 => (BUDDY, 0x0000_0002_0000_0000u64, 1, 1, BUDDY),
                    6 => (BUDDY, 1, 3, 2, BUDDY),
                    7 => (0, 1, 0, 0, BUDDY),
                    8 => (BUDDY, 0, 2, 0x0000_0003_0000_0000u64, BUDDY),
                    9 => (BUDDY, 1, 0xffff_ffff, 0, BUDDY),
                    10 => (0, 0, 0, 1, BUDDY),
                    11 => (BUDDY, 0, 1, r.next_u32() as u64 | 1, BUDDY),
                    12 => (0, 1, 2, 0, BUDDY),
                    _ => (BUDDY, 1, 0, 0, BUDDY),
                };
                put32(c, CFG + CFG_CREATE_BUDDY_PTR, create_ptr);
                put64(c, CFG + CFG_IS_CONNECTED, connected);
                put64(c, CFG + CFG_DISCONNECT_RET, full_word(r));
                put32(c, GAME_GP.wrapping_add(GP_BUDDY_MAN), buddy0);
                put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN), LOBBY);
                put32(c, GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
                put32(c, COMM + COMM_STATE, state);
                let self_full = 0x0000_0007_0000_0000u64 | OBJ as u64;
                set_args(c, [self_full, arg_full, 0, 0, 0, 0, 0, 0]);
            },
        );
    }

    // --- Net_StartGameSetup. --------------------------------------------------------------------
    // Branches: VoIP enable bit clear (returns 0) and set (two VoIP calls, reload of the timeout
    // word after them, returns cVoipMan_Activate's whole answer); ip bytes with 1/2/3 decimal
    // digits (string journaled at C_COMM_SYSTEM_CREATE_CHANNEL and compared); noncanonical high
    // words on self/ip/chan/a3 forwarded full; three interface vtable calls with positive/zero/
    // negative deltas. The old sprintf call is folded out by the map; the typed body writes the
    // same text into its scratch frame.

    wrapped!(old_start_game_setup, ssx3_ee::s07::f_002639e0__generated);
    wrapped!(new_start_game_setup, a_net_start_game_setup);

    fn drop_sprintf(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == LIBC_SPRINTF {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn net_start_game_setup_boundary() {
        fakes::boundary_mapped(
            old_start_game_setup,
            new_start_game_setup,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0026_39e0);
                fill(c, &mut r, OBJ, 0x40 / 4);
                fill(c, &mut r, OBJ2, 0x40 / 4);
                fill(c, &mut r, APP, 0x100 / 4);
                fill(c, &mut r, IFACE_BASE, 0x200 / 4);
                fill(c, &mut r, VT, 0x80 / 4);
                fill(c, &mut r, VOIP, 0x40 / 4);
                fill(c, &mut r, COMM, 0x40 / 4);
                put32(c, APP + 0x78, OBJ2);
                put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
                put32(c, GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
                put32(c, GAME_GP.wrapping_add(GP_VOIP_MAN), VOIP);
                let deltas = [-0x10i16, 0, 8];
                for i in 0..3u32 {
                    let iface = IFACE_BASE + 0x80 * i;
                    let vt = VT + 0x20 * i;
                    put32(c, iface + 0x0c, vt);
                    make_vtable(c, vt, deltas[i as usize], VTABLE_TARGET);
                }
                let insts = [
                    0x0000_0001_0000_0000u64 | OBJ2 as u64,
                    0x0000_0002_0000_0000u64 | OBJ2 as u64,
                    0x0000_0003_0000_0000u64 | OBJ2 as u64,
                    full_word(&mut r),
                ];
                for (i, v) in insts.into_iter().enumerate() {
                    put64(c, CFG + CFG_INST_RES + 8 * i as u32, v);
                }
                let ifaces = [
                    0x0000_0004_0000_0000u64 | IFACE_BASE as u64,
                    0x0000_0005_0000_0000u64 | (IFACE_BASE + 0x80) as u64,
                    0x0000_0006_0000_0000u64 | (IFACE_BASE + 0x100) as u64,
                    0x0000_0007_0000_0000u64,
                ];
                for (i, v) in ifaces.into_iter().enumerate() {
                    put64(c, CFG + CFG_IFACE_RES + 8 * i as u32, v);
                }
                let ip_lo = match seed % 8 {
                    0 => 0u32,
                    1 => 0x0102_0304,
                    2 => 0x7f00_0001,
                    3 => 0xc0a8_010a,
                    4 => 0xffff_ffff,
                    5 => 0x0000_00ff,
                    6 => 0x0a00_00ff,
                    _ => r.next_u32(),
                };
                let ip_full = if seed % 2 == 0 {
                    0x0000_0005_0000_0000u64 | ip_lo as u64
                } else {
                    ip_lo as u64
                };
                let chan_full = 0x0000_0009_0000_0000u64 | (r.next_u32() as u64);
                let a3_full = 0x0000_000a_0000_0000u64 | (r.next_u32() as u64);
                let t0_full = 0x0000_000b_0000_0000u64 | (r.next_u32() as u64);
                let voip_word = match seed % 3 {
                    0 => 0u32,
                    1 => 1u32 << 18,
                    _ => r.next_u32(),
                };
                put32(c, DSOCK_VOIP_ENABLE, voip_word);
                let timeout_before = 0x3f80_0000u32 ^ (r.next_u32() & 0x007f_ffff);
                let timeout_after = 0x4000_0000u32 ^ r.next_u32();
                put32(c, GAME_GP.wrapping_sub(GP_DSOCK_TIMEOUT), r.next_u32());
                put32(c, GAME_GP.wrapping_sub(GP_SETUP_TIMEOUT), timeout_before);
                put64(c, CFG + CFG_TIMEOUT_AFTER, timeout_after as u64);
                put64(c, CFG + CFG_CHANNEL_RET, full_word(&mut r));
                put64(c, CFG + CFG_VOIP_ACTIVATE_RET, full_word(&mut r));
                let self_full = 0x0000_0006_0000_0000u64 | OBJ as u64;
                set_args(
                    c,
                    [self_full, ip_full, chan_full, a3_full, t0_full, 0, 0, 0],
                );
                arm(c);
            },
            drop_sprintf,
            &[],
        );
    }

    // --- Net_AbortGameSetup. --------------------------------------------------------------------
    // Branches: session absent and present; channel missing vs present (close + VoIP deactivate/
    // stop); setup manager absent vs present (destroy receives the stale incoming a1=arg when
    // the session path was skipped, else zero); clear-challenge-lock; arg 1 (event 0x10c + node
    // insert, returns head), arg 0 (event 0x112 + node insert, returns head), other args
    // including high-word-only nonzero (clears self, returns 1, no event).

    wrapped!(old_abort_game_setup, ssx3_ee::s07::f_00263ba8__generated);
    wrapped!(new_abort_game_setup, a_net_abort_game_setup);

    #[test]
    fn net_abort_game_setup_boundary() {
        run_calls(
            old_abort_game_setup,
            new_abort_game_setup,
            0x0026_3ba8,
            144,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40 / 4);
                fill(c, r, LOBBY, 0x100 / 4);
                fill(c, r, SETUP, 0x40 / 4);
                fill(c, r, HEAD, 0x40 / 4);
                fill(c, r, TAIL, 0x40 / 4);
                fill(c, r, EVENT_BASE, 0x200 / 4);
                fill(c, r, COMM, 0x40 / 4);
                fill(c, r, VOIP, 0x40 / 4);
                put32(c, LOBBY + LOBBY_EVENT_HEAD, HEAD);
                put32(c, HEAD + 4, TAIL);
                put32(c, TAIL, 0x1234_5678);
                put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN), LOBBY);
                put32(c, GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
                put32(c, GAME_GP.wrapping_add(GP_VOIP_MAN), VOIP);
                put64(c, CFG + CFG_ALLOC_RES, EVENT_BASE as u64);
                put64(c, CFG + CFG_ALLOC_RES + 8, (EVENT_BASE + 0x80) as u64);
                let mode = seed % 12;
                let (session, has_channel, setup, arg_full): (u32, u64, bool, u64) = match mode {
                    0 => (0, 1, false, 0),
                    1 => (0, 1, false, 1),
                    2 => (0, 1, false, 2),
                    3 => (0, 1, true, 1),
                    4 => (0x1234_5678, 1, true, 0),
                    5 => (0x8000_0001, 0, false, 2),
                    6 => (0x1234_5678, 1, false, 0x0000_0001_0000_0000),
                    7 => (0, 1, true, 0),
                    8 => (0x1234_5678, 0x0000_0002_0000_0000, true, 1),
                    9 => (0, 1, false, 0x0000_0003_0000_0000),
                    10 => (0x1234_5678, 0, true, 1),
                    _ => (0, 1, false, 0xffff_ffff_ffff_ffff),
                };
                put32(c, OBJ, session);
                put32(c, OBJ + NET_SETUP_CHANNEL, r.next_u32());
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_SETUP_MAN),
                    if setup { SETUP } else { 0 },
                );
                put64(c, CFG + CFG_HAS_CHANNEL, has_channel);
                set_args(c, [OBJ as u64, arg_full, 0, 0, 0, 0, 0, 0]);
            },
        );
    }

    // --- Net_UpdateGameSetup. -------------------------------------------------------------------
    // Branches: state 0 / negative -> 1; state >= 3 -> 2; state 1 connected with challenger ->
    // abort 1; state 1 connected without challenger -> create setup + hello, state 2, returns 2;
    // state 1 not connected -> status error (abort 0); status 0 with negative timer (abort 0) and
    // non-negative timer (sub.s countdown, returns app pointer); state 2 status error with setup
    // state != 0xb (0x113 event + node insert + abort 2) and == 0xb (abort 2); state 2 status 0
    // update: state 0xd launch (destroy receives 0xd, lobby disconnect, net-state store, buddy
    // create/connected/reconnect/pre-lobby disconnect variants, presence t-lanes, two interface
    // calls, character set + virtual submit, backup player, optional game comm destroy, game
    // comm create, screen alloc/ctor, next-state call returning whole answer and clearing self),
    // state 0xb abort 2, other state -> 0xb. Full-64 compares exercised on incoming self, state
    // answers and timers.

    wrapped!(old_update_game_setup, ssx3_ee::s07::f_00263cf0__generated);
    wrapped!(new_update_game_setup, a_net_update_game_setup);

    #[test]
    fn net_update_game_setup_boundary() {
        run_calls(
            old_update_game_setup,
            new_update_game_setup,
            0x0026_3cf0,
            240,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40 / 4);
                fill(c, r, OBJ2, 0x40 / 4);
                fill(c, r, APP, 0x100 / 4);
                fill(c, r, IFACE_BASE, 0x200 / 4);
                fill(c, r, BUDDY, 0x100 / 4);
                fill(c, r, LOBBY, 0x100 / 4);
                fill(c, r, COMM, 0x40 / 4);
                fill(c, r, SETUP, 0x40 / 4);
                fill(c, r, HEAD, 0x40 / 4);
                fill(c, r, TAIL, 0x40 / 4);
                fill(c, r, EVENT_BASE, 0x200 / 4);
                fill(c, r, GAMECOMM, 0x40 / 4);
                fill(c, r, VT, 0x80 / 4);
                put32(c, APP + 0x78, OBJ2);
                put32(c, LOBBY + LOBBY_HELLO_RANK, r.next_u32());
                put32(c, LOBBY + LOBBY_PRESENCE_FIELD, r.next_u32());
                put32(c, LOBBY + LOBBY_EVENT_HEAD, HEAD);
                put32(c, HEAD + 4, TAIL);
                put32(c, TAIL, 0x1234_5678);
                put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
                put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN), LOBBY);
                put32(c, GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
                put32(c, GAME_GP.wrapping_sub(GP_GAME_COMM), 0);
                put32(c, GAME_GP.wrapping_add(GP_BUDDY_MAN), BUDDY);
                put32(c, GAME_GP.wrapping_add(GP_SETUP_MAN), SETUP);
                put32(c, DSOCK_CHANNEL_RANK, r.next_u32());
                put32(c, DSOCK_PLAYER_CHAR, r.next_u32());
                put64(c, CFG + CFG_ALLOC_RES, EVENT_BASE as u64);
                put64(c, CFG + CFG_ALLOC_RES + 8, (EVENT_BASE + 0x80) as u64);
                put64(c, CFG + CFG_ABORT_RET, full_word(r));
                put32(c, CFG + CFG_CREATE_SETUP_PTR, SETUP);
                put32(c, CFG + CFG_CREATE_BUDDY_PTR, BUDDY);
                let deltas = [-0x10i16, 0, 8];
                for i in 0..3u32 {
                    let iface = IFACE_BASE + 0x80 * i;
                    let vt = VT + 0x20 * i;
                    put32(c, iface + 0x0c, vt);
                    make_vtable(c, vt, deltas[i as usize], VTABLE_TARGET);
                }
                let mode = seed % 16;
                let self_full = 0x0000_0003_0000_0000u64 | OBJ as u64;
                let state: u32;
                let mut comm_connected = 0u64;
                let mut comm_status = 0u64;
                let mut timer = 0u32;
                let mut has_challenger = 0u32;
                let mut update_state = 0u32;
                let mut setup_state = 0u32;
                let mut buddy0 = 0u32;
                let mut is_connected = 0u64;
                let mut game_comm = 0u32;
                match mode {
                    0 => {
                        state = 0;
                    }
                    1 => {
                        state = 0xffff_ffff;
                    }
                    2 => {
                        state = 3;
                    }
                    3 => {
                        state = 1;
                        comm_connected = 1;
                        has_challenger = 1;
                    }
                    4 => {
                        state = 1;
                        comm_connected = 0x0000_0002_0000_0000u64;
                        has_challenger = 0;
                    }
                    5 => {
                        state = 1;
                        comm_connected = 0;
                        comm_status = 0x0000_0004_0000_0000u64;
                    }
                    6 => {
                        state = 1;
                        comm_connected = 0;
                        comm_status = 0;
                        timer = match (seed / 16) % 4 {
                            0 => 0xbf80_0000,
                            1 => 0xffc0_0000,
                            2 => 0xffff_ffff,
                            _ => r.next_u32() | 0x8000_0000,
                        };
                    }
                    7 => {
                        state = 1;
                        comm_connected = 0;
                        comm_status = 0;
                        timer = match (seed / 16) % 4 {
                            0 => 0,
                            1 => 0x8000_0000,
                            2 => 0x3f80_0000,
                            _ => r.next_u32() & 0x7fff_ffff,
                        };
                        put32(c, APP + 0x14, r.next_u32());
                    }
                    8 => {
                        state = 2;
                        comm_status = 0x0000_0005_0000_0000u64;
                        setup_state = if seed % 2 == 0 { 5 } else { 0xffff_ffff };
                    }
                    9 => {
                        state = 2;
                        comm_status = 1;
                        setup_state = 0xb;
                    }
                    10 => {
                        state = 2;
                        comm_status = 0;
                        setup_state = 0;
                        update_state = 0xd;
                        buddy0 = BUDDY;
                        is_connected = 1;
                        game_comm = 0;
                    }
                    11 => {
                        state = 2;
                        comm_status = 0;
                        setup_state = 0;
                        update_state = 0xd;
                        buddy0 = 0;
                        is_connected = 0;
                        game_comm = GAMECOMM;
                    }
                    12 => {
                        state = 2;
                        comm_status = 0;
                        setup_state = 0;
                        update_state = 0xd;
                        buddy0 = 0;
                        is_connected = 0x0000_0006_0000_0000u64;
                        game_comm = 0;
                        put32(c, CFG + CFG_CREATE_BUDDY_PTR, 0);
                    }
                    13 => {
                        state = 2;
                        comm_status = 0;
                        setup_state = 0;
                        update_state = 0xb;
                    }
                    14 => {
                        state = 2;
                        comm_status = 0;
                        setup_state = 0;
                        update_state = 5;
                    }
                    _ => {
                        state = 2;
                        comm_status = 0;
                        setup_state = 0;
                        update_state = 0xd;
                        buddy0 = BUDDY;
                        is_connected = 0x0000_0007_0000_0000u64;
                        game_comm = GAMECOMM;
                    }
                }
                if mode >= 10 && update_state == 0xd {
                    put64(
                        c,
                        CFG + CFG_IFACE_RES,
                        0x0000_0008_0000_0000u64 | (IFACE_BASE + 0x80) as u64,
                    );
                    put64(
                        c,
                        CFG + CFG_IFACE_RES + 8,
                        0x0000_0009_0000_0000u64 | IFACE_BASE as u64,
                    );
                    put64(
                        c,
                        CFG + CFG_ALLOC_RES,
                        0x0000_000a_0000_0000u64 | EVENT_BASE as u64,
                    );
                    put64(c, CFG + CFG_CTOR_RET, 0x0000_000b_0000_0000u64 | 0x1234);
                    put64(c, CFG + CFG_APP_STATE_RET, full_word(r));
                }
                put32(c, OBJ, state);
                put32(c, OBJ + NET_SETUP_CHANNEL, r.next_u32());
                put32(c, OBJ + NET_SETUP_PORT, r.next_u32());
                put32(c, OBJ + NET_SETUP_ARG4, has_challenger);
                put32(c, OBJ + NET_SETUP_TIMEOUT, timer);
                put32(c, SETUP + SETUP_STATE, setup_state);
                put32(c, GAME_GP.wrapping_add(GP_BUDDY_MAN), buddy0);
                put32(c, GAME_GP.wrapping_sub(GP_GAME_COMM), game_comm);
                put32(c, GAME_GP.wrapping_sub(GP_NET_DISCONNECT_STATE), 0);
                put64(c, CFG + CFG_COMM_CONNECTED, comm_connected);
                put64(c, CFG + CFG_COMM_STATUS, comm_status);
                put64(c, CFG + CFG_IS_CONNECTED, is_connected);
                put32(c, CFG + CFG_UPDATE_STATE, update_state);
                set_args(c, [self_full, 0, 0, 0, 0, 0, 0, 0]);
            },
        );
    }
}
