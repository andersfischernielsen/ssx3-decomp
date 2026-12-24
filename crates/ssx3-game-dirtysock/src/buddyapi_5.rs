//! `buddyapi_5` (dirtysock, list `list-n21-dirtysock-buddyapi-5`): the DirtyRpc boot/sync
//! handshake and the ProtoAries socket layer, native.
//!
//! The DirtyRpc transport state block (`0x0051_f0c0`), the boot command packet
//! (`0x0045_1340`), the ProtoAries request records (`0x0052_5f00`..`0x0052_5f70`) and the
//! socket objects (handle `+0`, address block pointer `+4`, receive pending `+8`, read cursor
//! `+0xc`, fill `+0x10`, size `+0x14`, buffer `+0x18`; address block peer `+0`/local `+0x10`,
//! each `sockaddr_in`-shaped) stay in guest RAM at their addresses and layouts because other
//! register-level code still reads them and the IOP shares the block through the uncached
//! aliases. Fields are reached through named offsets below.
//!
//! Calls to every other function stay `gcall`/`call_regs` calls by address so the call logs
//! match the generated bodies' (same-unit calls included). Full 64-bit lanes that the old
//! bodies compare or forward are carried whole (`arg64`/`call_regs`); `t0`..`t3` are set
//! explicitly at the `DirtyRpc_Call` sites. The two dispatcher-shaped loops (`DirtyRpc_InitIop`
//! and `DirtyRpc_WaitIop`) spill their callee-saved loop state at the old back-edge points and
//! accept the old loop-head PCs as resume entries. The private stack words are only the old
//! call arguments/request records (and the ProtoAriesSend record header and send list) that the
//! typed side fills and lends to `DirtyRpc_Call`, or the stack-frame save area kept for the
//! resumable loops; no legacy callee writes a private stack buffer that typed code reads back.
//!
//! `DirtyRpc_WaitIop` keeps the boot handshake's `FlushCache`/`sceSifSendCmd` calls by address;
//! its time-out poll advances the game clock one bounded step per round so the old count-tick
//! deadline can be reached without spinning. Not reproduced on purpose: cycle charges, frame
//! saves of non-resumable frames, event delivery beyond the old back-edge checks, stale argument
//! lanes a callee does not read, and `v0` leftovers beyond the callee's own answer.
//! Kernel services dropped: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event, event_due};
use crate::waits::advance_to_event;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DIRTY_RPC_PROCESS_REPLIES: u32 = 0x003f_4a78;
const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
const DIRTY_RPC_INIT_REQUEST: u32 = 0x003f_4c98;
const NET_TICK: u32 = 0x003f_4de8;
const PROTO_ARIES_NOP: u32 = 0x003f_5908;
const PROTO_ARIES_PEEK: u32 = 0x003f_5a70;
const NET_RPC_ALLOC: u32 = 0x0025_6bb0;
const NET_RPC_FREE: u32 = 0x0025_6bd8;
const MEMSET: u32 = 0x0041_6210;
const MEMCPY: u32 = 0x0041_605c;
const STRLEN: u32 = 0x0041_6810;
const SYNC_DCACHE: u32 = 0x0042_4698;
const INVALID_DCACHE: u32 = 0x0042_47d8;
const FLUSH_CACHE: u32 = 0x0042_4020;
const SCE_SIF_SEND_CMD: u32 = 0x0042_61b0;

// --- DirtyRpc state and boot packet. -----------------------------------------------------------

/// The transport state block (`0x520000 - 0xf40`) and the boot command packet.
const DIRTY_RPC_STATE: u32 = 0x0051_f0c0;
const DIRTY_RPC_BOOT_CMD: u32 = 0x0045_1340;
const DIRTY_RPC_BOOT_REPLY: u32 = 0x0;
const DIRTY_RPC_BOOT_CMD_REPLY: u32 = 0xc;
const DIRTY_RPC_BOOT_TIMEOUT: u32 = 50_000_000;
const DIRTY_RPC_CLIENTS: u32 = 0x4d88;
const DIRTY_RPC_CLIENTS_END: u32 = 0x4d8c;
const DIRTY_RPC_HEAD: u32 = 0x4dd0;
const DIRTY_RPC_TAIL: u32 = 0x4dd4;
const DIRTY_RPC_STARTED_GP: u32 = 0x1ac0;

// --- ProtoAries socket layout, requests and protocol constants. -------------------------------

const PROTO_ARIES_HANDLE: u32 = 0x0;
const PROTO_ARIES_ADDRS: u32 = 0x4;
const PROTO_ARIES_RECV_PENDING: u32 = 0x8;
const PROTO_ARIES_RECV_READ: u32 = 0xc;
const PROTO_ARIES_RECV_FILL: u32 = 0x10;
const PROTO_ARIES_RECV_SIZE: u32 = 0x14;
const PROTO_ARIES_RECV_BUF: u32 = 0x18;
const PROTO_ARIES_OBJECT_SIZE: u32 = 0x9c;
const PROTO_ARIES_ADDRS_ROUND: u32 = 0x5b;
const PROTO_ARIES_ADDRS_SIZE: u32 = 0x20;
const PROTO_ARIES_ADDRS_LINE: u32 = 0x40;
const PROTO_ARIES_MIN_BUFFER: u32 = 0x1000;
const PROTO_ARIES_MAX_BUFFER: u32 = 0x2000;
const PROTO_ARIES_PEER: u32 = 0x0;
const PROTO_ARIES_LOCAL: u32 = 0x10;
const PROTO_ARIES_ADDR_FAMILY: u32 = 0x0;
const PROTO_ARIES_ADDR_PORT: u32 = 0x2;
const PROTO_ARIES_ADDR_IP: u32 = 0x4;
const PROTO_ARIES_AF_INET: u64 = 2;
const PROTO_ARIES_RECORD_WORD0: u32 = 0x0;
const PROTO_ARIES_RECORD_WORD1: u32 = 0x4;
const PROTO_ARIES_RECORD_LEN: u32 = 0x8;
const PROTO_ARIES_RECORD_HEADER: u32 = 0xc;
const PROTO_ARIES_EMPTY_STRING: u32 = 0x004a_4bb8;
const PROTO_ARIES_CREATE_REQUEST: u32 = 0x0052_5f00;
const PROTO_ARIES_DESTROY_REQUEST: u32 = 0x0052_5f10;
const PROTO_ARIES_CONNECT_REQUEST: u32 = 0x0052_5f20;
const PROTO_ARIES_UNCONNECT_REQUEST: u32 = 0x0052_5f30;
const PROTO_ARIES_STATUS_REQUEST: u32 = 0x0052_5f40;
const PROTO_ARIES_SEND_REQUEST: u32 = 0x0052_5f50;
const PROTO_ARIES_PEEK_REQUEST: u32 = 0x0052_5f60;
const PROTO_ARIES_RECV_REQUEST: u32 = 0x0052_5f70;
const PROTO_ARIES_SERVER: u32 = 0x7365_7373;
const PROTO_ARIES_CMD_CREATE: u32 = 0x6372_6561;
const PROTO_ARIES_CMD_DESTROY: u32 = 0x6465_7374;
const PROTO_ARIES_CMD_CONNECT: u32 = 0x636f_6e6e;
const PROTO_ARIES_CMD_DISCONNECT: u32 = 0x6469_7363;
const PROTO_ARIES_CMD_STATUS: u32 = 0x7374_6174;
const PROTO_ARIES_CMD_SEND: u32 = 0x7365_6e64;
const PROTO_ARIES_CMD_RECV: u32 = 0x7265_6376;
const PROTO_ARIES_SEL_PORT: u32 = 0x706f_7274;
const PROTO_ARIES_SEL_ADDR: u32 = 0x6164_6472;
const PROTO_ARIES_SEL_LOCAL_ADDR: u32 = 0x6c61_6472;
const PROTO_ARIES_SEL_LOCAL_PORT: u32 = 0x6c70_7274;
const PROTO_ARIES_SEL_INPUT: u32 = 0x6962_7566;
const PROTO_ARIES_RPC_REPLY_CALLBACK: u32 = 0x003f_5a50;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call a guest function with whole 64-bit register arguments `a0`..`a3`, `t0`..`t3` (unlisted
/// lanes zero), returning the whole 64-bit `v0`.
fn call_regs(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    assert!(args.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for i in 0..4 {
        c.g[T0 + i][0] = args.get(4 + i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `size` bytes below `sp`; restore `sp` on success only (as the
/// old body leaves the frame down when a callee unwinds).
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let frame = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

fn open_frame(c: &mut Cpu, size: u32) -> u32 {
    let frame = (c.g[SP][0] as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    frame
}

/// Signed 64-bit comparison of two words loaded with `lw` (sign-extended).
#[inline]
fn lt_sw(a: u32, b: u32) -> bool {
    (sx(a) as i64) < (sx(b) as i64)
}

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

// --- DirtyRpc_InitIop / SyncDCache / WaitIop / IsStarted. -------------------------------------

const DIRTY_RPC_INIT_IOP_ENTRY: u32 = 0x003f_4d68;
const DIRTY_RPC_INIT_IOP_POLL: u32 = 0x003f_4dc0;
const DIRTY_RPC_INIT_IOP_END: u32 = 0x003f_4de8;

/// `int DirtyRpc_InitIop(void)` (0x3f4d68): send request 1 with the client table's start and
/// size, then process replies until the head reaches the tail. Returns 0.
pub fn dirty_rpc_init_iop(c: &mut Cpu) -> R<()> {
    let frame = open_frame(c, 0x40);
    let ra = c.g[RA][0];
    c.sq(S0, frame.wrapping_add(0x30));
    c.sd(frame.wrapping_add(0x20), ra);
    c.g[S0][0] = sx(DIRTY_RPC_STATE);
    wr32(c, frame, 1);
    wr32(c, frame.wrapping_add(8), 0);
    wr32(c, frame.wrapping_add(0x1c), 1);
    let clients = rd32(c, DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_CLIENTS));
    let clients_end = rd32(c, DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_CLIENTS_END));
    let size = sx(clients_end.wrapping_sub(clients));
    let request = frame.wrapping_add(0x10);
    call_regs(
        c,
        DIRTY_RPC_CALL,
        &[sx(request), 1, 0, 0, 0, 0, sx(clients), size],
    )?;
    init_iop_loop(c, frame, false)
}

fn init_iop_loop(c: &mut Cpu, frame: u32, at_poll: bool) -> R<()> {
    if at_poll {
        call_regs(c, DIRTY_RPC_PROCESS_REPLIES, &[])?;
    }
    let mut head = rd32(c, DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_HEAD));
    let started = c.now();
    loop {
        let tail = rd32(c, DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_TAIL));
        if head == tail {
            break;
        }
        if event_due(c) {
            c.g[S0][0] = sx(DIRTY_RPC_STATE);
            c.g[V0][0] = 0;
            c.g[V1][0] = sx(head);
            if deliver_event(c, DIRTY_RPC_INIT_IOP_POLL) {
                return Err(Unwound);
            }
        }
        if c.now().saturating_sub(started) >= DIRTY_RPC_BOOT_TIMEOUT as u64 {
            (c.hooks.fatal)(
                c,
                DIRTY_RPC_INIT_IOP_ENTRY,
                "DirtyRpc_InitIop: replies never arrived",
            );
            return Err(Unwound);
        }
        advance_to_event(c);
        call_regs(c, DIRTY_RPC_PROCESS_REPLIES, &[])?;
        head = rd32(c, DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_HEAD));
    }
    c.lq(S0, frame.wrapping_add(0x30));
    let ra = c.ld(frame.wrapping_add(0x20));
    c.g[SP][0] = sx(frame.wrapping_add(0x40));
    c.g[V0][0] = 0;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
    Ok(())
}

fn dirty_rpc_init_iop_resume(c: &mut Cpu, frame: u32) -> R<()> {
    init_iop_loop(c, frame, true)
}

/// `void DirtyRpc_SyncDCache(void* start, int size)` (0x3f4e80): write back the cache range
/// `[start, start + size)`.
pub fn dirty_rpc_sync_dcache(c: &mut Cpu, start: u64, size: u32) -> R<()> {
    with_frame(c, 0x10, |c, _frame| {
        let end = sx((start as u32).wrapping_add(size));
        call_regs(c, SYNC_DCACHE, &[start, end])?;
        Ok(())
    })
}

const DIRTY_RPC_WAIT_IOP_ENTRY: u32 = 0x003f_4f40;
const DIRTY_RPC_WAIT_IOP_POLL: u32 = 0x003f_4fb0;
const DIRTY_RPC_WAIT_IOP_END: u32 = 0x003f_4ffc;

/// `int DirtyRpc_WaitIop(void)` (0x3f4f40): clear the boot reply byte, point the packet's reply
/// word at it, flush and send `sceSifSendCmd(1, packet, size, 0, 0, 0)`, then poll the byte
/// until the IOP sets it (1) or the 50M Count-tick deadline passes (0).
pub fn dirty_rpc_wait_iop(c: &mut Cpu) -> R<()> {
    let frame = open_frame(c, 0x50);
    let ra = c.g[RA][0];
    c.sq(S1, frame.wrapping_add(0x30));
    c.sq(S3, frame.wrapping_add(0x10));
    c.sq(S0, frame.wrapping_add(0x40));
    c.sq(S2, frame.wrapping_add(0x20));
    c.sd(frame, ra);
    c.g[S1][0] = sx(0x0045_0000);
    c.g[S3][0] = sx(DIRTY_RPC_STATE);
    c.g[S0][0] = sx(DIRTY_RPC_BOOT_CMD);
    let reply_word = sx(DIRTY_RPC_STATE.wrapping_add(1));
    c.sb(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_BOOT_REPLY), 0);
    c.g[S2][0] = sx(DIRTY_RPC_BOOT_TIMEOUT);
    c.sw(
        DIRTY_RPC_BOOT_CMD.wrapping_add(DIRTY_RPC_BOOT_CMD_REPLY),
        reply_word,
    );
    call_regs(c, FLUSH_CACHE, &[0])?;
    let packet = c.g[S0][0];
    let size = c.lbu(DIRTY_RPC_BOOT_CMD);
    call_regs(c, SCE_SIF_SEND_CMD, &[1, packet, size, 0, 0, 0])?;
    c.g[S0][0] = sx(1);
    c.mfc0(S1, 9);
    let start = c.g[S1][0] as u32;
    let reply = c.lb(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_BOOT_REPLY));
    wait_iop_loop(c, frame, start, 1, reply, false)
}

fn wait_iop_loop(
    c: &mut Cpu,
    frame: u32,
    start: u32,
    result: u64,
    mut reply: u64,
    mut at_head: bool,
) -> R<()> {
    loop {
        if at_head {
            at_head = false;
            call_regs(c, FLUSH_CACHE, &[0])?;
            reply = c.lb(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_BOOT_REPLY));
        }
        if reply != 0 {
            return finish_wait_iop(c, frame, result);
        }
        let count = c.now() as u32;
        let elapsed = sx(count.wrapping_sub(start));
        if (DIRTY_RPC_BOOT_TIMEOUT as u64) < elapsed {
            return finish_wait_iop(c, frame, 0);
        }
        c.g[S0][0] = sx(result as u32);
        c.g[S1][0] = sx(start);
        c.g[S2][0] = sx(DIRTY_RPC_BOOT_TIMEOUT);
        c.g[S3][0] = sx(DIRTY_RPC_STATE);
        c.g[V0][0] = 0;
        if event_due(c) {
            if deliver_event(c, DIRTY_RPC_WAIT_IOP_POLL) {
                return Err(Unwound);
            }
        }
        advance_to_event(c);
        call_regs(c, FLUSH_CACHE, &[0])?;
        reply = c.lb(DIRTY_RPC_STATE.wrapping_add(DIRTY_RPC_BOOT_REPLY));
    }
}

fn finish_wait_iop(c: &mut Cpu, frame: u32, result: u64) -> R<()> {
    c.lq(S1, frame.wrapping_add(0x30));
    c.lq(S0, frame.wrapping_add(0x40));
    c.lq(S2, frame.wrapping_add(0x20));
    c.lq(S3, frame.wrapping_add(0x10));
    let ra = c.ld(frame);
    c.g[SP][0] = sx(frame.wrapping_add(0x50));
    c.g[V0][0] = result;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
    Ok(())
}

fn dirty_rpc_wait_iop_resume(c: &mut Cpu, frame: u32) -> R<()> {
    let start = c.g[S1][0] as u32;
    let result = c.g[S0][0];
    wait_iop_loop(c, frame, start, result, 0, true)
}

/// `int DirtyRpc_IsStarted(void)` (0x3f5470): the started flag at `gp + 0x1ac0`.
pub fn dirty_rpc_is_started(c: &mut Cpu) -> u64 {
    let gp = c.g[GP][0] as u32;
    c.lw(gp.wrapping_add(DIRTY_RPC_STARTED_GP))
}

// --- NetGameLink_CheckRecvBuf. -----------------------------------------------------------------

/// `int NetGameLink_CheckRecvBuf(void* buf, int* len)` (0x3f4ea0): validate the receive record
/// at `buf` through its uncached alias; return its sequence word (and store the length) or -1
/// (no record/bad length), -2 (bad link) or -3 (sequence mismatch).
pub fn net_game_link_check_recv_buf(c: &mut Cpu, buf: u64, len_ptr: u64) -> u64 {
    match received(c, buf) {
        Ok((seq, len)) => {
            if len_ptr != 0 {
                c.sw(len_ptr as u32, len);
            }
            seq
        }
        Err(code) => code,
    }
}

/// The sequence number and the length of the receive record at `buf`, or why there is none.
pub(crate) fn received(c: &mut Cpu, buf: u64) -> Result<(u64, u64), u64> {
    let mask = 0x0fff_ffffu64;
    let alias = ((buf & mask) | 0x2000_0000) as u32;
    let next_ptr = c.lw(alias);
    if next_ptr == 0 {
        return Err(u64::MAX);
    }
    let len = c.lw(alias.wrapping_add(0xc));
    if (len as i64) < 0 || (0x8000i64) < (len as i64) {
        return Err(u64::MAX);
    }
    let rounded = sx((len as u32).wrapping_add(0xf));
    let v1 = sx((rounded as u32) & 0x7fff_fff0);
    let expected = sx(alias.wrapping_add(v1 as u32).wrapping_add(0x10));
    let next_alias = (((next_ptr as u32) & 0x0fff_ffff) | 0x2000_0000) as u64;
    let misplaced = next_alias != expected;
    let seq = c.lw(alias.wrapping_add(8));
    if misplaced {
        return Err((-2i64) as u64);
    }
    let back = (((c.lw(next_alias as u32) as u32) & 0x0fff_ffff) | 0x2000_0000) as u64;
    if back != alias as u64 {
        return Err((-2i64) as u64);
    }
    let next_seq = c.lw((next_alias as u32).wrapping_add(8));
    if seq != next_seq {
        return Err((-3i64) as u64);
    }
    Ok((seq, len))
}

// --- ProtoAries socket helpers. ----------------------------------------------------------------

/// Big-endian word at `at`, loaded with four `lbu`s and folded as the old code does: the first
/// three bytes shifted, the fourth or-ed in.
fn be_word(c: &mut Cpu, at: u32) -> u32 {
    let b0 = c.lbu(at) as u32;
    let b1 = c.lbu(at.wrapping_add(1)) as u32;
    let b2 = c.lbu(at.wrapping_add(2)) as u32;
    let b3 = c.lbu(at.wrapping_add(3)) as u32;
    ((b0 << 24) | (b1 << 16) | (b2 << 8) | b3) as u32
}

/// `DirtyRpc_InitRequest(request, 'sess', code)` with the request record address in `a0`.
fn init_aries_request(c: &mut Cpu, request: u32, code: u32) -> R<()> {
    call_regs(
        c,
        DIRTY_RPC_INIT_REQUEST,
        &[sx(request), PROTO_ARIES_SERVER as u64, code as u64],
    )?;
    Ok(())
}

/// The receive-restart block shared by `ProtoAriesPeek` and `ProtoAriesRecv`: mark a receive
/// pending, rewind the receive buffer (invalidating it) when last fill was positive, request
/// `'recv'` synchronously with the reply callback `ProtoAries_RpcReplyCallback(self)`.
fn aries_request_receive(c: &mut Cpu, frame: u32, ref_lo: u32, request: u32) -> R<()> {
    wr32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_PENDING), 1);
    let fill = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_FILL));
    if (sx(fill) as i64) > 0 {
        let recv_buf = sx(rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_BUF)));
        let recv_size = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_SIZE));
        let end = sx((recv_buf as u32).wrapping_add(recv_size).wrapping_sub(1));
        call_regs(c, INVALID_DCACHE, &[recv_buf, end])?;
        wr32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_FILL), 0);
        let zero = c.lw(ref_lo.wrapping_add(PROTO_ARIES_RECV_FILL));
        wr32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ), zero as u32);
    }
    init_aries_request(c, request, PROTO_ARIES_CMD_RECV)?;
    let recv_size = c.lw(ref_lo.wrapping_add(PROTO_ARIES_RECV_SIZE));
    let handle = c.lw(ref_lo.wrapping_add(PROTO_ARIES_HANDLE));
    let recv_buf = c.lw(ref_lo.wrapping_add(PROTO_ARIES_RECV_BUF));
    wr32(c, frame, PROTO_ARIES_RPC_REPLY_CALLBACK);
    wr32(c, frame.wrapping_add(8), ref_lo);
    call_regs(
        c,
        DIRTY_RPC_CALL,
        &[sx(request), 0, handle, 0, 0, 0, recv_buf, recv_size],
    )?;
    Ok(())
}

// --- ProtoAriesCreate / Destroy / Connect / Unconnect / Status / Nop / Send / Peek / Recv / Tick.

/// `ProtoAriesRefT* ProtoAriesCreate(int32_t bufsize)` (0x3f5478): allocate the socket object
/// with its address block and clamped receive buffer (0x1000..=0x2000), zero the object, address
/// block and buffer, write them back from the cache, ask the server for a socket (`'crea'`) and
/// return the object (or 0 when allocation failed or no handle came back, freeing it).
pub fn proto_aries_create(c: &mut Cpu, bufsize: u64) -> R<u64> {
    with_frame(c, 0x50, |c, frame| {
        let mut s2: u64 = PROTO_ARIES_MIN_BUFFER as u64;
        if 0xfff_i64 < (bufsize as i64) {
            s2 = bufsize;
        }
        if (s2 as i64) >= (PROTO_ARIES_MAX_BUFFER as i64 + 1) {
            s2 = PROTO_ARIES_MAX_BUFFER as u64;
        }
        let size = sx((s2 as u32).wrapping_add(PROTO_ARIES_OBJECT_SIZE));
        let obj = call_regs(c, NET_RPC_ALLOC, &[size])?;
        if obj == 0 {
            return Ok(0u64);
        }
        call_regs(c, MEMSET, &[obj, 0, PROTO_ARIES_OBJECT_SIZE as u64])?;
        let obj_lo = obj as u32;
        let addrs = obj_lo.wrapping_add(PROTO_ARIES_ADDRS_ROUND) & !0x3fu32;
        let buf = addrs.wrapping_add(PROTO_ARIES_ADDRS_LINE);
        wr32(c, obj_lo.wrapping_add(PROTO_ARIES_RECV_SIZE), s2 as u32);
        wr32(c, obj_lo.wrapping_add(PROTO_ARIES_ADDRS), addrs);
        wr32(c, obj_lo.wrapping_add(PROTO_ARIES_RECV_BUF), buf);
        call_regs(c, MEMSET, &[sx(addrs), 0, PROTO_ARIES_ADDRS_SIZE as u64])?;
        let recv_size = rd32(c, obj_lo.wrapping_add(PROTO_ARIES_RECV_SIZE));
        let recv_buf = rd32(c, obj_lo.wrapping_add(PROTO_ARIES_RECV_BUF));
        call_regs(c, MEMSET, &[sx(recv_buf), 0, sx(recv_size)])?;
        let addrs = rd32(c, obj_lo.wrapping_add(PROTO_ARIES_ADDRS));
        call_regs(
            c,
            SYNC_DCACHE,
            &[sx(addrs), sx(addrs.wrapping_add(PROTO_ARIES_ADDRS_SIZE))],
        )?;
        let recv_buf = rd32(c, obj_lo.wrapping_add(PROTO_ARIES_RECV_BUF));
        let recv_size = rd32(c, obj_lo.wrapping_add(PROTO_ARIES_RECV_SIZE));
        call_regs(
            c,
            SYNC_DCACHE,
            &[sx(recv_buf), sx(recv_buf.wrapping_add(recv_size))],
        )?;
        call_regs(c, FLUSH_CACHE, &[0])?;
        let request = PROTO_ARIES_CREATE_REQUEST;
        init_aries_request(c, request, PROTO_ARIES_CMD_CREATE)?;
        wr32(c, frame, 1);
        wr32(c, frame.wrapping_add(8), obj_lo);
        call_regs(c, DIRTY_RPC_CALL, &[sx(request), 1, 0, s2, 0, 0, 0, 0])?;
        let handle = rd32(c, obj_lo.wrapping_add(PROTO_ARIES_HANDLE));
        if handle == 0 {
            call_regs(c, NET_RPC_FREE, &[obj])?;
            return Ok(0u64);
        }
        Ok(obj)
    })
}

/// `void ProtoAriesDestroy(ProtoAriesRefT* ref)` (0x3f55b8): ask the server to destroy the
/// socket (`'dest'`, synchronous with its handle) and free the object.
pub fn proto_aries_destroy(c: &mut Cpu, ref_: u64) -> R<()> {
    with_frame(c, 0x40, |c, frame| {
        let ref_lo = ref_ as u32;
        let request = PROTO_ARIES_DESTROY_REQUEST;
        init_aries_request(c, request, PROTO_ARIES_CMD_DESTROY)?;
        let handle = c.lw(ref_lo.wrapping_add(PROTO_ARIES_HANDLE));
        wr32(c, frame, 1);
        wr32(c, frame.wrapping_add(8), 0);
        call_regs(c, DIRTY_RPC_CALL, &[sx(request), 1, handle, 0, 0, 0, 0, 0])?;
        call_regs(c, NET_RPC_FREE, &[ref_])?;
        Ok(())
    })
}

/// `int32_t ProtoAriesConnect(ProtoAriesRefT* ref, uint32_t addr, int32_t port)` (0x3f5638):
/// reject an already set peer family with -1; otherwise store AF_INET, the big-endian port and
/// IPv4 address in the peer block, write it back, send `'conn'` (asynchronous, 16-byte block),
/// clear the fill word and return 0.
pub fn proto_aries_connect(c: &mut Cpu, ref_: u32, addr: u32, port: u32) -> R<u64> {
    with_frame(c, 0x40, |c, frame| {
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        let family = c.lhu(addrs.wrapping_add(PROTO_ARIES_PEER + PROTO_ARIES_ADDR_FAMILY)) as u32;
        if family != 0 {
            return Ok(u64::MAX);
        }
        c.sh(addrs, PROTO_ARIES_AF_INET);
        let a3 = sx(addr >> 8);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sh(addrs.wrapping_add(PROTO_ARIES_ADDR_PORT), 0);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sw(addrs.wrapping_add(PROTO_ARIES_ADDR_IP), 0);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sw(addrs.wrapping_add(PROTO_ARIES_ADDR_IP + 4), 0);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sw(addrs.wrapping_add(PROTO_ARIES_ADDR_IP + 8), 0);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sb(
            addrs.wrapping_add(PROTO_ARIES_ADDR_PORT),
            (port >> 8) as u64,
        );
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sb(addrs.wrapping_add(PROTO_ARIES_ADDR_PORT + 1), port as u64);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sb(addrs.wrapping_add(PROTO_ARIES_ADDR_IP + 3), addr as u64);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sb(addrs.wrapping_add(PROTO_ARIES_ADDR_IP + 2), a3);
        let a3 = sx(addr >> 16);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sb(addrs.wrapping_add(PROTO_ARIES_ADDR_IP + 1), a3);
        let a3 = sx(addr >> 24);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        c.sb(addrs.wrapping_add(PROTO_ARIES_ADDR_IP), a3);
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
        call_regs(
            c,
            SYNC_DCACHE,
            &[
                addrs as u64,
                sx((addrs as u32).wrapping_add(PROTO_ARIES_ADDRS_SIZE)),
            ],
        )?;
        let request = PROTO_ARIES_CONNECT_REQUEST;
        init_aries_request(c, request, PROTO_ARIES_CMD_CONNECT)?;
        let handle = c.lw(ref_.wrapping_add(PROTO_ARIES_HANDLE));
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS));
        wr32(c, frame, 0);
        wr32(c, frame.wrapping_add(8), 0);
        call_regs(
            c,
            DIRTY_RPC_CALL,
            &[sx(request), 0, handle, 0, addrs, 0x10, 0, 0],
        )?;
        wr32(c, ref_.wrapping_add(PROTO_ARIES_RECV_FILL), 0);
        Ok(0u64)
    })
}

/// `int32_t ProtoAriesUnconnect(ProtoAriesRefT* ref)` (0x3f5738): send `'disc'`
/// (asynchronous), clear the address block and the fill word; returns 0.
pub fn proto_aries_unconnect(c: &mut Cpu, ref_: u32) -> R<u64> {
    with_frame(c, 0x40, |c, frame| {
        let request = PROTO_ARIES_UNCONNECT_REQUEST;
        init_aries_request(c, request, PROTO_ARIES_CMD_DISCONNECT)?;
        let handle = c.lw(ref_.wrapping_add(PROTO_ARIES_HANDLE));
        wr32(c, frame, 0);
        wr32(c, frame.wrapping_add(8), 0);
        call_regs(c, DIRTY_RPC_CALL, &[sx(request), 0, handle, 0, 0, 0, 0, 0])?;
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS));
        call_regs(c, MEMSET, &[addrs, 0, PROTO_ARIES_ADDRS_SIZE as u64])?;
        wr32(c, ref_.wrapping_add(PROTO_ARIES_RECV_FILL), 0);
        Ok(0u64)
    })
}

fn status_port(c: &mut Cpu, ref_: u32, off: u32) -> u64 {
    let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
    let hi = c.lbu(addrs.wrapping_add(off)) as u32;
    let lo = c.lbu(addrs.wrapping_add(off + 1)) as u32;
    sx(hi << 8) | lo as u64
}

fn status_addr(c: &mut Cpu, ref_: u32, off: u32) -> u64 {
    let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS)) as u32;
    let b0 = c.lbu(addrs.wrapping_add(off)) as u32;
    let b1 = c.lbu(addrs.wrapping_add(off + 1)) as u32;
    let v0 = sx(b0 << 8) | b1 as u64;
    let b2 = c.lbu(addrs.wrapping_add(off + 2)) as u32;
    let v0 = sx((v0 as u32) << 8) | b2 as u64;
    let b3 = c.lbu(addrs.wrapping_add(off + 3)) as u32;
    sx((v0 as u32) << 8) | b3 as u64
}

/// `int32_t ProtoAriesStatus(ProtoAriesRefT* ref, int32_t select)` (0x3f57c8): refresh the
/// address block from the server (`'stat'`, synchronous, 32 bytes), then answer `select`:
/// peer `'port'`/`'addr'`, local `'ladr'`/`'lprt'`, buffered `'ibuf'`, or 0.
pub fn proto_aries_status(c: &mut Cpu, ref_: u32, select: u64) -> R<u64> {
    with_frame(c, 0x50, |c, frame| {
        let request = PROTO_ARIES_STATUS_REQUEST;
        init_aries_request(c, request, PROTO_ARIES_CMD_STATUS)?;
        let handle = c.lw(ref_.wrapping_add(PROTO_ARIES_HANDLE));
        let addrs = c.lw(ref_.wrapping_add(PROTO_ARIES_ADDRS));
        wr32(c, frame, 1);
        wr32(c, frame.wrapping_add(8), 0);
        call_regs(
            c,
            DIRTY_RPC_CALL,
            &[sx(request), 0, handle, 0, 0, 0, addrs, 0x20],
        )?;
        let value = if select == PROTO_ARIES_SEL_PORT as u64 {
            status_port(c, ref_, PROTO_ARIES_PEER + PROTO_ARIES_ADDR_PORT)
        } else if select == PROTO_ARIES_SEL_ADDR as u64 {
            status_addr(c, ref_, PROTO_ARIES_PEER + PROTO_ARIES_ADDR_IP)
        } else if select == PROTO_ARIES_SEL_LOCAL_ADDR as u64 {
            status_addr(c, ref_, PROTO_ARIES_LOCAL + PROTO_ARIES_ADDR_IP)
        } else if select == PROTO_ARIES_SEL_LOCAL_PORT as u64 {
            status_port(c, ref_, PROTO_ARIES_LOCAL + PROTO_ARIES_ADDR_PORT)
        } else if select == PROTO_ARIES_SEL_INPUT as u64 {
            c.lw(ref_.wrapping_add(PROTO_ARIES_RECV_FILL))
        } else {
            0
        };
        Ok(value)
    })
}

/// `void ProtoAries_Nop(void)` (0x3f5908): empty.
pub fn proto_aries_nop() {}

/// `int32_t ProtoAriesSend(ProtoAriesRefT* ref, uint32_t word0, uint32_t word1, const char*
/// data, int32_t len)` (0x3f5910): send one record, a 12-byte big-endian header (`word0`,
/// `word1`, record length) then `len` payload bytes (`strlen(data) + 1` when `len` is negative
/// as a 64-bit value), as a two-part send list with `'send'` (asynchronous). Returns 0.
pub fn proto_aries_send(
    c: &mut Cpu,
    ref_: u64,
    word0: u64,
    word1: u64,
    data: u64,
    len: u64,
) -> R<u64> {
    with_frame(c, 0xc0, |c, frame| {
        call_regs(c, PROTO_ARIES_NOP, &[ref_, word0, word1, data, len])?;
        let given = (len as i64) >= 0;
        let record_len: u32 = if given {
            (len as u32).wrapping_add(PROTO_ARIES_RECORD_HEADER)
        } else {
            let n = call_regs(c, STRLEN, &[data])?;
            let payload = (n as u32).wrapping_add(1);
            payload.wrapping_add(PROTO_ARIES_RECORD_HEADER)
        };
        let payload_len = record_len.wrapping_sub(PROTO_ARIES_RECORD_HEADER);
        let w0 = word0 as u32;
        let w1 = word1 as u32;
        let header = frame.wrapping_add(0x10);
        let list = frame.wrapping_add(0x20);
        let header_bytes = [
            (w0 >> 24) as u8,
            (w0 >> 16) as u8,
            (w0 >> 8) as u8,
            w0 as u8,
            (w1 >> 24) as u8,
            (w1 >> 16) as u8,
            (w1 >> 8) as u8,
            w1 as u8,
            (record_len >> 24) as u8,
            (record_len >> 16) as u8,
            (record_len >> 8) as u8,
            record_len as u8,
        ];
        for (i, b) in header_bytes.iter().enumerate() {
            c.sb(header.wrapping_add(i as u32), *b as u64);
        }
        c.sw(list, PROTO_ARIES_RECORD_HEADER as u64);
        c.sw(list.wrapping_add(4), sx(header));
        c.sw(list.wrapping_add(8), sx(payload_len));
        c.sw(list.wrapping_add(0xc), data as u64);
        c.sw(list.wrapping_add(0x10), 0);
        let request = PROTO_ARIES_SEND_REQUEST;
        init_aries_request(c, request, PROTO_ARIES_CMD_SEND)?;
        let handle = c.lw(ref_ as u32);
        wr32(c, frame, 0);
        wr32(c, frame.wrapping_add(8), 0);
        call_regs(
            c,
            DIRTY_RPC_CALL,
            &[sx(request), 2, handle, 0, sx(list), 0, 0, 0],
        )?;
        Ok(0u64)
    })
}

/// Whether a whole record is waiting. The original also took one that ends past the received data,
/// and wrote a zero at that end.
fn has_record(c: &mut Cpu, ref_lo: u32) -> bool {
    let read = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ));
    let fill = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_FILL));
    if !lt_sw(read, fill) {
        return false;
    }
    let left = fill.wrapping_sub(read);
    let record = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_BUF)).wrapping_add(read);
    left >= PROTO_ARIES_RECORD_HEADER
        && be_word(c, record.wrapping_add(PROTO_ARIES_RECORD_LEN)) <= left
}

fn peek_record(c: &mut Cpu, ref_lo: u32, word0_ptr: u64, word1_ptr: u64, data_out: u64) -> R<u64> {
    let read = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ));
    let buf = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_BUF));
    let record = buf.wrapping_add(read);
    let payload_raw = buf
        .wrapping_add(read)
        .wrapping_add(PROTO_ARIES_RECORD_HEADER);
    let record_len = be_word(c, record.wrapping_add(PROTO_ARIES_RECORD_LEN));
    let payload_len = record_len.wrapping_sub(PROTO_ARIES_RECORD_HEADER);
    let payload_sx = sx(payload_len);
    let mut payload_ptr = sx(payload_raw);
    if (payload_sx as i64) > 0 {
        let end = sx(payload_raw.wrapping_add(payload_len));
        c.sb((end as u32).wrapping_sub(1), 0);
    } else {
        payload_ptr = sx(PROTO_ARIES_EMPTY_STRING);
    }
    if word0_ptr != 0 {
        let word = be_word(c, record.wrapping_add(PROTO_ARIES_RECORD_WORD0));
        c.sw(word0_ptr as u32, word as u64);
    }
    if word1_ptr != 0 {
        let word = be_word(c, record.wrapping_add(PROTO_ARIES_RECORD_WORD1));
        c.sw(word1_ptr as u32, word as u64);
    }
    if data_out != 0 {
        c.sw(data_out as u32, payload_ptr);
    }
    Ok(payload_sx)
}

/// `int32_t ProtoAriesPeek(ProtoAriesRefT* ref, uint32_t* word0, uint32_t* word1, char**
/// data)` (0x3f5a70): with a whole record in the receive buffer, look at the one at the read
/// offset without consuming it (payload length; the payload's last byte is NUL-terminated and
/// the outputs stored when non-null). Otherwise -1 and, unless a receive is pending, start the
/// next receive.
pub fn proto_aries_peek(
    c: &mut Cpu,
    ref_: u32,
    word0_ptr: u64,
    word1_ptr: u64,
    data_out: u64,
) -> R<u64> {
    with_frame(c, 0x40, |c, frame| {
        if has_record(c, ref_) {
            return peek_record(c, ref_, word0_ptr, word1_ptr, data_out);
        }
        let pending = c.lw(ref_.wrapping_add(PROTO_ARIES_RECV_PENDING));
        if pending != 0 || has_record(c, ref_) {
            return Ok(u64::MAX);
        }
        aries_request_receive(c, frame, ref_, PROTO_ARIES_PEEK_REQUEST)?;
        Ok(u64::MAX)
    })
}

/// `int32_t ProtoAriesRecv(ProtoAriesRefT* ref, uint32_t* word0, uint32_t* word1, char* buf,
/// int32_t len)` (0x3f5c38): peek at the next record; when present copy up to `len` payload
/// bytes into non-null `buf`, step the read cursor past the record and, once drained with no
/// receive pending, start the next receive. Returns the peek result (payload length or -1).
pub fn proto_aries_recv(
    c: &mut Cpu,
    ref_: u64,
    word0: u64,
    word1: u64,
    buf: u64,
    len: u64,
) -> R<u64> {
    with_frame(c, 0x60, |c, frame| {
        let ref_lo = ref_ as u32;
        let peek = call_regs(c, PROTO_ARIES_PEEK, &[ref_, word0, word1, 0])?;
        if (peek as i64) < 0 {
            return Ok(peek);
        }
        let mut copy_len = len;
        if (peek as i64) < (len as i64) {
            copy_len = peek;
        }
        if buf != 0 {
            let recv_buf = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_BUF));
            let read = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ));
            let src = sx(recv_buf
                .wrapping_add(read)
                .wrapping_add(PROTO_ARIES_RECORD_HEADER));
            call_regs(c, MEMCPY, &[buf, src, copy_len])?;
        }
        let read = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ));
        let new_read = read
            .wrapping_add(PROTO_ARIES_RECORD_HEADER)
            .wrapping_add(peek as u32);
        wr32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ), new_read);
        let read_now = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ));
        let fill_now = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_FILL));
        if !lt_sw(read_now, fill_now) {
            let pending = c.lw(ref_lo.wrapping_add(PROTO_ARIES_RECV_PENDING));
            if pending == 0 {
                let read = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_READ));
                let fill = rd32(c, ref_lo.wrapping_add(PROTO_ARIES_RECV_FILL));
                if !lt_sw(read, fill) {
                    aries_request_receive(c, frame, ref_lo, PROTO_ARIES_RECV_REQUEST)?;
                }
            }
        }
        Ok(peek)
    })
}

/// `uint32_t ProtoAriesTick(void)` (0x3f5d88): the network clock, `NetTick()`.
pub fn proto_aries_tick(c: &mut Cpu) -> R<u64> {
    with_frame(c, 0x10, |c, _frame| call_regs(c, NET_TICK, &[]))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_dirty_rpc_init_iop(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        DIRTY_RPC_INIT_IOP_ENTRY => {
            let _ = dirty_rpc_init_iop(c);
        }
        DIRTY_RPC_INIT_IOP_POLL => {
            let frame = c.g[SP][0] as u32;
            let _ = dirty_rpc_init_iop_resume(c, frame);
        }
        _ => c.jump_out(pc, DIRTY_RPC_INIT_IOP_ENTRY, DIRTY_RPC_INIT_IOP_END),
    }
}

fn a_dirty_rpc_sync_dcache(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dirty_rpc_sync_dcache(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_net_game_link_check_recv_buf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = net_game_link_check_recv_buf(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_dirty_rpc_wait_iop(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        DIRTY_RPC_WAIT_IOP_ENTRY => {
            let _ = dirty_rpc_wait_iop(c);
        }
        DIRTY_RPC_WAIT_IOP_POLL => {
            let frame = c.g[SP][0] as u32;
            let _ = dirty_rpc_wait_iop_resume(c, frame);
        }
        _ => c.jump_out(pc, DIRTY_RPC_WAIT_IOP_ENTRY, DIRTY_RPC_WAIT_IOP_END),
    }
}

fn a_dirty_rpc_is_started(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = dirty_rpc_is_started(c);
    done_u64(c, ra, Ok(v));
}

fn a_proto_aries_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_create(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_proto_aries_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_destroy(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_proto_aries_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_connect(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_proto_aries_unconnect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_unconnect(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_proto_aries_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_status(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_proto_aries_nop(c: &mut Cpu) {
    proto_aries_nop();
    c.pc = c.g[RA][0] as u32;
}

fn a_proto_aries_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_send(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_proto_aries_peek(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_peek(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_proto_aries_recv(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_recv(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_proto_aries_tick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = proto_aries_tick(c);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_4d68, a_dirty_rpc_init_iop, "DirtyRpc_InitIop"),
    (0x003f_4e80, a_dirty_rpc_sync_dcache, "DirtyRpc_SyncDCache"),
    (
        0x003f_4ea0,
        a_net_game_link_check_recv_buf,
        "NetGameLink_CheckRecvBuf",
    ),
    (0x003f_4f40, a_dirty_rpc_wait_iop, "DirtyRpc_WaitIop"),
    (0x003f_5470, a_dirty_rpc_is_started, "DirtyRpc_IsStarted"),
    (0x003f_5478, a_proto_aries_create, "ProtoAriesCreate"),
    (0x003f_55b8, a_proto_aries_destroy, "ProtoAriesDestroy"),
    (0x003f_5638, a_proto_aries_connect, "ProtoAriesConnect"),
    (0x003f_5738, a_proto_aries_unconnect, "ProtoAriesUnconnect"),
    (0x003f_57c8, a_proto_aries_status, "ProtoAriesStatus"),
    (0x003f_5908, a_proto_aries_nop, "ProtoAries_Nop"),
    (0x003f_5910, a_proto_aries_send, "ProtoAriesSend"),
    (0x003f_5a70, a_proto_aries_peek, "ProtoAriesPeek"),
    (0x003f_5c38, a_proto_aries_recv, "ProtoAriesRecv"),
    (0x003f_5d88, a_proto_aries_tick, "ProtoAriesTick"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x2740;
    const MAGIC: u32 = 0x5e21_0005;

    const CFG: u32 = DATA + 0x10000;
    const CFG_ALLOC_LO: u32 = 0x00;
    const CFG_FREE_LO: u32 = 0x08;
    const CFG_FLUSH_MODE: u32 = 0x10;
    const CFG_FLUSH_COUNT: u32 = 0x14;
    const CFG_PEEK_LO: u32 = 0x18;
    const CFG_TICK_LO: u32 = 0x20;
    const CFG_SYNC_LO: u32 = 0x28;
    const CFG_CREATE_HANDLE: u32 = 0x30;
    const CFG_SYNC_COUNT: u32 = 0x34;

    const JOURNAL: u32 = DATA + 0x10100;
    const RESULT: u32 = DATA + 0x10400;

    const J_CALL_ARGS: u32 = 0x00;
    const J_CALL_STACK: u32 = 0x40;
    const J_CALL_LIST: u32 = 0x58;
    const J_CALL_HEADER: u32 = 0x80;
    const J_INIT_ARGS: u32 = 0x90;
    const J_ALLOC_A0: u32 = 0xb0;
    const J_FREE_A0: u32 = 0xb8;
    const J_MEMSET: u32 = 0xc0;
    const J_MEMCPY: u32 = 0xe0;
    const J_SYNC: u32 = 0x100;
    const J_INVALID: u32 = 0x120;
    const J_FLUSH_COUNT: u32 = 0x130;
    const J_SIF: u32 = 0x138;
    const J_STRLEN: u32 = 0x170;
    const J_PEEK: u32 = 0x178;

    const SOCKET: u32 = DATA + 0x11000;
    const ADDRS_BLOCK: u32 = DATA + 0x11100;
    const RECV_BUF: u32 = DATA + 0x12000;
    const OUT: u32 = DATA + 0x14000;
    const PAYLOAD: u32 = DATA + 0x14100;
    const ALLOC_OBJ: u32 = DATA + 0x15000;
    const NET_BUF: u32 = DATA + 0x18000;
    const NET_OUT: u32 = DATA + 0x16000;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put_be(c: &mut Cpu, at: u32, v: u32) {
        for (i, b) in v.to_be_bytes().iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
    }

    fn put_words(c: &mut Cpu, at: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(at.wrapping_add(4 * i as u32), *w);
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $gen:ident, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated_fake!(fake_dirty_rpc_call, s14, f_003f4c68__generated, |c| {
        let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, reg) in regs.into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_CALL_ARGS + 8 * i as u32, v);
        }
        let sp = c.g[SP][0] as u32;
        let stack0 = c.lw(sp);
        let stack8 = c.lw(sp.wrapping_add(8));
        let stack1c = c.lw(sp.wrapping_add(0x1c));
        c.bus.write64(JOURNAL + J_CALL_STACK, stack0);
        c.bus.write64(JOURNAL + J_CALL_STACK + 8, stack8);
        c.bus.write64(JOURNAL + J_CALL_STACK + 16, stack1c);
        if c.g[A1][0] == 2 {
            let list = c.g[T0][0] as u32;
            for i in 0..5u32 {
                let word = c.bus.read32(list.wrapping_add(4 * i)) as u64;
                c.bus.write64(JOURNAL + J_CALL_LIST + 8 * i as u32, word);
            }
            let header = c.bus.read32(list.wrapping_add(4));
            for i in 0..3u32 {
                let word = c.bus.read32(header.wrapping_add(4 * i));
                c.bus.write32(JOURNAL + J_CALL_HEADER + 4 * i as u32, word);
            }
        }
        if c.g[A0][0] == PROTO_ARIES_CREATE_REQUEST as u64 {
            let obj = c.lw(sp.wrapping_add(8)) as u32;
            let handle = c.bus.read32(CFG + CFG_CREATE_HANDLE);
            c.sw(obj, handle as u64);
        }
        answer(c, 0);
    });

    gated_fake!(
        fake_dirty_rpc_init_request,
        s14,
        f_003f4c98__generated,
        |c| {
            for (i, reg) in [A0, A1, A2].into_iter().enumerate() {
                let v = c.g[reg][0];
                c.bus.write64(JOURNAL + J_INIT_ARGS + 8 * i as u32, v);
            }
            answer(c, 0);
        }
    );

    gated_fake!(fake_process_replies, s14, f_003f4a78__generated, |c| {
        let head = c.bus.read32(DIRTY_RPC_STATE + DIRTY_RPC_HEAD);
        c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_TAIL, head);
        answer(c, 0);
    });

    gated_fake!(fake_net_tick, s14, f_003f4de8__generated, |c| {
        let v = c.bus.read64(CFG + CFG_TICK_LO);
        answer(c, v);
    });

    gated_fake!(fake_proto_aries_peek, s14, f_003f5a70__generated, |c| {
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_PEEK + 8 * i as u32, v);
        }
        let v = c.bus.read64(CFG + CFG_PEEK_LO);
        answer(c, v);
    });

    gated_fake!(fake_net_rpc_alloc, s06, f_00256bb0__generated, |c| {
        let a0 = c.g[A0][0];
        c.bus.write64(JOURNAL + J_ALLOC_A0, a0);
        let v = c.bus.read64(CFG + CFG_ALLOC_LO);
        answer(c, v);
    });

    gated_fake!(fake_net_rpc_free, s06, f_00256bd8__generated, |c| {
        let a0 = c.g[A0][0];
        c.bus.write64(JOURNAL + J_FREE_A0, a0);
        let v = c.bus.read64(CFG + CFG_FREE_LO);
        answer(c, v);
    });

    gated_fake!(fake_memset, s15, f_00416210__generated, |c| {
        let regs = [A0, A1, A2];
        for (i, reg) in regs.into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_MEMSET + 8 * i as u32, v);
        }
        answer(c, c.g[A0][0]);
    });

    gated_fake!(fake_memcpy, s15, f_0041605c__generated, |c| {
        let regs = [A0, A1, A2];
        for (i, reg) in regs.into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_MEMCPY + 8 * i as u32, v);
        }
        answer(c, c.g[A0][0]);
    });

    gated_fake!(fake_sync_dcache, s15, f_00424698__generated, |c| {
        let count = c.bus.read32(CFG + CFG_SYNC_COUNT).wrapping_add(1);
        c.bus.write32(CFG + CFG_SYNC_COUNT, count);
        let slot = if count <= 1 { 0u32 } else { 0x10u32 };
        for (i, reg) in [A0, A1].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_SYNC + slot + 8 * i as u32, v);
        }
        let v = c.bus.read64(CFG + CFG_SYNC_LO);
        answer(c, v);
    });

    gated_fake!(fake_invalid_dcache, s15, f_004247d8__generated, |c| {
        for (i, reg) in [A0, A1].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_INVALID + 8 * i as u32, v);
        }
        answer(c, 0);
    });

    gated_fake!(fake_flush_cache, s15, f_00424020__generated, |c| {
        let count = c.bus.read32(CFG + CFG_FLUSH_COUNT).wrapping_add(1);
        c.bus.write32(CFG + CFG_FLUSH_COUNT, count);
        c.bus.write64(JOURNAL + J_FLUSH_COUNT, count as u64);
        let mode = c.bus.read32(CFG + CFG_FLUSH_MODE);
        if count == 1 && mode == 0 {
            c.bus.write8(DIRTY_RPC_STATE, 1);
        }
        if count == 2 {
            match mode {
                1 => c.bus.write8(DIRTY_RPC_STATE, 1),
                2 => c.cycles = c.cycles.wrapping_add(50_000_001),
                _ => {}
            }
        }
        answer(c, 0);
    });

    gated_fake!(fake_sif_send_cmd, s15, f_004261b0__generated, |c| {
        let regs = [A0, A1, A2, A3, T0, T1];
        for (i, reg) in regs.into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_SIF + 8 * i as u32, v);
        }
        answer(c, 0);
    });

    gated_fake!(fake_strlen, s15, f_00416810__generated, |c| {
        let a0 = c.g[A0][0];
        c.bus.write64(JOURNAL + J_STRLEN, a0);
        let mut at = c.g[A0][0] as u32;
        let mut n: u32 = 0;
        while n < 0x1000 && c.bus.read8(at) != 0 {
            n += 1;
            at = at.wrapping_add(1);
        }
        answer(c, n as u64);
    });

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4C68),
                fake_dirty_rpc_call,
                prev_cell(fake_dirty_rpc_call),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4C98),
                fake_dirty_rpc_init_request,
                prev_cell(fake_dirty_rpc_init_request),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4A78),
                fake_process_replies,
                prev_cell(fake_process_replies),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4DE8),
                fake_net_tick,
                prev_cell(fake_net_tick),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F5A70),
                fake_proto_aries_peek,
                prev_cell(fake_proto_aries_peek),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256BB0),
                fake_net_rpc_alloc,
                prev_cell(fake_net_rpc_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256BD8),
                fake_net_rpc_free,
                prev_cell(fake_net_rpc_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424698),
                fake_sync_dcache,
                prev_cell(fake_sync_dcache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004247D8),
                fake_invalid_dcache,
                prev_cell(fake_invalid_dcache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424020),
                fake_flush_cache,
                prev_cell(fake_flush_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004261B0),
                fake_sif_send_cmd,
                prev_cell(fake_sif_send_cmd),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    // --- Harness. ------------------------------------------------------------------------------

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x200 / 4u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        arm(c);
        fix(c, &mut r, seed);
    }

    fn run(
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
            &|c, seed| prepare(c, seed, entry, fix),
            fakes::kernel_map,
            &[],
        );
    }

    fn run_plain(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| prepare(c, seed, entry, fix));
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- DirtyRpc_SyncDCache. -----------------------------------------------------------------
    // Branches: 32-bit sum wrap/sign extension in a1, full 64-bit a0 forwarded, and the
    // callee's full 64-bit v0 left in place by the void body.

    pair!(
        old_sync_dcache,
        new_sync_dcache,
        ssx3_ee::s14::f_003f4e80__generated,
        a_dirty_rpc_sync_dcache
    );

    #[test]
    fn dirty_rpc_sync_dcache_boundary() {
        run_plain(
            old_sync_dcache,
            new_sync_dcache,
            0x003f_4e80,
            48,
            &|c, r, _seed| {
                let start = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let size = r.next_u32();
                let a1_full = ((r.next_u32() as u64) << 32) | size as u64;
                let ret = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.bus.write64(CFG + CFG_SYNC_LO, ret);
                c.g[A0][0] = start;
                c.g[A1][0] = a1_full;
            },
        );
    }

    // --- DirtyRpc_InitIop. --------------------------------------------------------------------
    // Branches: no pending reply (head == tail, no ProcessReplies call) and pending replies
    // (head != tail, one ProcessReplies poll that advances the tail to the head); client table
    // addresses including a sign-extended high-bit one; the stack request word at frame+0x1c.

    pair!(
        old_init_iop,
        new_init_iop,
        ssx3_ee::s14::f_003f4d68__generated,
        a_dirty_rpc_init_iop
    );

    #[test]
    fn dirty_rpc_init_iop_boundary() {
        run(
            old_init_iop,
            new_init_iop,
            0x003f_4d68,
            120,
            &|c, r, seed| {
                let head = (r.next_u32() % 8) as u32;
                let pending = seed % 2 == 1;
                let tail = if pending {
                    head.wrapping_sub(1) % 8
                } else {
                    head
                };
                let clients = if seed % 5 == 0 {
                    0x8051_0000
                } else {
                    r.next_u32() & !0xf
                };
                let end = clients.wrapping_add(4 + (seed % 5) * 16);
                c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_HEAD, head);
                c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_TAIL, tail);
                c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_CLIENTS, clients);
                c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_CLIENTS_END, end);
            },
        );
    }

    // --- NetGameLink_CheckRecvBuf. ------------------------------------------------------------
    // Branches: no next record, negative length, length above 0x8000, misplaced next record,
    // next record not linked back, sequence mismatch, valid record with/without a length output
    // (including a nonzero upper word on the output pointer) and length values 0, 1, 0x7ff1,
    // 0x8000 with cached/uncached/mixed alias segments.

    pair!(
        old_check_recv_buf,
        new_check_recv_buf,
        ssx3_ee::s14::f_003f4ea0__generated,
        a_net_game_link_check_recv_buf
    );

    #[test]
    fn net_game_link_check_recv_buf_boundary() {
        run(
            old_check_recv_buf,
            new_check_recv_buf,
            0x003f_4ea0,
            96,
            &|c, r, seed| {
                let arm = seed % 8;
                let digit = (seed / 32 % 3) as usize;
                let segment = [0u32, 0x2000_0000, 0x3000_0000][digit];
                let link = |p: u32| p | [0x2000_0000u32, 0, 0x3000_0000][digit];
                let buf = NET_BUF;
                let out = NET_OUT;
                fill(c, r, out, 1);
                let len: u32 = match arm {
                    1 => 0x8000_0000 | seed,
                    2 => 0x8001 + seed,
                    _ => [0, 1, 0x7ff1, 0x8000][(seed / 8 % 4) as usize],
                };
                let seq = r.next_u32();
                match arm {
                    0 => {
                        let w = r.next_u32();
                        put_words(c, buf, &[0, w, seq, len]);
                    }
                    1 | 2 => {
                        let w = r.next_u32();
                        put_words(c, buf, &[link(buf + 0x40), w, seq, len]);
                    }
                    _ => {
                        let rounded = len.wrapping_add(0xf) & 0x7fff_fff0;
                        let next = buf + 0x10 + rounded;
                        let at = if arm == 3 { next + 0x10 } else { next };
                        let w = r.next_u32();
                        put_words(c, buf, &[link(at), w, seq, len]);
                        fill(c, r, next, 4);
                        let back = if arm == 4 { buf + 0x20 } else { buf };
                        let next_seq = if arm == 5 { seq ^ 1 } else { seq };
                        let w2 = r.next_u32();
                        put_words(c, next, &[link(back), w2, next_seq]);
                    }
                }
                let high = (r.next_u32() as u64) << 32;
                let len_ptr = if arm == 6 {
                    0
                } else if seed / 16 % 2 == 0 {
                    sx(out)
                } else {
                    high | out as u64
                };
                c.g[A0][0] = high | segment as u64 | buf as u64;
                c.g[A1][0] = len_ptr;
            },
        );
    }

    // --- DirtyRpc_WaitIop. --------------------------------------------------------------------
    // Branches: answered at the first flush (mode 0), answered at the first poll's flush
    // (mode 1), and timed out after the first poll's flush moves the clock past 50M ticks
    // (mode 2); packet size byte, stack pointer word and the full boot packet reply store;
    // sceSifSendCmd's a0-a3/t0-t1 lanes.

    pair!(
        old_wait_iop,
        new_wait_iop,
        ssx3_ee::s14::f_003f4f40__generated,
        a_dirty_rpc_wait_iop
    );

    #[test]
    fn dirty_rpc_wait_iop_boundary() {
        run(
            old_wait_iop,
            new_wait_iop,
            0x003f_4f40,
            120,
            &|c, r, seed| {
                let mode = seed % 3;
                c.bus.write32(CFG + CFG_FLUSH_MODE, mode);
                c.bus.write32(CFG + CFG_FLUSH_COUNT, 0);
                fill(c, r, DIRTY_RPC_STATE, 0x20 / 4);
                fill(c, r, DIRTY_RPC_BOOT_CMD, 0x40 / 4);
                let size = (seed / 3 % 0x70) as u8;
                c.bus.write8(DIRTY_RPC_BOOT_CMD, size);
            },
        );
    }

    // --- DirtyRpc_IsStarted. ------------------------------------------------------------------
    // Leaf: zero, positive and sign-extended flag words at gp+0x1ac0 (full 64-bit v0 compared).

    pair!(
        old_is_started,
        new_is_started,
        ssx3_ee::s14::f_003f5470__generated,
        a_dirty_rpc_is_started
    );

    #[test]
    fn dirty_rpc_is_started_boundary() {
        fakes::boundary_mapped(
            old_is_started,
            new_is_started,
            32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f5470, 0);
                c.pc = 0x003f_5470;
                c.bus.write64(RESULT, 0);
                arm(c);
                let flag = match seed % 4 {
                    0 => 0,
                    1 => 0x7fff_ffff,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(GAME_GP + DIRTY_RPC_STARTED_GP, flag);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ProtoAriesCreate. -------------------------------------------------------------------
    // Branches: allocation failure (returns 0), handle 0 (frees the object, returns 0), success
    // and success with a nonzero upper word in the returned pointer (full 64-bit lanes forwarded
    // to memset/cache/free, journaled by the fakes); all eight clamp cases (below/at/inside/at
    // maximum/above/high-word above/negative/one below, plus 0x1001); both object placements.

    const CREATE_SIZES: [(u64, u32); 8] = [
        (0x800, 0x1000),
        (0xffff_ffff_ffff_f000, 0x1000),
        (0x1801, 0x1801),
        (0x2000, 0x2000),
        (0x2001, 0x2000),
        (0x0000_0001_0000_1000, 0x2000),
        (0xfff, 0x1000),
        (0x1001, 0x1001),
    ];

    pair!(
        old_create,
        new_create,
        ssx3_ee::s14::f_003f5478__generated,
        a_proto_aries_create
    );

    #[test]
    fn proto_aries_create_boundary() {
        run(old_create, new_create, 0x003f_5478, 64, &|c, r, seed| {
            let outcome = (seed / 8) % 4;
            let obj = ALLOC_OBJ + 0x28 * ((seed / 32) % 2);
            let span = 0x40 + PROTO_ARIES_OBJECT_SIZE + 0x2000 + 0x40;
            fill(c, r, obj - 0x40, span / 4);
            let high = if outcome == 3 || (outcome == 1 && (seed / 32) % 2 == 1) {
                0x1234_5678_0000_0000u64
            } else {
                0
            };
            let full_obj = high | obj as u64;
            let alloc = if outcome == 0 { 0 } else { full_obj };
            c.bus.write64(CFG + CFG_ALLOC_LO, alloc);
            let handle = if outcome == 1 { 0 } else { r.next_u32() | 1 };
            c.bus.write32(CFG + CFG_CREATE_HANDLE, handle);
            let free_ret = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.bus.write64(CFG + CFG_FREE_LO, free_ret);
            let sync_ret = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.bus.write64(CFG + CFG_SYNC_LO, sync_ret);
            let (size_arg, _) = CREATE_SIZES[(seed % 8) as usize];
            c.g[A0][0] = size_arg;
        });
    }

    // --- ProtoAriesDestroy. -------------------------------------------------------------------
    // Branches: full 64-bit ref pointer (plain/sign-extended/high-junk) forwarded to the free
    // fake, handle word (positive/sign-extended/random) forwarded in a2, and the last callee's
    // full 64-bit v0 left by the void body.

    pair!(
        old_destroy,
        new_destroy,
        ssx3_ee::s14::f_003f55b8__generated,
        a_proto_aries_destroy
    );

    #[test]
    fn proto_aries_destroy_boundary() {
        run(old_destroy, new_destroy, 0x003f_55b8, 48, &|c, r, seed| {
            fill(c, r, SOCKET, 0x40 / 4);
            let handle = match seed % 4 {
                0 => 0,
                1 => 0x7fff_ffff,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, SOCKET + PROTO_ARIES_HANDLE, handle);
            let free_ret = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.bus.write64(CFG + CFG_FREE_LO, free_ret);
            let ref_full = match seed % 3 {
                0 => 0x1234_5678_0000_0000u64 | SOCKET as u64,
                1 => 0xffff_ffff_0000_0000u64 | SOCKET as u64,
                _ => sx(SOCKET),
            };
            c.g[A0][0] = ref_full;
        });
    }

    // --- ProtoAriesConnect. -------------------------------------------------------------------
    // Branches: family already set (returns -1, no calls) and zero (sets AF_INET and the
    // big-endian port/address bytes, clears the rest of the peer block, syncs the block and
    // sends 'conn' with t0=addrs, t1=0x10); port/address junk upper halves; high-junk ref.

    pair!(
        old_connect,
        new_connect,
        ssx3_ee::s14::f_003f5638__generated,
        a_proto_aries_connect
    );

    #[test]
    fn proto_aries_connect_boundary() {
        run(old_connect, new_connect, 0x003f_5638, 64, &|c, r, seed| {
            fill(c, r, SOCKET, 0x40 / 4);
            fill(c, r, ADDRS_BLOCK, 0x40 / 4);
            put32(c, SOCKET + PROTO_ARIES_ADDRS, ADDRS_BLOCK);
            let family = if seed % 2 == 0 {
                0u16
            } else {
                (r.next_u32() as u16) | 1
            };
            c.bus.write16(
                ADDRS_BLOCK + PROTO_ARIES_PEER + PROTO_ARIES_ADDR_FAMILY,
                family,
            );
            let addr_full = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let port_full = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let sync_ret = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.bus.write64(CFG + CFG_SYNC_LO, sync_ret);
            c.g[A0][0] = if seed % 3 == 0 {
                0x1234_5678_0000_0000u64 | SOCKET as u64
            } else {
                sx(SOCKET)
            };
            c.g[A1][0] = addr_full;
            c.g[A2][0] = port_full;
        });
    }

    // --- ProtoAriesUnconnect. ----------------------------------------------------------------
    // Branches: request/handle/memset arguments (t0..t3 zero, full handle sign extension),
    // fill word cleared, returns 0.

    pair!(
        old_unconnect,
        new_unconnect,
        ssx3_ee::s14::f_003f5738__generated,
        a_proto_aries_unconnect
    );

    #[test]
    fn proto_aries_unconnect_boundary() {
        run(
            old_unconnect,
            new_unconnect,
            0x003f_5738,
            48,
            &|c, r, seed| {
                fill(c, r, SOCKET, 0x40 / 4);
                fill(c, r, ADDRS_BLOCK, 0x10 / 4);
                put32(c, SOCKET + PROTO_ARIES_ADDRS, ADDRS_BLOCK);
                let handle = match seed % 3 {
                    0 => 0x7fff_ffff,
                    1 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, SOCKET + PROTO_ARIES_HANDLE, handle);
                put32(c, SOCKET + PROTO_ARIES_RECV_FILL, r.next_u32());
                c.g[A0][0] = if seed % 2 == 0 {
                    sx(SOCKET)
                } else {
                    ((r.next_u32() as u64) << 32) | SOCKET as u64
                };
            },
        );
    }

    // --- ProtoAriesStatus. --------------------------------------------------------------------
    // Branches: all five selectors ('port', 'addr', 'ladr', 'lprt', 'ibuf'), an unknown code, a
    // low-word match with a nonzero upper select word, and a negative select word; sign-extended
    // port/address results, sign-extended handle in a2, addrs in t2, 0x20 in t3, stack words 1/0.

    pair!(
        old_status,
        new_status,
        ssx3_ee::s14::f_003f57c8__generated,
        a_proto_aries_status
    );

    #[test]
    fn proto_aries_status_boundary() {
        run(old_status, new_status, 0x003f_57c8, 112, &|c, r, seed| {
            fill(c, r, SOCKET, 0x40 / 4);
            fill(c, r, ADDRS_BLOCK, 0x40 / 4);
            put32(c, SOCKET + PROTO_ARIES_ADDRS, ADDRS_BLOCK);
            let handle = if seed % 5 == 0 {
                0x8000_0000 | r.next_u32()
            } else {
                r.next_u32()
            };
            put32(c, SOCKET + PROTO_ARIES_HANDLE, handle);
            let fill_word = match seed % 6 {
                0 => 0,
                1 => 0x7fff_ffff,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, SOCKET + PROTO_ARIES_RECV_FILL, fill_word);
            let select = match seed % 8 {
                0 => PROTO_ARIES_SEL_PORT as u64,
                1 => PROTO_ARIES_SEL_ADDR as u64,
                2 => PROTO_ARIES_SEL_LOCAL_ADDR as u64,
                3 => PROTO_ARIES_SEL_LOCAL_PORT as u64,
                4 => PROTO_ARIES_SEL_INPUT as u64,
                5 => 0x7a7a_7a7a,
                6 => (1u64 << 32) | PROTO_ARIES_SEL_PORT as u64,
                _ => 0xffff_ffff_706f_7274u64,
            };
            c.g[A0][0] = sx(SOCKET);
            c.g[A1][0] = select;
        });
    }

    // --- ProtoAries_Nop. ---------------------------------------------------------------------
    // Leaf: touches no guest memory and leaves the incoming registers (including v0) intact.

    pair!(
        old_nop,
        new_nop,
        ssx3_ee::s14::f_003f5908__generated,
        a_proto_aries_nop
    );

    #[test]
    fn proto_aries_nop_boundary() {
        fakes::boundary_mapped(
            old_nop,
            new_nop,
            16,
            &|c, seed| {
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f5908, 0);
                c.pc = 0x003f_5908;
                c.bus.write64(RESULT, 0);
                arm(c);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ProtoAriesSend. ---------------------------------------------------------------------
    // Branches: given length, negative 64-bit length (strlen + 1 payload), 0x8000_0000
    // zero-extended (nonnegative in 64 bits); string lengths 0/5/10/15; full high words on ref,
    // word0, word1 and data; all four header fields and the two-entry send list compared through
    // the DirtyRpc_Call fake's journal.

    pair!(
        old_send,
        new_send,
        ssx3_ee::s14::f_003f5910__generated,
        a_proto_aries_send
    );

    #[test]
    fn proto_aries_send_boundary() {
        run(old_send, new_send, 0x003f_5910, 72, &|c, r, seed| {
            fill(c, r, SOCKET, 0x40 / 4);
            let handle = match seed % 4 {
                0 => 0,
                1 => 0x7fff_ffff,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, SOCKET + PROTO_ARIES_HANDLE, handle);
            for i in 0..0x40u32 {
                c.bus.write8(PAYLOAD + i, 0x41 + (i % 0x20) as u8);
            }
            let slen = 5 * ((seed / 12) % 4) as u32;
            c.bus.write8(PAYLOAD + slen, 0);
            let len = match seed % 3 {
                0 => (r.next_u32() % 0x31) as u64,
                1 => sx(r.next_u32() | 0x8000_0000),
                _ => 0x8000_0000u64,
            };
            let ref_full = if seed % 2 == 0 {
                sx(SOCKET)
            } else {
                ((r.next_u32() as u64) << 32) | SOCKET as u64
            };
            let word0 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let word1 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let data = if seed % 5 == 0 {
                ((r.next_u32() as u64) << 32) | PAYLOAD as u64
            } else {
                PAYLOAD as u64
            };
            c.g[A0][0] = ref_full;
            c.g[A1][0] = word0;
            c.g[A2][0] = word1;
            c.g[A3][0] = data;
            c.g[T0][0] = len;
        });
    }

    // --- ProtoAriesPeek. ---------------------------------------------------------------------
    // Branches: unread record with payload > 0 (NUL-terminated), exactly the header (empty
    // payload), shorter than the header (negative result) and up to the last received byte; each of
    // the three output pointers null/non-null (with high junk); no record with pending receive
    // (returns -1, no calls); no record and no pending receive, either rewinding a positive fill
    // (InvalidDCache + new receive) or skipping the rewind for a zero/negative fill; both read
    // > fill variants.

    pair!(
        old_peek,
        new_peek,
        ssx3_ee::s14::f_003f5a70__generated,
        a_proto_aries_peek
    );

    #[test]
    fn proto_aries_peek_boundary() {
        run(old_peek, new_peek, 0x003f_5a70, 128, &|c, r, seed| {
            let state = seed % 4;
            fill(c, r, SOCKET, 0x40 / 4);
            fill(c, r, ADDRS_BLOCK, 0x10 / 4);
            fill(c, r, RECV_BUF, 0x100 / 4);
            fill(c, r, OUT, 4);
            put32(c, SOCKET + PROTO_ARIES_HANDLE, r.next_u32());
            put32(c, SOCKET + PROTO_ARIES_ADDRS, ADDRS_BLOCK);
            put32(c, SOCKET + PROTO_ARIES_RECV_SIZE, 0x1000);
            put32(c, SOCKET + PROTO_ARIES_RECV_BUF, RECV_BUF);
            let outs = (seed / 16) % 8;
            let high = (r.next_u32() as u64) << 32;
            c.g[A1][0] = if outs & 1 != 0 { high | OUT as u64 } else { 0 };
            c.g[A2][0] = if outs & 2 != 0 {
                high | (OUT + 4) as u64
            } else {
                0
            };
            c.g[A3][0] = if outs & 4 != 0 {
                high | (OUT + 8) as u64
            } else {
                0
            };
            let (read, filled, pending) = match state {
                0 => {
                    let read = (r.next_u32() % 8) * 0x10;
                    let len = match (seed / 4) % 4 {
                        0 => PROTO_ARIES_RECORD_HEADER + 1 + (r.next_u32() % 0x20),
                        1 => PROTO_ARIES_RECORD_HEADER,
                        2 => 5,
                        _ => 0x100,
                    };
                    put_be(c, RECV_BUF + read + PROTO_ARIES_RECORD_LEN, len);
                    (read, read + 0x100, r.next_u32())
                }
                1 => (0x40, 0x40 - 4 * ((seed / 8) % 2), r.next_u32() | 1),
                2 => (0x40 + 0x10 * ((seed / 8) % 2), 0x40, 0),
                _ => (0x10, if (seed / 8) % 2 == 0 { 0 } else { 0xffff_ffe0 }, 0),
            };
            put32(c, SOCKET + PROTO_ARIES_RECV_READ, read);
            put32(c, SOCKET + PROTO_ARIES_RECV_FILL, filled);
            put32(c, SOCKET + PROTO_ARIES_RECV_PENDING, pending);
            c.g[A0][0] = high | SOCKET as u64;
        });
    }

    /// A record that ends past the received data is absent: the rest is dropped, and the next
    /// receive starts. Nothing is written past the data.
    #[test]
    fn proto_aries_peek_ignores_a_record_without_its_end() {
        const READ: u32 = 0x20;
        const OLD: u32 = 0x5a5a_5a5a;
        // The received bytes, the record's length, and whether it is whole.
        let cases = [
            (0x40, 0x40, true),
            (0x40, 0x41, false),
            (0x40, 0x1000, false),
            (0x40, 0x7fff_ffff, false),
            (0x40, 0xffff_fff0, false),
            (0x0c, 0x0c, true),
            (0x0b, 0x05, false),
            (0x01, 0x01, false),
        ];
        for (left, len, whole) in cases {
            for pending in [0, 1] {
                let mut c = crate::difftest::fresh();
                prepare(&mut c, 0, 0x003f_5a70, &|c, _, _| {
                    (0..0x80).for_each(|n| put32(c, RECV_BUF + 4 * n, OLD));
                    (0..3).for_each(|n| put32(c, OUT + 4 * n, OLD));
                    put_be(c, RECV_BUF + READ + PROTO_ARIES_RECORD_WORD0, 0x6175_7468);
                    put_be(c, RECV_BUF + READ + PROTO_ARIES_RECORD_LEN, len);
                    put32(c, SOCKET + PROTO_ARIES_RECV_SIZE, 0x1000);
                    put32(c, SOCKET + PROTO_ARIES_RECV_BUF, RECV_BUF);
                    put32(c, SOCKET + PROTO_ARIES_RECV_READ, READ);
                    put32(c, SOCKET + PROTO_ARIES_RECV_FILL, READ + left);
                    put32(c, SOCKET + PROTO_ARIES_RECV_PENDING, pending);
                    for (n, r) in (0..).zip([A1, A2, A3]) {
                        c.g[r][0] = sx(OUT + 4 * n);
                    }
                    c.g[A0][0] = sx(SOCKET);
                });
                let end = RECV_BUF + READ + left;
                let behind = |c: &mut Cpu| -> Vec<_> {
                    (end..RECV_BUF + 0x200).map(|at| c.bus.read8(at)).collect()
                };
                let before = behind(&mut c);
                a_proto_aries_peek(&mut c);
                assert_eq!(behind(&mut c), before);
                let size = if whole {
                    u64::from(len - 0xc)
                } else {
                    u64::MAX
                };
                assert_eq!(c.g[V0][0], size, "{left:#x} {len:#x}");
                assert_eq!(c.bus.read32(OUT), if whole { 0x6175_7468 } else { OLD });
                assert_eq!(c.bus.read32(OUT + 8) == OLD, !whole);
                // Dropped, unless a receive is on its way already.
                let starts = !whole && pending == 0;
                let words = [PROTO_ARIES_RECV_READ, PROTO_ARIES_RECV_FILL];
                let words = words.map(|word| c.bus.read32(SOCKET + word));
                assert_eq!(words, if starts { [0; 2] } else { [READ, READ + left] });
                let now = c.bus.read32(SOCKET + PROTO_ARIES_RECV_PENDING);
                assert_eq!(now, u32::from(starts || pending == 1));
            }
        }
    }

    // --- ProtoAriesRecv. ---------------------------------------------------------------------
    // Branches: negative peek result (returned immediately, no copy/cursor move); positive/zero
    // payload; copy length clamped by positive len, equal, len smaller, zero payload, negative
    // 64-bit len and noncanonical-high len; discard (null buf) vs copy with plain/high-junk buf;
    // after consuming: more unread, pending receive, drained (rewind+new receive), drained with
    // negative fill (new receive without rewind); full 64-bit ref/word outputs forwarded to Peek.

    pair!(
        old_recv,
        new_recv,
        ssx3_ee::s14::f_003f5c38__generated,
        a_proto_aries_recv
    );

    #[test]
    fn proto_aries_recv_boundary() {
        run(old_recv, new_recv, 0x003f_5c38, 256, &|c, r, seed| {
            fill(c, r, SOCKET, 0x40 / 4);
            fill(c, r, RECV_BUF, 0x40 / 4);
            put32(c, SOCKET + PROTO_ARIES_HANDLE, r.next_u32());
            put32(c, SOCKET + PROTO_ARIES_ADDRS, ADDRS_BLOCK);
            put32(c, SOCKET + PROTO_ARIES_RECV_SIZE, 0x1000);
            put32(c, SOCKET + PROTO_ARIES_RECV_BUF, RECV_BUF);
            let shape = seed % 4;
            let k = seed / 4;
            let (peek, len) = match shape {
                0 => {
                    let (base_peek, base_len) = match k % 4 {
                        0 => (0x15u64, 0x12u64),
                        1 => (0x15, 0x15),
                        2 => (0x15, 0x40),
                        _ => (0, 4),
                    };
                    let extra = (k / 32) % 2;
                    let len = if extra == 0 {
                        base_len
                    } else if (k % 4) < 3 {
                        if (k % 4) % 2 == 0 {
                            0xffff_ffff_ffff_ffefu64
                        } else {
                            0x0000_0001_0000_0000u64
                        }
                    } else {
                        base_len
                    };
                    (base_peek, len)
                }
                1 => {
                    let v = [
                        u64::MAX,
                        (-7i64) as u64,
                        0xffff_ffff_ffff_f000,
                        0xffff_ffff_8000_0000,
                    ][(k % 4) as usize];
                    (v, ((k / 4) % 4) as u64 * 0x10)
                }
                2 => (0x15, 0xffff_ffff_ffff_ffefu64 | (k % 4) as u64),
                _ => (0, 0xffff_ffff_0000_0000u64),
            };
            let after = (k / 4) % 4;
            let discard = (k / 16) % 2 == 1;
            let read = 0x20 + ((k % 2) as u32) * 0x10;
            let (fill, pending) = if (peek as i64) < 0 {
                (read + 0x100, r.next_u32())
            } else {
                let new_read = read
                    .wrapping_add(PROTO_ARIES_RECORD_HEADER)
                    .wrapping_add(peek as u32);
                match after {
                    0 => (new_read.wrapping_add(0x10), r.next_u32()),
                    1 => (new_read, r.next_u32() | 1),
                    2 => (new_read, 0),
                    _ => (0xffff_fffc, 0),
                }
            };
            put32(c, SOCKET + PROTO_ARIES_RECV_READ, read);
            put32(c, SOCKET + PROTO_ARIES_RECV_FILL, fill);
            put32(c, SOCKET + PROTO_ARIES_RECV_PENDING, pending);
            c.bus.write64(CFG + CFG_PEEK_LO, peek);
            let w0 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let w1 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let buf = if discard {
                0
            } else if seed / 2 % 2 == 0 {
                sx(PAYLOAD)
            } else {
                0xdead_beef_0000_0000u64 | PAYLOAD as u64
            };
            let ref_full = if seed % 3 == 0 {
                0x1234_5678_0000_0000u64 | SOCKET as u64
            } else {
                sx(SOCKET)
            };
            c.g[A0][0] = ref_full;
            c.g[A1][0] = w0;
            c.g[A2][0] = w1;
            c.g[A3][0] = buf;
            c.g[T0][0] = len;
        });
    }

    // --- ProtoAriesTick. ---------------------------------------------------------------------
    // Branches: none (tail wrapper); the fake answers with a configurable full 64-bit clock and
    // the returned v0 is compared whole.

    pair!(
        old_tick,
        new_tick,
        ssx3_ee::s14::f_003f5d88__generated,
        a_proto_aries_tick
    );

    #[test]
    fn proto_aries_tick_boundary() {
        run(old_tick, new_tick, 0x003f_5d88, 32, &|c, r, _seed| {
            let ret = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.bus.write64(CFG + CFG_TICK_LO, ret);
        });
    }

    /// A round moves the clock to the event or a scanline and leaves the delivery to the loop's
    /// own check, at the poll address.
    #[test]
    fn init_iop_loop_leaves_events_to_its_own_check() {
        use crate::waits::testing::{watch, LINE, NEVER};
        for (every, events, passed) in [
            (0, vec![(0, DIRTY_RPC_INIT_IOP_POLL)], 1),
            (10_000, vec![], 10_000),
            (NEVER, vec![], LINE),
        ] {
            let mut c = crate::difftest::fresh();
            arm(&mut c);
            c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_HEAD, 3);
            c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_TAIL, 2);
            let frame = c.g[SP][0] as u32 - 0x40;
            let w = watch(
                &mut c,
                every,
                |_, _| {},
                |c| {
                    assert!(init_iop_loop(c, frame, false).is_ok());
                },
            );
            assert_eq!((w.events, w.end.0), (events, passed), "due in {every}");
        }
    }

    /// An event takes the whole 50,000,000 cycles and the replies are still open: the machine halts
    /// before any more time passes or replies are processed.
    #[test]
    fn init_iop_loop_halts_when_no_reply_arrives() {
        use crate::waits::testing::watch;
        let mut c = crate::difftest::fresh();
        arm(&mut c);
        c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_HEAD, 3);
        c.bus.write32(DIRTY_RPC_STATE + DIRTY_RPC_TAIL, 2);
        let frame = c.g[SP][0] as u32 - 0x40;
        let w = watch(
            &mut c,
            0,
            |c, _| c.cycles += 50_000_000,
            |c| {
                assert!(init_iop_loop(c, frame, false).is_err());
            },
        );
        assert_eq!(w.events, [(0, DIRTY_RPC_INIT_IOP_POLL)]);
        let what = "DirtyRpc_InitIop: replies never arrived";
        assert_eq!(w.halts, [(50_000_000, 0x003f_4d68, what.into())]);
        assert_eq!(w.end.0, 50_000_000);
        // The fake that processes replies would have closed the queue.
        assert_eq!(c.bus.read32(DIRTY_RPC_STATE + DIRTY_RPC_TAIL), 2);
    }

    /// The reply comes with the second event, or never: then the wait gives up with 0 after the
    /// first round past 50,000,000 cycles.
    #[test]
    fn wait_iop_loop_stops_at_each_event() {
        use crate::waits::testing::{watch, LINE, NEVER};
        let start = || {
            let mut c = crate::difftest::fresh();
            arm(&mut c);
            c.bus.write32(CFG + CFG_FLUSH_MODE, 3);
            c.bus.write32(CFG + CFG_FLUSH_COUNT, 0);
            c.bus.write8(DIRTY_RPC_STATE + DIRTY_RPC_BOOT_REPLY, 0);
            c
        };
        let wait = |c: &mut Cpu| {
            let (frame, from) = (c.g[SP][0] as u32 - 0x50, c.cycles as u32);
            assert!(wait_iop_loop(c, frame, from, 1, 0, false).is_ok());
        };
        let reply = |c: &mut Cpu, n: usize| {
            c.bus
                .write8(DIRTY_RPC_STATE + DIRTY_RPC_BOOT_REPLY, (n == 2) as u8)
        };
        let mut c = start();
        let w = watch(&mut c, 40_000, reply, wait);
        assert_eq!(
            w.events,
            [
                (40_000, DIRTY_RPC_WAIT_IOP_POLL),
                (80_000, DIRTY_RPC_WAIT_IOP_POLL)
            ]
        );
        assert_eq!((w.end.0, c.g[V0][0]), (80_000 + LINE, 1));
        let mut c = start();
        let w = watch(&mut c, NEVER, reply, wait);
        assert_eq!((w.halts.len(), w.end.0, c.g[V0][0]), (0, 2673 * LINE, 0));
    }
}
