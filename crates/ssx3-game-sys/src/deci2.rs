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
//! charges, the old frame (only the buffer words are lent), register garbage the old body left.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

use crate::abi;
use crate::call::Unwound;

type R<T> = Result<T, Unwound>;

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

/// Call `Deci2Call(op, buffer)` with `words` (at most four) stored in a lent guest buffer: the
/// kernel call reads them from guest memory.
fn deci2_call(c: &mut Cpu, op: u32, words: &[u32]) -> R<u32> {
    lend(c, 0x10, |c, buf| {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(buf.wrapping_add(4 * i as u32), *w);
        }
        crate::sif::call_deci2_call_a(c, op, buf)
    })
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
/// sceDeci2Open called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_deci2_open_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c8a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_deci2_open_a)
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
        adapt(c, |c| sce_deci2_open(c, x0, x1, x2));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceDeci2ReqSend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_deci2_req_send_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_deci2_req_send_a)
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
        adapt(c, |c| sce_deci2_req_send(c, x0, x1));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceDeci2Poll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_deci2_poll_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c940;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_deci2_poll_a)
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
        adapt(c, |c| sce_deci2_poll(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceDeci2ExRecv called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_deci2_ex_recv_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c968;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_deci2_ex_recv_a)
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
        adapt(c, |c| sce_deci2_ex_recv(c, x0, x1, x2));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// sceDeci2ExSend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sce_deci2_ex_send_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042c9a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(sce_deci2_ex_send_a)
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
        adapt(c, |c| sce_deci2_ex_send(c, x0, x1, x2));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Deci2Kputs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_deci2_kputs_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0042ca58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(deci2_kputs_a)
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
        adapt(c, |c| deci2_kputs(c, x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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
// Tests: each adapter at the boundary (`boundary`), against its recorded outcomes: the `Deci2Call`
// call (target, operation, buffer pointer into the stack) and the RAM outside the stack window.
// The buffer is in the stack window, so a recording `syscall` hook also reads its first `n` words
// at call time, and they go into the outcome with the operation.
// Branches: every function has one path; the fixtures vary the arguments over the full range
// (high bits of the 16-bit and byte arguments, both signs of the byte for `ReqSend`) and
// unwind the callee in a third of the seeds (the `Err` path).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{boundary, machine, record_firmware};
    use std::cell::RefCell;

    thread_local! {
        /// Buffer words seen by `Deci2Call` in the current run: (op, words).
        static SEEN: RefCell<Vec<(u64, Vec<u32>)>> = const { RefCell::new(Vec::new()) };
        /// Words of the buffer the function under test lays out.
        static WORDS: std::cell::Cell<usize> = const { std::cell::Cell::new(1) };
    }

    /// The `firmware` hook: `Deci2Call`, a firmware call (operation, buffer).
    fn recording_firmware(c: &mut Cpu, call: ssx3_ee_rt::Firmware) -> Option<i64> {
        if let ssx3_ee_rt::Firmware::Deci2Call { function, param } = call {
            let n = WORDS.with(|w| w.get());
            let words = (0..n as u32).map(|i| c.bus.read32(param + 4 * i)).collect();
            SEEN.with(|s| s.borrow_mut().push((function as u64, words)));
        }
        record_firmware(c, call)
    }

    fn typed_run(typed: fn(&mut Cpu), c: &mut Cpu) {
        SEEN.with(|s| s.borrow_mut().clear());
        typed(c);
        let calls = SEEN.take();
        assert_eq!(calls.len(), 1);
        {
            crate::difftest::vectors::note_debug(&calls);
        }
    }

    macro_rules! deci2_test {
        ($name:ident, $typed:ident, $adapter:ident, $pc:expr, $salt:expr, $n:expr, $args:expr) => {
            fn $typed(c: &mut Cpu) {
                typed_run($adapter, c)
            }
            #[test]
            fn $name() {
                boundary($typed, 200, &|c, seed| {
                    let mut r = machine(c, seed, $salt, 1);
                    c.hooks.firmware = recording_firmware;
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
