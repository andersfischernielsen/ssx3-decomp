//! The SND library's core API, native (`docs/plans/single-loop.md`, cluster n5, list
//! `list-n5-snd-1`): the driver tick and its channel stepping, the voice release scan, the
//! per-channel pitch / volume / pan application, the SPU reverb and memory setup, the callback
//! tables, the small allocator and random generator, and the 32/64-bit helpers.
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The driver state stays in guest RAM where the register-level
//! sound code still reads it: the state block at `0x50a8e8` ([`STATE`]), the second block at
//! `0x50ad00` ([`SYNC`]: its voice parameter table pointer, the SPU window words, the per-voice
//! gain table), and the channel table (`0x8c` bytes per channel), all through named offsets.
//! The settings at the start of the state block (the options record and the saved settings) are
//! typed state ([`crate::snd_state`]), adopted by the first `SND_GetConfig` or by `SND_Init`.
//!
//! Calls into code that is still register-level stay `gcall`s by address (the per-channel
//! helpers, `SND_ChannelRelease`, the pan lookups, `SND_EeVoiceSet*`, `__muldi3`, the tick
//! callbacks, and the functions of this unit that call each other), so the call logs match the
//! old bodies'. Buffers a register-level callee fills (the cursor of `SND_NextHandleChannel`, the
//! pan gain pair) are lent below `sp` (`scratch::lend`) for the duration of the call.
//!
//! Audio arithmetic: floats go through [`FpuF32`] (PS2 rounding) wherever the result reaches
//! guest memory, integers exactly as the old bodies did (including the signed/unsigned byte
//! loads: `lb` for the callback index and the segment counts, `lbu` elsewhere).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register garbage (the scratch values the old bodies left in `v0`, `a1`.. and `f0`..). The
//! values the old bodies left in argument registers for their callees are not passed on either
//! (`gcall` zeroes them; the boundary oracle ignores trailing zero arguments).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, vu0_scratch};
use crate::snd_state::{
    self, SndOptions, max_banks, output_channels, output_lfe, output_rate, output_rate_iop,
    read_set, read_settings, render_mode, route_main_fx_to_iop, spdif_mode, speaker_angle,
    voices_iop, voices_spu, with_set, with_settings,
};
use crate::waits::{At, MAX_WAIT, pass, pass_scanline, time_to_event};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::{SifRpc, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Time};
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// The native EE mixer, DSP node graph and decoders (`docs/porting/sound-native.md`): one
// [`mixer::Mixer`] in `c.state`, a node arena ([`graph::Graph`]) with an enum of node kinds
// instead of guest function pointers, and owned buffers instead of driver heap blocks.
pub mod eaxa;
pub mod filters;
pub mod graph;
pub mod mixer;
pub mod pcm16;
pub mod state;
pub mod stretch;
pub mod utk;

/// A sample buffer of the chain (floats as the PS2 FPU holds them).
pub type Buf = [FpuF32];

/// The C++ `UNPACKINITPARAMS` block `SND_EeVoiceStart` hands a decoder's start function, by
/// offset (the meaning of each word depends on the format; see the decoders).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecoderParams {
    pub w00: u32,
    pub w04: u32,
    pub w08: u32,
    pub w0c: u32,
    pub w10: u32,
    pub w14: u32,
    /// +0x18: 1 (16-bit output).
    pub out16: u32,
    /// +0x1c: the mixer voice.
    pub voice: u32,
    /// +0x20: the resampler mode byte.
    pub resample_mode: u32,
    /// +0x24: the platform version (and the order byte of every node).
    pub version: u32,
}

/// Which of a format's three decoders: a one-shot sample, a looped sample or a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Mem,
    Loop,
    Stream,
}

/// A voice's decoder, the first node of its chain.
pub enum Decoder {
    Utk(Box<utk::UtkVoice>),
    Eaxa(Box<eaxa::EaxaVoice>),
    Pcm16(pcm16::Pcm16Voice),
}

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const TICK_STUB: u32 = 0x003c_2438;
const PAN_FIX_QUADRANT: u32 = 0x003c_3780;

// --- Guest data. -------------------------------------------------------------------------------

/// The driver state block (`SNDGLOBALSTATE`, `0x510000 - 0x5718`).
const STATE: u32 = 0x0050_a8e8;
/// The second block (`SNDDRV_state`, `0x510000 - 0x5300`).
const SYNC: u32 = 0x0050_ad00;
/// `float[voice][8]`: per-voice output gains, 32 bytes per voice (`SYNC + 0xe98`).
const GAINS: u32 = 0x0050_bb98;
/// The sound heap state's pointer (`STATE + 0x234`).
const HEAP_PTR: u32 = STATE + ST_HEAP;
/// The random generator's six words.
const RAND: u32 = 0x0050_ac50;
/// The kind-8 effect bus record (gains at `+0xc` and `+0x10`).
const FX_BUS: u32 = 0x0050_ab08;
/// `u32[mode]`: the SPU reverb work area sizes.
const REVERB_WORK_TABLE: u32 = 0x0044_dd48;
/// The speaker layouts: `{ s16 angle; s16 level; }[layout][6]`, `0x18` bytes a layout.
const LAYOUTS: u32 = 0x0050_ab20;
const LAYOUT_LEVELS: u32 = LAYOUTS + 2;
const LAYOUT_SIZE: u32 = 0x18;
/// `u8[256]`: the fraction of a semitone step (`(2^(i/256) - 1) * 256`).
const CENTS_TABLE: u32 = 0x0044_c480;

// State block fields.
#[cfg(test)]
const ST_EE_RATE: u32 = 0x2a;
#[cfg(test)]
const ST_IOP_RATE: u32 = 0x2c;
#[cfg(test)]
/// The EE voice base (subtracted after `ST_COUNT_A`); also the second channel group's count.
const ST_COUNT_B: u32 = 0x2f;
#[cfg(test)]
/// The first voice number of the IOP block; also the first channel group's count.
const ST_COUNT_A: u32 = 0x30;
#[cfg(test)]
const ST_SPEAKERS: u32 = 0x47;
#[cfg(test)]
const ST_AUX_SENDS: u32 = 0x48;
#[cfg(test)]
/// SPU output mode; 2 drives a second voice block (`+0x18`).
const ST_OUTPUT_MODE: u32 = 0x49;
const ST_INSTALLED: u32 = 0x174;
const ST_TICK_CBS: u32 = 0x177;
const ST_EVENT_CBS: u32 = 0x179;
const ST_CHANNEL_COUNT: u32 = 0x17e;
const ST_TICKS: u32 = 0x180;
const ST_TICK_CB_TABLE: u32 = 0x184;
const ST_EVENT_CB_TABLE: u32 = 0x1c8;
const ST_CHANNELS: u32 = 0x1f0;
const ST_REVERB_DEPTH: u32 = 0x224;
const ST_REVERB_DELAY: u32 = 0x228;
const ST_HEAP: u32 = 0x234;

// Second block fields.
/// The voice parameter table pointer (SPU: 8 bytes a voice; IOP: 16 bytes at `+0x1a4`), also
/// the status table the IOP fills (keys at `+0x20` / `+0x1a0`).
const SY_PARAMS: u32 = 0xcb0;
const SY_SPU_START: u32 = 0x1a9a;
const SY_SPU_END: u32 = 0x1a9c;
const SY_REVERB_WORK: u32 = 0x1a9e;
/// Last key seen per voice of each group (8-byte slots: key, remaining).
const SEEN_A: u32 = 0x83c;
const SEEN_B: u32 = 0x9bc;
const KEY_A: u32 = 0x20;
const KEY_B: u32 = 0x1a0;
/// Output mode 2: the mirror voice of voice `v` is `v + 0x18`.
const MIRROR: u32 = 0x18;

// Channel fields (`CHANPUB`, 0x8c bytes).
const CH_SIZE: u32 = 0x8c;
/// `s16[]`: the channel's voice numbers.
const CH_VOICES: u32 = 0x04;
const CH_ANGLE: u32 = 0x1c;
/// `u16`: pitch (4.12 relative to the output rate).
const CH_PITCH: u32 = 0x20;
const CH_VOICE_COUNT: u32 = 0x23;
/// `u16`: render mode flags.
const CH_FLAGS: u32 = 0x24;
const CH_STOP: u32 = 0x28;
const CH_SWEEP_STEP: u32 = 0x30;
const CH_SWEEP_TARGET: u32 = 0x34;
const CH_SWEEP: u32 = 0x38;
const CH_ENV_STEP: u32 = 0x3c;
const CH_ENV_LEVEL: u32 = 0x40;
const CH_ENV_TICKS: u32 = 0x44;
/// `float`: final volume.
const CH_VOLUME: u32 = 0x48;
const CH_VOICE_ANGLES: u32 = 0x50;
const CH_ENV_SEGMENTS: u32 = 0x5c;
const CH_ENV_SEGMENT: u32 = 0x5d;
/// `s8`: the dry level.
const CH_PAN: u32 = 0x5f;
const CH_SEND: u32 = 0x62;
const CH_VOL_LFO_LEN: u32 = 0x65;
const CH_PITCH_LFO_LEN: u32 = 0x66;
const CH_VOL_LFO_POS: u32 = 0x67;
const CH_PITCH_LFO_POS: u32 = 0x68;
const CH_ALLOCATED: u32 = 0x69;
const CH_ENV_TABLE: u32 = 0x6c;
const CH_VOL_LFO: u32 = 0x78;
const CH_PITCH_LFO: u32 = 0x7c;
const CH_PITCH_CACHE: u32 = 0x86;
const CH_PITCH_SCALE: u32 = 0x8a;

/// Render flag: SPU voices.
const F_SPU: u32 = 0x8;
/// Render flag: IOP DSP voices.
const F_IOP: u32 = 0x100;
/// Channel flag: pan by the smooth lookup table (instead of the gain tables).
const F_SMOOTH: u32 = 0x40;

/// `1/sqrt(2)`: the mono gain of both sides.
const HALF_POWER: u32 = 0x3f35_04f4;
/// `32767.0`.
const FULL_SCALE: FpuF32 = FpuF32(0x46ff_fe00);
/// `1.0`.
const ONE: u32 = 0x3f80_0000;
/// `127.0`, the 7-bit volume scale.
const VOL_SCALE: FpuF32 = FpuF32(0x42fe_0000);
/// `1/127`.
const INV_127: FpuF32 = FpuF32(0x3c01_0204);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

/// A signed byte (`lb`).
fn rds8(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i8 as i32
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

/// A signed halfword (`lh`).
fn rds16(c: &mut Cpu, a: u32) -> i32 {
    c.lh(a) as i16 as i32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// The channel record of `index` (`channels + index * 0x8c`).
fn chan_addr(c: &mut Cpu, index: u32) -> u32 {
    rd32(c, STATE + ST_CHANNELS).wrapping_add(index.wrapping_mul(CH_SIZE))
}

/// The gain block of voice `voice` (an `int`, taken as a 32-bit address offset).
fn gain_block(voice: i32) -> u32 {
    GAINS.wrapping_add((voice as u32) << 5)
}

/// `div` on 32-bit values as the hardware answers (a zero divisor gives `n < 0 ? 1 : -1`).
fn div_i32(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

// --- Callback tables. --------------------------------------------------------------------------

/// `void SND_AddTickCallback(void (*cb)())` (0x3b5910): append `cb` to the per-tick callback
/// table (`STATE + 0x184`, count at `+0x177`), only when the subsystem is installed. The slot
/// is addressed by the signed byte count (`lb`), the new count is the unsigned one plus one.
pub fn add_tick_callback(c: &mut Cpu, cb: u32) {
    if rds8(c, STATE + ST_INSTALLED) == 0 {
        return;
    }
    let slot = rds8(c, STATE + ST_TICK_CBS) as u32;
    let at = STATE.wrapping_add(slot << 2).wrapping_add(ST_TICK_CB_TABLE);
    wr32(c, at, cb);
    let n = rd8(c, STATE + ST_TICK_CBS).wrapping_add(1);
    wr8(c, STATE + ST_TICK_CBS, n);
}

/// `void SND_AddEventCallback(void (*cb)())` (0x3b5a28): as [`add_tick_callback`], for the
/// event callback table (`STATE + 0x1c8`, count at `+0x179`).
pub fn add_event_callback(c: &mut Cpu, cb: u32) {
    if rds8(c, STATE + ST_INSTALLED) == 0 {
        return;
    }
    let slot = rds8(c, STATE + ST_EVENT_CBS) as u32;
    let at = STATE
        .wrapping_add(slot << 2)
        .wrapping_add(ST_EVENT_CB_TABLE);
    wr32(c, at, cb);
    let n = rd8(c, STATE + ST_EVENT_CBS).wrapping_add(1);
    wr8(c, STATE + ST_EVENT_CBS, n);
}

// --- Sound heap. -------------------------------------------------------------------------------

/// `void SND_MemClampBlock(uint* addr, uint* size)` (0x3b5ba0): clamp `*size` so that
/// `*addr + *size` does not pass the heap's free end (`heap + 0xc`).
pub fn mem_clamp_block(c: &mut Cpu, addr_at: u32, size_at: u32) {
    let addr = rd32(c, addr_at);
    let heap = rd32(c, HEAP_PTR);
    let size = rd32(c, size_at);
    let limit = rd32(c, heap.wrapping_add(0xc));
    if let Some(size) = clamped_size(addr, size, limit) {
        wr32(c, size_at, size);
    }
}

/// [`mem_clamp_block`] for a block the caller holds: the size it leaves.
pub(crate) fn mem_clamp_block_value(c: &mut Cpu, addr: u32, size: u32) -> u32 {
    let heap = rd32(c, HEAP_PTR);
    let limit = rd32(c, heap.wrapping_add(0xc));
    clamped_size(addr, size, limit).unwrap_or(size)
}

/// The smaller size of a block that passes `limit`; `None` when it does not.
fn clamped_size(addr: u32, size: u32, limit: u32) -> Option<u32> {
    (limit < addr.wrapping_add(size)).then(|| limit.wrapping_sub(addr))
}

/// `void SND_MemInitHeap(uintptr_t base, uint size)` (0x3b5bd0): carve the heap state out of
/// `[base, base + size)`: the record table pointer (`+4`, from the end), the data start
/// (`+0`, 16-byte aligned after the 0x18 byte header), the free end (`+0xc`) and the low-water
/// mark (`+0x10`); `base + 8` keeps the size.
pub fn mem_init_heap(c: &mut Cpu, base: u32, size: u32) {
    wr32(c, HEAP_PTR, base);
    wr32(c, base.wrapping_add(8), size);
    wr32(
        c,
        base.wrapping_add(4),
        base.wrapping_add(size).wrapping_sub(8),
    );
    wr32(
        c,
        base,
        base.wrapping_add(0x18).wrapping_add(0xf) & 0xffff_fff0,
    );
    let lowmark = size.wrapping_sub(0xf);
    wr32(c, base.wrapping_add(0xc), lowmark.wrapping_sub(0x20));
    wr32(c, base.wrapping_add(0x10), lowmark);
}

// --- Random numbers. ---------------------------------------------------------------------------

/// `uint SND_Random(void)` (0x3bc5c8): the 192-bit counter-and-carry generator over the six
/// words at `0x50ac50` (word 5 counts, words 4..1 accumulate with carries, word 0 is the
/// result); returns the new word 0 (plus the carry chain's increment when the counter wrapped).
pub fn random(c: &mut Cpu) -> u32 {
    let s0 = rd32(c, RAND);
    let s1 = rd32(c, RAND + 4);
    let s2 = rd32(c, RAND + 8);
    let s3 = rd32(c, RAND + 0xc);
    let s4 = rd32(c, RAND + 0x10);
    let s5 = rd32(c, RAND + 0x14);
    let mut sum = s5.wrapping_add(s4);
    let carry = (sum < s5 || sum < s4) as u32;
    let mut w4 = sum;
    sum = sum.wrapping_add(s3).wrapping_add(carry);
    let carry = (sum < s3) as u32;
    let mut w3 = sum;
    sum = sum.wrapping_add(s2).wrapping_add(carry);
    let carry = (sum < s2) as u32;
    let mut w2 = sum;
    let n = s5.wrapping_add(1);
    sum = sum.wrapping_add(s1).wrapping_add(carry);
    let carry = (sum < s1) as u32;
    let mut w1 = sum;
    sum = sum.wrapping_add(s0).wrapping_add(carry);
    let mut result = sum;
    wr32(c, RAND + 0x10, w4);
    wr32(c, RAND + 0xc, w3);
    wr32(c, RAND + 8, w2);
    wr32(c, RAND + 0x14, n);
    wr32(c, RAND + 4, w1);
    wr32(c, RAND, sum);
    if n == 0 {
        w4 = w4.wrapping_add(1);
        wr32(c, RAND + 0x10, w4);
        if w4 == 0 {
            w3 = w3.wrapping_add(1);
            wr32(c, RAND + 0xc, w3);
            if w3 == 0 {
                w2 = w2.wrapping_add(1);
                wr32(c, RAND + 8, w2);
                if w2 == 0 {
                    w1 = w1.wrapping_add(1);
                    wr32(c, RAND + 4, w1);
                    if w1 == 0 {
                        result = sum.wrapping_add(1);
                        wr32(c, RAND, result);
                    }
                }
            }
        }
    }
    result
}

// --- Voice ranges. -----------------------------------------------------------------------------

/// `void SND_GetGroupVoiceRange(int group, int* lo, int* hi)` (0x3c0c18): the voice range of a
/// render kind: SPU (8) `[0, spu voices)`, IOP DSP (0x100) the voices after them, EE software
/// mixer (4) the voices after both up to the total (a signed halfword); any other kind leaves
/// the outputs alone.
pub fn get_group_voice_range(c: &mut Cpu, group: u32, lo: u32, hi: u32) {
    if group & F_SPU != 0 {
        wr32(c, lo, 0);
        let spu = voices_spu(c);
        wr32(c, hi, spu);
    } else if group & F_IOP != 0 {
        let spu = voices_spu(c);
        wr32(c, lo, spu);
        let iop = voices_iop(c);
        let spu = voices_spu(c);
        wr32(c, hi, spu.wrapping_add(iop));
    } else if group & 0x4 != 0 {
        let iop = voices_iop(c);
        let spu = voices_spu(c);
        wr32(c, lo, spu.wrapping_add(iop));
        let total = rds16(c, STATE + ST_CHANNEL_COUNT);
        wr32(c, hi, total as u32);
    }
}

/// `void SND_TickStub(void)` (0x3c2438): the audio system's per-frame tick when no sequencer
/// is installed; nothing to do.
pub fn tick_stub() {}

// --- Pitch. ------------------------------------------------------------------------------------

/// `pitch << 12 / rate_base * scale` as the original computes it: a 32-bit `div` (a zero rate
/// answers as the hardware does), then the low word of the 32-bit `mult` by the channel's scale.
fn pitch_product(c: &mut Cpu, ch: u32, rate_base: u32) -> u32 {
    let pitch = rd16(c, ch + CH_PITCH);
    let ratio = div_i32((pitch << 12) as i32, rate_base as i32);
    let scale = rd16(c, ch + CH_PITCH_SCALE);
    (ratio as u32).wrapping_mul(scale)
}

/// `int SND_ChannelApplyPitch(int channel)` (0x3c25e0): push the channel's pitch to its voices.
/// Returns 0.
///
/// ```text
/// SPU voices:  rate = min(pitch * 4096 / 48000 * scale >> 12, 0x3fff)
///              params[v].pitch (+0x24) = rate   (and params[v + 0x18] in output mode 2)
/// IOP voices:  rate = pitch * 4096 / iop_rate * scale >> 12
///              params[v - base].dsp_pitch (+0x1a4, 16 bytes a voice) = rate
/// EE voices:   rate = pitch * 4096 / ee_rate * scale >> 8
///              SND_EeVoiceSetPitch(v - base - ee_base, rate)
/// ```
pub fn channel_apply_pitch(c: &mut Cpu, index: u32) -> R<u32> {
    let ch = chan_addr(c, index);
    let flags = rd16(c, ch + CH_FLAGS);
    if flags & F_SPU != 0 {
        let raw = pitch_product(c, ch, 0xbb80) >> 12;
        let rate = if raw < 0x4000 { raw } else { 0x3fff };
        let count = rd8(c, ch + CH_VOICE_COUNT);
        for i in 0..count {
            let slot = ch + CH_VOICES + 2 * i;
            let voice = rds16(c, slot);
            let params = rd32(c, SYNC + SY_PARAMS);
            let at = params.wrapping_add((voice as u32) << 3).wrapping_add(0x24);
            wr16(c, at, rate);
            if spdif_mode(c) == 2 {
                let voice = rds16(c, slot);
                let params = rd32(c, SYNC + SY_PARAMS);
                let twin = (voice as u32).wrapping_add(MIRROR) << 3;
                wr16(c, params.wrapping_add(twin).wrapping_add(0x24), rate);
            }
        }
    } else if flags & F_IOP != 0 {
        let rate_base = output_rate_iop(c);
        let rate = pitch_product(c, ch, rate_base) >> 12;
        let count = rd8(c, ch + CH_VOICE_COUNT);
        for i in 0..count {
            let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
            let base = voices_spu(c);
            let params = rd32(c, SYNC + SY_PARAMS);
            let entry = params.wrapping_add(voice.wrapping_sub(base) << 4);
            wr16(c, entry.wrapping_add(0x1a4), rate);
        }
    } else {
        let rate_base = output_rate(c);
        let rate = pitch_product(c, ch, rate_base) >> 8;
        let mut i = 0u32;
        let mut count = rd8(c, ch + CH_VOICE_COUNT);
        while i < count {
            let base = voices_spu(c);
            let ee_base = voices_iop(c);
            let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
            let local = voice.wrapping_sub(base.wrapping_add(ee_base));
            crate::snd_ee::call_voice_set_pitch(c, local, rate)?;
            i += 1;
            count = rd8(c, ch + CH_VOICE_COUNT);
        }
    }
    Ok(0)
}

/// `int SND_CentsToPitch(int cents)` (0x3ba888): an SPU pitch (0x1000 = unchanged) for a
/// detune in cents. Whole octaves (1200 cents) double or halve the pitch; the rest is scaled to
/// 1/256 octave steps (`* 0x369d >> 16`, at least -255) and looked up in the fraction table
/// (`(pitch * (0x100 + frac)) >> 8`, one more shift for negative steps).
pub fn cents_to_pitch(c: &mut Cpu, cents: i32) -> u32 {
    let mut cents = cents;
    let mut pitch: u32 = 0x1000;
    while cents >= 1200 {
        cents = cents.wrapping_sub(1200);
        pitch <<= 1;
    }
    while cents < -1199 {
        cents = cents.wrapping_add(1200);
        pitch = ((pitch as i32) >> 1) as u32;
    }
    let scaled = cents.wrapping_mul(0x369d) >> 16;
    let step = if scaled > -256 { scaled } else { -255 };
    let (entry, shift) = if step >= 0 {
        (CENTS_TABLE.wrapping_add(step as u32), 8)
    } else {
        (CENTS_TABLE.wrapping_add(step as u32).wrapping_add(0x100), 9)
    };
    let frac = rd8(c, entry);
    let product = pitch.wrapping_mul(frac.wrapping_add(0x100)) as i32;
    (product >> shift) as u32
}

// --- Volume. -----------------------------------------------------------------------------------

/// One SPU level: `params[voice + upper].byte = (int)(gain[voice][column] * volume * 127)`.
fn spu_level(c: &mut Cpu, ch: u32, slot: u32, column: u32, upper: u32, byte: u32) {
    let voice = rds16(c, slot);
    let volume = rdf(c, ch + CH_VOLUME);
    let params = rd32(c, SYNC + SY_PARAMS);
    let gain = rdf(c, gain_block(voice).wrapping_add(column));
    let entry = params.wrapping_add((voice as u32).wrapping_add(upper) << 3);
    let level = (gain * volume) * VOL_SCALE;
    wr8(c, entry.wrapping_add(byte), level.to_i32() as u32);
}

/// SPU voices: 7-bit levels into the voice parameter blocks, two per voice (four in output
/// mode 2: a second pair for the `+0x18` twin, from the quad or the five speaker columns).
fn volume_spu(c: &mut Cpu, ch: u32) {
    if rd8(c, ch + CH_VOICE_COUNT) == 0 {
        return;
    }
    let mut i = 0u32;
    loop {
        let slot = ch + CH_VOICES + 2 * i;
        if spdif_mode(c) != 2 {
            spu_level(c, ch, slot, 0x4, 0, 0x26);
            spu_level(c, ch, slot, 0x0, 0, 0x27);
        } else if output_channels(c) != 4 {
            spu_level(c, ch, slot, 0x10, 0, 0x26);
            spu_level(c, ch, slot, 0x4, 0, 0x27);
            spu_level(c, ch, slot, 0xc, MIRROR, 0x26);
            spu_level(c, ch, slot, 0x8, MIRROR, 0x27);
        } else {
            spu_level(c, ch, slot, 0xc, 0, 0x26);
            spu_level(c, ch, slot, 0x0, 0, 0x27);
            spu_level(c, ch, slot, 0x8, MIRROR, 0x26);
            spu_level(c, ch, slot, 0x4, MIRROR, 0x27);
        }
        i += 1;
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return;
        }
    }
}

/// `void SND_ChannelApplyVolume(int channel)` (0x3c2a50): push the channel's volume to its
/// voices.
///
/// ```text
/// SPU voices:  per voice, two (four in output mode 2) 7-bit levels
///              params[v].level{L,R} = (int)(gain[v][col] * volume * 127)
/// IOP voices:  g = volume * dry * (1/127)
///              dsp[(v - base) * 16 + k].level (+0x1a6) = (int)(g * gain[v][k] * 127)
///              for k < speakers + sends
/// EE voices:   SND_EeVoiceSetVolume(v - base - ee_base, k, g * gain[v][k])
/// ```
pub fn channel_apply_volume(c: &mut Cpu, index: u32) -> R<()> {
    let ch = chan_addr(c, index);
    let flags = rd16(c, ch + CH_FLAGS);
    if flags & F_SPU != 0 {
        volume_spu(c, ch);
        return Ok(());
    }
    // The send gain shared by the IOP and EE paths.
    let pan = rds8(c, ch + CH_PAN);
    let volume = rdf(c, ch + CH_VOLUME);
    let pan_f = FpuF32::from_i32(pan);
    let sends = output_lfe(c);
    let speakers = output_channels(c);
    let panned = volume * pan_f;
    let count = rd8(c, ch + CH_VOICE_COUNT);
    let outputs = speakers + sends;
    let gain = panned * INV_127;
    if count == 0 {
        return Ok(());
    }
    let mut i = 0u32;
    if flags & F_IOP != 0 {
        loop {
            if outputs != 0 {
                let slot = ch + CH_VOICES + 2 * i;
                let mut k = 0u32;
                loop {
                    let voice = rds16(c, slot);
                    let base = voices_spu(c);
                    let params = rd32(c, SYNC + SY_PARAMS);
                    let g = rdf(c, gain_block(voice).wrapping_add(k << 2));
                    let dst = params
                        .wrapping_add(k)
                        .wrapping_add((voice as u32).wrapping_sub(base) << 4);
                    let level = (gain * g) * VOL_SCALE;
                    wr8(c, dst.wrapping_add(0x1a6), level.to_i32() as u32);
                    k += 1;
                    if k >= outputs {
                        break;
                    }
                }
            }
            i += 1;
            if i >= rd8(c, ch + CH_VOICE_COUNT) {
                return Ok(());
            }
        }
    }
    loop {
        if outputs != 0 {
            let slot = ch + CH_VOICES + 2 * i;
            let mut voice = rds16(c, slot);
            let mut k = 0u32;
            loop {
                let base = voices_spu(c);
                let ee_base = voices_iop(c);
                let g = rdf(c, gain_block(voice).wrapping_add(k << 2));
                let send = gain * g;
                c.f[12] = send.0;
                let local = (voice as u32).wrapping_sub(base.wrapping_add(ee_base));
                crate::snd_ee::call_voice_set_volume(c, local, k, c.f[12])?;
                k += 1;
                if k >= outputs {
                    break;
                }
                voice = rds16(c, slot);
            }
        }
        i += 1;
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return Ok(());
        }
    }
}

/// `int SND_SetVolume(int handle, unsigned volume)` (0x3b85f0): set the volume of every voice
/// channel of a handle (`volume << 16`), recompute and apply it (and the effect send where the
/// channel has one). Returns the handle's first channel (or the error from
/// `SND_HandleToChannel`), but 0 at once when a channel already has this volume (the rest are
/// not visited). The walk's cursor is an in/out word of `SND_NextHandleChannel`.
pub fn set_volume(c: &mut Cpu, handle: u32, volume: u32) -> R<u32> {
    let first = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (first as i32) < 0 {
        return Ok(first);
    }
    lend(c, 0x10, |c, cursor| {
        wr32(c, cursor, u32::MAX);
        if crate::snd_handles::call_next_handle_channel(c, first, cursor)? == 0 {
            return Ok(first);
        }
        let volume = volume << 16;
        loop {
            let index = rd32(c, cursor);
            let ch = chan_addr(c, index);
            let current = rd32(c, ch + CH_SWEEP);
            wr32(c, ch + CH_SWEEP_STEP, 0);
            if current == volume {
                return Ok(0);
            }
            wr32(c, ch + CH_SWEEP, volume);
            crate::snd_handles::call_channel_calc_volume(c, index)?;
            let now = rd32(c, cursor);
            call_channel_apply_volume(c, now)?;
            if rds16(c, ch + CH_SEND) > 0 {
                let send_channel = rds16(c, ch + CH_VOICES) as u32;
                call_channel_apply_send(c, send_channel, 0)?;
            }
            if crate::snd_handles::call_next_handle_channel(c, first, cursor)? == 0 {
                return Ok(first);
            }
        }
    })
}

// --- Pan. --------------------------------------------------------------------------------------

/// One voice of a single-voice channel: the channel's angle into its gain block (`gains`).
fn pan_one_voice(c: &mut Cpu, ch: u32, gains: u32) -> R<()> {
    if output_lfe(c) != 0 {
        // Nothing on the first aux send.
        let speakers = output_channels(c);
        wr32(c, gains.wrapping_add(speakers << 2), 0);
    }
    let flags = rd16(c, ch + CH_FLAGS);
    let angle = rd16(c, ch + CH_ANGLE);
    if flags & F_SMOOTH != 0 {
        crate::snd_dsp::call_pan_lookup(c, angle, gains)?;
        let angle = rd16(c, ch + CH_ANGLE);
        let dx = rds16(c, gains + 0x1c) as u32;
        let dy = rds16(c, gains + 0x1e) as u32;
        c.g[T0][0] = sx(dy);
        gcall(c, PAN_FIX_QUADRANT, [angle, gains + 4, gains, dx])?;
        // Keep the pair as 16-bit levels too.
        let right = rdf(c, gains + 4) * FULL_SCALE;
        let left = rdf(c, gains) * FULL_SCALE;
        wr16(c, gains + 0x1c, right.to_i32() as u32);
        wr16(c, gains + 0x1e, left.to_i32() as u32);
    } else {
        call_get_pan_gains(c, angle, gains)?;
    }
    if output_channels(c) == 5 && rd16(c, ch + CH_FLAGS) & F_SPU != 0 {
        // SPU voices on 5 speakers: the opposite angle's front/rear gains go to the centre and
        // rear slots.
        let opposite = rd16(c, ch + CH_ANGLE).wrapping_sub(0x8000) & 0xffff;
        lend(c, 0x20, |c, buf| -> R<()> {
            call_get_pan_gains(c, opposite, buf)?;
            let front = rd32(c, buf + 8);
            let rear = rd32(c, buf + 0xc);
            wr32(c, gains + 0x10, front);
            wr32(c, gains + 4, rear);
            Ok(())
        })?;
    }
    Ok(())
}

/// Pan voice `i` of a multi-voice channel; `layout` is the speaker layout's byte offset.
fn pan_voice(c: &mut Cpu, ch: u32, i: u32, layout: u32) -> R<()> {
    let voices = ch + CH_VOICES;
    let angles = ch + CH_VOICE_ANGLES;
    let two_i = i << 1;
    if i == 5 && output_lfe(c) != 0 {
        // The sixth voice (LFE): all to the first aux send.
        let speakers = output_channels(c);
        let voice_at = voices + two_i;
        let mut k = 0u32;
        if speakers != 0 {
            loop {
                let voice = rds16(c, voice_at);
                wr32(c, gain_block(voice).wrapping_add(k << 2), 0);
                k += 1;
                if k >= speakers {
                    break;
                }
            }
        }
        let voice = rds16(c, voice_at);
        wr32(c, gain_block(voice).wrapping_add(k << 2), ONE);
    } else if rd16(c, ch + CH_FLAGS) & F_SMOOTH != 0 {
        // Smooth: angle + layout offset through the lookup table.
        let angle = rd16(c, angles + two_i);
        let offset = rd16(c, LAYOUTS + (i << 2) + layout);
        let voice = rds16(c, voices + two_i);
        let sum = angle.wrapping_add(offset) & 0xffff;
        crate::snd_dsp::call_pan_lookup(c, sum, gain_block(voice))?;
    } else {
        // Gain tables: angle + layout offset.
        let voice = rds16(c, voices + two_i);
        let offset = rds16(c, LAYOUTS + (i << 2) + layout) as u32;
        let angle = rd16(c, angles + two_i);
        call_get_pan_gains(c, angle.wrapping_add(offset), gain_block(voice))?;
        let count = rd8(c, ch + CH_VOICE_COUNT);
        if count >= 5 && i == 1 && output_channels(c) == 5 && rd16(c, ch + CH_FLAGS) & F_SPU != 0 {
            // SPU voices on 5 speakers: the second voice's centre and rear slots get the
            // opposite angle's gains.
            lend(c, 0x20, |c, buf| -> R<()> {
                call_get_pan_gains(c, 0x8000, buf)?;
                let front = rd32(c, buf + 8);
                let rear = rd32(c, buf + 0xc);
                let second = rds16(c, voices + 2);
                wr32(c, gain_block(second).wrapping_add(0x10), front);
                let second = rds16(c, voices + 2);
                wr32(c, gain_block(second).wrapping_add(4), rear);
                Ok(())
            })?;
        }
    }

    // Scale the voice's outputs by the layout's level / 32767.
    let outputs = output_channels(c) + output_lfe(c);
    if outputs != 0 {
        let level = rds16(c, LAYOUT_LEVELS + (i << 2) + layout);
        let level = FpuF32::from_i32(level);
        let voice_at = voices + two_i;
        let mut k = 0u32;
        loop {
            let voice = rds16(c, voice_at);
            let at = gain_block(voice).wrapping_add(k << 2);
            let g = (rdf(c, at) * level).div(FULL_SCALE);
            wrf(c, at, g);
            k += 1;
            if k >= outputs {
                break;
            }
        }
    }

    // Smooth pans: a summed angle in the back half flips the first gain.
    if rd16(c, ch + CH_FLAGS) & F_SMOOTH != 0 {
        let angle = rd16(c, angles + two_i);
        let offset = rds16(c, LAYOUTS + (i << 2) + layout) as u32;
        let x = angle.wrapping_add(offset).wrapping_sub(0x4001);
        if (x as i32 as i64 as u64) < 0x7fff {
            let voice = rds16(c, voices + two_i);
            let at = gain_block(voice);
            let g = -rdf(c, at);
            wrf(c, at, g);
        }
    }
    Ok(())
}

/// Several voices: choose a speaker layout from the speaker, send and voice counts, then pan
/// every voice by its own angle plus the layout's offset.
fn pan_voices(c: &mut Cpu, ch: u32, speakers: u32) -> R<()> {
    let count = rd8(c, ch + CH_VOICE_COUNT);
    let layout = if speakers == 5 && output_lfe(c) == 0 {
        // 5 speakers without aux sends: layout 1 for 6 voices.
        (count == 6) as u32
    } else {
        match output_channels(c) {
            // Quad: layout 2 for 5-6 voices.
            4 => {
                if (count.wrapping_sub(5) & 0xff) > 1 {
                    0
                } else {
                    2
                }
            }
            // Stereo.
            2 => {
                if rd16(c, ch + CH_FLAGS) & F_SMOOTH != 0 {
                    // Layout 1 for 6 voices.
                    (count == 6) as u32
                } else if (count.wrapping_sub(5) & 0xff) < 2 {
                    // Layout 3 for 5-6 voices, 5 for 4.
                    3
                } else if count == 4 {
                    5
                } else {
                    0
                }
            }
            _ => 0,
        }
    };
    if rd8(c, ch + CH_VOICE_COUNT) == 0 {
        return Ok(());
    }
    let layout = layout.wrapping_mul(LAYOUT_SIZE);
    let mut i = 0u32;
    loop {
        pan_voice(c, ch, i, layout)?;
        i += 1;
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return Ok(());
        }
    }
}

/// `void SND_ChannelApplyPan(int channel)` (0x3c38e0): spread a channel's voices over the
/// speakers. One speaker: every voice gets `1/sqrt 2` on both sides (a sixth voice, the LFE,
/// nothing on the front pair). One voice: the channel's pan angle through the smooth lookup
/// (flag 0x40; the pair also kept as 16-bit levels) or the gain tables, with a centre-rear
/// split on 5 speakers (SPU flag). Several voices: pick a speaker layout from the speaker and
/// voice counts, pan each voice by its own angle plus the layout's offset, scale by the
/// layout's level, flip out-of-range smooth pans, and route a sixth voice to the aux send.
/// Then `SND_ChannelApplyVolume(channel)`.
pub fn channel_apply_pan(c: &mut Cpu, index: u32) -> R<()> {
    let ch = chan_addr(c, index);
    let gains = (index << 5).wrapping_add(GAINS);
    let speakers = output_channels(c);
    if speakers == 1 {
        // Mono: both sides of every voice at half power.
        if rd8(c, ch + CH_VOICE_COUNT) != 0 {
            let mut j = 0u32;
            loop {
                let voice = rds16(c, ch + CH_VOICES + 2 * j);
                wr32(c, gain_block(voice).wrapping_add(4), HALF_POWER);
                wr32(c, gain_block(voice), HALF_POWER);
                j += 1;
                if j >= rd8(c, ch + CH_VOICE_COUNT) {
                    break;
                }
            }
        }
        // A sixth voice (LFE) gets nothing on the front pair.
        if rd8(c, ch + CH_VOICE_COUNT) == 6 {
            let voice = rds16(c, ch + CH_VOICES + 10);
            wr32(c, gain_block(voice), 0);
            let voice = rds16(c, ch + CH_VOICES + 10);
            wr32(c, gain_block(voice).wrapping_add(4), 0);
        }
        call_channel_apply_volume(c, index)?;
        return Ok(());
    }
    if rd8(c, ch + CH_VOICE_COUNT) == 1 {
        pan_one_voice(c, ch, gains)?;
    } else {
        pan_voices(c, ch, speakers)?;
    }
    call_channel_apply_volume(c, index)?;
    Ok(())
}

// --- SPU reverb and memory. --------------------------------------------------------------------

/// `void SND_SetSpuReverbMode(int mode)` (0x3c3500): map an API reverb mode to the SPU's
/// internal reverb preset (below 2 off, 5 room, 10 / 20 / 30 studio A/B/C, 40 hall, 50 space,
/// 100 pipe, 110 delay, 120 echo; other values pass through), store its work area start
/// (`(0x200000 - size[mode]) >> 6`) and program the preset and the bus's depth and delay into
/// the IOP voice block.
pub fn set_spu_reverb_mode(c: &mut Cpu, mode: u32) {
    let preset = match mode {
        0 | 1 => 0,
        5 => 1,
        10 => 2,
        20 => 3,
        30 => 4,
        40 => 5,
        50 => 6,
        100 => 9,
        110 => 8,
        120 => 7,
        other => other,
    };
    let size = rd32(c, REVERB_WORK_TABLE.wrapping_add(preset << 2));
    let start = (0x0020_0000u32.wrapping_sub(size) as i32) >> 6;
    wr16(c, SYNC + SY_REVERB_WORK, start as u32);
    let block = rd32(c, SYNC + SY_PARAMS);
    wr8(c, block.wrapping_add(0x10), preset);
    let depth = rd8(c, STATE + ST_REVERB_DEPTH);
    let block = rd32(c, SYNC + SY_PARAMS);
    wr8(c, block.wrapping_add(0x11), depth);
    let delay = rd8(c, STATE + ST_REVERB_DELAY);
    let block = rd32(c, SYNC + SY_PARAMS);
    wr8(c, block.wrapping_add(0x12), delay);
}

/// `void SND_SetSpuFxVolume(int bus, int flags)` (0x3c36c8): with flag 8 and the IOP voice
/// block set up, the kind-8 bus's left and right gains (`+0xc`, `+0x10`) times 32767 go to the
/// block's reverb output levels (`+0x14`, `+0x16`).
pub fn set_spu_fx_volume(c: &mut Cpu, flags: u32) {
    let block = rd32(c, SYNC + SY_PARAMS);
    if block == 0 || flags & F_SPU == 0 {
        return;
    }
    let left = rdf(c, FX_BUS + 0xc) * FULL_SCALE;
    wr16(c, block.wrapping_add(0x14), left.to_i32() as u32);
    let block = rd32(c, SYNC + SY_PARAMS);
    let right = rdf(c, FX_BUS + 0x10) * FULL_SCALE;
    wr16(c, block.wrapping_add(0x16), right.to_i32() as u32);
}

/// `int SNDI_SpuMemSetBase(int base, int end)` (0x3c4e50): set the SPU memory window (in 64
/// byte units, rounded up): `-1` means the default (units 321 and 0x8000); a start below 321 or
/// an end above 0x8000 units answers -8 (the start is already stored then). Returns 0.
pub fn spu_mem_set_base(c: &mut Cpu, base: i32, end: i32) -> i32 {
    let start = if base == -1 {
        0x141
    } else {
        let units = base.wrapping_add(0x3f) >> 6;
        if units < 321 {
            return -8;
        }
        units
    };
    wr16(c, SYNC + SY_SPU_START, start as u32);
    if end == -1 {
        wr16(c, SYNC + SY_SPU_END, 0x8000);
    } else {
        let units = end.wrapping_add(0x3f) >> 6;
        if 0x8000 < units {
            return -8;
        }
        wr16(c, SYNC + SY_SPU_END, units as u32);
    }
    0
}

// --- The driver tick. --------------------------------------------------------------------------

/// One channel of [`tick`] (`index`): an allocated channel with a live handle steps its pitch
/// LFO (re-pitching), its volume LFO, the volume sweep toward its target (a negative sweep
/// stops the voice) and the envelope (the level ramps by its step; at the end of a segment the
/// next one is loaded, or the voice is stopped after the last one); a channel whose volume
/// inputs moved gets its volume recomputed and applied.
fn tick_channel(c: &mut Cpu, index: u32) -> R<()> {
    let ch = chan_addr(c, index);
    if rds8(c, ch + CH_ALLOCATED) != 1 {
        return Ok(());
    }
    let handle = rd32(c, ch);
    if (handle as i32) < 0 {
        return Ok(());
    }
    // Pitch LFO: step its position (wrapping at the length) and re-pitch.
    if rd32(c, ch + CH_PITCH_LFO) != 0 {
        let pos = rd8(c, ch + CH_PITCH_LFO_POS).wrapping_add(1);
        let len = rd8(c, ch + CH_PITCH_LFO_LEN);
        wr8(c, ch + CH_PITCH_LFO_POS, pos);
        if (pos & 0xff) >= len {
            wr8(c, ch + CH_PITCH_LFO_POS, 0);
        }
        wr16(c, ch + CH_PITCH_CACHE, 0);
        crate::snd_handles::call_channel_calc_pitch(c, index)?;
        call_channel_apply_pitch(c, index)?;
    }
    // Volume LFO: step its position; `dirty` = the volume changed.
    let mut dirty = false;
    if rd32(c, ch + CH_VOL_LFO) != 0 {
        let pos = rd8(c, ch + CH_VOL_LFO_POS).wrapping_add(1);
        dirty = true;
        let len = rd8(c, ch + CH_VOL_LFO_LEN);
        wr8(c, ch + CH_VOL_LFO_POS, pos);
        if (pos & 0xff) >= len {
            wr8(c, ch + CH_VOL_LFO_POS, 0);
        }
    }
    // Sweep toward the target; a negative sweep stops.
    let step = rd32(c, ch + CH_SWEEP_STEP) as i32;
    if step != 0 {
        let now = rd32(c, ch + CH_SWEEP).wrapping_add(step as u32) as i32;
        dirty = true;
        wr32(c, ch + CH_SWEEP, now as u32);
        let target = rd32(c, ch + CH_SWEEP_TARGET) as i32;
        let short = if step < 0 { target < now } else { now < target };
        if !short {
            // Target reached: snap and end the sweep.
            wr32(c, ch + CH_SWEEP, target as u32);
            wr32(c, ch + CH_SWEEP_STEP, 0);
        }
        if (rd32(c, ch + CH_SWEEP) as i32) < 0 {
            let handle = rd32(c, ch);
            crate::snd_handles::call_stop(c, handle)?;
            return Ok(());
        }
    }
    // Envelope: count the segment down and ramp the level.
    let ticks = rd32(c, ch + CH_ENV_TICKS).wrapping_sub(1);
    let env_step = rd32(c, ch + CH_ENV_STEP);
    wr32(c, ch + CH_ENV_TICKS, ticks);
    if env_step != 0 {
        let level = rd32(c, ch + CH_ENV_LEVEL).wrapping_add(env_step);
        dirty = true;
        wr32(c, ch + CH_ENV_LEVEL, level);
    }
    if rd32(c, ch + CH_ENV_TICKS) == 0 {
        // Segment over: the next one, or stop after the last.
        let next = rd8(c, ch + CH_ENV_SEGMENT).wrapping_add(1);
        let segments = rds8(c, ch + CH_ENV_SEGMENTS);
        let segment = ((next << 24) as i32) >> 24;
        wr8(c, ch + CH_ENV_SEGMENT, next);
        if segment >= segments {
            let handle = rd32(c, ch);
            crate::snd_handles::call_stop(c, handle)?;
            return Ok(());
        }
        // Load the segment: {ticks (negative: forever), level << 16}; the step spreads the
        // level change over the ticks.
        let table = rd32(c, ch + CH_ENV_TABLE);
        let entry = table.wrapping_add((segment as u32) << 3);
        let seg_ticks = rd32(c, entry);
        wr32(c, ch + CH_ENV_TICKS, seg_ticks);
        if (seg_ticks as i32) < 0 {
            wr32(c, ch + CH_ENV_TICKS, 0x7fff_ffff);
        }
        let target = rd32(c, entry + 4);
        let level = rd32(c, ch + CH_ENV_LEVEL);
        let ticks = rd32(c, ch + CH_ENV_TICKS);
        let change = (target << 16).wrapping_sub(level);
        let per_tick = div_i32(change as i32, ticks as i32);
        wr32(c, ch + CH_ENV_STEP, per_tick as u32);
    }
    // Volume inputs moved: recompute and apply.
    if !dirty {
        return Ok(());
    }
    crate::snd_handles::call_channel_calc_volume(c, index)?;
    if (rd32(c, ch) as i32) < 0 {
        return Ok(());
    }
    call_channel_apply_volume(c, index)?;
    Ok(())
}

/// `void SND_Tick(void)` (0x3b55f0): the sound driver's tick. Counts the tick, runs the
/// registered tick callbacks, then steps every channel ([`tick_channel`]).
pub fn tick(c: &mut Cpu) -> R<()> {
    let ticks = rd32(c, STATE + ST_TICKS).wrapping_add(1);
    wr32(c, STATE + ST_TICKS, ticks);
    gcall(c, TICK_STUB, NO_ARGS)?;
    // The tick callbacks (the count is re-read after each call).
    if rds8(c, STATE + ST_TICK_CBS) > 0 {
        let mut i = 0u32;
        let mut callback = rd32(c, STATE + ST_TICK_CB_TABLE);
        loop {
            i += 1;
            gcall(c, callback, NO_ARGS)?;
            if i as i32 >= rds8(c, STATE + ST_TICK_CBS) {
                break;
            }
            callback = rd32(c, STATE + ST_TICK_CB_TABLE + 4 * i);
        }
    }
    // The channels (the count is re-read after each one).
    if rds16(c, STATE + ST_CHANNEL_COUNT) > 0 {
        let mut i = 0u32;
        loop {
            tick_channel(c, i)?;
            i += 1;
            if i as i32 >= rds16(c, STATE + ST_CHANNEL_COUNT) {
                break;
            }
        }
    }
    Ok(())
}

// --- Voice release. ----------------------------------------------------------------------------

/// `void SND_ReleaseFinishedVoices(void)` (0x3c1298): walks both channel groups of the SND
/// driver and releases the voices of every channel whose hardware voice has finished. For each
/// channel with a non-zero key in the IOP status table and no timed stop pending (`stop == -1`):
///
/// - first group: when the key changed since last time, the remaining count is reloaded from
///   the key's low 23 bits; when it is zero, each of the channel's voices gets its status key
///   cleared and `SND_ChannelRelease(voice)` (in output mode 2 the mirror voice `+0x18` too);
/// - second group (channels after the first group's, status slots from 0): when the key
///   changed, the remaining word is cleared; when it is -1, each voice's status key is cleared
///   and `SND_ChannelRelease(voice)`.
pub fn release_finished_voices(c: &mut Cpu) -> R<()> {
    // First group.
    if voices_spu(c) != 0 {
        let mut i = 0u32;
        loop {
            let status = rd32(c, SYNC + SY_PARAMS);
            let key = rd32(c, status.wrapping_add(i << 3).wrapping_add(KEY_A));
            if key != 0 {
                let off = i.wrapping_mul(CH_SIZE);
                let chans = rd32(c, STATE + ST_CHANNELS);
                let ch = off.wrapping_add(chans);
                if rds16(c, ch + CH_STOP) == -1 {
                    let seen = SYNC + SEEN_A + (i << 3);
                    if rd32(c, seen) != key {
                        wr32(c, seen + 4, key & 0x7f_ffff);
                    }
                    if rd32(c, seen + 4) == 0 {
                        let chans = rd32(c, STATE + ST_CHANNELS);
                        let n = rd8(c, off.wrapping_add(chans) + CH_VOICE_COUNT);
                        let mut j = 0u32;
                        while j < n {
                            let chans = rd32(c, STATE + ST_CHANNELS);
                            let status = rd32(c, SYNC + SY_PARAMS);
                            let at = off.wrapping_add(chans).wrapping_add(j << 1);
                            let voice = rds16(c, at.wrapping_add(CH_VOICES)) as u32;
                            let entry = status.wrapping_add(voice << 3);
                            wr32(c, entry.wrapping_add(KEY_A), 0);
                            crate::snd_handles::call_channel_release(c, voice)?;
                            if spdif_mode(c) == 2 {
                                let status = rd32(c, SYNC + SY_PARAMS);
                                let twin = voice.wrapping_add(MIRROR) << 3;
                                wr32(c, status.wrapping_add(twin).wrapping_add(KEY_A), 0);
                            }
                            j += 1;
                            let chans = rd32(c, STATE + ST_CHANNELS);
                            let n_now = rd8(c, off.wrapping_add(chans) + CH_VOICE_COUNT);
                            if j >= n_now {
                                break;
                            }
                        }
                    }
                }
            }
            i += 1;
            if i >= voices_spu(c) {
                break;
            }
        }
    }
    // Second group.
    if voices_iop(c) != 0 {
        let mut i = 0u32;
        loop {
            let status = rd32(c, SYNC + SY_PARAMS);
            let key = rd32(c, status.wrapping_add(i << 4).wrapping_add(KEY_B));
            if key != 0 {
                let first = voices_spu(c);
                let chans = rd32(c, STATE + ST_CHANNELS);
                let off = i.wrapping_add(first).wrapping_mul(CH_SIZE);
                let ch = off.wrapping_add(chans);
                if rds16(c, ch + CH_STOP) == -1 {
                    let seen = SYNC + SEEN_B + (i << 3);
                    if rd32(c, seen) != key {
                        wr32(c, seen + 4, 0);
                    }
                    if rd32(c, seen + 4) == u32::MAX {
                        let first = voices_spu(c);
                        let chans = rd32(c, STATE + ST_CHANNELS);
                        let off = i.wrapping_add(first).wrapping_mul(CH_SIZE);
                        let n = rd8(c, off.wrapping_add(chans) + CH_VOICE_COUNT);
                        let mut j = 0u32;
                        while j < n {
                            let first = voices_spu(c);
                            let chans = rd32(c, STATE + ST_CHANNELS);
                            let status = rd32(c, SYNC + SY_PARAMS);
                            let off = i.wrapping_add(first).wrapping_mul(CH_SIZE);
                            let at = off.wrapping_add(chans).wrapping_add(j << 1);
                            let voice = rds16(c, at.wrapping_add(CH_VOICES)) as u32;
                            let entry = status.wrapping_add(voice.wrapping_sub(first) << 4);
                            wr32(c, entry.wrapping_add(KEY_B), 0);
                            crate::snd_handles::call_channel_release(c, voice)?;
                            j += 1;
                            let first = voices_spu(c);
                            let chans = rd32(c, STATE + ST_CHANNELS);
                            let off = i.wrapping_add(first).wrapping_mul(CH_SIZE);
                            let n_now = rd8(c, off.wrapping_add(chans) + CH_VOICE_COUNT);
                            if j >= n_now {
                                break;
                            }
                        }
                    }
                }
            }
            i += 1;
            if i >= voices_iop(c) {
                break;
            }
        }
    }
    Ok(())
}

// --- Integer helpers. --------------------------------------------------------------------------

/// One partial product of [`umul32x32`]: `__muldi3(x, y)`, its whole 64-bit `v0`.
fn muldi3(c: &mut Cpu, x: u32, y: u32) -> R<u64> {
    crate::int64_multiply::call_muldi3(c, x, y)?;
    Ok(c.g[V0][0])
}

/// `u64 SND_UMul32x32(u32 a, u32 b)` (0x3c6380): the full 64-bit product of two 32-bit values
/// from four 16x16 partial products (each through `__muldi3`): `lo = al*bl`, `m1 = al*bh`,
/// `m2 = ah*bl`, `hi = ah*bh`; the low word `lo + (m1 << 16) + (m2 << 16)`, the high word
/// `hi + (m1 >> 16) + (m2 >> 16)` plus the carry out of the middle 16 bits. The partial
/// products are taken from `v0` whole (the callee's 64-bit answer), as the old body did.
pub fn umul32x32(c: &mut Cpu, a: u32, b: u32) -> R<u64> {
    let (al, ah) = (a & 0xffff, a >> 16);
    let (bl, bh) = (b & 0xffff, b >> 16);
    let lo = muldi3(c, al, bl)?;
    let m1 = muldi3(c, al, bh)?;
    let m2 = muldi3(c, ah, bl)?;
    let hi = muldi3(c, ah, bh)?;
    let carry = (lo >> 16)
        .wrapping_add(m1 & 0xffff)
        .wrapping_add(m2 & 0xffff)
        >> 16;
    let high = (m1 >> 16)
        .wrapping_add(m2 >> 16)
        .wrapping_add(hi)
        .wrapping_add(carry);
    let low = lo.wrapping_add(m1 << 16).wrapping_add(m2 << 16);
    Ok(((high as u32 as u64) << 32) | (low as u32 as u64))
}

/// `u32 SND_UDiv64by32(u64 x, u32 d)` (0x3c64a8): the quotient of `x / d` by 32 steps of shift
/// and subtract (the running remainder is a 32-bit register, as in the original: it wraps for
/// a divisor above 2^31).
pub fn udiv64by32(x: u64, d: u32) -> u32 {
    let mut lo = x as u32;
    let mut hi = (x >> 32) as u32;
    let mut quotient = 0u32;
    for _ in 0..32 {
        hi = (hi << 1).wrapping_add(lo >> 31);
        quotient <<= 1;
        lo <<= 1;
        if hi >= d {
            hi = hi.wrapping_sub(d);
            quotient = quotient.wrapping_add(1);
        }
    }
    quotient
}

// --- VU0 flags. --------------------------------------------------------------------------------

/// `void SND_RestoreVu0Flags(int status)` (0x3c07a8): rebuilt the VU0 MAC / status flags the
/// sound mixer saved, by a `vmul` of two vectors built from `status` (VF1 and VF2 kept across
/// it). The flags were its only effect, and nothing reads them: its only caller is
/// `SND_RestoreVu0Context`, which nothing in the game calls (the mixer no longer saves the VU0
/// context, `snd_ee::ee_thread_pass`). Kept as a no-op for its override slot: it writes no
/// register and no memory.
pub fn restore_vu0_flags(_c: &mut Cpu, _status: u32) {}

// --- List `list-n5-snd-2`: more of the core API. -----------------------------------------------

const RUN_SERVICE_CALLBACKS: u32 = 0x003c_60e0;
const EE_VOICE_START: u32 = 0x003c_8158;
const PARSE_PT_HEADER: u32 = 0x003b_bda0;
const PLAY_PATCH: u32 = 0x003b_b588;

/// `u32[]` of 16-bit voice numbers: the voices kept out of the allocator.
const RESERVED_VOICES: u32 = 0x0050_ac20;
/// `u8*[speaker]`: per output channel a 256-entry gain table, indexed by `pan >> 8`.
const PAN_TABLES: u32 = 0x0050_ac38;
/// The change counter value `SND_RunChangeCallbacks` saw last.
const CHANGE_SEEN: u32 = 0x0044_c468;
/// The last handle serial handed out (a byte).
const HANDLE_SERIAL: u32 = 0x0044_c588;
/// The loaded banks (a pointer to 16-byte entries, the bank pointer first).
const BANKS: u32 = 0x0050_aadc;
/// The effect records of kinds 4 and 0x100 (kind 8 is [`FX_BUS`]), 20 bytes a voice.
const FX_RECORD_4: u32 = 0x0050_aae0;
const FX_RECORD_100: u32 = 0x0050_aaf4;

const ST_SERVICE_COUNT: u32 = 0x178;
const ST_SERVICE_FNS: u32 = 0x19c;
const ST_CHANGE_LIST: u32 = 0x1b4;
const ST_CHANGE_COUNT: u32 = 0x1c0;
/// `u8` count and `u16[]` masks of the voice groups (`numrendermodes`, `rendermode`).
#[cfg(test)]
const ST_GROUP_COUNT: u32 = 0x4c;
#[cfg(test)]
const ST_GROUP_MASKS: u32 = 0x4e;
/// `u16[layout][6]`: the output offsets per speaker layout (12 bytes a layout).
const ST_LAYOUT_TABLE: u32 = 0x2e0;

const SY_KEY_SEQ: u32 = 0x1ab8;
const SY_START_ADDRS: u32 = 0xeb0;
const SY_SPU_SHADOW: u32 = 0x840;
const SY_IOP_SHADOW: u32 = 0x9c0;
/// The SPU effect masks (`u64`) at the start of the voice parameters: the send switch and the
/// effect-enable switch.
const MASK_SEND: u32 = 0;
const MASK_FX: u32 = 8;

const CH_EE_PARAM: u32 = 0x14;
const CH_SERIAL: u32 = 0x26;
/// `s16`: the channel's stored volume.
const CH_SHORT_VOLUME: u32 = 0x3a;
/// `s8`: the effect-enable switch (the dry level's byte).
const CH_FX_ENABLE: u32 = 0x5f;

/// Sound start descriptor fields (`ChannelStartVoices`).
const D_PRIORITY: u32 = 0x02;
const D_CODEC: u32 = 0x13;
const D_ARG5C: u32 = 0x5c;
const D_ARG60: u32 = 0x60;
const D_BASE_PTR: u32 = 0x64;
const D_OFFSETS: u32 = 0x68;
const D_LOOPS: u32 = 0x80;
const D_STRETCH: u32 = 0x98;
/// The key-on sequence step per started voice.
const KEY_STEP: u32 = 0x80_0000;

/// Tag stream fields (`SND_ParseNextTag`): the read pointer, the tag, its value (payloads up to
/// 4 bytes), the payload pointer and length.
const TG_P: u32 = 0x0;
const TG_TAG: u32 = 0x4;
const TG_VALUE: u32 = 0x8;
const TG_PAYLOAD: u32 = 0xc;
const TG_LEN: u32 = 0x10;

/// Stream header (`hdr`), patch parameters (`out`) and extra info (`extra`) fields.
const HDR_RATE: u32 = 0x0;
const HDR_CHANNELS: u32 = 0x2;
const HDR_CODEC: u32 = 0x3;
const OUT_FLAGS: u32 = 0x8;
const OUT_CHAN_OFF: u32 = 0xc;
const OUT_MARKER_DATA: u32 = 0x48;
const OUT_MARKER_SIZE: u32 = 0x58;
const EX_OFFS: u32 = 0x4;

/// Voice group request fields: the wanted capability bits and the byte that lets 0x80 groups in.
const RQ_FLAGS: u32 = 0x18;
const RQ_B3: u32 = 0x3;

/// `127/32767`, the IOP send byte scale.
const SEND_SCALE_IOP: FpuF32 = FpuF32(0x3b7e_01fc);
/// `255.0`.
const K255: FpuF32 = FpuF32(0x437f_0000);

/// A halt: the machine stops with a message; the caller returns at once.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

// --- VU0 context. ------------------------------------------------------------------------------

/// `void SND_RestoreVu0Context(Vu0Context* ctx)` (0x3c08f8): the inverse of
/// `SND_SaveVu0Context`: ACC from the saved slot (`+0x1f0`, through `ACC = vf1 + vf0.x`), vf1 to
/// vf6, the MAC / status flags (`+0x200`, rebuilt by `SND_RestoreVu0Flags`), vf7 to vf31 and the
/// control register vi16 (`+0x204`).
///
/// A context saver: it writes the register file itself. ACC is the saved slot plus vf0.x, one
/// ADD per lane (the old `vadda` read the slot through vf1, which the load of `+0` then
/// overwrites); vf1 to vf6 hold their saved values at the `SND_RestoreVu0Flags` call, vf7 to
/// vf31 after it, vi16 is the saved status word. The MAC and status flags (the `vadda`'s, and
/// the ones `SND_RestoreVu0Flags` rebuilt) are not reproduced: nothing in the game calls this
/// function any more.
pub fn restore_vu0_context(c: &mut Cpu, ctx: u32) -> R<()> {
    let slot = |vf: u32| Addr(ctx.wrapping_add((vf - 1) * 0x10));
    let saved = Addr(ctx.wrapping_add(0x1f0)).read_vec4(c);
    let bc = vu0_scratch::vf(c, 0).x;
    let acc = Vec4 {
        x: saved.x + bc,
        y: saved.y + bc,
        z: saved.z + bc,
        w: saved.w + bc,
    };
    vu0_scratch::set_acc(c, 0b1111, acc);
    for vf in 1..=6u32 {
        let v = slot(vf).read_vec4(c);
        vu0_scratch::set_vf(c, vf as usize, 0b1111, v);
    }
    let flags = rd32(c, ctx.wrapping_add(0x200));
    call_restore_vu0_flags(c, flags)?;
    for vf in 7..=14u32 {
        let v = slot(vf).read_vec4(c);
        vu0_scratch::set_vf(c, vf as usize, 0b1111, v);
    }
    let status = rd32(c, ctx.wrapping_add(0x204));
    vu0_scratch::set_vi(c, 16, status);
    for vf in 15..=31u32 {
        let v = slot(vf).read_vec4(c);
        vu0_scratch::set_vf(c, vf as usize, 0b1111, v);
    }
    Ok(())
}

// --- Tag streams. ------------------------------------------------------------------------------

/// `u32 SND_ReadBigEndian(const u8* p, int n)` (0x3c72f8): an `n`-byte big-endian integer; 1, 2
/// and 3 byte fields are sign-extended, wider ones taken as they are (shifted out past 4). A
/// negative length ran (almost) forever: it halts.
pub fn read_big_endian(c: &mut Cpu, p: u32, n: i32) -> R<u32> {
    if n < 0 {
        return Err(halt(c, "SND_ReadBigEndian: negative length"));
    }
    let mut acc = 0u32;
    for k in 0..n as u32 {
        acc = (acc << 8).wrapping_add(rd8(c, p.wrapping_add(k)));
    }
    Ok(match n {
        1 if acc >= 0x80 => acc.wrapping_sub(0x100),
        2 if acc > 0x7fff => acc.wrapping_add(0xffff_0000),
        3 if acc > 0x7f_ffff => acc.wrapping_add(0xff00_0000),
        _ => acc,
    })
}

/// `int SND_ParseNextTag(TagStream* s)` (0x3c7388): skip 0xfc padding, read the next tag byte
/// (stored at `+4`); 0xff ends the stream (0); 0xfd and 0xfe are bare markers; otherwise the
/// length byte (0xff: a 4-byte big-endian length follows), the payload pointer and length are
/// noted, payloads of up to 4 bytes are decoded as a big-endian value, and the read pointer
/// moves past the payload. Returns 1.
pub fn parse_next_tag(c: &mut Cpu, s: u32) -> R<u32> {
    let mut p = rd32(c, s + TG_P);
    if rd8(c, p) == 0xfc {
        loop {
            p = p.wrapping_add(1);
            wr32(c, s + TG_P, p);
            if rd8(c, p) != 0xfc {
                break;
            }
        }
    }
    let p = rd32(c, s + TG_P);
    let tag = rd8(c, p);
    wr32(c, s + TG_TAG, tag);
    if tag == 0xff {
        return Ok(0);
    }
    wr32(c, s + TG_P, p.wrapping_add(1));
    if tag == 0xfd || tag == 0xfe {
        return Ok(1);
    }
    let len = rd8(c, p.wrapping_add(1));
    wr32(c, s + TG_LEN, len);
    if len == 0xff {
        let long = call_read_big_endian(c, p.wrapping_add(2), 4)?;
        let at = rd32(c, s + TG_P);
        wr32(c, s + TG_LEN, long);
        wr32(c, s + TG_P, at.wrapping_add(4));
    }
    let at = rd32(c, s + TG_P);
    let len = rd32(c, s + TG_LEN);
    let payload = at.wrapping_add(1);
    wr32(c, s + TG_P, payload);
    wr32(c, s + TG_PAYLOAD, payload);
    if len < 5 {
        let value = call_read_big_endian(c, payload, len)?;
        wr32(c, s + TG_VALUE, value);
    }
    let at = rd32(c, s + TG_P);
    let len = rd32(c, s + TG_LEN);
    wr32(c, s + TG_P, at.wrapping_add(len));
    Ok(1)
}

/// `void SND_ParseStreamHeader(int base, const u8* src, StreamHdr* hdr, PatchParams* out,
/// StreamExtra* extra, u8* isGstr)` (0x3bb820): parse an EA stream header (a tag list after a
/// 4-byte magic) into the header, the patch parameters and the extra info. A "GSTR" header goes
/// to `SND_ParsePtHeader` and sets `*isGstr`. After the tags every channel gets its output
/// offset from the layout table, and its data offset made absolute (`base +`) or relative to the
/// reference offset, by the output flags. The tag record and the six per-channel base values
/// are lent guest memory (`SND_ParseNextTag` fills the record).
pub fn parse_stream_header(
    c: &mut Cpu,
    base: u32,
    src: u32,
    hdr: u32,
    out: u32,
    extra: u32,
    is_gstr: u32,
) -> R<()> {
    lend(c, 0x40, |c, rec| {
        let vals = rec + 0x20;
        ssx3_game_libc::mem::call_memset(c, vals, 0, 0x18)?;
        ssx3_game_libc::mem::call_memset(c, hdr, 0, 4)?;
        ssx3_game_libc::mem::call_memset(c, out, 0, 0x68)?;
        ssx3_game_libc::mem::call_memset(c, extra, 0, 0x1c)?;
        // "PT" is a stream header, "GSTR" a PT header.
        let b: [u32; 4] = [
            rd8(c, src),
            rd8(c, src + 1),
            rd8(c, src + 2),
            rd8(c, src + 3),
        ];
        let pt = b[0] == b'P' as u32 && b[1] == b'T' as u32;
        let gstr = !pt && b == [b'G' as u32, b'S' as u32, b'T' as u32, b'R' as u32];
        if gstr {
            c.g[T0][0] = sx(extra);
            gcall(c, PARSE_PT_HEADER, [0, src, hdr, out])?;
            if is_gstr != 0 {
                wr8(c, is_gstr, 1);
            }
            return Ok(());
        }
        if is_gstr != 0 {
            wr8(c, is_gstr, 0);
        }
        call_init_patch_params(c, out)?;
        // Defaults: 22050 Hz, mono, codec 5; the tag reader starts after the magic.
        wr16(c, hdr + HDR_RATE, 0x5622);
        wr8(c, hdr + HDR_CHANNELS, 1);
        wr8(c, hdr + HDR_CODEC, 5);
        wr32(c, rec + TG_P, src.wrapping_add(4));
        wr32(c, extra, 0);
        let mut markers = 0u32;
        let mut flags = 8u32;
        let mut reference = 0u32;
        while call_parse_next_tag(c, rec)? != 0 {
            let id = rd32(c, rec + TG_TAG);
            let value = rec + TG_VALUE;
            let byte = |c: &mut Cpu, to: u32| {
                let v = rd8(c, value);
                wr8(c, to, v);
            };
            let word = |c: &mut Cpu, to: u32| {
                let v = rd32(c, value);
                wr32(c, to, v);
            };
            match id {
                0xa0 => byte(c, hdr + HDR_CODEC),
                0x9c..=0x9f => word(c, vals + 4 * (id - 0x9c)),
                0xa6 => word(c, vals + 0x10),
                0xa7 => word(c, vals + 0x14),
                0x98 | 0x99 | 0x9a | 0x9b | 0xa4 | 0xa5 => {
                    let (data, size) = match id {
                        0x98 => (0x18, 0x30),
                        0x99 => (0x1c, 0x34),
                        0x9a => (0x20, 0x38),
                        0x9b => (0x24, 0x3c),
                        0xa4 => (0x28, 0x40),
                        _ => (0x2c, 0x44),
                    };
                    let len = rd32(c, rec + TG_LEN);
                    let mem = crate::snd_memory::call_mem_alloc(c, len)?;
                    let payload = rd32(c, rec + TG_PAYLOAD);
                    let len = rd32(c, rec + TG_LEN);
                    wr32(c, out + data, mem);
                    crate::snd_memory::call_mem_copy(c, mem, payload, len)?;
                    let len = rd32(c, rec + TG_LEN);
                    wr32(c, out + size, len);
                }
                0x80 => byte(c, out + 7),
                0x82 => byte(c, hdr + HDR_CHANNELS),
                0x84 => {
                    let v = rd16(c, value);
                    wr16(c, hdr + HDR_RATE, v);
                }
                0x85 => word(c, extra),
                0x8a => reference = rd32(c, rec + TG_PAYLOAD),
                0x13 => byte(c, out + 5),
                0x0a => byte(c, out + 6),
                0x06 => byte(c, out + 2),
                0x8c => flags = rd32(c, value),
                0x88 => word(c, extra + EX_OFFS),
                0x89 => word(c, extra + EX_OFFS + 0x4),
                0x94 => word(c, extra + EX_OFFS + 0x8),
                0x95 => word(c, extra + EX_OFFS + 0xc),
                0xa2 => word(c, extra + EX_OFFS + 0x10),
                0xa3 => word(c, extra + EX_OFFS + 0x14),
                0x14 => {
                    let data = rd32(c, rec + TG_PAYLOAD);
                    let entry = out.wrapping_add(markers << 2);
                    let size = rd32(c, rec + TG_LEN);
                    wr32(c, entry + OUT_MARKER_DATA, data);
                    wr32(c, entry + OUT_MARKER_SIZE, size);
                    markers = markers.wrapping_add(1);
                }
                _ => {}
            }
        }
        wr16(c, out + OUT_FLAGS, flags);
        let mut ch = rd8(c, hdr + HDR_CHANNELS) as i32 - 1;
        while ch >= 0 {
            let n = ch as u32;
            let val_at = vals + 4 * n;
            if output_channels(c) == 2 && rd8(c, hdr + HDR_CHANNELS) == 2 {
                wr32(c, val_at, 0);
            }
            // out->chanOff[ch] = table[channels - 1][ch] + (u16)vals[ch]
            let channels = rd8(c, hdr + HDR_CHANNELS);
            let own = rd16(c, val_at);
            let row = channels.wrapping_sub(1).wrapping_mul(0xc);
            let table = rd16(
                c,
                (STATE + ST_LAYOUT_TABLE)
                    .wrapping_add(row)
                    .wrapping_add(2 * n),
            );
            wr16(c, out + OUT_CHAN_OFF + 2 * n, table.wrapping_add(own));
            let flags = rd16(c, out + OUT_FLAGS);
            let slot = extra + EX_OFFS + 4 * n;
            // Absolute offsets (flags & 0x14, or no flags): offs[ch] += base.
            if flags & 0x14 != 0 || flags == 0 {
                let v = base.wrapping_add(rd32(c, slot));
                wr32(c, slot, v);
            }
            // Relative to the reference (flags & 0x308, a reference set).
            if flags & 0x308 != 0 && reference != 0 {
                if n != 0 {
                    let own = rd32(c, slot);
                    let first = rd32(c, extra + EX_OFFS);
                    let at = rd32(c, reference);
                    wr32(c, slot, at.wrapping_add(own.wrapping_sub(first)));
                } else {
                    let at = rd32(c, reference);
                    wr32(c, extra + EX_OFFS, at);
                }
            }
            ch -= 1;
        }
        Ok(())
    })
}

// --- Callback lists. ---------------------------------------------------------------------------

/// `void SND_RunChangeCallbacks()` (0x3b54e0): when the library's change counter moved since the
/// last call, remember it and call every registered callback (`node->fn(node->arg)`, nodes
/// `{next, ?, fn, arg}`).
pub fn run_change_callbacks(c: &mut Cpu) -> R<()> {
    let count = rd32(c, STATE + ST_CHANGE_COUNT);
    if count == rd32(c, CHANGE_SEEN) {
        return Ok(());
    }
    let mut node = rd32(c, STATE + ST_CHANGE_LIST);
    wr32(c, CHANGE_SEEN, count);
    while node != 0 {
        let f = rd32(c, node.wrapping_add(8));
        let arg = rd32(c, node.wrapping_add(0xc));
        gcall(c, f, [arg])?;
        node = rd32(c, node);
    }
    Ok(())
}

/// `void SND_RunServiceCallbacks(void)` (0x3c60e0): when enabled, call each registered service
/// callback in order (the count is re-read after every call).
pub fn run_service_callbacks(c: &mut Cpu) -> R<()> {
    if rds8(c, STATE + ST_INSTALLED) == 0 || rds8(c, STATE + ST_SERVICE_COUNT) <= 0 {
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let f = rd32(c, STATE + ST_SERVICE_FNS + 4 * i);
        i += 1;
        gcall(c, f, NO_ARGS)?;
        if (i as i32) >= rds8(c, STATE + ST_SERVICE_COUNT) {
            return Ok(());
        }
    }
}

/// `int SND_TimerServiceCallback()` (0x3b5450): the sound timer's service tick: run the service
/// callbacks, return 0.
pub fn timer_service_callback(c: &mut Cpu) -> R<u32> {
    gcall(c, RUN_SERVICE_CALLBACKS, NO_ARGS)?;
    Ok(0)
}

// --- Small queries. ----------------------------------------------------------------------------

/// `short SND_GetVolume(int handle)` (0x3b86c0): the volume of the channel playing `handle`, or
/// -8 when the handle is not playing.
pub fn get_volume(c: &mut Cpu, handle: u32) -> R<u32> {
    let channel = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (channel as i32) < 0 {
        return Ok(-8i32 as u32);
    }
    let ch = chan_addr(c, channel);
    Ok(rds16(c, ch + CH_SHORT_VOLUME) as u32)
}

/// `int SND_IsVoiceReserved(int voice, int count)` (0x3ba078): 1 if `voice` is among the first
/// `count` entries of the reserved voice table, else 0.
pub fn is_voice_reserved(c: &mut Cpu, voice: i32, count: i32) -> u32 {
    for i in 0..count.max(0) as u32 {
        if rds16(c, RESERVED_VOICES + 2 * i) == voice {
            return 1;
        }
    }
    0
}

/// `void SND_GetPanGains(u16 pan, float* gains)` (0x3bc4c0): one gain per output channel,
/// `table[ch][pan >> 8] / 255.0`.
pub fn get_pan_gains(c: &mut Cpu, pan: u32, gains: u32) {
    let index = (pan & 0xffff) >> 8;
    if output_channels(c) == 0 {
        return;
    }
    let mut i = 0u32;
    loop {
        let table = rd32(c, PAN_TABLES + 4 * i);
        let level = rd8(c, table.wrapping_add(index));
        wrf(
            c,
            gains.wrapping_add(4 * i),
            FpuF32::from_i32(level as i32).div(K255),
        );
        i += 1;
        if i >= output_channels(c) {
            return;
        }
    }
}

/// `SndFxParams* SND_GetFxParams(int voice, unsigned flags)` (0x3b8218): the 20-byte parameter
/// record of `voice` in the table of the effect the flags select (`flags & 0x71c`: 8, 4 or
/// 0x100), or null for any other effect.
pub fn get_fx_params(voice: u32, flags: u32) -> u32 {
    let table = match flags & 0x71c {
        0x8 => FX_BUS,
        0x4 => FX_RECORD_4,
        0x100 => FX_RECORD_100,
        _ => return 0,
    };
    table.wrapping_add(voice.wrapping_mul(0x14))
}

/// `int SND_NextVoiceGroup(int* idx, Request* e)` (0x3c6158): walk the voice group table from
/// `*idx`, returning the first group mask that matches the request (the 0x71c type bits, then
/// the 0xe0 bits; groups with 0x80 only when `e->b3 == 1`) and moving `*idx` past it; 0 when the
/// table is exhausted (`*idx` then past the end).
pub fn next_voice_group(c: &mut Cpu, idx_ptr: u32, req: u32) -> u32 {
    let mut idx = rd32(c, idx_ptr);
    let count = |c: &mut Cpu| read_set(c, |s| s.num_render_modes) as i32;
    if (idx as i32) >= count(c) {
        return 0;
    }
    loop {
        let flags = rd16(c, req + RQ_FLAGS);
        let group = render_mode(c, idx);
        let want = flags & 0x71c;
        let mut found = if want == 0 {
            group & 0x71c
        } else {
            flags & group & 0x71c
        };
        let mut ok = want == 0 || found != 0;
        if ok {
            if flags & 0xe0 == 0 {
                found |= group & 0xe0;
            } else {
                let v = rd16(c, req + RQ_FLAGS) & group & 0xe0;
                found |= v;
                if v == 0 {
                    found = 0;
                    ok = false;
                }
            }
        }
        if ok && rds8(c, req + RQ_B3) != 1 && found & 0x80 != 0 {
            found = 0;
            ok = false;
        }
        if ok && found != 0 {
            wr32(c, idx_ptr, idx.wrapping_add(1));
            return found;
        }
        idx = idx.wrapping_add(1);
        wr32(c, idx_ptr, idx);
        if (idx as i32) >= count(c) {
            return 0;
        }
    }
}

/// `u8 SND_NextHandleSerial(void)` (0x3bb0c8): advance the 8-bit handle serial (0 is skipped)
/// until no allocated channel carries it, and return it. The old loop retried for ever when
/// every serial was taken: a bound of 1024 tries halts.
pub fn next_handle_serial(c: &mut Cpu) -> R<u32> {
    for _ in 0..0x400 {
        let next = rd8(c, HANDLE_SERIAL).wrapping_add(1);
        wr8(c, HANDLE_SERIAL, next);
        if next & 0xff == 0 {
            wr8(c, HANDLE_SERIAL, next.wrapping_add(1));
        }
        let count = rds16(c, STATE + ST_CHANNEL_COUNT);
        let mut taken = false;
        if count > 0 {
            let channels = rd32(c, STATE + ST_CHANNELS);
            let serial = rd8(c, HANDLE_SERIAL);
            for i in 0..count as u32 {
                let ch = channels.wrapping_add(i.wrapping_mul(CH_SIZE));
                if rds8(c, ch + CH_ALLOCATED) != 0 && rd8(c, ch + CH_SERIAL) == serial {
                    taken = true;
                    break;
                }
            }
        }
        if !taken {
            return Ok(rd8(c, HANDLE_SERIAL));
        }
    }
    Err(halt(
        c,
        "SND_NextHandleSerial: every handle serial is taken",
    ))
}

// --- Play, fades, sends. -----------------------------------------------------------------------

/// `int SND_Play(int bank, int patch, PlayParams* params)` (0x3b6820): validate the bank and the
/// patch index (-8 when bad), then play the bank's patch (`SND_PlayPatch(bank, patch pointer,
/// bank index, patch index, params)`) and return its handle. The old body also left `params` in
/// the third argument register of the validation call.
pub fn play(c: &mut Cpu, bank: u32, patch: u32, params: u32) -> R<u32> {
    if (crate::snd_lookup::call_bank_validate(c, bank)? as i32) >= 0 {
        let table = rd32(c, BANKS);
        let bank_ptr = rd32(c, table.wrapping_add(bank << 4));
        if (patch as i32) >= 0 && (patch as i32) < rd16(c, bank_ptr.wrapping_add(6)) as i32 {
            let record = crate::snd_lookup::call_bank_get_patch(c, bank_ptr, patch)?;
            c.g[T0][0] = sx(params);
            return gcall(c, PLAY_PATCH, [bank_ptr, record, bank, patch]);
        }
    }
    Ok(-8i32 as u32)
}

/// `int SND_FadeVolume(int handle, int frames, unsigned volume)` (0x3b8530): start a volume fade
/// on every channel of a handle: the target becomes `volume << 16` and the per-frame step
/// `(target - current) / frames` (one frame at least). Returns the handle's first channel (or
/// the error from `SND_HandleToChannel`).
pub fn fade_volume(c: &mut Cpu, handle: u32, frames: i32, volume: u32) -> R<u32> {
    let first = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (first as i32) < 0 {
        return Ok(first);
    }
    let frames = frames.max(1);
    let target = volume << 16;
    lend(c, 0x10, |c, cursor| {
        wr32(c, cursor, u32::MAX);
        while crate::snd_handles::call_next_handle_channel(c, first, cursor)? != 0 {
            let index = rd32(c, cursor);
            let ch = chan_addr(c, index);
            let current = rd32(c, ch + CH_SWEEP);
            wr32(c, ch + CH_SWEEP_TARGET, target);
            let step = div_i32(target.wrapping_sub(current) as i32, frames);
            wr32(c, ch + CH_SWEEP_STEP, step as u32);
        }
        Ok(first)
    })
}

/// `void SND_ChannelCalcSend(int slot, int channel)` (0x3ba740): the effect send level of send
/// slot `slot` of a channel: the product of the channel's two signed send bytes for that slot
/// and the effect's own level (`SND_GetFxParams(slot, flags)[2]`), divided by 64, stored as the
/// slot's `s16` send.
pub fn channel_calc_send(c: &mut Cpu, slot: u32, channel: u32) -> R<()> {
    let ch = chan_addr(c, channel);
    let flags = rd16(c, ch + CH_FLAGS);
    let record = call_get_fx_params(c, slot, flags)?;
    let sends = ch.wrapping_add(slot);
    let b = rds8(c, sends + 0x61);
    let a = rds8(c, sends + 0x60);
    let effect = rds8(c, record.wrapping_add(2));
    let level = a.wrapping_mul(b).wrapping_mul(effect) >> 6;
    wr16(c, ch.wrapping_add(slot << 1) + CH_SEND, level as u32);
    Ok(())
}

/// Set (or clear) the bit of `voice` in the 64-bit effect mask at `at`.
fn mask_bit(c: &mut Cpu, at: u32, voice: u32, on: bool) {
    let mask = c.ld(at);
    let bit = 1u64 << (voice & 63);
    c.sd(at, if on { mask | bit } else { mask & !bit });
}

/// The SPU voices' effect mask loop of `SND_ChannelApplySend` / `SND_ChannelApplyFxEnable`: per
/// voice (and its `+0x18` twin in output mode 2) the bit of the mask at `*params + mask_off` is
/// set where the switch (`field` of the channel, a halfword or a byte) is non-zero.
fn spu_effect_mask(c: &mut Cpu, ch: u32, field: u32, halfword: bool, mask_off: u32) {
    let on = |c: &mut Cpu| {
        if halfword {
            rds16(c, ch + field) != 0
        } else {
            rds8(c, ch + field) != 0
        }
    };
    if rd8(c, ch + CH_VOICE_COUNT) == 0 {
        return;
    }
    let mut i = 0u32;
    loop {
        let slot = ch + CH_VOICES + 2 * i;
        let flag = on(c);
        let params = rd32(c, SYNC + SY_PARAMS);
        let voice = rds16(c, slot) as u32;
        mask_bit(c, params.wrapping_add(mask_off), voice, flag);
        if spdif_mode(c) == 2 {
            let flag = on(c);
            let params = rd32(c, SYNC + SY_PARAMS);
            let voice = rds16(c, slot) as u32;
            mask_bit(
                c,
                params.wrapping_add(mask_off),
                voice.wrapping_add(MIRROR),
                flag,
            );
        }
        i += 1;
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return;
        }
    }
}

/// `int SND_ChannelApplySend(int channel, int send)` (0x3c27e0): push the channel's aux send
/// level to its voices. Returns 0.
///
/// ```text
/// SPU voices:  effect mask (u64 at *params) bit v (and v + 0x18 in output mode 2) =
///              send_levels[0] != 0
/// IOP voices:  params[(v - base) * 16 + send + 0x1ac] = (int)(volume * level * 127/32767)
/// EE voices:   SND_EeVoiceSetAuxSend(v - base - ee_base, send, volume * level / 32767)
/// ```
/// with `level = send_levels[send]`.
pub fn channel_apply_send(c: &mut Cpu, index: u32, send: u32) -> R<()> {
    let ch = chan_addr(c, index);
    let flags = rd16(c, ch + CH_FLAGS);
    if flags & F_SPU != 0 {
        spu_effect_mask(c, ch, CH_SEND, true, MASK_SEND);
        return Ok(());
    }
    let volume = rdf(c, ch + CH_VOLUME);
    let level = rds16(c, ch.wrapping_add(send << 1) + CH_SEND);
    let count = rd8(c, ch + CH_VOICE_COUNT);
    let product = volume * FpuF32::from_i32(level);
    if flags & F_IOP != 0 {
        let byte = (product * SEND_SCALE_IOP).to_i32() as u32;
        if count == 0 {
            return Ok(());
        }
        let mut i = 0u32;
        loop {
            let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
            let base = voices_spu(c);
            let params = rd32(c, SYNC + SY_PARAMS);
            let dst = params
                .wrapping_add(send)
                .wrapping_add(voice.wrapping_sub(base) << 4);
            wr8(c, dst.wrapping_add(0x1ac), byte);
            i += 1;
            if i >= rd8(c, ch + CH_VOICE_COUNT) {
                return Ok(());
            }
        }
    }
    let scaled = product.div(FULL_SCALE);
    if count == 0 {
        return Ok(());
    }
    let mut i = 0u32;
    loop {
        let base = voices_spu(c);
        let ee_base = voices_iop(c);
        let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
        c.f[12] = scaled.0;
        let local = voice.wrapping_sub(base.wrapping_add(ee_base));
        crate::snd_ee::call_voice_set_aux_send(c, local, send, c.f[12])?;
        i += 1;
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return Ok(());
        }
    }
}

/// `void SND_ChannelApplyFxEnable(int channel)` (0x3c2ec8): push the channel's effect-enable
/// switch to its voices. SPU voices get their bit (and the `+0x18` twin's in output mode 2) set
/// or cleared in the effect mask (`u64` at params + 8); IOP and EE voices take it through their
/// levels: `SND_ChannelApplyVolume(channel)`.
pub fn channel_apply_fx_enable(c: &mut Cpu, index: u32) -> R<()> {
    let ch = chan_addr(c, index);
    if rd16(c, ch + CH_FLAGS) & F_SPU != 0 {
        spu_effect_mask(c, ch, CH_FX_ENABLE, false, MASK_FX);
        return Ok(());
    }
    call_channel_apply_volume(c, index)?;
    Ok(())
}

// --- Voices. -----------------------------------------------------------------------------------

/// `int SND_ChannelStopVoices(int channel)` (0x3c2440): silence and release every voice of a
/// sound channel. SPU voices get their key word in the voice parameter table cleared (the
/// mirror voice `+0x18` too in output mode 2); IOP voices the word at `+0x1a0` of their 16-byte
/// block; EE voices are stopped with `SND_EeVoiceStop`. Each voice is then given back with
/// `SND_ChannelRelease`. Returns 0.
pub fn channel_stop_voices(c: &mut Cpu, channel: u32) -> R<()> {
    let ch = chan_addr(c, channel);
    let flags = rd16(c, ch + CH_FLAGS);
    let count = |c: &mut Cpu| rd8(c, ch + CH_VOICE_COUNT);
    if count(c) == 0 {
        return Ok(());
    }
    if flags & F_SPU != 0 {
        let mut i = 0u32;
        loop {
            let slot = ch + CH_VOICES + 2 * i;
            let voice = rds16(c, slot) as u32;
            let params = rd32(c, SYNC + SY_PARAMS);
            wr32(c, params.wrapping_add(voice << 3) + KEY_A, 0);
            let voice = rds16(c, slot) as u32;
            crate::snd_handles::call_channel_release(c, voice)?;
            if spdif_mode(c) == 2 {
                let voice = rds16(c, slot) as u32;
                let params = rd32(c, SYNC + SY_PARAMS);
                wr32(
                    c,
                    params.wrapping_add(voice.wrapping_add(MIRROR) << 3) + KEY_A,
                    0,
                );
            }
            i += 1;
            if i >= count(c) {
                return Ok(());
            }
        }
    }
    if flags & F_IOP != 0 {
        let mut i = 0u32;
        loop {
            let slot = ch + CH_VOICES + 2 * i;
            let voice = rds16(c, slot) as u32;
            let base = voices_spu(c);
            let params = rd32(c, SYNC + SY_PARAMS);
            wr32(
                c,
                params.wrapping_add(voice.wrapping_sub(base) << 4) + KEY_B,
                0,
            );
            let voice = rds16(c, slot) as u32;
            crate::snd_handles::call_channel_release(c, voice)?;
            i += 1;
            if i >= count(c) {
                return Ok(());
            }
        }
    }
    let mut i = 0u32;
    loop {
        let slot = ch + CH_VOICES + 2 * i;
        let base = voices_spu(c);
        let ee_base = voices_iop(c);
        let voice = rds16(c, slot) as u32;
        crate::snd_ee::call_voice_stop(c, voice.wrapping_sub(base.wrapping_add(ee_base)))?;
        let voice = rds16(c, slot) as u32;
        crate::snd_handles::call_channel_release(c, voice)?;
        i += 1;
        if i >= count(c) {
            return Ok(());
        }
    }
}

/// The start address of voice `i` of a start descriptor (`*desc->base_ptr + desc->offsets[i] -
/// desc->offsets[0]`) into the voice's start slot; the slot's address.
fn write_start_address(c: &mut Cpu, desc: u32, i: u32, voice: u32) -> u32 {
    let base_ptr = rd32(c, desc + D_BASE_PTR);
    let first = rd32(c, desc + D_OFFSETS);
    let own = rd32(c, desc + D_OFFSETS + 4 * i);
    let base = rd32(c, base_ptr);
    let slot = (SYNC + SY_START_ADDRS).wrapping_add(voice << 5);
    wr32(c, slot, base.wrapping_add(own.wrapping_sub(first)));
    slot
}

/// SPU voices of `SND_ChannelStartVoices`: the start address, the next key-on sequence tag into
/// the voice parameters and the SPU shadow (and the `+0x18` twin's, in output mode 2).
fn start_spu_voices(c: &mut Cpu, desc: u32, ch: u32) {
    if rd8(c, ch + CH_VOICE_COUNT) == 0 {
        return;
    }
    let mut i = 0u32;
    loop {
        let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
        let start = write_start_address(c, desc, i, voice);
        let seq = rd32(c, SYNC + SY_KEY_SEQ).wrapping_add(KEY_STEP);
        let params = rd32(c, SYNC + SY_PARAMS);
        wr32(c, SYNC + SY_KEY_SEQ, seq);
        let addr = rd32(c, start);
        wr32(c, params.wrapping_add(voice << 3) + KEY_A, addr | seq);
        let mode = spdif_mode(c);
        let addr = rd32(c, start);
        wr32(c, (SYNC + SY_SPU_SHADOW).wrapping_add(voice << 3), addr);
        if mode == 2 {
            let twin = voice.wrapping_add(MIRROR);
            let params = rd32(c, SYNC + SY_PARAMS);
            let seq = rd32(c, SYNC + SY_KEY_SEQ);
            let addr = rd32(c, start);
            wr32(c, params.wrapping_add(twin << 3) + KEY_A, addr | seq);
            let addr = rd32(c, start);
            wr32(c, (SYNC + SY_SPU_SHADOW).wrapping_add(twin << 3), addr);
        }
        i += 1;
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return;
        }
    }
}

/// IOP DSP voices of `SND_ChannelStartVoices`: as the SPU ones, into the IOP parameter blocks
/// (numbered from the IOP voice base) and a cleared shadow.
fn start_iop_voices(c: &mut Cpu, desc: u32, ch: u32) {
    if rd8(c, ch + CH_VOICE_COUNT) == 0 {
        return;
    }
    let mut i = 0u32;
    loop {
        let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
        let start = write_start_address(c, desc, i, voice);
        let first = voices_spu(c);
        let seq = rd32(c, SYNC + SY_KEY_SEQ).wrapping_add(KEY_STEP);
        let params = rd32(c, SYNC + SY_PARAMS);
        wr32(c, SYNC + SY_KEY_SEQ, seq);
        let addr = rd32(c, start);
        wr32(
            c,
            params.wrapping_add(voice.wrapping_sub(first) << 4) + KEY_B,
            addr | seq,
        );
        let first = voices_spu(c);
        wr32(
            c,
            (SYNC + SY_IOP_SHADOW).wrapping_add(voice.wrapping_sub(first) << 3),
            0,
        );
        i += 1;
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return;
        }
    }
}

/// `int SND_ChannelStartVoices(StartDesc* d, u8* base, int ch, int stretch, int distortion, int
/// lowpass, int highpass)` (0x3c3ee0): start the voices of sound channel `ch`. SPU channels (flag
/// 8): pitch, pan, effect enable and send, then per voice the start address and key-on tags. IOP
/// channels (0x100): pitch, pan, send, then the same into the IOP block. EE channels:
/// `SND_EeVoiceStart` per voice (the voice count goes in the seventh argument register; nine
/// to fourteen are the stack words `arg5c, arg60, 0, 0, priority, index`), then pitch, pan,
/// send, time stretch, distortion, low and high pass on the first voice, then
/// `SND_EeVoiceActivate` per voice. Returns 0.
#[allow(clippy::too_many_arguments)]
pub fn channel_start_voices(
    c: &mut Cpu,
    desc: u32,
    base: u32,
    channel: u32,
    stretch: u32,
    distortion: u32,
    lowpass: u32,
    highpass: u32,
) -> R<()> {
    let ch = chan_addr(c, channel);
    let flags = rd16(c, ch + CH_FLAGS);
    if flags & F_SPU != 0 {
        call_channel_apply_pitch(c, channel)?;
        call_channel_apply_pan(c, channel)?;
        call_channel_apply_fx_enable(c, channel)?;
        call_channel_apply_send(c, channel, 0)?;
        start_spu_voices(c, desc, ch);
        return Ok(());
    }
    if flags & F_IOP != 0 {
        call_channel_apply_pitch(c, channel)?;
        call_channel_apply_pan(c, channel)?;
        call_channel_apply_send(c, channel, 0)?;
        start_iop_voices(c, desc, ch);
        return Ok(());
    }
    // EE voices: start each one.
    let mut n = rd8(c, ch + CH_VOICE_COUNT);
    if n != 0 {
        lend(c, 0x30, |c, s| -> R<()> {
            let mut i = 0u32;
            loop {
                let priority = rds8(c, desc + D_PRIORITY) as u32;
                let arg5c = rd32(c, desc + D_ARG5C);
                let arg60 = rd32(c, desc + D_ARG60);
                let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
                let ee_first = voices_iop(c);
                let first = voices_spu(c);
                let off0 = rd32(c, desc + D_OFFSETS);
                let loop_off = rd32(c, desc + D_LOOPS + 4 * i);
                let off_i = rd32(c, desc + D_OFFSETS + 4 * i);
                let stretch_i = rd32(c, desc + D_STRETCH + 4 * i);
                let codec = rd8(c, desc + D_CODEC);
                let ee_param = rd32(c, ch + CH_EE_PARAM);
                wr32(c, s, arg5c);
                wr32(c, s + 0x8, arg60);
                wr32(c, s + 0x10, 0);
                wr32(c, s + 0x18, 0);
                wr32(c, s + 0x20, priority);
                wr32(c, s + 0x28, i);
                c.g[T0][0] = sx(base.wrapping_add(off0).wrapping_add(loop_off));
                c.g[T1][0] = sx(stretch_i);
                c.g[T2][0] = sx(n);
                c.g[T3][0] = sx(ee_param);
                gcall(
                    c,
                    EE_VOICE_START,
                    [
                        voice.wrapping_sub(first.wrapping_add(ee_first)),
                        codec,
                        1,
                        base.wrapping_add(off_i),
                    ],
                )?;
                n = rd8(c, ch + CH_VOICE_COUNT);
                i += 1;
                if i >= n {
                    return Ok(());
                }
            }
        })?;
    }
    // The channel parameters, on the first voice.
    let first = |c: &mut Cpu| rds16(c, ch + CH_VOICES) as u32;
    let v = first(c);
    call_channel_apply_pitch(c, v)?;
    let v = first(c);
    call_channel_apply_pan(c, v)?;
    let v = first(c);
    call_channel_apply_send(c, v, 0)?;
    let v = first(c);
    call_channel_apply_time_stretch(c, v, stretch)?;
    let v = first(c);
    call_channel_apply_distortion(c, v, distortion)?;
    let v = first(c);
    call_channel_apply_lowpass(c, v, lowpass)?;
    let v = first(c);
    call_channel_apply_highpass(c, v, highpass)?;
    // Activate each voice.
    if rd8(c, ch + CH_VOICE_COUNT) != 0 {
        let mut i = 0u32;
        loop {
            let ee_first = voices_iop(c);
            let first = voices_spu(c);
            let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
            crate::snd_ee::call_voice_activate(
                c,
                voice.wrapping_sub(first.wrapping_add(ee_first)),
            )?;
            i += 1;
            if i >= rd8(c, ch + CH_VOICE_COUNT) {
                break;
            }
        }
    }
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_add_tick_callback(c: &mut Cpu) {
    adapt(c, e_add_tick_callback)
}

fn e_add_tick_callback(c: &mut Cpu, a: &Args) -> Done {
    add_tick_callback(c, a.w(0));
    Ok(Out::VOID)
}

fn a_add_event_callback(c: &mut Cpu) {
    adapt(c, e_add_event_callback)
}

fn e_add_event_callback(c: &mut Cpu, a: &Args) -> Done {
    add_event_callback(c, a.w(0));
    Ok(Out::VOID)
}

fn a_mem_clamp_block(c: &mut Cpu) {
    adapt(c, e_mem_clamp_block)
}

fn e_mem_clamp_block(c: &mut Cpu, a: &Args) -> Done {
    mem_clamp_block(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_mem_init_heap(c: &mut Cpu) {
    adapt(c, e_mem_init_heap)
}

fn e_mem_init_heap(c: &mut Cpu, a: &Args) -> Done {
    mem_init_heap(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_random(c: &mut Cpu) {
    adapt(c, e_random)
}

fn e_random(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(random(c)))
}

fn a_get_group_voice_range(c: &mut Cpu) {
    adapt(c, e_get_group_voice_range)
}

fn e_get_group_voice_range(c: &mut Cpu, a: &Args) -> Done {
    get_group_voice_range(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_tick_stub(c: &mut Cpu) {
    tick_stub();
    ret(c);
}

fn a_channel_apply_pitch(c: &mut Cpu) {
    adapt(c, e_channel_apply_pitch)
}

fn e_channel_apply_pitch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_apply_pitch(c, a.w(0))?))
}

fn a_channel_apply_volume(c: &mut Cpu) {
    adapt(c, e_channel_apply_volume)
}

fn e_channel_apply_volume(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_volume(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_set_spu_reverb_mode(c: &mut Cpu) {
    adapt(c, e_set_spu_reverb_mode)
}

fn e_set_spu_reverb_mode(c: &mut Cpu, a: &Args) -> Done {
    set_spu_reverb_mode(c, a.w(0));
    Ok(Out::VOID)
}

fn a_set_spu_fx_volume(c: &mut Cpu) {
    adapt(c, e_set_spu_fx_volume)
}

fn e_set_spu_fx_volume(c: &mut Cpu, a: &Args) -> Done {
    set_spu_fx_volume(c, a.w(1));
    Ok(Out::VOID)
}

fn a_spu_mem_set_base(c: &mut Cpu) {
    adapt(c, e_spu_mem_set_base)
}

fn e_spu_mem_set_base(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        spu_mem_set_base(c, a.w(0) as i32, a.w(1) as i32) as u32
    ))
}

fn a_cents_to_pitch(c: &mut Cpu) {
    adapt(c, e_cents_to_pitch)
}

fn e_cents_to_pitch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cents_to_pitch(c, a.w(0) as i32)))
}

fn a_umul32x32(c: &mut Cpu) {
    adapt(c, e_umul32x32)
}

fn e_umul32x32(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(umul32x32(c, a.w(0), a.w(1))?))
}

fn a_tick(c: &mut Cpu) {
    adapt(c, e_tick)
}

fn e_tick(c: &mut Cpu, _: &Args) -> Done {
    tick(c)?;
    Ok(Out::VOID)
}

fn a_release_finished_voices(c: &mut Cpu) {
    adapt(c, e_release_finished_voices)
}

fn e_release_finished_voices(c: &mut Cpu, _: &Args) -> Done {
    release_finished_voices(c)?;
    Ok(Out::VOID)
}

fn a_channel_apply_pan(c: &mut Cpu) {
    adapt(c, e_channel_apply_pan)
}

fn e_channel_apply_pan(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_pan(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_set_volume(c: &mut Cpu) {
    adapt(c, e_set_volume)
}

fn e_set_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_volume(c, a.w(0), a.w(1))?))
}

fn a_udiv64by32(c: &mut Cpu) {
    adapt(c, e_udiv64by32)
}

fn e_udiv64by32(c: &mut Cpu, a: &Args) -> Done {
    let v = udiv64by32(a.d(0), a.w(1));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_restore_vu0_flags(c: &mut Cpu) {
    adapt(c, e_restore_vu0_flags)
}

fn e_restore_vu0_flags(c: &mut Cpu, a: &Args) -> Done {
    restore_vu0_flags(c, a.w(0));
    Ok(Out::VOID)
}

fn a_restore_vu0_context(c: &mut Cpu) {
    adapt(c, e_restore_vu0_context)
}

fn e_restore_vu0_context(c: &mut Cpu, a: &Args) -> Done {
    restore_vu0_context(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_read_big_endian(c: &mut Cpu) {
    adapt(c, e_read_big_endian)
}

fn e_read_big_endian(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_big_endian(c, a.w(0), a.w(1) as i32)?))
}

fn a_parse_next_tag(c: &mut Cpu) {
    adapt(c, e_parse_next_tag)
}

fn e_parse_next_tag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(parse_next_tag(c, a.w(0))?))
}

fn a_parse_stream_header(c: &mut Cpu) {
    adapt(c, e_parse_stream_header)
}

fn e_parse_stream_header(c: &mut Cpu, a: &Args) -> Done {
    parse_stream_header(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5))?;
    Ok(Out::VOID)
}

fn a_run_change_callbacks(c: &mut Cpu) {
    adapt(c, e_run_change_callbacks)
}

fn e_run_change_callbacks(c: &mut Cpu, _: &Args) -> Done {
    run_change_callbacks(c)?;
    Ok(Out::VOID)
}

fn a_run_service_callbacks(c: &mut Cpu) {
    adapt(c, e_run_service_callbacks)
}

fn e_run_service_callbacks(c: &mut Cpu, _: &Args) -> Done {
    run_service_callbacks(c)?;
    Ok(Out::VOID)
}

fn a_timer_service_callback(c: &mut Cpu) {
    adapt(c, e_timer_service_callback)
}

fn e_timer_service_callback(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(timer_service_callback(c)?))
}

fn a_get_volume(c: &mut Cpu) {
    adapt(c, e_get_volume)
}

fn e_get_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_volume(c, a.w(0))?))
}

fn a_is_voice_reserved(c: &mut Cpu) {
    adapt(c, e_is_voice_reserved)
}

fn e_is_voice_reserved(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_voice_reserved(
        c,
        a.w(0) as i32,
        a.w(1) as i32,
    )))
}

fn a_get_pan_gains(c: &mut Cpu) {
    adapt(c, e_get_pan_gains)
}

fn e_get_pan_gains(c: &mut Cpu, a: &Args) -> Done {
    get_pan_gains(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_get_fx_params(c: &mut Cpu) {
    adapt(c, e_get_fx_params)
}

fn e_get_fx_params(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, get_fx_params(a.w(0), a.w(1)));
    Ok(Out::VOID)
}

fn a_next_voice_group(c: &mut Cpu) {
    adapt(c, e_next_voice_group)
}

fn e_next_voice_group(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(next_voice_group(c, a.w(0), a.w(1))))
}

fn a_next_handle_serial(c: &mut Cpu) {
    adapt(c, e_next_handle_serial)
}

fn e_next_handle_serial(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(next_handle_serial(c)?))
}

fn a_play(c: &mut Cpu) {
    adapt(c, e_play)
}

fn e_play(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(play(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_fade_volume(c: &mut Cpu) {
    adapt(c, e_fade_volume)
}

fn e_fade_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fade_volume(c, a.w(0), a.w(1) as i32, a.w(2))?))
}

fn a_channel_calc_send(c: &mut Cpu) {
    adapt(c, e_channel_calc_send)
}

fn e_channel_calc_send(c: &mut Cpu, a: &Args) -> Done {
    channel_calc_send(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_channel_apply_send(c: &mut Cpu) {
    adapt(c, e_channel_apply_send)
}

fn e_channel_apply_send(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_apply_send(c, a.w(0), a.w(1)).map(|_| 0)?))
}

fn a_channel_apply_fx_enable(c: &mut Cpu) {
    adapt(c, e_channel_apply_fx_enable)
}

fn e_channel_apply_fx_enable(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_fx_enable(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_channel_stop_voices(c: &mut Cpu) {
    adapt(c, e_channel_stop_voices)
}

fn e_channel_stop_voices(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_stop_voices(c, a.w(0)).map(|_| 0)?))
}

fn a_channel_start_voices(c: &mut Cpu) {
    adapt(c, e_channel_start_voices)
}

fn e_channel_start_voices(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        channel_start_voices(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6))
            .map(|_| 0)?,
    ))
}

// --- List n5-snd-3: voice allocation, patch playing, configuration, bank upload. --------------

/// Callees, fields and data of the functions below (list `n5-snd-3`).
mod k {
    // Callees still register-level (or typed in this unit and called by address).
    pub const RANDOM: u32 = 0x003b_c5c8;
    pub const EE_SET_TIME_STRETCH: u32 = 0x003c_8b40;
    pub const EE_SET_DISTORTION: u32 = 0x003c_8b80;
    pub const EE_SET_HIGHPASS: u32 = 0x003c_8c30;
    pub const EE_SET_LOWPASS: u32 = 0x003c_8d00;
    pub const ALLOC_VOICES: u32 = 0x003b_a0b0;
    pub const START_VOICES: u32 = 0x003c_3ee0;
    pub const PLAY_PATCH_VOICES: u32 = 0x003b_b140;
    pub const NEXT_HANDLE_SERIAL: u32 = 0x003b_b0c8;
    pub const SET_DEFAULT_CONFIG: u32 = 0x003c_0c90;
    pub const APPLY_CONFIG: u32 = 0x003c_0e28;
    pub const MUTEX_INIT: u32 = 0x003c_3300;
    pub const MUTEX_DELETE: u32 = 0x003c_3358;
    pub const LOCK: u32 = 0x003b_58a0;
    pub const UNLOCK: u32 = 0x003b_58d8;
    pub const IOP_INIT: u32 = 0x003c_1b80;
    pub const IOP_SHUTDOWN: u32 = 0x003c_2268;
    pub const INIT_PAN_TABLES: u32 = 0x003b_c0b0;
    pub const REAL_ADDEXIT: u32 = 0x003e_4a30;
    pub const TIMER_SERVICE: u32 = 0x003b_5450;
    pub const ABORT_MSG: u32 = 0x003b_5470;
    pub const EXIT_HANDLER: u32 = 0x003b_c910;
    pub const BANK_REMOVE: u32 = 0x003b_6300;
    pub const BANK_FIND_FREE_SLOT: u32 = 0x003c_6500;

    // Guest data.
    /// `s16[]`: the voices picked by `SND_AllocVoices` (also the reserved-voice table).
    pub const SELECTED: u32 = 0x0050_ac20;
    /// The handle serial counter of `SND_AllocVoices` (`+= 0x100` per allocation).
    pub const SERIAL: u32 = 0x0044_c478;
    /// The platform capabilities word `SND_GetConfig` caches, and the flag that says it did.
    pub const CAPS_SEEN: u32 = 0x0044_c45c;
    pub const CAPS: u32 = 0x0044_c460;
    /// Set once the sound system task is registered.
    pub const SYSTASK_ADDED: u32 = 0x0044_c464;
    /// A byte `SND_Init` always writes (0x53).
    pub const INIT_BYTE: u32 = 0x0044_e180;
    /// The default envelope (`snddefaultenvelope`).
    pub const DEFAULT_ENVELOPE: u32 = 0x0044_c580;
    pub const MIDI_TABLE: u32 = 0x0044_c590;

    /// The rounds of a bounded wait (about a second of scanlines).
    pub const WAIT_ROUNDS: u32 = 0x4000;

    // State block (`SNDGLOBALSTATE`) fields not named at the top of the file.
    #[cfg(test)]
    pub const S_MAX_BANKS: u32 = 0x28;
    #[cfg(test)]
    pub const S_STEAL_EQUAL: u32 = 0x3c;
    pub const S_BANK_REMOVE: u32 = 0x1e4;
    pub const S_BANKS: u32 = 0x1f4;
    pub const S_MIXER_CONFIG: u32 = 0x2ec;
    pub const S_MIXER_CONFIG_END: u32 = 0x2ee;
    pub const S_CHANNELS_AUX: u32 = 0x330;
    pub const S_ABORT: u32 = 0x175;

    // Channel record (`CHANPUB`) fields not named at the top of the file.
    pub const CH_HANDLE: u32 = 0x00;
    pub const CH_PATNUM: u32 = 0x10;
    pub const CH_BANK: u32 = 0x12;
    pub const CH_FRAMES: u32 = 0x14;
    pub const CH_SUSTAIN_END: u32 = 0x18;
    pub const CH_AZIMUTH: u32 = 0x1c;
    pub const CH_ELEVATION: u32 = 0x1e;
    pub const CH_SAMPLE_RATE: u32 = 0x20;
    pub const CH_SAMPLE_REP: u32 = 0x22;
    pub const CH_PRIORITY: u32 = 0x2a;
    pub const CH_BUILTIN_VOL: u32 = 0x2b;
    pub const CH_MASTER: u32 = 0x28;
    pub const CH_TICK: u32 = 0x2c;
    pub const CH_PATCH_KEY: u32 = 0x26;
    pub const CH_PATCH_MASTER: u32 = 0x27;
    pub const CH_PROGRAMMED_VOL: u32 = 0x38;
    pub const CH_FADE: u32 = 0x30;
    pub const CH_BUILTIN_AZIMUTH: u32 = 0x4c;
    pub const CH_PROG_FX: u32 = 0x60;
    pub const CH_FX_SEND: u32 = 0x61;
    pub const CH_PITCH_BEND: u32 = 0x64;
    pub const CH_VOL_TABLE: u32 = 0x70;
    pub const CH_BEND_TABLE: u32 = 0x74;
    pub const CH_TIME_MULT: u32 = 0x6a;
    pub const CH_RELEASE_ENV: u32 = 0x5e;
    pub const CH_PITCH_LFO_DEPTH: u32 = 0x80;
    pub const CH_BEND_RANGE: u32 = 0x82;
    pub const CH_DETUNE: u32 = 0x84;
    pub const CH_PROG_PITCH: u32 = 0x88;

    // Patch header (`SNDIPATCHHEADER`) fields.
    pub const H_MASTER_RAND_DETUNE: u32 = 0x00;
    pub const H_PLATFORM_VER: u32 = 0x02;
    pub const H_NUMCHAN: u32 = 0x03;
    pub const H_DETUNE: u32 = 0x04;
    pub const H_RAND_DETUNE: u32 = 0x06;
    pub const H_VEL_MIN: u32 = 0x08;
    pub const H_VEL_MAX: u32 = 0x09;
    pub const H_KEY_MIN: u32 = 0x0a;
    pub const H_KEY_MAX: u32 = 0x0b;
    pub const H_PRIORITY: u32 = 0x0c;
    pub const H_BASE_KEY: u32 = 0x0d;
    pub const H_RELEASE_ENV: u32 = 0x0e;
    pub const H_NUM_ENV: u32 = 0x0f;
    pub const H_BEND_RANGE: u32 = 0x10;
    pub const H_PAN: u32 = 0x11;
    pub const H_RAND_PAN: u32 = 0x12;
    pub const H_SAMPLE_REP: u32 = 0x13;
    pub const H_VOL: u32 = 0x14;
    pub const H_RAND_VOL: u32 = 0x15;
    pub const H_FX_LEVEL0: u32 = 0x16;
    pub const H_NUM_USERDATA: u32 = 0x17;
    pub const H_RENDER_MODE: u32 = 0x18;
    pub const H_INITIAL_ENV_VOL: u32 = 0x1a;
    pub const H_LFO_VOL_LEN: u32 = 0x1b;
    pub const H_LFO_VOL_RAND: u32 = 0x1c;
    pub const H_LFO_PITCH_LEN: u32 = 0x1d;
    pub const H_LFO_PITCH_RAND: u32 = 0x1e;
    pub const H_PAN_MULT: u32 = 0x1f;
    pub const H_VOL_TABLE: u32 = 0x20;
    pub const H_BEND_TABLE: u32 = 0x24;
    pub const H_ENVELOPE: u32 = 0x28;
    pub const H_LFO_VOL: u32 = 0x2c;
    pub const H_LFO_PITCH: u32 = 0x30;
    pub const H_USERDATA: u32 = 0x34;
    pub const H_USERDATA_SIZE: u32 = 0x44;
    pub const H_LFO_PITCH_DEPTH: u32 = 0x54;
    pub const H_SAMPLE_RATE: u32 = 0x56;
    pub const H_TOTAL_FRAMES: u32 = 0x58;
    pub const H_SUSTAIN_START: u32 = 0x5c;
    pub const H_SUSTAIN_END: u32 = 0x60;
    pub const H_AUDIO_RAM: u32 = 0x64;
    /// `int[6]` sample offsets (`+0x68 .. +0x7c`) and loop offsets (`+0x80 .. +0x94`).
    pub const H_SAMPLE_OFFSET: u32 = 0x68;
    pub const H_LOOP_OFFSET: u32 = 0x80;
    pub const H_STRETCH_DATA: u32 = 0x98;
    pub const H_STRETCH_SIZE: u32 = 0xb0;
    pub const H_AZIMUTH_TABLE: u32 = 0xbc;
    pub const H_TIMBRE: u32 = 0xc8;

    // Play options (`SNDPLAYOPTS`).
    pub const N_VOLUME: u32 = 0x00;
    pub const N_BEND: u32 = 0x01;
    pub const N_KEY: u32 = 0x02;
    pub const N_VELOCITY: u32 = 0x03;
    pub const N_DRY: u32 = 0x04;
    pub const N_FX: u32 = 0x05;
    pub const N_AZIMUTH: u32 = 0x08;
    pub const N_ELEVATION: u32 = 0x0a;
    pub const N_PITCH_MULT: u32 = 0x0c;
    pub const N_TIME_MULT: u32 = 0x0e;
    pub const N_FILTER: u32 = 0x12;
    pub const N_LOWPASS: u32 = 0x14;
    pub const N_HIGHPASS: u32 = 0x16;

    // Bank header and entry.
    pub const B_NUM_PATCHES: u32 = 0x06;
    pub const B_HDR_SIZE: u32 = 0x08;
    pub const B_SPU_SIZE: u32 = 0x0c;
    pub const B_IOP_SIZE: u32 = 0x10;
    pub const B_PATCHES: u32 = 0x14;
    pub const BE_HDR: u32 = 0x00;
    pub const BE_IOP_DATA: u32 = 0x04;
    pub const BE_SPU_DATA: u32 = 0x08;
    pub const BE_LOCKED: u32 = 0x0c;
}

/// `int SND_RandomRange(int range)` (0x3c72a0): a random value in about `[-range, range)`:
/// `range` is clamped to `0..=0x10000`, then `((SND_Random() & 0x7fff) - 0x4000) * range >> 14`.
pub fn random_range(c: &mut Cpu, range: i32) -> R<i32> {
    let range = range.clamp(0, 0x10000);
    let r = gcall(c, k::RANDOM, NO_ARGS)?;
    Ok((((r & 0x7fff) as i32) - 0x4000).wrapping_mul(range) >> 14)
}

/// `u16 SND_MidiToVolume(int midi)` (0x3bc570): `table[midi]` (no range check).
pub fn midi_to_volume(c: &mut Cpu, midi: i32) -> u32 {
    rd16(c, k::MIDI_TABLE.wrapping_add((midi as u32) << 1))
}

/// Call `setter` for each voice of a channel of EE voices (flag 4): `setter(voice - (base_a +
/// base_b), a1)`, or with the float `f12` in its place of the second argument. Nothing for other
/// channels or a channel with no voices. The voice base is re-read after every call.
fn ee_voices_apply(c: &mut Cpu, index: u32, setter: u32, a1: u32, f12: Option<FpuF32>) -> R<()> {
    let ch = chan_addr(c, index);
    if rd16(c, ch + CH_FLAGS) & 4 == 0 || rd8(c, ch + CH_VOICE_COUNT) == 0 {
        return Ok(());
    }
    let mut i = 0u32;
    let mut base_a = voices_iop(c);
    loop {
        let base_b = voices_spu(c);
        let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
        i += 1;
        let local = voice.wrapping_sub(base_b.wrapping_add(base_a));
        match f12 {
            Some(f) => {
                c.f[12] = f.0;
                gcall(c, setter, [local])?;
            }
            None => {
                gcall(c, setter, [local, a1])?;
            }
        }
        if i >= rd8(c, ch + CH_VOICE_COUNT) {
            return Ok(());
        }
        base_a = voices_iop(c);
    }
}

/// `int SND_ChannelApplyTimeStretch(int channel, int ratio)` (0x3c3010): for a channel of EE
/// voices (flag 4), `SND_EeVoiceSetTimeStretch(voice - bases, ratio)` on each of its voices;
/// returns 0.
pub fn channel_apply_time_stretch(c: &mut Cpu, index: u32, ratio: u32) -> R<u32> {
    ee_voices_apply(c, index, k::EE_SET_TIME_STRETCH, ratio, None)?;
    Ok(0)
}

/// `void SND_ChannelApplyLowpass(int channel, int cutoff)` (0x3c3178): for a channel of EE voices
/// (flag 4), `SND_EeVoiceSetLowpass(voice - bases, cutoff / (rate * 0.5))` (the float in f12).
/// The division is the PS2 FPU's.
pub fn channel_apply_lowpass(c: &mut Cpu, index: u32, cutoff: i32) -> R<()> {
    let ch = chan_addr(c, index);
    if rd16(c, ch + CH_FLAGS) & 4 == 0 {
        return Ok(());
    }
    let rate = output_rate(c);
    let nyquist = FpuF32::from_i32(rate as i32) * FpuF32(0x3f00_0000);
    let f = FpuF32::from_i32(cutoff) * FpuF32::ONE.div(nyquist);
    ee_voices_apply(c, index, k::EE_SET_LOWPASS, 0, Some(f))
}

/// `void SND_ChannelApplyDistortion(int channel, int amount)` (0x3c30c8): for a channel of EE
/// voices (flag 4), `SND_EeVoiceSetDistortion(voice - bases, amount)` on each voice.
pub fn channel_apply_distortion(c: &mut Cpu, index: u32, amount: u32) -> R<()> {
    ee_voices_apply(c, index, k::EE_SET_DISTORTION, amount, None)
}

/// `void SND_ChannelApplyHighpass(int channel, int frequency)` (0x3c3250): as the distortion,
/// with `SND_EeVoiceSetHighpass`.
pub fn channel_apply_highpass(c: &mut Cpu, index: u32, frequency: u32) -> R<()> {
    ee_voices_apply(c, index, k::EE_SET_HIGHPASS, frequency, None)
}

/// `int SND_InitPatchParams(Patch* p)` (0x3c7218): reset a patch parameter block: volume 0x7f,
/// pan 0x40, range 8, everything else (flags, bytes 2 and 5 to 7, the six halfword and word
/// slots at `+0x0c` / `+0x18` and the two word arrays at `+0x48` / `+0x58`) zero. Returns 0.
pub fn init_patch_params(c: &mut Cpu, p: u32) -> u32 {
    wr8(c, p.wrapping_add(3), 0x7f);
    wr8(c, p.wrapping_add(4), 0x40);
    wr16(c, p.wrapping_add(8), 8);
    wr8(c, p.wrapping_add(2), 0);
    wr16(c, p, 0);
    for b in 5..8 {
        wr8(c, p.wrapping_add(b), 0);
    }
    for i in 0..4 {
        wr32(c, p.wrapping_add(0x48 + 4 * i), 0);
        wr32(c, p.wrapping_add(0x58 + 4 * i), 0);
    }
    for i in 0..6 {
        wr16(c, p.wrapping_add(0xc + 2 * i), 0);
        wr32(c, p.wrapping_add(0x18 + 4 * i), 0);
    }
    0
}

/// `void SND_IopReleaseChannelCallback(int index)` (0x3c0be8): release the channel `index`
/// shifted by the two voice bases (the IOP calls back with a slot number).
pub fn iop_release_channel_callback(c: &mut Cpu, index: u32) -> R<()> {
    let base_b = voices_spu(c);
    let base_a = voices_iop(c);
    crate::snd_handles::call_channel_release(c, index.wrapping_add(base_b).wrapping_add(base_a))?;
    Ok(())
}

/// `int SND_ChannelStartStreamVoices(?, int entry, int stretch, int distortion, int lowpass, int
/// highpass, u8* params, StartDesc* desc)` (0x3ce1b0): start the stream voices of channel
/// `entry`. Nothing for a channel that is done (flag 8) or not an EE channel (flag 4 missing);
/// otherwise each voice is started with `SND_EeVoiceStart` (the priority byte of `desc`, the byte
/// at `params + 3`, the word at `desc + 0x18 + 4 * i`, the channel's EE parameter, and the
/// stack words `-1, -1, 0, 0, priority, i`), the channel parameters are applied on the first
/// voice (pitch, pan, send, time stretch, distortion, low and high pass), and every voice is
/// activated. Returns 0.
#[allow(clippy::too_many_arguments)]
pub fn channel_start_stream_voices(
    c: &mut Cpu,
    index: u32,
    stretch: u32,
    distortion: u32,
    lowpass: u32,
    highpass: u32,
    params: u32,
    desc: u32,
) -> R<()> {
    let ch = chan_addr(c, index);
    let flags = rd16(c, ch + CH_FLAGS);
    if flags & 8 != 0 || flags & 4 == 0 {
        return Ok(());
    }
    let mut n = rd8(c, ch + CH_VOICE_COUNT);
    if n != 0 {
        lend(c, 0x30, |c, s| -> R<()> {
            let mut i = 0u32;
            let mut priority = rd8(c, desc.wrapping_add(7));
            loop {
                let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
                let ee_first = voices_iop(c);
                let first = voices_spu(c);
                let offset = rd32(c, desc.wrapping_add(0x18 + 4 * i));
                let byte3 = rd8(c, params.wrapping_add(3));
                let ee_param = rd32(c, ch + CH_EE_PARAM);
                wr32(c, s, u32::MAX);
                wr32(c, s + 0x8, u32::MAX);
                wr32(c, s + 0x10, 0);
                wr32(c, s + 0x18, 0);
                wr32(c, s + 0x20, priority);
                wr32(c, s + 0x28, i);
                c.g[T0][0] = u64::MAX;
                c.g[T1][0] = sx(offset);
                c.g[T2][0] = sx(n);
                c.g[T3][0] = sx(ee_param);
                gcall(
                    c,
                    EE_VOICE_START,
                    [
                        voice.wrapping_sub(first.wrapping_add(ee_first)),
                        byte3,
                        0,
                        0,
                    ],
                )?;
                n = rd8(c, ch + CH_VOICE_COUNT);
                i += 1;
                if i >= n {
                    return Ok(());
                }
                priority = rd8(c, desc.wrapping_add(7));
            }
        })?;
    }
    // The channel parameters, on the first voice.
    let first = |c: &mut Cpu| rds16(c, ch + CH_VOICES) as u32;
    let v = first(c);
    call_channel_apply_pitch(c, v)?;
    let v = first(c);
    call_channel_apply_pan(c, v)?;
    let v = first(c);
    call_channel_apply_send(c, v, 0)?;
    let v = first(c);
    call_channel_apply_time_stretch(c, v, stretch)?;
    let v = first(c);
    call_channel_apply_distortion(c, v, distortion)?;
    let v = first(c);
    call_channel_apply_lowpass(c, v, lowpass)?;
    let v = first(c);
    call_channel_apply_highpass(c, v, highpass)?;
    // Activate each voice.
    if rd8(c, ch + CH_VOICE_COUNT) != 0 {
        let mut i = 0u32;
        let mut ee_first = voices_iop(c);
        loop {
            let first = voices_spu(c);
            let voice = rds16(c, ch + CH_VOICES + 2 * i) as u32;
            i += 1;
            crate::snd_ee::call_voice_activate(
                c,
                voice.wrapping_sub(first.wrapping_add(ee_first)),
            )?;
            if i >= rd8(c, ch + CH_VOICE_COUNT) {
                break;
            }
            ee_first = voices_iop(c);
        }
    }
    Ok(())
}

/// `int SND_ChannelFindMaxVoice(int channel, int count)` (0x3c6580): the index of the voice with
/// the highest (non-negative) priority among the first `count` voice priorities (halfwords from
/// `+4` of the channel record), the first on ties; -1 if there is none.
pub fn channel_find_max_voice(c: &mut Cpu, channel: u32, count: i32) -> i32 {
    let mut best = -1i32;
    let mut found = -1i32;
    if count > 0 {
        let base = rd32(c, STATE + ST_CHANNELS)
            .wrapping_add(4)
            .wrapping_add(channel.wrapping_mul(CH_SIZE));
        for i in 0..count {
            let p = rds16(c, base.wrapping_add((i as u32) << 1));
            if best < p {
                best = p;
                found = i;
            }
        }
    }
    found
}

/// The channel record of voice `v` (read from the table pointer every time).
fn voice_record(c: &mut Cpu, v: i32) -> u32 {
    rd32(c, STATE + ST_CHANNELS).wrapping_add((v as u32).wrapping_mul(CH_SIZE))
}

/// `int SND_AllocVoices(int n, int priority, int* handle, int lo, int hi)` (0x3ba0b0): pick `n`
/// voices in `[lo, hi)`: the oldest free unreserved ones first, then the lowest priority below
/// `priority` (equal with the steal option; priorities above 100 are never stolen), oldest
/// first. With all `n` found, sort them, make the handle (serial `| first voice`), stop what the
/// stolen ones played, claim them (in use, start tick, priority) and link them to the first.
/// Returns the first voice, or -9.
pub fn alloc_voices(c: &mut Cpu, n: i32, tag: i32, out: u32, lo: i32, hi: i32) -> R<i32> {
    for i in 0..n.max(0) as u32 {
        wr16(c, k::SELECTED + 2 * i, 0xffff);
    }
    let serial = rd32(c, k::SERIAL).wrapping_add(0x100);
    wr32(c, k::SERIAL, serial);
    if (serial as i32) < 0 {
        wr32(c, k::SERIAL, 0);
    }
    let mut sel = 0i32;
    // Pass 1: for each of the n, the oldest free voice nobody reserved.
    for _ in 0..n.max(0) {
        let mut best = -1i32;
        let mut key = u32::MAX;
        for v in lo..hi {
            let chan = voice_record(c, v);
            if rds8(c, chan + CH_ALLOCATED) == 0
                && call_is_voice_reserved(c, v as u32, sel as u32)? == 0
            {
                let tick = rd32(c, chan + k::CH_TICK);
                if tick < key {
                    key = tick;
                    best = v;
                }
            }
        }
        if best >= 0 {
            wr16(c, k::SELECTED + 2 * sel as u32, best as u32);
            sel += 1;
        }
    }
    // Pass 2: steal the lowest priority below ours (or at it), the oldest of those.
    if sel < n {
        let mut round = sel;
        while round < n {
            let mut lim = if read_set(c, |s| s.steal_equal_priority_voices) != 0 {
                tag
            } else {
                tag.wrapping_sub(1)
            };
            let mut best = -1i32;
            let mut key = u32::MAX;
            for v in lo..hi {
                if call_is_voice_reserved(c, v as u32, sel as u32)? != 0 {
                    continue;
                }
                let chan = voice_record(c, v);
                let priority = rd8(c, chan + k::CH_PRIORITY);
                if priority < 0x65 {
                    let priority = priority as i32;
                    if priority < lim {
                        lim = priority;
                        key = rd32(c, chan + k::CH_TICK);
                        best = v;
                    } else if priority == lim {
                        let tick = rd32(c, chan + k::CH_TICK);
                        if tick < key {
                            key = tick;
                            best = v;
                        }
                    }
                }
            }
            if best >= 0 {
                wr16(c, k::SELECTED + 2 * sel as u32, best as u32);
                sel += 1;
                if sel >= n {
                    break;
                }
            }
            round += 1;
        }
    }
    if sel == n {
        take_voices(c, sel, tag, out)
    } else {
        Ok(-9)
    }
}

/// [`alloc_voices`] with all `sel` voices found: sort them, make the handle, stop what the
/// stolen voices played (their master's handle for a linked one), claim them, and link them to
/// the first, which holds the handle and the voice list. Returns the first voice.
fn take_voices(c: &mut Cpu, sel: i32, tag: i32, out: u32) -> R<i32> {
    loop {
        let mut sorted = true;
        if sel - 1 > 0 {
            for i in 0..(sel - 1) as u32 {
                let a = rds16(c, k::SELECTED + 2 * i);
                let b = rds16(c, k::SELECTED + 2 * i + 2);
                if b < a {
                    wr16(c, k::SELECTED + 2 * i, b as u32);
                    wr16(c, k::SELECTED + 2 * i + 2, a as u32);
                    sorted = false;
                }
            }
        }
        if sorted {
            break;
        }
    }
    let handle = rd32(c, k::SERIAL) | rds16(c, k::SELECTED) as u32;
    wr32(c, out, handle);
    let result = rds16(c, k::SELECTED);
    for i in 0..sel.max(0) as u32 {
        let v = rds16(c, k::SELECTED + 2 * i) as u32;
        let chans = rd32(c, STATE + ST_CHANNELS);
        let chan = chans.wrapping_add(v.wrapping_mul(CH_SIZE));
        let in_use = rds8(c, chan + CH_ALLOCATED) != 0;
        let mut h = rd32(c, chan + k::CH_HANDLE);
        if in_use {
            if (h as i32) < 0 {
                let master = rds16(c, chan + k::CH_MASTER) as u32;
                h = rd32(
                    c,
                    chans
                        .wrapping_add(master.wrapping_mul(CH_SIZE))
                        .wrapping_add(k::CH_HANDLE),
                );
            }
            crate::snd_handles::call_stop(c, h)?;
        }
        wr8(c, chan + CH_ALLOCATED, 1);
        let tick = rd32(c, STATE + ST_TICKS);
        wr32(c, chan + k::CH_TICK, tick);
        wr8(c, chan + k::CH_PRIORITY, tag as u32);
    }
    // The first voice holds the handle and the list; the others point to it.
    let first = rds16(c, k::SELECTED) as u32;
    let stored = rd32(c, out);
    let chans = rd32(c, STATE + ST_CHANNELS);
    let chan0 = chans.wrapping_add(first.wrapping_mul(CH_SIZE));
    wr32(c, chan0 + k::CH_HANDLE, stored);
    let v0 = rd16(c, k::SELECTED);
    wr16(c, chan0 + CH_VOICES, v0);
    wr16(c, chan0 + k::CH_MASTER, 0xffff);
    if sel > 1 {
        for i in 1..sel as u32 {
            let chans = rd32(c, STATE + ST_CHANNELS);
            let chan0 = chans.wrapping_add((rds16(c, k::SELECTED) as u32).wrapping_mul(CH_SIZE));
            let vi = rd16(c, k::SELECTED + 2 * i);
            wr16(c, chan0 + CH_VOICES + 2 * i, vi);
            let chan_i =
                chans.wrapping_add((rds16(c, k::SELECTED + 2 * i) as u32).wrapping_mul(CH_SIZE));
            wr32(c, chan_i + k::CH_HANDLE, u32::MAX);
            let master = rd16(c, k::SELECTED);
            wr16(c, chan_i + k::CH_MASTER, master);
        }
    }
    Ok(result)
}

/// `int SND_ParsePatch(u8** src, Patch* patch)` (0x3baac0): parse a patch's tag stream
/// (`SND_ParseNextTag`) into the header `patch`. Tags `0..0x2a` and `0x80..0xad` keep their
/// value and payload pointer in tables (preset with the defaults: volume 0x7f, key 0x3c, pan
/// 0x40, one channel, rate 0x5622, ...); tag 0x14 appends its payload to the user-data list,
/// tags 0x98 to 0x9b, 0xa4 and 0xa5 set the six time-stretch data pointers and sizes. The stream
/// ends at 0xff (returns 0) or at the 0xfe marker (returns 1: another timbre follows). Then the
/// tables go into the header fields, each channel's azimuth is the layout table's for the
/// channel count plus the patch's offset (none in output mode 2 for stereo patches), and `*src`
/// advances past the tags. The value and payload tables are Rust arrays; the tag record and
/// the six azimuth offsets are lent guest memory (a register-level callee fills them).
pub fn parse_patch(c: &mut Cpu, src: u32, patch: u32) -> R<u32> {
    lend(c, 0x40, |c, rec| {
        let offsets = rec + 0x20;
        ssx3_game_libc::mem::call_memset(c, offsets, 0, 0x18)?;
        let start = rd32(c, src);
        wr32(c, patch.wrapping_add(k::H_TIMBRE), start);
        wr32(c, rec + TG_P, start);
        let mut stc = [0u32; 43];
        let mut pstc = [0u32; 43];
        let mut stp = [0u32; 46];
        let mut pstp = [0u32; 46];
        for i in 0..6u32 {
            wr32(c, patch.wrapping_add(k::H_STRETCH_DATA + 4 * i), 0);
            wr16(c, patch.wrapping_add(k::H_STRETCH_SIZE + 2 * i), 0);
        }
        // The defaults.
        wr8(c, patch.wrapping_add(k::H_NUM_USERDATA), 0);
        stc[2] = 0x7f;
        stc[4] = 0x7f;
        stc[7] = 0x3c;
        stc[8] = u32::MAX;
        stc[9] = 1;
        stc[12] = 0x40;
        stc[14] = 0x7f;
        stc[25] = k::DEFAULT_ENVELOPE;
        stc[28] = 0x7f;
        stc[37] = 1;
        stp[2] = 1;
        stp[4] = 0x5622;
        stp[6] = u32::MAX;
        stp[7] = u32::MAX;
        stp[12] = 8;
        stp[32] = 5;
        let mut result = 0u32;
        // The tag loop.
        loop {
            if call_parse_next_tag(c, rec)? == 0 {
                break;
            }
            let tag = rd32(c, rec + TG_TAG) as i32;
            let value = rd32(c, rec + TG_VALUE);
            let payload = rd32(c, rec + TG_PAYLOAD);
            if tag < 43 {
                if tag < 0 {
                    return Err(halt(c, "SND_ParsePatch: a negative tag"));
                }
                stc[tag as usize] = value;
                pstc[tag as usize] = payload;
                if tag == 0x14 {
                    // A user-data block: payload and length go on the header's list.
                    let len = rd32(c, rec + TG_LEN);
                    let n = rds8(c, patch.wrapping_add(k::H_NUM_USERDATA)) as u32;
                    wr32(
                        c,
                        patch.wrapping_add(k::H_USERDATA).wrapping_add(4 * n),
                        payload,
                    );
                    wr32(
                        c,
                        patch.wrapping_add(k::H_USERDATA_SIZE).wrapping_add(4 * n),
                        len,
                    );
                    let count = rd8(c, patch.wrapping_add(k::H_NUM_USERDATA));
                    wr8(
                        c,
                        patch.wrapping_add(k::H_NUM_USERDATA),
                        count.wrapping_add(1),
                    );
                }
                continue;
            }
            let high = (tag as u32).wrapping_sub(0x80);
            if high < 0x2e {
                stp[high as usize] = value;
                pstp[high as usize] = payload;
                let slot = match tag {
                    0x98 => Some(0u32),
                    0x99 => Some(1),
                    0x9a => Some(2),
                    0x9b => Some(3),
                    0xa4 => Some(4),
                    0xa5 => Some(5),
                    _ => None,
                };
                if let Some(slot) = slot {
                    let size = rd16(c, rec + TG_LEN);
                    wr32(c, patch.wrapping_add(k::H_STRETCH_DATA + 4 * slot), payload);
                    wr16(c, patch.wrapping_add(k::H_STRETCH_SIZE + 2 * slot), size);
                }
            } else if tag == 0xfe {
                result = 1;
                break;
            }
        }
        // The tables into the header fields. A table tag's value is the offset of its data from
        // the tag's payload.
        let p = patch;
        let at = |off: u32| p.wrapping_add(off);
        wr8(c, at(k::H_VEL_MIN), stc[1]);
        wr8(c, at(k::H_VEL_MAX), stc[2]);
        wr8(c, at(k::H_KEY_MIN), stc[3]);
        wr8(c, at(k::H_KEY_MAX), stc[4]);
        wr8(c, at(k::H_PRIORITY), stc[6]);
        wr8(c, at(k::H_BASE_KEY), stc[7]);
        wr8(c, at(k::H_RELEASE_ENV), stc[8]);
        wr8(c, at(k::H_NUM_ENV), stc[9]);
        wr8(c, at(k::H_BEND_RANGE), stc[10]);
        wr8(c, at(k::H_PAN), stc[12]);
        wr8(c, at(k::H_RAND_PAN), stc[13]);
        wr8(c, at(k::H_VOL), stc[14]);
        wr8(c, at(k::H_RAND_VOL), stc[15]);
        wr16(c, at(k::H_DETUNE), stc[16]);
        wr16(c, at(k::H_RAND_DETUNE), stc[17]);
        wr32(c, at(k::H_VOL_TABLE), pstc[18].wrapping_add(stc[18]));
        wr8(c, at(k::H_FX_LEVEL0), stc[19]);
        wr32(c, at(k::H_BEND_TABLE), pstc[23].wrapping_add(stc[23]));
        wr32(c, at(k::H_ENVELOPE), pstc[25].wrapping_add(stc[25]));
        wr32(c, at(k::H_LFO_VOL), pstc[29].wrapping_add(stc[29]));
        wr32(c, at(k::H_LFO_PITCH), pstc[32].wrapping_add(stc[32]));
        wr32(c, at(k::H_LOOP_OFFSET), stc[26]);
        for i in 0..5 {
            wr32(c, at(k::H_LOOP_OFFSET + 4 + 4 * i), stc[38 + i as usize]);
        }
        wr8(c, at(k::H_INITIAL_ENV_VOL), stc[28]);
        wr8(c, at(k::H_LFO_VOL_LEN), stc[30]);
        wr8(c, at(k::H_LFO_VOL_RAND), stc[31]);
        wr8(c, at(k::H_LFO_PITCH_LEN), stc[33]);
        wr16(c, at(k::H_LFO_PITCH_DEPTH), stc[34]);
        wr8(c, at(k::H_LFO_PITCH_RAND), stc[35]);
        wr16(c, p, stc[36]);
        wr8(c, at(k::H_PAN_MULT), stc[37]);
        wr8(c, at(k::H_PLATFORM_VER), stp[0]);
        wr8(c, at(k::H_SAMPLE_REP), stp[32]);
        wr16(c, at(k::H_SAMPLE_RATE), stp[4]);
        wr32(c, at(k::H_TOTAL_FRAMES), stp[5]);
        wr32(c, at(k::H_SUSTAIN_START), stp[6]);
        wr32(c, at(k::H_SUSTAIN_END), stp[7]);
        wr16(c, at(k::H_RENDER_MODE), stp[12]);
        wr32(c, at(k::H_AUDIO_RAM), pstp[10]);
        let numchan = stp[2] & 0xff;
        wr8(c, at(k::H_NUMCHAN), numchan);
        // Sample offsets: stp[8, 9, 20, 21, 34, 35]; azimuth offsets: stp[28 .. 31, 38, 39].
        for (i, (s, a)) in [(8, 28), (9, 29), (20, 30), (21, 31), (34, 38), (35, 39)]
            .into_iter()
            .enumerate()
        {
            wr32(c, at(k::H_SAMPLE_OFFSET + 4 * i as u32), stp[s]);
            wr32(c, offsets + 4 * i as u32, stp[a]);
        }
        // Each channel's azimuth: the layout table's plus the patch's offset.
        if (1..=0x7f).contains(&numchan) {
            let mut i = 0u32;
            loop {
                let n = rds8(c, at(k::H_NUMCHAN));
                if output_channels(c) == 2 && n == 2 {
                    wr32(c, offsets + 4 * i, 0);
                }
                let offset = rd16(c, offsets + 4 * i);
                let n = rds8(c, at(k::H_NUMCHAN));
                let row = (n.wrapping_sub(1)).wrapping_mul(0xc) as u32;
                let layout = rd16(
                    c,
                    (STATE + ST_LAYOUT_TABLE)
                        .wrapping_add(2 * i)
                        .wrapping_add(row),
                );
                wr16(
                    c,
                    at(k::H_AZIMUTH_TABLE + 2 * i),
                    layout.wrapping_add(offset),
                );
                i += 1;
                if (i as i32) >= rds8(c, at(k::H_NUMCHAN)) {
                    break;
                }
            }
        }
        let end = rd32(c, rec + TG_P);
        wr32(c, src, end);
        Ok(result)
    })
}

/// A random remainder as the divider gives it (`divu`: a zero divisor leaves the dividend).
fn urem(n: u32, d: u32) -> u32 {
    if d == 0 { n } else { n % d }
}

/// `int SND_PlayPatchVoices(int bank, int patch_no, u8* base, Note* note, Header* hdr, int key,
/// int velocity, int detune)` (0x3bb140): for each voice group of the timbre `hdr`, allocate its
/// voices and set the channel up (pan to azimuth with the random spread, pitch from key, base
/// key, detune and the random spreads, volume and bend tables, the built-in volume scaled by the
/// velocity, the envelope and its first step, the LFO tables and random phases, the voice list
/// and sends), then start the voices. When starting fails the voices are released and the next
/// group is tried. Returns the handle (-9 when no group started).
#[allow(clippy::too_many_arguments)]
pub fn play_patch_voices(
    c: &mut Cpu,
    bank: u32,
    patch_no: u32,
    base: u32,
    note: u32,
    hdr: u32,
    key: i32,
    velocity: i32,
    detune: i32,
) -> R<i32> {
    let note_vol = rds8(c, note.wrapping_add(k::N_VOLUME));
    let note_bend = rds8(c, note.wrapping_add(k::N_BEND));
    let note_fx = rds8(c, note.wrapping_add(k::N_FX));
    let h = |off: u32| hdr.wrapping_add(off);
    let n = |off: u32| note.wrapping_add(off);
    // Scratch words: `+0` lowest voice, `+4` highest, `+8` the handle, `+0xc` the group cursor.
    lend(c, 0x10, |c, buf| {
        wr32(c, buf + 8, -9i32 as u32);
        wr32(c, buf + 0xc, 0);
        loop {
            let group = call_next_voice_group(c, buf + 0xc, hdr)?;
            if group == 0 {
                return Ok(rd32(c, buf + 8) as i32);
            }
            call_get_group_voice_range(c, group, buf, buf + 4)?;
            let hi = rd32(c, buf + 4);
            let numchan = rds8(c, h(k::H_NUMCHAN));
            let priority = rds8(c, h(k::H_PRIORITY));
            let lo = rd32(c, buf);
            c.g[T0][0] = sx(hi);
            let voice = gcall(
                c,
                k::ALLOC_VOICES,
                [numchan as u32, priority as u32, buf + 8, lo],
            )? as i32;
            if voice < 0 {
                continue;
            }
            let ch =
                rd32(c, STATE + ST_CHANNELS).wrapping_add((voice as u32).wrapping_mul(CH_SIZE));
            // Pan, with a random spread, to the built-in azimuth.
            let rand_pan = rds8(c, h(k::H_RAND_PAN));
            let mut pan = rds8(c, h(k::H_PAN));
            if rand_pan != 0 {
                let r = call_random_range(c, rand_pan as u32)? as i32;
                pan = pan.wrapping_add(r).clamp(0, 127);
            }
            let azimuth = call_midi_to_volume(c, pan as u32)?;
            wr16(c, ch + k::CH_BUILTIN_AZIMUTH, azimuth);
            // Pitch: the header's, minus 100 cents per key below the base key, plus the shared
            // and the random detune.
            let mut pitch = rd16(c, h(k::H_DETUNE)) as i32;
            pitch = pitch.wrapping_sub(
                rds8(c, h(k::H_BASE_KEY))
                    .wrapping_sub(key)
                    .wrapping_mul(100),
            );
            if detune != 0 {
                pitch = pitch.wrapping_add(detune);
            }
            wr16(c, ch + k::CH_DETUNE, pitch as u32);
            let rand_detune = rds16(c, h(k::H_RAND_DETUNE));
            if rand_detune != 0 {
                let r = call_random_range(c, rand_detune as u32)? as i32;
                let v = (rd16(c, ch + k::CH_DETUNE) as i32).wrapping_add(r);
                wr16(c, ch + k::CH_DETUNE, v as u32);
            }
            let vol_table = rd32(c, h(k::H_VOL_TABLE));
            wr32(c, ch + k::CH_VOL_TABLE, vol_table);
            wr32(c, ch + k::CH_PROGRAMMED_VOL, (note_vol as u32) << 16);
            let bend_table = rd32(c, h(k::H_BEND_TABLE));
            wr32(c, ch + k::CH_BEND_TABLE, bend_table);
            wr32(c, ch + k::CH_FADE, 0);
            // Volume, with a random spread, clamped, scaled by the velocity.
            let rand_vol = rds8(c, h(k::H_RAND_VOL));
            let mut vol = rds8(c, h(k::H_VOL));
            if rand_vol != 0 {
                let r = call_random_range(c, rand_vol as u32)? as i32;
                vol = vol.wrapping_add(r);
            }
            let vol = vol.clamp(0, 127);
            wr8(
                c,
                ch + k::CH_BUILTIN_VOL,
                div_i32(vol.wrapping_mul(velocity), 127) as u32,
            );
            wr8(c, ch + k::CH_PITCH_BEND, note_bend as u32);
            let bend_range = rds8(c, h(k::H_BEND_RANGE)).wrapping_mul(100) as u32;
            wr16(c, ch + k::CH_BEND_RANGE, bend_range);
            // The envelope: its first segment's step.
            let envelope = rd32(c, h(k::H_ENVELOPE));
            wr32(c, ch + CH_ENV_TABLE, envelope);
            let env_vol = rds8(c, h(k::H_INITIAL_ENV_VOL));
            wr8(c, ch + CH_ENV_SEGMENT, 0);
            wr32(c, ch + CH_ENV_LEVEL, (env_vol as u32) << 16);
            let segments = rd8(c, h(k::H_NUM_ENV));
            wr8(c, ch + CH_ENV_SEGMENTS, segments);
            let release = rd8(c, h(k::H_RELEASE_ENV));
            wr8(c, ch + k::CH_RELEASE_ENV, release);
            let ticks = rd32(c, envelope);
            wr32(c, ch + CH_ENV_TICKS, ticks);
            if (ticks as i32) < 0 {
                wr32(c, ch + CH_ENV_TICKS, 0x7fff_ffff);
            }
            let table = rd32(c, ch + CH_ENV_TABLE);
            let level = rd32(c, ch + CH_ENV_LEVEL);
            let target = rd32(c, table.wrapping_add(4));
            let duration = rd32(c, ch + CH_ENV_TICKS);
            let step = div_i32((target << 16).wrapping_sub(level) as i32, duration as i32);
            wr32(c, ch + CH_ENV_STEP, step as u32);
            // The LFO tables and lengths.
            let lfo_vol = rd32(c, h(k::H_LFO_VOL));
            wr32(c, ch + CH_VOL_LFO, lfo_vol);
            let lfo_pitch = rd32(c, h(k::H_LFO_PITCH));
            wr32(c, ch + CH_PITCH_LFO, lfo_pitch);
            let len = rd8(c, h(k::H_LFO_VOL_LEN));
            wr8(c, ch + CH_VOL_LFO_LEN, len);
            let len = rd8(c, h(k::H_LFO_PITCH_LEN));
            wr8(c, ch + CH_PITCH_LFO_LEN, len);
            let depth = rd16(c, h(k::H_LFO_PITCH_DEPTH));
            wr16(c, ch + k::CH_PITCH_LFO_DEPTH, depth);
            // LFO phases: random within the lengths.
            if rds8(c, h(k::H_LFO_VOL_RAND)) == 0 {
                wr8(c, ch + CH_VOL_LFO_POS, 0);
            } else {
                let r = gcall(c, k::RANDOM, NO_ARGS)?;
                let d = rds8(c, h(k::H_LFO_VOL_RAND)) as u32;
                wr8(c, ch + CH_VOL_LFO_POS, urem(r, d));
            }
            if rd8(c, h(k::H_LFO_PITCH_RAND)) == 0 {
                wr8(c, ch + CH_PITCH_LFO_POS, 0);
            } else {
                let r = gcall(c, k::RANDOM, NO_ARGS)?;
                let d = rd8(c, h(k::H_LFO_PITCH_LEN));
                wr8(c, ch + CH_PITCH_LFO_POS, urem(r, d));
            }
            // The voice list and the play options.
            let time_mult = rd16(c, n(k::N_TIME_MULT));
            wr16(c, ch + k::CH_TIME_MULT, time_mult);
            let pitch_mult = rd16(c, n(k::N_PITCH_MULT));
            wr16(c, ch + CH_PITCH_CACHE, 0);
            wr16(c, ch + k::CH_PROG_PITCH, pitch_mult);
            crate::snd_handles::call_channel_calc_pitch(c, voice as u32)?;
            wr16(c, ch + k::CH_BANK, bank);
            let builtin = rd16(c, ch + k::CH_BUILTIN_AZIMUTH);
            wr16(c, ch + k::CH_PATNUM, patch_no);
            let azimuth = builtin.wrapping_add(rd16(c, n(k::N_AZIMUTH)));
            wr16(c, ch + k::CH_AZIMUTH, azimuth);
            let elevation = rd16(c, n(k::N_ELEVATION));
            wr16(c, ch + k::CH_ELEVATION, elevation);
            let sustain_end = rd32(c, h(k::H_SUSTAIN_END));
            wr32(c, ch + k::CH_SUSTAIN_END, sustain_end);
            let frames = rd32(c, h(k::H_TOTAL_FRAMES));
            wr32(c, ch + k::CH_FRAMES, frames);
            let sample_rate = rd16(c, h(k::H_SAMPLE_RATE));
            wr16(c, ch + k::CH_SAMPLE_RATE, sample_rate);
            let rep = rd8(c, h(k::H_SAMPLE_REP));
            wr8(c, ch + k::CH_SAMPLE_REP, rep);
            let count = rd8(c, h(k::H_NUMCHAN));
            wr16(c, ch + CH_FLAGS, group);
            wr8(c, ch + CH_VOICE_COUNT, count);
            let channels = rds8(c, h(k::H_NUMCHAN));
            for i in 0..channels.max(0) as u32 {
                let a = rd16(c, h(k::H_AZIMUTH_TABLE + 2 * i));
                wr16(c, ch + CH_VOICE_ANGLES + 2 * i, a);
            }
            // The sends and volume, then start the voices.
            let dry = rd8(c, n(k::N_DRY));
            wr8(c, ch + CH_PAN, dry);
            wr8(c, ch + k::CH_FX_SEND, note_fx as u32);
            let fx_level = rd8(c, h(k::H_FX_LEVEL0));
            wr8(c, ch + k::CH_PROG_FX, fx_level);
            call_channel_calc_send(c, 0, voice as u32)?;
            crate::snd_handles::call_channel_calc_volume(c, voice as u32)?;
            let time_mult = rd16(c, n(k::N_TIME_MULT));
            let filter = rd16(c, n(k::N_FILTER));
            let lowpass = rd16(c, n(k::N_LOWPASS));
            let highpass = rd16(c, n(k::N_HIGHPASS));
            c.g[T0][0] = sx(filter);
            c.g[T1][0] = sx(lowpass);
            c.g[T2][0] = sx(highpass);
            let started = gcall(c, k::START_VOICES, [hdr, base, voice as u32, time_mult])? as i32;
            if started >= 0 {
                return Ok(rd32(c, buf + 8) as i32);
            }
            // Not started: give the voices back.
            if rds8(c, h(k::H_NUMCHAN)) > 0 {
                let mut i = 0u32;
                loop {
                    let chans = rd32(c, STATE + ST_CHANNELS);
                    let v = rds16(
                        c,
                        chans
                            .wrapping_add((voice as u32).wrapping_mul(CH_SIZE))
                            .wrapping_add(2 * i)
                            .wrapping_add(CH_VOICES),
                    ) as u32;
                    i += 1;
                    crate::snd_handles::call_channel_release(c, v)?;
                    if (i as i32) >= rds8(c, h(k::H_NUMCHAN)) {
                        break;
                    }
                }
            }
            wr32(c, buf + 8, -9i32 as u32);
        }
    })
}

/// `int SND_PlayPatch(u8* base, u8* patch, int bank, int patch_no, Note* note)` (0x3bb588): parse
/// the patch's timbres; each whose velocity and key ranges hold the note is played
/// (`SND_PlayPatchVoices`) and its events fired. A failure stops what was started. Of the
/// handles still playing, a single one gets no patch key; several share a fresh serial as
/// their patch key, the last one marked as the group's master (+0x27). Returns the last handle,
/// -8 without a patch, -9 if nothing played. `base` (the sample data) defaults to `patch`.
pub fn play_patch(
    c: &mut Cpu,
    base: u32,
    patch: u32,
    bank: u32,
    patch_no: u32,
    note: u32,
) -> R<i32> {
    if patch == 0 {
        return Ok(-8);
    }
    let base = if base == 0 { patch } else { base };
    let key = rds8(c, note.wrapping_add(k::N_KEY));
    let velocity = rds8(c, note.wrapping_add(k::N_VELOCITY));
    // The header record (`0xd0` bytes) and the read cursor (`+0xd0`).
    lend(c, 0x100, |c, rec| {
        let cursor = rec + 0xd0;
        wr32(c, cursor, patch.wrapping_add(4));
        let serial = gcall(c, k::NEXT_HANDLE_SERIAL, NO_ARGS)?;
        let mut seeded = false;
        let mut detune = 0i32;
        let mut handles: Vec<u32> = Vec::new();
        let mut last = -9i32;
        let failed = loop {
            let more = call_parse_patch(c, cursor, rec)?;
            if !seeded {
                let spread = rds16(c, rec + k::H_MASTER_RAND_DETUNE);
                if spread != 0 {
                    detune = call_random_range(c, spread as u32)? as i32;
                }
                seeded = true;
            }
            let vel_min = rds8(c, rec + k::H_VEL_MIN);
            let vel_max = rds8(c, rec + k::H_VEL_MAX);
            let key_min = rds8(c, rec + k::H_KEY_MIN);
            let key_max = rds8(c, rec + k::H_KEY_MAX);
            if !(velocity < vel_min || vel_max < velocity || key < key_min || key_max < key) {
                c.g[T0][0] = sx(rec);
                c.g[T1][0] = sx(key as u32);
                c.g[T2][0] = sx(velocity as u32);
                c.g[T3][0] = sx(detune as u32);
                last = gcall(c, k::PLAY_PATCH_VOICES, [bank, patch_no, base, note])? as i32;
                if last < 0 {
                    break true;
                }
                handles.push(last as u32);
                crate::snd_dsp::call_fire_events(c, rec, 1)?;
            }
            if more == 0 {
                break false;
            }
        };
        if failed {
            for h in handles {
                crate::snd_handles::call_stop(c, h)?;
            }
            return Ok(last);
        }
        // Keep the handles still playing.
        let mut playing: Vec<u32> = Vec::new();
        for h in handles {
            if crate::snd_handles::call_is_handle_done(c, h)? == 0 {
                playing.push(h);
            }
        }
        match playing.len() {
            0 => {}
            1 => {
                let v = crate::snd_handles::call_handle_to_channel(c, playing[0])? as i32;
                if v >= 0 {
                    let chan =
                        rd32(c, STATE + ST_CHANNELS).wrapping_add((v as u32).wrapping_mul(CH_SIZE));
                    wr8(c, chan + k::CH_PATCH_MASTER, 0);
                    wr8(c, chan + k::CH_PATCH_KEY, 0);
                }
            }
            _ => {
                let mut chan = 0u32;
                for h in playing {
                    let v = crate::snd_handles::call_handle_to_channel(c, h)? as i32;
                    if v >= 0 {
                        chan = rd32(c, STATE + ST_CHANNELS)
                            .wrapping_add((v as u32).wrapping_mul(CH_SIZE));
                        wr8(c, chan + k::CH_PATCH_MASTER, 0);
                        wr8(c, chan + k::CH_PATCH_KEY, serial);
                    }
                }
                wr8(c, chan.wrapping_add(k::CH_PATCH_MASTER), 1);
            }
        }
        Ok(last)
    })
}

/// `int SND_GetConfig(SndOptions* out)` (0x3b4dd8): on the first call load the default options
/// (`SND_SetDefaultConfig`: the platform capabilities word, cached at `0x44c460`), set a few
/// (16 bank slots, heap threshold 90, equal-priority stealing, update period -1.0) and save a
/// copy of the settings (`prev_set`); then copy the 0xd4-byte options record (the typed
/// [`SndOptions`]) to `out`. Returns the capabilities word.
pub fn get_config(c: &mut Cpu, out: u32) -> R<u32> {
    let options = options(c)?;
    for (at, byte) in (out..).zip(options.to_bytes()) {
        c.sb(at, byte.into());
    }
    Ok(rd32(c, k::CAPS))
}

/// The bytes of the options record (`SndOptions`).
pub const CONFIG_SIZE: usize = 0xd4;

/// [`get_config`] for typed callers, who get the record as a value.
pub fn options(c: &mut Cpu) -> R<SndOptions> {
    load_default_config(c)?;
    Ok(read_settings(c, |s| s.options))
}

/// [`options`] as the record's guest bytes.
pub fn config_value(c: &mut Cpu) -> R<[u8; CONFIG_SIZE]> {
    Ok(options(c)?.to_bytes())
}

/// The first use of the options record adopts the settings and sets them to the defaults.
fn load_default_config(c: &mut Cpu) -> R<()> {
    if rd32(c, k::CAPS_SEEN) == 0 {
        snd_state::adopt(c);
        let caps = gcall(c, k::SET_DEFAULT_CONFIG, NO_ARGS)?;
        wr32(c, k::CAPS, caps);
        wr32(c, k::CAPS_SEEN, 1);
        with_settings(c, |s| {
            let set = &mut s.options.set;
            set.max_banks = 0x10;
            set.snd_heap_threshold = 0x5a;
            set.steal_equal_priority_voices = 1;
            // -1.0: the VBlank paces the driver.
            set.update_period = f32::from_bits(0xbf80_0000);
            s.prev_set = s.options.set;
        });
    }
    Ok(())
}

/// `int SND_SetConfig(const SndOptions* cfg)` (0x3b4fc0): take the settings and the callbacks
/// (`cfg + 0x20 .. + 0xd4`) into the typed options, apply them (`SND_ApplyConfig`) and save a
/// copy of the applied settings (`prev_set`). Returns 0.
pub fn set_config(c: &mut Cpu, cfg: u32) -> R<u32> {
    const FROM: usize = 0x20;
    let mut given = [0u8; CONFIG_SIZE - FROM];
    for (at, byte) in (cfg.wrapping_add(FROM as u32)..).zip(given.iter_mut()) {
        *byte = c.lbu(at) as u8;
    }
    with_settings(c, |s| {
        let mut bytes = s.options.to_bytes();
        bytes[FROM..].copy_from_slice(&given);
        s.options = SndOptions::from_bytes(&bytes);
    });
    gcall(c, k::APPLY_CONFIG, NO_ARGS)?;
    with_settings(c, |s| s.prev_set = s.options.set);
    Ok(0)
}

/// `int SND_Init(void* heap, int size)` (0x3b5158): initialise the sound library once: clear and
/// set up the heap, load the default configuration when no channels are configured, seed the
/// random generator, create the mutex, allocate the channel and bank tables, bring up the IOP
/// side, and set up the mixer and pan tables. Returns 0 (also when already installed) or the
/// failing configuration or IOP result.
pub fn init(c: &mut Cpu, heap: u32, size: u32) -> R<u32> {
    wr8(c, k::INIT_BYTE, 0x53);
    if rds8(c, STATE + ST_INSTALLED) != 0 {
        return Ok(0);
    }
    snd_state::adopt(c);
    ssx3_game_libc::mem::call_memset(c, heap, 0, size)?;
    call_mem_init_heap(c, heap, size)?;
    if rds16(c, STATE + ST_CHANNEL_COUNT) == 0 {
        // The options record is the start of the state block: lent to the two.
        let record = CONFIG_SIZE as u32;
        let r = c.lend_span(STATE, record, |c| call_get_config(c, STATE))?;
        if (r as i32) < 0 {
            return Ok(r);
        }
        c.lend_span(STATE, record, |c| call_set_config(c, STATE))?;
    }
    let seed = read_set(c, |s| s.random_seed);
    call_random_seed(c, seed)?;
    gcall(c, k::MUTEX_INIT, NO_ARGS)?;
    wr8(c, STATE + ST_INSTALLED, 1);
    gcall(c, k::LOCK, NO_ARGS)?;
    let channels = rds16(c, STATE + ST_CHANNEL_COUNT);
    let table = crate::snd_memory::call_mem_alloc(c, channels.wrapping_mul(CH_SIZE as i32) as u32)?;
    wr32(c, STATE + ST_CHANNELS, table);
    let banks = max_banks(c) << 4;
    let table = crate::snd_memory::call_mem_alloc(c, banks)?;
    wr32(c, STATE + k::S_BANKS, table);
    gcall(c, k::UNLOCK, NO_ARGS)?;
    wr32(c, STATE + k::S_CHANNELS_AUX, 0);
    wr8(c, STATE + k::S_ABORT, 0x7f);
    wr32(c, STATE + ST_TICKS, 0);
    wr8(c, STATE + ST_EVENT_CBS, 0);
    wr8(c, STATE + ST_TICK_CBS, 0);
    wr8(c, STATE + ST_SERVICE_COUNT, 0);
    let r = gcall(c, k::IOP_INIT, NO_ARGS)?;
    if (r as i32) < 0 {
        gcall(c, k::IOP_SHUTDOWN, NO_ARGS)?;
        gcall(c, k::MUTEX_DELETE, NO_ARGS)?;
        wr8(c, STATE + ST_INSTALLED, 0);
        return Ok(r);
    }
    let (a, b) = if output_channels(c) == 2 {
        (0xc000, 0x4000)
    } else {
        (0xe000, 0x2000)
    };
    wr16(c, STATE + k::S_MIXER_CONFIG_END, b);
    wr16(c, STATE + k::S_MIXER_CONFIG, a);
    // The mixer's speaker angles: the three-speaker row of the options, then the fixed ladders.
    let row = read_set(c, |s| s.virtual_speakers[2]);
    wr16(c, STATE + 0x2f8, row[2].into());
    wr16(c, STATE + 0x2fa, row[0].into());
    wr16(c, STATE + 0x2fc, row[1].into());
    for (off, v) in [
        (0x31c, 0xe000),
        (0x320, 0x2000),
        (0x322, 0xa000),
        (0x324, 0x6000),
        (0x326, 0),
        (0x304, 0xe000),
        (0x306, 0x2000),
        (0x308, 0xa000),
        (0x30a, 0x6000),
        (0x310, 0xe000),
        (0x312, 0),
        (0x314, 0x2000),
        (0x316, 0xa000),
        (0x318, 0x6000),
        (0x31e, 0),
    ] {
        wr16(c, STATE + off, v);
    }
    gcall(c, k::INIT_PAN_TABLES, NO_ARGS)?;
    Ok(0)
}

/// `int SND_StartTimerService(void)` (0x3b5478): install the abort-message handler, register the
/// sound system task once (`SYNCTASK_add(SND_TimerServiceCallback, 0, 1)`) and the exit
/// handler. Returns 0.
pub fn start_timer_service(c: &mut Cpu) -> R<u32> {
    with_settings(c, |s| s.options.vec.abort_msg = k::ABORT_MSG);
    if rd32(c, k::SYSTASK_ADDED) == 0 {
        crate::ealib::call_adapt_timer_add_callback(c, k::TIMER_SERVICE, 0, 1)?;
        wr32(c, k::SYSTASK_ADDED, 1);
    }
    gcall(c, k::REAL_ADDEXIT, [k::EXIT_HANDLER])?;
    Ok(0)
}

/// `void SND_RemoveTickCallback(void (*cb)())` (0x3b5948): remove `cb` from the per-tick callback
/// table (under the sound lock, when installed), shifting the later entries down.
pub fn remove_tick_callback(c: &mut Cpu, cb: u32) -> R<()> {
    if rds8(c, STATE + ST_INSTALLED) == 0 {
        return Ok(());
    }
    gcall(c, k::LOCK, NO_ARGS)?;
    if rds8(c, STATE + ST_TICK_CBS) > 0 {
        let mut i = 0i32;
        loop {
            if rd32(c, STATE + ST_TICK_CB_TABLE + 4 * i as u32) == cb {
                let count = rd8(c, STATE + ST_TICK_CBS).wrapping_sub(1);
                wr8(c, STATE + ST_TICK_CBS, count);
                if i < count as u8 as i8 as i32 {
                    let mut at = STATE + ST_TICK_CB_TABLE + 4 * i as u32;
                    loop {
                        let next = rd32(c, at + 4);
                        wr32(c, at, next);
                        i += 1;
                        let more = i < rds8(c, STATE + ST_TICK_CBS);
                        at += 4;
                        if !more {
                            break;
                        }
                    }
                }
                break;
            }
            let count = rds8(c, STATE + ST_TICK_CBS);
            i += 1;
            if i >= count {
                break;
            }
        }
    }
    gcall(c, k::UNLOCK, NO_ARGS)?;
    Ok(())
}

/// One round of a bounded wait for something the machine finishes over time (an IOP upload): a
/// scanline passes and what is due is delivered; `false` after about a second (the wait halts).
fn wait_round(c: &mut Cpu, round: &mut u32, what: &str) -> bool {
    *round += 1;
    if *round > k::WAIT_ROUNDS {
        halt(c, what);
        return false;
    }
    pass_scanline(c, At::Here);
    true
}

/// One round of a wait for the machine (an upload the native driver finishes on an event): the
/// clock goes straight to the next event (at most a scanline), the least time after which
/// anything can change, so the game sees about the time the old polling loop took. Halts after
/// about a second.
fn wait_event(c: &mut Cpu, waited: &mut Time, what: &str) -> bool {
    let step = time_to_event(c);
    *waited += step;
    if *waited > MAX_WAIT {
        halt(c, what);
        return false;
    }
    pass(c, step, At::Here);
    true
}

/// Upload `size` bytes of a bank (the part at `src`) to `dst` of memory `kind` in 4 KB pieces,
/// each waited for.
fn bank_upload(
    c: &mut Cpu,
    hdr: u32,
    ent: u32,
    kind: u32,
    size_at: u32,
    src_extra_at: Option<u32>,
    dst_at: u32,
) -> R<bool> {
    let mut total = rd32(c, hdr + size_at) as i32;
    if total <= 0 {
        return Ok(true);
    }
    let mut offset = 0i32;
    loop {
        let left = total.wrapping_sub(offset);
        let hdr_size = rd32(c, hdr + k::B_HDR_SIZE);
        let dst = rd32(c, ent + dst_at);
        let extra = match src_extra_at {
            Some(at) => rd32(c, hdr + at),
            None => 0,
        };
        let len = if left < 4097 { left } else { 0x1000 };
        let src = hdr
            .wrapping_add(hdr_size)
            .wrapping_add(extra)
            .wrapping_add(offset as u32);
        let next = offset.wrapping_add(0x1000);
        let handle = call_iop_upload(c, kind, src, dst.wrapping_add(offset as u32), len as u32)?;
        let mut waited = Time::ZERO;
        while call_iop_upload_wait(c, handle)? == 0 {
            if !wait_event(c, &mut waited, "SND_BankAdd: the upload never completes") {
                return Ok(false);
            }
        }
        total = rd32(c, hdr + size_at) as i32;
        offset = next;
        if offset >= total {
            return Ok(true);
        }
    }
}

/// Resolve every patch of the bank against the uploaded memory of `kind`.
fn bank_relocate(c: &mut Cpu, hdr: u32, ent: u32, kind: u32, mem_at: u32) -> R<()> {
    lend(c, 0x10, |c, first_offset| {
        wr32(c, first_offset, 0);
        let patches = rd16(c, hdr + k::B_NUM_PATCHES);
        for i in 0..patches {
            let at = hdr.wrapping_add(k::B_PATCHES + 4 * i);
            let rel = rd32(c, at);
            if rel != 0 {
                let mem = rd32(c, ent + mem_at);
                call_bank_relocate_patches(c, kind, at.wrapping_add(rel), mem, first_offset)?;
            }
        }
        Ok(())
    })
}

/// `int SND_BankAdd(int* handle_out, SndBankHeader* hdr)` (0x3b6098): take a free bank slot,
/// upload the IOP part (memory kind 0x100) and the SPU part (kind 8) of the bank (`+0x40` /
/// `+0x30` bytes of memory each, 0x1000-byte pieces, each waited for) and resolve its patches
/// against them. Returns 7 (sample data uploaded), 8 (a bank with neither part) or -6 when a
/// sound memory allocation fails (the slot is given back).
pub fn bank_add(c: &mut Cpu, handle_out: u32, hdr: u32) -> R<u32> {
    wr32(c, STATE + k::S_BANK_REMOVE, k::BANK_REMOVE);
    let slot = gcall(c, k::BANK_FIND_FREE_SLOT, NO_ARGS)?;
    wr32(c, handle_out, slot);
    let ent = rd32(c, STATE + k::S_BANKS).wrapping_add(slot << 4);
    wr8(c, ent + k::BE_LOCKED, 1);
    wr32(c, ent + k::BE_HDR, hdr);
    wr32(c, ent + k::BE_IOP_DATA, 0);
    let fail = |c: &mut Cpu| -> R<u32> {
        wr8(c, ent + k::BE_LOCKED, 0);
        wr32(c, ent + k::BE_HDR, 0);
        Ok(-6i32 as u32)
    };
    let iop_size = rd32(c, hdr + k::B_IOP_SIZE);
    if iop_size != 0 {
        let mem = crate::snd_dsp::call_spu_mem_alloc(c, 0x100, iop_size.wrapping_add(0x40))?;
        wr32(c, ent + k::BE_IOP_DATA, mem);
        if mem == 0 {
            return fail(c);
        }
        if !bank_upload(c, hdr, ent, 0x100, k::B_IOP_SIZE, None, k::BE_IOP_DATA)? {
            return Ok(0);
        }
        bank_relocate(c, hdr, ent, 0x100, k::BE_IOP_DATA)?;
    }
    wr32(c, ent + k::BE_SPU_DATA, 0);
    let spu_size = rd32(c, hdr + k::B_SPU_SIZE);
    if spu_size != 0 {
        let mem = crate::snd_dsp::call_spu_mem_alloc(c, 8, spu_size.wrapping_add(0x30))?;
        wr32(c, ent + k::BE_SPU_DATA, mem);
        if mem == 0 {
            return fail(c);
        }
        if !bank_upload(
            c,
            hdr,
            ent,
            8,
            k::B_SPU_SIZE,
            Some(k::B_IOP_SIZE),
            k::BE_SPU_DATA,
        )? {
            return Ok(0);
        }
        bank_relocate(c, hdr, ent, 8, k::BE_SPU_DATA)?;
    }
    wr8(c, ent + k::BE_LOCKED, 0);
    if rd32(c, hdr + k::B_SPU_SIZE) != 0 || rd32(c, hdr + k::B_IOP_SIZE) != 0 {
        Ok(7)
    } else {
        Ok(8)
    }
}

// Register adapters of list n5-snd-3.

fn a_random_range(c: &mut Cpu) {
    adapt(c, e_random_range)
}

fn e_random_range(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(random_range(c, a.w(0) as i32).map(|v| v as u32)?))
}

fn a_midi_to_volume(c: &mut Cpu) {
    adapt(c, e_midi_to_volume)
}

fn e_midi_to_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(midi_to_volume(c, a.w(0) as i32)))
}

fn a_channel_apply_time_stretch(c: &mut Cpu) {
    adapt(c, e_channel_apply_time_stretch)
}

fn e_channel_apply_time_stretch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_apply_time_stretch(c, a.w(0), a.w(1))?))
}

fn a_channel_apply_lowpass(c: &mut Cpu) {
    adapt(c, e_channel_apply_lowpass)
}

fn e_channel_apply_lowpass(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_lowpass(c, a.w(0), a.w(1) as i32)?;
    Ok(Out::VOID)
}

fn a_channel_apply_distortion(c: &mut Cpu) {
    adapt(c, e_channel_apply_distortion)
}

fn e_channel_apply_distortion(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_distortion(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_channel_apply_highpass(c: &mut Cpu) {
    adapt(c, e_channel_apply_highpass)
}

fn e_channel_apply_highpass(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_highpass(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_init_patch_params(c: &mut Cpu) {
    adapt(c, e_init_patch_params)
}

fn e_init_patch_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(init_patch_params(c, a.w(0))))
}

fn a_iop_release_channel_callback(c: &mut Cpu) {
    adapt(c, e_iop_release_channel_callback)
}

fn e_iop_release_channel_callback(c: &mut Cpu, a: &Args) -> Done {
    iop_release_channel_callback(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_channel_start_stream_voices(c: &mut Cpu) {
    adapt(c, e_channel_start_stream_voices)
}

fn e_channel_start_stream_voices(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        channel_start_stream_voices(c, a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6), a.w(7))
            .map(|_| 0)?,
    ))
}

fn a_channel_find_max_voice(c: &mut Cpu) {
    adapt(c, e_channel_find_max_voice)
}

fn e_channel_find_max_voice(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        channel_find_max_voice(c, a.w(0), a.w(1) as i32) as u32
    ))
}

fn a_alloc_voices(c: &mut Cpu) {
    adapt(c, e_alloc_voices)
}

fn e_alloc_voices(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        alloc_voices(
            c,
            a.w(0) as i32,
            a.w(1) as i32,
            a.w(2),
            a.w(3) as i32,
            a.w(4) as i32,
        )
        .map(|v| v as u32)?,
    ))
}

fn a_parse_patch(c: &mut Cpu) {
    adapt(c, e_parse_patch)
}

fn e_parse_patch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(parse_patch(c, a.w(0), a.w(1))?))
}

fn a_play_patch_voices(c: &mut Cpu) {
    adapt(c, e_play_patch_voices)
}

fn e_play_patch_voices(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        play_patch_voices(
            c,
            a.w(0),
            a.w(1),
            a.w(2),
            a.w(3),
            a.w(4),
            a.w(5) as i32,
            a.w(6) as i32,
            a.w(7) as i32,
        )
        .map(|v| v as u32)?,
    ))
}

fn a_play_patch(c: &mut Cpu) {
    adapt(c, e_play_patch)
}

fn e_play_patch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        play_patch(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4)).map(|v| v as u32)?,
    ))
}

fn a_get_config(c: &mut Cpu) {
    adapt(c, e_get_config)
}

fn e_get_config(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_config(c, a.w(0))?))
}

fn a_set_config(c: &mut Cpu) {
    adapt(c, e_set_config)
}

fn e_set_config(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_config(c, a.w(0))?))
}

fn a_init(c: &mut Cpu) {
    adapt(c, e_init)
}

fn e_init(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(init(c, a.w(0), a.w(1))?))
}

fn a_start_timer_service(c: &mut Cpu) {
    adapt(c, e_start_timer_service)
}

fn e_start_timer_service(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(start_timer_service(c)?))
}

fn a_remove_tick_callback(c: &mut Cpu) {
    adapt(c, e_remove_tick_callback)
}

fn e_remove_tick_callback(c: &mut Cpu, a: &Args) -> Done {
    remove_tick_callback(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_bank_add(c: &mut Cpu) {
    adapt(c, e_bank_add)
}

fn e_bank_add(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_add(c, a.w(0), a.w(1))?))
}

// --- List n5-snd-4: banks, pan tables, configuration, the IOP command buffer, the SIF DMA queue. --

/// Callees, fields and data of the functions below (list `n5-snd-4`).
mod k4 {
    // Callees still register-level (or typed in this unit and called by address).
    pub const EE_FX_DISABLE: u32 = 0x003c_c848;
    pub const SIF_DMA_UPLOAD: u32 = 0x003c_4788;
    /// libkernel / libsif stubs: `FlushCache`, `iFlushCache`, `sceSifDmaStat`, `isceSifDmaStat`,
    /// `sceSifSetDma`, `isceSifSetDma`.
    pub const FLUSH_CACHE: u32 = 0x0042_4020;
    pub const I_FLUSH_CACHE: u32 = 0x0042_4050;
    pub const SIF_DMA_STAT: u32 = 0x0042_4140;
    pub const I_SIF_DMA_STAT: u32 = 0x0042_4150;
    pub const SIF_SET_DMA: u32 = 0x0042_4160;
    pub const I_SIF_SET_DMA: u32 = 0x0042_4170;

    // Guest data.
    /// The pan table allocation (`outputchannels * 0x100` bytes); the row pointers are
    /// `PAN_TABLES` in the main part of the file.
    pub const PAN_BASE: u32 = 0x0050_ac30;
    /// `u32[6]`: the initial words of the random generator.
    pub const RANDOM_SEED_TABLE: u32 = 0x0044_c690;
    /// `char*`: the default IOP module path (`D_0044DD3C`).
    pub const MODULE_PATH: u32 = 0x0044_dd3c;
    #[cfg(test)]
    /// `u16[count][6]`: the speaker angles of each output channel count (12 bytes a count).
    pub const SPEAKER_ANGLES: u32 = 0x0050_a954;
    /// The voice block pointer (`SYNC + SY_PARAMS`'s twin, `D_0050B9B0`).
    pub const VOICE_BLOCK: u32 = 0x0050_b9b0;
    /// The EE effect's active flag (`D_00515B50`).
    pub const FX_ACTIVE: u32 = 0x0051_5b50;
    /// The last SIF DMA id `SND_SifSetDma` started.
    pub const SIF_LAST_ID: u32 = 0x0044_e178;
    /// The IOP command buffer (cached address) and its uncached mirror.
    pub const CMD_BUFFER: u32 = 0x0051_2b80;
    pub const CMD_BUFFER_UNCACHED: u32 = 0x2051_2b80;
    pub const CMD_BUFFER_LEN: u32 = 0x2c00;

    // State block (`SNDGLOBALSTATE`) fields.
    #[cfg(test)]
    pub const S_MAX_CHANNELS_MIN: u32 = 0x04;
    #[cfg(test)]
    pub const S_MAX_CHANNELS_MAX: u32 = 0x05;
    #[cfg(test)]
    pub const S_VOICES_MAX: u32 = 0x06;
    pub const S_MASTER_VOLUME: u32 = 0x175;
    #[cfg(test)]
    pub const S_FAST_RAM: u32 = 0x64;
    #[cfg(test)]
    pub const S_ROUTE_FX: u32 = 0x42;
    #[cfg(test)]
    pub const S_SAVED_CHANNELS: u32 = 0xfb;
    #[cfg(test)]
    pub const S_SAVED_SPDIF: u32 = 0xfd;
    pub const S_FX_BUS_TYPE: u32 = 0x1f8;
    pub const S_FX_BUS_DATA: u32 = 0x1fc;
    #[cfg(test)]
    pub const S_SPDIF_MODE: u32 = 0x49;

    // Second block fields (`SNDDRV_state`).
    pub const Y_CB0: u32 = 0xcb0;
    pub const Y_CB4: u32 = 0xcb4;
    pub const Y_CB8: u32 = 0xcb8;
    pub const Y_QUEUED: u32 = 0xcc0;
    pub const Y_BUSY: u32 = 0xcc2;
    pub const Y_STARTED: u32 = 0xcc4;
    pub const Y_ENTRIES: u32 = 0xcc8;
    pub const Y_ENTRY_COUNT: u32 = 28;
    pub const Y_CMD_POS: u32 = 0x1ab2;
    pub const Y_CMD_BUF: u32 = 0x1ab4;
    pub const Y_CMD_CHANNELS: u32 = 0x1abc;
    pub const Y_CMD_SPDIF: u32 = 0x1af4;
    pub const Y_CMD_ADDR: u32 = 0x1b00;
    pub const Y_CMD_LEN: u32 = 0x1b08;
    pub const Y_CMD_1B0C: u32 = 0x1b0c;
}

/// `int SND_BankRemove(int handle)` (0x3b6300): with -1 remove every bank; otherwise validate
/// `handle`, stop the voices playing from the bank, run the user-data free callbacks of its
/// patches (`SND_FireEvents(buf, 2)` for every timbre), free its IOP and SPU memory and clear
/// the slot, all under the sound lock. Returns 0, or -8 whatever the validation said.
pub fn bank_remove(c: &mut Cpu, handle: i32) -> R<i32> {
    if handle == -1 {
        let mut i = 0i32;
        while i < max_banks(c) as i32 {
            call_bank_remove(c, i as u32)?;
            i += 1;
        }
        return Ok(0);
    }
    if crate::snd_lookup::call_bank_validate(c, handle as u32)? != 0 {
        return Ok(-8);
    }
    gcall(c, k::LOCK, NO_ARGS)?;
    let slot = (handle as u32) << 4;
    let entry = rd32(c, STATE + k::S_BANKS).wrapping_add(slot);
    let obj = rd32(c, entry);
    if rds16(c, STATE + ST_CHANNEL_COUNT) > 0 {
        let mut i = 0u32;
        loop {
            let chan = rd32(c, STATE + ST_CHANNELS).wrapping_add(i.wrapping_mul(CH_SIZE));
            if rds16(c, chan + k::CH_BANK) == handle {
                let h = rd32(c, chan + k::CH_HANDLE);
                crate::snd_handles::call_stop(c, h)?;
            }
            i += 1;
            if i as i32 >= rds16(c, STATE + ST_CHANNEL_COUNT) {
                break;
            }
        }
    }
    if rd16(c, obj + k::B_NUM_PATCHES) != 0 {
        lend(c, 0xe0, |c, buf| -> R<()> {
            let cursor = buf + 0xd0;
            let mut i = 0u32;
            loop {
                let patch = crate::snd_lookup::call_bank_get_patch(c, obj, i)?;
                wr32(c, cursor, patch);
                if patch != 0 {
                    wr32(c, cursor, patch.wrapping_add(4));
                    loop {
                        let more = call_parse_patch(c, cursor, buf)?;
                        crate::snd_dsp::call_fire_events(c, buf, 2)?;
                        if more == 0 {
                            break;
                        }
                    }
                }
                i += 1;
                if i as i32 >= rd16(c, obj + k::B_NUM_PATCHES) as i32 {
                    return Ok(());
                }
            }
        })?;
    }
    let entry = rd32(c, STATE + k::S_BANKS).wrapping_add(slot);
    let iop = rd32(c, entry + k::BE_IOP_DATA);
    if iop != 0 {
        crate::snd_dsp::call_spu_mem_free(c, 0x100, iop)?;
    }
    let entry = rd32(c, STATE + k::S_BANKS).wrapping_add(slot);
    let spu = rd32(c, entry + k::BE_SPU_DATA);
    if spu != 0 {
        crate::snd_dsp::call_spu_mem_free(c, 8, spu)?;
    }
    let entry = rd32(c, STATE + k::S_BANKS).wrapping_add(slot);
    wr32(c, entry + k::BE_HDR, 0);
    let entry = rd32(c, STATE + k::S_BANKS).wrapping_add(slot);
    wr8(c, entry + k::BE_LOCKED, 0);
    gcall(c, k::UNLOCK, NO_ARGS)?;
    Ok(0)
}

/// `int SND_BankMove(void* dest, int handle)` (0x3b6548): copy the bank header (its size from
/// `SND_BankGetSize`, `memmove`) into `dest` and point the bank slot at the copy. Returns 0 or
/// the size error.
pub fn bank_move(c: &mut Cpu, dest: u32, handle: u32) -> R<i32> {
    let size = crate::snd_lookup::call_bank_get_size(c, handle)? as i32;
    if size < 0 {
        return Ok(size);
    }
    let slot = handle << 4;
    let entry = rd32(c, STATE + k::S_BANKS).wrapping_add(slot);
    let hdr = rd32(c, entry);
    crate::string::call_memmove(c, dest, hdr, size as u32)?;
    let entry = rd32(c, STATE + k::S_BANKS).wrapping_add(slot);
    wr32(c, entry, dest);
    Ok(0)
}

/// `int SND_BankRelocatePatches(u32 renderMask, u8* taggedPatch, u8* sampleData, int*
/// firstOffset)` (0x3b6788): walk the tagged patches of a loaded bank (the first tag at
/// `taggedPatch + 4`); every patch whose render flags (`+0x18` of the parsed block) overlap
/// `renderMask` gets its sample address relocated (`SND_RelocatePatchCallback`) and its events
/// fired (`SND_FireEvents(block, 0)`). Returns 0.
pub fn bank_relocate_patches(
    c: &mut Cpu,
    mask: u32,
    tagged: u32,
    sample: u32,
    first_offset: u32,
) -> R<u32> {
    lend(c, 0xe0, |c, buf| {
        let cursor = buf + 0xd0;
        wr32(c, cursor, tagged.wrapping_add(4));
        loop {
            let more = call_parse_patch(c, cursor, buf)?;
            if rd16(c, buf + 0x18) & mask != 0 {
                call_relocate_patch_callback(c, buf, sample, first_offset)?;
                crate::snd_dsp::call_fire_events(c, buf, 0)?;
            }
            if more == 0 {
                return Ok(0);
            }
        }
    })
}

/// `void SND_SetMasterVolume(int volume)` (0x3b8160): under the sound lock, store the master
/// volume byte and recompute and apply the volume of every channel in use (`+0x69 == 1`) whose
/// handle is not negative.
pub fn set_master_volume(c: &mut Cpu, volume: u32) -> R<()> {
    gcall(c, k::LOCK, NO_ARGS)?;
    let count = rds16(c, STATE + ST_CHANNEL_COUNT);
    wr8(c, STATE + k4::S_MASTER_VOLUME, volume);
    if count > 0 {
        let mut i = 0u32;
        loop {
            let chan = rd32(c, STATE + ST_CHANNELS).wrapping_add(i.wrapping_mul(CH_SIZE));
            if rds8(c, chan + CH_ALLOCATED) == 1 && (rd32(c, chan + k::CH_HANDLE) as i32) >= 0 {
                crate::snd_handles::call_channel_calc_volume(c, i)?;
                call_channel_apply_volume(c, i)?;
            }
            i += 1;
            if i as i32 >= rds16(c, STATE + ST_CHANNEL_COUNT) {
                break;
            }
        }
    }
    gcall(c, k::UNLOCK, NO_ARGS)?;
    Ok(())
}

/// The gain byte of one pan table entry: `round_half_away(gain * 65535) >> 8` on the PS2 FPU
/// (`mul.s`, `add.s` of +-0.5, `cvt.w.s`), the low byte of the result stored.
fn pan_byte(gain: FpuF32) -> u32 {
    let scaled = gain * FpuF32(0x477f_ff00);
    let half = if scaled.lt(FpuF32(0)) {
        FpuF32(0xbf00_0000)
    } else {
        FpuF32(0x3f00_0000)
    };
    ((half + scaled).to_i32() >> 8) as u32
}

/// `SND_CalcPanGains(out, angle_a, angle_b, pos)` and the two table bytes it yields for step
/// `step`, into the tables of output channels `chan_a` and `chan_b`.
fn pan_pair(
    c: &mut Cpu,
    out: u32,
    step: u32,
    angles: (u32, u32),
    pos: u32,
    chans: (u32, u32),
) -> R<()> {
    crate::snd_chan::call_calc_pan_gains(c, out, angles.0, angles.1, pos)?;
    let byte = pan_byte(rdf(c, out));
    let row = rd32(c, PAN_TABLES.wrapping_add(chans.0 << 2));
    wr8(c, row.wrapping_add(step), byte);
    let byte = pan_byte(rdf(c, out + 4));
    let row = rd32(c, PAN_TABLES.wrapping_add(chans.1 << 2));
    wr8(c, row.wrapping_add(step), byte);
    Ok(())
}

/// `void SND_InitPanTables(void)` (0x3bc0b0): build the 256-step pan tables. Under the sound
/// lock allocate `outputchannels * 0x100` bytes (`0x50ac30`) and point the per-channel row
/// pointers (`PAN_TABLES`) into it; then for each angle step (position = step << 8): mono gets
/// the constant 0x7f, otherwise the rows are cleared for the step and the position is located
/// in the speaker angle row of that channel count (`0x50a954`, 12 bytes a count): before the
/// first angle (or, with five or more speakers, just there) it pans between speakers 0 and 1
/// (5+) or 0 and the last one (wrapped by 0xffff), after the last angle between the last one
/// and speaker 0 (both wrapped), otherwise between the two speakers that bracket it.
pub fn init_pan_tables(c: &mut Cpu) -> R<()> {
    gcall(c, k::LOCK, NO_ARGS)?;
    let n = output_channels(c);
    let table = crate::snd_memory::call_mem_alloc(c, n << 8)?;
    wr32(c, k4::PAN_BASE, table);
    gcall(c, k::UNLOCK, NO_ARGS)?;
    if output_channels(c) != 0 {
        let mut base = rd32(c, k4::PAN_BASE);
        for j in 0..output_channels(c) {
            wr32(c, PAN_TABLES + 4 * j, base);
            base = base.wrapping_add(0x100);
        }
    }
    lend(c, 0x10, |c, out| {
        for step in 0..256u32 {
            let pos = step << 8;
            if output_channels(c) == 1 {
                let row = rd32(c, PAN_TABLES);
                wr8(c, row.wrapping_add(step), 0x7f);
                continue;
            }
            if output_channels(c) != 0 {
                let mut j = 0u32;
                loop {
                    let row = rd32(c, PAN_TABLES + 4 * j);
                    wr8(c, row.wrapping_add(step), 0);
                    j += 1;
                    if j >= output_channels(c) {
                        break;
                    }
                }
            }
            let n = output_channels(c);
            let first = speaker_angle(c, n, 0);
            let last_chan = |c: &mut Cpu| output_channels(c).wrapping_sub(1);
            if first < pos {
                let last = speaker_angle(c, n, n.wrapping_sub(1));
                if pos < last {
                    if n != 0 {
                        let mut j = 0u32;
                        loop {
                            let from = speaker_angle(c, n, j);
                            if pos >= from {
                                let to = speaker_angle(c, n, j + 1);
                                if to >= pos {
                                    pan_pair(c, out, step, (from, to), pos, (j, j + 1))?;
                                }
                            }
                            j += 1;
                            if j as i32 >= output_channels(c) as i32 {
                                break;
                            }
                        }
                    }
                } else {
                    let ch = last_chan(c);
                    pan_pair(
                        c,
                        out,
                        step,
                        (first, last.wrapping_sub(0xffff)),
                        pos.wrapping_sub(0xffff),
                        (0, ch),
                    )?;
                }
            } else if n < 5 {
                let last = speaker_angle(c, n, n.wrapping_sub(1));
                let ch = last_chan(c);
                pan_pair(
                    c,
                    out,
                    step,
                    (first, last.wrapping_sub(0xffff)),
                    pos,
                    (0, ch),
                )?;
            } else {
                let second = speaker_angle(c, n, 1);
                pan_pair(c, out, step, (first, second), pos, (0, 1))?;
            }
        }
        Ok(())
    })
}

/// `void SND_RandomSeed(unsigned seed)` (0x3bc588): state word `i` of the random generator is
/// the initial word `i` plus `seed` (six words).
pub fn random_seed(c: &mut Cpu, seed: u32) {
    for i in 0..6 {
        let v = rd32(c, k4::RANDOM_SEED_TABLE + 4 * i).wrapping_add(seed);
        wr32(c, RAND + 4 * i, v);
    }
}

/// `int SND_SetDefaultConfig(void)` (0x3c0c90): fill the platform part of the default sound
/// options in the state block (24 to 48 kHz, one to five output channels, 0x20 / 0x10 / 0x30
/// voices at most, six render modes; defaults 48 kHz stereo, S/PDIF mode 1, 8 + 8 + 0x30 voices,
/// 8 streams, resample quality 25, the speaker layouts of one to five channels, the IOP module
/// path read from `0x44dd3c`). Straight-line stores; returns 0.
pub fn set_default_config(c: &mut Cpu) -> u32 {
    let path = rd32(c, k4::MODULE_PATH);
    with_settings(c, |s| {
        let cap = &mut s.options.cap;
        cap.output_rate_min = 24_000;
        cap.output_rate_max = 48_000;
        cap.output_channels_min = 1;
        cap.output_channels_max = 5;
        cap.voices_max = [0x20, 0x10, 0x30];
        cap.unk_0c = 0;
        cap.num_render_modes = 6;
        cap.render_mode = [0x28, 0x24, 0x120, 0x48, 0x44, 0x140];
        let set = &mut s.options.set;
        set.output_rate = 48_000;
        set.output_rate_iop_cpu = 48_000;
        set.voices_main_cpu = 8;
        set.voices_iop_cpu = 8;
        set.voices_spu = 0x30;
        set.use_eax = 0;
        set.load_iop_modules = 1;
        set.resample_quality = 0x19;
        set.iop_cpu_resample_quality = 0x19;
        set.route_main_cpu_fx_to_iop_cpu = 0;
        set.max_streams = 8;
        set.output_channels = 2;
        set.output_spdif_mode = 1;
        set.num_render_modes = 3;
        set.render_mode[..3].copy_from_slice(&[0x28, 0x24, 0x120]);
        set.iop_module_path = path;
        // The speaker angles of one to five speakers (row n: n + 1 of them).
        let rows = &mut set.virtual_speakers;
        rows[0][0] = 0;
        rows[1][..2].copy_from_slice(&[0x4000, 0xc000]);
        rows[2][..3].copy_from_slice(&[0x2aaa, 0x8000, 0xd555]);
        rows[3][..4].copy_from_slice(&[0x2000, 0x6000, 0xa000, 0xe000]);
        rows[4][..5].copy_from_slice(&[0, 0x2000, 0x6000, 0xa000, 0xe000]);
    });
    0
}

/// A requested sample rate snapped up to 24, 36 or 48 kHz.
fn snap_rate(v: u32) -> u32 {
    if v <= 24000 {
        24000
    } else if v <= 36000 {
        36000
    } else {
        48000
    }
}

/// `int SND_ApplyConfig(void)` (0x3c0e28): validate and apply the requested sound settings
/// (`STATE + 0x20`, copied first). When the system is installed the saved settings (`+0xd4`)
/// are put back first and a changed S/PDIF mode returns 0 at once. Sample rates snap to 24, 36
/// or 48 kHz; S/PDIF bit 2 forces the SPU voice count to 0x18 and four or more channels, bit 1
/// at most two channels (and no LFE); the DTS quality, channel count (with the LFE only at five
/// channels), the voice counts and the stream count are clamped to the platform capabilities;
/// the resample quality goes to the EE mixer (`SND_EeMixerSetMode`); a fast-RAM address is
/// aligned up to 16 (size less 16). Installed: the resample qualities are stored, and when the
/// channel count changed every live master channel is re-panned (`SND_ChannelApplyPan`).
/// Otherwise the channel count becomes the sum of the voice counts and the settings are
/// stored. Returns 0.
pub fn apply_config(c: &mut Cpu) -> R<u32> {
    let mut q = read_set(c, |s| *s);
    if rds8(c, STATE + ST_INSTALLED) != 0 {
        let applied = with_settings(c, |s| {
            s.options.set = s.prev_set;
            s.prev_set.output_spdif_mode
        });
        if applied != q.output_spdif_mode {
            return Ok(0);
        }
    }
    q.output_rate = snap_rate(q.output_rate.into()) as u16;
    q.output_rate_iop_cpu = snap_rate(q.output_rate_iop_cpu.into()) as u16;
    if q.output_spdif_mode & 2 != 0 {
        q.voices_spu = 0x18;
        if q.output_channels < 4 {
            q.output_channels = 4;
        }
    }
    if q.output_spdif_mode & 1 != 0 {
        if q.output_channels >= 3 {
            q.output_channels = 2;
        }
        q.output_lfe = 0;
    }
    if q.dts_quality >= 0x65 {
        q.dts_quality = 0x64;
    }
    let cap = read_settings(c, |s| s.options.cap);
    if q.output_channels < cap.output_channels_min {
        q.output_channels = cap.output_channels_min;
    } else if cap.output_channels_max < q.output_channels {
        q.output_channels = cap.output_channels_max;
    }
    q.output_lfe = (q.output_channels == 5) as u8;
    let voices = [
        &mut q.voices_main_cpu,
        &mut q.voices_iop_cpu,
        &mut q.voices_spu,
    ];
    for (v, max) in voices.into_iter().zip(cap.voices_max) {
        if max < *v {
            *v = max;
        }
    }
    if q.max_streams >= 0x21 {
        q.max_streams = 0x20;
    }
    crate::snd_ee::call_mixer_set_mode(c, u32::from(q.resample_quality))?;
    if read_set(c, |s| s.fast_ram_addr) != 0 && q.fast_ram_addr & 0xf != 0 {
        q.fast_ram_addr = (q.fast_ram_addr.wrapping_add(0xf) >> 4) << 4;
        q.fast_ram_size = q.fast_ram_size.wrapping_sub(0x10);
    }
    if rds8(c, STATE + ST_INSTALLED) != 0 {
        with_set(c, |s| {
            s.resample_quality = q.resample_quality;
            s.iop_cpu_resample_quality = q.iop_cpu_resample_quality;
        });
        let block = rd32(c, k4::VOICE_BLOCK);
        wr8(
            c,
            block.wrapping_add(0x13),
            q.iop_cpu_resample_quality.into(),
        );
        if read_settings(c, |s| s.prev_set.output_channels) != q.output_channels {
            let count = rds16(c, STATE + ST_CHANNEL_COUNT);
            with_set(c, |s| s.output_channels = q.output_channels);
            if count > 0 {
                let mut i = 0u32;
                loop {
                    let chan = rd32(c, STATE + ST_CHANNELS).wrapping_add(i.wrapping_mul(CH_SIZE));
                    if rds8(c, chan + CH_ALLOCATED) == 1 && rds16(c, chan + k::CH_MASTER) < 0 {
                        call_channel_apply_pan(c, i)?;
                    }
                    i += 1;
                    if i as i32 >= rds16(c, STATE + ST_CHANNEL_COUNT) {
                        break;
                    }
                }
            }
        }
        return Ok(0);
    }
    let channels = u32::from(q.voices_main_cpu) + u32::from(q.voices_iop_cpu);
    wr16(
        c,
        STATE + ST_CHANNEL_COUNT,
        channels + u32::from(q.voices_spu),
    );
    with_set(c, |s| *s = q);
    Ok(0)
}

/// `void SND_InitIopCmdBuffer(void)` (0x3c1638): lay out the command buffer sent to the IOP
/// sound driver in uncached RAM (`0x20512b80`, 0x2c00 bytes, cleared) as tagged blocks, the
/// fill offset kept in the halfword `SYNC + 0x1ab2`: tag 0 with the 0xc-byte header block
/// (`+0xcb4`), tag 3 with the 672-byte voice block (`+0xcb0`, padded to 16, its size word
/// counting the padding), tag 2 with the EE effect output buffer (`SND_EeSetOutputBuffer`,
/// `rate * 4` bytes) when the main CPU effects route to the IOP, tag 1 with the PCM block (one
/// buffer of `rate = outputrate * 512 / 48000` samples of 2 bytes per output channel plus LFE,
/// pointers at `+0x1abc`; a second buffer for mono), tag 4 with the 0x800-byte S/PDIF buffer
/// (`+0x1af4`) for S/PDIF mode bit 2, tag 5 with the 0xc-byte block (`+0xcb8`) and the closing
/// tag 6; the total length goes to the header, `+0x1b08`, and the cached address to `+0x1b00`.
pub fn init_iop_cmd_buffer(c: &mut Cpu) -> R<()> {
    let b = SYNC;
    let buf = k4::CMD_BUFFER_UNCACHED;
    wr32(c, b + k4::Y_CMD_BUF, buf);
    ssx3_game_libc::mem::call_memset(c, buf, 0, k4::CMD_BUFFER_LEN)?;
    let rate = div_i32((output_rate(c) << 9) as i32, 48000) as u32;
    let set = |c: &mut Cpu, pos: u32| wr16(c, b + k4::Y_CMD_POS, pos);
    // Tag 0 and its 0xc-byte block.
    set(c, 0);
    wr32(c, buf, 0);
    let mut pos = 4u32;
    set(c, pos);
    pos += 0xc;
    set(c, pos);
    wr32(c, b + k4::Y_CB4, buf + 4);
    // Tag 3: the voice block.
    wr32(c, buf + pos, 3);
    pos += 4;
    set(c, pos);
    let size_field = buf + pos;
    pos += 4;
    set(c, pos);
    wr32(c, b + k4::Y_CB0, buf + pos);
    wr32(c, size_field, 0x2a0);
    pos = (pos + 0x2a0) & 0xffff;
    set(c, pos);
    while pos & 0xf != 0 {
        pos = (pos + 1) & 0xffff;
        set(c, pos);
        let size = rd32(c, size_field).wrapping_add(1);
        wr32(c, size_field, size);
    }
    // Tag 2: the effect output.
    if route_main_fx_to_iop(c) != 0 {
        wr32(c, buf + pos, 2);
        pos = (pos + 0x10) & 0xffff;
        set(c, pos);
        crate::snd_ee::call_set_output_buffer(c, buf + pos)?;
        pos = (rd16(c, b + k4::Y_CMD_POS) + (rate << 2)) & 0xffff;
        set(c, pos);
    }
    // Tag 1: the PCM buffers.
    wr32(c, buf + pos, 1);
    let lfe = output_lfe(c);
    pos = (pos + 4) & 0xffff;
    set(c, pos);
    let size_at = buf + pos;
    let channels = output_channels(c).wrapping_add(lfe);
    pos = (pos + 0xc) & 0xffff;
    set(c, pos);
    for i in 0..channels {
        let at = buf + rd16(c, b + k4::Y_CMD_POS) + i.wrapping_mul(rate << 1);
        wr32(c, b + k4::Y_CMD_CHANNELS + 4 * i, at);
    }
    let both = output_channels(c).wrapping_add(output_lfe(c));
    wr16(c, size_at, (both << 1).wrapping_mul(rate));
    if output_channels(c) == 1 {
        let at = buf + rd16(c, b + k4::Y_CMD_POS) + (rate << 1);
        wr32(c, b + k4::Y_CMD_CHANNELS + 4, at);
        let size = rd16(c, size_at) + (rate << 1);
        wr16(c, size_at, size);
    }
    pos = (rd16(c, b + k4::Y_CMD_POS) + rd16(c, size_at)) & 0xffff;
    set(c, pos);
    // Tag 4: the S/PDIF buffer.
    if spdif_mode(c) & 2 != 0 {
        wr32(c, buf + pos, 4);
        pos = (pos + 4) & 0xffff;
        wr32(c, b + k4::Y_CMD_SPDIF, buf + ((pos + 0xc) & 0xffff));
        pos = (pos + 0x80c) & 0xffff;
        set(c, pos);
    }
    // Tags 5 and 6, and the totals.
    wr32(c, buf + pos, 5);
    wr32(c, b + k4::Y_CB8, buf + ((pos + 4) & 0xffff));
    wr32(c, buf + ((pos + 0x10) & 0xffff), 6);
    pos = (pos + 0x20) & 0xffff;
    set(c, pos);
    let header = rd32(c, b + k4::Y_CB4);
    wr32(c, header + 4, pos);
    wr32(c, b + k4::Y_CMD_ADDR, k4::CMD_BUFFER);
    wr32(c, b + k4::Y_CMD_1B0C, 0);
    wr32(c, b + k4::Y_CMD_LEN, pos);
    Ok(())
}

/// `int SND_VBlankHandler(void)` (0x3c1980): the sound library's VBlank interrupt handler. Counts
/// one more VBlank (`STATE + 0x1c0`) and re-enables interrupts (as the old body did). Returns 0.
pub fn vblank_handler(c: &mut Cpu) -> u32 {
    let n = rd32(c, STATE + ST_CHANGE_COUNT).wrapping_add(1);
    wr32(c, STATE + ST_CHANGE_COUNT, n);
    c.ei();
    0
}

/// `void SND_ApplyGroupEffect(int effect)` (0x3c35f8): under the sound lock, apply the effect a
/// sound group asks for: 8 sets the SPU reverb mode from the saved setting (`0x50ab08`), 0x100
/// sends the saved IOP effect (`0x50aaf4`) to the IOP, 4 rebuilds the EE effect from `STATE +
/// 0x1fc` when the effect bus type (`+0x1f8`) is 1 and the IOP route (`+0x42`) is off, else
/// disables the EE effect (clearing its active flag first when the IOP route is off).
pub fn apply_group_effect(c: &mut Cpu, effect: u32) -> R<()> {
    gcall(c, k::LOCK, NO_ARGS)?;
    if effect == 8 {
        let mode = rds16(c, FX_BUS);
        call_set_spu_reverb_mode(c, mode as u32)?;
    } else if effect == 0x100 {
        let level = rds16(c, FX_RECORD_100);
        crate::snd_fx::call_iop_set_effect(c, level as u32)?;
    } else if effect == 4 {
        let bus = rds16(c, STATE + k4::S_FX_BUS_TYPE);
        let route = route_main_fx_to_iop(c);
        if bus == 1 && route == 0 {
            let data = rd32(c, STATE + k4::S_FX_BUS_DATA);
            let rate = output_rate(c);
            crate::snd_ee::call_fx_load(c, rate, data)?;
        } else {
            if route == 0 {
                wr32(c, k4::FX_ACTIVE, 0);
            }
            gcall(c, k4::EE_FX_DISABLE, NO_ARGS)?;
        }
    }
    gcall(c, k::UNLOCK, NO_ARGS)?;
    Ok(())
}

/// `int SND_RelocatePatchCallback(void* header, int new_base, int* old_base)` (0x3c3ea8):
/// remember the first sample base seen (`*old_base = header[0x68]` while it is 0) and store
/// `new_base + header[0x68] - *old_base` where the header's audio RAM pointer (`header[0x64]`)
/// points. Returns 0.
pub fn relocate_patch_callback(c: &mut Cpu, header: u32, new_base: u32, old_base: u32) -> u32 {
    if rd32(c, old_base) == 0 {
        let first = rd32(c, header + k::H_SAMPLE_OFFSET);
        wr32(c, old_base, first);
    }
    let offset = rd32(c, header + k::H_SAMPLE_OFFSET);
    let old = rd32(c, old_base);
    let dst = rd32(c, header + k::H_AUDIO_RAM);
    wr32(c, dst, new_base.wrapping_add(offset.wrapping_sub(old)));
    0
}

/// `int SND_IopUpload(a0, a1, a2, a3)` (0x3c42d8): `SND_SifDmaUpload` with queue id 10.
pub fn iop_upload(c: &mut Cpu, kind: u32, src: u32, dst: u32, len: u32) -> R<u32> {
    // `gcall` sets a0..a3; the queue id is the fifth argument (t0).
    c.g[T0][0] = 10;
    gcall(c, k4::SIF_DMA_UPLOAD, [kind, src, dst, len])
}

/// `int SND_IopUploadWait(int handle)` (0x3c42f8): `SND_SifDmaPoll(handle)`.
pub fn iop_upload_wait(c: &mut Cpu, handle: u32) -> R<u32> {
    call_sif_dma_poll(c, handle)
}

/// `void SND_SifSetDma(void* src, void* dst, int size, int nonblocking)` (0x3c43c0): start one
/// SIF DMA transfer `{src, dst, size, attr 0}` (built in a small frame). Flush the cache, wait
/// until the previous transfer (`0x44e178`) is no longer pending (`sceSifDmaStat` negative; one
/// scanline of machine time per round, a halt after about a second) and start it
/// (`sceSifSetDma`), keeping the new id. `nonblocking` takes the interrupt-context stubs.
pub fn sif_set_dma(c: &mut Cpu, src: u32, dst: u32, size: u32, nonblocking: u32) -> R<()> {
    // The native sound driver takes the transfer at once (no cache flush, no wait for the
    // previous one, no SIF stub); the stubs below are for a machine without it (the tests).
    if let Some([id, ..]) = (c.hooks.sif_rpc)(c, SifRpc::Dma { src, dst, size }) {
        wr32(c, k4::SIF_LAST_ID, id);
        return Ok(());
    }
    lend(c, 0x10, |c, t| {
        wr32(c, t, src);
        wr32(c, t + 8, size);
        wr32(c, t + 4, dst);
        wr32(c, t + 0xc, 0);
        let (flush, stat, set) = if nonblocking != 0 {
            (k4::I_FLUSH_CACHE, k4::I_SIF_DMA_STAT, k4::I_SIF_SET_DMA)
        } else {
            (k4::FLUSH_CACHE, k4::SIF_DMA_STAT, k4::SIF_SET_DMA)
        };
        gcall(c, flush, [0u32])?;
        let mut round = 0u32;
        loop {
            let last = rd32(c, k4::SIF_LAST_ID);
            if (gcall(c, stat, [last])? as i32) < 0 {
                break;
            }
            if !wait_round(
                c,
                &mut round,
                "SND_SifSetDma: the previous DMA never completes",
            ) {
                return Ok(());
            }
        }
        let id = gcall(c, set, [t, 1])?;
        wr32(c, k4::SIF_LAST_ID, id);
        Ok(())
    })
}

/// `void SND_SifDmaKick(int nested)` (0x3c45e8): start the next queued DMA when none runs (busy
/// flag `+0xcc2` clear and a positive queued count `+0xcc0`): `SND_SifDmaStartNext(nested)`.
/// With `nested == 0` interrupts are disabled around it (and enabled again after), as the old
/// body did.
pub fn sif_dma_kick(c: &mut Cpu, nested: u32) -> R<()> {
    if nested == 0 {
        let mut round = 0u32;
        loop {
            c.di();
            if c.cop0[12] & 0x1_0000 == 0 {
                break;
            }
            if !wait_round(c, &mut round, "SND_SifDmaKick: interrupts stay enabled") {
                return Ok(());
            }
        }
    }
    if rd8(c, SYNC + k4::Y_BUSY) == 0 && (rd8(c, SYNC + k4::Y_QUEUED) as u8 as i8) > 0 {
        crate::snd_fx::call_sif_dma_start_next(c, nested)?;
    }
    if nested == 0 {
        c.ei();
    }
    Ok(())
}

/// `int SND_SifDmaPoll(int key)` (0x3c4898): 1 when no transfer is queued or `key` is not in the
/// queue; 0 when it still is. A transfer pending for more than 500 audio ticks restarts the
/// queue (`SND_SifDmaStartNext(0)`).
pub fn sif_dma_poll(c: &mut Cpu, key: u32) -> R<u32> {
    if (rd8(c, SYNC + k4::Y_QUEUED) as u8 as i8) <= 0 {
        return Ok(1);
    }
    let mut entry = SYNC + k4::Y_ENTRIES;
    let mut i = 0u32;
    loop {
        if rd32(c, entry) == key {
            let started = rd32(c, SYNC + k4::Y_STARTED);
            let tick = rd32(c, STATE + ST_TICKS);
            if started.wrapping_add(0x1f4) < tick {
                crate::snd_fx::call_sif_dma_start_next(c, 0u32)?;
            }
            return Ok(0);
        }
        i += 1;
        entry += 0x10;
        if i >= k4::Y_ENTRY_COUNT {
            return Ok(1);
        }
    }
}

/// `void SND_SifDmaComplete(int key)` (0x3c4918): a transfer finished. Find the queue entry with
/// `key`, clear the busy flag, drop the queued count, free the entry and kick the next transfer
/// (`SND_SifDmaKick(1)`).
pub fn sif_dma_complete(c: &mut Cpu, key: u32) -> R<()> {
    let mut entry = SYNC + k4::Y_ENTRIES;
    let mut i = 0u32;
    loop {
        let found = rd32(c, entry) == key;
        i += 1;
        if found {
            wr8(c, SYNC + k4::Y_BUSY, 0);
            let queued = rd8(c, SYNC + k4::Y_QUEUED).wrapping_sub(1);
            wr8(c, SYNC + k4::Y_QUEUED, queued);
            wr32(c, entry, 0);
            call_sif_dma_kick(c, 1u32)?;
            return Ok(());
        }
        entry += 0x10;
        if i >= k4::Y_ENTRY_COUNT {
            return Ok(());
        }
    }
}

/// `void SND_AddServiceCallback(void (*client)())` (0x3c6018): append `client` to the service
/// callback list (`STATE + 0x19c`, count at `+0x178`). The slot is addressed by the signed byte
/// count (`lb`), the new count is the unsigned one plus one.
pub fn add_service_callback(c: &mut Cpu, client: u32) {
    let n = rds8(c, STATE + ST_SERVICE_COUNT);
    let at = STATE
        .wrapping_add((n as u32) << 2)
        .wrapping_add(ST_SERVICE_FNS);
    wr32(c, at, client);
    let count = rd8(c, STATE + ST_SERVICE_COUNT).wrapping_add(1);
    wr8(c, STATE + ST_SERVICE_COUNT, count);
}

/// `int SND_BankFindFreeSlot(void)` (0x3c6500): the index of the first bank slot whose header
/// pointer is 0, or -9 when all `maxbanks` slots are in use.
pub fn bank_find_free_slot(c: &mut Cpu) -> i32 {
    let max = max_banks(c) as i32;
    if max != 0 {
        let mut entry = rd32(c, STATE + k::S_BANKS);
        let mut i = 0i32;
        loop {
            if rd32(c, entry) == 0 {
                return i;
            }
            i += 1;
            entry = entry.wrapping_add(0x10);
            if i >= max {
                break;
            }
        }
    }
    -9
}

// Register adapters of list n5-snd-4.

fn a_bank_remove(c: &mut Cpu) {
    adapt(c, e_bank_remove)
}

fn e_bank_remove(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_remove(c, a.w(0) as i32).map(|v| v as u32)?))
}

fn a_bank_move(c: &mut Cpu) {
    adapt(c, e_bank_move)
}

fn e_bank_move(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_move(c, a.w(0), a.w(1)).map(|v| v as u32)?))
}

fn a_bank_relocate_patches(c: &mut Cpu) {
    adapt(c, e_bank_relocate_patches)
}

fn e_bank_relocate_patches(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_relocate_patches(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_set_master_volume(c: &mut Cpu) {
    adapt(c, e_set_master_volume)
}

fn e_set_master_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_master_volume(c, a.w(0)).map(|_| 0)?))
}

fn a_init_pan_tables(c: &mut Cpu) {
    adapt(c, e_init_pan_tables)
}

fn e_init_pan_tables(c: &mut Cpu, _: &Args) -> Done {
    init_pan_tables(c)?;
    Ok(Out::VOID)
}

fn a_random_seed(c: &mut Cpu) {
    adapt(c, e_random_seed)
}

fn e_random_seed(c: &mut Cpu, a: &Args) -> Done {
    random_seed(c, a.w(0));
    Ok(Out::VOID)
}

fn a_set_default_config(c: &mut Cpu) {
    adapt(c, e_set_default_config)
}

fn e_set_default_config(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(set_default_config(c)))
}

fn a_apply_config(c: &mut Cpu) {
    adapt(c, e_apply_config)
}

fn e_apply_config(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(apply_config(c)?))
}

fn a_init_iop_cmd_buffer(c: &mut Cpu) {
    adapt(c, e_init_iop_cmd_buffer)
}

fn e_init_iop_cmd_buffer(c: &mut Cpu, _: &Args) -> Done {
    init_iop_cmd_buffer(c)?;
    Ok(Out::VOID)
}

fn a_vblank_handler(c: &mut Cpu) {
    adapt(c, e_vblank_handler)
}

fn e_vblank_handler(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(vblank_handler(c)))
}

fn a_apply_group_effect(c: &mut Cpu) {
    adapt(c, e_apply_group_effect)
}

fn e_apply_group_effect(c: &mut Cpu, a: &Args) -> Done {
    apply_group_effect(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_relocate_patch_callback(c: &mut Cpu) {
    adapt(c, e_relocate_patch_callback)
}

fn e_relocate_patch_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(relocate_patch_callback(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_iop_upload(c: &mut Cpu) {
    adapt(c, e_iop_upload)
}

fn e_iop_upload(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(iop_upload(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_iop_upload_wait(c: &mut Cpu) {
    adapt(c, e_iop_upload_wait)
}

fn e_iop_upload_wait(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(iop_upload_wait(c, a.w(0))?))
}

fn a_sif_set_dma(c: &mut Cpu) {
    adapt(c, e_sif_set_dma)
}

fn e_sif_set_dma(c: &mut Cpu, a: &Args) -> Done {
    sif_set_dma(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_sif_dma_kick(c: &mut Cpu) {
    adapt(c, e_sif_dma_kick)
}

fn e_sif_dma_kick(c: &mut Cpu, a: &Args) -> Done {
    sif_dma_kick(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sif_dma_poll(c: &mut Cpu) {
    adapt(c, e_sif_dma_poll)
}

fn e_sif_dma_poll(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sif_dma_poll(c, a.w(0))?))
}

fn a_sif_dma_complete(c: &mut Cpu) {
    adapt(c, e_sif_dma_complete)
}

fn e_sif_dma_complete(c: &mut Cpu, a: &Args) -> Done {
    sif_dma_complete(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_add_service_callback(c: &mut Cpu) {
    adapt(c, e_add_service_callback)
}

fn e_add_service_callback(c: &mut Cpu, a: &Args) -> Done {
    add_service_callback(c, a.w(0));
    Ok(Out::VOID)
}

fn a_bank_find_free_slot(c: &mut Cpu) {
    adapt(c, e_bank_find_free_slot)
}

fn e_bank_find_free_slot(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(bank_find_free_slot(c) as u32))
}

/// The replacements of this unit: (address, register adapter, name).
/// SND_GetConfig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_config(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b4dd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_config)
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
        let r = get_config(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetConfig called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_config(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b4fc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_config)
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
        let r = set_config(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_AddTickCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_tick_callback(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_tick_callback)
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
        add_tick_callback(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RemoveTickCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_tick_callback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_tick_callback)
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
        let r = remove_tick_callback(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_BankAdd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_add(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6098;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_add)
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
        let r = bank_add(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_BankRemove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_remove(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6300;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_remove)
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
        let r = bank_remove(c, x0 as i32);
        done(c, ra, r.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b85f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_volume)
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
        let r = set_volume(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelCalcSend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_calc_send(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba740;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_calc_send)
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
        let r = channel_calc_send(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_CentsToPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cents_to_pitch(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba888;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cents_to_pitch)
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
        let v = cents_to_pitch(c, x0 as i32);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_MidiToVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_midi_to_volume(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc570;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_midi_to_volume)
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
        let v = midi_to_volume(c, x0 as i32);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelStopVoices called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_stop_voices(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c2440;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_stop_voices)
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
        let r = channel_stop_voices(c, x0);
        done(c, ra, r.map(|_| 0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_pitch(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c25e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_pitch)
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
        let r = channel_apply_pitch(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ApplyGroupEffect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_group_effect(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c35f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_group_effect)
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
        let r = apply_group_effect(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetSpuFxVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_spu_fx_volume(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c36c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_spu_fx_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_spu_fx_volume(c, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyPan called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_pan(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c38e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_pan)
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
        let r = channel_apply_pan(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifDmaKick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_dma_kick(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c45e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_dma_kick)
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
        let r = sif_dma_kick(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDI_SpuMemSetBase called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spu_mem_set_base(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4e50;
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
        let v = spu_mem_set_base(c, x0 as i32, x1 as i32);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_MemInitHeap called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_init_heap(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5bd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_init_heap)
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
        mem_init_heap(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_GetFxParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_fx_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8218;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_fx_params)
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
        set_ret(c, get_fx_params(x0, x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_FadeVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fade_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8530;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_fade_volume)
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
        let r = fade_volume(c, x0, x1 as i32, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_GetVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_volume(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b86c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_volume)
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
        let r = get_volume(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_IsVoiceReserved called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_voice_reserved(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_voice_reserved)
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
        let v = is_voice_reserved(c, x0 as i32, x1 as i32);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ParsePatch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_patch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003baac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_patch)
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
        let r = parse_patch(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_GetPanGains called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_pan_gains(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc4c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_pan_gains)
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
        get_pan_gains(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RandomSeed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_random_seed(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_random_seed)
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
        random_seed(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RestoreVu0Flags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_restore_vu0_flags(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c07a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_restore_vu0_flags)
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
        restore_vu0_flags(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_GetGroupVoiceRange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_group_voice_range(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c0c18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_group_voice_range)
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
        get_group_voice_range(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyFxEnable called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_fx_enable(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c2ec8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_fx_enable)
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
        let r = channel_apply_fx_enable(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyTimeStretch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_time_stretch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3010;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_time_stretch)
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
        let r = channel_apply_time_stretch(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyDistortion called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_distortion(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c30c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_distortion)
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
        let r = channel_apply_distortion(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyLowpass called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_lowpass(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3178;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_lowpass)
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
        let r = channel_apply_lowpass(c, x0, x1 as i32);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyHighpass called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_highpass(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3250;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_highpass)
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
        let r = channel_apply_highpass(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetSpuReverbMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_spu_reverb_mode(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3500;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_spu_reverb_mode)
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
        set_spu_reverb_mode(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RelocatePatchCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_relocate_patch_callback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3ea8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_relocate_patch_callback)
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
        let v = relocate_patch_callback(c, x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_IopUploadWait called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_iop_upload_wait(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c42f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_iop_upload_wait)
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
        let r = iop_upload_wait(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifSetDma called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_set_dma(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c43c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_set_dma)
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
        let r = sif_set_dma(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifDmaPoll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_dma_poll(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_dma_poll)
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
        let r = sif_dma_poll(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_AddServiceCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_service_callback(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6018;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_service_callback)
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
        add_service_callback(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_NextVoiceGroup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_next_voice_group(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6158;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_next_voice_group)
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
        let v = next_voice_group(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelFindMaxVoice called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_find_max_voice(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6580;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_find_max_voice)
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
        let v = channel_find_max_voice(c, x0, x1 as i32);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_InitPatchParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_patch_params(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7218;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init_patch_params)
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
        let v = init_patch_params(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RandomRange called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_random_range(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c72a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_random_range)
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
        let r = random_range(c, x0 as i32);
        done(c, ra, r.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ReadBigEndian called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_read_big_endian(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c72f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_read_big_endian)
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
        let r = read_big_endian(c, x0, x1 as i32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ParseNextTag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_next_tag(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7388;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_next_tag)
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
        let r = parse_next_tag(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Play called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_play(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6820;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_play)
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
        let r = play(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplySend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_send(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c27e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_send)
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
        let r = channel_apply_send(c, x0, x1);
        done(c, ra, r.map(|_| 0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelApplyVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_apply_volume(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c2a50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_apply_volume)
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
        let r = channel_apply_volume(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5158;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init)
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
        let r = init(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_BankRelocatePatches called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_relocate_patches(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b6788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_relocate_patches)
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
        let r = bank_relocate_patches(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_AllocVoices called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_alloc_voices(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba0b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_alloc_voices)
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
        let ra = c.g[RA][0];
        let r = alloc_voices(c, x0 as i32, x1 as i32, x2, x3 as i32, x4 as i32);
        done(c, ra, r.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_PlayPatchVoices called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_play_patch_voices(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
    x7: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bb140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_play_patch_voices)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6, x7]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, x7 as u64,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::T3][0] = ssx3_ee_rt::cpu::sx(x7);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = play_patch_voices(c, x0, x1, x2, x3, x4, x5 as i32, x6 as i32, x7 as i32);
        done(c, ra, r.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_PlayPatch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_play_patch(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bb588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_play_patch)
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
        let ra = c.g[RA][0];
        let r = play_patch(c, x0, x1, x2, x3, x4);
        done(c, ra, r.map(|v| v as u32));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ParseStreamHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_stream_header(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bb820;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_stream_header)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = parse_stream_header(c, x0, x1, x2, x3, x4, x5);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelStartVoices called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_start_voices(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c3ee0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_start_voices)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = channel_start_voices(c, x0, x1, x2, x3, x4, x5, x6);
        done(c, ra, r.map(|_| 0));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_IopUpload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_iop_upload(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c42d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_iop_upload)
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
        let r = iop_upload(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5910, a_add_tick_callback, "SND_AddTickCallback"),
    (0x003b_5a28, a_add_event_callback, "SND_AddEventCallback"),
    (0x003b_5ba0, a_mem_clamp_block, "SND_MemClampBlock"),
    (0x003b_5bd0, a_mem_init_heap, "SND_MemInitHeap"),
    (0x003b_c5c8, a_random, "SND_Random"),
    (
        0x003c_0c18,
        a_get_group_voice_range,
        "SND_GetGroupVoiceRange",
    ),
    (0x003c_2438, a_tick_stub, "SND_TickStub"),
    (0x003c_25e0, a_channel_apply_pitch, "SND_ChannelApplyPitch"),
    (
        0x003c_2a50,
        a_channel_apply_volume,
        "SND_ChannelApplyVolume",
    ),
    (0x003c_3500, a_set_spu_reverb_mode, "SND_SetSpuReverbMode"),
    (0x003c_36c8, a_set_spu_fx_volume, "SND_SetSpuFxVolume"),
    (0x003c_4e50, a_spu_mem_set_base, "SNDI_SpuMemSetBase"),
    (0x003b_a888, a_cents_to_pitch, "SND_CentsToPitch"),
    (0x003c_6380, a_umul32x32, "SND_UMul32x32"),
    (0x003b_55f0, a_tick, "SND_Tick"),
    (
        0x003c_1298,
        a_release_finished_voices,
        "SND_ReleaseFinishedVoices",
    ),
    (0x003c_38e0, a_channel_apply_pan, "SND_ChannelApplyPan"),
    (0x003b_85f0, a_set_volume, "SND_SetVolume"),
    (0x003c_64a8, a_udiv64by32, "SND_UDiv64by32"),
    (0x003c_07a8, a_restore_vu0_flags, "SND_RestoreVu0Flags"),
    (0x003c_08f8, a_restore_vu0_context, "SND_RestoreVu0Context"),
    (0x003c_7388, a_parse_next_tag, "SND_ParseNextTag"),
    (
        0x003b_54e0,
        a_run_change_callbacks,
        "SND_RunChangeCallbacks",
    ),
    (0x003b_86c0, a_get_volume, "SND_GetVolume"),
    (0x003b_a078, a_is_voice_reserved, "SND_IsVoiceReserved"),
    (
        0x003c_60e0,
        a_run_service_callbacks,
        "SND_RunServiceCallbacks",
    ),
    (0x003c_72f8, a_read_big_endian, "SND_ReadBigEndian"),
    (0x003b_c4c0, a_get_pan_gains, "SND_GetPanGains"),
    (
        0x003c_3ee0,
        a_channel_start_voices,
        "SND_ChannelStartVoices",
    ),
    (
        0x003b_5450,
        a_timer_service_callback,
        "SND_TimerServiceCallback",
    ),
    (0x003c_2440, a_channel_stop_voices, "SND_ChannelStopVoices"),
    (0x003c_27e0, a_channel_apply_send, "SND_ChannelApplySend"),
    (
        0x003c_2ec8,
        a_channel_apply_fx_enable,
        "SND_ChannelApplyFxEnable",
    ),
    (0x003b_6820, a_play, "SND_Play"),
    (0x003b_8218, a_get_fx_params, "SND_GetFxParams"),
    (0x003b_8530, a_fade_volume, "SND_FadeVolume"),
    (0x003b_a740, a_channel_calc_send, "SND_ChannelCalcSend"),
    (0x003b_b820, a_parse_stream_header, "SND_ParseStreamHeader"),
    (0x003c_6158, a_next_voice_group, "SND_NextVoiceGroup"),
    (0x003b_b0c8, a_next_handle_serial, "SND_NextHandleSerial"),
    (0x003c_72a0, a_random_range, "SND_RandomRange"),
    (0x003b_c570, a_midi_to_volume, "SND_MidiToVolume"),
    (
        0x003c_3010,
        a_channel_apply_time_stretch,
        "SND_ChannelApplyTimeStretch",
    ),
    (
        0x003c_3178,
        a_channel_apply_lowpass,
        "SND_ChannelApplyLowpass",
    ),
    (0x003c_7218, a_init_patch_params, "SND_InitPatchParams"),
    (
        0x003c_30c8,
        a_channel_apply_distortion,
        "SND_ChannelApplyDistortion",
    ),
    (
        0x003c_3250,
        a_channel_apply_highpass,
        "SND_ChannelApplyHighpass",
    ),
    (
        0x003c_0be8,
        a_iop_release_channel_callback,
        "SND_IopReleaseChannelCallback",
    ),
    (
        0x003c_e1b0,
        a_channel_start_stream_voices,
        "SND_ChannelStartStreamVoices",
    ),
    (
        0x003c_6580,
        a_channel_find_max_voice,
        "SND_ChannelFindMaxVoice",
    ),
    (0x003b_a0b0, a_alloc_voices, "SND_AllocVoices"),
    (0x003b_aac0, a_parse_patch, "SND_ParsePatch"),
    (0x003b_b140, a_play_patch_voices, "SND_PlayPatchVoices"),
    (0x003b_b588, a_play_patch, "SND_PlayPatch"),
    (0x003b_4dd8, a_get_config, "SND_GetConfig"),
    (0x003b_4fc0, a_set_config, "SND_SetConfig"),
    (0x003b_5158, a_init, "SND_Init"),
    (0x003b_5478, a_start_timer_service, "SND_StartTimerService"),
    (
        0x003b_5948,
        a_remove_tick_callback,
        "SND_RemoveTickCallback",
    ),
    (0x003b_6098, a_bank_add, "SND_BankAdd"),
    (0x003b_6300, a_bank_remove, "SND_BankRemove"),
    (0x003b_6548, a_bank_move, "SND_BankMove"),
    (
        0x003b_6788,
        a_bank_relocate_patches,
        "SND_BankRelocatePatches",
    ),
    (0x003b_8160, a_set_master_volume, "SND_SetMasterVolume"),
    (0x003b_c0b0, a_init_pan_tables, "SND_InitPanTables"),
    (0x003b_c588, a_random_seed, "SND_RandomSeed"),
    (0x003c_0c90, a_set_default_config, "SND_SetDefaultConfig"),
    (0x003c_0e28, a_apply_config, "SND_ApplyConfig"),
    (0x003c_1638, a_init_iop_cmd_buffer, "SND_InitIopCmdBuffer"),
    (0x003c_1980, a_vblank_handler, "SND_VBlankHandler"),
    (0x003c_35f8, a_apply_group_effect, "SND_ApplyGroupEffect"),
    (
        0x003c_3ea8,
        a_relocate_patch_callback,
        "SND_RelocatePatchCallback",
    ),
    (0x003c_42d8, a_iop_upload, "SND_IopUpload"),
    (0x003c_42f8, a_iop_upload_wait, "SND_IopUploadWait"),
    (0x003c_43c0, a_sif_set_dma, "SND_SifSetDma"),
    (0x003c_45e8, a_sif_dma_kick, "SND_SifDmaKick"),
    (0x003c_4898, a_sif_dma_poll, "SND_SifDmaPoll"),
    (0x003c_4918, a_sif_dma_complete, "SND_SifDmaComplete"),
    (
        0x003c_6018,
        a_add_service_callback,
        "SND_AddServiceCallback",
    ),
    (0x003c_6500, a_bank_find_free_slot, "SND_BankFindFreeSlot"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0` (and the VU0 state of the flags test).
    const RES: u32 = DATA + 0x3000;
    /// Gate, default answer and script of the fake callees.
    const GATE: u32 = DATA + 0x5000;
    const ANSWER: u32 = DATA + 0x5004;
    const NEXT_N: u32 = DATA + 0x5008;
    const NEXT_K: u32 = DATA + 0x500c;
    const NEXT_IDX: u32 = DATA + 0x5010;
    const MAGIC: u32 = 0x5d00_0001;
    /// An address with no function behind it: calls to it are faked by the harness.
    const NOWHERE: u32 = 0x0068_0000;
    /// The channel table (8 channels), the envelope segment tables, the voice parameter and
    /// status table (the pointer sits in the middle: negative voice offsets stay inside).
    const CHANS: u32 = DATA + 0x1000;
    const ENV: u32 = DATA + 0x2800;
    const PARAMS: u32 = DATA + 0x4400;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_v0_64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 10] = [
            0.0, 0.5, 1.0, -1.0, 0.0078125, 3.5, 0.001, 100.0, -77.25, 127.0,
        ];
        if r.next_u32() % 5 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 10) as usize].to_bits()
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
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

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    macro_rules! fake_callee {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANSWER));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee!(
        fake_calc_pitch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_apply_pitch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_stop, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_calc_volume,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_apply_volume,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_apply_send,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_release, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_handle, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_ee_pitch, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_ee_volume,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// `SND_NextHandleChannel(first, cursor)`: the first `NEXT_K` calls store the next index of
    /// the script at `NEXT_IDX` into `*cursor` and answer 1, then 0.
    fn fake_next(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(NEXT_N);
        c.bus.write32(NEXT_N, n + 1);
        if n < c.bus.read32(NEXT_K) {
            let cursor = c.g[A1][0] as u32;
            let idx = c.bus.read32(NEXT_IDX + 4 * (n % 8));
            c.bus.write32(cursor, idx);
            c.g[V0][0] = 1;
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine, answering 0.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 11] = [
            (0x003b_a938, fake_calc_pitch),
            (0x003c_25e0, fake_apply_pitch),
            (0x003b_89e0, fake_stop),
            (0x003b_a7b0, fake_calc_volume),
            (0x003c_2a50, fake_apply_volume),
            (0x003c_27e0, fake_apply_send),
            (0x003b_a550, fake_release),
            (0x003b_a6e8, fake_handle),
            (0x003b_aa00, fake_next),
            (0x003c_8a88, fake_ee_pitch),
            (0x003c_8560, fake_ee_volume),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ANSWER, 0);
    }

    // --- Callback tables, heap, random, ranges. ---------------------------------------------------

    /// Installed (1, -1: `lb` non-zero) and not; counts 0..3, 0x7f, and 0x80..0xff (a negative
    /// slot index through `lb`, a count that wraps to 0 at 0xff).
    #[test]
    fn add_tick_callback_boundary() {
        run(a_add_tick_callback, 0x003b_5910, SEEDS, &|c, r, _| {
            put8(c, STATE + ST_INSTALLED, pick(r, &[0, 1, 0xff]));
            let n = pick(r, &[0, 1, 2, 3, 0x7f, 0x80, 0xc8, 0xff]);
            put8(c, STATE + ST_TICK_CBS, n);
            args(c, &[r.next_u32()]);
        });
    }

    /// As the tick table, for the event table.
    #[test]
    fn add_event_callback_boundary() {
        run(a_add_event_callback, 0x003b_5a28, SEEDS, &|c, r, _| {
            put8(c, STATE + ST_INSTALLED, pick(r, &[0, 1, 0xff]));
            let n = pick(r, &[0, 1, 2, 3, 0x7f, 0x80, 0xc8, 0xff]);
            put8(c, STATE + ST_EVENT_CBS, n);
            args(c, &[r.next_u32()]);
        });
    }

    /// The limit below, at and above the block's end (also a sum that wraps).
    #[test]
    fn mem_clamp_block_boundary() {
        run(a_mem_clamp_block, 0x003b_5ba0, SEEDS, &|c, r, seed| {
            let heap = DATA + 0x100;
            let (addr, size) = match seed % 5 {
                0 => (0xffff_fff0, 0x20),
                1 => (r.next_u32() >> 8, r.next_u32() >> 8),
                _ => (r.next_u32() % 0x10_0000, r.next_u32() % 0x10_0000),
            };
            let sum = addr.wrapping_add(size);
            let limit = match r.next_u32() % 6 {
                0 => sum,
                1 => sum.wrapping_sub(1),
                2 => sum.wrapping_add(1),
                3 => 0,
                4 => u32::MAX,
                _ => r.next_u32(),
            };
            put32(c, HEAP_PTR, heap);
            put32(c, heap + 0xc, limit);
            put32(c, DATA + 0x200, addr);
            put32(c, DATA + 0x204, size);
            args(c, &[DATA + 0x200, DATA + 0x204]);
        });
    }

    /// Aligned and unaligned bases, small and large sizes.
    #[test]
    fn mem_init_heap_boundary() {
        run(a_mem_init_heap, 0x003b_5bd0, SEEDS, &|c, r, _| {
            let base =
                DATA + 0x8000 + pick(r, &[0, 1, 4, 8, 0xf, 0x10, 0x18]) + 0x20 * (r.next_u32() % 8);
            let random = r.next_u32() % 0x1_0000;
            let size = pick(r, &[0x10, 0x20, 0x100, 0x1000, 0xf, 0x2f, random]);
            args(c, &[base, size]);
        });
    }

    /// Carries out of every word, and the counter wrap with the whole carry chain (seeds
    /// divisible by 11 set it up exactly).
    #[test]
    fn random_boundary() {
        store_v0!(t, a_random);
        run(t, 0x003b_c5c8, 600, &|c, r, seed| {
            for i in 0..6 {
                let v = match r.next_u32() % 5 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    2 => 1,
                    3 => 0xffff_fffe,
                    _ => r.next_u32(),
                };
                put32(c, RAND + 4 * i, v);
            }
            if seed % 11 == 0 {
                for i in 0..5 {
                    put32(c, RAND + 4 * i, 0);
                }
                put32(c, RAND + 0x14, 0xffff_ffff);
            }
        });
    }

    /// Each render kind (SPU, IOP, EE), combinations (SPU first), none; counts up to 0xff and
    /// the total as a signed halfword.
    #[test]
    fn get_group_voice_range_boundary() {
        run(a_get_group_voice_range, 0x003c_0c18, SEEDS, &|c, r, _| {
            put8(c, STATE + ST_COUNT_B, pick(r, &[0, 8, 0x30, 0xff]));
            put8(c, STATE + ST_COUNT_A, pick(r, &[0, 5, 0x30, 0xff]));
            put16(
                c,
                STATE + ST_CHANNEL_COUNT,
                pick(r, &[0, 5, 48, 0x7fff, 0x8000, 0xffff]),
            );
            put32(c, DATA + 0x100, 0x5a5a_5a5a);
            put32(c, DATA + 0x104, 0xa5a5_a5a5);
            let group = pick(r, &[8, 0x100, 4, 0, 0x108, 0x104, 0x10c, 2, 1, 0x1ff]);
            args(c, &[group, DATA + 0x100, DATA + 0x104]);
        });
    }

    #[test]
    fn tick_stub_boundary() {
        run(a_tick_stub, 0x003c_2438, 8, &|_, _, _| {});
    }

    // --- Pitch. -----------------------------------------------------------------------------------

    /// SPU (output mode 0, 1 and 2: the twin voice), IOP and EE channels; zero, some and four
    /// voices; zero rates (the hardware division), pitches and scales up to 0xffff (the 0x3fff
    /// cap of the SPU rate). The EE voice calls are faked.
    #[test]
    fn channel_apply_pitch_boundary() {
        store_v0!(t, a_channel_apply_pitch);
        run(t, 0x003c_25e0, 600, &|c, r, seed| {
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put32(c, SYNC + SY_PARAMS, PARAMS);
            let index = seed % 4;
            let ch = CHANS + index * CH_SIZE;
            put16(
                c,
                ch + CH_FLAGS,
                pick(r, &[8, 8, 0x100, 0x100, 0, 0, 0x108]),
            );
            let (random_pitch, random_scale) = (r.next_u32(), r.next_u32());
            let pitch = pick(r, &[0, 1, 0x1000, 0x2000, 0xffff, random_pitch]);
            put16(c, ch + CH_PITCH, pitch);
            let scale = pick(r, &[0, 1, 0x1000, 0x1800, 0xffff, random_scale]);
            put16(c, ch + CH_PITCH_SCALE, scale);
            put8(c, ch + CH_VOICE_COUNT, pick(r, &[0, 1, 2, 3, 4]));
            for v in 0..4 {
                put16(c, ch + CH_VOICES + 2 * v, r.next_u32() % 0x28);
            }
            let rate = [0, 1, 22050, 44100, 48000, 0xffff, r.next_u32()];
            put16(c, STATE + ST_EE_RATE, pick(r, &rate));
            put16(c, STATE + ST_IOP_RATE, pick(r, &rate));
            put8(c, STATE + ST_COUNT_A, r.next_u32() % 8);
            put8(c, STATE + ST_COUNT_B, r.next_u32() % 8);
            put8(c, STATE + ST_OUTPUT_MODE, pick(r, &[0, 1, 2]));
            args(c, &[index]);
        });
    }

    /// Octave steps up and down (exact multiples of 1200 too), the lookup of positive and
    /// negative steps and the -255 floor; the fraction table is random bytes.
    #[test]
    fn cents_to_pitch_boundary() {
        store_v0!(t, a_cents_to_pitch);
        const CENTS: [i32; 16] = [
            0, 1, 1199, 1200, 1201, -1, -1199, -1200, -1201, 2400, -2400, 14400, -14400, 100, -100,
            599,
        ];
        run(t, 0x003b_a888, 800, &|c, r, seed| {
            for i in 0..256 {
                put8(c, CENTS_TABLE + i, r.next_u32());
            }
            let cents = match seed % 4 {
                0 => r.next_u32() as i32 % 300_000,
                _ => CENTS[seed as usize / 4 % 16],
            };
            args(c, &[cents as u32]);
        });
    }

    // --- Volume. ----------------------------------------------------------------------------------

    fn volume_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        put32(c, STATE + ST_CHANNELS, CHANS);
        put32(c, SYNC + SY_PARAMS, PARAMS);
        for w in 0..48 * 8 {
            let v = rf(r);
            put32(c, GAINS + 4 * w, v);
        }
        let index = seed % 4;
        let ch = CHANS + index * CH_SIZE;
        put16(
            c,
            ch + CH_FLAGS,
            pick(r, &[8, 8, 0x100, 0x100, 0, 0, 0x108]),
        );
        let volume = rf(r);
        put32(c, ch + CH_VOLUME, volume);
        put8(c, ch + CH_PAN, r.next_u32());
        put8(c, ch + CH_VOICE_COUNT, pick(r, &[0, 1, 2, 3, 4]));
        for v in 0..4 {
            put16(c, ch + CH_VOICES + 2 * v, r.next_u32() % 0x1f);
        }
        put8(c, STATE + ST_SPEAKERS, pick(r, &[0, 1, 2, 4, 5, 6]));
        put8(c, STATE + ST_AUX_SENDS, pick(r, &[0, 1, 2]));
        put8(c, STATE + ST_OUTPUT_MODE, pick(r, &[0, 1, 2]));
        put8(c, STATE + ST_COUNT_A, r.next_u32() % 8);
        put8(c, STATE + ST_COUNT_B, r.next_u32() % 8);
        args(c, &[index]);
    }

    /// SPU channels in output mode 0, 2 with four speakers and 2 with others (the twin voice
    /// levels), IOP channels (the byte levels) and EE channels (`SND_EeVoiceSetVolume` faked);
    /// no voices, no outputs, one to four voices; arbitrary pan bytes and float bits.
    #[test]
    fn channel_apply_volume_boundary() {
        run(a_channel_apply_volume, 0x003c_2a50, 600, &volume_fixture);
    }

    /// The handle's first channel negative (the error comes back); no channel after it; the
    /// channel's volume already equal (0 at once) or not; a send above zero or not. The helper
    /// callees are faked: `SND_NextHandleChannel` walks a script of indices.
    #[test]
    fn set_volume_boundary() {
        store_v0!(t, a_set_volume);
        run(t, 0x003b_85f0, 600, &|c, r, _| {
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put32(c, ANSWER, pick(r, &[0xffff_ffff, 0xffff_fff7, 0, 1, 2, 3]));
            let random = r.next_u32() & 0xffff;
            let volume = pick(r, &[0, 1, 0x7fff, 0x8000, 0xffff, random]);
            put32(c, NEXT_K, pick(r, &[0, 1, 2, 3, 5]));
            for i in 0..8 {
                put32(c, NEXT_IDX + 4 * i, r.next_u32() % 4);
            }
            for k in 0..4 {
                let ch = CHANS + k * CH_SIZE;
                let same = r.next_u32() % 4 == 0;
                put32(
                    c,
                    ch + CH_SWEEP,
                    if same { volume << 16 } else { r.next_u32() },
                );
                put32(c, ch + CH_SWEEP_STEP, r.next_u32());
                put16(c, ch + CH_SEND, pick(r, &[0xfffd, 0, 1, 5]));
                put16(c, ch + CH_VOICES, r.next_u32() % 0x20);
            }
            args(c, &[r.next_u32() % 0x1000, volume]);
        });
    }

    // --- Pan. -------------------------------------------------------------------------------------

    /// One speaker (mono: half power, the sixth voice), one voice (smooth and gain-table pans,
    /// with and without aux sends, 5 speakers with the SPU flag: the centre/rear split), several
    /// voices (every layout choice: 5 speakers with/without sends, quad, stereo smooth and
    /// not, other speaker counts; 0..6 voices: the LFE voice, the second voice's centre/rear
    /// slots, the smooth back-half flip). The pan lookups run for real (the game's tables are
    /// loaded); `SND_ChannelApplyVolume` is faked.
    #[test]
    fn channel_apply_pan_boundary() {
        run(a_channel_apply_pan, 0x003c_38e0, 900, &|c, r, seed| {
            elf_image(c);
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            for w in 0..0x24 {
                let v = r.next_u32();
                put32(c, LAYOUTS + 4 * w, v);
            }
            for w in 0..48 * 8 {
                let v = rf(r);
                put32(c, GAINS + 4 * w, v);
            }
            let index = seed % 4;
            let ch = CHANS + index * CH_SIZE;
            put8(c, STATE + ST_SPEAKERS, pick(r, &[1, 2, 3, 4, 5, 5, 6, 0]));
            put8(c, STATE + ST_AUX_SENDS, pick(r, &[0, 1, 2]));
            put8(
                c,
                ch + CH_VOICE_COUNT,
                pick(r, &[0, 1, 1, 2, 3, 4, 5, 6, 6]),
            );
            for v in 0..6 {
                put16(c, ch + CH_VOICES + 2 * v, r.next_u32() % 0x1f);
                put16(c, ch + CH_VOICE_ANGLES + 2 * v, r.next_u32());
            }
            put16(c, ch + CH_ANGLE, r.next_u32());
            put16(c, ch + CH_FLAGS, pick(r, &[0, 0x40, 8, 0x48, 0x40]));
            args(c, &[index]);
        });
    }

    // --- SPU reverb and memory. -------------------------------------------------------------------

    /// Every preset mapping (0..1, 5, 10, 20, 30, 40, 50, 100, 110, 120) and values that pass
    /// through (including addresses past the table); random work area sizes.
    #[test]
    fn set_spu_reverb_mode_boundary() {
        run(a_set_spu_reverb_mode, 0x003c_3500, SEEDS, &|c, r, _| {
            for i in 0..16 {
                let v = r.next_u32() % 0x30_0000;
                put32(c, REVERB_WORK_TABLE + 4 * i, v);
            }
            put32(c, SYNC + SY_PARAMS, PARAMS);
            put8(c, STATE + ST_REVERB_DEPTH, r.next_u32());
            put8(c, STATE + ST_REVERB_DELAY, r.next_u32());
            let mode = pick(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    5,
                    6,
                    10,
                    20,
                    30,
                    40,
                    50,
                    100,
                    110,
                    120,
                    7,
                    8,
                    9,
                    130,
                    1000,
                    0xffff_ffff,
                ],
            );
            args(c, &[mode]);
        });
    }

    /// No voice block, flag 8 clear, and the levels with ordinary and arbitrary float bits.
    #[test]
    fn set_spu_fx_volume_boundary() {
        run(a_set_spu_fx_volume, 0x003c_36c8, SEEDS, &|c, r, _| {
            put32(c, SYNC + SY_PARAMS, pick(r, &[0, PARAMS, PARAMS]));
            let (left, right) = (rf(r), rf(r));
            put32(c, FX_BUS + 0xc, left);
            put32(c, FX_BUS + 0x10, right);
            args(c, &[r.next_u32(), pick(r, &[0, 8, 0x18, 1, 0x10])]);
        });
    }

    /// Defaults (-1) and explicit bases and ends around every limit: the start below 321 units
    /// (-8, nothing stored), the end above 0x8000 units (-8, the start stored), exact edges.
    #[test]
    fn spu_mem_set_base_boundary() {
        store_v0!(t, a_spu_mem_set_base);
        let bases: [u32; 12] = [
            0xffff_ffff,
            0,
            0x3f,
            20479,
            20480,
            20543,
            0x5000,
            0x20_0000,
            0x1ff_ffff,
            0x8000_0000,
            0xffff_fff0,
            64,
        ];
        let ends: [u32; 12] = [
            0xffff_ffff,
            0,
            0x3f,
            0x20_0000,
            0x20_0001,
            0x1f_ffc1,
            0x1f_ffc0,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_fff0,
            0x10_0000,
            64,
        ];
        run(t, 0x003c_4e50, SEEDS, &|c, r, _| {
            let base = pick(r, &bases);
            let end = pick(r, &ends);
            put16(c, SYNC + SY_SPU_START, 0x5a5a);
            put16(c, SYNC + SY_SPU_END, 0xa5a5);
            args(c, &[base, end]);
        });
    }

    // --- The driver tick. -------------------------------------------------------------------------

    fn tick_channel_fixture(c: &mut Cpu, r: &mut Rng, ch: u32) {
        put8(c, ch + CH_ALLOCATED, pick(r, &[1, 1, 1, 1, 0, 2]));
        put32(
            c,
            ch,
            pick(r, &[3, 7, 0x100, 0x100, 0xffff_ffff, 0x8000_0000]),
        );
        put32(c, ch + CH_PITCH_LFO, pick(r, &[0, 0, 1]));
        put8(c, ch + CH_PITCH_LFO_POS, pick(r, &[0, 1, 2, 254, 255]));
        put8(c, ch + CH_PITCH_LFO_LEN, pick(r, &[0, 1, 2, 3, 255]));
        put32(c, ch + CH_VOL_LFO, pick(r, &[0, 0, 1]));
        put8(c, ch + CH_VOL_LFO_POS, pick(r, &[0, 1, 2, 254, 255]));
        put8(c, ch + CH_VOL_LFO_LEN, pick(r, &[0, 1, 2, 3, 255]));
        put32(
            c,
            ch + CH_SWEEP_STEP,
            pick(r, &[0, 0, 5, 0xffff_fffb, 0x7fff_ffff, 0x8000_0000]),
        );
        put32(
            c,
            ch + CH_SWEEP,
            pick(r, &[0, 100, 0xffff_ff9c, 3, 0xffff_fffe]),
        );
        put32(
            c,
            ch + CH_SWEEP_TARGET,
            pick(r, &[0, 100, 0xffff_ff9c, 10, 0xffff_fff6, 5]),
        );
        put32(
            c,
            ch + CH_ENV_TICKS,
            pick(r, &[0, 1, 1, 2, 5, 0x7fff_ffff, 0x8000_0000]),
        );
        put32(c, ch + CH_ENV_STEP, pick(r, &[0, 0, 3, 0xffff_fffd]));
        let level = r.next_u32() >> 8;
        put32(c, ch + CH_ENV_LEVEL, level);
        put8(c, ch + CH_ENV_SEGMENT, pick(r, &[0, 1, 2, 126, 127, 255]));
        put8(
            c,
            ch + CH_ENV_SEGMENTS,
            pick(r, &[0, 1, 2, 3, 4, 0x7f, 0x80, 0xff]),
        );
        put32(c, ch + CH_ENV_TABLE, ENV);
    }

    /// Callbacks (none, some, a negative count), channels (none, some, a negative count):
    /// unallocated, dead-handle and live channels, each LFO off/on at and past its length, the
    /// sweep off, rising, falling, reaching its target or going negative (the stop), the
    /// envelope level step, a segment end with the next segment loaded (negative and zero
    /// tick counts: the endless segment and the hardware division by zero) or the stop after
    /// the last, and the volume recompute. The per-channel helpers are faked.
    #[test]
    fn tick_boundary() {
        run(a_tick, 0x003b_55f0, 600, &|c, r, _| {
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put32(c, STATE + ST_TICKS, pick(r, &[0, 5, 0xffff_ffff]));
            put8(c, STATE + ST_TICK_CBS, pick(r, &[0, 1, 2, 3, 0x80]));
            for i in 0..3 {
                put32(
                    c,
                    STATE + ST_TICK_CB_TABLE + 4 * i,
                    NOWHERE + 0x10 * (i + 1),
                );
            }
            put16(
                c,
                STATE + ST_CHANNEL_COUNT,
                pick(r, &[0, 1, 2, 3, 4, 4, 0xffff]),
            );
            for w in 0..0x100 {
                let ticks = pick(r, &[0, 1, 5, 100, 0xffff_ffff, 0x8000_0000]);
                let target = r.next_u32();
                put32(c, ENV - 0x400 + 8 * w, ticks);
                put32(c, ENV - 0x400 + 8 * w + 4, target);
            }
            for k in 0..4 {
                tick_channel_fixture(c, r, CHANS + k * CH_SIZE);
            }
        });
    }

    // --- Voice release. ---------------------------------------------------------------------------

    /// Both groups: keys zero and set, a pending timed stop (no release), the key changed or
    /// not, the first group's remaining count zero (release, the mirror voice in output mode 2)
    /// or not, the second group's remaining word -1 or not; zero to three channels and voices.
    /// `SND_ChannelRelease` is faked.
    #[test]
    fn release_finished_voices_boundary() {
        run(a_release_finished_voices, 0x003c_1298, 900, &|c, r, _| {
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put32(c, SYNC + SY_PARAMS, PARAMS);
            put8(c, STATE + ST_COUNT_A, pick(r, &[0, 1, 2, 3, 3]));
            put8(c, STATE + ST_COUNT_B, pick(r, &[0, 1, 2, 3, 3]));
            put8(c, STATE + ST_OUTPUT_MODE, pick(r, &[0, 1, 2]));
            for k in 0..8 {
                let ch = CHANS + k * CH_SIZE;
                put16(c, ch + CH_STOP, pick(r, &[0xffff, 0xffff, 0xffff, 0, 5]));
                put8(c, ch + CH_VOICE_COUNT, pick(r, &[0, 1, 2, 3]));
                for j in 0..3 {
                    put16(c, ch + CH_VOICES + 2 * j, r.next_u32() % 0x20);
                }
            }
            for i in 0..4 {
                let random = r.next_u32() | 1;
                let key_a = pick(r, &[0, 0x0080_0000, 0x8000_0000, random]);
                put32(c, PARAMS + (i << 3) + KEY_A, key_a);
                let same = r.next_u32() % 2 == 0;
                put32(
                    c,
                    SYNC + SEEN_A + (i << 3),
                    if same { key_a } else { r.next_u32() },
                );
                put32(c, SYNC + SEEN_A + (i << 3) + 4, pick(r, &[0, 0, 7]));
                let random = r.next_u32() | 1;
                let key_b = pick(r, &[0, random, random]);
                put32(c, PARAMS + (i << 4) + KEY_B, key_b);
                let same = r.next_u32() % 2 == 0;
                put32(
                    c,
                    SYNC + SEEN_B + (i << 3),
                    if same { key_b } else { r.next_u32() },
                );
                put32(
                    c,
                    SYNC + SEEN_B + (i << 3) + 4,
                    pick(r, &[0xffff_ffff, 0, 7]),
                );
            }
        });
    }

    // --- Integer helpers. -------------------------------------------------------------------------

    /// Zero, all-ones, 16-bit edges and random operands; the partial products come from the real
    /// `__muldi3`.
    #[test]
    fn umul32x32_boundary() {
        store_v0_64!(t, a_umul32x32);
        const V: [u32; 8] = [
            0,
            1,
            0xffff,
            0x1_0000,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
            0xabcd,
        ];
        run(t, 0x003c_6380, SEEDS, &|c, r, seed| {
            let a = if seed % 3 == 0 {
                r.next_u32()
            } else {
                V[(seed / 3) as usize % 8]
            };
            let b = if seed % 4 == 0 {
                r.next_u32()
            } else {
                V[r.next_u32() as usize % 8]
            };
            args(c, &[a, b]);
        });
    }

    /// Zero, one, small, 2^31 and above divisors (the 32-bit running remainder wraps), full
    /// 64-bit dividends.
    #[test]
    fn udiv64by32_boundary() {
        store_v0!(t, a_udiv64by32);
        run(t, 0x003c_64a8, 600, &|c, r, _| {
            let x = match r.next_u32() % 4 {
                0 => r.next_u32() as u64,
                1 => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                2 => (r.next_u32() as u64) << 32,
                _ => u64::MAX,
            };
            let d = pick(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    10,
                    0x1234_5678,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x8000_0001,
                    0xffff_ffff,
                ],
            );
            c.g[A0][0] = x;
            c.g[A1][0] = sx(d);
        });
    }

    // --- VU0 flags. -------------------------------------------------------------------------------

    /// VF1 and VF2, in RAM (the flags are not reproduced).
    fn store_vu(c: &mut Cpu) {
        for (n, reg) in [1usize, 2].into_iter().enumerate() {
            let v = c.vu0().vf(reg);
            for (k, w) in v.into_iter().enumerate() {
                c.bus.write32(RES + 16 * n as u32 + 4 * k as u32, w);
            }
        }
    }

    macro_rules! with_vu {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                store_vu(c);
            }
        };
    }

    /// Every combination of the bits that pick the lane values (0x8800, 0x8, 0x80), shifted
    /// through the four lanes; the two kept registers are compared (the flags the old multiply
    /// leaves are not reproduced).
    #[test]
    fn restore_vu0_flags_boundary() {
        with_vu!(t, a_restore_vu0_flags);
        run(t, 0x003c_07a8, 600, &|c, r, seed| {
            let status = match seed % 3 {
                0 => r.next_u32(),
                1 => pick(
                    r,
                    &[
                        0, 0x8, 0x80, 0x88, 0x800, 0x8000, 0x8800, 0x8888, 0x888, 0xffff,
                    ],
                ),
                _ => r.next_u32() & 0x8888,
            };
            args(c, &[status]);
        });
    }

    // --- List snd-2: the core API, continued. -----------------------------------------------------

    /// Scratch area of the fixtures of this list (descriptors, streams, tables).
    const BLOB: u32 = DATA + 0x8000;

    fake_callee!(
        fake_apply_pan,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_apply_fx, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_time_stretch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_distortion,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_lowpass, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_highpass, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_run_service,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_validate, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_get_patch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_play_patch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_pt_header,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_mem_alloc,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_mem_copy, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_init_patch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_ee_start, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_ee_activate,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_ee_stop, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_ee_aux, ssx3_game_base::difftest::fakes::deleted_body);

    /// The fakes of this list, hooked into their override slots (once per process; gated by
    /// the same word as [`arm`]'s). Call it after [`arm`].
    fn arm2(_c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 18] = [
            (0x003c_38e0, fake_apply_pan),
            (0x003c_2ec8, fake_apply_fx),
            (0x003c_3010, fake_time_stretch),
            (0x003c_30c8, fake_distortion),
            (0x003c_3178, fake_lowpass),
            (0x003c_3250, fake_highpass),
            (0x003c_60e0, fake_run_service),
            (0x003b_64d8, fake_validate),
            (0x003c_6540, fake_get_patch),
            (0x003b_b588, fake_play_patch),
            (0x003b_bda0, fake_pt_header),
            (0x003b_5c60, fake_mem_alloc),
            (0x003c_51e8, fake_mem_copy),
            (0x003c_7218, fake_init_patch),
            (0x003c_8158, fake_ee_start),
            (0x003c_83a0, fake_ee_activate),
            (0x003c_8468, fake_ee_stop),
            (0x003c_8598, fake_ee_aux),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// One of `of`, or (one time in `of.len() + 1`) a random value.
    fn pick_rnd(r: &mut Rng, of: &[u32]) -> u32 {
        let random = r.next_u32();
        let i = r.next_u32() as usize % (of.len() + 1);
        of.get(i).copied().unwrap_or(random)
    }

    /// Random words from `at`.
    fn fill32(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// A channel record's common state: the table, the parameter block, voice bases, output
    /// mode, flags, one to four voices (numbered from the IOP base, so `voice - base` stays small).
    fn chan_setup(c: &mut Cpu, r: &mut Rng, channel: u32, flags: u32) -> u32 {
        put32(c, STATE + ST_CHANNELS, CHANS);
        put32(c, SYNC + SY_PARAMS, PARAMS);
        let first = r.next_u32() % 4;
        put8(c, STATE + ST_COUNT_A, first);
        put8(c, STATE + ST_COUNT_B, r.next_u32() % 4);
        put8(c, STATE + ST_OUTPUT_MODE, pick(r, &[0, 1, 2]));
        let ch = CHANS + channel * CH_SIZE;
        put16(c, ch + CH_FLAGS, flags);
        put8(c, ch + CH_VOICE_COUNT, pick(r, &[0, 1, 2, 3, 4]));
        for v in 0..4 {
            put16(c, ch + CH_VOICES + 2 * v, first + r.next_u32() % 8);
        }
        put32(c, ch + CH_EE_PARAM, r.next_u32());
        ch
    }

    // --- VU0 context. -----------------------------------------------------------------------------

    /// VF1 to VF31 and ACC, in RAM (the flags are not reproduced).
    fn store_vu_all(c: &mut Cpu) {
        for reg in 1..32usize {
            let v = c.vu0().vf(reg);
            for (k, w) in v.into_iter().enumerate() {
                c.bus.write32(RES + 16 * (reg as u32 - 1) + 4 * k as u32, w);
            }
        }
        let acc = c.vu0().acc();
        for (k, w) in acc.into_iter().enumerate() {
            c.bus.write32(RES + 0x1f0 + 4 * k as u32, w);
        }
    }

    macro_rules! with_vu_all {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                store_vu_all(c);
            }
        };
    }

    /// Random context words; the flag word the way the flags test picks them (random, the bit
    /// combinations that choose the lane values, only those bits). The real
    /// `SND_RestoreVu0Flags` runs. VF1 to VF31 and ACC are compared (not the flags).
    #[test]
    fn restore_vu0_context_boundary() {
        with_vu_all!(t, a_restore_vu0_context);
        run(t, 0x003c_08f8, 200, &|c, r, seed| {
            fill32(c, r, BLOB, 0x82);
            let flags = match seed % 3 {
                0 => r.next_u32(),
                1 => pick(r, &[0, 0x8, 0x80, 0x88, 0x800, 0x8000, 0x8800, 0x8888]),
                _ => r.next_u32() & 0x8888,
            };
            put32(c, BLOB + 0x200, flags);
            args(c, &[BLOB]);
        });
    }

    // --- Tag streams. -----------------------------------------------------------------------------

    /// Zero to three 0xfc paddings, then each kind of tag (end 0xff, markers 0xfd and 0xfe, a
    /// value tag), with lengths 0..5 and 9 and the long form (the 4-byte length: 0..5, 0x20,
    /// 0x80000000, 0xfffffff0); the stream state's words start random. The real
    /// `SND_ReadBigEndian` runs.
    #[test]
    fn parse_next_tag_boundary() {
        store_v0!(t, a_parse_next_tag);
        run(t, 0x003c_7388, 600, &|c, r, _| {
            fill32(c, r, BLOB, 5);
            let mut p = BLOB + 0x100;
            put32(c, BLOB + TG_P, p);
            for _ in 0..pick(r, &[0, 0, 1, 3]) {
                put8(c, p, 0xfc);
                p += 1;
            }
            let tag = pick(r, &[0xff, 0xfd, 0xfe, 0x80, 0x84, 0x88, 0x13, 0xa0]);
            put8(c, p, tag);
            p += 1;
            let len = pick(r, &[0, 1, 2, 3, 4, 5, 9, 0xff]);
            put8(c, p, len);
            p += 1;
            if len == 0xff {
                let n = pick(r, &[0, 1, 2, 3, 4, 5, 0x20, 0x8000_0000, 0xffff_fff0]);
                for b in n.to_be_bytes() {
                    put8(c, p, b as u32);
                    p += 1;
                }
            }
            for k in 0..16 {
                put8(c, p + k, r.next_u32());
            }
            args(c, &[BLOB]);
        });
    }

    /// Lengths 0..8 (1 to 3: both signs of the top bit; 4 and wider as they are) over bytes at
    /// the edges (0, 0x7f, 0x80, 0xff) and random.
    #[test]
    fn read_big_endian_boundary() {
        store_v0!(t, a_read_big_endian);
        run(t, 0x003c_72f8, 600, &|c, r, _| {
            for k in 0..8 {
                let v = pick_rnd(r, &[0, 0x7f, 0x80, 0xff]);
                put8(c, BLOB + k, v);
            }
            let n = pick(r, &[0, 1, 1, 2, 2, 3, 3, 4, 5, 6, 8]);
            args(c, &[BLOB, n]);
        });
    }

    /// The tag list of a header: `id, len, payload` entries then the end tag.
    fn emit_tag(c: &mut Cpu, p: u32, id: u32, payload: &[u8], long: bool) -> u32 {
        let mut p = p;
        put8(c, p, id);
        p += 1;
        if long {
            put8(c, p, 0xff);
            p += 1;
            for b in (payload.len() as u32).to_be_bytes() {
                put8(c, p, b as u32);
                p += 1;
            }
        } else {
            put8(c, p, payload.len() as u32);
            p += 1;
        }
        for b in payload {
            put8(c, p, *b as u32);
            p += 1;
        }
        p
    }

    /// "PT" headers (tags of every kind: bytes, halves, words, the six copied blocks, the
    /// reference, the flags in all combinations, markers, stereo and mono layouts, one to four
    /// channels, long lengths, unknown ids, padding), "GSTR" headers (with and without the
    /// `isGstr` flag), other magics (`P?`, `GS?`, none). The callees `SND_MemAlloc`,
    /// `SND_MemCopy`, `SND_InitPatchParams` and `SND_ParsePtHeader` are faked (the allocation
    /// answers a scratch address), `memset`, `SND_ParseNextTag` and `SND_ReadBigEndian` run.
    #[test]
    fn parse_stream_header_boundary() {
        const HDR: u32 = BLOB + 0x1000;
        const OUT: u32 = BLOB + 0x1100;
        const EXTRA: u32 = BLOB + 0x1200;
        const FLAG: u32 = BLOB + 0x1300;
        run(a_parse_stream_header, 0x003b_b820, 900, &|c, r, seed| {
            arm(c);
            arm2(c);
            put32(c, ANSWER, BLOB + 0x2000);
            put32(c, STATE + ST_SPEAKERS, pick(r, &[1, 2, 2, 6]));
            fill32(c, r, STATE + ST_LAYOUT_TABLE, 0x12);
            fill32(c, r, HDR, 2);
            fill32(c, r, OUT, 0x1c);
            fill32(c, r, EXTRA, 0xc);
            put8(c, FLAG, r.next_u32());
            let src = BLOB;
            let magic: &[u8; 4] = match seed % 8 {
                0 | 1 | 2 | 3 => b"PTxx",
                4 => b"GSTR",
                5 => b"PQxx",
                6 => b"GSTx",
                _ => b"\0\0\0\0",
            };
            for (k, b) in magic.iter().enumerate() {
                put8(c, src + k as u32, *b as u32);
            }
            let mut p = src + 4;
            let mut markers = 0;
            for _ in 0..pick(r, &[0, 1, 3, 5, 7]) {
                if r.next_u32() % 9 == 0 {
                    put8(c, p, 0xfc);
                    p += 1;
                }
                let kind = r.next_u32() % 10;
                let n = r.next_u32() as u8;
                p = match kind {
                    0 => emit_tag(c, p, 0x82, &[pick(r, &[1, 2, 3, 4]) as u8], false),
                    1 => {
                        let f = pick(r, &[0, 4, 0x10, 0x14, 0x100, 0x200, 0x300, 0x308, 8, 0x108]);
                        emit_tag(c, p, 0x8c, &[(f >> 8) as u8, f as u8], false)
                    }
                    2 => {
                        let id = pick(r, &[0xa0, 0x9c, 0x9d, 0x9e, 0x9f, 0xa6, 0xa7]);
                        emit_tag(
                            c,
                            p,
                            id,
                            &[n, n ^ 0x5a, n.wrapping_add(7), 3][..1 + (n as usize % 4)],
                            false,
                        )
                    }
                    3 => {
                        let id = pick(r, &[0x98, 0x99, 0x9a, 0x9b, 0xa4, 0xa5]);
                        let len = pick(r, &[0, 1, 3, 8]) as usize;
                        let data: Vec<u8> = (0..len).map(|k| n.wrapping_add(k as u8)).collect();
                        emit_tag(c, p, id, &data, r.next_u32() % 4 == 0)
                    }
                    4 => {
                        let id = pick(r, &[0x80, 0x13, 0x0a, 0x06]);
                        emit_tag(c, p, id, &[n], false)
                    }
                    5 => {
                        let id = pick(r, &[0x85, 0x88, 0x89, 0x94, 0x95, 0xa2, 0xa3]);
                        emit_tag(c, p, id, &[n, 1, 0, 0][..1 + (n as usize % 4)], false)
                    }
                    6 => emit_tag(c, p, 0x84, &[n, 0x55], false),
                    7 => emit_tag(c, p, 0x8a, &[n, 1, 2, 3, 4, 5], false),
                    8 if markers < 4 => {
                        markers += 1;
                        let len = pick(r, &[0, 1, 4]) as usize;
                        let data: Vec<u8> = (0..len).map(|k| n ^ k as u8).collect();
                        emit_tag(c, p, 0x14, &data, false)
                    }
                    _ => emit_tag(c, p, pick(r, &[0x55, 0x01, 0xa1]), &[n], false),
                };
            }
            put8(c, p, 0xff);
            let flag = pick(r, &[0, FLAG]);
            args(c, &[r.next_u32(), src, HDR, OUT, EXTRA, flag]);
        });
    }

    // --- Callback lists. --------------------------------------------------------------------------

    /// The change counter equal to the remembered one or not; zero to three registered
    /// callbacks (nodes `{next, ?, fn, arg}`, the functions are addresses nothing is behind).
    #[test]
    fn run_change_callbacks_boundary() {
        run(a_run_change_callbacks, 0x003b_54e0, 400, &|c, r, _| {
            let count = r.next_u32();
            put32(c, STATE + ST_CHANGE_COUNT, count);
            let same = r.next_u32() % 3 == 0;
            put32(c, CHANGE_SEEN, if same { count } else { r.next_u32() });
            let nodes = pick(r, &[0, 1, 2, 3]);
            put32(c, STATE + ST_CHANGE_LIST, if nodes == 0 { 0 } else { BLOB });
            for i in 0..nodes {
                let node = BLOB + 0x10 * i;
                put32(c, node, if i + 1 < nodes { node + 0x10 } else { 0 });
                put32(c, node + 8, NOWHERE + 0x10 * i);
                let arg = r.next_u32();
                put32(c, node + 0xc, arg);
            }
        });
    }

    /// Disabled, enabled with 0 to 5 callbacks (and a negative count).
    #[test]
    fn run_service_callbacks_boundary() {
        run(a_run_service_callbacks, 0x003c_60e0, 400, &|c, r, _| {
            put8(c, STATE + ST_INSTALLED, pick(r, &[0, 1, 1, 1, 0xff]));
            put8(
                c,
                STATE + ST_SERVICE_COUNT,
                pick(r, &[0, 1, 2, 3, 5, 0x80, 0xff]),
            );
            for k in 0..5 {
                put32(
                    c,
                    STATE + ST_SERVICE_FNS + 4 * k,
                    NOWHERE + 0x100 + 0x10 * k,
                );
            }
        });
    }

    /// One call of `SND_RunServiceCallbacks` (faked), 0 back.
    #[test]
    fn timer_service_callback_boundary() {
        store_v0!(t, a_timer_service_callback);
        run(t, 0x003b_5450, 20, &|c, _, _| {
            arm(c);
            arm2(c);
            args(c, &[0, 0, 0, 0]);
        });
    }

    // --- Queries. ---------------------------------------------------------------------------------

    /// A handle that is not playing (-1, -9), channels 0..3 with arbitrary stored volumes.
    /// `SND_HandleToChannel` is faked.
    #[test]
    fn get_volume_boundary() {
        store_v0!(t, a_get_volume);
        run(t, 0x003b_86c0, 300, &|c, r, _| {
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put32(c, ANSWER, pick(r, &[0xffff_ffff, 0xffff_fff7, 0, 1, 2, 3]));
            for k in 0..4 {
                put16(c, CHANS + k * CH_SIZE + CH_SHORT_VOLUME, r.next_u32());
            }
            args(c, &[r.next_u32()]);
        });
    }

    /// Voices in and out of the table, counts from nothing to six and negative.
    #[test]
    fn is_voice_reserved_boundary() {
        store_v0!(t, a_is_voice_reserved);
        run(t, 0x003b_a078, 400, &|c, r, _| {
            for k in 0..6 {
                put16(
                    c,
                    RESERVED_VOICES + 2 * k,
                    pick(r, &[0, 1, 2, 3, 4, 5, 0xffff]),
                );
            }
            let voice = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 0xffff_ffff]);
            let count = pick(r, &[0, 1, 2, 3, 4, 5, 6, 0xffff_fffe]);
            args(c, &[voice, count]);
        });
    }

    /// No speakers, one to six; every pan byte pair (the high byte indexes the tables), gain
    /// tables of random levels.
    #[test]
    fn get_pan_gains_boundary() {
        run(a_get_pan_gains, 0x003b_c4c0, 400, &|c, r, _| {
            put8(c, STATE + ST_SPEAKERS, pick(r, &[0, 1, 2, 4, 5, 6]));
            for k in 0..6 {
                put32(c, PAN_TABLES + 4 * k, BLOB + 0x100 * k);
                fill32(c, r, BLOB + 0x100 * k, 0x40);
            }
            fill32(c, r, BLOB + 0x1000, 8);
            args(c, &[r.next_u32(), BLOB + 0x1000]);
        });
    }

    /// The three effect kinds (8, 4, 0x100), with other flag bits around them, and the others
    /// (null); voices from 0 to large.
    #[test]
    fn get_fx_params_boundary() {
        store_v0!(t, a_get_fx_params);
        run(t, 0x003b_8218, 400, &|c, r, _| {
            let flags = pick_rnd(
                r,
                &[
                    8, 4, 0x100, 0, 0x71c, 0x108, 0x10c, 0x1, 0x2008, 0xff04, 0x18,
                ],
            );
            let voice = pick_rnd(r, &[0, 1, 2, 3, 7, 0x1f]);
            args(c, &[voice, flags]);
        });
    }

    /// Groups of every type bit (0x71c), second-stage bits (0xe0) and the 0x80 bit against
    /// requests with and without type bits, second-stage bits and `b3 == 1`; the cursor from -1 to
    /// past the end, tables of 0 to 5 groups.
    #[test]
    fn next_voice_group_boundary() {
        store_v0!(t, a_next_voice_group);
        run(t, 0x003c_6158, 900, &|c, r, _| {
            let count = pick(r, &[0, 1, 2, 3, 5]);
            put8(c, STATE + ST_GROUP_COUNT, count);
            for k in 0..5 {
                let random = r.next_u32() & 0x7fc;
                let bits = pick(
                    r,
                    &[
                        0x8, 0x4, 0x100, 0x10, 0x20, 0x40, 0x80, 0xa0, 0x108, 0x14, 0x0, random,
                    ],
                );
                put16(c, STATE + ST_GROUP_MASKS + 2 * k, bits);
            }
            let random = r.next_u32() & 0x7fc;
            let wanted = pick(
                r,
                &[
                    0, 0x8, 0x4, 0x100, 0x20, 0x80, 0x28, 0x108, 0xe0, 0x14, 0x40, random,
                ],
            );
            put16(c, BLOB + RQ_FLAGS, wanted);
            put8(c, BLOB + RQ_B3, pick(r, &[0, 1, 1, 2]));
            let idx = pick(r, &[0xffff_ffff, 0, 0, 1, 2, 3, 4, 5, 6]);
            put32(c, BLOB + 0x100, idx);
            args(c, &[BLOB + 0x100, BLOB]);
        });
    }

    /// The serial byte anywhere (0xff wraps past 0 to 1); zero to five voices, in use (1, 0xff) or
    /// not, carrying the next serials or others (the retry loop runs several times).
    #[test]
    fn next_handle_serial_boundary() {
        store_v0!(t, a_next_handle_serial);
        run(t, 0x003b_b0c8, 600, &|c, r, _| {
            let serial = pick_rnd(r, &[0, 1, 2, 0xfd, 0xfe, 0xff]) & 0xff;
            put8(c, HANDLE_SERIAL, serial);
            put32(c, STATE + ST_CHANNELS, CHANS);
            let count = pick(r, &[0, 1, 2, 3, 5]);
            put16(c, STATE + ST_CHANNEL_COUNT, count);
            for k in 0..5 {
                let ch = CHANS + k * CH_SIZE;
                put8(c, ch + CH_ALLOCATED, pick(r, &[0, 1, 1, 0xff]));
                let next = serial.wrapping_add(1 + r.next_u32() % 4) & 0xff;
                put8(c, ch + CH_SERIAL, pick_rnd(r, &[next, next, 1, 0]));
            }
        });
    }

    // --- Play, fade, sends. -----------------------------------------------------------------------

    /// A bank that does not validate (answers -1, -8), valid banks 0..3 with 0..4 patches against
    /// patch indexes from -1 to 5 (in range or not). The validation, the patch lookup and the
    /// playing are faked: they all answer one value, which comes back as the handle.
    #[test]
    fn play_boundary() {
        store_v0!(t, a_play);
        run(t, 0x003b_6820, 600, &|c, r, _| {
            arm(c);
            arm2(c);
            put32(
                c,
                ANSWER,
                pick(r, &[0, 7, 0x1234, 0xffff_ffff, 0xffff_fff8]),
            );
            put32(c, BANKS, BLOB);
            for k in 0..4 {
                let bank = BLOB + 0x100 + 0x40 * k;
                put32(c, BLOB + 16 * k, bank);
                put16(c, bank + 6, r.next_u32() % 5);
            }
            let patch = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 5]);
            args(c, &[r.next_u32() % 4, patch, r.next_u32()]);
        });
    }

    /// The handle's first channel negative (the error comes back) or not; no channel after it,
    /// one to five; frames from -3 to 1000 (below 1 counts as 1), volumes at the edges; negative
    /// steps and exact divisions. `SND_NextHandleChannel` walks a script of indices.
    #[test]
    fn fade_volume_boundary() {
        store_v0!(t, a_fade_volume);
        run(t, 0x003b_8530, 600, &|c, r, _| {
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put32(c, ANSWER, pick(r, &[0xffff_ffff, 0xffff_fff7, 0, 1, 2, 3]));
            put32(c, NEXT_K, pick(r, &[0, 1, 2, 3, 5]));
            for i in 0..8 {
                put32(c, NEXT_IDX + 4 * i, r.next_u32() % 4);
            }
            for k in 0..4 {
                let ch = CHANS + k * CH_SIZE;
                let v = pick_rnd(r, &[0, 0x7fff_0000, 0x8000_0000, 0x1234_0000]);
                put32(c, ch + CH_SWEEP, v);
                put32(c, ch + CH_SWEEP_STEP, r.next_u32());
                put32(c, ch + CH_SWEEP_TARGET, r.next_u32());
            }
            let frames = pick(r, &[0xffff_fffd, 0, 1, 2, 5, 60, 1000]);
            let volume = pick_rnd(r, &[0, 1, 0x7fff, 0x8000, 0xffff]);
            args(c, &[r.next_u32(), frames, volume]);
        });
    }

    /// Slots 0..3 of channels 0..3 with every effect kind (8, 4, 0x100, none, mixed bits);
    /// signed send bytes of both signs (the products run past 16 bits); the real
    /// `SND_GetFxParams` runs over effect records of random bytes.
    #[test]
    fn channel_calc_send_boundary() {
        run(a_channel_calc_send, 0x003b_a740, 600, &|c, r, seed| {
            fill32(c, r, FX_RECORD_4, 0x20);
            put32(c, STATE + ST_CHANNELS, CHANS);
            let channel = seed % 4;
            let ch = CHANS + channel * CH_SIZE;
            put16(c, ch + CH_FLAGS, pick(r, &[8, 4, 0x100, 0, 0x10c, 0x108]));
            for k in 0..8 {
                put8(c, ch + 0x60 + k, pick_rnd(r, &[0, 1, 0x7f, 0x80, 0xff]));
            }
            args(c, &[r.next_u32() % 4, channel]);
        });
    }

    /// SPU channels (the mask bit set and cleared, in output mode 2 the twin voice too, both ways
    /// of the switch), IOP channels (the send byte: float levels both signs) and EE channels
    /// (`SND_EeVoiceSetAuxSend` faked: the float argument is compared); no voices to four;
    /// sends 0..3.
    #[test]
    fn channel_apply_send_boundary() {
        store_v0!(t, a_channel_apply_send);
        run(t, 0x003c_27e0, 900, &|c, r, seed| {
            arm(c);
            arm2(c);
            let channel = seed % 4;
            let flags = pick(r, &[8, 0x108, 0x100, 0, 0x40, 0x108]);
            let ch = chan_setup(c, r, channel, flags);
            fill32(c, r, PARAMS, 4);
            for k in 0..4 {
                let random = r.next_u32() & 0xffff;
                let level = pick(r, &[0, 1, 0x7fff, 0x8000, 0xfffb, 100, random]);
                put16(c, ch + CH_SEND + 2 * k, level);
            }
            let volume = rf(r);
            put32(c, ch + CH_VOLUME, volume);
            args(c, &[channel, r.next_u32() % 4]);
        });
    }

    /// SPU channels (the effect mask bits, both ways, the twin in output mode 2) and the others
    /// (`SND_ChannelApplyVolume` faked); no voices to four.
    #[test]
    fn channel_apply_fx_enable_boundary() {
        run(
            a_channel_apply_fx_enable,
            0x003c_2ec8,
            600,
            &|c, r, seed| {
                arm(c);
                arm2(c);
                let channel = seed % 4;
                let flags = pick(r, &[8, 0x108, 0x100, 0, 0x40]);
                let ch = chan_setup(c, r, channel, flags);
                fill32(c, r, PARAMS, 6);
                put8(c, ch + CH_FX_ENABLE, pick(r, &[0, 1, 0x80, 0xff]));
                args(c, &[channel]);
            },
        );
    }

    // --- Voices. ----------------------------------------------------------------------------------

    /// SPU channels (the key word cleared, the twin in output mode 2), IOP channels (the block
    /// word) and EE channels (`SND_EeVoiceStop` faked), each voice released
    /// (`SND_ChannelRelease` faked); no voices to four.
    #[test]
    fn channel_stop_voices_boundary() {
        store_v0!(t, a_channel_stop_voices);
        run(t, 0x003c_2440, 900, &|c, r, seed| {
            arm(c);
            arm2(c);
            let channel = seed % 4;
            let flags = pick(r, &[8, 0x108, 0x100, 0, 0x40, 0x140]);
            chan_setup(c, r, channel, flags);
            fill32(c, r, PARAMS, 0x80);
            args(c, &[channel]);
        });
    }

    /// SPU, IOP and EE channels (the flag combinations, output modes 0..2, no voices to four);
    /// the start descriptor's offsets, loops, stretches, codec, priority and base pointer
    /// random. All the apply functions and the EE voice start and activate are faked; the
    /// stack arguments of `SND_EeVoiceStart` are in the stack window the oracle does not
    /// compare (its register arguments and the calls are).
    #[test]
    fn channel_start_voices_boundary() {
        store_v0!(t, a_channel_start_voices);
        run(t, 0x003c_3ee0, 1200, &|c, r, seed| {
            arm(c);
            arm2(c);
            let channel = seed % 4;
            let flags = pick(r, &[8, 0x108, 0x100, 0x140, 0, 0x40, 0x10, 0, 0]);
            chan_setup(c, r, channel, flags);
            fill32(c, r, PARAMS, 0x100);
            fill32(c, r, BLOB, 0x2c);
            put32(c, BLOB + D_BASE_PTR, BLOB + 0x400);
            let base = r.next_u32();
            put32(c, BLOB + 0x400, base);
            args(
                c,
                &[
                    BLOB,
                    r.next_u32(),
                    channel,
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                ],
            );
        });
    }

    // --- List n5-snd-3. ----------------------------------------------------------------------------

    /// Words and tables of the fakes below (gated like the others: the gate is `GATE`).
    const RR_ANS: u32 = DATA + 0x5100;
    const RND_ANS: u32 = DATA + 0x5104;
    const MIDI_ANS: u32 = DATA + 0x5108;
    const START_ANS: u32 = DATA + 0x510c;
    const HANDLE_ANS: u32 = DATA + 0x5110;
    const RANGE_LO: u32 = DATA + 0x5114;
    const RANGE_HI: u32 = DATA + 0x5118;
    const GROUPS_N: u32 = DATA + 0x511c;
    const GROUPS: u32 = DATA + 0x5120;
    const ALLOC_N: u32 = DATA + 0x5130;
    const ALLOCS: u32 = DATA + 0x5134;
    const PPV_N: u32 = DATA + 0x5144;
    const PPV: u32 = DATA + 0x5148;
    const PARSE_N: u32 = DATA + 0x5158;
    const PARSE_K: u32 = DATA + 0x515c;
    const DONE_N: u32 = DATA + 0x5160;
    const DONE_BITS: u32 = DATA + 0x5164;
    const WAIT_N: u32 = DATA + 0x5168;
    const IOP_ANS: u32 = DATA + 0x516c;
    const GETCFG_ANS: u32 = DATA + 0x5170;
    const DEFCFG_ANS: u32 = DATA + 0x5174;
    const SLOT_ANS: u32 = DATA + 0x5178;
    const UPLOAD_ANS: u32 = DATA + 0x517c;
    const IOPMEM_ANS: u32 = DATA + 0x5180;
    const SPUMEM_ANS: u32 = DATA + 0x5184;
    /// Four timbre headers (0xd0 bytes each) `SND_ParsePatch` is faked to write.
    const PP_REC: u32 = DATA + 0x5400;

    /// A gated fake answering the word at `$word`.
    macro_rules! fake_word {
        ($name:ident, $gen:path, $word:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32($word));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee!(fake_set_ts, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_set_dist, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_set_lp, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_set_hp, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_synctask_add,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_real_addexit,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_calc_send,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_next_serial,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_fire_events,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_random_seed,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_mutex_init,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_mutex_delete,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_lock, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_unlock, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_iop_shutdown,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_init_pan, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_apply_config,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_relocate, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_set_config,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_word!(
        fake_random_range,
        ssx3_game_base::difftest::fakes::deleted_body,
        RR_ANS
    );
    fake_word!(
        fake_random,
        ssx3_game_base::difftest::fakes::deleted_body,
        RND_ANS
    );
    fake_word!(
        fake_midi,
        ssx3_game_base::difftest::fakes::deleted_body,
        MIDI_ANS
    );
    fake_word!(
        fake_start_voices,
        ssx3_game_base::difftest::fakes::deleted_body,
        START_ANS
    );
    fake_word!(
        fake_iop_init,
        ssx3_game_base::difftest::fakes::deleted_body,
        IOP_ANS
    );
    fake_word!(
        fake_get_config,
        ssx3_game_base::difftest::fakes::deleted_body,
        GETCFG_ANS
    );
    fake_word!(
        fake_default_cfg,
        ssx3_game_base::difftest::fakes::deleted_body,
        DEFCFG_ANS
    );
    fake_word!(
        fake_find_slot,
        ssx3_game_base::difftest::fakes::deleted_body,
        SLOT_ANS
    );
    fake_word!(
        fake_upload,
        ssx3_game_base::difftest::fakes::deleted_body,
        UPLOAD_ANS
    );

    /// `SND_NextVoiceGroup(cursor, patch)`: the first `GROUPS_N` calls answer the next word of
    /// `GROUPS` and step the cursor, then 0.
    fn fake_next_group(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let cursor = c.g[A0][0] as u32;
        let i = c.bus.read32(cursor);
        if i < c.bus.read32(GROUPS_N) {
            c.bus.write32(cursor, i + 1);
            c.g[V0][0] = sx(c.bus.read32(GROUPS + 4 * (i % 4)));
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_GetGroupVoiceRange(group, lo, hi)`: stores the two scripted words.
    fn fake_range(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (lo, hi) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let (a, b) = (c.bus.read32(RANGE_LO), c.bus.read32(RANGE_HI));
        c.bus.write32(lo, a);
        c.bus.write32(hi, b);
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_AllocVoices(..., handle, ...)`: answers the next word of `ALLOCS`; when it is not
    /// negative the handle word is stored.
    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(ALLOC_N);
        c.bus.write32(ALLOC_N, n + 1);
        let v = c.bus.read32(ALLOCS + 4 * (n % 4));
        if (v as i32) >= 0 {
            let out = c.g[A2][0] as u32;
            let h = c.bus.read32(HANDLE_ANS);
            c.bus.write32(out, h);
        }
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_ParsePatch(cursor, rec)`: copies timbre `n` (at most 3) of `PP_REC` to `rec`, answers
    /// 1 while there are more than `PARSE_K` timbres.
    fn fake_parse_patch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(PARSE_N);
        c.bus.write32(PARSE_N, n + 1);
        let rec = c.g[A1][0] as u32;
        let from = PP_REC + 0xd0 * n.min(3);
        for k in 0..0xd0 {
            let b = c.bus.read8(from + k);
            c.bus.write8(rec + k, b);
        }
        c.g[V0][0] = (n + 1 < c.bus.read32(PARSE_K)) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_PlayPatchVoices(...)`: answers the next word of `PPV`.
    fn fake_ppv(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(PPV_N);
        c.bus.write32(PPV_N, n + 1);
        c.g[V0][0] = sx(c.bus.read32(PPV + 4 * (n % 4)));
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_IsHandleDone(handle)`: bit `n` of `DONE_BITS`.
    fn fake_done(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(DONE_N);
        c.bus.write32(DONE_N, n + 1);
        c.g[V0][0] = ((c.bus.read32(DONE_BITS) >> (n % 32)) & 1) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_IopUploadWait(handle)`: not done twice, then done, over and over.
    fn fake_wait(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(WAIT_N);
        c.bus.write32(WAIT_N, n + 1);
        c.g[V0][0] = (n % 3 == 2) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SpuMemAlloc(kind, size)`: one scripted answer per kind.
    fn fake_spu_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let word = if c.g[A0][0] as u32 == 0x100 {
            IOPMEM_ANS
        } else {
            SPUMEM_ANS
        };
        c.g[V0][0] = sx(c.bus.read32(word));
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! slots3 {
        ($(($shard:ident, $slot:ident, $fake:ident)),* $(,)?) => {
            vec![$((
                ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                $fake as fn(&mut Cpu),)),*]
        };
    }

    /// The fakes of this list, hooked into their override slots (once per process) and gated
    /// on for this machine (the gate word of [`arm`]). Slots no other fake uses.
    fn arm3(c: &mut Cpu) {
        let slots: Vec<(u32, fn(&mut Cpu))> = slots3![
            (s14, OVERRIDE_003C8B40, fake_set_ts),
            (s14, OVERRIDE_003C8B80, fake_set_dist),
            (s14, OVERRIDE_003C8D00, fake_set_lp),
            (s14, OVERRIDE_003C8C30, fake_set_hp),
            (s14, OVERRIDE_003E57F8, fake_synctask_add),
            (s14, OVERRIDE_003E4A30, fake_real_addexit),
            (s13, OVERRIDE_003C6158, fake_next_group),
            (s13, OVERRIDE_003C0C18, fake_range),
            (s13, OVERRIDE_003BA0B0, fake_alloc),
            (s13, OVERRIDE_003C72A0, fake_random_range),
            (s13, OVERRIDE_003BC570, fake_midi),
            (s13, OVERRIDE_003BC5C8, fake_random),
            (s13, OVERRIDE_003C3EE0, fake_start_voices),
            (s13, OVERRIDE_003BA740, fake_calc_send),
            (s13, OVERRIDE_003BAAC0, fake_parse_patch),
            (s13, OVERRIDE_003BB140, fake_ppv),
            (s13, OVERRIDE_003B8AB8, fake_done),
            (s13, OVERRIDE_003BB0C8, fake_next_serial),
            (s13, OVERRIDE_003B5F98, fake_fire_events),
            (s13, OVERRIDE_003BC588, fake_random_seed),
            (s13, OVERRIDE_003C3300, fake_mutex_init),
            (s13, OVERRIDE_003C3358, fake_mutex_delete),
            (s13, OVERRIDE_003B58A0, fake_lock),
            (s13, OVERRIDE_003B58D8, fake_unlock),
            (s13, OVERRIDE_003C1B80, fake_iop_init),
            (s13, OVERRIDE_003C2268, fake_iop_shutdown),
            (s13, OVERRIDE_003BC0B0, fake_init_pan),
            (s13, OVERRIDE_003B4DD8, fake_get_config),
            (s13, OVERRIDE_003B4FC0, fake_set_config),
            (s13, OVERRIDE_003C0C90, fake_default_cfg),
            (s13, OVERRIDE_003C0E28, fake_apply_config),
            (s13, OVERRIDE_003C6500, fake_find_slot),
            (s13, OVERRIDE_003C4B70, fake_spu_alloc),
            (s13, OVERRIDE_003C42D8, fake_upload),
            (s13, OVERRIDE_003C42F8, fake_wait),
            (s13, OVERRIDE_003B6788, fake_relocate),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// Random bytes from `at`.
    fn fill8(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for k in 0..n {
            let v = r.next_u32();
            put8(c, at + k, v);
        }
    }

    // --- Random range, MIDI table, patch parameters. ------------------------------------------------

    /// Ranges at both clamps (below 0, 0, above 0x10000), small and large, with the real
    /// `SND_Random` over a random generator state.
    #[test]
    fn random_range_boundary() {
        store_v0!(t, a_random_range);
        run(t, 0x003c_72a0, 400, &|c, r, _| {
            fill32(c, r, RAND, 6);
            let range = pick_rnd(
                r,
                &[
                    0x8000_0000,
                    0xffff_fffb,
                    0xffff_ffff,
                    0,
                    1,
                    100,
                    0x7fff,
                    0x10000,
                    0x10001,
                    0x7fff_ffff,
                ],
            );
            args(c, &[range]);
        });
    }

    /// Levels in and out of the 128-entry table (negative, past the end) over random table words.
    #[test]
    fn midi_to_volume_boundary() {
        store_v0!(t, a_midi_to_volume);
        run(t, 0x003b_c570, 300, &|c, r, _| {
            fill32(c, r, k::MIDI_TABLE, 0x40);
            let midi = pick_rnd(r, &[0, 1, 5, 0x7f, 0x80, 0xffff_ffff, 0xffff_ff00, 0x1000]);
            args(c, &[midi]);
        });
    }

    /// An EE channel (flag 4) of zero to four voices, other kinds (8, 0x100, 0x40, none); the
    /// four EE voice setters are faked.
    fn filter_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        arm(c);
        arm2(c);
        arm3(c);
        let channel = seed % 4;
        let flags = pick(r, &[4, 0x14, 0x104, 0x1c, 4, 0, 8, 0x100, 0x40]);
        chan_setup(c, r, channel, flags);
        put16(
            c,
            STATE + ST_EE_RATE,
            pick_rnd(r, &[0, 22050, 48000, 1, 0xffff]),
        );
        channel
    }

    #[test]
    fn channel_apply_time_stretch_boundary() {
        store_v0!(t, a_channel_apply_time_stretch);
        run(t, 0x003c_3010, 500, &|c, r, seed| {
            let channel = filter_fixture(c, r, seed);
            args(c, &[channel, r.next_u32()]);
        });
    }

    /// The cutoff over rates 0 (the FPU's division by zero), 1, 22050, 48000 and 0xffff.
    #[test]
    fn channel_apply_lowpass_boundary() {
        run(a_channel_apply_lowpass, 0x003c_3178, 600, &|c, r, seed| {
            let channel = filter_fixture(c, r, seed);
            let cutoff = pick_rnd(r, &[0, 1, 0xffff_ffff, 1000, 20000, 0x8000_0000]);
            args(c, &[channel, cutoff]);
        });
    }

    #[test]
    fn channel_apply_distortion_boundary() {
        run(
            a_channel_apply_distortion,
            0x003c_30c8,
            500,
            &|c, r, seed| {
                let channel = filter_fixture(c, r, seed);
                args(c, &[channel, r.next_u32()]);
            },
        );
    }

    #[test]
    fn channel_apply_highpass_boundary() {
        run(a_channel_apply_highpass, 0x003c_3250, 500, &|c, r, seed| {
            let channel = filter_fixture(c, r, seed);
            args(c, &[channel, r.next_u32()]);
        });
    }

    /// The block over random bytes (every byte that is reset is compared).
    #[test]
    fn init_patch_params_boundary() {
        store_v0!(t, a_init_patch_params);
        run(t, 0x003c_7218, 100, &|c, r, _| {
            fill32(c, r, BLOB, 0x50);
            args(c, &[BLOB]);
        });
    }

    /// Any slot and voice bases (`SND_ChannelRelease` faked: its argument is compared).
    #[test]
    fn iop_release_channel_callback_boundary() {
        run(
            a_iop_release_channel_callback,
            0x003c_0be8,
            300,
            &|c, r, _| {
                arm(c);
                put8(c, STATE + ST_COUNT_A, r.next_u32());
                put8(c, STATE + ST_COUNT_B, r.next_u32());
                args(c, &[r.next_u32()]);
            },
        );
    }

    // --- Stream voices, voice search and allocation. -----------------------------------------------

    /// EE channels (flag 4; flag 8 set: done; neither: skipped) of zero to four voices over
    /// random descriptors; the EE voice start and activate and all the apply functions are faked
    /// (the stack arguments of `SND_EeVoiceStart` are in the stack window the oracle does not
    /// compare).
    #[test]
    fn channel_start_stream_voices_boundary() {
        store_v0!(t, a_channel_start_stream_voices);
        run(t, 0x003c_e1b0, 900, &|c, r, seed| {
            arm(c);
            arm2(c);
            arm3(c);
            let channel = seed % 4;
            let flags = pick(r, &[4, 4, 0x14, 0xc, 0, 0x104, 4, 0x40]);
            chan_setup(c, r, channel, flags);
            fill32(c, r, BLOB, 0x20);
            fill32(c, r, BLOB + 0x400, 4);
            args(
                c,
                &[
                    r.next_u32(),
                    channel,
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    BLOB + 0x400,
                    BLOB,
                ],
            );
        });
    }

    /// Counts below 1 (none), 1 to 8; priorities of both signs and ties (the first wins).
    #[test]
    fn channel_find_max_voice_boundary() {
        store_v0!(t, a_channel_find_max_voice);
        run(t, 0x003c_6580, 600, &|c, r, seed| {
            put32(c, STATE + ST_CHANNELS, CHANS);
            fill32(c, r, CHANS, 0x118);
            let channel = seed % 4;
            let ch = CHANS + channel * CH_SIZE;
            for i in 0..8 {
                let p = pick_rnd(r, &[0, 5, 5, 0x7fff, 0x8000, 0xffff, 1]);
                put16(c, ch + CH_VOICES + 2 * i, p);
            }
            let count = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 5, 8]);
            args(c, &[channel, count]);
        });
    }

    /// One to four voices wanted (and none, and -1) in ranges of zero to eight voices from -1
    /// or 0; free voices (oldest first, reserved ones passed over), then stolen ones below the
    /// priority or at it (the steal flag), priorities above 100 never stolen, handles of busy
    /// voices and their masters stopped (`SND_Stop` faked), the serial near its wrap. The real
    /// `SND_IsVoiceReserved` runs over the selection table.
    #[test]
    fn alloc_voices_boundary() {
        store_v0!(t, a_alloc_voices);
        run(t, 0x003b_a0b0, 1500, &|c, r, _| {
            arm(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            fill32(c, r, CHANS, 0x118);
            put8(c, STATE + k::S_STEAL_EQUAL, pick(r, &[0, 1]));
            put32(c, STATE + ST_TICKS, r.next_u32());
            put32(
                c,
                k::SERIAL,
                pick_rnd(r, &[0, 0x100, 0x7fff_fe00, 0x7fff_ff00, 0xffff_ff00]),
            );
            for v in 0..8 {
                let ch = CHANS + v * CH_SIZE;
                put8(c, ch + CH_ALLOCATED, pick(r, &[0, 0, 1, 0xff]));
                put8(
                    c,
                    ch + k::CH_PRIORITY,
                    pick_rnd(r, &[0, 10, 50, 100, 101, 200, 255]),
                );
                let tick = pick_rnd(r, &[0, 1, 5, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff]);
                put32(c, ch + k::CH_TICK, tick);
                put32(
                    c,
                    ch + k::CH_HANDLE,
                    pick(r, &[0xffff_ffff, 0x1234_0000, 5]),
                );
                put16(c, ch + k::CH_MASTER, r.next_u32() % 8);
            }
            for i in 0..4 {
                put16(c, k::SELECTED + 2 * i, r.next_u32() % 8);
            }
            let n = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4]);
            let tag = pick(r, &[0xffff_fffd, 0, 1, 20, 50, 100, 101, 200]);
            let lo = pick(r, &[0, 0, 1, 2, 0xffff_ffff]);
            let hi = pick(r, &[0, 1, 3, 5, 6, 8]);
            args(c, &[n, tag, BLOB, lo, hi]);
        });
    }

    // --- Patch parsing and playing. -----------------------------------------------------------------

    /// Streams of zero to fourteen tags (values of one to four bytes and none, table tags,
    /// user data blocks, platform tags, the six time-stretch blocks with short and long lengths,
    /// the channel count, ids nothing handles, markers 0xfd, padding) ending at 0xff or the 0xfe
    /// marker; speakers 1, 2, 6; one to six channels (and none, and a negative count). The real
    /// `memset`, `SND_ParseNextTag` and `SND_ReadBigEndian` run.
    #[test]
    fn parse_patch_boundary() {
        const PATCH: u32 = BLOB + 0x1000;
        const STREAM: u32 = BLOB + 0x100;
        store_v0!(t, a_parse_patch);
        run(t, 0x003b_aac0, 1200, &|c, r, _| {
            put32(c, BLOB, STREAM);
            fill32(c, r, PATCH, 0x80);
            put8(c, STATE + ST_SPEAKERS, pick(r, &[1, 2, 2, 6]));
            fill32(c, r, STATE + ST_LAYOUT_TABLE, 0x20);
            let mut p = STREAM;
            for _ in 0..pick(r, &[0, 1, 4, 8, 14]) {
                if r.next_u32() % 9 == 0 {
                    put8(c, p, 0xfc);
                    p += 1;
                }
                let n = r.next_u32() as u8;
                let data = [n, n ^ 0x5a, 1, 7];
                p = match r.next_u32() % 9 {
                    0 => {
                        let id = pick(
                            r,
                            &[
                                1, 2, 3, 4, 6, 7, 8, 9, 10, 12, 13, 14, 15, 16, 17, 19, 26, 28, 30,
                                31, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42,
                            ],
                        );
                        emit_tag(c, p, id, &data[..n as usize % 5], false)
                    }
                    1 => {
                        let id = pick(r, &[18, 23, 25, 29, 32]);
                        emit_tag(c, p, id, &data[..1 + n as usize % 3], false)
                    }
                    2 => {
                        let len = pick(r, &[0, 1, 4, 9]) as usize;
                        let blob: Vec<u8> = (0..len).map(|k| n ^ k as u8).collect();
                        emit_tag(c, p, 0x14, &blob, false)
                    }
                    3 => {
                        let id = pick(
                            r,
                            &[
                                0x80, 0x84, 0x85, 0x88, 0x89, 0x94, 0x95, 0x8a, 0x8c, 0xa2, 0xa3,
                                0x9c, 0x9d, 0x9e, 0x9f, 0xa6, 0xa7, 0x90, 0x91,
                            ],
                        );
                        emit_tag(c, p, id, &data[..1 + n as usize % 4], false)
                    }
                    4 => {
                        let id = pick(r, &[0x98, 0x99, 0x9a, 0x9b, 0xa4, 0xa5]);
                        let len = pick(r, &[0, 1, 3, 8]) as usize;
                        let blob: Vec<u8> = (0..len).map(|k| n.wrapping_add(k as u8)).collect();
                        emit_tag(c, p, id, &blob, r.next_u32() % 4 == 0)
                    }
                    5 => {
                        let id = pick(r, &[0x2b, 0x40, 0x7f, 0xae, 0xc0, 0xe0]);
                        emit_tag(c, p, id, &data[..1 + n as usize % 3], false)
                    }
                    6 => {
                        put8(c, p, 0xfd);
                        p + 1
                    }
                    _ => {
                        let channels = pick(r, &[1, 2, 3, 4, 6, 0, 5, 0x80, 0xff]);
                        emit_tag(c, p, 0x82, &[channels as u8], false)
                    }
                };
            }
            put8(c, p, pick(r, &[0xff, 0xfe]));
            fill8(c, r, p + 1, 8);
            args(c, &[BLOB, PATCH]);
        });
    }

    /// Zero to three voice groups (render modes 8, 0x100, 4, 0x10c; no group returns the -9),
    /// each with an allocation answer in or out of range (negative: the next group) and
    /// channels of none to four voices (and a negative count). The pan, detune and volume
    /// spreads (zero or not), the clamps (the scripted spread answers push the pan and volume
    /// past 127 and below 0), envelopes with negative and zero durations (the division by
    /// zero), the LFO phases (a zero divisor), the shared detune, and a start that answers
    /// below zero (the voices are released, the result -9) or not.
    #[test]
    fn play_patch_voices_boundary() {
        const HDR: u32 = BLOB + 0x400;
        const NOTE: u32 = BLOB + 0x200;
        const ENVELOPE: u32 = BLOB + 0x800;
        store_v0!(t, a_play_patch_voices);
        run(t, 0x003b_b140, 1500, &|c, r, _| {
            arm(c);
            arm2(c);
            arm3(c);
            put32(c, STATE + ST_CHANNELS, CHANS);
            fill32(c, r, CHANS, 0x118);
            fill32(c, r, HDR, 0x40);
            fill32(c, r, NOTE, 8);
            fill32(c, r, ENVELOPE, 4);
            let ticks = pick_rnd(r, &[0, 1, 100, 0xffff_ffff, 0x8000_0000]);
            put32(c, ENVELOPE, ticks);
            put32(c, HDR + k::H_ENVELOPE, ENVELOPE);
            put8(c, HDR + k::H_NUMCHAN, pick(r, &[1, 1, 2, 3, 4, 0, 0xff]));
            put8(c, HDR + k::H_RAND_PAN, pick(r, &[0, 1, 0x7f, 0xff]));
            put8(c, HDR + k::H_RAND_VOL, pick(r, &[0, 1, 0x7f, 0xff]));
            put8(c, HDR + k::H_LFO_VOL_RAND, pick(r, &[0, 1, 5, 0x80, 0xff]));
            put8(c, HDR + k::H_LFO_PITCH_RAND, pick(r, &[0, 1, 7, 0xff]));
            put8(c, HDR + k::H_LFO_PITCH_LEN, pick(r, &[0, 1, 3, 0xff]));
            put16(c, HDR + k::H_RAND_DETUNE, pick(r, &[0, 5, 0xfff9, 0x7fff]));
            put32(
                c,
                RR_ANS,
                pick_rnd(r, &[0, 3, 0xffff_ff9c, 100, 0x7f, 0xffff_ff80]),
            );
            put32(c, RND_ANS, r.next_u32());
            put32(c, MIDI_ANS, r.next_u32() & 0xffff);
            put32(c, START_ANS, pick(r, &[0, 0xffff_ffff, 5, 0xffff_fff7]));
            put32(c, GROUPS_N, pick(r, &[0, 1, 2, 3, 3]));
            for i in 0..4 {
                put32(c, GROUPS + 4 * i, pick(r, &[8, 0x100, 4, 0x10c]));
                put32(c, ALLOCS + 4 * i, pick(r, &[0, 1, 2, 3, 0xffff_ffff, 5]));
            }
            put32(c, ALLOC_N, 0);
            put32(c, PPV_N, 0);
            put32(c, HANDLE_ANS, pick_rnd(r, &[0x100, 0x1234, 7]));
            put32(c, RANGE_LO, r.next_u32() % 4);
            put32(c, RANGE_HI, 4 + r.next_u32() % 4);
            let key = pick_rnd(r, &[0, 0x3c, 0x7f, 0xffff_fff0, 0x40]);
            let velocity = pick_rnd(r, &[0, 0x7f, 1, 0x40, 0xffff_ffff, 0x7fff_ffff]);
            let detune = pick_rnd(r, &[0, 0, 5, 0xffff_ff00, 0x1_0000]);
            args(
                c,
                &[
                    r.next_u32() & 0xffff,
                    r.next_u32() & 0xff,
                    BLOB,
                    NOTE,
                    HDR,
                    key,
                    velocity,
                    detune,
                ],
            );
        });
    }

    /// No patch (-8), no sample base (defaults to the patch), one to four timbres (the master
    /// detune drawn once, zero or not) whose ranges hold the note or not (signed bytes), the
    /// playing answering below zero (everything started is stopped) or with handles, handles
    /// done or still playing (none: the last handle comes back; one: no patch key; several:
    /// the fresh serial and the master mark), channel lookups that fail (-1).
    #[test]
    fn play_patch_boundary() {
        const NOTE: u32 = BLOB + 0x200;
        store_v0!(t, a_play_patch);
        run(t, 0x003b_b588, 1800, &|c, r, _| {
            arm(c);
            arm2(c);
            arm3(c);
            put32(c, ANSWER, pick(r, &[0xffff_ffff, 0, 1, 2, 3]));
            put32(c, STATE + ST_CHANNELS, CHANS);
            fill32(c, r, CHANS, 0x118);
            put32(c, PARSE_N, 0);
            put32(c, PARSE_K, pick(r, &[1, 2, 3, 4]));
            for layer in 0..4 {
                let rec = PP_REC + layer * 0xd0;
                fill32(c, r, rec, 0x34);
                put16(c, rec + k::H_MASTER_RAND_DETUNE, pick(r, &[0, 5, 0xfff9]));
                put8(c, rec + k::H_VEL_MIN, pick(r, &[0, 0x20, 0x80, 0x7f]));
                put8(c, rec + k::H_VEL_MAX, pick(r, &[0x7f, 0x10, 0xff, 0x40]));
                put8(c, rec + k::H_KEY_MIN, pick(r, &[0, 0x40, 0x80, 0x10]));
                put8(c, rec + k::H_KEY_MAX, pick(r, &[0x7f, 0x30, 0xff, 0x60]));
            }
            put32(c, PPV_N, 0);
            for i in 0..4 {
                put32(
                    c,
                    PPV + 4 * i,
                    pick(r, &[0, 0x100, 0x101, 0xffff_ffff, 0x102, 0x103]),
                );
            }
            put32(c, DONE_N, 0);
            put32(c, DONE_BITS, r.next_u32());
            put32(c, RR_ANS, pick_rnd(r, &[0, 3, 0xffff_ff9c, 100]));
            fill32(c, r, NOTE, 8);
            put8(
                c,
                NOTE + k::N_KEY,
                pick_rnd(r, &[0x10, 0x35, 0x50, 0xfb, 0x7f]),
            );
            put8(
                c,
                NOTE + k::N_VELOCITY,
                pick_rnd(r, &[0x10, 0x35, 0x50, 0xfb, 0x7f]),
            );
            let patch = pick(r, &[0, BLOB + 0x300, BLOB + 0x300, BLOB + 0x300]);
            let base = pick(r, &[0, BLOB + 0x600]);
            args(
                c,
                &[
                    base,
                    patch,
                    r.next_u32() & 0xffff,
                    r.next_u32() & 0xff,
                    NOTE,
                ],
            );
        });
    }

    // --- Configuration, start up, callbacks, banks. -------------------------------------------------

    /// The capabilities cached or not (the first call: defaults, the saved copy), the output
    /// buffer aligned or not (offsets 0, 1, 3, 4, 8) over random state words.
    #[test]
    fn get_config_boundary() {
        // The value form, stored by its caller.
        fn stored_value(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let out = arg(c, 0);
            if let Ok(config) = config_value(c) {
                for (at, byte) in (out..).zip(config) {
                    c.sb(at, byte.into());
                }
                c.g[V0][0] = c.lw(k::CAPS);
                c.g[RA][0] = ra;
                c.pc = ra as u32;
            }
        }
        store_v0!(t, a_get_config);
        store_v0!(value, stored_value);
        let fixture = |c: &mut Cpu, r: &mut Rng, _: u32| {
            arm3(c);
            fill32(c, r, STATE, 0x80);
            put32(c, k::CAPS_SEEN, pick(r, &[0, 1]));
            put32(c, k::CAPS, r.next_u32());
            put32(c, DEFCFG_ANS, r.next_u32());
            fill32(c, r, BLOB + 0x100, 0x40);
            // Word-aligned: the tail word is a plain `lw`/`sw` (an address error on the PS2 otherwise).
            let out = BLOB + 0x100 + pick(r, &[0, 0, 4, 8, 12]);
            args(c, &[out]);
        };
        run(t, 0x003b_4dd8, 600, &fixture);
        run(value, 0x003b_4dd8, 600, &fixture);
    }

    /// The configuration at aligned and unaligned addresses over random words
    /// (`SND_ApplyConfig` faked).
    #[test]
    fn set_config_boundary() {
        store_v0!(t, a_set_config);
        run(t, 0x003b_4fc0, 500, &|c, r, _| {
            arm3(c);
            fill32(c, r, STATE, 0x80);
            fill32(c, r, BLOB + 0x100, 0x40);
            // Word-aligned: the tail word is a plain `lw`/`sw` (an address error on the PS2 otherwise).
            let cfg = BLOB + 0x100 + pick(r, &[0, 0, 4, 8, 12]);
            args(c, &[cfg]);
        });
    }

    /// Already installed (1, -1: returns at once), the default configuration loaded (the
    /// configuration read answering 0, a positive value, below zero: returned), channels
    /// configured already, the IOP start up failing (the shutdown and the mutex deletion) or
    /// not, speakers 2 and others; the heap clear and set up run for real.
    #[test]
    fn init_boundary() {
        store_v0!(t, a_init);
        run(t, 0x003b_5158, 900, &|c, r, _| {
            arm(c);
            arm2(c);
            arm3(c);
            fill32(c, r, STATE, 0x100);
            put8(c, STATE + ST_INSTALLED, pick(r, &[0, 0, 0, 1, 0xff]));
            put16(c, STATE + ST_CHANNEL_COUNT, pick(r, &[0, 0, 5, 0x40]));
            put8(c, STATE + ST_SPEAKERS, pick(r, &[1, 2, 2, 6]));
            put32(c, GETCFG_ANS, pick(r, &[0, 5, 0xffff_fffd]));
            put32(c, ANSWER, pick(r, &[0x0070_0000, 0x0071_0000]));
            put32(c, IOP_ANS, pick(r, &[0, 0, 3, 0xffff_fff9]));
            args(c, &[BLOB + 0x2000, 0x400]);
        });
    }

    /// The task registered or not (words 0, 1, 0xff).
    #[test]
    fn start_timer_service_boundary() {
        store_v0!(t, a_start_timer_service);
        run(t, 0x003b_5478, 200, &|c, r, _| {
            arm3(c);
            put32(c, k::SYSTASK_ADDED, pick(r, &[0, 1, 0xff]));
        });
    }

    /// Installed (1, -1) or not; counts 0 to 8 and below zero (0xff, 0x80); the callback
    /// first, in the middle, last or absent (the entries repeat: only the first is removed).
    #[test]
    fn remove_tick_callback_boundary() {
        run(a_remove_tick_callback, 0x003b_5948, 700, &|c, r, _| {
            arm3(c);
            put8(c, STATE + ST_INSTALLED, pick(r, &[0, 1, 1, 1, 0xff]));
            put8(
                c,
                STATE + ST_TICK_CBS,
                pick(r, &[0, 1, 2, 3, 5, 8, 0xff, 0x80]),
            );
            for i in 0..9 {
                put32(c, STATE + ST_TICK_CB_TABLE + 4 * i, pick(r, &[1, 2, 3, 4]));
            }
            args(c, &[pick(r, &[1, 2, 3, 4, 7])]);
        });
    }

    /// Banks with neither part (8), IOP only, SPU only, both (7), sizes of 5 bytes, exactly one
    /// piece, one past it and three pieces; zero to three patches with and without offsets;
    /// the allocation failing for either part (-6); the upload polled until it is done (the
    /// wait fake answers every third call).
    #[test]
    fn bank_add_boundary() {
        const HDR: u32 = BLOB + 0x400;
        const ENT: u32 = BLOB + 0x2000;
        store_v0!(t, a_bank_add);
        run(t, 0x003b_6098, 1200, &|c, r, _| {
            arm3(c);
            put32(c, STATE + k::S_BANKS, ENT);
            put32(c, SLOT_ANS, r.next_u32() % 4);
            fill32(c, r, HDR, 0x20);
            let sizes = [0, 0, 5, 0x1000, 0x1001, 0x2500];
            put32(c, HDR + k::B_HDR_SIZE, pick(r, &[0x40, 0x100]));
            put32(c, HDR + k::B_SPU_SIZE, pick(r, &sizes));
            put32(c, HDR + k::B_IOP_SIZE, pick(r, &sizes));
            put16(c, HDR + k::B_NUM_PATCHES, pick(r, &[0, 1, 3]));
            for i in 0..3 {
                put32(c, HDR + k::B_PATCHES + 4 * i, pick(r, &[0, 0x40, 0x80]));
            }
            put32(c, IOPMEM_ANS, pick(r, &[0x30_0000, 0x30_0000, 0]));
            put32(c, SPUMEM_ANS, pick(r, &[0x40_0000, 0x40_0000, 0]));
            put32(c, UPLOAD_ANS, pick(r, &[5, 9]));
            put32(c, WAIT_N, r.next_u32() % 3);
            args(c, &[BLOB + 0x100, HDR]);
        });
    }

    // --- List n5-snd-4. ----------------------------------------------------------------------------

    /// Fixture words and tables of the fakes below (all gated by `GATE4`).
    const GATE4: u32 = DATA + 0x5198;
    const VAL_ANS: u32 = DATA + 0x5190;
    const GP_ANS: u32 = DATA + 0x5194;
    const SIZE_ANS: u32 = DATA + 0x519c;
    const PAN_N: u32 = DATA + 0x51a0;
    /// Four pairs of gain bits `SND_CalcPanGains` is faked to write.
    const PAN_OUT: u32 = DATA + 0x51a4;
    const STAT_N: u32 = DATA + 0x51c4;
    const STAT_K: u32 = DATA + 0x51c8;

    macro_rules! fake_callee4 {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE4) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANSWER));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! fake_word4 {
        ($name:ident, $gen:path, $word:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE4) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32($word));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    /// `sceSifDmaStat(id)`: pending (0) for the first `STAT_K` calls, then done (-1).
    macro_rules! fake_stat4 {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE4) != MAGIC {
                    return fall_back(c);
                }
                let n = c.bus.read32(STAT_N);
                c.bus.write32(STAT_N, n + 1);
                c.g[V0][0] = if n < c.bus.read32(STAT_K) {
                    0
                } else {
                    u64::MAX
                };
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // The two on slots of older fakes (`arm2`'s) answer from their own words; they are hooked after
    // those (`arm4` runs `arm2` first), so with `GATE4` on they win and with it off they defer.
    fake_word4!(
        fake_val4,
        ssx3_game_base::difftest::fakes::deleted_body,
        VAL_ANS
    );
    fake_word4!(
        fake_gp4,
        ssx3_game_base::difftest::fakes::deleted_body,
        GP_ANS
    );
    fake_word4!(
        fake_size4,
        ssx3_game_base::difftest::fakes::deleted_body,
        SIZE_ANS
    );
    fake_callee4!(
        fake_spu_free4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(
        fake_reloc_cb4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(
        fake_mixer_mode4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_set_out4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(
        fake_reverb_mode4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(
        fake_iop_effect4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_fx_load4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(
        fake_fx_disable4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_upload4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(fake_poll4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(
        fake_start_next4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_kick4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_stat4!(fake_stat_a4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_stat4!(fake_stat_b4, ssx3_game_base::difftest::fakes::deleted_body);

    /// `SND_CalcPanGains(out, a, b, pos)`: stores the next pair of `PAN_OUT` (by call index) at
    /// `out`.
    fn fake_pan_gains4(c: &mut Cpu) {
        if c.bus.read32(GATE4) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(PAN_N);
        c.bus.write32(PAN_N, n + 1);
        let out = c.g[A0][0] as u32;
        let at = PAN_OUT + 8 * (n % 4);
        let (x, y) = (c.bus.read32(at), c.bus.read32(at + 4));
        c.bus.write32(out, x);
        c.bus.write32(out + 4, y);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// The fakes of this list on top of the older ones (`arm`, `arm2`, `arm3` first, so the two
    /// shared slots end up chained under `GATE4`), gated on for this machine. Answers 0.
    fn arm4(c: &mut Cpu) {
        arm(c);
        arm2(c);
        arm3(c);
        let slots: Vec<(u32, fn(&mut Cpu))> = slots3![
            (s13, OVERRIDE_003B64D8, fake_val4),
            (s13, OVERRIDE_003C6540, fake_gp4),
            (s13, OVERRIDE_003B6528, fake_size4),
            (s13, OVERRIDE_003C4D78, fake_spu_free4),
            (s13, OVERRIDE_003C3EA8, fake_reloc_cb4),
            (s14, OVERRIDE_003C8148, fake_mixer_mode4),
            (s14, OVERRIDE_003CBC00, fake_set_out4),
            (s13, OVERRIDE_003C3500, fake_reverb_mode4),
            (s13, OVERRIDE_003C3450, fake_iop_effect4),
            (s14, OVERRIDE_003CC630, fake_fx_load4),
            (s14, OVERRIDE_003CC848, fake_fx_disable4),
            (s13, OVERRIDE_003C4788, fake_upload4),
            (s13, OVERRIDE_003C4898, fake_poll4),
            (s13, OVERRIDE_003C4450, fake_start_next4),
            (s13, OVERRIDE_003C45E8, fake_kick4),
            (s15, OVERRIDE_00424140, fake_stat_a4),
            (s15, OVERRIDE_00424150, fake_stat_b4),
            (s13, OVERRIDE_003BC000, fake_pan_gains4),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE4, MAGIC);
    }

    /// Random bytes of the timbre headers `SND_ParsePatch` is faked to write.
    fn timbres(c: &mut Cpu, r: &mut Rng, flags: &[u32]) {
        fill8(c, r, PP_REC, 0x340);
        for n in 0..4 {
            let f = pick(r, flags);
            put16(c, PP_REC + 0xd0 * n + 0x18, f);
        }
        put32(c, PARSE_N, 0);
        put32(c, PARSE_K, 1 + r.next_u32() % 4);
    }

    /// Bank slots and patches; handle -1 (every slot, through the real body) and 0 to 3; the
    /// validation passing or failing (-8, -18); channel tables of 0 to 4 channels (and a negative
    /// count) whose bank is the handle or another; patch pointers null or not (the timbres of the
    /// patch parsed one to four times); IOP and SPU memory present or not.
    #[test]
    fn bank_remove_boundary() {
        const ENT: u32 = BLOB + 0x2000;
        const HDR: u32 = BLOB + 0x400;
        store_v0!(t, a_bank_remove);
        run(t, 0x003b_6300, 900, &|c, r, _| {
            arm4(c);
            put32(c, ANSWER, pick(r, &[0, 0x1000]));
            put32(c, VAL_ANS, pick(r, &[0, 0, 0, 0xffff_fff8, 0xffff_ffee]));
            put32(c, GP_ANS, pick(r, &[0, 0x0060_0000, 0x0060_0100]));
            put32(c, STATE + k::S_BANKS, ENT);
            put16(c, STATE + k::S_MAX_BANKS, pick(r, &[0, 1, 3]));
            for i in 0..4 {
                let e = ENT + 16 * i;
                put32(c, e, pick(r, &[HDR + 0x40 * i, HDR + 0x40 * i, 0]));
                put32(c, e + k::BE_IOP_DATA, pick(r, &[0, 0x30_0000]));
                put32(c, e + k::BE_SPU_DATA, pick(r, &[0, 0x40_0000]));
                put8(c, e + k::BE_LOCKED, r.next_u32());
                put16(c, HDR + 0x40 * i + k::B_NUM_PATCHES, pick(r, &[0, 1, 2, 3]));
            }
            let handle = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            fill32(c, r, CHANS, 0x118);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put16(c, STATE + ST_CHANNEL_COUNT, pick(r, &[0, 1, 3, 4, 0x8000]));
            for i in 0..4 {
                put16(
                    c,
                    CHANS + i * CH_SIZE + k::CH_BANK,
                    pick(r, &[handle, handle, 7]),
                );
            }
            timbres(c, r, &[0]);
            args(c, &[handle]);
        });
    }

    /// The size error (below zero) and sizes 0 to 0x100, in each of three slots; the header copy
    /// is the real `memmove`.
    #[test]
    fn bank_move_boundary() {
        const ENT: u32 = BLOB + 0x2000;
        store_v0!(t, a_bank_move);
        run(t, 0x003b_6548, 400, &|c, r, _| {
            arm4(c);
            put32(c, SIZE_ANS, pick(r, &[0xffff_fffa, 0, 8, 0x40, 0x100]));
            put32(c, STATE + k::S_BANKS, ENT);
            for i in 0..3 {
                put32(c, ENT + 16 * i, BLOB + 0x400 + 0x200 * i);
            }
            fill32(c, r, BLOB + 0x400, 0x180);
            args(c, &[BLOB + 0x1800, pick(r, &[0, 1, 2])]);
        });
    }

    /// One to four timbres per patch whose render flags (8, 0x100, both, 0x40, none) overlap the
    /// mask or not (masks 0, 8, 0x100, 0x108, 0xffff).
    #[test]
    fn bank_relocate_patches_boundary() {
        store_v0!(t, a_bank_relocate_patches);
        run(t, 0x003b_6788, 500, &|c, r, _| {
            arm4(c);
            timbres(c, r, &[0, 8, 0x100, 0x108, 0x40]);
            args(
                c,
                &[
                    pick(r, &[0, 8, 0x100, 0x108, 0xffff]),
                    BLOB + 0x100,
                    BLOB + 0x200,
                    BLOB + 0x300,
                ],
            );
        });
    }

    /// 0 to 5 channels (and a negative count), in use (1) or not (0, 2, 0xff), with handles
    /// below zero or not.
    #[test]
    fn set_master_volume_boundary() {
        store_v0!(t, a_set_master_volume);
        run(t, 0x003b_8160, 500, &|c, r, _| {
            arm4(c);
            fill32(c, r, CHANS, 0x118);
            put32(c, STATE + ST_CHANNELS, CHANS);
            put16(c, STATE + ST_CHANNEL_COUNT, pick(r, &[0, 1, 3, 5, 0x8000]));
            for i in 0..5 {
                let ch = CHANS + i * CH_SIZE;
                put8(c, ch + CH_ALLOCATED, pick(r, &[0, 1, 1, 2, 0xff]));
                put32(
                    c,
                    ch + k::CH_HANDLE,
                    pick(r, &[0, 7, 0x8000_0000, 0xffff_ffff]),
                );
            }
            args(c, &[r.next_u32()]);
        });
    }

    /// 0 to 6 output channels (mono is the constant table); speaker angle rows sorted from a set of
    /// angles (duplicates, 0, 0xffff) or, now and then, unsorted: positions before the first angle,
    /// after the last one and between (the pan gains faked, ordinary, negative, huge and
    /// arbitrary bits).
    #[test]
    fn init_pan_tables_boundary() {
        run(a_init_pan_tables, 0x003b_c0b0, 150, &|c, r, seed| {
            arm4(c);
            put32(c, ANSWER, BLOB + 0x2000);
            put8(c, STATE + ST_SPEAKERS, pick(r, &[0, 1, 2, 2, 3, 4, 5, 6]));
            const ANGLES: [u32; 11] = [
                0, 0x2000, 0x4000, 0x6000, 0x8000, 0xa000, 0xc000, 0xe000, 0xffff, 0x1234, 0x7f00,
            ];
            for count in 1..=6u32 {
                let row = k4::SPEAKER_ANGLES + 12 * count;
                for h in 0..6 {
                    let v = r.next_u32();
                    put16(c, row + 2 * h, v);
                }
                let mut a: Vec<u32> = (0..count).map(|_| pick(r, &ANGLES)).collect();
                if seed % 5 != 0 {
                    a.sort();
                }
                for (h, v) in a.into_iter().enumerate() {
                    put16(c, row + 2 * h as u32, v);
                }
            }
            for w in 0..8 {
                let v = match r.next_u32() % 4 {
                    0 => rf(r),
                    1 => pick(r, &[0x3f35_04f4, 0x3f80_0000, 0, 0x3f00_0000]),
                    2 => pick(r, &[0xbf00_0000, 0x3b80_0000, 0x477f_ff00, 0x7f80_0000]),
                    _ => r.next_u32(),
                };
                put32(c, PAN_OUT + 4 * w, v);
            }
        });
    }

    /// Random generator words and seeds (0, 1, 0xffffffff, random).
    #[test]
    fn random_seed_boundary() {
        run(a_random_seed, 0x003b_c588, 100, &|c, r, _| {
            fill32(c, r, RAND, 6);
            args(c, &[pick_rnd(r, &[0, 1, 0xffff_ffff])]);
        });
    }

    /// Over random words in the state block (the written fields all differ from the old ones; the
    /// others stay) and a random module path pointer.
    #[test]
    fn set_default_config_boundary() {
        store_v0!(t, a_set_default_config);
        run(t, 0x003c_0c90, 50, &|c, r, _| {
            fill32(c, r, STATE, 0x80);
            put32(c, k4::MODULE_PATH, r.next_u32());
        });
    }

    /// Installed (1, 0xff) or not; the saved S/PDIF mode equal to the requested or not (returned
    /// at once); both rates below, at and above 24000 / 36000 / 48000; S/PDIF modes 0 to 3; channel
    /// counts 0 to 9 against capabilities 0 to 2 / 3 to 6; DTS quality at and over 100; voice and
    /// stream counts at and over their limits; the fast-RAM address aligned or not (set or not);
    /// installed and not: the channel count changing (the live master channels re-panned) or not.
    #[test]
    fn apply_config_boundary() {
        store_v0!(t, a_apply_config);
        run(t, 0x003c_0e28, 1500, &|c, r, _| {
            arm4(c);
            fill32(c, r, STATE, 0x80);
            let spdif = r.next_u32() % 4;
            put8(c, STATE + k4::S_SPDIF_MODE, spdif);
            put8(c, STATE + ST_INSTALLED, pick(r, &[0, 1, 1, 0xff]));
            put8(
                c,
                STATE + k4::S_SAVED_SPDIF,
                if r.next_u32() % 4 == 0 {
                    r.next_u32() % 4
                } else {
                    spdif
                },
            );
            put8(c, STATE + k4::S_SAVED_CHANNELS, pick(r, &[1, 2, 3, 4, 5]));
            let rates = [0, 24000, 24001, 30000, 36000, 36001, 48000, 0xffff];
            put16(c, STATE + ST_EE_RATE, pick(r, &rates));
            put16(c, STATE + ST_IOP_RATE, pick(r, &rates));
            put8(c, STATE + ST_SPEAKERS, pick(r, &[0, 1, 2, 3, 4, 5, 6, 9]));
            put8(c, STATE + k4::S_MAX_CHANNELS_MIN, pick(r, &[0, 1, 2]));
            put8(c, STATE + k4::S_MAX_CHANNELS_MAX, pick(r, &[3, 5, 6]));
            put8(c, STATE + 0x4a, pick(r, &[0, 100, 101, 255]));
            let voices = [0, 8, 0x10, 0x20, 0x30, 0x31, 0xff];
            for off in 0..3 {
                put8(
                    c,
                    STATE + k4::S_VOICES_MAX + off,
                    pick(r, &[0x20, 0x10, 0x30, 0xff, 0]),
                );
                put8(c, STATE + 0x2e + off, pick(r, &voices));
            }
            put8(c, STATE + 0x46, pick(r, &[0, 8, 0x20, 0x21, 0xff]));
            put32(
                c,
                STATE + k4::S_FAST_RAM,
                pick(r, &[0, 0x10_0000, 0x10_0003, 0x10_000f]),
            );
            put32(c, STATE + 0x68, r.next_u32());
            put32(c, k4::VOICE_BLOCK, BLOB + 0x600);
            put32(c, STATE + ST_CHANNELS, CHANS);
            fill32(c, r, CHANS, 0x118);
            put16(c, STATE + ST_CHANNEL_COUNT, pick(r, &[0, 3, 5, 0x8000]));
            for i in 0..5 {
                let ch = CHANS + i * CH_SIZE;
                put8(c, ch + CH_ALLOCATED, pick(r, &[0, 1, 1, 2]));
                put16(c, ch + k::CH_MASTER, pick(r, &[0xffff, 0x8000, 0, 5]));
            }
        });
    }

    /// Output rates 0 to 0xffff (rate = rate * 512 / 48000 samples), the effect route to the IOP
    /// on and off, 0 to 6 channels and with and without the LFE (mono gets a second buffer),
    /// S/PDIF modes 0 to 3 (the 0x800 byte buffer for bit 2).
    #[test]
    fn init_iop_cmd_buffer_boundary() {
        run(a_init_iop_cmd_buffer, 0x003c_1638, 600, &|c, r, _| {
            arm4(c);
            put16(
                c,
                STATE + ST_EE_RATE,
                pick(r, &[48000, 24000, 36000, 0, 1000, 0xffff]),
            );
            put8(c, STATE + k4::S_ROUTE_FX, pick(r, &[0, 1]));
            put8(c, STATE + ST_SPEAKERS, pick(r, &[0, 1, 2, 2, 5, 6]));
            put8(c, STATE + ST_AUX_SENDS, pick(r, &[0, 1]));
            put8(c, STATE + k4::S_SPDIF_MODE, r.next_u32() % 4);
            put32(c, ANSWER, r.next_u32());
        });
    }

    /// Counts over random values, the wrap at 0xffffffff.
    #[test]
    fn vblank_handler_boundary() {
        store_v0!(t, a_vblank_handler);
        run(t, 0x003c_1980, 50, &|c, r, _| {
            put32(
                c,
                STATE + ST_CHANGE_COUNT,
                pick_rnd(r, &[0, 5, 0xffff_ffff]),
            );
        });
    }

    /// The effects 8 (reverb mode from the saved word), 0x100 (IOP effect), 4 with the bus type 1
    /// and the IOP route off (rebuild) and the other ways (disable, the flag cleared with the
    /// route off), and an effect that is none of them.
    #[test]
    fn apply_group_effect_boundary() {
        run(a_apply_group_effect, 0x003c_35f8, 500, &|c, r, _| {
            arm4(c);
            put16(c, FX_BUS, r.next_u32());
            put16(c, FX_RECORD_100, r.next_u32());
            put16(c, STATE + k4::S_FX_BUS_TYPE, pick(r, &[0, 1, 1, 2]));
            put8(c, STATE + k4::S_ROUTE_FX, pick(r, &[0, 0, 1]));
            put32(c, STATE + k4::S_FX_BUS_DATA, r.next_u32());
            put16(c, STATE + ST_EE_RATE, r.next_u32());
            put32(c, k4::FX_ACTIVE, pick(r, &[0, 0x55]));
            put32(c, ANSWER, r.next_u32());
            args(c, &[pick(r, &[8, 0x100, 4, 4, 0, 7])]);
        });
    }

    /// The first base seen (the old base word 0) or not; the destination pointer apart from the
    /// base word and onto it.
    #[test]
    fn relocate_patch_callback_boundary() {
        store_v0!(t, a_relocate_patch_callback);
        run(t, 0x003c_3ea8, 300, &|c, r, _| {
            const HDR: u32 = BLOB + 0x100;
            fill32(c, r, HDR, 0x40);
            put32(
                c,
                HDR + k::H_AUDIO_RAM,
                pick(r, &[BLOB + 0x400, BLOB + 0x300]),
            );
            put32(c, BLOB + 0x300, pick_rnd(r, &[0]));
            args(c, &[HDR, r.next_u32(), BLOB + 0x300]);
        });
    }

    /// The queue id 10 and the callee's answer.
    #[test]
    fn iop_upload_boundary() {
        store_v0!(t, a_iop_upload);
        run(t, 0x003c_42d8, 100, &|c, r, _| {
            arm4(c);
            put32(c, ANSWER, r.next_u32());
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// The poll answer passed on.
    #[test]
    fn iop_upload_wait_boundary() {
        store_v0!(t, a_iop_upload_wait);
        run(t, 0x003c_42f8, 100, &|c, r, _| {
            arm4(c);
            put32(c, ANSWER, pick_rnd(r, &[0, 1]));
            args(c, &[r.next_u32()]);
        });
    }

    /// Both stub families (non-blocking 0 / 1 / 5), the previous transfer pending for 0, 1 or 3
    /// polls (the machine time passes), the new id kept.
    #[test]
    fn sif_set_dma_boundary() {
        run(a_sif_set_dma, 0x003c_43c0, 400, &|c, r, _| {
            arm4(c);
            // No native sound driver: the SIF stubs path.
            c.hooks.sif_rpc = |_, _| None;
            put32(c, STAT_N, 0);
            put32(c, STAT_K, pick(r, &[0, 1, 3]));
            put32(c, k4::SIF_LAST_ID, r.next_u32());
            args(
                c,
                &[
                    BLOB + 0x100,
                    BLOB + 0x200,
                    pick(r, &[0, 0x100, 0x1000]),
                    pick(r, &[0, 1, 5]),
                ],
            );
        });
    }

    /// With the native sound driver the transfer goes through the hook: its id is the last
    /// DMA id, and no stub is called.
    #[test]
    fn sif_set_dma_native_driver() {
        let mut c = crate::difftest::fresh();
        c.hooks.sif_rpc = |_, rpc| match rpc {
            SifRpc::Dma { src, dst, size } if (src, dst, size) == (0x1000, 0x2000, 0x40) => {
                Some([7, 0, 0])
            }
            _ => None,
        };
        sif_set_dma(&mut c, 0x1000, 0x2000, 0x40, 0).unwrap();
        assert_eq!(c.bus.read32(k4::SIF_LAST_ID), 7);
    }

    /// Nested and not; busy and idle; queued counts 0, 1, 0x7f and (negative) 0x80, 0xff.
    #[test]
    fn sif_dma_kick_boundary() {
        run(a_sif_dma_kick, 0x003c_45e8, 300, &|c, r, _| {
            arm4(c);
            put8(c, SYNC + k4::Y_BUSY, pick(r, &[0, 0, 1]));
            put8(c, SYNC + k4::Y_QUEUED, pick(r, &[0, 1, 0x7f, 0x80, 0xff]));
            args(c, &[pick(r, &[0, 1, 5])]);
        });
    }

    /// Fill the 28 queue entries from a small set of keys (and sometimes leave them).
    fn queue_fixture(c: &mut Cpu, r: &mut Rng) -> u32 {
        const KEYS: [u32; 5] = [0x11, 0x22, 0x33, 0x44, 0x55];
        for i in 0..k4::Y_ENTRY_COUNT {
            let key = pick(r, &KEYS);
            put32(c, SYNC + k4::Y_ENTRIES + 0x10 * i, key);
        }
        if r.next_u32() % 3 == 0 {
            // The key sits at the very end (the last entry only).
            for i in 0..k4::Y_ENTRY_COUNT - 1 {
                put32(c, SYNC + k4::Y_ENTRIES + 0x10 * i, 0x99);
            }
        }
        put8(c, SYNC + k4::Y_QUEUED, pick(r, &[0, 1, 5, 28, 0x80, 0xff]));
        pick(r, &[0x11, 0x22, 0x55, 0x66, 0])
    }

    /// Queue counts empty and not, the key at the first, a middle or the last entry or absent,
    /// transfers started less and more than 500 ticks ago (and at the tick wrap).
    #[test]
    fn sif_dma_poll_boundary() {
        store_v0!(t, a_sif_dma_poll);
        run(t, 0x003c_4898, 600, &|c, r, _| {
            arm4(c);
            let key = queue_fixture(c, r);
            put32(c, SYNC + k4::Y_STARTED, pick_rnd(r, &[0, 100, 0xffff_fe00]));
            put32(
                c,
                STATE + ST_TICKS,
                pick_rnd(r, &[0, 0x1f4, 0x1f5, 0x300, 0xffff_ffff]),
            );
            args(c, &[key]);
        });
    }

    /// The key found (busy cleared, count dropped, entry freed, the kick) or not.
    #[test]
    fn sif_dma_complete_boundary() {
        run(a_sif_dma_complete, 0x003c_4918, 400, &|c, r, _| {
            arm4(c);
            let key = queue_fixture(c, r);
            put8(c, SYNC + k4::Y_BUSY, pick(r, &[0, 1]));
            args(c, &[key]);
        });
    }

    /// Counts 0 to 3, 0x7f, and (a negative slot through `lb`) 0x80 to 0xff.
    #[test]
    fn add_service_callback_boundary() {
        run(a_add_service_callback, 0x003c_6018, 200, &|c, r, _| {
            put8(
                c,
                STATE + ST_SERVICE_COUNT,
                pick(r, &[0, 1, 2, 3, 0x7f, 0x80, 0xc8, 0xff]),
            );
            args(c, &[r.next_u32()]);
        });
    }

    /// No slots, one to three of them in use or free (the first free slot first, in the middle,
    /// last; none: -9).
    #[test]
    fn bank_find_free_slot_boundary() {
        const ENT: u32 = BLOB + 0x2000;
        store_v0!(t, a_bank_find_free_slot);
        run(t, 0x003c_6500, 300, &|c, r, _| {
            put32(c, STATE + k::S_BANKS, ENT);
            put16(c, STATE + k::S_MAX_BANKS, pick(r, &[0, 1, 3, 8]));
            for i in 0..8 {
                put32(c, ENT + 16 * i, pick(r, &[0, 0x30_0000, 0x30_0000]));
            }
        });
    }

    /// A scanline a round, `pc` put back after an event, the halt after 0x4000 rounds.
    #[test]
    fn wait_round_lets_a_scanline_pass() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                for _ in 0..6 {
                    assert!(wait_round(c, &mut rounds, "stuck"));
                }
            },
        );
        assert_eq!(w.events, [(3 * LINE, 0x1234), (6 * LINE, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                while wait_round(c, &mut rounds, "stuck") {}
            },
        );
        assert_eq!(w.halts, [(0x4000 * LINE, 0x1234, "stuck".into())]);
        assert_eq!(w.end, (0x4000 * LINE, 0x1234));
    }

    /// To the event or a scanline a round, `pc` put back after an event, the halt after sixty
    /// frames of scanlines.
    #[test]
    fn wait_event_stops_at_each_event() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = Time::ZERO;
                for _ in 0..6 {
                    assert!(wait_event(c, &mut rounds, "stuck"));
                }
            },
        );
        assert_eq!(w.events, [(40_000, 0x1234), (80_000, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = Time::ZERO;
                while wait_event(c, &mut rounds, "stuck") {}
            },
        );
        assert_eq!(w.halts, [(263 * 60 * LINE, 0x1234, "stuck".into())]);
        assert_eq!(w.end, (263 * 60 * LINE, 0x1234));
    }
}
