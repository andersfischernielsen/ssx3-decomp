//! `seg_2fe810_2` (seg, `seg/seg_2FE810`), native (`docs/plans/single-loop.md`, cluster n31,
//! list `list-n31-seg-seg_2fe810-2`): libmpeg's callback dispatch, no-data callback wrapper and
//! pool helpers (`WorkAreaInit`, `WorkAreaMark`, `WorkAreaRestore`, `WorkAreaAlloc`).
//!
//! The MPEG handle, the decoder system block and the work-area pool stay in guest RAM at their
//! real layouts, reached through the named offsets below. Calls into code that is still
//! register-level (including the same-unit `libmpeg_DispatchCallback` and `libmpeg_Error`) stay
//! whole-lane calls by address (`call_full`: `a0`..`a3`, `t0`..`t3`, whole 64-bit `v0`), so the
//! call logs match the generated bodies'. `CallbackNodata`'s one-word callback record is a
//! scratch buffer lent to `libmpeg_DispatchCallback` for that single call (old frame size
//! `0x30`).
//!
//! `__kernel_rem_pio2f` (0x0040ec58) is native too: fdlibm's reduction of a huge float by pi/2 as
//! plain Rust over owned arrays (`iq`, `f`, `q`, `fq`, 20 words each, zeroed), PS2 float
//! arithmetic through [`FpuF32`] in the old operation order. Its inputs stay in guest memory
//! (`x`, `ipio2`, `init_jk[]`, `PIo2[]`), its output `y[]` is written once at the end. The old
//! body's frame arrays were adjacent, so on undefined paths (`init_jk[prec] <= 0`, i.e. prec 3,
//! and `jz < 0` after `chop`) it read neighbouring arrays or words below the frame; the native
//! arrays read zero out of range and ignore writes out of range, and the two scans that walk
//! downwards through `iq` (`chop`, the `k` scan) stop at index 0 instead of running on.
//!
//! Floats: `__kernel_rem_pio2f` only (PS2 `FpuF32`). Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and the dead `v0`
//! leftovers of void functions (except where the old body returns a loaded word:
//! `WorkAreaMark`, `WorkAreaRestore`). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::float_bits::floor;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `libmpeg_DispatchCallback` (0x00402c30).
const LIBMPEG_DISPATCH_CALLBACK: u32 = 0x0040_2c30;
/// `libmpeg_reportError` (0x004034a8).
const LIBMPEG_ERROR: u32 = 0x0040_34a8;

// --- Guest layouts, offsets and constants. -----------------------------------------------------

/// `Mpeg` handle: pointer to the decoder system block.
const MPEG_SYS: u32 = 0x40;

/// Callback table entry layout relative to the system block + `8 * index`:
/// the function pointer at `+0xc`, its argument at `+0x10`.
#[cfg(all(test, feature = "ee-reference"))]
const CB_ENTRY_STRIDE: u32 = 8;
const CB_FN: u32 = 0x0c;
const CB_ARG: u32 = 0x10;

/// Work area / pool: `{base at +0, size at +4, cursor at +8, mark at +0xc}`.
const POOL_BASE: u32 = 0x00;
const POOL_SIZE: u32 = 0x04;
const POOL_CURSOR: u32 = 0x08;
const POOL_MARK: u32 = 0x0c;

/// The work-area-too-small message string (`str_work_area_size_is_too_small`).
const WORK_AREA_MSG: u32 = 0x0049_7c48;

/// Old frame size of `libmpeg_CallbackNodata` (record at `sp+0`, saved `ra` at `sp+0x20`).
const CALLBACK_NODATA_FRAME: u32 = 0x30;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restore `sp` on normal return (an
/// unwinding callee leaves the frame open, as the old body's early `return` does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = (saved as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base)?;
    c.g[SP][0] = saved;
    Ok(r)
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- libmpeg_DispatchCallback (0x00402c30). ---------------------------------------------------

/// `int libmpeg_DispatchCallback(Mpeg* mpeg, int* cbData)` (0x402c30): looks up the decoder
/// system block at `mpeg+0x40`, indexes `sys + 8 * cbData[0]`, and calls the entry's function
/// (`+0xc`) with `(mpeg, cbData, entry.arg)` (`+0x10`); returns its whole 64-bit `v0`, or 0
/// when there is no mpeg, no system block or no callback.
pub fn libmpeg_dispatch_callback(c: &mut Cpu, mpeg_full: u64, cb_data_full: u64) -> R<u64> {
    let mut result = 0u64;
    if mpeg_full != 0 {
        let sys_word = c.lw((mpeg_full as u32).wrapping_add(MPEG_SYS));
        if sys_word != 0 {
            let index = c.lw(cb_data_full as u32) as u32;
            let slot = (sys_word as u32).wrapping_add(index.wrapping_shl(3));
            let fn_word = c.lw(slot.wrapping_add(CB_FN));
            if fn_word != 0 {
                let cb_arg = c.lw(slot.wrapping_add(CB_ARG));
                result = call_full(
                    c,
                    fn_word as u32,
                    [mpeg_full, cb_data_full, cb_arg, 0, 0, 0, 0, 0],
                )?;
            }
        }
    }
    Ok(result)
}

fn a_libmpeg_dispatch_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mpeg = arg64(c, 0);
    let cb_data = arg64(c, 1);
    let r = libmpeg_dispatch_callback(c, mpeg, cb_data);
    done_u64(c, ra, r);
}

// --- libmpeg_CallbackNodata (0x00402c80). -----------------------------------------------------

/// `int libmpeg_CallbackNodata(Mpeg* mpeg)` (0x402c80): raises callback event 1 through a
/// one-word stack record and returns 1.
pub fn libmpeg_callback_nodata(c: &mut Cpu, mpeg_full: u64) -> R<u64> {
    with_stack(c, CALLBACK_NODATA_FRAME, |c, base| {
        c.sw(base, 1);
        let record = c.g[SP][0];
        let _ = call_full(
            c,
            LIBMPEG_DISPATCH_CALLBACK,
            [mpeg_full, record, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(1u64)
    })
}

fn a_libmpeg_callback_nodata(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mpeg = arg64(c, 0);
    let r = libmpeg_callback_nodata(c, mpeg);
    done_u64(c, ra, r);
}

// --- libmpeg_WorkAreaInit (0x00402d50). -------------------------------------------------------

/// `void libmpeg_WorkAreaInit(Pool* pool, u32 base, u32 size)` (0x402d50): stores the pool's
/// base, size, cursor and mark; both cursor and mark start at `base`.
pub fn libmpeg_work_area_init(c: &mut Cpu, pool: u32, base: u32, size: u32) {
    c.sw(pool.wrapping_add(POOL_MARK), base as u64);
    c.sw(pool.wrapping_add(POOL_SIZE), size as u64);
    c.sw(pool.wrapping_add(POOL_BASE), base as u64);
    c.sw(pool.wrapping_add(POOL_CURSOR), base as u64);
}

fn a_libmpeg_work_area_init(c: &mut Cpu) {
    let pool = arg(c, 0);
    let base = arg(c, 1);
    let size = arg(c, 2);
    libmpeg_work_area_init(c, pool, base, size);
    ret(c);
}

// --- libmpeg_WorkAreaMark (0x00402d68). -------------------------------------------------------

/// `int libmpeg_WorkAreaMark(Pool* pool)` (0x402d68): copies the cursor (`+8`) to the mark
/// (`+0xc`) and returns the loaded word (sign-extended, as the `lw` result).
pub fn libmpeg_work_area_mark(c: &mut Cpu, pool: u32) -> u64 {
    let cursor = c.lw(pool.wrapping_add(POOL_CURSOR));
    c.sw(pool.wrapping_add(POOL_MARK), cursor);
    cursor
}

fn a_libmpeg_work_area_mark(c: &mut Cpu) {
    let pool = arg(c, 0);
    let v = libmpeg_work_area_mark(c, pool);
    c.g[V0][0] = v;
    ret(c);
}

// --- libmpeg_WorkAreaRestore (0x00402d78). ----------------------------------------------------

/// `int libmpeg_WorkAreaRestore(Pool* pool)` (0x402d78): rewinds the cursor (`+8`) to the mark
/// (`+0xc`) and returns the loaded word (sign-extended, as the `lw` result).
pub fn libmpeg_work_area_restore(c: &mut Cpu, pool: u32) -> u64 {
    let mark = c.lw(pool.wrapping_add(POOL_MARK));
    c.sw(pool.wrapping_add(POOL_CURSOR), mark);
    mark
}

fn a_libmpeg_work_area_restore(c: &mut Cpu) {
    let pool = arg(c, 0);
    let v = libmpeg_work_area_restore(c, pool);
    c.g[V0][0] = v;
    ret(c);
}

// --- libmpeg_WorkAreaAlloc (0x00402d88). ------------------------------------------------------

/// `void* libmpeg_WorkAreaAlloc(Mpeg* dec, Pool* pool, u32 size, u32 align)` (0x402d88): bump
/// allocates `size` bytes at the next `align` boundary from the pool's cursor, checks the block
/// against `base + size` exactly as the old signed-extended words compare, advances the cursor
/// on success, and on overflow reports `WORK_AREA_MSG` through `libmpeg_Error` and returns 0.
pub fn libmpeg_work_area_alloc(
    c: &mut Cpu,
    dec_full: u64,
    pool: u32,
    size: u32,
    align: u32,
) -> R<u64> {
    let cursor = c.lw(pool.wrapping_add(POOL_CURSOR)) as u32;
    let pool_size = c.lw(pool.wrapping_add(POOL_SIZE)) as u32;
    let base = c.lw(pool.wrapping_add(POOL_BASE)) as u32;
    let aligned_minus_one = cursor.wrapping_add(align).wrapping_sub(1);
    let quotient = if align == 0 {
        u32::MAX
    } else {
        aligned_minus_one / align
    };
    let block_start = quotient.wrapping_mul(align);
    let pool_end = base.wrapping_add(pool_size);
    let block_end = block_start.wrapping_add(size);
    if sx(pool_end) < sx(block_end) {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(WORK_AREA_MSG), 0, 0, 0, 0, 0, 0],
        )?;
        Ok(0)
    } else {
        c.sw(pool.wrapping_add(POOL_CURSOR), block_end as u64);
        Ok(sx(block_start))
    }
}

fn a_libmpeg_work_area_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let dec = arg64(c, 0);
    let pool = arg(c, 1);
    let size = arg(c, 2);
    let align = arg(c, 3);
    let r = libmpeg_work_area_alloc(c, dec, pool, size, align);
    done_u64(c, ra, r);
}

// --- __kernel_rem_pio2f (0x0040ec58). ---------------------------------------------------------

/// `init_jk[] = {4, 7, 9}` (0x4995e8): the number of terms per precision; `init_jk[3]` is the
/// zero word after it.
const INIT_JK: u32 = 0x0049_95e8;
/// `PIo2[]` (0x4995f8): pi/2 in 8-bit pieces, as floats.
const PIO2: u32 = 0x0049_95f8;
/// Words of each of the old frame's arrays (`iq[20]`, `f[20]`, `fq[20]`, `q[20]`).
const CHUNKS: usize = 20;
const TWO8: FpuF32 = FpuF32(0x4380_0000);
const TWON8: FpuF32 = FpuF32(0x3b80_0000);
const EIGHTH: FpuF32 = FpuF32(0x3e00_0000);
const EIGHT: FpuF32 = FpuF32(0x4100_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);

const SIGN: u32 = 0x8000_0000;
/// `scalbnf` constants (raw PS2 floats), as in the libm unit.
const SCALBN_2POW25: u32 = 0x4c00_0000;
const SCALBN_2POWM25: u32 = 0x3300_0000;
const SCALBN_SMALL: u32 = 0x0da2_4260;
const SCALBN_BIG: u32 = 0x7149_f2ca;
const SCALBN_UNDERFLOW_SHIFT: i64 = -50000;
const SCALBN_OVERFLOW_SHIFT: i64 = 50000;

/// `copysignf(k, x) * k` (the overflow and underflow tails of `scalbnf`).
fn copysign_mul(xbits: u32, k: u32) -> FpuF32 {
    FpuF32(k & !SIGN | xbits & SIGN) * FpuF32(k)
}

/// `float scalbnf(float x, int n)` (0x40f9f8) as a pure function: `x * 2^n` by exponent surgery,
/// with the old whole-64-bit shift comparisons (`n` is the sign-extended register).
fn scalbn(x: FpuF32, n: i64) -> FpuF32 {
    let mut ix = x.0;
    let a3 = 0x7f80_0000u32;
    let mut v1 = ((ix & a3) >> 23) as i64;
    if v1 == 0 {
        if ix & 0x7fff_ffff == 0 {
            return x;
        }
        let scaled = x * FpuF32(SCALBN_2POW25);
        ix = scaled.0;
        v1 = (((ix & a3) >> 23) as i64).wrapping_sub(0x19);
        if n < SCALBN_UNDERFLOW_SHIFT {
            return scaled * FpuF32(SCALBN_SMALL);
        }
    }
    if v1 == 0xff {
        return FpuF32(ix) + FpuF32(ix);
    }
    let shifted = sx((v1 as u32).wrapping_add(n as u32)) as i64;
    if shifted >= 255 {
        return copysign_mul(ix, SCALBN_BIG);
    }
    if shifted <= 0 {
        if shifted >= -24 {
            let e = sx(shifted.wrapping_add(0x19) as u32) << 23;
            let bits = (sx(ix) & 0xffff_ffff_807f_ffffu64) | e;
            return FpuF32(bits as u32) * FpuF32(SCALBN_2POWM25);
        }
        let k = if SCALBN_OVERFLOW_SHIFT < n {
            SCALBN_BIG
        } else {
            SCALBN_SMALL
        };
        return copysign_mul(ix, k);
    }
    let e = sx(shifted as u32) << 23;
    let bits = (sx(ix) & 0xffff_ffff_807f_ffffu64) | e;
    FpuF32(bits as u32)
}

/// One of the old frame's 20-word arrays: reads out of range answer zero, writes out of range
/// are dropped (the old arrays were adjacent, so those accesses were undefined).
struct Chunks<T>([T; CHUNKS]);

impl<T: Copy + Default> Chunks<T> {
    fn new() -> Self {
        Chunks([T::default(); CHUNKS])
    }
    fn get(&self, i: i32) -> T {
        usize::try_from(i)
            .ok()
            .and_then(|i| self.0.get(i))
            .copied()
            .unwrap_or_default()
    }
    fn set(&mut self, i: i32, v: T) {
        if let Some(slot) = usize::try_from(i).ok().and_then(|i| self.0.get_mut(i)) {
            *slot = v;
        }
    }
}

/// `(float) ipio2[i]`.
fn ipio2_chunk(c: &mut Cpu, ipio2: u32, i: i32) -> FpuF32 {
    FpuF32::from_i32(c.lw(ipio2.wrapping_add((i as u32) << 2)) as u32 as i32)
}

/// `sum over j = 0..=jx of x[j] * f[base - j]`, from `fw = 0`, in this order.
fn x_dot(c: &mut Cpu, x: u32, jx: i32, f: &Chunks<FpuF32>, base: i32) -> FpuF32 {
    let mut fw = FpuF32::ZERO;
    for j in 0..=jx {
        let xj = FpuF32(c.lw(x.wrapping_add((j as u32) << 2)) as u32);
        fw = fw + xj * f.get(base.wrapping_sub(j));
    }
    fw
}

/// `int __kernel_rem_pio2f(float* x, float* y, int e0, int nx, int prec, const int* ipio2)`
/// (0x40ec58): fdlibm's reduction of a huge float by pi/2. `x[0..nx]` are the argument's 8-bit
/// chunks (`x[0] * 2^e0` the leading one); their product with the 2/pi chunks in `ipio2` is
/// distilled into 8-bit integers (adding terms while the fraction comes out all zero), the
/// fraction is multiplied by pi/2 and folded into `y[]` (one float for prec 0, two for 1 and 2,
/// three for 3; nothing for others). Returns `n & 7`, the quadrant.
///
/// Native: no frame, owned arrays. Left out on purpose: cycle charges, event delivery at the
/// loop back edges, every register. Recomputation stops when the arrays are full (the old body
/// would have written past them).
pub fn kernel_rem_pio2f(
    c: &mut Cpu,
    x: u32,
    y: u32,
    e0: i32,
    nx: i32,
    prec: i32,
    ipio2: u32,
) -> u32 {
    let jk = c.lw(INIT_JK.wrapping_add((prec as u32) << 2)) as u32 as i32;
    let jp = jk;
    let jx = nx.wrapping_sub(1);
    // jv = (e0 - 3) / 8 rounded toward zero, at least 0.
    let jv = (e0.wrapping_sub(3) / 8).max(0);
    let mut q0 = e0.wrapping_sub(jv.wrapping_add(1).wrapping_mul(8));
    let last = CHUNKS as i32 - 1;

    // f[0..=jx+jk]: the ipio2 chunks the products use.
    let mut f = Chunks::<FpuF32>::new();
    let mut j = jv.wrapping_sub(jx);
    for i in 0..=jx.wrapping_add(jk).min(last) {
        let v = if j < 0 {
            FpuF32::ZERO
        } else {
            ipio2_chunk(c, ipio2, j)
        };
        f.set(i, v);
        j = j.wrapping_add(1);
    }
    // q[0..=jk]: x * f products.
    let mut q = Chunks::<FpuF32>::new();
    for i in 0..=jk.min(last) {
        let fw = x_dot(c, x, jx, &f, jx.wrapping_add(i));
        q.set(i, fw);
    }

    let mut jz = jk;
    let mut iq = Chunks::<i32>::new();
    let mut n;
    let mut ih;
    let mut z;
    loop {
        // Distill q[] into iq[] reversingly.
        z = q.get(jz);
        let mut i = 0;
        let mut j = jz;
        while j > 0 {
            let fw = FpuF32::from_i32((TWON8 * z).to_i32());
            iq.set(i, (z - TWO8 * fw).to_i32());
            z = q.get(j - 1) + fw;
            i += 1;
            j -= 1;
        }
        // n and ih.
        z = scalbn(z, q0 as i64);
        z = z - floor(z * EIGHTH) * EIGHT;
        n = z.to_i32();
        z = z - FpuF32::from_i32(n);
        ih = 0;
        if q0 > 0 {
            let top = iq.get(jz - 1);
            let shift = 8i32.wrapping_sub(q0) as u32;
            let i = top.wrapping_shr(shift);
            n = n.wrapping_add(i);
            let top = top.wrapping_sub(i.wrapping_shl(shift));
            ih = top.wrapping_shr(7i32.wrapping_sub(q0) as u32);
            iq.set(jz - 1, top);
        } else if q0 == 0 {
            ih = iq.get(jz - 1) >> 8;
        } else if HALF.le(z) {
            ih = 2;
        }
        // q > 0.5: n += 1 and the chunks become 1 - q.
        if ih > 0 {
            n = n.wrapping_add(1);
            let mut carry = false;
            for i in 0..jz {
                let j = iq.get(i);
                if !carry {
                    if j != 0 {
                        carry = true;
                        iq.set(i, 0x100 - j);
                    }
                } else {
                    iq.set(i, 0xff - j);
                }
            }
            if q0 > 0 {
                match q0 {
                    1 => iq.set(jz - 1, iq.get(jz - 1) & 0x7f),
                    2 => iq.set(jz - 1, iq.get(jz - 1) & 0x3f),
                    _ => {}
                }
            }
            if ih == 2 {
                z = FpuF32::ONE - z;
                if carry {
                    z = z - scalbn(FpuF32::ONE, q0 as i64);
                }
            }
        }
        // Recompute with more terms when the fraction is zero and the low chunks are too.
        if z.eq_s(FpuF32::ZERO) {
            let mut bits = 0;
            let mut i = jz - 1;
            while i >= jk.max(0) {
                bits |= iq.get(i);
                i -= 1;
            }
            if bits == 0 {
                // k = the number of terms needed.
                let mut k = 1;
                while jk - k >= 0 && iq.get(jk - k) == 0 {
                    k += 1;
                }
                if jz + k > last {
                    break;
                }
                for i in jz + 1..=jz + k {
                    let v = ipio2_chunk(c, ipio2, jv.wrapping_add(i));
                    f.set(jx.wrapping_add(i), v);
                    let fw = x_dot(c, x, jx, &f, jx.wrapping_add(i));
                    q.set(i, fw);
                }
                jz += k;
                continue;
            }
        }
        break;
    }

    // Chop off zero terms, or break z into 8-bit chunks.
    if z.eq_s(FpuF32::ZERO) {
        jz -= 1;
        q0 -= 8;
        while jz >= 0 && iq.get(jz) == 0 {
            jz -= 1;
            q0 -= 8;
        }
    } else {
        z = scalbn(z, q0.wrapping_neg() as i64);
        if TWO8.le(z) {
            let fw = FpuF32::from_i32((z * TWON8).to_i32());
            iq.set(jz, (z - fw * TWO8).to_i32());
            jz += 1;
            q0 += 8;
            iq.set(jz, fw.to_i32());
        } else {
            iq.set(jz, z.to_i32());
        }
    }

    // Convert the integer chunks to floats: q[i] = 2^q0 * 2^(-8(jz-i)) * iq[i].
    let mut fw = scalbn(FpuF32::ONE, q0 as i64);
    let mut i = jz;
    while i >= 0 {
        q.set(i, fw * FpuF32::from_i32(iq.get(i)));
        fw = fw * TWON8;
        i -= 1;
    }

    // fq[jz - i] = sum of PIo2[k] * q[i + k], k = 0..=min(jp, jz - i).
    let mut fq = Chunks::<FpuF32>::new();
    let mut i = jz;
    while i >= 0 {
        let mut fw = FpuF32::ZERO;
        let mut k = 0;
        while jp >= 0 && k <= jp && k <= jz - i {
            let pio2 = FpuF32(c.lw(PIO2.wrapping_add((k as u32) << 2)) as u32);
            fw = fw + pio2 * q.get(i + k);
            k += 1;
        }
        fq.set(jz - i, fw);
        i -= 1;
    }

    // Compress fq[] into y[].
    let signed = |v: FpuF32| if ih == 0 { v } else { -v };
    match prec {
        0 => {
            let mut fw = FpuF32::ZERO;
            for i in (0..=jz).rev() {
                fw = fw + fq.get(i);
            }
            c.sw(y, signed(fw).0 as u64);
        }
        1 | 2 => {
            let mut fw = FpuF32::ZERO;
            for i in (0..=jz).rev() {
                fw = fw + fq.get(i);
            }
            c.sw(y, signed(fw).0 as u64);
            fw = fq.get(0) - fw;
            for i in 1..=jz {
                fw = fw + fq.get(i);
            }
            c.sw(y.wrapping_add(4), signed(fw).0 as u64);
        }
        3 => {
            // Two renormalising passes, then the sum of the tail.
            for stop in [0, 1] {
                let mut i = jz;
                while i > stop {
                    let fw = fq.get(i - 1) + fq.get(i);
                    fq.set(i, fq.get(i) + (fq.get(i - 1) - fw));
                    fq.set(i - 1, fw);
                    i -= 1;
                }
            }
            let mut fw = FpuF32::ZERO;
            for i in (2..=jz).rev() {
                fw = fw + fq.get(i);
            }
            c.sw(y, signed(fq.get(0)).0 as u64);
            c.sw(y.wrapping_add(4), signed(fq.get(1)).0 as u64);
            c.sw(y.wrapping_add(8), signed(fw).0 as u64);
        }
        _ => {}
    }
    (n & 7) as u32
}

fn a_kernel_rem_pio2f(c: &mut Cpu) {
    let r = kernel_rem_pio2f(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2) as i32,
        arg(c, 3) as i32,
        arg(c, 4) as i32,
        arg(c, 5),
    );
    set_ret(c, r);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_ec58, a_kernel_rem_pio2f, "__kernel_rem_pio2f"),
    (
        0x0040_2c30,
        a_libmpeg_dispatch_callback,
        "libmpeg_DispatchCallback",
    ),
    (
        0x0040_2c80,
        a_libmpeg_callback_nodata,
        "libmpeg_CallbackNodata",
    ),
    (
        0x0040_2d50,
        a_libmpeg_work_area_init,
        "libmpeg_WorkAreaInit",
    ),
    (
        0x0040_2d68,
        a_libmpeg_work_area_mark,
        "libmpeg_WorkAreaMark",
    ),
    (
        0x0040_2d78,
        a_libmpeg_work_area_restore,
        "libmpeg_WorkAreaRestore",
    ),
    (
        0x0040_2d88,
        a_libmpeg_work_area_alloc,
        "libmpeg_WorkAreaAlloc",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_2`).
    const GATE: u32 = DATA + 0x45b0;
    const MAGIC: u32 = 0x5e31_0019;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG: u32 = F + 0x20;
    const CFG_ERROR_RET: u32 = CFG;
    const CFG_DISPATCH_RET: u32 = CFG + 0x08;
    const CFG_UNWIND: u32 = CFG + 0x10;
    const CFG_JOURNAL_A2: u32 = CFG + 0x14;
    const JOURNAL: u32 = F + 0x40;
    const JOURNAL_CB: u32 = F + 0x60;
    const AREA: u32 = F + 0x100;
    const MPEG: u32 = F + 0x200;
    const SYS: u32 = F + 0x300;
    const CB: u32 = F + 0x400;
    const POOL: u32 = F + 0x500;
    const DEC: u32 = F + 0x600;

    const ENTRY_DISPATCH: u32 = 0x0040_2c30;
    const ENTRY_CALLBACK_NODATA: u32 = 0x0040_2c80;
    const ENTRY_INIT: u32 = 0x0040_2d50;
    const ENTRY_MARK: u32 = 0x0040_2d68;
    const ENTRY_RESTORE: u32 = 0x0040_2d78;
    const ENTRY_ALLOC: u32 = 0x0040_2d88;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0012_3450u32.wrapping_add(4 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write64(CFG_ERROR_RET, 0);
        c.bus.write64(CFG_DISPATCH_RET, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(CFG_JOURNAL_A2, 0);
        c.bus.write64(JOURNAL, 0);
        c.bus.write64(JOURNAL + 8, 0);
        c.bus.write64(JOURNAL_CB, 0);
        c.bus.write64(JOURNAL_CB + 8, 0);
        c.bus.write64(JOURNAL_CB + 16, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_error),
                ssx3_ee::s15::f_004034a8__generated,
            );
        }
        c.bus.write64(JOURNAL, c.g[A0][0]);
        c.bus.write64(JOURNAL + 8, c.g[A1][0]);
        if c.bus.read32(CFG_JOURNAL_A2) != 0 {
            c.bus.write64(JOURNAL_CB + 16, c.g[A2][0]);
        }
        c.g[V0][0] = c.bus.read64(CFG_ERROR_RET);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_dispatch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dispatch),
                ssx3_ee::s15::f_00402c30__generated,
            );
        }
        let record = c.g[A1][0] as u32;
        let record_val = c.bus.read32(record);
        c.bus.write32(JOURNAL_CB, record_val);
        c.bus.write64(JOURNAL_CB + 8, c.g[A0][0]);
        c.bus.write64(JOURNAL_CB + 16, c.g[A1][0]);
        c.g[V0][0] = c.bus.read64(CFG_DISPATCH_RET);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C30),
                fake_dispatch,
                prev_cell(fake_dispatch),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
                fake_error,
                prev_cell(fake_error),
            );
        });
    }

    // --- libmpeg_DispatchCallback. -------------------------------------------------------------
    // Branches reached: mpeg null (whole-register zero) / nonzero (low pointer plus high bits);
    // system pointer at mpeg+0x40 zero / nonzero; callback index 0..3 and its high bits wrapping
    // out of `index << 3`; entry function zero (skip) / nonzero; callback target either a
    // synthesized missing function (fake miss answer) or the gated libmpeg_Error fake (whole
    // 64-bit return and argument journal); callback entry argument sign-extended; callback
    // unwinding (seed % 11 == 0) and normal return; whole `v0` returned. Not reached: a real
    // callback body (all callback targets are fakes).

    pair64!(
        old_dispatch_callback,
        new_dispatch_callback,
        ssx3_ee::s15::f_00402c30__generated,
        a_libmpeg_dispatch_callback
    );

    #[test]
    fn libmpeg_dispatch_callback_boundary() {
        install_fakes();
        fakes::boundary(
            old_dispatch_callback,
            new_dispatch_callback,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_DISPATCH);
                let cb_ret = match seed % 5 {
                    0 => 0,
                    1 => 0x8000_0000_0000_0001,
                    2 => u64::MAX,
                    _ => full64(&mut r),
                };
                c.bus.write64(CFG_ERROR_RET, cb_ret);
                c.bus.write32(CFG_JOURNAL_A2, 1);
                c.bus.write32(CFG_UNWIND, (seed % 11 == 0) as u32);
                // System block and callback entries.
                let sys_word = if seed % 7 == 0 { 0 } else { SYS };
                for j in 0..6u32 {
                    let fn_word = match (seed / 6 + j) % 5 {
                        0 => 0,
                        1 | 2 => LIBMPEG_ERROR,
                        _ => fakes::FAKE,
                    };
                    let arg_word = match (seed + j) % 6 {
                        0 => 0,
                        1 => 0x8000_0000,
                        2 => 0xffff_ffff,
                        3 => 0x7fff_ffff,
                        _ => r.next_u32(),
                    };
                    c.bus.write32(
                        SYS.wrapping_add(CB_ENTRY_STRIDE.wrapping_mul(j))
                            .wrapping_add(CB_FN),
                        fn_word,
                    );
                    c.bus.write32(
                        SYS.wrapping_add(CB_ENTRY_STRIDE.wrapping_mul(j))
                            .wrapping_add(CB_ARG),
                        arg_word,
                    );
                }
                let low_idx = (seed / 2) % 4;
                let index = if seed % 9 == 0 {
                    0x2000_0000 | low_idx
                } else {
                    low_idx
                };
                c.bus.write32(CB, index);
                let mpeg_full = if seed % 8 == 0 {
                    0
                } else {
                    high_bits(&mut r, seed) | MPEG as u64
                };
                c.bus.write32(MPEG.wrapping_add(MPEG_SYS), sys_word);
                let cb_full = high_bits(&mut r, seed / 3) | CB as u64;
                c.g[A0][0] = mpeg_full;
                c.g[A1][0] = cb_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- libmpeg_CallbackNodata. ---------------------------------------------------------------
    // Branch: dispatch callback called with (whole incoming a0, stack record pointer), record
    // word 1, returning 1; and the dispatch fake unwinding (seed % 6 == 0) leaving the early
    // return and the fake's whole `v0`. Incoming a1..a3 are not arguments of the callee.

    pair64!(
        old_callback_nodata,
        new_callback_nodata,
        ssx3_ee::s15::f_00402c80__generated,
        a_libmpeg_callback_nodata
    );

    #[test]
    fn libmpeg_callback_nodata_boundary() {
        install_fakes();
        fakes::boundary(old_callback_nodata, new_callback_nodata, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CALLBACK_NODATA);
            c.bus.write64(CFG_DISPATCH_RET, full64(&mut r));
            c.bus.write32(CFG_UNWIND, (seed % 6 == 0) as u32);
            let mpeg_full = match seed % 5 {
                0 => 0,
                1 => MPEG as u64,
                2 => 0xdead_beef_0000_0000u64 | MPEG as u64,
                3 => 0xffff_ffff_0000_0000u64 | MPEG as u64,
                _ => full64(&mut r),
            };
            c.g[A0][0] = mpeg_full;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- libmpeg_WorkAreaInit / Mark / Restore. ------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Init: pool
    // base/size/high argument bits, fixed and scattered pool addresses, v0 preserved. Mark and
    // Restore: cursor/mark random signed words, loaded word returned whole (sign-extended) and
    // stored low 32 bits at the sibling field.

    pair64!(
        old_work_area_init,
        new_work_area_init,
        ssx3_ee::s15::f_00402d50__generated,
        a_libmpeg_work_area_init
    );
    pair64!(
        old_work_area_mark,
        new_work_area_mark,
        ssx3_ee::s15::f_00402d68__generated,
        a_libmpeg_work_area_mark
    );
    pair64!(
        old_work_area_restore,
        new_work_area_restore,
        ssx3_ee::s15::f_00402d78__generated,
        a_libmpeg_work_area_restore
    );

    #[test]
    fn libmpeg_work_area_init_boundary() {
        fakes::boundary_mapped(
            old_work_area_init,
            new_work_area_init,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_INIT);
                let pool = AREA + 0x10 * (seed % 4);
                for i in 0..8u32 {
                    c.bus.write32(pool + 4 * i, r.next_u32());
                }
                let base = r.next_u32();
                let size = r.next_u32();
                c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | base as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | size as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn libmpeg_work_area_mark_boundary() {
        fakes::boundary_mapped(
            old_work_area_mark,
            new_work_area_mark,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_MARK);
                let pool = AREA + 0x10 * (seed % 4);
                for i in 0..8u32 {
                    c.bus.write32(pool + 4 * i, r.next_u32());
                }
                let cursor = match seed % 4 {
                    0 => 0x8000_0000,
                    1 => 0x7fff_ffff,
                    2 => r.next_u32() & 0xffff_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(pool + POOL_CURSOR, cursor);
                c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn libmpeg_work_area_restore_boundary() {
        fakes::boundary_mapped(
            old_work_area_restore,
            new_work_area_restore,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESTORE);
                let pool = AREA + 0x10 * (seed % 4);
                for i in 0..8u32 {
                    c.bus.write32(pool + 4 * i, r.next_u32());
                }
                let mark = match seed % 4 {
                    0 => 0x8000_0000,
                    1 => 0x7fff_ffff,
                    2 => r.next_u32() & 0xffff_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(pool + POOL_MARK, mark);
                c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_WorkAreaAlloc. -----------------------------------------------------------------
    // Branches reached: align 0 (quotient all ones but product zero), align 1/2/4/8/16, block
    // fits vs overflows the pool end, wrapping 32-bit pool end/block end and the sign-extended
    // comparison shape (negative high-bit pool end); error call with dec/msg (normal return 0)
    // and the gated libmpeg_Error fake unwinding (seed % 11 == 0); success advances cursor and
    // returns whole sign-extended block start.

    pair64!(
        old_work_area_alloc,
        new_work_area_alloc,
        ssx3_ee::s15::f_00402d88__generated,
        a_libmpeg_work_area_alloc
    );

    #[test]
    fn libmpeg_work_area_alloc_boundary() {
        install_fakes();
        fakes::boundary(old_work_area_alloc, new_work_area_alloc, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ALLOC);
            c.bus.write64(CFG_ERROR_RET, full64(&mut r));
            c.bus.write32(CFG_JOURNAL_A2, 0);
            c.bus.write32(CFG_UNWIND, (seed % 11 == 0) as u32);
            let (base, size, cursor, align) = match seed % 12 {
                0 => (0, 0x100, 0x200, 0x10),
                1 => (0, 0x100, 0x200, 1),
                2 => (0x1000, 0x100, 0, 4),
                3 => (0x1000, 0x100, 0x200, 0x10),
                4 => (0x8000_0000, 0x100, 0x8000_0000, 1),
                5 => (0x8000_0000, 0x100, 0, 1),
                6 => (0x7fff_ff00, 0x200, 0x100, 0x10),
                7 => (0, 0xffff_ffff, 0, 1),
                8 => (0, 0x10, 0x100, 0x10),
                9 => (0x1000, 0x100, 0, 0),
                10 => (0x1000, 0x100, 0x23f, 0x40),
                _ => (
                    r.next_u32(),
                    r.next_u32() & 0x3ff,
                    r.next_u32() & 0x3ff,
                    1 << (r.next_u32() % 5),
                ),
            };
            c.bus.write32(POOL + POOL_BASE, base);
            c.bus.write32(POOL + POOL_SIZE, size);
            c.bus.write32(POOL + POOL_CURSOR, cursor);
            c.bus.write32(POOL + POOL_MARK, r.next_u32());
            let dec_full = match seed % 5 {
                0 => 0,
                1 => DEC as u64,
                2 => 0xdead_beef_0000_0000u64 | DEC as u64,
                3 => u64::MAX,
                _ => full64(&mut r),
            };
            c.g[A0][0] = dec_full;
            c.g[A1][0] = high_bits(&mut r, seed) | POOL as u64;
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | size as u64;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | align as u64;
        });
    }

    // --- __kernel_rem_pio2f. --------------------------------------------------------------------
    // The old body calls `scalbnf` and `floorf` by address; the typed side computes both in
    // Rust, so the old side runs them folded (gated by `GATE + 4`, real code, unrecorded) and no
    // call is compared. Fixture: the image's real `init_jk`, `PIo2` and 2/pi tables (`elf_image`),
    // the stack window zeroed so both sides read the same words, prec 0/1/2, nx 1..=3, `x`
    // chunks 0..=255 (the leading one odd), random exponents `e0` in 0..120 (q0 below, at and
    // above zero; `ih` 0, 1 and 2, carry, the q0 = 1/2 masks, z >= 256 splits) and, for a third of
    // the seeds, a zero-prefixed 2/pi table with an exponent giving q0 in 0..=2, which makes the
    // fraction exactly zero and takes the recompute (k scan, extra terms) and chop arms.
    // Not reached on purpose: prec 3 (`init_jk[3] == 0`) and `jz < 0` after chop, where the old
    // body reads words below its frame or the neighbouring arrays; so the prec 3 fold is not
    // compared either.

    const KR_X: u32 = F + 0x1000;
    const KR_Y: u32 = F + 0x1100;
    const KR_IPIO2: u32 = F + 0x1200;
    const KR_TWO_OVER_PI: u32 = 0x0049_9228;
    const KR_TWO_OVER_PI_WORDS: u32 = 66;
    const ENTRY_KREM: u32 = 0x0040_ec58;

    fn fold_scalbnf(c: &mut Cpu) {
        if c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_scalbnf),
                ssx3_ee::s15::f_0040f9f8__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_0040f9f8__generated);
    }

    fn fold_floorf(c: &mut Cpu) {
        if c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_floorf),
                ssx3_ee::s15::f_0040f8e8__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_0040f8e8__generated);
    }

    fn install_krem_folds() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040F9F8),
                fold_scalbnf,
                prev_cell(fold_scalbnf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040F8E8),
                fold_floorf,
                prev_cell(fold_floorf),
            );
        });
    }

    pair64!(
        old_kernel_rem_pio2f,
        new_kernel_rem_pio2f,
        ssx3_ee::s15::f_0040ec58__generated,
        a_kernel_rem_pio2f
    );

    #[test]
    fn kernel_rem_pio2f_boundary() {
        install_krem_folds();
        fakes::boundary_mapped(
            old_kernel_rem_pio2f,
            new_kernel_rem_pio2f,
            162,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_KREM);
                elf_image(c);
                let sp = crate::difftest::SP;
                for a in (sp - 0x400..sp).step_by(4) {
                    c.bus.write32(a, 0);
                }
                c.bus.write32(GATE + 4, MAGIC);
                let prec = [2u32, 1, 0][((seed / 3) % 3) as usize];
                let nx = 1 + (seed / 9) % 3;
                let zero_prefix = seed % 3 == 2;
                let jv = 1 + r.next_u32() % 6;
                let e0 = if zero_prefix {
                    8 * jv + 8 + r.next_u32() % 3
                } else {
                    r.next_u32() % 120
                };
                for j in 0..nx {
                    let v = r.next_u32() % 256;
                    let v = if j == 0 {
                        v | 1
                    } else if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        v
                    };
                    c.bus.write32(KR_X + 4 * j, (v as f32).to_bits());
                }
                for i in 0..KR_TWO_OVER_PI_WORDS {
                    let w = c.bus.read32(KR_TWO_OVER_PI + 4 * i);
                    c.bus.write32(KR_IPIO2 + 4 * i, w);
                }
                if zero_prefix {
                    for i in 0..=jv {
                        c.bus.write32(KR_IPIO2 + 4 * i, 0);
                    }
                    let w = c.bus.read32(KR_IPIO2 + 4 * (jv + 1));
                    c.bus.write32(KR_IPIO2 + 4 * (jv + 1), w | 1);
                }
                for i in 0..4 {
                    c.bus.write32(KR_Y + 4 * i, 0xa5a5_a5a5);
                }
                c.g[A0][0] = KR_X as u64;
                c.g[A1][0] = KR_Y as u64;
                c.g[A2][0] = e0 as u64;
                c.g[A3][0] = nx as u64;
                c.g[T0][0] = prec as u64;
                c.g[T1][0] = KR_IPIO2 as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
