//! libcdvd (`sceCd*`, `libcdvd_*`) as typed Rust, without kernel semaphores, threads or alarms
//! (`docs/plans/single-loop.md`, milestone C3, cluster n1).
//!
//! What the kernel constructs became:
//! - The three command locks (N-command `0x451628`, S-command `0x45162c`, DiskReady `0x451630`):
//!   nothing. Jobs run one at a time and every command ends inside its own call (the HLE answers
//!   the RPC at once and the end function runs inside `sceSifCallRpc`); the "a command is still
//!   running" case is the busy word `0x451634`, which `sceCdSync(1)` checks right after the lock
//!   anyway. The words keep a "created" token (`SEMA_TOKEN`) because `libcdvd_SemaInit` and
//!   `sceCdInit` still use "is -1" as their first-time test.
//! - The callback thread's wake semaphore (`0x451620`): dropped. The callback thread was never
//!   created (`sceCdInitEeCB` only records a token in `0x451614`); where the old code signalled
//!   it, `libcdvd_CallbackCmdHandler` now runs the user callback directly (`[0x5264c0]`, with
//!   its `gp` `[0x5264c4]`, argument `[0x45165c]`) and then clears the busy word, which is what
//!   the thread did. `libcdvd_Exit` does the thread's exit effects itself.
//! - `ReferThreadStatus` of the main thread, `GetThreadId` (main is 1), `ChangeThreadPriority`:
//!   dropped.
//! - `libcdvd_DelayThread`: its alarm and semaphore sleep is time passing for the caller
//!   (`waits::pass_scanlines`, one alarm tick a scanline, delivering what falls due), so the
//!   `sceCdSync`/`sceCdSyncS` waits poll again after it; they halt after a bound of rounds.
//!   `libcdvd_AlarmHandler` signalled that sleep's semaphore; nothing sets the alarm any more
//!   (only `libcdvd_DelayThread` named it), so it is unreachable and halts.
//! - `libcdvd_CallbackThread` (0x4009a8) is an inert thread entry: its body is left as it is.
//!
//! The functions call the guest functions that are still register-level, and also the unit's own
//! peers, through `gcall` by address (so the boundary tests see the same calls as the old
//! bodies, and an installed typed peer is reached through the override table).

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::waits::pass_scanlines;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------
// libcdvd's state (names from the C++ reference `src/seg/seg_2FE810.c`).

/// `libcdvd_debugLevel`: positive prints.
const DEBUG: u32 = 0x0045_1610;
/// `libcdvd_callbackThreadId`: nonzero once `sceCdInitEeCB` ran.
const CB_THREAD: u32 = 0x0045_1614;
/// The S-command latch of `libcdvd_SCmdPreCheck`.
const SCMD_KEEP: u32 = 0x0045_1618;
/// `libcdvd_ncmdKeepCmd`.
const NCMD_KEEP: u32 = 0x0045_161c;
/// `libcdvd_callbackSema` (the callback thread's wake semaphore).
const CB_SEMA: u32 = 0x0045_1620;
/// `libcdvd_setupFlag`.
const SETUP_FLAG: u32 = 0x0045_1624;
/// `_sceCd_ncmd_semid`.
const NCMD_SEMA: u32 = 0x0045_1628;
/// `_sceCd_scmd_semid`.
const SCMD_SEMA: u32 = 0x0045_162c;
/// `libcdvd_diskReadySema`.
const DISK_SEMA: u32 = 0x0045_1630;
/// `libcdvd_busyFlag`: an N-command is running.
const BUSY: u32 = 0x0045_1634;
/// `libcdvd_readOptionFlags`: bit 0 no disk-ready check, bit 1 no write back of the buffer.
const READ_OPTIONS: u32 = 0x0045_1638;
/// `libcdvd_ncmdBindState`.
const NCMD_BIND: u32 = 0x0045_163c;
/// `libcdvd_powerOffHandlerState`.
const POFF_STATE: u32 = 0x0045_1640;
/// `libcdvd_searchFileBindState`.
const SEARCH_BIND: u32 = 0x0045_1644;
/// `libcdvd_diskReadyBindState`.
const DISK_BIND: u32 = 0x0045_1648;
/// `libcdvd_scmdBindState`.
const SCMD_BIND: u32 = 0x0045_164c;
/// `D_00451650`: the init client's bind state.
const INIT_BIND: u32 = 0x0045_1650;
/// `D_00451654`: how often `sceCdInit` ran.
const INIT_COUNT: u32 = 0x0045_1654;
/// `libcdvd_pendingCmd`.
const PENDING: u32 = 0x0045_1658;
/// `libcdvd_finishedCmd`.
const FINISHED: u32 = 0x0045_165c;
/// `_sceCd_ncmdrdata`.
const NCMD_RDATA: u32 = 0x0045_1680;
/// `libcdvd_ncmdSendBuffer`.
const NCMD_SEND: u32 = 0x0045_1700;
/// `D_00452700`: the read fixup block (`ebuf`).
const READ_FIXUP: u32 = 0x0045_2700;
/// `D_004527C0`: the read result word.
const READ_RES: u32 = 0x0045_27c0;
/// `_sceCd_cd_ncmd`: the N-command RPC client.
const NCMD_CLIENT: u32 = 0x0045_27d0;
/// `_sceCd_scmdrdata`.
const SCMD_RDATA: u32 = 0x0045_2800;
/// `libcdvd_scmdSendBuffer`.
const SCMD_SEND: u32 = 0x0045_2c40;
/// `D_00453080`: the DiskReady reply.
const DISK_RDATA: u32 = 0x0045_3080;
/// `_sceCd_cd_scmd`: the S-command RPC client.
const SCMD_CLIENT: u32 = 0x0045_3180;
/// `sceCdMmode`'s RPC function number, send size and receive size (data words).
const MMODE_FNO: u32 = 0x0045_31a8;
const MMODE_SSIZE: u32 = 0x0045_31ac;
const MMODE_RSIZE: u32 = 0x0045_31b0;
/// `libcdvd_userCallback` and the `gp` it runs with.
const USER_CB: u32 = 0x0052_64c0;
const USER_CB_GP: u32 = 0x0052_64c4;
/// `D_005264D4`: cleared when the callback thread exits.
const CB_EXIT_FLAG: u32 = 0x0052_64d4;
/// `libcdvd_initThreadId`.
const INIT_THREAD_ID: u32 = 0x0052_64d8;
/// `libcdvd_callbackThreadParam`: the kernel's thread parameter block (no longer written).
#[allow(dead_code)]
const CB_THREAD_PARAM: u32 = 0x0052_6510;
/// `D_00526540`: the search-file request (name at `+0x24`, self at `+0x124`, argument at `+0x128`).
const SEARCH_BUF: u32 = 0x0052_6540;
/// The search-file reply word.
const SEARCH_RES: u32 = 0x0052_6680;
/// The search-file RPC client.
const SEARCH_CLIENT: u32 = 0x0052_66c0;
/// The disk-ready RPC client and its send word.
const DISK_CLIENT: u32 = 0x0052_6710;
const DISK_SEND: u32 = 0x0052_6750;
/// The init RPC client and its send word.
const INIT_CLIENT: u32 = 0x0052_66e8;
const INIT_SEND: u32 = 0x0052_6740;
/// The TOC buffer (`0x810` bytes).
const TOC_BUF: u32 = 0x0052_6780;

/// What `CreateSema` answered in the old runs and is kept as the "created" marker.
const SEMA_TOKEN: u32 = 0x40;
/// What `CreateThread` answered: the marker in `CB_THREAD` that the callback thread "exists".
const CB_THREAD_TOKEN: u32 = 0x41;
/// `GetThreadId` of the main thread.
const MAIN_THREAD: u32 = 1;

/// A bind that never succeeds halts after this many attempts (the HLE answers at once).
const BIND_TRIES: u32 = 0x1000;

/// The `sceCdSync`/`sceCdSyncS` waits sleep this many alarm ticks (scanlines) between polls.
const SYNC_SLEEP: u32 = 0x3c;
/// How many sleeps a sync wait takes before it halts: about four seconds (a command the drive
/// takes longer for never ends on this machine: the HLE answers the RPC at once).
const SYNC_ROUNDS: u32 = 0x400;

// Guest functions called (all register-level or peers; by address).
const PRINTF: u32 = 0x0042_5c60;
const WRITEBACK: u32 = 0x0042_6358;
#[cfg(test)]
const INIT_RPC: u32 = 0x0042_6408;
const BIND_RPC: u32 = 0x0042_6b48;
const CALL_RPC: u32 = 0x0042_6d18;
const CHECK_STAT: u32 = 0x0042_6f08;
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
#[cfg(test)]
const REMOVE_CMD_HANDLER: u32 = 0x0042_6050;
#[cfg(test)]
const SEMA_INIT: u32 = 0x0040_0c00;
#[cfg(test)]
const NCMD_PRE_CHECK: u32 = 0x0040_11e0;
#[cfg(test)]
const SCMD_PRE_CHECK: u32 = 0x0040_14f8;
#[cfg(test)]
const NCMD_DISK_READY: u32 = 0x0040_1350;
#[cfg(test)]
const CD_SYNC: u32 = 0x0040_13e8;
#[cfg(test)]
const SYNC_S: u32 = 0x0040_1488;
#[cfg(test)]
const DISK_READY_OLD: u32 = 0x0040_19f8;
#[cfg(test)]
const CD_EXIT: u32 = 0x0040_0cb8;
#[cfg(test)]
const DELAY_THREAD: u32 = 0x0040_0838;
#[cfg(test)]
const CALLBACK_CMD: u32 = 0x0040_0908;
#[cfg(test)]
const INSTALL_POFF: u32 = 0x0040_0e30;
const READ_RPC_END: u32 = 0x0040_0b48;
#[cfg(test)]
const LAYER_SEARCH: u32 = 0x0040_0ea8;
const POFF_HANDLER: u32 = 0x0040_0dd8;
const ADD_CMD_HANDLER: u32 = 0x0042_6020;
/// The power-off callback (`sceCdPOffCallback`'s first argument), its `gp`, its argument.
const POFF_CB: u32 = 0x0052_64c8;
const POFF_CB_GP: u32 = 0x0052_64cc;
const POFF_CB_ARG: u32 = 0x0052_64d0;

// ---------------------------------------------------------------------------
// Helpers.

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The uncached alias of a cached address (how libcdvd reads the RPC replies).
fn uc(a: u32) -> u32 {
    a | 0x2000_0000
}

/// A halt: the machine stops with a message; the caller returns at once.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

/// `if (libcdvd_debugLevel > 0) scePrintf(fmt, a1, a2)`.
fn say(c: &mut Cpu, fmt: u32, a1: u32, a2: u32) -> R<()> {
    if (rd(c, DEBUG) as i32) > 0 {
        gcall(c, PRINTF, [fmt, a1, a2])?;
    }
    Ok(())
}

/// `sceSifWriteBackDCache(addr, size)`.
fn write_back(c: &mut Cpu, addr: u32, size: u32) -> R<()> {
    gcall(c, WRITEBACK, [addr, size])?;
    Ok(())
}

/// The arguments of `sceSifCallRpc` (the ninth, `end_param`, travels on the stack).
#[derive(Default)]
struct Rpc {
    client: u32,
    fno: u32,
    mode: u32,
    send: u32,
    ssize: u32,
    recv: u32,
    rsize: u32,
    end: u32,
    end_param: u32,
}

/// `sceSifCallRpc(...)`: eight register arguments and the ninth at the callee's `sp[0]`.
fn call_rpc(c: &mut Cpu, r: Rpc) -> R<i32> {
    let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
    let vals = [
        r.client, r.fno, r.mode, r.send, r.ssize, r.recv, r.rsize, r.end,
    ];
    for (reg, v) in regs.into_iter().zip(vals) {
        c.g[reg][0] = sx(v);
    }
    lend(c, 0x10, |c, at| {
        c.sw(at, r.end_param as u64);
        call_ptr(c, CALL_RPC, JOB_RA)
    })?;
    Ok(c.g[V0][0] as u32 as i32)
}

/// `sceSifBindRpc(client, id, 0)` until the server answered (`client+0x24` nonzero); a failed
/// bind runs `on_fail(result)`. The old delay loops are gone: the HLE answers at once.
fn bind_until_served(
    c: &mut Cpu,
    client: u32,
    id: u32,
    on_fail: impl Fn(&mut Cpu, i32) -> R<()>,
) -> R<()> {
    for _ in 0..BIND_TRIES {
        let r = gcall(c, BIND_RPC, [client, id, 0])? as i32;
        if r < 0 {
            on_fail(c, r)?;
        } else if rd(c, client + 0x24) != 0 {
            return Ok(());
        }
    }
    Err(halt(c, "libcdvd: the RPC server never answered the bind"))
}

/// `n` bytes from `src` to `dst` (the source is read in full before it is written).
fn copy(c: &mut Cpu, src: u32, dst: u32, n: u32) {
    let bytes: Vec<u64> = (0..n).map(|i| c.lbu(src.wrapping_add(i))).collect();
    for (i, b) in bytes.into_iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), b);
    }
}

// ---------------------------------------------------------------------------
// The functions.

/// `libcdvd_SemaInit()` (0x400c00, `libcdvd_createSemas`): the first time any of the three locks
/// is -1, "create" them (and the callback wake semaphore) and clear the busy word. Nothing is
/// created; the words get the `SEMA_TOKEN`.
pub fn sema_init(c: &mut Cpu) {
    let unset = [NCMD_SEMA, SCMD_SEMA, DISK_SEMA]
        .into_iter()
        .any(|a| rd(c, a) == u32::MAX);
    if unset {
        for a in [NCMD_SEMA, SCMD_SEMA, DISK_SEMA, CB_SEMA] {
            wr(c, a, SEMA_TOKEN);
        }
        wr(c, BUSY, 0);
    }
}

/// `sceCdInitEeCB(prio, stack, size)` (0x400a78): 1 the first time (the callback thread
/// "starts": no thread is created, the word only records that it exists), 0 afterwards.
pub fn init_ee_cb(c: &mut Cpu) -> u32 {
    if rd(c, CB_THREAD) != 0 {
        return 0;
    }
    wr(c, INIT_THREAD_ID, MAIN_THREAD);
    wr(c, CB_THREAD, CB_THREAD_TOKEN);
    1
}

/// `libcdvd_CallbackCmdHandler(&cmd)` (0x400908, `libcdvd_finishNcmd`): the N-command is done.
/// Command `0xb` only clears the pending state; any other releases the command (nothing now),
/// runs the user callback `[0x5264c0]` (when the callback thread exists and the finished code is
/// nonzero) with its `gp` and the finished code, and clears the busy word.
pub fn callback_cmd_handler(c: &mut Cpu, cmd: u32) -> R<()> {
    let code = rd(c, cmd);
    wr(c, PENDING, code);
    let pending = rd(c, PENDING);
    wr(c, FINISHED, pending);
    if rd(c, PENDING) == 0xb {
        wr(c, PENDING, 0);
        wr(c, BUSY, 0);
        return Ok(());
    }
    let callback = rd(c, USER_CB);
    if rd(c, CB_THREAD) != 0 && callback != 0 {
        let finished = rd(c, FINISHED);
        if finished != 0 {
            let gp = c.g[GP][0];
            c.g[GP][0] = sx(rd(c, USER_CB_GP));
            gcall(c, callback, [finished])?;
            c.g[GP][0] = gp;
        }
    }
    wr(c, BUSY, 0);
    wr(c, PENDING, 0);
    Ok(())
}

/// `sceCdCallback(cb)` (0x4008a0): install the user callback with the caller's `gp`; 0 while an
/// N-command is busy, else the previous callback.
pub fn cd_callback(c: &mut Cpu, cb: u32, gp: u32) -> R<u32> {
    if call_cd_sync(c, 1)? != 0 {
        return Ok(0);
    }
    let was_enabled = gcall(c, DINTR, [])?;
    let old = rd(c, USER_CB);
    wr(c, USER_CB, cb);
    wr(c, USER_CB_GP, gp);
    if was_enabled != 0 {
        gcall(c, EINTR, [])?;
    }
    Ok(old)
}

/// `libcdvd_Exit()` (0x400cb8, `libcdvd_shutdown`): the callback thread (if there is one) exits
/// (its exit path clears the busy and pending words, its id and `0x5264d4`), the power-off SIF
/// command handler `0x80000012` is removed with interrupts off.
pub fn exit(c: &mut Cpu) -> R<()> {
    if rd(c, CB_THREAD) != 0 {
        wr(c, BUSY, 0);
        wr(c, PENDING, 0);
        wr(c, CB_THREAD, 0);
        wr(c, CB_EXIT_FLAG, 0);
    }
    let was_enabled = gcall(c, DINTR, [])?;
    crate::sif::call_sce_sif_remove_cmd_handler_a(c, 0x8000_0012)?;
    if was_enabled != 0 {
        gcall(c, EINTR, [])?;
    }
    Ok(())
}

/// `libcdvd_ReadRpcEndCallback(block)` (0x400b48, `libcdvd_onReadDone`): the read's end function:
/// patch the unaligned head and tail bytes (`n0` bytes from `+0x10` to `*(+8)`, `n1` bytes from
/// `+0x50` to `*(+0xc)`, each through the uncached and the cached address), then finish the
/// command (`&pending`).
pub fn read_rpc_end_callback(c: &mut Cpu, block: u32) -> R<()> {
    let blk = uc(block);
    if (rd(c, blk) as i32) > 0 {
        let dst = rd(c, blk + 8);
        let mut i = 0u32;
        loop {
            let b = c.lbu(blk + 0x10 + i);
            c.sb(uc(dst).wrapping_add(i), b);
            c.sb(dst.wrapping_add(i), b);
            i += 1;
            if (i as i32) >= (rd(c, blk) as i32) {
                break;
            }
        }
    }
    if (rd(c, blk + 4) as i32) > 0 {
        let dst = rd(c, blk + 0xc);
        let mut i = 0u32;
        loop {
            let b = c.lbu(blk + 0x50 + i);
            c.sb(uc(dst).wrapping_add(i), b);
            c.sb(dst.wrapping_add(i), b);
            i += 1;
            if (i as i32) >= (rd(c, blk + 4) as i32) {
                break;
            }
        }
    }
    call_callback_cmd_handler(c, PENDING)?;
    Ok(())
}

/// `sceCdSync(mode)` (0x4013e8): is the N-command idle (busy word clear and no RPC pending on the
/// N client)? Mode 0 waits for it (a delay of 60 ticks per round: `libcdvd_DelayThread`, time
/// passing; it halts after [`SYNC_ROUNDS`] delays), else 1 while busy and 0 when idle.
pub fn cd_sync(c: &mut Cpu, mode: u32) -> R<u32> {
    if mode == 0 {
        say(c, 0x0049_7ab8, 0, 0)?;
        for _ in 0..SYNC_ROUNDS {
            if rd(c, BUSY) != 0 || gcall(c, CHECK_STAT, [NCMD_CLIENT])? != 0 {
                call_delay_thread(c, SYNC_SLEEP)?;
            } else {
                return Ok(0);
            }
        }
        return Err(halt(c, "sceCdSync: the N-command does not end"));
    }
    if rd(c, BUSY) != 0 {
        return Ok(1);
    }
    Ok((gcall(c, CHECK_STAT, [NCMD_CLIENT])? != 0) as u32)
}

/// `sceCdSyncS(mode)` (0x401488): the same for the S-command client; mode 0 waits (and returns
/// 0; it halts after [`SYNC_ROUNDS`] delays), else the client's status word.
pub fn cd_sync_s(c: &mut Cpu, mode: u32) -> R<u32> {
    if mode == 0 {
        say(c, 0x0049_7ac8, 0, 0)?;
        for _ in 0..SYNC_ROUNDS {
            if gcall(c, CHECK_STAT, [SCMD_CLIENT])? == 0 {
                return Ok(0);
            }
            call_delay_thread(c, SYNC_SLEEP)?;
        }
        return Err(halt(c, "sceCdSyncS: the S-command does not end"));
    }
    gcall(c, CHECK_STAT, [SCMD_CLIENT])
}

/// `libcdvd_NCmdPreCheck(cmd)` (0x4011e0, `_sceCd_ncmd_prechk`): latch `cmd`, make sure no
/// N-command is busy, set up the SIF RPC library and bind the N client (id `0x80000595`) once.
/// 1 when the client is ready, 0 when a command is still running.
pub fn ncmd_pre_check(c: &mut Cpu, cmd: u32) -> R<u32> {
    call_sema_init(c)?;
    wr(c, NCMD_KEEP, cmd);
    if call_cd_sync(c, 1)? != 0 {
        return Ok(0);
    }
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    if (rd(c, NCMD_BIND) as i32) >= 0 {
        return Ok(1);
    }
    bind_until_served(c, NCMD_CLIENT, 0x8000_0595, |c, _| {
        say(c, 0x0049_7aa0, 0, 0)
    })?;
    wr(c, NCMD_BIND, 0);
    Ok(1)
}

/// `libcdvd_SCmdPreCheck(cmd)` (0x4014f8, `_sceCd_scmd_prechk`): the same for the S-command
/// client (id `0x80000593`, latch `0x451618`, `sceCdSyncS(1)`).
pub fn scmd_pre_check(c: &mut Cpu, cmd: u32) -> R<u32> {
    call_sema_init(c)?;
    wr(c, SCMD_KEEP, cmd);
    if call_cd_sync_s(c, 1)? != 0 {
        return Ok(0);
    }
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    if (rd(c, SCMD_BIND) as i32) >= 0 {
        return Ok(1);
    }
    bind_until_served(c, SCMD_CLIENT, 0x8000_0593, |c, _| {
        say(c, 0x0049_7b00, 0, 0)
    })?;
    wr(c, SCMD_BIND, 0);
    Ok(1)
}

/// The N-command precheck as a guest call (the unit's own peer).
fn ncmd_check(c: &mut Cpu, cmd: u32) -> R<u32> {
    call_ncmd_pre_check(c, cmd)
}

/// The S-command precheck as a guest call.
fn scmd_check(c: &mut Cpu, cmd: u32) -> R<u32> {
    call_scmd_pre_check(c, cmd)
}

/// `libcdvd_NCmdDiskReady()` (0x401350, `sceCdNcmdDiskReady`): the N-command disk-ready probe
/// (RPC function 14); the reply word, 0 when the precheck or the RPC fails.
pub fn ncmd_disk_ready(c: &mut Cpu) -> R<u32> {
    if ncmd_check(c, 2)? == 0 {
        return Ok(0);
    }
    let r = call_rpc(
        c,
        Rpc {
            client: NCMD_CLIENT,
            fno: 14,
            recv: NCMD_RDATA,
            rsize: 4,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(0);
    }
    Ok(rd(c, uc(NCMD_RDATA)))
}

/// An S-command with a reply word: `precheck(cmd)`, `sceSifCallRpc` on the S client with `send`
/// (buffer, size; `0, 0` for none), `rsize` reply bytes into `0x452800`. The reply word `0`, or
/// `fail` when the precheck or the RPC fails.
fn scmd_word(c: &mut Cpu, cmd: u32, fno: u32, send: (u32, u32), rsize: u32, fail: u32) -> R<u32> {
    if scmd_check(c, cmd)? == 0 {
        return Ok(fail);
    }
    let r = call_rpc(
        c,
        Rpc {
            client: SCMD_CLIENT,
            fno,
            send: send.0,
            ssize: send.1,
            recv: SCMD_RDATA,
            rsize,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(fail);
    }
    Ok(rd(c, uc(SCMD_RDATA)))
}

/// `sceCdGetDiskType()` (0x402268): the disk type (S-command 1, function 3); 0 on failure.
pub fn cd_get_disk_type(c: &mut Cpu) -> R<u32> {
    scmd_word(c, 1, 3, (0, 0), 4, 0)
}

/// `sceCdGetError()` (0x402300): the last drive error (S-command 3, function 4); -1 on failure.
pub fn cd_get_error(c: &mut Cpu) -> R<u32> {
    scmd_word(c, 3, 4, (0, 0), 4, u32::MAX)
}

/// `sceCdPowerOff(&out)` (0x402398): S-command 0x21 (function 0x21); reply word 1 goes to `*out`,
/// word 0 is the result; 0 on failure.
pub fn cd_power_off(c: &mut Cpu, out: u32) -> R<u32> {
    if scmd_check(c, 0x21)? == 0 {
        return Ok(0);
    }
    let r = call_rpc(
        c,
        Rpc {
            client: SCMD_CLIENT,
            fno: 0x21,
            recv: SCMD_RDATA,
            rsize: 8,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(0);
    }
    let v = rd(c, uc(SCMD_RDATA + 4));
    wr(c, out, v);
    Ok(rd(c, uc(SCMD_RDATA)))
}

/// `sceCdMmode(media)` (0x402450): S-command 0x22; the function number and the sizes come from
/// the data words `0x4531a8..0x4531b0`; the reply word, 0 on failure.
pub fn cd_mmode(c: &mut Cpu, media: u32) -> R<u32> {
    if scmd_check(c, 0x22)? == 0 {
        return Ok(0);
    }
    wr(c, SCMD_SEND, media);
    write_back(c, SCMD_SEND, 4)?;
    let ssize = rd(c, MMODE_SSIZE);
    let rsize = rd(c, MMODE_RSIZE);
    let fno = rd(c, MMODE_FNO);
    let r = call_rpc(
        c,
        Rpc {
            client: SCMD_CLIENT,
            fno,
            send: SCMD_SEND,
            ssize,
            recv: SCMD_RDATA,
            rsize,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(0);
    }
    Ok(rd(c, uc(SCMD_RDATA)))
}

/// `sceCdTrayReq(request, &out)` (0x402618): S-command 0x1a (function 5); reply word 1 goes to
/// `*out` when `out` is set, word 0 is the result; -1 on failure.
pub fn cd_tray_req(c: &mut Cpu, request: u32, out: u32) -> R<u32> {
    if scmd_check(c, 0x1a)? == 0 {
        return Ok(u32::MAX);
    }
    wr(c, SCMD_SEND, request);
    write_back(c, SCMD_SEND, 4)?;
    let r = call_rpc(
        c,
        Rpc {
            client: SCMD_CLIENT,
            fno: 5,
            send: SCMD_SEND,
            ssize: 4,
            recv: SCMD_RDATA,
            rsize: 8,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(u32::MAX);
    }
    if out != 0 {
        let v = rd(c, uc(SCMD_RDATA + 4));
        wr(c, out, v);
    }
    Ok(rd(c, uc(SCMD_RDATA)))
}

/// `sceCdReadClock(&clock)` (0x402520): S-command 0xf (function 1); the 8 clock bytes at reply
/// `+4` go to `*clock`, word 0 is the result; 0 on failure.
pub fn cd_read_clock(c: &mut Cpu, clock: u32) -> R<u32> {
    if scmd_check(c, 0xf)? == 0 {
        return Ok(0);
    }
    say(c, 0x0049_7bd8, 0, 0)?;
    let r = call_rpc(
        c,
        Rpc {
            client: SCMD_CLIENT,
            fno: 1,
            recv: SCMD_RDATA,
            rsize: 0x10,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(0);
    }
    copy(c, uc(SCMD_RDATA + 4), clock, 8);
    say(c, 0x0049_7bf8, 0, 0)?;
    Ok(rd(c, uc(SCMD_RDATA)))
}

/// `sceCdGetToc(&toc)` (0x401fd8): N-command 8 (function 4) into the TOC buffer; the first
/// `0x400` bytes (`0x810` when the reply's second word is nonzero) are copied to `*toc`; the
/// reply's first word is the result; 0 on failure.
pub fn cd_get_toc(c: &mut Cpu, toc: u32) -> R<u32> {
    if ncmd_check(c, 8)? == 0 {
        return Ok(0);
    }
    wr(c, NCMD_SEND, TOC_BUF);
    write_back(c, TOC_BUF, 0x810)?;
    write_back(c, NCMD_SEND, 0xc)?;
    wr(c, PENDING, 3);
    let r = call_rpc(
        c,
        Rpc {
            client: NCMD_CLIENT,
            fno: 4,
            send: NCMD_SEND,
            ssize: 0xc,
            recv: NCMD_RDATA,
            rsize: 8,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        wr(c, PENDING, 0);
        return Ok(0);
    }
    let long = rd(c, NCMD_RDATA + 4) != 0;
    wr(c, PENDING, 0);
    let result = rd(c, NCMD_RDATA);
    copy(c, uc(TOC_BUF), toc, if long { 0x810 } else { 0x400 });
    Ok(result)
}

/// `sceCdRead(lsn, sectors, buf, mode)` (0x401df8): unless `readOptionFlags & 1`, the drive must
/// be ready (`libcdvd_NCmdDiskReady() != 6`); then the N-command precheck (4), the request is
/// latched in `0x451700` (the transfer size follows the data pattern `mode[2]`: 1 is 2328 bytes
/// per sector, 2 is 2340, else 2048), the buffers are written back and the read RPC (function 1,
/// end function `libcdvd_ReadRpcEndCallback` with the fixup block) is issued with the command
/// pending and busy. 1 when issued, 0 when a check or the RPC fails.
pub fn cd_read(c: &mut Cpu, lsn: u32, sectors: u32, buf: u32, mode: u32) -> R<u32> {
    if rd(c, READ_OPTIONS) & 1 == 0 && call_ncmd_disk_ready(c)? == 6 {
        return Ok(0);
    }
    if ncmd_check(c, 4)? == 0 {
        return Ok(0);
    }
    let cmd = NCMD_SEND;
    wr(c, cmd, lsn);
    wr(c, cmd + 4, sectors);
    wr(c, cmd + 8, buf);
    for i in 0..3 {
        let b = c.lbu(mode + i);
        c.sb(cmd + 0xc + i, b);
    }
    wr(c, cmd + 0x10, READ_FIXUP);
    wr(c, cmd + 0x14, READ_RES);
    let size = match c.lbu(mode + 2) as u32 {
        1 => sectors.wrapping_mul(2328),
        2 => sectors.wrapping_mul(2340),
        _ => sectors << 11,
    };
    wr(c, READ_RES, 0);
    if rd(c, READ_OPTIONS) & 2 == 0 {
        write_back(c, buf, size)?;
    }
    write_back(c, READ_FIXUP, 0x90)?;
    write_back(c, cmd, 0x18)?;
    write_back(c, READ_RES, 4)?;
    say(c, 0x0049_7bb0, 0, 0)?;
    wr(c, PENDING, 1);
    wr(c, BUSY, 1);
    let r = call_rpc(
        c,
        Rpc {
            client: NCMD_CLIENT,
            fno: 1,
            mode: 1,
            send: cmd,
            ssize: 0x18,
            end: READ_RPC_END,
            end_param: READ_FIXUP,
            ..Rpc::default()
        },
    )?;
    if r >= 0 {
        say(c, 0x0049_7bc8, 0, 0)?;
        return Ok(1);
    }
    wr(c, PENDING, 0);
    wr(c, BUSY, 0);
    Ok(0)
}

/// `sceCdLayerSearchFile(&file, name, layer)` (0x400ea8, `libcdvd_searchFileRpc`): copy `name`
/// (up to 256 bytes, the last forced to 0 when it fills the window) into the search request,
/// send it (function 0, 300 bytes) and copy the 36-byte reply to `*file`; the reply word is the
/// result; 0 when a check or the RPC fails.
pub fn cd_layer_search_file(c: &mut Cpu, file: u32, name: u32, layer: u32) -> R<u32> {
    call_sema_init(c)?;
    wr(c, NCMD_KEEP, 1);
    if call_cd_sync(c, 1)? != 0 {
        return Ok(0);
    }
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    if (rd(c, SEARCH_BIND) as i32) < 0 {
        bind_until_served(c, SEARCH_CLIENT, 0x8000_0597, |c, _| {
            say(c, 0x0049_7a08, 0, 0)
        })?;
        wr(c, SEARCH_BIND, 0);
    }
    let dst = SEARCH_BUF + 0x24;
    let first = c.lbu(name);
    c.sb(dst, first);
    let mut n = 0u32;
    if first as u8 != 0 {
        n = 1;
        while n < 256 {
            let b = c.lbu(name + n);
            c.sb(dst + n, b);
            if b as u8 == 0 {
                break;
            }
            n += 1;
        }
    }
    if n == 256 {
        c.sb(SEARCH_BUF + 0x123, 0);
    }
    say(c, 0x0049_7a28, SEARCH_BUF + 0x24, 0)?;
    wr(c, SEARCH_BUF + 0x128, layer);
    wr(c, SEARCH_BUF + 0x124, SEARCH_BUF);
    write_back(c, SEARCH_BUF, 300)?;
    let r = call_rpc(
        c,
        Rpc {
            client: SEARCH_CLIENT,
            send: SEARCH_BUF,
            ssize: 300,
            recv: SEARCH_RES,
            rsize: 4,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(0);
    }
    copy(c, uc(SEARCH_BUF), file, 0x24);
    if (rd(c, DEBUG) as i32) > 0 {
        gcall(c, PRINTF, [0x0049_7a40, file + 8])?;
    }
    if (rd(c, DEBUG) as i32) > 0 {
        let a1 = rd(c, file + 4);
        gcall(c, PRINTF, [0x0049_7a50, a1])?;
    }
    if (rd(c, DEBUG) as i32) > 0 {
        let a1 = rd(c, file);
        gcall(c, PRINTF, [0x0049_7a60, a1])?;
    }
    Ok(rd(c, uc(SEARCH_RES)))
}

/// The "not ready" result of the disk-ready functions: -1 for mode 8, else 6.
fn not_ready(mode: u32) -> u32 {
    if mode == 8 { u32::MAX } else { 6 }
}

/// `libcdvd_DiskReadyOld(mode)` (0x4019f8, `libcdvd_oldDiskReady`): the older disk-ready path on
/// the S client: `sceCdSyncS(1)` must be idle (else 6, or -1 for mode 8), bind the disk-ready
/// client (id `0x8000059a`) once, send `mode` (function 0) and return the reply word.
pub fn disk_ready_old(c: &mut Cpu, mode: u32) -> R<u32> {
    say(c, 0x0049_7b48, 0, 0)?;
    call_sema_init(c)?;
    if call_cd_sync_s(c, 1)? != 0 {
        return Ok(not_ready(mode));
    }
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    if (rd(c, DISK_BIND) as i32) < 0 {
        bind_until_served(c, DISK_CLIENT, 0x8000_059a, |c, _| {
            say(c, 0x0049_7b60, 0, 0)
        })?;
        wr(c, DISK_BIND, 0);
    }
    wr(c, DISK_SEND, mode);
    write_back(c, DISK_SEND, 4)?;
    let r = call_rpc(
        c,
        Rpc {
            client: DISK_CLIENT,
            send: DISK_SEND,
            ssize: 4,
            recv: SCMD_RDATA,
            rsize: 4,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(not_ready(mode));
    }
    say(c, 0x0049_7b80, 0, 0)?;
    Ok(rd(c, uc(SCMD_RDATA)))
}

/// `sceCdDiskReady(mode)` (0x401bf0): the disk-ready probe (client id `0x8000059c`, reply in
/// `0x453080`); after 17 binds the server did not answer it falls back to `DiskReadyOld`.
pub fn cd_disk_ready(c: &mut Cpu, mode: u32) -> R<u32> {
    say(c, 0x0049_7b98, 0, 0)?;
    call_sema_init(c)?;
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    if (rd(c, DISK_BIND) as i32) < 0 {
        let mut unanswered = 0u32;
        let mut tries = 0u32;
        loop {
            tries += 1;
            if tries > BIND_TRIES {
                return Err(halt(c, "libcdvd: the RPC server never answered the bind"));
            }
            let r = gcall(c, BIND_RPC, [DISK_CLIENT, 0x8000_059c, 0])? as i32;
            if r < 0 {
                say(c, 0x0049_7b60, 0, 0)?;
                continue;
            }
            if rd(c, DISK_CLIENT + 0x24) != 0 {
                wr(c, DISK_BIND, 0);
                break;
            }
            if unanswered >= 17 {
                return call_disk_ready_old(c, mode);
            }
            unanswered += 1;
        }
    }
    wr(c, DISK_SEND, mode);
    write_back(c, DISK_SEND, 4)?;
    let r = call_rpc(
        c,
        Rpc {
            client: DISK_CLIENT,
            send: DISK_SEND,
            ssize: 4,
            recv: DISK_RDATA,
            rsize: 4,
            ..Rpc::default()
        },
    )?;
    if r < 0 {
        return Ok(not_ready(mode));
    }
    say(c, 0x0049_7b80, 0, 0)?;
    Ok(rd(c, uc(DISK_RDATA)))
}

/// `sceCdInit(mode)` (0x401718): sync, set up the SIF RPC library, reset the bind states, bind
/// the init client (id `0x80000592`), send `mode` and read the drive's status words: status
/// `0xff` is fine, `0xfe` turns the debug prints on, else an old drive (version words below
/// `0x200`) answers 2; otherwise 1. Mode 5 shuts libcdvd down (`libcdvd_Exit`, the three
/// semaphore words back to -1), any other mode brings the semaphores and the power-off handler
/// up. 0 when the sync or the RPC fails.
pub fn cd_init(c: &mut Cpu, mode: i64) -> R<u32> {
    if call_cd_sync_s(c, 1)? != 0 {
        return Ok(0);
    }
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    let count = rd(c, INIT_COUNT).wrapping_add(1);
    wr(c, SETUP_FLAG, 1);
    wr(c, INIT_THREAD_ID, MAIN_THREAD);
    for a in [POFF_STATE, SEARCH_BIND, NCMD_BIND, SCMD_BIND, DISK_BIND] {
        wr(c, a, u32::MAX);
    }
    wr(c, READ_OPTIONS, 0);
    wr(c, INIT_COUNT, count);
    wr(c, INIT_BIND, u32::MAX);
    let mut tries = 0u32;
    loop {
        tries += 1;
        if tries > BIND_TRIES {
            return Err(halt(c, "libcdvd: the RPC server never answered the bind"));
        }
        let r = gcall(c, BIND_RPC, [INIT_CLIENT, 0x8000_0592, 0])? as i32;
        if r < 0 {
            let n = rd(c, INIT_COUNT);
            say(c, 0x0049_7b18, r as u32, n)?;
            continue;
        }
        if rd(c, INIT_CLIENT + 0x24) == 0 {
            continue;
        }
        wr(c, INIT_SEND, mode as u32);
        wr(c, INIT_BIND, 0);
        write_back(c, INIT_SEND, 4)?;
        let r = call_rpc(
            c,
            Rpc {
                client: INIT_CLIENT,
                send: INIT_SEND,
                ssize: 4,
                recv: SCMD_RDATA,
                rsize: 0x10,
                ..Rpc::default()
            },
        )?;
        if r < 0 {
            wr(c, SETUP_FLAG, 0);
            return Ok(0);
        }
        break;
    }
    let mut ret = 1;
    let version1 = rd(c, uc(SCMD_RDATA + 4)) as i32;
    let version2 = rd(c, uc(SCMD_RDATA + 8)) as i32;
    let status = rd(c, uc(SCMD_RDATA + 0xc));
    if status != 0xff {
        if status == 0xfe {
            wr(c, DEBUG, 1);
        } else if version1 / 256 < 2 || version2 / 256 < 2 {
            ret = 2;
        }
    }
    wr(c, SETUP_FLAG, 0);
    if mode == 5 {
        say(c, 0x0049_7b38, 0, 0)?;
        call_exit(c)?;
        for a in [NCMD_SEMA, SCMD_SEMA, CB_SEMA] {
            wr(c, a, u32::MAX);
        }
    } else {
        call_sema_init(c)?;
        call_install_poff_handler(c)?;
    }
    Ok(ret)
}

/// `libcdvd_InstallPOffHandler()` (0x400e30): raise the handler flag, install
/// `libcdvd_POffCmdHandler` as the SIF command handler `0x80000012` with interrupts off (turned
/// back on when they were on), clear the flag, record the handler as installed. Returns 1.
pub fn install_poff_handler(c: &mut Cpu) -> R<u32> {
    wr(c, SETUP_FLAG, 1);
    let was_enabled = gcall(c, DINTR, [])?;
    gcall(c, ADD_CMD_HANDLER, [0x8000_0012, POFF_HANDLER, 0])?;
    if was_enabled != 0 {
        gcall(c, EINTR, [])?;
    }
    wr(c, SETUP_FLAG, 0);
    wr(c, POFF_STATE, 1);
    Ok(1)
}

/// `libcdvd_POffCmdHandler()` (0x400dd8): the power-off SIF command handler. Calls the installed
/// callback (`[0x5264c8]`) with its argument and its `gp`, unless there is none or the install
/// flag is up. No result of its own.
pub fn poff_cmd_handler(c: &mut Cpu) -> R<()> {
    let callback = rd(c, POFF_CB);
    if callback == 0 || rd(c, SETUP_FLAG) != 0 {
        return Ok(());
    }
    let gp = c.g[GP][0];
    c.g[GP][0] = sx(rd(c, POFF_CB_GP));
    let arg = rd(c, POFF_CB_ARG);
    gcall(c, callback, [arg])?;
    c.g[GP][0] = gp;
    Ok(())
}

/// `sceCdPOffCallback(cb, arg)` (0x400d58): install the power-off callback (with the caller's
/// `gp`) and its argument, installing the SIF handler first when `[0x451640]` is negative.
/// Returns the previous callback.
pub fn cd_poff_callback(c: &mut Cpu, cb: u32, arg: u32, gp: u32) -> R<u32> {
    if (rd(c, POFF_STATE) as i32) < 0 {
        call_install_poff_handler(c)?;
    }
    let was_enabled = gcall(c, DINTR, [])?;
    let old = rd(c, POFF_CB);
    wr(c, POFF_CB_ARG, arg);
    wr(c, POFF_CB, cb);
    wr(c, POFF_CB_GP, gp);
    if was_enabled != 0 {
        gcall(c, EINTR, [])?;
    }
    Ok(old)
}

/// `sceCdSearchFile(&file, name)` (0x4011c0): `sceCdLayerSearchFile(file, name, 0)`.
pub fn cd_search_file(c: &mut Cpu, file: u32, name: u32) -> R<u32> {
    call_cd_layer_search_file(c, file, name, 0)
}

// ---------------------------------------------------------------------------
// The register adapters (installed over the old bodies).

/// Run a typed function as a guest function: `ra` survives the calls it makes, the result goes to
/// `v0` (when there is one), `pc` returns to the caller. An unwound call (a halt) ends it at once.
fn run(c: &mut Cpu, f: impl FnOnce(&mut Cpu) -> R<Option<u32>>) {
    let ra = c.g[RA][0];
    if let Ok(v) = f(c) {
        if let Some(v) = v {
            abi::set_ret(c, v);
        }
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_install_poff_handler(c: &mut Cpu) {
    run(c, |c| install_poff_handler(c).map(Some))
}

fn a_poff_cmd_handler(c: &mut Cpu) {
    run(c, |c| poff_cmd_handler(c).map(|_| None))
}

fn a_cd_poff_callback(c: &mut Cpu) {
    let (cb, arg) = (abi::arg(c, 0), abi::arg(c, 1));
    let gp = c.g[GP][0] as u32;
    run(c, |c| cd_poff_callback(c, cb, arg, gp).map(Some))
}

fn a_cd_search_file(c: &mut Cpu) {
    let (file, name) = (abi::arg(c, 0), abi::arg(c, 1));
    run(c, |c| cd_search_file(c, file, name).map(Some))
}

fn a_sema_init(c: &mut Cpu) {
    run(c, |c| {
        sema_init(c);
        Ok(None)
    })
}

fn a_init_ee_cb(c: &mut Cpu) {
    run(c, |c| Ok(Some(init_ee_cb(c))))
}

fn a_callback_cmd_handler(c: &mut Cpu) {
    let cmd = abi::arg(c, 0);
    run(c, |c| callback_cmd_handler(c, cmd).map(|_| None))
}

fn a_cd_callback(c: &mut Cpu) {
    let cb = abi::arg(c, 0);
    let gp = c.g[GP][0] as u32;
    run(c, |c| cd_callback(c, cb, gp).map(Some))
}

fn a_exit(c: &mut Cpu) {
    run(c, |c| exit(c).map(|_| None))
}

fn a_read_rpc_end_callback(c: &mut Cpu) {
    let block = abi::arg(c, 0);
    run(c, |c| read_rpc_end_callback(c, block).map(|_| None))
}

fn a_cd_sync(c: &mut Cpu) {
    let mode = (abi::arg64(c, 0) != 0) as u32;
    run(c, |c| cd_sync(c, mode).map(Some))
}

fn a_cd_sync_s(c: &mut Cpu) {
    let mode = (abi::arg64(c, 0) != 0) as u32;
    run(c, |c| cd_sync_s(c, mode).map(Some))
}

fn a_ncmd_pre_check(c: &mut Cpu) {
    let cmd = abi::arg(c, 0);
    run(c, |c| ncmd_pre_check(c, cmd).map(Some))
}

fn a_scmd_pre_check(c: &mut Cpu) {
    let cmd = abi::arg(c, 0);
    run(c, |c| scmd_pre_check(c, cmd).map(Some))
}

fn a_ncmd_disk_ready(c: &mut Cpu) {
    run(c, |c| ncmd_disk_ready(c).map(Some))
}

fn a_cd_get_disk_type(c: &mut Cpu) {
    run(c, |c| cd_get_disk_type(c).map(Some))
}

fn a_cd_get_error(c: &mut Cpu) {
    run(c, |c| cd_get_error(c).map(Some))
}

fn a_cd_power_off(c: &mut Cpu) {
    let out = abi::arg(c, 0);
    run(c, |c| cd_power_off(c, out).map(Some))
}

fn a_cd_mmode(c: &mut Cpu) {
    let media = abi::arg(c, 0);
    run(c, |c| cd_mmode(c, media).map(Some))
}

fn a_cd_tray_req(c: &mut Cpu) {
    let (request, out) = (abi::arg(c, 0), abi::arg(c, 1));
    run(c, |c| cd_tray_req(c, request, out).map(Some))
}

fn a_cd_read_clock(c: &mut Cpu) {
    let clock = abi::arg(c, 0);
    run(c, |c| cd_read_clock(c, clock).map(Some))
}

fn a_cd_get_toc(c: &mut Cpu) {
    let toc = abi::arg(c, 0);
    run(c, |c| cd_get_toc(c, toc).map(Some))
}

fn a_cd_read(c: &mut Cpu) {
    let (lsn, sectors, buf, mode) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    run(c, |c| cd_read(c, lsn, sectors, buf, mode).map(Some))
}

fn a_cd_layer_search_file(c: &mut Cpu) {
    let (file, name, layer) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    run(c, |c| cd_layer_search_file(c, file, name, layer).map(Some))
}

fn a_disk_ready_old(c: &mut Cpu) {
    let mode = abi::arg(c, 0);
    run(c, |c| disk_ready_old(c, mode).map(Some))
}

fn a_cd_disk_ready(c: &mut Cpu) {
    let mode = abi::arg(c, 0);
    run(c, |c| cd_disk_ready(c, mode).map(Some))
}

fn a_cd_init(c: &mut Cpu) {
    let mode = abi::arg64(c, 0) as i64;
    run(c, |c| cd_init(c, mode).map(Some))
}

/// `void libcdvd_DelayThread(u16 ticks)` (0x400838, `libcdvd_sleepTicks`): sleep `ticks` alarm
/// ticks (H-blanks). The old body created a semaphore, set a kernel alarm whose handler
/// (`libcdvd_AlarmHandler`) signalled it and waited on it; here the time passes for the caller,
/// a scanline a tick, and what falls due on the way is delivered.
pub fn delay_thread(c: &mut Cpu, ticks: u32) {
    pass_scanlines(c, ticks & 0xffff);
}

/// Void: `v0` (the old body's `DeleteSema` answer) is not written.
fn a_delay_thread(c: &mut Cpu) {
    let ticks = abi::arg(c, 0);
    delay_thread(c, ticks);
    abi::ret(c);
}

/// `libcdvd_AlarmHandler` (0x400810, `libcdvd_onDelayAlarm`): the handler of the alarm the old
/// `libcdvd_DelayThread` set. Unreachable: that was the only code that named it, and it sets no
/// alarm any more; reaching it halts.
fn a_alarm_handler(c: &mut Cpu) {
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "libcdvd_AlarmHandler: unreachable (libcdvd_DelayThread sets no alarm)",
    );
}

/// The replacements of this unit: (address, register adapter, name).
///
/// Left as it is: `libcdvd_CallbackThread` (0x4009a8), the inert thread entry (never created; its
/// body goes when the old bodies are deleted).
/// `libcdvd_CallbackThread` (0x4009a8): never started (`sceCdInitEeCB` creates no thread; the
/// callback runs in `libcdvd_CallbackCmdHandler`).
fn a_callback_thread(c: &mut Cpu) {
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "libcdvd_CallbackThread: never started (the callback runs in the handler)",
    );
}

/// libcdvd_DelayThread called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_delay_thread(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_delay_thread)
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
        let ticks = x0;
        delay_thread(c, ticks);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_callback(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004008a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_callback)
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
        let cb = x0;
        let gp = c.g[GP][0] as u32;
        run(c, |c| cd_callback(c, cb, gp).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_CallbackCmdHandler called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_callback_cmd_handler(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_callback_cmd_handler)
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
        let cmd = x0;
        run(c, |c| callback_cmd_handler(c, cmd).map(|_| None))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_SemaInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sema_init(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sema_init)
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
        run(c, |c| {
            sema_init(c);
            Ok(None)
        })
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_Exit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_exit(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400cb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_exit)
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
    (|c: &mut Cpu| run(c, |c| exit(c).map(|_| None)))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdPOffCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_poff_callback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400d58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_poff_callback)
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
        let (cb, arg) = (x0, x1);
        let gp = c.g[GP][0] as u32;
        run(c, |c| cd_poff_callback(c, cb, arg, gp).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_InstallPOffHandler called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_install_poff_handler(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400e30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_install_poff_handler)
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
    (|c: &mut Cpu| run(c, |c| install_poff_handler(c).map(Some)))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdLayerSearchFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_layer_search_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400ea8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_layer_search_file)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (file, name, layer) = (x0, x1, x2);
        run(c, |c| cd_layer_search_file(c, file, name, layer).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_NCmdPreCheck called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ncmd_pre_check(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004011e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ncmd_pre_check)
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
        let cmd = x0;
        run(c, |c| ncmd_pre_check(c, cmd).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_NCmdDiskReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ncmd_disk_ready(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00401350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ncmd_disk_ready)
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
    (|c: &mut Cpu| run(c, |c| ncmd_disk_ready(c).map(Some)))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdSync called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_sync(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004013e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_sync)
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
        let mode = (ssx3_ee_rt::cpu::sx(x0) != 0) as u32;
        run(c, |c| cd_sync(c, mode).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdSyncS called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_sync_s(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00401488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_sync_s)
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
        let mode = (ssx3_ee_rt::cpu::sx(x0) != 0) as u32;
        run(c, |c| cd_sync_s(c, mode).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_SCmdPreCheck called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_scmd_pre_check(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004014f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_scmd_pre_check)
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
        let cmd = x0;
        run(c, |c| scmd_pre_check(c, cmd).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00401718;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_init)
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
        let mode = ssx3_ee_rt::cpu::sx(x0) as i64;
        run(c, |c| cd_init(c, mode).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libcdvd_DiskReadyOld called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_disk_ready_old(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004019f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_disk_ready_old)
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
        let mode = x0;
        run(c, |c| disk_ready_old(c, mode).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdDiskReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_disk_ready(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00401bf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_disk_ready)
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
        let mode = x0;
        run(c, |c| cd_disk_ready(c, mode).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00401df8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_read)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (lsn, sectors, buf, mode) = (x0, x1, x2, x3);
        run(c, |c| cd_read(c, lsn, sectors, buf, mode).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdGetToc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_get_toc(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00401fd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_get_toc)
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
        let toc = x0;
        run(c, |c| cd_get_toc(c, toc).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdGetDiskType called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_get_disk_type(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00402268;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_get_disk_type)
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
    (|c: &mut Cpu| run(c, |c| cd_get_disk_type(c).map(Some)))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdGetError called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_get_error(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00402300;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_get_error)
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
    (|c: &mut Cpu| run(c, |c| cd_get_error(c).map(Some)))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdMmode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cd_mmode(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00402450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cd_mmode)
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
        let media = x0;
        run(c, |c| cd_mmode(c, media).map(Some))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceCdInitEeCB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_ee_cb(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400a78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init_ee_cb)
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
    (|c: &mut Cpu| run(c, |c| Ok(Some(init_ee_cb(c)))))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_09a8, a_callback_thread, "libcdvd_CallbackThread"),
    (
        0x0040_0810,
        a_alarm_handler as GuestFn,
        "libcdvd_AlarmHandler",
    ),
    (0x0040_0838, a_delay_thread, "libcdvd_DelayThread"),
    (0x0040_08a0, a_cd_callback, "sceCdCallback"),
    (
        0x0040_0908,
        a_callback_cmd_handler,
        "libcdvd_CallbackCmdHandler",
    ),
    (0x0040_0a78, a_init_ee_cb, "sceCdInitEeCB"),
    (
        0x0040_0b48,
        a_read_rpc_end_callback,
        "libcdvd_ReadRpcEndCallback",
    ),
    (0x0040_0c00, a_sema_init, "libcdvd_SemaInit"),
    (0x0040_0cb8, a_exit, "libcdvd_Exit"),
    (0x0040_0d58, a_cd_poff_callback, "sceCdPOffCallback"),
    (0x0040_0dd8, a_poff_cmd_handler, "libcdvd_POffCmdHandler"),
    (
        0x0040_0e30,
        a_install_poff_handler,
        "libcdvd_InstallPOffHandler",
    ),
    (0x0040_0ea8, a_cd_layer_search_file, "sceCdLayerSearchFile"),
    (0x0040_11c0, a_cd_search_file, "sceCdSearchFile"),
    (0x0040_11e0, a_ncmd_pre_check, "libcdvd_NCmdPreCheck"),
    (0x0040_1350, a_ncmd_disk_ready, "libcdvd_NCmdDiskReady"),
    (0x0040_13e8, a_cd_sync, "sceCdSync"),
    (0x0040_1488, a_cd_sync_s, "sceCdSyncS"),
    (0x0040_14f8, a_scmd_pre_check, "libcdvd_SCmdPreCheck"),
    (0x0040_1718, a_cd_init, "sceCdInit"),
    (0x0040_19f8, a_disk_ready_old, "libcdvd_DiskReadyOld"),
    (0x0040_1bf0, a_cd_disk_ready, "sceCdDiskReady"),
    (0x0040_1df8, a_cd_read, "sceCdRead"),
    (0x0040_1fd8, a_cd_get_toc, "sceCdGetToc"),
    (0x0040_2268, a_cd_get_disk_type, "sceCdGetDiskType"),
    (0x0040_2300, a_cd_get_error, "sceCdGetError"),
    (0x0040_2398, a_cd_power_off, "sceCdPowerOff"),
    (0x0040_2450, a_cd_mmode, "sceCdMmode"),
    (0x0040_2520, a_cd_read_clock, "sceCdReadClock"),
    (0x0040_2618, a_cd_tray_req, "sceCdTrayReq"),
];

// ---------------------------------------------------------------------------
// Tests.

/// The halts and the plain state functions need no generated code.
#[cfg(test)]
mod halt_tests {
    use super::*;
    use crate::difftest::fresh;

    fn marker(c: &mut Cpu, _: u32, _: &str) {
        c.cop0[0] = 0xdead;
    }

    thread_local! {
        static EVENTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// Each event counts in [`EVENTS`] and is the last one.
    fn counted_event(c: &mut Cpu) -> bool {
        EVENTS.with(|e| e.set(e.get() + 1));
        c.next_event = u64::MAX;
        false
    }

    /// The delay lets `ticks` scanlines pass (the low 16 bits of the argument), delivers the
    /// event that falls due on the way and returns, `v0` untouched. Typed only (hand-computed
    /// times): the old body slept on a kernel alarm the test machine does not have.
    #[test]
    fn delay_thread_lets_time_pass() {
        for (ticks, lines, event_at) in [(3u64, 3u64, None), (0x1_0002, 2, Some(1)), (0, 0, None)] {
            let mut c = fresh();
            EVENTS.with(|e| e.set(0));
            c.hooks.event = counted_event;
            c.next_event = match event_at {
                Some(line) => c.now().cycles() + crate::waits::SCANLINE.times(line).cycles(),
                None => u64::MAX,
            };
            c.pc = 0x0040_0838;
            c.g[RA][0] = 0x0012_3450;
            c.g[V0][0] = 0x77;
            c.g[A0][0] = ticks;
            let start = c.now().cycles();
            a_delay_thread(&mut c);
            assert_eq!(
                c.now().cycles() - start,
                crate::waits::SCANLINE.times(lines).cycles(),
                "ticks {ticks:#x}"
            );
            assert_eq!((c.pc, c.g[V0][0]), (0x0012_3450, 0x77));
            assert_eq!(EVENTS.with(|e| e.get()), event_at.is_some() as u32);
        }
    }

    #[test]
    fn alarm_handler_halts() {
        let mut c = fresh();
        c.hooks.fatal = marker;
        c.pc = 0x0040_0810;
        a_alarm_handler(&mut c);
        assert_eq!(c.cop0[0], 0xdead);
    }

    /// The state words `sema_init` leaves: the created token everywhere and the busy word clear,
    /// only when one of the three locks is -1.
    #[test]
    fn sema_init_creates_once() {
        let mut c = fresh();
        wr(&mut c, NCMD_SEMA, 5);
        wr(&mut c, SCMD_SEMA, 6);
        wr(&mut c, DISK_SEMA, 7);
        wr(&mut c, BUSY, 1);
        sema_init(&mut c);
        assert_eq!(rd(&mut c, NCMD_SEMA), 5);
        assert_eq!(rd(&mut c, BUSY), 1);
        wr(&mut c, SCMD_SEMA, u32::MAX);
        sema_init(&mut c);
        for a in [NCMD_SEMA, SCMD_SEMA, DISK_SEMA, CB_SEMA] {
            assert_eq!(rd(&mut c, a), SEMA_TOKEN);
        }
        assert_eq!(rd(&mut c, BUSY), 0);
    }

    /// `sceCdInitEeCB` records the thread once.
    #[test]
    fn init_ee_cb_runs_once() {
        let mut c = fresh();
        assert_eq!(init_ee_cb(&mut c), 1);
        assert_eq!(rd(&mut c, CB_THREAD), CB_THREAD_TOKEN);
        assert_eq!(init_ee_cb(&mut c), 0);
    }
}

/// The boundary tests: each typed function against the generated body (`f_XXXXXXXX__generated`).
///
/// The callees (the SIF RPC library, `scePrintf`, DIntr/EIntr and the unit's own peers) are stubs
/// in a registered function table and in the override slots the generated bodies call through
/// (process-global: each test runs in a child process). The stubs record the call and answer
/// from the per-test parameters at `CTRL` (`param`), identically for both sides. The kernel
/// calls of the old bodies are mapped by `map` (semaphores, thread ids and cache flushes
/// dropped, the callback thread's work simulated at its wake-up).
///
/// NOTE for the harness (`fakes::boundary_mapped`): the traced calls of the old side include the
/// entries of the kernel stub wrappers the old bodies call directly (`CreateSema`, `SignalSema`,
/// ...); the typed side never makes them, so the mapped run must drop traced entries whose
/// target `stub_name` knows.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{FAKE, Map, boundary_mapped, kernel_map, machine, mix, stub_name};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::funcs::{FnEntry, register_functions};

    /// Child-process switch (the stub table and override slots are process-global).
    const CHILD_ENV: &str = "SSX3_CDVD_CHILD";
    /// Stub controls: call counter (+4), seed word (+12), per-target counters (+0x100..), the
    /// answer parameters (+0x20..).
    const CTRL: u32 = DATA + 0x20_0000;
    /// Where the result of a function is stored so the oracle compares it.
    const RESULT: u32 = DATA + 0x21_0000;
    /// The thread parameter block the old `sceCdInitEeCB` fills for `CreateThread`.
    const SKIP: &[std::ops::Range<u32>] = &[CB_THREAD_PARAM..CB_THREAD_PARAM + 0x20];

    /// Guest functions the bodies call.
    const CALLEES: &[u32] = &[
        PRINTF,
        WRITEBACK,
        INIT_RPC,
        BIND_RPC,
        CALL_RPC,
        CHECK_STAT,
        DINTR,
        EINTR,
        REMOVE_CMD_HANDLER,
        SEMA_INIT,
        NCMD_PRE_CHECK,
        SCMD_PRE_CHECK,
        NCMD_DISK_READY,
        CD_SYNC,
        SYNC_S,
        DISK_READY_OLD,
        CD_EXIT,
        DELAY_THREAD,
        CALLBACK_CMD,
        INSTALL_POFF,
        ADD_CMD_HANDLER,
        LAYER_SEARCH,
    ];

    fn param(c: &mut Cpu, i: u32) -> u32 {
        c.bus.read32(CTRL + 0x20 + 4 * i)
    }

    /// The callee: records the call (unless `enter` is false: the generated entry of a directly
    /// called function recorded it already), answers from the parameters.
    ///
    /// Parameters: 0 CheckStat busy answers, 1 failed binds, 2 binds that leave the server word 0 (at most 2: the old spin loops burn the cycle budget; the 17-attempt fallback of `sceCdDiskReady` cannot be reached),
    /// 3 the RPC fails, 4 DIntr answer, 5 precheck answer, 6 NCmdDiskReady answer, 7 sceCdSync(1)
    /// answer, 8 sceCdSyncS(1) answer, 9 delays before the drive is idle.
    fn answer(c: &mut Cpu, enter: bool) {
        let t = c.pc;
        let ra = c.g[RA][0] as u32;
        if enter {
            ssx3_ee_rt::prof::enter(c, t);
        }
        let n = c.bus.read32(CTRL + 4);
        c.bus.write32(CTRL + 4, n + 1);
        let at = CTRL + 0x100 + ((t >> 2) & 0x3f) * 4;
        let k = c.bus.read32(at);
        c.bus.write32(at, k + 1);
        let seed = c.bus.read32(CTRL + 12) as u64;
        let h = mix(n as u64 ^ seed << 32);
        let a0 = c.g[A0][0] as u32;
        let v0 = match t {
            CHECK_STAT => (k < param(c, 0)) as u64,
            BIND_RPC => {
                if k < param(c, 1) {
                    u64::MAX
                } else {
                    let served = k >= param(c, 2);
                    c.bus
                        .write32(a0 + 0x24, if served { 0x0001_d2c4 } else { 0 });
                    0
                }
            }
            CALL_RPC => {
                if param(c, 3) != 0 {
                    u64::MAX
                } else {
                    0
                }
            }
            DINTR => param(c, 4) as u64,
            NCMD_PRE_CHECK | SCMD_PRE_CHECK => param(c, 5) as u64,
            NCMD_DISK_READY => param(c, 6) as u64,
            CD_SYNC => param(c, 7) as u64,
            SYNC_S => param(c, 8) as u64,
            DELAY_THREAD => {
                if k + 1 >= param(c, 9) {
                    c.bus.write32(BUSY, 0);
                }
                0
            }
            _ => 0x0080_0000 + (h & 0x3fff0),
        };
        c.g[V0][0] = v0;
        c.pc = ra;
    }

    /// The function-table entry of every callee.
    fn stub(c: &mut Cpu) {
        answer(c, true)
    }

    /// The override slot of the directly called functions (their generated entry records the
    /// call).
    fn slot_stub(c: &mut Cpu) {
        answer(c, false)
    }

    macro_rules! slots {
        ($($slot:ident),* $(,)?) => {
            $(ssx3_game_base::ports::set(ssx3_game_base::ports::named(stringify!($slot)), slot_stub);)*
        };
    }

    fn install() {
        static TABLE: std::sync::OnceLock<Vec<FnEntry>> = std::sync::OnceLock::new();
        let t = TABLE.get_or_init(|| {
            let mut v: Vec<FnEntry> = CALLEES
                .iter()
                .map(|&a| FnEntry {
                    start: a,
                    end: a + 4,
                    f: stub,
                })
                .collect();
            v.sort_by_key(|e| e.start);
            v
        });
        register_functions(t);
        slots!(
            OVERRIDE_00425C60,
            OVERRIDE_00426358,
            OVERRIDE_00426408,
            OVERRIDE_00426B48,
            OVERRIDE_00426D18,
            OVERRIDE_00426F08,
            OVERRIDE_0042C078,
            OVERRIDE_0042C0C0,
            OVERRIDE_00426050,
            OVERRIDE_00400C00,
            OVERRIDE_004011E0,
            OVERRIDE_004014F8,
            OVERRIDE_00401350,
            OVERRIDE_004013E8,
            OVERRIDE_00401488,
            OVERRIDE_004019F8,
            OVERRIDE_00400CB8,
            OVERRIDE_00400838,
            OVERRIDE_00400908,
            OVERRIDE_00400E30,
            OVERRIDE_00426020,
            OVERRIDE_00400EA8,
        );
    }

    /// The kernel calls of the old bodies: `kernel_map`, except that the callback thread is never
    /// started, and that waking it (the signal of the callback semaphore) runs its work: the
    /// exit path when `libcdvd_Exit` asked for it (pending -1), else the user callback with the
    /// finished code and then the busy word cleared.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match stub_name(r[0] as u32) {
            Some("StartThread") => Map::Drop(0),
            Some("SignalSema" | "iSignalSema") if r[1] as u32 == c.bus.read32(CB_SEMA) => {
                if c.bus.read32(PENDING) == u32::MAX {
                    for a in [BUSY, PENDING, CB_THREAD, CB_EXIT_FLAG] {
                        c.bus.write32(a, 0);
                    }
                    return Map::Drop(r[1] as u32 as u64);
                }
                let finished = c.bus.read32(FINISHED);
                c.bus.write32(BUSY, 0);
                if finished != 0 {
                    let cb = c.bus.read32(USER_CB) as u64;
                    Map::As([cb, finished as u64, 0, 0, 0, r[5], r[6]])
                } else {
                    Map::Drop(r[1] as u32 as u64)
                }
            }
            _ => kernel_map(c, r),
        }
    }

    fn in_child(name: &str, f: impl FnOnce()) {
        if std::env::var_os(CHILD_ENV).is_some() {
            return f();
        }
        let name = format!(
            "{}::{name}",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    /// The result in `v0` goes to RAM, so the oracle compares it.
    fn keep_result(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// One test: the typed adapter against the generated body, `$seeds` fixtures. `$ret` says
    /// whether the function returns a value to compare.
    macro_rules! typed_test {
        ($test:ident, $old:ident, $typed:ident, $seeds:expr, $setup:ident, $ret:expr) => {
            #[test]
            fn $test() {
                in_child(stringify!($test), || {
                    fn typed(c: &mut Cpu) {
                        $typed(c);
                        if $ret {
                            keep_result(c);
                        }
                    }
                    boundary_mapped(typed, $seeds, &$setup, map, SKIP);
                });
            }
        };
    }

    /// The common fixture: stubs installed, the three locks "created" with distinct ids, the
    /// state words random, the stub answers drawn from the seed.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        install();
        let mut r = machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.bus.write32(CTRL + 12, r.next_u32());
        let p = |r: &mut Rng, n: u32| r.next_u32() % n;
        let params = [
            p(&mut r, 3),
            p(&mut r, 2),
            // Each failed or unanswered bind runs the old body's 0x100000-iteration spin
            // (about 7M cycles; the test budget is 50M): at most two rounds.
            [0, 1, 2][p(&mut r, 3) as usize],
            (p(&mut r, 4) == 0) as u32,
            p(&mut r, 2),
            (p(&mut r, 4) != 0) as u32,
            [6, 0, 2][p(&mut r, 3) as usize],
            (p(&mut r, 3) == 0) as u32,
            (p(&mut r, 3) == 0) as u32,
            1 + p(&mut r, 2),
        ];
        for (i, v) in params.into_iter().enumerate() {
            c.bus.write32(CTRL + 0x20 + 4 * i as u32, v);
        }
        for (a, v) in [
            (NCMD_SEMA, 0x45),
            (SCMD_SEMA, 0x46),
            (DISK_SEMA, 0x47),
            (CB_SEMA, 0x48),
        ] {
            c.bus.write32(a, v);
        }
        c.bus.write32(DEBUG, p(&mut r, 2));
        c.bus
            .write32(CB_THREAD, [0, CB_THREAD_TOKEN][p(&mut r, 2) as usize]);
        c.bus.write32(SETUP_FLAG, 0);
        c.bus.write32(BUSY, (p(&mut r, 3) == 0) as u32);
        c.bus.write32(READ_OPTIONS, p(&mut r, 4));
        for a in [NCMD_BIND, SCMD_BIND, SEARCH_BIND, DISK_BIND] {
            c.bus.write32(a, [0, u32::MAX][p(&mut r, 2) as usize]);
        }
        c.bus.write32(USER_CB, [0, FAKE][p(&mut r, 2) as usize]);
        c.bus.write32(USER_CB_GP, r.next_u32());
        c.bus.write32(PENDING, p(&mut r, 14));
        c.bus.write32(FINISHED, p(&mut r, 14));
        c.bus.write32(INIT_COUNT, p(&mut r, 5));
        fill(c, &mut r, NCMD_RDATA, 8);
        fill(c, &mut r, SCMD_RDATA, 8);
        fill(c, &mut r, DISK_RDATA, 2);
        fill(c, &mut r, SEARCH_RES, 2);
        fill(c, &mut r, SEARCH_BUF, 0x4a);
        fill(c, &mut r, MMODE_FNO, 3);
        fill(c, &mut r, TOC_BUF, 0x204);
        r
    }

    fn arg(c: &mut Cpu, i: usize, v: u32) {
        c.g[A0 + i][0] = sx(v);
    }

    fn s_sema_init(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_0c00);
        if seed % 2 == 1 {
            let which = [NCMD_SEMA, SCMD_SEMA, DISK_SEMA][(seed / 2 % 3) as usize];
            c.bus.write32(which, u32::MAX);
        }
    }

    fn s_init_ee_cb(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_0a78);
        for i in 0..3 {
            arg(c, i, r.next_u32());
        }
    }

    fn s_callback_cmd_handler(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_0908);
        let cmd = DATA + 0x2000;
        c.bus.write32(
            cmd,
            match seed % 4 {
                0 => 0xb,
                1 => 0,
                _ => r.next_u32() % 13,
            },
        );
        arg(c, 0, if seed % 5 == 3 { PENDING } else { cmd });
    }

    fn s_cd_callback(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_08a0);
        arg(c, 0, [0, FAKE, r.next_u32()][(seed % 3) as usize]);
    }

    fn s_exit(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_0cb8);
    }

    fn s_read_rpc_end_callback(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_0b48);
        let block = DATA + 0x6000;
        fill(c, &mut r, block, 0x30);
        let n = |r: &mut Rng, k: u32| match k % 5 {
            0 => 0,
            1 => u32::MAX - 3,
            _ => 1 + r.next_u32() % 12,
        };
        let n0 = n(&mut r, seed);
        let n1 = n(&mut r, seed / 5);
        c.bus.write32(block, n0);
        c.bus.write32(block + 4, n1);
        c.bus.write32(block + 8, DATA + 0x7000);
        c.bus.write32(block + 0xc, DATA + 0x7100);
        arg(c, 0, block);
    }

    fn s_cd_sync(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_13e8);
        arg(c, 0, if seed % 3 == 0 { 0 } else { seed % 4 });
    }

    fn s_cd_sync_s(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_1488);
        arg(c, 0, if seed % 3 == 0 { 0 } else { seed % 4 });
    }

    fn s_pre_check(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        arg(c, 0, r.next_u32() % 40);
    }

    fn s_ncmd_pre_check(c: &mut Cpu, seed: u32) {
        s_pre_check(c, seed, 0x0040_11e0);
    }

    fn s_scmd_pre_check(c: &mut Cpu, seed: u32) {
        s_pre_check(c, seed, 0x0040_14f8);
    }

    fn s_ncmd_disk_ready(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_1350);
    }

    fn s_get_disk_type(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_2268);
    }

    fn s_get_error(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_2300);
    }

    fn s_power_off(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_2398);
        arg(c, 0, DATA + 0x2000);
    }

    fn s_mmode(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_2450);
        arg(c, 0, r.next_u32());
    }

    fn s_tray_req(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_2618);
        arg(c, 0, r.next_u32());
        arg(c, 1, if seed % 2 == 0 { 0 } else { DATA + 0x2000 });
    }

    fn s_read_clock(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_2520);
        arg(c, 0, DATA + 0x2000);
    }

    fn s_get_toc(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_1fd8);
        c.bus.write32(
            NCMD_RDATA + 4,
            if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
        );
        arg(c, 0, DATA + 0x5000);
    }

    fn s_cd_read(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_1df8);
        let mode = DATA + 0x100;
        c.bus.write32(mode, r.next_u32());
        c.bus.write8(mode + 2, (seed % 4) as u8);
        arg(c, 0, r.next_u32());
        arg(c, 1, r.next_u32() % 64);
        arg(c, 2, DATA + 0x4000);
        arg(c, 3, mode);
    }

    fn s_layer_search_file(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_0ea8);
        match seed % 3 {
            0 => c.bus.write8(DATA + 0x200, 0),
            1 => {
                c.bus.write8(DATA + 0x200, b'A');
                c.bus.write8(DATA + 0x201, b'B');
                c.bus.write8(DATA + 0x202, 0);
            }
            _ => {
                for i in 0..0x120 {
                    c.bus.write8(DATA + 0x200 + i, b'B');
                }
            }
        }
        arg(c, 0, DATA + 0x3000);
        arg(c, 1, DATA + 0x200);
        arg(c, 2, seed);
    }

    /// Interrupts on or off (DIntr answer, so the EIntr tail is taken or not), the handler flag,
    /// the installed state (negative: install first), the old callback (empty or set).
    fn s_poff_common(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = base(c, seed, entry);
        c.bus.write32(CTRL + 0x20 + 16, seed % 2);
        c.bus
            .write32(POFF_STATE, [0, u32::MAX, 1][(seed / 2 % 3) as usize]);
        c.bus.write32(POFF_CB, [0, FAKE][(seed / 6 % 2) as usize]);
        c.bus.write32(POFF_CB_GP, r.next_u32());
        c.bus.write32(POFF_CB_ARG, r.next_u32());
        c.g[GP][0] = sx(GAME_GP + 0x40);
        r
    }

    fn s_install_poff_handler(c: &mut Cpu, seed: u32) {
        s_poff_common(c, seed, 0x0040_0e30);
    }

    /// No callback, a callback with the flag up (suppressed), a callback called.
    fn s_poff_cmd_handler(c: &mut Cpu, seed: u32) {
        s_poff_common(c, seed, 0x0040_0dd8);
        match seed % 3 {
            0 => c.bus.write32(POFF_CB, 0),
            1 => {
                c.bus.write32(POFF_CB, FAKE);
                c.bus.write32(SETUP_FLAG, 1);
            }
            _ => {
                c.bus.write32(POFF_CB, FAKE);
                c.bus.write32(SETUP_FLAG, 0);
            }
        }
    }

    fn s_cd_poff_callback(c: &mut Cpu, seed: u32) {
        let mut r = s_poff_common(c, seed, 0x0040_0d58);
        arg(c, 0, [0, FAKE, r.next_u32()][(seed % 3) as usize]);
        arg(c, 1, r.next_u32());
    }

    fn s_search_file(c: &mut Cpu, seed: u32) {
        s_poff_common(c, seed, 0x0040_11c0);
        arg(c, 0, DATA + 0x3000);
        arg(c, 1, DATA + 0x200);
    }

    fn s_disk_ready_old(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_19f8);
        arg(c, 0, if seed % 2 == 0 { 8 } else { seed % 5 });
    }

    fn s_cd_disk_ready(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x0040_1bf0);
        arg(c, 0, if seed % 2 == 0 { 8 } else { seed % 5 });
    }

    fn s_cd_init(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0040_1718);
        let status = match seed % 4 {
            0 => 0xff,
            1 => 0xfe,
            2 => r.next_u32() % 0x300,
            _ => r.next_u32(),
        };
        c.bus.write32(SCMD_RDATA + 0xc, status);
        let v1 = [0x100, 0x200, 0x7ff, r.next_u32()][(seed / 4 % 4) as usize];
        let v2 = [0x1ff, 0x300, r.next_u32(), 0x200][(seed / 16 % 4) as usize];
        c.bus.write32(SCMD_RDATA + 4, v1);
        c.bus.write32(SCMD_RDATA + 8, v2);
        let mode: i32 = [0, 1, 5, 2, -1, 5][(seed % 6) as usize];
        c.g[A0][0] = mode as i64 as u64;
    }

    typed_test!(
        sema_init_typed_matches,
        f_00400c00__generated,
        a_sema_init,
        60,
        s_sema_init,
        false
    );
    typed_test!(
        init_ee_cb_typed_matches,
        f_00400a78__generated,
        a_init_ee_cb,
        60,
        s_init_ee_cb,
        true
    );
    typed_test!(
        callback_cmd_handler_typed_matches,
        f_00400908__generated,
        a_callback_cmd_handler,
        200,
        s_callback_cmd_handler,
        false
    );
    typed_test!(
        cd_callback_typed_matches,
        f_004008a0__generated,
        a_cd_callback,
        120,
        s_cd_callback,
        true
    );
    typed_test!(
        exit_typed_matches,
        f_00400cb8__generated,
        a_exit,
        80,
        s_exit,
        false
    );
    typed_test!(
        read_rpc_end_callback_typed_matches,
        f_00400b48__generated,
        a_read_rpc_end_callback,
        120,
        s_read_rpc_end_callback,
        false
    );
    /// The mode-0 waits of `sceCdSync` and `sceCdSyncS` halt after [`SYNC_ROUNDS`] sleeps of
    /// [`SYNC_SLEEP`] ticks when the command never ends. Typed only: the old bodies slept for
    /// ever (the fixture's busy word and status check never clear).
    #[test]
    fn sync_waits_halt_when_the_command_never_ends() {
        fn halted(c: &mut Cpu, _: u32, _: &str) {
            c.cop0[0] = 0xdead;
        }
        in_child("sync_waits_halt_when_the_command_never_ends", || {
            for (entry, f) in [
                (0x0040_13e8, a_cd_sync as GuestFn),
                (0x0040_1488, a_cd_sync_s as GuestFn),
            ] {
                let mut c = crate::difftest::fresh();
                base(&mut c, 1, entry);
                c.bus.write32(CTRL + 0x20, u32::MAX);
                c.bus.write32(CTRL + 0x20 + 4 * 9, u32::MAX);
                c.bus.write32(BUSY, 1);
                c.bus.write32(DEBUG, 0);
                c.hooks.fatal = halted;
                arg(&mut c, 0, 0);
                f(&mut c);
                let counter = CTRL + 0x100 + ((DELAY_THREAD >> 2) & 0x3f) * 4;
                assert_eq!(c.bus.read32(counter), SYNC_ROUNDS, "{entry:#x}");
                assert_eq!(c.cop0[0], 0xdead, "{entry:#x}");
            }
        });
    }

    typed_test!(
        cd_sync_typed_matches,
        f_004013e8__generated,
        a_cd_sync,
        200,
        s_cd_sync,
        true
    );
    typed_test!(
        cd_sync_s_typed_matches,
        f_00401488__generated,
        a_cd_sync_s,
        200,
        s_cd_sync_s,
        true
    );
    typed_test!(
        ncmd_pre_check_typed_matches,
        f_004011e0__generated,
        a_ncmd_pre_check,
        200,
        s_ncmd_pre_check,
        true
    );
    typed_test!(
        scmd_pre_check_typed_matches,
        f_004014f8__generated,
        a_scmd_pre_check,
        200,
        s_scmd_pre_check,
        true
    );
    typed_test!(
        ncmd_disk_ready_typed_matches,
        f_00401350__generated,
        a_ncmd_disk_ready,
        200,
        s_ncmd_disk_ready,
        true
    );
    typed_test!(
        cd_get_disk_type_typed_matches,
        f_00402268__generated,
        a_cd_get_disk_type,
        160,
        s_get_disk_type,
        true
    );
    typed_test!(
        cd_get_error_typed_matches,
        f_00402300__generated,
        a_cd_get_error,
        160,
        s_get_error,
        true
    );
    typed_test!(
        cd_power_off_typed_matches,
        f_00402398__generated,
        a_cd_power_off,
        160,
        s_power_off,
        true
    );
    typed_test!(
        cd_mmode_typed_matches,
        f_00402450__generated,
        a_cd_mmode,
        160,
        s_mmode,
        true
    );
    typed_test!(
        cd_tray_req_typed_matches,
        f_00402618__generated,
        a_cd_tray_req,
        160,
        s_tray_req,
        true
    );
    typed_test!(
        cd_read_clock_typed_matches,
        f_00402520__generated,
        a_cd_read_clock,
        160,
        s_read_clock,
        true
    );
    typed_test!(
        cd_get_toc_typed_matches,
        f_00401fd8__generated,
        a_cd_get_toc,
        160,
        s_get_toc,
        true
    );
    typed_test!(
        cd_read_typed_matches,
        f_00401df8__generated,
        a_cd_read,
        240,
        s_cd_read,
        true
    );
    typed_test!(
        cd_layer_search_file_typed_matches,
        f_00400ea8__generated,
        a_cd_layer_search_file,
        200,
        s_layer_search_file,
        true
    );
    typed_test!(
        install_poff_handler_typed_matches,
        f_00400e30__generated,
        a_install_poff_handler,
        60,
        s_install_poff_handler,
        true
    );
    typed_test!(
        poff_cmd_handler_typed_matches,
        f_00400dd8__generated,
        a_poff_cmd_handler,
        60,
        s_poff_cmd_handler,
        false
    );
    typed_test!(
        cd_poff_callback_typed_matches,
        f_00400d58__generated,
        a_cd_poff_callback,
        120,
        s_cd_poff_callback,
        true
    );
    typed_test!(
        cd_search_file_typed_matches,
        f_004011c0__generated,
        a_cd_search_file,
        20,
        s_search_file,
        true
    );
    typed_test!(
        disk_ready_old_typed_matches,
        f_004019f8__generated,
        a_disk_ready_old,
        200,
        s_disk_ready_old,
        true
    );
    typed_test!(
        cd_disk_ready_typed_matches,
        f_00401bf0__generated,
        a_cd_disk_ready,
        240,
        s_cd_disk_ready,
        true
    );
    typed_test!(
        cd_init_typed_matches,
        f_00401718__generated,
        a_cd_init,
        240,
        s_cd_init,
        true
    );
}
