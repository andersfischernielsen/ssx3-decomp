//! libmc (`sceMc*`), the memory card RPC client, as native Rust.
//!
//! The old register-level bodies (`ssx3-game/src/game/lib/mc.rs`, `misc.rs` for `sceMcInit`) kept
//! a kernel semaphore (`0x4533c4`) as the "a command is outstanding" lock: every command polled
//! it (`-200` when a second command was issued before `sceMcSync` finished the first), the RPC
//! failure paths and `sceMcSync` signalled it. Here the lock is [`McSync::busy`]. The sleep
//! semaphore (`0x4533c8`) and the alarm of `libmc_DelayThread` only served `sceMcSync`'s wait
//! loop: the delay is time passing for the caller (`waits::pass_scanlines`), and the loop polls
//! again after it, bounded. The alarm's handler (`libmc_DelayAlarmHandler`) is unreachable.
//!
//! Guest RAM that register-level code still reads keeps its address and layout: the client block
//! (`0x5271c0`, `+0x24` is the "bound" word), the command blocks, the receive buffer and the
//! last-function word (`0x4533c0`). The semaphore id words (`0x4533c4`, `0x4533c8`) are no longer
//! written.
//!
//! Calls into register-level code (`sceSifCallRpc`, `strncpy`, ...) and into a function of this
//! unit that the orchestrator installs separately (`sceMcSync` from `sceMcInit`, `sceMcOpen` from
//! `sceMcMkdir`) go through `gcall` by address, so the install table decides what they reach.

use crate::abi;
use crate::call::{Unwound, gcall};
use crate::waits::pass_scanlines;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

/// The command lock: true from a successful `PollSema` of the old code until its `SignalSema`
/// (an RPC that failed to start, a synchronous command's end, `sceMcSync` seeing a command done).
#[derive(Default)]
pub struct McSync {
    pub busy: bool,
}

// ---------------------------------------------------------------------------
// Guest RAM (names after the C++ reference: `libmc_*`).

/// The RPC client block (`libmc_client`); `+0x24` is the bound server word.
pub const CLIENT: u32 = 0x0052_71c0;
const CLIENT_SERVER: u32 = CLIENT + 0x24;
/// `sceMcGetInfo`'s three out pointers, kept for `libmc_onGetInfoDone`.
const GET_INFO_TYPE_OUT: u32 = CLIENT + 0x28;
const GET_INFO_FREE_OUT: u32 = CLIENT + 0x2c;
const GET_INFO_FORMAT_OUT: u32 = CLIENT + 0x30;
/// The short command block (`libmc_cmd`, 0x30 bytes sent).
pub const CMD: u32 = 0x0052_7240;
const CMD_FD: u32 = 0;
const CMD_PORT: u32 = 4;
const CMD_SLOT: u32 = 8;
const CMD_SIZE: u32 = 0xc;
const CMD_OFFSET: u32 = 0x10;
const CMD_ORIGIN: u32 = 0x14;
const CMD_BUFFER: u32 = 0x18;
const CMD_PARAM: u32 = 0x1c;
/// `sceMcWrite`'s inline bytes (the part before the first 16-byte boundary).
const CMD_DATA: u32 = 0x20;
/// The path command block (`libmc_fileCmd`, 0x414 bytes sent).
pub const FILE_CMD: u32 = 0x0052_7270;
const FILE_PORT: u32 = 0;
const FILE_SLOT: u32 = 4;
const FILE_MODE: u32 = 8;
const FILE_COUNT: u32 = 0xc;
const FILE_BUFFER: u32 = 0x10;
const FILE_NAME: u32 = 0x14;
/// The last byte of the name field (always cleared).
const FILE_NAME_END: u32 = 0x413;
/// The directory entry `sceMcSetFileInfo` and `sceMcRename` send (0x40 bytes; the name at +0x20).
const FILE_INFO: u32 = 0x0052_7200;
const FILE_INFO_NAME: u32 = FILE_INFO + 0x20;
/// The RPC reply buffer (`libmc_rpcResult`); word 0 is the result.
pub const RECV: u32 = 0x0052_8780;
/// The reply block of `sceMcRead` and `sceMcGetInfo` (0xc0 bytes, the IOP fixes it up).
const CB_RECV: u32 = 0x0052_76c0;
/// The directory string of `sceMcChdir` (0x400 bytes).
const CHDIR_RECV: u32 = 0x0052_7780;
/// The command number of the outstanding call (0: none), `libmc_pendingCall`.
pub const PENDING: u32 = 0x0045_33c0;

// Code this unit calls (register-level, or typed elsewhere).
const SIF_CALL_RPC: u32 = 0x0042_6d18;
const SIF_CHECK_STAT_RPC: u32 = 0x0042_6f08;
#[cfg(test)]
const SIF_INIT_RPC: u32 = 0x0042_6408;
const SIF_BIND_RPC: u32 = 0x0042_6b48;
const SIF_WRITEBACK_DCACHE: u32 = 0x0042_6358;
const SCE_PRINTF: u32 = 0x0042_5c60;
const STRNCPY: u32 = 0x0041_6ce0;
#[cfg(test)]
const MC_OPEN: u32 = 0x0040_9d10;
#[cfg(test)]
const MC_SYNC: u32 = 0x0040_a360;
/// `libmc_DelayThread` (`libmc_sleepTicks`): `sceMcSync`'s sleep between polls.
#[cfg(test)]
const MC_DELAY_THREAD: u32 = 0x0040_a328;
/// The ticks (scanlines) `sceMcSync` sleeps between polls.
const SYNC_SLEEP: u32 = 60;
/// How many sleeps `sceMcSync` waits before it halts: about four seconds (the SIF RPC layer
/// answers at once, so a command that is still running then never ends).
const SYNC_ROUNDS: u32 = 0x400;
/// `libmc_ReadRpcEndCallback`, `libmc_onGetInfoDone` and `libmc_ChdirCallback`: the RPC end
/// functions (their parameter is the stack argument of `sceSifCallRpc`).
const READ_END: u32 = 0x0040_a000;
const GET_INFO_END: u32 = 0x0040_a440;
const CHDIR_END: u32 = 0x0040_a7d0;
/// "bind error libmc", "libmc: too old release of mcserv.irx" / "mcman.irx", and
/// "sceMcUdCheckNewCard: RPC faild".
const STR_BIND_ERROR: u32 = 0x0049_80f0;
const STR_OLD_MCSERV: u32 = 0x0049_8108;
const STR_OLD_MCMAN: u32 = 0x0049_8130;
const STR_UD_FAILED: u32 = 0x0049_8158;

const E_UNBOUND: i32 = -100;
const E_BUSY: i32 = -200;
const E_BAD_PATH: i32 = -210;

// ---------------------------------------------------------------------------
// Helpers.

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The start of every command that takes the lock: `Some(error)` when the RPC is not bound
/// (`-100`) or a command is still outstanding (`-200`, the old `PollSema` failing); otherwise the
/// lock is taken.
fn take_lock(c: &mut Cpu) -> Option<i32> {
    if rd(c, CLIENT_SERVER) == 0 {
        return Some(E_UNBOUND);
    }
    let s = c.state::<McSync>();
    if s.busy {
        return Some(E_BUSY);
    }
    s.busy = true;
    None
}

fn release_lock(c: &mut Cpu) {
    c.state::<McSync>().busy = false;
}

/// A path argument: non-null and not empty.
fn named(c: &mut Cpu, p: u32) -> bool {
    p != 0 && c.lb(p) != 0
}

/// `strncpy(fileCmd.name, src, 0x3ff)` and the terminating zero.
fn copy_name(c: &mut Cpu, src: u32) -> Result<(), Unwound> {
    gcall(c, STRNCPY, [FILE_CMD + FILE_NAME, src, 0x3ff])?;
    c.sb(FILE_CMD + FILE_NAME_END, 0);
    Ok(())
}

/// `sceSifWriteBackDCache(addr, len)`: no effect on this machine; kept so the call sequence
/// stays the old body's.
fn writeback(c: &mut Cpu, addr: u32, len: u32) -> Result<(), Unwound> {
    gcall(c, SIF_WRITEBACK_DCACHE, [addr, len])?;
    Ok(())
}

/// `sceSifCallRpc(client, fno, mode, cmd, cmd_len, recv, recv_len, end_fn, end_param)`: the
/// fifth to eighth arguments go in t0..t3, the ninth at the stack top of the call.
fn call_rpc(
    c: &mut Cpu,
    fno: u32,
    mode: u32,
    cmd: u32,
    cmd_len: u32,
    recv_len: u32,
    end: Option<(u32, u32)>,
) -> Result<i32, Unwound> {
    let (end_fn, end_param) = end.unwrap_or((0, 0));
    c.g[T0][0] = cmd_len as u64;
    c.g[T1][0] = sx(RECV);
    c.g[T2][0] = recv_len as u64;
    c.g[T3][0] = sx(end_fn);
    lend(c, 0x10, |c, top| -> Result<i32, Unwound> {
        wr(c, top, end_param);
        Ok(gcall(c, SIF_CALL_RPC, [CLIENT, fno, mode, cmd])? as i32)
    })
}

/// Start a command: success records it as the outstanding one, failure gives the lock back.
fn issue(
    c: &mut Cpu,
    fno: u32,
    pending: u32,
    cmd: u32,
    cmd_len: u32,
    end: Option<(u32, u32)>,
) -> Result<i32, Unwound> {
    let r = call_rpc(c, fno, 1, cmd, cmd_len, 4, end)?;
    if r == 0 {
        wr(c, PENDING, pending);
    } else {
        release_lock(c);
    }
    Ok(r)
}

/// Run a typed body as a guest function: `v0` is the result, `ra` is what the register-level
/// caller passed (`gcall` overwrites it). A body that was unwound leaves the machine as it is.
fn adapt(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> Result<i32, Unwound>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        abi::set_ret(c, v as u32);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn halt(c: &mut Cpu, pc: u32, why: &str) -> Unwound {
    (c.hooks.fatal)(c, pc, why);
    Unwound
}

// ---------------------------------------------------------------------------
// Init, End, Sync.

/// `int sceMcInit(void)` (0x409940): wait for the last command, bind the memory card server and
/// check the IRX versions. Returns the server's result word, `rpc - 100` when the call fails,
/// `-120` (old mcserv) or `-121` (old mcman). The lock/sleep semaphores are not created.
/// A bind that fails, or leaves the server unbound, halts (the old code spun forever there).
pub fn sce_mc_init(c: &mut Cpu) -> Result<i32, Unwound> {
    call_sce_mc_sync_a(c, 0, 0, 0)?;
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    if (gcall(c, SIF_BIND_RPC, [CLIENT, 0x8000_0400, 0])? as i32) < 0 {
        gcall(c, SCE_PRINTF, [STR_BIND_ERROR])?;
        return Err(halt(c, 0x0040_9a28, "libmc: bind error, nothing can retry"));
    }
    if rd(c, CLIENT_SERVER) == 0 {
        return Err(halt(
            c,
            0x0040_99e0,
            "libmc: the server is not bound after sceSifBindRpc",
        ));
    }
    let r = call_rpc(c, 0xfe, 0, CMD, 0x30, 0xc, None)?;
    release_lock(c);
    if r < 0 {
        wr(c, CLIENT_SERVER, 0);
        return Ok(r.wrapping_sub(100));
    }
    if (rd(c, RECV + 4) as i32) < 522 {
        gcall(c, SCE_PRINTF, [STR_OLD_MCSERV])?;
        wr(c, CLIENT_SERVER, 0);
        return Ok(-120);
    }
    if (rd(c, RECV + 8) as i32) < 526 {
        gcall(c, SCE_PRINTF, [STR_OLD_MCMAN])?;
        wr(c, CLIENT_SERVER, 0);
        return Ok(-121);
    }
    Ok(rd(c, RECV) as i32)
}

/// `int sceMcEnd(void)` (0x409b10): the semaphores are gone; the lock is free. Returns 1.
pub fn sce_mc_end(c: &mut Cpu) -> Result<i32, Unwound> {
    release_lock(c);
    Ok(1)
}

/// `int sceMcSync(int mode, int *cmd, int *result)` (0x40a360): finish the outstanding command.
/// -1 when none is outstanding. Mode 0 waits for the RPC to end: while the status check reports
/// busy it sleeps 60 ticks (`libmc_DelayThread`, time passing) and checks again; after
/// [`SYNC_ROUNDS`] sleeps it halts. Any other mode checks once and returns 0 while busy. When
/// done: the command number to `*cmd` and the reply word to `*result` (each when non-null), the
/// command cleared, the lock released, 1.
pub fn sce_mc_sync(c: &mut Cpu, mode: u32, cmd_out: u32, result_out: u32) -> Result<i32, Unwound> {
    let pending = rd(c, PENDING);
    if pending == 0 {
        return Ok(-1);
    }
    let status = gcall(c, SIF_CHECK_STAT_RPC, [CLIENT])?;
    let mut done = status == 0;
    if mode == 0 && status != 0 {
        // The old loop checked again before its first sleep.
        let mut sleeps = 0;
        while gcall(c, SIF_CHECK_STAT_RPC, [CLIENT])? != 0 {
            if sleeps == SYNC_ROUNDS {
                return Err(halt(c, 0x0040_a3c8, "sceMcSync: the command does not end"));
            }
            call_libmc_delay_thread_a(c, SYNC_SLEEP)?;
            sleeps += 1;
        }
        done = true;
    }
    if cmd_out != 0 {
        wr(c, cmd_out, pending);
    }
    if !done {
        return Ok(0);
    }
    wr(c, PENDING, 0);
    if result_out != 0 {
        let r = rd(c, RECV);
        wr(c, result_out, r);
    }
    release_lock(c);
    Ok(1)
}

/// `void libmc_DelayThread(u16 ticks)` (0x40a328, `libmc_sleepTicks`): sleep `ticks` alarm
/// ticks (H-blanks), `sceMcSync`'s sleep between polls. The old body set a kernel alarm whose
/// handler (`libmc_DelayAlarmHandler`) signalled the sleep semaphore and waited on it; here the
/// time passes for the caller, a scanline a tick, and what falls due is delivered.
pub fn libmc_delay_thread(c: &mut Cpu, ticks: u32) {
    pass_scanlines(c, ticks & 0xffff);
}

// ---------------------------------------------------------------------------
// Commands with the short block.

/// `int sceMcChangeThreadPriority(int prio)` (0x409b90): command 20.
pub fn sce_mc_change_thread_priority(c: &mut Cpu, prio: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_ORIGIN, prio);
    issue(c, 0x14, 0x14, CMD, 0x30, None)
}

/// `int sceMcGetSlotMax(int port)` (0x409c48): command 21, synchronous; the reply word.
pub fn sce_mc_get_slot_max(c: &mut Cpu, port: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_PORT, port);
    let r = call_rpc(c, 0x15, 0, CMD, 0x30, 4, None)?;
    release_lock(c);
    Ok(if r == 0 { rd(c, RECV) as i32 } else { r })
}

/// `int sceMcClose(int fd)` (0x409e70): command 3.
pub fn sce_mc_close(c: &mut Cpu, fd: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_FD, fd);
    issue(c, 3, 3, CMD, 0x30, None)
}

/// `int sceMcSeek(int fd, int offset, int origin)` (0x409f28): command 4.
pub fn sce_mc_seek(c: &mut Cpu, fd: u32, offset: u32, origin: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_FD, fd);
    wr(c, CMD + CMD_OFFSET, offset);
    wr(c, CMD + CMD_ORIGIN, origin);
    issue(c, 4, 4, CMD, 0x30, None)
}

/// `int sceMcRead(int fd, void *buf, int size)` (0x40a090): command 5; the end function
/// `libmc_ReadRpcEndCallback` gets the reply block.
pub fn sce_mc_read(c: &mut Cpu, fd: u32, buf: u32, size: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_FD, fd);
    wr(c, CMD + CMD_PARAM, CB_RECV);
    wr(c, CMD + CMD_BUFFER, buf);
    wr(c, CMD + CMD_SIZE, size);
    writeback(c, buf, size)?;
    writeback(c, CB_RECV, 0xc0)?;
    issue(c, 5, 5, CMD, 0x30, Some((READ_END, CB_RECV)))
}

/// `int sceMcWrite(int fd, const void *data, int n)` (0x40a1a8): command 6. The bytes before
/// the first 16-byte boundary of `data` (all of them when `n < 17`) travel in the command block
/// (`origin` bytes at `+0x20`), the rest are read by the IOP from `data + origin`.
/// A negative `n` (the old code copied about 2^64 bytes) halts.
pub fn sce_mc_write(c: &mut Cpu, fd: u32, data: u32, n: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_FD, fd);
    let head = if (n as i32) < 17 {
        if (n as i32) < 0 {
            release_lock(c);
            return Err(halt(c, 0x0040_a278, "sceMcWrite: negative size"));
        }
        wr(c, CMD + CMD_ORIGIN, n);
        wr(c, CMD + CMD_BUFFER, 0);
        wr(c, CMD + CMD_SIZE, 0);
        n
    } else {
        let head = (data.wrapping_sub(1) & 0xffff_fff0).wrapping_sub(data.wrapping_sub(0x10));
        wr(c, CMD + CMD_BUFFER, data.wrapping_add(head));
        wr(c, CMD + CMD_SIZE, n.wrapping_sub(head));
        wr(c, CMD + CMD_ORIGIN, head);
        head
    };
    for i in 0..head {
        let b = c.lbu(data.wrapping_add(i));
        c.sb(CMD + CMD_DATA + i, b);
    }
    issue(c, 6, 6, CMD, 0x30, None)
}

/// `int sceMcGetInfo(int port, int slot, int *type, int *free, int *format)` (0x40a498):
/// command 1; `libmc_onGetInfoDone` stores the three words through the pointers kept in the
/// client block.
pub fn sce_mc_get_info(
    c: &mut Cpu,
    port: u32,
    slot: u32,
    type_out: u32,
    free_out: u32,
    format_out: u32,
) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_PORT, port);
    wr(c, CMD + CMD_SLOT, slot);
    wr(c, CMD + CMD_PARAM, CB_RECV);
    wr(c, CMD + CMD_ORIGIN, (type_out != 0) as u32);
    wr(c, CMD + CMD_OFFSET, (free_out != 0) as u32);
    wr(c, CMD + CMD_SIZE, (format_out != 0) as u32);
    wr(c, GET_INFO_TYPE_OUT, type_out);
    wr(c, GET_INFO_FREE_OUT, free_out);
    wr(c, GET_INFO_FORMAT_OUT, format_out);
    writeback(c, CB_RECV, 0xc0)?;
    issue(c, 1, 1, CMD, 0x30, Some((GET_INFO_END, CB_RECV)))
}

/// `int sceMcUdCheckNewCard(void)` (0x40a618): command 0x35, no lock and no wait. The reply
/// word, or -1 after a debug print when the call fails.
pub fn sce_mc_ud_check_new_card(c: &mut Cpu) -> Result<i32, Unwound> {
    let r = call_rpc(c, 0x35, 0, CMD, 0x30, 4, None)?;
    if r != 0 {
        gcall(c, SCE_PRINTF, [STR_UD_FAILED])?;
        return Ok(-1);
    }
    Ok(rd(c, RECV) as i32)
}

/// `int sceMcFormat(int port, int slot)` (0x40a998): command 16.
pub fn sce_mc_format(c: &mut Cpu, port: u32, slot: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_PORT, port);
    wr(c, CMD + CMD_SLOT, slot);
    issue(c, 0x10, 0x10, CMD, 0x30, None)
}

/// `int sceMcUnformat(int port, int slot)` (0x40af58): command 17.
pub fn sce_mc_unformat(c: &mut Cpu, port: u32, slot: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_PORT, port);
    wr(c, CMD + CMD_SLOT, slot);
    issue(c, 0x11, 0x11, CMD, 0x30, None)
}

/// `int sceMcFlush(int fd)` (0x40ab80): command 10.
pub fn sce_mc_flush(c: &mut Cpu, fd: u32) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    wr(c, CMD + CMD_FD, fd);
    issue(c, 0xa, 0xa, CMD, 0x30, None)
}

// ---------------------------------------------------------------------------
// Commands with a path.

/// The lock and the path check of the commands that take a path: `Err(result)` ends the call.
fn take_lock_path(c: &mut Cpu, path: u32) -> Result<(), i32> {
    if let Some(e) = take_lock(c) {
        return Err(e);
    }
    if !named(c, path) {
        release_lock(c);
        return Err(E_BAD_PATH);
    }
    Ok(())
}

/// `int sceMcOpen(int port, int slot, const char *name, int mode)` (0x409d10): command 2.
pub fn sce_mc_open(
    c: &mut Cpu,
    port: u32,
    slot: u32,
    name: u32,
    mode: u32,
) -> Result<i32, Unwound> {
    if let Err(e) = take_lock_path(c, name) {
        return Ok(e);
    }
    copy_name(c, name)?;
    wr(c, FILE_CMD + FILE_PORT, port);
    wr(c, FILE_CMD + FILE_MODE, mode);
    wr(c, FILE_CMD + FILE_SLOT, slot);
    issue(c, 2, 2, FILE_CMD, 0x414, None)
}

/// `int sceMcMkdir(int port, int slot, const char *path)` (0x409e38): `sceMcOpen` with mode
/// 0x40; success records command 11.
pub fn sce_mc_mkdir(c: &mut Cpu, port: u32, slot: u32, path: u32) -> Result<i32, Unwound> {
    let r = call_sce_mc_open_a(c, port, slot, path, 0x40)? as i32;
    if r == 0 {
        wr(c, PENDING, 11);
    }
    Ok(r)
}

/// `int sceMcGetDir(int port, int slot, const char *pattern, int mode, int max, void *table)`
/// (0x40a688): command 13.
pub fn sce_mc_get_dir(
    c: &mut Cpu,
    port: u32,
    slot: u32,
    pattern: u32,
    mode: u32,
    max: u32,
    table: u32,
) -> Result<i32, Unwound> {
    if let Err(e) = take_lock_path(c, pattern) {
        return Ok(e);
    }
    wr(c, FILE_CMD + FILE_PORT, port);
    wr(c, FILE_CMD + FILE_SLOT, slot);
    wr(c, FILE_CMD + FILE_MODE, mode);
    wr(c, FILE_CMD + FILE_COUNT, max);
    wr(c, FILE_CMD + FILE_BUFFER, table);
    copy_name(c, pattern)?;
    if (max as i32) >= 0 {
        writeback(c, table, max << 6)?;
    }
    issue(c, 0xd, 0xd, FILE_CMD, 0x414, None)
}

/// `int sceMcChdir(int port, int slot, const char *newdir, char *pwd)` (0x40a858): command 12;
/// the directory comes back in `0x527780` and `libmc_ChdirCallback` copies it to `pwd`.
pub fn sce_mc_chdir(
    c: &mut Cpu,
    port: u32,
    slot: u32,
    newdir: u32,
    pwd: u32,
) -> Result<i32, Unwound> {
    if let Err(e) = take_lock_path(c, newdir) {
        return Ok(e);
    }
    wr(c, FILE_CMD + FILE_PORT, port);
    wr(c, FILE_CMD + FILE_BUFFER, CHDIR_RECV);
    wr(c, FILE_CMD + FILE_SLOT, slot);
    copy_name(c, newdir)?;
    writeback(c, CHDIR_RECV, 0x400)?;
    issue(c, 0xc, 0xc, FILE_CMD, 0x414, Some((CHDIR_END, pwd)))
}

/// `int sceMcDelete(int port, int slot, const char *path)` (0x40aa68): command 15.
pub fn sce_mc_delete(c: &mut Cpu, port: u32, slot: u32, path: u32) -> Result<i32, Unwound> {
    if let Err(e) = take_lock_path(c, path) {
        return Ok(e);
    }
    copy_name(c, path)?;
    wr(c, FILE_CMD + FILE_PORT, port);
    wr(c, FILE_CMD + FILE_SLOT, slot);
    wr(c, FILE_CMD + FILE_MODE, 0);
    issue(c, 0xf, 0xf, FILE_CMD, 0x414, None)
}

/// `int sceMcSetFileInfo(int port, int slot, const char *path, const McDirEntry *info, int flags)`
/// (0x40ac38): command 14 with the 0x40-byte entry copied to `0x527200` and `flags & 7`.
pub fn sce_mc_set_file_info(
    c: &mut Cpu,
    port: u32,
    slot: u32,
    path: u32,
    info: u32,
    flags: u32,
) -> Result<i32, Unwound> {
    if let Err(e) = take_lock_path(c, path) {
        return Ok(e);
    }
    wr(c, FILE_CMD + FILE_PORT, port);
    wr(c, FILE_CMD + FILE_SLOT, slot);
    wr(c, FILE_CMD + FILE_MODE, flags & 7);
    for i in 0..0x40 {
        let b = c.lbu(info.wrapping_add(i));
        c.sb(FILE_INFO + i, b);
    }
    wr(c, FILE_CMD + FILE_BUFFER, FILE_INFO);
    copy_name(c, path)?;
    issue(c, 0xe, 0xe, FILE_CMD, 0x414, None)
}

/// `int sceMcRename(int port, int slot, const char *old, const char *new)` (0x40ae00): the
/// set-info command (14) with mode 16 and the new name (at most 0x20 bytes) in the entry; the
/// outstanding command is recorded as 19.
pub fn sce_mc_rename(
    c: &mut Cpu,
    port: u32,
    slot: u32,
    old: u32,
    new: u32,
) -> Result<i32, Unwound> {
    if let Some(e) = take_lock(c) {
        return Ok(e);
    }
    if !named(c, old) || new == 0 {
        release_lock(c);
        return Ok(E_BAD_PATH);
    }
    wr(c, FILE_CMD + FILE_PORT, port);
    wr(c, FILE_CMD + FILE_SLOT, slot);
    wr(c, FILE_CMD + FILE_MODE, 0x10);
    copy_name(c, old)?;
    gcall(c, STRNCPY, [FILE_INFO_NAME, new, 0x20])?;
    wr(c, FILE_CMD + FILE_BUFFER, FILE_INFO);
    c.sb(FILE_INFO + 0x3f, 0);
    issue(c, 0xe, 0x13, FILE_CMD, 0x414, None)
}

/// `int sceMcGetEntSpace(int port, int slot, const char *path)` (0x40b028): command 18.
pub fn sce_mc_get_ent_space(c: &mut Cpu, port: u32, slot: u32, path: u32) -> Result<i32, Unwound> {
    if let Err(e) = take_lock_path(c, path) {
        return Ok(e);
    }
    wr(c, FILE_CMD + FILE_PORT, port);
    wr(c, FILE_CMD + FILE_SLOT, slot);
    copy_name(c, path)?;
    issue(c, 0x12, 0x12, FILE_CMD, 0x414, None)
}

// ---------------------------------------------------------------------------
// Register adapters (the override table).

fn sce_mc_init_a(c: &mut Cpu) {
    adapt(c, sce_mc_init);
}
fn sce_mc_end_a(c: &mut Cpu) {
    adapt(c, sce_mc_end);
}
fn sce_mc_change_thread_priority_a(c: &mut Cpu) {
    let a0 = abi::arg(c, 0);
    adapt(c, |c| sce_mc_change_thread_priority(c, a0));
}
fn sce_mc_get_slot_max_a(c: &mut Cpu) {
    let a0 = abi::arg(c, 0);
    adapt(c, |c| sce_mc_get_slot_max(c, a0));
}
fn sce_mc_open_a(c: &mut Cpu) {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    adapt(c, |c| sce_mc_open(c, a0, a1, a2, a3));
}
fn sce_mc_mkdir_a(c: &mut Cpu) {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    adapt(c, |c| sce_mc_mkdir(c, a0, a1, a2));
}
fn sce_mc_close_a(c: &mut Cpu) {
    let a0 = abi::arg(c, 0);
    adapt(c, |c| sce_mc_close(c, a0));
}
fn sce_mc_seek_a(c: &mut Cpu) {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    adapt(c, |c| sce_mc_seek(c, a0, a1, a2));
}
fn sce_mc_read_a(c: &mut Cpu) {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    adapt(c, |c| sce_mc_read(c, a0, a1, a2));
}
fn sce_mc_write_a(c: &mut Cpu) {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    adapt(c, |c| sce_mc_write(c, a0, a1, a2));
}
/// Void: `v0` (the old body's `WaitSema` answer) is not written.
fn libmc_delay_thread_a(c: &mut Cpu) {
    let a0 = abi::arg(c, 0);
    libmc_delay_thread(c, a0);
    abi::ret(c);
}
fn sce_mc_sync_a(c: &mut Cpu) {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    adapt(c, |c| sce_mc_sync(c, a0, a1, a2));
}
fn sce_mc_get_info_a(c: &mut Cpu) {
    let (a0, a1, a2, a3, t0) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
        abi::arg(c, 4),
    );
    adapt(c, |c| sce_mc_get_info(c, a0, a1, a2, a3, t0));
}
fn sce_mc_ud_check_new_card_a(c: &mut Cpu) {
    adapt(c, sce_mc_ud_check_new_card);
}
fn sce_mc_get_dir_a(c: &mut Cpu) {
    let (a0, a1, a2, a3, t0, t1) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
        abi::arg(c, 4),
        abi::arg(c, 5),
    );
    adapt(c, |c| sce_mc_get_dir(c, a0, a1, a2, a3, t0, t1));
}
fn sce_mc_chdir_a(c: &mut Cpu) {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    adapt(c, |c| sce_mc_chdir(c, a0, a1, a2, a3));
}
fn sce_mc_format_a(c: &mut Cpu) {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    adapt(c, |c| sce_mc_format(c, a0, a1));
}
fn sce_mc_delete_a(c: &mut Cpu) {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    adapt(c, |c| sce_mc_delete(c, a0, a1, a2));
}
fn sce_mc_flush_a(c: &mut Cpu) {
    let a0 = abi::arg(c, 0);
    adapt(c, |c| sce_mc_flush(c, a0));
}
fn sce_mc_set_file_info_a(c: &mut Cpu) {
    let (a0, a1, a2, a3, t0) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
        abi::arg(c, 4),
    );
    adapt(c, |c| sce_mc_set_file_info(c, a0, a1, a2, a3, t0));
}
fn sce_mc_rename_a(c: &mut Cpu) {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    adapt(c, |c| sce_mc_rename(c, a0, a1, a2, a3));
}
fn sce_mc_unformat_a(c: &mut Cpu) {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    adapt(c, |c| sce_mc_unformat(c, a0, a1));
}
fn sce_mc_get_ent_space_a(c: &mut Cpu) {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    adapt(c, |c| sce_mc_get_ent_space(c, a0, a1, a2));
}

/// The replacements of this unit: (address, register adapter, name).
/// `libmc_DelayAlarmHandler` (0x40a320, `libmc_onSleepAlarm`): the alarm callback of the old
/// `libmc_DelayThread`. Unreachable: that was the only code that named it, and it sets no alarm
/// any more; reaching it halts.
fn delay_alarm_handler_a(c: &mut Cpu) {
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "libmc_DelayAlarmHandler: unreachable (libmc_DelayThread sets no alarm)",
    );
}

/// sceMcOpen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_mc_open_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00409d10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_mc_open_a)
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
        let (a0, a1, a2, a3) = (x0, x1, x2, x3);
        adapt(c, |c| sce_mc_open(c, a0, a1, a2, a3));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libmc_DelayThread called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libmc_delay_thread_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040a328;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libmc_delay_thread_a)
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
        let a0 = x0;
        libmc_delay_thread(c, a0);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceMcSync called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_mc_sync_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040a360;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_mc_sync_a)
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
        let (a0, a1, a2) = (x0, x1, x2);
        adapt(c, |c| sce_mc_sync(c, a0, a1, a2));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_a320,
        delay_alarm_handler_a,
        "libmc_DelayAlarmHandler",
    ),
    (0x0040_9940, sce_mc_init_a, "sceMcInit"),
    (0x0040_9b10, sce_mc_end_a, "sceMcEnd"),
    (
        0x0040_9b90,
        sce_mc_change_thread_priority_a,
        "sceMcChangeThreadPriority",
    ),
    (0x0040_9c48, sce_mc_get_slot_max_a, "sceMcGetSlotMax"),
    (0x0040_9d10, sce_mc_open_a, "sceMcOpen"),
    (0x0040_9e38, sce_mc_mkdir_a, "sceMcMkdir"),
    (0x0040_9e70, sce_mc_close_a, "sceMcClose"),
    (0x0040_9f28, sce_mc_seek_a, "sceMcSeek"),
    (0x0040_a090, sce_mc_read_a, "sceMcRead"),
    (0x0040_a1a8, sce_mc_write_a, "sceMcWrite"),
    (0x0040_a328, libmc_delay_thread_a, "libmc_DelayThread"),
    (0x0040_a360, sce_mc_sync_a, "sceMcSync"),
    (0x0040_a498, sce_mc_get_info_a, "sceMcGetInfo"),
    (
        0x0040_a618,
        sce_mc_ud_check_new_card_a,
        "sceMcUdCheckNewCard",
    ),
    (0x0040_a688, sce_mc_get_dir_a, "sceMcGetDir"),
    (0x0040_a858, sce_mc_chdir_a, "sceMcChdir"),
    (0x0040_a998, sce_mc_format_a, "sceMcFormat"),
    (0x0040_aa68, sce_mc_delete_a, "sceMcDelete"),
    (0x0040_ab80, sce_mc_flush_a, "sceMcFlush"),
    (0x0040_ac38, sce_mc_set_file_info_a, "sceMcSetFileInfo"),
    (0x0040_ae00, sce_mc_rename_a, "sceMcRename"),
    (0x0040_af58, sce_mc_unformat_a, "sceMcUnformat"),
    (0x0040_b028, sce_mc_get_ent_space_a, "sceMcGetEntSpace"),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin (the old body), through
// `fakes::boundary_mapped`. The callees that would run real kernel-facing code (the RPC call,
// the status check, the printf, `sceSifInitRpc`/`sceSifBindRpc`, and `sceMcOpen`/`sceMcSync`
// where another function of this unit calls them) are replaced by gated fakes in their override
// slots: the fake logs the call like `fakes::fake_call`, answers a result the fixture put in a
// mailbox and records the arguments beyond a3 (t0..t3 and the stack argument) in RAM, so the RAM
// comparison covers them. `strncpy` and `sceSifWriteBackDCache` run for real on both sides.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng};
    use std::cell::RefCell;
    use std::sync::atomic::AtomicUsize;

    // The mailbox between a fixture and the fakes (the fixture's machine only).
    const MB: u32 = DATA + 0x7f00;
    const MB_GATE: u32 = MB;
    const MB_RPC_RESULT: u32 = MB + 0x04;
    const MB_CHECK_N: u32 = MB + 0x08;
    const MB_CHECK_1: u32 = MB + 0x0c;
    const MB_CHECK_2: u32 = MB + 0x10;
    const MB_OPEN_RESULT: u32 = MB + 0x14;
    const MB_SYNC_RESULT: u32 = MB + 0x18;
    const MB_BIND_RESULT: u32 = MB + 0x1c;
    /// With `G_DONE_AT`: the status check answers 0 from this call number on (`MB_CHECK_N`
    /// counts).
    const MB_CHECK_DONE_AT: u32 = MB + 0x20;
    /// How often the `libmc_DelayThread` fake ran.
    const MB_DELAY_N: u32 = MB + 0x24;
    /// t0, t1, t2, t3 and the stack argument of the last `sceSifCallRpc`.
    const MB_REC: u32 = MB + 0x40;

    const G_RPC: u32 = 1;
    const G_CHECK: u32 = 2;
    const G_OPEN: u32 = 4;
    const G_SYNC: u32 = 8;
    const G_INIT_RPC: u32 = 16;
    const G_BIND: u32 = 32;
    const G_PRINTF: u32 = 64;
    const G_DELAY: u32 = 128;
    /// The status check answers 0 from call `MB_CHECK_DONE_AT` on.
    const G_DONE_AT: u32 = 256;

    const NAME: u32 = DATA + 0x3000;
    const NAME2: u32 = DATA + 0x3800;
    const BUF: u32 = DATA + 0x5000;

    fn gated(c: &mut Cpu, bit: u32) -> bool {
        c.bus.read32(MB_GATE) & bit != 0
    }

    static PREV_RPC: AtomicUsize = AtomicUsize::new(0);
    fn fake_rpc(c: &mut Cpu) {
        if !gated(c, G_RPC) {
            return fakes::fall_back(c, &PREV_RPC);
        }
        let sp = c.g[SP][0] as u32;
        let t3 = c.g[T3][0] as u32;
        let rec = [c.g[T0][0] as u32, c.g[T1][0] as u32, c.g[T2][0] as u32, t3];
        for (i, w) in rec.into_iter().enumerate() {
            c.bus.write32(MB_REC + 4 * i as u32, w);
        }
        // The stack argument is the end function's parameter: it matters with an end function.
        let stack = if t3 != 0 { c.bus.read32(sp) } else { 0 };
        c.bus.write32(MB_REC + 0x10, stack);
        let res = c.bus.read32(MB_RPC_RESULT);
        fakes::fake_call(c, SIF_CALL_RPC);
        c.g[V0][0] = sx(res);
    }

    static PREV_CHECK: AtomicUsize = AtomicUsize::new(0);
    fn fake_check(c: &mut Cpu) {
        if !gated(c, G_CHECK) {
            return fakes::fall_back(c, &PREV_CHECK);
        }
        let n = c.bus.read32(MB_CHECK_N);
        c.bus.write32(MB_CHECK_N, n + 1);
        let res = if gated(c, G_DONE_AT) && n >= c.bus.read32(MB_CHECK_DONE_AT) {
            0
        } else {
            c.bus.read32(if n == 0 { MB_CHECK_1 } else { MB_CHECK_2 })
        };
        fakes::fake_call(c, SIF_CHECK_STAT_RPC);
        c.g[V0][0] = sx(res);
    }

    static PREV_OPEN: AtomicUsize = AtomicUsize::new(0);
    fn fake_open(c: &mut Cpu) {
        if !gated(c, G_OPEN) {
            return fakes::fall_back(c, &PREV_OPEN);
        }
        let res = c.bus.read32(MB_OPEN_RESULT);
        fakes::fake_call(c, MC_OPEN);
        c.g[V0][0] = sx(res);
    }

    static PREV_SYNC: AtomicUsize = AtomicUsize::new(0);
    fn fake_sync(c: &mut Cpu) {
        if !gated(c, G_SYNC) {
            return fakes::fall_back(c, &PREV_SYNC);
        }
        let res = c.bus.read32(MB_SYNC_RESULT);
        fakes::fake_call(c, MC_SYNC);
        c.g[V0][0] = sx(res);
    }

    static PREV_INIT_RPC: AtomicUsize = AtomicUsize::new(0);
    fn fake_init_rpc(c: &mut Cpu) {
        if !gated(c, G_INIT_RPC) {
            return fakes::fall_back(c, &PREV_INIT_RPC);
        }
        fakes::fake_call(c, SIF_INIT_RPC);
    }

    static PREV_BIND: AtomicUsize = AtomicUsize::new(0);
    fn fake_bind(c: &mut Cpu) {
        if !gated(c, G_BIND) {
            return fakes::fall_back(c, &PREV_BIND);
        }
        let res = c.bus.read32(MB_BIND_RESULT);
        fakes::fake_call(c, SIF_BIND_RPC);
        c.g[V0][0] = sx(res);
    }

    /// `libmc_DelayThread`: logged (with its tick count) and counted; no time passes.
    static PREV_DELAY: AtomicUsize = AtomicUsize::new(0);
    fn fake_delay(c: &mut Cpu) {
        if !gated(c, G_DELAY) {
            return fakes::fall_back(c, &PREV_DELAY);
        }
        let n = c.bus.read32(MB_DELAY_N);
        c.bus.write32(MB_DELAY_N, n + 1);
        fakes::fake_call(c, MC_DELAY_THREAD);
    }

    static PREV_PRINTF: AtomicUsize = AtomicUsize::new(0);
    fn fake_printf(c: &mut Cpu) {
        if !gated(c, G_PRINTF) {
            return fakes::fall_back(c, &PREV_PRINTF);
        }
        fakes::fake_call(c, SCE_PRINTF);
    }

    fn install() {
        fakes::hook(0x0042_6d18, fake_rpc, &PREV_RPC);
        fakes::hook(0x0042_6f08, fake_check, &PREV_CHECK);
        fakes::hook(0x0040_9d10, fake_open, &PREV_OPEN);
        fakes::hook(0x0040_a360, fake_sync, &PREV_SYNC);
        fakes::hook(0x0042_6408, fake_init_rpc, &PREV_INIT_RPC);
        fakes::hook(0x0042_6b48, fake_bind, &PREV_BIND);
        fakes::hook(0x0042_5c60, fake_printf, &PREV_PRINTF);
        fakes::hook(0x0040_a328, fake_delay, &PREV_DELAY);
    }

    /// The old `PollSema` of a busy lock fails; everything else as the default map.
    fn mc_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if fakes::stub_name(r[0] as u32) == Some("PollSema") && c.state::<McSync>().busy {
            return Map::Drop(u64::MAX);
        }
        fakes::kernel_map(c, r)
    }

    /// The semaphore ids the old code wrote.
    const SKIP: &[std::ops::Range<u32>] = &[0x0045_33c4..0x0045_33d0];

    /// The legs every locked command has, by seed: 0 unbound, 1 lock busy, 2-3 the RPC starts,
    /// 4-5 it fails (-1, 0x55).
    const LEGS: u32 = 6;

    fn base(c: &mut Cpu, seed: u32, entry: u32, gates: u32) -> Rng {
        let r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        let leg = seed % LEGS;
        c.bus.write32(CLIENT_SERVER, (leg != 0) as u32);
        c.bus.write32(0x0045_33c4, 0x40);
        c.bus.write32(PENDING, 0);
        c.state::<McSync>().busy = leg == 1;
        c.bus.write32(MB_GATE, gates | G_RPC);
        c.bus
            .write32(MB_RPC_RESULT, [0, 0, 0, 0, u32::MAX, 0x55][leg as usize]);
        c.bus.write32(RECV, 0x1234_5678 ^ seed);
        r
    }

    fn put_name(c: &mut Cpu, addr: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(addr + i as u32, *b);
        }
        c.bus.write8(addr + bytes.len() as u32, 0);
    }

    /// Argument for a path by variant: null, empty, short, longer than the field.
    fn path_arg(c: &mut Cpu, addr: u32, variant: u32) -> u32 {
        match variant % 4 {
            0 => 0,
            1 => {
                put_name(c, addr, b"");
                addr
            }
            2 => {
                put_name(c, addr, b"BEDATA-SYSTEM/SAVE");
                addr
            }
            _ => {
                put_name(c, addr, &[b'P'; 0x420]);
                addr
            }
        }
    }

    fn set_args(c: &mut Cpu, args: &[u32]) {
        for (i, a) in args.iter().enumerate() {
            let reg = [A0, A1, A2, A3, T0, T1, T2, T3][i];
            c.g[reg][0] = sx(*a);
        }
    }

    fn boundary(typed: fn(&mut Cpu), seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        install();
        fakes::boundary_mapped(typed, seeds, setup, mc_map, SKIP);
    }

    /// Commands with only the short block: unbound, busy, RPC starts, RPC fails.
    /// Fully covered (the bound/busy/ok/fail legs are the whole function).
    macro_rules! short_test {
        ($test:ident, $twin:ident, $adapter:ident, $entry:expr, $args:expr) => {
            #[test]
            fn $test() {
                boundary($adapter, 120, &|c, seed| {
                    base(c, seed, $entry, 0);
                    let args: fn(u32) -> Vec<u32> = $args;
                    set_args(c, &args(seed));
                });
            }
        };
    }

    short_test!(
        change_thread_priority_matches,
        f_00409b90__generated,
        sce_mc_change_thread_priority_a,
        0x0040_9b90,
        |s| vec![0x10 + s]
    );
    short_test!(
        get_slot_max_matches,
        f_00409c48__generated,
        sce_mc_get_slot_max_a,
        0x0040_9c48,
        |s| vec![s % 3]
    );
    short_test!(
        close_matches,
        f_00409e70__generated,
        sce_mc_close_a,
        0x0040_9e70,
        |s| vec![s]
    );
    short_test!(
        seek_matches,
        f_00409f28__generated,
        sce_mc_seek_a,
        0x0040_9f28,
        |s| vec![s, 0x100 + s, s % 3]
    );
    short_test!(
        flush_matches,
        f_0040ab80__generated,
        sce_mc_flush_a,
        0x0040_ab80,
        |s| vec![s]
    );
    short_test!(
        format_matches,
        f_0040a998__generated,
        sce_mc_format_a,
        0x0040_a998,
        |s| vec![s % 2, s % 3]
    );
    short_test!(
        unformat_matches,
        f_0040af58__generated,
        sce_mc_unformat_a,
        0x0040_af58,
        |s| vec![s % 2, s % 3]
    );

    /// Commands with a path: every leg of the lock times a null, empty, short and long name.
    macro_rules! path_test {
        ($test:ident, $twin:ident, $adapter:ident, $entry:expr, $args:expr) => {
            #[test]
            fn $test() {
                boundary($adapter, 240, &|c, seed| {
                    base(c, seed, $entry, 0);
                    let p = path_arg(c, NAME, seed / LEGS);
                    let args: fn(u32, u32) -> Vec<u32> = $args;
                    set_args(c, &args(seed, p));
                });
            }
        };
    }

    path_test!(
        open_matches,
        f_00409d10__generated,
        sce_mc_open_a,
        0x0040_9d10,
        |s, p| vec![s % 2, s % 3, p, 0x200 + s]
    );
    path_test!(
        get_dir_matches,
        f_0040a688__generated,
        sce_mc_get_dir_a,
        0x0040_a688,
        |s, p| {
            // `max` negative (no write-back), zero and positive.
            vec![
                s % 2,
                s % 3,
                p,
                s % 4,
                [u32::MAX, 0, 4, 40][(s / 7) as usize % 4],
                BUF + 0x40 * (s % 4),
            ]
        }
    );
    path_test!(
        chdir_matches,
        f_0040a858__generated,
        sce_mc_chdir_a,
        0x0040_a858,
        |s, p| vec![s % 2, s % 3, p, BUF + 0x10 * s]
    );
    path_test!(
        delete_matches,
        f_0040aa68__generated,
        sce_mc_delete_a,
        0x0040_aa68,
        |s, p| vec![s % 2, s % 3, p]
    );
    path_test!(
        get_ent_space_matches,
        f_0040b028__generated,
        sce_mc_get_ent_space_a,
        0x0040_b028,
        |s, p| vec![s % 2, s % 3, p]
    );

    /// SetFileInfo: the path legs, flags with and without the high bits, and an info entry of
    /// random bytes at an unaligned address (the old copy used `ldl`/`ldr`).
    #[test]
    fn set_file_info_matches() {
        boundary(sce_mc_set_file_info_a, 240, &|c, seed| {
            let mut r = base(c, seed, 0x0040_ac38, 0);
            let p = path_arg(c, NAME, seed / LEGS);
            let info = BUF + 0x100 + (seed % 8);
            for i in 0..0x20 {
                c.bus.write32(BUF + 0x100 + 4 * i, r.next_u32());
            }
            set_args(c, &[seed % 2, seed % 3, p, info, 0xfff0 | (seed % 16)]);
        });
    }

    /// Rename: the path legs times null/empty/short old names and a null, a short and a 0x30-byte
    /// new name (the copy stops at 0x20).
    #[test]
    fn rename_matches() {
        boundary(sce_mc_rename_a, 288, &|c, seed| {
            base(c, seed, 0x0040_ae00, 0);
            let old = path_arg(c, NAME, seed / LEGS);
            let new = match (seed / (LEGS * 4)) % 3 {
                0 => 0,
                1 => {
                    put_name(c, NAME2, b"NEWNAME");
                    NAME2
                }
                _ => {
                    put_name(c, NAME2, &[b'N'; 0x30]);
                    NAME2
                }
            };
            set_args(c, &[seed % 2, seed % 3, old, new]);
        });
    }

    /// Read: legs, and sizes zero and larger than a cache line (the write-back loop runs).
    #[test]
    fn read_matches() {
        boundary(sce_mc_read_a, 120, &|c, seed| {
            base(c, seed, 0x0040_a090, 0);
            set_args(
                c,
                &[
                    seed,
                    BUF + 0x40 * (seed % 5),
                    [0, 1, 0x30, 0x1000][(seed / 6) as usize % 4],
                ],
            );
        });
    }

    /// GetInfo: legs and every combination of the three out pointers null / not.
    #[test]
    fn get_info_matches() {
        boundary(sce_mc_get_info_a, 240, &|c, seed| {
            base(c, seed, 0x0040_a498, 0);
            let m = seed / LEGS;
            let p = |bit: u32, a: u32| if m >> bit & 1 == 1 { a } else { 0 };
            set_args(
                c,
                &[
                    seed % 2,
                    seed % 3,
                    p(0, BUF + 0x10),
                    p(1, BUF + 0x14),
                    p(2, BUF + 0x18),
                ],
            );
        });
    }

    /// Write: legs; sizes below 17 (inline copy, including 0 and 16) and 17 and more with the
    /// source at every 16-byte phase (the head is 1..16 bytes or a whole line).
    /// A negative size halts in the typed body and spins in the old one: not run here.
    #[test]
    fn write_matches() {
        boundary(sce_mc_write_a, 360, &|c, seed| {
            let mut r = base(c, seed, 0x0040_a1a8, 0);
            let n = [0, 1, 5, 16, 17, 40, 100, 0x2000][(seed / LEGS) as usize % 8];
            let p = BUF + 0x100 + (seed / 48) % 16;
            for i in 0..0x30 {
                c.bus.write32(BUF + 0x100 + 4 * i, r.next_u32());
            }
            set_args(c, &[seed, p, n]);
        });
    }

    /// UdCheckNewCard: no lock; the RPC starts (reply word) or fails (print, -1).
    #[test]
    fn ud_check_new_card_matches() {
        boundary(sce_mc_ud_check_new_card_a, 48, &|c, seed| {
            base(c, seed, 0x0040_a618, G_PRINTF);
        });
    }

    /// Mkdir: `sceMcOpen` (a fake in its slot) fails or succeeds (command 11 recorded).
    #[test]
    fn mkdir_matches() {
        boundary(sce_mc_mkdir_a, 48, &|c, seed| {
            base(c, seed, 0x0040_9e38, G_OPEN);
            c.bus
                .write32(MB_OPEN_RESULT, [0, u32::MAX, 0, 0x55][(seed % 4) as usize]);
            set_args(c, &[seed % 2, seed % 3, NAME]);
        });
    }

    /// Sync: nothing outstanding; mode 0 and 1; the status check done at once, busy once then
    /// done, busy; with the cmd and result pointers null and not. (Mode 0 with a status that
    /// stays busy halts in the typed body after its bound and sleeps forever in the old one: not
    /// run here; the sleeps between polls are `sync_mode_0_sleeps_matches`.)
    #[test]
    fn sync_matches() {
        boundary(sce_mc_sync_a, 288, &|c, seed| {
            base(c, seed, 0x0040_a360, G_CHECK);
            let mode = (seed / 3) % 2;
            let pending = [0, 2, 5, 0x13][(seed / 6) as usize % 4];
            c.bus.write32(PENDING, pending);
            c.state::<McSync>().busy = pending != 0;
            let first = [0u32, 7, 0xffff_ffff][(seed % 3) as usize];
            c.bus.write32(MB_CHECK_N, 0);
            c.bus.write32(MB_CHECK_1, first);
            // Mode 0 never sees a second busy status.
            c.bus.write32(MB_CHECK_2, if mode == 0 { 0 } else { 9 });
            let cmd = if seed % 5 == 0 { 0 } else { BUF + 0x20 };
            let res = if seed % 7 == 0 { 0 } else { BUF + 0x24 };
            set_args(c, &[mode, cmd, res]);
        });
    }

    /// Sync mode 0 with a command that is busy for 1 to 4 more checks: both sides sleep 60
    /// ticks (`libmc_DelayThread`, a fake that logs its argument) after each busy check, then
    /// finish the command; with the cmd and result pointers null and not.
    #[test]
    fn sync_mode_0_sleeps_matches() {
        boundary(sce_mc_sync_a, 48, &|c, seed| {
            base(c, seed, 0x0040_a360, G_CHECK | G_DELAY | G_DONE_AT);
            let pending = [2, 5, 0x13][(seed % 3) as usize];
            c.bus.write32(PENDING, pending);
            c.state::<McSync>().busy = true;
            c.bus.write32(MB_CHECK_N, 0);
            c.bus.write32(MB_CHECK_1, 1 + seed % 5);
            c.bus.write32(MB_CHECK_2, 7);
            c.bus.write32(MB_CHECK_DONE_AT, 2 + (seed / 3) % 4);
            c.bus.write32(MB_DELAY_N, 0);
            let cmd = if seed % 2 == 0 { 0 } else { BUF + 0x20 };
            let res = if seed % 5 == 0 { 0 } else { BUF + 0x24 };
            set_args(c, &[0, cmd, res]);
        });
    }

    /// Init: lock id word below and above zero (the old code creates the semaphores); the bind
    /// result >= 0; the call fails (negative) or the reply words are old (mcserv, mcman) or
    /// current. `sceMcSync` and the RPC setup calls are fakes. Not reached here: the bind that
    /// fails and the unbound server after the bind (the old body spins; typed halts, tested
    /// below).
    #[test]
    fn init_matches() {
        boundary(sce_mc_init_a, 120, &|c, seed| {
            base(
                c,
                seed,
                0x0040_9940,
                G_SYNC | G_INIT_RPC | G_BIND | G_PRINTF,
            );
            c.bus.write32(CLIENT_SERVER, 1);
            c.bus
                .write32(0x0045_33c4, if seed % 2 == 0 { u32::MAX } else { 0x41 });
            c.bus.write32(MB_SYNC_RESULT, seed % 3);
            c.bus.write32(MB_BIND_RESULT, seed % 5);
            c.bus.write32(
                MB_RPC_RESULT,
                [0, 0, 0, 0, u32::MAX, 3][(seed / 2 % 6) as usize],
            );
            let (w1, w2) =
                [(600, 600), (500, 600), (600, 500), (522, 526)][(seed / 3 % 4) as usize];
            c.bus.write32(RECV + 4, w1);
            c.bus.write32(RECV + 8, w2);
            c.state::<McSync>().busy = false;
        });
    }

    /// End: the semaphore ids below and above zero; the lock word is not written any more
    /// (skipped), the result is 1.
    #[test]
    fn end_matches() {
        boundary(sce_mc_end_a, 16, &|c, seed| {
            base(c, seed, 0x0040_9b10, 0);
            c.bus
                .write32(0x0045_33c4, if seed % 2 == 0 { u32::MAX } else { 0x41 });
        });
    }

    // --- Halts (the typed body only: the old ones spin or sleep) ------------------------------

    thread_local! {
        static FATAL: RefCell<Option<(u32, String)>> = const { RefCell::new(None) };
    }

    fn rec_fatal(_c: &mut Cpu, pc: u32, msg: &str) {
        FATAL.with(|f| *f.borrow_mut() = Some((pc, msg.to_string())));
    }

    fn halted() -> Option<(u32, String)> {
        FATAL.with(|f| f.borrow_mut().take())
    }

    fn fresh(gates: u32, entry: u32) -> Box<Cpu> {
        install();
        let mut c = crate::difftest::fresh();
        fakes::machine(&mut c, 1, entry as u64, 0);
        c.hooks.fatal = rec_fatal;
        c.pc = entry;
        c.bus.write32(MB_GATE, gates);
        c.bus.write32(CLIENT_SERVER, 1);
        c
    }

    /// The delay lets the low 16 bits of its argument pass as scanlines and returns, `v0`
    /// untouched. Typed only (hand-computed times): the old body slept on a kernel alarm.
    #[test]
    fn delay_thread_lets_time_pass() {
        for (ticks, lines) in [(60u64, 60u64), (0x1_0003, 3), (0, 0)] {
            let mut c = fresh(0, 0x0040_a328);
            c.next_event = u64::MAX;
            c.g[RA][0] = sx(0x0012_3450);
            c.g[V0][0] = 0x77;
            c.g[A0][0] = ticks;
            let start = c.now().cycles();
            libmc_delay_thread_a(&mut c);
            assert_eq!(
                c.now().cycles() - start,
                crate::waits::SCANLINE.times(lines).cycles(),
                "ticks {ticks:#x}"
            );
            assert_eq!((c.pc, c.g[V0][0]), (0x0012_3450, 0x77));
            assert_eq!(halted(), None);
        }
    }

    /// The alarm handler nothing can set halts.
    #[test]
    fn delay_alarm_handler_halts() {
        let mut c = fresh(0, 0x0040_a320);
        delay_alarm_handler_a(&mut c);
        assert_eq!(halted().map(|h| h.0), Some(0x0040_a320));
    }

    #[test]
    fn init_halts_when_the_bind_fails_or_leaves_no_server() {
        let gates = G_SYNC | G_INIT_RPC | G_BIND | G_PRINTF | G_RPC;
        let mut c = fresh(gates, 0x0040_9940);
        c.bus.write32(MB_BIND_RESULT, u32::MAX);
        sce_mc_init_a(&mut c);
        assert_eq!(halted().map(|h| h.0), Some(0x0040_9a28));
        let mut c = fresh(gates, 0x0040_9940);
        c.bus.write32(CLIENT_SERVER, 0);
        sce_mc_init_a(&mut c);
        assert_eq!(halted().map(|h| h.0), Some(0x0040_99e0));
    }

    /// A command that stays busy: `SYNC_ROUNDS` sleeps of 60 ticks, then a halt (typed only:
    /// the old body sleeps for ever).
    #[test]
    fn sync_mode_0_halts_when_the_command_stays_busy() {
        let mut c = fresh(G_CHECK | G_DELAY, 0x0040_a360);
        c.bus.write32(PENDING, 2);
        c.bus.write32(MB_CHECK_N, 0);
        c.bus.write32(MB_CHECK_1, 1);
        c.bus.write32(MB_CHECK_2, 1);
        c.bus.write32(MB_DELAY_N, 0);
        set_args(&mut c, &[0, 0, 0]);
        sce_mc_sync_a(&mut c);
        assert_eq!(halted().map(|h| h.0), Some(0x0040_a3c8));
        assert_eq!(c.bus.read32(MB_DELAY_N), SYNC_ROUNDS);
        assert_eq!(c.bus.read32(MB_CHECK_N), SYNC_ROUNDS + 2);
    }

    #[test]
    fn write_negative_size_halts_and_gives_the_lock_back() {
        let mut c = fresh(G_RPC, 0x0040_a1a8);
        set_args(&mut c, &[1, BUF, u32::MAX]);
        sce_mc_write_a(&mut c);
        assert_eq!(halted().map(|h| h.0), Some(0x0040_a278));
        assert!(!c.state::<McSync>().busy);
    }

    /// The lock protocol across calls on one machine: a started command holds the lock (the next
    /// one answers -200), a failed start and `sceMcSync` giving it back, `sceMcSync` clearing
    /// the pending word and returning the reply word.
    #[test]
    fn lock_protocol() {
        let mut c = fresh(G_RPC | G_CHECK, 0x0040_9e70);
        let call = |c: &mut Cpu, f: fn(&mut Cpu), args: &[u32]| -> i32 {
            c.g[RA][0] = sx(0x0012_3450);
            set_args(c, args);
            f(c);
            assert_eq!(c.pc, 0x0012_3450, "returned to its caller");
            c.g[V0][0] as u32 as i32
        };
        c.bus.write32(MB_RPC_RESULT, 0);
        assert_eq!(call(&mut c, sce_mc_close_a, &[5]), 0);
        assert!(c.state::<McSync>().busy);
        assert_eq!(c.bus.read32(PENDING), 3);
        assert_eq!(call(&mut c, sce_mc_close_a, &[5]), -200);
        assert_eq!(call(&mut c, sce_mc_flush_a, &[5]), -200);
        // The status check is done at once; the reply word is handed out.
        c.bus.write32(MB_CHECK_N, 0);
        c.bus.write32(MB_CHECK_1, 0);
        c.bus.write32(RECV, 77);
        assert_eq!(call(&mut c, sce_mc_sync_a, &[1, BUF, BUF + 4]), 1);
        assert_eq!(c.bus.read32(BUF), 3);
        assert_eq!(c.bus.read32(BUF + 4), 77);
        assert_eq!(c.bus.read32(PENDING), 0);
        assert!(!c.state::<McSync>().busy);
        // A start that fails gives the lock back.
        c.bus.write32(MB_RPC_RESULT, u32::MAX);
        assert_eq!(call(&mut c, sce_mc_close_a, &[5]), -1);
        assert!(!c.state::<McSync>().busy);
        assert_eq!(c.bus.read32(PENDING), 0);
        assert_eq!(call(&mut c, sce_mc_sync_a, &[0, 0, 0]), -1);
    }
}
