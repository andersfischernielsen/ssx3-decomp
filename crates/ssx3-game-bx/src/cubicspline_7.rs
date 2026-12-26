//! `cubicspline_7` (bx): the dynamic heap alignment/allocator wrappers, `iALLOc`, the
//! mallinfo/mallopt pair, and the cubic-spline destructor, clamped initialiser and range
//! sampler (`docs/plans/single-loop.md`, cluster n29, list `list-n29-bx-cubicspline-7`).
//!
//! The allocator's `DLHeap` header (`*heap` is the `malloc_state`) and its state fields stay in
//! guest RAM at their real addresses and layouts, reached through the named offsets below; the
//! jump table `DLHeap_Mallopt` dispatches through is embedded as its six real case labels. Calls
//! into code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit calls included), so the call logs match the generated bodies'.
//! `DLHeap_IndependentCalloc`'s single size word in the old `0x20` stack frame is a typed-owned
//! scratch word filled and lent to the one `DLHeap_IAlloc` call (an accepted Rule 4 bridge).
//! `DLHeap_Mallinfo` writes its ten-word result into the caller's out pointer (possibly
//! unaligned, as the old `sdl`/`sdr` pairs allowed). The spline sampler does its PS2 FPU
//! arithmetic (`sub.s`, `mul.s`, `add.s`) and `c.le.s` comparisons through [`FpuF32`].
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and event back-edge delivery (native code
//! charges no cycles; the 60 Hz boundary fixtures never make an event due). Kernel services:
//! none.
#![allow(unused_assignments)]

use crate::abi::{arg64, divu, farg, mult, set_fcc};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DLHEAP_MALLOC: u32 = 0x0031_e818;
const DLHEAP_FREE: u32 = 0x0031_ed60;
const DLHEAP_CONSOLIDATE: u32 = 0x0031_eee8;
const DLHEAP_MEMALIGN: u32 = 0x0031_f2c8;
const DLHEAP_SYSTRIM: u32 = 0x0031_e6d8;
const DLHEAP_IALLOC: u32 = 0x0031_f858;
const DLHEAP_GETREENT: u32 = 0x0041_5fb8;
const EA_MEMSET: u32 = 0x003e_6448;
const CSPLINE_ALLOC: u32 = 0x0031_d660;
const CSPLINE_FREE: u32 = 0x0031_d790;
const CSPLINE_EVALUATE: u32 = 0x0031_dee0;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest data, fields and constants. ---------------------------------------------------------

/// `malloc_state` fields read and written by the allocator entry points (`*heap`).
const AV_MAX_FAST: u32 = 0x00;
const AV_TOP: u32 = 0x30;
const AV_TRIM_THRESHOLD: u32 = 0x344;
const AV_TOP_PAD: u32 = 0x348;
const AV_MMAP_THRESHOLD: u32 = 0x34c;
const AV_HBLKS: u32 = 0x350;
const AV_N_MMAPS_MAX: u32 = 0x354;
const AV_PAGESIZE: u32 = 0x35c;
const AV_HBLKHD: u32 = 0x364;
const AV_ARENA: u32 = 0x368;
const AV_USMBLKS: u32 = 0x374;

/// `cCSICubicSpline` fields and the first segment's start time.
const SPLINE_FLAGS: u32 = 0x00;
const SPLINE_END: u32 = 0x04;
const SPLINE_DATA: u32 = 0x08;
const SEGMENT_START: u32 = 0x10;

/// `gp - 0x2e40`: the sample-range step scale (1/99).
const GP_SAMPLE_STEP: u32 = 0x2e40;

/// The six real case labels of the `DLHeap_Mallopt` jump table (param -4..1).
const MALLOPT_MMAP_MAX: u32 = 0x0031_fef0;
const MALLOPT_MMAP_THRESHOLD: u32 = 0x0031_fee4;
const MALLOPT_TOP_PAD: u32 = 0x0031_fed8;
const MALLOPT_TRIM_THRESHOLD: u32 = 0x0031_fecc;
const MALLOPT_NONE: u32 = 0x0031_ff04;
const MALLOPT_MXFAST: u32 = 0x0031_fe80;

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
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a guest stack frame of `bytes` below `sp`; restored only on normal return, as
/// the generated prologue/epilogue does.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = sx((old as u32).wrapping_sub(bytes));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// `void* DLHeap_MemalignOffset(DLHeap* heap, unsigned align, unsigned bytes, unsigned offset)`
/// (0x0031f4e8): align `mem + offset`. Alignments of 16 or less go straight to `DLHeap_Malloc`;
/// larger ones are rounded up to a power of two (minimum 0x20), `bytes + offset` is padded to a
/// chunk size (too large sets `ENOMEM` and returns null), `nb + align + 16` is allocated, the
/// misaligned lead is returned (free chunk, or an mmapped chunk shifted by the lead) and a tail
/// larger than a minimum chunk is freed.
pub fn dlheap_memalign_offset(
    c: &mut Cpu,
    heap: u64,
    align: u64,
    bytes: u64,
    offset: u64,
) -> R<u64> {
    if align < 0x11 {
        return call_full(c, DLHEAP_MALLOC, [heap, bytes, 0, 0, 0, 0, 0, 0]);
    }
    let mut align_s = align;
    if !(0xfu64 < align_s) {
        align_s = 0x10;
    }
    let pow2 = (align_s & sx((align_s as u32).wrapping_sub(1))) == 0;
    let a1 = sx((bytes as u32).wrapping_add(offset as u32));
    if !pow2 {
        let mut v1: u64 = 0x20;
        if !(v1 < align_s) {
            align_s = v1;
        } else {
            v1 = sx((v1 as u32) << 1);
            loop {
                if v1 < align_s {
                    v1 = sx((v1 as u32) << 1);
                } else {
                    align_s = v1;
                    break;
                }
            }
        }
    }
    let v1 = sx((a1 as u32).wrapping_add(0x13));
    if 0xffff_ffff_ffff_ffdfu64 < a1 {
        let reent = call_full(c, DLHEAP_GETREENT, [0x10, 0, 0, 0, 0, 0, 0, 0])?;
        wr32(c, reent as u32, 0xc);
        return Ok(0);
    }
    let s2 = if v1 < 0x10 {
        0x10
    } else {
        v1 & 0xffff_ffff_ffff_fff0
    };
    let req = sx((s2 as u32).wrapping_add(align_s as u32));
    let size_arg = sx((req as u32).wrapping_add(0x10));
    let mem = call_full(c, DLHEAP_MALLOC, [heap, size_arg, 0, 0, 0, 0, 0, 0])?;
    if mem == 0 {
        return Ok(0);
    }
    let mem_plus_offset = sx((mem as u32).wrapping_add(offset as u32));
    let mut chunk = sx((mem as u32).wrapping_sub(8));
    let (_, rem) = divu(c, mem_plus_offset as u32, align_s as u32);
    if rem != 0 {
        let v0 = sx((mem_plus_offset as u32).wrapping_add(align_s as u32));
        let neg_align = sx(0u32.wrapping_sub(align_s as u32));
        let v0 = sx((v0 as u32).wrapping_sub(1));
        let aligned = v0 & neg_align;
        let size_word = rd32(c, (mem as u32).wrapping_sub(4));
        let v0 = sx((aligned as u32).wrapping_sub(offset as u32));
        let v0 = sx((v0 as u32).wrapping_sub(8));
        let lead = sx((v0 as u32).wrapping_sub(chunk as u32));
        let s0_next = sx((v0 as u32).wrapping_add(align_s as u32));
        let size_masked = sx(size_word) & 0xffff_ffff_ffff_fffc;
        let s0 = if 0xfu64 < lead { v0 } else { s0_next };
        let mmapped = (size_word & 2) != 0;
        let lead_final = sx((s0 as u32).wrapping_sub(chunk as u32));
        let new_size = sx((size_masked as u32).wrapping_sub(lead_final as u32));
        if mmapped {
            let prev = rd32(c, (mem as u32).wrapping_sub(8));
            wr32(c, (s0 as u32).wrapping_add(4), (new_size as u32) | 2);
            let prev_new = sx((prev as u32).wrapping_add(lead_final as u32));
            wr32(c, s0 as u32, prev_new as u32);
            return Ok(sx((s0 as u32).wrapping_add(8)));
        }
        wr32(c, (s0 as u32).wrapping_add(4), (new_size as u32) | 1);
        let next_chunk = sx((s0 as u32).wrapping_add(new_size as u32));
        chunk = s0;
        let next_word = rd32(c, (next_chunk as u32).wrapping_add(4)) | 1;
        wr32(c, (next_chunk as u32).wrapping_add(4), next_word);
        let orig_word = rd32(c, (mem as u32).wrapping_sub(4));
        let orig_new = (orig_word & 1) | (lead_final as u32);
        wr32(c, (mem as u32).wrapping_sub(4), orig_new);
        call_full(c, DLHEAP_FREE, [heap, mem, 0, 0, 0, 0, 0, 0])?;
    }
    let size_word = rd32(c, (chunk as u32).wrapping_add(4));
    if (size_word & 2) != 0 {
        return Ok(sx((chunk as u32).wrapping_add(8)));
    }
    let s2_v = sx((s2 as u32).wrapping_add(0x10));
    let v0_size = sx(size_word) & 0xffff_ffff_ffff_fffc;
    let split = s2_v < v0_size;
    let tail_size = sx((v0_size as u32).wrapping_sub(s2 as u32));
    if split {
        let a1_chunk = sx((chunk as u32).wrapping_add(s2 as u32));
        wr32(c, (a1_chunk as u32).wrapping_add(4), (tail_size as u32) | 1);
        let free_mem = sx((a1_chunk as u32).wrapping_add(8));
        let word = (rd32(c, (chunk as u32).wrapping_add(4)) & 1) | (s2 as u32);
        wr32(c, (chunk as u32).wrapping_add(4), word);
        call_full(c, DLHEAP_FREE, [heap, free_mem, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(sx((chunk as u32).wrapping_add(8)))
}

/// `void DLHeap_Free_Wrapper(DLHeap* heap, void* ptr)` (0x0031f7f0): tail call to
/// `DLHeap_Free`, returning its whole `v0`.
pub fn dlheap_free_wrapper(c: &mut Cpu, heap: u64, ptr: u64) -> R<u64> {
    call_full(c, DLHEAP_FREE, [heap, ptr, 0, 0, 0, 0, 0, 0])
}

/// `void* DLHeap_IndependentCalloc(heap, n, size, chunks)` (0x0031f810): park the one size word
/// in the old `0x20` frame, pass its address as `sizes`, `a3 = 3` (same size + clear) and the
/// caller's chunk array in `t0` to `DLHeap_IAlloc`.
pub fn dlheap_independent_calloc(c: &mut Cpu, heap: u64, n: u64, size: u64, chunks: u64) -> R<u64> {
    with_stack(c, 0x20, |c, frame| {
        wr32(c, frame, size as u32);
        call_full(
            c,
            DLHEAP_IALLOC,
            [heap, n, sx(frame) as u64, 3, chunks, 0, 0, 0],
        )
    })
}

/// `void* DLHeap_IndependentComalloc(heap, n, sizes, chunks)` (0x0031f838): call
/// `DLHeap_IAlloc` with `a3 = 0` (per-item sizes, no clear) and the chunk array in `t0`.
pub fn dlheap_independent_comalloc(
    c: &mut Cpu,
    heap: u64,
    n: u64,
    sizes: u64,
    chunks: u64,
) -> R<u64> {
    call_full(c, DLHEAP_IALLOC, [heap, n, sizes, 0, chunks, 0, 0, 0])
}

/// `void* DLHeap_IAlloc(heap, n, sizes, opts, chunks)` (0x0031f858): dlmalloc's independent
/// chunks allocation. Consolidates the state if `max_fast` is clear; with a caller chunk array
/// uses it directly (no array chunk), otherwise allocates one array chunk for `n` pointers
/// (four bytes each, or `malloc(heap, 0)` for n = 0); computes the content size from either one
/// fixed chunk size (`opts & 1`) or the sum of per-item `request2size` sizes, disables mmaps
/// around the single `DLHeap_Malloc`, splits the chunk into per-item chunks or the last rest,
/// optionally clears (`opts & 2`) and fills the callback's chunk array.
pub fn dlheap_ialloc(
    c: &mut Cpu,
    heap: u64,
    n: u64,
    sizes: u64,
    opts_arg: u64,
    chunks: u64,
) -> R<u64> {
    let av_full = sx(rd32(c, heap as u32));
    let av = av_full as u32;
    let opts = sx(opts_arg as u32);
    if rd32(c, av.wrapping_add(AV_MAX_FAST)) == 0 {
        call_full(c, DLHEAP_CONSOLIDATE, [heap, av_full, 0, 0, 0, 0, 0, 0])?;
    }
    let s5: u64;
    let s7: u64;
    if chunks != 0 {
        s5 = chunks;
        if n == 0 {
            return Ok(chunks);
        }
        s7 = 0;
    } else {
        let v1 = sx((n as u32) << 2);
        if n == 0 {
            return call_full(c, DLHEAP_MALLOC, [heap, 0, 0, 0, 0, 0, 0, 0]);
        }
        let v1 = sx((v1 as u32).wrapping_add(0x13));
        s5 = 0;
        if v1 < 0x10 {
            s7 = 0x10;
        } else {
            s7 = v1 & 0xffff_ffff_ffff_fff0;
        }
    }
    let same_size = (opts & 1) != 0;
    let mut s4: u64 = 0;

    let s6 = sx(rd32(c, av.wrapping_add(AV_N_MMAPS_MAX)));
    let s0: u64 = if same_size {
        let v0 = sx(rd32(c, sizes as u32));
        let a0 = sx((v0 as u32).wrapping_add(0x13));
        if a0 < 0x10 {
            s4 = 0x10;
        } else {
            s4 = a0 & 0xffff_ffff_ffff_fff0;
        }
        let lo = mult(c, n as u32, s4 as u32);
        sx(lo)
    } else {
        let mut sum: u64 = 0;
        let mut a2: u64 = 0;
        if n != 0 {
            let mut a0 = sizes;
            let mask = 0xffff_ffff_ffff_fff0u64;
            while a2 != n {
                let v0 = sx(rd32(c, a0 as u32));
                let v0 = sx((v0 as u32).wrapping_add(0x13));
                if v0 < 0x10 {
                    sum = sx((sum as u32).wrapping_add(0x10));
                } else {
                    let masked = v0 & mask;
                    sum = sx((sum as u32).wrapping_add(masked as u32));
                }
                a2 = sx((a2 as u32).wrapping_add(1));
                a0 = sx((a0 as u32).wrapping_add(4));
            }
        }
        sum
    };
    let a1 = sx((s0 as u32).wrapping_add(s7 as u32));
    wr32(c, av.wrapping_add(AV_N_MMAPS_MAX), 0);
    let alloc_arg = sx((a1 as u32).wrapping_sub(0xf));
    let mem = call_full(c, DLHEAP_MALLOC, [heap, alloc_arg, 0, 0, 0, 0, 0, 0])?;
    wr32(c, av.wrapping_add(AV_N_MMAPS_MAX), s6 as u32);
    if mem == 0 {
        return Ok(0);
    }
    let v0 = sx(rd32(c, (mem as u32).wrapping_sub(4)));
    let chunk_size = v0 & 0xffff_ffff_ffff_fffc;
    let clear = (opts & 2) != 0;
    let mut chunk = sx((mem as u32).wrapping_sub(8));
    if clear {
        let add4 = sx((s7 as u32).wrapping_add(4));
        let cnt = sx((chunk_size as u32).wrapping_sub(add4 as u32));
        call_full(c, EA_MEMSET, [mem, 0, cnt as u64, 0, 0, 0, 0, 0])?;
    }
    let mut s2 = chunk_size;
    let mut array_ptr = s5;
    if array_ptr == 0 {
        let v0 = sx((s2 as u32).wrapping_sub(s0 as u32));
        let v1 = sx((chunk as u32).wrapping_add(s0 as u32));
        let v0 = v0 | 1;
        s2 = s0;
        wr32(c, (v1 as u32).wrapping_add(4), v0 as u32);
        array_ptr = sx((v1 as u32).wrapping_add(8));
    }
    let last = sx((n as u32).wrapping_sub(1));
    let mut a2: u64 = 0;
    loop {
        let a0 = sx((a2 as u32) << 2);
        let v1 = sx((chunk as u32).wrapping_add(8));
        let v0 = sx((a0 as u32).wrapping_add(array_ptr as u32));
        let is_last = a2 == last;
        wr32(c, v0 as u32, v1 as u32);
        if is_last {
            break;
        }
        let mut elem = s4;
        if elem == 0 {
            let p = sx((a0 as u32).wrapping_add(sizes as u32));
            let raw = sx(rd32(c, p as u32));
            elem = sx((raw as u32).wrapping_add(0x13));
            if elem < 0x10 {
                elem = 0x10;
            } else {
                elem &= 0xffff_ffff_ffff_fff0;
            }
        }
        let v0 = elem | 1;
        s2 = sx((s2 as u32).wrapping_sub(elem as u32));
        wr32(c, (chunk as u32).wrapping_add(4), v0 as u32);
        chunk = sx((chunk as u32).wrapping_add(elem as u32));
        a2 = sx((a2 as u32).wrapping_add(1));
    }
    let v0 = s2 | 1;
    wr32(c, (chunk as u32).wrapping_add(4), v0 as u32);
    Ok(array_ptr)
}

/// `void* DLHeap_Valloc(DLHeap* heap, unsigned bytes)` (0x0031faa8): page-aligned allocation
/// through `DLHeap_Memalign` with the heap's page size (`av+0x35c`), consolidating first when
/// `max_fast` is clear.
pub fn dlheap_valloc(c: &mut Cpu, heap: u64, bytes: u64) -> R<u64> {
    let av_full = sx(rd32(c, heap as u32));
    let av = av_full as u32;
    if rd32(c, av.wrapping_add(AV_MAX_FAST)) == 0 {
        call_full(c, DLHEAP_CONSOLIDATE, [heap, av_full, 0, 0, 0, 0, 0, 0])?;
    }
    let align = sx(rd32(c, av.wrapping_add(AV_PAGESIZE)));
    call_full(c, DLHEAP_MEMALIGN, [heap, align, bytes, 0, 0, 0, 0, 0])
}

/// `void* DLHeap_Pvalloc(DLHeap* heap, unsigned bytes)` (0x0031fb00): page-multiple allocation
/// through `DLHeap_Memalign`, rounding `bytes` up to a page multiple.
pub fn dlheap_pvalloc(c: &mut Cpu, heap: u64, bytes: u64) -> R<u64> {
    let av_full = sx(rd32(c, heap as u32));
    let av = av_full as u32;
    if rd32(c, av.wrapping_add(AV_MAX_FAST)) == 0 {
        call_full(c, DLHEAP_CONSOLIDATE, [heap, av_full, 0, 0, 0, 0, 0, 0])?;
    }
    let align = sx(rd32(c, av.wrapping_add(AV_PAGESIZE)));
    let sum = sx((bytes as u32).wrapping_add(align as u32));
    let neg = sx(0u32.wrapping_sub(align as u32));
    let v = sx((sum as u32).wrapping_sub(1));
    let a2 = v & neg;
    call_full(c, DLHEAP_MEMALIGN, [heap, align, a2, 0, 0, 0, 0, 0])
}

/// `int DLHeap_Trim(DLHeap* heap, unsigned pad)` (0x0031fb68): consolidate, then release the
/// top chunk through `DLHeap_SysTrim(heap, pad, av)`; returns the callee's whole `v0`.
pub fn dlheap_trim(c: &mut Cpu, heap: u64, pad: u64) -> R<u64> {
    let av_full = sx(rd32(c, heap as u32));
    call_full(c, DLHEAP_CONSOLIDATE, [heap, av_full, 0, 0, 0, 0, 0, 0])?;
    call_full(c, DLHEAP_SYSTRIM, [heap, pad, av_full, 0, 0, 0, 0, 0])
}

/// `struct mallinfo DLHeap_Mallinfo(void* out, DLHeap* heap)` (0x0031fc20): consolidate when
/// there is no top chunk, count fast-bin blocks/bytes and walk the 95 regular bins' `bk` chains
/// (stopping on a self-loop or the bin header), then write the ten words
/// `{arena, ordblks, smblks, hblks, hblkhd, usmblks, fsmblks, uordblks, fordblks, keepcost}`
/// into `out` (byte-for-byte, so unaligned out pointers work) and return the whole `out`.
pub fn dlheap_mallinfo(c: &mut Cpu, out: u64, heap: u64) -> R<u64> {
    let fields = dlheap_mallinfo_value(c, heap)?;
    let dst = out as u32;
    for (i, v) in fields.iter().enumerate() {
        let base = dst.wrapping_add((i * 4) as u32);
        for k in 0..4u32 {
            c.sb(base.wrapping_add(k), ((*v >> (8 * k)) & 0xff) as u64);
        }
    }
    Ok(out)
}

/// `DLHeap_Mallinfo` as an owned result: the ten mallinfo words
/// `{arena, ordblks, smblks, hblks, hblkhd, usmblks, fsmblks, uordblks, fordblks, keepcost}`.
pub fn dlheap_mallinfo_value(c: &mut Cpu, heap: u64) -> R<[u32; 10]> {
    let av_full = sx(rd32(c, heap as u32));
    let av = av_full as u32;
    let mut top = sx(rd32(c, av.wrapping_add(AV_TOP)));
    if top == 0 {
        call_full(c, DLHEAP_CONSOLIDATE, [heap, av_full, 0, 0, 0, 0, 0, 0])?;
        top = sx(rd32(c, av.wrapping_add(AV_TOP)));
    }
    let top_word = sx(rd32(c, (top as u32).wrapping_add(4)));
    let mask = 0xffff_ffff_ffff_fffcu64;
    let mut avail = top_word & mask;
    let mut nblocks: u64 = 1;
    let mut nfast: u64 = 0;
    let mut fastavail: u64 = 0;
    let mut idx: u64 = 0;
    let mut a0 = sx(av.wrapping_add(4));
    loop {
        let head = sx(rd32(c, a0 as u32));
        if head == 0 {
            idx = sx((idx as u32).wrapping_add(1));
        } else {
            let mut p = head;
            loop {
                let sz = sx(rd32(c, (p as u32).wrapping_add(4)));
                nfast = sx((nfast as u32).wrapping_add(1));
                p = sx(rd32(c, (p as u32).wrapping_add(8)));
                let szm = sz & mask;
                let more = p != 0;
                fastavail = sx((fastavail as u32).wrapping_add(szm as u32));
                if !more {
                    idx = sx((idx as u32).wrapping_add(1));
                    break;
                }
            }
        }
        let cont = idx < 0xb;
        a0 = sx((a0 as u32).wrapping_add(4));
        if !cont {
            break;
        }
    }
    avail = sx((avail as u32).wrapping_add(fastavail as u32));
    let mut bin: u64 = 1;
    let mut v0 = sx((bin as u32) << 3);
    loop {
        v0 = sx((v0 as u32).wrapping_add(0x38));
        v0 = sx((av_full as u32).wrapping_add(v0 as u32));
        let mut a1 = sx(rd32(c, (v0 as u32).wrapping_add(4)));
        let a3 = sx((v0 as u32).wrapping_sub(8));
        let t3 = sx((bin as u32).wrapping_add(1));
        if a1 != a3 {
            let v0_n = sx(rd32(c, (a1 as u32).wrapping_add(0xc)));
            nblocks = sx((nblocks as u32).wrapping_add(1));
            let mut v1 = sx(rd32(c, (a1 as u32).wrapping_add(4)));
            let a0_bin = sx(rd32(c, (v0_n as u32).wrapping_add(0xc)));
            let mut a2 = v0_n;
            v1 &= mask;
            let looped = a1 == a0_bin;
            avail = sx((avail as u32).wrapping_add(v1 as u32));
            if !looped {
                let mut run_loop = true;
                if a1 != a2 {
                    a1 = a2;
                } else if a1 != a3 {
                    run_loop = false;
                } else {
                    a1 = a2;
                }
                if run_loop {
                    loop {
                        let at_header = a1 == a3;
                        a2 = t3;
                        if at_header {
                            break;
                        }
                        let next = sx(rd32(c, (a1 as u32).wrapping_add(0xc)));
                        nblocks = sx((nblocks as u32).wrapping_add(1));
                        let sz = sx(rd32(c, (a1 as u32).wrapping_add(4)));
                        let back = sx(rd32(c, (next as u32).wrapping_add(0xc)));
                        a2 = next;
                        let szm = sz & mask;
                        let looped2 = a1 == back;
                        avail = sx((avail as u32).wrapping_add(szm as u32));
                        if looped2 {
                            break;
                        }
                        if a1 != next {
                            a1 = a2;
                        } else {
                            let was_header = a1 == a3;
                            a1 = a2;
                            if !was_header {
                                break;
                            }
                        }
                    }
                }
            }
        }
        bin = t3;
        let more = (bin as i64) < 96;
        v0 = sx((bin as u32) << 3);
        if !more {
            break;
        }
    }
    let arena = sx(rd32(c, av.wrapping_add(AV_ARENA)));
    let hblks = sx(rd32(c, av.wrapping_add(AV_HBLKS)));
    let hblkhd = sx(rd32(c, av.wrapping_add(AV_HBLKHD)));
    let usmblks = sx(rd32(c, av.wrapping_add(AV_USMBLKS)));
    let top_reload = sx(rd32(c, av.wrapping_add(AV_TOP)));
    let keep_word = sx(rd32(c, (top_reload as u32).wrapping_add(4)));
    let keep = keep_word & mask;
    let uord = sx((arena as u32).wrapping_sub(avail as u32));
    let fields = [
        arena as u32,
        nblocks as u32,
        nfast as u32,
        hblks as u32,
        hblkhd as u32,
        usmblks as u32,
        fastavail as u32,
        uord as u32,
        avail as u32,
        keep as u32,
    ];
    Ok(fields)
}

/// `int DLHeap_Mallopt(DLHeap* heap, int param, int value)` (0x0031fe30): dlmalloc's mallopt
/// after consolidating the heap. The six-case switch (param -4..1) embeds the real jump-table
/// labels: MMAP_MAX takes only 0; MMAP_THRESHOLD, TOP_PAD and TRIM_THRESHOLD store the value;
/// param 0 is the no-op NONE case; MXFAST accepts 0..80 (0 sets the no-fastbins flag 8, else
/// `(value + 19) & ~15` keeps the low flag bits). Returns 1 when taken, else 0.
pub fn dlheap_mallopt(c: &mut Cpu, heap: u64, param: u64, value: u64) -> R<u64> {
    let av_full = sx(rd32(c, heap as u32));
    let av = av_full as u32;
    call_full(c, DLHEAP_CONSOLIDATE, [heap, av_full, 0, 0, 0, 0, 0, 0])?;
    let idx = sx((param as u32).wrapping_add(4));
    if !(idx < 6) {
        return Ok(0);
    }
    let target = match idx as u32 {
        0 => MALLOPT_MMAP_MAX,
        1 => MALLOPT_MMAP_THRESHOLD,
        2 => MALLOPT_TOP_PAD,
        3 => MALLOPT_TRIM_THRESHOLD,
        4 => MALLOPT_NONE,
        _ => MALLOPT_MXFAST,
    };
    match target {
        MALLOPT_MMAP_MAX => {
            if value != 0 {
                return Ok(0);
            }
            wr32(c, av.wrapping_add(AV_N_MMAPS_MAX), 0);
            Ok(1)
        }
        MALLOPT_MMAP_THRESHOLD => {
            wr32(c, av.wrapping_add(AV_MMAP_THRESHOLD), value as u32);
            Ok(1)
        }
        MALLOPT_TOP_PAD => {
            wr32(c, av.wrapping_add(AV_TOP_PAD), value as u32);
            Ok(1)
        }
        MALLOPT_TRIM_THRESHOLD => {
            wr32(c, av.wrapping_add(AV_TRIM_THRESHOLD), value as u32);
            Ok(1)
        }
        MALLOPT_NONE => Ok(0),
        _ => {
            if !(value < 0x51) {
                return Ok(0);
            }
            let old = rd32(c, av.wrapping_add(AV_MAX_FAST));
            let flags = old & 3;
            let new = if value == 0 {
                flags | 8
            } else {
                let v1 = sx((value as u32).wrapping_add(0x13));
                if v1 < 0x10 {
                    flags | 0x10
                } else {
                    ((v1 & 0xffff_ffff_ffff_fff0) as u32) | flags
                }
            };
            wr32(c, av, new);
            Ok(1)
        }
    }
}

/// `void* DLHeap_Malloc_Wrapper(DLHeap* heap, unsigned bytes)` (0x00320038): tail call to
/// `DLHeap_Malloc`, returning its whole `v0`.
pub fn dlheap_malloc_wrapper(c: &mut Cpu, heap: u64, bytes: u64) -> R<u64> {
    call_full(c, DLHEAP_MALLOC, [heap, bytes, 0, 0, 0, 0, 0, 0])
}

/// `cCSICubicSpline` destructor (0x0031d618): free the spline storage through
/// `cCSICubicSpline_Free`, and when bit 0 of `flags` is set delete the object itself.
pub fn ccsi_cubic_spline_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    call_full(c, CSPLINE_FREE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    if (flags & 1) != 0 {
        call_full(c, OPERATOR_DELETE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void cCSICubicSpline_InitWithStartSlope(spline, count, float start, float end)`
/// (0x0031d738): allocate `count` spline segments through `cCSICubicSpline_Alloc` (the incoming
/// `a1` passes through), set bit 0 of the spline flags, store `start` at data `+0x10` and `end`
/// at spline `+4`. Leaves the updated flags word in `v0` as the generated body does.
pub fn c_csi_cubic_spline_init_with_start_slope(
    c: &mut Cpu,
    spline: u64,
    count: u64,
    start: FpuF32,
    end: FpuF32,
) -> R<u64> {
    call_full(c, CSPLINE_ALLOC, [spline, count, 0, 0, 0, 0, 0, 0])?;
    let s = spline as u32;
    let flags = sx(rd32(c, s.wrapping_add(SPLINE_FLAGS))) | 1;
    let data = sx(rd32(c, s.wrapping_add(SPLINE_DATA)));
    wr32(c, s, flags as u32);
    wr32(c, (data as u32).wrapping_add(SEGMENT_START), start.0);
    wr32(c, s.wrapping_add(SPLINE_END), end.0);
    Ok(flags)
}

/// `void cCSICubicSpline_SampleRange(cCSICubicSpline* spline)` (0x0031e0e0): sample the spline
/// from the first segment's start time to `spline+4` in steps of
/// `(end - start) * *(float*)(gp - 0x2e40)`. The first loop is the stripped debug walk; the
/// second calls `cCSICubicSpline_Evaluate(spline, t)` with each time in `f12`, leaving the last
/// callee's whole `v0` (or the data pointer loaded before the loops when no call is made).
pub fn c_csi_cubic_spline_sample_range(c: &mut Cpu, this: u64) -> R<u64> {
    let s = this as u32;
    let gp = c.g[GP][0] as u32;
    let step_scale = FpuF32(rd32(c, gp.wrapping_sub(GP_SAMPLE_STEP)));
    let mut out_v0 = sx(rd32(c, s.wrapping_add(SPLINE_DATA)));
    let data = out_v0 as u32;
    let end = FpuF32(rd32(c, s.wrapping_add(SPLINE_END)));
    let start = FpuF32(rd32(c, data.wrapping_add(SEGMENT_START)));
    let diff = end - start;
    let step = diff * step_scale;
    let cond = start.le(end);
    set_fcc(c, cond);
    if cond {
        let mut a = start + step;
        loop {
            let le = a.le(end);
            set_fcc(c, le);
            if !le {
                break;
            }
            a = a + step;
        }
    }
    let cond2 = start.le(end);
    set_fcc(c, cond2);
    if cond2 {
        let mut t = start;
        c.f[12] = t.0;
        loop {
            let next = t + step;
            c.f[12] = t.0;
            out_v0 = call_full(c, CSPLINE_EVALUATE, [this, 0, 0, 0, 0, 0, 0, 0])?;
            let more = next.le(end);
            set_fcc(c, more);
            c.f[12] = next.0;
            t = next;
            if more {
                continue;
            }
            break;
        }
    }
    Ok(out_v0)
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

fn a_dlheap_memalign_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let align = arg64(c, 1);
    let bytes = arg64(c, 2);
    let offset = arg64(c, 3);
    let r = dlheap_memalign_offset(c, heap, align, bytes, offset);
    done_u64(c, ra, r);
}

fn a_dlheap_free_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let ptr = arg64(c, 1);
    let r = dlheap_free_wrapper(c, heap, ptr);
    done_u64(c, ra, r);
}

fn a_dlheap_independent_calloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let n = arg64(c, 1);
    let size = arg64(c, 2);
    let chunks = arg64(c, 3);
    let r = dlheap_independent_calloc(c, heap, n, size, chunks);
    done_u64(c, ra, r);
}

fn a_dlheap_independent_comalloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let n = arg64(c, 1);
    let sizes = arg64(c, 2);
    let chunks = arg64(c, 3);
    let r = dlheap_independent_comalloc(c, heap, n, sizes, chunks);
    done_u64(c, ra, r);
}

fn a_dlheap_ialloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let n = arg64(c, 1);
    let sizes = arg64(c, 2);
    let opts = arg64(c, 3);
    let chunks = arg64(c, 4);
    let r = dlheap_ialloc(c, heap, n, sizes, opts, chunks);
    done_u64(c, ra, r);
}

fn a_dlheap_valloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let bytes = arg64(c, 1);
    let r = dlheap_valloc(c, heap, bytes);
    done_u64(c, ra, r);
}

fn a_dlheap_pvalloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let bytes = arg64(c, 1);
    let r = dlheap_pvalloc(c, heap, bytes);
    done_u64(c, ra, r);
}

fn a_dlheap_trim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let pad = arg64(c, 1);
    let r = dlheap_trim(c, heap, pad);
    done_u64(c, ra, r);
}

fn a_dlheap_mallinfo(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let out = arg64(c, 0);
    let heap = arg64(c, 1);
    let r = dlheap_mallinfo(c, out, heap);
    done_u64(c, ra, r);
}

fn a_dlheap_mallopt(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let param = arg64(c, 1);
    let value = arg64(c, 2);
    let r = dlheap_mallopt(c, heap, param, value);
    done_u64(c, ra, r);
}

fn a_dlheap_malloc_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let heap = arg64(c, 0);
    let bytes = arg64(c, 1);
    let r = dlheap_malloc_wrapper(c, heap, bytes);
    done_u64(c, ra, r);
}

fn a_ccsi_cubic_spline_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    let r = ccsi_cubic_spline_dtor(c, this, flags);
    done_void(c, ra, r);
}

fn a_c_csi_cubic_spline_init_with_start_slope(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let spline = arg64(c, 0);
    let count = arg64(c, 1);
    let start = farg(c, 0);
    let end = farg(c, 1);
    let r = c_csi_cubic_spline_init_with_start_slope(c, spline, count, start, end);
    done_u64(c, ra, r);
}

fn a_c_csi_cubic_spline_sample_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = c_csi_cubic_spline_sample_range(c, this);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_d618,
        a_ccsi_cubic_spline_dtor,
        "cCSICubicSpline_dtor",
    ),
    (
        0x0031_d738,
        a_c_csi_cubic_spline_init_with_start_slope,
        "cCSICubicSpline_InitWithStartSlope",
    ),
    (
        0x0031_e0e0,
        a_c_csi_cubic_spline_sample_range,
        "cCSICubicSpline_SampleRange",
    ),
    (
        0x0031_f4e8,
        a_dlheap_memalign_offset,
        "DLHeap_MemalignOffset",
    ),
    (0x0031_f7f0, a_dlheap_free_wrapper, "DLHeap_Free_Wrapper"),
    (
        0x0031_f810,
        a_dlheap_independent_calloc,
        "DLHeap_IndependentCalloc",
    ),
    (
        0x0031_f838,
        a_dlheap_independent_comalloc,
        "DLHeap_IndependentComalloc",
    ),
    (0x0031_f858, a_dlheap_ialloc, "DLHeap_IAlloc"),
    (0x0031_faa8, a_dlheap_valloc, "DLHeap_Valloc"),
    (0x0031_fb00, a_dlheap_pvalloc, "DLHeap_Pvalloc"),
    (0x0031_fb68, a_dlheap_trim, "DLHeap_Trim"),
    (0x0031_fc20, a_dlheap_mallinfo, "DLHeap_Mallinfo"),
    (0x0031_fe30, a_dlheap_mallopt, "DLHeap_Mallopt"),
    (
        0x0032_0038,
        a_dlheap_malloc_wrapper,
        "DLHeap_Malloc_Wrapper",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, elf_image, fresh};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `cubicspline_7`).
    const GATE: u32 = DATA + 0x4250;
    const MAGIC: u32 = 0x5e29_0011;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x400;

    const CFG_CONSOLIDATE: u32 = 0x00;
    const CFG_MALLOC: u32 = 0x08;
    const CFG_FREE: u32 = 0x10;
    const CFG_GETREENT: u32 = 0x18;
    const CFG_MEMSET: u32 = 0x20;
    const CFG_MEMALIGN: u32 = 0x28;
    const CFG_SYSTRIM: u32 = 0x30;
    const CFG_IALLOC: u32 = 0x38;
    const CFG_ALLOC_V: u32 = 0x40;
    const CFG_ALLOC_FLAGS: u32 = 0x48;
    const CFG_ALLOC_DATA: u32 = 0x50;
    const CFG_F12_GARBAGE: u32 = 0x58;
    const CFG_F13_GARBAGE: u32 = 0x60;
    const CFG_SPLINE_FREE: u32 = 0x68;
    const CFG_DELETE: u32 = 0x70;
    const CFG_EVALUATE: u32 = 0x78;
    const CFG_T0J: u32 = 0x80;
    const CFG_SIZEJ: u32 = 0x88;
    const CFG_JOURNAL: u32 = 0x90;
    const CFG_JOURNAL_MODE: u32 = 0x98;
    const CFG_UNWIND: u32 = 0xa0;
    const CFG_CONS_AV: u32 = 0xa8;
    const CFG_CONS_TOP: u32 = 0xac;
    const CFG_EVAL_COUNT: u32 = 0xb0;

    fn base(c: &mut Cpu, seed: u32, salt: u64) {
        let _ = fakes::machine(c, seed, salt, 0);
        let mut off = 0u32;
        while off < 0x100 {
            c.bus.write64(CFG + off, 0);
            off += 8;
        }
        c.bus.write32(GATE, MAGIC);
    }

    fn cfg32(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(CFG + off, v);
    }

    fn cfg64(c: &mut Cpu, off: u32, v: u64) {
        c.bus.write64(CFG + off, v);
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
        fake_consolidate,
        0x0031_eee8,
        ssx3_ee::s10::f_0031eee8__generated,
        |c| {
            let av = c.bus.read32(CFG + CFG_CONS_AV);
            if av != 0 {
                let top = c.bus.read32(CFG + CFG_CONS_TOP);
                c.bus.write32(av.wrapping_add(0x30), top);
            }
            let ans = c.bus.read64(CFG + CFG_CONSOLIDATE);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_malloc,
        0x0031_e818,
        ssx3_ee::s10::f_0031e818__generated,
        |c| {
            if c.bus.read64(CFG + CFG_JOURNAL_MODE) != 0 {
                let heap = c.g[A0][0] as u32;
                let av = c.bus.read32(heap);
                let thr = c.bus.read32(av.wrapping_add(0x354));
                c.bus.write32(CFG + CFG_JOURNAL, thr);
            }
            let ans = c.bus.read64(CFG + CFG_MALLOC);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_free,
        0x0031_ed60,
        ssx3_ee::s10::f_0031ed60__generated,
        |c| {
            let ans = c.bus.read64(CFG + CFG_FREE);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_getreent,
        0x0041_5fb8,
        ssx3_ee::s15::f_00415fb8__generated,
        |c| {
            let ans = c.bus.read64(CFG + CFG_GETREENT);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_memset,
        0x003e_6448,
        ssx3_ee::s14::f_003e6448__generated,
        |c| {
            let ans = c.bus.read64(CFG + CFG_MEMSET);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_memalign,
        0x0031_f2c8,
        ssx3_ee::s10::f_0031f2c8__generated,
        |c| {
            let ans = c.bus.read64(CFG + CFG_MEMALIGN);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_systrim,
        0x0031_e6d8,
        ssx3_ee::s10::f_0031e6d8__generated,
        |c| {
            let ans = c.bus.read64(CFG + CFG_SYSTRIM);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_ialloc,
        0x0031_f858,
        ssx3_ee::s10::f_0031f858__generated,
        |c| {
            let chunks = c.g[T0][0];
            c.bus.write64(CFG + CFG_T0J, chunks);
            let a2 = c.g[A2][0] as u32;
            let word = c.lw(a2);
            c.bus.write64(CFG + CFG_SIZEJ, word);
            let ans = c.bus.read64(CFG + CFG_IALLOC);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_alloc,
        0x0031_d660,
        ssx3_ee::s10::f_0031d660__generated,
        |c| {
            let spline = c.g[A0][0] as u32;
            let flags = c.bus.read64(CFG + CFG_ALLOC_FLAGS);
            let data = c.bus.read64(CFG + CFG_ALLOC_DATA);
            c.sw(spline, flags);
            c.sw(spline.wrapping_add(8), data);
            c.f[12] = c.bus.read32(CFG + CFG_F12_GARBAGE);
            c.f[13] = c.bus.read32(CFG + CFG_F13_GARBAGE);
            let ans = c.bus.read64(CFG + CFG_ALLOC_V);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_spline_free,
        0x0031_d790,
        ssx3_ee::s10::f_0031d790__generated,
        |c| {
            let ans = c.bus.read64(CFG + CFG_SPLINE_FREE);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_delete,
        0x0031_7e50,
        ssx3_ee::s10::f_00317e50__generated,
        |c| {
            let ans = c.bus.read64(CFG + CFG_DELETE);
            c.g[V0][0] = ans;
        }
    );
    gated_fake!(
        fake_evaluate,
        0x0031_dee0,
        ssx3_ee::s10::f_0031dee0__generated,
        |c| {
            let n = c.bus.read32(CFG + CFG_EVAL_COUNT);
            c.bus.write32(CFG + CFG_EVAL_COUNT, n.wrapping_add(1));
            let base_ans = c.bus.read64(CFG + CFG_EVALUATE);
            c.g[V0][0] = base_ans.wrapping_add(n as u64);
        }
    );

    fn install() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031EEE8),
                fake_consolidate,
                prev_cell(fake_consolidate),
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
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00415FB8),
                fake_getreent,
                prev_cell(fake_getreent),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031F2C8),
                fake_memalign,
                prev_cell(fake_memalign),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031E6D8),
                fake_systrim,
                prev_cell(fake_systrim),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031F858),
                fake_ialloc,
                prev_cell(fake_ialloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031D660),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031D790),
                fake_spline_free,
                prev_cell(fake_spline_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031DEE0),
                fake_evaluate,
                prev_cell(fake_evaluate),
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

    // --- DLHeap_MemalignOffset (0x0031f4e8). ---------------------------------------------------
    // Branches: align < 0x11 malloc path; non-power-of-two align raised to 0x20 and doubled in
    // the loop; too-large `bytes + offset` getreent/ENOMEM path; malloc failure; misaligned
    // mmapped chunk offset move; misaligned free lead with lead <= 15 and > 15; aligned and
    // misaligned tail split (> MINSIZE) and no-split; mmapped-tail early return; whole 64-bit
    // heap/bytes/pointer lanes and unwind at malloc/free/getreent.

    pair!(
        old_memalign_offset,
        new_memalign_offset,
        ssx3_ee::s10::f_0031f4e8__generated,
        a_dlheap_memalign_offset
    );

    #[test]
    fn dlheap_memalign_offset_boundary() {
        install();
        fakes::boundary(old_memalign_offset, new_memalign_offset, 120, &|c, seed| {
            base(c, seed, 0x0031_f4e8);
            let sub = (seed / 8) as usize;
            let kind = seed % 8;
            let heap = F + 0x2000;
            let mem = F + 0x10000;
            let mut align = 0x20u64;
            let mut bytes = 0x20u64;
            let mut offset = 0u64;
            let mut malloc_answer = mem as u64;
            let mut size_word = 0x200u32;
            let unwind = match sub % 11 {
                0 => DLHEAP_MALLOC,
                1 => DLHEAP_FREE,
                2 => DLHEAP_GETREENT,
                _ => 0,
            };
            cfg32(c, CFG_UNWIND, unwind);
            let mut reent = (F + 0x500) as u64;
            if sub % 2 == 1 {
                reent |= 0xdead_beef_0000_0000;
            }
            cfg64(c, CFG_GETREENT, reent);
            cfg64(c, CFG_FREE, 0x1234_5678_9abc_def0);
            cfg64(c, CFG_MALLOC, 0);
            c.bus.write32(F + 0x500, 0);
            match kind {
                0 => {
                    align = [0u64, 1, 8, 16][sub % 4];
                    bytes = 0x20 + (sub as u64 % 4) * 0x10;
                    offset = (sub as u64 % 3) * 4;
                    if sub % 2 == 0 {
                        bytes |= 0xdead_beef_0000_0000;
                    }
                }
                1 => {
                    align = 0x20 + ((sub as u64 % 2) * 0x20);
                    bytes = 0xffff_fff0;
                    offset = 0;
                    malloc_answer = 0;
                }
                2 => {
                    align = [0x11u64, 0x18, 0x1f, 0x21, 0x41, 0x70][sub % 6];
                    bytes = 0x40;
                    offset = 0;
                    size_word = 0x200;
                }
                3 => {
                    align = [0x20u64, 0x40][sub % 2];
                    bytes = 0x30;
                    offset = 0x4;
                    malloc_answer = 0;
                }
                4 => {
                    align = [0x20u64, 0x40][sub % 2];
                    bytes = 0x20;
                    offset = if sub % 2 == 0 { 0x4 } else { 0x18 };
                    size_word = 0x202;
                }
                5 => {
                    align = [0x20u64, 0x40, 0x80][sub % 3];
                    bytes = 0x20;
                    offset = if sub % 2 == 0 { 0x4 } else { 0x18 };
                    size_word = 0x200;
                }
                6 => {
                    align = [0x20u64, 0x40][sub % 2];
                    bytes = 0x30;
                    offset = 0;
                    size_word = 0x202;
                }
                _ => {
                    align = [0x20u64, 0x40][sub % 2];
                    offset = 0;
                    bytes = 0x20;
                    if sub % 2 == 0 {
                        size_word = 0x200;
                    } else {
                        size_word = 0x30;
                    }
                }
            }
            if malloc_answer != 0 && sub % 5 == 0 {
                malloc_answer |= 0xdead_beef_0000_0000;
            }
            cfg64(c, CFG_MALLOC, malloc_answer);
            c.bus.write32(mem - 4, size_word);
            c.bus.write32(mem - 8, 0x55aa_0000);
            let mut heap_arg = heap as u64;
            if sub % 3 == 0 {
                heap_arg |= 0xdead_beef_0000_0000;
            }
            c.g[A0][0] = heap_arg;
            c.g[A1][0] = align;
            c.g[A2][0] = bytes;
            c.g[A3][0] = offset;
            c.pc = 0x0031_f4e8;
        });
    }

    // --- DLHeap_Free_Wrapper (0x0031f7f0). -----------------------------------------------------
    // Branches: straight tail call to DLHeap_Free forwarding whole heap/pointer lanes, return
    // value pass-through (including high garbage and zero), unwind at the callee.

    pair!(
        old_free_wrapper,
        new_free_wrapper,
        ssx3_ee::s10::f_0031f7f0__generated,
        a_dlheap_free_wrapper
    );

    #[test]
    fn dlheap_free_wrapper_boundary() {
        install();
        fakes::boundary(old_free_wrapper, new_free_wrapper, 32, &|c, seed| {
            base(c, seed, 0x0031_f7f0);
            let mut ans = 0xdead_beef_cafe_babeu64 ^ ((seed as u64) << 8);
            if seed % 3 == 0 {
                ans = 0;
            }
            cfg64(c, CFG_FREE, ans);
            cfg32(c, CFG_UNWIND, if seed % 5 == 0 { 0x0031_ed60 } else { 0 });
            let mut heap = (F + 0x1000) as u64;
            if seed % 2 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            let ptr = (F + 0x2000 + (seed % 8) * 4) as u64;
            c.g[A0][0] = heap;
            c.g[A1][0] = ptr;
            c.g[A2][0] = 0x1111_2222_3333_4444;
            c.g[A3][0] = 0x5555_6666_7777_8888;
            c.pc = 0x0031_f7f0;
        });
    }

    // --- DLHeap_IndependentCalloc (0x0031f810). ------------------------------------------------
    // Branches: size word stored in the 0x20 frame and passed as a2; a3 = 3; a3 chunks forwarded
    // in t0 (journaled); whole return value pass-through; unwind at IAlloc.

    pair!(
        old_independent_calloc,
        new_independent_calloc,
        ssx3_ee::s10::f_0031f810__generated,
        a_dlheap_independent_calloc
    );

    #[test]
    fn dlheap_independent_calloc_boundary() {
        install();
        fakes::boundary(
            old_independent_calloc,
            new_independent_calloc,
            32,
            &|c, seed| {
                base(c, seed, 0x0031_f810);
                let mut ans = 0xdead_beef_1234_5678u64.wrapping_add(seed as u64);
                if seed % 5 == 0 {
                    ans = 0;
                }
                cfg64(c, CFG_IALLOC, ans);
                cfg32(c, CFG_UNWIND, if seed % 7 == 0 { 0x0031_f858 } else { 0 });
                let mut heap = (F + 0x1000) as u64;
                if seed % 2 == 0 {
                    heap |= 0xdead_beef_0000_0000;
                }
                let n = 1 + (seed as u64 % 5);
                let mut size = 0x20u64 + (seed as u64 % 7) * 0x10;
                if seed % 3 == 0 {
                    size |= 0xdead_beef_0000_0000;
                }
                let chunks = if seed % 4 == 0 {
                    0
                } else {
                    let mut p = (F + 0x3000) as u64;
                    if seed % 2 == 1 {
                        p |= 0xabcd_0000_0000_0000;
                    }
                    p
                };
                c.g[A0][0] = heap;
                c.g[A1][0] = n;
                c.g[A2][0] = size;
                c.g[A3][0] = chunks;
                c.pc = 0x0031_f810;
            },
        );
    }

    // --- DLHeap_IndependentComalloc (0x0031f838). ----------------------------------------------
    // Branches: sizes a2 passed through, a3 = 0, chunks in t0 (journaled), whole return value
    // pass-through, unwind at IAlloc.

    pair!(
        old_independent_comalloc,
        new_independent_comalloc,
        ssx3_ee::s10::f_0031f838__generated,
        a_dlheap_independent_comalloc
    );

    #[test]
    fn dlheap_independent_comalloc_boundary() {
        install();
        fakes::boundary(
            old_independent_comalloc,
            new_independent_comalloc,
            32,
            &|c, seed| {
                base(c, seed, 0x0031_f838);
                let mut ans = 0xdead_beef_8765_4321u64.wrapping_add(seed as u64);
                if seed % 6 == 0 {
                    ans = 0;
                }
                cfg64(c, CFG_IALLOC, ans);
                cfg32(c, CFG_UNWIND, if seed % 7 == 0 { 0x0031_f858 } else { 0 });
                let sizes = F + 0x3000;
                c.bus.write32(sizes, 0x30 + (seed % 5) * 0x10);
                let mut heap = (F + 0x1000) as u64;
                if seed % 2 == 0 {
                    heap |= 0xdead_beef_0000_0000;
                }
                let n = 1 + (seed as u64 % 4);
                let mut chunks = (F + 0x4000) as u64;
                if seed % 3 == 0 {
                    chunks |= 0xabcd_0000_0000_0000;
                }
                c.g[A0][0] = heap;
                c.g[A1][0] = n;
                c.g[A2][0] = sizes as u64;
                c.g[A3][0] = chunks;
                c.pc = 0x0031_f838;
            },
        );
    }

    // --- DLHeap_IAlloc (0x0031f858). ------------------------------------------------------------
    // Branches: consolidate (max_fast clear) and skip; caller array chunks given with n = 0
    // early return, chunks given with n > 0, no chunks with n = 0 malloc(heap, 0), tiny and
    // normal array-chunk requests; fixed size (`opts & 1`) with tiny and normal element sizes
    // and `mult`, per-item sizes sum with tiny and normal entries; malloc failure; clear
    // (`opts & 2`) memset call; no caller array tail chunk carving; one-element and multi-element
    // carving with fixed and per-item sizes; t0 chunks and n_mmaps_max zero-around-malloc
    // journals; unwind at consolidate/malloc/memset. Unreached: impossible tiny request2size
    // after the overflow check.

    pair!(
        old_ialloc,
        new_ialloc,
        ssx3_ee::s10::f_0031f858__generated,
        a_dlheap_ialloc
    );

    #[test]
    fn dlheap_ialloc_boundary() {
        install();
        fakes::boundary(old_ialloc, new_ialloc, 160, &|c, seed| {
            base(c, seed, 0x0031_f858);
            let kind = seed % 8;
            let sub = (seed / 8) as usize;
            let heap_ptr = F + 0x1000;
            let av = F + 0x2000;
            let sizes_ptr = F + 0x3000;
            let chunks_ptr = F + 0x4000;
            let mem = F + 0x10000;
            let mut heap = heap_ptr as u64;
            if sub % 3 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            c.bus.write32(heap_ptr, av);
            let mut n = 2u64;
            let mut opts = 1u64;
            let mut chunks = 0u64;
            let mut max_fast_zero = sub % 2 == 0;
            let mut malloc_answer = mem as u64;
            let mut sizes_words = [0x20u32; 4];
            match kind {
                0 => {
                    n = 0;
                    chunks = 0;
                    opts = (sub % 2) as u64;
                    max_fast_zero = sub % 3 == 0;
                    malloc_answer = if sub % 2 == 0 {
                        0xdead_beef_cafe_babe
                    } else {
                        0x1122_3344_5566_7788
                    };
                }
                1 => {
                    n = 0;
                    chunks = chunks_ptr as u64;
                    if sub % 2 == 1 {
                        chunks |= 0xabcd_0000_0000_0000;
                    }
                    opts = 0;
                    max_fast_zero = sub % 3 == 0;
                }
                2 => {
                    chunks = chunks_ptr as u64;
                    if sub % 2 == 1 {
                        chunks |= 0xabcd_0000_0000_0000;
                    }
                    n = 1 + (sub % 3) as u64;
                    opts = [1u64, 3, 0][sub % 3];
                    sizes_words = [0x20, 0x30, 0x40, 0x50];
                    if sub % 4 == 0 {
                        sizes_words[0] = 0xffff_fffc;
                    }
                    max_fast_zero = sub % 2 == 0;
                }
                3 => {
                    chunks = 0;
                    n = 1 + (sub % 3) as u64;
                    opts = if sub % 2 == 0 { 1 } else { 3 };
                    sizes_words[0] = if sub % 4 == 3 { 0xffff_fffc } else { 0x20 };
                    max_fast_zero = sub % 2 == 1;
                }
                4 => {
                    chunks = 0;
                    n = 2 + (sub % 2) as u64;
                    opts = 0;
                    match sub % 4 {
                        0 => sizes_words = [0x20, 0x30, 0x40, 0x50],
                        1 => sizes_words = [0xffff_fffc, 0x20, 0x30, 0x40],
                        2 => sizes_words = [0x20, 0xffff_fffc, 0x30, 0x40],
                        _ => sizes_words = [0xffff_fffc, 0xffff_fffc, 0x30, 0x40],
                    }
                    max_fast_zero = sub % 2 == 0;
                }
                5 => {
                    chunks = if sub % 2 == 0 { 0 } else { chunks_ptr as u64 };
                    n = 1 + (sub % 2) as u64;
                    opts = [1u64, 0, 3][sub % 3];
                    malloc_answer = 0;
                    max_fast_zero = sub % 2 == 0;
                }
                6 => {
                    chunks = 0;
                    n = 0x3fff_ffff;
                    opts = 1;
                    sizes_words[0] = 0x20;
                    malloc_answer = 0;
                    max_fast_zero = sub % 2 == 0;
                }
                _ => {
                    chunks = if sub % 2 == 0 { 0 } else { chunks_ptr as u64 };
                    n = 2;
                    opts = 1;
                    sizes_words[0] = 0xffff_fffc;
                    max_fast_zero = sub % 2 == 1;
                }
            }
            if malloc_answer != 0 && sub % 2 == 0 {
                malloc_answer |= 0xdead_beef_0000_0000;
            }
            let max_fast_word = if max_fast_zero {
                0u32
            } else {
                0x50 + (sub as u32 % 4)
            };
            c.bus.write32(av, max_fast_word);
            let thr = 0x1234_5678u32 ^ seed.wrapping_mul(0x9e37_79b9);
            c.bus.write32(av.wrapping_add(0x354), thr);
            for (i, w) in sizes_words.iter().enumerate() {
                c.bus.write32(sizes_ptr.wrapping_add(4 * i as u32), *w);
            }
            c.bus.write32(mem - 4, 0x403);
            cfg32(c, CFG_JOURNAL_MODE, 1);
            cfg64(c, CFG_MALLOC, malloc_answer);
            cfg64(c, CFG_MEMSET, 0x5555_6666_7777_8888);
            cfg64(c, CFG_CONSOLIDATE, 0);
            let unwind = match sub % 17 {
                0 => DLHEAP_CONSOLIDATE,
                1 => DLHEAP_MALLOC,
                2 => EA_MEMSET,
                _ => 0,
            };
            cfg32(c, CFG_UNWIND, unwind);
            c.g[A0][0] = heap;
            c.g[A1][0] = n;
            c.g[A2][0] = sizes_ptr as u64;
            c.g[A3][0] = opts;
            c.g[T0][0] = chunks;
            c.pc = 0x0031_f858;
        });
    }

    // --- DLHeap_Valloc (0x0031faa8). -----------------------------------------------------------
    // Branches: max_fast clear consolidate call and skip; align read from av+0x35c whole
    // sign-extended into a1; whole return value; unwind at consolidate/memalign.

    pair!(
        old_valloc,
        new_valloc,
        ssx3_ee::s10::f_0031faa8__generated,
        a_dlheap_valloc
    );

    #[test]
    fn dlheap_valloc_boundary() {
        install();
        fakes::boundary(old_valloc, new_valloc, 40, &|c, seed| {
            base(c, seed, 0x0031_faa8);
            let sub = (seed / 8) as usize;
            let heap_ptr = F + 0x1000;
            let av = F + 0x2000;
            let mut heap = heap_ptr as u64;
            if sub % 2 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            c.bus.write32(heap_ptr, av);
            let zeros = seed % 3 == 0;
            c.bus.write32(av, if zeros { 0 } else { 0x50 | (seed % 4) });
            let align_word = [0x1000u32, 0x3ff, 0xffff_fff0, 1, 0][sub % 5];
            c.bus.write32(av.wrapping_add(0x35c), align_word);
            cfg64(
                c,
                CFG_MEMALIGN,
                0xdead_beef_cafe_babeu64 ^ ((seed as u64) << 4),
            );
            cfg32(
                c,
                CFG_UNWIND,
                match sub % 11 {
                    0 => DLHEAP_CONSOLIDATE,
                    1 => DLHEAP_MEMALIGN,
                    _ => 0,
                },
            );
            let mut bytes = 0x100u64 + (seed as u64 % 7) * 0x40;
            if sub % 3 == 0 {
                bytes |= 0xdead_beef_0000_0000;
            }
            c.g[A0][0] = heap;
            c.g[A1][0] = bytes;
            c.pc = 0x0031_faa8;
        });
    }

    // --- DLHeap_Pvalloc (0x0031fb00). ----------------------------------------------------------
    // Branches: max_fast clear consolidate call and skip; page align sign-extended and
    // page-multiple rounding of bytes (including negative/wrapping threshold words); whole
    // return value; unwind at consolidate/memalign.

    pair!(
        old_pvalloc,
        new_pvalloc,
        ssx3_ee::s10::f_0031fb00__generated,
        a_dlheap_pvalloc
    );

    #[test]
    fn dlheap_pvalloc_boundary() {
        install();
        fakes::boundary(old_pvalloc, new_pvalloc, 40, &|c, seed| {
            base(c, seed, 0x0031_fb00);
            let sub = (seed / 8) as usize;
            let heap_ptr = F + 0x1000;
            let av = F + 0x2000;
            let mut heap = heap_ptr as u64;
            if sub % 2 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            c.bus.write32(heap_ptr, av);
            let zeros = seed % 3 == 0;
            c.bus.write32(av, if zeros { 0 } else { 0x50 | (seed % 4) });
            let align_word = [0x1000u32, 0x3ff, 0xffff_fff0, 1, 0][sub % 5];
            c.bus.write32(av.wrapping_add(0x35c), align_word);
            cfg64(
                c,
                CFG_MEMALIGN,
                0xdead_beef_cafe_babeu64.wrapping_add(seed as u64),
            );
            cfg32(
                c,
                CFG_UNWIND,
                match sub % 11 {
                    0 => DLHEAP_CONSOLIDATE,
                    1 => DLHEAP_MEMALIGN,
                    _ => 0,
                },
            );
            let bytes = match seed % 6 {
                0 => 0u64,
                1 => 0x1000,
                2 => 0x1001,
                3 => 0xffff_fff0,
                4 => 0xdead_beef_0000_0100,
                _ => 0x7fff_0000,
            };
            c.g[A0][0] = heap;
            c.g[A1][0] = bytes;
            c.pc = 0x0031_fb00;
        });
    }

    // --- DLHeap_Trim (0x0031fb68). -------------------------------------------------------------
    // Branches: straight consolidate then SysTrim, av whole sign-extended into a1/a2, whole
    // return value; unwind at consolidate/systrim.

    pair!(
        old_trim,
        new_trim,
        ssx3_ee::s10::f_0031fb68__generated,
        a_dlheap_trim
    );

    #[test]
    fn dlheap_trim_boundary() {
        install();
        fakes::boundary(old_trim, new_trim, 32, &|c, seed| {
            base(c, seed, 0x0031_fb68);
            let sub = (seed / 8) as usize;
            let heap_ptr = F + 0x1000;
            let av = F + 0x2000;
            let mut heap = heap_ptr as u64;
            if sub % 2 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            c.bus.write32(heap_ptr, av);
            cfg64(
                c,
                CFG_SYSTRIM,
                0x0abc_def0_1234_5678u64 ^ ((seed as u64) << 9),
            );
            cfg32(
                c,
                CFG_UNWIND,
                match sub % 11 {
                    0 => DLHEAP_CONSOLIDATE,
                    1 => DLHEAP_SYSTRIM,
                    _ => 0,
                },
            );
            let mut pad = 0x400u64 + (seed as u64 % 5) * 0x100;
            if sub % 2 == 0 {
                pad |= 0xdead_beef_0000_0000;
            }
            c.g[A0][0] = heap;
            c.g[A1][0] = pad;
            c.pc = 0x0031_fb68;
        });
    }

    // --- DLHeap_Mallinfo (0x0031fc20). ---------------------------------------------------------
    // Branches: top chunk present (no consolidate) and absent (consolidate, fake fills top);
    // fast bins empty, one- and two-element chains, bit31 size sign extension; regular bins
    // empty, single-element self-loop stop, two- and three-element walks; whole 64-bit heap and
    // output pointer lanes, unaligned output pointer and high garbage; unwind at consolidate.

    pair!(
        old_mallinfo,
        new_mallinfo,
        ssx3_ee::s10::f_0031fc20__generated,
        a_dlheap_mallinfo
    );

    #[test]
    fn dlheap_mallinfo_boundary() {
        install();
        fakes::boundary(old_mallinfo, new_mallinfo, 64, &|c, seed| {
            base(c, seed, 0x0031_fc20);
            let sub = (seed / 8) as usize;
            let heap_ptr = F + 0x1000;
            let av = F + 0x2000;
            let top = F + 0x3000;
            let out_base = F + 0x5000;
            let mut heap = heap_ptr as u64;
            if sub % 3 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            c.bus.write32(heap_ptr, av);
            let arena = 0x8000_1000u32 ^ seed.wrapping_mul(0x0101_0101);
            c.bus.write32(av.wrapping_add(0x368), arena);
            c.bus.write32(av.wrapping_add(0x350), 1 + seed % 5);
            c.bus.write32(av.wrapping_add(0x364), 0x1000 + seed * 4);
            c.bus.write32(av.wrapping_add(0x374), 0x2000 + seed * 8);
            let have_top = seed % 2 == 0;
            let top_slot = if have_top { top } else { 0 };
            c.bus.write32(av.wrapping_add(0x30), top_slot);
            c.bus
                .write32(top.wrapping_add(4), 0x1235 + (seed % 4) * 0x10);
            if !have_top {
                cfg32(c, CFG_CONS_AV, av);
                cfg32(c, CFG_CONS_TOP, top);
            }
            for i in 0..11u32 {
                c.bus.write32(av.wrapping_add(4 + 4 * i), 0);
            }
            let fb1 = F + 0x7000;
            let fb2 = F + 0x7040;
            match seed % 4 {
                0 => {}
                1 => {
                    c.bus.write32(av.wrapping_add(4), fb1);
                    c.bus.write32(fb1.wrapping_add(4), 0x23);
                    c.bus.write32(fb1.wrapping_add(8), 0);
                }
                2 => {
                    c.bus.write32(av.wrapping_add(4 + 4), fb1);
                    c.bus.write32(fb1.wrapping_add(4), 0x31);
                    c.bus.write32(fb1.wrapping_add(8), fb2);
                    c.bus.write32(fb2.wrapping_add(4), 0x42);
                    c.bus.write32(fb2.wrapping_add(8), 0);
                }
                _ => {
                    c.bus.write32(av.wrapping_add(4 + 8), fb1);
                    c.bus.write32(fb1.wrapping_add(4), 0x8000_0023);
                    c.bus.write32(fb1.wrapping_add(8), 0);
                }
            }
            for k in 1..=95u32 {
                let h = av.wrapping_add(0x30).wrapping_add(8 * k);
                c.bus.write32(h.wrapping_add(0xc), h);
                c.bus.write32(h.wrapping_add(8), h);
            }
            let c1 = F + 0x7100;
            let d1 = F + 0x7200;
            let d2 = F + 0x7240;
            let e1 = F + 0x7300;
            let e2 = F + 0x7340;
            let e3 = F + 0x7380;
            let h1 = av.wrapping_add(0x30).wrapping_add(8);
            let h2 = av.wrapping_add(0x30).wrapping_add(16);
            let h3 = av.wrapping_add(0x30).wrapping_add(24);
            c.bus.write32(h1.wrapping_add(0xc), c1);
            c.bus.write32(c1.wrapping_add(4), 0x23 + (seed % 4) * 0x10);
            c.bus.write32(c1.wrapping_add(0xc), h1);
            c.bus.write32(h2.wrapping_add(0xc), d1);
            c.bus.write32(d1.wrapping_add(4), 0x63);
            c.bus.write32(d1.wrapping_add(0xc), d2);
            c.bus.write32(d2.wrapping_add(4), 0x74);
            c.bus.write32(d2.wrapping_add(0xc), h2);
            c.bus.write32(h3.wrapping_add(0xc), e1);
            c.bus.write32(e1.wrapping_add(4), 0x85);
            c.bus.write32(e1.wrapping_add(0xc), e2);
            c.bus.write32(e2.wrapping_add(4), 0x96);
            c.bus.write32(e2.wrapping_add(0xc), e3);
            c.bus.write32(e3.wrapping_add(4), 0xa7);
            c.bus.write32(e3.wrapping_add(0xc), h3);
            let mut out = (out_base + (seed % 4)) as u64;
            if sub % 3 == 0 {
                out |= 0xdead_beef_0000_0000;
            }
            cfg32(
                c,
                CFG_UNWIND,
                if sub % 13 == 0 { DLHEAP_CONSOLIDATE } else { 0 },
            );
            c.g[A0][0] = out;
            c.g[A1][0] = heap;
            c.pc = 0x0031_fc20;
        });
    }

    // --- DLHeap_Mallopt (0x0031fe30). ----------------------------------------------------------
    // Branches: every table case (MMAP_MAX accepted 0 and refused nonzero; MMAP_THRESHOLD,
    // TOP_PAD, TRIM_THRESHOLD stores; param 0 NONE returns 0; MXFAST refused >80/negative/high,
    // zero sets flag 8, nonzero rounds and keeps low flag bits); out-of-table params -5, 2,
    // 0x7fff0000 and high-garbage param lanes; whole-value comparisons/stores; unwind at
    // consolidate. Unreached: the MXFAST request2size < 0x10 arm is impossible for accepted
    // values 1..80.

    pair!(
        old_mallopt,
        new_mallopt,
        ssx3_ee::s10::f_0031fe30__generated,
        a_dlheap_mallopt
    );

    /// The jump table the old body dispatches through (`.rodata`).
    const MALLOPT_TABLE: u32 = 0x0048_db50;

    /// In parameter order (-4..1), the labels are those of the game's own table.
    const MALLOPT_LABELS: [u32; 6] = [
        MALLOPT_MMAP_MAX,
        MALLOPT_MMAP_THRESHOLD,
        MALLOPT_TOP_PAD,
        MALLOPT_TRIM_THRESHOLD,
        MALLOPT_NONE,
        MALLOPT_MXFAST,
    ];

    #[test]
    fn mallopt_table_holds_the_case_labels() {
        // The real table is laid over the image only with the oracle (live runs): a replay's
        // image holds hash words there.
        if crate::difftest::vectors::replay() {
            return;
        }
        let mut c = fresh();
        elf_image(&mut c);
        let table = [0, 1, 2, 3, 4, 5].map(|i| c.bus.read32(MALLOPT_TABLE + 4 * i));
        assert_eq!(table, MALLOPT_LABELS);
    }

    #[test]
    fn dlheap_mallopt_boundary() {
        install();
        fakes::boundary(old_mallopt, new_mallopt, 96, &|c, seed| {
            base(c, seed, 0x0031_fe30);
            let params: [u64; 12] = [
                1,
                -1i64 as u64,
                -2i64 as u64,
                -3i64 as u64,
                -4i64 as u64,
                0,
                -5i64 as u64,
                2,
                0x7fff_0000,
                0xdead_beef_ffff_ffff,
                0xdead_beef_0000_0001,
                0x0000_0000_8000_0000,
            ];
            let values: [u64; 8] = [
                0,
                1,
                40,
                80,
                81,
                0x100,
                (-3i64) as u64,
                0xdead_beef_0000_0005,
            ];
            for (i, w) in MALLOPT_LABELS.iter().enumerate() {
                c.bus.write32(MALLOPT_TABLE + 4 * i as u32, *w);
            }
            let heap_ptr = F + 0x1000;
            let av = F + 0x2000;
            c.bus.write32(heap_ptr, av);
            c.bus.write32(av, 0x50 | (seed % 4));
            c.bus.write32(av.wrapping_add(0x344), 0x1111_0000 + seed);
            c.bus.write32(av.wrapping_add(0x348), 0x2222_0000 + seed);
            c.bus.write32(av.wrapping_add(0x34c), 0x3333_0000 + seed);
            c.bus.write32(av.wrapping_add(0x354), 0x4444_0000 + seed);
            cfg64(c, CFG_CONSOLIDATE, 0);
            cfg32(
                c,
                CFG_UNWIND,
                if seed % 23 == 5 {
                    DLHEAP_CONSOLIDATE
                } else {
                    0
                },
            );
            let param = params[(seed % 12) as usize];
            let value = values[((seed / 12) % 8) as usize];
            let mut heap = heap_ptr as u64;
            if seed % 5 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            c.g[A0][0] = heap;
            c.g[A1][0] = param;
            c.g[A2][0] = value;
            c.pc = 0x0031_fe30;
        });
    }

    // --- DLHeap_Malloc_Wrapper (0x00320038). ---------------------------------------------------
    // Branches: straight tail call to DLHeap_Malloc with whole heap/bytes lanes, whole return
    // value pass-through, unwind at malloc.

    pair!(
        old_malloc_wrapper,
        new_malloc_wrapper,
        ssx3_ee::s10::f_00320038__generated,
        a_dlheap_malloc_wrapper
    );

    #[test]
    fn dlheap_malloc_wrapper_boundary() {
        install();
        fakes::boundary(old_malloc_wrapper, new_malloc_wrapper, 32, &|c, seed| {
            base(c, seed, 0x0032_0038);
            let mut ans = 0xdead_beef_1357_9bdfu64 ^ ((seed as u64) << 7);
            if seed % 4 == 0 {
                ans = 0;
            }
            cfg64(c, CFG_MALLOC, ans);
            cfg32(c, CFG_UNWIND, if seed % 5 == 0 { DLHEAP_MALLOC } else { 0 });
            let mut heap = (F + 0x1000) as u64;
            if seed % 2 == 0 {
                heap |= 0xdead_beef_0000_0000;
            }
            let mut bytes = 0x100u64 + (seed as u64 % 9) * 0x20;
            if seed % 3 == 0 {
                bytes |= 0xabcd_0000_0000_0000;
            }
            c.g[A0][0] = heap;
            c.g[A1][0] = bytes;
            c.g[A2][0] = 0x1111_2222_3333_4444;
            c.g[A3][0] = 0x5555_6666_7777_8888;
            c.pc = 0x0032_0038;
        });
    }

    // --- cCSICubicSpline_dtor (0x0031d618). ----------------------------------------------------
    // Branches: free-only (flags low bit clear) and free+delete (bit 0 set, flags variants 0..3
    // plus high garbage); whole v0 left by the last callee; unwind at free and at delete.

    pair!(
        old_csi_spline_dtor,
        new_csi_spline_dtor,
        ssx3_ee::s10::f_0031d618__generated,
        a_ccsi_cubic_spline_dtor
    );

    #[test]
    fn ccsi_cubic_spline_dtor_boundary() {
        install();
        fakes::boundary(old_csi_spline_dtor, new_csi_spline_dtor, 32, &|c, seed| {
            base(c, seed, 0x0031_d618);
            cfg64(
                c,
                CFG_SPLINE_FREE,
                0xdead_beef_1111_2222u64.wrapping_add(seed as u64),
            );
            cfg64(
                c,
                CFG_DELETE,
                0xdead_beef_3333_4444u64.wrapping_add(seed as u64),
            );
            cfg32(
                c,
                CFG_UNWIND,
                match seed % 17 {
                    0 => 0x0031_d790,
                    1 => 0x0031_7e50,
                    _ => 0,
                },
            );
            let mut this = (F + 0x1000) as u64;
            if seed % 3 == 0 {
                this |= 0xdead_beef_0000_0000;
            }
            let mut flags = (seed % 4) as u64;
            if seed % 4 == 0 {
                flags = 1 | flags;
            }
            if seed % 5 == 0 {
                flags |= 0xdead_beef_0000_0000;
            }
            c.g[A0][0] = this;
            c.g[A1][0] = flags;
            c.pc = 0x0031_d618;
        });
    }

    // --- cCSICubicSpline_InitWithStartSlope (0x0031d738). ---------------------------------------
    // Branches: Alloc call forwarding spline a0 and count a1 whole; fake overwrites the spline
    // flags/data pointer; original f12/f13 are stored after the call even when the fake clobbers
    // f12/f13; flags bit 0 set and whole v0 flags left; whole 64-bit pointer/count lanes and
    // unwind at Alloc.

    pair!(
        old_init_with_start_slope,
        new_init_with_start_slope,
        ssx3_ee::s10::f_0031d738__generated,
        a_c_csi_cubic_spline_init_with_start_slope
    );

    #[test]
    fn c_csi_cubic_spline_init_with_start_slope_boundary() {
        install();
        fakes::boundary(
            old_init_with_start_slope,
            new_init_with_start_slope,
            40,
            &|c, seed| {
                base(c, seed, 0x0031_d738);
                let spline_base = F + 0x1000;
                let data = F + 0x2000;
                let mut spline = spline_base as u64;
                if seed % 4 == 0 {
                    spline |= 0xdead_beef_0000_0000;
                }
                let mut count = (seed as u64 % 7) + 1;
                if seed % 5 == 0 {
                    count = 0;
                }
                if seed % 3 == 0 {
                    count |= 0xdead_beef_0000_0000;
                }
                cfg64(
                    c,
                    CFG_ALLOC_FLAGS,
                    (0x1234_5600u64 + seed as u64 * 4)
                        | if seed % 2 == 0 { 0x8000_0000 } else { 0 },
                );
                cfg64(c, CFG_ALLOC_DATA, data as u64);
                cfg64(c, CFG_ALLOC_V, 0xdead_beef_0000_0000 | seed as u64);
                cfg32(
                    c,
                    CFG_F12_GARBAGE,
                    0x3f80_0000 ^ seed.wrapping_mul(0x0101_0101),
                );
                cfg32(
                    c,
                    CFG_F13_GARBAGE,
                    0xbf80_0000 ^ seed.wrapping_mul(0x0101_0101),
                );
                cfg32(c, CFG_UNWIND, if seed % 7 == 0 { CSPLINE_ALLOC } else { 0 });
                c.bus.write32(spline_base, 0xffff_fffe);
                c.bus.write32(spline_base + 4, 0);
                c.bus.write32(spline_base + 8, 0);
                c.bus.write32(data + 0x10, 0);
                let starts = [
                    0x0000_0000u32,
                    0x3f80_0000,
                    0xbf00_0000,
                    0x7f7f_ffff,
                    0x8000_0000,
                ];
                let ends = [
                    0x4000_0000u32,
                    0xc040_0000,
                    0x0000_0000,
                    0xff7f_ffff,
                    0x3f00_0000,
                ];
                c.g[A0][0] = spline;
                c.g[A1][0] = count;
                c.f[12] = starts[seed as usize % starts.len()];
                c.f[13] = ends[(seed as usize / 2) % ends.len()];
                c.pc = 0x0031_d738;
            },
        );
    }

    // --- cCSICubicSpline_SampleRange (0x0031e0e0). ---------------------------------------------
    // Branches: start > end skips both loops (returns the data pointer in v0); start == end and
    // start < end with several step scales run the empty first loop and call Evaluate at each t
    // with f12 = t (including 0.01 step range); f13 is carried untouched; last callee's whole v0
    // is returned; unwind at Evaluate. Fixture keeps positive steps and bounded ranges.

    pair!(
        old_sample_range,
        new_sample_range,
        ssx3_ee::s10::f_0031e0e0__generated,
        a_c_csi_cubic_spline_sample_range
    );

    #[test]
    fn c_csi_cubic_spline_sample_range_boundary() {
        install();
        fakes::boundary(old_sample_range, new_sample_range, 80, &|c, seed| {
            base(c, seed, 0x0031_e0e0);
            let this_base = F + 0x1000;
            let data = F + 0x2000;
            let gp = c.g[GP][0] as u32;
            let mut this = this_base as u64;
            if seed % 4 == 1 {
                this |= 0xdead_beef_0000_0000;
            }
            let (start_bits, end_bits, scale_bits) = match seed % 8 {
                0 => (0x40a0_0000u32, 0x4080_0000u32, 0x3f00_0000u32),
                1 => (0x3fc0_0000, 0x4000_0000, 0x4000_0000),
                2 => (0x0000_0000, 0x3f80_0000, 0x3f00_0000),
                3 => (0x0000_0000, 0x4080_0000, 0x3f00_0000),
                4 => (0xc000_0000, 0x4000_0000, 0x3e80_0000),
                5 => (0x0000_0000, 0x3f80_0000, 0x3c23_d70a),
                6 => (0x0000_0000, 0x4000_0000, 0x3e00_0000),
                _ => (0xbf80_0000, 0xbf00_0000, 0x4000_0000),
            };
            c.bus.write32(this_base + 4, end_bits);
            c.bus.write32(this_base + 8, data as u32);
            c.bus.write32(data + 0x10, start_bits);
            c.bus.write32(gp.wrapping_sub(0x2e40), scale_bits);
            cfg64(c, CFG_EVALUATE, 0xdead_beef_1234_0000u64);
            cfg32(
                c,
                CFG_UNWIND,
                if seed % 11 == 3 { CSPLINE_EVALUATE } else { 0 },
            );
            c.g[A0][0] = this;
            c.g[A1][0] = 0x1111_2222_3333_4444;
            c.pc = 0x0031_e0e0;
        });
    }
}
