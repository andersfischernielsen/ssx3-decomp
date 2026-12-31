//! The SND library's play path over the typed channel state (`docs/porting/sound-native.md`,
//! the channel layer): the random generator, the driver tick and its channel stepping, the voice
//! release scan, the volume and fade setters, the voice allocator and the patch player
//! (`SND_Play` -> `SND_PlayPatch` -> `SND_ParsePatch` / `SND_PlayPatchVoices` ->
//! `SND_AllocVoices`).
//!
//! The channel table, the bank table and the driver scalars are [`SndState`] fields
//! ([`snd`]): a channel pointer is its index, a bank slot pointer its bank handle. What stays
//! guest memory: `SYNC` (the IOP status table and the seen-key slots of the release scan), the
//! bank images (patch headers, envelopes, the MIDI volume table, the random seed table), the
//! play options (`SNDPLAYOPTS`) and the patch header record the player parses into (lent below
//! `sp`, because `SND_ParseNextTag`, `SND_FireEvents` and `SND_ChannelStartVoices` read it at
//! its guest layout).
//!
//! The functions of this file call each other directly (the old bodies went through their
//! addresses: `SND_Random`, `SND_AllocVoices`, `SND_PlayPatchVoices`, `SND_NextHandleSerial`,
//! `SND_PlayPatch`, `SND_TickStub`); calls into the other SND files go through their `call_*`
//! wrappers. The guest pointers these used to pass each other for their out-values (the voice
//! range pair, the group cursor, the handle word, the parse cursor) are Rust values; the guest
//! entry points keep their pointer arguments and convert at the adapter.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::snd::state::{Channel, snd};
use crate::snd_state::{
    output_channels, read_set, render_mode, spdif_mode, voices_iop, voices_spu,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// Callees, fields and data of the functions below.
mod k {
    // Guest data.
    /// The second block (`SNDDRV_state`, `0x510000 - 0x5300`).
    pub const SYNC: u32 = 0x0050_ad00;
    /// The voice parameter table pointer, also the status table the IOP fills (keys at `+0x20`
    /// for the SPU voices, 8 bytes a voice; at `+0x1a0` for the IOP voices, 16 bytes a voice).
    pub const SY_PARAMS: u32 = 0xcb0;
    /// Last key seen per voice of each group (8-byte slots: key, remaining).
    pub const SEEN_A: u32 = 0x83c;
    pub const SEEN_B: u32 = 0x9bc;
    pub const KEY_A: u32 = 0x20;
    pub const KEY_B: u32 = 0x1a0;
    /// Output mode 2: the mirror voice of voice `v` is `v + 0x18`.
    pub const MIRROR: u32 = 0x18;
    /// The default envelope (`snddefaultenvelope`).
    pub const DEFAULT_ENVELOPE: u32 = 0x0044_c580;
    /// `u16[128]`: the MIDI value to volume / azimuth table.
    pub const MIDI_TABLE: u32 = 0x0044_c590;
    /// `u32[6]`: the initial words of the random generator.
    pub const RANDOM_SEED_TABLE: u32 = 0x0044_c690;

    /// Voice group request fields (the patch header): the wanted capability bits and the byte
    /// that lets 0x80 groups in.
    pub const RQ_FLAGS: u32 = 0x18;
    pub const RQ_B3: u32 = 0x3;

    /// Tag stream fields (`SND_ParseNextTag`): the read pointer, the tag, its value (payloads up
    /// to 4 bytes), the payload pointer and length.
    pub const TG_P: u32 = 0x0;
    pub const TG_TAG: u32 = 0x4;
    pub const TG_VALUE: u32 = 0x8;
    pub const TG_PAYLOAD: u32 = 0xc;
    pub const TG_LEN: u32 = 0x10;
    /// The bytes of the tag record.
    pub const TG_SIZE: u32 = 0x20;

    // Patch header (`SNDIPATCHHEADER`, guest) fields.
    pub const H_SIZE: u32 = 0xd0;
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

    // Play options (`SNDPLAYOPTS`, guest).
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

    // Bank image header (guest).
    pub const B_NUM_PATCHES: u32 = 0x06;
}

/// Render flag: SPU voices.
const F_SPU: u32 = 0x8;
/// Render flag: IOP DSP voices.
const F_IOP: u32 = 0x100;
/// Render flag: EE software mixer voices.
const F_EE: u32 = 0x4;

/// The voices a handle can have (`CHANPUB.voices[6]`, `sndvoicereserved[6]`).
const MAX_VOICES: usize = 6;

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

/// A random remainder as the divider gives it (`divu`: a zero divisor leaves the dividend).
fn urem(n: u32, d: u32) -> u32 {
    if d == 0 { n } else { n % d }
}

/// A halt: the machine stops with a message; the caller returns at once.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

/// A copy of channel `index`.
fn chan(c: &mut Cpu, index: u32) -> Channel {
    snd(c).channels[index as usize]
}

/// Channel `index`, to change (a short borrow: no call that takes `c` while it is held).
fn chan_mut(c: &mut Cpu, index: u32) -> &mut Channel {
    &mut snd(c).channels[index as usize]
}

/// The halfword at `+4 + 2 * j` of a channel (`lh`): `voices[j]`, and past the six voices the
/// following bytes of the record, as the old code read them for a malformed voice count.
fn voice_at(ch: &Channel, j: u32) -> i16 {
    match ch.voices.get(j as usize) {
        Some(v) => *v,
        None => ch.half(4u32.wrapping_add(j.wrapping_mul(2))) as i16,
    }
}

/// One step of an LFO position: `pos + 1`, back to 0 at the length (both bytes).
fn step_lfo(pos: u8, len: u8) -> u8 {
    let next = pos.wrapping_add(1);
    if next >= len { 0 } else { next }
}

/// The adapter's return of a fallible function with a result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Random numbers. ---------------------------------------------------------------------------

/// One step of the 192-bit counter-and-carry generator: word 5 counts, words 4..1 accumulate
/// with carries, word 0 is the result (plus the carry chain's increment when the counter
/// wrapped). Returns the new words and the result.
fn random_step(s: [u32; 6]) -> ([u32; 6], u32) {
    let [s0, s1, s2, s3, s4, s5] = s;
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
    if n == 0 {
        w4 = w4.wrapping_add(1);
        if w4 == 0 {
            w3 = w3.wrapping_add(1);
            if w3 == 0 {
                w2 = w2.wrapping_add(1);
                if w2 == 0 {
                    w1 = w1.wrapping_add(1);
                    if w1 == 0 {
                        result = sum.wrapping_add(1);
                    }
                }
            }
        }
    }
    ([result, w1, w2, w3, w4, n], result)
}

/// `uint SND_Random(void)` (0x3bc5c8): the 192-bit counter-and-carry generator over the six
/// words of `SNDIrandseed` ([`random_step`]); returns the new word 0.
pub fn random(c: &mut Cpu) -> u32 {
    let d = &mut snd(c).driver;
    let (words, result) = random_step(d.random);
    d.random = words;
    result
}

/// `void SND_RandomSeed(unsigned seed)` (0x3bc588): state word `i` of the random generator is
/// the initial word `i` (the image's table at 0x44c690) plus `seed` (six words).
pub fn random_seed(c: &mut Cpu, seed: u32) {
    let mut words = [0u32; 6];
    for (i, w) in words.iter_mut().enumerate() {
        *w = rd32(c, k::RANDOM_SEED_TABLE + 4 * i as u32).wrapping_add(seed);
    }
    snd(c).driver.random = words;
}

/// `int SND_RandomRange(int range)` (0x3c72a0): a random value in about `[-range, range)`:
/// `range` is clamped to `0..=0x10000`, then `((SND_Random() & 0x7fff) - 0x4000) * range >> 14`.
pub fn random_range(c: &mut Cpu, range: i32) -> i32 {
    let range = range.clamp(0, 0x10000);
    let r = random(c);
    (((r & 0x7fff) as i32) - 0x4000).wrapping_mul(range) >> 14
}

// --- Voice ranges and groups. ------------------------------------------------------------------

/// The voice range `[lo, hi)` of a render kind: SPU (8) `[0, spu voices)`, IOP DSP (0x100) the
/// voices after them, EE software mixer (4) the voices after both up to the channel count (a
/// signed halfword); `None` for any other kind.
pub fn group_voice_range(c: &mut Cpu, group: u32) -> Option<(u32, u32)> {
    let spu = voices_spu(c);
    let iop = voices_iop(c);
    if group & F_SPU != 0 {
        Some((0, spu))
    } else if group & F_IOP != 0 {
        Some((spu, spu.wrapping_add(iop)))
    } else if group & F_EE != 0 {
        let total = snd(c).driver.channel_count as i32 as u32;
        Some((spu.wrapping_add(iop), total))
    } else {
        None
    }
}

/// `void SND_GetGroupVoiceRange(int group, int* lo, int* hi)` (0x3c0c18): [`group_voice_range`]
/// into the two guest words; any other kind leaves them alone.
pub fn get_group_voice_range(c: &mut Cpu, group: u32, lo: u32, hi: u32) {
    if let Some((l, h)) = group_voice_range(c, group) {
        wr32(c, lo, l);
        wr32(c, hi, h);
    }
}

/// [`next_voice_group`] with the cursor in a Rust value: walk the voice group table from
/// `*idx`, returning the first group mask that matches the request `req` (a patch header: the
/// 0x71c type bits of its render mode, then the 0xe0 bits; groups with 0x80 only when its byte
/// 3 is 1) and moving `*idx` past it; 0 when the table is exhausted (`*idx` then past the end).
pub fn next_voice_group_in(c: &mut Cpu, idx: &mut u32, req: u32) -> u32 {
    let count = |c: &mut Cpu| read_set(c, |s| s.num_render_modes) as i32;
    if (*idx as i32) >= count(c) {
        return 0;
    }
    loop {
        let flags = rd16(c, req + k::RQ_FLAGS);
        let group = render_mode(c, *idx);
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
                let v = flags & group & 0xe0;
                found |= v;
                if v == 0 {
                    found = 0;
                    ok = false;
                }
            }
        }
        if ok && rds8(c, req + k::RQ_B3) != 1 && found & 0x80 != 0 {
            found = 0;
            ok = false;
        }
        *idx = idx.wrapping_add(1);
        if ok && found != 0 {
            return found;
        }
        if (*idx as i32) >= count(c) {
            return 0;
        }
    }
}

/// `int SND_NextVoiceGroup(int* idx, Request* e)` (0x3c6158): [`next_voice_group_in`] with the
/// cursor in the guest word `idx_ptr`.
pub fn next_voice_group(c: &mut Cpu, idx_ptr: u32, req: u32) -> u32 {
    let mut idx = rd32(c, idx_ptr);
    let found = next_voice_group_in(c, &mut idx, req);
    wr32(c, idx_ptr, idx);
    found
}

// --- The driver tick. --------------------------------------------------------------------------

/// One channel of [`tick`] (`index`): an allocated channel with a live handle steps its pitch
/// LFO (re-pitching), its volume LFO, the volume sweep toward its target (a negative sweep
/// stops the voice) and the envelope (the level ramps by its step; at the end of a segment the
/// next one is loaded from the bank image, or the voice is stopped after the last one); a
/// channel whose volume inputs moved gets its volume recomputed and applied.
fn tick_channel(c: &mut Cpu, index: u32) -> R<()> {
    let ch = chan(c, index);
    if ch.status != Channel::STATUS_PLAYING || ch.handle < 0 {
        return Ok(());
    }
    // Pitch LFO: step its position (wrapping at the length) and re-pitch.
    if ch.pitch_lfo != 0 {
        let s = chan_mut(c, index);
        s.pitch_lfo_pos = step_lfo(s.pitch_lfo_pos, s.pitch_lfo_len);
        s.pitch_cache = 0;
        crate::snd_handles::call_channel_calc_pitch(c, index)?;
        crate::snd::call_channel_apply_pitch(c, index)?;
    }
    // Volume LFO: step its position; `dirty` = the volume changed.
    let mut dirty = false;
    let s = chan_mut(c, index);
    if s.vol_lfo != 0 {
        s.vol_lfo_pos = step_lfo(s.vol_lfo_pos, s.vol_lfo_len);
        dirty = true;
    }
    // Sweep toward the target; a negative sweep stops.
    let step = s.fade_step;
    if step != 0 {
        let now = s.volume.wrapping_add(step);
        dirty = true;
        s.volume = now;
        let target = s.fade_target;
        let short = if step < 0 { target < now } else { now < target };
        if !short {
            // Target reached: snap and end the sweep.
            s.volume = target;
            s.fade_step = 0;
        }
        if s.volume < 0 {
            let handle = s.handle as u32;
            crate::snd_handles::call_stop(c, handle)?;
            return Ok(());
        }
    }
    // Envelope: count the segment down and ramp the level.
    s.env_ticks = s.env_ticks.wrapping_sub(1);
    if s.env_step != 0 {
        s.env_level = s.env_level.wrapping_add(s.env_step);
        dirty = true;
    }
    if s.env_ticks == 0 {
        // Segment over: the next one, or stop after the last.
        let segment = s.env_segment.wrapping_add(1);
        s.env_segment = segment;
        if segment >= s.env_segments {
            let handle = s.handle as u32;
            crate::snd_handles::call_stop(c, handle)?;
            return Ok(());
        }
        // Load the segment (bank image): {ticks (negative: forever), level << 16}; the step
        // spreads the level change over the ticks.
        let entry = s.envelope.wrapping_add((segment as i32 as u32) << 3);
        let seg_ticks = rd32(c, entry) as i32;
        let target = rd32(c, entry + 4);
        let s = chan_mut(c, index);
        s.env_ticks = if seg_ticks < 0 {
            0x7fff_ffff
        } else {
            seg_ticks
        };
        let change = (target << 16).wrapping_sub(s.env_level as u32);
        s.env_step = div_i32(change as i32, s.env_ticks);
    }
    // Volume inputs moved: recompute and apply.
    if !dirty {
        return Ok(());
    }
    crate::snd_handles::call_channel_calc_volume(c, index)?;
    if chan(c, index).handle < 0 {
        return Ok(());
    }
    crate::snd::call_channel_apply_volume(c, index)?;
    Ok(())
}

/// `void SND_Tick(void)` (0x3b55f0): the sound driver's tick. Counts the tick, runs the tick
/// stub (`SND_TickStub`, nothing) and the registered tick callbacks (guest functions; the count
/// is re-read after each), then steps every channel ([`tick_channel`]; the count is re-read
/// after each).
pub fn tick(c: &mut Cpu) -> R<()> {
    let d = &mut snd(c).driver;
    d.audio_tick = d.audio_tick.wrapping_add(1);
    crate::snd::tick_stub();
    if snd(c).driver.tick_callback_count > 0 {
        let mut i = 0usize;
        loop {
            let callback = snd(c).driver.tick_callbacks[i];
            gcall(c, callback, NO_ARGS)?;
            i += 1;
            if i as i32 >= snd(c).driver.tick_callback_count as i32 {
                break;
            }
        }
    }
    if snd(c).driver.channel_count > 0 {
        let mut i = 0u32;
        loop {
            tick_channel(c, i)?;
            i += 1;
            if i as i32 >= snd(c).driver.channel_count as i32 {
                break;
            }
        }
    }
    Ok(())
}

// --- Voice release. ----------------------------------------------------------------------------

/// `void SND_ReleaseFinishedVoices(void)` (0x3c1298): walks both channel groups of the SND
/// driver and releases the voices of every channel whose hardware voice has finished. For each
/// channel with a non-zero key in the IOP status table (guest, `SYNC`) and no master (`master
/// == -1`):
///
/// - first group: when the key changed since last time, the remaining count is reloaded from
///   the key's low 23 bits; when it is zero, each of the channel's voices gets its status key
///   cleared and `SND_ChannelRelease(voice)` (in output mode 2 the mirror voice `+0x18` too);
/// - second group (channels after the first group's, status slots from 0): when the key
///   changed, the remaining word is cleared; when it is -1, each voice's status key is cleared
///   and `SND_ChannelRelease(voice)`.
pub fn release_finished_voices(c: &mut Cpu) -> R<()> {
    let status_table = |c: &mut Cpu| rd32(c, k::SYNC + k::SY_PARAMS);
    // First group.
    if voices_spu(c) != 0 {
        let mut i = 0u32;
        loop {
            let status = status_table(c);
            let key = rd32(c, status.wrapping_add(i << 3).wrapping_add(k::KEY_A));
            if key != 0 && chan(c, i).master == -1 {
                let seen = k::SYNC + k::SEEN_A + (i << 3);
                if rd32(c, seen) != key {
                    wr32(c, seen + 4, key & 0x7f_ffff);
                }
                if rd32(c, seen + 4) == 0 {
                    let mut j = 0u32;
                    while j < chan(c, i).voice_count as u32 {
                        let voice = voice_at(&chan(c, i), j) as i32 as u32;
                        let status = status_table(c);
                        let entry = status.wrapping_add(voice << 3);
                        wr32(c, entry.wrapping_add(k::KEY_A), 0);
                        crate::snd_handles::call_channel_release(c, voice)?;
                        if spdif_mode(c) == 2 {
                            let status = status_table(c);
                            let twin = voice.wrapping_add(k::MIRROR) << 3;
                            wr32(c, status.wrapping_add(twin).wrapping_add(k::KEY_A), 0);
                        }
                        j += 1;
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
            let status = status_table(c);
            let key = rd32(c, status.wrapping_add(i << 4).wrapping_add(k::KEY_B));
            let spu = voices_spu(c);
            if key != 0 && chan(c, i.wrapping_add(spu)).master == -1 {
                let seen = k::SYNC + k::SEEN_B + (i << 3);
                if rd32(c, seen) != key {
                    wr32(c, seen + 4, 0);
                }
                if rd32(c, seen + 4) == u32::MAX {
                    let mut j = 0u32;
                    loop {
                        let first = voices_spu(c);
                        let ch = chan(c, i.wrapping_add(first));
                        if j >= ch.voice_count as u32 {
                            break;
                        }
                        let voice = voice_at(&ch, j) as i32 as u32;
                        let status = status_table(c);
                        let entry = status.wrapping_add(voice.wrapping_sub(first) << 4);
                        wr32(c, entry.wrapping_add(k::KEY_B), 0);
                        crate::snd_handles::call_channel_release(c, voice)?;
                        j += 1;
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

/// `void SND_IopReleaseChannelCallback(int index)` (0x3c0be8): release the channel `index`
/// shifted by the two voice bases (the IOP calls back with a slot number).
pub fn iop_release_channel_callback(c: &mut Cpu, index: u32) -> R<()> {
    let base_b = voices_spu(c);
    let base_a = voices_iop(c);
    crate::snd_handles::call_channel_release(c, index.wrapping_add(base_b).wrapping_add(base_a))?;
    Ok(())
}

// --- Volume and fades. -------------------------------------------------------------------------

/// `int SND_SetVolume(int handle, unsigned volume)` (0x3b85f0): set the volume of every voice
/// channel of a handle (`volume << 16`), recompute and apply it (and the effect send where the
/// channel has one). Returns the handle's first channel (or the error from
/// `SND_HandleToChannel`), but 0 at once when a channel already has this volume (the rest are
/// not visited). The walk's cursor is an in/out word of `SND_NextHandleChannel` (lent).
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
        let volume = (volume << 16) as i32;
        loop {
            let index = rd32(c, cursor);
            let s = chan_mut(c, index);
            s.fade_step = 0;
            if s.volume == volume {
                return Ok(0);
            }
            s.volume = volume;
            crate::snd_handles::call_channel_calc_volume(c, index)?;
            let now = rd32(c, cursor);
            crate::snd::call_channel_apply_volume(c, now)?;
            let ch = chan(c, index);
            if ch.fx_send > 0 {
                crate::snd::call_channel_apply_send(c, ch.voices[0] as i32 as u32, 0)?;
            }
            if crate::snd_handles::call_next_handle_channel(c, first, cursor)? == 0 {
                return Ok(first);
            }
        }
    })
}

/// `short SND_GetVolume(int handle)` (0x3b86c0): the volume of the channel playing `handle`
/// (the high half of its programmed volume), or -8 when the handle is not playing.
pub fn get_volume(c: &mut Cpu, handle: u32) -> R<u32> {
    let channel = crate::snd_handles::call_handle_to_channel(c, handle)?;
    if (channel as i32) < 0 {
        return Ok(-8i32 as u32);
    }
    Ok(chan(c, channel).volume_hi() as i32 as u32)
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
            let s = chan_mut(c, index);
            let current = s.volume as u32;
            s.fade_target = target as i32;
            s.fade_step = div_i32(target.wrapping_sub(current) as i32, frames);
        }
        Ok(first)
    })
}

/// `u16 SND_MidiToVolume(int midi)` (0x3bc570): `table[midi]` (the image's table; no range
/// check).
pub fn midi_to_volume(c: &mut Cpu, midi: i32) -> u32 {
    rd16(c, k::MIDI_TABLE.wrapping_add((midi as u32) << 1))
}

// --- Voice allocation. -------------------------------------------------------------------------

/// `int SND_IsVoiceReserved(int voice, int count)` (0x3ba078): 1 if `voice` is among the first
/// `count` entries of the reserved voice table (`sndvoicereserved`), else 0. A count past the
/// six entries looks at the six (the old code read the words after the table).
pub fn is_voice_reserved(c: &mut Cpu, voice: i32, count: i32) -> u32 {
    let reserved = snd(c).driver.reserved_voices;
    reserved
        .iter()
        .take(count.max(0) as usize)
        .any(|&v| v as i32 == voice) as u32
}

/// `int SND_ChannelFindMaxVoice(int channel, int count)` (0x3c6580): the index of the voice with
/// the highest (non-negative) priority among the first `count` voice halfwords of the channel
/// (`voices[]`), the first on ties; -1 if there is none.
pub fn channel_find_max_voice(c: &mut Cpu, channel: u32, count: i32) -> i32 {
    let mut best = -1i32;
    let mut found = -1i32;
    if count > 0 {
        let ch = chan(c, channel);
        for i in 0..count {
            let p = voice_at(&ch, i as u32) as i32;
            if best < p {
                best = p;
                found = i;
            }
        }
    }
    found
}

/// [`alloc_voices`] with the handle as a value: pick `n` voices in `[lo, hi)` (see there).
/// Returns the first voice and the handle, or `None` (-9) when not all `n` were found. `out`
/// is the guest word the guest entry point stores the handle in, at the point the old body did
/// (before the stolen voices are stopped); typed callers pass `None`.
pub fn alloc_voices_in(
    c: &mut Cpu,
    n: i32,
    tag: i32,
    lo: i32,
    hi: i32,
    out: Option<u32>,
) -> R<Option<(i32, u32)>> {
    if n > MAX_VOICES as i32 {
        return Err(halt(c, "SND_AllocVoices: more than six voices"));
    }
    let n_voices = n.max(0) as usize;
    let d = &mut snd(c).driver;
    d.reserved_voices[..n_voices].fill(-1);
    let serial = d.voice_serial.wrapping_add(0x100);
    d.voice_serial = if (serial as i32) < 0 { 0 } else { serial };
    let mut sel = 0usize;
    // Pass 1: for each of the n, the oldest free voice nobody reserved.
    for _ in 0..n_voices {
        let mut best = -1i32;
        let mut key = u32::MAX;
        for v in lo..hi {
            let ch = chan(c, v as u32);
            if ch.status == Channel::STATUS_FREE
                && is_voice_reserved(c, v, sel as i32) == 0
                && ch.start_tick < key
            {
                key = ch.start_tick;
                best = v;
            }
        }
        if best >= 0 {
            snd(c).driver.reserved_voices[sel] = best as i16;
            sel += 1;
        }
    }
    // Pass 2: steal the lowest priority below ours (or at it), the oldest of those.
    if sel < n_voices {
        let mut round = sel;
        while round < n_voices {
            let mut lim = if read_set(c, |s| s.steal_equal_priority_voices) != 0 {
                tag
            } else {
                tag.wrapping_sub(1)
            };
            let mut best = -1i32;
            let mut key = u32::MAX;
            for v in lo..hi {
                if is_voice_reserved(c, v, sel as i32) != 0 {
                    continue;
                }
                let ch = chan(c, v as u32);
                if ch.priority < 0x65 {
                    let priority = ch.priority as i32;
                    if priority < lim {
                        lim = priority;
                        key = ch.start_tick;
                        best = v;
                    } else if priority == lim && ch.start_tick < key {
                        key = ch.start_tick;
                        best = v;
                    }
                }
            }
            if best >= 0 {
                snd(c).driver.reserved_voices[sel] = best as i16;
                sel += 1;
                if sel >= n_voices {
                    break;
                }
            }
            round += 1;
        }
    }
    if sel as i32 == n {
        take_voices(c, sel, tag, out).map(Some)
    } else {
        Ok(None)
    }
}

/// `int SND_AllocVoices(int n, int priority, int* handle, int lo, int hi)` (0x3ba0b0): pick `n`
/// voices in `[lo, hi)`: the oldest free unreserved ones first, then the lowest priority below
/// `priority` (equal with the steal option; priorities above 100 are never stolen), oldest
/// first. With all `n` found, sort them, make the handle (serial `| first voice`, stored in the
/// guest word `out`), stop what the stolen ones played, claim them (in use, start tick,
/// priority) and link them to the first. Returns the first voice, or -9.
pub fn alloc_voices(c: &mut Cpu, n: i32, tag: i32, out: u32, lo: i32, hi: i32) -> R<i32> {
    Ok(match alloc_voices_in(c, n, tag, lo, hi, Some(out))? {
        Some((first, _)) => first,
        None => -9,
    })
}

/// [`alloc_voices`] with all `sel` voices found: sort them, make the handle (stored in `out`
/// when given), stop what the stolen voices played (their master's handle for a linked one),
/// claim them, and link them to the first, which holds the handle and the voice list. Returns
/// the first voice and the handle.
fn take_voices(c: &mut Cpu, sel: usize, tag: i32, out: Option<u32>) -> R<(i32, u32)> {
    let d = &mut snd(c).driver;
    d.reserved_voices[..sel].sort_unstable();
    let selected = d.reserved_voices;
    let handle = d.voice_serial | selected[0] as i32 as u32;
    if let Some(at) = out {
        wr32(c, at, handle);
    }
    for &v in &selected[..sel] {
        let ch = chan(c, v as i32 as u32);
        if ch.status != Channel::STATUS_FREE {
            let h = if ch.handle < 0 {
                chan(c, ch.master as i32 as u32).handle
            } else {
                ch.handle
            };
            crate::snd_handles::call_stop(c, h as u32)?;
        }
        let tick = snd(c).driver.audio_tick;
        let s = chan_mut(c, v as i32 as u32);
        s.status = Channel::STATUS_PLAYING;
        s.start_tick = tick;
        s.priority = tag as u8;
    }
    // The first voice holds the handle and the list; the others point to it.
    let first = selected[0];
    let s = chan_mut(c, first as i32 as u32);
    s.handle = handle as i32;
    s.voices[0] = first;
    s.master = -1;
    for (i, &v) in selected.iter().enumerate().take(sel).skip(1) {
        chan_mut(c, first as i32 as u32).voices[i] = v;
        let s = chan_mut(c, v as i32 as u32);
        s.handle = -1;
        s.master = first;
    }
    Ok((first as i32, handle))
}

/// `u8 SND_NextHandleSerial(void)` (0x3bb0c8): advance the 8-bit patch-key serial (0 is
/// skipped) until no allocated channel carries it, and return it. The old loop retried for
/// ever when every serial was taken: a bound of 1024 tries halts.
pub fn next_handle_serial(c: &mut Cpu) -> R<u32> {
    for _ in 0..0x400 {
        let s = snd(c);
        let mut serial = s.driver.patch_key_serial.wrapping_add(1);
        if serial == 0 {
            serial = 1;
        }
        s.driver.patch_key_serial = serial;
        let count = s.driver.channel_count.max(0) as usize;
        let taken = s.channels[..count]
            .iter()
            .any(|ch| ch.status != Channel::STATUS_FREE && ch.patch_key == serial);
        if !taken {
            return Ok(serial as u32);
        }
    }
    Err(halt(
        c,
        "SND_NextHandleSerial: every handle serial is taken",
    ))
}

// --- Patches. ----------------------------------------------------------------------------------

/// `int SND_InitPatchParams(Patch* p)` (0x3c7218): reset a patch parameter block (guest):
/// volume 0x7f, pan 0x40, range 8, everything else (flags, bytes 2 and 5 to 7, the six halfword
/// and word slots at `+0x0c` / `+0x18` and the two word arrays at `+0x48` / `+0x58`) zero.
/// Returns 0.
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

/// [`parse_patch`] with the stream cursor in a Rust value (`*src`, advanced past the tags).
pub fn parse_patch_in(c: &mut Cpu, src: &mut u32, patch: u32) -> R<u32> {
    // The tag record is lent: `SND_ParseNextTag` fills it at its guest layout.
    lend(c, k::TG_SIZE, |c, rec| {
        let mut offsets = [0u32; MAX_VOICES];
        let start = *src;
        wr32(c, patch.wrapping_add(k::H_TIMBRE), start);
        wr32(c, rec + k::TG_P, start);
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
            if crate::snd::call_parse_next_tag(c, rec)? == 0 {
                break;
            }
            let tag = rd32(c, rec + k::TG_TAG) as i32;
            let value = rd32(c, rec + k::TG_VALUE);
            let payload = rd32(c, rec + k::TG_PAYLOAD);
            if tag < 43 {
                if tag < 0 {
                    return Err(halt(c, "SND_ParsePatch: a negative tag"));
                }
                stc[tag as usize] = value;
                pstc[tag as usize] = payload;
                if tag == 0x14 {
                    // A user-data block: payload and length go on the header's list.
                    let len = rd32(c, rec + k::TG_LEN);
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
                    let size = rd16(c, rec + k::TG_LEN);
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
            offsets[i] = stp[a];
        }
        // Each channel's azimuth: the layout row of the channel count (`srcchancfg3d`) plus the
        // patch's offset (none for a stereo patch on stereo output).
        if (1..=0x7f).contains(&numchan) {
            let n = rds8(c, at(k::H_NUMCHAN));
            if n > MAX_VOICES as i32 {
                // The old code read past the offsets and the layout table.
                return Err(halt(c, "SND_ParsePatch: more than six channels"));
            }
            let stereo = output_channels(c) == 2 && n == 2;
            let row = snd(c).driver.azimuths[(n - 1) as usize];
            for (i, (offset, layout)) in offsets.iter_mut().zip(row).enumerate().take(n as usize) {
                if stereo {
                    *offset = 0;
                }
                wr16(
                    c,
                    at(k::H_AZIMUTH_TABLE + 2 * i as u32),
                    layout.wrapping_add(*offset as u16) as u32,
                );
            }
        }
        *src = rd32(c, rec + k::TG_P);
        Ok(result)
    })
}

/// `int SND_ParsePatch(u8** src, Patch* patch)` (0x3baac0): parse a patch's tag stream
/// (`SND_ParseNextTag`) into the header `patch` (guest). Tags `0..0x2a` and `0x80..0xad` keep
/// their value and payload pointer in tables (preset with the defaults: volume 0x7f, key 0x3c,
/// pan 0x40, one channel, rate 0x5622, ...); tag 0x14 appends its payload to the user-data
/// list, tags 0x98 to 0x9b, 0xa4 and 0xa5 set the six time-stretch data pointers and sizes. The
/// stream ends at 0xff (returns 0) or at the 0xfe marker (returns 1: another timbre follows).
/// Then the tables go into the header fields, each channel's azimuth is the layout table's for
/// the channel count plus the patch's offset (none in stereo output for stereo patches), and
/// `*src` advances past the tags ([`parse_patch_in`]).
pub fn parse_patch(c: &mut Cpu, src: u32, patch: u32) -> R<u32> {
    let mut cursor = rd32(c, src);
    let result = parse_patch_in(c, &mut cursor, patch)?;
    wr32(c, src, cursor);
    Ok(result)
}

/// `int SND_PlayPatchVoices(int bank, int patch_no, u8* base, Note* note, Header* hdr, int key,
/// int velocity, int detune)` (0x3bb140): for each voice group of the timbre `hdr` (guest),
/// allocate its voices and set the channel up (pan to azimuth with the random spread, pitch
/// from key, base key, detune and the random spreads, volume and bend tables, the built-in
/// volume scaled by the velocity, the envelope and its first step, the LFO tables and random
/// phases, the voice list and sends), then start the voices. When starting fails the voices are
/// released and the next group is tried. Returns the handle (-9 when no group started).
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
    let mut handle = -9i32 as u32;
    let mut cursor = 0u32;
    // The voice range keeps its last value for a group of no known kind (none in the game's
    // render modes); the old buffer started uninitialised.
    let (mut lo, mut hi) = (0u32, 0u32);
    loop {
        let group = next_voice_group_in(c, &mut cursor, hdr);
        if group == 0 {
            return Ok(handle as i32);
        }
        if let Some(range) = group_voice_range(c, group) {
            (lo, hi) = range;
        }
        let numchan = rds8(c, h(k::H_NUMCHAN));
        let priority = rds8(c, h(k::H_PRIORITY));
        let voice = match alloc_voices_in(c, numchan, priority, lo as i32, hi as i32, None)? {
            Some((first, new_handle)) => {
                handle = new_handle;
                first as u32
            }
            None => continue,
        };
        // Pan, with a random spread, to the built-in azimuth.
        let rand_pan = rds8(c, h(k::H_RAND_PAN));
        let mut pan = rds8(c, h(k::H_PAN));
        if rand_pan != 0 {
            let r = random_range(c, rand_pan);
            pan = pan.wrapping_add(r).clamp(0, 127);
        }
        let azimuth = midi_to_volume(c, pan);
        chan_mut(c, voice).builtin_azimuth = azimuth as u16;
        // Pitch: the header's, minus 100 cents per key below the base key, plus the shared and
        // the random detune.
        let mut pitch = rd16(c, h(k::H_DETUNE)) as i32;
        pitch = pitch.wrapping_sub(
            rds8(c, h(k::H_BASE_KEY))
                .wrapping_sub(key)
                .wrapping_mul(100),
        );
        if detune != 0 {
            pitch = pitch.wrapping_add(detune);
        }
        chan_mut(c, voice).detune = pitch as i16;
        let rand_detune = rds16(c, h(k::H_RAND_DETUNE));
        if rand_detune != 0 {
            let r = random_range(c, rand_detune);
            let s = chan_mut(c, voice);
            s.detune = (s.detune as u16 as i32).wrapping_add(r) as i16;
        }
        let vol_table = rd32(c, h(k::H_VOL_TABLE));
        let bend_table = rd32(c, h(k::H_BEND_TABLE));
        let s = chan_mut(c, voice);
        s.vol_table = vol_table;
        s.volume = ((note_vol as u32) << 16) as i32;
        s.bend_table = bend_table;
        s.fade_step = 0;
        // Volume, with a random spread, clamped, scaled by the velocity.
        let rand_vol = rds8(c, h(k::H_RAND_VOL));
        let mut vol = rds8(c, h(k::H_VOL));
        if rand_vol != 0 {
            vol = vol.wrapping_add(random_range(c, rand_vol));
        }
        let vol = vol.clamp(0, 127);
        let bend_range = rds8(c, h(k::H_BEND_RANGE)).wrapping_mul(100);
        let s = chan_mut(c, voice);
        s.builtin_vol = div_i32(vol.wrapping_mul(velocity), 127) as i8;
        s.pitch_bend = note_bend as i8;
        s.bend_range = bend_range as i16;
        // The envelope (bank image): its first segment's step.
        let envelope = rd32(c, h(k::H_ENVELOPE));
        let env_vol = rds8(c, h(k::H_INITIAL_ENV_VOL));
        let segments = rd8(c, h(k::H_NUM_ENV));
        let release = rd8(c, h(k::H_RELEASE_ENV));
        let ticks = rd32(c, envelope) as i32;
        let target = rd32(c, envelope.wrapping_add(4));
        let s = chan_mut(c, voice);
        s.envelope = envelope;
        s.env_segment = 0;
        s.env_level = ((env_vol as u32) << 16) as i32;
        s.env_segments = segments as i8;
        s.release_segment = release as i8;
        s.env_ticks = if ticks < 0 { 0x7fff_ffff } else { ticks };
        let change = (target << 16).wrapping_sub(s.env_level as u32);
        s.env_step = div_i32(change as i32, s.env_ticks);
        // The LFO tables and lengths.
        let lfo_vol = rd32(c, h(k::H_LFO_VOL));
        let lfo_pitch = rd32(c, h(k::H_LFO_PITCH));
        let vol_len = rd8(c, h(k::H_LFO_VOL_LEN));
        let pitch_len = rd8(c, h(k::H_LFO_PITCH_LEN));
        let depth = rd16(c, h(k::H_LFO_PITCH_DEPTH));
        let s = chan_mut(c, voice);
        s.vol_lfo = lfo_vol;
        s.pitch_lfo = lfo_pitch;
        s.vol_lfo_len = vol_len as u8;
        s.pitch_lfo_len = pitch_len as u8;
        s.pitch_lfo_depth = depth as i16;
        // LFO phases: random within the lengths.
        let vol_pos = if rds8(c, h(k::H_LFO_VOL_RAND)) == 0 {
            0
        } else {
            let r = random(c);
            urem(r, rds8(c, h(k::H_LFO_VOL_RAND)) as u32)
        };
        chan_mut(c, voice).vol_lfo_pos = vol_pos as u8;
        let pitch_pos = if rd8(c, h(k::H_LFO_PITCH_RAND)) == 0 {
            0
        } else {
            let r = random(c);
            urem(r, rd8(c, h(k::H_LFO_PITCH_LEN)))
        };
        chan_mut(c, voice).pitch_lfo_pos = pitch_pos as u8;
        // The play options.
        let time_mult = rd16(c, n(k::N_TIME_MULT));
        let pitch_mult = rd16(c, n(k::N_PITCH_MULT));
        let s = chan_mut(c, voice);
        s.time_mult = time_mult as u16;
        s.pitch_cache = 0;
        s.prog_pitch = pitch_mult as u16;
        crate::snd_handles::call_channel_calc_pitch(c, voice)?;
        let note_azimuth = rd16(c, n(k::N_AZIMUTH));
        let elevation = rd16(c, n(k::N_ELEVATION));
        let sustain_end = rd32(c, h(k::H_SUSTAIN_END));
        let frames = rd32(c, h(k::H_TOTAL_FRAMES));
        let sample_rate = rd16(c, h(k::H_SAMPLE_RATE));
        let rep = rd8(c, h(k::H_SAMPLE_REP));
        let count = rd8(c, h(k::H_NUMCHAN));
        let s = chan_mut(c, voice);
        s.bank = bank as i16;
        s.patch_num = patch_no as u16;
        s.azimuth = s.builtin_azimuth.wrapping_add(note_azimuth as u16);
        s.elevation = elevation as i16;
        s.sustain_end = sustain_end as i32;
        s.frames = frames;
        s.sample_rate = sample_rate as u16;
        s.sample_rep = rep as u8;
        s.render_flags = group as u16;
        s.voice_count = count as u8;
        // The voice list's angles (at most six: the allocation halts on more).
        let channels = rds8(c, h(k::H_NUMCHAN));
        for i in 0..channels.max(0) as u32 {
            let a = rd16(c, h(k::H_AZIMUTH_TABLE + 2 * i));
            chan_mut(c, voice).voice_azimuths[i as usize] = a as u16;
        }
        // The sends and volume, then start the voices.
        let dry = rd8(c, n(k::N_DRY));
        let fx_level = rd8(c, h(k::H_FX_LEVEL0));
        let s = chan_mut(c, voice);
        s.dry_level = dry as i8;
        s.fx_send_level = note_fx as i8;
        s.prog_fx_level = fx_level as i8;
        crate::snd::call_channel_calc_send(c, 0, voice)?;
        crate::snd_handles::call_channel_calc_volume(c, voice)?;
        let time_mult = rd16(c, n(k::N_TIME_MULT));
        let filter = rd16(c, n(k::N_FILTER));
        let lowpass = rd16(c, n(k::N_LOWPASS));
        let highpass = rd16(c, n(k::N_HIGHPASS));
        let started = crate::snd::call_channel_start_voices(
            c, hdr, base, voice, time_mult, filter, lowpass, highpass,
        )? as i32;
        if started >= 0 {
            return Ok(handle as i32);
        }
        // Not started: give the voices back.
        if rds8(c, h(k::H_NUMCHAN)) > 0 {
            let mut i = 0u32;
            loop {
                let v = voice_at(&chan(c, voice), i) as i32 as u32;
                i += 1;
                crate::snd_handles::call_channel_release(c, v)?;
                if (i as i32) >= rds8(c, h(k::H_NUMCHAN)) {
                    break;
                }
            }
        }
        handle = -9i32 as u32;
    }
}

/// `int SND_PlayPatch(u8* base, u8* patch, int bank, int patch_no, Note* note)` (0x3bb588): parse
/// the patch's timbres; each whose velocity and key ranges hold the note is played
/// ([`play_patch_voices`]) and its events fired. A failure stops what was started. Of the
/// handles still playing, a single one gets no patch key; several share a fresh serial as
/// their patch key, the last one marked as the group's master. Returns the last handle, -8
/// without a patch, -9 if nothing played. `base` (the sample data) defaults to `patch`. The
/// header record is lent (`0xd0` bytes): the callees read it at its guest layout.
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
    lend(c, k::H_SIZE, |c, rec| {
        let mut cursor = patch.wrapping_add(4);
        let serial = next_handle_serial(c)?;
        let mut seeded = false;
        let mut detune = 0i32;
        let mut handles: Vec<u32> = Vec::new();
        let mut last = -9i32;
        let failed = loop {
            let more = parse_patch_in(c, &mut cursor, rec)?;
            if !seeded {
                let spread = rds16(c, rec + k::H_MASTER_RAND_DETUNE);
                if spread != 0 {
                    detune = random_range(c, spread);
                }
                seeded = true;
            }
            let vel_min = rds8(c, rec + k::H_VEL_MIN);
            let vel_max = rds8(c, rec + k::H_VEL_MAX);
            let key_min = rds8(c, rec + k::H_KEY_MIN);
            let key_max = rds8(c, rec + k::H_KEY_MAX);
            if !(velocity < vel_min || vel_max < velocity || key < key_min || key_max < key) {
                last =
                    play_patch_voices(c, bank, patch_no, base, note, rec, key, velocity, detune)?;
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
                    let s = chan_mut(c, v as u32);
                    s.patch_master = 0;
                    s.patch_key = 0;
                }
            }
            _ => {
                let mut master = None;
                for h in playing {
                    let v = crate::snd_handles::call_handle_to_channel(c, h)? as i32;
                    if v >= 0 {
                        master = Some(v as u32);
                        let s = chan_mut(c, v as u32);
                        s.patch_master = 0;
                        s.patch_key = serial as u8;
                    }
                }
                if let Some(v) = master {
                    chan_mut(c, v).patch_master = 1;
                }
            }
        }
        Ok(last)
    })
}

/// `int SND_Play(int bank, int patch, PlayParams* params)` (0x3b6820): validate the bank and the
/// patch index (-8 when bad), then play the bank's patch ([`play_patch`] with the bank image,
/// the patch record, the bank handle, the patch index and `params`) and return its handle.
pub fn play(c: &mut Cpu, bank: u32, patch: u32, params: u32) -> R<u32> {
    if (crate::snd_lookup::call_bank_validate(c, bank)? as i32) >= 0 {
        let image = snd(c).banks[bank as usize].header;
        if (patch as i32) >= 0
            && (patch as i32) < rd16(c, image.wrapping_add(k::B_NUM_PATCHES)) as i32
        {
            let record = crate::snd_lookup::call_bank_get_patch(c, image, patch)?;
            return play_patch(c, image, record, bank, patch, params).map(|h| h as u32);
        }
    }
    Ok(-8i32 as u32)
}

// --- Register adapters. ------------------------------------------------------------------------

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

fn a_set_volume(c: &mut Cpu) {
    adapt(c, e_set_volume)
}

fn e_set_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_volume(c, a.w(0), a.w(1))?))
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

fn a_random_range(c: &mut Cpu) {
    adapt(c, e_random_range)
}

fn e_random_range(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(random_range(c, a.w(0) as i32) as u32))
}

fn a_midi_to_volume(c: &mut Cpu) {
    adapt(c, e_midi_to_volume)
}

fn e_midi_to_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(midi_to_volume(c, a.w(0) as i32)))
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

fn a_random_seed(c: &mut Cpu) {
    adapt(c, e_random_seed)
}

fn e_random_seed(c: &mut Cpu, a: &Args) -> Done {
    random_seed(c, a.w(0));
    Ok(Out::VOID)
}

// --- Direct-call wrappers (`tools/direct_calls.py`). -------------------------------------------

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
        let v = random_range(c, x0 as i32);
        set_ret(c, v as u32);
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

/// The typed functions of this file in their override slots.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_c5c8, a_random, "SND_Random"),
    (
        0x003c_0c18,
        a_get_group_voice_range,
        "SND_GetGroupVoiceRange",
    ),
    (0x003b_55f0, a_tick, "SND_Tick"),
    (
        0x003c_1298,
        a_release_finished_voices,
        "SND_ReleaseFinishedVoices",
    ),
    (0x003b_85f0, a_set_volume, "SND_SetVolume"),
    (0x003b_86c0, a_get_volume, "SND_GetVolume"),
    (0x003b_a078, a_is_voice_reserved, "SND_IsVoiceReserved"),
    (0x003b_6820, a_play, "SND_Play"),
    (0x003b_8530, a_fade_volume, "SND_FadeVolume"),
    (0x003c_6158, a_next_voice_group, "SND_NextVoiceGroup"),
    (0x003b_b0c8, a_next_handle_serial, "SND_NextHandleSerial"),
    (0x003c_72a0, a_random_range, "SND_RandomRange"),
    (0x003b_c570, a_midi_to_volume, "SND_MidiToVolume"),
    (0x003c_7218, a_init_patch_params, "SND_InitPatchParams"),
    (
        0x003c_0be8,
        a_iop_release_channel_callback,
        "SND_IopReleaseChannelCallback",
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
    (0x003b_c588, a_random_seed, "SND_RandomSeed"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn with_channels(n: usize) -> Box<Cpu> {
        let mut c = Cpu::detached();
        let s = snd(&mut c);
        s.channels = vec![Channel::default(); n];
        s.driver.channel_count = n as i16;
        c
    }

    #[test]
    fn random_carries_and_wraps() {
        // No wrap: the sums with their carries.
        let (w, r) = random_step([1, 2, 3, 4, 5, 6]);
        assert_eq!(w, [21, 20, 18, 15, 11, 7]);
        assert_eq!(r, 21);
        // The counter wraps: the carry chain gets its increment, all the way to word 0.
        let (w, r) = random_step([0, u32::MAX, u32::MAX, u32::MAX, 0, u32::MAX]);
        assert_eq!(w[5], 0);
        assert_eq!(w[4], u32::MAX.wrapping_add(1));
        assert_eq!(r, w[0]);
        // Through the machine: the words are the driver's.
        let mut c = Cpu::detached();
        random_seed(&mut c, 7);
        assert_eq!(snd(&mut c).driver.random, [7; 6]);
        let (want_words, want) = random_step([7; 6]);
        assert_eq!(random(&mut c), want);
        assert_eq!(snd(&mut c).driver.random, want_words);
        // The range is clamped and centred.
        let v = random_range(&mut c, 0x10_0000);
        assert!((-0x10000..0x10000).contains(&v));
        assert_eq!(random_range(&mut c, -5), 0);
    }

    #[test]
    fn lfo_positions_wrap_at_the_length() {
        assert_eq!(step_lfo(0, 4), 1);
        assert_eq!(step_lfo(3, 4), 0);
        assert_eq!(step_lfo(255, 10), 0);
        assert_eq!(step_lfo(5, 0), 0);
    }

    #[test]
    fn handle_serials_skip_zero_and_taken_keys() {
        let mut c = with_channels(4);
        let s = snd(&mut c);
        s.driver.patch_key_serial = 0xff;
        s.channels[2].status = Channel::STATUS_PLAYING;
        s.channels[2].patch_key = 1;
        // A free channel's key does not count.
        s.channels[3].patch_key = 2;
        assert_eq!(next_handle_serial(&mut c).ok(), Some(2));
        assert_eq!(snd(&mut c).driver.patch_key_serial, 2);
    }

    #[test]
    fn voices_are_the_oldest_free_ones_sorted_and_linked() {
        let mut c = with_channels(8);
        let s = snd(&mut c);
        for (ch, tick) in s.channels.iter_mut().zip([5, 3, 9, 1, 7, 2, 8, 4]) {
            ch.start_tick = tick;
        }
        s.driver.audio_tick = 42;
        let got = alloc_voices_in(&mut c, 3, 50, 0, 8, None).ok().flatten();
        assert_eq!(got, Some((1, 0x101)));
        let s = snd(&mut c);
        assert_eq!(s.driver.reserved_voices[..3], [1, 3, 5]);
        assert_eq!(s.driver.voice_serial, 0x100);
        let first = s.channels[1];
        assert_eq!((first.handle, first.master), (0x101, -1));
        assert_eq!(first.voices[..3], [1, 3, 5]);
        for v in [1, 3, 5] {
            let ch = s.channels[v];
            assert_eq!(ch.status, Channel::STATUS_PLAYING);
            assert_eq!((ch.start_tick, ch.priority), (42, 50));
        }
        for v in [3, 5] {
            assert_eq!((s.channels[v].handle, s.channels[v].master), (-1, 1));
        }
        assert!(is_voice_reserved(&mut c, 3, 3) == 1 && is_voice_reserved(&mut c, 5, 2) == 0);
        assert_eq!(channel_find_max_voice(&mut c, 1, 3), 2);
        // Not enough voices in the range, none to steal at this priority: -9.
        assert_eq!(alloc_voices_in(&mut c, 2, 0, 7, 8, None).ok(), Some(None));
    }

    #[test]
    fn group_ranges_follow_the_render_kind() {
        let mut c = with_channels(0x40);
        assert_eq!(group_voice_range(&mut c, 0x44), Some((0, 0x40)));
        assert_eq!(group_voice_range(&mut c, 0x10), None);
    }
}
