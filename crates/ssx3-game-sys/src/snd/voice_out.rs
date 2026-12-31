//! The SND channel layer's voice output: how a channel's state reaches its platform voices
//! (second sound PR, the channel layer; `docs/porting/sound-native.md`).
//!
//! Pitch, volume, pan, effect sends and the effect-enable switch of a channel are pushed to its
//! voices: SPU voices through the voice parameter table the IOP driver reads (`SYNC + 0xcb0`,
//! 8 bytes a voice, and the IOP DSP voices' 16-byte blocks at `+0x1a0`), EE voices through the
//! native mixer's entry points (`SND_EeVoiceSet*`). Voices are started (`SND_ChannelStartVoices`,
//! `SND_ChannelStartStreamVoices`) and stopped (`SND_ChannelStopVoices`) here, and the pan
//! tables (`SND_InitPanTables`, `SND_GetPanGains`) and the effect-bus setup (`SND_SetSpuReverbMode`,
//! `SND_SetSpuFxVolume`, `SND_ApplyGroupEffect`) live here too.
//!
//! The channel table, the driver scalars (the effect records, the speaker layouts, the pan table
//! rows) are typed state ([`crate::snd::state`]): a channel is its index, read with
//! [`snd`] (`Channel` is `Copy`) and never borrowed across a call. What stays guest memory: the
//! second block `SYNC` (`0x50ad00`: the voice parameter table pointer, the per-voice gain table at
//! `0x50bb98`, the start address and shadow tables, the key-on sequence), the IOP command block
//! the parameter table points into, the pan table rows' bytes (an `SND_MemAlloc` block), the
//! start descriptors and stream parameters the callers pass, and the image's constant tables
//! (the cents fractions, the SPU reverb work sizes).
//!
//! Calls between these functions and to the rest of the SND library go through their `call_*`
//! wrappers (override slots), as the old bodies' calls did. After a call that can reach another
//! SND entry point, the channel is read again, as the old bodies re-read guest memory.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd::state::{Channel, Driver, SpeakerSlot, snd};
use crate::snd_state::{
    output_channels, output_lfe, output_rate, output_rate_iop, route_main_fx_to_iop, spdif_mode,
    speaker_angle, voices_iop, voices_spu,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const PAN_FIX_QUADRANT: u32 = 0x003c_3780;
const EE_VOICE_START: u32 = 0x003c_8158;
const EE_SET_TIME_STRETCH: u32 = 0x003c_8b40;
const EE_SET_DISTORTION: u32 = 0x003c_8b80;
const EE_SET_HIGHPASS: u32 = 0x003c_8c30;
const EE_SET_LOWPASS: u32 = 0x003c_8d00;
const EE_FX_DISABLE: u32 = 0x003c_c848;
const LOCK: u32 = 0x003b_58a0;
const UNLOCK: u32 = 0x003b_58d8;

// --- Guest data (memory that stays guest). ----------------------------------------------------

/// The driver state block (`SNDGLOBALSTATE`): only for the old addresses `SND_GetFxParams`
/// returns.
const STATE: u32 = 0x0050_a8e8;
/// The second block (`SNDDRV_state`, `0x510000 - 0x5300`).
const SYNC: u32 = 0x0050_ad00;
/// `float[voice][8]`: per-voice output gains, 32 bytes per voice (`SYNC + 0xe98`).
const GAINS: u32 = 0x0050_bb98;
/// `u32[mode]`: the SPU reverb work area sizes.
const REVERB_WORK_TABLE: u32 = 0x0044_dd48;
/// `u8[256]`: the fraction of a semitone step (`(2^(i/256) - 1) * 256`).
const CENTS_TABLE: u32 = 0x0044_c480;
/// The EE effect's active flag (`D_00515B50`).
const FX_ACTIVE: u32 = 0x0051_5b50;

// Second block fields.
/// The voice parameter table pointer (SPU: 8 bytes a voice; IOP: 16 bytes at `+0x1a4`).
const SY_PARAMS: u32 = 0xcb0;
const SY_REVERB_WORK: u32 = 0x1a9e;
const SY_KEY_SEQ: u32 = 0x1ab8;
const SY_START_ADDRS: u32 = 0xeb0;
const SY_SPU_SHADOW: u32 = 0x840;
const SY_IOP_SHADOW: u32 = 0x9c0;
const KEY_A: u32 = 0x20;
const KEY_B: u32 = 0x1a0;
/// Output mode 2: the mirror voice of voice `v` is `v + 0x18`.
const MIRROR: u32 = 0x18;
/// The SPU effect masks (`u64`) at the start of the voice parameters: the send switch and the
/// effect-enable switch.
const MASK_SEND: u32 = 0;
const MASK_FX: u32 = 8;
/// The key-on sequence step per started voice.
const KEY_STEP: u32 = 0x80_0000;

/// Sound start descriptor fields (`ChannelStartVoices`; guest memory the caller passes).
const D_PRIORITY: u32 = 0x02;
const D_CODEC: u32 = 0x13;
const D_ARG5C: u32 = 0x5c;
const D_ARG60: u32 = 0x60;
const D_BASE_PTR: u32 = 0x64;
const D_OFFSETS: u32 = 0x68;
const D_LOOPS: u32 = 0x80;
const D_STRETCH: u32 = 0x98;

/// Render flag: SPU voices.
const F_SPU: u32 = 0x8;
/// Render flag: IOP DSP voices.
const F_IOP: u32 = 0x100;
/// Render flag: EE (DSP) voices.
const F_EE: u32 = 0x4;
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
/// `127/32767`, the IOP send byte scale.
const SEND_SCALE_IOP: FpuF32 = FpuF32(0x3b7e_01fc);
/// `255.0`.
const K255: FpuF32 = FpuF32(0x437f_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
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

/// A copy of channel `index`. Panics past the table (the old code read past it).
fn chan(c: &mut Cpu, index: u32) -> Channel {
    match snd(c).channels.get(index as usize) {
        Some(ch) => *ch,
        None => panic!("SND channel {index} is past the channel table"),
    }
}

/// Voice `i` of a channel (`lh` at `+4 + 2 * i`): `voices[i]`, or past the sixth the halfword
/// of the record the old code read there.
fn voice(ch: &Channel, i: u32) -> i32 {
    match ch.voices.get(i as usize) {
        Some(v) => *v as i32,
        None => ch.half(4u32.wrapping_add(i.wrapping_mul(2))) as i16 as i32,
    }
}

/// The voice of a channel's first voice, as a word (`lh`, sign-extended).
fn first_voice(c: &mut Cpu, index: u32) -> u32 {
    chan(c, index).voices[0] as i32 as u32
}

/// Speaker `i` of speaker layout `layout` (the old `0x50ab20 + layout * 0x18 + i * 4`; an index
/// past a layout's six is the next layout's, as in the old code). Panics past the seven.
fn speaker(c: &mut Cpu, layout: u32, i: u32) -> SpeakerSlot {
    let flat = layout as usize * 6 + i as usize;
    match snd(c).driver.speaker_layouts.get(flat / 6) {
        Some(row) => row[flat % 6],
        None => panic!("SND speaker layout {layout}, speaker {i} is past the layouts"),
    }
}

/// The pan table row of output channel `ch` (`sndaztospkr[ch]`). Panics past the six.
fn pan_row(c: &mut Cpu, ch: u32) -> u32 {
    match snd(c).driver.pan_rows.get(ch as usize) {
        Some(row) => *row,
        None => panic!("SND pan table row {ch} is past the six output channels"),
    }
}

/// The gain block of voice `voice` (an `int`, taken as a 32-bit address offset).
fn gain_block(voice: i32) -> u32 {
    GAINS.wrapping_add((voice as u32) << 5)
}

/// The voice parameter table pointer.
fn params(c: &mut Cpu) -> u32 {
    rd32(c, SYNC + SY_PARAMS)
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

/// An EE voice's mixer-local number: the voice less the SPU and IOP voice counts.
fn ee_local(c: &mut Cpu, voice: u32) -> u32 {
    let ee_first = voices_iop(c);
    let first = voices_spu(c);
    voice.wrapping_sub(first.wrapping_add(ee_first))
}

// --- Pitch. ------------------------------------------------------------------------------------

/// `pitch << 12 / rate_base * scale` as the original computes it: a 32-bit `div` (a zero rate
/// answers as the hardware does), then the low word of the 32-bit `mult` by the channel's scale
/// (`finalpitch`). The "pitch" is the channel's sample rate.
fn pitch_product(ch: &Channel, rate_base: u32) -> u32 {
    let pitch = ch.sample_rate as u32;
    let ratio = div_i32((pitch << 12) as i32, rate_base as i32);
    (ratio as u32).wrapping_mul(ch.final_pitch as u32)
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
    let ch = chan(c, index);
    let flags = ch.render_flags as u32;
    if flags & F_SPU != 0 {
        let raw = pitch_product(&ch, 0xbb80) >> 12;
        let rate = if raw < 0x4000 { raw } else { 0x3fff };
        for i in 0..ch.voice_count as u32 {
            let v = voice(&ch, i) as u32;
            let p = params(c);
            wr16(c, p.wrapping_add(v << 3).wrapping_add(0x24), rate);
            if spdif_mode(c) == 2 {
                let p = params(c);
                let twin = v.wrapping_add(MIRROR) << 3;
                wr16(c, p.wrapping_add(twin).wrapping_add(0x24), rate);
            }
        }
    } else if flags & F_IOP != 0 {
        let rate_base = output_rate_iop(c);
        let rate = pitch_product(&ch, rate_base) >> 12;
        for i in 0..ch.voice_count as u32 {
            let v = voice(&ch, i) as u32;
            let base = voices_spu(c);
            let entry = params(c).wrapping_add(v.wrapping_sub(base) << 4);
            wr16(c, entry.wrapping_add(0x1a4), rate);
        }
    } else {
        let rate_base = output_rate(c);
        let rate = pitch_product(&ch, rate_base) >> 8;
        let mut i = 0u32;
        let mut ch = ch;
        while i < ch.voice_count as u32 {
            let local = ee_local(c, voice(&ch, i) as u32);
            crate::snd_ee::call_voice_set_pitch(c, local, rate)?;
            i += 1;
            ch = chan(c, index);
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
fn spu_level(c: &mut Cpu, voice: i32, volume: FpuF32, column: u32, upper: u32, byte: u32) {
    let p = params(c);
    let gain = rdf(c, gain_block(voice).wrapping_add(column));
    let entry = p.wrapping_add((voice as u32).wrapping_add(upper) << 3);
    let level = (gain * volume) * VOL_SCALE;
    wr8(c, entry.wrapping_add(byte), level.to_i32() as u32);
}

/// SPU voices: 7-bit levels into the voice parameter blocks, two per voice (four in output
/// mode 2: a second pair for the `+0x18` twin, from the quad or the five speaker columns).
fn volume_spu(c: &mut Cpu, ch: &Channel) {
    let volume = ch.final_volume;
    for i in 0..ch.voice_count as u32 {
        let v = voice(ch, i);
        if spdif_mode(c) != 2 {
            spu_level(c, v, volume, 0x4, 0, 0x26);
            spu_level(c, v, volume, 0x0, 0, 0x27);
        } else if output_channels(c) != 4 {
            spu_level(c, v, volume, 0x10, 0, 0x26);
            spu_level(c, v, volume, 0x4, 0, 0x27);
            spu_level(c, v, volume, 0xc, MIRROR, 0x26);
            spu_level(c, v, volume, 0x8, MIRROR, 0x27);
        } else {
            spu_level(c, v, volume, 0xc, 0, 0x26);
            spu_level(c, v, volume, 0x0, 0, 0x27);
            spu_level(c, v, volume, 0x8, MIRROR, 0x26);
            spu_level(c, v, volume, 0x4, MIRROR, 0x27);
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
    let ch = chan(c, index);
    let flags = ch.render_flags as u32;
    if flags & F_SPU != 0 {
        volume_spu(c, &ch);
        return Ok(());
    }
    // The send gain shared by the IOP and EE paths.
    let pan_f = FpuF32::from_i32(ch.dry_level as i32);
    let sends = output_lfe(c);
    let speakers = output_channels(c);
    let panned = ch.final_volume * pan_f;
    let outputs = speakers + sends;
    let gain = panned * INV_127;
    if flags & F_IOP != 0 {
        for i in 0..ch.voice_count as u32 {
            let v = voice(&ch, i);
            for k in 0..outputs {
                let base = voices_spu(c);
                let p = params(c);
                let g = rdf(c, gain_block(v).wrapping_add(k << 2));
                let dst = p
                    .wrapping_add(k)
                    .wrapping_add((v as u32).wrapping_sub(base) << 4);
                let level = (gain * g) * VOL_SCALE;
                wr8(c, dst.wrapping_add(0x1a6), level.to_i32() as u32);
            }
        }
        return Ok(());
    }
    let mut ch = ch;
    let mut i = 0u32;
    while i < ch.voice_count as u32 {
        for k in 0..outputs {
            let v = voice(&ch, i);
            let base = voices_spu(c);
            let ee_base = voices_iop(c);
            let g = rdf(c, gain_block(v).wrapping_add(k << 2));
            let send = gain * g;
            let local = (v as u32).wrapping_sub(base.wrapping_add(ee_base));
            crate::snd_ee::call_voice_set_volume(c, local, k, send.0)?;
            ch = chan(c, index);
        }
        i += 1;
    }
    Ok(())
}

// --- Pan. --------------------------------------------------------------------------------------

/// One voice of a single-voice channel: the channel's angle into its gain block (`gains`).
fn pan_one_voice(c: &mut Cpu, index: u32, gains: u32) -> R<()> {
    if output_lfe(c) != 0 {
        // Nothing on the first aux send.
        let speakers = output_channels(c);
        wr32(c, gains.wrapping_add(speakers << 2), 0);
    }
    let ch = chan(c, index);
    let angle = ch.azimuth as u32;
    if ch.render_flags as u32 & F_SMOOTH != 0 {
        crate::snd_dsp::call_pan_lookup(c, angle, gains)?;
        let angle = chan(c, index).azimuth as u32;
        let dx = (c.lh(gains + 0x1c) as i16 as i32) as u32;
        let dy = (c.lh(gains + 0x1e) as i16 as i32) as u32;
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
    if output_channels(c) == 5 && chan(c, index).render_flags as u32 & F_SPU != 0 {
        // SPU voices on 5 speakers: the opposite angle's front/rear gains go to the centre and
        // rear slots.
        let opposite = (chan(c, index).azimuth as u32).wrapping_sub(0x8000) & 0xffff;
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

/// Pan voice `i` of a multi-voice channel over speaker layout `layout`.
fn pan_voice(c: &mut Cpu, index: u32, i: u32, layout: u32) -> R<()> {
    let ch = chan(c, index);
    let angle_at = |ch: &Channel| match ch.voice_azimuths.get(i as usize) {
        Some(a) => *a as u32,
        None => ch.half(0x50u32.wrapping_add(i.wrapping_mul(2))) as u32,
    };
    if i == 5 && output_lfe(c) != 0 {
        // The sixth voice (LFE): all to the first aux send.
        let speakers = output_channels(c);
        let v = voice(&ch, i);
        for k in 0..speakers {
            wr32(c, gain_block(v).wrapping_add(k << 2), 0);
        }
        wr32(c, gain_block(v).wrapping_add(speakers << 2), ONE);
    } else if ch.render_flags as u32 & F_SMOOTH != 0 {
        // Smooth: angle + layout offset (`lhu`) through the lookup table.
        let offset = speaker(c, layout, i).angle as u16 as u32;
        let sum = angle_at(&ch).wrapping_add(offset) & 0xffff;
        crate::snd_dsp::call_pan_lookup(c, sum, gain_block(voice(&ch, i)))?;
    } else {
        // Gain tables: angle + layout offset (`lh`).
        let v = voice(&ch, i);
        let offset = speaker(c, layout, i).angle as i32 as u32;
        call_get_pan_gains(c, angle_at(&ch).wrapping_add(offset), gain_block(v))?;
        let ch = chan(c, index);
        if ch.voice_count >= 5
            && i == 1
            && output_channels(c) == 5
            && ch.render_flags as u32 & F_SPU != 0
        {
            // SPU voices on 5 speakers: the second voice's centre and rear slots get the
            // opposite angle's gains.
            lend(c, 0x20, |c, buf| -> R<()> {
                call_get_pan_gains(c, 0x8000, buf)?;
                let front = rd32(c, buf + 8);
                let rear = rd32(c, buf + 0xc);
                let second = chan(c, index).voices[1] as i32;
                wr32(c, gain_block(second).wrapping_add(0x10), front);
                wr32(c, gain_block(second).wrapping_add(4), rear);
                Ok(())
            })?;
        }
    }

    // Scale the voice's outputs by the layout's level / 32767.
    let outputs = output_channels(c) + output_lfe(c);
    let ch = chan(c, index);
    if outputs != 0 {
        let level = FpuF32::from_i32(speaker(c, layout, i).level as i32);
        let v = voice(&ch, i);
        for k in 0..outputs {
            let at = gain_block(v).wrapping_add(k << 2);
            let g = (rdf(c, at) * level).div(FULL_SCALE);
            wrf(c, at, g);
        }
    }

    // Smooth pans: a summed angle in the back half flips the first gain.
    if ch.render_flags as u32 & F_SMOOTH != 0 {
        let offset = speaker(c, layout, i).angle as i32 as u32;
        let x = angle_at(&ch).wrapping_add(offset).wrapping_sub(0x4001);
        if (x as i32 as i64 as u64) < 0x7fff {
            let at = gain_block(voice(&ch, i));
            let g = -rdf(c, at);
            wrf(c, at, g);
        }
    }
    Ok(())
}

/// The speaker layout of a multi-voice channel, from the speaker and aux send counts, the voice
/// count and the smooth-pan flag (`SND_ChannelApplyPan`'s choice).
fn pan_layout(speakers: u32, lfe: u32, count: u32, smooth: bool) -> u32 {
    if speakers == 5 && lfe == 0 {
        // 5 speakers without aux sends: layout 1 for 6 voices.
        return (count == 6) as u32;
    }
    match speakers {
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
            if smooth {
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
}

/// Several voices: choose a speaker layout from the speaker, send and voice counts, then pan
/// every voice by its own angle plus the layout's offset.
fn pan_voices(c: &mut Cpu, index: u32, speakers: u32) -> R<()> {
    let ch = chan(c, index);
    let lfe = output_lfe(c);
    let smooth = ch.render_flags as u32 & F_SMOOTH != 0;
    let layout = pan_layout(speakers, lfe, ch.voice_count as u32, smooth);
    let mut i = 0u32;
    while i < chan(c, index).voice_count as u32 {
        pan_voice(c, index, i, layout)?;
        i += 1;
    }
    Ok(())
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
    let gains = (index << 5).wrapping_add(GAINS);
    let speakers = output_channels(c);
    let ch = chan(c, index);
    if speakers == 1 {
        // Mono: both sides of every voice at half power.
        for j in 0..ch.voice_count as u32 {
            let v = voice(&ch, j);
            wr32(c, gain_block(v).wrapping_add(4), HALF_POWER);
            wr32(c, gain_block(v), HALF_POWER);
        }
        // A sixth voice (LFE) gets nothing on the front pair.
        if ch.voice_count == 6 {
            let v = ch.voices[5] as i32;
            wr32(c, gain_block(v), 0);
            wr32(c, gain_block(v).wrapping_add(4), 0);
        }
        call_channel_apply_volume(c, index)?;
        return Ok(());
    }
    if ch.voice_count == 1 {
        pan_one_voice(c, index, gains)?;
    } else {
        pan_voices(c, index, speakers)?;
    }
    call_channel_apply_volume(c, index)?;
    Ok(())
}

// --- SPU reverb. -------------------------------------------------------------------------------

/// `void SND_SetSpuReverbMode(int mode)` (0x3c3500): map an API reverb mode to the SPU's
/// internal reverb preset (below 2 off, 5 room, 10 / 20 / 30 studio A/B/C, 40 hall, 50 space,
/// 100 pipe, 110 delay, 120 echo; other values pass through), store its work area start
/// (`(0x200000 - size[mode]) >> 6`) and program the preset and the kind-8 bus's depth and delay
/// (the low bytes of its record's `data` and `param`) into the IOP voice block.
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
    let block = params(c);
    wr8(c, block.wrapping_add(0x10), preset);
    let bus = snd(c).driver.fx[2];
    wr8(c, block.wrapping_add(0x11), bus.data_lo() as u32);
    wr8(c, block.wrapping_add(0x12), bus.param_lo() as u32);
}

/// `void SND_SetSpuFxVolume(int bus, int flags)` (0x3c36c8): with flag 8 and the IOP voice
/// block set up, the kind-8 bus's left and right gains (its record's pan pair) times 32767 go
/// to the block's reverb output levels (`+0x14`, `+0x16`).
pub fn set_spu_fx_volume(c: &mut Cpu, flags: u32) {
    let block = params(c);
    if block == 0 || flags & F_SPU == 0 {
        return;
    }
    let pan = snd(c).driver.fx[2].pan;
    let left = pan[0] * FULL_SCALE;
    wr16(c, block.wrapping_add(0x14), left.to_i32() as u32);
    let right = pan[1] * FULL_SCALE;
    wr16(c, block.wrapping_add(0x16), right.to_i32() as u32);
}

// --- Pan tables. -------------------------------------------------------------------------------

/// `void SND_GetPanGains(u16 pan, float* gains)` (0x3bc4c0): one gain per output channel,
/// `table[ch][pan >> 8] / 255.0`, into the guest buffer `gains`.
pub fn get_pan_gains(c: &mut Cpu, pan: u32, gains: u32) {
    let index = (pan & 0xffff) >> 8;
    let mut i = 0u32;
    while i < output_channels(c) {
        let table = pan_row(c, i);
        let level = rd8(c, table.wrapping_add(index));
        wrf(
            c,
            gains.wrapping_add(4 * i),
            FpuF32::from_i32(level as i32).div(K255),
        );
        i += 1;
    }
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
    let row = pan_row(c, chans.0);
    wr8(c, row.wrapping_add(step), byte);
    let byte = pan_byte(rdf(c, out + 4));
    let row = pan_row(c, chans.1);
    wr8(c, row.wrapping_add(step), byte);
    Ok(())
}

/// `void SND_InitPanTables(void)` (0x3bc0b0): build the 256-step pan tables. Under the sound
/// lock allocate `outputchannels * 0x100` bytes (`sndaztospkr_buf`) and point the per-channel
/// rows (`sndaztospkr`) into it; then for each angle step (position = step << 8): mono gets
/// the constant 0x7f, otherwise the rows are cleared for the step and the position is located
/// in the speaker angle row of that channel count: before the first angle (or, with five or
/// more speakers, just there) it pans between speakers 0 and 1 (5+) or 0 and the last one
/// (wrapped by 0xffff), after the last angle between the last one and speaker 0 (both
/// wrapped), otherwise between the two speakers that bracket it.
pub fn init_pan_tables(c: &mut Cpu) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    let n = output_channels(c);
    let table = crate::snd_memory::call_mem_alloc(c, n << 8)?;
    snd(c).driver.pan_buffer = table;
    gcall(c, UNLOCK, NO_ARGS)?;
    let mut base = snd(c).driver.pan_buffer;
    for j in 0..output_channels(c) {
        match snd(c).driver.pan_rows.get_mut(j as usize) {
            Some(row) => *row = base,
            None => panic!("SND_InitPanTables: output channel {j} is past the six pan rows"),
        }
        base = base.wrapping_add(0x100);
    }
    lend(c, 0x10, |c, out| {
        for step in 0..256u32 {
            let pos = step << 8;
            if output_channels(c) == 1 {
                let row = pan_row(c, 0);
                wr8(c, row.wrapping_add(step), 0x7f);
                continue;
            }
            let mut j = 0u32;
            while j < output_channels(c) {
                let row = pan_row(c, j);
                wr8(c, row.wrapping_add(step), 0);
                j += 1;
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

// --- Effect records and sends. -----------------------------------------------------------------

/// The index into [`Driver::fx`] of the record `SND_GetFxParams(bus, flags)` names: the kind's
/// record (`flags & 0x71c`: 4, 0x100, 8) plus `bus` (the records follow each other, 0x14 bytes
/// apart); `None` for any other kind (the old function's null pointer). Panics when the bus
/// reaches past the three records (the old pointer then named other driver words).
pub fn fx_record(bus: u32, flags: u32) -> Option<usize> {
    let kind = Driver::fx_index(flags)?;
    let at = kind + bus as usize;
    assert!(
        at < 3,
        "SND_GetFxParams: bus {bus} of kind {:#x} is past the three effect records",
        flags & 0x71c
    );
    Some(at)
}

/// `SndFxParams* SND_GetFxParams(int voice, unsigned flags)` (0x3b8218): the old guest address
/// of the 20-byte parameter record of `voice` in the table of the effect the flags select
/// (`flags & 0x71c`: 8, 4 or 0x100), or null for any other effect. The records are typed state
/// now ([`fx_record`] gives the index); the address is only what the guest entry still
/// returns: nothing in guest RAM is behind it any more.
pub fn get_fx_params(voice: u32, flags: u32) -> u32 {
    let table = match flags & 0x71c {
        0x8 => STATE + 0x220,
        0x4 => STATE + 0x1f8,
        0x100 => STATE + 0x20c,
        _ => return 0,
    };
    table.wrapping_add(voice.wrapping_mul(0x14))
}

/// `void SND_ChannelCalcSend(int slot, int channel)` (0x3ba740): the effect send level of send
/// slot `slot` of a channel: the product of the channel's two signed send bytes for that slot
/// (`progfxlevel[slot]`, `fxsendlevel[slot]`) and the effect's own level (the send level of
/// the record `SND_GetFxParams(slot, flags)` names), divided by 64, stored as the slot's `s16`
/// send (`fxsend[slot]`).
pub fn channel_calc_send(c: &mut Cpu, slot: u32, channel: u32) -> R<()> {
    let ch = chan(c, channel);
    let flags = ch.render_flags as u32;
    let effect = match fx_record(slot, flags) {
        Some(k) => snd(c).driver.fx[k].send_level as i32,
        // The old code read the byte at null + 2.
        None => c.lb(2) as i8 as i32,
    };
    let b = ch.fx_send_level(slot) as i32;
    let a = ch.prog_fx_level(slot) as i32;
    let level = a.wrapping_mul(b).wrapping_mul(effect) >> 6;
    snd(c).channels[channel as usize].set_fx_send(slot, level as i16);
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
/// set where the switch `on` is set, else cleared.
fn spu_effect_mask(c: &mut Cpu, ch: &Channel, on: bool, mask_off: u32) {
    for i in 0..ch.voice_count as u32 {
        let v = voice(ch, i) as u32;
        let p = params(c);
        mask_bit(c, p.wrapping_add(mask_off), v, on);
        if spdif_mode(c) == 2 {
            let p = params(c);
            mask_bit(c, p.wrapping_add(mask_off), v.wrapping_add(MIRROR), on);
        }
    }
}

/// `int SND_ChannelApplySend(int channel, int send)` (0x3c27e0): push the channel's aux send
/// level to its voices. Returns 0.
///
/// ```text
/// SPU voices:  effect mask (u64 at *params) bit v (and v + 0x18 in output mode 2) =
///              fxsend[0] != 0
/// IOP voices:  params[(v - base) * 16 + send + 0x1ac] = (int)(volume * level * 127/32767)
/// EE voices:   SND_EeVoiceSetAuxSend(v - base - ee_base, send, volume * level / 32767)
/// ```
/// with `level = fxsend[send]`.
pub fn channel_apply_send(c: &mut Cpu, index: u32, send: u32) -> R<()> {
    let ch = chan(c, index);
    let flags = ch.render_flags as u32;
    if flags & F_SPU != 0 {
        spu_effect_mask(c, &ch, ch.fx_send != 0, MASK_SEND);
        return Ok(());
    }
    let level = ch.fx_send(send) as i32;
    let product = ch.final_volume * FpuF32::from_i32(level);
    if flags & F_IOP != 0 {
        let byte = (product * SEND_SCALE_IOP).to_i32() as u32;
        for i in 0..ch.voice_count as u32 {
            let v = voice(&ch, i) as u32;
            let base = voices_spu(c);
            let dst = params(c)
                .wrapping_add(send)
                .wrapping_add(v.wrapping_sub(base) << 4);
            wr8(c, dst.wrapping_add(0x1ac), byte);
        }
        return Ok(());
    }
    let scaled = product.div(FULL_SCALE);
    let mut ch = ch;
    let mut i = 0u32;
    while i < ch.voice_count as u32 {
        let local = ee_local(c, voice(&ch, i) as u32);
        crate::snd_ee::call_voice_set_aux_send(c, local, send, scaled.0)?;
        i += 1;
        ch = chan(c, index);
    }
    Ok(())
}

/// `void SND_ChannelApplyFxEnable(int channel)` (0x3c2ec8): push the channel's effect-enable
/// switch (`drylevel`'s byte) to its voices. SPU voices get their bit (and the `+0x18` twin's in
/// output mode 2) set or cleared in the effect mask (`u64` at params + 8); IOP and EE voices
/// take it through their levels: `SND_ChannelApplyVolume(channel)`.
pub fn channel_apply_fx_enable(c: &mut Cpu, index: u32) -> R<()> {
    let ch = chan(c, index);
    if ch.render_flags as u32 & F_SPU != 0 {
        spu_effect_mask(c, &ch, ch.dry_level != 0, MASK_FX);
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
    let ch = chan(c, channel);
    let flags = ch.render_flags as u32;
    let mut ch = ch;
    let mut i = 0u32;
    if flags & F_SPU != 0 {
        while i < ch.voice_count as u32 {
            let v = voice(&ch, i) as u32;
            let p = params(c);
            wr32(c, p.wrapping_add(v << 3) + KEY_A, 0);
            crate::snd_handles::call_channel_release(c, v)?;
            ch = chan(c, channel);
            if spdif_mode(c) == 2 {
                let v = voice(&ch, i) as u32;
                let p = params(c);
                wr32(c, p.wrapping_add(v.wrapping_add(MIRROR) << 3) + KEY_A, 0);
            }
            i += 1;
        }
        return Ok(());
    }
    if flags & F_IOP != 0 {
        while i < ch.voice_count as u32 {
            let v = voice(&ch, i) as u32;
            let base = voices_spu(c);
            let p = params(c);
            wr32(c, p.wrapping_add(v.wrapping_sub(base) << 4) + KEY_B, 0);
            crate::snd_handles::call_channel_release(c, v)?;
            ch = chan(c, channel);
            i += 1;
        }
        return Ok(());
    }
    while i < ch.voice_count as u32 {
        let local = ee_local(c, voice(&ch, i) as u32);
        crate::snd_ee::call_voice_stop(c, local)?;
        let v = voice(&chan(c, channel), i) as u32;
        crate::snd_handles::call_channel_release(c, v)?;
        ch = chan(c, channel);
        i += 1;
    }
    Ok(())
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
fn start_spu_voices(c: &mut Cpu, desc: u32, ch: &Channel) {
    for i in 0..ch.voice_count as u32 {
        let v = voice(ch, i) as u32;
        let start = write_start_address(c, desc, i, v);
        let seq = rd32(c, SYNC + SY_KEY_SEQ).wrapping_add(KEY_STEP);
        let p = params(c);
        wr32(c, SYNC + SY_KEY_SEQ, seq);
        let addr = rd32(c, start);
        wr32(c, p.wrapping_add(v << 3) + KEY_A, addr | seq);
        let mode = spdif_mode(c);
        let addr = rd32(c, start);
        wr32(c, (SYNC + SY_SPU_SHADOW).wrapping_add(v << 3), addr);
        if mode == 2 {
            let twin = v.wrapping_add(MIRROR);
            let p = params(c);
            let seq = rd32(c, SYNC + SY_KEY_SEQ);
            let addr = rd32(c, start);
            wr32(c, p.wrapping_add(twin << 3) + KEY_A, addr | seq);
            let addr = rd32(c, start);
            wr32(c, (SYNC + SY_SPU_SHADOW).wrapping_add(twin << 3), addr);
        }
    }
}

/// IOP DSP voices of `SND_ChannelStartVoices`: as the SPU ones, into the IOP parameter blocks
/// (numbered from the IOP voice base) and a cleared shadow.
fn start_iop_voices(c: &mut Cpu, desc: u32, ch: &Channel) {
    for i in 0..ch.voice_count as u32 {
        let v = voice(ch, i) as u32;
        let start = write_start_address(c, desc, i, v);
        let first = voices_spu(c);
        let seq = rd32(c, SYNC + SY_KEY_SEQ).wrapping_add(KEY_STEP);
        let p = params(c);
        wr32(c, SYNC + SY_KEY_SEQ, seq);
        let addr = rd32(c, start);
        wr32(
            c,
            p.wrapping_add(v.wrapping_sub(first) << 4) + KEY_B,
            addr | seq,
        );
        let first = voices_spu(c);
        wr32(
            c,
            (SYNC + SY_IOP_SHADOW).wrapping_add(v.wrapping_sub(first) << 3),
            0,
        );
    }
}

/// The EE voices' channel parameters, on the channel's first voice (pitch, pan, send, time
/// stretch, distortion, low and high pass), then `SND_EeVoiceActivate` on each voice: the tail
/// of `SND_ChannelStartVoices` and `SND_ChannelStartStreamVoices`.
fn apply_and_activate(
    c: &mut Cpu,
    channel: u32,
    stretch: u32,
    distortion: u32,
    lowpass: u32,
    highpass: u32,
) -> R<()> {
    let v = first_voice(c, channel);
    call_channel_apply_pitch(c, v)?;
    let v = first_voice(c, channel);
    call_channel_apply_pan(c, v)?;
    let v = first_voice(c, channel);
    call_channel_apply_send(c, v, 0)?;
    let v = first_voice(c, channel);
    call_channel_apply_time_stretch(c, v, stretch)?;
    let v = first_voice(c, channel);
    call_channel_apply_distortion(c, v, distortion)?;
    let v = first_voice(c, channel);
    call_channel_apply_lowpass(c, v, lowpass)?;
    let v = first_voice(c, channel);
    call_channel_apply_highpass(c, v, highpass)?;
    let mut i = 0u32;
    while i < chan(c, channel).voice_count as u32 {
        let v = voice(&chan(c, channel), i) as u32;
        let local = ee_local(c, v);
        crate::snd_ee::call_voice_activate(c, local)?;
        i += 1;
    }
    Ok(())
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
    let flags = chan(c, channel).render_flags as u32;
    if flags & F_SPU != 0 {
        call_channel_apply_pitch(c, channel)?;
        call_channel_apply_pan(c, channel)?;
        call_channel_apply_fx_enable(c, channel)?;
        call_channel_apply_send(c, channel, 0)?;
        let ch = chan(c, channel);
        start_spu_voices(c, desc, &ch);
        return Ok(());
    }
    if flags & F_IOP != 0 {
        call_channel_apply_pitch(c, channel)?;
        call_channel_apply_pan(c, channel)?;
        call_channel_apply_send(c, channel, 0)?;
        let ch = chan(c, channel);
        start_iop_voices(c, desc, &ch);
        return Ok(());
    }
    // EE voices: start each one.
    if chan(c, channel).voice_count != 0 {
        lend(c, 0x30, |c, s| -> R<()> {
            let mut i = 0u32;
            let mut ch = chan(c, channel);
            while i < ch.voice_count as u32 {
                let n = ch.voice_count as u32;
                let priority = c.lb(desc + D_PRIORITY) as i8 as i32 as u32;
                let arg5c = rd32(c, desc + D_ARG5C);
                let arg60 = rd32(c, desc + D_ARG60);
                let local = ee_local(c, voice(&ch, i) as u32);
                let off0 = rd32(c, desc + D_OFFSETS);
                let loop_off = rd32(c, desc + D_LOOPS + 4 * i);
                let off_i = rd32(c, desc + D_OFFSETS + 4 * i);
                let stretch_i = rd32(c, desc + D_STRETCH + 4 * i);
                let codec = rd8(c, desc + D_CODEC);
                wr32(c, s, arg5c);
                wr32(c, s + 0x8, arg60);
                wr32(c, s + 0x10, 0);
                wr32(c, s + 0x18, 0);
                wr32(c, s + 0x20, priority);
                wr32(c, s + 0x28, i);
                c.g[T0][0] = sx(base.wrapping_add(off0).wrapping_add(loop_off));
                c.g[T1][0] = sx(stretch_i);
                c.g[T2][0] = sx(n);
                c.g[T3][0] = sx(ch.frames);
                gcall(
                    c,
                    EE_VOICE_START,
                    [local, codec, 1, base.wrapping_add(off_i)],
                )?;
                ch = chan(c, channel);
                i += 1;
            }
            Ok(())
        })?;
    }
    apply_and_activate(c, channel, stretch, distortion, lowpass, highpass)
}

/// Call `setter` for each voice of a channel of EE voices (flag 4): `setter(voice - (base_a +
/// base_b), a1)`, or with the float `f12` in place of the second argument. Nothing for other
/// channels or a channel with no voices. The channel and the voice bases are read again after
/// every call.
fn ee_voices_apply(c: &mut Cpu, index: u32, setter: u32, a1: u32, f12: Option<FpuF32>) -> R<()> {
    let mut ch = chan(c, index);
    if ch.render_flags as u32 & F_EE == 0 {
        return Ok(());
    }
    let mut i = 0u32;
    while i < ch.voice_count as u32 {
        let local = ee_local(c, voice(&ch, i) as u32);
        match f12 {
            Some(f) => {
                c.f[12] = f.0;
                gcall(c, setter, [local])?;
            }
            None => {
                gcall(c, setter, [local, a1])?;
            }
        }
        i += 1;
        ch = chan(c, index);
    }
    Ok(())
}

/// `int SND_ChannelApplyTimeStretch(int channel, int ratio)` (0x3c3010): for a channel of EE
/// voices (flag 4), `SND_EeVoiceSetTimeStretch(voice - bases, ratio)` on each of its voices;
/// returns 0.
pub fn channel_apply_time_stretch(c: &mut Cpu, index: u32, ratio: u32) -> R<u32> {
    ee_voices_apply(c, index, EE_SET_TIME_STRETCH, ratio, None)?;
    Ok(0)
}

/// `void SND_ChannelApplyLowpass(int channel, int cutoff)` (0x3c3178): for a channel of EE voices
/// (flag 4), `SND_EeVoiceSetLowpass(voice - bases, cutoff / (rate * 0.5))` (the float in f12).
/// The division is the PS2 FPU's.
pub fn channel_apply_lowpass(c: &mut Cpu, index: u32, cutoff: i32) -> R<()> {
    if chan(c, index).render_flags as u32 & F_EE == 0 {
        return Ok(());
    }
    let rate = output_rate(c);
    let nyquist = FpuF32::from_i32(rate as i32) * FpuF32(0x3f00_0000);
    let f = FpuF32::from_i32(cutoff) * FpuF32::ONE.div(nyquist);
    ee_voices_apply(c, index, EE_SET_LOWPASS, 0, Some(f))
}

/// `void SND_ChannelApplyDistortion(int channel, int amount)` (0x3c30c8): for a channel of EE
/// voices (flag 4), `SND_EeVoiceSetDistortion(voice - bases, amount)` on each voice.
pub fn channel_apply_distortion(c: &mut Cpu, index: u32, amount: u32) -> R<()> {
    ee_voices_apply(c, index, EE_SET_DISTORTION, amount, None)
}

/// `void SND_ChannelApplyHighpass(int channel, int frequency)` (0x3c3250): as the distortion,
/// with `SND_EeVoiceSetHighpass`.
pub fn channel_apply_highpass(c: &mut Cpu, index: u32, frequency: u32) -> R<()> {
    ee_voices_apply(c, index, EE_SET_HIGHPASS, frequency, None)
}

/// `int SND_ChannelStartStreamVoices(?, int entry, int stretch, int distortion, int lowpass, int
/// highpass, u8* params, StartDesc* desc)` (0x3ce1b0): start the stream voices of channel
/// `entry`. Nothing for a channel that is done (flag 8) or not an EE channel (flag 4 missing);
/// otherwise each voice is started with `SND_EeVoiceStart` (the priority byte of `desc`, the byte
/// at `params + 3`, the word at `desc + 0x18 + 4 * i`, the channel's EE parameter (`frames`),
/// and the stack words `-1, -1, 0, 0, priority, i`), the channel parameters are applied on the
/// first voice (pitch, pan, send, time stretch, distortion, low and high pass), and every voice
/// is activated. Returns 0.
#[allow(clippy::too_many_arguments)]
pub fn channel_start_stream_voices(
    c: &mut Cpu,
    index: u32,
    stretch: u32,
    distortion: u32,
    lowpass: u32,
    highpass: u32,
    stream_params: u32,
    desc: u32,
) -> R<()> {
    let ch = chan(c, index);
    let flags = ch.render_flags as u32;
    if flags & F_SPU != 0 || flags & F_EE == 0 {
        return Ok(());
    }
    if ch.voice_count != 0 {
        lend(c, 0x30, |c, s| -> R<()> {
            let mut i = 0u32;
            let mut ch = ch;
            while i < ch.voice_count as u32 {
                let n = ch.voice_count as u32;
                let priority = rd8(c, desc.wrapping_add(7));
                let local = ee_local(c, voice(&ch, i) as u32);
                let offset = rd32(c, desc.wrapping_add(0x18 + 4 * i));
                let byte3 = rd8(c, stream_params.wrapping_add(3));
                wr32(c, s, u32::MAX);
                wr32(c, s + 0x8, u32::MAX);
                wr32(c, s + 0x10, 0);
                wr32(c, s + 0x18, 0);
                wr32(c, s + 0x20, priority);
                wr32(c, s + 0x28, i);
                c.g[T0][0] = u64::MAX;
                c.g[T1][0] = sx(offset);
                c.g[T2][0] = sx(n);
                c.g[T3][0] = sx(ch.frames);
                gcall(c, EE_VOICE_START, [local, byte3, 0, 0])?;
                ch = chan(c, index);
                i += 1;
            }
            Ok(())
        })?;
    }
    apply_and_activate(c, index, stretch, distortion, lowpass, highpass)
}

// --- Effect groups. ----------------------------------------------------------------------------

/// `void SND_ApplyGroupEffect(int effect)` (0x3c35f8): under the sound lock, apply the effect a
/// sound group asks for: 8 sets the SPU reverb mode from the kind-8 record's mode, 0x100 sends
/// the kind-0x100 record's level to the IOP, 4 rebuilds the EE effect from the kind-4 record's
/// data when its bus type (`mode`) is 1 and the IOP route (`+0x42`) is off, else disables the
/// EE effect (clearing its active flag first when the IOP route is off).
pub fn apply_group_effect(c: &mut Cpu, effect: u32) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    if effect == 8 {
        let mode = snd(c).driver.fx[2].mode as i32;
        call_set_spu_reverb_mode(c, mode as u32)?;
    } else if effect == 0x100 {
        let level = snd(c).driver.fx[1].mode as i32;
        crate::snd_fx::call_iop_set_effect(c, level as u32)?;
    } else if effect == 4 {
        let bus = snd(c).driver.fx[0];
        let route = route_main_fx_to_iop(c);
        if bus.mode == 1 && route == 0 {
            let rate = output_rate(c);
            crate::snd_ee::call_fx_load(c, rate, bus.data)?;
        } else {
            if route == 0 {
                wr32(c, FX_ACTIVE, 0);
            }
            gcall(c, EE_FX_DISABLE, NO_ARGS)?;
        }
    }
    gcall(c, UNLOCK, NO_ARGS)?;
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

fn a_channel_apply_pitch(c: &mut Cpu) {
    adapt(c, e_channel_apply_pitch)
}

fn e_channel_apply_pitch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_apply_pitch(c, a.w(0))?))
}

fn a_cents_to_pitch(c: &mut Cpu) {
    adapt(c, e_cents_to_pitch)
}

fn e_cents_to_pitch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cents_to_pitch(c, a.w(0) as i32)))
}

fn a_channel_apply_volume(c: &mut Cpu) {
    adapt(c, e_channel_apply_volume)
}

fn e_channel_apply_volume(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_volume(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_channel_apply_pan(c: &mut Cpu) {
    adapt(c, e_channel_apply_pan)
}

fn e_channel_apply_pan(c: &mut Cpu, a: &Args) -> Done {
    channel_apply_pan(c, a.w(0))?;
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

fn a_channel_start_stream_voices(c: &mut Cpu) {
    adapt(c, e_channel_start_stream_voices)
}

fn e_channel_start_stream_voices(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        channel_start_stream_voices(c, a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6), a.w(7))
            .map(|_| 0)?,
    ))
}

fn a_init_pan_tables(c: &mut Cpu) {
    adapt(c, e_init_pan_tables)
}

fn e_init_pan_tables(c: &mut Cpu, _: &Args) -> Done {
    init_pan_tables(c)?;
    Ok(Out::VOID)
}

fn a_apply_group_effect(c: &mut Cpu) {
    adapt(c, e_apply_group_effect)
}

fn e_apply_group_effect(c: &mut Cpu, a: &Args) -> Done {
    apply_group_effect(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Direct calls. -----------------------------------------------------------------------------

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

/// The guest entry points of this file and their adapters.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003c_25e0, a_channel_apply_pitch, "SND_ChannelApplyPitch"),
    (
        0x003c_2a50,
        a_channel_apply_volume,
        "SND_ChannelApplyVolume",
    ),
    (0x003c_3500, a_set_spu_reverb_mode, "SND_SetSpuReverbMode"),
    (0x003c_36c8, a_set_spu_fx_volume, "SND_SetSpuFxVolume"),
    (0x003b_a888, a_cents_to_pitch, "SND_CentsToPitch"),
    (0x003c_38e0, a_channel_apply_pan, "SND_ChannelApplyPan"),
    (0x003b_c4c0, a_get_pan_gains, "SND_GetPanGains"),
    (
        0x003c_3ee0,
        a_channel_start_voices,
        "SND_ChannelStartVoices",
    ),
    (0x003c_2440, a_channel_stop_voices, "SND_ChannelStopVoices"),
    (0x003c_27e0, a_channel_apply_send, "SND_ChannelApplySend"),
    (
        0x003c_2ec8,
        a_channel_apply_fx_enable,
        "SND_ChannelApplyFxEnable",
    ),
    (0x003b_8218, a_get_fx_params, "SND_GetFxParams"),
    (0x003b_a740, a_channel_calc_send, "SND_ChannelCalcSend"),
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
        0x003c_e1b0,
        a_channel_start_stream_voices,
        "SND_ChannelStartStreamVoices",
    ),
    (0x003b_c0b0, a_init_pan_tables, "SND_InitPanTables"),
    (0x003c_35f8, a_apply_group_effect, "SND_ApplyGroupEffect"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snd::state::FxRecord;

    /// A machine with `n` default channels and the voice parameter table at `PARAMS`.
    const PARAMS: u32 = 0x0010_0000;

    fn machine(n: usize) -> Box<Cpu> {
        let mut c = Cpu::detached();
        snd(&mut c).channels = vec![Channel::default(); n];
        c.sw(SYNC + SY_PARAMS, PARAMS as u64);
        c
    }

    #[test]
    fn pitch_product_is_the_rate_ratio_times_the_scale() {
        let ch = Channel {
            sample_rate: 24000,
            final_pitch: 0x1000,
            ..Channel::default()
        };
        // 24000 / 48000 in 4.12 is 0x800, times 0x1000.
        assert_eq!(pitch_product(&ch, 48000), 0x800 * 0x1000);
        // A zero rate answers as `div` does: -1 for a non-negative dividend.
        assert_eq!(pitch_product(&ch, 0), (-1i32 as u32).wrapping_mul(0x1000));
    }

    #[test]
    fn cents_to_pitch_doubles_and_halves_per_octave() {
        let mut c = Cpu::detached();
        // The fraction table reads 0 in an empty image.
        assert_eq!(cents_to_pitch(&mut c, 0), 0x1000);
        assert_eq!(cents_to_pitch(&mut c, 1200), 0x2000);
        assert_eq!(cents_to_pitch(&mut c, 2400), 0x4000);
        assert_eq!(cents_to_pitch(&mut c, -1200), 0x800);
    }

    #[test]
    fn pan_byte_rounds_half_away_and_keeps_the_high_byte() {
        assert_eq!(pan_byte(FpuF32::ONE) & 0xff, 0xff);
        assert_eq!(pan_byte(FpuF32::ZERO), 0);
        // -1.0 * 65535 - 0.5 truncates to -65535; >> 8 is -256.
        assert_eq!(pan_byte(FpuF32(0xbf80_0000)), (-256i32) as u32);
    }

    #[test]
    fn pan_layout_follows_the_speaker_and_voice_counts() {
        assert_eq!(pan_layout(5, 0, 6, false), 1);
        assert_eq!(pan_layout(5, 0, 5, false), 0);
        assert_eq!(pan_layout(4, 0, 5, false), 2);
        assert_eq!(pan_layout(4, 1, 3, false), 0);
        assert_eq!(pan_layout(2, 0, 6, true), 1);
        assert_eq!(pan_layout(2, 0, 5, false), 3);
        assert_eq!(pan_layout(2, 0, 4, false), 5);
        assert_eq!(pan_layout(2, 0, 2, false), 0);
        assert_eq!(pan_layout(6, 1, 6, false), 0);
    }

    #[test]
    fn fx_records_follow_the_kinds_and_buses() {
        assert_eq!(fx_record(0, 0x4), Some(0));
        assert_eq!(fx_record(0, 0x100), Some(1));
        assert_eq!(fx_record(0, 0x8 | 0x40), Some(2));
        assert_eq!(fx_record(1, 0x4), Some(1));
        assert_eq!(fx_record(0, 0x40), None);
        assert_eq!(get_fx_params(0, 0x8), 0x0050_ab08);
        assert_eq!(get_fx_params(1, 0x4), 0x0050_aaf4);
        assert_eq!(get_fx_params(0, 0x40), 0);
    }

    #[test]
    fn calc_send_multiplies_the_levels() {
        let mut c = machine(2);
        snd(&mut c).driver.fx[2] = FxRecord {
            send_level: 64,
            ..FxRecord::default()
        };
        snd(&mut c).channels[1] = Channel {
            render_flags: 0x8,
            prog_fx_level: -100,
            fx_send_level: 50,
            ..Channel::default()
        };
        channel_calc_send(&mut c, 0, 1).unwrap();
        // -100 * 50 * 64 >> 6.
        assert_eq!(snd(&mut c).channels[1].fx_send, -5000);
    }

    #[test]
    fn spu_pitch_goes_to_each_voice_parameter_block() {
        let mut c = machine(1);
        snd(&mut c).channels[0] = Channel {
            render_flags: 0x8,
            voice_count: 2,
            voices: [3, 7, 0, 0, 0, 0],
            sample_rate: 48000,
            final_pitch: 0x2000,
            ..Channel::default()
        };
        channel_apply_pitch(&mut c, 0).unwrap();
        // 0x1000 * 0x2000 >> 12 = 0x2000.
        assert_eq!(c.lhu(PARAMS + (3 << 3) + 0x24) as u32, 0x2000);
        assert_eq!(c.lhu(PARAMS + (7 << 3) + 0x24) as u32, 0x2000);
        // Above 0x3fff the rate clamps.
        snd(&mut c).channels[0].final_pitch = 0x8000;
        channel_apply_pitch(&mut c, 0).unwrap();
        assert_eq!(c.lhu(PARAMS + (3 << 3) + 0x24) as u32, 0x3fff);
    }

    #[test]
    fn spu_fx_volume_scales_the_kind_8_pan_pair() {
        let mut c = machine(0);
        snd(&mut c).driver.fx[2].pan = [FpuF32::ONE, FpuF32(0xbf80_0000)];
        set_spu_fx_volume(&mut c, 0x4);
        assert_eq!(c.lhu(PARAMS + 0x14), 0);
        set_spu_fx_volume(&mut c, 0x8);
        assert_eq!(c.lhu(PARAMS + 0x14) as u16, 32767);
        assert_eq!(c.lhu(PARAMS + 0x16) as u16, (-32767i16) as u16);
    }

    #[test]
    fn spu_send_switch_sets_and_clears_the_mask_bits() {
        let mut c = machine(1);
        snd(&mut c).channels[0] = Channel {
            render_flags: 0x8,
            voice_count: 2,
            voices: [1, 5, 0, 0, 0, 0],
            fx_send: 3,
            dry_level: 0,
            ..Channel::default()
        };
        c.sd(PARAMS + MASK_FX, u64::MAX);
        channel_apply_send(&mut c, 0, 0).unwrap();
        assert_eq!(c.ld(PARAMS + MASK_SEND), (1 << 1) | (1 << 5));
        channel_apply_fx_enable(&mut c, 0).unwrap();
        assert_eq!(c.ld(PARAMS + MASK_FX), !((1u64 << 1) | (1 << 5)));
    }

    #[test]
    fn pan_gains_read_one_row_per_output_channel() {
        let mut c = Cpu::detached();
        crate::snd_state::with_set(&mut c, |s| s.output_channels = 2);
        snd(&mut c).driver.pan_rows = [0x0010_0000, 0x0010_0100, 0, 0, 0, 0];
        c.sb(0x0010_0000 + 0x12, 255);
        c.sb(0x0010_0100 + 0x12, 0);
        get_pan_gains(&mut c, 0x1234, 0x0010_0200);
        assert_eq!(c.lw(0x0010_0200) as u32, FpuF32::ONE.0);
        assert_eq!(c.lw(0x0010_0204) as u32, 0);
    }
}
