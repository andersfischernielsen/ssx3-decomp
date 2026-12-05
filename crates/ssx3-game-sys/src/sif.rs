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
//! * `sceSifRpcLoop` is an IOP-style server loop; on the EE it can only run requests until the
//!   queue is empty and then sleep. The sleep halts with a message.
//! * `iEnableIntc`/`iDisableIntc`/`iEnableDmac`/`iDisableDmac` go through `Hooks::irq_enable`.
//!
//! Not rewritten (the scan attributed them to kernel services, but their old bodies use none):
//! `sceSifAllocIopHeap` (0x42aba0: one `sceSifCallRpc`, already typed over `Hooks::sif_rpc`) and
//! `__cmpsf2` (0x413860: the soft-float unpack and compare helpers).

use ssx3_ee_rt::cpu::{reg::*, sx, SifRpc};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

use crate::abi;
use crate::call::{gcall, Unwound};

type R<T> = Result<T, Unwound>;

// --- Guest functions still register-level (called through `gcall`). -------------------------

const MRPC_GET_PACKET: u32 = 0x0040_b208;
const MRPC_FREE_PACKET: u32 = 0x0040_b2b0;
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
    let pkt = gcall(c, MRPC_GET_PACKET, [MRPC_POOL])?;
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
        gcall(c, MRPC_FREE_PACKET, [pkt])?;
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
    let ra = c.g[RA][0];
    let a: Vec<u32> = (0..6).map(|i| abi::arg(c, i)).collect();
    let r = sce_sif_mbind_rpc(c, a[0], a[1], a[2], a[3], a[4], a[5]);
    done(c, ra, r);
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
    let pkt = gcall(c, MRPC_GET_PACKET, [MRPC_POOL])?;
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
        gcall(c, MRPC_FREE_PACKET, [pkt])?;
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
    let pkt = gcall(c, MRPC_GET_PACKET, [MRPC_POOL])?;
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
        gcall(c, MRPC_FREE_PACKET, [pkt])?;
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

/// `void sceSifRpcLoop(queue)` (0x4273f8): an IOP-style RPC server loop: take the next request
/// of the data queue (`sceSifGetNextRequest`), run it (`sceSifExecRequest`), and when the queue
/// is empty sleep until something wakes the thread. On the EE nothing wakes it: the sleep halts
/// with a message. (The old body entered at `GetNextRequest`; the first `ExecRequest` before it
/// was never reached.)
pub fn sce_sif_rpc_loop(c: &mut Cpu, queue: u32) -> R<()> {
    loop {
        let req = gcall(c, GET_NEXT_REQUEST, [queue])?;
        if req == 0 {
            halt(
                c,
                0x0042_7428,
                "sceSifRpcLoop: the request queue is empty and the loop could only sleep",
            );
            return Ok(());
        }
        gcall(c, EXEC_REQUEST, [req])?;
    }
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
    gcall(c, MRPC_FREE_PACKET, [pkt])?;
    wr32(c, client + C_PACKET, 0);
    Ok(())
}

fn libmrpc_request_end_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let reply = abi::arg(c, 0);
    let r = libmrpc_request_end(c, reply).map(|_| 0);
    done(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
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
];

// =============================================================================================
// Tests: each typed function against the generated body (the old register-level code) at the
// kernel boundary (`boundary_mapped` with `kernel_map`: the old body's semaphore calls are
// dropped, its interrupt masks become `irq_enable` records). The heavy library callees are
// replaced by gated fakes (gate word `GATE`; a callee's result can be forced).

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        boundary_mapped, fall_back, hook, kernel_map, logged_targets, machine, mix, prev_cell,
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
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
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
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 9] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004265D0),
                fake_004265d0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426678),
                fake_00426678,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004261B0),
                fake_004261b0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040B208),
                fake_0040b208,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040B2B0),
                fake_0040b2b0,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426358),
                fake_00426358,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00425C60),
                fake_00425c60,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004271D8),
                fake_004271d8,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00427230),
                fake_00427230,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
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
                    ssx3_ee::s15::$gen,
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
            ssx3_ee::s15::f_004268f0__generated,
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
            ssx3_ee::s15::f_0040b400__generated,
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
            ssx3_ee::s15::f_0040b6d0__generated,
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
            ssx3_ee::s15::f_0040b5b0__generated,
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
            ssx3_ee::s15::f_0040b2d0__generated,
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
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 4, 2, 0x40b6d0);
        client_setup(&mut c, 4);
        c.bus.write32(CLIENT + C_PACKET, 0x99);
        c.hooks.sif_rpc = hook_call;
        set_args(&mut c, &[CLIENT, 7, 0, BUF0, 0x40, BUF1, 0x80, 0x0041_2345]);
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
        assert_eq!(c.bus.read32(CLIENT + C_END_FUNC), 0x0041_2345);
        assert_eq!(c.bus.read32(CLIENT + C_END_PARAM), 0xabcd);
        // The end function is the only guest call (the table has no code there: a fake).
        assert_eq!(logged_targets(&mut c), vec![0x0041_2345]);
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
    /// loop runs the same requests and halts (recorded) where the old body slept. The same
    /// calls: `GetNextRequest` k + 1 times, `ExecRequest` k times with each request.
    #[test]
    fn sce_sif_rpc_loop_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s15::f_004273f8__generated,
            sce_sif_rpc_loop_a,
            12,
            &|c, seed| {
                st(c, seed, 0x4273f8, 0x4273f8);
                c.bus.write32(NEXT_N, 0);
                c.bus.write32(NEXT_K, seed % 4);
                c.hooks.event = |_| true;
                set_args(c, &[0x00a7_0000 + seed * 0x40]);
            },
            kernel_map,
            &[],
        );
    }

    /// The typed loop alone: an empty queue halts once and returns.
    #[test]
    fn rpc_loop_halts_on_an_empty_queue() {
        install_fakes();
        let mut c = crate::difftest::fresh();
        st(&mut c, 2, 3, 0x4273f8);
        c.bus.write32(NEXT_N, 0);
        c.bus.write32(NEXT_K, 2);
        set_args(&mut c, &[0x00a7_0000]);
        c.g[RA][0] = 0x1234;
        FATAL.with(|f| f.set(0));
        sce_sif_rpc_loop_a(&mut c);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_eq!(c.bus.read32(NEXT_N), 3);
        assert_eq!(c.pc, 0x1234);
    }
}
