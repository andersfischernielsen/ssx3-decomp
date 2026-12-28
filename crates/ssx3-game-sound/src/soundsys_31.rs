//! `soundsys_31` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-31`):
//! `SSXAudioSystem_OnMissionStart`, `SSXAudioSystem_PlayHandplantSfx`,
//! `SSXAudioSystem_SetAvalancheSound` and `SSXAudioSystem_CalcAvalancheVolume`.
//!
//! The audio system, its bank monitor's push queue, the music-player vtable holder, the rider and
//! the avalanche instance stay in guest RAM at their addresses and layout where register-level
//! code still reads them, through the named offsets below. Calls to other functions stay calls by
//! address (same-unit ones included, e.g. `CalcAvalancheVolume` inside `SetAvalancheSound`), but
//! for the query [`proximity`] and the pushing of a sound in `soundsys_37`, which run here.
//!
//! `OnMissionStart` and `PlayHandplantSfx` share the inlined voice push (the monitor record
//! template, per-entry tables, `memset`, push bank/sample arrays, channel gain pointer and
//! `Audio_PlayPushedSound`); the old body's explicit `a3` lanes are passed too. `CalcAvalancheVolume`
//! uses `FpuF32` for the five PS2 FPU operations and the int/float round trip before the clamp.
//!
//! `SetAvalancheSound` keeps what the avalanche is like near the listener as a value
//! ([`proximity`]) and stores it in the audio system; the callback of the sound in `soundsys_32`
//! does the same through [`update_avalanche_data`]. Both keep the original's stack depth around
//! their calls.
//!
//! Not reproduced on purpose: cycle charges, saved registers and other stack frames, the stale
//! argument/FPU register lanes left for callees that do not read them, and `v0` leftovers of void
//! functions. Kernel services: none (the sound work is guest calls).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::guest_call::{call_method, call_words, with_stack};
use crate::ps2f::FpuF32;
use crate::soundsys_10::{bm, bm_mut, set_callback, set_position};
use crate::soundsys_37::{self, audio_push_params_bank_sound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::race::{Ai, read_rider};
use ssx3_game_base::vbase::vbase;
use ssx3_game_visualfx::avalanche_6::proximity;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_RIDER: u32 = 0x0028_5d98;
pub(crate) const CALC_AVALANCHE_VOLUME: u32 = 0x0029_e438;
const GET_CHANNEL_GAIN: u32 = 0x0028_7968;
const SNDPLAY_RADIUS_VANISH: u32 = 0x002a_9988;
const GET_CLOSEST_CAMERA: u32 = 0x0028_8a20;
const PLAY_PUSHED: u32 = 0x0029_06b8;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const MEMSET: u32 = 0x0041_6210;
pub(crate) const GET_RACE_MAN: u32 = 0x0028_b1d8;
const ARCADE_SAY: u32 = 0x002a_3c00;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXAudioSystem`: the bank manager's virtual-base word (`cBankSys::_vb$12cBankManager`, `+0`),
/// push bank/sample array pointers (`+4`/`+8`), the stream system's virtual-base word
/// (`cMusicSys::_vb$10cStreamSys`, `+0x118`, the `cMusicSys` base; its target's own first word
/// names the bank manager; both read with `audio_vbase`/`vbase`), the music-system vtable
/// pointer (`+0x5558`), the mission-loop words
/// (`+0x5fd0`/`+0x5fd4`), the avalanche playing handle (`+0x5ff4`), the three slot ids
/// (`+0x6030..+0x6038`), the avalanche reference count (`+0x6040`), the copied avalanche data
/// (`+0x6050..+0x606f`), the active sound index (`+0x6070`).
#[cfg(test)]
const AUDIO_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const AUDIO_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_SND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;
const AUDIO_MUSIC_VT: u32 = 0x5558;
#[cfg(test)]
const MISSION_HANDLE: u32 = 0x5fd0;
#[cfg(test)]
const MISSION_ACTIVE: u32 = 0x5fd4;
#[cfg(test)]
const AVALANCHE_PLAYING_HANDLE: u32 = 0x5ff4;
#[cfg(test)]
const AVALANCHE_REFCOUNT: u32 = 0x6040;
const AVALANCHE_DATA: u32 = 0x6050;

/// `cRider`/listener virtual base: the vtable pointer is at `+0x6c0`; the two methods used here
/// are slots `+0x28` (listener position) and `+0x38` (listener index).
const LISTENER_VT: u32 = 0x6c0;
pub(crate) const LISTENER_VT_SLOT_28: u32 = 0x28;
const LISTENER_VT_SLOT_38: u32 = 0x38;

/// `BankMonitor`/sound bank: the inline push queue at `+0x1d8` (queue count at `+0x1c` is the
/// monitor count `+0x1f4`), the 24-byte template at `+0x1dc`, the inline handle array at
/// `+0x1fc`, the per-entry tables at `+0x20`..`+0x84`, the owner arrays at `+0x214`, `+0x23c`,
/// `+0x24c`, and the avalanche callback vtable at `+0xab0` (slot `+0x18`).
const MONITOR_QUEUE: u32 = 0x1d8;
const MONITOR_TEMPLATE: u32 = 0x1dc;
#[cfg(test)]
const MONITOR_COUNT: u32 = 0x1f4;
#[cfg(test)]
const QUEUE_RECORDS: u32 = 0x20;
#[cfg(test)]
const QUEUE_TABLE_34: u32 = 0x34;
#[cfg(test)]
const QUEUE_TABLE_38: u32 = 0x38;
#[cfg(test)]
const QUEUE_TABLE_3C: u32 = 0x3c;
#[cfg(test)]
const QUEUE_TABLE_60: u32 = 0x60;
#[cfg(test)]
const QUEUE_TABLE_64: u32 = 0x64;
#[cfg(test)]
const QUEUE_TABLE_68: u32 = 0x68;
#[cfg(test)]
const QUEUE_TABLE_6C: u32 = 0x6c;
#[cfg(test)]
const QUEUE_TABLE_70: u32 = 0x70;
#[cfg(test)]
const QUEUE_TABLE_74: u32 = 0x74;
#[cfg(test)]
const QUEUE_TABLE_78: u32 = 0x78;
#[cfg(test)]
const QUEUE_TABLE_7C: u32 = 0x7c;
#[cfg(test)]
const QUEUE_TABLE_80: u32 = 0x80;
#[cfg(test)]
const QUEUE_TABLE_84: u32 = 0x84;
#[cfg(test)]
const OWNER_HANDLES: u32 = 0x214;
const AVALANCHE_VTABLE: u32 = 0xab0;
const AVALANCHE_VT_SLOT: u32 = 0x18;
const RECORD_SIZE: u32 = 0x18;

/// The 64-bit avalanche callback key in `.rodata`.
const AVALANCHE_CALLBACK_KEY: u32 = 0x004a_36d0;

/// The three GP-relative float constants of `CalcAvalancheVolume`.
const GP_AVALANCHE_K0: u32 = 0x4588;
const GP_AVALANCHE_K1: u32 = 0x4584;
const GP_AVALANCHE_K2: u32 = 0x4580;
const F32_100: u32 = 0x42c8_0000;
const F32_MINUS_ONE: u32 = 0xbf80_0000;
const F32_TWO: u32 = 0x4000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `table[count] = value` with a fresh count/table-pointer read each time (the old body's
/// `lw count; lw ptr; shift; add; sw` sequence, including the 16-byte table's extra offset);
/// `field` reads the table pointer.
fn queue_store(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let base = bm(c, monitor, field);
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The shared inline voice-push prologue: bump the monitor queue count, copy the 24-byte
/// template into the new record, clear the handle and side tables, clear the 8-byte delay slot
/// with `memset`, then fill the option words (`0x60`..`0x7c`; volume 100, pan 90, 50, 127,
/// priority 1). Returns after the stores; the `a3` passed to `memset` is the old body's
/// `table38[count]` address.
fn push_common_entry(c: &mut Cpu, monitor: u32) -> R<()> {
    let queue = monitor.wrapping_add(MONITOR_QUEUE);
    let bumped = bm(c, monitor, |a| a.opts_inst as u32).wrapping_add(1);
    bm_mut(c, monitor, |a| a.opts_inst = bumped as i32);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let dest = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let q0 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, q0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dest.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    // Inline handle array entry = 0.
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_position(c, monitor, count, 0);
    // Table 0x34 entry = 0.
    queue_store(c, monitor, |a| a.opts_pos_static, 2, 0, 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count_a = bm(c, monitor, |a| a.opts_inst as u32);
    let count_b = bm(c, monitor, |a| a.opts_inst as u32);
    let records_38 = bm(c, monitor, |a| a.opts_current);
    let table38 = bm(c, monitor, |a| a.opts_base_vol);
    let first = c.lb(records_38.wrapping_add(count_b.wrapping_mul(RECORD_SIZE))) as u32;
    let dst38 = table38.wrapping_add(count_a.wrapping_shl(2));
    wr32(c, dst38, first);
    // Table 0x3c entry = 0.
    queue_store(c, monitor, |a| a.opts_vol_control, 2, 0, 0);
    // memset(&queue->slots[count] (8 bytes at queue+0x40), 0, 8): the callback slot.
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slot = queue.wrapping_add(count.wrapping_shl(3)).wrapping_add(0x40);
    c.lend_at(&[slot], |c| gcall(c, MEMSET, [slot, 0, 8, dst38]))?;
    queue_store(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_radius, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_delay, 4, 4, 0);
    queue_store(c, monitor, |a| a.opts_delay, 4, 0, 100);
    queue_store(c, monitor, |a| a.opts_delay, 4, 8, 90);
    queue_store(c, monitor, |a| a.opts_delay, 4, 0xc, 50);
    queue_store(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 127);
    queue_store(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    Ok(())
}

/// Push and play one voice of bank 9 with the given sample on `this`'s monitor queue: the
/// common push entry, `pushBank[count] = 0`, `pushSample[count] = sample`, the channel gain
/// pointer from `GetChannelGainPtr(this, 9, 0)` stored into the root monitor's gain array, and
/// `Audio_PlayPushedSound(this, owner, gains, sample_table)`. The old body's explicit lanes are
/// passed in full (`a3` = push-sample table pointer on the gain call).
fn push_voice_and_play(c: &mut Cpu, this: u32, sample: u32) -> R<()> {
    let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    push_common_entry(c, monitor)?;
    // sys->pushBank[count] = 0; sys->pushSample[count] = sample.
    let monitor_b = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let push_bank = read_audio(c, this, |a| a.bank_sys_bank);
    let count = bm(c, monitor_b, |a| a.opts_inst as u32);
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), 0);
    let monitor_s = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let push_sample_tbl = read_audio(c, this, |a| a.bank_sys_patch);
    let count = bm(c, monitor_s, |a| a.opts_inst as u32);
    wr32(
        c,
        push_sample_tbl.wrapping_add(count.wrapping_shl(2)),
        sample,
    );
    // The holder cell is read before the gain call; the gain call returns the pointer stored in
    // the root monitor's handle array.
    let holder = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let gain = gcall(c, GET_CHANNEL_GAIN, [this, 9, 0, push_sample_tbl])?;
    let owner = vbase(c, holder);
    let count = bm(c, owner, |a| a.opts_inst as u32);
    let handles = bm(c, owner, |a| a.opts_vol_control);
    wr32(c, handles.wrapping_add(count.wrapping_shl(2)), gain);
    gcall(c, PLAY_PUSHED, [this, owner, handles, push_sample_tbl])?;
    Ok(())
}

// --- SSXAudioSystem_OnMissionStart (0x29d8e0). -------------------------------------------------

/// `void SSXAudioSystem_OnMissionStart(SSXAudioSystem* self)` (0x29d8e0): when a mission loop
/// effect is pending (`+0x5fd4`), invoke the music-system vtable slot 0x20 with the adjusted
/// `self+0x118` object, event `0x27` and the object pointer, then clear `+0x5fd0`/`+0x5fd4`;
/// push and play voice sample `0x6d` of bank 9; then call `GetRaceMan()` and
/// `ArcadeSay20A8(self, raceMan->+0x28, 1)`.
pub fn ssx_audio_system_on_mission_start(c: &mut Cpu, this: u32) -> R<()> {
    if read_audio(c, this, |a| a.in_big_challenge) != 0 {
        let vt = rd32(c, this.wrapping_add(AUDIO_MUSIC_VT));
        let obj = this.wrapping_add(AUDIO_SND_ROOT);
        let delta = c.lh(vt.wrapping_add(0x20)) as u32;
        let target = rd32(c, vt.wrapping_add(0x24));
        let method_this = obj.wrapping_add(delta);
        gcall(c, target, [method_this, 0x27, obj])?;
        with_audio(c, this, |a| {
            a.cur_big_challenge_type = 0;
            a.in_big_challenge = 0;
        });
    }
    push_voice_and_play(c, this, 0x6d)?;
    let race = gcall(c, GET_RACE_MAN, [])?;
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    gcall(c, ARCADE_SAY, [this, rider, 1])?;
    Ok(())
}

// --- SSXAudioSystem_PlayHandplantSfx (0x29dc48). -----------------------------------------------

/// `void SSXAudioSystem_PlayHandplantSfx(SSXAudioSystem* self, cRider* rider)` (0x29dc48): when
/// the rider's `+0x874` and `+0x87c` words are both nonzero, push and play voice sample `0x61`
/// of bank 9 on the monitor queue.
pub fn ssx_audio_system_play_handplant_sfx(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    let (human, local) = read_rider(c, rider, |x| (x.is_human, x.is_local));
    if human == 0 || local == 0 {
        return Ok(());
    }
    push_voice_and_play(c, this, 0x61)
}

// --- SSXAudioSystem_SetAvalancheSound (0x29def0). ----------------------------------------------

/// `void SSXAudioSystem_SetAvalancheSound(SSXAudioSystem* self, int on)` (0x29def0): the rumble of
/// an avalanche, which starts with its first user and stops with its last one.
pub fn ssx_audio_system_set_avalanche_sound(c: &mut Cpu, this: u64, on: u64) -> R<()> {
    let audio = this as u32;
    with_stack(c, 0xd0, |c| {
        let users = read_audio(c, audio, |a| a.avalanche_instance_count) as u32;
        if on != 0 {
            with_audio(c, audio, |a| {
                a.avalanche_instance_count = users.wrapping_add(1) as i32;
            });
            if users == 0 {
                start_avalanche_sound(c, this)?;
            }
        } else {
            with_audio(c, audio, |a| {
                a.avalanche_instance_count = users.wrapping_sub(1) as i32;
            });
            if users == 1 {
                stop_avalanche_sound(c, this as u32)?;
            }
        }
        Ok(())
    })
}

/// The monitor that the audio system at `audio` plays its sounds on.
fn sound_monitor(c: &mut Cpu, audio: u32) -> u32 {
    let holder = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
    vbase(c, holder)
}

/// Plays sound 2 of bank 8 where the followed rider is, or the first one in a replay, as loud as the
/// avalanche is there.
fn start_avalanche_sound(c: &mut Cpu, this: u64) -> R<()> {
    let audio = this as u32;
    let replay = call_words(c, IS_REPLAY_PLAYING, &[this])? != 0;
    let view = if replay { 0 } else { u64::MAX };
    let rider = call_words(c, FIND_RIDER, &[this, view])?;
    let index = call_listener(c, rider as u32, LISTENER_VT_SLOT_38)?;
    with_audio(c, audio, |a| a.avalanche_rider_index = index as u32 as i32);
    let position = call_listener(c, rider as u32, LISTENER_VT_SLOT_28)?;
    let data = update_avalanche_data(c, audio, position as u32);

    audio_push_params_bank_sound(c, audio, 8, 2)?;
    // The game takes the holder of the monitor before each call, and the monitor after it.
    let holder = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
    let volume = call_words(c, CALC_AVALANCHE_VOLUME, &[this, sx(data)])?;
    let monitor = vbase(c, holder);
    soundsys_37::set_volume(c, monitor, volume as u32);
    let holder = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
    let gain = call_words(c, GET_CHANNEL_GAIN, &[this, 5, 0])?;
    let monitor = vbase(c, holder);
    soundsys_37::set_param(c, monitor, |a| a.opts_vol_control, gain as u32);
    let monitor = sound_monitor(c, audio);
    soundsys_37::set_position(c, monitor, data);
    let queue = sound_monitor(c, audio).wrapping_add(MONITOR_QUEUE);
    c.f[12] = F32_100;
    c.f[13] = F32_MINUS_ONE;
    call_words(c, SNDPLAY_RADIUS_VANISH, &[sx(queue)])?;

    let monitor = sound_monitor(c, audio);
    let callback = Addr(AVALANCHE_CALLBACK_KEY).read_u64_unaligned(c);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_callback(c, monitor, count, callback);
    let holder = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
    let camera = call_words(c, GET_CLOSEST_CAMERA, &[this, rider])?;
    let monitor = vbase(c, holder);
    soundsys_37::set_param(c, monitor, |a| a.opts_viewport, camera as u32);
    let monitor = sound_monitor(c, audio);
    soundsys_37::set_param(c, monitor, |a| a.opts_external_vol, 1);
    let handle = call_words(c, PLAY_PUSHED, &[this])?;
    with_audio(c, audio, |a| a.avalanche_loop_handle = handle as u32 as i32);
    Ok(())
}

/// Stops the sound, takes its callback off the monitor and clears the three slot ids.
fn stop_avalanche_sound(c: &mut Cpu, audio: u32) -> R<()> {
    const LOOP_HEAD: u32 = 0x0029_e3e8;
    let holder = audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE);
    let handle = read_audio(c, audio, |a| a.avalanche_loop_handle) as i64 as u64;
    let queue = vbase(c, holder).wrapping_add(MONITOR_QUEUE);
    c.f[12] = F32_TWO;
    call_words(c, BANK_MONITOR_STOP_HANDLE, &[sx(queue), handle, 1])?;

    let monitor = sound_monitor(c, audio);
    let callback = Addr(AVALANCHE_CALLBACK_KEY).read_u64_unaligned(c);
    let methods = rd32(c, monitor.wrapping_add(AVALANCHE_VTABLE));
    let queue = monitor.wrapping_add(MONITOR_QUEUE);
    let entry = methods.wrapping_add(AVALANCHE_VT_SLOT);
    call_method(c, entry, [sx(queue), callback])?;
    for i in 0..3 {
        // Kept: `SetAvalancheSound`'s driver test compares the events at this loop head.
        if i > 0 && event_due(c) {
            deliver_event_here(c, LOOP_HEAD);
        }
        // The slots at `+0x6038 - 4 * i`: the three hit handles, last first.
        with_audio(c, audio, |a| a.avalanche_hit_handles[2 - i as usize] = -1);
    }
    Ok(())
}

/// Calls the method at `slot` of the listener in the rider at `rider`.
pub(crate) fn call_listener(c: &mut Cpu, rider: u32, slot: u32) -> R<u64> {
    let listener = rider.wrapping_add(LISTENER_VT);
    let methods = rd32(c, listener);
    call_method(c, methods.wrapping_add(slot), [sx(listener)])
}

/// Stores what the avalanche is like near `position` in the audio system at `audio`, and returns
/// where: the avalanche's sound is there, too.
pub(crate) fn update_avalanche_data(c: &mut Cpu, audio: u32, position: u32) -> u32 {
    let data = audio.wrapping_add(AVALANCHE_DATA);
    let [center, rest] = proximity(c, position).to_bits();
    with_audio(c, audio, |a| {
        let d = &mut a.avalanche_data;
        for (i, p) in d.average_position.iter_mut().enumerate() {
            *p = f32::from_bits((center >> (32 * i)) as u32);
        }
        d.average_scale = f32::from_bits(rest as u32);
        d.distance = f32::from_bits((rest >> 32) as u32);
        d.num_nodes = (rest >> 64) as u32 as i32;
        d.is_rock_avalanche = (rest >> 96) as u32 as i32;
    });
    data
}

// --- SSXAudioSystem_CalcAvalancheVolume (0x29e438). --------------------------------------------

/// `int SSXAudioSystem_CalcAvalancheVolume(void* self, Avalanche* a)` (0x29e438): the avalanche
/// sound volume from the float fields at `a+0x10` and `a+0x14` and the three GP-relative float
/// constants (`100 - (a+0x14)*k0`, then `* k1 * (a+0x10) * k2`), converted to int and clamped to
/// 0..127. All FPU operations use the PS2 helpers; the old body's int/float round trip is kept.
pub fn ssxaudio_calc_avalanche_volume(c: &mut Cpu, _self: u32, a: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    let k0 = FpuF32(rd32(c, gp.wrapping_sub(GP_AVALANCHE_K0)));
    let k1 = FpuF32(rd32(c, gp.wrapping_sub(GP_AVALANCHE_K1)));
    let k2 = FpuF32(rd32(c, gp.wrapping_sub(GP_AVALANCHE_K2)));
    // `a` is the avalanche data inside the audio system, read through a peek.
    let (x14, x10) = c.peek_at(&[a], |c| {
        (
            FpuF32(rd32(c, a.wrapping_add(0x14))),
            FpuF32(rd32(c, a.wrapping_add(0x10))),
        )
    });
    let mut f1 = FpuF32(F32_100) - x14 * k0;
    f1 = f1 * k1;
    f1 = f1 * x10;
    let f0 = f1 * k2;
    let raw = f0.to_i32();
    let mut v: i64 = sx(raw as u32) as i64;
    if v >= 128 {
        v = 0x7f;
    }
    if !(v > -1) {
        v = 0;
    }
    FpuF32::from_i32(v as i32).to_i32() as u32
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_on_mission_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_on_mission_start(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_handplant_sfx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_handplant_sfx(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_set_avalanche_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_set_avalanche_sound(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssxaudio_calc_avalanche_volume(c: &mut Cpu) {
    let v = ssxaudio_calc_avalanche_volume(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_d8e0,
        a_ssx_audio_system_on_mission_start,
        "SSXAudioSystem_OnMissionStart",
    ),
    (
        0x0029_dc48,
        a_ssx_audio_system_play_handplant_sfx,
        "SSXAudioSystem_PlayHandplantSfx",
    ),
    (
        0x0029_def0,
        a_ssx_audio_system_set_avalanche_sound,
        "SSXAudioSystem_SetAvalancheSound",
    ),
    (
        0x0029_e438,
        a_ssxaudio_calc_avalanche_volume,
        "SSXAudioSystem_CalcAvalancheVolume",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the four virtual-base words of the voice world (`W_THIS+0`, `W_THIS+0x118` and the
    /// two holders; their blocks made stale) on about half the seeds, after every raw write.
    fn adopt_vbases(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [
                W_THIS + AUDIO_MONITOR,
                W_THIS + AUDIO_SND_ROOT,
                W_HOLDER,
                W_ALT_HOLDER,
            ] {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    /// `cRider`: the human/local audio flags (fixtures write them raw).
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;

    const GATE: u32 = DATA + 0x24c0;
    const MAGIC: u32 = 0x5e20_003d;
    const OWNER_TABLE_23C: u32 = 0x23c;
    const OWNER_TABLE_24C: u32 = 0x24c;

    // Configuration/result words: DATA + 0x10000 .. 0x10400.
    const CFG: u32 = DATA + 0x10000;
    const CFG_GAIN: u32 = CFG + 0x00;
    const CFG_GAIN_MUTATE: u32 = CFG + 0x04;
    const CFG_HOLDER: u32 = CFG + 0x08;
    const CFG_ALT_OWNER: u32 = CFG + 0x0c;
    const CFG_THIS: u32 = CFG + 0x10;
    const CFG_ALT_HOLDER: u32 = CFG + 0x14;
    const CFG_PLAY: u32 = CFG + 0x18;
    const CFG_RACE: u32 = CFG + 0x1c;
    const CFG_REPLAY: u32 = CFG + 0x20;
    const CFG_FP: u32 = CFG + 0x24;
    const CFG_CAM: u32 = CFG + 0x28;
    const CFG_OUT: u32 = CFG + 0x40;
    const CFG_JOURNAL: u32 = CFG + 0x80;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn reset_cfg(c: &mut Cpu) {
        for i in 0..(0x400u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*
        };
    }

    gated_fakes! {
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let len = c.g[A2][0] as u32;
            for i in 0..len.min(0x100) {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, dst)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG_GAIN);
            let mode = c.bus.read32(CFG_GAIN_MUTATE);
            if mode == 1 {
                let holder = c.bus.read32(CFG_HOLDER);
                let alt = c.bus.read32(CFG_ALT_OWNER);
                crate::difftest::store32(c, holder, alt);
            } else if mode == 2 {
                let this = c.bus.read32(CFG_THIS);
                let alt_holder = c.bus.read32(CFG_ALT_HOLDER);
                crate::difftest::store32(c, this.wrapping_add(AUDIO_SND_ROOT), alt_holder);
            }
            answer(c, v)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG_PLAY);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            answer(c, v)
        };
        fake_get_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let v = c.bus.read32(CFG_RACE);
            answer(c, v)
        };
        fake_arcade_say s08 OVERRIDE_002A3C00 f_002a3c00__generated |c| answer(c, 0);
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG_REPLAY);
            answer(c, v)
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read32(CFG_FP);
            c.g[V0][0] = sx(v);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_proximity s09 OVERRIDE_002DA1C0 f_002da1c0__generated |c| {
            let out = c.g[A0][0] as u32;
            let pos = c.g[A1][0] as u32;
            for i in 0..3u32 {
                let v = c.bus.read32(pos.wrapping_add(4 * i));
                c.bus.write32(CFG_JOURNAL.wrapping_add(4 * i), v);
            }
            for i in 0..8u32 {
                let v = c.bus.read32(CFG_OUT.wrapping_add(4 * i));
                c.bus.write32(out.wrapping_add(4 * i), v);
            }
            answer(c, 0)
        };
        fake_sndplay_radius s08 OVERRIDE_002A9988 f_002a9988__generated |c| answer(c, 0);
        fake_closest_camera s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG_CAM);
            answer(c, v)
        };
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287968),
                fake_gain,
                prev_cell(fake_gain),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_play_pushed,
                prev_cell(fake_play_pushed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1D8),
                fake_get_race_man,
                prev_cell(fake_get_race_man),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A3C00),
                fake_arcade_say,
                prev_cell(fake_arcade_say),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
                fake_replay,
                prev_cell(fake_replay),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00285D98),
                fake_find_rider,
                prev_cell(fake_find_rider),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DA1C0),
                fake_proximity,
                prev_cell(fake_proximity),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A9988),
                fake_sndplay_radius,
                prev_cell(fake_sndplay_radius),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288A20),
                fake_closest_camera,
                prev_cell(fake_closest_camera),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD5F0),
                fake_stop_handle,
                prev_cell(fake_stop_handle),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        reset_cfg(c);
        r
    }

    // --- SSXAudioSystem_CalcAvalancheVolume (0x29e438). -----------------------------------------

    const C_AVALANCHE: u32 = DATA + 0x20000;
    const C_RESULT: u32 = DATA + 0x10000;

    fn setup_calc(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_e438, 0);
        c.pc = 0x0029_e438;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        // Constants: k0 = 0, k1 = k2 = 1.0 -> volume = trunc(100 * x10).
        c.bus.write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K0), 0);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K1), 0x3f80_0000);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K2), 0x3f80_0000);
        let (x10, x14) = match seed % 12 {
            0 => (0xbd4c_cccd, 0u32), // -0.05 -> clamp 0
            1 => (0x0000_0000, 0),    // 0
            2 => (0x3f00_0000, 0),    // 50
            3 => (0x3f7f_0000, 0),    // ~126.5 -> 126
            4 => (0x3fa2_8f5c, 0),    // ~127.0
            5 => (0x4000_0000, 0),    // 200 -> clamp 127
            6 => (0x8000_0000, 0),    // -0.0
            7 => (0x7f80_0000, 0),    // exponent-255 edge
            8 => (r.edge_f32(), r.edge_f32()),
            9 => (r.f32(2.0), r.f32(1.0)),
            10 => (0xffff_ffff, 0),
            _ => (r.edge_f32(), 0),
        };
        c.bus.write32(C_AVALANCHE.wrapping_add(0x10), x10);
        c.bus.write32(C_AVALANCHE.wrapping_add(0x14), x14);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(DATA + 0x21000);
        c.g[A1][0] = sx(C_AVALANCHE);
        c.bus.write64(C_RESULT, 0);
    }

    fn old_calc(c: &mut Cpu) {
        ssx3_ee::s08::f_0029e438__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(C_RESULT, v);
    }

    fn new_calc(c: &mut Cpu) {
        a_ssxaudio_calc_avalanche_volume(c);
        let v = c.g[V0][0];
        c.bus.write64(C_RESULT, v);
    }

    // Branches: x10 negative -> 0 (lower clamp), 0/50/126 -> kept (the <127 and >=0 paths),
    // 127 -> 127 (upper clamp boundary), 200 -> 127, exponent-255/random edge bit patterns;
    // negative/zero/high-bit x14 with k0 = 0; both the 128 comparison and the -1 comparison.
    #[test]
    fn ssxaudio_calc_avalanche_volume_boundary() {
        fakes::boundary_mapped(
            old_calc,
            new_calc,
            120,
            &|c, seed| setup_calc(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Shared voice-world fixture for OnMissionStart / PlayHandplantSfx. -----------------------

    // This object spans +0..+0x6070 (DATA+0x20000..+0x26100).
    const W_THIS: u32 = DATA + 0x20000;
    const W_MON: u32 = DATA + 0x28000;
    const W_ALT_MON: u32 = DATA + 0x29000;
    const W_HOLDER: u32 = DATA + 0x2a000;
    const W_ALT_HOLDER: u32 = DATA + 0x2a040;
    const W_PUSH_BANK: u32 = DATA + 0x2a100;
    const W_PUSH_SAMPLE: u32 = DATA + 0x2a200;
    const W_RIDER: u32 = DATA + 0x2b000;
    const W_RACE: u32 = DATA + 0x2c000;
    const W_VT: u32 = DATA + 0x2c100;
    const W_TABLES: u32 = DATA + 0x30000;
    const W_TABLES_ALT: u32 = DATA + 0x32000;
    const W_FP: u32 = DATA + 0x34000;
    const W_VT_FP: u32 = DATA + 0x34800;
    const W_VT_AV: u32 = DATA + 0x34900;
    const W_JOURNAL: u32 = DATA + 0x35000;

    const W_COUNT_INIT: u32 = CFG + 0x200;

    fn init_bank(c: &mut Cpu, base: u32, tables: u32, count: u32) {
        put32(c, base.wrapping_add(MONITOR_COUNT), count);
        let q = base.wrapping_add(MONITOR_QUEUE);
        let ptrs = [
            (QUEUE_RECORDS, 0x000),
            (QUEUE_TABLE_34, 0x400),
            (QUEUE_TABLE_38, 0x500),
            (QUEUE_TABLE_3C, 0x600),
            (QUEUE_TABLE_60, 0x700),
            (QUEUE_TABLE_64, 0x800),
            (QUEUE_TABLE_68, 0x900),
            (QUEUE_TABLE_6C, 0xa00),
            (QUEUE_TABLE_70, 0xb00),
            (QUEUE_TABLE_74, 0xc00),
            (QUEUE_TABLE_78, 0xd00),
            (QUEUE_TABLE_7C, 0xe00),
            (QUEUE_TABLE_80, 0xf00),
            (QUEUE_TABLE_84, 0x1000),
        ];
        for (off, toff) in ptrs {
            put32(c, q.wrapping_add(off), tables.wrapping_add(toff));
        }
        put32(
            c,
            base.wrapping_add(OWNER_HANDLES),
            tables.wrapping_add(0x1100),
        );
        put32(
            c,
            base.wrapping_add(OWNER_TABLE_23C),
            tables.wrapping_add(0x1200),
        );
        put32(
            c,
            base.wrapping_add(OWNER_TABLE_24C),
            tables.wrapping_add(0x1300),
        );
        put32(c, base.wrapping_add(AVALANCHE_VTABLE), W_VT_AV);
    }

    fn fill_voice_world(c: &mut Cpu, r: &mut Rng, seed: u32, with_race: bool) {
        fill(c, r, W_THIS, 0x6100 / 4);
        fill(c, r, W_MON, 0x1000 / 4);
        fill(c, r, W_ALT_MON, 0x1000 / 4);
        fill(c, r, W_HOLDER, 0x10 / 4);
        fill(c, r, W_ALT_HOLDER, 0x10 / 4);
        fill(c, r, W_PUSH_BANK, 0x40 / 4);
        fill(c, r, W_PUSH_SAMPLE, 0x40 / 4);
        fill(c, r, W_RIDER, 0x900 / 4);
        fill(c, r, W_RACE, 0x80 / 4);
        fill(c, r, W_VT, 0x40 / 4);
        fill(c, r, W_TABLES, 0x1800 / 4);
        fill(c, r, W_TABLES_ALT, 0x1800 / 4);
        fill(c, r, W_FP, 0x800 / 4);
        fill(c, r, W_VT_FP, 0x80 / 4);
        fill(c, r, W_VT_AV, 0x80 / 4);
        fill(c, r, W_JOURNAL, 0x100 / 4);

        let count = (seed % 4) as u32;
        put32(c, W_COUNT_INIT, count);
        put32(c, W_THIS.wrapping_add(AUDIO_MONITOR), W_MON);
        put32(c, W_THIS.wrapping_add(AUDIO_PUSH_BANK), W_PUSH_BANK);
        put32(c, W_THIS.wrapping_add(AUDIO_PUSH_SAMPLE), W_PUSH_SAMPLE);
        put32(c, W_THIS.wrapping_add(AUDIO_SND_ROOT), W_HOLDER);
        put32(c, W_HOLDER, W_MON);
        put32(c, W_ALT_HOLDER, W_ALT_MON);
        put32(c, W_THIS.wrapping_add(AVALANCHE_REFCOUNT), 0);
        put32(
            c,
            W_THIS.wrapping_add(AVALANCHE_PLAYING_HANDLE),
            r.next_u32(),
        );
        put32(c, W_THIS.wrapping_add(MISSION_HANDLE), r.next_u32());
        put32(
            c,
            W_THIS.wrapping_add(MISSION_ACTIVE),
            if seed % 4 == 1 {
                0
            } else {
                1 + r.next_u32() % 3
            },
        );
        init_bank(c, W_MON, W_TABLES, count);
        init_bank(c, W_ALT_MON, W_TABLES_ALT, (count + 1) % 4);
        // FP listener vtable slots.
        put32(c, W_FP.wrapping_add(LISTENER_VT), W_VT_FP);
        let d1 = (r.next_u32() as i16 as i32 & !3) as u16;
        let d2 = (r.next_u32() as i16 as i32 & !3) as u16;
        c.bus.write16(W_VT_FP.wrapping_add(0x28), d2);
        put32(
            c,
            W_VT_FP.wrapping_add(0x2c),
            fakes::FAKE.wrapping_add(0x20),
        );
        c.bus.write16(W_VT_FP.wrapping_add(0x38), d1);
        put32(
            c,
            W_VT_FP.wrapping_add(0x3c),
            fakes::FAKE.wrapping_add(0x10),
        );
        // Avalanche callback vtable slot +0x18.
        c.bus.write16(
            W_VT_AV.wrapping_add(AVALANCHE_VT_SLOT),
            (r.next_u32() as i16 & !3) as u16,
        );
        put32(c, W_VT_AV.wrapping_add(AVALANCHE_VT_SLOT + 4), fakes::FAKE);
        // Rider flags.
        put32(
            c,
            W_RIDER.wrapping_add(RIDER_HUMAN),
            if seed % 5 == 0 {
                0
            } else {
                [1u32, 2, 0xffff_ffff][(seed as usize / 2) % 3]
            },
        );
        put32(
            c,
            W_RIDER.wrapping_add(RIDER_LOCAL),
            if seed % 7 == 0 {
                0
            } else {
                [1u32, 3, 0x8000_0000][(seed as usize / 3) % 3]
            },
        );
        // GetRaceMan result and raceMan+0x28.
        put32(c, CFG_RACE, W_RACE);
        put32(c, W_RACE.wrapping_add(0x28), r.next_u32());
        put32(c, CFG_FP, W_FP);
        put32(c, CFG_CAM, W_VT_FP.wrapping_add(0x40));
        put32(c, CFG_GAIN, r.next_u32());
        put32(c, CFG_PLAY, r.next_u32());
        put32(
            c,
            CFG_REPLAY,
            if seed % 6 == 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(c, CFG_THIS, W_THIS);
        put32(c, CFG_HOLDER, W_HOLDER);
        put32(c, CFG_ALT_OWNER, W_ALT_MON);
        put32(c, CFG_ALT_HOLDER, W_ALT_HOLDER);
        let mode = if seed % 6 == 0 {
            1
        } else if seed % 6 == 1 {
            2
        } else {
            0
        };
        put32(c, CFG_GAIN_MUTATE, mode);
        // Avalanche proximity input/output words.
        for i in 0..8u32 {
            put32(c, CFG_OUT.wrapping_add(4 * i), r.next_u32());
        }
        for i in 0..3u32 {
            put32(c, CFG_JOURNAL.wrapping_add(4 * i), r.next_u32());
        }
        // Avalanche sound volume inputs: k0=0, k1=k2=1.0; output +0x10 is the x10 field.
        c.bus.write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K0), 0);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K1), 0x3f80_0000);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K2), 0x3f80_0000);
        let x10 = match (seed / 4) % 7 {
            0 => 0xbd4c_cccdu32, // -0.05 -> negative -> 0
            1 => 0x0000_0000,    // 0
            2 => 0x3f00_0000,    // 50
            3 => 0x3f7f_0000,    // ~126
            4 => 0x3fa2_8f5c,    // ~127
            5 => 0x4000_0000,    // 200 -> 127
            _ => r.edge_f32(),
        };
        put32(c, CFG_OUT.wrapping_add(0x10), x10);
        put32(c, CFG_OUT.wrapping_add(0x14), 0);
        // Callback key constant.
        put32(c, AVALANCHE_CALLBACK_KEY, r.next_u32());
        put32(c, AVALANCHE_CALLBACK_KEY.wrapping_add(4), r.next_u32());
        if with_race {
            put32(c, W_THIS.wrapping_add(AUDIO_MUSIC_VT), W_VT);
            let delta: u16 = match seed % 3 {
                0 => 0,
                1 => 8,
                _ => (-4i16) as u16,
            };
            c.bus.write16(W_VT.wrapping_add(0x20), delta);
            put32(c, W_VT.wrapping_add(0x24), fakes::FAKE);
        }
    }

    // --- SSXAudioSystem_OnMissionStart (0x29d8e0). ---------------------------------------------

    fn setup_on_mission_start(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_d8e0, 0x0029_d8e0);
        fill_voice_world(c, &mut r, seed, true);
        c.g[A0][0] = sx(W_THIS);
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        adopt_vbases(c, seed);
    }

    // Branches: +0x5fd4 zero (skip vtable call) and nonzero (music vtable slot 0x20 with three
    // deltas, call args logged); clear +0x5fd0/+0x5fd4; voice push sample 0x6d with monitor
    // count 0..3, memset side record, push bank/sample, gain store (with the gain fake mutating
    // the holder cell or the holder pointer), PlayPushedSound, GetRaceMan (args zeroed by the
    // previous fake), and ArcadeSay20A8 with raceMan+0x28 varied.
    #[test]
    fn ssx_audio_system_on_mission_start_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029d8e0__generated,
            a_ssx_audio_system_on_mission_start,
            160,
            &|c, seed| setup_on_mission_start(c, seed),
        );
    }

    // --- SSXAudioSystem_PlayHandplantSfx (0x29dc48). -------------------------------------------

    fn setup_play_handplant(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_dc48, 0x0029_dc48);
        fill_voice_world(c, &mut r, seed, false);
        c.g[A0][0] = sx(W_THIS);
        c.g[A1][0] = sx(W_RIDER);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        adopt_vbases(c, seed);
    }

    // Branches: rider+0x874 zero (skip), nonzero + rider+0x87c zero (skip), both nonzero (push
    // sample 0x61 with monitor count 0..3, gain mutation modes, PlayPushedSound); high-bit flag
    // values count as nonzero.
    #[test]
    fn ssx_audio_system_play_handplant_sfx_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029dc48__generated,
            a_ssx_audio_system_play_handplant_sfx,
            160,
            &|c, seed| setup_play_handplant(c, seed),
        );
    }
}

#[cfg(test)]
mod value_tests {
    use super::*;
    use crate::audio_fakes::{self, AUDIO, GET_GAIN, GET_LISTENER, MEMSET, PLAY_PUSHED};
    use crate::difftest::{Rng, fill};
    use crate::driver_fakes::{self, Returns, Row, Script, pick, pointer};
    use crate::ssx3_ee;
    use std::collections::BTreeSet;

    fn sound_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        audio_fakes::audio(c, r, s);
        let rider = audio_fakes::avalanche(c, r, s);
        audio_fakes::stop_method(c, r, s);
        fill(c, r, AUDIO + 0x5ff0, 0x60 / 4);
        let users = pick(r, &[0, 0, 0, 0, 1, 2, u32::MAX]);
        let on = pick(r, &[1, 1, 1 << 32, u64::MAX]);
        let on = if seed % 3 == 0 { 0 } else { on };
        // A stop has a start before it, but for some.
        let users = if seed % 15 == 0 {
            0
        } else {
            users + u32::from(on == 0 && users < 2)
        };
        c.bus.write32(AUDIO + AVALANCHE_REFCOUNT, users);
        s.always(FIND_RIDER, pointer(r, rider));
        let replay = pick(r, &[0, 0, 1, 1 << 32]);
        s.always(IS_REPLAY_PLAYING, replay);
        let random = u64::from(r.next_u32());
        let volume = pick(r, &[0, 0x7f, 0x80, 64, u64::MAX, random]);
        s.always(CALC_AVALANCHE_VOLUME, volume);
        // It always answers.
        s.always(PLAY_PUSHED, random);
        let slots = AUDIO + 0x6030;
        s.on_event(move |c, n| c.bus.write32(slots + 4 * (n % 3), n));
        // The callee's store reaches the typed vbase word when one is live.
        s.on_store(|c, addr, value| crate::difftest::store32(c, addr, value));
        c.g[A0][0] = pointer(r, AUDIO);
        c.g[A1][0] = on;
        // About half the seeds: the bank and music systems' vbase words and the stream system's
        // (the one `AUDIO + 0x118` names) are typed objects. Not in the unwinding runs: there the
        // generated side keeps the fixture's live objects (only `compare` releases them), so a
        // callee's store would reach the live word and not the RAM the generated body reads.
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 && s.unwinding_call().is_none() {
            let channel = c.bus.read32(AUDIO + AUDIO_SND_ROOT);
            ssx3_game_base::vbase::adopt_vbases(c, 0, &[AUDIO, AUDIO + AUDIO_SND_ROOT, channel]);
        }
    }

    #[test]
    fn ssx_audio_system_set_avalanche_sound_boundary() {
        driver_fakes::check(Row {
            entry: 0x0029_def0,
            old: ssx3_ee::s08::f_0029def0__generated,
            table: TYPED,
            returns: Returns::Nothing,
            seeds: 3000,
            unwind_seeds: 60,
            fixture: sound_fixture,
            exits: &[
                (&[], None),
                (
                    &[
                        IS_REPLAY_PLAYING,
                        FIND_RIDER,
                        audio_fakes::LISTENER_INDEX,
                        audio_fakes::LISTENER_POSITION,
                        MEMSET,
                        CALC_AVALANCHE_VOLUME,
                        GET_GAIN,
                        SNDPLAY_RADIUS_VANISH,
                        GET_LISTENER,
                        PLAY_PUSHED,
                    ],
                    None,
                ),
                (&[BANK_MONITOR_STOP_HANDLE, audio_fakes::STOP], None),
            ],
            kept: &[],
            watch: &[],
        });
    }

    /// A stop without a start counts below zero, as in the game.
    #[test]
    fn unmatched_stop_wraps() {
        let mut c = crate::difftest::fresh();
        c.bus.write32(AUDIO + AVALANCHE_REFCOUNT, 0);
        assert!(ssx_audio_system_set_avalanche_sound(&mut c, sx(AUDIO), 0).is_ok());
        assert_eq!(c.bus.read32(AUDIO + AVALANCHE_REFCOUNT), u32::MAX);
    }

    /// The fixture has no, one and more nodes near the listener, dense ones and others.
    #[test]
    fn avalanche_data_varies() {
        let mut seen = BTreeSet::new();
        for seed in 1..=60 {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(seed);
            c.g[GP][0] = sx(crate::difftest::GAME_GP);
            audio_fakes::avalanche(&mut c, &mut r, &mut Script::default());
            let near = proximity(&mut c, audio_fakes::POSITION);
            seen.insert((near.count.min(2), near.dense));
        }
        assert_eq!(seen.len(), 5, "{seen:?}");
    }
}
