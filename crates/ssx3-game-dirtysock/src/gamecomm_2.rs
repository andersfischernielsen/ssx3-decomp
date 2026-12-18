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
//! `cGameComm_Update` (0x002570d8) is **held out of `TYPED` under Rule 4**. Its old `0x160`-byte
//! frame holds a 0x100-byte payload buffer at `sp+0` written by the legacy `PROTO_PING_RESPONSE`
//! (0x003e7500, which copies the reply payload through `0x0041605c` into the `a1 = sp` pointer),
//! then read by legacy `STRNCMP` (0x00416b18, `a0 = sp`, `a1 = "SSXPingServer"`,
//! `a2 = 0xd`). The same response writes a 16-byte header at `sp+0x100` (its `a3` argument); typed
//! code later reads the word at `sp+0x108` to compare against `mPingID[]`. The function is
//! therefore left register-level with its old body and the frontier stops at `cGameComm_Update`.
//!
//! `cGameComm_ReceivePackets` is a dispatcher-shaped drain loop whose back edge at `0x00257d00`
//! can unwind a VBlank; it keeps the old `0x40` frame (with `ra`/`s0`..`s2` saved) and accepts the
//! drain-head resume by reading `this` from `s0` and the packet from `a3`, as the old twin does.
//! No kernel services are used or dropped. Floats: `cGameComm_CheckConnection` compares the stall
//! timer against `3600.0f` with `FpuF32` (`c.le.s`). Not reproduced on purpose: cycle charges,
//! stack frames and saved registers (apart from the resumable `ReceivePackets` frame), event
//! timing (native code charges no cycles), and stale argument lanes for callees that ignore them.

use crate::abi::{arg, arg64, div, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::back_edge_unwinds;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const C_GAME_COMM_TICK_QUIT_COUNTDOWN: u32 = 0x0025_79c8;
const C_COMM_SYSTEM_GET_CHANNEL_STATUS: u32 = 0x0025_5e40;
const C_GAME_COMM_LATCH_RESULT_FLAGS: u32 = 0x0025_7678;
const C_GAME_COMM_END_SESSION: u32 = 0x0025_78f8;
const C_VOIP_MAN_STOP: u32 = 0x0026_6df8;
const C_GAME_COMM_UPDATE_WAIT_POPUP: u32 = 0x0025_8cb0;
const UI_STATE_MGR_GET_ACTIVE_STATE: u32 = 0x0039_fa88;
const GAME_UI_OPEN_SCREEN: u32 = 0x0020_ab50;
const C_GAME_COMM_RECEIVE_PACKETS: u32 = 0x0025_7cd8;
const EA_MEM_COPY: u32 = 0x003e_6574;
const C_GAME_COMM_FREE_PACKET: u32 = 0x0025_81b8;
const C_GAME_COMM_SET_TIMEOUT_TIMER: u32 = 0x0025_8870;
const C_GAME_COMM_ALLOC_PACKET: u32 = 0x0025_8188;
const C_COMM_SYSTEM_CHANNEL_RECV: u32 = 0x0025_5dc0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest state and offsets. ------------------------------------------------------------------

/// GP-relative globals: the app (`gp - 0x848`), the comm system (`gp - 0x238`), the VOIP manager
/// (`gp + 0x304`), the quit-screen saved word (`gp - 0x6a0`) and its index (`gp - 0x69c`).
const GP_APP: u32 = 0x848;
const GP_CONN: u32 = 0x238;
const GP_VOIP: u32 = 0x304;
const GP_QUIT_SAVED: u32 = 0x6a0;
const GP_QUIT_INDEX: u32 = 0x69c;

/// Application and game-module fields: game module (`app + 0x84`), the UI state manager's list
/// (`game + 0x48`) and the AI race manager (`game + 0x224`).
const APP_GAME_MODULE: u32 = 0x84;
const GAME_UI_STATE: u32 = 0x48;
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
const RECV_FRAME: u32 = 0x40;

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
    if !tail {
        if rd32(c, this.wrapping_add(C_ERROR)) == 0 {
            let state = c.lw(this.wrapping_add(C_STATE)) as i64;
            if state < 15 {
                tail = true;
            }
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
    let v0;
    if (v1 as i32) <= 0 {
        v0 = rd32(c, this.wrapping_add(C_PAUSE_TIMEOUT));
    } else {
        let overlay_paused = rd32(c, this.wrapping_add(C_PAUSE_MENU)) != 0
            && rd32(c, this.wrapping_add(C_PAUSE_MENU_PEER)) != 0;
        if !overlay_paused {
            wr32(c, this.wrapping_add(C_OVERLAY_TIMEOUT), v1.wrapping_sub(1));
        }
        v0 = rd32(c, this.wrapping_add(C_PAUSE_TIMEOUT));
    }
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
        gcall(c, C_GAME_COMM_TICK_QUIT_COUNTDOWN, [this])?;
        return Ok(1);
    }
    if c.lw(this.wrapping_add(C_ERROR)) != 0 {
        return Ok(1);
    }
    if c.lw(this.wrapping_add(C_REMOTE_END_GAME)) != 0 {
        gcall(c, C_GAME_COMM_END_SESSION, [this])?;
        return Ok(1);
    }
    let conn = rd32(c, gp_below(c, GP_CONN));
    let channel = rd32(c, this.wrapping_add(C_CHANNEL));
    let _ = gcall(c, C_COMM_SYSTEM_GET_CHANNEL_STATUS, [conn, channel])?;
    let status = c.g[V0][0];
    if status != 0 {
        gcall(c, C_GAME_COMM_LATCH_RESULT_FLAGS, [this])?;
        gcall(c, C_GAME_COMM_END_SESSION, [this])?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_LOCAL_UNPLUG_COUNT)) as i64) >= 3 {
        wr32(c, this.wrapping_add(C_CHEATING), 3);
        gcall(c, C_GAME_COMM_END_SESSION, [this])?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_PAUSE_COUNT)) as i64) >= 6 {
        wr32(c, this.wrapping_add(C_CHEATING), 2);
        gcall(c, C_GAME_COMM_END_SESSION, [this])?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_REMOTE_UNPLUG_COUNT)) as i64) >= 3 {
        wr32(c, this.wrapping_add(C_CHEATING_1), 3);
        gcall(c, C_GAME_COMM_END_SESSION, [this])?;
        return Ok(1);
    }
    if (c.lw(this.wrapping_add(C_PAUSE_COUNT_1)) as i64) >= 6 {
        wr32(c, this.wrapping_add(C_CHEATING_1), 2);
        gcall(c, C_GAME_COMM_END_SESSION, [this])?;
        return Ok(1);
    }
    let lag = FpuF32(rd32(c, this.wrapping_add(C_STALL_TIMER)));
    if FpuF32(0x4561_0000).le(lag) {
        gcall(c, C_GAME_COMM_LATCH_RESULT_FLAGS, [this])?;
        gcall(c, C_GAME_COMM_END_SESSION, [this])?;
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
    gcall(c, C_GAME_COMM_LATCH_RESULT_FLAGS, [this])?;
    gcall(c, C_GAME_COMM_END_SESSION, [this])?;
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
    let race_manager = c.lw(game.wrapping_add(GAME_RACE_MANAGER));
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
        gcall(c, C_VOIP_MAN_STOP, [voip])?;
    }
    gcall(c, C_GAME_COMM_UPDATE_WAIT_POPUP, [this])?;
    wr32(c, this.wrapping_add(C_SYNC_INPUT), 0);
    wr32(c, this.wrapping_add(C_CONNECTED), 0);
    wr32(c, this.wrapping_add(C_DISPLAY_ERROR), 1);
    wr32(c, this.wrapping_add(C_ERROR), 1);
    gcall(c, C_GAME_COMM_TICK_QUIT_COUNTDOWN, [this])?;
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
    let chain = c.lw(game.wrapping_add(GAME_UI_STATE));
    let chain_missing = chain == 0;
    let state_arg = (chain as u32).wrapping_add(0x18);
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

/// What each ring's reader takes from it, for [`ssx3_core::refused`].
const RING_READS: [&str; 4] = ["pad sample", "chat line", "bulk data", "control packet"];

/// `int cGameComm_PopPacket(cGameComm* self, int ring, void* out, int room)` (0x00257bd8): with
/// no comm error, drain the channel and pop one packet from receive ring `ring`, copy its payload
/// (`length - 4` bytes) to `out`, free the packet, clear the stall counters when `ring == 0`,
/// rearm the link timeout to `0x708` when it is positive, and return the payload length.
///
/// The game copies as much as the packet says, whatever `room` its caller passed. One that would
/// not fit (only the other side's game can send it, and its own never does) is dropped instead,
/// as if empty, and the race link ends on it ([`ssx3_core::refused`]).
pub fn pop_packet(c: &mut Cpu, this: u32, ring: u64, out: u32, room: u32) -> R<u32> {
    if c.lw(this.wrapping_add(C_ERROR)) != 0 {
        return Ok(0);
    }
    let _ = gcall(c, C_GAME_COMM_RECEIVE_PACKETS, [this])?;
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
    let mut payload = length.wrapping_sub(4);
    if payload <= room {
        let payload_sx = sx(payload);
        gcall(
            c,
            EA_MEM_COPY,
            [out, packet.wrapping_add(4), payload_sx as u32],
        )?;
    } else {
        ssx3_core::refused::refuse(RING_READS[ring as usize % RING_READS.len()]);
        payload = 0;
    }
    gcall(c, C_GAME_COMM_FREE_PACKET, [this, packet])?;
    if ring == 0 {
        wr32(c, this.wrapping_add(C_SYNC_INPUT_DELAY), 0);
        wr32(c, this.wrapping_add(C_WAITING_TIMER), 0);
        wr32(c, this.wrapping_add(C_STALL_THRESHOLD), 0);
        wr32(c, this.wrapping_add(C_WAITING_MESSAGE), 0);
    }
    let timeout = c.lw(this.wrapping_add(C_LINK_TIMEOUT));
    if (timeout as i64) > 0 {
        gcall(c, C_GAME_COMM_SET_TIMEOUT_TIMER, [this, 0x708, 0])?;
    }
    Ok(payload)
}

// --- cGameComm_ReceivePackets. -----------------------------------------------------------------

fn recv_finish(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(0x30));
    c.lq(S1, frame.wrapping_add(0x20));
    c.lq(S2, frame.wrapping_add(0x10));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(RECV_FRAME));
    c.pc = ra as u32;
}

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

fn recv_run(c: &mut Cpu, this: u32, frame: u32, resume: Option<u32>) -> R<()> {
    let mut pending = resume;
    loop {
        if let Some(packet) = pending.take() {
            if recv_drain(c, this, packet) {
                recv_finish(c, frame);
                return Ok(());
            }
            if c.lw(this.wrapping_add(C_ERROR)) != 0 {
                recv_finish(c, frame);
                return Ok(());
            }
            continue;
        }
        let cached = rd32(c, this.wrapping_add(C_PACKET_CACHE));
        if cached != 0 {
            c.g[A3][0] = sx(cached);
            if back_edge_unwinds(c, RECV_HEAD) {
                return Err(Unwound);
            }
            if recv_drain(c, this, cached) {
                recv_finish(c, frame);
                return Ok(());
            }
            if c.lw(this.wrapping_add(C_ERROR)) != 0 {
                recv_finish(c, frame);
                return Ok(());
            }
            continue;
        }
        let packet = gcall(c, C_GAME_COMM_ALLOC_PACKET, [this])?;
        let conn = rd32(c, gp_below(c, GP_CONN));
        let channel = rd32(c, this.wrapping_add(C_CHANNEL));
        wr32(c, this.wrapping_add(C_PACKET_CACHE), packet);
        let _ = gcall(c, C_COMM_SYSTEM_CHANNEL_RECV, [conn, channel, packet, 0xf0])?;
        let received = c.g[V0][0];
        if received != 0 {
            let cached = rd32(c, this.wrapping_add(C_PACKET_CACHE));
            c.g[A3][0] = sx(cached);
            if back_edge_unwinds(c, RECV_HEAD) {
                return Err(Unwound);
            }
            if recv_drain(c, this, cached) {
                recv_finish(c, frame);
                return Ok(());
            }
            if c.lw(this.wrapping_add(C_ERROR)) != 0 {
                recv_finish(c, frame);
                return Ok(());
            }
            continue;
        }
        let cached = rd32(c, this.wrapping_add(C_PACKET_CACHE));
        gcall(c, BUILTIN_DELETE, [cached])?;
        wr32(c, this.wrapping_add(C_PACKET_CACHE), 0);
        recv_finish(c, frame);
        return Ok(());
    }
}

fn receive_packets_entry(c: &mut Cpu, this: u32) -> R<()> {
    let frame = (c.g[SP][0] as u32).wrapping_sub(RECV_FRAME);
    c.g[SP][0] = sx(frame);
    c.sq(S0, frame.wrapping_add(0x30));
    c.sq(S1, frame.wrapping_add(0x20));
    c.sq(S2, frame.wrapping_add(0x10));
    c.sd(frame, c.g[RA][0]);
    c.g[S0][0] = sx(this);
    c.g[S1][0] = u64::MAX;
    c.g[S2][0] = C_QUEUE_SIZE as u64;
    if c.lw(this.wrapping_add(C_ERROR)) != 0 {
        recv_finish(c, frame);
        return Ok(());
    }
    recv_run(c, this, frame, None)
}

fn receive_packets_resume(c: &mut Cpu, this: u32, frame: u32, packet: u32) -> R<()> {
    recv_run(c, this, frame, Some(packet))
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

fn a_pop_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = pop_packet(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3));
    done_ret(c, ra, r);
}

fn a_receive_packets(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        RECV_ENTRY => {
            let this = arg(c, 0);
            let _ = receive_packets_entry(c, this);
        }
        RECV_HEAD => {
            let frame = c.g[SP][0] as u32;
            let this = c.g[S0][0] as u32;
            let packet = c.g[A3][0] as u32;
            let _ = receive_packets_resume(c, this, frame, packet);
        }
        _ => c.jump_out(pc, RECV_ENTRY, RECV_END),
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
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
                        return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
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
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002579C8),
                fake_2579c8,
                prev_cell(fake_2579c8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255E40),
                fake_255e40,
                prev_cell(fake_255e40),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00257678),
                fake_257678,
                prev_cell(fake_257678),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002578F8),
                fake_2578f8,
                prev_cell(fake_2578f8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266DF8),
                fake_266df8,
                prev_cell(fake_266df8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00258CB0),
                fake_258cb0,
                prev_cell(fake_258cb0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FA88),
                fake_39fa88,
                prev_cell(fake_39fa88),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0020AB50),
                fake_20ab50,
                prev_cell(fake_20ab50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00257CD8),
                fake_257cd8,
                prev_cell(fake_257cd8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_3e6574,
                prev_cell(fake_3e6574),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002581B8),
                fake_2581b8,
                prev_cell(fake_2581b8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00258870),
                fake_258870,
                prev_cell(fake_258870),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00258188),
                fake_258188,
                prev_cell(fake_258188),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255DC0),
                fake_255dc0,
                prev_cell(fake_255dc0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_317e50,
                prev_cell(fake_317e50),
            );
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
            ssx3_ee::s06::f_00257610__generated,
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
            ssx3_ee::s06::f_00257678__generated,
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
            ssx3_ee::s06::f_00257750__generated,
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
        fakes::boundary(
            ssx3_ee::s06::f_002577c8__generated,
            a_check_connection,
            SEEDS,
            &check_connection_fixture,
        );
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
        fakes::boundary(
            ssx3_ee::s06::f_002578f8__generated,
            a_end_session,
            SEEDS,
            &end_session_fixture,
        );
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
        fakes::boundary(
            ssx3_ee::s06::f_002579c8__generated,
            a_tick_quit_countdown,
            SEEDS,
            &tick_quit_fixture,
        );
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
        // The room: no bound, as in the reference, which copies whatever the packet claims (the
        // bound has its own test).
        c.g[A3][0] = u32::MAX as u64;
    }

    // Calls: ReceivePackets, EA_MemCopy, FreePacket and SetTimeoutTimer (faked). Branches: +4
    // error; empty ring; non-empty ring with ring 0..3 and high-word-only flag; tail positive
    // (normal / wrapped 64) vs negative (-2); payload length 4/5/8/12; reset words cleared when
    // ring flag == 0 vs kept nonzero; link timeout <=0 vs positive rearm.
    #[test]
    fn pop_packet_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_00257bd8__generated,
            a_pop_packet,
            SEEDS,
            &pop_packet_fixture,
        );
    }

    /// Set by the room test: `EA_MemCopy` copies, as the game's does.
    const CFG_COPY: u32 = CFG + 0x10;

    fn copying_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(CFG_COPY) == 0 {
            return fall_back(
                c,
                prev_cell(copying_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let (dst, src, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        answer(c, 0);
    }

    /// The room the caller passes bounds the copy: 8 bytes of bulk data into 8 bytes of room
    /// are copied whole; into 7 they are not copied at all, the caller is told none came, and the
    /// race link is told to end.
    #[test]
    fn pop_packet_copies_only_what_fits_the_callers_room() {
        // No error, ring 2 (bulk data) holding one 8-byte packet.
        const BULK_8: u32 = 8;
        for (room, popped) in [(8u32, 8u64), (7, 0)] {
            let mut c = crate::difftest::fresh();
            pop_packet_fixture(&mut c, BULK_8);
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                copying_mem_copy,
                prev_cell(copying_mem_copy),
            );
            put32(&mut c, CFG_COPY, 1);
            (0..16).for_each(|i| c.bus.write8(DEST + i, 0xee));
            c.g[A3][0] = room as u64;
            a_pop_packet(&mut c);
            assert_eq!(c.g[V0][0], popped, "room {room}");
            for i in 0..16 {
                let sent = c.bus.read8(PACKET + 4 + i);
                let expect = if popped != 0 && i < 8 { sent } else { 0xee };
                assert_eq!(c.bus.read8(DEST + i), expect, "room {room}, byte {i}");
            }
        }
        assert!(ssx3_core::refused::take().is_some());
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
        fakes::boundary(
            ssx3_ee::s06::f_00257cd8__generated,
            a_receive_packets,
            SEEDS,
            &receive_packets_fixture,
        );
    }
}
