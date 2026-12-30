//! `worldcache_3` (world cache), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldcache-3`): the section block allocator, the world-cache lifecycle,
//! hull-page sweeping/eviction and the streamer SDB attach.
//!
//! `SectionAllocator` and its blocks are read and changed typed (`world_tables`); `cWorldCache_Load`
//! adopts the memory manager, the shared table, the table-pointer array and the chunk resolver it
//! makes, and lends them to the register-level callees that get their addresses. The cache's hull records (`+0x3f0`, 0x18 bytes each) and the streamer's section states (`+0x14`)
//! stay in guest RAM at their real layouts, reached through the named offsets below. The cache and
//! its streamer are typed ([`ssx3_game_base::section_cache`]). Calls into code that is still
//! register-level stay `gcall`/`call_full` calls by address (same-unit calls included), so the call
//! logs match the generated twins'.
//!
//! `SectionAllocator_Alloc` (0x003a7878) is a plain Rust loop: an event due at its two old
//! back edges (`0x003a792c` take and `0x003a7978` scan) is delivered in place, so nothing
//! resumes at those heads (the adapter takes only the entry and hands other PCs to
//! `jump_out`). The caller's `s0..s2` and `ra` are kept in Rust; no function here uses a guest
//! frame.
//!
//! `cWorldCache_Load` (0x003a7fc0) is native: the three `cBXString` temporaries of its file name
//! (`<name>`, `str_a + <name>`, `... + str_b`) are Rust text values
//! (`ssx3_game_bx::bxstring::bx_string_*_value`: the same allocation, copy and free calls, no
//! guest cells).
//!
//! Floats: `cWorldCache_ctor`'s `cvt.s.w`/`mul.s`/`cvt.w.s` sequence uses [`FpuF32`];
//! `cWorldCache_EvictLowestPriorityHull` compares priorities with [`FpuF32`]'s `c.lt.s` order.
//! Not reproduced on purpose: cycle charges, guest stack frames, stale argument registers for callees that ignore them, register leftovers,
//! and event-delivery timing in the 60 Hz boundary fixtures (native code charges no cycles, so
//! the fixtures never make an event due; the loop back-edge checks remain at the old heads).
//! Kernel services: none.
#![allow(unused_assignments)]

use crate::abi::{arg, arg64, set_ret};
use crate::call::{Unwound, gvcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::worldview::{set_streamer_section_priority, set_streamer_section_state};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::section_cache::{
    FILE_SECTION_SIZE, FILE_SECTIONS, HULL_SLOT_SIZE, HullSlot, MAX_HULLS, MAX_SECTIONS,
    SectionCache, Streamer, cache_mut, hull_slot, hull_slot_address, set_section_tables,
    set_streamer_file, stream_reader, streamer, streamer_mut, with_hull_slot,
};
use ssx3_game_base::world_tables::{
    BLOCK_BYTES, ChunkResolve, SectionTable, WorldMemman, adopt_words, block as read_block,
    read_allocator, set_table_word, table_word, with_allocator, with_block,
};
use ssx3_game_bx::bxstring as bx;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_BLOCK_POOL_ALLOC_BLOCK: u32 = 0x003a_7768;
const WORLD_MEMMAN_FREE_SECTION_ALLOCATOR: u32 = 0x003a_7b98;
const SECTION_TABLE_DTOR: u32 = 0x003a_7d80;
const WORLD_CACHE_LOAD: u32 = 0x003a_7fc0;
const WORLD_CACHE_FREE_HULL_PAGE: u32 = 0x003a_8528;
const WORLD_CACHE_STREAMER_RESET: u32 = 0x003a_9188;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const WORLD_MEMMAN_CTOR: u32 = 0x003a_7a20;
const SECTION_TABLE_CTOR: u32 = 0x003a_7c88;
const FILE_LOAD: u32 = 0x003e_18c8;
const CHUNK_RESOLVE_CREATE: u32 = 0x003a_ad98;
const STREAM_MAN_INIT: u32 = 0x003a_6e98;
const STREAMER_ATTACH_SDB: u32 = 0x003a_9000;
const INIT_HULL_SLOTS: u32 = 0x003a_82c8;

// Literals and tags of `cWorldCache_Load`.
const STR_FILE_PREFIX: u32 = 0x004a_47c0;
const STR_FILE_SUFFIX: u32 = 0x004a_47c8;
const TAG_MEMMAN: u32 = 0x0049_4e30;
const TAG_SECTION_TABLE: u32 = 0x0049_4e40;
const TAG_SECTION_PTRS: u32 = 0x0049_4e50;
const FILE_LOAD_FLAGS: u64 = 0x0200_0000;
const LOAD_CLEAR_HEAD: u32 = 0x003a_80f8;
const CHUNK_VTABLE: u32 = 0x8;
const CHUNK_SLOT_DELTA: u32 = 0x10;
const CHUNK_SLOT_FN: u32 = 0x14;
const HDR_SECTION_TABLE_END: u32 = 0x50;
const HDR_SECTION_PAIRS: u32 = 0x18;

// --- Guest data, offsets and heads. -----------------------------------------------------------

// The block pools' size and a pool's free-list head (`BlockPool`, in `WorldMemman`).
const POOL_BYTES: u32 = 0x14;
const POOL_FREE_HEAD: u32 = 0x10;

// Offsets of `SectionAllocator` and `WorldBlock`, for the fixtures.
#[cfg(test)]
const ALLOC_COUNT: u32 = 0x8;
#[cfg(test)]
const ALLOC_HEAD: u32 = 0xc;
#[cfg(test)]
const ALLOC_CUR: u32 = 0x10;
#[cfg(test)]
const BLOCK_SIZE: u32 = 0x4;
#[cfg(test)]
const BLOCK_USED: u32 = 0x8;
#[cfg(test)]
const BLOCK_PAD: u32 = 0xc;
#[cfg(test)]
const BLOCK_NEXT: u32 = 0x14;

// The section file.
const HDR_SECTS: u32 = 0x8;
const HDR_NODES: u32 = 0xc;
const HDR_HULLS: u32 = 0x10;
const SECT_NODE: u32 = 0x1c;
const NODE_STRIDE: u32 = 0x60;
const NODE_LEFT: u32 = 0x50;
const NODE_RIGHT: u32 = 0x54;
const NODE_LEAF: u32 = 0x58;
const LEAF_STRIDE: u32 = 0x44;

// App singleton and its frame counter (gp + 0x2a74 is D_004A5B64).
const APP_INSTANCE_GP: u32 = 0x2a74;
const APP_FRAME_COUNT: u32 = 0x1c;
const APP_TICK_RATE: u32 = 0x10;
const GP_CTOR_SCALE: u32 = 0x23c4;

// SectionAllocator_Alloc resume points and extent.
const SECTION_ALLOC_ENTRY: u32 = 0x003a_7878;
const SECTION_ALLOC_TAKE: u32 = 0x003a_792c;
const SECTION_ALLOC_SCAN: u32 = 0x003a_7978;
const SECTION_ALLOC_END: u32 = 0x003a_7a20;
/// Where the pool's `AllocBlock` returns to: for an allocator without a block, and for a request
/// no block has room for. Plugins read them (`docs/plugins.md`).
const SECTION_ALLOC_FIRST_BLOCK: u32 = 0x003a_78a8;
const SECTION_ALLOC_NEXT_BLOCK: u32 = 0x003a_79d0;

// Loop back-edge heads of the structured loops.
const WORLD_CACHE_FREE_LOOP_HEAD: u32 = 0x003a_7f08;
const RELEASE_HULLS_LOOP_HEAD: u32 = 0x003a_8358;
const FLUSH_HULLS_LOOP_HEAD: u32 = 0x003a_8900;
const ATTACH_SECTS_LOOP_HEAD: u32 = 0x003a_9068;
const ATTACH_NODES_LOOP_HEAD: u32 = 0x003a_90c8;
const FREE_ALL_LOOP_HEAD: u32 = 0x003a_7838;
const EVICT_LOOP_HEAD: u32 = 0x003a_89f8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// The slot of `hull`. An index past the slots keeps the raw reads.
fn read_slot(c: &mut Cpu, cache: u32, hull: u32) -> HullSlot {
    if hull < MAX_HULLS {
        return hull_slot(c, cache, hull);
    }
    let at = hull_slot_address(cache, hull);
    c.peek_span(at, HULL_SLOT_SIZE, |c| read_raw_slot(c, at))
}

fn read_raw_slot(c: &mut Cpu, at: u32) -> HullSlot {
    let bytes = c.bus.read_bytes(at, HULL_SLOT_SIZE as usize);
    <HullSlot as ssx3_ee_rt::guest_struct::GuestField>::from_le(&bytes)
}

/// Changes the slot of `hull`. An index past the slots keeps the raw words.
fn with_slot<R>(c: &mut Cpu, cache: u32, hull: u32, f: impl FnOnce(&mut HullSlot) -> R) -> R {
    if hull < MAX_HULLS {
        return with_hull_slot(c, cache, hull, f);
    }
    let at = hull_slot_address(cache, hull);
    c.lend_span(at, HULL_SLOT_SIZE, |c| {
        let mut slot = read_raw_slot(c, at);
        let r = f(&mut slot);
        let words = [
            slot.state,
            slot.pinned,
            slot.page,
            slot.priority.to_bits(),
            slot.last_use,
            slot.release_frame,
        ];
        for (i, w) in words.into_iter().enumerate() {
            c.bus.write32(at.wrapping_add(4 * i as u32), w);
        }
        r
    })
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The first free block of the pool at `pool`.
fn pool_free_head(c: &mut Cpu, pool: u32) -> u32 {
    let at = pool.wrapping_add(POOL_FREE_HEAD);
    c.peek_span(at, 4, |c| c.bus.read32(at))
}

// --- SectionAllocator_Alloc (0x003a7878). -----------------------------------------------------

/// Signed 32-bit remainder `n % d` as the EE `div` instruction leaves it (the divisor is never
/// zero here: `align = 4 << 0..15`).
fn div_rem(n: u32, d: u32) -> u32 {
    let (n, d) = (n as i32, d as i32);
    let r = if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    };
    r as u32
}

/// Fit check of the old `section_alloc_fits`: returns `(fits, pad, pad + size)`. `used` is the
/// block's used word, `align` the alignment from the flags and `size` the request.
fn alloc_fits(c: &mut Cpu, block: u32, used: u32, align: u32, size: u32) -> (bool, u32, u32) {
    let rem = div_rem(used, align);
    let pad = if rem != 0 { align.wrapping_sub(rem) } else { 0 };
    let block_size = read_block(c, block).size as i32;
    let end = used.wrapping_add(pad).wrapping_add(size) as i32;
    let fits = (end as i64) < (block_size as i64);
    (fits, pad, pad.wrapping_add(size))
}

/// Allocate a fresh block from the pool and make it the list head and current block (count + 1),
/// exactly in the old order (the pool allocation may unwind). The pool is called with the
/// original's return address `ret` and the request's size in `s1`: a plugin's hook on it makes a
/// block bigger for a request the pool's block size cannot hold.
fn alloc_new_block(c: &mut Cpu, this: u32, ret: u32) -> R<u32> {
    let pool = read_allocator(c, this, |a| a.pool);
    let free = pool_free_head(c, pool);
    let block = c.lend_span(pool, POOL_BYTES, |c| {
        c.lend_span(free, BLOCK_BYTES, |c| {
            let args = Args::whole(&[sx(pool), 0, 0, 0]).returning_to(ret);
            Ok(icall(c, WORLD_BLOCK_POOL_ALLOC_BLOCK, &args)?.word())
        })
    })?;
    let head = with_allocator(c, this, |a| {
        let head = a.head;
        a.current = block;
        a.head = block;
        a.block_count = a.block_count.wrapping_add(1);
        head
    });
    with_block(c, block, |b| {
        b.used = 0;
        b.padding = 0;
        b.next = head;
    });
    Ok(block)
}

/// The allocation tail: `v0 = data + used + pad` and the current block's padding total += pad.
fn alloc_finish(c: &mut Cpu, this: u32, data_plus_used: u32, pad: u32) -> u32 {
    let ret = data_plus_used.wrapping_add(pad);
    let cur = read_allocator(c, this, |a| a.current);
    with_block(c, cur, |b| b.padding = b.padding.wrapping_add(pad));
    ret
}

/// The NEW fallback's tail: the fresh block's used word becomes `size` (unaligned) and the
/// result is its data pointer.
fn alloc_new_tail(c: &mut Cpu, this: u32, size: u32) -> R<u32> {
    let block = alloc_new_block(c, this, SECTION_ALLOC_NEXT_BLOCK)?;
    with_block(c, block, |b| b.used = b.used.wrapping_add(size));
    let cur = read_allocator(c, this, |a| a.current);
    Ok(read_block(c, cur).data)
}

/// The caller's callee-saved registers and `ra`, kept in Rust across the body: the body sets
/// `s0..s2` (the pool hook reads the request size in `s1`) and its calls change `ra`.
struct CallerRegs {
    s: [[u64; 2]; 3],
    ra: u64,
}

fn save_caller_regs(c: &Cpu) -> CallerRegs {
    CallerRegs {
        s: [c.g[S0], c.g[S1], c.g[S2]],
        ra: c.g[RA][0],
    }
}

/// The old epilogue: the callee-saved registers and `ra` back, and return to the caller.
fn restore_caller_regs(c: &mut Cpu, saved: CallerRegs) {
    for (r, v) in [S0, S1, S2].into_iter().zip(saved.s) {
        c.g[r] = v;
    }
    c.g[RA][0] = saved.ra;
    c.pc = saved.ra as u32;
}

/// TAKE stage (`0x003a792c`): commit the found block's used word and return its data pointer.
fn alloc_take(c: &mut Cpu, this: u32, block: u32, used: u32, pad: u32, plus_size: u32) -> u32 {
    let data = read_block(c, block).data;
    let new_used = used.wrapping_add(plus_size);
    with_block(c, block, |b| b.used = new_used);
    let data_plus_used = data.wrapping_add(used);
    alloc_finish(c, this, data_plus_used, pad)
}

/// SCAN loop from `0x003a7978`: walk the block list from the current block (skipping the block
/// the entry fit already tried and failed on), taking the first fit or appending a new block.
fn alloc_scan_loop(c: &mut Cpu, this: u32, size: u32, align: u32, first: u32) -> R<u32> {
    loop {
        let block = read_allocator(c, this, |a| a.current);
        if block != first {
            let used = read_block(c, block).used;
            let (fits, pad, plus_size) = alloc_fits(c, block, used, align, size);
            if fits {
                if event_due(c) {
                    deliver_event_here(c, SECTION_ALLOC_TAKE);
                }
                return Ok(alloc_take(c, this, block, used, pad, plus_size));
            }
        }
        let next = read_block(c, block).next;
        with_allocator(c, this, |a| a.current = next);
        if next == 0 {
            return alloc_new_tail(c, this, size);
        }
        if event_due(c) {
            deliver_event_here(c, SECTION_ALLOC_SCAN);
        }
    }
}

/// `void* SectionAllocator_Alloc(SectionAllocator* this, int size, u32 flags)` (0x003a7878):
/// `size` bytes aligned to `4 << (flags >> 24 & 15)`, from the current block, else the first
/// other block with room, else a new block (unaligned at its start). A plain loop: the events
/// due at its two old back edges (`0x003a792c` take, `0x003a7978` scan) are delivered in place.
/// `s0..s2` hold `this`, `size` and `flags` as in the old body (the pool hook reads `s1`).
pub fn section_allocator_alloc(
    c: &mut Cpu,
    this_full: u64,
    size_full: u64,
    flags_full: u64,
) -> R<u64> {
    let saved = save_caller_regs(c);
    c.g[S0][0] = this_full;
    c.g[S1][0] = size_full;
    c.g[S2][0] = flags_full;
    let ptr = alloc(c, this_full as u32, size_full as u32, flags_full as u32)?;
    restore_caller_regs(c, saved);
    Ok(sx(ptr))
}

fn alloc(c: &mut Cpu, this: u32, size: u32, flags: u32) -> R<u32> {
    if read_allocator(c, this, |a| a.block_count) == 0 {
        let _ = alloc_new_block(c, this, SECTION_ALLOC_FIRST_BLOCK)?;
    }
    let first = read_allocator(c, this, |a| a.current);
    let align = 4u32.wrapping_shl((flags >> 24) & 0xf);
    let used = read_block(c, first).used;
    let (fits, pad, plus_size) = alloc_fits(c, first, used, align, size);
    if fits {
        let data = read_block(c, first).data;
        let new_used = used.wrapping_add(plus_size);
        with_block(c, first, |b| b.used = new_used);
        return Ok(alloc_finish(c, this, data.wrapping_add(used), pad));
    }
    let count_now = read_allocator(c, this, |a| a.block_count) as i64 as u64;
    if count_now < 2 {
        return alloc_new_tail(c, this, size);
    }
    let head = with_allocator(c, this, |a| {
        a.current = a.head;
        a.head
    });
    if head == 0 {
        return alloc_new_tail(c, this, size);
    }
    alloc_scan_loop(c, this, size, align, first)
}

fn a_section_allocator_alloc(c: &mut Cpu) {
    if c.pc != SECTION_ALLOC_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, SECTION_ALLOC_ENTRY, SECTION_ALLOC_END);
        return;
    }
    let this = arg64(c, 0);
    let size = arg64(c, 1);
    let flags = arg64(c, 2);
    if let Ok(v) = section_allocator_alloc(c, this, size, flags) {
        c.g[V0][0] = v;
    }
}

// --- cWorldCache_Free (0x003a7e98). -----------------------------------------------------------

/// `void cWorldCache_Free(cWorldCache* self)` (0x003a7e98): frees the world cache: releases
/// all hulls, deletes the chunk resolver (`+0x3e8`, virtual destructor slot 1 with flag 3) and
/// the shared table (`+4`), deactivates every loaded section and frees the section table
/// (`+8`), the data header (`+0`) and the world memory manager (`+0xc`).
pub fn world_cache_free(c: &mut Cpu, self_low: u32) -> R<()> {
    let this = self_low;
    call_c_world_cache_release_all_hulls(c, this)?;
    let chunk = c.read_object::<SectionCache, _>(this, |s| s.resolver);
    if chunk != 0 {
        let _ = c.lend_span(chunk, ChunkResolve::SIZE, |c| gvcall(c, chunk, 8, 1, &[3]))?;
    }
    let shared = c.read_object::<SectionCache, _>(this, |s| s.shared_table);
    if shared != 0 {
        c.lend_span(shared, SectionTable::SIZE, |c| {
            crate::worldcache::call_section_table_dtor(c, shared, 3)
        })?;
    }
    let (table, hdr) = c.read_object::<SectionCache, _>(this, |s| (s.section_tables, s.file));
    if table != 0 {
        let count = rd(c, hdr.wrapping_add(HDR_SECTS));
        if count != 0 {
            let mut i: u32 = 0;
            loop {
                let unloaded = crate::worldview::call_c_world_cache_streamer_is_section_unloaded(
                    c,
                    streamer(this),
                    i,
                )?;
                if unloaded == 0 {
                    call_world_cache_free_section_table_2(c, this, i)?;
                }
                i = i.wrapping_add(1);
                let hdr = c.read_object::<SectionCache, _>(this, |s| s.file);
                let count = rd(c, hdr.wrapping_add(HDR_SECTS));
                let more = sx(i) < count;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, WORLD_CACHE_FREE_LOOP_HEAD);
                }
            }
        }
        let table2 = c.read_object::<SectionCache, _>(this, |s| s.section_tables);
        if table2 != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, table2)?;
        }
    }
    let hdr = c.read_object::<SectionCache, _>(this, |s| s.file);
    if hdr != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, hdr)?;
    }
    let memman = c.read_object::<SectionCache, _>(this, |s| s.memory_manager);
    if memman != 0 {
        c.lend_span(memman, WorldMemman::SIZE, |c| {
            crate::worldcache::call_world_memman_dtor(c, memman, 3)
        })?;
    }
    Ok(())
}

fn a_world_cache_free(c: &mut Cpu) {
    adapt(c, e_world_cache_free)
}

fn e_world_cache_free(c: &mut Cpu, a: &Args) -> Done {
    world_cache_free(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- cWorldCache_Load (0x003a7fc0). -----------------------------------------------------------

/// `bool cWorldCache_Load(cWorldCache* self, const char* name, void* chunkArg)` (0x3a7fc0, C++
/// `cWorldCache::init`): create the world memory manager (`+0xc`), load the data header file
/// `str_a + name + str_b` (`+0`) and point its `+0x14` at `+0x50`, create the section table
/// (`+4`) and the section pointer array (`+8`, zeroed for the header's section count), create the
/// chunk resolver (`+0x3e8`) and initialise it through its virtual slot 2 with `chunkArg`, start
/// the stream manager (`+0x300`) and attach the streamer view (`+0x10`); initialise the hull
/// slots when that succeeds. Answers the attach result (0 when the stream manager failed).
///
/// A file with more sections or hulls than the cache has room for halts the machine: the original
/// doesn't check and writes past its arrays.
pub fn world_cache_load(c: &mut Cpu, this_full: u64, name_full: u64, chunk_full: u64) -> R<u64> {
    let this = this_full as u32;
    let block = call_full(
        c,
        MEM_ALLOC_NAMED,
        [0x13c, sx(TAG_MEMMAN), 0, 0, 0, 0, 0, 0],
    )?;
    let memman = call_full(c, WORLD_MEMMAN_CTOR, [block, 0, 0, 0, 0, 0, 0, 0])?;
    c.object::<WorldMemman>(memman as u32);
    cache_mut(c, this).memory_manager = memman as u32;

    // The header file name: `str_a + name + str_b` (three text values, destroyed newest first).
    let base = bx::bx_string_ctor_cstr_value(c, name_full)?;
    let full = bx::bx_string_op_plus_cstr_str_value(c, sx(STR_FILE_PREFIX), base)?;
    let path = bx::bx_string_op_plus_str_cstr_value(c, full, sx(STR_FILE_SUFFIX))?;
    let file = call_full(c, FILE_LOAD, [sx(path), FILE_LOAD_FLAGS, 0, 0, 0, 0, 0, 0])?;
    cache_mut(c, this).file = file as u32;
    bx::bx_string_dtor_value(c, path)?;
    bx::bx_string_dtor_value(c, full)?;
    bx::bx_string_dtor_value(c, base)?;

    let header = c.read_object::<SectionCache, _>(this, |s| s.file);
    let sections = rd32(c, header.wrapping_add(HDR_SECTS));
    let hulls = rd32(c, header.wrapping_add(HDR_HULLS));
    if sections > MAX_SECTIONS || hulls > MAX_HULLS {
        let msg = format!(
            "{sections} sections and {hulls} hulls do not fit {MAX_SECTIONS} and {MAX_HULLS}"
        );
        c.fatal(WORLD_CACHE_LOAD, &msg);
        return Err(Unwound);
    }
    c.sw(
        header.wrapping_add(FILE_SECTIONS),
        sx(header.wrapping_add(HDR_SECTION_TABLE_END)),
    );
    let table_block = call_full(
        c,
        MEM_ALLOC_NAMED,
        [0xe8, sx(TAG_SECTION_TABLE), 0, 0, 0, 0, 0, 0],
    )?;
    let header = c.read_object::<SectionCache, _>(this, |s| s.file);
    let shared = call_full(
        c,
        SECTION_TABLE_CTOR,
        [
            table_block,
            sx(header.wrapping_add(HDR_SECTION_PAIRS)),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.object::<SectionTable>(shared as u32);
    let cache = cache_mut(c, this);
    cache.shared_table = shared as u32;
    let header = cache.file;
    let count = rd32(c, header.wrapping_add(HDR_SECTS));
    let ptrs = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [sx(count << 2), sx(TAG_SECTION_PTRS), 0, 0, 0, 0, 0, 0],
    )?;
    let _ = adopt_words(c, ptrs as u32);
    set_section_tables(c, this, ptrs as u32);
    let cache = cache_mut(c, this);

    // Clear the section pointer array. The count is read again every round, and the next round's
    // table before the event that can come first.
    let (mut table, mut header) = (cache.section_tables, cache.file);
    let mut a0: u64 = 0;
    if rd(c, header.wrapping_add(HDR_SECTS)) != 0 {
        loop {
            let at = sx(a0 as u32).wrapping_shl(2) as u32;
            a0 = sx((a0 as u32).wrapping_add(1));
            set_table_word(c, at.wrapping_add(table), 0);
            if a0 >= rd(c, header.wrapping_add(HDR_SECTS)) {
                break;
            }
            table = c.read_object::<SectionCache, _>(this, |s| s.section_tables);
            if event_due(c) {
                deliver_event_here(c, LOAD_CLEAR_HEAD);
                header = c.read_object::<SectionCache, _>(this, |s| s.file);
            }
        }
    }

    let resolver = call_full(c, CHUNK_RESOLVE_CREATE, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    c.object::<ChunkResolve>(resolver as u32);
    cache_mut(c, this).resolver = resolver as u32;
    let vtable = rd32(c, (resolver as u32).wrapping_add(CHUNK_VTABLE));
    let delta = c.lh(vtable.wrapping_add(CHUNK_SLOT_DELTA));
    let target = rd32(c, vtable.wrapping_add(CHUNK_SLOT_FN));
    c.lend_span(resolver as u32, ChunkResolve::SIZE, |c| {
        call_full(
            c,
            target,
            [
                sx((resolver as u32).wrapping_add(delta as u32)),
                chunk_full,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )
    })?;
    let started = call_full(
        c,
        STREAM_MAN_INIT,
        [sx(stream_reader(this)), name_full, this_full, 0, 0, 0, 0, 0],
    )?;
    if started == 0 {
        return Ok(0);
    }
    let header = sx(c.read_object::<SectionCache, _>(this, |s| s.file));
    let attached = call_full(
        c,
        STREAMER_ATTACH_SDB,
        [sx(streamer(this)), header, this_full, 0, 0, 0, 0, 0],
    )?;
    if attached == 0 {
        return Ok(0);
    }
    call_full(c, INIT_HULL_SLOTS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(attached)
}

fn a_world_cache_load(c: &mut Cpu) {
    adapt(c, e_world_cache_load)
}

fn e_world_cache_load(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_cache_load(c, a.d(0), a.d(1), a.d(2))?))
}

// --- cWorldCache_ReleaseAllHulls (0x003a8330). -------------------------------------------------

/// `void cWorldCache_ReleaseAllHulls(cWorldCache* self)` (0x003a8330): for every hull slot
/// (count at `+0x3ec`, 0x18 bytes from `+0x3f0`) release what its state holds (state 2 cancels
/// the stream first; states 2..4 free the page) and clear the slot's six words.
pub fn c_world_cache_release_all_hulls(c: &mut Cpu, self_low: u32) -> R<()> {
    let this = self_low;
    let initial = c.read_object::<SectionCache, _>(this, |s| s.hull_count);
    if initial != 0 {
        let mut i: u32 = 0;
        loop {
            let state = sx(read_slot(c, this, i).state);
            if state < 5 {
                match state as u32 {
                    2 => {
                        crate::streamman::call_stream_man_cancel(c, stream_reader(this))?;
                        with_slot(c, this, i, |s| s.state = 4);
                        crate::worldcache::call_cworldcache_free_hull_page(c, this, i)?;
                    }
                    3 | 4 => {
                        with_slot(c, this, i, |s| s.state = 4);
                        crate::worldcache::call_cworldcache_free_hull_page(c, this, i)?;
                    }
                    _ => {}
                }
            }
            with_slot(c, this, i, |s| {
                s.state = 0;
                s.pinned = 0;
                s.page = 0;
                s.priority = 0.0;
                s.last_use = 0;
                s.release_frame = 0;
            });
            i = i.wrapping_add(1);
            let count = sx(c.read_object::<SectionCache, _>(this, |s| s.hull_count));
            let more = sx(i) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, RELEASE_HULLS_LOOP_HEAD);
            }
        }
    }
    c.g[V0][0] = 0;
    Ok(())
}

fn a_c_world_cache_release_all_hulls(c: &mut Cpu) {
    adapt(c, e_c_world_cache_release_all_hulls)
}

fn e_c_world_cache_release_all_hulls(c: &mut Cpu, a: &Args) -> Done {
    c_world_cache_release_all_hulls(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- cWorldCache_FlushHullPages (0x003a88a8). --------------------------------------------------

/// `void cWorldCache_FlushHullPages(cWorldCache* self)` (0x003a88a8): walk the
/// `+0x3ec` hull slots (0x18 bytes from `+0x3f0`) and free (`FreeHullPage`) or retire (state 4)
/// the ones whose state and age say so; `now` is `*(*(gp + 0x2a74) + 0x1c)`.
pub fn c_world_cache_flush_hull_pages(c: &mut Cpu, self_low: u32, gp: u32) -> R<()> {
    let this = self_low;
    let app = rd(c, gp.wrapping_add(APP_INSTANCE_GP));
    let now = rd(c, (app as u32).wrapping_add(APP_FRAME_COUNT));
    let initial = c.read_object::<SectionCache, _>(this, |s| s.hull_count);
    if initial != 0 {
        let mut i: u32 = 0;
        loop {
            let slot = read_slot(c, this, i);
            let state = sx(slot.state);
            if state != 0 {
                let expired = if slot.pinned == 0 {
                    (sx(slot.last_use) as i64) < (now as i64)
                } else {
                    false
                };
                match state {
                    1 => {
                        if expired {
                            with_slot(c, this, i, |s| s.state = 0);
                        }
                    }
                    2 => {}
                    3 => {
                        if expired {
                            with_slot(c, this, i, |s| s.state = 4);
                            crate::worldcache::call_cworldcache_free_hull_page(c, this, i)?;
                            with_slot(c, this, i, |s| s.state = 0);
                        }
                    }
                    4 => {
                        crate::worldcache::call_cworldcache_free_hull_page(c, this, i)?;
                        with_slot(c, this, i, |s| s.state = 0);
                    }
                    _ => {}
                }
            }
            i = i.wrapping_add(1);
            let count = sx(c.read_object::<SectionCache, _>(this, |s| s.hull_count));
            let more = sx(i) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, FLUSH_HULLS_LOOP_HEAD);
            }
        }
        c.g[V0][0] = 0;
    } else {
        c.g[V0][0] = app;
    }
    Ok(())
}

fn a_c_world_cache_flush_hull_pages_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let gp = c.g[GP][0] as u32;
    let r = c_world_cache_flush_hull_pages(c, arg(c, 0), gp);
    done_void(c, ra, r);
}

// --- cWorldCache_StreamerAttachSdb (0x003a9000). ----------------------------------------------

/// `bool cWorldCache_StreamerAttachSdb(self, tStreamDataHeader* hdr, int id)` (0x003a9000):
/// points the streamer at a world cache header. Stores id/hdr, lays out the section table
/// (`hdr + 0x50`, 0x58 bytes each), the node table (16-aligned after it, 0x60 bytes each) and the
/// leaf table (0x44 bytes each); rebases every section's node index and every node's
/// left/right/leaf index (negative -> 0) into pointers, clears the per-section pairs and copies
/// the first section's root node bounds to `self + 0x220`/`+0x230`. Returns 1.
pub fn cworld_cache_streamer_attach_sdb(c: &mut Cpu, this: u32, hdr: u32, id: u32) -> u32 {
    let nsect = rd32(c, hdr.wrapping_add(HDR_SECTS));
    let sects = hdr.wrapping_add(HDR_SECTION_TABLE_END);
    let nodes_raw = sects
        .wrapping_add(nsect.wrapping_mul(FILE_SECTION_SIZE))
        .wrapping_add(0xf);
    let nodes = nodes_raw & !0xfu32;
    let nnodes = rd32(c, hdr.wrapping_add(HDR_NODES));
    let leaves = nodes.wrapping_add(nnodes.wrapping_mul(NODE_STRIDE));
    let s = streamer_mut(c, this);
    s.cache = id;
    s.sections = sects;
    s.nodes = nodes;
    s.hulls = leaves;
    set_streamer_file(c, this, hdr);

    if rd(c, hdr.wrapping_add(HDR_SECTS)) != 0 {
        let mut i: u32 = 0;
        loop {
            let (sects_base, nodes_base) =
                c.read_object::<Streamer, _>(this, |s| (s.sections, s.nodes));
            let sec = sects_base.wrapping_add(i.wrapping_mul(FILE_SECTION_SIZE));
            let idx = rd32(c, sec.wrapping_add(SECT_NODE));
            let node_ptr = nodes_base.wrapping_add(idx.wrapping_mul(NODE_STRIDE));
            c.sw(sec.wrapping_add(SECT_NODE), sx(node_ptr));
            set_streamer_section_state(c, this, i, 0);
            set_streamer_section_priority(c, this, i, 0);
            i = i.wrapping_add(1);
            let h = c.read_object::<Streamer, _>(this, |s| s.file);
            let count = rd(c, h.wrapping_add(HDR_SECTS));
            let more = sx(i) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, ATTACH_SECTS_LOOP_HEAD);
            }
        }
    }

    let hdr_now = c.read_object::<Streamer, _>(this, |s| s.file);
    let node_count = rd(c, hdr_now.wrapping_add(HDR_NODES));
    if node_count != 0 {
        let mut i: u32 = 0;
        loop {
            let off = i.wrapping_mul(NODE_STRIDE);
            let (nodes_base, leaves_base) =
                c.read_object::<Streamer, _>(this, |s| (s.nodes, s.hulls));
            // left
            let node = nodes_base.wrapping_add(off);
            let left = rd(c, node.wrapping_add(NODE_LEFT));
            if (left as i64) < 0 {
                c.sw(node.wrapping_add(NODE_LEFT), 0);
            } else {
                let ptr = nodes_base.wrapping_add((left as u32).wrapping_mul(NODE_STRIDE));
                c.sw(node.wrapping_add(NODE_LEFT), sx(ptr));
            }
            // right
            let right = rd(c, node.wrapping_add(NODE_RIGHT));
            if (right as i64) < 0 {
                c.sw(node.wrapping_add(NODE_RIGHT), 0);
            } else {
                let ptr = nodes_base.wrapping_add((right as u32).wrapping_mul(NODE_STRIDE));
                c.sw(node.wrapping_add(NODE_RIGHT), sx(ptr));
            }
            // leaf
            let leaf = rd(c, node.wrapping_add(NODE_LEAF));
            if (leaf as i64) < 0 {
                c.sw(node.wrapping_add(NODE_LEAF), 0);
            } else {
                let ptr = leaves_base.wrapping_add((leaf as u32).wrapping_mul(LEAF_STRIDE));
                c.sw(node.wrapping_add(NODE_LEAF), sx(ptr));
            }
            i = i.wrapping_add(1);
            let h = c.read_object::<Streamer, _>(this, |s| s.file);
            let count = rd(c, h.wrapping_add(HDR_NODES));
            let more = sx(i) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, ATTACH_NODES_LOOP_HEAD);
            }
        }
    }

    let sects_base = c.read_object::<Streamer, _>(this, |s| s.sections);
    let root = Addr(rd32(c, sects_base.wrapping_add(SECT_NODE)));
    let min = root.read_vec4(c).to_f32s();
    let max = root.off(0x10).read_vec4(c).to_f32s();
    let s = streamer_mut(c, this);
    s.bounds_min = min;
    s.bounds_max = max;
    1
}

fn a_cworld_cache_streamer_attach_sdb(c: &mut Cpu) {
    adapt(c, e_cworld_cache_streamer_attach_sdb)
}

fn e_cworld_cache_streamer_attach_sdb(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cworld_cache_streamer_attach_sdb(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

// --- cWorldCache_ctor (0x003a7dd0). -----------------------------------------------------------

/// `cWorldCache* cWorldCache_ctor(this)` (0x003a7dd0): construct the streamer view at `+0x10`
/// (`cWorldCache_StreamerCtor`) and the stream manager at `+0x300` (`cStreamMan_ctor`), clear
/// `+0`, `+4`, `+8`, `+0xc`, `+0x3e8` and `+0x3ec`, and store
/// `cvt.w.s(cvt.s.w(*(int*)(app + 0x10)) * *(float*)(gp - 0x23c4))` at `+0x1bf0`; returns the
/// whole incoming `this`.
pub fn world_cache_ctor(c: &mut Cpu, self_full: u64, gp: u32) -> R<u64> {
    let this = self_full as u32;
    call_cworld_cache_streamer_ctor(c, streamer(this))?;
    crate::streamman::call_c_stream_man_ctor(c, stream_reader(this))?;
    let app = rd(c, gp.wrapping_add(APP_INSTANCE_GP));
    let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_CTOR_SCALE)));
    let count = c.bus.read32((app as u32).wrapping_add(APP_TICK_RATE));
    let cache = cache_mut(c, this);
    cache.file = 0;
    cache.hull_count = 0;
    cache.resolver = 0;
    cache.memory_manager = 0;
    cache.shared_table = 0;
    cache.hull_lifetime = (FpuF32::from_i32(count as i32) * scale).to_i32() as u32;
    set_section_tables(c, this, 0);
    Ok(self_full)
}

fn a_oc436_cworld_cache_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_full = arg64(c, 0);
    let gp = c.g[GP][0] as u32;
    let r = world_cache_ctor(c, self_full, gp);
    done_u64(c, ra, r);
}

// --- cWorldCache_StreamerCtor (0x003a8f80). ---------------------------------------------------

/// `cWorldCache* cWorldCache_StreamerCtor(self)` (0x003a8f80): resets the streamer
/// (`cWorldCache_StreamerReset(self)`, forwarding the whole incoming `self`) and returns the
/// whole incoming `self`.
pub fn cworld_cache_streamer_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    let _ = call_full(
        c,
        WORLD_CACHE_STREAMER_RESET,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(self_full)
}

fn a_cworld_cache_streamer_ctor(c: &mut Cpu) {
    adapt(c, e_cworld_cache_streamer_ctor)
}

fn e_cworld_cache_streamer_ctor(c: &mut Cpu, a: &Args) -> Done {
    let self_full = a.d(0);
    Ok(Out::raw(cworld_cache_streamer_ctor(c, self_full)?))
}

// --- SectionAllocator_FreeAll (0x003a7818). ---------------------------------------------------

/// `void SectionAllocator_FreeAll(SectionAllocator* self)` (0x003a7818): walk the block list
/// from `+0xc`, returning each block to the pool (`WorldBlockPool_FreeBlock`) and decrementing
/// the block count until the link is null.
pub fn section_allocator_free_all(c: &mut Cpu, self_low: u32) -> R<()> {
    let this = self_low;
    if read_allocator(c, this, |a| a.head) == 0 {
        return Ok(());
    }
    loop {
        let (block, pool) = read_allocator(c, this, |a| (a.head, a.pool));
        let next = read_block(c, block).next;
        c.lend_span(pool, POOL_BYTES, |c| {
            c.lend_span(block, BLOCK_BYTES, |c| {
                crate::worldcache::call_world_block_pool_free_block(c, pool, block)
            })
        })?;
        with_allocator(c, this, |a| {
            a.head = next;
            a.block_count = a.block_count.wrapping_sub(1);
        });
        if next == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, FREE_ALL_LOOP_HEAD);
        }
    }
    Ok(())
}

fn a_section_allocator_free_all(c: &mut Cpu) {
    adapt(c, e_section_allocator_free_all)
}

fn e_section_allocator_free_all(c: &mut Cpu, a: &Args) -> Done {
    section_allocator_free_all(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- cWorldCache_FreeSectionTable (0x003a8230). -----------------------------------------------

/// `void cWorldCache_FreeSectionTable(cWorldCache* self, int index)` (0x003a8230): frees the
/// section allocator of the cache (`+0xc`, forwarding the whole incoming `index`), then the
/// section table at slot `index` of the cache's table (`+8`, 4 bytes per slot, `index << 2`),
/// if there is one, and clears the word that slot points at. Leaves the slot address in `v0`.
pub fn world_cache_free_section_table(c: &mut Cpu, self_low: u32, index_full: u64) -> R<u32> {
    let this = self_low;
    let memman = c.read_object::<SectionCache, _>(this, |s| s.memory_manager);
    c.lend_span(memman, WorldMemman::SIZE, |c| {
        call_full(
            c,
            WORLD_MEMMAN_FREE_SECTION_ALLOCATOR,
            [sx(memman), index_full, 0, 0, 0, 0, 0, 0],
        )
    })?;
    let off = (index_full as u32).wrapping_shl(2);
    let table = c.read_object::<SectionCache, _>(this, |s| s.section_tables);
    let slot = table.wrapping_add(off);
    let entry = table_word(c, slot);
    if entry != 0 {
        c.lend_span(entry, SectionTable::SIZE, |c| {
            call_full(c, SECTION_TABLE_DTOR, [sx(entry), 3, 0, 0, 0, 0, 0, 0])
        })?;
    }
    let table2 = c.read_object::<SectionCache, _>(this, |s| s.section_tables);
    let slot2 = table2.wrapping_add(off);
    set_table_word(c, slot2, 0);
    Ok(slot2)
}

fn a_world_cache_free_section_table_2(c: &mut Cpu) {
    adapt(c, e_world_cache_free_section_table_2)
}

fn e_world_cache_free_section_table_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_cache_free_section_table(
        c,
        a.w(0),
        a.d(1),
    )?))
}

// --- cWorldCache_EvictLowestPriorityHull (0x003a89c8). ----------------------------------------

/// `void cWorldCache_EvictLowestPriorityHull(cWorldCache* self, int)` (0x003a89c8): scan the
/// `+0x3ec` hull slots. A candidate has state 3 or 4 and pinned word 0; the lowest priority
/// (`+0xc`, strictly below 1.0) wins. The winner is marked state 4, freed through
/// `cWorldCache_FreeHullPage(self, best)`, and its state cleared.
pub fn cworld_cache_evict_lowest_priority_hull(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let count = sx(c.read_object::<SectionCache, _>(this, |s| s.hull_count));
    let mut best: i64 = -1;
    let mut best_pri = FpuF32::ONE;
    if count != 0 {
        let mut i: u32 = 0;
        loop {
            let slot = read_slot(c, this, i);
            let state = sx(slot.state);
            if state != 0 {
                let signed = state as i64;
                if signed > 0 && (3..5).contains(&signed) && slot.pinned == 0 {
                    let pri = FpuF32(slot.priority.to_bits());
                    if pri.lt(best_pri) {
                        best_pri = pri;
                        best = i as i64;
                    }
                }
            }
            i = i.wrapping_add(1);
            let more = sx(i) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, EVICT_LOOP_HEAD);
            }
        }
    }
    c.g[V0][0] = 0x18;
    if best >= 0 {
        let b = best as u32;
        with_slot(c, this, b, |s| s.state = 4);
        let _ = call_full(
            c,
            WORLD_CACHE_FREE_HULL_PAGE,
            [self_full, sx(b), 0, 0, 0, 0, 0, 0],
        )?;
        with_slot(c, this, b, |s| s.state = 0);
    }
    Ok(())
}

fn a_cworld_cache_evict_lowest_priority_hull(c: &mut Cpu) {
    adapt(c, e_cworld_cache_evict_lowest_priority_hull)
}

fn e_cworld_cache_evict_lowest_priority_hull(c: &mut Cpu, a: &Args) -> Done {
    cworld_cache_evict_lowest_priority_hull(c, a.d(0))?;
    Ok(Out::VOID)
}

// --- cWorldCache_StreamerDtorStub (0x003a9180). -----------------------------------------------

/// `void cWorldCache_StreamerDtorStub(void*)` (0x003a9180): an empty stub (returns to `ra` and
/// leaves every register as it was).
pub fn cworld_cache_streamer_dtor_stub(_c: &mut Cpu) -> R<()> {
    Ok(())
}

fn a_cworld_cache_streamer_dtor_stub(c: &mut Cpu) {
    adapt(c, e_cworld_cache_streamer_dtor_stub)
}

fn e_cworld_cache_streamer_dtor_stub(c: &mut Cpu, _: &Args) -> Done {
    cworld_cache_streamer_dtor_stub(c)?;
    Ok(Out::VOID)
}

// --- Adapters table. --------------------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
/// cWorldCache_Free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_cache_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7e98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_cache_free)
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
        let ra = c.g[RA][0];
        let r = world_cache_free(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_FreeSectionTable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_cache_free_section_table_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a8230;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_cache_free_section_table_2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_cache_free_section_table(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_word(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_ReleaseAllHulls called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_cache_release_all_hulls(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a8330;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_cache_release_all_hulls)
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
        let ra = c.g[RA][0];
        let r = c_world_cache_release_all_hulls(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_FlushHullPages called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_cache_flush_hull_pages_2(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a88a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_cache_flush_hull_pages_2)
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
        let ra = c.g[RA][0];
        let gp = c.g[GP][0] as u32;
        let r = c_world_cache_flush_hull_pages(c, x0, gp);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_StreamerCtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cworld_cache_streamer_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a8f80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cworld_cache_streamer_ctor)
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
        let self_full = ssx3_ee_rt::cpu::sx(x0);
        let r = cworld_cache_streamer_ctor(c, self_full);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionAllocator_FreeAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_allocator_free_all(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7818;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_allocator_free_all)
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
        let ra = c.g[RA][0];
        let r = section_allocator_free_all(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_StreamerDtorStub called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cworld_cache_streamer_dtor_stub(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a9180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cworld_cache_streamer_dtor_stub)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = cworld_cache_streamer_dtor_stub(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_7878,
        a_section_allocator_alloc,
        "SectionAllocator_Alloc",
    ),
    (0x003a_7e98, a_world_cache_free, "cWorldCache_Free"),
    (0x003a_7fc0, a_world_cache_load, "cWorldCache_Load"),
    (
        0x003a_8330,
        a_c_world_cache_release_all_hulls,
        "cWorldCache_ReleaseAllHulls",
    ),
    (
        0x003a_88a8,
        a_c_world_cache_flush_hull_pages_2,
        "cWorldCache_FlushHullPages",
    ),
    (
        0x003a_9000,
        a_cworld_cache_streamer_attach_sdb,
        "cWorldCache_StreamerAttachSdb",
    ),
    (0x003a_7dd0, a_oc436_cworld_cache_ctor, "cWorldCache_ctor"),
    (
        0x003a_8f80,
        a_cworld_cache_streamer_ctor,
        "cWorldCache_StreamerCtor",
    ),
    (
        0x003a_7818,
        a_section_allocator_free_all,
        "SectionAllocator_FreeAll",
    ),
    (
        0x003a_8230,
        a_world_cache_free_section_table_2,
        "cWorldCache_FreeSectionTable",
    ),
    (
        0x003a_89c8,
        a_cworld_cache_evict_lowest_priority_hull,
        "cWorldCache_EvictLowestPriorityHull",
    ),
    (
        0x003a_9180,
        a_cworld_cache_streamer_dtor_stub,
        "cWorldCache_StreamerDtorStub",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::maybe_stale;
    use ssx3_game_base::section_cache::HULL_SLOTS;

    // The hull records of cWorldCache.
    const CACHE_PRIORITY: u32 = 0xc;
    const HULL_PINNED: u32 = 0x4;
    const HULL_AGE: u32 = 0x10;

    // `cWorldCache` fields.
    const CACHE_HEADER: u32 = 0x0;
    const CACHE_SHARED: u32 = 0x4;
    const CACHE_SECTIONS: u32 = 0x8;
    const CACHE_MEMMAN: u32 = 0xc;
    const CACHE_RESOLVER: u32 = 0x3e8;
    const CACHE_HULL_COUNT: u32 = 0x3ec;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n30/gates.tsv` row `worldcache_3`).
    const GATE: u32 = DATA + 0x4300;
    const MAGIC: u32 = 0x5e30_0005;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_CALLS: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 4;
    const CFG_BLOCKS: u32 = CFG + 0x10;
    const CFG_ANS: u32 = CFG + 0x20;

    const ENTRY_ALLOC: u32 = 0x003a_7878;
    const ENTRY_FREE: u32 = 0x003a_7e98;
    const ENTRY_RELEASE: u32 = 0x003a_8330;
    const ENTRY_FLUSH: u32 = 0x003a_88a8;
    const ENTRY_ATTACH: u32 = 0x003a_9000;
    const ENTRY_CTOR: u32 = 0x003a_7dd0;
    const ENTRY_STREAMER_CTOR: u32 = 0x003a_8f80;
    const ENTRY_FREE_ALL: u32 = 0x003a_7818;
    const ENTRY_FREE_TABLE: u32 = 0x003a_8230;
    const ENTRY_EVICT: u32 = 0x003a_89c8;
    const ENTRY_DTOR_STUB: u32 = 0x003a_9180;

    const SELF: u32 = F + 0x2000;
    const BLOCK0: u32 = F + 0x3000;
    const BLOCK1: u32 = F + 0x3100;
    const BLOCK2: u32 = F + 0x3200;
    const BLOCK3: u32 = F + 0x3300;
    const DATA0: u32 = F + 0x3400;
    const DATA1: u32 = F + 0x3500;
    const DATA2: u32 = F + 0x3600;
    const DATA3: u32 = F + 0x3700;
    const HDR: u32 = F + 0x4000;
    const TABLE: u32 = F + 0x6000;
    const SHARED: u32 = F + 0x6100;
    const HEADER: u32 = F + 0x6200;
    const MEMMAN: u32 = F + 0x6300;
    const CHUNK: u32 = F + 0x6400;
    const VT: u32 = F + 0x6500;
    const ALLOC_PTR: u32 = F + 0x6600;
    const ENTRY_OBJ0: u32 = F + 0x6700;
    const APP: u32 = F + 0x7000;
    const POOL: u32 = F + 0x7100;
    const NODE_RAW: u32 = F + 0x8000;

    const HULL_TABLE: u32 = 0x0049_4e70;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }
    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }
    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! fake_callee {
        ($name:ident, $shard:ident, $gen:ident, |$c:ident, $n:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                let $n = $c.bus.read32(CFG_CALLS);
                $c.bus.write32(CFG_CALLS, $n.wrapping_add(1));
                if $n == $c.bus.read32(CFG_UNWIND) {
                    $c.pc = 0xdead_0000 | ($n << 4);
                    return;
                }
                $body
            }
        };
    }

    fn void_answer(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fake_callee!(fake_alloc_block, s13, f_003a7768__generated, |c, n| {
        let ptr = c.bus.read32(CFG_BLOCKS + 4 * (n & 3));
        c.g[V0][0] = sx(ptr);
        c.pc = c.g[RA][0] as u32;
    });
    fake_callee!(fake_free_block, s13, f_003a7790__generated, |c, _n| {
        void_answer(c);
    });
    fake_callee!(fake_streamman_ctor, s13, f_003a6d50__generated, |c, _n| {
        void_answer(c);
    });
    fake_callee!(
        fake_streamman_cancel,
        s13,
        f_003a7010__generated,
        |c, _n| {
            void_answer(c);
        }
    );
    fake_callee!(
        fake_world_memman_dtor,
        s13,
        f_003a7aa8__generated,
        |c, _n| {
            void_answer(c);
        }
    );
    fake_callee!(
        fake_memman_free_section_allocator,
        s13,
        f_003a7b98__generated,
        |c, _n| {
            void_answer(c);
        }
    );
    fake_callee!(
        fake_section_table_dtor,
        s13,
        f_003a7d80__generated,
        |c, _n| {
            void_answer(c);
        }
    );
    fake_callee!(
        fake_free_section_table,
        s13,
        f_003a8230__generated,
        |c, _n| {
            void_answer(c);
        }
    );
    fake_callee!(
        fake_release_all_hulls,
        s13,
        f_003a8330__generated,
        |c, _n| {
            void_answer(c);
        }
    );
    fake_callee!(fake_free_hull_page, s13, f_003a8528__generated, |c, _n| {
        void_answer(c);
    });
    fake_callee!(fake_streamer_ctor, s13, f_003a8f80__generated, |c, _n| {
        void_answer(c);
    });
    fake_callee!(fake_streamer_reset, s13, f_003a9188__generated, |c, _n| {
        void_answer(c);
    });
    fake_callee!(
        fake_streamer_is_section_unloaded,
        s13,
        f_003a9890__generated,
        |c, _n| {
            let i = c.g[A1][0] as u32;
            let ans = c.bus.read32(CFG_ANS + 4 * (i & 7));
            c.g[V0][0] = ans as u64;
            c.pc = c.g[RA][0] as u32;
        }
    );
    fake_callee!(fake_mem_free, s10, f_00317e98__generated, |c, _n| {
        void_answer(c);
    });

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x003a_7768, fake_alloc_block);
            hook(0x003a_7790, fake_free_block);
            hook(0x003a_6d50, fake_streamman_ctor);
            hook(0x003a_7010, fake_streamman_cancel);
            hook(0x003a_7aa8, fake_world_memman_dtor);
            hook(0x003a_7b98, fake_memman_free_section_allocator);
            hook(0x003a_7d80, fake_section_table_dtor);
            hook(0x003a_8230, fake_free_section_table);
            hook(0x003a_8330, fake_release_all_hulls);
            hook(0x003a_8528, fake_free_hull_page);
            hook(0x003a_8f80, fake_streamer_ctor);
            hook(0x003a_9188, fake_streamer_reset);
            hook(0x003a_9890, fake_streamer_is_section_unloaded);
            hook(0x0031_7e98, fake_mem_free);
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..(0x100u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        install_fakes();
        put32(c, GATE, MAGIC);
        r
    }

    macro_rules! pair_result {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    fn set_block(c: &mut Cpu, at: u32, data: u32, size: u32, used: u32, pad: u32, next: u32) {
        put32(c, at, data);
        put32(c, at + BLOCK_SIZE, size);
        put32(c, at + BLOCK_USED, used);
        put32(c, at + BLOCK_PAD, pad);
        put32(c, at + BLOCK_NEXT, next);
    }

    // --- 1. SectionAllocator_Alloc (0x003a7878). ----------------------------------------------

    // Branches reached: count 0 (new block first), count 1 (fit and new fallback), count 2/3
    // (current fit, head scan, null head), fit with rem=0 and rem!=0 (alignment 4..0x20000),
    // strict fit boundary failure, scan skipping the entry block, scan taking another block,
    // scan running to a null link (new fallback), and callee unwind at the first/second
    // AllocBlock call. Event back-edge delivery is not reached (the 60 Hz fixture never makes
    // an event due).

    pair_result!(new_alloc, a_section_allocator_alloc);

    #[test]
    fn section_allocator_alloc_boundary() {
        fakes::boundary(new_alloc, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ALLOC);
            let scenario = seed % 12;
            let k = ((seed / 12) % 16) as u32;
            let align = 4u32 << k;
            let size = 0x10 + ((seed / 7) % 8) * 4;
            let flags = (k << 24) | (r.next_u32() & 0x00ff_ffff);

            fill(c, &mut r, SELF, 0x20 / 4);
            for (i, &(blk, dat)) in [
                (BLOCK0, DATA0),
                (BLOCK1, DATA1),
                (BLOCK2, DATA2),
                (BLOCK3, DATA3),
            ]
            .iter()
            .enumerate()
            {
                fill(c, &mut r, blk, 0x20 / 4);
                set_block(c, blk, dat, 0x400 + 0x40 * i as u32, 0, 0, 0);
                put32(c, CFG_BLOCKS + 4 * i as u32, blk);
            }
            let mut count = 2u32;
            let mut head = 0u32;
            let mut cur = 0u32;
            match scenario {
                0 => {
                    count = 0;
                    head = 0;
                    cur = 0;
                    set_block(c, BLOCK3, DATA3, 0x1000, 0, 0, 0);
                    put32(c, CFG_BLOCKS, BLOCK3);
                }
                1 => {
                    count = 0;
                    head = 0;
                    cur = 0;
                    set_block(c, BLOCK3, DATA3, 4, 0, 0, 0);
                    set_block(c, BLOCK1, DATA1, 0x100, 0, 0, 0);
                    put32(c, CFG_BLOCKS, BLOCK3);
                    put32(c, CFG_BLOCKS + 4, BLOCK1);
                }
                2 => {
                    count = 1;
                    head = BLOCK0;
                    cur = BLOCK0;
                    let used = align.wrapping_mul(2);
                    set_block(c, BLOCK0, DATA0, used + size + 8, used, 0, 0);
                }
                3 => {
                    count = 1;
                    head = BLOCK0;
                    cur = BLOCK0;
                    set_block(c, BLOCK0, DATA0, 0, 0, 0, 0);
                    set_block(c, BLOCK3, DATA3, 0x100, 0, 0, 0);
                    put32(c, CFG_BLOCKS, BLOCK3);
                }
                4 => {
                    count = 2;
                    head = BLOCK0;
                    cur = BLOCK0;
                    let used = 1u32;
                    let pad = align - 1;
                    set_block(c, BLOCK0, DATA0, used + pad + size + 8, used, 0, 0);
                }
                5 => {
                    count = 2;
                    head = BLOCK0;
                    cur = BLOCK0;
                    set_block(c, BLOCK0, DATA0, 0, 0, 0, BLOCK1);
                    set_block(c, BLOCK1, DATA1, 0x100, 0, 0, 0);
                }
                6 => {
                    count = 3;
                    head = BLOCK0;
                    cur = BLOCK2;
                    set_block(c, BLOCK2, DATA2, 0, 0, 0, 0);
                    set_block(c, BLOCK0, DATA0, 0x100, 0, 0, 0);
                    set_block(c, BLOCK1, DATA1, 0, 0, 0, 0);
                }
                7 => {
                    count = 3;
                    head = BLOCK0;
                    cur = BLOCK2;
                    set_block(c, BLOCK0, DATA0, 0, 0, 0, BLOCK2);
                    set_block(c, BLOCK2, DATA2, 0, 0, 0, BLOCK1);
                    set_block(c, BLOCK1, DATA1, 0x100, 0, 0, 0);
                }
                8 => {
                    count = 2;
                    head = 0;
                    cur = BLOCK0;
                    set_block(c, BLOCK0, DATA0, 0, 0, 0, 0);
                    set_block(c, BLOCK3, DATA3, 0x100, 0, 0, 0);
                    put32(c, CFG_BLOCKS, BLOCK3);
                }
                9 => {
                    count = 3;
                    head = BLOCK0;
                    cur = BLOCK2;
                    set_block(c, BLOCK0, DATA0, 0, 0, 0, BLOCK1);
                    set_block(c, BLOCK1, DATA1, 0, 0, 0, 0);
                    set_block(c, BLOCK2, DATA2, 0, 0, 0, 0);
                    set_block(c, BLOCK3, DATA3, 0x100, 0, 0, 0);
                    put32(c, CFG_BLOCKS, BLOCK3);
                }
                10 => {
                    count = 2;
                    head = BLOCK0;
                    cur = BLOCK0;
                    set_block(c, BLOCK0, DATA0, 0, 0, 0, 0);
                    set_block(c, BLOCK3, DATA3, 0x100, 0, 0, 0);
                    put32(c, CFG_BLOCKS, BLOCK3);
                }
                _ => {
                    count = 2;
                    head = BLOCK0;
                    cur = BLOCK2;
                    set_block(c, BLOCK0, DATA0, 0, 0, 0, 0);
                    set_block(c, BLOCK2, DATA2, 0, 0, 0, 0);
                    set_block(c, BLOCK3, DATA3, 0x100, 0, 0, 0);
                    put32(c, CFG_BLOCKS, BLOCK3);
                }
            }
            put32(c, SELF, POOL);
            put32(c, SELF + ALLOC_COUNT, count);
            put32(c, SELF + ALLOC_HEAD, head);
            put32(c, SELF + ALLOC_CUR, cur);
            if seed % 5 == 4 {
                put32(c, CFG_UNWIND, ((seed / 5) % 2) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | size as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | flags as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 3. cWorldCache_Free (0x003a7e98). ----------------------------------------------------

    // Branches reached: resolver present (virtual destructor slot 1 with flag 3 and signed
    // deltas) or absent; shared table present or absent; section table present with header
    // present and count 0..3 or header absent; each section unloaded (skip FreeSectionTable) or
    // loaded (call it); table/header/memman free calls present or absent; and callee unwind at
    // each call position. The loop back-edge event check is not reached (events off).

    pair_void!(new_free, a_world_cache_free);

    #[test]
    fn world_cache_free_boundary() {
        fakes::boundary(new_free, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE);
            fill(c, &mut r, SELF, 0x400 / 4);
            for field in [
                CACHE_RESOLVER,
                CACHE_SHARED,
                CACHE_SECTIONS,
                CACHE_HEADER,
                CACHE_MEMMAN,
            ] {
                put32(c, SELF + field, 0);
            }
            let present = seed & 0x1f;
            if present & 1 != 0 {
                put32(c, SELF + CACHE_RESOLVER, CHUNK);
                put32(c, CHUNK + 8, VT);
                fill(c, &mut r, VT, 0x40 / 4);
                put16(c, VT + 8, delta_for(seed, &mut r) as u16);
                put32(c, VT + 12, FAKE);
            }
            if present & 2 != 0 {
                put32(c, SELF + CACHE_SHARED, SHARED);
            }
            if present & 4 != 0 {
                put32(c, SELF + CACHE_SECTIONS, TABLE);
            }
            if present & 8 != 0 {
                put32(c, SELF + CACHE_HEADER, HEADER);
                let count = (seed >> 5) % 4;
                put32(c, HEADER + HDR_SECTS, count);
            }
            if present & 16 != 0 {
                put32(c, SELF + CACHE_MEMMAN, MEMMAN);
            }
            for i in 0..8u32 {
                put32(c, CFG_ANS + 4 * i, ((seed + i) & 1) as u32);
            }
            if seed % 9 == 8 {
                put32(c, CFG_UNWIND, ((seed / 9) % 7) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<SectionCache>(c, &mut r, SELF);
        });
    }

    // --- 4. cWorldCache_ReleaseAllHulls (0x003a8330). -----------------------------------------

    // Branches reached: count 0 and 1..3; state 0/1 (no action), state 2 (cancel, mark 4, free),
    // states 3/4 (mark 4, free), state 5/0xffffffff (out of range, no action); all six slot
    // words cleared; callee unwind in Cancel and FreeHullPage. Event back-edge check not
    // reached (events off).

    pair_void!(new_release, a_c_world_cache_release_all_hulls);

    #[test]
    fn c_world_cache_release_all_hulls_boundary() {
        fakes::boundary(new_release, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RELEASE);
            put_words(
                c,
                HULL_TABLE,
                &[
                    0x003a_83e4,
                    0x003a_83e4,
                    0x003a_8390,
                    0x003a_83c4,
                    0x003a_83c4,
                ],
            );
            fill(c, &mut r, SELF, 0x480 / 4);
            let states = [0u32, 1, 2, 3, 4, 5, 0xffff_ffff];
            let count = seed % 4;
            put32(c, SELF + CACHE_HULL_COUNT, count);
            for i in 0..3u32 {
                let slot = SELF + HULL_SLOTS + i * HULL_SLOT_SIZE;
                let st = states[(((seed / 4) + i * 3) % 7) as usize];
                put32(c, slot, st);
            }
            if seed % 7 == 6 {
                put32(c, CFG_UNWIND, ((seed / 7) % 3) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<SectionCache>(c, &mut r, SELF);
        });
    }

    // --- 5. cWorldCache_FlushHullPages (0x003a88a8). ------------------------------------------

    // Branches reached: count 0; state 0/5/0xffffffff (skip); state 1 expired -> 0 and not
    // expired -> unchanged; state 2 (unchanged); state 3 expired -> mark 4, free, clear and not
    // expired -> unchanged; state 4 free and clear; pinned word nonzero suppresses expiry;
    // signed age/now comparison; callee unwind in FreeHullPage. Event back-edge check not
    // reached (events off).

    pair_void!(new_flush, a_c_world_cache_flush_hull_pages_2);

    #[test]
    fn c_world_cache_flush_hull_pages_boundary() {
        fakes::boundary(new_flush, 280, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FLUSH);
            fill(c, &mut r, SELF, 0x480 / 4);
            fill(c, &mut r, APP, 0x40 / 4);
            put32(c, GAME_GP + APP_INSTANCE_GP, APP);
            let states = [3u32, 4, 4, 3, 0, 1, 2, 5, 0xffff_ffff];
            let ages = [-1i32, 0, 1, 2, 3];
            let nows = [-1i32, 0, 1, 2, 3];
            let count = seed % 4;
            put32(c, SELF + CACHE_HULL_COUNT, count);
            let s = seed as usize;
            let state = states[s % states.len()];
            let pinned = ((s / 7) % 2) as u32;
            let age = ages[(s / 14) % 5] as u32;
            let now = nows[(s / 70) % 5] as u32;
            put32(c, APP + APP_FRAME_COUNT, now);
            for i in 0..3u32 {
                let slot = SELF + HULL_SLOTS + i * HULL_SLOT_SIZE;
                let si = if i == 0 {
                    state
                } else {
                    states[(s + i as usize * 3) % states.len()]
                };
                put32(c, slot, si);
                put32(
                    c,
                    slot + HULL_PINNED,
                    if i == 0 {
                        pinned
                    } else {
                        ((s / 7 + i as usize) % 2) as u32
                    },
                );
                put32(
                    c,
                    slot + HULL_AGE,
                    if i == 0 {
                        age
                    } else {
                        ages[(s / 14 + i as usize) % 5] as u32
                    },
                );
            }
            if seed % 13 == 12 {
                put32(c, CFG_UNWIND, ((seed / 13) % 2) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<SectionCache>(c, &mut r, SELF);
        });
    }

    // --- 6. cWorldCache_StreamerAttachSdb (0x003a9000). ---------------------------------------

    // Branches reached: section count 0..3, node count 0..3; non-16-aligned layout; section node
    // index -> pointer; per-section pair words cleared; left/right/leaf index negative -> 0 or
    // non-negative -> table pointer; first section's root min/max copied; return 1. No guest
    // calls (boundary_mapped). Event back-edge checks not reached (events off).

    pair_result!(new_attach, a_cworld_cache_streamer_attach_sdb);

    #[test]
    fn cworld_cache_streamer_attach_sdb_boundary() {
        fakes::boundary_mapped(
            new_attach,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ATTACH);
                let this = SELF;
                let hdr = HDR;
                fill(c, &mut r, this, 0x400 / 4);
                fill(c, &mut r, hdr, 0x1000 / 4);
                fill(c, &mut r, NODE_RAW, 0x60 / 4);
                let nsect = seed % 4;
                let nnodes = (seed / 4) % 4;
                put32(c, hdr + HDR_SECTS, nsect);
                put32(c, hdr + HDR_NODES, nnodes);
                let sects = hdr + 0x50;
                for i in 0..4u32 {
                    let idx = if i == 0 && nsect == 0 {
                        NODE_RAW + 0x60 * ((seed / 16) % 2)
                    } else {
                        (seed / 16 + i) % 4
                    };
                    put32(c, sects + i * FILE_SECTION_SIZE + SECT_NODE, idx);
                }
                let nodes = (sects + nsect * FILE_SECTION_SIZE + 0xf) & !0xfu32;
                for i in 0..nnodes {
                    let node = nodes + i * NODE_STRIDE;
                    for (k, off) in [NODE_LEFT, NODE_RIGHT, NODE_LEAF].into_iter().enumerate() {
                        let v = match ((seed / 16) + i + k as u32) % 3 {
                            0 => 0xffff_ffff,
                            1 => 0,
                            _ => 1 + ((seed + i + k as u32) % 3),
                        };
                        put32(c, node + off, v);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | hdr as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<Streamer>(c, &mut r, this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. cWorldCache_ctor (0x003a7dd0). ----------------------------------------------------

    // Branches reached: the two constructor calls with their exact `this+0x10` / `this+0x300`
    // arguments; the six cleared words; the FPU count conversion times the scale word stored at
    // `+0x1bf0` (int edge values, negative and large counts, scale 0/1/2/0.5/-1.5/denormal-ish
    // edges); return of the whole incoming `this` including high garbage; callee unwind at call
    // 0 and 1.

    pair_result!(new_ctor, a_oc436_cworld_cache_ctor);

    #[test]
    fn world_cache_ctor_boundary() {
        fakes::boundary(new_ctor, 80, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CTOR);
            let this = SELF;
            fill(c, &mut r, this, 0x1c00 / 4);
            let counts = [
                0u32,
                1,
                0xffff_ffff,
                0x7fff_ffff,
                0x8000_0000,
                0x0000_ffff,
                0xffff_0000,
                123_456,
                0xffff_1e3a,
            ];
            let count = if seed % 10 == 9 {
                r.next_u32()
            } else {
                counts[(seed % 10) as usize]
            };
            let scales = [0.1f32, 1.0, 2.0, 0.5, -1.5, 0.0, 1e-5, 1e5];
            let scale = if seed % 5 == 4 {
                r.edge_f32()
            } else {
                scales[(seed % 8) as usize].to_bits()
            };
            put32(c, GAME_GP + APP_INSTANCE_GP, APP);
            put32(c, APP + APP_TICK_RATE, count);
            put32(c, GAME_GP.wrapping_sub(GP_CTOR_SCALE), scale);
            if seed % 11 == 10 {
                put32(c, CFG_UNWIND, ((seed / 11) % 2) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<SectionCache>(c, &mut r, this);
        });
    }

    // --- 8. cWorldCache_StreamerCtor (0x003a8f80). --------------------------------------------

    // Branches reached: StreamerReset receives the whole incoming `self` (non-canonical high
    // words included) and the function returns the whole incoming `self`; callee unwind at the
    // single call.

    pair_result!(new_streamer_ctor, a_cworld_cache_streamer_ctor);

    #[test]
    fn cworld_cache_streamer_ctor_boundary() {
        fakes::boundary(new_streamer_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_STREAMER_CTOR);
            let this = F + 0x1000;
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<Streamer>(c, &mut r, this);
        });
    }

    // --- 9. SectionAllocator_FreeAll (0x003a7818). --------------------------------------------

    // Branches reached: empty list; 1..3 block list; count word decremented through 0/negative
    // values; block link read before the free call; FreeBlock receives the pool and block;
    // callee unwind at call 0/1/2. Event back-edge check not reached (events off).

    pair_void!(new_free_all, a_section_allocator_free_all);

    #[test]
    fn section_allocator_free_all_boundary() {
        fakes::boundary(new_free_all, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE_ALL);
            fill(c, &mut r, SELF, 0x40 / 4);
            let n = seed % 4;
            let blocks = [BLOCK0, BLOCK1, BLOCK2];
            for i in 0..3u32 {
                fill(c, &mut r, blocks[i as usize], 0x40 / 4);
                let next = if i + 1 < n {
                    blocks[(i + 1) as usize]
                } else {
                    0
                };
                put32(c, blocks[i as usize] + BLOCK_NEXT, next);
            }
            let count = match (seed / 4) % 5 {
                0 => 0,
                1 => 1,
                2 => n,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, SELF, POOL);
            put32(c, SELF + ALLOC_COUNT, count);
            put32(c, SELF + ALLOC_HEAD, if n == 0 { 0 } else { blocks[0] });
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, ((seed / 8) % 3) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 10. cWorldCache_FreeSectionTable (0x003a8230). ---------------------------------------

    // Branches reached: section table slot entry present (SectionTable_dtor with flag 3) or
    // absent; index low word 0..3 with whole 64-bit index forwarded to the allocator free;
    // table pointer reloaded after the destructor; slot cleared and left in `v0`; callee unwind
    // at call 0 and 1.

    pair_result!(new_free_table, a_world_cache_free_section_table_2);

    #[test]
    fn world_cache_free_section_table_boundary() {
        fakes::boundary(new_free_table, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE_TABLE);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, TABLE, 0x40 / 4);
            put32(c, SELF + CACHE_MEMMAN, ALLOC_PTR);
            put32(c, SELF + CACHE_SECTIONS, TABLE);
            let idx = seed % 4;
            let idx_full = high_bits(&mut r, seed) | idx as u64;
            for j in 0..4u32 {
                let entry = if ((seed / 4) + j) % 2 == 0 {
                    0
                } else {
                    ENTRY_OBJ0 + 0x20 * j
                };
                put32(c, TABLE + 4 * j, entry);
            }
            if seed % 10 == 9 {
                put32(c, CFG_UNWIND, ((seed / 10) % 2) as u32);
            }
            c.g[A0][0] = high_bits(&mut r, seed / 2) | SELF as u64;
            c.g[A1][0] = idx_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<SectionCache>(c, &mut r, SELF);
        });
    }

    // --- 11. cWorldCache_EvictLowestPriorityHull (0x003a89c8). --------------------------------

    // Branches reached: count 0; state 0/1/2/5/0xffffffff skipped; candidates state 3/4 with
    // pinned nonzero skipped; priority >= 1.0 skipped; strictly lower priority wins; ties keep
    // the earlier slot; best marked state 4, FreeHullPage called with whole incoming self and
    // sign-extended best index, state cleared; v0 0x18 when none; callee unwind at the free.

    pair_result!(new_evict, a_cworld_cache_evict_lowest_priority_hull);

    #[test]
    fn cworld_cache_evict_lowest_priority_hull_boundary() {
        fakes::boundary(new_evict, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_EVICT);
            fill(c, &mut r, SELF, 0x500 / 4);
            let states = [3u32, 4, 3, 4, 5, 0xffff_ffff, 0, 1, 2, 0x8000_0000];
            let prios = [0.0f32, -0.0, 0.5, 1.0, 1.5, -1.0, 0.25, 2.0];
            let count = seed % 5;
            put32(c, SELF + CACHE_HULL_COUNT, count);
            let s = seed as usize;
            for i in 0..5u32 {
                let slot = SELF + HULL_SLOTS + i * HULL_SLOT_SIZE;
                let st = states[(s / 5 + i as usize * 3) % states.len()];
                put32(c, slot, st);
                put32(
                    c,
                    slot + HULL_PINNED,
                    if (s / 5 + i as usize) % 3 == 0 { 1 } else { 0 },
                );
                let pri = if (s / 5 + i as usize) % 4 == 0 {
                    r.edge_f32()
                } else {
                    prios[(s / 5 + i as usize * 2) % prios.len()].to_bits()
                };
                put32(c, slot + CACHE_PRIORITY, pri);
            }
            if seed % 12 == 11 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<SectionCache>(c, &mut r, SELF);
        });
    }

    // --- 12. cWorldCache_StreamerDtorStub (0x003a9180). ---------------------------------------

    // One path: returns to `ra` and leaves every register (v0 included) untouched. No guest
    // calls (boundary_mapped).

    pair_result!(new_dtor_stub, a_cworld_cache_streamer_dtor_stub);

    #[test]
    fn cworld_cache_streamer_dtor_stub_boundary() {
        fakes::boundary_mapped(
            new_dtor_stub,
            32,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_DTOR_STUB);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 13. cWorldCache_Load (0x003a7fc0). ----------------------------------------------------

    // The old body runs for real with the generated `cBXString` family (so its strings are
    // real); the allocators, `memcpy`/`strlen`/free leaves, the file loader and every other
    // callee answer from here. The typed side keeps the three file-name strings as Rust values, so
    // the map drops the `cBXString` entry points and what they call among themselves; what those
    // wrote stays in the whole-RAM diff, the leaf calls are compared in order. Branches: name
    // null, empty, short, long with stray upper bits; `gp + 0xda0` as the shared empty string or a
    // static string of its own; section counts 0..4 (0 skips the clearing loop); stream manager
    // answering 0 (early exit), attach answering 0 (no hull init) or a 64-bit non-zero value.
    // In every third seed events swap the file and the table in the clearing loop; that takes two
    // sections or more, so it happens in three of five of them.
    // Not reached: callee unwinds (the deterministic boundary fake never unwinds).

    const LD_GATE: u32 = DATA + 0x4304;
    const LD_MAGIC: u32 = 0x5e47_0005;
    const LD_CFG: u32 = F + 0x400;
    const LD_CFG_STREAM: u32 = LD_CFG;
    const LD_CFG_ATTACH: u32 = LD_CFG + 8;
    const LD_NEXT: u32 = LD_CFG + 0x10;
    // The cache owns 0x1c00 bytes from here; nothing else may lie inside them.
    const LD_THIS: u32 = F + 0x1_0000;
    const LD_HEADER: u32 = F + 0x1_2000;
    const LD_CHUNK: u32 = F + 0x1_2800;
    const LD_VT: u32 = F + 0x1_2900;
    const LD_NAME: u32 = F + 0x1_2a00;
    const LD_ALT: u32 = F + 0x1_2b00;
    const LD_OTHER_HEADER: u32 = LD_HEADER + 0x200;
    const LD_TABLES: u32 = F + 0x1_2c00;
    const LD_HEAP: u32 = F + 0x2_0000;
    const LD_VFN: u32 = 0x0020_0ac0;
    const LD_EMPTY: u32 = 0x0048_dcd4;
    const LD_GP_EMPTY: u32 = 0xda0;

    macro_rules! ld_fake {
        ($name:ident, $shard:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(LD_GATE) != LD_MAGIC {
                    return fall_back($c);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    // Each allocation has 0x400 bytes: the memory manager, the table and the resolver are typed
    // objects (0x13c, 0xe8 bytes) and must not overlap.
    ld_fake!(ld_alloc, s10, f_00317d70__generated, |c| {
        let p = c.bus.read32(LD_NEXT);
        c.bus.write32(LD_NEXT, p.wrapping_add(0x400));
        c.g[V0][0] = p as u64;
    });
    ld_fake!(ld_new, s10, f_00317e30__generated, |c| {
        let p = c.bus.read32(LD_NEXT);
        c.bus.write32(LD_NEXT, p.wrapping_add(0x400));
        c.g[V0][0] = p as u64;
    });
    ld_fake!(ld_free, s10, f_00317e98__generated, |c| {
        c.g[V0][0] = 0;
    });
    ld_fake!(ld_memcpy, s15, f_0041605c__generated, |c| {
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = u32::min(c.g[A2][0] as u32, 0x400);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
    });
    ld_fake!(ld_strlen, s15, f_00416810__generated, |c| {
        let ptr = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = n as u64;
    });
    ld_fake!(ld_memman_ctor, s13, f_003a7a20__generated, |c| {
        c.g[V0][0] = c.g[A0][0];
    });
    ld_fake!(ld_table_ctor, s13, f_003a7c88__generated, |c| {
        c.g[V0][0] = c.g[A0][0];
    });
    ld_fake!(ld_file_load, s14, f_003e18c8__generated, |c| {
        c.g[V0][0] = LD_HEADER as u64;
    });
    ld_fake!(ld_chunk_create, s13, f_003aad98__generated, |c| {
        c.g[V0][0] = LD_CHUNK as u64;
    });
    ld_fake!(ld_stream_init, s13, f_003a6e98__generated, |c| {
        c.g[V0][0] = c.bus.read64(LD_CFG_STREAM);
    });
    ld_fake!(ld_attach, s13, f_003a9000__generated, |c| {
        c.g[V0][0] = c.bus.read64(LD_CFG_ATTACH);
    });
    ld_fake!(ld_hull_slots, s13, f_003a82c8__generated, |c| {
        c.g[V0][0] = 0;
    });

    fn arm_ld(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, ld_alloc);
            hook(0x0031_7e30, ld_new);
            hook(0x0031_7e98, ld_free);
            hook(0x0041_605c, ld_memcpy);
            hook(0x0041_6810, ld_strlen);
            hook(0x003a_7a20, ld_memman_ctor);
            hook(0x003a_7c88, ld_table_ctor);
            hook(0x003e_18c8, ld_file_load);
            hook(0x003a_ad98, ld_chunk_create);
            hook(0x003a_6e98, ld_stream_init);
            hook(0x003a_9000, ld_attach);
            hook(0x003a_82c8, ld_hull_slots);
        });
        c.bus.write32(LD_GATE, LD_MAGIC);
    }

    fn ld_table() -> &'static [ssx3_ee_rt::funcs::FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<ssx3_ee_rt::funcs::FnEntry>> =
            std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| {
                const REAL: [u32; 29] = [
                    0x0031_7d70,
                    0x0031_7e30,
                    0x0031_7e98,
                    0x0031_7fe8,
                    0x0031_8040,
                    0x0031_80b8,
                    0x0031_8120,
                    0x0031_8188,
                    0x0031_81e8,
                    0x0031_8260,
                    0x0031_82d8,
                    0x0031_83d8,
                    0x0031_8448,
                    0x0031_84e8,
                    0x0031_8540,
                    0x0031_8630,
                    0x0031_86d0,
                    0x0041_605c,
                    0x0041_6810,
                    0x003a_7a20,
                    0x003a_7c88,
                    0x003e_18c8,
                    0x003a_ad98,
                    0x003a_6e98,
                    0x003a_9000,
                    0x003a_82c8,
                    0x003a_9800,
                    0x003a_9858,
                    0x003a_7f90,
                ];
                ssx3_game_base::ports::ranges()
                    .iter()
                    .filter(|e| REAL.contains(&e.start))
                    .copied()
                    .collect()
            })
            .as_slice()
    }

    fn ld_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_83d8 | 0x0031_8448 | 0x0031_84e8 | 0x0031_8540
            | 0x0031_8630 | 0x0031_86d0 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn ld_put_text(c: &mut Cpu, a: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(text.len() as u32), 0);
    }

    fn ld_static_string(c: &mut Cpu, text_at: u32, text: &[u8]) {
        put32(c, text_at.wrapping_sub(0xc), 0xffff_ffff);
        put32(c, text_at.wrapping_sub(8), text.len() as u32);
        put32(c, text_at.wrapping_sub(4), text.len() as u32);
        ld_put_text(c, text_at, text);
    }

    fn setup_ld(c: &mut Cpu, seed: u32) {
        ssx3_ee_rt::funcs::register_functions(ld_table());
        let mut r = fakes::machine(c, seed, LD_MAGIC as u64, 0);
        c.pc = 0x003a_7fc0;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        arm_ld(c);
        put32(c, LD_NEXT, LD_HEAP);
        ld_static_string(c, LD_EMPTY, b"");
        ld_static_string(c, LD_ALT, b"alt");
        let empty = if (seed >> 3) & 1 != 0 {
            LD_ALT
        } else {
            LD_EMPTY
        };
        put32(c, GAME_GP.wrapping_add(LD_GP_EMPTY), empty);
        ld_put_text(c, 0x004a_47c0, b"data/");
        ld_put_text(c, 0x004a_47c8, b".sdb");
        fill(c, &mut r, LD_THIS, 0x400 / 4);
        fill(c, &mut r, LD_HEADER, 0x400 / 4);
        fill(c, &mut r, LD_TABLES, 0x100 / 4);
        put32(c, LD_HEADER + HDR_SECTS, (seed / 3) % 5);
        put32(c, LD_HEADER + HDR_HULLS, r.next_u32() % (MAX_HULLS + 1));
        put32(c, LD_OTHER_HEADER + HDR_SECTS, 3);
        put32(c, LD_CHUNK + 8, LD_VT);
        put16(
            c,
            LD_VT + 0x10,
            [0u16, 4, 0xfffc, 0x7ffc][(seed as usize >> 9) % 4],
        );
        put32(c, LD_VT + 0x14, LD_VFN);
        put64(
            c,
            LD_CFG_STREAM,
            [0u64, 1, 0x0000_0001_0000_0000][(seed as usize >> 2) % 3],
        );
        put64(
            c,
            LD_CFG_ATTACH,
            [0u64, 1, 0x0000_0003_8000_0001][(seed as usize / 5) % 3],
        );
        let name: u64 = match (seed >> 4) % 4 {
            0 => 0,
            1 => {
                ld_put_text(c, LD_NAME, b"");
                LD_NAME as u64
            }
            2 => {
                ld_put_text(c, LD_NAME, b"mesa");
                LD_NAME as u64
            }
            _ => {
                ld_put_text(c, LD_NAME, b"mesablanca1_long");
                LD_NAME as u64 | high_bits(&mut r, seed)
            }
        };
        c.g[A0][0] = LD_THIS as u64 | high_bits(&mut r, seed >> 2);
        c.g[A1][0] = name;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = 0;
        maybe_stale::<SectionCache>(c, &mut r, LD_THIS);
        if seed % 3 == 0 {
            c.next_event = 0;
            c.hooks.event = |c| {
                if c.pc == LOAD_CLEAR_HEAD {
                    swap_words(c);
                }
                false
            };
        }
    }

    /// Another array of table pointers, all of them set, after every round, and another file.
    fn swap_words(c: &mut Cpu) {
        c.with_view::<SectionCache, _>(LD_THIS, |s| {
            s.file = LD_OTHER_HEADER;
            s.section_tables = match s.section_tables {
                at if (LD_TABLES..LD_TABLES + 0x100).contains(&at) => at + 0x20,
                _ => LD_TABLES,
            };
        });
    }

    pair_result!(new_load, a_world_cache_load);

    fn in_child(test: &str, env: &str) {
        let name = format!(
            "{}::{}",
            module_path!().split_once("::").map_or("", |p| p.1),
            test
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(env, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    #[test]
    fn world_cache_load_boundary() {
        const CHILD_ENV: &str = "SSX3_WORLD_WORLDCACHE_3_LOAD_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(new_load, 120, &|c, seed| setup_ld(c, seed), ld_map, &[]);
            return;
        }
        in_child("world_cache_load_boundary", CHILD_ENV);
    }

    /// As many sections and hulls as there is room for are loaded. One more of either halts before
    /// anything is made for them.
    #[test]
    fn a_file_with_too_many_sections_or_hulls_halts() {
        const CHILD_ENV: &str = "SSX3_WORLD_WORLDCACHE_3_LIMITS_CHILD";
        const NAME: &str = "a_file_with_too_many_sections_or_hulls_halts";
        if std::env::var_os(CHILD_ENV).is_none() {
            return in_child(NAME, CHILD_ENV);
        }
        for (sections, hulls, fits) in [
            (MAX_SECTIONS, MAX_HULLS, true),
            (MAX_SECTIONS + 1, MAX_HULLS, false),
            (MAX_SECTIONS, MAX_HULLS + 1, false),
            (u32::MAX, 0, false),
            (0, u32::MAX, false),
        ] {
            let mut c = Cpu::detached();
            setup_ld(&mut c, 1);
            c.hooks.fatal = |c, at, _| c.bus.write32(RESULT, at);
            put32(&mut c, LD_HEADER + HDR_SECTS, sections);
            put32(&mut c, LD_HEADER + HDR_HULLS, hulls);
            put64(&mut c, LD_CFG_STREAM, 1);
            put64(&mut c, LD_CFG_ATTACH, 1);
            let cache = cache_mut(&mut c, LD_THIS);
            (cache.shared_table, cache.section_tables, cache.resolver) = (0, 0, 0);
            let result = world_cache_load(&mut c, LD_THIS as u64, 0, 0);
            let what = format!("{sections} sections, {hulls} hulls");
            assert_eq!(result.ok(), fits.then_some(1), "{what}");
            let halted = if fits { 0 } else { WORLD_CACHE_LOAD };
            assert_eq!(c.bus.read32(RESULT), halted, "{what}");
            let cache = cache_mut(&mut c, LD_THIS);
            let made = [cache.shared_table, cache.section_tables, cache.resolver];
            assert_eq!(made.map(|p| p != 0), [fits; 3], "{what}");
        }
    }

    /// Plugins read the word at `cache + 8`, the pointers to the sections' tables, from guest
    /// memory (`docs/plugins.md`), while the cache is a live object. These reads stand in for theirs:
    /// do not replace them with typed ones.
    #[test]
    fn guest_memory_holds_the_section_tables_for_plugins() {
        const CHILD_ENV: &str = "SSX3_WORLD_WORLDCACHE_3_TABLES_CHILD";
        const NAME: &str = "guest_memory_holds_the_section_tables_for_plugins";
        if std::env::var_os(CHILD_ENV).is_none() {
            return in_child(NAME, CHILD_ENV);
        }
        let mut c = Cpu::detached();
        setup_ld(&mut c, 1);
        put64(&mut c, LD_CFG_STREAM, 1);
        put64(&mut c, LD_CFG_ATTACH, 1);
        crate::difftest::adopt_stale::<SectionCache>(&mut c, LD_THIS);
        assert_eq!(world_cache_load(&mut c, LD_THIS as u64, 0, 0).ok(), Some(1));
        let tables = cache_mut(&mut c, LD_THIS).section_tables;
        assert_ne!(tables, 0);
        assert_eq!(c.bus.read32(LD_THIS + 8), tables, "after the load");

        let mut c = Cpu::detached();
        prepare(&mut c, 0, ENTRY_CTOR);
        put32(&mut c, GAME_GP + APP_INSTANCE_GP, APP);
        put32(&mut c, SELF + 8, tables);
        cache_mut(&mut c, SELF);
        assert!(world_cache_ctor(&mut c, SELF as u64, GAME_GP).is_ok());
        assert_eq!(c.bus.read32(SELF + 8), 0, "in a new cache");
    }
}
