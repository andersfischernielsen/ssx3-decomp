//! The SND library's DTS encoder (`SNDENC_*`, EE side), native (`docs/plans/single-loop.md`,
//! cluster n5, list `list-n5-sndenc-1`).
//!
//! The encoder turns four or five channels of 16-bit PCM into a 5.1/4.0 DTS frame (IEC 61937
//! burst) for the digital output. Every function is typed Rust over guest memory; the `a_*`
//! functions are the thin register adapters of [`TYPED`].
//!
//! What stays in guest RAM (register-level code still reads or writes it): the encoder state
//! behind the pointer word at `0x50ac68` (mode, channel count, filter length, bit position, the
//! output frame, the band weights, the per-channel blocks with their history pointers and 24
//! scale factors) and the work area behind `0x50ac6c` (the band samples, the two transform
//! buffers, the code words, the pointers into the window and transform tables). Both pointer
//! words are read where the old bodies read them, not cached, because the callees may move them.
//!
//! The VU0 macro code of the old bodies is plain lane arithmetic here, through the PS2 FMAC
//! helpers of `ssx3_ee_rt::float` (truncating, no denormals, results clamped), in the order the
//! VU ran it: `mula`/`madda`/`madd` chains accumulate with one truncated product per step. The
//! VU0 registers the old bodies left behind (`vf1`..`vf26`, `ACC`) are not reproduced: every
//! stage loads what it uses. The float rules of the scale-factor search are the EE FPU's
//! (`FpuF32`): the compare, the truncating `cvt.w.s`, and the divide.
//!
//! Callees that are not typed in this unit (`SNDENC_PutBits`, `SNDENC_EncodeLfe`, the filter
//! stages 6 to 10, `SNDENC_FindSubbandPeaks`, `SNDENC_Quantize10/8/5`), and the functions of
//! this unit the old bodies reach through the call table (`SNDENC_DmaToSpr`, `SNDENC_CopyBlock`,
//! the windows, the stages 1 to 5, the channel encoders, ...), stay `gcall`s by address, so the
//! call logs match; the float argument of the quantizers goes in `f12`.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames,
//! register garbage, the VU0 register state, the scratchpad DMA channels: a channel 8/9
//! transfer is a plain copy (`ssx3_game_base::spr`, #411) complete when it returns, so no channel
//! register is written or polled and every wait for a channel returns at once. A count below
//! one block in `SNDENC_CopyBlock`/`SNDENC_PcmToFloat` (the old do-while would run four billion
//! rounds) halts with a message.

/// `SNDENC_DmaToSpr`/`FromSpr` flag: wait for the transfer. The copies are complete when they
/// return, so only the callers that still pass it to the register-level ABI use it.
#[cfg(test)]
const WAIT: u32 = 0x1_0000;
use crate::abi::{arg, ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd_state::{ENCODER_HOOKS, EncoderHooks};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::float;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::spr;

type R<T> = Result<T, Unwound>;

/// A VU quadword: four float bit patterns.
type V = [u32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions called by address. ------------------------------------------------------

const WRITE_HEADER: u32 = 0x003b_cba0;
const ENCODE_MODE1: u32 = 0x003b_d5b8;
const PACK_MODE1: u32 = 0x003b_d9c0;
const ENCODE_MODE2: u32 = 0x003b_de08;
const GET_MEM_SIZE: u32 = 0x003b_eca0;
const INIT: u32 = 0x003b_ed30;
const ENCODE_FRAME: u32 = 0x003b_f0f0;
const WINDOW4: u32 = 0x003b_f4c0;
const WINDOW6: u32 = 0x003b_f5a0;
const WINDOW8: u32 = 0x003b_f6b0;
const QUANTIZE10: u32 = 0x003c_0564;
const QUANTIZE8: u32 = 0x003c_05e0;
const QUANTIZE5: u32 = 0x003c_0640;

// --- Guest data. -----------------------------------------------------------------------------

/// Word holding the pointer to the encoder state.
const STATE: u32 = 0x0050_ac68;
/// Word holding the pointer to the work area.
const WORK: u32 = 0x0050_ac6c;
#[cfg(test)]
/// The three hook words `SNDENC_InstallDts` fills (buffer sizes, init, encode).
const HOOK_SIZES: u32 = 0x0050_c840;
#[cfg(test)]
const HOOK_INIT: u32 = 0x0050_c844;
#[cfg(test)]
const HOOK_ENCODE: u32 = 0x0050_c848;

/// Encoder state fields.
const ST_MODE: u32 = 0x0; // u8: 1 = 4.0, else 5.1
const ST_CHANNELS: u32 = 0x1; // u8
const ST_FRAME: u32 = 0x4; // u16: filter length 0xe0, 0x160 or 0x1e0
const ST_BITPOS: u32 = 0x6; // u16
const ST_OUT: u32 = 0x8; // the output frame
const ST_WEIGHTS: u32 = 0xc; // f32[24]
const ST_BLOCKS: u32 = 0x84; // *block[channel]
/// A channel block: `+0` the history buffer, `+4` the 24 scale factors.
const BLK_SF: u32 = 0x4;

/// Work area fields.
const W_SPECTRUM: u32 = 0x600; // transform buffer 1
const W_SCRATCH: u32 = 0x800; // transform buffer 2
const W_CODES: u32 = 0xa00; // u16[16]: the quantizers' output
const W_SAMPLES: u32 = 0xa20; // samples buffer (history + 512 floats; also the band peaks)
const W_WINDOW: u32 = 0xa24; // window table
const W_TAB1: u32 = 0xa28; // transform tables of the stages 6 to 10
const W_TAB2: u32 = 0xa2c;
const W_TAB3: u32 = 0xa30;
const W_TAB4: u32 = 0xa34;
const W_TAB5: u32 = 0xa38;
const W_IN_SPR: u32 = 0xa3c; // u8: the work area lives in the scratchpad

/// The window tables (4, 6 and 8 taps), the transform tables of the stages 6 to 10, the
/// signed-byte scale table (below 4.0) and the integer scale table (above).
const WINDOW_TAB_4: u32 = 0x0044_cb00;
const WINDOW_TAB_6: u32 = 0x0044_cf00;
const WINDOW_TAB_8: u32 = 0x0044_d500;
const STAGE_TAB1: u32 = 0x0044_c980;
const STAGE_TAB2: u32 = 0x0044_c990;
const STAGE_TAB3: u32 = 0x0044_c9b0;
const STAGE_TAB4: u32 = 0x0044_c9e0;
const STAGE_TAB5: u32 = 0x0044_ca40;
const SCALE_SMALL: u32 = 0x0044_dd38;
const SCALE_TAB: u32 = 0x0044_c760;

/// 4.0, and the constant the scale search multiplies the float's bit pattern (as an integer) by
/// to get an exponent estimate.
const FOUR: FpuF32 = FpuF32(0x4080_0000);
const BITS_TO_LOG: FpuF32 = FpuF32(0x352f_2507);

/// The width of a channel's quadword count register (`Dn_QWC`): the old bodies stored the whole
/// count there and the controller kept the low 16 bits.
const QWC_MASK: u32 = 0xffff;

// --- Helpers. --------------------------------------------------------------------------------

/// The same for a function without a result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Nothing can end the wait or the loop: halt with `what`.
fn stuck(c: &mut Cpu, what: &str) -> R<()> {
    let pc = c.pc;
    c.fatal(pc, what);
    Err(Unwound)
}

fn state(c: &mut Cpu) -> u32 {
    c.lw(STATE) as u32
}

fn work(c: &mut Cpu) -> u32 {
    c.lw(WORK) as u32
}

/// The channel count of the state, read now.
fn channels(c: &mut Cpu) -> u32 {
    let st = state(c);
    rb(c, st + ST_CHANNELS)
}

fn rb(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn rh(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

/// Store the low byte of `v`.
fn wb(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u8 as u64);
}

fn ld4(c: &mut Cpu, a: u32) -> V {
    let v = c.bus.read128(a);
    [
        v as u32,
        (v >> 32) as u32,
        (v >> 64) as u32,
        (v >> 96) as u32,
    ]
}

fn st4(c: &mut Cpu, a: u32, v: V) {
    let q = v[0] as u128 | (v[1] as u128) << 32 | (v[2] as u128) << 64 | (v[3] as u128) << 96;
    c.bus.write128(a, q);
}

fn vadd(a: V, b: V) -> V {
    std::array::from_fn(|i| float::add(a[i], b[i]).0)
}

fn vsub(a: V, b: V) -> V {
    std::array::from_fn(|i| float::sub(a[i], b[i]).0)
}

fn vmul(a: V, b: V) -> V {
    std::array::from_fn(|i| float::mul(a[i], b[i]).0)
}

/// `acc + a * b` (the product truncated first), as `vmadd`.
fn vmadd(acc: V, a: V, b: V) -> V {
    std::array::from_fn(|i| float::madd(acc[i], a[i], b[i]).0)
}

// --- Hooks, DMA, header. ---------------------------------------------------------------------

/// `void SNDENC_InstallDts(void)` (0x3bc930): hang the three encoder entry points on the output
/// effect hooks (the typed [`EncoderHooks`], adopted here).
pub fn sndenc_install_dts(c: &mut Cpu) {
    let hooks = c.object::<EncoderHooks>(ENCODER_HOOKS);
    hooks.get_mem_size = GET_MEM_SIZE;
    hooks.init = INIT;
    hooks.encode_frame = ENCODE_FRAME;
}

/// `void SNDENC_DmaToSpr(mem, spr, qwc, flags)` (0x3bc968): copy `qwc` quadwords from `mem` to
/// the scratchpad at `spr` (channel 9's addressing: the count's low 16 bits, the scratchpad
/// offset wrapped at 16 KiB). The copy is complete when it returns, so the old `flags & 0x10000`
/// (wait for the end) has nothing to wait for and the flags are not an argument any more.
pub fn sndenc_dma_to_spr(c: &mut Cpu, mem: u32, spr_at: u32, qwc: u32) {
    spr::to_scratchpad(c, mem, spr_at, qwc & QWC_MASK);
}

/// `void SNDENC_DmaFromSpr(spr, mem, qwc, flags)` (0x3bca28): the same from the scratchpad at
/// `spr` to `mem` (channel 8's addressing), complete when it returns.
pub fn sndenc_dma_from_spr(c: &mut Cpu, spr_at: u32, mem: u32, qwc: u32) {
    spr::from_scratchpad(c, spr_at, mem, qwc & QWC_MASK);
}

/// `void SNDENC_WriteHeader(void)` (0x3bcba0): the fixed header of a DTS frame, written bit by
/// bit with `SNDENC_PutBits`, then the trailing pad bytes of the frame. Every loop re-reads the
/// state (and with it the channel count) like the old body did.
pub fn sndenc_write_header(c: &mut Cpu) -> R<()> {
    fn put(c: &mut Cpu, v: u32, bits: u32) -> R<()> {
        call_put_bits(c, v, bits)?;
        Ok(())
    }
    /// `for (i = 0; i < channels; i++) put(v, bits);`
    fn each(c: &mut Cpu, v: u32, bits: u32) -> R<()> {
        let mut i = 0;
        while i < channels(c) {
            put(c, v, bits)?;
            i += 1;
        }
        Ok(())
    }

    let st = state(c);
    c.sh(st + ST_BITPOS, 0);
    put(c, 0xf872_4e1f, 0x20)?;
    put(c, 0x000b_3ee8, 0x20)?;
    put(c, 0x7ffe_8001, 0x20)?;
    put(c, 0x0fc3_c7dc, 0x1c)?;
    let st = state(c);
    let mode = rb(c, st + ST_MODE);
    put(c, if mode == 1 { 8 } else { 9 }, 6)?;
    put(c, 0x6e000, 0x13)?;
    let n = channels(c);
    put(c, n.wrapping_sub(1) | 0x021c_0000, 0x1a)?;
    each(c, 22, 5)?;
    each(c, 23, 5)?;
    each(c, 0, 3)?;
    each(c, 3, 2)?;
    each(c, 6, 3)?;
    each(c, 6, 3)?;
    each(c, 1, 1)?;
    for _ in 0..4 {
        each(c, 3, 2)?;
    }
    for _ in 6..11 {
        each(c, 7, 3)?;
    }
    put(c, 8, 5)?;
    each(c, 0, 0x18)?;
    // The per-band bit allocation codes of every channel.
    let mut ch = 0;
    while ch < channels(c) {
        let st = state(c);
        let (a, b, d) = if rb(c, st + ST_MODE) == 1 {
            (14, 10, 0)
        } else {
            (5, 9, 10)
        };
        for _ in 0..a {
            put(c, 13, 5)?;
        }
        for _ in 0..b {
            put(c, 11, 5)?;
        }
        for _ in 0..d {
            put(c, 8, 5)?;
        }
        ch += 1;
    }
    let mut i = 0;
    while i < channels(c) {
        put(c, 0, 0x18)?;
        put(c, 0, 0x18)?;
        i += 1;
    }
    // The pad bytes at the end of the frame.
    let st = state(c);
    if rb(c, st + ST_MODE) == 1 {
        for (at, v) in [(0xe8, 0), (0x7cb, 0xff), (0x7ca, 0xff)] {
            let st = state(c);
            let out = c.lw(st + ST_OUT) as u32;
            wb(c, out.wrapping_add(at), v);
        }
    } else {
        let out = c.lw(st + ST_OUT) as u32;
        let b = rb(c, out.wrapping_add(0x7d5));
        wb(c, out.wrapping_add(0x7d5), b | 7);
        for (at, v) in [(0x7d4, 0xff), (0x7d7, 0xf8)] {
            let st = state(c);
            let out = c.lw(st + ST_OUT) as u32;
            wb(c, out.wrapping_add(at), v);
        }
    }
    Ok(())
}

// --- Channel encoders and packers. -----------------------------------------------------------

/// The scale-factor index of `x` (a peak times its band weight): below 4.0 the signed-byte
/// table at `0x44dd38` indexed by the truncated value, else an estimate from the float's bits
/// (`(int)((float)bits * 6.5e-7) - 696`) corrected against the integer table at `0x44c760`.
fn scale_index(c: &mut Cpu, x: FpuF32) -> u32 {
    if x.lt(FOUR) {
        return c.lb(SCALE_SMALL.wrapping_add(x.to_i32() as u32)) as u32;
    }
    let n = (FpuF32::from_i32(x.0 as i32) * BITS_TO_LOG)
        .to_i32()
        .wrapping_sub(0x2b8);
    let at = SCALE_TAB.wrapping_add((n as u32) << 2);
    let limit = FpuF32::from_i32(c.lw(at) as u32 as i32);
    if x.lt(limit) {
        n as u32
    } else {
        (n as u32).wrapping_add(1)
    }
}

/// The 24 scale factors of the block at `sf` from the band peaks (`work.samples`, filled by
/// `SNDENC_FindSubbandPeaks`) times the band weights of the state.
fn scale_factors(c: &mut Cpu, sf: u32) {
    for i in 0..24u32 {
        let w = work(c);
        let st = state(c);
        let peaks = c.lw(w + W_SAMPLES) as u32;
        let weight = FpuF32(c.lw(st + ST_WEIGHTS + (i << 2)) as u32);
        let peak = FpuF32(c.lw(peaks.wrapping_add(i << 2)) as u32);
        let idx = scale_index(c, peak * weight);
        wb(c, sf.wrapping_add(i), idx);
    }
}

/// `1.0 / (float)SCALE_TAB[sf[i]]`: the quantizer's scale for band `i`.
fn band_scale(c: &mut Cpu, sf: u32, i: u32) -> FpuF32 {
    let idx = rb(c, sf.wrapping_add(i));
    let lim = c.lw(SCALE_TAB.wrapping_add(idx << 2)) as u32 as i32;
    FpuF32::ONE.div(FpuF32::from_i32(lim))
}

/// Call a quantizer on band `band` of the work area: the band's 16 floats in, the codes at
/// `codes` out, the scale in `f12`.
fn quantize(c: &mut Cpu, which: u32, band: u32, codes: u32, scale: FpuF32) -> R<()> {
    let w = work(c);
    c.f[12] = scale.0;
    gcall(c, which, [w.wrapping_add(band << 6), codes])?;
    Ok(())
}

/// The sixteen 16-bit codes at `codes`.
fn codes16(c: &mut Cpu, codes: u32) -> [u32; 16] {
    std::array::from_fn(|k| rh(c, codes + 2 * k as u32))
}

/// The sixteen byte codes at `codes`.
fn codes8(c: &mut Cpu, codes: u32) -> [u32; 16] {
    std::array::from_fn(|k| rb(c, codes + k as u32))
}

/// `out[at] = (out[at] & keep) | v`: a byte shared with its neighbour.
fn merge(c: &mut Cpu, at: u32, keep: u32, v: u32) {
    let old = rb(c, at);
    wb(c, at, (old & keep) | v);
}

/// `void SNDENC_EncodeChannelMode1(int ch)` (0x3bd5b8): subband peaks, 24 scale factors, then
/// 10-bit codes for bands 0..14 and 8-bit codes for bands 14..24, stored byte-swapped into the
/// output frame at `ch * 220 + 234` (the second eight samples of each band 0x370 bytes on).
pub fn sndenc_encode_channel_mode1(c: &mut Cpu, ch: u32) -> R<()> {
    let w = work(c);
    let peaks = c.lw(w + W_SAMPLES) as u32;
    let st = state(c);
    let blk = c.lw(st.wrapping_add(ch << 2) + ST_BLOCKS) as u32;
    call_find_subband_peaks(c, w, peaks)?;
    let sf = blk.wrapping_add(BLK_SF);
    scale_factors(c, sf);
    let st = state(c);
    let w = work(c);
    let mut out = (c.lw(st + ST_OUT) as u32)
        .wrapping_add(ch.wrapping_mul(0xdc))
        .wrapping_add(0xea);
    let codes = w.wrapping_add(W_CODES);
    for i in 0..14 {
        let scale = band_scale(c, sf, i);
        quantize(c, QUANTIZE10, i, codes, scale)?;
        let q = codes16(c, codes);
        for (half, p) in [(0u32, &q[..8]), (0x370, &q[8..])] {
            let o = out.wrapping_add(half);
            wb(c, o + 1, p[0] >> 2);
            wb(c, o, (p[0] << 6) | (p[1] >> 4));
            wb(c, o + 3, (p[1] << 4) | (p[2] >> 6));
            wb(c, o + 2, (p[2] << 2) | (p[3] >> 8));
            wb(c, o + 5, p[3]);
            wb(c, o + 4, p[4] >> 2);
            wb(c, o + 7, (p[4] << 6) | (p[5] >> 4));
            wb(c, o + 6, (p[5] << 4) | (p[6] >> 6));
            wb(c, o + 9, (p[6] << 2) | (p[7] >> 8));
            wb(c, o + 8, p[7]);
        }
        out = out.wrapping_add(10);
    }
    for i in 14..24 {
        let scale = band_scale(c, sf, i);
        quantize(c, QUANTIZE8, i, codes, scale)?;
        let b = codes8(c, codes);
        for (half, p) in [(0u32, &b[..8]), (0x370, &b[8..])] {
            let o = out.wrapping_add(half);
            for (k, at) in [1u32, 0, 3, 2, 5, 4, 7, 6].into_iter().enumerate() {
                wb(c, o + at, p[k]);
            }
        }
        out = out.wrapping_add(8);
    }
    Ok(())
}

/// One 5-bit quantizer result (16 byte codes) into its six destination bytes in each half of
/// the frame (`dst[half]` lists the destinations of the first, the merged-high, ... bytes).
fn pack5(c: &mut Cpu, out: u32, dst: &[[u32; 6]; 2], b: &[u32; 16]) {
    for (half, d) in dst.iter().enumerate() {
        let p = &b[8 * half..8 * half + 8];
        merge(c, out.wrapping_add(d[0]), 0xf8, p[0] >> 2);
        wb(
            c,
            out.wrapping_add(d[1]),
            (p[0] << 6) | (p[1] << 1) | (p[2] >> 4),
        );
        wb(c, out.wrapping_add(d[2]), (p[2] << 4) | (p[3] >> 1));
        wb(
            c,
            out.wrapping_add(d[3]),
            (p[3] << 7) | (p[4] << 2) | (p[5] >> 3),
        );
        wb(c, out.wrapping_add(d[4]), p[6] | (p[5] << 5));
        merge(c, out.wrapping_add(d[5]), 7, p[7] << 3);
    }
}

/// `void SNDENC_EncodeChannelMode2(int ch)` (0x3bde08): the 5.1 layout: bands 0..5 as 10-bit,
/// 5..14 as 8-bit and 14..24 (two per pass) as 5-bit codes, packed three bits out of byte
/// alignment into the frame at `ch * 172 + 284` (the second eight samples 0x35c bytes on).
pub fn sndenc_encode_channel_mode2(c: &mut Cpu, ch: u32) -> R<()> {
    const FIRST: [[u32; 6]; 2] = [
        [1, 0, 3, 2, 5, 4],
        [0x35d, 0x35c, 0x35f, 0x35e, 0x361, 0x360],
    ];
    const SECOND: [[u32; 6]; 2] = [
        [4, 7, 6, 9, 8, 0xb],
        [0x360, 0x363, 0x362, 0x365, 0x364, 0x367],
    ];
    let w = work(c);
    let peaks = c.lw(w + W_SAMPLES) as u32;
    let st = state(c);
    let blk = c.lw(st.wrapping_add(ch << 2) + ST_BLOCKS) as u32;
    call_find_subband_peaks(c, w, peaks)?;
    let sf = blk.wrapping_add(BLK_SF);
    scale_factors(c, sf);
    let st = state(c);
    let w = work(c);
    let mut out = (c.lw(st + ST_OUT) as u32)
        .wrapping_add(ch.wrapping_mul(0xac))
        .wrapping_add(0x11c);
    let codes = w.wrapping_add(W_CODES);
    for i in 0..5 {
        let scale = band_scale(c, sf, i);
        quantize(c, QUANTIZE10, i, codes, scale)?;
        let q = codes16(c, codes);
        for (half, p) in [(0u32, &q[..8]), (0x35c, &q[8..])] {
            let o = out.wrapping_add(half);
            merge(c, o + 1, 0xf8, p[0] >> 7);
            wb(c, o, (p[0] << 1) | (p[1] >> 9));
            wb(c, o + 3, p[1] >> 1);
            wb(c, o + 2, (p[1] << 7) | (p[2] >> 3));
            wb(c, o + 5, (p[2] << 5) | (p[3] >> 5));
            wb(c, o + 4, (p[3] << 3) | (p[4] >> 7));
            wb(c, o + 7, (p[4] << 1) | (p[5] >> 9));
            wb(c, o + 6, p[5] >> 1);
            wb(c, o + 9, (p[5] << 7) | (p[6] >> 3));
            wb(c, o + 8, (p[6] << 5) | (p[7] >> 5));
            merge(c, o + 0xb, 7, p[7] << 3);
        }
        out = out.wrapping_add(10);
    }
    for i in 5..14 {
        let scale = band_scale(c, sf, i);
        quantize(c, QUANTIZE8, i, codes, scale)?;
        let b = codes8(c, codes);
        for (half, p) in [(0u32, &b[..8]), (0x35c, &b[8..])] {
            let o = out.wrapping_add(half);
            merge(c, o + 1, 0xf8, p[0] >> 5);
            for (k, at) in [0u32, 3, 2, 5, 4, 7, 6].into_iter().enumerate() {
                wb(c, o + at, (p[k] << 3) | (p[k + 1] >> 5));
            }
            merge(c, o + 9, 7, p[7] << 3);
        }
        out = out.wrapping_add(8);
    }
    let mut i = 14;
    while i < 24 {
        let scale = band_scale(c, sf, i);
        quantize(c, QUANTIZE5, i, codes, scale)?;
        let b = codes8(c, codes);
        pack5(c, out, &FIRST, &b);
        let scale = band_scale(c, sf, i + 1);
        quantize(c, QUANTIZE5, i + 1, codes, scale)?;
        let b = codes8(c, codes);
        pack5(c, out, &SECOND, &b);
        out = out.wrapping_add(10);
        i += 2;
    }
    Ok(())
}

/// Offset of logical byte `k` of the packed scale factors from the pass's base: the bytes are
/// stored as byte-swapped 16-bit words, the stream starting one byte before the base.
fn swapped(k: u32) -> u32 {
    if k & 1 != 0 {
        k.wrapping_add(1)
    } else {
        k.wrapping_sub(1)
    }
}

/// `void SNDENC_PackHeaderMode1(void)` (0x3bd9c0): the 24 scale factors of every channel pair
/// (7 bits each: 42 bytes per pair, from `out + 0x8d`), as byte-swapped words. An odd channel
/// count packs a last pair with the next block's scale factors.
pub fn sndenc_pack_header_mode1(c: &mut Cpu) {
    let st = state(c);
    let mut base = (c.lw(st + ST_OUT) as u32).wrapping_add(0x8d);
    if rb(c, st + ST_CHANNELS) == 0 {
        return;
    }
    let mut i = 0u32;
    loop {
        let st = state(c);
        for pair in 0..2u32 {
            let blk = c.lw(st.wrapping_add((i + pair) << 2) + ST_BLOCKS) as u32;
            let sf = blk.wrapping_add(BLK_SF);
            // Three groups of eight scale factors give seven bytes each: byte `j` is
            // `s[j] << (1 + j) | s[j + 1] >> (6 - j)`, the last `s[7] | s[6] << 7`.
            for g in 0..3u32 {
                let s = |c: &mut Cpu, j: u32| rb(c, sf.wrapping_add(8 * g + j));
                let k0 = 21 * pair + 7 * g;
                for j in 0..6 {
                    let hi = s(c, j);
                    let lo = s(c, j + 1);
                    wb(
                        c,
                        base.wrapping_add(swapped(k0 + j)),
                        (hi << (1 + j)) | (lo >> (6 - j)),
                    );
                }
                let (s7, s6) = (s(c, 7), s(c, 6));
                wb(c, base.wrapping_add(swapped(k0 + 6)), s7 | (s6 << 7));
            }
        }
        i += 2;
        base = base.wrapping_add(0x2a);
        if i >= channels(c) {
            break;
        }
    }
}

/// `void SNDENC_PackHeaderMode2(int* inputs)` (0x3be6e0): the 24 scale factors of every
/// channel (21 bytes each from `out + 0xaa`; odd channels shifted by a byte, a block's first
/// and last byte shared with its neighbours), then the LFE channel (`inputs[5]`): its 8 codes
/// and scale index, three bits per byte from `out + 0x112`.
pub fn sndenc_pack_header_mode2(c: &mut Cpu, inputs: u32) -> R<()> {
    // (index of the high part, its left shift, index of the low part, its right shift), in
    // store order, and the destination offsets of an odd and an even block.
    const SRC: [(u32, u32, u32, u32); 20] = [
        (0, 4, 1, 3),
        (1, 5, 2, 2),
        (2, 6, 3, 1),
        (3, 7, 4, 0),
        (5, 1, 6, 6),
        (6, 2, 7, 5),
        (7, 3, 8, 4),
        (8, 4, 9, 3),
        (9, 5, 10, 2),
        (10, 6, 11, 1),
        (11, 7, 12, 0),
        (13, 1, 14, 6),
        (14, 2, 15, 5),
        (15, 3, 16, 4),
        (16, 4, 17, 3),
        (17, 5, 18, 2),
        (18, 6, 19, 1),
        (19, 7, 20, 0),
        (21, 1, 22, 6),
        (22, 2, 23, 5),
    ];
    const DST_ODD: [u32; 20] = [
        2, 1, 4, 3, 6, 5, 8, 7, 10, 9, 12, 11, 14, 13, 16, 15, 18, 17, 20, 19,
    ];
    const DST_EVEN: [u32; 20] = [
        0, 3, 2, 5, 4, 7, 6, 9, 8, 11, 10, 13, 12, 15, 14, 17, 16, 19, 18, 21,
    ];
    let st = state(c);
    let mut cursor = (c.lw(st + ST_OUT) as u32).wrapping_add(0xaa);
    if rb(c, st + ST_CHANNELS) != 0 {
        let mut i = 0u32;
        loop {
            let st = state(c);
            let blk = c.lw(st.wrapping_add(i << 2) + ST_BLOCKS) as u32;
            let sf = blk.wrapping_add(BLK_SF);
            let (first, last, dst) = if i & 1 != 0 {
                (cursor.wrapping_sub(1), cursor.wrapping_add(21), &DST_ODD)
            } else {
                (cursor.wrapping_add(1), cursor.wrapping_add(20), &DST_EVEN)
            };
            let s = |c: &mut Cpu, k: u32| rb(c, sf.wrapping_add(k));
            let (old, sf0) = (rb(c, first), s(c, 0));
            wb(c, first, (old & 0xf8) | (sf0 >> 4));
            for (k, &(a, sl, b, sr)) in SRC.iter().enumerate() {
                let (hi, lo) = (s(c, a), s(c, b));
                wb(c, cursor.wrapping_add(dst[k]), (hi << sl) | (lo >> sr));
            }
            let (old, sf23) = (rb(c, last), s(c, 23));
            wb(c, last, (old & 7) | (sf23 << 3));
            i += 1;
            cursor = cursor.wrapping_add(0x15);
            if i >= channels(c) {
                break;
            }
        }
    }
    // The LFE channel: `vals` (8 signed codes) at `+0`, its scale index at `+0x10`, in guest
    // memory lent to `SNDENC_EncodeLfe`.
    lend(c, 0x20, |c, buf| pack_lfe(c, inputs, buf))
}

/// The LFE half of `SNDENC_PackHeaderMode2`: `SNDENC_EncodeLfe` fills the eight codes at `sp`
/// and the scale index at `sp + 0x10` (`sp` is the lent buffer); they go three bits per byte to
/// `out + 0x112`.
fn pack_lfe(c: &mut Cpu, inputs: u32, sp: u32) -> R<()> {
    let st = state(c);
    let out = c.lw(st + ST_OUT) as u32;
    let lfe = c.lw(inputs.wrapping_add(0x14)) as u32;
    call_encode_lfe(c, lfe, sp + 0x10, sp)?;
    let vals: [i32; 8] = std::array::from_fn(|k| c.lbu(sp + k as u32) as u8 as i8 as i32);
    let idx = rb(c, sp + 0x10);
    let cur = out.wrapping_add(0x113);
    // `vals[k] >> 5` is an arithmetic shift of a signed char: its sign bits reach the byte.
    let sra = |v: i32| (v >> 5) as u32;
    let old = rb(c, cur.wrapping_sub(1));
    wb(c, cur.wrapping_sub(1), (old & 0xf8) | sra(vals[0]));
    for (j, at) in [2u32, 1, 4, 3, 6, 5, 8].into_iter().enumerate() {
        wb(
            c,
            cur.wrapping_add(at),
            ((vals[j] as u32) << 5) | sra(vals[j + 1]),
        );
    }
    wb(c, cur.wrapping_add(7), ((vals[7] as u32) << 5) | (idx >> 5));
    let old = rb(c, cur.wrapping_add(0xa));
    wb(c, cur.wrapping_add(0xa), (old & 7) | (idx << 5));
    Ok(())
}

// --- Analysis and the frame. -----------------------------------------------------------------

/// `void SNDENC_AnalysisFilterbank(pcm, bands, history)` (0x3bd220): one channel's 512 samples
/// through the polyphase analysis, four blocks of 32 subband samples (16 bytes of every band
/// at `bands`, advanced 0x10 per block). With the work area in the scratchpad and neither the
/// PCM nor the history there, the history is DMAed in and out and all the samples converted at
/// once; else everything goes through plain copies. The old body's wait for the history DMA
/// after the conversion is gone: `SNDENC_DmaToSpr` copies at once (#411).
pub fn sndenc_analysis_filterbank(c: &mut Cpu, pcm: u32, bands: u32, history: u32) -> R<()> {
    const SPR_MASK: u32 = 0x7000_0000;
    let w = work(c);
    let in_spr = rb(c, w + W_IN_SPR) != 0;
    let dma = in_spr && pcm & SPR_MASK != SPR_MASK && history & SPR_MASK != SPR_MASK;
    let frame = |c: &mut Cpu| {
        let st = state(c);
        rh(c, st + ST_FRAME)
    };
    let samples = |c: &mut Cpu| {
        let w = work(c);
        c.lw(w + W_SAMPLES) as u32
    };
    if dma {
        let (spr, n4) = (samples(c), frame(c));
        call_dma_to_spr(c, history, spr, n4 >> 2)?;
        let (n4, spr) = (frame(c), samples(c));
        call_pcm_to_float(c, pcm, spr.wrapping_add(n4 << 2), 0x200)?;
    } else {
        let (spr, n4) = (samples(c), frame(c));
        call_copy_block(c, history, spr, n4)?;
    }
    // The window stage for the filter length (4, 6 or 8 taps) over `samples_at`.
    let window = |c: &mut Cpu, samples_at: u32| -> R<()> {
        let which = match frame(c) {
            0xe0 => WINDOW4,
            0x160 => WINDOW6,
            _ => WINDOW8,
        };
        let w = work(c);
        let table = c.lw(w + W_WINDOW) as u32;
        gcall(c, which, [samples_at, table, w.wrapping_add(W_SPECTRUM)])?;
        Ok(())
    };
    let at = |c: &mut Cpu, off: u32| work(c).wrapping_add(off);
    let mut pcm = pcm;
    let mut bands = bands;
    for i in 0..4u32 {
        if dma {
            let spr = samples(c);
            window(c, spr.wrapping_add(i << 9))?;
        } else {
            let (spr, n4) = (samples(c), frame(c));
            call_pcm_to_float(c, pcm, spr.wrapping_add(n4 << 2), 0x80)?;
            let spr = samples(c);
            window(c, spr)?;
            let (spr, n4) = (samples(c), frame(c));
            call_copy_block(c, spr.wrapping_add(0x200), spr, n4)?;
        }
        pcm = pcm.wrapping_add(0x100);
        let (s1, s2) = (W_SPECTRUM, W_SCRATCH);
        let a = at(c, s1);
        call_filter_stage1(c, a)?;
        let (a, b) = (at(c, s1), at(c, s2));
        call_filter_stage2(c, a, b)?;
        let (a, b) = (at(c, s2), at(c, s1));
        call_filter_stage3(c, a, b)?;
        let (a, b) = (at(c, s1), at(c, s2));
        call_filter_stage4(c, a, b)?;
        let (a, b) = (at(c, s2), at(c, s1));
        call_filter_stage5(c, a, b)?;
        let w = work(c);
        let t = c.lw(w + W_TAB1) as u32;
        call_filter_stage6(c, w.wrapping_add(s1), t)?;
        let w = work(c);
        let t = c.lw(w + W_TAB2) as u32;
        call_filter_stage7(c, w.wrapping_add(s1), t, w.wrapping_add(s2))?;
        let w = work(c);
        let t = c.lw(w + W_TAB3) as u32;
        call_filter_stage8(c, w.wrapping_add(s2), t, w.wrapping_add(s1))?;
        let w = work(c);
        let t = c.lw(w + W_TAB4) as u32;
        call_filter_stage9(c, w.wrapping_add(s1), t, w.wrapping_add(s2))?;
        let w = work(c);
        let t = c.lw(w + W_TAB5) as u32;
        call_filter_stage10(c, w.wrapping_add(s2), t, bands, 0x40)?;
        bands = bands.wrapping_add(0x10);
    }
    if dma {
        let (spr, n4) = (samples(c), frame(c));
        call_dma_from_spr(c, spr.wrapping_add(0x800), history, n4 >> 2)?;
    } else {
        let (spr, n4) = (samples(c), frame(c));
        call_copy_block(c, spr, history, n4)?;
    }
    Ok(())
}

/// `int SNDENC_EncodeFrame(int* data, int out, char* buf)` (0x3bf0f0): encode one frame.
/// `-3` for an odd output address or an input that is not 16-byte aligned. The work area is
/// `buf` rounded up to 16 bytes; in the scratchpad (`buf` at `0x7000_0000`) the window table
/// of the filter length and the transform tables are DMAed in behind it, else the work area
/// points at them in place. A new output buffer gets the frame header written. Each channel
/// is analysed and encoded; the scale factors are packed last.
pub fn sndenc_encode_frame(c: &mut Cpu, data: u32, out: u32, buf: u32) -> R<u32> {
    const MINUS3: u32 = -3i32 as u32;
    if out & 1 != 0 {
        return Ok(MINUS3);
    }
    let buf = (buf.wrapping_sub(1) | 0xf).wrapping_add(1);
    c.sw(WORK, buf as u64);
    c.sb(
        buf.wrapping_add(W_IN_SPR),
        (buf & 0x7000_0000 == 0x7000_0000) as u64,
    );
    let w = work(c);
    if rb(c, w + W_IN_SPR) != 0 {
        let base = buf.wrapping_add(0xa40);
        c.sw(w + W_WINDOW, base as u64);
        let st = state(c);
        let next = match rh(c, st + ST_FRAME) {
            0xe0 => {
                call_dma_to_spr(c, WINDOW_TAB_4, base, 0x40)?;
                base.wrapping_add(0x400)
            }
            0x160 => {
                call_dma_to_spr(c, WINDOW_TAB_6, base, 0x60)?;
                base.wrapping_add(0x600)
            }
            _ => {
                call_dma_to_spr(c, WINDOW_TAB_8, base, 0x80)?;
                base.wrapping_add(0x800)
            }
        };
        let w = work(c);
        let st = state(c);
        let n4 = rh(c, st + ST_FRAME);
        c.sw(w + W_SAMPLES, next as u64);
        let t = next.wrapping_add((n4 + 0x200) << 2);
        c.sw(w + W_TAB5, t.wrapping_add(0xc0) as u64);
        c.sw(w + W_TAB2, t.wrapping_add(0x10) as u64);
        c.sw(w + W_TAB3, t.wrapping_add(0x30) as u64);
        c.sw(w + W_TAB4, t.wrapping_add(0x60) as u64);
        c.sw(w + W_TAB1, t as u64);
        call_dma_to_spr(c, STAGE_TAB1, t, 0x12)?;
    } else {
        c.sw(w + W_SAMPLES, buf.wrapping_add(0xa40) as u64);
        let st = state(c);
        let table = match rh(c, st + ST_FRAME) {
            0xe0 => Some(WINDOW_TAB_4),
            0x160 => Some(WINDOW_TAB_6),
            0x1e0 => Some(WINDOW_TAB_8),
            _ => None,
        };
        if let Some(t) = table {
            c.sw(w + W_WINDOW, t as u64);
        }
        let w = work(c);
        c.sw(w + W_TAB1, STAGE_TAB1 as u64);
        c.sw(w + W_TAB5, STAGE_TAB5 as u64);
        c.sw(w + W_TAB2, STAGE_TAB2 as u64);
        c.sw(w + W_TAB3, STAGE_TAB3 as u64);
        c.sw(w + W_TAB4, STAGE_TAB4 as u64);
    }
    let st = state(c);
    if c.lw(st + ST_OUT) as u32 != out {
        c.sw(st + ST_OUT, out as u64);
        c.sh(st + ST_BITPOS, 0);
        gcall(c, WRITE_HEADER, NO_ARGS)?;
    }
    let mut i = 0u32;
    while i < channels(c) {
        let input = c.lw(data.wrapping_add(i << 2)) as u32;
        if input & 0xf != 0 {
            return Ok(MINUS3);
        }
        let st = state(c);
        let w = work(c);
        let blk = c.lw(st.wrapping_add(i << 2) + ST_BLOCKS) as u32;
        let history = c.lw(blk) as u32;
        call_analysis_filterbank(c, input, w, history)?;
        let st = state(c);
        let which = if rb(c, st + ST_MODE) == 1 {
            ENCODE_MODE1
        } else {
            ENCODE_MODE2
        };
        gcall(c, which, [i])?;
        i += 1;
    }
    let st = state(c);
    if rb(c, st + ST_MODE) == 1 {
        gcall(c, PACK_MODE1, NO_ARGS)?;
    } else {
        call_pack_header_mode2(c, data)?;
    }
    Ok(0)
}

// --- Block copies and the VU0 stages. --------------------------------------------------------

/// `void SNDENC_CopyBlock(src, dst, count)` (0x3bf3e0): copy `count >> 5` blocks of 128 bytes,
/// each loaded whole before it is stored. The old loop was a do-while: `count < 32` is a halt.
pub fn sndenc_copy_block(c: &mut Cpu, mut src: u32, mut dst: u32, count: u32) -> R<()> {
    let mut n = count >> 5;
    if n == 0 {
        return stuck(c, "SNDENC_CopyBlock: count below 32 would copy 2^32 blocks");
    }
    while n != 0 {
        let rows: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x10 * k as u32)));
        for (k, row) in rows.iter().enumerate() {
            st4(c, dst.wrapping_add(0x10 * k as u32), *row);
        }
        n -= 1;
        src = src.wrapping_add(0x80);
        dst = dst.wrapping_add(0x80);
    }
    Ok(())
}

/// `void SNDENC_PcmToFloat(src, dst, count)` (0x3bf440): `count >> 4` blocks of sixteen 16-bit
/// samples to floats (`sample * 256`), 64 bytes out per block. A count below 16 is a halt (the
/// old do-while would run 2^32 blocks).
pub fn sndenc_pcm_to_float(c: &mut Cpu, mut src: u32, mut dst: u32, count: u32) -> R<()> {
    let mut n = count >> 4;
    if n == 0 {
        return stuck(
            c,
            "SNDENC_PcmToFloat: count below 16 would convert 2^32 blocks",
        );
    }
    while n != 0 {
        let words: [u64; 4] = std::array::from_fn(|k| c.ld(src.wrapping_add(8 * k as u32)));
        for (k, w) in words.iter().enumerate() {
            let q: V = std::array::from_fn(|l| {
                let s = (w >> (16 * l)) as u16 as i16 as i32;
                float::from_fixed(s << 8, 0)
            });
            st4(c, dst.wrapping_add(0x10 * k as u32), q);
        }
        n -= 1;
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x40);
    }
    Ok(())
}

/// The window filter over sixteen rows: per row `taps` quadwords of `table` (stride 0x100) and
/// `2 * taps + 2` of `samples` (stride 0x80) give four dot products
/// `r[j] = sum_m table[m] * samples[j + 2m]` (an accumulator chain, one truncated product per
/// step), transposed into four output quadwords. `samples`, `table` and the output advance
/// 0x10, 0x10 and 0x40 per row.
fn window_filter(c: &mut Cpu, taps: usize, mut samples: u32, mut table: u32, mut out: u32) {
    for _ in 0..16 {
        let mut h = [[0u32; 4]; 8];
        let mut k = [[0u32; 4]; 18];
        for (m, row) in h.iter_mut().enumerate().take(taps) {
            *row = ld4(c, table.wrapping_add(0x100 * m as u32));
        }
        for (m, row) in k.iter_mut().enumerate().take(2 * taps + 2) {
            *row = ld4(c, samples.wrapping_add(0x80 * m as u32));
        }
        let r: [V; 4] = std::array::from_fn(|j| {
            let mut acc = vmul(h[0], k[j]);
            for m in 1..taps - 1 {
                acc = vmadd(acc, h[m], k[j + 2 * m]);
            }
            vmadd(acc, h[taps - 1], k[j + 2 * (taps - 1)])
        });
        for i in 0..4usize {
            let row: V = [r[0][i], r[1][i], r[2][i], r[3][i]];
            st4(c, out.wrapping_add(0x10 * i as u32), row);
        }
        samples = samples.wrapping_add(0x10);
        table = table.wrapping_add(0x10);
        out = out.wrapping_add(0x40);
    }
}

/// `void SNDENC_WindowFilter4(samples, table, out)` (0x3bf4c0).
pub fn sndenc_window_filter4(c: &mut Cpu, samples: u32, table: u32, out: u32) {
    window_filter(c, 4, samples, table, out)
}

/// `void SNDENC_WindowFilter6(samples, table, out)` (0x3bf5a0).
pub fn sndenc_window_filter6(c: &mut Cpu, samples: u32, table: u32, out: u32) {
    window_filter(c, 6, samples, table, out)
}

/// `void SNDENC_WindowFilter8(samples, table, out)` (0x3bf6b0).
pub fn sndenc_window_filter8(c: &mut Cpu, samples: u32, table: u32, out: u32) {
    window_filter(c, 8, samples, table, out)
}

/// `void SNDENC_FilterStage1(buf)` (0x3bf800): four rounds of a butterfly between the four rows
/// `a` at `fwd = buf + 0x40 * i` and the four rows `b` at `bwd - 0x30` (`bwd = buf + 0x1f0 -
/// 0x40 * i`), with the rows `hi` at `fwd + 0x200` and `lo` at `bwd + 0x1d0`: with
/// `s[k] = hi[k] + lo[3-k]`, `a[k] <- (a[k] - b[3-k]) - s[k]` and
/// `b[3-k] <- (b[3-k] - a[k]) - s[k]`. All twelve rows are read before any is written.
pub fn sndenc_filter_stage1(c: &mut Cpu, buf: u32) {
    let mut fwd = buf;
    let mut bwd = buf.wrapping_add(0x1f0);
    for _ in 0..4 {
        let hi: [V; 4] = std::array::from_fn(|k| ld4(c, fwd.wrapping_add(0x200 + 0x10 * k as u32)));
        let lo: [V; 4] = std::array::from_fn(|k| ld4(c, bwd.wrapping_add(0x1d0 + 0x10 * k as u32)));
        let a: [V; 4] = std::array::from_fn(|k| ld4(c, fwd.wrapping_add(0x10 * k as u32)));
        let b: [V; 4] =
            std::array::from_fn(|k| ld4(c, bwd.wrapping_sub(0x30).wrapping_add(0x10 * k as u32)));
        let s: [V; 4] = std::array::from_fn(|k| vadd(hi[k], lo[3 - k]));
        let new_a: [V; 4] = std::array::from_fn(|k| vsub(vsub(a[k], b[3 - k]), s[k]));
        let new_b: [V; 4] = std::array::from_fn(|k| vsub(vsub(b[3 - k], a[k]), s[k]));
        for (k, v) in new_a.iter().enumerate() {
            st4(c, fwd.wrapping_add(0x10 * k as u32), *v);
        }
        // Row `r` of the backward block holds the result for `k = 3 - r`.
        for r in 0..4 {
            st4(
                c,
                bwd.wrapping_sub(0x30).wrapping_add(0x10 * r as u32),
                new_b[3 - r],
            );
        }
        fwd = fwd.wrapping_add(0x40);
        bwd = bwd.wrapping_sub(0x40);
    }
}

/// `void SNDENC_FilterStage2(src, dst)` (0x3bf8d0): four rounds over eight source quadwords
/// `q0..q7` (stride 0x80): pair sums `q0+q1, q2+q3, q4+q5, q6+q7` to `dst + 0..0x30`, the
/// running sums `prev+q0, q1+q2, q3+q4, q5+q6` to `dst + 0x100..0x130` (`prev` is the previous
/// round's `q7`, zero at first); `dst` advances 0x40.
pub fn sndenc_filter_stage2(c: &mut Cpu, mut src: u32, mut dst: u32) {
    let mut prev: V = [0; 4];
    for _ in 0..4 {
        let q: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x10 * k as u32)));
        for k in 0..4 {
            st4(
                c,
                dst.wrapping_add(0x10 * k as u32),
                vadd(q[2 * k], q[2 * k + 1]),
            );
        }
        st4(c, dst.wrapping_add(0x100), vadd(prev, q[0]));
        for k in 1..4 {
            st4(
                c,
                dst.wrapping_add(0x100 + 0x10 * k as u32),
                vadd(q[2 * k - 1], q[2 * k]),
            );
        }
        prev = q[7];
        src = src.wrapping_add(0x80);
        dst = dst.wrapping_add(0x40);
    }
}

/// `void SNDENC_FilterStage3(src, dst)` (0x3bf960): sixteen source quadwords `r0..r15`:
/// `r0` to `dst + 0x80`, the sums `r0+r1, r2+r3, .., r14+r15` to `dst + 0..0x70` and
/// `r1+r2, r3+r4, .., r13+r14` to `dst + 0x90..0xf0`; then `src + 0x100 + 0x20 k` (k = 0..8)
/// copied to `dst + 0x100 + 0x10 k`; then `v0..v7 = src + 0x110 + 0x20 k`: `v0` to `dst + 0x180`
/// and the sums `v0+v1 .. v6+v7` to `dst + 0x190..0x1f0`.
pub fn sndenc_filter_stage3(c: &mut Cpu, src: u32, dst: u32) {
    let r: [V; 16] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x10 * k as u32)));
    st4(c, dst.wrapping_add(0x80), r[0]);
    for k in 0..8 {
        st4(
            c,
            dst.wrapping_add(0x10 * k as u32),
            vadd(r[2 * k], r[2 * k + 1]),
        );
    }
    for k in 0..7 {
        st4(
            c,
            dst.wrapping_add(0x90 + 0x10 * k as u32),
            vadd(r[2 * k + 1], r[2 * k + 2]),
        );
    }
    let u: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x100 + 0x20 * k as u32)));
    for (k, v) in u.iter().enumerate() {
        st4(c, dst.wrapping_add(0x100 + 0x10 * k as u32), *v);
    }
    let v: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x110 + 0x20 * k as u32)));
    st4(c, dst.wrapping_add(0x180), v[0]);
    for k in 0..7 {
        st4(
            c,
            dst.wrapping_add(0x190 + 0x10 * k as u32),
            vadd(v[k], v[k + 1]),
        );
    }
}

/// `void SNDENC_FilterStage4(src, dst)` (0x3bfac0): a first block of eight quadwords
/// `q0..q7`: `q0` to `dst + 0x40`, `q0+q1, q2+q3, q4+q5, q6+q7` to `dst + 0..0x30`,
/// `q1+q2, q3+q4, q5+q6` to `dst + 0x50..0x70`; then three blocks (`src` and `dst` advance
/// 0x80): `q0, q2, q4, q6` to `dst + 0..0x30`, `q1` to `dst + 0x40` and `q1+q3, q3+q5, q5+q7`
/// to `dst + 0x50..0x70`.
pub fn sndenc_filter_stage4(c: &mut Cpu, mut src: u32, mut dst: u32) {
    let q: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x10 * k as u32)));
    st4(c, dst.wrapping_add(0x40), q[0]);
    for k in 0..4 {
        st4(
            c,
            dst.wrapping_add(0x10 * k as u32),
            vadd(q[2 * k], q[2 * k + 1]),
        );
    }
    for k in 0..3 {
        st4(
            c,
            dst.wrapping_add(0x50 + 0x10 * k as u32),
            vadd(q[2 * k + 1], q[2 * k + 2]),
        );
    }
    src = src.wrapping_add(0x80);
    dst = dst.wrapping_add(0x80);
    for _ in 0..3 {
        let q: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x10 * k as u32)));
        for k in 0..4 {
            st4(c, dst.wrapping_add(0x10 * k as u32), q[2 * k]);
        }
        st4(c, dst.wrapping_add(0x40), q[1]);
        for k in 0..3 {
            st4(
                c,
                dst.wrapping_add(0x50 + 0x10 * k as u32),
                vadd(q[2 * k + 1], q[2 * k + 3]),
            );
        }
        src = src.wrapping_add(0x80);
        dst = dst.wrapping_add(0x80);
    }
}

/// `void SNDENC_FilterStage5(src, dst)` (0x3bfb90): a first block `q0..q7`: `q0+q1, q2+q3, q0,
/// q1+q2, q4, q6, q5, q5+q7` to `dst + 0..0x70`; then three blocks (advancing 0x80): `q0, q2,
/// q1, q1+q3, q4, q6, q5, q5+q7`.
pub fn sndenc_filter_stage5(c: &mut Cpu, mut src: u32, mut dst: u32) {
    let q: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x10 * k as u32)));
    let first: [V; 8] = [
        vadd(q[0], q[1]),
        vadd(q[2], q[3]),
        q[0],
        vadd(q[1], q[2]),
        q[4],
        q[6],
        q[5],
        vadd(q[5], q[7]),
    ];
    for (k, v) in first.iter().enumerate() {
        st4(c, dst.wrapping_add(0x10 * k as u32), *v);
    }
    src = src.wrapping_add(0x80);
    dst = dst.wrapping_add(0x80);
    for _ in 0..3 {
        let q: [V; 8] = std::array::from_fn(|k| ld4(c, src.wrapping_add(0x10 * k as u32)));
        let rows: [V; 8] = [
            q[0],
            q[2],
            q[1],
            vadd(q[1], q[3]),
            q[4],
            q[6],
            q[5],
            vadd(q[5], q[7]),
        ];
        for (k, v) in rows.iter().enumerate() {
            st4(c, dst.wrapping_add(0x10 * k as u32), *v);
        }
        src = src.wrapping_add(0x80);
        dst = dst.wrapping_add(0x80);
    }
}

// --- Register adapters. ----------------------------------------------------------------------

fn a_install_dts(c: &mut Cpu) {
    adapt(c, e_install_dts)
}

fn e_install_dts(c: &mut Cpu, _: &Args) -> Done {
    sndenc_install_dts(c);
    Ok(Out::VOID)
}

fn a_dma_to_spr(c: &mut Cpu) {
    adapt(c, e_dma_to_spr)
}

fn e_dma_to_spr(c: &mut Cpu, a: &Args) -> Done {
    sndenc_dma_to_spr(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_dma_from_spr(c: &mut Cpu) {
    adapt(c, e_dma_from_spr)
}

fn e_dma_from_spr(c: &mut Cpu, a: &Args) -> Done {
    sndenc_dma_from_spr(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_write_header(c: &mut Cpu) {
    adapt(c, e_write_header)
}

fn e_write_header(c: &mut Cpu, _: &Args) -> Done {
    sndenc_write_header(c)?;
    Ok(Out::VOID)
}

fn a_analysis_filterbank(c: &mut Cpu) {
    adapt(c, e_analysis_filterbank)
}

fn e_analysis_filterbank(c: &mut Cpu, a: &Args) -> Done {
    sndenc_analysis_filterbank(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_encode_channel_mode1(c: &mut Cpu) {
    adapt(c, e_encode_channel_mode1)
}

fn e_encode_channel_mode1(c: &mut Cpu, a: &Args) -> Done {
    sndenc_encode_channel_mode1(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_pack_header_mode1(c: &mut Cpu) {
    adapt(c, e_pack_header_mode1)
}

fn e_pack_header_mode1(c: &mut Cpu, _: &Args) -> Done {
    sndenc_pack_header_mode1(c);
    Ok(Out::VOID)
}

fn a_encode_channel_mode2(c: &mut Cpu) {
    adapt(c, e_encode_channel_mode2)
}

fn e_encode_channel_mode2(c: &mut Cpu, a: &Args) -> Done {
    sndenc_encode_channel_mode2(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_pack_header_mode2(c: &mut Cpu) {
    adapt(c, e_pack_header_mode2)
}

fn e_pack_header_mode2(c: &mut Cpu, a: &Args) -> Done {
    sndenc_pack_header_mode2(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_encode_frame(c: &mut Cpu) {
    adapt(c, e_encode_frame)
}

fn e_encode_frame(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sndenc_encode_frame(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_copy_block(c: &mut Cpu) {
    if sndenc_copy_block(c, arg(c, 0), arg(c, 1), arg(c, 2)).is_ok() {
        ret(c);
    }
}

fn a_pcm_to_float(c: &mut Cpu) {
    if sndenc_pcm_to_float(c, arg(c, 0), arg(c, 1), arg(c, 2)).is_ok() {
        ret(c);
    }
}

fn a_window_filter4(c: &mut Cpu) {
    adapt(c, e_window_filter4)
}

fn e_window_filter4(c: &mut Cpu, a: &Args) -> Done {
    sndenc_window_filter4(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_window_filter6(c: &mut Cpu) {
    adapt(c, e_window_filter6)
}

fn e_window_filter6(c: &mut Cpu, a: &Args) -> Done {
    sndenc_window_filter6(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_window_filter8(c: &mut Cpu) {
    adapt(c, e_window_filter8)
}

fn e_window_filter8(c: &mut Cpu, a: &Args) -> Done {
    sndenc_window_filter8(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_filter_stage1(c: &mut Cpu) {
    adapt(c, e_filter_stage1)
}

fn e_filter_stage1(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage1(c, a.w(0));
    Ok(Out::VOID)
}

fn a_filter_stage2(c: &mut Cpu) {
    adapt(c, e_filter_stage2)
}

fn e_filter_stage2(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage2(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_filter_stage3(c: &mut Cpu) {
    adapt(c, e_filter_stage3)
}

fn e_filter_stage3(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage3(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_filter_stage4(c: &mut Cpu) {
    adapt(c, e_filter_stage4)
}

fn e_filter_stage4(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage4(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_filter_stage5(c: &mut Cpu) {
    adapt(c, e_filter_stage5)
}

fn e_filter_stage5(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage5(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

// --- Filter stages 6 to 10, the peak search, the quantizers (list `list-n5-sndenc-2`). -------

/// The coefficient table of the LFE decimating filter (13 floats).
const LFE_COEF: u32 = 0x0044_dd00;
/// The scale applied to the LFE samples before they are truncated to bytes (about 28.57).
const LFE_GAIN: FpuF32 = FpuF32(0x41e4_9249);

/// `a * b[lane]`: a VU multiply with a broadcast operand.
fn vmulb(a: V, b: V, lane: usize) -> V {
    std::array::from_fn(|i| float::mul(a[i], b[lane]).0)
}

/// Four consecutive quadwords.
fn rows4(c: &mut Cpu, at: u32) -> [V; 4] {
    std::array::from_fn(|k| ld4(c, at.wrapping_add(0x10 * k as u32)))
}

fn put4(c: &mut Cpu, at: u32, r: &[V; 4]) {
    for (k, v) in r.iter().enumerate() {
        st4(c, at.wrapping_add(0x10 * k as u32), *v);
    }
}

/// Four quadwords `stride` bytes apart.
fn put4_strided(c: &mut Cpu, at: u32, stride: u32, r: &[V; 4]) {
    for (k, v) in r.iter().enumerate() {
        st4(c, at.wrapping_add(stride.wrapping_mul(k as u32)), *v);
    }
}

fn add4(a: &[V; 4], b: &[V; 4]) -> [V; 4] {
    std::array::from_fn(|i| vadd(a[i], b[i]))
}

/// `hi[3 - i] - lo[3 - i]`: the reversed difference the second half of a stage computes.
fn rsub4(hi: &[V; 4], lo: &[V; 4]) -> [V; 4] {
    std::array::from_fn(|i| vsub(hi[3 - i], lo[3 - i]))
}

/// Row `i` times lane `i` of `k`.
fn scale4(r: &[V; 4], k: V) -> [V; 4] {
    std::array::from_fn(|i| vmulb(r[i], k, i))
}

/// `void SNDENC_FilterStage6(buf, coef)` (0x3bfc50): in place over four blocks of eight
/// quadwords `q0..q7` (0x80 bytes). The first block scales `q3, q5, q7` and `q0 + q1` by
/// `coef.x`, forms the sums and differences with `q2, q4, q6, q0` and scales the last pair by
/// `coef.z` and `coef.y`; the other three blocks scale `q1, q3, q5, q7` by `coef.x` and give
/// `q0 +- q1', q2 +- q3', q4 +- q5', q6 +- q7'` (sum first).
pub fn sndenc_filter_stage6(c: &mut Cpu, src: u32, coef: u32) {
    let k = ld4(c, coef);
    let q: [V; 8] = std::array::from_fn(|i| ld4(c, src.wrapping_add(0x10 * i as u32)));
    let s0 = vmulb(vadd(q[0], q[1]), k, 0);
    let s = [vmulb(q[3], k, 0), vmulb(q[5], k, 0), vmulb(q[7], k, 0)];
    let out: [V; 8] = [
        vmulb(vadd(q[0], s0), k, 2),
        vmulb(vsub(q[0], s0), k, 1),
        vadd(q[2], s[0]),
        vsub(q[2], s[0]),
        vadd(q[4], s[1]),
        vsub(q[4], s[1]),
        vadd(q[6], s[2]),
        vsub(q[6], s[2]),
    ];
    for (i, v) in out.iter().enumerate() {
        st4(c, src.wrapping_add(0x10 * i as u32), *v);
    }
    for blk in 1..4u32 {
        let at = src.wrapping_add(0x80 * blk);
        let q: [V; 8] = std::array::from_fn(|i| ld4(c, at.wrapping_add(0x10 * i as u32)));
        for j in 0..4usize {
            let s = vmulb(q[2 * j + 1], k, 0);
            st4(c, at.wrapping_add(0x20 * j as u32), vadd(q[2 * j], s));
            st4(
                c,
                at.wrapping_add(0x20 * j as u32 + 0x10),
                vsub(q[2 * j], s),
            );
        }
    }
}

/// `void SNDENC_FilterStage7(src, coef, out)` (0x3bfd60): four blocks of eight quadwords
/// (0x80 bytes) to four blocks of two row groups. The first block adds and subtracts the
/// pairs `(q0, q2), (q1, q3)` and scales the results by the four lanes of `coef[0]`, then
/// `q6, q7` by `coef[1].x, .y` and adds and subtracts them with `q4, q5`; the other blocks
/// scale `q2, q3, q6, q7` by `coef[1].x, .y, .x, .y` first and do the same adds.
pub fn sndenc_filter_stage7(c: &mut Cpu, src: u32, coef: u32, out: u32) {
    let k15 = ld4(c, coef);
    let k16 = ld4(c, coef.wrapping_add(0x10));
    for blk in 0..4u32 {
        let at = src.wrapping_add(0x80 * blk);
        let to = out.wrapping_add(0x80 * blk);
        let mut q: [V; 8] = std::array::from_fn(|i| ld4(c, at.wrapping_add(0x10 * i as u32)));
        let a = if blk == 0 {
            scale4(
                &[
                    vadd(q[0], q[2]),
                    vadd(q[1], q[3]),
                    vsub(q[3], q[1]),
                    vsub(q[2], q[0]),
                ],
                k15,
            )
        } else {
            q[2] = vmulb(q[2], k16, 0);
            q[3] = vmulb(q[3], k16, 1);
            [
                vadd(q[0], q[2]),
                vadd(q[1], q[3]),
                vsub(q[1], q[3]),
                vsub(q[0], q[2]),
            ]
        };
        q[6] = vmulb(q[6], k16, 0);
        q[7] = vmulb(q[7], k16, 1);
        put4(c, to, &a);
        let b = [
            vadd(q[4], q[6]),
            vadd(q[5], q[7]),
            vsub(q[5], q[7]),
            vsub(q[4], q[6]),
        ];
        put4(c, to.wrapping_add(0x40), &b);
    }
}

/// `void SNDENC_FilterStage8(src, coef, out)` (0x3bfe80): four blocks of eight quadwords
/// (0x80 bytes). Per block `out + 0` gets `(q0 + q4, .., q3 + q7)` and `out + 0x40` the
/// reversed differences `(q3 - q7, .., q0 - q4)`, each scaled by the four lanes of a
/// coefficient quad: block 0 uses `coef[0]` for the sums and `coef[1]` for the differences,
/// the others scale `q4..q7` by `coef[2]` first.
pub fn sndenc_filter_stage8(c: &mut Cpu, src: u32, coef: u32, out: u32) {
    let k15 = ld4(c, coef);
    let mut k16 = ld4(c, coef.wrapping_add(0x10));
    for blk in 0..4u32 {
        let at = src.wrapping_add(0x80 * blk);
        let to = out.wrapping_add(0x80 * blk);
        let lo = rows4(c, at);
        let hi = rows4(c, at.wrapping_add(0x40));
        if blk == 0 {
            put4(c, to, &scale4(&add4(&lo, &hi), k15));
            put4(c, to.wrapping_add(0x40), &scale4(&rsub4(&hi, &lo), k16));
            k16 = ld4(c, coef.wrapping_add(0x20));
        } else {
            let hi = scale4(&hi, k16);
            put4(c, to, &add4(&lo, &hi));
            put4(c, to.wrapping_add(0x40), &rsub4(&lo, &hi));
        }
    }
}

/// `void SNDENC_FilterStage9(src, coef, out)` (0x3bffa0): a straight-line butterfly. Four
/// pairs of row groups `lo = src + {0, 0x40}`, `hi = lo + 0x80`: `out + 0x00/0x40` get
/// `(lo + hi) * coef[0]/[1]` and `out + 0xc0/0x80` the reversed differences `hi - lo` times
/// `coef[3]/[2]`. Then the groups at `src + 0x100` and `src + 0x140`, each combined with the
/// group `0x80` bytes after it scaled by `coef[4]` (first) and `coef[5]` (second): sums to
/// `out + 0x100/0x140`, reversed differences to `out + 0x1c0/0x180`.
pub fn sndenc_filter_stage9(c: &mut Cpu, src: u32, coef: u32, out: u32) {
    let k0 = ld4(c, coef);
    let k3 = ld4(c, coef.wrapping_add(0x30));
    let lo = rows4(c, src);
    let hi = rows4(c, src.wrapping_add(0x80));
    put4(c, out, &scale4(&add4(&lo, &hi), k0));
    put4(c, out.wrapping_add(0xc0), &scale4(&rsub4(&hi, &lo), k3));
    let k1 = ld4(c, coef.wrapping_add(0x10));
    let k2 = ld4(c, coef.wrapping_add(0x20));
    let lo = rows4(c, src.wrapping_add(0x40));
    let hi = rows4(c, src.wrapping_add(0xc0));
    put4(c, out.wrapping_add(0x40), &scale4(&add4(&lo, &hi), k1));
    put4(c, out.wrapping_add(0x80), &scale4(&rsub4(&hi, &lo), k2));
    let k4 = ld4(c, coef.wrapping_add(0x40));
    let k5 = ld4(c, coef.wrapping_add(0x50));
    let g1 = scale4(&rows4(c, src.wrapping_add(0x180)), k4);
    let g2 = scale4(&rows4(c, src.wrapping_add(0x1c0)), k5);
    let a = rows4(c, src.wrapping_add(0x100));
    put4(c, out.wrapping_add(0x100), &add4(&a, &g1));
    put4(c, out.wrapping_add(0x1c0), &rsub4(&a, &g1));
    let b = rows4(c, src.wrapping_add(0x140));
    put4(c, out.wrapping_add(0x140), &add4(&b, &g2));
    put4(c, out.wrapping_add(0x180), &rsub4(&b, &g2));
}

/// `void SNDENC_FilterStage10(src, coef, out, stride)` (0x3c01a0): like stage 9, but every
/// output row goes `stride` bytes after the previous one (24 rows in all). Four sum groups
/// `(src + 0x40 g) + (src + 0x100 + 0x40 g)` scaled by `coef[g]`, then the reversed difference
/// of the last pair scaled by `coef[4]` and of the pair `src + 0x80`, `src + 0x180` by
/// `coef[5]`.
pub fn sndenc_filter_stage10(c: &mut Cpu, src: u32, coef: u32, out: u32, stride: u32) {
    let mut out = out;
    let step = stride.wrapping_mul(4);
    let mut last = ([[0; 4]; 4], [[0; 4]; 4]);
    for g in 0..4u32 {
        let k = ld4(c, coef.wrapping_add(0x10 * g));
        let lo = rows4(c, src.wrapping_add(0x40 * g));
        let hi = rows4(c, src.wrapping_add(0x100 + 0x40 * g));
        put4_strided(c, out, stride, &scale4(&add4(&lo, &hi), k));
        out = out.wrapping_add(step);
        last = (lo, hi);
    }
    let k = ld4(c, coef.wrapping_add(0x40));
    put4_strided(c, out, stride, &scale4(&rsub4(&last.1, &last.0), k));
    out = out.wrapping_add(step);
    let k = ld4(c, coef.wrapping_add(0x50));
    let hi = rows4(c, src.wrapping_add(0x180));
    let lo = rows4(c, src.wrapping_add(0x80));
    put4_strided(c, out, stride, &scale4(&rsub4(&hi, &lo), k));
}

/// `void SNDENC_FindSubbandPeaks(src, dst)` (0x3c03e0): six blocks of sixteen quadwords
/// (0x100 bytes). Each block gives four peaks, one per group of four quadwords: the largest
/// magnitude (the words with the sign bit cleared, compared as integers) of its sixteen
/// words. The peaks are stored as one quadword per block at `dst`.
pub fn sndenc_find_subband_peaks(c: &mut Cpu, src: u32, dst: u32) {
    for blk in 0..6u32 {
        let at = src.wrapping_add(0x100 * blk);
        let mut peaks: V = [0; 4];
        for (g, peak) in peaks.iter_mut().enumerate() {
            for m in 0..4u32 {
                let q = ld4(c, at.wrapping_add(0x40 * g as u32 + 0x10 * m));
                for w in q {
                    *peak = (*peak).max(w & 0x7fff_ffff);
                }
            }
        }
        st4(c, dst.wrapping_add(0x10 * blk), peaks);
    }
}

/// The sixteen floats at `src` times `scale` (the VU multiply), truncated to integers.
fn quantized(c: &mut Cpu, src: u32, scale: u32) -> [u32; 16] {
    let rows = rows4(c, src);
    std::array::from_fn(|k| float::to_fixed(float::mul(rows[k / 4][k % 4], scale).0, 0))
}

/// Eight 16-bit codes (already masked) as a quadword, the first in the lowest lane.
fn halves(codes: &[u32]) -> V {
    std::array::from_fn(|j| codes[2 * j] | codes[2 * j + 1] << 16)
}

/// Sixteen byte codes (already masked) as a quadword.
fn bytes(codes: &[u32; 16]) -> V {
    std::array::from_fn(|j| {
        codes[4 * j] | codes[4 * j + 1] << 8 | codes[4 * j + 2] << 16 | codes[4 * j + 3] << 24
    })
}

/// `void SNDENC_Quantize10(src, dst, scale)` (0x3c0564): the 16 floats at `src` times `scale`,
/// truncated, the low ten bits of each as 16-bit codes: two quadwords at `dst`.
pub fn sndenc_quantize10(c: &mut Cpu, src: u32, dst: u32, scale: u32) {
    let q = quantized(c, src, scale).map(|v| v & 0x3ff);
    st4(c, dst, halves(&q[..8]));
    st4(c, dst.wrapping_add(0x10), halves(&q[8..]));
}

/// `void SNDENC_Quantize8(src, dst, scale)` (0x3c05e0): the low byte of each truncated
/// product, one quadword at `dst`.
pub fn sndenc_quantize8(c: &mut Cpu, src: u32, dst: u32, scale: u32) {
    let q = quantized(c, src, scale).map(|v| v & 0xff);
    st4(c, dst, bytes(&q));
}

/// `void SNDENC_Quantize5(src, dst, scale)` (0x3c0640): the low five bits of each truncated
/// product as bytes, one quadword at `dst`.
pub fn sndenc_quantize5(c: &mut Cpu, src: u32, dst: u32, scale: u32) {
    let q = quantized(c, src, scale).map(|v| v & 0x1f);
    st4(c, dst, bytes(&q));
}

/// `void SNDENC_LfeDecimate(in, out, state, coef)` (0x3c06b0): the LFE channel's decimating
/// filter. 512 samples (`s16` at `input`) give eight floats at `out`: per sample a chain of
/// the FPU accumulator through the three two-stage delay lines (`state`, six floats, loaded
/// first and stored last) and the 13 coefficients; every 64th sample's result is an output.
/// The accumulator rounds as the FPU's `madd.s` does (product, then sum).
pub fn sndenc_lfe_decimate(c: &mut Cpu, input: u32, out: u32, state: u32, coef: u32) {
    let k: [FpuF32; 13] =
        std::array::from_fn(|i| FpuF32(c.lw(coef.wrapping_add(4 * i as u32)) as u32));
    let mut s: [FpuF32; 6] =
        std::array::from_fn(|i| FpuF32(c.lw(state.wrapping_add(4 * i as u32)) as u32));
    let zero = FpuF32::ZERO;
    let mut at = input;
    for n in 0..8u32 {
        let mut acc = zero;
        for _ in 0..64 {
            let x = FpuF32::from_i32(c.lh(at) as u32 as i32);
            at = at.wrapping_add(2);
            acc = FpuF32::madd(FpuF32::madd(k[0] * x, s[0], k[1]), s[1], k[2]);
            let y0 = acc + zero * zero;
            acc = FpuF32::madd(FpuF32::madd(acc, s[0], k[3]), s[1], k[4]);
            s[0] = s[1];
            s[1] = y0;
            acc = FpuF32::madd(FpuF32::madd(acc, s[2], k[5]), s[3], k[6]);
            let y1 = acc + zero * zero;
            acc = FpuF32::madd(FpuF32::madd(acc, s[2], k[7]), s[3], k[8]);
            s[2] = s[3];
            s[3] = y1;
            acc = FpuF32::madd(FpuF32::madd(acc, s[4], k[9]), s[5], k[10]);
            let y2 = acc + zero * zero;
            acc = FpuF32::madd(FpuF32::madd(acc, s[4], k[11]), s[5], k[12]);
            s[4] = s[5];
            s[5] = y2;
        }
        let y = acc + zero * zero;
        c.sw(out.wrapping_add(4 * n), y.0 as u64);
    }
    for (i, v) in s.iter().enumerate() {
        c.sw(state.wrapping_add(4 * i as u32), v.0 as u64);
    }
}

/// `void SNDENC_PutBits(value, n)` (0x3bcae8): append the low `n` bits of `value` to the bit
/// stream of the encoder state (bit position `u16` at `+6`, byte buffer `+8`), most
/// significant bit first within a byte, the bytes of a 16-bit pair swapped (`index ^ 1`); a
/// byte is cleared when its first bit is written. `n <= 0` writes nothing. The state is read
/// again every round, as the old body did.
pub fn sndenc_put_bits(c: &mut Cpu, value: u32, n: i32) {
    let sh = 32u32.wrapping_sub(n as u32) & 31;
    let bits = (value << sh) >> sh;
    if n <= 0 {
        return;
    }
    let mut left = n;
    loop {
        let st = state(c);
        let pos = rh(c, st + ST_BITPOS);
        let byte = (pos >> 3) ^ 1;
        let free = 8 - (rh(c, st + ST_BITPOS) & 7) as i32;
        let out = c.lw(st + ST_OUT) as u32;
        if free == 8 {
            c.sb(out.wrapping_add(byte), 0);
        }
        let take = free.min(left);
        let rest = left - take;
        let at = out.wrapping_add(byte);
        let old = rb(c, at);
        let new = old | ((bits >> (rest as u32 & 31)) << ((free - take) as u32 & 31));
        wb(c, at, new);
        left = rest;
        let st = state(c);
        let pos = rh(c, st + ST_BITPOS);
        c.sh(st + ST_BITPOS, pos.wrapping_add(take as u32) as u64);
        if left <= 0 {
            break;
        }
    }
}

/// `void SNDENC_EncodeLfe(int lfeInput, u8* idx, s8 out[8])` (0x3bd078): decimate the LFE input
/// into eight floats (in guest memory lent to `SNDENC_LfeDecimate`; the filter state is the six
/// floats at `state + 0x6c`), find the largest magnitude (the negated minimum joins the
/// maximum), store its scale index at `*idx` (the table lookup of [`scale_index`]) and the
/// eight samples times `28.57 / table[index]` truncated to bytes at `out`. The float compares,
/// the divide and the conversions are the FPU's (`FpuF32`).
pub fn sndenc_encode_lfe(c: &mut Cpu, input: u32, idx: u32, out: u32) -> R<()> {
    lend(c, 0x20, |c, buf| encode_lfe(c, input, idx, out, buf))
}

fn encode_lfe(c: &mut Cpu, input: u32, idx: u32, out: u32, buf: u32) -> R<()> {
    let st = state(c);
    call_lfe_decimate(c, input, buf, st.wrapping_add(0x6c), LFE_COEF)?;
    let samples: [FpuF32; 8] =
        std::array::from_fn(|k| FpuF32(c.lw(buf.wrapping_add(4 * k as u32)) as u32));
    let (mut max, mut min) = (FpuF32::ZERO, FpuF32::ZERO);
    for x in samples {
        if max.lt(x) {
            max = x;
        } else if x.lt(min) {
            min = x;
        }
    }
    if max.lt(-min) {
        max = -min;
    }
    let index = scale_index(c, max);
    wb(c, idx, index);
    let limit = c.lw(SCALE_TAB.wrapping_add(index << 2)) as u32 as i32;
    let scale = FpuF32::ONE.div(FpuF32::from_i32(limit)) * LFE_GAIN;
    for (k, x) in samples.iter().enumerate() {
        wb(c, out.wrapping_add(k as u32), (*x * scale).to_i32() as u32);
    }
    Ok(())
}

// --- Register adapters of this list. ---------------------------------------------------------

fn a_filter_stage6(c: &mut Cpu) {
    adapt(c, e_filter_stage6)
}

fn e_filter_stage6(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage6(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_filter_stage7(c: &mut Cpu) {
    adapt(c, e_filter_stage7)
}

fn e_filter_stage7(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage7(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_filter_stage8(c: &mut Cpu) {
    adapt(c, e_filter_stage8)
}

fn e_filter_stage8(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage8(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_filter_stage9(c: &mut Cpu) {
    adapt(c, e_filter_stage9)
}

fn e_filter_stage9(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage9(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_filter_stage10(c: &mut Cpu) {
    adapt(c, e_filter_stage10)
}

fn e_filter_stage10(c: &mut Cpu, a: &Args) -> Done {
    sndenc_filter_stage10(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_find_subband_peaks(c: &mut Cpu) {
    adapt(c, e_find_subband_peaks)
}

fn e_find_subband_peaks(c: &mut Cpu, a: &Args) -> Done {
    sndenc_find_subband_peaks(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_quantize10(c: &mut Cpu) {
    let scale = c.f[12];
    sndenc_quantize10(c, arg(c, 0), arg(c, 1), scale);
    ret(c);
}

fn a_quantize8(c: &mut Cpu) {
    let scale = c.f[12];
    sndenc_quantize8(c, arg(c, 0), arg(c, 1), scale);
    ret(c);
}

fn a_quantize5(c: &mut Cpu) {
    let scale = c.f[12];
    sndenc_quantize5(c, arg(c, 0), arg(c, 1), scale);
    ret(c);
}

fn a_lfe_decimate(c: &mut Cpu) {
    adapt(c, e_lfe_decimate)
}

fn e_lfe_decimate(c: &mut Cpu, a: &Args) -> Done {
    sndenc_lfe_decimate(c, a.w(0), a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_put_bits(c: &mut Cpu) {
    adapt(c, e_put_bits)
}

fn e_put_bits(c: &mut Cpu, a: &Args) -> Done {
    sndenc_put_bits(c, a.w(0), a.w(1) as i32);
    Ok(Out::VOID)
}

fn a_encode_lfe(c: &mut Cpu) {
    adapt(c, e_encode_lfe)
}

fn e_encode_lfe(c: &mut Cpu, a: &Args) -> Done {
    sndenc_encode_lfe(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// SNDENC_DmaToSpr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dma_to_spr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc968;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dma_to_spr)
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
        sndenc_dma_to_spr(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_PutBits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_put_bits(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bcae8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_put_bits)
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
        sndenc_put_bits(c, x0, x1 as i32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_EncodeLfe called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_encode_lfe(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bd078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_encode_lfe)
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
        let r = sndenc_encode_lfe(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_AnalysisFilterbank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_analysis_filterbank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bd220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_analysis_filterbank)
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
        let r = sndenc_analysis_filterbank(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_PackHeaderMode2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pack_header_mode2(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003be6e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pack_header_mode2)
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
        let r = sndenc_pack_header_mode2(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_CopyBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_copy_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bf3e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_copy_block)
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
        if sndenc_copy_block(c, x0, x1, x2).is_ok() {
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_PcmToFloat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pcm_to_float(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bf440;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pcm_to_float)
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
        if sndenc_pcm_to_float(c, x0, x1, x2).is_ok() {
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage1(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bf800;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage1)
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
        sndenc_filter_stage1(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bf8d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage2)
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
        sndenc_filter_stage2(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage3(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bf960;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage3)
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
        sndenc_filter_stage3(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage4(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bfac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage4)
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
        sndenc_filter_stage4(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage5 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage5(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bfb90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage5)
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
        sndenc_filter_stage5(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage6 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage6(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bfc50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage6)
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
        sndenc_filter_stage6(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage7 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage7(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bfd60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage7)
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
        sndenc_filter_stage7(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage8(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bfe80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage8)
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
        sndenc_filter_stage8(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage9 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage9(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bffa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage9)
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
        sndenc_filter_stage9(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FilterStage10 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_filter_stage10(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c01a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_filter_stage10)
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
        sndenc_filter_stage10(c, x0, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_FindSubbandPeaks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_find_subband_peaks(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c03e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_find_subband_peaks)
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
        sndenc_find_subband_peaks(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_DmaFromSpr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dma_from_spr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bca28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dma_from_spr)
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
        sndenc_dma_from_spr(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDENC_LfeDecimate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lfe_decimate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c06b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lfe_decimate)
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
        sndenc_lfe_decimate(c, x0, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_c930, a_install_dts, "SNDENC_InstallDts"),
    (0x003b_c968, a_dma_to_spr, "SNDENC_DmaToSpr"),
    (0x003b_ca28, a_dma_from_spr, "SNDENC_DmaFromSpr"),
    (0x003b_cba0, a_write_header, "SNDENC_WriteHeader"),
    (
        0x003b_d220,
        a_analysis_filterbank,
        "SNDENC_AnalysisFilterbank",
    ),
    (
        0x003b_d5b8,
        a_encode_channel_mode1,
        "SNDENC_EncodeChannelMode1",
    ),
    (0x003b_d9c0, a_pack_header_mode1, "SNDENC_PackHeaderMode1"),
    (
        0x003b_de08,
        a_encode_channel_mode2,
        "SNDENC_EncodeChannelMode2",
    ),
    (0x003b_e6e0, a_pack_header_mode2, "SNDENC_PackHeaderMode2"),
    (0x003b_f0f0, a_encode_frame, "SNDENC_EncodeFrame"),
    (0x003b_f3e0, a_copy_block, "SNDENC_CopyBlock"),
    (0x003b_f440, a_pcm_to_float, "SNDENC_PcmToFloat"),
    (0x003b_f4c0, a_window_filter4, "SNDENC_WindowFilter4"),
    (0x003b_f5a0, a_window_filter6, "SNDENC_WindowFilter6"),
    (0x003b_f6b0, a_window_filter8, "SNDENC_WindowFilter8"),
    (0x003b_f800, a_filter_stage1, "SNDENC_FilterStage1"),
    (0x003b_f8d0, a_filter_stage2, "SNDENC_FilterStage2"),
    (0x003b_f960, a_filter_stage3, "SNDENC_FilterStage3"),
    (0x003b_fac0, a_filter_stage4, "SNDENC_FilterStage4"),
    (0x003b_fb90, a_filter_stage5, "SNDENC_FilterStage5"),
    (0x003b_cae8, a_put_bits, "SNDENC_PutBits"),
    (0x003b_d078, a_encode_lfe, "SNDENC_EncodeLfe"),
    (0x003b_fc50, a_filter_stage6, "SNDENC_FilterStage6"),
    (0x003b_fd60, a_filter_stage7, "SNDENC_FilterStage7"),
    (0x003b_fe80, a_filter_stage8, "SNDENC_FilterStage8"),
    (0x003b_ffa0, a_filter_stage9, "SNDENC_FilterStage9"),
    (0x003c_01a0, a_filter_stage10, "SNDENC_FilterStage10"),
    (0x003c_03e0, a_find_subband_peaks, "SNDENC_FindSubbandPeaks"),
    (0x003c_0564, a_quantize10, "SNDENC_Quantize10"),
    (0x003c_05e0, a_quantize8, "SNDENC_Quantize8"),
    (0x003c_0640, a_quantize5, "SNDENC_Quantize5"),
    (0x003c_06b0, a_lfe_decimate, "SNDENC_LfeDecimate"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 40;
    /// Where the wrappers store what they read back (`v0`), and the copy of the scratchpad.
    const RES: u32 = DATA + 0x800;
    const SPR_COPY: u32 = DATA + 0x80000;
    const SPR: u32 = 0x7000_0000;
    /// The `CHCR` of DMA channels 9 (to the scratchpad) and 8 (from it), which the old bodies
    /// poll and start; the DMA model of the test machine runs their transfers.
    const CHCR_TO_SPR: u32 = 0x1000_d400;
    const CHCR_FROM_SPR: u32 = 0x1000_d000;

    // Fixture layout (all inside `DATA`).
    const ST: u32 = DATA + 0x1000; // encoder state
    const BLK: u32 = DATA + 0x1400; // six channel blocks, 0x100 apart
    const OUT: u32 = DATA + 0x2000; // output frame (0x1000)
    const TAB: u32 = DATA + 0x3000; // window and stage tables (0x2000)
    const BANDS: u32 = DATA + 0x9000; // the analysis output (0x700)
    const HIST: u32 = DATA + 0x10000; // six histories, 0x1000 apart
    const PCM: u32 = DATA + 0x20000; // six inputs, 0x400 apart
    const PTRS: u32 = DATA + 0x1f000; // the input pointer array
    const WK: u32 = DATA + 0x30000; // the work area (0x8000)

    /// Boundary run: a scrambled machine at `entry` (the generated twin needs `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[A0 + i][0] = sx(*v);
        }
    }

    fn put_floats(c: &mut Cpu, r: &mut Rng, at: u32, n: u32, range: f32) {
        for i in 0..n {
            let v = r.f32(range);
            c.bus.write32(at + 4 * i, v);
        }
    }

    fn put_edge_floats(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for i in 0..n {
            let v = r.edge_f32();
            c.bus.write32(at + 4 * i, v);
        }
    }

    /// The encoder state, its blocks, the output frame, the inputs and a work area in RAM.
    fn world(c: &mut Cpu, r: &mut Rng, mode: u32, nch: u32, n4: u32) {
        elf_image(c);
        fill(c, r, ST, 0x40);
        c.bus.write8(ST, mode as u8);
        c.bus.write8(ST + ST_CHANNELS, nch as u8);
        c.bus.write16(ST + ST_FRAME, n4 as u16);
        c.bus.write16(ST + ST_BITPOS, r.next_u32() as u16);
        c.bus.write32(ST + ST_OUT, OUT);
        for i in 0..24 {
            let w = r.f32(3.0) & 0x7fff_ffff;
            c.bus.write32(ST + ST_WEIGHTS + 4 * i, w);
        }
        for i in 0..6u32 {
            fill(c, r, BLK + 0x100 * i, 0x10);
            c.bus.write32(BLK + 0x100 * i, HIST + 0x1000 * i);
            c.bus.write32(ST + ST_BLOCKS + 4 * i, BLK + 0x100 * i);
            c.bus.write32(PTRS + 4 * i, PCM + 0x400 * i);
        }
        fill(c, r, OUT, 0x400);
        put_floats(c, r, HIST, 0x1800, 1.0);
        fill(c, r, PCM, 0x600);
        put_floats(c, r, TAB, 0x800, 1.0);
        put_floats(c, r, BANDS, 0x1c0, 1.0);
        c.bus.write32(STATE, ST);
        c.bus.write32(WORK, WK);
        // The work area: bands and transform buffers, the pointer block, the samples behind it.
        let scale = [0.5f32, 4.0, 100.0, 1000.0][(r.next_u32() % 4) as usize];
        put_floats(c, r, WK, 0xa00 / 4, scale);
        c.bus.write32(WK + W_SAMPLES, WK + 0xa40);
        c.bus.write32(WK + W_WINDOW, TAB);
        for (i, off) in [W_TAB1, W_TAB2, W_TAB3, W_TAB4, W_TAB5]
            .into_iter()
            .enumerate()
        {
            c.bus.write32(WK + off, TAB + 0x1000 + 0x100 * i as u32);
        }
        c.bus.write8(WK + W_IN_SPR, 0);
        put_floats(c, r, WK + 0xa40, 0x1000, 1.0);
    }

    // --- Hooks and DMA. ------------------------------------------------------------------

    /// Three words stored (the old values are random).
    #[test]
    fn install_dts_boundary() {
        run(a_install_dts, 0x003b_c930, 4, &|c, r, _| {
            for w in [HOOK_SIZES, HOOK_INIT, HOOK_ENCODE] {
                c.bus.write32(w, r.next_u32());
            }
        });
    }

    /// What a transfer left behind: the scratchpad, copied into RAM (the harness compares RAM).
    /// The channel registers are not compared: the old bodies leave their transfer's MADR, SADR
    /// and QWC there, the copies touch no register (#411).
    fn snapshot(c: &mut Cpu) {
        for k in 0..0x1000u32 {
            let v = c.bus.read32(SPR + 4 * k);
            c.bus.write32(SPR_COPY + 4 * k, v);
        }
    }

    fn dma_to_new(c: &mut Cpu) {
        a_dma_to_spr(c);
        snapshot(c);
    }

    fn dma_from_new(c: &mut Cpu) {
        a_dma_from_spr(c);
        snapshot(c);
    }

    fn dma_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, mem_first: bool) {
        c.bus.write32(CHCR_TO_SPR, 0);
        c.bus.write32(CHCR_FROM_SPR, 0);
        fill(c, r, DATA + 0x4000, 0x400);
        for k in 0..0x1000u32 {
            let v = r.next_u32();
            c.bus.write32(SPR + 4 * k, v);
        }
        let mem = DATA + 0x4000 + 0x100 * (seed % 8);
        // Every fifth seed starts near the end of the scratchpad, so longer counts wrap.
        let off = if seed % 5 == 4 {
            0x3f00 + (seed * 16) % 0x100
        } else {
            (seed * 16) % 0x3000
        };
        let spr = off | if seed % 3 == 0 { SPR } else { 0 };
        let flags = (r.next_u32() & !WAIT) | if seed % 2 == 0 { WAIT } else { 0 };
        // The game's counts (the window and stage tables, a history), small ones, none, and
        // one with bits above the 16-bit QWC register.
        const QWC: [u32; 8] = [0, 1, 4, 0x12, 0x40, 0x80, 0x1_0003, 0xffff_0002];
        let qwc = QWC[(seed / 2 % 8) as usize];
        if mem_first {
            args(c, &[mem, spr, qwc, flags]);
        } else {
            args(c, &[spr, mem, qwc, flags]);
        }
    }

    /// Both flag settings (the old body's wait after the start, which the copy no longer needs),
    /// the SPR address with and without the 0x70000000 bit, near the end of the scratchpad (the
    /// offset wraps), zero to 0x80 quadwords and counts with bits above the 16-bit QWC register;
    /// the old body runs on the test machine's DMA model, with the channel idle at entry (the
    /// model finishes at once, so the old "channel busy at entry" loop is not reachable and not
    /// reproduced: no transfer is ever in flight). RAM and the scratchpad (through its copy in
    /// RAM) are compared; the channel registers are not (#411).
    #[test]
    fn dma_to_spr_boundary() {
        run(dma_to_new, 0x003b_c968, SEEDS, &|c, r, seed| {
            dma_fixture(c, r, seed, true)
        });
    }

    #[test]
    fn dma_from_spr_boundary() {
        run(dma_from_new, 0x003b_ca28, SEEDS, &|c, r, seed| {
            dma_fixture(c, r, seed, false)
        });
    }

    // --- Header and packers. -------------------------------------------------------------

    /// Mode 1 and mode 2, zero to five channels, a random start bit position: the bit writer
    /// runs for real. All the loops and both tails are reached.
    #[test]
    fn write_header_boundary() {
        run(a_write_header, 0x003b_cba0, SEEDS, &|c, r, seed| {
            world(c, r, 1 + seed % 2, seed / 2 % 6, 0xe0)
        });
    }

    /// Zero to five channels (even and odd pairs, the pair rounding up), random scale factors
    /// (full bytes: the shifted halves overlap exactly as the old code's did).
    #[test]
    fn pack_header_mode1_boundary() {
        run(a_pack_header_mode1, 0x003b_d9c0, SEEDS, &|c, r, seed| {
            world(c, r, 1, seed % 6, 0xe0)
        });
    }

    /// Zero to five channels (odd and even blocks) and the LFE channel through the real
    /// `SNDENC_EncodeLfe`; random scale factors and random state, so the signed LFE codes
    /// take both signs.
    #[test]
    fn pack_header_mode2_boundary() {
        run(a_pack_header_mode2, 0x003b_e6e0, SEEDS, &|c, r, seed| {
            world(c, r, 2, seed % 6, 0xe0);
            args(c, &[PTRS]);
        });
    }

    // --- Channel encoders. ---------------------------------------------------------------

    /// Bands of four magnitudes (scale factors below and above the 4.0 split, both table
    /// branches), every channel block, the quantizers and the peak search for real.
    #[test]
    fn encode_channel_mode1_boundary() {
        run(a_encode_channel_mode1, 0x003b_d5b8, SEEDS, &|c, r, seed| {
            world(c, r, 1, 4, 0xe0);
            args(c, &[seed % 5]);
        });
    }

    #[test]
    fn encode_channel_mode2_boundary() {
        run(a_encode_channel_mode2, 0x003b_de08, SEEDS, &|c, r, seed| {
            world(c, r, 2, 5, 0xe0);
            args(c, &[seed % 5]);
        });
    }

    // --- Analysis and frame. -------------------------------------------------------------

    /// The work area in RAM or in the scratchpad (`seed / 4 % 4`: RAM, scratchpad with the DMA
    /// path, scratchpad with the PCM in the scratchpad, with the history in the scratchpad: the
    /// last two turn the DMA path off), all four filter lengths (4, 6 and 8 taps, and the
    /// default of 8).
    fn analysis_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let n4 = [0xe0, 0x160, 0x1e0, 0x100][(seed % 4) as usize];
        world(c, r, 1, 1, n4);
        let variant = seed / 4 % 4;
        let (mut pcm, mut hist) = (PCM, HIST);
        if variant != 0 {
            // The work area (pointers, buffers, samples) in the scratchpad.
            for k in 0..0x1000u32 {
                let v = r.f32(1.0);
                c.bus.write32(SPR + 4 * k, v);
            }
            c.bus.write32(WORK, SPR);
            c.bus.write32(SPR + W_SAMPLES, SPR + 0xe40);
            c.bus.write32(SPR + W_WINDOW, TAB);
            for (i, off) in [W_TAB1, W_TAB2, W_TAB3, W_TAB4, W_TAB5]
                .into_iter()
                .enumerate()
            {
                c.bus.write32(SPR + off, TAB + 0x1000 + 0x100 * i as u32);
            }
            c.bus.write8(SPR + W_IN_SPR, 1);
            match variant {
                2 => {
                    pcm = SPR + 0x3000;
                    for k in 0..0x100u32 {
                        c.bus.write32(pcm + 4 * k, r.next_u32());
                    }
                }
                3 => hist = SPR + 0x3400,
                _ => {}
            }
        }
        args(c, &[pcm, BANDS, hist]);
    }

    fn analysis_new(c: &mut Cpu) {
        a_analysis_filterbank(c);
        snapshot(c);
    }

    #[test]
    fn analysis_filterbank_boundary() {
        run(analysis_new, 0x003b_d220, SEEDS, &|c, r, seed| {
            analysis_fixture(c, r, seed)
        });
    }

    fn frame_new(c: &mut Cpu) {
        a_encode_frame(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES + 0x100, v);
        snapshot(c);
    }

    /// Events deliver nothing (the old body's loop heads check them; the typed side has none):
    /// the hardware the encoder touches (the scratchpad DMA, the clock) may make one due, and
    /// the machine's delivery would unwind the old body at a loop head. A run past the cycle
    /// budget still fails.
    fn no_event(c: &mut Cpu) -> bool {
        let budget = crate::difftest::cycle_budget();
        assert!(
            c.cycles < budget,
            "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
            c.cycles,
            c.pc
        );
        c.next_event = budget;
        false
    }

    /// Mode 1 and 2, one to five channels, all four filter lengths (the fourth takes the
    /// default table of the scratchpad path and none in RAM), the work area in RAM or in the
    /// scratchpad, a repeated output (no header rewrite), an odd output and a misaligned input
    /// (both `-3` exits), an unaligned `buf`.
    #[test]
    fn encode_frame_boundary() {
        run(frame_new, 0x003b_f0f0, 72, &|c, r, seed| {
            c.hooks.event = no_event;
            let mode = 1 + seed % 2;
            let n4 = [0xe0, 0x160, 0x1e0, 0x100][(seed / 2 % 4) as usize];
            let nch = 1 + seed / 8 % 5;
            world(c, r, mode, nch, n4);
            let spr = seed / 3 % 2 == 1;
            let out = if seed % 13 == 12 { OUT + 1 } else { OUT };
            let known = if seed % 5 == 4 { out } else { 0 };
            c.bus.write32(ST + ST_OUT, known);
            if seed % 11 == 10 {
                let k = r.next_u32() % 5;
                c.bus.write32(PTRS + 4 * k, PCM + 0x400 * k + 8);
            }
            let buf = if spr {
                SPR + 0x10 * (seed % 2)
            } else {
                WK + seed % 16
            };
            args(c, &[PTRS, out, buf]);
        });
    }

    // --- Copies and the VU0 stages. ------------------------------------------------------

    /// One to four blocks of 128 bytes, a count that is not a multiple of 32 (the remainder is
    /// ignored), aligned and unaligned addresses (the quadword access masks them), and a
    /// destination overlapping the source (each block is read whole before it is written).
    #[test]
    fn copy_block_boundary() {
        run(a_copy_block, 0x003b_f3e0, SEEDS, &|c, r, seed| {
            fill(c, r, DATA + 0x4000, 0x400);
            let src = DATA + 0x4000 + 4 * (seed % 5);
            let dst = match seed / 5 % 3 {
                0 => DATA + 0x6000,
                1 => src + 0x40,
                _ => src + 0x90,
            };
            args(c, &[src, dst, 32 * (1 + seed % 4) + seed / 7 % 32]);
        });
    }

    /// One to four blocks, random 16-bit samples of both signs and the extremes, a count with
    /// a remainder.
    #[test]
    fn pcm_to_float_boundary() {
        run(a_pcm_to_float, 0x003b_f440, SEEDS, &|c, r, seed| {
            fill(c, r, DATA + 0x4000, 0x400);
            for k in 0..8u32 {
                let w = [0x8000_7fff, 0xffff_0001, 0][(k % 3) as usize];
                c.bus.write32(DATA + 0x4000 + 4 * k, w);
            }
            args(
                c,
                &[
                    DATA + 0x4000 + 8 * (seed % 3),
                    DATA + 0x6000,
                    16 * (1 + seed % 4) + seed / 5 % 16,
                ],
            );
        });
    }

    fn window_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put_edge_floats(c, r, DATA + 0x4000, 0x400);
        put_edge_floats(c, r, DATA + 0x6000, 0x400);
        fill(c, r, DATA + 0x8000, 0x100);
        // Half the seeds with sane values, so the products do not all clamp.
        if seed % 2 == 0 {
            put_floats(c, r, DATA + 0x4000, 0x400, 2.0);
            put_floats(c, r, DATA + 0x6000, 0x400, 2.0);
        }
        args(c, &[DATA + 0x4000, DATA + 0x6000, DATA + 0x8000]);
    }

    /// Sane and edge-case floats (zeros, denormals, exponent 255, large values).
    #[test]
    fn window_filter4_boundary() {
        run(a_window_filter4, 0x003b_f4c0, SEEDS, &|c, r, seed| {
            window_fixture(c, r, seed)
        });
    }

    #[test]
    fn window_filter6_boundary() {
        run(a_window_filter6, 0x003b_f5a0, SEEDS, &|c, r, seed| {
            window_fixture(c, r, seed)
        });
    }

    #[test]
    fn window_filter8_boundary() {
        run(a_window_filter8, 0x003b_f6b0, SEEDS, &|c, r, seed| {
            window_fixture(c, r, seed)
        });
    }

    /// A stage buffer pair: random floats (sane or edge) at `src`, the output area random too
    /// (unwritten bytes are compared); every fifth seed lets the output overlap the input.
    fn stage_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, two: bool) {
        let src = DATA + 0x4000;
        if seed % 2 == 0 {
            put_floats(c, r, src, 0x400, 100.0);
        } else {
            put_edge_floats(c, r, src, 0x400);
        }
        fill(c, r, DATA + 0x6000, 0x400);
        if two {
            let dst = if seed % 5 == 4 {
                src + 0x10 * (1 + r.next_u32() % 16)
            } else {
                DATA + 0x6000
            };
            args(c, &[src, dst]);
        } else {
            args(c, &[src]);
        }
    }

    #[test]
    fn filter_stage1_boundary() {
        run(a_filter_stage1, 0x003b_f800, SEEDS, &|c, r, seed| {
            stage_fixture(c, r, seed, false)
        });
    }

    #[test]
    fn filter_stage2_boundary() {
        run(a_filter_stage2, 0x003b_f8d0, SEEDS, &|c, r, seed| {
            stage_fixture(c, r, seed, true)
        });
    }

    #[test]
    fn filter_stage3_boundary() {
        run(a_filter_stage3, 0x003b_f960, SEEDS, &|c, r, seed| {
            stage_fixture(c, r, seed, true)
        });
    }

    #[test]
    fn filter_stage4_boundary() {
        run(a_filter_stage4, 0x003b_fac0, SEEDS, &|c, r, seed| {
            stage_fixture(c, r, seed, true)
        });
    }

    #[test]
    fn filter_stage5_boundary() {
        run(a_filter_stage5, 0x003b_fb90, SEEDS, &|c, r, seed| {
            stage_fixture(c, r, seed, true)
        });
    }

    // --- List n5-sndenc-2: stages 6 to 10, peaks, quantizers, LFE, bit writer. ---------------

    /// A stage with a coefficient block: floats at `src` (sane or edge), coefficients at
    /// `DATA + 0x5000`, a random output area; every fifth seed lets the output overlap the
    /// input. `stride` gives stage 10's stride (small ones make its rows overlap).
    fn stage3_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, stride: bool) {
        let (src, coef) = (DATA + 0x4000, DATA + 0x5000);
        if seed % 2 == 0 {
            put_floats(c, r, src, 0x200, 100.0);
            put_floats(c, r, coef, 0x40, 2.0);
        } else {
            put_edge_floats(c, r, src, 0x200);
            put_edge_floats(c, r, coef, 0x40);
        }
        fill(c, r, DATA + 0x6000, 0x600);
        let out = if seed % 5 == 4 {
            src + 0x10 * (1 + r.next_u32() % 16)
        } else {
            DATA + 0x6000
        };
        if stride {
            let st = [0x10, 0x20, 0x40, 0x100][(seed / 2 % 4) as usize];
            args(c, &[src, coef, out, st]);
        } else {
            args(c, &[src, coef, out]);
        }
    }

    /// Sane and edge floats; the coefficient quad may overlap the buffer (every fifth seed),
    /// it is read before the first store.
    #[test]
    fn filter_stage6_boundary() {
        run(a_filter_stage6, 0x003b_fc50, SEEDS, &|c, r, seed| {
            stage_fixture(c, r, seed, true)
        });
    }

    #[test]
    fn filter_stage7_boundary() {
        run(a_filter_stage7, 0x003b_fd60, SEEDS, &|c, r, seed| {
            stage3_fixture(c, r, seed, false)
        });
    }

    #[test]
    fn filter_stage8_boundary() {
        run(a_filter_stage8, 0x003b_fe80, SEEDS, &|c, r, seed| {
            stage3_fixture(c, r, seed, false)
        });
    }

    #[test]
    fn filter_stage9_boundary() {
        run(a_filter_stage9, 0x003b_ffa0, SEEDS, &|c, r, seed| {
            stage3_fixture(c, r, seed, false)
        });
    }

    /// The four strides (rows 16 bytes apart overlap each other's neighbours' stores in order).
    #[test]
    fn filter_stage10_boundary() {
        run(a_filter_stage10, 0x003c_01a0, SEEDS, &|c, r, seed| {
            stage3_fixture(c, r, seed, true)
        });
    }

    /// Random words (sign bits set and clear) in six blocks; the peaks of every group.
    #[test]
    fn find_subband_peaks_boundary() {
        run(a_find_subband_peaks, 0x003c_03e0, SEEDS, &|c, r, seed| {
            fill(c, r, DATA + 0x4000, 0x180);
            if seed % 2 == 1 {
                // Small magnitudes with the sign bit random: the maxima differ per group.
                for k in 0..0x180u32 {
                    let v = (r.next_u32() % 1000) | (r.next_u32() & 0x8000_0000);
                    c.bus.write32(DATA + 0x4000 + 4 * k, v);
                }
            }
            fill(c, r, DATA + 0x6000, 0x40);
            args(c, &[DATA + 0x4000, DATA + 0x6000]);
        });
    }

    /// 16 floats (sane, large or edge cases that saturate the conversion), a scale in `f12`
    /// of every kind (small, large, edge), an aligned and an unaligned destination.
    fn quantize_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        match seed % 3 {
            0 => put_floats(c, r, DATA + 0x4000, 16, 5.0),
            1 => put_floats(c, r, DATA + 0x4000, 16, 2000.0),
            _ => put_edge_floats(c, r, DATA + 0x4000, 16),
        }
        c.f[12] = match seed / 3 % 4 {
            0 => r.f32(300.0),
            1 => r.f32(0.01),
            2 => r.edge_f32(),
            _ => r.f32(1.0e6),
        };
        fill(c, r, DATA + 0x6000, 0x40);
        args(c, &[DATA + 0x4000, DATA + 0x6000 + 4 * (seed % 3)]);
    }

    #[test]
    fn quantize10_boundary() {
        run(a_quantize10, 0x003c_0564, 48, &|c, r, seed| {
            quantize_fixture(c, r, seed)
        });
    }

    #[test]
    fn quantize8_boundary() {
        run(a_quantize8, 0x003c_05e0, 48, &|c, r, seed| {
            quantize_fixture(c, r, seed)
        });
    }

    #[test]
    fn quantize5_boundary() {
        run(a_quantize5, 0x003c_0640, 48, &|c, r, seed| {
            quantize_fixture(c, r, seed)
        });
    }

    /// 512 samples of 16 bits in several amplitudes (silence, small, full scale), sane or
    /// edge coefficients and filter state (denormals, exponent 255, zeros); the state and the
    /// eight outputs are compared through RAM.
    #[test]
    fn lfe_decimate_boundary() {
        run(a_lfe_decimate, 0x003c_06b0, SEEDS, &|c, r, seed| {
            let amp = [0u32, 3, 400, 32767][(seed % 4) as usize];
            for k in 0..0x200u32 {
                let v = if amp == 0 {
                    0
                } else {
                    (r.next_u32() % (2 * amp + 1)) as i32 - amp as i32
                };
                c.bus.write16(DATA + 0x4000 + 2 * k, v as u16);
            }
            if seed % 3 == 2 {
                put_edge_floats(c, r, DATA + 0x5000, 13);
                put_edge_floats(c, r, DATA + 0x6100, 6);
            } else {
                put_floats(c, r, DATA + 0x5000, 13, 1.0);
                put_floats(c, r, DATA + 0x6100, 6, 100.0);
            }
            fill(c, r, DATA + 0x6000, 0x10);
            args(
                c,
                &[DATA + 0x4000, DATA + 0x6000, DATA + 0x6100, DATA + 0x5000],
            );
        });
    }

    /// Bit counts below one, of one, a byte and across bytes, 32 and above (the old shifts
    /// wrap), at byte-aligned positions (the byte is cleared first) and at others, odd and
    /// even byte indexes.
    #[test]
    fn put_bits_boundary() {
        run(a_put_bits, 0x003b_cae8, 72, &|c, r, seed| {
            world(c, r, 1, 2, 0xe0);
            const N: [i32; 12] = [-3, 0, 1, 5, 8, 9, 16, 24, 31, 32, 33, 40];
            let n = N[(seed % 12) as usize];
            let pos = r.next_u32() % 0x4000;
            let pos = if seed / 12 % 3 == 0 { pos & !7 } else { pos };
            c.bus.write16(ST + ST_BITPOS, pos as u16);
            let v = if seed / 12 % 2 == 0 {
                r.next_u32()
            } else {
                u32::MAX
            };
            args(c, &[v, n as u32]);
        });
    }

    /// The LFE input in four amplitudes (silence with a zero filter state takes the table of
    /// small maxima; full scale takes the logarithmic estimate), both signs of the extremes
    /// (the negated minimum joins the maximum), random filter state; the real
    /// `SNDENC_LfeDecimate` runs. The index byte and the eight output bytes are compared.
    #[test]
    fn encode_lfe_boundary() {
        run(a_encode_lfe, 0x003b_d078, SEEDS, &|c, r, seed| {
            world(c, r, 2, 5, 0xe0);
            let amp = [0u32, 2, 3000, 32767][(seed % 4) as usize];
            for k in 0..0x200u32 {
                let v = if amp == 0 {
                    0
                } else {
                    (r.next_u32() % (2 * amp + 1)) as i32 - amp as i32
                };
                c.bus.write16(PCM + 2 * k, v as u16);
            }
            if amp == 0 {
                for k in 0..6u32 {
                    c.bus.write32(ST + 0x6c + 4 * k, 0);
                }
            } else {
                put_floats(c, r, ST + 0x6c, 6, 50.0);
            }
            fill(c, r, DATA + 0x4000, 8);
            args(c, &[PCM, DATA + 0x4000, DATA + 0x4010]);
        });
    }
}
