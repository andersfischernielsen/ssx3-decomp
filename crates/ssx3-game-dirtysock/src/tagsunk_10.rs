//! `tagsunk_10` (dirtysock; `crates/ssx3-game/src/game/dirtysock/tagsunk.rs`), native (cluster
//! n21, list `list-n21-dirtysock-tagsunk-10`): the setup manager's confirm / host-receive /
//! brag / quit senders and the shared-login manager's update and memory-card poll.
//!
//! The `cSetupMan` object, the `LobbyMan` event list, the shared-login card object and its
//! vtable, and the `gp`-relative card/login globals stay in guest RAM at their addresses and
//! layouts, accessed through the named offsets below. Calls to every other function stay
//! `call_full` (`call_ptr`) by address so the call logs match the generated bodies'. Whole
//! 64-bit incoming lanes that the old bodies forward (`self`, rider/character id, attribute
//! pointer, quit id, error code) are kept as `u64` and forwarded unwrapped.
//!
//! The message builders (`ConfirmCharacter`, `HostRecvSelect`, `HostRecvConfirm`,
//! `SendBragMsg6`, `SendBragMsg8`, `SendQuit`) fill a 20-byte stack packet and lend it to the
//! single legacy `cSetupMan_SendPacket` call; the frame size is the old body's (so the lend
//! starts at the old `sp`). The event objects and 12-byte list nodes are allocated from guest
//! heap and spliced into `LobbyMan->mEventList`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames/register saves
//! (apart from the packet scratch frame), the dead stack stores after each list splice, event
//! back-edge delivery in the 60 Hz boundary fixtures (the checks are kept in the typed bodies),
//! the unreachable self-restart stack/return-address nesting (the real tables never hold the
//! function start; the typed poll re-reads `a0`/`a1` for the prologue arguments), and stale
//! argument registers for callees that ignore them. Kernel services: none.
//!
//! Held out of `TYPED` under Rule 4: `cSharedLoginMan_Update` (0x00265a68). Its old `0x30`-byte
//! frame holds a 4-byte status word at `sp+0`, zeroed before the legacy `SLogin_Poll`
//! (0x003f80e0) call; the callee writes the status word through that pointer and the caller
//! reads it back (`lw v1, 0(sp)`) after the call to compare against 2 and choose state+1 vs an
//! early exit. Typed body and boundary test are kept here for the record; the old body stays
//! installed.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SETUP_MAN_SET_LOCAL_CHARACTER: u32 = 0x0026_4cf0;
const SETUP_MAN_SET_REMOTE_CHARACTER: u32 = 0x0026_4d80;
const SETUP_MAN_SEND_CHARACTER_MSG: u32 = 0x0026_4e50;
const SETUP_MAN_SEND_PACKET: u32 = 0x0026_4be8;
const LOBBY_MAN_CLEAR_CHALLENGE_LOCK: u32 = 0x0025_f740;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;

const SHARED_LOGIN_MAN_DO_LOAD: u32 = 0x0026_5d98;
const SHARED_LOGIN_MAN_DO_UPDATE: u32 = 0x0026_5e40;
const SHARED_LOGIN_MAN_DO_CREATE: u32 = 0x0026_5e80;
const SHARED_LOGIN_MAN_DO_DELETE: u32 = 0x0026_5ec8;
const SHARED_LOGIN_MAN_DO_FINISH: u32 = 0x0026_5f00;
const SLOGIN_POLL: u32 = 0x003f_80e0;
const SHARED_LOGIN_MAN_MC_MAP_ERROR: u32 = 0x0026_6578;
const MEMCARD_GET_PORT_ERROR: u32 = 0x002c_51d0;
const MEMCARD_REQUEST_GET_INFO_NOW: u32 = 0x002c_67e8;
const MEMCARD_GET_DIR_ENTRY_NAME: u32 = 0x002c_68c8;
const SLOGIN_MC_IS_AVAILABLE_WRAPPER: u32 = 0x003f_a360;

// --- Guest state and offsets. ------------------------------------------------------------------

const GP_LOBBY_MAN: i32 = -0xc8;
const GP_MEMCARD: i32 = 0x2e8;
const GP_LOGIN_MODE: i32 = 0x2e4;
const GP_INFO_ARG: i32 = 0x2ec;
const GP_RETRY_FAILED: i32 = 0x2f0;
const GP_RETRIES: i32 = 0x2f4;
const GP_SAVED_RESULT: i32 = 0x850;

const SETUP_STATE: u32 = 0x0;
const SETUP_IS_HOST: u32 = 0x124;
const LOBBY_EVENT_LIST: u32 = 0xf0;

const MC_DIR_NAME_BUF: u32 = 0x0053_7190;
const MC_SAVED_RESULT_WORD: u32 = 0x800;
const MC_POLL_TABLE: u32 = 0x0048_0fa0;
const MC_UPDATE_TABLE: u32 = 0x0048_0f40;
const MC_POLL_ENTRY: u32 = 0x0026_6358;
const MC_POLL_END: u32 = 0x0026_654c;
const MC_UPDATE_ENTRY: u32 = 0x0026_5a68;
const MC_UPDATE_END: u32 = 0x0026_5cac;
const MC_UPDATE_TABLE_VALUE: u32 = 0x0048_0f40;

const CARD_DEVICE_WORD: u32 = 0xc;
const CARD_DIR_COUNT: u32 = 0x54;
const CARD_VT_UPDATE: u32 = 0x18;
const CARD_VT_CHECK_DEVICE: u32 = 0x28;
const CARD_VT_FORMAT: u32 = 0x40;
const CARD_VT_IS_BUSY: u32 = 0x58;
const CARD_VT_GET_FREE_SPACE: u32 = 0xa0;

const ALLOC_TAG_EVENT: u32 = 0x0048_0488;
const ALLOC_TAG_NODE: u32 = 0x0048_04a8;
const ALLOC_TAG_BRAG: u32 = 0x0048_0f18;
const ALLOC_FLAGS: u32 = 0x2000_0000;
const VT_NET_EVENT: u32 = 0x0048_12b0;
const VT_NET_EVENT_FB: u32 = 0x0048_1150;
const VT_NET_EVENT_FC: u32 = 0x0048_1130;

const EVENT_TYPE_F4: u32 = 0xf4;
const EVENT_TYPE_F3: u32 = 0xf3;
const EVENT_TYPE_F5: u32 = 0xf5;
const EVENT_TYPE_FB: u32 = 0xfb;
const EVENT_TYPE_FC: u32 = 0xfc;
const EVENT_TYPE_QUIT: u32 = 0x10c;
const QUIT_ID: u64 = 0xf9;
const QUIT_BUFFER_ID: u32 = 0xf8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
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

/// Call virtual slot `vt_off` of the card object whose vtable pointer is at `card + 0`, with
/// `this = card + delta` and the given trailing argument lanes (as the old bodies left them).
fn card_vcall(c: &mut Cpu, card_full: u64, vt_off: u32, a1: u64, a2: Option<u64>) -> R<u64> {
    let card = card_full as u32;
    let vt = c.lw(card) as u32;
    let slot = vt.wrapping_add(vt_off);
    let delta = c.lh(slot);
    let func = c.lw(slot.wrapping_add(4)) as u32;
    let this = sx(card.wrapping_add(delta as u32));
    match a2 {
        Some(a2) => call_full(c, func, &[this, a1, a2]),
        None => call_full(c, func, &[this, a1]),
    }
}

/// Splice a 12-byte event list node in front of the saved head (`node[0] = head`,
/// `node[4] = head->next`, `head->next->[0] = node`, `head->next = node`).
fn splice_list(c: &mut Cpu, node: u32, head: u32) {
    c.sw(node, head as u64);
    let next = c.lw(head.wrapping_add(4));
    c.sw(node.wrapping_add(4), next);
    let first = c.lw(head.wrapping_add(4)) as u32;
    c.sw(first, node as u64);
    c.sw(head.wrapping_add(4), node as u64);
}

// --- cSetupMan_ConfirmCharacter (0x00265018). -------------------------------------------------

/// `void cSetupMan_ConfirmCharacter(cSetupMan* self, int rider)` (0x00265018): with the host
/// flag set, advance state 1/2 to 4 and 3 to 5, set the local character, send character message
/// 2 and queue a 0xf4 net event; with the flag clear only send character message 3. Returns the
/// old body's final `v0` (the list head word on the host path, SendCharacterMsg's whole answer
/// otherwise).
pub fn c_setup_man_confirm_character(c: &mut Cpu, this_full: u64, rider_full: u64) -> R<u64> {
    let this = this_full as u32;
    let host = c.lw(this.wrapping_add(SETUP_IS_HOST));
    if host == 0 {
        let state = c.lw(this.wrapping_add(SETUP_STATE));
        return call_full(
            c,
            SETUP_MAN_SEND_CHARACTER_MSG,
            &[this_full, 3, rider_full, state],
        );
    }
    let state = c.lw(this.wrapping_add(SETUP_STATE)) as i64;
    if state > 0 {
        if state < 3 {
            c.sw(this.wrapping_add(SETUP_STATE), 4);
        } else if state == 3 {
            c.sw(this.wrapping_add(SETUP_STATE), 5);
        }
    }
    call_full(c, SETUP_MAN_SET_LOCAL_CHARACTER, &[this_full, rider_full])?;
    let state_now = c.lw(this.wrapping_add(SETUP_STATE));
    call_full(
        c,
        SETUP_MAN_SEND_CHARACTER_MSG,
        &[this_full, 2, rider_full, state_now],
    )?;
    let lobby = c.lw(gp(c, GP_LOBBY_MAN));
    let event = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        &[8, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let event_lo = event as u32;
    c.sw(event_lo, EVENT_TYPE_F4 as u64);
    c.sw(event_lo.wrapping_add(4), VT_NET_EVENT as u64);
    let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_LIST));
    let node = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, ALLOC_TAG_NODE as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let node_lo = node as u32;
    if sx(node_lo.wrapping_add(8)) != 0 {
        c.sw(node_lo.wrapping_add(8), event_lo as u64);
    }
    splice_list(c, node_lo, head as u32);
    Ok(head)
}

// --- cSetupMan_HostRecvSelect (0x00265190). ----------------------------------------------------

/// `void cSetupMan_HostRecvSelect(cSetupMan* self, int rider, void* attributes)` (0x00265190):
/// advance state 1 to 2 (2 and >=3 pass through), set the remote character with the caller's
/// `a2` attribute pointer, send character message 1 and queue a 0xf3 net event. Returns the old
/// body's final `v0` (the list head word).
pub fn c_setup_man_host_recv_select(
    c: &mut Cpu,
    this_full: u64,
    rider_full: u64,
    attributes_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let state = c.lw(this.wrapping_add(SETUP_STATE)) as i64;
    if state == 1 {
        c.sw(this.wrapping_add(SETUP_STATE), 2);
    }
    call_full(
        c,
        SETUP_MAN_SET_REMOTE_CHARACTER,
        &[this_full, rider_full, attributes_full],
    )?;
    let state_now = c.lw(this.wrapping_add(SETUP_STATE));
    call_full(
        c,
        SETUP_MAN_SEND_CHARACTER_MSG,
        &[this_full, 1, rider_full, state_now],
    )?;
    let lobby = c.lw(gp(c, GP_LOBBY_MAN));
    let event = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        &[8, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let event_lo = event as u32;
    c.sw(event_lo, EVENT_TYPE_F3 as u64);
    c.sw(event_lo.wrapping_add(4), VT_NET_EVENT as u64);
    let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_LIST));
    let node = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, ALLOC_TAG_NODE as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let node_lo = node as u32;
    if sx(node_lo.wrapping_add(8)) != 0 {
        c.sw(node_lo.wrapping_add(8), event_lo as u64);
    }
    splice_list(c, node_lo, head as u32);
    Ok(head)
}

// --- cSetupMan_HostRecvConfirm (0x00265290). ---------------------------------------------------

/// `void cSetupMan_HostRecvConfirm(cSetupMan* self, int rider)` (0x00265290): advance state 1/2
/// to 3 and 4 to 5, set the remote character with a zero attribute pointer, send character
/// message 3 and queue a 0xf5 net event. Returns the old body's final `v0` (the list head word).
pub fn c_setup_man_host_recv_confirm(c: &mut Cpu, this_full: u64, rider_full: u64) -> R<u64> {
    let this = this_full as u32;
    let state = c.lw(this.wrapping_add(SETUP_STATE)) as i64;
    if state > 0 {
        if state < 3 {
            c.sw(this.wrapping_add(SETUP_STATE), 3);
        } else if state == 4 {
            c.sw(this.wrapping_add(SETUP_STATE), 5);
        }
    }
    call_full(
        c,
        SETUP_MAN_SET_REMOTE_CHARACTER,
        &[this_full, rider_full, 0],
    )?;
    let state_now = c.lw(this.wrapping_add(SETUP_STATE));
    call_full(
        c,
        SETUP_MAN_SEND_CHARACTER_MSG,
        &[this_full, 3, rider_full, state_now],
    )?;
    let lobby = c.lw(gp(c, GP_LOBBY_MAN));
    let event = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        &[8, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let event_lo = event as u32;
    c.sw(event_lo, EVENT_TYPE_F5 as u64);
    c.sw(event_lo.wrapping_add(4), VT_NET_EVENT as u64);
    let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_LIST));
    let node = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        &[0xc, ALLOC_TAG_NODE as u64, ALLOC_FLAGS as u64, 0],
    )?;
    let node_lo = node as u32;
    if sx(node_lo.wrapping_add(8)) != 0 {
        c.sw(node_lo.wrapping_add(8), event_lo as u64);
    }
    splice_list(c, node_lo, head as u32);
    Ok(head)
}

// --- cSetupMan_SendBragMsg6 (0x00265458). ------------------------------------------------------

/// `void cSetupMan_SendBragMsg6(cSetupMan* self, int id)` (0x00265458): unless the setup state
/// is 12, post a 6-type brag message (7 when the host flag is clear; a host in state 5..6 first
/// advances to 7) through SendPacket, then queue a 0xfb net event carrying the id. Returns the
/// old body's final `v0` (12 in state 12, else the list head word).
pub fn c_setup_man_send_brag_msg6(c: &mut Cpu, this_full: u64, id: u32) -> R<u64> {
    let this = this_full as u32;
    let state = c.lw(this.wrapping_add(SETUP_STATE));
    if state == 0xc {
        return Ok(0xc);
    }
    let flag = c.lw(this.wrapping_add(SETUP_IS_HOST));
    let state_i = state as i64;
    let msg_type = if flag == 0 {
        7u32
    } else {
        if state_i >= 5 && state_i < 7 {
            c.sw(this.wrapping_add(SETUP_STATE), 7);
        }
        6u32
    };
    let state_now = c.lw(this.wrapping_add(SETUP_STATE));
    with_stack(c, 0x70, |c, frame| -> R<u64> {
        c.sw(frame, msg_type as u64);
        c.sw(frame.wrapping_add(4), id as u64);
        c.sw(frame.wrapping_add(8), state_now);
        call_full(c, SETUP_MAN_SEND_PACKET, &[this_full, sx(frame), 0x14])?;
        let event = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            &[0x10, ALLOC_TAG_BRAG as u64, ALLOC_FLAGS as u64, 0],
        )?;
        let event_lo = event as u32;
        c.sw(event_lo, EVENT_TYPE_FB as u64);
        c.sw(event_lo.wrapping_add(4), VT_NET_EVENT_FB as u64);
        c.sw(event_lo.wrapping_add(8), 0);
        c.sw(event_lo.wrapping_add(0xc), id as u64);
        let lobby = c.lw(gp(c, GP_LOBBY_MAN));
        let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_LIST));
        let node = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            &[0xc, ALLOC_TAG_NODE as u64, ALLOC_FLAGS as u64, 0],
        )?;
        let node_lo = node as u32;
        if sx(node_lo.wrapping_add(8)) != 0 {
            c.sw(node_lo.wrapping_add(8), event_lo as u64);
        }
        splice_list(c, node_lo, head as u32);
        Ok(head)
    })
}

// --- cSetupMan_SendBragMsg8 (0x00265568). ------------------------------------------------------

/// `void cSetupMan_SendBragMsg8(cSetupMan* self, int slot, int value)` (0x00265568): unless the
/// setup state is 12, post an 8-type brag message (9 when the host flag is clear; a host in
/// state 5..6 first advances to 7) through SendPacket, then queue a 0xfc net event carrying
/// slot/value. Returns the old body's final `v0` (12 in state 12, else the list head word).
pub fn c_setup_man_send_brag_msg8(c: &mut Cpu, this_full: u64, slot: u32, value: u32) -> R<u64> {
    let this = this_full as u32;
    let state = c.lw(this.wrapping_add(SETUP_STATE));
    if state == 0xc {
        return Ok(0xc);
    }
    let flag = c.lw(this.wrapping_add(SETUP_IS_HOST));
    let state_i = state as i64;
    let msg_type = if flag == 0 {
        9u32
    } else {
        if state_i >= 5 && state_i < 7 {
            c.sw(this.wrapping_add(SETUP_STATE), 7);
        }
        8u32
    };
    with_stack(c, 0x80, |c, frame| -> R<u64> {
        c.sw(frame, msg_type as u64);
        c.sw(frame.wrapping_add(4), slot as u64);
        c.sw(frame.wrapping_add(8), value as u64);
        call_full(c, SETUP_MAN_SEND_PACKET, &[this_full, sx(frame), 0x14])?;
        let event = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            &[0x14, ALLOC_TAG_BRAG as u64, ALLOC_FLAGS as u64, 0],
        )?;
        let event_lo = event as u32;
        c.sw(event_lo, EVENT_TYPE_FC as u64);
        c.sw(event_lo.wrapping_add(4), VT_NET_EVENT_FC as u64);
        c.sw(event_lo.wrapping_add(8), 0);
        c.sw(event_lo.wrapping_add(0xc), slot as u64);
        c.sw(event_lo.wrapping_add(0x10), value as u64);
        let lobby = c.lw(gp(c, GP_LOBBY_MAN));
        let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_LIST));
        let node = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            &[0xc, ALLOC_TAG_NODE as u64, ALLOC_FLAGS as u64, 0],
        )?;
        let node_lo = node as u32;
        if sx(node_lo.wrapping_add(8)) != 0 {
            c.sw(node_lo.wrapping_add(8), event_lo as u64);
        }
        splice_list(c, node_lo, head as u32);
        Ok(head)
    })
}

// --- cSetupMan_SendQuit (0x00265768). ----------------------------------------------------------

/// `void cSetupMan_SendQuit(cSetupMan* self, int id)` (0x00265768): unless the setup state is
/// already 10, build/send the quit packet (allocating and queueing a 0x10c event when the whole
/// 64-bit id equals 0xf9), notify the lobby and set the state to 11. Returns the old body's
/// final `v0` (10 in state 10, else 11).
pub fn c_setup_man_send_quit(c: &mut Cpu, this_full: u64, id_full: u64) -> R<u64> {
    let this = this_full as u32;
    if c.lw(this.wrapping_add(SETUP_STATE)) == 0xa {
        return Ok(0xa);
    }
    with_stack(c, 0x70, |c, frame| -> R<u64> {
        let first_word = if id_full == QUIT_ID {
            let lobby = c.lw(gp(c, GP_LOBBY_MAN));
            let event = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                &[8, ALLOC_TAG_EVENT as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let event_lo = event as u32;
            c.sw(event_lo, EVENT_TYPE_QUIT as u64);
            c.sw(event_lo.wrapping_add(4), VT_NET_EVENT as u64);
            let head = c.lw((lobby as u32).wrapping_add(LOBBY_EVENT_LIST));
            c.sw(frame.wrapping_add(0x10), head);
            let node = call_full(
                c,
                EA_MEM_ALLOC_NAMED,
                &[0xc, ALLOC_TAG_NODE as u64, ALLOC_FLAGS as u64, 0],
            )?;
            let node_lo = node as u32;
            if sx(node_lo.wrapping_add(8)) != 0 {
                c.sw(node_lo.wrapping_add(8), event_lo as u64);
            }
            splice_list(c, node_lo, head as u32);
            QUIT_BUFFER_ID
        } else {
            id_full as u32
        };
        c.sw(frame, first_word as u64);
        c.sw(frame.wrapping_add(4), 0xffff_ffff);
        c.sw(frame.wrapping_add(8), 0);
        call_full(c, SETUP_MAN_SEND_PACKET, &[this_full, sx(frame), 0x14])?;
        let lobby = c.lw(gp(c, GP_LOBBY_MAN));
        call_full(c, LOBBY_MAN_CLEAR_CHALLENGE_LOCK, &[lobby, id_full])?;
        c.sw(this.wrapping_add(SETUP_STATE), 0xb);
        Ok(0xb)
    })
}

// --- cSharedLoginMan_Update (0x00265a68), held out of TYPED under Rule 4. ---------------------

/// `void cSharedLoginMan_Update(cSharedLoginMan* self)` (0x00265a68): advance the shared-login
/// state machine: call the card object's vtable slot 0x18, then for states below 0x17 dispatch
/// through the table at 0x480f40: the Do* stages run when the card is not busy (slot 0x58), the
/// poll stage stores `SLogin_Poll`'s result at `+4` and steps the state, and the last stages
/// pick the next state from the card's answer and `gp+0x850`. Returns the old body's final `v0`.
///
/// Held out of `TYPED` under Rule 4: the legacy `SLogin_Poll` writes the 4-byte status record in
/// the private frame at `sp+0` and the typed body reads it back to decide state+1 vs exit.
pub fn c_shared_login_man_update(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let card = c.lw(gp(c, GP_MEMCARD));
    card_vcall(c, card, CARD_VT_UPDATE, card, None)?;
    let state = c.lw(this.wrapping_add(SETUP_STATE));
    if !(state < 0x17) {
        return Ok(0);
    }
    let table_addr = MC_UPDATE_TABLE.wrapping_add((state as u32).wrapping_shl(2));
    let table_word = c.lw(table_addr);
    let t = table_word as u32;
    c.g[V0][0] = sx(MC_UPDATE_TABLE_VALUE);
    c.g[V1][0] = sx(table_addr);
    c.g[A0][0] = table_word;
    let do_arm = |c: &mut Cpu, stage: u32| -> R<u64> {
        let busy_card = c.lw(gp(c, GP_MEMCARD));
        let busy = card_vcall(c, busy_card, CARD_VT_IS_BUSY, busy_card, None)?;
        if busy != 0 {
            return Ok(busy);
        }
        call_full(c, stage, &[this_full])
    };
    match t {
        0x0026_5abc => do_arm(c, SHARED_LOGIN_MAN_DO_LOAD),
        0x0026_5aec => do_arm(c, SHARED_LOGIN_MAN_DO_UPDATE),
        0x0026_5b1c => do_arm(c, SHARED_LOGIN_MAN_DO_CREATE),
        0x0026_5b4c => do_arm(c, SHARED_LOGIN_MAN_DO_DELETE),
        0x0026_5b7c => do_arm(c, SHARED_LOGIN_MAN_DO_FINISH),
        0x0026_5bac => {
            let (poll_ret, status) = with_stack(c, 0x30, |c, frame| -> R<(u64, u64)> {
                c.sw(frame, 0);
                let ret = call_full(c, SLOGIN_POLL, &[sx(frame)])?;
                let status = if ret == 0 { c.lw(frame) } else { 0 };
                Ok((ret, status))
            })?;
            let nz = poll_ret != 0;
            c.sw(this.wrapping_add(4), poll_ret);
            if nz {
                let v0 = sx((c.lw(this.wrapping_add(SETUP_STATE)) as u32).wrapping_add(2));
                c.sw((this as u32).wrapping_add(SETUP_STATE), v0 as u64);
                Ok(v0)
            } else if status != 2 {
                Ok(2)
            } else {
                let v0 = sx((c.lw(this.wrapping_add(SETUP_STATE)) as u32).wrapping_add(1));
                c.sw((this as u32).wrapping_add(SETUP_STATE), v0 as u64);
                Ok(v0)
            }
        }
        0x0026_5be4 => {
            let busy_card = c.lw(gp(c, GP_MEMCARD));
            let busy = card_vcall(c, busy_card, CARD_VT_IS_BUSY, busy_card, None)?;
            if busy != 0 {
                return Ok(busy);
            }
            let card = c.lw(gp(c, GP_MEMCARD));
            card_vcall(c, card, CARD_VT_CHECK_DEVICE, 0, Some(card))
        }
        0x0026_5c28 => {
            let busy_card = c.lw(gp(c, GP_MEMCARD));
            let busy = card_vcall(c, busy_card, CARD_VT_IS_BUSY, busy_card, None)?;
            if busy != 0 {
                return Ok(busy);
            }
            let card = c.lw(gp(c, GP_MEMCARD));
            card_vcall(c, card, CARD_VT_FORMAT, card, None)?;
            c.sw(this.wrapping_add(SETUP_STATE), 0x14);
            Ok(0x14)
        }
        0x0026_5c68 => {
            let busy_card = c.lw(gp(c, GP_MEMCARD));
            let busy = card_vcall(c, busy_card, CARD_VT_IS_BUSY, busy_card, None)?;
            if busy != 0 {
                return Ok(busy);
            }
            let saved = c.lw(gp(c, GP_SAVED_RESULT));
            let v0 = if saved != 0 { 0x16u32 } else { 0x15u32 };
            c.sw((this as u32).wrapping_add(SETUP_STATE), v0 as u64);
            Ok(v0 as u64)
        }
        0x0026_5c9c => Ok(MC_UPDATE_TABLE_VALUE as u64),
        _ => {
            c.jump_out(t, MC_UPDATE_ENTRY, MC_UPDATE_END);
            Ok(c.g[V0][0])
        }
    }
}

// --- cSharedLoginMan_McPoll (0x00266358). ------------------------------------------------------

/// `int cSharedLoginMan_McPoll(int* status, int* result)` (0x00266358): clear `*result`, then by
/// the operation word at `gp+0x2e4`: mode 10 sets status 2 and result 0x800; modes 3, 15 and 16
/// set status 2; the others ask the card object (vtable slot 0x58) and set status 1 if it
/// answers non-zero. Otherwise status becomes 2, a port error is mapped through
/// `cSharedLoginMan_McMapError` and returned, and without one modes below 15 dispatch through
/// the table at 0x480fa0 (retry an info request, scan the directory entries for an available
/// one, hand back the saved result, or the card's vtable slot 0xa0 shifted left by 10).
pub fn c_shared_login_man_mc_poll(c: &mut Cpu, status: u32, result: u32) -> R<u64> {
    let mut status_ptr = status;
    let mut result_ptr = result;
    loop {
        wr32(c, result_ptr, 0);
        let mode_lw = c.lw(gp(c, GP_LOGIN_MODE));
        if mode_lw == 0xa {
            wr32(c, status_ptr, 2);
            wr32(c, result_ptr, MC_SAVED_RESULT_WORD);
            return Ok(0);
        }
        let mode_i = mode_lw as i64;
        let early_status2;
        if mode_i < 11 {
            if mode_lw == 3 {
                early_status2 = true;
            } else {
                early_status2 = false;
            }
        } else if mode_i < 17 {
            early_status2 = !(mode_i < 15);
        } else {
            early_status2 = false;
        }
        if early_status2 {
            wr32(c, status_ptr, 2);
            return Ok(0);
        }
        let card = c.lw(gp(c, GP_MEMCARD));
        let answered = card_vcall(c, card, CARD_VT_IS_BUSY, card, None)?;
        if answered != 0 {
            wr32(c, status_ptr, 1);
            return Ok(0);
        }
        wr32(c, status_ptr, 2);
        let card1 = c.lw(gp(c, GP_MEMCARD));
        let port1 = c.lw((card1 as u32).wrapping_add(CARD_DEVICE_WORD));
        let err1 = call_full(c, MEMCARD_GET_PORT_ERROR, &[card1, port1])?;
        let card2 = c.lw(gp(c, GP_MEMCARD));
        if err1 != 0 {
            let port2 = c.lw((card2 as u32).wrapping_add(CARD_DEVICE_WORD));
            let err2 = call_full(c, MEMCARD_GET_PORT_ERROR, &[card2, port2])?;
            return call_full(c, SHARED_LOGIN_MAN_MC_MAP_ERROR, &[err2]);
        }
        let mode2 = c.lw(gp(c, GP_LOGIN_MODE));
        if !(mode2 < 0xfu64) {
            return Ok(0);
        }
        let table_addr = MC_POLL_TABLE.wrapping_add((mode2 as u32).wrapping_shl(2));
        let table_word = c.lw(table_addr);
        let t = table_word as u32;
        c.g[V0][0] = sx(MC_POLL_TABLE);
        c.g[V1][0] = sx(table_addr);
        c.g[A0][0] = table_word;
        match t {
            0x0026_6358 => {
                if event_due(c) {
                    deliver_event_here(c, 0x0026_6358);
                }
                status_ptr = c.g[A0][0] as u32;
                result_ptr = c.g[A1][0] as u32;
            }
            0x0026_6454 => {
                let retries = c.lw(gp(c, GP_RETRIES));
                if (retries as i64) <= 0 {
                    c.sw(gp(c, GP_RETRY_FAILED), 1);
                    return Ok(0);
                }
                wr32(c, status_ptr, 1);
                let retries2 = c.lw(gp(c, GP_RETRIES));
                let card = c.lw(gp(c, GP_MEMCARD));
                let decremented = sx((retries2 as u32).wrapping_sub(1));
                let info = c.lw(gp(c, GP_INFO_ARG));
                c.sw(gp(c, GP_RETRIES), decremented);
                call_full(c, MEMCARD_REQUEST_GET_INFO_NOW, &[card, info])?;
                return Ok(0);
            }
            0x0026_648c => {
                let card = c.lw(gp(c, GP_MEMCARD));
                let count = c.lw((card as u32).wrapping_add(CARD_DIR_COUNT)) as i64;
                if count <= 0 {
                    wr32(c, result_ptr, 0);
                    return Ok(0);
                }
                let name_buf = sx(MC_DIR_NAME_BUF);
                let mut card_run = c.lw(gp(c, GP_MEMCARD));
                let mut index: u32 = 0;
                loop {
                    call_full(
                        c,
                        MEMCARD_GET_DIR_ENTRY_NAME,
                        &[card_run, sx(index), name_buf],
                    )?;
                    let available = call_full(c, SLOGIN_MC_IS_AVAILABLE_WRAPPER, &[name_buf])?;
                    let card_after = c.lw(gp(c, GP_MEMCARD));
                    if available != 0 {
                        wr32(c, result_ptr, 1);
                        return Ok(0);
                    }
                    index = index.wrapping_add(1);
                    let count_now = c.lw((card_after as u32).wrapping_add(CARD_DIR_COUNT)) as i64;
                    let more = (sx(index) as i64) < count_now;
                    if !more {
                        wr32(c, result_ptr, 0);
                        return Ok(0);
                    }
                    card_run = c.lw(gp(c, GP_MEMCARD));
                    if event_due(c) {
                        deliver_event_here(c, 0x0026_64b0);
                    }
                }
            }
            0x0026_64e8 | 0x0026_64f0 | 0x0026_64f8 => {
                let v = c.lw(gp(c, GP_SAVED_RESULT));
                c.sw(result_ptr, v);
                return Ok(0);
            }
            0x0026_6510 => {
                let card = c.lw(gp(c, GP_MEMCARD));
                let result = card_vcall(c, card, CARD_VT_GET_FREE_SPACE, card, None)?;
                let shifted = sx((result as u32).wrapping_shl(10));
                c.sw(result_ptr, shifted);
                return Ok(0);
            }
            0x0026_6530 => return Ok(0),
            _ => {
                c.jump_out(t, MC_POLL_ENTRY, MC_POLL_END);
                return Ok(c.g[V0][0]);
            }
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_setup_man_confirm_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_confirm_character(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_setup_man_host_recv_select(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_host_recv_select(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_setup_man_host_recv_confirm(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_host_recv_confirm(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_setup_man_send_brag_msg6(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_send_brag_msg6(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_c_setup_man_send_brag_msg8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_send_brag_msg8(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_c_setup_man_send_quit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_send_quit(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// Adapter of the held `cSharedLoginMan_Update` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_c_shared_login_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_shared_login_man_mc_poll(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_shared_login_man_mc_poll(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
///
/// `cSharedLoginMan_Update` (0x00265a68) is held out under Rule 4 (the legacy `SLogin_Poll`
/// status record in the private guest frame; see the module header); its old body stays
/// installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_5018,
        a_c_setup_man_confirm_character,
        "cSetupMan_ConfirmCharacter",
    ),
    (
        0x0026_5190,
        a_c_setup_man_host_recv_select,
        "cSetupMan_HostRecvSelect",
    ),
    (
        0x0026_5290,
        a_c_setup_man_host_recv_confirm,
        "cSetupMan_HostRecvConfirm",
    ),
    (
        0x0026_5458,
        a_c_setup_man_send_brag_msg6,
        "cSetupMan_SendBragMsg6",
    ),
    (
        0x0026_5568,
        a_c_setup_man_send_brag_msg8,
        "cSetupMan_SendBragMsg8",
    ),
    (0x0026_5768, a_c_setup_man_send_quit, "cSetupMan_SendQuit"),
    (
        0x0026_6358,
        a_c_shared_login_man_mc_poll,
        "cSharedLoginMan_McPoll",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_10`).
    const GATE: u32 = DATA + 0x2970;
    const MAGIC: u32 = 0x5e21_0028;

    // Script/counter/result words: DATA + 0x10000 .. 0x11000.
    const RESULT: u32 = DATA + 0x10000; // u64 final v0
    const CFG: u32 = DATA + 0x10040;
    const CFG_BUSY_CNT: u32 = 0x00;
    const CFG_PORT_CNT: u32 = 0x04;
    const CFG_WRAP_CNT: u32 = 0x08;
    const CFG_BUSY_SCRIPT: u32 = 0x10; // 8 u64
    const CFG_PORT_SCRIPT: u32 = 0x50; // 8 u64
    const CFG_WRAP_SCRIPT: u32 = 0x90; // 8 u64
    const CFG_LOCAL_RET: u32 = 0xd0;
    const CFG_REMOTE_RET: u32 = 0xd8;
    const CFG_MSG_RET: u32 = 0xe0;
    const CFG_SEND_RET: u32 = 0xe8;
    const CFG_UPDATE_RET: u32 = 0xf0;
    const CFG_STAGE_RET: u32 = 0xf8;
    const CFG_CHECK_RET: u32 = 0x100;
    const CFG_FORMAT_RET: u32 = 0x108;
    const CFG_FREE_RET: u32 = 0x110;
    const CFG_INFO_RET: u32 = 0x118;
    const CFG_MAP_RET: u32 = 0x120;
    const CFG_POLL_RET: u32 = 0x128;
    const CFG_POLL_STATUS: u32 = 0x130; // u32
    const CFG_MUTATE_STATE: u32 = 0x134; // u32
    const CFG_STATE_AFTER: u32 = 0x138; // u32
    const CFG_CLEAR_RET: u32 = 0x140;

    const JOURNAL: u32 = DATA + 0x10400; // +0x00: SendPacket 0x14 bytes
    const JOURNAL_MAP: u32 = DATA + 0x10480; // u64: McMapError a0 lane

    // Fixture objects: DATA + 0x20000 .. 0x30000.
    const SETUP: u32 = DATA + 0x20000;
    const LOBBY: u32 = DATA + 0x20200;
    const LIST_HEAD: u32 = DATA + 0x20300;
    const TAIL_NODE: u32 = LIST_HEAD + 0x80;
    const EVENT: u32 = DATA + 0x20400;
    const NODE: u32 = DATA + 0x20500;
    const CARD: u32 = DATA + 0x20600;
    const CARD_VT: u32 = DATA + 0x20700;
    const ATTR: u32 = DATA + 0x20900;
    const STATUS_OUT: u32 = DATA + 0x20a00;
    const RESULT_OUT: u32 = DATA + 0x20a40;

    // Real card vtable implementations (s08) used as virtual targets.
    const REAL_CARD_UPDATE: u32 = 0x002c_55d8;
    const REAL_CARD_CHECK_DEVICE: u32 = 0x002c_4480;
    const REAL_CARD_FORMAT: u32 = 0x002c_4368;
    const REAL_CARD_IS_BUSY: u32 = 0x002c_5140;
    const REAL_CARD_GET_FREE_SPACE: u32 = 0x002c_5338;

    fn gpo(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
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

    fn rnd64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn set_vslot(c: &mut Cpu, vt: u32, slot: i16, delta: i16, target: u32) {
        let at = vt.wrapping_add(slot as u32);
        c.bus.write16(at, delta as u16);
        c.bus.write32(at.wrapping_add(4), target);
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
        fake_set_local_character s07 OVERRIDE_00264CF0 f_00264cf0__generated |c| {
            if c.bus.read32(CFG + CFG_MUTATE_STATE) != 0 {
                let this = c.g[A0][0] as u32;
                let state_after = c.bus.read32(CFG + CFG_STATE_AFTER);
                c.bus.write32(this, state_after);
            }
            let v = cfg64(c, CFG_LOCAL_RET);
            answer64(c, v);
        };
        fake_set_remote_character s07 OVERRIDE_00264D80 f_00264d80__generated |c| {
            if c.bus.read32(CFG + CFG_MUTATE_STATE) != 0 {
                let this = c.g[A0][0] as u32;
                let state_after = c.bus.read32(CFG + CFG_STATE_AFTER);
                c.bus.write32(this, state_after);
            }
            let v = cfg64(c, CFG_REMOTE_RET);
            answer64(c, v);
        };
        fake_send_character_msg s07 OVERRIDE_00264E50 f_00264e50__generated |c| {
            let v = cfg64(c, CFG_MSG_RET);
            answer64(c, v);
        };
        fake_send_packet s07 OVERRIDE_00264BE8 f_00264be8__generated |c| {
            let src = c.g[A1][0] as u32;
            for i in 0..0x14u32 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(JOURNAL.wrapping_add(i), b);
            }
            let v = cfg64(c, CFG_SEND_RET);
            answer64(c, v);
        };
        fake_clear_challenge_lock s06 OVERRIDE_0025F740 f_0025f740__generated |c| {
            let v = cfg64(c, CFG_CLEAR_RET);
            answer64(c, v);
        };
        fake_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let size = c.g[A0][0] as u32;
            let p = if size == 8 || size == 0x10 || size == 0x14 {
                EVENT
            } else if size == 0xc {
                NODE
            } else {
                SETUP + 0x100
            };
            answer64(c, p as u64);
        };
        fake_do_load s07 OVERRIDE_00265D98 f_00265d98__generated |c| {
            let v = cfg64(c, CFG_STAGE_RET);
            answer64(c, v);
        };
        fake_do_update s07 OVERRIDE_00265E40 f_00265e40__generated |c| {
            let v = cfg64(c, CFG_STAGE_RET);
            answer64(c, v);
        };
        fake_do_create s07 OVERRIDE_00265E80 f_00265e80__generated |c| {
            let v = cfg64(c, CFG_STAGE_RET);
            answer64(c, v);
        };
        fake_do_delete s07 OVERRIDE_00265EC8 f_00265ec8__generated |c| {
            let v = cfg64(c, CFG_STAGE_RET);
            answer64(c, v);
        };
        fake_do_finish s07 OVERRIDE_00265F00 f_00265f00__generated |c| {
            let v = cfg64(c, CFG_STAGE_RET);
            answer64(c, v);
        };
        fake_slogin_poll s14 OVERRIDE_003F80E0 f_003f80e0__generated |c| {
            let status = c.bus.read32(CFG + CFG_POLL_STATUS);
            let ptr = c.g[A0][0] as u32;
            if ptr != 0 {
                c.bus.write32(ptr, status);
            }
            let v = cfg64(c, CFG_POLL_RET);
            answer64(c, v);
        };
        fake_mc_map_error s07 OVERRIDE_00266578 f_00266578__generated |c| {
            c.bus.write64(JOURNAL_MAP, c.g[A0][0]);
            let v = cfg64(c, CFG_MAP_RET);
            answer64(c, v);
        };
        fake_get_port_error s08 OVERRIDE_002C51D0 f_002c51d0__generated |c| {
            let n = c.bus.read32(CFG + CFG_PORT_CNT);
            c.bus.write32(CFG + CFG_PORT_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_PORT_SCRIPT + 8 * (n % 8));
            answer64(c, v);
        };
        fake_request_get_info_now s08 OVERRIDE_002C67E8 f_002c67e8__generated |c| {
            let v = cfg64(c, CFG_INFO_RET);
            answer64(c, v);
        };
        fake_get_dir_entry_name s08 OVERRIDE_002C68C8 f_002c68c8__generated |c| {
            let idx = c.g[A1][0] as u32;
            let buf = c.g[A2][0] as u32;
            c.bus.write8(buf, 0x30u8.wrapping_add((idx & 7) as u8));
            c.bus.write8(buf.wrapping_add(1), 0);
            answer64(c, 0);
        };
        fake_is_available s14 OVERRIDE_003FA360 f_003fa360__generated |c| {
            let n = c.bus.read32(CFG + CFG_WRAP_CNT);
            c.bus.write32(CFG + CFG_WRAP_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_WRAP_SCRIPT + 8 * (n % 8));
            answer64(c, v);
        };
        fake_card_update s08 OVERRIDE_002C55D8 f_002c55d8__generated |c| {
            let v = cfg64(c, CFG_UPDATE_RET);
            answer64(c, v);
        };
        fake_card_check_device s08 OVERRIDE_002C4480 f_002c4480__generated |c| {
            let v = cfg64(c, CFG_CHECK_RET);
            answer64(c, v);
        };
        fake_card_format s08 OVERRIDE_002C4368 f_002c4368__generated |c| {
            let v = cfg64(c, CFG_FORMAT_RET);
            answer64(c, v);
        };
        fake_card_is_busy s08 OVERRIDE_002C5140 f_002c5140__generated |c| {
            let n = c.bus.read32(CFG + CFG_BUSY_CNT);
            c.bus.write32(CFG + CFG_BUSY_CNT, n.wrapping_add(1));
            let v = cfg64(c, CFG_BUSY_SCRIPT + 8 * (n % 8));
            answer64(c, v);
        };
        fake_card_get_free_space s08 OVERRIDE_002C5338 f_002c5338__generated |c| {
            let v = cfg64(c, CFG_FREE_RET);
            answer64(c, v);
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
        for i in 0..0x40u32 {
            c.bus.write64(CFG + 8 * i, 0);
            c.bus.write64(JOURNAL + 8 * i, 0);
        }
        r
    }

    fn setup_man_base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = base(c, seed, entry);
        fill(c, &mut r, SETUP, 0x200 / 4);
        fill(c, &mut r, LOBBY, 0x100 / 4);
        fill(c, &mut r, LIST_HEAD, 0x100 / 4);
        fill(c, &mut r, EVENT, 0x40 / 4);
        fill(c, &mut r, NODE, 0x40 / 4);
        put32(c, LOBBY + LOBBY_EVENT_LIST, LIST_HEAD);
        put32(c, LIST_HEAD + 4, TAIL_NODE);
        put32(c, TAIL_NODE, 0);
        put32(c, gpo(GP_LOBBY_MAN), LOBBY);
        r
    }

    fn self_full(seed: u32, r: &mut Rng) -> u64 {
        let hi = match seed % 4 {
            0 => 0u64,
            1 => r.next_u32() as u64,
            2 => 0xdead_beef_0000_0000,
            _ => 0xffff_ffff_0000_0000,
        };
        (hi << 32) | SETUP as u64
    }

    fn full_lane(low: u32, seed: u32, r: &mut Rng) -> u64 {
        let hi = match seed % 3 {
            0 => 0u64,
            1 => r.next_u32() as u64,
            _ => 0x8000_0000_0000_0000,
        };
        (hi << 32) | low as u64
    }

    fn card_base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = base(c, seed, entry);
        elf_image(c);
        fill(c, &mut r, CARD, 0x100 / 4);
        fill(c, &mut r, CARD_VT, 0x200 / 4);
        fill(c, &mut r, SETUP, 0x200 / 4);
        put32(c, CARD, CARD_VT);
        put32(c, CARD + CARD_DEVICE_WORD, r.next_u32());
        put32(c, gpo(GP_MEMCARD), CARD);
        let deltas = [0i16, 4, -4, 8, -8];
        set_vslot(
            c,
            CARD_VT,
            CARD_VT_UPDATE as i16,
            deltas[(seed as usize) % 5],
            REAL_CARD_UPDATE,
        );
        set_vslot(
            c,
            CARD_VT,
            CARD_VT_CHECK_DEVICE as i16,
            deltas[(seed as usize / 5) % 5],
            REAL_CARD_CHECK_DEVICE,
        );
        set_vslot(
            c,
            CARD_VT,
            CARD_VT_FORMAT as i16,
            deltas[(seed as usize / 7) % 5],
            REAL_CARD_FORMAT,
        );
        set_vslot(
            c,
            CARD_VT,
            CARD_VT_IS_BUSY as i16,
            deltas[(seed as usize / 3) % 5],
            REAL_CARD_IS_BUSY,
        );
        set_vslot(
            c,
            CARD_VT,
            CARD_VT_GET_FREE_SPACE as i16,
            deltas[(seed as usize / 11) % 5],
            REAL_CARD_GET_FREE_SPACE,
        );
        r
    }

    // --- cSetupMan_ConfirmCharacter. -------------------------------------------------------
    // Branches: host flag clear (SendCharacterMsg(3) only, whole 64-bit answer returned) and set
    // (signed state <= 0 / 1..2 stored 4 / 3 stored 5 / >3 unchanged; SetLocalCharacter returning
    // a mutated state that SendCharacterMsg must re-read; 8-byte 0xf4 event and 12-byte node
    // allocation, splice into the lobby list; list-head word returned).

    wrapped!(old_confirm_character, ssx3_ee::s07::f_00265018__generated);
    wrapped!(new_confirm_character, a_c_setup_man_confirm_character);

    #[test]
    fn c_setup_man_confirm_character_boundary() {
        fakes::boundary(
            old_confirm_character,
            new_confirm_character,
            72,
            &|c, seed| {
                let mut r = setup_man_base(c, seed, 0x0026_5018);
                let host = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    4 => 0,
                    _ => r.next_u32() | 1,
                };
                let _host = if seed % 12 == 4 {
                    r.next_u32() | 1
                } else {
                    host
                };
                let states = [0u32, 1, 2, 3, 4, 5, 12, 0x8000_0000, 0xffff_ffff];
                let state = states[(seed as usize) % states.len()];
                let host_sel = (seed as usize / states.len()) % 4;
                let host = match host_sel {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                put32(c, SETUP + SETUP_IS_HOST, host);
                put32(c, SETUP + SETUP_STATE, state);
                put32(c, CFG + CFG_MUTATE_STATE, ((seed as usize / 36) % 2) as u32);
                put32(c, CFG + CFG_STATE_AFTER, r.next_u32());
                put64(c, CFG + CFG_LOCAL_RET, rnd64(&mut r));
                put64(c, CFG + CFG_MSG_RET, rnd64(&mut r));
                let this = self_full(seed, &mut r);
                let rider = full_lane(r.next_u32(), seed / 2, &mut r);
                c.g[A0][0] = this;
                c.g[A1][0] = rider;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                arm(c);
            },
        );
    }

    // --- cSetupMan_HostRecvSelect. ---------------------------------------------------------
    // Branches: signed state 1 stored 2, state 2 and other states unchanged; the caller's
    // whole 64-bit a2 attribute pointer forwarded to SetRemoteCharacter; state mutated by that
    // call and re-read for SendCharacterMsg(1); 8-byte 0xf3 event and node splice; head returned.

    wrapped!(old_host_recv_select, ssx3_ee::s07::f_00265190__generated);
    wrapped!(new_host_recv_select, a_c_setup_man_host_recv_select);

    #[test]
    fn c_setup_man_host_recv_select_boundary() {
        fakes::boundary(
            old_host_recv_select,
            new_host_recv_select,
            64,
            &|c, seed| {
                let mut r = setup_man_base(c, seed, 0x0026_5190);
                fill(c, &mut r, ATTR, 0x20 / 4);
                let states = [2u32, 1, 0, 3, 4, 0x8000_0000, 0xffff_ffff];
                put32(
                    c,
                    SETUP + SETUP_STATE,
                    states[(seed as usize) % states.len()],
                );
                put32(c, CFG + CFG_MUTATE_STATE, ((seed / 7) % 2) as u32);
                put32(c, CFG + CFG_STATE_AFTER, r.next_u32());
                put64(c, CFG + CFG_REMOTE_RET, rnd64(&mut r));
                put64(c, CFG + CFG_MSG_RET, rnd64(&mut r));
                let this = self_full(seed, &mut r);
                let rider = full_lane(r.next_u32(), seed, &mut r);
                let attributes = match seed % 5 {
                    0 => 0u64,
                    1 => sx(ATTR) | (0xdead_beef_0000_0000u64),
                    2 => sx(ATTR) | (r.next_u32() as u64) << 32,
                    3 => sx(ATTR + 1),
                    _ => full_lane(ATTR, seed / 3, &mut r),
                };
                c.g[A0][0] = this;
                c.g[A1][0] = rider;
                c.g[A2][0] = attributes;
                c.g[A3][0] = r.next_u32() as u64;
                arm(c);
            },
        );
    }

    // --- cSetupMan_HostRecvConfirm. --------------------------------------------------------
    // Branches: signed state <= 0 unchanged, 1..2 stored 3, 3/5 unchanged, 4 stored 5;
    // SetRemoteCharacter with a zero third argument; state mutated and re-read for
    // SendCharacterMsg(3); 8-byte 0xf5 event and node splice; head returned.

    wrapped!(old_host_recv_confirm, ssx3_ee::s07::f_00265290__generated);
    wrapped!(new_host_recv_confirm, a_c_setup_man_host_recv_confirm);

    #[test]
    fn c_setup_man_host_recv_confirm_boundary() {
        fakes::boundary(
            old_host_recv_confirm,
            new_host_recv_confirm,
            64,
            &|c, seed| {
                let mut r = setup_man_base(c, seed, 0x0026_5290);
                let states = [
                    0u32,
                    1,
                    2,
                    3,
                    4,
                    5,
                    12,
                    0x8000_0000,
                    0xffff_ffff,
                    0x7fff_ffff,
                ];
                put32(
                    c,
                    SETUP + SETUP_STATE,
                    states[(seed as usize) % states.len()],
                );
                put32(
                    c,
                    SETUP + SETUP_IS_HOST,
                    if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
                );
                put32(c, CFG + CFG_MUTATE_STATE, ((seed / 5) % 2) as u32);
                put32(c, CFG + CFG_STATE_AFTER, r.next_u32());
                put64(c, CFG + CFG_REMOTE_RET, rnd64(&mut r));
                put64(c, CFG + CFG_MSG_RET, rnd64(&mut r));
                let this = self_full(seed, &mut r);
                let rider = full_lane(r.next_u32(), seed / 2, &mut r);
                c.g[A0][0] = this;
                c.g[A1][0] = rider;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                arm(c);
            },
        );
    }

    // --- cSetupMan_SendBragMsg6. -----------------------------------------------------------
    // Branches: state 12 early (12 returned); host flag clear (type 7); host signed state < 5
    // (type 6), 5..6 (stored 7, type 6), >= 7 (type 6); 20-byte {type, id, state} SendPacket
    // buffer journaled; 0xfb event (type/vtable/0/id) and node splice; head returned.

    wrapped!(old_brag6, ssx3_ee::s07::f_00265458__generated);
    wrapped!(new_brag6, a_c_setup_man_send_brag_msg6);

    #[test]
    fn c_setup_man_send_brag_msg6_boundary() {
        fakes::boundary(old_brag6, new_brag6, 80, &|c, seed| {
            let mut r = setup_man_base(c, seed, 0x0026_5458);
            let states = [
                12u32,
                0,
                4,
                5,
                6,
                7,
                9,
                13,
                0x7fff_ffff,
                0x8000_0000,
                0xffff_ffff,
                3,
            ];
            put32(
                c,
                SETUP + SETUP_STATE,
                states[(seed as usize) % states.len()],
            );
            let host = match (seed as usize / states.len()) % 4 {
                0 => 0u32,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            put32(c, SETUP + SETUP_IS_HOST, host);
            put64(c, CFG + CFG_SEND_RET, rnd64(&mut r));
            let this = self_full(seed, &mut r);
            c.g[A0][0] = this;
            c.g[A1][0] = full_lane(r.next_u32(), seed, &mut r);
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
            arm(c);
        });
    }

    // --- cSetupMan_SendBragMsg8. -----------------------------------------------------------
    // Branches: state 12 early (12 returned); host flag clear (type 9); host signed state < 5
    // (type 8), 5..6 (stored 7, type 8), >= 7 (type 8); 20-byte {type, slot, value} SendPacket
    // buffer journaled; 0xfc event (type/vtable/0/slot/value) and node splice; head returned.

    wrapped!(old_brag8, ssx3_ee::s07::f_00265568__generated);
    wrapped!(new_brag8, a_c_setup_man_send_brag_msg8);

    #[test]
    fn c_setup_man_send_brag_msg8_boundary() {
        fakes::boundary(old_brag8, new_brag8, 80, &|c, seed| {
            let mut r = setup_man_base(c, seed, 0x0026_5568);
            let states = [
                12u32,
                0,
                4,
                5,
                6,
                7,
                9,
                13,
                0x7fff_ffff,
                0x8000_0000,
                0xffff_ffff,
                3,
            ];
            put32(
                c,
                SETUP + SETUP_STATE,
                states[(seed as usize) % states.len()],
            );
            let host = match (seed as usize / states.len()) % 4 {
                0 => 0u32,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            put32(c, SETUP + SETUP_IS_HOST, host);
            put64(c, CFG + CFG_SEND_RET, rnd64(&mut r));
            let this = self_full(seed, &mut r);
            c.g[A0][0] = this;
            c.g[A1][0] = full_lane(r.next_u32(), seed, &mut r);
            c.g[A2][0] = full_lane(r.next_u32(), seed / 2, &mut r);
            c.g[A3][0] = r.next_u32() as u64;
            arm(c);
        });
    }

    // --- cSetupMan_SendQuit. ---------------------------------------------------------------
    // Branches: state 10 early (10 returned, no calls); whole 64-bit id == 0xf9 (8-byte 0x10c
    // event queued, SendPacket buffer word 0xf8) and id with low word 0xf9 but nonzero high word
    // or other ids (no event, buffer word id low); 20-byte {word, 0xffffffff, 0} packet journaled;
    // ClearChallengeLock with whole 64-bit id; state stored 11.

    wrapped!(old_send_quit, ssx3_ee::s07::f_00265768__generated);
    wrapped!(new_send_quit, a_c_setup_man_send_quit);

    #[test]
    fn c_setup_man_send_quit_boundary() {
        fakes::boundary(old_send_quit, new_send_quit, 80, &|c, seed| {
            let mut r = setup_man_base(c, seed, 0x0026_5768);
            let states = [10u32, 0, 1, 5, 11, 12, 0x8000_0000, 0xffff_ffff, 9, 14];
            put32(
                c,
                SETUP + SETUP_STATE,
                states[(seed as usize) % states.len()],
            );
            put32(c, SETUP + SETUP_IS_HOST, r.next_u32());
            let id = match seed % 8 {
                0 => 0xf9u64,
                1 => 0x0000_0001_0000_00f9u64,
                2 => 0x42,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x0000_0000_8000_0000,
                5 => 0x1234_5678_0000_00f8,
                6 => (r.next_u32() as u64) << 32 | 0xf9,
                _ => rnd64(&mut r),
            };
            put64(c, CFG + CFG_SEND_RET, rnd64(&mut r));
            put64(c, CFG + CFG_CLEAR_RET, rnd64(&mut r));
            let this = self_full(seed, &mut r);
            c.g[A0][0] = this;
            c.g[A1][0] = id;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
            arm(c);
        });
    }

    // --- cSharedLoginMan_Update (held under Rule 4). ---------------------------------------
    // Branches: all real table states 0..22 (slot 0x18 call always; out-of-range 23/0x80000000/
    // 0xffffffff return 0; DoLoad/Update/Create/Delete/Finish with busy 0/1/high-word-only;
    // poll arm with SLogin_Poll nonzero/high-only-nonzero, zero with status 2 vs !=2; card slot
    // 0x28 CheckDevice, 0x40 Format (state stored 20), 0x58 busy stage and 0x68 (state 0x15/0x16
    // from gp+0x850); 0x265c9c returns the table base; forged table word leaves through jump_out.

    wrapped!(old_login_update, ssx3_ee::s07::f_00265a68__generated);
    wrapped!(new_login_update, a_c_shared_login_man_update);

    #[test]
    fn c_shared_login_man_update_boundary() {
        fakes::boundary(old_login_update, new_login_update, 130, &|c, seed| {
            let mut r = card_base(c, seed, 0x0026_5a68);
            let states = [
                0u32,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                8,
                9,
                10,
                11,
                12,
                13,
                14,
                15,
                16,
                17,
                18,
                19,
                20,
                21,
                22,
                23,
                0x8000_0000,
                0xffff_ffff,
            ];
            if seed < 104 {
                let state = states[(seed as usize) % states.len()];
                let round = (seed / 26) % 4;
                put32(c, SETUP + SETUP_STATE, state);
                let busy = match round {
                    0 | 2 => 0u64,
                    1 => 1,
                    _ => 1u64 << 32,
                };
                put64(c, CFG + CFG_BUSY_SCRIPT, busy);
                put64(
                    c,
                    CFG + CFG_POLL_RET,
                    match round {
                        0 | 1 => 0,
                        2 => 1,
                        _ => 1u64 << 32,
                    },
                );
                put32(
                    c,
                    CFG + CFG_POLL_STATUS,
                    match round {
                        0 => 2,
                        1 => 1,
                        2 => 0,
                        _ => 2,
                    },
                );
                let saved = match round {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, gpo(GP_SAVED_RESULT), saved);
            } else {
                let state = (seed - 104) as u32 % 23;
                put32(c, SETUP + SETUP_STATE, state);
                put64(c, CFG + CFG_BUSY_SCRIPT, 0);
                put32(c, MC_UPDATE_TABLE.wrapping_add(4 * state), 0x0014_06c0);
            }
            put64(c, CFG + CFG_UPDATE_RET, rnd64(&mut r));
            put64(c, CFG + CFG_STAGE_RET, rnd64(&mut r));
            put64(c, CFG + CFG_CHECK_RET, rnd64(&mut r));
            put64(c, CFG + CFG_FORMAT_RET, rnd64(&mut r));
            put64(c, CFG + CFG_FREE_RET, rnd64(&mut r));
            put64(c, CFG + CFG_MAP_RET, rnd64(&mut r));
            put64(c, CFG + CFG_INFO_RET, rnd64(&mut r));
            let this = self_full(seed, &mut r);
            c.g[A0][0] = this;
            c.g[A1][0] = full_lane(r.next_u32(), seed, &mut r);
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
            arm(c);
        });
    }

    // --- cSharedLoginMan_McPoll. -----------------------------------------------------------
    // Branches: mode 10 (status 2, result 0x800), modes 3/15/16 (status 2), other modes ask card
    // slot 0x58: answered non-zero (full 64-bit, including high-word-only) sets status 1;
    // zero sets status 2, first GetPortError zero -> mode<15 unsigned table dispatch (retry
    // with retries <= 0 vs > 0, directory scan count <= 0 and found/not-found over entries, saved
    // result words, slot 0xa0 << 10 result, return-zero); first GetPortError non-zero -> second
    // call and McMapError with the whole 64-bit error; mode >=15 unsigned after no error returns
    // 0; table word entry 0x266358 restarts the poll re-reading a0/a1; forged table word leaves
    // through jump_out.

    wrapped!(old_mc_poll, ssx3_ee::s07::f_00266358__generated);
    wrapped!(new_mc_poll, a_c_shared_login_man_mc_poll);

    #[test]
    fn c_shared_login_man_mc_poll_boundary() {
        fakes::boundary(old_mc_poll, new_mc_poll, 144, &|c, seed| {
            let mut r = card_base(c, seed, 0x0026_6358);
            const MODES: [u32; 18] = [
                0xa,
                3,
                15,
                16,
                0,
                1,
                2,
                4,
                5,
                6,
                7,
                8,
                9,
                11,
                12,
                14,
                17,
                0xffff_ffff,
            ];
            let special_forged = seed >= 120 && seed < 128;
            let special_restart = seed >= 128;
            let idx = (seed % 108) as usize;
            let mut mode = MODES[idx % MODES.len()];
            let scen = (idx / MODES.len()) % 6;
            if mode == 0xffff_ffff && scen % 2 == 1 {
                mode = 0x8000_0000;
            }
            let mut answered = 0u64;
            let mut err1 = 0u64;
            let mut err2 = sx((-3i32) as u32);
            let retries: u32;
            let mut count: u32;
            let mut found_script = [0u64; 8];
            match scen {
                0 => {
                    retries = 0;
                    count = 1;
                    found_script[0] = 1u64 << 32;
                }
                1 => {
                    retries = 1;
                    count = 2;
                    found_script[1] = 1;
                }
                2 => {
                    retries = 0x8000_0000;
                    count = 3;
                }
                3 => {
                    answered = 1u64 << 32;
                    retries = 0;
                    count = 1;
                }
                4 => {
                    err1 = sx((-3i32) as u32);
                    err2 = sx((-3i32) as u32);
                    retries = 0;
                    count = 1;
                }
                _ => {
                    err1 = 1u64 << 32;
                    err2 = 0x1234_5678_0000_0000;
                    retries = 0;
                    count = 1;
                }
            }
            if special_forged {
                const FORGED_MODES: [u32; 7] = [0, 1, 2, 5, 6, 9, 14];
                mode = FORGED_MODES[((seed - 120) as usize) % FORGED_MODES.len()];
                answered = 0;
                err1 = 0;
                count = 1;
            }
            if special_restart {
                mode = 0;
                answered = 0;
                err1 = 0;
                err2 = sx((-3i32) as u32);
                count = 1;
            }
            put32(c, gpo(GP_LOGIN_MODE), mode);
            put32(c, gpo(GP_INFO_ARG), r.next_u32() & 1);
            put32(c, gpo(GP_RETRY_FAILED), r.next_u32());
            put32(c, gpo(GP_RETRIES), retries);
            put32(c, gpo(GP_SAVED_RESULT), r.next_u32());
            put32(c, CARD + CARD_DIR_COUNT, count);
            put32(c, CARD + CARD_DEVICE_WORD, r.next_u32() & 1);

            put64(c, CFG + CFG_BUSY_SCRIPT, answered);
            put64(c, CFG + CFG_BUSY_SCRIPT + 8, answered);
            put64(c, CFG + CFG_PORT_SCRIPT, err1);
            put64(c, CFG + CFG_PORT_SCRIPT + 8, err2);
            put64(c, CFG + CFG_PORT_SCRIPT + 16, err2);
            if special_forged {
                put64(c, CFG + CFG_BUSY_SCRIPT, 0);
                put64(c, CFG + CFG_BUSY_SCRIPT + 8, 0);
                put64(c, CFG + CFG_PORT_SCRIPT, 0);
                put64(c, CFG + CFG_PORT_SCRIPT + 8, err2);
                put64(c, CFG + CFG_PORT_SCRIPT + 16, err2);
                put32(c, MC_POLL_TABLE.wrapping_add(4 * mode), 0x0014_06c0);
            } else if special_restart {
                put32(c, MC_POLL_TABLE.wrapping_add(4 * mode), 0x0026_6358);
                put32(c, CARD + CARD_DEVICE_WORD, 0);
                put64(c, CFG + CFG_BUSY_SCRIPT, 0);
                put64(c, CFG + CFG_BUSY_SCRIPT + 8, 0);
                put64(c, CFG + CFG_PORT_SCRIPT, 0);
                put64(c, CFG + CFG_PORT_SCRIPT + 8, sx((-3i32) as u32));
                put64(c, CFG + CFG_PORT_SCRIPT + 16, sx((-3i32) as u32));
            }
            for i in 0..8u32 {
                put64(c, CFG + CFG_WRAP_SCRIPT + 8 * i, found_script[i as usize]);
            }
            put64(c, CFG + CFG_FREE_RET, rnd64(&mut r));
            put64(c, CFG + CFG_MAP_RET, rnd64(&mut r));
            put64(c, CFG + CFG_INFO_RET, rnd64(&mut r));
            put64(c, CFG + CFG_SEND_RET, rnd64(&mut r));

            c.g[A0][0] = STATUS_OUT as u64;
            c.g[A1][0] = RESULT_OUT as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
            arm(c);
        });
    }
}
