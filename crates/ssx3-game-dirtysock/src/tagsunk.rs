//! `tagsunk` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-1`): the tag-field escaped string pair, the lobby manager's
//! disconnect/reply/config helpers and the small buddy/voip constructors.
//!
//! `LobbyMan` state stays in guest RAM at its real address and layout (`0x300` bytes), reached
//! through the named field offsets below. The calls that stay are made by address. The tag-field
//! readers run natively.
//!
//! `TagFieldSetStringEscaped` builds the escaped string in Rust and lends it (`scratch::lend`) to
//! its single `TagFieldSetString` call, at the base of a frame of the old size (`0x140`) or as
//! much larger as a long text needs; the old `strcpy` call is folded out (dropped in the boundary
//! map). The requests lend their records to the send alone, at the old frames' bases.
//!
//! The three reply callbacks (`LobbyMan_OnEditAccountReply`, `LobbyMan_OnLostByEmailReply`,
//! `LobbyMan_OnLostByNameReply`) share one native reply builder; their old private list-head
//! stack word is kept as a Rust value.
//!
//! Floats: `LobbyMan_SendRequest` only copies its `f12` argument raw to `self+0xe0` (no arithmetic;
//! passed as `FpuF32` and stored with `sw`). Not reproduced on purpose: cycle charges, guest stack
//! frames and register saves, event back-edge
//! delivery timing (native code charges no cycles), and the unreachable placement-new `node + 8 ==
//! 0` skip branch (only taken for pointer `0xfffffff8`). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use crate::tags::{TagRecord, field_lend, write_text};
use crate::tags_2::escaped_text;
use crate::tags_3::{FieldString, string_value};
use crate::tagsunk_2::{call_wide, send_direct, send_request};
use crate::tagsunk_17::{NameLoops, assign_names, post_plain_event, reply_text};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CMEM_ALLOC: u32 = 0x0031_7d70;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;
const LOBBY_API_GET_RECORD: u32 = 0x003e_8a70;
const NET_GAME_UTIL_CREATE: u32 = 0x003e_6e08;
const NET_GAME_UTIL_DESTROY: u32 = 0x003e_6e70;
const NET_GAME_UTIL_ADVERT: u32 = 0x003e_7120;
const NET_GAME_UTIL_LOCATE: u32 = 0x003e_7218;
const LOBBY_API_CLOSE_LIST: u32 = 0x003e_8688;
const LOBBY_API_RESET: u32 = 0x003e_80c0;
const LOBBY_API_DESTROY: u32 = 0x003e_81c8;
const LOBBY_API_SEND_COMMAND: u32 = 0x003e_8b10;
const NET_GET_GAME_SETUP: u32 = 0x0025_91d0;
const NET_ABORT_GAME_SETUP: u32 = 0x0026_3ba8;
const LOBBY_MAN_RELEASE_SNAPSHOT_LISTS: u32 = 0x0025_a850;
const LOBBY_MAN_DESTROY_LISTS: u32 = 0x0025_a8b0;
const LOBBY_MAN_DESTROY_PEER_TABLE: u32 = 0x0025_a6f8;
const LOBBY_MAN_DESTROY_LOBBY_API: u32 = 0x0025_aa98;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const LOBBY_MAN_DTOR: u32 = 0x0025_9628;
const GAME_COMM_DESTROY: u32 = 0x0025_6c50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0xc8`: `LobbyMan_mLobbyMan`; `gp - 0x204`: `cGameComm_mGameComm`.
const GP_LOBBY_MAN: u32 = 0xc8;
const GP_GAME_COMM: u32 = 0x204;

// `LobbyMan` fields used here.
const L_STATE: u32 = 0x00;
const L_AUTHENTICATED: u32 = 0x08;
const L_LOGGED_IN: u32 = 0x0c;
const L_DISCONNECTED: u32 = 0x10;
const L_REQUEST_ID: u32 = 0x40;
const L_LOBBY_API: u32 = 0x54;
const L_HOST_LOOKUP: u32 = 0x58;
const L_ROOM_LIST: u32 = 0x5c;
const L_USER_LIST: u32 = 0x60;
const L_RANK_LIST: u32 = 0x64;
const L_TIMEOUT: u32 = 0xe0;
const L_EVENT_HEAD: u32 = 0xf0;
const L_CONFIG: u32 = 0xf4;
const L_RANK_SNAPSHOT: u32 = 0x1ec;
const L_RANK_SNAPSHOT_COUNT: u32 = 29;

/// `online_Event` / `online_ErrorEvent` vtables and the 12-byte text event tag.
const EVENT_VTABLE: u32 = 0x0048_12b0;
const ERROR_EVENT_VTABLE: u32 = 0x0048_1290;
const TEXT_EVENT_TAG: u32 = 0x102;

/// `HostentT::Free` slot (`+0xc`).
const HOSTENT_FREE: u32 = 0x0c;

/// Loop back-edge head of `LobbyMan_ReleaseSnapshotLists`.
const SNAPSHOT_LOOP_HEAD: u32 = 0x0025_a870;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- TagFieldSetStringEscaped. -----------------------------------------------------------------

/// `int TagFieldSetStringEscaped(char* buf, int size, const char* key, const char* value)`
/// (0x259288): store `value` with `TagFieldSetString`, or its escaped copy, lent at the old
/// frame's base. The original had room for 255 characters of the copy, this lends the room the
/// text needs.
pub fn tag_field_set_string_escaped(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    const FRAME: u32 = 0x140;
    let set = |c: &mut Cpu, value| call_wide(c, TAG_FIELD_SET_STRING, [a0, a1, a2, value]);
    match escaped_text(c, a3 as u32) {
        Some(text) => lend(c, field_lend(FRAME, 0, &text), |c, at| {
            write_text(c, at, &text);
            set(c, sx(at))
        }),
        None => set(c, a3),
    }
}

// --- Small leaf functions. ---------------------------------------------------------------------

/// `void BuddyMan_ClearLogin(BuddyMan* self)` (0x261058): clear the logged-in flag, message
/// and slot words; leaves `-1` in `v0` as the old body does.
pub fn buddy_man_clear_login(c: &mut Cpu, this: u32) -> R<u64> {
    c.sb(this.wrapping_add(0x64), 0);
    c.sw(this.wrapping_add(0x40), u64::MAX);
    c.sb(this, 0);
    c.sb(this.wrapping_add(0x44), 0);
    Ok(u64::MAX)
}

/// `cVoipMan* cVoipMan_ctor(cVoipMan* self)` (0x266d00): clear the two leading words and
/// return `self` (whole 64-bit register).
pub fn c_voip_man_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let lo = this as u32;
    c.sw(lo, 0);
    c.sw(lo.wrapping_add(4), 0);
    Ok(this)
}

/// `const char* LobbyMan_GetLanguage(void)` (0x259198): the language string pointer.
pub fn lobby_man_get_language(_c: &mut Cpu) -> R<u64> {
    Ok(sx(0x004a_2f18))
}

// --- LobbyMan_OnDisconnect. --------------------------------------------------------------------

/// `void LobbyMan_OnDisconnect(LobbyMan* self, LobbyApiMsgT* msg)` (0x2598c8): on a `'disc'`
/// message allocate and push a connection-msg event after the list head, set
/// `mDisconnected`, then poll `Net_GetGameSetup()` and abort it with 2 when its first word is
/// nonzero. Returns the old body's `v0`.
pub fn lobby_man_on_disconnect(c: &mut Cpu, this: u64, msg: u64) -> R<u64> {
    let this_lo = this as u32;
    if rd32(c, (msg as u32).wrapping_add(4)) != 0x6469_7363 {
        return Ok(0x6469_7363);
    }
    let first_full = call_full(c, CMEM_ALLOC, [8, 0x0048_0488, 0x2000_0000, 0, 0, 0, 0, 0])?;
    let head_full = c.lw(this_lo.wrapping_add(L_EVENT_HEAD));
    let first = first_full as u32;
    c.sw(first, 0x115);
    c.sw(first.wrapping_add(4), EVENT_VTABLE as u64);
    let second_full = call_full(
        c,
        CMEM_ALLOC,
        [0xc, 0x0048_04a8, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let second = second_full as u32;
    if second.wrapping_add(8) != 0 {
        c.sw(second.wrapping_add(8), first_full);
    }
    let head = head_full as u32;
    c.sw(second, head_full);
    let next1 = c.lw(head.wrapping_add(4));
    c.sw(second.wrapping_add(4), next1);
    let next2 = c.lw(head.wrapping_add(4));
    c.sw(next2 as u32, second_full);
    c.sw(head.wrapping_add(4), second_full);
    c.sw(this_lo.wrapping_add(L_DISCONNECTED), 1);

    let setup1 = call_full(
        c,
        NET_GET_GAME_SETUP,
        [head_full, 1, second_full, 0, 0, 0, 0, 0],
    )?;
    if c.lw(setup1 as u32) == 0 {
        return Ok(setup1);
    }
    let setup2 = call_full(c, NET_GET_GAME_SETUP, [0; 8])?;
    call_full(c, NET_ABORT_GAME_SETUP, [setup2, 2, 0, 0, 0, 0, 0, 0])
}

// --- LobbyMan_CreatePeerTable / DestroyPeerTable / LookupPeerAddr. -----------------------------

/// `void LobbyMan_CreatePeerTable(LobbyMan* self)` (0x25a650): build the `"pers"` config
/// object when logged in and the config is missing; returns the old body's `v0`.
pub fn lobby_man_create_peer_table(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let logged_in = c.lw(this_lo.wrapping_add(L_LOGGED_IN));
    if logged_in == 0 {
        return Ok(logged_in);
    }
    let config = c.lw(this_lo.wrapping_add(L_CONFIG));
    if config != 0 {
        return Ok(config);
    }
    let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
    let first = call_full(
        c,
        LOBBY_API_GET_RECORD,
        [api, 0x7065_7273, 0, 0, 0, 0, 0, 0],
    )?;
    if first == 0 {
        return Ok(first);
    }
    let api2 = c.lw(this_lo.wrapping_add(L_LOBBY_API));
    let second = call_full(
        c,
        LOBBY_API_GET_RECORD,
        [api2, 0x7065_7273, 0, 0, 0, 0, 0, 0],
    )?;
    if c.lb(second as u32) == 0 {
        return Ok(second);
    }
    let util = call_full(c, NET_GAME_UTIL_CREATE, [0; 8])?;
    c.sw(this_lo.wrapping_add(L_CONFIG), util);
    if util == 0 {
        return Ok(util);
    }
    let api3 = c.lw(this_lo.wrapping_add(L_LOBBY_API));
    let advert = call_full(
        c,
        LOBBY_API_GET_RECORD,
        [api3, 0x7065_7273, 0, 0, 0, 0, 0, 0],
    )?;
    let util2 = c.lw(this_lo.wrapping_add(L_CONFIG));
    call_full(
        c,
        NET_GAME_UTIL_ADVERT,
        [util2, 0x0048_13a0, advert, 0, 0, 0, 0, 0],
    )
}

/// `void LobbyMan_DestroyPeerTable(LobbyMan* self)` (0x25a6f8): destroy the `"pers"` config
/// object and clear its field. Void in the old body: an absent config leaves `v0` untouched,
/// and the destroy path leaves the callee's whole `v0`.
pub fn lobby_man_destroy_peer_table(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let config = c.lw(this_lo.wrapping_add(L_CONFIG));
    if config == 0 {
        return Ok(());
    }
    let _ = call_full(c, NET_GAME_UTIL_DESTROY, [config, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this_lo.wrapping_add(L_CONFIG), 0);
    Ok(())
}

/// `void* LobbyMan_LookupPeerAddr(LobbyMan* self, int a1, void* a2)` (0x25a730): query the
/// config object for the peer address (passing `a1` whole in `a2`); fall back to `a2` when
/// there is no config or the query returns zero. Returns the whole 64-bit result.
pub fn lobby_man_lookup_peer_addr(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    let table = c.lw((this as u32).wrapping_add(L_CONFIG));
    let mut result = a2;
    if table != 0 {
        let ret = call_full(
            c,
            NET_GAME_UTIL_LOCATE,
            [table, 0x0048_13a0, a1, 0, 0, 0, 0, 0],
        )?;
        if ret != 0 {
            result = ret;
        }
    }
    Ok(result)
}

// --- LobbyMan_ReleaseSnapshotLists / DestroyLists / DestroyLobbyApi. --------------------------

/// `void LobbyMan_ReleaseSnapshotLists(LobbyMan* self)` (0x25a850): release each of the 29
/// rank-list snapshots (`LobbyApi_closeList(api, 4, entry)`) and clear its slot; returns the
/// old body's last `v0`.
pub fn lobby_man_release_snapshot_lists(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let base = this_lo.wrapping_add(L_RANK_SNAPSHOT);
    let mut v0: u64 = 0;
    for i in 0..L_RANK_SNAPSHOT_COUNT {
        let slot = base.wrapping_add(i.wrapping_mul(4));
        let entry = c.lw(slot);
        if entry != 0 {
            let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
            v0 = call_full(c, LOBBY_API_CLOSE_LIST, [api, 4, entry, 0, 0, 0, 0, 0])?;
            c.sw(slot, 0);
        } else {
            v0 = entry;
        }
        let countdown = 0x1c_u32.wrapping_sub(i.wrapping_add(1));
        let more = (countdown as i32) >= 0;
        if more && event_due(c) {
            deliver_event_here(c, SNAPSHOT_LOOP_HEAD);
        }
        if !more {
            break;
        }
    }
    Ok(v0)
}

/// `void LobbyMan_DestroyLists(LobbyMan* self)` (0x25a8b0): close room/user/rank lists,
/// release the snapshots, then free the host lookup through its `+0xc` slot and clear it;
/// returns the old body's `v0`.
pub fn lobby_man_destroy_lists(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let mut list = c.lw(this_lo.wrapping_add(L_ROOM_LIST));
    if list != 0 {
        let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
        let _ = call_full(c, LOBBY_API_CLOSE_LIST, [api, 0, list, 0, 0, 0, 0, 0])?;
        c.sw(this_lo.wrapping_add(L_ROOM_LIST), 0);
    }
    list = c.lw(this_lo.wrapping_add(L_USER_LIST));
    if list != 0 {
        let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
        let _ = call_full(c, LOBBY_API_CLOSE_LIST, [api, 1, list, 0, 0, 0, 0, 0])?;
        c.sw(this_lo.wrapping_add(L_USER_LIST), 0);
    }
    list = c.lw(this_lo.wrapping_add(L_RANK_LIST));
    if list != 0 {
        let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
        let _ = call_full(c, LOBBY_API_CLOSE_LIST, [api, 2, list, 0, 0, 0, 0, 0])?;
        c.sw(this_lo.wrapping_add(L_RANK_LIST), 0);
    }
    let mut v0 = call_full(
        c,
        LOBBY_MAN_RELEASE_SNAPSHOT_LISTS,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let lookup = c.lw(this_lo.wrapping_add(L_HOST_LOOKUP));
    if lookup != 0 {
        let target = c.lw((lookup as u32).wrapping_add(HOSTENT_FREE)) as u32;
        v0 = call_full(c, target, [lookup, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this_lo.wrapping_add(L_HOST_LOOKUP), 0);
    }
    Ok(v0)
}

/// `void LobbyMan_DestroyLobbyApi(LobbyMan* self)` (0x25aa98): close lists, then disconnect
/// and destroy the lobby API if present and clear its field; returns the old body's `v0`.
pub fn lobby_man_destroy_lobby_api(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let mut v0 = call_full(c, LOBBY_MAN_DESTROY_LISTS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
    if api != 0 {
        let _ = call_full(c, LOBBY_API_RESET, [api, 0, 0, 0, 0, 0, 0, 0])?;
        let api2 = c.lw(this_lo.wrapping_add(L_LOBBY_API));
        v0 = call_full(c, LOBBY_API_DESTROY, [api2, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this_lo.wrapping_add(L_LOBBY_API), 0);
    }
    Ok(v0)
}

// --- LobbyMan_SendRequest / Destroy / Disconnect. -----------------------------------------------

/// `void LobbyMan_SendRequest(LobbyMan* self, int state, int tag, void* cb, int user, float
/// timeout)` (0x25b608): record the state and raw timeout, send the command with the user
/// lane in `t0` and `self` in `a3`, and store the request id; returns the callee's `v0`.
pub fn lobby_man_send_request(
    c: &mut Cpu,
    this: u64,
    state: u64,
    tag: u64,
    cb: u64,
    user: u64,
    timeout: FpuF32,
) -> R<u64> {
    let this_lo = this as u32;
    c.sw(this_lo.wrapping_add(L_STATE), state);
    let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
    c.sw(this_lo.wrapping_add(L_TIMEOUT), timeout.0 as u64);
    let ret = call_full(
        c,
        LOBBY_API_SEND_COMMAND,
        [api, tag, cb, user, this, 0, 0, 0],
    )?;
    c.sw(this_lo.wrapping_add(L_REQUEST_ID), ret);
    Ok(ret)
}

/// `void LobbyMan_destroyInstance(void)` (0x25b688): disconnect and delete the lobby
/// singleton if present, then destroy the in-race comm singleton if present; returns the
/// old body's `v0`.
pub fn lobby_man_destroy(c: &mut Cpu) -> R<u64> {
    let lobby = c.lw(gp_minus(c, GP_LOBBY_MAN));
    if lobby != 0 {
        let _ = call_full(c, LOBBY_MAN_DISCONNECT, [lobby, 0, 0, 0, 0, 0, 0, 0])?;
        let alive = c.lw(gp_minus(c, GP_LOBBY_MAN));
        if alive == 0 {
            c.sw(gp_minus(c, GP_LOBBY_MAN), 0);
        } else {
            let _ = call_full(c, LOBBY_MAN_DTOR, [alive, 3, 0, 0, 0, 0, 0, 0])?;
            c.sw(gp_minus(c, GP_LOBBY_MAN), 0);
        }
    }
    let comm = c.lw(gp_minus(c, GP_GAME_COMM));
    if comm == 0 {
        return Ok(comm);
    }
    call_full(c, GAME_COMM_DESTROY, [0; 8])
}

/// `void LobbyMan_Disconnect(LobbyMan* self)` (0x25b800): destroy the config, destroy the
/// lobby API if present, and clear state/logged-in/auth flags (and the state word);
/// returns the old body's `v0`.
pub fn lobby_man_disconnect(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let _ = call_full(c, LOBBY_MAN_DESTROY_PEER_TABLE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let api = c.lw(this_lo.wrapping_add(L_LOBBY_API));
    let mut v0 = api;
    if api != 0 {
        v0 = call_full(c, LOBBY_MAN_DESTROY_LOBBY_API, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(this_lo, 0);
    c.sw(this_lo.wrapping_add(L_AUTHENTICATED), 0);
    c.sw(this_lo.wrapping_add(L_LOGGED_IN), 0);
    Ok(v0)
}

// --- Reply callbacks. --------------------------------------------------------------------------

/// Shared body of the three account-reply callbacks (0x25c0c0 / 0x25c2d8 / 0x25c4f0): set
/// `mState = 1`, allocate the event node (8 bytes for a short event with the callback tag,
/// or 12 bytes `0x102`/`ERROR_EVENT_VTABLE` with the reply text at `+8`), allocate and link
/// its 12-byte list node ahead of the event head, and return the old head pointer.
fn reply_with_tag(c: &mut Cpu, this: u64, reply: u64, tag: u32) -> R<u64> {
    let this_lo = this as u32;
    let reply_lo = reply as u32;
    c.sw(this_lo.wrapping_add(L_STATE), 1);
    let has_text = c.lw(reply_lo.wrapping_add(8)) != 0;
    let (node_full, head_full) = if has_text {
        let node = call_full(
            c,
            CMEM_ALLOC,
            [0xc, 0x0048_0488, 0x2000_0000, 0, 0, 0, 0, 0],
        )?;
        let text = c.lw(reply_lo.wrapping_add(8));
        let head = c.lw(this_lo.wrapping_add(L_EVENT_HEAD));
        let node_lo = node as u32;
        c.sw(node_lo.wrapping_add(8), text);
        c.sw(node_lo, TEXT_EVENT_TAG as u64);
        c.sw(node_lo.wrapping_add(4), ERROR_EVENT_VTABLE as u64);
        (node, head)
    } else {
        let node = call_full(c, CMEM_ALLOC, [8, 0x0048_0488, 0x2000_0000, 0, 0, 0, 0, 0])?;
        let head = c.lw(this_lo.wrapping_add(L_EVENT_HEAD));
        let node_lo = node as u32;
        c.sw(node_lo, tag as u64);
        c.sw(node_lo.wrapping_add(4), EVENT_VTABLE as u64);
        (node, head)
    };
    let list_full = call_full(
        c,
        CMEM_ALLOC,
        [0xc, 0x0048_04a8, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let list = list_full as u32;
    let probe = list.wrapping_add(8);
    if probe != 0 {
        c.sw(probe, node_full);
    }
    c.sw(list, head_full);
    let prev1 = c.lw((head_full as u32).wrapping_add(4));
    c.sw(list.wrapping_add(4), prev1);
    let prev2 = c.lw((head_full as u32).wrapping_add(4));
    c.sw(prev2 as u32, list_full);
    c.sw((head_full as u32).wrapping_add(4), list_full);
    Ok(head_full)
}

/// `void LobbyMan_OnEditAccountReply(LobbyMan* self, LobbyApiMsgT* reply)` (0x25c0c0).
pub fn lobby_man_on_edit_account_reply(c: &mut Cpu, this: u64, reply: u64) -> R<u64> {
    reply_with_tag(c, this, reply, 0xce)
}

/// `void LobbyMan_OnLostByEmailReply(LobbyMan* self, LobbyApiMsgT* reply)` (0x25c2d8).
pub fn lobby_man_on_lost_by_email_reply(c: &mut Cpu, this: u64, reply: u64) -> R<u64> {
    reply_with_tag(c, this, reply, 0xcf)
}

/// `void LobbyMan_OnLostByNameReply(LobbyMan* self, LobbyApiMsgT* reply)` (0x25c4f0).
pub fn lobby_man_on_lost_by_name_reply(c: &mut Cpu, this: u64, reply: u64) -> R<u64> {
    reply_with_tag(c, this, reply, 0xd2)
}

// --- Chat and account requests. ----------------------------------------------------------------

/// `int LobbyMan_SendChat(LobbyMan* self, const char* text)` (0x25aae0).
/// Say `text` in the current room, while the lobby is up.
pub fn lobby_man_send_chat(c: &mut Cpu, this: u64, text: u64) -> R<u64> {
    const FRAME: u32 = 0x220;
    const KEY_TEXT: u64 = 0x004a_3010;
    if c.lw((this as u32).wrapping_add(L_STATE)) == 0 {
        return Ok(0);
    }
    let mut record = TagRecord::new(0x200);
    c.g[V0][0] = record.set_string_escaped(c, KEY_TEXT, text)?;
    let command = u32::from_be_bytes(*b"mesg");
    // Only the send sees the record, lent at the old frame's base.
    lend(c, FRAME, |c, sp| {
        send_direct(c, this, sp, &record, command, 0, 0)
    })
}

/// `void* LobbyMan_EditAccount(LobbyMan* self, const void* info)` (0x25bf18).
/// Name the account and send only the parts that `info` marks as changed.
pub fn lobby_man_edit_account(c: &mut Cpu, this: u64, info: u32) -> R<u64> {
    const FRAME: u32 = 0x270;
    const STATE_EDIT_ACCOUNT: u32 = 5;
    const EDIT_ACCOUNT_CALLBACK: u32 = 0x0026_8bf8;
    const EVENT_EDITING_ACCOUNT: u32 = 0xcd;
    // The signed-in account in `LobbyMan`.
    const USER_NAME: u32 = 0x48;
    const PASSWORD: u32 = 0x4c;
    // `info`: the new values, then a flag for each group.
    const NEW_PASSWORD: u32 = 0x4;
    const NEW_MAIL: u32 = 0xc;
    const SPAM0: u32 = 0x38;
    const SPAM1: u32 = 0x3c;
    const PASSWORD_CHANGED: u32 = 0x44;
    const SPAM_CHANGED: u32 = 0x48;
    const MAIL_CHANGED: u32 = 0x4c;
    const SPAM_FORMAT: u32 = 0x004a_3030;
    const KEY_NAME: u64 = 0x004a_2f58;
    const KEY_PASS: u64 = 0x004a_3040;
    const KEY_CHNG: u64 = 0x004a_30a0;
    const KEY_SPAM: u64 = 0x004a_3048;
    const KEY_MAIL: u64 = 0x004a_3050;
    let lobby = this as u32;
    let field = |c: &mut Cpu, offset| c.lw(info.wrapping_add(offset));
    let mut record = TagRecord::new(0x200);
    let name = c.lw(lobby.wrapping_add(USER_NAME));
    record.set_string(c, KEY_NAME, name)?;
    if field(c, PASSWORD_CHANGED) != 0 {
        let password = c.lw(lobby.wrapping_add(PASSWORD));
        record.set_string(c, KEY_PASS, password)?;
        let new_password = field(c, NEW_PASSWORD);
        record.set_string(c, KEY_CHNG, new_password)?;
    }
    if field(c, SPAM_CHANGED) != 0 {
        let yn = |flag: u64| Arg::Int(u64::from(if flag != 0 { b'Y' } else { b'N' }));
        let prefs = [yn(field(c, SPAM0)), yn(field(c, SPAM1))];
        let spam = sprintf_guest_format(c, SPAM_FORMAT, &prefs);
        record.set_bytes(c, KEY_SPAM, &spam)?;
    }
    // The mail flag is the last value in v0 before the send, unless its field is set.
    c.g[V0][0] = if field(c, MAIL_CHANGED) != 0 {
        let mail = field(c, NEW_MAIL);
        record.set_string(c, KEY_MAIL, mail)?
    } else {
        0
    };
    // Only the send sees the record, lent at the old frame's base.
    lend(c, FRAME, |c, sp| {
        send_request(
            c,
            this,
            sp,
            &record,
            STATE_EDIT_ACCOUNT,
            u32::from_be_bytes(*b"edit"),
            EDIT_ACCOUNT_CALLBACK,
        )
    })?;
    post_plain_event(c, lobby, EVENT_EDITING_ACCOUNT)
}

// --- TagFieldGetStringUnescaped (0x259310) and LobbyMan_ParseNameSuggestions (0x25bc48). -------

/// `char* TagFieldGetStringUnescaped(const char* data, char* buf, int size, const char* dflt)`
/// (0x259310): copy a text value to `buf` without the backquote that `TagFieldSetStringEscaped`
/// may have put before it.
///
/// The original put the NUL of a text of `size` characters one byte past `buf`, and copied its own
/// unwritten stack when `data` and `dflt` are both null. This cuts the first at `size - 1`
/// characters and answers -1 with an empty text for the second.
pub fn tag_field_get_string_unescaped(
    c: &mut Cpu,
    data: u32,
    buf: u64,
    size: u32,
    dflt: u32,
) -> u64 {
    const NO_TEXT: u64 = u64::MAX;
    // One more, for the backquote.
    let limit = sx(size.wrapping_add(1)) as i64;
    if limit <= 0 {
        return NO_TEXT;
    }
    let value = string_value(c, data, limit, dflt);
    if size != 0 {
        write_text(c, buf as u32, unescaped(&value, size));
    }
    if value.result == NO_TEXT {
        NO_TEXT
    } else {
        buf
    }
}

/// The text of `value`, read with a limit of `size + 1`, as it fits in `size` bytes.
fn unescaped(value: &FieldString, size: u32) -> &[u8] {
    let text = value.text();
    let text = text.strip_prefix(b"`").unwrap_or(text);
    &text[..text.len().min(size as usize - 1)]
}

/// [`tag_field_get_string_unescaped`] as a value, with a default.
pub(crate) fn unescaped_string(c: &mut Cpu, data: u32, size: u32, dflt: u32) -> Vec<u8> {
    let value = string_value(c, data, i64::from(size) + 1, dflt);
    unescaped(&value, size).to_vec()
}

/// `void LobbyMan_ParseNameSuggestions(LobbyMan* self, sMessage* msg)` (0x25bc48): keep the names
/// the server offers in place of a taken one.
pub fn lobby_man_parse_name_suggestions(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    const FRAME: u32 = 0x140;
    const KEY_OPTS: u32 = 0x004a_3090;
    const SUGGESTIONS: u32 = 0x274;
    const NUM_SUGGESTIONS: u32 = 0x284;
    let names = reply_text(c, msg, KEY_OPTS);
    c.g[V0][0] = names.result;
    let count = this.wrapping_add(NUM_SUGGESTIONS);
    let slots = this.wrapping_add(SUGGESTIONS);
    let loops = NameLoops {
        next_name: 0x0025_bca0,
        next_byte: 0x0025_bcb8,
    };
    // Each name is copied for its string's assignment into memory lent at the old frame's base.
    lend(c, FRAME, |c, sp| {
        assign_names(c, loops, count, slots, sp, names.text())
    })?;
    Ok(c.g[V0][0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tag_field_set_string_escaped(c: &mut Cpu) {
    adapt(c, e_tag_field_set_string_escaped)
}

fn e_tag_field_set_string_escaped(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tag_field_set_string_escaped(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_clear_login(c: &mut Cpu) {
    adapt(c, e_buddy_man_clear_login)
}

fn e_buddy_man_clear_login(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_clear_login(c, a.w(0))?))
}

fn a_c_voip_man_ctor(c: &mut Cpu) {
    adapt(c, e_c_voip_man_ctor)
}

fn e_c_voip_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_voip_man_ctor(c, a.d(0))?))
}

fn a_lobby_man_get_language(c: &mut Cpu) {
    adapt(c, e_lobby_man_get_language)
}

fn e_lobby_man_get_language(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(lobby_man_get_language(c)?))
}

fn a_lobby_man_on_disconnect(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_disconnect)
}

fn e_lobby_man_on_disconnect(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_disconnect(c, a.d(0), a.d(1))?))
}

fn a_lobby_man_create_peer_table(c: &mut Cpu) {
    adapt(c, e_lobby_man_create_peer_table)
}

fn e_lobby_man_create_peer_table(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_create_peer_table(c, a.d(0))?))
}

fn a_lobby_man_destroy_peer_table(c: &mut Cpu) {
    adapt(c, e_lobby_man_destroy_peer_table)
}

fn e_lobby_man_destroy_peer_table(c: &mut Cpu, a: &Args) -> Done {
    lobby_man_destroy_peer_table(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_lobby_man_lookup_peer_addr(c: &mut Cpu) {
    adapt(c, e_lobby_man_lookup_peer_addr)
}

fn e_lobby_man_lookup_peer_addr(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_lookup_peer_addr(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_lobby_man_release_snapshot_lists(c: &mut Cpu) {
    adapt(c, e_lobby_man_release_snapshot_lists)
}

fn e_lobby_man_release_snapshot_lists(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_release_snapshot_lists(c, a.d(0))?))
}

fn a_lobby_man_destroy_lists(c: &mut Cpu) {
    adapt(c, e_lobby_man_destroy_lists)
}

fn e_lobby_man_destroy_lists(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_destroy_lists(c, a.d(0))?))
}

fn a_lobby_man_destroy_lobby_api(c: &mut Cpu) {
    adapt(c, e_lobby_man_destroy_lobby_api)
}

fn e_lobby_man_destroy_lobby_api(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_destroy_lobby_api(c, a.d(0))?))
}

fn a_lobby_man_send_request(c: &mut Cpu) {
    adapt(c, e_lobby_man_send_request)
}

fn e_lobby_man_send_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_send_request(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
        a.f(0),
    )?))
}

fn a_lobby_man_destroy(c: &mut Cpu) {
    adapt(c, e_lobby_man_destroy)
}

fn e_lobby_man_destroy(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(lobby_man_destroy(c)?))
}

fn a_lobby_man_disconnect(c: &mut Cpu) {
    adapt(c, e_lobby_man_disconnect)
}

fn e_lobby_man_disconnect(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_disconnect(c, a.d(0))?))
}

fn a_lobby_man_on_edit_account_reply(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_edit_account_reply)
}

fn e_lobby_man_on_edit_account_reply(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_edit_account_reply(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_lobby_man_on_lost_by_email_reply(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_lost_by_email_reply)
}

fn e_lobby_man_on_lost_by_email_reply(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_lost_by_email_reply(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_lobby_man_on_lost_by_name_reply(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_lost_by_name_reply)
}

fn e_lobby_man_on_lost_by_name_reply(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_lost_by_name_reply(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_lobby_man_send_chat(c: &mut Cpu) {
    adapt(c, e_lobby_man_send_chat)
}

fn e_lobby_man_send_chat(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_send_chat(c, a.d(0), a.d(1))?))
}

fn a_lobby_man_edit_account(c: &mut Cpu) {
    adapt(c, e_lobby_man_edit_account)
}

fn e_lobby_man_edit_account(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_edit_account(c, a.d(0), a.w(1))?))
}

fn a_tag_field_get_string_unescaped(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (data, buf, size, dflt) = (arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3));
    let v = tag_field_get_string_unescaped(c, data, buf, size, dflt);
    done_u64(c, ra, Ok(v));
}

fn a_lobby_man_parse_name_suggestions(c: &mut Cpu) {
    adapt(c, e_lobby_man_parse_name_suggestions)
}

fn e_lobby_man_parse_name_suggestions(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_parse_name_suggestions(
        c,
        a.w(0),
        a.w(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// LobbyMan_GetLanguage called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_man_get_language(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00259198;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_man_get_language)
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
        let r = lobby_man_get_language(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LobbyMan_ParseNameSuggestions called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_man_parse_name_suggestions(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0025bc48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_man_parse_name_suggestions)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = lobby_man_parse_name_suggestions(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LobbyMan_Disconnect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_man_disconnect(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0025b800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_man_disconnect)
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
        let r = lobby_man_disconnect(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_9310,
        a_tag_field_get_string_unescaped,
        "TagFieldGetStringUnescaped",
    ),
    (
        0x0025_bc48,
        a_lobby_man_parse_name_suggestions,
        "LobbyMan_ParseNameSuggestions",
    ),
    (
        0x0025_9288,
        a_tag_field_set_string_escaped,
        "TagFieldSetStringEscaped",
    ),
    (0x0026_1058, a_buddy_man_clear_login, "BuddyMan_ClearLogin"),
    (0x0026_6d00, a_c_voip_man_ctor, "cVoipMan_ctor"),
    (
        0x0025_9198,
        a_lobby_man_get_language,
        "LobbyMan_GetLanguage",
    ),
    (
        0x0025_98c8,
        a_lobby_man_on_disconnect,
        "LobbyMan_OnDisconnect",
    ),
    (
        0x0025_a650,
        a_lobby_man_create_peer_table,
        "LobbyMan_CreatePeerTable",
    ),
    (
        0x0025_a6f8,
        a_lobby_man_destroy_peer_table,
        "LobbyMan_DestroyPeerTable",
    ),
    (
        0x0025_a730,
        a_lobby_man_lookup_peer_addr,
        "LobbyMan_LookupPeerAddr",
    ),
    (
        0x0025_a850,
        a_lobby_man_release_snapshot_lists,
        "LobbyMan_ReleaseSnapshotLists",
    ),
    (
        0x0025_a8b0,
        a_lobby_man_destroy_lists,
        "LobbyMan_DestroyLists",
    ),
    (
        0x0025_aa98,
        a_lobby_man_destroy_lobby_api,
        "LobbyMan_DestroyLobbyApi",
    ),
    (
        0x0025_b608,
        a_lobby_man_send_request,
        "LobbyMan_SendRequest",
    ),
    (0x0025_b688, a_lobby_man_destroy, "LobbyMan_Destroy"),
    (0x0025_b800, a_lobby_man_disconnect, "LobbyMan_Disconnect"),
    (
        0x0025_c0c0,
        a_lobby_man_on_edit_account_reply,
        "LobbyMan_OnEditAccountReply",
    ),
    (
        0x0025_c2d8,
        a_lobby_man_on_lost_by_email_reply,
        "LobbyMan_OnLostByEmailReply",
    ),
    (
        0x0025_c4f0,
        a_lobby_man_on_lost_by_name_reply,
        "LobbyMan_OnLostByNameReply",
    ),
    (0x0025_aae0, a_lobby_man_send_chat, "LobbyMan_SendChat"),
    (
        0x0025_bf18,
        a_lobby_man_edit_account,
        "LobbyMan_EditAccount",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk`).
    const GATE: u32 = DATA + 0x2960;
    const MAGIC: u32 = 0x5e21_0027;

    const LIBC_STRCPY: u32 = 0x0041_66f4;

    // Journal and fixture words: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10400;
    const J_T0: u32 = JOURNAL;
    const J_STR: u32 = JOURNAL + 0x40;

    const CFG_ALLOC_CNT: u32 = 0x00;
    const CFG_ALLOC_RES: u32 = 0x08; // 8 x u64
    const CFG_8A70_CNT: u32 = 0x50;
    const CFG_8A70_RES: u32 = 0x58; // 4 x u64
    const CFG_UTIL_RET: u32 = 0x80;
    const CFG_ADVERT_RET: u32 = 0x88;
    const CFG_DESTROY_RET: u32 = 0x90;
    const CFG_LOCATE_RET: u32 = 0x98;
    const CFG_CLOSE_RET: u32 = 0xa0;
    const CFG_SETUP_RET: u32 = 0xa8;
    const CFG_ABORT_RET: u32 = 0xb0;
    const CFG_RESET_RET: u32 = 0xb8;
    const CFG_LDEST_ROY_RET: u32 = 0xc0;
    const CFG_SEND_RET: u32 = 0xc8;
    const CFG_RELEASE_RET: u32 = 0xd0;
    const CFG_LISTDEST_RET: u32 = 0xd8;
    const CFG_PEERDEST_RET: u32 = 0xe0;
    const CFG_LOBAPI_RET: u32 = 0xe8;
    const CFG_SENDREQ_RET: u32 = 0xf0;
    const CFG_DISCONNECT_RET: u32 = 0xf8;
    const CFG_DTOR_RET: u32 = 0x100;
    const CFG_COMMDEST_RET: u32 = 0x108;
    const CFG_TAGSET_RET: u32 = 0x110;
    const CFG_DISCONNECT_CLEARS: u32 = 0x118;

    const OBJ: u32 = DATA + 0x20000;
    const HEAD: u32 = DATA + 0x21000;
    const TAIL: u32 = DATA + 0x21100;
    const NODE_A: u32 = DATA + 0x22000;
    const NODE_B: u32 = DATA + 0x23000;
    const STR_A: u32 = DATA + 0x24000;
    const STR_B: u32 = DATA + 0x24200;
    const STR_C: u32 = DATA + 0x24400;
    const SETUP: u32 = DATA + 0x25000;
    const MSG: u32 = DATA + 0x25100;
    const LOOKUP: u32 = DATA + 0x26000;
    const API: u32 = DATA + 0x20200;
    const LIST: u32 = DATA + 0x27000;
    const VIRT_TARGET: u32 = DATA + 0x35000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_str(c: &mut Cpu, a: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(bytes.len() as u32), 0);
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

    fn set_v0(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(0x120 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x100 / 4) {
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
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_cmem_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(CFG + CFG_ALLOC_CNT);
            c.bus.write32(CFG + CFG_ALLOC_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG + CFG_ALLOC_RES + 8 * (n % 8));
            set_v0(c, v)
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let mut dst = c.g[A0][0] as u32;
            let mut src = c.g[A1][0] as u32;
            for _ in 0..0x100 {
                let b = c.lbu(src);
                c.sb(dst, b);
                if b == 0 {
                    break;
                }
                dst = dst.wrapping_add(1);
                src = src.wrapping_add(1);
            }
            c.g[V0][0] = c.g[A0][0];
            c.pc = c.g[RA][0] as u32
        };
        fake_tag_field_set_string s14 OVERRIDE_003EC180 f_003ec180__generated |c| {
            let mut src = c.g[A3][0] as u32;
            for i in 0..0x40u32 {
                let b = c.lbu(src);
                c.bus.write8(J_STR.wrapping_add(i), b as u8);
                if b == 0 {
                    break;
                }
                src = src.wrapping_add(1);
            }
            let v = c.bus.read64(CFG + CFG_TAGSET_RET);
            set_v0(c, v)
        };
        fake_lobby_api_get_record s14 OVERRIDE_003E8A70 f_003e8a70__generated |c| {
            let n = c.bus.read32(CFG + CFG_8A70_CNT);
            c.bus.write32(CFG + CFG_8A70_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG + CFG_8A70_RES + 8 * (n % 4));
            set_v0(c, v)
        };
        fake_net_game_util_create s14 OVERRIDE_003E6E08 f_003e6e08__generated |c| {
            let v = c.bus.read64(CFG + CFG_UTIL_RET);
            set_v0(c, v)
        };
        fake_net_game_util_destroy s14 OVERRIDE_003E6E70 f_003e6e70__generated |c| {
            let v = c.bus.read64(CFG + CFG_DESTROY_RET);
            set_v0(c, v)
        };
        fake_net_game_util_advert s14 OVERRIDE_003E7120 f_003e7120__generated |c| {
            let v = c.bus.read64(CFG + CFG_ADVERT_RET);
            set_v0(c, v)
        };
        fake_net_game_util_locate s14 OVERRIDE_003E7218 f_003e7218__generated |c| {
            let v = c.bus.read64(CFG + CFG_LOCATE_RET);
            set_v0(c, v)
        };
        fake_lobby_api_close_list s14 OVERRIDE_003E8688 f_003e8688__generated |c| {
            let v = c.bus.read64(CFG + CFG_CLOSE_RET);
            set_v0(c, v)
        };
        fake_lobby_api_reset s14 OVERRIDE_003E80C0 f_003e80c0__generated |c| {
            let v = c.bus.read64(CFG + CFG_RESET_RET);
            set_v0(c, v)
        };
        fake_lobby_api_destroy s14 OVERRIDE_003E81C8 f_003e81c8__generated |c| {
            let v = c.bus.read64(CFG + CFG_LDEST_ROY_RET);
            set_v0(c, v)
        };
        fake_lobby_api_send_command s14 OVERRIDE_003E8B10 f_003e8b10__generated |c| {
            c.bus.write64(J_T0, c.g[T0][0]);
            let v = c.bus.read64(CFG + CFG_SEND_RET);
            set_v0(c, v)
        };
        fake_net_get_game_setup s06 OVERRIDE_002591D0 f_002591d0__generated |c| {
            let v = c.bus.read64(CFG + CFG_SETUP_RET);
            set_v0(c, v)
        };
        fake_net_abort_game_setup s07 OVERRIDE_00263BA8 f_00263ba8__generated |c| {
            let v = c.bus.read64(CFG + CFG_ABORT_RET);
            set_v0(c, v)
        };
        fake_lobby_man_release_snapshot_lists s06 OVERRIDE_0025A850 f_0025a850__generated |c| {
            let v = c.bus.read64(CFG + CFG_RELEASE_RET);
            set_v0(c, v)
        };
        fake_lobby_man_destroy_lists s06 OVERRIDE_0025A8B0 f_0025a8b0__generated |c| {
            let v = c.bus.read64(CFG + CFG_LISTDEST_RET);
            set_v0(c, v)
        };
        fake_lobby_man_destroy_peer_table s06 OVERRIDE_0025A6F8 f_0025a6f8__generated |c| {
            let v = c.bus.read64(CFG + CFG_PEERDEST_RET);
            set_v0(c, v)
        };
        fake_lobby_man_destroy_lobby_api s06 OVERRIDE_0025AA98 f_0025aa98__generated |c| {
            let v = c.bus.read64(CFG + CFG_LOBAPI_RET);
            set_v0(c, v)
        };
        fake_lobby_man_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated |c| {
            let v = c.bus.read64(CFG + CFG_DISCONNECT_RET);
            set_v0(c, v);
            if c.bus.read32(CFG + CFG_DISCONNECT_CLEARS) != 0 {
                c.bus.write32(GAME_GP.wrapping_sub(GP_LOBBY_MAN), 0);
            }
        };
        fake_lobby_man_dtor s06 OVERRIDE_00259628 f_00259628__generated |c| {
            let v = c.bus.read64(CFG + CFG_DTOR_RET);
            set_v0(c, v)
        };
        fake_game_comm_destroy s06 OVERRIDE_00256C50 f_00256c50__generated |c| {
            let v = c.bus.read64(CFG + CFG_COMMDEST_RET);
            set_v0(c, v)
        };
        fake_lobby_man_send_request s06 OVERRIDE_0025B608 f_0025b608__generated |c| {
            let v = c.bus.read64(CFG + CFG_SENDREQ_RET);
            set_v0(c, v)
        };
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn run_case(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = prepare(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TagFieldSetStringEscaped. ------------------------------------------------------------
    // Branches: value does not start with `'` (straight call, original value lane including
    // high bits), value starts with `'` and gets the backquote prefix plus the copied string
    // (checked by the TagFieldSetString fake's buffer journal). The old strcpy call is
    // folded into the typed copy and dropped by the map.

    fn drop_strcpy(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == LIBC_STRCPY {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    pair!(new_tag_escaped, a_tag_field_set_string_escaped);

    #[test]
    fn tag_field_set_string_escaped_boundary() {
        fakes::boundary_mapped(
            new_tag_escaped,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_9288);
                let quoted = seed % 2 == 0;
                let tail: &[u8] = match (seed / 2) % 4 {
                    0 => b"",
                    1 => b"abc",
                    2 => b"x y",
                    _ => b"longername",
                };
                let mut bytes = Vec::new();
                if quoted {
                    bytes.push(b'\'');
                }
                bytes.extend_from_slice(tail);
                put_str(c, STR_A, &bytes);
                let hi = |bit: u32| {
                    if (seed / (2 * bit.max(1))) % 3 == 0 {
                        0xdead_beef_0000_0000u64
                    } else {
                        0
                    }
                };
                let a3 = hi(1) | STR_A as u64;
                c.g[A0][0] = hi(2) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = a3;
                put64(c, CFG + CFG_TAGSET_RET, pick_full(&mut r, seed));
                arm(c);
            },
            drop_strcpy,
            &[],
        );
    }

    // --- BuddyMan_ClearLogin. -----------------------------------------------------------------
    // Leaf: writes the four cleared bytes/word at the object offsets, leaves -1 in v0, high
    // argument bits ignored in the address.

    pair!(new_clear_login, a_buddy_man_clear_login);

    #[test]
    fn buddy_man_clear_login_boundary() {
        run_leaf(new_clear_login, 0x0026_1058, 16, &|c, r, seed| {
            fill(c, r, OBJ, 0x80 / 4);
            let hi = if seed % 2 == 0 {
                0x1234_5678_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | OBJ.wrapping_add(4 * (seed % 4)) as u64;
        });
    }

    // --- cVoipMan_ctor. -----------------------------------------------------------------------
    // Leaf: clears the two leading words, returns the whole 64-bit incoming `this`.

    pair!(new_voip_ctor, a_c_voip_man_ctor);

    #[test]
    fn c_voip_man_ctor_boundary() {
        run_leaf(new_voip_ctor, 0x0026_6d00, 16, &|c, r, seed| {
            fill(c, r, OBJ, 0x20 / 4);
            let hi = if seed % 3 == 0 {
                0x8000_0000_0000_0000u64 | full64(r)
            } else {
                0
            };
            c.g[A0][0] = hi | OBJ.wrapping_add(8 * (seed % 3)) as u64;
        });
    }

    // --- LobbyMan_GetLanguage. ----------------------------------------------------------------
    // Leaf: the `.rodata` language string pointer.

    pair!(new_get_language, a_lobby_man_get_language);

    #[test]
    fn lobby_man_get_language_boundary() {
        run_leaf(new_get_language, 0x0025_9198, 8, &|c, r, _seed| {
            c.g[A0][0] = full64(r);
            c.g[A1][0] = full64(r);
            c.g[A2][0] = full64(r);
            c.g[A3][0] = full64(r);
        });
    }

    // --- LobbyMan_OnDisconnect. ---------------------------------------------------------------
    // Branches: message code != 'disc' (early return), == 'disc' with both allocations and
    // the list insertion (alias first == second included); setup first word zero (return the
    // first setup result whole) and nonzero (second setup call + abort with 2). The
    // placement-new `second + 8 == 0` skip branch needs pointer 0xfffffff8 and is unreachable
    // for a valid allocation.

    pair!(new_on_disconnect, a_lobby_man_on_disconnect);

    #[test]
    fn lobby_man_on_disconnect_boundary() {
        run_case(new_on_disconnect, 0x0025_98c8, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            fill(c, r, MSG, 0x40 / 4);
            fill(c, r, HEAD, 0x40 / 4);
            fill(c, r, TAIL, 0x40 / 4);
            fill(c, r, NODE_A, 0x40 / 4);
            fill(c, r, NODE_B, 0x40 / 4);
            fill(c, r, SETUP, 0x20 / 4);
            put32(c, OBJ + L_EVENT_HEAD, HEAD);
            put32(c, HEAD + 4, TAIL);
            put32(c, TAIL, 0);
            let code_lo = if seed % 4 == 0 {
                0x1234_5678u32
            } else {
                0x6469_7363u32
            };
            put32(c, MSG + 4, code_lo);
            let first = if seed % 7 == 0 { NODE_A } else { NODE_A + 0x20 };
            let second = if seed % 7 == 0 {
                NODE_A
            } else if seed % 3 == 0 {
                NODE_B
            } else {
                NODE_B + 0x10
            };
            let hi1 = if seed % 2 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            put64(c, CFG + CFG_ALLOC_RES, hi1 | first as u64);
            put64(c, CFG + CFG_ALLOC_RES + 8, second as u64);
            put32(c, SETUP, if seed % 2 == 0 { 0 } else { 0x8000_0001 });
            let setup_full = (pick_full(r, seed) & 0xffff_ffff_0000_0000) | SETUP as u64;
            put64(c, CFG + CFG_SETUP_RET, setup_full);
            put64(c, CFG + CFG_ABORT_RET, pick_full(r, seed / 3));
            let hi_self = if seed % 5 == 0 {
                0x1111_2222_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi_self | OBJ as u64;
            c.g[A1][0] = full64(r) & 0xffff_ffff_0000_0000 | MSG as u64;
        });
    }

    // --- LobbyMan_CreatePeerTable. ------------------------------------------------------------
    // Branches: not logged in, config already present (returns its whole word), no "pers"
    // record, record with empty first byte (returns that pointer whole), NetGameUtilCreate
    // zero, and the full advert path (third record lookup + NetGameUtilAdvert with the whole
    // pointer in a2).

    pair!(new_create_peer_table, a_lobby_man_create_peer_table);

    #[test]
    fn lobby_man_create_peer_table_boundary() {
        run_case(new_create_peer_table, 0x0025_a650, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            fill(c, r, NODE_A, 0x20 / 4);
            put_str(c, STR_A, b"abc");
            put_str(c, STR_B, b"");
            put_str(c, STR_C, b"persdata");
            put32(c, OBJ + L_LOBBY_API, API);
            let mode = seed % 12;
            put32(c, OBJ + L_LOGGED_IN, if mode == 0 { 0 } else { 1 });
            let cfg_present = match mode {
                1 => 0x8000_0001u32,
                2 => r.next_u32() | 1,
                _ => 0,
            };
            put32(c, OBJ + L_CONFIG, cfg_present);
            let first = if mode == 3 {
                0
            } else {
                let hi = if seed % 2 == 0 {
                    0x2222_3333_0000_0000u64
                } else {
                    0
                };
                hi | STR_A as u64
            };
            let second = if mode == 4 {
                0x3333_4444_0000_0000u64 | STR_B as u64
            } else {
                0x4444_5555_0000_0000u64 | STR_C as u64
            };
            let third = 0x5555_6666_0000_0000u64 | STR_C as u64;
            put64(c, CFG + CFG_8A70_RES, first);
            put64(c, CFG + CFG_8A70_RES + 8, second);
            put64(c, CFG + CFG_8A70_RES + 16, third);
            let util = if mode == 5 {
                0
            } else {
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                hi | NODE_A as u64
            };
            put64(c, CFG + CFG_UTIL_RET, util);
            put64(c, CFG + CFG_ADVERT_RET, pick_full(r, seed));
            let hi_self = if seed % 4 == 0 {
                0x7777_8888_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi_self | OBJ as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- LobbyMan_DestroyPeerTable. -----------------------------------------------------------
    // Branches: no config (leaves v0 untouched), config present positive and sign-extended
    // negative (destroys, clears, whole callee return).

    pair!(new_destroy_peer_table, a_lobby_man_destroy_peer_table);

    #[test]
    fn lobby_man_destroy_peer_table_boundary() {
        run_case(new_destroy_peer_table, 0x0025_a6f8, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            let cfg = if seed % 2 == 0 {
                0
            } else if seed % 4 == 1 {
                0x8000_0000u32 | (NODE_A + 4 * (seed % 8))
            } else {
                NODE_A + 4 * (seed % 8)
            };
            put32(c, OBJ + L_CONFIG, cfg);
            put64(c, CFG + CFG_DESTROY_RET, pick_full(r, seed));
            let hi_self = if seed % 3 == 0 {
                0x1234_0000_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi_self | OBJ as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- LobbyMan_LookupPeerAddr. -------------------------------------------------------------
    // Branches: no config (returns a2 whole), config present with the locate result zero
    // (returns a2 whole), low-word nonzero and high-word-only nonzero (must replace a2, full
    // 64-bit comparison); a1 forwarded whole in a2.

    pair!(new_lookup_peer_addr, a_lobby_man_lookup_peer_addr);

    #[test]
    fn lobby_man_lookup_peer_addr_boundary() {
        run_case(new_lookup_peer_addr, 0x0025_a730, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            let cfg = if seed % 5 == 0 {
                0
            } else {
                0x8000_0000u32 | (NODE_A + 4 * (seed % 4))
            };
            put32(c, OBJ + L_CONFIG, cfg);
            let loc = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_0000u64,
                2 => 0xffff_ffff_0000_0000u64,
                _ => pick_full(r, seed),
            };
            put64(c, CFG + CFG_LOCATE_RET, loc);
            c.g[A0][0] = 0x5555_0000_0000_0000u64 | OBJ as u64;
            c.g[A1][0] = pick_full(r, seed / 2);
            c.g[A2][0] = pick_full(r, seed / 3);
            c.g[A3][0] = 0;
        });
    }

    // --- LobbyMan_ReleaseSnapshotLists. -------------------------------------------------------
    // Branches: zero and nonzero snapshot slots across all 29 positions, last slot zero/nonzero
    // (return 0 or whole callee answer), call arguments (a1 = 4, a2 = entry whole) and slot
    // clearing. Event back-edge check stays but no 60 Hz fixture makes an event due.

    pair!(new_release_snapshots, a_lobby_man_release_snapshot_lists);

    #[test]
    fn lobby_man_release_snapshot_lists_boundary() {
        run_case(new_release_snapshots, 0x0025_a850, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x300 / 4);
            put32(c, OBJ + L_LOBBY_API, API);
            for i in 0..29u32 {
                let slot = OBJ + L_RANK_SNAPSHOT + 4 * i;
                let x = (seed
                    .wrapping_mul(3)
                    .wrapping_add(i.wrapping_mul(13))
                    .wrapping_add(i / 3))
                    % 7;
                let v = if x < 2 {
                    0
                } else if (i + seed) % 5 == 0 {
                    0xffff_ffffu32
                } else if (i + seed) % 3 == 0 {
                    0x8000_0000u32 | (NODE_A + 4 * i)
                } else {
                    NODE_B + 4 * i
                };
                put32(c, slot, v);
            }
            put64(c, CFG + CFG_CLOSE_RET, pick_full(r, seed));
            c.g[A0][0] = 0x0000_0001_0000_0000u64 | OBJ as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- LobbyMan_DestroyLists. ---------------------------------------------------------------
    // Branches: all eight room/user/rank present/absent combinations, host lookup absent and
    // present (virtual +0xc call to a synthetic target), whole return from the release call
    // or the virtual free.

    pair!(new_destroy_lists, a_lobby_man_destroy_lists);

    #[test]
    fn lobby_man_destroy_lists_boundary() {
        run_case(new_destroy_lists, 0x0025_a8b0, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            fill(c, r, LIST, 0x100 / 4);
            fill(c, r, LOOKUP, 0x40 / 4);
            put32(c, OBJ + L_LOBBY_API, API);
            let mask = (seed % 8) as u32;
            put32(c, OBJ + L_ROOM_LIST, if mask & 1 != 0 { LIST } else { 0 });
            put32(
                c,
                OBJ + L_USER_LIST,
                if mask & 2 != 0 { LIST + 0x40 } else { 0 },
            );
            put32(
                c,
                OBJ + L_RANK_LIST,
                if mask & 4 != 0 { LIST + 0x80 } else { 0 },
            );
            let has_lookup = seed % 3 != 0;
            put32(c, OBJ + L_HOST_LOOKUP, if has_lookup { LOOKUP } else { 0 });
            put32(c, LOOKUP + HOSTENT_FREE, VIRT_TARGET);
            put64(c, CFG + CFG_CLOSE_RET, pick_full(r, seed));
            put64(c, CFG + CFG_RELEASE_RET, pick_full(r, seed / 2));
            c.g[A0][0] = 0x1234_5678_0000_0000u64 | OBJ as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- LobbyMan_DestroyLobbyApi. ------------------------------------------------------------
    // Branches: no lobby api (returns the destroy-lists whole result), api present (reset
    // then destroy calls, clear field, returns Destroy's whole result; reloaded api pointer).

    pair!(new_destroy_lobby_api, a_lobby_man_destroy_lobby_api);

    #[test]
    fn lobby_man_destroy_lobby_api_boundary() {
        run_case(new_destroy_lobby_api, 0x0025_aa98, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            let api = if seed % 2 == 0 {
                0
            } else {
                0x8000_0000u32 | API
            };
            put32(c, OBJ + L_LOBBY_API, api);
            put64(c, CFG + CFG_LISTDEST_RET, pick_full(r, seed));
            put64(c, CFG + CFG_RESET_RET, pick_full(r, seed / 2));
            put64(c, CFG + CFG_LDEST_ROY_RET, pick_full(r, seed / 3));
            c.g[A0][0] = 0xdead_0000_0000_0000u64 | OBJ as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- LobbyMan_SendRequest. ----------------------------------------------------------------
    // Straight-line: state store, raw f12 timeout bits store, command call with whole a1/a2/
    // a3, t0 = self and api in a0, request id store, whole return. The 5th argument (t0) is
    // journaled by the fake in RAM.

    pair!(new_send_request, a_lobby_man_send_request);

    #[test]
    fn lobby_man_send_request_boundary() {
        run_case(new_send_request, 0x0025_b608, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            put32(c, OBJ + L_LOBBY_API, 0x8000_0000u32 | API);
            put64(c, CFG + CFG_SEND_RET, pick_full(r, seed));
            let hi = if seed % 2 == 0 {
                0xfeed_face_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | OBJ as u64;
            c.g[A1][0] = pick_full(r, seed / 2);
            c.g[A2][0] = pick_full(r, seed / 3);
            c.g[A3][0] = pick_full(r, seed / 5);
            c.g[T0][0] = pick_full(r, seed / 7);
            c.f[12] = match seed % 5 {
                0 => 0,
                1 => 0x41a0_0000,
                2 => 0x8000_0001,
                3 => 0x7f80_0000,
                _ => r.next_u32(),
            };
        });
    }

    // --- LobbyMan_Destroy. --------------------------------------------------------------------
    // Branches: lobby singleton absent/present, Disconnect clearing the gp pointer
    // (reload after call) with and without destructor, comm singleton absent/present (whole
    // return from cGameComm_Destroy or zero).

    pair!(new_destroy, a_lobby_man_destroy);

    #[test]
    fn lobby_man_destroy_boundary() {
        run_case(new_destroy, 0x0025_b688, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            let lobby = if seed % 4 == 0 { 0 } else { OBJ + 0x20 };
            let comm = if seed % 3 == 0 { 0 } else { NODE_B };
            put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN), lobby);
            put32(c, GAME_GP.wrapping_sub(GP_GAME_COMM), comm);
            put32(
                c,
                CFG + CFG_DISCONNECT_CLEARS,
                if lobby != 0 && seed % 5 == 0 { 1 } else { 0 },
            );
            put64(c, CFG + CFG_DISCONNECT_RET, pick_full(r, seed));
            put64(c, CFG + CFG_DTOR_RET, pick_full(r, seed / 2));
            put64(c, CFG + CFG_COMMDEST_RET, pick_full(r, seed / 3));
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- LobbyMan_Disconnect. -----------------------------------------------------------------
    // Branches: lobby api absent (returns 0) and present (destroy calls, whole return); peer
    // table call with the whole self pointer; flags cleared.

    pair!(new_disconnect, a_lobby_man_disconnect);

    #[test]
    fn lobby_man_disconnect_boundary() {
        run_case(new_disconnect, 0x0025_b800, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x120 / 4);
            let api = if seed % 2 == 0 { 0 } else { API };
            put32(c, OBJ + L_LOBBY_API, api);
            put64(c, CFG + CFG_PEERDEST_RET, pick_full(r, seed));
            put64(c, CFG + CFG_LOBAPI_RET, pick_full(r, seed / 2));
            c.g[A0][0] = 0x3333_4444_0000_0000u64 | OBJ as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- Reply callbacks. --------------------------------------------------------------------
    // Shared branches (each reached by every reply test): reply text absent (8-byte tagged
    // event) and present (12-byte text event), second allocation normal and aliasing the head
    // node; whole return is the old event head word. The placement-new `list + 8 == 0` skip
    // branch needs pointer 0xfffffff8 (unreachable for a valid allocation).

    macro_rules! reply_test {
        ($new:ident, $adm:ident, $entry:expr, $name:ident) => {
            pair!($new, $adm);

            #[test]
            fn $name() {
                run_case($new, $entry, 48, &|c, r, seed| {
                    fill(c, r, OBJ, 0x120 / 4);
                    fill(c, r, HEAD, 0x40 / 4);
                    fill(c, r, TAIL, 0x40 / 4);
                    fill(c, r, NODE_A, 0x40 / 4);
                    fill(c, r, NODE_B, 0x40 / 4);
                    fill(c, r, MSG, 0x20 / 4);
                    put32(c, OBJ + L_EVENT_HEAD, HEAD);
                    put32(c, HEAD + 4, TAIL);
                    put32(c, TAIL, 0);
                    let has_text = seed % 2 == 0;
                    put32(c, MSG + 8, if has_text { STR_C } else { 0 });
                    let node = if seed % 7 == 0 { HEAD } else { NODE_A };
                    let list = if seed % 5 == 0 { HEAD } else { NODE_B + 0x20 };
                    let hi_node = if seed % 3 == 0 {
                        0xdead_beef_0000_0000u64
                    } else {
                        0
                    };
                    let hi_list = if seed % 4 == 0 {
                        0x8000_0000_0000_0000u64
                    } else {
                        0
                    };
                    put64(c, CFG + CFG_ALLOC_RES, hi_node | node as u64);
                    put64(c, CFG + CFG_ALLOC_RES + 8, hi_list | list as u64);
                    c.g[A0][0] = 0x1111_2222_0000_0000u64 | OBJ as u64;
                    c.g[A1][0] = 0x3333_4444_0000_0000u64 | MSG as u64;
                    let _ = r;
                });
            }
        };
    }

    reply_test!(
        new_edit_account_reply,
        a_lobby_man_on_edit_account_reply,
        0x0025_c0c0,
        lobby_man_on_edit_account_reply_boundary
    );

    reply_test!(
        new_lost_by_email_reply,
        a_lobby_man_on_lost_by_email_reply,
        0x0025_c2d8,
        lobby_man_on_lost_by_email_reply_boundary
    );

    reply_test!(
        new_lost_by_name_reply,
        a_lobby_man_on_lost_by_name_reply,
        0x0025_c4f0,
        lobby_man_on_lost_by_name_reply_boundary
    );
}

// The requests, with the shared fixture.
#[cfg(test)]
mod request_tests {
    use super::*;
    use crate::tagsunk_17::lobby_fixture::{
        INFO, LOBBY, NAMES, alone, boundary, disarm, interrupt, name, put32, setup, text,
    };

    /// An apostrophe-led text of `len` characters. The original has room for 254.
    fn quoted(len: usize) -> Vec<u8> {
        [&b"'"[..], &vec![b'e'; len - 1]].concat()
    }

    // Down, up, and a state with an empty low half. Then every kind of text, and the longest one
    // that the original escapes within its buffer.
    #[test]
    fn lobby_man_send_chat_boundary() {
        const NORMAL: u32 = NAMES + 2;
        const LONGEST: u32 = NORMAL + 2;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_send_chat,
            LONGEST + 2,
            &|c, seed| {
                setup(c, seed, 0x0025_aae0, 0x200);
                c.g[A1][0] = name(c, seed, 0, 0x200);
                match seed.checked_sub(NAMES) {
                    None => {}
                    Some(0) => put32(c, LOBBY + L_STATE, 0),
                    Some(1) => put32(c, LOBBY + L_STATE, 0x1_0000),
                    Some(_) if seed >= LONGEST => {
                        c.g[A1][0] = sx(text(c, 0, &quoted(253 + (seed - LONGEST) as usize)));
                    }
                    Some(_) => {
                        c.g[A1][0] = name(c, 6, 0, 0x200);
                        interrupt(c, seed - NORMAL, 1);
                    }
                }
            },
        );
    }

    // Past the original's buffer: the whole text is sent while the record has room for it, then
    // none of it.
    #[test]
    fn lobby_man_send_chat_long_quoted_text() {
        for (len, stop) in [
            (254, false),
            (255, false),
            (255, true),
            (504, false),
            (505, false),
        ] {
            let mut c = crate::difftest::fresh();
            setup(&mut c, 0, 0x0025_aae0, 0x200);
            crate::tags::data::lobby_data(&mut c);
            let chat = quoted(len);
            c.g[A1][0] = sx(text(&mut c, 0, &chat));
            if stop {
                interrupt(&mut c, 1, 1);
            }
            let sent = alone(&mut c, a_lobby_man_send_chat, 0x220);
            let (line, answer) = if len == 505 {
                (Vec::new(), u64::MAX)
            } else {
                let line = [&b"TEXT=`"[..], &chat, b"\n"].concat();
                // The setter does not count the divider.
                let length = line.len() as u64 - 1;
                (line, length)
            };
            assert_eq!(sent.text, line, "{len}");
            assert_eq!(sent.v0, answer, "{len}");
            assert_eq!(sent.returned, !stop);
        }
    }

    // Each set of changed groups with each pair of preferences, and every kind of name.
    #[test]
    fn lobby_man_edit_account_boundary() {
        const NORMAL: u32 = 44;
        const CALLS: u32 = 3;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_edit_account,
            // Interrupt it with the mail unchanged, then changed.
            NORMAL + 4 * CALLS,
            &|c, seed| {
                setup(c, seed, 0x0025_bf18, 0x200);
                crate::tags::data::lobby_data(c);
                c.g[A1][0] = 0x1122_3344_0000_0000 | u64::from(INFO);
                let user = name(c, seed, 0, 0x200) as u32;
                put32(c, LOBBY + 0x48, user);
                for (slot, at, value) in [
                    (1, LOBBY + 0x4c, &b"old pass"[..]),
                    (2, INFO + 4, b"n3w=%"),
                    (3, INFO + 0xc, b"rider@example.test"),
                ] {
                    let value = text(c, slot, value);
                    put32(c, at, value);
                }
                let mut groups = seed;
                if let Some(n) = seed.checked_sub(NORMAL) {
                    interrupt(c, n, CALLS);
                    groups = if n / (2 * CALLS) == 0 { 3 } else { 7 };
                }
                for (bit, at) in [(0, 0x44), (1, 0x48), (2, 0x4c), (3, 0x38), (4, 0x3c)] {
                    put32(c, INFO + at, (groups >> bit & 1) * 0x10_0000);
                }
            },
        );
    }

    /// The owned record and the pointer entry store the same field. The pointer entry's frame grows
    /// with an escaped text and leaves the caller's alone.
    #[test]
    fn set_string_escaped_matches_pointer() {
        const KEY: u64 = 0x004a_3010;
        const FRAME: u32 = 0x200;
        // The length of a text and the frame its copy needs.
        const LONG: [(usize, u32); 6] = [
            (254, 0x140),
            (255, 0x140),
            (318, 0x140),
            (319, 0x150),
            (504, 0x200),
            (505, 0x200),
        ];
        const SETTER_FRAME: u32 = 0xa40;
        for case in 0..NAMES + LONG.len() as u32 {
            for before in [&b""[..], b"TEXT=old\nNAME=x\n"] {
                let mut c = crate::difftest::fresh();
                setup(&mut c, 0, 0x0025_9288, 0x200);
                crate::tags::data::lobby_data(&mut c);
                // Typed code on both sides: the lobby's fakes stay out of the setter's calls.
                disarm(&mut c);
                let (value, frame) = match case.checked_sub(NAMES) {
                    None => (name(&mut c, case, 0, 0x200), 0x140),
                    Some(i) => {
                        let (len, frame) = LONG[i as usize];
                        (sx(text(&mut c, 0, &quoted(len))), frame)
                    }
                };
                let first = sx(text(&mut c, 1, before));
                let guest = text(&mut c, 2, before);
                let mut owned = TagRecord::new(0x200);
                for line in before.split_inclusive(|&b| b == b'\n') {
                    let at = line.iter().position(|&b| b == b'=').unwrap();
                    let key = text(&mut c, 3, &line[..at]);
                    let end = line.len() - 1;
                    owned
                        .set_bytes(&mut c, sx(key), &line[at + 1..end])
                        .unwrap();
                }
                let lent = crate::difftest::DATA + 0x4_0000;
                owned.lend(&mut c, lent);
                let start = sx(lent);
                let same = |c: &mut Cpu, a: u32, b: u32| {
                    (0..FRAME).all(|i| {
                        c.bus.read8(a + i) == c.bus.read8(b + i)
                            || (0..i).any(|j| c.bus.read8(a + j) == 0 && c.bus.read8(b + j) == 0)
                    })
                };
                // The fixture divides fields as the record does.
                assert!(before.is_empty() || same(&mut c, start as u32, first as u32));
                let a = owned.set_string_escaped(&mut c, KEY, value).unwrap();
                let sp = c.g[SP][0] as u32;
                let caller: [u32; 16] = std::array::from_fn(|i| c.bus.read32(sp + 4 * i as u32));
                let b = tag_field_set_string_escaped(&mut c, sx(guest), 0x200, KEY, value).unwrap();
                assert_eq!(c.g[SP][0], sx(sp));
                let begins = |c: &mut Cpu, at: u32, text: &[u8]| {
                    (at..).zip(text).all(|(at, &byte)| c.bus.read8(at) == byte)
                };
                if value as u32 != 0 {
                    // The setter's own frame lies right under the lent copy, or under the caller.
                    let quoted = c.bus.read8(value as u32) == b'\'';
                    let below = if quoted { frame } else { 0 };
                    assert!(
                        begins(&mut c, sp - below - SETTER_FRAME, b"TEXT="),
                        "case {case}"
                    );
                    if quoted {
                        assert!(begins(&mut c, sp - frame, b"`'"), "case {case}");
                    }
                }
                for (i, word) in caller.into_iter().enumerate() {
                    assert_eq!(c.bus.read32(sp + 4 * i as u32), word, "case {case}");
                }
                owned.lend(&mut c, lent);
                assert_eq!(a, b, "case {case}");
                assert!(same(&mut c, lent, guest), "case {case}");
            }
        }
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;
    use crate::difftest::fresh;
    use crate::tagsunk_17::lobby_fixture::{
        LOBBY, ROOM, ROUNDS, as_reply, boundary, interrupt, poke, reply, setup, text,
    };

    // Texts with and without the backquote, up to the size of the buffer. The default for null.
    #[test]
    fn tag_field_get_string_unescaped_boundary() {
        const SIZE: usize = 0x20;
        let long = |first: &[u8], len: usize| [first, &vec![b'e'; len]].concat();
        let texts = [
            b"".to_vec(),
            b"plain".to_vec(),
            b"`quoted".to_vec(),
            b"``twice".to_vec(),
            b"%60decoded".to_vec(),
            b"`".to_vec(),
            b"`%00after".to_vec(),
            b"%00after".to_vec(),
            b"\"`in\" out".to_vec(),
            long(b"", SIZE - 1),
            long(b"`", SIZE - 1),
            long(b"`", SIZE),
            (128..=150).collect(),
        ];
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_tag_field_get_string_unescaped,
            2 * texts.len() as u32,
            &|c, seed| {
                setup(c, seed, 0x0025_9310, 0x400);
                as_reply(c);
                let value = &texts[(seed / 2) as usize];
                let value = text(c, 0, value);
                let other = text(c, 1, b"`other");
                let (data, dflt) = if seed % 2 == 0 {
                    (value, other)
                } else {
                    (0, value)
                };
                c.g[A0][0] = sx(data);
                c.g[A1][0] = 0x1234_5678_0000_0000 | sx(ROOM + 3);
                c.g[A2][0] = SIZE as u64;
                c.g[A3][0] = sx(dflt);
            },
        );
    }

    #[test]
    fn unescaped_string_matches_pointer() {
        let mut c = fresh();
        crate::difftest::elf_image(&mut c);
        let buf = ROOM + 4;
        for value in [&b""[..], b"`", b"abcde", b"`abcde", b"``abcde", b"%60abcde"] {
            let data = text(&mut c, 0, value);
            for (data, dflt) in [(data, 0), (0, data)] {
                for size in 1..9 {
                    tag_field_get_string_unescaped(&mut c, data, sx(buf), size, dflt);
                    let copied = crate::buddyapi::guest_text(&mut c, buf);
                    let owned = unescaped_string(&mut c, data, size, dflt);
                    assert_eq!(owned, copied, "{value:?} in {size}");
                }
            }
        }
    }

    // Where the original leaves the buffer or reads its own stack.
    #[test]
    fn tag_field_get_string_unescaped_stays_in_its_buffer() {
        const FILL: u8 = 0xad;
        let run = |data: Option<&[u8]>, size: u32| {
            let mut c = fresh();
            crate::difftest::elf_image(&mut c);
            for i in 0..16 {
                c.bus.write8(ROOM + i, FILL);
            }
            let data = data.map_or(0, |data| text(&mut c, 0, data));
            let v = tag_field_get_string_unescaped(&mut c, data, sx(ROOM + 4), size, 0);
            let bytes: [u8; 12] = std::array::from_fn(|i| c.bus.read8(ROOM + 4 + i as u32));
            assert_eq!(c.bus.read32(ROOM), u32::from_le_bytes([FILL; 4]));
            let mut written = bytes.to_vec();
            while written.last() == Some(&FILL) {
                written.pop();
            }
            (v, written)
        };
        let buf = sx(ROOM + 4);
        assert_eq!(run(Some(b"abcd"), 5), (buf, b"abcd\0".to_vec()));
        assert_eq!(run(Some(b"abcde"), 5), (buf, b"abcd\0".to_vec()));
        assert_eq!(run(Some(b"abcdefgh"), 5), (buf, b"abcd\0".to_vec()));
        assert_eq!(run(Some(b"`abcdefgh"), 5), (buf, b"abcd\0".to_vec()));
        assert_eq!(run(Some(b"abc"), 1), (buf, b"\0".to_vec()));
        assert_eq!(run(Some(b"abc"), 0), (buf, vec![]));
        for size in [u32::MAX, 0x8000_0000, 0x7fff_ffff] {
            assert_eq!(run(Some(b"abc"), size), (u64::MAX, vec![]));
        }
        assert_eq!(run(None, 5), (u64::MAX, b"\0".to_vec()));
        assert_eq!(run(None, 1), (u64::MAX, b"\0".to_vec()));
        assert_eq!(run(None, 0), (u64::MAX, vec![]));
        assert_eq!(run(None, u32::MAX), (u64::MAX, vec![]));
    }

    // One to six names, empty ones among them, the longest list and one cut in a name, decoded
    // commas and NULs, and a count that another routine changes.
    #[test]
    fn lobby_man_parse_name_suggestions_boundary() {
        let long = [&[b'e'; 0xfe][..], b",tail"].concat();
        let cut = [&[b'e'; 0xff][..], b",tail"].concat();
        let lists: [Option<&[u8]>; 16] = [
            None,
            Some(b""),
            Some(b"one"),
            Some(b"one,two"),
            Some(b"one,two,three,four"),
            Some(b"one,two,three,four,five,six"),
            Some(b","),
            Some(b",,"),
            Some(b"one,"),
            Some(b",,,,,,"),
            Some(b"one,two,three,four,"),
            Some(b"%2cdecoded%2C,x"),
            Some(b"%00hidden,x"),
            Some(b"one%00hidden,x"),
            Some(&long),
            Some(&cut),
        ];
        const COUNTS: [u32; 5] = [0, 3, 4, 0xffff_fff0, 0x4000_0002];
        const CALLS: u32 = 4;
        let normal = lists.len() as u32;
        boundary(
            ssx3_game_base::difftest::fakes::deleted_body,
            a_lobby_man_parse_name_suggestions,
            normal + COUNTS.len() as u32 + ROUNDS * CALLS,
            &|c, seed| {
                let list = lists.get(seed as usize).copied().unwrap_or(lists[4]);
                reply(
                    c,
                    seed,
                    0x0025_bc48,
                    0,
                    &[("X", Some(b"1")), ("OPTS", list)],
                );
                crate::tags::data::lobby_data(c);
                let Some(n) = seed.checked_sub(normal) else {
                    return;
                };
                match COUNTS.get(n as usize) {
                    Some(&count) => poke(c, 1, LOBBY + 0x284, count),
                    None => interrupt(c, n - COUNTS.len() as u32, CALLS),
                }
            },
        );
    }
}
