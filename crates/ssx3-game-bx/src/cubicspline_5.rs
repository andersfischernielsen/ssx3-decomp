//! `cubicspline_5` (bx): the heap block free/shrink/resize core, the named and anonymous
//! allocation wrappers, the small-block pool initialisers and the pool-statistics stubs
//! (`docs/plans/single-loop.md`, cluster n29, list `list-n29-bx-cubicspline-5`).
//!
//! `MEM_GetHeapInfo` (0x003199d0) (n47) takes the used bytes from `dlheap_mallinfo_value`, the
//! owned result of `DLHeap_Mallinfo` (`cubicspline_7.rs`): no stack mallinfo record.
//!
//! The allocator structures (heap-class records in the table at `0x4d2438`, block headers at
//! `data-0x10`, free-list links threaded through a block's payload words) keep their guest
//! addresses and layouts because the remaining register-level allocator code reads them; fields
//! are reached through the named offsets below. Calls into code that is still register-level
//! stay `call_full` calls by address with whole 64-bit argument lanes (same-unit calls
//! included), so the call logs match the generated bodies'.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! delivery at free-list walk back edges (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), and stale argument lanes for callees that ignore them.
//! Kernel services: none.
#![allow(unused_assignments)]

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
/// The main-heap mutex and the main `DLHeap` the heap-info query locks and measures.
const HEAP_INFO_MUTEX: u32 = 0x0053_8b00;
const MAIN_DLHEAP: u32 = 0x004f_f250;
/// `gp + 0xdd0` holds the main heap's total size.
const GP_HEAP_TOTAL: u32 = 0xdd0;
const MEM_GET_BLOCK_NAME: u32 = 0x0025_2658;
const MEM_GET_HEAP_BLOCK_OVERHEAD: u32 = 0x0025_2960;
const MEM_GET_BLOCK_SIZE: u32 = 0x0031_9b98;
const MEM_ALLOC_NAMED_ALIGNED: u32 = 0x0025_2980;
const MEM_HEAP_ALLOC_ALIGNED: u32 = 0x0025_2a10;
const MATH_CEIL_LOG2: u32 = 0x0032_0b68;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const MEM_MOVE: u32 = 0x003e_6188;
const MEM_INIT_BLOCK_HEADER: u32 = 0x0025_16d0;
const MEM_FREE_INTERNAL: u32 = 0x0031_9b48;
const MEMCPY: u32 = 0x0041_605c;
const MEM_POOL_ALLOC: u32 = 0x0031_9e48;
const MEM_HEAP_MEMALIGN_OFFSET: u32 = 0x0031_f4e8;
const MEM_POOL8_INIT: u32 = 0x0032_00e8;
const MEM_POOL16_INIT: u32 = 0x0032_0120;
const MEM_POOL32_INIT: u32 = 0x0032_0158;
const MEM_POOL64_INIT: u32 = 0x0032_0190;
const MEM_POOL128_INIT: u32 = 0x0032_01d8;
const MEM_POOL256_INIT: u32 = 0x0032_0220;
const MEM_POOL512_INIT: u32 = 0x0032_0270;

/// The global mutex used by `MEM_GetBlockSizeLocked` and `MEM_ResizeBlock` (`0x540000-0x7500`).
const RESIZE_MUTEX: u32 = 0x0053_8b00;

// --- Guest data and field offsets. -------------------------------------------------------------

/// The 64-entry heap-class table.
const MEM_HEAP_TABLE: u32 = 0x004d_2438;

/// Heap-class (`cls`) fields.
const CLS_HEAD: u32 = 0x10;
const CLS_NEXT: u32 = 0x20;
const CLS_PREV: u32 = 0x24;
const CLS_QUANTUM: u32 = 0x28;
const CLS_LOCKED: u32 = 0x38;
const CLS_MUTEX: u32 = 0x3c;

/// Heap-block node fields (`node = data - 0x10`).
const BLK_FLAGS: u32 = 0x2;
const BLK_SIZE: u32 = 0x4;
const BLK_NEXT: u32 = 0x8;
const BLK_PREV: u32 = 0xc;
/// Free-list links stored in the first two payload words of a free block.
const FREE_NEXT: u32 = 0x10;
const FREE_PREV: u32 = 0x14;

const FLAG_FREE: u16 = 0x4000;
const FLAG_FREE_CLEAR: u16 = 0xbfff;
const BLK_TAG_END: u16 = 0x4246;
const BLK_TAG_FREE: u16 = 0x424f;

/// `gp`-relative small-block pool slots and the "pools ready" flag.
const GP_POOL8_SLOT: u32 = 0x2a70;
const GP_POOL16_SLOT: u32 = 0x2a60;
const GP_POOL32_SLOT: u32 = 0x2a6c;
const GP_POOL64_SLOT: u32 = 0x2a7c;
const GP_POOL128_SLOT: u32 = 0x2a84;
const GP_POOL256_SLOT: u32 = 0x2a78;
const GP_POOL512_SLOT: u32 = 0x2a68;
const GP_POOLS_READY: u32 = 0xdd8;

/// The 8-byte pool's free-list head offset inside its arena.
const POOL8_FREE: u32 = 0x800;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd16(c: &mut Cpu, a: u32) -> u16 {
    c.lhu(a) as u16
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

/// Insert a newly freed block node into the sorted free list headed at `cls+0x10`: the old
/// midpoint picks the forward (head to tail) or backward (tail to head) walk, the node gets its
/// payload size from its physical next pointer, the free links are written and the end tag and
/// free bit set.
fn insert_free_block(c: &mut Cpu, cls: u32, blk: u32) {
    let head = rd32(c, cls.wrapping_add(CLS_NEXT));
    let tail = rd32(c, cls.wrapping_add(CLS_PREV));
    let sentinel = cls.wrapping_add(CLS_HEAD);
    let mut a3 = sentinel;
    let mut a2 = sentinel;
    let sz = rd32(c, blk.wrapping_add(BLK_NEXT)).wrapping_sub(blk);
    let mut v0 = tail.wrapping_sub(head);
    let sign = v0 >> 31;
    v0 = v0.wrapping_add(sign);
    let mid = ((v0 as i32) >> 1) as u32;
    let v1 = head.wrapping_add(mid);
    let below = sx(v1) < sx(blk);
    if !below {
        a3 = head;
        while sx(a3) < sx(blk) {
            a3 = rd32(c, a3.wrapping_add(FREE_NEXT));
        }
        a2 = rd32(c, a3.wrapping_add(FREE_PREV));
    } else {
        a2 = tail;
        while sx(blk) < sx(a2) {
            a2 = rd32(c, a2.wrapping_add(FREE_PREV));
        }
        a3 = rd32(c, a2.wrapping_add(FREE_NEXT));
    }
    wr32(c, blk.wrapping_add(BLK_SIZE), sz);
    wr32(c, blk.wrapping_add(FREE_NEXT), a3);
    wr32(c, blk.wrapping_add(FREE_PREV), a2);
    wr32(c, a2.wrapping_add(FREE_NEXT), blk);
    wr32(c, a3.wrapping_add(FREE_PREV), blk);
    wr16(c, blk, BLK_TAG_END);
    let flags = rd16(c, blk.wrapping_add(BLK_FLAGS)) | FLAG_FREE;
    wr16(c, blk.wrapping_add(BLK_FLAGS), flags);
}

// --- MEM_HeapFreeBlock (0x002523d0). -----------------------------------------------------------

/// `void MEM_HeapFreeBlock(void* mem)` (0x2523d0): free the heap block whose payload starts at
/// `mem`. Finds its heap class from `lhu(mem-0xe) & 0x3f`, locks the class mutex when enabled,
/// coalesces a free previous neighbour and/or a free next neighbour (unlinking each from the
/// free list), aligns the new block start from the previous neighbour's size and the heap block
/// overhead, relinks the split block if it moved, inserts the block into the free list and
/// unlocks. Null `mem` returns 1 without touching state; every path returns 1.
pub fn mem_heap_free_block(c: &mut Cpu, mem: u64) -> R<u64> {
    if mem == 0 {
        return Ok(1);
    }
    let m = mem as u32;
    let id = (rd16(c, m.wrapping_sub(0xe)) as u32) & 0x3f;
    let cls = rd32(c, MEM_HEAP_TABLE.wrapping_add(id.wrapping_mul(4)));
    if rd32(c, cls.wrapping_add(CLS_LOCKED)) != 0 {
        call_full(
            c,
            MUTEX_LOCK,
            [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let mut prev = rd32(c, m.wrapping_sub(4));
    let mut next = rd32(c, m.wrapping_sub(8));
    let mut s0 = m.wrapping_sub(0x10);
    if (rd16(c, prev.wrapping_add(BLK_FLAGS)) & FLAG_FREE) != 0 {
        let fnext = rd32(c, prev.wrapping_add(FREE_NEXT));
        let fprev = rd32(c, prev.wrapping_add(FREE_PREV));
        wr32(c, fprev.wrapping_add(FREE_NEXT), fnext);
        wr32(c, fnext.wrapping_add(FREE_PREV), fprev);
        wr16(c, prev, BLK_TAG_FREE);
        let flags = rd16(c, prev.wrapping_add(BLK_FLAGS)) & FLAG_FREE_CLEAR;
        wr16(c, prev.wrapping_add(BLK_FLAGS), flags);
        s0 = prev;
        prev = rd32(c, s0.wrapping_add(BLK_PREV));
        wr32(c, s0.wrapping_add(BLK_NEXT), next);
        wr32(c, prev.wrapping_add(BLK_NEXT), s0);
        wr32(c, next.wrapping_add(BLK_PREV), s0);
    }
    if (rd16(c, next.wrapping_add(BLK_FLAGS)) & FLAG_FREE) != 0 {
        let fnext = rd32(c, next.wrapping_add(FREE_NEXT));
        let fprev = rd32(c, next.wrapping_add(FREE_PREV));
        wr32(c, fprev.wrapping_add(FREE_NEXT), fnext);
        wr32(c, fnext.wrapping_add(FREE_PREV), fprev);
        wr16(c, next, BLK_TAG_FREE);
        let flags = rd16(c, next.wrapping_add(BLK_FLAGS)) & FLAG_FREE_CLEAR;
        wr16(c, next.wrapping_add(BLK_FLAGS), flags);
        next = rd32(c, next.wrapping_add(BLK_NEXT));
        wr32(c, s0.wrapping_add(BLK_PREV), prev);
        wr32(c, s0.wrapping_add(BLK_NEXT), next);
        wr32(c, next.wrapping_add(BLK_PREV), s0);
    }
    let name = call_full(
        c,
        MEM_GET_BLOCK_NAME,
        [sx(prev.wrapping_add(0x10)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let flags = rd16(c, prev.wrapping_add(BLK_FLAGS)) as u64;
    let overhead = call_full(
        c,
        MEM_GET_HEAP_BLOCK_OVERHEAD,
        [name, flags, 0, 0, 0, 0, 0, 0],
    )?;
    let prev_size = rd32(c, prev.wrapping_add(BLK_SIZE));
    let quantum = rd32(c, cls.wrapping_add(CLS_QUANTUM));
    let total = prev_size.wrapping_add(overhead as u32);
    let min = if 7i64 < (total as i32 as i64) {
        total
    } else {
        8
    };
    let aligned = min.wrapping_add(quantum).wrapping_add(0xf) & 0u32.wrapping_sub(quantum);
    let candidate = prev.wrapping_add(aligned);
    if s0 != candidate {
        let flags = rd16(c, s0.wrapping_add(BLK_FLAGS));
        s0 = candidate;
        wr16(c, s0.wrapping_add(BLK_FLAGS), flags);
        wr32(c, s0.wrapping_add(BLK_NEXT), next);
        wr32(c, s0.wrapping_add(BLK_PREV), prev);
        wr32(c, prev.wrapping_add(BLK_NEXT), s0);
        wr32(c, next.wrapping_add(BLK_PREV), s0);
    }
    insert_free_block(c, cls, s0);
    if rd32(c, cls.wrapping_add(CLS_LOCKED)) != 0 {
        call_full(
            c,
            MUTEX_UNLOCK,
            [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(1)
}

// --- MEM_GetBlockSizeLocked (0x002525f8). ------------------------------------------------------

/// `int MEM_GetBlockSizeLocked(void* mem)` (0x2525f8): the usable size of the block at `mem`,
/// serialized on the global resize mutex. Returns the whole `v0` from `MEM_GetBlockSize`.
pub fn mem_get_block_size_locked(c: &mut Cpu, mem: u64) -> R<u64> {
    call_full(c, MUTEX_LOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let v = call_full(c, MEM_GET_BLOCK_SIZE, [mem, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, MUTEX_UNLOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(v)
}

// --- MEM_GetBlockName (0x00252658). ------------------------------------------------------------

/// `char* MEM_GetBlockName(void* data)` (0x252658): block names are compiled out; always null.
pub fn mem_get_block_name(_c: &mut Cpu, _data: u64) -> u64 {
    0
}

// --- MEM_HeapShrinkBlock (0x00252718). ---------------------------------------------------------

/// `void* MEM_HeapShrinkBlock(void* mem, int size)` (0x252718): shrink (or grow, absorbing a
/// free next block, or `-1` to grow into the whole free run) the block at `mem`, moving the
/// block overhead bytes with `EA_MemMove`, splitting off a tail node when more than 0x40 bytes
/// remain, inserting that tail into the class free list and returning the whole `mem` argument.
pub fn mem_heap_shrink_block(c: &mut Cpu, mem: u64, size: u64) -> R<u64> {
    let m = mem as u32;
    let id_word = rd16(c, m.wrapping_sub(0xe)) as u64;
    let cls = rd32(
        c,
        MEM_HEAP_TABLE.wrapping_add((id_word as u32 & 0x3f).wrapping_mul(4)),
    );
    if rd32(c, cls.wrapping_add(CLS_LOCKED)) != 0 {
        call_full(
            c,
            MUTEX_LOCK,
            [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let blk = m.wrapping_sub(0x10);
    let mut next = rd32(c, m.wrapping_sub(8));
    if (rd16(c, next.wrapping_add(BLK_FLAGS)) & FLAG_FREE) != 0 {
        let fnext = rd32(c, next.wrapping_add(FREE_NEXT));
        let fprev = rd32(c, next.wrapping_add(FREE_PREV));
        wr32(c, fprev.wrapping_add(FREE_NEXT), fnext);
        wr32(c, fnext.wrapping_add(FREE_PREV), fprev);
        wr16(c, next, BLK_TAG_FREE);
        let flags = rd16(c, next.wrapping_add(BLK_FLAGS)) & FLAG_FREE_CLEAR;
        wr16(c, next.wrapping_add(BLK_FLAGS), flags);
        next = rd32(c, next.wrapping_add(BLK_NEXT));
        wr32(c, m.wrapping_sub(8), next);
        wr32(c, next.wrapping_add(BLK_PREV), blk);
    }
    let mut want = size;
    if (want as i64) < 8 {
        if want != u64::MAX {
            if (want as i64) >= 0 {
                want = 8;
            }
        } else {
            want = 0x4000_0000;
        }
    }
    let overhead = call_full(
        c,
        MEM_GET_HEAP_BLOCK_OVERHEAD,
        [0, id_word, 0, 0, 0, 0, 0, 0],
    )?;
    let hdr = overhead as u32;
    let avail = next.wrapping_sub(blk).wrapping_sub(0x10);
    let quantum = rd32(c, cls.wrapping_add(CLS_QUANTUM));
    let total = (want as u32).wrapping_add(hdr);
    let rounded = total.wrapping_add(quantum.wrapping_add(0xf)) & 0u32.wrapping_sub(quantum);
    let mut s0 = rounded.wrapping_sub(0x10);
    let mut s5 = size as u32;
    let blk_size = rd32(c, blk.wrapping_add(BLK_SIZE));
    if (avail as i32 as i64) < (s0 as i32 as i64) {
        s0 = avail;
        s5 = avail.wrapping_sub(hdr);
    }
    let dest = m.wrapping_add(s5);
    let src = m.wrapping_add(blk_size);
    call_full(c, MEM_MOVE, [sx(dest), sx(src), overhead, 0, 0, 0, 0, 0])?;
    let tail = avail.wrapping_sub(s0);
    let no_split = (tail as i32 as i64) < 65;
    wr32(c, blk.wrapping_add(BLK_SIZE), s5);
    if !no_split {
        let new_node = m.wrapping_add(s0.wrapping_add(0x10));
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [sx(new_node), 0, 0, 0, 0, sx(blk), sx(next), 0],
        )?;
        insert_free_block(c, cls, new_node);
        wr32(c, next.wrapping_add(BLK_PREV), new_node);
        wr32(c, blk.wrapping_add(BLK_NEXT), new_node);
    }
    if rd32(c, cls.wrapping_add(CLS_LOCKED)) != 0 {
        call_full(
            c,
            MUTEX_UNLOCK,
            [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(mem)
}

// --- Named and anonymous allocation wrappers. --------------------------------------------------

/// `void* MEM_AllocNamedAligned(name, size, align, a3, t0)` (0x252980): pick the size class from
/// `Math_CeilLog2(align)-2` (re-evaluated when non-negative, clamped to 0 when negative) and
/// call `operator new` with `(size, name, t0 | class<<24 | 0x10000000, a3)`.
pub fn mem_alloc_named_aligned(
    c: &mut Cpu,
    name: u64,
    size: u64,
    align: u64,
    a3: u64,
    t0: u64,
) -> R<u64> {
    let first = call_full(c, MATH_CEIL_LOG2, [align, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let mut cls = sx(first.wrapping_sub(2));
    if (cls as i64) < 0 {
        cls = 0;
    } else {
        let second = call_full(c, MATH_CEIL_LOG2, [align, 0, 0, 0, 0, 0, 0, 0])? as u32;
        cls = sx(second.wrapping_sub(2));
    }
    let class_bits = sx((cls as u32).wrapping_shl(24));
    let a2 = t0 | class_bits | 0x1000_0000u64;
    call_full(c, OPERATOR_NEW_NAMED, [size, name, a2, a3, 0, 0, 0, 0])
}

/// `void* MEM_AllocNamedAlignedHook(name, size, align, a3, t0)` (0x252f60): forward the incoming
/// arguments to `MEM_AllocNamedAligned` with `t1 = 1`.
pub fn mem_alloc_named_aligned_hook(
    c: &mut Cpu,
    name: u64,
    size: u64,
    align: u64,
    a3: u64,
    t0: u64,
) -> R<u64> {
    call_full(
        c,
        MEM_ALLOC_NAMED_ALIGNED,
        [name, size, align, a3, t0, 1, 0, 0],
    )
}

/// `void* MEM_HeapAllocAligned_Thunk(name, size, align, a3, t0)` (0x252f80): forward the
/// incoming arguments to `MEM_HeapAllocAligned` with `t1 = 1`.
pub fn mem_heap_alloc_aligned_thunk(
    c: &mut Cpu,
    name: u64,
    size: u64,
    align: u64,
    a3: u64,
    t0: u64,
) -> R<u64> {
    call_full(
        c,
        MEM_HEAP_ALLOC_ALIGNED,
        [name, size, align, a3, t0, 1, 0, 0],
    )
}

/// `void* MEM_HeapAllocNamed128(const char* name, size_t size, int heap)` (0x252fc8): 128-byte
/// aligned named allocation on the heap (`a2 = 0x80`, `a3 = 0`, `t0 = heap`, `t1 = 1`).
pub fn mem_heap_alloc_named128(c: &mut Cpu, name: u64, size: u64, heap: u64) -> R<u64> {
    call_full(
        c,
        MEM_HEAP_ALLOC_ALIGNED,
        [name, size, 0x80, 0, heap, 1, 0, 0],
    )
}

/// `void* MEM_AllocNamedUnaligned(const char* name, size_t size, int heap)` (0x252ff0):
/// unaligned named allocation (`a2 = 0`, `a3 = 0`, `t0 = heap`, `t1 = 0`).
pub fn mem_alloc_named_unaligned(c: &mut Cpu, name: u64, size: u64, heap: u64) -> R<u64> {
    call_full(
        c,
        MEM_ALLOC_NAMED_ALIGNED,
        [name, size, 0, 0, heap, 0, 0, 0],
    )
}

/// `void* MEM_HeapAllocNamedUnaligned(const char* name, size_t size, int heap)` (0x253018):
/// unaligned named allocation on the heap, same forwarding as `MEM_AllocNamedUnaligned` to
/// `MEM_HeapAllocAligned`.
pub fn mem_heap_alloc_named_unaligned(c: &mut Cpu, name: u64, size: u64, heap: u64) -> R<u64> {
    call_full(c, MEM_HEAP_ALLOC_ALIGNED, [name, size, 0, 0, heap, 0, 0, 0])
}

/// `void* MEM_AllocAnon_2(size_t size)` (0x253040): anonymous allocation through the named
/// aligned allocator with `t1 = 1`.
pub fn mem_alloc_anon_2(c: &mut Cpu, size: u64) -> R<u64> {
    call_full(c, MEM_ALLOC_NAMED_ALIGNED, [0, size, 0, 0, 0, 1, 0, 0])
}

/// `void* MEM_HeapAllocAnon_2(size_t size)` (0x253070): anonymous heap allocation with `t1 = 1`.
pub fn mem_heap_alloc_anon_2(c: &mut Cpu, size: u64) -> R<u64> {
    call_full(c, MEM_HEAP_ALLOC_ALIGNED, [0, size, 0, 0, 0, 1, 0, 0])
}

/// `void* MEM_AllocAnon(size_t size)` (0x2530a0): anonymous allocation through the named
/// aligned allocator with `t1 = 0`.
pub fn mem_alloc_anon(c: &mut Cpu, size: u64) -> R<u64> {
    call_full(c, MEM_ALLOC_NAMED_ALIGNED, [0, size, 0, 0, 0, 0, 0, 0])
}

/// `void* MEM_HeapAllocAnon(size_t size)` (0x2530d0): anonymous heap allocation with `t1 = 0`.
pub fn mem_heap_alloc_anon(c: &mut Cpu, size: u64) -> R<u64> {
    call_full(c, MEM_HEAP_ALLOC_ALIGNED, [0, size, 0, 0, 0, 0, 0, 0])
}

// --- MEM_ResizeBlock (0x00319bd8). -------------------------------------------------------------

/// `void* MEM_ResizeBlock(void* old, unsigned size)` (0x319bd8): allocate a new block of
/// `size` bytes through `operator new`, measure the old block's usable size under the resize
/// mutex (re-measuring when the request is not smaller), copy the smaller number of bytes with
/// `memcpy`, free the old block under the mutex and return the new pointer.
pub fn mem_resize_block(c: &mut Cpu, old: u64, new_size: u64) -> R<u64> {
    let new_ptr = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [new_size, 0x0048_da08, 0x100, 0, 0, 0, 0, 0],
    )?;
    call_full(c, MUTEX_LOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let old_size = call_full(c, MEM_GET_BLOCK_SIZE, [old, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, MUTEX_UNLOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let len = if new_size < old_size {
        new_size
    } else {
        call_full(c, MUTEX_LOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
        let measured = call_full(c, MEM_GET_BLOCK_SIZE, [old, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, MUTEX_UNLOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
        measured
    };
    call_full(c, MEMCPY, [new_ptr, old, len, 0, 0, 0, 0, 0])?;
    call_full(c, MUTEX_LOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, MEM_FREE_INTERNAL, [old, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, MUTEX_UNLOCK, [RESIZE_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(new_ptr)
}

// --- Frame heap stubs. ------------------------------------------------------------------------

/// `void MEM_FrameBeginStub(void* mem)` (0x319d10): frame-heap begin hook, a no-op that returns
/// to its caller leaving `v0` untouched.
pub fn mem_frame_begin_stub(_c: &mut Cpu, _mem: u64) {}

/// `int MEM_FrameCheckStub_ReturnZero(void* mem)` (0x319d18): frame-heap check hook, returns 0.
pub fn mem_frame_check_stub(_c: &mut Cpu, _mem: u64) -> u64 {
    0
}

// --- MEM_InitSmallBlockPools (0x00319d20). -----------------------------------------------------

/// `void MEM_InitSmallBlockPools(void)` (0x319d20): allocate the seven size-class arenas from
/// the main heap with `EA_MemAllocNamed`, thread each with its pool initialiser, publish the
/// arena base in its `gp` slot and set the pools-ready flag. Leaves the last callee's whole
/// `v0` in place.
pub fn mem_init_small_block_pools(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let arena = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x804, 0x0048_da18, 0x0100_0000, 0, 0, 0, 0, 0],
    )?;
    let base = call_full(c, MEM_POOL8_INIT, [arena, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_add(GP_POOL8_SLOT), base as u32);
    let arena = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x2004, 0x0048_da28, 0x0200_0000, 0, 0, 0, 0, 0],
    )?;
    let base = call_full(c, MEM_POOL16_INIT, [arena, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_add(GP_POOL16_SLOT), base as u32);
    let arena = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x6004, 0x0048_da38, 0x0300_0000, 0, 0, 0, 0, 0],
    )?;
    let base = call_full(c, MEM_POOL32_INIT, [arena, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_add(GP_POOL32_SLOT), base as u32);
    let arena = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x0003_2004, 0x0048_da48, 0x0400_0000, 0, 0, 0, 0, 0],
    )?;
    let base = call_full(c, MEM_POOL64_INIT, [arena, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_add(GP_POOL64_SLOT), base as u32);
    let arena = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x0002_5804, 0x0048_da58, 0x0500_0000, 0, 0, 0, 0, 0],
    )?;
    let base = call_full(c, MEM_POOL128_INIT, [arena, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_add(GP_POOL128_SLOT), base as u32);
    let arena = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x0002_0004, 0x0048_da68, 0x0600_0000, 0, 0, 0, 0, 0],
    )?;
    let base = call_full(c, MEM_POOL256_INIT, [arena, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_add(GP_POOL256_SLOT), base as u32);
    let arena = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x0002_0004, 0x0048_da78, 0x0700_0000, 0, 0, 0, 0, 0],
    )?;
    let base = call_full(c, MEM_POOL512_INIT, [arena, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_add(GP_POOL512_SLOT), base as u32);
    wr32(c, gp.wrapping_add(GP_POOLS_READY), 1);
    Ok(())
}

// --- MEM_HeapMemalignOffset (0x00320078). ------------------------------------------------------

/// `void* MEM_HeapMemalignOffset(heap, align, size, offset)` (0x320078): tail wrapper around
/// `DLHeap_MemalignOffset`.
pub fn mem_heap_memalign_offset(
    c: &mut Cpu,
    heap: u64,
    align: u64,
    size: u64,
    offset: u64,
) -> R<u64> {
    call_full(
        c,
        MEM_HEAP_MEMALIGN_OFFSET,
        [heap, align, size, offset, 0, 0, 0, 0],
    )
}

// --- Small-block pool initialisers. ------------------------------------------------------------

/// Write the free-list of a uniform arena: the head word past the blocks, the link chain and
/// the trailing null terminator, returning the whole incoming arena pointer.
fn init_pool(c: &mut Cpu, arena: u64, head_off: u32, stride: u32, count: u32, tail: u32) -> u64 {
    let a = arena as u32;
    wr32(c, a.wrapping_add(head_off), a);
    let mut p = a;
    let mut v = a.wrapping_add(stride);
    for _ in 0..count {
        wr32(c, p, v);
        p = p.wrapping_add(stride);
        v = v.wrapping_add(stride);
    }
    wr32(c, a.wrapping_add(tail), 0);
    arena
}

/// `void* MEM_InitPool8(void* arena)` (0x3200e8): thread the 8-byte blocks of the arena into a
/// free list headed at `arena+0x800`, terminator at `arena+0x7f8`.
pub fn mem_init_pool8(c: &mut Cpu, arena: u64) -> u64 {
    init_pool(c, arena, 0x800, 8, 0xff, 0x7f8)
}

/// `void* MEM_InitPool16(void* arena)` (0x320120): 16-byte blocks, head at `arena+0x2000`.
pub fn mem_init_pool16(c: &mut Cpu, arena: u64) -> u64 {
    init_pool(c, arena, 0x2000, 0x10, 0x1ff, 0x1ff0)
}

/// `void* MEM_InitPool32(void* arena)` (0x320158): 32-byte blocks, head at `arena+0x6000`.
pub fn mem_init_pool32(c: &mut Cpu, arena: u64) -> u64 {
    init_pool(c, arena, 0x6000, 0x20, 0x2ff, 0x5fe0)
}

/// `void* MEM_InitPool64(void* arena)` (0x320190): 64-byte blocks, head at `arena+0x32000`.
pub fn mem_init_pool64(c: &mut Cpu, arena: u64) -> u64 {
    init_pool(c, arena, 0x32000, 0x40, 0xc7f, 0x31fc0)
}

/// `void* MEM_InitPool128(void* arena)` (0x3201d8): 128-byte blocks, head at `arena+0x25800`.
pub fn mem_init_pool128(c: &mut Cpu, arena: u64) -> u64 {
    init_pool(c, arena, 0x25800, 0x80, 0x4af, 0x25780)
}

/// `void* MEM_InitPool256(void* arena)` (0x320220): 256-byte blocks, head at `arena+0x20000`.
pub fn mem_init_pool256(c: &mut Cpu, arena: u64) -> u64 {
    init_pool(c, arena, 0x20000, 0x100, 0x1ff, 0x1ff00)
}

/// `void* MEM_InitPool512(void* arena)` (0x320270): 512-byte blocks, head at `arena+0x20000`.
pub fn mem_init_pool512(c: &mut Cpu, arena: u64) -> u64 {
    init_pool(c, arena, 0x20000, 0x200, 0xff, 0x1fe00)
}

// --- MEM_Pool8Alloc (0x003202c0). --------------------------------------------------------------

/// `void* MEM_Pool8Alloc(Pool8* pool, ...)` (0x3202c0): pop a block off the pool's free list at
/// `pool+0x800` and advance the head; when the list is empty fall back to
/// `MEM_PoolAlloc(0xc, a1)` (the incoming `a1` is forwarded).
pub fn mem_pool8_alloc(c: &mut Cpu, pool: u64, a1: u64) -> R<u64> {
    let a = pool as u32;
    let head = rd32(c, a.wrapping_add(POOL8_FREE));
    if head != 0 {
        let next = rd32(c, head);
        wr32(c, a.wrapping_add(POOL8_FREE), next);
        Ok(sx(head))
    } else {
        call_full(c, MEM_POOL_ALLOC, [0xc, a1, 0, 0, 0, 0, 0, 0])
    }
}

// --- MEM_ReportPoolStat0..6 (0x00320518..0x00320548). -------------------------------------------

/// `void MEM_ReportPoolStatN(void)` (0x320518..0x320548): pool statistics hooks are no-ops in
/// this build; leave all registers untouched and return.
pub fn mem_report_pool_stat(_c: &mut Cpu) {}

/// `int MEM_GetHeapInfo(void)` (0x3199d0): free bytes on the main heap: the heap total at
/// `gp + 0xdd0` minus the `uordblks` word of the main `DLHeap`'s mallinfo, under the heap mutex.
pub fn mem_get_heap_info(c: &mut Cpu) -> R<u64> {
    call_full(c, MUTEX_LOCK, [HEAP_INFO_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let info = crate::cubicspline_7::dlheap_mallinfo_value(c, MAIN_DLHEAP as u64)?;
    let total = c.lw((c.g[GP][0] as u32).wrapping_add(GP_HEAP_TOTAL));
    let free = sx((total as u32).wrapping_sub(info[7]));
    call_full(
        c,
        MUTEX_UNLOCK,
        [HEAP_INFO_MUTEX as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(free)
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

fn a_mem_get_heap_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mem_get_heap_info(c);
    done_u64(c, ra, r);
}

fn a_mem_heap_free_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mem = arg64(c, 0);
    let r = mem_heap_free_block(c, mem);
    done_u64(c, ra, r);
}

fn a_mem_get_block_size_locked(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mem = arg64(c, 0);
    let r = mem_get_block_size_locked(c, mem);
    done_u64(c, ra, r);
}

fn a_mem_get_block_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let data = arg64(c, 0);
    let v = mem_get_block_name(c, data);
    done_u64(c, ra, Ok(v));
}

fn a_mem_heap_shrink_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mem = arg64(c, 0);
    let size = arg64(c, 1);
    let r = mem_heap_shrink_block(c, mem, size);
    done_u64(c, ra, r);
}

fn a_mem_alloc_named_aligned(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let name = arg64(c, 0);
    let size = arg64(c, 1);
    let align = arg64(c, 2);
    let a3 = arg64(c, 3);
    let t0 = arg64(c, 4);
    let r = mem_alloc_named_aligned(c, name, size, align, a3, t0);
    done_u64(c, ra, r);
}

fn a_mem_alloc_named_aligned_hook(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let name = arg64(c, 0);
    let size = arg64(c, 1);
    let align = arg64(c, 2);
    let a3 = arg64(c, 3);
    let t0 = arg64(c, 4);
    let r = mem_alloc_named_aligned_hook(c, name, size, align, a3, t0);
    done_u64(c, ra, r);
}

fn a_mem_heap_alloc_aligned_thunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let name = arg64(c, 0);
    let size = arg64(c, 1);
    let align = arg64(c, 2);
    let a3 = arg64(c, 3);
    let t0 = arg64(c, 4);
    let r = mem_heap_alloc_aligned_thunk(c, name, size, align, a3, t0);
    done_u64(c, ra, r);
}

fn a_mem_heap_alloc_named128(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let name = arg64(c, 0);
    let size = arg64(c, 1);
    let heap = arg64(c, 2);
    let r = mem_heap_alloc_named128(c, name, size, heap);
    done_u64(c, ra, r);
}

fn a_mem_alloc_named_unaligned(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let name = arg64(c, 0);
    let size = arg64(c, 1);
    let heap = arg64(c, 2);
    let r = mem_alloc_named_unaligned(c, name, size, heap);
    done_u64(c, ra, r);
}

fn a_mem_heap_alloc_named_unaligned(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let name = arg64(c, 0);
    let size = arg64(c, 1);
    let heap = arg64(c, 2);
    let r = mem_heap_alloc_named_unaligned(c, name, size, heap);
    done_u64(c, ra, r);
}

fn a_mem_alloc_anon_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg64(c, 0);
    let r = mem_alloc_anon_2(c, size);
    done_u64(c, ra, r);
}

fn a_mem_heap_alloc_anon_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg64(c, 0);
    let r = mem_heap_alloc_anon_2(c, size);
    done_u64(c, ra, r);
}

fn a_mem_alloc_anon(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg64(c, 0);
    let r = mem_alloc_anon(c, size);
    done_u64(c, ra, r);
}

fn a_mem_heap_alloc_anon(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let size = arg64(c, 0);
    let r = mem_heap_alloc_anon(c, size);
    done_u64(c, ra, r);
}

fn a_mem_resize_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let old = arg64(c, 0);
    let size = arg64(c, 1);
    let r = mem_resize_block(c, old, size);
    done_u64(c, ra, r);
}

fn a_mem_frame_begin_stub(c: &mut Cpu) {
    let mem = arg64(c, 0);
    mem_frame_begin_stub(c, mem);
    ret(c);
}

fn a_mem_frame_check_stub(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mem = arg64(c, 0);
    let v = mem_frame_check_stub(c, mem);
    done_u64(c, ra, Ok(v));
}

fn a_mem_init_small_block_pools(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mem_init_small_block_pools(c);
    done_void(c, ra, r);
}

fn a_mem_heap_memalign_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let align = arg64(c, 1);
    let size = arg64(c, 2);
    let offset = arg64(c, 3);
    let r = mem_heap_memalign_offset(c, heap, align, size, offset);
    done_u64(c, ra, r);
}

macro_rules! pool_adapter {
    ($name:ident, $body:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let arena = arg64(c, 0);
            let v = $body(c, arena);
            done_u64(c, ra, Ok(v));
        }
    };
}

pool_adapter!(a_mem_init_pool8, mem_init_pool8);
pool_adapter!(a_mem_init_pool16, mem_init_pool16);
pool_adapter!(a_mem_init_pool32, mem_init_pool32);
pool_adapter!(a_mem_init_pool64, mem_init_pool64);
pool_adapter!(a_mem_init_pool128, mem_init_pool128);
pool_adapter!(a_mem_init_pool256, mem_init_pool256);
pool_adapter!(a_mem_init_pool512, mem_init_pool512);

fn a_mem_pool8_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pool = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = mem_pool8_alloc(c, pool, a1);
    done_u64(c, ra, r);
}

fn a_mem_report_pool_stat(c: &mut Cpu) {
    mem_report_pool_stat(c);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_23d0, a_mem_heap_free_block, "MEM_HeapFreeBlock"),
    (0x0031_99d0, a_mem_get_heap_info, "MEM_GetHeapInfo"),
    (
        0x0025_25f8,
        a_mem_get_block_size_locked,
        "MEM_GetBlockSizeLocked",
    ),
    (0x0025_2658, a_mem_get_block_name, "MEM_GetBlockName"),
    (0x0025_2718, a_mem_heap_shrink_block, "MEM_HeapShrinkBlock"),
    (
        0x0025_2980,
        a_mem_alloc_named_aligned,
        "MEM_AllocNamedAligned",
    ),
    (
        0x0025_2f60,
        a_mem_alloc_named_aligned_hook,
        "MEM_AllocNamedAlignedHook",
    ),
    (
        0x0025_2f80,
        a_mem_heap_alloc_aligned_thunk,
        "MEM_HeapAllocAligned_Thunk",
    ),
    (
        0x0025_2fc8,
        a_mem_heap_alloc_named128,
        "MEM_HeapAllocNamed128",
    ),
    (
        0x0025_2ff0,
        a_mem_alloc_named_unaligned,
        "MEM_AllocNamedUnaligned",
    ),
    (
        0x0025_3018,
        a_mem_heap_alloc_named_unaligned,
        "MEM_HeapAllocNamedUnaligned",
    ),
    (0x0025_3040, a_mem_alloc_anon_2, "MEM_AllocAnon_2"),
    (0x0025_3070, a_mem_heap_alloc_anon_2, "MEM_HeapAllocAnon_2"),
    (0x0025_30a0, a_mem_alloc_anon, "MEM_AllocAnon"),
    (0x0025_30d0, a_mem_heap_alloc_anon, "MEM_HeapAllocAnon"),
    (0x0031_9bd8, a_mem_resize_block, "MEM_ResizeBlock"),
    (0x0031_9d10, a_mem_frame_begin_stub, "MEM_FrameBeginStub"),
    (
        0x0031_9d18,
        a_mem_frame_check_stub,
        "MEM_FrameCheckStub_ReturnZero",
    ),
    (
        0x0031_9d20,
        a_mem_init_small_block_pools,
        "MEM_InitSmallBlockPools",
    ),
    (
        0x0032_0078,
        a_mem_heap_memalign_offset,
        "MEM_HeapMemalignOffset",
    ),
    (0x0032_00e8, a_mem_init_pool8, "MEM_InitPool8"),
    (0x0032_0120, a_mem_init_pool16, "MEM_InitPool16"),
    (0x0032_0158, a_mem_init_pool32, "MEM_InitPool32"),
    (0x0032_0190, a_mem_init_pool64, "MEM_InitPool64"),
    (0x0032_01d8, a_mem_init_pool128, "MEM_InitPool128"),
    (0x0032_0220, a_mem_init_pool256, "MEM_InitPool256"),
    (0x0032_0270, a_mem_init_pool512, "MEM_InitPool512"),
    (0x0032_02c0, a_mem_pool8_alloc, "MEM_Pool8Alloc"),
    (0x0032_0518, a_mem_report_pool_stat, "MEM_ReportPoolStat0"),
    (0x0032_0520, a_mem_report_pool_stat, "MEM_ReportPoolStat1"),
    (0x0032_0528, a_mem_report_pool_stat, "MEM_ReportPoolStat2"),
    (0x0032_0530, a_mem_report_pool_stat, "MEM_ReportPoolStat3"),
    (0x0032_0538, a_mem_report_pool_stat, "MEM_ReportPoolStat4"),
    (0x0032_0540, a_mem_report_pool_stat, "MEM_ReportPoolStat5"),
    (0x0032_0548, a_mem_report_pool_stat, "MEM_ReportPoolStat6"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `cubicspline_5`).
    const GATE: u32 = DATA + 0x4230;
    const MAGIC: u32 = 0x5e29_000f;
    const BLK_TAG_HEADER: u16 = 0x424d;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x0000_0200;

    const CFG_LOCK: u32 = 0x00;
    const CFG_UNLOCK: u32 = 0x08;
    const CFG_NAME: u32 = 0x10;
    const CFG_OVERHEAD: u32 = 0x18;
    const CFG_GET_SIZE: u32 = 0x20;
    const CFG_CEIL: u32 = 0x28;
    const CFG_NEW: u32 = 0x30;
    const CFG_ALLOC_NAMED: u32 = 0x38;
    const CFG_ALLOC_HEAP: u32 = 0x40;
    const CFG_FREE_INTERNAL: u32 = 0x48;
    const CFG_MEMCPY: u32 = 0x50;
    const CFG_EA_ALLOC: u32 = 0x58;
    const CFG_POOL8: u32 = 0x60;
    const CFG_POOL16: u32 = 0x68;
    const CFG_POOL32: u32 = 0x70;
    const CFG_POOL64: u32 = 0x78;
    const CFG_POOL128: u32 = 0x80;
    const CFG_POOL256: u32 = 0x88;
    const CFG_POOL512: u32 = 0x90;
    const CFG_MEMALIGN: u32 = 0x98;
    const CFG_POOLALLOC: u32 = 0xa0;
    const CFG_MOVE: u32 = 0xa8;
    const CFG_T0J: u32 = 0x1b0;
    const CFG_T1J: u32 = 0x1b8;
    const CFG_A1J: u32 = 0x1c0;
    const CFG_UNWIND: u32 = 0x1c8;

    // Heap-block fixture region (free/shrink tests) and pool arenas.
    const OBJB: u32 = F + 0x0002_0000;
    const P0: u32 = OBJB + 0x200;
    const BA: u32 = OBJB + 0x400;
    const NODE: u32 = OBJB + 0x600;
    const FA: u32 = OBJB + 0x800;
    const F2: u32 = OBJB + 0xa00;
    const XN: u32 = OBJB + 0xc00;
    const YN: u32 = OBJB + 0xc20;
    const CLS: u32 = F + 0x0003_f000;
    const ARENA: u32 = F + 0x0000_8000;

    fn base(c: &mut Cpu, seed: u32, salt: u64) {
        let _ = fakes::machine(c, seed, salt, 0);
        c.bus.write32(GATE, MAGIC);
    }

    fn heap_slot(id: u32) -> u32 {
        MEM_HEAP_TABLE + 4 * id
    }

    macro_rules! gated_fake {
        ($name:ident, $target:expr, $gen:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $gen);
                }
                if $c.bus.read32(CFG + CFG_UNWIND) == $target {
                    $c.g[V0][0] = 0;
                    $c.pc = 0xdead_0000;
                    return;
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(
        fake_lock,
        0x003e_5700,
        ssx3_ee::s14::f_003e5700__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_LOCK);
        }
    );
    gated_fake!(
        fake_unlock,
        0x003e_5760,
        ssx3_ee::s14::f_003e5760__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_UNLOCK);
        }
    );
    gated_fake!(
        fake_name,
        0x0025_2658,
        ssx3_ee::s06::f_00252658__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_NAME);
        }
    );
    gated_fake!(
        fake_overhead,
        0x0025_2960,
        ssx3_ee::s06::f_00252960__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_OVERHEAD);
        }
    );
    gated_fake!(
        fake_get_size,
        0x0031_9b98,
        ssx3_ee::s10::f_00319b98__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_GET_SIZE);
        }
    );
    gated_fake!(
        fake_move,
        0x003e_6188,
        ssx3_ee::s14::f_003e6188__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MOVE);
        }
    );
    gated_fake!(
        fake_init_block_header,
        0x0025_16d0,
        ssx3_ee::s06::f_002516d0__generated,
        |c| {
            let a0 = c.g[A0][0] as u32;
            c.g[V0][0] = BLK_TAG_HEADER as u64;
            c.sw(a0.wrapping_add(BLK_PREV), c.g[T1][0]);
            c.sh(a0, c.g[V0][0]);
            c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x10));
            c.sh(a0.wrapping_add(BLK_FLAGS), c.g[T0][0]);
            c.sw(a0.wrapping_add(BLK_NEXT), c.g[T2][0]);
            c.sw(a0.wrapping_add(BLK_SIZE), c.g[A2][0]);
        }
    );
    gated_fake!(
        fake_ceil_log2,
        0x0032_0b68,
        ssx3_ee::s10::f_00320b68__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_CEIL);
        }
    );
    gated_fake!(
        fake_operator_new,
        0x0031_7e30,
        ssx3_ee::s10::f_00317e30__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_NEW);
        }
    );
    gated_fake!(
        fake_alloc_named,
        0x0025_2980,
        ssx3_ee::s06::f_00252980__generated,
        |c| {
            c.bus.write64(CFG + CFG_T0J, c.g[T0][0]);
            c.bus.write64(CFG + CFG_T1J, c.g[T1][0]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_NAMED);
        }
    );
    gated_fake!(
        fake_alloc_heap,
        0x0025_2a10,
        ssx3_ee::s06::f_00252a10__generated,
        |c| {
            c.bus.write64(CFG + CFG_T0J, c.g[T0][0]);
            c.bus.write64(CFG + CFG_T1J, c.g[T1][0]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_HEAP);
        }
    );
    gated_fake!(
        fake_free_internal,
        0x0031_9b48,
        ssx3_ee::s10::f_00319b48__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FREE_INTERNAL);
        }
    );
    gated_fake!(
        fake_memcpy,
        0x0041_605c,
        ssx3_ee::s15::f_0041605c__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MEMCPY);
        }
    );
    gated_fake!(
        fake_ea_alloc,
        0x0031_7d70,
        ssx3_ee::s10::f_00317d70__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_EA_ALLOC);
        }
    );
    gated_fake!(
        fake_pool8_init,
        0x0032_00e8,
        ssx3_ee::s10::f_003200e8__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL8);
        }
    );
    gated_fake!(
        fake_pool16_init,
        0x0032_0120,
        ssx3_ee::s10::f_00320120__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL16);
        }
    );
    gated_fake!(
        fake_pool32_init,
        0x0032_0158,
        ssx3_ee::s10::f_00320158__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL32);
        }
    );
    gated_fake!(
        fake_pool64_init,
        0x0032_0190,
        ssx3_ee::s10::f_00320190__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL64);
        }
    );
    gated_fake!(
        fake_pool128_init,
        0x0032_01d8,
        ssx3_ee::s10::f_003201d8__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL128);
        }
    );
    gated_fake!(
        fake_pool256_init,
        0x0032_0220,
        ssx3_ee::s10::f_00320220__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL256);
        }
    );
    gated_fake!(
        fake_pool512_init,
        0x0032_0270,
        ssx3_ee::s10::f_00320270__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL512);
        }
    );
    gated_fake!(
        fake_memalign,
        0x0031_f4e8,
        ssx3_ee::s10::f_0031f4e8__generated,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MEMALIGN);
        }
    );
    gated_fake!(
        fake_pool_alloc,
        0x0031_9e48,
        ssx3_ee::s10::f_00319e48__generated,
        |c| {
            c.bus.write64(CFG + CFG_A1J, c.g[A1][0]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOLALLOC);
        }
    );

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
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252658),
                fake_name,
                prev_cell(fake_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252960),
                fake_overhead,
                prev_cell(fake_overhead),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319B98),
                fake_get_size,
                prev_cell(fake_get_size),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6188),
                fake_move,
                prev_cell(fake_move),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002516D0),
                fake_init_block_header,
                prev_cell(fake_init_block_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320B68),
                fake_ceil_log2,
                prev_cell(fake_ceil_log2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252980),
                fake_alloc_named,
                prev_cell(fake_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252A10),
                fake_alloc_heap,
                prev_cell(fake_alloc_heap),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319B48),
                fake_free_internal,
                prev_cell(fake_free_internal),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_ea_alloc,
                prev_cell(fake_ea_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003200E8),
                fake_pool8_init,
                prev_cell(fake_pool8_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320120),
                fake_pool16_init,
                prev_cell(fake_pool16_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320158),
                fake_pool32_init,
                prev_cell(fake_pool32_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320190),
                fake_pool64_init,
                prev_cell(fake_pool64_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003201D8),
                fake_pool128_init,
                prev_cell(fake_pool128_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320220),
                fake_pool256_init,
                prev_cell(fake_pool256_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320270),
                fake_pool512_init,
                prev_cell(fake_pool512_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031F4E8),
                fake_memalign,
                prev_cell(fake_memalign),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319E48),
                fake_pool_alloc,
                prev_cell(fake_pool_alloc),
            );
        });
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

    fn write_block(c: &mut Cpu, node: u32, tag: u16, flags: u16, size: u32, next: u32, prev: u32) {
        c.bus.write16(node, tag);
        c.bus.write16(node + 2, flags);
        c.bus.write32(node + 4, size);
        c.bus.write32(node + 8, next);
        c.bus.write32(node + 0xc, prev);
    }

    /// Install one of the four free-list walk shapes around `blk`: forward immediate, forward
    /// one step, backward immediate and backward one step.
    fn setup_list(c: &mut Cpu, cls: u32, blk: u32, style: u32) {
        let low1 = OBJB.wrapping_sub(0x4000);
        let low2 = OBJB.wrapping_sub(0x2000);
        let high1 = OBJB.wrapping_add(0x2000);
        let high2 = OBJB.wrapping_add(0x4000);
        let sentinel = OBJB.wrapping_add(0x8000);
        match style {
            0 => {
                c.bus.write32(cls + CLS_NEXT, high1);
                c.bus.write32(cls + CLS_PREV, high1);
                c.bus.write32(high1 + FREE_PREV, sentinel);
            }
            1 => {
                c.bus.write32(cls + CLS_NEXT, low2);
                c.bus.write32(cls + CLS_PREV, high2);
                c.bus.write32(low2 + FREE_NEXT, high2);
                c.bus.write32(high2 + FREE_PREV, sentinel);
            }
            2 => {
                c.bus.write32(cls + CLS_NEXT, low2);
                c.bus.write32(cls + CLS_PREV, low2);
                c.bus.write32(low2 + FREE_NEXT, sentinel);
            }
            _ => {
                c.bus.write32(cls + CLS_NEXT, low1);
                c.bus.write32(cls + CLS_PREV, high1);
                c.bus.write32(high1 + FREE_PREV, low2);
                c.bus.write32(low2 + FREE_NEXT, sentinel);
            }
        }
        let _ = blk;
    }

    // --- MEM_HeapFreeBlock. --------------------------------------------------------------------
    // Branches: null `mem` (early return 1); locked/unlocked class; previous neighbour
    // allocated/free; next neighbour allocated/free (all four combinations); previous-size
    // alignment keep (`7 < size+overhead`) and clamp to 8 (tiny mode); split block kept at the
    // original node and moved to a new aligned candidate; free-list midpoint forward/backward
    // and both immediate and one-step walks; callee unwind at the overhead call.

    pair!(
        old_heap_free_block,
        new_heap_free_block,
        ssx3_ee::s06::f_002523d0__generated,
        a_mem_heap_free_block
    );

    #[test]
    fn mem_heap_free_block_boundary() {
        install();
        fakes::boundary(old_heap_free_block, new_heap_free_block, 120, &|c, seed| {
            base(c, seed, 0x2523d0);
            let shape = seed % 5;
            if shape == 0 {
                c.g[A0][0] = 0;
                c.pc = 0x0025_23d0;
                return;
            }
            let mode = (seed / 5) % 3;
            let locked = (seed / 15) % 2 == 1;
            let style = (seed / 30) % 4;
            let id = (seed / 60) % 2;
            let overhead = if mode == 2 { 0u64 } else { 0x10u64 };
            let name = if seed % 2 == 0 {
                0xdead_beef_0000_1000u64
            } else {
                0x2000u64
            };
            c.bus.write64(CFG + CFG_LOCK, 0x1111_2222_3333_4444);
            c.bus.write64(CFG + CFG_UNLOCK, 0x5555_6666_7777_8888);
            c.bus.write64(CFG + CFG_NAME, name);
            c.bus.write64(CFG + CFG_OVERHEAD, overhead);
            c.bus.write32(
                CFG + CFG_UNWIND,
                if seed % 11 == 0 {
                    MEM_GET_HEAP_BLOCK_OVERHEAD
                } else {
                    0
                },
            );
            c.bus.write32(heap_slot(id), CLS);
            c.bus.write32(CLS + CLS_QUANTUM, 0x10);
            c.bus.write32(CLS + CLS_LOCKED, locked as u32);
            c.bus.write32(CLS + CLS_MUTEX, CLS + 0x100);
            let prev_free = shape == 2 || shape == 4;
            let next_free = shape == 3 || shape == 4;
            write_block(c, NODE, 0x4246, id as u16, 0x40, FA, BA);
            let s1_size = match mode {
                0 => 0x1e0,
                1 => 0xe0,
                _ => 0,
            };
            if prev_free {
                write_block(c, BA, 0x424f, 0x4000 | id as u16, s1_size, FA, P0);
                c.bus.write32(BA + FREE_NEXT, XN);
                c.bus.write32(BA + FREE_PREV, YN);
                c.bus.write32(XN + FREE_PREV, 0);
                c.bus.write32(YN + FREE_NEXT, 0);
            } else {
                write_block(c, BA, 0x424f, id as u16, s1_size, FA, P0);
            }
            write_block(c, P0, 0x4246, id as u16, s1_size, 0, 0);
            if next_free {
                write_block(c, FA, 0x4246, 0x4000 | id as u16, 0x40, F2, NODE);
                c.bus.write32(FA + FREE_NEXT, XN);
                c.bus.write32(FA + FREE_PREV, YN);
                c.bus.write32(XN + FREE_PREV, 0);
                c.bus.write32(YN + FREE_NEXT, 0);
                write_block(c, F2, 0x4246, id as u16, 0x40, 0, NODE);
            } else {
                write_block(c, FA, 0x4246, id as u16, 0x40, F2, NODE);
                write_block(c, F2, 0x4246, id as u16, 0x40, 0, FA);
            }
            let (s1_node, s0_node) = if prev_free { (P0, BA) } else { (BA, NODE) };
            let total = s1_size.wrapping_add(overhead as u32);
            let min = if 7i64 < (total as i32 as i64) {
                total
            } else {
                8
            };
            let aligned = min.wrapping_add(0x10).wrapping_add(0xf) & 0xffff_fff0;
            let candidate = s1_node.wrapping_add(aligned);
            let expected = if s0_node == candidate {
                s0_node
            } else {
                candidate
            };
            setup_list(c, CLS, expected, style);
            let mem = NODE.wrapping_add(0x10);
            let hi = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | mem as u64;
            c.pc = 0x0025_23d0;
        });
    }

    // --- MEM_GetBlockSizeLocked. ---------------------------------------------------------------
    // Branches: straight-line lock / get-size / unlock; whole 64-bit memory pointer and size
    // result (including sign-extended and high-garbage words); unwind at the get-size call.

    pair!(
        old_get_size_locked,
        new_get_size_locked,
        ssx3_ee::s06::f_002525f8__generated,
        a_mem_get_block_size_locked
    );

    #[test]
    fn mem_get_block_size_locked_boundary() {
        install();
        fakes::boundary(old_get_size_locked, new_get_size_locked, 16, &|c, seed| {
            base(c, seed, 0x2525f8);
            c.bus.write64(CFG + CFG_LOCK, 0xaaaa_bbbb_cccc_ddddu64);
            c.bus.write64(CFG + CFG_UNLOCK, 0x1234_5678_9abc_def0u64);
            let sz = match seed % 4 {
                0 => 0u64,
                1 => 0x100,
                2 => 0xdead_beef_0000_1234,
                _ => 0xffff_ffff_ffff_ff80,
            };
            c.bus.write64(CFG + CFG_GET_SIZE, sz);
            c.bus.write32(
                CFG + CFG_UNWIND,
                if seed % 7 == 6 { MEM_GET_BLOCK_SIZE } else { 0 },
            );
            let hi = if seed % 2 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | 0x800010u64;
            c.pc = 0x0025_25f8;
        });
    }

    // --- MEM_GetBlockName. ---------------------------------------------------------------------
    // Leaf: returns zero for every input, ignores the data pointer.

    pair!(
        old_get_block_name,
        new_get_block_name,
        ssx3_ee::s06::f_00252658__generated,
        a_mem_get_block_name
    );

    #[test]
    fn mem_get_block_name_boundary() {
        install();
        fakes::boundary_mapped(
            old_get_block_name,
            new_get_block_name,
            16,
            &|c, seed| {
                base(c, seed, 0x252658);
                c.g[A0][0] = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64 | 0x1000
                } else {
                    0
                };
                c.pc = 0x0025_2658;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MEM_HeapShrinkBlock. ------------------------------------------------------------------
    // Branches: locked/unlocked; next block free (unlinked) / allocated; request >= 8, 0..7
    // (clamped to 8), -1 (grow to 0x40000000) and negative < -1 (wrapped low word); whole
    // high-word negative request; free run smaller than rounded request (shrink branch) and
    // larger (keep branch); tail <= 64 (no split) and > 64 (split into new block); all four
    // free-list midpoint/walk shapes; unwind at overhead and move calls.

    pair!(
        old_heap_shrink_block,
        new_heap_shrink_block,
        ssx3_ee::s06::f_00252718__generated,
        a_mem_heap_shrink_block
    );

    #[test]
    fn mem_heap_shrink_block_boundary() {
        install();
        fakes::boundary(
            old_heap_shrink_block,
            new_heap_shrink_block,
            80,
            &|c, seed| {
                base(c, seed, 0x252718);
                let cat = seed % 5;
                let next_free = (seed / 5) % 2 == 1;
                let locked = (seed / 10) % 2 == 1;
                let style = (seed / 20) % 4;
                let id = (seed / 40) % 2;
                c.bus.write64(CFG + CFG_LOCK, 0x1111_2222_3333_4444);
                c.bus.write64(CFG + CFG_UNLOCK, 0x5555_6666_7777_8888);
                c.bus.write64(CFG + CFG_OVERHEAD, 0x10);
                c.bus.write64(CFG + CFG_MOVE, 0x33);
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    if seed % 19 == 0 {
                        MEM_MOVE
                    } else if seed % 19 == 1 {
                        MEM_GET_HEAP_BLOCK_OVERHEAD
                    } else {
                        0
                    },
                );
                c.bus.write32(heap_slot(id), CLS);
                c.bus.write32(CLS + CLS_QUANTUM, 0x10);
                c.bus.write32(CLS + CLS_LOCKED, locked as u32);
                c.bus.write32(CLS + CLS_MUTEX, CLS + 0x100);
                let blk = NODE;
                let mem = blk.wrapping_add(0x10);
                let blk_size = 0x30 + (seed % 3) * 0x10;
                write_block(c, blk, 0x4246, id as u16, blk_size, FA, 0);
                if next_free {
                    write_block(c, FA, 0x424f, 0x4000 | id as u16, 0x40, F2, blk);
                    c.bus.write32(FA + FREE_NEXT, XN);
                    c.bus.write32(FA + FREE_PREV, YN);
                    c.bus.write32(XN + FREE_PREV, 0);
                    c.bus.write32(YN + FREE_NEXT, 0);
                } else {
                    write_block(c, FA, 0x4246, id as u16, 0x40, F2, blk);
                }
                write_block(c, F2, 0x4246, id as u16, 0x40, 0, FA);
                let size = match cat {
                    0 => {
                        if (seed / 5) % 2 == 0 {
                            0xffff_ffff_0000_0020u64
                        } else {
                            0x20u64
                        }
                    }
                    1 => {
                        if next_free {
                            0x3a0u64
                        } else {
                            0x1a0u64
                        }
                    }
                    2 => u64::MAX,
                    3 => 4u64,
                    _ => (-5i64) as u64,
                };
                let s2 = if next_free { F2 } else { FA };
                let avail = s2.wrapping_sub(blk).wrapping_sub(0x10);
                let overhead = 0x10u32;
                let mut want = size;
                if (want as i64) < 8 {
                    if want != u64::MAX {
                        if (want as i64) >= 0 {
                            want = 8;
                        }
                    } else {
                        want = 0x4000_0000;
                    }
                }
                let total = (want as u32).wrapping_add(overhead);
                let rounded = total.wrapping_add(0x10).wrapping_add(0xf) & 0xffff_fff0;
                let mut s0 = rounded.wrapping_sub(0x10);
                if (avail as i32 as i64) < (s0 as i32 as i64) {
                    s0 = avail;
                }
                let tail = avail.wrapping_sub(s0);
                let split = !((tail as i32 as i64) < 65);
                let expected = mem.wrapping_add(s0.wrapping_add(0x10));
                if split {
                    setup_list(c, CLS, expected, style);
                }
                let hi = if seed % 7 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | mem as u64;
                c.g[A1][0] = size;
                c.pc = 0x0025_2718;
            },
        );
    }

    // --- MEM_AllocNamedAligned. ----------------------------------------------------------------
    // Branches: Math_CeilLog2 result minus 2 negative/clamped to zero (single call) and
    // non-negative (second call); high bits of the tag and class byte; unwind at the first
    // Math_CeilLog2 call and at operator new.

    pair!(
        old_alloc_named_aligned,
        new_alloc_named_aligned,
        ssx3_ee::s06::f_00252980__generated,
        a_mem_alloc_named_aligned
    );

    #[test]
    fn mem_alloc_named_aligned_boundary() {
        install();
        fakes::boundary(
            old_alloc_named_aligned,
            new_alloc_named_aligned,
            36,
            &|c, seed| {
                base(c, seed, 0x252980);
                let ceil = [0u64, 1, 2, 10, 0x8000_0000, 0xffff_ffff][(seed % 6) as usize];
                let op = if seed % 2 == 0 {
                    0xdead_beef_0000_1000u64
                } else {
                    0x2000u64
                };
                c.bus.write64(CFG + CFG_CEIL, ceil);
                c.bus.write64(CFG + CFG_NEW, op);
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    match seed % 9 {
                        7 => MATH_CEIL_LOG2,
                        8 => OPERATOR_NEW_NAMED,
                        _ => 0,
                    },
                );
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | 0x100;
                c.g[A1][0] = hi | 0x40;
                c.g[A2][0] = hi | 0x80;
                c.g[A3][0] = hi | 0x10;
                c.g[T0][0] = hi | 0x0100_0000;
                c.pc = 0x0025_2980;
            },
        );
    }

    // --- MEM_AllocNamedAlignedHook. ------------------------------------------------------------
    // Branch: straight-line forwarding to MEM_AllocNamedAligned with t1 = 1; journaled t0/t1
    // and whole a0-a3; unwind at the callee.

    pair!(
        old_alloc_named_aligned_hook,
        new_alloc_named_aligned_hook,
        ssx3_ee::s06::f_00252f60__generated,
        a_mem_alloc_named_aligned_hook
    );

    #[test]
    fn mem_alloc_named_aligned_hook_boundary() {
        install();
        fakes::boundary(
            old_alloc_named_aligned_hook,
            new_alloc_named_aligned_hook,
            16,
            &|c, seed| {
                base(c, seed, 0x252f60);
                c.bus.write64(CFG + CFG_ALLOC_NAMED, 0xdead_beef_0000_4000);
                c.bus.write64(CFG + CFG_T0J, 0);
                c.bus.write64(CFG + CFG_T1J, 0);
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    if seed % 7 == 6 {
                        MEM_ALLOC_NAMED_ALIGNED
                    } else {
                        0
                    },
                );
                let hi = if seed % 2 == 0 {
                    0xfeed_face_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | 0x100;
                c.g[A1][0] = hi | 0x200;
                c.g[A2][0] = hi | 0x80;
                c.g[A3][0] = hi | 0x20;
                c.g[T0][0] = hi | 0x0100_0000;
                c.pc = 0x0025_2f60;
            },
        );
    }

    // --- MEM_HeapAllocAligned_Thunk. -----------------------------------------------------------
    // Branch: straight-line forwarding to MEM_HeapAllocAligned with t1 = 1; journaled t0/t1.

    pair!(
        old_heap_alloc_aligned_thunk,
        new_heap_alloc_aligned_thunk,
        ssx3_ee::s06::f_00252f80__generated,
        a_mem_heap_alloc_aligned_thunk
    );

    #[test]
    fn mem_heap_alloc_aligned_thunk_boundary() {
        install();
        fakes::boundary(
            old_heap_alloc_aligned_thunk,
            new_heap_alloc_aligned_thunk,
            16,
            &|c, seed| {
                base(c, seed, 0x252f80);
                c.bus.write64(CFG + CFG_ALLOC_HEAP, 0xdead_beef_0000_5000);
                c.bus.write64(CFG + CFG_T0J, 0);
                c.bus.write64(CFG + CFG_T1J, 0);
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    if seed % 7 == 6 {
                        MEM_HEAP_ALLOC_ALIGNED
                    } else {
                        0
                    },
                );
                let hi = if seed % 2 == 0 {
                    0xfeed_face_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | 0x100;
                c.g[A1][0] = hi | 0x200;
                c.g[A2][0] = hi | 0x80;
                c.g[A3][0] = hi | 0x20;
                c.g[T0][0] = hi | 0x40;
                c.pc = 0x0025_2f80;
            },
        );
    }

    // --- MEM_HeapAllocNamed128. ----------------------------------------------------------------
    // Branch: straight-line forwarding with a2 = 0x80, a3 = 0, t0 = heap, t1 = 1.

    pair!(
        old_heap_alloc_named128,
        new_heap_alloc_named128,
        ssx3_ee::s06::f_00252fc8__generated,
        a_mem_heap_alloc_named128
    );

    #[test]
    fn mem_heap_alloc_named128_boundary() {
        install();
        fakes::boundary(
            old_heap_alloc_named128,
            new_heap_alloc_named128,
            16,
            &|c, seed| {
                base(c, seed, 0x252fc8);
                c.bus.write64(CFG + CFG_ALLOC_HEAP, 0x2000);
                c.bus.write64(CFG + CFG_T0J, 0);
                c.bus.write64(CFG + CFG_T1J, 0);
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    if seed % 7 == 6 {
                        MEM_HEAP_ALLOC_ALIGNED
                    } else {
                        0
                    },
                );
                let hi = if seed % 2 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | 0x100;
                c.g[A1][0] = hi | 0x200;
                c.g[A2][0] = hi | 0x30;
                c.g[A3][0] = hi | 0x40;
                c.pc = 0x0025_2fc8;
            },
        );
    }

    // --- MEM_AllocNamedUnaligned. --------------------------------------------------------------
    // Branch: straight-line forwarding with a2 = 0, a3 = 0, t0 = heap, t1 = 0.

    pair!(
        old_alloc_named_unaligned,
        new_alloc_named_unaligned,
        ssx3_ee::s06::f_00252ff0__generated,
        a_mem_alloc_named_unaligned
    );

    #[test]
    fn mem_alloc_named_unaligned_boundary() {
        install();
        fakes::boundary(
            old_alloc_named_unaligned,
            new_alloc_named_unaligned,
            16,
            &|c, seed| {
                base(c, seed, 0x252ff0);
                c.bus.write64(CFG + CFG_ALLOC_NAMED, 0x2000);
                c.bus.write64(CFG + CFG_T0J, 0);
                c.bus.write64(CFG + CFG_T1J, 0);
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    if seed % 7 == 6 {
                        MEM_ALLOC_NAMED_ALIGNED
                    } else {
                        0
                    },
                );
                let hi = if seed % 2 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | 0x100;
                c.g[A1][0] = hi | 0x200;
                c.g[A2][0] = hi | 0x30;
                c.g[A3][0] = hi | 0x40;
                c.pc = 0x0025_2ff0;
            },
        );
    }

    // --- MEM_HeapAllocNamedUnaligned. ----------------------------------------------------------
    // Branch: straight-line forwarding to MEM_HeapAllocAligned with t1 = 0; normal entry only
    // (the other resume entry points are handled by the generated wrapper before the override).

    pair!(
        old_heap_alloc_named_unaligned,
        new_heap_alloc_named_unaligned,
        ssx3_ee::s06::f_00253018__generated,
        a_mem_heap_alloc_named_unaligned
    );

    #[test]
    fn mem_heap_alloc_named_unaligned_boundary() {
        install();
        fakes::boundary(
            old_heap_alloc_named_unaligned,
            new_heap_alloc_named_unaligned,
            16,
            &|c, seed| {
                base(c, seed, 0x253018);
                c.bus.write64(CFG + CFG_ALLOC_HEAP, 0x2000);
                c.bus.write64(CFG + CFG_T0J, 0);
                c.bus.write64(CFG + CFG_T1J, 0);
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    if seed % 7 == 6 {
                        MEM_HEAP_ALLOC_ALIGNED
                    } else {
                        0
                    },
                );
                let hi = if seed % 2 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | 0x100;
                c.g[A1][0] = hi | 0x200;
                c.g[A2][0] = hi | 0x30;
                c.g[A3][0] = hi | 0x40;
                c.pc = 0x0025_3018;
            },
        );
    }

    // --- MEM_AllocAnon_2 / MEM_HeapAllocAnon_2 / MEM_AllocAnon / MEM_HeapAllocAnon. -------------
    // Straight-line wrappers: `(0, size, 0, 0, 0, t1)` with t1 = 1 for the `_2` variants and 0
    // for the plain variants; whole size forwarding and unwind at the callee.

    pair!(
        old_alloc_anon_2,
        new_alloc_anon_2,
        ssx3_ee::s06::f_00253040__generated,
        a_mem_alloc_anon_2
    );
    pair!(
        old_heap_alloc_anon_2,
        new_heap_alloc_anon_2,
        ssx3_ee::s06::f_00253070__generated,
        a_mem_heap_alloc_anon_2
    );
    pair!(
        old_alloc_anon,
        new_alloc_anon,
        ssx3_ee::s06::f_002530a0__generated,
        a_mem_alloc_anon
    );
    pair!(
        old_heap_alloc_anon,
        new_heap_alloc_anon,
        ssx3_ee::s06::f_002530d0__generated,
        a_mem_heap_alloc_anon
    );

    fn setup_anon(c: &mut Cpu, seed: u32, salt: u64, target: u32, pc: u32) {
        base(c, seed, salt);
        let named = target == MEM_ALLOC_NAMED_ALIGNED;
        c.bus.write64(CFG + CFG_ALLOC_NAMED, 0xdead_beef_0000_6000);
        c.bus.write64(CFG + CFG_ALLOC_HEAP, 0xdead_beef_0000_7000);
        c.bus.write64(CFG + CFG_T0J, 0);
        c.bus.write64(CFG + CFG_T1J, 0);
        c.bus
            .write32(CFG + CFG_UNWIND, if seed % 7 == 6 { target } else { 0 });
        let hi = if seed % 2 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = hi | 0x100;
        if !named {
            // The heap wrappers in this fixture leave A0 as the size word through the same arm.
            c.g[A0][0] = hi | 0x200;
        }
        c.pc = pc;
    }

    #[test]
    fn mem_alloc_anon_2_boundary() {
        install();
        fakes::boundary(old_alloc_anon_2, new_alloc_anon_2, 16, &|c, seed| {
            setup_anon(c, seed, 0x253040, MEM_ALLOC_NAMED_ALIGNED, 0x0025_3040);
        });
    }

    #[test]
    fn mem_heap_alloc_anon_2_boundary() {
        install();
        fakes::boundary(
            old_heap_alloc_anon_2,
            new_heap_alloc_anon_2,
            16,
            &|c, seed| {
                setup_anon(c, seed, 0x253070, MEM_HEAP_ALLOC_ALIGNED, 0x0025_3070);
            },
        );
    }

    #[test]
    fn mem_alloc_anon_boundary() {
        install();
        fakes::boundary(old_alloc_anon, new_alloc_anon, 16, &|c, seed| {
            setup_anon(c, seed, 0x2530a0, MEM_ALLOC_NAMED_ALIGNED, 0x0025_30a0);
        });
    }

    #[test]
    fn mem_heap_alloc_anon_boundary() {
        install();
        fakes::boundary(old_heap_alloc_anon, new_heap_alloc_anon, 16, &|c, seed| {
            setup_anon(c, seed, 0x2530d0, MEM_HEAP_ALLOC_ALIGNED, 0x0025_30d0);
        });
    }

    // --- MEM_ResizeBlock. ----------------------------------------------------------------------
    // Branches: request smaller than the old usable size (copy the request) and not smaller
    // (re-measure under the lock and copy the old usable size); whole 64-bit comparisons,
    // pointer and sizes; unwind at the allocation, block-size, memcpy and free calls.

    pair!(
        old_resize_block,
        new_resize_block,
        ssx3_ee::s10::f_00319bd8__generated,
        a_mem_resize_block
    );

    #[test]
    fn mem_resize_block_boundary() {
        install();
        fakes::boundary(old_resize_block, new_resize_block, 48, &|c, seed| {
            base(c, seed, 0x319bd8);
            let new_ptr = if seed % 2 == 0 {
                0xdead_beef_0000_2000u64
            } else {
                0x0040_0000u64
            };
            let old_usable = if seed % 4 == 0 {
                0xdead_beef_0000_0100u64
            } else {
                0x100u64
            };
            c.bus.write64(CFG + CFG_NEW, new_ptr);
            c.bus.write64(CFG + CFG_GET_SIZE, old_usable);
            c.bus.write64(CFG + CFG_FREE_INTERNAL, 0x77);
            c.bus.write64(CFG + CFG_MEMCPY, 0x33);
            c.bus.write64(CFG + CFG_LOCK, 0x11);
            c.bus.write64(CFG + CFG_UNLOCK, 0x22);
            c.bus.write32(
                CFG + CFG_UNWIND,
                match seed % 13 {
                    0 => OPERATOR_NEW_NAMED,
                    1 => MEM_GET_BLOCK_SIZE,
                    2 => MEMCPY,
                    3 => MEM_FREE_INTERNAL,
                    _ => 0,
                },
            );
            let new_size = match seed % 6 {
                0 => 0x40u64,
                1 => 0x200,
                2 => 0x100,
                3 => 0x200,
                4 => 0,
                _ => u64::MAX,
            };
            let hi = if seed % 2 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | 0x3000;
            c.g[A1][0] = new_size;
            c.pc = 0x0031_9bd8;
        });
    }

    // --- Frame heap stubs. ---------------------------------------------------------------------
    // Leaves: the begin stub returns leaving v0 untouched, the check stub returns zero.

    pair!(
        old_frame_begin_stub,
        new_frame_begin_stub,
        ssx3_ee::s10::f_00319d10__generated,
        a_mem_frame_begin_stub
    );
    pair!(
        old_frame_check_stub,
        new_frame_check_stub,
        ssx3_ee::s10::f_00319d18__generated,
        a_mem_frame_check_stub
    );

    #[test]
    fn mem_frame_begin_stub_boundary() {
        install();
        fakes::boundary_mapped(
            old_frame_begin_stub,
            new_frame_begin_stub,
            8,
            &|c, seed| {
                base(c, seed, 0x319d10);
                c.g[A0][0] = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64 | 0x1000
                } else {
                    0x2000
                };
                c.pc = 0x0031_9d10;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn mem_frame_check_stub_boundary() {
        install();
        fakes::boundary_mapped(
            old_frame_check_stub,
            new_frame_check_stub,
            8,
            &|c, seed| {
                base(c, seed, 0x319d18);
                c.g[A0][0] = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64 | 0x1000
                } else {
                    0x2000
                };
                c.pc = 0x0031_9d18;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MEM_InitSmallBlockPools. --------------------------------------------------------------
    // Branches: seven allocate/init pairs, per-pool gp slot publishes and the pools-ready flag;
    // distinct whole fake results truncated into the slots; last callee's whole v0 preserved.

    pair!(
        old_init_small_block_pools,
        new_init_small_block_pools,
        ssx3_ee::s10::f_00319d20__generated,
        a_mem_init_small_block_pools
    );

    #[test]
    fn mem_init_small_block_pools_boundary() {
        install();
        fakes::boundary(
            old_init_small_block_pools,
            new_init_small_block_pools,
            8,
            &|c, seed| {
                base(c, seed, 0x319d20);
                c.bus.write64(CFG + CFG_EA_ALLOC, 0x0044_0000);
                c.bus.write64(CFG + CFG_POOL8, 0xaaaa_0000_0000_0008);
                c.bus.write64(CFG + CFG_POOL16, 0xbbbb_0000_0000_0010);
                c.bus.write64(CFG + CFG_POOL32, 0xcccc_0000_0000_0018);
                c.bus.write64(CFG + CFG_POOL64, 0xdddd_0000_0000_0020);
                c.bus.write64(CFG + CFG_POOL128, 0xeeee_0000_0000_0028);
                c.bus.write64(CFG + CFG_POOL256, 0xffff_0000_0000_0030);
                c.bus.write64(CFG + CFG_POOL512, 0x1234_0000_0000_0038);
                c.bus.write32(CFG + CFG_UNWIND, 0);
                c.pc = 0x0031_9d20;
            },
        );
    }

    // --- MEM_HeapMemalignOffset. ---------------------------------------------------------------
    // Branch: straight-line forwarding of whole a0-a3 to DLHeap_MemalignOffset; unwind at the
    // callee.

    pair!(
        old_heap_memalign_offset,
        new_heap_memalign_offset,
        ssx3_ee::s10::f_00320078__generated,
        a_mem_heap_memalign_offset
    );

    #[test]
    fn mem_heap_memalign_offset_boundary() {
        install();
        fakes::boundary(
            old_heap_memalign_offset,
            new_heap_memalign_offset,
            16,
            &|c, seed| {
                base(c, seed, 0x320078);
                c.bus.write64(
                    CFG + CFG_MEMALIGN,
                    if seed % 2 == 0 {
                        0xdead_beef_0000_4000
                    } else {
                        0x0000_0000_0000_5000
                    },
                );
                c.bus.write32(
                    CFG + CFG_UNWIND,
                    if seed % 7 == 6 {
                        MEM_HEAP_MEMALIGN_OFFSET
                    } else {
                        0
                    },
                );
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | 0x2000;
                c.g[A1][0] = hi | 0x10;
                c.g[A2][0] = hi | 0x40;
                c.g[A3][0] = hi | 0x8;
                c.pc = 0x0032_0078;
            },
        );
    }

    // --- Small-block pool initialisers. --------------------------------------------------------
    // Leaves: each threads its arena's free list and head/terminator and returns the whole
    // arena pointer (including high garbage); seed-shifted arena bases.

    pair!(
        old_init_pool8,
        new_init_pool8,
        ssx3_ee::s10::f_003200e8__generated,
        a_mem_init_pool8
    );
    pair!(
        old_init_pool16,
        new_init_pool16,
        ssx3_ee::s10::f_00320120__generated,
        a_mem_init_pool16
    );
    pair!(
        old_init_pool32,
        new_init_pool32,
        ssx3_ee::s10::f_00320158__generated,
        a_mem_init_pool32
    );
    pair!(
        old_init_pool64,
        new_init_pool64,
        ssx3_ee::s10::f_00320190__generated,
        a_mem_init_pool64
    );
    pair!(
        old_init_pool128,
        new_init_pool128,
        ssx3_ee::s10::f_003201d8__generated,
        a_mem_init_pool128
    );
    pair!(
        old_init_pool256,
        new_init_pool256,
        ssx3_ee::s10::f_00320220__generated,
        a_mem_init_pool256
    );
    pair!(
        old_init_pool512,
        new_init_pool512,
        ssx3_ee::s10::f_00320270__generated,
        a_mem_init_pool512
    );

    fn setup_pool(c: &mut Cpu, seed: u32, salt: u64, pc: u32) {
        base(c, seed, salt);
        let arena = ARENA + (seed % 4) * 0x100;
        let hi = if seed % 2 == 0 {
            0xdead_beef_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = hi | arena as u64;
        c.pc = pc;
    }

    #[test]
    fn mem_init_pool8_boundary() {
        install();
        fakes::boundary_mapped(
            old_init_pool8,
            new_init_pool8,
            8,
            &|c, seed| setup_pool(c, seed, 0x3200e8, 0x0032_00e8),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn mem_init_pool16_boundary() {
        install();
        fakes::boundary_mapped(
            old_init_pool16,
            new_init_pool16,
            8,
            &|c, seed| setup_pool(c, seed, 0x320120, 0x0032_0120),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn mem_init_pool32_boundary() {
        install();
        fakes::boundary_mapped(
            old_init_pool32,
            new_init_pool32,
            8,
            &|c, seed| setup_pool(c, seed, 0x320158, 0x0032_0158),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn mem_init_pool64_boundary() {
        install();
        fakes::boundary_mapped(
            old_init_pool64,
            new_init_pool64,
            8,
            &|c, seed| setup_pool(c, seed, 0x320190, 0x0032_0190),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn mem_init_pool128_boundary() {
        install();
        fakes::boundary_mapped(
            old_init_pool128,
            new_init_pool128,
            8,
            &|c, seed| setup_pool(c, seed, 0x3201d8, 0x0032_01d8),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn mem_init_pool256_boundary() {
        install();
        fakes::boundary_mapped(
            old_init_pool256,
            new_init_pool256,
            8,
            &|c, seed| setup_pool(c, seed, 0x320220, 0x0032_0220),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn mem_init_pool512_boundary() {
        install();
        fakes::boundary_mapped(
            old_init_pool512,
            new_init_pool512,
            8,
            &|c, seed| setup_pool(c, seed, 0x320270, 0x0032_0270),
            fakes::kernel_map,
            &[],
        );
    }

    // --- MEM_Pool8Alloc. -----------------------------------------------------------------------
    // Branches: non-empty free list (head popped, next head stored, head returned sign-extended)
    // and empty list (head is zero: MEM_PoolAlloc(0xc, a1) fallback with whole a1 forwarded;
    // journaled a1 and whole v0 returned).

    pair!(
        old_pool8_alloc,
        new_pool8_alloc,
        ssx3_ee::s10::f_003202c0__generated,
        a_mem_pool8_alloc
    );

    #[test]
    fn mem_pool8_alloc_boundary() {
        install();
        fakes::boundary(old_pool8_alloc, new_pool8_alloc, 24, &|c, seed| {
            base(c, seed, 0x3202c0);
            let pool = F + 0x0001_0000 + (seed % 4) * 0x40;
            c.bus.write64(CFG + CFG_POOLALLOC, 0xbeef_0000_0000_3000);
            c.bus.write64(CFG + CFG_A1J, 0);
            c.bus.write32(CFG + CFG_UNWIND, 0);
            if seed % 3 == 0 {
                c.bus.write32(pool + POOL8_FREE, 0);
            } else {
                let head = F + 0x0001_2000 + 8 * (seed % 8);
                c.bus.write32(pool + POOL8_FREE, head);
                let next = if seed % 2 == 0 { 0 } else { head + 8 };
                c.bus.write32(head, next);
            }
            let hi = if seed % 2 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | pool as u64;
            c.g[A1][0] = if seed % 2 == 0 {
                0xdead_beef_0000_0040u64
            } else {
                0x80u64
            };
            c.pc = 0x0032_02c0;
        });
    }

    // --- MEM_ReportPoolStat0..6. ---------------------------------------------------------------
    // Leaves: no-ops that return leaving all registers untouched.

    pair!(
        old_report0,
        new_report0,
        ssx3_ee::s10::f_00320518__generated,
        a_mem_report_pool_stat
    );
    pair!(
        old_report1,
        new_report1,
        ssx3_ee::s10::f_00320520__generated,
        a_mem_report_pool_stat
    );
    pair!(
        old_report2,
        new_report2,
        ssx3_ee::s10::f_00320528__generated,
        a_mem_report_pool_stat
    );
    pair!(
        old_report3,
        new_report3,
        ssx3_ee::s10::f_00320530__generated,
        a_mem_report_pool_stat
    );
    pair!(
        old_report4,
        new_report4,
        ssx3_ee::s10::f_00320538__generated,
        a_mem_report_pool_stat
    );
    pair!(
        old_report5,
        new_report5,
        ssx3_ee::s10::f_00320540__generated,
        a_mem_report_pool_stat
    );
    pair!(
        old_report6,
        new_report6,
        ssx3_ee::s10::f_00320548__generated,
        a_mem_report_pool_stat
    );

    fn setup_report(c: &mut Cpu, seed: u32, salt: u64, pc: u32) {
        base(c, seed, salt);
        c.g[RA][0] = sx(F + 0x300 + 0x10 * (seed % 8));
        c.pc = pc;
    }

    macro_rules! report_test {
        ($test:ident, $old:ident, $new:ident, $salt:expr, $pc:expr) => {
            #[test]
            fn $test() {
                install();
                fakes::boundary_mapped(
                    $old,
                    $new,
                    8,
                    &|c, seed| setup_report(c, seed, $salt, $pc),
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    report_test!(
        mem_report_pool_stat0_boundary,
        old_report0,
        new_report0,
        0x320518,
        0x0032_0518
    );
    report_test!(
        mem_report_pool_stat1_boundary,
        old_report1,
        new_report1,
        0x320520,
        0x0032_0520
    );
    report_test!(
        mem_report_pool_stat2_boundary,
        old_report2,
        new_report2,
        0x320528,
        0x0032_0528
    );
    report_test!(
        mem_report_pool_stat3_boundary,
        old_report3,
        new_report3,
        0x320530,
        0x0032_0530
    );
    report_test!(
        mem_report_pool_stat4_boundary,
        old_report4,
        new_report4,
        0x320538,
        0x0032_0538
    );
    report_test!(
        mem_report_pool_stat5_boundary,
        old_report5,
        new_report5,
        0x320540,
        0x0032_0540
    );
    report_test!(
        mem_report_pool_stat6_boundary,
        old_report6,
        new_report6,
        0x320548,
        0x0032_0548
    );

    // --- MEM_GetHeapInfo (n47). ------------------------------------------------------------------
    // The old body runs the real `DLHeap_Mallinfo` (its entry is dropped by the map; the typed side
    // folds it into `dlheap_mallinfo_value`) over a minimal arena: top chunk present, empty fast
    // bins, 95 self-looped regular bins. Branches: the arena word (and so `uordblks`) varies with
    // the seed, the heap total is above and below it (positive and wrapped result).

    pair!(
        old_get_heap_info,
        new_get_heap_info,
        ssx3_ee::s10::f_003199d0__generated,
        a_mem_get_heap_info
    );

    fn heap_info_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_fc20 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn mem_get_heap_info_boundary() {
        install();
        fakes::boundary_mapped(
            old_get_heap_info,
            new_get_heap_info,
            12,
            &|c, seed| {
                base(c, seed, 0x3199d0);
                c.pc = 0x0031_99d0;
                let av = F + 0x0001_0000;
                let top = F + 0x0001_8000;
                c.bus.write32(MAIN_DLHEAP, av);
                c.bus.write32(av + 0x30, top);
                c.bus.write32(top + 4, 0x1235 + (seed % 4) * 0x10);
                c.bus.write32(av + 0x368, 0x8000 + seed * 0x40);
                for k in 1..=95u32 {
                    let h = av + 0x30 + 8 * k;
                    c.bus.write32(h + 0xc, h);
                    c.bus.write32(h + 8, h);
                }
                let total = if seed % 3 == 0 { 0x10_0000 } else { 0x40 };
                c.bus.write32(GAME_GP + GP_HEAP_TOTAL, total);
            },
            heap_info_map,
            &[],
        );
    }
}
