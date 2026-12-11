//! `src/lib/mc.cpp`: the two memory card helpers (`libmc_*`) that `ssx3-game-sys`'s libmc does
//! not cover (`docs/plans/single-loop.md`, cluster n9, list `list-n9-lib-mc-1`).
//!
//! Both work on libmc's shared guest RAM, which register-level code still reads, so it keeps
//! its address and layout (named below after the C++ reference): the RPC client block, the RPC
//! reply buffer, the pending-command word, the lock semaphore word and the directory string
//! `sceMcChdir` receives. `libmc_ChdirCallback` calls `strlen` and `memcpy` by address
//! (`gcall_wide`), so the call logs match the old body's.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and the saved registers of the old
//! body, and the scratch registers it leaves behind (`v0` of the callback, `v1`, `a0`..`a2`).
//! `ssx3-game-sys`'s libmc no longer writes the lock semaphore id (`libmc_lockSema`):
//! `GetRpcBuffers` still latches whatever the word holds, as the old body did.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// `libmc_client`: the RPC client block every `sceMc*` shares.
const CLIENT: u32 = 0x0052_71c0;
/// `libmc_rpcResult`: the RPC reply buffer; word 15 holds the lock semaphore id for
/// `GetRpcBuffers`' caller.
const RPC_RESULT: u32 = 0x0052_8780;
const RPC_RESULT_LOCK_SEMA: u32 = 0x3c;
/// `libmc_pendingCall`: the command number of the outstanding call.
const PENDING_CALL: u32 = 0x0045_33c0;
/// `libmc_lockSema`: the lock semaphore id.
const LOCK_SEMA: u32 = 0x0045_33c4;
/// `libmc_chdirRecvBuffer`: the directory string the IOP leaves for `sceMcChdir` (0x400 bytes
/// with the NUL), read through the uncached alias.
const CHDIR_RECV: u32 = 0x0052_7780;
const CHDIR_SIZE: u32 = 0x400;
const UNCACHED: u32 = 0x2000_0000;

// Code this unit calls (register-level, or typed elsewhere).
const MEMCPY: u32 = 0x0041_605c;
const STRLEN: u32 = 0x0041_6810;

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `sSifClient *libmc_GetRpcBuffers(int *recv_out, int *pending_out)` (0x409b60): hands libmc's
/// state to the caller. `*recv_out` gets the RPC reply buffer and `*pending_out` the address of
/// the pending-command word; the lock semaphore id is latched at reply buffer `+ 0x3c`. Returns
/// the RPC client block. The stores and the read keep the old order: an out pointer that
/// aliases the semaphore word or the latch changes what is latched.
pub fn libmc_get_rpc_buffers(c: &mut Cpu, recv_out: u32, pending_out: u32) -> u32 {
    wr(c, recv_out, RPC_RESULT);
    wr(c, pending_out, PENDING_CALL);
    let lock_sema = rd(c, LOCK_SEMA);
    wr(c, RPC_RESULT + RPC_RESULT_LOCK_SEMA, lock_sema);
    CLIENT
}

/// Calls `f` with whole 64-bit argument registers (`a0`..`a2`; `a3` is zeroed) and returns the
/// whole 64-bit `v0`. `ChdirCallback` compares and copies the answer of `strlen` as 64 bits, so
/// the upper half a callee leaves counts, which `gcall`'s 32-bit result would drop.
fn gcall_wide(c: &mut Cpu, f: u32, a: [u64; 3]) -> Result<u64, Unwound> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    c.g[A0 + 3][0] = 0;
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `void libmc_ChdirCallback(char *pwd)` (0x40a7d0): `sceMcChdir`'s RPC end callback. When `pwd`
/// is non-null, copies the directory string the IOP left in the receive buffer into `pwd` (at
/// most 0x3ff bytes) and NUL-terminates it. The old body measures the string twice (the copy
/// length is the second answer); both calls are kept so the call logs match. It works on whole
/// registers: `pwd` is tested against zero as 64 bits and forwarded unchanged as `memcpy`'s
/// `a0`; the first answer of `strlen` is compared unsigned as 64 bits (`sltiu`) and the second
/// is `memcpy`'s whole `a2`. Only the NUL's guest address is 32 bits: the low words of `pwd` and
/// of the length added.
pub fn libmc_chdir_callback(c: &mut Cpu, pwd: u64) -> Flow {
    if pwd == 0 {
        return Ok(());
    }
    let src = (CHDIR_RECV | UNCACHED) as u64;
    let len = if gcall_wide(c, STRLEN, [src, 0, 0])? < CHDIR_SIZE as u64 {
        gcall_wide(c, STRLEN, [src, 0, 0])?
    } else {
        (CHDIR_SIZE - 1) as u64
    };
    gcall_wide(c, MEMCPY, [pwd, src, len])?;
    c.sb((pwd as u32).wrapping_add(len as u32), 0);
    Ok(())
}

// ---------------------------------------------------------------------------
// Register adapters (the override table).

fn libmc_get_rpc_buffers_a(c: &mut Cpu) {
    let (recv_out, pending_out) = (abi::arg(c, 0), abi::arg(c, 1));
    let client = libmc_get_rpc_buffers(c, recv_out, pending_out);
    abi::set_ret(c, client);
    abi::ret(c);
}

/// `gcall` overwrites `ra`: the register-level caller's goes back before returning. A body that
/// was unwound leaves the machine as it is.
fn libmc_chdir_callback_a(c: &mut Cpu) {
    let pwd = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if libmc_chdir_callback(c, pwd).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_9b60, libmc_get_rpc_buffers_a, "libmc_GetRpcBuffers"),
    (0x0040_a7d0, libmc_chdir_callback_a, "libmc_ChdirCallback"),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin (the old body) through
// `fakes::boundary_mapped`.

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{Rng, DATA};
    use ssx3_ee_rt::cpu::reg::{A1, A2};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// The gate word of the fakes (the real callees run while it is off) and its magic.
    const GATE: u32 = DATA + 0x7090;
    const MAGIC: u32 = 0x5e09_0009;
    /// Where the wrappers store the whole `v0`.
    const RESULT: u32 = DATA + 0x10000;
    /// `GetRpcBuffers`' out words.
    const OUT_RECV: u32 = DATA + 0x10100;
    const OUT_PENDING: u32 = DATA + 0x10110;
    /// The call counter and the two `strlen` answers (whole 64-bit `v0`) of the scripted fakes.
    const COUNTER: u32 = DATA + 0x12000;
    const SCRIPT: u32 = DATA + 0x12010;
    /// Where the fakes record the whole argument registers they were called with, so that the
    /// RAM comparison sees upper halves the call log compares only as 32-bit words: `strlen`'s
    /// `a0` per call, `memcpy`'s `a0`, `a1`, `a2`.
    const STRLEN_ARGS: u32 = DATA + 0x12100;
    const MEMCPY_ARGS: u32 = DATA + 0x12120;
    /// `ChdirCallback`'s destination; the window around it is filled with a sentinel so that a
    /// missing or misplaced NUL shows up.
    const DST: u32 = DATA + 0x14000;
    const WINDOW: u32 = 0x1020;
    const SENTINEL: u8 = 0xa5;

    // --- GetRpcBuffers. ----------------------------------------------------------------------

    fn wrapped_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_get_rpc_buffers(c: &mut Cpu) {
        wrapped_v0(c, ssx3_ee::s15::f_00409b60__generated)
    }

    fn new_get_rpc_buffers(c: &mut Cpu) {
        wrapped_v0(c, libmc_get_rpc_buffers_a)
    }

    fn get_rpc_buffers_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e09_0009_0000_0000 ^ 0x0040_9b60, 0);
        c.pc = 0x0040_9b60;
        c.bus
            .write32(RPC_RESULT + RPC_RESULT_LOCK_SEMA, 0xfeed_0000 ^ seed);
        c.bus.write32(OUT_RECV, 0xa5a5_a5a5);
        c.bus.write32(OUT_PENDING, 0x5a5a_5a5a);
        c.bus.write32(LOCK_SEMA, r.next_u32());
        // Plain out words, an out word that is the lock semaphore word (what is latched is then
        // the address that was stored there), the latch word itself, the pending word, the same
        // word twice, and the uncached alias of the semaphore word.
        let (a0, a1) = match seed % 9 {
            0 => (OUT_RECV, OUT_PENDING),
            1 => (OUT_RECV, OUT_RECV),
            2 => (OUT_RECV, LOCK_SEMA),
            3 => (LOCK_SEMA, OUT_PENDING),
            4 => (RPC_RESULT + RPC_RESULT_LOCK_SEMA, OUT_PENDING),
            5 => (OUT_RECV, RPC_RESULT + RPC_RESULT_LOCK_SEMA),
            6 => (PENDING_CALL, OUT_PENDING),
            7 => (UNCACHED | LOCK_SEMA, OUT_PENDING),
            _ => (OUT_RECV, UNCACHED | LOCK_SEMA),
        };
        // The out pointers are 32-bit values: the upper halves of the registers do not count.
        let junk = |r: &mut Rng, on: bool| if on { (r.next_u32() as u64) << 32 } else { 0 };
        c.g[A0][0] = junk(&mut r, seed % 2 == 1) | a0 as u64;
        c.g[A1][0] = junk(&mut r, seed % 4 >= 2) | a1 as u64;
    }

    // Branches: none (a leaf); the fixtures vary the semaphore word and make the out pointers
    // alias the word, the latch and each other, so the order of the stores and the read counts.
    // The result (the client block) is compared whole through `RESULT`.
    #[test]
    fn libmc_get_rpc_buffers_boundary() {
        fakes::boundary_mapped(
            old_get_rpc_buffers,
            new_get_rpc_buffers,
            90,
            &get_rpc_buffers_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // --- ChdirCallback. ----------------------------------------------------------------------

    // The fakes of `strlen` and `memcpy` for the scripted test (gated: the real callees run
    // when the gate is off, here and in the other modules' tests).
    static PREV_STRLEN: AtomicUsize = AtomicUsize::new(0);
    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_STRLEN, ssx3_ee::s15::f_00416810__generated);
        }
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let answer = c.bus.read64(SCRIPT + 8 * (n % 2));
        c.bus.write64(STRLEN_ARGS + 8 * (n % 2), c.g[A0][0]);
        fakes::fake_call(c, STRLEN);
        c.g[V0][0] = answer;
    }

    static PREV_MEMCPY: AtomicUsize = AtomicUsize::new(0);
    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_MEMCPY, ssx3_ee::s15::f_0041605c__generated);
        }
        for (i, r) in [A0, A1, A2].into_iter().enumerate() {
            c.bus.write64(MEMCPY_ARGS + 8 * i as u32, c.g[r][0]);
        }
        fakes::fake_call(c, MEMCPY);
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
            fake_strlen,
            &PREV_STRLEN,
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
            fake_memcpy,
            &PREV_MEMCPY,
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn chdir_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, 0x5e09_0009_0000_0000 ^ salt, 0);
        c.pc = 0x0040_a7d0;
        for i in 0..WINDOW {
            c.bus.write8(DST - 0x10 + i, SENTINEL);
        }
        r
    }

    fn put_string(c: &mut Cpu, r: &mut Rng, len: u32) {
        for i in 0..len {
            let b = 1 + (r.next_u32() % 255) as u8;
            c.bus.write8(CHDIR_RECV + i, b);
        }
        c.bus.write8(CHDIR_RECV + len, 0);
    }

    // Branches: a null destination (nothing happens), the empty string and short ones (the
    // string measured twice, copied whole), 0x3fe and 0x3ff bytes (copied whole, the NUL at
    // 0x3ff), 0x400, 0x401, 0x410 bytes and longer (the copy capped at 0x3ff, no second
    // measure); the destination at every alignment. The real `strlen` and `memcpy` run, so the
    // pointers are canonical here; the noncanonical ones are in the scripted tests below.
    fn chdir_real_setup(c: &mut Cpu, seed: u32) {
        let mut r = chdir_machine(c, seed, 0x0040_a7d0);
        let lens = [0, 1, 7, 0x3fe, 0x3ff, 0x400, 0x401, 0x410];
        let len = if seed < 16 {
            lens[seed as usize % lens.len()]
        } else {
            r.next_u32() % 0x420
        };
        put_string(c, &mut r, len);
        c.g[A0][0] = if seed % 9 == 0 { 0 } else { sx(DST + seed % 4) };
    }

    #[test]
    fn libmc_chdir_callback_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040a7d0__generated,
            libmc_chdir_callback_a,
            180,
            &chdir_real_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the answers of the faked `strlen`, whole 64-bit registers. A first answer below
    // 0x400 as 64 bits (0, 5, 0x3ff) makes the second answer the copy length; one from 0x400 up
    // makes the copy length 0x3ff and `strlen` is called once. The noncanonical answers are the
    // point: upper half set with a short, zero or sign-bit low word (`0x1_0000_0000`,
    // `0x1_0000_0005`, `0x1_8000_0000`, `0xffff_ffff_0000_0005`) are large as 64 bits, so no
    // second call and a length of 0x3ff, where a 32-bit compare would measure again; zero upper
    // half with the sign bit (`0x8000_0000`) is not negative. As second answers they reach
    // `memcpy`'s whole `a2`, while the NUL goes to `pwd` plus the low word (`0x1_0000_0000`: at
    // `pwd`; `0xffff_ffff` wraps to the byte before it; `0x1_8000_0000` lands on `pwd` through
    // the kernel segment mirror). Every pair of the sixteen answers, a canonical destination and
    // a null one. The faked `memcpy` records its whole `a0`, `a1` and `a2` into RAM.
    const FIRST: [u64; 16] = [
        0,
        5,
        0x3ff,
        0x400,
        0x401,
        0xffff_ffff_ffff_ffff,
        0x7fff_ffff,
        0xffff_ffff_8000_0000,
        0x8000_0000,
        0x1_0000_0000,
        0x1_0000_0005,
        0x1_0000_03ff,
        0x1_8000_0000,
        0xffff_ffff_0000_0005,
        0x8000_0000_0000_0000,
        0xffff_ffff_0000_0000,
    ];
    const SECOND: [u64; 16] = [
        0,
        5,
        0x3ff,
        0x400,
        0x1000,
        0xffff_ffff_ffff_ffff,
        0xffff_ffff,
        1,
        0x20,
        0x1_0000_0000,
        0x1_0000_0005,
        0x1_0000_0020,
        0x1_8000_0000,
        0xffff_ffff_0000_0005,
        0x8000_0000_0000_0020,
        0x7fff_ffff_ffff_fff0,
    ];

    fn chdir_scripted(c: &mut Cpu, seed: u32, first: u64, second: u64, pwd: u64) {
        let mut r = chdir_machine(c, seed, 0x0040_a7d1);
        arm(c);
        c.bus.write32(COUNTER, 0);
        c.bus.write64(SCRIPT, first);
        c.bus.write64(SCRIPT + 8, second);
        put_string(c, &mut r, 3);
        c.g[A0][0] = pwd;
    }

    fn chdir_answers_setup(c: &mut Cpu, seed: u32) {
        let pwd = if seed % 11 == 0 { 0 } else { DST as u64 };
        chdir_scripted(
            c,
            seed,
            FIRST[seed as usize % 16],
            SECOND[(seed / 16) as usize % 16],
            pwd,
        );
    }

    #[test]
    fn libmc_chdir_callback_answers_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040a7d0__generated,
            libmc_chdir_callback_a,
            256,
            &chdir_answers_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: `pwd` as a whole register, with a short first answer (the second is the length),
    // a noncanonical large one (copy length 0x3ff) and `0x3ff`, and four second answers. The
    // null test is on all 64 bits: `0x1_0000_0000` and the other pointers with a zero low word
    // are not null, so `memcpy` is called with the whole `a0` and the NUL goes to the low word
    // plus the length (address 0 and up, RAM or the segment mirror). Noncanonical high halves
    // over a real low word, the kernel segment as a canonical and as a zero-extended pointer. The
    // faked `memcpy` records its whole `a0`, `a1`, `a2`: `a0` is the register as it came, `a2`
    // the whole second answer, including a low word of zero under a nonzero upper half.
    const PWD: [u64; 10] = [
        0,
        DST as u64,
        0x1_0000_0000 | DST as u64,
        0xdead_beef_0000_0000 | DST as u64,
        0xffff_ffff_0000_0000 | DST as u64,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        0x8000_0000_0000_0000,
        0xffff_ffff_8000_0000 | DST as u64,
        0x8000_0000 | DST as u64,
    ];

    fn chdir_pointers_setup(c: &mut Cpu, seed: u32) {
        let first = [5, 0x3ff, 0x1_0000_0005][(seed / 10) as usize % 3];
        let second = [0, 0x20, 0x1_0000_0020, 0xffff_ffff_0000_0000][(seed / 30) as usize % 4];
        chdir_scripted(c, seed, first, second, PWD[seed as usize % PWD.len()]);
    }

    #[test]
    fn libmc_chdir_callback_pointers_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040a7d0__generated,
            libmc_chdir_callback_a,
            120,
            &chdir_pointers_setup,
            fakes::kernel_map,
            &[],
        );
    }
}
