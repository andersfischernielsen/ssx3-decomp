//! `misc_14` (`misc`), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-misc-14`): the BSD libc `qsort`, `HUFF_about` and the big-endian byte load
//! `HUFF_GetBigEndian`, in list order.
//!
//! Guest memory and the game's constant records stay in guest RAM at their real layouts,
//! reached through the named offsets below. Calls into code that is still register-level
//! (`EA_MemAllocNamed`, `memset`, `qsort`'s comparator and its recursive self-call) stay
//! `gcall`/`call_ptr` calls by address so the call logs match the generated bodies'. `qsort`
//! reproduces BSD 4.4's partition byte for byte: insertion sort under 7 elements, median of
//! three (of three medians of three above 40), the equal-element gather at both ends, the
//! no-swap insertion fallback, the two vecswaps and the left-recursion / right-loop tail.
//! Elements are swapped in 8-byte units when the array and `es` are 8-aligned (`es == 8`
//! inline) and one byte at a time otherwise.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, event back-edge delivery timing (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due), and stale argument registers for callees that
//! ignore them. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemAllocNamed(size, name, flags, alignment)` (0x0031_7d70).
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `memset(dst, value, len)` (0x0041_6210).
const MEMSET: u32 = 0x0041_6210;

// --- HUFF_about globals and record fields. -----------------------------------------------------

/// The allocation name passed to `EA_MemAllocNamed`.
const HUFF_ABOUT_ALLOC_NAME: u32 = 0x0048_65c8;
/// The author string (18 bytes: 8 + 8 + 2) and description (12 bytes: 8 + 4).
const HUFF_ABOUT_AUTHOR: u32 = 0x0048_65d8;
const HUFF_ABOUT_DESC: u32 = 0x0048_65f0;
/// The 5-byte version string (4 + 1) at 0x004a_3980.
const HUFF_ABOUT_VERSION_STR: u32 = 0x004a_3980;
/// The 4-byte short type string and 8-byte long type string.
const HUFF_ABOUT_SHORT_TYPE_STR: u32 = 0x004a_3988;
const HUFF_ABOUT_LONG_TYPE_STR: u32 = 0x004a_3990;

/// `sCodexAbout_HUFF` (132 bytes).
const HUFF_ABOUT_RECORD: u32 = 0x84;
const ABOUT_SIGNATURE: u32 = 0x00;
const ABOUT_SIZE: u32 = 0x04;
const ABOUT_VERSION: u32 = 0x08;
const ABOUT_FLAGS: u32 = 0x0c;
const ABOUT_F14: u32 = 0x14;
const ABOUT_F18: u32 = 0x18;
const ABOUT_F1C: u32 = 0x1c;
const ABOUT_F20: u32 = 0x20;
const ABOUT_AUTHOR: u32 = 0x24;
const ABOUT_VERSION_STR: u32 = 0x44;
const ABOUT_SHORT_TYPE_STR: u32 = 0x4c;
const ABOUT_LONG_TYPE_STR: u32 = 0x54;
const ABOUT_DESC: u32 = 0x64;
const HUFF_SIGNATURE: u32 = 0x4855_4646; // 'HUFF'
const HUFF_ABOUT_SIZE: u32 = 132;
const HUFF_ABOUT_VERSION: u32 = 100;
const HUFF_ABOUT_FLAG_BITS: u32 = 0x0000_000f;

// --- Shared helpers. ---------------------------------------------------------------------------

/// Writes `v` little-endian to `dst` byte by byte (the old unaligned `sdl`/`sdr` pairs).
fn write_le64(c: &mut Cpu, dst: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(dst.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

// --- qsort (0x0041_8ef8). ----------------------------------------------------------------------

/// The 32-bit low product of `a * b`, sign-extended as the old `mult` leaves it.
fn qsort_mul(a: u32, b: u32) -> u32 {
    a.wrapping_mul(b)
}

/// A 32-bit wrapping difference sign-extended to 64 bits, as `addu`/`subu` leave it.
fn sub_sx(a: u32, b: u32) -> u64 {
    sx(a.wrapping_sub(b))
}

/// `cmp(a0, a1)` through the comparator pointer, returning the whole 64-bit `v0` the old body
/// compares. Only `a0` and `a1` are passed; `a2`/`a3` are zeroed so the call log keeps the
/// comparator's real two-argument contract.
fn qsort_cmp(c: &mut Cpu, cmp: u32, a: u32, b: u32) -> R<i64> {
    c.g[A0][0] = sx(a);
    c.g[A1][0] = sx(b);
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, cmp, JOB_RA)?;
    Ok(c.g[V0][0] as i64)
}

/// The inlined `swapfunc` in one unit: exchange `n` 8-byte dwords or bytes at `p` and `q`,
/// advancing both. The old loop is a do-while (count zero still exchanges one unit).
fn qsort_swap_loop(c: &mut Cpu, mut p: u32, mut q: u32, mut n: u32, wide: bool) {
    loop {
        if wide {
            let vq = c.ld(q);
            n = n.wrapping_sub(1);
            let vp = c.ld(p);
            c.sd(p, vq);
            c.sd(q, vp);
            p = p.wrapping_add(8);
            q = q.wrapping_add(8);
        } else {
            let vq = c.lbu(q);
            n = n.wrapping_sub(1);
            let vp = c.lb(p);
            c.sb(p, vq);
            c.sb(q, vp);
            p = p.wrapping_add(1);
            q = q.wrapping_add(1);
        }
        if (n as i32) <= 0 {
            return;
        }
    }
}

/// One element swap: inline 8-byte copy for `swaptype == 0` (`es == 8`, aligned), dword loop
/// for `swaptype < 2`, byte loop otherwise.
fn qsort_swap_elem(c: &mut Cpu, swaptype: u32, es: u32, p: u32, q: u32) {
    if swaptype == 0 {
        let vq = c.ld(q);
        let vp = c.ld(p);
        c.sd(p, vq);
        c.sd(q, vp);
    } else if swaptype < 2 {
        qsort_swap_loop(c, p, q, es >> 3, true);
    } else {
        qsort_swap_loop(c, p, q, es, false);
    }
}

/// `vecswap(a, b, bytes)`: exchange `bytes` bytes (nothing when non-positive).
fn qsort_vecswap(c: &mut Cpu, swaptype: u32, a: u32, b: u32, bytes: i64) {
    if bytes <= 0 {
        return;
    }
    if swaptype < 2 {
        qsort_swap_loop(c, a, b, (bytes as u32) >> 3, true);
    } else {
        qsort_swap_loop(c, a, b, bytes as u32, false);
    }
}

/// `med3(a, b, c)`: the median of three elements, in the exact compare order of the old body.
fn qsort_med3(c: &mut Cpu, cmp: u32, a: u32, b: u32, cc: u32) -> R<u32> {
    if qsort_cmp(c, cmp, a, b)? >= 0 {
        if qsort_cmp(c, cmp, b, cc)? > 0 {
            Ok(b)
        } else if qsort_cmp(c, cmp, a, cc)? < 0 {
            Ok(a)
        } else {
            Ok(cc)
        }
    } else if qsort_cmp(c, cmp, b, cc)? < 0 {
        Ok(b)
    } else if qsort_cmp(c, cmp, a, cc)? < 0 {
        Ok(cc)
    } else {
        Ok(a)
    }
}

/// The insertion sort `for (pm = base + es; pm < end; pm += es) for (pl = pm;
/// pl > base && cmp(pl - es, pl) > 0; pl -= es) swap(pl, pl - es);`.
fn qsort_insertion(
    c: &mut Cpu,
    cmp: u32,
    swaptype: u32,
    es: u32,
    base: u32,
    start: u32,
    end: u32,
) -> R<()> {
    let mut pm = start;
    while sx(pm) < sx(end) {
        let mut pl = pm;
        loop {
            let above_base = sx(base) < sx(pl);
            let prev = pl.wrapping_sub(es);
            if !above_base {
                break;
            }
            let r = qsort_cmp(c, cmp, prev, pl)?;
            if r <= 0 {
                break;
            }
            qsort_swap_elem(c, swaptype, es, pl, prev);
            pl = prev;
        }
        pm = pm.wrapping_add(es);
    }
    Ok(())
}

/// `void qsort(void* base, int n, int es, int (*cmp)(const void*, const void*))` (0x418ef8):
/// the BSD 4.4 libc quicksort. Returns the low word of the `v0` the old body leaves (the
/// `es >> 3` of the skipped-insertion paths, zero otherwise).
pub fn libc_qsort(c: &mut Cpu, base0: u32, n0: u32, es: u32, cmp: u32) -> R<u32> {
    let mut base = base0;
    let mut n = n0;
    loop {
        // SWAPINIT
        let swaptype = if base & 7 != 0 {
            2
        } else if es & 7 != 0 {
            2
        } else if es ^ 8 != 0 {
            1
        } else {
            0
        };
        let n_se = sx(n);
        let small = n_se < 7;
        if small {
            let start = base.wrapping_add(es);
            let end = base.wrapping_add(qsort_mul(n, es));
            if sx(start) < sx(end) {
                qsort_insertion(c, cmp, swaptype, es, base, start, end)?;
                return Ok(0);
            }
            return Ok(es >> 3);
        }

        // pm = base + (n / 2) * es; nMinus1 = n - 1; pn = base + (n - 1) * es.
        let n_minus_1 = n.wrapping_sub(1);
        let mut pm = base.wrapping_add(qsort_mul(n >> 1, es));
        let pn_med = base.wrapping_add(qsort_mul(n_minus_1, es));
        let under_8 = n_se < 8;
        if !under_8 {
            if !(n_se < 0x29) {
                // d = (n / 8) * es: pseudo-median of nine.
                let d = qsort_mul(n >> 3, es);
                let pl_d = base.wrapping_add(d);
                let pl_2d = base.wrapping_add(d.wrapping_mul(2));
                let med_pl = qsort_med3(c, cmp, base, pl_d, pl_2d)?;
                let pm_d = pm.wrapping_sub(d);
                let pm_plus = pm.wrapping_add(d);
                let med_pm = qsort_med3(c, cmp, pm_d, pm, pm_plus)?;
                let two_d = d.wrapping_mul(2);
                let pn_d = pn_med.wrapping_sub(d);
                let pn_2d = pn_med.wrapping_sub(two_d);
                let med_pn = qsort_med3(c, cmp, pn_2d, pn_d, pn_med)?;
                pm = qsort_med3(c, cmp, med_pl, med_pm, med_pn)?;
            } else {
                pm = qsort_med3(c, cmp, base, pm, pn_med)?;
            }
        }

        // swap(base, pm); pa = pb = base + es; pc = pd = base + (n - 1) * es.
        qsort_swap_elem(c, swaptype, es, base, pm);
        let mut pa = base.wrapping_add(es);
        let mut pb = pa;
        let mut pc = base.wrapping_add(qsort_mul(n_minus_1, es));
        let mut pd = pc;
        let mut swap_cnt = false;

        'partition: loop {
            // while (pb <= pc && cmp(pb, base) <= 0)
            loop {
                if pc < pb {
                    break;
                }
                let r = qsort_cmp(c, cmp, pb, base)?;
                if r > 0 {
                    break;
                }
                if r == 0 {
                    swap_cnt = true;
                    qsort_swap_elem(c, swaptype, es, pa, pb);
                    pa = pa.wrapping_add(es);
                }
                pb = pb.wrapping_add(es);
            }
            // while (pb <= pc && cmp(pc, base) >= 0)
            loop {
                if pc < pb {
                    break 'partition;
                }
                let r = qsort_cmp(c, cmp, pc, base)?;
                if r < 0 {
                    break;
                }
                if r == 0 {
                    swap_cnt = true;
                    qsort_swap_elem(c, swaptype, es, pc, pd);
                    pd = pd.wrapping_sub(es);
                }
                pc = pc.wrapping_sub(es);
            }
            // swap(pb, pc); swap_cnt = 1; pb += es; pc -= es.
            qsort_swap_elem(c, swaptype, es, pb, pc);
            swap_cnt = true;
            pb = pb.wrapping_add(es);
            pc = pc.wrapping_sub(es);
        }

        let pb_pa = sub_sx(pb, pa);
        if !swap_cnt {
            let start = base.wrapping_add(es);
            let end = base.wrapping_add(qsort_mul(n, es));
            if sx(start) < sx(end) {
                qsort_insertion(c, cmp, swaptype, es, base, start, end)?;
                return Ok(0);
            }
            return Ok(es >> 3);
        }

        // r = min(pa - base, pb - pa); vecswap(base, pb - r, r).
        let pa_base = sub_sx(pa, base);
        let saved_pb_pa = pb_pa;
        let mut r = pb_pa;
        if (pa_base as i64) < (r as i64) {
            r = pa_base;
        }
        let pd_pc = sub_sx(pd, pc);
        let pn_end = base.wrapping_add(qsort_mul(n, es));
        if (r as i64) > 0 {
            let q = pb.wrapping_sub(r as u32);
            qsort_vecswap(c, swaptype, base, q, r as i64);
        }

        // r = min(pd - pc, pn - pd - es); vecswap(pb, pn - r, r).
        let mut r2 = sub_sx(pn_end.wrapping_sub(pd), es);
        if pd_pc < r2 {
            r2 = pd_pc;
        }
        if (r2 as i64) > 0 {
            let q = pn_end.wrapping_sub(r2 as u32);
            qsort_vecswap(c, swaptype, pb, q, r2 as i64);
        }

        // if ((result = pb - pa) > es) qsort(base, result / es, es, cmp)
        if sx(es) < saved_pb_pa {
            let q = if es == 0 {
                u32::MAX
            } else {
                (saved_pb_pa as u32) / es
            };
            call_libc_qsort(c, base, q, es, cmp)?;
        }

        // if ((result = pd - pc) > es) { base = pn - result; n = result / es; goto loop; }
        if !(sx(es) < pd_pc) {
            return Ok(0);
        }
        let q = if es == 0 {
            u32::MAX
        } else {
            (pd_pc as u32) / es
        };
        base = pn_end.wrapping_sub(pd_pc as u32);
        n = q;
    }
}

// --- HUFF_about (0x002c_8348). -----------------------------------------------------------------

/// `void* HUFF_about()` (0x2c8348): allocate the 132-byte codec-about record through
/// `EA_MemAllocNamed`, clear it with `memset`, fill the `HUFF` signature, sizes, flags and
/// embedded author/version/type/description strings, and return the record (or 0 on failure).
pub fn huff_about(c: &mut Cpu) -> R<u32> {
    let ptr = gcall(
        c,
        EA_MEM_ALLOC_NAMED,
        [HUFF_ABOUT_RECORD, HUFF_ABOUT_ALLOC_NAME, 0x2000_0000, 0],
    )?;
    if ptr == 0 {
        return Ok(0);
    }
    gcall(c, MEMSET, [ptr, 0, HUFF_ABOUT_RECORD])?;

    let flags = (c.lw(ptr.wrapping_add(ABOUT_FLAGS)) as u32 | HUFF_ABOUT_FLAG_BITS) & 0xffff_ffef;
    c.sw(ptr.wrapping_add(ABOUT_SIZE), HUFF_ABOUT_SIZE as u64);
    c.sw(ptr.wrapping_add(ABOUT_VERSION), HUFF_ABOUT_VERSION as u64);
    c.sw(ptr.wrapping_add(ABOUT_FLAGS), flags as u64);
    c.sw(ptr.wrapping_add(ABOUT_F1C), 1);
    c.sw(ptr.wrapping_add(ABOUT_F14), 0);
    c.sw(ptr.wrapping_add(ABOUT_F18), 0);
    c.sw(ptr.wrapping_add(ABOUT_F20), 0);
    c.sw(ptr.wrapping_add(ABOUT_SIGNATURE), HUFF_SIGNATURE as u64);

    let short_type = c.lw(HUFF_ABOUT_SHORT_TYPE_STR) as u32;

    // 18-byte author string at +0x24.
    let author0 = c.bus.read64(HUFF_ABOUT_AUTHOR);
    write_le64(c, ptr.wrapping_add(ABOUT_AUTHOR), author0);
    let author1 = c.bus.read64(HUFF_ABOUT_AUTHOR.wrapping_add(8));
    write_le64(c, ptr.wrapping_add(ABOUT_AUTHOR + 8), author1);
    let author2 = c.lhu(HUFF_ABOUT_AUTHOR.wrapping_add(0x10));
    c.sh(ptr.wrapping_add(ABOUT_AUTHOR + 0x10), author2);

    // 5-byte version string at +0x44 (4 bytes then 1 byte).
    let version = c.lw(HUFF_ABOUT_VERSION_STR) as u32;
    c.sw(ptr.wrapping_add(ABOUT_VERSION_STR), version as u64);
    let version_byte = c.lb(HUFF_ABOUT_VERSION_STR.wrapping_add(4));
    c.sb(ptr.wrapping_add(ABOUT_VERSION_STR + 4), version_byte);

    // 4-byte short type string at +0x4c.
    c.sw(ptr.wrapping_add(ABOUT_SHORT_TYPE_STR), short_type as u64);

    // 8-byte long type string at +0x54.
    let long_type = c.bus.read64(HUFF_ABOUT_LONG_TYPE_STR);
    write_le64(c, ptr.wrapping_add(ABOUT_LONG_TYPE_STR), long_type);

    // 12-byte description at +0x64 (8 bytes then 4 bytes).
    let desc0 = c.bus.read64(HUFF_ABOUT_DESC);
    let desc1 = c.lw(HUFF_ABOUT_DESC.wrapping_add(8)) as u32;
    write_le64(c, ptr.wrapping_add(ABOUT_DESC), desc0);
    c.sw(ptr.wrapping_add(ABOUT_DESC + 8), desc1 as u64);

    Ok(ptr)
}

// --- HUFF_GetBigEndian (0x002c_8468). ----------------------------------------------------------

/// `unsigned HUFF_GetBigEndian(unsigned char* p, int n)` (0x2c8468): big-endian load of `n`
/// bytes (the 32-bit accumulator shifted left 8 and added byte by byte); 0 when `n` is 0.
pub fn huff_get_big_endian(c: &mut Cpu, p: u32, n: u32) -> u32 {
    let mut value = 0u32;
    if n == 0 {
        return value;
    }
    let mut ptr = p;
    let mut remaining = n.wrapping_sub(1);
    loop {
        let byte = c.lbu(ptr) as u32;
        ptr = ptr.wrapping_add(1);
        remaining = remaining.wrapping_sub(1);
        let done = remaining == u32::MAX;
        value = value.wrapping_shl(8).wrapping_add(byte);
        if done {
            return value;
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_libc_qsort(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let base = arg(c, 0);
    let n = arg(c, 1);
    let es = arg(c, 2);
    let cmp = arg(c, 3);
    if let Ok(v) = libc_qsort(c, base, n, es, cmp) {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_huff_about(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = huff_about(c) {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_huff_get_big_endian(c: &mut Cpu) {
    let p = arg(c, 0);
    let n = arg(c, 1);
    let v = huff_get_big_endian(c, p, n);
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// HUFF_GetBigEndian called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_huff_get_big_endian(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c8468;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked()
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let p = x0;
        let n = x1;
        let v = huff_get_big_endian(c, p, n);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// qsort called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_libc_qsort(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00418ef8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked()
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let base = x0;
        let n = x1;
        let es = x2;
        let cmp = x3;
        if let Ok(v) = libc_qsort(c, base, n, es, cmp) {
            c.g[V0][0] = sx(v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_8ef8, a_libc_qsort, "qsort"),
    (0x002c_8348, a_huff_about, "HUFF_about"),
    (0x002c_8468, a_huff_get_big_endian, "HUFF_GetBigEndian"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_14`).
    const GATE: u32 = DATA + 0x49e0;
    const MAGIC: u32 = 0x5e32_002f;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const ALLOC_RET: u32 = F + 0x10;
    const BYTES: u32 = F + 0x2000;
    const ARRAY: u32 = F + 0x4000;
    const ABOUT_DST: u32 = F + 0x1000;

    const ENTRY_QSORT: u32 = 0x0041_8ef8;
    const ENTRY_HUFF_ABOUT: u32 = 0x002c_8348;
    const ENTRY_HUFF_GET_BIG_ENDIAN: u32 = 0x002c_8468;

    const QSORT_TABLE: u32 = 0x0053_6640;
    const QSORT_TEST_CMP: u32 = 0x0024_5e78;

    fn gated(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_alloc(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_alloc));
        }
        c.g[V0][0] = c.bus.read32(ALLOC_RET) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if !gated(c) {
            return fall_back(c, prev_cell(fake_memset));
        }
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let len = c.g[A2][0] as u32;
        for i in 0..len {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_alloc, prev_cell(fake_alloc));
            hook(0x0041_6210, fake_memset, prev_cell(fake_memset));
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    pair!(new_libc_qsort, a_libc_qsort);

    // --- qsort. --------------------------------------------------------------------------------
    // Branches reached: element sizes 8, 16, 24 (8-aligned: inline es==8 and dword loops),
    // 4 and 12 (byte loops), and 8 at a 4-mod-8 base (byte loops though es==8); counts 0, 1, 2,
    // 3, 5, 6 (insertion sort with zero/one/many passes, including the skipped-insertion v0 of
    // counts 0 and 1), 7 (skip median-of-three), 8, 12, 30, 40 (median of three), 41, 60, 100
    // (median of nine); key orders random %8 (equal keys on both scans), random %128, increasing
    // (no-swap insertion fallback), decreasing and all-equal (recursive left and iterative right
    // parts, both vecswaps, partition-bottom swaps). The comparator is the real
    // GameModeMan_CompareByTime over its seeded table, so both sides run and log the same calls.
    // Not reached: the event back edges (native code charges no cycles).

    #[test]
    fn libc_qsort_boundary() {
        arm();
        fakes::boundary(new_libc_qsort, 280, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_QSORT);
            for i in 0..128u32 {
                c.bus.write32(
                    QSORT_TABLE.wrapping_add(4 * i),
                    i.wrapping_mul(3) + r.next_u32() % 3,
                );
            }
            let sizes = [(8u32, 0u32), (16, 0), (24, 0), (4, 0), (8, 4), (12, 0)];
            let counts = [0u32, 1, 2, 3, 5, 6, 7, 8, 12, 30, 40, 41, 60, 100];
            let (es, off) = sizes[(seed % 6) as usize];
            let n = counts[((seed / 6) % 14) as usize];
            let base = ARRAY.wrapping_add(off);
            fill(c, &mut r, ARRAY, 0x2000 / 4);
            for i in 0..n {
                let key = match (seed / 7) % 5 {
                    0 => r.next_u32() % 8,
                    1 => r.next_u32() % 128,
                    2 => i,
                    3 => n - 1 - i,
                    _ => 5,
                };
                let e = base.wrapping_add(i.wrapping_mul(es));
                c.bus.write32(e, key);
                for w in 1..es / 4 {
                    c.bus.write32(e.wrapping_add(4 * w), r.next_u32());
                }
            }
            c.g[A0][0] = base as u64;
            c.g[A1][0] = n as u64;
            c.g[A2][0] = es as u64;
            c.g[A3][0] = QSORT_TEST_CMP as u64;
        });
    }

    /// The native sort (`ssx3_game_base::qsort::bsd_qsort`) leaves the elements where this guest
    /// sort leaves them, also for a comparator that is not a total order: `cGameAnimMap`'s
    /// (`GameAnimMap_CompareNameIndex`, which answers 1 for equal hashes) over indices whose
    /// hashes tie often, at every count up to past the game's 518.
    #[test]
    fn native_sort_matches_the_guest_sort() {
        const COMPARE_NAME_INDEX: u32 = 0x0031_4d60;
        const SORT_HASHES: u32 = 0x004a_3e78;
        const HASHES: u32 = F + 0x2_0000;
        const ORDER: u32 = F + 0x3_0000;
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 1, 0x5e32_7a11, 0);
        for n in (0..64u32).chain([100, 333, 518, 600]) {
            for spread in [1u32, 3, 40, 1 << 20] {
                let hashes: Vec<u32> = (0..n).map(|_| r.next_u32() % spread).collect();
                for (i, h) in hashes.iter().enumerate() {
                    c.bus.write32(HASHES + 4 * i as u32, *h);
                    c.bus.write32(ORDER + 4 * i as u32, i as u32);
                }
                c.bus.write32(SORT_HASHES, HASHES);
                libc_qsort(&mut c, ORDER, n, 4, COMPARE_NAME_INDEX)
                    .expect("the guest sort returns");
                let guest: Vec<u32> = (0..n).map(|i| c.bus.read32(ORDER + 4 * i)).collect();
                let mut native: Vec<u32> = (0..n).collect();
                ssx3_game_base::qsort::bsd_qsort(&mut native, &mut |a, b| {
                    if hashes[*a as usize] < hashes[*b as usize] {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Greater
                    }
                });
                assert_eq!(native, guest, "n {n}, hashes below {spread}");
            }
        }
    }

    pair!(new_huff_about, a_huff_about);

    // --- HUFF_about. ---------------------------------------------------------------------------
    // Branches reached: allocation failure (seed even: only the alloc call, no memset or field
    // writes) and success (odd: alloc call, memset of all 132 bytes over a 0x5a-filled record,
    // flags word OR/AND, size/version/field words, signature, 18-byte author copy in 8+8+2,
    // 5-byte version string in 4+1, 4-byte short type, 8-byte long type and 12-byte desc in
    // 8+4). Destination and every source global hold per-seed random bytes. Not reached: the
    // event back edge (none here) and allocator unwind (the fixture's gated fakes return).

    #[test]
    fn huff_about_boundary() {
        arm();
        fakes::boundary(new_huff_about, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HUFF_ABOUT);
            for i in 0..18u32 {
                c.bus.write8(
                    HUFF_ABOUT_AUTHOR.wrapping_add(i),
                    (r.next_u32() | 0x0101_0101) as u8,
                );
            }
            for i in 0..12u32 {
                c.bus.write8(
                    HUFF_ABOUT_DESC.wrapping_add(i),
                    (r.next_u32() | 0x0101_0101) as u8,
                );
            }
            for i in 0..5u32 {
                c.bus.write8(
                    HUFF_ABOUT_VERSION_STR.wrapping_add(i),
                    (r.next_u32() | 0x0101_0101) as u8,
                );
            }
            for i in 0..4u32 {
                c.bus.write8(
                    HUFF_ABOUT_SHORT_TYPE_STR.wrapping_add(i),
                    (r.next_u32() | 0x0101_0101) as u8,
                );
            }
            for i in 0..8u32 {
                c.bus.write8(
                    HUFF_ABOUT_LONG_TYPE_STR.wrapping_add(i),
                    (r.next_u32() | 0x0101_0101) as u8,
                );
            }
            for i in 0..0x84u32 {
                c.bus.write8(ABOUT_DST.wrapping_add(i), 0x5a);
            }
            let ret = if seed % 2 == 0 { 0 } else { ABOUT_DST };
            c.bus.write32(ALLOC_RET, ret);
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    pair!(new_huff_get_big_endian, a_huff_get_big_endian);

    // --- HUFF_GetBigEndian. --------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches: n = 0
    // (no load, returns 0), n = 1..8 (loop with high-bit bytes so the 32-bit accumulator and its
    // sign-extended v0 are exercised), pointer with and without high register bits (old ignores
    // them on the first load and drops them on the increment), untouched bytes past the read.
    // Not reached: the event back edge (native code charges no cycles).

    #[test]
    fn huff_get_big_endian_boundary() {
        fakes::boundary_mapped(
            new_huff_get_big_endian,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_HUFF_GET_BIG_ENDIAN);
                for i in 0..64u32 {
                    c.bus.write8(BYTES.wrapping_add(i), r.next_u32() as u8);
                }
                let n = seed % 9;
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | BYTES as u64;
                c.g[A1][0] = n as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
