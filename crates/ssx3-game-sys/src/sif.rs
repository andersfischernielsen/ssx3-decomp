//! libsif's tail without the kernel (cluster n2, list `list-n2-sif.txt`): the multi-client RPC
//! calls (`sceSifMBindRpc`, `sceSifMCallRpc`, `sceSifMTermRpc`), `sceSifGetOtherData`,
//! `sceSifRpcLoop` and the interrupt-context mask wrappers.
//!
//! What the kernel services became:
//!
//! * The client's lock semaphore (`client + 0x28`, count 1) and the per-call reply semaphore
//!   (`client + 0x8`) are gone. Neither id is written any more: both words hold `-1`
//!   ("no semaphore"; the reply handler `libmrpc_RequestEnd` tests the reply semaphore for
//!   `>= 0`).
//! * "Wait for the reply" reads the answer. `sceSifMBindRpc` and `sceSifMCallRpc` first offer the
//!   request to `Hooks::sif_rpc` (`SifRpc::Bind` / `SifRpc::Call`), which the machine answers at
//!   once (`game/lib/sifrpc.rs`); the client is left as the reply handler would leave it. Only
//!   while the recompiled IOP serves RPCs (the hook declines) the packet goes out through
//!   `sceSifSendCmd`; then the reply handler has to have run inside the send (it clears
//!   `client + 0`, the outstanding packet), and a client whose reply has not arrived halts with
//!   a message: nothing can deliver it while this function holds the machine.
//! * `sceSifGetOtherData` sends the same packet and no longer waits (the reply handler copies
//!   the block and signals a semaphore that is not there).
//! * `sceSifRpcLoop` is an IOP-style server loop: it runs the queued requests and sleeps while
//!   the queue is empty. The sleep is time passing for a register-level caller (bounded: it
//!   cannot give the machine to another job) and a yield for the job form
//!   ([`sce_sif_rpc_loop_job`], [`rpc_loop_job`]), which serves the queue for ever.
//! * `iEnableIntc`/`iDisableIntc`/`iEnableDmac`/`iDisableDmac` go through `Hooks::irq_enable`.
//!
//! Not rewritten (the scan attributed them to kernel services, but their old bodies use none):
//! `sceSifAllocIopHeap` (0x42aba0: one `sceSifCallRpc`, already typed over `Hooks::sif_rpc`) and
//! `__cmpsf2` (0x413860: the soft-float unpack and compare helpers).

#[cfg(test)]
const MRPC_GET_PACKET: u32 = 0x0040_b208;
use ssx3_ee_rt::cpu::{SifRpc, reg::*, sx};
use ssx3_ee_rt::exec::Ctx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Firmware, Time};
use std::future::Future;
use std::pin::Pin;

use crate::abi;
use crate::call::{Unwound, gcall};
use crate::waits::{At, MAX_WAIT, SCANLINE, pass_scanline, pass_scanlines};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still register-level (called through `gcall`). -------------------------

const RPC_GET_PACKET: u32 = 0x0042_65d0;
const RPC_FREE_PACKET: u32 = 0x0042_6678;
const SEND_CMD: u32 = 0x0042_61b0;
const WRITEBACK: u32 = 0x0042_6358;
const PRINTF: u32 = 0x0042_5c60;
const GET_NEXT_REQUEST: u32 = 0x0042_71d8;
const EXEC_REQUEST: u32 = 0x0042_7230;

// --- Game data. -------------------------------------------------------------------------------

/// The multi-client RPC packet pool (`libmrpc_GetPacket`'s argument).
const MRPC_POOL: u32 = 0x0052_8fc0;
/// The RPC state `sceSifRpc_GetPacket` takes its packets from.
const SIF_RPC_STATE: u32 = 0x0052_d680;
/// `"mode must be 0 in this version."`
const STR_MODE: u32 = 0x0049_8178;
/// The alignment messages and their file name argument.
const STR_SEND_ALIGN: u32 = 0x0049_81a0;
const STR_RECV_ALIGN: u32 = 0x0049_81e8;
const STR_FILE: u32 = 0x0049_81d8;

// Client block words (`sceSifMClient`).
const C_PACKET: u32 = 0x00;
const C_SERIAL: u32 = 0x04;
const C_REPLY_SEMA: u32 = 0x08;
const C_RPC: u32 = 0x10;
const C_BUFF: u32 = 0x14;
const C_CBUFF: u32 = 0x18;
const C_END_FUNC: u32 = 0x1c;
const C_END_PARAM: u32 = 0x20;
const C_SERVER: u32 = 0x24;
const C_LOCK_SEMA: u32 = 0x28;
const C_RETURN: u32 = 0x2c;
const C_BIND1: u32 = 0x30;
const C_BIND2: u32 = 0x34;
const C_BIND3: u32 = 0x38;

// Request packet words (`sSifRpcPkt`).
const P_SELF: u32 = 0x14;
const P_SERIAL: u32 = 0x18;
const P_CLIENT: u32 = 0x1c;
const P_FNO: u32 = 0x20;
const P_ARG0: u32 = 0x24;
const P_ARG1: u32 = 0x28;
const P_ARG2: u32 = 0x2c;
const P_WAIT: u32 = 0x30;
const P_SERVER: u32 = 0x34;

const NO_SEMA: u32 = 0xffff_ffff;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v)
}

/// Stop the machine with a message.
fn halt(c: &mut Cpu, pc: u32, what: &str) {
    (c.hooks.fatal)(c, pc, what)
}

/// The adapter epilogue: result in `v0`, back to the caller (`ra` is put back: `gcall` set it).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        abi::set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `sceSifSendCmd(cmd, pkt, 0x40, a3, t0, t1)`: the request packet of a multi-client command.
fn send_cmd(c: &mut Cpu, cmd: u32, pkt: u32, a3: u32, t0: u32, t1: u32) -> R<u32> {
    c.g[T0][0] = sx(t0);
    c.g[T1][0] = sx(t1);
    gcall(c, SEND_CMD, [cmd, pkt, 0x40, a3])
}

/// The wait for a reply, as far as it can be: the reply handler (`libmrpc_RequestEnd`) clears
/// the client's packet word when it has run. A reply that has not come can not come while this
/// function holds the machine.
fn reply_arrived(c: &mut Cpu, client: u32, pc: u32, what: &str) {
    if rd32(c, client + C_PACKET) != 0 {
        halt(c, pc, what);
    }
}

// =============================================================================================
// Interrupt-context mask wrappers.

/// `iEnableIntc(line)` (0x424a20), `iDisableIntc` (0x424a40), `iEnableDmac` (0x424a60),
/// `iDisableDmac` (0x424a80): forward `n` to the kernel's interrupt-context mask call, now
/// `Hooks::irq_enable`; its answer (the mask changed) is the result.
pub fn irq_mask(c: &mut Cpu, dmac: bool, n: u32, on: bool) -> u32 {
    (c.hooks.irq_enable)(c, dmac, n, on) as u32
}

fn irq_a(c: &mut Cpu, dmac: bool, on: bool) {
    let n = abi::arg(c, 0);
    let r = irq_mask(c, dmac, n, on);
    abi::set_ret(c, r);
    abi::ret(c);
}
fn i_enable_intc_a(c: &mut Cpu) {
    irq_a(c, false, true)
}
fn i_disable_intc_a(c: &mut Cpu) {
    irq_a(c, false, false)
}
fn i_enable_dmac_a(c: &mut Cpu) {
    irq_a(c, true, true)
}
fn i_disable_dmac_a(c: &mut Cpu) {
    irq_a(c, true, false)
}

// =============================================================================================
// sceSifGetOtherData.

/// `int sceSifGetOtherData(rd, src, dst, size, mode)` (0x4268f0): ask the IOP to copy `size`
/// bytes at IOP address `src` to `dst`. Takes a packet from the RPC state (-1 when none), links
/// it to the receive data `rd` (packet at +0, its id at +4), fills the source, destination and
/// size (packet +0x20..+0x28) and the client (+0x1c) and sends command 0x8000000c. A failed
/// send frees the packet (-2). Without mode bit 0 the old body created a semaphore, stored its
/// id at `rd + 8` and waited for the end handler to signal it (-3 when it could not be
/// created); `rd + 8` now holds -1 in both modes and the send is not waited for.
pub fn sce_sif_get_other_data(
    c: &mut Cpu,
    rd: u32,
    src: u32,
    dst: u32,
    size: u32,
    _mode: u32,
) -> R<u32> {
    let pkt = gcall(c, RPC_GET_PACKET, [SIF_RPC_STATE])?;
    if pkt == 0 {
        return Ok(NO_SEMA);
    }
    let id = rd32(c, pkt + 0x18);
    wr32(c, rd, pkt);
    wr32(c, rd + 4, id);
    wr32(c, pkt + 0x20, src);
    wr32(c, pkt + 0x24, dst);
    wr32(c, pkt + 0x28, size);
    wr32(c, pkt + 0x14, pkt);
    wr32(c, pkt + 0x1c, rd);
    wr32(c, rd + 8, NO_SEMA);
    if send_cmd(c, 0x8000_000c, pkt, 0, 0, 0)? == 0 {
        gcall(c, RPC_FREE_PACKET, [pkt])?;
        return Ok(-2i32 as u32);
    }
    Ok(0)
}

fn sce_sif_get_other_data_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rd, src, dst, size, mode) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
        abi::arg(c, 4),
    );
    let r = sce_sif_get_other_data(c, rd, src, dst, size, mode);
    done(c, ra, r);
}

// =============================================================================================
// Multi-client RPC.

/// `int sceSifMBindRpc(client, rpc, mode, p1, p2, p3)` (0x40b400): bind `client` to server `rpc`
/// with the bind parameters `p1..p3`. A mode other than 0 prints a message (-1). The machine
/// answers the bind at once (the client then holds the server and buffer words of the reply and
/// no outstanding packet); otherwise the bind packet (command 0x80000019) is sent: no packet
/// -1, send failed -2. The client's lock semaphore (the old body took it and kept it while the
/// bind succeeded) is gone.
pub fn sce_sif_mbind_rpc(
    c: &mut Cpu,
    client: u32,
    rpc: u32,
    mode: u32,
    p1: u32,
    p2: u32,
    p3: u32,
) -> R<u32> {
    if mode != 0 {
        gcall(c, PRINTF, [STR_MODE])?;
        return Ok(NO_SEMA);
    }
    wr32(c, client + C_LOCK_SEMA, NO_SEMA);
    wr32(c, client + C_RPC, rpc);
    wr32(c, client + C_SERVER, 0);
    wr32(c, client + C_BIND1, p1);
    wr32(c, client + C_BIND2, p2);
    wr32(c, client + C_BIND3, p3);
    if let Some([serve, buff, cbuff]) = (c.hooks.sif_rpc)(c, SifRpc::Bind { server: rpc }) {
        wr32(c, client + C_SERVER, serve);
        wr32(c, client + C_BUFF, buff);
        wr32(c, client + C_CBUFF, cbuff);
        wr32(c, client + C_PACKET, 0);
        wr32(c, client + C_REPLY_SEMA, NO_SEMA);
        return Ok(0);
    }
    let pkt = call_libmrpc_get_packet_a(c, MRPC_POOL)?;
    if pkt == 0 {
        return Ok(NO_SEMA);
    }
    let serial = rd32(c, pkt + P_SERIAL);
    wr32(c, client + C_PACKET, pkt);
    wr32(c, client + C_SERIAL, serial);
    wr32(c, pkt + P_FNO, rpc);
    wr32(c, pkt + P_ARG0, p1);
    wr32(c, pkt + P_ARG1, p2);
    wr32(c, pkt + P_ARG2, p3);
    wr32(c, pkt + P_SELF, pkt);
    wr32(c, pkt + P_CLIENT, client);
    wr32(c, client + C_REPLY_SEMA, NO_SEMA);
    if send_cmd(c, 0x8000_0019, pkt, 0, 0, 0)? == 0 {
        call_libmrpc_free_packet_a(c, pkt)?;
        return Ok(-2i32 as u32);
    }
    reply_arrived(
        c,
        client,
        0x0040_b564,
        "sceSifMBindRpc: no reply to the bind packet (waited on a semaphore)",
    );
    Ok(0)
}

fn sce_sif_mbind_rpc_a(c: &mut Cpu) {
    adapt(c, sce_sif_mbind_rpc_a_entry)
}

fn sce_sif_mbind_rpc_a_entry(c: &mut Cpu, args: &Args) -> Done {
    let a = [
        args.w(0),
        args.w(1),
        args.w(2),
        args.w(3),
        args.w(4),
        args.w(5),
    ];
    Ok(Out::word(sce_sif_mbind_rpc(
        c, a[0], a[1], a[2], a[3], a[4], a[5],
    )?))
}

/// `int sceSifMCallRpc(client, fno, mode, send, ssize, recv, rsize, end_func, end_param)`
/// (0x40b6d0): call function `fno` of the bound server. A mode other than 0 prints a message
/// (-1; the old body's fire-and-forget arm for mode bit 0 is unreachable behind that check and
/// is not carried over). The send and receive buffers must be 64-byte aligned (a message, -1).
/// The machine runs the call at once (the reply is in `recv`, the end function has run, the
/// client has no outstanding packet); otherwise the call packet (command 0x8000001a) is sent
/// after writing the cache back over both buffers: no packet -1, send failed -2. The client's
/// lock semaphore, taken after the mode check, is gone.
#[allow(clippy::too_many_arguments)]
pub fn sce_sif_mcall_rpc(
    c: &mut Cpu,
    client: u32,
    fno: u32,
    mode: u32,
    send: u32,
    ssize: u32,
    recv: u32,
    rsize: u32,
    end_func: u32,
    end_param: u32,
) -> R<u32> {
    if mode != 0 {
        gcall(c, PRINTF, [STR_MODE])?;
        return Ok(NO_SEMA);
    }
    if send & 0x3f != 0 {
        gcall(c, PRINTF, [STR_SEND_ALIGN, STR_FILE, send])?;
        return Ok(NO_SEMA);
    }
    if recv & 0x3f != 0 {
        gcall(c, PRINTF, [STR_RECV_ALIGN, STR_FILE, recv])?;
        return Ok(NO_SEMA);
    }
    wr32(c, client + C_LOCK_SEMA, NO_SEMA);
    let serve = rd32(c, client + C_SERVER);
    let op = SifRpc::Call {
        serve,
        fno,
        send,
        ssize,
        recv,
        rsize,
    };
    if (c.hooks.sif_rpc)(c, op).is_some() {
        wr32(c, client + C_END_FUNC, end_func);
        wr32(c, client + C_END_PARAM, end_param);
        wr32(c, client + C_PACKET, 0);
        wr32(c, client + C_REPLY_SEMA, NO_SEMA);
        if end_func != 0 {
            gcall(c, end_func, [end_param])?;
        }
        return Ok(0);
    }
    let pkt = call_libmrpc_get_packet_a(c, MRPC_POOL)?;
    if pkt == 0 {
        return Ok(NO_SEMA);
    }
    let serial = rd32(c, pkt + P_SERIAL);
    wr32(c, client + C_END_PARAM, end_param);
    wr32(c, client + C_SERIAL, serial);
    wr32(c, client + C_PACKET, pkt);
    wr32(c, client + C_END_FUNC, end_func);
    wr32(c, pkt + P_FNO, fno);
    wr32(c, pkt + P_SELF, pkt);
    wr32(c, pkt + P_ARG0, ssize);
    wr32(c, pkt + P_ARG1, recv);
    wr32(c, pkt + P_ARG2, rsize);
    wr32(c, pkt + P_CLIENT, client);
    let server = rd32(c, client + C_SERVER);
    wr32(c, pkt + P_SERVER, server);
    // Write the cache back over what goes out and what comes in (once, over the larger size,
    // when they are the same buffer).
    if send != recv {
        if (ssize as i32) > 0 {
            gcall(c, WRITEBACK, [send, ssize])?;
        }
        if (rsize as i32) > 0 {
            gcall(c, WRITEBACK, [recv, rsize])?;
        }
    } else {
        let n = if (ssize as i32) < (rsize as i32) {
            rsize
        } else {
            ssize
        };
        gcall(c, WRITEBACK, [send, n])?;
    }
    wr32(c, pkt + P_WAIT, 1);
    wr32(c, client + C_REPLY_SEMA, NO_SEMA);
    let dest = rd32(c, client + C_BUFF);
    if send_cmd(c, 0x8000_001a, pkt, send, dest, ssize)? == 0 {
        call_libmrpc_free_packet_a(c, pkt)?;
        return Ok(-2i32 as u32);
    }
    reply_arrived(
        c,
        client,
        0x0040_b8f8,
        "sceSifMCallRpc: no reply to the call packet (waited on a semaphore)",
    );
    Ok(0)
}

fn sce_sif_mcall_rpc_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a: Vec<u32> = (0..8).map(|i| abi::arg(c, i)).collect();
    // The ninth argument is the caller's `sp[0]`.
    let sp = c.g[SP][0] as u32;
    let end_param = rd32(c, sp);
    let r = sce_sif_mcall_rpc(c, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], end_param);
    done(c, ra, r);
}

/// `int sceSifMTermRpc(client, mode)` (0x40b5b0): end the client's binding. A mode other than 0
/// prints a message (-1). Takes a packet (-1 when none), sends the terminate command
/// (0x8000001d): a failed send frees the packet (-2); once the reply has arrived the result is
/// the reply word (`client + 0x2c`). There is no terminate op on `Hooks::sif_rpc`, so this runs
/// through the packet and halts when the reply has not arrived. The client's lock semaphore
/// (deleted here by the old body) is gone.
pub fn sce_sif_mterm_rpc(c: &mut Cpu, client: u32, mode: u32) -> R<u32> {
    if mode != 0 {
        gcall(c, PRINTF, [STR_MODE])?;
        return Ok(NO_SEMA);
    }
    let pkt = call_libmrpc_get_packet_a(c, MRPC_POOL)?;
    if pkt == 0 {
        return Ok(NO_SEMA);
    }
    let serial = rd32(c, pkt + P_SERIAL);
    let rpc = rd32(c, client + C_RPC);
    wr32(c, client + C_PACKET, pkt);
    wr32(c, client + C_SERIAL, serial);
    wr32(c, pkt + P_FNO, rpc);
    wr32(c, pkt + P_SELF, pkt);
    wr32(c, pkt + P_CLIENT, client);
    let server = rd32(c, client + C_SERVER);
    wr32(c, pkt + P_ARG0, server);
    wr32(c, client + C_REPLY_SEMA, NO_SEMA);
    if send_cmd(c, 0x8000_001d, pkt, 0, 0, 0)? == 0 {
        call_libmrpc_free_packet_a(c, pkt)?;
        return Ok(-2i32 as u32);
    }
    reply_arrived(
        c,
        client,
        0x0040_b6a0,
        "sceSifMTermRpc: no reply to the terminate packet (waited on a semaphore)",
    );
    Ok(rd32(c, client + C_RETURN))
}

fn sce_sif_mterm_rpc_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (client, mode) = (abi::arg(c, 0), abi::arg(c, 1));
    let r = sce_sif_mterm_rpc(c, client, mode);
    done(c, ra, r);
}

// =============================================================================================
// sceSifRpcLoop.

/// Where `sceSifRpcLoop` slept (its `SleepThread` call): the head of its waits.
const RPC_LOOP_SLEEP: u32 = 0x0042_7428;

/// A request has come into the queue (`sceSifRpc_RequestCall` set its head): what woke the old
/// loop's thread (`iWakeupThread`).
fn queue_has_request(c: &mut Cpu, queue: u32) -> bool {
    rd32(c, queue + Q_HEAD) != 0
}

/// `void sceSifRpcLoop(queue)` (0x4273f8): an IOP-style RPC server loop: take the next request
/// of the data queue (`sceSifGetNextRequest`), run it (`sceSifExecRequest`), and when the queue
/// is empty sleep until a request comes in. The sleep lets time pass (a scanline a round,
/// delivering what falls due: the SIF command handler queues the requests) until the queue has
/// a request; this caller cannot give the machine to another job, so after about a second
/// without one it halts with a message. The loop never returns. Typed job code (or a thread
/// whose entry this is) runs [`sce_sif_rpc_loop_job`] instead. (The old body entered at
/// `GetNextRequest`; the first `ExecRequest` before it was never reached.)
pub fn sce_sif_rpc_loop(c: &mut Cpu, queue: u32) -> R<()> {
    loop {
        let req = call_sce_sif_get_next_request_a(c, queue)?;
        if req != 0 {
            call_sce_sif_exec_request_a(c, req)?;
            continue;
        }
        let mut round = 0;
        loop {
            if !wait_tick(
                c,
                &mut round,
                RPC_LOOP_SLEEP,
                "sceSifRpcLoop: no request comes (a register-level loop cannot sleep)",
            ) {
                return Err(Unwound);
            }
            if queue_has_request(c, queue) {
                break;
            }
        }
    }
}

/// [`sce_sif_rpc_loop`] as a job's body: the sleep on an empty queue is a yield (the other jobs
/// run, time passes as the frame driver moves it) until a request comes in. Serves for ever;
/// ends only when a callee unwinds.
pub async fn sce_sif_rpc_loop_job(cx: &mut Ctx, queue: u32) {
    loop {
        let Ok(req) = gcall(cx.cpu(), GET_NEXT_REQUEST, [queue]) else {
            return;
        };
        if req != 0 {
            if gcall(cx.cpu(), EXEC_REQUEST, [req]).is_err() {
                return;
            }
            continue;
        }
        loop {
            cx.yield_now().await;
            if queue_has_request(cx.cpu(), queue) {
                break;
            }
        }
    }
}

/// A thread whose entry is `sceSifRpcLoop` (the queue in `a0`) as a job: what the kernel's
/// thread table registers for that entry (`ssx3_ps2::kernel::register_thread_job`).
pub fn rpc_loop_job(mut cx: Ctx) -> Pin<Box<dyn Future<Output = ()>>> {
    Box::pin(async move {
        let queue = cx.cpu().g[A0][0] as u32;
        sce_sif_rpc_loop_job(&mut cx, queue).await;
    })
}

fn sce_sif_rpc_loop_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let queue = abi::arg(c, 0);
    let r = sce_sif_rpc_loop(c, queue).map(|_| 0);
    done(c, ra, r);
}

// =============================================================================================
// libmrpc_RequestEnd.

/// `void libmrpc_RequestEnd(reply)` (0x40b2d0): the SIF command handler for the multi-client
/// RPC replies. By the code at `reply + 0x20`: `0x8000001a` (call done) runs the client's end
/// function (`client + 0x1c`) with its argument (`+ 0x20`); `0x80000019` (bind done) stores the
/// server (`reply + 0x24`) and the two buffer words (`+ 0x28`, `+ 0x2c`) in the client;
/// `0x8000001d` (terminate done) stores the result word (`reply + 0x24`) at `client + 0x2c`;
/// any other code does nothing. Then the request packet (`client + 0`) is freed and the client's
/// packet word cleared. The signals of the lock (`client + 0x28`) and reply (`client + 8`)
/// semaphores that the old body gave are gone with the semaphores.
pub fn libmrpc_request_end(c: &mut Cpu, reply: u32) -> R<()> {
    let code = rd32(c, reply + 0x20);
    let client = rd32(c, reply + P_CLIENT);
    match code {
        0x8000_001a => {
            let end = rd32(c, client + C_END_FUNC);
            if end != 0 {
                let param = rd32(c, client + C_END_PARAM);
                gcall(c, end, [param])?;
            }
        }
        0x8000_0019 => {
            let (a, b, d) = (
                rd32(c, reply + 0x24),
                rd32(c, reply + 0x28),
                rd32(c, reply + 0x2c),
            );
            wr32(c, client + C_SERVER, a);
            wr32(c, client + C_BUFF, b);
            wr32(c, client + C_CBUFF, d);
        }
        0x8000_001d => {
            let v = rd32(c, reply + 0x24);
            wr32(c, client + C_RETURN, v);
        }
        _ => {}
    }
    let pkt = rd32(c, client + C_PACKET);
    call_libmrpc_free_packet_a(c, pkt)?;
    wr32(c, client + C_PACKET, 0);
    Ok(())
}

fn libmrpc_request_end_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let reply = abi::arg(c, 0);
    let r = libmrpc_request_end(c, reply).map(|_| 0);
    done(c, ra, r);
}

// =============================================================================================
// Cluster n3 (list `list-n3-w1-sif.txt`): the SIF DMA syscall stubs, the command interrupt
// handler and the libkernel loader/heap calls over the SIF RPC (`sceSifLoadFileInit` and its
// users, the IOP heap calls).
//
// What became of the PS2 constructs:
//
// * `sceSifSetDma`, `sceSifDmaStat` and `isceSifSetDChain` are typed firmware calls
//   (`firmware_stub`, hardware settings of the SIF DMA channel). No cycle charge, no event
//   check.
// * `sceSifCmdIntrHandler` keeps the packet in guest memory lent below the caller's `sp`
//   (`lend`): the handlers get a pointer to it.
// * The loader calls reach the IOP through `sceSifCallRpc` (a guest call by address, still
//   register-level for the nine-argument convention: `t0..t3` and one word at `sp + 0`).
// * `sceSifLoadFileInit`'s bind loop retried after a busy-wait of 0x100000 iterations when the
//   IOP server was not there yet: the busy-wait's time passes instead (`BIND_SPIN`, delivering
//   what falls due, the IOP's answers among it) and the bind is asked again; the old loop had
//   no bound, so after about a second of rounds it halts with a message.
//
// Not reproduced on purpose: cycle charges, the stack frames and saved registers, the event
// checks inside loops, register garbage in the temporaries.

// Guest functions still register-level (called by address).
#[cfg(test)]
const LOAD_FILE_INIT: u32 = 0x0042_b068;
#[cfg(test)]
const NEEDS_REBIND: u32 = 0x0042_b168;
const CALL_RPC: u32 = 0x0042_6d18;
const BIND_RPC: u32 = 0x0042_6b48;
const MEMCMP: u32 = 0x0041_5fc8;
const STRNCPY: u32 = 0x0041_6ce0;
const EINTR: u32 = 0x0042_c0c0;

/// The SIF command state (`sSifCmdData`).
const CMD_DATA: u32 = 0x0052_bcd8;
const CMD_RECV: u32 = 0x00;
const CMD_SYS_TABLE: u32 = 0x0c;
const CMD_SYS_COUNT: u32 = 0x10;
const CMD_USR_TABLE: u32 = 0x14;
const CMD_USR_COUNT: u32 = 0x18;
/// Packet header: the command id (bit 31: system command).
const CMD_PKT_CID: u32 = 0x08;

/// The loader's RPC client (`sceSifRpcClientData`), its send/receive block and the interface
/// stamp (4 bytes) the loader module answered the bind with.
const LF_CLIENT: u32 = 0x0052_f280;
const LF_DATA: u32 = 0x0052_f080;
const LF_STAMP: u32 = 0x0052_f2a8;
/// The server word of a bound client.
const CL_SERVER: u32 = 0x24;
/// Loader state words in the game image: the loader bind state (`-1` unbound), the heap bind
/// state (`-1` unbound), the pointer to the second known stamp and the first known stamp.
const LF_STATE: u32 = 0x0045_5228;
const HEAP_STATE: u32 = 0x0045_5224;
const STAMP_PTR: u32 = 0x0045_522c;
const STAMP_A: u32 = 0x0045_5164;

/// The IOP heap RPC: client, result word, argument words and name block.
const HP_CLIENT: u32 = 0x0052_eec0;
const HP_RESULT: u32 = 0x0052_ef00;
const HP_ARGS: u32 = 0x0052_ef40;
const HP_NAME: u32 = 0x0052_ef80;

/// `sceSifBindRpc` mode word for the loader module and its function numbers.
const LOADFILE_BIND: u32 = 0x8000_0006;

/// Results of the loader entries (`-0x10000`, `-0x10004`, `-0x10001`).
const ERR_NOINIT: u32 = 0xffff_0000;
const ERR_REBIND: u32 = 0xfffe_fffc;
const ERR_RPC: u32 = 0xfffe_ffff;

/// The busy-wait between `sceSifLoadFileInit`'s binds: 0x100001 rounds of a 7-cycle loop, in
/// scanlines (rounded up).
const BIND_SPIN: Time = Time::from_cycles(0x10_0001 * 7);
const BIND_SPIN_LINES: u32 = BIND_SPIN.cycles().div_ceil(SCANLINE.cycles()) as u32;
/// How many times `sceSifLoadFileInit` asks again for a server that is not there: about a second
/// of busy-waits ([`MAX_WAIT`]).
const BIND_ROUNDS: u32 = MAX_WAIT.cycles().div_ceil(BIND_SPIN.cycles()) as u32;

fn rd8(c: &mut Cpu, a: u32) -> u8 {
    c.bus.read8(a)
}
fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.bus.write8(a, v)
}

// --- SIF DMA syscall stubs. ---------------------------------------------------------------

/// A firmware call's result in `v0`, then back to the caller; nothing when the call stopped
/// the machine.
fn firmware_ret(c: &mut Cpu, r: Option<i64>) {
    if let Some(v) = r {
        c.g[V0][0] = v as u64;
        abi::ret(c);
    }
}

/// A stub's adapter: the firmware call built from the argument registers.
fn firmware_stub(c: &mut Cpu, call: Firmware) {
    let r = c.firmware(call);
    firmware_ret(c, r);
}

/// `int sceSifDmaStat(unsigned int id)` (0x424140): syscall 0x76.
fn sce_sif_dma_stat_a(c: &mut Cpu) {
    let id = abi::arg(c, 0);
    firmware_stub(c, Firmware::SifDmaStat { id });
}
/// `int sceSifSetDma(SifDmaTransfer* t, int len)` (0x424160): syscall 0x77.
fn sce_sif_set_dma_a(c: &mut Cpu) {
    let (transfers, count) = (abi::arg(c, 0), abi::arg(c, 1));
    firmware_stub(c, Firmware::SifSetDma { transfers, count });
}
/// `int isceSifSetDChain(void)` (0x424190): syscall -0x78.
fn isce_sif_set_dchain_a(c: &mut Cpu) {
    firmware_stub(c, Firmware::SifSetDChain { interrupt: true });
}

macro_rules! adapter {
    ($name:ident, |$c:ident| $body:expr) => {
        fn $name($c: &mut Cpu) {
            let ra = $c.g[RA][0];
            let r: R<u32> = $body;
            done($c, ra, r);
        }
    };
}

// --- sceSifCmdIntrHandler. ----------------------------------------------------------------

/// `int sceSifCmdIntrHandler(void)` (0x426230): the SIF DMA interrupt handler. Re-enables
/// interrupts; when a packet arrived (the size byte at the receive buffer is not zero) clears
/// the size byte, copies the packet (size rounded up to quadwords, so the copy has a zero
/// first byte) to a scratch buffer on the stack, re-arms the receive chain
/// (`isceSifSetDChain`) and dispatches the command id to the system (bit 31) or user handler
/// table: `func(packet, data)` when the id is below the table's count and the entry is set;
/// then `ei`. Returns 0.
pub fn sce_sif_cmd_intr_handler(c: &mut Cpu) -> R<u32> {
    gcall(c, EINTR, [0u32; 0])?;
    let recv = rd32(c, CMD_DATA + CMD_RECV);
    let size = rd8(c, recv) as u32;
    if size == 0 {
        return Ok(0);
    }
    // The packet goes to a 256-byte buffer lent below the stack pointer: the handler gets
    // its address.
    lend(c, 0x100, |c, buf| {
        wr8(c, recv, 0);
        for q in 0..(size + 0xf) >> 4 {
            let v = c.bus.read128((recv & !0xf).wrapping_add(q * 16));
            c.bus.write128(buf + q * 16, v);
        }
        call_isce_sif_set_dchain_a(c)?;
        dispatch_command(c, buf)
    })?;
    c.ei();
    Ok(0)
}

/// Run the handler registered for the command id of the packet at `pkt`.
fn dispatch_command(c: &mut Cpu, pkt: u32) -> R<()> {
    let cid = rd32(c, pkt + CMD_PKT_CID);
    let (table, count, idx) = if (cid as i32) < 0 {
        (
            CMD_SYS_TABLE,
            rd32(c, CMD_DATA + CMD_SYS_COUNT),
            cid & 0x7fff_ffff,
        )
    } else {
        (CMD_USR_TABLE, rd32(c, CMD_DATA + CMD_USR_COUNT), cid)
    };
    if (idx as i32) < (count as i32) {
        let base = rd32(c, CMD_DATA + table);
        let entry = base.wrapping_add(idx << 3);
        let func = rd32(c, entry);
        if func != 0 {
            let data = rd32(c, entry + 4);
            gcall(c, func, [pkt, data])?;
        }
    }
    Ok(())
}

fn sce_sif_cmd_intr_handler_a(c: &mut Cpu) {
    adapt(c, sce_sif_cmd_intr_handler_a_entry)
}

fn sce_sif_cmd_intr_handler_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_cmd_intr_handler(c)?))
}

// --- The loader's RPC. --------------------------------------------------------------------

/// `sceSifCallRpc(client, fno, 0, a3, send_size, recv, recv_size, 0)` with the ninth argument
/// (the end parameter, 0) on the stack below the current frame; the call's result.
fn call_rpc(
    c: &mut Cpu,
    client: u32,
    fno: u32,
    a3: u32,
    send_size: u32,
    recv: u32,
    recv_size: u32,
) -> R<i32> {
    c.g[T0][0] = sx(send_size);
    c.g[T1][0] = sx(recv);
    c.g[T2][0] = sx(recv_size);
    c.g[T3][0] = 0;
    lend(c, 0x10, |c, at| {
        wr32(c, at, 0);
        gcall(c, CALL_RPC, [client, fno, 0, a3])
    })
    .map(|v| v as i32)
}

/// The loader checks every module call starts with: the loader bound (`sceSifLoadFileInit`)
/// and its interface still the one the bind found (`libkernl_LoadfileNeedsRebind`). `Some(err)`
/// is the call's result.
fn loader_ready(c: &mut Cpu) -> R<Option<u32>> {
    if (call_sce_sif_load_file_init_a(c)? as i32) < 0 {
        return Ok(Some(ERR_NOINIT));
    }
    if call_libkernl_loadfile_needs_rebind_a(c)? != 0 {
        return Ok(Some(ERR_REBIND));
    }
    Ok(None)
}

/// `bool libkernl_LoadfileNeedsRebind(void)` (0x42b168): 0 when the loader's interface stamp
/// (the four bytes the bind stored) equals the first known stamp or the one `STAMP_PTR` points
/// to; otherwise whether the two known stamps differ from each other.
pub fn libkernl_loadfile_needs_rebind(c: &mut Cpu) -> R<u32> {
    if gcall(c, MEMCMP, [LF_STAMP, STAMP_A, 4])? == 0 {
        return Ok(0);
    }
    let other = rd32(c, STAMP_PTR);
    if gcall(c, MEMCMP, [LF_STAMP, other, 4])? == 0 {
        return Ok(0);
    }
    Ok((gcall(c, MEMCMP, [STAMP_A, other, 4])? != 0) as u32)
}
adapter!(libkernl_loadfile_needs_rebind_a, |c| {
    libkernl_loadfile_needs_rebind(c)
});

/// `int sceSifLoadFileReset(void)` (0x42b1f8): marks the loader unbound and clears the stamp.
/// Returns 0.
pub fn sce_sif_load_file_reset(c: &mut Cpu) -> R<u32> {
    wr32(c, LF_STATE, NO_SEMA);
    ssx3_game_libc::mem::call_memset(c, LF_STAMP, 0, 4)?;
    Ok(0)
}
fn sce_sif_load_file_reset_a(c: &mut Cpu) {
    adapt(c, sce_sif_load_file_reset_a_entry)
}

fn sce_sif_load_file_reset_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_load_file_reset(c)?))
}

/// `int sceSifLoadFileInit(void)` (0x42b068): 0 when the loader is bound already; otherwise
/// binds the loader's RPC server (asking again while the server word is empty, after the old
/// busy-wait's time has passed: [`BIND_ROUNDS`] times, then a halt), tells the module to
/// initialise (function 0xff) and keeps the interface stamp it answers with. -1 when the bind
/// fails, -0x10001 when the call does.
pub fn sce_sif_load_file_init(c: &mut Cpu) -> R<u32> {
    if (rd32(c, LF_STATE) as i32) >= 0 {
        return Ok(0);
    }
    for _ in 0..BIND_ROUNDS {
        if (gcall(c, BIND_RPC, [LF_CLIENT, LOADFILE_BIND, 0])? as i32) < 0 {
            return Ok(NO_SEMA);
        }
        if rd32(c, LF_CLIENT + CL_SERVER) == 0 {
            pass_scanlines(c, BIND_SPIN_LINES);
            continue;
        }
        wr32(c, LF_STATE, 0);
        if call_rpc(c, LF_CLIENT, 0xff, 0, 0, LF_DATA, 4)? < 0 {
            return Ok(ERR_RPC);
        }
        let stamp = rd32(c, LF_DATA);
        wr32(c, LF_STAMP, stamp);
        return Ok(0);
    }
    halt(
        c,
        0x0042_b090,
        "sceSifLoadFileInit: the loader's RPC server does not appear",
    );
    Err(Unwound)
}
fn sce_sif_load_file_init_a(c: &mut Cpu) {
    adapt(c, sce_sif_load_file_init_a_entry)
}

fn sce_sif_load_file_init_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_load_file_init(c)?))
}

/// Copy the module arguments into the loader block (`LF_DATA + 0x104`, at most 0xfc bytes) and
/// store their length at `LF_DATA + 4`.
fn put_module_args(c: &mut Cpu, args: u32, len: u32) -> R<()> {
    if args == 0 {
        wr32(c, LF_DATA + 4, 0);
    } else if (len as i32) >= 253 {
        for i in 0..0xfc {
            let b = rd8(c, args.wrapping_add(i));
            wr8(c, LF_DATA + 0x104 + i, b);
        }
        wr32(c, LF_DATA + 4, 0xfc);
    } else {
        ssx3_game_lib::memory::call_memcpy_a(c, LF_DATA + 0x104, args, len)?;
        wr32(c, LF_DATA + 4, len);
    }
    Ok(())
}

/// The module calls that pass arguments and return a second word (`sceSifLoadModuleBuffer`
/// function 6, `sceSifStopModule` function 7): `first` goes to the block's first word, the
/// module's second answer word to `*result`.
fn module_call(c: &mut Cpu, fno: u32, first: u32, arg_len: u32, args: u32, result: u32) -> R<u32> {
    if let Some(e) = loader_ready(c)? {
        return Ok(e);
    }
    wr32(c, LF_DATA, first);
    put_module_args(c, args, arg_len)?;
    if call_rpc(c, LF_CLIENT, fno, LF_DATA, 0x200, LF_DATA, 8)? < 0 {
        return Ok(ERR_RPC);
    }
    let second = rd32(c, LF_DATA + 4);
    let ret = rd32(c, LF_DATA);
    wr32(c, result, second);
    Ok(ret)
}

/// `int sceSifLoadModuleBuffer(void* buf, int arg_len, const char* args, int* result)`
/// (0x42b230).
pub fn sce_sif_load_module_buffer(
    c: &mut Cpu,
    buf: u32,
    arg_len: u32,
    args: u32,
    result: u32,
) -> R<u32> {
    module_call(c, 6, buf, arg_len, args, result)
}
adapter!(sce_sif_load_module_buffer_a, |c| {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    sce_sif_load_module_buffer(c, a0, a1, a2, a3)
});

/// `int sceSifStopModule(int id, int arg_len, const char* args, int* result)` (0x42b438).
pub fn sce_sif_stop_module(c: &mut Cpu, id: u32, arg_len: u32, args: u32, result: u32) -> R<u32> {
    module_call(c, 7, id, arg_len, args, result)
}
adapter!(sce_sif_stop_module_a, |c| {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    sce_sif_stop_module(c, a0, a1, a2, a3)
});

/// The module calls with one input word and one answer word: function `fno` with `first` in
/// the block's first word (`sceSifUnloadModule` 8, `sceSifSearchModuleByAddress` 10).
fn module_word_call(c: &mut Cpu, fno: u32, first: u32) -> R<u32> {
    if let Some(e) = loader_ready(c)? {
        return Ok(e);
    }
    wr32(c, LF_DATA, first);
    if call_rpc(c, LF_CLIENT, fno, LF_DATA, 4, LF_DATA, 4)? < 0 {
        return Ok(ERR_RPC);
    }
    Ok(rd32(c, LF_DATA))
}

/// `int sceSifUnloadModule(int id)` (0x42b640).
pub fn sce_sif_unload_module(c: &mut Cpu, id: u32) -> R<u32> {
    module_word_call(c, 8, id)
}
adapter!(sce_sif_unload_module_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_unload_module(c, a0)
});

/// `int sceSifSearchModuleByAddress(const void* addr)` (0x42b770).
pub fn sce_sif_search_module_by_address(c: &mut Cpu, addr: u32) -> R<u32> {
    module_word_call(c, 10, addr)
}
adapter!(sce_sif_search_module_by_address_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_search_module_by_address(c, a0)
});

/// `int sceSifSearchModuleByName(const char* name)` (0x42b6d0): the name (at most 0xfc bytes,
/// the last forced to 0) goes to the block at `LF_DATA + 8`.
pub fn sce_sif_search_module_by_name(c: &mut Cpu, name: u32) -> R<u32> {
    if let Some(e) = loader_ready(c)? {
        return Ok(e);
    }
    gcall(c, STRNCPY, [LF_DATA + 8, name, 0xfc])?;
    wr8(c, LF_DATA + 0x103, 0);
    if call_rpc(c, LF_CLIENT, 9, LF_DATA, 0x200, LF_DATA, 4)? < 0 {
        return Ok(ERR_RPC);
    }
    Ok(rd32(c, LF_DATA))
}
adapter!(sce_sif_search_module_by_name_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_search_module_by_name(c, a0)
});

// --- The IOP heap. ------------------------------------------------------------------------

/// The heap RPC: `fno` with the block at `HP_ARGS`-relative `args` (0: none) of `send_size`
/// bytes; the answer word, or `err` when the call fails.
fn heap_call(c: &mut Cpu, fno: u32, a3: u32, send_size: u32, err: u32) -> R<u32> {
    if call_rpc(c, HP_CLIENT, fno, a3, send_size, HP_RESULT, 4)? >= 0 {
        Ok(rd32(c, HP_RESULT))
    } else {
        Ok(err)
    }
}

/// One of the IOP heap queries: 0 while the heap is not bound; `fno` with the input word
/// `arg` when `input`; the answer word, -1 when the call fails.
fn query_heap(c: &mut Cpu, fno: u32, input: bool, arg: u32) -> R<u32> {
    if (rd32(c, HEAP_STATE) as i32) < 0 {
        return Ok(0);
    }
    if input {
        wr32(c, HP_ARGS, arg);
        heap_call(c, fno, HP_ARGS, 4, NO_SEMA)
    } else {
        heap_call(c, fno, 0, 0, NO_SEMA)
    }
}

/// `int sceSifQueryBlockSize(u32 addr)` (0x42afe8): function 9.
pub fn sce_sif_query_block_size(c: &mut Cpu, addr: u32) -> R<u32> {
    query_heap(c, 9, true, addr)
}
adapter!(sce_sif_query_block_size_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_query_block_size(c, a0)
});

/// `u32 sceSifQueryBlockTopAddress(u32 addr)` (0x42af68): function 8.
pub fn sce_sif_query_block_top_address(c: &mut Cpu, addr: u32) -> R<u32> {
    query_heap(c, 8, true, addr)
}
adapter!(sce_sif_query_block_top_address_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_query_block_top_address(c, a0)
});

/// `int sceSifQueryTotalFreeMemSize(void)` (0x42aef8): function 7.
pub fn sce_sif_query_total_free_mem_size(c: &mut Cpu) -> R<u32> {
    query_heap(c, 7, false, 0)
}
adapter!(sce_sif_query_total_free_mem_size_a, |c| {
    sce_sif_query_total_free_mem_size(c)
});

/// `int sceSifQueryMaxFreeMemSize(void)` (0x42ae88): function 6.
pub fn sce_sif_query_max_free_mem_size(c: &mut Cpu) -> R<u32> {
    query_heap(c, 6, false, 0)
}
adapter!(sce_sif_query_max_free_mem_size_a, |c| {
    sce_sif_query_max_free_mem_size(c)
});

/// `int sceSifQueryMemSize(void)` (0x42ae18): function 5.
pub fn sce_sif_query_mem_size(c: &mut Cpu) -> R<u32> {
    query_heap(c, 5, false, 0)
}
fn sce_sif_query_mem_size_a(c: &mut Cpu) {
    adapt(c, sce_sif_query_mem_size_a_entry)
}

fn sce_sif_query_mem_size_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_query_mem_size(c)?))
}

/// `void* sceSifAllocSysMemory(int mode, u32 size, void* addr)` (0x42ac10): 0 while the heap is
/// not bound; function 4 with `(mode = a1, size = a0, addr = a2)` words; the answer address,
/// 0 when the call fails.
pub fn sce_sif_alloc_sys_memory(c: &mut Cpu, size: u32, mode: u32, addr: u32) -> R<u32> {
    if (rd32(c, HEAP_STATE) as i32) < 0 {
        return Ok(0);
    }
    wr32(c, HP_ARGS, mode);
    wr32(c, HP_ARGS + 4, size);
    wr32(c, HP_ARGS + 8, addr);
    heap_call(c, 4, HP_ARGS, 0xc, 0)
}
adapter!(sce_sif_alloc_sys_memory_a, |c| {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    sce_sif_alloc_sys_memory(c, a0, a1, a2)
});

/// `int sceSifFreeIopHeap(void* addr)` (0x42ac90): 0 while the heap is not bound; function 2
/// with the address; the answer word, -1 when the call fails.
pub fn sce_sif_free_iop_heap(c: &mut Cpu, addr: u32) -> R<u32> {
    query_heap(c, 2, true, addr)
}
adapter!(sce_sif_free_iop_heap_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_free_iop_heap(c, a0)
});

/// `int sceSifFreeSysMemory(void* addr)` (0x42ad08): the same call as `sceSifFreeIopHeap`
/// (the old body jumped to it; a call by address here so the call log stays the same).
pub fn sce_sif_free_sys_memory(c: &mut Cpu, addr: u32) -> R<u32> {
    call_sce_sif_free_iop_heap_a(c, addr)
}
adapter!(sce_sif_free_sys_memory_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_free_sys_memory(c, a0)
});

/// `int sceSifLoadIopHeap(const char* name, void* addr)` (0x42ad28): 0 while the heap is not
/// bound; function 3 with `addr` and the name (a C string cut to 251 bytes) in the block at
/// `HP_NAME`; the answer word, -1 when the call fails.
pub fn sce_sif_load_iop_heap(c: &mut Cpu, name: u32, addr: u32) -> R<u32> {
    if (rd32(c, HEAP_STATE) as i32) < 0 {
        return Ok(0);
    }
    let dst = HP_NAME + 4;
    let first = rd8(c, name);
    wr8(c, dst, first);
    // `n`: the index of the terminator, or 0xfc when the name did not end within 252 bytes.
    let mut n = 0u32;
    if first != 0 {
        n = 1;
        while n < 252 {
            let b = rd8(c, name.wrapping_add(n));
            wr8(c, dst + n, b);
            if b == 0 {
                break;
            }
            n += 1;
        }
    }
    if n == 0xfc {
        n = 0xfb;
        wr8(c, HP_NAME + 0xff, 0);
    }
    wr32(c, HP_NAME, addr);
    wr8(c, HP_NAME + 0xff, 0);
    heap_call(c, 3, HP_NAME, n + 5, NO_SEMA)
}
adapter!(sce_sif_load_iop_heap_a, |c| {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    sce_sif_load_iop_heap(c, a0, a1)
});

// =============================================================================================
// Cluster n3 (list `list-n3-w2-sif.txt`): the loader wrappers and workers, the IOP reset and
// status calls, the multi-client RPC manager's start/stop and packet pool, the remaining SIF DMA
// syscall stubs.
//
// What became of the PS2 constructs:
//
// * A function that used its own stack frame as storage (the result word the wrappers hand the
//   workers, the reset packet's DMA descriptor, the reset image path) now borrows the block from
//   `lend` for the time of the callee that gets its address.
// * `sceSifMInitRpc`'s wait for SREG 1 spun until the IOP side answered: each round lets a
//   scanline of time pass and delivers what is due (the IOP side answers then), bounded by
//   `MINIT_ROUNDS`, then a halt with a message.
// * `libmrpc_GetPacket` keeps DIntr/EIntr as guest calls (cop0 status stays register-level).
//
// Not reproduced on purpose: cycle charges, the event checks inside the copy loops, the saved
// registers and register garbage in the temporaries, `v0` of void functions.

// Guest functions still register-level (called by address).
#[cfg(test)]
const SET_DMA: u32 = 0x0042_4160;
#[cfg(test)]
const GET_REG: u32 = 0x0042_41b0;
const ADD_CMD_HANDLER: u32 = 0x0042_6020;
const GET_SREG: u32 = 0x0042_5cf0;
const DINTR: u32 = 0x0042_c078;
const MBIND_RPC: u32 = 0x0040_b400;
const LOAD_MODULE_WORKER: u32 = 0x0042_b840;
const MRPC_END: u32 = 0x0040_b2d0;

/// The reset packet (`sceSifResetIop` fills it and hands it to `sceSifSetDma`): word 0 the
/// header, +0x10 the path length, +0x14 the mode, +0x18 the path.
const RESET_PKT: u32 = 0x0052_f2c0;
/// `"rom0:..."`: the prefix `sceSifRebootIop` puts in front of the image path (11 bytes), and
/// the message for a path that is too long (`%s`).
const REBOOT_PREFIX: u32 = 0x0049_ad60;
const STR_REBOOT_LONG: u32 = 0x0049_ad70;

/// The RPC manager's "up" word, its command pool array and the packet it announces itself with.
const MRPC_UP: u32 = 0x0045_33e0;
const MRPC_SLOTS: u32 = 0x0052_87c0;
const MRPC_HELLO: u32 = 0x0052_8800;

/// How many times `sceSifMInitRpc` asks for SREG 1 before it gives up.
const MINIT_ROUNDS: u32 = 0x4000; // about a second of scanlines

/// The result of a bad value width (`sceSifIopSetVal`/`GetVal`) and of an empty ELF answer.
const ERR_WIDTH: u32 = 0xfffe_fffe;
const ERR_ELF: u32 = 0xfffe_fffd;

/// The length of the C string at `s`.
fn cstr_len(c: &mut Cpu, s: u32) -> u32 {
    let mut n = 0u32;
    while rd8(c, s.wrapping_add(n)) != 0 {
        n = n.wrapping_add(1);
    }
    n
}

// --- The remaining SIF DMA syscall stubs. -------------------------------------------------

/// `int sceSifStopDma(void)` (0x424070): syscall 0x6b.
fn sce_sif_stop_dma_a(c: &mut Cpu) {
    firmware_stub(c, Firmware::SifStopDma);
}
/// `int isceSifDmaStat(unsigned int id)` (0x424150): syscall -0x76.
fn isce_sif_dma_stat_a(c: &mut Cpu) {
    let id = abi::arg(c, 0);
    firmware_stub(c, Firmware::SifDmaStat { id });
}
/// `int isceSifSetDma(SifDmaTransfer* t, int len)` (0x424170): syscall -0x77.
fn isce_sif_set_dma_a(c: &mut Cpu) {
    let (transfers, count) = (abi::arg(c, 0), abi::arg(c, 1));
    firmware_stub(c, Firmware::SifSetDma { transfers, count });
}

// --- The multi-client RPC manager. ----------------------------------------------------------

/// `void sceSifMExitRpc(void)` (0x40b1f8): the manager is down again.
pub fn sce_sif_mexit_rpc(c: &mut Cpu) {
    wr32(c, MRPC_UP, 0);
}
fn sce_sif_mexit_rpc_a(c: &mut Cpu) {
    adapt(c, sce_sif_mexit_rpc_a_entry)
}

fn sce_sif_mexit_rpc_a_entry(c: &mut Cpu, _: &Args) -> Done {
    sce_sif_mexit_rpc(c);
    Ok(Out::VOID)
}

/// `void sceSifMInitRpc(int mode)` (0x40b130): idempotent. Marks the manager up, sets the packet
/// pool up (counter 1, 0x20 slots at `MRPC_SLOTS` through the uncached window, nothing handed
/// out), registers the reply handler `libmrpc_RequestEnd` for command 0x80000018 with interrupts
/// off, announces the manager (command 0x80000001, 0x18 bytes) and waits for SREG 1.
pub fn sce_sif_minit_rpc(c: &mut Cpu, _mode: u32) -> R<()> {
    if rd32(c, MRPC_UP) != 0 {
        return Ok(());
    }
    wr32(c, MRPC_UP, 1);
    gcall(c, DINTR, [0u32; 0])?;
    wr32(c, MRPC_POOL + 8, 0x20);
    wr32(c, MRPC_POOL, 1);
    wr32(c, MRPC_POOL + 4, MRPC_SLOTS | 0x2000_0000);
    wr32(c, MRPC_POOL + 0xc, 0);
    wr32(c, MRPC_POOL + 0x10, 0);
    gcall(c, ADD_CMD_HANDLER, [0x8000_0018, MRPC_END, MRPC_POOL])?;
    gcall(c, EINTR, [0u32; 0])?;
    wr32(c, MRPC_HELLO + 0x14, 1);
    wr32(c, MRPC_HELLO + 0x10, 1);
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    gcall(c, SEND_CMD, [0x8000_0001, MRPC_HELLO, 0x18, 0])?;
    for _ in 0..MINIT_ROUNDS {
        if gcall(c, GET_SREG, [1])? != 0 {
            return Ok(());
        }
        // The IOP side raises the register when the hello is served: let time pass (a
        // scanline) and deliver what is due, as the old spin's event checks did.
        pass_scanline(c, At::Here);
    }
    halt(
        c,
        0x0040_b1d8,
        "sceSifMInitRpc: SREG 1 does not come up (the old body spun for it)",
    );
    Ok(())
}
fn sce_sif_minit_rpc_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mode = abi::arg(c, 0);
    let r = sce_sif_minit_rpc(c, mode).map(|_| 0);
    done(c, ra, r);
}

/// `int sceSifMBindRpcDefault(client, rpc, mode)` (0x40b3d8): `sceSifMBindRpc` with the default
/// buffer parameters 0x800, 0x2000 and 0x20.
pub fn sce_sif_mbind_rpc_default(c: &mut Cpu, client: u32, rpc: u32, mode: u32) -> R<u32> {
    c.g[T0][0] = 0x2000;
    c.g[T1][0] = 0x20;
    gcall(c, MBIND_RPC, [client, rpc, mode, 0x800])
}
adapter!(sce_sif_mbind_rpc_default_a, |c| {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    sce_sif_mbind_rpc_default(c, a0, a1, a2)
});

/// `libmrpc_GetPacket(pool)` (0x40b208): with interrupts off, the first free slot (bit 0 of its
/// word +0x10 clear) of the pool's `count` slots (`pool + 8`, slots 0x40 bytes apart from
/// `pool + 4`) is marked taken (`index << 16 | 5`), given a serial from the pool's counter
/// (`pool + 0`: serial = counter + 1; a counter of 0 becomes 2) and points to itself (+0x14);
/// its address, or 0 when every slot is taken.
pub fn libmrpc_get_packet(c: &mut Cpu, pool: u32) -> R<u32> {
    gcall(c, DINTR, [0u32; 0])?;
    let count = rd32(c, pool + 8) as i32;
    let mut slot = rd32(c, pool + 4);
    let mut i = 0u32;
    while (i as i32) < count {
        if rd32(c, slot + 0x10) & 1 == 0 {
            wr32(c, slot + 0x10, (i << 16) | 5);
            let n = rd32(c, pool);
            let mut serial = n.wrapping_add(1);
            wr32(c, pool, serial);
            if serial == 1 {
                wr32(c, pool, n.wrapping_add(2));
                serial = 1;
            }
            wr32(c, slot + 0x14, slot);
            wr32(c, slot + 0x18, serial);
            gcall(c, EINTR, [0u32; 0])?;
            return Ok(slot);
        }
        i += 1;
        slot = slot.wrapping_add(0x40);
    }
    gcall(c, EINTR, [0u32; 0])?;
    Ok(0)
}
adapter!(libmrpc_get_packet_a, |c| {
    let a0 = abi::arg(c, 0);
    libmrpc_get_packet(c, a0)
});

/// `libmrpc_FreePacket(pkt)` (0x40b2b0): clears the serial (+0x18) and the taken bit (+0x10).
pub fn libmrpc_free_packet(c: &mut Cpu, pkt: u32) {
    let w = rd32(c, pkt + 0x10);
    wr32(c, pkt + 0x18, 0);
    wr32(c, pkt + 0x10, w & !1);
}
fn libmrpc_free_packet_a(c: &mut Cpu) {
    adapt(c, libmrpc_free_packet_a_entry)
}

fn libmrpc_free_packet_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    libmrpc_free_packet(c, a0);
    Ok(Out::VOID)
}

// --- The loader's module and ELF workers and their wrappers. -----------------------------------

/// `int _sceSifLoadModule(path, arg_len, args, result, fno)` (0x42b840): the module load/start
/// worker. The loader must be bound and its interface current; the path (at most 0xfc bytes,
/// the last forced to 0) goes to `LF_DATA + 8`, the arguments (at most 0xfc bytes) to
/// `LF_DATA + 0x104` with their length at `LF_DATA`, then RPC function `fno`. The module's
/// second answer word goes to `*result`, its first is the result.
pub fn sce_sif_load_module_worker(
    c: &mut Cpu,
    path: u32,
    arg_len: u32,
    args: u32,
    result: u32,
    fno: u32,
) -> R<u32> {
    if let Some(e) = loader_ready(c)? {
        return Ok(e);
    }
    gcall(c, STRNCPY, [LF_DATA + 8, path, 0xfc])?;
    wr8(c, LF_DATA + 0x103, 0);
    if args == 0 {
        wr8(c, LF_DATA + 0x104, 0);
        wr32(c, LF_DATA, 0);
    } else if (arg_len as i32) < 253 {
        ssx3_game_lib::memory::call_memcpy_a(c, LF_DATA + 0x104, args, arg_len)?;
        wr32(c, LF_DATA, arg_len);
    } else {
        for i in 0..0xfc {
            let b = rd8(c, args.wrapping_add(i));
            wr8(c, LF_DATA + 0x104 + i, b);
        }
        wr32(c, LF_DATA, 0xfc);
    }
    if call_rpc(c, LF_CLIENT, fno, LF_DATA, 0x200, LF_DATA, 8)? < 0 {
        return Ok(ERR_RPC);
    }
    let second = rd32(c, LF_DATA + 4);
    let ret = rd32(c, LF_DATA);
    wr32(c, result, second);
    Ok(ret)
}
adapter!(sce_sif_load_module_worker_a, |c| {
    let (a0, a1, a2, a3, t0) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
        abi::arg(c, 4),
    );
    sce_sif_load_module_worker(c, a0, a1, a2, a3, t0)
});

/// `int _sceSifLoadElfPart(path, section, result, fno)` (0x42baa8): the ELF part worker. The
/// path goes to `LF_DATA + 8`, the section name to `LF_DATA + 0x104` (each at most 0xfc bytes,
/// the last forced to 0), then RPC function `fno`. An answer of 0 is `ERR_ELF`; otherwise the
/// entry point and global pointer (the first two answer words) go to `result[0..2]` and the
/// result is 0.
pub fn sce_sif_load_elf_part_worker(
    c: &mut Cpu,
    path: u32,
    section: u32,
    result: u32,
    fno: u32,
) -> R<u32> {
    if let Some(e) = loader_ready(c)? {
        return Ok(e);
    }
    gcall(c, STRNCPY, [LF_DATA + 8, path, 0xfc])?;
    wr8(c, LF_DATA + 0x103, 0);
    gcall(c, STRNCPY, [LF_DATA + 0x104, section, 0xfc])?;
    wr8(c, LF_DATA + 0x1ff, 0);
    if call_rpc(c, LF_CLIENT, fno, LF_DATA, 0x200, LF_DATA, 0x10)? < 0 {
        return Ok(ERR_RPC);
    }
    let epc = rd32(c, LF_DATA);
    if epc == 0 {
        return Ok(ERR_ELF);
    }
    wr32(c, result, epc);
    let gp = rd32(c, LF_DATA + 4);
    wr32(c, result + 4, gp);
    Ok(0)
}
adapter!(sce_sif_load_elf_part_worker_a, |c| {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    sce_sif_load_elf_part_worker(c, a0, a1, a2, a3)
});

/// `int sceSifLoadModuleBuffer_(buf, arg_len, args)` (0x42b800): `sceSifLoadModuleBuffer` with a
/// scratch word for the module's second answer (the old frame's first word).
pub fn sce_sif_load_module_buffer_2(c: &mut Cpu, buf: u32, arg_len: u32, args: u32) -> R<u32> {
    lend(c, 0x20, |c, base| {
        call_sce_sif_load_module_buffer_a(c, buf, arg_len, args, base)
    })
}
adapter!(sce_sif_load_module_buffer_2_a, |c| {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    sce_sif_load_module_buffer_2(c, a0, a1, a2)
});

/// `int sceSifLoadStartModuleBuffer(buf, arg_len, args, result)` (0x42b820): the same worker
/// with the caller's result pointer.
pub fn sce_sif_load_start_module_buffer(
    c: &mut Cpu,
    buf: u32,
    arg_len: u32,
    args: u32,
    result: u32,
) -> R<u32> {
    call_sce_sif_load_module_buffer_a(c, buf, arg_len, args, result)
}
adapter!(sce_sif_load_start_module_buffer_a, |c| {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    sce_sif_load_start_module_buffer(c, a0, a1, a2, a3)
});

/// `int sceSifLoadModule(path, arg_len, args)` (0x42ba68): the module worker with function 0
/// and a scratch word for the second answer.
pub fn sce_sif_load_module(c: &mut Cpu, path: u32, arg_len: u32, args: u32) -> R<u32> {
    lend(c, 0x20, |c, base| {
        c.g[T0][0] = 0;
        gcall(c, LOAD_MODULE_WORKER, [path, arg_len, args, base])
    })
}
adapter!(sce_sif_load_module_a, |c| {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    sce_sif_load_module(c, a0, a1, a2)
});

/// `int sceSifLoadStartModule(path, arg_len, args, result)` (0x42ba88): the module worker with
/// function 0 and the caller's result pointer.
pub fn sce_sif_load_start_module(
    c: &mut Cpu,
    path: u32,
    arg_len: u32,
    args: u32,
    result: u32,
) -> R<u32> {
    c.g[T0][0] = 0;
    gcall(c, LOAD_MODULE_WORKER, [path, arg_len, args, result])
}
adapter!(sce_sif_load_start_module_a, |c| {
    let (a0, a1, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    sce_sif_load_start_module(c, a0, a1, a2, a3)
});

/// `int sceSifLoadElfPart(path, section, result)` (0x42bbb0): the ELF worker with function 1.
pub fn sce_sif_load_elf_part(c: &mut Cpu, path: u32, section: u32, result: u32) -> R<u32> {
    call_sce_sif_load_elf_part_worker_a(c, path, section, result, 1)
}
adapter!(sce_sif_load_elf_part_a, |c| {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    sce_sif_load_elf_part(c, a0, a1, a2)
});

// --- IOP values. ----------------------------------------------------------------------------

/// `int sceSifIopSetVal(addr, value*, kind)` (0x42bce8): set the IOP word/half/byte at `addr`
/// (`kind` 2, 1, 0) to the value at `*value`: 0, `ERR_NOINIT` while the loader is not bound,
/// `ERR_WIDTH` for another kind (after the address and kind went to the block), `ERR_RPC`.
pub fn sce_sif_iop_set_val(c: &mut Cpu, addr: u32, value: u32, kind: u32) -> R<u32> {
    if (call_sce_sif_load_file_init_a(c)? as i32) < 0 {
        return Ok(ERR_NOINIT);
    }
    wr32(c, LF_DATA, addr);
    wr32(c, LF_DATA + 4, kind);
    match kind {
        0 => {
            let v = rd8(c, value);
            wr8(c, LF_DATA + 8, v);
        }
        1 => {
            let v = c.bus.read16(value);
            c.bus.write16(LF_DATA + 8, v);
        }
        2 => {
            let v = rd32(c, value);
            wr32(c, LF_DATA + 8, v);
        }
        _ => return Ok(ERR_WIDTH),
    }
    let r = call_rpc(c, LF_CLIENT, 2, LF_DATA, 0x20, LF_DATA, 0x10)?;
    Ok(if r >= 0 { 0 } else { ERR_RPC })
}
adapter!(sce_sif_iop_set_val_a, |c| {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    sce_sif_iop_set_val(c, a0, a1, a2)
});

/// `int sceSifIopGetVal(addr, value*, kind)` (0x42bbf8): read the IOP word/half/byte at `addr`
/// into `*value`: 0, `ERR_NOINIT`, `ERR_WIDTH` for a kind above 2 (before any call), `ERR_RPC`.
pub fn sce_sif_iop_get_val(c: &mut Cpu, addr: u32, value: u32, kind: u32) -> R<u32> {
    if (call_sce_sif_load_file_init_a(c)? as i32) < 0 {
        return Ok(ERR_NOINIT);
    }
    if kind >= 3 {
        return Ok(ERR_WIDTH);
    }
    wr32(c, LF_DATA, addr);
    wr32(c, LF_DATA + 4, kind);
    if call_rpc(c, LF_CLIENT, 3, LF_DATA, 0x20, LF_DATA, 0x20)? < 0 {
        return Ok(ERR_RPC);
    }
    match kind {
        0 => {
            let v = rd8(c, LF_DATA);
            wr8(c, value, v);
        }
        1 => {
            let v = c.bus.read16(LF_DATA);
            c.bus.write16(value, v);
        }
        _ => {
            let v = rd32(c, LF_DATA);
            wr32(c, value, v);
        }
    }
    Ok(0)
}
adapter!(sce_sif_iop_get_val_a, |c| {
    let (a0, a1, a2) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    sce_sif_iop_get_val(c, a0, a1, a2)
});

// --- The IOP reset and its status. -----------------------------------------------------------

/// `int sceSifIsAliveIop(void)` (0x42bf08): bit 16 of SIF register 4.
pub fn sce_sif_is_alive_iop(c: &mut Cpu) -> R<u32> {
    Ok((call_sce_sif_get_reg_a(c, 4)? & 0x1_0000 != 0) as u32)
}
fn sce_sif_is_alive_iop_a(c: &mut Cpu) {
    adapt(c, sce_sif_is_alive_iop_a_entry)
}

fn sce_sif_is_alive_iop_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_is_alive_iop(c)?))
}

/// `int sceSifSyncIop(void)` (0x42bf30): 1 when bit 18 of SIF register 4 is set (the reset has
/// finished: the TTY is reset so a later `printf` does not hang), else 0.
pub fn sce_sif_sync_iop(c: &mut Cpu) -> R<u32> {
    if call_sce_sif_get_reg_a(c, 4)? & 0x4_0000 == 0 {
        return Ok(0);
    }
    crate::kernel::call_libkernl_reset_tty_init_a(c)?;
    Ok(1)
}
fn sce_sif_sync_iop_a(c: &mut Cpu) {
    adapt(c, sce_sif_sync_iop_a_entry)
}

fn sce_sif_sync_iop_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_sync_iop(c)?))
}

/// `int sceSifResetIop(const char* arg, int mode)` (0x42bdc8): stops SIF DMA, builds the reset
/// packet (`RESET_PKT`: header 0x68, path length, mode, the path), writes it back and sends it
/// (DMA descriptor `{ packet, SIF register 0x80000000, 0x68, 0x44 }` in a scratch block); when
/// the transfer was queued sets the status bits and returns 1, else 0.
pub fn sce_sif_reset_iop(c: &mut Cpu, arg: u32, mode: u32) -> R<u32> {
    call_sce_sif_stop_dma_a(c)?;
    let sreg0 = call_sce_sif_get_reg_a(c, 0x8000_0000)?;
    wr32(c, RESET_PKT + 0x14, mode);
    let mut len = 0u32;
    loop {
        let b = rd8(c, arg.wrapping_add(len));
        if b == 0 {
            break;
        }
        wr8(c, RESET_PKT + 0x18 + len, b);
        len += 1;
    }
    wr32(c, RESET_PKT + 4, 0);
    wr32(c, RESET_PKT + 0x10, len);
    wr32(c, RESET_PKT + 8, 0x8000_0003);
    wr32(c, RESET_PKT, 0x68);
    lend(c, 0x40, |c, desc| {
        wr32(c, desc, RESET_PKT);
        wr32(c, desc + 4, sreg0);
        wr32(c, desc + 8, 0x68);
        wr32(c, desc + 0xc, 0x44);
        gcall(c, WRITEBACK, [RESET_PKT, 0x68])?;
        call_sce_sif_set_reg_a(c, 4, 0x4_0000)?;
        if call_sce_sif_set_dma_a(c, desc, 1)? == 0 {
            return Ok(0);
        }
        call_sce_sif_set_reg_a(c, 4, 0x1_0000)?;
        call_sce_sif_set_reg_a(c, 4, 0x2_0000)?;
        call_sce_sif_set_reg_a(c, 0x8000_0002, 0)?;
        call_sce_sif_set_reg_a(c, 0x8000_0000, 0)?;
        Ok(1)
    })
}
adapter!(sce_sif_reset_iop_a, |c| {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    sce_sif_reset_iop(c, a0, a1)
});

/// `int sceSifRebootIop(const char* img)` (0x42bf68): an image path that fits (`strlen + 11 <
/// 0x51`) is put behind the prefix at `REBOOT_PREFIX` in a scratch block, the RPC layer is
/// brought up and down (`sceSifInitRpc(0)`, `sceSifExitRpc()`) and `sceSifResetIop(path, 0)`
/// answers; a longer one prints a message and returns 0.
pub fn sce_sif_reboot_iop(c: &mut Cpu, img: u32) -> R<u32> {
    let len = cstr_len(c, img);
    if len.wrapping_add(11) >= 0x51 {
        gcall(c, PRINTF, [STR_REBOOT_LONG, img])?;
        return Ok(0);
    }
    call_sce_sif_init_rpc_a(c)?;
    call_sce_sif_exit_rpc_a(c)?;
    lend(c, 0x80, |c, buf| {
        let mut n = 0u32;
        for src in [REBOOT_PREFIX, img] {
            let mut i = 0u32;
            loop {
                let b = rd8(c, src.wrapping_add(i));
                if b == 0 {
                    break;
                }
                wr8(c, buf + n, b);
                n += 1;
                i += 1;
            }
        }
        wr8(c, buf + n, 0);
        call_sce_sif_reset_iop_a(c, buf, 0)
    })
}
adapter!(sce_sif_reboot_iop_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_reboot_iop(c, a0)
});

// --- n3 list w3: the SIF command and RPC-server layer. --------------------------------------
//
// What the kernel services became here:
//
// * `sceSifSetDChain`/`sceSifSetReg`/`sceSifGetReg`/`Deci2Call` are typed firmware calls
//   (hardware settings), like the other SIF DMA calls (`firmware_stub`).
// * `sceSifRpc_RequestCall` queued a request for the server thread and woke it with
//   `iWakeupThread`. The wake is dropped: `sceSifRpcLoop` sees the queue's head set instead
//   (its job form at its next poll, a register-level caller after the scanline it waits).
// * `DIntr`/`EIntr` pairs stay guest calls (the old bodies make them and the callers can still
//   see them); the typed bodies make the same calls by address.
// * The retry loops of `sceSifExecRequest` (`sceSifSendCmd`, `sceSifSetDma` until they start)
//   and the wait of `sceSifInitRpc` (SREG 0) let a scanline pass per round and halt after about
//   a second (`wait_tick`); the old bodies spun and delivered events instead.
//
// Lengths and counts that the old bodies tested as 64-bit signed registers are `i32` here (the
// game passes properly sign-extended values).

const SEND_CMD_INNER: u32 = 0x0042_6078;
const ISEND_CMD: u32 = 0x0042_61f0;
#[cfg(test)]
const SEARCH_SVDATA: u32 = 0x0042_6a48;

/// Nonzero once `sceSifInitRpc` has brought SIF RPC up (cleared by `sceSifExitRpc`).
const RPC_INIT: u32 = 0x0045_5180;
/// The RPC receive/send areas and the SREG announcement packet `sceSifInitRpc` sets up.
const RPC_ANNOUNCE: u32 = 0x0052_bec0;
/// The uncached window bit of an address.
const UNCACHED: u32 = 0x2000_0000;

// `sSifRpcData` pool words (`SIF_RPC_STATE`).
const RS_FLAG: u32 = 0x00;
const RS_RECV: u32 = 0x04;
const RS_COUNT: u32 = 0x08;
const RS_FREE_LIST: u32 = 0x0c;
const RS_FREE_END: u32 = 0x10;
const RS_FIXED: u32 = 0x14;
const RS_FIXED_COUNT: u32 = 0x18;
const RS_SEND: u32 = 0x1c;
const RS_SEND_COUNT: u32 = 0x20;
const RS_FIXED_NEXT: u32 = 0x24;
const RS_QUEUES: u32 = 0x28;

// Server data (`sceSifServeData`) words.
const SD_FUNC: u32 = 0x04;
const SD_BUF: u32 = 0x08;
const SD_LEN: u32 = 0x0c;
const SD_CBUF: u32 = 0x1c;
const SD_CLEN: u32 = 0x20;
const SD_PARAM: u32 = 0x24;
const SD_RBUF: u32 = 0x28;
const SD_RLEN: u32 = 0x2c;
const SD_REPLY: u32 = 0x30;
const SD_PACKET: u32 = 0x34;
const SD_NEXT: u32 = 0x38;
const SD_QUEUE_NEXT: u32 = 0x3c;
const SD_QUEUE: u32 = 0x40;

// Queue (`sceSifQueueData`) words.
const Q_THREAD: u32 = 0x00;
const Q_WAKE: u32 = 0x04;
const Q_SVDATA: u32 = 0x08;
const Q_HEAD: u32 = 0x0c;
const Q_TAIL: u32 = 0x10;
const Q_NEXT: u32 = 0x14;

/// One round of a bounded wait for something the machine finishes over time: a scanline passes
/// and what is due is delivered. `false` after about a second: the wait halts with a message.
fn wait_tick(c: &mut Cpu, round: &mut u32, pc: u32, what: &str) -> bool {
    *round += 1;
    if *round > MINIT_ROUNDS {
        halt(c, pc, what);
        return false;
    }
    pass_scanline(c, At::Here);
    true
}

// --- The SIF register and DMA-chain syscalls (kept: hardware settings). ---------------------

/// `int sceSifSetDChain(void)` (0x424180): syscall 0x78.
fn sce_sif_set_dchain_a(c: &mut Cpu) {
    firmware_stub(c, Firmware::SifSetDChain { interrupt: false });
}
/// `int sceSifSetReg(int reg, unsigned int val)` (0x4241a0): syscall 0x79.
fn sce_sif_set_reg_a(c: &mut Cpu) {
    let (reg, value) = (abi::arg(c, 0), abi::arg(c, 1));
    firmware_stub(c, Firmware::SifSetReg { reg, value });
}
/// `unsigned int sceSifGetReg(int reg)` (0x4241b0): syscall 0x7a.
fn sce_sif_get_reg_a(c: &mut Cpu) {
    let reg = abi::arg(c, 0);
    firmware_stub(c, Firmware::SifGetReg { reg });
}
/// `int Deci2Call(int func, void* arg)` (0x4241d0): syscall 0x7c.
fn deci2_call_a(c: &mut Cpu) {
    let (function, param) = (abi::arg(c, 0), abi::arg(c, 1));
    firmware_stub(c, Firmware::Deci2Call { function, param });
}

// --- Command handler table. -----------------------------------------------------------------

/// `sceSifCmd_ChangeAddrHandler(packet, data)` (0x425ce0): the address word of the packet
/// (`+0x10`) goes to `data + 8`. Returns the address (what the old body left in `v0`).
pub fn sce_sif_cmd_change_addr_handler(c: &mut Cpu, packet: u32, data: u32) -> u32 {
    let addr = rd32(c, packet.wrapping_add(0x10));
    wr32(c, data.wrapping_add(8), addr);
    addr
}
fn sce_sif_cmd_change_addr_handler_a(c: &mut Cpu) {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    let v = sce_sif_cmd_change_addr_handler(c, a0, a1);
    abi::set_ret(c, v);
    abi::ret(c);
}

/// `int sceSifRemoveCmdHandler(int cid)` (0x426050): clear the handler slot of `cid` in the user
/// (`cid >= 0`) or system command table (the slot is `cid << 3` bytes in, the high bit shifted
/// out).
pub fn sce_sif_remove_cmd_handler(c: &mut Cpu, cid: i32) {
    let table = if cid >= 0 {
        CMD_USR_TABLE
    } else {
        CMD_SYS_TABLE
    };
    let base = rd32(c, CMD_DATA + table);
    wr32(c, base.wrapping_add((cid as u32) << 3), 0);
}
fn sce_sif_remove_cmd_handler_a(c: &mut Cpu) {
    adapt(c, sce_sif_remove_cmd_handler_a_entry)
}

fn sce_sif_remove_cmd_handler_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let a0 = a.w(0);
    sce_sif_remove_cmd_handler(c, a0 as i32);
    Ok(Out::VOID)
}

// --- Sending commands. ----------------------------------------------------------------------

/// `_sceSifSendCmd(cmd, flags, pkt, size, data, dest, len)` (0x426078): build the command
/// packet at `pkt` and start the DMA. A `size` outside `0x10..=0x70` is refused (0). The packet
/// word 0 gets the size byte (and `len << 8` with data), word 1 `dest`, word 2 `cmd`. With data
/// (`len > 0`) the transfer list has two entries (the data to `dest`, then the packet to the
/// command buffer `[0x52bce0]`, attribute 0x44), without it one; flags bit 2 writes the data
/// back to memory first, bit 0 starts the transfer from interrupt context (`isceSifSetDma`).
/// The result is the DMA call's.
#[allow(clippy::too_many_arguments)]
pub fn sce_sif_send_cmd_inner(
    c: &mut Cpu,
    cmd: u32,
    flags: u32,
    pkt: u32,
    size: u32,
    data: u32,
    dest: u32,
    len: i32,
) -> R<u32> {
    if size.wrapping_sub(0x10) >= 0x61 {
        return Ok(0);
    }
    lend(c, 0x40, |c, buf| {
        let low = rd8(c, pkt) as u32;
        let mut n = 0u32;
        if len <= 0 {
            wr32(c, pkt.wrapping_add(4), 0);
            wr32(c, pkt, low);
        } else {
            wr32(c, pkt.wrapping_add(4), dest);
            wr32(c, pkt, low | (len as u32) << 8);
            wr32(c, buf, data);
            wr32(c, buf + 4, dest);
            wr32(c, buf + 8, len as u32);
            wr32(c, buf + 0xc, 0);
            if flags & 4 != 0 {
                gcall(c, WRITEBACK, [data, len as u32])?;
            }
            n = 1;
        }
        let entry = buf + n * 0x10;
        let target = rd32(c, CMD_DATA + 8);
        wr32(c, entry, pkt);
        wr32(c, entry + 4, target);
        wr32(c, entry + 8, size);
        wr32(c, entry + 0xc, 0x44);
        wr32(c, pkt.wrapping_add(8), cmd);
        wr8(c, pkt, size as u8);
        n += 1;
        gcall(c, WRITEBACK, [pkt, size])?;
        if flags & 1 == 0 {
            call_sce_sif_set_dma_a(c, buf, n)
        } else {
            call_isce_sif_set_dma_a(c, buf, n)
        }
    })
}
adapter!(sce_sif_send_cmd_inner_a, |c| {
    let (cmd, flags, pkt, size) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    let (data, dest, len) = (abi::arg(c, 4), abi::arg(c, 5), abi::arg(c, 6));
    sce_sif_send_cmd_inner(c, cmd, flags, pkt, size, data, dest, len as i32)
});

/// `isceSifSendCmd(cmd, pkt, size, data, dest, len)` (0x4261f0): `_sceSifSendCmd` with flags 1
/// (from interrupt context).
pub fn isce_sif_send_cmd(
    c: &mut Cpu,
    cmd: u32,
    pkt: u32,
    size: u32,
    data: u32,
    dest: u32,
    len: u32,
) -> R<u32> {
    c.g[T0][0] = sx(data);
    c.g[T1][0] = sx(dest);
    c.g[T2][0] = sx(len);
    gcall(c, SEND_CMD_INNER, [cmd, 1, pkt, size])
}
adapter!(isce_sif_send_cmd_a, |c| {
    let (cmd, pkt, size) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let (data, dest, len) = (abi::arg(c, 3), abi::arg(c, 4), abi::arg(c, 5));
    isce_sif_send_cmd(c, cmd, pkt, size, data, dest, len)
});

// --- Bringing SIF RPC up and down. ----------------------------------------------------------

/// `int sceSifInitRpc(void)` (0x426408): the first call (the client word at `RPC_INIT` is 0)
/// brings the command layer up (`sceSifInitCmd`), sets the RPC pool up (flag 1, 0x20 receive and
/// send packets through the uncached window, nothing queued), registers the four RPC command
/// handlers (bind 0x80000008 = `sceSifRpc_RequestEnd`, 0x80000009 = `RequestBind`, 0x8000000a =
/// `RequestCall`, 0x8000000c = `RequestRData`) with interrupts off, and, when SIF register 2 is
/// not up yet, announces itself (command 0x80000002), waits for SREG 0 and sets register 2.
/// Later calls only restore the interrupt state. The result is the last callee's.
pub fn sce_sif_init_rpc(c: &mut Cpu) -> R<u32> {
    gcall(c, DINTR, [0u32; 0])?;
    if rd32(c, RPC_INIT) != 0 {
        return gcall(c, EINTR, [0u32; 0]);
    }
    wr32(c, RPC_INIT, 1);
    gcall(c, EINTR, [0u32; 0])?;
    crate::kernel::call_sce_sif_init_cmd_a(c)?;
    gcall(c, DINTR, [0u32; 0])?;
    let st = SIF_RPC_STATE;
    wr32(c, st + RS_SEND_COUNT, 0x20);
    wr32(c, st + RS_FLAG, 1);
    wr32(c, st + RS_FIXED, 0x0052_c680 | UNCACHED);
    wr32(c, st + RS_RECV, 0x0052_be80 | UNCACHED);
    wr32(c, st + RS_SEND, 0x0052_ce80 | UNCACHED);
    wr32(c, st + RS_COUNT, 0x20);
    wr32(c, st + RS_FREE_LIST, 0);
    wr32(c, st + RS_FREE_END, 0);
    wr32(c, st + RS_FIXED_COUNT, 0x20);
    wr32(c, st + RS_FIXED_NEXT, 0);
    for (cid, handler) in [
        (0x8000_0008u32, 0x0042_6708u32),
        (0x8000_0009, 0x0042_6a98),
        (0x8000_000a, 0x0042_6c88),
        (0x8000_000c, 0x0042_6820),
    ] {
        gcall(c, ADD_CMD_HANDLER, [cid, handler, st])?;
    }
    gcall(c, EINTR, [0u32; 0])?;
    let up = call_sce_sif_get_reg_a(c, 0x8000_0002)?;
    if up != 0 {
        return Ok(up);
    }
    wr32(c, RPC_ANNOUNCE + 0xc, 1);
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    gcall(c, SEND_CMD, [0x8000_0002, RPC_ANNOUNCE, 0x10, 0])?;
    let mut round = 0;
    while gcall(c, GET_SREG, [0])? == 0 {
        if !wait_tick(
            c,
            &mut round,
            0x0042_6560,
            "sceSifInitRpc: SREG 0 does not come up (the old body spun for it)",
        ) {
            return Ok(0);
        }
    }
    call_sce_sif_set_reg_a(c, 0x8000_0002, 1)
}
fn sce_sif_init_rpc_a(c: &mut Cpu) {
    adapt(c, sce_sif_init_rpc_a_entry)
}

fn sce_sif_init_rpc_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_init_rpc(c)?))
}

/// `int sceSifExitRpc(void)` (0x4265a8): `sceSifExitCmd`, then the client word is cleared.
pub fn sce_sif_exit_rpc(c: &mut Cpu) -> R<u32> {
    crate::kernel::call_sce_sif_exit_cmd_a(c)?;
    wr32(c, RPC_INIT, 0);
    Ok(0)
}
fn sce_sif_exit_rpc_a(c: &mut Cpu) {
    adapt(c, sce_sif_exit_rpc_a_entry)
}

fn sce_sif_exit_rpc_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_sif_exit_rpc(c)?))
}

// --- Packets of the RPC pool. ---------------------------------------------------------------

/// `sceSifRpc_GetFPacket(st)` (0x426698): the next fixed packet, round robin: the counter
/// (`st + 0x24`) modulo the count (`st + 0x18`; a zero count leaves the counter, as the MIPS
/// `div` does) picks the 0x40-byte slot of the array at `st + 0x14`; the counter goes up by one.
pub fn sce_sif_rpc_get_fpacket(c: &mut Cpu, st: u32) -> u32 {
    let n = rd32(c, st + RS_FIXED_NEXT) as i32;
    let d = rd32(c, st + RS_FIXED_COUNT) as i32;
    let slot = (if d == 0 { n } else { n.wrapping_rem(d) }) as u32;
    let base = rd32(c, st + RS_FIXED);
    wr32(c, st + RS_FIXED_NEXT, slot.wrapping_add(1));
    base.wrapping_add(slot << 6)
}
adapter!(sce_sif_rpc_get_fpacket_a, |c| {
    let a0 = abi::arg(c, 0);
    Ok(sce_sif_rpc_get_fpacket(c, a0))
});

/// `sceSifRpc_GetFPacket2(st, index)` (0x4266c8): the fixed packet at `index` when it is below
/// the send count (`st + 0x20`; a negative index is not), else the next one (`GetFPacket`).
pub fn sce_sif_rpc_get_fpacket2(c: &mut Cpu, st: u32, index: i32) -> R<u32> {
    if index >= 0 && index < rd32(c, st + RS_SEND_COUNT) as i32 {
        let base = rd32(c, st + RS_SEND);
        return Ok(base.wrapping_add((index as u32) << 6));
    }
    call_sce_sif_rpc_get_fpacket_a(c, st)
}
adapter!(sce_sif_rpc_get_fpacket2_a, |c| {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    sce_sif_rpc_get_fpacket2(c, a0, a1 as i32)
});

/// `sceSifRpc_SearchSvdata(id, holder)` (0x426a48): the server-data entry with this id among
/// the buckets of the list at `holder + 0x28` (a bucket's entries start at its `+8`, hang
/// together through `+0x38`, the next bucket is at `+0x14`); 0 when there is none.
pub fn sce_sif_rpc_search_svdata(c: &mut Cpu, id: u32, holder: u32) -> u32 {
    let mut bucket = rd32(c, holder + RS_QUEUES);
    while bucket != 0 {
        let mut entry = rd32(c, bucket + Q_SVDATA);
        while entry != 0 {
            if rd32(c, entry) == id {
                return entry;
            }
            entry = rd32(c, entry + SD_NEXT);
        }
        bucket = rd32(c, bucket + Q_NEXT);
    }
    0
}
adapter!(sce_sif_rpc_search_svdata_a, |c| {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    Ok(sce_sif_rpc_search_svdata(c, a0, a1))
});

// --- The command handlers of the RPC server side. -------------------------------------------

/// `sceSifRpc_RequestBind(pkt, st)` (0x426a98): answer a bind request: take a fixed packet,
/// copy the client words (`+0x14`, `+0x1c`) into it, mark it 0x80000009, look the server data
/// up by the id in the request (`+0x20`): with a hit the packet carries the server and its
/// buffer words (`+8`, `+0x14` of the entry), without zeros; send it as command 0x80000008
/// (`isceSifSendCmd`, 0x40 bytes). The result is the send's.
pub fn sce_sif_rpc_request_bind(c: &mut Cpu, pkt: u32, st: u32) -> R<u32> {
    let out = call_sce_sif_rpc_get_fpacket_a(c, st)?;
    let client_a = rd32(c, pkt + 0x1c);
    let client_b = rd32(c, pkt + 0x14);
    wr32(c, out + 0x1c, client_a);
    wr32(c, out + 0x14, client_b);
    wr32(c, out + 0x20, 0x8000_0009);
    let id = rd32(c, pkt + 0x20);
    let sd = call_sce_sif_rpc_search_svdata_a(c, id, st)?;
    wr32(c, out + 0x24, sd);
    if sd != 0 {
        let a = rd32(c, sd + 8);
        wr32(c, out + 0x28, a);
        let b = rd32(c, sd + 0x14);
        wr32(c, out + 0x2c, b);
    } else {
        wr32(c, out + 0x28, 0);
        wr32(c, out + 0x2c, 0);
    }
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    gcall(c, ISEND_CMD, [0x8000_0008, out, 0x40, 0])
}
adapter!(sce_sif_rpc_request_bind_a, |c| {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    sce_sif_rpc_request_bind(c, a0, a1)
});

/// `sceSifRpc_RequestCall(pkt)` (0x426c88): queue a call request: the server data
/// `sd = [pkt + 0x34]` goes on its queue `q = [sd + 0x40]` (head when the queue is empty, else
/// behind the tail; it becomes the tail), then takes the call's words from the packet. The old
/// body then woke the queue's thread (`iWakeupThread`) unless its id was negative or its wake
/// word set: no EE thread serves the queue, so nothing is woken.
pub fn sce_sif_rpc_request_call(c: &mut Cpu, pkt: u32) {
    let sd = rd32(c, pkt + 0x34);
    let q = rd32(c, sd + SD_QUEUE);
    if rd32(c, q + Q_HEAD) != 0 {
        let tail = rd32(c, q + Q_TAIL);
        wr32(c, tail + SD_QUEUE_NEXT, sd);
    } else {
        wr32(c, q + Q_HEAD, sd);
    }
    wr32(c, q + Q_TAIL, sd);
    let words = [
        (SD_CLEN, 0x14),
        (SD_CBUF, 0x1c),
        (SD_PARAM, 0x20),
        (SD_LEN, 0x24),
        (SD_RBUF, 0x28),
        (SD_RLEN, 0x2c),
        (SD_REPLY, 0x30),
        (SD_PACKET, 0x10),
    ];
    for (to, from) in words {
        let v = rd32(c, pkt + from);
        wr32(c, sd + to, v);
    }
}
adapter!(sce_sif_rpc_request_call_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_rpc_request_call(c, a0);
    Ok(0)
});

// --- Queues and requests. -------------------------------------------------------------------

/// `sceSifGetNextRequest(q)` (0x4271d8): with interrupts off, take the head request of the
/// queue (the queue's "busy" word `+4` becomes 1 and the head its next one) or, when empty, clear
/// the busy word. The head (0 when empty) is the result.
pub fn sce_sif_get_next_request(c: &mut Cpu, q: u32) -> R<u32> {
    gcall(c, DINTR, [0u32; 0])?;
    let head = rd32(c, q + Q_HEAD);
    if head != 0 {
        let next = rd32(c, head + SD_QUEUE_NEXT);
        wr32(c, q + Q_WAKE, 1);
        wr32(c, q + Q_HEAD, next);
    } else {
        wr32(c, q + Q_WAKE, 0);
    }
    gcall(c, EINTR, [0u32; 0])?;
    Ok(head)
}
adapter!(sce_sif_get_next_request_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_get_next_request(c, a0)
});

/// `sceSifSetRpcQueue(q, thread)` (0x426f48): with interrupts off, initialise the queue (thread
/// id, everything else 0) and append it to the pool's queue list (`SIF_RPC_STATE + 0x28`).
/// The result is `EIntr`'s.
pub fn sce_sif_set_rpc_queue(c: &mut Cpu, q: u32, thread: u32) -> R<u32> {
    gcall(c, DINTR, [0u32; 0])?;
    wr32(c, q + Q_THREAD, thread);
    wr32(c, q + Q_WAKE, 0);
    let head = rd32(c, SIF_RPC_STATE + RS_QUEUES);
    for off in [Q_SVDATA, Q_HEAD, Q_TAIL, Q_NEXT] {
        wr32(c, q + off, 0);
    }
    if head == 0 {
        wr32(c, SIF_RPC_STATE + RS_QUEUES, q);
    } else {
        let mut last = head;
        loop {
            let next = rd32(c, last + Q_NEXT);
            if next == 0 {
                break;
            }
            last = next;
        }
        wr32(c, last + Q_NEXT, q);
    }
    gcall(c, EINTR, [0u32; 0])
}
adapter!(sce_sif_set_rpc_queue_a, |c| {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    sce_sif_set_rpc_queue(c, a0, a1)
});

/// Unlink `entry` from the singly linked list whose head word is at `head` and whose next
/// pointers are `next` bytes into a node: a head match drops it directly, otherwise the node
/// before it skips it. Returns the node the old bodies left in their result: the entry itself
/// for a head match, the node before it, or 0 when it is not in the list.
fn unlink(c: &mut Cpu, head: u32, entry: u32, next: u32) -> u32 {
    let mut node = rd32(c, head);
    if node == entry {
        let n = rd32(c, node + next);
        wr32(c, head, n);
    } else if node != 0 {
        let mut following = rd32(c, node + next);
        if following == entry {
            let n = rd32(c, entry + next);
            wr32(c, node + next, n);
        } else {
            loop {
                node = following;
                if node == 0 {
                    break;
                }
                following = rd32(c, node + next);
                if following == entry {
                    let n = rd32(c, entry + next);
                    wr32(c, node + next, n);
                    break;
                }
            }
        }
    }
    node
}

/// `sceSifRemoveRpc(entry, holder)` (0x4270b0): with interrupts off, unlink the RPC entry from
/// the server's list (head word `holder + 8`, next `+0x38`). The result is the node found
/// before it (see `unlink`).
pub fn sce_sif_remove_rpc(c: &mut Cpu, entry: u32, holder: u32) -> R<u32> {
    gcall(c, DINTR, [0u32; 0])?;
    let node = unlink(c, holder + 8, entry, SD_NEXT);
    gcall(c, EINTR, [0u32; 0])?;
    Ok(node)
}
adapter!(sce_sif_remove_rpc_a, |c| {
    let (a0, a1) = (abi::arg(c, 0), abi::arg(c, 1));
    sce_sif_remove_rpc(c, a0, a1)
});

/// `sceSifRemoveRpcQueue(q)` (0x427148): with interrupts off, unlink the queue from the pool's
/// queue list (head word `SIF_RPC_STATE + 0x28`, next `+0x14`).
pub fn sce_sif_remove_rpc_queue(c: &mut Cpu, q: u32) -> R<u32> {
    gcall(c, DINTR, [0u32; 0])?;
    let node = unlink(c, SIF_RPC_STATE + RS_QUEUES, q, Q_NEXT);
    gcall(c, EINTR, [0u32; 0])?;
    Ok(node)
}
adapter!(sce_sif_remove_rpc_queue_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_remove_rpc_queue(c, a0)
});

/// `sceSifExecRequest(sd)` (0x427230): run one queued request. The server function
/// (`sd + 4`) gets the parameter, buffer and length words (`+0x24`, `+8`, `+0xc`); its result
/// is the reply buffer address and the reply length is `[sd + 0x2c]` when it is nonzero (else
/// 0). A positive buffer length and reply length are written back to memory. Then a fixed
/// packet is taken with interrupts off (`GetFPacket2` with the index in the high half of the
/// flags `[sd + 0x34]` when bit 2 is set, else `GetFPacket`), marked 0x8000000a and filled with
/// the client word, and the reply goes out: with a reply flag (`sd + 0x30`) as command
/// 0x80000008 through `sceSifSendCmd` (retried until it is accepted), without by one or two
/// `sceSifSetDma` entries (the reply data, then the packet; retried until started). The retries
/// wait with `wait_tick`.
pub fn sce_sif_exec_request(c: &mut Cpu, sd: u32) -> R<u32> {
    let func = rd32(c, sd + SD_FUNC);
    let params = [
        rd32(c, sd + SD_PARAM),
        rd32(c, sd + SD_BUF),
        rd32(c, sd + SD_LEN),
    ];
    let result = gcall(c, func, params)?;
    let reply_len = if result != 0 {
        rd32(c, sd + SD_RLEN) as i32
    } else {
        0
    };
    let len = rd32(c, sd + SD_LEN) as i32;
    if len > 0 {
        let buf = rd32(c, sd + SD_BUF);
        gcall(c, WRITEBACK, [buf, len as u32])?;
    }
    if reply_len > 0 {
        gcall(c, WRITEBACK, [result, reply_len as u32])?;
    }
    gcall(c, DINTR, [0u32; 0])?;
    let flags = rd32(c, sd + SD_PACKET);
    let reply = if flags & 4 == 0 {
        call_sce_sif_rpc_get_fpacket_a(c, SIF_RPC_STATE)?
    } else {
        call_sce_sif_rpc_get_fpacket2_a(c, SIF_RPC_STATE, flags >> 16)?
    };
    gcall(c, EINTR, [0u32; 0])?;
    wr32(c, reply + 0x20, 0x8000_000a);
    let client = rd32(c, sd + SD_CBUF);
    wr32(c, reply + 0x1c, client);
    if rd32(c, sd + SD_REPLY) != 0 {
        let dest = rd32(c, sd + SD_RBUF);
        let mut round = 0;
        loop {
            c.g[T0][0] = sx(dest);
            c.g[T1][0] = sx(reply_len as u32);
            let r = gcall(c, SEND_CMD, [0x8000_0008, reply, 0x40, result])?;
            if r != 0 {
                return Ok(r);
            }
            if !wait_tick(
                c,
                &mut round,
                0x0042_72fc,
                "sceSifExecRequest: sceSifSendCmd keeps failing (the old body retried)",
            ) {
                return Ok(0);
            }
        }
    }
    wr32(c, reply + 0x18, 0);
    wr32(c, reply + 0x10, 0);
    lend(c, 0x20, |c, buf| {
        let mut n = 0u32;
        if reply_len > 0 {
            let dest = rd32(c, sd + SD_RBUF);
            wr32(c, buf, result);
            wr32(c, buf + 4, dest);
            wr32(c, buf + 8, reply_len as u32);
            wr32(c, buf + 0xc, 0);
            n = 1;
        }
        let entry = buf + n * 0x10;
        let packet_dest = rd32(c, sd + SD_CLEN);
        wr32(c, entry, reply);
        wr32(c, entry + 4, packet_dest);
        wr32(c, entry + 8, 0x40);
        wr32(c, entry + 0xc, 0);
        n += 1;
        let mut round = 0;
        loop {
            let id = call_sce_sif_set_dma_a(c, buf, n)?;
            if id != 0 {
                return Ok(id);
            }
            if !wait_tick(
                c,
                &mut round,
                0x0042_73b0,
                "sceSifExecRequest: sceSifSetDma keeps failing (the old body retried)",
            ) {
                return Ok(0);
            }
        }
    })
}
adapter!(sce_sif_exec_request_a, |c| {
    let a0 = abi::arg(c, 0);
    sce_sif_exec_request(c, a0)
});

/// The replacements of this unit: (address, register adapter, name).
/// libmrpc_FreePacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libmrpc_free_packet_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040b2b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libmrpc_free_packet_a)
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
        libmrpc_free_packet(c, a0);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifDmaStat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_dma_stat_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_dma_stat_a)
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
        let id = x0;
        firmware_stub(c, Firmware::SifDmaStat { id });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifSetDma called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_set_dma_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424160;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_set_dma_a)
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
        let (transfers, count) = (x0, x1);
        firmware_stub(c, Firmware::SifSetDma { transfers, count });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// isceSifSetDma called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_isce_sif_set_dma_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424170;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(isce_sif_set_dma_a)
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
        let (transfers, count) = (x0, x1);
        firmware_stub(c, Firmware::SifSetDma { transfers, count });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// isceSifSetDChain called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_isce_sif_set_dchain_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(isce_sif_set_dchain_a)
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
        firmware_stub(c, Firmware::SifSetDChain { interrupt: true });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifSetReg called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_set_reg_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004241a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_set_reg_a)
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
        let (reg, value) = (x0, x1);
        firmware_stub(c, Firmware::SifSetReg { reg, value });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifGetReg called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_get_reg_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004241b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_get_reg_a)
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
        let reg = x0;
        firmware_stub(c, Firmware::SifGetReg { reg });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Deci2Call called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_deci2_call_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004241d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(deci2_call_a)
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
        let (function, param) = (x0, x1);
        firmware_stub(c, Firmware::Deci2Call { function, param });
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifRemoveCmdHandler called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_remove_cmd_handler_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00426050;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_remove_cmd_handler_a)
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
        sce_sif_remove_cmd_handler(c, a0 as i32);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libmrpc_GetPacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libmrpc_get_packet_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040b208;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libmrpc_get_packet_a)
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
        let r: R<u32> = {
            let a0 = x0;
            libmrpc_get_packet(c, a0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifRpc_GetFPacket called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_rpc_get_fpacket_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00426698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_rpc_get_fpacket_a)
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
        let r: R<u32> = {
            let a0 = x0;
            Ok(sce_sif_rpc_get_fpacket(c, a0))
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifRpc_GetFPacket2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_rpc_get_fpacket2_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004266c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_rpc_get_fpacket2_a)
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
        let r: R<u32> = {
            let (a0, a1) = (x0, x1);
            sce_sif_rpc_get_fpacket2(c, a0, a1 as i32)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifRpc_SearchSvdata called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_rpc_search_svdata_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00426a48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_rpc_search_svdata_a)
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
        let r: R<u32> = {
            let (a0, a1) = (x0, x1);
            Ok(sce_sif_rpc_search_svdata(c, a0, a1))
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifGetNextRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_get_next_request_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004271d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_get_next_request_a)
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
        let r: R<u32> = {
            let a0 = x0;
            sce_sif_get_next_request(c, a0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifFreeIopHeap called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_free_iop_heap_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042ac90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_free_iop_heap_a)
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
        let r: R<u32> = {
            let a0 = x0;
            sce_sif_free_iop_heap(c, a0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifFreeSysMemory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_free_sys_memory_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042ad08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_free_sys_memory_a)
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
        let r: R<u32> = {
            let a0 = x0;
            sce_sif_free_sys_memory(c, a0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifLoadModuleBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_load_module_buffer_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042b230;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_load_module_buffer_a)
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
        let ra = c.g[RA][0];
        let r: R<u32> = {
            let (a0, a1, a2, a3) = (x0, x1, x2, x3);
            sce_sif_load_module_buffer(c, a0, a1, a2, a3)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifSearchModuleByName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_search_module_by_name_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042b6d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_search_module_by_name_a)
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
        let r: R<u32> = {
            let a0 = x0;
            sce_sif_search_module_by_name(c, a0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _sceSifLoadElfPart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_load_elf_part_worker_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042baa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_load_elf_part_worker_a)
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
        let ra = c.g[RA][0];
        let r: R<u32> = {
            let (a0, a1, a2, a3) = (x0, x1, x2, x3);
            sce_sif_load_elf_part_worker(c, a0, a1, a2, a3)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifResetIop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_reset_iop_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042bdc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_reset_iop_a)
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
        let r: R<u32> = {
            let (a0, a1) = (x0, x1);
            sce_sif_reset_iop(c, a0, a1)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifMInitRpc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_minit_rpc_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0040b130;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_minit_rpc_a)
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
        let mode = x0;
        let r = sce_sif_minit_rpc(c, mode).map(|_| 0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifInitRpc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_init_rpc_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00426408;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_init_rpc_a)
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
        let r: R<u32> = sce_sif_init_rpc(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifExecRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_exec_request_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00427230;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_exec_request_a)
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
        let r: R<u32> = {
            let a0 = x0;
            sce_sif_exec_request(c, a0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifLoadModule called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_load_module_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042ba68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_load_module_a)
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
        let r: R<u32> = {
            let (a0, a1, a2) = (x0, x1, x2);
            sce_sif_load_module(c, a0, a1, a2)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifStopDma called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_stop_dma_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00424070;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_stop_dma_a)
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
        firmware_stub(c, Firmware::SifStopDma);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifExitRpc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_exit_rpc_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004265a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_exit_rpc_a)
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
        let r: R<u32> = sce_sif_exit_rpc(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceSifLoadFileInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_load_file_init_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042b068;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_load_file_init_a)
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
        let r: R<u32> = sce_sif_load_file_init(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libkernl_LoadfileNeedsRebind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libkernl_loadfile_needs_rebind_a(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042b168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(libkernl_loadfile_needs_rebind_a)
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
        let r: R<u32> = { libkernl_loadfile_needs_rebind(c) };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _sceSifLoadModule called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_load_module_worker_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042b840;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_load_module_worker_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r: R<u32> = {
            let (a0, a1, a2, a3, t0) = (x0, x1, x2, x3, x4);
            sce_sif_load_module_worker(c, a0, a1, a2, a3, t0)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _sceSifSendCmd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_sif_send_cmd_inner_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00426078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_sif_send_cmd_inner_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r: R<u32> = {
            let (cmd, flags, pkt, size) = (x0, x1, x2, x3);
            let (data, dest, len) = (x4, x5, x6);
            sce_sif_send_cmd_inner(c, cmd, flags, pkt, size, data, dest, len as i32)
        };
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0042_68f0, sce_sif_get_other_data_a, "sceSifGetOtherData"),
    (0x0040_b400, sce_sif_mbind_rpc_a, "sceSifMBindRpc"),
    (0x0040_b6d0, sce_sif_mcall_rpc_a, "sceSifMCallRpc"),
    (0x0040_b5b0, sce_sif_mterm_rpc_a, "sceSifMTermRpc"),
    (0x0042_73f8, sce_sif_rpc_loop_a, "sceSifRpcLoop"),
    (0x0040_b2d0, libmrpc_request_end_a, "libmrpc_RequestEnd"),
    (0x0042_4a20, i_enable_intc_a, "iEnableIntc"),
    (0x0042_4a40, i_disable_intc_a, "iDisableIntc"),
    (0x0042_4a60, i_enable_dmac_a, "iEnableDmac"),
    (0x0042_4a80, i_disable_dmac_a, "iDisableDmac"),
    (0x0042_4140, sce_sif_dma_stat_a, "sceSifDmaStat"),
    (0x0042_4160, sce_sif_set_dma_a, "sceSifSetDma"),
    (0x0042_4190, isce_sif_set_dchain_a, "isceSifSetDChain"),
    (
        0x0042_6230,
        sce_sif_cmd_intr_handler_a,
        "sceSifCmdIntrHandler",
    ),
    (
        0x0042_ac10,
        sce_sif_alloc_sys_memory_a,
        "sceSifAllocSysMemory",
    ),
    (0x0042_ac90, sce_sif_free_iop_heap_a, "sceSifFreeIopHeap"),
    (
        0x0042_ad08,
        sce_sif_free_sys_memory_a,
        "sceSifFreeSysMemory",
    ),
    (0x0042_ad28, sce_sif_load_iop_heap_a, "sceSifLoadIopHeap"),
    (0x0042_ae18, sce_sif_query_mem_size_a, "sceSifQueryMemSize"),
    (
        0x0042_ae88,
        sce_sif_query_max_free_mem_size_a,
        "sceSifQueryMaxFreeMemSize",
    ),
    (
        0x0042_aef8,
        sce_sif_query_total_free_mem_size_a,
        "sceSifQueryTotalFreeMemSize",
    ),
    (
        0x0042_af68,
        sce_sif_query_block_top_address_a,
        "sceSifQueryBlockTopAddress",
    ),
    (
        0x0042_afe8,
        sce_sif_query_block_size_a,
        "sceSifQueryBlockSize",
    ),
    (0x0042_b068, sce_sif_load_file_init_a, "sceSifLoadFileInit"),
    (
        0x0042_b168,
        libkernl_loadfile_needs_rebind_a,
        "libkernl_LoadfileNeedsRebind",
    ),
    (
        0x0042_b1f8,
        sce_sif_load_file_reset_a,
        "sceSifLoadFileReset",
    ),
    (
        0x0042_b230,
        sce_sif_load_module_buffer_a,
        "sceSifLoadModuleBuffer",
    ),
    (0x0042_b438, sce_sif_stop_module_a, "sceSifStopModule"),
    (0x0042_b640, sce_sif_unload_module_a, "sceSifUnloadModule"),
    (
        0x0042_b6d0,
        sce_sif_search_module_by_name_a,
        "sceSifSearchModuleByName",
    ),
    (
        0x0042_b770,
        sce_sif_search_module_by_address_a,
        "sceSifSearchModuleByAddress",
    ),
    (0x0042_4070, sce_sif_stop_dma_a, "sceSifStopDma"),
    (0x0042_4150, isce_sif_dma_stat_a, "isceSifDmaStat"),
    (0x0042_4170, isce_sif_set_dma_a, "isceSifSetDma"),
    (0x0040_b130, sce_sif_minit_rpc_a, "sceSifMInitRpc"),
    (0x0040_b1f8, sce_sif_mexit_rpc_a, "sceSifMExitRpc"),
    (
        0x0040_b3d8,
        sce_sif_mbind_rpc_default_a,
        "sceSifMBindRpcDefault",
    ),
    (0x0040_b208, libmrpc_get_packet_a, "libmrpc_GetPacket"),
    (0x0040_b2b0, libmrpc_free_packet_a, "libmrpc_FreePacket"),
    (
        0x0042_b800,
        sce_sif_load_module_buffer_2_a,
        "sceSifLoadModuleBuffer_",
    ),
    (
        0x0042_b820,
        sce_sif_load_start_module_buffer_a,
        "sceSifLoadStartModuleBuffer",
    ),
    (
        0x0042_b840,
        sce_sif_load_module_worker_a,
        "_sceSifLoadModule",
    ),
    (0x0042_ba68, sce_sif_load_module_a, "sceSifLoadModule"),
    (
        0x0042_ba88,
        sce_sif_load_start_module_a,
        "sceSifLoadStartModule",
    ),
    (
        0x0042_baa8,
        sce_sif_load_elf_part_worker_a,
        "_sceSifLoadElfPart",
    ),
    (0x0042_bbb0, sce_sif_load_elf_part_a, "sceSifLoadElfPart"),
    (0x0042_bbf8, sce_sif_iop_get_val_a, "sceSifIopGetVal"),
    (0x0042_bce8, sce_sif_iop_set_val_a, "sceSifIopSetVal"),
    (0x0042_bdc8, sce_sif_reset_iop_a, "sceSifResetIop"),
    (0x0042_bf08, sce_sif_is_alive_iop_a, "sceSifIsAliveIop"),
    (0x0042_bf30, sce_sif_sync_iop_a, "sceSifSyncIop"),
    (0x0042_bf68, sce_sif_reboot_iop_a, "sceSifRebootIop"),
    (0x0042_4180, sce_sif_set_dchain_a, "sceSifSetDChain"),
    (0x0042_41a0, sce_sif_set_reg_a, "sceSifSetReg"),
    (0x0042_41b0, sce_sif_get_reg_a, "sceSifGetReg"),
    (0x0042_41d0, deci2_call_a, "Deci2Call"),
    (
        0x0042_5ce0,
        sce_sif_cmd_change_addr_handler_a,
        "sceSifCmd_ChangeAddrHandler",
    ),
    (
        0x0042_6050,
        sce_sif_remove_cmd_handler_a,
        "sceSifRemoveCmdHandler",
    ),
    (0x0042_61f0, isce_sif_send_cmd_a, "isceSifSendCmd"),
    (0x0042_6078, sce_sif_send_cmd_inner_a, "_sceSifSendCmd"),
    (0x0042_6408, sce_sif_init_rpc_a, "sceSifInitRpc"),
    (0x0042_65a8, sce_sif_exit_rpc_a, "sceSifExitRpc"),
    (
        0x0042_6698,
        sce_sif_rpc_get_fpacket_a,
        "sceSifRpc_GetFPacket",
    ),
    (
        0x0042_66c8,
        sce_sif_rpc_get_fpacket2_a,
        "sceSifRpc_GetFPacket2",
    ),
    (
        0x0042_6a48,
        sce_sif_rpc_search_svdata_a,
        "sceSifRpc_SearchSvdata",
    ),
    (
        0x0042_6a98,
        sce_sif_rpc_request_bind_a,
        "sceSifRpc_RequestBind",
    ),
    (
        0x0042_6c88,
        sce_sif_rpc_request_call_a,
        "sceSifRpc_RequestCall",
    ),
    (0x0042_6f48, sce_sif_set_rpc_queue_a, "sceSifSetRpcQueue"),
    (0x0042_70b0, sce_sif_remove_rpc_a, "sceSifRemoveRpc"),
    (
        0x0042_7148,
        sce_sif_remove_rpc_queue_a,
        "sceSifRemoveRpcQueue",
    ),
    (
        0x0042_71d8,
        sce_sif_get_next_request_a,
        "sceSifGetNextRequest",
    ),
    (0x0042_7230, sce_sif_exec_request_a, "sceSifExecRequest"),
];

// =============================================================================================
// Tests: each typed function against the generated body (the old register-level code) at the
// kernel boundary (`boundary_mapped` with `kernel_map`: the old body's semaphore calls are
// dropped, its interrupt masks become `irq_enable` records). The heavy library callees are
// replaced by gated fakes (gate word `GATE`; a callee's result can be forced).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        boundary_mapped, fall_back, hook, kernel_map, logged_targets, machine, mix,
    };
    use crate::difftest::{Rng, SP};

    const GATE: u32 = 0x00a3_0000;
    const MAGIC: u32 = 0x7369_6674;
    /// Set: the fake `sceSifSendCmd` runs the reply handler (clears the client's packet word).
    const REPLY: u32 = 0x00a3_0004;
    /// `sceSifGetNextRequest`: answers so far, answers that are requests.
    const NEXT_N: u32 = 0x00a3_0008;
    const NEXT_K: u32 = 0x00a3_000c;
    const FORCE: u32 = 0x00a4_0000;

    /// The client block and the buffers of the fixtures.
    const CLIENT: u32 = 0x0098_0000;
    const BUF0: u32 = 0x0098_1000;
    const BUF1: u32 = 0x0098_2000;

    /// The client words the typed side writes differently (the kernel ids the old body stored).
    const SKIP: [std::ops::Range<u32>; 2] = [
        CLIENT + C_REPLY_SEMA..CLIENT + C_REPLY_SEMA + 4,
        CLIENT + C_LOCK_SEMA..CLIENT + C_LOCK_SEMA + 4,
    ];

    thread_local! {
        static FATAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, _: &str) {
        FATAL.with(|f| f.set(f.get() + 1));
    }

    fn decline(_: &mut Cpu, _: SifRpc) -> Option<[u32; 3]> {
        None
    }

    fn st(c: &mut Cpu, seed: u32, salt: u64, pc: u32) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.hooks.fatal = rec_fatal;
        // The packet path: the machine's native RPC would answer Bind/Call at once.
        c.hooks.sif_rpc = decline;
        c.pc = pc;
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// Pin the answer of callee `addr` (stored plus one: 0 is "not forced").
    fn force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus
            .write32(FORCE + ((addr >> 2) & 0xfff) * 4, v.wrapping_add(1));
    }

    fn fake_leaf(c: &mut Cpu, addr: u32) {
        // A callee that answers 0 for its next n calls (`fail_n`).
        let fails_at = 0x00a5_0000 + ((addr >> 2) & 0xfff) * 4;
        let fails = c.bus.read32(fails_at);
        if fails != 0 {
            c.bus.write32(fails_at, fails - 1);
            c.g[V0][0] = 0;
            abi::ret(c);
            return;
        }
        let forced = c.bus.read32(FORCE + ((addr >> 2) & 0xfff) * 4);
        let mut v0 = if forced != 0 {
            sx(forced.wrapping_sub(1))
        } else {
            0x0080_0010 + (mix(addr as u64) & 0x3fff0)
        };
        if addr == SEND_CMD && c.bus.read32(REPLY) == MAGIC {
            // The reply handler ran inside the send: the client has no outstanding packet.
            let pkt = abi::arg(c, 1);
            let client = c.bus.read32(pkt + P_CLIENT);
            c.bus.write32(client + C_PACKET, 0);
        }
        if addr == GET_NEXT_REQUEST {
            let n = c.bus.read32(NEXT_N);
            c.bus.write32(NEXT_N, n + 1);
            if n < c.bus.read32(NEXT_K) {
                v0 = 0x0080_0010 + (mix(n as u64) & 0x3fff0);
            } else {
                // The queue is empty: the old body sleeps, then reaches its back edge, where
                // the due event unwinds it (the loop never ends by itself).
                v0 = 0;
                c.next_event = c.cycles;
            }
        }
        c.g[V0][0] = v0;
        abi::ret(c);
    }

    macro_rules! fake {
        ($name:ident, $addr:literal, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                fake_leaf(c, $addr);
            }
        };
    }

    fake!(fake_004265d0, 0x004265d0, f_004265d0__generated);
    fake!(fake_00426678, 0x00426678, f_00426678__generated);
    fake!(fake_004261b0, 0x004261b0, f_004261b0__generated);
    fake!(fake_0040b208, 0x0040b208, f_0040b208__generated);
    fake!(fake_0040b2b0, 0x0040b2b0, f_0040b2b0__generated);
    fake!(fake_00426358, 0x00426358, f_00426358__generated);
    fake!(fake_00425c60, 0x00425c60, f_00425c60__generated);
    fake!(fake_004271d8, 0x004271d8, f_004271d8__generated);
    fake!(fake_00427230, 0x00427230, f_00427230__generated);

    fn install_fakes() {
        let slots: [(u32, fn(&mut Cpu)); 9] = [
            (0x0042_65d0, fake_004265d0),
            (0x0042_6678, fake_00426678),
            (0x0042_61b0, fake_004261b0),
            (0x0040_b208, fake_0040b208),
            (0x0040_b2b0, fake_0040b2b0),
            (0x0042_6358, fake_00426358),
            (0x0042_5c60, fake_00425c60),
            (0x0042_71d8, fake_004271d8),
            (0x0042_7230, fake_00427230),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (r, v) in R.iter().zip(a) {
            c.g[*r][0] = sx(*v);
        }
    }

    // --- The mask wrappers. ---------------------------------------------------------------

    macro_rules! irq_test {
        ($name:ident, $gen:ident, $adapter:ident, $pc:literal) => {
            /// The old body forwards `a0` to the kernel stub (mapped to `irq_enable`): the
            /// same record and the same answer, for several lines.
            #[test]
            fn $name() {
                boundary_mapped(
                    $adapter,
                    8,
                    &|c, seed| {
                        st(c, seed, $pc, $pc);
                        c.g[A0][0] = (seed * 5 + 1) as u64;
                    },
                    kernel_map,
                    &[],
                );
            }
        };
    }

    irq_test!(
        i_enable_intc_matches,
        f_00424a20__generated,
        i_enable_intc_a,
        0x424a20
    );
    irq_test!(
        i_disable_intc_matches,
        f_00424a40__generated,
        i_disable_intc_a,
        0x424a40
    );
    irq_test!(
        i_enable_dmac_matches,
        f_00424a60__generated,
        i_enable_dmac_a,
        0x424a60
    );
    irq_test!(
        i_disable_dmac_matches,
        f_00424a80__generated,
        i_disable_dmac_a,
        0x424a80
    );

    // --- sceSifGetOtherData. --------------------------------------------------------------

    /// Branches: no packet (-1, seeds % 5 == 0); mode bit 0 set and clear (the old body's
    /// semaphore create/wait/delete dropped by the map); the send fails (-2, packet freed,
    /// seeds % 3 == 0); the send succeeds (0). Not reachable: the old `CreateSema` failure
    /// (-3: the kernel is gone).
    #[test]
    fn sce_sif_get_other_data_matches() {
        install_fakes();
        boundary_mapped(
            sce_sif_get_other_data_a,
            30,
            &|c, seed| {
                st(c, seed, 0x4268f0, 0x4268f0);
                if seed % 5 == 0 {
                    force(c, RPC_GET_PACKET, 0);
                }
                if seed % 3 == 0 {
                    force(c, SEND_CMD, 0);
                }
                set_args(
                    c,
                    &[
                        CLIENT,
                        0x1000 + seed,
                        BUF0 + seed * 4,
                        0x40 * seed,
                        seed % 2,
                    ],
                );
            },
            kernel_map,
            &SKIP,
        );
    }

    // --- Multi-client RPC. ----------------------------------------------------------------

    fn client_setup(c: &mut Cpu, seed: u32) {
        for i in 0..16 {
            c.bus.write32(CLIENT + i * 4, 0);
        }
        c.bus.write32(CLIENT + C_LOCK_SEMA, 0x1234);
        c.bus.write32(CLIENT + C_SERVER, 0x00f0_0000 + seed);
        c.bus.write32(CLIENT + C_BUFF, 0x0123_0000 + seed);
        c.bus.write32(CLIENT + C_RPC, 0x4400 + seed);
        c.bus.write32(CLIENT + C_RETURN, 0x7700 + seed);
    }

    /// Branches (seed % 5): nonzero mode (message, -1); no packet (-1); the send fails (-2,
    /// packet freed); the reply arrived (0); no reply (the typed side halts, answers 0 as the
    /// old body, which did not block here). Not reachable: the old `CreateSema` failures (-3).
    #[test]
    fn sce_sif_mbind_rpc_matches() {
        install_fakes();
        boundary_mapped(
            sce_sif_mbind_rpc_a,
            20,
            &|c, seed| {
                st(c, seed, 0x40b400, 0x40b400);
                client_setup(c, seed);
                match seed % 5 {
                    1 => force(c, MRPC_GET_PACKET, 0),
                    2 => force(c, SEND_CMD, 0),
                    3 => c.bus.write32(REPLY, MAGIC),
                    _ => {}
                }
                let mode = (seed % 5 == 0) as u32;
                set_args(c, &[CLIENT, 0x2222 + seed, mode, 0x11, 0x22, 0x33]);
            },
            kernel_map,
            &SKIP,
        );
    }

    /// Branches (seed % 7): nonzero mode; misaligned send buffer; misaligned receive buffer;
    /// no packet; the send fails; the reply arrived; no reply (halts, returns 0). Variants
    /// (seed / 7 % 5): distinct buffers with positive sizes, the same buffer with the send
    /// size smaller / larger, both sizes 0, a negative send size (no writeback). Not
    /// reachable: the old fire-and-forget arm (mode bit 0 behind the mode-0 check) and the
    /// `CreateSema` failure (-3).
    #[test]
    fn sce_sif_mcall_rpc_matches() {
        install_fakes();
        boundary_mapped(
            sce_sif_mcall_rpc_a,
            70,
            &|c, seed| {
                st(c, seed, 0x40b6d0, 0x40b6d0);
                client_setup(c, seed);
                let kind = seed % 7;
                match kind {
                    3 => force(c, MRPC_GET_PACKET, 0),
                    4 => force(c, SEND_CMD, 0),
                    5 => c.bus.write32(REPLY, MAGIC),
                    _ => {}
                }
                let (mut send, mut recv, ssize, rsize) = match seed / 7 % 5 {
                    0 => (BUF0, BUF1, 0x40, 0x80),
                    1 => (BUF0, BUF0, 0x40, 0x80),
                    2 => (BUF0, BUF0, 0x80, 0x40),
                    3 => (BUF0, BUF1, 0, 0),
                    _ => (BUF0, BUF1, -8i32 as u32, 0x20),
                };
                if kind == 1 {
                    send += 4;
                }
                if kind == 2 {
                    recv += 0x44;
                }
                let mode = (kind == 0) as u32;
                let end_func = if seed % 2 == 0 { 0 } else { 0x0041_2345 };
                set_args(
                    c,
                    &[
                        CLIENT,
                        0x200 + seed,
                        mode,
                        send,
                        ssize,
                        recv,
                        rsize,
                        end_func,
                    ],
                );
                c.bus.write32(SP, 0x00a5_0000 + seed);
            },
            kernel_map,
            &SKIP,
        );
    }

    /// Branches (seed % 5): nonzero mode; no packet; the send fails; the reply arrived (the
    /// client's reply word is the result); no reply (halts, returns the reply word).
    #[test]
    fn sce_sif_mterm_rpc_matches() {
        install_fakes();
        boundary_mapped(
            sce_sif_mterm_rpc_a,
            20,
            &|c, seed| {
                st(c, seed, 0x40b5b0, 0x40b5b0);
                client_setup(c, seed);
                match seed % 5 {
                    1 => force(c, MRPC_GET_PACKET, 0),
                    2 => force(c, SEND_CMD, 0),
                    3 => c.bus.write32(REPLY, MAGIC),
                    _ => {}
                }
                set_args(c, &[CLIENT, (seed % 5 == 0) as u32]);
            },
            kernel_map,
            &SKIP,
        );
    }

    /// The reply codes: call (with and without an end function), bind, the no-op 0x1c,
    /// terminate, and others below, above and positive. The old body's semaphore signals are
    /// dropped by the map; the packet is freed and the client's packet word cleared in every
    /// case.
    #[test]
    fn libmrpc_request_end_matches() {
        install_fakes();
        const REPLY_AT: u32 = 0x0099_0000;
        boundary_mapped(
            libmrpc_request_end_a,
            24,
            &|c, seed| {
                let mut r = st(c, seed, 0x40b2d0, 0x40b2d0);
                client_setup(c, seed);
                c.bus.write32(CLIENT + C_PACKET, 0x0088_0000 + seed * 0x40);
                c.bus.write32(
                    CLIENT + C_REPLY_SEMA,
                    if seed % 2 == 0 { 0x40 } else { NO_SEMA },
                );
                c.bus.write32(
                    CLIENT + C_END_FUNC,
                    if seed % 3 == 0 { 0 } else { 0x0041_2345 },
                );
                c.bus.write32(CLIENT + C_END_PARAM, 0x5150 + seed);
                const CODES: [u32; 8] = [
                    0x8000_001a,
                    0x8000_0019,
                    0x8000_001c,
                    0x8000_001d,
                    0x8000_0018,
                    0x8000_001e,
                    5,
                    0x8000_001a,
                ];
                c.bus.write32(REPLY_AT + 0x1c, CLIENT);
                c.bus.write32(REPLY_AT + 0x20, CODES[(seed % 8) as usize]);
                for o in [0x24, 0x28, 0x2c] {
                    c.bus.write32(REPLY_AT + o, r.next_u32());
                }
                set_args(c, &[REPLY_AT]);
            },
            kernel_map,
            &[],
        );
    }

    fn hook_bind(_: &mut Cpu, op: SifRpc) -> Option<[u32; 3]> {
        match op {
            SifRpc::Bind { server } => Some([server ^ 0xacac_acac, 0xdead_bef0, 0xdead_cafe]),
            _ => None,
        }
    }

    /// The machine answers the bind: the client holds the reply's words and no packet, and
    /// no semaphore; nothing was sent.
    #[test]
    fn mbind_through_the_hook_leaves_the_client_bound() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 3, 1, 0x40b400);
        client_setup(&mut c, 3);
        c.bus.write32(CLIENT + C_PACKET, 0x99);
        c.hooks.sif_rpc = hook_bind;
        set_args(&mut c, &[CLIENT, 0x5000, 0, 0x800, 0x2000, 0x20]);
        c.g[RA][0] = 0x1234;
        sce_sif_mbind_rpc_a(&mut c);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.pc, 0x1234);
        assert_eq!(c.bus.read32(CLIENT + C_SERVER), 0x5000 ^ 0xacac_acac);
        assert_eq!(c.bus.read32(CLIENT + C_BUFF), 0xdead_bef0);
        assert_eq!(c.bus.read32(CLIENT + C_CBUFF), 0xdead_cafe);
        assert_eq!(c.bus.read32(CLIENT + C_PACKET), 0);
        assert_eq!(c.bus.read32(CLIENT + C_REPLY_SEMA), NO_SEMA);
        assert_eq!(c.bus.read32(CLIENT + C_RPC), 0x5000);
        assert_eq!(c.bus.read32(CLIENT + C_BIND2), 0x2000);
        assert!(logged_targets(&mut c).is_empty());
    }

    fn hook_call(c: &mut Cpu, op: SifRpc) -> Option<[u32; 3]> {
        if let SifRpc::Call {
            serve,
            fno,
            send,
            ssize,
            recv,
            rsize,
        } = op
        {
            let sum = [serve, fno, send, ssize, recv, rsize]
                .iter()
                .fold(0u32, |a, b| a.wrapping_add(*b));
            c.bus.write32(0x00a6_0000, sum);
        }
        Some([0; 3])
    }

    /// The machine runs the call: it got the client's server word and the arguments, the end
    /// function ran with its argument, the client holds no packet; nothing was sent.
    #[test]
    fn mcall_through_the_hook_runs_the_end_function() {
        // An end function where the function table has no code (a fake: the call is logged).
        // An address inside the game's code would run the function that contains it.
        const END_FUNC: u32 = crate::difftest::fakes::FAKE + 0x40;
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 4, 2, 0x40b6d0);
        client_setup(&mut c, 4);
        c.bus.write32(CLIENT + C_PACKET, 0x99);
        c.hooks.sif_rpc = hook_call;
        set_args(&mut c, &[CLIENT, 7, 0, BUF0, 0x40, BUF1, 0x80, END_FUNC]);
        c.bus.write32(SP, 0xabcd);
        c.g[RA][0] = 0x1234;
        sce_sif_mcall_rpc_a(&mut c);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.pc, 0x1234);
        let sum = (0x00f0_0000u32 + 4)
            .wrapping_add(7)
            .wrapping_add(BUF0)
            .wrapping_add(0x40)
            .wrapping_add(BUF1)
            .wrapping_add(0x80);
        assert_eq!(c.bus.read32(0x00a6_0000), sum);
        assert_eq!(c.bus.read32(CLIENT + C_PACKET), 0);
        assert_eq!(c.bus.read32(CLIENT + C_END_FUNC), END_FUNC);
        assert_eq!(c.bus.read32(CLIENT + C_END_PARAM), 0xabcd);
        // The end function is the only guest call (the table has no code there: a fake).
        assert_eq!(logged_targets(&mut c), vec![END_FUNC]);
    }

    /// The halts: a reply that never came (all three commands) says so, once each.
    #[test]
    fn unanswered_packets_halt() {
        install_fakes();
        for which in 0..3 {
            let mut c = crate::difftest::fresh();
            st(&mut c, 1, 9, 0);
            client_setup(&mut c, 1);
            FATAL.with(|f| f.set(0));
            match which {
                0 => {
                    set_args(&mut c, &[CLIENT, 1, 0, 1, 2, 3]);
                    sce_sif_mbind_rpc_a(&mut c);
                }
                1 => {
                    set_args(&mut c, &[CLIENT, 1, 0, BUF0, 0x40, BUF1, 0x40, 0]);
                    c.bus.write32(SP, 0);
                    sce_sif_mcall_rpc_a(&mut c);
                }
                _ => {
                    set_args(&mut c, &[CLIENT, 0]);
                    sce_sif_mterm_rpc_a(&mut c);
                }
            }
            assert_eq!(FATAL.with(|f| f.get()), 1, "command {which}");
        }
    }

    // --- sceSifRpcLoop. -------------------------------------------------------------------

    /// k requests (seed % 4), then an empty queue: the old body runs the requests and sleeps
    /// (the map drops the sleep) until the event this fixture makes due unwinds it; the typed
    /// loop runs the same requests and waits where the old body slept, for a request that never
    /// comes into the queue (its head stays 0), until its bound halts it (recorded). The same
    /// calls: `GetNextRequest` k + 1 times, `ExecRequest` k times with each request.
    #[test]
    fn sce_sif_rpc_loop_matches() {
        const ASLEEP: u32 = 0xdead_0000;
        install_fakes();
        boundary_mapped(
            |c| {
                FATAL.with(|f| f.set(0));
                sce_sif_rpc_loop_a(c);
                assert_eq!(FATAL.with(|f| f.get()), 1, "the loop halts");
                c.pc = ASLEEP;
            },
            12,
            &|c, seed| {
                st(c, seed, 0x4273f8, 0x4273f8);
                c.bus.write32(NEXT_N, 0);
                c.bus.write32(NEXT_K, seed % 4);
                // The loop's one system call is `SleepThread`.
                c.hooks.syscall = |c, _| c.pc = ASLEEP;
                c.hooks.event = |_| true;
                let queue = 0x00a7_0000 + seed * 0x40;
                c.bus.write32(queue + Q_HEAD, 0);
                set_args(c, &[queue]);
            },
            kernel_map,
            &[],
        );
    }

    /// Events delivered in [`rpc_loop_serves_requests_that_come_in`]; at the event numbered
    /// `QUEUE_AT` a request comes into the queue at `0x00a7_0000`.
    const QUEUE: u32 = 0x00a7_0000;
    thread_local! {
        static EVENTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static QUEUE_AT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// Count the calls of the fake leaf `addr`: it answers 0 for its next `n` calls (n large),
    /// [`zero_answers_used`] says how many it made.
    fn count_calls(c: &mut Cpu, addr: u32) {
        c.bus
            .write32(0x00a5_0000 + ((addr >> 2) & 0xfff) * 4, 0x1000_0000);
    }

    fn zero_answers_used(c: &mut Cpu, addr: u32) -> u32 {
        0x1000_0000 - c.bus.read32(0x00a5_0000 + ((addr >> 2) & 0xfff) * 4)
    }

    fn queueing_event(c: &mut Cpu) -> bool {
        let n = EVENTS.with(|e| {
            e.set(e.get() + 1);
            e.get()
        });
        let at = QUEUE_AT.with(|q| q.get());
        if n == at {
            c.bus.write32(QUEUE + Q_HEAD, 0x00a7_8000);
            // The fake `GetNextRequest` answers two more requests.
            let next = c.bus.read32(NEXT_N);
            c.bus.write32(NEXT_K, next + 2);
        } else if n > at && c.bus.read32(NEXT_N) > c.bus.read32(NEXT_K) {
            // Taken and the queue asked again (the fake does not clear the head as the real
            // `GetNextRequest` does).
            c.bus.write32(QUEUE + Q_HEAD, 0);
        }
        c.next_event = c.cycles + 1000;
        false
    }

    /// The typed loop alone (the old body slept on a kernel the test machine does not have):
    /// two requests run, the queue is empty, a request comes in at the third event of the wait
    /// (the head is set, the fake answers two more), both run (`GetNextRequest` 3 + 3 times,
    /// `ExecRequest` 4 times), then no request comes for the bound: a halt, no return.
    #[test]
    fn rpc_loop_serves_requests_that_come_in() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 2, 3, 0x4273f8);
        c.bus.write32(NEXT_N, 0);
        c.bus.write32(NEXT_K, 2);
        c.bus.write32(QUEUE + Q_HEAD, 0);
        count_calls(&mut c, EXEC_REQUEST);
        EVENTS.with(|e| e.set(0));
        QUEUE_AT.with(|q| q.set(3));
        c.hooks.event = queueing_event;
        c.next_event = c.cycles;
        set_args(&mut c, &[QUEUE]);
        c.g[RA][0] = 0x1234;
        FATAL.with(|f| f.set(0));
        sce_sif_rpc_loop_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_eq!(c.bus.read32(NEXT_N), 6);
        assert_eq!(zero_answers_used(&mut c, EXEC_REQUEST), 4);
        assert_ne!(c.pc, 0x1234);
    }

    /// The job form: it runs the queued requests, yields while the queue is empty (no calls
    /// across polls), and runs the request that comes in at the next poll.
    #[test]
    fn rpc_loop_job_yields_on_an_empty_queue() {
        use ssx3_ee_rt::exec::Executor;
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 2, 3, 0x4273f8);
        c.bus.write32(NEXT_N, 0);
        c.bus.write32(NEXT_K, 1);
        c.bus.write32(QUEUE + Q_HEAD, 0);
        // The empty answer makes an event due; nothing here delivers one.
        c.hooks.event = |c| {
            c.next_event = u64::MAX;
            false
        };
        let mut jobs = Executor::new();
        jobs.spawn(&mut c, 0x101, None, |mut cx| async move {
            sce_sif_rpc_loop_job(&mut cx, QUEUE).await;
        });
        assert_eq!(c.bus.read32(NEXT_N), 2);
        for _ in 0..3 {
            jobs.poll(&mut c);
        }
        assert_eq!(c.bus.read32(NEXT_N), 2);
        c.bus.write32(QUEUE + Q_HEAD, 0x00a7_8000);
        c.bus.write32(NEXT_K, 3);
        jobs.poll(&mut c);
        assert_eq!(c.bus.read32(NEXT_N), 4);
        assert_eq!(jobs.pending(), 1);
    }

    // =========================================================================================
    // Cluster n3 (`list-n3-w1-sif.txt`).

    /// `memcmp` answers from a script (`CMP_SCRIPT`, indexed by the call number at `CMP_N`).
    const CMP_N: u32 = 0x00a3_0010;
    const CMP_SCRIPT: u32 = 0x00a3_0100;
    /// A forced negative answer (a forced 0 would read as "not forced": `force` stores v + 1).
    const NEG: u32 = 0xffff_fff0;

    fake!(fake_0042b068, 0x0042b068, f_0042b068__generated);
    fake!(fake_0042b168, 0x0042b168, f_0042b168__generated);
    fake!(fake_00426d18, 0x00426d18, f_00426d18__generated);
    fake!(fake_00426b48, 0x00426b48, f_00426b48__generated);
    fake!(fake_0041605c, 0x0041605c, f_0041605c__generated);
    fake!(fake_00416210, 0x00416210, f_00416210__generated);
    fake!(fake_00416ce0, 0x00416ce0, f_00416ce0__generated);
    fake!(fake_0042c0c0, 0x0042c0c0, f_0042c0c0__generated);
    fake!(fake_00424190, 0x00424190, f_00424190__generated);
    fake!(fake_0042ac90, 0x0042ac90, f_0042ac90__generated);

    fn fake_00415fc8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CMP_N);
        c.bus.write32(CMP_N, n + 1);
        let v = c.bus.read32(CMP_SCRIPT + 4 * n);
        c.g[V0][0] = sx(v);
        abi::ret(c);
    }

    /// The n3 callees' fakes, hooked into their override slots (gated like the others).
    fn install_fakes_n3() {
        install_fakes();
        let slots: [(u32, fn(&mut Cpu)); 11] = [
            (0x0042_b068, fake_0042b068),
            (0x0042_b168, fake_0042b168),
            (0x0042_6d18, fake_00426d18),
            (0x0042_6b48, fake_00426b48),
            (0x0041_605c, fake_0041605c),
            (0x0041_6210, fake_00416210),
            (0x0041_6ce0, fake_00416ce0),
            (0x0042_c0c0, fake_0042c0c0),
            (0x0042_4190, fake_00424190),
            (0x0042_ac90, fake_0042ac90),
            (0x0041_5fc8, fake_00415fc8),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// `st` and a random fill of `words` words at `at` (so results read from RAM differ).
    fn fill_words(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + i * 4, r.next_u32());
        }
    }

    /// Mark the loader / heap callees' answers for `kind`: 0 the loader init fails, 1 the
    /// interface needs a rebind, 2 the RPC fails, anything else all succeed.
    fn loader_kind(c: &mut Cpu, kind: u32) {
        match kind {
            0 => force(c, LOAD_FILE_INIT, NEG),
            1 => {}
            2 => {
                force(c, NEEDS_REBIND, 0);
                force(c, CALL_RPC, NEG)
            }
            _ => force(c, NEEDS_REBIND, 0),
        }
    }

    // --- The SIF DMA syscall stubs. ------------------------------------------------------

    macro_rules! stub_test {
        ($name:ident, $gen:ident, $adapter:ident, $pc:literal) => {
            /// The same syscall (target, arguments) and the same return.
            #[test]
            fn $name() {
                boundary_mapped(
                    $adapter,
                    8,
                    &|c, seed| {
                        st(c, seed, $pc, $pc);
                        c.g[RA][0] = 0x0040_1000 + seed as u64 * 8;
                    },
                    kernel_map,
                    &[],
                );
            }
        };
    }

    stub_test!(
        sce_sif_dma_stat_matches,
        f_00424140__generated,
        sce_sif_dma_stat_a,
        0x424140
    );
    stub_test!(
        sce_sif_set_dma_matches,
        f_00424160__generated,
        sce_sif_set_dma_a,
        0x424160
    );
    stub_test!(
        isce_sif_set_dchain_matches,
        f_00424190__generated,
        isce_sif_set_dchain_a,
        0x424190
    );

    // --- sceSifCmdIntrHandler. -----------------------------------------------------------

    const PKT: u32 = 0x00a8_0000;
    const TAB_S: u32 = 0x00a8_1000;
    const TAB_U: u32 = 0x00a8_2000;

    /// Kinds (seed % 7): no packet (size 0: nothing else happens); a system command with a
    /// handler; a system command whose entry is empty; a system id past the count; a user
    /// command with a handler; an empty user entry; a user id past the count. The packet size
    /// varies (1..0x68 bytes: one to seven quadwords; a larger packet would overwrite the old
    /// body's own frame).
    #[test]
    fn sce_sif_cmd_intr_handler_matches() {
        install_fakes_n3();
        boundary_mapped(
            sce_sif_cmd_intr_handler_a,
            42,
            &|c, seed| {
                let mut r = st(c, seed, 0x426230, 0x426230);
                let kind = seed % 7;
                let size = if kind == 0 { 0 } else { 1 + (seed * 37) % 0x68 };
                fill_words(c, &mut r, PKT, 0x40);
                c.bus.write8(PKT, size as u8);
                let idx = 1 + (seed / 7) % 2;
                let cid = match kind {
                    1 => 0x8000_0000 | idx,
                    2 => 0x8000_0002,
                    3 => 0x8000_0007,
                    4 => idx,
                    5 => 2,
                    _ => 9,
                };
                c.bus.write32(PKT + 8, cid);
                for t in [TAB_S, TAB_U] {
                    for i in 0..8u32 {
                        let func = if i == 2 || i >= 3 {
                            0
                        } else {
                            0x0041_2340 + i * 8 + t / 0x1000
                        };
                        c.bus.write32(t + i * 8, func);
                        c.bus.write32(t + i * 8 + 4, r.next_u32());
                    }
                }
                c.bus.write32(CMD_DATA + CMD_RECV, PKT);
                c.bus.write32(CMD_DATA + CMD_SYS_TABLE, TAB_S);
                c.bus.write32(CMD_DATA + CMD_SYS_COUNT, 3);
                c.bus.write32(CMD_DATA + CMD_USR_TABLE, TAB_U);
                c.bus.write32(CMD_DATA + CMD_USR_COUNT, 3);
            },
            kernel_map,
            &[],
        );
    }

    // --- The loader state calls. ---------------------------------------------------------

    /// The state word, the stamp: random, so the writes show.
    #[test]
    fn sce_sif_load_file_reset_matches() {
        install_fakes_n3();
        boundary_mapped(
            sce_sif_load_file_reset_a,
            6,
            &|c, seed| {
                let mut r = st(c, seed, 0x42b1f8, 0x42b1f8);
                c.bus.write32(LF_STATE, r.next_u32());
                c.bus.write32(LF_STAMP, r.next_u32());
            },
            kernel_map,
            &[],
        );
    }

    /// The three `memcmp` answers (script bits of the seed: zero or nonzero, positive and
    /// negative): the first equal (0), the second equal (0), neither equal and the known
    /// stamps equal (the third compare zero: 0) or different (1).
    #[test]
    fn libkernl_loadfile_needs_rebind_matches() {
        install_fakes_n3();
        boundary_mapped(
            libkernl_loadfile_needs_rebind_a,
            16,
            &|c, seed| {
                let mut r = st(c, seed, 0x42b168, 0x42b168);
                c.bus.write32(CMP_N, 0);
                for i in 0..3 {
                    let v = if seed >> i & 1 == 0 {
                        0
                    } else if seed >> 3 & 1 == 0 {
                        1
                    } else {
                        NEG
                    };
                    c.bus.write32(CMP_SCRIPT + i * 4, v);
                }
                c.bus.write32(STAMP_PTR, r.next_u32());
            },
            kernel_map,
            &[],
        );
    }

    /// Kinds (seed % 5): already bound (0); the bind fails (-1); bound and the init call
    /// succeeds (stamp copied); the init call fails; succeeds again. The server word is set,
    /// so the old body's retry (which spins for 0x100000 rounds) never starts.
    #[test]
    fn sce_sif_load_file_init_matches() {
        install_fakes_n3();
        boundary_mapped(
            sce_sif_load_file_init_a,
            15,
            &|c, seed| {
                let mut r = st(c, seed, 0x42b068, 0x42b068);
                let kind = seed % 5;
                c.bus
                    .write32(LF_STATE, if kind == 0 { seed } else { NO_SEMA });
                c.bus.write32(LF_CLIENT + CL_SERVER, 0x1234 + seed);
                fill_words(c, &mut r, LF_DATA, 8);
                c.bus.write32(LF_STAMP, r.next_u32());
                match kind {
                    1 => force(c, BIND_RPC, NEG),
                    3 => force(c, CALL_RPC, NEG),
                    _ => {}
                }
            },
            kernel_map,
            &[],
        );
    }

    /// The typed bind loop alone (the old body spun 0x100000 rounds per retry): a server that
    /// never appears halts once after [`BIND_ROUNDS`] binds, each followed by the busy-wait's
    /// time, and the call does not return.
    #[test]
    fn load_file_init_halts_when_the_server_does_not_appear() {
        install_fakes_n3();
        let mut c = crate::difftest::fresh();
        st(&mut c, 1, 5, 0x42b068);
        c.bus.write32(LF_STATE, NO_SEMA);
        c.bus.write32(LF_CLIENT + CL_SERVER, 0);
        count_calls(&mut c, BIND_RPC);
        c.next_event = u64::MAX;
        c.g[RA][0] = 0x1234;
        let start = c.now().cycles();
        FATAL.with(|f| f.set(0));
        sce_sif_load_file_init_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_ne!(c.pc, 0x1234);
        assert_eq!(zero_answers_used(&mut c, BIND_RPC), BIND_ROUNDS);
        assert_eq!(
            c.now().cycles() - start,
            SCANLINE
                .times(BIND_SPIN_LINES as u64 * BIND_ROUNDS as u64)
                .cycles()
        );
    }

    /// The bounds: a busy-wait is 7340039 cycles, 393 scanlines (of 18707) rounded up; about a
    /// second of them is 41.
    #[test]
    fn load_file_init_bind_bounds() {
        assert_eq!(BIND_SPIN.cycles(), 7_340_039);
        assert_eq!((BIND_SPIN_LINES, BIND_ROUNDS), (393, 41));
    }

    /// The server appears during the first busy-wait (an event delivered in it sets the server
    /// word, as the IOP's bind answer would): the second bind sees it, the init call runs and
    /// the stamp is kept; the call answers 0. Typed only (the old body's spin is not timed).
    #[test]
    fn load_file_init_binds_once_the_server_appears() {
        install_fakes_n3();
        let mut c = crate::difftest::fresh();
        st(&mut c, 1, 5, 0x42b068);
        c.bus.write32(LF_STATE, NO_SEMA);
        c.bus.write32(LF_CLIENT + CL_SERVER, 0);
        c.bus.write32(LF_DATA, 0x3031_3732);
        count_calls(&mut c, BIND_RPC);
        count_calls(&mut c, CALL_RPC);
        c.hooks.event = |c| {
            c.bus.write32(LF_CLIENT + CL_SERVER, 0x00a6_0000);
            c.next_event = u64::MAX;
            false
        };
        c.next_event = c.now().cycles() + SCANLINE.times(10).cycles();
        c.g[RA][0] = 0x1234;
        FATAL.with(|f| f.set(0));
        sce_sif_load_file_init_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 0);
        assert_eq!((c.pc, c.g[V0][0]), (0x1234, 0));
        assert_eq!(zero_answers_used(&mut c, BIND_RPC), 2);
        assert_eq!(zero_answers_used(&mut c, CALL_RPC), 1);
        assert_eq!(c.bus.read32(LF_STATE), 0);
        assert_eq!(c.bus.read32(LF_STAMP), c.bus.read32(LF_DATA));
    }

    // --- The module calls. ---------------------------------------------------------------

    const ARGS: u32 = 0x00a9_0000;
    const RESULT: u32 = 0x00a9_1000;
    const NAME: u32 = 0x00a9_2000;

    fn module_setup(c: &mut Cpu, seed: u32, salt: u64, pc: u32) -> Rng {
        let mut r = st(c, seed, salt, pc);
        fill_words(c, &mut r, LF_DATA, 0x80);
        fill_words(c, &mut r, ARGS, 0x80);
        c.bus.write32(RESULT, r.next_u32());
        r
    }

    /// Kinds (seed % 7): the loader init fails; the interface needs a rebind; the RPC fails;
    /// no arguments; a short argument block (`memcpy`); 253 or more bytes (the inline copy of
    /// 252, from an aligned and from a misaligned source: `(seed / 7) & 1`); a negative length
    /// (signed: the short path). The result pointer receives the module's second word.
    macro_rules! module_test {
        ($name:ident, $gen:ident, $adapter:ident, $pc:literal) => {
            #[test]
            fn $name() {
                install_fakes_n3();
                boundary_mapped(
                    $adapter,
                    28,
                    &|c, seed| {
                        module_setup(c, seed, $pc, $pc);
                        let kind = seed % 7;
                        loader_kind(c, kind.min(3));
                        let (len, args) = match kind {
                            3 => (9, 0),
                            5 => (253 + seed, ARGS + (seed / 7 & 1) * 4),
                            6 => (-8i32 as u32, ARGS),
                            _ => (1 + seed, ARGS),
                        };
                        set_args(c, &[0x300 + seed, len, args, RESULT]);
                    },
                    kernel_map,
                    &[],
                );
            }
        };
    }

    module_test!(
        sce_sif_load_module_buffer_matches,
        f_0042b230__generated,
        sce_sif_load_module_buffer_a,
        0x42b230
    );
    module_test!(
        sce_sif_stop_module_matches,
        f_0042b438__generated,
        sce_sif_stop_module_a,
        0x42b438
    );

    /// Kinds (seed % 4): the loader init fails; a rebind is needed; the RPC fails; success.
    macro_rules! word_test {
        ($name:ident, $gen:ident, $adapter:ident, $pc:literal) => {
            #[test]
            fn $name() {
                install_fakes_n3();
                boundary_mapped(
                    $adapter,
                    12,
                    &|c, seed| {
                        let mut r = module_setup(c, seed, $pc, $pc);
                        loader_kind(c, seed % 4);
                        for i in 0..0x20 {
                            c.bus.write8(NAME + i, b'a' + (i as u8 + seed as u8) % 26);
                        }
                        c.bus.write8(NAME + 0x20, 0);
                        c.bus.write32(RESULT, r.next_u32());
                        set_args(c, &[NAME + seed % 3]);
                    },
                    kernel_map,
                    &[],
                );
            }
        };
    }

    word_test!(
        sce_sif_unload_module_matches,
        f_0042b640__generated,
        sce_sif_unload_module_a,
        0x42b640
    );
    word_test!(
        sce_sif_search_module_by_name_matches,
        f_0042b6d0__generated,
        sce_sif_search_module_by_name_a,
        0x42b6d0
    );
    word_test!(
        sce_sif_search_module_by_address_matches,
        f_0042b770__generated,
        sce_sif_search_module_by_address_a,
        0x42b770
    );

    // --- The IOP heap. -------------------------------------------------------------------

    fn heap_setup(c: &mut Cpu, seed: u32, salt: u64, pc: u32) -> Rng {
        let mut r = st(c, seed, salt, pc);
        // Unbound heap (-1) for one seed in five; a failing call for one in three.
        c.bus
            .write32(HEAP_STATE, if seed % 5 == 0 { NO_SEMA } else { seed });
        if seed % 3 == 1 {
            force(c, CALL_RPC, NEG);
        }
        fill_words(c, &mut r, HP_CLIENT, 0x60);
        r
    }

    macro_rules! query_test {
        ($name:ident, $gen:ident, $adapter:ident, $pc:literal) => {
            /// Unbound heap (0), failing call (-1), the answer word; the input word reaches
            /// `HP_ARGS` where the function takes one.
            #[test]
            fn $name() {
                install_fakes_n3();
                boundary_mapped(
                    $adapter,
                    15,
                    &|c, seed| {
                        heap_setup(c, seed, $pc, $pc);
                        set_args(c, &[0x0040_0000 + seed * 0x100]);
                    },
                    kernel_map,
                    &[],
                );
            }
        };
    }

    query_test!(
        sce_sif_query_block_size_matches,
        f_0042afe8__generated,
        sce_sif_query_block_size_a,
        0x42afe8
    );
    query_test!(
        sce_sif_query_block_top_address_matches,
        f_0042af68__generated,
        sce_sif_query_block_top_address_a,
        0x42af68
    );
    query_test!(
        sce_sif_query_total_free_mem_size_matches,
        f_0042aef8__generated,
        sce_sif_query_total_free_mem_size_a,
        0x42aef8
    );
    query_test!(
        sce_sif_query_max_free_mem_size_matches,
        f_0042ae88__generated,
        sce_sif_query_max_free_mem_size_a,
        0x42ae88
    );
    query_test!(
        sce_sif_query_mem_size_matches,
        f_0042ae18__generated,
        sce_sif_query_mem_size_a,
        0x42ae18
    );
    query_test!(
        sce_sif_free_iop_heap_matches,
        f_0042ac90__generated,
        sce_sif_free_iop_heap_a,
        0x42ac90
    );

    /// Unbound (0), failing call (0), the answer address; the three argument words reach
    /// `HP_ARGS`.
    #[test]
    fn sce_sif_alloc_sys_memory_matches() {
        install_fakes_n3();
        boundary_mapped(
            sce_sif_alloc_sys_memory_a,
            15,
            &|c, seed| {
                heap_setup(c, seed, 0x42ac10, 0x42ac10);
                set_args(c, &[0x1000 + seed, seed % 4, 0x0050_0000 + seed]);
            },
            kernel_map,
            &[],
        );
    }

    /// The same call as `sceSifFreeIopHeap` (a guest call to it, faked: the same log). The
    /// other argument registers are zero: the typed call passes none.
    #[test]
    fn sce_sif_free_sys_memory_matches() {
        install_fakes_n3();
        boundary_mapped(
            sce_sif_free_sys_memory_a,
            6,
            &|c, seed| {
                st(c, seed, 0x42ad08, 0x42ad08);
                set_args(c, &[0x0040_0000 + seed * 0x40, 0, 0, 0]);
            },
            kernel_map,
            &[],
        );
    }

    /// Name lengths (seed % 8): 0, 1, 5, 250, 251, 252 (cut), 253, 400 (no terminator within
    /// 252 bytes: cut at 251 and the size 0x100); the heap unbound (seed % 5 == 0) and a failing
    /// call (seed % 3 == 1) as for the queries.
    #[test]
    fn sce_sif_load_iop_heap_matches() {
        install_fakes_n3();
        boundary_mapped(
            sce_sif_load_iop_heap_a,
            24,
            &|c, seed| {
                heap_setup(c, seed, 0x42ad28, 0x42ad28);
                const LENS: [u32; 8] = [0, 1, 5, 250, 251, 252, 253, 400];
                let n = LENS[(seed % 8) as usize];
                for i in 0..n {
                    c.bus.write8(NAME + i, b'a' + (i % 26) as u8);
                }
                c.bus.write8(NAME + n, 0);
                set_args(c, &[NAME, 0x0060_0000 + seed]);
            },
            kernel_map,
            &[],
        );
    }

    // =========================================================================================
    // Cluster n3 (`list-n3-w2-sif.txt`).

    fake!(fake_0042b230, 0x0042b230, f_0042b230__generated);
    fake!(fake_0042b840, 0x0042b840, f_0042b840__generated);
    fake!(fake_0042baa8, 0x0042baa8, f_0042baa8__generated);
    fake!(fake_0042bdc8, 0x0042bdc8, f_0042bdc8__generated);
    fake!(fake_00424070, 0x00424070, f_00424070__generated);
    fake!(fake_00424160, 0x00424160, f_00424160__generated);
    fake!(fake_004241a0, 0x004241a0, f_004241a0__generated);
    fake!(fake_004241b0, 0x004241b0, f_004241b0__generated);
    fake!(fake_00424220, 0x00424220, f_00424220__generated);
    fake!(fake_00426408, 0x00426408, f_00426408__generated);
    fake!(fake_004265a8, 0x004265a8, f_004265a8__generated);
    fake!(fake_00426020, 0x00426020, f_00426020__generated);
    fake!(fake_00425cf0, 0x00425cf0, f_00425cf0__generated);
    fake!(fake_0042c078, 0x0042c078, f_0042c078__generated);
    fake!(fake_0040b400, 0x0040b400, f_0040b400__generated);

    /// The w2 callees' fakes (the loader workers, the SIF register and RPC calls, DIntr, the
    /// bind), on top of the w1 set.
    fn install_fakes_w2() {
        install_fakes_n3();
        let slots: [(u32, fn(&mut Cpu)); 15] = [
            (0x0042_b230, fake_0042b230),
            (0x0042_b840, fake_0042b840),
            (0x0042_baa8, fake_0042baa8),
            (0x0042_bdc8, fake_0042bdc8),
            (0x0042_4070, fake_00424070),
            (0x0042_4160, fake_00424160),
            (0x0042_41a0, fake_004241a0),
            (0x0042_41b0, fake_004241b0),
            (0x0042_4220, fake_00424220),
            (0x0042_6408, fake_00426408),
            (0x0042_65a8, fake_004265a8),
            (0x0042_6020, fake_00426020),
            (0x0042_5cf0, fake_00425cf0),
            (0x0042_c078, fake_0042c078),
            (0x0040_b400, fake_0040b400),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    // --- The remaining SIF DMA stubs. -----------------------------------------------------

    stub_test!(
        sce_sif_stop_dma_matches,
        f_00424070__generated,
        sce_sif_stop_dma_a,
        0x424070
    );
    stub_test!(
        isce_sif_dma_stat_matches,
        f_00424150__generated,
        isce_sif_dma_stat_a,
        0x424150
    );
    stub_test!(
        isce_sif_set_dma_matches,
        f_00424170__generated,
        isce_sif_set_dma_a,
        0x424170
    );

    // --- The multi-client RPC manager. ----------------------------------------------------

    /// The "up" word is cleared; its old value is random.
    #[test]
    fn sce_sif_mexit_rpc_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_mexit_rpc_a,
            6,
            &|c, seed| {
                st(c, seed, 0x40b1f8, 0x40b1f8);
                c.bus.write32(MRPC_UP, 0x1000 + seed);
            },
            kernel_map,
            &[],
        );
    }

    /// Already up (seed % 3 == 0: nothing happens) and the first start (pool, handler
    /// registration, the announcement; SREG 1 answers at once). The pool and the hello packet
    /// start with random words.
    #[test]
    fn sce_sif_minit_rpc_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_minit_rpc_a,
            9,
            &|c, seed| {
                let mut r = st(c, seed, 0x40b130, 0x40b130);
                c.bus.write32(MRPC_UP, if seed % 3 == 0 { seed } else { 0 });
                fill_words(c, &mut r, MRPC_POOL, 8);
                fill_words(c, &mut r, MRPC_HELLO, 8);
                c.g[A0][0] = seed as u64;
            },
            kernel_map,
            &[],
        );
    }

    /// The typed start alone: SREG 1 never comes up, the bounded wait halts once.
    #[test]
    fn minit_rpc_halts_when_sreg_stays_down() {
        install_fakes_w2();
        let mut c = crate::difftest::fresh();
        st(&mut c, 2, 9, 0x40b130);
        c.bus.write32(MRPC_UP, 0);
        force(&mut c, GET_SREG, 0);
        c.g[RA][0] = 0x1234;
        // Time passes in the wait: the events only move on.
        c.hooks.event = |c| {
            c.next_event = c.cycles + 1_000_000;
            false
        };
        FATAL.with(|f| f.set(0));
        sce_sif_minit_rpc_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_eq!(c.pc, 0x1234);
        assert_eq!(c.bus.read32(MRPC_UP), 1);
    }

    /// The default parameters 0x800, 0x2000, 0x20 reach `sceSifMBindRpc` (a3 compared).
    #[test]
    fn sce_sif_mbind_rpc_default_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_mbind_rpc_default_a,
            6,
            &|c, seed| {
                st(c, seed, 0x40b3d8, 0x40b3d8);
                set_args(c, &[CLIENT + seed * 0x40, 0x10 + seed, seed % 2]);
            },
            kernel_map,
            &[],
        );
    }

    const SLOTS_T: u32 = 0x00aa_0000;

    /// Pools of 0..4 slots and one with a negative count; the first `seed % 5` slots taken (bit
    /// 0 set), the others free with random words; the counter 0 (becomes 2) for one seed in
    /// three and random otherwise. Found at every index, and all taken or none (0).
    #[test]
    fn libmrpc_get_packet_matches() {
        install_fakes_w2();
        boundary_mapped(
            libmrpc_get_packet_a,
            60,
            &|c, seed| {
                let mut r = st(c, seed, 0x40b208, 0x40b208);
                fill_words(c, &mut r, SLOTS_T, 0x60);
                let counts = [0u32, 1, 2, 3, 4, -3i32 as u32];
                let taken = seed % 5;
                for i in 0..6u32 {
                    let w = c.bus.read32(SLOTS_T + i * 0x40 + 0x10);
                    let w = if i < taken { w | 1 } else { w & !1 };
                    c.bus.write32(SLOTS_T + i * 0x40 + 0x10, w);
                }
                let n = if (seed / 7) % 3 == 0 {
                    0
                } else {
                    r.next_u32() >> 4
                };
                c.bus.write32(MRPC_POOL, n);
                c.bus.write32(MRPC_POOL + 4, SLOTS_T);
                c.bus.write32(MRPC_POOL + 8, counts[(seed % 6) as usize]);
                c.g[A0][0] = MRPC_POOL as u64;
            },
            kernel_map,
            &[],
        );
    }

    /// The word at +0x10 random (taken bit set and clear), the serial cleared.
    #[test]
    fn libmrpc_free_packet_matches() {
        install_fakes_w2();
        boundary_mapped(
            libmrpc_free_packet_a,
            8,
            &|c, seed| {
                let mut r = st(c, seed, 0x40b2b0, 0x40b2b0);
                fill_words(c, &mut r, SLOTS_T, 0x10);
                c.g[A0][0] = SLOTS_T as u64;
            },
            kernel_map,
            &[],
        );
    }

    // --- The loader wrappers. -------------------------------------------------------------

    /// The worker call with a scratch result word (a3: both below the fixture's sp).
    #[test]
    fn sce_sif_load_module_buffer_2_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_load_module_buffer_2_a,
            6,
            &|c, seed| {
                st(c, seed, 0x42b800, 0x42b800);
                set_args(c, &[0x0030_0000 + seed, 4 + seed, ARGS, 0x77]);
            },
            kernel_map,
            &[],
        );
    }

    /// The worker call with the caller's four arguments.
    #[test]
    fn sce_sif_load_start_module_buffer_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_load_start_module_buffer_a,
            6,
            &|c, seed| {
                st(c, seed, 0x42b820, 0x42b820);
                set_args(c, &[0x0030_0000 + seed, 4 + seed, ARGS, RESULT + seed * 4]);
            },
            kernel_map,
            &[],
        );
    }

    /// The module worker with function 0 (t0, not logged) and a scratch result word.
    #[test]
    fn sce_sif_load_module_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_load_module_a,
            6,
            &|c, seed| {
                st(c, seed, 0x42ba68, 0x42ba68);
                set_args(c, &[NAME, 4 + seed, ARGS, 0x77]);
            },
            kernel_map,
            &[],
        );
    }

    /// The module worker with function 0 and the caller's result pointer.
    #[test]
    fn sce_sif_load_start_module_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_load_start_module_a,
            6,
            &|c, seed| {
                st(c, seed, 0x42ba88, 0x42ba88);
                set_args(c, &[NAME, 4 + seed, ARGS, RESULT + seed * 4]);
            },
            kernel_map,
            &[],
        );
    }

    /// The ELF worker with function 1 as a3.
    #[test]
    fn sce_sif_load_elf_part_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_load_elf_part_a,
            6,
            &|c, seed| {
                st(c, seed, 0x42bbb0, 0x42bbb0);
                set_args(c, &[NAME, NAME + 0x40, RESULT + seed * 8, 0x99]);
            },
            kernel_map,
            &[],
        );
    }

    // --- The workers. ---------------------------------------------------------------------

    /// Kinds (seed % 7): the loader init fails; a rebind is needed; the RPC fails; no arguments
    /// (the byte and length words cleared); a short block (`memcpy`); 253 or more bytes (the
    /// inline copy of 252 from an aligned and a misaligned source: `(seed / 7) & 1`); a negative
    /// length (signed: the `memcpy` path). The function number varies; the result pointer gets
    /// the module's second word. (`strncpy` and `memcpy` are faked: their RAM effect is not
    /// compared.)
    #[test]
    fn sce_sif_load_module_worker_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_load_module_worker_a,
            28,
            &|c, seed| {
                module_setup(c, seed, 0x42b840, 0x42b840);
                let kind = seed % 7;
                loader_kind(c, kind.min(3));
                let (len, args) = match kind {
                    3 => (9, 0),
                    5 => (253 + seed, ARGS + (seed / 7 & 1) * 4),
                    6 => (-8i32 as u32, ARGS),
                    _ => (1 + seed, ARGS),
                };
                for i in 0..0x20 {
                    c.bus.write8(NAME + i, b'a' + (i as u8 + seed as u8) % 26);
                }
                c.bus.write8(NAME + 0x20, 0);
                set_args(c, &[NAME, len, args, RESULT, seed % 4]);
            },
            kernel_map,
            &[],
        );
    }

    /// Kinds (seed % 6): the loader init fails; a rebind is needed; the RPC fails; the answer's
    /// first word is 0 (the error); success twice (entry point and gp copied to the result).
    #[test]
    fn sce_sif_load_elf_part_worker_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_load_elf_part_worker_a,
            12,
            &|c, seed| {
                module_setup(c, seed, 0x42baa8, 0x42baa8);
                let kind = seed % 6;
                loader_kind(c, kind.min(3));
                let first = c.bus.read32(LF_DATA);
                c.bus
                    .write32(LF_DATA, if kind == 3 { 0 } else { first | 1 });
                set_args(c, &[NAME, NAME + 0x40, RESULT, 1 + seed % 3]);
            },
            kernel_map,
            &[],
        );
    }

    // --- IOP values. ----------------------------------------------------------------------

    /// Kinds (seed % 6): the loader init fails; a byte, a half, a word; a bad width (the
    /// address and width words are stored first); the RPC fails after a word.
    #[test]
    fn sce_sif_iop_set_val_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_iop_set_val_a,
            18,
            &|c, seed| {
                module_setup(c, seed, 0x42bce8, 0x42bce8);
                let (kind, init_fails, rpc_fails) = match seed % 6 {
                    0 => (2, true, false),
                    1 => (0, false, false),
                    2 => (1, false, false),
                    3 => (2, false, false),
                    4 => (3 + seed, false, false),
                    _ => (2, false, true),
                };
                if init_fails {
                    force(c, LOAD_FILE_INIT, NEG);
                }
                if rpc_fails {
                    force(c, CALL_RPC, NEG);
                }
                set_args(c, &[0x0012_0000 + seed * 4, ARGS + 8 * (seed % 3), kind]);
            },
            kernel_map,
            &[],
        );
    }

    /// Kinds (seed % 6): the loader init fails; a byte, a half, a word read back; a bad width
    /// (answered before the call); the RPC fails after a word.
    #[test]
    fn sce_sif_iop_get_val_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_iop_get_val_a,
            18,
            &|c, seed| {
                module_setup(c, seed, 0x42bbf8, 0x42bbf8);
                let (kind, init_fails, rpc_fails) = match seed % 6 {
                    0 => (2, true, false),
                    1 => (0, false, false),
                    2 => (1, false, false),
                    3 => (2, false, false),
                    4 => (3 + seed, false, false),
                    _ => (2, false, true),
                };
                if init_fails {
                    force(c, LOAD_FILE_INIT, NEG);
                }
                if rpc_fails {
                    force(c, CALL_RPC, NEG);
                }
                set_args(c, &[0x0012_0000 + seed * 4, RESULT + 8 * (seed % 3), kind]);
            },
            kernel_map,
            &[],
        );
    }

    // --- The IOP reset and its status. ----------------------------------------------------

    /// SIF register 4 forced to values with bit 16 clear or set.
    #[test]
    fn sce_sif_is_alive_iop_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_is_alive_iop_a,
            5,
            &|c, seed| {
                st(c, seed, 0x42bf08, 0x42bf08);
                force(
                    c,
                    GET_REG,
                    [0, 0x1_0000, 0x4_0000, 0x5_0000, 0xfffe_ffff][seed as usize],
                );
            },
            kernel_map,
            &[],
        );
    }

    /// Bit 18 of SIF register 4 clear (0) and set (the TTY reset, 1).
    #[test]
    fn sce_sif_sync_iop_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_sync_iop_a,
            5,
            &|c, seed| {
                st(c, seed, 0x42bf30, 0x42bf30);
                force(
                    c,
                    GET_REG,
                    [0, 0x1_0000, 0x4_0000, 0x5_0000, 0xfffb_ffff][seed as usize],
                );
            },
            kernel_map,
            &[],
        );
    }

    /// Path lengths 0, 1, 7 and 40; the transfer refused (`sceSifSetDma` answers 0) or queued
    /// (the status bits are set, 1). The packet starts with random words (the header word is
    /// rebuilt, the path words past the end are not touched).
    #[test]
    fn sce_sif_reset_iop_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_reset_iop_a,
            16,
            &|c, seed| {
                let mut r = st(c, seed, 0x42bdc8, 0x42bdc8);
                fill_words(c, &mut r, RESET_PKT, 0x20);
                let n = [0u32, 1, 7, 40][(seed % 4) as usize];
                for i in 0..n {
                    c.bus.write8(NAME + i, b'a' + (i % 26) as u8);
                }
                c.bus.write8(NAME + n, 0);
                if (seed / 4) % 2 == 0 {
                    force(c, SET_DMA, 0);
                }
                set_args(c, &[NAME, seed * 3]);
            },
            kernel_map,
            &[],
        );
    }

    /// Image paths of 0, 1, 20, 69 (fits: prefix, `sceSifInitRpc`, `sceSifExitRpc`,
    /// `sceSifResetIop`) and 70, 71, 100 bytes (too long: the message and 0).
    #[test]
    fn sce_sif_reboot_iop_matches() {
        install_fakes_w2();
        boundary_mapped(
            sce_sif_reboot_iop_a,
            14,
            &|c, seed| {
                st(c, seed, 0x42bf68, 0x42bf68);
                for (i, b) in b"rom0:ioprp\0".iter().enumerate() {
                    c.bus.write8(REBOOT_PREFIX + i as u32, *b);
                }
                let n = [0u32, 1, 20, 69, 70, 71, 100][(seed % 7) as usize];
                for i in 0..n {
                    c.bus.write8(NAME + i, b'A' + (i % 26) as u8);
                }
                c.bus.write8(NAME + n, 0);
                set_args(c, &[NAME]);
            },
            kernel_map,
            &[],
        );
    }

    // =========================================================================================
    // Cluster n3 (`list-n3-w3-sif.txt`): the command and RPC-server layer.

    use crate::difftest::fakes::{FAKE, Map};

    /// Fixture area of this list's tests, answer-script words and the `v0` capture word.
    const W3: u32 = 0x00b0_0000;
    const V0_SLOT: u32 = 0x00a5_8000;
    /// `fake_leaf` answers 0 for the first `n` calls of a callee (`fail_n`).
    const FAILS: u32 = 0x00a5_0000;
    /// A server function the fakes answer nonzero, and one the map answers 0.
    const FAKE_FN: u32 = FAKE + 0x10;
    const FAKE_ZERO: u32 = FAKE + 0x20;

    /// The callee `addr` answers 0 for its next `n` calls (`u32::MAX`: always).
    fn fail_n(c: &mut Cpu, addr: u32, n: u32) {
        c.bus.write32(FAILS + ((addr >> 2) & 0xfff) * 4, n);
    }

    fake!(fake_00426078, 0x00426078, f_00426078__generated);
    fake!(fake_004261f0, 0x004261f0, f_004261f0__generated);
    fake!(fake_00424170, 0x00424170, f_00424170__generated);
    fake!(fake_00425d38, 0x00425d38, f_00425d38__generated);
    fake!(fake_00425fb8, 0x00425fb8, f_00425fb8__generated);
    fake!(fake_00426698, 0x00426698, f_00426698__generated);
    fake!(fake_004266c8, 0x004266c8, f_004266c8__generated);
    fake!(fake_00426a48, 0x00426a48, f_00426a48__generated);

    /// The w3 callees' fakes (the send body, the interrupt-context DMA start, the command layer
    /// init/exit, the packet and server-data lookups), on top of the w2 set.
    fn install_fakes_w3() {
        install_fakes_w2();
        let slots: [(u32, fn(&mut Cpu)); 8] = [
            (0x0042_6078, fake_00426078),
            (0x0042_61f0, fake_004261f0),
            (0x0042_4170, fake_00424170),
            (0x0042_5d38, fake_00425d38),
            (0x0042_5fb8, fake_00425fb8),
            (0x0042_6698, fake_00426698),
            (0x0042_66c8, fake_004266c8),
            (0x0042_6a48, fake_00426a48),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// An old body and a typed adapter that also store `v0` (in `V0_SLOT`), so the result is
    /// compared as RAM.
    macro_rules! v0w {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(V0_SLOT, v);
            }
        };
    }

    /// `n` singly linked nodes of 0x40 bytes from `base` (next pointer `next` bytes in, the
    /// last one 0), every other word random.
    fn chain(c: &mut Cpu, r: &mut Rng, base: u32, n: u32, next: u32) {
        for i in 0..n {
            let at = base + 0x40 * i;
            fill_words(c, r, at, 16);
            let to = if i + 1 < n { at + 0x40 } else { 0 };
            c.bus.write32(at + next, to);
        }
    }

    // --- The syscall stubs (kept as syscalls). ------------------------------------------------

    stub_test!(
        sce_sif_set_dchain_matches,
        f_00424180__generated,
        sce_sif_set_dchain_a,
        0x424180
    );
    stub_test!(
        sce_sif_set_reg_matches,
        f_004241a0__generated,
        sce_sif_set_reg_a,
        0x4241a0
    );
    stub_test!(
        sce_sif_get_reg_matches,
        f_004241b0__generated,
        sce_sif_get_reg_a,
        0x4241b0
    );
    stub_test!(
        deci2_call_matches,
        f_004241d0__generated,
        deci2_call_a,
        0x4241d0
    );

    // --- The command handler table. -------------------------------------------------------

    v0w!(new_change, sce_sif_cmd_change_addr_handler_a);

    /// The address word is copied (random each seed), and is the result.
    #[test]
    fn sce_sif_cmd_change_addr_handler_matches() {
        boundary_mapped(
            new_change,
            8,
            &|c, seed| {
                let mut r = st(c, seed, 0x425ce0, 0x425ce0);
                fill_words(c, &mut r, W3 + 0x100, 8);
                fill_words(c, &mut r, W3 + 0x200, 8);
                set_args(c, &[W3 + 0x100, W3 + 0x200]);
            },
            kernel_map,
            &[],
        );
    }

    /// User ids (0, 1, 3, 5) and system ids (bit 31 set: the high bit shifts out), the slot
    /// cleared out of tables whose words are all nonzero.
    #[test]
    fn sce_sif_remove_cmd_handler_matches() {
        boundary_mapped(
            sce_sif_remove_cmd_handler_a,
            14,
            &|c, seed| {
                let mut r = st(c, seed, 0x426050, 0x426050);
                let (sys, usr) = (W3 + 0x1000, W3 + 0x2000);
                fill_words(c, &mut r, sys, 0x40);
                fill_words(c, &mut r, usr, 0x40);
                c.bus.write32(CMD_DATA + CMD_SYS_TABLE, sys);
                c.bus.write32(CMD_DATA + CMD_USR_TABLE, usr);
                let cid =
                    [0u32, 1, 3, 5, 0x8000_0001, 0x8000_0003, 0x8000_0004][(seed % 7) as usize];
                set_args(c, &[cid]);
            },
            kernel_map,
            &[],
        );
    }

    // --- Sending commands. ----------------------------------------------------------------

    v0w!(new_send_inner, sce_sif_send_cmd_inner_a);

    /// Sizes 0x10, 0x40, 0x70 (sent), 0x71 and 0x0f (refused: 0); lengths 0 and -4 (the empty
    /// arm), 8 and 12 (the data arm); flags 0, 1, 4, 5 (the DMA start from thread/interrupt
    /// context crossed with the write-back).
    #[test]
    fn _sce_sif_send_cmd_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_send_inner,
            80,
            &|c, seed| {
                let mut r = st(c, seed, 0x426078, 0x426078);
                fill_words(c, &mut r, W3 + 0x100, 8);
                fill_words(c, &mut r, W3 + 0x400, 8);
                c.bus.write32(CMD_DATA + 8, r.next_u32());
                let size = [0x10u32, 0x40, 0x70, 0x71, 0x0f][(seed % 5) as usize];
                let len = [0u32, 0xffff_fffc, 8, 12][(seed / 5 % 4) as usize];
                let flags = [0u32, 1, 4, 5][(seed / 20 % 4) as usize];
                set_args(
                    c,
                    &[
                        0x8000_0000 + seed,
                        flags,
                        W3 + 0x100,
                        size,
                        W3 + 0x400,
                        W3 + 0x500 + seed,
                        len,
                    ],
                );
            },
            kernel_map,
            &[],
        );
    }

    v0w!(new_isend, isce_sif_send_cmd_a);

    /// The six arguments move into `_sceSifSendCmd`'s places (flags 1): the callee's `a0-a3`
    /// are compared, its `t` registers set by the typed side the same way.
    #[test]
    fn isce_sif_send_cmd_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_isend,
            8,
            &|c, seed| {
                st(c, seed, 0x4261f0, 0x4261f0);
                set_args(
                    c,
                    &[
                        0x8000_0001 + seed,
                        W3 + 0x100,
                        0x10 + seed,
                        W3 + 0x400,
                        W3 + 0x500,
                        12 + seed,
                    ],
                );
            },
            kernel_map,
            &[],
        );
    }

    // --- Bringing SIF RPC up and down. ----------------------------------------------------

    v0w!(new_init_rpc, sce_sif_init_rpc_a);

    /// Seed % 3: already up (interrupts only); first start with SIF register 2 already set;
    /// first start announcing (SREG 0 answers 0 twice, then up) and setting register 2. The
    /// pool, the announcement packet and the register answers are random/forced.
    #[test]
    fn sce_sif_init_rpc_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_init_rpc,
            9,
            &|c, seed| {
                let mut r = st(c, seed, 0x426408, 0x426408);
                fill_words(c, &mut r, SIF_RPC_STATE, 12);
                fill_words(c, &mut r, RPC_ANNOUNCE, 8);
                match seed % 3 {
                    0 => c.bus.write32(RPC_INIT, 1 + seed),
                    1 => {
                        c.bus.write32(RPC_INIT, 0);
                        force(c, GET_REG, 5 + seed);
                    }
                    _ => {
                        c.bus.write32(RPC_INIT, 0);
                        force(c, GET_REG, 0);
                        fail_n(c, GET_SREG, 2);
                    }
                }
            },
            kernel_map,
            &[],
        );
    }

    /// The typed start alone: SREG 0 never comes up, the bounded wait halts once.
    #[test]
    fn init_rpc_halts_when_sreg_stays_down() {
        install_fakes_w3();
        let mut c = crate::difftest::fresh();
        st(&mut c, 2, 9, 0x426408);
        c.bus.write32(RPC_INIT, 0);
        force(&mut c, GET_REG, 0);
        fail_n(&mut c, GET_SREG, u32::MAX);
        c.g[RA][0] = 0x1234;
        c.hooks.event = |c| {
            c.next_event = c.cycles + 1_000_000;
            false
        };
        FATAL.with(|f| f.set(0));
        sce_sif_init_rpc_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_eq!(c.pc, 0x1234);
    }

    /// `sceSifExitCmd` then the client word cleared (random before).
    #[test]
    fn sce_sif_exit_rpc_matches() {
        install_fakes_w3();
        boundary_mapped(
            sce_sif_exit_rpc_a,
            4,
            &|c, seed| {
                st(c, seed, 0x4265a8, 0x4265a8);
                c.bus.write32(RPC_INIT, 0x100 + seed);
            },
            kernel_map,
            &[],
        );
    }

    // --- Packets of the RPC pool. ---------------------------------------------------------

    v0w!(new_get_fpacket, sce_sif_rpc_get_fpacket_a);

    /// Counts 0 (the counter is left), 1, 7, -1; counters 0, 0x40, -5 and `i32::MIN` (the
    /// -1 count with `i32::MIN` is the MIPS `div` overflow: remainder 0).
    #[test]
    fn sce_sif_rpc_get_fpacket_matches() {
        boundary_mapped(
            new_get_fpacket,
            16,
            &|c, seed| {
                let mut r = st(c, seed, 0x426698, 0x426698);
                let st_ = W3 + 0x100;
                fill_words(c, &mut r, st_, 16);
                c.bus
                    .write32(st_ + 0x18, [0u32, 1, 7, 0xffff_ffff][(seed % 4) as usize]);
                c.bus.write32(
                    st_ + 0x24,
                    [0u32, 0x40, 0xffff_fffb, 0x8000_0000][(seed / 4 % 4) as usize],
                );
                set_args(c, &[st_]);
            },
            kernel_map,
            &[],
        );
    }

    v0w!(new_get_fpacket2, sce_sif_rpc_get_fpacket2_a);

    /// Index -1 and 3/9 (at/past the count 3) take the next packet through `GetFPacket` (the
    /// call is compared); 0 and 2 index the send array.
    #[test]
    fn sce_sif_rpc_get_fpacket2_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_get_fpacket2,
            10,
            &|c, seed| {
                let mut r = st(c, seed, 0x4266c8, 0x4266c8);
                let st_ = W3 + 0x100;
                fill_words(c, &mut r, st_, 16);
                c.bus.write32(st_ + 0x20, 3);
                let idx = [0xffff_ffffu32, 0, 2, 3, 9][(seed % 5) as usize];
                set_args(c, &[st_, idx]);
            },
            kernel_map,
            &[],
        );
    }

    v0w!(new_search, sce_sif_rpc_search_svdata_a);

    /// Three buckets (entries E0-E2, none, E3-E4); the id is in the first entry, in the middle
    /// of the first bucket, in the last entry (past an empty bucket), absent; and an empty
    /// bucket list.
    #[test]
    fn search_svdata_matches() {
        boundary_mapped(
            new_search,
            20,
            &|c, seed| {
                let mut r = st(c, seed, 0x426a48, 0x426a48);
                let holder = W3 + 0x100;
                fill_words(c, &mut r, holder, 16);
                let (b0, b1, b2) = (W3 + 0x400, W3 + 0x500, W3 + 0x580);
                let (e0, e3) = (W3 + 0x600, W3 + 0x700);
                for b in [b0, b1, b2] {
                    fill_words(c, &mut r, b, 8);
                }
                c.bus.write32(b0 + 8, e0);
                c.bus.write32(b0 + 0x14, b1);
                c.bus.write32(b1 + 8, 0);
                c.bus.write32(b1 + 0x14, b2);
                c.bus.write32(b2 + 8, e3);
                c.bus.write32(b2 + 0x14, 0);
                chain(c, &mut r, e0, 3, 0x38);
                chain(c, &mut r, e3, 2, 0x38);
                let ids = [e0, e0 + 0x40, e0 + 0x80, e3, e3 + 0x40];
                for (i, e) in ids.iter().enumerate() {
                    c.bus.write32(*e, 0x0b0b_0000 + 16 * seed + i as u32);
                }
                let mode = seed % 5;
                c.bus.write32(holder + 0x28, if mode == 4 { 0 } else { b0 });
                let want = match mode {
                    0 => 0x0b0b_0000 + 16 * seed,
                    1 => 0x0b0b_0000 + 16 * seed + 1,
                    2 => 0x0b0b_0000 + 16 * seed + 4,
                    3 => 0x0c0c_0000 + seed,
                    _ => 0x0b0b_0000 + 16 * seed,
                };
                set_args(c, &[want, holder]);
            },
            kernel_map,
            &[],
        );
    }

    // --- The command handlers of the RPC server side. -------------------------------------

    v0w!(new_bind, sce_sif_rpc_request_bind_a);

    /// The server data is found (the packet takes its words) or not (zeros); either way the
    /// reply goes out through `isceSifSendCmd` (its arguments compared, result returned).
    #[test]
    fn request_bind_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_bind,
            8,
            &|c, seed| {
                let mut r = st(c, seed, 0x426a98, 0x426a98);
                let (pkt, sd, pool) = (W3 + 0x200, W3 + 0x300, W3 + 0x100);
                fill_words(c, &mut r, pkt, 16);
                fill_words(c, &mut r, sd, 16);
                fill_words(c, &mut r, pool, 16);
                force(c, SEARCH_SVDATA, if seed % 2 == 0 { sd } else { 0 });
                set_args(c, &[pkt, pool]);
            },
            kernel_map,
            &[],
        );
    }

    /// Seed % 6: an empty queue or one with a tail (linked behind it), crossed with a thread id
    /// that is negative, a wake word set, or the wake case (the old body's `iWakeupThread`,
    /// dropped by the map: the typed side wakes nothing).
    #[test]
    fn request_call_matches() {
        boundary_mapped(
            sce_sif_rpc_request_call_a,
            12,
            &|c, seed| {
                let mut r = st(c, seed, 0x426c88, 0x426c88);
                let (pkt, sd, q, tail) = (W3 + 0x100, W3 + 0x300, W3 + 0x400, W3 + 0x500);
                fill_words(c, &mut r, pkt, 16);
                fill_words(c, &mut r, sd, 24);
                fill_words(c, &mut r, q, 8);
                fill_words(c, &mut r, tail, 24);
                c.bus.write32(pkt + 0x34, sd);
                c.bus.write32(sd + 0x40, q);
                c.bus.write32(q + 0xc, if seed % 2 == 0 { 0 } else { tail });
                c.bus.write32(q + 0x10, tail);
                match seed / 2 % 3 {
                    0 => c.bus.write32(q, 0x8000_0001),
                    1 => {
                        c.bus.write32(q, 3);
                        c.bus.write32(q + 4, 1);
                    }
                    _ => {
                        c.bus.write32(q, 3);
                        c.bus.write32(q + 4, 0);
                    }
                }
                set_args(c, &[pkt]);
            },
            kernel_map,
            &[],
        );
    }

    // --- Queues and requests. -------------------------------------------------------------

    v0w!(new_next_request, sce_sif_get_next_request_a);

    /// An empty queue (busy word cleared) and one with requests (taken: busy set, head moves
    /// on); `DIntr`/`EIntr` compared.
    #[test]
    fn sce_sif_get_next_request_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_next_request,
            6,
            &|c, seed| {
                let mut r = st(c, seed, 0x4271d8, 0x4271d8);
                let (q, e) = (W3 + 0x100, W3 + 0x200);
                fill_words(c, &mut r, q, 8);
                chain(c, &mut r, e, 2, 0x3c);
                c.bus.write32(q + 0xc, if seed % 2 == 0 { 0 } else { e });
                set_args(c, &[q]);
            },
            kernel_map,
            &[],
        );
    }

    v0w!(new_set_queue, sce_sif_set_rpc_queue_a);

    /// The pool's queue list: empty (the queue becomes its head), one queue, three queues (the
    /// walk goes to the last).
    #[test]
    fn sce_sif_set_rpc_queue_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_set_queue,
            9,
            &|c, seed| {
                let mut r = st(c, seed, 0x426f48, 0x426f48);
                let q = W3 + 0x100;
                fill_words(c, &mut r, q, 8);
                let n = seed % 3;
                chain(c, &mut r, W3 + 0x400, [0, 1, 3][n as usize], 0x14);
                c.bus
                    .write32(SIF_RPC_STATE + 0x28, if n == 0 { 0 } else { W3 + 0x400 });
                set_args(c, &[q, 0x10 + seed]);
            },
            kernel_map,
            &[],
        );
    }

    v0w!(new_remove_rpc, sce_sif_remove_rpc_a);

    /// Seed % 7: the entry is the head, the second, the third (the walk), the last, not in the
    /// list, and the list is empty; the seventh is the head again.
    #[test]
    fn sce_sif_remove_rpc_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_remove_rpc,
            14,
            &|c, seed| {
                let mut r = st(c, seed, 0x4270b0, 0x4270b0);
                let (holder, list) = (W3 + 0x100, W3 + 0x400);
                fill_words(c, &mut r, holder, 16);
                chain(c, &mut r, list, 4, 0x38);
                fill_words(c, &mut r, W3 + 0x800, 16);
                let mode = seed % 7;
                c.bus.write32(holder + 8, if mode == 5 { 0 } else { list });
                let entry = match mode {
                    0 | 6 => list,
                    1 => list + 0x40,
                    2 => list + 0x80,
                    3 => list + 0xc0,
                    _ => W3 + 0x800,
                };
                set_args(c, &[entry, holder]);
            },
            kernel_map,
            &[],
        );
    }

    v0w!(new_remove_queue, sce_sif_remove_rpc_queue_a);

    /// As `sceSifRemoveRpc`, over the pool's queue list (head word `SIF_RPC_STATE + 0x28`,
    /// next pointer `+0x14`).
    #[test]
    fn sce_sif_remove_rpc_queue_matches() {
        install_fakes_w3();
        boundary_mapped(
            new_remove_queue,
            14,
            &|c, seed| {
                let mut r = st(c, seed, 0x427148, 0x427148);
                let list = W3 + 0x400;
                chain(c, &mut r, list, 4, 0x14);
                fill_words(c, &mut r, W3 + 0x800, 16);
                let mode = seed % 7;
                c.bus
                    .write32(SIF_RPC_STATE + 0x28, if mode == 5 { 0 } else { list });
                let entry = match mode {
                    0 | 6 => list,
                    1 => list + 0x40,
                    2 => list + 0x80,
                    3 => list + 0xc0,
                    _ => W3 + 0x800,
                };
                set_args(c, &[entry]);
            },
            kernel_map,
            &[],
        );
    }

    /// The server function's answer: 0 for `FAKE_ZERO`, else the fakes' (nonzero).
    fn exec_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == FAKE_ZERO {
            return Map::AsWith(*r, 0);
        }
        kernel_map(c, r)
    }

    /// The server request at `sd` for `seed` (digits: the function's answer, the buffer
    /// length, the reply length, the reply flag, the packet flags) and the callee answers.
    fn exec_fixture(c: &mut Cpu, seed: u32) {
        let mut r = st(c, seed, 0x427230, 0x427230);
        let sd = W3 + 0x100;
        fill_words(c, &mut r, sd, 0x20);
        let func = [FAKE_FN, FAKE_ZERO][(seed % 2) as usize];
        let len = [0u32, 0x40, 0xffff_fffc][(seed / 2 % 3) as usize];
        let rlen = [0u32, 0x30, 0xffff_fff8][(seed / 6 % 3) as usize];
        let reply_flag = [0u32, 5][(seed / 18 % 2) as usize];
        let packet_flags = [0u32, 4][(seed / 36 % 2) as usize] | (1 + seed % 3) << 16;
        c.bus.write32(sd + 4, func);
        c.bus.write32(sd + 8, W3 + 0x1000);
        c.bus.write32(sd + 0xc, len);
        c.bus.write32(sd + 0x28, W3 + 0x2000);
        c.bus.write32(sd + 0x2c, rlen);
        c.bus.write32(sd + 0x30, reply_flag);
        c.bus.write32(sd + 0x34, packet_flags);
        // The first digit above 71: a failing send (twice) and a failing DMA start (once).
        let fail = seed / 72;
        fail_n(c, SEND_CMD, 2 * fail);
        fail_n(c, SET_DMA, fail);
        set_args(c, &[sd]);
    }

    /// Server answers 0 or nonzero (the reply length is then read); buffer and reply lengths
    /// 0, positive, negative (the write-backs); packet by `GetFPacket` or `GetFPacket2`; reply
    /// by `sceSifSendCmd` (failing twice first) or by one or two `sceSifSetDma` entries (failing
    /// once first). The SetDma descriptors live on the stack, outside the compared RAM; their
    /// count and the call arguments are compared.
    #[test]
    fn sce_sif_exec_request_matches() {
        install_fakes_w3();
        boundary_mapped(sce_sif_exec_request_a, 144, &exec_fixture, exec_map, &[]);
    }

    /// The typed reply by `sceSifSendCmd` that is never accepted halts once.
    #[test]
    fn exec_request_halts_when_the_send_never_works() {
        install_fakes_w3();
        let mut c = crate::difftest::fresh();
        exec_fixture(&mut c, 1);
        c.bus.write32(W3 + 0x100 + 0x30, 5);
        fail_n(&mut c, SEND_CMD, u32::MAX);
        c.g[RA][0] = 0x1234;
        c.hooks.event = |c| {
            c.next_event = c.cycles + 1_000_000;
            false
        };
        FATAL.with(|f| f.set(0));
        sce_sif_exec_request_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_eq!(c.pc, 0x1234);
    }

    /// The typed reply by `sceSifSetDma` that never starts halts once.
    #[test]
    fn exec_request_halts_when_the_dma_never_starts() {
        install_fakes_w3();
        let mut c = crate::difftest::fresh();
        exec_fixture(&mut c, 1);
        c.bus.write32(W3 + 0x100 + 0x30, 0);
        fail_n(&mut c, SET_DMA, u32::MAX);
        c.g[RA][0] = 0x1234;
        c.hooks.event = |c| {
            c.next_event = c.cycles + 1_000_000;
            false
        };
        FATAL.with(|f| f.set(0));
        sce_sif_exec_request_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_eq!(c.pc, 0x1234);
    }

    /// A scanline a round, `pc` put back after an event, the halt at the given address after
    /// 0x4000 rounds.
    #[test]
    fn wait_tick_lets_a_scanline_pass() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                for _ in 0..6 {
                    assert!(wait_tick(c, &mut rounds, 0x5678, "stuck"));
                }
            },
        );
        assert_eq!(w.events, [(3 * LINE, 0x1234), (6 * LINE, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                while wait_tick(c, &mut rounds, 0x5678, "stuck") {}
            },
        );
        assert_eq!(w.halts, [(0x4000 * LINE, 0x5678, "stuck".into())]);
        assert_eq!(w.end, (0x4000 * LINE, 0x1234));
    }

    /// SREG 1 comes up with the second event, or never: a scanline between two polls, and 0x4000
    /// of them before the halt.
    #[test]
    fn minit_rpc_lets_a_scanline_pass() {
        use crate::call::JOB_RA;
        use crate::waits::testing::{LINE, NEVER, watch};
        install_fakes_w2();
        let start = || {
            let mut c = crate::difftest::fresh();
            st(&mut c, 2, 9, 0x40b130);
            c.bus.write32(MRPC_UP, 0);
            force(&mut c, GET_SREG, 0);
            c
        };
        let answer = |c: &mut Cpu, n: usize| {
            if n == 2 {
                force(c, GET_SREG, 1)
            }
        };
        let w = watch(&mut start(), 40_000, answer, |c| {
            assert!(sce_sif_minit_rpc(c, 0).is_ok());
        });
        assert_eq!(w.events, [(3 * LINE, JOB_RA), (6 * LINE, JOB_RA)]);
        assert_eq!((w.halts.len(), w.end), (0, (6 * LINE, JOB_RA)));
        let w = watch(
            &mut start(),
            NEVER,
            |_, _| {},
            |c| {
                assert!(sce_sif_minit_rpc(c, 0).is_ok());
            },
        );
        assert_eq!(w.halts.len(), 1);
        assert_eq!((w.halts[0].0, w.halts[0].1), (0x4000 * LINE, 0x0040_b1d8));
    }
}
