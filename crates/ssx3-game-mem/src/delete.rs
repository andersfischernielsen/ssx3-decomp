//! `src/bx/memman.cpp`: the two release wrappers, `__builtin_delete` (`operator delete`,
//! 0x317e50) and `EA_MemFree` (0x317e98), found during the intersection audit
//! (`docs/plans/single-loop.md`, cluster n10).
//!
//! Both are the same chain: `EAMutex_Lock(&mutex)`, `MEM_FreeInternal(block)`,
//! `EAMutex_Unlock(&mutex)` on the allocator's mutex. Ghidra types the block as 8 bytes, and
//! `MEM_FreeInternal` agrees: it tests the whole register against zero and hands it on whole
//! to the heap, so the block is a `u64` here and is forwarded unchanged (a pointer with a
//! noncanonical upper half is not null and is not truncated). The three callees are still
//! register-level (or typed elsewhere) and stay calls by address, so the call logs match the old
//! bodies'; each takes only `a0`.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and the saved `s0`/`s1`/`ra` of the
//! old bodies, and the old bodies passing their caller's `a1`..`a3` on to the callees (none of
//! the callees reads them). The callee's `v0` is left as it is, as in the old bodies. The
//! allocator mutex's own words keep their layout in guest RAM (`game/lib/mutex.rs` reads them).

use crate::abi;
use crate::call::{Flow, JOB_RA, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA};
use ssx3_ee_rt::funcs::GuestFn;

/// The allocator's `EAMutex` (`cMemMan_m_mutex`).
const MEM_MUTEX: u32 = 0x0053_8b00;
/// Code this unit calls (register-level, or typed elsewhere).
const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
const MEM_FREE_INTERNAL: u32 = 0x0031_9b48;

/// Calls `f(a0)` with a whole 64-bit `a0` (`gcall` sign-extends a word); `a1`..`a3` are zeroed
/// and the callee's `v0` is left where it is (the callees are `void`).
fn gcall_wide(c: &mut Cpu, f: u32, a0: u64) -> Flow {
    c.g[A0][0] = a0;
    for r in [A1, A2, A3] {
        c.g[r][0] = 0;
    }
    call_ptr(c, f, JOB_RA)
}

/// `MEM_FreeInternal(block)` under the allocator mutex. A callee that unwound ends the
/// function: the remaining calls are skipped.
fn free_under_mutex(c: &mut Cpu, block: u64) -> Flow {
    gcall_wide(c, MUTEX_LOCK, MEM_MUTEX as u64)?;
    gcall_wide(c, MEM_FREE_INTERNAL, block)?;
    gcall_wide(c, MUTEX_UNLOCK, MEM_MUTEX as u64)
}

/// `void __builtin_delete(void* block)` (0x317e50, `operator delete`).
pub fn builtin_delete(c: &mut Cpu, block: u64) -> Flow {
    free_under_mutex(c, block)
}

/// `void EA_MemFree(void* block)` (0x317e98).
pub fn ea_mem_free(c: &mut Cpu, block: u64) -> Flow {
    free_under_mutex(c, block)
}

// ---------------------------------------------------------------------------
// Register adapters (the override table).

/// Reads the whole `a0`, runs `body` and returns to the caller. `gcall` overwrites `ra`: the
/// register-level caller's goes back before returning. A body that was unwound leaves the
/// machine as it is.
fn adapt(c: &mut Cpu, body: fn(&mut Cpu, u64) -> Flow, block: u64) {
    let ra = c.g[RA][0];
    if body(c, block).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn builtin_delete_a(c: &mut Cpu) {
    adapt(c, builtin_delete, abi::arg64(c, 0));
}

fn ea_mem_free_a(c: &mut Cpu) {
    adapt(c, ea_mem_free, abi::arg64(c, 0));
}

/// The replacements of this unit: (address, register adapter, name).
/// __builtin_delete called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_builtin_delete_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317e50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(builtin_delete_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, builtin_delete, ssx3_ee_rt::cpu::sx(x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EA_MemFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ea_mem_free_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317e98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(ea_mem_free_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        adapt(c, ea_mem_free, ssx3_ee_rt::cpu::sx(x0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_7e50, builtin_delete_a, "__builtin_delete"),
    (0x0031_7e98, ea_mem_free_a, "EA_MemFree"),
];

// ---------------------------------------------------------------------------
// Tests: each wrapper against its generated twin (the old body) through
// `fakes::boundary_mapped`.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, RA as FIXTURE_RA, fresh};
    use ssx3_ee_rt::cpu::reg::{S0, S1, SP as SP_REG};

    /// The gate word of the fakes (the real callees run while it is off) and its magic.
    const GATE: u32 = DATA + 0x8290;
    const MAGIC: u32 = 0x5e0a_0029;
    /// Where the wrappers record how the function ended: `pc`, then (when it returned to its
    /// caller) `sp`, `ra`, and both halves of `s0` and `s1`.
    const EXIT: u32 = DATA + 0x10000;
    /// The fakes' call counter, the index of the call that unwinds (`u32::MAX`: none) and the
    /// whole `a0` each call was made with.
    const CALLS: u32 = DATA + 0x10100;
    const UNWIND_AT: u32 = DATA + 0x10104;
    const A0_LOG: u32 = DATA + 0x10110;
    /// Where a fake unwinds to (`pc` is not the return address).
    const UNWOUND_PC: u32 = 0xdead_0000;
    const SEEDS: u32 = 120;
    const GRID: u32 = 56;

    // The fakes of the three callees: they record the whole `a0` into RAM (the call log
    // compares a canonical or zero-extended word as 32 bits, so a truncation to a word would
    // pass it), count the call, and unwind at the call the fixture names.
    macro_rules! fake_callee {
        ($name:ident, $target:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                let n = c.bus.read32(CALLS);
                c.bus.write32(CALLS, n + 1);
                c.bus.write64(A0_LOG + 8 * n, c.g[A0][0]);
                fakes::fake_call(c, $target);
                if n == c.bus.read32(UNWIND_AT) {
                    c.pc = UNWOUND_PC | n << 4;
                }
            }
        };
    }

    fake_callee!(
        fake_lock,
        MUTEX_LOCK,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_free,
        MEM_FREE_INTERNAL,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_unlock,
        MUTEX_UNLOCK,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    fn arm(c: &mut Cpu, unwind_at: u32) {
        hook(0x003e_5700, fake_lock, prev_cell(fake_lock));
        hook(0x0031_9b48, fake_free, prev_cell(fake_free));
        hook(0x003e_5760, fake_unlock, prev_cell(fake_unlock));
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND_AT, unwind_at);
    }

    /// How the wrapper ended, in RAM: where it returned to, and on a return to the caller the
    /// registers the old body saved and restored (`sp`, `ra`, `s0`, `s1` whole).
    fn record_exit(c: &mut Cpu) {
        c.bus.write32(EXIT, c.pc);
        if c.pc == FIXTURE_RA {
            let words = [
                c.g[SP_REG][0],
                c.g[RA][0],
                c.g[S0][0],
                c.g[S0][1],
                c.g[S1][0],
                c.g[S1][1],
            ];
            for (i, w) in words.into_iter().enumerate() {
                c.bus.write64(EXIT + 8 + 8 * i as u32, w);
            }
        }
    }

    fn new_delete(c: &mut Cpu) {
        builtin_delete_a(c);
        record_exit(c);
    }

    fn new_mem_free(c: &mut Cpu) {
        ea_mem_free_a(c);
        record_exit(c);
    }

    /// The block register: null; ordinary pointers; canonical kernel-segment (sign-extended)
    /// and zero-extended pointers with the sign bit in the low word; noncanonical upper halves
    /// over a real low word; a zero low word under a nonzero upper half (not null as 64 bits);
    /// and the extremes.
    const BLOCKS: [u64; 14] = [
        0,
        (DATA + 0x20010) as u64,
        0x004f_f250,
        0xffff_ffff_8012_3450,
        0x0000_0000_8012_3450,
        0x1_0000_0000 | (DATA + 0x20010) as u64,
        0xdead_beef_0000_0000 | (DATA + 0x20010) as u64,
        0xffff_ffff_0000_0000 | (DATA + 0x20010) as u64,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        0x8000_0000_0000_0000,
        0xffff_ffff_ffff_ffff,
        0x1_ffff_ffff,
        0x7fff_ffff_8000_0000,
    ];
    /// The call that unwinds: none, the lock, `MEM_FreeInternal`, the unlock.
    const UNWINDS: [u32; 4] = [u32::MAX, 0, 1, 2];

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x5e0a_0029_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c, UNWINDS[seed as usize % 4]);
        // `a1`..`a3` stay scrambled: none of the callees reads them.
        c.g[A0][0] = if seed < GRID {
            BLOCKS[(seed / 4) as usize % BLOCKS.len()]
        } else {
            (r.next_u32() as u64) << 32 | r.next_u32() as u64
        };
    }

    // Branches: none in the body; every block value of `BLOCKS` (grid) and random 64-bit
    // registers, each with no unwind and with an unwind at the lock, `MEM_FreeInternal` and
    // the unlock (the remaining calls are skipped, `ra` is not restored). The fakes record
    // the whole `a0` of each call, so a block truncated to its low word, or a mutex argument
    // other than 0x538b00, fails the RAM comparison; the exit record compares where each side
    // returned to and the registers a normal return preserves.
    #[test]
    fn builtin_delete_boundary() {
        fakes::boundary_mapped(
            new_delete,
            SEEDS,
            &|c, seed| setup(c, seed, 0x0031_7e50),
            fakes::kernel_map,
            &[],
        );
    }

    // The same fixtures for `EA_MemFree`.
    #[test]
    fn ea_mem_free_boundary() {
        fakes::boundary_mapped(
            new_mem_free,
            SEEDS,
            &|c, seed| setup(c, seed, 0x0031_7e98),
            fakes::kernel_map,
            &[],
        );
    }

    // The typed wrappers alone, so that a fake that was never reached cannot let the boundary
    // tests pass vacuously: the three calls in order with `a0` = mutex, the whole block, mutex,
    // the calls after an unwind skipped, and `ra` back only on a normal return.
    #[test]
    fn free_forwards_the_whole_block_under_the_mutex() {
        for adapter in [builtin_delete_a as fn(&mut Cpu), ea_mem_free_a] {
            for block in BLOCKS {
                for unwind_at in UNWINDS {
                    let mut c = fresh();
                    fakes::machine(&mut c, 1, 0x5e0a_0029_0000_0001, 0);
                    arm(&mut c, unwind_at);
                    c.g[A0][0] = block;
                    adapter(&mut c);
                    let calls = unwind_at.saturating_add(1).min(3);
                    assert_eq!(c.bus.read32(CALLS), calls, "{block:#x} unwind {unwind_at}");
                    let args = [MEM_MUTEX as u64, block, MEM_MUTEX as u64];
                    for (n, want) in args.into_iter().enumerate().take(calls as usize) {
                        let got = c.bus.read64(A0_LOG + 8 * n as u32);
                        assert_eq!(got, want, "call {n}, {block:#x}, unwind {unwind_at}");
                    }
                    if unwind_at < 3 {
                        assert_eq!(c.pc, UNWOUND_PC | unwind_at << 4);
                    } else {
                        assert_eq!(c.pc, FIXTURE_RA);
                        assert_eq!(c.g[RA][0] as u32, FIXTURE_RA);
                    }
                }
            }
        }
    }
}
