//! `MEM_AllocInternal` (0x319a90) and `MEM_Free` (0x2523a8), native: the allocation itself, which
//! `EA_MemAllocNamed` makes under the allocator's mutex, and the memory manager's own free.
//!
//! Small blocks come from the pools, the others from the main heap. Sizes, alignments and
//! addresses are whole 64-bit registers, as the originals compare and pass them. Registers a call
//! below does not set reach the callee as they came in, and `v0` holds what the original has in
//! it at that point, so a callee that sets no result hands the same value on.
//!
//! Left out on purpose: cycle charges, the old frames (they only saved registers) and the scratch
//! registers.

use crate::abi::arg64;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

/// `void* MEM_PoolAlloc(unsigned size)`.
const MEM_POOL_ALLOC: u32 = 0x0031_9e48;
/// `void* MEM_HeapMemalign(Heap* heap, unsigned align, unsigned size)`.
const MEM_HEAP_MEMALIGN: u32 = 0x0032_0058;
/// `void* MEM_HeapMemalignOffset(Heap* heap, unsigned align, unsigned size, unsigned offset)`.
const MEM_HEAP_MEMALIGN_OFFSET: u32 = 0x0032_0078;
/// `void EA_MemZero(void* block, unsigned size)`.
const EA_MEM_ZERO: u32 = 0x003e_6220;
/// `void EA_MemFree(void* block)`.
const EA_MEM_FREE: u32 = 0x0031_7e98;

/// The main heap.
const MEM_HEAP: u64 = 0x004f_f250;
/// The largest block the pools hold.
const POOL_MAX: u64 = 0x200;
/// The least alignment of a heap block.
const HEAP_ALIGN: u64 = 0x10;

/// Call `target` with `args`; its whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &Args) -> R<u64> {
    Ok(icall(c, target, args)?.v0)
}

/// `void* MEM_AllocInternal(unsigned size, unsigned align, int flags, unsigned offset)`
/// (0x319a90): a block of `size` bytes, or null. A block of up to [`POOL_MAX`] bytes with no
/// `offset` comes from the pools, whatever `align` says. Negative `flags` ask for cleared memory.
///
/// The callees get the four arguments where the original leaves them (it does not move the ones
/// it passes on): all of them for the pools, the offset in `a3` for the heap.
fn alloc_internal(c: &mut Cpu, size: u64, align: u64, flags: u64, offset: u64) -> R<u64> {
    let block = if offset == 0 && (1..=POOL_MAX).contains(&size) {
        c.g[V0][0] = HEAP_ALIGN - 1;
        call(
            c,
            MEM_POOL_ALLOC,
            &Args::whole(&[size, align, flags, offset]),
        )?
    } else {
        c.g[V0][0] = (align >= HEAP_ALIGN) as u64;
        let allocate = if offset == 0 {
            MEM_HEAP_MEMALIGN
        } else {
            MEM_HEAP_MEMALIGN_OFFSET
        };
        let args = Args::whole(&[MEM_HEAP, align.max(HEAP_ALIGN), size, offset]);
        call(c, allocate, &args)?
    };
    // A new block: no typed object lives in it, and typed arrays in it learn their length
    // here, whichever wrapper asked for it.
    if block != 0 {
        c.note_block(block as u32, size as u32);
    }
    if block != 0 && (flags as i64) < 0 {
        call(c, EA_MEM_ZERO, &Args::whole(&[block, size]))?;
    }
    Ok(block)
}

/// `int MEM_Free(void* block)` (0x2523a8): free a block unless it is null. Returns 1.
/// The block goes on in `a0`.
fn free(c: &mut Cpu, block: u64) -> R<u64> {
    if block != 0 {
        call(c, EA_MEM_FREE, &Args::whole(&[block]))?;
    }
    Ok(1)
}

/// Hand a result back to the caller; an unwind leaves the machine as it is.
fn finish(c: &mut Cpu, ra: u64, result: R<u64>) {
    if let Ok(v) = result {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_alloc_internal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [size, align, flags, offset] = std::array::from_fn(|i| arg64(c, i));
    let r = alloc_internal(c, size, align, flags, offset);
    finish(c, ra, r);
}

fn a_free(c: &mut Cpu) {
    adapt(c, e_free)
}

fn e_free(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(free(c, a.d(0))?))
}

/// The replacements of this unit: (address, register adapter, name).
/// MEM_Free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002523a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free)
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
        let ra = c.g[RA][0];
        let r = free(c, ssx3_ee_rt::cpu::sx(x0));
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_23a8, a_free, "MEM_Free"),
    (0x0031_9a90, a_alloc_internal, "MEM_AllocInternal"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};

    const SEEDS: u32 = 600;
    /// The fakes' gate, their call counter, the call index one unwinds at (all ones: none), what
    /// the wrappers keep, and by call index the answers and the journal.
    const GATE: u32 = DATA + 0x8380;
    const COUNTER: u32 = GATE + 0x4;
    const UNWIND_AT: u32 = GATE + 0x8;
    const RESULT: u32 = GATE + 0x10;
    const ANSWERS: u32 = GATE + 0x40;
    const JOURNAL: u32 = GATE + 0x100;
    const MAGIC: u32 = 0x5e0a_4c22;
    /// The answer that leaves `v0` as the caller had it.
    const KEEP_V0: u64 = 0x5e0a_4c4c_5e0a_4c4c;

    /// A result left alone, null, small, negative, zero under junk, and junk.
    const ANSWER_SCRIPT: [u64; 6] = [
        KEEP_V0,
        0,
        1,
        0xffff_ffff_8000_1234,
        0x1234_5678_0000_0000,
        0x0102_0304_a5b6_c7d8,
    ];

    /// `sp` and pointers into the frames below it as one token: the old bodies lower `sp` by
    /// their frame (and leave it lowered when a callee unwinds), the typed ones keep no frame.
    fn on_stack(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        crate::difftest::vectors::value_or_stack(v, &(sp - 0x4000..sp + 1))
    }

    /// Keep the whole `v0`, `sp` (as [`on_stack`] sees it) and `pc` a function ends with,
    /// returned or unwound.
    fn keep(c: &mut Cpu, f: GuestFn) {
        f(c);
        let ends = [c.g[V0][0], on_stack(c.g[SP][0]), c.pc as u64];
        for (i, v) in ends.into_iter().enumerate() {
            c.bus.write64(RESULT + 8 * i as u32, v);
        }
    }

    /// Journal the call: its entry `pc` and every whole register a callee may read. Then clobber
    /// the caller-saved registers, answer from the script, and return or unwind.
    fn answer(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let mut registers = [V0, A0, A1, A2, A3, T0, T1, T2, T3, SP].map(|r| c.g[r][0]);
        registers[9] = on_stack(registers[9]);
        let entry = [target as u64, c.pc as u64];
        for (i, v) in entry.into_iter().chain(registers).enumerate() {
            c.bus.write64(JOURNAL + 0x80 * n + 8 * i as u32, v);
        }
        for r in [
            AT, V1, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9,
        ] {
            c.g[r][0] = fakes::mix((n << 8 | r as u32) as u64);
        }
        let v = c.bus.read64(ANSWERS + 8 * n);
        if v != KEEP_V0 {
            c.g[V0][0] = v;
        }
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gates {
        ($(($name:ident, $addr:expr, $slot:expr, $gen:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    answer(c, $addr);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $name); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gates! {
        (fake_pool_alloc, MEM_POOL_ALLOC, ssx3_ee::s10::OVERRIDE_00319E48, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_memalign, MEM_HEAP_MEMALIGN, ssx3_ee::s10::OVERRIDE_00320058, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_memalign_offset, MEM_HEAP_MEMALIGN_OFFSET, ssx3_ee::s10::OVERRIDE_00320078, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mem_zero, EA_MEM_ZERO, ssx3_ee::s14::OVERRIDE_003E6220, ssx3_game_base::difftest::fakes::deleted_body),
        (fake_mem_free, EA_MEM_FREE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A register with `v` in its low word and junk above.
    fn junk_above(r: &mut Rng, v: u32) -> u64 {
        (r.next_u32() as u64) << 32 | v as u64
    }

    /// A machine at `entry` with the fakes armed, scripted answers and the unwinding call by
    /// seed, then `fix`.
    fn scripted(entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) -> impl Fn(&mut Cpu, u32) + '_ {
        move |c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            arm(c);
            c.bus.write32(COUNTER, 0);
            for i in 0..4 {
                let v = pick(&mut r, &ANSWER_SCRIPT);
                c.bus.write64(ANSWERS + 8 * i, v);
            }
            c.bus
                .write32(UNWIND_AT, [u32::MAX, 0, u32::MAX, 1, 2][seed as usize % 5]);
            fix(c, &mut r, seed);
        }
    }

    /// Sizes on both sides of the pool's limits, alignments on both sides of the least one, both
    /// signs of the flags and offsets, each also as a value that only the upper word decides.
    #[test]
    fn alloc_internal_boundary() {
        const HIGH: u64 = 0x0000_0001_0000_0000;
        let setup = scripted(0x0031_9a90, &|c, r, seed| {
            let random = r.next_u32() as u64;
            let small = 1 + random % 0x200;
            c.g[A0][0] = pick(
                r,
                &[
                    0,
                    1,
                    0x1ff,
                    0x200,
                    0x201,
                    0x202,
                    small,
                    small,
                    small,
                    random,
                    HIGH,
                    HIGH | 1,
                    u64::MAX,
                ],
            );
            c.g[A1][0] = pick(
                r,
                &[0, 1, 0xe, 0xf, 0x10, 0x11, 0x40, HIGH, HIGH | 1, u64::MAX],
            );
            c.g[A2][0] = pick(
                r,
                &[
                    0,
                    1,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff_8000_0000,
                    u64::MAX,
                    1 << 63,
                ],
            );
            c.g[A3][0] = pick(r, &[0, 0, 0, 1, 0x10, 0xffff_ffff_ffff_fff0, HIGH]);
            // Every eighth seed hands on nothing but distinct registers, to each allocator. The
            // pools and the plain heap call are only reached with no offset.
            if seed % 8 == 0 {
                let class = seed / 8 % 3;
                for a in [A0, A1, A2, A3] {
                    c.g[a][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                }
                if class != 0 {
                    c.g[A3][0] = 0;
                }
                if class == 1 {
                    c.g[A0][0] = small;
                }
            }
        });
        fakes::boundary(|c| keep(c, a_alloc_internal), 4 * SEEDS, &setup);
    }

    #[test]
    fn free_boundary() {
        let setup = scripted(0x0025_23a8, &|c, r, _| {
            let block = junk_above(r, 0x0080_1234);
            c.g[A0][0] = pick(r, &[0, 0x0080_1234, block, 0x0000_0001_0000_0000]);
        });
        fakes::boundary(|c| keep(c, a_free), SEEDS, &setup);
    }
}
