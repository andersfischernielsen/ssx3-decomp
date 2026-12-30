//! Sound handles and voice channels of the EA sound driver: looking a handle up, walking the
//! channels it owns, setting their pitch and pan, stopping and releasing them, the volume and
//! pitch each channel ends up with, and the driver's service call and default lock hooks.
//!
//! A handle names the first channel of a sound in its low byte. A sound with several voices
//! gives all its channels the same group byte; one of them is the group's master.
//!
//! The driver state block ([`STATE`]) and the channel table stay in guest memory, reached
//! through the named offsets below: the mixer, the voice allocator and the driver tick share
//! them. Other guest functions are called by address. The walk over a handle's channels keeps
//! its position either in a guest word (the installed entry) or in a Rust value (the callers in
//! this file).
//!
//! Left out on purpose: cycle charges, event delivery inside the loops, saved registers and the
//! scratch the old code left in registers that are not results.

use crate::abi::{arg, arg64, ret, set_fret, set_ret};
use crate::call::Unwound;
use crate::guest_call::call_words;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. ---------------------------------------------------------

const TICK: u32 = 0x003b_55f0;
const HANDLE_TO_CHANNEL: u32 = 0x003b_a6e8;
const MUTEX_LOCK: u32 = 0x003c_3380;
const MUTEX_UNLOCK: u32 = 0x003c_33e0;

// --- Guest data. --------------------------------------------------------------------------------

/// The driver state block (`SNDGLOBALSTATE`).
const STATE: u32 = 0x0050_a8e8;
/// `s8`: nonzero once the driver runs.
const ST_INSTALLED: u32 = 0x174;
/// `s8`: the master volume, 0..127.
const ST_MASTER_VOLUME: u32 = 0x175;
/// `s16`: the number of channels.
const ST_CHANNEL_COUNT: u32 = 0x17e;
/// `u32`: driver ticks run so far (`SND_Tick` counts them).
const ST_TICKS: u32 = 0x180;
/// The channel table.
const ST_CHANNELS: u32 = 0x1f0;
/// `u32`: service calls since the service rate last changed.
const ST_SERVICE_CALLS: u32 = 0x330;
/// `s16`: the service rate the two counters belong to.
const ST_SERVICE_RATE: u32 = 0x334;

// Channel fields (`CHANPUB`).
const CH_SIZE: u32 = 0x8c;
/// `s32`: the handle the channel plays, negative when it has none.
const CH_HANDLE: u32 = 0x00;
const CH_AZIMUTH: u32 = 0x1c;
const CH_ELEVATION: u32 = 0x1e;
/// `u8`: the group the channel belongs to, 0 for a sound with one channel.
const CH_GROUP: u32 = 0x26;
/// `u8`: nonzero on the group's master channel.
const CH_GROUP_MASTER: u32 = 0x27;
/// `s8`: the patch's own volume.
const CH_PATCH_VOLUME: u32 = 0x2b;
/// `u32`: the driver tick at which the channel was released.
const CH_RELEASE_TICK: u32 = 0x2c;
/// `s16`: the volume set on the handle (the whole part of a 16.16 value).
const CH_SET_VOLUME: u32 = 0x3a;
/// `s16`: the envelope level (the whole part of a 16.16 value).
const CH_ENVELOPE_LEVEL: u32 = 0x42;
/// `float`: the final volume, 0..1.
const CH_VOLUME: u32 = 0x48;
/// `u16`: the patch's own azimuth.
const CH_PATCH_AZIMUTH: u32 = 0x4c;
/// `s8`: the pitch bend position, [`BEND_CENTRE`] in the middle.
const CH_BEND: u32 = 0x64;
/// `u8`: positions in the two low frequency oscillator tables.
const CH_VOLUME_LFO_POS: u32 = 0x67;
const CH_PITCH_LFO_POS: u32 = 0x68;
/// `s8`: one of the `ALLOCATED_*` values.
const CH_ALLOCATED: u32 = 0x69;
/// `s8*`: volume curve, or null.
const CH_VOLUME_TABLE: u32 = 0x70;
/// `s8*`: pitch bend curve, or null.
const CH_BEND_TABLE: u32 = 0x74;
/// `s8*`: volume oscillator, or null.
const CH_VOLUME_LFO: u32 = 0x78;
/// `s8*`: pitch oscillator, or null.
const CH_PITCH_LFO: u32 = 0x7c;
/// `s16`: the pitch oscillator's depth in cents.
const CH_PITCH_LFO_DEPTH: u32 = 0x80;
/// `s16`: the pitch bend's range in cents.
const CH_BEND_RANGE: u32 = 0x82;
/// `s16`: the note's pitch in cents.
const CH_DETUNE: u32 = 0x84;
/// `u16`: the pitch factor of note, bend and oscillator (4.12), 0 when it is out of date.
const CH_PITCH_CACHE: u32 = 0x86;
/// `u16`: the pitch factor set on the handle (4.12).
const CH_SET_PITCH: u32 = 0x88;
/// `u16`: the final pitch factor (4.12).
const CH_PITCH: u32 = 0x8a;

const ALLOCATED_FREE: u32 = 0;
const ALLOCATED_PLAYING: u32 = 1;
/// A group master that has finished and waits for the rest of its group.
const ALLOCATED_WAITING: u32 = 2;

// Play option fields (`SNDPLAYOPTS`).
const OPT_VOLUME: u32 = 0x00;
const OPT_BEND: u32 = 0x01;
const OPT_KEY: u32 = 0x02;
const OPT_VELOCITY: u32 = 0x03;
const OPT_DRY: u32 = 0x04;
const OPT_FX: u32 = 0x05;
const OPT_AZIMUTH: u32 = 0x08;
const OPT_ELEVATION: u32 = 0x0a;
const OPT_PITCH_MULT: u32 = 0x0c;
const OPT_TIME_MULT: u32 = 0x0e;
/// `u16`: another 4.12 factor.
const OPT_MULT_10: u32 = 0x10;
const OPT_FILTER: u32 = 0x12;
const OPT_LOWPASS: u32 = 0x14;
const OPT_HIGHPASS: u32 = 0x16;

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
const LEVEL_MAX: u64 = 0x7f;
const MIDDLE_C: u64 = 0x3c;
/// 1.0 as a 4.12 factor.
const FACTOR_ONE: u64 = 0x1000;
/// 127.0, full volume.
const F_LEVEL_MAX: FpuF32 = FpuF32(0x42fe_0000);
/// 127.0 * 127.0 * 127.0.
const F_LEVEL_MAX_CUBED: FpuF32 = FpuF32(0x49fa_0bf8);

// --- Helpers. -----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The address of channel `index`; the table pointer is read each time.
fn channel_at(c: &mut Cpu, index: u32) -> u32 {
    rd32(c, STATE + ST_CHANNELS).wrapping_add(index.wrapping_mul(CH_SIZE))
}

// --- Driver state. ------------------------------------------------------------------------------

/// `s8 SND_IsInitialized(void)` (0x3b5440): the driver's installed flag, nonzero once it runs.
pub fn is_initialized(c: &mut Cpu) -> i32 {
    c.lb(STATE + ST_INSTALLED) as i32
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
    if c.lb(STATE + ST_INSTALLED) == 0 {
        return Ok(0);
    }
    if c.lh(STATE + ST_SERVICE_RATE) != rate {
        c.sh(STATE + ST_SERVICE_RATE, rate);
        wr32(c, STATE + ST_TICKS, 0);
        wr32(c, STATE + ST_SERVICE_CALLS, 0);
    }
    let calls = rd32(c, STATE + ST_SERVICE_CALLS).wrapping_add(1);
    wr32(c, STATE + ST_SERVICE_CALLS, calls);
    let ticks = rd32(c, STATE + ST_TICKS);
    let scaled = calls.wrapping_mul(TICKS_PER_SECOND);
    // The hardware's quotient for a zero divisor is all ones.
    let due = scaled.checked_div(rate as u32).unwrap_or(u32::MAX);
    if due < ticks {
        return Ok(scaled);
    }
    loop {
        call_words(c, TICK, &[])?;
        if due < rd32(c, STATE + ST_TICKS) {
            return Ok(1);
        }
    }
}

/// `void SND_DefaultLock(void)` (0x3b5860): the driver's default lock hook, which takes its
/// recursive mutex. Returns the whole register `SND_MutexLock` leaves in `v0`.
pub fn default_lock(c: &mut Cpu) -> R<u64> {
    call_words(c, MUTEX_LOCK, &[])
}

/// `void SND_DefaultUnlock(void)` (0x3b5880): the driver's default unlock hook, which gives its
/// recursive mutex back. Returns the whole register `SND_MutexUnlock` leaves in `v0`.
pub fn default_unlock(c: &mut Cpu) -> R<u64> {
    call_words(c, MUTEX_UNLOCK, &[])
}

// --- Handles. -----------------------------------------------------------------------------------

/// `int SND_HandleToChannel(int handle)` (0x3ba6e8): the first channel of a handle (its low
/// byte), or -8 when the handle is negative, its channel is past the table or free, or the
/// channel plays another handle by now. The handle is tested and compared as a whole register.
pub fn handle_to_channel(c: &mut Cpu, handle: u64) -> u32 {
    if (handle as i64) < 0 {
        return ERR_HANDLE;
    }
    let index = handle & HANDLE_CHANNEL_MASK;
    if index as i64 >= c.lh(STATE + ST_CHANNEL_COUNT) as i64 {
        return ERR_HANDLE;
    }
    let ch = channel_at(c, index as u32);
    if c.lb(ch.wrapping_add(CH_ALLOCATED)) == 0 || c.lw(ch.wrapping_add(CH_HANDLE)) != handle {
        return ERR_HANDLE;
    }
    index as u32
}

/// Where a channel walk keeps its position. The guest word stays live: it can lie inside the
/// memory the walk reads.
enum WalkCursor<'a> {
    Owned(&'a mut u32),
    Guest(u32),
}

impl WalkCursor<'_> {
    fn read(&self, c: &mut Cpu) -> u32 {
        match self {
            Self::Owned(index) => **index,
            Self::Guest(at) => rd32(c, *at),
        }
    }

    fn write(&mut self, c: &mut Cpu, index: u32) {
        match self {
            Self::Owned(at) => **at = index,
            Self::Guest(at) => wr32(c, *at, index),
        }
    }
}

/// `int SND_NextHandleChannel(int first, int* cursor)` (0x3baa00): step a walk over the channels
/// of the sound whose first channel is `first`. The walk starts with `*cursor` negative; 1 means
/// `*cursor` is the next channel, 0 that there are no more.
///
/// A sound without a group has the one channel `first`. Otherwise the playing channels of the
/// same group that have a handle follow in table order, and the cursor is stored on every
/// channel passed over.
pub fn next_handle_channel(c: &mut Cpu, first: u32, cursor: u32) -> bool {
    walk_step(c, first, &mut WalkCursor::Guest(cursor))
}

/// [`next_handle_channel`] with the walk's position in a Rust value.
fn next_handle_channel_value(c: &mut Cpu, first: u32, cursor: &mut u32) -> bool {
    walk_step(c, first, &mut WalkCursor::Owned(cursor))
}

fn walk_step(c: &mut Cpu, first: u32, cursor: &mut WalkCursor<'_>) -> bool {
    let ch = channel_at(c, first);
    let group = c.lbu(ch.wrapping_add(CH_GROUP));
    let last = cursor.read(c);
    if group == 0 {
        if last as i32 >= 0 {
            return false;
        }
        cursor.write(c, first);
        return true;
    }
    let mut next = last.wrapping_add(1);
    loop {
        cursor.write(c, next);
        if next as i32 >= c.lh(STATE + ST_CHANNEL_COUNT) as i32 {
            return false;
        }
        let index = cursor.read(c);
        let ch = channel_at(c, index);
        if c.lbu(ch.wrapping_add(CH_GROUP)) == group
            && c.lb(ch.wrapping_add(CH_ALLOCATED)) as u32 == ALLOCATED_PLAYING
            && rd32(c, ch.wrapping_add(CH_HANDLE)) as i32 >= 0
        {
            return true;
        }
        next = index.wrapping_add(1);
    }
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
        let slot = channel_at(c, index).wrapping_add(CH_SET_PITCH);
        if c.lhu(slot) == pitch {
            return Ok(0);
        }
        c.sh(slot, pitch);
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

/// `int SND_IsHandleDone(int handle)` (0x3b8ab8): 1 when the handle no longer names a playing
/// sound (`SND_HandleToChannel` answers a negative word), else 0. The handle is passed on as the
/// whole register.
pub fn is_handle_done(c: &mut Cpu, handle: u64) -> R<u32> {
    let channel = call_words(c, HANDLE_TO_CHANNEL, &[handle])?;
    Ok(channel as u32 >> 31)
}

/// `int SND_SetPan(int handle, int azimuth, int elevation)` (0x3b8c00): turn every channel of a
/// handle to the patch's azimuth plus `azimuth` (it wraps at 16 bits) and to `elevation`, kept
/// within -0x4000..=0x3fff, and apply it. The elevation is limited as a whole register. Returns
/// the handle's first channel or the error of `SND_HandleToChannel`, as the whole register.
pub fn set_pan(c: &mut Cpu, handle: u64, azimuth: u32, elevation: u64) -> R<u64> {
    let elevation = (elevation as i64).clamp(ELEVATION_MIN, ELEVATION_MAX) as u64;
    let first = call_words(c, HANDLE_TO_CHANNEL, &[handle])?;
    if (first as i64) < 0 {
        return Ok(first);
    }
    let mut index = WALK_START;
    while next_handle_channel_value(c, first as u32, &mut index) {
        let ch = channel_at(c, index);
        let patch_azimuth = c.lhu(ch.wrapping_add(CH_PATCH_AZIMUTH)) as u32;
        c.sh(ch.wrapping_add(CH_ELEVATION), elevation);
        let turned = patch_azimuth.wrapping_add(azimuth);
        c.sh(ch.wrapping_add(CH_AZIMUTH), turned as u64);
        crate::snd::call_channel_apply_pan(c, index)?;
    }
    Ok(first)
}

/// `int SND_InitPlayParams(SNDPLAYOPTS* opts)` (0x3ba020): fill a block of play options with the
/// defaults: full volume, velocity, dry and effect levels, the bend centred, middle C, straight
/// ahead, all factors 1.0, no filter and the lowpass wide open. Bytes 6 and 7 are left alone.
/// Always 0.
pub fn init_play_params(c: &mut Cpu, opts: u32) -> u32 {
    let at = |offset: u32| opts.wrapping_add(offset);
    c.sb(at(OPT_KEY), MIDDLE_C);
    c.sh(at(OPT_MULT_10), FACTOR_ONE);
    c.sh(at(OPT_LOWPASS), 0xffff);
    c.sb(at(OPT_BEND), BEND_CENTRE as u64);
    c.sb(at(OPT_FX), LEVEL_MAX);
    c.sh(at(OPT_ELEVATION), 0);
    c.sh(at(OPT_PITCH_MULT), FACTOR_ONE);
    c.sh(at(OPT_TIME_MULT), FACTOR_ONE);
    c.sh(at(OPT_FILTER), 0);
    c.sh(at(OPT_HIGHPASS), 0);
    c.sb(at(OPT_VELOCITY), LEVEL_MAX);
    c.sb(at(OPT_VOLUME), LEVEL_MAX);
    c.sb(at(OPT_DRY), LEVEL_MAX);
    c.sh(at(OPT_AZIMUTH), 0);
    0
}

// --- Channels. ----------------------------------------------------------------------------------

/// Free channel `ch`: not allocated, in no group, not a master, released at the current tick.
/// Returns that tick.
fn free_channel(c: &mut Cpu, ch: u32) -> u32 {
    c.sb(ch.wrapping_add(CH_ALLOCATED), ALLOCATED_FREE as u64);
    c.sb(ch.wrapping_add(CH_GROUP), 0);
    c.sb(ch.wrapping_add(CH_GROUP_MASTER), 0);
    let tick = rd32(c, STATE + ST_TICKS);
    wr32(c, ch.wrapping_add(CH_RELEASE_TICK), tick);
    tick
}

/// `void SND_ChannelRelease(int index)` (0x3ba550): release a channel. One without a group is
/// freed. In a group, the allocated channels with a handle are counted and the last one marked
/// as master is the group's master:
///
/// - the only channel left of the group is freed;
/// - when only a waiting master and this channel are left, both are freed;
/// - a playing master is not freed but set to wait for its group;
/// - any other channel is freed and so leaves the group.
///
/// Without a master the function still reads, and can free or set waiting, the record before
/// the table (index -1). `index` is compared with the master as a whole register. The returned
/// word is what the function leaves in `v0`: the release tick, or 2 for a master set to wait.
pub fn channel_release(c: &mut Cpu, index: u64) -> u32 {
    let table = rd32(c, STATE + ST_CHANNELS);
    let ch = table.wrapping_add((index as u32).wrapping_mul(CH_SIZE));
    let group = c.lbu(ch.wrapping_add(CH_GROUP));
    if group == 0 {
        return free_channel(c, ch);
    }
    let mut members = 0u32;
    let mut master = -1i32;
    let mut other = table;
    for i in 0..c.lh(STATE + ST_CHANNEL_COUNT) as i32 {
        if c.lbu(other.wrapping_add(CH_GROUP)) == group
            && rd32(c, other.wrapping_add(CH_HANDLE)) as i32 >= 0
            && c.lb(other.wrapping_add(CH_ALLOCATED)) as u32 != ALLOCATED_FREE
        {
            members += 1;
            if c.lbu(other.wrapping_add(CH_GROUP_MASTER)) != 0 {
                master = i;
            }
        }
        other = other.wrapping_add(CH_SIZE);
    }
    if members == 1 {
        return free_channel(c, ch);
    }
    let is_master = index == master as i64 as u64;
    let master_state = channel_at(c, master as u32).wrapping_add(CH_ALLOCATED);
    let allocated = c.lb(master_state) as u32;
    if allocated == ALLOCATED_WAITING && !is_master && members == 2 {
        free_channel(c, ch);
        // The table pointer is read again before each store.
        for field in [CH_ALLOCATED, CH_GROUP, CH_GROUP_MASTER] {
            let master = channel_at(c, master as u32);
            c.sb(master.wrapping_add(field), 0);
        }
        let master = channel_at(c, master as u32);
        let tick = rd32(c, STATE + ST_TICKS);
        wr32(c, master.wrapping_add(CH_RELEASE_TICK), tick);
        return tick;
    }
    if allocated == ALLOCATED_PLAYING && is_master {
        c.sb(master_state, ALLOCATED_WAITING as u64);
        return ALLOCATED_WAITING;
    }
    free_channel(c, ch)
}

/// `float SND_ChannelCalcVolume(int index)` (0x3ba7b0): work out a channel's final volume and
/// store it in the channel after every step, since the tables the later steps read may overlap
/// it:
///
/// - the patch's volume, the volume set on the handle and the envelope level, each 0..127, as
///   one 32-bit product over `127^3`;
/// - times the volume oscillator's byte over 127, if the channel has one;
/// - looked up in the volume curve at `volume * 127`, if the channel has one;
/// - times the master volume over 127.
///
/// Returns the volume and the master volume it was scaled by.
pub fn channel_calc_volume(c: &mut Cpu, index: u32) -> (FpuF32, i32) {
    let ch = channel_at(c, index);
    let out = ch.wrapping_add(CH_VOLUME);
    let patch = c.lb(ch.wrapping_add(CH_PATCH_VOLUME)) as u32;
    let set = c.lh(ch.wrapping_add(CH_SET_VOLUME)) as u32;
    let envelope = c.lh(ch.wrapping_add(CH_ENVELOPE_LEVEL)) as u32;
    let lfo = rd32(c, ch.wrapping_add(CH_VOLUME_LFO));
    let product = patch.wrapping_mul(set).wrapping_mul(envelope);
    let mut volume = FpuF32::from_i32(product as i32).div(F_LEVEL_MAX_CUBED);
    wr32(c, out, volume.0);
    if lfo != 0 {
        let at = c.lbu(ch.wrapping_add(CH_VOLUME_LFO_POS)) as u32;
        let factor = c.lb(lfo.wrapping_add(at)) as i32;
        volume = (volume * FpuF32::from_i32(factor)).div(F_LEVEL_MAX);
        wr32(c, out, volume.0);
    }
    let curve = rd32(c, ch.wrapping_add(CH_VOLUME_TABLE));
    if curve != 0 {
        let at = (volume * F_LEVEL_MAX).to_i32() as u32;
        volume = FpuF32::from_i32(c.lb(curve.wrapping_add(at)) as i32);
        wr32(c, out, volume.0);
    }
    let master = c.lb(STATE + ST_MASTER_VOLUME) as i32;
    volume = (volume * FpuF32::from_i32(master)).div(F_LEVEL_MAX);
    wr32(c, out, volume.0);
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
/// The channel's address is kept across that call; its two factors are read after it. Returns
/// the 32-bit product shifted right by 12 with its sign; the channel stores its low half.
pub fn channel_calc_pitch(c: &mut Cpu, index: u32) -> R<u32> {
    let ch = channel_at(c, index);
    let cache = ch.wrapping_add(CH_PITCH_CACHE);
    if c.lhu(cache) == 0 {
        let range = c.lh(ch.wrapping_add(CH_BEND_RANGE)) as u32;
        let mut cents = c.lh(ch.wrapping_add(CH_DETUNE)) as u32;
        if range != 0 {
            let curve = rd32(c, ch.wrapping_add(CH_BEND_TABLE));
            let mut bend = c.lb(ch.wrapping_add(CH_BEND)) as u32;
            if curve != 0 {
                bend = c.lb(curve.wrapping_add(bend)) as u32;
            }
            cents = cents.wrapping_add(control_cents(bend, range));
        }
        let lfo = rd32(c, ch.wrapping_add(CH_PITCH_LFO));
        if lfo != 0 {
            let at = c.lbu(ch.wrapping_add(CH_PITCH_LFO_POS)) as u32;
            let depth = c.lh(ch.wrapping_add(CH_PITCH_LFO_DEPTH)) as u32;
            let level = c.lb(lfo.wrapping_add(at)) as u32;
            cents = cents.wrapping_add(control_cents(level, depth));
        }
        let factor = crate::snd::call_cents_to_pitch(c, cents)?;
        c.sh(cache, factor as u64);
    }
    let cached = c.lhu(cache) as u32;
    let set = c.lhu(ch.wrapping_add(CH_SET_PITCH)) as u32;
    let pitch = (cached.wrapping_mul(set) as i32 >> 12) as u32;
    c.sh(ch.wrapping_add(CH_PITCH), pitch as u64);
    Ok(pitch)
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Return to the caller with a whole `v0`; an unwind leaves the machine as the callee left it.
fn done(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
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
    done(c, ra, r);
}

fn a_default_lock(c: &mut Cpu) {
    adapt(c, e_default_lock)
}

fn e_default_lock(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(default_lock(c)?))
}

fn a_default_unlock(c: &mut Cpu) {
    adapt(c, e_default_unlock)
}

fn e_default_unlock(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(default_unlock(c)?))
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

fn a_is_handle_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = is_handle_done(c, arg64(c, 0)).map(sx);
    done(c, ra, r);
}

fn a_set_pan(c: &mut Cpu) {
    adapt(c, e_set_pan)
}

fn e_set_pan(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(set_pan(c, a.d(0), a.w(1), a.d(2))?))
}

fn a_init_play_params(c: &mut Cpu) {
    adapt(c, e_init_play_params)
}

fn e_init_play_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(init_play_params(c, a.w(0))))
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
    done(c, ra, r);
}

fn a_next_handle_channel(c: &mut Cpu) {
    adapt(c, e_next_handle_channel)
}

fn e_next_handle_channel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(next_handle_channel(c, a.w(0), a.w(1)) as u32))
}

/// The installed functions of this file: (address, adapter, name).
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
        done(c, ra, r);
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
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_IsHandleDone called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_handle_done(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b8ab8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_handle_done)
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
        let r = is_handle_done(c, ssx3_ee_rt::cpu::sx(x0)).map(sx);
        done(c, ra, r);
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
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_InitPlayParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_play_params(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ba020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init_play_params)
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
        let v = init_play_params(c, x0);
        set_ret(c, v);
        ret(c);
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
        done(c, ra, r);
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
        done(c, ra, r);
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

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5440, a_is_initialized, "SND_IsInitialized"),
    (0x003b_5540, a_service, "SND_Service"),
    (0x003b_5860, a_default_lock, "SND_DefaultLock"),
    (0x003b_5880, a_default_unlock, "SND_DefaultUnlock"),
    (0x003b_8790, a_set_pitch, "SND_SetPitch"),
    (0x003b_89e0, a_stop, "SND_Stop"),
    (0x003b_8ab8, a_is_handle_done, "SND_IsHandleDone"),
    (0x003b_8c00, a_set_pan, "SND_SetPan"),
    (0x003b_a020, a_init_play_params, "SND_InitPlayParams"),
    (0x003b_a550, a_channel_release, "SND_ChannelRelease"),
    (0x003b_a6e8, a_handle_to_channel, "SND_HandleToChannel"),
    (0x003b_a7b0, a_channel_calc_volume, "SND_ChannelCalcVolume"),
    (0x003b_a938, a_channel_calc_pitch, "SND_ChannelCalcPitch"),
    (0x003b_aa00, a_next_handle_channel, "SND_NextHandleChannel"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill, vectors};

    const SEEDS: u32 = 400;

    /// This module's gate word and magic, and its private fixture range.
    const BASE: u32 = DATA + 0x61_0000;
    const SPAN: u32 = 0x8000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0001;
    /// The fakes' call counter, the call that unwinds, and the call that stores `MUT_VAL` at
    /// `MUT_ADDR` (a callee changing what its caller reads next).
    const FAKE_N: u32 = BASE + 0x04;
    const UNWIND_AT: u32 = BASE + 0x08;
    const MUT_AT: u32 = BASE + 0x0c;
    const MUT_ADDR: u32 = BASE + 0x10;
    const MUT_VAL: u32 = BASE + 0x14;
    /// What the function left: `v0`, `pc`, (unused), `f0`, `f1`. `sp` is not compared: the typed
    /// side keeps no frame.
    const RESULT: u32 = BASE + 0x20;
    /// The fakes' whole `v0` by call index.
    const ANSWERS: u32 = BASE + 0x40;
    /// By call index (0x20 bytes each): the whole `a0` where the callee reads it and the entry
    /// address.
    const JOURNAL: u32 = BASE + 0x400;
    const JOURNAL_LEN: u32 = 16;

    /// Two channel tables with a spare record on either side.
    const CHANNELS: u32 = BASE + 0x1000;
    const CHANNELS_B: u32 = BASE + 0x2000;
    const CHANNEL_MAX: u32 = 8;
    /// Byte tables: an oscillator (index 0..=255), the bend curve (index -128..=127) and the
    /// volume curve (filled for index -0x800..0x800).
    const LFO: u32 = BASE + 0x3000;
    const BEND_CURVE: u32 = BASE + 0x3180;
    const VOLUME_CURVE: u32 = BASE + 0x5000;
    const OPTS: u32 = BASE + 0x6000;
    const CURSOR: u32 = BASE + 0x6100;
    /// The part of the driver state block the fixtures fill and compare.
    const STATE_SPAN: u32 = 0x340;

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn rand64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// A 32-bit argument, one time in three with a random upper word.
    fn junk(r: &mut Rng, v: u32) -> u64 {
        if r.next_u32() % 3 == 0 {
            (r.next_u32() as u64) << 32 | v as u64
        } else {
            sx(v)
        }
    }

    fn answer(c: &mut Cpu, n: u32, v: u64) {
        c.bus.write64(ANSWERS + 8 * n, v);
    }

    fn mutate(c: &mut Cpu, at: u32, addr: u32, v: u32) {
        put32(c, MUT_AT, at);
        put32(c, MUT_ADDR, addr);
        put32(c, MUT_VAL, v);
    }

    /// One seed in six unwinds at one of the first `calls` calls.
    fn maybe_unwind(c: &mut Cpu, r: &mut Rng, calls: u32) {
        if r.next_u32() % 6 == 0 {
            put32(c, UNWIND_AT, r.next_u32() % calls);
        }
    }

    // --- Fake callees. --------------------------------------------------------------------------

    thread_local! {
        /// The compared memory as the unwinding fake left it.
        static AT_UNWIND: std::cell::RefCell<Vec<u32>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    /// The fixture range and the driver state block.
    fn snapshot(c: &mut Cpu) -> Vec<u32> {
        let fixture = (0..SPAN / 4).map(|i| BASE + 4 * i);
        let state = (0..STATE_SPAN / 4).map(|i| STATE + 4 * i);
        fixture.chain(state).map(|a| c.bus.read32(a)).collect()
    }

    fn no_effect(_: &mut Cpu) {}

    /// `SND_Tick` counts the tick.
    fn count_tick(c: &mut Cpu) {
        let ticks = c.bus.read32(STATE + ST_TICKS);
        put32(c, STATE + ST_TICKS, ticks.wrapping_add(1));
    }

    /// `SND_ChannelCalcPitch` stores the channel's cached and final pitch.
    fn store_pitch(c: &mut Cpu) {
        let table = c.bus.read32(STATE + ST_CHANNELS);
        let index = c.g[A0][0] as u32;
        let ch = table.wrapping_add(index.wrapping_mul(CH_SIZE));
        let n = c.bus.read32(FAKE_N);
        put16(c, ch.wrapping_add(CH_PITCH_CACHE), 0x5a00 + n);
        put16(c, ch.wrapping_add(CH_PITCH), 0xa500 + n);
    }

    /// A gated fake: counts and journals its call, does what the real callee does to the state
    /// (`effect`), stores the fixture's mutation at the chosen call, clobbers the caller-saved
    /// registers, answers and returns, or unwinds at the chosen call (keeping a snapshot). With
    /// the gate off it runs what the slot held.
    fn fake_common(c: &mut Cpu, reads_a0: bool, effect: fn(&mut Cpu)) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(FAKE_N);
        put32(c, FAKE_N, n + 1);
        let slot = n.min(JOURNAL_LEN - 1);
        let entry = JOURNAL + 0x20 * slot;
        if reads_a0 {
            let a0 = c.g[A0][0];
            c.bus.write64(entry, a0);
        }
        // The entry address: another one inside the callee reaches the same function.
        c.bus.write32(entry + 0x10, c.pc);
        effect(c);
        if n == c.bus.read32(MUT_AT) {
            let a = c.bus.read32(MUT_ADDR);
            let v = c.bus.read32(MUT_VAL);
            put32(c, a, v);
        }
        let unwind = n == c.bus.read32(UNWIND_AT);
        if unwind {
            let s = snapshot(c);
            AT_UNWIND.with(|a| *a.borrow_mut() = s);
        }
        let scratch = [
            AT, V1, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9,
        ];
        for (i, reg) in scratch.into_iter().enumerate() {
            c.g[reg][0] = (0x1111 + i as u64) << 32 | (0x1000 + 0x20 * n as u64 + i as u64);
        }
        for (i, f) in c.f.iter_mut().take(4).enumerate() {
            *f = 0x3f80_0001 + n + i as u32;
        }
        c.f[12] = 0x4000_0001 + n;
        c.f[13] = 0x4040_0001 + n;
        c.g[V0][0] = c.bus.read64(ANSWERS + 8 * slot);
        c.pc = if unwind {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:ident, $reads_a0:expr, $effect:expr $(,)?)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    fake_common(
                        c,
                        $reads_a0,
                        $effect,
                    );
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s13::$slot)), $fake);)*
                });
                put32(c, GATE, MAGIC);
            }
        };
    }

    // The callees of this file outside it, and `SND_HandleToChannel` and `SND_ChannelCalcPitch`,
    // which other functions here call by address. `SND_Tick` and the two mutex functions read no
    // argument, the others `a0`.
    gated_fakes!(
        (fake_tick, OVERRIDE_003B55F0, false, count_tick,),
        (fake_handle_to_channel, OVERRIDE_003BA6E8, true, no_effect,),
        (fake_cents_to_pitch, OVERRIDE_003BA888, true, no_effect,),
        (fake_calc_pitch, OVERRIDE_003BA938, true, store_pitch,),
        (fake_stop_voices, OVERRIDE_003C2440, true, no_effect,),
        (fake_apply_pitch, OVERRIDE_003C25E0, true, no_effect,),
        (fake_mutex_lock, OVERRIDE_003C3380, false, no_effect,),
        (fake_mutex_unlock, OVERRIDE_003C33E0, false, no_effect,),
        (fake_apply_pan, OVERRIDE_003C38E0, true, no_effect,),
    );

    // --- The harness. ---------------------------------------------------------------------------

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    /// A machine at `entry` with random bytes in the driver state block, the channel tables and
    /// the byte tables, table A installed with all its channels, and then the fixture `fix`.
    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, 0x5d10_0000 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        put32(c, FAKE_N, 0);
        put32(c, UNWIND_AT, u32::MAX);
        put32(c, MUT_AT, u32::MAX);
        for n in 0..JOURNAL_LEN {
            let v = rand64(&mut r);
            answer(c, n, v);
        }
        fill(c, &mut r, STATE, STATE_SPAN / 4);
        for table in [CHANNELS, CHANNELS_B] {
            fill(c, &mut r, table - CH_SIZE, (CHANNEL_MAX + 2) * CH_SIZE / 4);
        }
        fill(c, &mut r, LFO, 0x200 / 4);
        fill(c, &mut r, VOLUME_CURVE - 0x800, 0x1000 / 4);
        put32(c, STATE + ST_CHANNELS, CHANNELS);
        put16(c, STATE + ST_CHANNEL_COUNT, CHANNEL_MAX);
        fix(c, &mut r, seed);
    }

    fn run_mapped(entry: u32, typed: fn(&mut Cpu), fix: &Fix, map: fakes::MapFn) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| setup(c, seed, entry, fix),
            map,
            &[],
        );
    }

    fn run(entry: u32, typed: fn(&mut Cpu), fix: &Fix) {
        run_mapped(entry, typed, fix, fakes::kernel_map);
    }

    /// The typed walks step their cursor in Rust: calls of `SND_NextHandleChannel` (the game's
    /// bodies made them) are left out of the comparison.
    fn walk_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] == 0x003b_aa00 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    /// Forced unwinds: for every call index below `calls`, the fake at that index unwinds. Where
    /// the run reaches it, the body must stop there: no later call, nothing stored after it, `pc`
    /// the unwind address; its `v0` and memory (journal included) are the recorded outcome. `sp`
    /// is not compared. Every index must be reached on some seed.
    fn unwinds(entry: u32, typed: fn(&mut Cpu), fix: &Fix, calls: u32) {
        let mut reached = vec![0u32; calls as usize];
        for seed in 0..SEEDS / 8 {
            for n in 0..calls {
                let mut c = crate::difftest::fresh();
                setup(&mut c, seed, entry, fix);
                put32(&mut c, UNWIND_AT, n);
                AT_UNWIND.with(|a| a.borrow_mut().clear());
                typed(&mut c);
                let made = c.bus.read32(FAKE_N);
                if made <= n {
                    continue;
                }
                let at = format!("seed {seed} unwind at call {n}");
                assert_eq!(made, n + 1, "{at}: calls after the unwind");
                assert_eq!(c.pc, 0xdead_0000 | n << 4, "{at}: pc");
                let then = AT_UNWIND.with(|a| a.take());
                let now = snapshot(&mut c);
                assert!(then == now, "{at}: stored after it");
                let mut d = vectors::Digest::default();
                d.u64(c.g[V0][0]);
                for &w in &now {
                    d.u64(w.into());
                }
                vectors::check_outcome(seed * calls + n, &d);
                reached[n as usize] += 1;
            }
        }
        assert!(
            reached.iter().all(|&k| k > 0),
            "unwind sites reached {reached:?}"
        );
    }

    /// Whole `v0` and `pc` into `RESULT`, after a return and after an unwind.
    macro_rules! with_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write32(RESULT + 8, c.pc);
            }
        };
    }

    // --- Driver state. --------------------------------------------------------------------------

    with_v0!(new_is_initialized, a_is_initialized);

    /// The flag byte is signed; the bytes around it are random.
    #[test]
    fn is_initialized_boundary() {
        run(0x003b_5440, new_is_initialized, &|c, r, _| {
            let v = pick(r, &[0, 1, 0x7f, 0x80, 0xff]);
            put8(c, STATE + ST_INSTALLED, v);
        });
    }

    fn service_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let kind = seed % 8;
        let installed = if kind == 0 {
            0
        } else {
            pick(r, &[1, 0x80, 0xff])
        };
        put8(c, STATE + ST_INSTALLED, installed);
        // The rate given, the one stored, calls counted before this one, ticks minus due.
        let small = 1 + r.next_u32() % 100;
        let few = 2 + r.next_u32() % 40;
        let (rate, stored, calls, ahead): (u64, u32, u32, i32) = match kind {
            0 => (small as u64, small, few, -2),
            1 => (small as u64, small, few, 1),
            2 => (small as u64, small, few, 0),
            3 => (small as u64, small, few, -2),
            // A new rate, negative or with only its upper word different.
            4 => {
                let new = [7, 50, 60, 100, 101, -256i64 as u64];
                (pick(r, &new), 0x1234, few, 5)
            }
            5 => (0xffff_ffff_ffff_8000, 0x8000, few, (seed / 8 % 2) as i32),
            6 => (0x5_0000_003c, 0x3c, few, 5),
            // Products past 31 bits.
            _ => match seed / 8 % 4 {
                0 => (100, 100, 0x01ff_ffff, 1),
                1 => (100, 100, 0x01ff_ffff, 0),
                2 => (100, 100, 0x01ff_ffff, -1),
                _ => (1, 1, 21_474_835, 0x30),
            },
        };
        put16(c, STATE + ST_SERVICE_RATE, stored);
        put32(c, STATE + ST_SERVICE_CALLS, calls);
        let due = (calls + 1).wrapping_mul(100) / rate as u32;
        put32(c, STATE + ST_TICKS, due.wrapping_add(ahead as u32));
        if kind == 3 {
            // The first tick changes a counter or the rate: only the ticks are read again.
            match seed / 8 % 4 {
                0 => {}
                1 => mutate(c, 0, STATE + ST_TICKS, due + 1),
                2 => mutate(c, 0, STATE + ST_SERVICE_CALLS, 0x1000),
                _ => mutate(c, 0, STATE + ST_SERVICE_RATE, 1),
            }
        }
        c.g[A0][0] = rate;
        maybe_unwind(c, r, 3);
    }

    /// A zero rate: the quotient is all ones, so only an unwind ends the ticks, also with the
    /// tick counter at its largest value.
    fn service_zero_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put8(c, STATE + ST_INSTALLED, 1);
        put16(c, STATE + ST_SERVICE_RATE, seed % 2);
        put32(c, STATE + ST_TICKS, u32::MAX - 1);
        let calls = r.next_u32();
        put32(c, STATE + ST_SERVICE_CALLS, calls);
        c.g[A0][0] = 0;
    }

    with_v0!(new_service, a_service);

    /// Reached: driver not running; same rate and new rate (compared as a whole register: a
    /// negative one, one with only the upper word different); ticks past, at and before the due
    /// count; one and several rounds of the tick loop; products and quotients past 31 bits; a
    /// zero rate.
    #[test]
    fn service_boundary() {
        run(0x003b_5540, new_service, &service_fix);
        unwinds(0x003b_5540, a_service, &service_fix, 3);
        unwinds(0x003b_5540, a_service, &service_zero_fix, 3);
    }

    fn lock_fix(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        maybe_unwind(c, r, 1);
    }

    with_v0!(new_default_lock, a_default_lock);
    with_v0!(new_default_unlock, a_default_unlock);

    /// One call each; its whole random `v0` comes back.
    #[test]
    fn default_lock_boundary() {
        run(0x003b_5860, new_default_lock, &lock_fix);
        unwinds(0x003b_5860, a_default_lock, &lock_fix, 1);
    }

    #[test]
    fn default_unlock_boundary() {
        run(0x003b_5880, new_default_unlock, &lock_fix);
        unwinds(0x003b_5880, a_default_unlock, &lock_fix, 1);
    }

    // --- Handles. -------------------------------------------------------------------------------

    fn channel(table: u32, index: u32) -> u32 {
        table + index * CH_SIZE
    }

    fn put_channel(c: &mut Cpu, ch: u32, group: u32, handle: u32, allocated: u32) {
        put8(c, ch + CH_GROUP, group);
        put32(c, ch + CH_HANDLE, handle);
        put8(c, ch + CH_ALLOCATED, allocated);
    }

    fn handle_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let count = pick(r, &[8, 8, 8, 3, 1, 0, 0xffff]);
        put16(c, STATE + ST_CHANNEL_COUNT, count);
        let near = [0, count.wrapping_sub(1), count, count + 1, 1, 2];
        let index = pick(r, &near) & 0xff;
        let upper = r.next_u32() & 0x7fff_ff00;
        // One time in four the smallest handle of its channel, 0 for the first.
        let handle = if seed / 32 % 4 == 0 {
            index
        } else {
            upper | index
        };
        let negative = handle | 0x8000_0000;
        let (a0, mut stored) = match seed % 8 {
            0..=3 => (handle as u64, handle),
            // Refused for the sign alone: a negative word, and only a negative upper word.
            4 => (sx(negative), negative),
            5 => (0xffff_ffff_0000_0000 | handle as u64, handle),
            // Not the channel's handle in the upper word alone.
            6 => (0x5_0000_0000 | handle as u64, handle),
            _ => (negative as u64, negative),
        };
        if seed / 8 % 4 == 0 {
            stored ^= pick(r, &[0x100, 0x4000_0000, 0x8000_0000]);
        }
        if index < CHANNEL_MAX {
            let allocated = pick(r, &[1, 1, 2, 0xff, 0]);
            let group = r.next_u32();
            put_channel(c, channel(CHANNELS, index), group, stored, allocated);
        }
        c.g[A0][0] = a0;
    }

    with_v0!(new_handle_to_channel, a_handle_to_channel);

    /// Reached: handle 0 and other small ones, negative handle (word, upper word only), channel at, below and past the count
    /// (also zero and negative counts), free channel, another handle in the channel (one bit off,
    /// or only the upper word), found.
    #[test]
    fn handle_to_channel_boundary() {
        run(0x003b_a6e8, new_handle_to_channel, &handle_fix);
    }

    /// Give both tables' channels groups, handles and states that mostly belong to a walk over
    /// `group`.
    fn mixed_channels(c: &mut Cpu, r: &mut Rng, group: u32) {
        for table in [CHANNELS, CHANNELS_B] {
            for i in 0..CHANNEL_MAX {
                let g = pick(r, &[group, group, group, group, 0, group ^ 1]);
                let positive = r.next_u32() >> 1;
                let h = pick(r, &[0, positive, positive, 0x8000_0000, u32::MAX]);
                let a = pick(r, &[1, 1, 1, 1, 1, 0, 2, 0xff]);
                put_channel(c, channel(table, i), g, h, a);
            }
        }
    }

    fn next_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let group = pick(r, &[1, 0x7f, 0x80, 0xff]);
        mixed_channels(c, r, group);
        let count = pick(r, &[8, 8, 8, 5, 1, 0, 0xffff]);
        put16(c, STATE + ST_CHANNEL_COUNT, count);
        let first = r.next_u32() % CHANNEL_MAX;
        let own = if seed % 3 == 0 { 0 } else { group };
        put8(c, channel(CHANNELS, first) + CH_GROUP, own);
        // The cursor word, one time in four the handle of a channel the walk can visit.
        let cursor = if seed / 3 % 4 == 0 {
            channel(CHANNELS, r.next_u32() % CHANNEL_MAX) + CH_HANDLE
        } else {
            CURSOR
        };
        let last = count as i16 as u32;
        let start = [
            u32::MAX,
            u32::MAX,
            0,
            first,
            last.wrapping_sub(2),
            last.wrapping_sub(1),
            last,
            -5i32 as u32,
        ];
        let at = pick(r, &start);
        put32(c, cursor, at);
        c.g[A0][0] = junk(r, first);
        c.g[A1][0] = junk(r, cursor);
    }

    with_v0!(new_next, a_next_handle_channel);

    /// Reached: no group with the cursor negative, zero and positive; a group with the cursor at
    /// the end at once, a channel found, the table run out after passing channels over; every
    /// reason to pass one over (group, state, handle); zero and negative counts; a cursor that
    /// starts below -1; the cursor inside a channel the walk reads.
    #[test]
    fn next_handle_channel_boundary() {
        run(0x003b_aa00, new_next, &next_fix);
    }

    /// The pitch the channels are compared with, in [`walk_fix`].
    const WALK_PITCHES: [u32; 5] = [0x1000, 0xffff, 0x8000, 0x7ff, 0];

    /// The scripted kinds of [`walk_fix`]: four channels all walked; no channel in the walk; one
    /// channel without a group; four channels of which the third or the first already has the
    /// pitch. Every other seed is random.
    const KIND_FULL: u32 = 3;
    const KIND_NONE: u32 = 5;
    const KIND_SINGLE: u32 = 7;
    const KIND_THIRD_SAME: u32 = 9;
    const KIND_FIRST_SAME: u32 = 11;

    /// A handle whose first channel is `answer 0` (one of 1..), its channels, and a pitch, which
    /// is returned. A random seed can answer an error (a negative word, or only a negative upper
    /// word) or a channel with an upper word, change the table, the count or a channel from a
    /// callee, and unwind.
    fn walk_fix(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let kind = seed % 12;
        let scripted = matches!(
            kind,
            KIND_FULL | KIND_NONE | KIND_SINGLE | KIND_THIRD_SAME | KIND_FIRST_SAME
        );
        let group = pick(r, &[1, 0x7f, 0x80, 0xff]);
        mixed_channels(c, r, group);
        let count = if scripted { 4 } else { pick(r, &[8, 8, 6, 2]) };
        put16(c, STATE + ST_CHANNEL_COUNT, count);
        let first = 1 + r.next_u32() % (count - 1);
        let pitch = pick(r, &WALK_PITCHES);
        for table in [CHANNELS, CHANNELS_B] {
            for i in 0..CHANNEL_MAX {
                let other = pitch ^ (1 + r.next_u32() % 0xffff);
                let same = !scripted && r.next_u32() % 8 == 0;
                let v = if same { pitch } else { other };
                put16(c, channel(table, i) + CH_SET_PITCH, v);
            }
        }
        if scripted {
            let allocated = if kind == KIND_NONE { 0 } else { 1 };
            for i in 0..count {
                put_channel(c, channel(CHANNELS, i), group, 0x100 + i, allocated);
            }
        }
        match kind {
            KIND_THIRD_SAME => put16(c, channel(CHANNELS, 2) + CH_SET_PITCH, pitch),
            KIND_FIRST_SAME => put16(c, channel(CHANNELS, 0) + CH_SET_PITCH, pitch),
            _ => {}
        }
        let own = if kind == KIND_SINGLE || !scripted && r.next_u32() % 3 == 0 {
            0
        } else {
            group
        };
        put8(c, channel(CHANNELS, first) + CH_GROUP, own);
        c.g[A0][0] = rand64(r);
        answer(c, 0, first as u64);
        if scripted {
            return pitch;
        }
        match r.next_u32() % 6 {
            0 => answer(c, 0, sx(ERR_HANDLE)),
            1 => answer(c, 0, 0x8000_0000_0000_0000 | first as u64),
            2 => answer(c, 0, 0x1_0000_0000 | first as u64),
            _ => {}
        }
        if r.next_u32() % 2 == 0 {
            let ch = channel(CHANNELS, r.next_u32() % CHANNEL_MAX);
            let word = r.next_u32();
            let (addr, v) = match r.next_u32() % 6 {
                0 => (STATE + ST_CHANNELS, CHANNELS_B),
                1 => {
                    let count = pick(r, &[0, 1, 3, 8, 0xffff]);
                    (STATE + ST_CHANNEL_COUNT - 2, count << 16 | word & 0xffff)
                }
                2 => {
                    let own = pick(r, &[0, group]);
                    let at = channel(CHANNELS, first) + CH_GROUP - 2;
                    (at, word & 0xff00_ffff | own << 16)
                }
                3 => (ch + CH_SET_PITCH, word & 0xffff_0000 | pitch),
                4 => {
                    let state = pick(r, &[0, 1, 2]);
                    (ch + CH_ALLOCATED - 1, word & 0xffff_00ff | state << 8)
                }
                _ => (ch + CH_HANDLE, pick(r, &[5, 0x8000_0000])),
            };
            mutate(c, r.next_u32() % 6, addr, v);
        }
        maybe_unwind(c, r, 7);
        pitch
    }

    fn set_pitch_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let pitch = walk_fix(c, r, seed);
        let whole = pitch as u64;
        let scripted = seed % 2 == 1 && seed % 12 != 1;
        c.g[A1][0] = if scripted {
            whole
        } else {
            // The same halfword in a register that is not the same.
            let signed = pitch as i16 as i64 as u64;
            let wide = [
                whole,
                whole,
                whole,
                signed,
                0x1_0000_0000 | whole,
                0xffff_0000 | whole,
            ];
            pick(r, &wide)
        };
    }

    with_v0!(new_set_pitch, a_set_pitch);

    /// Reached: errors (whole register), no channel, one channel without a group, several, the
    /// pitch already there on the first and on a later channel, a register that only looks the
    /// same in its low half, and a callee changing the table, the count, a group, a pitch, a
    /// state or a handle between two steps.
    #[test]
    fn set_pitch_boundary() {
        run_mapped(0x003b_8790, new_set_pitch, &set_pitch_fix, walk_map);
        unwinds(0x003b_8790, a_set_pitch, &set_pitch_fix, 9);
    }

    fn stop_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        walk_fix(c, r, seed);
    }

    with_v0!(new_stop, a_stop);

    /// Reached: errors (whole register), no channel, one, several, and the changes a callee makes
    /// between two steps.
    #[test]
    fn stop_boundary() {
        run_mapped(0x003b_89e0, new_stop, &stop_fix, walk_map);
        unwinds(0x003b_89e0, a_stop, &stop_fix, 5);
    }

    fn set_pan_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        walk_fix(c, r, seed);
        c.g[A1][0] = rand64(r);
        let random = r.next_u32();
        let elevations = [
            0x3ffe,
            0x3fff,
            0x4000,
            0x4001,
            -0x3fffi64 as u64,
            -0x4000i64 as u64,
            -0x4001i64 as u64,
            0,
            sx(random),
            // In range by their low words only.
            0x1_0000_0005,
            0xffff_ffff_0000_0005,
            0xffff_ffff,
        ];
        c.g[A2][0] = pick(r, &elevations);
    }

    with_v0!(new_set_pan, a_set_pan);

    /// Reached: as [`stop_boundary`], with the elevation at, one below and one above both limits
    /// and outside them by its upper word alone, and azimuth sums past 16 bits.
    #[test]
    fn set_pan_boundary() {
        run_mapped(0x003b_8c00, new_set_pan, &set_pan_fix, walk_map);
        unwinds(0x003b_8c00, a_set_pan, &set_pan_fix, 5);
    }

    /// The handle's first channel is channel 0, and the records in front of the table look like
    /// more channels of its group, which no walk may reach.
    fn from_channel_0(c: &mut Cpu) {
        let group = c.bus.read8(CHANNELS + CH_GROUP) as u32;
        for i in 1..=4 {
            put_channel(c, CHANNELS - i * CH_SIZE, group, 0x200 + i, 1);
        }
        answer(c, 0, 0);
    }

    /// `SND_SetPitch`, `SND_Stop` and `SND_SetPan` for a handle whose first channel is 0, which
    /// is no error. Reached for each: no channel, and at least one.
    #[test]
    fn walks_from_channel_0() {
        type Body = fn(&mut Cpu);
        let walks: [(u32, Body, &'static Fix); 3] = [
            (0x003b_8790, new_set_pitch, &set_pitch_fix),
            (0x003b_89e0, new_stop, &stop_fix),
            (0x003b_8c00, new_set_pan, &set_pan_fix),
        ];
        for (entry, new, fix) in walks {
            let fix = move |c: &mut Cpu, r: &mut Rng, seed: u32| {
                fix(c, r, seed);
                from_channel_0(c);
            };
            run_mapped(entry, new, &fix, walk_map);
        }
    }

    fn handle_done_fix(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        c.g[A0][0] = rand64(r);
        let answers = [
            0,
            3,
            0x7fff_ffff,
            sx(ERR_HANDLE),
            0x8000_0000,
            0x8000_0000_0000_0000,
        ];
        let v = pick(r, &answers);
        answer(c, 0, v);
        maybe_unwind(c, r, 1);
    }

    with_v0!(new_handle_done, a_is_handle_done);

    /// The sign of the answer's low word, whatever its upper word holds.
    #[test]
    fn is_handle_done_boundary() {
        run(0x003b_8ab8, new_handle_done, &handle_done_fix);
        unwinds(0x003b_8ab8, a_is_handle_done, &handle_done_fix, 1);
    }

    with_v0!(new_init_play_params, a_init_play_params);

    /// The block and the bytes around it hold random values first, so bytes 6 and 7 and
    /// everything past 0x18 must survive.
    #[test]
    fn init_play_params_boundary() {
        run(0x003b_a020, new_init_play_params, &|c, r, _| {
            fill(c, r, OPTS, 0x40 / 4);
            let at = OPTS + pick(r, &[0, 2, 8, 0x12]);
            c.g[A0][0] = junk(r, at);
        });
    }

    // --- Channels. ------------------------------------------------------------------------------

    /// A table whose record -1 has its group bytes in the table pointer itself.
    const CHANNELS_OVER_STATE: u32 = STATE + ST_CHANNELS - 0x24 + CH_SIZE;

    fn release_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let group = [0x90, 4][(seed / 12 % 2) as usize];
        const OTHER_GROUP: u32 = 0x10;
        let ticks = r.next_u32() | 0x100;
        put32(c, STATE + ST_TICKS, ticks);
        let before_table = CHANNELS - CH_SIZE;
        put8(c, before_table + CH_ALLOCATED, 0);
        for i in 0..CHANNEL_MAX {
            let ch = channel(CHANNELS, i);
            put_channel(c, ch, OTHER_GROUP, 0x100 + i, 1);
        }
        // Three different channels.
        let index = r.next_u32() % CHANNEL_MAX;
        let master = (index + 1 + r.next_u32() % 3) % CHANNEL_MAX;
        let third = (index + 4 + r.next_u32() % 3) % CHANNEL_MAX;
        let member = |c: &mut Cpu, i: u32, allocated: u32, marked: u32| {
            let ch = channel(CHANNELS, i);
            put_channel(c, ch, group, i << 8, allocated);
            put8(c, ch + CH_GROUP_MASTER, marked);
        };
        let state = pick(r, &[1, 2, 0xff]);
        let mark = pick(r, &[1, 0x80]);
        let mut a0 = sx(index);
        match seed % 12 {
            // No group.
            0 => {
                put8(c, channel(CHANNELS, index) + CH_GROUP, 0);
                a0 = junk(r, index);
            }
            // The only one left; two of the group do not count, though marked as master.
            1 => {
                member(c, index, state, r.next_u32() % 2);
                member(c, master, 0, 1);
                member(c, third, 1, 1);
                put32(c, channel(CHANNELS, third) + CH_HANDLE, 0x8000_0000);
                a0 = junk(r, index);
            }
            // A waiting master and this one.
            2 => {
                member(c, index, state, 0);
                member(c, master, 2, mark);
            }
            // A waiting master and two more.
            3 => {
                member(c, index, state, 0);
                member(c, master, 2, mark);
                member(c, third, 1, 0);
            }
            // The master itself, waiting or in no known state.
            4 => {
                member(c, index, pick(r, &[2, 3, 0xff]), mark);
                member(c, third, 1, 0);
            }
            // The master itself, playing.
            5 => {
                member(c, index, 1, mark);
                member(c, third, 1, 0);
            }
            // A playing master and this one.
            6 => {
                member(c, index, state, 0);
                member(c, master, 1, mark);
            }
            // No master: the record before the table takes its place.
            7 => {
                member(c, index, state, 0);
                member(c, third, 1, 0);
                let allocated = pick(r, &[0, 1, 2]);
                put8(c, before_table + CH_ALLOCATED, allocated);
            }
            // No master, and the record before the table released.
            8 => {
                member(c, index, 1, 0);
                member(c, third, 1, 0);
                put8(c, before_table + CH_GROUP, group);
                let allocated = pick(r, &[1, 2]);
                put8(c, before_table + CH_ALLOCATED, allocated);
                a0 = u64::MAX;
            }
            // The master by the low word of the register only.
            9 => {
                member(c, index, 1 + seed / 12 % 2, mark);
                member(c, third, 1, 0);
                a0 = 0x3_0000_0000 | index as u64;
            }
            // Freeing the record before the table changes the table pointer.
            10 => {
                put32(c, STATE + ST_CHANNELS, CHANNELS_OVER_STATE);
                put16(c, STATE + ST_CHANNEL_COUNT, 2);
                for i in 0..2 {
                    let ch = channel(CHANNELS_OVER_STATE, i);
                    put_channel(c, ch, group, i, 1);
                    put8(c, ch + CH_GROUP_MASTER, 0);
                }
                put8(c, CHANNELS_OVER_STATE - CH_SIZE + CH_ALLOCATED, 2);
                a0 = sx(index % 2);
            }
            // Anything, with other counts.
            _ => {
                let count = pick(r, &[0, 0xffff, 3, 8, 8]);
                put16(c, STATE + ST_CHANNEL_COUNT, count);
                for i in 0..CHANNEL_MAX {
                    let allocated = pick(r, &[0, 1, 1, 2]);
                    member(c, i, allocated, pick(r, &[0, 0, 1]));
                    let ch = channel(CHANNELS, i);
                    let own = pick(r, &[group, group, OTHER_GROUP, 0]);
                    put8(c, ch + CH_GROUP, own);
                    if r.next_u32() % 4 == 0 {
                        put32(c, ch + CH_HANDLE, u32::MAX);
                    }
                }
            }
        }
        c.g[A0][0] = a0;
    }

    with_v0!(new_release, a_channel_release);

    /// Reached: no group; the only member left; the last but one with a waiting master (both
    /// freed); the same with three members, with a playing master, and as the waiting master
    /// itself; the playing master (set to wait); no master, with the record before the table in
    /// every state, and that record released; the master matched by its low word only; zero and
    /// negative counts; a table pointer that changes between the stores.
    #[test]
    fn channel_release_boundary() {
        run(0x003b_a550, new_release, &release_fix);
    }

    fn calc_volume_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let index = r.next_u32() % CHANNEL_MAX;
        let ch = channel(CHANNELS, index);
        let out = ch + CH_VOLUME;
        let style = seed / 4 % 4;
        let (patch, set, envelope) = match style {
            0 | 1 => (r.next_u32() % 128, r.next_u32() % 128, r.next_u32() % 128),
            2 => (r.next_u32(), r.next_u32(), r.next_u32()),
            _ => (1, 1 + r.next_u32() % 5, 1 + r.next_u32() % 3),
        };
        put8(c, ch + CH_PATCH_VOLUME, patch);
        put16(c, ch + CH_SET_VOLUME, set);
        put16(c, ch + CH_ENVELOPE_LEVEL, envelope);
        let at = r.next_u32() & 0xff;
        put8(c, ch + CH_VOLUME_LFO_POS, at);
        // With the smallest volumes the curve is read at 0, so both tables can lie over the
        // volume's own bytes and show what each step stored.
        let (lfo, curve) = if style == 3 {
            (out + r.next_u32() % 4 - at, out + r.next_u32() % 4)
        } else {
            (LFO, VOLUME_CURVE)
        };
        put32(c, ch + CH_VOLUME_LFO, if seed % 2 == 0 { 0 } else { lfo });
        let has_curve = seed / 2 % 2 == 1;
        put32(c, ch + CH_VOLUME_TABLE, if has_curve { curve } else { 0 });
        let random = r.next_u32();
        let master = pick(r, &[0x7f, 0x7f, 1, 0, 0x80, 0xff, random]);
        put8(c, STATE + ST_MASTER_VOLUME, master);
        c.g[A0][0] = junk(r, index);
    }

    macro_rules! with_floats {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let (f0, f1) = (c.f[0], c.f[1]);
                put32(c, RESULT + 0x18, f0);
                put32(c, RESULT + 0x1c, f1);
            }
        };
    }

    with_v0!(new_calc_volume_v0, a_channel_calc_volume);
    with_floats!(new_calc_volume, new_calc_volume_v0);

    /// Reached: with and without each of the two tables, by seed digits; volumes in 0..=127 and
    /// products that wrap; oscillator positions past 127, tables with negative bytes, negative
    /// and zero master volumes; tables lying over the stored volume. Compares `f0`, `f1` and
    /// `v0`.
    #[test]
    fn channel_calc_volume_boundary() {
        run(0x003b_a7b0, new_calc_volume, &calc_volume_fix);
    }

    fn calc_pitch_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let index = r.next_u32() % CHANNEL_MAX;
        let ch = channel(CHANNELS, index);
        let cache = if seed % 4 == 0 {
            pick(r, &[1, 0x1000, 0x8000, 0xffff])
        } else {
            0
        };
        put16(c, ch + CH_PITCH_CACHE, cache);
        let range = match seed / 4 % 3 {
            0 => 0,
            1 => {
                let any = 1 + r.next_u32() % 0x7fff;
                pick(r, &[4, any])
            }
            _ => 0x8000 | r.next_u32() & 0x7fff,
        };
        put16(c, ch + CH_BEND_RANGE, range);
        let curve = if seed / 12 % 2 == 0 { 0 } else { BEND_CURVE };
        put32(c, ch + CH_BEND_TABLE, curve);
        let lfo = if seed / 24 % 2 == 0 { 0 } else { LFO };
        put32(c, ch + CH_PITCH_LFO, lfo);
        let random = r.next_u32();
        let set = pick(r, &[0x1000, 0xffff, 0x8000, random]);
        put16(c, ch + CH_SET_PITCH, set);
        let factor = pick(r, &[0xffff, 0x8000, 0, random]) & 0xffff;
        let upper = rand64(r) & !0xffff;
        answer(c, 0, upper | factor as u64);
        // The callee changes the pitch set, the table, or the cache its caller then stores.
        let word = r.next_u32();
        match seed / 4 % 5 {
            0 => mutate(c, 0, ch + CH_SET_PITCH, word),
            1 => mutate(c, 0, STATE + ST_CHANNELS, CHANNELS_B),
            2 => mutate(c, 0, ch + CH_DETUNE, word),
            _ => {}
        }
        c.g[A0][0] = junk(r, index);
        maybe_unwind(c, r, 1);
    }

    with_v0!(new_calc_pitch, a_channel_calc_pitch);

    /// Reached: a cached factor; none, with no bend, a bend up and down with and without its
    /// curve, and with and without the oscillator; products past 31 bits; the callee changing
    /// the pitch set, the channel table and the cache.
    #[test]
    fn channel_calc_pitch_boundary() {
        run(0x003b_a938, new_calc_pitch, &calc_pitch_fix);
        unwinds(0x003b_a938, a_channel_calc_pitch, &calc_pitch_fix, 1);
    }
}
