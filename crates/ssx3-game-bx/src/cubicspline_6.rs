//! `cubicspline_6` (bx): the MEM heap allocation core and the DLHeap trim, initial-state and
//! reallocation operations (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-cubicspline-6`).
//!
//! The MEM heap-class table (`0x4d2438`), the heap-class records, the block headers and free
//! lists, and the dlmalloc `malloc_state`/chunk records stay in guest RAM at their original
//! layouts because register-level allocator code still reads them; every field is reached
//! through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included), so
//! the call logs match the generated bodies'. The OOM hook pointer (`gp - 0x274`) and default
//! heap selector (`gp - 0x278`) are read at their gp-relative slots.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! delivery at free-list walk / insert / retry back edges (native code charges no cycles, so
//! the 60 Hz boundary fixtures never make an event due), and stale argument lanes for callees
//! that ignore them (`__divdi3`/`__muldi3`'s old `a2`/`a3` scratch, `MEM_GetHeapBlockOverhead`'s
//! stale `a2`/`a3`, `DLHeap_Free`'s stale `a2`). Kernel services: none.
#![allow(unused_assignments)]

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MUTEX_LOCK: u32 = 0x003e_5700;
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
const MEM_INIT_BLOCK_HEADER: u32 = 0x0025_16d0;
const MEM_GET_HEAP_BLOCK_OVERHEAD: u32 = 0x0025_2960;
const FUNC_DIVDI3: u32 = 0x0040_fcb0;
const FUNC_MULDI3: u32 = 0x0041_14d0;
const DLHEAP_MORE_CORE: u32 = 0x0031_ffd8;
const DLHEAP_MALLOC: u32 = 0x0031_e818;
const DLHEAP_FREE: u32 = 0x0031_ed60;
const DLHEAP_MEMCPY: u32 = 0x003e_6574;
const DLHEAP_GETREENT: u32 = 0x0041_5fb8;
const DLHEAP_ENOMEM: u32 = 0xc;

// --- Guest data and field offsets. -------------------------------------------------------------

/// The 64-entry MEM heap-class table.
const MEM_HEAP_TABLE: u32 = 0x004d_2438;

/// `gp - 0x278`: default heap selector word; `gp - 0x274`: out-of-memory hook pointer.
const GP_DEFAULT_HEAP: u32 = 0x278;
const GP_OOM_HOOK: u32 = 0x274;

/// Heap-class (`MEMCLASS`) fields.
const CLS_NEXT: u32 = 0x20;
const CLS_PREV: u32 = 0x24;
const CLS_QUANTUM: u32 = 0x28;
const CLS_ALIGN: u32 = 0x2c;
const CLS_OVERHEAD: u32 = 0x30;
const CLS_LOCKED: u32 = 0x38;
const CLS_MUTEX: u32 = 0x3c;

/// Heap-block node fields (`node = data - 0x10`).
const BLK_FLAGS: u32 = 0x2;
const BLK_SIZE: u32 = 0x4;
const BLK_NEXT: u32 = 0x8;
const BLK_PREV: u32 = 0xc;
/// Free-list link offsets inside a block node (its old payload area).
const FREE_NEXT: u32 = 0x10;
const FREE_PREV: u32 = 0x14;

/// dlmalloc `malloc_state` (`av`) fields.
const AV_TOP: u32 = 0x30;
const AV_PAGESIZE: u32 = 0x35c;
const AV_SBRKED: u32 = 0x368;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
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

/// Insert-free-list bisect shared by the two split arms: read the class ends and the node's
/// next field, find the neighbouring free links `(a2, a3)` around `node` from the old midpoint,
/// and return the old signed size delta `(node_next - node)`.
fn find_insert_slot(c: &mut Cpu, cls: u32, sentinel: u64, node: u64) -> (u64, u64, u64) {
    let head = c.lw(cls.wrapping_add(CLS_NEXT));
    let tail = c.lw(cls.wrapping_add(CLS_PREV));
    let mut a3 = sentinel;
    let mut a2 = sentinel;
    let node_next = c.lw((node as u32).wrapping_add(BLK_NEXT));
    let mut v0 = sx((tail as u32).wrapping_sub(head as u32));
    let v1 = sx((v0 as u32) >> 31);
    v0 = sx((v0 as u32).wrapping_add(v1 as u32));
    v0 = sx(((v0 as u32) as i32 >> 1) as u32);
    let a0 = sx((head as u32).wrapping_add(v0 as u32));
    let below = (a0 < node) as u64;
    let a1 = sx((node_next as u32).wrapping_sub(node as u32));
    if below == 0 {
        a3 = c.lw((a3 as u32).wrapping_add(FREE_NEXT));
        while a3 < node {
            a3 = c.lw((a3 as u32).wrapping_add(FREE_NEXT));
        }
        a2 = c.lw((a3 as u32).wrapping_add(FREE_PREV));
    } else {
        a2 = c.lw((a2 as u32).wrapping_add(FREE_PREV));
        while node < a2 {
            a2 = c.lw((a2 as u32).wrapping_add(FREE_PREV));
        }
        a3 = c.lw((a2 as u32).wrapping_add(FREE_NEXT));
    }
    (a2, a3, a1)
}

/// Header a freshly split-out free block and link it between free-list neighbours `a2` and `a3`.
fn link_free_block(c: &mut Cpu, node: u64, size_field: u64, a2: u64, a3: u64) {
    let n = node as u32;
    wr32(c, n.wrapping_add(BLK_SIZE), size_field as u32);
    wr32(c, n.wrapping_add(FREE_NEXT), a3 as u32);
    wr32(c, n.wrapping_add(FREE_PREV), a2 as u32);
    wr32(c, (a2 as u32).wrapping_add(FREE_NEXT), n);
    wr32(c, (a3 as u32).wrapping_add(FREE_PREV), n);
    wr16(c, n, 0x4246);
    let fl = (c.lhu(n.wrapping_add(BLK_FLAGS)) as u16) | 0x4000;
    wr16(c, n.wrapping_add(BLK_FLAGS), fl);
}

/// Common tail of the allocator: initialise the allocated block header through
/// `MEM_InitBlockHeader(node, 0, size, overhead, flags, prev, next)`.
fn init_allocated_block(c: &mut Cpu, new_node: u64, flags: u64, size_low: u32, cls: u32) -> R<()> {
    let t2 = c.lw((new_node as u32).wrapping_add(BLK_NEXT));
    let a3 = c.lw(cls.wrapping_add(CLS_OVERHEAD));
    let t1 = c.lw((new_node as u32).wrapping_add(BLK_PREV));
    let a2 = sx(size_low);
    call_full(
        c,
        MEM_INIT_BLOCK_HEADER,
        [new_node, 0, a2, a3, flags, t1, t2, 0],
    )?;
    Ok(())
}

// --- MEM_HeapAllocAligned (0x00252a10). --------------------------------------------------------

/// `void *MEM_HeapAllocAligned(name, size, align, offset, heap_selector, ignored)` (0x252a10):
/// the heap allocator core. Picks the heap class from `heap_selector` (or the default heap word
/// at `GP-0x278` when zero), rounds the request, walks the free list for a fitting block
/// (best-fit forward/backward size walks or the plain/FP scan), unlinks and optionally splits
/// it, invokes the OOM hook at `GP-0x274` when nothing fits (retrying when it reports the heap
/// changed) and returns the aligned data pointer or zero. `name` is never read.
pub fn mem_heap_alloc_aligned(
    c: &mut Cpu,
    size: u64,
    align: u64,
    offset: u64,
    flags_in: u64,
) -> R<u64> {
    let size_low = size as u32;
    let align_low = align as u32;
    let offset_low = offset as u32;
    let flags = if flags_in != 0 {
        flags_in
    } else {
        c.lw((c.g[GP][0] as u32).wrapping_sub(GP_DEFAULT_HEAP))
    };
    let cls = c.lw(MEM_HEAP_TABLE.wrapping_add(((flags & 0x3f) << 2) as u32)) as u32;
    let mut allocation: u64 = 0;
    if (size as i64) < 0 {
        return Ok(0);
    }
    let top = (flags & 0x200) != 0;
    let back = (flags & 0x100) != 0;
    let sentinel = cls.wrapping_add(0x10);
    loop {
        let mut retry: u64 = 0;
        if c.lw(cls.wrapping_add(CLS_LOCKED)) != 0 {
            call_full(
                c,
                EA_MUTEX_LOCK,
                [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
            )?;
        }
        let quantum = c.lw(cls.wrapping_add(CLS_QUANTUM));
        let s4 = sx((quantum as u32).wrapping_sub(1));
        let s3 = if sx(align_low) != 0 {
            sx(align_low.wrapping_sub(1))
        } else if (flags & 0x400) != 0 {
            let a = c.lw(cls.wrapping_add(CLS_ALIGN));
            sx((a as u32).wrapping_sub(1))
        } else {
            s4
        };
        let overhead = call_full(c, MEM_GET_HEAP_BLOCK_OVERHEAD, [0, flags, 0, 0, 0, 0, 0, 0])?;
        let align_slack = sx((s3 as u32).wrapping_add(0x10));
        let mut nb = sx(size_low.wrapping_add(overhead as u32));
        if !(7i64 < nb as i64) {
            nb = 8;
        }
        let need = sx((nb as u32).wrapping_add(align_slack as u32));
        let mut threshold = sx((need as u32).wrapping_sub(1));

        let found: u32 = if !top {
            let mut t1;
            if back {
                t1 = rd32(c, sentinel.wrapping_add(FREE_PREV));
                loop {
                    let v0 = c.lw(t1.wrapping_add(BLK_SIZE));
                    if (v0 as i64) < (need as i64) {
                        t1 = rd32(c, t1.wrapping_add(FREE_PREV));
                    } else {
                        break;
                    }
                }
            } else {
                t1 = rd32(c, sentinel.wrapping_add(FREE_NEXT));
                loop {
                    let v0 = c.lw(t1.wrapping_add(BLK_SIZE));
                    if (v0 as i64) < (need as i64) {
                        t1 = rd32(c, t1.wrapping_add(FREE_NEXT));
                    } else {
                        break;
                    }
                }
            }
            let tag = c.lhu(t1);
            if tag != 0x4253 {
                t1
            } else {
                0
            }
        } else {
            if !((-1i64) < (threshold as i64)) {
                threshold = 0;
            }
            let mut t1: u32 = 0;

            let s0_res: u32 = if back {
                let mut v1 = rd32(c, cls.wrapping_add(CLS_PREV));
                'walk2: loop {
                    loop {
                        let v0 = sx(rd32(c, v1.wrapping_add(BLK_SIZE)).wrapping_sub(0x10));
                        if (threshold as i64) < (v0 as i64) {
                            break;
                        }
                        v1 = rd32(c, v1.wrapping_add(FREE_PREV));
                    }
                    if c.lhu(v1) != 0x4253 {
                        t1 = v1;
                        let sz = rd32(c, t1.wrapping_add(BLK_SIZE));
                        threshold = sx(sz.wrapping_sub(0x10));
                        v1 = rd32(c, v1.wrapping_add(FREE_PREV));
                    } else {
                        break 'walk2 t1;
                    }
                }
            } else {
                'walk1: {
                    let mut v1 = rd32(c, cls.wrapping_add(CLS_NEXT));
                    let sz_first = sx(rd32(c, v1.wrapping_add(BLK_SIZE)).wrapping_sub(0x10));
                    if !((threshold as i64) < (sz_first as i64)) {
                        v1 = rd32(c, v1.wrapping_add(FREE_NEXT));
                    } else if c.lhu(v1) == 0x4253 {
                        break 'walk1 t1;
                    } else {
                        t1 = v1;
                        let sz = rd32(c, t1.wrapping_add(BLK_SIZE));
                        threshold = sx(sz.wrapping_sub(0x10));
                        v1 = rd32(c, v1.wrapping_add(FREE_NEXT));
                    }
                    loop {
                        loop {
                            let v0 = sx(rd32(c, v1.wrapping_add(BLK_SIZE)).wrapping_sub(0x10));
                            if (threshold as i64) < (v0 as i64) {
                                break;
                            }
                            v1 = rd32(c, v1.wrapping_add(FREE_NEXT));
                        }
                        if c.lhu(v1) != 0x4253 {
                            t1 = v1;
                            let sz = rd32(c, t1.wrapping_add(BLK_SIZE));
                            threshold = sx(sz.wrapping_sub(0x10));
                            v1 = rd32(c, v1.wrapping_add(FREE_NEXT));
                        } else {
                            break 'walk1 t1;
                        }
                    }
                }
            };
            s0_res
        };
        if found == 0 {
            let cb = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_OOM_HOOK));
            if cb != 0 {
                let r = call_full(c, cb as u32, [0, sx(size_low), flags, 0, 0, 0, 0, 0])?;
                retry = sx(r as u32);
            }
        } else {
            let free_prev = rd32(c, found.wrapping_add(FREE_PREV));
            let free_next = rd32(c, found.wrapping_add(FREE_NEXT));
            let a1_size = c.lw(found.wrapping_add(BLK_SIZE));
            let mut rest: u64 = 0;
            wr32(c, free_prev.wrapping_add(FREE_NEXT), free_next);
            wr32(c, free_next.wrapping_add(FREE_PREV), free_prev);
            wr16(c, found, 0x424f);
            let blk_first = (c.lhu(found.wrapping_add(BLK_FLAGS)) as u16) & 0xbfff;
            wr16(c, found.wrapping_add(BLK_FLAGS), blk_first);
            let pnext = rd32(c, found.wrapping_add(BLK_NEXT));
            let pprev = rd32(c, found.wrapping_add(BLK_PREV));
            let a0_fit = sx(offset_low);
            let v0_fit = if back {
                rest = sx(found);
                sx(found
                    .wrapping_add(a1_size as u32)
                    .wrapping_sub(nb as u32)
                    .wrapping_add(offset_low))
            } else {
                sx(found
                    .wrapping_add(align_slack as u32)
                    .wrapping_add(offset_low))
            };
            let v1_fit = !s3;
            let alloc_low = ((v0_fit & v1_fit) as u32).wrapping_sub(a0_fit as u32);
            allocation = sx(alloc_low);
            let new_node = sx(alloc_low.wrapping_sub(0x10));
            let a0_diff = sx((a1_size as u32).wrapping_sub(need as u32));
            let split_mask = sx((s4 as u32).wrapping_add(0x30));
            wr32(c, alloc_low.wrapping_sub(8), pnext);
            let split = (split_mask as i64) < (a0_diff as i64);
            wr32(c, alloc_low.wrapping_sub(4), pprev);
            if !split {
                let n = new_node as u32;
                let v0n = rd32(c, n.wrapping_add(BLK_NEXT));
                wr32(c, v0n.wrapping_add(BLK_PREV), n);
                let v1n = rd32(c, n.wrapping_add(BLK_PREV));
                wr32(c, v1n.wrapping_add(BLK_NEXT), n);
                init_allocated_block(c, new_node, flags, size_low, cls)?;
            } else if back {
                let node = rest;
                let n = node as u32;
                let v0n = rd32(c, n.wrapping_add(BLK_NEXT));
                wr32(c, v0n.wrapping_add(BLK_PREV), new_node as u32);
                let v0b = rd32(c, n.wrapping_add(BLK_NEXT));
                wr32(c, alloc_low.wrapping_sub(4), n);
                wr32(c, alloc_low.wrapping_sub(8), v0b);
                let t1 = rd32(c, n.wrapping_add(BLK_PREV));
                call_full(
                    c,
                    MEM_INIT_BLOCK_HEADER,
                    [sx(n), 0, 0, 0, 0, sx(t1), new_node, 0],
                )?;
                let (a2, a3, diff) = find_insert_slot(c, cls, sx(sentinel), node);
                link_free_block(c, node, diff, a2, a3);
                init_allocated_block(c, new_node, flags, size_low, cls)?;
            } else {
                let v0a = sx(alloc_low.wrapping_add(nb as u32));
                let a0_next = rd32(c, (new_node as u32).wrapping_add(BLK_NEXT));
                let v1mask = !s4;
                let v0sum = sx((v0a as u32).wrapping_add(s4 as u32));
                let s1 = v0sum & v1mask;
                let s1_low = s1 as u32;
                wr32(c, a0_next.wrapping_add(BLK_PREV), s1_low);
                let v0_prev = rd32(c, (new_node as u32).wrapping_add(BLK_PREV));
                wr32(c, v0_prev.wrapping_add(BLK_NEXT), new_node as u32);
                let t2 = rd32(c, alloc_low.wrapping_sub(8));
                call_full(
                    c,
                    MEM_INIT_BLOCK_HEADER,
                    [s1, 0, 0, 0, 0, new_node, sx(t2), 0],
                )?;
                let (a2, a3, diff) = find_insert_slot(c, cls, sx(sentinel), s1);
                link_free_block(c, s1, diff, a2, a3);
                wr32(c, (new_node as u32).wrapping_add(BLK_NEXT), s1_low);
                init_allocated_block(c, new_node, flags, size_low, cls)?;
            }
        }
        if c.lw(cls.wrapping_add(CLS_LOCKED)) != 0 {
            call_full(
                c,
                EA_MUTEX_UNLOCK,
                [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
            )?;
        }
        if retry == 1 {
            continue;
        }
        return Ok(allocation);
    }
}

// --- DLHeap_InitState (0x0031e260). ------------------------------------------------------------

/// `void *DLHeap_InitState(void *heap, ...)` (0x31e260): thread the heap header's 95 free-list
/// nodes from `heap+0x38` (each node's `+8`/`+0xc` links point at itself), publish the dlmalloc
/// defaults (`max_fast`, `trim_threshold`, `top_pad`, `mmap_threshold`, `pagesize`, `sbrked_mem`,
/// `top`) and return the last `v0` the old body left (0x1000).
pub fn dlheap_init_state(c: &mut Cpu, heap_full: u64) -> u64 {
    let heap = heap_full as u32;
    let mut v0: u64 = sx(heap.wrapping_add(0x38));
    let mut v1: u64 = 0x5e;
    loop {
        wr32(c, (v0 as u32).wrapping_add(0xc), v0 as u32);
        v1 = sx((v1 as u32).wrapping_sub(1));
        wr32(c, (v0 as u32).wrapping_add(0x8), v0 as u32);
        let more = (v1 as i64) >= 0;
        v0 = sx((v0 as u32).wrapping_add(8));
        if !more {
            break;
        }
    }
    let max_fast = (c.lw(heap) as u32 & 0x3) | 0x50;
    let top_word = (c.lw(heap.wrapping_add(0x360)) as u32) | 1;
    let first = sx(heap.wrapping_add(0x38));
    wr32(c, heap.wrapping_add(0x34c), 0x4_0000);
    wr32(c, heap.wrapping_add(0x35c), 0x1000);
    wr32(c, heap.wrapping_add(0x344), 0x8000);
    wr32(c, heap.wrapping_add(0x360), top_word);
    wr32(c, heap, max_fast);
    wr32(c, heap.wrapping_add(0x30), first as u32);
    wr32(c, heap.wrapping_add(0x348), 0);
    wr32(c, heap.wrapping_add(0x354), 0);
    0x1000
}

// --- DLHeap_SysTrim (0x0031e6d8). --------------------------------------------------------------

/// `int DLHeap_SysTrim(DLHeapList *heap, int pad, mstate av)` (0x31e6d8): dlmalloc `systrim`.
/// Reads the top chunk size and page size, asks `__divdi3`/`__muldi3` for the trimmable extra,
/// probes the break with `DLHeap_MoreCore(heap, 0)`, shrinks and re-reads it, and updates
/// `av->sbrked_mem` and `av->top->size` when bytes were released. Returns 1 on release, else 0.
pub fn dlheap_sys_trim(c: &mut Cpu, heap_full: u64, pad: u64, av_full: u64) -> R<u64> {
    let av = av_full as u32;
    let pad_low = (pad as u32) as u64;
    let top = c.lw(av.wrapping_add(AV_TOP));
    let pagesize = c.lw(av.wrapping_add(AV_PAGESIZE));
    let size_word = c.lw((top as u32).wrapping_add(4));
    let pagesize_m1 = sx((pagesize as u32).wrapping_sub(1));
    let top_size = ((size_word & 0xffff_ffff_ffff_fffc) << 32) >> 32;
    let pagesize_m1_z = (pagesize_m1 << 32) >> 32;
    let pagesize_z = (pagesize << 32) >> 32;
    let after_pad = top_size.wrapping_sub(pad_low);
    let overhead = pagesize_m1_z.wrapping_sub(0x10);
    let div_arg = after_pad.wrapping_add(overhead);
    let q = call_full(c, FUNC_DIVDI3, [div_arg, pagesize_z, 0, 0, 0, 0, 0, 0])?;
    let extra = call_full(
        c,
        FUNC_MULDI3,
        [q.wrapping_sub(1), pagesize_z, 0, 0, 0, 0, 0, 0],
    )?;
    if (extra as i64) <= 0 {
        return Ok(0);
    }
    let current_brk = call_full(c, DLHEAP_MORE_CORE, [heap_full, 0, 0, 0, 0, 0, 0, 0])?;
    let top_size_sx = ((top_size << 32) as i64 >> 32) as u64;
    let reloaded_top = c.lw(av.wrapping_add(AV_TOP));
    let top_end = sx((reloaded_top as u32).wrapping_add(top_size_sx as u32));
    if current_brk != top_end {
        return Ok(0);
    }
    call_full(
        c,
        DLHEAP_MORE_CORE,
        [heap_full, 0u64.wrapping_sub(extra), 0, 0, 0, 0, 0, 0],
    )?;
    let new_brk = call_full(c, DLHEAP_MORE_CORE, [heap_full, 0, 0, 0, 0, 0, 0, 0])?;
    let failed = new_brk == 0xffff_ffff_ffff_ffffu64;
    let released = sx((current_brk as u32).wrapping_sub(new_brk as u32));
    if failed {
        return Ok(0);
    }
    if released == 0 {
        return Ok(0);
    }
    let new_top_size = ((top_size.wrapping_sub(released) | 1) << 32) as i64 >> 32;
    let released_sx = (released << 32) as i64 >> 32;
    let sbrked = c.lw(av.wrapping_add(AV_SBRKED));
    let new_sbrked = sx((sbrked as u32).wrapping_sub(released_sx as u32));
    let top_ptr = c.lw(av.wrapping_add(AV_TOP));
    wr32(c, av.wrapping_add(AV_SBRKED), new_sbrked as u32);
    wr32(c, (top_ptr as u32).wrapping_add(4), new_top_size as u32);
    Ok(1)
}

// --- DLHeap_Realloc (0x0031f018). --------------------------------------------------------------

fn realloc_enomem(c: &mut Cpu) -> R<u64> {
    let reent = call_full(c, DLHEAP_GETREENT, [0, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, reent as u32, DLHEAP_ENOMEM);
    Ok(0)
}

/// `void *DLHeap_Realloc(DLHeap *heap, void *oldmem, unsigned int bytes)` (0x31f018): dlmalloc
/// `realloc`. A null `oldmem` is a plain malloc; a too-large request or an mmapped chunk sets
/// `ENOMEM` and returns null. Otherwise (nb = the request as a chunk size) the chunk is kept
/// when big enough, grows into the top chunk or an adjacent free next chunk (unlinked), or is
/// moved (malloc, copy, free; a malloc returning the next chunk is merged in place). A kept
/// chunk gives back a tail of 16 bytes or more through `DLHeap_Free`.
pub fn dlheap_realloc(c: &mut Cpu, heap: u64, oldmem: u64, bytes: u64) -> R<u64> {
    let a3_av = c.lw(heap as u32);
    if oldmem == 0 {
        return call_full(c, DLHEAP_MALLOC, [heap, bytes, 0, 0, 0, 0, 0, 0]);
    }
    if 0xffff_ffff_ffff_ffdfu64 < bytes {
        return realloc_enomem(c);
    }
    let v1 = sx((bytes as u32).wrapping_add(0x13));
    let nb: u64 = if v1 < 0x10 {
        0x10
    } else {
        v1 & 0xffff_ffff_ffff_fff0u64
    };
    let a2_old = c.lw((oldmem as u32).wrapping_sub(4));
    let s4 = sx((oldmem as u32).wrapping_sub(8));
    let mmapped = (a2_old & 2) != 0;
    let s2 = a2_old & 0xffff_ffff_ffff_fffcu64;
    if mmapped {
        return realloc_enomem(c);
    }
    let mut kept: u64 = 0;
    let s0_next: u64;
    'split: {
        if s2 >= nb {
            kept = s2;
            break 'split;
        }
        let av_top = c.lw((a3_av as u32).wrapping_add(AV_TOP));
        s0_next = sx((s4 as u32).wrapping_add(s2 as u32));
        let mut move_now = false;
        if s0_next != av_top {
            let next_size = c.lw((s0_next as u32).wrapping_add(4));
            let probe =
                sx((s0_next as u32).wrapping_add((next_size & 0xffff_ffff_ffff_fffeu64) as u32));
            let mut v1p = c.lw((probe as u32).wrapping_add(4));
            v1p ^= 1;
            v1p &= 1;
            let next_inuse = v1p == 0;
            let next_aligned = next_size & 0xffff_ffff_ffff_fffcu64;
            if next_inuse {
                move_now = true;
            } else {
                let combined = sx((s2 as u32).wrapping_add(next_aligned as u32));
                if combined < nb {
                    move_now = true;
                } else {
                    let bk = c.lw((s0_next as u32).wrapping_add(0xc));
                    let fd = c.lw((s0_next as u32).wrapping_add(8));
                    wr32(c, (fd as u32).wrapping_add(0xc), bk as u32);
                    wr32(c, (bk as u32).wrapping_add(8), fd as u32);
                    kept = combined;
                    break 'split;
                }
            }
        } else {
            let top_size = c.lw((s0_next as u32).wrapping_add(4)) & 0xffff_ffff_ffff_fffcu64;
            let threshold = sx((nb as u32).wrapping_add(0x10));
            let combined = sx((s2 as u32).wrapping_add(top_size as u32));
            if combined < threshold {
                move_now = true;
            } else {
                let new_old_size = (a2_old & 1) | nb;
                let new_top = sx((s4 as u32).wrapping_add(nb as u32));
                let rem_size = sx((combined as u32).wrapping_sub(nb as u32)) | 1;
                wr32(c, (oldmem as u32).wrapping_sub(4), new_old_size as u32);
                wr32(c, (a3_av as u32).wrapping_add(AV_TOP), new_top as u32);
                wr32(c, (new_top as u32).wrapping_add(4), rem_size as u32);
                return Ok(oldmem);
            }
        }
        if move_now {
            let req = sx((nb as u32).wrapping_sub(0xf));
            let newmem = call_full(c, DLHEAP_MALLOC, [heap, req, 0, 0, 0, 0, 0, 0])?;
            if newmem == 0 {
                return Ok(0);
            }
            let s6 = sx((newmem as u32).wrapping_sub(8));
            let new_chunk_size = c.lw((newmem as u32).wrapping_sub(4));
            let new_aligned = new_chunk_size & 0xffff_ffff_ffff_fffcu64;
            if s6 == s0_next {
                kept = sx((new_aligned as u32).wrapping_add(s2 as u32));
                break 'split;
            }
            let copysize = sx((s2 as u32).wrapping_sub(4));
            let ncopies = sx((copysize as u32) >> 2);
            if ncopies < 0xa {
                let old_low = oldmem as u32;
                let new_low = newmem as u32;
                let mut v1w = c.lw(old_low);
                let done1 = ncopies < 5;
                wr32(c, new_low, v1w as u32);
                let v0w = c.lw(old_low.wrapping_add(4));
                wr32(c, new_low.wrapping_add(4), v0w as u32);
                v1w = c.lw(old_low.wrapping_add(8));
                wr32(c, new_low.wrapping_add(8), v1w as u32);
                if !done1 {
                    let v0a = c.lw(old_low.wrapping_add(0xc));
                    let done2 = ncopies < 7;
                    wr32(c, new_low.wrapping_add(0xc), v0a as u32);
                    let v1a = c.lw(old_low.wrapping_add(0x10));
                    wr32(c, new_low.wrapping_add(0x10), v1a as u32);
                    if !done2 {
                        let v0b = c.lw(old_low.wrapping_add(0x14));
                        let done3 = ncopies < 9;
                        wr32(c, new_low.wrapping_add(0x14), v0b as u32);
                        let v1b = c.lw(old_low.wrapping_add(0x18));
                        wr32(c, new_low.wrapping_add(0x18), v1b as u32);
                        if !done3 {
                            let v0c = c.lw(old_low.wrapping_add(0x1c));
                            wr32(c, new_low.wrapping_add(0x1c), v0c as u32);
                            let v1c = c.lw(old_low.wrapping_add(0x20));
                            wr32(c, new_low.wrapping_add(0x20), v1c as u32);
                        }
                    }
                }
            } else {
                call_full(c, DLHEAP_MEMCPY, [newmem, oldmem, copysize, 0, 0, 0, 0, 0])?;
            }
            call_full(c, DLHEAP_FREE, [heap, oldmem, 0, 0, 0, 0, 0, 0])?;
            return Ok(sx((s6 as u32).wrapping_add(8)));
        }
    }
    let rem = sx((kept as u32).wrapping_sub(nb as u32));
    let old_size_word = c.lw((s4 as u32).wrapping_add(4));
    if rem < 0x10 {
        let next_chunk = sx((s4 as u32).wrapping_add(kept as u32));
        let new_size = (old_size_word & 1) | kept;
        wr32(c, (s4 as u32).wrapping_add(4), new_size as u32);
        let v1 = c.lw((next_chunk as u32).wrapping_add(4)) | 1;
        wr32(c, (next_chunk as u32).wrapping_add(4), v1 as u32);
    } else {
        let rem_node = sx((s4 as u32).wrapping_add(nb as u32));
        let rem_size = rem | 1;
        let end_chunk = sx((rem_node as u32).wrapping_add(rem as u32));
        let new_old_size = (old_size_word & 1) | nb;
        let rem_ptr = sx((rem_node as u32).wrapping_add(8));
        wr32(c, (s4 as u32).wrapping_add(4), new_old_size as u32);
        wr32(c, (rem_node as u32).wrapping_add(4), rem_size as u32);
        let v0 = c.lw((end_chunk as u32).wrapping_add(4)) | 1;
        wr32(c, (end_chunk as u32).wrapping_add(4), v0 as u32);
        call_full(c, DLHEAP_FREE, [heap, rem_ptr, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(sx((s4 as u32).wrapping_add(8)))
}

// --- Adapters. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_mem_heap_alloc_aligned(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg64(c, 1);
    let align = arg64(c, 2);
    let offset = arg64(c, 3);
    let flags = arg64(c, 4);
    let r = mem_heap_alloc_aligned(c, size, align, offset, flags);
    done_u64(c, ra, r);
}

fn a_dlheap_init_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let v = dlheap_init_state(c, heap);
    done_u64(c, ra, Ok(v));
}

fn a_dlheap_sys_trim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let pad = arg64(c, 1);
    let av = arg64(c, 2);
    let r = dlheap_sys_trim(c, heap, pad, av);
    done_u64(c, ra, r);
}

fn a_dlheap_realloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let old = arg64(c, 1);
    let bytes = arg64(c, 2);
    let r = dlheap_realloc(c, heap, old, bytes);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_2a10,
        a_mem_heap_alloc_aligned,
        "MEM_HeapAllocAligned",
    ),
    (0x0031_e260, a_dlheap_init_state, "DLHeap_InitState"),
    (0x0031_e6d8, a_dlheap_sys_trim, "DLHeap_SysTrim"),
    (0x0031_f018, a_dlheap_realloc, "DLHeap_Realloc"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, S1, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `cubicspline_6`).
    const GATE: u32 = DATA + 0x4240;
    const MAGIC: u32 = 0x5e29_0010;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x400;
    const ERRNO: u32 = F + 0x25000;

    const CFG_LOCK: u32 = 0x00;
    const CFG_UNLOCK: u32 = 0x08;
    const CFG_OVERHEAD: u32 = 0x10;
    const CFG_UNWIND: u32 = 0x18;
    const CFG_CB_COUNT: u32 = 0x1c;
    const CFG_CB_MODE: u32 = 0x20;
    const CFG_CB_RET: u32 = 0x28;
    const CFG_CB_CLS: u32 = 0x30;
    const CFG_CB_NODE: u32 = 0x34;
    const CFG_SYS_R1: u32 = 0x40;
    const CFG_SYS_R2: u32 = 0x48;
    const CFG_SYS_MC_IDX: u32 = 0x50;
    const CFG_SYS_MC: u32 = 0x58;
    const CFG_MALLOC_RET: u32 = 0x80;
    const CFG_REENT: u32 = 0x88;

    // MEM_HeapAllocAligned fixture addresses.
    const HA_CLS: u32 = F + 0x10000;
    const HA_N1: u32 = F + 0x11000;
    const HA_N2: u32 = F + 0x11100;
    const HA_N3: u32 = F + 0x11200;
    const HA_N4: u32 = F + 0x11300;
    const HA_MUTEX: u32 = F + 0x12300;
    const HA_SLOT: u32 = 5;

    // DLHeapRealloc fixture addresses.
    const RA_HEAP: u32 = F + 0x22000;
    const RA_AV: u32 = F + 0x22100;
    const RA_NODE: u32 = F + 0x22200;
    const RA_TOP: u32 = F + 0x23000;
    const RA_NEWNODE: u32 = F + 0x24000;

    // DLHeapSysTrim fixture addresses.
    const ST_HEAP: u32 = F + 0x30000;
    const ST_AV: u32 = F + 0x30100;
    const ST_TOP: u32 = F + 0x30200;

    // DLHeapInitState fixture address.
    const IS_HEAP: u32 = F + 0x38000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let _ = fakes::machine(c, seed, salt, 0);
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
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

    // --- Gated fakes. --------------------------------------------------------------------------

    fn fake_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_lock), ssx3_ee::s14::f_003e5700__generated);
        }
        if c.bus.read32(CFG + CFG_UNWIND) == EA_MUTEX_LOCK {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_LOCK);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_unlock),
                ssx3_ee::s14::f_003e5760__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) == EA_MUTEX_UNLOCK {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_UNLOCK);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_overhead(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_overhead),
                ssx3_ee::s06::f_00252960__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) == MEM_GET_HEAP_BLOCK_OVERHEAD {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_OVERHEAD);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_init_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_init_block),
                ssx3_ee::s06::f_002516d0__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) == MEM_INIT_BLOCK_HEADER {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        let a0 = c.g[A0][0] as u32;
        c.sw(a0.wrapping_add(0xc), c.g[T1][0]);
        c.sh(a0, 0x424d);
        let v = sx((c.g[A2][0] as u32).wrapping_add(0x10));
        c.sh(a0.wrapping_add(2), c.g[T0][0]);
        c.sw(a0.wrapping_add(8), c.g[T2][0]);
        c.sw(a0.wrapping_add(4), c.g[A2][0]);
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_oom(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_oom), ssx3_ee::s10::f_0031f018__generated);
        }
        if c.bus.read32(CFG + CFG_UNWIND) == 0x0031_f018 {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        let n = c.bus.read32(CFG + CFG_CB_COUNT);
        c.bus.write32(CFG + CFG_CB_COUNT, n.wrapping_add(1));
        if c.bus.read32(CFG + CFG_CB_MODE) == 1 && n == 0 {
            let cls = c.bus.read32(CFG + CFG_CB_CLS);
            let node = c.bus.read32(CFG + CFG_CB_NODE);
            c.bus.write32(cls + 0x20, node);
            c.bus.write32(node + 0x10, node);
            c.bus.write32(node + 0x14, node);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_CB_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_div(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_div), ssx3_ee::s15::f_0040fcb0__generated);
        }
        if c.bus.read32(CFG + CFG_UNWIND) == FUNC_DIVDI3 {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SYS_R1);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mul(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_mul), ssx3_ee::s15::f_004114d0__generated);
        }
        if c.bus.read32(CFG + CFG_UNWIND) == FUNC_MULDI3 {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SYS_R2);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_more_core(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_more_core),
                ssx3_ee::s10::f_0031ffd8__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) == DLHEAP_MORE_CORE {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        let n = c.bus.read32(CFG + CFG_SYS_MC_IDX);
        c.bus.write32(CFG + CFG_SYS_MC_IDX, n.wrapping_add(1));
        c.g[V0][0] = c.bus.read64(CFG + CFG_SYS_MC + ((n & 3) << 3));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_malloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_malloc),
                ssx3_ee::s10::f_0031e818__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) == DLHEAP_MALLOC {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_MALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s10::f_0031ed60__generated);
        }
        if c.bus.read32(CFG + CFG_UNWIND) == DLHEAP_FREE {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) == DLHEAP_MEMCPY {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        let d = c.g[A0][0] as u32;
        let s = c.g[A1][0] as u32;
        let n = c.g[A2][0] as u32;
        for i in 0..n {
            let b = c.bus.read8(s.wrapping_add(i));
            c.bus.write8(d.wrapping_add(i), b);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_getreent(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_getreent),
                ssx3_ee::s15::f_00415fb8__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UNWIND) == DLHEAP_GETREENT {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_REENT);
        c.pc = c.g[RA][0] as u32;
    }

    fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
                fake_lock,
                prev_cell(fake_lock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
                fake_unlock,
                prev_cell(fake_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252960),
                fake_overhead,
                prev_cell(fake_overhead),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002516D0),
                fake_init_block,
                prev_cell(fake_init_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031F018),
                fake_oom,
                prev_cell(fake_oom),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040FCB0),
                fake_div,
                prev_cell(fake_div),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004114D0),
                fake_mul,
                prev_cell(fake_mul),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031FFD8),
                fake_more_core,
                prev_cell(fake_more_core),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031E818),
                fake_malloc,
                prev_cell(fake_malloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031ED60),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00415FB8),
                fake_getreent,
                prev_cell(fake_getreent),
            );
        });
    }

    // --- MEM_HeapAllocAligned. -----------------------------------------------------------------
    // Branches reached by the fixture (modes 0..11 across seeds):
    //  - mode 0: negative 64-bit size early return; default vs explicit heap word (`T0` or
    //    `GP-0x278`), locked/unlocked class mutexes.
    //  - modes 1..8 (the existing allocator heap shapes, shifted into the private range):
    //    top/plain walks, backward FP walk, split/no-split, class alignment mask, both
    //    alignment-mask sources, forward/backward free-list insert bisect loops, the common
    //    block-header call, and the empty-walk/OOM-null fail path.
    //  - mode 9: empty walk with no OOM hook.
    //  - mode 10: empty walk with OOM hook returning 0 (no retry).
    //  - mode 11: empty walk, OOM hook returning 1 once and adding a free block -> retry loop,
    //    then no-split success.
    //  - CFG_UNWIND selects an unwind at lock/unlock/overhead/init-header/OOM calls for some
    //    seeds.
    // Not reached: the long-chain insert shapes and the plain FP scan's non-terminating loop
    // (the fixture's sentinel bounds it), and events at loop back edges (native code charges
    // no cycles, so none are due at 60 Hz).

    fn write_filled(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, 0x5151_0000u32.wrapping_add(v));
    }

    fn build_alloc_heap(c: &mut Cpu, mode: u32, locked: bool, t0_src: bool, t0_high: u64) -> u64 {
        for w in 0..0x40u32 {
            write_filled(c, HA_N1 + 4 * w, 0x1000 + w);
            write_filled(c, HA_N2 + 4 * w, 0x2000 + w);
            write_filled(c, HA_N3 + 4 * w, 0x3000 + w);
            write_filled(c, HA_N4 + 4 * w, 0x4000 + w);
            write_filled(c, HA_CLS + 4 * w, 0x5000 + w);
        }
        let n3size = match mode {
            3 | 4 => 0x80,
            8 => 0xd0,
            _ => 0xc0,
        };
        c.bus.write16(HA_N1, 0x4246);
        c.bus.write32(HA_N1 + 0x4, 0x40);
        c.bus.write32(HA_N1 + 0x10, HA_N2);
        c.bus.write32(HA_N1 + 0x14, 0);
        c.bus.write16(HA_N2, 0x4246);
        c.bus.write32(HA_N2 + 0x4, 0x50);
        c.bus.write32(HA_N2 + 0x10, HA_N3);
        c.bus.write32(HA_N2 + 0x14, HA_N1);
        c.bus.write16(HA_N3, 0x4246);
        c.bus.write32(HA_N3 + 0x4, n3size);
        c.bus.write32(HA_N3 + 0x10, HA_N4);
        c.bus.write32(HA_N3 + 0x14, HA_N2);
        c.bus.write16(HA_N4, 0x4253);
        c.bus.write32(HA_N4 + 0x4, 0x100);
        c.bus.write32(HA_N4 + 0x10, 0);
        c.bus.write32(HA_N4 + 0x14, HA_N3);
        c.bus
            .write32(HA_CLS + 0x20, if mode == 1 { HA_N4 } else { HA_N1 });
        c.bus.write32(
            HA_CLS + 0x24,
            if mode == 2 || mode == 7 { HA_N4 } else { HA_N1 },
        );
        c.bus.write32(HA_CLS + 0x28, 0x10);
        c.bus.write32(HA_CLS + 0x2c, 0x20);
        c.bus.write32(HA_CLS + 0x30, 0x10);
        c.bus.write32(HA_CLS + 0x38, locked as u32);
        c.bus.write32(HA_CLS + 0x3c, HA_MUTEX);
        c.bus.write32(MEM_HEAP_TABLE + 4 * HA_SLOT, HA_CLS);
        let flags_low = match mode {
            0 | 1 | 3 | 4 | 6 => 0x200u32,
            2 => 0x100,
            5 => 0,
            7 => 0x300,
            _ => 0x600,
        };
        let s6_low = HA_SLOT | flags_low;
        let flags_full = (s6_low as u64) | t0_high;
        c.bus.write32(GAME_GP - 0x278, s6_low);
        c.bus.write32(GAME_GP - 0x274, 0);
        c.g[T0][0] = if t0_src { flags_full } else { 0 };
        c.g[S1][0] = 0;
        c.g[A0][0] = (F + 0x900) as u64;
        c.g[A1][0] = if mode == 0 {
            0xffff_ffff_ffff_ffff
        } else {
            0x40
        };
        c.g[A2][0] = if mode == 4 || mode == 8 { 0 } else { 8 };
        c.g[A3][0] = 0x20u64
            | if t0_src {
                0xdead_0000_0000_0000u64
            } else {
                0u64
            };
        flags_full
    }

    fn build_alloc_fail(c: &mut Cpu, mode: u32, t0_src: bool, t0_high: u64) -> u64 {
        for w in 0..0x40u32 {
            write_filled(c, HA_CLS + 4 * w, 0x5000 + w);
            write_filled(c, HA_N1 + 4 * w, 0x1000 + w);
            write_filled(c, HA_N4 + 4 * w, 0x4000 + w);
        }
        c.bus.write16(HA_N4, 0x4253);
        c.bus.write32(HA_N4 + 0x4, 0x100);
        c.bus.write32(HA_N4 + 0x10, 0);
        c.bus.write32(HA_N4 + 0x14, 0);
        c.bus.write16(HA_N1, 0x4246);
        c.bus.write32(HA_N1 + 0x4, 0x80);
        c.bus.write32(HA_N1 + 0x8, HA_N4);
        c.bus.write32(HA_N1 + 0xc, HA_N4);
        c.bus.write32(HA_N1 + 0x10, HA_N1);
        c.bus.write32(HA_N1 + 0x14, HA_N1);
        c.bus.write32(HA_CLS + 0x20, HA_N4);
        c.bus.write32(HA_CLS + 0x24, HA_N4);
        c.bus.write32(HA_CLS + 0x28, 0x10);
        c.bus.write32(HA_CLS + 0x2c, 0x20);
        c.bus.write32(HA_CLS + 0x30, 0x10);
        c.bus.write32(HA_CLS + 0x38, 0);
        c.bus.write32(HA_CLS + 0x3c, HA_MUTEX);
        c.bus.write32(MEM_HEAP_TABLE + 4 * HA_SLOT, HA_CLS);
        let s6_low = HA_SLOT;
        let flags_full = (s6_low as u64) | t0_high;
        c.bus.write32(GAME_GP - 0x278, s6_low);
        c.bus
            .write32(GAME_GP - 0x274, if mode >= 10 { 0x0031_f018 } else { 0 });
        c.g[T0][0] = if t0_src { flags_full } else { 0 };
        c.g[S1][0] = 0;
        c.g[A0][0] = (F + 0x900) as u64;
        c.g[A1][0] = 0x40;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        flags_full
    }

    fn alloc_unwind(seed: u32) -> u32 {
        match seed % 13 {
            0 => EA_MUTEX_LOCK,
            1 => EA_MUTEX_UNLOCK,
            2 => MEM_GET_HEAP_BLOCK_OVERHEAD,
            3 => MEM_INIT_BLOCK_HEADER,
            4 => 0x0031_f018,
            _ => 0,
        }
    }

    fn mem_alloc_fixture(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x252a10, 0x0025_2a10);
        install();
        let shape = seed % 12;
        let t0_src = (seed / 12) % 2 == 1;
        let locked = (seed / 24) % 2 == 1;
        let t0_high = if t0_src && (seed / 48) % 2 == 1 {
            0x1234_5678_0000_0000u64
        } else {
            0
        };
        put64(c, CFG + CFG_LOCK, 0x1111_2222_3333_4444);
        put64(c, CFG + CFG_UNLOCK, 0x5555_6666_7777_8888);
        put64(c, CFG + CFG_OVERHEAD, 0x10);
        put32(c, CFG + CFG_UNWIND, alloc_unwind(seed));
        put32(c, CFG + CFG_CB_COUNT, 0);
        put64(c, CFG + CFG_CB_RET, 0);
        put32(c, CFG + CFG_CB_CLS, HA_CLS);
        put32(c, CFG + CFG_CB_NODE, HA_N1);
        if shape == 0 || (1..=8).contains(&shape) {
            let _ = build_alloc_heap(c, shape, locked, t0_src, t0_high);
        } else {
            put32(c, CFG + CFG_CB_MODE, if shape == 11 { 1 } else { 0 });
            put64(c, CFG + CFG_CB_RET, if shape == 11 { 1 } else { 0 });
            let _ = build_alloc_fail(c, shape, t0_src, t0_high);
        }
    }

    pair!(
        old_mem_heap_alloc_aligned,
        new_mem_heap_alloc_aligned,
        ssx3_ee::s06::f_00252a10__generated,
        a_mem_heap_alloc_aligned
    );

    #[test]
    fn mem_heap_alloc_aligned_boundary() {
        fakes::boundary(
            old_mem_heap_alloc_aligned,
            new_mem_heap_alloc_aligned,
            144,
            &|c, seed| mem_alloc_fixture(c, seed),
        );
    }

    // --- DLHeap_InitState. ---------------------------------------------------------------------
    // Branches: straight-line 95-node thread loop, `heap` low 32-bit address with high garbage,
    // initial word low two bits 0..3, initial top word with odd/even low bit (OR 1). No calls.

    pair!(
        old_dlheap_init_state,
        new_dlheap_init_state,
        ssx3_ee::s10::f_0031e260__generated,
        a_dlheap_init_state
    );

    #[test]
    fn dlheap_init_state_boundary() {
        fakes::boundary_mapped(
            old_dlheap_init_state,
            new_dlheap_init_state,
            16,
            &|c, seed| {
                base(c, seed, 0x31e260, 0x0031_e260);
                for i in 0..0x100u32 {
                    put32(
                        c,
                        IS_HEAP + 4 * i,
                        0x5555_0000u32
                            .wrapping_add(seed.wrapping_mul(0x9e37))
                            .wrapping_add(i.wrapping_mul(0x1021)),
                    );
                }
                put32(c, IS_HEAP, 0x1234_5600 | (seed % 4));
                put32(
                    c,
                    IS_HEAP + 0x360,
                    0xabcd_0000 | (seed.wrapping_mul(3) & 0xfffe),
                );
                let heap_full = (IS_HEAP as u64)
                    | if seed % 3 == 0 {
                        0xdead_beef_0000_0000u64
                    } else {
                        0u64
                    };
                c.g[A0][0] = heap_full;
                c.pc = 0x0031_e260;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DLHeap_SysTrim. -----------------------------------------------------------------------
    // Branches: every exit: extra <= 0 (no MoreCore), break moved (one MoreCore), shrink failed
    // (-1 from the third MoreCore), nothing released (third answer == break), and released
    // (updates sbrked_mem and top->size). Whole 64-bit ms forwarded to MoreCore, low-32 pad
    // zero-extension, pagesize/top_size masking, the two helper calls and all three MoreCore
    // argument sets including the whole negated extra; unwind at each callee.

    pair!(
        old_dlheap_sys_trim,
        new_dlheap_sys_trim,
        ssx3_ee::s10::f_0031e6d8__generated,
        a_dlheap_sys_trim
    );

    #[test]
    fn dlheap_sys_trim_boundary() {
        fakes::boundary(old_dlheap_sys_trim, new_dlheap_sys_trim, 60, &|c, seed| {
            base(c, seed, 0x31e6d8, 0x0031_e6d8);
            install();
            let shape = seed % 5;
            let pagesize = 0x1000u32;
            let top_size = 0x5000u32;
            let brk = ST_TOP.wrapping_add(top_size);
            let pad_low: u32 = match (seed / 5) % 4 {
                0 => 0,
                1 => 0x100,
                2 => 0x7fff_0000,
                _ => 0xffff_ff00,
            };
            let pad_full = (pad_low as u64)
                | if seed % 2 == 0 {
                    0x5555_0000_0000_0000u64
                } else {
                    0u64
                };
            put32(c, ST_AV + AV_TOP, ST_TOP);
            put32(c, ST_AV + AV_PAGESIZE, pagesize);
            put32(c, ST_AV + AV_SBRKED, 0x20000);
            put32(c, ST_TOP + 4, top_size | (seed & 3) as u32);
            put32(c, ST_AV + 0x100, 0x1111_0000 + seed);
            let r1: u64 = if seed % 3 == 0 {
                0x0000_0000_0000_2000
            } else {
                0x1234_5678_0000_2001
            };
            let r2: u64 = match shape {
                0 => {
                    if seed % 2 == 0 {
                        0
                    } else {
                        u64::MAX
                    }
                }
                _ => 0x100,
            };
            let release = if seed % 2 == 0 { 0x1000u32 } else { 0x2000u32 };
            let results: [u64; 4] = match shape {
                0 => [0, 0, 0, 0],
                1 => [brk.wrapping_add(0x1000) as u64, 0, 0, 0],
                2 => [brk as u64, brk as u64, u64::MAX, 0],
                3 => [brk as u64, brk as u64, brk as u64, 0],
                _ => [brk as u64, brk as u64, brk.wrapping_sub(release) as u64, 0],
            };
            put64(c, CFG + CFG_SYS_R1, r1);
            put64(c, CFG + CFG_SYS_R2, r2);
            put32(c, CFG + CFG_SYS_MC_IDX, 0);
            for (i, v) in results.iter().enumerate() {
                put64(c, CFG + CFG_SYS_MC + 8 * i as u32, *v);
            }
            put32(
                c,
                CFG + CFG_UNWIND,
                match seed % 11 {
                    0 => FUNC_DIVDI3,
                    1 => FUNC_MULDI3,
                    2 => DLHEAP_MORE_CORE,
                    _ => 0,
                },
            );
            let ms_full = (ST_HEAP as u64)
                | if seed % 4 == 0 {
                    0x1111_0000_0000_0000u64
                } else {
                    0u64
                };
            let av_full = (ST_AV as u64)
                | if seed % 5 == 0 {
                    0x2222_0000_0000_0000u64
                } else {
                    0u64
                };
            c.g[A0][0] = ms_full;
            c.g[A1][0] = pad_full;
            c.g[A2][0] = av_full;
            c.pc = 0x0031_e6d8;
        });
    }

    // --- DLHeap_Realloc. -----------------------------------------------------------------------
    // Branches reached (seed % 16 modes): null oldmem -> malloc; too-big (64-bit unsigned) and
    // mmapped -> ENOMEM (getreent + errno store); keep no-split and keep split (free tail);
    // grow into top; top too short -> move that fails malloc; move with small copy arms
    // ncopies < 5, 5..6, 7..8, == 9, and memcpy >= 10; adjacent malloc result merge; next free
    // enough (unlink) then tail split; next free too small -> move; zero-extended 0xfffffff0
    // tiny request2size arm; whole 64-bit oldmem/heap lanes forwarded to calls; unwind at
    // malloc/free/memcpy/getreent.
    // Not reached: a next-chunk probe whose freed chunk is followed by another free edge with
    // a non-top next pointer chain (the fixture uses one probe size); events at back edges.

    fn fill_region(c: &mut Cpu, base: u32, words: u32, seed: u32, tag: u32) {
        for i in 0..words {
            put32(
                c,
                base + 4 * i,
                tag.wrapping_add(seed.wrapping_mul(0x9e37))
                    .wrapping_add(i.wrapping_mul(0x1021)),
            );
        }
    }

    fn realloc_fixture(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x31f018, 0x0031_f018);
        install();
        let mode = seed % 16;
        let prev_bit = ((seed / 16) & 1) as u32;
        let (oldsize, bytes, extra_flags, kind): (u32, u64, u32, u32) = match mode {
            0 => (0x20, 0x55, 0, 0),
            1 => (0x20, 0xffff_ffff_ffff_fff0, 0, 1),
            2 => (0x20, 0x40, 2, 2),
            3 => (0x40, 0x2d, 0, 0),
            4 => (0x40, 0x18, 0, 0),
            5 => (0x20, 0x30, 0, 3),
            6 => (0x20, 0x30, 0, 4),
            7 => (0x10, 0x18, 0, 5),
            8 => (0x18, 0x18, 0, 5),
            9 => (0x24, 0x20, 0, 5),
            10 => (0x28, 0x20, 0, 5),
            11 => (0x44, 0x40, 0, 5),
            12 => (0x20, 0x20, 0, 6),
            13 => (0x20, 0x20, 0, 7),
            14 => (0x20, 0x30, 0, 8),
            _ => (0x20, 0x0000_0000_ffff_fff0u64, 0, 0),
        };
        fill_region(c, RA_NODE, 0x100, seed, 0x6060_0000);
        fill_region(c, RA_NEWNODE, 0x80, seed, 0x7070_0000);
        put32(c, RA_HEAP, RA_AV);
        put32(c, RA_AV + AV_TOP, RA_TOP);
        put32(c, RA_AV + 0x100, 0x1111_0000 + seed);
        put64(c, CFG + CFG_REENT, ERRNO as u64);
        put32(c, ERRNO, 0x5a5a_0001);
        let oldnode = RA_NODE;
        let newnode = RA_NEWNODE;
        let newmem = newnode.wrapping_add(8);
        let next = oldnode.wrapping_add(oldsize);
        put32(c, oldnode + 4, oldsize | extra_flags | prev_bit);
        match kind {
            0 => {
                put64(c, CFG + CFG_MALLOC_RET, 0x1234_5678_9abc_def0);
            }
            1 | 2 => {}
            3 => {
                put32(c, RA_AV + AV_TOP, next);
                put32(c, next + 4, 0x50);
            }
            4 => {
                put32(c, RA_AV + AV_TOP, next);
                put32(c, next + 4, 0x10);
                put64(c, CFG + CFG_MALLOC_RET, 0);
            }
            5 | 8 => {
                put64(c, CFG + CFG_MALLOC_RET, newmem as u64);
                put32(c, newnode + 4, 0x100);
                put32(c, next + 4, 0x40);
                let probe = next.wrapping_add(0x40);
                if kind == 5 {
                    put32(c, probe + 4, 1);
                } else {
                    put32(c, next + 4, 0x10);
                    put32(c, next.wrapping_add(0x10) + 4, 0);
                }
            }
            6 => {
                put32(c, next + 4, 0x40);
                put64(c, CFG + CFG_MALLOC_RET, next.wrapping_add(8) as u64);
            }
            7 => {
                put32(c, next + 4, 0x40);
                let probe = next.wrapping_add(0x40);
                put32(c, probe + 4, 0);
                put32(c, next + 8, oldnode.wrapping_add(0x200));
                put32(c, next + 0xc, oldnode.wrapping_add(0x210));
                put32(c, oldnode.wrapping_add(0x200) + 0xc, 0);
                put32(c, oldnode.wrapping_add(0x210) + 8, 0);
            }
            _ => {}
        }
        put32(
            c,
            CFG + CFG_UNWIND,
            match seed % 19 {
                0 => DLHEAP_MALLOC,
                1 => DLHEAP_FREE,
                2 => DLHEAP_MEMCPY,
                3 => DLHEAP_GETREENT,
                _ => 0,
            },
        );
        let heap_full = (RA_HEAP as u64)
            | if seed % 3 == 0 {
                0x1111_0000_0000_0000u64
            } else {
                0u64
            };
        let old_full = if mode == 0 {
            0u64
        } else {
            (oldnode.wrapping_add(8) as u64)
                | if seed % 2 == 0 || mode == 5 {
                    0xdead_beef_0000_0000u64
                } else {
                    0u64
                }
        };
        c.g[A0][0] = heap_full;
        c.g[A1][0] = old_full;
        c.g[A2][0] = bytes;
        c.pc = 0x0031_f018;
    }

    pair!(
        old_dlheap_realloc,
        new_dlheap_realloc,
        ssx3_ee::s10::f_0031f018__generated,
        a_dlheap_realloc
    );

    #[test]
    fn dlheap_realloc_boundary() {
        fakes::boundary(old_dlheap_realloc, new_dlheap_realloc, 128, &|c, seed| {
            realloc_fixture(c, seed)
        });
    }
}
