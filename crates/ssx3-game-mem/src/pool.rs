//! The pool free path of the block manager (`src/bx/memblockman.cpp`, `cMemBlockMan_free`):
//! `MEM_PoolFree` (0x319f68) and the seven free-list pushes it dispatches to, `MEM_Pool8Free` ..
//! `MEM_Pool512Free` (0x320488..0x320500), found during the intersection audit
//! (`docs/plans/single-loop.md`, cluster n10).
//!
//! `MEM_PoolFree(block)` finds the pool whose storage holds `block`: the pool bases are the words
//! at `gp + 0x2a60..0x2a84`, and a block belongs to a pool when the unsigned 32-bit difference
//! `block - base` is below the pool's storage size (`inPool<size>`). The pools are tried in the
//! order 8, 16, 32, 64, 128, 256, 512 bytes and the first one that matches wins (ranges can
//! overlap); a block outside every range is ignored. Only the low word of the register decides.
//! The chosen pool's push is called by address (the call logs of the boundary tests see it) as
//! `MEM_Pool<N>Free(base, block)`: `base` as the sign-extended word `lw` gave, `block` as the
//! whole incoming register. A callee that unwound ends the function.
//!
//! The pushes are `void` leaves of one shape: the free list is threaded through the free blocks
//! (a block's first word links to the next free one) and its head word lies right after the
//! pool's storage, at `base + size`. The guest layout stays: `MEM_Pool8Alloc`/`MEM_Pool16Alloc`
//! (`bx/cubicspline.rs`) and the remaining pool readers pop from the same words.
//!
//! Not reproduced on purpose: cycle charges, the dispatcher's stack frame and saved `ra`, the
//! scratch registers the old bodies leave behind (`v0` = the old head, `v1`, the shifted `a0` of
//! the larger pushes: nothing reads them, the dispatcher is the only caller of the pushes and is
//! `void`), and the incoming `a2`/`a3` the old dispatcher hands on stale: all seven pushes read
//! only `a0` and `a1`. Only the low words of `a0` and `a1` are addresses and values to the
//! pushes; the upper halves never matter to them.

use crate::abi;
use crate::call::{call_ptr, Flow, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Storage sizes of the seven pools in bytes: the range of block addresses a pool owns, and the
/// offset of its free-list head word from its base.
const POOL8_SIZE: u32 = 0x800;
const POOL16_SIZE: u32 = 0x2000;
const POOL32_SIZE: u32 = 0x6000;
const POOL64_SIZE: u32 = 0x32000;
const POOL128_SIZE: u32 = 0x25800;
const POOL256_SIZE: u32 = 0x20000;
const POOL512_SIZE: u32 = 0x20000;

/// `gp`-relative words holding the pool bases (`cMemBlockMan_m_container<N>`).
const GP_POOL8_BASE: u32 = 0x2a70;
const GP_POOL16_BASE: u32 = 0x2a60;
const GP_POOL32_BASE: u32 = 0x2a6c;
const GP_POOL64_BASE: u32 = 0x2a7c;
const GP_POOL128_BASE: u32 = 0x2a84;
const GP_POOL256_BASE: u32 = 0x2a78;
const GP_POOL512_BASE: u32 = 0x2a68;

/// `MEM_PoolFree`, and the pushes it calls by address.
const MEM_POOL_FREE: u32 = 0x0031_9f68;
const MEM_POOL8_FREE: u32 = 0x0032_0488;
const MEM_POOL16_FREE: u32 = 0x0032_0498;
const MEM_POOL32_FREE: u32 = 0x0032_04a8;
const MEM_POOL64_FREE: u32 = 0x0032_04b8;
const MEM_POOL128_FREE: u32 = 0x0032_04d0;
const MEM_POOL256_FREE: u32 = 0x0032_04e8;
const MEM_POOL512_FREE: u32 = 0x0032_0500;

/// One pool as the dispatcher sees it.
struct Pool {
    /// `gp` offset of the word holding the pool's base.
    base_at: u32,
    size: u32,
    /// The pool's push (`MEM_Pool<N>Free(base, block)`).
    free: u32,
}

/// The pools in the order the dispatcher tries them.
const POOLS: [Pool; 7] = [
    Pool {
        base_at: GP_POOL8_BASE,
        size: POOL8_SIZE,
        free: MEM_POOL8_FREE,
    },
    Pool {
        base_at: GP_POOL16_BASE,
        size: POOL16_SIZE,
        free: MEM_POOL16_FREE,
    },
    Pool {
        base_at: GP_POOL32_BASE,
        size: POOL32_SIZE,
        free: MEM_POOL32_FREE,
    },
    Pool {
        base_at: GP_POOL64_BASE,
        size: POOL64_SIZE,
        free: MEM_POOL64_FREE,
    },
    Pool {
        base_at: GP_POOL128_BASE,
        size: POOL128_SIZE,
        free: MEM_POOL128_FREE,
    },
    Pool {
        base_at: GP_POOL256_BASE,
        size: POOL256_SIZE,
        free: MEM_POOL256_FREE,
    },
    Pool {
        base_at: GP_POOL512_BASE,
        size: POOL512_SIZE,
        free: MEM_POOL512_FREE,
    },
];

/// `void MEM_PoolFree(void* block)` (0x319f68): pushes `block` on the free list of the first
/// pool whose range holds it, through that pool's push. The register is the whole 64 bits (the
/// range test reads its low word; the push gets it unchanged).
pub fn mem_pool_free(c: &mut Cpu, block: u64) -> Flow {
    let gp = c.g[GP][0] as u32;
    let at = block as u32;
    for pool in &POOLS {
        let base = c.lw(gp.wrapping_add(pool.base_at));
        if at.wrapping_sub(base as u32) < pool.size {
            return call_push(c, pool.free, base, block);
        }
    }
    Ok(())
}

/// Calls `MEM_Pool<N>Free(base, block)`: both registers whole, `a2`/`a3` zeroed (the push reads
/// only `a0` and `a1`).
fn call_push(c: &mut Cpu, push: u32, base: u64, block: u64) -> Flow {
    c.g[A0][0] = base;
    c.g[A1][0] = block;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, push, JOB_RA)
}

/// Pushes `block` on the free list whose head word is at `head`: the block's first word takes
/// the old head and the head word takes the block (stores in this order: a block that is the
/// head word itself ends up as the head).
fn push_free(c: &mut Cpu, head: u32, block: u32) {
    let next = c.lw(head);
    c.sw(block, next);
    c.sw(head, block as u64);
}

/// `void MEM_Pool8Free(MEM_Pool8* pool, void* block)` (0x320488).
pub fn mem_pool8_free(c: &mut Cpu, pool: u32, block: u32) {
    push_free(c, pool.wrapping_add(POOL8_SIZE), block);
}

/// `void MEM_Pool16Free(MEM_Pool16* pool, void* block)` (0x320498).
pub fn mem_pool16_free(c: &mut Cpu, pool: u32, block: u32) {
    push_free(c, pool.wrapping_add(POOL16_SIZE), block);
}

/// `void MEM_Pool32Free(void* pool, void* block)` (0x3204a8).
pub fn mem_pool32_free(c: &mut Cpu, pool: u32, block: u32) {
    push_free(c, pool.wrapping_add(POOL32_SIZE), block);
}

/// `void MEM_Pool64Free(void* pool, void* block)` (0x3204b8).
pub fn mem_pool64_free(c: &mut Cpu, pool: u32, block: u32) {
    push_free(c, pool.wrapping_add(POOL64_SIZE), block);
}

/// `void MEM_Pool128Free(void* pool, void* block)` (0x3204d0).
pub fn mem_pool128_free(c: &mut Cpu, pool: u32, block: u32) {
    push_free(c, pool.wrapping_add(POOL128_SIZE), block);
}

/// `void MEM_Pool256Free(void* pool, void* block)` (0x3204e8).
pub fn mem_pool256_free(c: &mut Cpu, pool: u32, block: u32) {
    push_free(c, pool.wrapping_add(POOL256_SIZE), block);
}

/// `void MEM_Pool512Free(void* pool, void* block)` (0x320500).
pub fn mem_pool512_free(c: &mut Cpu, pool: u32, block: u32) {
    push_free(c, pool.wrapping_add(POOL512_SIZE), block);
}

// ---------------------------------------------------------------------------
// Register adapters (the override table). The dispatcher's `call_push` overwrites `ra`: the
// register-level caller's goes back before returning. A body that was unwound leaves the
// machine as it is.

fn mem_pool_free_a(c: &mut Cpu) {
    let block = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if mem_pool_free(c, block).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

// The pushes are `void` leaves: `a0` and `a1` are read as words, nothing is returned.
macro_rules! push_adapter {
    ($adapter:ident, $typed:ident) => {
        fn $adapter(c: &mut Cpu) {
            let (pool, block) = (abi::arg(c, 0), abi::arg(c, 1));
            $typed(c, pool, block);
            abi::ret(c);
        }
    };
}

push_adapter!(mem_pool8_free_a, mem_pool8_free);
push_adapter!(mem_pool16_free_a, mem_pool16_free);
push_adapter!(mem_pool32_free_a, mem_pool32_free);
push_adapter!(mem_pool64_free_a, mem_pool64_free);
push_adapter!(mem_pool128_free_a, mem_pool128_free);
push_adapter!(mem_pool256_free_a, mem_pool256_free);
push_adapter!(mem_pool512_free_a, mem_pool512_free);

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (MEM_POOL_FREE, mem_pool_free_a, "MEM_PoolFree"),
    (MEM_POOL8_FREE, mem_pool8_free_a, "MEM_Pool8Free"),
    (MEM_POOL16_FREE, mem_pool16_free_a, "MEM_Pool16Free"),
    (MEM_POOL32_FREE, mem_pool32_free_a, "MEM_Pool32Free"),
    (MEM_POOL64_FREE, mem_pool64_free_a, "MEM_Pool64Free"),
    (MEM_POOL128_FREE, mem_pool128_free_a, "MEM_Pool128Free"),
    (MEM_POOL256_FREE, mem_pool256_free_a, "MEM_Pool256Free"),
    (MEM_POOL512_FREE, mem_pool512_free_a, "MEM_Pool512Free"),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin (the old body) through `fakes::boundary`
// (the dispatcher against gated fakes of the pushes, and once against the real pushes), and the
// typed functions alone for what the oracle cannot see.

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fresh, Rng, DATA, GAME_GP, RA as FIXTURE_RA};
    use ssx3_ee_rt::cpu::reg::SP as SP_REG;
    use std::ptr::addr_of_mut;

    /// The gate word of the fakes (the real pushes run while it is off) and its magic.
    const GATE: u32 = DATA + 0x82c0;
    const MAGIC: u32 = 0x5e0a_002c;
    const SALT: u64 = 0x5e0a_002c_0000_0000;
    /// Where the wrappers record how the function ended: `pc`, then (when it returned to its
    /// caller) `sp` and `ra` whole.
    const EXIT: u32 = DATA + 0x10000;
    /// The fakes' call counter, the index of the call that unwinds (`NO_UNWIND`: none), the
    /// target of each call (4 bytes) and the whole `a0` and `a1` of each call (0x10 bytes).
    const CALLS: u32 = DATA + 0x10100;
    const UNWIND_AT: u32 = DATA + 0x10104;
    const TARGETS: u32 = DATA + 0x10200;
    const REGS: u32 = DATA + 0x10300;
    /// Where a fake unwinds to (`pc` is not the return address).
    const UNWOUND_PC: u32 = 0xdead_0000;
    const NO_UNWIND: u32 = u32::MAX;

    /// Upper halves of a register: canonical zero- and sign-extension, one bit, noise.
    const HIS: [u32; 5] = [0, 0xffff_ffff, 1, 0xdead_beef, 0x8000_0000];
    /// Block addresses: ordinary, with the sign bit in the low word, tiny, at the top of the
    /// address space, just below the sign bit, kernel-segment-like.
    const BLOCK_LOWS: [u32; 6] = [
        DATA + 0x20010,
        0x8012_3450,
        0x0000_0100,
        0xffff_fff0,
        0x7fff_fff0,
        0x0100_0000,
    ];

    // The fakes of the seven pushes: they record the whole `a0` and `a1` into RAM (the call log
    // compares a canonical or zero-extended word as 32 bits, so a block truncated to its low
    // word would pass it; the pushes read nothing else), count the call and unwind at the call
    // the fixture names.
    macro_rules! fake_push {
        ($name:ident, $target:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let n = c.bus.read32(CALLS);
                c.bus.write32(CALLS, n + 1);
                c.bus.write32(TARGETS + 4 * n, $target);
                c.bus.write64(REGS + 0x10 * n, c.g[A0][0]);
                c.bus.write64(REGS + 0x10 * n + 8, c.g[A1][0]);
                fakes::fake_call(c, $target);
                if n == c.bus.read32(UNWIND_AT) {
                    c.pc = UNWOUND_PC | n << 4;
                }
            }
        };
    }

    fake_push!(fake8, MEM_POOL8_FREE, ssx3_ee::s10::f_00320488__generated);
    fake_push!(fake16, MEM_POOL16_FREE, ssx3_ee::s10::f_00320498__generated);
    fake_push!(fake32, MEM_POOL32_FREE, ssx3_ee::s10::f_003204a8__generated);
    fake_push!(fake64, MEM_POOL64_FREE, ssx3_ee::s10::f_003204b8__generated);
    fake_push!(
        fake128,
        MEM_POOL128_FREE,
        ssx3_ee::s10::f_003204d0__generated
    );
    fake_push!(
        fake256,
        MEM_POOL256_FREE,
        ssx3_ee::s10::f_003204e8__generated
    );
    fake_push!(
        fake512,
        MEM_POOL512_FREE,
        ssx3_ee::s10::f_00320500__generated
    );

    /// Hooks the fakes, opens the gate and names the call that unwinds.
    fn arm(c: &mut Cpu, unwind_at: u32) {
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320488),
            fake8,
            prev_cell(fake8),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320498),
            fake16,
            prev_cell(fake16),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003204A8),
            fake32,
            prev_cell(fake32),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003204B8),
            fake64,
            prev_cell(fake64),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003204D0),
            fake128,
            prev_cell(fake128),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_003204E8),
            fake256,
            prev_cell(fake256),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320500),
            fake512,
            prev_cell(fake512),
        );
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALLS, 0);
        c.bus.write32(UNWIND_AT, unwind_at);
    }

    /// How the function ended, in RAM: where it returned to, and on a return to the caller the
    /// registers the old body saved and restored.
    fn record_exit(c: &mut Cpu) {
        c.bus.write32(EXIT, c.pc);
        if c.pc == FIXTURE_RA {
            c.bus.write64(EXIT + 8, c.g[SP_REG][0]);
            c.bus.write64(EXIT + 16, c.g[RA][0]);
        }
    }

    // ------------------------------------------------------------------
    // MEM_PoolFree.

    /// The seven pool bases and the block register of one fixture.
    struct Case {
        block: u64,
        bases: [u32; 7],
    }

    /// Writes the pool bases into the `gp` words and the block into `a0`.
    fn install(c: &mut Cpu, case: &Case) {
        for (pool, base) in POOLS.iter().zip(case.bases) {
            c.bus.write32(GAME_GP.wrapping_add(pool.base_at), base);
        }
        c.g[A0][0] = case.block;
    }

    /// How far a block lies above a pool's base, as the unsigned 32-bit difference the range
    /// test reads: both sides of every limit, the block just below the base, and the sign bit.
    fn edges(size: u32) -> [u32; 14] {
        [
            0,
            1,
            4,
            size / 2,
            size - 4,
            size - 1,
            size,
            size + 1,
            size + 4,
            u32::MAX,
            u32::MAX - 3,
            0x7fff_ffff,
            0x8000_0000,
            0x8000_0000 + size,
        ]
    }

    /// A difference that is outside a pool's range, in four flavours.
    fn miss(size: u32, v: u32) -> u32 {
        [size, size + 4, u32::MAX, 0x8000_0000 + size][v as usize % 4]
    }

    // Fixture grids: A, one pool at each edge of its range with every other pool missing (hits
    // only inside the range; the block just below, at and past the limit, and across the sign
    // bit miss); B, every nonempty subset of pools holding the block, at the start and at the
    // last word of each range (the first pool of the subset wins; ranges overlap, with equal
    // and different bases); C, random differences with random blocks.
    const GRID_A: u32 = 7 * 14;
    const GRID_B: u32 = 127 * 2;
    const GRID_C: u32 = 60;
    const CASES: u32 = GRID_A + GRID_B + GRID_C;

    fn dispatch_case(i: u32) -> Case {
        let sizes = POOLS.map(|p| p.size);
        let mut r = Rng(0x5e0a_002c_0000_0001 ^ (i as u64) << 20);
        let mut low = BLOCK_LOWS[i as usize % BLOCK_LOWS.len()];
        let hi = HIS[(i as usize / BLOCK_LOWS.len()) % HIS.len()];
        let mut d = [0u32; 7];
        if i < GRID_A {
            let (j, e) = ((i / 14) as usize, (i % 14) as usize);
            for (k, dk) in d.iter_mut().enumerate() {
                *dk = if k == j {
                    edges(sizes[k])[e]
                } else {
                    miss(sizes[k], i)
                };
            }
        } else if i < GRID_A + GRID_B {
            let t = i - GRID_A;
            let (mask, v) = (1 + t / 2, t % 2);
            for (k, dk) in d.iter_mut().enumerate() {
                *dk = if mask >> k & 1 != 0 {
                    if v == 0 {
                        0
                    } else {
                        sizes[k] - 4
                    }
                } else {
                    miss(sizes[k], mask + k as u32)
                };
            }
        } else {
            if i % 3 == 0 {
                low = r.next_u32() & !3;
            }
            for (k, dk) in d.iter_mut().enumerate() {
                *dk = if r.next_u32() % 5 == 0 {
                    r.next_u32()
                } else {
                    edges(sizes[k])[r.next_u32() as usize % 14]
                };
            }
        }
        Case {
            block: (hi as u64) << 32 | low as u64,
            bases: d.map(|dk| low.wrapping_sub(dk)),
        }
    }

    /// The fixture of the boundary test with fake pushes: the case from the seed's high bits,
    /// no unwind or an unwind at the (only) push from its low bit. `a1`..`a3` stay scrambled:
    /// the old body hands them to the push, which does not read them.
    fn fake_setup(c: &mut Cpu, seed: u32) {
        let unwind = seed % 2 == 1;
        fakes::machine(c, seed, SALT, 0);
        c.pc = MEM_POOL_FREE;
        arm(c, if unwind { 0 } else { NO_UNWIND });
        install(c, &dispatch_case(seed / 2));
    }

    /// Where the real pushes' fixtures keep the block (they run for real, so every address the
    /// pushes touch must be RAM and aligned).
    const BLOCK_REAL: u32 = DATA + 0x60000;

    /// The fixture with the real pushes (the gate stays off): random aligned differences, a
    /// block in RAM, and random words in every head word a push reads.
    fn real_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, SALT ^ 0x1eaf, 0);
        c.pc = MEM_POOL_FREE;
        let block = BLOCK_REAL + 4 * (r.next_u32() & 0x3ff);
        let mut bases = [0u32; 7];
        for (base, pool) in bases.iter_mut().zip(&POOLS) {
            let d = if r.next_u32() % 2 == 0 {
                [0, 4, (pool.size / 2) & !3, pool.size - 4][r.next_u32() as usize % 4]
            } else {
                [
                    pool.size,
                    pool.size + 4,
                    0xffff_fffc,
                    0x8000_0000,
                    0x4000_0000,
                ][r.next_u32() as usize % 5]
            };
            *base = block.wrapping_sub(d);
            if d < pool.size {
                c.bus.write32(*base + pool.size, r.next_u32());
            }
        }
        c.bus.write32(block, r.next_u32());
        let hi = HIS[r.next_u32() as usize % HIS.len()];
        install(
            c,
            &Case {
                block: (hi as u64) << 32 | block as u64,
                bases,
            },
        );
    }

    fn old_pool_free(c: &mut Cpu) {
        ssx3_ee::s10::f_00319f68__generated(c);
        record_exit(c);
    }

    fn new_pool_free(c: &mut Cpu) {
        mem_pool_free_a(c);
        record_exit(c);
    }

    // Branches: every pool (grids A and B), the first-match priority among overlapping ranges
    // (grid B: all 127 subsets, equal and unequal bases), both sides of every limit
    // (`size - 1` hits, `size` misses), the block below the base (the difference wraps huge),
    // across the sign bit of the difference, a block outside every range (no call), bases with
    // the sign bit (`a0` sign-extended), and a block whose upper half is canonical, one bit or
    // noise (`a1` whole), each with no unwind and with an unwind at the push (the function ends
    // there: no `ra` restore). The fakes record the whole `a0`/`a1`, so a base or a block
    // truncated or extended differently fails the RAM comparison; the exit record compares
    // where each side returned and the registers a normal return preserves.
    #[test]
    fn mem_pool_free_boundary() {
        fakes::boundary(old_pool_free, new_pool_free, 2 * CASES, &fake_setup);
    }

    // The same function with the real pushes on both sides: the free-list words they write
    // (block link and head) must agree in RAM, whatever upper half the block register has.
    #[test]
    fn mem_pool_free_real_pushes_boundary() {
        fakes::boundary(old_pool_free, new_pool_free, 160, &real_setup);
    }

    /// Runs the typed adapter on a machine with the fakes armed; checks how it returned.
    fn typed_run(bases: [u32; 7], block: u64, unwind_at: u32) -> Box<Cpu> {
        let mut c = fresh();
        fakes::machine(&mut c, 1, SALT ^ 1, 0);
        arm(&mut c, unwind_at);
        install(&mut c, &Case { block, bases });
        let (sp, ra) = (c.g[SP_REG][0], c.g[RA][0]);
        mem_pool_free_a(&mut c);
        assert_eq!(c.g[SP_REG][0], sp, "sp");
        if unwind_at != NO_UNWIND && c.bus.read32(CALLS) > unwind_at {
            assert_eq!(c.pc, UNWOUND_PC | unwind_at << 4, "unwound pc");
            assert_eq!(c.g[RA][0] as u32, JOB_RA, "no ra restore after an unwind");
        } else {
            assert_eq!(c.pc, FIXTURE_RA, "returns to the caller");
            assert_eq!(c.g[RA][0], ra, "ra");
        }
        c
    }

    /// The calls the fakes saw: (target, whole `a0`, whole `a1`).
    fn calls_seen(c: &mut Cpu) -> Vec<(u32, u64, u64)> {
        let n = c.bus.read32(CALLS);
        let mut out = Vec::new();
        for i in 0..n {
            out.push((
                c.bus.read32(TARGETS + 4 * i),
                c.bus.read64(REGS + 0x10 * i),
                c.bus.read64(REGS + 0x10 * i + 8),
            ));
        }
        out
    }

    /// The sizes and push addresses as literals, so that a wrong constant cannot agree with
    /// itself.
    const SIZES: [u32; 7] = [0x800, 0x2000, 0x6000, 0x32000, 0x25800, 0x20000, 0x20000];
    const FREES: [u32; 7] = [
        0x0032_0488,
        0x0032_0498,
        0x0032_04a8,
        0x0032_04b8,
        0x0032_04d0,
        0x0032_04e8,
        0x0032_0500,
    ];

    // Disjoint pools (a megabyte apart): a block at both ends of a pool's range calls that
    // pool's push with the base and the whole block register (any upper half); a block at and
    // past the limit, or below the base, calls nothing and still returns.
    #[test]
    fn pool_free_calls_the_pool_that_holds_the_block() {
        let mut bases = [0u32; 7];
        for (k, base) in bases.iter_mut().enumerate() {
            *base = 0x0100_0000 + 0x0010_0000 * k as u32;
        }
        for (k, (&size, &free)) in SIZES.iter().zip(&FREES).enumerate() {
            let limits = [
                (0, true),
                (4, true),
                (size - 4, true),
                (size - 1, true),
                (size, false),
                (size + 4, false),
                (u32::MAX - 3, false),
                (u32::MAX, false),
            ];
            for (off, hit) in limits {
                for hi in [0u64, 1, 0xdead_beef, 0xffff_ffff] {
                    let block = hi << 32 | bases[k].wrapping_add(off) as u64;
                    let mut c = typed_run(bases, block, NO_UNWIND);
                    let seen = calls_seen(&mut c);
                    if hit {
                        assert_eq!(seen, [(free, bases[k] as u64, block)], "pool {k} +{off:#x}");
                    } else {
                        assert!(seen.is_empty(), "pool {k} +{off:#x}: {seen:x?}");
                    }
                }
            }
        }
    }

    // A base word with the sign bit reaches the push sign-extended (as `lw` leaves it) and the
    // block unchanged, whatever its upper half.
    #[test]
    fn pool_free_passes_a_signed_base_extended() {
        let mut bases = [0u32; 7];
        for (k, base) in bases.iter_mut().enumerate() {
            *base = 0x8000_0000 + 0x0010_0000 * k as u32;
        }
        for (k, &free) in FREES.iter().enumerate() {
            for hi in [0u64, 0xffff_ffff, 0x1234_5678] {
                let block = hi << 32 | (bases[k] + 8) as u64;
                let mut c = typed_run(bases, block, NO_UNWIND);
                let want = (bases[k] as u64) | 0xffff_ffff_0000_0000;
                assert_eq!(calls_seen(&mut c), [(free, want, block)], "pool {k}");
            }
        }
    }

    // Overlapping ranges: the first pool in the order 8, 16, 32, 64, 128, 256, 512 whose range
    // holds the block is chosen, whichever of the later ones also holds it; the rows give the
    // differences `block - base` of the seven pools.
    #[test]
    fn pool_free_prefers_the_smallest_pool() {
        let rows: [([u32; 7], Option<usize>); 11] = [
            ([0; 7], Some(0)),
            ([0x7ff, 0, 0, 0, 0, 0, 0], Some(0)),
            ([0x800, 0, 0, 0, 0, 0, 0], Some(1)),
            ([0x800, 0x1fff, 0, 0, 0, 0, 0], Some(1)),
            ([0x800, 0x2000, 0, 0, 0, 0, 0], Some(2)),
            ([0x800, 0x2000, 0x6000, 0, 0, 0, 0], Some(3)),
            ([0x800, 0x2000, 0x6000, 0x31fff, 0, 0, 0], Some(3)),
            ([0x800, 0x2000, 0x6000, 0x32000, 0, 0, 0], Some(4)),
            ([0x800, 0x2000, 0x6000, 0x32000, 0x25800, 0, 0], Some(5)),
            (
                [0x800, 0x2000, 0x6000, 0x32000, 0x25800, 0x20000, 0],
                Some(6),
            ),
            (
                [0x800, 0x2000, 0x6000, 0x32000, 0x25800, 0x20000, 0x20000],
                None,
            ),
        ];
        let block = 0x0200_0000u32;
        for (d, want) in rows {
            let bases = d.map(|dk| block.wrapping_sub(dk));
            let mut c = typed_run(bases, block as u64, NO_UNWIND);
            let seen = calls_seen(&mut c);
            match want {
                Some(k) => {
                    assert_eq!(seen, [(FREES[k], bases[k] as u64, block as u64)], "{d:x?}")
                }
                None => assert!(seen.is_empty(), "{d:x?}: {seen:x?}"),
            }
        }
    }

    // A push that unwinds ends the function: it stays where the push left it and `ra` is not
    // restored; with no push called there is nothing to unwind.
    #[test]
    fn pool_free_stops_when_the_push_unwinds() {
        let mut bases = [0x0100_0000u32; 7];
        bases[3] = 0x0300_0000;
        let mut c = typed_run(bases, 0x0300_0010, 0);
        assert_eq!(calls_seen(&mut c), [(FREES[3], 0x0300_0000, 0x0300_0010)]);
        let mut c = typed_run(bases, 0x0500_0000, 0);
        assert!(calls_seen(&mut c).is_empty());
    }

    // ------------------------------------------------------------------
    // The seven pushes.

    /// Where the pushes' fixtures keep their heads (the pool base is `head - size`) and blocks.
    const HEADS: u32 = DATA + 0x40000;
    const BLOCKS: u32 = DATA + 0x20000;
    const LEAF_CASES: u32 = 12;
    const LEAF_SEEDS: u32 = LEAF_CASES * 16;

    /// Fixture of a push of `size`: a pool whose head word holds a link (or is empty), a block
    /// elsewhere, on the head word, on the pool start or right next to the head, a pool that
    /// wraps around the address space (the head at a tiny address), and upper halves of `a0`
    /// and `a1` that are canonical, one bit or noise (only the low words are addresses).
    fn leaf_setup(c: &mut Cpu, seed: u32, entry: u32, size: u32) {
        let mut r = fakes::machine(c, seed, SALT ^ entry as u64, 0);
        c.pc = entry;
        let case = seed % LEAF_CASES;
        let head = if matches!(case, 5 | 6) {
            0x400 + (r.next_u32() & 0x3c)
        } else {
            HEADS + (r.next_u32() & 0x3fc)
        };
        let pool = head.wrapping_sub(size);
        let block = match case {
            2 | 6 => head,
            3 => pool,
            7 => head - 4,
            8 => head + 4,
            _ => BLOCKS + (r.next_u32() & 0xfffc),
        };
        let old_head = if case == 1 { 0 } else { r.next_u32() };
        c.bus.write32(head, old_head);
        c.bus.write32(block, r.next_u32());
        let his = [0, 0xffff_ffff, 1, 0xdead_beefu32];
        let hi0 = his[(seed / LEAF_CASES) as usize % 4] as u64;
        let hi1 = his[(seed / (4 * LEAF_CASES)) as usize % 4] as u64;
        c.g[A0][0] = hi0 << 32 | pool as u64;
        c.g[A1][0] = hi1 << 32 | block as u64;
    }

    // Branches (a push has none): a head with a link and an empty head (case 1); the block
    // elsewhere (0, 1, 4, 9..), on the head word (2: the head ends up as the block), on the
    // pool start (3), just before and after the head word (7, 8); a pool that wraps past the
    // top of the address space so that `pool + size` lands on a tiny address (5, 6); each with
    // every combination of canonical, one-bit and noise upper halves of `a0` and `a1`. The exit
    // record compares where each side returned, `sp` and `ra`.
    macro_rules! push_boundary {
        ($name:ident, $old:path, $adapter:ident, $entry:expr, $size:expr) => {
            #[test]
            fn $name() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    record_exit(c);
                }
                fn new(c: &mut Cpu) {
                    $adapter(c);
                    record_exit(c);
                }
                fakes::boundary_mapped(
                    old,
                    new,
                    LEAF_SEEDS,
                    &|c, seed| leaf_setup(c, seed, $entry, $size),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    push_boundary!(
        mem_pool8_free_boundary,
        ssx3_ee::s10::f_00320488__generated,
        mem_pool8_free_a,
        MEM_POOL8_FREE,
        POOL8_SIZE
    );
    push_boundary!(
        mem_pool16_free_boundary,
        ssx3_ee::s10::f_00320498__generated,
        mem_pool16_free_a,
        MEM_POOL16_FREE,
        POOL16_SIZE
    );
    push_boundary!(
        mem_pool32_free_boundary,
        ssx3_ee::s10::f_003204a8__generated,
        mem_pool32_free_a,
        MEM_POOL32_FREE,
        POOL32_SIZE
    );
    push_boundary!(
        mem_pool64_free_boundary,
        ssx3_ee::s10::f_003204b8__generated,
        mem_pool64_free_a,
        MEM_POOL64_FREE,
        POOL64_SIZE
    );
    push_boundary!(
        mem_pool128_free_boundary,
        ssx3_ee::s10::f_003204d0__generated,
        mem_pool128_free_a,
        MEM_POOL128_FREE,
        POOL128_SIZE
    );
    push_boundary!(
        mem_pool256_free_boundary,
        ssx3_ee::s10::f_003204e8__generated,
        mem_pool256_free_a,
        MEM_POOL256_FREE,
        POOL256_SIZE
    );
    push_boundary!(
        mem_pool512_free_boundary,
        ssx3_ee::s10::f_00320500__generated,
        mem_pool512_free_a,
        MEM_POOL512_FREE,
        POOL512_SIZE
    );

    // The typed pushes alone, with the head offsets as literals: two pushes build the chain
    // head -> second -> first -> (old head), the pool's own storage is untouched, and the push
    // returns to its caller with `sp` and `ra` as they were.
    #[test]
    fn pushes_build_the_free_list_after_the_pool_storage() {
        let adapters: [fn(&mut Cpu); 7] = [
            mem_pool8_free_a,
            mem_pool16_free_a,
            mem_pool32_free_a,
            mem_pool64_free_a,
            mem_pool128_free_a,
            mem_pool256_free_a,
            mem_pool512_free_a,
        ];
        let (pool, first, second) = (DATA + 0x40000, DATA + 0x20100, DATA + 0x20200);
        for (adapter, size) in adapters.into_iter().zip(SIZES) {
            let mut c = fresh();
            fakes::machine(&mut c, 1, SALT ^ 2, 0);
            c.bus.write32(pool + size, 0x1234_5670);
            for (block, hi) in [(first, 0u64), (second, 0xdead_beef)] {
                let (sp, ra) = (c.g[SP_REG][0], c.g[RA][0]);
                c.g[A0][0] = hi << 32 | pool as u64;
                c.g[A1][0] = hi << 32 | block as u64;
                adapter(&mut c);
                assert_eq!(c.pc, FIXTURE_RA, "size {size:#x}");
                assert_eq!((c.g[SP_REG][0], c.g[RA][0]), (sp, ra), "size {size:#x}");
            }
            assert_eq!(c.bus.read32(pool + size), second, "head, size {size:#x}");
            assert_eq!(
                c.bus.read32(second),
                first,
                "second -> first, size {size:#x}"
            );
            assert_eq!(c.bus.read32(first), 0x1234_5670, "first -> old head");
            assert_eq!(c.bus.read32(pool), 0, "pool start, size {size:#x}");
        }
    }
}
