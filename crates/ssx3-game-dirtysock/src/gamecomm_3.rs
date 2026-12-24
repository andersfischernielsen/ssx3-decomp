//! `gamecomm_3` (dirtysock, the in-race online game link), native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-gamecomm-3`): the write-queue flush, the packet
//! allocation/free pair, the async bulk read/write state, the latency calculation, the server
//! ping, the setup handshake, the peer-ready wait, the pause command, the idle-kick timer and
//! the race-start/countdown hooks.
//!
//! `cGameComm` stays in guest RAM at its real address and layout (`0x5f0` bytes), accessed
//! through the named field offsets below. Calls to every other function stay `call4` calls by
//! address (same-unit calls included) so the call logs match the generated bodies' argument
//! lanes and whole 64-bit results.
//!
//! Floats: `cGameComm_GetInputDelay` performs the PS2 `cvt.s.w`, `mul.s` and `add.s` sequence
//! through `FpuF32`; no other function on this list does floating-point arithmetic.
//!
//! Resumable dispatcher loops: `cGameComm_RecvBulkData` (head `0x258218`),
//! `cGameComm_ExchangeSetupData` (head `0x2585c0`) and `cGameComm_WaitForPeerReady` (head
//! `0x258720`) keep the old frame layout and callee-saved register interface for the event
//! unwind/resume points (their adapters accept the old loop-head PCs). `cGameComm_FlushSendQueue`
//! is a structured loop (`deliver_event_here` at `0x257df8`).
//!
//! Held out of `TYPED` under Rule 4 (the old register-level bodies stay in `ssx3-game`):
//! - `cGameComm_SendPacket` (0x00257e98): its private `0x140`-byte frame holds the 4-byte packet
//!   header + payload at `sp+0`; legacy `EA_Mem_Copy` (0x003e6574) writes the payload bytes at
//!   `sp+4`, and that private buffer is then passed across calls to legacy
//!   `cCommSystem_ChannelSend` (0x00255e00) or (after `cGameComm_AllocPacket`) to a second legacy
//!   `EA_Mem_Copy` (0x003e6574). The exact frontier is `SendPacket`'s stack buffer
//!   `sp+0..sp+4+len` (the header sb/sh/sb at `sp`, the first `EA_Mem_Copy` payload at `sp+4`,
//!   and the later `ChannelSend`/`EA_Mem_Copy` reads of `sp`).
//! - `cGameComm_ProcessControlPackets` (0x00257f98): legacy `cGameComm_PopPacket` (0x00257bd8)
//!   fills the private 12-byte command record at `sp+0`, whose type byte `sp+0` selects the
//!   dispatch and whose `AITick`/`CheckSum` at `sp+4`/`sp+8` are read back by the typed body
//!   (case 4 writes them to `mCheckSumReceived`/`mAITick[1]`/`mCheckSumBuffer`). The exact
//!   frontier is `ProcessControlPackets`'s stack record `sp+0..sp+0xc` (the `PopPacket` call and
//!   the case 0..5 reads of it).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from the
//! resumable frames and the 12-byte command buffer lent to the single `SendPacket` call in
//! `SendPauseState`/`WaitForPeerReady`), event back-edge delivery in the 60 Hz boundary fixtures
//! (native code charges no cycles), and stale argument registers for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const C_COMM_SYSTEM_CHANNEL_LATENCY: u32 = 0x0025_5d88;
const C_COMM_SYSTEM_CHANNEL_SEND: u32 = 0x0025_5e00;
const C_GAME_COMM_UPDATE: u32 = 0x0025_70d8;
const C_GAME_COMM_LATCH_RESULT_FLAGS: u32 = 0x0025_7678;
const C_GAME_COMM_END_SESSION: u32 = 0x0025_78f8;
const C_GAME_COMM_POP_PACKET: u32 = 0x0025_7bd8;
const C_GAME_COMM_SEND_PACKET: u32 = 0x0025_7e98;
const C_GAME_COMM_FREE_PACKET: u32 = 0x0025_81b8;
const C_GAME_COMM_SET_TIMEOUT_TIMER: u32 = 0x0025_8870;
const C_GAME_COMM_UPDATE_IDLE_KICK_TIMER: u32 = 0x0025_88a8;
const GAME_RAND_SEED: u32 = 0x0023_7cb0;

const BE_GET_PLAYER_CTRL: u32 = 0x0014_7318;
const BE_SET_PLAYER_CTRL: u32 = 0x0014_72c8;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_SYNC_DATA: u32 = 0x0014_e2c8;
const BE_SET_SYNC_DATA: u32 = 0x0014_e5c8;
const BE_PREINIT: u32 = 0x0014_e9f8;
const BE_POSTINIT: u32 = 0x0014_ea90;
const CBE_RULES_SWAP: u32 = 0x0014_f898;

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const RAND_NEXT: u32 = 0x0031_7810;
const RAND_SAVE: u32 = 0x0031_78e0;
const RAND_RESTORE: u32 = 0x0031_7908;

const EA_MEMSET: u32 = 0x003e_6448;
const THREAD_YIELD_TICKS: u32 = 0x003e_52b0;
const PROTO_PING_REQUEST: u32 = 0x003e_7450;
const STRNCMP: u32 = 0x0041_6b18;
const STRNCPY: u32 = 0x0041_6ce0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp`-relative globals: the comm system singleton (`gp - 0x238`), the application/world
/// pointer (`gp - 0x848`).
const GP_COMM_SYSTEM: u32 = 0x238;
const GP_APP: u32 = 0x848;
const APP_BE: u32 = 0x78;
const APP_TIMER_PERIOD: u32 = 0x14;
const APP_GAME_MODULE: u32 = 0x84;
const COMM_SYS_BROADBAND: u32 = 0x2c;

/// Server settings' build-signature global (`0x530000 + 0x4b38`) and the latency global
/// `0x534b40` (`0x530000 + 0x4b30 + 0x10`).
const SYNC_PROFILES_FLAG: u32 = 0x0053_4b38;
const BE_LATENCY_GLOBAL: u32 = 0x0053_4b40;

/// `cGameComm` fields (`include/online/gamecomm.h`).
const C_CONNECTED: u32 = 0x0;
const C_ERROR: u32 = 0x4;
const C_ALONE: u32 = 0x48;
const C_PAUSE_COUNT: u32 = 0x4c;
const C_SYNC_INPUT_DELAY: u32 = 0x5c;
const C_WAITING_TIMER: u32 = 0x60;
const C_CHANNEL: u32 = 0x6c;
const C_STATE: u32 = 0x70;
const C_PAUSE_MENU: u32 = 0x74;
const C_PEER_PAUSED: u32 = 0x78;
const C_GAME_START_GATE: u32 = 0x7c;
const C_WAITING_MESSAGE: u32 = 0x84;
const C_LINK_TIMEOUT: u32 = 0x94;
const C_LOADING: u32 = 0xac;
const C_PING_COUNT: u32 = 0xb8;
const C_PING_DELAY: u32 = 0xbc;
const C_PING_ADDR: u32 = 0xc0;
const C_PING_ID: u32 = 0xc4;
const C_SERVER_SETTINGS: u32 = 0xd4;
const C_SERVER_SIGNATURE: u32 = 0xf0;
const C_BE_BUFFER: u32 = 0x3ec;
const C_BE_BUFFER_SIZE: u32 = 0x3f0;
const C_SYNC_WAIT_COMPLETE: u32 = 0x3f4;
const C_UNPAUSE_FLAG: u32 = 0x3f8;
const C_UNPAUSE_TIMER: u32 = 0x3fc;
const C_NUM_SAMPLES: u32 = 0x120;
const C_LATENCY: u32 = 0x11c;
const C_ASYNC_READ_DATA: u32 = 0x124;
const C_ASYNC_READ_SIZE: u32 = 0x128;
const C_ASYNC_WRITE_DATA: u32 = 0x12c;
const C_ASYNC_WRITE_SIZE: u32 = 0x130;
const C_CLIENT_BROADBAND: u32 = 0x100;
const C_CLIENT_SIGNATURE: u32 = 0x104;
const C_PING_TIMER: u32 = 0x138;
const C_PING_RECEIVED: u32 = 0x13c;
const C_PING_SOCKET: u32 = 0x140;
const C_WRITE_QUEUE: u32 = 0x364;
const C_WQ_HEAD: u32 = 0x0;
const C_WQ_TAIL: u32 = 0x4;
const C_WQ_SLOTS: u32 = 0x8;

/// `cGameComm_RecvBulkData`'s event back-edge resume head and range.
const RECV_BULK_ENTRY: u32 = 0x0025_81f8;
const RECV_BULK_HEAD: u32 = 0x0025_8218;
const RECV_BULK_END: u32 = 0x0025_827c;
const RECV_BULK_CHUNK: u32 = 0xec;

/// `cGameComm_ExchangeSetupData`'s event back-edge resume head and range.
const EXCHANGE_ENTRY: u32 = 0x0025_8448;
const EXCHANGE_HEAD: u32 = 0x0025_85c0;
const EXCHANGE_END: u32 = 0x0025_86ac;

/// `cGameComm_WaitForPeerReady`'s event back-edge resume head and range.
const WAIT_PEER_ENTRY: u32 = 0x0025_86b0;
const WAIT_PEER_HEAD: u32 = 0x0025_8720;
const WAIT_PEER_END: u32 = 0x0025_8790;

/// Build signature string (`0x480000 + 0x5c8`) and the ping endpoint string (`0x480000 +
/// 0x1380`), passed to the legacy callees as arguments.
const BUILD_SIGNATURE: u32 = 0x0048_05c8;
const PING_ENDPOINT: u32 = 0x0048_1380;
const BEBUFFER_NAME: u32 = 0x0048_05b8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_sub(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// Call a guest function with four whole 64-bit register arguments, returning the whole
/// 64-bit `v0`.
fn call4(c: &mut Cpu, target: u32, a: [u64; 4]) -> R<u64> {
    for i in 0..4 {
        c.g[A0 + i][0] = a[i];
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, restoring `sp` when `f` completes
/// and leaving it lowered on an unwind, as the old prologue/epilogue pair did.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Fill a 12-byte command record on the scratch frame: cmd in byte 0, zero padding in bytes
/// 1..12 (the old frame left those bytes stale, but the packet header's `FromPlayerID`/padding
/// are never defined by the old body; typed code owns the buffer it lends to `SendPacket`).
fn cmd_record(c: &mut Cpu, at: u32, cmd: u8) {
    for i in 0..12u32 {
        c.sb(at.wrapping_add(i), 0);
    }
    c.sb(at, cmd as u64);
}

/// `cGameComm_FlushSendQueue`'s ring slot pointer for the signed 64-bit tail `tail`.
fn write_queue_slot(c: &mut Cpu, comm: u32, tail: u64) -> u64 {
    let mut v0 = sx((tail as u32).wrapping_add(0x1f));
    if (-1i64) < (tail as i64) {
        v0 = tail;
    }
    let v0 = sx((((v0 as u32) as i32) >> 5) as u32);
    let v0 = sx((v0 as u32) << 5);
    let v0 = sx((tail as u32).wrapping_sub(v0 as u32));
    let v0 = sx((v0 as u32) << 2);
    let base = comm.wrapping_add(C_WRITE_QUEUE + C_WQ_SLOTS);
    c.lw(base.wrapping_add(v0 as u32))
}

// --- cGameComm_FlushSendQueue (0x00257dc0). ----------------------------------------------------

/// `void cGameComm_updateWriteQueue(cGameComm* self)` (0x00257dc0): while the write queue has a
/// packet (`tail != head`), send `ring[tail]` through the channel; on success advance the tail
/// and free the packet, on failure stop; a non-zero error/closed word (`+4`) stops the loop.
/// The loop's event check stays at `0x257df8`.
pub fn c_game_comm_flush_send_queue(c: &mut Cpu, comm: u64) -> R<()> {
    let lo = comm as u32;
    let head0 = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_HEAD));
    let tail0 = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_TAIL));
    if tail0 == head0 {
        return Ok(());
    }
    let mut closed = c.lw(lo.wrapping_add(C_ERROR));
    loop {
        if closed != 0 {
            break;
        }
        let tail = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_TAIL));
        let head = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_HEAD));
        let packet = if (tail as i64) < (head as i64) {
            write_queue_slot(c, lo, tail)
        } else {
            0
        };
        let sys = c.lw(gp_sub(c, GP_COMM_SYSTEM));
        let channel = c.lw(lo.wrapping_add(C_CHANNEL));
        let size = c.lhu((packet as u32).wrapping_add(2));
        let v0 = call4(c, C_COMM_SYSTEM_CHANNEL_SEND, [sys, channel, packet, size])?;
        if v0 == 0 {
            break;
        }
        let old_tail = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_TAIL));
        let next_tail = sx((old_tail as u32).wrapping_add(1));
        c.sw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_TAIL), next_tail);
        let _ = call4(c, C_GAME_COMM_FREE_PACKET, [comm, packet, 0, 0])?;
        let tail2 = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_TAIL));
        let head2 = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_HEAD));
        if tail2 != head2 {
            closed = c.lw(lo.wrapping_add(C_ERROR));
            if event_due(c) {
                deliver_event_here(c, 0x0025_7df8);
            }
            continue;
        }
        break;
    }
    Ok(())
}

// --- cGameComm_RecvGamePacket (0x00258160). ----------------------------------------------------

/// `bool cGameComm_getQueuedChat(cGameComm* self, void* dst, int maxsize)` (0x00258160): pop one
/// type-1 (chat) packet into `dst`, returning whether a packet arrived (`v0 > 0` signed 64-bit).
pub fn c_game_comm_recv_game_packet(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u32> {
    let v0 = call4(c, C_GAME_COMM_POP_PACKET, [this, 1, a1, a2])?;
    Ok((0i64 < (v0 as i64)) as u32)
}

// --- cGameComm_AllocPacket (0x00258188). -------------------------------------------------------

/// `tGameCommPacket* cGameComm_allocPacket(cGameComm* self)` (0x00258188): allocate a `0xf0`-byte
/// packet block named `"gamecomm"` (`0x4805a8`); the allocator's whole-64-bit answer is the
/// result.
pub fn c_game_comm_alloc_packet(c: &mut Cpu) -> R<u64> {
    call4(
        c,
        EA_MEM_ALLOC_NAMED,
        [0xf0, sx(0x0048_05a8), 0x2000_0000, 0],
    )
}

// --- cGameComm_FreePacket (0x002581b8). --------------------------------------------------------

/// `void cGameComm_freePacket(cGameComm* self, tGameCommPacket* packet)` (0x002581b8): delete
/// the packet through operator delete (the old body forwards its whole `a1` as the callee's
/// `a0`).
pub fn c_game_comm_free_packet(c: &mut Cpu, packet: u64) -> R<()> {
    let _ = call4(c, BUILTIN_DELETE, [packet, 0, 0, 0])?;
    Ok(())
}

// --- Timer leaves (0x002581d8..0x00258290). ----------------------------------------------------

/// `bool cGameComm_asyncReadComplete(cGameComm* self)` (0x002581d8): whether `mAsyncReadSize`
/// at `+0x124` is zero (the old unsigned 64-bit compare `word < 1`).
pub fn c_game_comm_is_timer_a124_idle(c: &mut Cpu, this: u32) -> u32 {
    let v = c.lw(this.wrapping_add(C_ASYNC_READ_DATA));
    (v < 1) as u32
}

/// `void cGameComm_asyncRead(cGameComm* self, char* data, int size)` (0x002581e8): arm the read
/// pointer (`+0x124`) and size (`+0x128`), storing size first as the old body does.
pub fn c_game_comm_set_timer_a124(c: &mut Cpu, this: u32, data: u32, size: u32) {
    c.sw(this.wrapping_add(C_ASYNC_READ_SIZE), size as u64);
    c.sw(this.wrapping_add(C_ASYNC_READ_DATA), data as u64);
}

/// `bool cGameComm_asyncWriteComplete(cGameComm* self)` (0x00258280): whether `mAsyncWriteData`
/// at `+0x12c` is zero.
pub fn c_game_comm_is_timer_b12c_idle(c: &mut Cpu, this: u32) -> u32 {
    let v = c.lw(this.wrapping_add(C_ASYNC_WRITE_DATA));
    (v < 1) as u32
}

/// `void cGameComm_asyncWrite(cGameComm* self, char* data, int size)` (0x00258290): arm the
/// write cursor (`+0x12c`) and size (`+0x130`), storing size first.
pub fn c_game_comm_set_timer_b12c(c: &mut Cpu, this: u32, data: u32, size: u32) {
    c.sw(this.wrapping_add(C_ASYNC_WRITE_SIZE), size as u64);
    c.sw(this.wrapping_add(C_ASYNC_WRITE_DATA), data as u64);
}

// --- cGameComm_RecvBulkData (0x002581f8). ------------------------------------------------------

fn recv_bulk_finish(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(0x30));
    c.lq(S1, frame.wrapping_add(0x20));
    c.lq(S2, frame.wrapping_add(0x10));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(0x40));
    c.pc = ra as u32;
}

/// Run the receive loop from arm `0x258218`: when `resume` is `Some((v0, chunk))`, first apply
/// the `0x258218` update using the reloaded `mAsyncReadData` in `v0` and the chunk size in `s1`.
fn recv_bulk_run(
    c: &mut Cpu,
    frame: u32,
    self_whole: u64,
    s2: u64,
    mut head: Option<(u64, u64)>,
) -> R<()> {
    let lo = self_whole as u32;
    loop {
        if let Some((v0, chunk)) = head.take() {
            let old_remaining = c.lw(lo.wrapping_add(C_ASYNC_READ_SIZE));
            let new_data = sx((v0 as u32).wrapping_add(chunk as u32));
            let new_remaining = sx((old_remaining as u32).wrapping_sub(chunk as u32));
            c.sw(lo.wrapping_add(C_ASYNC_READ_DATA), new_data);
            let positive = (new_remaining as i64) > 0;
            c.sw(lo.wrapping_add(C_ASYNC_READ_SIZE), new_remaining);
            if !positive {
                c.sw(lo.wrapping_add(C_ASYNC_READ_DATA), 0);
                c.sw(lo.wrapping_add(C_ASYNC_READ_SIZE), 0);
            }
        }
        // 0x258238
        let remaining = c.lw(lo.wrapping_add(C_ASYNC_READ_DATA));
        if remaining == 0 {
            recv_bulk_finish(c, frame);
            return Ok(());
        }
        let mut chunk = c.lw(lo.wrapping_add(C_ASYNC_READ_SIZE));
        if !((chunk as i64) < 237i64) {
            chunk = s2;
        }
        c.g[S1][0] = chunk;
        let v0 = call4(c, C_GAME_COMM_POP_PACKET, [self_whole, 2, remaining, chunk])?;
        if v0 == 0 {
            recv_bulk_finish(c, frame);
            return Ok(());
        }
        let loaded = c.lw(lo.wrapping_add(C_ASYNC_READ_DATA));
        c.g[V0][0] = loaded;
        if back_edge_unwinds(c, RECV_BULK_HEAD) {
            return Err(Unwound);
        }
        head = Some((loaded, chunk));
    }
}

fn recv_bulk_entry(c: &mut Cpu) -> R<()> {
    let stack = c.g[SP][0] as u32;
    let frame = stack.wrapping_sub(0x40);
    c.g[SP][0] = sx(frame);
    c.sq(S0, frame.wrapping_add(0x30));
    c.sq(S2, frame.wrapping_add(0x10));
    c.sq(S1, frame.wrapping_add(0x20));
    c.sd(frame, c.g[RA][0]);
    let self_whole = c.g[A0][0];
    c.g[S0][0] = self_whole;
    let s2 = RECV_BULK_CHUNK as u64;
    c.g[S2][0] = s2;
    recv_bulk_run(c, frame, self_whole, s2, None)
}

fn recv_bulk_resume(c: &mut Cpu) -> R<()> {
    let frame = c.g[SP][0] as u32;
    let self_whole = c.g[S0][0];
    let s2 = c.g[S2][0];
    let chunk = c.g[S1][0];
    let v0 = c.g[V0][0];
    recv_bulk_run(c, frame, self_whole, s2, Some((v0, chunk)))
}

/// `void cGameComm_asyncReadUpdate(cGameComm* self)` (0x002581f8): pull up to `0xec`-byte
/// `type 2` (BE sync) packets into `mAsyncReadData` while `mAsyncReadSize` remains; a null data
/// pointer exits immediately.
pub fn c_game_comm_recv_bulk_data(c: &mut Cpu) -> R<()> {
    recv_bulk_entry(c)
}

// --- cGameComm_SendBulkData (0x002582a0). ------------------------------------------------------

/// `void cGameComm_asyncWriteUpdate(cGameComm* self)` (0x002582a0): when the write cursor is set
/// and the write queue is empty, send one `type 2` chunk (at most `0xec` bytes) and advance the
/// cursor/size; a failed send leaves them untouched.
pub fn c_game_comm_send_bulk_data(c: &mut Cpu, this: u64) -> R<()> {
    let lo = this as u32;
    let data = c.lw(lo.wrapping_add(C_ASYNC_WRITE_DATA));
    if data == 0 {
        return Ok(());
    }
    let tail = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_TAIL));
    let head = c.lw(lo.wrapping_add(C_WRITE_QUEUE + C_WQ_HEAD));
    if tail != head {
        return Ok(());
    }
    let mut chunk = c.lw(lo.wrapping_add(C_ASYNC_WRITE_SIZE));
    if !((chunk as i64) < 237i64) {
        chunk = RECV_BULK_CHUNK as u64;
    }
    let v0 = call4(c, C_GAME_COMM_SEND_PACKET, [this, 2, data, chunk])?;
    if v0 == 0 {
        return Ok(());
    }
    let old_data = c.lw(lo.wrapping_add(C_ASYNC_WRITE_DATA));
    let old_size = c.lw(lo.wrapping_add(C_ASYNC_WRITE_SIZE));
    let new_data = sx((old_data as u32).wrapping_add(chunk as u32));
    let new_size = sx((old_size as u32).wrapping_sub(chunk as u32));
    c.sw(lo.wrapping_add(C_ASYNC_WRITE_DATA), new_data);
    let positive = (new_size as i64) > 0;
    c.sw(lo.wrapping_add(C_ASYNC_WRITE_SIZE), new_size);
    if !positive {
        c.sw(lo.wrapping_add(C_ASYNC_WRITE_SIZE), 0);
        c.sw(lo.wrapping_add(C_ASYNC_WRITE_DATA), 0);
    }
    Ok(())
}

// --- cGameComm_GetInputDelay (0x00258360). ----------------------------------------------------

/// `float cGameComm_getLatency(cGameComm* self)` (0x00258360): add the channel latency returned
/// by `cCommSystem_GetChannelLatency` to `mNumSamples` converted to float times the app frame
/// period (`SSXApp + 0x14`), all through PS2 FPU arithmetic.
pub fn c_game_comm_get_input_delay(c: &mut Cpu, this: u64) -> R<FpuF32> {
    let lo = this as u32;
    let sys = c.lw(gp_sub(c, GP_COMM_SYSTEM));
    let channel = c.lw(lo.wrapping_add(C_CHANNEL));
    let _ = call4(c, C_COMM_SYSTEM_CHANNEL_LATENCY, [sys, channel, 0, 0])?;
    let base = FpuF32(c.f[0]);
    let app = c.lw(gp_sub(c, GP_APP));
    let samples = c.lw(lo.wrapping_add(C_NUM_SAMPLES)) as u32 as i32;
    let period = c.lw((app as u32).wrapping_add(APP_TIMER_PERIOD)) as u32;
    let f1 = FpuF32::from_i32(samples) * FpuF32(period);
    Ok(base + f1)
}

// --- cGameComm_PingServer (0x002583a8). -------------------------------------------------------

/// `void cGameComm_startServerPing(cGameComm* self, int seconds, int addr)` (0x002583a8): when
/// the countdown timer (`+0x138`) is not positive, send a ping with the endpoint string, record
/// its id in `mPingID[mPingCount]`, bump the count, set the delay to 4 and the timer to
/// `seconds * 60`; then mark `mPingReceived` when the comm system is not broadband.
pub fn c_game_comm_ping_server(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<()> {
    let lo = this as u32;
    let timer = c.lw(lo.wrapping_add(C_PING_TIMER));
    if !((timer as i64) > 0) {
        let socket = c.lw(lo.wrapping_add(C_PING_SOCKET));
        c.sw(lo.wrapping_add(C_PING_COUNT), 0);
        c.sw(lo.wrapping_add(C_PING_ADDR), a1);
        let v0 = call4(
            c,
            PROTO_PING_REQUEST,
            [socket, a1, sx(PING_ENDPOINT) as u64, 0xe],
        )?;
        let count = c.lw(lo.wrapping_add(C_PING_COUNT));
        let product = crate::abi::mult(c, a2 as u32, 0x3c);
        let timer = sx(product);
        let slot_off = sx((count as u32) << 2);
        let slot = (lo as u32).wrapping_add(slot_off as u32);
        let next_count = sx((count as u32).wrapping_add(1));
        c.sw(slot.wrapping_add(C_PING_ID), v0);
        c.sw(lo.wrapping_add(C_PING_COUNT), next_count);
        c.sw(lo.wrapping_add(C_PING_DELAY), 4);
        c.sw(lo.wrapping_add(C_PING_TIMER), timer);
        c.sw(lo.wrapping_add(C_PING_RECEIVED), 0);
    }
    let sys = c.lw(gp_sub(c, GP_COMM_SYSTEM));
    let broadband = c.lw((sys as u32).wrapping_add(COMM_SYS_BROADBAND));
    if broadband == 0 {
        c.sw(lo.wrapping_add(C_PING_RECEIVED), 1);
    }
    Ok(())
}

// --- cGameComm_ExchangeSetupData (0x00258448). ------------------------------------------------

fn exchange_finish(c: &mut Cpu, frame: u32) {
    c.lq(S1, frame.wrapping_add(0x30));
    c.lq(S2, frame.wrapping_add(0x20));
    c.lq(S3, frame.wrapping_add(0x10));
    c.lq(S0, frame.wrapping_add(0x40));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(0x50));
    c.pc = ra as u32;
}

fn exchange_wait_loop(
    c: &mut Cpu,
    frame: u32,
    s1: u64,
    s2: u64,
    s3: u64,
    s0: u64,
    mut state: u64,
) -> R<()> {
    let lo = s1 as u32;
    loop {
        if (state ^ 0xe) == 0 {
            break;
        }
        if c.lw(lo.wrapping_add(C_ERROR)) != 0 {
            break;
        }
        if back_edge_unwinds(c, EXCHANGE_HEAD) {
            return Err(Unwound);
        }
        let _ = call4(c, C_GAME_COMM_UPDATE, [s1, 0, 0, 0])?;
        let _ = call4(c, THREAD_YIELD_TICKS, [1, 0, 0, 0])?;
        state = c.lw(lo.wrapping_add(C_STATE));
    }
    let be_buffer = c.lw(lo.wrapping_add(C_BE_BUFFER));
    if be_buffer != 0 {
        let _ = call4(c, EA_MEM_FREE, [be_buffer, 0, 0, 0])?;
    }
    let closed = c.lw(lo.wrapping_add(C_ERROR));
    c.sw(lo.wrapping_add(C_NUM_SAMPLES), 3);
    c.sw(lo.wrapping_add(C_BE_BUFFER), 0);
    if closed != 0 {
        exchange_finish(c, frame);
        return Ok(());
    }
    let _ = call4(c, BE_POSTINIT, [s2, 0, 0, 0])?;
    let _ = call4(c, RAND_RESTORE, [s0, 0, 0, 0])?;
    let next = call4(c, RAND_NEXT, [0, 0, 0, 0])?;
    let _ = call4(c, GAME_RAND_SEED, [next, 0, 0, 0])?;
    let latency = c.lw(lo.wrapping_add(C_LATENCY)) as u32;
    c.f[0] = latency;
    c.swc1(0, BE_LATENCY_GLOBAL);
    let client_ec = c.lw(lo.wrapping_add(0xec));
    let closed_after = if client_ec == 0 {
        c.lw(lo.wrapping_add(C_ERROR))
    } else {
        let client_bb = c.lw(lo.wrapping_add(C_CLIENT_BROADBAND));
        if client_bb != 0 {
            c.sw(lo.wrapping_add(C_NUM_SAMPLES), 2);
        }
        c.lw(lo.wrapping_add(C_ERROR))
    };
    let _ = s3;
    c.lq(S0, frame.wrapping_add(0x40));
    if closed_after != 0 {
        exchange_finish(c, frame);
        return Ok(());
    }
    let sig0 = sx(lo.wrapping_add(C_SERVER_SIGNATURE)) as u64;
    let sig1 = sx(lo.wrapping_add(C_CLIENT_SIGNATURE)) as u64;
    let cmp = call4(c, STRNCMP, [sig0, sig1, 9, 0])?;
    if cmp == 0 {
        exchange_finish(c, frame);
        return Ok(());
    }
    let _ = call4(c, C_GAME_COMM_LATCH_RESULT_FLAGS, [s1, 0, 0, 0])?;
    let _ = call4(c, C_GAME_COMM_END_SESSION, [s1, 0, 0, 0])?;
    exchange_finish(c, frame);
    Ok(())
}

fn exchange_entry(c: &mut Cpu) -> R<()> {
    let stack = c.g[SP][0] as u32;
    let frame = stack.wrapping_sub(0x50);
    c.g[SP][0] = sx(frame);
    c.sq(S1, frame.wrapping_add(0x30));
    c.sq(S2, frame.wrapping_add(0x20));
    c.sq(S3, frame.wrapping_add(0x10));
    c.sq(S0, frame.wrapping_add(0x40));
    c.sd(frame, c.g[RA][0]);
    let s1 = c.g[A0][0];
    c.g[S1][0] = s1;
    let lo = s1 as u32;
    let app = c.lw(gp_sub(c, GP_APP));
    let be = c.lw((app as u32).wrapping_add(APP_BE));
    let iface = call4(c, BE_GET_INTERFACE, [be, 7, 0, 0])?;
    let s2 = iface;
    c.g[S2][0] = s2;
    let buffer_size = c.lw(lo.wrapping_add(C_BE_BUFFER_SIZE));
    let buffer = call4(
        c,
        OPERATOR_NEW_NAMED,
        [buffer_size, sx(BEBUFFER_NAME) as u64, 0x100, 0],
    )?;
    c.sw(lo.wrapping_add(C_BE_BUFFER), buffer);
    let _ = call4(c, BE_PREINIT, [s2, 0, 0, 0])?;
    let s3: u64 = 0x0053_0000;
    c.g[S3][0] = s3;
    if c.lw(SYNC_PROFILES_FLAG) == 0 {
        let s0 = sx(lo.wrapping_add(C_CLIENT_SIGNATURE)) as u64;
        c.g[S0][0] = s0;
        let _ = call4(c, CBE_RULES_SWAP, [0, 0, 0, 0])?;
        let _ = call4(c, EA_MEMSET, [s0, 0, 0x10, 0])?;
        let _ = call4(c, STRNCPY, [s0, sx(BUILD_SIGNATURE) as u64, 0xf, 0])?;
        let sys = c.lw(gp_sub(c, GP_COMM_SYSTEM));
        let broadband = c.lw((sys as u32).wrapping_add(COMM_SYS_BROADBAND));
        c.sw(lo.wrapping_add(C_CLIENT_BROADBAND), broadband);
        let handle = c.lw(lo.wrapping_add(C_BE_BUFFER));
        let _ = call4(c, BE_GET_SYNC_DATA, [s2, 1, handle, 0])?;
        let handle = c.lw(lo.wrapping_add(C_BE_BUFFER));
        let _ = call4(c, BE_SET_SYNC_DATA, [s2, 1, handle, 0])?;
        let instance = call4(c, BE_GET_BE, [0, 0, 0, 0])?;
        let player_iface = call4(c, BE_GET_INTERFACE, [instance, 1, 0, 0])?;
        let s0b = player_iface;
        c.g[S0][0] = s0b;
        let pad = call4(c, BE_GET_PLAYER_CTRL, [s0b, 0, 0, 0])?;
        let _ = call4(c, BE_SET_PLAYER_CTRL, [s0b, 1, pad, 0])?;
        let vt = c.lw((s0b as u32).wrapping_add(0xc));
        let delta = c.lh((vt as u32).wrapping_add(8));
        let fn_ = c.lw((vt as u32).wrapping_add(0xc));
        let this_obj = sx((s0b as u32).wrapping_add(delta as u32));
        let _ = call4(c, fn_ as u32, [this_obj, 0, 0, 0])?;
    } else {
        let s0 = sx(lo.wrapping_add(C_SERVER_SIGNATURE)) as u64;
        c.g[S0][0] = s0;
        let _ = call4(c, EA_MEMSET, [s0, 0, 0x10, 0])?;
        let _ = call4(c, STRNCPY, [s0, sx(BUILD_SIGNATURE) as u64, 0xf, 0])?;
        let sys = c.lw(gp_sub(c, GP_COMM_SYSTEM));
        let broadband = c.lw((sys as u32).wrapping_add(COMM_SYS_BROADBAND));
        c.sw(lo.wrapping_add(0xec), broadband);
        let handle = c.lw(lo.wrapping_add(C_BE_BUFFER));
        let _ = call4(c, BE_GET_SYNC_DATA, [s2, 0, handle, 0])?;
        let handle = c.lw(lo.wrapping_add(C_BE_BUFFER));
        let _ = call4(c, BE_SET_SYNC_DATA, [s2, 0, handle, 0])?;
    }
    let s0 = sx(lo.wrapping_add(C_SERVER_SETTINGS)) as u64;
    c.g[S0][0] = s0;
    let _ = call4(c, RAND_SAVE, [s0, 0, 0, 0])?;
    let state = c.lw(lo.wrapping_add(C_STATE));
    exchange_wait_loop(c, frame, s1, s2, s3, s0, state)
}

fn exchange_resume(c: &mut Cpu) -> R<()> {
    let frame = c.g[SP][0] as u32;
    let s1 = c.g[S1][0];
    let s2 = c.g[S2][0];
    let s3 = c.g[S3][0];
    let s0 = c.g[S0][0];
    let _ = call4(c, C_GAME_COMM_UPDATE, [s1, 0, 0, 0])?;
    let _ = call4(c, THREAD_YIELD_TICKS, [1, 0, 0, 0])?;
    let state = c.lw((s1 as u32).wrapping_add(C_STATE));
    exchange_wait_loop(c, frame, s1, s2, s3, s0, state)
}

/// `void cGameComm_syncGame(cGameComm* self)` (0x00258448): allocate the BE sync buffer,
/// prepare the net profiles, exchange the server/client settings (or swap the player
/// settings), save the AI random state, loop `Update`/yield until the state is GameActive
/// (`0xe`) or the link errored, free the BE buffer, restore the random state, copy the latency
/// to the BE global and end the session when the signatures differ.
pub fn c_game_comm_exchange_setup_data(c: &mut Cpu) -> R<()> {
    exchange_entry(c)
}

// --- cGameComm_WaitForPeerReady (0x002586b0). --------------------------------------------------

fn wait_peer_finish(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(0x30));
    c.lq(S1, frame.wrapping_add(0x20));
    let ra = c.ld(frame.wrapping_add(0x10));
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(0x40));
    c.pc = ra as u32;
}

fn wait_peer_after_update(c: &mut Cpu, frame: u32, self_whole: u64, mut state: u64) -> R<()> {
    let lo = self_whole as u32;
    loop {
        let done = state != 0;
        let closed = c.lw(lo.wrapping_add(C_ERROR));
        if !done && closed == 0 {
            if back_edge_unwinds(c, WAIT_PEER_HEAD) {
                return Err(Unwound);
            }
            let _ = call4(c, C_GAME_COMM_UPDATE, [self_whole, 0, 0, 0])?;
            let _ = call4(c, THREAD_YIELD_TICKS, [1, 0, 0, 0])?;
            state = c.lw(lo.wrapping_add(C_SYNC_WAIT_COMPLETE));
            continue;
        }
        c.sw(lo.wrapping_add(C_LINK_TIMEOUT), 0);
        if closed != 0 {
            c.sw(lo.wrapping_add(C_LOADING), 0);
            wait_peer_finish(c, frame);
            return Ok(());
        }
        if c.lw(SYNC_PROFILES_FLAG) != 0 {
            c.sw(lo.wrapping_add(C_LOADING), 0);
            wait_peer_finish(c, frame);
            return Ok(());
        }
        cmd_record(c, frame, 3);
        let _ = call4(
            c,
            C_GAME_COMM_SEND_PACKET,
            [self_whole, 3, sx(frame) as u64, 0xc],
        )?;
        c.sw(lo.wrapping_add(C_LOADING), 0);
        wait_peer_finish(c, frame);
        return Ok(());
    }
}

fn wait_peer_entry(c: &mut Cpu) -> R<()> {
    let stack = c.g[SP][0] as u32;
    let frame = stack.wrapping_sub(0x40);
    c.g[SP][0] = sx(frame);
    c.sq(S0, frame.wrapping_add(0x30));
    c.sq(S1, frame.wrapping_add(0x20));
    c.sd(frame.wrapping_add(0x10), c.g[RA][0]);
    let self_whole = c.g[A0][0];
    c.g[S0][0] = self_whole;
    let app = c.lw(gp_sub(c, GP_APP));
    let be = c.lw((app as u32).wrapping_add(APP_BE));
    let _ = call4(c, BE_GET_INTERFACE, [be, 7, 0, 0])?;
    let s1: u64 = 0x0053_0000;
    c.g[S1][0] = s1;
    if c.lw(SYNC_PROFILES_FLAG) != 0 {
        cmd_record(c, frame, 3);
        let _ = call4(
            c,
            C_GAME_COMM_SEND_PACKET,
            [self_whole, 3, sx(frame) as u64, 0xc],
        )?;
    }
    let _ = call4(c, C_GAME_COMM_SET_TIMEOUT_TIMER, [self_whole, 0xe10, 0, 0])?;
    let state = c.lw((self_whole as u32).wrapping_add(C_SYNC_WAIT_COMPLETE));
    wait_peer_after_update(c, frame, self_whole, state)
}

fn wait_peer_resume(c: &mut Cpu) -> R<()> {
    let frame = c.g[SP][0] as u32;
    let self_whole = c.g[S0][0];
    let s1: u64 = 0x0053_0000;
    c.g[S1][0] = s1;
    let _ = call4(c, C_GAME_COMM_UPDATE, [self_whole, 0, 0, 0])?;
    let _ = call4(c, THREAD_YIELD_TICKS, [1, 0, 0, 0])?;
    let state = c.lw((self_whole as u32).wrapping_add(C_SYNC_WAIT_COMPLETE));
    wait_peer_after_update(c, frame, self_whole, state)
}

/// `void cGameComm_syncWait(cGameComm* self)` (0x002586b0): send the sync-wait command, arm the
/// join timeout, drive `Update`/yield until `mSyncWaitComplete` or link error, clear the
/// timeout, send the command once more when still connected and profiles are absent, and clear
/// `mLoading`.
pub fn c_game_comm_wait_for_peer_ready(c: &mut Cpu) -> R<()> {
    wait_peer_entry(c)
}

// --- cGameComm_SendPauseState (0x00258790). ---------------------------------------------------

fn send_pause_state_body(c: &mut Cpu, self_whole: u64, pausing: u64) -> R<()> {
    let lo = self_whole as u32;
    if c.lw(lo.wrapping_add(C_ERROR)) != 0 {
        return Ok(());
    }
    if c.lw(lo.wrapping_add(C_CONNECTED)) == 0 {
        return Ok(());
    }
    with_stack(c, 0x30, |c, frame| -> R<()> {
        if pausing == 0 {
            let started = c.lw(lo.wrapping_add(C_GAME_START_GATE));
            cmd_record(c, frame, 1);
            c.sw(lo.wrapping_add(C_PAUSE_MENU), 0);
            c.sw(lo.wrapping_add(C_UNPAUSE_FLAG), 0);
            c.sw(lo.wrapping_add(C_WAITING_TIMER), 0);
            c.sw(lo.wrapping_add(C_WAITING_MESSAGE), 0);
            let was_started = started != 0;
            c.sw(lo.wrapping_add(C_SYNC_INPUT_DELAY), 0);
            if was_started {
                let _ = call4(c, C_GAME_COMM_UPDATE_IDLE_KICK_TIMER, [self_whole, 0, 0, 0])?;
            } else {
                let _ = call4(c, C_GAME_COMM_SET_TIMEOUT_TIMER, [self_whole, 0x708, 0, 0])?;
            }
        } else {
            let started = c.lw(lo.wrapping_add(C_GAME_START_GATE));
            let was_started = started != 0;
            let pause_count;
            if was_started {
                c.sw(lo.wrapping_add(C_UNPAUSE_FLAG), 1);
                pause_count = c.lw(lo.wrapping_add(C_PAUSE_COUNT));
            } else {
                let _ = call4(c, C_GAME_COMM_SET_TIMEOUT_TIMER, [self_whole, 0xe4c, 1, 0])?;
                pause_count = c.lw(lo.wrapping_add(C_PAUSE_COUNT));
            }
            c.sw(lo.wrapping_add(C_PAUSE_MENU), 1);
            cmd_record(c, frame, 0);
            let next_count = sx((pause_count as u32).wrapping_add(1));
            c.sw(lo.wrapping_add(C_PAUSE_COUNT), next_count);
            c.sw(lo.wrapping_add(C_UNPAUSE_TIMER), 0);
            c.sw(lo.wrapping_add(C_SYNC_INPUT_DELAY), 0);
        }
        let _ = call4(
            c,
            C_GAME_COMM_SEND_PACKET,
            [self_whole, 3, sx(frame) as u64, 0xc],
        )?;
        Ok(())
    })
}

/// `void cGameComm_sendPauseCmd(cGameComm* self, int pause)` (0x00258790): send a type-3 command
/// (0 pause, 1 unpause) to the peer, updating the local pause state, pause counter, timeouts
/// and resume grace; does nothing when the session is closed or disconnected.
pub fn c_game_comm_send_pause_state(c: &mut Cpu, self_whole: u64, pausing: u64) -> R<()> {
    send_pause_state_body(c, self_whole, pausing)
}

// --- cGameComm_UpdateIdleKickTimer (0x002588a8). ----------------------------------------------

/// `void cGameComm_setUnPauseTimer(cGameComm* self)` (0x002588a8): clear the resume grace and
/// arm it to `0xb4` only when the buddy list is stale (`+0x214 != 2`), the link is open and
/// waiting for no peer, the session state is below 15, the buddy block is idle (state 4 with
/// cool word below 151 goes through `+0x18`), nobody has paused, and `+0x18` is not positive.
pub fn c_game_comm_update_idle_kick_timer(c: &mut Cpu, this: u32) {
    c.sw(this.wrapping_add(C_UNPAUSE_TIMER), 0);
    let app = c.lw(gp_sub(c, GP_APP));
    let game_module = c.lw((app as u32).wrapping_add(APP_GAME_MODULE));
    let generation = c.read_object::<GameModule, _>(game_module as u32, |g| g.current_state_id);
    if generation == 2 {
        return;
    }
    if c.lw(this.wrapping_add(C_ERROR)) != 0 {
        return;
    }
    if c.lw(this.wrapping_add(C_ALONE)) != 0 {
        return;
    }
    if c.lw(this.wrapping_add(C_CONNECTED)) == 0 {
        return;
    }
    let session = c.lw(this.wrapping_add(C_STATE));
    if !((session as i64) < 15i64) {
        return;
    }
    let race_manager = c.read_object::<GameModule, _>(game_module as u32, |g| g.ai);
    let race_state = c.read_object::<Ai, _>(race_manager, |a| a.state);
    let idle;
    if race_state != 4 {
        idle = c.read_object::<Ai, _>(race_manager, |a| a.end_of_race_timer);
    } else {
        let cool = c.read_object::<Ai, _>(race_manager, |a| a.countdown_ticks_left);
        if cool >= 151 {
            return;
        }
        idle = c.read_object::<Ai, _>(race_manager, |a| a.end_of_race_timer);
    }
    if idle > 0 {
        return;
    }
    if c.lw(this.wrapping_add(C_PAUSE_MENU)) != 0 {
        return;
    }
    if c.lw(this.wrapping_add(C_PEER_PAUSED)) != 0 {
        return;
    }
    c.sw(this.wrapping_add(C_UNPAUSE_TIMER), 0xb4);
}

// --- Race-start leaves (0x00258950..0x00258968). ----------------------------------------------

/// `void cGameComm_setFinishRaceAlone(cGameComm* self)` (0x00258950): set the alone/lag word to
/// 1 and clear the wait notice and race-active flag. Leaves `1` in `v0`.
pub fn c_game_comm_on_race_start_reset(c: &mut Cpu, this: u32) {
    c.g[V0][0] = 1;
    c.sw(this.wrapping_add(C_PEER_PAUSED), 0);
    c.sw(this.wrapping_add(C_ALONE), 1);
    c.sw(this.wrapping_add(C_WAITING_MESSAGE), 0);
}

/// `void cGameComm_gameStartGate(cGameComm* self)` (0x00258968): when the online session is up
/// (`mState < 15` signed 64-bit), clear the link deadline and mark the start gate. Leaves `1` in
/// `v0`.
pub fn c_game_comm_on_countdown_start(c: &mut Cpu, this: u32) {
    let session = c.lw(this.wrapping_add(C_STATE));
    c.g[V0][0] = 1;
    if (session as i64) < 15i64 {
        c.sw(this.wrapping_add(C_LINK_TIMEOUT), 0);
        c.sw(this.wrapping_add(C_GAME_START_GATE), 1);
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

fn a_c_game_comm_flush_send_queue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_flush_send_queue(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_recv_game_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_recv_game_packet(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_game_comm_alloc_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_alloc_packet(c);
    done_u64(c, ra, r);
}

fn a_c_game_comm_free_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_free_packet(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_comm_is_timer_a124_idle(c: &mut Cpu) {
    let v = c_game_comm_is_timer_a124_idle(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_c_game_comm_set_timer_a124(c: &mut Cpu) {
    c_game_comm_set_timer_a124(c, arg(c, 0), arg(c, 1), arg(c, 2));
    c.pc = c.g[RA][0] as u32;
}

fn a_c_game_comm_recv_bulk_data(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        RECV_BULK_ENTRY => {
            let _ = recv_bulk_entry(c);
        }
        RECV_BULK_HEAD => {
            let _ = recv_bulk_resume(c);
        }
        _ => c.jump_out(pc, RECV_BULK_ENTRY, RECV_BULK_END),
    }
}

fn a_c_game_comm_is_timer_b12c_idle(c: &mut Cpu) {
    let v = c_game_comm_is_timer_b12c_idle(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_c_game_comm_set_timer_b12c(c: &mut Cpu) {
    c_game_comm_set_timer_b12c(c, arg(c, 0), arg(c, 1), arg(c, 2));
    c.pc = c.g[RA][0] as u32;
}

fn a_c_game_comm_send_bulk_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_send_bulk_data(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_get_input_delay(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_get_input_delay(c, arg64(c, 0));
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_game_comm_ping_server(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_ping_server(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_game_comm_exchange_setup_data(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        EXCHANGE_ENTRY => {
            let _ = exchange_entry(c);
        }
        EXCHANGE_HEAD => {
            let _ = exchange_resume(c);
        }
        _ => c.jump_out(pc, EXCHANGE_ENTRY, EXCHANGE_END),
    }
}

fn a_c_game_comm_wait_for_peer_ready(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        WAIT_PEER_ENTRY => {
            let _ = wait_peer_entry(c);
        }
        WAIT_PEER_HEAD => {
            let _ = wait_peer_resume(c);
        }
        _ => c.jump_out(pc, WAIT_PEER_ENTRY, WAIT_PEER_END),
    }
}

fn a_c_game_comm_send_pause_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_send_pause_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_comm_update_idle_kick_timer(c: &mut Cpu) {
    c_game_comm_update_idle_kick_timer(c, arg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

fn a_c_game_comm_on_race_start_reset(c: &mut Cpu) {
    c_game_comm_on_race_start_reset(c, arg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

fn a_c_game_comm_on_countdown_start(c: &mut Cpu) {
    c_game_comm_on_countdown_start(c, arg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_7dc0,
        a_c_game_comm_flush_send_queue,
        "cGameComm_FlushSendQueue",
    ),
    // 0x0025_7e98 cGameComm_SendPacket: held under Rule 4 (legacy EA_Mem_Copy writes the
    // private stack payload then ChannelSend/a second EA_Mem_Copy consumes it).
    // 0x0025_7f98 cGameComm_ProcessControlPackets: held under Rule 4 (legacy PopPacket writes
    // the private 12-byte command record that typed code reads back).
    (
        0x0025_8160,
        a_c_game_comm_recv_game_packet,
        "cGameComm_RecvGamePacket",
    ),
    (
        0x0025_8188,
        a_c_game_comm_alloc_packet,
        "cGameComm_AllocPacket",
    ),
    (
        0x0025_81b8,
        a_c_game_comm_free_packet,
        "cGameComm_FreePacket",
    ),
    (
        0x0025_81d8,
        a_c_game_comm_is_timer_a124_idle,
        "cGameComm_IsTimerA124Idle",
    ),
    (
        0x0025_81e8,
        a_c_game_comm_set_timer_a124,
        "cGameComm_SetTimerA124",
    ),
    (
        0x0025_81f8,
        a_c_game_comm_recv_bulk_data,
        "cGameComm_RecvBulkData",
    ),
    (
        0x0025_8280,
        a_c_game_comm_is_timer_b12c_idle,
        "cGameComm_IsTimerB12CIdle",
    ),
    (
        0x0025_8290,
        a_c_game_comm_set_timer_b12c,
        "cGameComm_SetTimerB12C",
    ),
    (
        0x0025_82a0,
        a_c_game_comm_send_bulk_data,
        "cGameComm_SendBulkData",
    ),
    (
        0x0025_8360,
        a_c_game_comm_get_input_delay,
        "cGameComm_GetInputDelay",
    ),
    (
        0x0025_83a8,
        a_c_game_comm_ping_server,
        "cGameComm_PingServer",
    ),
    (
        0x0025_8448,
        a_c_game_comm_exchange_setup_data,
        "cGameComm_ExchangeSetupData",
    ),
    (
        0x0025_86b0,
        a_c_game_comm_wait_for_peer_ready,
        "cGameComm_WaitForPeerReady",
    ),
    (
        0x0025_8790,
        a_c_game_comm_send_pause_state,
        "cGameComm_SendPauseState",
    ),
    (
        0x0025_88a8,
        a_c_game_comm_update_idle_kick_timer,
        "cGameComm_UpdateIdleKickTimer",
    ),
    (
        0x0025_8950,
        a_c_game_comm_on_race_start_reset,
        "cGameComm_OnRaceStartReset",
    ),
    (
        0x0025_8968,
        a_c_game_comm_on_countdown_start,
        "cGameComm_OnCountdownStart",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::sync::Once;

    const GAME_MODULE_RACE_MANAGER: u32 = 0xc;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `gamecomm_3`).
    const GATE: u32 = DATA + 0x27a0;
    const MAGIC: u32 = 0x5e21_000b;

    // Fixture configuration words: DATA + 0x10000 .. 0x1040c.
    const CFG: u32 = DATA + 0x10000;
    const CFG_UPDATE_FIELD: u32 = DATA + 0x10300;
    const CFG_UPDATE_VALUE: u32 = DATA + 0x10304;
    const CFG_UPDATE_AFTER: u32 = DATA + 0x10308;
    const CFG_LATENCY: u32 = DATA + 0x10310;
    const RESULT: u32 = DATA + 0x10400;
    const CNT: u32 = DATA + 0x10408;

    // Fixture objects and buffers: DATA + 0x20000 .. 0x34000.
    const COMM: u32 = DATA + 0x20000;
    const AUX_APP: u32 = DATA + 0x22000;
    const AUX_SYS: u32 = DATA + 0x22100;
    const AUX_OBJ: u32 = DATA + 0x22200;
    const AUX_VT: u32 = DATA + 0x22300;
    const AUX_MODULE: u32 = DATA + 0x22400;
    const AUX_RACE: u32 = DATA + 0x22500;
    const BUF: u32 = DATA + 0x30000;
    const BUF2: u32 = DATA + 0x31000;

    fn cfg64(c: &mut Cpu, idx: u32) -> u64 {
        c.bus.read64(CFG + 8 * idx)
    }

    fn set_cfg64(c: &mut Cpu, idx: u32, v: u64) {
        c.bus.write64(CFG + 8 * idx, v);
    }

    fn wr32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..8u32 {
            c.bus.write32(CFG_UPDATE_FIELD + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        c.bus.write32(CNT, 0);
        arm(c);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $gen:ident, $ans:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let f: fn(&mut Cpu) -> u64 = $ans;
                let v = f(c);
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(
        fake_channel_send,
        s06,
        f_00255e00__generated,
        |c: &mut Cpu| cfg64(c, 12)
    );
    gated_fake!(
        fake_pop_packet,
        s06,
        f_00257bd8__generated,
        |c: &mut Cpu| cfg64(c, 13)
    );
    gated_fake!(
        fake_send_packet,
        s06,
        f_00257e98__generated,
        |c: &mut Cpu| cfg64(c, 14)
    );
    gated_fake!(
        fake_free_packet,
        s06,
        f_002581b8__generated,
        |c: &mut Cpu| cfg64(c, 15)
    );
    gated_fake!(
        fake_set_timeout,
        s06,
        f_00258870__generated,
        |c: &mut Cpu| cfg64(c, 19)
    );
    gated_fake!(
        fake_update_idle,
        s06,
        f_002588a8__generated,
        |c: &mut Cpu| cfg64(c, 20)
    );
    gated_fake!(
        fake_latch_result_flags,
        s06,
        f_00257678__generated,
        |c: &mut Cpu| cfg64(c, 21)
    );
    gated_fake!(
        fake_end_session,
        s06,
        f_002578f8__generated,
        |c: &mut Cpu| cfg64(c, 22)
    );
    gated_fake!(
        fake_game_rand_seed,
        s06,
        f_00237cb0__generated,
        |c: &mut Cpu| cfg64(c, 25)
    );
    gated_fake!(fake_mem_alloc, s10, f_00317d70__generated, |c: &mut Cpu| {
        cfg64(c, 16)
    });
    gated_fake!(
        fake_builtin_delete,
        s10,
        f_00317e50__generated,
        |c: &mut Cpu| cfg64(c, 17)
    );
    gated_fake!(fake_mem_free, s10, f_00317e98__generated, |c: &mut Cpu| {
        cfg64(c, 30)
    });
    gated_fake!(
        fake_operator_new,
        s10,
        f_00317e30__generated,
        |c: &mut Cpu| cfg64(c, 11)
    );
    gated_fake!(fake_rand_save, s10, f_003178e0__generated, |c: &mut Cpu| {
        cfg64(c, 23)
    });
    gated_fake!(
        fake_rand_restore,
        s10,
        f_00317908__generated,
        |c: &mut Cpu| cfg64(c, 24)
    );
    gated_fake!(fake_rand_next, s10, f_00317810__generated, |c: &mut Cpu| {
        cfg64(c, 8)
    });
    gated_fake!(
        fake_prepare_net_profiles,
        s01,
        f_0014e9f8__generated,
        |c: &mut Cpu| cfg64(c, 2)
    );
    gated_fake!(
        fake_cbe_rules_swap,
        s01,
        f_0014f898__generated,
        |c: &mut Cpu| cfg64(c, 3)
    );
    gated_fake!(fake_be_pack, s01, f_0014e2c8__generated, |c: &mut Cpu| {
        cfg64(c, 4)
    });
    gated_fake!(fake_be_unpack, s01, f_0014e5c8__generated, |c: &mut Cpu| {
        cfg64(c, 5)
    });
    gated_fake!(fake_be_get_be, s01, f_0014dc80__generated, |c: &mut Cpu| {
        cfg64(c, 6)
    });
    gated_fake!(
        fake_be_get_pad,
        s01,
        f_00147318__generated,
        |c: &mut Cpu| cfg64(c, 7)
    );
    gated_fake!(
        fake_be_set_pad,
        s01,
        f_001472c8__generated,
        |c: &mut Cpu| cfg64(c, 26)
    );
    gated_fake!(
        fake_be_postinit,
        s01,
        f_0014ea90__generated,
        |c: &mut Cpu| cfg64(c, 31)
    );
    gated_fake!(
        fake_memset,
        s14,
        f_003e6448__generated,
        |c: &mut Cpu| cfg64(c, 27)
    );
    gated_fake!(
        fake_yield_ticks,
        s14,
        f_003e52b0__generated,
        |c: &mut Cpu| cfg64(c, 29)
    );
    gated_fake!(
        fake_proto_ping_request,
        s14,
        f_003e7450__generated,
        |c: &mut Cpu| cfg64(c, 18)
    );
    gated_fake!(fake_strncpy, s15, f_00416ce0__generated, |c: &mut Cpu| {
        cfg64(c, 28)
    });
    gated_fake!(fake_strncmp, s15, f_00416b18__generated, |c: &mut Cpu| {
        cfg64(c, 9)
    });

    fn fake_get_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        let idx = if (c.g[A1][0] as u32) == 7 { 0 } else { 1 };
        let v = cfg64(c, idx);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_channel_latency(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_channel_latency),
                ssx3_ee::s06::f_00255d88__generated,
            );
        }
        c.f[0] = c.bus.read32(CFG_LATENCY);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update),
                ssx3_ee::s06::f_002570d8__generated,
            );
        }
        let self_p = c.g[A0][0] as u32;
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let after = c.bus.read32(CFG_UPDATE_AFTER);
        if n >= after {
            let field = c.bus.read32(CFG_UPDATE_FIELD);
            let value = c.bus.read32(CFG_UPDATE_VALUE);
            c.bus.write32(self_p.wrapping_add(field), value);
        }
        c.g[V0][0] = cfg64(c, 10);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static HOOKED: Once = Once::new();
        HOOKED.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255D88),
                fake_channel_latency,
                prev_cell(fake_channel_latency),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255E00),
                fake_channel_send,
                prev_cell(fake_channel_send),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00257BD8),
                fake_pop_packet,
                prev_cell(fake_pop_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00257E98),
                fake_send_packet,
                prev_cell(fake_send_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002581B8),
                fake_free_packet,
                prev_cell(fake_free_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00258870),
                fake_set_timeout,
                prev_cell(fake_set_timeout),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002588A8),
                fake_update_idle,
                prev_cell(fake_update_idle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002570D8),
                fake_update,
                prev_cell(fake_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00257678),
                fake_latch_result_flags,
                prev_cell(fake_latch_result_flags),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002578F8),
                fake_end_session,
                prev_cell(fake_end_session),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00237CB0),
                fake_game_rand_seed,
                prev_cell(fake_game_rand_seed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc,
                prev_cell(fake_mem_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003178E0),
                fake_rand_save,
                prev_cell(fake_rand_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317908),
                fake_rand_restore,
                prev_cell(fake_rand_restore),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317810),
                fake_rand_next,
                prev_cell(fake_rand_next),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_get_interface,
                prev_cell(fake_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014E9F8),
                fake_prepare_net_profiles,
                prev_cell(fake_prepare_net_profiles),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F898),
                fake_cbe_rules_swap,
                prev_cell(fake_cbe_rules_swap),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014E2C8),
                fake_be_pack,
                prev_cell(fake_be_pack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014E5C8),
                fake_be_unpack,
                prev_cell(fake_be_unpack),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get_be,
                prev_cell(fake_be_get_be),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147318),
                fake_be_get_pad,
                prev_cell(fake_be_get_pad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001472C8),
                fake_be_set_pad,
                prev_cell(fake_be_set_pad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014EA90),
                fake_be_postinit,
                prev_cell(fake_be_postinit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E52B0),
                fake_yield_ticks,
                prev_cell(fake_yield_ticks),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E7450),
                fake_proto_ping_request,
                prev_cell(fake_proto_ping_request),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416CE0),
                fake_strncpy,
                prev_cell(fake_strncpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416B18),
                fake_strncmp,
                prev_cell(fake_strncmp),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! plain_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
            }
        };
    }

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path $(,)?) => {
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

    macro_rules! f0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write32(RESULT, c.f[0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write32(RESULT, c.f[0]);
            }
        };
    }

    // --- cGameComm_FlushSendQueue. -------------------------------------------------------------
    // Branches: empty queue (tail==head, no call); non-empty with error word set (closed exit);
    // one packet sent (call ChannelSend and FreePacket), send failure (ChannelSend=0 stops
    // without FreePacket), a high-word-only non-zero send answer (whole-64 success), two rings
    // with 33/35 wrap rounding (loop back-edge and second send), a negative tail (`-2`) taking
    // the `S3 < tail` false arm and aliasing head as slot, and tail>head signed false.

    plain_pair!(
        old_flush,
        new_flush,
        ssx3_ee::s06::f_00257dc0__generated,
        a_c_game_comm_flush_send_queue,
    );

    fn flush_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_7dc0);
        let mut r = Rng(0x257dc0_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = if seed % 7 == 6 {
            0x0000_0001_0000_0000 | sx(COMM)
        } else {
            sx(COMM)
        };
        wr32(c, gp_sub(c, GP_COMM_SYSTEM), AUX_SYS);
        wr32(c, COMM + C_CHANNEL, (seed % 4) as u32);
        c.bus.write16(BUF + 0x42, (12 + (seed & 0x3f)) as u16);
        c.bus.write16(BUF2 + 0x42, (0x100 + (seed & 0x3f)) as u16);
        let pkt1 = (BUF + 0x40) as u64;
        let pkt2 = (BUF2 + 0x40) as u64;
        let (tail, head, closed, send, slots): (u32, u32, u32, u64, bool) = match seed % 10 {
            0 => (0, 0, 0, 1, false),
            1 => (1, 2, 1, 1, false),
            2 => (1, 2, 0, 1, false),
            3 => (1, 2, 0, 0x0000_0001_0000_0000, false),
            4 => (1, 2, 0, 0, false),
            5 => (1, 2, 0, 0, false),
            6 | 7 => (33, 35, 0, 1, true),
            8 => (0xffff_fffe, 0, 0, 0, false),
            _ => (2, 1, 0, 0, false),
        };
        wr32(c, COMM + C_WRITE_QUEUE + C_WQ_TAIL, tail);
        wr32(c, COMM + C_WRITE_QUEUE + C_WQ_HEAD, head);
        wr32(c, COMM + C_ERROR, closed);
        set_cfg64(c, 12, send);
        if slots {
            wr32(c, COMM + C_WRITE_QUEUE + C_WQ_SLOTS + 4, pkt1 as u32);
            wr32(c, COMM + C_WRITE_QUEUE + C_WQ_SLOTS + 8, pkt2 as u32);
        } else if tail == 1 && head == 2 {
            wr32(c, COMM + C_WRITE_QUEUE + C_WQ_SLOTS + 4, pkt1 as u32);
        }
    }

    #[test]
    fn c_game_comm_flush_send_queue_boundary() {
        fakes::boundary(old_flush, new_flush, 80, &flush_fixture);
    }

    // --- cGameComm_RecvGamePacket. -------------------------------------------------------------
    // Branches: PopPacket's positive/zero/negative/high-word answers and whole a0/a1/a2 lanes
    // forwarded as (self, 1, a1, a2).

    result_pair!(
        old_recv_game_packet,
        new_recv_game_packet,
        ssx3_ee::s06::f_00258160__generated,
        a_c_game_comm_recv_game_packet,
    );

    fn recv_game_packet_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8160);
        c.g[A0][0] = if seed % 4 == 0 {
            sx(COMM)
        } else {
            0x1234_0000_0000_0000 | sx(COMM)
        };
        c.g[A1][0] = if seed % 3 == 0 {
            0xdead_beef_0000_0000 ^ seed as u64
        } else {
            sx(BUF + 4 * (seed % 8))
        };
        c.g[A2][0] = if seed % 5 == 0 {
            (seed as u64 + 1) << 32
        } else {
            0x0000_0001_0000_0000 | (BUF2 + 4 * (seed % 8)) as u64
        };
        set_cfg64(
            c,
            13,
            match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x0000_0001_0000_0000,
                4 => 0x7fff_ffff,
                _ => 0x8000_0000_0000_0000,
            },
        );
    }

    #[test]
    fn c_game_comm_recv_game_packet_boundary() {
        fakes::boundary(
            old_recv_game_packet,
            new_recv_game_packet,
            64,
            &recv_game_packet_fixture,
        );
    }

    // --- cGameComm_AllocPacket. ----------------------------------------------------------------
    // Branches: straight-line; the allocator's whole-64-bit answer (null, pointer, high-bit,
    // high-word-only) returned whole; all four argument lanes set.

    result_pair!(
        old_alloc_packet,
        new_alloc_packet,
        ssx3_ee::s06::f_00258188__generated,
        a_c_game_comm_alloc_packet,
    );

    fn alloc_packet_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8188);
        set_cfg64(
            c,
            16,
            match seed % 5 {
                0 => 0,
                1 => BUF as u64,
                2 => 0x8000_0000,
                3 => 0x0000_0001_0000_0000,
                _ => 0x1234_5678_0000_0000 | (seed as u64),
            },
        );
    }

    #[test]
    fn c_game_comm_alloc_packet_boundary() {
        fakes::boundary(
            old_alloc_packet,
            new_alloc_packet,
            32,
            &alloc_packet_fixture,
        );
    }

    // --- cGameComm_FreePacket. -----------------------------------------------------------------
    // Branches: straight-line; a1 forwarded whole as delete's a0; the delete answer is the
    // returned whole v0.

    result_pair!(
        old_free_packet,
        new_free_packet,
        ssx3_ee::s06::f_002581b8__generated,
        a_c_game_comm_free_packet,
    );

    fn free_packet_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_81b8);
        c.g[A0][0] = 0x1111_2222_3333_4444 ^ seed as u64;
        c.g[A1][0] = if seed % 3 == 0 {
            sx(BUF + 0x20 * (seed % 8))
        } else if seed % 3 == 1 {
            0x0000_0001_0000_0000 | (BUF + 0x20 * (seed % 8)) as u64
        } else {
            (seed as u64) << 32
        };
        set_cfg64(c, 17, 0x5555_6666_0000_0000 | seed as u64);
    }

    #[test]
    fn c_game_comm_free_packet_boundary() {
        fakes::boundary(old_free_packet, new_free_packet, 32, &free_packet_fixture);
    }

    // --- Timer leaves. ------------------------------------------------------------------------
    // IsTimer*: word 0 vs 1/negative/high-bit (unsigned 64-bit `word < 1` after lw sign-extension
    // is true only for zero). SetTimer*: both stores, order, and low-word truncation of a1/a2,
    // including a non-canonical high word on the object pointer.

    result_pair!(
        old_is_timer_a124_idle,
        new_is_timer_a124_idle,
        ssx3_ee::s06::f_002581d8__generated,
        a_c_game_comm_is_timer_a124_idle,
    );

    fn timer_a_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_81d8);
        let at = COMM + 4 * (seed % 4);
        c.g[A0][0] = if seed % 3 == 0 {
            sx(at)
        } else {
            0x0000_0001_0000_0000 | sx(at) as u64
        };
        let words: [u32; 7] = [0, 1, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 0x100, 0];
        wr32(
            c,
            at + C_ASYNC_READ_DATA,
            words[(seed as usize / 3) % words.len()],
        );
    }

    #[test]
    fn c_game_comm_is_timer_a124_idle_boundary() {
        fakes::boundary_mapped(
            old_is_timer_a124_idle,
            new_is_timer_a124_idle,
            32,
            &timer_a_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    plain_pair!(
        old_set_timer_a124,
        new_set_timer_a124,
        ssx3_ee::s06::f_002581e8__generated,
        a_c_game_comm_set_timer_a124,
    );

    fn set_timer_a_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_81e8);
        let at = COMM + 4 * (seed % 4);
        c.g[A0][0] = if seed % 3 == 0 {
            sx(at)
        } else {
            0x0000_0001_0000_0000 | sx(at) as u64
        };
        c.g[A1][0] = ((seed as u64) << 32) | (0x1234_0000u32.wrapping_add(seed)) as u64;
        c.g[A2][0] = ((!seed as u64) << 32) | (0xabcd_0000u32.wrapping_add(seed)) as u64;
        wr32(c, at + C_ASYNC_READ_DATA, 0x1111_1111);
        wr32(c, at + C_ASYNC_READ_SIZE, 0x2222_2222);
    }

    #[test]
    fn c_game_comm_set_timer_a124_boundary() {
        fakes::boundary_mapped(
            old_set_timer_a124,
            new_set_timer_a124,
            32,
            &set_timer_a_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    result_pair!(
        old_is_timer_b12c_idle,
        new_is_timer_b12c_idle,
        ssx3_ee::s06::f_00258280__generated,
        a_c_game_comm_is_timer_b12c_idle,
    );

    fn timer_b_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8280);
        let at = COMM + 4 * (seed % 4);
        c.g[A0][0] = if seed % 3 == 0 {
            sx(at)
        } else {
            0x0000_0001_0000_0000 | sx(at) as u64
        };
        let words: [u32; 7] = [0, 1, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 0x100, 0];
        wr32(
            c,
            at + C_ASYNC_WRITE_DATA,
            words[(seed as usize / 3) % words.len()],
        );
    }

    #[test]
    fn c_game_comm_is_timer_b12c_idle_boundary() {
        fakes::boundary_mapped(
            old_is_timer_b12c_idle,
            new_is_timer_b12c_idle,
            32,
            &timer_b_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    plain_pair!(
        old_set_timer_b12c,
        new_set_timer_b12c,
        ssx3_ee::s06::f_00258290__generated,
        a_c_game_comm_set_timer_b12c,
    );

    fn set_timer_b_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8290);
        let at = COMM + 4 * (seed % 4);
        c.g[A0][0] = if seed % 3 == 0 {
            sx(at)
        } else {
            0x0000_0001_0000_0000 | sx(at) as u64
        };
        c.g[A1][0] = ((seed as u64) << 32) | (0x1234_0000u32.wrapping_add(seed)) as u64;
        c.g[A2][0] = ((!seed as u64) << 32) | (0xabcd_0000u32.wrapping_add(seed)) as u64;
        wr32(c, at + C_ASYNC_WRITE_DATA, 0x1111_1111);
        wr32(c, at + C_ASYNC_WRITE_SIZE, 0x2222_2222);
    }

    #[test]
    fn c_game_comm_set_timer_b12c_boundary() {
        fakes::boundary_mapped(
            old_set_timer_b12c,
            new_set_timer_b12c,
            32,
            &set_timer_b_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_RecvBulkData. ---------------------------------------------------------------
    // Branches: null read pointer (no PopPacket); PopPacket answers zero (exit), non-zero small
    // and high-word-only (whole-64 success); chunk size below/at/above 237 (0xec clamp); remaining
    // size positive (loop for a second pull), at/below zero and negative (zero both fields);
    // event back-edge check (not triggered at 60 Hz as native code charges no cycles).

    plain_pair!(
        old_recv_bulk_data,
        new_recv_bulk_data,
        ssx3_ee::s06::f_002581f8__generated,
        a_c_game_comm_recv_bulk_data,
    );

    fn recv_bulk_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_81f8);
        let mut r = Rng(0x2581f8_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = if seed % 5 == 0 {
            0x0000_0001_0000_0000 | sx(COMM) as u64
        } else {
            sx(COMM)
        };
        let data = match seed % 4 {
            0 => 0,
            1 => BUF + 0x40,
            2 => 0xffff_ffff,
            _ => 0x1234_5678,
        };
        wr32(c, COMM + C_ASYNC_READ_DATA, data);
        let rems: [u32; 9] = [0, 1, 64, 100, 236, 237, 300, 0xffff_ffff, 0x8000_0000];
        wr32(
            c,
            COMM + C_ASYNC_READ_SIZE,
            rems[(seed as usize / 4) % rems.len()],
        );
        set_cfg64(
            c,
            13,
            match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x0000_0001_0000_0000,
                4 => 0x7fff_ffff_ffff_ffff,
                5 => 0x8000_0000_0000_0000,
                6 => 7,
                _ => 0x100,
            },
        );
    }

    #[test]
    fn c_game_comm_recv_bulk_data_boundary() {
        fakes::boundary(
            old_recv_bulk_data,
            new_recv_bulk_data,
            64,
            &recv_bulk_fixture,
        );
    }

    // --- cGameComm_SendBulkData. ---------------------------------------------------------------
    // Branches: null write cursor (no send); queue heads different (no send); chunk size below/
    // at/above 237 (0xec clamp); SendPacket failure (zero whole v0) leaves fields; success
    // advances cursor and subtracts size, with positive remaining kept and zero/negative
    // remaining clearing both fields.

    plain_pair!(
        old_send_bulk_data,
        new_send_bulk_data,
        ssx3_ee::s06::f_002582a0__generated,
        a_c_game_comm_send_bulk_data,
    );

    fn send_bulk_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_82a0);
        let mut r = Rng(0x2582a0_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = if seed % 7 == 0 {
            0x0000_0001_0000_0000 | sx(COMM) as u64
        } else {
            sx(COMM)
        };
        let data = match seed % 4 {
            0 => 0,
            1 => BUF + 0x40,
            2 => 0xffff_ffff,
            _ => 0,
        };
        wr32(c, COMM + C_ASYNC_WRITE_DATA, data);
        let sizes: [u32; 7] = [0, 1, 64, 237, 300, 0xffff_ffff, 0x8000_0000];
        wr32(
            c,
            COMM + C_ASYNC_WRITE_SIZE,
            sizes[(seed as usize / 4) % sizes.len()],
        );
        if seed % 8 < 2 {
            wr32(c, COMM + C_WRITE_QUEUE + C_WQ_TAIL, 2);
            wr32(c, COMM + C_WRITE_QUEUE + C_WQ_HEAD, 1);
        } else {
            let n = seed % 5;
            wr32(c, COMM + C_WRITE_QUEUE + C_WQ_TAIL, n);
            wr32(c, COMM + C_WRITE_QUEUE + C_WQ_HEAD, n);
        }
        set_cfg64(
            c,
            14,
            match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x0000_0001_0000_0000,
                4 => 0x7fff_ffff,
                _ => 0x8000_0000_0000_0000,
            },
        );
    }

    #[test]
    fn c_game_comm_send_bulk_data_boundary() {
        fakes::boundary(
            old_send_bulk_data,
            new_send_bulk_data,
            64,
            &send_bulk_fixture,
        );
    }

    // --- cGameComm_GetInputDelay. --------------------------------------------------------------
    // Branches: straight-line; PS2 cvt.s.w of the sample count (0..100, -1, INT_MIN/MAX), edge
    // float bits for the frame period and the callee's f0 return, and PS2 mul.s/add.s ordering.

    f0_pair!(
        old_get_input_delay,
        new_get_input_delay,
        ssx3_ee::s06::f_00258360__generated,
        a_c_game_comm_get_input_delay,
    );

    fn get_input_delay_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8360);
        let mut r = Rng(0x258360_0000 ^ seed as u64);
        c.g[A0][0] = if seed % 5 == 0 {
            0x0000_0001_0000_0000 | sx(COMM) as u64
        } else {
            sx(COMM)
        };
        wr32(c, gp_sub(c, GP_COMM_SYSTEM), AUX_SYS);
        wr32(c, gp_sub(c, GP_APP), AUX_APP);
        wr32(c, COMM + C_CHANNEL, (seed % 5) as u32);
        let samples: [u32; 7] = [0, 1, 3, 100, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
        wr32(
            c,
            COMM + C_NUM_SAMPLES,
            samples[(seed as usize / 5) % samples.len()],
        );
        wr32(c, AUX_APP + APP_TIMER_PERIOD, r.edge_f32());
        wr32(c, CFG_LATENCY, r.edge_f32());
    }

    #[test]
    fn c_game_comm_get_input_delay_boundary() {
        fakes::boundary(
            old_get_input_delay,
            new_get_input_delay,
            96,
            &get_input_delay_fixture,
        );
    }

    // --- cGameComm_PingServer. -----------------------------------------------------------------
    // Branches: timer already positive (skip the ping init); timer zero/negative/high-bit
    // (init ping with whole a1/a2 and the socket); ping id stored at `mPingID[0]`, count/delay/
    // timer (`a2_low * 60` low word sign-extended) written; comm system broadband non-zero keeps
    // mPingReceived clear while zero sets it.

    plain_pair!(
        old_ping_server,
        new_ping_server,
        ssx3_ee::s06::f_002583a8__generated,
        a_c_game_comm_ping_server,
    );

    fn ping_server_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_83a8);
        let mut r = Rng(0x2583a8_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = if seed % 7 == 0 {
            0x0000_0001_0000_0000 | sx(COMM) as u64
        } else {
            sx(COMM)
        };
        c.g[A1][0] = if seed % 5 == 0 {
            0x0000_0001_0000_0000 | (seed as u64)
        } else {
            ((seed as u64) << 32) | ((seed as u64 * 3 + 1) & 0xffff_ffff)
        };
        let a2s: [u32; 6] = [0, 1, 2, 0x7fff_ffff, 0x4000_0000, 0x8000_0000];
        let a2 = a2s[seed as usize % a2s.len()];
        c.g[A2][0] = if seed % 3 == 0 {
            0x1234_0000_0000_0000 | a2 as u64
        } else {
            a2 as u64
        };
        let timers: [u32; 6] = [0, 5, 1, 0x8000_0000, 0xffff_ffff, 100];
        wr32(c, COMM + C_PING_TIMER, timers[seed as usize % timers.len()]);
        wr32(c, COMM + C_PING_SOCKET, BUF + 4 * (seed % 8));
        wr32(c, COMM + C_PING_COUNT, 7);
        wr32(c, COMM + C_PING_ADDR, 0xdead_beef);
        wr32(c, COMM + C_PING_ID, 0x1234_5678);
        wr32(c, COMM + C_PING_RECEIVED, 0x77);
        wr32(c, gp_sub(c, GP_COMM_SYSTEM), AUX_SYS);
        wr32(
            c,
            AUX_SYS + COMM_SYS_BROADBAND,
            if seed % 4 == 0 { 0 } else { 1 + (seed & 3) },
        );
        set_cfg64(
            c,
            18,
            match seed % 5 {
                0 => 0,
                1 => 0x1111_2222_3333_4444,
                2 => 0x0000_0001_0000_0000 | seed as u64,
                3 => 0xffff_ffff,
                _ => 0x8000_0000_0000_0000,
            },
        );
    }

    #[test]
    fn c_game_comm_ping_server_boundary() {
        fakes::boundary(old_ping_server, new_ping_server, 96, &ping_server_fixture);
    }

    // --- cGameComm_ExchangeSetupData. ----------------------------------------------------------
    // Branches: sync-profile flag chooses pack (memset/strncpy/pack/unpack) vs swap (cBE_Rules
    // swap/memset/strncpy/GetBE/GetInterface/GetPad/SetPad/virtual call); operator_new answers
    // null/pointer/high-bit/low-negative (BE buffer null/non-null for the later free); loop with
    // initial state 0xe (skip), initial error (skip to free), loop ending via Update setting
    // state 0xe after 0/1/2 calls or setting the error word; free skipped/called; closed exit
    // before reset vs reset path (postInit, restore, AIrand -> GMsrand whole64, latency store);
    // mClientBroadBand zero/non-zero (`+0x100` branch / mNumSamples=2); signature compare equal
    // vs different (whole 64-bit answer, high-word-only non-zero) selecting Latch+EndSession.

    plain_pair!(
        old_exchange_setup_data,
        new_exchange_setup_data,
        ssx3_ee::s06::f_00258448__generated,
        a_c_game_comm_exchange_setup_data,
    );

    fn exchange_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8448);
        let mut r = Rng(0x258448_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = if seed % 7 == 6 {
            0x1234_5678_0000_0000 | sx(COMM) as u64
        } else {
            sx(COMM)
        };
        wr32(c, gp_sub(c, GP_APP), AUX_APP);
        wr32(c, gp_sub(c, GP_COMM_SYSTEM), AUX_SYS);
        wr32(c, AUX_APP + APP_BE, 0x10 + seed);
        wr32(c, AUX_SYS + COMM_SYS_BROADBAND, (seed as u32 / 2) % 2);
        wr32(c, SYNC_PROFILES_FLAG, if seed % 4 == 0 { 0 } else { 1 });
        wr32(
            c,
            COMM + C_BE_BUFFER_SIZE,
            [0x100, 0, 0xffff_ffff, 0x1234][seed as usize % 4],
        );
        wr32(c, COMM + C_LATENCY, r.edge_f32());
        wr32(c, COMM + 0xec, if (seed / 4) % 2 == 0 { 0 } else { 1 });
        wr32(
            c,
            COMM + C_CLIENT_BROADBAND,
            if (seed / 8) % 2 == 0 { 0 } else { 1 },
        );
        wr32(c, COMM + C_STATE, if seed % 16 == 0 { 0xe } else { 5 });
        wr32(c, COMM + C_ERROR, if seed % 16 == 1 { 1 } else { 0 });
        let mode = (seed / 8) % 4;
        let (field, value, after) = match mode {
            0 => (C_STATE, 0xe, 0),
            1 => (C_STATE, 0xe, 1),
            2 => (C_ERROR, 1, 0),
            _ => (C_STATE, 0xe, 2),
        };
        wr32(c, CFG_UPDATE_FIELD, field);
        wr32(c, CFG_UPDATE_VALUE, value);
        wr32(c, CFG_UPDATE_AFTER, after);
        // Swap-path player interface object and vtable.
        wr32(c, AUX_OBJ + 0xc, AUX_VT + 0x20);
        let delta = [0i16, -8, 16, -4][seed as usize % 4];
        c.bus.write16((AUX_VT + 0x20 + 8) as u32, delta as u16);
        wr32(c, AUX_VT + 0x20 + 0xc, fakes::FAKE);
        set_cfg64(
            c,
            0,
            if seed % 5 == 0 {
                0x0000_0001_0000_0000 | AUX_OBJ as u64
            } else {
                AUX_OBJ as u64
            },
        );
        set_cfg64(
            c,
            1,
            if (seed / 3) % 2 == 0 {
                AUX_OBJ as u64
            } else {
                0xfeed_0000_0000_0000 | AUX_OBJ as u64
            },
        );
        set_cfg64(c, 2, 0);
        set_cfg64(c, 3, 0);
        set_cfg64(c, 4, 0);
        set_cfg64(c, 5, 0);
        set_cfg64(c, 6, AUX_OBJ as u64);
        set_cfg64(
            c,
            7,
            if seed % 2 == 0 {
                0x1234_0000_0000_0001 | seed as u64
            } else {
                seed as u64
            },
        );
        set_cfg64(
            c,
            8,
            if seed % 3 == 0 {
                0x4321_0000_0000_0000 | seed as u64
            } else {
                (seed as u64) * 7
            },
        );
        set_cfg64(
            c,
            9,
            match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => 0xffff_ffff_ffff_ffff,
            },
        );
        set_cfg64(c, 10, 0);
        set_cfg64(
            c,
            11,
            match seed % 4 {
                0 => 0,
                1 => BUF as u64,
                2 => 0xffff_ffff,
                _ => 0x0000_0001_0000_0000 | BUF as u64,
            },
        );
        set_cfg64(c, 23, 0);
        set_cfg64(c, 24, 0);
        set_cfg64(c, 25, 0);
        set_cfg64(c, 26, 0);
        set_cfg64(c, 27, 0);
        set_cfg64(c, 28, 0);
        set_cfg64(c, 30, 0);
        set_cfg64(c, 31, 0);
    }

    #[test]
    fn c_game_comm_exchange_setup_data_boundary() {
        fakes::boundary(
            old_exchange_setup_data,
            new_exchange_setup_data,
            96,
            &exchange_fixture,
        );
    }

    // --- cGameComm_WaitForPeerReady. -----------------------------------------------------------
    // Branches: entry sends the sync-wait command when the profiles flag is set (skipped when
    // clear); always arms the 0xe10 timeout and GetInterface; loop entered only with
    // mSyncWaitComplete clear and no link error; Update fake ends the wait by setting
    // mSyncWaitComplete (after 0/1/2 calls) or the error word (after 0 calls); exits with
    // error non-zero clear only loading and timeout, with error zero but profiles flag set clear
    // only loading, and with error zero + flag clear send the second sync-wait command before
    // clearing loading.

    plain_pair!(
        old_wait_for_peer_ready,
        new_wait_for_peer_ready,
        ssx3_ee::s06::f_002586b0__generated,
        a_c_game_comm_wait_for_peer_ready,
    );

    fn wait_peer_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_86b0);
        let mut r = Rng(0x2586b0_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = if seed % 9 == 8 {
            0x0000_0001_0000_0000 | sx(COMM) as u64
        } else {
            sx(COMM)
        };
        wr32(c, gp_sub(c, GP_APP), AUX_APP);
        wr32(c, AUX_APP + APP_BE, 0x20 + seed);
        let sync = (seed & 1) as u32;
        let closed = ((seed >> 1) & 1) as u32;
        let flag = ((seed >> 4) & 1) as u32;
        wr32(c, SYNC_PROFILES_FLAG, flag);
        wr32(c, COMM + C_SYNC_WAIT_COMPLETE, sync);
        wr32(c, COMM + C_ERROR, closed);
        wr32(c, COMM + C_LINK_TIMEOUT, r.next_u32());
        wr32(c, COMM + C_LOADING, r.next_u32());
        let mode = (seed / 32) % 4;
        let (field, value, after) = match mode {
            0 => (C_SYNC_WAIT_COMPLETE, 1, 0),
            1 => (C_SYNC_WAIT_COMPLETE, 1, 1),
            2 => (C_ERROR, 1, 0),
            _ => (C_SYNC_WAIT_COMPLETE, 1, 2),
        };
        wr32(c, CFG_UPDATE_FIELD, field);
        wr32(c, CFG_UPDATE_VALUE, value);
        wr32(c, CFG_UPDATE_AFTER, after);
        set_cfg64(c, 0, AUX_OBJ as u64);
        set_cfg64(
            c,
            14,
            if seed % 3 == 0 {
                0x0000_0001_0000_0000 | seed as u64
            } else {
                seed as u64
            },
        );
        set_cfg64(c, 10, 0);
        set_cfg64(c, 19, 0);
        set_cfg64(c, 29, 0);
    }

    #[test]
    fn c_game_comm_wait_for_peer_ready_boundary() {
        fakes::boundary(
            old_wait_for_peer_ready,
            new_wait_for_peer_ready,
            128,
            &wait_peer_fixture,
        );
    }

    // --- cGameComm_SendPauseState. -------------------------------------------------------------
    // Branches: closed (error word non-zero, no call); disconnected (connected word zero, no
    // call); live pausing with countdown started (no SetTimeout, Send only); pausing before
    // countdown (SetTimeout 0xe4c/1, Send only); resuming with countdown started
    // (UpdateIdleKickTimer + Send); resuming before countdown (SetTimeout 0x708/0 + Send);
    // pausing flag tested whole 64-bit.

    plain_pair!(
        old_send_pause_state,
        new_send_pause_state,
        ssx3_ee::s06::f_00258790__generated,
        a_c_game_comm_send_pause_state,
    );

    fn send_pause_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8790);
        let mut r = Rng(0x258790_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = if seed % 11 == 10 {
            0x0000_0001_0000_0000 | sx(COMM) as u64
        } else {
            sx(COMM)
        };
        c.g[A1][0] = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff_ffff_ffff,
            3 => 0x0000_0001_0000_0000,
            _ => seed as u64,
        };
        wr32(c, COMM + C_ERROR, if seed % 8 == 0 { 1 } else { 0 });
        wr32(c, COMM + C_CONNECTED, if seed % 8 == 1 { 0 } else { 1 });
        wr32(
            c,
            COMM + C_GAME_START_GATE,
            if seed % 4 == 0 { 0 } else { 1 },
        );
        wr32(c, COMM + C_PAUSE_COUNT, r.next_u32());
        wr32(c, COMM + C_LINK_TIMEOUT, r.next_u32());
        set_cfg64(c, 14, seed as u64);
        set_cfg64(c, 19, 0);
        set_cfg64(c, 20, 0);
    }

    #[test]
    fn c_game_comm_send_pause_state_boundary() {
        fakes::boundary(
            old_send_pause_state,
            new_send_pause_state,
            64,
            &send_pause_fixture,
        );
    }

    // --- cGameComm_UpdateIdleKickTimer. --------------------------------------------------------
    // Branches: fresh generation (2) exits; closed, wait-peer, disconnected, session >= 15
    // (at 15, above, and negative <15 continuing) exit; buddy block state != 4 loads `+0x18`
    // and state 4 with cool >= 151 (at 151, 200, and negative continuing) exits; idle > 0,
    // local pause and peer pause exit; only when every gate passes is `+0x3fc` armed to 0xb4.

    plain_pair!(
        old_update_idle_kick_timer,
        new_update_idle_kick_timer,
        ssx3_ee::s06::f_002588a8__generated,
        a_c_game_comm_update_idle_kick_timer,
    );

    fn update_idle_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_88a8);
        let mut r = Rng(0x2588a8_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        c.g[A0][0] = sx(COMM);
        wr32(c, gp_sub(c, GP_APP), AUX_APP);
        wr32(c, AUX_APP + APP_GAME_MODULE, AUX_MODULE);
        wr32(c, AUX_MODULE + GAME_MODULE_RACE_MANAGER, AUX_RACE);
        let mut set = |gen: u32,
                       closed: u32,
                       wait_peer: u32,
                       connected: u32,
                       session: u32,
                       state: u32,
                       idle: u32,
                       cool: u32,
                       local: u32,
                       peer: u32| {
            wr32(c, AUX_MODULE + 0x214, gen);
            wr32(c, AUX_RACE, state);
            wr32(c, AUX_RACE + 0x18, idle);
            wr32(c, AUX_RACE + 0x1c, cool);
            wr32(c, COMM + C_ERROR, closed);
            wr32(c, COMM + C_ALONE, wait_peer);
            wr32(c, COMM + C_CONNECTED, connected);
            wr32(c, COMM + C_STATE, session);
            wr32(c, COMM + C_PAUSE_MENU, local);
            wr32(c, COMM + C_PEER_PAUSED, peer);
            wr32(c, COMM + C_UNPAUSE_TIMER, 0x1234_5678);
        };
        let rows: [(u32, u32, u32, u32, u32, u32, u32, u32, u32, u32); 16] = [
            (2, 0, 0, 1, 3, 5, 0, 0, 0, 0),
            (0, 1, 0, 1, 3, 5, 0, 0, 0, 0),
            (0, 0, 1, 1, 3, 5, 0, 0, 0, 0),
            (0, 0, 0, 0, 3, 5, 0, 0, 0, 0),
            (0, 0, 0, 1, 15, 5, 0, 0, 0, 0),
            (0, 0, 0, 1, 20, 5, 0, 0, 0, 0),
            (0, 0, 0, 1, 14, 5, 1, 0, 0, 0),
            (0, 0, 0, 1, 14, 5, 0, 0, 1, 0),
            (0, 0, 0, 1, 14, 5, 0, 0, 0, 1),
            (0, 0, 0, 1, 3, 5, 0, 0, 0, 0),
            (0, 0, 0, 1, 3, 4, 0, 151, 0, 0),
            (0, 0, 0, 1, 3, 4, 0, 200, 0, 0),
            (0, 0, 0, 1, 3, 4, 1, 0, 0, 0),
            (0, 0, 0, 1, 3, 4, 0, 150, 0, 0),
            (0, 0, 0, 1, 3, 4, 7, 0xffff_ffff, 0, 0),
            (0, 0, 0, 1, 0xffff_ffff, 5, 0, 0, 0, 0),
        ];
        let row = rows[seed as usize % rows.len()];
        set(
            row.0, row.1, row.2, row.3, row.4, row.5, row.6, row.7, row.8, row.9,
        );
        // The module and the AI are live; their blocks say the opposite.
        c.object::<GameModule>(AUX_MODULE);
        c.object::<Ai>(AUX_RACE);
        wr32(c, AUX_MODULE + 0x214, if row.0 == 2 { 0 } else { 2 });
        wr32(c, AUX_RACE, if row.5 == 4 { 5 } else { 4 });
        wr32(c, AUX_RACE + 0x18, if row.6 == 0 { 1 } else { 0 });
        let cool = if (row.7 as i32) < 151 { 151 } else { 150 };
        wr32(c, AUX_RACE + 0x1c, cool);
    }

    /// The generated body reads the blocks: they are written back first.
    fn old_update_idle_written_back(c: &mut Cpu) {
        c.release_object(AUX_MODULE);
        c.release_object(AUX_RACE);
        old_update_idle_kick_timer(c)
    }

    #[test]
    fn c_game_comm_update_idle_kick_timer_boundary() {
        fakes::boundary_mapped(
            old_update_idle_written_back,
            new_update_idle_kick_timer,
            48,
            &update_idle_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_OnRaceStartReset. -----------------------------------------------------------
    // Branches: leaf; sets the wait notice 0, alone word 1, race-active flag 0, leaves v0 = 1;
    // the low 32 bits of a0 address the object even with a non-canonical high word.

    result_pair!(
        old_on_race_start_reset,
        new_on_race_start_reset,
        ssx3_ee::s06::f_00258950__generated,
        a_c_game_comm_on_race_start_reset,
    );

    fn on_race_start_reset_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8950);
        let mut r = Rng(0x258950_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        let at = COMM + 4 * (seed % 4);
        c.g[A0][0] = if seed % 2 == 0 {
            sx(at)
        } else {
            0x0000_0001_0000_0000 | sx(at) as u64
        };
        wr32(c, at + C_PEER_PAUSED, r.next_u32());
        wr32(c, at + C_ALONE, r.next_u32());
        wr32(c, at + C_WAITING_MESSAGE, r.next_u32());
    }

    #[test]
    fn c_game_comm_on_race_start_reset_boundary() {
        fakes::boundary_mapped(
            old_on_race_start_reset,
            new_on_race_start_reset,
            16,
            &on_race_start_reset_fixture,
            fakes::kernel_map,
            &[],
        );
    }

    // --- cGameComm_OnCountdownStart. -----------------------------------------------------------
    // Branches: session state below 15 (0, 3, 14, negative via sign-extended lw) clears the
    // deadline and marks the start gate; state at/above 15 (15, 16, 20, 0x7fff_ffff) does neither;
    // v0 is 1 on both paths.

    result_pair!(
        old_on_countdown_start,
        new_on_countdown_start,
        ssx3_ee::s06::f_00258968__generated,
        a_c_game_comm_on_countdown_start,
    );

    fn on_countdown_start_fixture(c: &mut Cpu, seed: u32) {
        start(c, seed, 0x0025_8968);
        let mut r = Rng(0x258968_0000 ^ seed as u64);
        fill(c, &mut r, COMM, 0x600 / 4);
        let at = COMM + 4 * (seed % 4);
        c.g[A0][0] = if seed % 2 == 0 {
            sx(at)
        } else {
            0x0000_0001_0000_0000 | sx(at) as u64
        };
        let sessions: [u32; 8] = [0, 3, 14, 15, 16, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
        wr32(
            c,
            at + C_STATE,
            sessions[(seed as usize / 2) % sessions.len()],
        );
        wr32(c, at + C_LINK_TIMEOUT, r.next_u32());
        wr32(c, at + C_GAME_START_GATE, r.next_u32());
    }

    #[test]
    fn c_game_comm_on_countdown_start_boundary() {
        fakes::boundary_mapped(
            old_on_countdown_start,
            new_on_countdown_start,
            32,
            &on_countdown_start_fixture,
            fakes::kernel_map,
            &[],
        );
    }
}
