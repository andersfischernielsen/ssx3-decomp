//! `tagsunk_4` (dirtysock, `src/dirtysock/tagsunk.cpp`), native (cluster n21, list
//! `list-n21-dirtysock-tagsunk-4`): the setup manager's packet read/flush/send/brag helpers and
//! character application, the shared-login manager's instance/init/shutdown/card slots/account
//! requests and memory-card callbacks.
//!
//! The `cSetupMan` object (`0x000` state, `0x004` packet cache, `0x008`/`0x090` read/write
//! queues, `0x120` channel, `0x124` host flag, `0x128` ranked flag), the `cSharedLoginMan`
//! object (`+0` state, `+4` error), the `cPS2MemCard` object and the card/interface vtables stay
//! in guest RAM at their addresses and layouts, accessed through the named offsets below. Calls
//! to every other function stay `gcall`/`call_lanes`/`gvcall` by address so the call logs match
//! the generated bodies' (including sibling functions in the other `tagsunk` lists). Whole
//! 64-bit lanes the old bodies forward are preserved in [`call_lanes`].
//!
//! The three brag/hello message builders fill a 20-byte record and lend it (`scratch::lend`, the
//! old frame) to one `cSetupMan_SendPacket` call; the card callbacks lend their 2-byte port-slot
//! record to the one `SLoginMc_GetPortSlot` call and never read it back.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and register saves,
//! event back-edge delivery in the 60 Hz fixtures (the loop head is kept), and the stale argument
//! registers left for callees that ignore them. Kernel services: none.
//!
//! `cSharedLoginMan_McGetInfo`, `McOpen`, `McMkdir` and `McDeleteFile` lend a port-slot record to
//! `SLoginMc_GetPortSlot` as the old bodies do (a lent buffer, never read back): the port
//! byte `McGetInfo` forwards is `code >> 2`, which is what that call writes for a code below 8
//! ([`port_of`]; for a code the call rejects the old body forwarded an unwritten stack byte, which
//! this port forwards as 0). The path buffer of `McOpen`, `McMkdir` and `McDeleteFile` is built
//! from Rust text values (`"%s/%s"`, the plain copy) and lent to the card request at the old
//! frame's `sp+0x10`, with room for the whole text.

use crate::abi::{arg, arg64};
use crate::buddyapi::guest_text;
use crate::call::{JOB_RA, Unwound, call_ptr, gvcall};
use crate::events::{deliver_event_here, event_due};
use crate::tags::write_text;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CSETUPMAN_RECEIVE_PACKETS: u32 = 0x0026_4a58;
const CSETUPMAN_FREE_PACKET: u32 = 0x0026_4990;
const CSETUPMAN_SEND_PACKET: u32 = 0x0026_4be8;
const CSETUPMAN_SEND_CHARACTER_MSG: u32 = 0x0026_4e50;
const COMM_CHANNEL_SEND: u32 = 0x0025_5e00;
const EA_MEM_COPY: u32 = 0x003e_6574;
const EA_MEM_SET: u32 = 0x003e_6448;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const LIBC_STRCPY: u32 = 0x0041_66f4;

const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_SET_PLAYER_CHAR_ID: u32 = 0x0014_7448;
const SLOGIN_INIT: u32 = 0x003f_7ee0;
const SLOGIN_SHUTDOWN: u32 = 0x003f_7f18;
const SLOGIN_LOAD: u32 = 0x003f_8000;
const SLOGIN_SAVE_ACCOUNT: u32 = 0x003f_8048;
const SLOGIN_CREATE_ACCOUNT: u32 = 0x003f_7f48;
const SLOGIN_DELETE_ACCOUNT: u32 = 0x003f_80c0;
const SLOGIN_MC_GET_PORT_SLOT: u32 = 0x003f_a1d0;
const CSHARED_LOGIN_DTOR: u32 = 0x0026_5908;
const CSHARED_LOGIN_SHUTDOWN: u32 = 0x0026_59c0;
const PS2_MEMCARD_CREATE: u32 = 0x002c_22c8;
const PS2_MEMCARD_DESTROY: u32 = 0x002c_2300;
const PS2_MEMCARD_REQUEST_LIST_DIR: u32 = 0x002c_6810;
const PS2_MEMCARD_REQUEST_CLOSE: u32 = 0x002c_6a08;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `gp` offsets: the lobby manager (`-0xc8`), the comm system (`-0x238`), `SSXApp` (`-0x848`),
/// the shared-login singleton (`+0x2e0`), `sharedlogin_memCard` (`+0x2e8`), the login state /
/// result words (`+0x2e4`), card op (`+0x2f0`), card device (`+0x2ec`), check retries (`+0x2f4`),
/// and the `slogin_init` parameter block (`+0x2a58`, length at `+0x2a5c`).
const GP_LOBBY_MANAGER: i32 = -0xc8;
const GP_COMM_SYSTEM: i32 = -0x238;
const GP_APP: i32 = -0x848;
const GP_SHARED_LOGIN_MANAGER: u32 = 0x2e0;
const GP_MEMCARD: u32 = 0x2e8;
const GP_LOGIN_STATE: u32 = 0x2e4;
const GP_MEMCARD_DEVICE: u32 = 0x2ec;
const GP_CARD_RETRY: u32 = 0x2f4;
const PS2_MEMCARD_REQUEST_GET_INFO: u32 = 0x002c_67e8;
const PS2_MEMCARD_REQUEST_OPEN: u32 = 0x002c_6968;
const PS2_MEMCARD_REQUEST_MKDIR: u32 = 0x002c_6c50;
const PS2_MEMCARD_REQUEST_DELETE: u32 = 0x002c_6ce0;
const GP_CARD_OP: u32 = 0x2f0;
const GP_CARD_DEVICE: u32 = 0x2ec;
const GP_SLOGIN_INIT_PARAMS: u32 = 0x2a58;
const GP_SLOGIN_INIT_LEN: u32 = 0x2a5c;
const SLOGIN_CALLBACK_TABLE: u32 = 0x0044_2a18;
const ACCOUNT_DATA: u32 = 0x0053_6760;
const ACCOUNT_PASSWORD: u32 = 0x0053_6771;
const DIR_ENTRY_NAME: u32 = 0x0053_7190;
const ACCOUNT_ICON_DATA: u32 = 0x0044_2a60;
const NETWORK_OPP_BASE: u32 = 0x0053_4b30;
const NETWORK_MY_CHAR_ID: u32 = 0x0053_4e58;
const NETWORK_OPP_CHAR_ID: u32 = NETWORK_OPP_BASE + 0x32c;
const NETWORK_OPP_ATTRS: u32 = NETWORK_OPP_BASE + 0x4a8;

/// `cSetupMan` fields.
const SETUP_STATE: u32 = 0x0;
const SETUP_READ_HEAD: u32 = 0x8;
const SETUP_READ_TAIL: u32 = 0xc;
const SETUP_READ_QUEUE: u32 = 0x10;
const SETUP_WRITE_HEAD: u32 = 0x90;
const SETUP_WRITE_TAIL: u32 = 0x94;
const SETUP_WRITE_QUEUE: u32 = 0x98;
const SETUP_CHANNEL: u32 = 0x120;
const SETUP_IS_HOST: u32 = 0x124;
const PACKET_SIZE: u32 = 0x2;
const PACKET_DATA: u32 = 0x4;

/// `cSharedLoginMan` fields.
const LOGIN_ERROR: u32 = 0x4;

/// `cMemCard` interface vtable slots (byte offsets), and the `online_Event` fields the
/// `handleOpponentUnconfirm` body writes.
const VSLOT_CHECK_DEVICE: u32 = 5;
const VSLOT_IS_BUSY: u32 = 11;
const VSLOT_GET_FREE_SPACE: u32 = 20;
const VSLOT_CLEAR_CARD_CHANGED: u32 = 47;
const VSLOT_IS_AVAILABLE1: u32 = 53;
const VSLOT_IS_FORMATTED: u32 = 55;
const VSLOT_CARD_CHANGED: u32 = 63;
const IFACE_VTABLE_OFF: u32 = 0xc;
const IFACE_SUBMIT_SLOT: u32 = 1;

const LOBBY_EVENT_LIST: u32 = 0xf0;
const EVENT_KIND_OPPONENT_UNCONFIRM: u32 = 0xf7;
const EVENT_VTABLE: u32 = 0x0048_12b0;
const EVENT_SIZE: u32 = 8;
const EVENT_TAG: u32 = 0x0048_0488;
const NODE_SIZE: u32 = 0xc;
const NODE_TAG: u32 = 0x0048_04a8;
const MEM_FLAGS: u32 = 0x2000_0000;

/// `cSetupMan_FlushSendQueue` back-edge head.
const FLUSH_SEND_QUEUE_HEAD: u32 = 0x0026_4b58;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_signed(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// Call `target` with whole 64-bit lanes in `a0`..`a3`, `t0`..`t3` (missing lanes zero) and return
/// the callee's whole 64-bit `v0`.
fn call_lanes(c: &mut Cpu, target: u32, lanes: &[u64]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, r) in REGS.into_iter().enumerate() {
        c.g[r][0] = lanes.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call virtual slot `slot` of the object whose vtable pointer lives at `obj + vtoff` (with its
/// `this` delta applied), with optional extra 32-bit argument words, and return the callee's
/// whole 64-bit `v0`.
fn vcall(c: &mut Cpu, obj: u32, vtoff: u32, slot: u32, args: &[u32]) -> R<u64> {
    gvcall(c, obj, vtoff, slot, args)?;
    Ok(c.g[V0][0])
}

// --- Setup manager. --------------------------------------------------------------------------

/// `int cSetupMan_readMessage(cSetupMan* self, void* dst, int size)` (0x002649b0): pump the
/// channel (`cSetupMan_ReceivePackets`), then pop the oldest queued packet, copy its payload
/// (`mSize - 4` bytes from `mData`) to `dst`, free the packet and return the payload length, or
/// 0 when the read queue is empty. The old signed `% 32` index and its negative remainder quirk
/// are preserved.
pub fn c_setup_man_pop_packet(c: &mut Cpu, this_full: u64, dst_full: u64) -> R<u64> {
    let Some((packet, len)) = pop_packet_take(c, this_full, dst_full)? else {
        return Ok(0);
    };
    let packet_lo = packet as u32;
    call_lanes(
        c,
        EA_MEM_COPY,
        &[dst_full, sx(packet_lo.wrapping_add(PACKET_DATA)), len],
    )?;
    call_lanes(c, CSETUPMAN_FREE_PACKET, &[this_full, packet])?;
    Ok(len)
}

/// The packet `cSetupMan_PopPacket` took off the read queue, as a Rust value: the old return
/// word (`mSize - 4`, sign-extended) and the payload bytes (`mData`, empty for a size below 5).
pub struct PoppedPacket {
    pub len: u64,
    pub payload: Vec<u8>,
}

/// Owned core of `cSetupMan_PopPacket` (0x002649b0) for typed callers that keep the popped
/// message in Rust: the same pump (`cSetupMan_ReceivePackets(self, a1_lane)`), queue pop and
/// `cSetupMan_FreePacket` call as [`c_setup_man_pop_packet`], with the payload read natively
/// instead of copied through `EA_MemCopy` into a caller buffer. `None` when the queue is empty.
pub fn c_setup_man_pop_packet_value(
    c: &mut Cpu,
    this_full: u64,
    a1_lane: u64,
) -> R<Option<PoppedPacket>> {
    let Some((packet, len)) = pop_packet_take(c, this_full, a1_lane)? else {
        return Ok(None);
    };
    let data = (packet as u32).wrapping_add(PACKET_DATA);
    let n = if (len as i64) > 0 { len as u32 } else { 0 };
    let payload = (0..n).map(|i| c.lbu(data.wrapping_add(i)) as u8).collect();
    call_lanes(c, CSETUPMAN_FREE_PACKET, &[this_full, packet])?;
    Ok(Some(PoppedPacket { len, payload }))
}

/// Shared front of both pop forms: pump the channel, and when the read queue is not empty advance
/// its tail (old signed `% 32` slot quirk kept) and return the packet pointer and the payload
/// length word.
fn pop_packet_take(c: &mut Cpu, this_full: u64, a1_lane: u64) -> R<Option<(u64, u64)>> {
    let this = this_full as u32;
    call_lanes(c, CSETUPMAN_RECEIVE_PACKETS, &[this_full, a1_lane])?;
    let tail = c.lw(this.wrapping_add(SETUP_READ_TAIL));
    let head = c.lw(this.wrapping_add(SETUP_READ_HEAD));
    if tail == head {
        return Ok(None);
    }
    let tail_lo = tail as u32;
    let mut v0 = sx(tail_lo.wrapping_add(0x1f));
    let nonneg = ((-1i64) < (tail as i64)) as u64;
    let new_tail = sx(tail_lo.wrapping_add(1));
    if nonneg != 0 {
        v0 = tail;
    }
    c.sw(this.wrapping_add(SETUP_READ_TAIL), new_tail);
    let q = ((v0 as u32 as i32) >> 5) as u32;
    let rounded = q.wrapping_shl(5);
    let rem = tail_lo.wrapping_sub(rounded);
    let index_off = rem.wrapping_shl(2);
    let slot_addr = this.wrapping_add(index_off);
    let packet = c.lw(slot_addr.wrapping_add(SETUP_READ_QUEUE));
    let packet_lo = packet as u32;
    let size = c.lhu(packet_lo.wrapping_add(PACKET_SIZE));
    let len = sx((size as u32).wrapping_sub(4));
    Ok(Some((packet, len)))
}

/// `void cSetupMan_flushSendQueue(cSetupMan* self)` (0x00264b20): send the queued outgoing
/// packets until the channel refuses or the queue is empty, freeing each sent packet. Returns the
/// old body's final `v0` (the head word on the queue-empty exits, 0 on refusal).
pub fn c_setup_man_flush_send_queue(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let mut tail = c.lw(this.wrapping_add(SETUP_WRITE_TAIL));
    let mut head = c.lw(this.wrapping_add(SETUP_WRITE_HEAD));
    if tail == head {
        return Ok(head);
    }
    loop {
        let tail_lo = tail as u32;
        let packet: u64 = if (tail as i64) < (head as i64) {
            let mut v0 = sx(tail_lo.wrapping_add(0x1f));
            if (-1i64) < (tail as i64) {
                v0 = tail;
            }
            let q = ((v0 as u32 as i32) >> 5) as u32;
            let rounded = q.wrapping_shl(5);
            let rem = tail_lo.wrapping_sub(rounded);
            let index_off = rem.wrapping_shl(2);
            let slot_addr = this.wrapping_add(SETUP_WRITE_QUEUE).wrapping_add(index_off);
            c.lw(slot_addr)
        } else {
            0
        };
        let packet_lo = packet as u32;
        let len = c.lhu(packet_lo.wrapping_add(PACKET_SIZE));
        let manager = c.lw(gp_signed(c, GP_COMM_SYSTEM));
        let channel = c.lw(this.wrapping_add(SETUP_CHANNEL));
        call_lanes(c, COMM_CHANNEL_SEND, &[manager, channel, packet, len])?;
        if c.g[V0][0] == 0 {
            return Ok(c.g[V0][0]);
        }
        let tail_now = c.lw(this.wrapping_add(SETUP_WRITE_TAIL));
        let new_tail = sx((tail_now as u32).wrapping_add(1));
        c.sw(this.wrapping_add(SETUP_WRITE_TAIL), new_tail);
        call_lanes(c, CSETUPMAN_FREE_PACKET, &[this_full, packet])?;
        tail = c.lw(this.wrapping_add(SETUP_WRITE_TAIL));
        head = c.lw(this.wrapping_add(SETUP_WRITE_HEAD));
        if tail == head {
            return Ok(head);
        }
        if event_due(c) {
            deliver_event_here(c, FLUSH_SEND_QUEUE_HEAD);
        }
    }
}

/// `void cSetupMan_sendRank(cSetupMan* self)` (0x00264cb8): build the 20-byte
/// `{0x10, LobbyMan->mStats.mRank, 0}` message in a stack record and send it with
/// `cSetupMan_SendPacket`; returns the callee's whole `v0`.
pub fn csetup_man_send_hello(c: &mut Cpu, this_full: u64) -> R<u64> {
    let lobby = c.lw(gp_signed(c, GP_LOBBY_MANAGER));
    let rank = c.lw((lobby as u32).wrapping_add(0xb8));
    lend(c, 0x30, |c, frame| {
        c.sw(frame, 0x10);
        c.sw(frame.wrapping_add(4), rank);
        c.sw(frame.wrapping_add(8), 0);
        call_lanes(
            c,
            CSETUPMAN_SEND_PACKET,
            &[this_full, sx(frame), 0x14, 0x10],
        )
    })
}

/// `void cSetupMan_applyMyCharacter(cSetupMan* self, int charID)` (0x00264cf0): put `charID` in
/// player 0 (`BENewPlayerInt_SetCharacterBySlot`) and submit the player interface, store it in
/// `MyCharacterID`, then submit the network interface; returns the last submit's whole `v0`.
pub fn c_setup_man_set_local_character(c: &mut Cpu, this_full: u64, char_id: u64) -> R<u64> {
    let be = call_lanes(c, BE_GET_BE, &[this_full, char_id])?;
    let player_iface = call_lanes(c, BE_GET_INTERFACE, &[be, 1])?;
    call_lanes(c, BE_SET_PLAYER_CHAR_ID, &[player_iface, 0, char_id])?;
    let _ = vcall(
        c,
        player_iface as u32,
        IFACE_VTABLE_OFF,
        IFACE_SUBMIT_SLOT,
        &[],
    )?;
    let app = c.lw(gp_signed(c, GP_APP));
    let be2 = c.lw((app as u32).wrapping_add(0x78));
    let net_iface = call_lanes(c, BE_GET_INTERFACE, &[be2, 7])?;
    c.sw(NETWORK_MY_CHAR_ID, char_id);
    vcall(
        c,
        net_iface as u32,
        IFACE_VTABLE_OFF,
        IFACE_SUBMIT_SLOT,
        &[],
    )
}

/// `void cSetupMan_applyOpponentCharacter(cSetupMan* self, int charID, const unsigned char*
/// attributes)` (0x00264d80): put `charID` in player 1, submit the player interface, store the
/// opponent character id, copy the 7 attribute bytes when `attributes != 0`, then submit the
/// network interface; returns the last submit's whole `v0`.
pub fn csetup_man_set_remote_character(
    c: &mut Cpu,
    this_full: u64,
    char_id: u64,
    attributes: u64,
) -> R<u64> {
    let be = call_lanes(c, BE_GET_BE, &[this_full, char_id, attributes])?;
    let player_iface = call_lanes(c, BE_GET_INTERFACE, &[be, 1])?;
    call_lanes(c, BE_SET_PLAYER_CHAR_ID, &[player_iface, 1, char_id])?;
    let _ = vcall(
        c,
        player_iface as u32,
        IFACE_VTABLE_OFF,
        IFACE_SUBMIT_SLOT,
        &[],
    )?;
    let app = c.lw(gp_signed(c, GP_APP));
    let be2 = c.lw((app as u32).wrapping_add(0x78));
    let net_iface = call_lanes(c, BE_GET_INTERFACE, &[be2, 7])?;
    c.sw(NETWORK_OPP_CHAR_ID, char_id);
    if attributes != 0 {
        let src = attributes as u32;
        let mut bytes = [0u8; 7];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = c.lbu(src.wrapping_add(i as u32)) as u8;
        }
        for (i, b) in bytes.iter().enumerate() {
            c.sb(NETWORK_OPP_ATTRS.wrapping_add(i as u32), *b as u64);
        }
    }
    vcall(
        c,
        net_iface as u32,
        IFACE_VTABLE_OFF,
        IFACE_SUBMIT_SLOT,
        &[],
    )
}

/// `void cSetupMan_unconfirmCharacter(cSetupMan* self)` (0x00265140): withdraw a confirmed
/// character pick unless state is 12; the host moves state 4 back to 2 and sends message 4, the
/// client sends 5 (rider -1, current state). Returns the old body's final `v0` (12 in state 12,
/// else `cSetupMan_SendCharacterMsg`'s whole `v0`).
pub fn csetup_man_cancel_character(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let state = c.lw(this);
    if state == 0xc {
        return Ok(0xc);
    }
    let is_host = c.lw(this.wrapping_add(SETUP_IS_HOST));
    let event: u64;
    if is_host == 0 {
        event = 5;
    } else {
        event = 4;
        if state == 4 {
            c.sw(this, 2);
        }
    }
    let state_now = c.lw(this);
    call_lanes(
        c,
        CSETUPMAN_SEND_CHARACTER_MSG,
        &[this_full, event, u64::MAX, state_now],
    )
}

/// `void cSetupMan_handleOpponentUnconfirm(cSetupMan* self)` (0x00265398): move state 3 back to
/// 2, allocate and initialise the online event (kind 0xf7, vtable 0x4812b0) and its 12-byte list
/// node, splice the node into `LobbyMan->mEventList` and return the list head word in `v0`.
pub fn setup_man_host_recv_cancel(c: &mut Cpu, this: u32) -> R<u64> {
    if c.lw(this) == 3 {
        c.sw(this.wrapping_add(SETUP_STATE), 2);
    }
    let lobby = c.lw(gp_signed(c, GP_LOBBY_MANAGER));
    let list = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_LIST));
    let event = call_lanes(
        c,
        EA_MEM_ALLOC_NAMED,
        &[EVENT_SIZE as u64, EVENT_TAG as u64, MEM_FLAGS as u64, 0],
    )?;
    let event_lo = event as u32;
    c.sw(event_lo, EVENT_KIND_OPPONENT_UNCONFIRM as u64);
    c.sw(event_lo.wrapping_add(4), EVENT_VTABLE as u64);
    let node = call_lanes(
        c,
        EA_MEM_ALLOC_NAMED,
        &[NODE_SIZE as u64, NODE_TAG as u64, MEM_FLAGS as u64, 0],
    )?;
    let node_lo = node as u32;
    if sx(node_lo.wrapping_add(8)) != 0 {
        c.sw(node_lo.wrapping_add(8), event);
    }
    let list_lo = list as u32;
    c.sw(node_lo, list);
    let next = c.lw(list_lo.wrapping_add(4));
    c.sw(node_lo.wrapping_add(4), next);
    let tail = c.lw(list_lo.wrapping_add(4)) as u32;
    c.sw(tail, node);
    c.sw(list_lo.wrapping_add(4), node);
    Ok(list)
}

/// `void cSetupMan_lockBragging(cSetupMan* self)` (0x00265688): advance the host state
/// (5..7 -> 9, 8 -> 10), pick the message code (10 host / 11 client), build the 20-byte
/// `{code, mState, -1}` message and send it; returns `cSetupMan_SendPacket`'s whole `v0`.
pub fn c_setup_man_send_brag_msg10(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let code: u64;
    let state: u64;
    let is_host = c.lw(this.wrapping_add(SETUP_IS_HOST));
    if is_host == 0 {
        code = 11;
        state = c.lw(this);
    } else {
        code = 10;
        let st = c.lw(this) as i64;
        if st < 5 {
            state = st as u64;
        } else if st < 8 {
            c.sw(this, 9);
            state = c.lw(this);
        } else if st == 8 {
            c.sw(this, 10);
            state = c.lw(this);
        } else {
            state = st as u64;
        }
    }
    lend(c, 0x30, |c, frame| {
        c.sw(frame, code);
        c.sw(frame.wrapping_add(4), state);
        c.sw(frame.wrapping_add(8), u64::MAX);
        call_lanes(c, CSETUPMAN_SEND_PACKET, &[this_full, sx(frame), 0x14])
    })
}

/// `void cSetupMan_unlockBragging(cSetupMan* self)` (0x00265700): ignore state 12, move the
/// host state 9 back to 7, pick code 12 (host) or 13 (client), send `{code, mState, -1}` and
/// return the old body's final `v0` (12 in state 12, else `cSetupMan_SendPacket`'s whole `v0`).
pub fn c_setup_man_send_brag_msg12(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let state = c.lw(this);
    if state == 0xc {
        return Ok(0xc);
    }
    let is_host = c.lw(this.wrapping_add(SETUP_IS_HOST));
    let code: u64;
    if is_host == 0 {
        code = 13;
    } else {
        code = 12;
        if state == 9 {
            c.sw(this, 7);
        }
    }
    let state_now = c.lw(this);
    lend(c, 0x30, |c, frame| {
        c.sw(frame, code);
        c.sw(frame.wrapping_add(4), state_now);
        c.sw(frame.wrapping_add(8), u64::MAX);
        call_lanes(c, CSETUPMAN_SEND_PACKET, &[this_full, sx(frame), 0x14])
    })
}

// --- Shared-login manager. -------------------------------------------------------------------

/// `void cSharedLoginMan_destroyInstance(void)` (0x002658b8): if the singleton at `gp+0x2e0`
/// exists, call its deleting destructor with flags 3 and clear the pointer. Leaves `v0` as the
/// destructor's answer (or untouched when there is no singleton).
pub fn c_shared_login_man_destroy(c: &mut Cpu) -> R<()> {
    let man = c.lw(gp(c, GP_SHARED_LOGIN_MANAGER));
    if man != 0 {
        call_lanes(c, CSHARED_LOGIN_DTOR, &[man, 3])?;
        c.sw(gp(c, GP_SHARED_LOGIN_MANAGER), 0);
    }
    Ok(())
}

/// `cSharedLoginMan::~cSharedLoginMan(self, flags)` (0x00265908): shut the manager down, then
/// delete `self` when bit 0 of `flags` is set. Leaves `v0` as the last callee's answer.
pub fn shared_login_man_dtor(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    call_lanes(c, CSHARED_LOGIN_SHUTDOWN, &[this_full, flags])?;
    if flags & 1 != 0 {
        call_lanes(c, OPERATOR_DELETE, &[this_full])?;
    }
    Ok(())
}

/// `void cSharedLoginMan_init(cSharedLoginMan* self)` (0x00265950): reset the manager and the
/// login/card globals, hand the callback table to `slogin_init`, clear the directory name buffer
/// and create the memory-card object; stores its answer at `gp+0x2e8` and returns its whole `v0`.
pub fn c_shared_login_man_init(c: &mut Cpu, this: u32) -> R<u64> {
    c.sw(this, 1);
    c.sw(this.wrapping_add(LOGIN_ERROR), 0);
    c.sw(gp(c, GP_LOGIN_STATE), 0);
    c.sw(gp(c, GP_SLOGIN_INIT_PARAMS), SLOGIN_CALLBACK_TABLE as u64);
    let params = gp(c, GP_SLOGIN_INIT_PARAMS);
    c.sw(gp(c, GP_CARD_OP), 0);
    c.sw(gp(c, GP_CARD_DEVICE), 0);
    c.sw(gp(c, GP_CARD_RETRY), 0);
    c.sw(gp(c, GP_SLOGIN_INIT_LEN), 0);
    call_lanes(c, SLOGIN_INIT, &[sx(params)])?;
    call_lanes(c, EA_MEM_SET, &[sx(DIR_ENTRY_NAME), 0, 0x40])?;
    let card = call_lanes(c, PS2_MEMCARD_CREATE, &[])?;
    c.sw(gp(c, GP_MEMCARD), card);
    Ok(card)
}

/// `void cSharedLoginMan_shutdown(cSharedLoginMan* self)` (0x002659c0): clear the state word,
/// shut the login library down and destroy the memory-card object; returns its whole `v0`.
pub fn shared_login_man_shutdown(c: &mut Cpu, this_full: u64) -> R<u64> {
    c.sw(this_full as u32, 0);
    call_lanes(c, SLOGIN_SHUTDOWN, &[this_full])?;
    let card = c.lw(gp(c, GP_MEMCARD));
    call_lanes(c, PS2_MEMCARD_DESTROY, &[card])
}

/// `void cSharedLoginMan_recheckCard()` (0x002659e8): if the card's slot-11 `IsBusy` is zero,
/// call slot-5 `CheckDevice` with `MemCardDevice` (`gp+0x2ec`). Re-reads the card pointer and
/// device after the first call. Returns the last callee's whole `v0`.
pub fn cshared_login_man_request_card_info_if_idle(c: &mut Cpu) -> R<u64> {
    let card = c.lw(gp(c, GP_MEMCARD));
    let busy = vcall(c, card as u32, 0, VSLOT_IS_BUSY, &[card as u32])?;
    if busy != 0 {
        return Ok(busy);
    }
    let card2 = c.lw(gp(c, GP_MEMCARD));
    let device = c.lw(gp(c, GP_CARD_DEVICE));
    vcall(
        c,
        card2 as u32,
        0,
        VSLOT_CHECK_DEVICE,
        &[device as u32, card2 as u32],
    )
}

/// `int cSharedLoginMan_getCardFreeSpace()` (0x00265a38): return the card's slot-20
/// `GetFreeSpace()` answer (whole register).
pub fn c_shared_login_man_card_slot20(c: &mut Cpu) -> R<u64> {
    let card = c.lw(gp(c, GP_MEMCARD));
    vcall(c, card as u32, 0, VSLOT_GET_FREE_SPACE, &[card as u32])
}

/// `bool cSharedLoginMan_isCardUnformatted()` (0x00265cb0): true when the card's slot-53
/// `IsAvailable1` is nonzero and slot-55 `IsFormatted` is zero. Re-reads the card pointer after
/// the first call. Returns the old body's final `v0` (0 when unavailable, else the whole
/// formatted answer XOR 1).
pub fn c_shared_login_man_is_card_unformatted(c: &mut Cpu) -> R<u64> {
    let card = c.lw(gp(c, GP_MEMCARD));
    let available = vcall(c, card as u32, 0, VSLOT_IS_AVAILABLE1, &[card as u32])?;
    let card2 = c.lw(gp(c, GP_MEMCARD));
    if available == 0 {
        return Ok(0);
    }
    let formatted = vcall(c, card2 as u32, 0, VSLOT_IS_FORMATTED, &[card2 as u32])?;
    Ok(formatted ^ 1)
}

/// `void cSharedLoginMan_clearCardChanged()` (0x00265d08): call the card's slot-47
/// `ClearCardChanged` and return its whole `v0`.
pub fn c_shared_login_man_card_slot47(c: &mut Cpu) -> R<u64> {
    let card = c.lw(gp(c, GP_MEMCARD));
    vcall(c, card as u32, 0, VSLOT_CLEAR_CARD_CHANGED, &[card as u32])
}

/// `int cSharedLoginMan_hasCardChanged()` (0x00265d38): call the card's slot-63 `CardChanged`
/// and return its whole `v0`.
pub fn c_shared_login_man_card_slot63(c: &mut Cpu) -> R<u64> {
    let card = c.lw(gp(c, GP_MEMCARD));
    vcall(c, card as u32, 0, VSLOT_CARD_CHANGED, &[card as u32])
}

/// `bool cSharedLoginMan_isCardMissing()` (0x00265d68): the card's slot-53 `IsAvailable1`,
/// inverted (whole 64-bit XOR 1).
pub fn c_shared_login_man_is_card_missing(c: &mut Cpu) -> R<u64> {
    let card = c.lw(gp(c, GP_MEMCARD));
    let available = vcall(c, card as u32, 0, VSLOT_IS_AVAILABLE1, &[card as u32])?;
    Ok(available ^ 1)
}

/// `void cSharedLoginMan_startReadAccount()` (0x00265d98): clear the error word and card flags,
/// zero the 36-byte account record, start the card read and set state 3. Returns the load
/// callee's whole `v0`.
pub fn cshared_login_man_do_load(c: &mut Cpu, this: u32) -> R<u64> {
    c.sw(this.wrapping_add(LOGIN_ERROR), 0);
    c.sw(gp(c, GP_CARD_OP), 0);
    call_lanes(c, EA_MEM_SET, &[sx(ACCOUNT_DATA), 0, 0x24])?;
    let v = call_lanes(c, SLOGIN_LOAD, &[sx(ACCOUNT_DATA)])?;
    c.sw(this, 3);
    Ok(v)
}

/// `void cSharedLoginMan_startSaveAccount()` (0x00265e40): clear the error word and card flags,
/// start saving the account record and set state 7. Returns the save callee's whole `v0`.
pub fn shared_login_man_do_update(c: &mut Cpu, this: u32) -> R<u64> {
    c.sw(this.wrapping_add(LOGIN_ERROR), 0);
    c.sw(gp(c, GP_CARD_OP), 0);
    let v = call_lanes(c, SLOGIN_SAVE_ACCOUNT, &[sx(ACCOUNT_DATA)])?;
    c.sw(this, 7);
    Ok(v)
}

/// `void cSharedLoginMan_startCreateAccount()` (0x00265e80): clear the error word and card
/// flags, start creating the account from the icon data and the account record, and set state
/// 0xb. Returns the create callee's whole `v0`.
pub fn shared_login_man_do_create(c: &mut Cpu, this: u32) -> R<u64> {
    c.sw(this.wrapping_add(LOGIN_ERROR), 0);
    c.sw(gp(c, GP_CARD_OP), 0);
    let v = call_lanes(
        c,
        SLOGIN_CREATE_ACCOUNT,
        &[sx(ACCOUNT_ICON_DATA), sx(ACCOUNT_DATA)],
    )?;
    c.sw(this, 0xb);
    Ok(v)
}

/// `void cSharedLoginMan_func_00265EC8()` (0x00265ec8): clear the error word and card flags,
/// start the delete operation (no arguments) and set state 0xf. Returns the delete callee's
/// whole `v0`.
pub fn shared_login_do_delete(c: &mut Cpu, this_full: u64) -> R<u64> {
    c.sw((this_full as u32).wrapping_add(LOGIN_ERROR), 0);
    c.sw(gp(c, GP_CARD_OP), 0);
    let v = call_lanes(c, SLOGIN_DELETE_ACCOUNT, &[this_full])?;
    c.sw(this_full as u32, 0xf);
    Ok(v)
}

/// `void cSharedLoginMan_startFormat()` (0x00265f00): clear the error word and card flags and
/// set state 0x13; returns 0x13 in `v0`.
pub fn c_shared_login_man_do_finish(c: &mut Cpu, this: u32) -> u64 {
    c.sw(this.wrapping_add(LOGIN_ERROR), 0);
    c.sw(gp(c, GP_CARD_OP), 0);
    c.sw(this, 0x13);
    0x13
}

/// `void sharedlogin_setAccountName(const char* name)` (0x00265f18): clear the 17-byte account
/// name field and copy `name` into it; returns `strcpy`'s whole `v0`.
pub fn c_shared_login_man_set_account_name(c: &mut Cpu, name_full: u64) -> R<u64> {
    call_lanes(c, EA_MEM_SET, &[sx(ACCOUNT_DATA), 0, 0x11])?;
    call_lanes(c, LIBC_STRCPY, &[sx(ACCOUNT_DATA), name_full])
}

/// `void sharedlogin_setAccountPassword(const char* name)` (0x00265f68): clear the 17-byte
/// password field and copy `name` into it; returns `strcpy`'s whole `v0`.
pub fn c_shared_login_man_set_account_password(c: &mut Cpu, name_full: u64) -> R<u64> {
    call_lanes(c, EA_MEM_SET, &[sx(ACCOUNT_PASSWORD), 0, 0x11])?;
    call_lanes(c, LIBC_STRCPY, &[sx(ACCOUNT_PASSWORD), name_full])
}

/// `void sharedlogin_cardGetDir(const char* pattern, int code)` (0x00265fb8): decode `code`
/// into the discarded 2-byte port-slot record, clear the 0x40-byte directory-entry name buffer,
/// start the directory listing with `pattern` and set the login state word to 2; returns 2 in
/// `v0`.
pub fn c_shared_login_man_mc_list_dir(c: &mut Cpu, pattern_full: u64, code_full: u64) -> R<u64> {
    lend(c, 0x30, |c, frame| {
        call_lanes(c, SLOGIN_MC_GET_PORT_SLOT, &[code_full, sx(frame)])
    })?;
    call_lanes(c, EA_MEM_SET, &[sx(DIR_ENTRY_NAME), 0, 0x40])?;
    let card = c.lw(gp(c, GP_MEMCARD));
    call_lanes(c, PS2_MEMCARD_REQUEST_LIST_DIR, &[card, pattern_full])?;
    c.sw(gp(c, GP_LOGIN_STATE), 2);
    Ok(2)
}

/// `void cSharedLoginMan_McCb_State09(int code)` (0x00266010): decode `code` into a discarded
/// stack record and set the login state word to 9; returns the decode callee's whole `v0`.
pub fn shared_login_man_mc_cb_state09(c: &mut Cpu, code_full: u64) -> R<u64> {
    let v = lend(c, 0x20, |c, frame| {
        call_lanes(c, SLOGIN_MC_GET_PORT_SLOT, &[code_full, sx(frame)])
    })?;
    c.sw(gp(c, GP_LOGIN_STATE), 9);
    Ok(v)
}

/// `void cSharedLoginMan_McCb_State0A(int code)` (0x00266038): decode `code` into a discarded
/// stack record and set the login state word to 0xa; returns the decode callee's whole `v0`.
pub fn shared_login_man_mc_cb_state0a(c: &mut Cpu, code_full: u64) -> R<u64> {
    let v = lend(c, 0x20, |c, frame| {
        call_lanes(c, SLOGIN_MC_GET_PORT_SLOT, &[code_full, sx(frame)])
    })?;
    c.sw(gp(c, GP_LOGIN_STATE), 0xa);
    Ok(v)
}

/// `void cSharedLoginMan_McCb_State03(int code)` (0x002660a0): decode `code` into a discarded
/// stack record and set the login state word to 3; returns the decode callee's whole `v0`.
pub fn shared_login_man_mc_cb_state03(c: &mut Cpu, code_full: u64) -> R<u64> {
    let v = lend(c, 0x20, |c, frame| {
        call_lanes(c, SLOGIN_MC_GET_PORT_SLOT, &[code_full, sx(frame)])
    })?;
    c.sw(gp(c, GP_LOGIN_STATE), 3);
    Ok(v)
}

/// `void sharedlogin_cardCloseFile(void)` (0x00266148): request closing the card file on the
/// manager at `gp+0x2e8` and set the login state word to 8; returns 8 in `v0`.
pub fn c_shared_login_man_mc_close(c: &mut Cpu) -> R<u64> {
    let card = c.lw(gp(c, GP_MEMCARD));
    call_lanes(c, PS2_MEMCARD_REQUEST_CLOSE, &[card])?;
    c.sw(gp(c, GP_LOGIN_STATE), 8);
    Ok(8)
}

/// The port byte that `SLoginMc_GetPortSlot` writes for the unit code (`code / 4` below 8).
fn port_of(code: u64) -> u8 {
    if code < 8 { (code >> 2) as u8 } else { 0 }
}

/// `void cSharedLoginMan_McGetInfo(int code)` (0x266060): ask the card for its info on the port
/// of `code` and set the login state word to 1. Returns 1 in `v0`.
pub fn c_shared_login_man_mc_get_info(c: &mut Cpu, code_full: u64) -> R<u64> {
    lend(c, 0x20, |c, frame| {
        call_lanes(c, SLOGIN_MC_GET_PORT_SLOT, &[code_full, sx(frame)])
    })?;
    let port = u32::from(port_of(code_full));
    c.sw(gp(c, GP_CARD_RETRY), 9);
    c.sw(gp(c, GP_MEMCARD_DEVICE), u64::from(port));
    let card = c.lw(gp(c, GP_MEMCARD));
    call_lanes(c, PS2_MEMCARD_REQUEST_GET_INFO, &[card, u64::from(port)])?;
    c.sw(gp(c, GP_LOGIN_STATE), 1);
    Ok(1)
}

/// The card request of `McOpen`, `McMkdir` and `McDeleteFile` on a path that Rust built: the
/// port-slot lend, the path lent at the old frame's `sp+0x10` (with room for all of it), the
/// request and the login state.
fn mc_path_request(
    c: &mut Cpu,
    code_full: u64,
    frame_size: u32,
    path: impl FnOnce(&mut Cpu) -> Vec<u8>,
    request: u32,
    extra: Option<u64>,
    state: u32,
) -> R<u64> {
    const PATH_AT: u32 = 0x10;
    lend(c, frame_size, |c, frame| {
        call_lanes(c, SLOGIN_MC_GET_PORT_SLOT, &[code_full, sx(frame)])
    })?;
    let text = path(c);
    let size = frame_size.max(PATH_AT + text.len() as u32 + 1);
    let card = c.lw(gp(c, GP_MEMCARD));
    lend(c, size, |c, frame| {
        let buffer = frame.wrapping_add(PATH_AT);
        write_text(c, buffer, &text);
        let mut lanes = vec![card, sx(buffer)];
        lanes.extend(extra);
        call_lanes(c, request, &lanes)
    })?;
    c.sw(gp(c, GP_LOGIN_STATE), state.into());
    Ok(state.into())
}

/// `void cSharedLoginMan_McOpen(const char* dir, const char* file, int code, int mode)`
/// (0x2660c8): open `dir/file` on the card with `mode`; login state 4. Returns 4 in `v0`.
pub fn c_shared_login_man_mc_open(
    c: &mut Cpu,
    dir_full: u64,
    file_full: u64,
    code_full: u64,
    mode_full: u64,
) -> R<u64> {
    mc_path_request(
        c,
        code_full,
        0xb0,
        |c| {
            let mut path = guest_text(c, dir_full as u32);
            path.push(b'/');
            path.extend(guest_text(c, file_full as u32));
            path
        },
        PS2_MEMCARD_REQUEST_OPEN,
        Some(mode_full),
        4,
    )
}

/// `void cSharedLoginMan_McMkdir(const char* name, int mode, int code)` (0x266170): make the
/// directory `name` on the card; login state 0xb. Returns 0xb in `v0`.
pub fn c_shared_login_man_mc_mkdir(
    c: &mut Cpu,
    name_full: u64,
    mode_full: u64,
    code_full: u64,
) -> R<u64> {
    mc_path_request(
        c,
        code_full,
        0xa0,
        |c| guest_text(c, name_full as u32),
        PS2_MEMCARD_REQUEST_MKDIR,
        Some(mode_full),
        0xb,
    )
}

/// `void cSharedLoginMan_McDeleteFile(const char* dir, const char* file, int code)` (0x2661d8):
/// delete `dir/file` on the card; login state 0xc. Returns 0xc in `v0`.
pub fn c_shared_login_man_mc_delete_file(
    c: &mut Cpu,
    dir_full: u64,
    file_full: u64,
    code_full: u64,
) -> R<u64> {
    mc_path_request(
        c,
        code_full,
        0x90,
        |c| {
            let mut path = guest_text(c, dir_full as u32);
            path.push(b'/');
            path.extend(guest_text(c, file_full as u32));
            path
        },
        PS2_MEMCARD_REQUEST_DELETE,
        None,
        0xc,
    )
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_setup_man_pop_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_pop_packet(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_setup_man_flush_send_queue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_flush_send_queue(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_csetup_man_send_hello(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = csetup_man_send_hello(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_setup_man_set_local_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_set_local_character(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_csetup_man_set_remote_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = csetup_man_set_remote_character(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_csetup_man_cancel_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = csetup_man_cancel_character(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_setup_man_host_recv_cancel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = setup_man_host_recv_cancel(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_setup_man_send_brag_msg10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_send_brag_msg10(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_setup_man_send_brag_msg12(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_send_brag_msg12(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_destroy(c);
    done_void(c, ra, r);
}

fn a_shared_login_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_shared_login_man_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_init(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_shared_login_man_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_man_shutdown(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_cshared_login_man_request_card_info_if_idle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cshared_login_man_request_card_info_if_idle(c);
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_card_slot20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_card_slot20(c);
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_is_card_unformatted(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_is_card_unformatted(c);
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_card_slot47(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_card_slot47(c);
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_card_slot63(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_card_slot63(c);
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_is_card_missing(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_is_card_missing(c);
    done_u64(c, ra, r);
}

fn a_cshared_login_man_do_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cshared_login_man_do_load(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_shared_login_man_do_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_man_do_update(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_shared_login_man_do_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_man_do_create(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_shared_login_do_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_do_delete(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_do_finish(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_shared_login_man_do_finish(c, arg(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_c_shared_login_man_set_account_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_set_account_name(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_set_account_password(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_set_account_password(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_mc_list_dir(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_mc_list_dir(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_shared_login_man_mc_cb_state09(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_man_mc_cb_state09(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_shared_login_man_mc_cb_state0a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_man_mc_cb_state0a(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_shared_login_man_mc_cb_state03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shared_login_man_mc_cb_state03(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_mc_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_mc_close(c);
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_mc_get_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_mc_get_info(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_mc_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_mc_open(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_mc_mkdir(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_mc_mkdir(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_mc_delete_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_mc_delete_file(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_6060,
        a_c_shared_login_man_mc_get_info,
        "cSharedLoginMan_McGetInfo",
    ),
    (
        0x0026_60c8,
        a_c_shared_login_man_mc_open,
        "cSharedLoginMan_McOpen",
    ),
    (
        0x0026_6170,
        a_c_shared_login_man_mc_mkdir,
        "cSharedLoginMan_McMkdir",
    ),
    (
        0x0026_61d8,
        a_c_shared_login_man_mc_delete_file,
        "cSharedLoginMan_McDeleteFile",
    ),
    (0x0026_49b0, a_c_setup_man_pop_packet, "cSetupMan_PopPacket"),
    (
        0x0026_4b20,
        a_c_setup_man_flush_send_queue,
        "cSetupMan_FlushSendQueue",
    ),
    (0x0026_4cb8, a_csetup_man_send_hello, "cSetupMan_SendHello"),
    (
        0x0026_4cf0,
        a_c_setup_man_set_local_character,
        "cSetupMan_SetLocalCharacter",
    ),
    (
        0x0026_4d80,
        a_csetup_man_set_remote_character,
        "cSetupMan_SetRemoteCharacter",
    ),
    (
        0x0026_5140,
        a_csetup_man_cancel_character,
        "cSetupMan_CancelCharacter",
    ),
    (
        0x0026_5398,
        a_setup_man_host_recv_cancel,
        "cSetupMan_HostRecvCancel",
    ),
    (
        0x0026_5688,
        a_c_setup_man_send_brag_msg10,
        "cSetupMan_SendBragMsg10",
    ),
    (
        0x0026_5700,
        a_c_setup_man_send_brag_msg12,
        "cSetupMan_SendBragMsg12",
    ),
    (
        0x0026_58b8,
        a_c_shared_login_man_destroy,
        "cSharedLoginMan_Destroy",
    ),
    (0x0026_5908, a_shared_login_man_dtor, "cSharedLoginMan_dtor"),
    (
        0x0026_5950,
        a_c_shared_login_man_init,
        "cSharedLoginMan_Init",
    ),
    (
        0x0026_59c0,
        a_shared_login_man_shutdown,
        "cSharedLoginMan_Shutdown",
    ),
    (
        0x0026_59e8,
        a_cshared_login_man_request_card_info_if_idle,
        "cSharedLoginMan_RequestCardInfoIfIdle",
    ),
    (
        0x0026_5a38,
        a_c_shared_login_man_card_slot20,
        "cSharedLoginMan_CardSlot20",
    ),
    (
        0x0026_5cb0,
        a_c_shared_login_man_is_card_unformatted,
        "cSharedLoginMan_IsCardUnformatted",
    ),
    (
        0x0026_5d08,
        a_c_shared_login_man_card_slot47,
        "cSharedLoginMan_CardSlot47",
    ),
    (
        0x0026_5d38,
        a_c_shared_login_man_card_slot63,
        "cSharedLoginMan_CardSlot63",
    ),
    (
        0x0026_5d68,
        a_c_shared_login_man_is_card_missing,
        "cSharedLoginMan_IsCardMissing",
    ),
    (
        0x0026_5d98,
        a_cshared_login_man_do_load,
        "cSharedLoginMan_DoLoad",
    ),
    (
        0x0026_5e40,
        a_shared_login_man_do_update,
        "cSharedLoginMan_DoUpdate",
    ),
    (
        0x0026_5e80,
        a_shared_login_man_do_create,
        "cSharedLoginMan_DoCreate",
    ),
    (
        0x0026_5ec8,
        a_shared_login_do_delete,
        "cSharedLoginMan_DoDelete",
    ),
    (
        0x0026_5f00,
        a_c_shared_login_man_do_finish,
        "cSharedLoginMan_DoFinish",
    ),
    (
        0x0026_5f18,
        a_c_shared_login_man_set_account_name,
        "cSharedLoginMan_SetAccountName",
    ),
    (
        0x0026_5f68,
        a_c_shared_login_man_set_account_password,
        "cSharedLoginMan_SetAccountPassword",
    ),
    (
        0x0026_5fb8,
        a_c_shared_login_man_mc_list_dir,
        "cSharedLoginMan_McListDir",
    ),
    (
        0x0026_6010,
        a_shared_login_man_mc_cb_state09,
        "cSharedLoginMan_McCb_State09",
    ),
    (
        0x0026_6038,
        a_shared_login_man_mc_cb_state0a,
        "cSharedLoginMan_McCb_State0A",
    ),
    (
        0x0026_60a0,
        a_shared_login_man_mc_cb_state03,
        "cSharedLoginMan_McCb_State03",
    ),
    (
        0x0026_6148,
        a_c_shared_login_man_mc_close,
        "cSharedLoginMan_McClose",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_4`).
    const GATE: u32 = DATA + 0x2a80;
    const MAGIC: u32 = 0x5e21_0039;

    // Script/counter/result words: DATA + 0x10000 .. 0x11000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10040;
    const CFG_SEND_SCRIPT: u32 = 0x000; // 32 u64 entries
    const CFG_SEND_CNT: u32 = 0x100; // u32
    const CFG_SEND_PACKET: u32 = 0x108; // u64
    const CFG_IS_BUSY: u32 = 0x110;
    const CFG_CHECK_DEVICE: u32 = 0x118;
    const CFG_FREE_SPACE: u32 = 0x120;
    const CFG_CLEAR_CHANGED: u32 = 0x128;
    const CFG_AVAILABLE: u32 = 0x130;
    const CFG_FORMATTED: u32 = 0x138;
    const CFG_CHANGED: u32 = 0x140;
    const CFG_PORTSLOT: u32 = 0x148;
    const CFG_LOAD: u32 = 0x150;
    const CFG_SAVE: u32 = 0x158;
    const CFG_CREATE_ACC: u32 = 0x160;
    const CFG_DEL_ACC: u32 = 0x168;
    const CFG_STRCPY: u32 = 0x170;
    const CFG_SUBMIT_PLAYER: u32 = 0x178;
    const CFG_SUBMIT_NET: u32 = 0x180;
    const CFG_SEND_CHAR: u32 = 0x188;
    const CFG_DELETE: u32 = 0x190;
    const CFG_DTOR: u32 = 0x198;
    const CFG_SHUTDOWN: u32 = 0x1a0;
    const CFG_CREATE_CARD: u32 = 0x1a8;
    const CFG_DESTROY_CARD: u32 = 0x1b0;
    const CFG_BE: u32 = 0x1b8;
    const CFG_IFACE_PLAYER: u32 = 0x1c0;
    const CFG_IFACE_NET: u32 = 0x1c8;
    const CFG_RELOAD_CARD: u32 = 0x1d0; // u32
    const CFG_SPLIT: u32 = 0x1d8; // u32

    // Fixture objects: DATA + 0x18000 .. 0x30000.
    const SETUP: u32 = DATA + 0x18000;
    const PACKET: u32 = DATA + 0x19000;
    const JOURNAL: u32 = DATA + 0x19800;
    const CARD: u32 = DATA + 0x20000;
    const CARD2: u32 = DATA + 0x20200;
    const CARD_VT: u32 = DATA + 0x21000;
    const CARD_VT2: u32 = DATA + 0x21200;
    const LOBBY: u32 = DATA + 0x22000;
    const LIST: u32 = DATA + 0x22200;
    const IFACE_PLAYER: u32 = DATA + 0x23000;
    const IFACE_NET: u32 = DATA + 0x23040;
    const PVT: u32 = DATA + 0x23200;
    const NVT: u32 = DATA + 0x23240;
    const APP: u32 = DATA + 0x24000;
    const BE: u32 = DATA + 0x24100;
    const EVENT: u32 = DATA + 0x25000;
    const NODE: u32 = DATA + 0x25040;
    const ATTR: u32 = DATA + 0x26000;
    const NAME: u32 = DATA + 0x26100;
    const DST: u32 = DATA + 0x26200;
    const PATTERN: u32 = DATA + 0x26300;

    const REAL_SUBMIT_PLAYER: u32 = 0x0014_59b8;
    const REAL_SUBMIT_NET: u32 = 0x0014_e130;
    const REAL_IS_BUSY: u32 = 0x002c_5140;
    const REAL_CHECK_DEVICE: u32 = 0x002c_4480;
    const REAL_GET_FREE_SPACE: u32 = 0x002c_5338;
    const REAL_CLEAR_CARD_CHANGED: u32 = 0x002c_44e0;
    const REAL_IS_AVAILABLE1: u32 = 0x002d_3810;
    const REAL_IS_FORMATTED: u32 = 0x002d_38f0;
    const REAL_CARD_CHANGED: u32 = 0x002d_3930;

    fn gpo(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn hi_lo(hi: u32, lo: u32) -> u64 {
        ((hi as u64) << 32) | lo as u64
    }

    /// Model a caller-saved callee: the fakes clear a0..a3 so stale argument lanes do not
    /// leak into the next call's log (only explicit argument preparations remain).
    fn zero_args(c: &mut Cpu) {
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        zero_args(c);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        zero_args(c);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_cfg64(c: &mut Cpu, off: u32) {
        let v = cfg64(c, off);
        answer64(c, v);
    }

    /// Fill a `cMemCard` vtable slot with a real implementation address and a `this` delta.
    fn set_vslot(c: &mut Cpu, vt: u32, slot: u32, delta: i16, target: u32) {
        let at = vt + 8 * slot;
        put16(c, at, delta as u16);
        put32(c, at + 4, target);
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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_receive_packets s07 OVERRIDE_00264A58 f_00264a58__generated |c| {
            answer(c, 0);
        };
        fake_memcpy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            answer(c, 0);
        };
        fake_free_packet s07 OVERRIDE_00264990 f_00264990__generated |c| {
            answer(c, 0);
        };
        fake_channel_send s06 OVERRIDE_00255E00 f_00255e00__generated |c| {
            let n = c.bus.read32(CFG + CFG_SEND_CNT);
            c.bus.write32(CFG + CFG_SEND_CNT, n.wrapping_add(1));
            let v = c.bus.read64(CFG + CFG_SEND_SCRIPT + 8 * (n % 32));
            answer64(c, v);
        };
        fake_send_packet s07 OVERRIDE_00264BE8 f_00264be8__generated |c| {
            let src = c.g[A1][0] as u32;
            for i in 0..0x14u32 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(JOURNAL.wrapping_add(i), b);
            }
            answer_cfg64(c, CFG_SEND_PACKET);
        };
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            answer_cfg64(c, CFG_BE);
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            match c.g[A1][0] as u32 {
                1 => answer_cfg64(c, CFG_IFACE_PLAYER),
                7 => answer_cfg64(c, CFG_IFACE_NET),
                _ => answer(c, 0),
            }
        };
        fake_set_char_id s01 OVERRIDE_00147448 f_00147448__generated |c| {
            let ch = c.g[A2][0] as u8;
            c.bus.write8(JOURNAL + 0x40, ch);
            answer(c, 0);
        };
        fake_submit_player s01 OVERRIDE_001459B8 f_001459b8__generated |c| {
            answer_cfg64(c, CFG_SUBMIT_PLAYER);
        };
        fake_submit_net s01 OVERRIDE_0014E130 f_0014e130__generated |c| {
            answer_cfg64(c, CFG_SUBMIT_NET);
        };
        fake_send_char_msg s07 OVERRIDE_00264E50 f_00264e50__generated |c| {
            answer_cfg64(c, CFG_SEND_CHAR);
        };
        fake_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let size = c.g[A0][0] as u32;
            let p = if size == EVENT_SIZE {
                EVENT
            } else if size == NODE_SIZE {
                NODE
            } else {
                DATA + 0x26080
            };
            answer(c, p);
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer_cfg64(c, CFG_DELETE);
        };
        fake_dtor s07 OVERRIDE_00265908 f_00265908__generated |c| {
            answer_cfg64(c, CFG_DTOR);
        };
        fake_shutdown s07 OVERRIDE_002659C0 f_002659c0__generated |c| {
            answer_cfg64(c, CFG_SHUTDOWN);
        };
        fake_slogin_init s14 OVERRIDE_003F7EE0 f_003f7ee0__generated |c| {
            answer(c, 0);
        };
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = (c.g[A2][0] as u32).min(0x100);
            for i in 0..n {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, 0);
        };
        fake_create_card s08 OVERRIDE_002C22C8 f_002c22c8__generated |c| {
            answer_cfg64(c, CFG_CREATE_CARD);
        };
        fake_slogin_shutdown s14 OVERRIDE_003F7F18 f_003f7f18__generated |c| {
            answer(c, 0);
        };
        fake_destroy_card s08 OVERRIDE_002C2300 f_002c2300__generated |c| {
            answer_cfg64(c, CFG_DESTROY_CARD);
        };
        fake_is_busy s08 OVERRIDE_002C5140 f_002c5140__generated |c| {
            let v = cfg64(c, CFG_IS_BUSY);
            let reload = c.bus.read32(CFG + CFG_RELOAD_CARD);
            if reload != 0 {
                let gp_addr = c.g[GP][0] as u32;
                c.bus.write32(gp_addr.wrapping_add(GP_MEMCARD), reload);
            }
            answer64(c, v);
        };
        fake_check_device s08 OVERRIDE_002C4480 f_002c4480__generated |c| {
            answer_cfg64(c, CFG_CHECK_DEVICE);
        };
        fake_get_free_space s08 OVERRIDE_002C5338 f_002c5338__generated |c| {
            answer_cfg64(c, CFG_FREE_SPACE);
        };
        fake_clear_changed s08 OVERRIDE_002C44E0 f_002c44e0__generated |c| {
            answer_cfg64(c, CFG_CLEAR_CHANGED);
        };
        fake_available s09 OVERRIDE_002D3810 f_002d3810__generated |c| {
            let v = cfg64(c, CFG_AVAILABLE);
            let reload = c.bus.read32(CFG + CFG_RELOAD_CARD);
            if reload != 0 {
                let gp_addr = c.g[GP][0] as u32;
                c.bus.write32(gp_addr.wrapping_add(GP_MEMCARD), reload);
            }
            answer64(c, v);
        };
        fake_formatted s09 OVERRIDE_002D38F0 f_002d38f0__generated |c| {
            answer_cfg64(c, CFG_FORMATTED);
        };
        fake_changed s09 OVERRIDE_002D3930 f_002d3930__generated |c| {
            answer_cfg64(c, CFG_CHANGED);
        };
        fake_port_slot s14 OVERRIDE_003FA1D0 f_003fa1d0__generated |c| {
            if c.bus.read32(CFG + CFG_SPLIT) != 0 {
                // What the real call writes for a code below 8.
                let code = c.g[A0][0];
                let out = c.g[A1][0] as u32;
                c.bus.write8(out, (code >> 2) as u8);
                c.bus.write8(out + 1, (code & 3) as u8);
                return answer(c, 0);
            }
            answer_cfg64(c, CFG_PORTSLOT);
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            if c.bus.read32(CFG + CFG_SPLIT) != 0 {
                return fakes::fold(c, ssx3_ee::s15::f_00417828__generated);
            }
            answer(c, 0);
        };
        fake_load s14 OVERRIDE_003F8000 f_003f8000__generated |c| {
            answer_cfg64(c, CFG_LOAD);
        };
        fake_save s14 OVERRIDE_003F8048 f_003f8048__generated |c| {
            answer_cfg64(c, CFG_SAVE);
        };
        fake_create_acc s14 OVERRIDE_003F7F48 f_003f7f48__generated |c| {
            answer_cfg64(c, CFG_CREATE_ACC);
        };
        fake_delete_acc s14 OVERRIDE_003F80C0 f_003f80c0__generated |c| {
            answer_cfg64(c, CFG_DEL_ACC);
        };
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            while i < 0x40 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
            answer_cfg64(c, CFG_STRCPY);
        };
        fake_list_dir s08 OVERRIDE_002C6810 f_002c6810__generated |c| {
            answer(c, 0);
        };
        fake_request_close s08 OVERRIDE_002C6A08 f_002c6a08__generated |c| {
            answer(c, 0);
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
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..(0x200 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write64(JOURNAL, 0);
        c.bus.write64(JOURNAL + 0x40, 0);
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
            let mut r = base(c, seed, entry);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    fn run_leaf(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = base(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cSetupMan_PopPacket. -------------------------------------------------------------------
    // Branches: empty queue (0); non-empty with nonnegative tails 0/1/5/31/32/33/63/0x7fffffff and
    // negative multiples -32/-64 (the signed rounding branch, valid index 0); packet sizes 0, 3,
    // 4, 5, 10, 0x1004, 0x8004, 0xffff (negative and high-bit payload lengths); full 64-bit
    // incoming a0/a1 lanes forwarded to ReceivePackets, EA_MemCopy and FreePacket.

    wrapped!(old_pop_packet, ssx3_ee::s07::f_002649b0__generated);
    wrapped!(new_pop_packet, a_c_setup_man_pop_packet);

    #[test]
    fn c_setup_man_pop_packet_boundary() {
        run_calls(
            old_pop_packet,
            new_pop_packet,
            0x0026_49b0,
            96,
            &|c, r, seed| {
                fill(c, r, SETUP, 0x130 / 4);
                fill(c, r, PACKET, 0x100 / 4);
                let mode = seed / 6;
                if seed % 6 == 0 {
                    let w = match mode % 4 {
                        0 => 0u32,
                        1 => r.next_u32(),
                        2 => 0x8000_0000,
                        _ => 0xffff_ffff,
                    };
                    put32(c, SETUP + SETUP_READ_TAIL, w);
                    put32(c, SETUP + SETUP_READ_HEAD, w);
                } else {
                    let tails = [
                        0u32,
                        1,
                        5,
                        31,
                        32,
                        33,
                        63,
                        0x7fff_ffff,
                        (-32i32) as u32,
                        (-64i32) as u32,
                    ];
                    let tail = tails[(mode % tails.len() as u32) as usize];
                    let head = tail.wrapping_add(1);
                    put32(c, SETUP + SETUP_READ_TAIL, tail);
                    put32(c, SETUP + SETUP_READ_HEAD, head);
                    let idx = if (tail as i32) >= 0 {
                        tail % 32
                    } else {
                        // Negative multiples of 32 have old remainder 0.
                        0
                    };
                    let pkt = PACKET + 8 * (seed % 4);
                    put32(c, SETUP + SETUP_READ_QUEUE + 4 * idx, pkt);
                    let sizes = [0u16, 3, 4, 5, 10, 0x1004, 0x8004, 0xffff];
                    let sz = sizes[(mode % sizes.len() as u32) as usize];
                    c.bus.write16(pkt.wrapping_add(PACKET_SIZE), sz);
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = sx(SETUP) | hi;
                c.g[A1][0] = sx(DST) | hi;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSetupMan_FlushSendQueue. --------------------------------------------------------------
    // Branches: empty queue (returns head); tail < head normal queue with sent/drained, mid-loop
    // refusal and high-word-only nonzero send answers; tail >= head null-packet path reading
    // lhu(2) and freeing packet 0; negative tail -32 (signed rounding branch, valid index 0);
    // sign-extended head returned on empty/drained exits and 0 on refusal.

    wrapped!(old_flush_send_queue, ssx3_ee::s07::f_00264b20__generated);
    wrapped!(new_flush_send_queue, a_c_setup_man_flush_send_queue);

    const SENT_U64: [u64; 3] = [1, 1u64 << 32, 0x1234_5678_9abc_def0];

    #[test]
    fn c_setup_man_flush_send_queue_boundary() {
        run_calls(
            old_flush_send_queue,
            new_flush_send_queue,
            0x0026_4b20,
            80,
            &|c, r, seed| {
                fill(c, r, SETUP, 0x130 / 4);
                fill(c, r, PACKET, 0x100 / 4);
                put32(c, gpo(GP_COMM_SYSTEM), r.next_u32());
                let mode = seed % 8;
                match mode {
                    0 => {
                        let head = match (seed / 8) % 5 {
                            0 => 0u32,
                            1 => 5,
                            2 => 0x8000_0000,
                            3 => 0xffff_ffff,
                            _ => 0x7fff_ffff,
                        };
                        put32(c, SETUP + SETUP_WRITE_HEAD, head);
                        put32(c, SETUP + SETUP_WRITE_TAIL, head);
                    }
                    1 => {
                        put32(c, SETUP + SETUP_WRITE_HEAD, 2);
                        put32(c, SETUP + SETUP_WRITE_TAIL, 0);
                        put32(c, SETUP + SETUP_WRITE_QUEUE, PACKET);
                        c.bus.write16(PACKET + PACKET_SIZE, 9);
                        put64(c, CFG + CFG_SEND_SCRIPT, 0);
                    }
                    2 => {
                        put32(c, SETUP + SETUP_WRITE_HEAD, 2);
                        put32(c, SETUP + SETUP_WRITE_TAIL, 5);
                        put64(c, CFG + CFG_SEND_SCRIPT, SENT_U64[seed as usize % 3]);
                        put64(c, CFG + CFG_SEND_SCRIPT + 8, 0);
                    }
                    _ => {
                        let (tail, n) = match mode {
                            3 => (0u32, 2u32),
                            4 => (5u32, 3u32),
                            5 => (31u32, 4u32),
                            6 => ((-32i32) as u32, 1u32),
                            _ => (0u32, 4u32),
                        };
                        let n = n.min(4);
                        put32(c, SETUP + SETUP_WRITE_TAIL, tail);
                        put32(c, SETUP + SETUP_WRITE_HEAD, tail.wrapping_add(n));
                        for i in 0..n {
                            let t = tail.wrapping_add(i);
                            let idx = if (t as i32) >= 0 { t % 32 } else { 0 };
                            let pkt = PACKET + 0x10 * i;
                            put32(c, SETUP + SETUP_WRITE_QUEUE + 4 * idx, pkt);
                            c.bus.write16(pkt + PACKET_SIZE, (4 + 3 * i) as u16);
                            let sent = if mode == 4 && i + 1 == n {
                                0
                            } else if mode == 5 && i == 2 {
                                0
                            } else {
                                SENT_U64[((seed as usize) + i as usize) % 3]
                            };
                            put64(c, CFG + CFG_SEND_SCRIPT + 8 * i, sent);
                        }
                    }
                }
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = sx(SETUP) | hi;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSetupMan_SendHello. -------------------------------------------------------------------
    // Branches: none; the 20-byte {0x10, rank, 0} message is journaled from the stack buffer and
    // compared as RAM (rank varied), and the SendPacket answer (with high bits) is returned whole.

    wrapped!(old_send_hello, ssx3_ee::s07::f_00264cb8__generated);
    wrapped!(new_send_hello, a_csetup_man_send_hello);

    #[test]
    fn csetup_man_send_hello_boundary() {
        run_calls(
            old_send_hello,
            new_send_hello,
            0x0026_4cb8,
            16,
            &|c, r, seed| {
                fill(c, r, LOBBY, 0x200 / 4);
                put32(c, LOBBY + 0xb8, r.next_u32());
                put32(c, gpo(GP_LOBBY_MANAGER), LOBBY);
                put64(
                    c,
                    CFG + CFG_SEND_PACKET,
                    hi_lo(r.next_u32(), seed.wrapping_add(0x100)),
                );
                let hi = (r.next_u32() as u64) << 32;
                c.g[A0][0] = sx(SETUP) | hi;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSetupMan_SetLocalCharacter. -----------------------------------------------------------
    // Branches: none; BE singleton and interface answers carry high word noise so full-lane
    // setPlayerCharID forwarding (this, slot 0, charID low byte journaled) and the whole final
    // network-submit answer are checked; vtable deltas vary; MyCharacterID word is written.

    wrapped!(old_set_local_character, ssx3_ee::s07::f_00264cf0__generated);
    wrapped!(new_set_local_character, a_c_setup_man_set_local_character);

    #[test]
    fn c_setup_man_set_local_character_boundary() {
        run_calls(
            old_set_local_character,
            new_set_local_character,
            0x0026_4cf0,
            32,
            &|c, r, seed| {
                fill(c, r, APP, 0x100 / 4);
                fill(c, r, IFACE_PLAYER, 0x40 / 4);
                fill(c, r, IFACE_NET, 0x40 / 4);
                fill(c, r, PVT, 0x40 / 4);
                fill(c, r, NVT, 0x40 / 4);
                put32(c, APP + 0x78, BE);
                put32(c, gpo(GP_APP), APP);
                put32(c, IFACE_PLAYER + IFACE_VTABLE_OFF, PVT);
                put32(c, IFACE_NET + IFACE_VTABLE_OFF, NVT);
                let deltas = [0i16, 4, -4, 8];
                set_vslot(
                    c,
                    PVT,
                    IFACE_SUBMIT_SLOT,
                    deltas[seed as usize % 4],
                    REAL_SUBMIT_PLAYER,
                );
                set_vslot(
                    c,
                    NVT,
                    IFACE_SUBMIT_SLOT,
                    deltas[(seed as usize / 4) % 4],
                    REAL_SUBMIT_NET,
                );
                put64(c, CFG + CFG_BE, hi_lo(r.next_u32(), BE));
                put64(c, CFG + CFG_IFACE_PLAYER, hi_lo(r.next_u32(), IFACE_PLAYER));
                put64(c, CFG + CFG_IFACE_NET, hi_lo(r.next_u32(), IFACE_NET));
                put64(
                    c,
                    CFG + CFG_SUBMIT_PLAYER,
                    hi_lo(r.next_u32(), r.next_u32()),
                );
                put64(c, CFG + CFG_SUBMIT_NET, hi_lo(r.next_u32(), r.next_u32()));
                put32(c, NETWORK_MY_CHAR_ID, r.next_u32());
                let char_id = hi_lo(r.next_u32(), r.next_u32());
                c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = char_id;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSetupMan_SetRemoteCharacter. ----------------------------------------------------------
    // Branches: attributes null (no copy), aligned/unaligned attribute pointers (7-byte copy to
    // 0x534fd8), and high-word-only nonzero pointer (enters copy with low address 0); the whole
    // setPlayerCharID charID lane (journaled low byte), OpponentCharacterID and final network
    // submit answer are checked; vtable deltas vary.

    wrapped!(
        old_set_remote_character,
        ssx3_ee::s07::f_00264d80__generated
    );
    wrapped!(new_set_remote_character, a_csetup_man_set_remote_character);

    #[test]
    fn csetup_man_set_remote_character_boundary() {
        run_calls(
            old_set_remote_character,
            new_set_remote_character,
            0x0026_4d80,
            32,
            &|c, r, seed| {
                fill(c, r, APP, 0x100 / 4);
                fill(c, r, IFACE_PLAYER, 0x40 / 4);
                fill(c, r, IFACE_NET, 0x40 / 4);
                fill(c, r, PVT, 0x40 / 4);
                fill(c, r, NVT, 0x40 / 4);
                fill(c, r, ATTR, 0x20 / 4);
                for i in 0..8u32 {
                    c.bus
                        .write8(NETWORK_OPP_ATTRS.wrapping_add(i), r.next_u32() as u8);
                }
                put32(c, APP + 0x78, BE);
                put32(c, gpo(GP_APP), APP);
                put32(c, IFACE_PLAYER + IFACE_VTABLE_OFF, PVT);
                put32(c, IFACE_NET + IFACE_VTABLE_OFF, NVT);
                let deltas = [0i16, 4, -4, 8];
                set_vslot(
                    c,
                    PVT,
                    IFACE_SUBMIT_SLOT,
                    deltas[seed as usize % 4],
                    REAL_SUBMIT_PLAYER,
                );
                set_vslot(
                    c,
                    NVT,
                    IFACE_SUBMIT_SLOT,
                    deltas[(seed as usize / 4) % 4],
                    REAL_SUBMIT_NET,
                );
                put64(c, CFG + CFG_BE, hi_lo(r.next_u32(), BE));
                put64(c, CFG + CFG_IFACE_PLAYER, hi_lo(r.next_u32(), IFACE_PLAYER));
                put64(c, CFG + CFG_IFACE_NET, hi_lo(r.next_u32(), IFACE_NET));
                put64(
                    c,
                    CFG + CFG_SUBMIT_PLAYER,
                    hi_lo(r.next_u32(), r.next_u32()),
                );
                put64(c, CFG + CFG_SUBMIT_NET, hi_lo(r.next_u32(), r.next_u32()));
                put32(c, NETWORK_OPP_CHAR_ID, r.next_u32());
                let attributes = match seed % 6 {
                    0 => 0u64,
                    1 => sx(ATTR),
                    2 => sx(ATTR + 1),
                    3 => sx(ATTR + 2),
                    4 => sx(ATTR + 3),
                    _ => 1u64 << 32,
                };
                let char_id = hi_lo(r.next_u32(), r.next_u32());
                c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = char_id;
                c.g[A2][0] = attributes;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSetupMan_CancelCharacter. -------------------------------------------------------------
    // Branches: state 12 (no call, v0 = 12); client host flag 0 (event 5) and nonzero including
    // sign bit (host); host state 4 (stores 2 and sends state 2) and other host states; message
    // arguments {self, event, -1, state} and whole final answer checked; SendCharacterMsg answer
    // carries high bits.

    wrapped!(old_cancel_character, ssx3_ee::s07::f_00265140__generated);
    wrapped!(new_cancel_character, a_csetup_man_cancel_character);

    #[test]
    fn csetup_man_cancel_character_boundary() {
        run_calls(
            old_cancel_character,
            new_cancel_character,
            0x0026_5140,
            64,
            &|c, r, seed| {
                fill(c, r, SETUP, 0x130 / 4);
                let (mut state, host) = match seed % 8 {
                    0 => (12u32, 0u32),
                    1 => (4, 1),
                    2 => (4, 0),
                    3 => (3, 1),
                    4 => (12, 1),
                    5 => (0x8000_0000, 1),
                    6 => (0, 0x8000_0000),
                    _ => (r.next_u32() % 14, r.next_u32() & 1),
                };
                if seed % 8 == 7 && state == 12 {
                    state = 13;
                }
                put32(c, SETUP + SETUP_STATE, state);
                put32(c, SETUP + SETUP_IS_HOST, host);
                put64(c, CFG + CFG_SEND_CHAR, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSetupMan_HostRecvCancel. --------------------------------------------------------------
    // Branches: state 3 (stored 2) and other states; both EA_MemAllocNamed sizes/tags/args; event
    // {0xf7, 0x4812b0}; node +8 = event, node links {list, old list+4} and splice writes into the
    // list node; final v0 is the list head word. The node+8 store branch is always taken for a
    // valid pointer (only node 0xfffffff8 would skip it, an invalid address).

    wrapped!(old_host_recv_cancel, ssx3_ee::s07::f_00265398__generated);
    wrapped!(new_host_recv_cancel, a_setup_man_host_recv_cancel);

    #[test]
    fn setup_man_host_recv_cancel_boundary() {
        run_calls(
            old_host_recv_cancel,
            new_host_recv_cancel,
            0x0026_5398,
            32,
            &|c, r, seed| {
                fill(c, r, SETUP, 0x130 / 4);
                fill(c, r, LOBBY, 0x200 / 4);
                fill(c, r, LIST, 0x100 / 4);
                fill(c, r, EVENT, 0x20 / 4);
                fill(c, r, NODE, 0x20 / 4);
                let mut state = match seed % 4 {
                    0 => 3u32,
                    1 => 2,
                    2 => 0,
                    _ => r.next_u32(),
                };
                if seed % 4 == 3 && state == 3 {
                    state = 4;
                }
                put32(c, SETUP + SETUP_STATE, state);
                put32(c, gpo(GP_LOBBY_MANAGER), LOBBY);
                put32(c, LOBBY + LOBBY_EVENT_LIST, LIST);
                let tail = LIST + 0x40;
                put32(c, LIST + 4, tail);
                put32(c, tail, r.next_u32());
                c.g[A0][0] = sx(SETUP);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSetupMan_SendBragMsg10. ---------------------------------------------------------------
    // Branches: client (code 11); host state < 5 (signed, including 0x80000000), 5..7 (stored 9),
    // 8 (stored 10) and > 8; the {code, state, -1} message is journaled and compared; SendPacket
    // answer is returned whole.

    wrapped!(old_brag10, ssx3_ee::s07::f_00265688__generated);
    wrapped!(new_brag10, a_c_setup_man_send_brag_msg10);

    #[test]
    fn c_setup_man_send_brag_msg10_boundary() {
        run_calls(old_brag10, new_brag10, 0x0026_5688, 80, &|c, r, seed| {
            fill(c, r, SETUP, 0x130 / 4);
            let (state, host) = match seed % 10 {
                0 => (r.next_u32() % 13, 0u32),
                1 => (4u32, 1u32),
                2 => (5, 1),
                3 => (7, 1),
                4 => (8, 1),
                5 => (9, 1),
                6 => (12, 1),
                7 => (0x8000_0000, 1),
                8 => (3, 0x8000_0000),
                _ => (r.next_u32() % 13, 1),
            };
            put32(c, SETUP + SETUP_STATE, state);
            put32(c, SETUP + SETUP_IS_HOST, host);
            put64(c, CFG + CFG_SEND_PACKET, hi_lo(r.next_u32(), r.next_u32()));
            c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cSetupMan_SendBragMsg12. ---------------------------------------------------------------
    // Branches: state 12 (no call, v0 = 12); client (code 13); host state != 9 (code 12) and state
    // 9 (stored 7); the {code, state, -1} message is journaled and compared; SendPacket answer
    // is returned whole.

    wrapped!(old_brag12, ssx3_ee::s07::f_00265700__generated);
    wrapped!(new_brag12, a_c_setup_man_send_brag_msg12);

    #[test]
    fn c_setup_man_send_brag_msg12_boundary() {
        run_calls(old_brag12, new_brag12, 0x0026_5700, 64, &|c, r, seed| {
            fill(c, r, SETUP, 0x130 / 4);
            let (state, host) = match seed % 8 {
                0 => (12u32, 0u32),
                1 => (r.next_u32() % 16, 0u32),
                2 => (9u32, 1u32),
                3 => (7, 1),
                4 => (0x8000_0000, 1),
                5 => (9, 0x8000_0000),
                6 => (12, 1),
                _ => (r.next_u32() % 16, 0),
            };
            let state = if seed % 8 == 7 && state == 12 {
                13
            } else {
                state
            };
            put32(c, SETUP + SETUP_STATE, state);
            put32(c, SETUP + SETUP_IS_HOST, host);
            put64(c, CFG + CFG_SEND_PACKET, hi_lo(r.next_u32(), r.next_u32()));
            c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cSharedLoginMan_Destroy. ---------------------------------------------------------------
    // Branches: singleton null (no call, incoming v0 preserved — the wrapper stores it) and
    // nonzero singleton pointers including sign-bit words (dtor called with flags 3, global
    // cleared; whole dtor answer returned).

    wrapped!(old_destroy_instance, ssx3_ee::s07::f_002658b8__generated);
    wrapped!(new_destroy_instance, a_c_shared_login_man_destroy);

    #[test]
    fn c_shared_login_man_destroy_boundary() {
        run_calls(
            old_destroy_instance,
            new_destroy_instance,
            0x0026_58b8,
            48,
            &|c, r, seed| {
                let man = if seed % 4 == 0 {
                    0
                } else {
                    match (seed / 4) % 4 {
                        0 => SETUP,
                        1 => SETUP + 8,
                        2 => 0x8000_0000,
                        _ => r.next_u32(),
                    }
                };
                put32(c, gpo(GP_SHARED_LOGIN_MANAGER as i32), man);
                put64(c, CFG + CFG_DTOR, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_dtor. ------------------------------------------------------------------
    // Branches: flags bit 0 clear (Shutdown only; whole Shutdown answer returned, including
    // flags with only high bits set) and set (Shutdown then operator_delete; whole delete answer
    // returned); full 64-bit self lane forwarded to both callees.

    wrapped!(old_login_dtor, ssx3_ee::s07::f_00265908__generated);
    wrapped!(new_login_dtor, a_shared_login_man_dtor);

    #[test]
    fn shared_login_man_dtor_boundary() {
        run_calls(
            old_login_dtor,
            new_login_dtor,
            0x0026_5908,
            48,
            &|c, r, seed| {
                let flags = match seed % 8 {
                    0 => 0u64,
                    1 => 2,
                    2 => 1u64 << 32,
                    3 => 1,
                    4 => 3,
                    5 => 0x8000_0000,
                    6 => (1u64 << 32) | 1,
                    _ => hi_lo(r.next_u32(), r.next_u32()),
                };
                put64(c, CFG + CFG_SHUTDOWN, hi_lo(r.next_u32(), r.next_u32()));
                put64(c, CFG + CFG_DELETE, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = flags;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_Init. ------------------------------------------------------------------
    // Branches: none; manager state 1/error 0, the seven gp globals (init params pointer/len,
    // state, card op/device/retry), the directory-name buffer zeroing, SLogin_Init parameter
    // pointer, CreateInstance result stored low at gp+0x2e8 and returned whole (high bits varied).

    wrapped!(old_login_init, ssx3_ee::s07::f_00265950__generated);
    wrapped!(new_login_init, a_c_shared_login_man_init);

    #[test]
    fn c_shared_login_man_init_boundary() {
        run_calls(
            old_login_init,
            new_login_init,
            0x0026_5950,
            16,
            &|c, r, seed| {
                fill(c, r, SETUP, 0x40 / 4);
                fill(c, r, DIR_ENTRY_NAME, 0x40 / 4);
                put32(c, gpo(GP_LOGIN_STATE as i32), r.next_u32());
                put32(c, gpo(GP_SLOGIN_INIT_PARAMS as i32), r.next_u32());
                put32(c, gpo(GP_SLOGIN_INIT_LEN as i32), r.next_u32());
                put32(c, gpo(GP_CARD_OP as i32), r.next_u32());
                put32(c, gpo(GP_CARD_DEVICE as i32), r.next_u32());
                put32(c, gpo(GP_CARD_RETRY as i32), r.next_u32());
                put32(c, gpo(GP_MEMCARD as i32), r.next_u32());
                put64(
                    c,
                    CFG + CFG_CREATE_CARD,
                    hi_lo(r.next_u32(), CARD.wrapping_add(4 * (seed % 4))),
                );
                c.g[A0][0] = sx(SETUP);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_Shutdown. --------------------------------------------------------------
    // Branches: none; manager state cleared, SLogin_Shutdown called with the full self lane and
    // the card pointer loaded from gp+0x2e8 passed to DestroyInstance (null, sign-bit and random
    // words); whole DestroyInstance answer returned.

    wrapped!(old_login_shutdown, ssx3_ee::s07::f_002659c0__generated);
    wrapped!(new_login_shutdown, a_shared_login_man_shutdown);

    #[test]
    fn shared_login_man_shutdown_boundary() {
        run_calls(
            old_login_shutdown,
            new_login_shutdown,
            0x0026_59c0,
            24,
            &|c, r, seed| {
                fill(c, r, SETUP, 0x40 / 4);
                let card = match seed % 5 {
                    0 => 0u32,
                    1 => CARD,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, gpo(GP_MEMCARD as i32), card);
                put64(c, CFG + CFG_DESTROY_CARD, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_RequestCardInfoIfIdle. ------------------------------------------------
    // Branches: IsBusy nonzero (whole 64-bit test, including high-word-only nonzero) returns its
    // answer; IsBusy zero re-reads gp+0x2e8/gp+0x2ec (the fake can repoint the card to CARD2,
    // whose slot-5 delta differs) and calls CheckDevice with the device lane; both slot targets
    // are the real implementations, with varied deltas; whole final answer returned.

    wrapped!(old_request_card_info, ssx3_ee::s07::f_002659e8__generated);
    wrapped!(
        new_request_card_info,
        a_cshared_login_man_request_card_info_if_idle
    );

    #[test]
    fn cshared_login_man_request_card_info_if_idle_boundary() {
        run_calls(
            old_request_card_info,
            new_request_card_info,
            0x0026_59e8,
            64,
            &|c, r, seed| {
                fill(c, r, CARD, 0x40 / 4);
                fill(c, r, CARD2, 0x40 / 4);
                fill(c, r, CARD_VT, 0x200 / 4);
                fill(c, r, CARD_VT2, 0x200 / 4);
                put32(c, CARD, CARD_VT);
                put32(c, CARD2, CARD_VT2);
                let d1 = [0i16, 4, -4, 8][seed as usize % 4];
                let d1b = [8i16, -8, 12, 0][seed as usize % 4];
                let d2 = [0i16, 8, -8, 4][(seed as usize / 4) % 4];
                let d2b = [16i16, -12, 4, 8][(seed as usize / 4) % 4];
                set_vslot(c, CARD_VT, VSLOT_IS_BUSY, d1, REAL_IS_BUSY);
                set_vslot(c, CARD_VT2, VSLOT_IS_BUSY, d1b, REAL_IS_BUSY);
                set_vslot(c, CARD_VT, VSLOT_CHECK_DEVICE, d2, REAL_CHECK_DEVICE);
                set_vslot(c, CARD_VT2, VSLOT_CHECK_DEVICE, d2b, REAL_CHECK_DEVICE);
                put32(c, gpo(GP_MEMCARD as i32), CARD);
                put32(
                    c,
                    gpo(GP_CARD_DEVICE as i32),
                    [0u32, 1, 0x8000_0000, r.next_u32()][(seed as usize / 8) % 4],
                );
                let busy = match seed % 4 {
                    0 | 1 => 0u64,
                    2 => 1u64,
                    _ => 1u64 << 32,
                };
                put64(c, CFG + CFG_IS_BUSY, busy);
                put64(c, CFG + CFG_CHECK_DEVICE, hi_lo(r.next_u32(), r.next_u32()));
                let reload = if busy == 0 && seed % 8 == 1 { CARD2 } else { 0 };
                put32(c, CFG + CFG_RELOAD_CARD, reload);
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_CardSlot20. -----------------------------------------------------------
    // Branches: none; slot-20 GetFreeSpace on the card with varied vtable delta; whole answer
    // (with high bits) returned.

    wrapped!(old_card_slot20, ssx3_ee::s07::f_00265a38__generated);
    wrapped!(new_card_slot20, a_c_shared_login_man_card_slot20);

    #[test]
    fn c_shared_login_man_card_slot20_boundary() {
        run_calls(
            old_card_slot20,
            new_card_slot20,
            0x0026_5a38,
            16,
            &|c, r, seed| {
                fill(c, r, CARD, 0x40 / 4);
                fill(c, r, CARD_VT, 0x200 / 4);
                put32(c, CARD, CARD_VT);
                let d = [0i16, 4, -4, 8][seed as usize % 4];
                set_vslot(c, CARD_VT, VSLOT_GET_FREE_SPACE, d, REAL_GET_FREE_SPACE);
                put32(c, gpo(GP_MEMCARD as i32), CARD);
                put64(c, CFG + CFG_FREE_SPACE, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_IsCardUnformatted. ----------------------------------------------------
    // Branches: IsAvailable1 zero (returns 0, no second call) and nonzero including high-word-only
    // nonzero (reloads the card pointer, fake can repoint to CARD2 with a different slot-55
    // delta, calls IsFormatted, returns whole answer XOR 1).

    wrapped!(old_is_card_unformatted, ssx3_ee::s07::f_00265cb0__generated);
    wrapped!(
        new_is_card_unformatted,
        a_c_shared_login_man_is_card_unformatted
    );

    #[test]
    fn c_shared_login_man_is_card_unformatted_boundary() {
        run_calls(
            old_is_card_unformatted,
            new_is_card_unformatted,
            0x0026_5cb0,
            32,
            &|c, r, seed| {
                fill(c, r, CARD, 0x40 / 4);
                fill(c, r, CARD2, 0x40 / 4);
                fill(c, r, CARD_VT, 0x200 / 4);
                fill(c, r, CARD_VT2, 0x200 / 4);
                put32(c, CARD, CARD_VT);
                put32(c, CARD2, CARD_VT2);
                let d = [0i16, 4, -4, 8][seed as usize % 4];
                set_vslot(c, CARD_VT, VSLOT_IS_AVAILABLE1, d, REAL_IS_AVAILABLE1);
                set_vslot(c, CARD_VT2, VSLOT_IS_AVAILABLE1, d, REAL_IS_AVAILABLE1);
                let d55 = [0i16, 8, -8, 12][seed as usize % 4];
                let d55b = [16i16, -16, 4, 20][seed as usize % 4];
                set_vslot(c, CARD_VT, VSLOT_IS_FORMATTED, d55, REAL_IS_FORMATTED);
                set_vslot(c, CARD_VT2, VSLOT_IS_FORMATTED, d55b, REAL_IS_FORMATTED);
                put32(c, gpo(GP_MEMCARD as i32), CARD);
                let avail = match seed % 4 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 1u64 << 32,
                    _ => hi_lo(r.next_u32() | 1, r.next_u32() | 1),
                };
                put64(c, CFG + CFG_AVAILABLE, avail);
                put64(c, CFG + CFG_FORMATTED, hi_lo(r.next_u32(), r.next_u32()));
                let reload = if avail != 0 && seed % 4 == 2 {
                    CARD2
                } else {
                    0
                };
                put32(c, CFG + CFG_RELOAD_CARD, reload);
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_CardSlot47. -----------------------------------------------------------
    // Branches: none; slot-47 ClearCardChanged with varied vtable delta; whole answer returned.

    wrapped!(old_card_slot47, ssx3_ee::s07::f_00265d08__generated);
    wrapped!(new_card_slot47, a_c_shared_login_man_card_slot47);

    #[test]
    fn c_shared_login_man_card_slot47_boundary() {
        run_calls(
            old_card_slot47,
            new_card_slot47,
            0x0026_5d08,
            16,
            &|c, r, seed| {
                fill(c, r, CARD, 0x40 / 4);
                fill(c, r, CARD_VT, 0x200 / 4);
                put32(c, CARD, CARD_VT);
                let d = [0i16, 4, -4, 8][seed as usize % 4];
                set_vslot(
                    c,
                    CARD_VT,
                    VSLOT_CLEAR_CARD_CHANGED,
                    d,
                    REAL_CLEAR_CARD_CHANGED,
                );
                put32(c, gpo(GP_MEMCARD as i32), CARD);
                put64(
                    c,
                    CFG + CFG_CLEAR_CHANGED,
                    hi_lo(r.next_u32(), r.next_u32()),
                );
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_CardSlot63. -----------------------------------------------------------
    // Branches: none; slot-63 CardChanged with varied vtable delta; whole answer returned.

    wrapped!(old_card_slot63, ssx3_ee::s07::f_00265d38__generated);
    wrapped!(new_card_slot63, a_c_shared_login_man_card_slot63);

    #[test]
    fn c_shared_login_man_card_slot63_boundary() {
        run_calls(
            old_card_slot63,
            new_card_slot63,
            0x0026_5d38,
            16,
            &|c, r, seed| {
                fill(c, r, CARD, 0x40 / 4);
                fill(c, r, CARD_VT, 0x200 / 4);
                put32(c, CARD, CARD_VT);
                let d = [0i16, 4, -4, 8][seed as usize % 4];
                set_vslot(c, CARD_VT, VSLOT_CARD_CHANGED, d, REAL_CARD_CHANGED);
                put32(c, gpo(GP_MEMCARD as i32), CARD);
                put64(c, CFG + CFG_CHANGED, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_IsCardMissing. --------------------------------------------------------
    // Branches: none; slot-53 IsAvailable1 answer inverted whole 64-bit (including high-word-only
    // and zero/low-only cases); varied vtable delta.

    wrapped!(old_is_card_missing, ssx3_ee::s07::f_00265d68__generated);
    wrapped!(new_is_card_missing, a_c_shared_login_man_is_card_missing);

    #[test]
    fn c_shared_login_man_is_card_missing_boundary() {
        run_calls(
            old_is_card_missing,
            new_is_card_missing,
            0x0026_5d68,
            16,
            &|c, r, seed| {
                fill(c, r, CARD, 0x40 / 4);
                fill(c, r, CARD_VT, 0x200 / 4);
                put32(c, CARD, CARD_VT);
                let d = [0i16, 4, -4, 8][seed as usize % 4];
                set_vslot(c, CARD_VT, VSLOT_IS_AVAILABLE1, d, REAL_IS_AVAILABLE1);
                put32(c, gpo(GP_MEMCARD as i32), CARD);
                let avail = match seed % 5 {
                    0 => 0u64,
                    1 => 1u64 << 32,
                    2 => 1u64,
                    3 => hi_lo(r.next_u32(), 0),
                    _ => hi_lo(r.next_u32(), r.next_u32()),
                };
                put64(c, CFG + CFG_AVAILABLE, avail);
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_DoLoad. ----------------------------------------------------------------
    // Branches: none; error word and card op cleared, 0x24 bytes at AccountData zeroed, load
    // called with AccountData, state 3 stored; whole load answer returned.

    wrapped!(old_do_load, ssx3_ee::s07::f_00265d98__generated);
    wrapped!(new_do_load, a_cshared_login_man_do_load);

    #[test]
    fn cshared_login_man_do_load_boundary() {
        run_calls(old_do_load, new_do_load, 0x0026_5d98, 16, &|c, r, _seed| {
            fill(c, r, SETUP, 0x40 / 4);
            fill(c, r, ACCOUNT_DATA, 0x24 / 4);
            put32(c, gpo(GP_CARD_OP as i32), r.next_u32());
            put64(c, CFG + CFG_LOAD, hi_lo(r.next_u32(), r.next_u32()));
            c.g[A0][0] = sx(SETUP);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cSharedLoginMan_DoUpdate. --------------------------------------------------------------
    // Branches: none; error word and card op cleared, save called with AccountData, state 7
    // stored; whole save answer returned.

    wrapped!(old_do_update, ssx3_ee::s07::f_00265e40__generated);
    wrapped!(new_do_update, a_shared_login_man_do_update);

    #[test]
    fn shared_login_man_do_update_boundary() {
        run_calls(
            old_do_update,
            new_do_update,
            0x0026_5e40,
            16,
            &|c, r, _seed| {
                fill(c, r, SETUP, 0x40 / 4);
                put32(c, gpo(GP_CARD_OP as i32), r.next_u32());
                put64(c, CFG + CFG_SAVE, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(SETUP);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_DoCreate. --------------------------------------------------------------
    // Branches: none; error word and card op cleared, create called with (iconData, AccountData),
    // state 0xb stored; whole create answer returned.

    wrapped!(old_do_create, ssx3_ee::s07::f_00265e80__generated);
    wrapped!(new_do_create, a_shared_login_man_do_create);

    #[test]
    fn shared_login_man_do_create_boundary() {
        run_calls(
            old_do_create,
            new_do_create,
            0x0026_5e80,
            16,
            &|c, r, _seed| {
                fill(c, r, SETUP, 0x40 / 4);
                put32(c, gpo(GP_CARD_OP as i32), r.next_u32());
                put64(c, CFG + CFG_CREATE_ACC, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(SETUP);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_DoDelete. --------------------------------------------------------------
    // Branches: none; error word and card op cleared, delete called with the full self lane, state
    // 0xf stored; whole delete answer returned.

    wrapped!(old_do_delete, ssx3_ee::s07::f_00265ec8__generated);
    wrapped!(new_do_delete, a_shared_login_do_delete);

    #[test]
    fn shared_login_do_delete_boundary() {
        run_calls(
            old_do_delete,
            new_do_delete,
            0x0026_5ec8,
            16,
            &|c, r, _seed| {
                fill(c, r, SETUP, 0x40 / 4);
                put32(c, gpo(GP_CARD_OP as i32), r.next_u32());
                put64(c, CFG + CFG_DEL_ACC, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(SETUP) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_DoFinish. --------------------------------------------------------------
    // Branches: none (leaf); error word and card op cleared, state 0x13 stored, v0 = 0x13.

    wrapped!(old_do_finish, ssx3_ee::s07::f_00265f00__generated);
    wrapped!(new_do_finish, a_c_shared_login_man_do_finish);

    #[test]
    fn c_shared_login_man_do_finish_boundary() {
        run_leaf(
            old_do_finish,
            new_do_finish,
            0x0026_5f00,
            16,
            &|c, r, _seed| {
                fill(c, r, SETUP, 0x40 / 4);
                put32(c, gpo(GP_CARD_OP as i32), r.next_u32());
                c.g[A0][0] = sx(SETUP);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_SetAccountName. --------------------------------------------------------
    // Branches: none; 0x11 bytes at AccountData cleared and the NUL-terminated name copied there
    // by the strcpy fake (short names of varied length); whole strcpy answer returned.

    wrapped!(old_set_account_name, ssx3_ee::s07::f_00265f18__generated);
    wrapped!(new_set_account_name, a_c_shared_login_man_set_account_name);

    #[test]
    fn c_shared_login_man_set_account_name_boundary() {
        run_calls(
            old_set_account_name,
            new_set_account_name,
            0x0026_5f18,
            16,
            &|c, r, seed| {
                fill(c, r, NAME, 0x20 / 4);
                let len = (seed % 8) as u32;
                c.bus.write8(NAME.wrapping_add(len), 0);
                fill(c, r, ACCOUNT_DATA, 0x24 / 4);
                put64(c, CFG + CFG_STRCPY, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(NAME) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_SetAccountPassword. ----------------------------------------------------
    // Branches: none; 0x11 bytes at AccountData+0x11 cleared and the NUL-terminated name copied
    // there; whole strcpy answer returned.

    wrapped!(
        old_set_account_password,
        ssx3_ee::s07::f_00265f68__generated
    );
    wrapped!(
        new_set_account_password,
        a_c_shared_login_man_set_account_password
    );

    #[test]
    fn c_shared_login_man_set_account_password_boundary() {
        run_calls(
            old_set_account_password,
            new_set_account_password,
            0x0026_5f68,
            16,
            &|c, r, seed| {
                fill(c, r, NAME, 0x20 / 4);
                let len = (seed % 8) as u32;
                c.bus.write8(NAME.wrapping_add(len), 0);
                fill(c, r, ACCOUNT_DATA, 0x24 / 4);
                put64(c, CFG + CFG_STRCPY, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = sx(NAME) | hi_lo(r.next_u32(), 0);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_McListDir. -------------------------------------------------------------
    // Branches: none; GetPortSlot called with (full code lane, stack frame), the 0x40-byte
    // directory entry name zeroed, list-dir called with (card pointer, full pattern lane), login
    // state set to 2, v0 = 2.

    wrapped!(old_mc_list_dir, ssx3_ee::s07::f_00265fb8__generated);
    wrapped!(new_mc_list_dir, a_c_shared_login_man_mc_list_dir);

    #[test]
    fn c_shared_login_man_mc_list_dir_boundary() {
        run_calls(
            old_mc_list_dir,
            new_mc_list_dir,
            0x0026_5fb8,
            24,
            &|c, r, seed| {
                fill(c, r, DIR_ENTRY_NAME, 0x40 / 4);
                put32(
                    c,
                    gpo(GP_MEMCARD as i32),
                    match seed % 4 {
                        0 => 0,
                        1 => CARD,
                        2 => 0x8000_0000,
                        _ => r.next_u32(),
                    },
                );
                put32(c, gpo(GP_LOGIN_STATE as i32), r.next_u32());
                put64(c, CFG + CFG_PORTSLOT, hi_lo(r.next_u32(), r.next_u32()));
                let pattern = sx(PATTERN) | hi_lo(r.next_u32(), 0);
                let code = hi_lo(r.next_u32(), r.next_u32());
                c.g[A0][0] = pattern;
                c.g[A1][0] = code;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_McGetInfo / McOpen / McMkdir / McDeleteFile. --------------------------
    // Branches: none; codes 0..7 (the real port/slot split is written to the lent record),
    // texts that are empty, short or long (below the 80-byte buffer), whole 64-bit code lanes;
    // the old `sprintf` and `strcpy` entries are left out (Rust builds the path), the buffer
    // content is what the card request would read. A code of 8 or more (the old body forwarded an
    // unwritten byte) is not tried.

    fn mc_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_7828 | 0x0041_66f4 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    wrapped!(old_mc_get_info, ssx3_ee::s07::f_00266060__generated);
    wrapped!(new_mc_get_info, a_c_shared_login_man_mc_get_info);
    wrapped!(old_mc_open, ssx3_ee::s07::f_002660c8__generated);
    wrapped!(new_mc_open, a_c_shared_login_man_mc_open);
    wrapped!(old_mc_mkdir, ssx3_ee::s07::f_00266170__generated);
    wrapped!(new_mc_mkdir, a_c_shared_login_man_mc_mkdir);
    wrapped!(old_mc_delete, ssx3_ee::s07::f_002661d8__generated);
    wrapped!(new_mc_delete, a_c_shared_login_man_mc_delete_file);

    fn mc_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        crate::difftest::elf_image(c);
        put32(c, CFG + CFG_SPLIT, 1);
        put32(
            c,
            gpo(GP_MEMCARD as i32),
            [0, CARD, 0x8000_0000, r.next_u32()][(seed % 4) as usize],
        );
        put32(c, gpo(GP_LOGIN_STATE as i32), r.next_u32());
        put32(c, gpo(GP_MEMCARD_DEVICE as i32), r.next_u32());
        put32(c, gpo(GP_CARD_RETRY as i32), r.next_u32());
        let dirs: [&[u8]; 3] = [b"", b"BASLUS-20772", b"dir"];
        let files: [&[u8]; 3] = [b"icon.sys", b"", b"a-fairly-long-file-name-for-the-card"];
        for (at, text) in [
            (NAME, dirs[(seed % 3) as usize]),
            (DST, files[((seed / 3) % 3) as usize]),
        ] {
            for (i, b) in text.iter().chain(&[0u8; 0x40]).enumerate() {
                c.bus.write8(at + i as u32, *b);
            }
        }
        c.g[A0][0] = sx(NAME);
        c.g[A1][0] = sx(DST);
        c.g[A2][0] = u64::from((seed / 9) % 8);
        c.g[A3][0] = [0u64, 1, 0x1_0000_0003][(seed % 3) as usize];
        arm(c);
    }

    #[test]
    fn c_shared_login_man_mc_get_info_boundary() {
        fakes::boundary_mapped(
            old_mc_get_info,
            new_mc_get_info,
            24,
            &|c, seed| {
                mc_fixture(c, seed, 0x0026_6060);
                c.g[A0][0] = u64::from((seed / 3) % 8);
            },
            mc_map,
            &[],
        );
    }

    /// The format of a card path, `dir/file` (`str_pct_s_pct_s_g`), which the old bodies print
    /// the path with and the synthetic image does not hold.
    fn path_format(c: &mut Cpu) {
        crate::difftest::put_c_str(c, 0x004a_33e8, "%s/%s");
    }

    #[test]
    fn c_shared_login_man_mc_open_boundary() {
        fakes::boundary_mapped(
            old_mc_open,
            new_mc_open,
            72,
            &|c, seed| {
                mc_fixture(c, seed, 0x0026_60c8);
                path_format(c);
            },
            mc_map,
            &[],
        );
    }

    #[test]
    fn c_shared_login_man_mc_mkdir_boundary() {
        fakes::boundary_mapped(
            old_mc_mkdir,
            new_mc_mkdir,
            72,
            &|c, seed| {
                mc_fixture(c, seed, 0x0026_6170);
                // (name, mode, code)
                c.g[A1][0] = [0u64, 1, 0x1_0000_0003][(seed % 3) as usize];
                c.g[A2][0] = u64::from((seed / 9) % 8);
            },
            mc_map,
            &[],
        );
    }

    #[test]
    fn c_shared_login_man_mc_delete_file_boundary() {
        fakes::boundary_mapped(
            old_mc_delete,
            new_mc_delete,
            72,
            &|c, seed| {
                mc_fixture(c, seed, 0x0026_61d8);
                path_format(c);
                c.g[A2][0] = u64::from((seed / 9) % 8);
            },
            mc_map,
            &[],
        );
    }

    // --- cSharedLoginMan_McCb_State09 / State0A / State03. -------------------------------------
    // Branches: none; GetPortSlot called with (full code lane, stack frame), the login state word
    // set to 9 / 0xa / 3 and the whole GetPortSlot answer returned.

    wrapped!(old_mc_cb_state09, ssx3_ee::s07::f_00266010__generated);
    wrapped!(new_mc_cb_state09, a_shared_login_man_mc_cb_state09);

    #[test]
    fn shared_login_man_mc_cb_state09_boundary() {
        run_calls(
            old_mc_cb_state09,
            new_mc_cb_state09,
            0x0026_6010,
            16,
            &|c, r, _seed| {
                put32(c, gpo(GP_LOGIN_STATE as i32), r.next_u32());
                put64(c, CFG + CFG_PORTSLOT, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = hi_lo(r.next_u32(), r.next_u32());
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    wrapped!(old_mc_cb_state0a, ssx3_ee::s07::f_00266038__generated);
    wrapped!(new_mc_cb_state0a, a_shared_login_man_mc_cb_state0a);

    #[test]
    fn shared_login_man_mc_cb_state0a_boundary() {
        run_calls(
            old_mc_cb_state0a,
            new_mc_cb_state0a,
            0x0026_6038,
            16,
            &|c, r, _seed| {
                put32(c, gpo(GP_LOGIN_STATE as i32), r.next_u32());
                put64(c, CFG + CFG_PORTSLOT, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = hi_lo(r.next_u32(), r.next_u32());
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    wrapped!(old_mc_cb_state03, ssx3_ee::s07::f_002660a0__generated);
    wrapped!(new_mc_cb_state03, a_shared_login_man_mc_cb_state03);

    #[test]
    fn shared_login_man_mc_cb_state03_boundary() {
        run_calls(
            old_mc_cb_state03,
            new_mc_cb_state03,
            0x0026_60a0,
            16,
            &|c, r, _seed| {
                put32(c, gpo(GP_LOGIN_STATE as i32), r.next_u32());
                put64(c, CFG + CFG_PORTSLOT, hi_lo(r.next_u32(), r.next_u32()));
                c.g[A0][0] = hi_lo(r.next_u32(), r.next_u32());
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cSharedLoginMan_McClose. ---------------------------------------------------------------
    // Branches: none; RequestClose called with the card pointer at gp+0x2e8 (null, sign-bit and
    // random words), login state set to 8, v0 = 8.

    wrapped!(old_mc_close, ssx3_ee::s07::f_00266148__generated);
    wrapped!(new_mc_close, a_c_shared_login_man_mc_close);

    #[test]
    fn c_shared_login_man_mc_close_boundary() {
        run_calls(
            old_mc_close,
            new_mc_close,
            0x0026_6148,
            16,
            &|c, r, seed| {
                put32(
                    c,
                    gpo(GP_MEMCARD as i32),
                    match seed % 5 {
                        0 => 0,
                        1 => CARD,
                        2 => 0x8000_0000,
                        3 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                put32(c, gpo(GP_LOGIN_STATE as i32), r.next_u32());
                c.g[A0][0] = 0;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }
}
