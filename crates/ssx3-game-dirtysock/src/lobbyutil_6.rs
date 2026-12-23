//! `lobbyutil_6` (dirtysock): the network timer/sleep/idle callbacks, the clock, the two lobby
//! allocators and the case-insensitive lobby string compare, native (cluster n21, list
//! `list-n21-dirtysock-lobbyutil-6`).
//!
//! Installed here (`TYPED`):
//! - `NetTick_Wrapper` (0x003f4198) and `NetTick_Wrapper2` (0x003f4330): forward to `NetTick`.
//! - `NetConnSleep` (0x003f41b8): busy-wait on the network clock, resumable at the loop head
//!   `0x003f41e0`, keeping the deadline in the old callee-saved `s0` register and the old
//!   `0x20`-byte frame.
//! - `NetConnIdle` (0x003f42a0): throttle on the network clock, process RPC replies and run the
//!   16-entry idle callback table at `0x0051f030`.
//! - `NetConn_ReturnTrue` (0x003f43d0): variadic leaf returning 1 (its argument spills were
//!   private frame writes and are not reproduced).
//! - `NetTick` (0x003f4de8): read the DirtyRpc count/epoch consistently and return the
//!   millisecond clock (`(epoch + (Count - count)) / 0x48000`, sign-extended low word). Native
//!   code charges no cycles; the old prologue/loop charged 15 cycles before its `mfc0 Count`, so
//!   the latched Count is `cycles + 15` (plus 11/15 per retry iteration, matching the old loop
//!   charges).
//! - `Lobby_MemAlloc` (0x002591e8) / `Lobby_MemFree` (0x00259210): the lobby heap wrappers.
//! - `Lobby_HashStrCmpNoCase` (0x003eeab8): case-insensitive compare through the fold table at
//!   `0x00496a58`.
//!
//! Held out of `TYPED` under Rule 4 (typed bodies and boundary tests kept in `held` for the
//! record; the old register-level bodies stay installed in `ssx3-game`):
//! - `NetConnConnect` (0x003f3c50): its `0x50` frame holds the DirtyRpc request record at
//!   `sp+0x10`, written by legacy `DirtyRpc_InitRequest` (0x003f4c98) and passed to legacy
//!   `DirtyRpc_Call` (0x003f4c68), and the reply word at `sp+0x20`, written by `DirtyRpc_Call` and
//!   read back by typed code as the return value.
//! - `NetConnStatus` (0x003f3cc0): its `0x80` frame holds the request record at `sp+0x10`
//!   written by `DirtyRpc_InitRequest` and passed to `DirtyRpc_Call`, and the reply/status words at
//!   `sp+0x20`/`sp+0x24` written by `DirtyRpc_Call` and read back (boolean / reply / broadband
//!   bit shift) by typed code.
//! - `NetConnMAC` (0x003f3f78): its `0x50` frame holds the 16-byte status reply buffer at `sp+0`
//!   passed as `a1` to legacy `NetConnStatus` (0x003f3cc0); typed code then reads those six bytes
//!   back to format the cached `$...` adapter address at `0x004512e8`.
//! - `NetConnDisconnect` (0x003f40b8) and `NetConnShutdown` (0x003f4118): their `0x30` frames hold
//!   the request record at `sp+0x10` written by `DirtyRpc_InitRequest` and passed on to
//!   `DirtyRpc_Call`.
//! - `ds_timetosecs` (0x003eb090): its `0x80` frame holds the `struct tm` out-record at `sp+0`
//!   written by legacy `ds_secstotime` (0x003eaeb8) and read back by typed code at
//!   `sp+0x14`, `+0x10`, `+0xc`, `+8`, `+4`, `+0`.
//!
//! Floats: none (the variadic leaf only spills and discards its FP argument registers). Not
//! reproduced on purpose: cycle charges, stack frames and register saves (apart from the
//! resumable sleep frame and the old frame sizes kept for the held bodies), stale argument
//! registers for callees that do not read them, and `NetConn_ReturnTrue`'s dead variadic spills.
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::waits::advance_to_event;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DIRTY_RPC_PROCESS_REPLIES: u32 = 0x003f_4a78;
const NET_TICK: u32 = 0x003f_4de8;
const UDIVDI3: u32 = 0x0041_1538;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The DirtyRpc state block (`0x0051f0c0`) and the network timer fields.
const DIRTY_RPC_STATE: u32 = 0x0051_f0c0;
const NET_TICK_COUNT: u32 = 0x4df8;
const NET_TICK_EPOCH: u32 = 0x4e00;
/// Cycles the old `NetTick` body charged before its `mfc0 Count` (4 prologue + 11 loop top).
const NET_TICK_COUNT_SKEW: u64 = 15;
/// The old loop's back-edge head (`NetTick` retries there) and the retry charge.
const NET_TICK_RETRY_HEAD: u32 = 0x003f_4df8;
const NET_TICK_COUNT_RETRY_SKEW: u64 = 11;
const NET_TICK_EPOCH_RETRY_SKEW: u64 = 15;
/// Milliseconds in one EE Count tick divider: `0x48000` cycles per millisecond.
const NET_TICK_MILLISECOND_CYCLES: u64 = 0x48000;

/// gp-relative connection state: open flag, connection handle, next idle deadline.
const NET_CONN_OPEN_GP: u32 = 0x1ab0;
#[cfg(test)]
const NET_CONN_HANDLE_GP: u32 = 0x1ab4;
const NET_CONN_NEXT_IDLE_GP: u32 = 0x1abc;

/// The 16-entry idle callback table (`0x00520000 - 0xfd0`), 8 bytes per entry.
const NET_CONN_IDLE_CALLBACKS: u32 = 0x0051_f030;
const NET_CONN_IDLE_CALLBACK_COUNT: u32 = 16;
const NET_CONN_IDLE_HEAD: u32 = 0x003f_42f0;

/// `NetConnSleep`'s dispatcher entry/head/extent and old frame layout.
const NET_CONN_SLEEP_ENTRY: u32 = 0x003f_41b8;
const NET_CONN_SLEEP_HEAD: u32 = 0x003f_41e0;
const NET_CONN_SLEEP_END: u32 = 0x003f_420c;
const NET_CONN_SLEEP_FRAME: u32 = 0x20;
const NET_CONN_SLEEP_SAVED_RA: u32 = 0x0;
const NET_CONN_SLEEP_SAVED_S0: u32 = 0x10;
const NET_CONN_DELAY_MS: u64 = 5;

/// The lobby heap allocator tag and flags passed to `operator new`.
const LOBBY_ALLOC_TAG: u32 = 0x004a_2f28;
const LOBBY_ALLOC_HEAP: u64 = 0x2000_0000;

/// The lobby string fold table (byte -> folded byte; 1 means skip, 0 terminates).
const HASH_STR_FOLD_TABLE: u32 = 0x0049_6a58;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call a guest function with whole 64-bit register arguments `a0`..`a3`, `t0`..`t3` (unlisted
/// lanes zero), returning the whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `size` bytes below `sp`, restoring `sp` on success only (the
/// old prologue/epilogue pair leaves the frame lowered when a callee unwinds).
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn open_frame(c: &mut Cpu, size: u32) -> u32 {
    let frame = (c.g[SP][0] as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    frame
}

// --- NetTick wrappers. -------------------------------------------------------------------------

/// `void NetTick_Wrapper(void)` (0x3f4198): forward the timer callback to `NetTick` and return
/// its whole `v0`.
pub fn net_tick_wrapper(c: &mut Cpu) -> R<u64> {
    with_frame(c, 0x10, |c, _frame| call_full(c, NET_TICK, [0; 8]))
}

/// `void NetTick_Wrapper2(void)` (0x3f4330): the second timer callback, same forward.
pub fn net_tick_wrapper2(c: &mut Cpu) -> R<u64> {
    with_frame(c, 0x10, |c, _frame| call_full(c, NET_TICK, [0; 8]))
}

// --- NetConnSleep. -----------------------------------------------------------------------------

/// `void NetConnSleep(int ms)` (0x3f41b8): busy-wait until the network millisecond clock reaches
/// the deadline (`ms`, or 5 when zero/empty). The deadline is updated to
/// `deadline + NetTick()` and kept in the old callee-saved `s0` across event unwinds at the loop
/// head `0x3f41e0`; the old frame (`0x20`) saves the caller's `s0` at `+0x10` and `ra` at `+0`.
pub fn net_conn_sleep_entry(c: &mut Cpu, delay: u64) -> R<()> {
    let frame = open_frame(c, NET_CONN_SLEEP_FRAME);
    let ra = c.g[RA][0];
    c.sd(frame.wrapping_add(NET_CONN_SLEEP_SAVED_RA), ra);
    c.sq(S0, frame.wrapping_add(NET_CONN_SLEEP_SAVED_S0));
    let deadline = if delay != 0 { delay } else { NET_CONN_DELAY_MS };
    if (deadline as i64) <= 0 {
        return finish_sleep(c, frame);
    }
    c.g[S0][0] = deadline;
    let tick = call_full(c, NET_TICK, [0; 8])?;
    let sum = sx((tick as u32).wrapping_add(c.g[S0][0] as u32));
    c.g[S0][0] = sum;
    net_conn_sleep_wait(c, false)?;
    finish_sleep(c, frame)
}

fn net_conn_sleep_resume(c: &mut Cpu, frame: u32) -> R<()> {
    net_conn_sleep_wait(c, true)?;
    finish_sleep(c, frame)
}

fn net_conn_sleep_wait(c: &mut Cpu, mut resumed: bool) -> R<()> {
    loop {
        if resumed {
            let _ = call_full(c, NET_TICK, [0; 8])?;
        }
        let tick = call_full(c, NET_TICK, [0; 8])?;
        let deadline = c.g[S0][0];
        let less = tick < deadline;
        c.g[V0][0] = less as u64;
        if !less {
            return Ok(());
        }
        if back_edge_unwinds(c, NET_CONN_SLEEP_HEAD) {
            return Err(Unwound);
        }
        // The old loop's charges moved the clock it polls.
        advance_to_event(c);
        resumed = true;
    }
}

fn finish_sleep(c: &mut Cpu, frame: u32) -> R<()> {
    c.lq(S0, frame.wrapping_add(NET_CONN_SLEEP_SAVED_S0));
    let ra = c.ld(frame.wrapping_add(NET_CONN_SLEEP_SAVED_RA));
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(NET_CONN_SLEEP_FRAME));
    c.pc = ra as u32;
    Ok(())
}

// --- NetConnIdle. ------------------------------------------------------------------------------

/// `void NetConnIdle(void)` (0x3f42a0): when open and the idle deadline has passed (unsigned
/// 64-bit `NetTick() < next_idle` check), update the deadline to `NetTick() + 5`; process the
/// RPC replies; then walk the 16 idle callbacks, calling each non-null entry with its argument
/// and the current `NetTick()` result.
pub fn net_conn_idle(c: &mut Cpu) -> R<()> {
    with_frame(c, 0x30, |c, _frame| {
        let gp = c.g[GP][0] as u32;
        if c.lw(gp.wrapping_add(NET_CONN_OPEN_GP)) != 0 {
            let tick = call_full(c, NET_TICK, [0; 8])?;
            let next = c.lw(gp.wrapping_add(NET_CONN_NEXT_IDLE_GP));
            let throttle = tick < next;
            c.g[V0][0] = throttle as u64;
            if throttle {
                return Ok(());
            }
            let tick2 = call_full(c, NET_TICK, [0; 8])?;
            let stored = sx((tick2 as u32).wrapping_add(5));
            c.g[V0][0] = stored;
            c.sw(gp.wrapping_add(NET_CONN_NEXT_IDLE_GP), stored);
        }
        let _ = call_full(c, DIRTY_RPC_PROCESS_REPLIES, [0; 8])?;
        let mut s0: u32 = NET_CONN_IDLE_CALLBACKS;
        let mut s1: u64 = (NET_CONN_IDLE_CALLBACK_COUNT - 1) as u64;
        loop {
            let ptr = c.lw(s0);
            c.g[V0][0] = ptr;
            let active = ptr != 0;
            s1 = sx((s1 as u32).wrapping_sub(1));
            if active {
                let tick = call_full(c, NET_TICK, [0; 8])?;
                let target = c.lw(s0) as u32;
                let argument = c.lw(s0.wrapping_add(4));
                let _ = call_full(c, target, [argument, tick, 0, 0, 0, 0, 0, 0])?;
            }
            let more = (s1 as i64) >= 0;
            s0 = sx(s0.wrapping_add(8)) as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, NET_CONN_IDLE_HEAD);
            }
        }
        Ok(())
    })
}

// --- NetConn_ReturnTrue. -----------------------------------------------------------------------

/// `int NetConn_ReturnTrue(...)` (0x3f43d0): always returns 1.
pub fn net_conn_return_true() -> u64 {
    1
}

// --- NetTick. ----------------------------------------------------------------------------------

/// `int NetTick(void)` (0x3f4de8): read the DirtyRpc count and 64-bit epoch consistently, then
/// return `(epoch + (Count - count)) / 0x48000` with the low word sign-extended. The Count is
/// read after the old body's 15-cycle prologue/loop charge (`cycles + 15`; retry rounds add the
/// old 11/15-cycle loop charges).
pub fn net_tick(c: &mut Cpu) -> R<u64> {
    with_frame(c, 0x30, |c, _frame| {
        let mut skew = NET_TICK_COUNT_SKEW;
        loop {
            let count_sample = c.lw(DIRTY_RPC_STATE.wrapping_add(NET_TICK_COUNT));
            let epoch_sample = c.ld(DIRTY_RPC_STATE.wrapping_add(NET_TICK_EPOCH));
            let sample = c.now().wrapping_add(skew) as u32;
            let reload_count = c.lw(DIRTY_RPC_STATE.wrapping_add(NET_TICK_COUNT));
            if count_sample != reload_count {
                if event_due(c) {
                    deliver_event_here(c, NET_TICK_RETRY_HEAD);
                }
                skew = skew.wrapping_add(NET_TICK_COUNT_RETRY_SKEW);
                continue;
            }
            let reload_epoch = c.ld(DIRTY_RPC_STATE.wrapping_add(NET_TICK_EPOCH));
            if epoch_sample != reload_epoch {
                if event_due(c) {
                    deliver_event_here(c, NET_TICK_RETRY_HEAD);
                }
                skew = skew.wrapping_add(NET_TICK_EPOCH_RETRY_SKEW);
                continue;
            }
            let diff = sample.wrapping_sub(count_sample as u32);
            let elapsed = epoch_sample.wrapping_add(u64::from(diff));
            let divided = call_full(
                c,
                UDIVDI3,
                [elapsed, NET_TICK_MILLISECOND_CYCLES, 0, 0, 0, 0, 0, 0],
            )?;
            return Ok(sx(divided as u32));
        }
    })
}

// --- Lobby_MemAlloc / Lobby_MemFree. -----------------------------------------------------------

/// `void* Lobby_MemAlloc(unsigned int size)` (0x2591e8): allocate `size` bytes from the lobby
/// heap (`operator new` with tag `0x004a2f28`, heap `0x20000000`, flags 0); returns the callee's
/// whole `v0`.
pub fn lobby_mem_alloc(c: &mut Cpu, size: u64) -> R<u64> {
    with_frame(c, 0x10, |c, _frame| {
        call_full(
            c,
            OPERATOR_NEW_NAMED,
            [
                size,
                LOBBY_ALLOC_TAG as u64,
                LOBBY_ALLOC_HEAP,
                0,
                0,
                0,
                0,
                0,
            ],
        )
    })
}

/// `void Lobby_MemFree(void* ptr)` (0x259210): release a lobby-heap block, ignoring null. Leaves
/// `v0` as the callee's whole answer for a non-null block and untouched for null.
pub fn lobby_mem_free(c: &mut Cpu, ptr: u64) -> R<()> {
    with_frame(c, 0x10, |c, _frame| {
        if ptr != 0 {
            let _ = call_full(c, EA_MEM_FREE, [ptr, 0, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- Lobby_HashStrCmpNoCase. -------------------------------------------------------------------

/// `int Lobby_HashStrCmpNoCase(const char* a, const char* b)` (0x3eeab8): compare two lobby
/// strings through the fold table at `0x00496a58`, skipping bytes that fold to 1 and returning
/// the sign-extended difference of the first differing folded bytes (0 when both terminate
/// together).
pub fn lobby_hash_str_cmp_no_case(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let table = HASH_STR_FOLD_TABLE;
    let mut pa = a;
    let mut pb = b;
    'outer: loop {
        let mut va = c.lbu(pa) as u32;
        'fold_a: loop {
            let fa = c.lbu(table.wrapping_add(va)) as u32;
            pa = pa.wrapping_add(1);
            if fa == 1 {
                if event_due(c) {
                    deliver_event_here(c, 0x003e_eac8);
                }
                continue 'outer;
            }
            'fold_b: loop {
                let raw_b = c.lbu(pb) as u32;
                let fb = c.lbu(table.wrapping_add(raw_b)) as u32;
                pb = pb.wrapping_add(1);
                if fb == 1 {
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_eaf0);
                    }
                    continue 'fold_b;
                }
                let diff = (fa as i32).wrapping_sub(fb as i32) as u32;
                if diff != 0 {
                    return diff;
                }
                if fa != 0 {
                    va = c.lbu(pa) as u32;
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_eacc);
                    }
                    continue 'fold_a;
                }
                return 0;
            }
        }
    }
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

fn a_net_tick_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_tick_wrapper(c);
    done_u64(c, ra, r);
}

fn a_net_tick_wrapper2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_tick_wrapper2(c);
    done_u64(c, ra, r);
}

fn a_net_conn_sleep(c: &mut Cpu) {
    match c.pc {
        NET_CONN_SLEEP_ENTRY => {
            let _ = net_conn_sleep_entry(c, arg64(c, 0));
        }
        NET_CONN_SLEEP_HEAD => {
            let frame = c.g[SP][0] as u32;
            let _ = net_conn_sleep_resume(c, frame);
        }
        pc => c.jump_out(pc, NET_CONN_SLEEP_ENTRY, NET_CONN_SLEEP_END),
    }
}

fn a_net_conn_idle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_conn_idle(c);
    done_void(c, ra, r);
}

fn a_net_conn_return_true(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c.g[V0][0] = net_conn_return_true();
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_net_tick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_tick(c);
    done_u64(c, ra, r);
}

fn a_lobby_mem_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_mem_alloc(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lobby_mem_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_mem_free(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_lobby_hash_str_cmp_no_case(c: &mut Cpu) {
    let v = lobby_hash_str_cmp_no_case(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_4198, a_net_tick_wrapper, "NetTick_Wrapper"),
    (0x003f_41b8, a_net_conn_sleep, "NetConnSleep"),
    (0x003f_42a0, a_net_conn_idle, "NetConnIdle"),
    (0x003f_4330, a_net_tick_wrapper2, "NetTick_Wrapper2"),
    (0x003f_43d0, a_net_conn_return_true, "NetConn_ReturnTrue"),
    (0x003f_4de8, a_net_tick, "NetTick"),
    (0x0025_91e8, a_lobby_mem_alloc, "Lobby_MemAlloc"),
    (0x0025_9210, a_lobby_mem_free, "Lobby_MemFree"),
    (
        0x003e_eab8,
        a_lobby_hash_str_cmp_no_case,
        "Lobby_HashStrCmpNoCase",
    ),
];

// --- Held under Rule 4 (old bodies stay installed; typed bodies/tests for the record). --------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::*;
    use crate::events::deliver_event;
    use ssx3_ee_rt::cpu::reg::{GP, RA, SP, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    const DIRTY_RPC_INIT_REQUEST: u32 = 0x003f_4c98;
    const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
    const NET_CONN_DISCONNECT: u32 = 0x003f_40b8;
    const NET_CONN_STATUS: u32 = 0x003f_3cc0;
    const DS_SECSTOTIME: u32 = 0x003e_aeb8;

    const NET_RPC_SERVICE: u64 = 0x6e65_7477; // "netw"
    const NET_RPC_START: u64 = 0x7374_6172; // "star"
    const NET_RPC_STOP: u64 = 0x7368_7574; // "shut"
    const NET_RPC_DESTROY: u64 = 0x6465_7374; // "dest"
    const NET_RPC_STAT: u64 = 0x7374_6174; // "stat"
    const RPC_CALL_FLAGS_OUTPUT: u64 = 5;
    const RPC_NUL_TERMINATED: u64 = 0xffff_ffff_ffff_ffff;
    pub const NET_STATUS_OPEN: u64 = 0x6f70_656e;
    pub const NET_STATUS_ONLINE: u64 = 0x6f6e_6c6e;
    pub const NET_STATUS_CONNECTION: u64 = 0x636f_6e6e;
    pub const NET_STATUS_HOST: u64 = 0x686f_7374;
    pub const NET_STATUS_ADDRESS: u64 = 0x6164_6472;
    pub const NET_STATUS_MAC: u64 = 0x6d61_6378;
    pub const NET_STATUS_BROADBAND: u64 = 0x6262_6e64;
    pub const NET_STATUS_TYPE: u64 = 0x7479_7065;

    const NET_CONN_STATUS_ENTRY: u32 = 0x003f_3cc0;
    const NET_CONN_STATUS_HEAD: u32 = 0x003f_3dc0;
    const NET_CONN_STATUS_END: u32 = 0x003f_3f74;
    const NET_CONN_STATUS_FRAME: u32 = 0x80;

    pub const NET_CONN_MAC_CACHE: u32 = 0x0045_12e8;
    const NET_CONN_MAC_HEX: u32 = 0x0049_7028;

    const DS_TIMETOSECS_HEAD: u32 = 0x003e_b0c0;

    fn gp_add(c: &Cpu, off: u32) -> u32 {
        (c.g[GP][0] as u32).wrapping_add(off)
    }

    /// `int NetConnConnect(const char* conn)` (0x3f3c50), held under Rule 4: legacy
    /// `DirtyRpc_InitRequest` fills the request record at `frame+0x10`, legacy `DirtyRpc_Call`
    /// fills the reply word at `frame+0x20` read back as the result.
    pub fn net_conn_connect(c: &mut Cpu, conn: u64) -> R<u64> {
        with_frame(c, 0x50, |c, frame| {
            let ra = c.g[RA][0];
            c.sd(frame.wrapping_add(0x30), ra);
            let req = frame.wrapping_add(0x10);
            call_full(
                c,
                DIRTY_RPC_INIT_REQUEST,
                [sx(req), NET_RPC_SERVICE, NET_RPC_START, 0, 0, 0, 0, 0],
            )?;
            let reply_slot = frame.wrapping_add(0x20);
            let handle = c.lw(gp_add(c, NET_CONN_HANDLE_GP));
            c.sw(frame, 1);
            c.sw(frame.wrapping_add(8), sx(reply_slot));
            call_full(
                c,
                DIRTY_RPC_CALL,
                [sx(req), 1, handle, 0, conn, RPC_NUL_TERMINATED, 0, 0],
            )?;
            Ok(c.lw(reply_slot))
        })
    }

    /// `int NetConnStatus(const char* selector, void* out, int len)` (0x3f3cc0), held under Rule 4:
    /// legacy `DirtyRpc_InitRequest` / `DirtyRpc_Call` fill the request record and the reply words
    /// at `frame+0x20`/`frame+0x24` read back by typed code. The broadband branch's back edge is
    /// resumable at `0x3f3dc0`.
    pub fn net_conn_status(c: &mut Cpu, selector: u64, out: u64, len: u64) -> R<u64> {
        with_frame(c, NET_CONN_STATUS_FRAME, |c, frame| {
            let ra = c.g[RA][0];
            c.sd(frame.wrapping_add(0x30), ra);
            if selector == NET_STATUS_OPEN {
                return Ok(c.lw(gp_add(c, NET_CONN_OPEN_GP)));
            }
            let req = frame.wrapping_add(0x10);
            let reply = frame.wrapping_add(0x20);
            let status_word = frame.wrapping_add(0x24);

            let init = |c: &mut Cpu| -> R<()> {
                call_full(
                    c,
                    DIRTY_RPC_INIT_REQUEST,
                    [sx(req), NET_RPC_SERVICE, NET_RPC_STAT, 0, 0, 0, 0, 0],
                )?;
                Ok(())
            };

            if selector == NET_STATUS_ONLINE {
                init(c)?;
                let handle = c.lw(gp_add(c, NET_CONN_HANDLE_GP));
                c.sw(frame, 1);
                c.sw(frame.wrapping_add(8), sx(reply));
                call_full(
                    c,
                    DIRTY_RPC_CALL,
                    [sx(req), 1, handle, NET_STATUS_HOST, 0, 0, 0, 0],
                )?;
                return Ok((c.lw(reply) != 0) as u64);
            }
            if selector == NET_STATUS_CONNECTION {
                init(c)?;
                let handle = c.lw(gp_add(c, NET_CONN_HANDLE_GP));
                c.sw(frame, 1);
                c.sw(frame.wrapping_add(8), sx(reply));
                call_full(
                    c,
                    DIRTY_RPC_CALL,
                    [
                        sx(req),
                        RPC_CALL_FLAGS_OUTPUT,
                        handle,
                        NET_STATUS_CONNECTION,
                        0,
                        0,
                        out,
                        len,
                    ],
                )?;
                return Ok(c.lw(reply));
            }
            if selector == NET_STATUS_HOST || selector == NET_STATUS_ADDRESS {
                init(c)?;
                let handle = c.lw(gp_add(c, NET_CONN_HANDLE_GP));
                let tag = if selector == NET_STATUS_ADDRESS {
                    NET_STATUS_ADDRESS
                } else {
                    NET_STATUS_HOST
                };
                c.sw(frame, 1);
                c.sw(frame.wrapping_add(8), sx(status_word));
                call_full(c, DIRTY_RPC_CALL, [sx(req), 1, handle, tag, 0, 0, 0, 0])?;
                return Ok(c.lw(status_word));
            }
            if selector == NET_STATUS_MAC {
                init(c)?;
                let handle = c.lw(gp_add(c, NET_CONN_HANDLE_GP));
                c.sw(frame, 1);
                c.sw(frame.wrapping_add(8), 0);
                call_full(
                    c,
                    DIRTY_RPC_CALL,
                    [
                        sx(req),
                        RPC_CALL_FLAGS_OUTPUT,
                        handle,
                        NET_STATUS_MAC,
                        0,
                        0,
                        out,
                        len,
                    ],
                )?;
                return Ok(0);
            }
            if selector == NET_STATUS_BROADBAND || selector == NET_STATUS_TYPE {
                init(c)?;
                let handle = c.lw(gp_add(c, NET_CONN_HANDLE_GP));
                c.sw(frame, 1);
                c.sw(frame.wrapping_add(8), sx(reply));
                call_full(
                    c,
                    DIRTY_RPC_CALL,
                    [sx(req), 1, handle, NET_STATUS_TYPE, 0, 0, out, len],
                )?;
                let mut word = c.lw(reply);
                if selector == NET_STATUS_BROADBAND {
                    let bit = (((word as u32) as i32 >> 2) & 1) as u64;
                    c.sw(reply, bit);
                    if event_due(c) && deliver_event(c, NET_CONN_STATUS_HEAD) {
                        return Err(Unwound);
                    }
                    word = c.lw(reply);
                }
                return Ok(word);
            }
            Ok(u64::MAX)
        })
    }

    /// `const char* NetConnMAC(void)` (0x3f3f78), held under Rule 4: legacy `NetConnStatus`
    /// writes the 16-byte reply buffer at the frame base (`sp+0`), whose first six bytes typed
    /// code reads back to format the cached address at `0x004512e8`.
    pub fn net_conn_mac(c: &mut Cpu) -> R<u64> {
        with_frame(c, 0x50, |c, frame| {
            let cache = NET_CONN_MAC_CACHE;
            if c.lb(cache) == 0 {
                call_full(
                    c,
                    NET_CONN_STATUS,
                    [NET_STATUS_MAC, sx(frame), 0x10, 0, 0, 0, 0, 0],
                )?;
                let mut digits = [0u8; 12];
                for index in 0..6u32 {
                    let byte = c.lbu(frame.wrapping_add(index)) as u32;
                    let hi = c.lbu(NET_CONN_MAC_HEX.wrapping_add(byte >> 4)) as u8;
                    let lo = c.lbu(NET_CONN_MAC_HEX.wrapping_add(byte & 0xf)) as u8;
                    let at = 2 * index as usize;
                    digits[at] = hi;
                    digits[at + 1] = lo;
                }
                c.sb(cache, b'$' as u64);
                for (i, digit) in digits.iter().enumerate() {
                    c.sb(cache.wrapping_add(1 + i as u32), *digit as u64);
                }
                c.sb(cache.wrapping_add(13), 0);
            }
            Ok(sx(cache))
        })
    }

    /// `void NetConnDisconnect(void)` (0x3f40b8), held under Rule 4: legacy
    /// `DirtyRpc_InitRequest` writes the request record at `frame+0x10`, passed to
    /// `DirtyRpc_Call`.
    pub fn net_conn_disconnect(c: &mut Cpu) -> R<u64> {
        with_frame(c, 0x30, |c, frame| {
            let ra = c.g[RA][0];
            c.sd(frame.wrapping_add(0x20), ra);
            let req = frame.wrapping_add(0x10);
            call_full(
                c,
                DIRTY_RPC_INIT_REQUEST,
                [sx(req), NET_RPC_SERVICE, NET_RPC_STOP, 0, 0, 0, 0, 0],
            )?;
            let handle = c.lw(gp_add(c, NET_CONN_HANDLE_GP));
            c.sw(frame, 1);
            c.sw(frame.wrapping_add(8), 0);
            call_full(c, DIRTY_RPC_CALL, [sx(req), 1, handle, 0, 0, 0, 0, 0])?;
            Ok(0)
        })
    }

    /// `void NetConnShutdown(void)` (0x3f4118), held under Rule 4: legacy `NetConnDisconnect`,
    /// then `DirtyRpc_InitRequest` writes the request record at `frame+0x10` and `DirtyRpc_Call`
    /// sends it; returns -1 when already closed, else 0.
    pub fn net_conn_shutdown(c: &mut Cpu) -> R<u64> {
        with_frame(c, 0x30, |c, frame| {
            let ra = c.g[RA][0];
            c.sd(frame.wrapping_add(0x20), ra);
            let gp = c.g[GP][0] as u32;
            if c.lw(gp.wrapping_add(NET_CONN_OPEN_GP)) == 0 {
                return Ok(u64::MAX);
            }
            let _ = call_full(c, NET_CONN_DISCONNECT, [0; 8])?;
            let req = frame.wrapping_add(0x10);
            call_full(
                c,
                DIRTY_RPC_INIT_REQUEST,
                [sx(req), NET_RPC_SERVICE, NET_RPC_DESTROY, 0, 0, 0, 0, 0],
            )?;
            let handle = c.lw(gp.wrapping_add(NET_CONN_HANDLE_GP));
            c.sw(frame, 1);
            c.sw(frame.wrapping_add(8), 0);
            call_full(c, DIRTY_RPC_CALL, [sx(req), 1, handle, 0, 0, 0, 0, 0])?;
            c.sw(gp.wrapping_add(NET_CONN_OPEN_GP), 0);
            Ok(0)
        })
    }

    /// `time_t ds_timetosecs(struct tm* t)` (0x3eb090), held under Rule 4: legacy
    /// `ds_secstotime` writes the `struct tm` out-record into the private `0x80` frame at `sp+0`
    /// and typed code reads back the six compared fields.
    pub fn ds_timetosecs(c: &mut Cpu, time: u64) -> R<u64> {
        with_frame(c, 0x80, |c, frame| {
            let t_ptr = time as u32;
            let mut s2: u64 = 0xffff_ffff_ffff_ffff;
            let mut s3: u64 = 0;
            let mut v0 = sx((s3 as u32).wrapping_add(s2 as u32));
            loop {
                let s1 = sx((v0 as u32) >> 1);
                let a1 = (s1 << 32) >> 32;
                call_full(c, DS_SECSTOTIME, [sx(frame), a1, 0, 0, 0, 0, 0, 0])?;
                let mut diff: u64 = 0;
                let mut equal = true;
                for off in [0x14u32, 0x10, 0xc, 8, 4, 0] {
                    let out_word = c.lw(frame.wrapping_add(off)) as u32;
                    let in_word = c.lw(t_ptr.wrapping_add(off)) as u32;
                    diff = sx(out_word.wrapping_sub(in_word));
                    if diff != 0 {
                        equal = false;
                        break;
                    }
                }
                if equal {
                    return Ok((s1 << 32) >> 32);
                }
                if (diff as i64) <= 0 {
                    s3 = sx((s1 as u32).wrapping_add(1));
                } else {
                    s2 = sx((s1 as u32).wrapping_sub(1));
                }
                if !(s2 < s3) {
                    v0 = sx((s3 as u32).wrapping_add(s2 as u32));
                    if event_due(c) {
                        deliver_event_here(c, DS_TIMETOSECS_HEAD);
                    }
                    continue;
                }
                return Ok(0);
            }
        })
    }

    pub fn a_net_conn_connect(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = net_conn_connect(c, arg64(c, 0));
        done_u64(c, ra, r);
    }

    pub fn a_net_conn_status(c: &mut Cpu) {
        let pc = c.pc;
        if pc == NET_CONN_STATUS_ENTRY {
            let ra = c.g[RA][0];
            let r = net_conn_status(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
            done_u64(c, ra, r);
        } else if pc == NET_CONN_STATUS_HEAD {
            let frame = c.g[SP][0] as u32;
            let result = c.lw(frame.wrapping_add(0x20));
            let ra = c.ld(frame.wrapping_add(0x30));
            c.g[SP][0] = sx(frame.wrapping_add(NET_CONN_STATUS_FRAME));
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        } else {
            c.jump_out(pc, NET_CONN_STATUS_ENTRY, NET_CONN_STATUS_END);
        }
    }

    pub fn a_net_conn_mac(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = net_conn_mac(c);
        done_u64(c, ra, r);
    }

    pub fn a_net_conn_disconnect(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = net_conn_disconnect(c);
        done_u64(c, ra, r);
    }

    pub fn a_net_conn_shutdown(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = net_conn_shutdown(c);
        done_u64(c, ra, r);
    }

    pub fn a_ds_timetosecs(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = ds_timetosecs(c, arg64(c, 0));
        done_u64(c, ra, r);
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::*;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyutil_6`).
    const GATE: u32 = DATA + 0x2870;
    const MAGIC: u32 = 0x5e21_0018;

    // Private fixture words: DATA + 0x10000 .. 0x40000.
    const CFG: u32 = DATA + 0x10000;
    const SCRIPT: u32 = DATA + 0x11000;
    const JOURNAL: u32 = DATA + 0x12000;
    const RESULT: u32 = DATA + 0x12100;
    const STR_A: u32 = DATA + 0x13000;
    const STR_B: u32 = DATA + 0x13100;
    const INPUT_TM: u32 = DATA + 0x13200;
    const CALLBACK_TARGET: u32 = DATA + 0x35000;

    const CFG_TICK_CNT: u32 = CFG + 0x00;
    const CFG_TICK_COUNT: u32 = CFG + 0x04;
    const CFG_REPLY: u32 = CFG + 0x08;
    const CFG_RET64: u32 = CFG + 0x10;
    const CFG_ALLOC64: u32 = CFG + 0x18;
    const CFG_MAC_BYTES: u32 = CFG + 0x20;
    const CFG_DS_INPUT: u32 = CFG + 0x28;
    const CFG_DS_MODE: u32 = CFG + 0x2c;
    const CFG_DS_TARGET: u32 = CFG + 0x30;
    const CFG_DS_FIELD: u32 = CFG + 0x34;
    const CFG_DS_CNT: u32 = CFG + 0x38;
    const CFG_DS_SIGNS: u32 = CFG + 0x40;

    // Real game state seeded by the fixtures.
    const DIRTY_RPC_COUNT: u32 = DIRTY_RPC_STATE + NET_TICK_COUNT;
    const DIRTY_RPC_EPOCH: u32 = DIRTY_RPC_STATE + NET_TICK_EPOCH;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn r64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn set_args(c: &mut Cpu, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0][i]][0] = *v;
        }
    }

    fn script_tick(c: &mut Cpu, vals: &[u64]) {
        put32(c, CFG_TICK_CNT, 0);
        put32(c, CFG_TICK_COUNT, vals.len() as u32);
        for (i, v) in vals.iter().enumerate() {
            put64(c, SCRIPT + 8 * i as u32, *v);
        }
    }

    fn write_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
    }

    fn write_string(c: &mut Cpu, at: u32, bytes: &[u8]) {
        c.bus.write8(at, 0);
        write_bytes(c, at, bytes);
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    fn write_fold_table(c: &mut Cpu) {
        for i in 0..256u32 {
            let fold: u8 = if i == 0 {
                0
            } else if (0x21..=0x7e).contains(&i) {
                if (b'A' as u32..=b'Z' as u32).contains(&i) {
                    (i + 32) as u8
                } else {
                    i as u8
                }
            } else {
                1
            };
            c.bus.write8(HASH_STR_FOLD_TABLE.wrapping_add(i), fold);
        }
    }

    fn write_hex_table(c: &mut Cpu) {
        write_bytes(c, 0x0049_7028, b"0123456789abcdef");
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_init_request, s14, f_003f4c98__generated, |c| {
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_dirty_rpc_call, s14, f_003f4c68__generated, |c| {
        let sp = c.g[SP][0] as u32;
        let stack0 = c.lw(sp);
        let stack8 = c.lw(sp.wrapping_add(8));
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[*r][0]);
        }
        c.bus.write64(JOURNAL + 0x40, stack0);
        c.bus.write64(JOURNAL + 0x48, stack8);
        if stack0 == 1 && (stack8 as u32) != 0 {
            let reply = c.bus.read32(CFG_REPLY);
            let ptr = stack8 as u32;
            c.sw(ptr, reply as u64);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET64);
    });

    gated_fake!(fake_process_replies, s14, f_003f4a78__generated, |c| {
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_net_tick, s14, f_003f4de8__generated, |c| {
        let count = c.bus.read32(CFG_TICK_COUNT);
        let index = c.bus.read32(CFG_TICK_CNT);
        c.bus.write32(CFG_TICK_CNT, index.wrapping_add(1));
        let value = if count == 0 {
            0
        } else {
            let at = if index < count { index } else { count - 1 };
            c.bus.read64(SCRIPT + 8 * at)
        };
        c.g[V0][0] = value;
    });

    gated_fake!(fake_net_conn_status, s14, f_003f3cc0__generated, |c| {
        let buf = c.g[A1][0] as u32;
        let len = c.g[A2][0] as u32;
        if buf != 0 {
            for i in 0..6u32 {
                if i < len {
                    let b = c.bus.read8(CFG_MAC_BYTES + i) as u64;
                    c.sb(buf.wrapping_add(i), b);
                }
            }
        }
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_net_conn_disconnect, s14, f_003f40b8__generated, |c| {
        c.g[V0][0] = 0;
    });

    gated_fake!(fake_operator_new, s10, f_00317e30__generated, |c| {
        for (i, r) in [A0, A1, A2, A3].iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[*r][0]);
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC64);
    });

    gated_fake!(fake_ea_mem_free, s10, f_00317e98__generated, |c| {
        c.bus.write64(JOURNAL + 0x40, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(CFG_RET64);
    });

    gated_fake!(fake_udivdi3, s15, f_00411538__generated, |c| {
        c.bus.write64(JOURNAL + 0x80, c.g[A0][0]);
        c.bus.write64(JOURNAL + 0x88, c.g[A1][0]);
        c.g[V0][0] = c.bus.read64(CFG_RET64);
    });

    gated_fake!(fake_ds_secstotime, s14, f_003eaeb8__generated, |c| {
        let out = c.g[A0][0] as u32;
        let guess = c.g[A1][0] as u32;
        let input = c.bus.read32(CFG_DS_INPUT);
        let field = c.bus.read32(CFG_DS_FIELD).min(5) as usize;
        let offsets = [0x14u32, 0x10, 0xc, 8, 4, 0];
        for off in offsets {
            let w = c.bus.read32(input.wrapping_add(off));
            c.sw(out.wrapping_add(off), w as u64);
        }
        let off = offsets[field];
        let base = c.bus.read32(input.wrapping_add(off));
        let mode = c.bus.read32(CFG_DS_MODE);
        let word = if mode == 0 {
            let n = c.bus.read32(CFG_DS_CNT);
            c.bus.write32(CFG_DS_CNT, n.wrapping_add(1));
            let signs = c.bus.read32(CFG_DS_SIGNS + 4 * n.min(7));
            if signs == 0 {
                base.wrapping_sub(1)
            } else {
                base.wrapping_add(1)
            }
        } else {
            let target = c.bus.read32(CFG_DS_TARGET);
            if guess == target {
                base
            } else if guess < target {
                base.wrapping_sub(1)
            } else {
                base.wrapping_add(1)
            }
        };
        c.sw(out.wrapping_add(off), word as u64);
        c.g[V0][0] = 0;
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_one {
                ($module:ident, $addr:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$module::$addr),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            hook_one!(s14, OVERRIDE_003F4C98, fake_init_request);
            hook_one!(s14, OVERRIDE_003F4C68, fake_dirty_rpc_call);
            hook_one!(s14, OVERRIDE_003F4A78, fake_process_replies);
            hook_one!(s14, OVERRIDE_003F4DE8, fake_net_tick);
            hook_one!(s14, OVERRIDE_003F3CC0, fake_net_conn_status);
            hook_one!(s14, OVERRIDE_003F40B8, fake_net_conn_disconnect);
            hook_one!(s14, OVERRIDE_003EAEB8, fake_ds_secstotime);
            hook_one!(s10, OVERRIDE_00317E30, fake_operator_new);
            hook_one!(s10, OVERRIDE_00317E98, fake_ea_mem_free);
            hook_one!(s15, OVERRIDE_00411538, fake_udivdi3);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            put64(c, RESULT, 0);
            for i in 0..0x40u32 {
                put64(c, JOURNAL + 8 * i, 0);
            }
            fix(c, &mut r, seed);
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
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                put64(c, RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- NetTick_Wrapper. ----------------------------------------------------------------------
    // One call, forwarding to NetTick; the scripted whole 64-bit answer is returned unchanged.

    v0_pair!(
        old_net_tick_wrapper,
        new_net_tick_wrapper,
        ssx3_ee::s14::f_003f4198__generated,
        a_net_tick_wrapper
    );

    #[test]
    fn net_tick_wrapper_boundary() {
        run(
            old_net_tick_wrapper,
            new_net_tick_wrapper,
            0x003f_4198,
            16,
            &|c, r, seed| {
                let v = match seed % 4 {
                    0 => 0u64,
                    1 => 0x0000_0000_ffff_ffff,
                    2 => 0x1234_5678_9abc_def0,
                    _ => r64(r),
                };
                script_tick(c, &[v]);
            },
        );
    }

    // --- NetTick_Wrapper2. ---------------------------------------------------------------------

    v0_pair!(
        old_net_tick_wrapper2,
        new_net_tick_wrapper2,
        ssx3_ee::s14::f_003f4330__generated,
        a_net_tick_wrapper2
    );

    #[test]
    fn net_tick_wrapper2_boundary() {
        run(
            old_net_tick_wrapper2,
            new_net_tick_wrapper2,
            0x003f_4330,
            16,
            &|c, r, seed| {
                let v = match seed % 4 {
                    0 => 0u64,
                    1 => 0xffff_ffff_ffff_ffff,
                    2 => 0x0000_0003_0000_0010,
                    _ => r64(r),
                };
                script_tick(c, &[v]);
            },
        );
    }

    // --- NetConnSleep. -------------------------------------------------------------------------
    // Branches: delay <= 0 (including high-word-negative full 64-bit values; no calls, v0 left
    // as the incoming register), delay 0 defaulting to 5, positive delays with the deadline
    // updated by the first NetTick and low-32 wrapping into s0, the wait loop's `tick < deadline`
    // true then false (repeated NetTick pairs), negative tick values comparing unsigned, and
    // values whose whole 64-bit lane is beyond 32 bits.

    v0_pair!(
        old_net_conn_sleep,
        new_net_conn_sleep,
        ssx3_ee::s14::f_003f41b8__generated,
        a_net_conn_sleep
    );

    #[test]
    fn net_conn_sleep_boundary() {
        run(
            old_net_conn_sleep,
            new_net_conn_sleep,
            0x003f_41b8,
            48,
            &|c, r, seed| {
                c.g[V0][0] = 0x1111_2222_3333_4444;
                match seed % 8 {
                    0 => {
                        let delay = match (seed / 8) % 4 {
                            0 => 0xffff_ffff_ffff_ffffu64,
                            1 => 0x8000_0000_0000_0005,
                            2 => 0xffff_ffff_8000_0001,
                            _ => r64(r) | (1u64 << 63),
                        };
                        c.g[A0][0] = delay;
                        script_tick(c, &[0, 0]);
                    }
                    1 => {
                        c.g[A0][0] = 0; // default 5
                        script_tick(c, &[0, 1, 2, 3, 4, 5]);
                    }
                    2 => {
                        c.g[A0][0] = sx(3);
                        script_tick(c, &[0, 1, 1, 4]);
                    }
                    3 => {
                        c.g[A0][0] = sx(2);
                        script_tick(c, &[0, 5]);
                    }
                    4 => {
                        c.g[A0][0] = sx(4);
                        script_tick(c, &[0xffff_ffff, 0, 3]);
                    }
                    5 => {
                        c.g[A0][0] = (1u64 << 32) | 2;
                        script_tick(c, &[0, 1, 3]);
                    }
                    6 => {
                        c.g[A0][0] = sx(8);
                        script_tick(c, &[0, sx(0xffff_fff0)]);
                    }
                    _ => {
                        c.g[A0][0] = sx(8);
                        script_tick(c, &[0, sx(3), sx(9)]);
                    }
                }
            },
        );
    }

    /// The clock `NetTick` reads moves only when the sleep lets it: a scanline each round.
    #[test]
    fn net_conn_sleep_lets_time_pass() {
        let mut c = crate::difftest::fresh();
        fakes::machine(&mut c, 0, MAGIC as u64, 0);
        arm(&mut c);
        c.clock = Some(c.cycles);
        c.next_event = u64::MAX;
        c.g[RA][0] = sx(0x0040_0000);
        // The deadline is 5; the first of each later pair of answers is dropped.
        script_tick(&mut c, &[0, 1, 9, 4, 9, 5]);
        let start = c.now();
        assert!(net_conn_sleep_entry(&mut c, 5).is_ok());
        assert_eq!(c.now() - start, 2 * crate::waits::SCANLINE_CYCLES);
        assert_eq!(c.pc, 0x0040_0000);
    }

    // --- NetConnIdle. --------------------------------------------------------------------------
    // Branches: open flag 0 and nonzero; throttled (NetTick < next_idle, including a negative
    // next_idle and high-bit ticks) early return; not throttled second NetTick updating the
    // deadline (low-32 wrap to sx); ProcessReplies call; the 16-entry callback table with empty,
    // partial and full patterns, callback argument sign-extension and whole tick in a1, and the
    // loop back-edge event check (not due in the 60 Hz fixtures).

    v0_pair!(
        old_net_conn_idle,
        new_net_conn_idle,
        ssx3_ee::s14::f_003f42a0__generated,
        a_net_conn_idle
    );

    #[test]
    fn net_conn_idle_boundary() {
        run(
            old_net_conn_idle,
            new_net_conn_idle,
            0x003f_42a0,
            64,
            &|c, r, seed| {
                let gp = GAME_GP;
                let case = seed % 8;
                let open = match case {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32() | 1,
                };
                put32(c, gp + NET_CONN_OPEN_GP, open);
                let next_idle = match seed / 8 % 4 {
                    0 => 0u32,
                    1 => 0x100,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, gp + NET_CONN_NEXT_IDLE_GP, next_idle);
                if open != 0 {
                    let first = match seed / 32 % 3 {
                        0 => 0x0000_0001_0000_0005u64,
                        1 => sx(0x0000_0120),
                        _ => sx(0xffff_fff0) as u64,
                    };
                    let second = match seed / 3 % 3 {
                        0 => sx(0x0000_0300),
                        1 => sx(0xffff_fffe) as u64,
                        _ => 0x0000_0009_0000_0002u64,
                    };
                    script_tick(c, &[first, second]);
                } else {
                    script_tick(c, &[0]);
                }
                // Callback table at 0x51f030: 16 entries of 8 bytes.
                for i in 0..16u32 {
                    put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i, 0);
                    put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i + 4, 0);
                }
                let pattern = match seed % 6 {
                    0 => 0u32,
                    1 => 0xffff,
                    2 => 0x5555,
                    3 => 0x8000,
                    4 => 0x0001,
                    _ => r.next_u32() as u32 & 0xffff,
                };
                for i in 0..16u32 {
                    if (pattern >> i) & 1 != 0 {
                        put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i, CALLBACK_TARGET);
                        let arg = match i % 3 {
                            0 => 0,
                            1 => 0xffff_ffff,
                            _ => r.next_u32(),
                        };
                        put32(c, NET_CONN_IDLE_CALLBACKS + 8 * i + 4, arg);
                    }
                }
            },
        );
    }

    // --- NetConn_ReturnTrue. -------------------------------------------------------------------
    // Leaf: no calls; always returns 1 regardless of the variadic argument registers/FP spills.

    v0_pair!(
        old_net_conn_return_true,
        new_net_conn_return_true,
        ssx3_ee::s14::f_003f43d0__generated,
        a_net_conn_return_true
    );

    #[test]
    fn net_conn_return_true_boundary() {
        run_leaf(
            old_net_conn_return_true,
            new_net_conn_return_true,
            0x003f_43d0,
            12,
            &|c, r, seed| {
                c.f[12] = r.next_u32();
                c.f[14] = r.next_u32();
                c.f[16] = r.next_u32();
                c.f[18] = r.next_u32();
                let _ = seed;
            },
        );
    }

    // --- NetTick. ------------------------------------------------------------------------------
    // Branches: count/epoch consistent first read, low-32 Count subtraction wrapping and
    // zero-extension into the 64-bit elapsed sum, 64-bit epoch wrap, UDIVDI3's whole elapsed a0
    // and 0x48000 a1, and sign-extension of the low 32 bits of the whole v0 answer. The retry
    // branches (count or epoch changed between reads, event back edge) need an interrupt-driven
    // state change and are not reachable in the 60 Hz boundary fixture.

    v0_pair!(
        old_net_tick,
        new_net_tick,
        ssx3_ee::s14::f_003f4de8__generated,
        a_net_tick
    );

    #[test]
    fn net_tick_boundary() {
        run(
            old_net_tick,
            new_net_tick,
            0x003f_4de8,
            64,
            &|c, r, seed| {
                let cycles = match seed % 8 {
                    0 => 0u64,
                    1 => 0xffff_fff8,
                    2 => 0x1_0000_0010,
                    3 => 0x0000_0001_ffff_ffff,
                    4 => r64(r),
                    5 => 0x0000_0000_0000_1000,
                    6 => 0xffff_ffff_ffff_fff0,
                    _ => r.next_u32() as u64,
                };
                c.cycles = cycles;
                let count = match seed % 5 {
                    0 => 0u32,
                    1 => 0x14,
                    2 => 0x8000_0000,
                    3 => seed,
                    _ => r.next_u32(),
                };
                put32(c, DIRTY_RPC_COUNT, count);
                let epoch = match seed % 4 {
                    0 => 0u64,
                    1 => 0xffff_ffff_ffff_fff0,
                    2 => r64(r),
                    _ => 0x1234_5678_9abc_def0u64,
                };
                put64(c, DIRTY_RPC_EPOCH, epoch);
                let ret = match seed % 6 {
                    0 => 0u64,
                    1 => 0x0000_0000_0000_2a,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x1234_5678_9abc_def0,
                    4 => 0x0000_0001_0000_0003,
                    _ => r64(r),
                };
                put64(c, CFG_RET64, ret);
            },
        );
    }

    // --- Lobby_MemAlloc. -----------------------------------------------------------------------
    // One call to operator new with the whole 64-bit size in a0, tag 0x4a2f28, heap 0x20000000 and
    // flags 0; returns the callee's whole v0.

    v0_pair!(
        old_lobby_mem_alloc,
        new_lobby_mem_alloc,
        ssx3_ee::s06::f_002591e8__generated,
        a_lobby_mem_alloc
    );

    #[test]
    fn lobby_mem_alloc_boundary() {
        run(
            old_lobby_mem_alloc,
            new_lobby_mem_alloc,
            0x0025_91e8,
            24,
            &|c, r, seed| {
                let size = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 7,
                    3 => 0xffff_ffff_ffff_ffff,
                    4 => (0x0000_0003u64 << 32) | 0x10,
                    _ => r64(r),
                };
                let ret = match seed % 4 {
                    0 => 0u64,
                    1 => 0x0000_0007_0080_1234u64,
                    2 => 0xffff_ffff_8000_0000,
                    _ => r64(r),
                };
                put64(c, CFG_ALLOC64, ret);
                c.g[A0][0] = size;
            },
        );
    }

    // --- Lobby_MemFree. ------------------------------------------------------------------------
    // Branches: null pointer (whole 64-bit compare; no call, incoming v0 kept) and non-null
    // (including high-word-only lanes), calling EA_MEM_FREE with the whole pointer and leaving
    // its whole v0.

    v0_pair!(
        old_lobby_mem_free,
        new_lobby_mem_free,
        ssx3_ee::s06::f_00259210__generated,
        a_lobby_mem_free
    );

    #[test]
    fn lobby_mem_free_boundary() {
        run(
            old_lobby_mem_free,
            new_lobby_mem_free,
            0x0025_9210,
            32,
            &|c, r, seed| {
                let ptr = match seed % 8 {
                    0 => 0u64,
                    1 => sx(DATA + 0x6000),
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => 0x0000_0001_0000_0000,
                    4 => 0x0000_0000_0000_0000,
                    5 => 0x0000_0005_0080_0040,
                    _ => r64(r) | 1,
                };
                c.g[A0][0] = ptr;
                c.g[V0][0] = 0x1111_2222_3333_4444;
                put64(
                    c,
                    CFG_RET64,
                    match seed % 3 {
                        0 => 0u64,
                        1 => 0x0000_00ab_cdef_0123u64,
                        _ => r64(r),
                    },
                );
            },
        );
    }

    // --- Lobby_HashStrCmpNoCase. ---------------------------------------------------------------
    // Leaf: writes the fold table at 0x496a58 and compares string pairs covering equal/case
    // folding, ordering both ways, NUL on one side, empty strings, skippable control/space/DEL/
    // high bytes on either side, and long case-differing strings. The event-due branches are not
    // reached by the 60 Hz boundary fixtures.

    v0_pair!(
        old_lobby_hash_str_cmp_no_case,
        new_lobby_hash_str_cmp_no_case,
        ssx3_ee::s14::f_003eeab8__generated,
        a_lobby_hash_str_cmp_no_case
    );

    #[test]
    fn lobby_hash_str_cmp_no_case_boundary() {
        run_leaf(
            old_lobby_hash_str_cmp_no_case,
            new_lobby_hash_str_cmp_no_case,
            0x003e_eab8,
            96,
            &|c, r, seed| {
                let _ = r;
                write_fold_table(c);
                c.bus.write8(STR_A, 0);
                c.bus.write8(STR_B, 0);
                match seed % 16 {
                    0 => {
                        write_string(c, STR_A, b"abc");
                        write_string(c, STR_B, b"ABC");
                    }
                    1 => {
                        write_string(c, STR_A, b"abc");
                        write_string(c, STR_B, b"abd");
                    }
                    2 => {
                        write_string(c, STR_A, b"abd");
                        write_string(c, STR_B, b"abc");
                    }
                    3 => {
                        write_string(c, STR_A, b"ab");
                        write_string(c, STR_B, b"abc");
                    }
                    4 => {
                        write_string(c, STR_A, &[b'a', 0x01, b'b', 0x7f, 0]);
                        write_string(c, STR_B, &[b'A', 0x02, 0x80, b'B', 0]);
                    }
                    5 => {
                        write_string(c, STR_A, b"");
                        write_string(c, STR_B, b"");
                    }
                    6 => {
                        write_string(c, STR_A, b"");
                        write_string(c, STR_B, b"A");
                    }
                    7 => {
                        write_string(c, STR_A, b"A");
                        write_string(c, STR_B, b"");
                    }
                    8 => {
                        write_string(c, STR_A, b"   ");
                        write_string(c, STR_B, b"");
                    }
                    9 => {
                        write_string(c, STR_A, b"x");
                        write_string(c, STR_B, b"   ");
                    }
                    10 => {
                        write_string(c, STR_A, b"Z");
                        write_string(c, STR_B, b"a");
                    }
                    11 => {
                        write_string(c, STR_A, &[0x80, b'q', 0]);
                        write_string(c, STR_B, &[b'Q', 0]);
                    }
                    12 => {
                        write_string(c, STR_A, b"Quick Match 12");
                        write_string(c, STR_B, b"quick match 13");
                    }
                    13 => {
                        write_string(c, STR_A, b"abcd");
                        write_string(c, STR_B, b"ABC");
                    }
                    14 => {
                        write_string(c, STR_A, b" - ");
                        write_string(c, STR_B, b"");
                    }
                    _ => {
                        write_string(c, STR_A, &[b'a', 0x1f, b'-', b'z', 0x80, 0]);
                        write_string(c, STR_B, &[b'A', 0x20, b'-', b'Z', 0x7f, 0]);
                    }
                }
                c.g[A0][0] = sx(STR_A);
                c.g[A1][0] = sx(STR_B);
            },
        );
    }

    // --- Held: NetConnConnect. -----------------------------------------------------------------
    // Calls: DirtyRpc_InitRequest then DirtyRpc_Call (all 8 argument lanes, stack words +0/+8,
    // reply written through the stack word8 pointer, whole 64-bit conn in t0); whole 64-bit
    // reply word sign-extended into v0. No branches.

    v0_pair!(
        old_net_conn_connect,
        new_net_conn_connect,
        ssx3_ee::s14::f_003f3c50__generated,
        held::a_net_conn_connect
    );

    #[test]
    fn net_conn_connect_boundary() {
        run(
            old_net_conn_connect,
            new_net_conn_connect,
            0x003f_3c50,
            24,
            &|c, r, seed| {
                put32(
                    c,
                    GAME_GP + NET_CONN_HANDLE_GP,
                    match seed % 4 {
                        0 => 0u32,
                        1 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                put32(
                    c,
                    CFG_REPLY,
                    match seed % 5 {
                        0 => 0,
                        1 => 4,
                        2 => 0xffff_ffff,
                        3 => seed,
                        _ => r.next_u32(),
                    },
                );
                put64(c, CFG_RET64, r64(r));
                let conn = match seed % 4 {
                    0 => 0u64,
                    1 => sx(DATA + 0x14000),
                    2 => (0x0000_0007u64 << 32) | (DATA + 0x14000) as u64,
                    _ => r64(r),
                };
                c.g[A0][0] = conn;
            },
        );
    }

    // --- Held: NetConnStatus. ------------------------------------------------------------------
    // Branches: "open" (reads gp flag, no calls), "onln" (reply != 0 bool), "conn" (whole reply
    // word with t2/t3 = out/len forwarded), "host" and "addr" (status word at frame+0x24),
    // "macx" (stack word8 = 0, returns 0), "bbnd" (reply bit 2 stored back at frame+0x20 through
    // the resume head), "type" (whole reply with tag "type"), unknown selector (returns -1), and
    // noncanonical high-word selectors that must not match.

    v0_pair!(
        old_net_conn_status,
        new_net_conn_status,
        ssx3_ee::s14::f_003f3cc0__generated,
        held::a_net_conn_status
    );

    #[test]
    fn net_conn_status_boundary() {
        const SELECTORS: [u64; 8] = [
            NET_STATUS_OPEN,
            NET_STATUS_ONLINE,
            NET_STATUS_CONNECTION,
            NET_STATUS_HOST,
            NET_STATUS_ADDRESS,
            NET_STATUS_MAC,
            NET_STATUS_BROADBAND,
            NET_STATUS_TYPE,
        ];
        run(
            old_net_conn_status,
            new_net_conn_status,
            0x003f_3cc0,
            180,
            &|c, r, seed| {
                put32(
                    c,
                    GAME_GP + NET_CONN_OPEN_GP,
                    match seed % 4 {
                        0 => 0u32,
                        1 => 1,
                        2 => 0x8000_0000,
                        _ => r.next_u32(),
                    },
                );
                put32(
                    c,
                    GAME_GP + NET_CONN_HANDLE_GP,
                    match seed % 3 {
                        0 => 0u32,
                        1 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                put32(
                    c,
                    CFG_REPLY,
                    match seed % 6 {
                        0 => 0,
                        1 => 4,
                        2 => 8,
                        3 => 0xffff_ffff,
                        4 => 0x8000_0000,
                        _ => r.next_u32(),
                    },
                );
                put64(c, CFG_RET64, r64(r));
                let kind = seed % 9;
                let selector = match kind {
                    0..=7 => {
                        if seed / 9 % 5 == 4 {
                            (0x0000_0001u64 << 32) | SELECTORS[kind as usize]
                        } else {
                            SELECTORS[kind as usize]
                        }
                    }
                    _ => match seed / 9 % 4 {
                        0 => 0u64,
                        1 => 0xffff_ffff_ffff_ffff,
                        2 => 0x1234_5678_9abc_def0,
                        _ => r64(r),
                    },
                };
                let out = match seed / 27 % 3 {
                    0 => sx(DATA + 0x15000),
                    1 => (0x0000_0003u64 << 32) | (DATA + 0x15000) as u64,
                    _ => r64(r),
                };
                let len = match seed / 81 % 3 {
                    0 => 16u64,
                    1 => 0xffff_ffff_ffff_ffff,
                    _ => r64(r),
                };
                set_args(c, &[selector, out, len]);
            },
        );
    }

    // --- Held: NetConnMAC. ---------------------------------------------------------------------
    // Branches: cache byte already set (zero/nonzero including sign-bit byte: no call, returns
    // cache pointer) and cache empty (calls NetConnStatus with a1 = frame, a2 = 16; reads the six
    // bytes back, formats `$` + 12 hex digits through the table at 0x497028 plus NUL).

    v0_pair!(
        old_net_conn_mac,
        new_net_conn_mac,
        ssx3_ee::s14::f_003f3f78__generated,
        held::a_net_conn_mac
    );

    #[test]
    fn net_conn_mac_boundary() {
        run(
            old_net_conn_mac,
            new_net_conn_mac,
            0x003f_3f78,
            40,
            &|c, r, seed| {
                write_hex_table(c);
                for i in 0..16u32 {
                    c.bus.write8(NET_CONN_MAC_CACHE.wrapping_add(i), 0);
                }
                match seed % 2 {
                    0 => {}
                    _ => {
                        let cached = match seed % 6 {
                            1 => b'$',
                            3 => 1,
                            _ => 0xff,
                        };
                        c.bus.write8(NET_CONN_MAC_CACHE, cached);
                    }
                }
                for i in 0..6u32 {
                    let b = r.next_u32() as u8;
                    c.bus.write8(CFG_MAC_BYTES + i, b);
                }
                // Zero the old frame window so reads of the status buffer are deterministic
                // before the fake fills it (the stack window is skipped by the boundary).
                for i in 0..0x20u32 {
                    put32(c, crate::difftest::SP - 0x80 + 4 * i, 0);
                }
            },
        );
    }

    // --- Held: NetConnDisconnect. --------------------------------------------------------------
    // Calls: DirtyRpc_InitRequest, then DirtyRpc_Call with all argument lanes, stack words
    // +0 = 1 and +8 = 0; returns 0.

    v0_pair!(
        old_net_conn_disconnect,
        new_net_conn_disconnect,
        ssx3_ee::s14::f_003f40b8__generated,
        held::a_net_conn_disconnect
    );

    #[test]
    fn net_conn_disconnect_boundary() {
        run(
            old_net_conn_disconnect,
            new_net_conn_disconnect,
            0x003f_40b8,
            24,
            &|c, r, seed| {
                put32(
                    c,
                    GAME_GP + NET_CONN_HANDLE_GP,
                    match seed % 3 {
                        0 => 0u32,
                        1 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                put64(c, CFG_RET64, r64(r));
            },
        );
    }

    // --- Held: NetConnShutdown. ----------------------------------------------------------------
    // Branches: closed (gp+0x1ab0 == 0: no calls, returns whole -1) and open (NetConnDisconnect,
    // DirtyRpc_InitRequest "dest", DirtyRpc_Call, clears gp+0x1ab0, returns 0).

    v0_pair!(
        old_net_conn_shutdown,
        new_net_conn_shutdown,
        ssx3_ee::s14::f_003f4118__generated,
        held::a_net_conn_shutdown
    );

    #[test]
    fn net_conn_shutdown_boundary() {
        run(
            old_net_conn_shutdown,
            new_net_conn_shutdown,
            0x003f_4118,
            40,
            &|c, r, seed| {
                let open = match seed % 3 {
                    0 => 0u32,
                    1 => 1,
                    _ => r.next_u32() | 1,
                };
                put32(c, GAME_GP + NET_CONN_OPEN_GP, open);
                put32(c, GAME_GP + NET_CONN_HANDLE_GP, r.next_u32());
                put64(c, CFG_RET64, r64(r));
            },
        );
    }

    // --- Held: ds_timetosecs. ------------------------------------------------------------------
    // Branches: the bisection's mismatch at each of the six compared struct-tm fields (+0x14,
    // +0x10, +0xc, +8, +4, +0) with both sign directions (diff > 0 shrinking the upper bound and
    // diff <= 0 raising the lower bound), exact convergence (all six fields equal, returning the
    // current midpoint zero-extended) via the target search, and bounds exhaustion returning 0
    // via the two-sign script (diff <= 0 then diff > 0). Event delivery at the back edge is not
    // reached in the 60 Hz fixtures.

    v0_pair!(
        old_ds_timetosecs,
        new_ds_timetosecs,
        ssx3_ee::s14::f_003eb090__generated,
        held::a_ds_timetosecs
    );

    #[test]
    fn ds_timetosecs_boundary() {
        run(
            old_ds_timetosecs,
            new_ds_timetosecs,
            0x003e_b090,
            120,
            &|c, r, seed| {
                for i in 0..6u32 {
                    put32(c, INPUT_TM + 4 * i, r.next_u32());
                }
                put32(c, CFG_DS_INPUT, INPUT_TM);
                put32(c, CFG_DS_CNT, 0);
                let field = (seed % 6) as u32;
                put32(c, CFG_DS_FIELD, field);
                if seed % 4 == 0 {
                    put32(c, CFG_DS_MODE, 0);
                    // sign script: diff <= 0 then diff > 0 exhausts the bounds (returns 0).
                    put32(c, CFG_DS_SIGNS, 0);
                    put32(c, CFG_DS_SIGNS + 4, 1);
                } else {
                    put32(c, CFG_DS_MODE, 1);
                    let target = match seed / 4 % 8 {
                        0 => 0u32,
                        1 => 1,
                        2 => 59,
                        3 => 3600,
                        4 => 86400,
                        5 => 1_000_000,
                        6 => 0x1234_5678,
                        _ => 0x7fff_ffff,
                    };
                    put32(c, CFG_DS_TARGET, target);
                }
                let time = match seed % 5 {
                    0 => sx(INPUT_TM),
                    1 => (0x0000_0002u64 << 32) | INPUT_TM as u64,
                    _ => sx(INPUT_TM),
                };
                c.g[A0][0] = time;
            },
        );
    }
}
