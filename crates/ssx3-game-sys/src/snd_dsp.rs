//! The SND library's DSP, mixing, SPU-memory and effects helpers, native
//! (`docs/plans/single-loop.md`, cluster n5, list `list-n5-snd_dsp-1`).
//!
//! DSP kernels use live Rust buffers when available and guest memory otherwise.
//! The `a_*` functions are the thin register adapters of [`TYPED`].
//! The sound state block (`0x50ad00`: the SPU memory segment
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

use crate::abi::{arg, div, farg, mult, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32, madd4, mul4, sub4};
use crate::snd_ee::{DryBus, RAMP_BYTES, RenderBlock, Scratch, Words, native_port, with_mix};
use crate::snd_state::max_banks;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::float;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Bus, Cpu};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// A native filter uses its arguments. Only a replacement of the stage
/// itself gets the mixer set. Replacing an internal helper (FIR, resonator
/// or stretch loop) gives access only to the stage's arguments.
/// Unknown methods take the full loan.
pub(super) fn native_filter(method: u32) -> bool {
    match method {
        CLIP16_PROCESS => native_port!(CLIP16_PROCESS, a_dsp_clip16_process),
        RESAMPLE_PROCESS => native_port!(RESAMPLE_PROCESS, a_dsp_resample_process),
        DISTORTION_PROCESS => native_port!(DISTORTION_PROCESS, a_dsp_distortion_process),
        LOWPASS_PROCESS => native_port!(LOWPASS_PROCESS, a_dsp_lowpass_process),
        FIR_HIGHPASS_PROCESS => native_port!(FIR_HIGHPASS_PROCESS, a_dsp_fir_highpass_process),
        STRETCH_PROCESS => native_port!(STRETCH_PROCESS, a_dsp_stretch_process),
        FIR_PROCESS => native_port!(FIR_PROCESS, a_fir_process),
        FIR_LOWPASS_PROCESS => native_port!(FIR_LOWPASS_PROCESS, a_dsp_fir_lowpass_process),
        FIR_BANDPASS_PROCESS => native_port!(FIR_BANDPASS_PROCESS, a_dsp_fir_bandpass_process),
        GAIN_PROCESS => native_port!(GAIN_PROCESS, a_dsp_gain_process),
        SUM_PROCESS => native_port!(SUM_PROCESS, a_dsp_sum_process),
        RESONATOR_PROCESS => native_port!(RESONATOR_PROCESS, a_dsp_resonator_process),
        BLOCK_DELAY_PROCESS => native_port!(BLOCK_DELAY_PROCESS, a_dsp_block_delay_process),
        BUFFER_SOURCE_PROCESS => native_port!(BUFFER_SOURCE_PROCESS, a_dsp_buffer_source_process),
        ALLPASS_PROCESS => native_port!(ALLPASS_PROCESS, a_dsp_allpass_process),
        _ => false,
    }
}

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

/// A DSP stage object: the upstream stage (0: none) and the channel byte handed to it.
const DSP_UPSTREAM: u32 = 0x8;
const DSP_CHANNEL: u32 = 0x1a;

/// The distortion stage: the `A`, `B`, `C` tables of eight shorts (`SetAmount`), and what
/// `Process` reads of them: the low clip level (`A[0]`), the high one (`B[0]`) and the gain
/// (`C[0]`).
const DIST_A: u32 = 0x20;
const DIST_B: u32 = 0x30;
const DIST_C: u32 = 0x40;

/// The pan gain table: 256 entries of `(i16, i16)`.
const PAN_TABLE: u32 = 0x0044_dd78;

/// Entry points written into the DSP stage objects as their process method.
pub(super) const CLIP16_PROCESS: u32 = 0x003c_a6a8;
pub(super) const RESAMPLE_PROCESS: u32 = 0x003c_b540;
const DISTORTION_PROCESS: u32 = 0x003c_b328;

/// `1/17` (0x3d70f0f1): the ramp step over a 16-sample block.
const RAMP16_STEP_SCALE: FpuF32 = FpuF32(0x3d70_f0f1);

/// The 16 ramp weights of `SND_MixDeclick16`, `(16 - i) / 17`, as float bits.
const DECLICK_K: [u32; 16] = [
    0x3f70_f0f1, // 16/17
    0x3f61_e1e2, // 15/17
    0x3f52_d2d3, // 14/17
    0x3f43_c3c4, // 13/17
    0x3f34_b4b5, // 12/17
    0x3f25_a5a6, // 11/17
    0x3f16_9697, // 10/17
    0x3f07_8788, // 9/17
    0x3ef0_f0f1, // 8/17
    0x3ed2_d2d3, // 7/17
    0x3eb4_b4b5, // 6/17
    0x3e96_9697, // 5/17
    0x3e70_f0f1, // 4/17
    0x3e34_b4b5, // 3/17
    0x3df0_f0f1, // 2/17
    0x3d70_f0f1, // 1/17
];

/// `-32768.0f` and `32767.0f`: the clip range of `SND_DspClip16_Process`.
const CLIP_LO: u32 = 0xc700_0000;
const CLIP_HI: u32 = 0x46ff_fe00;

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

/// The resampler stage (`SND_DspResample`): the step per output sample (16.16; `0x10000` passes
/// the input through), the fractional read position, the started flag, how many of the four
/// frame samples were taken, and the last four input samples (the next block's look-back).
const RS_STEP: u32 = 0x1c;
const RS_POS: u32 = 0x20;
const RS_STARTED: u32 = 0x24;
const RS_TAKEN: u32 = 0x26;
pub(super) const RS_FRAME: u32 = 0x28;

ssx3_ee_rt::guest_struct! {
    /// Just the four carried samples. The node, including taken and pos,
    /// stays addressable by the chain management code.
    pub(super) struct Frame: 0x10 {
        0 => pub(super) samples: [u32; 4],
    }
    partial: true
}

/// The step that passes the input through (one input sample per output sample, 16.16).
const RS_UNITY: u32 = 0x1_0000;
/// Outputs per block of the interpolating loop (the old body's four VU0 quads).
const RS_BLOCK: u32 = 16;
/// `1 / 65536` (VU0 `vf1.x` in the old body): a 16-bit fraction to `[0, 1)`.
const RS_FRACTION: u32 = 0x3780_0000;

/// The upstream stage of `o` called as the resampler calls it: `(stage, a1, a2, a3)` with the
/// channel byte in `t0`; `None` without an upstream stage.
fn resample_upstream(c: &mut Cpu, o: u32, a1: u32, a2: u32, a3: u32) -> R<Option<i32>> {
    let stage = lw(c, o.wrapping_add(DSP_UPSTREAM));
    if stage == 0 {
        return Ok(None);
    }
    let method = lw(c, stage);
    c.g[T0][0] = c.lbu(o.wrapping_add(DSP_CHANNEL));
    // Interpolation swaps the buffers. The render block is the
    // upstream stage's scratch (a2), unused by native decoders. Unity
    // already lends the entire output, including any leading frame.
    let run = |c: &mut Cpu| gcall(c, method, [stage, a1, a2, a3]);
    let result = if let Some(decoder) = crate::snd_dec::private_decoder(c, method, stage) {
        crate::snd_ee::lend_mix_buffers(c, &[a2, a3, o.wrapping_add(RS_FRAME), decoder], run)?
    } else {
        run(c)?
    };
    Ok(Some(result as i32))
}

/// The end of the input (an upstream result `<= 0`): the stage counts as started, its frame is
/// cleared, the result goes back as it is.
fn resample_ended(c: &mut Cpu, o: u32, r: i32) -> u32 {
    if lh(c, o.wrapping_add(RS_STARTED)) == 0 {
        sh(c, o.wrapping_add(RS_STARTED), 1);
    }
    c.with_view::<Frame, _>(o.wrapping_add(RS_FRAME), |frame| frame.samples = [0; 4]);
    r as u32
}

/// Reading and updating the frame stay on opposite sides of the upstream
/// call. Overlapping guest buffers can alias the node, so preserve word order there.
fn keep_frame(c: &mut Cpu, o: u32, src: u32, next: Option<[u32; 4]>) {
    let at = o.wrapping_add(RS_FRAME);
    c.with_live::<Frame, _>(at, |bus, frame| {
        let mut dest = Words {
            base: at,
            samples: frame.map(|f| &mut f.samples[..]),
        };
        for k in 0..4 {
            let p = src.wrapping_add(4 * k);
            let v = match next {
                Some(words) => words[k as usize],
                None => bus.read32(p),
            };
            dest.write(bus, at.wrapping_add(4 * k), v);
        }
    });
}

#[inline]
fn sample(bus: &mut Bus, scratch: Option<&Scratch>, base: u32, at: u32) -> u32 {
    match scratch.and_then(|s| s.samples.get((at.wrapping_sub(base) >> 2) as usize)) {
        Some(&v) => v,
        None => bus.read32(at),
    }
}

fn prepend(c: &mut Cpu, o: u32, input: u32, first: i32, end: i32, started: bool) -> u32 {
    let at = o.wrapping_add(RS_FRAME);
    c.with_live_buffers::<Scratch, Frame, _>(input, at, |bus, mut scratch, frame| {
        let mut cur = input;
        for k in first..end {
            let v = if !started {
                0
            } else if let Some(word) = frame.as_ref().and_then(|f| f.samples.get(k as usize)) {
                *word
            } else {
                bus.read32(at.wrapping_add((k as u32) << 2))
            };
            let i = (k - first) as usize;
            if let Some(word) = scratch.as_mut().and_then(|s| s.samples.get_mut(i)) {
                *word = v;
            } else {
                bus.write32(cur, v);
            }
            cur = cur.wrapping_add(4);
        }
        cur
    })
}

/// `int SND_DspResample_Process(SND_DspResample *o, int n, float *in, float *out)` (0x3cb540):
/// the DSP chain's sample-rate stage, `n` output samples.
///
/// At step `0x10000` the upstream stage writes straight to `out`: before it, the frame samples
/// not yet taken (`4 - taken`) go first (once started), or the request grows by them (first
/// call); afterwards the last four samples become the frame. Otherwise the upstream stage fills
/// `in` after the frame's four samples (or `taken` zeros on the first call) with the
/// `(step * n + pos) >> 16` samples needed, and each output is the linear interpolation
/// `x0 + (x1 - x0) * frac / 65536` between the two samples around its 16.16 position, computed
/// with VU0 float rules 16 at a time; the position's fraction and the four samples from its
/// integer part on are kept.
///
/// The block loop needs `n` to be a positive multiple of 16 (every caller asks for whole
/// blocks). The old loop ends on a pointer compare and never ends otherwise, writing on through
/// memory; here that halts the machine with a message instead (the one exit that differs from
/// the old body).
///
/// Returns `n`, or the upstream's result when it is `<= 0` (the input ended). The old body is
/// hand-written MMI/VU0 code; it reads no register its caller does not pass (`s0`..`s7`, `t6`..`t9`
/// are its scratch, written before they are read). Not reproduced: its scratch GPRs, `vf1`..`vf13`
/// (the sound pass saves and restores VU0 around the mix), `SA`, `HI`/`LO`, the stack frame.
pub fn dsp_resample_process(c: &mut Cpu, o: u32, n: u32, input: u32, out: u32) -> R<u32> {
    let step = lw(c, o.wrapping_add(RS_STEP));
    if step == RS_UNITY {
        // Upstream writes directly at a possibly shifted address. Keep the
        // prefix and the history reload in the same lend, including short returns.
        return c.lend_whole(&[out], |c| resample_pass_through(c, o, n, input, out));
    }
    if n > 512
        || input.abs_diff(out) < RenderBlock::SIZE
        || (out.wrapping_sub(input) < Scratch::SIZE && input == crate::snd_ee::scratch_base(c))
    {
        return c.lend_whole(&[input, out], |c| {
            resample_interpolate(c, o, n, input, out, step)
        });
    }
    resample_interpolate(c, o, n, input, out, step)
}

fn resample_interpolate(c: &mut Cpu, o: u32, n: u32, input: u32, out: u32, step: u32) -> R<u32> {
    let pos = lw(c, o.wrapping_add(RS_POS));
    let mut need = ((step as i32).wrapping_mul(n as i32) as u32).wrapping_add(pos) >> 16;
    let mut cur = if lh(c, o.wrapping_add(RS_STARTED)) != 0 {
        prepend(c, o, input, 0, 4, true)
    } else {
        let taken = lh(c, o.wrapping_add(RS_TAKEN));
        need = need.wrapping_add(4).wrapping_sub(taken as u32);
        prepend(c, o, input, 0, taken, false)
    };
    if (need as i32) > 0
        && let Some(r) = resample_upstream(c, o, need, out, cur)?
        && r <= 0
    {
        return Ok(resample_ended(c, o, r));
    }
    // The samples start `4 - taken` before the cursor (the frame's untaken ones).
    if lh(c, o.wrapping_add(RS_STARTED)) == 0 {
        sh(c, o.wrapping_add(RS_STARTED), 1);
    } else {
        let taken = lh(c, o.wrapping_add(RS_TAKEN));
        cur = cur.wrapping_sub((4i32.wrapping_sub(taken) as u32) << 2);
    }

    if (n as i32) <= 0 || !n.is_multiple_of(RS_BLOCK) {
        return Err(stuck_halt(
            c,
            "SND_DspResample_Process: the output count is not a positive multiple of 16 \
             (the old block loop never ends)",
        ));
    }
    // RS_BLOCK outputs per block: positions pos + step * m, m = 0..RS_BLOCK.
    let step = lw(c, o.wrapping_add(RS_STEP));
    let mut pos = lw(c, o.wrapping_add(RS_POS));
    let end = out.wrapping_add(n << 2);
    let scale = VuF32(RS_FRACTION);
    let (src, next) =
        c.with_live_buffers::<RenderBlock, Scratch, _>(out, input, |bus, mut block, scratch| {
            let mut at = out;
            loop {
                // All of a block's outputs are computed before any is stored, as the old body loads
                // its 16 inputs before its `sqc2`s: `out` may be the input buffer.
                let mut y = [0u32; RS_BLOCK as usize];
                for (i, y) in y.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let p: [u32; 4] = std::array::from_fn(|l| {
                        pos.wrapping_add(step.wrapping_mul((4 * i + l) as u32))
                    });
                    let t = p.map(|p| VuF32(float::from_fixed((p & 0xffff) as i32, 0)));
                    let src = p.map(|p| cur.wrapping_add((p >> 16) << 2));
                    let x0 = src.map(|src| VuF32(sample(bus, scratch.as_deref(), input, src)));
                    let x1 = src.map(|src| {
                        VuF32(sample(bus, scratch.as_deref(), input, src.wrapping_add(4)))
                    });
                    *y = madd4(x0, sub4(x1, x0), mul4(t, [scale; 4])).map(|y| y.0);
                }
                if let Some(block) = &mut block {
                    let first = (at.wrapping_sub(out) >> 2) as usize;
                    block.samples[first..first + y.len()].copy_from_slice(&y);
                } else {
                    for (m, y) in y.iter().enumerate() {
                        bus.write32(at.wrapping_add(4 * m as u32), *y);
                    }
                }
                pos = pos.wrapping_add(step.wrapping_mul(RS_BLOCK));
                at = at.wrapping_add(4 * RS_BLOCK);
                if at == end {
                    break;
                }
            }
            let taken = bus.read16(o.wrapping_add(RS_TAKEN)) as i16 as u32;
            let src = cur.wrapping_add(((pos >> 16).wrapping_sub(taken)) << 2);
            let next = scratch.map(|s| {
                std::array::from_fn(|k| sample(bus, Some(s), input, src.wrapping_add(4 * k as u32)))
            });
            (src, next)
        });
    keep_frame(c, o, src, next);
    sw(c, o.wrapping_add(RS_POS), pos & 0xffff);
    Ok(n)
}

/// [`dsp_resample_process`] at step [`RS_UNITY`].
fn resample_pass_through(c: &mut Cpu, o: u32, n: u32, input: u32, out: u32) -> R<u32> {
    let mut at = out;
    let mut count = n;
    if lh(c, o.wrapping_add(RS_STARTED)) != 0 {
        // `out` is the caller's buffer, apart from the stage object: `taken` is read once.
        let taken = lh(c, o.wrapping_add(RS_TAKEN));
        at = prepend(c, o, out, taken, 4, true);
    } else {
        let taken = lh(c, o.wrapping_add(RS_TAKEN));
        count = n.wrapping_add(4).wrapping_sub(taken as u32);
    }
    let r = match resample_upstream(c, o, count, input, at)? {
        Some(r) => r,
        None => n as i32,
    };
    if r <= 0 {
        return Ok(resample_ended(c, o, r));
    }
    let src = if lh(c, o.wrapping_add(RS_STARTED)) != 0 {
        at.wrapping_add(n << 2).wrapping_sub(0x10)
    } else {
        let taken = lh(c, o.wrapping_add(RS_TAKEN));
        sh(c, o.wrapping_add(RS_STARTED), 1);
        at.wrapping_add((n.wrapping_sub(taken as u32)) << 2)
    };
    keep_frame(c, o, src, None);
    Ok(n)
}

/// `void SND_DspResample_SetRate(SND_DspResample* r, int rate)` (0x3cb538): store the rate.
pub fn dsp_resample_set_rate(c: &mut Cpu, r: u32, rate: u32) {
    sw(c, r.wrapping_add(RS_STEP), rate);
}

/// `void SND_DspResample_Init(SND_DspResample* self)` (0x3cbb28): install the process method and
/// clear the counters (`+4`, `+0x20`, the halfwords `+0x24`, `+0x26`) and the four words
/// `+0x28..+0x34`.
pub fn dsp_resample_init(c: &mut Cpu, this: u32) {
    sw(c, this.wrapping_add(4), 0);
    sw(c, this.wrapping_add(0x20), 0);
    sw(c, this, RESAMPLE_PROCESS);
    sh(c, this.wrapping_add(0x24), 0);
    sh(c, this.wrapping_add(0x26), 0);
    if crate::snd_memory::in_heap(c, this, RS_FRAME + Frame::SIZE) {
        c.object::<Frame>(this.wrapping_add(RS_FRAME)).samples = [0; 4];
    } else {
        for off in [0x34, 0x30, 0x2c, 0x28] {
            sw(c, this.wrapping_add(off), 0);
        }
    }
}

/// `void SND_DspClip16_Init(DspClip16* self)` (0x3ca7a0): the process method and a cleared state
/// word.
pub fn dsp_clip16_init(c: &mut Cpu, this: u32) {
    sw(c, this.wrapping_add(4), 0);
    sw(c, this, CLIP16_PROCESS);
}

/// `void SND_DspDistortion_Init(Distortion* f)` (0x3cb528): the process method.
pub fn dsp_distortion_init(c: &mut Cpu, f: u32) {
    sw(c, f, DISTORTION_PROCESS);
}

/// A replacement can reach every mixer buffer through the mixer globals.
fn call_stage(c: &mut Cpu, method: u32, args: [u32; 4]) -> R<u32> {
    let run = |c: &mut Cpu| gcall(c, method, args);
    if native_filter(method) {
        c.lend_whole(&args[2..], run)
    } else {
        let decoder = crate::snd_dec::private_decoder(c, method, args[0]).unwrap_or(0);
        crate::snd_ee::lend_mix_buffers(c, &[args[2], args[3], decoder], run)
    }
}

/// Call the upstream stage of the DSP stage object `o` if it has one, as the stages do:
/// `(stage, count, out, in)` with the channel byte in `t0`. `Some(result)` when the result is not
/// positive (the caller returns it as is); `None` when the stage should go on.
fn call_upstream(c: &mut Cpu, o: u32, count: u32, out: u32, input: u32) -> R<Option<u32>> {
    let stage = lw(c, o.wrapping_add(DSP_UPSTREAM));
    if stage == 0 {
        return Ok(None);
    }
    let channel = c.lbu(o.wrapping_add(DSP_CHANNEL));
    c.g[T0][0] = channel;
    let method = lw(c, stage);
    let r = call_stage(c, method, [stage, count, out, input])?;
    Ok(if (r as i32) <= 0 { Some(r) } else { None })
}

/// `int SND_DspClip16_Process(DspClip16* o, int count, float* in, s16* out)` (0x3ca6a8): the last
/// stage of a sound DSP chain. An upstream stage runs first (a result `<= 0` is returned as is);
/// then `count` floats from `in` are clamped to `[-32768, 32767]` (VU0 `MAX`, `MINI`, truncating
/// `FTOI`) and packed as 16-bit samples into `out`, 16 per step (four quadwords in, two out; the
/// first step always runs, and a count that is not a multiple of 16 still writes whole steps).
/// Returns `count`.
pub fn dsp_clip16_process(c: &mut Cpu, o: u32, count: u32, input: u32, out: u32) -> R<u32> {
    if let Some(r) = call_upstream(c, o, count, out, input)? {
        return Ok(r);
    }
    let mut left = count as i32;
    let (mut src, mut dst) = (input, out);
    c.with_live::<DryBus, _>(input, |bus, dry| {
        loop {
            let mut half = [0u16; 16];
            for q in 0..4u32 {
                let at = src.wrapping_add(0x10 * q);
                let lanes: [u32; 4] = if let Some(plane) = &dry {
                    let start = (at.wrapping_sub(input) / 4) as usize;
                    std::array::from_fn(|i| plane.samples[start + i])
                } else {
                    let v = bus.read128(at);
                    std::array::from_fn(|i| (v >> (32 * i)) as u32)
                };
                for (l, x) in lanes.into_iter().enumerate() {
                    let m = float::min(float::max(x, CLIP_LO), CLIP_HI);
                    half[4 * q as usize + l] = float::to_fixed(m, 0) as u16;
                }
            }
            for q in 0..2usize {
                let mut v = 0u128;
                for l in 0..8usize {
                    v |= (half[8 * q + l] as u128) << (16 * l);
                }
                bus.write128(dst.wrapping_add(0x10 * q as u32), v);
            }
            left = left.wrapping_sub(16);
            if left <= 0 {
                break;
            }
            src = src.wrapping_add(0x40);
            dst = dst.wrapping_add(0x20);
        }
    });
    Ok(count)
}

/// `int SND_DspDistortion_Process(Distortion* k, int n, short* src, short* dst)` (0x3cb328): an
/// upstream stage runs first (a result `<= 0` is returned as is). Then four `int16` samples at a
/// time (`ceil(n / 4)` steps; none for `n <= 0`) are hard-clipped between the low (`+0x20`) and
/// high (`+0x30`) level, scaled by `gain / 128` (`+0x40`, arithmetic shift) and written to `dst`;
/// the four inputs of a step are read before its first store. Returns `n`.
pub fn dsp_distortion_process(c: &mut Cpu, k: u32, n: u32, src: u32, dst: u32) -> R<u32> {
    if let Some(r) = call_upstream(c, k, n, dst, src)? {
        return Ok(r);
    }
    let n = n as i32;
    if n <= 0 {
        return Ok(n as u32);
    }
    let (mut rd, mut wr) = (src, dst);
    let mut fed = 0i32;
    loop {
        let lo = lh(c, k.wrapping_add(DIST_A));
        let hi = lh(c, k.wrapping_add(DIST_B));
        let mut clipped = [0i32; 4];
        for (j, slot) in clipped.iter_mut().enumerate() {
            let x = lh(c, rd.wrapping_add(2 * j as u32));
            *slot = if hi < x {
                hi
            } else if x < lo {
                lo
            } else {
                x
            };
        }
        for (j, v) in clipped.iter().enumerate() {
            let gain = lh(c, k.wrapping_add(DIST_C));
            sh(
                c,
                wr.wrapping_add(2 * j as u32),
                (gain.wrapping_mul(*v) >> 7) as u32,
            );
        }
        fed = fed.wrapping_add(4);
        rd = rd.wrapping_add(8);
        wr = wr.wrapping_add(8);
        if fed >= n {
            break;
        }
    }
    Ok(n as u32)
}

/// `void SND_DspDistortion_SetAmount(Distortion* f, int x)` (0x3cb4a8): fill the eight entries of
/// the `A`, `B`, `C` tables from the amount `x`: with `clip = (x * 0x7d00) >> 15` and
/// `ceiling = 0x7fff - clip`, `A[i] = clip - 0x8000`, `B[i] = ceiling` and
/// `C[i] = 0x3fde00 / (short)ceiling` (the hardware `div`, so a zero ceiling divides the way the
/// console does).
pub fn dsp_distortion_set_amount(c: &mut Cpu, f: u32, x: u32) {
    let clip = (mult(c, x, 0x7d00) as i32) >> 15;
    let ceiling = 0x7fffi32.wrapping_sub(clip);
    let a = clip.wrapping_sub(0x8000);
    sh(c, f.wrapping_add(DIST_A), a as u32);
    let (q, _) = div(c, 0x003f_de00, ceiling as i16 as i32 as u32);
    sh(c, f.wrapping_add(DIST_B), ceiling as u32);
    sh(c, f.wrapping_add(DIST_C), q);
    // Entries 1..8 copy entry 0.
    for i in 1..8u32 {
        for off in [DIST_A, DIST_B, DIST_C] {
            let v = lhu(c, f.wrapping_add(off));
            sh(c, f.wrapping_add(off).wrapping_add(2 * i), v);
        }
    }
}

/// `void SND_DspResonator_Run(RESONSTATE* s, int n, float* in, float* out)` (0x3cf300): a
/// two-pole resonator over `n` samples. The state holds the sample rate (`+0x1c`, int), the
/// frequency (`+0x20`) and bandwidth (`+0x24`), the coefficients `a0` (`+0x28`), the cosine
/// factor (`+0x2c`), the gain (`+0x30`) and the two previous outputs (`+0x38`, `+0x3c`). When the
/// resonance is in range (bandwidth below `2 * rate / pi`, `0 < frequency < rate / 2`) each output
/// is `gain * (in + 1e-20) + (a0 + a0) * cos * y1 - a0 * a0 * y2` and the history shifts;
/// otherwise the input is copied through. Every float operation is the FPU's, in the old order,
/// and the state is read and written in the old order (so an output that overlaps it behaves the
/// same).
pub fn dsp_resonator_run(c: &mut Cpu, s: u32, n: u32, input: u32, out: u32) {
    const RATE: u32 = 0x1c;
    const FREQ: u32 = 0x20;
    const BANDWIDTH: u32 = 0x24;
    const A0: u32 = 0x28;
    const COS: u32 = 0x2c;
    const GAIN: u32 = 0x30;
    const Y1: u32 = 0x38;
    const Y2: u32 = 0x3c;
    let n = (n as i32).max(0);
    let pi = FpuF32(0x4049_0fdb); // 3.1415927f
    let rate = lw(c, s.wrapping_add(RATE)) as i32;
    let rate_f = FpuF32::from_i32(rate);
    let limit = (rate_f + rate_f).div(pi);
    let mut resonant = false;
    if rf(c, s.wrapping_add(BANDWIDTH)).lt(limit) {
        let freq = rf(c, s.wrapping_add(FREQ));
        if FpuF32::ZERO.lt(freq) && freq.lt(FpuF32::from_i32(rate >> 1)) {
            resonant = true;
        }
    }
    let (mut inp, mut outp) = (input, out);
    if resonant {
        let tiny = FpuF32(0x1e3c_e508); // 1e-20f
        for _ in 0..n {
            let a0 = rf(c, s.wrapping_add(A0));
            let sample = rf(c, inp);
            let a0_twice = a0 + a0;
            let cos = rf(c, s.wrapping_add(COS));
            let biased = sample + tiny;
            let y1 = rf(c, s.wrapping_add(Y1));
            let gain = rf(c, s.wrapping_add(GAIN));
            let a0_sq = a0 * a0;
            let feedback = a0_twice * cos;
            let y2 = rf(c, s.wrapping_add(Y2));
            let scaled = gain * biased;
            inp = inp.wrapping_add(4);
            let damp = a0_sq * y2;
            let fb = feedback * y1;
            let result = (scaled + fb) - damp;
            wf(c, outp, result);
            let y1_now = rf(c, s.wrapping_add(Y1));
            wf(c, s.wrapping_add(Y2), y1_now);
            let stored = rf(c, outp);
            outp = outp.wrapping_add(4);
            wf(c, s.wrapping_add(Y1), stored);
        }
    } else {
        for _ in 0..n {
            let sample = rf(c, inp);
            inp = inp.wrapping_add(4);
            wf(c, outp, sample);
            outp = outp.wrapping_add(4);
        }
    }
}

// --- Mixing. -----------------------------------------------------------------------------------------

/// `void SND_MixAddRamp16(const float* src, float* dst, float g0, float g1)` (0x3c7828): mix 16
/// samples into `dst` with a linear gain ramp, `dst[i] += src[i] * (g0 + step * (i + 1))`,
/// `step = (g1 - g0) / 17` (gain 2 as `step + step`, gains 3..16 as `step * k`).
///
/// The original interleaves its loads and stores, and the order is observable when `src` and
/// `dst` overlap (in-place mixing): `dst[0..4]` and `src[0]` are read first, `dst[4..8]` after the
/// first store, `dst[8..12]` after the second, `src[1..12]` each after the store before it, and
/// `src[12]`, `dst[12..16]` after `dst[11]` is stored. That order is kept.
pub fn mix_add_ramp16(c: &mut Cpu, src: u32, dst: u32, g0: FpuF32, g1: FpuF32) {
    let step = (g1 - g0) * RAMP16_STEP_SCALE;
    let k = |n: u32| FpuF32((n as f32).to_bits());
    let mut gain = [FpuF32::ZERO; 17];
    gain[1] = g0 + step;
    gain[2] = g0 + (step + step);
    for n in 3..=16usize {
        gain[n] = g0 + step * k(n as u32);
    }
    with_mix(c, src, dst, RAMP_BYTES, |c, block, dry| {
        let source = Words {
            base: src,
            samples: block,
        };
        let mut dest = Words {
            base: dst,
            samples: dry,
        };
        let mix = |c: &mut Bus, dest: &mut Words<'_>, d: FpuF32, i: u32| {
            let sample = FpuF32(source.get(c, src.wrapping_add(4 * i)));
            dest.write(
                c,
                dst.wrapping_add(4 * i),
                (d + sample * gain[i as usize + 1]).0,
            );
        };
        let mut d = [FpuF32::ZERO; 16];
        let s0 = FpuF32(source.get(c, src));
        for i in 0..4u32 {
            d[i as usize] = FpuF32(dest.get(c, dst.wrapping_add(4 * i)));
        }
        dest.write(c, dst, (d[0] + s0 * gain[1]).0);
        for i in 4..8u32 {
            d[i as usize] = FpuF32(dest.get(c, dst.wrapping_add(4 * i)));
        }
        mix(c, &mut dest, d[1], 1);
        for i in 8..12u32 {
            d[i as usize] = FpuF32(dest.get(c, dst.wrapping_add(4 * i)));
        }
        for i in 2..12u32 {
            mix(c, &mut dest, d[i as usize], i);
        }
        let s12 = FpuF32(source.get(c, src.wrapping_add(48)));
        for i in 12..16u32 {
            d[i as usize] = FpuF32(dest.get(c, dst.wrapping_add(4 * i)));
        }
        dest.write(c, dst.wrapping_add(48), (d[12] + s12 * gain[13]).0);
        for i in 13..16u32 {
            mix(c, &mut dest, d[i as usize], i);
        }
    });
}

/// `void SND_MixDeclick16(float* ramp, float* samples)` (0x3c7600): fade 16 samples in:
/// `samples[i] += *ramp * (16 - i) / 17` (the weights are the game's float constants; product,
/// then sum, both truncating), then consume the ramp (`*ramp = 0`).
pub fn mix_declick16(c: &mut Cpu, ramp: u32, samples: u32) {
    c.with_live::<DryBus, _>(samples, |bus, dry| {
        let mut dest = Words {
            base: samples,
            samples: dry.map(|plane| &mut plane.samples[..]),
        };
        for (i, k) in DECLICK_K.iter().enumerate() {
            let weighted = FpuF32(bus.read32(ramp)) * FpuF32(*k);
            let at = samples.wrapping_add(4 * i as u32);
            let value = FpuF32(dest.get(bus, at)) + weighted;
            dest.write(bus, at, value.0);
        }
    });
    sw(c, ramp, 0);
}

// --- Register adapters. -------------------------------------------------------------------------

fn a_spu_mem_clamp_block(c: &mut Cpu) {
    spu_mem_clamp_block(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dsp_resample_set_rate(c: &mut Cpu) {
    dsp_resample_set_rate(c, arg(c, 0), arg(c, 1));
    ret(c);
}

pub(super) fn a_dsp_clip16_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_clip16_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

pub(super) fn a_dsp_resample_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_resample_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_mix_add_ramp16(c: &mut Cpu) {
    mix_add_ramp16(c, arg(c, 0), arg(c, 1), farg(c, 0), farg(c, 1));
    ret(c);
}

fn a_fire_events(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fire_events(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_mix_declick16(c: &mut Cpu) {
    mix_declick16(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dsp_resample_init(c: &mut Cpu) {
    dsp_resample_init(c, arg(c, 0));
    ret(c);
}

fn a_spu_mem_set_base(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spu_mem_set_base(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_spu_mem_get_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spu_mem_get_free(c, arg(c, 0));
    done(c, ra, r);
}

fn a_spu_mem_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spu_mem_free(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_dsp_clip16_init(c: &mut Cpu) {
    dsp_clip16_init(c, arg(c, 0));
    ret(c);
}

fn a_fx_flags_to_mask(c: &mut Cpu) {
    let v = fx_flags_to_mask(arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_pan_lookup(c: &mut Cpu) {
    pan_lookup(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_pan_fix_quadrant(c: &mut Cpu) {
    pan_fix_quadrant(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3) as i32,
        arg(c, 4) as i32,
    );
    ret(c);
}

fn a_dsp_distortion_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_distortion_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_distortion_set_amount(c: &mut Cpu) {
    dsp_distortion_set_amount(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dsp_distortion_init(c: &mut Cpu) {
    dsp_distortion_init(c, arg(c, 0));
    ret(c);
}

fn a_dsp_resonator_run(c: &mut Cpu) {
    dsp_resonator_run(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_sinf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = sinf(c, farg(c, 0)) {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- List 2: cosine, SPU allocation, the DSP node list, the low-pass and FIR stages, the time
// stretcher. ----------------------------------------------------------------------------------------

/// `sceSifAllocIopHeap(size)`.
const SIF_ALLOC_IOP_HEAP: u32 = 0x0042_aba0;
/// The soft-float `fptodp` (float in `f12`, double in `v0`) and `dpcmp(a, b)` (sign of `a - b`).
const FPTODP: u32 = 0x0041_3af8;
const DPCMP: u32 = 0x0041_2500;
const FIR_PROCESS: u32 = 0x003c_ebe8;
const STRETCH_CROSSFADE: u32 = 0x003c_aa28;
/// Entry points written into the DSP stage objects as their process method.
const LOWPASS_PROCESS: u32 = 0x003c_a7b8;
const FIR_HIGHPASS_PROCESS: u32 = 0x003c_a900;

#[cfg(test)]
/// The segment count limit of the SPU memory manager (`0x510000 - 0x56f0`, `u16`: the settings'
/// `maxbanks`).
const SPUMEM_MAX: u32 = 0x0050_a910;

/// A DSP node: the free callback (`+4`), the two input links (`+8`, `+0xc`), the two output links
/// (`+0x10`, `+0x14`), the requester slot byte (`+0x1a`) and the clean flag byte (`+0x1b`).
const NODE_RESTORE: u32 = 0x4;
const NODE_NEXT: u32 = 0x8;
const NODE_NEXT2: u32 = 0xc;
const NODE_PREV1: u32 = 0x10;
const NODE_PREV2: u32 = 0x14;
const NODE_REQUESTER: u32 = 0x1a;
const NODE_CLEAN: u32 = 0x1b;

/// The one-pole low-pass state: `[state, leakage, gain]` floats from `+0x1c`.
const LP_STATE: u32 = 0x1c;
const LP_LEAKAGE: u32 = 0x20;
const LP_GAIN: u32 = 0x24;

/// The FIR stage: the FIR state at `+0x20` and the low cutoff at `+0x114`.
const FIR_STATE: u32 = 0x20;
const FIR_CUT_LOW: u32 = 0x114;

/// The time stretcher (`TIMESTRETCHSTATE`).
const TS_SIDEBAND: u32 = 0x1c;
const TS_RATIO: u32 = 0x24;
const TS_ERROR: u32 = 0x28;
const TS_WINDOW: u32 = 0x2c;
const TS_FRAMES_LEFT: u32 = 0x30;
const TS_INPUT_SAMPLES: u32 = 0x34;
const TS_OUTPUT_SAMPLES: u32 = 0x38;
const TS_OUTPUT_START: u32 = 0x3c;
const TS_INPUT: u32 = 0x40;
const TS_OUTPUT: u32 = 0x838;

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

/// `void SND_DspRemove(SND_DspNode** head, SND_DspNode* node)` (0x3c8fb0): unlinks `node` from the
/// singly linked list at `*head` (`+8` is the next link); the successor's back link (`+0x10`)
/// points at the predecessor. Nothing is freed. A list that never reaches the node or the end
/// (a cycle) never ended on the console; it halts here after a bound.
pub fn dsp_remove(c: &mut Cpu, head: u32, node: u32) -> R<()> {
    const WALK_BOUND: u32 = 1 << 24;
    let mut prev = lw(c, head);
    let mut cur = lw(c, prev.wrapping_add(NODE_NEXT));
    if node == prev {
        sw(c, head, cur);
        return Ok(());
    }
    let mut steps = 0u32;
    while cur != 0 {
        if cur == node {
            let next = lw(c, node.wrapping_add(NODE_NEXT));
            if next != 0 {
                sw(c, next.wrapping_add(NODE_PREV1), prev);
            }
            let v0 = lw(c, prev.wrapping_add(NODE_NEXT));
            let after = lw(c, v0.wrapping_add(NODE_NEXT));
            sw(c, prev.wrapping_add(NODE_NEXT), after);
            break;
        }
        prev = cur;
        cur = lw(c, prev.wrapping_add(NODE_NEXT));
        steps += 1;
        if steps == WALK_BOUND {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "SND_DspRemove: the node list never ends (the old loop never ended)",
            );
            return Err(Unwound);
        }
    }
    Ok(())
}

/// `int SND_DspNode_CallFree(SND_DspNode* node)` (0x3c9010): runs the node's restore callback
/// (`+4`, with the node) when it has one; returns 0.
pub fn dsp_node_call_free(c: &mut Cpu, node: u32) -> R<u32> {
    let restore = lw(c, node.wrapping_add(NODE_RESTORE));
    if restore != 0 {
        gcall(c, restore, [node])?;
    }
    Ok(0)
}

/// `int SND_DspNode_DestroyTree(SND_DspNode* node)` (0x3c9040): destroys the two input nodes
/// (`+8`, then `+0xc`) that are set and not yet clean (`+0x1b` zero), runs the node's restore
/// callback (`+4`, with the node), then marks the node clean. Returns 1.
pub fn dsp_node_destroy_tree(c: &mut Cpu, node: u32) -> R<u32> {
    for off in [NODE_NEXT, NODE_NEXT2] {
        let child = lw(c, node.wrapping_add(off));
        if child != 0 && c.lbu(child.wrapping_add(NODE_CLEAN)) == 0 {
            call_dsp_node_destroy_tree(c, child)?;
        }
    }
    let restore = lw(c, node.wrapping_add(NODE_RESTORE));
    if restore != 0 {
        gcall(c, restore, [node])?;
    }
    c.sb(node.wrapping_add(NODE_CLEAN), 1);
    Ok(1)
}

/// `int SND_DspNode_Connect(SND_DspNode* source, SND_DspNode* dest, int outSlot, int inSlot)`
/// (0x3c90c0): links the source's output `outSlot` (1: `+0x10`, 2: `+0x14`) to the destination's
/// input `inSlot` (1: `+8`, 2: `+0xc`) when that input is free: `source.prev = dest`,
/// `dest.requester = outSlot`, `dest.next = source`. Returns 0 when linked, -1 for any other
/// slot or a taken input.
pub fn dsp_node_connect(c: &mut Cpu, source: u32, dest: u32, out_slot: u32, in_slot: u32) -> u32 {
    let prev = match out_slot {
        1 => NODE_PREV1,
        2 => NODE_PREV2,
        _ => return (-1i32) as u32,
    };
    let next = match in_slot {
        1 => NODE_NEXT,
        2 => NODE_NEXT2,
        _ => return (-1i32) as u32,
    };
    if lw(c, dest.wrapping_add(next)) != 0 {
        return (-1i32) as u32;
    }
    sw(c, source.wrapping_add(prev), dest);
    c.sb(dest.wrapping_add(NODE_REQUESTER), out_slot as u64);
    sw(c, dest.wrapping_add(next), source);
    0
}

/// `int SND_DspLowpass_Process(LowpassNode* self, int n, float* a2, float* a3)` (0x3ca7b8): the
/// one-pole low-pass stage. An upstream stage runs first with the two buffers swapped (`a3`,
/// `a2`); a result `<= 0` is returned as is. Then `n` samples go from `a2` to `a3`:
/// `state = state * leakage + gain * in`, each result stored in the state and the output (the
/// input, the state and its coefficients are read before either store). Returns `n`.
pub fn dsp_lowpass_process(c: &mut Cpu, this: u32, n: u32, a2: u32, a3: u32) -> R<u32> {
    if let Some(r) = call_upstream(c, this, n, a3, a2)? {
        return Ok(r);
    }
    if (n as i32) > 0 {
        let (mut input, mut out) = (a2, a3);
        for _ in 0..n {
            let x = rf(c, input);
            let state = rf(c, this.wrapping_add(LP_STATE));
            let leakage = rf(c, this.wrapping_add(LP_LEAKAGE));
            let gain = rf(c, this.wrapping_add(LP_GAIN));
            input = input.wrapping_add(4);
            let acc = state * leakage + gain * x;
            wf(c, this.wrapping_add(LP_STATE), acc);
            wf(c, out, acc);
            out = out.wrapping_add(4);
        }
    }
    Ok(n)
}

/// `int SND_DspLowpass_Init(LowpassNode* self)` (0x3ca870): the process method, no upstream or
/// links, not clean, no callback, cleared filter state. Returns 0.
pub fn dsp_lowpass_init(c: &mut Cpu, this: u32) -> u32 {
    sw(c, this.wrapping_add(LP_STATE), 0);
    sw(c, this.wrapping_add(NODE_NEXT), 0);
    sw(c, this, LOWPASS_PROCESS);
    sw(c, this.wrapping_add(NODE_NEXT2), 0);
    sw(c, this.wrapping_add(NODE_PREV1), 0);
    sw(c, this.wrapping_add(NODE_PREV2), 0);
    c.sb(this.wrapping_add(NODE_CLEAN), 0);
    sw(c, this.wrapping_add(NODE_RESTORE), 0);
    0
}

/// `void SND_DspLowpass_SetParams(LowpassNode* self, const int* params)` (0x3ca8a0): the one-pole
/// coefficients: `cutoff = 2 * p0 / p1` (float division), `leakage = 1 - cutoff`, both scaled by
/// the gain `p2 / 256` (the gain is read again after the first store) and stored at `+0x24`
/// (the cutoff) and `+0x20` (the leakage).
pub fn dsp_lowpass_set_params(c: &mut Cpu, this: u32, params: u32) {
    let p0 = FpuF32::from_i32(lw(c, params) as i32);
    let p1 = FpuF32::from_i32(lw(c, params.wrapping_add(4)) as i32);
    let scale = FpuF32(0x3b80_0000);
    let cutoff = (p0 + p0).div(p1);
    let leakage = FpuF32::ONE - cutoff;
    wf(c, this.wrapping_add(LP_GAIN), cutoff);
    wf(c, this.wrapping_add(LP_LEAKAGE), leakage);
    let gain = FpuF32::from_i32(lw(c, params.wrapping_add(8)) as i32) * scale;
    wf(c, this.wrapping_add(LP_GAIN), cutoff * gain);
    let gain = FpuF32::from_i32(lw(c, params.wrapping_add(8)) as i32) * scale;
    wf(c, this.wrapping_add(LP_LEAKAGE), leakage * gain);
}

/// `int SND_DspFirHighpass_Process(FirNode* self, int n, a2, a3)` (0x3ca900): an upstream stage
/// runs first with the two buffers swapped; its result (a result `<= 0` is returned as is) is
/// the count, otherwise `n` (even when not positive). `SND_FirProcess` then filters with the FIR
/// state at `+0x20`. Returns the count.
pub fn dsp_fir_highpass_process(c: &mut Cpu, this: u32, n: u32, a2: u32, a3: u32) -> R<u32> {
    let stage = lw(c, this.wrapping_add(DSP_UPSTREAM));
    let count = if stage != 0 {
        let channel = c.lbu(this.wrapping_add(DSP_CHANNEL));
        c.g[T0][0] = channel;
        let method = lw(c, stage);
        let r = call_stage(c, method, [stage, n, a3, a2])?;
        if (r as i32) <= 0 {
            return Ok(r);
        }
        r
    } else {
        n
    };
    call_fir_process(c, this.wrapping_add(FIR_STATE), count, a2, a3)?;
    Ok(count)
}

/// `int SND_DspFirHighpass_Init(FirNode* self)` (0x3ca990): the process method, no links, not
/// clean, no callback, then `SND_FirReset` on the FIR state. Returns 0.
pub fn dsp_fir_highpass_init(c: &mut Cpu, this: u32) -> R<u32> {
    sw(c, this, FIR_HIGHPASS_PROCESS);
    sw(c, this.wrapping_add(NODE_NEXT), 0);
    sw(c, this.wrapping_add(NODE_NEXT2), 0);
    sw(c, this.wrapping_add(NODE_PREV1), 0);
    sw(c, this.wrapping_add(NODE_PREV2), 0);
    c.sb(this.wrapping_add(NODE_CLEAN), 0);
    sw(c, this.wrapping_add(NODE_RESTORE), 0);
    call_fir_reset(c, this.wrapping_add(FIR_STATE))?;
    Ok(0)
}

/// `void SND_DspFirHighpass_SetCutoff(FirNode* self, const int* params)` (0x3ca9d8): the low
/// cutoff `(p0 >> 7) / (p1 >> 8)` (float division, arithmetic shifts) is stored at `+0x114`, then
/// `SND_FirDesign(&self->fir, 3)` redesigns the filter (the old body leaves `self` in `a2`, and
/// so does this one).
pub fn dsp_fir_highpass_set_cutoff(c: &mut Cpu, this: u32, params: u32) -> R<()> {
    let p1 = (lw(c, params.wrapping_add(4)) as i32) >> 8;
    let p0 = (lw(c, params) as i32) >> 7;
    let cut = FpuF32::from_i32(p0).div(FpuF32::from_i32(p1));
    wf(c, this.wrapping_add(FIR_CUT_LOW), cut);
    call_fir_design(c, this.wrapping_add(FIR_STATE), 3)?;
    Ok(())
}

/// `void SND_DspStretch_Crossfade(float* cur, float* next, float* out, int n, int k)` (0x3caa28):
/// the splice blend of the time stretcher over a window of `n` samples shifted by `k`. A positive
/// `k` fades from `cur` (weight 1, step `-1/n`), otherwise `k` is negated and the weight starts
/// at 0 (step `1/n`). `out[i-k] = w * cur[i] + (1 - w) * cur[i-k]` for `i` in `k..n`, then
/// `out[n-k+i] = w * next[i] + (1 - w) * cur[n-k+i]` for `i` in `0..k` (when `k > 0`), the weight
/// stepping every sample. Both inputs of a sample are read before its store.
pub fn stretch_crossfade(c: &mut Cpu, cur: u32, next: u32, out: u32, n: u32, k: i32) {
    let n = n as i32;
    let (k, mut weight, step) = if k <= 0 {
        let step = FpuF32::ONE.div(FpuF32::from_i32(n));
        (k.wrapping_neg(), FpuF32::ZERO, step)
    } else {
        let step = FpuF32(0xbf80_0000).div(FpuF32::from_i32(n));
        (k, FpuF32::ONE, step)
    };
    let at = |base: u32, i: i32| base.wrapping_add((i as u32).wrapping_mul(4));
    if k < n {
        let (mut hi, mut lo, mut dst) = (at(cur, k), cur, out);
        for _ in 0..n.wrapping_sub(k) {
            let rest = FpuF32::ONE - weight;
            let a = rf(c, hi);
            let b = rf(c, lo);
            hi = hi.wrapping_add(4);
            let wa = weight * a;
            lo = lo.wrapping_add(4);
            let rb = rest * b;
            weight = weight + step;
            wf(c, dst, wa + rb);
            dst = dst.wrapping_add(4);
        }
    }
    if k > 0 {
        let tail = n.wrapping_sub(k);
        let (mut nx, mut lo, mut dst) = (next, at(cur, tail), at(out, tail));
        for _ in 0..k {
            let rest = FpuF32::ONE - weight;
            let a = rf(c, nx);
            let b = rf(c, lo);
            nx = nx.wrapping_add(4);
            let wa = weight * a;
            lo = lo.wrapping_add(4);
            let rb = rest * b;
            weight = weight + step;
            wf(c, dst, wa + rb);
            dst = dst.wrapping_add(4);
        }
    }
}

/// `int SND_DspStretch_ChooseSplice(int n, u8** pp, float* err, float ratio)` (0x3cab28): decides
/// the next action for a window of `n` frames. The delay is the side-band byte at `**pp` plus
/// `n / 2` (truncating). Ratio below 1 (slowing down): `error1 = (n + err) - ratio * n`,
/// `error2 = ((2n - delay) + err) - (ratio + ratio) * n`; otherwise `error1` the same and
/// `error2 = ((n + delay) + err) - ratio * n`. When `|error1| < |error2|` the window is kept: the
/// side-band pointer advances by 1, `*err = error1`, result 0. Otherwise `*err = error2` and the
/// pointer advances by 2 and the result is `-delay` (slowing down) or by 1 and `delay`. All float
/// operations are the FPU's, in the old order; the compares are the FPU's too.
pub fn stretch_choose_splice(c: &mut Cpu, n: u32, pp: u32, err_p: u32, ratio: FpuF32) -> u32 {
    let n_i = n as i32;
    let half = n_i.wrapping_add((n >> 31) as i32) >> 1;
    let ptr = lw(c, pp);
    let delay = (c.lbu(ptr) as u32).wrapping_add(half as u32);
    let err = rf(c, err_p);
    let nf = FpuF32::from_i32(n_i);
    let slow = ratio.lt(FpuF32::ONE);
    let tn = ratio * nf;
    let error1 = (nf + err) - tn;
    let (error2, advance, action) = if slow {
        let doubled = FpuF32::from_i32((n_i << 1).wrapping_sub(delay as i32)) + err;
        ((doubled) - (ratio + ratio) * nf, 2, delay.wrapping_neg())
    } else {
        (
            (FpuF32::from_i32(n_i.wrapping_add(delay as i32)) + err) - tn,
            1,
            delay,
        )
    };
    let abs1 = if error1.lt(FpuF32::ZERO) {
        -error1
    } else {
        error1
    };
    let keep = if error2.lt(FpuF32::ZERO) {
        abs1.lt(-error2)
    } else {
        abs1.lt(error2)
    };
    let ptr = lw(c, pp);
    if keep {
        sw(c, pp, ptr.wrapping_add(1));
        wf(c, err_p, error1);
        0
    } else {
        sw(c, pp, ptr.wrapping_add(advance));
        wf(c, err_p, error2);
        action
    }
}

/// Run the splice's copy: `Util_MemCpy(dst, src, bytes)`.
fn memcpy(c: &mut Cpu, dst: u32, src: u32, bytes: u32) -> R<()> {
    crate::snd_memory::call_mem_copy(c, dst, src, bytes)?;
    Ok(())
}

/// `void SND_DspStretch_Splice(TIMESTRETCHSTATE* self, char** cursor, int shift)` (0x3cac88):
/// applies the chosen action to the next window of input. The current window is the pending
/// input (`+0x40`) when `inputsamples` is positive (the next one is `*cursor`), else `*cursor`
/// (the next one follows it). Shift 0 copies the window to the output (`+0x838`); a positive
/// shift copies `shift` frames and cross-fades the rest with the next window; a negative shift
/// cross-fades, then copies the extra frames. `framesleft`, `outputsamples` and `*cursor` follow,
/// and `inputsamples` and `outputstart` are cleared.
pub fn stretch_splice(c: &mut Cpu, this: u32, cursor_p: u32, shift: i32) -> R<()> {
    let at = |off: u32| this.wrapping_add(off);
    let (prev, next) = if (lw(c, at(TS_INPUT_SAMPLES)) as i32) > 0 {
        (at(TS_INPUT), lw(c, cursor_p))
    } else {
        let ws = lw(c, at(TS_WINDOW));
        let prev = lw(c, cursor_p);
        (prev, prev.wrapping_add(ws << 2))
    };
    let output = at(TS_OUTPUT);
    if shift == 0 {
        let ws = lw(c, at(TS_WINDOW));
        memcpy(c, output, prev, ws << 2)?;
        let left = lw(c, at(TS_FRAMES_LEFT));
        let ws = lw(c, at(TS_WINDOW));
        sw(c, at(TS_OUTPUT_SAMPLES), ws);
        sw(c, at(TS_FRAMES_LEFT), left.wrapping_sub(ws));
        sw(c, cursor_p, next);
    } else if shift > 0 {
        let bytes = (shift as u32) << 2;
        memcpy(c, output, prev, bytes)?;
        let ws = lw(c, at(TS_WINDOW));
        c.g[T0][0] = ssx3_ee_rt::cpu::sx(shift as u32);
        gcall(
            c,
            STRETCH_CROSSFADE,
            [prev, next, output.wrapping_add(bytes), ws],
        )?;
        let left = lw(c, at(TS_FRAMES_LEFT));
        let ws = lw(c, at(TS_WINDOW));
        sw(c, at(TS_FRAMES_LEFT), left.wrapping_sub(ws));
        sw(c, at(TS_OUTPUT_SAMPLES), ws.wrapping_add(shift as u32));
        sw(c, cursor_p, next);
    } else {
        let ws = lw(c, at(TS_WINDOW));
        c.g[T0][0] = ssx3_ee_rt::cpu::sx(shift as u32);
        gcall(c, STRETCH_CROSSFADE, [prev, next, output, ws])?;
        let ws = lw(c, at(TS_WINDOW));
        let src = next.wrapping_sub((shift as u32) << 2);
        let dst = output.wrapping_add(ws << 2);
        memcpy(c, dst, src, ws.wrapping_add(shift as u32) << 2)?;
        let ws = lw(c, at(TS_WINDOW));
        let left = lw(c, at(TS_FRAMES_LEFT));
        let twice = ws << 1;
        sw(c, at(TS_FRAMES_LEFT), left.wrapping_sub(twice));
        sw(c, at(TS_OUTPUT_SAMPLES), twice.wrapping_add(shift as u32));
        sw(c, cursor_p, next.wrapping_add(ws << 2));
    }
    sw(c, at(TS_OUTPUT_START), 0);
    sw(c, at(TS_INPUT_SAMPLES), 0);
    Ok(())
}

/// `int SND_DspStretch_Drain(TIMESTRETCHSTATE* self, int* remaining, char** out)` (0x3cadf0):
/// copies the ready output frames (`outputsamples` from index `outputstart` of the buffer at
/// `+0x838`), at most `*remaining`, to `*out`; advances `outputstart`, lowers `outputsamples` and
/// `*remaining`, and moves `*out` on. Returns the frames copied. The counters are read again
/// after the copy.
pub fn stretch_drain(c: &mut Cpu, this: u32, remaining_p: u32, out_p: u32) -> R<u32> {
    let at = |off: u32| this.wrapping_add(off);
    let ready = lw(c, at(TS_OUTPUT_SAMPLES)) as i32;
    let want = lw(c, remaining_p) as i32;
    let start = lw(c, at(TS_OUTPUT_START));
    let dst = lw(c, out_p);
    let copied = (if ready < want { ready } else { want }) as u32;
    let bytes = copied << 2;
    let src = at(TS_OUTPUT).wrapping_add(start << 2);
    memcpy(c, dst, src, bytes)?;
    let start = lw(c, at(TS_OUTPUT_START));
    sw(c, at(TS_OUTPUT_START), start.wrapping_add(copied));
    let ready = lw(c, at(TS_OUTPUT_SAMPLES));
    sw(c, at(TS_OUTPUT_SAMPLES), ready.wrapping_sub(copied));
    let want = lw(c, remaining_p);
    sw(c, remaining_p, want.wrapping_sub(copied));
    let dst = lw(c, out_p);
    sw(c, out_p, dst.wrapping_add(bytes));
    Ok(copied)
}

/// `int SND_DspStretch_CalcInput(TIMESTRETCHSTATE* self, int n)` (0x3caea0): how many more input
/// frames are needed for `n` output frames. Beyond the ready output frames it simulates the
/// splice decisions on a copy of the side-band position and the error (`ChooseSplice`, only
/// while at least two windows are left), counting the input windows consumed, and returns the
/// shortfall against the pending input (`inputsamples`), or 0.
pub fn stretch_calc_input(c: &mut Cpu, this: u32, n: u32) -> R<u32> {
    let at = |off: u32| this.wrapping_add(off);
    let n = n as i32;
    let ready = lw(c, at(TS_OUTPUT_SAMPLES)) as i32;
    if !(ready < n) {
        return Ok(0);
    }
    let mut want = n.wrapping_sub(ready);
    lend(c, 8, |c, sim| {
        let sideband = lw(c, at(TS_SIDEBAND));
        sw(c, sim, sideband);
        let err = lw(c, at(TS_ERROR));
        sw(c, sim.wrapping_add(4), err);
        let mut total = 0i32;
        let mut shift = 0i32;
        let mut avail = lw(c, at(TS_FRAMES_LEFT)) as i32;
        let ws = lw(c, at(TS_WINDOW)) as i32;
        if want > 0 && !(avail < ws) {
            loop {
                let ws = lw(c, at(TS_WINDOW)) as i32;
                shift = 0;
                if !(avail < ws.wrapping_mul(2)) {
                    c.f[12] = c.bus.read32(at(TS_RATIO));
                    shift = call_stretch_choose_splice(
                        c,
                        ws as u32,
                        sim,
                        sim.wrapping_add(4),
                        c.f[12],
                    )? as i32;
                }
                let ws = lw(c, at(TS_WINDOW)) as i32;
                let step = if shift < 0 { ws.wrapping_mul(2) } else { ws };
                let used = step.wrapping_add(shift);
                avail = avail.wrapping_sub(step);
                total = total.wrapping_add(step);
                want = if used < want { want - used } else { 0 };
                if want <= 0 || avail < ws {
                    break;
                }
            }
        }
        if shift > 0 {
            total = total.wrapping_add(lw(c, at(TS_WINDOW)) as i32);
        }
        if want > 0 {
            total = total.wrapping_add(if avail < want { avail } else { want });
        }
        let have = lw(c, at(TS_INPUT_SAMPLES)) as i32;
        Ok(if have < total {
            total.wrapping_sub(have) as u32
        } else {
            0
        })
    })
}

/// `int SND_DspStretch_Run(TIMESTRETCHSTATE* self, int cnt, char* buf, char* dst)` (0x3cafd0):
/// produces `cnt` time-scaled frames from the input at `buf` into `dst`. Ready frames are handed
/// out first (`Drain`); then, while frames are wanted and at least one window of input is left,
/// the action is chosen (only with two windows left), applied (`Splice`) and handed out. A
/// positive last shift keeps one window back as the pending input (`+0x40`, `inputsamples`);
/// what is still wanted is copied straight from the input. Returns the frames produced. `cnt`,
/// `dst` and `buf` are lent guest memory the callees update through pointers.
pub fn stretch_run(c: &mut Cpu, this: u32, cnt: u32, buf: u32, dst: u32) -> R<u32> {
    let at = |off: u32| this.wrapping_add(off);
    lend(c, 0x10, |c, f| {
        let (cnt_p, dst_p, buf_p) = (f, f.wrapping_add(4), f.wrapping_add(8));
        sw(c, buf_p, buf);
        sw(c, cnt_p, cnt);
        sw(c, dst_p, dst);
        let mut total = call_stretch_drain(c, this, cnt_p, dst_p)?;
        if lw(c, cnt_p) == 0 {
            return Ok(total);
        }
        let mut shift = 0i32;
        while (lw(c, cnt_p) as i32) > 0 {
            let left = lw(c, at(TS_FRAMES_LEFT)) as i32;
            let ws = lw(c, at(TS_WINDOW)) as i32;
            if left < ws {
                break;
            }
            shift = 0;
            if !(left < ws.wrapping_mul(2)) {
                c.f[12] = c.bus.read32(at(TS_RATIO));
                shift = call_stretch_choose_splice(
                    c,
                    ws as u32,
                    at(TS_SIDEBAND),
                    at(TS_ERROR),
                    c.f[12],
                )? as i32;
            }
            call_stretch_splice(c, this, buf_p, shift as u32)?;
            let got = call_stretch_drain(c, this, cnt_p, dst_p)?;
            total = total.wrapping_add(got);
        }
        if shift > 0 {
            let ws = lw(c, at(TS_WINDOW));
            let src = lw(c, buf_p);
            memcpy(c, at(TS_INPUT), src, ws << 2)?;
            let ws = lw(c, at(TS_WINDOW));
            sw(c, at(TS_INPUT_SAMPLES), ws);
            let b = lw(c, buf_p);
            sw(c, buf_p, b.wrapping_add(ws << 2));
        }
        let want = lw(c, cnt_p) as i32;
        if want > 0 {
            let dst_now = lw(c, dst_p);
            let mut n = lw(c, at(TS_FRAMES_LEFT)) as i32;
            let src = lw(c, buf_p);
            if !(n < want) {
                n = want;
            }
            total = total.wrapping_add(n as u32);
            memcpy(c, dst_now, src, (n as u32) << 2)?;
            let left = lw(c, at(TS_FRAMES_LEFT));
            sw(c, at(TS_FRAMES_LEFT), left.wrapping_sub(n as u32));
        }
        Ok(total)
    })
}

/// Compare the float `f` with the double bits `rhs` the way the old body does: `fptodp` of `f`
/// (in `f12`), then `dpcmp(double, rhs)`; the signed result.
fn double_compare(c: &mut Cpu, f: FpuF32, rhs: u64) -> R<i64> {
    c.f[12] = f.0;
    // The old body leaves the argument registers as they are for both calls (the callees
    // leave temporaries in `a2`/`a3` that the compare reads again), so nothing is cleared.
    crate::call::call_ptr(c, FPTODP, crate::call::JOB_RA)?;
    let double = c.g[V0][0];
    c.g[A0][0] = double;
    c.g[A1][0] = rhs;
    crate::call::call_ptr(c, DPCMP, crate::call::JOB_RA)?;
    Ok(c.g[V0][0] as i64)
}

/// `void SND_DspStretch_SetRatio(TIMESTRETCHSTATE* self, int timeMult)` (0x3cb110): the stretch
/// ratio `timeMult / 4096` (as `timeMult * 2^-12`, FPU) at `+0x24`, clamped to `0.5` below and
/// `2.0` above through the soft-double compare (`fptodp`, `dpcmp`) the old body used.
pub fn stretch_set_ratio(c: &mut Cpu, this: u32, time_mult: u32) -> R<()> {
    let ratio = FpuF32::from_i32(time_mult as i32) * FpuF32(0x3980_0000);
    wf(c, this.wrapping_add(TS_RATIO), ratio);
    if double_compare(c, ratio, 0x3fe0_0000_0000_0000)? < 0 {
        wf(c, this.wrapping_add(TS_RATIO), FpuF32(0x3f00_0000));
        return Ok(());
    }
    let ratio = rf(c, this.wrapping_add(TS_RATIO));
    if double_compare(c, ratio, 0x4000_0000_0000_0000)? > 0 {
        wf(c, this.wrapping_add(TS_RATIO), FpuF32(0x4000_0000));
    }
    Ok(())
}

// --- Register adapters (list 2). ----------------------------------------------------------------

fn a_cosf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = cosf(c, farg(c, 0)) {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spu_mem_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spu_mem_alloc(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_round_sample_rate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = round_sample_rate(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_dsp_remove(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_remove(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dsp_node_call_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_node_call_free(c, arg(c, 0));
    done(c, ra, r);
}

fn a_dsp_node_destroy_tree(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_node_destroy_tree(c, arg(c, 0));
    done(c, ra, r);
}

fn a_dsp_node_connect(c: &mut Cpu) {
    let v = dsp_node_connect(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_lowpass_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_lowpass_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_lowpass_init(c: &mut Cpu) {
    let v = dsp_lowpass_init(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_lowpass_set_params(c: &mut Cpu) {
    dsp_lowpass_set_params(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dsp_fir_highpass_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_highpass_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_fir_highpass_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_highpass_init(c, arg(c, 0));
    done(c, ra, r);
}

fn a_dsp_fir_highpass_set_cutoff(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_highpass_set_cutoff(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_stretch_crossfade(c: &mut Cpu) {
    stretch_crossfade(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4) as i32,
    );
    ret(c);
}

fn a_stretch_choose_splice(c: &mut Cpu) {
    let v = stretch_choose_splice(c, arg(c, 0), arg(c, 1), arg(c, 2), farg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_stretch_splice(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stretch_splice(c, arg(c, 0), arg(c, 1), arg(c, 2) as i32);
    done_void(c, ra, r);
}

fn a_stretch_drain(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stretch_drain(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_stretch_calc_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stretch_calc_input(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_stretch_run(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stretch_run(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_stretch_set_ratio(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stretch_set_ratio(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

// --- List 3: the time stretcher's entry points, the FIR kernels and the FIR, gain, sum and
// resonator stages. ---------------------------------------------------------------------------------

/// Entry points written into the stage objects as their process (and free) method.
const STRETCH_PROCESS: u32 = 0x003c_b1a8;
const FIR_LOWPASS_PROCESS: u32 = 0x003c_ee08;
const FIR_BANDPASS_PROCESS: u32 = 0x003c_ef20;
const GAIN_PROCESS: u32 = 0x003c_f060;
const SUM_PROCESS: u32 = 0x003c_f178;
const SUM_FREE: u32 = 0x003c_f298;
const RESONATOR_PROCESS: u32 = 0x003c_f408;

/// The time stretcher node: the voice's packet handle (`-1`: none).
const TS_PACKET_HANDLE: u32 = 0x20;

/// The FIR state (`SNDFIRSTATE`, relative to the state): the history of the last eight inputs
/// (`+0xc0`), the five coefficients (`+0xe0`), the low and high cutoff, the coefficients-changed
/// flag byte and the banded matrix (`+0`, 12 quadwords) built from the coefficients.
const FIRS_HISTORY: u32 = 0xc0;
const FIRS_COEF: u32 = 0xe0;
const FIRS_CUT_LOW: u32 = 0xf4;
const FIRS_CUT_HIGH: u32 = 0xf8;
const FIRS_DIRTY: u32 = 0xfc;
/// The FIR node's high cutoff (`FIR_STATE + FIRS_CUT_HIGH`).
const FIR_CUT_HIGH: u32 = 0x118;
/// The words `SND_FirReset` clears: the history and the matrix cells outside the band.
const FIR_RESET_WORDS: [u32; 20] = [
    0xb8, 0xc0, 0xc4, 0xc8, 0xcc, 0xd0, 0xd4, 0xd8, 0xdc, 0x4, 0x8, 0xc, 0x18, 0x1c, 0x2c, 0x90,
    0xa0, 0xa4, 0xb0, 0xb4,
];
/// The matrix cells (float indexes) each coefficient fills.
const FIR_MATRIX_CELLS: [&[u32]; 5] = [
    &[0, 5, 10, 15, 32, 37, 42, 47],
    &[4, 9, 14, 19, 28, 33, 38, 43],
    &[8, 13, 18, 23, 24, 29, 34, 39],
    &[12, 17, 22, 27, 20, 25, 30, 35],
    &[16, 21, 26, 31],
];

/// The gain stage's gain (`+0x1c`); the sum stage's temporary buffer (`+0x1c`) and its size in
/// samples (`+0x20`).
const GAIN_VALUE: u32 = 0x1c;
const SUM_BUFFER: u32 = 0x1c;
const SUM_BUFFER_FRAMES: u32 = 0x20;

/// The resonator parameter block's and node's words `SetParams` and `Init` use.
const RESON_RATE: u32 = 0x1c;
const RESON_FREQ: u32 = 0x20;
const RESON_BANDWIDTH: u32 = 0x24;
const RESON_A0: u32 = 0x28;
const RESON_COS: u32 = 0x2c;
const RESON_GAIN: u32 = 0x30;
const RESON_CLEAR_A: u32 = 0x34;
const RESON_CLEAR_B: u32 = 0x38;
const RESON_CLEAR_C: u32 = 0x3c;

/// Blocks of 16 samples a block loop may run before it halts: the old loops end on a pointer
/// compare and run on over a count that is not a multiple of 16 (and never end in practice).
const BLOCK_BOUND: u32 = 1 << 24;

/// Halt with `what` (nothing can satisfy the old endless loop).
fn stuck_halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

/// `lqc2`: a quadword as four lanes.
fn quad(c: &mut Cpu, a: u32) -> [u32; 4] {
    let v = c.bus.read128(a);
    [
        v as u32,
        (v >> 32) as u32,
        (v >> 64) as u32,
        (v >> 96) as u32,
    ]
}

/// `sqc2`.
fn put_quad(c: &mut Cpu, a: u32, v: [u32; 4]) {
    let q = v[0] as u128 | (v[1] as u128) << 32 | (v[2] as u128) << 64 | (v[3] as u128) << 96;
    c.bus.write128(a, q);
}

/// `int SND_DspStretch_Process(TimeStretchNode* self, int n, float* in, float* out)` (0x3cb1a8):
/// the stretch stage. `CalcInput` says how many input frames the `n` output frames need; with a
/// voice (handle `>= 0`) fewer buffered bytes than that end the call with 0. The upstream stage
/// then runs for them (buffers swapped; a result `<= 0` is the result), `Run` produces the
/// frames (`in` is its input, `out` its output) and what it did not produce is zeroed. Returns
/// `n`. An absent upstream stage is skipped (the old body would call through address 0).
pub fn dsp_stretch_process(c: &mut Cpu, this: u32, n: u32, buf: u32, dst: u32) -> R<u32> {
    let need = call_stretch_calc_input(c, this, n)?;
    let handle = lw(c, this.wrapping_add(TS_PACKET_HANDLE));
    if (handle as i32) >= 0 {
        let have = crate::sndstrm::call_adapt_get_buffered_bytes(c, handle)?;
        if (have as i32) < (need as i32) {
            return Ok(0);
        }
    }
    if (need as i32) > 0
        && let Some(r) = call_upstream(c, this, need, dst, buf)?
    {
        return Ok(r);
    }
    let got = call_stretch_run(c, this, n, buf, dst)?;
    if (got as i32) < (n as i32) {
        ssx3_game_libc::mem::call_memset(
            c,
            dst.wrapping_add(got << 2),
            0,
            n.wrapping_sub(got) << 2,
        )?;
    }
    Ok(n)
}

/// `int SND_DspStretch_Init(TimeStretchNode* self, const u8* header, int voice)` (0x3cb280): the
/// process method, no free method, the voice's packet handle (`FindByChannel` of its master
/// channel; `-1` for a negative voice), the side band (`header + 6`), ratio 1.0, no error, the
/// window `header[1] * 2`, the frame count `SND_ReadBigEndian(header + 2, 4)` and the cleared
/// counters. Returns 0. The callees' unused argument registers (`header`, `voice`) are passed
/// on as the old body left them.
pub fn dsp_stretch_init(c: &mut Cpu, this: u32, header: u32, voice: u32) -> R<u32> {
    sw(c, this, STRETCH_PROCESS);
    sw(c, this.wrapping_add(NODE_RESTORE), 0);
    let handle = if (voice as i32) < 0 {
        u32::MAX
    } else {
        let channel = crate::snd_ee::call_voice_get_master_channel(c, voice)?;
        crate::sndstrm::call_adapt_find_by_channel(c, channel)?
    };
    sw(c, this.wrapping_add(TS_PACKET_HANDLE), handle);
    sw(c, this.wrapping_add(TS_SIDEBAND), header.wrapping_add(6));
    sw(c, this.wrapping_add(TS_RATIO), FpuF32::ONE.0);
    sw(c, this.wrapping_add(TS_ERROR), 0);
    let window = (c.lbu(header.wrapping_add(1)) as u32) << 1;
    sw(c, this.wrapping_add(TS_WINDOW), window);
    let frames = crate::snd::call_read_big_endian(c, header.wrapping_add(2), 4)?;
    sw(c, this.wrapping_add(TS_FRAMES_LEFT), frames);
    sw(c, this.wrapping_add(TS_OUTPUT_START), 0);
    sw(c, this.wrapping_add(TS_INPUT_SAMPLES), 0);
    sw(c, this.wrapping_add(TS_OUTPUT_SAMPLES), 0);
    Ok(0)
}

/// `void SND_FirDesign(SNDFIRSTATE* f, int type)` (0x3ce7c0): design the five coefficients of a
/// symmetric windowed-sinc FIR filter and mark them changed. `type` 2 is a low-pass at the high
/// cutoff, 3 a high-pass at the low cutoff (clamped to 0.8, as for 4) and 4 a band-pass between
/// them; coefficient `4 - i` is `sin(cut * i * pi) / (i * pi)` (the band-pass
/// `2 * sin(half band * i * pi) * cos(centre * i * pi) / (i * pi)`) and the middle one the cutoff
/// (the band width for 4). A Hamming window `0.54 - 0.46 * cos(i * pi / 4)` shapes them (negated
/// for the high-pass, whose sum alternates in sign and which gets `+1` on the middle), and all are
/// divided by the absolute value of `2 * sum - middle`. Another `type` only marks the filter
/// changed and divides by `-middle` (or its absolute value). Sine and cosine are the sound
/// library's own (`gcall`s, FPU rounding throughout).
pub fn fir_design(c: &mut Cpu, state: u32, kind: u32) -> R<()> {
    let at = |off: u32| state.wrapping_add(off);
    let coef = |i: u32| at(FIRS_COEF + 4 * i);
    c.sb(at(FIRS_DIRTY), 1);
    if kind.wrapping_sub(3) < 2 {
        let cut_low = rf(c, at(FIRS_CUT_LOW));
        let limit = FpuF32(0x3f4c_cccd);
        if limit.lt(cut_low) {
            wf(c, at(FIRS_CUT_LOW), limit);
        }
    }
    let pi = FpuF32(0x4049_0fdb);
    let half = FpuF32(0x3f00_0000);
    let sine = |c: &mut Cpu, x: FpuF32| -> R<FpuF32> {
        call_sinf(c, x.0)?;
        Ok(FpuF32(c.f[0]))
    };
    let cosine = |c: &mut Cpu, x: FpuF32| -> R<FpuF32> {
        call_cosf(c, x.0)?;
        Ok(FpuF32(c.f[0]))
    };
    match kind {
        2 | 3 => {
            let cut_at = if kind == 2 {
                FIRS_CUT_HIGH
            } else {
                FIRS_CUT_LOW
            };
            let middle = rf(c, at(cut_at));
            wf(c, coef(4), middle);
            for i in 1..=4u32 {
                let angle = FpuF32::from_i32(i as i32) * pi;
                let cut = rf(c, at(cut_at));
                let s = sine(c, cut * angle)?;
                wf(c, coef(4 - i), s.div(angle));
            }
        }
        4 => {
            let width = rf(c, at(FIRS_CUT_HIGH)) - rf(c, at(FIRS_CUT_LOW));
            wf(c, coef(4), width);
            for i in 1..=4u32 {
                let angle = FpuF32::from_i32(i as i32) * pi;
                let band = (rf(c, at(FIRS_CUT_HIGH)) - rf(c, at(FIRS_CUT_LOW))) * half * angle;
                let s = sine(c, band)?;
                let centre = (rf(c, at(FIRS_CUT_HIGH)) + rf(c, at(FIRS_CUT_LOW))) * half * angle;
                let cs = cosine(c, centre)?;
                wf(c, coef(4 - i), ((s + s) * cs).div(angle));
            }
        }
        _ => {}
    }
    let quarter_pi = FpuF32(0x3f49_0fdb);
    let k46 = FpuF32(0x3eeb_851f);
    let k54 = FpuF32(0x3f0a_3d71);
    let mut sum = FpuF32::ZERO;
    for i in 0..=4u32 {
        if kind == 2 || kind == 4 {
            let cs = cosine(c, quarter_pi * FpuF32::from_i32(i as i32))?;
            let window = k54 - cs * k46;
            let v = rf(c, coef(i)) * window;
            sum = sum + v;
            wf(c, coef(i), v);
        } else if kind == 3 {
            let cs = cosine(c, quarter_pi * FpuF32::from_i32(i as i32))?;
            let window = -(k54 - cs * k46);
            let v = rf(c, coef(i)) * window;
            wf(c, coef(i), v);
            sum = if i & 1 != 0 { sum - v } else { sum + v };
        }
    }
    if kind == 3 {
        sum = sum + FpuF32::ONE;
        let middle = rf(c, coef(4));
        wf(c, coef(4), middle + FpuF32::ONE);
    }
    sum = (sum + sum) - rf(c, coef(4));
    if sum.lt(FpuF32::ZERO) {
        sum = -sum;
    }
    for i in 0..=4u32 {
        let v = rf(c, coef(i)).div(sum);
        wf(c, coef(i), v);
    }
    Ok(())
}

/// `void SND_FirReset(SNDFIRSTATE* s)` (0x3ceb90): clear the history and the matrix cells
/// outside the band.
pub fn fir_reset(c: &mut Cpu, state: u32) {
    for off in FIR_RESET_WORDS {
        sw(c, state.wrapping_add(off), 0);
    }
}

/// `void SND_FirProcess(SNDFIRSTATE* s, int n, float* in, float* out)` (0x3cebe8): the symmetric
/// 9-tap FIR over `n` samples, 16 per pass (VU0 in the old body). A changed-flag byte set first
/// expands the five coefficients into the banded 12-quadword matrix and clears the flag. Each pass
/// reads 16 inputs, and the eight before them (the history), and writes 16 outputs; output `j`
/// of a quadword is `sum_k matrix[k] * window[4 * j + k]` for `k = 0..12`, accumulated in the VU
/// order (`mula`, ten `madda`, the last `madd`; products truncated first, no NaN or denormals).
/// The last eight inputs become the history. All inputs of a pass are read before its first
/// store. `n` must be a positive multiple of 16: the old loop ends only when the input pointer
/// lands exactly on the end, so any other count halts here after a bound.
pub fn fir_process(c: &mut Cpu, state: u32, n: u32, src: u32, dst: u32) -> R<()> {
    let at = |off: u32| state.wrapping_add(off);
    if c.lb(at(FIRS_DIRTY)) != 0 {
        for (tap, cells) in FIR_MATRIX_CELLS.iter().enumerate() {
            let v = lw(c, at(FIRS_COEF + 4 * tap as u32));
            for cell in cells.iter() {
                sw(c, at(4 * cell), v);
            }
        }
        c.sb(at(FIRS_DIRTY), 0);
    }
    let mut matrix = [[0u32; 4]; 12];
    for (q, row) in matrix.iter_mut().enumerate() {
        *row = quad(c, at(0x10 * q as u32));
    }
    let mut history = [0u32; 8];
    history[..4].copy_from_slice(&quad(c, at(FIRS_HISTORY)));
    history[4..].copy_from_slice(&quad(c, at(FIRS_HISTORY + 0x10)));
    let end = src.wrapping_add(n << 2);
    let (mut s, mut d) = (src, dst);
    let mut blocks = 0u32;
    loop {
        let mut window = [0u32; 24];
        window[..8].copy_from_slice(&history);
        for q in 0..4usize {
            window[8 + 4 * q..12 + 4 * q]
                .copy_from_slice(&quad(c, s.wrapping_add(0x10 * q as u32)));
        }
        for j in 0..4usize {
            let mut out = [0u32; 4];
            for (lane, o) in out.iter_mut().enumerate() {
                let mut acc = float::mul(matrix[0][lane], window[4 * j]).0;
                for k in 1..11usize {
                    acc = float::madd(acc, matrix[k][lane], window[4 * j + k]).0;
                }
                *o = float::madd(acc, matrix[11][lane], window[4 * j + 11]).0;
            }
            put_quad(c, d.wrapping_add(0x10 * j as u32), out);
        }
        history.copy_from_slice(&window[16..]);
        s = s.wrapping_add(0x40);
        d = d.wrapping_add(0x40);
        if s == end {
            break;
        }
        blocks += 1;
        if blocks == BLOCK_BOUND {
            return Err(stuck_halt(
                c,
                "SND_FirProcess: the count is not a multiple of 16 (the old loop never ended)",
            ));
        }
    }
    put_quad(
        c,
        at(FIRS_HISTORY),
        [history[0], history[1], history[2], history[3]],
    );
    put_quad(
        c,
        at(FIRS_HISTORY + 0x10),
        [history[4], history[5], history[6], history[7]],
    );
    Ok(())
}

/// `int SND_DspFirLowpass_Process(FirNode* self, int n, in, out)` (0x3cee08): an upstream stage
/// runs first with the buffers swapped (a result `<= 0` is returned as is; a positive one does not
/// change the count); `SND_FirProcess` filters `n` samples with the FIR state at `+0x20`.
/// Returns `n`.
pub fn dsp_fir_lowpass_process(c: &mut Cpu, this: u32, n: u32, a2: u32, a3: u32) -> R<u32> {
    if let Some(r) = call_upstream(c, this, n, a3, a2)? {
        return Ok(r);
    }
    call_fir_process(c, this.wrapping_add(FIR_STATE), n, a2, a3)?;
    Ok(n)
}

/// `int SND_DspFirLowpass_Init(FirNode* self)` (0x3cee88): the process method, no links, not
/// clean, no callback, then `SND_FirReset` on the FIR state. Returns 0.
pub fn dsp_fir_lowpass_init(c: &mut Cpu, this: u32) -> R<u32> {
    sw(c, this, FIR_LOWPASS_PROCESS);
    sw(c, this.wrapping_add(NODE_NEXT), 0);
    sw(c, this.wrapping_add(NODE_NEXT2), 0);
    sw(c, this.wrapping_add(NODE_PREV1), 0);
    sw(c, this.wrapping_add(NODE_PREV2), 0);
    c.sb(this.wrapping_add(NODE_CLEAN), 0);
    sw(c, this.wrapping_add(NODE_RESTORE), 0);
    call_fir_reset(c, this.wrapping_add(FIR_STATE))?;
    Ok(0)
}

/// `void SND_DspFirLowpass_SetCutoff(FirNode* self, const int* params)` (0x3ceed0): the high
/// cutoff `2 * (p0 >> 8) / (p1 >> 8)` (float, division by the FPU) is stored at `+0x118`, then
/// `SND_FirDesign(&self->fir, 2)` redesigns the filter (the old body leaves `self` in `a2`, and
/// so does this one).
pub fn dsp_fir_lowpass_set_cutoff(c: &mut Cpu, this: u32, params: u32) -> R<()> {
    let p0 = (lw(c, params) as i32) >> 8;
    let p1 = (lw(c, params.wrapping_add(4)) as i32) >> 8;
    let high = FpuF32::from_i32(p0);
    let span = FpuF32::from_i32(p1);
    let cutoff = (high + high).div(span);
    wf(c, this.wrapping_add(FIR_CUT_HIGH), cutoff);
    call_fir_design(c, this.wrapping_add(FIR_STATE), 2)?;
    Ok(())
}

/// `int SND_DspFirBandpass_Process(FirNode* self, int n, in, out)` (0x3cef20): the same body as
/// the high-pass stage: an upstream stage runs first with the buffers swapped, its positive
/// result is the count, and `SND_FirProcess` filters that many samples.
pub fn dsp_fir_bandpass_process(c: &mut Cpu, this: u32, n: u32, a2: u32, a3: u32) -> R<u32> {
    dsp_fir_highpass_process(c, this, n, a2, a3)
}

/// `int SND_DspFirBandpass_Init(FirNode* self)` (0x3cefb0): the process method, no links, not
/// clean, no callback, then `SND_FirReset` on the FIR state. Returns 0.
pub fn dsp_fir_bandpass_init(c: &mut Cpu, this: u32) -> R<u32> {
    sw(c, this, FIR_BANDPASS_PROCESS);
    sw(c, this.wrapping_add(NODE_NEXT), 0);
    sw(c, this.wrapping_add(NODE_NEXT2), 0);
    sw(c, this.wrapping_add(NODE_PREV1), 0);
    sw(c, this.wrapping_add(NODE_PREV2), 0);
    c.sb(this.wrapping_add(NODE_CLEAN), 0);
    sw(c, this.wrapping_add(NODE_RESTORE), 0);
    call_fir_reset(c, this.wrapping_add(FIR_STATE))?;
    Ok(0)
}

/// `void SND_DspFirBandpass_SetRange(FirNode* self, const int* params)` (0x3ceff8): the band
/// edges `(p0 >> 7) / (p2 >> 8)` and `(p1 >> 7) / (p2 >> 8)` (float division) are stored at
/// `+0x114` and `+0x118`, then `SND_FirDesign(&self->fir, 4)` redesigns the filter (the old body
/// leaves `p2 >> 8` and `p0 >> 7` in `a2` and `a3`, and so does this one).
pub fn dsp_fir_bandpass_set_range(c: &mut Cpu, this: u32, params: u32) -> R<()> {
    let a2 = (lw(c, params.wrapping_add(8)) as i32) >> 8;
    let a3 = (lw(c, params) as i32) >> 7;
    let v1 = (lw(c, params.wrapping_add(4)) as i32) >> 7;
    let divisor = FpuF32::from_i32(a2);
    let low = FpuF32::from_i32(a3).div(divisor);
    wf(c, this.wrapping_add(FIR_CUT_LOW), low);
    let high = FpuF32::from_i32(v1).div(divisor);
    wf(c, this.wrapping_add(FIR_CUT_HIGH), high);
    call_fir_design(c, this.wrapping_add(FIR_STATE), 4)?;
    Ok(())
}

/// `int SND_DspGain_Process(GainNode* self, int n, in, out)` (0x3cf060): an upstream stage runs
/// first with the buffers swapped (a result `<= 0` is returned as is). Then `in` is scaled by the
/// gain at `+0x1c` into `out`, 16 samples per pass (VU0 `mul` by the broadcast gain: truncating,
/// no NaN or denormals; all 16 inputs of a pass are read before its first store). `n` must be a
/// positive multiple of 16: the old loop ends only when the input pointer lands exactly on the
/// end, so any other count halts here after a bound. Returns `n`.
pub fn dsp_gain_process(c: &mut Cpu, this: u32, n: u32, input: u32, out: u32) -> R<u32> {
    if let Some(r) = call_upstream(c, this, n, out, input)? {
        return Ok(r);
    }
    let gain = lw(c, this.wrapping_add(GAIN_VALUE));
    let end = input.wrapping_add(n << 2);
    let (mut s, mut d) = (input, out);
    let mut blocks = 0u32;
    loop {
        let mut block = [[0u32; 4]; 4];
        for (q, lanes) in block.iter_mut().enumerate() {
            *lanes = quad(c, s.wrapping_add(0x10 * q as u32));
        }
        for (q, lanes) in block.iter().enumerate() {
            let scaled = lanes.map(|x| float::mul(x, gain).0);
            put_quad(c, d.wrapping_add(0x10 * q as u32), scaled);
        }
        s = s.wrapping_add(0x40);
        d = d.wrapping_add(0x40);
        if s == end {
            break;
        }
        blocks += 1;
        if blocks == BLOCK_BOUND {
            return Err(stuck_halt(
                c,
                "SND_DspGain_Process: the count is not a multiple of 16 (the old loop never ended)",
            ));
        }
    }
    Ok(n)
}

/// `void SND_DspGain_Init(GainNode* self)` (0x3cf128): the process method, gain 0, no links, not
/// clean, no callback. Returns 0.
pub fn dsp_gain_init(c: &mut Cpu, this: u32) -> u32 {
    sw(c, this.wrapping_add(GAIN_VALUE), 0);
    sw(c, this.wrapping_add(NODE_NEXT), 0);
    sw(c, this, GAIN_PROCESS);
    sw(c, this.wrapping_add(NODE_NEXT2), 0);
    sw(c, this.wrapping_add(NODE_PREV1), 0);
    sw(c, this.wrapping_add(NODE_PREV2), 0);
    c.sb(this.wrapping_add(NODE_CLEAN), 0);
    sw(c, this.wrapping_add(NODE_RESTORE), 0);
    0
}

/// `void SND_DspGain_SetGain(GainNode* self, const int* params)` (0x3cf158): the gain
/// `params[0] / 256` (`float(p0) * 2^-8`, FPU) at `+0x1c`.
pub fn dsp_gain_set_gain(c: &mut Cpu, this: u32, params: u32) {
    let level = FpuF32::from_i32(lw(c, params) as i32);
    wf(
        c,
        this.wrapping_add(GAIN_VALUE),
        level * FpuF32(0x3b80_0000),
    );
}

/// `int SND_DspSum_Process(SumNode* self, int n, a2, a3)` (0x3cf178): the mixing stage. A
/// temporary buffer (`+0x1c`, `+0x20` samples) smaller than `n` is freed and reallocated for `n`
/// samples (`SND_MemFree`, `SND_MemAlloc`). The first upstream stage (`+8`) then runs with the
/// caller's `a2` and `a3`, the second (`+0xc`) with `a2` and the temporary buffer (`t0` 1 and 2;
/// a result `<= 0` of either is returned as is), and the temporary buffer is added into `a3`,
/// 16 samples per pass (VU0 `add`: `out + temp`, truncating, no NaN or denormals).
/// Returns `n`. Both stages are called without a null check, as the old body does. `n` must be a
/// positive multiple of 16: the old loop ends only when the buffer pointer lands exactly on the
/// end, so any other count halts here after a bound. The two memory calls and the first stage get
/// the argument registers the old body left in `a1..a3` (`n`, `a2`, `a3`).
pub fn dsp_sum_process(c: &mut Cpu, this: u32, n: u32, a2: u32, a3: u32) -> R<u32> {
    if (lw(c, this.wrapping_add(SUM_BUFFER_FRAMES)) as i32) < (n as i32) {
        let old = lw(c, this.wrapping_add(SUM_BUFFER));
        if old != 0 {
            crate::snd_memory::call_mem_free(c, old)?;
        }
        sw(c, this.wrapping_add(SUM_BUFFER_FRAMES), n);
        let block = crate::snd_memory::call_mem_alloc(c, n << 2)?;
        sw(c, this.wrapping_add(SUM_BUFFER), block);
    }
    let first = lw(c, this.wrapping_add(NODE_NEXT));
    let method = lw(c, first);
    c.g[T0][0] = 1;
    let r = call_stage(c, method, [first, n, a2, a3])?;
    if (r as i32) <= 0 {
        return Ok(r);
    }
    let second = lw(c, this.wrapping_add(NODE_NEXT2));
    let temp = lw(c, this.wrapping_add(SUM_BUFFER));
    let method = lw(c, second);
    c.g[T0][0] = 2;
    let r = call_stage(c, method, [second, n, a2, temp])?;
    if (r as i32) <= 0 {
        return Ok(r);
    }
    let temp = lw(c, this.wrapping_add(SUM_BUFFER));
    let end = temp.wrapping_add(n << 2);
    let (mut t, mut d) = (temp, a3);
    let mut blocks = 0u32;
    loop {
        let mut add = [[0u32; 4]; 4];
        let mut out = [[0u32; 4]; 4];
        for q in 0..4usize {
            add[q] = quad(c, t.wrapping_add(0x10 * q as u32));
        }
        for q in 0..4usize {
            out[q] = quad(c, d.wrapping_add(0x10 * q as u32));
        }
        for q in 0..4usize {
            let sum = std::array::from_fn(|l| float::add(out[q][l], add[q][l]).0);
            put_quad(c, d.wrapping_add(0x10 * q as u32), sum);
        }
        t = t.wrapping_add(0x40);
        d = d.wrapping_add(0x40);
        if t == end {
            break;
        }
        blocks += 1;
        if blocks == BLOCK_BOUND {
            return Err(stuck_halt(
                c,
                "SND_DspSum_Process: the count is not a multiple of 16 (the old loop never ended)",
            ));
        }
    }
    Ok(n)
}

/// `void SND_DspSum_Free(SumNode* self)` (0x3cf298): free the temporary buffer (`+0x1c`), if any.
pub fn dsp_sum_free(c: &mut Cpu, this: u32) -> R<()> {
    let temp = lw(c, this.wrapping_add(SUM_BUFFER));
    if temp != 0 {
        crate::snd_memory::call_mem_free(c, temp)?;
    }
    Ok(())
}

/// `int SND_DspSum_Init(SumNode* self)` (0x3cf2c0): the free (`+4`) and process methods, no
/// buffer, no links, not clean. Returns 0.
pub fn dsp_sum_init(c: &mut Cpu, this: u32) -> u32 {
    sw(c, this.wrapping_add(NODE_RESTORE), SUM_FREE);
    sw(c, this, SUM_PROCESS);
    sw(c, this.wrapping_add(SUM_BUFFER_FRAMES), 0);
    sw(c, this.wrapping_add(NODE_NEXT), 0);
    sw(c, this.wrapping_add(NODE_NEXT2), 0);
    sw(c, this.wrapping_add(NODE_PREV1), 0);
    sw(c, this.wrapping_add(NODE_PREV2), 0);
    c.sb(this.wrapping_add(NODE_CLEAN), 0);
    sw(c, this.wrapping_add(SUM_BUFFER), 0);
    0
}

/// `int SND_DspResonator_Process(ResonNode* self, int n, a2, a3)` (0x3cf408): an upstream stage
/// (`+8`) runs first with the buffers swapped (a result `<= 0` is returned as is, a positive one
/// is the count), then `SND_DspResonator_Run(self, count, a2, a3)` runs the resonator. Returns the
/// count.
pub fn dsp_resonator_process(c: &mut Cpu, this: u32, n: u32, a2: u32, a3: u32) -> R<u32> {
    let stage = lw(c, this.wrapping_add(DSP_UPSTREAM));
    let count = if stage != 0 {
        let channel = c.lbu(this.wrapping_add(DSP_CHANNEL));
        c.g[T0][0] = channel;
        let method = lw(c, stage);
        let r = call_stage(c, method, [stage, n, a3, a2])?;
        if (r as i32) <= 0 {
            return Ok(r);
        }
        r
    } else {
        n
    };
    call_dsp_resonator_run(c, this, count, a2, a3)?;
    Ok(count)
}

/// `int SND_DspResonator_Init(ResonNode* self)` (0x3cf498): the process method, no links, not
/// clean, no callback and the cleared state words (`+0x34`, `+0x38`, `+0x3c`). Returns 0.
pub fn dsp_resonator_init(c: &mut Cpu, this: u32) -> u32 {
    sw(c, this.wrapping_add(RESON_CLEAR_C), 0);
    sw(c, this.wrapping_add(NODE_NEXT), 0);
    sw(c, this, RESONATOR_PROCESS);
    sw(c, this.wrapping_add(NODE_NEXT2), 0);
    sw(c, this.wrapping_add(NODE_PREV1), 0);
    sw(c, this.wrapping_add(NODE_PREV2), 0);
    c.sb(this.wrapping_add(NODE_CLEAN), 0);
    sw(c, this.wrapping_add(NODE_RESTORE), 0);
    sw(c, this.wrapping_add(RESON_CLEAR_A), 0);
    sw(c, this.wrapping_add(RESON_CLEAR_B), 0);
    0
}

/// `void SND_DspResonator_SetParams(ResonNode* self, const int* p)` (0x3cf4d0): the resonator
/// coefficients from the parameter block (`rate = p[1] >> 8`, `freq = p[0] >> 8`,
/// `bandwidth = p[2] >> 8`, `gain = p[3] * 2^-8`): the rate (int, `+0x1c`), the frequency and
/// bandwidth (floats, `+0x20`, `+0x24`), `a = 1 - bandwidth * pi / rate` (`+0x28`),
/// `x = 2 * a / (1 + a * a) * cos(2 * pi * freq / rate)` (`+0x2c`, through `SND_Cosf`) and the
/// gain `(1 - a * a) * gain * SND_Sqrt1pSeries(-x * x)` (`+0x30`). Every float operation is the
/// FPU's, in the old order; the callees get the argument registers the old body left (`self`,
/// `p`, the rate).
pub fn dsp_resonator_set_params(c: &mut Cpu, this: u32, params: u32) -> R<()> {
    let two_pi = FpuF32(0x40c9_0fdb);
    let pi = FpuF32(0x4049_0fdb);
    let one = FpuF32::ONE;
    let freq = FpuF32::from_i32((lw(c, params) as i32) >> 8);
    let gain_in = FpuF32::from_i32(lw(c, params.wrapping_add(0xc)) as i32);
    let bandwidth_raw = (lw(c, params.wrapping_add(8)) as i32) >> 8;
    let rate_raw = (lw(c, params.wrapping_add(4)) as i32) >> 8;
    let bandwidth = FpuF32::from_i32(bandwidth_raw);
    let rate = FpuF32::from_i32(rate_raw);
    let angle = freq * two_pi;
    let bandwidth_pi = bandwidth * pi;
    sw(c, this.wrapping_add(RESON_RATE), rate_raw as u32);
    wf(c, this.wrapping_add(RESON_FREQ), freq);
    let gain_scaled = gain_in * FpuF32(0x3b80_0000);
    let angle = angle.div(rate);
    wf(c, this.wrapping_add(RESON_BANDWIDTH), bandwidth);
    let a = one - bandwidth_pi.div(rate);
    let a_sq = a * a;
    wf(c, this.wrapping_add(RESON_A0), a);
    c.f[0] = a.0;
    call_cosf(c, angle.0)?;
    let cosine = FpuF32(c.f[0]);
    let a = rf(c, this.wrapping_add(RESON_A0));
    let x = ((a + a).div(a_sq + one)) * cosine;
    let neg_x = -x;
    wf(c, this.wrapping_add(RESON_COS), x);
    let arg = neg_x * x;
    c.f[0] = neg_x.0;
    call_sqrt_1p_series(c, arg.0)?;
    let series = FpuF32(c.f[0]);
    let gain = ((one - a_sq) * gain_scaled) * series;
    wf(c, this.wrapping_add(RESON_GAIN), gain);
    Ok(())
}

// --- Register adapters (list 3). ----------------------------------------------------------------

fn a_dsp_stretch_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_stretch_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_stretch_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_stretch_init(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_fir_design(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fir_design(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_fir_reset(c: &mut Cpu) {
    fir_reset(c, arg(c, 0));
    ret(c);
}

fn a_fir_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fir_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_dsp_fir_lowpass_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_lowpass_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_fir_lowpass_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_lowpass_init(c, arg(c, 0));
    done(c, ra, r);
}

fn a_dsp_fir_lowpass_set_cutoff(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_lowpass_set_cutoff(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dsp_fir_bandpass_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_bandpass_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_fir_bandpass_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_bandpass_init(c, arg(c, 0));
    done(c, ra, r);
}

fn a_dsp_fir_bandpass_set_range(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_fir_bandpass_set_range(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dsp_gain_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_gain_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_gain_init(c: &mut Cpu) {
    let v = dsp_gain_init(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_gain_set_gain(c: &mut Cpu) {
    dsp_gain_set_gain(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dsp_sum_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_sum_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_sum_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_sum_free(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dsp_sum_init(c: &mut Cpu) {
    let v = dsp_sum_init(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_resonator_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_resonator_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_resonator_init(c: &mut Cpu) {
    let v = dsp_resonator_init(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_resonator_set_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_resonator_set_params(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

// --- List 4: the block delay, buffer source, pass-through and echo (allpass) stages, the
// `sqrt(1 + x)` series and the wet bus scaling. -----------------------------------------------------

/// Entry points written into the stage objects (process and free methods) and called by address.
const BLOCK_DELAY_PROCESS: u32 = 0x003c_f5d0;
const BLOCK_DELAY_FREE: u32 = 0x003c_f6d0;
const BUFFER_SOURCE_PROCESS: u32 = 0x003c_f740;
const ALLPASS_PROCESS: u32 = 0x003c_f7d0;
const ALLPASS_FREE: u32 = 0x003c_f958;

/// The block delay node (`BDELAY`): the delay buffer (`+0x1c`) and its size in samples (`+0x20`),
/// the `half` flag word (`+0x24`, a `u16`) and the `pending` one (`+0x26`, a `u16`).
const BD_BUFFER: u32 = 0x1c;
const BD_FRAMES: u32 = 0x20;
const BD_STATE: u32 = 0x24;
const BD_PENDING: u32 = 0x26;

/// The echo effect (`SFILTER`): the delay line (`+0x1c`, 16-byte aligned) and what `SND_MemAlloc`
/// returned for it (`+0x20`), the write position (`+0x24`) and the line's length (`+0x28`) in
/// samples, the feedback level (`+0x30`) and its negative (`+0x34`).
const FX_DELAY: u32 = 0x1c;
const FX_RAW: u32 = 0x20;
const FX_INDEX: u32 = 0x24;
const FX_SIZE: u32 = 0x28;
const FX_LEVEL: u32 = 0x30;
const FX_NEG_LEVEL: u32 = 0x34;

/// The wet bus pointer (`0x510000 + 0x5b54`) and the dry mix buffer (`0x510000 + 0x5d80`).
const WET_BUS_PTR: u32 = 0x0051_5b54;
const MIX_BUFFER: u32 = 0x0051_5d80;

/// `int SND_DspBlockDelay_Process(BDELAY* node, int n, a2, a3)` (0x3cf5d0): a set `half` flag
/// (`+0x24`) is cleared and the `pending` flag (`+0x26`) set. A delay buffer smaller than `n`
/// samples is freed (if there is one) and reallocated for `n` (`SND_MemFree`, `SND_MemAlloc`).
/// With `pending` clear the input `a3` just takes the buffer's content (`Util_MemCpy`) and
/// `half` is set; with it set the upstream stage (`+8`, called without a null check) runs
/// first (`a2`/`a3` swapped, `t0` 1; a result `<= 0` is the result), then its output is copied
/// to `a3` and into the buffer and `pending` is cleared. Returns `n`. The calls get the argument
/// registers the old body left (`n`, `a2`, `a3` after the memory calls; `a2` as fourth argument of
/// the copies).
pub fn dsp_block_delay_process(c: &mut Cpu, node: u32, n: u32, a2: u32, a3: u32) -> R<u32> {
    if lhu(c, node.wrapping_add(BD_STATE)) != 0 {
        sh(c, node.wrapping_add(BD_STATE), 0);
        sh(c, node.wrapping_add(BD_PENDING), 1);
    }
    let bytes = n << 2;
    if (lw(c, node.wrapping_add(BD_FRAMES)) as i32) < (n as i32) {
        let old = lw(c, node.wrapping_add(BD_BUFFER));
        if old != 0 {
            crate::snd_memory::call_mem_free(c, old)?;
        }
        let block = crate::snd_memory::call_mem_alloc(c, bytes)?;
        sw(c, node.wrapping_add(BD_BUFFER), block);
        sw(c, node.wrapping_add(BD_FRAMES), n);
    }
    if lhu(c, node.wrapping_add(BD_PENDING)) == 0 {
        let delay = lw(c, node.wrapping_add(BD_BUFFER));
        crate::snd_memory::call_mem_copy(c, a3, delay, bytes)?;
        sh(c, node.wrapping_add(BD_STATE), 1);
    } else {
        let stage = lw(c, node.wrapping_add(DSP_UPSTREAM));
        let method = lw(c, stage);
        c.g[T0][0] = 1;
        let r = call_stage(c, method, [stage, n, a3, a2])?;
        if (r as i32) <= 0 {
            return Ok(r);
        }
        crate::snd_memory::call_mem_copy(c, a3, a2, bytes)?;
        let delay = lw(c, node.wrapping_add(BD_BUFFER));
        crate::snd_memory::call_mem_copy(c, delay, a2, bytes)?;
        sh(c, node.wrapping_add(BD_PENDING), 0);
    }
    Ok(n)
}

/// `void SND_DspBlockDelay_Free(BDELAY* node)` (0x3cf6d0): free the delay buffer (`+0x1c`), if
/// any (the same words as the sum stage's temporary buffer).
pub fn dsp_block_delay_free(c: &mut Cpu, node: u32) -> R<()> {
    dsp_sum_free(c, node)
}

/// `int SND_DspBlockDelay_Init(BDELAY* node)` (0x3cf6f8): the free (`+4`) and process methods,
/// `pending` set, `half` clear, no links, not clean, no buffer. Returns 0.
pub fn dsp_block_delay_init(c: &mut Cpu, node: u32) -> u32 {
    sh(c, node.wrapping_add(BD_PENDING), 1);
    sw(c, node.wrapping_add(NODE_RESTORE), BLOCK_DELAY_FREE);
    sw(c, node, BLOCK_DELAY_PROCESS);
    sw(c, node.wrapping_add(NODE_NEXT), 0);
    sw(c, node.wrapping_add(NODE_NEXT2), 0);
    sw(c, node.wrapping_add(NODE_PREV1), 0);
    sw(c, node.wrapping_add(NODE_PREV2), 0);
    c.sb(node.wrapping_add(NODE_CLEAN), 0);
    sw(c, node.wrapping_add(BD_FRAMES), 0);
    sw(c, node.wrapping_add(BD_BUFFER), 0);
    sh(c, node.wrapping_add(BD_STATE), 0);
    0
}

/// `int SND_DspBufferSource_Process(effect* e, int n, int, float* dst)` (0x3cf740): copy `n`
/// samples from the source buffer (`+0x1c`) to `dst` (`Util_MemCpy`, `dst` also as the fourth
/// argument, as the old body left it) and advance the source past them. Returns `n`.
pub fn dsp_buffer_source_process(c: &mut Cpu, e: u32, n: u32, dst: u32) -> R<u32> {
    let bytes = n << 2;
    let source = lw(c, e.wrapping_add(FX_DELAY));
    crate::snd_memory::call_mem_copy(c, dst, source, bytes)?;
    let source = lw(c, e.wrapping_add(FX_DELAY));
    sw(c, e.wrapping_add(FX_DELAY), source.wrapping_add(bytes));
    Ok(n)
}

/// `int SND_DspBufferSource_Init(effect* e, float* data)` (0x3cf798): the source buffer, no
/// restore method and the process method. Returns the process method (what the old body left in
/// `v0`).
pub fn dsp_buffer_source_init(c: &mut Cpu, e: u32, data: u32) -> u32 {
    sw(c, e.wrapping_add(FX_DELAY), data);
    sw(c, e.wrapping_add(NODE_RESTORE), 0);
    sw(c, e, BUFFER_SOURCE_PROCESS);
    BUFFER_SOURCE_PROCESS
}

/// `int SND_DspPassThru_Init(effect* e)` (0x3cf7b0): no source, no links, not clean. Returns 0.
pub fn dsp_pass_thru_init(c: &mut Cpu, e: u32) -> u32 {
    sw(c, e.wrapping_add(FX_DELAY), 0);
    sw(c, e.wrapping_add(NODE_NEXT), 0);
    sw(c, e.wrapping_add(NODE_NEXT2), 0);
    sw(c, e.wrapping_add(NODE_PREV1), 0);
    sw(c, e.wrapping_add(NODE_PREV2), 0);
    c.sb(e.wrapping_add(NODE_CLEAN), 0);
    0
}

/// `int SND_DspAllpass_Process(effect* e, int n, float* src, float* dst)` (0x3cf7d0): the echo.
/// The upstream stage (`+8`, if any) runs first (buffers swapped, channel byte in `t0`; a result
/// `<= 0` is the result). The `n` samples are then taken through the delay line in chunks that
/// end at the line's end (the write position wraps to 0 once it has reached the length): per
/// block of 16 samples (VU0: truncating, no NaN or denormals), with `d` the line, `s` the input
/// and `x`, `y` the feedback level and its negative, `d' = d * x + s` goes back into the line
/// and `dst = d' * y + d` out. All 16 values of a block are read before the first is written.
/// Returns `n`. A chunk that is not a positive multiple of 16 never ends in the old body (its
/// block loop ends only when the input pointer lands exactly on the end): it halts here.
pub fn dsp_allpass_process(c: &mut Cpu, e: u32, n: u32, src: u32, dst: u32) -> R<u32> {
    let stage = lw(c, e.wrapping_add(DSP_UPSTREAM));
    if stage != 0 {
        let channel = c.lbu(e.wrapping_add(DSP_CHANNEL));
        let method = lw(c, stage);
        c.g[T0][0] = channel;
        let r = call_stage(c, method, [stage, n, dst, src])?;
        if (r as i32) <= 0 {
            return Ok(r);
        }
    }
    let (mut src_p, mut dst_p, mut left) = (src, dst, n as i32);
    if left > 0 {
        let size = lw(c, e.wrapping_add(FX_SIZE)) as i32;
        loop {
            if !((lw(c, e.wrapping_add(FX_INDEX)) as i32) < size) {
                sw(c, e.wrapping_add(FX_INDEX), 0);
            }
            let index = lw(c, e.wrapping_add(FX_INDEX));
            let line_len = lw(c, e.wrapping_add(FX_SIZE));
            let line = lw(c, e.wrapping_add(FX_DELAY));
            let mut chunk = line_len.wrapping_sub(index) as i32;
            let mut delay_p = line.wrapping_add(index << 2);
            if left < chunk {
                chunk = left;
            }
            let span = (chunk as u32) << 2;
            let [level, neg_level, _, _] = quad(c, e.wrapping_add(FX_LEVEL));
            if span == 0 || span & 0x3f != 0 || (span >> 6) > BLOCK_BOUND {
                return Err(stuck_halt(
                    c,
                    "SND_DspAllpass_Process: the chunk is not a positive multiple of 16 (the old loop never ended)",
                ));
            }
            let (mut s, mut o) = (src_p, dst_p);
            for _ in 0..(span >> 6) {
                let mut d = [[0u32; 4]; 4];
                let mut input = [[0u32; 4]; 4];
                for q in 0..4usize {
                    d[q] = quad(c, delay_p.wrapping_add(0x10 * q as u32));
                }
                for q in 0..4usize {
                    input[q] = quad(c, s.wrapping_add(0x10 * q as u32));
                }
                let mut fed = [[0u32; 4]; 4];
                let mut out = [[0u32; 4]; 4];
                for q in 0..4usize {
                    for l in 0..4usize {
                        let back = float::add(float::mul(d[q][l], level).0, input[q][l]).0;
                        fed[q][l] = back;
                        out[q][l] = float::add(float::mul(back, neg_level).0, d[q][l]).0;
                    }
                }
                for q in 0..4usize {
                    put_quad(c, delay_p.wrapping_add(0x10 * q as u32), fed[q]);
                }
                for q in 0..4usize {
                    put_quad(c, o.wrapping_add(0x10 * q as u32), out[q]);
                }
                s = s.wrapping_add(0x40);
                o = o.wrapping_add(0x40);
                delay_p = delay_p.wrapping_add(0x40);
            }
            sw(
                c,
                e.wrapping_add(FX_INDEX),
                index.wrapping_add(chunk as u32),
            );
            dst_p = dst_p.wrapping_add(span);
            left = left.wrapping_sub(chunk);
            src_p = src_p.wrapping_add(span);
            if left <= 0 {
                break;
            }
        }
    }
    Ok(n)
}

/// `void SND_DspAllpass_Free(effect* e)` (0x3cf958): free the delay line's raw allocation
/// (`+0x20`), if any, and clear both pointers.
pub fn dsp_allpass_free(c: &mut Cpu, e: u32) -> R<()> {
    let raw = lw(c, e.wrapping_add(FX_RAW));
    if raw != 0 {
        crate::snd_memory::call_mem_free(c, raw)?;
        sw(c, e.wrapping_add(FX_DELAY), 0);
        sw(c, e.wrapping_add(FX_RAW), 0);
    }
    Ok(())
}

/// `int SND_DspAllpass_Init(effect* e)` (0x3cf998): the free (`+4`) and process methods, no
/// links, not clean, no delay line. Returns 0.
pub fn dsp_allpass_init(c: &mut Cpu, e: u32) -> u32 {
    sw(c, e.wrapping_add(NODE_RESTORE), ALLPASS_FREE);
    sw(c, e, ALLPASS_PROCESS);
    sw(c, e.wrapping_add(FX_DELAY), 0);
    sw(c, e.wrapping_add(NODE_NEXT), 0);
    sw(c, e.wrapping_add(NODE_NEXT2), 0);
    sw(c, e.wrapping_add(NODE_PREV1), 0);
    sw(c, e.wrapping_add(NODE_PREV2), 0);
    c.sb(e.wrapping_add(NODE_CLEAN), 0);
    sw(c, e.wrapping_add(FX_RAW), 0);
    0
}

/// `void SND_DspAllpass_SetParams(effect* e, const int* p)` (0x3cf9d8): free the old delay line,
/// then the feedback level `(p[0] >> 1) * (1/127)` (FPU) and its negative (`+0x30`, `+0x34`), and
/// a zeroed delay line of `SND_CalcPrimeDelay(p[1] >> 8, p[2] >> 8)` samples (`+0x28`): the block
/// from `SND_MemAlloc` (`+0x20`) with 16 bytes to align within (`+0x1c`), the write position 0.
/// The callees get the argument registers the old body left (the prime delay: `a2`, `a3` as the
/// free left them; the allocation and the `memset`: `a1..a3` as the prime delay left them).
pub fn dsp_allpass_set_params(c: &mut Cpu, e: u32, params: u32) -> R<()> {
    let delay_ms = (lw(c, params.wrapping_add(8)) as i32) >> 8;
    let gain = (lw(c, params) as i32) >> 1;
    let rate = (lw(c, params.wrapping_add(4)) as i32) >> 8;
    call_dsp_allpass_free(c, e)?;
    let k = FpuF32(0x3c01_0204);
    let level = FpuF32::from_i32(gain) * k;
    let neg_level = FpuF32(level.0 ^ 0x8000_0000);
    wf(c, e.wrapping_add(FX_LEVEL), level);
    wf(c, e.wrapping_add(FX_NEG_LEVEL), neg_level);
    let samples = crate::snd_util::call_calc_prime_delay(c, rate as u32, delay_ms as u32)?;
    let bytes = samples << 2;
    sw(c, e.wrapping_add(FX_SIZE), samples);
    let raw = crate::snd_memory::call_mem_alloc(c, bytes.wrapping_add(0x10))?;
    let aligned = raw.wrapping_add(0xf) & !0xf;
    sw(c, e.wrapping_add(FX_RAW), raw);
    sw(c, e.wrapping_add(FX_DELAY), aligned);
    ssx3_game_libc::mem::call_memset(c, aligned, 0, bytes)?;
    sw(c, e.wrapping_add(FX_INDEX), 0);
    Ok(())
}

/// `float SND_Sqrt1pSeries(float x)` (0x3cfa98): the series of `sqrt(1 + x)` to the seventh
/// order, `1 + x/2 - x^2/8 - ...`, each term the previous one times `x` times its coefficient
/// (`-1/2`, `-5/8`, `-0.7`, `-3/4`, `-0.786`; FPU rounding at every step, in the old order),
/// added in order. The old body also left the partial terms in `f1`..`f7`: not reproduced.
pub fn sqrt_1p_series(x: FpuF32) -> FpuF32 {
    let half = x * FpuF32(0x3f00_0000);
    let t1 = half * FpuF32(0xbe80_0000);
    let mut sum = half + FpuF32::ONE;
    let t1 = t1 * x;
    let t2 = t1 * FpuF32(0xbf00_0000);
    sum = sum + t1;
    let t2 = t2 * x;
    let t4 = t2 * FpuF32(0xbf20_0000);
    sum = sum + t2;
    let t4 = t4 * x;
    let t5 = t4 * FpuF32(0xbf33_3333);
    sum = sum + t4;
    let t5 = t5 * x;
    let t6 = t5 * FpuF32(0xbf40_0000);
    sum = sum + t5;
    let t6 = t6 * x;
    let t7 = t6 * FpuF32(0xbf49_23a3);
    sum = sum + t6;
    let t7 = t7 * x;
    sum + t7
}

/// `void SND_MixScaleWetBus(int n)` (0x3cc878): with a wet bus (pointer at `0x515b54`), the `n`
/// floats of the dry mix buffer (`0x515d80`) are scaled by 127 (VU0 `mul`: truncating) and
/// stored truncated to integers in the wet bus, 16 per pass (all 16 read first); the buffer is
/// cleared as it goes. Nothing without a wet bus. `n` must be a positive multiple of 16: the old
/// loop ends only when its pointer lands exactly on the end, so any other count halts here.
pub fn mix_scale_wet_bus(c: &mut Cpu, n: u32) -> R<()> {
    let wet = lw(c, WET_BUS_PTR);
    if wet == 0 {
        return Ok(());
    }
    let span = n << 2;
    if span == 0 || span & 0x3f != 0 || (span >> 6) > BLOCK_BOUND {
        return Err(stuck_halt(
            c,
            "SND_MixScaleWetBus: the count is not a positive multiple of 16 (the old loop never ended)",
        ));
    }
    let scale = float::from_fixed(0x7f, 0);
    let (mut s, mut d) = (MIX_BUFFER, wet);
    for _ in 0..(span >> 6) {
        let mut block = [[0u32; 4]; 4];
        for q in 0..4usize {
            block[q] = quad(c, s.wrapping_add(0x10 * q as u32));
        }
        for q in 0..4u32 {
            put_quad(c, s.wrapping_add(0x10 * q), [0; 4]);
        }
        for q in 0..4usize {
            let scaled = block[q].map(|x| float::to_fixed(float::mul(x, scale).0, 0));
            put_quad(c, d.wrapping_add(0x10 * q as u32), scaled);
        }
        s = s.wrapping_add(0x40);
        d = d.wrapping_add(0x40);
    }
    Ok(())
}

// --- Register adapters (list 4). ----------------------------------------------------------------

fn a_dsp_block_delay_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_block_delay_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_block_delay_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_block_delay_free(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dsp_block_delay_init(c: &mut Cpu) {
    let v = dsp_block_delay_init(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_buffer_source_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_buffer_source_process(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_buffer_source_init(c: &mut Cpu) {
    let v = dsp_buffer_source_init(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_pass_thru_init(c: &mut Cpu) {
    let v = dsp_pass_thru_init(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_allpass_process(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_allpass_process(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dsp_allpass_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_allpass_free(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dsp_allpass_init(c: &mut Cpu) {
    let v = dsp_allpass_init(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_allpass_set_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dsp_allpass_set_params(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_sqrt_1p_series(c: &mut Cpu) {
    let v = sqrt_1p_series(farg(c, 0));
    set_fret(c, v);
    ret(c);
}

fn a_mix_scale_wet_bus(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mix_scale_wet_bus(c, arg(c, 0));
    done_void(c, ra, r);
}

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

/// SND_MixDeclick16 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mix_declick16(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7600;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mix_declick16)
    {
        // Added by hand so a replacement sees the mixer buffers.
        return crate::snd_ee::lend_mix_buffers(c, &[x1], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1])
        });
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
        mix_declick16(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspRemove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_remove(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8fb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_remove)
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
        let r = dsp_remove(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspNode_DestroyTree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_node_destroy_tree(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c9040;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_node_destroy_tree)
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
        let ra = c.g[RA][0];
        let r = dsp_node_destroy_tree(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspNode_Connect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_node_connect(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c90c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_node_connect)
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
        let v = dsp_node_connect(c, x0, x1, x2, x3);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspClip16_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_clip16_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ca7a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_clip16_init)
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
        dsp_clip16_init(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspLowpass_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_lowpass_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ca870;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_lowpass_init)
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
        let v = dsp_lowpass_init(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspLowpass_SetParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_lowpass_set_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ca8a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_lowpass_set_params)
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
        dsp_lowpass_set_params(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspFirHighpass_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_fir_highpass_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ca990;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_fir_highpass_init)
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
        let ra = c.g[RA][0];
        let r = dsp_fir_highpass_init(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspFirHighpass_SetCutoff called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_fir_highpass_set_cutoff(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ca9d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_fir_highpass_set_cutoff)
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
        let r = dsp_fir_highpass_set_cutoff(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_Drain called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stretch_drain(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cadf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stretch_drain)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stretch_drain(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_SetRatio called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stretch_set_ratio(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cb110;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stretch_set_ratio)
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
        let r = stretch_set_ratio(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_stretch_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cb280;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_stretch_init)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = dsp_stretch_init(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspDistortion_SetAmount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_distortion_set_amount(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cb4a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_distortion_set_amount)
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
        dsp_distortion_set_amount(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspDistortion_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_distortion_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cb528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_distortion_init)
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
        dsp_distortion_init(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspResample_SetRate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_resample_set_rate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cb538;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_resample_set_rate)
    {
        // Added by hand so a replacement sees the resampler history.
        return crate::snd_ee::lend_mix_buffers(c, &[x0.wrapping_add(RS_FRAME)], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1])
        });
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
        dsp_resample_set_rate(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_FirReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fir_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ceb90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fir_reset)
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
        fir_reset(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_FirProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fir_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cebe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fir_process)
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
        let r = fir_process(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspFirLowpass_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_fir_lowpass_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cee88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_fir_lowpass_init)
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
        let ra = c.g[RA][0];
        let r = dsp_fir_lowpass_init(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspFirLowpass_SetCutoff called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_fir_lowpass_set_cutoff(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ceed0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_fir_lowpass_set_cutoff)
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
        let r = dsp_fir_lowpass_set_cutoff(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspFirBandpass_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_fir_bandpass_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cefb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_fir_bandpass_init)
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
        let ra = c.g[RA][0];
        let r = dsp_fir_bandpass_init(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspFirBandpass_SetRange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_fir_bandpass_set_range(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ceff8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_fir_bandpass_set_range)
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
        let r = dsp_fir_bandpass_set_range(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspGain_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_gain_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_gain_init)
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
        let v = dsp_gain_init(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspGain_SetGain called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_gain_set_gain(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf158;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_gain_set_gain)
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
        dsp_gain_set_gain(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspSum_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_sum_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf2c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_sum_init)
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
        let v = dsp_sum_init(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspResonator_Run called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_resonator_run(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf300;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_resonator_run)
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
        dsp_resonator_run(c, x0, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspResonator_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_resonator_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_resonator_init)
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
        let v = dsp_resonator_init(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspBlockDelay_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_block_delay_init(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf6f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_block_delay_init)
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
        let v = dsp_block_delay_init(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspBufferSource_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_buffer_source_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf798;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_buffer_source_init)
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
        let v = dsp_buffer_source_init(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspPassThru_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_pass_thru_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf7b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_pass_thru_init)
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
        let v = dsp_pass_thru_init(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspAllpass_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_allpass_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf998;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_allpass_init)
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
        let v = dsp_allpass_init(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_Splice called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stretch_splice(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cac88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stretch_splice)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stretch_splice(c, x0, x1, x2 as i32);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_Run called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stretch_run(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cafd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stretch_run)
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
        let r = stretch_run(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspResonator_SetParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_resonator_set_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf4d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_resonator_set_params)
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
        let r = dsp_resonator_set_params(c, x0, x1);
        done_void(c, ra, r);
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

/// SND_MixAddRamp16 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mix_add_ramp16(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7828;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mix_add_ramp16)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        // Added by hand so a replacement sees the mixer buffers.
        return crate::snd_ee::lend_mix_buffers(c, &[x0, x1], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        mix_add_ramp16(
            c,
            x0,
            x1,
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_Crossfade called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stretch_crossfade(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003caa28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stretch_crossfade)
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
        stretch_crossfade(c, x0, x1, x2, x3, x4 as i32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_ChooseSplice called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stretch_choose_splice(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cab28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stretch_choose_splice)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = stretch_choose_splice(c, x0, x1, x2, ssx3_game_base::ps2f::FpuF32(f0));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspStretch_CalcInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stretch_calc_input(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003caea0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stretch_calc_input)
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
        let r = stretch_calc_input(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspResample_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_resample_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cbb28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_resample_init)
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
        dsp_resample_init(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_FirDesign called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fir_design(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce7c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fir_design)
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
        let r = fir_design(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspAllpass_Free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_allpass_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf958;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_allpass_free)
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
        let ra = c.g[RA][0];
        let r = dsp_allpass_free(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Sqrt1pSeries called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sqrt_1p_series(c: &mut Cpu, f0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cfa98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sqrt_1p_series)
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
        let v = sqrt_1p_series(ssx3_game_base::ps2f::FpuF32(f0));
        set_fret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspAllpass_SetParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_allpass_set_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cf9d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_allpass_set_params)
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
        let r = dsp_allpass_set_params(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003c_4af8, a_spu_mem_clamp_block, "SND_SpuMemClampBlock"),
    (
        0x003c_b538,
        a_dsp_resample_set_rate,
        "SND_DspResample_SetRate",
    ),
    (0x003c_a6a8, a_dsp_clip16_process, "SND_DspClip16_Process"),
    (
        0x003c_b540,
        a_dsp_resample_process,
        "SND_DspResample_Process",
    ),
    (0x003c_7828, a_mix_add_ramp16, "SND_MixAddRamp16"),
    (0x003b_5f98, a_fire_events, "SND_FireEvents"),
    (0x003c_7600, a_mix_declick16, "SND_MixDeclick16"),
    (0x003c_bb28, a_dsp_resample_init, "SND_DspResample_Init"),
    (0x003b_5b20, a_spu_mem_set_base, "SND_SpuMemSetBase"),
    (0x003b_5b68, a_spu_mem_get_free, "SND_SpuMemGetFree"),
    (0x003c_4d78, a_spu_mem_free, "SND_SpuMemFree"),
    (0x003c_a7a0, a_dsp_clip16_init, "SND_DspClip16_Init"),
    (0x003b_8290, a_fx_flags_to_mask, "SND_FxFlagsToMask"),
    (0x003c_3728, a_pan_lookup, "SND_PanLookup"),
    (0x003c_3780, a_pan_fix_quadrant, "SND_PanFixQuadrant"),
    (
        0x003c_b328,
        a_dsp_distortion_process,
        "SND_DspDistortion_Process",
    ),
    (
        0x003c_b4a8,
        a_dsp_distortion_set_amount,
        "SND_DspDistortion_SetAmount",
    ),
    (0x003c_b528, a_dsp_distortion_init, "SND_DspDistortion_Init"),
    (0x003c_f300, a_dsp_resonator_run, "SND_DspResonator_Run"),
    (0x003b_c770, a_sinf, "SND_Sinf"),
    (0x003b_c840, a_cosf, "SND_Cosf"),
    (0x003c_4b70, a_spu_mem_alloc, "SND_SpuMemAlloc"),
    (0x003c_5660, a_round_sample_rate, "SND_RoundSampleRate"),
    (0x003c_8fb0, a_dsp_remove, "SND_DspRemove"),
    (0x003c_9010, a_dsp_node_call_free, "SND_DspNode_CallFree"),
    (
        0x003c_9040,
        a_dsp_node_destroy_tree,
        "SND_DspNode_DestroyTree",
    ),
    (0x003c_90c0, a_dsp_node_connect, "SND_DspNode_Connect"),
    (0x003c_a7b8, a_dsp_lowpass_process, "SND_DspLowpass_Process"),
    (0x003c_a870, a_dsp_lowpass_init, "SND_DspLowpass_Init"),
    (
        0x003c_a8a0,
        a_dsp_lowpass_set_params,
        "SND_DspLowpass_SetParams",
    ),
    (
        0x003c_a900,
        a_dsp_fir_highpass_process,
        "SND_DspFirHighpass_Process",
    ),
    (
        0x003c_a990,
        a_dsp_fir_highpass_init,
        "SND_DspFirHighpass_Init",
    ),
    (
        0x003c_a9d8,
        a_dsp_fir_highpass_set_cutoff,
        "SND_DspFirHighpass_SetCutoff",
    ),
    (0x003c_aa28, a_stretch_crossfade, "SND_DspStretch_Crossfade"),
    (
        0x003c_ab28,
        a_stretch_choose_splice,
        "SND_DspStretch_ChooseSplice",
    ),
    (0x003c_ac88, a_stretch_splice, "SND_DspStretch_Splice"),
    (0x003c_adf0, a_stretch_drain, "SND_DspStretch_Drain"),
    (
        0x003c_aea0,
        a_stretch_calc_input,
        "SND_DspStretch_CalcInput",
    ),
    (0x003c_afd0, a_stretch_run, "SND_DspStretch_Run"),
    (0x003c_b110, a_stretch_set_ratio, "SND_DspStretch_SetRatio"),
    (0x003cb1a8, a_dsp_stretch_process, "SND_DspStretch_Process"),
    (0x003cb280, a_dsp_stretch_init, "SND_DspStretch_Init"),
    (0x003ce7c0, a_fir_design, "SND_FirDesign"),
    (0x003ceb90, a_fir_reset, "SND_FirReset"),
    (0x003cebe8, a_fir_process, "SND_FirProcess"),
    (
        0x003cee08,
        a_dsp_fir_lowpass_process,
        "SND_DspFirLowpass_Process",
    ),
    (0x003cee88, a_dsp_fir_lowpass_init, "SND_DspFirLowpass_Init"),
    (
        0x003ceed0,
        a_dsp_fir_lowpass_set_cutoff,
        "SND_DspFirLowpass_SetCutoff",
    ),
    (
        0x003cef20,
        a_dsp_fir_bandpass_process,
        "SND_DspFirBandpass_Process",
    ),
    (
        0x003cefb0,
        a_dsp_fir_bandpass_init,
        "SND_DspFirBandpass_Init",
    ),
    (
        0x003ceff8,
        a_dsp_fir_bandpass_set_range,
        "SND_DspFirBandpass_SetRange",
    ),
    (0x003cf060, a_dsp_gain_process, "SND_DspGain_Process"),
    (0x003cf128, a_dsp_gain_init, "SND_DspGain_Init"),
    (0x003cf158, a_dsp_gain_set_gain, "SND_DspGain_SetGain"),
    (0x003cf178, a_dsp_sum_process, "SND_DspSum_Process"),
    (0x003cf298, a_dsp_sum_free, "SND_DspSum_Free"),
    (0x003cf2c0, a_dsp_sum_init, "SND_DspSum_Init"),
    (
        0x003cf408,
        a_dsp_resonator_process,
        "SND_DspResonator_Process",
    ),
    (0x003cf498, a_dsp_resonator_init, "SND_DspResonator_Init"),
    (
        0x003cf4d0,
        a_dsp_resonator_set_params,
        "SND_DspResonator_SetParams",
    ),
    (
        0x003cf5d0,
        a_dsp_block_delay_process,
        "SND_DspBlockDelay_Process",
    ),
    (0x003cf6d0, a_dsp_block_delay_free, "SND_DspBlockDelay_Free"),
    (0x003cf6f8, a_dsp_block_delay_init, "SND_DspBlockDelay_Init"),
    (
        0x003cf740,
        a_dsp_buffer_source_process,
        "SND_DspBufferSource_Process",
    ),
    (
        0x003cf798,
        a_dsp_buffer_source_init,
        "SND_DspBufferSource_Init",
    ),
    (0x003cf7b0, a_dsp_pass_thru_init, "SND_DspPassThru_Init"),
    (0x003cf7d0, a_dsp_allpass_process, "SND_DspAllpass_Process"),
    (0x003cf958, a_dsp_allpass_free, "SND_DspAllpass_Free"),
    (0x003cf998, a_dsp_allpass_init, "SND_DspAllpass_Init"),
    (
        0x003cf9d8,
        a_dsp_allpass_set_params,
        "SND_DspAllpass_SetParams",
    ),
    (0x003cfa98, a_sqrt_1p_series, "SND_Sqrt1pSeries"),
    (0x003cc878, a_mix_scale_wet_bus, "SND_MixScaleWetBus"),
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

    #[test]
    fn scratch_history_and_interpolation() {
        use crate::snd_memory::{mem_alloc, mem_free};

        Scratch::check_layout();
        Frame::check_layout();
        let mut c = crate::difftest::fresh();
        crate::snd::mem_init_heap(&mut c, DATA, 0x1000);
        let o = mem_alloc(&mut c, 0x38);
        let frame = o + RS_FRAME;
        sw(&mut c, frame, 79);
        dsp_resample_init(&mut c, o);
        assert_eq!(c.live_object::<Frame>(frame).unwrap().samples, [0; 4]);
        let input = DATA + 0x2000;
        let out = DATA + 0x5000;
        sw(&mut c, o + RS_STEP, 0x8000);
        sh(&mut c, o + RS_STARTED, 1);
        let even = |i: usize| ((2 * i) as f32).to_bits();
        c.object::<Frame>(frame).samples = std::array::from_fn(even);
        let src = &mut c.object::<Scratch>(input).samples;
        src.fill(77);
        for (i, v) in src.iter_mut().enumerate().take(12).skip(4) {
            *v = even(i);
        }
        c.object::<RenderBlock>(out).samples.fill(88);
        assert_eq!(dsp_resample_process(&mut c, o, 16, input, out).unwrap(), 16);
        assert_eq!(
            c.object::<Scratch>(input).samples[..4],
            [even(0), even(1), even(2), even(3)]
        );
        let y = &c.object::<RenderBlock>(out).samples;
        assert_eq!(y[1], 1.0f32.to_bits());
        assert_eq!(y[14], 14.0f32.to_bits());
        assert_eq!(y[15], 15.0f32.to_bits());
        assert_eq!(
            c.object::<Frame>(frame).samples,
            [even(8), even(9), even(10), even(11)]
        );

        // At unity only the last two words are still owed. The frame
        // reload comes from the shifted output, even without an upstream.
        sw(&mut c, o + RS_STEP, RS_UNITY);
        sh(&mut c, o + RS_TAKEN, 2);
        c.object::<RenderBlock>(out).samples[14..18].copy_from_slice(&[41, 42, 43, 44]);
        dsp_resample_process(&mut c, o, 16, input, out).unwrap();
        assert_eq!(
            c.object::<RenderBlock>(out).samples[..2],
            [even(10), even(11)]
        );
        assert_eq!(c.object::<Frame>(frame).samples, [41, 42, 43, 44]);
        mem_free(&mut c, o);
        assert!(c.live_object::<Frame>(frame).is_none());
        assert_eq!(lw(&mut c, frame + 12), 44);
        assert_eq!(mem_alloc(&mut c, 0x38), o);
        dsp_resample_init(&mut c, o);
        assert_eq!(c.live_object::<Frame>(frame).unwrap().samples, [0; 4]);
    }

    #[test]
    fn resampler_output_inside_scratch() {
        let c = &mut *crate::difftest::fresh();
        let input = DATA + 0x2000;
        sw(c, 0x0051_5bf0, input);
        sw(c, DATA + RS_STEP, 0x8000);
        sh(c, DATA + RS_STARTED, 1);
        let even = |i: usize| ((2 * i) as f32).to_bits();
        c.object::<Frame>(DATA + RS_FRAME).samples = std::array::from_fn(even);
        let src = &mut c.object::<Scratch>(input).samples;
        src.fill(77);
        for (i, v) in src.iter_mut().enumerate().take(12).skip(4) {
            *v = even(i);
        }
        // The output misses the first 512 words but still aliases the temporary.
        assert_eq!(
            dsp_resample_process(c, DATA, 16, input, input + 0x1000).unwrap(),
            16
        );
        let samples = &c.object::<Scratch>(input).samples;
        assert_eq!(samples[1023], 77);
        assert_eq!(samples[1025], 1.0f32.to_bits());
        assert_eq!(samples[1039], 15.0f32.to_bits());
        assert_eq!(samples[1040], 77);
    }

    #[test]
    fn scratch_upstream_and_end() {
        let mut c = crate::difftest::fresh();
        let o = DATA;
        let input = DATA + 0x2000;
        let out = DATA + 0x5000;
        sw(&mut c, o + RS_STEP, 0x8000);
        sh(&mut c, o + RS_TAKEN, 2);
        sw(&mut c, o + DSP_UPSTREAM, o + 64);
        sw(&mut c, o + 64, FAKE);
        c.object::<Scratch>(input).samples.fill(33);
        c.object::<Frame>(o + RS_FRAME).samples.fill(55);
        c.hooks.miss = |c, _| {
            let p = arg(c, 3);
            assert_eq!(p, DATA + 0x2008);
            assert_eq!(lw(c, DATA + RS_FRAME), 55);
            assert_eq!(lw(c, p), 33);
            sw(c, p, 44);
            set_ret(c, 0);
            ret(c);
        };
        assert_eq!(dsp_resample_process(&mut c, o, 16, input, out).unwrap(), 0);
        assert_eq!(c.object::<Scratch>(input).samples[..3], [0, 0, 44]);
        assert_eq!(c.object::<Frame>(o + RS_FRAME).samples, [0; 4]);
    }

    /// Where the wrappers store `v0` / `f0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the callee fakes (a magic word in the fixture's machine).
    const GATE: u32 = DATA + 0x7f00;
    const MAGIC: u32 = 0x5d5d_0a11;
    /// An address with no function behind it: calls to it are faked by the harness.
    const FAKE: u32 = fakes::FAKE;
    /// A real leaf (`return 0`) used as an upstream stage answering "nothing to do".
    const LEAF_ZERO: u32 = 0x003c_e198;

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

    /// `SND_DspResample_SetRate`.
    #[test]
    fn dsp_resample_set_rate_boundary() {
        run(a_dsp_resample_set_rate, 0x003c_b538, 40, &|c, r, _| {
            args(c, &[DATA + 0x100, r.next_u32()]);
        });
    }

    /// `SND_DspResample_Init`: the object holds junk beforehand.
    #[test]
    fn dsp_resample_init_boundary() {
        run(a_dsp_resample_init, 0x003c_bb28, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspClip16_Init`.
    #[test]
    fn dsp_clip16_init_boundary() {
        run(a_dsp_clip16_init, 0x003c_a7a0, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x10);
            args(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspDistortion_Init`.
    #[test]
    fn dsp_distortion_init_boundary() {
        run(a_dsp_distortion_init, 0x003c_b528, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x10);
            args(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspClip16_Process`: no upstream stage, a faked one (positive result), or a real leaf
    /// answering 0 (nothing to clip); counts that are multiples of 16, not, zero and negative;
    /// inputs inside and beyond the 16-bit range, and raw random bit patterns (denormals,
    /// exponent 255).
    #[test]
    fn dsp_clip16_process_boundary() {
        store_v0!(t, a_dsp_clip16_process);
        run(t, 0x003c_a6a8, 360, &|c, r, seed| {
            let obj = DATA;
            let stage = DATA + 0x100;
            let input = DATA + 0x1000;
            let out = DATA + 0x2000;
            c.bus
                .write32(obj + DSP_UPSTREAM, if seed % 3 == 0 { 0 } else { stage });
            c.bus.write8(obj + DSP_CHANNEL, r.next_u32() as u8);
            c.bus
                .write32(stage, if seed % 3 == 2 { LEAF_ZERO } else { FAKE });
            let count = match seed % 8 {
                0 => 0,
                1 => 0xffff_fff0,
                2 => 5,
                3 => 20,
                _ => 16 * (1 + seed % 4),
            };
            for i in 0..80 {
                let v = match r.next_u32() % 5 {
                    0 => r.f32(100.0),
                    1 => r.f32(60000.0),
                    2 => r.edge_f32(),
                    3 => r.next_u32(),
                    _ => r.f32(1.0e9),
                };
                c.bus.write32(input + 4 * i, v);
            }
            fill(c, r, out, 0x40);
            args(c, &[obj, count, input, out]);
        });
    }

    /// `SND_DspResample_Process`: pass-through (step `0x10000`) and resampling steps from a
    /// quarter to twice the rate; started or not, 0..4 frame samples taken; no upstream stage, a
    /// faked one (a positive count, or -1: the input ended), or a real leaf answering 0; counts
    /// 16..128; samples in range, edge patterns and raw bits. The machine's registers are
    /// scrambled, `s0`..`s2` and `t7` included: the old body reads none of them before writing.
    #[test]
    fn dsp_resample_process_boundary() {
        store_v0!(t, a_dsp_resample_process);
        run(t, 0x003c_b540, 480, &|c, r, seed| {
            let obj = DATA;
            let stage = DATA + 0x100;
            let input = DATA + 0x1000;
            let out = DATA + 0x3000;
            let upstream = seed % 5;
            c.bus
                .write32(obj + DSP_UPSTREAM, if upstream == 0 { 0 } else { stage });
            c.bus.write8(obj + DSP_CHANNEL, r.next_u32() as u8);
            c.bus
                .write32(stage, if upstream == 1 { LEAF_ZERO } else { FAKE });
            if upstream == 2 {
                c.bus.write32(fakes::LOG_RESULTS, 0xffff_ffff);
            }
            let step = if seed % 3 == 0 {
                0x1_0000
            } else {
                0x4000 + r.next_u32() % 0x1_c000
            };
            c.bus.write32(obj + RS_STEP, step);
            c.bus.write32(obj + RS_POS, r.next_u32() & 0xffff);
            c.bus.write16(obj + RS_STARTED, ((seed / 3) & 1) as u16);
            c.bus.write16(obj + RS_TAKEN, ((seed / 6) % 5) as u16);
            let sample = |r: &mut Rng| match r.next_u32() % 6 {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(32768.0),
            };
            for i in 0..4 {
                let v = sample(r);
                c.bus.write32(obj + RS_FRAME + 4 * i, v);
            }
            for i in 0..0x400 {
                let v = sample(r);
                c.bus.write32(input + 4 * i, v);
            }
            for i in 0..0x100 {
                let v = sample(r);
                c.bus.write32(out + 4 * i, v);
            }
            let n = 16 * (1 + (seed / 30) % 8);
            args(c, &[obj, n, input + 0x40, out + 0x40]);
        });
    }

    /// `SND_DspResample_Process` in place, two blocks at half the rate from the fractions 0 and
    /// 0xffff: the second block reads samples the first one wrote. A denormal sample comes out as
    /// zero at fraction 0 too.
    #[test]
    fn dsp_resample_process_in_place_boundary() {
        const SAMPLES: [u32; 9] = [
            0x0000_0001,
            0x3f80_0000,
            0x8000_0000,
            0x7f7f_ffff,
            0xffff_ffff,
            0x0080_0000,
            0x807f_ffff,
            0xc700_0000,
            0x46ff_fe00,
        ];
        store_v0!(t, a_dsp_resample_process);
        run(t, 0x003c_b540, 2 * 9, &|c, _, seed| {
            let (obj, buffer) = (DATA, DATA + 0x1000);
            let sample = |i: u32| SAMPLES[(i + seed / 2) as usize % 9];
            c.bus.write32(obj + DSP_UPSTREAM, 0);
            c.bus.write32(obj + RS_STEP, 0x8000);
            c.bus.write32(obj + RS_POS, [0, 0xffff][seed as usize % 2]);
            c.bus.write16(obj + RS_STARTED, 1);
            c.bus.write16(obj + RS_TAKEN, 0);
            for i in 0..4 {
                c.bus.write32(obj + RS_FRAME + 4 * i, sample(i));
            }
            for i in 4..32 {
                c.bus.write32(buffer + 4 * i, sample(i));
            }
            c.bus.write32(buffer - 4, 0x1234_5678);
            c.bus.write32(buffer + 4 * 32, 0x1234_5678);
            args(c, &[obj, 32, buffer, buffer]);
        });
    }

    thread_local! {
        static HALTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn count_halt(_: &mut Cpu, _: u32, _: &str) {
        HALTS.with(|h| h.set(h.get() + 1));
    }

    /// `SND_DspResample_Process` with an output count the old block loop never finishes (0, not
    /// a multiple of 16, negative): the typed body halts once, before it writes an output.
    #[test]
    fn dsp_resample_process_halts_on_partial_block() {
        for n in [0u32, 8, 17, 0xffff_fff0] {
            let mut c = crate::difftest::fresh();
            fakes::machine(&mut c, n, 0x5e5a, 0);
            c.hooks.fatal = count_halt;
            let (obj, input, out) = (DATA, DATA + 0x1000, DATA + 0x3000);
            c.bus.write32(obj + DSP_UPSTREAM, 0);
            c.bus.write32(obj + RS_STEP, 0x8000);
            c.bus.write32(obj + RS_POS, 0);
            c.bus.write16(obj + RS_STARTED, 1);
            c.bus.write16(obj + RS_TAKEN, 0);
            c.bus.write32(out, 0x1234_5678);
            HALTS.with(|h| h.set(0));
            assert!(dsp_resample_process(&mut c, obj, n, input, out).is_err());
            assert_eq!(HALTS.with(|h| h.get()), 1, "n = {n:#x}");
            assert_eq!(c.bus.read32(out), 0x1234_5678, "n = {n:#x}");
        }
    }

    /// `SND_DspDistortion_Process`: the upstream stage as for the clip stage; clip levels random
    /// shorts (low above high included), gains random, counts 0..40 (not multiples of 4 too,
    /// negative), the output separate or the input itself (in place).
    #[test]
    fn dsp_distortion_process_boundary() {
        store_v0!(t, a_dsp_distortion_process);
        run(t, 0x003c_b328, 480, &|c, r, seed| {
            let k = DATA;
            let stage = DATA + 0x100;
            let src = DATA + 0x1000;
            let dst = if seed % 5 == 0 { src } else { DATA + 0x2000 };
            fill(c, r, k, 0x30);
            c.bus
                .write32(k + DSP_UPSTREAM, if seed % 3 == 0 { 0 } else { stage });
            c.bus.write8(k + DSP_CHANNEL, r.next_u32() as u8);
            c.bus
                .write32(stage, if seed % 3 == 2 { LEAF_ZERO } else { FAKE });
            let (hi, lo) = if seed % 7 == 0 {
                (r.next_u32() as u16, r.next_u32() as u16)
            } else {
                let h = r.next_u32() % 20000;
                (h as u16, (h + r.next_u32() % 20000).wrapping_neg() as u16)
            };
            c.bus.write16(k + DIST_B, hi);
            c.bus.write16(k + DIST_A, lo);
            c.bus.write16(k + DIST_C, r.next_u32() as u16);
            let count = match seed % 9 {
                0 => 0,
                1 => 0xffff_fffd,
                _ => r.next_u32() % 41,
            };
            fill(c, r, src, 0x30);
            fill(c, r, DATA + 0x2000, 0x30);
            args(c, &[k, count, src, dst]);
        });
    }

    /// `SND_DspDistortion_SetAmount`: amounts of both signs, zero, and the one whose ceiling is
    /// zero (the division by zero), over a table of random contents.
    #[test]
    fn dsp_distortion_set_amount_boundary() {
        run(
            a_dsp_distortion_set_amount,
            0x003c_b4a8,
            300,
            &|c, r, seed| {
                fill(c, r, DATA + 0x100, 0x30);
                let x = match seed % 6 {
                    0 => 0,
                    1 => 33554,
                    2 => (r.next_u32() % 40000).wrapping_neg(),
                    3 => r.next_u32(),
                    _ => r.next_u32() % 40000,
                };
                args(c, &[DATA + 0x100, x]);
            },
        );
    }

    /// `SND_DspResonator_Run`: a resonance in range (the polynomial path) on most seeds, out of
    /// range on the others (the copy path: bandwidth too large, frequency not positive, frequency
    /// too high, rate zero or negative); 0..8 samples (and a negative count); separate buffers or
    /// in place.
    #[test]
    fn dsp_resonator_run_boundary() {
        run(a_dsp_resonator_run, 0x003c_f300, 600, &|c, r, seed| {
            let s = DATA;
            let input = DATA + 0x100;
            let out = if seed % 4 == 0 { input } else { DATA + 0x200 };
            fill(c, r, s, 0x20);
            let rate = match seed % 9 {
                7 => 0,
                8 => (-4000i32) as u32,
                _ => 8000 + r.next_u32() % 40000,
            };
            c.bus.write32(s + 0x1c, rate);
            let half = (rate as i32 / 2).max(1) as f32;
            let (freq, bw) = match seed % 9 {
                0..=4 => ((half * 0.5).to_bits(), ((rate as f32) * 0.01).to_bits()),
                5 => ((-half).to_bits(), 1.0f32.to_bits()),
                6 => ((half * 2.0).to_bits(), 1.0f32.to_bits()),
                _ => (r.edge_f32(), r.edge_f32()),
            };
            c.bus.write32(s + 0x20, freq);
            c.bus
                .write32(s + 0x24, if seed % 10 == 9 { 0x4800_0000 } else { bw });
            for off in [0x28, 0x2c, 0x30, 0x38, 0x3c] {
                c.bus.write32(s + off, r.f32(2.0));
            }
            let n = match seed % 12 {
                0 => 0,
                1 => 0xffff_fffe,
                _ => 1 + r.next_u32() % 8,
            };
            for i in 0..10 {
                let v = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(1.0)
                };
                c.bus.write32(input + 4 * i, v);
            }
            fill(c, r, DATA + 0x200, 10);
            args(c, &[s, n, input, out]);
        });
    }

    /// `SND_MixAddRamp16`: ordinary and edge-case samples and gains, in separate buffers, in
    /// place, and with the destination one word above or below the source (overlaps that make
    /// the interleaved read order show).
    #[test]
    fn mix_add_ramp16_boundary() {
        run(a_mix_add_ramp16, 0x003c_7828, 500, &|c, r, seed| {
            let src = DATA;
            let dst = match seed % 5 {
                0 => DATA,
                1 => DATA + 4,
                2 => DATA - 4,
                _ => DATA + 0x100,
            };
            for i in 0..24u32 {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                };
                c.bus.write32(DATA - 8 + 4 * i, v);
                let w = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                };
                c.bus.write32(DATA + 0x100 + 4 * i, w);
            }
            args(c, &[src, dst]);
            c.f[12] = if seed % 7 == 0 {
                r.edge_f32()
            } else {
                r.f32(1.0)
            };
            c.f[13] = if seed % 7 == 1 {
                r.edge_f32()
            } else {
                r.f32(1.0)
            };
        });
    }

    /// `SND_MixDeclick16`: a ramp value and sixteen samples at both alignments of the buffer
    /// (edge-case float bits).
    #[test]
    fn mix_declick16_boundary() {
        run(a_mix_declick16, 0x003c_7600, 300, &|c, r, seed| {
            let ramp = DATA + 0x100;
            let out = DATA + 0x200 + 4 * (seed % 2);
            c.bus.write32(ramp, r.edge_f32());
            for i in 0..16 {
                c.bus.write32(out + 4 * i, r.edge_f32());
            }
            args(c, &[ramp, out]);
        });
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

    /// `n` float words at `addr`: ordinary values, edge cases too when `edge`.
    fn fill_f(c: &mut Cpu, r: &mut Rng, addr: u32, n: u32, edge: bool) {
        for i in 0..n {
            let v = if edge && r.next_u32() % 6 == 0 {
                r.edge_f32()
            } else {
                r.f32(4.0)
            };
            c.bus.write32(addr + 4 * i, v);
        }
    }

    /// A stretch ratio on both sides of 1.0, exactly 1.0, or an edge case.
    fn ratio_bits(r: &mut Rng, seed: u32) -> u32 {
        match seed % 7 {
            1 => 0x3f80_0000,
            2 => r.edge_f32(),
            _ => (0.4 + (r.next_u32() % 1700) as f32 / 1000.0).to_bits(),
        }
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

    /// `SND_DspRemove`: the node is the head, in the middle, the last, not in the list, or the
    /// list is one node.
    #[test]
    fn dsp_remove_boundary() {
        run(a_dsp_remove, 0x003c_8fb0, 400, &|c, r, seed| {
            let head = DATA;
            let k = 1 + r.next_u32() % 5;
            let node_at = |i: u32| DATA + 0x100 + 0x40 * i;
            for i in 0..k {
                fill(c, r, node_at(i), 0x10);
                let next = if i + 1 < k { node_at(i + 1) } else { 0 };
                c.bus.write32(node_at(i) + NODE_NEXT, next);
            }
            c.bus.write32(head, node_at(0));
            let node = match seed % 7 {
                0 => node_at(0),
                1 => node_at(k - 1),
                2 => DATA + 0x600,
                _ => node_at(r.next_u32() % k),
            };
            fill(c, r, DATA + 0x600, 0x10);
            args0(c, &[head, node]);
        });
    }

    /// `SND_DspNode_CallFree`: no callback, a faked one, a real leaf.
    #[test]
    fn dsp_node_call_free_boundary() {
        store_v0!(t, a_dsp_node_call_free);
        run(t, 0x003c_9010, 60, &|c, r, seed| {
            let node = DATA + 0x100;
            fill(c, r, node, 0x10);
            c.bus.write32(
                node + NODE_RESTORE,
                match seed % 3 {
                    0 => 0,
                    1 => FAKE,
                    _ => LEAF_ZERO,
                },
            );
            args0(c, &[node]);
        });
    }

    /// `SND_DspNode_DestroyTree`: a tree of up to six nodes (children always at higher
    /// positions, some shared), the children absent, clean or not, callbacks absent, faked or a
    /// real leaf.
    #[test]
    fn dsp_node_destroy_tree_boundary() {
        store_v0!(t, a_dsp_node_destroy_tree);
        run(t, 0x003c_9040, 500, &|c, r, _seed| {
            let node_at = |i: u32| DATA + 0x100 + 0x40 * i;
            for i in 0..6u32 {
                let n = node_at(i);
                fill(c, r, n, 0x10);
                let restore = match r.next_u32() % 3 {
                    0 => 0,
                    1 => FAKE,
                    _ => LEAF_ZERO,
                };
                c.bus.write32(n + NODE_RESTORE, restore);
                for off in [NODE_NEXT, NODE_NEXT2] {
                    let child = if i < 5 && r.next_u32() % 3 != 0 {
                        node_at(i + 1 + r.next_u32() % (5 - i))
                    } else {
                        0
                    };
                    c.bus.write32(n + off, child);
                }
                c.bus.write8(n + NODE_CLEAN, (r.next_u32() % 3 == 0) as u8);
            }
            args0(c, &[node_at(0)]);
        });
    }

    /// `SND_DspNode_Connect`: every slot pair (valid and not), the inputs free or taken.
    #[test]
    fn dsp_node_connect_boundary() {
        store_v0!(t, a_dsp_node_connect);
        run(t, 0x003c_90c0, 400, &|c, r, seed| {
            let (source, dest) = (DATA + 0x100, DATA + 0x200);
            fill(c, r, source, 0x10);
            fill(c, r, dest, 0x10);
            for off in [NODE_NEXT, NODE_NEXT2] {
                let v = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                c.bus.write32(dest + off, v);
            }
            let slots = [0, 1, 2, 3, 0xffff_ffff];
            let (out_slot, in_slot) = if seed % 2 == 0 {
                (1 + (seed / 2) % 2, 1 + (seed / 4) % 2)
            } else {
                (pick(r, &slots), pick(r, &slots))
            };
            args0(c, &[source, dest, out_slot, in_slot]);
        });
    }

    /// Fill a DSP stage object: the upstream stage (none, a faked one, a real leaf answering 0)
    /// and the channel byte; floats in the words from `+0x1c`.
    fn stage_obj(c: &mut Cpu, r: &mut Rng, seed: u32, obj: u32) {
        let stage = DATA + 0x100;
        fill(c, r, obj, 0x40);
        c.bus
            .write32(obj + DSP_UPSTREAM, if seed % 3 == 0 { 0 } else { stage });
        c.bus.write8(obj + DSP_CHANNEL, r.next_u32() as u8);
        c.bus
            .write32(stage, if seed % 3 == 2 { LEAF_ZERO } else { FAKE });
    }

    /// `SND_DspLowpass_Process`: the upstream stage as for the clip stage (the buffers swapped);
    /// counts 0, negative and 1..8; the output separate or the input itself; state floats ordinary
    /// and edge cases.
    #[test]
    fn dsp_lowpass_process_boundary() {
        store_v0!(t, a_dsp_lowpass_process);
        run(t, 0x003c_a7b8, 540, &|c, r, seed| {
            let obj = DATA;
            stage_obj(c, r, seed, obj);
            fill_f(c, r, obj + LP_STATE, 3, seed % 4 == 0);
            let input = DATA + 0x1000;
            let out = if seed % 4 == 1 { input } else { DATA + 0x2000 };
            fill_f(c, r, input, 12, seed % 5 == 0);
            fill(c, r, DATA + 0x2000, 12);
            let n = match seed % 9 {
                0 => 0,
                1 => 0xffff_fffd,
                _ => 1 + r.next_u32() % 8,
            };
            args0(c, &[obj, n, input, out]);
        });
    }

    /// `SND_DspLowpass_Init`.
    #[test]
    fn dsp_lowpass_init_boundary() {
        store_v0!(t, a_dsp_lowpass_init);
        run(t, 0x003c_a870, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspLowpass_SetParams`: parameters of both signs, zero (the division by zero), large.
    #[test]
    fn dsp_lowpass_set_params_boundary() {
        run(a_dsp_lowpass_set_params, 0x003c_a8a0, 400, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            let vals = [0, 1, 0xffff_ffff, 100, 48000, 44100, 256, 0x8000_0000];
            for i in 0..3 {
                let v = if r.next_u32() % 3 == 0 {
                    r.next_u32()
                } else {
                    pick(r, &vals)
                };
                c.bus.write32(DATA + 0x200 + 4 * i, v);
            }
            args0(c, &[DATA + 0x100, DATA + 0x200]);
        });
    }

    /// `SND_DspFirHighpass_Process`: no upstream (the count is `n`, any sign), a faked one
    /// (positive result), a real leaf answering 0; `SND_FirProcess` is a gated fake.
    #[test]
    fn dsp_fir_highpass_process_boundary() {
        store_v0!(t, a_dsp_fir_highpass_process);
        run2(t, 0x003c_a900, 300, &|c, r, seed| {
            let obj = DATA;
            stage_obj(c, r, seed, obj);
            let n = match seed % 5 {
                0 => 0,
                1 => 0xffff_fff0,
                _ => 1 + r.next_u32() % 64,
            };
            args0(c, &[obj, n, DATA + 0x1000, DATA + 0x2000]);
        });
    }

    /// `SND_DspFirHighpass_Init` (`SND_FirReset` is a gated fake).
    #[test]
    fn dsp_fir_highpass_init_boundary() {
        store_v0!(t, a_dsp_fir_highpass_init);
        run2(t, 0x003c_a990, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspFirHighpass_SetCutoff` (`SND_FirDesign` is a gated fake): parameters of both
    /// signs and the ones whose divisor shifts to zero.
    #[test]
    fn dsp_fir_highpass_set_cutoff_boundary() {
        run2(
            a_dsp_fir_highpass_set_cutoff,
            0x003c_a9d8,
            300,
            &|c, r, seed| {
                fill(c, r, DATA + 0x100, 0x60);
                let p0 = match seed % 4 {
                    0 => 0,
                    1 => r.next_u32(),
                    _ => (r.next_u32() % 100) << 8,
                };
                let p1 = match seed % 5 {
                    0 => 0xff,
                    1 => r.next_u32(),
                    _ => (1 + r.next_u32() % 100) << 8,
                };
                c.bus.write32(DATA + 0x200, p0);
                c.bus.write32(DATA + 0x204, p1);
                args0(c, &[DATA + 0x100, DATA + 0x200]);
            },
        );
    }

    /// `SND_DspStretch_Crossfade`: windows of 0..12 samples, shifts of both signs and beyond the
    /// window, separate buffers and the output over the current or the next window.
    #[test]
    fn stretch_crossfade_boundary() {
        run(a_stretch_crossfade, 0x003c_aa28, 700, &|c, r, seed| {
            let (cur, next) = (DATA + 0x400, DATA + 0x800);
            let out = match seed % 5 {
                0 => cur,
                1 => next,
                _ => DATA + 0xc00,
            };
            fill_f(c, r, DATA + 0x300, 0x340, seed % 3 == 0);
            let n = r.next_u32() % 13;
            let k = (r.next_u32() % 29) as i32 - 14;
            args0(c, &[cur, next, out, n, k as u32]);
        });
    }

    /// `SND_DspStretch_ChooseSplice`: ratios below, at and above 1 (and edge cases), errors of
    /// both signs, window sizes of both signs and zero, side-band bytes 0..255. Reaches both
    /// directions with the window kept and with the action taken, both signs of each error.
    #[test]
    fn stretch_choose_splice_boundary() {
        store_v0!(t, a_stretch_choose_splice);
        run(t, 0x003c_ab28, 900, &|c, r, seed| {
            let n = match seed % 9 {
                0 => 0,
                1 => 1,
                2 => 0xffff_fffd,
                3 => 1 + r.next_u32() % 2000,
                _ => 1 + r.next_u32() % 100,
            };
            let span = (n as i32).unsigned_abs().min(3000) as f32 + 1.0;
            let err = match seed % 4 {
                0 => r.f32(span * 2.0),
                1 => r.edge_f32(),
                _ => r.f32(50.0),
            };
            c.bus.write32(DATA, DATA + 0x100);
            c.bus.write32(DATA + 0x10, err);
            fill(c, r, DATA + 0x100, 8);
            c.f[12] = ratio_bits(r, seed);
            args0(c, &[n, DATA, DATA + 0x10]);
        });
    }

    /// The state of a time stretcher at `this` (window `ws`, the input and output buffers
    /// filled, the side-band pointer at `DATA + 0x3800` with bytes below `byte_range`).
    fn stretch_state(c: &mut Cpu, r: &mut Rng, seed: u32, this: u32, ws: u32, byte_range: u32) {
        fill(c, r, this, 0x20);
        c.bus.write32(this + TS_SIDEBAND, DATA + 0x3800);
        c.bus.write32(this + TS_RATIO, ratio_bits(r, seed));
        c.bus.write32(this + TS_ERROR, r.f32(3.0));
        c.bus.write32(this + TS_WINDOW, ws);
        fill_f(c, r, this + TS_INPUT, 12, false);
        fill_f(c, r, this + TS_OUTPUT, 24, false);
        for i in 0..64 {
            c.bus
                .write8(DATA + 0x3800 + i, (r.next_u32() % byte_range) as u8);
        }
    }

    /// `SND_DspStretch_Splice`: the pending input present or not (and negative), shift 0, positive
    /// and negative (never beyond the window, so the copy lengths stay sane), windows of 1..6.
    #[test]
    fn stretch_splice_boundary() {
        run(a_stretch_splice, 0x003c_ac88, 600, &|c, r, seed| {
            let this = DATA + 0x800;
            let ws = 1 + r.next_u32() % 6;
            stretch_state(c, r, seed, this, ws, 256);
            c.bus.write32(this + TS_FRAMES_LEFT, r.next_u32() % 40);
            c.bus.write32(
                this + TS_INPUT_SAMPLES,
                match seed % 8 {
                    0 | 1 | 2 | 3 => 0,
                    7 => 0xffff_ffff,
                    _ => ws,
                },
            );
            let cursor_p = DATA + 0x20;
            let buf = DATA + 0x3000;
            c.bus.write32(cursor_p, buf);
            fill_f(c, r, DATA + 0x2f00, 0x100, false);
            let shift = match seed % 5 {
                0 => 0,
                1 | 2 => 1 + r.next_u32() % (ws + 2),
                _ => (1 + r.next_u32() % ws).wrapping_neg(),
            };
            args0(c, &[this, cursor_p, shift]);
        });
    }

    /// `SND_DspStretch_Drain`: fewer ready frames than wanted, more, none; any read index.
    /// (A negative count would copy a huge block on the console: not covered.)
    #[test]
    fn stretch_drain_boundary() {
        store_v0!(t, a_stretch_drain);
        run(t, 0x003c_adf0, 300, &|c, r, seed| {
            let this = DATA + 0x800;
            stretch_state(c, r, seed, this, 3, 256);
            c.bus.write32(this + TS_OUTPUT_SAMPLES, r.next_u32() % 8);
            c.bus.write32(this + TS_OUTPUT_START, r.next_u32() % 5);
            let (want_p, out_p) = (DATA + 0x20, DATA + 0x24);
            c.bus.write32(want_p, r.next_u32() % 9);
            c.bus.write32(out_p, DATA + 0x3000);
            fill(c, r, DATA + 0x3000, 16);
            args0(c, &[this, want_p, out_p]);
        });
    }

    /// `SND_DspStretch_CalcInput`: ready frames above and below the request, windows of 1..5,
    /// little and plenty of input, side-band bytes 0..255 (large delays), both ratio sides. The
    /// real `ChooseSplice` runs on both sides.
    #[test]
    fn stretch_calc_input_boundary() {
        store_v0!(t, a_stretch_calc_input);
        run(t, 0x003c_aea0, 900, &|c, r, seed| {
            let this = DATA + 0x800;
            let ws = 1 + r.next_u32() % 5;
            stretch_state(c, r, seed, this, ws, 256);
            c.bus.write32(this + TS_OUTPUT_SAMPLES, r.next_u32() % 6);
            c.bus.write32(this + TS_FRAMES_LEFT, r.next_u32() % 30);
            c.bus.write32(this + TS_INPUT_SAMPLES, r.next_u32() % 12);
            args0(c, &[this, r.next_u32() % 24]);
        });
    }

    /// `SND_DspStretch_Run`: ready frames only, whole windows with and without a splice (the
    /// side-band bytes keep every delay within the window, so no copy is huge), the pending
    /// window kept back after a positive shift, the rest copied from the input; the real
    /// `Drain`, `ChooseSplice`, `Splice`, `Crossfade` and `Util_MemCpy` run on both sides.
    #[test]
    fn stretch_run_boundary() {
        store_v0!(t, a_stretch_run);
        run(t, 0x003c_afd0, 900, &|c, r, seed| {
            let this = DATA + 0x800;
            let ws = 2 + r.next_u32() % 4;
            stretch_state(c, r, seed, this, ws, ws / 2 + 1);
            c.bus.write32(this + TS_FRAMES_LEFT, r.next_u32() % 20);
            c.bus
                .write32(this + TS_INPUT_SAMPLES, if seed % 3 == 0 { ws } else { 0 });
            c.bus.write32(this + TS_OUTPUT_SAMPLES, r.next_u32() % 4);
            c.bus.write32(this + TS_OUTPUT_START, r.next_u32() % 3);
            let (buf, dst) = (DATA + 0x3000, DATA + 0x4000);
            fill_f(c, r, buf, 64, false);
            fill(c, r, dst, 64);
            let cnt = match seed % 6 {
                0 => 0,
                _ => r.next_u32() % 10,
            };
            args0(c, &[this, cnt, buf, dst]);
        });
    }

    /// `SND_DspStretch_SetRatio`: multipliers below, at and above the clamps (0.5 and 2.0), zero,
    /// negative, huge; the soft-double calls run for real on both sides.
    #[test]
    fn stretch_set_ratio_boundary() {
        run(a_stretch_set_ratio, 0x003c_b110, 360, &|c, r, seed| {
            let this = DATA + 0x800;
            fill(c, r, this, 0x20);
            let mult = match seed % 12 {
                0 => 0,
                1 => 2048,
                2 => 2047,
                3 => 2049,
                4 => 8192,
                5 => 8191,
                6 => 8193,
                7 => 0xffff_fffb,
                8 => 4096,
                9 => 100000,
                10 => r.next_u32() % 20000,
                _ => r.next_u32(),
            };
            // The soft-double callees read stack words they never wrote; the old body's
            // frame puts them 0x20 lower, so both sides see zeros there.
            let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
            for a in (sp - 0x400..sp).step_by(4) {
                c.bus.write32(a, 0);
            }
            args0(c, &[this, mult]);
        });
    }

    // --- List 3 (`list-n5-snd_dsp-3`). The callees with scripted or hashed answers (the stretcher's
    // `CalcInput`, `Run` and the stream byte count, the voice lookups, the sound heap, the
    // resonator run) are gated fakes; `SND_FirProcess`, `SND_FirReset` and `SND_FirDesign` are the
    // list 2 gated fakes for the stage tests. `SND_FirDesign`/`FirProcess` run against the real
    // `SND_Sinf`, `SND_Cosf`, `SND_Sqrt1pSeries`, `memset` and `SND_ReadBigEndian` on both sides.
    // Block loops get counts that are multiples of 16 (the old loops never end on others).

    /// The words of the gate block that script a fake's result: `MAGIC` at `GATE + off` and the
    /// result at `GATE + off + 4` (a fake without a script word answers with its hash).
    const SC_CALC: u32 = 0x10;
    const SC_AVAIL: u32 = 0x18;
    const SC_RUN: u32 = 0x20;
    const SC_NONE: u32 = 0x38;

    macro_rules! script_fakes {
        ($($name:ident $prev:ident $addr:literal $shard:ident $slot:ident $gen:ident $script:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fakes::fake_call(c, $addr);
                    if c.bus.read32(GATE + $script) == MAGIC {
                        let v = c.bus.read32(GATE + $script + 4);
                        c.g[V0][0] = sx(v);
                    }
                }
            )*
            fn install_script() {
                $(
                    hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name);
                )*
            }
        };
    }

    script_fakes! {
        fake_calc_input PREV_CALC_INPUT 0x003c_aea0 s14 OVERRIDE_003CAEA0 f_003caea0__generated SC_CALC;
        fake_stretch_run PREV_STRETCH_RUN 0x003c_afd0 s14 OVERRIDE_003CAFD0 f_003cafd0__generated SC_RUN;
        fake_buffered PREV_BUFFERED 0x003c_6c98 s13 OVERRIDE_003C6C98 f_003c6c98__generated SC_AVAIL;
        fake_master PREV_MASTER 0x003c_e0e0 s14 OVERRIDE_003CE0E0 f_003ce0e0__generated SC_NONE;
        fake_find PREV_FIND 0x003c_e378 s14 OVERRIDE_003CE378 f_003ce378__generated SC_NONE;
        fake_mem_alloc PREV_MEM_ALLOC 0x003b_5c60 s13 OVERRIDE_003B5C60 f_003b5c60__generated SC_NONE;
        fake_mem_free PREV_MEM_FREE 0x003b_5e98 s13 OVERRIDE_003B5E98 f_003b5e98__generated SC_NONE;
        fake_reson_run PREV_RESON_RUN 0x003c_f300 s14 OVERRIDE_003CF300 f_003cf300__generated SC_NONE;
    }

    /// As [`run2`], with the scripted fakes installed.
    fn run3(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        install_script();
        run2(typed, entry, seeds, fix);
    }

    /// Script the result of the fake at `off`.
    fn script(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(GATE + off, MAGIC);
        c.bus.write32(GATE + off + 4, v);
    }

    /// `SND_DspStretch_Process`: handles negative (no stream check) and non-negative, the needed
    /// input zero, negative and positive, the buffered bytes below, at and above it (below ends
    /// with 0), the upstream stage absent of results (a real leaf answering 0: ends with 0) or
    /// positive, `Run` producing none, some, all and more than asked for (the rest is zeroed by
    /// the real `memset`). `CalcInput`, `Run` and the byte count are scripted fakes.
    #[test]
    fn dsp_stretch_process_boundary() {
        store_v0!(t, a_dsp_stretch_process);
        run3(t, 0x003c_b1a8, 900, &|c, r, seed| {
            let this = DATA + 0x800;
            let stage = DATA + 0x100;
            fill(c, r, this, 0x20);
            c.bus.write32(this + DSP_UPSTREAM, stage);
            c.bus
                .write32(stage, if seed % 5 == 2 { LEAF_ZERO } else { FAKE });
            let handle = if seed % 3 == 0 {
                0xffff_ffff
            } else {
                r.next_u32() % 8
            };
            c.bus.write32(this + TS_PACKET_HANDLE, handle);
            let n = 1 + r.next_u32() % 16;
            let need = match seed % 7 {
                0 => 0,
                1 => 0xffff_fff0,
                _ => 1 + r.next_u32() % 20,
            };
            let have = match (seed / 3) % 4 {
                0 => need.wrapping_sub(1),
                1 => need,
                2 => need.wrapping_add(7),
                _ => 0,
            };
            let got = match (seed / 5) % 4 {
                0 => 0,
                1 => n - 1,
                2 => n,
                _ => n + 2,
            };
            script(c, SC_CALC, need);
            script(c, SC_AVAIL, have);
            script(c, SC_RUN, got);
            let (buf, dst) = (DATA + 0x3000, DATA + 0x4000);
            fill(c, r, buf, 0x40);
            fill(c, r, dst, 0x40);
            args0(c, &[this, n, buf, dst]);
        });
    }

    /// `SND_DspStretch_Init`: a negative voice (handle -1) and voices 0..7 (the lookups are
    /// gated fakes); header bytes random (the window `byte * 2`, the real big-endian reader).
    #[test]
    fn dsp_stretch_init_boundary() {
        store_v0!(t, a_dsp_stretch_init);
        run3(t, 0x003c_b280, 300, &|c, r, seed| {
            let this = DATA + 0x800;
            let header = DATA + 0x300;
            fill(c, r, this, 0x20);
            fill(c, r, header, 0x10);
            let voice = if seed % 3 == 0 {
                0xffff_fffe
            } else {
                r.next_u32() % 8
            };
            args0(c, &[this, header, voice]);
        });
    }

    /// A FIR state at `state` with random words and random cutoffs (-0.25 to 1.75).
    fn fir_state(c: &mut Cpu, r: &mut Rng, state: u32) {
        fill(c, r, state, 0x40);
        let cut = |r: &mut Rng| (r.next_u32() % 2000) as f32 / 1000.0 - 0.25;
        let (low, high) = (cut(r), cut(r));
        c.bus.write32(state + FIRS_CUT_LOW, low.to_bits());
        c.bus.write32(state + FIRS_CUT_HIGH, high.to_bits());
    }

    /// `SND_FirDesign`: types 2, 3 and 4 and others (1, 5, 0: nothing but the flag and the
    /// normalisation), cutoffs from -0.25 to 1.75 (the low one clamps to 0.8 for types 3 and 4
    /// above it); the real sine and cosine run on both sides.
    #[test]
    fn fir_design_boundary() {
        run(a_fir_design, 0x003c_e7c0, 600, &|c, r, seed| {
            let state = DATA + 0x1000;
            fir_state(c, r, state);
            let kind = [2, 3, 4, 2, 3, 4, 1, 5, 0][seed as usize % 9];
            args0(c, &[state, kind]);
        });
    }

    /// `SND_FirReset`.
    #[test]
    fn fir_reset_boundary() {
        run(a_fir_reset, 0x003c_eb90, 40, &|c, r, _| {
            fill(c, r, DATA + 0x1000, 0x60);
            args0(c, &[DATA + 0x1000]);
        });
    }

    /// `SND_FirProcess`: the coefficients changed (flag set, also as 0xff) or not (a random matrix
    /// is used as it is), one to three passes, the output separate or the input itself, ordinary
    /// floats and edge cases (denormals, exponent 255) in the matrix, history and input.
    #[test]
    fn fir_process_boundary() {
        run(a_fir_process, 0x003c_ebe8, 500, &|c, r, seed| {
            let state = DATA + 0x1000;
            fill(c, r, state, 0x40);
            let edge = seed % 4 == 0;
            fill_f(c, r, state, 48, edge);
            fill_f(c, r, state + FIRS_HISTORY, 8, edge);
            fill_f(c, r, state + FIRS_COEF, 5, edge);
            let dirty = match seed % 3 {
                0 => 0,
                1 => 1,
                _ => 0xff,
            };
            c.bus.write8(state + FIRS_DIRTY, dirty);
            let input = DATA + 0x3000;
            fill_f(c, r, input, 48, edge);
            let out = if seed % 5 == 1 { input } else { DATA + 0x4000 };
            fill(c, r, DATA + 0x4000, 0x40);
            let n = 16 * (1 + seed % 3);
            args0(c, &[state, n, input, out]);
        });
    }

    /// `SND_DspFirLowpass_Process`: no upstream stage, a faked one (positive result: the count
    /// stays `n`), a real leaf answering 0; counts 0, negative and 1..64 (`SND_FirProcess` is a
    /// gated fake).
    #[test]
    fn dsp_fir_lowpass_process_boundary() {
        store_v0!(t, a_dsp_fir_lowpass_process);
        run2(t, 0x003c_ee08, 300, &|c, r, seed| {
            let obj = DATA;
            stage_obj(c, r, seed, obj);
            let n = match seed % 5 {
                0 => 0,
                1 => 0xffff_fff0,
                _ => 1 + r.next_u32() % 64,
            };
            args0(c, &[obj, n, DATA + 0x1000, DATA + 0x2000]);
        });
    }

    /// `SND_DspFirLowpass_Init` (`SND_FirReset` is a gated fake).
    #[test]
    fn dsp_fir_lowpass_init_boundary() {
        store_v0!(t, a_dsp_fir_lowpass_init);
        run2(t, 0x003c_ee88, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspFirLowpass_SetCutoff` (`SND_FirDesign` is a gated fake): parameters of both signs
    /// and the ones whose divisor shifts to zero.
    #[test]
    fn dsp_fir_lowpass_set_cutoff_boundary() {
        run2(
            a_dsp_fir_lowpass_set_cutoff,
            0x003c_eed0,
            300,
            &|c, r, seed| {
                fill(c, r, DATA + 0x100, 0x60);
                let p0 = match seed % 4 {
                    0 => 0,
                    1 => r.next_u32(),
                    _ => (r.next_u32() % 100) << 8,
                };
                let p1 = match seed % 5 {
                    0 => 0xff,
                    1 => r.next_u32(),
                    _ => (1 + r.next_u32() % 100) << 8,
                };
                c.bus.write32(DATA + 0x200, p0);
                c.bus.write32(DATA + 0x204, p1);
                args0(c, &[DATA + 0x100, DATA + 0x200]);
            },
        );
    }

    /// `SND_DspFirBandpass_Process`: as the high-pass stage (no upstream, a faked one, a real
    /// leaf answering 0).
    #[test]
    fn dsp_fir_bandpass_process_boundary() {
        store_v0!(t, a_dsp_fir_bandpass_process);
        run2(t, 0x003c_ef20, 300, &|c, r, seed| {
            let obj = DATA;
            stage_obj(c, r, seed, obj);
            let n = match seed % 5 {
                0 => 0,
                1 => 0xffff_fff0,
                _ => 1 + r.next_u32() % 64,
            };
            args0(c, &[obj, n, DATA + 0x1000, DATA + 0x2000]);
        });
    }

    /// `SND_DspFirBandpass_Init` (`SND_FirReset` is a gated fake).
    #[test]
    fn dsp_fir_bandpass_init_boundary() {
        store_v0!(t, a_dsp_fir_bandpass_init);
        run2(t, 0x003c_efb0, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspFirBandpass_SetRange` (`SND_FirDesign` is a gated fake; its `a2`, `a3` are the
    /// shifted parameters): parameters of both signs, and a zero divisor.
    #[test]
    fn dsp_fir_bandpass_set_range_boundary() {
        run2(
            a_dsp_fir_bandpass_set_range,
            0x003c_eff8,
            300,
            &|c, r, seed| {
                fill(c, r, DATA + 0x100, 0x60);
                let edge = [0, 1, 0xffff_ffff, 0x80, 0xff, 0x7fff_ffff, 0x8000_0000];
                for i in 0..3u32 {
                    let v = match (seed + i) % 4 {
                        0 => pick(r, &edge),
                        1 => r.next_u32(),
                        _ => (1 + r.next_u32() % 200) << 8,
                    };
                    c.bus.write32(DATA + 0x200 + 4 * i, v);
                }
                if seed % 6 == 0 {
                    c.bus.write32(DATA + 0x208, 0xff);
                }
                args0(c, &[DATA + 0x100, DATA + 0x200]);
            },
        );
    }

    /// A gain stage fixture: the stage object, the gain (ordinary or edge), 64 input floats and an
    /// output buffer that is separate or the input itself.
    fn gain_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let obj = DATA;
        stage_obj(c, r, seed, obj);
        fill_f(c, r, obj + GAIN_VALUE, 1, seed % 4 == 0);
        let input = DATA + 0x1000;
        fill_f(c, r, input, 48, seed % 5 == 0);
        let out = if seed % 4 == 1 { input } else { DATA + 0x2000 };
        fill(c, r, DATA + 0x2000, 0x40);
        let n = 16 * (1 + seed % 3);
        args0(c, &[obj, n, input, out]);
    }

    /// `SND_DspGain_Process`: no upstream stage, a faked one, a real leaf answering 0; one to three
    /// passes; the output separate or the input itself; ordinary and edge gains and samples.
    #[test]
    fn dsp_gain_process_boundary() {
        store_v0!(t, a_dsp_gain_process);
        run(t, 0x003c_f060, 400, &|c, r, seed| gain_fixture(c, r, seed));
    }

    /// `SND_DspGain_Init`.
    #[test]
    fn dsp_gain_init_boundary() {
        store_v0!(t, a_dsp_gain_init);
        run(t, 0x003c_f128, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspGain_SetGain`: any parameter word, as an integer.
    #[test]
    fn dsp_gain_set_gain_boundary() {
        run(a_dsp_gain_set_gain, 0x003c_f158, 200, &|c, r, seed| {
            fill(c, r, DATA + 0x100, 0x20);
            let v = match seed % 5 {
                0 => 0,
                1 => 256,
                2 => 0xffff_ff00,
                _ => r.next_u32(),
            };
            c.bus.write32(DATA + 0x200, v);
            args0(c, &[DATA + 0x100, DATA + 0x200]);
        });
    }

    /// `SND_DspSum_Process`: the buffer large enough or smaller (freed first when it exists, then
    /// reallocated: gated fakes); the first stage a faked one or a real leaf answering 0, the
    /// second likewise; one to three passes (with a regrown buffer the fake block is read as it
    /// is).
    #[test]
    fn dsp_sum_process_boundary() {
        store_v0!(t, a_dsp_sum_process);
        run3(t, 0x003c_f178, 900, &|c, r, seed| {
            let node = DATA + 0x100;
            let (one, two, temp) = (DATA + 0x300, DATA + 0x340, DATA + 0x5000);
            fill(c, r, node, 0x20);
            c.bus
                .write32(one, if seed % 5 == 3 { LEAF_ZERO } else { FAKE });
            c.bus
                .write32(two, if seed % 7 == 4 { LEAF_ZERO } else { FAKE });
            c.bus.write32(node + NODE_NEXT, one);
            c.bus.write32(node + NODE_NEXT2, two);
            let n = 16 * (1 + seed % 3);
            let regrow = seed % 3 != 1;
            c.bus
                .write32(node + SUM_BUFFER_FRAMES, if regrow { n - 1 } else { n + 5 });
            c.bus.write32(
                node + SUM_BUFFER,
                if regrow && seed % 4 == 0 { 0 } else { temp },
            );
            fill_f(c, r, temp, 48, seed % 6 == 0);
            fill_f(c, r, DATA + 0x2000, 48, seed % 6 == 0);
            args0(c, &[node, n, DATA + 0x1000, DATA + 0x2000]);
        });
    }

    /// `SND_DspSum_Free`: a buffer or none (`SND_MemFree` is a gated fake).
    #[test]
    fn dsp_sum_free_boundary() {
        run3(a_dsp_sum_free, 0x003c_f298, 40, &|c, r, seed| {
            fill(c, r, DATA + 0x100, 0x20);
            if seed % 2 == 0 {
                c.bus.write32(DATA + 0x100 + SUM_BUFFER, 0);
            }
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspSum_Init`.
    #[test]
    fn dsp_sum_init_boundary() {
        store_v0!(t, a_dsp_sum_init);
        run(t, 0x003c_f2c0, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspResonator_Process`: no upstream stage (the count is `n`, any sign), a faked one
    /// (positive result is the count), a real leaf answering 0; `SND_DspResonator_Run` is a gated
    /// fake.
    #[test]
    fn dsp_resonator_process_boundary() {
        store_v0!(t, a_dsp_resonator_process);
        run3(t, 0x003c_f408, 300, &|c, r, seed| {
            let obj = DATA;
            stage_obj(c, r, seed, obj);
            let n = match seed % 5 {
                0 => 0,
                1 => 0xffff_fff0,
                _ => 1 + r.next_u32() % 64,
            };
            args0(c, &[obj, n, DATA + 0x1000, DATA + 0x2000]);
        });
    }

    /// `SND_DspResonator_Init`.
    #[test]
    fn dsp_resonator_init_boundary() {
        store_v0!(t, a_dsp_resonator_init);
        run(t, 0x003c_f498, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspResonator_SetParams`: frequencies, rates, bandwidths and gains of both signs and
    /// zero, rates never below 100 (a smaller one divides to a value the sound cosine cannot
    /// reduce); the real `SND_Cosf` and `SND_Sqrt1pSeries` run on both sides.
    #[test]
    fn dsp_resonator_set_params_boundary() {
        run(
            a_dsp_resonator_set_params,
            0x003c_f4d0,
            500,
            &|c, r, seed| {
                fill(c, r, DATA + 0x100, 0x20);
                let freq = match seed % 6 {
                    0 => 0,
                    1 => (r.next_u32() % 40000).wrapping_neg(),
                    _ => 1 + r.next_u32() % 20000,
                };
                let rate = 100 + r.next_u32() % 48000;
                let bandwidth = match seed % 5 {
                    0 => 0,
                    1 => (r.next_u32() % 5000).wrapping_neg(),
                    _ => r.next_u32() % 5000,
                };
                let gain = match seed % 4 {
                    0 => 0,
                    1 => 256,
                    2 => r.next_u32() % 100000,
                    _ => r.next_u32().wrapping_neg() % 5000,
                };
                let p = DATA + 0x200;
                c.bus.write32(p, freq << 8);
                c.bus.write32(p + 4, rate << 8);
                c.bus.write32(p + 8, bandwidth << 8);
                c.bus.write32(p + 0xc, gain);
                args0(c, &[DATA + 0x100, p]);
            },
        );
    }

    // --- List 4 (`list-n5-snd_dsp-4`). Same fakes as list 3 (`SND_MemAlloc`/`SND_MemFree`
    // gated; the upstream stage a harness fake or a real leaf answering 0); `Util_MemCpy`,
    // `memset`, `SND_CalcPrimeDelay`, `SND_Cosf` and the like run for real on both sides.

    /// `SND_DspBlockDelay_Process`: `half` set or clear (set clears it and sets `pending`),
    /// `pending` set or clear (clear copies the input out and sets `half`; set runs the upstream
    /// stage, a harness fake answering a positive number or a real leaf answering 0, which ends
    /// the call, then two copies and clears `pending`); the buffer big enough or too small (freed
    /// first when it exists, then reallocated); counts 0, 5 and multiples of 16.
    #[test]
    fn dsp_block_delay_process_boundary() {
        store_v0!(t, a_dsp_block_delay_process);
        run3(t, 0x003c_f5d0, 900, &|c, r, seed| {
            let node = DATA + 0x100;
            let stage = DATA + 0x300;
            fill(c, r, node, 0x20);
            c.bus.write16(node + BD_STATE, (seed % 2) as u16 * 3);
            c.bus
                .write16(node + BD_PENDING, ((seed / 2) % 3 != 0) as u16);
            let n = match seed % 7 {
                0 => 0,
                1 => 5,
                _ => 16 * (1 + seed % 3),
            };
            let regrow = seed % 4 < 2;
            c.bus.write32(
                node + BD_FRAMES,
                if regrow { n.wrapping_sub(1) } else { n + 5 },
            );
            c.bus.write32(
                node + BD_BUFFER,
                if regrow && seed % 5 == 0 {
                    0
                } else {
                    DATA + 0x3000
                },
            );
            c.bus.write32(node + DSP_UPSTREAM, stage);
            c.bus
                .write32(stage, if seed % 6 == 5 { LEAF_ZERO } else { FAKE });
            fill_f(c, r, DATA + 0x1000, 48, seed % 6 == 0);
            fill_f(c, r, DATA + 0x2000, 48, seed % 6 == 0);
            fill_f(c, r, DATA + 0x3000, 48, false);
            args0(c, &[node, n, DATA + 0x1000, DATA + 0x2000]);
        });
    }

    /// `SND_DspBlockDelay_Free`: a buffer or none (`SND_MemFree` is a gated fake).
    #[test]
    fn dsp_block_delay_free_boundary() {
        run3(a_dsp_block_delay_free, 0x003c_f6d0, 40, &|c, r, seed| {
            fill(c, r, DATA + 0x100, 0x20);
            if seed % 2 == 0 {
                c.bus.write32(DATA + 0x100 + BD_BUFFER, 0);
            }
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspBlockDelay_Init`: the node holds junk beforehand.
    #[test]
    fn dsp_block_delay_init_boundary() {
        store_v0!(t, a_dsp_block_delay_init);
        run(t, 0x003c_f6f8, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspBufferSource_Process`: counts 0, 5 and multiples of 16; the source anywhere in
    /// RAM (the real `Util_MemCpy` runs on both sides).
    #[test]
    fn dsp_buffer_source_process_boundary() {
        store_v0!(t, a_dsp_buffer_source_process);
        run(t, 0x003c_f740, 300, &|c, r, seed| {
            let e = DATA + 0x100;
            fill(c, r, e, 0x20);
            c.bus.write32(e + FX_DELAY, DATA + 0x3000 + 4 * (seed % 5));
            fill_f(c, r, DATA + 0x3000, 80, seed % 6 == 0);
            fill(c, r, DATA + 0x2000, 0x40);
            let n = match seed % 6 {
                0 => 0,
                1 => 5,
                _ => 16 * (1 + seed % 3),
            };
            args0(c, &[e, n, 0, DATA + 0x2000]);
        });
    }

    /// `SND_DspBufferSource_Init`: the effect holds junk beforehand.
    #[test]
    fn dsp_buffer_source_init_boundary() {
        store_v0!(t, a_dsp_buffer_source_init);
        run(t, 0x003c_f798, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100, r.next_u32()]);
        });
    }

    /// `SND_DspPassThru_Init`.
    #[test]
    fn dsp_pass_thru_init_boundary() {
        store_v0!(t, a_dsp_pass_thru_init);
        run(t, 0x003c_f7b0, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspAllpass_Process`: no upstream stage, a harness fake (positive result), a real leaf
    /// answering 0 (ends the call); counts 0, -16 (nothing to do) and 16..64 against a line of
    /// 16..64 samples with the write position anywhere from 0 to one block past the end (so one
    /// chunk, several chunks and the wrap to 0 all happen); levels and samples ordinary and edge
    /// cases. Not reachable against the old body: a chunk that is not a multiple of 16 (the old
    /// loop never ends; the typed body halts).
    #[test]
    fn dsp_allpass_process_boundary() {
        store_v0!(t, a_dsp_allpass_process);
        run(t, 0x003c_f7d0, 900, &|c, r, seed| {
            let e = DATA;
            stage_obj(c, r, seed, e);
            let blocks = 1 + seed % 4;
            let size = 16 * blocks;
            let line = DATA + 0x4000;
            c.bus.write32(e + FX_DELAY, line);
            c.bus.write32(e + FX_SIZE, size);
            c.bus
                .write32(e + FX_INDEX, 16 * (r.next_u32() % (blocks + 2)));
            fill_f(c, r, e + FX_LEVEL, 2, seed % 5 == 0);
            fill_f(c, r, line, 64 + 16, seed % 7 == 0);
            fill_f(c, r, DATA + 0x1000, 64, seed % 6 == 0);
            fill(c, r, DATA + 0x2000, 0x50);
            let n = match seed % 9 {
                0 => 0,
                1 => 0xffff_fff0,
                _ => 16 * (1 + (seed / 9) % 4),
            };
            args0(c, &[e, n, DATA + 0x1000, DATA + 0x2000]);
        });
    }

    /// `SND_DspAllpass_Free`: a raw block or none (`SND_MemFree` is a gated fake).
    #[test]
    fn dsp_allpass_free_boundary() {
        run3(a_dsp_allpass_free, 0x003c_f958, 40, &|c, r, seed| {
            fill(c, r, DATA + 0x100, 0x20);
            if seed % 2 == 0 {
                c.bus.write32(DATA + 0x100 + FX_RAW, 0);
            }
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspAllpass_Init`.
    #[test]
    fn dsp_allpass_init_boundary() {
        store_v0!(t, a_dsp_allpass_init);
        run(t, 0x003c_f998, 40, &|c, r, _| {
            fill(c, r, DATA + 0x100, 0x20);
            args0(c, &[DATA + 0x100]);
        });
    }

    /// `SND_DspAllpass_SetParams`: a raw block to free first or none, gains of both signs and
    /// zero, rates of 8000 to 48000 and delays of 1 to 40 ms (the real `SND_CalcPrimeDelay` runs
    /// on both sides); `SND_MemAlloc`/`SND_MemFree` are gated fakes, `memset` runs for real.
    #[test]
    fn dsp_allpass_set_params_boundary() {
        run3(a_dsp_allpass_set_params, 0x003c_f9d8, 400, &|c, r, seed| {
            let e = DATA + 0x100;
            fill(c, r, e, 0x20);
            if seed % 2 == 0 {
                c.bus.write32(e + FX_RAW, 0);
            }
            let gain = match seed % 5 {
                0 => 0,
                1 => r.next_u32().wrapping_neg() % 300,
                _ => r.next_u32() % 300,
            };
            let p = DATA + 0x200;
            c.bus.write32(p, gain);
            c.bus.write32(p + 4, (8000 + r.next_u32() % 40000) << 8);
            c.bus.write32(p + 8, (1 + r.next_u32() % 40) << 8);
            args0(c, &[e, p]);
        });
    }

    /// `SND_Sqrt1pSeries`: arguments around 0, of both signs, small, large, denormal and edge.
    #[test]
    fn sqrt_1p_series_boundary() {
        fn t(c: &mut Cpu) {
            a_sqrt_1p_series(c);
            let v = c.f[0];
            c.bus.write32(RES, v);
        }
        run(t, 0x003c_fa98, 600, &|c, r, seed| {
            let x = match seed % 8 {
                0 => r.f32(1.0),
                1 => r.f32(0.01),
                2 => r.f32(100.0),
                3 => 0,
                4 => 0x8000_0000,
                5 => 0x0000_0001 | (r.next_u32() & 0x007f_ffff),
                6 => r.edge_f32(),
                _ => r.f32(2.0),
            };
            c.f[12] = x;
        });
    }

    /// `SND_MixScaleWetBus`: no wet bus (nothing happens) or one (its words junk beforehand);
    /// one to three passes; mix samples ordinary and edge cases (clamping, truncation).
    #[test]
    fn mix_scale_wet_bus_boundary() {
        run(a_mix_scale_wet_bus, 0x003c_c878, 300, &|c, r, seed| {
            let wet = DATA + 0x2000;
            c.bus
                .write32(WET_BUS_PTR, if seed % 4 == 0 { 0 } else { wet });
            fill(c, r, wet, 0x40);
            fill_f(c, r, MIX_BUFFER, 48, seed % 3 == 0);
            if seed % 5 == 1 {
                for i in 0..48 {
                    let v = if i % 2 == 0 { 0x4b00_0000 } else { 0xcb00_0000 };
                    c.bus.write32(MIX_BUFFER + 4 * i, v);
                }
            }
            args0(c, &[16 * (1 + seed % 3)]);
        });
    }
}
