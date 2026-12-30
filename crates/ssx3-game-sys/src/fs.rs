//! sceFs (the EE side of the IOP file server, `fileio` in the C++ reference) and the malloc lock,
//! as native Rust without kernel semaphores (`docs/plans/single-loop.md`, milestone C3).
//!
//! What the semaphores became:
//! - the call lock `0x455214`, the descriptor table lock `0x455218`, the no-wait table lock
//!   `0x45521c` and the malloc/heap ids `0x455248`/`0x45524c`: nothing (jobs run one at a time and
//!   never lose the machine inside a lock; the id words are no longer written);
//! - the malloc lock: its owner/depth words (`0x454ca8`/`0x454cac`) like `game/lib/mutex.rs`; a lock
//!   another thread holds halts;
//! - the per-call reply semaphore of `sceOpen`, `sceRead`, ...: nothing to create or wait for. The
//!   reply is read straight from the reply cell ([`REPLY`], where the old code used a word of its
//!   own stack frame as the destination of the IOP's answer); the command block's sema word holds
//!   [`TOKEN`] (negated for a no-wait call, which is also what the pending table `0x455188` holds).
//!
//! The IOP's `sceSifCallRpc` answers into the receive buffer; the machine's RPC hook answers the
//! fileio calls at once, so a call never waits for its completion command (the end function
//! `sceFs_RcvIntrHandler` only runs when the recompiled IOP serves the call). Cache write-backs
//! (`sceSifWriteBackDCache`) are dropped.

use crate::abi::{arg, arg64, ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NONE: [u32; 0] = [];

// ---------------------------------------------------------------------------
// Addresses (`fileio_*` in the C++ reference).

/// `fileio_client` (the bound `sSifClient`; its `serve` word is at +0x24).
const CLIENT: u32 = 0x0052_ee00;
/// `fileio_cmd`: the command block every RPC is sent from.
const CMD: u32 = 0x0052_d700;
/// `fileio_recvBuffer`: the RPC receive buffer (the accept word at +0).
const RECV: u32 = 0x0052_e340;
/// The reply cell: where a call's result is delivered (the 64-bit result of `sceLseek64` too).
/// The receive buffer is 0x40 bytes and only its first 8 are used.
const REPLY: u32 = RECV + 0x20;
/// `D_0052E380`: the two 0x440-byte reply buffers.
const REPLY_BUFS: u32 = 0x0052_e380;
/// `fileio_descriptors`: 32 entries of `{iop fd, flags (0 = free), -, -}`.
const DESC: u32 = 0x0052_ec00;
/// `fileio_userCallback` `{fn, arg}`.
const USER_CB: u32 = 0x0052_ee80;
/// The reply-buffer address pair `sceFsInit` sends (`D_0052D6C0`).
const INIT_ARGS: u32 = 0x0052_d6c0;
/// `D_0052EE40`: the data word of the completion command handler.
const COMPLETION_DATA: u32 = 0x0052_ee40;
/// `fileio_serverVersion`.
const SERVER_VERSION: u32 = 0x0052_ee28;
/// `D_0052D6C8`: the argument of the pending `sceIoctl`.
const IOCTL_ARG: u32 = 0x0052_d6c8;
/// `D_0052E390`: `D_0052E380 + 0x10`, the payload of a reply buffer.
const REPLY_PAYLOAD: u32 = 0x0052_e390;
/// `D_00455188`: the pending no-wait calls, 32 words (`-1` = free).
const NOWAIT: u32 = 0x0045_5188;
/// `D_00455208`: the reply buffer the last completion used.
const REPLY_INDEX: u32 = 0x0045_5208;
/// `fileio_initFlag`.
const INIT_FLAG: u32 = 0x0045_520c;
/// `D_00455210`: the server names a reply buffer per request.
const NAMED_BUFFERS: u32 = 0x0045_5210;
/// The malloc lock's owner thread (-1 when free) and recursion depth.
const MALLOC_OWNER: u32 = 0x0045_4ca8;
const MALLOC_DEPTH: u32 = 0x0045_4cac;

/// What stands in a command block's sema word (and in the pending table) for the kernel
/// semaphore id: any positive value does.
const TOKEN: u32 = 1;
/// The size of a name or data buffer in a command packet.
const BUF: u32 = 0x400;
/// A descriptor's "no wait" flag (`sceRead`, `sceWrite`, `sceLseek`, `sceLseek64`).
const NO_WAIT: u32 = 0x8000;
/// The uncached view of RAM.
const UNCACHED: u32 = 0x2000_0000;

// Guest functions the calls here go to.
const SIF_ADD_CMD_HANDLER: u32 = 0x0042_6020;
const SIF_BIND_RPC: u32 = 0x0042_6b48;
const SIF_CALL_RPC: u32 = 0x0042_6d18;
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
const FS_INIT: u32 = 0x0042_7a90;
const FS_ALLOC_FD: u32 = 0x0042_7498;
const FS_NEEDS_REBIND: u32 = 0x0042_7c98;
/// `sceFs_RcvIntrHandler` and `sceFs_CallFuncCmdHandler`, the command handlers `sceFsInit` installs.
const RCV_INTR_HANDLER: u32 = 0x0042_7590;
const CALL_FUNC_CMD_HANDLER: u32 = 0x0042_7a60;

// ---------------------------------------------------------------------------
// Helpers.

fn lw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn sw(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64)
}

/// A function's result in `v0`, then back to the caller; an unwound call leaves everything as
/// it is.
fn fin(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The index of a descriptor entry in the table.
fn slot_index(slot: u32) -> u32 {
    ((slot.wrapping_sub(DESC)) as i32 >> 4) as u32
}

/// `sceSifCallRpc(client, fno, 0, send, ssize, recv, rsize, 0, 0)`: whether the send was
/// accepted (`>= 0`). The ninth argument is the caller's `sp[0]`: a lent stack-argument slot.
fn rpc(c: &mut Cpu, fno: u32, send: u32, ssize: u32, rsize: u32) -> R<bool> {
    lend(c, 0x10, |c, at| -> R<bool> {
        sw(c, at, 0);
        let args = Args::words(&[CLIENT, fno, 0, send, ssize, RECV, rsize, 0]);
        Ok((icall(c, SIF_CALL_RPC, &args)?.v0 as i64) >= 0)
    })
}

/// The accept word the IOP answered the send with.
fn accepted(c: &mut Cpu) -> bool {
    lw(c, RECV | UNCACHED) != 0
}

/// The result word of the call.
fn reply(c: &mut Cpu) -> i32 {
    lw(c, REPLY) as i32
}

/// `sceFsInit` unless the library is initialised.
fn ensure_init(c: &mut Cpu) -> R<()> {
    if lw(c, INIT_FLAG) == 0 {
        gcall(c, FS_INIT, NONE)?;
    }
    Ok(())
}

/// The command block's three leading words: sema, result address, result size.
fn header(c: &mut Cpu, size: u32) {
    sw(c, CMD, TOKEN);
    sw(c, CMD + 4, REPLY);
    sw(c, CMD + 8, size);
}

/// A no-wait call registers in the pending table (the first free entry) and sends its sema
/// word negated.
fn claim_no_wait(c: &mut Cpu) {
    for i in 0..32 {
        let e = NOWAIT + 4 * i;
        if lw(c, e) == u32::MAX {
            let sema = lw(c, CMD);
            sw(c, e, sema);
            sw(c, CMD, 0u32.wrapping_sub(sema));
            break;
        }
    }
}

/// Copy a name into a command packet (up to 0x400 bytes, the last forced to NUL); the length
/// the scan stopped at (0x400 when no NUL came before).
fn copy_name(c: &mut Cpu, dst: u32, src: u32) -> u32 {
    let mut n = 0u32;
    let ch = c.lbu(src);
    c.sb(dst, ch);
    if ch != 0 {
        loop {
            n += 1;
            if n >= BUF {
                break;
            }
            let ch = c.lbu(src.wrapping_add(n));
            c.sb(dst.wrapping_add(n), ch);
            if ch == 0 {
                break;
            }
        }
    }
    if n == BUF {
        c.sb(dst + BUF - 1, 0);
    }
    n
}

/// Forward byte copy.
fn copy_bytes(c: &mut Cpu, dst: u32, src: u32, n: u32) {
    for i in 0..n {
        let b = c.lbu(src.wrapping_add(i));
        c.sb(dst.wrapping_add(i), b);
    }
}

// ---------------------------------------------------------------------------
// The malloc lock (`0x418ca8`, `0x418d08`).

/// `void __malloc_lock(struct _reent*)`: a recursive lock on owner and depth; the first
/// acquisition used to wait on the semaphore. A lock another thread holds cannot be waited for.
pub fn malloc_lock(c: &mut Cpu) {
    let me = (c.hooks.thread_id)(c);
    if lw(c, MALLOC_OWNER) != me {
        if lw(c, MALLOC_DEPTH) as i32 > 0 {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "__malloc_lock: held by another thread");
            return;
        }
        sw(c, MALLOC_OWNER, me);
    }
    let depth = lw(c, MALLOC_DEPTH).wrapping_add(1);
    sw(c, MALLOC_DEPTH, depth);
}

/// `void __malloc_unlock(struct _reent*)`: the last release frees the owner word (-1).
pub fn malloc_unlock(c: &mut Cpu) {
    let depth = lw(c, MALLOC_DEPTH).wrapping_sub(1);
    sw(c, MALLOC_DEPTH, depth);
    if depth == 0 {
        sw(c, MALLOC_OWNER, u32::MAX);
    }
}

fn a_malloc_lock(c: &mut Cpu) {
    adapt(c, e_malloc_lock)
}

fn e_malloc_lock(c: &mut Cpu, _: &Args) -> Done {
    malloc_lock(c);
    Ok(Out::VOID)
}

fn a_malloc_unlock(c: &mut Cpu) {
    adapt(c, e_malloc_unlock)
}

fn e_malloc_unlock(c: &mut Cpu, _: &Args) -> Done {
    malloc_unlock(c);
    Ok(Out::VOID)
}

/// `libkernl_InitMallocSema` (0x42c0d8) created the heap and malloc semaphores and published
/// their ids at `0x455248`/`0x45524c`: both are locks now, there is nothing to create.
fn a_init_malloc_sema(c: &mut Cpu) {
    ret(c);
}

// ---------------------------------------------------------------------------
// The semaphore setup and the locks of the file library: nothing.

/// `sceFs_FdSemaInit` (0x427438, `fileio_createSemas`): the descriptor and no-wait table locks.
fn a_fd_sema_init(c: &mut Cpu) {
    ret(c);
}

/// `sceFs_SemaInit` (0x427938, `fileio_createCallLock`): the call lock.
fn a_sema_init(c: &mut Cpu) {
    ret(c);
}

/// `int sceFs_Lock(int rpc)` (0x427988, `fileio_lockCall`): returns 0.
fn a_lock(c: &mut Cpu) {
    c.g[V0][0] = 0;
    ret(c);
}

/// `void sceFs_Unlock(void)` (0x4279b8, `fileio_unlockCall`).
fn a_unlock(c: &mut Cpu) {
    c.g[V0][0] = 0;
    ret(c);
}

// ---------------------------------------------------------------------------
// The descriptor table (`sceFs_AllocFd`, `sceFs_GetFd`).

/// `sFioFile *fileio_allocDescriptor(void)` (0x427498): the first free entry, marked in use
/// (`f4 = 0x10000000`), or 0.
pub fn alloc_fd(c: &mut Cpu) -> u32 {
    for i in 0..32 {
        let slot = DESC + 16 * i;
        if lw(c, slot + 4) == 0 {
            sw(c, slot + 4, 0x1000_0000);
            return slot;
        }
    }
    0
}

/// `sFioFile *fileio_getDescriptor(unsigned fd)` (0x427520): the entry of `fd`, or 0 from 32.
pub fn get_fd(fd: u64) -> u32 {
    if fd < 0x20 {
        DESC + ((fd as u32) << 4)
    } else {
        0
    }
}

fn a_alloc_fd(c: &mut Cpu) {
    adapt(c, e_alloc_fd)
}

fn e_alloc_fd(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(alloc_fd(c)))
}

fn a_get_fd(c: &mut Cpu) {
    let slot = get_fd(arg64(c, 0));
    c.g[V0][0] = sx(slot);
    ret(c);
}

// ---------------------------------------------------------------------------
// sceFsInit.

/// `int sceFsInit(void)` (0x427a90, `fileio_init`): bind the file server, free the descriptors
/// and send the reply buffers' addresses; 0, -1 when the bind fails, 0xfffeffff when the version
/// call fails.
pub fn sce_fs_init(c: &mut Cpu) -> R<i32> {
    crate::sif::call_sce_sif_init_rpc_a(c)?;
    sw(c, USER_CB, 0);
    sw(c, USER_CB + 4, 0);
    let intr_was_on = gcall(c, DINTR, NONE)?;
    gcall(
        c,
        SIF_ADD_CMD_HANDLER,
        [0x8000_0011, RCV_INTR_HANDLER, COMPLETION_DATA],
    )?;
    gcall(
        c,
        SIF_ADD_CMD_HANDLER,
        [0x8000_0013, CALL_FUNC_CMD_HANDLER, USER_CB],
    )?;
    if intr_was_on != 0 {
        gcall(c, EINTR, NONE)?;
    }
    // The retry loop waited (a spin and a new bind) until the server showed up; nothing can
    // bring it any more.
    if (gcall(c, SIF_BIND_RPC, [CLIENT, 0x8000_0001, 0])? as i32) < 0 {
        return Ok(-1);
    }
    if lw(c, CLIENT + 0x24) == 0 {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "sceFsInit: the file server is not bound");
        return Ok(-1);
    }
    for i in 0..32 {
        sw(c, DESC + 16 * i + 4, 0);
    }
    sw(c, INIT_ARGS, REPLY_BUFS);
    sw(c, INIT_ARGS + 4, REPLY_BUFS + 0x440);
    if !rpc(c, 0xff, INIT_ARGS, 8, 8)? {
        return Ok(0xfffe_ffffu32 as i32);
    }
    let version = lw(c, RECV | UNCACHED);
    sw(c, SERVER_VERSION, version);
    let named = lw(c, (RECV + 4) | UNCACHED);
    sw(c, INIT_FLAG, 1);
    sw(c, NAMED_BUFFERS, (named == 2) as u32);
    Ok(0)
}

fn a_sce_fs_init(c: &mut Cpu) {
    adapt(c, e_sce_fs_init)
}

fn e_sce_fs_init(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_fs_init(c)? as u32))
}

// ---------------------------------------------------------------------------
// Files.

/// `int sceOpen(const char *path, int flags, int mode)` (0x427d60).
pub fn sce_open(c: &mut Cpu, path: u32, flags: u32, mode: u32) -> R<i32> {
    ensure_init(c)?;
    if gcall(c, FS_NEEDS_REBIND, NONE)? != 0 {
        return Ok(0xfffe_fffcu32 as i32);
    }
    let slot = gcall(c, FS_ALLOC_FD, NONE)?;
    if slot == 0 {
        return Ok(-19);
    }
    copy_name(c, CMD + 0x14, path);
    let idx = slot_index(slot);
    sw(c, CMD + 0xc, flags & 0x7fff_ffff);
    sw(c, CMD + 0x10, mode);
    sw(c, CMD + 0x414, idx);
    header(c, 4);
    if !rpc(c, 0, CMD, 0x418, 4)? || !accepted(c) {
        return Ok(-11);
    }
    let result = reply(c);
    if result < 0 {
        sw(c, slot + 4, 0);
        return Ok(result);
    }
    sw(c, slot, result as u32);
    let f4 = lw(c, slot + 4);
    sw(c, slot + 4, f4 | flags);
    Ok(idx as i32)
}

/// The prologue of the calls on an open descriptor: its entry and flags, or the error (`-1`
/// when the library is not initialised, `-9` for a bad or closed descriptor).
fn open_slot(c: &mut Cpu, fd: u32) -> R<Result<(u32, u32), i32>> {
    let slot = call_get_fd(c, fd)?;
    if lw(c, INIT_FLAG) == 0 {
        return Ok(Err(-1));
    }
    if slot == 0 {
        return Ok(Err(-9));
    }
    let flags = lw(c, slot + 4);
    if flags == 0 {
        return Ok(Err(-9));
    }
    Ok(Ok((slot, flags)))
}

/// `int sceClose(int fd)` (0x427fe8).
pub fn sce_close(c: &mut Cpu, fd: u32) -> R<i32> {
    let (slot, _) = match open_slot(c, fd)? {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    sw(c, CMD + 0x10, slot_index(slot));
    header(c, 4);
    if !rpc(c, 1, CMD, 20, 4)? {
        return Ok(-11);
    }
    sw(c, slot + 4, 0);
    if !accepted(c) {
        return Ok(-11);
    }
    let result = reply(c);
    Ok(if result < 0 { result } else { 0 })
}

/// What follows a read-like request's send: `-11` when it was not accepted, 0 for a no-wait
/// descriptor (its completion only clears the pending entry), else the reply.
fn finish(c: &mut Cpu, flags: u32) -> i32 {
    if !accepted(c) {
        return -11;
    }
    if flags & NO_WAIT != 0 {
        return 0;
    }
    reply(c)
}

/// `int sceLseek(int fd, int offset, int whence)` (0x428168).
pub fn sce_lseek(c: &mut Cpu, fd: u32, offset: u32, whence: u32) -> R<i32> {
    let (slot, flags) = match open_slot(c, fd)? {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    sw(c, CMD + 0x10, offset);
    sw(c, CMD + 0x14, whence);
    sw(c, CMD + 0x18, slot_index(slot));
    header(c, 4);
    if flags & NO_WAIT != 0 {
        claim_no_wait(c);
    }
    if !rpc(c, 4, CMD, 0x1c, 4)? {
        return Ok(-11);
    }
    Ok(finish(c, flags))
}

/// `int sceRead(int fd, void *buf, int size)` (0x4283a0). The buffer's cache write-back is
/// gone.
pub fn sce_read(c: &mut Cpu, fd: u32, buf: u32, size: u32) -> R<i32> {
    let (slot, flags) = match open_slot(c, fd)? {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    sw(c, CMD + 0x10, buf);
    sw(c, CMD + 0x14, size);
    sw(c, CMD + 0x1c, slot_index(slot));
    header(c, 4);
    if flags & NO_WAIT != 0 {
        claim_no_wait(c);
    }
    if !rpc(c, 2, CMD, 0x20, 4)? {
        return Ok(-11);
    }
    Ok(finish(c, flags))
}

/// `int sceWrite(int fd, const void *buf, int size)` (0x428600): the unaligned head (up to 15
/// bytes) travels in the packet, read through the uncached view.
pub fn sce_write(c: &mut Cpu, fd: u32, buf: u32, size: u32) -> R<i32> {
    let (slot, flags) = match open_slot(c, fd)? {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    sw(c, CMD + 0x14, size);
    sw(c, CMD + 0x10, buf);
    sw(c, CMD + 0x2c, slot_index(slot));
    header(c, 4);
    if flags & NO_WAIT != 0 {
        claim_no_wait(c);
    }
    let head = if buf & 0xf == 0 {
        0i32
    } else {
        0x10 - (buf & 0xf) as i32
    };
    let head = head.min(size as i32);
    let uncached = buf | UNCACHED;
    sw(c, CMD + 0x18, head as u32);
    for j in 0..head.max(0) as u32 {
        let b = c.lbu(uncached.wrapping_add(j));
        c.sb(CMD + 0x1c + j, b);
    }
    if !rpc(c, 3, CMD, 0x30, 4)? {
        return Ok(-11);
    }
    Ok(finish(c, flags))
}

/// `long sceLseek64(int fd, long offset, int whence)` (0x42a300): the 64-bit offset goes in
/// `a1`, the 64-bit result comes back in the reply cell.
pub fn sce_lseek64(c: &mut Cpu, fd: u32, offset: u64, whence: u32) -> R<i64> {
    let (slot, flags) = match open_slot(c, fd)? {
        Ok(s) => s,
        Err(e) => return Ok(e as i64),
    };
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    c.sd(CMD + 0x10, offset);
    sw(c, CMD + 0x18, whence);
    sw(c, CMD + 0x1c, slot_index(slot));
    header(c, 8);
    if flags & NO_WAIT != 0 {
        claim_no_wait(c);
    }
    if !rpc(c, 22, CMD, 0x20, 4)? {
        return Ok(-11);
    }
    if !accepted(c) {
        return Ok(-11);
    }
    if flags & NO_WAIT != 0 {
        return Ok(0);
    }
    Ok(c.ld(REPLY) as i64)
}

/// `int sceIoctl(int fd, int request, void *arg)` (0x4288c0): requests 1 to 3 are answered here
/// (any pending no-wait call; the last reply buffer's first word and doubleword), the rest go
/// to the IOP with the 0x400 bytes of `arg`.
pub fn sce_ioctl(c: &mut Cpu, fd: u32, request: u32, arg: u32) -> R<i32> {
    let slot = call_get_fd(c, fd)?;
    sw(c, IOCTL_ARG, arg);
    ensure_init(c)?;
    if slot == 0 || lw(c, slot + 4) == 0 {
        return Ok(-9);
    }
    sw(c, CMD + 0x414, 0);
    sw(c, CMD + 0x418, 0);
    let reply_at = |c: &mut Cpu| {
        let idx = lw(c, REPLY_INDEX);
        REPLY_PAYLOAD.wrapping_add(idx.wrapping_mul(0x440)) | UNCACHED
    };
    match request as i32 {
        1 => {
            let pending = (0..32).any(|i| lw(c, NOWAIT + 4 * i) != u32::MAX);
            sw(c, arg, pending as u32);
            Ok(0)
        }
        2 => {
            let at = reply_at(c);
            let v = lw(c, at);
            sw(c, arg, v);
            Ok(0)
        }
        3 => {
            let at = reply_at(c);
            let v = c.ld(at);
            c.sd(arg, v);
            Ok(0)
        }
        _ => {
            let iop_fd = lw(c, slot);
            sw(c, CMD + 0xc, iop_fd);
            sw(c, CMD + 0x10, request);
            if arg == 0 {
                sw(c, CMD + 0x41c, 0);
            } else {
                sw(c, CMD + 0x41c, BUF);
                copy_bytes(c, CMD + 0x14, arg, BUF);
            }
            header(c, 4);
            if !rpc(c, 5, CMD, 1056, 4)? || !accepted(c) {
                return Ok(-11);
            }
            Ok(reply(c))
        }
    }
}

/// `int sceIoctl2(int fd, int request, void *data, unsigned len, void *out, unsigned outLen)`
/// (0x428c38).
#[allow(clippy::too_many_arguments)]
pub fn sce_ioctl2(
    c: &mut Cpu,
    fd: u32,
    request: u32,
    data: u32,
    len: u32,
    out: u32,
    out_len: u32,
) -> R<i32> {
    let slot = call_get_fd(c, fd)?;
    ensure_init(c)?;
    if slot == 0 || lw(c, slot + 4) == 0 {
        return Ok(-9);
    }
    if len > BUF || out_len > BUF {
        return Ok(-22);
    }
    if data == 0 {
        sw(c, CMD + 0x41c, 0);
    } else {
        ssx3_game_lib::memory::call_memcpy_a(c, CMD + 0x14, data, len)?;
    }
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    sw(c, CMD + 0x10, request);
    sw(c, CMD + 0x41c, len);
    sw(c, CMD + 0x418, out_len);
    sw(c, CMD + 0x414, out);
    header(c, 4);
    if !rpc(c, 26, CMD, 1056, 4)? || !accepted(c) {
        return Ok(-11);
    }
    Ok(reply(c))
}

// ---------------------------------------------------------------------------
// Paths and directories.

/// The common end of the requests with a name: send, check the accept word, the reply.
fn send(c: &mut Cpu, fno: u32, size: u32) -> R<i32> {
    if !rpc(c, fno, CMD, size, 4)? || !accepted(c) {
        return Ok(-11);
    }
    Ok(reply(c))
}

/// `int sceFs_PathCmd(const char *path, int rpc)` (0x428e18, `fileio_callPathRequest`): the
/// request with only a path (remove, rmdir, dopen, chdir, umount, ...).
pub fn sce_fs_path_cmd(c: &mut Cpu, path: u32, fno: u32) -> R<i32> {
    ensure_init(c)?;
    let n = copy_name(c, CMD + 0xc, path).min(BUF - 1);
    header(c, 4);
    send(c, fno, n + 13)
}

/// `int sceDopen(const char *path)` (0x429560).
pub fn sce_dopen(c: &mut Cpu, path: u32) -> R<i32> {
    ensure_init(c)?;
    let slot = gcall(c, FS_ALLOC_FD, NONE)?;
    if slot == 0 {
        return Ok(-19);
    }
    let result = call_sce_fs_path_cmd(c, path, 9)? as i32;
    if result < 0 {
        sw(c, slot + 4, 0);
        return Ok(result);
    }
    sw(c, slot, result as u32);
    Ok(slot_index(slot) as i32)
}

/// `int sceDclose(int dd)` (0x429628).
pub fn sce_dclose(c: &mut Cpu, dd: u32) -> R<i32> {
    let (slot, _) = match open_slot(c, dd)? {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    header(c, 4);
    if !rpc(c, 10, CMD, 20, 4)? {
        return Ok(-11);
    }
    sw(c, slot + 4, 0);
    if !accepted(c) {
        return Ok(-11);
    }
    let result = reply(c);
    Ok(if result < 0 { result } else { 0 })
}

/// `int sceDread(int dd, void *dirent)` (0x429790).
pub fn sce_dread(c: &mut Cpu, dd: u32, dirent: u32) -> R<i32> {
    let (slot, _) = match open_slot(c, dd)? {
        Ok(s) => s,
        Err(e) => return Ok(e),
    };
    let iop_fd = lw(c, slot);
    sw(c, CMD + 0xc, iop_fd);
    sw(c, CMD + 0x10, dirent);
    header(c, 4);
    send(c, 11, 0x20)
}

/// `int sceGetstat(const char *path, void *stat)` (0x4298e8).
pub fn sce_getstat(c: &mut Cpu, path: u32, stat: u32) -> R<i32> {
    ensure_init(c)?;
    let n = copy_name(c, CMD + 0x10, path).min(BUF - 1);
    sw(c, CMD + 0xc, stat);
    header(c, 4);
    send(c, 0xc, n + 17)
}

/// `int sceChstat(const char *path, sFioStat *stat, int mask)` (0x429a88).
pub fn sce_chstat(c: &mut Cpu, path: u32, stat: u32, mask: u32) -> R<i32> {
    ensure_init(c)?;
    let n = copy_name(c, CMD + 0x50, path).min(BUF - 1);
    copy_bytes(c, CMD + 0x10, stat, 0x40);
    sw(c, CMD + 0xc, mask);
    header(c, 4);
    send(c, 13, n + 81)
}

/// `int sceRename(const char *old, const char *new)` (0x429cc8).
pub fn sce_rename(c: &mut Cpu, old: u32, new: u32) -> R<i32> {
    ensure_init(c)?;
    copy_name(c, CMD + 0xc, old);
    copy_name(c, CMD + 0x40c, new);
    header(c, 4);
    send(c, 17, 2060)
}

/// `int sceSync(const char *dev, int flag)` (0x429ed8).
pub fn sce_sync(c: &mut Cpu, dev: u32, flag: u32) -> R<i32> {
    ensure_init(c)?;
    copy_name(c, CMD + 0x14, dev);
    sw(c, CMD + 0x10, flag);
    header(c, 4);
    send(c, 19, 1044)
}

/// `int sceFormat(const char *dev, const char *block, const void *data, int len)` (0x4291b0).
pub fn sce_format(c: &mut Cpu, dev: u32, block: u32, data: u32, len: u32) -> R<i32> {
    ensure_init(c)?;
    copy_name(c, CMD + 0xc, dev);
    if block == 0 {
        c.sb(CMD + 0x40c, 0);
    } else {
        copy_name(c, CMD + 0x40c, block);
    }
    if len as i32 > BUF as i32 {
        return Ok(-7);
    }
    copy_bytes(c, CMD + 0x80c, data, (len as i32).max(0) as u32);
    sw(c, CMD + 0xc0c, len);
    header(c, 4);
    send(c, 0xe, 3088)
}

// ---------------------------------------------------------------------------
// The remaining name and device requests.

/// `int sceMkdir(const char *path, int mode)` (0x428fe0).
pub fn sce_mkdir(c: &mut Cpu, path: u32, mode: u32) -> R<i32> {
    ensure_init(c)?;
    let n = copy_name(c, CMD + 0x10, path).min(BUF - 1);
    sw(c, CMD + 0xc, mode);
    header(c, 4);
    send(c, 7, n + 17)
}

/// `int sceAddDrv(int driver)` (0x429420): fails with -1, not -11.
pub fn sce_add_drv(c: &mut Cpu, driver: u32) -> R<i32> {
    ensure_init(c)?;
    sw(c, CMD + 0xc, driver);
    header(c, 4);
    if !rpc(c, 0xf, CMD, 0x10, 4)? || !accepted(c) {
        return Ok(-1);
    }
    Ok(reply(c))
}

/// `int sceMount(const char *dev, const char *block, int flag, const void *data, int len)`
/// (0x42a070).
pub fn sce_mount(c: &mut Cpu, dev: u32, block: u32, flag: u32, data: u32, len: u32) -> R<i32> {
    ensure_init(c)?;
    copy_name(c, CMD + 0xc, dev);
    copy_name(c, CMD + 0x40c, block);
    if len as i32 > BUF as i32 {
        return Ok(-7);
    }
    copy_bytes(c, CMD + 0x80c, data, (len as i32).max(0) as u32);
    sw(c, CMD + 0xc10, len);
    sw(c, CMD + 0xc0c, flag);
    header(c, 4);
    send(c, 20, 3092)
}

/// `int sceUmount(const char *path)` (0x42a2e0): the path request 21.
pub fn sce_umount(c: &mut Cpu, path: u32) -> R<i32> {
    Ok(call_sce_fs_path_cmd(c, path, 0x15)? as i32)
}

/// `int sceDevctl(const char *dev, int cmd, const void *data, unsigned len, void *out,
/// unsigned outLen)` (0x42a538).
#[allow(clippy::too_many_arguments)]
pub fn sce_devctl(
    c: &mut Cpu,
    dev: u32,
    command: u32,
    data: u32,
    len: u32,
    out: u32,
    out_len: u32,
) -> R<i32> {
    ensure_init(c)?;
    copy_name(c, CMD + 0xc, dev);
    if len > BUF || out_len > BUF {
        return Ok(-22);
    }
    copy_bytes(c, CMD + 0x40c, data, len);
    sw(c, CMD + 0x810, len);
    sw(c, CMD + 0x80c, command);
    sw(c, CMD + 0x818, out_len);
    sw(c, CMD + 0x814, out);
    header(c, 4);
    send(c, 23, 2076)
}

/// `int sceSymlink(const char *old, const char *link)` (0x42a770).
pub fn sce_symlink(c: &mut Cpu, old: u32, link: u32) -> R<i32> {
    ensure_init(c)?;
    copy_name(c, CMD + 0xc, old);
    copy_name(c, CMD + 0x40c, link);
    header(c, 4);
    send(c, 24, 2060)
}

/// `int sceReadlink(const char *link, void *buf, unsigned len)` (0x42a950): at most 0x3ff
/// bytes; the buffer's cache write-back is gone.
pub fn sce_readlink(c: &mut Cpu, link: u32, buf: u32, len: u32) -> R<i32> {
    ensure_init(c)?;
    copy_name(c, CMD + 0x14, link);
    let len = if len >= BUF { BUF - 1 } else { len };
    sw(c, CMD + 0x10, buf);
    sw(c, CMD + 0xc, len);
    header(c, 4);
    send(c, 25, 2060)
}

// ---------------------------------------------------------------------------
// The SIF command handlers.

/// `void sceFs_CallFuncCmdHandler(int cause, sFioCb *cb)` (0x427a60): run the user callback
/// `{fn, arg}` of the file server's callback command (0x80000013), interrupts on again.
pub fn sce_fs_call_func_cmd_handler(c: &mut Cpu, cb: u32) -> R<()> {
    let f = lw(c, cb);
    if f != 0 {
        let arg = lw(c, cb + 4);
        gcall(c, f, [arg])?;
    }
    c.ei();
    Ok(())
}

fn a_sce_fs_call_func_cmd_handler(c: &mut Cpu) {
    adapt(c, e_sce_fs_call_func_cmd_handler)
}

fn e_sce_fs_call_func_cmd_handler(c: &mut Cpu, a: &Args) -> Done {
    let cb = a.w(1);
    sce_fs_call_func_cmd_handler(c, cb)?;
    Ok(Out::VOID)
}

/// `void sceFs_RcvIntrHandler(int *packet)` (0x427590, `fileio_onCompletionCmd`): the IOP's
/// completion command. The reply buffer (read uncached) holds the caller's sema word (negative
/// for a no-wait call), the request, the destination and the size; the result is copied to the
/// caller, then per request the data of the reply (a read's unaligned head and tail, a
/// directory entry, a status block, a device control reply). A waiting caller's semaphore
/// signal is gone (nothing waits); a no-wait call's pending entry is cleared.
pub fn sce_fs_rcv_intr_handler(c: &mut Cpu, packet: u32) -> R<()> {
    let idx = if lw(c, NAMED_BUFFERS) != 0 {
        lw(c, packet + 0xc)
    } else {
        0
    };
    sw(c, REPLY_INDEX, idx);
    let rb = REPLY_BUFS.wrapping_add(idx.wrapping_mul(0x440)) | UNCACHED;
    let sema = lw(c, rb) as i32;
    let request = lw(c, rb + 4);
    let dst = lw(c, rb + 8);
    let size = lw(c, rb + 0xc);
    if sema >= 0 {
        ssx3_game_lib::memory::call_memcpy_a(c, dst, rb + 0x10, size)?;
    }
    match request {
        // A read's unaligned head and tail: {headLen, tailLen, headDst, tailDst, head[64],
        // tail[64]} from +0x14, each byte stored through the uncached and the cached view.
        2 => {
            let fix = rb + 0x14;
            let head_len = lw(c, fix) as i32;
            if head_len > 0 {
                let to = lw(c, fix + 8);
                for i in 0..head_len as u32 {
                    let b = c.lbu(fix + 0x10 + i);
                    c.sb((to | UNCACHED).wrapping_add(i), b);
                    c.sb(to.wrapping_add(i), b);
                }
            }
            let tail_len = lw(c, fix + 4) as i32;
            if tail_len > 0 {
                let to = lw(c, fix + 0xc);
                for i in 0..tail_len as u32 {
                    let b = c.lbu(fix + 0x50 + i);
                    c.sb((to | UNCACHED).wrapping_add(i), b);
                    c.sb(to.wrapping_add(i), b);
                }
            }
        }
        // A directory entry (0x144 bytes) and a status block (0x40 bytes) to the address at +0x14.
        11 | 12 => {
            let to = lw(c, rb + 0x14);
            copy_bytes(c, to, rb + 0x18, if request == 11 { 0x144 } else { 0x40 });
        }
        // Device control, readlink and ioctl2 replies: the length at +0x18 (at most 0x400)
        // of data from +0x1c.
        23 | 25 | 26 => {
            let to = lw(c, rb + 0x14);
            let len = lw(c, rb + 0x18).min(BUF);
            ssx3_game_lib::memory::call_memcpy_a(c, to, rb + 0x1c, len)?;
        }
        _ => {}
    }
    if sema < 0 {
        let pending = 0u32.wrapping_sub(sema as u32);
        for i in 0..32 {
            let e = NOWAIT + 4 * i;
            if lw(c, e) == pending {
                sw(c, e, u32::MAX);
                break;
            }
        }
    }
    Ok(())
}

fn a_sce_fs_rcv_intr_handler(c: &mut Cpu) {
    adapt(c, e_sce_fs_rcv_intr_handler)
}

fn e_sce_fs_rcv_intr_handler(c: &mut Cpu, a: &Args) -> Done {
    let packet = a.w(0);
    sce_fs_rcv_intr_handler(c, packet)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------
// Register adapters.

fn a_sce_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_open(c, a0, a1, a2);
    fin(c, ra, r);
}

fn a_sce_close(c: &mut Cpu) {
    adapt(c, e_sce_close)
}

fn e_sce_close(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    Ok(Out::word(sce_close(c, a0)? as u32))
}

fn a_sce_lseek(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_lseek(c, a0, a1, a2);
    fin(c, ra, r);
}

fn a_sce_read(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_read(c, a0, a1, a2);
    fin(c, ra, r);
}

fn a_sce_write(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_write(c, a0, a1, a2);
    fin(c, ra, r);
}

fn a_sce_lseek64(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (fd, offset, whence) = (arg(c, 0), c.g[A1][0], arg(c, 2));
    if let Ok(v) = sce_lseek64(c, fd, offset, whence) {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_sce_ioctl(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_ioctl(c, a0, a1, a2);
    fin(c, ra, r);
}

fn a_sce_ioctl2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2, a3, a4, a5) = (
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    let r = sce_ioctl2(c, a0, a1, a2, a3, a4, a5);
    fin(c, ra, r);
}

fn a_sce_fs_path_cmd(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1) = (arg(c, 0), arg(c, 1));
    let r = sce_fs_path_cmd(c, a0, a1);
    fin(c, ra, r);
}

fn a_sce_dopen(c: &mut Cpu) {
    adapt(c, e_sce_dopen)
}

fn e_sce_dopen(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    Ok(Out::word(sce_dopen(c, a0)? as u32))
}

fn a_sce_dclose(c: &mut Cpu) {
    adapt(c, e_sce_dclose)
}

fn e_sce_dclose(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    Ok(Out::word(sce_dclose(c, a0)? as u32))
}

fn a_sce_dread(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1) = (arg(c, 0), arg(c, 1));
    let r = sce_dread(c, a0, a1);
    fin(c, ra, r);
}

fn a_sce_getstat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1) = (arg(c, 0), arg(c, 1));
    let r = sce_getstat(c, a0, a1);
    fin(c, ra, r);
}

fn a_sce_chstat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_chstat(c, a0, a1, a2);
    fin(c, ra, r);
}

fn a_sce_rename(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1) = (arg(c, 0), arg(c, 1));
    let r = sce_rename(c, a0, a1);
    fin(c, ra, r);
}

fn a_sce_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1) = (arg(c, 0), arg(c, 1));
    let r = sce_sync(c, a0, a1);
    fin(c, ra, r);
}

fn a_sce_format(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let r = sce_format(c, a0, a1, a2, a3);
    fin(c, ra, r);
}

fn a_sce_mkdir(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1) = (arg(c, 0), arg(c, 1));
    let r = sce_mkdir(c, a0, a1);
    fin(c, ra, r);
}

fn a_sce_add_drv(c: &mut Cpu) {
    adapt(c, e_sce_add_drv)
}

fn e_sce_add_drv(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    Ok(Out::word(sce_add_drv(c, a0)? as u32))
}

fn a_sce_mount(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2, a3, a4) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    let r = sce_mount(c, a0, a1, a2, a3, a4);
    fin(c, ra, r);
}

fn a_sce_umount(c: &mut Cpu) {
    adapt(c, e_sce_umount)
}

fn e_sce_umount(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    Ok(Out::word(sce_umount(c, a0)? as u32))
}

fn a_sce_devctl(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2, a3, a4, a5) = (
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    let r = sce_devctl(c, a0, a1, a2, a3, a4, a5);
    fin(c, ra, r);
}

fn a_sce_symlink(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1) = (arg(c, 0), arg(c, 1));
    let r = sce_symlink(c, a0, a1);
    fin(c, ra, r);
}

fn a_sce_readlink(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (a0, a1, a2) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_readlink(c, a0, a1, a2);
    fin(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
/// sceOpen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_open(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00427d60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_open)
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
        let ra = c.g[RA][0];
        let (a0, a1, a2) = (x0, x1, x2);
        let r = sce_open(c, a0, a1, a2);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceClose called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_close(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00427fe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_close)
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
        let a0 = x0;
        let r = sce_close(c, a0);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceLseek called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_lseek(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00428168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_lseek)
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
        let ra = c.g[RA][0];
        let (a0, a1, a2) = (x0, x1, x2);
        let r = sce_lseek(c, a0, a1, a2);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004283a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_read)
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
        let ra = c.g[RA][0];
        let (a0, a1, a2) = (x0, x1, x2);
        let r = sce_read(c, a0, a1, a2);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceWrite called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00428600;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_write)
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
        let ra = c.g[RA][0];
        let (a0, a1, a2) = (x0, x1, x2);
        let r = sce_write(c, a0, a1, a2);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceFs_PathCmd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_fs_path_cmd(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00428e18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sce_fs_path_cmd)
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
        let (a0, a1) = (x0, x1);
        let r = sce_fs_path_cmd(c, a0, a1);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __malloc_lock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_malloc_lock(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00418ca8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_malloc_lock)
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
        malloc_lock(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// __malloc_unlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_malloc_unlock(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00418d08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_malloc_unlock)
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
        malloc_unlock(c);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceFs_GetFd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_fd(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00427520;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_fd)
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
        let slot = get_fd(ssx3_ee_rt::cpu::sx(x0));
        c.g[V0][0] = sx(slot);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_8ca8, a_malloc_lock, "__malloc_lock"),
    (0x0041_8d08, a_malloc_unlock, "__malloc_unlock"),
    (0x0042_c0d8, a_init_malloc_sema, "libkernl_InitMallocSema"),
    (0x0042_7438, a_fd_sema_init, "sceFs_FdSemaInit"),
    (0x0042_7498, a_alloc_fd, "sceFs_AllocFd"),
    (0x0042_7520, a_get_fd, "sceFs_GetFd"),
    (0x0042_7938, a_sema_init, "sceFs_SemaInit"),
    (0x0042_7988, a_lock, "sceFs_Lock"),
    (0x0042_79b8, a_unlock, "sceFs_Unlock"),
    (0x0042_7a90, a_sce_fs_init, "sceFsInit"),
    (0x0042_7d60, a_sce_open, "sceOpen"),
    (0x0042_7fe8, a_sce_close, "sceClose"),
    (0x0042_8168, a_sce_lseek, "sceLseek"),
    (0x0042_83a0, a_sce_read, "sceRead"),
    (0x0042_8600, a_sce_write, "sceWrite"),
    (0x0042_88c0, a_sce_ioctl, "sceIoctl"),
    (0x0042_8c38, a_sce_ioctl2, "sceIoctl2"),
    (0x0042_8e18, a_sce_fs_path_cmd, "sceFs_PathCmd"),
    (0x0042_9560, a_sce_dopen, "sceDopen"),
    (0x0042_9628, a_sce_dclose, "sceDclose"),
    (0x0042_9790, a_sce_dread, "sceDread"),
    (0x0042_98e8, a_sce_getstat, "sceGetstat"),
    (0x0042_9a88, a_sce_chstat, "sceChstat"),
    (0x0042_9cc8, a_sce_rename, "sceRename"),
    (0x0042_9ed8, a_sce_sync, "sceSync"),
    (0x0042_91b0, a_sce_format, "sceFormat"),
    (0x0042_a300, a_sce_lseek64, "sceLseek64"),
    (0x0042_8fe0, a_sce_mkdir, "sceMkdir"),
    (0x0042_9420, a_sce_add_drv, "sceAddDrv"),
    (0x0042_a070, a_sce_mount, "sceMount"),
    (0x0042_a2e0, a_sce_umount, "sceUmount"),
    (0x0042_a538, a_sce_devctl, "sceDevctl"),
    (0x0042_a770, a_sce_symlink, "sceSymlink"),
    (0x0042_a950, a_sce_readlink, "sceReadlink"),
    (
        0x0042_7a60,
        a_sce_fs_call_func_cmd_handler,
        "sceFs_CallFuncCmdHandler",
    ),
    (
        0x0042_7590,
        a_sce_fs_rcv_intr_handler,
        "sceFs_RcvIntrHandler",
    ),
];

// ---------------------------------------------------------------------------
// Boundary tests against the generated bodies (`fakes::boundary_mapped`).
//
// The old bodies' semaphore, id and cache calls are dropped by `fs_map` (a `CreateSema` answers
// `TOKEN`, so the sema word of a command block is the same on both sides); their calls of the
// lock functions (0x427988/0x4279b8/0x427938/0x427438) and of the cache write-back (0x426358)
// are dropped as well. The callees of the typed functions (the RPC, the descriptor table, the
// rebind check, memcpy, interrupt masks, the sif library) are gated fakes in the override slots,
// answering from words at `GATE` the fixture sets; both sides call them the same way. A reply is
// read from `REPLY` by the typed functions and from a stack word by the old ones: the fixture
// puts the same word in both (the whole stack window below `sp` holds it).
//
// Not compared: the result address word of a command block (`CMD + 4`, the old code's stack
// address against `REPLY`), and the kernel ids the old bodies stored (`0x455214..0x455220`,
// `0x455248..0x455250`).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        Map, boundary_mapped, fake, fall_back, hook, kernel_map, machine,
    };
    use crate::difftest::{DATA, Rng, SP};
    use std::ops::Range;

    const GATE: u32 = DATA + 0x1f_0000;
    const MAGIC: u32 = 0x4653_5359;
    // The words a gated fake answers from.
    const W_RPC: u32 = GATE + 0x10;
    const W_ALLOC: u32 = GATE + 0x14;
    const W_GET: u32 = GATE + 0x18;
    const W_REBIND: u32 = GATE + 0x1c;
    const W_FSINIT: u32 = GATE + 0x20;
    const W_DINTR: u32 = GATE + 0x24;
    const W_BIND: u32 = GATE + 0x28;
    const W_PATH: u32 = GATE + 0x2c;

    const CMD_RESULT: &[Range<u32>] = &[CMD + 4..CMD + 8];
    const CALL_LOCK_IDS: &[Range<u32>] = &[0x0045_5214..0x0045_5220];
    const MALLOC_IDS: &[Range<u32>] = &[0x0045_5248..0x0045_5250];

    fn tid1(_: &mut Cpu) -> u32 {
        1
    }

    /// The old bodies' calls the typed ones do without.
    fn fs_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0042_3da0..=0x0042_3daf => Map::Drop(TOKEN as u64),
            0x0042_7988 | 0x0042_79b8 | 0x0042_7938 | 0x0042_7438 | 0x0042_6358 => Map::Drop(0),
            _ => kernel_map(c, r),
        }
    }

    fn post_word(c: &mut Cpu, at: u32) {
        c.g[V0][0] = sx(c.bus.read32(at));
    }

    macro_rules! gated {
        ($name:ident, $old:path, $target:expr, $post:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let ra = c.g[RA][0] as u32;
                fake(c, $target, ra);
                if c.pc == ra {
                    let post: fn(&mut Cpu) = $post;
                    post(c);
                }
            }
        };
    }

    fn nothing(_: &mut Cpu) {}
    fn p_rpc(c: &mut Cpu) {
        post_word(c, W_RPC)
    }
    fn p_alloc(c: &mut Cpu) {
        post_word(c, W_ALLOC)
    }
    fn p_get(c: &mut Cpu) {
        post_word(c, W_GET)
    }
    fn p_rebind(c: &mut Cpu) {
        post_word(c, W_REBIND)
    }
    fn p_fsinit(c: &mut Cpu) {
        post_word(c, W_FSINIT)
    }
    fn p_dintr(c: &mut Cpu) {
        post_word(c, W_DINTR)
    }
    fn p_bind(c: &mut Cpu) {
        post_word(c, W_BIND)
    }
    fn p_path(c: &mut Cpu) {
        post_word(c, W_PATH)
    }

    gated!(f_rpc, g::f_00426d18__generated, 0x0042_6d18, p_rpc);
    gated!(f_alloc, g::f_00427498__generated, 0x0042_7498, p_alloc);
    gated!(f_get, g::f_00427520__generated, 0x0042_7520, p_get);
    gated!(f_rebind, g::f_00427c98__generated, 0x0042_7c98, p_rebind);
    gated!(f_fsinit, g::f_00427a90__generated, 0x0042_7a90, p_fsinit);
    gated!(f_dintr, g::f_0042c078__generated, 0x0042_c078, p_dintr);
    gated!(f_eintr, g::f_0042c0c0__generated, 0x0042_c0c0, nothing);
    gated!(f_bind, g::f_00426b48__generated, 0x0042_6b48, p_bind);
    gated!(f_initrpc, g::f_00426408__generated, 0x0042_6408, nothing);
    gated!(f_addcmd, g::f_00426020__generated, 0x0042_6020, nothing);
    gated!(f_memcpy, g::f_0041605c__generated, 0x0041_605c, nothing);
    gated!(f_path, g::f_00428e18__generated, 0x0042_8e18, p_path);
    gated!(f_lock, g::f_00427988__generated, 0x0042_7988, nothing);
    gated!(f_unlock, g::f_004279b8__generated, 0x0042_79b8, nothing);
    gated!(f_semainit, g::f_00427938__generated, 0x0042_7938, nothing);
    gated!(f_fdsema, g::f_00427438__generated, 0x0042_7438, nothing);
    gated!(f_flush, g::f_00426358__generated, 0x0042_6358, nothing);

    fn install() {
        let slots: [(u32, fn(&mut Cpu)); 17] = [
            (0x0042_6d18, f_rpc),
            (0x0042_7498, f_alloc),
            (0x0042_7520, f_get),
            (0x0042_7c98, f_rebind),
            (0x0042_7a90, f_fsinit),
            (0x0042_c078, f_dintr),
            (0x0042_c0c0, f_eintr),
            (0x0042_6b48, f_bind),
            (0x0042_6408, f_initrpc),
            (0x0042_6020, f_addcmd),
            (0x0041_605c, f_memcpy),
            (0x0042_8e18, f_path),
            (0x0042_7988, f_lock),
            (0x0042_79b8, f_unlock),
            (0x0042_7938, f_semainit),
            (0x0042_7438, f_fdsema),
            (0x0042_6358, f_flush),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// A machine for one fixture: the gated fakes on (`gate`), the library initialised in three
    /// of four seeds, a random descriptor table, a random pending table, and the reply word on
    /// the stack and in `REPLY`.
    fn fx(c: &mut Cpu, seed: u32, entry: u32, gate: bool) -> Rng {
        let mut r = machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.hooks.thread_id = tid1;
        let b = &mut c.bus;
        b.write32(GATE, if gate { MAGIC } else { 0 });
        b.write32(W_RPC, if seed % 7 == 3 { u32::MAX } else { 0 });
        let slot = DESC + 16 * (seed % 32);
        let alloc = if seed % 6 == 1 {
            0
        } else {
            DESC + 16 * ((seed / 2) % 32)
        };
        b.write32(W_ALLOC, alloc);
        b.write32(W_GET, if seed % 5 == 0 { 0 } else { slot });
        b.write32(W_REBIND, (seed % 8 == 5) as u32);
        b.write32(W_FSINIT, 0);
        b.write32(W_DINTR, seed & 1);
        b.write32(W_BIND, if seed % 11 == 6 { u32::MAX } else { 0 });
        b.write32(
            W_PATH,
            if seed % 4 == 1 {
                u32::MAX - 4
            } else {
                3 + seed % 9
            },
        );
        b.write32(INIT_FLAG, (seed % 4 != 0) as u32);
        b.write32(CLIENT + 0x24, 1 + seed);
        b.write32(NAMED_BUFFERS, (seed % 3 != 0) as u32);
        b.write32(REPLY_INDEX, r.next_u32() % 2);
        for i in 0..32 {
            b.write32(DESC + 16 * i, r.next_u32());
            let f4 = if r.next_u32() % 4 == 0 {
                0
            } else {
                (r.next_u32() & 0xa000_8000) | 0x1000_0000
            };
            b.write32(DESC + 16 * i + 4, f4);
            let free = if seed % 10 == 2 {
                false
            } else {
                r.next_u32() % 3 == 0
            };
            let e = if free { u32::MAX } else { 1 + r.next_u32() % 5 };
            b.write32(NOWAIT + 4 * i, e);
        }
        b.write32(RECV, (seed % 9 != 4) as u32);
        b.write32(RECV + 4, if seed % 2 == 0 { 2 } else { 1 });
        // The reply: the same word in `REPLY` and everywhere on the old bodies' stack frames.
        let x = match seed % 3 {
            0 => r.next_u32() | 0x8000_0000,
            1 => r.next_u32() & 0x7fff_ffff,
            _ => 0,
        };
        b.write32(REPLY, x);
        b.write32(REPLY + 4, x);
        for a in (SP - 0x800..SP).step_by(4) {
            b.write32(a, x);
        }
        r
    }

    /// A path: empty, short or without a NUL in the first 0x400 bytes.
    fn put_path(c: &mut Cpu, r: &mut Rng, at: u32) {
        let len = match r.next_u32() % 3 {
            0 => 0,
            1 => 1 + r.next_u32() % 40,
            _ => 0x400 + r.next_u32() % 8,
        };
        for i in 0..0x420 {
            let b = if i < len {
                1 + (r.next_u32() % 200) as u8
            } else {
                0
            };
            c.bus.write8(at + i, b);
        }
    }

    fn set(c: &mut Cpu, regs: &[(usize, u32)]) {
        for &(reg, v) in regs {
            c.g[reg][0] = sx(v);
        }
    }

    const PATH: u32 = DATA + 0x2000;
    const PATH2: u32 = DATA + 0x3000;
    const BUFFER: u32 = DATA + 0x4000;

    /// Owned by this thread at any depth, or free (depth 0) with a stale owner.
    #[test]
    fn malloc_lock_matches() {
        boundary_mapped(
            a_malloc_lock,
            60,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0041_8ca8, false);
                if seed % 2 == 0 {
                    c.bus.write32(MALLOC_OWNER, 1);
                    c.bus.write32(MALLOC_DEPTH, r.next_u32() % 4);
                } else {
                    let owner = [u32::MAX, 0, 7][(seed / 2 % 3) as usize];
                    c.bus.write32(MALLOC_OWNER, owner);
                    c.bus.write32(MALLOC_DEPTH, 0);
                }
            },
            fs_map,
            &[],
        );
    }

    /// Depth 0 (goes to -1, no release) and 1 to 3 (released at 1).
    #[test]
    fn malloc_unlock_matches() {
        boundary_mapped(
            a_malloc_unlock,
            60,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0041_8d08, false);
                c.bus.write32(MALLOC_OWNER, r.next_u32());
                c.bus.write32(MALLOC_DEPTH, r.next_u32() % 4);
            },
            fs_map,
            &[],
        );
    }

    #[test]
    fn init_malloc_sema_matches() {
        boundary_mapped(
            a_init_malloc_sema,
            20,
            &|c, seed| {
                fx(c, seed, 0x0042_c0d8, false);
            },
            fs_map,
            MALLOC_IDS,
        );
    }

    #[test]
    fn fd_sema_init_matches() {
        boundary_mapped(
            a_fd_sema_init,
            20,
            &|c, seed| {
                fx(c, seed, 0x0042_7438, false);
                // The ids still unset (-1) or made.
                let v = if seed % 2 == 0 { u32::MAX } else { 5 };
                c.bus.write32(0x0045_5218, v);
                c.bus.write32(0x0045_521c, v);
            },
            fs_map,
            CALL_LOCK_IDS,
        );
    }

    #[test]
    fn sema_init_matches() {
        boundary_mapped(
            a_sema_init,
            20,
            &|c, seed| {
                fx(c, seed, 0x0042_7938, false);
                let v = if seed % 2 == 0 { u32::MAX } else { 5 };
                c.bus.write32(0x0045_5214, v);
            },
            fs_map,
            CALL_LOCK_IDS,
        );
    }

    #[test]
    fn lock_matches() {
        boundary_mapped(
            a_lock,
            20,
            &|c, seed| {
                fx(c, seed, 0x0042_7988, false);
                let v = if seed % 2 == 0 { u32::MAX } else { 5 };
                c.bus.write32(0x0045_5214, v);
            },
            fs_map,
            CALL_LOCK_IDS,
        );
    }

    #[test]
    fn unlock_matches() {
        boundary_mapped(
            a_unlock,
            10,
            &|c, seed| {
                fx(c, seed, 0x0042_79b8, false);
            },
            fs_map,
            &[],
        );
    }

    /// Both branches of the table scan: a free entry (marked in use) and none.
    #[test]
    fn alloc_fd_matches() {
        boundary_mapped(
            a_alloc_fd,
            60,
            &|c, seed| {
                fx(c, seed, 0x0042_7498, false);
                let v = if seed % 2 == 0 { u32::MAX } else { 5 };
                c.bus.write32(0x0045_5218, v);
                if seed % 5 == 4 {
                    for i in 0..32 {
                        c.bus.write32(DESC + 16 * i + 4, 0x1000_0000);
                    }
                }
            },
            fs_map,
            CALL_LOCK_IDS,
        );
    }

    /// In range, out of range (`fd >= 32`, negative).
    #[test]
    fn get_fd_matches() {
        boundary_mapped(
            a_get_fd,
            60,
            &|c, seed| {
                fx(c, seed, 0x0042_7520, false);
                let v = if seed % 2 == 0 { u32::MAX } else { 5 };
                c.bus.write32(0x0045_5218, v);
                let fd = [0, 5, 31, 32, 33, 0xffff_ffff, 7][(seed % 7) as usize];
                set(c, &[(A0, fd)]);
            },
            fs_map,
            CALL_LOCK_IDS,
        );
    }

    /// Initialised or not (the old body calls `sceFsInit` only then), accepted or rejected
    /// RPC, rebind needed, no free descriptor, a failing and a passing open, names of every
    /// length.
    #[test]
    fn open_matches() {
        install();
        boundary_mapped(
            a_sce_open,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_7d60, true);
                put_path(c, &mut r, PATH);
                let mask = if seed % 2 == 0 {
                    0xffff_ffff
                } else {
                    0x0000_ffff
                };
                let flags = r.next_u32() & mask;
                set(c, &[(A0, PATH), (A1, flags), (A2, r.next_u32())]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn close_matches() {
        install();
        boundary_mapped(
            a_sce_close,
            120,
            &|c, seed| {
                fx(c, seed, 0x0042_7fe8, true);
                set(c, &[(A0, seed % 32)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn lseek_matches() {
        install();
        boundary_mapped(
            a_sce_lseek,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_8168, true);
                set(c, &[(A0, seed % 32), (A1, r.next_u32()), (A2, seed % 3)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn read_matches() {
        install();
        boundary_mapped(
            a_sce_read,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_83a0, true);
                let (buf, size) = (BUFFER + r.next_u32() % 64, r.next_u32() % 5000);
                set(c, &[(A0, seed % 32), (A1, buf), (A2, size)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    /// Aligned and unaligned buffers (a head of 1 to 15 bytes), sizes shorter than the head and
    /// negative.
    #[test]
    fn write_matches() {
        install();
        boundary_mapped(
            a_sce_write,
            200,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_8600, true);
                for i in 0..0x100 {
                    c.bus.write8(BUFFER + i, r.next_u32() as u8);
                }
                let size = [100, 3, 0, 0xffff_fff0, 16, 1][(r.next_u32() % 6) as usize];
                let buf = BUFFER + r.next_u32() % 20;
                set(c, &[(A0, seed % 32), (A1, buf), (A2, size)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn lseek64_matches() {
        install();
        boundary_mapped(
            a_sce_lseek64,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_a300, true);
                set(c, &[(A0, seed % 32), (A2, seed % 3)]);
                c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
            fs_map,
            CMD_RESULT,
        );
    }

    /// Requests 1, 2, 3 and others, a null argument, any pending call or none.
    #[test]
    fn ioctl_matches() {
        install();
        boundary_mapped(
            a_sce_ioctl,
            200,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_88c0, true);
                for i in 0..0x400 {
                    c.bus.write8(BUFFER + i, r.next_u32() as u8);
                }
                let req = [1, 2, 3, 4, 0, 0xffff_ffff, 7][(seed % 7) as usize];
                // A null argument for requests 1 to 3 would store at address 0.
                let null = r.next_u32() % 5 == 0 && !(1..=3).contains(&req);
                let arg = if null { 0 } else { BUFFER };
                set(c, &[(A0, seed % 32), (A1, req), (A2, arg)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn ioctl2_matches() {
        install();
        boundary_mapped(
            a_sce_ioctl2,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_8c38, true);
                let len = [0, 10, 0x400, 0x401, 0x1000][(r.next_u32() % 5) as usize];
                let out_len = [0, 7, 0x400, 0x401][(r.next_u32() % 4) as usize];
                let data = if r.next_u32() % 4 == 0 { 0 } else { BUFFER };
                let request = r.next_u32();
                set(
                    c,
                    &[
                        (A0, seed % 32),
                        (A1, request),
                        (A2, data),
                        (A3, len),
                        (T0, BUFFER + 0x800),
                        (T1, out_len),
                    ],
                );
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn path_cmd_matches() {
        install();
        boundary_mapped(
            a_sce_fs_path_cmd,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_8e18, true);
                put_path(c, &mut r, PATH);
                let fno = [6, 8, 9, 16, 18, 21][(seed % 6) as usize];
                set(c, &[(A0, PATH), (A1, fno)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn dopen_matches() {
        install();
        boundary_mapped(
            a_sce_dopen,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_9560, true);
                put_path(c, &mut r, PATH);
                set(c, &[(A0, PATH)]);
            },
            fs_map,
            &[],
        );
    }

    #[test]
    fn dclose_matches() {
        install();
        boundary_mapped(
            a_sce_dclose,
            120,
            &|c, seed| {
                fx(c, seed, 0x0042_9628, true);
                set(c, &[(A0, seed % 32)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn dread_matches() {
        install();
        boundary_mapped(
            a_sce_dread,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_9790, true);
                let dirent = BUFFER + r.next_u32() % 64;
                set(c, &[(A0, seed % 32), (A1, dirent)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn getstat_matches() {
        install();
        boundary_mapped(
            a_sce_getstat,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_98e8, true);
                put_path(c, &mut r, PATH);
                set(c, &[(A0, PATH), (A1, BUFFER)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn chstat_matches() {
        install();
        boundary_mapped(
            a_sce_chstat,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_9a88, true);
                put_path(c, &mut r, PATH);
                for i in 0..0x40 {
                    c.bus.write8(BUFFER + i, r.next_u32() as u8);
                }
                let mask = r.next_u32();
                set(c, &[(A0, PATH), (A1, BUFFER), (A2, mask)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn rename_matches() {
        install();
        boundary_mapped(
            a_sce_rename,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_9cc8, true);
                put_path(c, &mut r, PATH);
                put_path(c, &mut r, PATH2);
                set(c, &[(A0, PATH), (A1, PATH2)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn sync_matches() {
        install();
        boundary_mapped(
            a_sce_sync,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_9ed8, true);
                put_path(c, &mut r, PATH);
                let flag = r.next_u32();
                set(c, &[(A0, PATH), (A1, flag)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    /// A null and a real block device, data lengths from negative to over the limit.
    #[test]
    fn format_matches() {
        install();
        boundary_mapped(
            a_sce_format,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_91b0, true);
                put_path(c, &mut r, PATH);
                put_path(c, &mut r, PATH2);
                for i in 0..0x420 {
                    c.bus.write8(BUFFER + i, r.next_u32() as u8);
                }
                let len = [0, 5, 0x400, 0x401, 0xffff_fffe, 100][(r.next_u32() % 6) as usize];
                let block = if r.next_u32() % 3 == 0 { 0 } else { PATH2 };
                set(c, &[(A0, PATH), (A1, block), (A2, BUFFER), (A3, len)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    /// The initialisation: a failing and a passing bind, interrupts on or off, a failing and a
    /// passing version call, and the version words (the server names reply buffers or not).
    #[test]
    fn fs_init_matches() {
        install();
        boundary_mapped(
            a_sce_fs_init,
            120,
            &|c, seed| {
                fx(c, seed, 0x0042_7a90, true);
                c.bus.write32(RECV, 0x1234_5678 ^ seed);
            },
            fs_map,
            &[],
        );
    }

    #[test]
    fn call_func_cmd_handler_matches() {
        install();
        boundary_mapped(
            a_sce_fs_call_func_cmd_handler,
            40,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_7a60, true);
                let cb = DATA + 0x5000;
                // A callback at a fake address, or none.
                let f = if seed % 3 == 0 {
                    0
                } else {
                    crate::difftest::fakes::FAKE
                };
                c.bus.write32(cb, f);
                c.bus.write32(cb + 4, r.next_u32());
                let cause = r.next_u32();
                set(c, &[(A0, cause), (A1, cb)]);
            },
            fs_map,
            &[],
        );
    }

    /// Every request kind (read, directory entry, status, devctl, readlink, ioctl2, others), a
    /// waiting and a no-wait caller (matching a pending entry or not), one or two reply buffers.
    #[test]
    fn rcv_intr_handler_matches() {
        install();
        boundary_mapped(
            a_sce_fs_rcv_intr_handler,
            240,
            &|c, seed| {
                // The old body dispatches through the jump table in the game image.
                crate::difftest::elf_image(c);
                let mut r = fx(c, seed, 0x0042_7590, true);
                let packet = DATA + 0x6000;
                c.bus.write32(packet + 0xc, r.next_u32() % 2);
                for idx in 0..2 {
                    let rb = REPLY_BUFS + idx * 0x440;
                    for i in 0..0x440 / 4 {
                        c.bus.write32(rb + 4 * i, r.next_u32());
                    }
                    let sema = match r.next_u32() % 3 {
                        0 => 1 + r.next_u32() % 100,
                        1 => 0u32.wrapping_sub(1 + r.next_u32() % 6),
                        _ => 0,
                    };
                    let request = [2, 11, 12, 23, 25, 26, 0, 4, 40][(r.next_u32() % 9) as usize];
                    c.bus.write32(rb, sema);
                    c.bus.write32(rb + 4, request);
                    c.bus.write32(rb + 8, BUFFER + 0x1000);
                    c.bus.write32(rb + 0xc, r.next_u32() % 0x80);
                    c.bus.write32(rb + 0x14, BUFFER + 0x2000);
                    if request == 2 {
                        // Head and tail fix-ups: lengths from negative to 64, destinations in RAM.
                        let lens = [0xffff_fffe, 0, 1, 7, 64];
                        c.bus.write32(rb + 0x14, lens[(r.next_u32() % 5) as usize]);
                        c.bus.write32(rb + 0x18, lens[(r.next_u32() % 5) as usize]);
                        c.bus
                            .write32(rb + 0x1c, BUFFER + 0x3000 + r.next_u32() % 16);
                        c.bus
                            .write32(rb + 0x20, BUFFER + 0x4000 + r.next_u32() % 16);
                    }
                    if request >= 23 {
                        let lens = [0, 20, 0x400, 0x401, 0x5000];
                        c.bus.write32(rb + 0x18, lens[(r.next_u32() % 5) as usize]);
                    }
                }
            },
            fs_map,
            &[],
        );
    }

    #[test]
    fn mkdir_matches() {
        install();
        boundary_mapped(
            a_sce_mkdir,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_8fe0, true);
                put_path(c, &mut r, PATH);
                let mode = r.next_u32();
                set(c, &[(A0, PATH), (A1, mode)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    /// Failure answers -1 (rejected send and zero accept word).
    #[test]
    fn add_drv_matches() {
        install();
        boundary_mapped(
            a_sce_add_drv,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_9420, true);
                let drv = r.next_u32();
                set(c, &[(A0, drv)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn mount_matches() {
        install();
        boundary_mapped(
            a_sce_mount,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_a070, true);
                put_path(c, &mut r, PATH);
                put_path(c, &mut r, PATH2);
                for i in 0..0x420 {
                    c.bus.write8(BUFFER + i, r.next_u32() as u8);
                }
                let len = [0, 5, 0x400, 0x401, 0xffff_fffe, 100][(r.next_u32() % 6) as usize];
                let flag = r.next_u32();
                set(
                    c,
                    &[(A0, PATH), (A1, PATH2), (A2, flag), (A3, BUFFER), (T0, len)],
                );
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn umount_matches() {
        install();
        boundary_mapped(
            a_sce_umount,
            60,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_a2e0, true);
                put_path(c, &mut r, PATH);
                set(c, &[(A0, PATH)]);
            },
            fs_map,
            &[],
        );
    }

    #[test]
    fn devctl_matches() {
        install();
        boundary_mapped(
            a_sce_devctl,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_a538, true);
                put_path(c, &mut r, PATH);
                for i in 0..0x420 {
                    c.bus.write8(BUFFER + i, r.next_u32() as u8);
                }
                let len = [0, 10, 0x400, 0x401, 0x1000][(r.next_u32() % 5) as usize];
                let out_len = [0, 7, 0x400, 0x401][(r.next_u32() % 4) as usize];
                let command = r.next_u32();
                set(
                    c,
                    &[
                        (A0, PATH),
                        (A1, command),
                        (A2, BUFFER),
                        (A3, len),
                        (T0, BUFFER + 0x800),
                        (T1, out_len),
                    ],
                );
            },
            fs_map,
            CMD_RESULT,
        );
    }

    #[test]
    fn symlink_matches() {
        install();
        boundary_mapped(
            a_sce_symlink,
            120,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_a770, true);
                put_path(c, &mut r, PATH);
                put_path(c, &mut r, PATH2);
                set(c, &[(A0, PATH), (A1, PATH2)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }

    /// Lengths under, at and over the 0x3ff limit.
    #[test]
    fn readlink_matches() {
        install();
        boundary_mapped(
            a_sce_readlink,
            160,
            &|c, seed| {
                let mut r = fx(c, seed, 0x0042_a950, true);
                put_path(c, &mut r, PATH);
                let len = [0, 20, 0x3ff, 0x400, 0x5000][(r.next_u32() % 5) as usize];
                set(c, &[(A0, PATH), (A1, BUFFER), (A2, len)]);
            },
            fs_map,
            CMD_RESULT,
        );
    }
}
