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

use crate::abi::set_ret;
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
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

/// The replacements of this unit: (address, register adapter, name).
/// `DirtyRpc_Send` (0x3f4528): sends through the online transport, which waits on its
/// semaphore and sleeps with an alarm. The transport is never started (`DirtyRpc_Startup` halts
/// when the IOP side answers), so a send cannot be served.
fn send_a(c: &mut Cpu) {
    let pc = c.pc;
    (c.hooks.fatal)(
        c,
        pc,
        "DirtyRpc_Send: the online transport is not native (docs/plans/single-loop.md)",
    );
}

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
