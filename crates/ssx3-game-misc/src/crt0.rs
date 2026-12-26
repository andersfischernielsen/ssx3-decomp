//! `crt0` (misc), native (cluster n32, list `list-n32-misc-crt0-1`): the 8-byte entry stub
//! (`0x0010_0000`) and the PS2 program entry (`0x0010_0008`).
//!
//! `lbl_00100000` is a tail jump into `entry`: it sets `pc = 0x0010_0008` and dispatches through
//! the function table, leaving every argument register untouched.
//!
//! `entry` resets the architectural integer/FPU state (GPRs 1..25 and 28..31, HI/LO, SA, f0..31,
//! ACC and FCR31), clears the BSS quadword by quadword from `0x004a_4c00` while the store address
//! is below `0x0053_f115` (the old loop stores at `0x0053_f120` and exits with `0x0053_f130`),
//! sets up the main thread (`InitMainThread`, syscall 0x3c) and the heap (`InitHeap`, syscall
//! 0x3d), runs `_InitSys` (`0x0042_c300`) and `FlushCache` (`0x0042_4020`), enables interrupts,
//! loads `argc`/`argv` from the argument block at `0x004a_5c00`, calls `ssx_main` (`0x0031_af80`),
//! and tail-calls `exit` (`0x0042_c6e8`) with the whole 64-bit `v0` in `a0`.
//!
//! Calls to guest code stay calls by address (`call_ptr` with whole 64-bit `a0`..`a3` lanes),
//! so the call logs match the old bodies'. The two boot syscalls remain syscall traps because
//! the machine kernel still owns the main thread stack and heap. Floats: the entry only clears
//! the FPU state (no arithmetic). Not reproduced on purpose: cycle charges, stale argument
//! registers of callees that ignore them, due-event delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due), and the generated twin's
//! resume-head entries (`entry` is entered only at its start through the override slot; a
//! resumed `pc` runs the generated entries). No function is held out of `TYPED`.

use crate::call::{Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::{GuestFn, call_indirect};

type R<T> = Result<T, Unwound>;

// --- Guest functions and entry points. ---------------------------------------------------------

const ENTRY: u32 = 0x0010_0008;
const INIT_SYS: u32 = 0x0042_c300;
const FLUSH_CACHE: u32 = 0x0042_4020;
const SSX_MAIN: u32 = 0x0031_af80;
const EXIT: u32 = 0x0042_c6e8;

const INIT_SYS_RET: u32 = 0x0010_01a0;
const FLUSH_CACHE_RET: u32 = 0x0010_01a8;
const SSX_MAIN_RET: u32 = 0x0010_01c0;

// --- Boot state and layout. --------------------------------------------------------------------

/// BSS cleared by the entry loop: `0x004a_4c00` up to the first quadword at or past
/// `0x0053_f115` (the last store is at `0x0053_f120`; the loop exits with `0x0053_f130`).
const BSS_START: u32 = 0x004a_4c00;
const BSS_END: u32 = 0x0053_f115;
const BSS_QUAD: u32 = 0x10;
const BSS_LOOP_HEAD: u32 = 0x0010_012c;

/// `InitMainThread` arguments and the argument block in BSS.
const GP_INIT: u32 = 0x004a_30f0;
const STACK_BASE: u32 = 0x01fe_0000;
const STACK_SIZE: u32 = 0x0002_0000;
const ARGS_BLOCK: u32 = 0x004a_5c00;
const ROOT_RA: u32 = 0x0010_01d0;

/// `InitHeap` arguments: `_end` and size `-1` (the heap runs up to the stack).
const HEAP_START: u32 = 0x0053_f115;
const HEAP_SIZE_UNBOUNDED: u32 = 0xffff_ffff;

/// Boot syscalls and their instruction/return addresses.
const SYSCALL_INIT_MAIN_THREAD: u32 = 0x3c;
const SYSCALL_INIT_MAIN_THREAD_SITE: u32 = 0x0010_0178;
const SYSCALL_INIT_MAIN_THREAD_RET: u32 = 0x0010_017c;
const SYSCALL_INIT_HEAP: u32 = 0x3d;
const SYSCALL_INIT_HEAP_SITE: u32 = 0x0010_0194;
const SYSCALL_INIT_HEAP_RET: u32 = 0x0010_0198;

// --- Helpers. ----------------------------------------------------------------------------------

/// One syscall trap: `v1 = code`, return address `ret`, trap at `at`. False when the hook
/// unwound (the registers then belong to another job).
fn syscall_trap(c: &mut Cpu, code: u32, at: u32, ret: u32) -> bool {
    c.g[V1][0] = sx(code);
    c.pc = ret;
    c.syscall(at);
    c.pc == ret
}

/// Call `target` with whole 64-bit `a0`..`a3` (leaving `t0`..`t3` as the old body did), returning
/// to `ret`, and answer its whole 64-bit `v0`. Ends the function on an unwind.
fn call4(c: &mut Cpu, target: u32, ret: u32, a: [u64; 4]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, target, ret)?;
    Ok(c.g[V0][0])
}

/// The entry's architectural reset: zero GPRs 1..25 and 28..31 (both 64-bit halves), HI/LO, SA,
/// f0..f31, ACC and FCR31.
fn reset_state(c: &mut Cpu) {
    for r in (1..=25).chain(28..=31) {
        c.g[r] = [0; 2];
    }
    c.hi = [0; 2];
    c.lo = [0; 2];
    c.sa = 0;
    for f in c.f.iter_mut() {
        *f = 0;
    }
    c.facc = 0;
    c.fcr31 = 0;
}

// --- lbl_00100000 (0x00100000). ----------------------------------------------------------------

/// `lbl_00100000` (0x00100000): tail jump into `entry` (`0x0010_0008`) through the function
/// table, leaving every argument register untouched.
pub fn crt0_jump(c: &mut Cpu) {
    c.pc = ENTRY;
    call_indirect(c, ENTRY);
}

// --- entry (0x00100008). ----------------------------------------------------------------------

/// `entry` (0x00100008): the PS2 program entry, as a typed body. Resumable entry points are not
/// part of the installed replacement (the override slot is only entered at the start).
pub fn crt_entry(c: &mut Cpu) -> R<()> {
    reset_state(c);

    // Clear the BSS a quadword at a time; the store happens before the bound test, as in the
    // original loop (so the quadword at 0x0053_f120 is cleared too).
    let mut a = BSS_START;
    loop {
        c.sq(0, a);
        let more = a < BSS_END;
        a = a.wrapping_add(BSS_QUAD);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BSS_LOOP_HEAD);
        }
    }

    // InitMainThread(gp, stack, size, args, root ra): returns the main thread stack pointer.
    c.g[A0][0] = sx(GP_INIT);
    c.g[A1][0] = sx(STACK_BASE);
    c.g[A2][0] = sx(STACK_SIZE);
    c.g[A3][0] = sx(ARGS_BLOCK);
    c.g[T0][0] = sx(ROOT_RA);
    c.g[GP][0] = sx(GP_INIT);
    if !syscall_trap(
        c,
        SYSCALL_INIT_MAIN_THREAD,
        SYSCALL_INIT_MAIN_THREAD_SITE,
        SYSCALL_INIT_MAIN_THREAD_RET,
    ) {
        return Ok(());
    }
    if event_due(c) {
        deliver_event_here(c, SYSCALL_INIT_MAIN_THREAD_RET);
    }
    c.g[SP][0] = c.g[V0][0];

    // InitHeap(_end, -1): the heap runs up to the main stack.
    c.g[A0][0] = sx(HEAP_START);
    c.g[A1][0] = sx(HEAP_SIZE_UNBOUNDED);
    if !syscall_trap(
        c,
        SYSCALL_INIT_HEAP,
        SYSCALL_INIT_HEAP_SITE,
        SYSCALL_INIT_HEAP_RET,
    ) {
        return Ok(());
    }
    if event_due(c) {
        deliver_event_here(c, SYSCALL_INIT_HEAP_RET);
    }

    // _InitSys() and FlushCache(0).
    call4(c, INIT_SYS, INIT_SYS_RET, [0; 4])?;
    call4(c, FLUSH_CACHE, FLUSH_CACHE_RET, [0; 4])?;

    // Enable interrupts, then call ssx_main(argc, argv) with the block at 0x004a_5c00.
    c.ei();
    let argc = c.lw(ARGS_BLOCK);
    let argv = sx(ARGS_BLOCK.wrapping_add(4));
    let code = call4(c, SSX_MAIN, SSX_MAIN_RET, [argc, argv, 0, 0])?;

    // Tail-call exit(code), forwarding the whole 64-bit v0 in a0.
    call4(c, EXIT, SSX_MAIN_RET, [code, 0, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_crt0_jump(c: &mut Cpu) {
    crt0_jump(c);
}

fn a_crt_entry(c: &mut Cpu) {
    let _ = crt_entry(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0010_0000, a_crt0_jump, "lbl_00100000"),
    (0x0010_0008, a_crt_entry, "entry"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `crt0`).
    const GATE: u32 = DATA + 0x4b00;
    const MAGIC: u32 = 0x5e32_0041;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const CFG_ARGC: u32 = FIXTURE;
    const CFG_UNWIND_CALL: u32 = FIXTURE + 4;
    const CFG_UNWIND_SYSCALL: u32 = FIXTURE + 8;
    const RESULT: u32 = FIXTURE + 0x10;
    const RESULT_PC: u32 = FIXTURE + 0x18;

    const ENTRY_JUMP: u32 = 0x0010_0000;
    const UNWOUND_PC: u32 = 0xdead_0000;

    // BSS sentinel words seeded by the fixture (live target memory, outside the fixture range).
    const BSS_BEFORE: u32 = 0x004a_4bf0;
    const BSS_MID: u32 = 0x004a_8000;
    const BSS_TAIL_IN: u32 = 0x0053_f110;
    const BSS_TAIL_QUAD: u32 = 0x0053_f120;
    const BSS_AFTER: u32 = 0x0053_f130;

    /// Gated callees: record the call deterministically, then unwind if the fixture asks that
    /// target to unwind. With the gate off they fall back to the generated bodies.
    fn answer(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if c.bus.read32(CFG_UNWIND_CALL) == target {
            c.pc = UNWOUND_PC;
        }
    }

    fn fake_init_sys(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_init_sys),
                ssx3_ee::s15::f_0042c300__generated,
            );
        }
        answer(c, INIT_SYS);
    }

    fn fake_flush_cache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flush_cache),
                ssx3_ee::s15::f_00424020__generated,
            );
        }
        answer(c, FLUSH_CACHE);
    }

    fn fake_main(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_main), ssx3_ee::s10::f_0031af80__generated);
        }
        answer(c, SSX_MAIN);
    }

    fn fake_exit(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_exit), ssx3_ee::s15::f_0042c6e8__generated);
        }
        answer(c, EXIT);
    }

    fn arm() {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042C300),
                fake_init_sys,
                prev_cell(fake_init_sys),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424020),
                fake_flush_cache,
                prev_cell(fake_flush_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031AF80),
                fake_main,
                prev_cell(fake_main),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042C6E8),
                fake_exit,
                prev_cell(fake_exit),
            );
        });
    }

    /// The syscall fixture: the kernel's `InitMainThread` writes the boot argument block
    /// (here the fixture's `argc`), then records the trap deterministically and unwinds if the
    /// fixture names that syscall site.
    fn fixture_syscall(c: &mut Cpu, at: u32) {
        if at == SYSCALL_INIT_MAIN_THREAD_SITE {
            let argc = c.bus.read32(CFG_ARGC);
            c.bus.write32(ARGS_BLOCK, argc);
        }
        fakes::fake_syscall(c, at);
        if c.bus.read32(CFG_UNWIND_SYSCALL) == at {
            c.pc = UNWOUND_PC;
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm();
        c.bus.write32(GATE, MAGIC);
        c.hooks.syscall = fixture_syscall;
        c.pc = entry;
        // It ends with a halt behind `exit`.
        fakes::may_not_return();

        let argc = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 0x7fff_ffff,
            4 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        let (unwind_call, unwind_syscall) = match seed % 16 {
            10 => (0, SYSCALL_INIT_MAIN_THREAD_SITE),
            11 => (0, SYSCALL_INIT_HEAP_SITE),
            12 => (INIT_SYS, 0),
            13 => (FLUSH_CACHE, 0),
            14 => (SSX_MAIN, 0),
            15 => (EXIT, 0),
            _ => (0, 0),
        };
        c.bus.write32(CFG_ARGC, argc);
        c.bus.write32(CFG_UNWIND_CALL, unwind_call);
        c.bus.write32(CFG_UNWIND_SYSCALL, unwind_syscall);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);

        // Seed the cleared BSS and words on both sides of its boundaries, including the last
        // quadword the old loop stores (0x0053_f120) and the first word it leaves (0x0053_f130).
        for addr in [
            BSS_BEFORE,
            BSS_START,
            BSS_MID,
            BSS_TAIL_IN,
            BSS_TAIL_QUAD,
            BSS_AFTER,
        ] {
            c.bus.write32(addr, r.next_u32() | 1);
            c.bus.write32(addr + 4, r.next_u32() | 1);
        }
    }

    fn old_crt_entry(c: &mut Cpu) {
        ssx3_ee::s00::f_00100008__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT_PC, c.pc as u64);
    }

    fn new_crt_entry(c: &mut Cpu) {
        a_crt_entry(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT_PC, c.pc as u64);
    }

    /// Branches reached: the BSS clear loop taken and exit (sentinel words inside, at the last
    /// stored quadword and just past it); both boot syscalls returning normally and unwinding
    /// (seeds 10, 11); `_InitSys`, `FlushCache`, `ssx_main` and `exit` returning normally and
    /// unwinding (seeds 12..15); argc/argv load with zero, small, `0x7fff_ffff`, `0xffff_ffff`
    /// and random values. Not reached: the due-event branches (native code charges no cycles, so
    /// `cycles >= next_event` never holds at 60 Hz) and the generated twin's resume-head entries
    /// (the installed adapter is entered only at the function start).
    #[test]
    fn crt_entry_boundary() {
        fakes::boundary(old_crt_entry, new_crt_entry, 16, &|c, seed| {
            prepare(c, seed, ENTRY);
        });
    }

    fn old_crt0_jump(c: &mut Cpu) {
        ssx3_ee::s00::f_00100000__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT_PC, c.pc as u64);
    }

    fn new_crt0_jump(c: &mut Cpu) {
        a_crt0_jump(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT_PC, c.pc as u64);
    }

    /// Branches reached: the entry dispatch into `0x0010_0008` and, through the shared fixture,
    /// every normal and unwinding path of `entry` (seeds 0..15). Not reached: the due-event
    /// branches and the resume-head entries of `entry`.
    #[test]
    fn crt0_jump_boundary() {
        fakes::boundary(old_crt0_jump, new_crt0_jump, 16, &|c, seed| {
            prepare(c, seed, ENTRY_JUMP);
        });
    }
}
