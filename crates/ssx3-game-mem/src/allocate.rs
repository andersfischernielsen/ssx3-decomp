//! The allocation wrappers of the memory manager found during the intersection audit
//! (`docs/plans/single-loop.md`, cluster n10): `EA_MemAllocNamed` (0x317d70), its forwarding
//! thunk `operator_new_named` (0x317e30) and `MEM_FreeInternal` (0x319b48).
//!
//! `EA_MemAllocNamed(size, name, flags, extra)` derives the block alignment from `flags`, takes
//! the allocator's mutex, calls `MEM_AllocInternal(size, align, flags, extra)`, releases the
//! mutex and returns the block. The old body never reads `name` (`a1`). Every value is handled
//! as the whole 64-bit register: `size`, `flags` and `extra` reach `MEM_AllocInternal` unchanged
//! and the block comes back whole in `v0`. Only the alignment arithmetic works on low words:
//! bit 10 and bits 24..27 of `flags`, and the 32-bit sign of `size - 16`.
//!
//! `operator_new_named` hands its registers to `EA_MemAllocNamed` untouched (`a0`..`a3` whole;
//! `t0`..`t3` and the floats are left as they are) and returns its `v0`.
//!
//! `MEM_FreeInternal(block)` ignores a block that is zero as a whole register; otherwise
//! `MEM_IsPoolPointer(block)` decides, as a whole `v0` against zero, between `MEM_PoolFree(block)`
//! and `MEM_HeapFree(heap, block)`. The function is `void`: `v0` stays as the last callee (or
//! the caller, for a null block) left it, so the adapter does not write it.
//!
//! The callees are register-level (or typed elsewhere) and stay calls by address, so the call
//! logs match the old bodies'; `operator_new_named` calls `EA_MemAllocNamed` by address too.
//! Each callee gets the registers passed below only: the mutex calls and `MEM_IsPoolPointer` /
//! `MEM_PoolFree` read `a0`, `MEM_HeapFree` `a0` and `a1`, `MEM_AllocInternal` `a0`..`a3`.
//!
//! Not reproduced on purpose: cycle charges, the stack frames and saved `s0`..`s4`/`ra` of the
//! old bodies, and the stale `a1`..`a3` and scratch registers they pass on to callees that do
//! not read them. A callee that unwound ends the function; the later calls are skipped. The
//! allocator mutex's own words keep their layout in guest RAM (`game/lib/mutex.rs` reads them).

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;

/// The allocator's `EAMutex` (`cMemMan_m_mutex`).
const MEM_MUTEX: u64 = 0x0053_8b00;
/// The game heap `MEM_FreeInternal` hands non-pool blocks to (`0x500000 - 0xdb0`).
const MEM_HEAP: u64 = 0x004f_f250;
/// `flags` bit asking for 128-byte alignment.
const FLAG_ALIGN_128: u64 = 0x400;

/// Code this unit calls (register-level, or typed elsewhere).
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const MEM_ALLOC_INTERNAL: u32 = 0x0031_9a90;
const MEM_IS_POOL_POINTER: u32 = 0x0031_a088;
const MEM_POOL_FREE: u32 = 0x0031_9f68;
const MEM_HEAP_FREE: u32 = 0x0032_00c0;
const EA_MUTEX_LOCK: u32 = 0x003e_5700;
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;

/// Calls `f(a0, a1, a2, a3)` with whole 64-bit argument registers (`gcall` sign-extends a word)
/// and returns the whole 64-bit `v0`. `t0`..`t3` are left as they are.
fn call_wide(c: &mut Cpu, f: u32, a: [u64; 4]) -> Result<u64, Unwound> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The block alignment `EA_MemAllocNamed` derives from `flags`: `4 << n` when bits 24..27 hold
/// `n != 0`, else 0x80 for `FLAG_ALIGN_128`, else 16 (8 when the wrapped 32-bit `size - 16` is
/// negative: blocks under 16 bytes, and sizes from 0x8000_0010 up read as negative `int`s).
fn alloc_alignment(size: u64, flags: u64) -> u64 {
    let field = (flags as u32 >> 24) & 0xf;
    if field != 0 {
        4 << field
    } else if flags & FLAG_ALIGN_128 != 0 {
        0x80
    } else if ((size as u32).wrapping_sub(0x10) as i32) < 0 {
        8
    } else {
        16
    }
}

/// `void* EA_MemAllocNamed(size_t size, const char* name, int flags, size_t extra)` (0x317d70).
/// `name` is not read.
pub fn ea_mem_alloc_named(c: &mut Cpu, size: u64, flags: u64, extra: u64) -> Result<u64, Unwound> {
    let align = alloc_alignment(size, flags);
    call_wide(c, EA_MUTEX_LOCK, [MEM_MUTEX, 0, 0, 0])?;
    let block = call_wide(c, MEM_ALLOC_INTERNAL, [size, align, flags, extra])?;
    call_wide(c, EA_MUTEX_UNLOCK, [MEM_MUTEX, 0, 0, 0])?;
    // A new block: no typed object lives in it, and typed arrays in it learn their length here.
    if block != 0 {
        c.note_block(block as u32, size as u32);
    }
    Ok(block)
}

/// `void* operator_new_named(size_t size, const char* name, int flags, size_t extra)`
/// (0x317e30): `EA_MemAllocNamed` with the registers unchanged (`name` included, the callee
/// ignores it). A call by address, until the old `EA_MemAllocNamed` body is gone.
pub fn operator_new_named(
    c: &mut Cpu,
    size: u64,
    name: u64,
    flags: u64,
    extra: u64,
) -> Result<u64, Unwound> {
    call_wide(c, EA_MEM_ALLOC_NAMED, [size, name, flags, extra])
}

/// `void MEM_FreeInternal(void* block)` (0x319b48). `v0` is left as the last callee made it.
pub fn mem_free_internal(c: &mut Cpu, block: u64) -> Flow {
    if block == 0 {
        return Ok(());
    }
    // Typed guest objects living in the block go back into it first.
    c.free_block(block as u32);
    if call_wide(c, MEM_IS_POOL_POINTER, [block, 0, 0, 0])? != 0 {
        call_wide(c, MEM_POOL_FREE, [block, 0, 0, 0])?;
    } else {
        call_wide(c, MEM_HEAP_FREE, [MEM_HEAP, block, 0, 0])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Register adapters (the override table). `call_wide` overwrites `ra`: the register-level
// caller's goes back before returning. A body that was unwound leaves the machine as it is.

fn ea_mem_alloc_named_a(c: &mut Cpu) {
    let (size, flags, extra) = (abi::arg64(c, 0), abi::arg64(c, 2), abi::arg64(c, 3));
    let name = abi::arg64(c, 1) as u32;
    let ra = c.g[RA][0];
    if let Ok(block) = ea_mem_alloc_named(c, size, flags, extra) {
        if ssx3_ee_rt::census::recording() {
            let tag = if name == 0 {
                String::new()
            } else {
                c.bus.read_cstr(name)
            };
            ssx3_ee_rt::census::alloc(block as u32, size as u32, &tag);
        }
        c.g[V0][0] = block;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn operator_new_named_a(c: &mut Cpu) {
    let size = abi::arg64(c, 0);
    let name = abi::arg64(c, 1);
    let flags = abi::arg64(c, 2);
    let extra = abi::arg64(c, 3);
    let ra = c.g[RA][0];
    if let Ok(block) = operator_new_named(c, size, name, flags, extra) {
        c.g[V0][0] = block;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn mem_free_internal_a(c: &mut Cpu) {
    let block = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if mem_free_internal(c, block).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// The replacements of this unit: (address, register adapter, name).
/// EA_MemAllocNamed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ea_mem_alloc_named_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(ea_mem_alloc_named_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (size, flags, extra) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        let name = ssx3_ee_rt::cpu::sx(x1) as u32;
        let ra = c.g[RA][0];
        if let Ok(block) = ea_mem_alloc_named(c, size, flags, extra) {
            if ssx3_ee_rt::census::recording() {
                let tag = if name == 0 {
                    String::new()
                } else {
                    c.bus.read_cstr(name)
                };
                ssx3_ee_rt::census::alloc(block as u32, size as u32, &tag);
            }
            c.g[V0][0] = block;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// operator_new_named called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_operator_new_named_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00317e30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(operator_new_named_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let size = ssx3_ee_rt::cpu::sx(x0);
        let name = ssx3_ee_rt::cpu::sx(x1);
        let flags = ssx3_ee_rt::cpu::sx(x2);
        let extra = ssx3_ee_rt::cpu::sx(x3);
        let ra = c.g[RA][0];
        if let Ok(block) = operator_new_named(c, size, name, flags, extra) {
            c.g[V0][0] = block;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_7d70, ea_mem_alloc_named_a, "EA_MemAllocNamed"),
    (0x0031_7e30, operator_new_named_a, "operator_new_named"),
    (0x0031_9b48, mem_free_internal_a, "MEM_FreeInternal"),
];

// ---------------------------------------------------------------------------
// Tests: the typed wrappers against gated fakes of their callees, and each against its generated
// twin (the old body) through `fakes::boundary`.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, RA as FIXTURE_RA, Rng, fresh};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, S0, S1, S2, S3, S4, SP as SP_REG, T0, T1, T2, T3};

    /// The gate word of the fakes (the real callees run while it is off) and its magic.
    const GATE: u32 = DATA + 0x82a0;
    const MAGIC: u32 = 0x5e0a_002a;
    const SALT: u64 = 0x5e0a_002a_0000_0000;
    /// Where the wrappers record how the function ended: `pc`, then (when it returned to its
    /// caller) `v0`, `sp`, `ra` and both halves of `s0`..`s4`.
    const EXIT: u32 = DATA + 0x10000;
    /// The fakes' call counter, the index of the call that unwinds (`NO_UNWIND`: none), the
    /// `v0` each call answers (whole 64 bits) and the registers each call was made with
    /// (`a0`..`a3`, `t0`..`t3` whole, 0x40 bytes per call, only those its callee reads).
    const CALLS: u32 = DATA + 0x10100;
    const UNWIND_AT: u32 = DATA + 0x10104;
    const ANSWERS: u32 = DATA + 0x10200;
    const REGS: u32 = DATA + 0x10400;
    /// Where a fake unwinds to (`pc` is not the return address).
    const UNWOUND_PC: u32 = 0xdead_0000;
    const NO_UNWIND: u32 = u32::MAX;

    // The fakes of the callees: they record the whole registers their callee reads into RAM
    // (the call log compares a canonical or zero-extended word as 32 bits, so a truncation
    // would pass it), count the call, answer the whole 64-bit `v0` the fixture scripted for this
    // call index, and unwind at the call the fixture names.
    macro_rules! fake_callee {
        ($name:ident, $target:expr, $gen:path, $regs:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                let n = c.bus.read32(CALLS);
                c.bus.write32(CALLS, n + 1);
                for (i, r) in $regs.into_iter().enumerate() {
                    let v = c.g[r][0];
                    c.bus.write64(REGS + 0x40 * n + 8 * i as u32, v);
                }
                let answer = c.bus.read64(ANSWERS + 8 * n);
                fakes::fake_call(c, $target);
                c.g[V0][0] = answer;
                if n == c.bus.read32(UNWIND_AT) {
                    c.pc = UNWOUND_PC | n << 4;
                }
            }
        };
    }

    fake_callee!(
        fake_lock,
        EA_MUTEX_LOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        [A0]
    );
    fake_callee!(
        fake_unlock,
        EA_MUTEX_UNLOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        [A0]
    );
    fake_callee!(
        fake_alloc_internal,
        MEM_ALLOC_INTERNAL,
        ssx3_game_base::difftest::fakes::deleted_body,
        [A0, A1, A2, A3]
    );
    // The thunk forwards everything it was given, so this fake records all eight.
    fake_callee!(
        fake_alloc_named,
        EA_MEM_ALLOC_NAMED,
        ssx3_game_base::difftest::fakes::deleted_body,
        [A0, A1, A2, A3, T0, T1, T2, T3]
    );
    fake_callee!(
        fake_is_pool,
        MEM_IS_POOL_POINTER,
        ssx3_game_base::difftest::fakes::deleted_body,
        [A0]
    );
    fake_callee!(
        fake_pool_free,
        MEM_POOL_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        [A0]
    );
    fake_callee!(
        fake_heap_free,
        MEM_HEAP_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        [A0, A1]
    );

    /// Hooks the fakes, opens the gate and scripts the answers of the first three calls.
    fn arm(c: &mut Cpu, unwind_at: u32, answers: [u64; 3]) {
        hook(0x003e_5700, fake_lock, prev_cell(fake_lock));
        hook(0x003e_5760, fake_unlock, prev_cell(fake_unlock));
        hook(
            0x0031_9a90,
            fake_alloc_internal,
            prev_cell(fake_alloc_internal),
        );
        hook(0x0031_7d70, fake_alloc_named, prev_cell(fake_alloc_named));
        hook(0x0031_a088, fake_is_pool, prev_cell(fake_is_pool));
        hook(0x0031_9f68, fake_pool_free, prev_cell(fake_pool_free));
        hook(0x0032_00c0, fake_heap_free, prev_cell(fake_heap_free));
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND_AT, unwind_at);
        for (n, a) in answers.into_iter().enumerate() {
            c.bus.write64(ANSWERS + 8 * n as u32, a);
        }
    }

    /// How the function ended, in RAM: where it returned to, and on a return to the caller the
    /// whole `v0` and the registers the old body saved and restored.
    fn record_exit(c: &mut Cpu) {
        c.bus.write32(EXIT, c.pc);
        if c.pc == FIXTURE_RA {
            let words = [c.g[V0][0], c.g[SP_REG][0], c.g[RA][0]];
            for (i, w) in words.into_iter().enumerate() {
                c.bus.write64(EXIT + 8 + 8 * i as u32, w);
            }
            for (i, r) in [S0, S1, S2, S3, S4].into_iter().enumerate() {
                c.bus.write64(EXIT + 0x20 + 16 * i as u32, c.g[r][0]);
                c.bus.write64(EXIT + 0x28 + 16 * i as u32, c.g[r][1]);
            }
        }
    }

    fn new_alloc(c: &mut Cpu) {
        ea_mem_alloc_named_a(c);
        record_exit(c);
    }

    fn new_operator(c: &mut Cpu) {
        operator_new_named_a(c);
        record_exit(c);
    }

    fn new_free(c: &mut Cpu) {
        mem_free_internal_a(c);
        record_exit(c);
    }

    /// Runs a typed adapter on a machine with the fakes armed and the given registers, and checks
    /// that the registers a normal return preserves (`sp`, `s0`..`s4`) are untouched.
    fn run(
        adapter: fn(&mut Cpu),
        unwind_at: u32,
        answers: [u64; 3],
        regs: &[(usize, u64)],
    ) -> Box<Cpu> {
        let mut c = fresh();
        fakes::machine(&mut c, 1, SALT ^ 1, 0);
        arm(&mut c, unwind_at, answers);
        for &(r, v) in regs {
            c.g[r][0] = v;
        }
        let kept = [S0, S1, S2, S3, S4, SP_REG];
        let before = kept.map(|r| c.g[r]);
        adapter(&mut c);
        assert_eq!(kept.map(|r| c.g[r]), before, "callee-saved registers");
        c
    }

    /// The first `count` registers call `n` was made with.
    fn call_regs(c: &mut Cpu, n: u32, count: usize) -> Vec<u64> {
        (0..count)
            .map(|i| c.bus.read64(REGS + 0x40 * n + 8 * i as u32))
            .collect()
    }

    /// The calls a run made: all of them, or up to and including the one that unwound.
    fn calls_made(unwind_at: u32, all: u32) -> u32 {
        if unwind_at == NO_UNWIND {
            all
        } else {
            unwind_at + 1
        }
    }

    /// Extra arguments (`a3`): zero; small; a word with the sign bit; nonzero only in the upper
    /// half; all ones.
    const EXTRAS: [u64; 7] = [
        0,
        8,
        0x10,
        0x1_0000_0000,
        0xffff_ffff_ffff_ffff,
        0xffff_ffff_8000_0000,
        0x8000_0000,
    ];
    /// Blocks the allocation answers: null, a pointer, a sign-extended and a zero-extended
    /// kernel-segment pointer, noncanonical upper halves, all ones.
    const BLOCK_ANSWERS: [u64; 7] = [
        0,
        0x0080_1230,
        0xffff_ffff_8012_3450,
        0x0000_0000_8012_3450,
        0x1_0080_1230,
        0xdead_beef_0000_0000,
        0xffff_ffff_ffff_ffff,
    ];
    /// `(size, flags, alignment)` as the C++ reads: `4 << n` for the field in bits 24..27, else
    /// 0x80 for flag 0x400, else 16 (8 under 16 bytes); only low words count.
    const ALIGN_CASES: &[(u64, u64, u64)] = &[
        (0, 0, 8),
        (0xf, 0, 8),
        (0x10, 0, 16),
        (0x11, 0, 16),
        (0x200, 0, 16),
        (0x7fff_ffff, 0, 16),
        (0x8000_000f, 0, 16),
        // `size - 16` wraps negative as an `int`.
        (0x8000_0010, 0, 8),
        (0xffff_fff0, 0, 8),
        (0xffff_ffff_ffff_ffff, 0, 8),
        // Only the low word counts.
        (0x1_0000_0010, 0, 16),
        (0x1_0000_0005, 0, 8),
        (0x10, 0x400, 0x80),
        (0x5, 0x400, 0x80),
        (0x10, 0x1_0000_0400, 0x80),
        (0x10, 0x0100_0000, 8),
        (0x10, 0x0200_0000, 16),
        (5, 0x0300_0400, 0x20),
        (0x10, 0x0f00_0000, 0x20000),
        // Bits 28..31 are not part of the field.
        (0x10, 0xf000_0400, 0x80),
        (0x10, 0x8000_0000, 16),
        (0x10, 0xffff_ffff_8000_0000, 16),
        (0x10, 0xdead_beef_0500_0000, 0x80),
        (0x10, 0xffff_ffff_ffff_ffff, 0x20000),
    ];
    /// Blocks `MEM_FreeInternal` gets: null; ordinary pointers; canonical kernel-segment
    /// (sign-extended) and zero-extended pointers with the sign bit in the low word;
    /// noncanonical upper halves over a real low word; a zero low word under a nonzero upper
    /// half (not null as 64 bits); the extremes.
    const BLOCKS: [u64; 14] = [
        0,
        0x0080_2010,
        0x004f_f250,
        0xffff_ffff_8012_3450,
        0x0000_0000_8012_3450,
        0x1_0000_0000 | 0x0080_2010,
        0xdead_beef_0000_0000 | 0x0080_2010,
        0xffff_ffff_0000_0000 | 0x0080_2010,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        0x8000_0000_0000_0000,
        0xffff_ffff_ffff_ffff,
        0x1_ffff_ffff,
        0x7fff_ffff_8000_0000,
    ];
    /// What `MEM_IsPoolPointer` answers: zero is the heap path, everything else the pool path
    /// (also a value that is zero in its low word only).
    const POOLED: [u64; 7] = [
        0,
        1,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        0xffff_ffff_8000_0000,
        0x8000_0000,
        0xdead_beef_0000_0001,
    ];
    /// Sizes: zero and 16 either side; where the wrapped `size - 16` turns negative as an `int`
    /// (0x8000_0010) and where it does not (0x8000_000f); the pool limit 0x200; sizes with an
    /// upper half; all ones.
    const SIZES: [u64; 14] = [
        0,
        1,
        0xf,
        0x10,
        0x11,
        0x200,
        0x201,
        0x7fff_ffff,
        0x8000_000f,
        0x8000_0010,
        0xffff_fff0,
        0x1_0000_0010,
        0x1_0000_0005,
        0xffff_ffff_ffff_ffff,
    ];
    /// Flags: none; 0x400 alone; the explicit alignment field alone (1, 15) and with 0x400; bits
    /// above the field; a negative word; other low bits under a field; upper halves; all ones.
    const FLAGS: [u64; 12] = [
        0,
        0x400,
        0x0100_0000,
        0x0f00_0000,
        0x0f00_0400,
        0xf000_0400,
        0x8000_0000,
        0x0300_0080,
        0x1_0000_0400,
        0xdead_beef_0200_0000,
        0xffff_ffff_8000_0400,
        0xffff_ffff_ffff_ffff,
    ];

    fn wide(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    #[test]
    fn alloc_alignment_follows_the_flags() {
        for &(size, flags, want) in ALIGN_CASES {
            assert_eq!(
                alloc_alignment(size, flags),
                want,
                "size {size:#x}, flags {flags:#x}"
            );
        }
    }

    // Typed alone, so that a fake that was never reached cannot let the boundary tests pass
    // vacuously: the three calls in order (`a0` = mutex, the whole registers, mutex), the
    // alignment in `a1`, the calls after an unwind skipped, the block returned whole in `v0`
    // (not the unlock's answer) and `ra` back only on a normal return.
    #[test]
    fn named_alloc_forwards_whole_registers_under_the_mutex() {
        for (k, &(size, flags, align)) in ALIGN_CASES.iter().enumerate() {
            let extra = EXTRAS[k % EXTRAS.len()];
            let block = BLOCK_ANSWERS[k % BLOCK_ANSWERS.len()];
            for unwind_at in [NO_UNWIND, 0, 1, 2] {
                let regs = [(A0, size), (A1, !size), (A2, flags), (A3, extra)];
                let answers = [0x1111_1111_1111_1111, block, 0x7777_7777_7777_7777];
                let mut c = run(ea_mem_alloc_named_a, unwind_at, answers, &regs);
                let calls = calls_made(unwind_at, 3);
                let what = format!("{size:#x} {flags:#x} {extra:#x} unwind {unwind_at}");
                assert_eq!(c.bus.read32(CALLS), calls, "{what}");
                let want = [
                    vec![MEM_MUTEX],
                    vec![size, align, flags, extra],
                    vec![MEM_MUTEX],
                ];
                for n in 0..calls {
                    let got = call_regs(&mut c, n, want[n as usize].len());
                    assert_eq!(got, want[n as usize], "call {n}, {what}");
                }
                if unwind_at == NO_UNWIND {
                    assert_eq!(c.pc, FIXTURE_RA, "{what}");
                    assert_eq!(c.g[RA][0] as u32, FIXTURE_RA, "{what}");
                    assert_eq!(c.g[V0][0], block, "{what}");
                } else {
                    assert_eq!(c.pc, UNWOUND_PC | unwind_at << 4, "{what}");
                }
            }
        }
    }

    // `operator_new_named` forwards `a0`..`a3` (the name too) and leaves `t0`..`t3` as they were,
    // and returns whatever the callee answered, whole.
    #[test]
    fn operator_new_named_forwards_every_register_and_the_whole_block() {
        for (k, &block) in BLOCK_ANSWERS.iter().enumerate() {
            for unwind_at in [NO_UNWIND, 0] {
                let regs = [
                    (A0, ALIGN_CASES[k].0),
                    (A1, 0x0054_1000 + k as u64),
                    (A2, ALIGN_CASES[k].1),
                    (A3, EXTRAS[k % EXTRAS.len()]),
                    (T0, 0x1111_2222_3333_4444),
                    (T1, 0x5555_6666_7777_8888),
                    (T2, 0xffff_ffff_ffff_fff0),
                    (T3, 9),
                ];
                let mut c = run(operator_new_named_a, unwind_at, [block, 0, 0], &regs);
                let what = format!("block {block:#x} unwind {unwind_at}");
                assert_eq!(c.bus.read32(CALLS), 1, "{what}");
                let want: Vec<u64> = regs.iter().map(|&(_, v)| v).collect();
                assert_eq!(call_regs(&mut c, 0, 8), want, "{what}");
                if unwind_at == NO_UNWIND {
                    assert_eq!(c.pc, FIXTURE_RA, "{what}");
                    assert_eq!(c.g[RA][0] as u32, FIXTURE_RA, "{what}");
                    assert_eq!(c.g[V0][0], block, "{what}");
                } else {
                    assert_eq!(c.pc, UNWOUND_PC, "{what}");
                }
            }
        }
    }

    // `MEM_FreeInternal`: a null block makes no call and leaves `v0`; otherwise the pool check
    // gets the whole block, a zero answer (as 64 bits) sends it to the heap as `(heap, block)`,
    // any other (even zero in its low word) to the pool; the last callee's `v0` stays; an unwind
    // at either call ends the function.
    #[test]
    fn mem_free_internal_sends_the_whole_block_to_pool_or_heap() {
        const V0_BEFORE: u64 = 0x1234_5678_9abc_def0;
        const FREED: u64 = 0xffff_ffff_8765_4320;
        for &block in &BLOCKS {
            for pooled in POOLED {
                for unwind_at in [NO_UNWIND, 0, 1] {
                    let regs = [(A0, block), (V0, V0_BEFORE)];
                    let mut c = run(mem_free_internal_a, unwind_at, [pooled, FREED, 0], &regs);
                    let what = format!("block {block:#x} pooled {pooled:#x} unwind {unwind_at}");
                    if block == 0 {
                        assert_eq!(c.bus.read32(CALLS), 0, "{what}");
                        assert_eq!(c.pc, FIXTURE_RA, "{what}");
                        assert_eq!(c.g[V0][0], V0_BEFORE, "{what}");
                        continue;
                    }
                    let calls = calls_made(unwind_at, 2);
                    assert_eq!(c.bus.read32(CALLS), calls, "{what}");
                    assert_eq!(call_regs(&mut c, 0, 1), [block], "pool check, {what}");
                    if calls == 2 {
                        let want = if pooled == 0 {
                            vec![MEM_HEAP, block]
                        } else {
                            vec![block]
                        };
                        assert_eq!(call_regs(&mut c, 1, want.len()), want, "free, {what}");
                    }
                    if unwind_at == NO_UNWIND {
                        assert_eq!(c.pc, FIXTURE_RA, "{what}");
                        assert_eq!(c.g[RA][0] as u32, FIXTURE_RA, "{what}");
                        assert_eq!(c.g[V0][0], FREED, "{what}");
                    } else {
                        assert_eq!(c.pc, UNWOUND_PC | unwind_at << 4, "{what}");
                    }
                }
            }
        }
    }

    fn setup_alloc(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        let unwind = [NO_UNWIND, NO_UNWIND, 0, 1, 2][r.next_u32() as usize % 5];
        let extra = EXTRAS[r.next_u32() as usize % EXTRAS.len()];
        let block = BLOCK_ANSWERS[r.next_u32() as usize % BLOCK_ANSWERS.len()];
        // The unlock's answer differs from the block: `v0` must come back as the block.
        arm(c, unwind, [wide(&mut r), block, 0x7777_7777_7777_7777]);
        // `a1` (the name) keeps its random value: the old body never reads it.
        c.g[A0][0] = SIZES[seed as usize % SIZES.len()];
        c.g[A2][0] = FLAGS[seed as usize / SIZES.len() % FLAGS.len()];
        c.g[A3][0] = extra;
    }

    fn setup_operator(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        let unwind = if r.next_u32() % 4 == 0 { 0 } else { NO_UNWIND };
        let block = BLOCK_ANSWERS[seed as usize % BLOCK_ANSWERS.len()];
        arm(c, unwind, [block, 0, 0]);
        c.g[A0][0] = SIZES[r.next_u32() as usize % SIZES.len()];
        c.g[A1][0] = [0, 0x0054_1000, wide(&mut r)][seed as usize % 3];
        c.g[A2][0] = FLAGS[r.next_u32() as usize % FLAGS.len()];
        c.g[A3][0] = EXTRAS[r.next_u32() as usize % EXTRAS.len()];
        // `t0`..`t3` keep their random values: the thunk must leave them alone.
    }

    fn setup_free(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        let unwind = [NO_UNWIND, NO_UNWIND, 0, 1][r.next_u32() as usize % 4];
        let pooled = POOLED[seed as usize / BLOCKS.len() % POOLED.len()];
        arm(c, unwind, [pooled, wide(&mut r), 0]);
        c.g[A0][0] = BLOCKS[seed as usize % BLOCKS.len()];
        // `v0` keeps its random value: a null block must leave it.
    }

    // Branches: the grid is every size against every flags value (alignment 8, 16, 0x80 and
    // `4 << n`, from low words under noncanonical upper halves), with random extras and block
    // answers; each run has no unwind or an unwind at the lock, `MEM_AllocInternal` or the
    // unlock (the remaining calls are skipped, `ra` is not restored). The fakes record the
    // whole `a0`..`a3` of `MEM_AllocInternal` and `a0` of the mutex calls, the exit record
    // compares where each side returned to, the whole `v0` (the block, not the unlock's
    // answer) and the registers a normal return preserves.
    #[test]
    fn ea_mem_alloc_named_boundary() {
        fakes::boundary(
            new_alloc,
            SIZES.len() as u32 * FLAGS.len() as u32,
            &|c, seed| setup_alloc(c, seed, 0x0031_7d70),
        );
    }

    // The thunk with scrambled `t0`..`t3`, random names and whole-register wide answers: the
    // fake of `EA_MemAllocNamed` records all eight argument registers, and `v0` must come back
    // whole.
    #[test]
    fn operator_new_named_boundary() {
        fakes::boundary(new_operator, 56, &|c, seed| {
            setup_operator(c, seed, 0x0031_7e30)
        });
    }

    // Every block (null, ordinary, noncanonical upper halves, a zero low word under a nonzero
    // upper half) against every pool answer (zero: heap; others, also zero in the low word
    // only: pool); no unwind or one at the pool check or the free. The fakes record the whole
    // `a0` (and `a1` for the heap free): a block or an answer narrowed to its low word takes the
    // other path or passes a different register and fails; the null block makes no call and
    // leaves `v0`, as the exit record compares.
    #[test]
    fn mem_free_internal_boundary() {
        fakes::boundary(
            new_free,
            BLOCKS.len() as u32 * POOLED.len() as u32,
            &|c, seed| setup_free(c, seed, 0x0031_9b48),
        );
    }
}
