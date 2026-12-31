//! The SND library's channel layer over typed state: looking a handle up, walking the channels
//! it owns, setting their pitch, pan, bend, time stretch and DSP chain, stopping and releasing
//! them, the volume and pitch each channel ends up with, a channel's playback position, the
//! driver's service call, its installed flag and its shutdown (moved from `snd_handles.rs` and
//! `snd_chan.rs`).
//!
//! A handle names the first channel of a sound in its low byte. A sound with several voices
//! gives all its channels the same patch key (`Channel::patch_key`); one of them is the key's
//! master (`Channel::patch_master`).
//!
//! The channel table, the bank table and the driver scalars are [`SndState`](super::state::SndState)
//! (`snd(c)`): a channel is its index, a field is a struct field. What stays guest memory is read
//! as before: the bank images the channel's table pointers point into (volume and bend curves,
//! the LFO tables), the per-voice gain block (`GAINS`), the play options, the patch header and
//! the tag parser's record, the pan table block (a `SND_MemAlloc` block, its address in
//! `Driver::pan_buffer`). Guest functions and the ports of other files are called by address or
//! through their `call_*` wrappers, after the borrow of `snd(c)` has ended.
//!
//! Not reproduced on purpose (besides cycle charges, event delivery inside the loops, saved
//! registers and register garbage, as before):
//! - `SND_ChannelCalcVolume` stored the volume into the channel after every step because the
//!   guest tables it reads might overlap the record; the record is no longer guest memory, so it
//!   is stored once, at the end.
//! - `SND_ChannelRelease` without a master in the group read (and could free or set waiting) the
//!   record before the table (index -1): that record does not exist here; such a release frees
//!   the channel as when the master is neither waiting nor playing.
//! - The channel walk read its cursor back from the guest word it had just written (the word
//!   could lie inside the guest table); the table is not guest memory, so the value written is
//!   used. The guest cursor of `SND_NextHandleChannel` is still written as before.
//! - `walk_handle_channels` (the `snd_chan.rs` callers) lent a guest cursor to
//!   `SND_NextHandleChannel`; it now walks with a Rust value.
//! - `SND_Shutdown` freed the channel and bank tables (`SND_MemFree`); they are owned values now
//!   (`SND_Init` replaces them), so nothing is freed and the stale records stay readable, as the
//!   freed blocks were.

use crate::abi::{arg, arg64, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest_call::call_words;
use crate::ps2f::FpuF32;
use crate::snd::state::{Channel, Driver, snd};
use crate::snd_state::{voices_iop, voices_spu};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions called by address. ------------------------------------------------------

const TICK: u32 = 0x003b_55f0;
const HANDLE_TO_CHANNEL: u32 = 0x003b_a6e8;
const IS_INITIALIZED: u32 = 0x003b_5440;
const SET_FX: u32 = 0x003b_82b8;
const FREE_PAN_TABLES: u32 = 0x003b_c530;
const STOP_ALL: u32 = 0x003b_8a38;
const IOP_SHUTDOWN: u32 = 0x003c_2268;
const LOCK: u32 = 0x003b_58a0;
const UNLOCK: u32 = 0x003b_58d8;
const MEM_CHECK_FREE: u32 = 0x003b_5c40;
const MUTEX_DELETE: u32 = 0x003c_3358;
const OUTPUT_LATENCY_IMPL: u32 = 0x003c_51e0;

// --- Guest data that stays guest memory. -----------------------------------------------------

/// `float[voice][8]`: per-voice output gains, 32 bytes per voice.
const GAINS: u32 = 0x0050_bb98;

// --- Constants. ------------------------------------------------------------------------------

/// The old layout's offset of `voices[]` in a channel (for voice numbers past the sixth, which
/// the old code read from the following bytes of the record: [`Channel::half`]).
const CH_VOICES: u32 = 0x04;

/// Render flag: has DSP slots.
const F_DSP: u16 = 0x4;
/// Render flag: SPU voices.
const F_SPU: u16 = 0x8;
/// Render flag: IOP DSP voices.
const F_IOP: u16 = 0x100;

/// The driver's "no such handle" result.
const ERR_HANDLE: u32 = -8i32 as u32;
/// The driver runs this many ticks a second.
const TICKS_PER_SECOND: u32 = 100;
/// The low byte of a handle is its first channel.
const HANDLE_CHANNEL_MASK: u64 = 0xff;
/// Position of a channel walk that has not started.
const WALK_START: u32 = u32::MAX;
/// The middle of a pitch bend or oscillator byte.
const BEND_CENTRE: u32 = 0x40;
const ELEVATION_MIN: i64 = -0x4000;
const ELEVATION_MAX: i64 = 0x3fff;
/// 127.0, full volume.
const F_LEVEL_MAX: FpuF32 = FpuF32(0x42fe_0000);
/// 127.0 * 127.0 * 127.0.
const F_LEVEL_MAX_CUBED: FpuF32 = FpuF32(0x49fa_0bf8);

// --- Driver state. ---------------------------------------------------------------------------

/// `s8 SND_IsInitialized(void)` (0x3b5440): the driver's installed flag, nonzero once it runs.
pub fn is_initialized(c: &mut Cpu) -> i32 {
    snd(c).driver.installed as i32
}

/// `void SND_Service(int rate)` (0x3b5540): the sound thread's service call, made `rate` times a
/// second. It counts the call and runs `SND_Tick` until the tick counter is past
/// `calls * 100 / rate` (unsigned, worked out once), which keeps the driver at 100 ticks a
/// second. A new rate, compared as the whole register with the stored `s16`, restarts both
/// counters. Before the driver runs it does nothing.
///
/// The returned word is what the function leaves in `v0`: 0 when the driver does not run,
/// `calls * 100` when no tick was due and 1 after ticks.
pub fn service(c: &mut Cpu, rate: u64) -> R<u32> {
    let (due, ticks, scaled) = {
        let d = &mut snd(c).driver;
        if d.installed == 0 {
            return Ok(0);
        }
        if d.timer_hz as i64 as u64 != rate {
            d.timer_hz = rate as i16;
            d.audio_tick = 0;
            d.server_tick = 0;
        }
        let calls = d.server_tick.wrapping_add(1);
        d.server_tick = calls;
        let scaled = calls.wrapping_mul(TICKS_PER_SECOND);
        // The hardware's quotient for a zero divisor is all ones.
        let due = scaled.checked_div(rate as u32).unwrap_or(u32::MAX);
        (due, d.audio_tick, scaled)
    };
    if due < ticks {
        return Ok(scaled);
    }
    loop {
        call_words(c, TICK, &[])?;
        if due < snd(c).driver.audio_tick {
            return Ok(1);
        }
    }
}

// --- Handles. --------------------------------------------------------------------------------

/// `int SND_HandleToChannel(int handle)` (0x3ba6e8): the first channel of a handle (its low
/// byte), or -8 when the handle is negative, its channel is past the table or free, or the
/// channel plays another handle by now. The handle is tested and compared as a whole register
/// (the channel's handle sign-extended).
pub fn handle_to_channel(c: &mut Cpu, handle: u64) -> u32 {
    if (handle as i64) < 0 {
        return ERR_HANDLE;
    }
    let index = handle & HANDLE_CHANNEL_MASK;
    let s = snd(c);
    if index as i64 >= s.driver.channel_count as i64 {
        return ERR_HANDLE;
    }
    let ch = &s.channels[index as usize];
    if ch.status == 0 || ch.handle as i64 as u64 != handle {
        return ERR_HANDLE;
    }
    index as u32
}

/// Where a channel walk keeps its position: a Rust value, or the guest word of a register-level
/// caller of `SND_NextHandleChannel`.
enum WalkCursor<'a> {
    Owned(&'a mut u32),
    Guest(u32),
}

impl WalkCursor<'_> {
    fn read(&self, c: &mut Cpu) -> u32 {
        match self {
            Self::Owned(index) => **index,
            Self::Guest(at) => c.lw(*at) as u32,
        }
    }

    fn write(&mut self, c: &mut Cpu, index: u32) {
        match self {
            Self::Owned(at) => **at = index,
            Self::Guest(at) => c.sw(*at, index as u64),
        }
    }
}

/// `int SND_NextHandleChannel(int first, int* cursor)` (0x3baa00): step a walk over the channels
/// of the sound whose first channel is `first`. The walk starts with `*cursor` negative; 1 means
/// `*cursor` is the next channel, 0 that there are no more.
///
/// A sound without a patch key has the one channel `first`. Otherwise the playing channels of
/// the same key that have a handle follow in table order, and the cursor is stored on every
/// channel passed over.
pub fn next_handle_channel(c: &mut Cpu, first: u32, cursor: u32) -> bool {
    walk_step(c, first, &mut WalkCursor::Guest(cursor))
}

/// [`next_handle_channel`] with the walk's position in a Rust value (start it at `u32::MAX`).
pub fn next_handle_channel_value(c: &mut Cpu, first: u32, cursor: &mut u32) -> bool {
    walk_step(c, first, &mut WalkCursor::Owned(cursor))
}

fn walk_step(c: &mut Cpu, first: u32, cursor: &mut WalkCursor<'_>) -> bool {
    let group = snd(c).channels[first as usize].patch_key;
    let last = cursor.read(c);
    if group == 0 {
        if last as i32 >= 0 {
            return false;
        }
        cursor.write(c, first);
        return true;
    }
    let mut index = last.wrapping_add(1);
    loop {
        cursor.write(c, index);
        let s = snd(c);
        if index as i32 >= s.driver.channel_count as i32 {
            return false;
        }
        let ch = &s.channels[index as usize];
        if ch.patch_key == group && ch.status == Channel::STATUS_PLAYING && ch.handle >= 0 {
            return true;
        }
        index = index.wrapping_add(1);
    }
}

/// The channels a handle plays on, from its first channel `channel`: `f` is called with each
/// channel index and answers whether to go on.
fn walk_handle_channels(
    c: &mut Cpu,
    channel: u32,
    f: &mut dyn FnMut(&mut Cpu, u32) -> R<bool>,
) -> R<()> {
    let mut index = WALK_START;
    while next_handle_channel_value(c, channel, &mut index) {
        if !f(c, index)? {
            break;
        }
    }
    Ok(())
}

/// `int SND_SetPitch(int handle, int pitch)` (0x3b8790): set the pitch factor (4.12) of every
/// channel of a handle, then work out and apply each channel's final pitch. Returns the
/// handle's first channel or the error of `SND_HandleToChannel`, as the whole register, but 0 at
/// once on reaching a channel that already has this pitch: the channels after it are left as
/// they are. The stored `u16` is compared with the whole `pitch` register.
pub fn set_pitch(c: &mut Cpu, handle: u64, pitch: u64) -> R<u64> {
    let first = call_words(c, HANDLE_TO_CHANNEL, &[handle])?;
    if (first as i64) < 0 {
        return Ok(first);
    }
    let mut index = WALK_START;
    while next_handle_channel_value(c, first as u32, &mut index) {
        let ch = &mut snd(c).channels[index as usize];
        if ch.prog_pitch as u64 == pitch {
            return Ok(0);
        }
        ch.prog_pitch = pitch as u16;
        call_channel_calc_pitch(c, index)?;
        crate::snd::call_channel_apply_pitch(c, index)?;
    }
    Ok(first)
}

/// `int SND_Stop(int handle)` (0x3b89e0): stop the voices of every channel of a handle. Returns
/// the handle's first channel or the error of `SND_HandleToChannel`, as the whole register.
pub fn stop(c: &mut Cpu, handle: u64) -> R<u64> {
    let first = call_words(c, HANDLE_TO_CHANNEL, &[handle])?;
    if (first as i64) < 0 {
        return Ok(first);
    }
    let mut index = WALK_START;
    while next_handle_channel_value(c, first as u32, &mut index) {
        crate::snd::call_channel_stop_voices(c, index)?;
    }
    Ok(first)
}

/// `int SND_SetPan(int handle, int azimuth, int elevation)` (0x3b8c00): turn every channel of a
/// handle to the patch's azimuth plus `azimuth` (it wraps at 16 bits) and to `elevation`, kept
/// within -0x4000..=0x3fff, and apply it. The elevation is limited as a whole register. Returns
/// the handle's first channel or the error of `SND_HandleToChannel`, as the whole register.
pub fn set_pan(c: &mut Cpu, handle: u64, azimuth: u32, elevation: u64) -> R<u64> {
    let elevation = (elevation as i64).clamp(ELEVATION_MIN, ELEVATION_MAX);
    let first = call_words(c, HANDLE_TO_CHANNEL, &[handle])?;
    if (first as i64) < 0 {
        return Ok(first);
    }
    let mut index = WALK_START;
    while next_handle_channel_value(c, first as u32, &mut index) {
        let ch = &mut snd(c).channels[index as usize];
        ch.elevation = elevation as i16;
        ch.azimuth = (ch.builtin_azimuth as u32).wrapping_add(azimuth) as u16;
        crate::snd::call_channel_apply_pan(c, index)?;
    }
    Ok(first)
}

/// `int SND_SetChannelParam6a(int handle, int param)` (0x3b8838): every channel the handle
/// plays on gets `param` as its time-stretch factor (`timemult`, `+0x6a`) and its time stretch
/// re-applied. Returns 0.
pub fn set_channel_param6a(c: &mut Cpu, handle: u32, param: u32) -> R<u32> {
    let channel = call_handle_to_channel(c, handle)?;
    if (channel as i32) >= 0 {
        walk_handle_channels(c, channel, &mut |c, index| {
            snd(c).channels[index as usize].time_mult = param as u16;
            crate::snd::call_channel_apply_time_stretch(c, index, param)?;
            Ok(true)
        })?;
    }
    Ok(0)
}

/// `int SND_ApplyChannelParams(int handle, int dsp)` (0x3b8cc8; SNDCTRL_filteradd): the
/// channel of the handle (negative: nothing), then `SND_ChannelAddDsp(index, dsp)` for each
/// channel it plays on. Returns the lookup.
pub fn apply_channel_params(c: &mut Cpu, handle: u32, dsp: u32) -> R<u32> {
    let channel = call_handle_to_channel(c, handle)?;
    if (channel as i32) >= 0 {
        walk_handle_channels(c, channel, &mut |c, index| {
            call_channel_add_dsp(c, index, dsp)?;
            Ok(true)
        })?;
    }
    Ok(channel)
}

/// `int SND_RemoveDsp(int handle, int dsp)` (0x3b8d30; SNDCTRL_filterremove): as
/// [`apply_channel_params`], with `SND_ChannelRemoveDsp`.
pub fn remove_dsp(c: &mut Cpu, handle: u32, dsp: u32) -> R<u32> {
    let channel = call_handle_to_channel(c, handle)?;
    if (channel as i32) >= 0 {
        walk_handle_channels(c, channel, &mut |c, index| {
            call_channel_remove_dsp(c, index, dsp)?;
            Ok(true)
        })?;
    }
    Ok(channel)
}

/// `int SND_SetPitchBend(int handle, int bend)` (0x3bc6b8): sets the bend of the channels of a
/// handle and re-applies their pitch. Returns the handle's channel (negative: it has none), or
/// 0 when a channel already has that bend or has no bend range (the walk stops there).
pub fn set_pitch_bend(c: &mut Cpu, handle: u32, bend: i32) -> R<u32> {
    let channel = call_handle_to_channel(c, handle)?;
    if (channel as i32) < 0 {
        return Ok(channel);
    }
    let mut stopped = false;
    walk_handle_channels(c, channel, &mut |c, index| {
        let ch = &mut snd(c).channels[index as usize];
        if ch.pitch_bend as i32 == bend || ch.bend_range == 0 {
            stopped = true;
            return Ok(false);
        }
        ch.pitch_bend = bend as i8;
        ch.pitch_cache = 0;
        call_channel_calc_pitch(c, index)?;
        crate::snd::call_channel_apply_pitch(c, index)?;
        Ok(true)
    })?;
    Ok(if stopped { 0 } else { channel })
}

// --- Channels. -------------------------------------------------------------------------------

/// Free channel `index`: not allocated, no patch key, not a master, released at the current
/// audio tick. Returns that tick.
fn free_channel(c: &mut Cpu, index: usize) -> u32 {
    let s = snd(c);
    let tick = s.driver.audio_tick;
    let ch = &mut s.channels[index];
    ch.status = Channel::STATUS_FREE;
    ch.patch_key = 0;
    ch.patch_master = 0;
    ch.start_tick = tick;
    tick
}

/// `void SND_ChannelRelease(int index)` (0x3ba550): release a channel. One without a patch key
/// is freed. With a key, the allocated channels of the key with a handle are counted and the
/// last one marked as master is the key's master:
///
/// - the only channel left of the key is freed;
/// - when only a waiting master and this channel are left, both are freed;
/// - a playing master is not freed but set to wait for the others;
/// - any other channel is freed and so leaves the key.
///
/// `index` is compared with the master as a whole register. The returned word is what the
/// function leaves in `v0`: the release tick, or 2 for a master set to wait. (Without a master
/// the old code read the record before the table; see the module notes.)
pub fn channel_release(c: &mut Cpu, index: u64) -> u32 {
    let at = index as u32 as usize;
    let s = snd(c);
    let group = s.channels[at].patch_key;
    if group == 0 {
        return free_channel(c, at);
    }
    let mut members = 0u32;
    let mut master = -1i32;
    for i in 0..s.driver.channel_count as i32 {
        let other = &s.channels[i as usize];
        if other.patch_key == group && other.handle >= 0 && other.status != Channel::STATUS_FREE {
            members += 1;
            if other.patch_master != 0 {
                master = i;
            }
        }
    }
    if members == 1 {
        return free_channel(c, at);
    }
    let is_master = index == master as i64 as u64;
    let state = if master >= 0 {
        s.channels[master as usize].status
    } else {
        Channel::STATUS_FREE
    };
    if state == Channel::STATUS_WAITING && !is_master && members == 2 {
        free_channel(c, at);
        return free_channel(c, master as usize);
    }
    if state == Channel::STATUS_PLAYING && is_master {
        s.channels[master as usize].status = Channel::STATUS_WAITING;
        return Channel::STATUS_WAITING as u32;
    }
    free_channel(c, at)
}

/// `float SND_ChannelCalcVolume(int index)` (0x3ba7b0): work out a channel's final volume
/// (`finalvol`):
///
/// - the patch's volume, the volume set on the handle and the envelope level, each 0..127, as
///   one 32-bit product over `127^3`;
/// - times the volume oscillator's byte over 127, if the channel has one;
/// - looked up in the volume curve at `volume * 127`, if the channel has one;
/// - times the master volume over 127.
///
/// Returns the volume and the master volume it was scaled by.
pub fn channel_calc_volume(c: &mut Cpu, index: u32) -> (FpuF32, i32) {
    let ch = snd(c).channels[index as usize];
    let patch = ch.builtin_vol as i32 as u32;
    let set = ch.volume_hi() as i32 as u32;
    let envelope = ch.env_level_hi() as i32 as u32;
    let product = patch.wrapping_mul(set).wrapping_mul(envelope);
    let mut volume = FpuF32::from_i32(product as i32).div(F_LEVEL_MAX_CUBED);
    if ch.vol_lfo != 0 {
        let at = ch.vol_lfo_pos as u32;
        let factor = c.lb(ch.vol_lfo.wrapping_add(at)) as i32;
        volume = (volume * FpuF32::from_i32(factor)).div(F_LEVEL_MAX);
    }
    if ch.vol_table != 0 {
        let at = (volume * F_LEVEL_MAX).to_i32() as u32;
        volume = FpuF32::from_i32(c.lb(ch.vol_table.wrapping_add(at)) as i32);
    }
    let s = snd(c);
    let master = s.driver.master_volume as i32;
    volume = (volume * FpuF32::from_i32(master)).div(F_LEVEL_MAX);
    s.channels[index as usize].final_volume = volume;
    (volume, master)
}

/// Cents a control byte adds: its distance from the centre times `range`, over 64.
fn control_cents(byte: u32, range: u32) -> u32 {
    (byte.wrapping_sub(BEND_CENTRE).wrapping_mul(range) as i32 >> 6) as u32
}

/// `int SND_ChannelCalcPitch(int index)` (0x3ba938): work out a channel's final pitch factor, the
/// cached factor times the one set on the handle (4.12). A cache of 0 is filled first through
/// `SND_CentsToPitch`, from the note's cents plus the pitch bend (through the bend curve, if
/// there is one) plus the pitch oscillator.
///
/// The two factors are read after that call. Returns the 32-bit product shifted right by 12
/// with its sign; the channel stores its low half.
pub fn channel_calc_pitch(c: &mut Cpu, index: u32) -> R<u32> {
    let at = index as usize;
    let ch = snd(c).channels[at];
    if ch.pitch_cache == 0 {
        let range = ch.bend_range as i32 as u32;
        let mut cents = ch.detune as i32 as u32;
        if range != 0 {
            let mut bend = ch.pitch_bend as i32 as u32;
            if ch.bend_table != 0 {
                bend = c.lb(ch.bend_table.wrapping_add(bend)) as u32;
            }
            cents = cents.wrapping_add(control_cents(bend, range));
        }
        if ch.pitch_lfo != 0 {
            let pos = ch.pitch_lfo_pos as u32;
            let depth = ch.pitch_lfo_depth as i32 as u32;
            let level = c.lb(ch.pitch_lfo.wrapping_add(pos)) as u32;
            cents = cents.wrapping_add(control_cents(level, depth));
        }
        let factor = crate::snd::call_cents_to_pitch(c, cents)?;
        snd(c).channels[at].pitch_cache = factor as u16;
    }
    let ch = &mut snd(c).channels[at];
    let cached = ch.pitch_cache as u32;
    let set = ch.prog_pitch as u32;
    let pitch = (cached.wrapping_mul(set) as i32 >> 12) as u32;
    ch.final_pitch = pitch as u16;
    Ok(pitch)
}

/// `uint SND_ChannelGetPosition(int ch)` (0x3c4318; SNDPLATFORM_getcurframe): the playback
/// position of a channel. SPU channels: the voice's progress in its gain block, scaled by
/// `0x1c / 16`; IOP channels: the word of the IOP table; EE channels ask
/// `SND_EeVoiceGetPosition`.
pub fn channel_get_position(c: &mut Cpu, ch: u32) -> R<u32> {
    let flags = snd(c).channels[ch as usize].render_flags;
    if flags & F_SPU != 0 {
        let start = c.lw(GAINS.wrapping_add(ch << 5).wrapping_add(0x18)) as u32;
        let now = c.lw(GAINS.wrapping_add(ch << 3).wrapping_sub(0x658)) as u32;
        return Ok(now.wrapping_sub(start).wrapping_mul(0x1c) >> 4);
    }
    if flags & F_IOP != 0 {
        let first = voices_spu(c);
        let at = GAINS
            .wrapping_add(ch.wrapping_sub(first) << 3)
            .wrapping_sub(0x4d8);
        return Ok(c.lw(at) as u32);
    }
    let skip = voices_spu(c).wrapping_add(voices_iop(c));
    crate::snd_ee::call_voice_get_position(c, ch.wrapping_sub(skip))
}

/// Voice `i` of channel `ch` (`lh` at `+4 + 2 * i`; past the sixth the following bytes of the
/// record, as the old code read them).
fn channel_voice(c: &mut Cpu, ch: usize, i: u32) -> u32 {
    let rec = &snd(c).channels[ch];
    let v = match rec.voices.get(i as usize) {
        Some(&v) => v,
        None => rec.half(CH_VOICES.wrapping_add(i << 1)) as i16,
    };
    v as i32 as u32
}

/// `int SND_ChannelAddDsp(int ch, int dsp)` (0x3c5068; SNDPLATFORM_filteradd): for a channel
/// with DSP slots (render flag 4), `SND_EeVoiceAddDsp(voice - the EE base, slot, dsp)` for each
/// of its voices. Returns 0, or -7 when the channel has no DSP slots.
pub fn channel_add_dsp(c: &mut Cpu, ch: u32, dsp: u32) -> R<u32> {
    let at = ch as usize;
    let rec = snd(c).channels[at];
    if rec.render_flags & F_DSP == 0 {
        return Ok(-7i32 as u32);
    }
    if rec.voice_count != 0 {
        let mut skip_b = voices_iop(c);
        let mut i: u32 = 0;
        loop {
            let skip_a = voices_spu(c);
            let voice = channel_voice(c, at, i);
            let local = voice.wrapping_sub(skip_a.wrapping_add(skip_b));
            crate::snd_ee::call_voice_add_dsp(c, local, i, dsp)?;
            i = i.wrapping_add(1);
            if (i as i32) >= snd(c).channels[at].voice_count as i32 {
                break;
            }
            skip_b = voices_iop(c);
        }
    }
    Ok(0)
}

/// `int SND_ChannelRemoveDsp(int ch, int dsp)` (0x3c5128): the counterpart of
/// [`channel_add_dsp`]: `SND_EeVoiceRemoveDsp(voice - the EE base, dsp)`. Returns 0.
pub fn channel_remove_dsp(c: &mut Cpu, ch: u32, dsp: u32) -> R<u32> {
    let at = ch as usize;
    let rec = snd(c).channels[at];
    if rec.render_flags & F_DSP != 0 && rec.voice_count != 0 {
        let mut skip_b = voices_iop(c);
        let mut i: u32 = 0;
        loop {
            let skip_a = voices_spu(c);
            let voice = channel_voice(c, at, i);
            let local = voice.wrapping_sub(skip_a.wrapping_add(skip_b));
            i = i.wrapping_add(1);
            crate::snd_ee::call_voice_remove_dsp(c, local, dsp)?;
            if (i as i32) >= snd(c).channels[at].voice_count as i32 {
                break;
            }
            skip_b = voices_iop(c);
        }
    }
    Ok(0)
}

// --- Pan tables and the patch header. --------------------------------------------------------

/// `void SND_FreePanTables(void)` (0x3bc530): under the sound lock, frees the pan table
/// buffer (`sndaztospkr_buf`). (The old body compares the address of the pointer, not its value:
/// always freed.)
pub fn free_pan_tables(c: &mut Cpu) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    let table = snd(c).driver.pan_buffer;
    crate::snd_memory::call_mem_free(c, table)?;
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(())
}

/// The halfword at `sndgs + 0x2e0 + row * 0xc + 2 * t` (`srcchancfg3d[row][t]`, read as the
/// old code did through one flat offset: `t` past a row reads the next row). Panics past the
/// table: the old code would have read the driver words after it, which this does not model.
fn source_azimuth(d: &Driver, row: u32, t: u32) -> u16 {
    let k = (row.wrapping_mul(0xc).wrapping_add(t << 1) / 2) as usize;
    assert!(
        k < 36,
        "SND_ParsePtHeader: channel row {row}, entry {t} is past the table"
    );
    d.azimuths[k / 6][k % 6]
}

/// `void SND_ParsePtHeader(.., void* src, uchar hdr[4], uchar out[0x68], uint* extra)`
/// (0x3bbda0; SNDI_patchtohdrgen): clears `hdr`, `out` and `extra`, sets the default patch
/// parameters and runs the tag parser over the list at `src + 8`. Platform tags (0x80..0xad)
/// set the values the header takes (`0x82`: the channel count, byte 2; `0x84`: the rate,
/// halfword 0; `0x85`: `*extra`; `0xa0`: byte 3; defaults 1, 48000, 0, 10); each type-20 tag
/// appends its two values to `out + 0x48` / `out + 0x58`; the end tag (0xfe) stops the parse.
/// `out` then gets the driver's source-channel angles of the channel count
/// (`Driver::azimuths[count - 1]`). In the per-tag arrays the old body filled on its stack, only
/// the platform values are read; the rest is dropped.
pub fn parse_pt_header(c: &mut Cpu, src: u32, hdr: u32, out: u32, extra: u32) -> R<()> {
    ssx3_game_libc::mem::call_memset(c, hdr, 0, 4)?;
    ssx3_game_libc::mem::call_memset(c, out, 0, 0x68)?;
    ssx3_game_libc::mem::call_memset(c, extra, 0, 0x1c)?;
    crate::snd::call_init_patch_params(c, out)?;
    // The parser record: { cursor, tag, value 1, value 2, value 3 }.
    let platform = lend(c, 0x20, |c, rec| -> R<[u32; 46]> {
        c.sw(rec, src.wrapping_add(8) as u64);
        let mut platform = [0u32; 46];
        platform[2] = 1;
        platform[4] = 0xbb80;
        platform[0x20] = 0xa;
        let mut pairs: u32 = 0;
        while crate::snd::call_parse_next_tag(c, rec)? != 0 {
            let tag = c.lw(rec.wrapping_add(4)) as u32;
            if (tag as i32) < 43 {
                if tag == 20 {
                    let v2 = c.lw(rec.wrapping_add(0xc));
                    c.sw(out.wrapping_add(0x48).wrapping_add(pairs << 2), v2);
                    let v3 = c.lw(rec.wrapping_add(0x10));
                    c.sw(out.wrapping_add(0x58).wrapping_add(pairs << 2), v3);
                    pairs = pairs.wrapping_add(1);
                }
            } else {
                let at = tag.wrapping_sub(0x80);
                if at < 0x2e {
                    platform[at as usize] = c.lw(rec.wrapping_add(8)) as u32;
                } else if tag == 0xfe {
                    break;
                }
            }
        }
        Ok(platform)
    })?;
    c.sb(hdr.wrapping_add(2), platform[2] as u64);
    c.sb(hdr.wrapping_add(3), platform[0x20] as u64);
    c.sh(hdr, platform[4] as u64);
    c.sw(extra, platform[5] as u64);
    c.sh(out.wrapping_add(8), 4);
    c.sb(out.wrapping_add(7), 3);
    // The source-channel angles for the channel count; the count is read again after each
    // store, as the old body did (`out` may overlap `hdr`).
    let mut count = c.lbu(hdr.wrapping_add(2)) as u32;
    if count != 0 {
        let mut t: u32 = 0;
        let mut dst = out.wrapping_add(0xc);
        loop {
            let v = source_azimuth(&snd(c).driver, count.wrapping_sub(1), t);
            c.sh(dst, v as u64);
            t = t.wrapping_add(1);
            dst = dst.wrapping_add(2);
            count = c.lbu(hdr.wrapping_add(2)) as u32;
            if (t as i32) >= count as i32 {
                break;
            }
        }
    }
    Ok(())
}

// --- Shutdown and the latency query. ---------------------------------------------------------

/// The restore hooks `SND_Shutdown` calls, in its order: restore hooks 1..3, the stream restore,
/// the MIDI restore.
fn restore_hook(d: &Driver, k: usize) -> u32 {
    match k {
        0..=2 => d.restore_hooks[k],
        3 => d.stream_restore_hook,
        _ => d.midi_restore_hook,
    }
}

/// `int SND_Shutdown(void)` (0x3b5320; SNDSYS_restore): when the sound system is up, stops it:
/// resets the FX buses, calls the restore hooks of the driver (those that are set: restore
/// hooks 1..3, the stream restore, the MIDI restore), frees the pan tables, stops all voices,
/// removes the banks (the bank-remove hook), shuts the IOP side down, takes and gives back the
/// lock (around the old frees of the channel and bank tables, see the module notes), clears the
/// installed flag and deletes the mutex. Returns the free percentage of the sound memory, or
/// -14 when not initialised.
pub fn shutdown(c: &mut Cpu) -> R<u32> {
    if gcall(c, IS_INITIALIZED, NO_ARGS)? == 0 {
        return Ok(-14i32 as u32);
    }
    // The fifth argument (`-1`) of `SND_SetFx`.
    c.g[T0][0] = u64::MAX;
    gcall(c, SET_FX, [0, 0, 0, 0xffff_ffff])?;
    for k in 0..5 {
        // Each hook is read just before its call: an earlier hook may change it.
        let hook = restore_hook(&snd(c).driver, k);
        if hook != 0 {
            gcall(c, hook, NO_ARGS)?;
        }
    }
    gcall(c, FREE_PAN_TABLES, NO_ARGS)?;
    gcall(c, STOP_ALL, NO_ARGS)?;
    let remove = snd(c).driver.bank_remove_hook;
    if remove != 0 {
        gcall(c, remove, [0xffff_ffff])?;
    }
    gcall(c, IOP_SHUTDOWN, NO_ARGS)?;
    gcall(c, LOCK, NO_ARGS)?;
    // The channel and bank tables were freed here (`SND_MemFree`); they are owned values now.
    gcall(c, UNLOCK, NO_ARGS)?;
    let free = gcall(c, MEM_CHECK_FREE, NO_ARGS)?;
    snd(c).driver.installed = 0;
    gcall(c, MUTEX_DELETE, NO_ARGS)?;
    Ok(free)
}

/// `int SND_GetOutputLatency(void)` (0x3b5f60): 0 when the sound system is not installed, else
/// the output latency of the backend.
pub fn get_output_latency(c: &mut Cpu) -> R<u32> {
    if snd(c).driver.installed != 0 {
        gcall(c, OUTPUT_LATENCY_IMPL, NO_ARGS)
    } else {
        Ok(0)
    }
}

// --- Adapters. -------------------------------------------------------------------------------

/// Return to the caller with a whole `v0`; an unwind leaves the machine as the callee left it.
fn done_raw(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// Leave with `r` as the result word, returning to `ra`; nothing when a callee unwound.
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

fn a_is_initialized(c: &mut Cpu) {
    adapt(c, e_is_initialized)
}

fn e_is_initialized(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(is_initialized(c) as u32))
}

fn a_service(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = service(c, arg64(c, 0)).map(sx);
    done_raw(c, ra, r);
}

fn a_set_pitch(c: &mut Cpu) {
    adapt(c, e_set_pitch)
}

fn e_set_pitch(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(set_pitch(c, a.d(0), a.d(1))?))
}

fn a_stop(c: &mut Cpu) {
    adapt(c, e_stop)
}

fn e_stop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stop(c, a.d(0))?))
}

fn a_set_pan(c: &mut Cpu) {
    adapt(c, e_set_pan)
}

fn e_set_pan(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(set_pan(c, a.d(0), a.w(1), a.d(2))?))
}

fn a_channel_release(c: &mut Cpu) {
    adapt(c, e_channel_release)
}

fn e_channel_release(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_release(c, a.d(0))))
}

fn a_handle_to_channel(c: &mut Cpu) {
    adapt(c, e_handle_to_channel)
}

fn e_handle_to_channel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(handle_to_channel(c, a.d(0))))
}

/// Besides the volume in `f0`, the master volume stays behind in `v0` and, as a float, in `f1`.
fn a_channel_calc_volume(c: &mut Cpu) {
    let (volume, master) = channel_calc_volume(c, arg(c, 0));
    set_fret(c, volume);
    c.f[1] = FpuF32::from_i32(master).0;
    set_ret(c, master as u32);
    ret(c);
}

fn a_channel_calc_pitch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = channel_calc_pitch(c, arg(c, 0)).map(sx);
    done_raw(c, ra, r);
}

fn a_next_handle_channel(c: &mut Cpu) {
    adapt(c, e_next_handle_channel)
}

fn e_next_handle_channel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(next_handle_channel(c, a.w(0), a.w(1)) as u32))
}

fn a_set_channel_param6a(c: &mut Cpu) {
    adapt(c, e_set_channel_param6a)
}

fn e_set_channel_param6a(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_channel_param6a(c, a.w(0), a.w(1))?))
}

fn a_apply_channel_params(c: &mut Cpu) {
    adapt(c, e_apply_channel_params)
}

fn e_apply_channel_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(apply_channel_params(c, a.w(0), a.w(1))?))
}

fn a_remove_dsp(c: &mut Cpu) {
    adapt(c, e_remove_dsp)
}

fn e_remove_dsp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(remove_dsp(c, a.w(0), a.w(1))?))
}

fn a_set_pitch_bend(c: &mut Cpu) {
    adapt(c, e_set_pitch_bend)
}

fn e_set_pitch_bend(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(set_pitch_bend(c, a.w(0), a.w(1) as i32)?))
}

fn a_channel_get_position(c: &mut Cpu) {
    adapt(c, e_channel_get_position)
}

fn e_channel_get_position(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_get_position(c, a.w(0))?))
}

fn a_channel_add_dsp(c: &mut Cpu) {
    adapt(c, e_channel_add_dsp)
}

fn e_channel_add_dsp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_add_dsp(c, a.w(0), a.w(1))?))
}

fn a_channel_remove_dsp(c: &mut Cpu) {
    adapt(c, e_channel_remove_dsp)
}

fn e_channel_remove_dsp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(channel_remove_dsp(c, a.w(0), a.w(1))?))
}

fn a_free_pan_tables(c: &mut Cpu) {
    adapt(c, e_free_pan_tables)
}

fn e_free_pan_tables(c: &mut Cpu, _: &Args) -> Done {
    free_pan_tables(c)?;
    Ok(Out::VOID)
}

fn a_parse_pt_header(c: &mut Cpu) {
    adapt(c, e_parse_pt_header)
}

fn e_parse_pt_header(c: &mut Cpu, a: &Args) -> Done {
    parse_pt_header(c, a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_shutdown(c: &mut Cpu) {
    adapt(c, e_shutdown)
}

fn e_shutdown(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(shutdown(c)?))
}

fn a_get_output_latency(c: &mut Cpu) {
    adapt(c, e_get_output_latency)
}

fn e_get_output_latency(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(get_output_latency(c)?))
}

// --- Direct calls. ---------------------------------------------------------------------------

/// SND_SetPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_pitch(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_pitch)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = set_pitch(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_raw(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b89e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = stop(c, ssx3_ee_rt::cpu::sx(x0));
        done_raw(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetPan called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_pan(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_pan)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            x1 as u64,
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = set_pan(c, ssx3_ee_rt::cpu::sx(x0), x1, ssx3_ee_rt::cpu::sx(x2));
        done_raw(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_HandleToChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_handle_to_channel(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba6e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_handle_to_channel)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = handle_to_channel(c, ssx3_ee_rt::cpu::sx(x0));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelCalcPitch called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_calc_pitch(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_calc_pitch)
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
        let r = channel_calc_pitch(c, x0).map(sx);
        done_raw(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_NextHandleChannel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_next_handle_channel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003baa00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_next_handle_channel)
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
        let v = next_handle_channel(c, x0, x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Service called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_service(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_service)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = service(c, ssx3_ee_rt::cpu::sx(x0)).map(sx);
        done_raw(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelRelease called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_release(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_release)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = channel_release(c, ssx3_ee_rt::cpu::sx(x0));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelCalcVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_calc_volume(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba7b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_calc_volume)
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
        let (volume, master) = channel_calc_volume(c, x0);
        set_fret(c, volume);
        c.f[1] = FpuF32::from_i32(master).0;
        set_ret(c, master as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetPitchBend called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_pitch_bend(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bc6b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_pitch_bend)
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
        let r = set_pitch_bend(c, x0, x1 as i32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelGetPosition called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_get_position(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4318;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_get_position)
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
        let r = channel_get_position(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SetChannelParam6a called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_channel_param6a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_channel_param6a)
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
        let r = set_channel_param6a(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ApplyChannelParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_apply_channel_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8cc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_apply_channel_params)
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
        let r = apply_channel_params(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelAddDsp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_add_dsp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c5068;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_add_dsp)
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
        let r = channel_add_dsp(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ChannelRemoveDsp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_remove_dsp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c5128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_channel_remove_dsp)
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
        let r = channel_remove_dsp(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Shutdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_shutdown(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_shutdown)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = shutdown(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ParsePtHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_pt_header(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bbda0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_pt_header)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = parse_pt_header(c, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// The installed functions of this file: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5320, a_shutdown, "SND_Shutdown"),
    (0x003b_5440, a_is_initialized, "SND_IsInitialized"),
    (0x003b_5540, a_service, "SND_Service"),
    (0x003b_5f60, a_get_output_latency, "SND_GetOutputLatency"),
    (0x003b_8790, a_set_pitch, "SND_SetPitch"),
    (0x003b_8838, a_set_channel_param6a, "SND_SetChannelParam6a"),
    (0x003b_89e0, a_stop, "SND_Stop"),
    (0x003b_8c00, a_set_pan, "SND_SetPan"),
    (
        0x003b_8cc8,
        a_apply_channel_params,
        "SND_ApplyChannelParams",
    ),
    (0x003b_8d30, a_remove_dsp, "SND_RemoveDsp"),
    (0x003b_bda0, a_parse_pt_header, "SND_ParsePtHeader"),
    (0x003b_c530, a_free_pan_tables, "SND_FreePanTables"),
    (0x003b_c6b8, a_set_pitch_bend, "SND_SetPitchBend"),
    (0x003b_a550, a_channel_release, "SND_ChannelRelease"),
    (0x003b_a6e8, a_handle_to_channel, "SND_HandleToChannel"),
    (0x003b_a7b0, a_channel_calc_volume, "SND_ChannelCalcVolume"),
    (0x003b_a938, a_channel_calc_pitch, "SND_ChannelCalcPitch"),
    (0x003b_aa00, a_next_handle_channel, "SND_NextHandleChannel"),
    (
        0x003c_4318,
        a_channel_get_position,
        "SND_ChannelGetPosition",
    ),
    (0x003c_5068, a_channel_add_dsp, "SND_ChannelAddDsp"),
    (0x003c_5128, a_channel_remove_dsp, "SND_ChannelRemoveDsp"),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// A machine whose sound state has `n` free channels.
    fn machine(n: usize) -> Box<Cpu> {
        let mut c = Cpu::detached();
        let s = snd(&mut c);
        s.driver.channel_count = n as i16;
        s.channels = vec![Channel::default(); n];
        c
    }
    fn playing(c: &mut Cpu, i: usize, handle: i32, key: u8, master: bool) {
        let ch = &mut snd(c).channels[i];
        ch.handle = handle;
        ch.status = Channel::STATUS_PLAYING;
        ch.patch_key = key;
        ch.patch_master = master as u8;
    }

    #[test]
    fn a_handle_names_its_first_channel_while_it_plays() {
        let mut c = machine(4);
        playing(&mut c, 2, 0x0300 | 2, 0, false);
        assert_eq!(handle_to_channel(&mut c, 0x0302), 2);
        // Negative, past the table, free, or another handle by now.
        assert_eq!(handle_to_channel(&mut c, u64::MAX), ERR_HANDLE);
        assert_eq!(handle_to_channel(&mut c, 0x0305), ERR_HANDLE);
        assert_eq!(handle_to_channel(&mut c, 0x0402), ERR_HANDLE);
        snd(&mut c).channels[2].status = Channel::STATUS_FREE;
        assert_eq!(handle_to_channel(&mut c, 0x0302), ERR_HANDLE);
        // The handle is compared as the whole register.
        playing(&mut c, 1, 0x0101, 0, false);
        assert_eq!(handle_to_channel(&mut c, 0x1_0000_0101), ERR_HANDLE);
        assert_eq!(handle_to_channel(&mut c, 0x0101), 1);
    }

    #[test]
    fn a_walk_visits_the_playing_channels_of_the_key() {
        let mut c = machine(6);
        // No key: the first channel once.
        playing(&mut c, 0, 0x100, 0, false);
        let mut at = WALK_START;
        assert!(next_handle_channel_value(&mut c, 0, &mut at));
        assert_eq!(at, 0);
        assert!(!next_handle_channel_value(&mut c, 0, &mut at));
        // Key 7 on 1, 3 (playing), 4 (no handle) and 5 (waiting).
        playing(&mut c, 1, 0x201, 7, true);
        playing(&mut c, 3, 0x203, 7, false);
        playing(&mut c, 4, -1, 7, false);
        playing(&mut c, 5, 0x205, 7, false);
        snd(&mut c).channels[5].status = Channel::STATUS_WAITING;
        let mut seen = Vec::new();
        let mut at = WALK_START;
        while next_handle_channel_value(&mut c, 1, &mut at) {
            seen.push(at);
        }
        assert_eq!(seen, [1, 3]);
        assert_eq!(at, 6);
    }

    #[test]
    fn the_guest_cursor_is_written_on_every_step() {
        const CURSOR: u32 = 0x0010_0000;
        let mut c = machine(3);
        playing(&mut c, 0, 0x100, 2, true);
        playing(&mut c, 2, 0x102, 2, false);
        c.sw(CURSOR, u32::MAX as u64);
        assert!(next_handle_channel(&mut c, 0, CURSOR));
        assert_eq!(c.lw(CURSOR) as u32, 0);
        assert!(next_handle_channel(&mut c, 0, CURSOR));
        assert_eq!(c.lw(CURSOR) as u32, 2);
        assert!(!next_handle_channel(&mut c, 0, CURSOR));
        assert_eq!(c.lw(CURSOR) as u32, 3);
    }

    #[test]
    fn releasing_frees_or_lets_the_master_wait() {
        let mut c = machine(4);
        snd(&mut c).driver.audio_tick = 77;
        // Alone: freed at the tick.
        playing(&mut c, 0, 0x100, 0, false);
        assert_eq!(channel_release(&mut c, 0), 77);
        let ch = snd(&mut c).channels[0];
        assert_eq!((ch.status, ch.start_tick), (Channel::STATUS_FREE, 77));

        // A playing master of two waits.
        playing(&mut c, 1, 0x101, 5, true);
        playing(&mut c, 2, 0x102, 5, false);
        assert_eq!(channel_release(&mut c, 1), 2);
        assert_eq!(snd(&mut c).channels[1].status, Channel::STATUS_WAITING);
        // The other one then frees both.
        assert_eq!(channel_release(&mut c, 2), 77);
        for i in [1, 2] {
            let ch = snd(&mut c).channels[i];
            assert_eq!(
                (ch.status, ch.patch_key, ch.patch_master, ch.start_tick),
                (Channel::STATUS_FREE, 0, 0, 77)
            );
        }
    }

    #[test]
    fn full_levels_give_full_volume() {
        let mut c = machine(1);
        {
            let s = snd(&mut c);
            s.driver.master_volume = 127;
            let ch = &mut s.channels[0];
            ch.builtin_vol = 127;
            ch.volume = 127 << 16;
            ch.env_level = 127 << 16;
        }
        let (v, master) = channel_calc_volume(&mut c, 0);
        assert_eq!((v.0, master), (0x3f80_0000, 127));
        assert_eq!(snd(&mut c).channels[0].final_volume.0, 0x3f80_0000);
        // The volume curve is a guest table of `s8`, looked up at `volume * 127`.
        const CURVE: u32 = 0x0010_0000;
        c.sb(CURVE + 127, 64);
        snd(&mut c).channels[0].vol_table = CURVE;
        let (v, _) = channel_calc_volume(&mut c, 0);
        let want = (FpuF32::from_i32(64) * FpuF32::from_i32(127)).div(F_LEVEL_MAX);
        assert_eq!(v, want);
    }

    #[test]
    fn control_cents_scale_around_the_centre() {
        assert_eq!(control_cents(0x40, 200), 0);
        assert_eq!(control_cents(0x80, 200), 200);
        assert_eq!(control_cents(0, 200) as i32, -200);
    }

    #[test]
    fn service_without_a_due_tick_counts_the_call() {
        let mut c = machine(0);
        {
            let d = &mut snd(&mut c).driver;
            d.installed = 1;
            d.timer_hz = 100;
            d.audio_tick = 5;
        }
        assert_eq!(service(&mut c, 100).ok(), Some(100));
        assert_eq!(snd(&mut c).driver.server_tick, 1);
        snd(&mut c).driver.installed = 0;
        assert_eq!(service(&mut c, 100).ok(), Some(0));
    }

    #[test]
    fn source_azimuths_read_one_flat_table() {
        let mut d = Driver::default();
        d.azimuths[1][0] = 11;
        d.azimuths[5][5] = 55;
        assert_eq!(source_azimuth(&d, 1, 0), 11);
        // Past a row is the next row, as the old offset arithmetic read it.
        assert_eq!(source_azimuth(&d, 0, 6), 11);
        assert_eq!(source_azimuth(&d, 5, 5), 55);
    }
}
