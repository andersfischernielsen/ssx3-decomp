//! `gamecomm` (dirtysock, the in-race online game link), native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-gamecomm-1`): the peer timeout check, latency
//! calculation, link-timeout arming, the singleton create/destroy pair, the constructor and
//! destructor, and the handshake state switch.
//!
//! `cGameComm` stays in guest RAM at its real address and layout (`0x5f0` bytes), accessed through
//! the named C++ field offsets below because the rest of the online code still reads it. Calls to
//! every other function stay `gcall`/`gcall_full4` by address (same-unit calls included) so the
//! call logs match the old bodies'. `cGameComm_ctor` returns the whole incoming `a0` pointer and
//! `cGameComm_Create` passes the allocation and the two constructor lanes whole (`gcall_full4`),
//! as the old twins do.
//!
//! Floats: `cGameComm_calcLatency` (`max.s`, `c.lt.s`) and `cGameComm_checkActive`'s stall timer
//! (`add.s` with `1.0f`) use `FpuF32`; the constructor's latency initialisation only copies raw
//! words from `SSXApp->TimerPeriod`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, event back-edge
//! delivery in the constructor loops (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), stale argument registers left for callees that ignore them,
//! and the `v0` leftovers of void functions. Kernel services: none. No function of this list
//! holds private guest-stack scratch across calls (Rule 4).

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const EA_MEMSET: u32 = 0x003e_6448;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NETWORK_INT_GET_SYNC_DATA_SIZE: u32 = 0x0014_e2c0;
const C_GAME_COMM_SET_TIMEOUT_TIMER: u32 = 0x0025_8870;
const C_GAME_COMM_CTOR: u32 = 0x0025_6c78;
const C_GAME_COMM_FREE_PACKET: u32 = 0x0025_81b8;

// --- Guest data, tables and offsets. -----------------------------------------------------------

/// Globals relative to `gp`: the SSXApp pointer (`gp - 0x848`), the disc-tray flag (`gp + 0xde0`)
/// and the singleton block (`gp - 0x204`).
const GP_APP: u32 = 0x848;
const GP_TRAY_OPENED: u32 = 0xde0;
const GP_GAME_COMM: u32 = 0x204;
const APP_BE: u32 = 0x78;
const APP_TIMER_PERIOD: u32 = 0x14;
const APP_TIMER_TICK: u32 = 0x18;
const APP_TIMER_HZ: u32 = 0x10;
const APP_GAME_MODULE: u32 = 0x84;

/// `cGameComm` fields (C++ names from `include/online/gamecomm.h`).
const C_CONNECTED: u32 = 0x0;
const C_ERROR: u32 = 0x4;
const C_DISPLAY_ERROR: u32 = 0x8;
const C_DESYNC: u32 = 0xc;
const C_LOCAL_DISCONNECTED: u32 = 0x10;
const C_REMOTE_DISCONNECTED: u32 = 0x14;
const C_COMM_ERROR_WAS_SIGNIFICANT: u32 = 0x18;
const C_CHEATING: u32 = 0x24;
const C_LINK_TIMED_OUT: u32 = 0x2c;
const C_COMM_ERROR: u32 = 0x30;
const C_RACE_START_TIME: u32 = 0x34;
const C_LOCAL_END_TIME: u32 = 0x38;
const C_REMOTE_END_TIME: u32 = 0x3c;
const C_SYNC_INPUT: u32 = 0x40;
const C_SERVER: u32 = 0x44;
const C_ALONE: u32 = 0x48;
const C_PAUSE_COUNT: u32 = 0x4c;
const C_LOCAL_UNPLUG_COUNT: u32 = 0x54;
const C_REMOTE_UNPLUG_COUNT: u32 = 0x58;
const C_SYNC_INPUT_DELAY: u32 = 0x5c;
const C_WAITING_TIMER: u32 = 0x60;
const C_OVERLAY_TIMEOUT: u32 = 0x64;
const C_PAUSE_TIMEOUT: u32 = 0x68;
const C_CHANNEL: u32 = 0x6c;
const C_STATE: u32 = 0x70;
const C_PAUSE_MENU: u32 = 0x74;
const C_GAME_START_GATE: u32 = 0x7c;
const C_RACE_IN_PROGRESS: u32 = 0x80;
const C_WAITING_MESSAGE: u32 = 0x84;
const C_REMOTE_EXIT_GAME: u32 = 0x88;
const C_REMOTE_END_GAME: u32 = 0x8c;
const C_AT_FINISH_LINE: u32 = 0x90;
const C_LINK_TIMEOUT: u32 = 0x94;
const C_MESSAGE_DISPLAY: u32 = 0x98;
const C_PING_RESULT: u32 = 0x9c;
const C_LOCAL_FINISHED_RACE: u32 = 0xa0;
const C_REMOTE_FINISHED_RACE: u32 = 0xa4;
const C_STALL_THRESHOLD: u32 = 0xa8;
const C_LOADING: u32 = 0xac;
const C_STALL_TIMER: u32 = 0xb0;
const C_STALL_COUNT: u32 = 0xb4;
const C_PING_COUNT: u32 = 0xb8;
const C_PING_DELAY: u32 = 0xbc;
const C_PING_ADDR: u32 = 0xc0;
const C_PING_ID: u32 = 0xc4;
const C_NET_LATENCY: u32 = 0x114;
const C_LATENCY: u32 = 0x11c;
const C_NUM_SAMPLES: u32 = 0x120;
const C_ASYNC_READ_DATA: u32 = 0x124;
const C_ASYNC_READ_SIZE: u32 = 0x128;
const C_ASYNC_WRITE_DATA: u32 = 0x12c;
const C_PACKET_CACHE: u32 = 0x134;
const C_PING_TIMER: u32 = 0x138;
const C_PING_RECEIVED: u32 = 0x13c;
const C_PING_SOCKET: u32 = 0x140;
const C_READ_QUEUE: u32 = 0x144;
const C_QUEUE_SIZE: u32 = 0x88;
const C_QUEUE_COUNT: u32 = 4;
const C_QUEUE_HEAD: u32 = 0x0;
const C_QUEUE_TAIL: u32 = 0x4;
const C_QUEUE_SLOTS: u32 = 0x8;
const C_QUEUE_SLOTS_BYTES: u32 = 0x80;
const C_WRITE_QUEUE: u32 = 0x364;
const C_BE_BUFFER: u32 = 0x3ec;
const C_BE_BUFFER_SIZE: u32 = 0x3f0;
const C_SYNC_WAIT_COMPLETE: u32 = 0x3f4;
const C_UNPAUSE_FLAG: u32 = 0x3f8;
const C_UNPAUSE_TIMER: u32 = 0x3fc;
const C_CHECKSUM_SENT: u32 = 0x400;
const C_CHECKSUM_RECEIVED: u32 = 0x404;
const C_AI_TICK: u32 = 0x408;
const C_CHECKSUM_BUFFER: u32 = 0x410;
const C_CHECKSUM_BUFFER_BYTES: u32 = 0xf0;

/// `cGameComm::mState` values and the setState jump table.
const STATE_SETTINGS_ARM: u32 = 0x480_4d0;
const STATE_ENTRY_START: u32 = 0x0025_7038;
const STATE_ENTRY_END: u32 = 0x0025_70d4;
const STATE_LABEL_GAME_ACTIVE: u32 = 0x0025_7078;
const STATE_LABEL_GAME_OVER: u32 = 0x0025_70a0;
const STATE_LABEL_ARM: u32 = 0x0025_70ac;
const STATE_LABEL_STORE: u32 = 0x0025_70bc;
const LINK_TIMEOUT_GAME_ACTIVE: u32 = 0xe10;
const LINK_TIMEOUT_HANDSHAKE: u32 = 0x708;
const RACE_STATE_COUNTDOWN: u32 = 4;
const RACE_STATE_RACE: u32 = 5;
const STALL_ONSET_TICKS: u32 = 10;
const STALL_LIMIT_TICKS: u32 = 1800;
const WAITING_NOTICE_TICKS: u32 = 60;
const CHEAT_DISC_TRAY_OPENED: u32 = 1;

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
fn gp_off(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_below(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// Call `f` with whole 64-bit `a0`..`a3` lanes and return the whole `v0` register (the old
/// constructor and singleton creation forward noncanonical upper words and return the pointer
/// register unchanged).
fn gcall_full4(c: &mut Cpu, f: u32, regs: [u64; 4]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Signed 32-bit division with the R5900's `div` results for divide-by-zero and `INT_MIN / -1`
/// (only the quotient is stored by `cGameComm::cGameComm`).
fn div_signed(n: u32, d: u32) -> u32 {
    let (n, d) = (n as i32, d as i32);
    let q = if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    };
    q as u32
}

// --- cGameComm_CheckPeerTimeout. ---------------------------------------------------------------

/// `void cGameComm_checkActive(cGameComm* self)` (0x257a80): track an unresponsive peer, show the
/// waiting notice and end a timed-out or desynced session. A paused peer is not late, because it
/// sends nothing while paused. The stall timer and stall count only change during the countdown
/// and the race. Opening the disc tray ends the session too (`mCheating[0] = 1`).
pub fn c_game_comm_check_peer_timeout(c: &mut Cpu, comm: u32) -> R<()> {
    if rd32(c, comm.wrapping_add(C_CHEATING)) != 0 {
        return Ok(());
    }
    let local_paused = rd32(c, comm.wrapping_add(C_PAUSE_MENU)) != 0;
    let tray_at_entry = c.lw(gp_off(c, GP_TRAY_OPENED)) != 0;
    if local_paused {
        if tray_at_entry {
            wr32(c, comm.wrapping_add(C_CHEATING), CHEAT_DISC_TRAY_OPENED);
            crate::gamecomm_2::call_end_session(c, comm)?;
        }
        return Ok(());
    }
    if rd32(c, comm.wrapping_add(C_GAME_START_GATE)) != 0 {
        let peer_paused = rd32(c, comm.wrapping_add(C_PAUSE_MENU + 4)) != 0;
        let mut count_late = false;
        if !peer_paused {
            let grace = c.lw(comm.wrapping_add(C_UNPAUSE_TIMER)) as i64;
            if !(grace > 0) {
                count_late = true;
            }
        }
        if count_late {
            let old_late = c.lw(comm.wrapping_add(C_STALL_THRESHOLD));
            let old_silent = c.lw(comm.wrapping_add(C_WAITING_TIMER));
            let world = c.lw(gp_below(c, GP_APP)) as u32;
            let new_late = sx((old_late as u32).wrapping_add(1));
            let new_silent = sx((old_silent as u32).wrapping_add(1));
            wr32(c, comm.wrapping_add(C_STALL_THRESHOLD), new_late as u32);
            wr32(c, comm.wrapping_add(C_WAITING_TIMER), new_silent as u32);
            let game = c.lw(world.wrapping_add(APP_GAME_MODULE)) as u32;
            let race_mgr = c.read_object::<GameModule, _>(game, |g| g.ai);
            let race_state = c.read_object::<Ai, _>(race_mgr, |a| a.state) as u32;
            let shifted = sx(race_state.wrapping_sub(RACE_STATE_COUNTDOWN));
            let countdown_or_race = shifted < (RACE_STATE_RACE - RACE_STATE_COUNTDOWN + 1) as u64;
            let late_i64 = new_late as i64;
            if countdown_or_race {
                if !(late_i64 < STALL_ONSET_TICKS as i64) {
                    let score = FpuF32(rd32(c, comm.wrapping_add(C_STALL_TIMER))) + FpuF32::ONE;
                    wr32(c, comm.wrapping_add(C_STALL_TIMER), score.0);
                }
                let late_reload = c.lw(comm.wrapping_add(C_STALL_THRESHOLD)) as i64;
                if late_reload == STALL_ONSET_TICKS as i64 {
                    let events = sx(rd32(c, comm.wrapping_add(C_STALL_COUNT)).wrapping_add(1));
                    wr32(c, comm.wrapping_add(C_STALL_COUNT), events as u32);
                }
            }
        }
        let silent = c.lw(comm.wrapping_add(C_WAITING_TIMER)) as i64;
        if silent == WAITING_NOTICE_TICKS as i64 {
            wr32(c, comm.wrapping_add(C_WAITING_MESSAGE), 1);
        }
    }
    let race_active = rd32(c, comm.wrapping_add(C_RACE_IN_PROGRESS)) != 0;
    let mut tray = c.lw(gp_off(c, GP_TRAY_OPENED)) != 0;
    if race_active {
        if rd32(c, comm.wrapping_add(C_DESYNC)) != 0 {
            crate::gamecomm_2::call_latch_result_flags(c, comm)?;
            crate::gamecomm_2::call_end_session(c, comm)?;
            return Ok(());
        }
        let peer_paused = rd32(c, comm.wrapping_add(C_PAUSE_MENU + 4)) != 0;
        let mut no_response = c.lw(comm.wrapping_add(C_SYNC_INPUT_DELAY));
        if !peer_paused {
            let next = sx((no_response as u32).wrapping_add(1));
            wr32(c, comm.wrapping_add(C_SYNC_INPUT_DELAY), next as u32);
            no_response = c.lw(comm.wrapping_add(C_SYNC_INPUT_DELAY));
        }
        let timed_out = !((no_response as i64) < STALL_LIMIT_TICKS as i64);
        tray = c.lw(gp_off(c, GP_TRAY_OPENED)) != 0;
        if timed_out {
            wr32(c, comm.wrapping_add(C_LINK_TIMED_OUT), 1);
            crate::gamecomm_2::call_latch_result_flags(c, comm)?;
            crate::gamecomm_2::call_end_session(c, comm)?;
            return Ok(());
        }
    }
    if tray {
        wr32(c, comm.wrapping_add(C_CHEATING), CHEAT_DISC_TRAY_OPENED);
        crate::gamecomm_2::call_end_session(c, comm)?;
    }
    Ok(())
}

// --- cGameComm_UpdateMaxLatency. ---------------------------------------------------------------

/// `void cGameComm_calcLatency(cGameComm* self)` (0x258330): keep the running maximum of the two
/// latency samples, clamped to the application's frame period.
pub fn c_game_comm_update_max_latency(c: &mut Cpu, this: u32) -> R<()> {
    let latency0 = FpuF32(rd32(c, this.wrapping_add(C_NET_LATENCY)));
    let latency1 = FpuF32(rd32(c, this.wrapping_add(C_NET_LATENCY + 4)));
    let app = c.lw(gp_below(c, GP_APP)) as u32;
    let max_latency = latency1.max(latency0);
    wr32(c, this.wrapping_add(C_LATENCY), max_latency.0);
    let frame_time = FpuF32(rd32(c, app.wrapping_add(APP_TIMER_PERIOD)));
    if max_latency.lt(frame_time) {
        wr32(c, this.wrapping_add(C_LATENCY), frame_time.0);
    }
    Ok(())
}

// --- cGameComm_SetTimeoutTimer. ----------------------------------------------------------------

/// `void cGameComm_armLinkTimeout(cGameComm* self, int timeoutFrames, int forceArm)`
/// (0x258870): rearm `mLinkTimeout`, unless a player is paused before the start gate.
pub fn c_game_comm_set_timeout_timer(
    c: &mut Cpu,
    this: u32,
    timeout_frames: u32,
    force_arm: u64,
) -> R<()> {
    let rearm = if force_arm != 0 {
        true
    } else {
        let peer_paused = rd32(c, this.wrapping_add(C_PAUSE_MENU + 4)) != 0;
        if peer_paused {
            rd32(c, this.wrapping_add(C_GAME_START_GATE)) != 0
        } else {
            let local_paused = rd32(c, this.wrapping_add(C_PAUSE_MENU)) != 0;
            if !local_paused {
                true
            } else {
                rd32(c, this.wrapping_add(C_GAME_START_GATE)) != 0
            }
        }
    };
    if rearm {
        wr32(c, this.wrapping_add(C_LINK_TIMEOUT), timeout_frames);
    }
    Ok(())
}

// --- cGameComm_Create. -------------------------------------------------------------------------

/// `cGameComm* cGameComm_construct(int channel, int isServer)` (0x256bf8): allocate the
/// `0x5f0`-byte block, construct it with `channel`/`isServer`, publish it behind `gp - 0x204`
/// and return the block. Both argument lanes and the returned pointer stay whole 64-bit
/// registers as in the old body.
pub fn c_game_comm_create(c: &mut Cpu, channel: u64, is_server: u64) -> R<u64> {
    let name = 0x0048_0000u32.wrapping_add(0x4b8);
    let block = gcall_full4(c, EA_MEM_ALLOC_NAMED, [0x5f0, sx(name), 0x2000_0000, 0])?;
    let this = gcall_full4(c, C_GAME_COMM_CTOR, [block, channel, is_server, 0])?;
    wr32(c, gp_below(c, GP_GAME_COMM), this as u32);
    Ok(this)
}

// --- cGameComm_Destroy. ------------------------------------------------------------------------

/// `void cGameComm_destroy(void)` (0x256c50): destroy the singleton behind `gp - 0x204` when
/// present (destructor flags 3) and clear the pointer.
pub fn c_game_comm_destroy(c: &mut Cpu) -> R<()> {
    let this = rd32(c, gp_below(c, GP_GAME_COMM));
    if this != 0 {
        call_c_game_comm_dtor(c, this, 3)?;
        wr32(c, gp_below(c, GP_GAME_COMM), 0);
    }
    Ok(())
}

// --- cGameComm_ctor. ---------------------------------------------------------------------------

/// `cGameComm::cGameComm(int port, int isServer)` (0x256c78): store the channel and server
/// flag, reset the state through `setState(0)`, size the BE buffer from the network interface
/// on BE interface 7 and initialise every field, the five packet queues, the checksum buffers
/// and the ping socket. Returns `this` (whole 64-bit lane).
pub fn c_game_comm_ctor(c: &mut Cpu, this: u64, channel: u32, is_server: u32) -> R<u64> {
    let base = this as u32;
    wr32(c, base.wrapping_add(C_CHANNEL), channel);
    wr32(c, base.wrapping_add(C_SERVER), is_server);
    call_c_game_comm_set_state(c, base, 0)?;

    let app = c.lw(gp_below(c, GP_APP)) as u32;
    let iface_arg = c.lw(app.wrapping_add(APP_BE)) as u32;
    let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [iface_arg, 7])?;
    let sync_size = gcall(c, BE_NETWORK_INT_GET_SYNC_DATA_SIZE, [iface])?;

    wr32(c, base.wrapping_add(C_BE_BUFFER_SIZE), sync_size);
    wr32(c, base.wrapping_add(C_WAITING_TIMER), 0x1e);
    wr32(c, base.wrapping_add(C_PAUSE_TIMEOUT), 0xffff_ffff);
    wr32(c, base.wrapping_add(C_LOADING), 1);
    wr32(c, base.wrapping_add(C_CONNECTED), 1);
    wr32(c, base.wrapping_add(C_BE_BUFFER), 0);
    wr32(c, base.wrapping_add(C_SYNC_INPUT), 1);
    wr32(c, base.wrapping_add(C_CHEATING), 0);
    wr32(c, base.wrapping_add(C_CHEATING + 4), 0);
    wr32(c, base.wrapping_add(C_SYNC_INPUT_DELAY), 0);
    wr32(c, base.wrapping_add(C_LINK_TIMED_OUT), 0);
    wr32(c, base.wrapping_add(C_OVERLAY_TIMEOUT), 0xffff_ffff);
    wr32(c, base.wrapping_add(C_ALONE), 0);
    wr32(c, base.wrapping_add(C_GAME_START_GATE), 0);
    wr32(c, base.wrapping_add(C_RACE_IN_PROGRESS), 0);
    wr32(c, base.wrapping_add(C_WAITING_MESSAGE), 0);
    wr32(c, base.wrapping_add(C_COMM_ERROR), 0);
    wr32(c, base.wrapping_add(C_COMM_ERROR_WAS_SIGNIFICANT), 0);
    wr32(c, base.wrapping_add(C_LINK_TIMEOUT), 0);
    wr32(c, base.wrapping_add(C_REMOTE_EXIT_GAME), 0);
    wr32(c, base.wrapping_add(C_REMOTE_END_GAME), 0);
    wr32(c, base.wrapping_add(C_AT_FINISH_LINE), 0);
    wr32(c, base.wrapping_add(C_PING_RESULT), 1);
    wr32(c, base.wrapping_add(C_LOCAL_FINISHED_RACE), 0);
    wr32(c, base.wrapping_add(C_REMOTE_FINISHED_RACE), 0);
    wr32(c, base.wrapping_add(C_STALL_TIMER), 0);
    wr32(c, base.wrapping_add(C_STALL_THRESHOLD), 0);
    wr32(c, base.wrapping_add(C_MESSAGE_DISPLAY), 0);
    wr32(c, base.wrapping_add(C_PAUSE_COUNT), 0);
    wr32(c, base.wrapping_add(C_PAUSE_COUNT + 4), 0);
    wr32(c, base.wrapping_add(C_LOCAL_UNPLUG_COUNT), 0);
    wr32(c, base.wrapping_add(C_REMOTE_UNPLUG_COUNT), 0);
    wr32(c, base.wrapping_add(C_ASYNC_READ_DATA), 0);
    wr32(c, base.wrapping_add(C_ASYNC_WRITE_DATA), 0);
    let app = c.lw(gp_below(c, GP_APP)) as u32;
    wr32(c, base.wrapping_add(C_ASYNC_READ_SIZE), 0);
    let timer_period = rd32(c, app.wrapping_add(APP_TIMER_PERIOD));
    wr32(c, base.wrapping_add(C_NET_LATENCY), timer_period);
    let timer_period = rd32(c, app.wrapping_add(APP_TIMER_PERIOD));
    wr32(c, base.wrapping_add(C_NET_LATENCY + 4), timer_period);
    let timer_period = rd32(c, app.wrapping_add(APP_TIMER_PERIOD));
    wr32(c, base.wrapping_add(C_NUM_SAMPLES), 3);
    wr32(c, base.wrapping_add(C_LATENCY), timer_period);
    wr32(c, base.wrapping_add(C_ERROR), 0);
    wr32(c, base.wrapping_add(C_DISPLAY_ERROR), 0);
    wr32(c, base.wrapping_add(C_LOCAL_DISCONNECTED), 0);
    wr32(c, base.wrapping_add(C_REMOTE_DISCONNECTED), 0);
    wr32(c, base.wrapping_add(C_PACKET_CACHE), 0);
    wr32(c, base.wrapping_add(C_PAUSE_MENU), 0);
    wr32(c, base.wrapping_add(C_PAUSE_MENU + 4), 0);
    wr32(c, base.wrapping_add(C_SYNC_WAIT_COMPLETE), 0);
    wr32(c, base.wrapping_add(C_DESYNC), 0);
    wr32(c, base.wrapping_add(C_UNPAUSE_FLAG), 0);
    wr32(c, base.wrapping_add(C_UNPAUSE_TIMER), 0);
    wr32(c, base.wrapping_add(C_STALL_COUNT), 0);
    wr32(c, base.wrapping_add(C_PING_COUNT), 0);
    wr32(c, base.wrapping_add(C_PING_DELAY), 0);
    wr32(c, base.wrapping_add(C_PING_ADDR), 0);
    // mPingID[3..0] cleared descending (the old loop's event check follows the first three).
    for i in (0..4u32).rev() {
        wr32(c, base.wrapping_add(C_PING_ID + 4 * i), 0);
        if i != 0 && event_due(c) {
            deliver_event_here(c, 0x0025_6dc8);
        }
    }

    let app = c.lw(gp_below(c, GP_APP)) as u32;
    let timer_hz = c.lw(app.wrapping_add(APP_TIMER_HZ));
    let timer_tick = c.lw(app.wrapping_add(APP_TIMER_TICK));
    let race_start = div_signed(timer_tick as u32, timer_hz as u32);
    wr32(c, base.wrapping_add(C_LOCAL_END_TIME), 0);
    wr32(c, base.wrapping_add(C_REMOTE_END_TIME), 0);
    wr32(c, base.wrapping_add(C_PING_TIMER), 0);
    wr32(c, base.wrapping_add(C_PING_SOCKET), 0);
    wr32(c, base.wrapping_add(C_PING_RECEIVED), 0);
    wr32(c, base.wrapping_add(C_RACE_START_TIME), race_start);

    // Four read queues and the write queue: head/tail zero, then MEM_fill the 32 pointers.
    for i in 0..C_QUEUE_COUNT {
        let queue = base.wrapping_add(C_READ_QUEUE + i * C_QUEUE_SIZE);
        wr32(c, queue.wrapping_add(C_QUEUE_HEAD), 0);
        wr32(c, queue.wrapping_add(C_QUEUE_TAIL), 0);
        let dst = queue.wrapping_add(C_QUEUE_SLOTS);
        ssx3_game_libc::mem::call_ea_mem_set(c, dst, 0, C_QUEUE_SLOTS_BYTES)?;
        if i != C_QUEUE_COUNT - 1 && event_due(c) {
            deliver_event_here(c, 0x0025_6e30);
        }
    }
    wr32(c, base.wrapping_add(C_WRITE_QUEUE + C_QUEUE_HEAD), 0);
    wr32(c, base.wrapping_add(C_WRITE_QUEUE + C_QUEUE_TAIL), 0);
    gcall(
        c,
        EA_MEMSET,
        [
            base.wrapping_add(C_WRITE_QUEUE + C_QUEUE_SLOTS),
            0,
            C_QUEUE_SLOTS_BYTES,
        ],
    )?;
    wr32(c, base.wrapping_add(C_CHECKSUM_SENT), 0);
    wr32(c, base.wrapping_add(C_CHECKSUM_RECEIVED), 0);
    wr32(c, base.wrapping_add(C_AI_TICK), 0xffff_ffff);
    wr32(c, base.wrapping_add(C_AI_TICK + 4), 0xffff_ffff);
    gcall(
        c,
        EA_MEMSET,
        [
            base.wrapping_add(C_CHECKSUM_BUFFER),
            0,
            C_CHECKSUM_BUFFER_BYTES,
        ],
    )?;
    gcall(
        c,
        EA_MEMSET,
        [
            base.wrapping_add(C_CHECKSUM_BUFFER + C_CHECKSUM_BUFFER_BYTES),
            0,
            C_CHECKSUM_BUFFER_BYTES,
        ],
    )?;
    let ping = crate::lobbyapi_2::call_proto_ping_create(c)?;
    wr32(c, base.wrapping_add(C_PING_SOCKET), ping);
    Ok(this)
}

// --- cGameComm_dtor. ---------------------------------------------------------------------------

/// Slot pointer for `q->mQueue[q->mTail % 32]` using the old body's signed remainder arithmetic
/// (`mTail` sign-extended 64 bits, `S3 = -1`). The queue base is `&mReadQueue[i]`.
fn queue_slot_ptr(c: &mut Cpu, queue: u32, tail: u64) -> u32 {
    let mut v0 = sx((tail as u32).wrapping_add(0x1f));
    if (u64::MAX as i64) < (tail as i64) {
        v0 = tail;
    }
    let v0 = sx(((v0 as u32) as i32 >> 5) as u32);
    let v0 = sx((v0 as u32) << 5);
    let v0 = sx((tail as u32).wrapping_sub(v0 as u32));
    let v0 = sx((v0 as u32) << 2);
    let at = queue.wrapping_add(v0 as u32);
    c.lw(at.wrapping_add(C_QUEUE_SLOTS)) as u32
}

/// `cGameComm::~cGameComm(void*, int flags)` (0x256ee0): free `mBEBuffer`, the cached packet and
/// every queued packet in the four read queues, destroy the ping socket, and (flags bit 0)
/// delete the object.
pub fn c_game_comm_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    let be_buffer = rd32(c, this.wrapping_add(C_BE_BUFFER));
    if be_buffer != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, be_buffer)?;
    }
    let packet_cache = rd32(c, this.wrapping_add(C_PACKET_CACHE));
    if packet_cache != 0 {
        gcall(c, C_GAME_COMM_FREE_PACKET, [this, packet_cache])?;
    }
    for i in 0..C_QUEUE_COUNT {
        let queue = this.wrapping_add(C_READ_QUEUE + i * C_QUEUE_SIZE);
        loop {
            let tail = c.lw(queue.wrapping_add(C_QUEUE_TAIL));
            let head = c.lw(queue.wrapping_add(C_QUEUE_HEAD));
            let has_packet = (tail as i64) < (head as i64);
            let packet = if has_packet {
                queue_slot_ptr(c, queue, tail)
            } else {
                0
            };
            if packet == 0 {
                break;
            }
            let old_tail = c.lw(queue.wrapping_add(C_QUEUE_TAIL));
            let next_tail = sx((old_tail as u32).wrapping_add(1));
            wr32(c, queue.wrapping_add(C_QUEUE_TAIL), next_tail as u32);
            let packet = queue_slot_ptr(c, queue, old_tail);
            gcall(c, C_GAME_COMM_FREE_PACKET, [this, packet])?;
        }
    }
    let ping = rd32(c, this.wrapping_add(C_PING_SOCKET));
    if ping != 0 {
        crate::lobbyapi_2::call_proto_ping_destroy(c, ping)?;
        wr32(c, this.wrapping_add(C_PING_SOCKET), 0);
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- cGameComm_SetState. -----------------------------------------------------------------------

/// `void cGameComm::setState(int mode)` (0x257038): switch `mState` through the jump table,
/// computing the latency / arming the 3600-frame timeout and clearing the tray flag for
/// GameActive, clearing the waiting message and peer pause for GameOver, arming the
/// 1800-frame timeout for the handshake start states, and always storing `mode`.
pub fn c_game_comm_set_state(c: &mut Cpu, this: u32, mode: u32) -> R<()> {
    let idx = mode.wrapping_sub(1);
    if sx(idx) < 15 {
        let entry = rd32(c, STATE_SETTINGS_ARM.wrapping_add(idx.wrapping_mul(4)));
        match entry {
            STATE_LABEL_GAME_ACTIVE => {
                call_c_game_comm_update_max_latency(c, this)?;
                gcall(
                    c,
                    C_GAME_COMM_SET_TIMEOUT_TIMER,
                    [this, LINK_TIMEOUT_GAME_ACTIVE, 0],
                )?;
                ssx3_game_bx::memblockman::call_ssx_clear_tray_opened(c)?;
                wr32(c, this.wrapping_add(C_STATE), mode);
                return Ok(());
            }
            STATE_LABEL_GAME_OVER => {
                wr32(c, this.wrapping_add(C_WAITING_MESSAGE), 0);
                wr32(c, this.wrapping_add(C_PAUSE_MENU + 4), 0);
            }
            STATE_LABEL_ARM => {
                gcall(
                    c,
                    C_GAME_COMM_SET_TIMEOUT_TIMER,
                    [this, LINK_TIMEOUT_HANDSHAKE, 0],
                )?;
            }
            STATE_LABEL_STORE => {}
            _ => {
                // The old body jumps out with the table target still in a0; keep that dispatcher
                // register for the hook.
                c.g[A0][0] = sx(entry);
                c.jump_out(entry, STATE_ENTRY_START, STATE_ENTRY_END);
                return Ok(());
            }
        }
    }
    wr32(c, this.wrapping_add(C_STATE), mode);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_game_comm_check_peer_timeout(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_check_peer_timeout(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_update_max_latency(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_update_max_latency(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_set_timeout_timer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_set_timeout_timer(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_game_comm_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_create(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_game_comm_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_destroy(c);
    done_void(c, ra, r);
}

fn a_c_game_comm_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_ctor(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_c_game_comm_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_comm_set_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_set_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// cGameComm_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00256ee0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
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
        let r = c_game_comm_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_UpdateMaxLatency called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_update_max_latency(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258330;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_update_max_latency)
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
        let r = c_game_comm_update_max_latency(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_CheckPeerTimeout called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_check_peer_timeout(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00257a80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_check_peer_timeout)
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
        let r = c_game_comm_check_peer_timeout(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_SetTimeoutTimer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_set_timeout_timer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258870;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_set_timeout_timer)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_game_comm_set_timeout_timer(c, x0, x1, ssx3_ee_rt::cpu::sx(x2));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_SetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_set_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00257038;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_set_state)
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
        let r = c_game_comm_set_state(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_7a80,
        a_c_game_comm_check_peer_timeout,
        "cGameComm_CheckPeerTimeout",
    ),
    (
        0x0025_8330,
        a_c_game_comm_update_max_latency,
        "cGameComm_UpdateMaxLatency",
    ),
    (
        0x0025_8870,
        a_c_game_comm_set_timeout_timer,
        "cGameComm_SetTimeoutTimer",
    ),
    (0x0025_6bf8, a_c_game_comm_create, "cGameComm_Create"),
    (0x0025_6c50, a_c_game_comm_destroy, "cGameComm_Destroy"),
    (0x0025_6c78, a_c_game_comm_ctor, "cGameComm_ctor"),
    (0x0025_6ee0, a_c_game_comm_dtor, "cGameComm_dtor"),
    (0x0025_7038, a_c_game_comm_set_state, "cGameComm_SetState"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GAME_MODULE_AI_RACE_MANAGER: u32 = 0xc;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `gamecomm`).
    const GATE: u32 = DATA + 0x2780;
    const MAGIC: u32 = 0x5e21_0009;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_ALLOC: u32 = 0x0;
    const CFG_INTERFACE: u32 = 0x4;
    const CFG_SYNC_SIZE: u32 = 0x8;
    const CFG_CTOR_RET: u32 = 0xc;
    const CFG_PING: u32 = 0x10;

    /// The cGameComm object under test and the small objects behind `gp - 0x848`.
    const OBJ: u32 = DATA + 0x20000;
    const APP: u32 = DATA + 0x30000;
    const GAME_MODULE: u32 = DATA + 0x31000;
    const RACE_MANAGER: u32 = DATA + 0x32000;
    const PACKET: u32 = DATA + 0x33000;
    const FORGED_ENTRY: u32 = 0x0040_1234;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn clear_words(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + 4 * i, 0);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $ans:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                let v = ($ans)(c);
                answer(c, v);
            }
        };
    }

    fn cfg_word(idx: u32) -> impl Fn(&mut Cpu) -> u32 {
        move |c: &mut Cpu| c.bus.read32(CFG + 4 * idx)
    }

    gated_fake!(
        fake_set_state,
        s06,
        OVERRIDE_00257038,
        f_00257038__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_update_max_latency,
        s06,
        OVERRIDE_00258330,
        f_00258330__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_set_timeout_timer,
        s06,
        OVERRIDE_00258870,
        f_00258870__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_ctor,
        s06,
        OVERRIDE_00256C78,
        f_00256c78__generated,
        cfg_word(3)
    );
    gated_fake!(
        fake_dtor,
        s06,
        OVERRIDE_00256EE0,
        f_00256ee0__generated,
        cfg_word(4)
    );
    gated_fake!(
        fake_latch_result_flags,
        s06,
        OVERRIDE_00257678,
        f_00257678__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_end_session,
        s06,
        OVERRIDE_002578F8,
        f_002578f8__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_free_packet,
        s06,
        OVERRIDE_002581B8,
        f_002581b8__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_get_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        cfg_word(1)
    );
    gated_fake!(
        fake_get_sync_data_size,
        s01,
        OVERRIDE_0014E2C0,
        f_0014e2c0__generated,
        cfg_word(2)
    );
    gated_fake!(
        fake_alloc,
        s10,
        OVERRIDE_00317D70,
        f_00317d70__generated,
        cfg_word(0)
    );
    gated_fake!(
        fake_builtin_delete,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_mem_free,
        s10,
        OVERRIDE_00317E98,
        f_00317e98__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_clear_tray,
        s10,
        OVERRIDE_0031AD18,
        f_0031ad18__generated,
        |_c: &mut Cpu| 0
    );
    gated_fake!(
        fake_ping_create,
        s14,
        OVERRIDE_003E7340,
        f_003e7340__generated,
        cfg_word(4)
    );
    gated_fake!(
        fake_ping_destroy,
        s14,
        OVERRIDE_003E73E0,
        f_003e73e0__generated,
        |_c: &mut Cpu| 0
    );

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_memset));
        }
        let dst = c.g[A0][0] as u32;
        let val = (c.g[A1][0] as u32) as u8;
        let n = (c.g[A2][0] as u32).min(0x1000);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        answer(c, dst);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0025_7038, fake_set_state, prev_cell(fake_set_state));
        hook(
            0x0025_8330,
            fake_update_max_latency,
            prev_cell(fake_update_max_latency),
        );
        hook(
            0x0025_8870,
            fake_set_timeout_timer,
            prev_cell(fake_set_timeout_timer),
        );
        hook(0x0025_6c78, fake_ctor, prev_cell(fake_ctor));
        hook(0x0025_6ee0, fake_dtor, prev_cell(fake_dtor));
        hook(
            0x0025_7678,
            fake_latch_result_flags,
            prev_cell(fake_latch_result_flags),
        );
        hook(0x0025_78f8, fake_end_session, prev_cell(fake_end_session));
        hook(0x0025_81b8, fake_free_packet, prev_cell(fake_free_packet));
        hook(
            0x0014_dd58,
            fake_get_interface,
            prev_cell(fake_get_interface),
        );
        hook(
            0x0014_e2c0,
            fake_get_sync_data_size,
            prev_cell(fake_get_sync_data_size),
        );
        hook(0x0031_7d70, fake_alloc, prev_cell(fake_alloc));
        hook(
            0x0031_7e50,
            fake_builtin_delete,
            prev_cell(fake_builtin_delete),
        );
        hook(0x0031_7e98, fake_mem_free, prev_cell(fake_mem_free));
        hook(0x0031_ad18, fake_clear_tray, prev_cell(fake_clear_tray));
        hook(0x003e_6448, fake_memset, prev_cell(fake_memset));
        hook(0x003e_7340, fake_ping_create, prev_cell(fake_ping_create));
        hook(0x003e_73e0, fake_ping_destroy, prev_cell(fake_ping_destroy));
        c.bus.write32(GATE, MAGIC);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! result_pair {
        ($new:ident, $newf:path $(,)?) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! plain_pair {
        ($new:ident, $newf:path $(,)?) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
            }
        };
    }

    // --- cGameComm_CheckPeerTimeout. -----------------------------------------------------------
    // Branches reached: abort/cheating already set (early exit); local pause with tray closed and
    // opened; start gate off (skip stall block); start gate on with peer paused, resume grace > 0,
    // resume grace 0 and negative (late path); late path with stall/race state in countdown/race
    // and outside; stall onset below/at/above 10 and wrapped; stall count increment at exactly 10;
    // waiting notice at 60; race active false; race active desynced (end session); race active not
    // desynced with peer paused/unpaused and no-response below/at/limit and wrapped; timed-out end
    // session; tray opened end session. Counters and flags cross all combinations.

    plain_pair!(new_check_peer_timeout, a_c_game_comm_check_peer_timeout,);

    fn peer_fixture(c: &mut Cpu, seed: u32) {
        let mut r = start(c, seed, 0x0025_7a80);
        fill(c, &mut r, OBJ, 0x100 / 4);
        put32(c, GAME_GP - GP_APP, APP);
        put32(c, APP + APP_GAME_MODULE, GAME_MODULE);
        put32(c, GAME_MODULE + GAME_MODULE_AI_RACE_MANAGER, RACE_MANAGER);
        put32(c, RACE_MANAGER, RACE_STATE_COUNTDOWN + seed % 3);
        let abort = (seed % 31 == 30) as u32;
        put32(c, OBJ + C_CHEATING, abort);
        for (bit, field) in [
            C_PAUSE_MENU,
            C_PAUSE_MENU + 4,
            C_GAME_START_GATE,
            C_RACE_IN_PROGRESS,
            C_DESYNC,
        ]
        .into_iter()
        .enumerate()
        {
            put32(c, OBJ + field, (seed >> bit) & 1);
        }
        put32(c, GAME_GP + GP_TRAY_OPENED, (seed % 11 == 0) as u32);
        put32(
            c,
            OBJ + C_UNPAUSE_TIMER,
            if seed % 7 == 0 {
                1
            } else if seed % 7 == 1 {
                0
            } else {
                0xffff_ffff
            },
        );
        let case = ((seed / 32) % 4) as usize;
        put32(
            c,
            OBJ + C_STALL_THRESHOLD,
            [0, STALL_ONSET_TICKS - 1, STALL_ONSET_TICKS, u32::MAX][case],
        );
        put32(
            c,
            OBJ + C_WAITING_TIMER,
            [0, WAITING_NOTICE_TICKS - 1, WAITING_NOTICE_TICKS, u32::MAX][case],
        );
        put32(
            c,
            OBJ + C_SYNC_INPUT_DELAY,
            [0, STALL_LIMIT_TICKS - 1, STALL_LIMIT_TICKS, u32::MAX][case],
        );
        put32(c, OBJ + C_STALL_TIMER, 7.0f32.to_bits());
        put32(c, OBJ + C_STALL_COUNT, 2);
        c.g[A0][0] = sx(OBJ);
    }

    #[test]
    fn c_game_comm_check_peer_timeout_boundary() {
        fakes::boundary(new_check_peer_timeout, 256, &|c, seed| {
            peer_fixture(c, seed)
        });
    }

    // --- cGameComm_UpdateMaxLatency. -----------------------------------------------------------
    // Branches reached: max of the two samples below the frame period (writes the period) and not
    // below (keeps the max); random edge FPU bit patterns; the destination aliasing the frame
    // period (store changes the next load).

    fn max_latency_fixture(c: &mut Cpu, seed: u32) {
        let mut r = start(c, seed, 0x0025_8330);
        c.g[A0][0] = sx(OBJ);
        let world = if seed % 5 == 4 {
            OBJ + C_LATENCY - APP_TIMER_PERIOD
        } else {
            APP
        };
        put32(c, GAME_GP - GP_APP, world);
        let (a, b, limit) = match seed % 5 {
            0 => (1.0f32.to_bits(), 2.0f32.to_bits(), 3.0f32.to_bits()),
            1 => (5.0f32.to_bits(), 4.0f32.to_bits(), 1.0f32.to_bits()),
            _ => (r.edge_f32(), r.edge_f32(), r.edge_f32()),
        };
        put32(c, OBJ + C_NET_LATENCY, a);
        put32(c, OBJ + C_NET_LATENCY + 4, b);
        put32(
            c,
            world + APP_TIMER_PERIOD,
            if seed % 5 == 4 { 0x4120_0000 } else { limit },
        );
        put32(c, OBJ + C_LATENCY, r.next_u32());
    }

    #[test]
    fn c_game_comm_update_max_latency_boundary() {
        fakes::boundary_mapped(
            a_c_game_comm_update_max_latency,
            128,
            &|c, seed| max_latency_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_SetTimeoutTimer. ------------------------------------------------------------
    // Branches reached: forceArm nonzero (whole 64-bit, including high-word only), both pause
    // flags clear, either paused with the start gate 0 or nonzero; every argument value.

    const TIMEOUT_ARGUMENTS: [u32; 8] =
        [0, 1, 1800, 3600, 3660, u32::MAX, 0x8000_0000, 0x7fff_ffff];

    fn timeout_fixture(c: &mut Cpu, seed: u32) {
        let _r = start(c, seed, 0x0025_8870);
        let flags = (seed / 4) % 8;
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = ((seed as u64) << 32)
            | TIMEOUT_ARGUMENTS[seed as usize % TIMEOUT_ARGUMENTS.len()] as u64;
        c.g[A2][0] = if seed % 4 == 0 {
            0x1_0000_0000
        } else if seed % 4 == 1 {
            1
        } else {
            0
        };
        put32(c, OBJ + C_PAUSE_MENU, flags & 1);
        put32(c, OBJ + C_PAUSE_MENU + 4, (flags >> 1) & 1);
        put32(c, OBJ + C_GAME_START_GATE, (flags >> 2) & 1);
        put32(c, OBJ + C_LINK_TIMEOUT, 777);
    }

    #[test]
    fn c_game_comm_set_timeout_timer_boundary() {
        fakes::boundary_mapped(
            a_c_game_comm_set_timeout_timer,
            256,
            &|c, seed| timeout_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_Create. ---------------------------------------------------------------------
    // Branches: straight-line; allocation answers null/pointer/high-bit, channel and server
    // lanes carry nonzero upper words, and the constructor's answer is stored behind gp and
    // returned whole.

    result_pair!(new_create, a_c_game_comm_create,);

    fn create_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_6bf8);
        put32(
            c,
            CFG + CFG_ALLOC,
            [0, OBJ, PACKET, 0x8000_0000][seed as usize % 4],
        );
        put32(
            c,
            CFG + CFG_CTOR_RET,
            [OBJ, PACKET, 0, 0xffff_fff0][seed as usize / 4 % 4],
        );
        put32(c, GAME_GP - GP_GAME_COMM, 0xdead_beef);
        let high = if seed % 3 == 0 {
            0x1234_5678_0000_0000
        } else {
            0
        };
        c.g[A0][0] = high | ((seed as u64 % 5) + 1);
        c.g[A1][0] = if seed % 2 == 0 {
            0xabcd_ef00_0000_0000 | (seed as u64)
        } else {
            (seed as u64) << 32
        };
    }

    #[test]
    fn c_game_comm_create_boundary() {
        fakes::boundary(new_create, 64, &|c, seed| create_fixture(c, seed));
    }

    // --- cGameComm_Destroy. --------------------------------------------------------------------
    // Branches: singleton absent (no call), singleton present (destructor with flags 3, pointer
    // cleared); the destructor answer stays in v0.

    result_pair!(new_destroy, a_c_game_comm_destroy,);

    fn destroy_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_6c50);
        put32(
            c,
            CFG + 4 * 4,
            [0, 0x1234, 0xffff_fff0, 0x8000_0000][seed as usize % 4],
        );
        put32(
            c,
            GAME_GP - GP_GAME_COMM,
            if seed % 2 == 0 { 0 } else { OBJ },
        );
        if seed % 2 == 1 {
            fill(c, &mut Rng(0x256c_5000 ^ seed as u64), OBJ, 0x40 / 4);
        }
    }

    #[test]
    fn c_game_comm_destroy_boundary() {
        fakes::boundary(new_destroy, 64, &|c, seed| destroy_fixture(c, seed));
    }

    // --- cGameComm_ctor. -----------------------------------------------------------------------
    // Branches: straight-line plus the three fixed memset loops and the four-entry ping-id clear;
    // world pointer fields and the TimerTick/TimerHz division (positive/negative, zero divisor,
    // INT_MIN/-1) vary; the BE interface, sync size and ping handle answers vary; upper words of
    // the object pointer and arguments test the whole-register return and the stores' low words;
    // the app pointer's TimerPeriod is read around the latency stores (and an alias case).

    result_pair!(new_ctor, a_c_game_comm_ctor,);

    fn ctor_fixture(c: &mut Cpu, seed: u32) {
        let mut r = start(c, seed, 0x0025_6c78);
        fill(c, &mut r, OBJ, 0x600 / 4);
        let world = if seed % 17 == 16 {
            OBJ + C_LATENCY - APP_TIMER_PERIOD
        } else {
            APP
        };
        put32(c, GAME_GP - GP_APP, world);
        put32(c, APP + APP_TIMER_PERIOD, r.edge_f32());
        put32(c, APP + APP_BE, 0x1000 + seed);
        let mut tick = r.next_u32();
        let mut hz = r.next_u32();
        let div_case = seed % 8;
        match div_case {
            0 => {
                tick = 100;
                hz = 7;
            }
            1 => {
                tick = (-100i32) as u32;
                hz = 7;
            }
            2 => {
                tick = 100;
                hz = (-7i32) as u32;
            }
            3 => {
                tick = (-100i32) as u32;
                hz = (-7i32) as u32;
            }
            4 => {
                tick = 100;
                hz = 0;
            }
            5 => {
                tick = 0x8000_0000;
                hz = 0xffff_ffff;
            }
            6 => {
                tick = 0x8000_0000;
                hz = 0;
            }
            _ => {}
        }
        put32(c, APP + APP_TIMER_TICK, tick);
        put32(c, APP + APP_TIMER_HZ, hz);
        put32(c, APP + APP_TIMER_PERIOD, r.edge_f32());
        put32(
            c,
            CFG + CFG_INTERFACE,
            [0, 0x2200, 0xffff_fff0, 0x8000_0000][seed as usize % 4],
        );
        put32(
            c,
            CFG + CFG_SYNC_SIZE,
            [0xc44, 0, 0xffff_ffff, 0x1234][seed as usize / 4 % 4],
        );
        put32(
            c,
            CFG + CFG_PING,
            [0, PACKET, 0x8000_0000, 0x1234][seed as usize / 8 % 4],
        );
        let high = if seed % 3 == 0 {
            0x0000_0001_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = high | OBJ as u64;
        c.g[A1][0] = ((seed as u64) << 32) | (seed as u64 & 0xff);
        c.g[A2][0] = ((!seed) as u64) << 32 | ((seed as u64 + 5) & 0xff);
    }

    #[test]
    fn c_game_comm_ctor_boundary() {
        fakes::boundary(new_ctor, 96, &|c, seed| ctor_fixture(c, seed));
    }

    // --- cGameComm_dtor. -----------------------------------------------------------------------
    // Branches: mBEBuffer null/non-null; cached packet null/non-null; four read queues covering
    // empty (tail == head), signed tail > head, non-empty with tail< head and a null slot,
    // one/two packets with head/tail crossing the 32-slot wrap, and a negative tail whose slot
    // address aliases mTail (the store changes the packet pointer read back); ping socket
    // null/non-null; delete flag bit clear/set (with upper words).

    plain_pair!(new_dtor, a_c_game_comm_dtor,);

    fn dtor_fixture(c: &mut Cpu, seed: u32) {
        let mut r = start(c, seed, 0x0025_6ee0);
        fill(c, &mut r, OBJ, 0x600 / 4);
        // Wipe the destructor's fields so the planted pointers are deterministic.
        put32(c, OBJ + C_BE_BUFFER, if seed % 2 == 0 { 0 } else { PACKET });
        put32(
            c,
            OBJ + C_PACKET_CACHE,
            if seed % 3 == 0 { 0 } else { PACKET + 0x10 },
        );
        put32(
            c,
            OBJ + C_PING_SOCKET,
            if seed % 5 == 0 { 0 } else { PACKET + 0x20 },
        );
        let q0 = OBJ + C_READ_QUEUE;
        let q1 = q0 + C_QUEUE_SIZE;
        let q2 = q1 + C_QUEUE_SIZE;
        let q3 = q2 + C_QUEUE_SIZE;
        for q in [q0, q1, q2, q3] {
            clear_words(c, q, C_QUEUE_SIZE / 4);
        }
        // Window 0: empty (tail == head).
        put32(c, q0 + C_QUEUE_HEAD, 0);
        put32(c, q0 + C_QUEUE_TAIL, 0);
        // Window 1: tail > head (signed) -> empty without reading slots.
        put32(c, q1 + C_QUEUE_HEAD, 2);
        put32(c, q1 + C_QUEUE_TAIL, 5);
        // Window 2: two packets at slots 0 and 1, then tail == head.
        put32(c, q2 + C_QUEUE_HEAD, 2);
        put32(c, q2 + C_QUEUE_TAIL, 0);
        put32(c, q2 + C_QUEUE_SLOTS, PACKET + 0x30 + (seed & 0x3c));
        put32(c, q2 + C_QUEUE_SLOTS + 4, PACKET + 0x70 + (seed & 0x3c));
        // Window 3: wrapped index (tail 31, head 33) with slots 31 and 0.
        put32(c, q3 + C_QUEUE_HEAD, 33);
        put32(c, q3 + C_QUEUE_TAIL, 31);
        put32(
            c,
            q3 + C_QUEUE_SLOTS + 4 * 31,
            PACKET + 0xb0 + (seed & 0x3c),
        );
        put32(c, q3 + C_QUEUE_SLOTS, PACKET + 0xf0 + (seed & 0x3c));
        // A window-4-like negative tail case is placed on window 0 for odd seeds: tail = -1,
        // head = 1; the tail+31 arithmetic reads slot 7 (index (-1) & 31? the old body computes
        // base-4+8 = tail), and the increment changes what the re-read sees.
        if seed % 2 == 1 {
            put32(c, q0 + C_QUEUE_HEAD, 1);
            put32(c, q0 + C_QUEUE_TAIL, 0xffff_ffff);
        }
        let flags = if seed % 4 == 0 {
            0x1_0000_0000
        } else if seed % 4 == 1 {
            1
        } else if seed % 4 == 2 {
            2
        } else {
            0x1_0000_0001
        };
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = flags;
    }

    #[test]
    fn c_game_comm_dtor_boundary() {
        fakes::boundary(new_dtor, 128, &|c, seed| dtor_fixture(c, seed));
    }

    // --- cGameComm_SetState. -------------------------------------------------------------------
    // Branches: all 16 tGameComm states plus out-of-range/negative (unsigned 64-bit check),
    // every jump-table label (GameActive: calcLatency + arm 3600 + clear tray, GameOver: clear
    // waiting message and peer pause, handshake starts: arm 1800, wait states: store only), and
    // a forged table entry leaving through jump_out with the dispatcher's a0 register.

    fn set_state_fixture(c: &mut Cpu, seed: u32) {
        let mut r = start(c, seed, 0x0025_7038);
        elf_image(c);
        fill(c, &mut r, OBJ, 0x100 / 4);
        let state = seed % 18;
        if seed % 36 == 1 {
            put32(c, STATE_SETTINGS_ARM + 4 * (state - 1), FORGED_ENTRY);
        }
        let mode = (seed % 18) as u64;
        // Seeds with the forged entry also keep the incoming lanes canonical so the jump_out
        // call record is the same (the old body's only argument setup is A0 = table target).
        let high = if seed % 36 == 1 {
            0
        } else {
            (seed as u64 / 18) << 32
        };
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = high | mode;
        c.g[A2][0] = if seed % 36 == 1 {
            0
        } else {
            r.next_u32() as u64
        };
        c.g[A3][0] = if seed % 36 == 1 {
            0
        } else {
            r.next_u32() as u64
        };
    }

    #[test]
    fn c_game_comm_set_state_boundary() {
        fakes::boundary(new_set_state, 180, &|c, seed| set_state_fixture(c, seed));
    }

    plain_pair!(new_set_state, a_c_game_comm_set_state,);
}
