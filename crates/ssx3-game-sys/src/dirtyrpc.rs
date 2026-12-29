//! The online transport (`DirtyRpc_*`, `NetLib_*` in the C++) without the kernel: the request
//! path, the reply path and the shutdown.
//!
//! The transport state block lives at [`STATE`]. The machine has no network adapter, so
//! `DirtyRpc_Startup` never starts the transport (`kernel::dirty_rpc_startup`): the block stays
//! zeroed and every [`send`] answers -1 for want of room in the ring, as the old body did on a
//! console without the adapter. The paths of a started ring are converted all the same. What
//! this unit does with each kernel construct:
//!
//! - the ring semaphore (`+0x4e08`, taken around every request and reply and given back after
//!   it) is a lock: nothing. The waiter flag `gp+0x2a10` is left at 0, where the old bodies left
//!   it after their waits;
//! - a sender that blocks for its reply (completion 1) slept (`SetAlarm` + `SleepThread`) until
//!   the transport thread took the reply and woke it (`WakeupThread`): it now takes the replies
//!   itself ([`process_replies`]) and lets machine time pass between looks, with a bound. The
//!   reply-wait flag `gp+0x2a18` is left at 0;
//! - a refused SIF DMA was retried at every new millisecond of `NetTick`: it is retried after a
//!   bounded wait round;
//! - the two alarms (`ReleaseAlarm`), the transport thread (`TerminateThread`/`DeleteThread`)
//!   and the semaphore (`DeleteSema`) of [`shutdown`]: nothing, none of them is ever created;
//! - the SIF interrupt handler: `Hooks::remove_handler`;
//! - `SyncDCache` of a reply buffer: nothing (the machine has no cache to write back).
//!
//! Not reproduced on purpose: cycle charges, the event checks at the loops' back edges, the
//! second look at a reply under the semaphore (the semaphore cannot be lost to another job, so
//! the slot cannot change between the two looks), register garbage.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// The transport state block.
pub const STATE: u32 = 0x0051_f0c0;

// Offsets into the state block.
const REQUESTS: u32 = 0x4d94;
const REPLIES: u32 = 0x4da0;
const EE_BUFFER: u32 = 0x4dac;
const IOP_BUFFER: u32 = 0x4db4;
const WAITERS: u32 = 0x4dc4;
const HEAD: u32 = 0x4dd0;
const TAIL: u32 = 0x4dd4;
const SLOTS: u32 = 0x4dd8;
const READ: u32 = 0x4de0;
const INTC_HANDLER: u32 = 0x4df4;

/// Request and reply slots (0x20 bytes) are matched by the word at +0x1c.
const SLOT_SHIFT: u32 = 5;
const SLOT_SEQ: u32 = 0x1c;
/// Request slot: the data (an IOP address) and its size.
const REQ_DATA: u32 = 0x0;
const REQ_SIZE: u32 = 0x4;
/// Reply slot words handed to a callback (+0x14 is also the result word stored for a waiter).
const REPLY_W8: u32 = 0x8;
const REPLY_WC: u32 = 0xc;
const REPLY_W10: u32 = 0x10;
const REPLY_RESULT: u32 = 0x14;
/// Waiter records: 16 bytes per ring index.
const WAITER_SHIFT: u32 = 4;
/// +0: 0 nobody waits, 1 store the result word through +4, else a callback address.
const WAITER_KIND: u32 = 0x0;
const WAITER_RESULT: u32 = 0x4;
const WAITER_ARG: u32 = 0x8;
const WAIT_RESULT: u32 = 1;

/// `gp+0x2a10` (the waiter flag) and `gp+0x1ac0` (the started flag).
const SEMA_WAIT_GP: u32 = 0x2a10;
const STARTED_GP: u32 = 0x1ac0;
/// `gp+0x2a18`: set while a sender slept for its reply.
const REPLY_WAIT_GP: u32 = 0x2a18;

// More of the state block (the request path).
/// `keyLimit`: request keys wrap at it.
const KEY_LIMIT: u32 = 0x4d84;
/// `iopReqs`: the IOP address of the request ring.
const IOP_REQUESTS: u32 = 0x4d9c;
/// `dmaIds`: the SIF DMA id of each request (a word per ring index).
const DMA_IDS: u32 = 0x4db8;
/// `nextKey`: the key of the next request.
const NEXT_KEY: u32 = 0x4dcc;
/// `writeOff`: the payload offset of the next request.
const WRITE: u32 = 0x4ddc;
/// `payloadSize`: the payload area's size.
const PAYLOAD_SIZE: u32 = 0x4de4;

/// Request slot words the sender fills (after the data and its size).
const REQ_REPLY: u32 = 0x8;
const REQ_REPLY_SIZE: u32 = 0xc;
const REQ_OBJECT: u32 = 0x10;
const REQ_CALL_ARG: u32 = 0x14;
const REQ_SERVICE: u32 = 0x18;
/// Waiter record words: the completion's flags and the sender's thread.
const WAITER_FLAGS: u32 = 0x8;
const WAITER_THREAD: u32 = 0xc;
/// A service handle's IOP id (0: not resolved).
const HANDLE_SERVICE: u32 = 0xc;

/// `DirtyRpc_Send` flags: kick the IOP, gather list, write the reply buffer back.
const FLAG_KICK: u32 = 1;
const FLAG_GATHER: u32 = 2;
/// Payload pieces are rounded to 0x40 bytes; reply buffers to 0x10.
const PAYLOAD_ALIGN: u32 = 0x40;
const REPLY_ALIGN: u32 = 0x10;
/// A gather list entry: `{len, ptr}`, ended by a length of 0 or less.
const SEGMENT_BYTES: u32 = 8;
/// One SIF DMA transfer (`sceSifDmaData`): data, addr, size, mode.
const DMA_ENTRY: u32 = 0x10;

/// The kick command's packet (`NetLib_noWaitCmdPacket`): its first byte is the size.
const KICK_PACKET: u32 = 0x0045_1300;
const KICK_CMD: u32 = 1;

// Callees still called by address.
const STRLEN: u32 = 0x0041_6810;
const MEMCPY: u32 = 0x0041_605c;
const SCE_SIF_SET_DMA: u32 = 0x0042_4160;
const SCE_SIF_SEND_CMD: u32 = 0x0042_61b0;
const PROCESS_REPLIES: u32 = 0x003f_4a78;

/// The old body's loop heads (where a wait round delivers what is due): the full-ring loop, the
/// DMA retry and the sleep for the reply.
const SEND_FULL_HEAD: u32 = 0x003f_4648;
const SEND_DMA_HEAD: u32 = 0x003f_48f8;
const SEND_SLEEP_PC: u32 = 0x003f_4a38;

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v)
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// `x % d` as the PS2 `div` leaves it in `hi`.
fn rem(x: i32, d: i32) -> i32 {
    if d == 0 { x } else { x.wrapping_rem(d) }
}

/// Call `f` with `a` in a0..a3, t0..t3 and every other argument lane zeroed; its `v0`.
fn call(c: &mut Cpu, f: u32, a: &[u32]) -> R<u32> {
    let mut lanes = [0u32; 8];
    lanes[..a.len()].copy_from_slice(a);
    gcall(c, f, lanes)
}

/// Does the reply at ring index `i` answer its request?
fn answered(c: &mut Cpu, i: u32) -> bool {
    let reply = rd(c, STATE + REPLIES).wrapping_add(i << SLOT_SHIFT);
    let request = rd(c, STATE + REQUESTS).wrapping_add(i << SLOT_SHIFT);
    rd(c, reply + SLOT_SEQ) == rd(c, request + SLOT_SEQ)
}

/// `int DirtyRpc_ProcessReplies(void)` (0x3f4a78): take every reply that has arrived, in ring
/// order, and return how many. Each one goes to the waiter record of its ring index: nothing;
/// the result word stored through +4; or the callback called with the reply's words. The data
/// cursor moves past the request's data (rounded up to 0x40 bytes) and the read index advances
/// modulo the slot count. Stops at the write index or at a reply that has not arrived.
pub fn process_replies(c: &mut Cpu) -> R<u32> {
    let mut taken = 0;
    loop {
        let tail = rd(c, STATE + TAIL);
        if tail == rd(c, STATE + HEAD) || !answered(c, tail) {
            return Ok(taken);
        }
        let reply = rd(c, STATE + REPLIES).wrapping_add(tail << SLOT_SHIFT);
        let request = rd(c, STATE + REQUESTS).wrapping_add(tail << SLOT_SHIFT);
        let waiter = rd(c, STATE + WAITERS).wrapping_add(tail << WAITER_SHIFT);
        let kind = rd(c, waiter + WAITER_KIND);
        if kind != 0 {
            let result = rd(c, waiter + WAITER_RESULT);
            if kind == WAIT_RESULT {
                // The sender needs no wake-up: it polls for its reply ([`send`]).
                if result != 0 {
                    let word = rd(c, reply + REPLY_RESULT);
                    wr(c, result, word);
                }
            } else {
                let seq = rd(c, reply + SLOT_SEQ);
                let data = rd(c, request + REQ_DATA);
                let buffer = rd(c, STATE + EE_BUFFER)
                    .wrapping_add(data.wrapping_sub(rd(c, STATE + IOP_BUFFER)));
                let arg = rd(c, waiter + WAITER_ARG);
                let words = [
                    seq,
                    arg,
                    rd(c, reply + REPLY_W10),
                    rd(c, reply + REPLY_RESULT),
                ];
                let t = [
                    buffer,
                    rd(c, request + REQ_SIZE),
                    rd(c, reply + REPLY_W8),
                    rd(c, reply + REPLY_WC),
                ];
                for (i, v) in t.into_iter().enumerate() {
                    c.g[T0 + i][0] = sx(v);
                }
                // The ninth argument (the waiter's result word) at the callee's sp+0.
                lend(c, 0x10, |c, at| {
                    wr(c, at, result);
                    gcall(c, kind, words)
                })?;
            }
        }
        // The callback may have moved the ring: take the indexes again.
        let tail = rd(c, STATE + TAIL);
        let request = rd(c, STATE + REQUESTS).wrapping_add(tail << SLOT_SHIFT);
        let size = rd(c, request + REQ_SIZE);
        if (size as i32) > 0 {
            let read = rd(c, request + REQ_DATA).wrapping_sub(rd(c, STATE + IOP_BUFFER));
            wr(
                c,
                STATE + READ,
                read.wrapping_add(size.wrapping_add(0x3f) & !0x3f),
            );
        }
        let slots = rd(c, STATE + SLOTS) as i32;
        wr(
            c,
            STATE + TAIL,
            rem(tail.wrapping_add(1) as i32, slots) as u32,
        );
        taken += 1;
        // (The old body held the semaphore through the read-index update; its flag is back to 0.)
        let g = gp(c);
        wr(c, g + SEMA_WAIT_GP, 0);
    }
}

/// `int DirtyRpc_Shutdown(void)` (0x3f53f8): remove the SIF interrupt handler and clear the
/// started flag; the alarms, the transport thread and the ring semaphore no longer exist.
/// Returns 0.
pub fn shutdown(c: &mut Cpu) -> u32 {
    let id = rd(c, STATE + INTC_HANDLER);
    (c.hooks.remove_handler)(c, false, id as i32);
    let g = gp(c);
    wr(c, g + STARTED_GP, 0);
    0
}

/// The request slot at the write index.
fn request_slot(c: &mut Cpu) -> u32 {
    let head = rd(c, STATE + HEAD);
    rd(c, STATE + REQUESTS).wrapping_add(head << SLOT_SHIFT)
}

/// The waiter record at the write index.
fn waiter_slot(c: &mut Cpu) -> u32 {
    let head = rd(c, STATE + HEAD);
    rd(c, STATE + WAITERS).wrapping_add(head << WAITER_SHIFT)
}

/// Is the ring full (the write index one behind the read index)?
fn ring_full(c: &mut Cpu) -> bool {
    let next = rd(c, STATE + HEAD).wrapping_add(1) as i32;
    let slots = rd(c, STATE + SLOTS) as i32;
    rem(next, slots) as u32 == rd(c, STATE + TAIL)
}

/// Is the request at ring index `i` still waiting for its reply (between the read and the
/// write index)? A ring without slots holds nothing.
fn pending(c: &mut Cpu, i: u32) -> bool {
    let slots = rd(c, STATE + SLOTS) as i32;
    if slots <= 0 {
        return false;
    }
    let tail = rd(c, STATE + TAIL) as i32;
    let head = rd(c, STATE + HEAD) as i32;
    let ahead = (i as i32).wrapping_sub(tail).rem_euclid(slots);
    let queued = head.wrapping_sub(tail).rem_euclid(slots);
    ahead < queued
}

/// `sceSifSetDma` of the two transfers at `dma` (payload, then the request record), or of the
/// request record alone when the payload is empty; the DMA id (0: refused).
fn set_dma(c: &mut Cpu, dma: u32, payload_bytes: u32) -> R<u32> {
    if payload_bytes != 0 {
        call(c, SCE_SIF_SET_DMA, &[dma, 2])
    } else {
        call(c, SCE_SIF_SET_DMA, &[dma.wrapping_add(DMA_ENTRY), 1])
    }
}

/// `int DirtyRpc_Send(handle, flags, object, callArg, data, size, dst, dstSize, done, out)`
/// (0x3f4528, `NetLib_queueRequest`): queue a request to the IOP service of `handle` and send
/// it by SIF DMA; the request's key, or -1.
///
/// -1 without a resolved service (`handle` null or its IOP id 0) or with a reply buffer `dst`
/// that is not 16-byte aligned (`dstSize` is rounded down to 16). A negative `size` makes
/// `data` a C string (its `strlen` + 1); flag 2 makes a non-null `data` a gather list of
/// `{len, ptr}` ended by a length of 0 or less. While the ring is full the replies are taken
/// (`DirtyRpc_ProcessReplies`), letting machine time pass between rounds. The payload goes at
/// the write offset when it fits before the read offset or before the end of the area, else
/// at 0; -1 when there is no room (always the case in the zeroed ring of a transport that was
/// never started). Then: the waiter record (`done`, `out`, the flags, the sender's thread id),
/// the payload copied, the request record (payload address and size, reply buffer and size,
/// `object`, `callArg`, the service id, the key) and the SIF DMA of payload and record
/// (retried after a wait round while refused). Flag 1 sends the IOP command 1 (the kick);
/// flag 4 (write the reply buffer back from the cache) does nothing here. The write offset,
/// the key and the write index advance. With `done` 1 the sender takes the replies itself
/// until its own has been taken (its result stored through `out`), with the same bounded
/// wait.
pub fn send(
    c: &mut Cpu,
    handle: u32,
    flags: u32,
    object: u32,
    call_arg: u32,
    data: u32,
    size: i32,
    dst: u32,
    dst_size: u32,
    done: u32,
    out: u32,
) -> R<u32> {
    if handle == 0 || rd(c, handle.wrapping_add(HANDLE_SERVICE)) == 0 {
        return Ok(u32::MAX);
    }
    let dst_size = dst_size & !(REPLY_ALIGN - 1);
    if dst & (REPLY_ALIGN - 1) != 0 {
        return Ok(u32::MAX);
    }
    let mut size = size;
    if size < 0 {
        size = (call(c, STRLEN, &[data])? as i32).wrapping_add(1);
    }
    let list = if flags & FLAG_GATHER != 0 { data } else { 0 };
    if list != 0 {
        size = 0;
        let mut seg = list;
        while (rd(c, seg) as i32) > 0 {
            size = size.wrapping_add(rd(c, seg) as i32);
            seg = seg.wrapping_add(SEGMENT_BYTES);
        }
    }
    // The ring lock: nothing (its waiter flag back at 0).
    let g = gp(c);
    wr(c, g + SEMA_WAIT_GP, 0);
    let mut rounds = 0;
    while ring_full(c) {
        call(c, PROCESS_REPLIES, &[])?;
        if ring_full(c)
            && !crate::waits::wait_round(
                c,
                &mut rounds,
                SEND_FULL_HEAD,
                "DirtyRpc_Send: the request ring stays full (no reply from the IOP)",
            )
        {
            return Ok(u32::MAX);
        }
    }
    let write = rd(c, STATE + WRITE) as i32;
    let read = rd(c, STATE + READ) as i32;
    let pad = PAYLOAD_ALIGN as i32;
    let (offset, room) = if write < read {
        (write, read.wrapping_sub(write).wrapping_sub(pad))
    } else {
        let to_end = (rd(c, STATE + PAYLOAD_SIZE) as i32).wrapping_sub(write);
        if to_end.wrapping_sub(pad) < size {
            (0, read.wrapping_sub(pad))
        } else {
            (write, to_end)
        }
    };
    if room < size {
        return Ok(u32::MAX);
    }
    let offset = offset as u32;
    let padded = (size as u32).wrapping_add(PAYLOAD_ALIGN - 1) & !(PAYLOAD_ALIGN - 1);
    let w = waiter_slot(c);
    wr(c, w + WAITER_KIND, done);
    let w = waiter_slot(c);
    wr(c, w + WAITER_RESULT, out);
    let w = waiter_slot(c);
    wr(c, w + WAITER_FLAGS, flags);
    let thread = crate::kernel::get_thread_id(c);
    let w = waiter_slot(c);
    wr(c, w + WAITER_THREAD, thread);
    if size > 0 {
        let payload = rd(c, STATE + EE_BUFFER).wrapping_add(offset);
        if list != 0 {
            let mut to = payload;
            let mut seg = list;
            if (rd(c, seg) as i32) > 0 {
                loop {
                    let from = rd(c, seg.wrapping_add(4));
                    let len = rd(c, seg);
                    call(c, MEMCPY, &[to, from, len])?;
                    // The copy may have rewritten the list: its words are read again.
                    let len = rd(c, seg);
                    seg = seg.wrapping_add(SEGMENT_BYTES);
                    let more = (rd(c, seg) as i32) > 0;
                    to = to.wrapping_add(len);
                    if !more {
                        break;
                    }
                }
            }
        } else {
            call(c, MEMCPY, &[payload, data, size as u32])?;
        }
    }
    let iop_payload = rd(c, STATE + IOP_BUFFER).wrapping_add(offset);
    let r = request_slot(c);
    wr(c, r + REQ_DATA, iop_payload);
    let r = request_slot(c);
    wr(c, r + REQ_SIZE, size as u32);
    let r = request_slot(c);
    wr(c, r + REQ_REPLY, dst);
    let r = request_slot(c);
    wr(c, r + REQ_REPLY_SIZE, dst_size);
    let r = request_slot(c);
    wr(c, r + REQ_OBJECT, object);
    let r = request_slot(c);
    wr(c, r + REQ_CALL_ARG, call_arg);
    let r = request_slot(c);
    let service = rd(c, handle.wrapping_add(HANDLE_SERVICE));
    wr(c, r + REQ_SERVICE, service);
    let r = request_slot(c);
    let seq = rd(c, STATE + NEXT_KEY);
    wr(c, r + SLOT_SEQ, seq);
    // The two transfers (`sceSifDmaData`), lent to `sceSifSetDma` for every try.
    let sent = lend(c, 2 * DMA_ENTRY, |c, dma| -> R<bool> {
        let head = rd(c, STATE + HEAD);
        let request = rd(c, STATE + REQUESTS).wrapping_add(head << SLOT_SHIFT);
        let iop_request = rd(c, STATE + IOP_REQUESTS).wrapping_add(head << SLOT_SHIFT);
        let payload = rd(c, STATE + EE_BUFFER).wrapping_add(offset);
        let iop_payload = rd(c, STATE + IOP_BUFFER).wrapping_add(offset);
        let id_at = rd(c, STATE + DMA_IDS).wrapping_add(head << 2);
        let words = [
            payload,
            iop_payload,
            padded,
            0,
            request,
            iop_request,
            1 << SLOT_SHIFT,
            0,
        ];
        for (i, v) in words.into_iter().enumerate() {
            wr(c, dma + 4 * i as u32, v);
        }
        let id = set_dma(c, dma, padded)?;
        wr(c, id_at, id);
        let mut rounds = 0;
        loop {
            let head = rd(c, STATE + HEAD);
            let id_at = rd(c, STATE + DMA_IDS).wrapping_add(head << 2);
            if rd(c, id_at) != 0 {
                return Ok(true);
            }
            if !crate::waits::wait_round(
                c,
                &mut rounds,
                SEND_DMA_HEAD,
                "DirtyRpc_Send: the SIF DMA queue stays full",
            ) {
                return Ok(false);
            }
            let bytes = rd(c, dma + 8);
            let head = rd(c, STATE + HEAD);
            let id_at = rd(c, STATE + DMA_IDS).wrapping_add(head << 2);
            let id = set_dma(c, dma, bytes)?;
            wr(c, id_at, id);
        }
    })?;
    if !sent {
        return Ok(u32::MAX);
    }
    if flags & FLAG_KICK != 0 {
        let bytes = c.bus.read8(KICK_PACKET) as u32;
        call(
            c,
            SCE_SIF_SEND_CMD,
            &[KICK_CMD, KICK_PACKET, bytes, 0, 0, 0],
        )?;
    }
    let key = rd(c, STATE + NEXT_KEY);
    if size > 0 {
        wr(c, STATE + WRITE, offset.wrapping_add(padded));
    }
    let next_key = rem(
        rd(c, STATE + NEXT_KEY).wrapping_add(1) as i32,
        rd(c, STATE + KEY_LIMIT) as i32,
    );
    let index = rd(c, STATE + HEAD);
    let next_head = rem(index.wrapping_add(1) as i32, rd(c, STATE + SLOTS) as i32);
    wr(c, STATE + NEXT_KEY, next_key as u32);
    wr(c, STATE + HEAD, next_head as u32);
    if done == WAIT_RESULT {
        // The reply is taken here, not by a transport thread that would wake this sender.
        let g = gp(c);
        wr(c, g + REPLY_WAIT_GP, 0);
        let mut rounds = 0;
        loop {
            call(c, PROCESS_REPLIES, &[])?;
            if !pending(c, index)
                || !crate::waits::wait_round(
                    c,
                    &mut rounds,
                    SEND_SLEEP_PC,
                    "DirtyRpc_Send: no reply from the IOP",
                )
            {
                break;
            }
        }
    }
    Ok(key)
}

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn process_replies_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_replies(c);
    done(c, ra, r);
}

fn shutdown_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shutdown(c);
    done(c, ra, Ok(r));
}

/// [`send`] from registers: a0..a3 and t0..t3, then `done` and `out` in the caller's stack
/// words at `sp+0` and `sp+8` (eight-byte argument slots).
fn send_a(c: &mut Cpu) {
    use crate::abi::arg;
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let (handle, flags, object, call_arg) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let (data, size, dst, dst_size) = (arg(c, 4), arg(c, 5) as i32, arg(c, 6), arg(c, 7));
    let done_fn = rd(c, sp);
    let out = rd(c, sp.wrapping_add(8));
    let r = send(
        c, handle, flags, object, call_arg, data, size, dst, dst_size, done_fn, out,
    );
    done(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_4528, send_a, "DirtyRpc_Send"),
    (0x003f_4a78, process_replies_a, "DirtyRpc_ProcessReplies"),
    (0x003f_53f8, shutdown_a, "DirtyRpc_Shutdown"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, Map};
    use crate::difftest::{DATA, fill};

    const REQ: u32 = DATA + 0x1000;
    const REP: u32 = DATA + 0x2000;
    const WAIT: u32 = DATA + 0x3000;
    const BUF: u32 = DATA + 0x4000;
    const RES: u32 = DATA + 0x5000;
    const BUF_IOP: u32 = 0x000c_0000;
    const RING: u32 = 4;

    /// The old body's kernel calls as the typed side makes them: the kernel map, and the alarm
    /// releases of `DirtyRpc_Shutdown` dropped (the alarms are gone).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if (0x0042_3b20..0x0042_3b40).contains(&(r[0] as u32)) {
            return Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// `seed % 4` replies pending from a random read index; `/4 % 4` the first waiter's kind
    /// (nobody, result word without a pointer, result word stored, callback), the next ones
    /// rotate; `/16 % 2` the waiters name a thread (nothing to wake any more); `/32 % 2` the
    /// first request has data (the cursor moves, rounded to 0x40); `/64 % 3` all answered, the
    /// last one not answered, or the first one not answered.
    /// Branches: empty ring, first not answered, stop at an unanswered one, every waiter kind,
    /// data and no data, wrap-around of the read index, several replies in one call.
    /// Not reached: the reply that changes under the semaphore (dead in the typed body) and a
    /// callback that unwinds (the fakes' unwind index counts the dropped kernel calls).
    #[test]
    fn process_replies() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003f4a78__generated,
            process_replies_a,
            512,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3f_4a78, 0);
                c.pc = 0x003f_4a78;
                let pending = seed % 4;
                let first = seed / 4 % 4;
                let thread = seed / 16 % 2 == 1;
                let sized = seed / 32 % 2 == 1;
                let ending = seed / 64 % 3;
                let read = r.next_u32() % RING;
                fill(c, &mut r, STATE + 0x4d80, 0x24);
                for (off, v) in [
                    (REQUESTS, REQ),
                    (REPLIES, REP),
                    (WAITERS, WAIT),
                    (EE_BUFFER, BUF),
                    (IOP_BUFFER, BUF_IOP),
                    (TAIL, read),
                    (HEAD, (read + pending) % RING),
                    (SLOTS, RING),
                ] {
                    c.bus.write32(STATE + off, v);
                }
                fill(c, &mut r, REQ, RING * 8);
                fill(c, &mut r, REP, RING * 8);
                fill(c, &mut r, WAIT, RING * 4);
                fill(c, &mut r, RES, RING);
                for i in 0..RING {
                    let seq = 0x5e00 + 0x11 * i;
                    c.bus.write32(REQ + (i << 5) + SLOT_SEQ, seq);
                    c.bus.write32(REP + (i << 5) + SLOT_SEQ, seq);
                    c.bus.write32(REQ + (i << 5) + REQ_SIZE, 0);
                    c.bus.write32(WAIT + (i << 4) + WAITER_KIND, 0);
                }
                for j in 0..pending {
                    let i = (read + j) % RING;
                    let (kind, result) = match (first + j) % 4 {
                        0 => (0, 0),
                        1 => (1, 0),
                        2 => (1, RES + 4 * i),
                        _ => (FAKE + 0x10 * j, r.next_u32()),
                    };
                    let w = WAIT + (i << 4);
                    c.bus.write32(w + WAITER_KIND, kind);
                    c.bus.write32(w + WAITER_RESULT, result);
                    c.bus.write32(w + 0xc, if thread { 0x30 + i } else { 0 });
                }
                if sized && pending > 0 {
                    let size = 0x41 + seed % 0x40;
                    c.bus.write32(REQ + (read << 5) + REQ_SIZE, size);
                    c.bus
                        .write32(REQ + (read << 5) + REQ_DATA, BUF_IOP + 0x40 * (seed % 3));
                }
                let unanswer = match ending {
                    1 if pending > 0 => Some((read + pending - 1) % RING),
                    2 => Some(read),
                    _ => None,
                };
                if let Some(i) = unanswer {
                    let a = REP + (i << 5) + SLOT_SEQ;
                    let v = c.bus.read32(a);
                    c.bus.write32(a, v ^ 0x100);
                }
                fill(c, &mut r, crate::difftest::GAME_GP + SEMA_WAIT_GP, 1);
            },
            map,
            &[],
        );
    }

    /// `seed % 2` / `/2 % 2`: the alarms are set or negative (released by the old body, gone
    /// now); the handler id and the started flag are random.
    #[test]
    fn shutdown() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003f53f8__generated,
            shutdown_a,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3f_53f8, 0);
                c.pc = 0x003f_53f8;
                fill(c, &mut r, STATE + 0x4d80, 0x24);
                c.bus.write32(
                    STATE + 0x4dec,
                    if seed % 2 == 0 {
                        0x10 + seed
                    } else {
                        0x8000_0000 | seed
                    },
                );
                c.bus.write32(
                    STATE + 0x4df0,
                    if seed / 2 % 2 == 0 {
                        0x20 + seed
                    } else {
                        0xffff_ffff
                    },
                );
                fill(c, &mut r, crate::difftest::GAME_GP + STARTED_GP, 1);
            },
            map,
            &[],
        );
    }
}

#[cfg(test)]
mod send_tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, prev_cell};
    use crate::difftest::{DATA, Rng, fill};

    /// This module's gate word and magic, and the fake controls after it: the SIF DMA calls so
    /// far, and how many of the first calls are refused.
    const GATE: u32 = DATA + 0x1_5000;
    const MAGIC: u32 = 0x5e44_0003;
    const DMA_CALLS: u32 = GATE + 4;
    const DMA_REFUSE: u32 = GATE + 8;

    const HANDLE: u32 = DATA + 0x1_0000;
    const REQ: u32 = DATA + 0x1_0100;
    const REP: u32 = DATA + 0x1_0200;
    const WAIT: u32 = DATA + 0x1_0300;
    const IDS: u32 = DATA + 0x1_0400;
    const BUF: u32 = DATA + 0x1_1000;
    const SRC: u32 = DATA + 0x1_2000;
    const LIST: u32 = DATA + 0x1_2800;
    const DST: u32 = DATA + 0x1_3000;
    /// The transfers each `sceSifSetDma` was given (0x20 bytes per call).
    const JOURNAL: u32 = DATA + 0x1_4000;
    const OUT: u32 = DATA + 0x1_6000;
    const BUF_IOP: u32 = 0x000c_0000;
    const IOP_REQ: u32 = 0x000d_0000;
    const AREA: u32 = 0x200;
    const RING: u32 = 4;

    thread_local! {
        static FATAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, _: &str) {
        FATAL.with(|f| f.set(f.get() + 1));
    }

    macro_rules! gated {
        ($name:ident, $shard:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    // `sceSifSetDma(list, count)`: journals the transfers (they are on the caller's stack, which
    // is not compared) and answers a DMA id that depends on the call index only (0 for the first
    // `DMA_REFUSE` calls).
    gated!(fake_set_dma, s15, f_00424160__generated, |c| {
        let n = c.bus.read32(DMA_CALLS);
        c.bus.write32(DMA_CALLS, n + 1);
        let (list, count) = (crate::abi::arg(c, 0), crate::abi::arg(c, 1));
        let at = JOURNAL + 0x20 * n.min(7);
        for i in 0..count.min(2) * 4 {
            let w = c.bus.read32(list.wrapping_add(4 * i));
            c.bus.write32(at + 4 * i, w);
        }
        let id = if n < c.bus.read32(DMA_REFUSE) {
            0
        } else {
            0x100 + n
        };
        crate::abi::set_ret(c, id);
        crate::abi::ret(c);
    });

    // `sceSifSendCmd(cmd, packet, size, 0, 0, 0)`: accepted (its arguments are in the call log).
    gated!(fake_send_cmd, s15, f_004261b0__generated, |c| {
        crate::abi::set_ret(c, 1);
        crate::abi::ret(c);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            fakes::hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424160),
                fake_set_dma,
                prev_cell(fake_set_dma),
            );
            fakes::hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004261B0),
                fake_send_cmd,
                prev_cell(fake_send_cmd),
            );
        });
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(DMA_CALLS, 0);
        c.bus.write32(DMA_REFUSE, 0);
    }

    /// The old body's kernel calls as the typed side makes them: the kernel map, the alarm
    /// calls dropped (the alarms are gone), and `GetThreadId` answering the job id the typed
    /// side reads from the `thread_id` hook.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if (0x0042_3b20..0x0042_3b40).contains(&(r[0] as u32)) {
            return Map::Drop(0);
        }
        if fakes::stub_name(r[0] as u32) == Some("GetThreadId") {
            return Map::Drop((c.hooks.thread_id)(c) as u64);
        }
        fakes::kernel_map(c, r)
    }

    /// A started ring of `RING` slots: payload area `BUF` (`AREA` bytes, IOP side `BUF_IOP`),
    /// requests `REQ` (IOP side `IOP_REQ`), replies `REP`, waiters `WAIT`, DMA ids `IDS`; read
    /// index `tail`, `queued` requests in it, offsets `write`/`read`. No reply has arrived.
    fn started(c: &mut Cpu, r: &mut Rng, tail: u32, queued: u32, write: u32, read: u32) {
        fill(c, r, STATE + 0x4d80, 0x24);
        let limit = if r.next_u32() % 2 == 0 {
            0x7fff_ffff
        } else {
            3 + r.next_u32() % 4
        };
        for (off, v) in [
            (KEY_LIMIT, limit),
            (REQUESTS, REQ),
            (IOP_REQUESTS, IOP_REQ),
            (REPLIES, REP),
            (EE_BUFFER, BUF),
            (IOP_BUFFER, BUF_IOP),
            (DMA_IDS, IDS),
            (WAITERS, WAIT),
            (NEXT_KEY, r.next_u32() % limit),
            (HEAD, (tail + queued) % RING),
            (TAIL, tail),
            (SLOTS, RING),
            (WRITE, write),
            (READ, read),
            (PAYLOAD_SIZE, AREA),
        ] {
            c.bus.write32(STATE + off, v);
        }
        fill(c, r, REQ, RING * 8);
        fill(c, r, REP, RING * 8);
        fill(c, r, WAIT, RING * 4);
        fill(c, r, IDS, RING);
        fill(c, r, BUF, AREA / 4 + 0x20);
        for i in 0..RING {
            let seq = c.bus.read32(REQ + (i << SLOT_SHIFT) + SLOT_SEQ);
            c.bus
                .write32(REP + (i << SLOT_SHIFT) + SLOT_SEQ, seq ^ 0x100);
        }
    }

    /// The handle at `HANDLE` with IOP id `service`.
    fn handle(c: &mut Cpu, r: &mut Rng, service: u32) {
        fill(c, r, HANDLE, 3);
        c.bus.write32(HANDLE + HANDLE_SERVICE, service);
    }

    /// The registers and caller stack words of a call.
    fn args(c: &mut Cpu, a: [u32; 8], done: u32, out: u32) {
        for (reg, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(a) {
            c.g[reg][0] = sx(v);
        }
        let sp = c.g[SP][0] as u32;
        c.bus.write32(sp, done);
        c.bus.write32(sp.wrapping_add(8), out);
    }

    /// A C string of `len` bytes at `SRC`.
    fn text(c: &mut Cpu, len: u32) {
        for i in 0..len {
            c.bus.write8(SRC + i, 0x41 + (i % 26) as u8);
        }
        c.bus.write8(SRC + len, 0);
    }

    /// A gather list at `LIST` of `n` pieces of `SRC`, ended by a length of 0 or less.
    fn gather_list(c: &mut Cpu, r: &mut Rng, n: u32) {
        for i in 0..n {
            c.bus.write32(LIST + 8 * i, 1 + r.next_u32() % 0x20);
            c.bus.write32(LIST + 8 * i + 4, SRC + r.next_u32() % 0x80);
        }
        let end = if r.next_u32() % 2 == 0 {
            0
        } else {
            0x8000_0000 | r.next_u32()
        };
        c.bus.write32(LIST + 8 * n, end);
        c.bus.write32(LIST + 8 * n + 4, r.next_u32());
    }

    /// `seed % 8`: 0 the zeroed ring of a transport never started (the game's state: no
    /// room, -1, also for a blocking request); 1 an early -1 (`/8 % 3`: null handle, service
    /// id 0, misaligned reply buffer; blocking requests too); 2..7 a started ring.
    /// Started ring: `/8 % 4` the room (before the read offset; at the write offset before the
    /// end; wrapped to 0; an empty area), `/32 % 4` the payload (a C string with a negative
    /// size; a gather list of 0..3 pieces; none; 1..0x80 bytes), `/128 % 2` a full ring whose
    /// oldest reply has arrived (taken by `DirtyRpc_ProcessReplies`: nothing, a result word
    /// without or with a pointer), the key limit (wraps or not), random flags (kick, write
    /// back), completions none or a callback (stored, not called), sizes that do and do not fit.
    /// Branches: every early -1, strlen, gather sums and copies (0 pieces, first length <= 0),
    /// the full-ring loop, every room case and the no-room -1, payload or record-only DMA, the
    /// kick, the write offset moved or not, key and write index wrapping.
    /// Not reached: a refused SIF DMA (the old body spins on `NetTick` until the clock moves) and
    /// a blocking request that is sent (the old body sleeps until a thread that no longer
    /// exists wakes it): both are typed-only tests below. A ring that stays full is the bounded
    /// wait of the typed body only (the old body spins forever).
    #[test]
    fn send_matches() {
        fakes::boundary_mapped(
            ssx3_ee::s14::f_003f4528__generated,
            send_a,
            512,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3f_4528, 0);
                c.pc = 0x003f_4528;
                // Interrupts off (Status.EIE): the old body's `SyncDCache` (flag 4), which the
                // typed side does not make, then brackets no `DIntr`/`EIntr`.
                c.cop0[12] &= !0x1_0000;
                arm(c);
                fill(c, &mut r, SRC, 0x40);
                c.bus.write8(KICK_PACKET, 0x10 + (seed % 0x30) as u8);
                fill(c, &mut r, crate::difftest::GAME_GP + SEMA_WAIT_GP, 1);
                fill(c, &mut r, crate::difftest::GAME_GP + REPLY_WAIT_GP, 1);
                let mode = seed % 8;
                let object = r.next_u32();
                let call_arg = r.next_u32();
                let dst_size = r.next_u32() % 0x400;
                let out = OUT + 4 * (r.next_u32() % 4);
                let dst = DST + 0x10 * (r.next_u32() % 8);
                match mode {
                    0 | 1 => {
                        if mode == 0 {
                            for i in 0..0x24 {
                                c.bus.write32(STATE + 0x4d80 + 4 * i, 0);
                            }
                            let service = 1 + r.next_u32() % 0x40;
                            handle(c, &mut r, service);
                        } else {
                            started(c, &mut r, 0, 0, 0, 0);
                            let service = 1 + r.next_u32() % 0x40;
                            handle(c, &mut r, service);
                        }
                        let (h, d) = match (mode, seed / 8 % 3) {
                            (1, 0) => (0, dst),
                            (1, 1) => {
                                c.bus.write32(HANDLE + HANDLE_SERVICE, 0);
                                (HANDLE, dst)
                            }
                            (1, _) => (HANDLE, dst + 4 + 4 * (seed / 24 % 3)),
                            _ => (HANDLE, dst),
                        };
                        let len = 1 + seed / 8 % 0x30;
                        text(c, len);
                        let size = match seed / 64 % 3 {
                            0 => u32::MAX,
                            1 => 0,
                            _ => len,
                        };
                        let flags = (r.next_u32() % 8) & !FLAG_GATHER;
                        let done = [0, WAIT_RESULT, FAKE + 0x10][(seed / 16 % 3) as usize];
                        args(
                            c,
                            [h, flags, object, call_arg, SRC, size, d, dst_size],
                            done,
                            out,
                        );
                    }
                    _ => {
                        let tail = r.next_u32() % RING;
                        let full = seed / 128 % 2 == 1;
                        let queued = if full { RING - 1 } else { r.next_u32() % 3 };
                        let (write, read) = match seed / 8 % 4 {
                            0 => {
                                let w = 0x40 * (r.next_u32() % 3);
                                (w, w + 0x40 + 0x10 * (r.next_u32() % 16))
                            }
                            1 => {
                                let at = 0x40 * (r.next_u32() % 2);
                                (at + 0x40 * (r.next_u32() % 3), at)
                            }
                            2 => (
                                AREA - 0x40 * (r.next_u32() % 2),
                                0x40 + 0x40 * (r.next_u32() % 4),
                            ),
                            _ => (0, 0),
                        };
                        started(c, &mut r, tail, queued, write, read);
                        if full {
                            // The oldest reply has arrived; its request had a small payload.
                            let seq = c.bus.read32(REQ + (tail << SLOT_SHIFT) + SLOT_SEQ);
                            c.bus.write32(REP + (tail << SLOT_SHIFT) + SLOT_SEQ, seq);
                            c.bus.write32(
                                REQ + (tail << SLOT_SHIFT) + REQ_DATA,
                                BUF_IOP + 0x40 * (r.next_u32() % 4),
                            );
                            c.bus.write32(
                                REQ + (tail << SLOT_SHIFT) + REQ_SIZE,
                                r.next_u32() % 0x60,
                            );
                            let (kind, result) = match r.next_u32() % 3 {
                                0 => (0, 0),
                                1 => (WAIT_RESULT, 0),
                                _ => (WAIT_RESULT, OUT + 0x40),
                            };
                            c.bus
                                .write32(WAIT + (tail << WAITER_SHIFT) + WAITER_KIND, kind);
                            c.bus
                                .write32(WAIT + (tail << WAITER_SHIFT) + WAITER_RESULT, result);
                        }
                        let service = 1 + r.next_u32() % 0x40;
                        handle(c, &mut r, service);
                        let mut flags = (r.next_u32() % 8) & !FLAG_GATHER;
                        let (data, size) = match seed / 32 % 4 {
                            0 => {
                                let len = r.next_u32() % 0x60;
                                text(c, len);
                                (SRC, 0x8000_0000 | r.next_u32())
                            }
                            1 => {
                                flags |= FLAG_GATHER;
                                let pieces = r.next_u32() % 4;
                                gather_list(c, &mut r, pieces);
                                (LIST, r.next_u32())
                            }
                            2 => (SRC, 0),
                            _ => (SRC, 1 + r.next_u32() % 0x80),
                        };
                        let done = [0, FAKE + 0x10, 0x0012_3450][(r.next_u32() % 3) as usize];
                        args(
                            c,
                            [HANDLE, flags, object, call_arg, data, size, dst, dst_size],
                            done,
                            out,
                        );
                    }
                }
            },
            map,
            &[],
        );
    }

    /// A machine for the typed-only tests: gp set, fakes armed, halts counted.
    fn typed_machine(seed: u32) -> (Box<Cpu>, Rng) {
        let mut c = crate::difftest::fresh();
        let r = fakes::machine(&mut c, seed, 0x3f_4529, 0);
        c.hooks.fatal = rec_fatal;
        arm(&mut c);
        FATAL.with(|f| f.set(0));
        (c, r)
    }

    /// The game's path offline: the transport was never started (zeroed ring), so the service
    /// directory request of `DirtyRpc_InitIop` (a blocking request to IOP id 1) and any other
    /// request find no room and answer -1 at once, without a wait or a halt.
    #[test]
    fn send_answers_minus_one_when_never_started() {
        let (mut c, mut r) = typed_machine(1);
        for i in 0..0x24 {
            c.bus.write32(STATE + 0x4d80 + 4 * i, 0);
        }
        handle(&mut c, &mut r, 1);
        let key = send(&mut c, HANDLE, 1, 0, 0, 0, 0, DST, 0x800, WAIT_RESULT, 0).unwrap();
        assert_eq!(key, u32::MAX);
        text(&mut c, 8);
        let key = send(&mut c, HANDLE, 1, 7, 9, SRC, -1, DST, 0x40, 0, OUT).unwrap();
        assert_eq!(key, u32::MAX);
        assert_eq!(c.bus.read32(DMA_CALLS), 0);
        assert_eq!(FATAL.with(|f| f.get()), 0);
    }

    /// A blocking request whose reply is there at once: the sender takes it, its result word is
    /// stored through `out`, the read index moves past it and the key comes back.
    #[test]
    fn send_takes_its_own_reply() {
        let (mut c, mut r) = typed_machine(2);
        started(&mut c, &mut r, 1, 0, 0, 0);
        c.bus.write32(STATE + KEY_LIMIT, 0x7fff_ffff);
        c.bus.write32(STATE + NEXT_KEY, 0x77);
        c.bus.write32(REP + (1 << SLOT_SHIFT) + SLOT_SEQ, 0x77);
        c.bus
            .write32(REP + (1 << SLOT_SHIFT) + REPLY_RESULT, 0x1234_5678);
        c.bus.write32(OUT, 0);
        handle(&mut c, &mut r, 5);
        let key = send(
            &mut c,
            HANDLE,
            0,
            3,
            4,
            SRC,
            0x20,
            DST,
            0x40,
            WAIT_RESULT,
            OUT,
        )
        .unwrap();
        assert_eq!(key, 0x77);
        assert_eq!(c.bus.read32(OUT), 0x1234_5678);
        assert_eq!(c.bus.read32(STATE + HEAD), 2);
        assert_eq!(c.bus.read32(STATE + TAIL), 2);
        assert_eq!(c.bus.read32(STATE + NEXT_KEY), 0x78);
        assert_eq!(c.bus.read32(crate::difftest::GAME_GP + REPLY_WAIT_GP), 0);
        assert_eq!(FATAL.with(|f| f.get()), 0);
    }

    /// A blocking request whose reply never comes: the sender looks for it while machine time
    /// passes, then halts with a message (once) and gives back the key.
    #[test]
    fn send_halts_without_a_reply() {
        let (mut c, mut r) = typed_machine(3);
        // The bound is a second of scanlines (`WAIT_ROUNDS` rounds), past the test machine's
        // cycle budget: the budget is lifted (no event falls due).
        c.next_event = u64::MAX;
        started(&mut c, &mut r, 0, 0, 0, 0);
        c.bus.write32(STATE + KEY_LIMIT, 0x7fff_ffff);
        c.bus.write32(STATE + NEXT_KEY, 0x10);
        c.bus.write32(REP + SLOT_SEQ, 0x10 ^ 0x100);
        handle(&mut c, &mut r, 5);
        let before = c.now();
        let key = send(&mut c, HANDLE, 0, 3, 4, SRC, 0, DST, 0x40, WAIT_RESULT, OUT).unwrap();
        assert_eq!(key, 0x10);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert!(c.now() > before, "no machine time passed");
        assert_eq!(c.bus.read32(STATE + TAIL), 0, "a reply was taken");
    }

    /// A refused SIF DMA (the DMA queue is full) is tried again after a wait round; the second
    /// id is stored for the request.
    #[test]
    fn send_retries_a_refused_dma() {
        let (mut c, mut r) = typed_machine(4);
        started(&mut c, &mut r, 2, 1, 0, 0);
        c.bus.write32(STATE + KEY_LIMIT, 0x7fff_ffff);
        c.bus.write32(STATE + NEXT_KEY, 0x21);
        c.bus.write32(DMA_REFUSE, 1);
        handle(&mut c, &mut r, 5);
        let key = send(&mut c, HANDLE, 1, 3, 4, SRC, 0x10, DST, 0x40, 0, OUT).unwrap();
        assert_eq!(key, 0x21);
        assert_eq!(c.bus.read32(DMA_CALLS), 2);
        assert_eq!(c.bus.read32(IDS + 4 * 3), 0x101);
        assert_eq!(c.bus.read32(STATE + HEAD), 0);
        assert_eq!(FATAL.with(|f| f.get()), 0);
    }

    /// A ring that stays full (no reply arrives): the sender takes replies while machine time
    /// passes, then halts with a message and answers -1.
    #[test]
    fn send_halts_on_a_ring_that_stays_full() {
        let (mut c, mut r) = typed_machine(5);
        // The bound is a second of scanlines (`WAIT_ROUNDS` rounds), past the test machine's
        // cycle budget: the budget is lifted (no event falls due).
        c.next_event = u64::MAX;
        started(&mut c, &mut r, 1, RING - 1, 0, 0);
        handle(&mut c, &mut r, 5);
        let key = send(&mut c, HANDLE, 0, 3, 4, SRC, 0x10, DST, 0x40, 0, OUT).unwrap();
        assert_eq!(key, u32::MAX);
        assert_eq!(FATAL.with(|f| f.get()), 1);
        assert_eq!(c.bus.read32(DMA_CALLS), 0);
    }
}
