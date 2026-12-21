//! `worldcache_3` (world cache), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldcache-3`): the section block allocator, the world-cache lifecycle,
//! hull-page sweeping/eviction and the streamer SDB attach.
//!
//! `SectionAllocator` (`+0` block pool, `+8` block count, `+0xc` head, `+0x10` current block),
//! its blocks (`+0` data, `+4` size, `+8` used, `+0xc` padding total, `+0x14` next),
//! `cWorldCache` (`+0` header, `+4` shared table, `+8` section table, `+0xc` world memory
//! manager, `+0x3e8` chunk resolver, `+0x3ec` hull count, `+0x3f0` 0x18-byte hull records) and
//! the streamer view (`+0` id, `+4` header, `+8` sections, `+0xc` nodes, `+0x10` leaves,
//! `+0x14` section pairs, `+0x220`/`+0x230` bounds) stay in guest RAM at their real layouts,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `gcall`/`call_full` calls by address (same-unit calls included), so the call logs match the
//! generated twins'.
//!
//! `SectionAllocator_Alloc` (0x003a7878) is dispatcher-shaped at its two loop back edges
//! (`0x003a792c` take and `0x003a7978` scan): it keeps the old `0x40`-byte resumable frame
//! (callee-saved registers and `ra`) and the compatibility loop state in registers only for
//! those resume points; every other local is a Rust value. All other functions use no guest
//! frame.
//!
//! Held out of `TYPED` under Rule 4 (the old register-level body stays in `ssx3-game`):
//!
//! - `cWorldCache_Load` (0x003a7fc0): its `0xa0`-byte private frame holds three legacy-written
//!   `cBXString` objects at `frame+0` (`path`), `frame+0x10` (`full`) and `frame+0x20` (`base`).
//!   `cBXString_cBXString2` (0x003182d8) writes `base`, `cBXString_OpPlusCStrStr` (0x003186d0)
//!   writes `full` and `cBXString_OpPlusStrCStr` (0x00318630) writes `path`; the typed body would
//!   read `path.p` back from `frame+0` for `FILE_load` and pass all three objects across calls to
//!   `cBXString_cBXString` (0x00318260). Frontier: the three `cBXString` objects at
//!   `frame+0`, `frame+0x10` and `frame+0x20` across calls.
//!
//! Floats: `cWorldCache_ctor`'s `cvt.s.w`/`mul.s`/`cvt.w.s` sequence uses [`FpuF32`];
//! `cWorldCache_EvictLowestPriorityHull` compares priorities with [`FpuF32`]'s `c.lt.s` order.
//! Not reproduced on purpose: cycle charges, guest stack frames (outside `SectionAllocator_Alloc`'s
//! resumable frame), stale argument registers for callees that ignore them, register leftovers,
//! and event-delivery timing in the 60 Hz boundary fixtures (native code charges no cycles, so
//! the fixtures never make an event due; the loop back-edge checks remain at the old heads).
//! Kernel services: none.
#![allow(unused_assignments)]

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, gcall, gvcall, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_BLOCK_POOL_ALLOC_BLOCK: u32 = 0x003a_7768;
const WORLD_BLOCK_POOL_FREE_BLOCK: u32 = 0x003a_7790;
const STREAM_MAN_CTOR: u32 = 0x003a_6d50;
const STREAM_MAN_CANCEL: u32 = 0x003a_7010;
const WORLD_MEMMAN_DTOR: u32 = 0x003a_7aa8;
const WORLD_MEMMAN_FREE_SECTION_ALLOCATOR: u32 = 0x003a_7b98;
const SECTION_TABLE_DTOR: u32 = 0x003a_7d80;
const WORLD_CACHE_FREE_SECTION_TABLE: u32 = 0x003a_8230;
const WORLD_CACHE_RELEASE_ALL_HULLS: u32 = 0x003a_8330;
const WORLD_CACHE_FREE_HULL_PAGE: u32 = 0x003a_8528;
const WORLD_CACHE_STREAMER_CTOR: u32 = 0x003a_8f80;
const WORLD_CACHE_STREAMER_RESET: u32 = 0x003a_9188;
const WORLD_CACHE_STREAMER_IS_SECTION_UNLOADED: u32 = 0x003a_9890;
const CMEM_MAN_FREE: u32 = 0x0031_7e98;

// --- Guest data, offsets and heads. -----------------------------------------------------------

// SectionAllocator and its blocks.
const ALLOC_COUNT: u32 = 0x8;
const ALLOC_HEAD: u32 = 0xc;
const ALLOC_CUR: u32 = 0x10;
const BLOCK_SIZE: u32 = 0x4;
const BLOCK_USED: u32 = 0x8;
const BLOCK_PAD: u32 = 0xc;
const BLOCK_NEXT: u32 = 0x14;

// cWorldCache.
const CACHE_HEADER: u32 = 0x0;
const CACHE_SHARED: u32 = 0x4;
const CACHE_SECTIONS: u32 = 0x8;
const CACHE_MEMMAN: u32 = 0xc;
const CACHE_RESOLVER: u32 = 0x3e8;
const CACHE_HULL_COUNT: u32 = 0x3ec;
const CACHE_HULLS: u32 = 0x3f0;
const CACHE_HULL_STRIDE: u32 = 0x18;
const CACHE_PRIORITY: u32 = 0xc;
const CACHE_DISTANCE: u32 = 0x1bf0;

// Hull record fields.
const HULL_STATE: u32 = 0x0;
const HULL_PINNED: u32 = 0x4;
const HULL_AGE: u32 = 0x10;

// cWorldCache header and streamer view.
const HDR_SECTS: u32 = 0x8;
const HDR_NODES: u32 = 0xc;
const VIEW_ID: u32 = 0x0;
const VIEW_HDR: u32 = 0x4;
const VIEW_SECTS: u32 = 0x8;
const VIEW_NODES: u32 = 0xc;
const VIEW_LEAVES: u32 = 0x10;
const VIEW_PAIRS: u32 = 0x14;
const VIEW_MIN: u32 = 0x220;
const VIEW_MAX: u32 = 0x230;
const SECT_STRIDE: u32 = 0x58;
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
const SECTION_ALLOC_FRAME: u32 = 0x40;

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

#[inline]
fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, sx(v));
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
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
    let block_size = rd32(c, block.wrapping_add(BLOCK_SIZE)) as i32;
    let end = used.wrapping_add(pad).wrapping_add(size) as i32;
    let fits = (end as i64) < (block_size as i64);
    (fits, pad, pad.wrapping_add(size))
}

/// Allocate a fresh block from the pool and make it the list head and current block (count + 1),
/// exactly in the old order (the pool allocation may unwind).
fn alloc_new_block(c: &mut Cpu, this: u32) -> R<u32> {
    let pool = rd32(c, this);
    let block = gcall(c, WORLD_BLOCK_POOL_ALLOC_BLOCK, [pool])?;
    c.sw(block.wrapping_add(BLOCK_USED), 0);
    c.sw(block.wrapping_add(BLOCK_PAD), 0);
    let head = rd(c, this.wrapping_add(ALLOC_HEAD));
    c.sw(block.wrapping_add(BLOCK_NEXT), head);
    c.sw(this.wrapping_add(ALLOC_CUR), sx(block));
    let count = rd(c, this.wrapping_add(ALLOC_COUNT));
    c.sw(this.wrapping_add(ALLOC_HEAD), sx(block));
    c.sw(
        this.wrapping_add(ALLOC_COUNT),
        sx((count as u32).wrapping_add(1)),
    );
    Ok(block)
}

/// The allocation tail: `v0 = data + used + pad` and the current block's padding total += pad.
fn alloc_finish(c: &mut Cpu, this: u32, data_plus_used: u32, pad: u32) -> u32 {
    let ret = data_plus_used.wrapping_add(pad);
    let cur = rd32(c, this.wrapping_add(ALLOC_CUR));
    let total = rd32(c, cur.wrapping_add(BLOCK_PAD));
    wr(c, cur.wrapping_add(BLOCK_PAD), total.wrapping_add(pad));
    ret
}

/// The NEW fallback's tail: the fresh block's used word becomes `size` (unaligned) and the
/// result is its data pointer.
fn alloc_new_tail(c: &mut Cpu, this: u32, size: u32) -> R<u32> {
    let block = alloc_new_block(c, this)?;
    let used = rd32(c, block.wrapping_add(BLOCK_USED));
    wr(c, block.wrapping_add(BLOCK_USED), used.wrapping_add(size));
    let cur = rd32(c, this.wrapping_add(ALLOC_CUR));
    Ok(rd32(c, cur))
}

fn open_alloc_frame(c: &mut Cpu) -> u32 {
    let frame = (c.g[SP][0] as u32).wrapping_sub(SECTION_ALLOC_FRAME);
    c.g[SP][0] = sx(frame);
    let ra = c.g[RA][0];
    c.sq(S0, frame.wrapping_add(0x30));
    c.sq(S1, frame.wrapping_add(0x20));
    c.sq(S2, frame.wrapping_add(0x10));
    c.sd(frame, ra);
    frame
}

fn finish_alloc_frame(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(0x30));
    c.lq(S1, frame.wrapping_add(0x20));
    c.lq(S2, frame.wrapping_add(0x10));
    let ra = c.ld(frame);
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(SECTION_ALLOC_FRAME));
    c.pc = ra as u32;
}

/// TAKE stage (`0x003a792c`): commit the found block's used word and return its data pointer.
fn alloc_take(c: &mut Cpu, this: u32, block: u32, used: u32, pad: u32, plus_size: u32) -> u32 {
    let data = rd32(c, block);
    let new_used = used.wrapping_add(plus_size);
    wr(c, block.wrapping_add(BLOCK_USED), new_used);
    let data_plus_used = data.wrapping_add(used);
    alloc_finish(c, this, data_plus_used, pad)
}

/// SCAN loop from `0x003a7978`: walk the block list from the current block (skipping the block
/// the entry fit already tried and failed on), taking the first fit or appending a new block.
fn alloc_scan_loop(
    c: &mut Cpu,
    this_full: u64,
    size_full: u64,
    flags_full: u64,
    align: u32,
    first: u32,
) -> R<u64> {
    let this = this_full as u32;
    let size = size_full as u32;
    loop {
        let cur64 = rd(c, this.wrapping_add(ALLOC_CUR));
        c.g[A3][0] = cur64;
        c.g[T2][0] = cur64;
        let block = cur64 as u32;
        if c.g[A3][0] != sx(first) {
            let used64 = rd(c, block.wrapping_add(BLOCK_USED));
            c.g[T0][0] = used64;
            c.g[T1][0] = 0;
            let (fits, pad, plus_size) = alloc_fits(c, block, used64 as u32, align, size);
            c.g[T1][0] = sx(pad);
            c.g[V1][0] = sx(plus_size);
            c.g[V0][0] = fits as u64;
            if fits {
                if event_due(c) {
                    c.g[S0][0] = this_full;
                    c.g[S1][0] = size_full;
                    c.g[S2][0] = flags_full;
                    c.g[A2][0] = sx(align);
                    c.g[A3][0] = sx(block);
                    c.g[T0][0] = used64;
                    c.g[T1][0] = sx(pad);
                    c.g[V1][0] = sx(plus_size);
                    c.g[T4][0] = 0;
                    if back_edge_unwinds(c, SECTION_ALLOC_TAKE) {
                        return Err(Unwound);
                    }
                }
                let ptr = alloc_take(c, this, block, used64 as u32, pad, plus_size);
                return Ok(sx(ptr));
            }
        }
        let next = rd32(c, block.wrapping_add(BLOCK_NEXT));
        c.sw(this.wrapping_add(ALLOC_CUR), sx(next));
        if next == 0 {
            let ptr = alloc_new_tail(c, this, size)?;
            return Ok(sx(ptr));
        }
        if event_due(c) {
            c.g[S0][0] = this_full;
            c.g[S1][0] = size_full;
            c.g[S2][0] = flags_full;
            c.g[T3][0] = sx(first);
            c.g[A2][0] = sx(align);
            c.g[T4][0] = 0;
            if back_edge_unwinds(c, SECTION_ALLOC_SCAN) {
                return Err(Unwound);
            }
        }
    }
}

/// `void* SectionAllocator_Alloc(SectionAllocator* this, int size, u32 flags)` (0x003a7878):
/// `size` bytes aligned to `4 << (flags >> 24 & 15)`, from the current block, else the first
/// other block with room, else a new block (unaligned at its start). Resumable at its two loop
/// back edges (`0x003a792c` take, `0x003a7978` scan), keeping the old `0x40`-byte frame for the
/// callee-saved registers and `ra` across a back-edge event unwind.
pub fn section_allocator_alloc(
    c: &mut Cpu,
    this_full: u64,
    size_full: u64,
    flags_full: u64,
) -> R<u64> {
    let frame = open_alloc_frame(c);
    c.g[S0][0] = this_full;
    c.g[S1][0] = size_full;
    c.g[S2][0] = flags_full;
    let this = this_full as u32;
    let size = size_full as u32;
    let flags = flags_full as u32;

    if rd(c, this.wrapping_add(ALLOC_COUNT)) == 0 {
        let _ = alloc_new_block(c, this)?;
    }
    let first64 = rd(c, this.wrapping_add(ALLOC_CUR));
    let first = first64 as u32;
    c.g[T3][0] = first64;
    let align = 4u32.wrapping_shl((flags >> 24) & 0xf);
    c.g[A2][0] = sx(align);
    let used64 = rd(c, first.wrapping_add(BLOCK_USED));
    c.g[A3][0] = used64;
    c.g[T1][0] = 0;
    let (fits, pad, plus_size) = alloc_fits(c, first, used64 as u32, align, size);
    c.g[T1][0] = sx(pad);
    c.g[V1][0] = sx(plus_size);
    c.g[V0][0] = fits as u64;
    if fits {
        let data = rd32(c, first);
        let new_used = (used64 as u32).wrapping_add(plus_size);
        wr(c, first.wrapping_add(BLOCK_USED), new_used);
        let ptr = alloc_finish(c, this, data.wrapping_add(used64 as u32), pad);
        finish_alloc_frame(c, frame);
        return Ok(sx(ptr));
    }
    let count_now = rd(c, this.wrapping_add(ALLOC_COUNT));
    if count_now < 2 {
        let ptr = alloc_new_tail(c, this, size)?;
        finish_alloc_frame(c, frame);
        return Ok(sx(ptr));
    }
    let head = rd32(c, this.wrapping_add(ALLOC_HEAD));
    c.sw(this.wrapping_add(ALLOC_CUR), sx(head));
    if head == 0 {
        let ptr = alloc_new_tail(c, this, size)?;
        finish_alloc_frame(c, frame);
        return Ok(sx(ptr));
    }
    c.g[T4][0] = 0;
    let ret = alloc_scan_loop(c, this_full, size_full, flags_full, align, first)?;
    finish_alloc_frame(c, frame);
    Ok(ret)
}

/// Resume `SectionAllocator_Alloc` at the TAKE head `0x003a792c`: the frame and compatibility
/// registers were left by the back-edge spill.
fn section_allocator_alloc_take_resume(c: &mut Cpu) -> R<u64> {
    let frame = c.g[SP][0] as u32;
    let this = c.g[S0][0] as u32;
    let block = c.g[A3][0] as u32;
    let used = c.g[T0][0] as u32;
    let pad = c.g[T1][0] as u32;
    let plus_size = c.g[V1][0] as u32;
    let ptr = alloc_take(c, this, block, used, pad, plus_size);
    finish_alloc_frame(c, frame);
    Ok(sx(ptr))
}

/// Resume `SectionAllocator_Alloc` at the SCAN head `0x003a7978`: read the compatibility loop
/// state and continue the block scan.
fn section_allocator_alloc_scan_resume(c: &mut Cpu) -> R<u64> {
    let frame = c.g[SP][0] as u32;
    let this_full = c.g[S0][0];
    let size_full = c.g[S1][0];
    let flags_full = c.g[S2][0];
    let align = c.g[A2][0] as u32;
    let first = c.g[T3][0] as u32;
    let ret = alloc_scan_loop(c, this_full, size_full, flags_full, align, first)?;
    finish_alloc_frame(c, frame);
    Ok(ret)
}

fn a_section_allocator_alloc(c: &mut Cpu) {
    match c.pc {
        SECTION_ALLOC_ENTRY => {
            let this = arg64(c, 0);
            let size = arg64(c, 1);
            let flags = arg64(c, 2);
            if let Ok(v) = section_allocator_alloc(c, this, size, flags) {
                c.g[V0][0] = v;
            }
        }
        SECTION_ALLOC_TAKE => {
            if let Ok(v) = section_allocator_alloc_take_resume(c) {
                c.g[V0][0] = v;
            }
        }
        SECTION_ALLOC_SCAN => {
            if let Ok(v) = section_allocator_alloc_scan_resume(c) {
                c.g[V0][0] = v;
            }
        }
        pc => c.jump_out(pc, SECTION_ALLOC_ENTRY, SECTION_ALLOC_END),
    }
}

// --- cWorldCache_Free (0x003a7e98). -----------------------------------------------------------

/// `void cWorldCache_Free(cWorldCache* self)` (0x003a7e98): frees the world cache: releases
/// all hulls, deletes the chunk resolver (`+0x3e8`, virtual destructor slot 1 with flag 3) and
/// the shared table (`+4`), deactivates every loaded section and frees the section table
/// (`+8`), the data header (`+0`) and the world memory manager (`+0xc`).
pub fn world_cache_free(c: &mut Cpu, self_low: u32) -> R<()> {
    let this = self_low;
    gcall(c, WORLD_CACHE_RELEASE_ALL_HULLS, [this])?;
    let chunk = rd32(c, this.wrapping_add(CACHE_RESOLVER));
    if chunk != 0 {
        let _ = gvcall(c, chunk, 8, 1, &[3])?;
    }
    let shared = rd32(c, this.wrapping_add(CACHE_SHARED));
    if shared != 0 {
        gcall(c, SECTION_TABLE_DTOR, [shared, 3])?;
    }
    let table = rd32(c, this.wrapping_add(CACHE_SECTIONS));
    if table != 0 {
        let hdr = rd32(c, this.wrapping_add(CACHE_HEADER));
        let count = rd(c, hdr.wrapping_add(HDR_SECTS));
        if count != 0 {
            let mut i: u32 = 0;
            loop {
                let unloaded = gcall(
                    c,
                    WORLD_CACHE_STREAMER_IS_SECTION_UNLOADED,
                    [this.wrapping_add(0x10), i],
                )?;
                if unloaded == 0 {
                    gcall(c, WORLD_CACHE_FREE_SECTION_TABLE, [this, i])?;
                }
                i = i.wrapping_add(1);
                let hdr = rd32(c, this.wrapping_add(CACHE_HEADER));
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
        let table2 = rd32(c, this.wrapping_add(CACHE_SECTIONS));
        if table2 != 0 {
            gcall(c, CMEM_MAN_FREE, [table2])?;
        }
    }
    let hdr = rd(c, this.wrapping_add(CACHE_HEADER));
    if hdr != 0 {
        gcall(c, CMEM_MAN_FREE, [hdr as u32])?;
    }
    let memman = rd(c, this.wrapping_add(CACHE_MEMMAN));
    if memman != 0 {
        gcall(c, WORLD_MEMMAN_DTOR, [memman as u32, 3])?;
    }
    Ok(())
}

fn a_world_cache_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_cache_free(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- cWorldCache_ReleaseAllHulls (0x003a8330). -------------------------------------------------

/// `void cWorldCache_ReleaseAllHulls(cWorldCache* self)` (0x003a8330): for every hull slot
/// (count at `+0x3ec`, 0x18 bytes from `+0x3f0`) release what its state holds (state 2 cancels
/// the stream first; states 2..4 free the page) and clear the slot's six words.
pub fn c_world_cache_release_all_hulls(c: &mut Cpu, self_low: u32) -> R<()> {
    let this = self_low;
    let initial = rd(c, this.wrapping_add(CACHE_HULL_COUNT));
    if initial != 0 {
        let mut i: u32 = 0;
        loop {
            let slot = this
                .wrapping_add(CACHE_HULLS)
                .wrapping_add(i.wrapping_mul(CACHE_HULL_STRIDE));
            let state = rd(c, slot.wrapping_add(HULL_STATE));
            if state < 5 {
                match state as u32 {
                    2 => {
                        gcall(c, STREAM_MAN_CANCEL, [this.wrapping_add(0x300), i])?;
                        c.sw(slot, 4);
                        gcall(c, WORLD_CACHE_FREE_HULL_PAGE, [this, i])?;
                    }
                    3 | 4 => {
                        c.sw(slot, 4);
                        gcall(c, WORLD_CACHE_FREE_HULL_PAGE, [this, i])?;
                    }
                    _ => {}
                }
            }
            let rec = this.wrapping_add(i.wrapping_mul(CACHE_HULL_STRIDE));
            c.sw(slot, 0);
            c.sw(rec.wrapping_add(0x3f8), 0);
            c.sw(rec.wrapping_add(0x3f4), 0);
            c.sw(rec.wrapping_add(0x400), 0);
            c.sw(rec.wrapping_add(0x404), 0);
            c.sw(rec.wrapping_add(0x3fc), 0);
            i = i.wrapping_add(1);
            let count = rd(c, this.wrapping_add(CACHE_HULL_COUNT));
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
    let ra = c.g[RA][0];
    let r = c_world_cache_release_all_hulls(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- cWorldCache_FlushHullPages (0x003a88a8). --------------------------------------------------

/// `void cWorldCache_FlushHullPages(cWorldCache* self)` (0x003a88a8): walk the
/// `+0x3ec` hull slots (0x18 bytes from `+0x3f0`) and free (`FreeHullPage`) or retire (state 4)
/// the ones whose state and age say so; `now` is `*(*(gp + 0x2a74) + 0x1c)`.
pub fn c_world_cache_flush_hull_pages(c: &mut Cpu, self_low: u32, gp: u32) -> R<()> {
    let this = self_low;
    let app = rd(c, gp.wrapping_add(APP_INSTANCE_GP));
    let now = rd(c, (app as u32).wrapping_add(APP_FRAME_COUNT));
    let initial = rd(c, this.wrapping_add(CACHE_HULL_COUNT));
    if initial != 0 {
        let mut i: u32 = 0;
        loop {
            let slot = this
                .wrapping_add(CACHE_HULLS)
                .wrapping_add(i.wrapping_mul(CACHE_HULL_STRIDE));
            let state = rd(c, slot);
            if state != 0 {
                let pinned = rd(c, slot.wrapping_add(HULL_PINNED));
                let expired = if pinned == 0 {
                    let age = rd(c, slot.wrapping_add(HULL_AGE));
                    (age as i64) < (now as i64)
                } else {
                    false
                };
                match state {
                    1 => {
                        if expired {
                            c.sw(slot, 0);
                        }
                    }
                    2 => {}
                    3 => {
                        if expired {
                            c.sw(slot, 4);
                            gcall(c, WORLD_CACHE_FREE_HULL_PAGE, [this, i])?;
                            c.sw(slot, 0);
                        }
                    }
                    4 => {
                        gcall(c, WORLD_CACHE_FREE_HULL_PAGE, [this, i])?;
                        c.sw(slot, 0);
                    }
                    _ => {}
                }
            }
            i = i.wrapping_add(1);
            let count = rd(c, this.wrapping_add(CACHE_HULL_COUNT));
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
    let sects = hdr.wrapping_add(0x50);
    c.sw(this.wrapping_add(VIEW_ID), sx(id));
    c.sw(this.wrapping_add(VIEW_HDR), sx(hdr));
    c.sw(this.wrapping_add(VIEW_SECTS), sx(sects));
    let nsect = rd32(c, hdr.wrapping_add(HDR_SECTS));
    let nodes_raw = sects
        .wrapping_add(nsect.wrapping_mul(SECT_STRIDE))
        .wrapping_add(0xf);
    let nodes = nodes_raw & !0xfu32;
    c.sw(this.wrapping_add(VIEW_NODES), sx(nodes));
    let nnodes = rd32(c, hdr.wrapping_add(HDR_NODES));
    let leaves = nodes.wrapping_add(nnodes.wrapping_mul(NODE_STRIDE));
    c.sw(this.wrapping_add(VIEW_LEAVES), sx(leaves));

    if rd(c, hdr.wrapping_add(HDR_SECTS)) != 0 {
        let mut i: u32 = 0;
        loop {
            let sects_base = rd32(c, this.wrapping_add(VIEW_SECTS));
            let sec = sects_base.wrapping_add(i.wrapping_mul(SECT_STRIDE));
            let idx = rd32(c, sec.wrapping_add(SECT_NODE));
            let nodes_base = rd32(c, this.wrapping_add(VIEW_NODES));
            let node_ptr = nodes_base.wrapping_add(idx.wrapping_mul(NODE_STRIDE));
            c.sw(sec.wrapping_add(SECT_NODE), sx(node_ptr));
            let pair_a = this
                .wrapping_add(VIEW_PAIRS)
                .wrapping_add(i.wrapping_mul(8));
            c.sw(pair_a, 0);
            c.sw(pair_a.wrapping_add(4), 0);
            i = i.wrapping_add(1);
            let h = rd32(c, this.wrapping_add(VIEW_HDR));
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

    let hdr_now = rd32(c, this.wrapping_add(VIEW_HDR));
    let node_count = rd(c, hdr_now.wrapping_add(HDR_NODES));
    if node_count != 0 {
        let mut i: u32 = 0;
        loop {
            let off = i.wrapping_mul(NODE_STRIDE);
            // left
            let nodes_base = rd32(c, this.wrapping_add(VIEW_NODES));
            let node = nodes_base.wrapping_add(off);
            let left = rd(c, node.wrapping_add(NODE_LEFT));
            if (left as i64) < 0 {
                c.sw(node.wrapping_add(NODE_LEFT), 0);
            } else {
                let ptr = nodes_base.wrapping_add((left as u32).wrapping_mul(NODE_STRIDE));
                c.sw(node.wrapping_add(NODE_LEFT), sx(ptr));
            }
            // right
            let nodes_base = rd32(c, this.wrapping_add(VIEW_NODES));
            let node = nodes_base.wrapping_add(off);
            let right = rd(c, node.wrapping_add(NODE_RIGHT));
            if (right as i64) < 0 {
                c.sw(node.wrapping_add(NODE_RIGHT), 0);
            } else {
                let ptr = nodes_base.wrapping_add((right as u32).wrapping_mul(NODE_STRIDE));
                c.sw(node.wrapping_add(NODE_RIGHT), sx(ptr));
            }
            // leaf
            let nodes_base = rd32(c, this.wrapping_add(VIEW_NODES));
            let node = nodes_base.wrapping_add(off);
            let leaf = rd(c, node.wrapping_add(NODE_LEAF));
            if (leaf as i64) < 0 {
                c.sw(node.wrapping_add(NODE_LEAF), 0);
            } else {
                let leaves_base = rd32(c, this.wrapping_add(VIEW_LEAVES));
                let ptr = leaves_base.wrapping_add((leaf as u32).wrapping_mul(LEAF_STRIDE));
                c.sw(node.wrapping_add(NODE_LEAF), sx(ptr));
            }
            i = i.wrapping_add(1);
            let h = rd32(c, this.wrapping_add(VIEW_HDR));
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

    let sects_base = rd32(c, this.wrapping_add(VIEW_SECTS));
    let root = rd32(c, sects_base.wrapping_add(SECT_NODE));
    let q_min = c.bus.read128(root);
    c.bus.write128(this.wrapping_add(VIEW_MIN), q_min);
    let root2 = rd32(c, sects_base.wrapping_add(SECT_NODE));
    let q_max = c.bus.read128(root2.wrapping_add(0x10));
    c.bus.write128(this.wrapping_add(VIEW_MAX), q_max);
    1
}

fn a_cworld_cache_streamer_attach_sdb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = cworld_cache_streamer_attach_sdb(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

// --- cWorldCache_ctor (0x003a7dd0). -----------------------------------------------------------

/// `cWorldCache* cWorldCache_ctor(this)` (0x003a7dd0): construct the streamer view at `+0x10`
/// (`cWorldCache_StreamerCtor`) and the stream manager at `+0x300` (`cStreamMan_ctor`), clear
/// `+0`, `+4`, `+8`, `+0xc`, `+0x3e8` and `+0x3ec`, and store
/// `cvt.w.s(cvt.s.w(*(int*)(app + 0x10)) * *(float*)(gp - 0x23c4))` at `+0x1bf0`; returns the
/// whole incoming `this`.
pub fn world_cache_ctor(c: &mut Cpu, self_full: u64, gp: u32) -> R<u64> {
    let this = self_full as u32;
    gcall(c, WORLD_CACHE_STREAMER_CTOR, [this.wrapping_add(0x10)])?;
    gcall(c, STREAM_MAN_CTOR, [this.wrapping_add(0x300)])?;
    let app = rd(c, gp.wrapping_add(APP_INSTANCE_GP));
    c.sw(this, 0);
    c.sw(this.wrapping_add(0x3ec), 0);
    c.sw(this.wrapping_add(0x3e8), 0);
    c.sw(this.wrapping_add(0xc), 0);
    c.sw(this.wrapping_add(0x4), 0);
    c.sw(this.wrapping_add(0x8), 0);
    let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_CTOR_SCALE)));
    let count = c.bus.read32((app as u32).wrapping_add(APP_TICK_RATE));
    let stored = (FpuF32::from_i32(count as i32) * scale).to_i32() as u32;
    c.sw(this.wrapping_add(CACHE_DISTANCE), stored as u64);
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
    let ra = c.g[RA][0];
    let self_full = arg64(c, 0);
    let r = cworld_cache_streamer_ctor(c, self_full);
    done_u64(c, ra, r);
}

// --- SectionAllocator_FreeAll (0x003a7818). ---------------------------------------------------

/// `void SectionAllocator_FreeAll(SectionAllocator* self)` (0x003a7818): walk the block list
/// from `+0xc`, returning each block to the pool (`WorldBlockPool_FreeBlock`) and decrementing
/// the block count until the link is null.
pub fn section_allocator_free_all(c: &mut Cpu, self_low: u32) -> R<()> {
    let this = self_low;
    if rd(c, this.wrapping_add(ALLOC_HEAD)) == 0 {
        return Ok(());
    }
    loop {
        let block64 = rd(c, this.wrapping_add(ALLOC_HEAD));
        let block = block64 as u32;
        let pool = rd32(c, this);
        let next = rd(c, block.wrapping_add(BLOCK_NEXT));
        gcall(c, WORLD_BLOCK_POOL_FREE_BLOCK, [pool, block])?;
        c.sw(this.wrapping_add(ALLOC_HEAD), next);
        let count = rd32(c, this.wrapping_add(ALLOC_COUNT));
        c.sw(this.wrapping_add(ALLOC_COUNT), sx(count.wrapping_sub(1)));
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
    let ra = c.g[RA][0];
    let r = section_allocator_free_all(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- cWorldCache_FreeSectionTable (0x003a8230). -----------------------------------------------

/// `void cWorldCache_FreeSectionTable(cWorldCache* self, int index)` (0x003a8230): frees the
/// section allocator of the cache (`+0xc`, forwarding the whole incoming `index`), then the
/// section table at slot `index` of the cache's table (`+8`, 4 bytes per slot, `index << 2`),
/// if there is one, and clears the word that slot points at. Leaves the slot address in `v0`.
pub fn world_cache_free_section_table(c: &mut Cpu, self_low: u32, index_full: u64) -> R<u32> {
    let this = self_low;
    let allocator = rd(c, this.wrapping_add(CACHE_MEMMAN));
    call_full(
        c,
        WORLD_MEMMAN_FREE_SECTION_ALLOCATOR,
        [allocator, index_full, 0, 0, 0, 0, 0, 0],
    )?;
    let off = (index_full as u32).wrapping_shl(2);
    let table = rd(c, this.wrapping_add(CACHE_SECTIONS));
    let slot = (table as u32).wrapping_add(off);
    let entry = rd(c, slot);
    if entry != 0 {
        call_full(c, SECTION_TABLE_DTOR, [entry, 3, 0, 0, 0, 0, 0, 0])?;
    }
    let table2 = rd(c, this.wrapping_add(CACHE_SECTIONS));
    let slot2 = (table2 as u32).wrapping_add(off);
    c.sw(slot2, 0);
    Ok(slot2)
}

fn a_world_cache_free_section_table_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_cache_free_section_table(c, arg(c, 0), arg64(c, 1));
    done_word(c, ra, r);
}

// --- cWorldCache_EvictLowestPriorityHull (0x003a89c8). ----------------------------------------

/// `void cWorldCache_EvictLowestPriorityHull(cWorldCache* self, int)` (0x003a89c8): scan the
/// `+0x3ec` hull slots. A candidate has state 3 or 4 and pinned word 0; the lowest priority
/// (`+0xc`, strictly below 1.0) wins. The winner is marked state 4, freed through
/// `cWorldCache_FreeHullPage(self, best)`, and its state cleared.
pub fn cworld_cache_evict_lowest_priority_hull(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let count = rd(c, this.wrapping_add(CACHE_HULL_COUNT));
    let mut best: i64 = -1;
    let mut best_pri = FpuF32::ONE;
    if count != 0 {
        let mut i: u32 = 0;
        loop {
            let slot = this
                .wrapping_add(CACHE_HULLS)
                .wrapping_add(i.wrapping_mul(CACHE_HULL_STRIDE));
            let state = rd(c, slot);
            if state != 0 {
                let signed = state as i64;
                if signed > 0 && signed >= 3 && signed < 5 {
                    let pinned = rd(c, slot.wrapping_add(HULL_PINNED));
                    if pinned == 0 {
                        let pri = FpuF32(c.bus.read32(slot.wrapping_add(CACHE_PRIORITY)));
                        if pri.lt(best_pri) {
                            best_pri = pri;
                            best = i as i64;
                        }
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
        let slot = this
            .wrapping_add(CACHE_HULLS)
            .wrapping_add(b.wrapping_mul(CACHE_HULL_STRIDE));
        c.sw(slot, 4);
        let _ = call_full(
            c,
            WORLD_CACHE_FREE_HULL_PAGE,
            [self_full, sx(b), 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(slot, 0);
    }
    Ok(())
}

fn a_cworld_cache_evict_lowest_priority_hull(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cworld_cache_evict_lowest_priority_hull(c, arg64(c, 0));
    done_void(c, ra, r);
}

// --- cWorldCache_StreamerDtorStub (0x003a9180). -----------------------------------------------

/// `void cWorldCache_StreamerDtorStub(void*)` (0x003a9180): an empty stub (returns to `ra` and
/// leaves every register as it was).
pub fn cworld_cache_streamer_dtor_stub(_c: &mut Cpu) -> R<()> {
    Ok(())
}

fn a_cworld_cache_streamer_dtor_stub(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cworld_cache_streamer_dtor_stub(c);
    done_void(c, ra, r);
}

// --- Adapters table. --------------------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_7878,
        a_section_allocator_alloc,
        "SectionAllocator_Alloc",
    ),
    (0x003a_7e98, a_world_cache_free, "cWorldCache_Free"),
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, put_words, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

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
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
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
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7768),
                fake_alloc_block,
                prev_cell(fake_alloc_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7790),
                fake_free_block,
                prev_cell(fake_free_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A6D50),
                fake_streamman_ctor,
                prev_cell(fake_streamman_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7010),
                fake_streamman_cancel,
                prev_cell(fake_streamman_cancel),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7AA8),
                fake_world_memman_dtor,
                prev_cell(fake_world_memman_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7B98),
                fake_memman_free_section_allocator,
                prev_cell(fake_memman_free_section_allocator),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A7D80),
                fake_section_table_dtor,
                prev_cell(fake_section_table_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8230),
                fake_free_section_table,
                prev_cell(fake_free_section_table),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8330),
                fake_release_all_hulls,
                prev_cell(fake_release_all_hulls),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8528),
                fake_free_hull_page,
                prev_cell(fake_free_hull_page),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A8F80),
                fake_streamer_ctor,
                prev_cell(fake_streamer_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A9188),
                fake_streamer_reset,
                prev_cell(fake_streamer_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A9890),
                fake_streamer_is_section_unloaded,
                prev_cell(fake_streamer_is_section_unloaded),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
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
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                if c.pc == c.g[RA][0] as u32 {
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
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

    pair_result!(
        old_alloc,
        new_alloc,
        ssx3_ee::s13::f_003a7878__generated,
        a_section_allocator_alloc
    );

    #[test]
    fn section_allocator_alloc_boundary() {
        fakes::boundary(old_alloc, new_alloc, 192, &|c, seed| {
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

    pair_void!(
        old_free,
        new_free,
        ssx3_ee::s13::f_003a7e98__generated,
        a_world_cache_free
    );

    #[test]
    fn world_cache_free_boundary() {
        fakes::boundary(old_free, new_free, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE);
            fill(c, &mut r, SELF, 0x400 / 4);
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
        });
    }

    // --- 4. cWorldCache_ReleaseAllHulls (0x003a8330). -----------------------------------------

    // Branches reached: count 0 and 1..3; state 0/1 (no action), state 2 (cancel, mark 4, free),
    // states 3/4 (mark 4, free), state 5/0xffffffff (out of range, no action); all six slot
    // words cleared; callee unwind in Cancel and FreeHullPage. Event back-edge check not
    // reached (events off).

    pair_void!(
        old_release,
        new_release,
        ssx3_ee::s13::f_003a8330__generated,
        a_c_world_cache_release_all_hulls
    );

    #[test]
    fn c_world_cache_release_all_hulls_boundary() {
        fakes::boundary(old_release, new_release, 64, &|c, seed| {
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
                let slot = SELF + CACHE_HULLS + i * CACHE_HULL_STRIDE;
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
        });
    }

    // --- 5. cWorldCache_FlushHullPages (0x003a88a8). ------------------------------------------

    // Branches reached: count 0; state 0/5/0xffffffff (skip); state 1 expired -> 0 and not
    // expired -> unchanged; state 2 (unchanged); state 3 expired -> mark 4, free, clear and not
    // expired -> unchanged; state 4 free and clear; pinned word nonzero suppresses expiry;
    // signed age/now comparison; callee unwind in FreeHullPage. Event back-edge check not
    // reached (events off).

    pair_void!(
        old_flush,
        new_flush,
        ssx3_ee::s13::f_003a88a8__generated,
        a_c_world_cache_flush_hull_pages_2
    );

    #[test]
    fn c_world_cache_flush_hull_pages_boundary() {
        fakes::boundary(old_flush, new_flush, 280, &|c, seed| {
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
                let slot = SELF + CACHE_HULLS + i * CACHE_HULL_STRIDE;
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
        });
    }

    // --- 6. cWorldCache_StreamerAttachSdb (0x003a9000). ---------------------------------------

    // Branches reached: section count 0..3, node count 0..3; non-16-aligned layout; section node
    // index -> pointer; per-section pair words cleared; left/right/leaf index negative -> 0 or
    // non-negative -> table pointer; first section's root min/max copied; return 1. No guest
    // calls (boundary_mapped). Event back-edge checks not reached (events off).

    pair_result!(
        old_attach,
        new_attach,
        ssx3_ee::s13::f_003a9000__generated,
        a_cworld_cache_streamer_attach_sdb
    );

    #[test]
    fn cworld_cache_streamer_attach_sdb_boundary() {
        fakes::boundary_mapped(
            old_attach,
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
                    put32(c, sects + i * SECT_STRIDE + SECT_NODE, idx);
                }
                let nodes = (sects + nsect * SECT_STRIDE + 0xf) & !0xfu32;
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

    pair_result!(
        old_ctor,
        new_ctor,
        ssx3_ee::s13::f_003a7dd0__generated,
        a_oc436_cworld_cache_ctor
    );

    #[test]
    fn world_cache_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 80, &|c, seed| {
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
        });
    }

    // --- 8. cWorldCache_StreamerCtor (0x003a8f80). --------------------------------------------

    // Branches reached: StreamerReset receives the whole incoming `self` (non-canonical high
    // words included) and the function returns the whole incoming `self`; callee unwind at the
    // single call.

    pair_result!(
        old_streamer_ctor,
        new_streamer_ctor,
        ssx3_ee::s13::f_003a8f80__generated,
        a_cworld_cache_streamer_ctor
    );

    #[test]
    fn cworld_cache_streamer_ctor_boundary() {
        fakes::boundary(old_streamer_ctor, new_streamer_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_STREAMER_CTOR);
            let this = F + 0x1000;
            if seed % 8 == 7 {
                put32(c, CFG_UNWIND, 0);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 9. SectionAllocator_FreeAll (0x003a7818). --------------------------------------------

    // Branches reached: empty list; 1..3 block list; count word decremented through 0/negative
    // values; block link read before the free call; FreeBlock receives the pool and block;
    // callee unwind at call 0/1/2. Event back-edge check not reached (events off).

    pair_void!(
        old_free_all,
        new_free_all,
        ssx3_ee::s13::f_003a7818__generated,
        a_section_allocator_free_all
    );

    #[test]
    fn section_allocator_free_all_boundary() {
        fakes::boundary(old_free_all, new_free_all, 64, &|c, seed| {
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

    pair_result!(
        old_free_table,
        new_free_table,
        ssx3_ee::s13::f_003a8230__generated,
        a_world_cache_free_section_table_2
    );

    #[test]
    fn world_cache_free_section_table_boundary() {
        fakes::boundary(old_free_table, new_free_table, 96, &|c, seed| {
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
        });
    }

    // --- 11. cWorldCache_EvictLowestPriorityHull (0x003a89c8). --------------------------------

    // Branches reached: count 0; state 0/1/2/5/0xffffffff skipped; candidates state 3/4 with
    // pinned nonzero skipped; priority >= 1.0 skipped; strictly lower priority wins; ties keep
    // the earlier slot; best marked state 4, FreeHullPage called with whole incoming self and
    // sign-extended best index, state cleared; v0 0x18 when none; callee unwind at the free.

    pair_result!(
        old_evict,
        new_evict,
        ssx3_ee::s13::f_003a89c8__generated,
        a_cworld_cache_evict_lowest_priority_hull
    );

    #[test]
    fn cworld_cache_evict_lowest_priority_hull_boundary() {
        fakes::boundary(old_evict, new_evict, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_EVICT);
            fill(c, &mut r, SELF, 0x500 / 4);
            let states = [3u32, 4, 3, 4, 5, 0xffff_ffff, 0, 1, 2, 0x8000_0000];
            let prios = [0.0f32, -0.0, 0.5, 1.0, 1.5, -1.0, 0.25, 2.0];
            let count = seed % 5;
            put32(c, SELF + CACHE_HULL_COUNT, count);
            let s = seed as usize;
            for i in 0..5u32 {
                let slot = SELF + CACHE_HULLS + i * CACHE_HULL_STRIDE;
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
        });
    }

    // --- 12. cWorldCache_StreamerDtorStub (0x003a9180). ---------------------------------------

    // One path: returns to `ra` and leaves every register (v0 included) untouched. No guest
    // calls (boundary_mapped).

    pair_result!(
        old_dtor_stub,
        new_dtor_stub,
        ssx3_ee::s13::f_003a9180__generated,
        a_cworld_cache_streamer_dtor_stub
    );

    #[test]
    fn cworld_cache_streamer_dtor_stub_boundary() {
        fakes::boundary_mapped(
            old_dtor_stub,
            new_dtor_stub,
            32,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_DTOR_STUB);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
