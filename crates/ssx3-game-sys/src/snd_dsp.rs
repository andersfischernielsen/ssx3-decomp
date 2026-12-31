//! The SND library's DSP, mixing, SPU-memory and effects helpers, native
//! (`docs/plans/single-loop.md`, cluster n5, list `list-n5-snd_dsp-1`).
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The sound state block (`0x50ad00`: the SPU memory segment
//! list and its limits; `0x50a8e8`: the event handler table) stays in guest RAM at its address,
//! read through named offsets. Calls into code that is still register-level (the sound lock,
//! `SNDI_SpuMemSetBase`/`GetFree`, `sceSifFreeSysMemory`, the handler and upstream-stage
//! callbacks) are `gcall`s by address, so the call logs match the old bodies.
//!
//! Float arithmetic goes through [`FpuF32`] (PS2 FPU rules) wherever the old body used the FPU,
//! and through `ssx3_ee_rt::float` (the VU0 `MAX`/`MINI`/`FTOI` the old body issued) for the
//! 16-bit clip. Integer DSP is exactly as the old code.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! callee-saved spills, the scratch registers (`f1`..`f19`, VU0 `vf` registers, `at`, `v1`, ...)
//! the old bodies left behind, and the `FCC` bit the compares left.

use crate::abi::{ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd_state::max_banks;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ---------------------------------------------------

const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;

// --- Guest data. ----------------------------------------------------------------------------------

/// The SPU memory manager state block (`0x510000 - 0x5300`): the number of segments (`u16`),
/// the three size limits (`u16`) and the segment list (entries of 4 bytes, the key `address >> 6`
/// in the first `u16`).
const SPU_STATE: u32 = 0x0050_ad00;
const SPUMEM_COUNT: u32 = 0x1a98;
const SPUMEM_LIMIT1: u32 = 0x1a9a;
const SPUMEM_LIMIT2: u32 = 0x1a9c;
const SPUMEM_LIMIT3: u32 = 0x1a9e;
const SPUMEM_LIST: u32 = 0x1aa0;
/// `playLoc` of IOP memory (the rest is SPU memory).
const PLAY_LOC_IOP: u32 = 0x100;

/// The sound event table: the registered handler count (signed byte) and the handler pointers.
const SND_EVENT_TABLE: u32 = 0x0050_a8e8;
const EVENT_HANDLER_COUNT: u32 = 0x179;
const EVENT_HANDLERS: u32 = 0x1c8;
/// An event source: the queued event count (signed byte) and the queued first and second words.
const SOURCE_PENDING: u32 = 0x17;
const SOURCE_QUEUE_A: u32 = 0x34;
const SOURCE_QUEUE_B: u32 = 0x44;

/// The pan gain table: 256 entries of `(i16, i16)`.
const PAN_TABLE: u32 = 0x0044_dd78;

// --- Helpers. --------------------------------------------------------------------------------------

fn lw(c: &mut Cpu, p: u32) -> u32 {
    c.lw(p) as u32
}

fn sw(c: &mut Cpu, p: u32, v: u32) {
    c.sw(p, v as u64);
}

fn lhu(c: &mut Cpu, p: u32) -> u32 {
    c.lhu(p) as u32
}

fn lh(c: &mut Cpu, p: u32) -> i32 {
    c.lh(p) as i16 as i32
}

fn sh(c: &mut Cpu, p: u32, v: u32) {
    c.sh(p, v as u64);
}

/// `lwc1`.
fn rf(c: &mut Cpu, p: u32) -> FpuF32 {
    FpuF32(c.bus.read32(p))
}

/// `swc1`.
fn wf(c: &mut Cpu, p: u32, v: FpuF32) {
    c.bus.write32(p, v.0);
}

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function without a result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SPU memory. -----------------------------------------------------------------------------------

/// `void SND_SpuMemClampBlock(uint* addr, uint* size)` (0x3c4af8): clamp the requested SPU memory
/// block against the three limits of the state block: an address below the first limit moves up
/// to it (the size shrinks by the distance), then the block end may not pass the second limit
/// and then the third (the size shrinks to fit). All compares are signed.
pub fn spu_mem_clamp_block(c: &mut Cpu, addr_p: u32, size_p: u32) {
    let addr = lw(c, addr_p) as i32;
    let limit = lhu(c, SPU_STATE + SPUMEM_LIMIT1) as i32;
    if addr < limit {
        sw(c, addr_p, limit as u32);
        let size = lw(c, size_p) as i32;
        sw(
            c,
            size_p,
            size.wrapping_sub(limit.wrapping_sub(addr)) as u32,
        );
    }
    // Re-read: the first step may have changed both (and the two pointers may alias).
    for off in [SPUMEM_LIMIT2, SPUMEM_LIMIT3] {
        let addr = lw(c, addr_p) as i32;
        let size = lw(c, size_p) as i32;
        let limit = lhu(c, SPU_STATE + off) as i32;
        if limit < addr.wrapping_add(size) {
            sw(c, size_p, limit.wrapping_sub(addr) as u32);
        }
    }
}

/// `SND_SpuMemClampBlock` on values (n47): the clamped `(addr, size)` of a block, for callers
/// that hold the pair in Rust instead of lending two guest words. The pair never aliases here, so
/// the second read of `size` sees the first step's result exactly as the pointer form does when
/// the two words are distinct.
pub fn spu_mem_clamp_value(c: &mut Cpu, addr: u32, size: u32) -> (u32, u32) {
    let mut addr = addr as i32;
    let mut size = size as i32;
    let limit = lhu(c, SPU_STATE + SPUMEM_LIMIT1) as i32;
    if addr < limit {
        size = size.wrapping_sub(limit.wrapping_sub(addr));
        addr = limit;
    }
    for off in [SPUMEM_LIMIT2, SPUMEM_LIMIT3] {
        let limit = lhu(c, SPU_STATE + off) as i32;
        if limit < addr.wrapping_add(size) {
            size = limit.wrapping_sub(addr);
        }
    }
    (addr as u32, size as u32)
}

/// `int SND_SpuMemSetBase(int start, int end)` (0x3b5b20): `SNDI_SpuMemSetBase` under the sound
/// lock.
pub fn spu_mem_set_base(c: &mut Cpu, start: u32, end: u32) -> R<u32> {
    gcall(c, SND_LOCK, NO_ARGS)?;
    let r = crate::snd::call_spu_mem_set_base(c, start, end)?;
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    Ok(r)
}

/// `int SND_SpuMemGetFree(int* largest)` (0x3b5b68): `SNDI_SpuMemGetFree` under the sound lock.
pub fn spu_mem_get_free(c: &mut Cpu, largest: u32) -> R<u32> {
    gcall(c, SND_LOCK, NO_ARGS)?;
    let r = crate::snd_chan::call_spu_mem_get_free(c, largest)?;
    gcall(c, SND_UNLOCK, NO_ARGS)?;
    Ok(r)
}

/// Copy the 4-byte segment entry `from` over `to` (byte-wise: the old `lwl/lwr/swl/swr` pair
/// copies unaligned entries too).
fn copy_entry(c: &mut Cpu, to: u32, from: u32) {
    for i in 0..4 {
        let b = c.lbu(from.wrapping_add(i));
        c.sb(to.wrapping_add(i), b);
    }
}

/// `int SND_SpuMemFree(int playLoc, uint address)` (0x3c4d78): playLoc `0x100` is IOP memory
/// (`sceSifFreeSysMemory(address)`, its result is the result); otherwise the segment whose key is
/// `address >> 6` is removed from the segment list (the later entries shift down). 0 on success,
/// -8 when no segment has that key.
pub fn spu_mem_free(c: &mut Cpu, play_loc: u32, address: u32) -> R<u32> {
    if play_loc == PLAY_LOC_IOP {
        return crate::sif::call_sce_sif_free_sys_memory_a(c, address);
    }
    let key = address >> 6;
    let count = lhu(c, SPU_STATE + SPUMEM_COUNT);
    for i in 0..count {
        let list = lw(c, SPU_STATE + SPUMEM_LIST);
        if lhu(c, list.wrapping_add(4 * i)) != key {
            continue;
        }
        let new_count = lhu(c, SPU_STATE + SPUMEM_COUNT).wrapping_sub(1) & 0xffff;
        sh(c, SPU_STATE + SPUMEM_COUNT, new_count);
        // Shift the later entries down by one.
        if i < new_count {
            let mut k = i;
            loop {
                let list = lw(c, SPU_STATE + SPUMEM_LIST);
                copy_entry(c, list.wrapping_add(4 * k), list.wrapping_add(4 * k + 4));
                k += 1;
                if k >= lhu(c, SPU_STATE + SPUMEM_COUNT) {
                    break;
                }
            }
        }
        return Ok(0);
    }
    Ok((-8i32) as u32)
}

// --- Sound events. ---------------------------------------------------------------------------------

/// `void SND_FireEvents(Source* s, int arg)` (0x3b5f98): pops the source's queued events from the
/// back; for each one builds the message `{arg, a[n], b[n]}` (12 bytes, lent guest memory: the
/// handlers read it through their `a0`) and hands it to every registered handler of the sound
/// event table, in order. The handler count is re-read after every call.
pub fn fire_events(c: &mut Cpu, source: u32, arg: u32) -> R<()> {
    lend(c, 0x10, |c, msg| {
        while (c.lb(source.wrapping_add(SOURCE_PENDING)) as i64) > 0 {
            let n = (c.lbu(source.wrapping_add(SOURCE_PENDING)) as u32).wrapping_sub(1);
            sw(c, msg, arg);
            c.sb(source.wrapping_add(SOURCE_PENDING), n as u64);
            // The index is a signed byte times four.
            let index = ((n << 24) as i32 >> 22) as u32;
            let b = lw(c, source.wrapping_add(SOURCE_QUEUE_B).wrapping_add(index));
            let a = lw(c, source.wrapping_add(SOURCE_QUEUE_A).wrapping_add(index));
            sw(c, msg.wrapping_add(4), a);
            sw(c, msg.wrapping_add(8), b);
            let mut i = 0u32;
            loop {
                let count = c.lb(SND_EVENT_TABLE + EVENT_HANDLER_COUNT) as i64;
                if (i as i64) >= count {
                    break;
                }
                let handler = lw(c, SND_EVENT_TABLE + EVENT_HANDLERS + 4 * i);
                gcall(c, handler, [msg])?;
                i += 1;
            }
        }
        Ok(())
    })
}

// --- Effects and pan. ---------------------------------------------------------------------------

/// `u32 SND_FxFlagsToMask(u32 flags)` (0x3b8290): the mask bits of the requested bus kinds:
/// `0x40` gives `0x8` (also without `0x10`), `0x10` adds `0x4`, `0x20` adds `0x100`.
pub fn fx_flags_to_mask(flags: u32) -> u32 {
    let mut mask = (flags >> 3) & 0x8;
    if flags & 0x10 != 0 {
        mask |= 0x4;
    }
    if flags & 0x20 != 0 {
        mask |= 0x100;
    }
    mask
}

/// `void SND_PanLookup(u32 azimuth, float* out)` (0x3c3728): the two pan gains of the table entry
/// the azimuth selects (bits 8..15), each `i16 / 32767.0`, written to `out[0]` and `out[1]`.
pub fn pan_lookup(c: &mut Cpu, azimuth: u32, out: u32) {
    let entry = PAN_TABLE.wrapping_add((azimuth >> 6) & 0x3fc);
    let scale = FpuF32(0x46ff_fe00); // 32767.0f
    for k in 0..2u32 {
        let v = lh(c, entry.wrapping_add(2 * k));
        wf(c, out.wrapping_add(4 * k), FpuF32::from_i32(v).div(scale));
    }
}

/// `void SND_PanFixQuadrant(int ang, float* x, float* y, int dx, int dy)` (0x3c3780): mirror a
/// pair of speaker gains into the quadrant of the direction `(dx, dy)`. The direction falls into
/// one of four regions by its signs and which component is larger, the gains into another by
/// whether `ang` is in the rear half (`ang - 0x4000` below `0x8000`, unsigned) and which gain is
/// larger; `x` is negated for a negative `dx` and `y` for a negative `dy`, then one more axis
/// when the two regions disagree. The gain compare is the FPU's (`c.lt.s`).
pub fn pan_fix_quadrant(c: &mut Cpu, ang: u32, x_p: u32, y_p: u32, dx: i32, dy: i32) {
    let delta_region = if dx < 0 && dy < 0 {
        if dx < dy { 1 } else { 2 }
    } else if dx >= 0 && dy >= 0 {
        if dx < dy { 2 } else { 1 }
    } else {
        let ax = if dx > -1 { dx } else { dx.wrapping_neg() };
        let ay = if dy < 0 { dy.wrapping_neg() } else { dy };
        if ay < ax { 4 } else { 3 }
    };
    let x = rf(c, x_p);
    let y = rf(c, y_p);
    let x_less = x.lt(y);
    let flip = if ang.wrapping_sub(0x4000) <= 0x7fff {
        let point_region = if x_less { 3 } else { 4 };
        if delta_region < 3 {
            if point_region == 3 && delta_region == 2 {
                1
            } else {
                2
            }
        } else {
            0
        }
    } else {
        let point_region = if x_less { 2 } else { 1 };
        if delta_region >= 3 {
            if point_region == 2 && delta_region == 3 {
                1
            } else {
                2
            }
        } else {
            0
        }
    };
    if dx < 0 {
        wf(c, x_p, -x);
    }
    if dy < 0 {
        let v = rf(c, y_p);
        wf(c, y_p, -v);
    }
    match flip {
        1 => {
            let v = rf(c, x_p);
            wf(c, x_p, -v);
        }
        2 => {
            let v = rf(c, y_p);
            wf(c, y_p, -v);
        }
        _ => {}
    }
}

/// `float SND_Sinf(float x)` (0x3bc770): the sine for the sound code's own tables. The argument is
/// reduced by 2*pi while above it, then a seven-term odd polynomial is summed, in the generated
/// operation order. The reduction of an argument too large to shrink (`x - 2*pi == x`) never ends
/// on the console; here it halts after a bound.
pub fn sinf(c: &mut Cpu, x: FpuF32) -> R<FpuF32> {
    const REDUCE_BOUND: u32 = 1 << 26;
    let two_pi = FpuF32(0x40c9_0fdb);
    let mut x = x;
    let mut rounds = 0u32;
    while two_pi.lt(x) {
        if rounds == REDUCE_BOUND {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "SND_Sinf: the argument cannot be reduced (the old loop never ended)",
            );
            return Err(Unwound);
        }
        rounds += 1;
        x = x - two_pi;
    }
    let x2 = x * x;
    let x3 = x2 * x;
    let x5 = x2 * x3;
    let x7 = x2 * x5;
    let x9 = x2 * x7;
    let x11 = x2 * x9;
    let x13 = x2 * x11;
    let t3 = x5 * FpuF32(0x3c08_8885);
    let t4 = x7 * FpuF32(0x3950_0d01);
    let t5 = x9 * FpuF32(0x3638_ef1d);
    let t6 = x11 * FpuF32(0x32d7_322b);
    let t7 = x13 * FpuF32(0x2f30_9211);
    let t0 = x3 * FpuF32(0x3e2a_aaab);
    // The generated order: sub, add, sub, add, sub, add.
    let mut r = x - t0;
    r = r + t3;
    r = r - t4;
    r = r + t5;
    r = r - t6;
    Ok(r + t7)
}

// --- DSP stages. -----------------------------------------------------------------------------------

// --- Mixing. -----------------------------------------------------------------------------------------

// --- Register adapters. -------------------------------------------------------------------------

fn a_spu_mem_clamp_block(c: &mut Cpu) {
    adapt(c, e_spu_mem_clamp_block)
}

fn e_spu_mem_clamp_block(c: &mut Cpu, a: &Args) -> Done {
    spu_mem_clamp_block(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_fire_events(c: &mut Cpu) {
    adapt(c, e_fire_events)
}

fn e_fire_events(c: &mut Cpu, a: &Args) -> Done {
    fire_events(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_spu_mem_set_base(c: &mut Cpu) {
    adapt(c, e_spu_mem_set_base)
}

fn e_spu_mem_set_base(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(spu_mem_set_base(c, a.w(0), a.w(1))?))
}

fn a_spu_mem_get_free(c: &mut Cpu) {
    adapt(c, e_spu_mem_get_free)
}

fn e_spu_mem_get_free(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(spu_mem_get_free(c, a.w(0))?))
}

fn a_spu_mem_free(c: &mut Cpu) {
    adapt(c, e_spu_mem_free)
}

fn e_spu_mem_free(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(spu_mem_free(c, a.w(0), a.w(1))?))
}

fn a_fx_flags_to_mask(c: &mut Cpu) {
    adapt(c, e_fx_flags_to_mask)
}

fn e_fx_flags_to_mask(c: &mut Cpu, a: &Args) -> Done {
    let v = fx_flags_to_mask(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_pan_lookup(c: &mut Cpu) {
    adapt(c, e_pan_lookup)
}

fn e_pan_lookup(c: &mut Cpu, a: &Args) -> Done {
    pan_lookup(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_pan_fix_quadrant(c: &mut Cpu) {
    adapt(c, e_pan_fix_quadrant)
}

fn e_pan_fix_quadrant(c: &mut Cpu, a: &Args) -> Done {
    pan_fix_quadrant(c, a.w(0), a.w(1), a.w(2), a.w(3) as i32, a.w(4) as i32);
    Ok(Out::VOID)
}

fn a_sinf(c: &mut Cpu) {
    adapt(c, e_sinf)
}

fn e_sinf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(sinf(c, a.f(0))?))
}

// --- List 2: cosine, SPU allocation, the DSP node list, the low-pass and FIR stages, the time
// stretcher. ----------------------------------------------------------------------------------------

/// `sceSifAllocIopHeap(size)`.
const SIF_ALLOC_IOP_HEAP: u32 = 0x0042_aba0;

#[cfg(test)]
/// The segment count limit of the SPU memory manager (`0x510000 - 0x56f0`, `u16`: the settings'
/// `maxbanks`).
const SPUMEM_MAX: u32 = 0x0050_a910;

/// Reduce `x` by 2*pi while it is above it (the sound code's own sine and cosine do), halting
/// after a bound where the old loop never ended (`x - 2*pi == x`).
fn reduce_two_pi(c: &mut Cpu, x: FpuF32, who: &str) -> R<FpuF32> {
    const REDUCE_BOUND: u32 = 1 << 26;
    let two_pi = FpuF32(0x40c9_0fdb);
    let mut x = x;
    let mut rounds = 0u32;
    while two_pi.lt(x) {
        if rounds == REDUCE_BOUND {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, who);
            return Err(Unwound);
        }
        rounds += 1;
        x = x - two_pi;
    }
    Ok(x)
}

/// `float SND_Cosf(float x)` (0x3bc840): the cosine for the sound code's own tables: the argument
/// is reduced like [`sinf`]'s, then an even polynomial (terms up to `x^12`) is summed in the
/// generated operation order (FPU rounding throughout).
pub fn cosf(c: &mut Cpu, x: FpuF32) -> R<FpuF32> {
    let x = reduce_two_pi(
        c,
        x,
        "SND_Cosf: the argument cannot be reduced (the old loop never ended)",
    )?;
    let x2 = x * x;
    let h = x2 * FpuF32(0x3f00_0000);
    let x4 = x2 * x2;
    let one_minus = FpuF32::ONE - h;
    let t4 = x4 * FpuF32(0x3d2a_aaab);
    let x8 = x4 * x4;
    let x6 = x2 * x4;
    let t5 = x6 * FpuF32(0x3ab6_0b61);
    let mut r = one_minus + t4;
    let t6 = x8 * FpuF32(0x37d0_0d01);
    let x10 = x2 * x8;
    r = r - t5;
    let x12 = x6 * x6;
    let t7 = x10 * FpuF32(0x3493_f27e);
    r = r + t6;
    let t8 = x12 * FpuF32(0x310f_76c8);
    r = r - t7;
    Ok(r + t8)
}

/// `int SND_SpuMemAlloc(int type, int size)` (0x3c4b70): `type` 0x100 is IOP memory
/// (`sceSifAllocIopHeap(size + 0x40)`, its result is the result). Otherwise the size is rounded up
/// to 64-byte units and the first gap of the sorted segment list that fits it (the gap before the
/// first segment, between two, after the last; each clamped by `SND_SpuMemClampBlock`) gets a new
/// segment `{start, units}`; the later entries shift up. Returns the address (`start << 6`), or 0
/// when the list is full or nothing fits.
pub fn spu_mem_alloc(c: &mut Cpu, kind: u32, size: u32) -> R<u32> {
    if kind == PLAY_LOC_IOP {
        return gcall(c, SIF_ALLOC_IOP_HEAP, [size.wrapping_add(0x40)]);
    }
    let count = lhu(c, SPU_STATE + SPUMEM_COUNT);
    if count >= max_banks(c) {
        return Ok(0);
    }
    let units = (size.wrapping_add(0x3f) as i32) >> 6;
    lend(c, 8, |c, blk| {
        let sz = blk.wrapping_add(4);
        // Clamp the candidate block `[start, start + length)` and say whether `units` fit.
        let fits = |c: &mut Cpu, start: u32, end: u32| -> R<bool> {
            sw(c, blk, start);
            sw(c, sz, end.wrapping_sub(start));
            call_spu_mem_clamp_block(c, blk, sz)?;
            Ok(!((lw(c, sz) as i32) < units))
        };

        let slot = if count == 0 {
            let start = lhu(c, SPU_STATE + SPUMEM_LIMIT1);
            let end = lhu(c, SPU_STATE + SPUMEM_LIMIT2);
            if !fits(c, start, end)? {
                return Ok(0);
            }
            0
        } else {
            let mut i = 0u32;
            let mut gap = false;
            loop {
                let list = lw(c, SPU_STATE + SPUMEM_LIST);
                let start = if i == 0 {
                    lhu(c, SPU_STATE + SPUMEM_LIMIT1)
                } else {
                    let prev = list.wrapping_add(4 * (i - 1));
                    lhu(c, prev).wrapping_add(lhu(c, prev.wrapping_add(2)))
                };
                let end = lhu(c, list.wrapping_add(4 * i));
                if fits(c, start, end)? {
                    gap = true;
                    break;
                }
                i += 1;
                if !((i as i32) < lhu(c, SPU_STATE + SPUMEM_COUNT) as i32) {
                    break;
                }
            }
            if gap {
                // Shift the entries from `i` up by one.
                let mut top = lhu(c, SPU_STATE + SPUMEM_COUNT) as i32;
                if (i as i32) < top {
                    loop {
                        let list = lw(c, SPU_STATE + SPUMEM_LIST);
                        let to = list.wrapping_add((top as u32).wrapping_mul(4));
                        top -= 1;
                        copy_entry(c, to, to.wrapping_sub(4));
                        if !((i as i32) < top) {
                            break;
                        }
                    }
                }
            } else {
                // After the last segment.
                let list = lw(c, SPU_STATE + SPUMEM_LIST);
                let last = list.wrapping_add(4 * i).wrapping_sub(4);
                let start = lhu(c, last).wrapping_add(lhu(c, last.wrapping_add(2)));
                let end = lhu(c, SPU_STATE + SPUMEM_LIMIT2);
                if !fits(c, start, end)? {
                    return Ok(0);
                }
            }
            i
        };
        let key = lhu(c, blk);
        let list = lw(c, SPU_STATE + SPUMEM_LIST);
        let at = list.wrapping_add(4 * slot);
        sh(c, at.wrapping_add(2), units as u32);
        sh(c, at, key);
        let n = lhu(c, SPU_STATE + SPUMEM_COUNT).wrapping_add(1);
        sh(c, SPU_STATE + SPUMEM_COUNT, n);
        Ok(lw(c, blk) << 6)
    })
}

/// What is lent for a `SND_GetConfig` copy (`SndOptions`, 0xd4 bytes).
const OPTIONS_BYTES: u32 = 0xd4;

/// `int SND_RoundSampleRate(int mode, int rate, int* out)` (0x3c5660): reads the settings
/// (`SND_GetConfig` into lent guest memory, whose contents are not used), then for mode 0 or 1
/// stores the rate rounded to 24000 (below 24001), 36000 (up to 36000) or 48000 to `*out` and
/// returns 0; any other mode returns -5 and stores nothing.
pub fn round_sample_rate(c: &mut Cpu, mode: u32, rate: u32, out: u32) -> R<u32> {
    lend(c, OPTIONS_BYTES, |c, buf| {
        crate::snd::call_get_config(c, buf)
    })?;
    if mode > 1 {
        return Ok((-5i32) as u32);
    }
    let rate = rate as i32;
    let rounded = if rate < 24001 {
        24000
    } else if rate > 36000 {
        48000
    } else {
        36000
    };
    sw(c, out, rounded);
    Ok(0)
}

// --- Register adapters (list 2). ----------------------------------------------------------------

fn a_cosf(c: &mut Cpu) {
    adapt(c, e_cosf)
}

fn e_cosf(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(cosf(c, a.f(0))?))
}

fn a_spu_mem_alloc(c: &mut Cpu) {
    adapt(c, e_spu_mem_alloc)
}

fn e_spu_mem_alloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(spu_mem_alloc(c, a.w(0), a.w(1))?))
}

fn a_round_sample_rate(c: &mut Cpu) {
    adapt(c, e_round_sample_rate)
}

fn e_round_sample_rate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(round_sample_rate(c, a.w(0), a.w(1), a.w(2))?))
}

// --- List 3: the time stretcher's entry points, the FIR kernels and the FIR, gain, sum and
// resonator stages. ---------------------------------------------------------------------------------

// --- Register adapters (list 3). ----------------------------------------------------------------

// --- List 4: the block delay, buffer source, pass-through and echo (allpass) stages, the
// `sqrt(1 + x)` series and the wet bus scaling. -----------------------------------------------------

// --- Register adapters (list 4). ----------------------------------------------------------------

/// The replacements of this unit: (address, register adapter, name).
/// SND_SpuMemSetBase called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spu_mem_set_base(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5b20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spu_mem_set_base)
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
        let ra = c.g[RA][0];
        let r = spu_mem_set_base(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_FireEvents called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fire_events(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5f98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fire_events)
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
        let ra = c.g[RA][0];
        let r = fire_events(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_FxFlagsToMask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fx_flags_to_mask(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8290;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fx_flags_to_mask)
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
        let v = fx_flags_to_mask(x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_PanLookup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pan_lookup(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3728;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pan_lookup)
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
        pan_lookup(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SpuMemClampBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spu_mem_clamp_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4af8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spu_mem_clamp_block)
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
        spu_mem_clamp_block(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SpuMemAlloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spu_mem_alloc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4b70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spu_mem_alloc)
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
        let ra = c.g[RA][0];
        let r = spu_mem_alloc(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SpuMemFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spu_mem_free(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4d78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spu_mem_free)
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
        let ra = c.g[RA][0];
        let r = spu_mem_free(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Sinf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sinf(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc770;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sinf)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(AT, [0, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if let Ok(v) = sinf(c, ssx3_game_base::ps2f::FpuF32(f0)) {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Cosf called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cosf(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc840;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cosf)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(AT, [0, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if let Ok(v) = cosf(c, ssx3_game_base::ps2f::FpuF32(f0)) {
            set_fret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_PanFixQuadrant called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pan_fix_quadrant(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3780;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pan_fix_quadrant)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        pan_fix_quadrant(c, x0, x1, x2, x3 as i32, x4 as i32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003c_4af8, a_spu_mem_clamp_block, "SND_SpuMemClampBlock"),
    (0x003b_5f98, a_fire_events, "SND_FireEvents"),
    (0x003b_5b20, a_spu_mem_set_base, "SND_SpuMemSetBase"),
    (0x003b_5b68, a_spu_mem_get_free, "SND_SpuMemGetFree"),
    (0x003c_4d78, a_spu_mem_free, "SND_SpuMemFree"),
    (0x003b_8290, a_fx_flags_to_mask, "SND_FxFlagsToMask"),
    (0x003c_3728, a_pan_lookup, "SND_PanLookup"),
    (0x003c_3780, a_pan_fix_quadrant, "SND_PanFixQuadrant"),
    (0x003b_c770, a_sinf, "SND_Sinf"),
    (0x003b_c840, a_cosf, "SND_Cosf"),
    (0x003c_4b70, a_spu_mem_alloc, "SND_SpuMemAlloc"),
    (0x003c_5660, a_round_sample_rate, "SND_RoundSampleRate"),
];

// ---------------------------------------------------------------------------------------------------
// Tests: each function against its generated twin (the old body), through
// `fakes::boundary_mapped`. The callees that would run real kernel-facing code (the sound lock,
// `SNDI_SpuMemSetBase`/`GetFree`, `sceSifFreeSysMemory`) are replaced by gated fakes in their
// override slots (they log the call like `fakes::fake_call`); the handler and upstream-stage
// callbacks are addresses with no function behind them (the harness fakes them), or a real leaf
// returning 0. Functions with no result compare RAM and calls only; the others also compare
// `v0` (stored to `RES`; `f0` for `SND_Sinf`).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::sx;

    /// Where the wrappers store `v0` / `f0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the callee fakes (a magic word in the fixture's machine).
    const GATE: u32 = DATA + 0x7f00;
    const MAGIC: u32 = 0x5d5d_0a11;
    /// An address with no function behind it: calls to it are faked by the harness.
    const FAKE: u32 = fakes::FAKE;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        install();
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d_0000 ^ entry as u64, 0);
                c.pc = entry;
                c.bus.write32(GATE, MAGIC);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Integer arguments as the game passes them: 32-bit values sign-extended in the registers.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    macro_rules! callee_fakes {
        ($($name:ident $prev:ident $addr:literal $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*
            fn install() {
                $(
                    hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name);
                )*
            }
        };
    }

    callee_fakes! {
        fake_lock PREV_LOCK 0x003b_58a0 s13 OVERRIDE_003B58A0 f_003b58a0__generated;
        fake_unlock PREV_UNLOCK 0x003b_58d8 s13 OVERRIDE_003B58D8 f_003b58d8__generated;
        fake_set_base PREV_SET_BASE 0x003c_4e50 s13 OVERRIDE_003C4E50 f_003c4e50__generated;
        fake_get_free PREV_GET_FREE 0x003c_4ec8 s13 OVERRIDE_003C4EC8 f_003c4ec8__generated;
        fake_free_sys PREV_FREE_SYS 0x0042_ad08 s15 OVERRIDE_0042AD08 f_0042ad08__generated;
    }

    /// `SND_SpuMemClampBlock`: block addresses and sizes around the three limits (16-bit values
    /// and full 32-bit ones, so the signed compares and the wrapping sum matter), the limits
    /// random 16-bit values, the two pointers aliasing on some seeds. Reaches: no clamp, the
    /// first limit only, the second, the third, all.
    #[test]
    fn spu_mem_clamp_block_boundary() {
        run(a_spu_mem_clamp_block, 0x003c_4af8, 600, &|c, r, seed| {
            let wide = seed % 5 == 4;
            let (addr, size) = if wide {
                (r.next_u32(), r.next_u32())
            } else {
                (r.next_u32() & 0xffff, r.next_u32() & 0xffff)
            };
            let (ap, sp) = if seed % 11 == 10 {
                (DATA, DATA)
            } else {
                (DATA, DATA + 4)
            };
            c.bus.write32(ap, addr);
            c.bus.write32(sp, size);
            c.bus
                .write16(SPU_STATE + SPUMEM_LIMIT1, r.next_u32() as u16);
            c.bus
                .write16(SPU_STATE + SPUMEM_LIMIT2, r.next_u32() as u16);
            c.bus
                .write16(SPU_STATE + SPUMEM_LIMIT3, r.next_u32() as u16);
            args(c, &[ap, sp]);
        });
    }

    /// `SND_SpuMemSetBase` under the faked sound lock: ordinary and -1 addresses.
    #[test]
    fn spu_mem_set_base_boundary() {
        store_v0!(t, a_spu_mem_set_base);
        run(t, 0x003b_5b20, 120, &|c, r, _| {
            let starts = [u32::MAX, 0, 0x1000, 0x1_0000, 0x7_fff0, 0x20_0000];
            let ends = [u32::MAX, 0x8_0000, 0x1f_ffff, 0x4000];
            args(c, &[pick(r, &starts), pick(r, &ends)]);
        });
    }

    /// `SND_SpuMemGetFree` under the faked sound lock.
    #[test]
    fn spu_mem_get_free_boundary() {
        store_v0!(t, a_spu_mem_get_free);
        run(t, 0x003b_5b68, 120, &|c, r, _| {
            args(c, &[DATA + 0x200 + (r.next_u32() & 0xf0)]);
        });
    }

    /// `SND_SpuMemFree`: IOP memory (the faked free call), no segments, a key that is absent, at
    /// the last position (no shift), earlier (the following entries shift down), a key beyond 16
    /// bits (never matches), and the segment list at an unaligned address.
    #[test]
    fn spu_mem_free_boundary() {
        store_v0!(t, a_spu_mem_free);
        const SEGMENTS: u32 = DATA + 0x2000;
        run(t, 0x003c_4d78, 900, &|c, r, seed| {
            let n = if seed % 7 == 0 {
                0
            } else {
                1 + r.next_u32() % 8
            };
            let list = SEGMENTS + if seed % 13 == 12 { 1 + seed % 3 } else { 0 };
            c.bus.write16(SPU_STATE + SPUMEM_COUNT, n as u16);
            c.bus.write32(SPU_STATE + SPUMEM_LIST, list);
            let key = r.next_u32() & 0xffff;
            let found = seed % 4 != 0 && n > 0;
            let at = r.next_u32() % n.max(1);
            for i in 0..n.max(1) {
                let k = if found && i == at {
                    key
                } else {
                    (key ^ (1 + r.next_u32() % 0xfffe)) & 0xffff
                };
                let bytes = [
                    k as u8,
                    (k >> 8) as u8,
                    r.next_u32() as u8,
                    r.next_u32() as u8,
                ];
                for (j, b) in bytes.into_iter().enumerate() {
                    c.bus.write8(list + 4 * i + j as u32, b);
                }
            }
            // Entries past the end hold junk the shift must not disturb.
            fill(c, r, SEGMENTS + 4 * (n.max(1) + 1) + 8, 4);
            let address = (key << 6) | (r.next_u32() & 0x3f);
            let address = if seed % 17 == 16 {
                address | 0x4000_0000
            } else {
                address
            };
            let play_loc = if seed % 3 == 0 {
                PLAY_LOC_IOP
            } else {
                r.next_u32() & !PLAY_LOC_IOP
            };
            args(c, &[play_loc, address]);
        });
    }

    /// `SND_FireEvents`: a source with 0..4 (and 6) queued events or a negative count, random
    /// queue words, and -1..3 handlers (addresses the harness fakes, logging the message pointer
    /// in `a0`: a stack buffer on both sides). The popped counts and the queues are compared in
    /// RAM; the message words themselves live in the stack window and are not.
    #[test]
    fn fire_events_boundary() {
        const SOURCE: u32 = DATA + 0x100;
        run(a_fire_events, 0x003b_5f98, 300, &|c, r, seed| {
            fill(c, r, SOURCE, 0x20);
            let pending = [0u8, 1, 2, 3, 4, 0x80, 0xff, 6][seed as usize % 8];
            c.bus.write8(SOURCE + SOURCE_PENDING, pending);
            let handlers = [1u8, 2, 3, 0, 0xff][(seed / 8) as usize % 5];
            c.bus
                .write8(SND_EVENT_TABLE + EVENT_HANDLER_COUNT, handlers);
            for i in 0..4 {
                c.bus
                    .write32(SND_EVENT_TABLE + EVENT_HANDLERS + 4 * i, FAKE + 0x10 * i);
            }
            c.g[A0][0] = sx(SOURCE);
            c.g[A1][0] = r.next_u32() as u64 | (r.next_u32() as u64) << 32;
        });
    }

    /// `SND_FxFlagsToMask`: every combination of the three bits, with and without random other
    /// bits.
    #[test]
    fn fx_flags_to_mask_boundary() {
        store_v0!(t, a_fx_flags_to_mask);
        run(t, 0x003b_8290, 256, &|c, r, seed| {
            let bits = (seed & 1) << 4 | ((seed >> 1) & 1) << 5 | ((seed >> 2) & 1) << 6;
            let noise = r.next_u32() & !0x70;
            args(c, &[if seed % 3 == 0 { bits } else { bits | noise }]);
        });
    }

    /// `SND_PanLookup`: any azimuth (the table is the game image's), the output aligned.
    #[test]
    fn pan_lookup_boundary() {
        run(a_pan_lookup, 0x003c_3728, 300, &|c, r, seed| {
            elf_image(c);
            let az = if seed % 2 == 0 {
                (seed << 8) & 0xffff
            } else {
                r.next_u32()
            };
            args(c, &[az, DATA + 0x100]);
        });
    }

    /// `SND_PanFixQuadrant`: every sign combination of the direction (and zero, -1, `i32::MIN`),
    /// both halves of the circle (angles below 0x4000, past 0xc000 and 32-bit ones), gains
    /// ordered either way or equal, zeros and denormals.
    #[test]
    fn pan_fix_quadrant_boundary() {
        run(a_pan_fix_quadrant, 0x003c_3780, 1200, &|c, r, seed| {
            let comp = |r: &mut Rng| {
                pick(
                    r,
                    &[
                        0,
                        1,
                        0xffff_ffff,
                        5,
                        (-5i32) as u32,
                        100,
                        (-100i32) as u32,
                        0x8000_0000,
                        0x7fff_ffff,
                    ],
                )
            };
            let (dx, dy) = (comp(r), comp(r));
            let ang = match seed % 4 {
                0 => r.next_u32() & 0xffff,
                1 => 0x4000 + (r.next_u32() & 0x7fff),
                2 => pick(r, &[0, 0x3fff, 0x4000, 0xbfff, 0xc000, 0xffff]),
                _ => r.next_u32(),
            };
            let x = r.edge_f32();
            let y = if seed % 5 == 0 { x } else { r.edge_f32() };
            c.bus.write32(DATA + 0x100, x);
            c.bus.write32(DATA + 0x104, y);
            args(c, &[ang, DATA + 0x100, DATA + 0x104, dx, dy]);
        });
    }

    /// `SND_Sinf`: arguments below, around and above 2*pi, negative ones, zero, denormals and
    /// large multiples (the reduction loop runs long, but ends).
    #[test]
    fn sinf_boundary() {
        fn t(c: &mut Cpu) {
            a_sinf(c);
            let v = c.f[0];
            c.bus.write32(RES, v);
        }
        run(t, 0x003b_c770, 400, &|c, r, seed| {
            let x = match seed % 8 {
                0 => r.f32(1.0),
                1 => r.f32(7.0),
                2 => r.f32(100.0),
                3 => r.f32(20000.0),
                4 => 0,
                5 => 0x0000_0001 | (r.next_u32() & 0x007f_ffff),
                6 => 0x40c9_0fdb,
                _ => (6.2831855f32 * (1 + r.next_u32() % 50) as f32).to_bits(),
            };
            c.f[12] = x;
        });
    }

    thread_local! {
        static HALTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    // --- List 2 (`list-n5-snd_dsp-2`). The callees that would do real I/O or loop over random
    // state (`sceSifAllocIopHeap`, the FIR kernels) are gated fakes, as above; the stretcher's
    // own callees (`ChooseSplice`, `Splice`, `Drain`, `Crossfade`, `Util_MemCpy`) and the
    // soft-double calls run for real on both sides, so their calls are compared too. Fixtures zero
    // the argument registers the old bodies pass on unchanged (`args0`).

    macro_rules! extra_fakes {
        ($($name:ident $prev:ident $addr:literal $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*
            fn install_extra() {
                $(
                    hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name);
                )*
            }
        };
    }

    extra_fakes! {
        fake_iop_alloc PREV_IOP_ALLOC 0x0042_aba0 s15 OVERRIDE_0042ABA0 f_0042aba0__generated;
        fake_fir_process PREV_FIR_PROCESS 0x003c_ebe8 s14 OVERRIDE_003CEBE8 f_003cebe8__generated;
        fake_fir_reset PREV_FIR_RESET 0x003c_eb90 s14 OVERRIDE_003CEB90 f_003ceb90__generated;
        fake_fir_design PREV_FIR_DESIGN 0x003c_e7c0 s14 OVERRIDE_003CE7C0 f_003ce7c0__generated;
    }

    /// As [`run`], with the list 2 fakes installed.
    fn run2(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        install_extra();
        run(typed, entry, seeds, fix);
    }

    /// [`args`] after zeroing every argument register.
    fn args0(c: &mut Cpu, a: &[u32]) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r] = [0, 0];
        }
        args(c, a);
    }

    /// `SND_Cosf`: arguments below, around and above 2*pi, negative ones, zero, denormals and
    /// large multiples.
    #[test]
    fn cosf_boundary() {
        fn t(c: &mut Cpu) {
            a_cosf(c);
            let v = c.f[0];
            c.bus.write32(RES, v);
        }
        run(t, 0x003b_c840, 400, &|c, r, seed| {
            let x = match seed % 8 {
                0 => r.f32(1.0),
                1 => r.f32(7.0),
                2 => r.f32(100.0),
                3 => r.f32(20000.0),
                4 => 0,
                5 => 0x0000_0001 | (r.next_u32() & 0x007f_ffff),
                6 => 0x40c9_0fdb,
                _ => (6.2831855f32 * (1 + r.next_u32() % 50) as f32).to_bits(),
            };
            c.f[12] = x;
        });
    }

    /// `SND_SpuMemAlloc`: IOP allocations (faked), full lists, empty lists, gaps before, between
    /// and after the segments (the limits random, so the clamp moves the block start and cuts
    /// its size), sizes that fit the first, a later or no gap. Reaches every branch: the type
    /// 0x100 call, no room in the list, the empty list (fits and not), a fit at the first gap, in
    /// the middle (shifting the later entries), after the last, and no fit anywhere.
    #[test]
    fn spu_mem_alloc_boundary() {
        store_v0!(t, a_spu_mem_alloc);
        run2(t, 0x003c_4b70, 900, &|c, r, seed| {
            let list = DATA + 0x400;
            let count = if seed % 7 == 0 {
                0
            } else {
                1 + r.next_u32() % 5
            };
            let max = match seed % 9 {
                0 => count,
                1 => count + 1,
                _ => 16,
            };
            let l1 = r.next_u32() % 12;
            let mut pos = l1 + r.next_u32() % 3;
            fill(c, r, list, 16);
            for i in 0..count {
                pos += r.next_u32() % 12;
                let len = 1 + r.next_u32() % 10;
                c.bus.write16(list + 4 * i, pos as u16);
                c.bus.write16(list + 4 * i + 2, len as u16);
                pos += len;
            }
            let l2 = if seed % 5 == 0 {
                pos.saturating_sub(r.next_u32() % 4)
            } else {
                pos + r.next_u32() % 40
            };
            let l3 = if seed % 4 == 0 {
                l2.saturating_sub(r.next_u32() % 8)
            } else {
                l2 + r.next_u32() % 30
            };
            c.bus.write16(SPU_STATE + SPUMEM_COUNT, count as u16);
            c.bus.write16(SPU_STATE + SPUMEM_LIMIT1, l1 as u16);
            c.bus.write16(SPU_STATE + SPUMEM_LIMIT2, l2 as u16);
            c.bus.write16(SPU_STATE + SPUMEM_LIMIT3, l3 as u16);
            c.bus.write32(SPU_STATE + SPUMEM_LIST, list);
            c.bus.write16(SPUMEM_MAX, max as u16);
            let kind = if seed % 10 == 3 {
                0x100
            } else {
                r.next_u32() % 3
            };
            let size = match seed % 11 {
                0 => 0,
                1 => 0xffff_ff00,
                _ => (1 + r.next_u32() % 25) * 64 - r.next_u32() % 64,
            };
            args0(c, &[kind, size]);
        });
    }

    /// `SND_RoundSampleRate`: modes 0, 1 and others; rates around the three thresholds.
    #[test]
    fn round_sample_rate_boundary() {
        store_v0!(t, a_round_sample_rate);
        run(t, 0x003c_5660, 240, &|c, r, seed| {
            let mode = match seed % 6 {
                0 | 1 => 0,
                2 | 3 => 1,
                4 => 2,
                _ => pick(r, &[0xffff_ffff, 3, 0x1_0000]),
            };
            let wild = r.next_u32();
            let rate = pick(
                r,
                &[
                    0,
                    24000,
                    24001,
                    36000,
                    36001,
                    48000,
                    100000,
                    0xffff_fffb,
                    23999,
                    35999,
                    wild,
                ],
            );
            let out = DATA + 0x100;
            c.bus.write32(out, 0x1234_5678);
            args0(c, &[mode, rate, out]);
        });
    }
}
