//! `lobbyapi` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-lobbyapi-1`): the NetGameLink lifecycle/status/peek/send leaves.
//!
//! Rewritten here (`TYPED`):
//! - `NetGameLinkDestroy` (0x003e67f8): sends the `gmlk`/`dest` RPC through the static game
//!   request block at `0x0051_ee98` and frees the link object. Its two caller stack words
//!   (`frame+0 = 1`, `frame+8 = 0`) are written by typed code and lent to the single
//!   `DirtyRpc_Call`.
//! - `NetGameLink_CopyStats` (0x003e6878): the stats completion copy (0x150 bytes from the
//!   uncached stats block to `link+8`, aligned and unaligned paths); no callees.
//! - `NetGameLinkStatus` (0x003e6958): uses the static request block at `0x0051_eea8`; the
//!   caller stack words are written by typed code and lent to `DirtyRpc_Call` (async callback
//!   address + link, or mode 1 + 0) or to `NetGameLink_CopyStats` (link at `frame+0`, read by
//!   that callee as its caller-stack argument).
//! - `NetGameLink_PeekPacket` (0x003e6a70): header copy (unaligned word) and whole-packet copy
//!   through `memcpy` (0x0041_605c).
//! - `NetGameLinkSend` (0x003e6c80): uses the static request block at `0x0051_eec8`; its
//!   unaligned read of the IOP-consumed word is computed locally (the old body bounced it
//!   through four stack bytes), and the two caller stack words are written by typed code and
//!   lent to the single `DirtyRpc_Call`.
//!
//! Native with typed request records and a lent transport boundary (cluster n47, list `d1`):
//! - `NetGameLinkCreate` (0x003e66f0): allocation and block layout in Rust; the `gmlk`/`crea`
//!   request record is a Rust [`RpcRequest`] stored into a lent stack slot for the one
//!   `DirtyRpc_Call`.
//! - `NetGameLinkRecv` (0x003e6b10): the `NetGameLink_CheckRecvBuf` length record is the owned
//!   core [`check_recv_buf_value`] (no stack out-word); `PeekPacket` still runs by address and is
//!   lent the stack cell holding the caller's out pointer (it only reads it on this path).
//! - `NetGameLinkControl` (0x003e6d78), `NetGameUtilCreate` (0x003e6e08), `NetGameUtilDestroy`
//!   (0x003e6e70), `NetGameUtilReset` (0x003e6ed8), `NetGameUtilConnect` (0x003e6f40),
//!   `NetGameUtilComplete` (0x003e6fc8), `NetGameUtilStatus` (0x003e7038), `NetGameUtilStat`
//!   (0x003e70b8), `NetGameUtilAdvert` (0x003e7120), `NetGameUtilWithdraw` (0x003e71b0),
//!   `NetGameUtilLocate` (0x003e7218): the request record of a stack `gmut` request is a Rust
//!   [`RpcRequest`] resolved by the owned core [`RpcRequest::resolve`] (the body of
//!   `DirtyRpc_InitRequest`, 0x003f4c98) and stored into a lent frame slot; `Advert` formats its
//!   text with the owned printf core. Requests in the static blocks (`Recv`, `Control`) still
//!   go through the guest `DirtyRpc_InitRequest` (their record is persistent game state).
//! - The reply word of a synchronous `DirtyRpc_Call` (`sp+0 = 1`, the pointer at `sp+8`) is the
//!   transport boundary: the reply is delivered into a caller address by the transport
//!   (`DirtyRpc_ProcessReplies`), so a stack word is lent for it, zeroed before the call and read
//!   back after. `DirtyRpc_Call` itself stays a register-level callee (its only body forwards to
//!   `DirtyRpc_Send`, which halts: the online transport is not native).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the caller stack words the rewritten functions lend to their single callee),
//! event back-edge delivery timing (native code charges no cycles; the checks stay at the old
//! loop heads), and stale argument registers for callees that ignore them. Kernel services:
//! none (the RPC/libc calls are guest calls by address). The old bodies read uninitialised stack
//! words (a fresh request record, a reply word the transport never answers): the native code
//! starts them zeroed, and the boundary tests zero the stack window.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::dirtyrpc::STATE as RPC_STATE;
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
const DIRTY_RPC_INIT_REQUEST: u32 = 0x003f_4c98;
const NET_RPC_FREE: u32 = 0x0025_6bd8;
const NET_GAME_LINK_COPY_STATS: u32 = 0x003e_6878;
const MEMCPY: u32 = 0x0041_605c;
const NET_RPC_ALLOC: u32 = 0x0025_6bb0;
const MEMSET: u32 = 0x0041_6210;
const SYNC_DCACHE: u32 = 0x003f_4e80;
const NET_TICK: u32 = 0x003f_4de8;
const NET_GAME_LINK_PEEK_PACKET: u32 = 0x003e_6a70;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Static `DirtyRpc` request blocks in the game's `.bss` request page (`0x0052_0000`).
const RPC_DESTROY_REQUEST: u32 = 0x0051_ee98; // 'gmlk'/'dest'
const RPC_STATUS_REQUEST: u32 = 0x0051_eea8; // 'gmlk'/'stat'
const RPC_SEND_REQUEST: u32 = 0x0051_eec8; // 'gmlk'/'send'
const RPC_RECV_REQUEST: u32 = 0x0051_eeb8; // 'gmlk'/'recv'
const RPC_CONTROL_REQUEST: u32 = 0x0051_eed8; // 'gmlk'/'ctrl'

/// The service table of the transport state block (`DirtyRpc_InitRequest`): begin and end
/// pointers at `STATE+0x4d88`/`+0x4d8c`, entries of 0x10 bytes (`slot`, `tag`, `code`, `cookie`).
const SERVICES_BEGIN: u32 = 0x4d88;
const SERVICES_END: u32 = 0x4d8c;
const SERVICE_SLOTS: i32 = 129;
const SERVICE_SCAN_LIMIT: u32 = 0x1_0000;

/// `.rodata` text of `NetGameUtilAdvert` (`"%s\t%s"`) and `NetGameUtilLocate` (`""`).
const ADVERT_FORMAT: u32 = 0x004a_4860;
const EMPTY_NAME: u32 = 0x004a_4868;
const ADVERT_TEXT_BYTES: usize = 0x100;

// `NetGameLinkRefT` fields used here.
const L_INTOPREF: u32 = 0x00;
const L_STATSTATE: u32 = 0x04;
const L_STATAREA: u32 = 0x08;
const L_STATS: u32 = 0x158;
const L_RECV_READ: u32 = 0x160;
const L_RECV_WRITE: u32 = 0x164;
const L_RECV_BUF: u32 = 0x16c;
const L_SEND_WINDOW: u32 = 0x174;
const L_SEND_POS: u32 = 0x178;
const L_SEND_READPOS: u32 = 0x17c;
const L_FILL_ID: u32 = 0x15c;
const L_RECV_SIZE: u32 = 0x168;
const L_TICK: u32 = 0x170;
/// Bytes a link block needs beyond its receive buffer (`n + 0x394`), and its layout.
const LINK_EXTRA: u32 = 0x394;
const STATS_SIZE: u32 = 0x150;

/// Four-character `gmlk`/`gmut` tags and the `gmlk` request codes in the old byte order.
const TAG_GMLK: u32 = 0x676d_6c6b;
const CODE_DEST: u32 = 0x6465_7374;
const CODE_STAT: u32 = 0x7374_6174;
const CODE_SEND: u32 = 0x7365_6e64;
const CODE_CREA: u32 = 0x6372_6561;
const CODE_CTRL: u32 = 0x6374_726c;
const CODE_RECV: u32 = 0x7265_6376;
const TAG_GMUT: u32 = 0x676d_7574;
const CODE_RSET: u32 = 0x7273_6574;
const CODE_CONN: u32 = 0x636f_6e6e;
const CODE_COMP: u32 = 0x636f_6d70;
const CODE_WITH: u32 = 0x7769_7468;
const CODE_ADVT: u32 = 0x6164_7674;
const CODE_LOCA: u32 = 0x6c6f_6361;

/// Uncached alias mask and segment.
const UNCACHED_MASK: u32 = 0x0fff_ffff;
const UNCACHED_BASE: u32 = 0x2000_0000;

/// Loop back-edge heads of `NetGameLink_CopyStats`.
const COPY_STATS_UNALIGNED_HEAD: u32 = 0x003e_68a8;
const COPY_STATS_ALIGNED_HEAD: u32 = 0x003e_68fc;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` in a scratch frame of `size` bytes below `sp`; `sp` is restored when `f` completes
/// normally (an unwinding callee leaves the frame open, as the old epilogue did).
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

/// An unaligned 32-bit load as `lwl a+3; lwr a` performs it (straight to the bus, two aligned
/// word reads in that order).
fn read_u32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let s = a & 3;
    let hi_word = c.bus.read32(a.wrapping_add(3) & !3);
    let lo_word = c.bus.read32(a & !3);
    if s == 0 {
        lo_word
    } else {
        (lo_word >> (s * 8)) | (hi_word << ((4 - s) * 8))
    }
}

/// An unaligned 32-bit store as `swl a+3; swr a` performs it (two read-modify-writes of aligned
/// words, at `a+3` then `a`).
fn write_u32_unaligned(c: &mut Cpu, a: u32, v: u32) {
    const SWL_MASK: [u32; 4] = [0xffff_ff00, 0xffff_0000, 0xff00_0000, 0];
    const SWL_SHIFT: [u32; 4] = [24, 16, 8, 0];
    const SWR_MASK: [u32; 4] = [0, 0x0000_00ff, 0x0000_ffff, 0x00ff_ffff];
    const SWR_SHIFT: [u32; 4] = [0, 8, 16, 24];
    let hi_a = a.wrapping_add(3);
    let s = (hi_a & 3) as usize;
    let mem = c.bus.read32(hi_a & !3);
    let w = (mem & SWL_MASK[s]) | (v >> SWL_SHIFT[s]);
    c.bus.write32(hi_a & !3, w);
    let s = (a & 3) as usize;
    let mem = c.bus.read32(a & !3);
    let w = (mem & SWR_MASK[s]) | (v << SWR_SHIFT[s]);
    c.bus.write32(a & !3, w);
}

// --- NetGameLinkDestroy. -----------------------------------------------------------------------

/// `void NetGameLinkDestroy(NetGameLink* link)` (0x3e67f8): resolve the `'gmlk'`/`'dest'`
/// request in the static request block, call the service with the link's handle word on the
/// caller stack (`frame+0 = 1`, `frame+8 = 0`) and free the link.
pub fn net_game_link_destroy(c: &mut Cpu, link: u64) -> R<()> {
    with_frame(c, 0x40, |c, frame| {
        let _ = call_regs(
            c,
            DIRTY_RPC_INIT_REQUEST,
            &[sx(RPC_DESTROY_REQUEST), TAG_GMLK as u64, CODE_DEST as u64],
        )?;
        let handle = c.lw(link as u32);
        c.sw(frame, 1);
        c.sw(frame.wrapping_add(8), 0);
        let _ = call_regs(
            c,
            DIRTY_RPC_CALL,
            &[sx(RPC_DESTROY_REQUEST), 0, handle, 0, 0, 0, 0, 0],
        )?;
        let _ = call_regs(c, NET_RPC_FREE, &[link])?;
        Ok(())
    })
}

// --- NetGameLink_CopyStats. --------------------------------------------------------------------

/// `int NetGameLink_CopyStats(void)` (0x3e6878): the stats completion step; the link comes
/// from the caller's `sp+0` word. Copy 0x150 bytes from the uncached stats block to `link+8`
/// (0x140 in 0x20-byte steps, then a 0x10-byte tail) and clear the busy state (`link+4`).
/// Returns 0.
pub fn net_game_link_copy_stats(c: &mut Cpu, link: u32) {
    let statbuf = rd32(c, link.wrapping_add(L_STATS));
    let src0 = (statbuf & UNCACHED_MASK) | UNCACHED_BASE;
    let dst0 = link.wrapping_add(L_STATAREA);
    if (src0 | dst0) & 7 == 0 {
        let mut src = src0;
        let mut dst = dst0;
        let end = src.wrapping_add(0x140);
        loop {
            let q0 = c.ld(src);
            let q1 = c.ld(src.wrapping_add(8));
            let q2 = c.ld(src.wrapping_add(0x10));
            let q3 = c.ld(src.wrapping_add(0x18));
            c.sd(dst, q0);
            c.sd(dst.wrapping_add(8), q1);
            c.sd(dst.wrapping_add(0x10), q2);
            c.sd(dst.wrapping_add(0x18), q3);
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, COPY_STATS_ALIGNED_HEAD);
            }
        }
    } else {
        let mut src = src0;
        let mut dst = dst0;
        let end = src.wrapping_add(0x140);
        loop {
            let q0 = Addr(src).read_u64_unaligned(c);
            let q1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
            let q2 = Addr(src.wrapping_add(0x10)).read_u64_unaligned(c);
            let q3 = Addr(src.wrapping_add(0x18)).read_u64_unaligned(c);
            Addr(dst).write_u64_unaligned(c, q0);
            Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
            Addr(dst.wrapping_add(0x10)).write_u64_unaligned(c, q2);
            Addr(dst.wrapping_add(0x18)).write_u64_unaligned(c, q3);
            src = src.wrapping_add(0x20);
            dst = dst.wrapping_add(0x20);
            if src == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, COPY_STATS_UNALIGNED_HEAD);
            }
        }
    }
    let tail_src = src0.wrapping_add(0x140);
    let tail_dst = dst0.wrapping_add(0x140);
    let q0 = Addr(tail_src).read_u64_unaligned(c);
    let q1 = Addr(tail_src.wrapping_add(8)).read_u64_unaligned(c);
    Addr(tail_dst).write_u64_unaligned(c, q0);
    Addr(tail_dst.wrapping_add(8)).write_u64_unaligned(c, q1);
    wr32(c, link.wrapping_add(L_STATSTATE), 0);
}

// --- NetGameLinkStatus. ------------------------------------------------------------------------

/// `long NetGameLinkStatus(NetGameLink* link)` (0x3e6958): refresh the link's stat area.
/// `link+4` is -1 on a new link (first request, blocking, followed by `NetGameLink_CopyStats`
/// with the link on the caller stack), 0 idle (asynchronous request with the callback address
/// and link on the caller stack), or nonzero busy (returns at once). Returns `link+8`.
pub fn net_game_link_status(c: &mut Cpu, link: u32) -> R<u64> {
    with_frame(c, 0x60, |c, frame| {
        let mut first = false;
        if c.lw(link.wrapping_add(L_STATSTATE)) == u64::MAX {
            c.sw(link.wrapping_add(L_STATSTATE), 0);
            first = true;
        }
        let state = c.lw(link.wrapping_add(L_STATSTATE));
        let result = sx(link.wrapping_add(L_STATAREA));
        if state != 0 {
            return Ok(result);
        }
        c.sw(link.wrapping_add(L_STATSTATE), 1);
        let _ = call_regs(
            c,
            DIRTY_RPC_INIT_REQUEST,
            &[sx(RPC_STATUS_REQUEST), TAG_GMLK as u64, CODE_STAT as u64],
        )?;
        let handle = c.lw(link.wrapping_add(L_INTOPREF));
        let statbuf = c.lw(link.wrapping_add(L_STATS));
        if !first {
            // Idle: asynchronous request, completion callback NetGameLink_CopyStats(link).
            c.sw(frame, 0x003e_6878);
            c.sw(frame.wrapping_add(8), link as u64);
            let _ = call_regs(
                c,
                DIRTY_RPC_CALL,
                &[
                    sx(RPC_STATUS_REQUEST),
                    0,
                    handle,
                    0,
                    0,
                    0,
                    statbuf,
                    STATS_SIZE as u64,
                ],
            )?;
        } else {
            // First call: blocking request, then copy the stats directly.
            c.sw(frame, 1);
            c.sw(frame.wrapping_add(8), 0);
            let _ = call_regs(
                c,
                DIRTY_RPC_CALL,
                &[
                    sx(RPC_STATUS_REQUEST),
                    1,
                    handle,
                    0,
                    0,
                    0,
                    statbuf,
                    STATS_SIZE as u64,
                ],
            )?;
            // NetGameLink_CopyStats reads the link from the caller's sp+0 word.
            c.sw(frame, link as u64);
            let _ = call_regs(c, NET_GAME_LINK_COPY_STATS, &[])?;
        }
        Ok(result)
    })
}

// --- NetGameLink_PeekPacket. -------------------------------------------------------------------

/// `long NetGameLink_PeekPacket(NetGameLink* link, void** out)` (0x3e6a70): when a packet is
/// queued at the read cursor, copy its 4-byte head (unaligned word) from the uncached receive
/// buffer to `*out` and then the whole packet with `memcpy(*out, uncached src, lh(*out))`;
/// when none is queued set `*out = 0`; with no `out` store nothing. Returns the queued byte
/// count (write cursor minus read cursor).
pub fn net_game_link_peek_packet(c: &mut Cpu, link: u32, out: u64) -> R<u32> {
    let read_v: u64;
    if out == 0 {
        read_v = c.lw(link.wrapping_add(L_RECV_READ));
    } else {
        let read = c.lw(link.wrapping_add(L_RECV_READ));
        let write = c.lw(link.wrapping_add(L_RECV_WRITE));
        if !((read as i64) < (write as i64)) {
            c.sw(out as u32, 0);
            read_v = c.lw(link.wrapping_add(L_RECV_READ));
        } else {
            let recv_buf = rd32(c, link.wrapping_add(L_RECV_BUF));
            let head_src = (recv_buf.wrapping_add(read as u32) & UNCACHED_MASK) | UNCACHED_BASE;
            let dest = c.lw(out as u32);
            let head = read_u32_unaligned(c, head_src);
            write_u32_unaligned(c, dest as u32, head);
            let dest2 = c.lw(out as u32);
            let recv_buf2 = rd32(c, link.wrapping_add(L_RECV_BUF));
            let read2 = rd32(c, link.wrapping_add(L_RECV_READ));
            let src = (recv_buf2.wrapping_add(read2) & UNCACHED_MASK) | UNCACHED_BASE;
            let len = c.lh(dest2 as u32);
            gcall(c, MEMCPY, [dest2 as u32, src, len as u32, UNCACHED_BASE])?;
            read_v = c.lw(link.wrapping_add(L_RECV_READ));
        }
    }
    let write_v = c.lw(link.wrapping_add(L_RECV_WRITE));
    Ok((write_v as u32).wrapping_sub(read_v as u32))
}

// --- NetGameLinkSend. --------------------------------------------------------------------------

/// `long NetGameLinkSend(NetGameLink* link, void* buf, long len)` (0x3e6c80): queue `len`
/// bytes from `buf` for sending. With `len == 1` the length comes from `buf[3]` and is written
/// back to the packet's first halfword. When the send window has room, bump the sent count,
/// resolve `'gmlk'`/`'send'` in the static request block and call the service with `buf` and
/// `len`; return 1, else 0.
pub fn net_game_link_send(c: &mut Cpu, link: u32, buf: u64, len: u64) -> R<u32> {
    with_frame(c, 0x70, |c, frame| {
        let mut len = len;
        if len == 1 {
            let b = c.lbu((buf as u32).wrapping_add(3)) as u32;
            let v = sx(b.wrapping_add(0x17));
            len = v & 0x7ffc;
            c.sh(buf as u32, len);
        }
        let send_done = c.lw(link.wrapping_add(L_SEND_READPOS));
        let read_addr = ((send_done as u32) & UNCACHED_MASK) | UNCACHED_BASE;
        let sent = c.lw(link.wrapping_add(L_SEND_POS));
        let window = c.lw(link.wrapping_add(L_SEND_WINDOW));
        let consumed_raw = read_u32_unaligned(c, read_addr);
        let consumed = sx(consumed_raw);
        let available =
            sx((window as u32).wrapping_sub((sent as u32).wrapping_sub(consumed as u32)));
        if (available as i64) < (len as i64) {
            c.g[V0][0] = 0;
            return Ok(0);
        }
        let new_sent = sx((sent as u32).wrapping_add(len as u32));
        c.sw(link.wrapping_add(L_SEND_POS), new_sent);
        let _ = call_regs(
            c,
            DIRTY_RPC_INIT_REQUEST,
            &[sx(RPC_SEND_REQUEST), TAG_GMLK as u64, CODE_SEND as u64],
        )?;
        let handle = c.lw(link.wrapping_add(L_INTOPREF));
        c.sw(frame, 0);
        c.sw(frame.wrapping_add(8), 0);
        let _ = call_regs(
            c,
            DIRTY_RPC_CALL,
            &[sx(RPC_SEND_REQUEST), 1, handle, 0, buf, len, 0, 0],
        )?;
        Ok(1)
    })
}

// --- The request record (`DirtyRpc_InitRequest`). ----------------------------------------------

/// A `DirtyRpc` request record: the service slot, the tag and code it was resolved for, and the
/// cookie of the table entry. Typed code owns it and lends its 16 bytes to `DirtyRpc_Call`.
#[derive(Clone, Copy, Default)]
struct RpcRequest {
    slot: u32,
    tag: u32,
    code: u32,
    cookie: u32,
}

impl RpcRequest {
    #[cfg(all(test, feature = "ee-reference"))]
    fn load(c: &mut Cpu, at: u32) -> RpcRequest {
        RpcRequest {
            slot: rd32(c, at),
            tag: rd32(c, at.wrapping_add(4)),
            code: rd32(c, at.wrapping_add(8)),
            cookie: rd32(c, at.wrapping_add(0xc)),
        }
    }

    fn store(&self, c: &mut Cpu, at: u32) {
        wr32(c, at, self.slot);
        wr32(c, at.wrapping_add(4), self.tag);
        wr32(c, at.wrapping_add(8), self.code);
        wr32(c, at.wrapping_add(0xc), self.cookie);
    }

    /// `int DirtyRpc_InitRequest(req, tag, code)` (0x3f4c98) on an owned record: a record already
    /// resolved for `tag`/`code` whose slot still names that service is kept (0); otherwise the
    /// service table is searched for `tag`/`code` (found: slot and cookie copied, 1; not found:
    /// both zeroed, -1). The tag and code are stored either way.
    fn resolve(&mut self, c: &mut Cpu, tag: u32, code: u32) -> i32 {
        if self.tag == tag && self.code == code {
            let slot = self.slot as i32;
            if (0..SERVICE_SLOTS).contains(&slot) {
                let table = rd32(c, RPC_STATE.wrapping_add(SERVICES_BEGIN));
                let entry = table.wrapping_add(self.slot << 4);
                if rd32(c, entry.wrapping_add(0xc)) == self.cookie
                    && rd32(c, entry.wrapping_add(4)) == tag
                {
                    return 0;
                }
            }
        }
        self.code = code;
        self.tag = tag;
        let end = rd32(c, RPC_STATE.wrapping_add(SERVICES_END));
        let mut entry = rd32(c, RPC_STATE.wrapping_add(SERVICES_BEGIN));
        let mut scanned = 0;
        while entry != end {
            if rd32(c, entry.wrapping_add(4)) == tag && rd32(c, entry.wrapping_add(8)) == code {
                self.slot = rd32(c, entry);
                self.cookie = rd32(c, entry.wrapping_add(0xc));
                return 1;
            }
            entry = entry.wrapping_add(0x10);
            scanned += 1;
            if scanned > SERVICE_SCAN_LIMIT {
                let pc = c.pc;
                (c.hooks.fatal)(
                    c,
                    pc,
                    "DirtyRpc_InitRequest: the service table does not end",
                );
                break;
            }
        }
        self.cookie = 0;
        self.slot = 0;
        -1
    }
}

/// Resolve `tag`/`code` into a fresh record and store it at `at`.
fn put_request(c: &mut Cpu, at: u32, tag: u32, code: u32) {
    let mut req = RpcRequest::default();
    req.resolve(c, tag, code);
    req.store(c, at);
}

/// `DirtyRpc_Call(req, 1, handle, a3, t0, t1, 0, 0)` with the caller stack words `sp+0 = sp0`
/// (1: synchronous, the reply word is stored through the pointer) and `sp+8 = sp8`: both lent
/// at the bottom of `frame`, the frame the function runs in.
#[allow(clippy::too_many_arguments)]
fn rpc_call(
    c: &mut Cpu,
    frame: u32,
    req: u32,
    handle: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    sp0: u32,
    sp8: u32,
) -> R<()> {
    c.sw(frame, sp0 as u64);
    c.sw(frame.wrapping_add(8), sp8 as u64);
    let _ = call_regs(c, DIRTY_RPC_CALL, &[sx(req), 1, handle, a3, t0, t1, 0, 0])?;
    Ok(())
}

// --- NetGameLinkCreate. ------------------------------------------------------------------------

/// `NetGameLink* NetGameLinkCreate(commRef, _, n)` (0x3e66f0): allocate and zero a link block of
/// `n + 0x394` bytes, lay out the receive buffer, stats area and send-read word inside it (64-byte
/// aligned), write them back to memory and ask the IOP for the link with the block as the
/// reply's destination. Returns the block.
pub fn net_game_link_create(c: &mut Cpu, comm_ref: u64, n: u64) -> R<u64> {
    with_frame(c, 0x70, |c, frame| {
        let size = sx((n as u32).wrapping_add(LINK_EXTRA));
        let block = call_regs(c, NET_RPC_ALLOC, &[size])?;
        let _ = call_regs(c, MEMSET, &[block, 0, size])?;
        let b = block as u32;
        let recv_buf = b.wrapping_add(0x1bf) & !0x3f;
        wr32(c, b.wrapping_add(L_RECV_BUF), recv_buf);
        wr32(c, b.wrapping_add(L_STATSTATE), 0xffff_ffff);
        let stats = recv_buf.wrapping_add(n as u32).wrapping_add(0x3f) & !0x3f;
        wr32(c, b.wrapping_add(L_RECV_SIZE), n as u32);
        wr32(c, b.wrapping_add(L_SEND_WINDOW), n as u32);
        wr32(c, b.wrapping_add(L_STATS), stats);
        let send_read = stats.wrapping_add(0x18f) & !0x3f;
        wr32(c, b.wrapping_add(L_SEND_READPOS), send_read);
        let _ = call_regs(c, SYNC_DCACHE, &[sx(stats), STATS_SIZE as u64])?;
        let recv_size = rd32(c, b.wrapping_add(L_RECV_SIZE));
        let _ = call_regs(c, SYNC_DCACHE, &[sx(recv_buf), sx(recv_size)])?;
        let _ = call_regs(c, SYNC_DCACHE, &[sx(send_read), 4])?;
        let req = frame.wrapping_add(0x10);
        put_request(c, req, TAG_GMLK, CODE_CREA);
        rpc_call(
            c,
            frame,
            req,
            comm_ref,
            n,
            sx(b.wrapping_add(L_SEND_READPOS)),
            4,
            1,
            b,
        )?;
        Ok(block)
    })
}

// --- NetGameLink_CheckRecvBuf. -----------------------------------------------------------------

/// `int NetGameLink_CheckRecvBuf(buf, int* len)` (0x3f4ea0) as an owned result: the fill id of
/// the shared receive block at `buf` and, with a valid one, its length. The block starts with a
/// header (pointer to its trailer, `+8` the fill id, `+0xc` the length of at most 0x8000 bytes);
/// the trailer sits 16-byte aligned after the data and points back at the header with the same
/// fill id. Errors: -1 (no header, bad length), -2 (no matching trailer), -3 (fill ids differ).
fn check_recv_buf_value(c: &mut Cpu, buf: u32) -> (i32, Option<u32>) {
    let uncached = |a: u32| (a & UNCACHED_MASK) | UNCACHED_BASE;
    let head = uncached(buf);
    let trailer_ptr = rd32(c, head);
    if trailer_ptr == 0 {
        return (-1, None);
    }
    let len = rd32(c, head.wrapping_add(0xc));
    if (len as i32) < 0 || len > 0x8000 {
        return (-1, None);
    }
    let fill = rd32(c, head.wrapping_add(8));
    let end = head.wrapping_add((len.wrapping_add(0xf) & 0x7fff_fff0).wrapping_add(0x10));
    let trailer = uncached(trailer_ptr);
    if trailer != end {
        return (-2, None);
    }
    let back = uncached(rd32(c, trailer));
    if back != head {
        return (-2, None);
    }
    if fill != rd32(c, trailer.wrapping_add(8)) {
        return (-3, None);
    }
    (fill as i32, Some(len))
}

// --- NetGameLinkRecv. --------------------------------------------------------------------------

/// `long NetGameLinkRecv(NetGameLink* link, void* out, long n)` (0x3e6b10): deliver received
/// data. With no data cursor (`+0x164 < 0`) look at the shared block: a new fill id resets the
/// cursors (read 0x10, write length + 0x10). With data queued: `n == 1` peeks one packet into
/// `out` and returns its length, `n >= queued` copies the rest of the block into `out` and
/// returns the byte count, else nothing. When the cursors meet, reset them, stamp the tick and
/// ask the IOP to refill the buffer. The stack cell at `frame+0x14` holds `out` for
/// `NetGameLink_PeekPacket` (a register-level callee reached by address).
pub fn net_game_link_recv(c: &mut Cpu, link: u32, out: u32, n: u64) -> R<u64> {
    with_frame(c, 0x60, |c, frame| {
        let out_cell = frame.wrapping_add(0x14);
        c.sw(out_cell, out as u64);
        let mut ret: u64 = 0;
        if (rd32(c, link.wrapping_add(L_RECV_WRITE)) as i32) < 0 {
            let buf = rd32(c, link.wrapping_add(L_RECV_BUF));
            let (fill, len) = check_recv_buf_value(c, buf);
            if let (true, Some(len)) = (fill >= 0, len) {
                if fill as u32 != rd32(c, link.wrapping_add(L_FILL_ID)) {
                    wr32(c, link.wrapping_add(L_RECV_READ), 0x10);
                    wr32(c, link.wrapping_add(L_FILL_ID), fill as u32);
                    wr32(c, link.wrapping_add(L_RECV_WRITE), len.wrapping_add(0x10));
                }
            }
        }
        let read = rd32(c, link.wrapping_add(L_RECV_READ));
        let write = rd32(c, link.wrapping_add(L_RECV_WRITE));
        if (read as i32) < (write as i32) {
            let rem = sx(write.wrapping_sub(read));
            if n == 1 {
                let _ = call_regs(c, NET_GAME_LINK_PEEK_PACKET, &[sx(link), sx(out_cell)])?;
                let dest = rd32(c, out_cell);
                ret = c.lh(dest);
                let read_now = rd32(c, link.wrapping_add(L_RECV_READ));
                wr32(
                    c,
                    link.wrapping_add(L_RECV_READ),
                    read_now.wrapping_add(ret as u32),
                );
            } else if (n as i64) >= (rem as i64) {
                ret = rem;
                let src = (rd32(c, link.wrapping_add(L_RECV_BUF)).wrapping_add(read)
                    & UNCACHED_MASK)
                    | UNCACHED_BASE;
                let dest = c.lw(out_cell);
                let _ = call_regs(c, MEMCPY, &[dest, src as u64, rem])?;
                let write_now = rd32(c, link.wrapping_add(L_RECV_WRITE));
                wr32(c, link.wrapping_add(L_RECV_READ), write_now);
            }
        }
        if rd32(c, link.wrapping_add(L_RECV_READ)) == rd32(c, link.wrapping_add(L_RECV_WRITE)) {
            wr32(c, link.wrapping_add(L_RECV_READ), 0);
            wr32(c, link.wrapping_add(L_RECV_WRITE), 0xffff_ffff);
            let tick = call_regs(c, NET_TICK, &[])?;
            wr32(c, link.wrapping_add(L_TICK), tick as u32);
            let _ = call_regs(
                c,
                DIRTY_RPC_INIT_REQUEST,
                &[sx(RPC_RECV_REQUEST), TAG_GMLK as u64, CODE_RECV as u64],
            )?;
            let handle = c.lw(link.wrapping_add(L_INTOPREF));
            let recv_buf = c.lw(link.wrapping_add(L_RECV_BUF));
            rpc_call(c, frame, RPC_RECV_REQUEST, handle, recv_buf, 0, 0, 0, 0)?;
        }
        Ok(ret)
    })
}

// --- NetGameLinkControl. -----------------------------------------------------------------------

/// `int NetGameLinkControl(NetGameLink* link, long selector, int value)` (0x3e6d78): the
/// `'gmlk'`/`'ctrl'` request with `value` lent as a 4-byte word and the reply lent as a word
/// (the transport boundary); returns the reply.
pub fn net_game_link_control(c: &mut Cpu, link: u32, selector: u64, value: u32) -> R<u64> {
    with_frame(c, 0x60, |c, frame| {
        let value_at = frame.wrapping_add(0x10);
        let reply = frame.wrapping_add(0x14);
        c.sw(value_at, value as u64);
        let _ = call_regs(
            c,
            DIRTY_RPC_INIT_REQUEST,
            &[sx(RPC_CONTROL_REQUEST), TAG_GMLK as u64, CODE_CTRL as u64],
        )?;
        let handle = c.lw(link);
        c.sw(reply, 0);
        rpc_call(
            c,
            frame,
            RPC_CONTROL_REQUEST,
            handle,
            selector,
            sx(value_at),
            4,
            1,
            reply,
        )?;
        Ok(c.lw(reply))
    })
}

// --- NetGameUtil*. -----------------------------------------------------------------------------

/// One `'gmut'` request of the util functions: the record at `frame+0x10` (or `req_at`) and, with
/// `reply`, the reply word at `frame+0x20` (zeroed, lent, read back).
struct UtilCall {
    code: u32,
    handle: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    reply: bool,
}

fn util_call(c: &mut Cpu, frame: u32, req_at: u32, call: UtilCall) -> R<u64> {
    put_request(c, req_at, TAG_GMUT, call.code);
    let reply = frame.wrapping_add(0x20);
    if call.reply {
        c.sw(reply, 0);
    }
    rpc_call(
        c,
        frame,
        req_at,
        call.handle,
        call.a3,
        call.t0,
        call.t1,
        1,
        if call.reply { reply } else { 0 },
    )?;
    Ok(if call.reply { c.lw(reply) } else { 0 })
}

fn simple_util(c: &mut Cpu, size: u32, code: u32, handle: u64, a3: u64, reply: bool) -> R<u64> {
    with_frame(c, size, |c, frame| {
        let call = UtilCall {
            code,
            handle,
            a3,
            t0: 0,
            t1: 0,
            reply,
        };
        util_call(c, frame, frame.wrapping_add(0x10), call)
    })
}

/// `int NetGameUtilCreate(void)` (0x3e6e08): `'gmut'`/`'crea'`; returns the reply.
pub fn net_game_util_create(c: &mut Cpu) -> R<u64> {
    simple_util(c, 0x40, CODE_CREA, 0, 0, true)
}

/// `void NetGameUtilDestroy(handle)` (0x3e6e70): `'gmut'`/`'dest'`.
pub fn net_game_util_destroy(c: &mut Cpu, handle: u64) -> R<()> {
    simple_util(c, 0x40, CODE_DEST, handle, 0, false).map(|_| ())
}

/// `void NetGameUtilReset(handle)` (0x3e6ed8): `'gmut'`/`'rset'`.
pub fn net_game_util_reset(c: &mut Cpu, handle: u64) -> R<()> {
    simple_util(c, 0x40, CODE_RSET, handle, 0, false).map(|_| ())
}

/// `int NetGameUtilConnect(handle, kind, address)` (0x3e6f40): `'gmut'`/`'conn'` with the kind
/// in `a3`, the address in `t0` and -1 in `t1`; returns the reply.
pub fn net_game_util_connect(c: &mut Cpu, handle: u64, kind: u64, address: u64) -> R<u64> {
    with_frame(c, 0x70, |c, frame| {
        let call = UtilCall {
            code: CODE_CONN,
            handle,
            a3: kind,
            t0: address,
            t1: u64::MAX,
            reply: true,
        };
        util_call(c, frame, frame.wrapping_add(0x10), call)
    })
}

/// `int NetGameUtilComplete(handle)` (0x3e6fc8): `'gmut'`/`'comp'`; returns the reply.
pub fn net_game_util_complete(c: &mut Cpu, handle: u64) -> R<u64> {
    simple_util(c, 0x50, CODE_COMP, handle, 0, true)
}

/// `int NetGameUtilStatus(handle, selector)` (0x3e7038): `'gmut'`/`'stat'` with the selector in
/// `a3`; returns the reply.
pub fn net_game_util_status(c: &mut Cpu, handle: u64, selector: u64) -> R<u64> {
    simple_util(c, 0x60, CODE_STAT, handle, selector, true)
}

/// `void NetGameUtilStat(handle)` (0x3e70b8): `'gmut'`/`'stat'`, no reply.
pub fn net_game_util_stat(c: &mut Cpu, handle: u64) -> R<()> {
    simple_util(c, 0x40, CODE_STAT, handle, 0, false).map(|_| ())
}

/// `void NetGameUtilWithdraw(handle)` (0x3e71b0): `'gmut'`/`'with'`.
pub fn net_game_util_withdraw(c: &mut Cpu, handle: u64) -> R<()> {
    simple_util(c, 0x40, CODE_WITH, handle, 0, false).map(|_| ())
}

/// `void NetGameUtilAdvert(util, kind, name)` (0x3e7120): format `"%s\t%s"` of the two strings
/// into a 256-byte stack buffer (lent: its pointer goes to the RPC in `t0`) and send
/// `'gmut'`/`'advt'` with the text length -1 in `t1`. The record lives at `frame+0x110`.
pub fn net_game_util_advert(c: &mut Cpu, util: u64, kind: u32, name: u32) -> R<()> {
    with_frame(c, 0x150, |c, frame| {
        let text = sprintf_guest_format(
            c,
            ADVERT_FORMAT,
            &[Arg::GuestStr(kind), Arg::GuestStr(name)],
        );
        if text.len() >= ADVERT_TEXT_BYTES {
            // The old `sprintf` ran over the buffer into the request record.
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "NetGameUtilAdvert: the advert text overruns its buffer",
            );
            return Ok(());
        }
        let buf = frame.wrapping_add(0x10);
        for (i, b) in text.iter().enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        c.sb(buf.wrapping_add(text.len() as u32), 0);
        let call = UtilCall {
            code: CODE_ADVT,
            handle: util,
            a3: 0,
            t0: sx(buf),
            t1: u64::MAX,
            reply: false,
        };
        util_call(c, frame, frame.wrapping_add(0x110), call).map(|_| ())
    })
}

/// `int NetGameUtilLocate(util, _, name)` (0x3e7218): `'gmut'`/`'loca'` for `name` (the empty
/// string when null) with -1 in `t1`; returns the reply.
pub fn net_game_util_locate(c: &mut Cpu, util: u64, name: u64) -> R<u64> {
    with_frame(c, 0x60, |c, frame| {
        let name = if name == 0 { sx(EMPTY_NAME) } else { name };
        let call = UtilCall {
            code: CODE_LOCA,
            handle: util,
            a3: 0,
            t0: name,
            t1: u64::MAX,
            reply: true,
        };
        util_call(c, frame, frame.wrapping_add(0x10), call)
    })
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

fn a_net_game_link_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_destroy(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_net_game_link_copy_stats(c: &mut Cpu) {
    let link = c.lw(c.g[SP][0] as u32) as u32;
    net_game_link_copy_stats(c, link);
    c.g[V0][0] = 0;
    ret(c);
}

fn a_net_game_link_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_status(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_net_game_link_peek_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_peek_packet(c, arg(c, 0), arg64(c, 1));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_net_game_link_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_send(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_net_game_link_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_create(c, arg64(c, 0), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_net_game_link_recv(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_recv(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_net_game_link_control(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_control(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_net_game_util_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_create(c);
    done_u64(c, ra, r);
}

fn a_net_game_util_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_destroy(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_net_game_util_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_net_game_util_connect(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_connect(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_net_game_util_complete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_complete(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_net_game_util_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_status(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_net_game_util_stat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_stat(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_net_game_util_advert(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_advert(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_net_game_util_withdraw(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_withdraw(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_net_game_util_locate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_locate(c, arg64(c, 0), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_67f8, a_net_game_link_destroy, "NetGameLinkDestroy"),
    (
        0x003e_6878,
        a_net_game_link_copy_stats,
        "NetGameLink_CopyStats",
    ),
    (0x003e_6958, a_net_game_link_status, "NetGameLinkStatus"),
    (
        0x003e_6a70,
        a_net_game_link_peek_packet,
        "NetGameLink_PeekPacket",
    ),
    (0x003e_6c80, a_net_game_link_send, "NetGameLinkSend"),
    (0x003e_66f0, a_net_game_link_create, "NetGameLinkCreate"),
    (0x003e_6b10, a_net_game_link_recv, "NetGameLinkRecv"),
    (0x003e_6d78, a_net_game_link_control, "NetGameLinkControl"),
    (0x003e_6e08, a_net_game_util_create, "NetGameUtilCreate"),
    (0x003e_6e70, a_net_game_util_destroy, "NetGameUtilDestroy"),
    (0x003e_6ed8, a_net_game_util_reset, "NetGameUtilReset"),
    (0x003e_6f40, a_net_game_util_connect, "NetGameUtilConnect"),
    (0x003e_6fc8, a_net_game_util_complete, "NetGameUtilComplete"),
    (0x003e_7038, a_net_game_util_status, "NetGameUtilStatus"),
    (0x003e_70b8, a_net_game_util_stat, "NetGameUtilStat"),
    (0x003e_7120, a_net_game_util_advert, "NetGameUtilAdvert"),
    (0x003e_71b0, a_net_game_util_withdraw, "NetGameUtilWithdraw"),
    (0x003e_7218, a_net_game_util_locate, "NetGameUtilLocate"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `lobbyapi`).
    const GATE: u32 = DATA + 0x27c0;
    const MAGIC: u32 = 0x5e21_000d;

    // Journal words: DATA + 0x10000 .. 0x10200.
    const JOURNAL: u32 = DATA + 0x10000;
    const J_INIT: u32 = 0x00; // a0..a2 (3 x 8)
    const J_CALL: u32 = 0x40; // a0..a3, t0..t3 (8 x 8)
    const J_CALL_SP0: u32 = 0x80; // caller sp+0 word
    const J_CALL_SP8: u32 = 0x88; // caller sp+8 word
    const J_FREE: u32 = 0xa0; // a0
    const J_MEMCPY: u32 = 0xc0; // a0..a3 (4 x 8)
    const RESULT: u32 = DATA + 0x10400;

    // Fixture objects: DATA + 0x20000 .. 0x30000.
    const LINK: u32 = DATA + 0x20000;
    const STATS_SRC: u32 = DATA + 0x22000;
    const OUT_CELL: u32 = DATA + 0x24000;
    const DEST: u32 = DATA + 0x25000;
    const RECV_BUF: u32 = DATA + 0x26000;
    const SEND_BUF: u32 = DATA + 0x27000;
    const CONSUMED: u32 = DATA + 0x28000;

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_dirty_rpc_init_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dirty_rpc_init_request),
                ssx3_ee::s14::f_003f4c98__generated,
            );
        }
        for (i, reg) in [A0, A1, A2].into_iter().enumerate() {
            let v = c.g[reg][0];
            c.bus.write64(JOURNAL + J_INIT + 8 * i as u32, v);
        }
        answer(c, 0);
    }

    fn fake_dirty_rpc_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dirty_rpc_call),
                ssx3_ee::s14::f_003f4c68__generated,
            );
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(JOURNAL + J_CALL + 8 * i as u32, c.g[reg][0]);
        }
        let sp = c.g[SP][0] as u32;
        let stack0 = c.lw(sp);
        let stack8 = c.lw(sp.wrapping_add(8));
        c.bus.write64(JOURNAL + J_CALL_SP0, stack0);
        c.bus.write64(JOURNAL + J_CALL_SP8, stack8);
        answer(c, 0);
    }

    fn fake_net_rpc_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_net_rpc_free),
                ssx3_ee::s06::f_00256bd8__generated,
            );
        }
        c.bus.write64(JOURNAL + J_FREE, c.g[A0][0]);
        answer(c, 0x1357_9bdf);
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus
                .write64(JOURNAL + J_MEMCPY + 8 * i as u32, c.g[reg][0]);
        }
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4C98),
                fake_dirty_rpc_init_request,
                prev_cell(fake_dirty_rpc_init_request),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F4C68),
                fake_dirty_rpc_call,
                prev_cell(fake_dirty_rpc_call),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256BD8),
                fake_net_rpc_free,
                prev_cell(fake_net_rpc_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- NetGameLinkDestroy. ------------------------------------------------------------------
    // Branches: handle word positive/negative, whole 64-bit link forwarded to NetRpcFree,
    // full 64-bit handle sign extension in the RPC call arguments.

    fn old_destroy(c: &mut Cpu) {
        ssx3_ee::s14::f_003e67f8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_destroy(c: &mut Cpu) {
        a_net_game_link_destroy(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn net_game_link_destroy_boundary() {
        fakes::boundary(old_destroy, new_destroy, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3e67f8, 0);
            c.pc = 0x003e_67f8;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            fill(c, &mut r, LINK, 0x20);
            let handle = match seed % 4 {
                0 => 0x1234_5678u32,
                1 => 0xffff_fffeu32,
                2 => 0x8000_0001u32,
                _ => r.next_u32(),
            };
            c.bus.write32(LINK, handle);
            let hi = match seed % 3 {
                0 => 0u64,
                1 => 0xffff_ffff_0000_0000u64,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = hi | LINK as u64;
        });
    }

    // --- NetGameLink_CopyStats. ---------------------------------------------------------------
    // Branches: aligned path, unaligned path (destination linked at +4 and/or unaligned source),
    // overlapping source == destination, wrap-safe loop extent, state word cleared, return 0.
    // (Leaf: no fake calls; boundary_mapped with the kernel map and no skipped ranges.)

    fn old_copy_stats(c: &mut Cpu) {
        ssx3_ee::s14::f_003e6878__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_copy_stats(c: &mut Cpu) {
        a_net_game_link_copy_stats(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn net_game_link_copy_stats_boundary() {
        fakes::boundary_mapped(
            old_copy_stats,
            new_copy_stats,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3e6878, 0);
                c.pc = 0x003e_6878;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * 120 + 8 * seed));
                fill(c, &mut r, STATS_SRC, 0x60);
                fill(c, &mut r, LINK, 0x60);
                let link = LINK + ((seed % 2) * 4);
                let src_field = match seed % 6 {
                    0 => STATS_SRC,
                    1 => STATS_SRC + 1,
                    2 => STATS_SRC + 4,
                    3 => STATS_SRC + 7,
                    4 => link.wrapping_add(8),
                    _ => STATS_SRC + 2,
                };
                let src_field = src_field | if seed % 5 == 0 { 0x1000_0000 } else { 0 };
                c.bus.write32(link.wrapping_add(L_STATS), src_field);
                c.bus.write32(link.wrapping_add(L_STATSTATE), r.next_u32());
                let sp = c.g[SP][0] as u32;
                c.bus.write32(sp, link);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- NetGameLinkStatus. -------------------------------------------------------------------
    // Branches: state -1 (first/blocking request + CopyStats), state 0 (idle/asynchronous
    // request with callback on the stack), busy states 1 and 0x8000_0000 (no calls, returns
    // link+8); full 64-bit sign extension of the handle and stats fields in RPC arguments.

    fn old_status(c: &mut Cpu) {
        ssx3_ee::s14::f_003e6958__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_status(c: &mut Cpu) {
        a_net_game_link_status(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn net_game_link_status_boundary() {
        fakes::boundary(old_status, new_status, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3e6958, 0);
            c.pc = 0x003e_6958;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            fill(c, &mut r, STATS_SRC, 0x60);
            fill(c, &mut r, LINK, 0x60);
            let link = LINK;
            let state = match seed % 4 {
                0 => 0xffff_ffffu32,
                1 => 0u32,
                2 => 1u32,
                _ => 0x8000_0000u32,
            };
            c.bus.write32(link.wrapping_add(L_STATSTATE), state);
            let handle = match seed % 3 {
                0 => 0x8000_0000u32,
                1 => 0xffff_ffffu32,
                _ => r.next_u32(),
            };
            c.bus.write32(link.wrapping_add(L_INTOPREF), handle);
            let stat_field = STATS_SRC | if seed % 2 == 0 { 0 } else { 0x8000_0000 };
            c.bus.write32(link.wrapping_add(L_STATS), stat_field);
            let hi = match seed % 3 {
                0 => 0u64,
                1 => 0xffff_ffff_0000_0000u64,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = hi | link as u64;
        });
    }

    // --- NetGameLink_PeekPacket. --------------------------------------------------------------
    // Branches: no out pointer, empty queue (read == write and read > write), non-empty aligned
    // (header copied and memcpy with aligned src/dst), non-empty unaligned source/destination
    // (lwl/lwr + swl/swr), non-empty negative cursors; *out clearing leaves the upper word.

    fn old_peek(c: &mut Cpu) {
        ssx3_ee::s14::f_003e6a70__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_peek(c: &mut Cpu) {
        a_net_game_link_peek_packet(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn net_game_link_peek_packet_boundary() {
        fakes::boundary(old_peek, new_peek, 60, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3e6a70, 0);
            c.pc = 0x003e_6a70;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            fill(c, &mut r, LINK, 0x60);
            fill(c, &mut r, RECV_BUF, 0x60);
            fill(c, &mut r, DEST, 0x40);
            fill(c, &mut r, OUT_CELL, 4);
            let link = LINK;
            let recv_field = RECV_BUF | if seed % 3 == 0 { 0x1000_0000 } else { 0 };
            c.bus.write32(link.wrapping_add(L_RECV_BUF), recv_field);
            let category = seed % 6;
            let (read, write) = match category {
                0 | 1 => (0x10u32, 0x10u32),           // empty (==)
                2 => (0x20u32, 0x10u32),               // empty (read > write)
                3 => (0x20u32, 0x20u32 + 0x40u32),     // non-empty aligned
                4 => (0x11u32, 0x11u32 + 0x40u32),     // non-empty unaligned
                _ => (0xffff_fff8u32, 0x0000_0008u32), // non-empty, signed cursors
            };
            c.bus.write32(link.wrapping_add(L_RECV_READ), read);
            c.bus.write32(link.wrapping_add(L_RECV_WRITE), write);
            c.g[A0][0] = sx(link);
            if category >= 3 {
                // Deterministic 4-byte packet head at the queued read offset, with a negative
                // halfword in some seeds to exercise the sign-extended memcpy length.
                let head: u32 = if (seed / 8) % 2 == 0 {
                    0x0004_0100
                } else {
                    0x0044_8000
                };
                for i in 0..4u32 {
                    let at = RECV_BUF.wrapping_add(read).wrapping_add(i);
                    c.bus.write8(at, (head >> (8 * i)) as u8);
                }
                let dest = DEST + if category == 4 { (seed % 4) as u32 } else { 0 };
                let dest = dest | if seed % 7 == 0 { 0x8000_0000 } else { 0 };
                c.bus.write32(OUT_CELL, dest);
                let out_hi = match seed % 3 {
                    0 => 0u64,
                    1 => 0xffff_ffff_0000_0000u64,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.g[A1][0] = out_hi | OUT_CELL as u64;
            } else if category == 0 {
                c.g[A1][0] = 0;
            } else {
                c.g[A1][0] = (if seed % 2 == 0 {
                    0u64
                } else {
                    0xffff_ffff_0000_0000u64
                }) | OUT_CELL as u64;
            }
        });
    }

    // --- NetGameLinkSend. ---------------------------------------------------------------------
    // Branches: len == 1 header fixup (writes the rounded halfword), send window room
    // (success: bumps sent, resolves+send RPC) versus full (returns 0), signed 32-bit avail
    // wrap, full 64-bit len compare (noncanonical upper word and -1), whole 64-bit buf/len
    // forwarded in the RPC register lanes, unaligned consumed-word read (pointer low bits).

    fn old_send(c: &mut Cpu) {
        ssx3_ee::s14::f_003e6c80__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_send(c: &mut Cpu) {
        a_net_game_link_send(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn net_game_link_send_boundary() {
        fakes::boundary(old_send, new_send, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3e6c80, 0);
            c.pc = 0x003e_6c80;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            fill(c, &mut r, LINK, 0x80);
            fill(c, &mut r, SEND_BUF, 0x40);
            fill(c, &mut r, CONSUMED, 0x40);
            let link = LINK;
            let consumed_addr = CONSUMED + (seed % 4) as u32;
            let (window, sent, consumed): (u32, u32, u32) = match seed % 8 {
                0 => (0x1000, 0x100, 0x80),             // plenty of room
                1 => (0x100, 0x200, 0x180),             // 0x80 bytes room
                2 => (0, 0, 0),                         // zero window
                3 => (0xffff_ffff, 0, 0),               // negative available
                4 => (0x100, 0xffff_fff0, 0xffff_fff8), // wrap-around available 0x108
                5 => (0x2000, 0, 0x8000_0000),          // signed wrap negative
                6 => (0, 0, 0xffff_ffff),               // available == -1
                _ => (r.next_u32(), r.next_u32(), r.next_u32()),
            };
            for i in 0..4u32 {
                c.bus
                    .write8(consumed_addr.wrapping_add(i), (consumed >> (8 * i)) as u8);
            }
            let read_field = consumed_addr | if seed % 3 == 0 { 0x1000_0000 } else { 0 };
            c.bus.write32(link.wrapping_add(L_SEND_READPOS), read_field);
            c.bus.write32(link.wrapping_add(L_SEND_WINDOW), window);
            c.bus.write32(link.wrapping_add(L_SEND_POS), sent);
            let handle = match seed % 3 {
                0 => 0x8000_0000u32,
                1 => 0xffff_ffffu32,
                _ => r.next_u32(),
            };
            c.bus.write32(link.wrapping_add(L_INTOPREF), handle);
            let len: u64 = match (seed / 8) % 5 {
                0 => 1,
                1 => 0,
                2 => 4,
                3 => (1u64 << 32) | 4,
                _ => u64::MAX,
            };
            let buf = SEND_BUF as u64
                | if seed % 4 == 0 {
                    0xffff_ffff_0000_0000
                } else {
                    0
                };
            c.g[A0][0] = sx(link);
            c.g[A1][0] = buf;
            c.g[A2][0] = len;
        });
    }
}

// --- Tests of the request-record functions (cluster n47, list d1). ------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod record_tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, fold, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (inside the `lobbyapi` gate row, past the first word).
    const GATE: u32 = DATA + 0x27c8;
    const MAGIC: u32 = 0x5e47_0d01;

    // Configuration words: DATA + 0x2c00.
    const CFG_T0KIND: u32 = DATA + 0x2c00; // 0 none, 1 the word at t0, 2 the C string at t0
    const CFG_FOLDING: u32 = DATA + 0x2c04; // a folded producer runs: callees run real code
    const CFG_BLOCK: u32 = DATA + 0x2c08; // what the allocator answers
    const CFG_TICK: u32 = DATA + 0x2c0c; // what NetTick answers

    // The `DirtyRpc_Call` journal and the result word.
    const J: u32 = DATA + 0x10800;
    const RESULT: u32 = DATA + 0x10c00;

    // Fixture objects: DATA + 0x40000 ...
    const TABLE: u32 = DATA + 0x40000;
    const LINK: u32 = DATA + 0x41000;
    const BLOCK: u32 = DATA + 0x44000;
    const RECV: u32 = DATA + 0x46000;
    const DEST: u32 = DATA + 0x48000;
    const TEXT: u32 = DATA + 0x4a000;
    const REC: u32 = DATA + 0x4c000;

    fn stacky(v: u64) -> bool {
        let sp = crate::difftest::SP;
        (sp.wrapping_sub(0x4000)..sp).contains(&(v as u32))
    }

    /// A stack pointer is a different address in the two runs' frames only by layout: count them
    /// as one value in the journal.
    fn norm(v: u64) -> u64 {
        if stacky(v) {
            0x5ac0
        } else {
            v
        }
    }

    fn ra_return(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        ra_return(c);
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    /// `DirtyRpc_InitRequest`: a record on the stack is the typed side's owned [`RpcRequest`]
    /// (no call there), so the real body runs folded; a static block runs for real, logged.
    fn fake_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_init), ssx3_ee::s14::f_003f4c98__generated);
        }
        if stacky(c.g[A0][0]) {
            c.bus.write32(CFG_FOLDING, 1);
            fold(c, ssx3_ee::s14::f_003f4c98__generated);
            c.bus.write32(CFG_FOLDING, 0);
        } else {
            ssx3_ee::s14::f_003f4c98__generated(c);
        }
    }

    /// `DirtyRpc_Call`: journals the register lanes, the stack words, the request record and
    /// what `t0` points at (stack pointers as one value), and stores a reply word through the
    /// pointer of a synchronous call.
    fn fake_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_call), ssx3_ee::s14::f_003f4c68__generated);
        }
        let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, reg) in regs.into_iter().enumerate() {
            let v = norm(c.g[reg][0]);
            c.bus.write64(J + 8 * i as u32, v);
        }
        let sp = c.g[SP][0] as u32;
        let sp0 = c.lw(sp);
        let sp8 = c.lw(sp.wrapping_add(8));
        c.bus.write64(J + 0x40, norm(sp0));
        c.bus.write64(J + 0x48, norm(sp8));
        let rec = c.g[A0][0] as u32;
        for i in 0..4 {
            let w = c.bus.read32(rec.wrapping_add(4 * i));
            c.bus.write32(J + 0x50 + 4 * i, w);
        }
        let t0 = c.g[T0][0] as u32;
        match c.bus.read32(CFG_T0KIND) {
            1 => {
                let w = c.bus.read32(t0);
                c.bus.write32(J + 0x60, w);
            }
            2 => {
                for i in 0..0x100u32 {
                    let b = c.bus.read8(t0.wrapping_add(i));
                    c.bus.write8(J + 0x80 + i, b);
                    if b == 0 {
                        break;
                    }
                }
            }
            _ => {}
        }
        if sp0 == 1 && sp8 != 0 {
            let seed = norm(c.g[A2][0]) ^ norm(c.g[A3][0]).rotate_left(7) ^ norm(c.g[T0][0]);
            let reply = fakes::mix(seed ^ 0x9e37) as u32;
            c.sw(sp8 as u32, reply as u64);
        }
        answer(c, 0);
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s06::f_00256bb0__generated,
            );
        }
        let p = c.bus.read32(CFG_BLOCK);
        answer(c, sx(p));
    }

    fn fake_sync(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_sync), ssx3_ee::s14::f_003f4e80__generated);
        }
        answer(c, 0);
    }

    fn fake_tick(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_tick), ssx3_ee::s14::f_003f4de8__generated);
        }
        let t = c.bus.read32(CFG_TICK);
        answer(c, sx(t));
    }

    /// `NetGameLink_CheckRecvBuf` is the typed side's owned core: the old body's call runs folded.
    fn fake_check(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_check),
                ssx3_ee::s14::f_003f4ea0__generated,
            );
        }
        c.bus.write32(CFG_FOLDING, 1);
        fold(c, ssx3_ee::s14::f_003f4ea0__generated);
        c.bus.write32(CFG_FOLDING, 0);
    }

    /// `memcpy`: answers without copying, except inside a folded producer.
    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        if c.bus.read32(CFG_FOLDING) != 0 {
            return ssx3_ee::s15::f_0041605c__generated(c);
        }
        let dest = c.g[A0][0];
        answer(c, dest);
    }

    /// `sprintf` is the owned printf core on the typed side: the old call runs folded.
    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        c.bus.write32(CFG_FOLDING, 1);
        fold(c, ssx3_ee::s15::f_00417828__generated);
        c.bus.write32(CFG_FOLDING, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_one {
                ($module:ident, $slot:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$module::$slot),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            hook_one!(s14, OVERRIDE_003F4C98, fake_init);
            hook_one!(s14, OVERRIDE_003F4C68, fake_call);
            hook_one!(s06, OVERRIDE_00256BB0, fake_alloc);
            hook_one!(s14, OVERRIDE_003F4E80, fake_sync);
            hook_one!(s14, OVERRIDE_003F4DE8, fake_tick);
            hook_one!(s14, OVERRIDE_003F4EA0, fake_check);
            hook_one!(s15, OVERRIDE_0041605C, fake_memcpy);
            hook_one!(s15, OVERRIDE_00417828, fake_sprintf);
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. ----------------------------------------------------------------------------

    /// A machine at `entry`, the fakes armed, and the stack window below `sp` zeroed (the old
    /// bodies read uninitialised stack words the native code starts as zero). `image` loads the
    /// game's data (the `sprintf` format text and tables) first.
    fn base(c: &mut Cpu, seed: u32, entry: u32, image: bool) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        if image {
            elf_image(c);
        }
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        for i in 0..0x100u32 {
            c.bus.write32(crate::difftest::SP - 0x400 + 4 * i, 0);
        }
        r
    }

    /// The transport's service table: six entries (or none), decoys that match only the tag or
    /// only the code, and on even seeds an entry for `tag`/`code`.
    fn services(c: &mut Cpu, r: &mut Rng, seed: u32, tag: u32, code: u32) {
        let n = 6u32;
        let end = if seed % 5 == 4 {
            TABLE
        } else {
            TABLE + 0x10 * n
        };
        c.bus.write32(RPC_STATE + SERVICES_BEGIN, TABLE);
        c.bus.write32(RPC_STATE + SERVICES_END, end);
        fill(c, r, TABLE, n * 4);
        c.bus.write32(TABLE + 4, tag);
        c.bus.write32(TABLE + 8, code ^ 1);
        c.bus.write32(TABLE + 0x14, tag ^ 0x100);
        c.bus.write32(TABLE + 0x18, code);
        if seed % 2 == 0 {
            let at = TABLE + 0x10 * (2 + (seed / 2) % 4);
            c.bus.write32(at + 4, tag);
            c.bus.write32(at + 8, code);
        }
    }

    fn handle64(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.g[A0][0] = match seed % 4 {
            0 => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            1 => 0,
            2 => u64::MAX,
            _ => sx(0x8000_0000),
        };
    }

    macro_rules! value_pair {
        ($old:ident, $new:ident, $generated:path, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                $generated(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// A util function with a handle in `a0`: `a1`/`a2` stay scrambled 64-bit values.
    fn util_setup(c: &mut Cpu, seed: u32, entry: u32, code: u32, t0kind: u32) -> Rng {
        let mut r = base(c, seed, entry, false);
        services(c, &mut r, seed, TAG_GMUT, code);
        c.bus.write32(CFG_T0KIND, t0kind);
        handle64(c, &mut r, seed);
        r
    }

    // --- The request core. --------------------------------------------------------------------
    // Branches: a record resolved for the tag/code with a live slot (kept: 0); slot negative, at
    // the limit (129), cookie of the entry different, entry tag different; tag different; code
    // different; fresh record; table entry found (slot and cookie copied: 1) and not found (both
    // zeroed: -1); empty table.

    fn a_resolve(c: &mut Cpu) {
        let at = c.g[A0][0] as u32;
        let tag = c.g[A1][0] as u32;
        let code = c.g[A2][0] as u32;
        let mut req = RpcRequest::load(c, at);
        let v = req.resolve(c, tag, code);
        req.store(c, at);
        c.g[V0][0] = sx(v as u32);
        ret(c);
    }

    value_pair!(
        old_resolve,
        new_resolve,
        ssx3_ee::s14::f_003f4c98__generated,
        a_resolve
    );

    #[test]
    fn rpc_request_resolve_boundary() {
        fakes::boundary_mapped(
            old_resolve,
            new_resolve,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x3f4c98, 0);
                c.pc = 0x003f_4c98;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                fill(c, &mut r, TABLE, 129 * 4 + 8);
                let tag = r.next_u32() | 1;
                let code = r.next_u32() | 1;
                let entries = 1 + (seed / 8) % 7;
                c.bus.write32(RPC_STATE + SERVICES_BEGIN, TABLE);
                let end = if seed % 11 == 10 {
                    TABLE
                } else {
                    TABLE + 0x10 * entries
                };
                c.bus.write32(RPC_STATE + SERVICES_END, end);
                if (seed / 8) % 2 == 0 {
                    let at = TABLE + 0x10 * ((seed / 16) % entries);
                    c.bus.write32(at + 4, tag);
                    c.bus.write32(at + 8, code);
                }
                let slot = r.next_u32() % 129;
                let cookie = r.next_u32();
                let entry = TABLE + 0x10 * slot;
                let (rs, rt, rc, rk) = match seed % 8 {
                    0 => {
                        c.bus.write32(entry + 4, tag);
                        c.bus.write32(entry + 0xc, cookie);
                        (slot, tag, code, cookie)
                    }
                    1 => {
                        c.bus.write32(entry + 4, tag);
                        c.bus.write32(entry + 0xc, cookie ^ 1);
                        (slot, tag, code, cookie)
                    }
                    2 => (0xffff_fff0, tag, code, cookie),
                    3 => (129, tag, code, cookie),
                    4 => (slot, tag ^ 8, code, cookie),
                    5 => (slot, tag, code ^ 8, cookie),
                    6 => (0, 0, 0, 0),
                    _ => {
                        c.bus.write32(entry + 4, tag ^ 2);
                        c.bus.write32(entry + 0xc, cookie);
                        (slot, tag, code, cookie)
                    }
                };
                c.bus.write32(REC, rs);
                c.bus.write32(REC + 4, rt);
                c.bus.write32(REC + 8, rc);
                c.bus.write32(REC + 0xc, rk);
                c.g[A0][0] = sx(REC);
                c.g[A1][0] = sx(tag);
                c.g[A2][0] = sx(code);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- NetGameLinkCreate. -------------------------------------------------------------------
    // Branches: block pointers aligned and misaligned to 4 (the 64-byte layout rounding), buffer
    // sizes with a high word in `n` (only the low word sizes the block, all of `n` goes to the
    // RPC), the request resolved with and without a table entry, an empty table.

    value_pair!(
        old_link_create,
        new_link_create,
        ssx3_ee::s14::f_003e66f0__generated,
        a_net_game_link_create
    );

    #[test]
    fn net_game_link_create_boundary() {
        fakes::boundary(old_link_create, new_link_create, 40, &|c, seed| {
            let mut r = base(c, seed, 0x003e_66f0, false);
            services(c, &mut r, seed, TAG_GMLK, CODE_CREA);
            c.bus.write32(CFG_BLOCK, BLOCK + (seed % 4) * 4);
            c.g[A2][0] = match seed % 5 {
                0 => 0x100,
                1 => 0x1c0,
                2 => 0x234,
                3 => 0x1_0000_0100,
                _ => 0x3c1,
            };
        });
    }

    // --- NetGameLinkRecv. ---------------------------------------------------------------------
    // `seed % 12` the case, `seed / 12` the variant. Cases: 0 cursors met at once (reset, tick,
    // refill request); 1 one packet peeked (n == 1); 2 n >= queued (copy: n with a high word,
    // large); 3 n < queued (nothing: n = 0x3f, -1, 2); 4 no data cursor and a new fill id
    // (cursors set; then copy or peek by variant); 5 same fill id (nothing); 6 no header; 7
    // negative length; 8 length over 0x8000; 9 trailer elsewhere; 10 trailer points elsewhere;
    // 11 fill ids differ. The receive pointer with and without its uncached bit.
    // The queued bytes are copied by a fake `memcpy` that answers without copying (both sides).

    value_pair!(
        old_link_recv,
        new_link_recv,
        ssx3_ee::s14::f_003e6b10__generated,
        a_net_game_link_recv
    );

    #[test]
    fn net_game_link_recv_boundary() {
        fakes::boundary(old_link_recv, new_link_recv, 144, &|c, seed| {
            let mut r = base(c, seed, 0x003e_6b10, false);
            services(c, &mut r, seed, TAG_GMLK, CODE_RECV);
            c.bus.write32(CFG_TICK, r.next_u32());
            fill(c, &mut r, LINK, 0x80);
            fill(c, &mut r, RECV, 0x200);
            fill(c, &mut r, DEST, 0x40);
            let case = seed % 12;
            let var = seed / 12;
            let alias = if var % 2 == 1 { 0x1000_0000 } else { 0 };
            c.bus.write32(LINK + L_RECV_BUF, RECV | alias);
            let seq = r.next_u32() & 0x7fff_ffff;
            let len = 0x40 * (1 + var % 3);
            let (read, write, n): (u32, u32, u64) = match case {
                0 => (0x40, 0x40, r.next_u32() as u64),
                1 => (0x20, 0x60, 1),
                2 => (
                    0x20,
                    0x60,
                    [0x40, 0x1_0000_0040, 0x7fff_ffff][(var % 3) as usize],
                ),
                3 => (0x20, 0x60, [0x3f, u64::MAX, 2][(var % 3) as usize]),
                4 => (0x30, 0xffff_ffff, if var % 2 == 0 { 0x1000 } else { 1 }),
                _ => (0x30, 0xffff_ffff, r.next_u32() as u64),
            };
            c.bus.write32(LINK + L_RECV_READ, read);
            c.bus.write32(LINK + L_RECV_WRITE, write);
            if case >= 4 {
                let off = ((len + 0xf) & 0x7fff_fff0) + 0x10;
                let tail = RECV + off;
                let tail_ptr = tail | if var % 2 == 0 { 0x1000_0000 } else { 0 };
                c.bus.write32(RECV, tail_ptr);
                c.bus.write32(RECV + 8, seq);
                c.bus.write32(RECV + 0xc, len);
                c.bus
                    .write32(tail, RECV | if var % 3 == 0 { 0x1000_0000 } else { 0 });
                c.bus.write32(tail + 8, seq);
                c.bus.write32(
                    LINK + L_FILL_ID,
                    match case {
                        4 => seq ^ 0x55,
                        _ => seq,
                    },
                );
                match case {
                    6 => c.bus.write32(RECV, 0),
                    7 => c.bus.write32(RECV + 0xc, 0xffff_fffc),
                    8 => c.bus.write32(RECV + 0xc, 0x8001),
                    9 => c.bus.write32(RECV, tail_ptr + 0x10),
                    10 => c.bus.write32(tail, RECV + 0x20),
                    11 => c.bus.write32(tail + 8, seq ^ 1),
                    _ => {}
                }
            }
            let hi = if var % 2 == 0 {
                0
            } else {
                0xffff_ffff_0000_0000
            };
            c.g[A0][0] = hi | LINK as u64;
            c.g[A1][0] = sx(DEST);
            c.g[A2][0] = n;
        });
    }

    // --- NetGameLinkControl. ------------------------------------------------------------------
    // Branches: selector and value random 64/32-bit words, the handle word read from the link,
    // the request resolved or not; the reply word lent and read back (negative replies too).

    value_pair!(
        old_link_control,
        new_link_control,
        ssx3_ee::s14::f_003e6d78__generated,
        a_net_game_link_control
    );

    #[test]
    fn net_game_link_control_boundary() {
        fakes::boundary(old_link_control, new_link_control, 48, &|c, seed| {
            let mut r = base(c, seed, 0x003e_6d78, false);
            services(c, &mut r, seed, TAG_GMLK, CODE_CTRL);
            c.bus.write32(CFG_T0KIND, 1);
            fill(c, &mut r, LINK, 0x80);
            let hi = if seed % 2 == 0 {
                0
            } else {
                0xffff_ffff_0000_0000
            };
            c.g[A0][0] = hi | LINK as u64;
        });
    }

    // --- NetGameUtil*. ------------------------------------------------------------------------
    // Common branches: the handle with 64-bit values (0, -1, 0x8000_0000 sign-extended, random),
    // the request found in the table or not (empty table, decoys by tag only and code only).

    value_pair!(
        old_util_create,
        new_util_create,
        ssx3_ee::s14::f_003e6e08__generated,
        a_net_game_util_create
    );

    #[test]
    fn net_game_util_create_boundary() {
        fakes::boundary(old_util_create, new_util_create, 32, &|c, seed| {
            util_setup(c, seed, 0x003e_6e08, CODE_CREA, 0);
        });
    }

    #[test]
    fn net_game_util_destroy_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003e6e70__generated,
            a_net_game_util_destroy,
            32,
            &|c, seed| {
                util_setup(c, seed, 0x003e_6e70, CODE_DEST, 0);
            },
        );
    }

    #[test]
    fn net_game_util_reset_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003e6ed8__generated,
            a_net_game_util_reset,
            32,
            &|c, seed| {
                util_setup(c, seed, 0x003e_6ed8, CODE_RSET, 0);
            },
        );
    }

    value_pair!(
        old_util_connect,
        new_util_connect,
        ssx3_ee::s14::f_003e6f40__generated,
        a_net_game_util_connect
    );

    #[test]
    fn net_game_util_connect_boundary() {
        fakes::boundary(old_util_connect, new_util_connect, 32, &|c, seed| {
            util_setup(c, seed, 0x003e_6f40, CODE_CONN, 0);
        });
    }

    value_pair!(
        old_util_complete,
        new_util_complete,
        ssx3_ee::s14::f_003e6fc8__generated,
        a_net_game_util_complete
    );

    #[test]
    fn net_game_util_complete_boundary() {
        fakes::boundary(old_util_complete, new_util_complete, 32, &|c, seed| {
            util_setup(c, seed, 0x003e_6fc8, CODE_COMP, 0);
        });
    }

    value_pair!(
        old_util_status,
        new_util_status,
        ssx3_ee::s14::f_003e7038__generated,
        a_net_game_util_status
    );

    #[test]
    fn net_game_util_status_boundary() {
        fakes::boundary(old_util_status, new_util_status, 32, &|c, seed| {
            util_setup(c, seed, 0x003e_7038, CODE_STAT, 0);
        });
    }

    #[test]
    fn net_game_util_stat_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003e70b8__generated,
            a_net_game_util_stat,
            32,
            &|c, seed| {
                util_setup(c, seed, 0x003e_70b8, CODE_STAT, 0);
            },
        );
    }

    #[test]
    fn net_game_util_withdraw_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003e71b0__generated,
            a_net_game_util_withdraw,
            32,
            &|c, seed| {
                util_setup(c, seed, 0x003e_71b0, CODE_WITH, 0);
            },
        );
    }

    // Locate: the name null (replaced by the empty string), a pointer, and a nonzero 64-bit
    // value with a zero low word (not null).

    value_pair!(
        old_util_locate,
        new_util_locate,
        ssx3_ee::s14::f_003e7218__generated,
        a_net_game_util_locate
    );

    #[test]
    fn net_game_util_locate_boundary() {
        fakes::boundary(old_util_locate, new_util_locate, 36, &|c, seed| {
            util_setup(c, seed, 0x003e_7218, CODE_LOCA, 0);
            c.g[A2][0] = match seed % 3 {
                0 => 0,
                1 => sx(TEXT),
                _ => 0x1_0000_0000,
            };
        });
    }

    // Advert: kind and name strings of 0..100 printable bytes (the text stays under 256 bytes;
    // a longer one halts the typed side where the old body overran its buffer into the request
    // record), unaligned pointers; the formatted text is journaled through `t0`.

    #[test]
    fn net_game_util_advert_boundary() {
        fakes::boundary(
            ssx3_ee::s14::f_003e7120__generated,
            a_net_game_util_advert,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x003e_7120, true);
                services(c, &mut r, seed, TAG_GMUT, CODE_ADVT);
                c.bus.write32(CFG_T0KIND, 2);
                handle64(c, &mut r, seed);
                let kind = TEXT + (seed % 3);
                let name = TEXT + 0x100 + (seed % 5);
                for (at, max) in [(kind, 100u32), (name, 100u32)] {
                    let n = match seed % 4 {
                        0 => 0,
                        1 => 1,
                        _ => r.next_u32() % max,
                    };
                    for i in 0..n {
                        c.bus.write8(at + i, b' ' + (r.next_u32() % 90) as u8);
                    }
                    c.bus.write8(at + n, 0);
                }
                c.g[A1][0] = sx(kind);
                c.g[A2][0] = sx(name);
            },
        );
    }
}
