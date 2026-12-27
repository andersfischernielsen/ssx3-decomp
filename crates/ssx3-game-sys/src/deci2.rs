//! The DECI2 debug protocol library (`src/lib/deci2`), native (cluster n3, list
//! `list-n3-w2-deci2.txt`).
//!
//! Nine thin wrappers: each lays its arguments out as words in a small guest buffer (on the
//! stack: the kernel call reads it from guest memory) and passes an operation number and the
//! buffer to `Deci2Call` (0x4241d0), which is the one syscall stub of the family. `Deci2Call`
//! stays a syscall: it is another unit's function (`sif`), reached by address through `gcall`
//! so the call log is the old body's. Nothing here keeps state.
//!
//! Every function is `fn(&mut Cpu, ..) -> R<u32>` (the result of `Deci2Call`); the `*_a`
//! functions are the thin register adapters of [`TYPED`]. Not reproduced on purpose: cycle
//! charges, the frame bookkeeping, register garbage the old body left.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

use crate::abi;
use crate::call::{Unwound, gcall};

type R<T> = Result<T, Unwound>;

/// `Deci2Call(op, buffer)`: the syscall stub, still register-level (called by address).
const DECI2_CALL: u32 = 0x0042_41d0;

// The operation numbers.
const OP_OPEN: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_REQ_SEND: u32 = 3;
const OP_POLL: u32 = 4;
const OP_EX_RECV: u32 = -5i32 as u32;
const OP_EX_SEND: u32 = -6i32 as u32;
const OP_EX_LOCK: u32 = -8i32 as u32;
const OP_EX_UNLOCK: u32 = -9i32 as u32;
const OP_KPUTS: u32 = 0x10;

/// The option word `sceDeci2Open` passes: a game address with the uncached bit.
const OPEN_OPTIONS: u32 = (0x0053_0000u32 - 0xcd8) | 0x2000_0000;

/// Size of the buffer frame the old body used.
const FRAME: u32 = 0x20;

/// Call `Deci2Call(op, buffer)` with `words` stored at the buffer (in a frame below `sp`).
fn deci2_call(c: &mut Cpu, op: u32, words: &[u32]) -> R<u32> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(FRAME);
    c.g[SP][0] = sx(buf);
    for (i, w) in words.iter().enumerate() {
        c.bus.write32(buf.wrapping_add(4 * i as u32), *w);
    }
    let r = gcall(c, DECI2_CALL, [op, buf]);
    c.g[SP][0] = old;
    r
}

/// `sceDeci2Open` (0x42c8a0): open channel `channel & 0xffff` (protocol), passing the handler
/// `handler`, its argument `arg` and the option word.
pub fn sce_deci2_open(c: &mut Cpu, protocol: u32, handler: u32, arg: u32) -> R<u32> {
    deci2_call(c, OP_OPEN, &[protocol & 0xffff, handler, arg, OPEN_OPTIONS])
}

/// `sceDeci2Close` (0x42c8e8): close the socket `socket`.
pub fn sce_deci2_close(c: &mut Cpu, socket: u32) -> R<u32> {
    deci2_call(c, OP_CLOSE, &[socket])
}

/// `sceDeci2ReqSend` (0x42c910): request a send on `socket`; `dest` is narrowed to a signed
/// byte.
pub fn sce_deci2_req_send(c: &mut Cpu, socket: u32, dest: u32) -> R<u32> {
    let dest = (dest as u8 as i8) as i32 as u32;
    deci2_call(c, OP_REQ_SEND, &[socket, dest])
}

/// `sceDeci2Poll` (0x42c940): poll `socket`.
pub fn sce_deci2_poll(c: &mut Cpu, socket: u32) -> R<u32> {
    deci2_call(c, OP_POLL, &[socket])
}

/// `sceDeci2ExRecv` (0x42c968): receive on the exception channel: `socket`, `buf`, `len & 0xffff`.
pub fn sce_deci2_ex_recv(c: &mut Cpu, socket: u32, buf: u32, len: u32) -> R<u32> {
    deci2_call(c, OP_EX_RECV, &[socket, buf, len & 0xffff])
}

/// `sceDeci2ExSend` (0x42c9a0): send on the exception channel: `socket`, `buf`, `len & 0xffff`.
pub fn sce_deci2_ex_send(c: &mut Cpu, socket: u32, buf: u32, len: u32) -> R<u32> {
    deci2_call(c, OP_EX_SEND, &[socket, buf, len & 0xffff])
}

/// `sceDeci2ExLock` (0x42ca08): lock the exception channel of `socket`.
pub fn sce_deci2_ex_lock(c: &mut Cpu, socket: u32) -> R<u32> {
    deci2_call(c, OP_EX_LOCK, &[socket])
}

/// `sceDeci2ExUnLock` (0x42ca30): unlock the exception channel of `socket`.
pub fn sce_deci2_ex_un_lock(c: &mut Cpu, socket: u32) -> R<u32> {
    deci2_call(c, OP_EX_UNLOCK, &[socket])
}

/// `Deci2Kputs` (0x42ca58): write the string at `text` to the channel.
pub fn deci2_kputs(c: &mut Cpu, text: u32) -> R<u32> {
    deci2_call(c, OP_KPUTS, &[text])
}

// --- Register adapters. ---------------------------------------------------------------------

/// Run a typed body as the register-level function it replaces: the result goes to `v0`, `ra`
/// survives the call, the function returns. An unwound body leaves the machine as it is.
fn adapt(c: &mut Cpu, body: impl FnOnce(&mut Cpu) -> R<u32>) {
    let ra = c.g[RA][0];
    if let Ok(v) = body(c) {
        abi::set_ret(c, v);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn sce_deci2_open_a(c: &mut Cpu) {
    adapt(c, |c| {
        sce_deci2_open(c, abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2))
    });
}
fn sce_deci2_close_a(c: &mut Cpu) {
    adapt(c, |c| sce_deci2_close(c, abi::arg(c, 0)));
}
fn sce_deci2_req_send_a(c: &mut Cpu) {
    adapt(c, |c| sce_deci2_req_send(c, abi::arg(c, 0), abi::arg(c, 1)));
}
fn sce_deci2_poll_a(c: &mut Cpu) {
    adapt(c, |c| sce_deci2_poll(c, abi::arg(c, 0)));
}
fn sce_deci2_ex_recv_a(c: &mut Cpu) {
    adapt(c, |c| {
        sce_deci2_ex_recv(c, abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2))
    });
}
fn sce_deci2_ex_send_a(c: &mut Cpu) {
    adapt(c, |c| {
        sce_deci2_ex_send(c, abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2))
    });
}
fn sce_deci2_ex_lock_a(c: &mut Cpu) {
    adapt(c, |c| sce_deci2_ex_lock(c, abi::arg(c, 0)));
}
fn sce_deci2_ex_un_lock_a(c: &mut Cpu) {
    adapt(c, |c| sce_deci2_ex_un_lock(c, abi::arg(c, 0)));
}
fn deci2_kputs_a(c: &mut Cpu) {
    adapt(c, |c| deci2_kputs(c, abi::arg(c, 0)));
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0042_c8a0, sce_deci2_open_a, "sceDeci2Open"),
    (0x0042_c8e8, sce_deci2_close_a, "sceDeci2Close"),
    (0x0042_c910, sce_deci2_req_send_a, "sceDeci2ReqSend"),
    (0x0042_c940, sce_deci2_poll_a, "sceDeci2Poll"),
    (0x0042_c968, sce_deci2_ex_recv_a, "sceDeci2ExRecv"),
    (0x0042_c9a0, sce_deci2_ex_send_a, "sceDeci2ExSend"),
    (0x0042_ca08, sce_deci2_ex_lock_a, "sceDeci2ExLock"),
    (0x0042_ca30, sce_deci2_ex_un_lock_a, "sceDeci2ExUnLock"),
    (0x0042_ca58, deci2_kputs_a, "Deci2Kputs"),
];

// =============================================================================================
// Tests: each adapter against the generated body at the boundary (`boundary`): the `Deci2Call`
// call (target, operation, buffer pointer into the stack) and the RAM outside the stack window.
// The buffer is in the stack window, so a recording `syscall` hook also reads its first `n` words
// at call time, and the typed run must see the same words and operation as the old run.
// Branches: every function has one path; the fixtures vary the arguments over the full range
// (high bits of the 16-bit and byte arguments, both signs of the byte for `ReqSend`) and
// unwind the callee in a third of the seeds (the `Err` path).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{boundary, fake_syscall, machine};
    use std::cell::RefCell;

    thread_local! {
        /// Buffer words seen by `Deci2Call` in the current run: (op, words).
        static SEEN: RefCell<Vec<(u64, Vec<u32>)>> = const { RefCell::new(Vec::new()) };
        static OLD: RefCell<Vec<(u64, Vec<u32>)>> = const { RefCell::new(Vec::new()) };
        /// Words of the buffer the function under test lays out.
        static WORDS: std::cell::Cell<usize> = const { std::cell::Cell::new(1) };
    }

    /// The `syscall` hook: both sides run `Deci2Call`, which traps at its
    /// `syscall` instruction (`a0` = operation, `a1` = buffer).
    fn recording_syscall(c: &mut Cpu, at: u32) {
        if (DECI2_CALL..DECI2_CALL + 0x10).contains(&at) {
            let buf = c.g[A1][0] as u32;
            let n = WORDS.with(|w| w.get());
            let words = (0..n as u32).map(|i| c.bus.read32(buf + 4 * i)).collect();
            SEEN.with(|s| s.borrow_mut().push((c.g[A0][0], words)));
        }
        fake_syscall(c, at);
    }

    fn old_run(old: fn(&mut Cpu), c: &mut Cpu) {
        SEEN.with(|s| s.borrow_mut().clear());
        old(c);
        OLD.with(|o| *o.borrow_mut() = SEEN.with(|s| s.borrow().clone()));
    }

    fn typed_run(typed: fn(&mut Cpu), c: &mut Cpu) {
        SEEN.with(|s| s.borrow_mut().clear());
        typed(c);
        let calls = SEEN.take();
        assert_eq!(calls.len(), 1);
        if crate::difftest::vectors::replay() {
            crate::difftest::vectors::note_debug(&calls);
        } else {
            assert_eq!(OLD.take(), calls, "Deci2Call operation and buffer words");
        }
    }

    macro_rules! deci2_test {
        ($name:ident, $gen:ident, $old:ident, $typed:ident, $adapter:ident, $pc:expr, $salt:expr, $n:expr, $args:expr) => {
            fn $old(c: &mut Cpu) {
                old_run(ssx3_ee::s15::$gen, c)
            }
            fn $typed(c: &mut Cpu) {
                typed_run($adapter, c)
            }
            #[test]
            fn $name() {
                boundary($old, $typed, 200, &|c, seed| {
                    let mut r = machine(c, seed, $salt, 1);
                    c.hooks.syscall = recording_syscall;
                    WORDS.with(|w| w.set($n));
                    c.pc = $pc;
                    let args: fn(&mut Cpu, &mut crate::difftest::Rng, u32) = $args;
                    args(c, &mut r, seed);
                });
            }
        };
    }

    fn ptr(r: &mut crate::difftest::Rng) -> u64 {
        (DATA + 4 + (r.next_u32() & 0xf_ff0)) as u64
    }

    deci2_test!(
        sce_deci2_open_matches,
        f_0042c8a0__generated,
        open_old,
        open_typed,
        sce_deci2_open_a,
        0x0042_c8a0,
        121019,
        4,
        |c, r, _| {
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
        }
    );
    deci2_test!(
        sce_deci2_close_matches,
        f_0042c8e8__generated,
        close_old,
        close_typed,
        sce_deci2_close_a,
        0x0042_c8e8,
        121018,
        1,
        |c, r, _| {
            c.g[A0][0] = ptr(r);
        }
    );
    deci2_test!(
        sce_deci2_req_send_matches,
        f_0042c910__generated,
        req_send_old,
        req_send_typed,
        sce_deci2_req_send_a,
        0x0042_c910,
        121017,
        2,
        |c, r, seed| {
            c.g[A0][0] = r.next_u32() as u64;
            // Bytes with and without the sign bit, and garbage above the byte.
            c.g[A1][0] = if seed % 2 == 0 {
                (r.next_u32() & 0xff) as u64
            } else {
                r.next_u32() as u64
            };
        }
    );
    deci2_test!(
        sce_deci2_poll_matches,
        f_0042c940__generated,
        poll_old,
        poll_typed,
        sce_deci2_poll_a,
        0x0042_c940,
        121016,
        1,
        |c, r, _| {
            c.g[A0][0] = ptr(r);
        }
    );
    deci2_test!(
        sce_deci2_ex_recv_matches,
        f_0042c968__generated,
        ex_recv_old,
        ex_recv_typed,
        sce_deci2_ex_recv_a,
        0x0042_c968,
        121015,
        3,
        |c, r, _| {
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = ptr(r);
            c.g[A2][0] = r.next_u32() as u64;
        }
    );
    deci2_test!(
        sce_deci2_ex_send_matches,
        f_0042c9a0__generated,
        ex_send_old,
        ex_send_typed,
        sce_deci2_ex_send_a,
        0x0042_c9a0,
        121014,
        3,
        |c, r, _| {
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = ptr(r);
            c.g[A2][0] = r.next_u32() as u64;
        }
    );
    deci2_test!(
        sce_deci2_ex_lock_matches,
        f_0042ca08__generated,
        ex_lock_old,
        ex_lock_typed,
        sce_deci2_ex_lock_a,
        0x0042_ca08,
        121013,
        1,
        |c, r, _| {
            c.g[A0][0] = ptr(r);
        }
    );
    deci2_test!(
        sce_deci2_ex_un_lock_matches,
        f_0042ca30__generated,
        ex_un_lock_old,
        ex_un_lock_typed,
        sce_deci2_ex_un_lock_a,
        0x0042_ca30,
        121012,
        1,
        |c, r, _| {
            c.g[A0][0] = ptr(r);
        }
    );
    deci2_test!(
        deci2_kputs_matches,
        f_0042ca58__generated,
        kputs_old,
        kputs_typed,
        deci2_kputs_a,
        0x0042_ca58,
        121011,
        1,
        |c, r, _| {
            c.g[A0][0] = ptr(r);
        }
    );
}
