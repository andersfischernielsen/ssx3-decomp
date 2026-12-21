//! `src/bx/cubicspline.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Frame;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x0031_99d0, mem_get_heap_info, "MEM_GetHeapInfo")];

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Memory-pool free lists: push a block onto the singly linked free list stored
// at a fixed offset inside the pool's base (the new head is written into the
// block's `next` word and into the pool head).

pub(crate) mod oc230_spline {}

pub(crate) mod pool_alloc {}

// ---------------------------------------------------------------------------
// DLHeap_Memalign (0x31f2c8)

// ---------------------------------------------------------------------------
// DLHeap_Free (0x31ed60)

// ---------------------------------------------------------------------------
// MEM_Pool256Alloc (0x320408, cubicspline.cpp)

// ---------------------------------------------------------------------------
// cCSICubicSpline_AddPoint (0x31d7e0)

// ---------------------------------------------------------------------------
// MEM_Pool64Alloc (0x320368)

// ---------------------------------------------------------------------------
// cCSICubicSpline_Solve (0x31d8b0, cubicspline.cpp)

pub(crate) mod dl_consolidate_f {}

// ---------------------------------------------------------------------------
// MEM_Pool16Alloc (0x3202f8)

pub(crate) mod oc308_av {}

// ---------------------------------------------------------------------------
// cCSICubicSpline_Alloc (0x31d660)

pub(crate) mod callee {

    use super::ee;
    use crate::call::Callee;

    /// `MEM_IsValidBlockLink` (0x252248): free-list link tag check.
    pub(crate) const MEM_IS_VALID_BLOCK_LINK: Callee = Callee {
        addr: 0x0025_2248,
        f: ee::s06::f_00252248,
    };

    /// `operator new` (0x317e30): the sized allocator entry.
    pub(crate) const OPERATOR_NEW_NAMED: Callee = Callee {
        addr: 0x0031_7e30,
        f: ee::s10::f_00317e30,
    };

    /// `EAMutex_Lock` (0x3e5700).
    pub(crate) const EA_MUTEX_LOCK: u32 = 0x003e_5700;

    /// `EAMutex_Unlock` (0x3e5760).
    pub(crate) const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;

    /// `DLHeap_Mallinfo` (0x31fc20).
    pub(crate) const DL_HEAP_MALLINFO: Callee = Callee {
        addr: 0x0031_fc20,
        f: ee::s10::DLHeap_Mallinfo,
    };

    /// `MPEG2_Initialize_Buffer` (`0x003b1228`).
    pub(crate) const MPEG2_INITIALIZE_BUFFER: Callee = Callee {
        addr: 0x003b_1228,
        f: ee::s13::MPEG2_Initialize_Buffer,
    };

    /// `MPEG2_Get_Hdr` (`0x003b13d8`).
    pub(crate) const MPEG2_GET_HDR: Callee = Callee {
        addr: 0x003b_13d8,
        f: ee::s13::MPEG2_Get_Hdr,
    };

    /// `PS2_SONY_CODEC_INTERNAL_InitFrame` (`0x003b07f8`).
    pub(crate) const SONY_CODEC_INIT_FRAME: Callee = Callee {
        addr: 0x003b_07f8,
        f: ee::s13::PS2_SONY_CODEC_INTERNAL_InitFrame,
    };

    /// `sceMpegInit` (`0x00402708`), through the function table.
    pub(crate) const SCE_MPEG_INIT: u32 = 0x0040_2708;

    /// `sceMpegCreate` (`0x004027b8`), through the function table.
    pub(crate) const SCE_MPEG_CREATE: u32 = 0x0040_27b8;

    /// `sceMpegAddCallback` (`0x00402c08`), through the function table.
    pub(crate) const SCE_MPEG_ADD_CALLBACK: u32 = 0x0040_2c08;
}

// ---------------------------------------------------------------------------
// MEM_Pool512Alloc (0x320448)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// cCSICubicSpline_Init (0x31d700)

// ---------------------------------------------------------------------------
// cCSICubicSpline_Free (0x31d790)

// ---------------------------------------------------------------------------
// DLHeap_Malloc (0x31e818)

/// Heap-block node field offsets (`data = node + 0x10`).
pub(crate) const MEM_BLK_FLAGS: u32 = 0x2;

pub(crate) const MEM_BLK_SIZE: u32 = 0x4;

/// Free-list link offsets within a heap-block node: a free block threads
/// its free-list neighbours through its data area (`node + 0x10/0x14`),
/// not through the physical link words (`node + 0x8/0xc`). The coalesce
/// unlinks read and write these; the physical relinks use `BLK_*`.
pub(crate) const MEM_FREE_NEXT: u32 = 0x10;

pub(crate) const MEM_FREE_PREV: u32 = 0x14;

/// `int MEM_ValidateBlock(sMemBlock *blk)` (0x2522b0): check a heap block
/// header is well-formed and record the failure kind at `gp - 0x27c`.
/// Small blocks (`0x4253`) need the allocated bit, free blocks (`0x4246`)
/// the free bit plus two valid neighbour links, end-marked blocks
/// (`0x424D`) the big-endian `BEND` trailer after the data when flag
/// 0x2000 is set.
/// Returns 1 when the block is usable, 0 otherwise.
pub fn mem_validate_block(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = 0x4253;
        c.g[V1][0] = c.lhu(c.g[S0][0] as u32);
        let t = c.g[V1][0] != c.g[V0][0];
        c.g[T0][0] = 0;
        'done: {
            'out: {
                'err: {
                    if t {
                        // Not a small block: try the free-block tag below.
                    } else {
                        c.cycles += 4;
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(MEM_BLK_FLAGS));
                        c.g[V0][0] = c.g[V0][0] & 0x8000;
                        if c.g[V0][0] != 0 {
                            // Allocated small block: valid.
                            c.g[T0][0] = 1;
                            break 'out;
                        }
                        c.cycles += 2;
                        c.g[V0][0] = 0x2;
                        break 'err;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = 0x4246;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x424d;
                    if !t {
                        c.cycles += 4;
                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(MEM_BLK_FLAGS));
                        c.g[V0][0] = c.g[V0][0] & 0x4000;
                        if c.g[V0][0] == 0 {
                            // Plain block, never on the free list.
                            frame.restore(c, S0, 0x10);
                            break 'done;
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(MEM_FREE_NEXT));
                        callee::MEM_IS_VALID_BLOCK_LINK.call(c, 0x0025_230c)?;
                        c.g[T0][0] = c.g[V0][0];
                        if c.g[T0][0] == 0 {
                            // Bad forward link.
                            frame.restore(c, S0, 0x10);
                            break 'done;
                        }
                        c.cycles += 4;
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(MEM_FREE_PREV));
                        callee::MEM_IS_VALID_BLOCK_LINK.call(c, 0x0025_2320)?;
                        c.g[T0][0] = c.g[V0][0];
                        break 'out;
                    }
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x4;
                    if t {
                        break 'err;
                    }
                    c.cycles += 4;
                    c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(MEM_BLK_FLAGS));
                    c.g[V0][0] = c.g[V0][0] & 0x2000;
                    let t = c.g[V0][0] == 0;
                    c.g[A2][0] = 0x4245_0000;
                    if !t {
                        // End-marked block: the trailer is the big-endian
                        // word at `blk + size + 0x10`.
                        c.cycles += 16;
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(MEM_BLK_SIZE));
                        c.g[A2][0] = c.g[A2][0] | 0x4e44;
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S0][0] as u32));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x10));
                        c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                        c.g[A0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x1));
                        c.g[A1][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x2));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                        c.g[A0][0] = sx((c.g[A0][0] as u32) << 16);
                        c.g[A3][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x3));
                        c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                        c.g[A1][0] = sx((c.g[A1][0] as u32) << 8);
                        c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                        c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
                        let t = c.g[V0][0] != c.g[A2][0];
                        c.g[V0][0] = 0x3;
                        if t {
                            break 'err;
                        }
                    }
                    c.cycles += 2;
                    c.g[T0][0] = 1;
                    break 'out;
                }
                c.cycles += 1;
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x27c), c.g[V0][0]);
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x10);
        }
        c.cycles += 4;
        c.g[V0][0] = c.g[T0][0];
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Anonymous heap allocation wrappers.

// ---------------------------------------------------------------------------
// Heap queries and block moves.

/// `int MEM_GetHeapInfo(void)` (0x3199d0): free bytes on the main heap,
/// the heap total minus what the dlmalloc arena reports as in use.
pub fn mem_get_heap_info(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S1, 0x40);
        frame.save(c, S0, 0x50);
        frame.save_ra(c, 0x30);
        // The allocator mutex and the heap header.
        c.g[S1][0] = sx(0x540000u32.wrapping_sub(0x7500));
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, callee::EA_MUTEX_LOCK, 0x0031_99f0)?;
        c.g[A1][0] = sx(0x500000u32.wrapping_sub(0xdb0));
        c.g[A0][0] = c.g[SP][0];
        callee::DL_HEAP_MALLINFO.call(c, 0x0031_9a00)?;
        c.g[V0][0] = Addr(sp(c).wrapping_add(0x1c)).lw(c);
        c.g[A0][0] = c.g[S1][0];
        c.g[S0][0] = Addr(r32(c, GP).wrapping_add(0xdd0)).lw(c);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
        call_ptr(c, callee::EA_MUTEX_UNLOCK, 0x0031_9a14)?;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x40);
        frame.restore(c, S0, 0x50);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Small-block pools.

// ---------------------------------------------------------------------------
// MEM_Pool8Alloc (0x3202c0)

// ---------------------------------------------------------------------------
// MEM_ReportPoolStatN (0x320518..0x320548): pool-statistics hooks. Each body
// is empty (charges 2 cycles and returns), so each port is a leaf.

pub(crate) mod heap_alloc {}

/// The `switch (param + 4)` jump table of `DLHeap_Mallopt` (6 words, in the
/// game image).
#[cfg(test)]
pub(crate) const MALLOPT_TABLE: u32 = 0x0048_db50;

/// The case labels the table holds, in table order (`param` = -4 .. 1).
#[cfg(test)]
pub(crate) const MALLOPT_MMAP_MAX: u32 = 0x0031_fef0;

#[cfg(test)]
pub(crate) const MALLOPT_MMAP_THRESHOLD: u32 = 0x0031_fee4;

#[cfg(test)]
pub(crate) const MALLOPT_TOP_PAD: u32 = 0x0031_fed8;

#[cfg(test)]
pub(crate) const MALLOPT_TRIM_THRESHOLD: u32 = 0x0031_fecc;

#[cfg(test)]
pub(crate) const MALLOPT_NONE: u32 = 0x0031_ff04;

#[cfg(test)]
pub(crate) const MALLOPT_MXFAST: u32 = 0x0031_fe80;

// ---------------------------------------------------------------------------
// 0x00320550 EACore_StaticInitDestroy

// ---------------------------------------------------------------------------
// 0x0031e0e0 cCSICubicSpline_SampleRange
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    /// Runs a generated function to completion as a setup step.
    pub(crate) fn oc238_run(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *a;
        }
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(
            c.pc,
            crate::difftest::RA,
            "setup call {addr:#x} did not return"
        );
        c.g[V0][0]
    }

    // --------------------------------------------------------- DLHeap_Memalign

    // -- cCSICubicSpline_Free --------------------------------------------

    use crate::difftest::check_paths;

    use crate::difftest::events::driven;

    use crate::game::bx::bxstring::GP_EMPTY_STRING;
    pub(crate) use crate::game::fe::feasyncfile::tests::be_library;
    pub(crate) use crate::game::fe::feasyncfile::tests::heap_init;
    pub(crate) use crate::game::fe::feasyncfile::tests::pool_allocator_3;
    pub(crate) use crate::game::fe::feasyncfile::tests::world;

    /// Write `v` ORed with a nonzero filler (fixtures stay hard: no zero
    /// words where the port overwrites or sizes).
    pub(crate) fn write_filled(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v | 0x1111_1111);
    }

    driven!(gen_mem_heap_create, ee::s06::f_00251718__generated);

    driven!(gen_mem_heap_free_all, ee::s06::f_00251a08__generated);

    driven!(gen_mem_find_block_by_name, ee::s06::f_00251c38__generated);

    driven!(gen_mem_heap_add_region, ee::s06::f_00251d50__generated);

    driven!(gen_mem_dump_heap_info, ee::s06::f_00252010__generated);

    driven!(gen_mem_heap_free_block, ee::s06::f_002523d0__generated);

    driven!(gen_mem_heap_shrink_block, ee::s06::f_00252718__generated);

    /// Validate-block: tag from `seed % 4` (small, free, end-marked,
    /// unknown), the tag's steer bit from `(seed / 4) % 2`, link validity
    /// from `(seed / 8) % 3`, the trailer match from `(seed / 24) % 2`;
    /// the invalid-link tag, unknown tag, block size and mismatch byte
    /// each from their own digit, flag junk from the rng. Valid links
    /// stay `0x4246` so the real link check costs a pinned 32 cycles.
    pub(crate) fn mem_validate_block_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x2522b0, 0);
        const BLK: u32 = DATA + 0x2110;
        const LA: u32 = DATA + 0x3110;
        const LB: u32 = DATA + 0x3210;
        // Hard pre-fill: every word the port reads or writes is nonzero.
        for w in 0..0x1000u32 {
            write_filled(c, DATA + 0x2000 + 4 * w, r.next_u32());
        }
        // The failure cell the error arms record.
        write_filled(c, 0x004a_2e74, r.next_u32());
        let tag = match seed % 4 {
            0 => 0x4253,
            1 => 0x4246,
            2 => 0x424d,
            _ => [0x0000u32, 0x4242, 0xffff][(seed / 7 % 3) as usize],
        };
        let bit = match tag {
            0x4253 => 0x8000,
            0x4246 => 0x4000,
            0x424d => 0x2000,
            _ => 0,
        };
        let flags = (r.next_u32() & 0x0fff) | if seed / 4 % 2 == 1 { bit } else { 0 };
        let bad = [0x0000u32, 0x4242, 0x424d, 0x1234][(seed / 5 % 4) as usize];
        let (ta, tb) = match seed / 8 % 3 {
            0 => (0x4246, 0x4246),
            1 => (bad, 0x4246),
            _ => (0x4246, bad),
        };
        c.bus.write16(LA, ta as u16);
        c.bus.write16(LB, tb as u16);
        let size = [0x1ff0u32, 0x2ff0][(seed / 11 % 2) as usize];
        let end = BLK.wrapping_add(size).wrapping_add(0x10);
        let last = [0x45u8, 0x46, 0x47][(seed / 13 % 3) as usize];
        c.bus.write8(end, b'B');
        c.bus.write8(end + 1, b'E');
        c.bus.write8(end + 2, b'N');
        c.bus
            .write8(end + 3, if seed / 24 % 2 == 0 { b'D' } else { last });
        c.bus.write16(BLK, tag as u16);
        c.bus.write16(BLK + 0x2, flags as u16);
        c.bus.write32(BLK + 0x4, size);
        c.bus.write32(BLK + 0x10, LA);
        c.bus.write32(BLK + 0x14, LB);
        c.g[A0][0] = BLK as u64;
        c.pc = 0x0025_22b0;
    }

    /// Validate-block arms: small valid (17) / small stale (20); plain
    /// free (19); free with good links (93), bad first link (57), bad
    /// second link (94); unmarked end block (24); trailer good (40) /
    /// bad (39); unknown tag (19, same total as plain free: both seeded).
    #[test]
    fn mem_validate_block_matches() {
        check_paths(
            ee::s06::f_002522b0__generated,
            mem_validate_block,
            96,
            &[17, 19, 20, 24, 39, 40, 57, 93, 94],
            &mem_validate_block_setup,
        );
    }

    // ------------------------------------------------- anonymous allocation

    /// Machine with the BELibrary dummy, a world, the size-class pools and
    /// a real heap arena, plus the shared empty string the string copy
    /// path reads at `gp + GP_EMPTY_STRING`.
    pub(crate) fn heap_alloc_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        be_library(c);
        world(c);
        pool_allocator_3(c);
        heap_init(c);
        c.bus.write32(GAME_GP + GP_EMPTY_STRING, 0x0048_dcd4);
        r
    }

    // ------------------------------------------------------------ heap info

    #[test]
    fn mem_get_heap_info_matches() {
        // Straight-line: lock, mallinfo, unlock. The heap total is fixed;
        // the arena state is identical on both machines.
        check(
            ee::s10::f_003199d0__generated,
            mem_get_heap_info,
            24,
            &|c, seed| {
                let _r = heap_alloc_machine(c, seed, 0x3199_d0);
                c.bus.write32(GAME_GP + 0xdd0, 0x4_0000);
                c.pc = 0x0031_99d0;
            },
        );
    }

    // ---------------------------------------------------------- pool inits

    driven!(gen_init_pool8, ee::s10::f_003200e8__generated);

    driven!(gen_init_pool16, ee::s10::f_00320120__generated);

    driven!(gen_init_pool32, ee::s10::f_00320158__generated);

    driven!(gen_init_pool64, ee::s10::f_00320190__generated);

    driven!(gen_init_pool128, ee::s10::f_003201d8__generated);

    driven!(gen_init_pool256, ee::s10::f_00320220__generated);

    driven!(gen_init_pool512, ee::s10::f_00320270__generated);

    /// Matches-test setup: `seed % 9` the mode, `seed / 9 % 2` the heap
    /// word source, `seed / 18 % 2` the lock bit. All four walk
    /// directions, the FP-plain arm, split/no-split, the empty walk and
    /// the negative size.
    use crate::difftest::fakes::FAKE;

    driven!(gen_mem_heap_alloc_aligned, ee::s06::f_00252a10__generated);

    use crate::difftest::elf_image;

    #[test]
    fn mallopt_table_holds_the_case_labels() {
        let mut c = crate::difftest::fresh();
        elf_image(&mut c);
        let table: Vec<u32> = (0..6)
            .map(|i| c.bus.read32(MALLOPT_TABLE + 4 * i))
            .collect();
        assert_eq!(
            table,
            [
                MALLOPT_MMAP_MAX,
                MALLOPT_MMAP_THRESHOLD,
                MALLOPT_TOP_PAD,
                MALLOPT_TRIM_THRESHOLD,
                MALLOPT_NONE,
                MALLOPT_MXFAST
            ]
        );
    }

    // ----- shared DLHeap arena fixture -----------------------------------

    // ----- DLHeap_Realloc --------------------------------------------------

    // ----- DLHeap_IAlloc ---------------------------------------------------

    // ----- DLHeap_MemalignOffset ---------------------------------------------

    // ----- DLHeap_Mallinfo ---------------------------------------------------

    driven!(dlheap_mallinfo_gen, ee::s10::f_0031fc20__generated);

    /// The video free hook the dtor calls through (`0x510000 - 0x6bcc`).
    pub(crate) const DTOR_FREE_HOOK: u32 = 0x0050_9434;

    /// Link `n` nodes (0x40 apart from `first`) into the circular list
    /// whose head is `head`; each node's frame word at -4 is null so the
    /// real `FreeFrame` skips its SHP free.
    pub(crate) fn dtor_list(c: &mut Cpu, head: u32, first: u32, n: u32) {
        let nodes: Vec<u32> = (0..n).map(|i| first + 0x40 * i).collect();
        let ring: Vec<u32> = std::iter::once(head).chain(nodes.iter().copied()).collect();
        for (i, &x) in ring.iter().enumerate() {
            let next = if i + 1 < ring.len() {
                ring[i + 1]
            } else {
                head
            };
            let prev = if i == 0 {
                *ring.last().unwrap()
            } else {
                ring[i - 1]
            };
            c.bus.write32(x, next);
            c.bus.write32(x + 4, prev);
        }
        for &x in &nodes {
            c.bus.write32(x - 4, 0);
        }
    }

    /// The dtor fixture: the `+0x2c` buffer and `+0x78` IPU words (null or
    /// live, freed through the hook), the self-free flag in `a1`, and 0-2
    /// live nodes on each of the `+0x18` and `+0x20` frame lists, all
    /// chosen by separate seed digits.
    pub(crate) fn dtor_fixture(c: &mut Cpu, seed: u32) {
        const CTX: u32 = DATA + 0x100;
        for i in 0..0x30u32 {
            c.bus.write32(CTX + 4 * i, 0x5555_0000 + i);
        }
        c.bus
            .write32(CTX + 0x2c, if seed % 2 == 0 { 0 } else { DATA + 0x3000 });
        c.bus.write32(
            CTX + 0x78,
            if (seed / 2) % 2 == 0 {
                0
            } else {
                DATA + 0x3100
            },
        );
        dtor_list(c, CTX + 0x18, DATA + 0x1000, (seed / 8) % 3);
        dtor_list(c, CTX + 0x20, DATA + 0x1800, (seed / 24) % 3);
        c.bus.write32(DTOR_FREE_HOOK, FAKE);
        c.g[A0][0] = CTX as u64;
        c.g[A1][0] = ((seed / 4) % 2) as u64;
        c.pc = 0x003b_09a0;
    }

    driven!(init_gen, ee::s10::f_0031e260__generated);

    // -- EACore_StaticInitDestroy -------------------------------------------
}
