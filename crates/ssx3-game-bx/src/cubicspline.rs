//! `cubicspline` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-cubicspline-1`): the dlmalloc large-bin index, usable size, arena init, memalign
//! and free, the small-block pool allocators, the cubic-spline evaluator and point adder.
//!
//! The allocator structures (the malloc_state pointed to by the heap word, chunk headers, free
//! lists) and the cubic-spline / key records keep their guest addresses and layouts because the
//! remaining register-level code still reads them; fields are reached through the named offsets
//! below. Calls into code that is still register-level (same-unit calls included) go through
//! `call_full` by address with whole 64-bit argument lanes, so the call logs match the generated
//! bodies'. Floats: `cCSICubicSpline_Evaluate` only compares the spline's float words with the
//! PS2 total order (`FpuF32::lt`/`le`) and `AddPoint` only stores the raw argument bits; no FPU
//! arithmetic is done. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument lanes for callees that ignore them (the `a1`/`a2` left by
//! `Evaluate`'s segment calls, `AddPoint`'s solve call, the `t0`/`t1` scratch, the stale `a0` of
//! `__errno`), and event back-edge delivery timing in the pow2 growth loop and binary search
//! (still delivered when already due). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEMSET: u32 = 0x003e_6448;
const EVAL_SEGMENT: u32 = 0x0031_d5a8;
const SOLVE: u32 = 0x0031_d8b0;

const POOL8_ALLOC: u32 = 0x0032_02c0;
const POOL16_ALLOC: u32 = 0x0032_02f8;
const POOL32_ALLOC: u32 = 0x0032_0330;
const POOL64_ALLOC: u32 = 0x0032_0368;
const POOL128_ALLOC: u32 = 0x0032_03b8;
const POOL256_ALLOC: u32 = 0x0032_0408;
const POOL512_ALLOC: u32 = 0x0032_0448;
const MEM_ALLOC_INTERNAL: u32 = 0x0031_9a90;
const MEM_POOL_ALLOC: u32 = 0x0031_9e48;

const DLHEAP_MALLOC: u32 = 0x0031_e818;
const DLHEAP_FREE: u32 = 0x0031_ed60;
const DLHEAP_CONSOLIDATE: u32 = 0x0031_eee8;
const DLHEAP_SYS_TRIM: u32 = 0x0031_e6d8;
const ERRNO: u32 = 0x0041_5fb8;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp`-relative small-block pool slots and the "pools ready" flag.
const GP_POOL8_SLOT: u32 = 0x2a70;
const GP_POOL16_SLOT: u32 = 0x2a60;
const GP_POOL32_SLOT: u32 = 0x2a6c;
const GP_POOL64_SLOT: u32 = 0x2a7c;
const GP_POOL128_SLOT: u32 = 0x2a84;
const GP_POOL256_SLOT: u32 = 0x2a78;
const GP_POOL512_SLOT: u32 = 0x2a68;
const GP_POOLS_READY: u32 = 0xdd8;

/// Free-list head offsets inside the pool objects.
const POOL64_FREE_HEAD: u32 = 0x3_2000;
const POOL256_FREE_HEAD: u32 = 0x2_0000;
const POOL64_SIZE: u32 = 0x44;
const POOL256_SIZE: u32 = 0x104;

/// dlmalloc chunk header bits: previous chunk in use, chunk is mmapped.
const PREV_INUSE: u64 = 0x1;
const IS_MMAPPED: u64 = 0x2;
const SIZE_MASK: u64 = 0xffff_ffff_ffff_fffc;

/// `*heap` header (`malloc_state`) offsets.
const DL_TOP: u32 = 0x30;
const DL_UNSORTED: u32 = 0x38;
const DL_UNSORTED_FD: u32 = 0x40;
const DL_TRIM_THRESHOLD: u32 = 0x344;
const DL_TOP_PAD: u32 = 0x348;
const DL_CONSOLIDATE_THRESHOLD: u64 = 0x4000;

/// dlmalloc chunk fields: previous size (`+0`), size with flags (`+4`), `fd` (`+8`), `bk` (`+0xc`).
const CHUNK_SIZE: u32 = 0x4;
const CHUNK_FD: u32 = 0x8;
const CHUNK_BK: u32 = 0xc;

/// `ENOMEM` stored through `__errno()`.
const ENOMEM: u64 = 0xc;

/// `cCSICubicSpline` header: flags word (bits 11..18 capacity/count, bits 19..26 current
/// segment), end time at `+4`, segment array at `+8`; segments are 0x14 bytes with x at `+0x10`.
const SPLINE_FLAGS: u32 = 0x0;
const SPLINE_END_TIME: u32 = 0x4;
const SPLINE_SEGMENTS: u32 = 0x8;
const SPLINE_COUNT_SHIFT: u32 = 11;
const SPLINE_CUR_SHIFT: u32 = 19;
const SPLINE_CUR_CLEAR: u32 = 0xf807_ffff;
const SEG_SIZE: u32 = 0x14;
const SEG_X: u32 = 0x10;
const SPLINE_SOLVED: u32 = 0x4;
const SPLINE_ADDED_MASK: u32 = 0xffff_f807;

/// Search-loop back edge of `cCSICubicSpline_Evaluate`.
const EVAL_SEARCH_HEAD: u32 = 0x0031_e060;
/// Power-of-two growth loop back edge of `DLHeap_Memalign`.
const MEMALIGN_POW2_HEAD: u32 = 0x0031_f338;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- DLHeap_LargeBinIndex (0x31e1d8). ----------------------------------------------------------

/// `int DLHeap_LargeBinIndex(uint size)` (0x31e1d8): the free-list bin for a large allocation
/// (0x5f when the size index `size >> 8` is at least 0x10000).
pub fn dlheap_large_bin_index(size: u32) -> u64 {
    let mut x = size >> 8;
    if x >= 0x10000 {
        return 0x5f;
    }
    let mut n = (x.wrapping_sub(0x100) >> 16) & 8;
    x = x.wrapping_shl(n);
    let shift = (x.wrapping_sub(0x1000) >> 16) & 4;
    n = n.wrapping_add(shift);
    x = x.wrapping_shl(shift);
    let shift = (x.wrapping_sub(0x4000) >> 16) & 2;
    n = n.wrapping_add(shift);
    x = x.wrapping_shl(shift);
    let shifted = x >> 14;
    let top = shifted & !(shifted >> 1);
    let a1 = 13u32.wrapping_add(top).wrapping_sub(n);
    let v1 = a1.wrapping_shl(2);
    let v0 = (size.wrapping_shr(a1.wrapping_add(6) & 31) & 3).wrapping_add(0x20);
    sx(v1.wrapping_add(v0))
}

// --- DLHeap_UsableSize (0x31fbb8). -------------------------------------------------------------

/// `uint DLHeap_UsableSize(void* block)` (0x31fbb8; the block is in `a1`): usable payload size
/// from the chunk header word at `block - 4`. A null block is zero; an mmapped chunk answers
/// `(head & ~3) - 8`; otherwise the next-chunk word at `(block - 8) + (head & ~1) + 4` decides
/// between `(head & ~3) - 4` (previous-in-use bit set) and zero.
pub fn dlheap_usable_size(c: &mut Cpu, block: u64) -> u64 {
    if block == 0 {
        return 0;
    }
    let a0 = c.lw((block as u32).wrapping_sub(4));
    let a1 = sx((block as u32).wrapping_sub(8));
    if (a0 & IS_MMAPPED) == 0 {
        let v0 = sx((a1 as u32).wrapping_add((a0 & 0xffff_ffff_ffff_fffe) as u32));
        let v1 = c.lw((v0 as u32).wrapping_add(4)) & 1;
        if v1 != 0 {
            return sx(((a0 & SIZE_MASK) as u32).wrapping_sub(4));
        }
        return 0;
    }
    sx(((a0 & SIZE_MASK) as u32).wrapping_sub(8))
}

// --- DLHeap_InitArena (0x31ff60). --------------------------------------------------------------

/// `void DLHeap_InitArena(void* heap, uint base, uint size)` (0x31ff60): carve a 16-byte
/// aligned block (`start`) out of the arena, zero 0x378 bytes with `memset`, then initialise the
/// heap header (`+0`/`+4` = start, `+8`/`+4` = start + 0x380, `+0xc` = remaining size less
/// 0x380). Returns the new remaining size (the old body's live `v0`).
pub fn dl_heap_init_arena(c: &mut Cpu, heap_full: u64, base: u64, size: u64) -> R<u64> {
    let this = heap_full as u32;
    let base_low = base as u32;
    let size_low = size as u32;
    let mask: u64 = 0xffff_ffff_ffff_fff0;
    let start_v = sx(base_low.wrapping_add(0xf)) & mask;
    let start = start_v as u32;
    let offset = sx(start.wrapping_sub(base_low));
    let remaining = sx(size_low.wrapping_sub(offset as u32)) & mask;
    wr32(c, this.wrapping_add(0xc), remaining as u32);
    wr32(c, this.wrapping_add(0x4), start);
    wr32(c, this, start);
    call_full(c, MEMSET, [start_v, 0, 0x378, 0, 0, 0, 0, 0])?;
    let v1 = sx(rd32(c, this.wrapping_add(0x4)).wrapping_add(0x380));
    let v0 = sx(rd32(c, this.wrapping_add(0xc)).wrapping_sub(0x380));
    wr32(c, this.wrapping_add(0x8), v1 as u32);
    wr32(c, this.wrapping_add(0xc), v0 as u32);
    wr32(c, this.wrapping_add(0x4), v1 as u32);
    Ok(v0)
}

// --- cCSICubicSpline_Evaluate (0x31dee0). -----------------------------------------------------

/// `float cCSICubicSpline_Evaluate(cCSICubicSpline* s, float t)` (0x31dee0): evaluate the
/// segment holding `t` through `EvalSegment`. The current segment is tried first (its start <= t
/// <= the next segment's start, or the end time for the last); otherwise t before it selects
/// segment 0 when t is before segment 1's start, t after it selects the last segment when the
/// current is just before it and the next segment when t is before the one after it; otherwise a
/// binary search over the segment starts. The found segment becomes current in the flags word.
pub fn c_csi_cubic_spline_evaluate(c: &mut Cpu, this_full: u64, t: FpuF32) -> R<()> {
    let spline = this_full as u32;
    let w0 = rd32(c, spline.wrapping_add(SPLINE_FLAGS));
    let count = (w0 >> SPLINE_COUNT_SHIFT) & 0xff;
    let cur = (w0 >> SPLINE_CUR_SHIFT) & 0xff;
    let last = sx(count.wrapping_sub(1));
    let segs = c.lw(spline.wrapping_add(SPLINE_SEGMENTS));
    let segs_low = segs as u32;
    let upper = if last != cur as u64 {
        let current = segs_low.wrapping_add(cur.wrapping_mul(SEG_SIZE));
        sx(current.wrapping_add(SEG_SIZE + SEG_X))
    } else {
        sx(spline.wrapping_add(SPLINE_END_TIME))
    };

    let flags_word = rd32(c, spline.wrapping_add(SPLINE_FLAGS));
    let cur2 = (flags_word >> SPLINE_CUR_SHIFT) & 0xff;
    let cur_ptr = sx(segs_low.wrapping_add(cur2.wrapping_mul(SEG_SIZE)));
    let seg_x = FpuF32(c.lw((cur_ptr as u32).wrapping_add(SEG_X)) as u32);
    if seg_x.le(t) {
        let upper_x = FpuF32(c.lw(upper as u32) as u32);
        if t.le(upper_x) {
            let _ = call_full(c, EVAL_SEGMENT, [cur_ptr, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
    }

    if t.lt(seg_x) {
        // Before the current one: segment 0 when t < segment 1's start.
        let seg1_x = FpuF32(c.lw(segs_low.wrapping_add(SEG_SIZE + SEG_X)) as u32);
        if t.lt(seg1_x) {
            wr32(
                c,
                spline.wrapping_add(SPLINE_FLAGS),
                flags_word & SPLINE_CUR_CLEAR,
            );
            let _ = call_full(c, EVAL_SEGMENT, [segs, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
    } else {
        // After it: the last segment when the current is the one before it.
        let last_minus_one = sx(count.wrapping_sub(2));
        if cur2 as u64 == last_minus_one {
            let last_low = last as u32;
            let seg_ptr = sx(segs_low.wrapping_add(last_low.wrapping_mul(SEG_SIZE)));
            let new_flags = (flags_word & SPLINE_CUR_CLEAR)
                | ((last_low & 0xff).wrapping_shl(SPLINE_CUR_SHIFT));
            wr32(c, spline.wrapping_add(SPLINE_FLAGS), new_flags);
            let _ = call_full(c, EVAL_SEGMENT, [seg_ptr, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
        // The next one when t is before the start of the one after it.
        let probe = sx(segs_low.wrapping_add(cur2.wrapping_mul(SEG_SIZE)));
        let limit_x = FpuF32(c.lw((probe as u32).wrapping_add(2 * SEG_SIZE + SEG_X)) as u32);
        if t.lt(limit_x) {
            let next_cur = cur2.wrapping_add(1) & 0xff;
            let new_flags =
                (flags_word & SPLINE_CUR_CLEAR) | (next_cur.wrapping_shl(SPLINE_CUR_SHIFT));
            wr32(c, spline.wrapping_add(SPLINE_FLAGS), new_flags);
            let seg_ptr = sx(segs_low.wrapping_add(next_cur.wrapping_mul(SEG_SIZE)));
            let _ = call_full(c, EVAL_SEGMENT, [seg_ptr, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
    }

    // Binary search: lo (0) .. hi (last) over the segment starts.
    let mut hi: u64 = last;
    let mut lo: u64 = 0;
    loop {
        let sum = (hi as u32).wrapping_add(lo as u32);
        let sign = sum >> 31;
        let mid_u32 = (((sum.wrapping_add(sign)) as i32) >> 1) as u32;
        let mid = sx(mid_u32);
        let seg_ptr = sx(segs_low.wrapping_add(mid_u32.wrapping_mul(SEG_SIZE)));
        let mid_lt_last = (mid as i64) < (last as i64);
        let seg_x = FpuF32(c.lw((seg_ptr as u32).wrapping_add(SEG_X)) as u32);
        let upper_x = if mid_lt_last {
            FpuF32(c.lw((seg_ptr as u32).wrapping_add(SEG_SIZE + SEG_X)) as u32)
        } else {
            FpuF32(c.lw(spline.wrapping_add(SPLINE_END_TIME)) as u32)
        };
        if !seg_x.le(t) {
            hi = mid;
        } else {
            let inside = t.le(upper_x);
            lo = sx(mid_u32.wrapping_add(1));
            if inside {
                let new_flags = (flags_word & SPLINE_CUR_CLEAR)
                    | ((mid_u32 & 0xff).wrapping_shl(SPLINE_CUR_SHIFT));
                wr32(c, spline.wrapping_add(SPLINE_FLAGS), new_flags);
                let _ = call_full(c, EVAL_SEGMENT, [seg_ptr, 0, 0, 0, 0, 0, 0, 0])?;
                return Ok(());
            }
        }
        if event_due(c) {
            deliver_event_here(c, EVAL_SEARCH_HEAD);
        }
    }
}

// --- MEM_PoolAlloc (0x319e48). -----------------------------------------------------------------

/// `void* MEM_PoolAlloc(uint size, uint align)` (0x319e48): `size = max(size, align)`; with the
/// pools ready it is rounded up to 4 and served by the smallest size-class pool (8 ... 512
/// bytes) that fits; anything larger, or every request before the pools exist (as size 0x201),
/// goes to `MEM_AllocInternal(size, max(align, 8), 0, 0)`. The pool call gets the incoming
/// whole `a1` lane. Returns the callee's whole `v0`.
pub fn mem_pool_alloc(c: &mut Cpu, size: u64, align: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let chosen = if align < size { size } else { align };
    let ready = c.lw(gp.wrapping_add(GP_POOLS_READY));
    let a0: u64;
    let v0: u64;
    if ready == 0 {
        a0 = 0x201;
        v0 = 7;
    } else {
        let pad = 0u32.wrapping_sub((chosen as u32) & 3) & 3;
        let size_sx = sx((chosen as u32).wrapping_add(pad));
        a0 = size_sx;
        if size_sx < 9 {
            let pool = c.lw(gp.wrapping_add(GP_POOL8_SLOT));
            return call_full(c, POOL8_ALLOC, [pool, align, 0, 0, 0, 0, 0, 0]);
        }
        let classes: [(u64, u32, u32); 6] = [
            (0x10, GP_POOL16_SLOT, POOL16_ALLOC),
            (0x20, GP_POOL32_SLOT, POOL32_ALLOC),
            (0x40, GP_POOL64_SLOT, POOL64_ALLOC),
            (0x80, GP_POOL128_SLOT, POOL128_ALLOC),
            (0x100, GP_POOL256_SLOT, POOL256_ALLOC),
            (0x200, GP_POOL512_SLOT, POOL512_ALLOC),
        ];
        for &(limit, slot, target) in classes.iter() {
            if size_sx < limit + 1 {
                let pool = c.lw(gp.wrapping_add(slot));
                return call_full(c, target, [pool, align, 0, 0, 0, 0, 0, 0]);
            }
        }
        v0 = 7;
    }
    let a1 = if v0 < align { align } else { 8 };
    call_full(c, MEM_ALLOC_INTERNAL, [a0, a1, 0, 0, 0, 0, 0, 0])
}

// --- DLHeap_Memalign (0x31f2c8). ---------------------------------------------------------------

/// `void* DLHeap_Memalign(DLHeap* heap, uint align, uint size)` (0x31f2c8): dlmalloc's
/// `memalign`. An alignment of 16 or less is a plain `DLHeap_Malloc`; otherwise the alignment is
/// raised to at least 16 and to a power of two, the request padded to a chunk size (`ENOMEM`
/// and null when `size > 0xffff_ffff_ffff_ffdf`), and `size + align + 0x10` bytes are
/// allocated. A misaligned result gives up its leading part (as a free chunk, or by moving the
/// offset of an mmapped chunk), a large enough tail is split off and freed. Returns the whole
/// `v0` value on every path.
pub fn dlheap_memalign(c: &mut Cpu, heap: u64, align_in: u64, size: u64) -> R<u64> {
    let mut align = align_in;
    if align < 0x11 {
        return call_full(c, DLHEAP_MALLOC, [heap, size, 0, 0, 0, 0, 0, 0]);
    }
    if !(0xf_u64 < align) {
        align = 0x10;
    }
    let v1 = sx((align as u32).wrapping_sub(1)) & align;
    let pow2 = v1 == 0;
    if !pow2 {
        let mut cand = 0x20u64;
        if cand < align {
            cand = sx((cand as u32).wrapping_shl(1));
            loop {
                if cand < align {
                    cand = sx((cand as u32).wrapping_shl(1));
                    if event_due(c) {
                        deliver_event_here(c, MEMALIGN_POW2_HEAD);
                    }
                } else {
                    align = cand;
                    break;
                }
            }
        } else {
            align = cand;
        }
    }
    let err_threshold: u64 = 0xffff_ffff_ffff_ffdf;
    if err_threshold < size {
        let errno_ptr = call_full(c, ERRNO, [0, 0, 0, 0, 0, 0, 0, 0])?;
        wr32(c, errno_ptr as u32, ENOMEM as u32);
        return Ok(0);
    }
    let v1 = sx((size as u32).wrapping_add(0x13));
    let mut s2: u64 = 0x10;
    if !(v1 < 0x10) {
        s2 = v1 & 0xffff_ffff_ffff_fff0;
    }
    let over = sx((s2 as u32).wrapping_add(align as u32).wrapping_add(0x10));
    let a3 = call_full(c, DLHEAP_MALLOC, [heap, over, 0, 0, 0, 0, 0, 0])?;
    if a3 == 0 {
        return Ok(0);
    }
    let mem = a3 as u32;
    let div_d = align as u32;
    let rem = if div_d == 0 { mem } else { mem % div_d };
    let hi = sx(rem);
    let mut s1 = sx(mem.wrapping_sub(8));
    if hi != 0 {
        let al = align as u32;
        let aligned = sx((mem.wrapping_add(al).wrapping_sub(1)) & (0u32.wrapping_sub(al)));
        let a2_head = c.lw(mem.wrapping_sub(4));
        let v0 = sx((aligned as u32).wrapping_sub(8));
        let s1_orig = s1 as u32;
        let a0 = sx((v0 as u32).wrapping_sub(s1_orig));
        let mut s0 = sx((v0 as u32).wrapping_add(al));
        if 0xf_u64 < a0 {
            s0 = sx(v0 as u32);
        }
        let orig_size = a2_head & SIZE_MASK;
        let t0 = sx((s0 as u32).wrapping_sub(s1_orig));
        let is_mmapped = (a2_head & IS_MMAPPED) != 0;
        let new_size = sx((orig_size as u32).wrapping_sub(t0 as u32));
        let chunk = s0 as u32;
        if is_mmapped {
            let prev_size = c.lw(mem.wrapping_sub(8));
            let size_field = new_size | IS_MMAPPED;
            c.sw(chunk.wrapping_add(CHUNK_SIZE), size_field);
            let new_prev = sx((prev_size as u32).wrapping_add(t0 as u32));
            let result = sx(chunk.wrapping_add(8));
            c.sw(chunk, new_prev);
            return Ok(result);
        }
        let size_field = new_size | PREV_INUSE;
        let next = sx(chunk.wrapping_add(new_size as u32));
        c.sw(chunk.wrapping_add(CHUNK_SIZE), size_field);
        s1 = s0;
        let next_addr = next as u32;
        let next_head = c.lw(next_addr.wrapping_add(4)) | PREV_INUSE;
        c.sw(next_addr.wrapping_add(4), next_head);
        let prev_head = (c.lw(mem.wrapping_sub(4)) & PREV_INUSE) | t0;
        c.sw(mem.wrapping_sub(4), prev_head);
        let _ = call_full(c, DLHEAP_FREE, [heap, a3, 0, 0, 0, 0, 0, 0])?;
    }
    let chunk = s1 as u32;
    let head = c.lw(chunk.wrapping_add(CHUNK_SIZE));
    let is_mmapped = (head & IS_MMAPPED) != 0;
    if !is_mmapped {
        let need_word = sx((s2 as u32).wrapping_add(0x10));
        let chunk_size = head & SIZE_MASK;
        let split = need_word < chunk_size;
        let tail_size = sx((chunk_size as u32).wrapping_sub(s2 as u32));
        if split {
            let need = s2 as u32;
            let tail_chunk = sx(chunk.wrapping_add(need));
            let tail_addr = tail_chunk as u32;
            c.sw(tail_addr.wrapping_add(CHUNK_SIZE), tail_size | PREV_INUSE);
            let tail_user = sx(tail_addr.wrapping_add(8));
            let chunk_head = (c.lw(chunk.wrapping_add(CHUNK_SIZE)) & PREV_INUSE) | s2;
            c.sw(chunk.wrapping_add(CHUNK_SIZE), chunk_head);
            let _ = call_full(c, DLHEAP_FREE, [heap, tail_user, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(sx(chunk.wrapping_add(8)))
}

// --- DLHeap_Free (0x31ed60). -------------------------------------------------------------------

/// `void DLHeap_Free(DLHeap* heap, void* mem)` (0x31ed60): dlmalloc's `free`. A null `mem`
/// leaves `v0` untouched (`None`). A chunk no bigger than `max_fast` goes on the front of its
/// fast bin (leaving the bin address in `v0`) and marks fast chunks present; an mmapped chunk is
/// left alone (`v0 = 2`); any other chunk is merged with a free previous chunk, then with the
/// top chunk (becoming the new top) or a free next chunk, and put on the unsorted bin. When the
/// merged chunk reaches 16 KiB, pending fast chunks are consolidated and the top chunk is
/// trimmed once it passes the trim threshold. Returns the old body's live `v0` when it wrote one.
pub fn dlheap_free(c: &mut Cpu, heap: u64, mem_full: u64) -> R<Option<u64>> {
    let heap_low = heap as u32;
    let state = c.lw(heap_low);
    let av = state as u32;
    if mem_full == 0 {
        return Ok(None);
    }
    let mem = mem_full as u32;
    let head = c.lw(mem.wrapping_sub(4));
    let max_fast = c.lw(av);
    let mut size = head & SIZE_MASK;
    let mut p = sx(mem.wrapping_sub(8));
    if !(max_fast < size) {
        c.sw(av, max_fast | 0x3);
        let bin_off = ((size as u32) >> 3).wrapping_shl(2).wrapping_sub(4);
        let bin = sx(av.wrapping_add(bin_off));
        let old = c.lw(bin as u32);
        c.sw(mem, old);
        c.sw(bin as u32, p);
        return Ok(Some(bin));
    }
    let mm = head & IS_MMAPPED;
    if mm != 0 {
        return Ok(Some(mm));
    }
    let next = sx((p as u32).wrapping_add(size as u32));
    c.sw(av, max_fast | 0x1);
    let prev_inuse = c.lw(mem.wrapping_sub(4));
    let next_head = c.lw((next as u32).wrapping_add(CHUNK_SIZE));
    let next_size = next_head & SIZE_MASK;
    if ((prev_inuse ^ 0x1) & 0x1) != 0 {
        let prev_size = c.lw(mem.wrapping_sub(8));
        p = sx((p as u32).wrapping_sub(prev_size as u32));
        size = sx((size as u32).wrapping_add(prev_size as u32));
        let fd = c.lw((p as u32).wrapping_add(CHUNK_FD));
        let bk = c.lw((p as u32).wrapping_add(CHUNK_BK));
        c.sw((fd as u32).wrapping_add(CHUNK_BK), bk);
        c.sw((bk as u32).wrapping_add(CHUNK_FD), fd);
    }
    let top = c.lw(av.wrapping_add(DL_TOP));
    let after_next = sx((next as u32).wrapping_add(next_size as u32));
    if next == top {
        size = sx((size as u32).wrapping_add(next_size as u32));
        c.sw((p as u32).wrapping_add(CHUNK_SIZE), size | 0x1);
        c.sw(av.wrapping_add(DL_TOP), p);
    } else {
        let next_inuse = c.lw((after_next as u32).wrapping_add(CHUNK_SIZE)) & 0x1;
        c.sw((next as u32).wrapping_add(CHUNK_SIZE), next_size);
        if next_inuse == 0 {
            let bk = c.lw((next as u32).wrapping_add(CHUNK_BK));
            size = sx((size as u32).wrapping_add(next_size as u32));
            let fd = c.lw((next as u32).wrapping_add(CHUNK_FD));
            c.sw((fd as u32).wrapping_add(CHUNK_BK), bk);
            c.sw((bk as u32).wrapping_add(CHUNK_FD), fd);
        }
        let first = c.lw(av.wrapping_add(DL_UNSORTED_FD));
        let bin = sx(av.wrapping_add(DL_UNSORTED));
        c.sw((p as u32).wrapping_add(CHUNK_BK), bin);
        c.sw((p as u32).wrapping_add(CHUNK_FD), first);
        let foot = sx((p as u32).wrapping_add(size as u32));
        c.sw(av.wrapping_add(DL_UNSORTED_FD), p);
        c.sw((first as u32).wrapping_add(CHUNK_BK), p);
        c.sw((p as u32).wrapping_add(CHUNK_SIZE), size | 0x1);
        c.sw(foot as u32, size);
    }
    if size < DL_CONSOLIDATE_THRESHOLD {
        return Ok(Some(1));
    }
    let flags = c.lw(av) & IS_MMAPPED;
    if flags != 0 {
        let _ = call_full(c, DLHEAP_CONSOLIDATE, [heap, state, 0, 0, 0, 0, 0, 0])?;
    }
    let top = c.lw(av.wrapping_add(DL_TOP));
    let threshold = c.lw(av.wrapping_add(DL_TRIM_THRESHOLD));
    let top_size = c.lw((top as u32).wrapping_add(CHUNK_SIZE)) & SIZE_MASK;
    if top_size < threshold {
        return Ok(Some(1));
    }
    let top_pad = c.lw(av.wrapping_add(DL_TOP_PAD));
    let trim_v = call_full(c, DLHEAP_SYS_TRIM, [heap, top_pad, state, 0, 0, 0, 0, 0])?;
    Ok(Some(trim_v))
}

// --- cCSICubicSpline_AddPoint (0x31d7e0). ------------------------------------------------------

/// `void cCSICubicSpline_AddPoint(cCSICubicSpline* self, float x, float y)` (0x31d7e0):
/// append the key `(x, y)` when the point count (bits 3..10) is below the capacity (bits
/// 11..18); when full, store `(x, y)` as the last key's end tangent instead, solve the spline
/// and mark it solved (bit 2). Returns the old body's live `v0` (the new count bitfield or the
/// flags word with bit 2).
pub fn c_csi_cubic_spline_add_point(c: &mut Cpu, this_full: u64, x: FpuF32, y: FpuF32) -> R<u64> {
    let me = this_full as u32;
    let flags = rd32(c, me.wrapping_add(SPLINE_FLAGS));
    let capacity = (flags >> SPLINE_COUNT_SHIFT) & 0xff;
    let added = (flags >> 3) & 0xff;
    if added == capacity {
        let keys = c.lw(me.wrapping_add(SPLINE_SEGMENTS));
        let end = sx(added.wrapping_mul(SEG_SIZE).wrapping_add(keys as u32));
        c.sw((end as u32).wrapping_sub(0xc), x.0 as u64);
        let flags2 = rd32(c, me.wrapping_add(SPLINE_FLAGS));
        let keys2 = c.lw(me.wrapping_add(SPLINE_SEGMENTS));
        let n = (flags2 >> 3) & 0xff;
        let end2 = sx(n.wrapping_mul(SEG_SIZE).wrapping_add(keys2 as u32));
        c.sw((end2 as u32).wrapping_sub(0x8), y.0 as u64);
        let _ = call_full(c, SOLVE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let v = c.lw(me.wrapping_add(SPLINE_FLAGS)) | SPLINE_SOLVED as u64;
        c.sw(me.wrapping_add(SPLINE_FLAGS), v);
        Ok(v)
    } else {
        let keys = c.lw(me.wrapping_add(SPLINE_SEGMENTS));
        let key = sx(added.wrapping_mul(SEG_SIZE).wrapping_add(keys as u32));
        c.sw(key as u32, x.0 as u64);
        let flags2 = rd32(c, me.wrapping_add(SPLINE_FLAGS));
        let keys2 = c.lw(me.wrapping_add(SPLINE_SEGMENTS));
        let n = (flags2 >> 3) & 0xff;
        let key2 = sx(n.wrapping_mul(SEG_SIZE).wrapping_add(keys2 as u32));
        c.sw((key2 as u32).wrapping_add(0x4), y.0 as u64);
        let flags3 = rd32(c, me.wrapping_add(SPLINE_FLAGS));
        let next = (flags3 >> 3).wrapping_add(1) & 0xff;
        let v0 = sx(next.wrapping_shl(3));
        let v1 = (flags3 & SPLINE_ADDED_MASK) | (v0 as u32);
        c.sw(me.wrapping_add(SPLINE_FLAGS), v1 as u64);
        Ok(v0)
    }
}

// --- MEM_Pool64Alloc (0x320368). ---------------------------------------------------------------

/// `void* MEM_Pool64Alloc(Pool64* pool, uint a1)` (0x320368): pop a block off the 64-byte
/// pool's free list (`pool + 0x32000`); when empty fall back to `MEM_PoolAlloc(0x44, a1)` with
/// the incoming whole `a1` lane. Returns the block (or the callee's whole `v0`).
pub fn mem_pool64_alloc(c: &mut Cpu, pool: u64, a1: u64) -> R<u64> {
    let head = (pool as u32).wrapping_add(POOL64_FREE_HEAD);
    let free = c.lw(head);
    if free == 0 {
        return call_full(
            c,
            MEM_POOL_ALLOC,
            [POOL64_SIZE as u64, a1, 0, 0, 0, 0, 0, 0],
        );
    }
    let next = c.lw(free as u32);
    c.sw(head, next);
    Ok(free)
}

// --- MEM_Pool256Alloc (0x320408). --------------------------------------------------------------

/// `void* MEM_Pool256Alloc(Pool256* pool, uint a1)` (0x320408): pop a block off the 256-byte
/// pool's free list (`pool + 0x20000`); when empty fall back to `MEM_PoolAlloc(0x104, a1)` with
/// the incoming whole `a1` lane. Returns the block (or the callee's whole `v0`).
pub fn mem_pool256_alloc(c: &mut Cpu, pool: u64, a1: u64) -> R<u64> {
    let head = (pool as u32).wrapping_add(POOL256_FREE_HEAD);
    let block = c.lw(head);
    if block == 0 {
        return call_full(
            c,
            MEM_POOL_ALLOC,
            [POOL256_SIZE as u64, a1, 0, 0, 0, 0, 0, 0],
        );
    }
    let next = c.lw(block as u32);
    c.sw(head, next);
    Ok(block)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_opt_u64(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    if let Ok(v) = r {
        if let Some(x) = v {
            c.g[V0][0] = x;
        }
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

fn a_dlheap_large_bin_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = dlheap_large_bin_index(arg(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_dlheap_usable_size(c: &mut Cpu) {
    adapt(c, e_dlheap_usable_size)
}

fn e_dlheap_usable_size(c: &mut Cpu, a: &Args) -> Done {
    let block = a.d(1);
    Ok(Out::raw(dlheap_usable_size(c, block)))
}

fn a_dl_heap_init_arena(c: &mut Cpu) {
    adapt(c, e_dl_heap_init_arena)
}

fn e_dl_heap_init_arena(c: &mut Cpu, a: &Args) -> Done {
    let heap = a.d(0);
    let base = a.d(1);
    let size = a.d(2);
    Ok(Out::raw(dl_heap_init_arena(c, heap, base, size)?))
}

fn a_c_csi_cubic_spline_evaluate(c: &mut Cpu) {
    adapt(c, e_c_csi_cubic_spline_evaluate)
}

fn e_c_csi_cubic_spline_evaluate(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let t = a.f(0);
    c_csi_cubic_spline_evaluate(c, this, t)?;
    Ok(Out::VOID)
}

fn a_mem_pool_alloc(c: &mut Cpu) {
    adapt(c, e_mem_pool_alloc)
}

fn e_mem_pool_alloc(c: &mut Cpu, a: &Args) -> Done {
    let size = a.d(0);
    let align = a.d(1);
    Ok(Out::raw(mem_pool_alloc(c, size, align)?))
}

fn a_dlheap_memalign(c: &mut Cpu) {
    adapt(c, e_dlheap_memalign)
}

fn e_dlheap_memalign(c: &mut Cpu, a: &Args) -> Done {
    let heap = a.d(0);
    let align = a.d(1);
    let size = a.d(2);
    Ok(Out::raw(dlheap_memalign(c, heap, align, size)?))
}

fn a_dlheap_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let mem = arg64(c, 1);
    let r = dlheap_free(c, heap, mem);
    done_opt_u64(c, ra, r);
}

fn a_c_csi_cubic_spline_add_point(c: &mut Cpu) {
    adapt(c, e_c_csi_cubic_spline_add_point)
}

fn e_c_csi_cubic_spline_add_point(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let x = a.f(0);
    let y = a.f(1);
    Ok(Out::raw(c_csi_cubic_spline_add_point(c, this, x, y)?))
}

fn a_mem_pool64_alloc(c: &mut Cpu) {
    adapt(c, e_mem_pool64_alloc)
}

fn e_mem_pool64_alloc(c: &mut Cpu, a: &Args) -> Done {
    let pool = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(mem_pool64_alloc(c, pool, a1)?))
}

fn a_mem_pool256_alloc(c: &mut Cpu) {
    adapt(c, e_mem_pool256_alloc)
}

fn e_mem_pool256_alloc(c: &mut Cpu, a: &Args) -> Done {
    let pool = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(mem_pool256_alloc(c, pool, a1)?))
}

/// The replacements of this unit: (address, adapter, name).
/// cCSICubicSpline_AddPoint called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_csi_cubic_spline_add_point(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031d7e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_csi_cubic_spline_add_point)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let x = ssx3_game_base::ps2f::FpuF32(f0);
        let y = ssx3_game_base::ps2f::FpuF32(f1);
        let r = c_csi_cubic_spline_add_point(c, this, x, y);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cCSICubicSpline_Evaluate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_csi_cubic_spline_evaluate(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031dee0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_csi_cubic_spline_evaluate)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let t = ssx3_game_base::ps2f::FpuF32(f0);
        let r = c_csi_cubic_spline_evaluate(c, this, t);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_e1d8,
        a_dlheap_large_bin_index,
        "DLHeap_LargeBinIndex",
    ),
    (0x0031_fbb8, a_dlheap_usable_size, "DLHeap_UsableSize"),
    (0x0031_ff60, a_dl_heap_init_arena, "DLHeap_InitArena"),
    (
        0x0031_dee0,
        a_c_csi_cubic_spline_evaluate,
        "cCSICubicSpline_Evaluate",
    ),
    (0x0031_9e48, a_mem_pool_alloc, "MEM_PoolAlloc"),
    (0x0031_f2c8, a_dlheap_memalign, "DLHeap_Memalign"),
    (0x0031_ed60, a_dlheap_free, "DLHeap_Free"),
    (
        0x0031_d7e0,
        a_c_csi_cubic_spline_add_point,
        "cCSICubicSpline_AddPoint",
    ),
    (0x0032_0368, a_mem_pool64_alloc, "MEM_Pool64Alloc"),
    (0x0032_0408, a_mem_pool256_alloc, "MEM_Pool256Alloc"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, mix};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `cubicspline`).
    const GATE: u32 = DATA + 0x41f0;
    const MAGIC: u32 = 0x5e29_000b;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;

    const CFG_MALLOC: u32 = 0x00;
    const CFG_ERRNO: u32 = 0x08;
    const CFG_FREE: u32 = 0x10;
    const CFG_CONSOLIDATE: u32 = 0x18;
    const CFG_TRIM: u32 = 0x20;
    const CFG_UNWIND: u32 = 0x28;
    const CFG_POOL: u32 = 0x38;
    const CFG_SOLVE: u32 = 0x40;
    const CFG_CONSOL_TOP: u32 = 0x48;

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    macro_rules! pair_v0 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_f0 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! gated_fake {
        ($name:ident, $target:expr, $gen:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                if $c.bus.read32(CFG + CFG_UNWIND) == $target {
                    $c.g[V0][0] = 0;
                    $c.f[0] = 0;
                    $c.pc = 0xdead_0000;
                    return;
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(
        fake_memset,
        MEMSET,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = 0;
        }
    );
    gated_fake!(
        fake_eval_segment,
        EVAL_SEGMENT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let a0 = c.g[A0][0] as u32;
            let t = c.f[12] as u64;
            c.f[0] = mix((a0 as u64) ^ (t << 17) ^ 0x51ed) as u32;
        }
    );
    gated_fake!(
        fake_solve,
        SOLVE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SOLVE);
        }
    );
    gated_fake!(
        fake_pool8,
        POOL8_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_pool16,
        POOL16_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_pool32,
        POOL32_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_pool64,
        POOL64_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_pool128,
        POOL128_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_pool256,
        POOL256_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_pool512,
        POOL512_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_alloc_internal,
        MEM_ALLOC_INTERNAL,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_pool_alloc,
        MEM_POOL_ALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_POOL);
        }
    );
    gated_fake!(
        fake_malloc,
        DLHEAP_MALLOC,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MALLOC);
        }
    );
    gated_fake!(
        fake_errno,
        ERRNO,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ERRNO);
        }
    );
    gated_fake!(
        fake_free,
        DLHEAP_FREE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FREE);
        }
    );
    gated_fake!(
        fake_consolidate,
        DLHEAP_CONSOLIDATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            let top = c.bus.read32(CFG + CFG_CONSOL_TOP);
            if top != 0 {
                let av = c.g[A1][0] as u32;
                c.sw(av.wrapping_add(DL_TOP), top as u64);
            }
            c.g[V0][0] = c.bus.read64(CFG + CFG_CONSOLIDATE);
        }
    );
    gated_fake!(
        fake_trim,
        DLHEAP_SYS_TRIM,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_TRIM);
        }
    );

    fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x003e_6448, fake_memset);
            hook(0x0031_d5a8, fake_eval_segment);
            hook(0x0031_d8b0, fake_solve);
            hook(0x0032_02c0, fake_pool8);
            hook(0x0032_02f8, fake_pool16);
            hook(0x0032_0330, fake_pool32);
            hook(0x0032_0368, fake_pool64);
            hook(0x0032_03b8, fake_pool128);
            hook(0x0032_0408, fake_pool256);
            hook(0x0032_0448, fake_pool512);
            hook(0x0031_9a90, fake_alloc_internal);
            hook(0x0031_9e48, fake_pool_alloc);
            hook(0x0031_e818, fake_malloc);
            hook(0x0041_5fb8, fake_errno);
            hook(0x0031_ed60, fake_free);
            hook(0x0031_eee8, fake_consolidate);
            hook(0x0031_e6d8, fake_trim);
        });
    }

    // --- DLHeap_LargeBinIndex. -----------------------------------------------------------------
    // Leaf (boundary_mapped with the kernel map and no skipped ranges). Branches: size index
    // >= 0x10000 (0x5f); small sizes below 0x100 (first shift 8), mid sizes across the 0x1000
    // and 0x4000 shift thresholds, and random 32-bit sizes; whole-argument high garbage ignored.

    pair_v0!(new_large_bin, a_dlheap_large_bin_index);

    #[test]
    fn dlheap_large_bin_index_boundary() {
        fakes::boundary_mapped(
            new_large_bin,
            160,
            &|c, seed| {
                let mut r = base(c, seed, 0x0031_e1d8);
                let size = match seed % 10 {
                    0 => 0,
                    1 => 0xffff,
                    2 => 0x1_0000,
                    3 => 0x10_0000,
                    4 => 0xff_ffff,
                    5 => 0x100_0000,
                    6 => 0x0000_0100,
                    7 => 0x0000_00ff,
                    8 => r.next_u32() & 0x00ff_ffff,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | size as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DLHeap_UsableSize. --------------------------------------------------------------------
    // Leaf (boundary_mapped with the kernel map). Branches: null block; mmapped chunk (bit 1)
    // with positive and negative header size; small chunk whose next-chunk word has the
    // previous-in-use bit set or clear, including a wrapping (negative) size field; whole
    // high-bit block lanes.

    pair_v0!(new_usable, a_dlheap_usable_size);

    #[test]
    fn dlheap_usable_size_boundary() {
        fakes::boundary_mapped(
            new_usable,
            160,
            &|c, seed| {
                let mut r = base(c, seed, 0x0031_fbb8);
                let b = F + 0x2000;
                c.g[A0][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
                let kind = seed % 8;
                if kind == 0 {
                    c.g[A1][0] = 0;
                    return;
                }
                let head: u32 = match kind {
                    1 => 0x22,
                    2 => 0xffff_ff02,
                    3 => 0x20 | ((seed as u32) & 1),
                    4 => 0x21,
                    5 => 0xffff_ff20,
                    6 => 0x24,
                    _ => 0x30,
                };
                let hi = if seed % 5 == 0 {
                    high_bits(&mut r, seed)
                } else {
                    0
                };
                c.g[A1][0] = hi | b as u64;
                c.bus.write32(b.wrapping_sub(4), head);
                if (head & 2) == 0 {
                    let next = b.wrapping_sub(8).wrapping_add(head & 0xffff_fffe);
                    let hit = match kind {
                        3 => 1,
                        4 => 0,
                        5 => 1,
                        6 => 0,
                        _ => 1,
                    };
                    c.bus.write32(next.wrapping_add(4), hit);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- DLHeap_InitArena. ---------------------------------------------------------------------
    // Branches: base alignment carry (start rounding) and size remainder positive / zero /
    // negative; whole high-bit heap/base lanes ignored for addresses; unwind at MEMSET.
    // Memset fake: returns zero.

    pair_v0!(new_init_arena, a_dl_heap_init_arena);

    #[test]
    fn dl_heap_init_arena_boundary() {
        install();
        fakes::boundary(new_init_arena, 64, &|c, seed| {
            let mut r = base(c, seed, 0x0031_ff60);
            let this = F + 0x3000;
            let basev = F + 0x2000 + (seed % 8);
            let base_hi = high_bits(&mut r, seed);
            let size = match seed % 6 {
                0 => 0x380,
                1 => 0x400,
                2 => 0x100,
                3 => 0xffff_ffff,
                4 => 0x1000,
                _ => r.next_u32() % 0x4000,
            };
            c.bus.write32(this, 0x1111_1111);
            c.bus.write32(this + 4, 0x2222_2222);
            c.bus.write32(this + 8, 0x3333_3333);
            c.bus.write32(this + 0xc, 0x4444_4444);
            c.bus
                .write32(CFG + CFG_UNWIND, if seed % 17 == 0 { MEMSET } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed / 3) | this as u64;
            c.g[A1][0] = base_hi | basev as u64;
            c.g[A2][0] = size as u64;
        });
    }

    // --- cCSICubicSpline_Evaluate. -------------------------------------------------------------
    // Branches: current == last and not last upper bounds; first check hit (current segment)
    // with current == last and not; t before the current with t < segment 1 (select 0) and
    // otherwise binary search; t after it with current == last-1 (select last), t < the next
    // segment's start (select next), and otherwise search; binary search hitting mid < last
    // both sides (hi = mid and lo = mid+1), mid == last (end-time upper), and inside bounds;
    // flags word garbage bits preserved; unwind at EvalSegment. Event due not reached at 60 Hz.

    pair_f0!(new_evaluate, a_c_csi_cubic_spline_evaluate);

    #[test]
    fn c_csi_cubic_spline_evaluate_boundary() {
        install();
        fakes::boundary(new_evaluate, 144, &|c, seed| {
            let mut r = base(c, seed, 0x0031_dee0);
            let spl = F + 0x4000;
            let segs = F + 0x4200;
            let scen = seed % 12;
            let (count, current, t, end_time): (u32, u32, f32, f32) = match scen {
                0 => (1, 0, 0.5, 1.0),
                1 => (3, 2, -0.5, 10.0),
                2 => (4, 3, 1.5, 10.0),
                3 => (4, 1, 1.5, 10.0),
                4 => (4, 2, 3.5, 10.0),
                5 => (5, 1, 2.5, 10.0),
                6 => (5, 1, 3.5, 10.0),
                7 => (5, 1, 4.5, 10.0),
                8 => (5, 2, 1.5, 10.0),
                9 => (5, 0, 0.5, 10.0),
                10 => (5, 4, 4.5, 10.0),
                _ => (5, 3, 0.5, 10.0),
            };
            let other = (r.next_u32() & 0x0000_07ff) | (r.next_u32() & 0xf800_0000);
            let flags = other
                | ((count & 0xff) << SPLINE_COUNT_SHIFT)
                | ((current & 0xff) << SPLINE_CUR_SHIFT);
            c.bus.write32(spl, flags);
            c.bus.write32(spl + 4, end_time.to_bits());
            c.bus.write32(spl + 8, segs);
            for i in 0..6u32 {
                c.bus
                    .write32(segs + SEG_SIZE * i + SEG_X, (i as f32).to_bits());
            }
            c.f[12] = t.to_bits();
            c.f[13] = r.next_u32();
            c.bus.write32(
                CFG + CFG_UNWIND,
                if seed % 23 == 0 { EVAL_SEGMENT } else { 0 },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | spl as u64;
            c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- MEM_PoolAlloc. ------------------------------------------------------------------------
    // Branches: pools ready false (internal size 0x201, align <= 7 and > 7); ready true with
    // size rounded to 0, 4, 8 (class 8), 12/16 (16), 20/32 (32), 44/64 (64), 68/128 (128),
    // 256 (256), 512 (512) and >= 0x201 (internal); size/align max order with high-bit whole
    // lanes; pool pointers with and without sign bit; whole answers with high garbage; unwind
    // at the pool calls and at MEM_AllocInternal.

    pair_v0!(new_pool_alloc, a_mem_pool_alloc);

    #[test]
    fn mem_pool_alloc_boundary() {
        install();
        fakes::boundary(new_pool_alloc, 192, &|c, seed| {
            let mut r = base(c, seed, 0x0031_9e48);
            let gp = GAME_GP;
            let ready = seed % 5 != 0;
            c.bus.write32(gp + GP_POOLS_READY, ready as u32);
            let slots = [
                GP_POOL8_SLOT,
                GP_POOL16_SLOT,
                GP_POOL32_SLOT,
                GP_POOL64_SLOT,
                GP_POOL128_SLOT,
                GP_POOL256_SLOT,
                GP_POOL512_SLOT,
            ];
            for (i, slot) in slots.into_iter().enumerate() {
                let ptr = if (seed as usize + i) % 3 == 0 {
                    0x8100_0000u32.wrapping_add(i as u32)
                } else {
                    F + 0x1000 + 0x40 * i as u32
                };
                c.bus.write32(gp + slot, ptr);
            }
            let ans = match seed % 4 {
                0 => 0xdead_beef_0000_1234u64,
                1 => 0x0000_0000_0080_0000u64,
                2 => 0xffff_ffff_0000_0040u64,
                _ => 0,
            };
            c.bus.write64(CFG + CFG_POOL, ans);
            let (size, align): (u64, u64) = match seed % 24 {
                0 => (0, 0),
                1 => (1, 4),
                2 => (3, 3),
                3 => (4, 8),
                4 => (8, 0),
                5 => (9, 0),
                6 => (0x10, 0),
                7 => (0x11, 0),
                8 => (0x20, 0),
                9 => (0x21, 0),
                10 => (0x40, 0),
                11 => (0x41, 0),
                12 => (0x80, 0),
                13 => (0x100, 0),
                14 => (0x200, 0),
                15 => (4, 0x8000_0000_0000_0010),
                16 => (0x201, 0x40),
                17 => (0x201, 4),
                18 => (0x300, 0x10),
                19 => (0xffff_ffff, 8),
                20 => (0x0001_0000_0000_0004, 0x100),
                21 => (7, 0x20),
                22 => (0x41, 0x0001_0000_0000_0004),
                _ => (0x80, 0x80),
            };
            c.bus.write32(
                CFG + CFG_UNWIND,
                match seed % 13 {
                    0 => MEM_ALLOC_INTERNAL,
                    1 => POOL64_ALLOC,
                    2 => POOL8_ALLOC,
                    3 => POOL256_ALLOC,
                    _ => 0,
                },
            );
            c.g[A0][0] = size;
            c.g[A1][0] = align;
            c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- DLHeap_Memalign. ----------------------------------------------------------------------
    // Branches: align <= 16 plain malloc (high-bit whole pointer); large alignment already a
    // power of two, raised 0x30 -> 0x40, 0x11 -> 0x20 and 0x50 -> 0x80 (loop body);
    // size > threshold calls __errno and
    // stores ENOMEM (with unwind there); size low wrap < 0x10 and negative chunk field; malloc
    // failure (zero); misaligned pointer with lead <= 15 and > 15, mmapped and non-mmapped,
    // non-mmapped split and small-tail no-split; aligned pointer split and mmapped; tail free
    // and leading-part free calls; whole malloc pointer forwarded to free; unwind at malloc
    // and free. The pow2 loop's event-due branch is not reached at 60 Hz.

    pair_v0!(new_memalign, a_dlheap_memalign);

    #[test]
    fn dlheap_memalign_boundary() {
        install();
        fakes::boundary(new_memalign, 180, &|c, seed| {
            let mut r = base(c, seed, 0x0031_f2c8);
            let memb = F + 0x1_0000;
            let errno_cell = F + 0x3000;
            let heap_low = F + 0x2000;
            c.bus.write64(CFG + CFG_FREE, 0x1234);
            let cat = seed % 15;
            let unwind = match seed % 37 {
                0 => DLHEAP_MALLOC,
                1 => DLHEAP_FREE,
                _ => 0,
            };
            let unwind = if cat == 10 && seed % 2 == 0 {
                ERRNO
            } else {
                unwind
            };
            c.bus.write32(CFG + CFG_UNWIND, unwind);
            let (align, size): (u64, u64) = match cat {
                0 => (8, 0x40),
                1 => (16, 0x1234),
                2 => (0x20, 0x100),
                3 => (0x20, 0x100),
                4 => (0x30, 0x80),
                5 => (0x11, 0x200),
                6 => (0x100, 0x100),
                7 => (0x40, 0x100),
                8 => (0x40, 0x80),
                9 => (0x40, 0x80),
                10 => (0x40, 0xffff_ffff_ffff_ffe0),
                11 => (0x20, 0x100),
                12 => (0x20, 0x0000_0000_ffff_fff0),
                13 => (0x20, 0x0000_0000_ffff_ffe0),
                _ => (0x50, 0x100),
            };
            let delta: u32 = match cat {
                2 => 0x18,
                3 => 0x10,
                4 => 0x10,
                5 => 0x8,
                6 => 0,
                7 => 0x8,
                8 => 0x8,
                9 => 0,
                12 => 0x18,
                _ => 0x10,
            };
            let mem = memb.wrapping_add(delta);
            let high = if seed % 3 == 0 {
                high_bits(&mut r, seed)
            } else {
                0
            };
            let malloc_ret = match cat {
                0 | 1 => high | (F + 0x1234) as u64,
                10 => 0,
                11 => 0,
                _ => high | mem as u64,
            };
            c.bus.write64(CFG + CFG_MALLOC, malloc_ret);
            let errno_ret = high_bits(&mut r, seed / 2) | errno_cell as u64;
            c.bus.write64(CFG + CFG_ERRNO, errno_ret);
            if cat >= 2 && cat != 10 && cat != 11 {
                let head_size: u32 = if cat == 7 { 0x80 } else { 0x400 };
                let mmapped = cat == 8 || cat == 9;
                let head = head_size | (if mmapped { 2u32 } else { 0 }) | ((seed as u32) & 1);
                c.bus.write32(mem.wrapping_sub(4), head);
                c.bus.write32(mem.wrapping_sub(8), 0x10);
            }
            c.g[A0][0] = high_bits(&mut r, seed / 3) | heap_low as u64;
            c.g[A1][0] = align;
            c.g[A2][0] = size;
            c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- DLHeap_Free. --------------------------------------------------------------------------
    // Branches: null mem (v0 untouched); fast bin (returns the bin address); mmapped chunk
    // (returns 2); slow path with previous chunk in use / free merge, next == top merge,
    // next != top with next in use / free next merge, small size exit, large size with
    // consolidate flag clear / set and trim threshold below / above, plus SysTrim and
    // Consolidate calls and unwinds; consolidate mutating the top pointer is reloaded.

    pair_v0!(new_free, a_dlheap_free);

    #[test]
    fn dlheap_free_boundary() {
        install();
        fakes::boundary(new_free, 144, &|c, seed| {
            let mut r = base(c, seed, 0x0031_ed60);
            let h = F + 0x1000;
            let av = F + 0x1100;
            let p = F + 0x20000;
            let mem = p + 8;
            let top_sep = F + 0x28000;
            let top_alt = F + 0x29000;
            let first = F + 0x2c000;
            let fd2 = F + 0x2b000;
            let bk2 = F + 0x2b100;
            c.bus.write32(h, av);
            c.bus.write64(CFG + CFG_FREE, 0xaaaa_bbbb_cccc_dddd);
            c.bus.write64(CFG + CFG_CONSOLIDATE, 0x1234_5678_9abc_def0);
            c.bus.write64(CFG + CFG_TRIM, 0xdead_beef_0000_0042);
            c.bus.write32(CFG + CFG_CONSOL_TOP, 0);
            c.bus.write32(CFG + CFG_UNWIND, 0);
            let scen = seed % 12;
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | h as u64;
            c.g[A1][0] = if scen == 0 { 0 } else { hi | mem as u64 };
            if scen == 0 {
                c.g[V0][0] = high_bits(&mut r, seed / 2) | 0x777;
                return;
            }
            c.bus.write32(av + DL_UNSORTED_FD, first);
            c.bus.write32(av + DL_TOP_PAD, 0x1234);
            if scen == 1 {
                c.bus.write32(av, 0x80);
                c.bus.write32(av + 4, 0x3333);
                c.bus.write32(mem.wrapping_sub(4), 0x11);
                return;
            }
            if scen == 2 {
                c.bus.write32(av, 0x40);
                c.bus.write32(mem.wrapping_sub(4), 0x102);
                return;
            }
            // Slow-path scenarios.
            let (size0, prev_free, next_is_top, next_free, consolidate, high_size) = match scen {
                3 => (0x80u32, false, false, false, false, false),
                4 => (0x80, true, false, false, false, false),
                5 => (0x3ff0, false, true, false, false, true),
                6 => (0x3fd0, false, false, true, false, false),
                7 => (0x4000, false, false, false, false, true),
                8 => (0x4000, false, false, false, false, true),
                9 => (0x4000, false, false, false, true, true),
                10 => (0x4000, false, false, false, true, true),
                11 => (0x4000, false, false, false, false, true),
                _ => (0x80, false, false, false, false, false),
            };
            let max_fast = 0x40 | (if consolidate { 2 } else { 0 });
            c.bus.write32(av, max_fast);
            let prev_size = if prev_free { 0x40 } else { 0 };
            let head = size0 | (if prev_free { 0 } else { 1 });
            c.bus.write32(mem.wrapping_sub(4), head);
            c.bus.write32(mem.wrapping_sub(8), prev_size);
            if prev_free {
                let p_prev = p.wrapping_sub(prev_size);
                let fd = F + 0x2a000;
                let bk = F + 0x2a100;
                c.bus.write32(p_prev + 8, fd);
                c.bus.write32(p_prev + 0xc, bk);
            }
            let next = p.wrapping_add(size0);
            let next_size: u32 = 0x20;
            c.bus.write32(next + 4, next_size | 3);
            let after_next = next.wrapping_add(next_size);
            let next_inuse = if next_free { 0 } else { 1 };
            c.bus.write32(after_next + 4, next_inuse);
            if next_is_top {
                c.bus.write32(av + DL_TOP, next);
            } else {
                c.bus.write32(av + DL_TOP, top_sep);
            }
            if next_free {
                c.bus.write32(next + 8, fd2);
                c.bus.write32(next + 0xc, bk2);
            }
            if high_size {
                if scen == 5 {
                    c.bus.write32(av + DL_TRIM_THRESHOLD, 0x5000);
                } else {
                    c.bus.write32(top_sep + 4, 0x101);
                    c.bus.write32(av + DL_TRIM_THRESHOLD, 0x200);
                }
            }
            if scen == 8 || scen == 11 {
                c.bus.write32(top_sep + 4, 0x301);
            }
            if scen == 9 || scen == 10 {
                c.bus.write32(top_alt + 4, 0x301);
                c.bus.write32(CFG + CFG_CONSOL_TOP, top_alt);
            }
            match scen {
                10 => c.bus.write32(CFG + CFG_UNWIND, DLHEAP_CONSOLIDATE),
                11 => c.bus.write32(CFG + CFG_UNWIND, DLHEAP_SYS_TRIM),
                _ => {}
            }
        });
    }

    // --- cCSICubicSpline_AddPoint. -------------------------------------------------------------
    // Branches: append (count < capacity, count 0..7 with garbage flag bits preserved and
    // whole return value) and full (count == capacity, capacity 0 and 1, writes the last key's
    // end tangent, calls Solve, sets solved bit and returns the flags | 4); unwind at Solve.

    pair_v0!(new_add_point, a_c_csi_cubic_spline_add_point);

    #[test]
    fn c_csi_cubic_spline_add_point_boundary() {
        install();
        fakes::boundary(new_add_point, 120, &|c, seed| {
            let mut r = base(c, seed, 0x0031_d7e0);
            let spl = F + 0x5000;
            let keys = F + 0x6000;
            for i in 0..0x50u32 {
                let w = mix(seed as u64 ^ i as u64) as u32;
                c.bus.write32(keys.wrapping_sub(0x20) + 4 * i, w);
            }
            let capacity = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 4,
                3 => 8,
                _ => (seed % 7) as u32,
            };
            let full = seed % 3 == 0 || capacity == 0;
            let added = if full {
                capacity
            } else if capacity == 0 {
                0
            } else {
                seed % capacity
            };
            let other = (r.next_u32() & 0x0000_0007) | (r.next_u32() & 0xfff8_0000);
            let flags = other | ((capacity & 0xff) << SPLINE_COUNT_SHIFT) | ((added & 0xff) << 3);
            c.bus.write32(spl, flags);
            c.bus.write32(spl + 4, r.next_u32());
            c.bus.write32(spl + 8, keys);
            c.bus.write64(CFG + CFG_SOLVE, 0xdead_beef_0000_0042);
            c.bus
                .write32(CFG + CFG_UNWIND, if seed % 29 == 0 { SOLVE } else { 0 });
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.g[A0][0] = high_bits(&mut r, seed) | spl as u64;
            c.g[A1][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A2][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            c.g[A3][0] = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
        });
    }

    // --- MEM_Pool64Alloc. ----------------------------------------------------------------------
    // Branches: non-empty free list (pops the head, writes the next link, returns the block)
    // and empty list (MEM_PoolAlloc(0x44, a1) with whole `a1` forwarded); unwind at
    // MEM_PoolAlloc.

    pair_v0!(new_pool64, a_mem_pool64_alloc);

    #[test]
    fn mem_pool64_alloc_boundary() {
        install();
        fakes::boundary(new_pool64, 96, &|c, seed| {
            let mut r = base(c, seed, 0x0032_0368);
            let pool = F + 0x8000;
            let head = pool + POOL64_FREE_HEAD;
            c.bus.write64(
                CFG + CFG_POOL,
                match seed % 4 {
                    0 => 0xdead_beef_0000_1234,
                    1 => 0x0000_0000_0080_0000,
                    2 => 0xffff_ffff_0000_0040,
                    _ => 0,
                },
            );
            c.bus.write32(
                CFG + CFG_UNWIND,
                if seed % 13 == 0 { MEM_POOL_ALLOC } else { 0 },
            );
            if seed % 2 == 0 {
                c.bus.write32(head, 0);
            } else {
                let blk = F + 0x1000 + (seed % 8) * 0x10;
                let next = if seed % 3 == 0 { 0 } else { F + 0x2000 };
                c.bus.write32(head, blk);
                c.bus.write32(blk, next);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
            c.g[A1][0] = if seed % 5 == 0 {
                high_bits(&mut r, seed / 2) | 0x8000_0004
            } else {
                r.next_u32() as u64 | ((r.next_u32() as u64) << 32)
            };
        });
    }

    // --- MEM_Pool256Alloc. ---------------------------------------------------------------------
    // Branches: non-empty free list (pops the head, writes the next link, returns the block)
    // and empty list (MEM_PoolAlloc(0x104, a1) with whole `a1` forwarded); unwind at
    // MEM_PoolAlloc.

    pair_v0!(new_pool256, a_mem_pool256_alloc);

    #[test]
    fn mem_pool256_alloc_boundary() {
        install();
        fakes::boundary(new_pool256, 96, &|c, seed| {
            let mut r = base(c, seed, 0x0032_0408);
            let pool = F + 0x8000;
            let head = pool + POOL256_FREE_HEAD;
            c.bus.write64(
                CFG + CFG_POOL,
                match seed % 4 {
                    0 => 0xdead_beef_0000_5678,
                    1 => 0x0000_0000_0080_0000,
                    2 => 0xffff_ffff_0000_0080,
                    _ => 0,
                },
            );
            c.bus.write32(
                CFG + CFG_UNWIND,
                if seed % 13 == 0 { MEM_POOL_ALLOC } else { 0 },
            );
            if seed % 2 == 0 {
                c.bus.write32(head, 0);
            } else {
                let blk = F + 0x1000 + (seed % 8) * 0x10;
                let next = if seed % 3 == 0 { 0 } else { F + 0x2000 };
                c.bus.write32(head, blk);
                c.bus.write32(blk, next);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
            c.g[A1][0] = if seed % 5 == 0 {
                high_bits(&mut r, seed / 2) | 0x8000_0100
            } else {
                r.next_u32() as u64 | ((r.next_u32() as u64) << 32)
            };
        });
    }
}
