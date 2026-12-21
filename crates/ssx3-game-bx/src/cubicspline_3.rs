//! `cubicspline_3` (bx): dlmalloc's `DLHeap_SysAlloc`, `DLHeap_Malloc` and `DLHeap_MoreCore`, the
//! spline init/free pair, the 32/512-byte pool allocators and the heap-table clear
//! (`docs/plans/single-loop.md`, cluster n29, list `list-n29-bx-cubicspline-3`).
//!
//! The dlmalloc state and heap structures stay in guest RAM at their real addresses and layouts
//! (fields reached through the named offsets below). Calls into code that is still register-level
//! stay `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included),
//! so the call logs match the generated bodies'. Requests and sizes are kept at their old widths
//! and sign extensions where the code compares or stores them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (including the
//! stack locals of `DLHeap_SysAlloc` and the 0xa0 frame of `DLHeap_Malloc`), event delivery at
//! `DLHeap_Malloc`'s loop back edges (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), and stale argument lanes for callees that ignore them.
//! Kernel services: none.
#![allow(unused_assignments)]

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DLHEAP_CONSOLIDATE: u32 = 0x0031_eee8;
const DLHEAP_MALLOC: u32 = 0x0031_e818;
const DLHEAP_MORE_CORE: u32 = 0x0031_ffd8;
const DLHEAP_FREE: u32 = 0x0031_ed60;
const DLHEAP_SYS_ALLOC: u32 = 0x0031_e2d8;
const DLHEAP_LARGE_BIN_INDEX: u32 = 0x0031_e1d8;
const DLHEAP_ERRNO: u32 = 0x0041_5fb8;
const MEM_POOL_ALLOC: u32 = 0x0031_9e48;
const CUBIC_SPLINE_ALLOC: u32 = 0x0031_d660;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const EA_MEM_SET: u32 = 0x003e_6448;

// --- Guest data, fields and constants. ---------------------------------------------------------

/// `MEMCLASS` table at 0x4d2438 (64 pointers; cleared to 0x100 bytes by `MEM_ClearHeapTable`).
const MEM_HEAP_TABLE: u32 = 0x004d_2438;
const MEM_HEAP_TABLE_SIZE: u64 = 0x100;

/// dlmalloc state (`malloc_state`) byte offsets.
const DLM_MAX_FAST: u32 = 0x0;
const DLM_TOP: u32 = 0x30;
const DLM_LAST_REMAINDER: u32 = 0x34;
const DLM_UNSORTED: u32 = 0x38;
const DLM_UNSORTED_FD: u32 = 0x40;
const DLM_UNSORTED_BK: u32 = 0x44;
const DLM_BINMAP: u32 = 0x338;
const DLM_TRIM_THRESHOLD: u32 = 0x344;
const DLM_TOP_PAD: u32 = 0x348;
const DLM_PAGESIZE: u32 = 0x35c;
const DLM_MORECORE_PROPERTIES: u32 = 0x360;
const DLM_MMAPPED_MEM: u32 = 0x364;
const DLM_SBRKED_MEM: u32 = 0x368;
const DLM_MAX_SBRKED_MEM: u32 = 0x36c;
const DLM_MAX_TOTAL_MEM: u32 = 0x374;

/// Chunk header offsets: size at +4, `fd` at +8, `bk` at +0xc.
const DLM_CHUNK_SIZE: u32 = 0x4;
const DLM_CHUNK_FD: u32 = 0x8;
const DLM_CHUNK_BK: u32 = 0xc;

/// `cCSICubicSpline`: flags word at +0 (bit 0 initialised, bits 1..2 allocated/solved), point
/// array pointer at +8.
const SPLINE_FLAGS: u32 = 0x0;
const SPLINE_DATA: u32 = 0x8;

/// Pool free-list heads inside their arenas.
const MEM_POOL32_FREE: u32 = 0x6000;
const MEM_POOL512_FREE: u32 = 0x20000;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[inline]
fn set_next_inuse(c: &mut Cpu, next: u64) {
    let at = (next as u32).wrapping_add(DLM_CHUNK_SIZE);
    let v = c.lw(at) | 1;
    c.sw(at, v);
}

// --- DLHeap_MoreCore (0x0031ffd8). -------------------------------------------------------------

/// `void* DLHeap_MoreCore(DLHeapList* list, long incr)` (0x31ffd8): dlmalloc's morecore hook. A
/// negative `incr` moves the list's current offset (+8) back by it and returns the new offset;
/// otherwise returns the old offset (storing `old + incr`), or -1 when no room is left
/// (`list+4 + list+0xc < old + incr`).
pub fn dlheap_more_core(c: &mut Cpu, list: u64, incr: u64) -> u64 {
    let base = list as u32;
    if (incr as i64) < 0 {
        let cur = base.wrapping_add(8);
        let old = c.lw(cur);
        let delta = sx(incr as u32);
        let v = sx((old as u32).wrapping_add(delta as u32));
        c.sw(cur, v);
        v
    } else {
        let old = c.lw(base.wrapping_add(8));
        let delta = sx(incr as u32);
        let limit_lo = c.lw(base.wrapping_add(4));
        let limit_len = c.lw(base.wrapping_add(0xc));
        let next = sx((old as u32).wrapping_add(delta as u32));
        let limit = sx((limit_lo as u32).wrapping_add(limit_len as u32));
        if limit < next {
            0xffff_ffff_ffff_ffff
        } else {
            c.sw(base.wrapping_add(8), next);
            old
        }
    }
}

// --- DLHeap_SysAlloc (0x0031e2d8). -------------------------------------------------------------

/// `void* DLHeap_SysAlloc(DLHeap* ms, size_t nb, malloc_state* av)` (0x31e2d8): dlmalloc's
/// `sYSMALLOc` without mmap. With fast chunks pending, consolidate and retry
/// `DLHeap_Malloc(nb - 15)`. Otherwise grow the heap through `DLHeap_MoreCore` (page-rounded
/// `nb + top_pad + 16`, less the old top when contiguous): extend the top chunk in place, or
/// (foreign or non-contiguous break) align the new space, fetch the correction with a second
/// MoreCore call, make it the new top and fence off and free the old top. Update the sbrk
/// statistics and split `nb` off the top; on failure `errno = ENOMEM` and return 0.
pub fn dlheap_sys_alloc(c: &mut Cpu, ms: u64, nb: u64, av: u64) -> R<u64> {
    const ALL_ONES: u64 = u64::MAX;
    let av32 = av as u32;
    // The old body spills nb to its frame with `sw` and reloads it with `lw`.
    let nb = sx(nb as u32);
    let pagemask = sx((c.lw(av32.wrapping_add(DLM_PAGESIZE)) as u32).wrapping_sub(1));
    if (c.lw(av32.wrapping_add(DLM_MAX_FAST)) & 2) != 0 {
        call_full(c, DLHEAP_CONSOLIDATE, [ms, av, 0, 0, 0, 0, 0, 0])?;
        return call_full(
            c,
            DLHEAP_MALLOC,
            [ms, sx((nb as u32).wrapping_sub(0xf)), 0, 0, 0, 0, 0, 0],
        );
    }

    let old_top = c.lw(av32.wrapping_add(DLM_TOP));
    let old_top32 = old_top as u32;
    let mut brk = ALL_ONES;
    let mut snd_brk = ALL_ONES;
    let old_top_word = c.lw(old_top32.wrapping_add(4));
    let old_size = old_top_word & 0xffff_ffff_ffff_fffc;
    let top_pad = c.lw(av32.wrapping_add(DLM_TOP_PAD));
    let properties = c.lw(av32.wrapping_add(DLM_MORECORE_PROPERTIES));
    let size0 = sx((nb as u32).wrapping_add(top_pad as u32));
    let mut size = {
        let v = sx((size0 as u32).wrapping_add(0x10));
        (v << 32) >> 32
    };
    let old_end = sx(old_top32.wrapping_add(old_size as u32));
    if (properties & 1) != 0 {
        size = size.wrapping_sub((old_size as u32) as u64);
    }
    let notmask = sx((!pagemask) as u32);
    let pagemask_z = (pagemask as u32) as u64;
    let notmask_z = (!pagemask) as u32 as u64;
    size = (size.wrapping_add(pagemask_z)) & notmask_z;
    if (size as i64) > 0 {
        brk = call_full(c, DLHEAP_MORE_CORE, [ms, size, 0, 0, 0, 0, 0, 0])?;
    }

    let result: u64 = 'split: {
        'fail: {
            if brk == snd_brk {
                break 'fail;
            }
            let size_local = sx(size as u32);
            'stats: {
                'foreign: {
                    let sbrked = c.lw(av32.wrapping_add(DLM_SBRKED_MEM));
                    let new_sbrked = sx((sbrked as u32).wrapping_add(size_local as u32));
                    let extends = brk == old_end;
                    c.sw(av32.wrapping_add(DLM_SBRKED_MEM), new_sbrked);
                    if !extends {
                        break 'foreign;
                    }
                    let v = size.wrapping_add((old_size as u32) as u64) | 1;
                    let v = sx(v as u32);
                    c.sw(old_top32.wrapping_add(DLM_CHUNK_SIZE), v);
                    break 'stats;
                }

                // Foreign or non-contiguous break: build a new top chunk.
                let mut correction: u64 = 0;
                let mut aligned_brk = brk;
                let props = c.lw(av32.wrapping_add(DLM_MORECORE_PROPERTIES));
                let mut contiguous = (props & 1) != 0;
                if contiguous {
                    if old_size != 0 && aligned_brk < old_end {
                        c.sw(
                            av32.wrapping_add(DLM_MORECORE_PROPERTIES),
                            props & 0xffff_ffff_ffff_fffe,
                        );
                    }
                    let props2 = c.lw(av32.wrapping_add(DLM_MORECORE_PROPERTIES));
                    contiguous = (props2 & 1) != 0;
                }
                if contiguous {
                    // Count the foreign gap.
                    let gap = sx((brk as u32).wrapping_sub(old_end as u32));
                    if old_size != 0 {
                        let s = c.lw(av32.wrapping_add(DLM_SBRKED_MEM));
                        let s = sx((s as u32).wrapping_add(gap as u32));
                        c.sw(av32.wrapping_add(DLM_SBRKED_MEM), s);
                    }
                    // Front misalignment.
                    let v0 = sx((brk as u32).wrapping_add(8));
                    let misalign = v0 & 0xf;
                    if misalign != 0 {
                        let corr = sx(16u32.wrapping_sub(misalign as u32));
                        correction = (corr as u32) as u64;
                        let c1 = sx(correction as u32);
                        aligned_brk = sx((brk as u32).wrapping_add(c1 as u32));
                    }
                    // correction += old_size + end page rounding; snd_brk = MoreCore(correction).
                    correction = correction.wrapping_add((old_size as u32) as u64);
                    let s5 = sx((brk as u32).wrapping_add(size_local as u32));
                    let t = sx(correction as u32);
                    let v1 = sx((s5 as u32).wrapping_add(t as u32));
                    let v0 = sx((v1 as u32).wrapping_add(pagemask as u32));
                    let v0 = sx(((v0 & notmask) as u32).wrapping_sub(v1 as u32));
                    correction = correction.wrapping_add((v0 as u32) as u64);
                    let snd = call_full(c, DLHEAP_MORE_CORE, [ms, correction, 0, 0, 0, 0, 0, 0])?;
                    snd_brk = snd;
                    if snd_brk == ALL_ONES {
                        let snd2 = call_full(c, DLHEAP_MORE_CORE, [ms, 0, 0, 0, 0, 0, 0, 0])?;
                        correction = 0;
                        snd_brk = snd2;
                    } else if snd_brk < brk {
                        let props3 = c.lw(av32.wrapping_add(DLM_MORECORE_PROPERTIES));
                        snd_brk = s5;
                        correction = 0;
                        c.sw(
                            av32.wrapping_add(DLM_MORECORE_PROPERTIES),
                            props3 & 0xffff_ffff_ffff_fffe,
                        );
                    }
                } else {
                    // Not contiguous: snd_brk = MoreCore(0).
                    let snd = call_full(c, DLHEAP_MORE_CORE, [ms, 0, 0, 0, 0, 0, 0, 0])?;
                    snd_brk = snd;
                    let sbrked = c.lw(av32.wrapping_add(DLM_SBRKED_MEM));
                    let v0 = sx((snd_brk as u32).wrapping_sub(brk as u32));
                    let v0 = sx((v0 as u32).wrapping_sub(size_local as u32));
                    let v1 = sx((sbrked as u32).wrapping_add(v0 as u32));
                    c.sw(av32.wrapping_add(DLM_SBRKED_MEM), v1);
                }

                let delta = sx((snd_brk as u32).wrapping_sub(aligned_brk as u32));
                if snd_brk == ALL_ONES {
                    break 'stats;
                }
                let v1 = delta.wrapping_add(correction) | 1;
                c.sw(av32.wrapping_add(DLM_TOP), aligned_brk);
                c.sw(
                    (aligned_brk as u32).wrapping_add(DLM_CHUNK_SIZE),
                    sx(v1 as u32),
                );
                let corr = sx(correction as u32);
                let sbrked = c.lw(av32.wrapping_add(DLM_SBRKED_MEM));
                let sbrked = sx((sbrked as u32).wrapping_add(corr as u32));
                c.sw(av32.wrapping_add(DLM_SBRKED_MEM), sbrked);
                if old_size == 0 {
                    break 'stats;
                }
                // Shrink the old top and fence it off with two size-5 words.
                let a0 = sx((old_size as u32).wrapping_sub(0xc));
                let shrunk = a0 & 0xffff_ffff_ffff_fff0;
                let v1 = shrunk | 1;
                let fence = sx(old_top32.wrapping_add(shrunk as u32));
                c.sw(old_top32.wrapping_add(DLM_CHUNK_SIZE), v1);
                c.sw((fence as u32).wrapping_add(8), 5);
                let small = shrunk < 0x10;
                c.sw((fence as u32).wrapping_add(4), 5);
                if !small {
                    let trim = c.lw(av32.wrapping_add(DLM_TRIM_THRESHOLD));
                    c.sw(av32.wrapping_add(DLM_TRIM_THRESHOLD), ALL_ONES);
                    call_full(
                        c,
                        DLHEAP_FREE,
                        [ms, sx(old_top32.wrapping_add(8)), 0, 0, 0, 0, 0, 0],
                    )?;
                    c.sw(av32.wrapping_add(DLM_TRIM_THRESHOLD), trim);
                }
            }
            // Statistics.
            let sbrked = c.lw(av32.wrapping_add(DLM_SBRKED_MEM));
            let max_sbrked = c.lw(av32.wrapping_add(DLM_MAX_SBRKED_MEM));
            if max_sbrked < sbrked {
                c.sw(av32.wrapping_add(DLM_MAX_SBRKED_MEM), sbrked);
            }
            let mmapped = c.lw(av32.wrapping_add(DLM_MMAPPED_MEM));
            let max_total = c.lw(av32.wrapping_add(DLM_MAX_TOTAL_MEM));
            let total = sx((sbrked as u32).wrapping_add(mmapped as u32));
            if max_total < total {
                c.sw(av32.wrapping_add(DLM_MAX_TOTAL_MEM), total);
            }
            // Split nb off the top if it is big enough.
            let top = c.lw(av32.wrapping_add(DLM_TOP));
            let top_size = c.lw((top as u32).wrapping_add(DLM_CHUNK_SIZE)) & 0xffff_ffff_ffff_fffc;
            let top_size = sx(top_size as u32);
            if top_size < sx((nb as u32).wrapping_add(0x10)) {
                break 'fail;
            }
            let rem = sx((top as u32).wrapping_add(nb as u32));
            c.sw(av32.wrapping_add(DLM_TOP), rem);
            c.sw((top as u32).wrapping_add(DLM_CHUNK_SIZE), nb | 1);
            let tail = sx((top_size as u32).wrapping_sub(nb as u32)) | 1;
            c.sw((rem as u32).wrapping_add(DLM_CHUNK_SIZE), tail);
            break 'split sx((top as u32).wrapping_add(8));
        }
        // errno = ENOMEM; return 0.
        let v0 = call_full(c, DLHEAP_ERRNO, [0, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(v0 as u32, 0xc);
        0
    };
    Ok(result)
}

// --- DLHeap_Malloc (0x0031e818). ---------------------------------------------------------------

/// `void* DLHeap_Malloc(DLHeap* heap, unsigned int bytes)` (0x31e818): dlmalloc 2.7's `malloc` on
/// the heap's state (`*heap`). Requests of 0xffffffe0 bytes or more set `ENOMEM` and return null.
/// The request is padded to a chunk size `nb` (at least 16). A heap that has never freed a chunk
/// (state word bit 0 clear) is served from the top chunk (a zero state word is initialised by
/// `DLHeap_Consolidate` first). Otherwise, in dlmalloc's order: the fast bin's first chunk; for
/// small sizes the small bin's last chunk; (large sizes consolidate pending fast chunks first);
/// then the unsorted chunks are taken one by one: the last remainder is split for a small request
/// when it is the only one, an exact fit is returned, and every other chunk is sorted into its
/// small or (size-ordered) large bin, setting its bin map bit. Large requests then take the
/// smallest fitting chunk of their own bin; then the bin map is scanned upwards for the first
/// non-empty bin (clearing bits of bins found empty), whose last chunk is split (a remainder of
/// 16 bytes or more goes to the unsorted bin and, for small requests, becomes the last remainder).
/// Last the top chunk is split, or `DLHeap_SysAlloc` grows the heap. Returns the chunk + 8.
pub fn dlheap_malloc(c: &mut Cpu, heap: u64, bytes: u64) -> R<u64> {
    const SIZE_MASK: u64 = 0xffff_ffff_ffff_fffc;
    let heap32 = heap as u32;
    let state = c.lw(heap32);
    let state32 = state as u32;
    if 0xffff_ffff_ffff_ffdfu64 < bytes {
        let v0 = call_full(c, DLHEAP_ERRNO, [0, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(v0 as u32, 0xc);
        return Ok(0);
    }
    // nb: bytes + 0x13 rounded down to 16, at least 16.
    let v1 = sx((bytes as u32).wrapping_add(0x13));
    let mut nb: u64 = 0x10;
    if !(v1 < 0x10u64) {
        nb = v1 & 0xffff_ffff_ffff_fff0;
    }
    let max_fast = c.lw(state32);
    let max_fast_lt_nb = max_fast < nb;
    let mut chunk: u64 = 0;
    let mut chunk_size: u64 = 0;
    let mut is_small = false;
    let mut unsorted_head: u64 = 0;
    let mut bin_index: u64 = 0;

    let top_chunk: u64 = 'use_top: {
        if (max_fast & 1) == 0 {
            // Nothing ever freed: straight to the top chunk.
            if max_fast == 0 {
                call_full(c, DLHEAP_CONSOLIDATE, [heap, state, 0, 0, 0, 0, 0, 0])?;
            }
            break 'use_top c.lw(state32.wrapping_add(DLM_TOP));
        }
        is_small = nb < 0x100;
        if !max_fast_lt_nb {
            // Fast bin (nb >> 3) - 2: pop its first chunk.
            let v0 = sx((nb as u32) >> 1);
            let v0 = sx((v0 as u32).wrapping_sub(4));
            let a0 = sx(state32.wrapping_add(v0 as u32));
            chunk = c.lw(a0 as u32);
            let ret = sx((chunk as u32).wrapping_add(8));
            if chunk != 0 {
                let next = c.lw((chunk as u32).wrapping_add(DLM_CHUNK_FD));
                c.sw(a0 as u32, next);
                return Ok(ret);
            }
        }
        let bin_off = sx((nb as u32).wrapping_add(0x38));
        if is_small {
            // Small bin nb >> 3: take its last chunk.
            let a2 = sx(state32.wrapping_add(bin_off as u32));
            chunk = c.lw((a2 as u32).wrapping_add(4));
            let t0 = sx((a2 as u32).wrapping_sub(8));
            bin_index = sx((nb as u32) >> 3);
            if chunk != t0 {
                let victim = chunk as u32;
                let a0 = sx(victim.wrapping_add(nb as u32));
                let a3 = c.lw(victim.wrapping_add(DLM_CHUNK_BK));
                let v1 = c.lw((a0 as u32).wrapping_add(DLM_CHUNK_SIZE)) | 1;
                let v0 = sx(victim.wrapping_add(8));
                c.sw((a0 as u32).wrapping_add(DLM_CHUNK_SIZE), v1);
                c.sw((a2 as u32).wrapping_add(4), a3);
                c.sw((a3 as u32).wrapping_add(DLM_CHUNK_FD), t0);
                return Ok(v0);
            }
        } else {
            // Large: its bin index; consolidate pending fast chunks.
            let idx = call_full(c, DLHEAP_LARGE_BIN_INDEX, [nb, 0, 0, 0, 0, 0, 0, 0])?;
            bin_index = idx;
            if (c.lw(state32) & 2) != 0 {
                call_full(c, DLHEAP_CONSOLIDATE, [heap, state, 0, 0, 0, 0, 0, 0])?;
            }
        }

        // Unsorted chunks, from the back; unsorted_head is the bin header.
        unsorted_head = sx(state32.wrapping_add(DLM_UNSORTED));
        chunk = c.lw(state32.wrapping_add(DLM_UNSORTED_BK));
        if chunk != unsorted_head {
            let mut loaded_size = c.lw((chunk as u32).wrapping_add(DLM_CHUNK_SIZE));
            loop {
                let a3 = c.lw((chunk as u32).wrapping_add(DLM_CHUNK_BK));
                chunk_size = loaded_size & SIZE_MASK;
                if is_small && a3 == unsorted_head {
                    let last_rem = c.lw(state32.wrapping_add(DLM_LAST_REMAINDER));
                    if chunk == last_rem {
                        let big_enough = sx((nb as u32).wrapping_add(0x10)) < chunk_size;
                        let a2 = sx((chunk as u32).wrapping_add(nb as u32));
                        if big_enough {
                            // Split the lone last remainder.
                            let rem = a2 as u32;
                            let t1 = sx((chunk_size as u32).wrapping_sub(nb as u32));
                            c.sw(state32.wrapping_add(DLM_LAST_REMAINDER), a2);
                            let a1 = nb | 1;
                            c.sw(state32.wrapping_add(DLM_UNSORTED_FD), a2);
                            let a0 = t1 | 1;
                            c.sw(state32.wrapping_add(DLM_UNSORTED_BK), a2);
                            let v1 = sx(rem.wrapping_add(t1 as u32));
                            c.sw(rem.wrapping_add(DLM_CHUNK_BK), a3);
                            let v0 = sx((chunk as u32).wrapping_add(8));
                            c.sw(rem.wrapping_add(DLM_CHUNK_FD), a3);
                            c.sw((chunk as u32).wrapping_add(DLM_CHUNK_SIZE), a1);
                            c.sw(rem.wrapping_add(DLM_CHUNK_SIZE), a0);
                            c.sw(v1 as u32, t1);
                            return Ok(v0);
                        }
                    }
                }
                c.sw(state32.wrapping_add(DLM_UNSORTED_BK), a3);
                let exact = chunk_size == nb;
                c.sw((a3 as u32).wrapping_add(DLM_CHUNK_FD), unsorted_head);
                if exact {
                    let a0 = sx((chunk as u32).wrapping_add(nb as u32));
                    let v0 = sx((chunk as u32).wrapping_add(8));
                    set_next_inuse(c, a0);
                    return Ok(v0);
                }
                // Sort the chunk into its bin: a1 = index, a3 = bck, a2 = fwd.
                let small_bin = chunk_size < 0x100;
                let mut a1 = sx((chunk_size as u32) >> 3);
                let mut a2: u64;
                let mut a3p: u64;
                let t0: u64;
                if small_bin {
                    t0 = sx(state32.wrapping_add(DLM_BINMAP));
                    let v0 = sx((a1 as u32) << 3);
                    let v0 = sx((v0 as u32).wrapping_add(0x38));
                    let v0 = sx(state32.wrapping_add(v0 as u32));
                    a2 = c.lw(v0 as u32);
                    a3p = sx((v0 as u32).wrapping_sub(8));
                } else {
                    let idx =
                        call_full(c, DLHEAP_LARGE_BIN_INDEX, [chunk_size, 0, 0, 0, 0, 0, 0, 0])?;
                    a1 = idx;
                    let v0 = sx((a1 as u32) << 3);
                    let v0 = sx((v0 as u32).wrapping_add(0x38));
                    let a0 = sx(state32.wrapping_add(v0 as u32));
                    a2 = c.lw(a0 as u32);
                    a3p = sx((a0 as u32).wrapping_sub(8));
                    t0 = sx(state32.wrapping_add(DLM_BINMAP));
                    if a2 != a3p {
                        let v1 = c.lw((a3p as u32).wrapping_add(DLM_CHUNK_BK));
                        let v0 = c.lw((v1 as u32).wrapping_add(DLM_CHUNK_SIZE));
                        if chunk_size < v0 {
                            a2 = a3p;
                            a3p = c.lw((a0 as u32).wrapping_add(4));
                        } else {
                            let v0 = c.lw((a2 as u32).wrapping_add(DLM_CHUNK_SIZE));
                            let cs1 = chunk_size | 1;
                            if cs1 < v0 {
                                a2 = c.lw((a2 as u32).wrapping_add(DLM_CHUNK_FD));
                                loop {
                                    let v = c.lw((a2 as u32).wrapping_add(DLM_CHUNK_SIZE));
                                    if !(cs1 < v) {
                                        break;
                                    }
                                    a2 = c.lw((a2 as u32).wrapping_add(DLM_CHUNK_FD));
                                }
                                a3p = c.lw((a2 as u32).wrapping_add(DLM_CHUNK_BK));
                            } else {
                                a3p = c.lw((a2 as u32).wrapping_add(DLM_CHUNK_BK));
                            }
                        }
                    }
                }
                // Mark the bin in the map and link the chunk in.
                let a0 = sx((((a1 as u32) as i32) >> 5) as u32);
                let a0_addr = sx((t0 as u32).wrapping_add(sx((a0 as u32) << 2) as u32));
                let bit = sx(1u32 << (a1 as u32 & 31));
                let mapv = c.lw(a0_addr as u32) | bit;
                c.sw(a0_addr as u32, mapv);
                c.sw((chunk as u32).wrapping_add(DLM_CHUNK_BK), a3p);
                c.sw((chunk as u32).wrapping_add(DLM_CHUNK_FD), a2);
                c.sw((a2 as u32).wrapping_add(DLM_CHUNK_BK), chunk);
                c.sw((a3p as u32).wrapping_add(DLM_CHUNK_FD), chunk);
                chunk = c.lw(state32.wrapping_add(DLM_UNSORTED_BK));
                if chunk == unsorted_head {
                    break;
                }
                loaded_size = c.lw((chunk as u32).wrapping_add(DLM_CHUNK_SIZE));
            }
        }

        if !is_small {
            // Large request: the smallest fitting chunk of its own bin.
            let v0 = sx((bin_index as u32) << 3);
            let v0 = sx((v0 as u32).wrapping_add(0x38));
            let v0 = sx(state32.wrapping_add(v0 as u32));
            let mut a1 = c.lw((v0 as u32).wrapping_add(4));
            let t0 = sx((v0 as u32).wrapping_sub(8));
            let t2 = unsorted_head;
            if a1 != t0 {
                let a0_mask = SIZE_MASK;
                let t3 = nb | 1;
                let mut v0 = c.lw((a1 as u32).wrapping_add(DLM_CHUNK_SIZE));
                loop {
                    let s0 = v0 & a0_mask;
                    if !(s0 < nb) {
                        let victim = a1 as u32;
                        let a2 = c.lw(victim.wrapping_add(DLM_CHUNK_FD));
                        let t1 = sx((s0 as u32).wrapping_sub(nb as u32));
                        let a3 = c.lw(victim.wrapping_add(DLM_CHUNK_BK));
                        let ret = sx(victim.wrapping_add(8));
                        let small_rem = t1 < 0x10;
                        c.sw((a2 as u32).wrapping_add(DLM_CHUNK_BK), a3);
                        c.sw((a3 as u32).wrapping_add(DLM_CHUNK_FD), a2);
                        if small_rem {
                            let a0 = sx(victim.wrapping_add(s0 as u32));
                            set_next_inuse(c, a0);
                            return Ok(ret);
                        }
                        let a2 = sx(victim.wrapping_add(nb as u32));
                        let rem = a2 as u32;
                        let base = state32;
                        let a0 = t1 | 1;
                        c.sw(base.wrapping_add(DLM_UNSORTED_BK), a2);
                        let v1 = sx(rem.wrapping_add(t1 as u32));
                        c.sw(base.wrapping_add(DLM_UNSORTED_FD), a2);
                        c.sw(rem.wrapping_add(DLM_CHUNK_BK), t2);
                        c.sw(rem.wrapping_add(DLM_CHUNK_FD), t2);
                        c.sw(victim.wrapping_add(DLM_CHUNK_SIZE), t3);
                        c.sw(rem.wrapping_add(DLM_CHUNK_SIZE), a0);
                        c.sw(v1 as u32, t1);
                        return Ok(ret);
                    }
                    a1 = c.lw((a1 as u32).wrapping_add(DLM_CHUNK_BK));
                    if a1 == t0 {
                        break;
                    }
                    v0 = c.lw((a1 as u32).wrapping_add(DLM_CHUNK_SIZE));
                }
            }
        }
        bin_index = sx((bin_index as u32).wrapping_add(1));

        // Scan the bin map from bin bin_index up: a0 = map word address, a3 = word, a2 = bit.
        let idx = bin_index as u32;
        let map_base = sx(state32.wrapping_add(DLM_BINMAP));
        let mut t1 = sx(idx >> 5);
        let t5 = map_base;
        let v0 = sx((t1 as u32) << 2);
        let v1 = sx(idx << 3);
        let mut a0 = sx((map_base as u32).wrapping_add(v0 as u32));
        let mut a1 = sx((t1 as u32) << 8);
        let v1 = sx((v1 as u32).wrapping_add(state32));
        let mut a2 = bin_index & 0x1f;
        a1 = sx((a1 as u32).wrapping_add(0x38));
        let mut a3 = c.lw(a0 as u32);
        a2 = sx(1u32 << (a2 as u32 & 31));
        let mut t0 = sx((v1 as u32).wrapping_add(0x30));
        let t2 = 0xffff_ffff_ffff_0000u64 | 0xfffc;
        let t3 = unsorted_head;
        let t6 = is_small as u64;
        a1 = sx((a1 as u32).wrapping_add(state32));
        let t4 = nb | 1;
        loop {
            let past = a3 < a2;
            let mut v0 = sx((t1 as u32) << 2);
            let mut next_block = past;
            if !past {
                if a2 == 0 {
                    v0 = sx((t1 as u32) << 2);
                    next_block = true;
                } else {
                    v0 = a2 & a3;
                }
            }
            if next_block {
                let mut v1 = sx((v0 as u32).wrapping_add(t5 as u32));
                t1 = sx((t1 as u32).wrapping_add(1));
                loop {
                    v1 = sx((v1 as u32).wrapping_add(4));
                    a0 = sx((a0 as u32).wrapping_add(4));
                    let cond = t1 < 3;
                    a1 = sx((a1 as u32).wrapping_add(0x100));
                    if !cond {
                        break 'use_top c.lw(state32.wrapping_add(DLM_TOP));
                    }
                    a3 = c.lw(v1 as u32);
                    if a3 != 0 {
                        break;
                    }
                    t1 = sx((t1 as u32).wrapping_add(1));
                }
                t0 = sx((a1 as u32).wrapping_sub(8));
                a2 = 1;
                v0 = a2 & a3;
            }
            loop {
                if v0 != 0 {
                    break;
                }
                a2 = sx((a2 as u32) << 1);
                t0 = sx((t0 as u32).wrapping_add(8));
                v0 = a2 & a3;
            }
            chunk = c.lw((t0 as u32).wrapping_add(DLM_CHUNK_BK));
            if chunk != t0 {
                let v0c = c.lw((chunk as u32).wrapping_add(DLM_CHUNK_SIZE));
                let victim = chunk as u32;
                let bin = t0 as u32;
                let a3v = c.lw(victim.wrapping_add(DLM_CHUNK_BK));
                let s0 = v0c & t2;
                let t1v = sx((s0 as u32).wrapping_sub(nb as u32));
                c.sw(bin.wrapping_add(DLM_CHUNK_BK), a3v);
                let small_rem = t1v < 0x10;
                c.sw((a3v as u32).wrapping_add(DLM_CHUNK_FD), t0);
                if small_rem {
                    let a0 = sx(victim.wrapping_add(s0 as u32));
                    let v0 = sx(victim.wrapping_add(8));
                    set_next_inuse(c, a0);
                    return Ok(v0);
                }
                let a2v = sx(victim.wrapping_add(nb as u32));
                let rem = a2v as u32;
                c.sw(state32.wrapping_add(DLM_UNSORTED_FD), a2v);
                c.sw(state32.wrapping_add(DLM_UNSORTED_BK), a2v);
                c.sw(rem.wrapping_add(DLM_CHUNK_BK), t3);
                c.sw(rem.wrapping_add(DLM_CHUNK_FD), t3);
                if t6 != 0 {
                    c.sw(state32.wrapping_add(DLM_LAST_REMAINDER), a2v);
                }
                c.sw(victim.wrapping_add(DLM_CHUNK_SIZE), t4);
                c.sw(rem.wrapping_add(DLM_CHUNK_SIZE), t1v | 1);
                let v1 = sx(rem.wrapping_add(t1v as u32));
                c.sw(v1 as u32, t1v);
                return Ok(sx(victim.wrapping_add(8)));
            }
            // Empty bin: clear its bit, go on with the next one.
            let v0 = !a2;
            t0 = sx((chunk as u32).wrapping_add(8));
            a3 &= v0;
            a2 = sx((a2 as u32) << 1);
            c.sw(a0 as u32, a3);
        }
    };

    // The top chunk: split it, or grow the heap.
    let v0 = SIZE_MASK;
    let v1 = sx((nb as u32).wrapping_add(0x10));
    let a0 = c.lw((top_chunk as u32).wrapping_add(DLM_CHUNK_SIZE));
    let s0 = a0 & v0;
    let too_small = s0 < v1;
    if too_small {
        return call_full(c, DLHEAP_SYS_ALLOC, [heap, nb, state, 0, 0, 0, 0, 0]);
    }
    let top = top_chunk as u32;
    let a2 = sx(top.wrapping_add(nb as u32));
    let v0 = nb | 1;
    c.sw(state32.wrapping_add(DLM_TOP), a2);
    let t1 = sx((s0 as u32).wrapping_sub(nb as u32));
    c.sw(top.wrapping_add(DLM_CHUNK_SIZE), v0);
    let v1 = t1 | 1;
    c.sw((a2 as u32).wrapping_add(DLM_CHUNK_SIZE), v1);
    Ok(sx(top.wrapping_add(8)))
}

// --- cCSICubicSpline_Init (0x0031d700). --------------------------------------------------------

/// `void cCSICubicSpline_Init(cCSICubicSpline* self, ...)` (0x31d700): allocate the spline's data
/// (forwarding `self` and the incoming second lane to `cCSICubicSpline_Alloc`), then clear bit 0
/// of its flags word and return that word.
pub fn c_csi_cubic_spline_init(c: &mut Cpu, this_full: u64, points_full: u64) -> R<u64> {
    call_full(
        c,
        CUBIC_SPLINE_ALLOC,
        [this_full, points_full, 0, 0, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    let flags = c.lw(this.wrapping_add(SPLINE_FLAGS));
    let v = flags & 0xffff_ffff_ffff_fffe;
    c.sw(this.wrapping_add(SPLINE_FLAGS), v);
    Ok(v)
}

// --- cCSICubicSpline_Free (0x31d790). ----------------------------------------------------------

/// `void cCSICubicSpline_Free(cCSICubicSpline* s)` (0x31d790): free the point array `s+8` when
/// present (clearing the pointer), then clear its allocated/solved bits (2 and 4) in the flags
/// word at `s+0` and return that word.
pub fn csi_cubic_spline_free(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let data = c.lw(this.wrapping_add(SPLINE_DATA));
    let flags;
    if data != 0 {
        call_full(c, EA_MEM_FREE, [data, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(SPLINE_DATA), 0);
        flags = c.lw(this.wrapping_add(SPLINE_FLAGS));
    } else {
        flags = c.lw(this.wrapping_add(SPLINE_FLAGS));
    }
    let v = (flags & 0xffff_ffff_ffff_fffd) & 0xffff_ffff_ffff_fffb;
    c.sw(this.wrapping_add(SPLINE_FLAGS), v);
    Ok(v)
}

// --- MEM_Pool32Alloc (0x00320330). -------------------------------------------------------------

/// `void* MEM_Pool32Alloc(Pool32* pool, ...)` (0x320330): pop a block off the 32-byte pool's
/// free list (`pool + 0x6000`); when it is empty fall back to `MEM_PoolAlloc(0x24, a1)`,
/// forwarding the incoming second lane.
pub fn mem_pool32_alloc(c: &mut Cpu, pool: u64, a1: u64) -> R<u64> {
    let p = pool as u32;
    let head_addr = p.wrapping_add(MEM_POOL32_FREE);
    let head = c.lw(head_addr);
    if head != 0 {
        let next = c.lw(head as u32);
        c.sw(head_addr, next);
        Ok(head)
    } else {
        call_full(c, MEM_POOL_ALLOC, [0x24, a1, 0, 0, 0, 0, 0, 0])
    }
}

// --- MEM_Pool512Alloc (0x00320448). ------------------------------------------------------------

/// `void* MEM_Pool512Alloc(Pool512* pool, ...)` (0x320448): pop a block off the 512-byte pool's
/// free list (`pool + 0x20000`); when it is empty fall back to `MEM_PoolAlloc(0x204, a1)`,
/// forwarding the incoming second lane.
pub fn mem_pool512_alloc(c: &mut Cpu, pool: u64, a1: u64) -> R<u64> {
    let p = pool as u32;
    let head_addr = p.wrapping_add(MEM_POOL512_FREE);
    let head = c.lw(head_addr);
    if head == 0 {
        return call_full(c, MEM_POOL_ALLOC, [0x204, a1, 0, 0, 0, 0, 0, 0]);
    }
    let block = c.lw(head_addr);
    let next = c.lw(block as u32);
    c.sw(head_addr, next);
    Ok(block)
}

// --- MEM_ClearHeapTable (0x002516f0). ----------------------------------------------------------

/// `void MEM_ClearHeapTable(void)` (0x2516f0): zero the 64-entry heap-class table so no heap is
/// registered.
pub fn mem_clear_heap_table(c: &mut Cpu) -> R<()> {
    call_full(
        c,
        EA_MEM_SET,
        [MEM_HEAP_TABLE as u64, 0, MEM_HEAP_TABLE_SIZE, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Adapters. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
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

fn a_dlheap_sys_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ms = arg64(c, 0);
    let nb = arg64(c, 1);
    let av = arg64(c, 2);
    let r = dlheap_sys_alloc(c, ms, nb, av);
    done_u64(c, ra, r);
}

fn a_mem_pool32_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pool = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = mem_pool32_alloc(c, pool, a1);
    done_u64(c, ra, r);
}

fn a_c_csi_cubic_spline_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let points = arg64(c, 1);
    let r = c_csi_cubic_spline_init(c, this, points);
    done_u64(c, ra, r);
}

fn a_mem_pool512_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pool = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = mem_pool512_alloc(c, pool, a1);
    done_u64(c, ra, r);
}

fn a_csi_cubic_spline_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = csi_cubic_spline_free(c, this);
    done_u64(c, ra, r);
}

fn a_dlheap_more_core(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let list = arg64(c, 0);
    let incr = arg64(c, 1);
    let v = dlheap_more_core(c, list, incr);
    done_u64(c, ra, Ok(v));
}

fn a_dlheap_malloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let bytes = arg64(c, 1);
    let r = dlheap_malloc(c, heap, bytes);
    done_u64(c, ra, r);
}

fn a_mem_clear_heap_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mem_clear_heap_table(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_e2d8, a_dlheap_sys_alloc, "DLHeap_SysAlloc"),
    (0x0032_0330, a_mem_pool32_alloc, "MEM_Pool32Alloc"),
    (
        0x0031_d700,
        a_c_csi_cubic_spline_init,
        "cCSICubicSpline_Init",
    ),
    (0x0032_0448, a_mem_pool512_alloc, "MEM_Pool512Alloc"),
    (0x0031_d790, a_csi_cubic_spline_free, "cCSICubicSpline_Free"),
    (0x0031_ffd8, a_dlheap_more_core, "DLHeap_MoreCore"),
    (0x0031_e818, a_dlheap_malloc, "DLHeap_Malloc"),
    (0x0025_16f0, a_mem_clear_heap_table, "MEM_ClearHeapTable"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row
    /// `cubicspline_3`).
    const GATE: u32 = DATA + 0x4210;
    const MAGIC: u32 = 0x5e29_000d;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x40;
    const CFG_RET: u32 = CFG;
    const CFG_J0: u32 = CFG + 0x8;
    const CFG_J1: u32 = CFG + 0x10;
    const BUF: u32 = F + 0x100;
    const HEAP: u32 = F + 0x1000;
    const ARENA: u32 = F + 0x2000;
    const ARENA_SIZE: u32 = 0x3c000;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put64(c, CFG_RET, 0);
        put64(c, CFG_J0, 0);
        put64(c, CFG_J1, 0);
        c.bus.write32(GATE, 0);
        r
    }

    macro_rules! gated_fake {
        ($name:ident, $gen:path, $c:ident, $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $gen);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_spline_alloc, ssx3_ee::s10::f_0031d660__generated, c, {
        put64(c, CFG_J0, c.g[A0][0]);
        put64(c, CFG_J1, c.g[A1][0]);
        c.g[V0][0] = c.bus.read64(CFG_RET);
    });
    gated_fake!(fake_ea_mem_free, ssx3_ee::s10::f_00317e98__generated, c, {
        put64(c, CFG_J0, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(CFG_RET);
    });
    gated_fake!(fake_pool_alloc, ssx3_ee::s10::f_00319e48__generated, c, {
        put64(c, CFG_J0, c.g[A0][0]);
        put64(c, CFG_J1, c.g[A1][0]);
        c.g[V0][0] = c.bus.read64(CFG_RET);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031D660),
                fake_spline_alloc,
                prev_cell(fake_spline_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319E48),
                fake_pool_alloc,
                prev_cell(fake_pool_alloc),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:path, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// Run a generated setup body directly at `addr` with `args`, checking it returns.
    fn run_generated(c: &mut Cpu, addr: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        const BACK: u32 = 0x0000_7770;
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *a;
        }
        c.g[RA][0] = BACK as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, BACK, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    // --- DLHeap_MoreCore. ----------------------------------------------------------------------
    // Branches: negative increment (low-word negative and whole-lane negative with positive low
    // word) moves list+8 back; positive increment stores new offset and returns old; limit check
    // over and under (including sign-extended sum values).

    pair!(
        old_more_core,
        new_more_core,
        ssx3_ee::s10::f_0031ffd8__generated,
        a_dlheap_more_core
    );

    #[test]
    fn dlheap_more_core_boundary() {
        fakes::boundary_mapped(
            old_more_core,
            new_more_core,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0031_ffd8, 0x31ff_d800);
                let list = BUF;
                for i in 0..4u32 {
                    put32(c, list + 4 * i, r.next_u32());
                }
                let incr: u64 = match seed % 5 {
                    0 => sx(0u32.wrapping_sub(1 + r.next_u32() % 0x1000)),
                    1 => 0xffff_ffff_0000_0000u64 | (r.next_u32() % 0x1000) as u64,
                    2 => (r.next_u32() % 0x1000) as u64,
                    3 => {
                        // No room left.
                        put32(c, list + 4, r.next_u32() % 0x100);
                        put32(c, list + 8, 0x100 - (r.next_u32() % 0x10));
                        put32(c, list + 0xc, r.next_u32() % 0x20);
                        (r.next_u32() % 0x100) as u64
                    }
                    _ => (r.next_u32() | 0x8000_0000) as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | list as u64;
                c.g[A1][0] = incr;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DLHeap_SysAlloc. ----------------------------------------------------------------------
    // Branches: fast chunks pending (consolidate + malloc); plain contiguous top extension;
    // foreign break (alignment, second MoreCore, old-top fence/free); non-contiguous break;
    // break below old end; request beyond arena (ENOMEM); second MoreCore failure; old top size
    // 16 or 0; small final request; zero old top; alignment zero/nonzero.

    pair!(
        old_sys_alloc,
        new_sys_alloc,
        ssx3_ee::s10::f_0031e2d8__generated,
        a_dlheap_sys_alloc
    );

    #[test]
    fn dlheap_sys_alloc_boundary() {
        fakes::boundary(old_sys_alloc, new_sys_alloc, 270, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_e2d8, 0x31_e2d8);
            c.bus.write32(GAME_GP + 0xdd8, 0);
            run_generated(
                c,
                0x0031_ff60,
                ssx3_ee::s10::f_0031ff60__generated,
                &[HEAP as u64, ARENA as u64, ARENA_SIZE as u64],
            );
            for size in [0x40u64, 0x100 + (r.next_u32() % 0x400) as u64] {
                let _ = run_generated(
                    c,
                    0x0031_e818,
                    ssx3_ee::s10::f_0031e818__generated,
                    &[HEAP as u64, size],
                );
            }
            let av = c.bus.read32(HEAP);
            let mut nb = 0x10 * (1 + r.next_u32() % 0x200);
            let shift_brk = |c: &mut Cpu, delta: i32| {
                let brk = c.bus.read32(HEAP + 8);
                c.bus.write32(HEAP + 8, brk.wrapping_add(delta as u32));
            };
            let foreign = 4 * (1 + r.next_u32() % 0x40) as i32;
            match seed % 9 {
                0 => {}
                1 => {
                    let mf = c.bus.read32(av + DLM_MAX_FAST);
                    c.bus.write32(av + DLM_MAX_FAST, mf | 2);
                }
                2 => shift_brk(c, foreign),
                3 => {
                    let p = c.bus.read32(av + DLM_MORECORE_PROPERTIES);
                    c.bus.write32(av + DLM_MORECORE_PROPERTIES, p & !1);
                    if seed % 2 == 0 {
                        shift_brk(c, foreign);
                    }
                }
                4 => shift_brk(c, -0x100),
                5 => nb = 0x8_0000,
                6 => {
                    // First MoreCore succeeds exactly, second fails.
                    shift_brk(c, foreign);
                    let top = c.bus.read32(av + DLM_TOP);
                    let old_size = c.bus.read32(top + 4) & !3;
                    let mask = c.bus.read32(av + DLM_PAGESIZE).wrapping_sub(1);
                    let size = nb
                        .wrapping_add(c.bus.read32(av + DLM_TOP_PAD))
                        .wrapping_add(16)
                        .wrapping_sub(old_size);
                    let size = size.wrapping_add(mask) & !mask;
                    let brk = c.bus.read32(HEAP + 8);
                    let base = c.bus.read32(HEAP + 4);
                    c.bus.write32(
                        HEAP + 0xc,
                        brk.wrapping_add(size).wrapping_add(4).wrapping_sub(base),
                    );
                }
                7 => {
                    shift_brk(c, foreign);
                    let top = c.bus.read32(av + DLM_TOP);
                    c.bus.write32(top + 4, if seed % 2 == 0 { 0x11 } else { 1 });
                }
                _ => nb = 0x10 * (1 + r.next_u32() % 4),
            }
            c.pc = 0x0031_e2d8;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
            c.g[A1][0] = nb as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 2) | sx(av) as u64;
        });
    }

    // --- DLHeap_Malloc. ------------------------------------------------------------------------
    // Branches: empty heap (consolidate/top split); fast bins; small bins; large bins; unsorted
    // exact fit, last-remainder split, sorting into small/large bins; large-bin own-bin fit and
    // split or too-small remainder; bin-map scan (empty bin bits, set bits, top fallback, split
    // or too-small remainder, last remainder for small requests); top split and `DLHeap_SysAlloc`
    // growth; too-large ENOMEM; sign-extended pointer/size lanes.

    pair!(
        old_malloc,
        new_malloc,
        ssx3_ee::s10::f_0031e818__generated,
        a_dlheap_malloc
    );

    #[test]
    fn dlheap_malloc_boundary() {
        fn pick_size(r: &mut Rng) -> u32 {
            match r.next_u32() % 8 {
                0 | 1 => r.next_u32() % 0x48,
                2 | 3 => 0x48 + r.next_u32() % 0xb0,
                4 | 5 => 0xf8 + r.next_u32() % 0x700,
                6 => 0x800 + r.next_u32() % 0x2000,
                _ => 0x2800 + r.next_u32() % 0x6000,
            }
        }
        fakes::boundary(old_malloc, new_malloc, 300, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_e818, 0x31_e818);
            let _ = run_generated(
                c,
                0x0031_ff60,
                ssx3_ee::s10::f_0031ff60__generated,
                &[HEAP as u64, ARENA as u64, ARENA_SIZE as u64],
            );
            let ops = match seed % 10 {
                0 => 0,
                1 => 1 + r.next_u32() % 4,
                _ => 2 + r.next_u32() % 23,
            };
            let only_mallocs = seed % 10 == 1;
            let mut live: Vec<(u64, u32)> = Vec::new();
            let mut freed: Vec<u32> = Vec::new();
            for _ in 0..ops {
                if !only_mallocs && !live.is_empty() && r.next_u32() % 5 < 2 {
                    let i = (r.next_u32() as usize) % live.len();
                    let (p, size) = live.swap_remove(i);
                    freed.push(size);
                    let _ = run_generated(
                        c,
                        0x0031_ed60,
                        ssx3_ee::s10::f_0031ed60__generated,
                        &[HEAP as u64, p],
                    );
                } else {
                    let size = pick_size(&mut r);
                    let p = run_generated(
                        c,
                        0x0031_e818,
                        ssx3_ee::s10::f_0031e818__generated,
                        &[HEAP as u64, size as u64],
                    );
                    if p != 0 {
                        live.push((p, size));
                    }
                }
            }
            c.pc = 0x0031_e818;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
            c.g[A1][0] = match seed % 13 {
                0 => sx(0xffff_ffe0u32 + r.next_u32() % 0x20) as u64,
                1 => 0x4_0000 + (r.next_u32() % 0x1_0000) as u64,
                2 | 3 | 4 | 5 if !freed.is_empty() => {
                    let s = freed[(r.next_u32() as usize) % freed.len()];
                    (s.saturating_sub(r.next_u32() % 0x20)) as u64
                }
                6 | 7 if !freed.is_empty() => {
                    let s = freed[(r.next_u32() as usize) % freed.len()];
                    (s / 2 + r.next_u32() % (s / 2 + 1)) as u64
                }
                _ => pick_size(&mut r) as u64,
            };
        });
    }

    // --- MEM_Pool32Alloc. ----------------------------------------------------------------------
    // Branches: non-empty free list (pop head, store next) and empty list (MEM_PoolAlloc(0x24,
    // a1) fallback with a1 journaled and whole v0 returned).

    pair!(
        old_pool32_alloc,
        new_pool32_alloc,
        ssx3_ee::s10::f_00320330__generated,
        a_mem_pool32_alloc
    );

    #[test]
    fn mem_pool32_alloc_boundary() {
        fakes::boundary(old_pool32_alloc, new_pool32_alloc, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0032_0330, 0x32_0330);
            arm(c);
            let pool = BUF;
            let head = pool + MEM_POOL32_FREE;
            if seed % 3 == 0 {
                put32(c, head, 0);
                put64(c, CFG_RET, full64(&mut r));
            } else {
                let block = BUF + 0x100 + 0x20 * (seed % 8);
                put32(c, head, block);
                put32(c, block, if seed % 2 == 0 { 0 } else { block + 0x20 });
            }
            c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- cCSICubicSpline_Init. -----------------------------------------------------------------
    // Branches: cCSICubicSpline_Alloc called with both lanes (including high bits), flags word
    // bit 0 set/clear and high bits preserved; returns flags & ~1.

    pair!(
        old_spline_init,
        new_spline_init,
        ssx3_ee::s10::f_0031d700__generated,
        a_c_csi_cubic_spline_init
    );

    #[test]
    fn c_csi_cubic_spline_init_boundary() {
        fakes::boundary(old_spline_init, new_spline_init, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_d700, 0x31_d700);
            arm(c);
            let spline = BUF + 4 * (seed % 8);
            put32(c, spline + SPLINE_FLAGS, r.next_u32());
            put32(c, spline + SPLINE_DATA, r.next_u32());
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | spline as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- MEM_Pool512Alloc. ---------------------------------------------------------------------
    // Branches: non-empty free list (pop head, store next) and empty list (MEM_PoolAlloc(0x204,
    // a1) fallback with a1 journaled and whole v0 returned).

    pair!(
        old_pool512_alloc,
        new_pool512_alloc,
        ssx3_ee::s10::f_00320448__generated,
        a_mem_pool512_alloc
    );

    #[test]
    fn mem_pool512_alloc_boundary() {
        fakes::boundary(old_pool512_alloc, new_pool512_alloc, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0032_0448, 0x32_0448);
            arm(c);
            let pool = BUF;
            let head = pool + MEM_POOL512_FREE;
            if seed % 3 == 0 {
                put32(c, head, 0);
                put64(c, CFG_RET, full64(&mut r));
            } else {
                let block = BUF + 0x200 + 0x200 * (seed % 4);
                put32(c, head, block);
                put32(c, block, if seed % 2 == 0 { 0 } else { block + 0x200 });
            }
            c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- cCSICubicSpline_Free. -----------------------------------------------------------------
    // Branches: null data pointer (no EA_MemFree) and non-null data pointer (freed, pointer
    // cleared); flags bits 1/2 cleared while other bits stay; return word includes high bits.

    pair!(
        old_spline_free,
        new_spline_free,
        ssx3_ee::s10::f_0031d790__generated,
        a_csi_cubic_spline_free
    );

    #[test]
    fn csi_cubic_spline_free_boundary() {
        fakes::boundary(old_spline_free, new_spline_free, 40, &|c, seed| {
            let mut r = prepare(c, seed, 0x0031_d790, 0x31_d790);
            arm(c);
            let spline = BUF + 4 * (seed % 8);
            put32(c, spline + SPLINE_FLAGS, r.next_u32());
            put32(
                c,
                spline + SPLINE_DATA,
                if seed % 2 == 0 {
                    0
                } else {
                    BUF + 0x300 + 4 * (seed % 8)
                },
            );
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | spline as u64;
        });
    }

    // --- MEM_ClearHeapTable. -------------------------------------------------------------------
    // Leaf call to EA_MemSet(table, 0, 0x100): fills all 64 table words, then zeroes them.

    pair!(
        old_clear_heap_table,
        new_clear_heap_table,
        ssx3_ee::s06::f_002516f0__generated,
        a_mem_clear_heap_table
    );

    #[test]
    fn mem_clear_heap_table_boundary() {
        fakes::boundary(
            old_clear_heap_table,
            new_clear_heap_table,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_16f0, 0x25_16f0);
                for w in 0..0x40u32 {
                    put32(c, MEM_HEAP_TABLE + 4 * w, r.next_u32());
                }
            },
        );
    }
}
