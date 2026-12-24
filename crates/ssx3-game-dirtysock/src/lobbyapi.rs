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
//! - `NetGameLinkCreate` (0x003e66f0), `NetGameLinkRecv` (0x003e6b10).
//! - `NetGameUtilCreate` (0x003e6e08), `NetGameUtilDestroy` (0x003e6e70), `NetGameUtilConnect`
//!   (0x003e6f40), `NetGameUtilComplete` (0x003e6fc8), `NetGameUtilAdvert` (0x003e7120),
//!   `NetGameUtilLocate` (0x003e7218): requests to the game finder on the I/O processor.
//!
//! - `NetGameLinkControl` (0x003e6d78): the `gmlk`/`ctrl` request in the static block at
//!   `0x0051_eed8`, with the value lent as four bytes and the answer in the caller's frame.
//! - `NetGameUtilReset` (0x003e6ed8), `NetGameUtilStatus` (0x003e7038), `NetGameUtilStat`
//!   (0x003e70b8), `NetGameUtilWithdraw` (0x003e71b0): requests to the game finder.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the caller stack words the rewritten functions lend to their single callee),
//! event back-edge delivery timing (native code charges no cycles; the checks stay at the old
//! loop heads), and stale argument registers for callees that ignore them. Kernel services:
//! none (the RPC/libc calls are guest calls by address).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::buddyapi_4::{answer_at, Request, ANSWER};
use crate::buddyapi_5::received;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::tags::write_text;
use crate::tagsunk_2::{call_wide, request_frame};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DIRTY_RPC_CALL: u32 = 0x003f_4c68;
const DIRTY_RPC_INIT_REQUEST: u32 = 0x003f_4c98;
const DIRTY_RPC_SYNC_DCACHE: u32 = 0x003f_4e80;
const NET_TICK: u32 = 0x003f_4de8;
const NET_RPC_ALLOC: u32 = 0x0025_6bb0;
const NET_RPC_FREE: u32 = 0x0025_6bd8;
const MEMSET: u32 = 0x0041_6210;
const NET_GAME_LINK_COPY_STATS: u32 = 0x003e_6878;
const MEMCPY: u32 = 0x0041_605c;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Static `DirtyRpc` request blocks in the game's `.bss` request page (`0x0052_0000`).
const RPC_DESTROY_REQUEST: u32 = 0x0051_ee98; // 'gmlk'/'dest'
const RPC_STATUS_REQUEST: u32 = 0x0051_eea8; // 'gmlk'/'stat'
const RPC_RECV_REQUEST: u32 = 0x0051_eeb8; // 'gmlk'/'recv'
const RPC_SEND_REQUEST: u32 = 0x0051_eec8; // 'gmlk'/'send'
const RPC_CONTROL_REQUEST: u32 = 0x0051_eed8; // 'gmlk'/'ctrl'

// `NetGameLinkRefT` fields used here.
const L_INTOPREF: u32 = 0x00;
const L_STATSTATE: u32 = 0x04;
const L_STATAREA: u32 = 0x08;
const L_STATS: u32 = 0x158;
const L_RECV_SEQ: u32 = 0x15c;
const L_RECV_READ: u32 = 0x160;
const L_RECV_WRITE: u32 = 0x164;
const L_RECV_SIZE: u32 = 0x168;
const L_RECV_BUF: u32 = 0x16c;
const L_RECV_TICK: u32 = 0x170;
const L_SEND_WINDOW: u32 = 0x174;
const L_SEND_POS: u32 = 0x178;
const L_SEND_READPOS: u32 = 0x17c;
const STATS_SIZE: u32 = 0x150;

/// Four-character `gmlk`/`gmut` tags and the `gmlk` request codes in the old byte order.
const TAG_GMLK: u32 = 0x676d_6c6b;
const CODE_DEST: u32 = 0x6465_7374;
const CODE_STAT: u32 = 0x7374_6174;
const CODE_SEND: u32 = 0x7365_6e64;

/// The modules on the I/O processor, and the length argument for a text.
const GAME_LINK: &[u8; 4] = b"gmlk";
const GAME_UTIL: &[u8; 4] = b"gmut";
const TEXT: u64 = u64::MAX;

const ADVERT_FORMAT: u32 = 0x004a_4860;
const EMPTY_TEXT: u32 = 0x004a_4868;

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

// --- NetGameLinkCreate. ------------------------------------------------------------------------

/// `NetGameLink* NetGameLinkCreate(NetGameUtil* util, int, int window)` (0x3e66f0): make a link
/// over the connection of `util`, with a receive buffer of `window` bytes. The I/O processor
/// writes the link's handle, statistics, packets and how much it sent into the block itself.
pub fn net_game_link_create(c: &mut Cpu, util: u64, window: u64) -> R<u64> {
    const LINK_SIZE: u32 = 0x180;
    const SENT_SIZE: u32 = 4;
    /// The buffers behind the link, with room to start each of them on a cache line.
    const BUFFERS: u32 = 0x394;
    fn line(at: u32) -> u32 {
        at.wrapping_add(0x3f) & !0x3f
    }
    request_frame(c, 0x70, |c, sp| {
        let bytes = window as u32;
        let size = sx(bytes.wrapping_add(BUFFERS));
        let link = call_wide(c, NET_RPC_ALLOC, [size])?;
        call_wide(c, MEMSET, [link, 0, size])?;
        let at = link as u32;
        let packets = line(at.wrapping_add(LINK_SIZE));
        let stats = line(packets.wrapping_add(bytes));
        let sent = line(stats.wrapping_add(STATS_SIZE));
        wr32(c, at.wrapping_add(L_RECV_BUF), packets);
        wr32(c, at.wrapping_add(L_STATSTATE), u32::MAX);
        wr32(c, at.wrapping_add(L_RECV_SIZE), bytes);
        wr32(c, at.wrapping_add(L_SEND_WINDOW), bytes);
        wr32(c, at.wrapping_add(L_STATS), stats);
        wr32(c, at.wrapping_add(L_SEND_READPOS), sent);
        for (buffer, size) in [(stats, STATS_SIZE), (packets, bytes), (sent, SENT_SIZE)] {
            call_wide(c, DIRTY_RPC_SYNC_DCACHE, [sx(buffer), sx(size)])?;
        }
        let sent = sx(at.wrapping_add(L_SEND_READPOS));
        let args = [1, util, window, sent, SENT_SIZE.into(), 0, 0];
        Request::new(c, sp, GAME_LINK, b"crea").send(c, at, args)?;
        Ok(link)
    })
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
            let dest = c.lw(out as u32);
            copy_packet(c, link, read as u32, dest as u32, u32::MAX)?;
            read_v = c.lw(link.wrapping_add(L_RECV_READ));
        }
    }
    let write_v = c.lw(link.wrapping_add(L_RECV_WRITE));
    Ok((write_v as u32).wrapping_sub(read_v as u32))
}

/// Copy the packet at the read position to `dest`, but no more than `size` bytes, and return its
/// length, its first halfword.
fn copy_packet(c: &mut Cpu, link: u32, read: u32, dest: u32, size: u32) -> R<u32> {
    let packet = rd32(c, link.wrapping_add(L_RECV_BUF)).wrapping_add(read);
    let packet = packet & UNCACHED_MASK | UNCACHED_BASE;
    let head = read_u32_unaligned(c, packet);
    write_u32_unaligned(c, dest, head);
    let len = c.lh(dest) as u32;
    gcall(c, MEMCPY, [dest, packet, len.min(size), UNCACHED_BASE])?;
    Ok(len)
}

// --- NetGameLinkRecv. --------------------------------------------------------------------------

/// `int NetGameLinkRecv(NetGameLink* link, void* buf, int max)` (0x3e6b10): take one packet if
/// `max` is 1, else all that was received if it fits in `max` bytes. Returns how many bytes it
/// took. When nothing is left the I/O processor gets the buffer back for the next packets.
///
/// A packet's length comes from the other player. The original trusted it. Here only the first
/// `size` bytes of a longer packet go to `buf`, and a length below 1 or past the received data
/// drops the rest of this receive.
pub fn net_game_link_recv(c: &mut Cpu, link: u32, buf: u32, size: u32, max: u64) -> R<u32> {
    const ONE_PACKET: u64 = 1;
    /// The packets follow the record of the receive.
    const RECORD_SIZE: u32 = 0x10;
    /// The part of a packet that is always copied.
    const PACKET_HEAD: u32 = 4;
    let field = |offset: u32| link.wrapping_add(offset);
    request_frame(c, 0x60, |c, sp| {
        if (rd32(c, field(L_RECV_WRITE)) as i32) < 0 {
            let record = c.lw(field(L_RECV_BUF));
            if let Ok((seq, len)) = received(c, record) {
                if seq as i64 >= 0 && seq != c.lw(field(L_RECV_SEQ)) {
                    wr32(c, field(L_RECV_READ), RECORD_SIZE);
                    wr32(c, field(L_RECV_SEQ), seq as u32);
                    wr32(
                        c,
                        field(L_RECV_WRITE),
                        (len as u32).wrapping_add(RECORD_SIZE),
                    );
                }
            }
        }
        let [read, write] = [L_RECV_READ, L_RECV_WRITE].map(|offset| rd32(c, field(offset)));
        let left = write.wrapping_sub(read);
        let mut taken = 0;
        if (read as i32) < write as i32 {
            if max == ONE_PACKET {
                let packet = rd32(c, field(L_RECV_BUF)).wrapping_add(read);
                let packet = packet & UNCACHED_MASK | UNCACHED_BASE;
                let len = i32::from(read_u32_unaligned(c, packet) as i16);
                let whole = left >= PACKET_HEAD && (1..=left as i32).contains(&len);
                if whole {
                    taken = copy_packet(c, link, read, buf, size)?;
                }
                // The whole packet is passed over, also when only its start was copied.
                let next = if whole {
                    read.wrapping_add(taken)
                } else {
                    write
                };
                wr32(c, field(L_RECV_READ), next);
            } else if sx(left) as i64 <= max as i64 {
                taken = left;
                let packets = rd32(c, field(L_RECV_BUF)).wrapping_add(read);
                let packets = packets & UNCACHED_MASK | UNCACHED_BASE;
                call_wide(c, MEMCPY, [sx(buf), sx(packets), sx(left)])?;
                wr32(c, field(L_RECV_READ), write);
            }
        }
        if rd32(c, field(L_RECV_READ)) == write {
            wr32(c, field(L_RECV_READ), 0);
            wr32(c, field(L_RECV_WRITE), u32::MAX);
            let now = call_wide(c, NET_TICK, [])?;
            wr32(c, field(L_RECV_TICK), now as u32);
            let request = sx(RPC_RECV_REQUEST);
            let [module, function] = [GAME_LINK, b"recv"].map(|tag| u32::from_be_bytes(*tag));
            call_wide(
                c,
                DIRTY_RPC_INIT_REQUEST,
                [request, module.into(), function.into()],
            )?;
            // Nobody waits for this one.
            wr32(c, sp, 0);
            wr32(c, sp.wrapping_add(8), 0);
            let [handle, packets] = [L_INTOPREF, L_RECV_BUF].map(|offset| c.lw(field(offset)));
            let args = [request, 1, handle, packets, 0, 0, 0, 0];
            call_wide(c, DIRTY_RPC_CALL, args)?;
        }
        Ok(taken)
    })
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

// --- NetGameLinkControl. -----------------------------------------------------------------------

/// `int NetGameLinkControl(NetGameLink* link, long selector, int value)` (0x3e6d78): set the
/// link's `selector` to `value`. The value is lent to the service as four bytes; returns the
/// answer.
pub fn net_game_link_control(c: &mut Cpu, link: u32, selector: u64, value: u32) -> R<u64> {
    const VALUE: u32 = 0x10;
    const REPLY: u32 = 0x14;
    request_frame(c, 0x60, |c, sp| {
        c.sw(sp + VALUE, value.into());
        let request = sx(RPC_CONTROL_REQUEST);
        let [module, function] = [GAME_LINK, b"ctrl"].map(|tag| u32::from_be_bytes(*tag));
        call_wide(
            c,
            DIRTY_RPC_INIT_REQUEST,
            [request, module.into(), function.into()],
        )?;
        let handle = c.lw(link);
        let at = sp + REPLY;
        let answer = answer_at::<4>(c, at, |c| {
            c.sw(sp, 1);
            c.sw(sp.wrapping_add(8), sx(at));
            let args = [request, 1, handle, selector, sx(sp + VALUE), 4, 0, 0];
            call_wide(c, DIRTY_RPC_CALL, args)
        })?;
        Ok(sx(u32::from_le_bytes(answer)))
    })
}

// --- NetGameUtil. ------------------------------------------------------------------------------

/// `NetGameUtil* NetGameUtilCreate(void)` (0x3e6e08): a handle for finding and joining games.
pub fn net_game_util_create(c: &mut Cpu) -> R<u64> {
    request_frame(c, 0x40, |c, sp| {
        Request::new(c, sp, GAME_UTIL, b"crea").ask(c, sp + ANSWER, [1, 0, 0, 0, 0, 0, 0])
    })
}

/// `void NetGameUtilDestroy(NetGameUtil* util)` (0x3e6e70).
pub fn net_game_util_destroy(c: &mut Cpu, util: u64) -> R<u64> {
    request_frame(c, 0x40, |c, sp| {
        Request::new(c, sp, GAME_UTIL, b"dest").send(c, 0, [1, util, 0, 0, 0, 0, 0])
    })
}

/// `void NetGameUtilReset(NetGameUtil* util)` (0x3e6ed8).
pub fn net_game_util_reset(c: &mut Cpu, util: u64) -> R<u64> {
    request_frame(c, 0x40, |c, sp| {
        Request::new(c, sp, GAME_UTIL, b"rset").send(c, 0, [1, util, 0, 0, 0, 0, 0])
    })
}

/// `int NetGameUtilConnect(NetGameUtil* util, int flags, const char* address)` (0x3e6f40): start
/// to connect to the game at `address`, or to wait for a player.
pub fn net_game_util_connect(c: &mut Cpu, util: u64, flags: u64, address: u64) -> R<u64> {
    request_frame(c, 0x70, |c, sp| {
        let args = [1, util, flags, address, TEXT, 0, 0];
        Request::new(c, sp, GAME_UTIL, b"conn").ask(c, sp + ANSWER, args)
    })
}

/// `void* NetGameUtilComplete(NetGameUtil* util)` (0x3e6fc8): the connection, or 0 while there is
/// none.
pub fn net_game_util_complete(c: &mut Cpu, util: u64) -> R<u64> {
    request_frame(c, 0x50, |c, sp| {
        let args = [1, util, 0, 0, 0, 0, 0];
        Request::new(c, sp, GAME_UTIL, b"comp").ask(c, sp + ANSWER, args)
    })
}

/// `int NetGameUtilStatus(NetGameUtil* util, long selector)` (0x3e7038): the state `selector` of
/// the finder.
pub fn net_game_util_status(c: &mut Cpu, util: u64, selector: u64) -> R<u64> {
    request_frame(c, 0x60, |c, sp| {
        let args = [1, util, selector, 0, 0, 0, 0];
        Request::new(c, sp, GAME_UTIL, b"stat").ask(c, sp + ANSWER, args)
    })
}

/// `void NetGameUtilStat(NetGameUtil* util)` (0x3e70b8): ask for the state, without waiting for
/// the answer.
pub fn net_game_util_stat(c: &mut Cpu, util: u64) -> R<u64> {
    request_frame(c, 0x40, |c, sp| {
        Request::new(c, sp, GAME_UTIL, b"stat").send(c, 0, [1, util, 0, 0, 0, 0, 0])
    })
}

/// `void NetGameUtilWithdraw(NetGameUtil* util)` (0x3e71b0): take the advertised game back.
pub fn net_game_util_withdraw(c: &mut Cpu, util: u64) -> R<u64> {
    request_frame(c, 0x40, |c, sp| {
        Request::new(c, sp, GAME_UTIL, b"with").send(c, 0, [1, util, 0, 0, 0, 0, 0])
    })
}

/// `void NetGameUtilAdvert(NetGameUtil* util, const char* kind, const char* name)` (0x3e7120):
/// tell the local network about a game. A text that is too long for the frame is cut.
pub fn net_game_util_advert(c: &mut Cpu, util: u64, kind: u64, name: u64) -> R<u64> {
    const ADVERT: u32 = 0x10;
    const RECORD: u32 = 0x110;
    const MAX_TEXT: usize = (RECORD - ADVERT - 1) as usize;
    request_frame(c, 0x150, |c, sp| {
        let texts = [kind, name].map(|text| Arg::GuestStr(text as u32));
        let mut advert = sprintf_guest_format(c, ADVERT_FORMAT, &texts);
        advert.truncate(MAX_TEXT);
        write_text(c, sp + ADVERT, &advert);
        let args = [1, util, 0, sx(sp + ADVERT), TEXT, 0, 0];
        Request::at(c, sp, RECORD, GAME_UTIL, b"advt").send(c, 0, args)
    })
}

/// `int NetGameUtilLocate(NetGameUtil* util, int, const char* name)` (0x3e7218): the address of
/// the local game `name`, or 0. No name is the same as an empty one.
pub fn net_game_util_locate(c: &mut Cpu, util: u64, name: u64) -> R<u64> {
    request_frame(c, 0x60, |c, sp| {
        let name = if name != 0 { name } else { sx(EMPTY_TEXT) };
        let args = [1, util, 0, name, TEXT, 0, 0];
        Request::new(c, sp, GAME_UTIL, b"loca").ask(c, sp + ANSWER, args)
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
    /// The buffer of `cDSockChannel_Recv`, the only caller.
    const BUFFER_SIZE: u32 = 0x110;
    let r = net_game_link_recv(c, arg(c, 0), arg(c, 1), BUFFER_SIZE, arg64(c, 2));
    done_u64(c, ra, r.map(sx));
}

fn a_net_game_link_control(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_link_control(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_net_game_util_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_reset(c, arg64(c, 0));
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
    done_u64(c, ra, r);
}

fn a_net_game_util_withdraw(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_withdraw(c, arg64(c, 0));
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
    done_u64(c, ra, r);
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

fn a_net_game_util_advert(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_advert(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_net_game_util_locate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = net_game_util_locate(c, arg64(c, 0), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_66f0, a_net_game_link_create, "NetGameLinkCreate"),
    (0x003e_6b10, a_net_game_link_recv, "NetGameLinkRecv"),
    (0x003e_6e08, a_net_game_util_create, "NetGameUtilCreate"),
    (0x003e_6e70, a_net_game_util_destroy, "NetGameUtilDestroy"),
    (0x003e_6f40, a_net_game_util_connect, "NetGameUtilConnect"),
    (0x003e_6fc8, a_net_game_util_complete, "NetGameUtilComplete"),
    (0x003e_7120, a_net_game_util_advert, "NetGameUtilAdvert"),
    (0x003e_7218, a_net_game_util_locate, "NetGameUtilLocate"),
    (0x003e_6d78, a_net_game_link_control, "NetGameLinkControl"),
    (0x003e_6ed8, a_net_game_util_reset, "NetGameUtilReset"),
    (0x003e_7038, a_net_game_util_status, "NetGameUtilStatus"),
    (0x003e_70b8, a_net_game_util_stat, "NetGameUtilStat"),
    (0x003e_71b0, a_net_game_util_withdraw, "NetGameUtilWithdraw"),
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

#[cfg(all(test, feature = "ee-reference"))]
mod request_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::net_fakes::*;
    use crate::ssx3_ee::s14;

    const LINK: u32 = OTHER;
    const BUFFER: u32 = OBJECT + 0x3000;
    const DEST: u32 = OBJECT;
    const WORDS: [u32; 6] = [0, 1, 0x0123_4567, 0x7fff_ffff, 0x8000_0000, u32::MAX];

    // --- Create. ---

    fn create(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let window = [0x800, 0x801, 0x83f, 0, 0x1000][(seed % 5) as usize];
        let at = BUFFER + [0, 0x10, 0x3f, 0x24][(seed % 4) as usize];
        s.always(BLOCK_ALLOC, pointer(r, at));
        answers(s, WORDS[(seed % 6) as usize]);
        if seed % 7 == 6 {
            no_clients(c);
        }
        let words = [rand64(r), rand64(r), pointer(r, window), rand64(r)];
        args(c, &words);
    }

    #[test]
    fn net_game_link_create_boundary() {
        check(row(
            TYPED,
            (0x003e_66f0, s14::f_003e66f0__generated),
            40,
            create,
            &[(&[BLOCK_ALLOC, CLEAR, SYNC, SYNC, SYNC, SEND], None)],
        ));
    }

    // --- Recv. ---

    /// The record of a receive: the address of its end, a number, a length; then the packets.
    /// At its end the address of the record, and the number again.
    fn put_record(c: &mut Cpu, seq: u32, len: u32) {
        let end = BUFFER + 0x10 + len.next_multiple_of(0x10);
        for (at, word) in [
            (BUFFER, end),
            (BUFFER + 8, seq),
            (BUFFER + 0xc, len),
            (end, BUFFER),
            (end + 8, seq),
        ] {
            c.bus.write32(at, word);
        }
    }

    /// Packets of these sizes, with their length in the first halfword.
    fn put_packets(c: &mut Cpu, sizes: &[u32]) -> u32 {
        let mut at = BUFFER + 0x10;
        for &size in sizes {
            c.bus.write16(at, size as u16);
            at += size;
        }
        at - BUFFER - 0x10
    }

    const ALL: u64 = 0x2000;

    fn recv(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let sizes: &[u32] = [&[0x14][..], &[0x20, 0x14], &[0x110, 4, 0x18], &[0x1c, 0x24]]
            [(seed / 12 % 4) as usize];
        let len = put_packets(c, sizes);
        let mut seq = pick(r, &[1, 7, 0x7fff_ffff]);
        let [mut last, mut read, mut write] = [seq - 1, 0, u32::MAX];
        let mut max = [1, ALL][(seed / 48 % 2) as usize];
        match seed % 12 {
            // New packets, in a buffer that is empty.
            0..=2 => {}
            // The same receive as before, and one without a number.
            3 => last = seq,
            4 => seq = u32::MAX,
            // The next packet, and the last one.
            5 => [read, write] = [0x10, len + 0x10],
            6 => [read, write] = [0x10 + len - sizes[sizes.len() - 1], len + 0x10],
            // Nothing is left, though the buffer was not given back.
            7 => [read, write] = [0x40, 0x40],
            8 => [read, write] = [0x44, 0x40],
            // The bytes fit exactly, or one is too many.
            9 => max = len.into(),
            10 => max = u64::from(len) - 1,
            _ => max = pick(r, &[0, u64::MAX, 0x1_0000_0001, 0x8000_0000_0000_0000]),
        }
        match seed {
            // The first receive has the number 0.
            96 => [seq, last, read, write] = [0, 5, 0, u32::MAX],
            // Nothing is left in an empty buffer, which is not given back either.
            97 => [read, write] = [0, 0],
            _ => {}
        }
        put_record(c, seq, len);
        if seed % 12 == 1 && seed / 12 % 4 == 3 {
            // A receive that is still going on.
            c.bus.write32(BUFFER, 0);
        }
        // The buffer's address, as the game and as the I/O processor have it.
        let buffer = [BUFFER, BUFFER | 0x2000_0000][(seed & 1) as usize];
        for (field, word) in [
            (L_INTOPREF, r.next_u32()),
            (L_RECV_SEQ, last),
            (L_RECV_READ, read),
            (L_RECV_WRITE, write),
            (L_RECV_BUF, buffer),
        ] {
            c.bus.write32(LINK + field, word);
        }
        if seed % 5 == 4 {
            no_clients(c);
        }
        s.always(TICK, rand64(r));
        // The packet's place can be unaligned.
        let dest = DEST + 2 * (seed / 12 % 4);
        let words = [pointer(r, LINK), pointer(r, dest), max, rand64(r)];
        args(c, &words);
    }

    const RECV: Row = Row {
        entry: 0x003e_6b10,
        old: s14::f_003e6b10__generated,
        table: TYPED,
        seeds: 98,
        fixture: recv,
        exits: &[
            (&[], Some(0)),
            (&[], Some(0x20)),
            (&[TICK, SEND], Some(0)),
            (&[TICK, SEND], Some(0x14)),
        ],
    };

    #[test]
    fn net_game_link_recv_boundary() {
        check(RECV);
    }

    /// Packets whose length is not what was received: how many bytes arrive in the caller's
    /// buffer, the result and the next read position.
    #[test]
    fn net_game_link_recv_checks_the_length() {
        const READ: u32 = 0x24;
        fn packet(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            recv(c, r, s, 0);
            let (length, left, ..) = LENGTHS[seed as usize];
            c.bus.write16(BUFFER + READ, length as u16);
            c.bus.write32(LINK + L_RECV_READ, READ);
            c.bus.write32(LINK + L_RECV_WRITE, READ + left);
            (0..0x400).for_each(|at| c.bus.write8(DEST - 0x10 + at, 0xee));
            args(c, &[sx(LINK), sx(DEST), 1]);
        }
        /// The length, the bytes that are left, and what is copied, or nothing.
        const LENGTHS: [(i32, u32, Option<u32>); 14] = [
            (0x10f, 0x200, Some(0x10f)),
            (0x110, 0x200, Some(0x110)),
            (0x111, 0x200, Some(0x110)),
            (0x114, 0x200, Some(0x110)),
            (0x114, 0x114, Some(0x110)),
            (0x7fff, 0x8000, Some(0x110)),
            (4, 4, Some(4)),
            // The head is always copied.
            (1, 4, Some(4)),
            (0, 0x200, None),
            (-1, 0x200, None),
            (-0x8000, 0x200, None),
            (0x201, 0x200, None),
            (0x7fff, 0x200, None),
            (3, 3, None),
        ];
        for (seed, (length, left, copied)) in (0..).zip(LENGTHS) {
            let row = Row {
                fixture: packet,
                ..RECV
            };
            let (outcome, mut c) = alone(row, seed);
            let at = format!("length {length:#x} of {left:#x}");
            let taken = if copied.is_some() { length as u32 } else { 0 };
            assert_eq!(outcome.v0, taken.into(), "{at}");
            // The buffer goes back when nothing is left.
            let done = copied.is_none() || taken == left;
            let next = if done { 0 } else { READ + taken };
            assert_eq!(c.bus.read32(LINK + L_RECV_READ), next, "{at}");
            assert_eq!(outcome.calls.len(), if done { 2 } else { 0 }, "{at}");
            for i in 0..0x400 {
                let i = i - 0x10;
                let byte = c.bus.read8((DEST as i32 + i) as u32);
                let expected = if (0..copied.unwrap_or(0) as i32).contains(&i) {
                    c.bus.read8((BUFFER + READ) + i as u32)
                } else {
                    0xee
                };
                assert_eq!(byte, expected, "{at}: byte {i:#x}");
            }
        }
    }

    // --- The game finder. ---

    fn util(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const TEXTS: [&[u8]; 4] = [b"SSX3", b"", b"10.0.0.7:3658", b"Rider's \"game\"\t%s"];
        match seed % 8 {
            // An answer that never comes: the original finds what the stack held.
            7 => clear_stack(c),
            6 => {
                no_clients(c);
                answers(s, 0x55);
            }
            n => answers(s, WORDS[n as usize]),
        }
        let texts = [seed / 2, seed / 3].map(|n| TEXTS[(n % 4) as usize]);
        let kind = text(c, 0, texts[0]);
        let name = text(c, 1, texts[1]);
        let words = [rand64(r), pointer(r, kind), pointer(r, name), rand64(r)];
        args(c, &words);
    }

    #[test]
    fn net_game_util_create_boundary() {
        let old = (0x003e_6e08, s14::f_003e6e08__generated as GuestFn);
        check(row(TYPED, old, 16, util, &[(&[SEND], Some(0))]));
    }

    #[test]
    fn net_game_util_destroy_boundary() {
        let old = (0x003e_6e70, s14::f_003e6e70__generated as GuestFn);
        check(row(TYPED, old, 16, util, &[(&[SEND], None)]));
    }

    #[test]
    fn net_game_util_connect_boundary() {
        fn connect(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            util(c, r, s, seed);
            let flags = pick(r, &[0, 1, 0x0001_0003, u64::MAX]);
            (c.g[A1][0], c.g[A3][0]) = (flags, rand64(r));
        }
        let old = (0x003e_6f40, s14::f_003e6f40__generated as GuestFn);
        check(row(TYPED, old, 24, connect, &[(&[SEND], Some(0))]));
    }

    #[test]
    fn net_game_util_complete_boundary() {
        let old = (0x003e_6fc8, s14::f_003e6fc8__generated as GuestFn);
        check(row(TYPED, old, 16, util, &[(&[SEND], Some(0))]));
    }

    #[test]
    fn net_game_util_reset_boundary() {
        let old = (0x003e_6ed8, s14::f_003e6ed8__generated as GuestFn);
        check(row(TYPED, old, 16, util, &[(&[SEND], None)]));
    }

    #[test]
    fn net_game_util_status_boundary() {
        let old = (0x003e_7038, s14::f_003e7038__generated as GuestFn);
        check(row(TYPED, old, 24, util, &[(&[SEND], Some(0))]));
    }

    #[test]
    fn net_game_util_stat_boundary() {
        let old = (0x003e_70b8, s14::f_003e70b8__generated as GuestFn);
        check(row(TYPED, old, 16, util, &[(&[SEND], None)]));
    }

    #[test]
    fn net_game_util_withdraw_boundary() {
        let old = (0x003e_71b0, s14::f_003e71b0__generated as GuestFn);
        check(row(TYPED, old, 16, util, &[(&[SEND], None)]));
    }

    /// The link's handle is read from the link; the value and the selector are whole words.
    #[test]
    fn net_game_link_control_boundary() {
        fn control(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            match seed % 8 {
                7 => clear_stack(c),
                6 => {
                    no_clients(c);
                    answers(s, 0x55);
                }
                n => answers(s, WORDS[n as usize]),
            }
            c.bus
                .write32(LINK, pick(r, &[0, 0x8000_0000, u32::MAX, 0x1234_5678]));
            let words = [pointer(r, LINK), rand64(r), rand64(r), rand64(r)];
            args(c, &words);
        }
        let old = (0x003e_6d78, s14::f_003e6d78__generated as GuestFn);
        check(row(TYPED, old, 32, control, &[(&[SEND], Some(0))]));
    }

    /// From seed 24 on, texts of 0xfe, 0xff, 0x100 and 0x120 characters: the original has room for
    /// the first two.
    fn advert(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        util(c, r, s, seed);
        if let Some(long) = seed.checked_sub(24) {
            text(c, 0, &letters(0x80));
            text(c, 1, &letters([0x7d, 0x7e, 0x7f, 0x9f][long as usize]));
        }
    }

    const ADVERT: Row = Row {
        entry: 0x003e_7120,
        old: s14::f_003e7120__generated,
        table: TYPED,
        seeds: 26,
        fixture: advert,
        exits: &[(&[SEND], None)],
    };

    #[test]
    fn net_game_util_advert_boundary() {
        check(ADVERT);
    }

    #[test]
    fn net_game_util_advert_cuts_long_text() {
        let whole = [letters(0x80), b"\t".to_vec(), letters(0x7e)].concat();
        for seed in [25, 26, 27] {
            let (outcome, _) = alone(ADVERT, seed);
            assert_eq!(outcome.calls[0].lent[3], whole, "seed {seed}");
        }
    }

    #[test]
    fn net_game_util_locate_boundary() {
        fn locate(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            util(c, r, s, seed);
            if seed % 5 == 4 {
                c.g[A2][0] = 0;
            }
        }
        let old = (0x003e_7218, s14::f_003e7218__generated as GuestFn);
        check(row(TYPED, old, 40, locate, &[(&[SEND], Some(0))]));
    }

    /// An answer that never comes is 0, whatever the stack held.
    #[test]
    fn lost_answers_are_zero() {
        fn lost(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            util(c, r, s, 7);
            dirty_stack(c);
        }
        for old in [
            (0x003e_6e08, s14::f_003e6e08__generated as GuestFn),
            (0x003e_6f40, s14::f_003e6f40__generated),
            (0x003e_6fc8, s14::f_003e6fc8__generated),
            (0x003e_7218, s14::f_003e7218__generated),
        ] {
            let (outcome, _) = alone(row(TYPED, old, 1, lost, &[]), 0);
            assert_eq!((outcome.calls.len(), outcome.v0), (1, 0), "{:#x}", old.0);
        }
    }
}
