//! The online transport's reply and shutdown paths (`DirtyRpc_*`) without the kernel.
//!
//! The transport state block lives at [`STATE`] (zeroed offline; `DirtyRpc_Startup` fills it and
//! halts before it would create the ring semaphore, the transport thread and the alarms, so
//! none of those exist). What this unit does with each kernel construct:
//!
//! - the ring semaphore (`+0x4e08`, taken around every reply and given back after it) is a
//!   lock: nothing. The `gp+0x2a10` "waiting for the semaphore" flag is left at 0, where the old
//!   body left it after its wait;
//! - `WakeupThread` of the sender that sleeps until its reply: nothing. `DirtyRpc_Send`'s sleep
//!   (`SetAlarm` + `SleepThread`) is itself a removed service, so no sender can be asleep;
//! - the two alarms (`ReleaseAlarm`), the transport thread (`TerminateThread`/`DeleteThread`)
//!   and the semaphore (`DeleteSema`) of [`shutdown`]: nothing, none of them is ever created;
//! - the SIF interrupt handler: `Hooks::remove_handler`.
//!
//! Not reproduced on purpose: cycle charges, the event check at the loop's back edge, the second
//! look at the reply under the semaphore (the semaphore cannot be lost to another job, so the
//! slot cannot change between the two looks), register garbage.
//!
//! With `SSX3_ONLINE` set the transport is served by the host network service instead of the
//! IOP ([`online`]): [`startup`] lays out the state block as the old bring-up did after the IOP
//! answered, and [`send`] files each request in the rings and has the service answer it on the
//! spot (`SifRpc::DirtySock`), so a reply is in its slot when `send` returns. Replies are taken
//! where the game takes them (`NetConnIdle`), and at once for a sender that waits for its
//! result (the old body slept until the transport thread had taken it). No semaphore, thread or
//! alarm; the VBlank handler that keeps the transport's millisecond clock is [`clock_handler`].

use crate::abi::set_ret;
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::{sx, SifRpc};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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
/// The data ring is used in blocks of this many bytes: each request's data takes whole blocks,
/// and a writer stays a block short of the read offset.
const RING_BLOCK: u32 = 0x40;

/// The ring bytes `size` bytes of data take.
fn ring_bytes(size: u32) -> u32 {
    size.wrapping_add(RING_BLOCK - 1) & !(RING_BLOCK - 1)
}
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
    if d == 0 {
        x
    } else {
        x.wrapping_rem(d)
    }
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
                // The sender (if one is asleep on it) needs no wake-up: it cannot sleep.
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
                let sp = c.g[SP][0];
                c.g[SP][0] = sp.wrapping_sub(0x10);
                wr(c, sp.wrapping_sub(0x10) as u32, result);
                let r = gcall(c, kind, words);
                c.g[SP][0] = sp;
                r?;
            }
        }
        // The callback may have moved the ring: take the indexes again.
        let tail = rd(c, STATE + TAIL);
        let request = rd(c, STATE + REQUESTS).wrapping_add(tail << SLOT_SHIFT);
        let size = rd(c, request + REQ_SIZE);
        if (size as i32) > 0 {
            let read = rd(c, request + REQ_DATA).wrapping_sub(rd(c, STATE + IOP_BUFFER));
            wr(c, STATE + READ, read.wrapping_add(ring_bytes(size)));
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

// ---------------------------------------------------------------------------------------------
// The transport served by the host network service (`SSX3_ONLINE`).

/// More of the state block (see `DirtyRpc_Startup`, 0x3f5000).
const STATE_SIZE: u32 = 0x4e40;
const TABLE_HEAD: u32 = 0x4d80;
const ID_LIMIT: u32 = 0x4d84;
const CLIENTS: u32 = 0x4d88;
const CLIENTS_END: u32 = 0x4d8c;
const IOP_CLIENTS: u32 = 0x4d90;
const REQUESTS_END: u32 = 0x4d98;
const IOP_REQUESTS: u32 = 0x4d9c;
const REPLIES_END: u32 = 0x4da4;
const IOP_REPLIES: u32 = 0x4da8;
const EE_BUFFER_END: u32 = 0x4db0;
const DMA_IDS: u32 = 0x4db8;
const DMA_IDS_END: u32 = 0x4dbc;
const IOP_BLOCK: u32 = 0x4dc0;
const WAITERS_END: u32 = 0x4dc8;
const NEXT_ID: u32 = 0x4dcc;
const WRITE: u32 = 0x4ddc;
const BUFFER_SIZE: u32 = 0x4de4;
const ALARMS: [u32; 2] = [0x4dec, 0x4df0];
const CLOCK_COUNT: u32 = 0x4df8;
const CLOCK_TOTAL: u32 = 0x4e00;

/// The regions inside the state block: the client table, the two rings and the data buffer
/// (which the IOP reached through their uncached aliases), then the DMA ids and the waiters.
const REGION_REQUESTS: u32 = 0x800;
const REGION_REPLIES: u32 = 0xa00;
const REGION_BUFFER: u32 = 0xc00;
const REGION_DMA_IDS: u32 = 0x4c00;
const REGION_WAITERS: u32 = 0x4c40;
const REGION_WAITERS_END: u32 = 0x4d40;
const UNCACHED: u32 = 0x2000_0000;
/// Where the IOP's twin of the shared regions would be (`sceSifAllocIopHeap`): nothing reads
/// it; requests name their data by its address in the twin buffer.
const IOP_TWIN: u32 = 0xa010_0000;
const IOP_TWIN_HEADER: u32 = 0x40;

/// Request slot words after the data and its size: the output buffer and its size, the two
/// argument words, the function's id (the client entry's +0xc word).
const REQ_OUT: u32 = 0x8;
const REQ_OUT_SIZE: u32 = 0xc;
const REQ_ARGS: u32 = 0x10;
const REQ_FUNCTION: u32 = 0x18;
/// Reply slot words the IOP filled first: where its copy of the request data ended and how
/// many bytes came back.
const REPLY_CURSOR: u32 = 0x0;
const REPLY_LEN: u32 = 0x4;
/// A request header's +0xc word: the function's id, 0 while the header is not bound.
const HEADER_FUNCTION: u32 = 0xc;
/// `DirtyRpc_Send`'s flags: bit 1, the data is a list of `{length, address}` pairs ended by
/// a length <= 0.
const FLAG_LIST: u32 = 2;
/// The VBlank-start interrupt and the transport's handler for it (`DirtyRpc_IntcHandler`).
const INTC_VBLANK_START: u32 = 2;
/// The host network service's periodic-work request (see `SifRpc::DirtySock`).
const PUMP: u32 = 4;
const INTC_HANDLER_ENTRY: u32 = 0x003f_4410;

fn service(
    c: &mut Cpu,
    id: u32,
    args: [u32; 2],
    data: (u32, u32),
    out: (u32, u32),
) -> Option<[u32; 3]> {
    let op = SifRpc::DirtySock {
        id,
        args,
        data: data.0,
        size: data.1,
        out: out.0,
        out_size: out.1,
    };
    (c.hooks.sif_rpc)(c, op)
}

/// Is the host network service on (`SSX3_ONLINE`)? Off, the transport is what it was: never
/// started, and a send halts.
pub fn online(c: &mut Cpu) -> bool {
    service(c, 0, [0; 2], (0, 0), (0, 0)).is_some()
}

/// The parts of the host network service's account for this run.
#[derive(Clone, Copy, Debug)]
pub enum Account {
    Name,
    Password,
}

/// The host network service's account `part` for this run as a C string of at most `room`
/// bytes at `at`. False when the service is off or gave none.
pub fn account(c: &mut Cpu, part: Account, at: u32, room: u32) -> bool {
    // The service's request ids for the two parts.
    let id = match part {
        Account::Name => 2,
        Account::Password => 3,
    };
    matches!(service(c, id, [0; 2], (0, 0), (at, room)), Some([0, n, _]) if n > 0)
}

/// `DirtyRpc_Startup` with the host network service in the IOP's place: the state block as
/// the old bring-up left it once the IOP had answered (regions, an empty ring starting at
/// index 1, request ids from 1), the VBlank handler that keeps the clock, and the started
/// flag. No IOP heap block, semaphore or transport thread. Returns 0.
pub(crate) fn startup(c: &mut Cpu) -> u32 {
    c.bus.write_bytes(STATE, &vec![0u8; STATE_SIZE as usize]);
    let shared = |off: u32| (STATE + off) | UNCACHED;
    let iop = |off: u32| IOP_TWIN + IOP_TWIN_HEADER + off;
    for (field, v) in [
        (TABLE_HEAD, 0x10),
        (ID_LIMIT, 0x7fff_ffff),
        (CLIENTS, shared(0)),
        (CLIENTS_END, shared(REGION_REQUESTS)),
        (IOP_CLIENTS, iop(0)),
        (REQUESTS, shared(REGION_REQUESTS)),
        (REQUESTS_END, shared(REGION_REPLIES)),
        (IOP_REQUESTS, iop(REGION_REQUESTS)),
        (REPLIES, shared(REGION_REPLIES)),
        (REPLIES_END, shared(REGION_BUFFER)),
        (IOP_REPLIES, iop(REGION_REPLIES)),
        (EE_BUFFER, shared(REGION_BUFFER)),
        (EE_BUFFER_END, shared(REGION_DMA_IDS)),
        (IOP_BUFFER, iop(REGION_BUFFER)),
        (DMA_IDS, STATE + REGION_DMA_IDS),
        (DMA_IDS_END, STATE + REGION_WAITERS),
        (IOP_BLOCK, IOP_TWIN),
        (WAITERS, STATE + REGION_WAITERS),
        (WAITERS_END, STATE + REGION_WAITERS_END),
        (NEXT_ID, 1),
        (HEAD, 1),
        (TAIL, 1),
        (SLOTS, (REGION_REPLIES - REGION_REQUESTS) >> SLOT_SHIFT),
        (BUFFER_SIZE, REGION_DMA_IDS - REGION_BUFFER),
        (ALARMS[0], u32::MAX),
        (ALARMS[1], u32::MAX),
    ] {
        wr(c, STATE + field, v);
    }
    let id = (c.hooks.add_handler)(c, false, INTC_VBLANK_START, INTC_HANDLER_ENTRY, STATE);
    wr(c, STATE + INTC_HANDLER, id as u32);
    (c.hooks.irq_enable)(c, false, INTC_VBLANK_START, true);
    let g = gp(c);
    wr(c, g + STARTED_GP, 1);
    0
}

/// `DirtyRpc_IntcHandler` (0x3f4410) as a native handler: add the Count ticks since the last
/// VBlank to the transport's 64-bit total and latch Count (`NetTick` reads both). The host
/// network service does its periodic work here too (request 4): what the IOP side did on its
/// own between requests, such as filling the race link's receive records.
pub fn clock_handler(c: &mut Cpu, _cause: u32, state: u32) -> u32 {
    let count = c.cycles as u32;
    let since = count.wrapping_sub(rd(c, state + CLOCK_COUNT));
    let total = c.bus.read64(state + CLOCK_TOTAL).wrapping_add(since as u64);
    c.bus.write64(state + CLOCK_TOTAL, total);
    wr(c, state + CLOCK_COUNT, count);
    service(c, PUMP, [0; 2], (0, 0), (0, 0));
    0
}

/// The arguments of [`send`], as `DirtyRpc_Send` takes them in `a0..t3` and on the stack.
#[derive(Clone, Copy)]
struct Request {
    /// The request header (bound to a function by `DirtyRpc_InitRequest`).
    header: u32,
    flags: u32,
    args: [u32; 2],
    /// The data and its size (negative: a NUL-terminated string, counted with its NUL).
    data: u32,
    size: i32,
    /// Where the answer's bytes go, and how many fit.
    out: u32,
    out_size: u32,
    /// The waiter record: 0 nobody, 1 the caller waits for the result word (stored through
    /// `result`), else a callback that gets `result` as its stack argument.
    waiter: u32,
    result: u32,
}

/// `int DirtyRpc_Send(...)` (0x3f4528) with the host network service in the IOP's place: file
/// the request at the ring's write index (waiter record, data copied into the data buffer,
/// request slot), have the service answer it into the reply slot, and advance the ring.
/// Returns the request's id, or -1: no bound header, an output buffer that is not 16-byte
/// aligned, or no room for the data. A caller that waits for its result has it on return.
///
/// Not reproduced: the semaphore, the transfers to the IOP and their retry loop, the cache
/// flush, the doorbell command, the alarm and the sender's sleep.
fn send(c: &mut Cpu, q: Request) -> R<u32> {
    if q.header == 0 || rd(c, q.header + HEADER_FUNCTION) == 0 || q.out & 0xf != 0 {
        return Ok(u32::MAX);
    }
    let out_size = q.out_size & !0xf;
    // The data: one block, or a list of blocks.
    let mut blocks: Vec<(u32, u32)> = Vec::new();
    if q.flags & FLAG_LIST != 0 && q.data != 0 {
        let mut entry = q.data;
        loop {
            let len = rd(c, entry) as i32;
            if len <= 0 {
                break;
            }
            blocks.push((rd(c, entry + 4), len as u32));
            entry += 8;
        }
    } else {
        let mut size = q.size;
        if size < 0 {
            let mut n = 0u32;
            while c.bus.read8(q.data.wrapping_add(n)) != 0 {
                n += 1;
            }
            size = n as i32 + 1;
        }
        if size > 0 {
            blocks.push((q.data, size as u32));
        }
    }
    let size: u32 = blocks.iter().map(|b| b.1).sum();
    // A full ring: take replies until a slot is free (every request is answered already).
    let slots = rd(c, STATE + SLOTS) as i32;
    while rem(rd(c, STATE + HEAD).wrapping_add(1) as i32, slots) as u32 == rd(c, STATE + TAIL) {
        if process_replies(c)? == 0 {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "DirtyRpc_Send: the ring is full of unanswered requests",
            );
            return Ok(u32::MAX);
        }
    }
    // Room in the data buffer: after the write offset, or from the start when the tail does
    // not fit; always one block short of the read offset.
    let write = rd(c, STATE + WRITE) as i32;
    let read = rd(c, STATE + READ) as i32;
    let block = RING_BLOCK as i32;
    let (at, room) = if write < read {
        (write, read - write - block)
    } else {
        let tail = rd(c, STATE + BUFFER_SIZE) as i32 - write;
        if tail - block < size as i32 {
            (0, read - block)
        } else {
            (write, tail)
        }
    };
    if room < size as i32 {
        return Ok(u32::MAX);
    }
    let at = at as u32;
    let head = rd(c, STATE + HEAD);
    let waiter = rd(c, STATE + WAITERS).wrapping_add(head << WAITER_SHIFT);
    wr(c, waiter + WAITER_KIND, q.waiter);
    wr(c, waiter + WAITER_RESULT, q.result);
    wr(c, waiter + WAITER_ARG, q.flags);
    let thread = (c.hooks.thread_id)(c);
    wr(c, waiter + 0xc, thread);
    let buffer = rd(c, STATE + EE_BUFFER).wrapping_add(at);
    let mut to = buffer;
    for &(from, len) in &blocks {
        let bytes = c.bus.read_bytes(from, len as usize);
        c.bus.write_bytes(to, &bytes);
        to = to.wrapping_add(len);
    }
    let function = rd(c, q.header + HEADER_FUNCTION);
    let id = rd(c, STATE + NEXT_ID);
    let request = rd(c, STATE + REQUESTS).wrapping_add(head << SLOT_SHIFT);
    for (off, v) in [
        (REQ_DATA, rd(c, STATE + IOP_BUFFER).wrapping_add(at)),
        (REQ_SIZE, size),
        (REQ_OUT, q.out),
        (REQ_OUT_SIZE, out_size),
        (REQ_ARGS, q.args[0]),
        (REQ_ARGS + 4, q.args[1]),
        (REQ_FUNCTION, function),
        (SLOT_SEQ, id),
    ] {
        wr(c, request + off, v);
    }
    // The service's answer is the reply slot the IOP would have sent back.
    let Some([status, len, _]) = service(c, function, q.args, (buffer, size), (q.out, out_size))
    else {
        let pc = c.pc;
        (c.hooks.fatal)(c, pc, "DirtyRpc_Send: the network service went away");
        return Ok(u32::MAX);
    };
    let reply = rd(c, STATE + REPLIES).wrapping_add(head << SLOT_SHIFT);
    let cursor = at.wrapping_add(ring_bytes(size));
    for (off, v) in [
        (REPLY_CURSOR, cursor),
        (REPLY_LEN, len),
        (REPLY_W8, q.out),
        (REPLY_WC, len),
        (REPLY_W10, 0),
        (REPLY_RESULT, status),
        (0x18, 0),
        (SLOT_SEQ, id),
    ] {
        wr(c, reply + off, v);
    }
    if size > 0 {
        wr(c, STATE + WRITE, cursor);
    }
    let limit = rd(c, STATE + ID_LIMIT) as i32;
    wr(
        c,
        STATE + NEXT_ID,
        rem(id.wrapping_add(1) as i32, limit) as u32,
    );
    wr(
        c,
        STATE + HEAD,
        rem(head.wrapping_add(1) as i32, slots) as u32,
    );
    if q.waiter == WAIT_RESULT {
        // The old body slept here until the transport thread had taken this reply.
        while rd(c, STATE + TAIL) != rd(c, STATE + HEAD) && process_replies(c)? != 0 {}
    }
    Ok(id)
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

/// `DirtyRpc_Send` (0x3f4528): with the host network service on, [`send`]. Otherwise it sends
/// through the online transport, which waits on its semaphore and sleeps with an alarm; the
/// transport is never started (`DirtyRpc_Startup` halts when the IOP side answers), so a send
/// cannot be served.
fn send_a(c: &mut Cpu) {
    if online(c) {
        let ra = c.g[RA][0];
        let sp = c.g[SP][0] as u32;
        let q = Request {
            header: c.g[A0][0] as u32,
            flags: c.g[A1][0] as u32,
            args: [c.g[A2][0] as u32, c.g[A3][0] as u32],
            data: c.g[T0][0] as u32,
            size: c.g[T0 + 1][0] as i32,
            out: c.g[T0 + 2][0] as u32,
            out_size: c.g[T0 + 3][0] as u32,
            waiter: rd(c, sp),
            result: rd(c, sp.wrapping_add(8)),
        };
        let r = send(c, q);
        done(c, ra, r);
        return;
    }
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "DirtyRpc_Send: the online transport is not native (docs/plans/single-loop.md)",
    );
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_4528, send_a, "DirtyRpc_Send"),
    (0x003f_4a78, process_replies_a, "DirtyRpc_ProcessReplies"),
    (0x003f_53f8, shutdown_a, "DirtyRpc_Shutdown"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, FAKE};
    use crate::difftest::{fill, DATA};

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
