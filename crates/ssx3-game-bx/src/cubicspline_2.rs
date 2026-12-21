//! `cubicspline_2` (bx): the cubic-spline solver, dlmalloc's `DLHeap_Consolidate` and the
//! `cCSICubicSpline_Alloc` constructor, plus the 16- and 128-byte pool allocators
//! (`docs/plans/single-loop.md`, cluster n29, list `list-n29-bx-cubicspline_2`).
//!
//! The dlmalloc state and chunk headers, the spline header/knot layout and the pool free-list
//! heads stay in guest RAM at their real addresses and layouts; fields are reached through the
//! named offsets below. Calls into code that is still register-level (same-instance calls
//! included) stay `call_full` calls by address with whole 64-bit argument lanes, so the call
//! logs match the generated bodies'. The spline solver does its float arithmetic with the PS2
//! `FpuF32` operations in the original's order (its ten 256-float work arrays are Rust locals;
//! its two 1/3 constants are the ROM `.lit4` words `0x3eaaaaab`). The clamped path also mirrors
//! the original's 8-bit count and header masks.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (including
//! the solver's 0x2830-byte array frame), event back-edge delivery inside loops (native code
//! charges no cycles, so the 60 Hz boundary fixtures never make an event due), and stale
//! argument lanes for callees that ignore them. Kernel services: none.
#![allow(unused_assignments)]

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DLHEAP_INIT_STATE: u32 = 0x0031_e260;
const CSPLINE_FREE: u32 = 0x0031_d790;
const MEM_POOL_ALLOC: u32 = 0x0031_9e48;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest data, fields and constants. ---------------------------------------------------------

/// `cCSICubicSpline` header: flags word (bit 0 clamped, bits 3..10 added, bits 11..18 count,
/// bits 19..26 current segment), end slope (+4), knot array (+8).
const SPLINE_FLAGS: u32 = 0x0;
const SPLINE_END_SLOPE: u32 = 0x4;
const SPLINE_KNOTS: u32 = 0x8;
const SPLINE_KNOT_SIZE: u32 = 0x14;
const SPLINE_COUNT_SHIFT: u32 = 11;
const SPLINE_COUNT_MASK: u32 = 0xfff8_07ff;
const SPLINE_FLAG_MASK: u32 = 0xffff_f807;
const SPLINE_BIT_ALLOCATED: u32 = 0x2;
const SPLINE_ALLOC_NAME: u64 = 0x0048_db38;
const SPLINE_SEG_SIZE: u32 = 0x14;

/// `.lit4` thirds: `gp - 0x2e48` (natural) and `gp - 0x2e44` (clamped).
const SPLINE_THIRD: u32 = 0x3eaa_aaab;
const SPLINE_THREE: u32 = 0x4040_0000;
const SPLINE_HALF: u32 = 0x3f00_0000;
const SPLINE_TWO: u32 = 0x4000_0000;

/// `malloc_state` fields used by `DLHeap_Consolidate`.
const DL_MAX_FAST: u32 = 0x0;
const DL_FASTBINS: u32 = 0x4;
const DL_TOP: u32 = 0x30;
const DL_UNSORTED: u32 = 0x38;

/// dlmalloc chunk header fields.
const CHUNK_PREV_SIZE: u32 = 0x0;
const CHUNK_SIZE: u32 = 0x4;
const CHUNK_FD: u32 = 0x8;
const CHUNK_BK: u32 = 0xc;

/// Pool free-list heads inside their arenas and the fallback size classes.
const MEM_POOL16_FREE: u32 = 0x2000;
const MEM_POOL16_SIZE: u64 = 0x14;
const MEM_POOL128_FREE: u32 = 0x2_5800;
const MEM_POOL128_SIZE: u64 = 0x84;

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
fn load_fpu(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
}

// --- cCSICubicSpline_Solve (0x0031d8b0). -------------------------------------------------------

/// `void cCSICubicSpline_Solve(cCSICubicSpline* self)` (0x31d8b0): the tridiagonal cubic-spline
/// solve over the spline's knots. Copies the knots' `x`/`y` values (and the last knot's end pair)
/// into work arrays, builds the interval widths `h`, fills `alpha` (natural or clamped ends),
/// runs the `l`/`mu`/`z` forward sweep and `c`/`b`/`d` back substitution, writes `{d, c, b, y,
/// x}` back into each 0x14-byte knot, stores the last `x` as the end slope and clears the flags'
/// count/current masks. Returns the old body's constant live `v0`.
pub fn c_csi_cubic_spline_solve(c: &mut Cpu, this_full: u64) -> u64 {
    const ZERO: FpuF32 = FpuF32::ZERO;
    const ONE: FpuF32 = FpuF32::ONE;
    let this = this_full as u32;
    let mut xs = [ZERO; 256];
    let mut ys = [ZERO; 256];
    let mut hs = [ZERO; 256];
    let mut alpha = [ZERO; 256];
    let mut ls = [ZERO; 256];
    let mut mus = [ZERO; 256];
    let mut zs = [ZERO; 256];
    let mut bs = [ZERO; 256];
    let mut cs = [ZERO; 256];
    let mut ds = [ZERO; 256];

    let flags = c.lw(this.wrapping_add(SPLINE_FLAGS)) as u32;
    let n = ((flags >> SPLINE_COUNT_SHIFT) & 0xff) as usize;
    let knots = c.lw(this.wrapping_add(SPLINE_KNOTS)) as u32;
    if n != 0 {
        let mut k = knots;
        for i in 0..n {
            xs[i] = load_fpu(c, k);
            ys[i] = load_fpu(c, k.wrapping_add(0x4));
            k = k.wrapping_add(SPLINE_KNOT_SIZE);
        }
    }
    let last_ptr = knots.wrapping_add((n as u32).wrapping_mul(SPLINE_KNOT_SIZE));
    xs[n] = load_fpu(c, last_ptr.wrapping_sub(0xc));
    ys[n] = load_fpu(c, last_ptr.wrapping_sub(0x8));
    if n != 0 {
        for i in 0..n {
            hs[i] = xs[i + 1] - xs[i];
        }
    }
    if n == 0 {
        // With no knots only the end-slope store and the flags clear reach guest RAM.
        c.sw(this.wrapping_add(SPLINE_END_SLOPE), xs[0].0 as u64);
        let cleared = (c.lw(this) as u32) & 0xf807_ffff;
        c.sw(this, cleared as u64);
        return 0xffff_ffff_f807_ffff;
    }

    let three = FpuF32(SPLINE_THREE);
    let third = FpuF32(SPLINE_THIRD);
    let clamped = ((c.lw(this) as u32) & 1) != 0;
    if !clamped {
        // Natural ends: alpha[1..n], l[0] = 1, mu[0] = z[0] = 0.
        if 1 < n {
            for i in 1..n {
                let h1 = hs[i];
                let h0 = hs[i - 1];
                let y1 = ys[i];
                let y2 = ys[i + 1];
                let y0 = ys[i - 1];
                let r1 = three.div(h1);
                let r0 = three.div(h0);
                let dy1 = y2 - y1;
                let dy0 = y1 - y0;
                let p1 = r1 * dy1;
                let p0 = r0 * dy0;
                alpha[i] = p1 - p0;
            }
        }
        ls[0] = ONE;
        mus[0] = ZERO;
        zs[0] = ZERO;
        if 1 < n {
            for i in 1..n {
                let x0 = xs[i - 1];
                let x2 = xs[i + 1];
                let mu0 = mus[i - 1];
                let dx = x2 - x0;
                let h0 = hs[i - 1];
                let hm = h0 * mu0;
                let li = (dx + dx) - hm;
                ls[i] = li;
                let h1 = hs[i];
                let mu_i = h1.div(li);
                mus[i] = mu_i;
                let alpha_i = alpha[i];
                let z0 = zs[i - 1];
                let hz = h0 * z0;
                let z_i = (alpha_i - hz).div(li);
                zs[i] = z_i;
            }
        }
        ls[n] = ONE;
        zs[n] = ZERO;
        cs[n] = ZERO;
        for i in (0..n).rev() {
            let c_next = cs[i + 1];
            let mu_i = mus[i];
            let z_i = zs[i];
            let cj = z_i - mu_i * c_next;
            cs[i] = cj;
            let y0 = ys[i];
            let y1 = ys[i + 1];
            let s = c_next + (cj + cj);
            let h_i = hs[i];
            let h3 = h_i * three;
            let hs6 = (h_i * s) * third;
            let b_i = (y1 - y0).div(h_i) - hs6;
            bs[i] = b_i;
            let cn2 = cs[i + 1];
            let cj2 = cs[i];
            let d_i = (cn2 - cj2).div(h3);
            ds[i] = d_i;
        }
    } else {
        // Clamped ends: alpha[0] and alpha[n] from the start/end slopes.
        let kptr = c.lw(this.wrapping_add(SPLINE_KNOTS)) as u32;
        let start_slope = load_fpu(c, kptr.wrapping_add(0x10));
        let end_slope = load_fpu(c, this.wrapping_add(SPLINE_END_SLOPE));
        let y_first = ys[0];
        let y1 = ys[1];
        let h0 = hs[0];
        let alpha0 = ((y1 - y_first) * three).div(h0) - start_slope * three;
        alpha[0] = alpha0;
        let last = n - 1;
        let yn = ys[n];
        let yp = ys[last];
        let hl = hs[last];
        let q = ((yn - yp) * three).div(hl);
        let alpha_n = end_slope * three - q;
        alpha[n] = alpha_n;
        if 1 < n {
            for i in 1..n {
                let h1 = hs[i];
                let h0 = hs[i - 1];
                let y1 = ys[i];
                let y2 = ys[i + 1];
                let y0 = ys[i - 1];
                let r1 = three.div(h1);
                let r0 = three.div(h0);
                let dy1 = y2 - y1;
                let dy0 = y1 - y0;
                let p1 = r1 * dy1;
                let p0 = r0 * dy0;
                alpha[i] = p1 - p0;
            }
        }
        // Forward sweep, l[0] = 2*h[0], mu[0] = 1/2.
        let h0b = hs[0];
        let l0 = h0b + h0b;
        let half = FpuF32(SPLINE_HALF);
        mus[0] = half;
        ls[0] = l0;
        zs[0] = alpha[0].div(l0);
        if 1 < n {
            for i in 1..n {
                let x0 = xs[i - 1];
                let x2 = xs[i + 1];
                let hm1 = hs[i - 1];
                let mu0 = mus[i - 1];
                let dx = x2 - x0;
                let hm = hm1 * mu0;
                let li = (dx + dx) - hm;
                ls[i] = li;
                let h_i = hs[i];
                let mu_i = h_i.div(li);
                mus[i] = mu_i;
                let hm1b = hs[i - 1];
                let zp = zs[i - 1];
                let alpha_i = alpha[i];
                let hz = hm1b * zp;
                let z_i = (alpha_i - hz).div(li);
                zs[i] = z_i;
            }
        }
        // l[n] and z[n] = c[n].
        let two = FpuF32(SPLINE_TWO);
        let mu_last = mus[last];
        let h_last = hs[last];
        let ln = h_last * (two - mu_last);
        ls[n] = ln;
        let zp = zs[last];
        let alpha_n = alpha[n];
        let hb = hs[last];
        let hz = hb * zp;
        let zn = (alpha_n - hz).div(ln);
        zs[n] = zn;
        cs[n] = zn;
        for i in (0..n).rev() {
            let mu_i = mus[i];
            let c_next = cs[i + 1];
            let z_i = zs[i];
            let cj = z_i - mu_i * c_next;
            cs[i] = cj;
            let y1 = ys[i + 1];
            let y0 = ys[i];
            let s = c_next + (cj + cj);
            let h_i = hs[i];
            let hs6 = (h_i * s) * third;
            let b_i = (y1 - y0).div(h_i) - hs6;
            bs[i] = b_i;
            let cn2 = cs[i + 1];
            let cj2 = cs[i];
            let hh = hs[i];
            let h3 = hh * three;
            let d_i = (cn2 - cj2).div(h3);
            ds[i] = d_i;
        }
    }

    // Write {d, c, b, y, x} into each knot, reloading the knot pointer before each store as the
    // original does.
    for i in 0..n {
        let off = (i as u32).wrapping_mul(SPLINE_KNOT_SIZE);
        let k = c.lw(this.wrapping_add(SPLINE_KNOTS)) as u32;
        c.sw(k.wrapping_add(off), ds[i].0 as u64);
        let k = c.lw(this.wrapping_add(SPLINE_KNOTS)) as u32;
        c.sw(k.wrapping_add(off).wrapping_add(0x4), cs[i].0 as u64);
        let k = c.lw(this.wrapping_add(SPLINE_KNOTS)) as u32;
        c.sw(k.wrapping_add(off).wrapping_add(0x8), bs[i].0 as u64);
        let k = c.lw(this.wrapping_add(SPLINE_KNOTS)) as u32;
        c.sw(k.wrapping_add(off).wrapping_add(0xc), ys[i].0 as u64);
        let k = c.lw(this.wrapping_add(SPLINE_KNOTS)) as u32;
        c.sw(k.wrapping_add(off).wrapping_add(0x10), xs[i].0 as u64);
    }
    let flags_end = c.lw(this) as u32;
    let xn = xs[n];
    c.sw(this.wrapping_add(SPLINE_END_SLOPE), xn.0 as u64);
    c.sw(this, (flags_end & 0xf807_ffff) as u64);
    0xffff_ffff_f807_ffff
}

// --- DLHeap_Consolidate (0x0031eee8). ----------------------------------------------------------

/// `void DLHeap_Consolidate(DLHeap* ms, mstate av)` (0x31eee8): dlmalloc's `malloc_consolidate`.
/// With a zero `max_fast` the state is initialized through `DLHeap_InitState(av)`; otherwise the
/// fast-chunk flag is cleared and every chunk of every fast bin is popped and coalesced with a
/// free previous/next neighbour before being linked into the unsorted bin (or merged into the
/// top chunk). Returns the old body's live `v0` (the last bin pointer, or `InitState`'s value).
pub fn dlheap_consolidate(c: &mut Cpu, av_full: u64) -> R<u64> {
    let av = av_full as u32;
    let max_fast_word = c.lw(av.wrapping_add(DL_MAX_FAST));
    if max_fast_word == 0 {
        return call_full(c, DLHEAP_INIT_STATE, [av_full, 0, 0, 0, 0, 0, 0, 0]);
    }
    let cleared = max_fast_word & 0xffff_ffff_ffff_fffd;
    c.sw(av.wrapping_add(DL_MAX_FAST), cleared);
    let off = ((cleared as u32) >> 3).wrapping_shl(2).wrapping_sub(4);
    let maxfb = av.wrapping_add(off);
    let unsorted = av.wrapping_add(DL_UNSORTED);
    let mut fb = av.wrapping_add(DL_FASTBINS);
    loop {
        let first = c.lw(fb) as u32;
        if first != 0 {
            c.sw(fb, 0);
            let mut p = first;
            loop {
                let p_size_word = c.lw(p.wrapping_add(CHUNK_SIZE));
                let nextp = c.lw(p.wrapping_add(CHUNK_FD)) as u32;
                let mut size = (p_size_word as u32) & !1;
                let nextchunk = p.wrapping_add(size);
                let nextsize = (c.lw(nextchunk.wrapping_add(CHUNK_SIZE)) as u32) & !3;
                let mut cur = p;
                if (p_size_word as u32) & 1 == 0 {
                    // Previous chunk is free: merge backwards and unlink it.
                    let prev_size = c.lw(cur.wrapping_add(CHUNK_PREV_SIZE)) as u32;
                    cur = cur.wrapping_sub(prev_size);
                    size = size.wrapping_add(prev_size);
                    let fwd = c.lw(cur.wrapping_add(CHUNK_FD)) as u32;
                    let bck = c.lw(cur.wrapping_add(CHUNK_BK)) as u32;
                    c.sw(fwd.wrapping_add(CHUNK_BK), bck as u64);
                    c.sw(bck.wrapping_add(CHUNK_FD), fwd as u64);
                }
                let top = c.lw(av.wrapping_add(DL_TOP)) as u32;
                let following = nextchunk.wrapping_add(nextsize);
                if nextchunk != top {
                    let nextinuse = (c.lw(following.wrapping_add(CHUNK_SIZE)) as u32) & 1;
                    c.sw(nextchunk.wrapping_add(CHUNK_SIZE), nextsize as u64);
                    if nextinuse == 0 {
                        // Next chunk is free too: merge forwards and unlink it.
                        size = size.wrapping_add(nextsize);
                        let fwd = c.lw(nextchunk.wrapping_add(CHUNK_FD)) as u32;
                        let bck = c.lw(nextchunk.wrapping_add(CHUNK_BK)) as u32;
                        c.sw(fwd.wrapping_add(CHUNK_BK), bck as u64);
                        c.sw(bck.wrapping_add(CHUNK_FD), fwd as u64);
                    }
                    let first_unsorted = c.lw(unsorted.wrapping_add(CHUNK_FD)) as u32;
                    let head = size | 1;
                    c.sw(unsorted.wrapping_add(CHUNK_FD), cur as u64);
                    let foot = cur.wrapping_add(size);
                    c.sw(first_unsorted.wrapping_add(CHUNK_BK), cur as u64);
                    c.sw(cur.wrapping_add(CHUNK_SIZE), head as u64);
                    c.sw(cur.wrapping_add(CHUNK_FD), first_unsorted as u64);
                    c.sw(cur.wrapping_add(CHUNK_BK), unsorted as u64);
                    c.sw(foot, size as u64);
                } else {
                    // Borders the top chunk: becomes part of it.
                    size = size.wrapping_add(nextsize);
                    let head = size | 1;
                    c.sw(cur.wrapping_add(CHUNK_SIZE), head as u64);
                    c.sw(av.wrapping_add(DL_TOP), cur as u64);
                }
                p = nextp;
                if p == 0 {
                    break;
                }
            }
        }
        if fb == maxfb {
            break;
        }
        fb = fb.wrapping_add(4);
    }
    Ok(sx(maxfb))
}

// --- MEM_Pool16Alloc (0x003202f8). -------------------------------------------------------------

/// `void* MEM_Pool16Alloc(Pool16* pool, ...)` (0x3202f8): pop a 16-byte block off the pool's
/// free list at `pool + 0x2000`; when empty fall back to `MEM_PoolAlloc(0x14, a1)`, forwarding
/// the incoming whole second lane. Returns the block (or the callee's whole `v0`).
pub fn mem_pool16_alloc(c: &mut Cpu, pool: u64, a1: u64) -> R<u64> {
    let head_addr = (pool as u32).wrapping_add(MEM_POOL16_FREE);
    let head = c.lw(head_addr);
    if head != 0 {
        let next = c.lw(head as u32);
        c.sw(head_addr, next);
        Ok(head)
    } else {
        call_full(c, MEM_POOL_ALLOC, [MEM_POOL16_SIZE, a1, 0, 0, 0, 0, 0, 0])
    }
}

// --- MEM_Pool128Alloc (0x003203b8). ------------------------------------------------------------

/// `void* MEM_Pool128Alloc(Pool128* pool, ...)` (0x3203b8): pop a 128-byte block off the pool's
/// free list at `pool + 0x25800`; when empty fall back to `MEM_PoolAlloc(0x84, a1)`, forwarding
/// the incoming whole second lane. Returns the block (or the callee's whole `v0`).
pub fn mem_pool128_alloc(c: &mut Cpu, pool: u64, a1: u64) -> R<u64> {
    let head_addr = (pool as u32).wrapping_add(MEM_POOL128_FREE);
    let head = c.lw(head_addr);
    if head != 0 {
        let next = c.lw(head as u32);
        c.sw(head_addr, next);
        Ok(head)
    } else {
        call_full(c, MEM_POOL_ALLOC, [MEM_POOL128_SIZE, a1, 0, 0, 0, 0, 0, 0])
    }
}

// --- cCSICubicSpline_Alloc (0x0031d660). -------------------------------------------------------

/// `void cCSICubicSpline_Alloc(cCSICubicSpline* self, uint points)` (0x31d660): free the old knot
/// array when `self+8` is non-null, set the point-count field (bits 11..18) to `(points - 1) &
/// 0xff`, allocate `count * 0x14` bytes through `operator_new_named(size, 0x48db38, 0, 0)`,
/// store the new pointer, set the allocated bit and clear the added-count field. Returns the
/// whole 64-bit allocation result in `v0`.
pub fn c_csi_cubic_spline_alloc(c: &mut Cpu, this_full: u64, points_full: u64) -> R<u64> {
    let this = this_full as u32;
    let old_data = c.lw(this.wrapping_add(SPLINE_KNOTS));
    if old_data != 0 {
        let _ = call_full(c, CSPLINE_FREE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let flags = c.lw(this.wrapping_add(SPLINE_FLAGS)) as u32;
    let count = (points_full as u32).wrapping_sub(1) & 0xff;
    let new_flags = (flags & SPLINE_COUNT_MASK) | (count << SPLINE_COUNT_SHIFT);
    c.sw(this.wrapping_add(SPLINE_FLAGS), new_flags as u64);
    let size = sx(count.wrapping_mul(SPLINE_SEG_SIZE));
    let data = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, SPLINE_ALLOC_NAME, 0, 0, 0, 0, 0, 0],
    )?;
    let flags_after = c.lw(this.wrapping_add(SPLINE_FLAGS)) as u32;
    c.sw(this.wrapping_add(SPLINE_KNOTS), data);
    let final_flags = (flags_after | SPLINE_BIT_ALLOCATED) & SPLINE_FLAG_MASK;
    c.sw(this.wrapping_add(SPLINE_FLAGS), final_flags as u64);
    Ok(data)
}

// --- Adapters. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_csi_cubic_spline_solve(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let v = c_csi_cubic_spline_solve(c, this);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_dlheap_consolidate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let av = arg64(c, 1);
    let r = dlheap_consolidate(c, av);
    done_u64(c, ra, r);
}

fn a_mem_pool16_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pool = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = mem_pool16_alloc(c, pool, a1);
    done_u64(c, ra, r);
}

fn a_mem_pool128_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let pool = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = mem_pool128_alloc(c, pool, a1);
    done_u64(c, ra, r);
}

fn a_c_csi_cubic_spline_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let points = arg64(c, 1);
    let r = c_csi_cubic_spline_alloc(c, this, points);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_d8b0,
        a_c_csi_cubic_spline_solve,
        "cCSICubicSpline_Solve",
    ),
    (0x0031_eee8, a_dlheap_consolidate, "DLHeap_Consolidate"),
    (0x0032_02f8, a_mem_pool16_alloc, "MEM_Pool16Alloc"),
    (0x0032_03b8, a_mem_pool128_alloc, "MEM_Pool128Alloc"),
    (
        0x0031_d660,
        a_c_csi_cubic_spline_alloc,
        "cCSICubicSpline_Alloc",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row
    /// `cubicspline_2`).
    const GATE: u32 = DATA + 0x4200;
    const MAGIC: u32 = 0x5e29_000c;

    // Fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x0174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_RET: u32 = CFG;
    const CFG_FREE_MUT: u32 = CFG + 0x8;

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

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair_v0 {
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

    macro_rules! gated_fake {
        ($name:ident, $gen:path, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), $gen);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_free, ssx3_ee::s10::f_0031d790__generated, |c| {
        let this = c.g[A0][0] as u32;
        let value = c.bus.read32(CFG_FREE_MUT);
        c.bus.write32(this, value);
        c.g[V0][0] = c.bus.read64(CFG_RET);
    });
    gated_fake!(fake_new, ssx3_ee::s10::f_00317e30__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG_RET);
    });
    gated_fake!(fake_pool_alloc, ssx3_ee::s10::f_00319e48__generated, |c| {
        c.g[V0][0] = c.bus.read64(CFG_RET);
    });

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031D790),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_new,
                prev_cell(fake_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00319E48),
                fake_pool_alloc,
                prev_cell(fake_pool_alloc),
            );
        });
    }

    // --- cCSICubicSpline_Solve. ----------------------------------------------------------------
    // Leaf. Branches: n = 0, 1, 2, 3..13, 40 and 255; natural and clamped ends for each count;
    // count bitfield and random other header bits; all arithmetic rounds through FpuF32 and the
    // two `.lit4` 1/3 words are seeded as in the ROM; the old 0x2830-byte stack frame is skipped
    // and zeroed.

    pair_v0!(
        old_solve,
        new_solve,
        ssx3_ee::s10::f_0031d8b0__generated,
        a_c_csi_cubic_spline_solve
    );

    #[test]
    fn c_csi_cubic_spline_solve_boundary() {
        fakes::boundary_mapped(
            old_solve,
            new_solve,
            120,
            &|c, seed| {
                let mut r = base(c, seed, 0x0031_d8b0);
                c.bus.write32(GAME_GP - 0x2e48, 0x3eaa_aaab);
                c.bus.write32(GAME_GP - 0x2e44, 0x3eaa_aaab);
                for a in ((SP - 0x2840)..SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                let spline = F + 0x100;
                let knots = F + 0x2000;
                let n = [0usize, 1, 2, 3, 4, 5, 8, 13, 40, 255][(seed % 10) as usize];
                let clamped = ((seed / 10) % 2) == 1;
                let header = (r.next_u32() & !(0xffu32 << 11) & !1u32)
                    | ((n as u32) << 11)
                    | (clamped as u32);
                put32(c, spline, header);
                put32(c, spline + SPLINE_END_SLOPE, r.f32(4.0));
                put32(c, spline + SPLINE_KNOTS, knots);
                put32(c, knots.wrapping_sub(0xc), r.next_u32());
                put32(c, knots.wrapping_sub(0x8), r.next_u32());
                let mut x = (r.next_u32() % 100) as f32 * 0.1;
                for k in 0..n {
                    let e = knots + SPLINE_KNOT_SIZE * (k as u32);
                    let y = (r.next_u32() % 2000) as f32 * 0.01 - 10.0;
                    put32(c, e, x.to_bits());
                    put32(c, e + 4, y.to_bits());
                    put32(c, e + 0x10, r.f32(2.0));
                    if k + 1 == n {
                        put32(c, e + 8, (x + 1.5).to_bits());
                        put32(c, e + 0xc, y.to_bits());
                    }
                    x += 0.25 + (r.next_u32() % 300) as f32 * 0.01;
                }
                put32(c, knots + 0x10, r.f32(2.0));
                c.g[A0][0] = high_bits(&mut r, seed) | spline as u64;
            },
            fakes::kernel_map,
            &[SP.wrapping_sub(0x2830)..SP],
        );
    }

    // --- DLHeap_Consolidate. -------------------------------------------------------------------
    // Branches: uninitialised state (max_fast == 0 -> DLHeap_InitState with its v0); empty fast
    // bins with the flag-clear mask; a chunk with prev-in-use and next-in-use; prev chunk free
    // (backward merge and unlink); next chunk free (forward merge and unlink); next chunk is top;
    // a multi-chunk fast-bin chain and several populated bins; mixed prev/next/top cases; and a
    // chain with both neighbour merges. Fast-bin index comes from the cleared max_fast.

    pair_v0!(
        old_consolidate,
        new_consolidate,
        ssx3_ee::s10::f_0031eee8__generated,
        a_dlheap_consolidate
    );

    fn set_unlink(c: &mut Cpu, chunk: u32, scratch: &mut u32) {
        let fd = *scratch;
        let bk = fd + 0x20;
        *scratch = fd + 0x40;
        put32(c, chunk + CHUNK_FD, fd);
        put32(c, chunk + CHUNK_BK, bk);
    }

    /// Lay out fast-bin chunk `p`: `next_kind` 0 = next in use, 1 = next free, 2 = next is top.
    fn make_chunk(
        c: &mut Cpu,
        p: u32,
        size: u32,
        prev_free: bool,
        next_kind: u32,
        nextp: u32,
        top: &mut u32,
        scratch: &mut u32,
    ) {
        put32(c, p + CHUNK_SIZE, size | (if prev_free { 0 } else { 1 }));
        put32(c, p + CHUNK_FD, nextp);
        if prev_free {
            let prev_size = 0x20u32;
            put32(c, p + CHUNK_PREV_SIZE, prev_size);
            let prev = p - prev_size;
            set_unlink(c, prev, scratch);
        }
        let next = p + size;
        match next_kind {
            0 | 1 => {
                let nextsize = 0x30u32;
                put32(c, next + CHUNK_SIZE, nextsize | 2);
                let following = next + nextsize;
                put32(
                    c,
                    following + CHUNK_SIZE,
                    if next_kind == 0 { 0x11 } else { 0x10 },
                );
                if next_kind == 1 {
                    set_unlink(c, next, scratch);
                }
            }
            _ => {
                put32(c, next + CHUNK_SIZE, 0x100);
                *top = next;
            }
        }
    }

    #[test]
    fn dlheap_consolidate_boundary() {
        fakes::boundary_mapped(
            old_consolidate,
            new_consolidate,
            120,
            &|c, seed| {
                let mut r = base(c, seed, 0x0031_eee8);
                let av = F + 0x100;
                let empty_top = F + 0x8000;
                let first = F + 0x4000;
                let mut top = empty_top;
                let mut scratch = F + 0xc000;
                let scenario = seed % 9;
                if scenario == 0 {
                    put32(c, av, 0);
                    put32(c, av + 0x360, r.next_u32());
                } else {
                    let bins_count = 3 + (seed % 3) as u32;
                    let cleared = 8 * (bins_count + 1);
                    put32(c, av, cleared | 2 | (seed as u32 & 1));
                    put32(c, av + 0x40, av + 0x38);
                    put32(c, av + 0x44, av + 0x38);
                    put32(c, empty_top + CHUNK_SIZE, 0x101);
                    let sz: u32 = 0x20 + 0x10 * ((seed / 9) % 3);
                    match scenario {
                        1 => {}
                        2 => {
                            let p = first;
                            make_chunk(c, p, sz, false, 0, 0, &mut top, &mut scratch);
                            put32(c, av + DL_FASTBINS, p);
                        }
                        3 => {
                            let p = first;
                            make_chunk(c, p, sz, true, 0, 0, &mut top, &mut scratch);
                            put32(c, av + DL_FASTBINS, p);
                        }
                        4 => {
                            let p = first;
                            make_chunk(c, p, sz, false, 1, 0, &mut top, &mut scratch);
                            put32(c, av + DL_FASTBINS, p);
                        }
                        5 => {
                            let p = first;
                            make_chunk(c, p, sz, false, 2, 0, &mut top, &mut scratch);
                            put32(c, av + DL_FASTBINS, p);
                        }
                        6 => {
                            let p0 = first;
                            let p1 = first + 0x800;
                            let p2 = first + 0x1000;
                            let p3 = first + 0x1800;
                            make_chunk(c, p0, sz, false, 0, p1, &mut top, &mut scratch);
                            make_chunk(c, p1, sz, false, 0, 0, &mut top, &mut scratch);
                            make_chunk(c, p2, sz, true, 0, 0, &mut top, &mut scratch);
                            make_chunk(c, p3, sz, false, 2, 0, &mut top, &mut scratch);
                            put32(c, av + DL_FASTBINS, p0);
                            put32(c, av + DL_FASTBINS + 4, p2);
                            put32(c, av + DL_FASTBINS + 8, p3);
                        }
                        7 => {
                            let p0 = first;
                            let p1 = first + 0x800;
                            let p2 = first + 0x1000;
                            make_chunk(c, p0, sz, true, 0, 0, &mut top, &mut scratch);
                            make_chunk(c, p1, sz, false, 1, 0, &mut top, &mut scratch);
                            make_chunk(c, p2, sz, false, 2, 0, &mut top, &mut scratch);
                            put32(c, av + DL_FASTBINS, p0);
                            put32(c, av + DL_FASTBINS + 4, p1);
                            put32(c, av + DL_FASTBINS + 8, p2);
                            if bins_count > 3 {
                                let p3 = first + 0x1800;
                                make_chunk(c, p3, sz, false, 0, 0, &mut top, &mut scratch);
                                put32(c, av + DL_FASTBINS + 0xc, p3);
                            }
                            if bins_count > 4 {
                                let p4 = first + 0x2000;
                                make_chunk(c, p4, sz, true, 1, 0, &mut top, &mut scratch);
                                put32(c, av + DL_FASTBINS + 0x10, p4);
                            }
                        }
                        _ => {
                            let p0 = first;
                            let p1 = first + 0x800;
                            make_chunk(c, p0, sz, true, 1, p1, &mut top, &mut scratch);
                            make_chunk(c, p1, sz, false, 0, 0, &mut top, &mut scratch);
                            let p2 = first + 0x1000;
                            make_chunk(c, p2, sz, false, 0, 0, &mut top, &mut scratch);
                            put32(c, av + DL_FASTBINS, p0);
                            put32(c, av + DL_FASTBINS + 4, p2);
                        }
                    }
                    put32(c, av + DL_TOP, top);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | 0x5555_0000;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | av as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MEM_Pool16Alloc. ----------------------------------------------------------------------
    // Branches: non-empty free list (pop head, store next) and empty list (MEM_PoolAlloc(0x14,
    // a1) fallback with the whole a1 lane forwarded and whole v0 returned).

    pair_v0!(
        old_pool16_alloc,
        new_pool16_alloc,
        ssx3_ee::s10::f_003202f8__generated,
        a_mem_pool16_alloc
    );

    #[test]
    fn mem_pool16_alloc_boundary() {
        fakes::boundary(old_pool16_alloc, new_pool16_alloc, 48, &|c, seed| {
            let mut r = base(c, seed, 0x0032_02f8);
            arm();
            let pool = F + 0x3000;
            let head = pool + MEM_POOL16_FREE;
            if seed % 3 == 0 {
                put32(c, head, 0);
                put64(c, CFG_RET, full64(&mut r));
            } else {
                let block = F + 0x4000 + 0x10 * (seed % 16);
                put32(c, head, block);
                put32(c, block, if seed % 2 == 0 { 0 } else { block + 0x10 });
            }
            c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- MEM_Pool128Alloc. ---------------------------------------------------------------------
    // Branches: non-empty free list at pool+0x25800 (pop head, store next) and empty list
    // (MEM_PoolAlloc(0x84, a1) fallback with the whole a1 lane forwarded and whole v0 returned).

    pair_v0!(
        old_pool128_alloc,
        new_pool128_alloc,
        ssx3_ee::s10::f_003203b8__generated,
        a_mem_pool128_alloc
    );

    #[test]
    fn mem_pool128_alloc_boundary() {
        fakes::boundary(old_pool128_alloc, new_pool128_alloc, 48, &|c, seed| {
            let mut r = base(c, seed, 0x0032_03b8);
            arm();
            let pool = F + 0x3000;
            let head = pool + MEM_POOL128_FREE;
            if seed % 3 == 0 {
                put32(c, head, 0);
                put64(c, CFG_RET, full64(&mut r));
            } else {
                let block = F + 0x4000 + 0x80 * (seed % 16);
                put32(c, head, block);
                put32(c, block, if seed % 2 == 0 { 0 } else { block + 0x80 });
            }
            c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- cCSICubicSpline_Alloc. ----------------------------------------------------------------
    // Branches: old data pointer null (no Free call) and non-null (Free called before the flags
    // are read; the fake rewrites the flags to catch hoisting); point counts 0, 1, 2 and wrapped
    // 0x100/0x101/random words; whole allocation result returned and stored low-word-only; flags
    // count bits replaced, added-count bits cleared, allocated bit set while other bits stay.

    pair_v0!(
        old_spline_alloc,
        new_spline_alloc,
        ssx3_ee::s10::f_0031d660__generated,
        a_c_csi_cubic_spline_alloc
    );

    #[test]
    fn c_csi_cubic_spline_alloc_boundary() {
        fakes::boundary(old_spline_alloc, new_spline_alloc, 90, &|c, seed| {
            let mut r = base(c, seed, 0x0031_d660);
            arm();
            let spline = F + 0x2000 + 4 * (seed % 16);
            put32(c, spline, r.next_u32());
            put32(c, spline + 4, r.next_u32());
            let old_data: u32 = if seed % 3 == 0 {
                0
            } else {
                F + 0x4000 + 4 * (seed % 16)
            };
            put32(c, spline + SPLINE_KNOTS, old_data);
            put32(c, CFG_FREE_MUT, r.next_u32());
            put64(c, CFG_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | spline as u64;
            let points: u32 = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x100,
                4 => 0x101,
                5 => r.next_u32() % 300,
                _ => r.next_u32(),
            };
            c.g[A1][0] = if seed % 4 == 0 {
                high_bits(&mut r, seed / 2) | points as u64
            } else {
                points as u64
            };
        });
    }
}
