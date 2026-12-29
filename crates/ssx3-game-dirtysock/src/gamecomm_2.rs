//! `gamecomm_2` (dirtysock, `src/dirtysock/gamecomm.cpp`), native (cluster n21, list
//! `list-n21-dirtysock-gamecomm-2`): the race-sync reset, result-flag latch and countdown ticks,
//! the connection check, the session teardown and quit countdown, and the receive-ring pop/drain
//! pair.
//!
//! The `cGameComm` object stays in guest RAM at its real address and layout because other areas
//! and still register-level bodies read it; fields are reached through the named offsets below
//! (C++ names from `include/online/gamecomm.h`). Calls to every other function stay `gcall` by
//! address (same-unit calls included) so the call logs match the generated twins'.
//!
//! `cGameComm_Update` (0x002570d8) is typed here (cluster n47). The ping phase takes each queued
//! reply with the owned `lobbyapi_2::proto_ping_reply` core (header words and payload as Rust
//! values, so no `0x100` payload or 16-byte header lives on the guest stack), compares the payload
//! with the ping-server tag in Rust and walks the known ping ids; the two ping loops keep their
//! event back edges (`0x257110`, `0x257158`). The state machine is the two 16-way tables of the
//! old body (server / client order); every callee stays a `gcall` by address.
//!
//! `cGameComm_ReceivePackets` is a drain loop whose back edge at `0x00257d00` keeps its event
//! check; it keeps no stack frame and its state in Rust: nothing resumes it at the drain head any
//! more (under the frame driver an event never unwinds; outside it an unwind ends the run), so
//! that PC halts with a message.
//! No kernel services are used or dropped. Floats: `cGameComm_CheckConnection` compares the stall
//! timer against `3600.0f` with `FpuF32` (`c.le.s`). Not reproduced on purpose: cycle charges,
//! stack frames and saved registers (the old resumable `ReceivePackets` frame included), event
//! timing (native code charges no cycles), and stale argument lanes for callees that ignore them.

use crate::abi::{arg, arg64, div, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::lobbyapi_2::proto_ping_reply;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::GameModule;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const C_COMM_SYSTEM_GET_CHANNEL_STATUS: u32 = 0x0025_5e40;
const UI_STATE_MGR_GET_ACTIVE_STATE: u32 = 0x0039_fa88;
const GAME_UI_OPEN_SCREEN: u32 = 0x0020_ab50;
const C_GAME_COMM_RECEIVE_PACKETS: u32 = 0x0025_7cd8;
const C_GAME_COMM_FREE_PACKET: u32 = 0x0025_81b8;
const C_GAME_COMM_ALLOC_PACKET: u32 = 0x0025_8188;
const C_COMM_SYSTEM_CHANNEL_RECV: u32 = 0x0025_5dc0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const C_GAME_COMM_SET_STATE: u32 = 0x0025_7038;
const C_GAME_COMM_CHECK_CONNECTION: u32 = 0x0025_77c8;
const C_GAME_COMM_FLUSH_SEND_QUEUE: u32 = 0x0025_7dc0;
const C_GAME_COMM_PROCESS_CONTROL_PACKETS: u32 = 0x0025_7f98;
const C_GAME_COMM_RECV_BULK_DATA: u32 = 0x0025_81f8;
const C_GAME_COMM_SEND_BULK_DATA: u32 = 0x0025_82a0;
const C_GAME_COMM_IS_TIMER_A124_IDLE: u32 = 0x0025_81d8;
const C_GAME_COMM_IS_TIMER_B12C_IDLE: u32 = 0x0025_8280;
const C_COMM_SYSTEM_GET_CHANNEL_LATENCY: u32 = 0x0025_5d88;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NETWORK_INT_PACK_PLAYER_DATA: u32 = 0x0014_e2c8;
const BE_NETWORK_INT_UNPACK_PLAYER_DATA: u32 = 0x0014_e5c8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// GP-relative globals: the app (`gp - 0x848`), the comm system (`gp - 0x238`), the VOIP manager
/// (`gp + 0x304`), the quit-screen saved word (`gp - 0x6a0`) and its index (`gp - 0x69c`).
const GP_APP: u32 = 0x848;
const GP_CONN: u32 = 0x238;
const GP_VOIP: u32 = 0x304;
const GP_QUIT_SAVED: u32 = 0x6a0;
const GP_QUIT_INDEX: u32 = 0x69c;
/// The per-tick ping-stall step (`.lit4`, `gp - 0x4b78`) and the ping-server tag (`0x481380`).
const GP_STALL_STEP: u32 = 0x4b78;
const PING_TAG: u32 = 0x0048_1380;

/// Application and game-module fields: game module (`app + 0x84`), the UI state manager's list
/// (`game + 0x48`) and the AI race manager (`game + 0x224`).
const APP_GAME_MODULE: u32 = 0x84;
/// The application's BE library pointer (`app + 0x78`), whose interface 7 drives the handshake.
const APP_BE_LIBRARY: u32 = 0x78;
#[cfg(test)]
const GAME_UI_STATE: u32 = 0x48;
#[cfg(test)]
const GAME_RACE_MANAGER: u32 = 0x224;

/// The word read while opening the quit screen (`0x00440000 + 0x2900`) and the quit-screen table
/// (`0x00530000 + 0x66e8`).
const QUIT_SAVED_SOURCE: u32 = 0x0044_2924;
const QUIT_SCREEN_TABLE: u32 = 0x0053_66e8;

/// `cGameComm` fields.
const C_CONNECTED: u32 = 0x0;
const C_ERROR: u32 = 0x4;
const C_DISPLAY_ERROR: u32 = 0x8;
const C_DESYNC: u32 = 0xc;
const C_LOCAL_DISCONNECTED: u32 = 0x10;
const C_REMOTE_DISCONNECTED: u32 = 0x14;
const C_COMM_ERROR_WAS_SIGNIFICANT: u32 = 0x18;
const C_RESULT_STATE: u32 = 0x1c;
const C_RESULT_FLAGS: u32 = 0x20;
const C_CHEATING: u32 = 0x24;
const C_CHEATING_1: u32 = 0x28;
const C_LINK_TIMED_OUT: u32 = 0x2c;
const C_COMM_ERROR: u32 = 0x30;
const C_LOCAL_END_TIME: u32 = 0x38;
const C_SYNC_INPUT: u32 = 0x40;
const C_ALONE: u32 = 0x48;
const C_PAUSE_COUNT: u32 = 0x4c;
const C_PAUSE_COUNT_1: u32 = 0x50;
const C_LOCAL_UNPLUG_COUNT: u32 = 0x54;
const C_REMOTE_UNPLUG_COUNT: u32 = 0x58;
const C_SYNC_INPUT_DELAY: u32 = 0x5c;
const C_WAITING_TIMER: u32 = 0x60;
const C_OVERLAY_TIMEOUT: u32 = 0x64;
const C_PAUSE_TIMEOUT: u32 = 0x68;
const C_CHANNEL: u32 = 0x6c;
const C_STATE: u32 = 0x70;
const C_PAUSE_MENU: u32 = 0x74;
const C_PAUSE_MENU_PEER: u32 = 0x78;
const C_GAME_START_GATE: u32 = 0x7c;
const C_RACE_IN_PROGRESS: u32 = 0x80;
const C_WAITING_MESSAGE: u32 = 0x84;
const C_REMOTE_EXIT_GAME: u32 = 0x88;
const C_REMOTE_END_GAME: u32 = 0x8c;
const C_AT_FINISH_LINE: u32 = 0x90;
const C_LINK_TIMEOUT: u32 = 0x94;
const C_LOCAL_FINISHED_RACE: u32 = 0xa0;
const C_REMOTE_FINISHED_RACE: u32 = 0xa4;
const C_STALL_THRESHOLD: u32 = 0xa8;
const C_LOADING: u32 = 0xac;
const C_STALL_TIMER: u32 = 0xb0;
const C_PACKET_CACHE: u32 = 0x134;
const C_UNPAUSE_FLAG: u32 = 0x3f8;
const C_SERVER: u32 = 0x44;
const C_PING_COUNT: u32 = 0xb8;
const C_PING_DELAY: u32 = 0xbc;
const C_PING_ADDR: u32 = 0xc0;
const C_PING_ID: u32 = 0xc4;
const C_SERVER_SETTINGS: u32 = 0xd4;
const C_CLIENT_BROADBAND: u32 = 0x100;
const C_LATENCY_SERVER: u32 = 0x114;
const C_LATENCY_CLIENT: u32 = 0x118;
const C_PING_TIMER: u32 = 0x138;
const C_PING_RECEIVED: u32 = 0x13c;
const C_PING_SOCKET: u32 = 0x140;
const C_BE_BUFFER: u32 = 0x3ec;
const C_BE_BUFFER_SIZE: u32 = 0x3f0;

const C_UNPAUSE_TIMER: u32 = 0x3fc;

/// The four receive rings start at `+0x144`; each is `0x88` bytes: head `+0`, tail `+4`, then 32
/// slot pointers at `+8`.
const C_READ_QUEUE: u32 = 0x144;
const C_QUEUE_SIZE: u32 = 0x88;
const C_QUEUE_HEAD: u32 = 0x0;
const C_QUEUE_TAIL: u32 = 0x4;
const C_QUEUE_SLOTS: u32 = 0x8;

/// `cGameComm_ReceivePackets` entry, drain-back-edge head, end and old frame size.
const RECV_ENTRY: u32 = 0x0025_7cd8;
const RECV_HEAD: u32 = 0x0025_7d00;
const RECV_END: u32 = 0x0025_7dbc;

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
fn gp_add(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_below(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

// --- cGameComm_ResetRaceSync. ------------------------------------------------------------------

/// `void cGameComm_ResetRaceSync(cGameComm* self, int force)` (0x00257610): when forced or when
/// the comm is neither in error nor in its active states (`state < 15`) and the local end time is
/// still zero, stamp it with `TimerTick / TimerHz` (R5900 divide), then clear the connected,
/// local-disconnected, race-in-progress and peer-pause words. Returns 1.
pub fn reset_race_sync(c: &mut Cpu, this: u32, force: u64) -> u32 {
    let mut tail = force != 0;
    if !tail && rd32(c, this.wrapping_add(C_ERROR)) == 0 {
        let state = c.lw(this.wrapping_add(C_STATE)) as i64;
        if state < 15 {
            tail = true;
        }
    }
    if tail && c.lw(this.wrapping_add(C_LOCAL_END_TIME)) == 0 {
        let app = rd32(c, gp_below(c, GP_APP));
        let hz = rd32(c, app.wrapping_add(0x10));
        let tick = rd32(c, app.wrapping_add(0x18));
        let (q, _) = div(c, tick, hz);
        wr32(c, this.wrapping_add(C_LOCAL_END_TIME), q);
    }
    wr32(c, this.wrapping_add(C_CONNECTED), 0);
    wr32(c, this.wrapping_add(C_LOCAL_DISCONNECTED), 1);
    wr32(c, this.wrapping_add(C_RACE_IN_PROGRESS), 0);
    wr32(c, this.wrapping_add(C_PAUSE_MENU_PEER), 0);
    1
}

// --- cGameComm_LatchResultFlags. ---------------------------------------------------------------

/// `void cGameComm_LatchResultFlags(cGameComm* self)` (0x00257678): with no latched comm error
/// yet, set it and record whether the result was significant (`+0x18`), pack the eleven result
/// bits into `+0x20` and save the state at `+0x1c`. Returns the left-over `v0` word (the loaded
/// comm error on the early-out, else the packed flags).
pub fn latch_result_flags(c: &mut Cpu, this: u32) -> u32 {
    let error = c.lw(this.wrapping_add(C_COMM_ERROR));
    if error != 0 {
        return error as u32;
    }
    wr32(c, this.wrapping_add(C_COMM_ERROR), 1);
    let local = c.lw(this.wrapping_add(C_LOCAL_FINISHED_RACE));
    if local != 0 && c.lw(this.wrapping_add(C_REMOTE_FINISHED_RACE)) != 0 {
        wr32(c, this.wrapping_add(C_COMM_ERROR_WAS_SIGNIFICANT), 0);
    } else {
        let state = c.lw(this.wrapping_add(C_STATE)) as i64;
        let significant = if state < 15 { 1 } else { 0 };
        wr32(
            c,
            this.wrapping_add(C_COMM_ERROR_WAS_SIGNIFICANT),
            significant,
        );
    }
    let flags = rd32(c, this.wrapping_add(C_LOCAL_FINISHED_RACE))
        | (rd32(c, this.wrapping_add(C_REMOTE_FINISHED_RACE)) << 1)
        | (rd32(c, this.wrapping_add(C_LOCAL_DISCONNECTED)) << 2)
        | (rd32(c, this.wrapping_add(C_REMOTE_DISCONNECTED)) << 3)
        | (rd32(c, this.wrapping_add(C_GAME_START_GATE)) << 4)
        | (rd32(c, this.wrapping_add(C_RACE_IN_PROGRESS)) << 5)
        | (rd32(c, this.wrapping_add(C_ALONE)) << 6)
        | (rd32(c, this.wrapping_add(C_REMOTE_EXIT_GAME)) << 7)
        | (rd32(c, this.wrapping_add(C_REMOTE_END_GAME)) << 8)
        | (rd32(c, this.wrapping_add(C_AT_FINISH_LINE)) << 9)
        | (rd32(c, this.wrapping_add(C_LOADING)) << 10);
    let state = c.lw(this.wrapping_add(C_STATE));
    wr32(c, this.wrapping_add(C_RESULT_FLAGS), flags);
    wr32(c, this.wrapping_add(C_RESULT_STATE), state as u32);
    flags
}

// --- cGameComm_TickCountdowns. -----------------------------------------------------------------

/// `void cGameComm_TickCountdowns(cGameComm* self)` (0x00257750): skip when a display error, the
/// alone flag or (while connected) race-in-progress is set; otherwise tick the overlay timeout
/// (`+0x64`, held while the local or peer pause menu is open) and the pause timeout (`+0x68`)
/// down toward zero.
pub fn tick_countdowns(c: &mut Cpu, this: u32) {
    if c.lw(this.wrapping_add(C_DISPLAY_ERROR)) != 0 || c.lw(this.wrapping_add(C_ALONE)) != 0 {
        return;
    }
    if c.lw(this.wrapping_add(C_ERROR)) != 0 && c.lw(this.wrapping_add(C_RACE_IN_PROGRESS)) != 0 {
        return;
    }
    let v1 = rd32(c, this.wrapping_add(C_OVERLAY_TIMEOUT));

    let v0 = if (v1 as i32) <= 0 {
        rd32(c, this.wrapping_add(C_PAUSE_TIMEOUT))
    } else {
        let overlay_paused = rd32(c, this.wrapping_add(C_PAUSE_MENU)) != 0
            && rd32(c, this.wrapping_add(C_PAUSE_MENU_PEER)) != 0;
        if !overlay_paused {
            wr32(c, this.wrapping_add(C_OVERLAY_TIMEOUT), v1.wrapping_sub(1));
        }
        rd32(c, this.wrapping_add(C_PAUSE_TIMEOUT))
    };
    if (v0 as i32) <= 0 {
        return;
    }
    wr32(c, this.wrapping_add(C_PAUSE_TIMEOUT), v0.wrapping_sub(1));
}

// --- cGameComm_CheckConnection. ----------------------------------------------------------------

/// `int cGameComm_CheckConnection(cGameComm* self)` (0x002577c8): returns 1 while the quit
/// countdown or a connection error/ended status is active, or when the channel status is busy or
/// the deep guard chain ends the session; returns 0 when the session deadline is still counting
/// (or already expired before the decrement).
pub fn check_connection(c: &mut Cpu, this: u32) -> R<u32> {
    if (c.lw(this.wrapping_add(C_DISPLAY_ERROR)) as i64) > 0 {
        call_tick_quit_countdown(c, this)?;
        return Ok(1);
    }
    if c.lw(this.wrapping_add(C_ERROR)) != 0 {
        return Ok(1);
    }
    if c.lw(this.wrapping_add(C_REMOTE_END_GAME)) != 0 {
        call_end_session(c, this)?;
        return Ok(1);
    }
    let conn = rd32(c, gp_below(c, GP_CONN));
    let channel = rd32(c, this.wrapping_add(C_CHANNEL));
    let _ = gcall(c, C_COMM_SYSTEM_GET_CHANNEL_STATUS, [conn, channel])?;
    let status = c.g[V0][0];
    if status != 0 {
        call_latch_result_flags(c, this)?;
        call_end_session(c, this)?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_LOCAL_UNPLUG_COUNT)) as i64) >= 3 {
        wr32(c, this.wrapping_add(C_CHEATING), 3);
        call_end_session(c, this)?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_PAUSE_COUNT)) as i64) >= 6 {
        wr32(c, this.wrapping_add(C_CHEATING), 2);
        call_end_session(c, this)?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_REMOTE_UNPLUG_COUNT)) as i64) >= 3 {
        wr32(c, this.wrapping_add(C_CHEATING_1), 3);
        call_end_session(c, this)?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_PAUSE_COUNT_1)) as i64) >= 6 {
        wr32(c, this.wrapping_add(C_CHEATING_1), 2);
        call_end_session(c, this)?;
        return Ok(1);
    }
    let lag = FpuF32(rd32(c, this.wrapping_add(C_STALL_TIMER)));
    if FpuF32(0x4561_0000).le(lag) {
        call_latch_result_flags(c, this)?;
        call_end_session(c, this)?;
        return Ok(1);
    }
    let deadline = c.lw(this.wrapping_add(C_LINK_TIMEOUT)) as i64;
    if deadline <= 0 {
        return Ok(0);
    }
    let next = (deadline as u32).wrapping_sub(1);
    wr32(c, this.wrapping_add(C_LINK_TIMEOUT), next);
    if (next as i32) > 0 {
        return Ok(0);
    }
    wr32(c, this.wrapping_add(C_LINK_TIMED_OUT), 1);
    call_latch_result_flags(c, this)?;
    call_end_session(c, this)?;
    Ok(1)
}

// --- cGameComm_EndSession. ---------------------------------------------------------------------

/// The abort-reason chain of `cGameComm_EndSession`: returns the VOIP manager pointer to stop,
/// recording abort reason 4 when a race is active and the race manager has one.
fn end_session_chain(c: &mut Cpu, this: u32) -> u32 {
    if c.lw(this.wrapping_add(C_DESYNC)) != 0 || c.lw(this.wrapping_add(C_CHEATING)) != 0 {
        return rd32(c, gp_add(c, GP_VOIP));
    }
    let finished = if c.lw(this.wrapping_add(C_COMM_ERROR)) == 0 {
        c.lw(this.wrapping_add(C_LOCAL_FINISHED_RACE))
    } else if c.lw(this.wrapping_add(C_REMOTE_EXIT_GAME)) == 0 {
        return rd32(c, gp_add(c, GP_VOIP));
    } else {
        c.lw(this.wrapping_add(C_LOCAL_FINISHED_RACE))
    };
    let voip = rd32(c, gp_add(c, GP_VOIP));
    if finished != 0 || c.lw(this.wrapping_add(C_RACE_IN_PROGRESS)) == 0 {
        return voip;
    }
    let app = rd32(c, gp_below(c, GP_APP));
    let game = rd32(c, app.wrapping_add(APP_GAME_MODULE));
    let race_manager = c.read_object::<GameModule, _>(game, |g| g.controller_unplugged as u32);
    if race_manager != 0 {
        wr32(c, this.wrapping_add(C_CHEATING), 4);
    }
    rd32(c, gp_add(c, GP_VOIP))
}

/// `void cGameComm_EndSession(cGameComm* self)` (0x002578f8): clear the waiting message, peer
/// pause, unpause flag/timer; unless the session already has an error, walk the abort checks
/// (possibly recording abort reason 4), stop VOIP when present, refresh the popup, mark the
/// session disconnected/error and tick the quit countdown.
pub fn end_session(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this.wrapping_add(C_WAITING_MESSAGE), 0);
    let error = c.lw(this.wrapping_add(C_ERROR));
    wr32(c, this.wrapping_add(C_PAUSE_MENU_PEER), 0);
    wr32(c, this.wrapping_add(C_UNPAUSE_FLAG), 0);
    wr32(c, this.wrapping_add(C_UNPAUSE_TIMER), 0);
    if error != 0 {
        return Ok(());
    }
    let voip = end_session_chain(c, this);
    if voip != 0 {
        crate::tagsunk_5::call_c_voip_man_stop(c, voip)?;
    }
    crate::gamecomm_4::call_c_game_comm_update_wait_popup(c, this)?;
    wr32(c, this.wrapping_add(C_SYNC_INPUT), 0);
    wr32(c, this.wrapping_add(C_CONNECTED), 0);
    wr32(c, this.wrapping_add(C_DISPLAY_ERROR), 1);
    wr32(c, this.wrapping_add(C_ERROR), 1);
    call_tick_quit_countdown(c, this)?;
    Ok(())
}

// --- cGameComm_TickQuitCountdown. --------------------------------------------------------------

/// `void cGameComm_TickQuitCountdown(cGameComm* self)` (0x002579c8): skip when loading or the
/// display error is not positive; otherwise, unless the active UI state is a live non-challenge
/// state, decrement the error countdown and, when it reaches zero, open the quit screen (`0x27`)
/// and store `0xd` into the quit-screen table after saving the current word.
pub fn tick_quit_countdown(c: &mut Cpu, this: u32) -> R<()> {
    if c.lw(this.wrapping_add(C_LOADING)) != 0 {
        return Ok(());
    }
    if (c.lw(this.wrapping_add(C_DISPLAY_ERROR)) as i64) <= 0 {
        return Ok(());
    }
    let app = rd32(c, gp_below(c, GP_APP));
    let game = rd32(c, app.wrapping_add(APP_GAME_MODULE));
    let chain = c.read_object::<GameModule, _>(game, |g| g.ui_engine);
    let chain_missing = chain == 0;
    let state_arg = chain.wrapping_add(0x18);
    if chain_missing || state_arg == 0 {
        return Ok(());
    }
    let _ = gcall(c, UI_STATE_MGR_GET_ACTIVE_STATE, [state_arg])?;
    let active = c.g[V0][0];
    if active != 0 {
        let kind = c.lbu((active as u32).wrapping_add(0x1d)) as u32 & 0x3f;
        if kind != 5 {
            return Ok(());
        }
    }
    let count = rd32(c, this.wrapping_add(C_DISPLAY_ERROR));
    let next = count.wrapping_sub(1);
    let still_positive = (next as i32) > 0;
    wr32(c, this.wrapping_add(C_DISPLAY_ERROR), next);
    if still_positive {
        return Ok(());
    }
    gcall(c, GAME_UI_OPEN_SCREEN, [0x27])?;
    let index = rd32(c, gp_below(c, GP_QUIT_INDEX));
    let saved = rd32(c, QUIT_SAVED_SOURCE);
    let next_index = index.wrapping_add(1);
    let slot = next_index.wrapping_shl(2).wrapping_add(QUIT_SCREEN_TABLE);
    wr32(c, gp_below(c, GP_QUIT_SAVED), saved);
    wr32(c, slot, 0xd);
    wr32(c, gp_below(c, GP_QUIT_INDEX), next_index);
    Ok(())
}

// --- cGameComm_PopPacket. ----------------------------------------------------------------------

/// `int cGameComm_PopPacket(cGameComm* self, int ring, void* out)` (0x00257bd8): with no comm
/// error, drain the channel and pop one packet from receive ring `ring`, copy its payload
/// (`length - 4` bytes) to `out`, free the packet, clear the stall counters when `ring == 0`,
/// rearm the link timeout to `0x708` when it is positive, and return the payload length.
pub fn pop_packet(c: &mut Cpu, this: u32, ring: u64, out: u32) -> R<u32> {
    pop_packet_with(c, this, ring, &mut |c, src, count| {
        ssx3_game_libc::mem::call_ea_mem_copy(c, out, src, count)?;
        Ok(())
    })
}

/// [`pop_packet`] with the payload as a Rust value (owned-result core): the payload length
/// (the old `v0`, 0 when nothing was popped) and the payload bytes, read before the packet is
/// freed. Nothing is written to guest memory for the caller.
pub fn pop_packet_value(c: &mut Cpu, this: u32, ring: u64) -> R<(u32, Vec<u8>)> {
    let mut bytes = Vec::new();
    let len = pop_packet_with(c, this, ring, &mut |c, src, count| {
        let count = count as i32;
        if count > 0 {
            bytes = (0..count as u32)
                .map(|i| c.lbu(src.wrapping_add(i)) as u8)
                .collect();
        }
        Ok(())
    })?;
    Ok((len, bytes))
}

/// The pop itself; `copy(c, payload_address, payload_length)` takes the payload before the
/// packet is freed.
fn pop_packet_with(
    c: &mut Cpu,
    this: u32,
    ring: u64,
    copy: &mut dyn FnMut(&mut Cpu, u32, u32) -> R<()>,
) -> R<u32> {
    if c.lw(this.wrapping_add(C_ERROR)) != 0 {
        return Ok(0);
    }
    let _ = call_receive_packets(c, this)?;
    let prod = crate::abi::mult(c, ring as u32, C_QUEUE_SIZE);
    let queue = this.wrapping_add(prod.wrapping_add(C_READ_QUEUE));
    let tail = c.lw(queue.wrapping_add(C_QUEUE_TAIL));
    let head = c.lw(queue.wrapping_add(C_QUEUE_HEAD));
    if tail == head {
        return Ok(0);
    }
    let tail32 = tail as u32;
    let mut slot_index = tail32.wrapping_add(0x1f);
    let tail_positive = (-1i64) < (tail as i64);
    let next_tail = tail32.wrapping_add(1);
    if tail_positive {
        slot_index = tail32;
    }
    wr32(c, queue.wrapping_add(C_QUEUE_TAIL), next_tail);
    let rem = ((slot_index as i32) >> 5) as u32;
    let rounded = rem.wrapping_shl(5);
    let offset = tail32.wrapping_sub(rounded).wrapping_shl(2);
    let slot = queue.wrapping_add(offset);
    let packet = rd32(c, slot.wrapping_add(C_QUEUE_SLOTS));
    let length = c.lhu(packet.wrapping_add(2)) as u32;
    let payload = length.wrapping_sub(4);
    copy(c, packet.wrapping_add(4), payload)?;
    gcall(c, C_GAME_COMM_FREE_PACKET, [this, packet])?;
    if ring == 0 {
        wr32(c, this.wrapping_add(C_SYNC_INPUT_DELAY), 0);
        wr32(c, this.wrapping_add(C_WAITING_TIMER), 0);
        wr32(c, this.wrapping_add(C_STALL_THRESHOLD), 0);
        wr32(c, this.wrapping_add(C_WAITING_MESSAGE), 0);
    }
    let timeout = c.lw(this.wrapping_add(C_LINK_TIMEOUT));
    if (timeout as i64) > 0 {
        crate::gamecomm::call_c_game_comm_set_timeout_timer(c, this, 0x708, 0)?;
    }
    Ok(payload)
}

// --- cGameComm_ReceivePackets. -----------------------------------------------------------------

/// Push `packet` into the ring selected by its first byte. Returns true when the ring is full
/// (`head - tail >= 31`), on which the old body leaves the function without enqueuing.
fn recv_drain(c: &mut Cpu, this: u32, packet: u32) -> bool {
    let kind = c.lbu(packet) as u32;
    let prod = crate::abi::mult(c, kind, C_QUEUE_SIZE);
    let queue = this.wrapping_add(prod.wrapping_add(C_READ_QUEUE));
    let head = c.lw(queue.wrapping_add(C_QUEUE_HEAD));
    let tail = c.lw(queue.wrapping_add(C_QUEUE_TAIL));
    let diff = sx((head as u32).wrapping_sub(tail as u32)) as i64;
    if !(diff < 31) {
        return true;
    }
    let head_positive = (-1i64) < (head as i64);
    let mut slot_index = sx((head as u32).wrapping_add(0x1f));
    if head_positive {
        slot_index = head;
    }
    let next_head = sx((head as u32).wrapping_add(1));
    let rem = sx((((slot_index as u32) as i32) >> 5) as u32);
    wr32(c, queue.wrapping_add(C_QUEUE_HEAD), next_head as u32);
    let rounded = sx((rem as u32) << 5);
    let offset = sx((head as u32).wrapping_sub(rounded as u32));
    let offset = sx((offset as u32) << 2);
    let slot = sx((queue as u32).wrapping_add(offset as u32));
    wr32(c, (slot as u32).wrapping_add(C_QUEUE_SLOTS), packet);
    wr32(c, this.wrapping_add(C_PACKET_CACHE), 0);
    false
}

/// `void cGameComm_ReceivePackets(cGameComm* self)` (0x00257cd8): with no comm error, receive
/// packets from the channel (into the cached packet, allocating one when none is cached) and
/// push each into its ring, until the channel is empty (the cached packet is deleted), a ring is
/// full or an error is set.
fn receive_packets(c: &mut Cpu, this: u32) -> R<()> {
    if c.lw(this.wrapping_add(C_ERROR)) != 0 {
        return Ok(());
    }
    loop {
        let mut packet = rd32(c, this.wrapping_add(C_PACKET_CACHE));
        if packet == 0 {
            let fresh = gcall(c, C_GAME_COMM_ALLOC_PACKET, [this])?;
            let conn = rd32(c, gp_below(c, GP_CONN));
            let channel = rd32(c, this.wrapping_add(C_CHANNEL));
            wr32(c, this.wrapping_add(C_PACKET_CACHE), fresh);
            let _ = gcall(c, C_COMM_SYSTEM_CHANNEL_RECV, [conn, channel, fresh, 0xf0])?;
            if c.g[V0][0] == 0 {
                let cached = rd32(c, this.wrapping_add(C_PACKET_CACHE));
                gcall(c, BUILTIN_DELETE, [cached])?;
                wr32(c, this.wrapping_add(C_PACKET_CACHE), 0);
                return Ok(());
            }
            packet = rd32(c, this.wrapping_add(C_PACKET_CACHE));
        }
        if back_edge_unwinds(c, RECV_HEAD) {
            return Err(Unwound);
        }
        if recv_drain(c, this, packet) || c.lw(this.wrapping_add(C_ERROR)) != 0 {
            return Ok(());
        }
    }
}

// --- cGameComm_Update. -------------------------------------------------------------------------

/// Is `payload` (the ping reply's bytes; the bytes after it count as NUL) the ping-server tag
/// `strncmp(payload, "SSXPingServer", 13) == 0`? The tag is read from the guest string.
fn is_ping_server_tag(c: &mut Cpu, payload: &[u8]) -> bool {
    for i in 0..13u32 {
        let have = payload.get(i as usize).copied().unwrap_or(0);
        let want = c.lbu(PING_TAG.wrapping_add(i)) as u8;
        if have != want {
            return false;
        }
        if have == 0 {
            return true;
        }
    }
    true
}

/// The ping phase of `cGameComm_Update`: while the ping timer runs (counted down once per
/// update), take queued ping replies; a reply that carries the server tag and a known ping id
/// ends the phase (`mPingTimer = 0`, `mPingReceived = 1`); with no more replies, fewer than four
/// pings sent and the send delay run out, send the next ping request.
fn update_ping(c: &mut Cpu, this: u32) -> R<()> {
    let timer = c.lw(this.wrapping_add(C_PING_TIMER)) as u32 as i32;
    if timer <= 0 {
        return Ok(());
    }
    wr32(
        c,
        this.wrapping_add(C_PING_TIMER),
        timer.wrapping_sub(1) as u32,
    );
    let socket = rd32(c, this.wrapping_add(C_PING_SOCKET));
    loop {
        // The old loop head at 0x257190: the response call, then the back-edge event check.
        let (word, reply) = proto_ping_reply(c, socket, 0x100)?;
        let Some(reply) = reply.filter(|_| word != 0) else {
            break;
        };
        if event_due(c) {
            deliver_event_here(c, 0x0025_7110);
        }
        if !is_ping_server_tag(c, &reply.payload) {
            continue;
        }
        let count = c.lw(this.wrapping_add(C_PING_COUNT)) as u32 as i32;
        if count > 0 {
            let wanted = reply.header[2];
            let mut found = rd32(c, this.wrapping_add(C_PING_ID)) == wanted;
            let mut i = 1;
            while !found && i < count {
                let id = rd32(c, this.wrapping_add(C_PING_ID + 4 * (i as u32)));
                if id == wanted {
                    found = true;
                } else {
                    i += 1;
                    if event_due(c) {
                        deliver_event_here(c, 0x0025_7158);
                    }
                }
            }
            if found {
                wr32(c, this.wrapping_add(C_PING_TIMER), 0);
                wr32(c, this.wrapping_add(C_PING_RECEIVED), 1);
            }
        }
        if (c.lw(this.wrapping_add(C_PING_TIMER)) as u32 as i32) <= 0 {
            return Ok(());
        }
    }
    // The loop ended on an empty queue (0x2571b0).
    if (c.lw(this.wrapping_add(C_PING_TIMER)) as u32 as i32) <= 0 {
        return Ok(());
    }
    if (c.lw(this.wrapping_add(C_PING_COUNT)) as u32 as i32) >= 4 {
        return Ok(());
    }
    let delay = c.lw(this.wrapping_add(C_PING_DELAY)) as u32 as i32;
    if delay > 0 {
        wr32(
            c,
            this.wrapping_add(C_PING_DELAY),
            delay.wrapping_sub(1) as u32,
        );
        return Ok(());
    }
    let addr = rd32(c, this.wrapping_add(C_PING_ADDR));
    let request = crate::lobbyapi_2::call_proto_ping_request(c, socket, addr, PING_TAG, 0xe)?;
    let sent = rd32(c, this.wrapping_add(C_PING_COUNT));
    wr32(
        c,
        this.wrapping_add(C_PING_ID.wrapping_add(sent.wrapping_mul(4))),
        request,
    );
    wr32(c, this.wrapping_add(C_PING_COUNT), sent.wrapping_add(1));
    wr32(c, this.wrapping_add(C_PING_DELAY), 4);
    Ok(())
}

fn set_state(c: &mut Cpu, this: u32, state: u32) -> R<()> {
    gcall(c, C_GAME_COMM_SET_STATE, [this, state])?;
    Ok(())
}

/// A bool answer: the callee's whole `v0` is nonzero.
fn gcall_nonzero(c: &mut Cpu, f: u32, args: [u32; 1]) -> R<bool> {
    gcall(c, f, args)?;
    Ok(c.g[V0][0] != 0)
}

fn timer_a_idle(c: &mut Cpu, this: u32) -> R<bool> {
    gcall_nonzero(c, C_GAME_COMM_IS_TIMER_A124_IDLE, [this])
}

fn timer_b_idle(c: &mut Cpu, this: u32) -> R<bool> {
    gcall_nonzero(c, C_GAME_COMM_IS_TIMER_B12C_IDLE, [this])
}

fn timer_a_set(c: &mut Cpu, this: u32, data: u32, size: u32) -> R<()> {
    crate::gamecomm_3::call_c_game_comm_set_timer_a124(c, this, data, size)?;
    Ok(())
}

fn timer_b_set(c: &mut Cpu, this: u32, data: u32, size: u32) -> R<()> {
    crate::gamecomm_3::call_c_game_comm_set_timer_b12c(c, this, data, size)?;
    Ok(())
}

/// Send (`which` 0) or receive (`which` 1) the BE sync block through the BE network interface.
fn be_pack(c: &mut Cpu, iface: u32, which: u32, this: u32) -> R<()> {
    let buffer = rd32(c, this.wrapping_add(C_BE_BUFFER));
    gcall(c, BE_NETWORK_INT_PACK_PLAYER_DATA, [iface, which, buffer])?;
    Ok(())
}

fn be_unpack(c: &mut Cpu, iface: u32, which: u32, this: u32) -> R<()> {
    let buffer = rd32(c, this.wrapping_add(C_BE_BUFFER));
    gcall(c, BE_NETWORK_INT_UNPACK_PLAYER_DATA, [iface, which, buffer])?;
    Ok(())
}

/// Start sending the BE block (`SetTimerB12C(buffer, size)`).
fn timer_b_set_be(c: &mut Cpu, this: u32) -> R<()> {
    let buffer = rd32(c, this.wrapping_add(C_BE_BUFFER));
    let size = rd32(c, this.wrapping_add(C_BE_BUFFER_SIZE));
    timer_b_set(c, this, buffer, size)
}

fn timer_a_set_be(c: &mut Cpu, this: u32) -> R<()> {
    let buffer = rd32(c, this.wrapping_add(C_BE_BUFFER));
    let size = rd32(c, this.wrapping_add(C_BE_BUFFER_SIZE));
    timer_a_set(c, this, buffer, size)
}

/// Measure the channel latency into the float word at `this + field` (the callee answers it in
/// `f0`).
fn store_latency(c: &mut Cpu, this: u32, field: u32) -> R<()> {
    let conn = rd32(c, gp_below(c, GP_CONN));
    let channel = rd32(c, this.wrapping_add(C_CHANNEL));
    gcall(c, C_COMM_SYSTEM_GET_CHANNEL_LATENCY, [conn, channel])?;
    let latency = c.f[0];
    wr32(c, this.wrapping_add(field), latency);
    Ok(())
}

/// One step of the handshake state machine: the server order when `mServer` is set, the client
/// order (each send/receive pair swapped) otherwise; states 15 and up do nothing.
fn update_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    let state = rd32(c, this.wrapping_add(C_STATE));
    if state >= 0x10 {
        return Ok(());
    }
    let server = rd32(c, this.wrapping_add(C_SERVER)) != 0;
    let settings = this.wrapping_add(C_SERVER_SETTINGS);
    let broadband = this.wrapping_add(C_CLIENT_BROADBAND);
    let latency_a = this.wrapping_add(C_LATENCY_SERVER);
    let latency_b = this.wrapping_add(C_LATENCY_CLIENT);
    if server {
        match state {
            0 => set_state(c, this, 1)?,
            1 => {
                timer_b_set(c, this, settings, 0x2c)?;
                set_state(c, this, 2)?;
            }
            2 => {
                if timer_b_idle(c, this)? {
                    set_state(c, this, 3)?;
                }
            }
            3 => {
                timer_a_set(c, this, broadband, 0x14)?;
                set_state(c, this, 4)?;
            }
            4 => {
                if timer_a_idle(c, this)? {
                    set_state(c, this, 5)?;
                }
            }
            5 => {
                be_pack(c, iface, 0, this)?;
                timer_b_set_be(c, this)?;
                set_state(c, this, 6)?;
            }
            6 => {
                if timer_b_idle(c, this)? {
                    set_state(c, this, 7)?;
                }
            }
            7 => {
                timer_a_set_be(c, this)?;
                set_state(c, this, 8)?;
            }
            8 => {
                if timer_a_idle(c, this)? {
                    be_unpack(c, iface, 1, this)?;
                    set_state(c, this, 9)?;
                }
            }
            9 => {
                store_latency(c, this, C_LATENCY_SERVER)?;
                timer_b_set(c, this, latency_a, 4)?;
                set_state(c, this, 10)?;
            }
            10 => {
                if timer_b_idle(c, this)? {
                    set_state(c, this, 11)?;
                }
            }
            11 => {
                timer_a_set(c, this, latency_b, 4)?;
                set_state(c, this, 12)?;
            }
            12 => {
                if timer_a_idle(c, this)? {
                    set_state(c, this, 13)?;
                }
            }
            13 => set_state(c, this, 14)?,
            14 => {
                crate::gamecomm::call_c_game_comm_check_peer_timeout(c, this)?;
            }
            _ => {}
        }
    } else {
        match state {
            0 => set_state(c, this, 3)?,
            3 => {
                timer_a_set(c, this, settings, 0x2c)?;
                set_state(c, this, 4)?;
            }
            4 => {
                if timer_a_idle(c, this)? {
                    set_state(c, this, 1)?;
                }
            }
            1 => {
                timer_b_set(c, this, broadband, 0x14)?;
                set_state(c, this, 2)?;
            }
            2 => {
                if timer_b_idle(c, this)? {
                    set_state(c, this, 7)?;
                }
            }
            7 => {
                timer_a_set_be(c, this)?;
                set_state(c, this, 8)?;
            }
            8 => {
                if timer_a_idle(c, this)? {
                    be_unpack(c, iface, 0, this)?;
                    set_state(c, this, 5)?;
                }
            }
            5 => {
                be_pack(c, iface, 1, this)?;
                timer_b_set_be(c, this)?;
                set_state(c, this, 6)?;
            }
            6 => {
                if timer_b_idle(c, this)? {
                    set_state(c, this, 11)?;
                }
            }
            11 => {
                timer_a_set(c, this, latency_a, 4)?;
                set_state(c, this, 12)?;
            }
            12 => {
                if timer_a_idle(c, this)? {
                    set_state(c, this, 9)?;
                }
            }
            9 => {
                store_latency(c, this, C_LATENCY_CLIENT)?;
                timer_b_set(c, this, latency_b, 4)?;
                set_state(c, this, 10)?;
            }
            10 => {
                if timer_b_idle(c, this)? {
                    set_state(c, this, 13)?;
                }
            }
            13 => set_state(c, this, 14)?,
            14 => {
                crate::gamecomm::call_c_game_comm_check_peer_timeout(c, this)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// `void cGameComm_Update(cGameComm* self)` (0x002570d8): one update of the game link: the ping
/// phase, the stall timer's per-tick decay (floored at 0), the unpause countdown, the wait popup,
/// the countdown ticks and connection check, the packet receive/flush/bulk/control passes and a
/// second connection check (either ends the update when it reports the session over), then one
/// step of the handshake state machine.
pub fn update(c: &mut Cpu, this: u32) -> R<()> {
    update_ping(c, this)?;
    let stall = FpuF32(rd32(c, this.wrapping_add(C_STALL_TIMER)));
    let step = FpuF32(rd32(c, gp_below(c, GP_STALL_STEP)));
    let stall = stall - step;
    wr32(c, this.wrapping_add(C_STALL_TIMER), stall.0);
    if stall.lt(FpuF32(0)) {
        wr32(c, this.wrapping_add(C_STALL_TIMER), 0);
    }
    let unpause = c.lw(this.wrapping_add(C_UNPAUSE_TIMER)) as u32 as i32;
    if unpause > 0 {
        wr32(
            c,
            this.wrapping_add(C_UNPAUSE_TIMER),
            unpause.wrapping_sub(1) as u32,
        );
    }
    crate::gamecomm_4::call_c_game_comm_update_wait_popup(c, this)?;
    call_tick_countdowns(c, this)?;
    if gcall_nonzero(c, C_GAME_COMM_CHECK_CONNECTION, [this])? {
        return Ok(());
    }
    for pass in [
        C_GAME_COMM_RECEIVE_PACKETS,
        C_GAME_COMM_FLUSH_SEND_QUEUE,
        C_GAME_COMM_RECV_BULK_DATA,
        C_GAME_COMM_SEND_BULK_DATA,
        C_GAME_COMM_PROCESS_CONTROL_PACKETS,
    ] {
        gcall(c, pass, [this])?;
    }
    if gcall_nonzero(c, C_GAME_COMM_CHECK_CONNECTION, [this])? {
        return Ok(());
    }
    let app = rd32(c, gp_below(c, GP_APP));
    let be = rd32(c, app.wrapping_add(APP_BE_LIBRARY));
    let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [be, 7])?;
    update_state(c, this, iface)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_reset_race_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = reset_race_sync(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_latch_result_flags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = latch_result_flags(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_tick_countdowns(c: &mut Cpu) {
    let ra = c.g[RA][0];
    tick_countdowns(c, arg(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_check_connection(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = check_connection(c, arg(c, 0));
    done_ret(c, ra, r);
}

fn a_end_session(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = end_session(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_tick_quit_countdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tick_quit_countdown(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_pop_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = pop_packet(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_ret(c, ra, r);
}

fn a_receive_packets(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        RECV_ENTRY => {
            let ra = c.g[RA][0];
            let r = receive_packets(c, arg(c, 0));
            done_void(c, ra, r);
        }
        RECV_HEAD => (c.hooks.fatal)(
            c,
            pc,
            "cGameComm_ReceivePackets: resumed at its drain head (nothing resumes a loop now)",
        ),
        _ => c.jump_out(pc, RECV_ENTRY, RECV_END),
    }
}

/// The replacements of this unit: (address, adapter, name).
/// cGameComm_LatchResultFlags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_latch_result_flags(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00257678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_latch_result_flags)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let v = latch_result_flags(c, x0);
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_EndSession called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end_session(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002578f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_end_session)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = end_session(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002570d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = update(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_TickCountdowns called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tick_countdowns(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00257750;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tick_countdowns)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        tick_countdowns(c, x0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_TickQuitCountdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tick_quit_countdown(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002579c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tick_quit_countdown)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = tick_quit_countdown(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_ReceivePackets called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_receive_packets(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00257cd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_receive_packets)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let pc = c.pc;
        match pc {
            RECV_ENTRY => {
                let ra = c.g[RA][0];
                let r = receive_packets(c, x0);
                done_void(c, ra, r);
            }
            RECV_HEAD => (c.hooks.fatal)(
                c,
                pc,
                "cGameComm_ReceivePackets: resumed at its drain head (nothing resumes a loop now)",
            ),
            _ => c.jump_out(pc, RECV_ENTRY, RECV_END),
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_70d8, a_update, "cGameComm_Update"),
    (0x0025_7610, a_reset_race_sync, "cGameComm_ResetRaceSync"),
    (
        0x0025_7678,
        a_latch_result_flags,
        "cGameComm_LatchResultFlags",
    ),
    (0x0025_7750, a_tick_countdowns, "cGameComm_TickCountdowns"),
    (0x0025_77c8, a_check_connection, "cGameComm_CheckConnection"),
    (0x0025_78f8, a_end_session, "cGameComm_EndSession"),
    (
        0x0025_79c8,
        a_tick_quit_countdown,
        "cGameComm_TickQuitCountdown",
    ),
    (0x0025_7bd8, a_pop_packet, "cGameComm_PopPacket"),
    (0x0025_7cd8, a_receive_packets, "cGameComm_ReceivePackets"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `gamecomm_2`).
    const GATE: u32 = DATA + 0x2790;
    const MAGIC: u32 = 0x5e21_000a;

    const CFG: u32 = DATA + 0x10000;
    const CFG_STATUS: u32 = CFG;
    const CFG_UI_PTR: u32 = CFG + 0x4;
    const CFG_ALLOC: u32 = CFG + 0x8;
    const CFG_RECV: u32 = CFG + 0xc;

    const OBJ: u32 = DATA + 0x20000;
    const DEST: u32 = DATA + 0x21000;
    const PACKET: u32 = DATA + 0x22000;
    const APP: u32 = DATA + 0x23000;
    const GAME: u32 = DATA + 0x23100;
    const CHAIN: u32 = DATA + 0x23200;
    const HOST: u32 = DATA + 0x23600;
    const CONN: u32 = DATA + 0x23400;
    const UI_OBJ: u32 = DATA + 0x23500;

    const SEEDS: u32 = 128;
    const TICK_SEEDS: u32 = 256;

    /// `cGameComm_Update`'s fake answers (`CFG + 0x40`: the two `CheckConnection` answers, the
    /// two timer-idle answers, the interface, the latency float, the ping request answer, and the
    /// `CheckConnection` call counter) and its ping object and reply buffer.
    const CFG_U: u32 = CFG + 0x40;
    const UPD_PING: u32 = DATA + 0x24000;
    const UPD_PBUF: u32 = DATA + 0x24100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn clear_words(c: &mut Cpu, base: u32, bytes: u32) {
        let mut i = 0;
        while i + 4 <= bytes {
            put32(c, base + i, 0);
            i += 4;
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $module:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    $body
                }
            )*
        };
    }

    gated_fakes! {
        fake_2579c8 s06 f_002579c8__generated |c| answer(c, 0);
        fake_255e40 s06 f_00255e40__generated |c| {
            let v = c.bus.read32(CFG_STATUS);
            answer(c, sx(v));
        };
        fake_257678 s06 f_00257678__generated |c| answer(c, 0);
        fake_2578f8 s06 f_002578f8__generated |c| answer(c, 0);
        fake_266df8 s07 f_00266df8__generated |c| answer(c, 0);
        fake_258cb0 s06 f_00258cb0__generated |c| answer(c, 0);
        fake_39fa88 s13 f_0039fa88__generated |c| {
            let v = c.bus.read32(CFG_UI_PTR);
            answer(c, sx(v));
        };
        fake_20ab50 s05 f_0020ab50__generated |c| answer(c, 0);
        fake_257cd8 s06 f_00257cd8__generated |c| answer(c, 0);
        fake_3e6574 s14 f_003e6574__generated |c| answer(c, 0);
        fake_2581b8 s06 f_002581b8__generated |c| answer(c, 0);
        fake_258870 s06 f_00258870__generated |c| answer(c, 0);
        fake_258188 s06 f_00258188__generated |c| {
            let v = c.bus.read32(CFG_ALLOC);
            answer(c, sx(v));
        };
        fake_255dc0 s06 f_00255dc0__generated |c| {
            let n = c.bus.read32(CFG_RECV);
            let v = if n > 0 {
                c.bus.write32(CFG_RECV, n - 1);
                1
            } else {
                0
            };
            answer(c, sx(v));
        };
        fake_317e50 s10 f_00317e50__generated |c| answer(c, 0);
        fake_257750 s06 f_00257750__generated |c| answer(c, 0);
        fake_2577c8 s06 f_002577c8__generated |c| {
            // Update calls it twice: the first and second answers are two config words.
            let n = c.bus.read32(CFG_U + 0x1c);
            c.bus.write32(CFG_U + 0x1c, n.wrapping_add(1));
            let v = c.bus.read32(CFG_U + 4 * n.min(1));
            answer(c, sx(v));
        };
        fake_257dc0 s06 f_00257dc0__generated |c| answer(c, 0);
        fake_2581f8 s06 f_002581f8__generated |c| answer(c, 0);
        fake_2582a0 s06 f_002582a0__generated |c| answer(c, 0);
        fake_257f98 s06 f_00257f98__generated |c| answer(c, 0);
        fake_14dd58 s01 f_0014dd58__generated |c| {
            let v = c.bus.read32(CFG_U + 0x10);
            answer(c, sx(v));
        };
        fake_257038 s06 f_00257038__generated |c| answer(c, 0);
        fake_2581d8 s06 f_002581d8__generated |c| {
            let v = c.bus.read32(CFG_U + 8);
            answer(c, sx(v));
        };
        fake_258280 s06 f_00258280__generated |c| {
            let v = c.bus.read32(CFG_U + 0xc);
            answer(c, sx(v));
        };
        fake_2581e8 s06 f_002581e8__generated |c| answer(c, 0);
        fake_258290 s06 f_00258290__generated |c| answer(c, 0);
        fake_14e2c8 s01 f_0014e2c8__generated |c| answer(c, 0);
        fake_14e5c8 s01 f_0014e5c8__generated |c| answer(c, 0);
        fake_257a80 s06 f_00257a80__generated |c| answer(c, 0);
        fake_255d88 s06 f_00255d88__generated |c| {
            c.f[0] = c.bus.read32(CFG_U + 0x14);
            answer(c, 0);
        };
        fake_3e7450 s14 f_003e7450__generated |c| {
            let v = c.bus.read32(CFG_U + 0x18);
            answer(c, sx(v));
        };
    }

    /// `ProtoPingResponse` is a producer the typed side folds into the owned
    /// `proto_ping_reply` core: the old body runs it for real, its calls are not compared.
    fn fake_3e7500(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_3e7500));
        }
        fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                0x0025_79c8,
                fake_2579c8,
                prev_cell(fake_2579c8),
            );
            hook(
                0x0025_5e40,
                fake_255e40,
                prev_cell(fake_255e40),
            );
            hook(
                0x0025_7678,
                fake_257678,
                prev_cell(fake_257678),
            );
            hook(
                0x0025_78f8,
                fake_2578f8,
                prev_cell(fake_2578f8),
            );
            hook(
                0x0026_6df8,
                fake_266df8,
                prev_cell(fake_266df8),
            );
            hook(
                0x0025_8cb0,
                fake_258cb0,
                prev_cell(fake_258cb0),
            );
            hook(
                0x0039_fa88,
                fake_39fa88,
                prev_cell(fake_39fa88),
            );
            hook(
                0x0020_ab50,
                fake_20ab50,
                prev_cell(fake_20ab50),
            );
            hook(
                0x0025_7cd8,
                fake_257cd8,
                prev_cell(fake_257cd8),
            );
            hook(
                0x003e_6574,
                fake_3e6574,
                prev_cell(fake_3e6574),
            );
            hook(
                0x0025_81b8,
                fake_2581b8,
                prev_cell(fake_2581b8),
            );
            hook(
                0x0025_8870,
                fake_258870,
                prev_cell(fake_258870),
            );
            hook(
                0x0025_8188,
                fake_258188,
                prev_cell(fake_258188),
            );
            hook(
                0x0025_5dc0,
                fake_255dc0,
                prev_cell(fake_255dc0),
            );
            hook(
                0x0031_7e50,
                fake_317e50,
                prev_cell(fake_317e50),
            );
            macro_rules! hook_all {
                ($($slot:path, $fake:ident;)*) => {
                    $(hook(ssx3_game_base::ports::named(stringify!($slot)), $fake, prev_cell($fake));)*
                };
            }
            hook_all! {
                ssx3_ee::s06::OVERRIDE_00257750, fake_257750;
                ssx3_ee::s06::OVERRIDE_002577C8, fake_2577c8;
                ssx3_ee::s06::OVERRIDE_00257DC0, fake_257dc0;
                ssx3_ee::s06::OVERRIDE_002581F8, fake_2581f8;
                ssx3_ee::s06::OVERRIDE_002582A0, fake_2582a0;
                ssx3_ee::s06::OVERRIDE_00257F98, fake_257f98;
                ssx3_ee::s01::OVERRIDE_0014DD58, fake_14dd58;
                ssx3_ee::s06::OVERRIDE_00257038, fake_257038;
                ssx3_ee::s06::OVERRIDE_002581D8, fake_2581d8;
                ssx3_ee::s06::OVERRIDE_00258280, fake_258280;
                ssx3_ee::s06::OVERRIDE_002581E8, fake_2581e8;
                ssx3_ee::s06::OVERRIDE_00258290, fake_258290;
                ssx3_ee::s01::OVERRIDE_0014E2C8, fake_14e2c8;
                ssx3_ee::s01::OVERRIDE_0014E5C8, fake_14e5c8;
                ssx3_ee::s06::OVERRIDE_00257A80, fake_257a80;
                ssx3_ee::s06::OVERRIDE_00255D88, fake_255d88;
                ssx3_ee::s14::OVERRIDE_003E7450, fake_3e7450;
                ssx3_ee::s14::OVERRIDE_003E7500, fake_3e7500;
            }
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) {
        let _r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
    }

    // --- cGameComm_ResetRaceSync. --------------------------------------------------------------

    /// Guards: force (full 64-bit: 0, 1, 1<<32, -1), error word, state sign/threshold
    /// (5/15/20/-1), local end time, and the TimerTick/TimerHz divide (zero divisor, negative,
    /// INT_MIN/-1).
    fn reset_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_7610);
        clear_words(c, OBJ, 0x200);
        clear_words(c, APP, 0x40);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        let force: u64 = match seed % 4 {
            0 => 0,
            1 => 1,
            2 => 1u64 << 32,
            _ => u64::MAX,
        };
        let err = if (seed / 4) % 2 != 0 { 7 } else { 0 };
        let state = match (seed / 8) % 4 {
            0 => 5,
            1 => 15,
            2 => 20,
            _ => (-1i32) as u32,
        };
        let end = if (seed / 16) % 2 != 0 { 9 } else { 0 };
        let hz = match (seed / 2) % 5 {
            0 => 0,
            1 => 7,
            2 => (-7i32) as u32,
            3 => 0x8000_0000,
            _ => 3,
        };
        let tick = match (seed / 3) % 5 {
            0 => 100,
            1 => (-100i32) as u32,
            2 => 0x8000_0000,
            3 => 0,
            _ => 77,
        };
        put32(c, OBJ + C_ERROR, err);
        put32(c, OBJ + C_STATE, state);
        put32(c, OBJ + C_LOCAL_END_TIME, end);
        put32(c, APP + 0x10, hz);
        put32(c, APP + 0x18, tick);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = force;
    }

    // Leaf: no guest calls. Branches: force 0/1/high-word-only/-1; when not forced, the +4 error
    // arm and state < 15 (signed: -1, 5 yes; 15, 20 no); when tail runs, local end time nonzero
    // (skip) vs zero (divide: zero divisor, negative operands, INT_MIN / -1); final clears.
    #[test]
    fn reset_race_sync_boundary() {
        fakes::boundary_mapped(
            a_reset_race_sync,
            SEEDS,
            &reset_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_LatchResultFlags. -----------------------------------------------------------

    /// Early comm error, local/remote finished combinations with state threshold, and dense /
    /// sparse words in every packed result field.
    fn latch_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_7678);
        clear_words(c, OBJ, 0x140);
        put32(c, OBJ + C_COMM_ERROR, if seed % 5 == 0 { 7 } else { 0 });
        let spread = match (seed / 5) % 3 {
            0 => 0xff,
            1 => 1,
            _ => 0x55,
        };
        put32(
            c,
            OBJ + C_LOCAL_FINISHED_RACE,
            if seed % 4 == 1 || seed % 4 == 3 {
                spread
            } else {
                0
            },
        );
        put32(
            c,
            OBJ + C_REMOTE_FINISHED_RACE,
            if seed % 2 == 1 { spread } else { 0 },
        );
        let state = match (seed / 4) % 4 {
            0 => 5,
            1 => 15,
            2 => 20,
            _ => (-5i32) as u32,
        };
        put32(c, OBJ + C_STATE, state);
        let base = seed.wrapping_mul(0x9e37_79b9) ^ 0xa5a5_5a5a;
        for (i, off) in [
            C_LOCAL_DISCONNECTED,
            C_REMOTE_DISCONNECTED,
            C_GAME_START_GATE,
            C_RACE_IN_PROGRESS,
            C_ALONE,
            C_REMOTE_EXIT_GAME,
            C_REMOTE_END_GAME,
            C_AT_FINISH_LINE,
            C_LOADING,
        ]
        .into_iter()
        .enumerate()
        {
            put32(c, OBJ + off, base.rotate_left(3 * i as u32) | 1);
        }
        c.g[A0][0] = sx(OBJ);
    }

    // Leaf: no guest calls. Branches: +0x30 error nonzero (early return) / zero; +0xa0 zero,
    // +0xa0 nonzero with +0xa4 zero/nonzero; state < 15 signed (5 yes; 15, 20, -5 no? -5 < 15 yes)
    // and the full shift/OR pack with dense and sparse fields.
    #[test]
    fn latch_result_flags_boundary() {
        fakes::boundary_mapped(
            a_latch_result_flags,
            SEEDS,
            &latch_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_TickCountdowns. -------------------------------------------------------------

    /// One seed bit per guard word, crossing every combination of the eight dispatch bits.
    fn tick_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_7750);
        clear_words(c, OBJ, 0x140);
        put32(c, OBJ + C_DISPLAY_ERROR, (seed & 1) as u32);
        put32(c, OBJ + C_ALONE, ((seed >> 1) & 1) as u32);
        put32(c, OBJ + C_ERROR, ((seed >> 2) & 1) as u32);
        put32(c, OBJ + C_RACE_IN_PROGRESS, ((seed >> 3) & 1) as u32);
        put32(
            c,
            OBJ + C_OVERLAY_TIMEOUT,
            if ((seed >> 4) & 1) != 0 { 5 } else { 0 },
        );
        put32(c, OBJ + C_PAUSE_MENU, ((seed >> 5) & 1) as u32);
        put32(c, OBJ + C_PAUSE_MENU_PEER, ((seed >> 6) & 1) as u32);
        put32(
            c,
            OBJ + C_PAUSE_TIMEOUT,
            if ((seed >> 7) & 1) != 0 { 5 } else { 0 },
        );
        c.g[A0][0] = sx(OBJ);
    }

    // Leaf: no guest calls. Branches: display-error / alone early return; connected & race
    // early return; overlay countdown <=0 vs >0 with local/peer pause held and decremented; pause
    // countdown <=0 vs >0 decremented.
    #[test]
    fn tick_countdowns_boundary() {
        fakes::boundary_mapped(
            a_tick_countdowns,
            TICK_SEEDS,
            &tick_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_CheckConnection. ------------------------------------------------------------

    /// Seeds below 64 vary every early guard and chain guard as independent bits; seeds 64..127
    /// run the full chain with the lag threshold and deadline boundary values.
    fn check_connection_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_77c8);
        clear_words(c, CONN, 0x40);
        clear_words(c, OBJ, 0x200);
        put32(c, GAME_GP.wrapping_sub(GP_CONN), CONN);
        let deep = seed >= 64;
        let early = seed % 8;
        let (display, error, remote_end, status) = if deep {
            (0, 0, 0, 0)
        } else {
            (
                if early == 0 { 3 } else { 0 },
                if early == 1 { 1 } else { 0 },
                if early == 2 { 1 } else { 0 },
                if early == 3 { 1 } else { 0 },
            )
        };
        put32(c, CFG_STATUS, status);
        put32(c, OBJ + C_DISPLAY_ERROR, display);
        put32(c, OBJ + C_ERROR, error);
        put32(c, OBJ + C_REMOTE_END_GAME, remote_end);
        if deep {
            put32(c, OBJ + C_LOCAL_UNPLUG_COUNT, 2);
            put32(c, OBJ + C_PAUSE_COUNT, 0);
            put32(c, OBJ + C_REMOTE_UNPLUG_COUNT, 2);
            put32(c, OBJ + C_PAUSE_COUNT_1, 0);
        } else {
            put32(
                c,
                OBJ + C_LOCAL_UNPLUG_COUNT,
                if (seed >> 1) & 1 != 0 { 5 } else { 2 },
            );
            put32(
                c,
                OBJ + C_PAUSE_COUNT,
                if (seed >> 2) & 1 != 0 { 7 } else { 0 },
            );
            put32(
                c,
                OBJ + C_REMOTE_UNPLUG_COUNT,
                if (seed >> 3) & 1 != 0 { 3 } else { 2 },
            );
            put32(
                c,
                OBJ + C_PAUSE_COUNT_1,
                if (seed >> 4) & 1 != 0 { 8 } else { 0 },
            );
        }
        let lag = match (seed / 2) % 3 {
            0 => 0x4500_0000,
            1 => 0x4561_0000,
            _ => 0x4600_0000,
        };
        put32(c, OBJ + C_STALL_TIMER, lag);
        let deadline = match (seed / 4) % 5 {
            0 => 0,
            1 => (-3i32) as u32,
            2 => 1,
            3 => 5,
            _ => 0x7fff_ffff,
        };
        put32(c, OBJ + C_LINK_TIMEOUT, deadline);
        put32(c, OBJ + C_CHANNEL, (seed % 3) as u32);
        c.g[A0][0] = sx(OBJ);
    }

    // Calls: TickQuitCountdown (display error), GetChannelStatus, LatchResultFlags and
    // EndSession (faked). Branches: +8 >0 tick; +4 nonzero; +8c nonzero end; status nonzero
    // latch+end; each of the four chain guards fail/pass; float lag < 3600 (deadline path) vs
    // >= 3600 (latch+end); deadline <=0, decrement to >0, decrement to 0 (timeout set +
    // latch+end).
    #[test]
    fn check_connection_boundary() {
        fakes::boundary(a_check_connection, SEEDS, &check_connection_fixture);
    }

    // --- cGameComm_EndSession. -----------------------------------------------------------------

    /// Seeds below 64 cross the chain bits; seeds 64..127 force the race-active tail with the
    /// race-manager word both ways and the VOIP pointer absent/present.
    fn end_session_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_78f8);
        clear_words(c, OBJ, 0x200);
        clear_words(c, APP, 0x40);
        clear_words(c, GAME, 0x300);
        clear_words(c, HOST, 0x40);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        put32(c, APP + APP_GAME_MODULE, GAME);
        put32(
            c,
            GAME_GP.wrapping_add(GP_VOIP),
            if (seed / 8) % 2 == 0 { 0 } else { HOST },
        );
        let deep = seed >= 64;
        let bit = |k: u32| ((seed >> k) & 1) as u32;
        put32(c, OBJ + C_ERROR, if seed % 16 == 0 { 1 } else { 0 });
        if deep {
            put32(c, OBJ + C_DESYNC, 0);
            put32(c, OBJ + C_CHEATING, 0);
            put32(
                c,
                OBJ + C_COMM_ERROR,
                if (seed / 2) % 2 == 0 { 0 } else { 1 },
            );
            put32(c, OBJ + C_REMOTE_EXIT_GAME, 1);
            put32(c, OBJ + C_LOCAL_FINISHED_RACE, 0);
            put32(c, OBJ + C_RACE_IN_PROGRESS, 1);
            put32(
                c,
                GAME + GAME_RACE_MANAGER,
                if (seed / 4) % 2 == 0 { 0 } else { 7 },
            );
        } else {
            put32(c, OBJ + C_DESYNC, bit(0));
            put32(c, OBJ + C_CHEATING, bit(1));
            put32(c, OBJ + C_COMM_ERROR, bit(2));
            put32(c, OBJ + C_REMOTE_EXIT_GAME, bit(3));
            put32(c, OBJ + C_LOCAL_FINISHED_RACE, bit(4));
            put32(c, OBJ + C_RACE_IN_PROGRESS, bit(5));
            put32(c, GAME + GAME_RACE_MANAGER, bit(6));
        }
        c.g[A0][0] = sx(OBJ);
    }

    // Calls: VOIP_Man_Stop (when the host pointer is nonzero), UpdateWaitPopup and
    // TickQuitCountdown (faked). Branches: +4 error early exit; +0xc and +0x24 skip chain; +0x30
    // zero vs nonzero (with +0x88 zero skip, nonzero +0xa0 zero/nonzero); +0x80 zero/nonzero race
    // path storing abort reason 4 when the race manager is set; host pointer zero/nonzero.
    #[test]
    fn end_session_boundary() {
        fakes::boundary(a_end_session, SEEDS, &end_session_fixture);
    }

    // --- cGameComm_TickQuitCountdown. ----------------------------------------------------------

    /// Early-out words, UI state result (null / challenge byte under the mask / other), and the
    /// interface chain pointer (null / wrapped-zero / live).
    fn tick_quit_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_79c8);
        clear_words(c, OBJ, 0x200);
        clear_words(c, APP, 0x40);
        clear_words(c, GAME, 0x80);
        clear_words(c, UI_OBJ, 0x40);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        put32(c, APP + APP_GAME_MODULE, GAME);
        let loading = seed % 16 == 0;
        let error = match (seed / 16) % 4 {
            0 => 0u32,
            1 => 1,
            2 => 3,
            _ => 5,
        };
        let chain = match seed % 4 {
            0 => 0,
            1 | 2 => CHAIN,
            _ => 0xffff_ffe8,
        };
        put32(c, GAME + GAME_UI_STATE, chain);
        let ui_mode = (seed / 4) % 3;
        let ui_ptr = if ui_mode == 0 { 0 } else { UI_OBJ };
        put32(c, CFG_UI_PTR, ui_ptr);
        let byte = match ui_mode {
            0 => 0,
            1 => {
                if (seed / 12) % 2 == 0 {
                    5
                } else {
                    0x45
                }
            }
            _ => {
                if (seed / 12) % 2 == 0 {
                    0
                } else {
                    0x3f
                }
            }
        };
        c.bus.write8(UI_OBJ.wrapping_add(0x1d), byte as u8);
        put32(c, OBJ + C_LOADING, if loading { 1 } else { 0 });
        put32(c, OBJ + C_DISPLAY_ERROR, error);
        put32(c, GAME_GP.wrapping_sub(GP_QUIT_INDEX), (seed % 5) as u32);
        put32(c, GAME_GP.wrapping_sub(GP_QUIT_SAVED), 0x1111_0000 + seed);
        put32(c, QUIT_SAVED_SOURCE, 0x2222_0000 ^ seed);
        for i in 0..16u32 {
            put32(c, QUIT_SCREEN_TABLE.wrapping_add(4 * i), 0);
        }
        c.g[A0][0] = sx(OBJ);
    }

    // Calls: UIStateMgr_GetActiveState (with `a0 = chain + 0x18`) and GameUI_OpenScreen (0x27),
    // faked. Branches: loading early exit; display error <=0; chain null; chain wrapped so
    // `chain+0x18 == 0`; active state null / byte&0x3f == 5 / != 5; countdown decrement still
    // positive (3/5) vs zero (1) opening the screen and writing the quit table / saved word.
    #[test]
    fn tick_quit_countdown_boundary() {
        fakes::boundary(a_tick_quit_countdown, SEEDS, &tick_quit_fixture);
    }

    // --- cGameComm_PopPacket. ------------------------------------------------------------------

    /// Error flag, ring selector (0..3 plus a high-word-only 64-bit flag), empty ring, normal
    /// pop, wrapped tail 64, negative tail -2 (signed remainder path), payload lengths, reset
    /// flag zero/nonzero and timeout positive/non-positive.
    fn pop_packet_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_7bd8);
        clear_words(c, OBJ, 0x400);
        clear_words(c, PACKET, 0x40);
        let flag: u64 = if seed % 32 == 31 {
            1u64 << 32
        } else {
            ((seed >> 2) % 4) as u64
        };
        let low = flag as u32;
        let queue = OBJ
            .wrapping_add(C_READ_QUEUE)
            .wrapping_add(low.wrapping_mul(C_QUEUE_SIZE));
        put32(c, OBJ + C_ERROR, if seed % 16 == 0 { 1 } else { 0 });
        let empty = seed % 8 == 1;
        let neg = seed % 32 == 9;
        let wrap = seed % 32 == 13;
        if empty {
            put32(c, queue + C_QUEUE_HEAD, 0);
            put32(c, queue + C_QUEUE_TAIL, 0);
        } else if neg {
            put32(c, queue + C_QUEUE_HEAD, PACKET);
            put32(c, queue + C_QUEUE_TAIL, 0xffff_fffe);
        } else if wrap {
            put32(c, queue + C_QUEUE_HEAD, 65);
            put32(c, queue + C_QUEUE_TAIL, 64);
            put32(c, queue + C_QUEUE_SLOTS, PACKET);
        } else {
            put32(c, queue + C_QUEUE_HEAD, 2);
            put32(c, queue + C_QUEUE_TAIL, 1);
            put32(c, queue + C_QUEUE_SLOTS + 4, PACKET);
        }
        let len = [12u32, 4, 8, 5][((seed / 2) % 4) as usize];
        c.bus.write16(PACKET.wrapping_add(2), len as u16);
        for i in 0..8u32 {
            put32(
                c,
                PACKET.wrapping_add(4 + 4 * i),
                0xabcd_0000 ^ seed.wrapping_add(i),
            );
        }
        put32(c, OBJ + C_SYNC_INPUT_DELAY, 0x1111_1111);
        put32(c, OBJ + C_WAITING_TIMER, 0x2222_2222);
        put32(c, OBJ + C_STALL_THRESHOLD, 0x3333_3333);
        put32(c, OBJ + C_WAITING_MESSAGE, 0x4444_4444);
        let timeout = match (seed / 3) % 4 {
            0 => 0,
            1 => 5,
            2 => (-2i32) as u32,
            _ => 1,
        };
        put32(c, OBJ + C_LINK_TIMEOUT, timeout);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = flag;
        c.g[A2][0] = sx(DEST);
    }

    // Calls: ReceivePackets, EA_MemCopy, FreePacket and SetTimeoutTimer (faked). Branches: +4
    // error; empty ring; non-empty ring with ring 0..3 and high-word-only flag; tail positive
    // (normal / wrapped 64) vs negative (-2); payload length 4/5/8/12; reset words cleared when
    // ring flag == 0 vs kept nonzero; link timeout <=0 vs positive rearm.
    #[test]
    fn pop_packet_boundary() {
        fakes::boundary(a_pop_packet, SEEDS, &pop_packet_fixture);
    }

    // --- cGameComm_ReceivePackets. -------------------------------------------------------------

    /// Present flag, cached packet pointer, ring head/tail modes (normal, full, negative head,
    /// one-deep), and a bounded ChannelRecv progress counter (0..2) so every drain loop ends.
    fn receive_packets_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_7cd8);
        clear_words(c, OBJ, 0x400);
        clear_words(c, PACKET, 0x40);
        put32(c, GAME_GP.wrapping_sub(GP_CONN), CONN);
        put32(c, CFG_ALLOC, PACKET);
        let b = (seed / 2) % 4;
        c.bus.write8(PACKET, b as u8);
        let queue = OBJ
            .wrapping_add(C_READ_QUEUE)
            .wrapping_add(b.wrapping_mul(C_QUEUE_SIZE));
        match (seed / 16) % 4 {
            0 => {
                put32(c, queue + C_QUEUE_HEAD, 0);
                put32(c, queue + C_QUEUE_TAIL, 0);
            }
            1 => {
                put32(c, queue + C_QUEUE_HEAD, 31);
                put32(c, queue + C_QUEUE_TAIL, 0);
            }
            2 => {
                put32(c, queue + C_QUEUE_HEAD, 0xffff_ffff);
                put32(c, queue + C_QUEUE_TAIL, 0);
            }
            _ => {
                put32(c, queue + C_QUEUE_HEAD, 5);
                put32(c, queue + C_QUEUE_TAIL, 4);
            }
        }
        put32(c, OBJ + C_ERROR, if seed % 16 == 0 { 1 } else { 0 });
        put32(c, OBJ + C_CHANNEL, ((seed / 4) % 4) as u32);
        if seed % 4 == 1 {
            put32(c, OBJ + C_PACKET_CACHE, PACKET);
        }
        put32(c, CFG_RECV, ((seed / 8) % 3) as u32);
        c.g[A0][0] = sx(OBJ);
    }

    // Calls: AllocPacket, ChannelRecv and BuiltinDelete (faked, bounded progress). Branches: +4
    // error early return; cached packet path vs allocation path; ChannelRecv returned 0 (free
    // cached packet) vs nonzero (drain); ring full (`head - tail >= 31`) exit without enqueue;
    // normal enqueue; negative head (signed-remainder slot), one-deep ring, repeated drain.
    #[test]
    fn receive_packets_boundary() {
        fakes::boundary(a_receive_packets, SEEDS, &receive_packets_fixture);
    }

    // --- cGameComm_Update. ---------------------------------------------------------------------

    /// The old body's two state jump tables (`.rodata` at `0x480510` for a server, `0x480550`
    /// for a client; zero in the test machine): the arm of each state.
    const STATE_TABLE_SERVER: [u32; 16] = [
        0x0025_7428,
        0x0025_72e8,
        0x0025_72f8,
        0x0025_7310,
        0x0025_7320,
        0x0025_7338,
        0x0025_7464,
        0x0025_7488,
        0x0025_7348,
        0x0025_7370,
        0x0025_7518,
        0x0025_738c,
        0x0025_7398,
        0x0025_75dc,
        0x0025_73a8,
        0x0025_75f8,
    ];
    const STATE_TABLE_CLIENT: [u32; 16] = [
        0x0025_73dc,
        0x0025_743c,
        0x0025_7464,
        0x0025_73f0,
        0x0025_7418,
        0x0025_74e0,
        0x0025_7518,
        0x0025_7488,
        0x0025_74ac,
        0x0025_7584,
        0x0025_75b8,
        0x0025_753c,
        0x0025_7560,
        0x0025_75dc,
        0x0025_75f0,
        0x0025_75f8,
    ];

    fn put_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.sb(at.wrapping_add(i as u32), *b as u64);
        }
    }

    /// Ping phase (`(seed / 34) % 8`): 0 timer off; 1 reply with the wrong tag, then an empty
    /// queue with the send delay run out (a ping request); 2 tag match with no known pings, send
    /// delay counting down; 3 and 4 tag match with the id at index 0 / 2 of three (ends the phase,
    /// timer 0); 5 tag match, no id known (full scan), delay counting down; 6 timer 1 (counted
    /// to 0, nothing queued); 7 reply with a zero first header word, four pings already sent.
    /// Then the stall timer decay (1.0, 0.1 clamped, 0, -0.0, exactly the step, 4096.0) and the
    /// unpause countdown (0, 1, 5, -1); the first or second `CheckConnection` answer ends the
    /// update (`(seed / 272) % 3`); then the state machine: `seed % 34` is server/client times
    /// state 0..15 and an out-of-range state (unsigned compare), with both timer-idle answers
    /// taken from the seed so every `if idle` arm is taken and skipped. Not covered: a payload
    /// shorter than the tag without a NUL (the old body would read stale stack), an event due at
    /// a back edge (native code charges no cycles).
    fn update_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_70d8);
        clear_words(c, OBJ, 0x600 / 4);
        clear_words(c, APP, 0x40);
        clear_words(c, UPD_PING, 0x40);
        clear_words(c, UPD_PBUF, 0x80);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        put32(c, GAME_GP.wrapping_sub(GP_CONN), CONN);
        put32(c, GAME_GP.wrapping_sub(GP_STALL_STEP), 0x3e19_999a);
        put32(c, APP + APP_BE_LIBRARY, 0x00c1_0000);
        put_bytes(c, PING_TAG, b"SSXPingServer\0");
        for i in 0..16usize {
            put32(c, 0x0048_0510 + 4 * i as u32, STATE_TABLE_SERVER[i]);
            put32(c, 0x0048_0550 + 4 * i as u32, STATE_TABLE_CLIENT[i]);
        }

        let state_case = seed % 34;
        let server = state_case / 17;
        let state = if state_case % 17 == 16 {
            0xffff_fff0
        } else {
            state_case % 17
        };
        let ping_case = (seed / 34) % 8;
        let chk_case = (seed / 272) % 3;
        let idle = (seed / 5) % 4;

        put32(c, OBJ + C_STATE, state);
        put32(c, OBJ + C_SERVER, server);
        put32(c, OBJ + C_CHANNEL, 7);
        put32(c, OBJ + C_BE_BUFFER, 0x00c2_0000);
        put32(c, OBJ + C_BE_BUFFER_SIZE, 0xc44);
        put32(c, OBJ + C_PING_SOCKET, UPD_PING);
        put32(c, OBJ + C_PING_ADDR, 0x0a00_0001);
        let stall = [
            0x3f80_0000,
            0x3dcc_cccd,
            0,
            0x8000_0000,
            0x3e19_999a,
            0x4580_0000,
        ][(seed % 6) as usize];
        put32(c, OBJ + C_STALL_TIMER, stall);
        put32(
            c,
            OBJ + C_UNPAUSE_TIMER,
            [0, 1, 5, 0xffff_ffff][((seed / 7) % 4) as usize],
        );

        put32(c, CFG_U, if chk_case == 1 { 1 } else { 0 });
        put32(c, CFG_U + 4, if chk_case == 2 { 1 } else { 0 });
        put32(c, CFG_U + 8, idle & 1);
        put32(c, CFG_U + 0xc, idle >> 1);
        put32(c, CFG_U + 0x10, 0x00c3_0000);
        put32(c, CFG_U + 0x14, 0x3f00_0000 | seed);
        put32(c, CFG_U + 0x18, 0x00c4_0000 | seed);
        put32(c, CFG_U + 0x1c, 0);

        // The ping object: flagged (no re-arm RPC), reply buffer at `UPD_PBUF`.
        put32(c, UPD_PING + 4, 1);
        put32(c, UPD_PING + 0x10, UPD_PBUF);
        let ids = [0x1111_0001, 0x2222_0002, 0x3333_0003];
        for (i, id) in ids.iter().enumerate() {
            put32(c, OBJ + C_PING_ID + 4 * i as u32, *id);
        }
        let reply = |c: &mut Cpu, word0: u32, id: u32, text: &[u8]| {
            put32(c, UPD_PBUF, word0);
            put32(c, UPD_PBUF + 4, 0x0a00_0001);
            put32(c, UPD_PBUF + 8, id);
            put32(c, UPD_PBUF + 12, 0x5555_aaaa);
            put_bytes(c, UPD_PBUF + 0x10, text);
            put32(c, UPD_PING, 0x10 + text.len() as u32);
        };
        let good = b"SSXPingServer\0name=x\0";
        match ping_case {
            0 => put32(c, OBJ + C_PING_TIMER, 0),
            1 => {
                put32(c, OBJ + C_PING_TIMER, 3);
                put32(c, OBJ + C_PING_COUNT, 2);
                put32(c, OBJ + C_PING_DELAY, 0);
                reply(c, 0x77, ids[0], b"XXXPingServer\0name=x\0");
            }
            2 => {
                put32(c, OBJ + C_PING_TIMER, 3);
                put32(c, OBJ + C_PING_COUNT, 0);
                put32(c, OBJ + C_PING_DELAY, 3);
                reply(c, 0x77, ids[0], good);
            }
            3 | 4 | 5 => {
                put32(c, OBJ + C_PING_TIMER, 2);
                put32(c, OBJ + C_PING_COUNT, 3);
                put32(c, OBJ + C_PING_DELAY, 1);
                let id = match ping_case {
                    3 => ids[0],
                    4 => ids[2],
                    _ => 0x4444_0004,
                };
                reply(c, 0x77, id, good);
            }
            6 => {
                put32(c, OBJ + C_PING_TIMER, 1);
                put32(c, OBJ + C_PING_COUNT, 1);
            }
            _ => {
                put32(c, OBJ + C_PING_TIMER, 4);
                put32(c, OBJ + C_PING_COUNT, 4);
                reply(c, 0, ids[0], good);
            }
        }
        c.g[A0][0] = sx(OBJ);
    }

    // The old body's `STRNCMP` call is the typed side's Rust tag compare, and the old body runs
    // `ProtoPingResponse` for real (folded): the strncmp call is dropped, its RAM effects stay.
    fn update_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0041_6b18 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn update_boundary() {
        fakes::boundary_mapped(a_update, 816, &update_fixture, update_map, &[]);
    }
}
