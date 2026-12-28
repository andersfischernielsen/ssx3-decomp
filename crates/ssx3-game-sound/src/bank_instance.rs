//! `BankMonitorInstance`, native: one playing sound of the bank monitor. Asks the sound driver
//! whether it has ended, frees it, places it around the listener each frame, works out its volume
//! from the distance, and sends pan, pitch and volume changes that are large enough to matter.
//!
//! An instance plays through one of three back ends, chosen by the word at `+0`: a sound-bank
//! voice (1), a MIDI player (2) or a stream buffer (3). The first two are driven under the sound
//! lock; the stream buffer functions take the lock themselves.
//!
//! The instances stay in guest memory at their game layout, because the rest of the sound code
//! reads them there. Calls to other game functions go by address.
//!
//! The setters are `void` in the game, but the value they leave in `v0` differs by exit and is
//! kept: each returns it. Left out on purpose: the saved registers, the other scratch registers,
//! and the stack records of the stream status query and the 3D pan, which are Rust values here.

use crate::abi::{arg, arg64, farg};
use crate::call::Unwound;
use crate::guest_call::{call_words, halt, with_stack};
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use crate::ssxaudio::{Pan3D, ssx_audio_system_compute_3d_pan_value};
use crate::streamsys::{STATE_PLAYING, STATE_UNKNOWN, locked_request_status};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, GP_SSX_AUDIO, SsxAudio, read_audio_base, read_volume_at,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;

const SND_IS_HANDLE_DONE: u32 = 0x003b_8ab8;
const SND_SET_PAN: u32 = 0x003b_8c00;
const SND_SET_PITCH: u32 = 0x003b_8790;
const SND_SET_VOLUME: u32 = 0x003b_85f0;
const SND_STOP: u32 = 0x003b_89e0;

const SNDMIDI_GET_STATUS: u32 = 0x003b_9fc8;
const SNDMIDI_SET_PAN: u32 = 0x003b_9c20;
const SNDMIDI_SET_PITCH: u32 = 0x003b_9b68;
const SNDMIDI_SET_VOLUME: u32 = 0x003b_9e48;
const SNDMIDI_STOP: u32 = 0x003b_9920;

const STREAM_BUFFER_SET_PAN: u32 = 0x002a_9ed8;
const STREAM_BUFFER_SET_PITCH: u32 = 0x002a_9f38;
const STREAM_BUFFER_SET_BASE_VOLUME: u32 = 0x002a_9f30;
const STREAM_BUFFER_STOP: u32 = 0x002a_a408;

const INSTANCE_IS_DONE: u32 = 0x002a_ba40;
const INSTANCE_RESET: u32 = 0x002a_bb38;
const CALC_FALLOFF_VOLUME: u32 = 0x002a_bc18;
const GET_FALLOFF_VOLUME: u32 = 0x002a_bc80;
const CALC_DOPPLER_PITCH: u32 = 0x002a_bca0;
const INSTANCE_SET_PAN: u32 = 0x002a_bd90;
const INSTANCE_SET_PITCH: u32 = 0x002a_be78;
const INSTANCE_SET_VOLUME: u32 = 0x002a_bf60;
const INSTANCE_UPDATE_RANGE: u32 = 0x002a_c7f0;
/// Called through the listener's method table.
const COMPUTE_3D_PAN: u32 = 0x0028_5930;

// --- `BankMonitorInstance` fields. -------------------------------------------------------------

/// What plays the sound (one of the `KIND_` values); 0 is a free instance.
#[cfg(test)]
const INST_KIND: u32 = 0x0;
/// The voice, MIDI or stream request handle.
#[cfg(test)]
const INST_HANDLE: u32 = 0x4;
/// Nonzero while the sound plays, not faded out for being out of range.
/// The `StreamBuffer` of a stream.
#[cfg(test)]
const INST_STREAM: u32 = 0xc;
/// Nonzero: the voice runs out; the instance is cleared once it is done.
#[cfg(test)]
const INST_FADING: u32 = 0x54;
/// The last distance to the listener (float), `DISTANCE_UNKNOWN` before the first.
#[cfg(test)]
const INST_DISTANCE: u32 = 0x5c;
/// The address of a further gain (float), or 0.
#[cfg(test)]
const INST_GAIN_PTR: u32 = 0x60;
#[cfg(test)]
const INST_VOLUME: u32 = 0x64;
/// The address of the sound's position, or 0 for one that is not placed.
#[cfg(test)]
const INST_POSITION: u32 = 0x68;
/// The distance at which the sound is silent (float); 0 stands for `DEFAULT_RADIUS`.
#[cfg(test)]
const INST_RADIUS: u32 = 0x88;
/// Gain applied to volumes (float); a negative gain leaves them as they are.
#[cfg(test)]
const INST_GAIN: u32 = 0x90;
/// Nonzero: the distance does not change the volume.
#[cfg(test)]
const INST_FIXED_VOLUME: u32 = 0x94;
/// The volume, out of `VOLUME_MAX`, that counts as full.
#[cfg(test)]
const INST_VOLUME_SCALE: u32 = 0x98;
/// Nonzero: free the instance once its sound has ended.
#[cfg(test)]
const INST_CLOSE_ON_END: u32 = 0x9c;
/// The pitch, volume and pan last sent (the volume is negative before the first one).
#[cfg(test)]
const INST_LAST_PITCH: u32 = 0xb0;
#[cfg(test)]
const INST_LAST_VOLUME: u32 = 0xb4;
#[cfg(test)]
const INST_LAST_PAN: u32 = 0xb8;

const KIND_FREE: u32 = 0;
const KIND_VOICE: u32 = 1;
const KIND_MIDI: u32 = 2;
const KIND_STREAM: u32 = 3;

/// `SNDMIDI_GetStatus`: the player has stopped.
const MIDI_STATUS_STOPPED: u64 = 2;

/// Changes up to these sizes are not sent.
const PAN_STEP: u32 = 0x1ff;
const PITCH_STEP: u32 = 0xff;
const VOLUME_STEP: u32 = 4;

const PITCH_MAX: i64 = 0x3fff;
const VOLUME_MAX: i64 = 0x7f;
/// The volume that asks for a stop; compared as a whole register.
const VOLUME_STOP: u64 = u64::MAX;

/// A sound this near the listener has its full volume.
const FULL_VOLUME_DISTANCE: FpuF32 = FpuF32(0x3f00_0000); // 0.5
const DEFAULT_RADIUS: FpuF32 = FpuF32(0x41f0_0000); // 30.0
const DISTANCE_UNKNOWN: FpuF32 = FpuF32(0xbf80_0000); // -1.0
/// The pitch that leaves a sound as it is.
const PITCH_ONE: FpuF32 = FpuF32(0x4580_0000); // 4096.0

// --- `BankMonitor` fields. ---------------------------------------------------------------------

/// The method table of the listener, with the 3D pan at `SLOT_COMPUTE_3D_PAN`.
const MONITOR_LISTENER: u32 = 0x8d8;
const SLOT_COMPUTE_3D_PAN: u32 = 0x30;
/// `cSSXAudio::mSoundVolume`: the first of its 11 records, and `appliedVolume`'s place in one.
const SOUND_VOLUMES: u32 = 0x62bc;
const SOUND_VOLUME_COUNT: u32 = 11;
const APPLIED_VOLUME: u32 = 0xc;
/// `mDopplerEnable` and `mPositionalEnable` of the monitor are `SsxAudio` fields; the tests'
/// fixtures place them by offset.
#[cfg(test)]
const MONITOR_DOPPLER: u32 = 0x8e0;
#[cfg(test)]
const MONITOR_3D: u32 = 0x8e4;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// The quotient of the EE's signed 32-bit division, which has one for every pair of numbers.
fn div_i32(n: i32, d: i32) -> i32 {
    match d {
        0 if n < 0 => 1,
        0 => -1,
        _ => n.wrapping_div(d),
    }
}

/// Call a driver function on the instance's handle under the sound lock, with `rest` after the
/// handle, which is read once the lock is held. Returns the function's answer and what
/// `SND_Unlock` leaves in `v0`.
fn call_locked(c: &mut Cpu, this: u32, target: u32, rest: &[u64]) -> R<(u64, u64)> {
    call_words(c, SND_LOCK, &[])?;
    let mut args = [0; 3];
    args[0] = sx(c.read_object::<BankMonitorInstance, _>(this, |i| i.handle));
    args[1..=rest.len()].copy_from_slice(rest);
    let answer = call_words(c, target, &args[..=rest.len()])?;
    let unlocked = call_words(c, SND_UNLOCK, &[])?;
    Ok((answer, unlocked))
}

/// Call a `StreamBuffer` function on the instance's stream, with `rest` after the pointer.
fn call_stream(c: &mut Cpu, this: u32, target: u32, rest: &[u64]) -> R<u64> {
    let mut args = [0; 3];
    args[0] = sx(c.read_object::<BankMonitorInstance, _>(this, |i| i.bank));
    args[1..=rest.len()].copy_from_slice(rest);
    call_words(c, target, &args[..=rest.len()])
}

/// The `v0` a setter leaves when the instance has none of the three kinds.
fn no_back_end(kind: u32) -> u64 {
    if (kind as i32) < KIND_STREAM as i32 {
        1
    } else {
        3
    }
}

/// `new` is at most `step` away from `last`, in wrapping 32-bit arithmetic.
fn within(new: u32, last: u32, step: u32) -> bool {
    new.wrapping_sub(last).wrapping_add(step) <= 2 * step
}

// --- The end of a sound. -----------------------------------------------------------------------

/// `int BankMonitorInstance_IsDone(BankMonitorInstance *self)` (0x002aba40): has the sound ended?
///
/// A voice has when `SND_IsHandleDone` answers nonzero, a MIDI player when its status is 2 or an
/// error, a stream when the driver does not know the request or its handle. The driver's answers
/// are tested as whole registers. An instance of any other kind counts as ended. The driver is
/// asked under the sound lock.
pub fn bank_monitor_instance_is_done(c: &mut Cpu, this: u32) -> R<bool> {
    with_stack(c, 0x40, |c| {
        match c.read_object::<BankMonitorInstance, _>(this, |i| i.kind) {
            KIND_VOICE => {
                let (done, _) = call_locked(c, this, SND_IS_HANDLE_DONE, &[])?;
                Ok(done != 0)
            }
            KIND_MIDI => {
                let (status, _) = call_locked(c, this, SNDMIDI_GET_STATUS, &[])?;
                Ok(status == MIDI_STATUS_STOPPED || (status as i64) < 0)
            }
            KIND_STREAM => {
                call_words(c, SND_LOCK, &[])?;
                let handle = c.read_object::<BankMonitorInstance, _>(this, |i| i.handle);
                let request = locked_request_status(c, handle)?;
                call_words(c, SND_UNLOCK, &[])?;
                Ok((request.code as i32) < 0 || request.state == STATE_UNKNOWN)
            }
            _ => Ok(true),
        }
    })
}

/// `int BankMonitorInstance_PollFree(BankMonitorInstance *self)` (0x002abb80): is the instance
/// free? One marked to close at its end is reset here once its sound has ended, and is then free.
///
/// `this` is a whole register because the calls get it unchanged; `IsDone`'s answer is tested as
/// one.
pub fn bank_monitor_instance_poll_free(c: &mut Cpu, this: u64) -> R<bool> {
    let inst = this as u32;
    with_stack(c, 0x20, |c| {
        if c.read_object::<BankMonitorInstance, _>(inst, |i| i.kind) == 0 {
            return Ok(true);
        }
        if c.read_object::<BankMonitorInstance, _>(inst, |i| i.close_on_end) == 0
            || call_words(c, INSTANCE_IS_DONE, &[this])? == 0
        {
            return Ok(false);
        }
        call_words(c, INSTANCE_RESET, &[this])?;
        Ok(true)
    })
}

// --- Volume by distance. -----------------------------------------------------------------------

/// `int BankMonitor_CalcFalloffVolume(float distance, float radius, int volume)` (0x002abc18):
/// the volume of a sound `distance` away from the listener.
///
/// It is full up to half a unit away, then falls with the square of the remaining share of
/// `radius`, truncated to an integer. At `radius` and beyond, or without a positive radius, it
/// is 0.
pub fn bank_monitor_calc_falloff_volume(distance: FpuF32, radius: FpuF32, volume: u32) -> i32 {
    let mut distance = distance - FULL_VOLUME_DISTANCE;
    if distance.lt(FpuF32::ZERO) {
        distance = FpuF32::ZERO;
    }
    // The distance is not negative here, so a radius above it is positive.
    if !distance.lt(radius) {
        return 0;
    }
    let share = (radius - distance).div(radius);
    (share * share * FpuF32::from_i32(volume as i32)).to_i32()
}

/// `int BankMonitorInstance_GetFalloffVolume(BankMonitorInstance *self, int volume,
/// float distance, float radius)` (0x002abc80): `BankMonitor_CalcFalloffVolume` of the
/// arguments; the instance is not used. The volume and the result are passed on as whole
/// registers.
pub fn bank_monitor_instance_get_falloff_volume(
    c: &mut Cpu,
    volume: u64,
    distance: FpuF32,
    radius: FpuF32,
) -> R<u64> {
    with_stack(c, 0x10, |c| {
        c.f[12] = distance.0;
        c.f[13] = radius.0;
        call_words(c, CALC_FALLOFF_VOLUME, &[volume])
    })
}

// --- Changes to a playing sound. ---------------------------------------------------------------

/// `void BankMonitorInstance_SetPan(BankMonitorInstance *self, int pan, int spread)`
/// (0x002abd90): when the pan is more than 0x1ff away from the last one sent, stores it and sends
/// it to the voice, MIDI player or stream. The MIDI player takes no spread.
///
/// `pan` and `spread` are whole registers because the callees get them unchanged; the comparison
/// and the store use the low word. Returns the `v0` the function leaves: 1 when nothing moved,
/// 1 or 3 for an instance that plays nothing, else what the last call left.
pub fn bank_monitor_instance_set_pan(c: &mut Cpu, this: u32, pan: u64, spread: u64) -> R<u64> {
    let last = c.read_object::<BankMonitorInstance, _>(this, |i| i.sent_pan);
    if within(pan as u32, last, PAN_STEP) {
        return Ok(1);
    }
    let kind = c.read_object::<BankMonitorInstance, _>(this, |i| i.kind);
    c.object::<BankMonitorInstance>(this).sent_pan = pan as u32;
    // The callees may leave `v0` alone; the game has the kind it matched in it.
    c.g[V0][0] = u64::from(kind);
    with_stack(c, 0x40, |c| match kind {
        KIND_VOICE => Ok(call_locked(c, this, SND_SET_PAN, &[pan, spread])?.1),
        KIND_MIDI => Ok(call_locked(c, this, SNDMIDI_SET_PAN, &[pan])?.1),
        KIND_STREAM => call_stream(c, this, STREAM_BUFFER_SET_PAN, &[pan, spread]),
        _ => Ok(no_back_end(kind)),
    })
}

/// `void BankMonitorInstance_SetPitch(BankMonitorInstance *self, int pitch)` (0x002abe78): limits
/// the pitch to 0..0x3fff and, when it is more than 0xff away from the last one sent, stores it
/// and sends it to the voice, MIDI player or stream.
///
/// `pitch` is a whole register because the limits compare all 64 bits. Returns the `v0` the
/// function leaves: 1 when nothing moved, 1 or 3 for an instance that plays nothing, else what
/// the last call left.
pub fn bank_monitor_instance_set_pitch(c: &mut Cpu, this: u32, pitch: u64) -> R<u64> {
    let pitch = (pitch as i64).clamp(0, PITCH_MAX) as u32;
    let last = c.read_object::<BankMonitorInstance, _>(this, |i| i.sent_pitch);
    if within(pitch, last, PITCH_STEP) {
        return Ok(1);
    }
    let kind = c.read_object::<BankMonitorInstance, _>(this, |i| i.kind);
    c.object::<BankMonitorInstance>(this).sent_pitch = pitch;
    let pitch = u64::from(pitch);
    // The callees may leave `v0` alone; the game has the kind it matched in it.
    c.g[V0][0] = u64::from(kind);
    with_stack(c, 0x30, |c| match kind {
        KIND_VOICE => Ok(call_locked(c, this, SND_SET_PITCH, &[pitch])?.1),
        KIND_MIDI => Ok(call_locked(c, this, SNDMIDI_SET_PITCH, &[pitch])?.1),
        KIND_STREAM => call_stream(c, this, STREAM_BUFFER_SET_PITCH, &[pitch]),
        _ => Ok(no_back_end(kind)),
    })
}

/// `void BankMonitorInstance_SetVolume(BankMonitorInstance *self, int volume)` (0x002abf60):
/// scales the volume by the instance's gain (unless the gain is negative), limits it to 0..127
/// and, when no volume was sent yet or it is more than 4 away from the last one, stores it and
/// sends it to the voice, MIDI player or stream.
///
/// A volume of -1 stops the sound instead of setting its volume, but only past the same
/// comparison: it counts as volume 0, so a sound last sent a volume of 0..4 is not stopped.
///
/// `volume` is a whole register: the stop test compares all 64 bits, and so do the limits when
/// no gain applies. Returns the `v0` the function leaves: 1 when nothing moved, 1 or 3 for an
/// instance that plays nothing, else what the last call left.
pub fn bank_monitor_instance_set_volume(c: &mut Cpu, this: u32, volume: u64) -> R<u64> {
    let kind = c.read_object::<BankMonitorInstance, _>(this, |i| i.kind);
    if !matches!(kind, KIND_VOICE | KIND_MIDI | KIND_STREAM) {
        return Ok(no_back_end(kind));
    }
    let gain = FpuF32(c.read_object::<BankMonitorInstance, _>(this, |i| i.gain));
    let scaled = if FpuF32::ZERO.le(gain) {
        i64::from((gain * FpuF32::from_i32(volume as i32)).to_i32())
    } else {
        volume as i64
    };
    let level = scaled.clamp(0, VOLUME_MAX) as u32;
    let last = c.read_object::<BankMonitorInstance, _>(this, |i| i.sent_volume);
    let first = (last as i32) < 0;
    if !first && within(level, last, VOLUME_STEP) {
        return Ok(1);
    }
    c.object::<BankMonitorInstance>(this).sent_volume = level;
    let stop = volume == VOLUME_STOP;
    let level = u64::from(level);
    // The callees may leave `v0` alone (`StreamBuffer_SetBaseVolume` only stores a byte); the game
    // has the result of its last comparison in it.
    c.g[V0][0] = u64::from(first && scaled >= 0);
    with_stack(c, 0x50, |c| match (kind, stop) {
        (KIND_VOICE, true) => Ok(call_locked(c, this, SND_STOP, &[])?.1),
        (KIND_VOICE, false) => Ok(call_locked(c, this, SND_SET_VOLUME, &[level])?.1),
        (KIND_MIDI, true) => Ok(call_locked(c, this, SNDMIDI_STOP, &[])?.1),
        (KIND_MIDI, false) => Ok(call_locked(c, this, SNDMIDI_SET_VOLUME, &[level])?.1),
        (_, true) => call_stream(c, this, STREAM_BUFFER_STOP, &[]),
        (_, false) => call_stream(c, this, STREAM_BUFFER_SET_BASE_VOLUME, &[level]),
    })
}

// --- The update of each frame. ------------------------------------------------------------------

/// `void BankMonitorInstance_Update3D(BankMonitorInstance *self, BankMonitor *monitor, float dt)`
/// (0x002ac868): sends a playing sound's pan, pitch and volume for this frame. One that fades out
/// is only cleared once it is done. A free instance, and a stream that does not play yet, are left
/// alone.
///
/// `this` and `monitor` are whole registers because the calls get them unchanged. Returns the
/// `v0` that the game leaves.
pub fn bank_monitor_instance_update_3d(c: &mut Cpu, this: u64, monitor: u64, dt: FpuF32) -> R<u64> {
    let inst = this as u32;
    with_stack(c, 0x90, |c| {
        match c.read_object::<BankMonitorInstance, _>(inst, |i| i.kind) {
            KIND_FREE => return Ok(c.g[V0][0]),
            KIND_STREAM => {
                call_words(c, SND_LOCK, &[])?;
                let handle = c.read_object::<BankMonitorInstance, _>(inst, |i| i.handle);
                let request = locked_request_status(c, handle)?;
                call_words(c, SND_UNLOCK, &[])?;
                if request.code as i32 <= 0 && request.state != STATE_PLAYING {
                    return Ok(2);
                }
            }
            _ => {}
        }
        let is_placed = read_audio_base(c, monitor as u32, BANK_MONITOR, |a| {
            a.bank_monitor_positional_enable
        }) != 0
            && c.read_object::<BankMonitorInstance, _>(inst, |i| i.position) != 0;
        let volume = if is_placed {
            place(c, this, monitor, dt)?
        } else {
            sx(c.read_object::<BankMonitorInstance, _>(inst, |i| i.volume))
        };

        let fading = sx(c.read_object::<BankMonitorInstance, _>(inst, |i| i.fading));
        if fading != 0 {
            c.g[V0][0] = fading;
            if call_words(c, INSTANCE_IS_DONE, &[this])? != 0 {
                let obj = c.object::<BankMonitorInstance>(inst);
                obj.playing = 0;
                obj.handle = u32::MAX;
                obj.fading = 0;
            }
            return Ok(u64::MAX);
        }
        let gain = sx(c.read_object::<BankMonitorInstance, _>(inst, |i| i.gain_ptr));
        let volume = if gain != 0 {
            let gain = gain_at(c, gain as u32);
            let scaled = FpuF32::from_i32(volume as i32) * gain;
            sx(scaled.to_i32() as u32)
        } else {
            volume
        };
        // `SetVolume` always answers; the game has the address in `v0` when it calls.
        c.g[V0][0] = gain;
        call_words(c, INSTANCE_SET_VOLUME, &[this, volume])
    })
}

/// The gain at `ptr`, an instance's `gain_ptr`: what `cSSXAudio::GetCurrAppliedVolumePtr` handed
/// out. Usually a volume record's `appliedVolume` (`&mSoundVolume[i].appliedVolume`), read through
/// [`read_volume_at`] (the typed record of the live audio system). A character's volume
/// (`&mCharacterVolume[i]`), or any other word, is read through a window.
fn gain_at(c: &mut Cpu, ptr: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    let audio = rd32(c, gp.wrapping_add(GP_SSX_AUDIO as u32));
    let first = audio.wrapping_add(SOUND_VOLUMES + APPLIED_VOLUME);
    let rel = ptr.wrapping_sub(first);
    if rel < SOUND_VOLUME_COUNT * SsxAudio::SOUND_VOLUME_SIZE
        && rel.is_multiple_of(SsxAudio::SOUND_VOLUME_SIZE)
    {
        let record = ptr.wrapping_sub(APPLIED_VOLUME);
        return FpuF32(read_volume_at(c, record, |v| v.applied_volume.to_bits()));
    }
    c.peek_at(&[ptr], |c| rdf(c, ptr))
}

/// Sends the pan and pitch of a sound that has a position, stores its distance, and returns its
/// volume, `0..=VOLUME_MAX`.
fn place(c: &mut Cpu, this: u64, monitor: u64, dt: FpuF32) -> R<u64> {
    let inst = this as u32;
    let (distance, pan) = listen(c, inst, monitor as u32)?;
    let is_in_range = c.read_object::<BankMonitorInstance, _>(inst, |i| i.fixed_volume) != 0 || {
        c.f[12] = distance.0;
        call_words(c, INSTANCE_UPDATE_RANGE, &[this, monitor])? != 0
    };
    let volume = if is_in_range {
        let pitch = doppler(c, this, monitor as u32, distance, dt)?;
        send_place(c, this, distance, pan, pitch)?
    } else {
        0
    };
    c.object::<BankMonitorInstance>(inst).distance = distance.0;
    Ok((volume as i64).clamp(0, VOLUME_MAX) as u64)
}

/// The distance from the listener and the direction.
///
/// The game calls a virtual method. `SSXAudioSystem` is the only class that has one there: the two
/// abstract tables hold `__pure_virtual`.
fn listen(c: &mut Cpu, inst: u32, monitor: u32) -> R<(FpuF32, Pan3D)> {
    let method = rd32(c, monitor.wrapping_add(MONITOR_LISTENER)).wrapping_add(SLOT_COMPUTE_3D_PAN);
    let listener = monitor.wrapping_add(c.lh(method) as u32);
    let target = rd32(c, method.wrapping_add(4));
    if target != COMPUTE_3D_PAN {
        return Err(halt(c, &format!("unknown listener method {target:#x}")));
    }
    let placement = ssx_audio_system_compute_3d_pan_value(c, listener, inst)?;
    // Without a game module the game sends what its stack holds; 0, 0 is its pan when disabled.
    let pan = placement.pan.unwrap_or_default();
    Ok((placement.distance_squared.sqrt(), pan))
}

/// The pitch factor for the change of distance since the last frame; 1 for the first frame or with
/// the effect off.
fn doppler(c: &mut Cpu, this: u64, monitor: u32, distance: FpuF32, dt: FpuF32) -> R<FpuF32> {
    let last = FpuF32(c.read_object::<BankMonitorInstance, _>(this as u32, |i| i.distance));
    if last.eq_s(DISTANCE_UNKNOWN) {
        return Ok(FpuF32::ONE);
    }
    if read_audio_base(c, monitor, BANK_MONITOR, |a| a.bank_monitor_doppler_enable) == 0 {
        return Ok(FpuF32::ONE);
    }
    c.f[12] = (last - distance).0;
    c.f[13] = dt.0;
    call_words(c, CALC_DOPPLER_PITCH, &[this])?;
    Ok(FpuF32(c.f[0]))
}

/// Sends the pan and pitch of a sound in range. Returns the volume at its distance.
fn send_place(c: &mut Cpu, this: u64, distance: FpuF32, pan: Pan3D, pitch: FpuF32) -> R<u64> {
    let inst = this as u32;
    let azimuth = u64::from(pan.azimuth);
    let elevation = i64::from(pan.elevation) as u64;
    call_words(c, INSTANCE_SET_PAN, &[this, azimuth, elevation])?;
    let pitch = sx((pitch * PITCH_ONE).to_i32() as u32);
    call_words(c, INSTANCE_SET_PITCH, &[this, pitch])?;

    let volume = sx(c.read_object::<BankMonitorInstance, _>(inst, |i| i.volume));
    if c.read_object::<BankMonitorInstance, _>(inst, |i| i.fixed_volume) != 0 {
        return Ok(volume);
    }
    let radius = FpuF32(c.read_object::<BankMonitorInstance, _>(inst, |i| i.radius));
    let radius = if radius.eq_s(FpuF32::ZERO) {
        DEFAULT_RADIUS
    } else {
        radius
    };
    c.f[12] = distance.0;
    c.f[13] = radius.0;
    let volume = call_words(c, GET_FALLOFF_VOLUME, &[this, volume])?;
    let scale = c.read_object::<BankMonitorInstance, _>(inst, |i| i.volume_scale) as i32;
    if i64::from(scale) == VOLUME_MAX {
        return Ok(volume);
    }
    let scaled = (volume as i32).wrapping_mul(VOLUME_MAX as i32);
    Ok(sx(div_i32(scaled, scale) as u32))
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leaves the result in `v0` and returns to `ra`; an unwound call leaves the machine as it is.
fn finish(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_is_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_instance_is_done(c, arg(c, 0));
    finish(c, ra, r.map(u64::from));
}

fn a_poll_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_instance_poll_free(c, arg64(c, 0));
    finish(c, ra, r.map(u64::from));
}

fn a_calc_falloff_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = bank_monitor_calc_falloff_volume(farg(c, 0), farg(c, 1), arg(c, 0));
    finish(c, ra, Ok(sx(v as u32)));
}

fn a_get_falloff_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_instance_get_falloff_volume(c, arg64(c, 1), farg(c, 0), farg(c, 1));
    finish(c, ra, r);
}

fn a_set_pan(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_instance_set_pan(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    finish(c, ra, r);
}

fn a_set_pitch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_instance_set_pitch(c, arg(c, 0), arg64(c, 1));
    finish(c, ra, r);
}

fn a_set_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_instance_set_volume(c, arg(c, 0), arg64(c, 1));
    finish(c, ra, r);
}

fn a_update_3d(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_instance_update_3d(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    finish(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_ba40, a_is_done, "BankMonitorInstance_IsDone"),
    (0x002a_bb80, a_poll_free, "BankMonitorInstance_PollFree"),
    (
        0x002a_bc18,
        a_calc_falloff_volume,
        "BankMonitor_CalcFalloffVolume",
    ),
    (
        0x002a_bc80,
        a_get_falloff_volume,
        "BankMonitorInstance_GetFalloffVolume",
    ),
    (0x002a_bd90, a_set_pan, "BankMonitorInstance_SetPan"),
    (0x002a_be78, a_set_pitch, "BankMonitorInstance_SetPitch"),
    (0x002a_bf60, a_set_volume, "BankMonitorInstance_SetVolume"),
    (0x002a_c868, a_update_3d, "BankMonitorInstance_Update3D"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::sync::atomic::AtomicUsize;

    const SEEDS: u32 = 480;

    /// This module's gate word and magic, and its private fixture range (`DATA + 0x63_8000` ..
    /// `+ 0x64_0000`).
    const BASE: u32 = DATA + 0x63_8000;
    const SPAN: u32 = 0x8000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0006;
    /// The fakes' call counter, the call that unwinds, and the call that stores `MUT_VAL` at
    /// `MUT_ADDR` (a callee changing the caller's objects).
    const FAKE_N: u32 = BASE + 0x4;
    const UNWIND_AT: u32 = BASE + 0x8;
    const MUT_AT: u32 = BASE + 0xc;
    const MUT_ADDR: u32 = BASE + 0x10;
    const MUT_VAL: u32 = BASE + 0x14;
    /// Whether every callee leaves `v0` as it finds it, and whether the status query is the
    /// installed one.
    const KEEP_V0: u32 = BASE + 0x18;
    const INSTALLED_STATUS: u32 = BASE + 0x1c;
    /// The outcome of the function under test: `v0`, `pc`, `sp`.
    const RESULT: u32 = BASE + 0x20;
    /// The fakes' whole `v0` answers, and their journal, by call index.
    const ANSWERS: u32 = BASE + 0x80;
    const JOURNAL: u32 = BASE + 0x400;
    const JOURNAL_ENTRY: u32 = 0x40;
    const MAX_CALLS: u32 = 16;

    /// Fixture objects: the instance, two stream buffers, a driver stream and its requests.
    const INST: u32 = BASE + 0x1000;
    const BUFFER_A: u32 = BASE + 0x1100;
    const BUFFER_B: u32 = BASE + 0x1200;
    const STREAM: u32 = BASE + 0x2000;
    const REQUEST: u32 = BASE + 0x2200;
    const OTHER_REQUEST: u32 = BASE + 0x2300;

    /// `SNDSTRM_GetRequestStatus`, whose body the typed `IsDone` runs as Rust, the size of its
    /// old frame, and the calls it makes.
    const GET_REQUEST_STATUS: u32 = 0x003b_7c40;
    const GET_REQUEST_STATUS_FRAME: u64 = 0x50;
    const GET_STREAM: u32 = 0x003b_6a38;
    const FIND_REQUEST: u32 = 0x003b_7a70;
    const UMUL: u32 = 0x003c_6380;
    const UDIV: u32 = 0x003c_64a8;
    const STATUS_CALLS: [u32; 4] = [GET_STREAM, FIND_REQUEST, UMUL, UDIV];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn rand64(r: &mut Rng) -> u64 {
        u64::from(r.next_u32()) << 32 | u64::from(r.next_u32())
    }

    thread_local! {
        /// The fixture range as the unwinding fake left it.
        static AT_UNWIND: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
        /// The outcomes of the wrapped runs: the callees in order and `v0`.
        static OUTCOMES: RefCell<BTreeSet<(Vec<u32>, u64)>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn snapshot(c: &mut Cpu) -> Vec<u32> {
        // The typed side keeps the instance in Rust until a flush: compare the same bytes.
        c.flush_objects();
        (0..SPAN / 4).map(|i| c.bus.read32(BASE + 4 * i)).collect()
    }

    /// The callees of a run, in order.
    fn callees(c: &mut Cpu) -> Vec<u32> {
        let n = c.bus.read32(FAKE_N);
        assert!(n <= MAX_CALLS, "{n} calls");
        (0..n)
            .map(|i| c.bus.read32(JOURNAL + JOURNAL_ENTRY * i))
            .collect()
    }

    /// What a fake does besides journalling its call.
    #[derive(Clone, Copy, PartialEq)]
    enum Effect {
        /// Clobbers the caller-saved registers and answers `ANSWERS[n]`.
        Answer,
        /// The same, and journals `f12` and `f13`.
        FloatArgs,
        /// The same, and clears the instance fields the real `Reset` clears.
        Reset,
        /// Stores the byte `a1` at `a0 + 0xc` and touches no register, as the real
        /// `StreamBuffer_SetBaseVolume` does.
        StoreVolume,
    }

    /// A gated fake: counts its call, journals its address and the first `lanes` argument
    /// registers whole, stores the fixture's mutation at the chosen call, has its effect, and
    /// returns, or unwinds at the chosen call (keeping a snapshot of the fixture range). With
    /// the gate off it runs what the slot held.
    fn fake_common(
        c: &mut Cpu,
        generated: fn(&mut Cpu),
        prev: &'static AtomicUsize,
        target: u32,
        lanes: usize,
        effect: Effect,
    ) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev, generated);
        }
        let n = c.bus.read32(FAKE_N);
        c.bus.write32(FAKE_N, n + 1);
        let slot = n.min(MAX_CALLS - 1);
        let entry = JOURNAL + JOURNAL_ENTRY * slot;
        put32(c, entry, target);
        put32(c, entry + 4, c.pc);
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate().take(lanes) {
            let v = c.g[r][0];
            c.bus.write64(entry + 8 + 8 * i as u32, v);
        }
        if effect == Effect::FloatArgs {
            let (a, b) = (c.f[12], c.f[13]);
            put32(c, entry + 0x28, a);
            put32(c, entry + 0x2c, b);
        }
        if n == c.bus.read32(MUT_AT) {
            let a = c.bus.read32(MUT_ADDR);
            let v = c.bus.read32(MUT_VAL);
            // A callee changing the instance: only the live value on the typed side,
            // only RAM on the generated side.
            if (INST..INST + 0xc0).contains(&a) {
                if let Some(obj) = c.live_object::<BankMonitorInstance>(INST) {
                    match a - INST {
                        0x00 => obj.kind = v,
                        0x04 => obj.handle = v,
                        0x08 => obj.playing = v,
                        0x0c => obj.bank = v,
                        0x54 => obj.fading = v,
                        0x58 => obj.locked = v,
                        0x5c => obj.distance = v,
                        0x60 => obj.gain_ptr = v,
                        0x64 => obj.volume = v,
                        0x68 => obj.position = v,
                        0x80 => obj.owner = v,
                        0x84 => obj.player = v,
                        0x88 => obj.radius = v,
                        0x8c => obj.range = v,
                        0x90 => obj.gain = v,
                        0x94 => obj.fixed_volume = v,
                        0x98 => obj.volume_scale = v,
                        0x9c => obj.close_on_end = v,
                        0xa0 => obj.word_a0 = v,
                        0xa4 => obj.word_a4 = v,
                        0xb0 => obj.sent_pitch = v,
                        0xb4 => obj.sent_volume = v,
                        0xb8 => obj.sent_pan = v,
                        _ => put32(c, a, v),
                    }
                } else {
                    put32(c, a, v);
                }
            } else {
                put32(c, a, v);
            }
        }
        let this = c.g[A0][0] as u32;
        match effect {
            Effect::StoreVolume => {
                let v = c.g[A1][0];
                c.sb(this.wrapping_add(0xc), v);
            }
            Effect::Reset => {
                if let Some(obj) = c.live_object::<BankMonitorInstance>(this) {
                    obj.kind = 0;
                    obj.fading = 0;
                    obj.locked = 0;
                } else {
                    for at in [INST_KIND, 0x54, 0x58] {
                        put32(c, this.wrapping_add(at), 0);
                    }
                }
            }
            Effect::Answer | Effect::FloatArgs => {}
        }
        let unwind = n == c.bus.read32(UNWIND_AT);
        if unwind {
            let s = snapshot(c);
            AT_UNWIND.with(|a| *a.borrow_mut() = s);
        }
        if effect != Effect::StoreVolume {
            for (i, r) in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1]
                .into_iter()
                .enumerate()
            {
                c.g[r][0] = 0x0000_1111_0000_0000u64.wrapping_add((i as u64) << 32)
                    | (0x1000 + 0x10 * u64::from(n) + i as u64);
            }
            c.f[0] = 0x3f80_0001 + n;
            c.f[1] = 0x3fc0_0001 + n;
            c.f[12] = 0x4000_0001 + n;
            c.f[13] = 0x4040_0001 + n;
            if c.bus.read32(KEEP_V0) == 0 {
                c.g[V0][0] = c.bus.read64(ANSWERS + 8 * slot);
            }
        }
        c.pc = if unwind {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($fake:ident $shard:ident $generated:ident $slot:ident $target:ident $lanes:literal $effect:ident;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    fake_common(
                        c,
                        ssx3_ee::$shard::$generated,
                        prev_cell($fake),
                        $target,
                        $lanes,
                        Effect::$effect,
                    );
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    use std::ptr::addr_of_mut;
                    $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, prev_cell($fake));)*
                });
                put32(c, GATE, MAGIC);
            }
        };
    }

    // Every callee, faked at its override slot, with the number of argument registers its real
    // body reads: the lock calls take none, the handle and player functions test and compare the
    // handle, pan, pitch and volume as whole registers.
    gated_fakes!(
        fake_lock s13 f_003b58a0__generated OVERRIDE_003B58A0 SND_LOCK 0 Answer;
        fake_unlock s13 f_003b58d8__generated OVERRIDE_003B58D8 SND_UNLOCK 0 Answer;
        fake_is_handle_done s13 f_003b8ab8__generated OVERRIDE_003B8AB8 SND_IS_HANDLE_DONE 1 Answer;
        fake_set_pan s13 f_003b8c00__generated OVERRIDE_003B8C00 SND_SET_PAN 3 Answer;
        fake_set_pitch s13 f_003b8790__generated OVERRIDE_003B8790 SND_SET_PITCH 2 Answer;
        fake_set_volume s13 f_003b85f0__generated OVERRIDE_003B85F0 SND_SET_VOLUME 2 Answer;
        fake_stop s13 f_003b89e0__generated OVERRIDE_003B89E0 SND_STOP 1 Answer;
        fake_midi_status s13 f_003b9fc8__generated OVERRIDE_003B9FC8 SNDMIDI_GET_STATUS 1 Answer;
        fake_midi_pan s13 f_003b9c20__generated OVERRIDE_003B9C20 SNDMIDI_SET_PAN 2 Answer;
        fake_midi_pitch s13 f_003b9b68__generated OVERRIDE_003B9B68 SNDMIDI_SET_PITCH 2 Answer;
        fake_midi_volume s13 f_003b9e48__generated OVERRIDE_003B9E48 SNDMIDI_SET_VOLUME 2 Answer;
        fake_midi_stop s13 f_003b9920__generated OVERRIDE_003B9920 SNDMIDI_STOP 1 Answer;
        fake_buffer_pan s08 f_002a9ed8__generated OVERRIDE_002A9ED8 STREAM_BUFFER_SET_PAN 3 Answer;
        fake_buffer_pitch s08 f_002a9f38__generated OVERRIDE_002A9F38 STREAM_BUFFER_SET_PITCH 2 Answer;
        fake_buffer_volume s08 f_002a9f30__generated OVERRIDE_002A9F30 STREAM_BUFFER_SET_BASE_VOLUME 2 StoreVolume;
        fake_buffer_stop s08 f_002aa408__generated OVERRIDE_002AA408 STREAM_BUFFER_STOP 1 Answer;
        fake_is_done s08 f_002aba40__generated OVERRIDE_002ABA40 INSTANCE_IS_DONE 1 Answer;
        fake_reset s08 f_002abb38__generated OVERRIDE_002ABB38 INSTANCE_RESET 1 Reset;
        fake_calc_falloff s08 f_002abc18__generated OVERRIDE_002ABC18 CALC_FALLOFF_VOLUME 1 FloatArgs;
        fake_get_stream s13 f_003b6a38__generated OVERRIDE_003B6A38 GET_STREAM 1 Answer;
        fake_find_request s13 f_003b7a70__generated OVERRIDE_003B7A70 FIND_REQUEST 1 Answer;
        fake_umul s13 f_003c6380__generated OVERRIDE_003C6380 UMUL 2 Answer;
        fake_udiv s13 f_003c64a8__generated OVERRIDE_003C64A8 UDIV 2 Answer;
    );

    /// `SNDSTRM_GetRequestStatus` for the old body: the installed adapter where the fixture asks
    /// for it, the generated frame for the unwind comparison, else the prior slot.
    fn status_query(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC && c.bus.read32(INSTALLED_STATUS) == 2 {
            return ssx3_ee::s13::f_003b7c40__generated(c);
        }
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(INSTALLED_STATUS) == 0 {
            let generated = ssx3_ee::s13::f_003b7c40__generated;
            return fall_back(c, prev_cell(status_query), generated);
        }
        let installed = ssx3_game_sys::sndstrm::TYPED
            .iter()
            .find(|(at, ..)| *at == GET_REQUEST_STATUS)
            .expect("the status query's adapter");
        (installed.1)(c)
    }

    fn arm_status_query() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7C40),
                status_query,
                prev_cell(status_query),
            );
        });
    }

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    /// Scrambled registers, armed fakes with random whole answers, a random instance with a
    /// stream buffer, then the test's own fixture.
    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, 0x5d10_0000 ^ u64::from(entry), 0);
        c.pc = entry;
        arm(c);
        put32(c, FAKE_N, 0);
        put32(c, UNWIND_AT, u32::MAX);
        put32(c, MUT_AT, u32::MAX);
        put32(c, KEEP_V0, 0);
        put32(c, INSTALLED_STATUS, 0);
        for n in 0..MAX_CALLS {
            let v = rand64(&mut r);
            c.bus.write64(ANSWERS + 8 * n, v);
        }
        for at in (0..0x240).step_by(4) {
            let v = r.next_u32();
            put32(c, INST + at, v);
        }
        let buffer = pick(&mut r, &[BUFFER_A, BUFFER_B]);
        put32(c, INST + INST_STREAM, buffer);
        // The instance pointer, one time in four with a random upper word.
        c.g[A0][0] = if r.next_u32() % 4 == 0 {
            u64::from(r.next_u32()) << 32 | u64::from(INST)
        } else {
            sx(INST)
        };
        fix(c, &mut r, seed);
    }

    /// One seed in two, call 0 or 1 stores a random word over one of the instance's `fields`.
    fn maybe_mutate(c: &mut Cpu, r: &mut Rng, fields: &[u32]) {
        if r.next_u32() % 2 == 0 {
            let (at, field, v) = (r.next_u32() % 2, pick(r, fields), r.next_u32());
            put32(c, MUT_AT, at);
            put32(c, MUT_ADDR, INST + field);
            put32(c, MUT_VAL, v);
        }
    }

    /// A kind by its digit: the three back ends, one below them and one above them.
    fn kind(r: &mut Rng, digit: u32) -> u32 {
        match digit % 5 {
            0 => KIND_VOICE,
            1 => KIND_MIDI,
            2 => KIND_STREAM,
            3 => pick(r, &[0, 0xffff_ffff, 0x8000_0001, 0x8000_0003]),
            _ => pick(r, &[4, 5, 0x100, 0x0001_0002, 0x7fff_ffff]),
        }
    }

    /// The status query runs as Rust on the typed side: its call is not compared, the calls it
    /// makes are.
    fn map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == GET_REQUEST_STATUS {
            return fakes::Map::Drop(0);
        }
        fakes::kernel_map(c, call)
    }

    /// Records `v0` (whole), `pc` and `sp` in `RESULT` and the outcome in `OUTCOMES`.
    fn record(c: &mut Cpu) {
        let (v0, pc, sp) = (c.g[V0][0], c.pc, c.g[SP][0]);
        c.bus.write64(RESULT, v0);
        put32(c, RESULT + 8, pc);
        c.bus.write64(RESULT + 0x10, sp);
        let calls = callees(c);
        OUTCOMES.with(|o| o.borrow_mut().insert((calls, v0)));
    }

    macro_rules! sides {
        ($old:ident = $generated:ident, $typed:ident = $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ssx3_ee::s08::$generated(c);
                record(c);
            }
            fn $typed(c: &mut Cpu) {
                $adapter(c);
                record(c);
            }
        };
    }

    sides!(old_is_done = f_002aba40__generated, new_is_done = a_is_done);
    sides!(
        old_poll_free = f_002abb80__generated,
        new_poll_free = a_poll_free
    );
    sides!(
        old_calc = f_002abc18__generated,
        new_calc = a_calc_falloff_volume
    );
    sides!(
        old_get = f_002abc80__generated,
        new_get = a_get_falloff_volume
    );
    sides!(old_set_pan = f_002abd90__generated, new_set_pan = a_set_pan);
    sides!(
        old_set_pitch = f_002abe78__generated,
        new_set_pitch = a_set_pitch
    );
    sides!(
        old_set_volume = f_002abf60__generated,
        new_set_volume = a_set_volume
    );

    /// Both sides agree over the seeds, and every listed exit (the callees in order, and `v0`
    /// where the exit fixes it) was taken by some seed.
    fn run(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &Fix,
        exits: &[(&[u32], Option<u64>)],
    ) {
        OUTCOMES.with(|o| o.borrow_mut().clear());
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| setup(c, seed, entry, fix),
            map,
            &[],
        );
        let seen = OUTCOMES.with(|o| o.take());
        // A replay has no old side: the exits were checked when the outcomes were recorded.
        let exits = if crate::difftest::vectors::replay() {
            &[][..]
        } else {
            exits
        };
        for (calls, v0) in exits {
            assert!(
                seen.iter()
                    .any(|(s, v)| s == calls && v0.is_none_or(|want| want == *v)),
                "no seed took the exit with calls {calls:x?} and v0 {v0:x?}"
            );
        }
    }

    /// Forced unwinds: on each seed, every call the run makes unwinds in turn. Both bodies must
    /// stop there: no later call, nothing stored after it (the fixture range is the snapshot the
    /// unwinding fake took), `pc` the unwind address, `v0` the fake's, and the same fixture range
    /// and `sp` on both sides. Inside the generated status query the old `sp` is lower by that
    /// function's own frame, which the installed one does not open. Every call of every path in
    /// `paths` must have unwound on some seed.
    fn unwinds(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &Fix,
        seeds: u32,
        paths: &[&[u32]],
    ) {
        let mut unwound: BTreeSet<Vec<u32>> = BTreeSet::new();
        for seed in 0..seeds {
            for n in 0..MAX_CALLS {
                let mut ends = Vec::new();
                let mut typed_only = false;
                for (side, f) in [("old", old), ("typed", typed)] {
                    let mut c = crate::difftest::fresh();
                    setup(&mut c, seed, entry, fix);
                    use crate::difftest::vectors;
                    let record = c.bus.read32(INSTALLED_STATUS) == 2;
                    if record && side == "old" && vectors::replay() {
                        typed_only = true;
                        continue;
                    }
                    put32(&mut c, UNWIND_AT, n);
                    f(&mut c);
                    let made = c.bus.read32(FAKE_N);
                    if made <= n {
                        continue;
                    }
                    let at = format!("{side} seed {seed} unwind at call {n}");
                    assert_eq!(made, n + 1, "{at}: calls after the unwind");
                    assert_eq!(c.pc, 0xdead_0000 | n << 4, "{at}: pc");
                    let then = AT_UNWIND.with(|a| a.take());
                    let now = snapshot(&mut c);
                    assert!(then == now, "{at}: stored after it");
                    let calls = callees(&mut c);
                    let mut sp = c.g[SP][0];
                    if side == "old"
                        && c.bus.read32(INSTALLED_STATUS) == 2
                        && STATUS_CALLS.contains(calls.last().unwrap())
                    {
                        sp += GET_REQUEST_STATUS_FRAME;
                    }
                    if record && side == "typed" {
                        let mut d = vectors::Digest::default();
                        d.u64(sp);
                        d.u64(c.g[V0][0]);
                        for &w in &now {
                            d.u64(w.into());
                        }
                        vectors::check_outcome(seed * MAX_CALLS + n, &d);
                    }
                    unwound.insert(calls);
                    ends.push((now, sp, c.g[V0][0]));
                }
                match &ends[..] {
                    [] => break,
                    [_] if typed_only => {}
                    [a, b] => {
                        assert!(a.0 == b.0, "seed {seed} unwind at call {n}: memory differs");
                        assert_eq!(a.1, b.1, "seed {seed} unwind at call {n}: sp");
                        assert_eq!(a.2, b.2, "seed {seed} unwind at call {n}: v0");
                    }
                    _ => panic!("seed {seed} call {n}: one side only unwound"),
                }
            }
        }
        for path in paths {
            for n in 1..=path.len() {
                assert!(
                    unwound.contains(&path[..n]),
                    "no unwind at call {} of {path:x?}",
                    n - 1
                );
            }
        }
    }

    /// The comparison and the unwinds again with callees that all leave `v0` alone: the caller,
    /// or whoever sees the unwind, then finds what the function put there.
    fn keeps_v0(
        entry: u32,
        [old, typed]: [fn(&mut Cpu); 2],
        [old_kept, typed_kept]: [fn(&mut Cpu); 2],
        fix: &'static Fix,
        paths: &[&[u32]],
    ) {
        let keep = move |c: &mut Cpu, r: &mut Rng, seed: u32| {
            fix(c, r, seed);
            put32(c, KEEP_V0, 1);
        };
        run(entry, old_kept, typed_kept, &keep, &[]);
        unwinds(entry, old, typed, &keep, 160, paths);
    }

    // --- IsDone. ------------------------------------------------------------------------------

    const VOICE_DONE: &[u32] = &[SND_LOCK, SND_IS_HANDLE_DONE, SND_UNLOCK];
    const MIDI_STATUS: &[u32] = &[SND_LOCK, SNDMIDI_GET_STATUS, SND_UNLOCK];
    const REQUEST_BAD: &[u32] = &[SND_LOCK, SND_UNLOCK];
    const REQUEST_NO_STREAM: &[u32] = &[SND_LOCK, GET_STREAM, SND_UNLOCK];
    const REQUEST_FOUND: &[u32] = &[SND_LOCK, GET_STREAM, FIND_REQUEST, SND_UNLOCK];
    const REQUEST_ACTIVE: &[u32] = &[
        SND_LOCK,
        GET_STREAM,
        FIND_REQUEST,
        UMUL,
        UDIV,
        UMUL,
        UDIV,
        SND_UNLOCK,
    ];

    /// Seed % 4: the kind; seed / 4 % 9: the driver's answer. Voice and MIDI answers include ones
    /// that differ from 0 or 2 only in the upper word, and a positive one with bit 31 set. For
    /// a stream: a negative handle, no stream, an unknown request, an inactive one, the stream's
    /// current one, a queued one. A callee may change the handle (read after the lock) or the
    /// kind (not read again).
    fn is_done_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let answer = seed / 4 % 9;
        let k = match seed % 4 {
            0 => KIND_VOICE,
            1 => KIND_MIDI,
            2 => KIND_STREAM,
            _ => kind(r, 3 + seed / 4 % 2),
        };
        put32(c, INST + INST_KIND, k);
        maybe_mutate(c, r, &[INST_HANDLE, INST_KIND]);
        let upper = u64::from(r.next_u32() | 1) << 32;
        match k {
            KIND_VOICE => {
                let v = [0, 1, u64::MAX, 1 << 32, 1 << 63, 0, 0x100, upper, 0][answer as usize];
                c.bus.write64(ANSWERS + 8, v);
            }
            KIND_MIDI => {
                let v = [
                    2,
                    1,
                    3,
                    0,
                    u64::MAX,
                    -8i64 as u64,
                    0x8000_0000,
                    1 << 32 | 2,
                    1 << 63 | 2,
                ][answer as usize];
                c.bus.write64(ANSWERS + 8, v);
            }
            KIND_STREAM => {
                let handle = r.next_u32();
                let handle = if answer == 0 {
                    handle | 0x8000_0000
                } else {
                    handle & 0x7fff_ffff
                };
                put32(c, INST + INST_HANDLE, handle);
                let stream = if answer == 1 { 0 } else { STREAM };
                let request = if answer == 2 { 0 } else { REQUEST };
                c.bus.write64(ANSWERS + 8, sx(stream));
                c.bus.write64(ANSWERS + 0x10, sx(request));
                for at in (0..0x200).step_by(4) {
                    let v = r.next_u32();
                    put32(c, STREAM + at, v);
                }
                for at in (0..0x40).step_by(4) {
                    let v = r.next_u32();
                    put32(c, REQUEST + at, v);
                }
                // The request's active byte, and the stream's current request.
                let active = if answer == 3 { 0 } else { 1 + answer };
                c.bus.write8(REQUEST + 0x24, active as u8);
                let current = if answer % 2 == 0 {
                    REQUEST
                } else {
                    OTHER_REQUEST
                };
                put32(c, STREAM + 0x11c, current);
            }
            _ => {}
        }
    }

    /// Branches: the three kinds and the kinds below and above them; voice answer zero and
    /// nonzero; MIDI status equal to 2, negative, neither; stream request with a negative handle,
    /// without a stream, unknown (done), inactive, current and queued (not done).
    #[test]
    fn is_done_matches() {
        run(
            0x002a_ba40,
            old_is_done,
            new_is_done,
            &is_done_fix,
            &[
                (&[], Some(1)),
                (VOICE_DONE, Some(0)),
                (VOICE_DONE, Some(1)),
                (MIDI_STATUS, Some(0)),
                (MIDI_STATUS, Some(1)),
                (REQUEST_BAD, Some(1)),
                (REQUEST_NO_STREAM, Some(1)),
                (REQUEST_FOUND, Some(0)),
                (REQUEST_FOUND, Some(1)),
                (REQUEST_ACTIVE, Some(0)),
            ],
        );
    }

    #[test]
    fn is_done_unwinds() {
        arm_status_query();
        unwinds(
            0x002a_ba40,
            ssx3_ee::s08::f_002aba40__generated,
            a_is_done,
            &|c, r, seed| {
                is_done_fix(c, r, seed);
                put32(c, INSTALLED_STATUS, 2);
            },
            72,
            &[
                VOICE_DONE,
                MIDI_STATUS,
                REQUEST_BAD,
                REQUEST_NO_STREAM,
                REQUEST_FOUND,
                REQUEST_ACTIVE,
            ],
        );
    }

    /// The same unwinds with the status query that is installed in the game below the old body:
    /// now the two sides agree on the raw `sp` at every call.
    #[test]
    fn is_done_unwinds_like_the_installed_pair() {
        arm_status_query();
        unwinds(
            0x002a_ba40,
            ssx3_ee::s08::f_002aba40__generated,
            a_is_done,
            &|c, r, seed| {
                is_done_fix(c, r, seed);
                put32(c, INSTALLED_STATUS, 1);
            },
            72,
            &[
                REQUEST_BAD,
                REQUEST_NO_STREAM,
                REQUEST_FOUND,
                REQUEST_ACTIVE,
            ],
        );
    }

    // --- PollFree. ----------------------------------------------------------------------------

    /// Seed % 3: a free instance, one not marked to close, one marked; seed / 3 % 4: `IsDone`'s
    /// answer, once nonzero only in the upper word. The nonzero words include ones whose low
    /// byte or half is zero.
    fn poll_free_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let nonzero = [1, 2, 3, 0x100, 0x0001_0000, 0x8000_0000, 0xffff_ffff];
        let kind = if seed % 3 == 0 { 0 } else { pick(r, &nonzero) };
        let close = match seed % 3 {
            0 => pick(r, &[0, 1]),
            1 => 0,
            _ => pick(r, &nonzero),
        };
        put32(c, INST + INST_KIND, kind);
        put32(c, INST + INST_CLOSE_ON_END, close);
        let done = [0, 1, 1 << 32, u64::from(r.next_u32() | 1)][(seed / 3 % 4) as usize];
        c.bus.write64(ANSWERS, done);
        maybe_mutate(c, r, &[INST_KIND, INST_CLOSE_ON_END]);
    }

    /// Branches: free already; not marked to close; still playing; ended and reset.
    #[test]
    fn poll_free_matches() {
        run(
            0x002a_bb80,
            old_poll_free,
            new_poll_free,
            &poll_free_fix,
            &[
                (&[], Some(1)),
                (&[], Some(0)),
                (&[INSTANCE_IS_DONE], Some(0)),
                (&[INSTANCE_IS_DONE, INSTANCE_RESET], Some(1)),
            ],
        );
    }

    #[test]
    fn poll_free_unwinds() {
        unwinds(
            0x002a_bb80,
            ssx3_ee::s08::f_002abb80__generated,
            a_poll_free,
            &poll_free_fix,
            24,
            &[&[INSTANCE_IS_DONE, INSTANCE_RESET]],
        );
    }

    // --- The falloff. -------------------------------------------------------------------------

    /// Seed % 6: the distance (below, at and just around 0.5, further out, edge values);
    /// seed / 6 % 6: the radius (exactly the distance less 0.5 and its neighbours, not positive,
    /// far out, edge values). Volumes with random upper words, negative ones and ones that
    /// saturate the conversion.
    fn calc_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let distance = match seed % 6 {
            0 => pick(r, &[0, 0x8000_0000, 0xc000_0000, 0x3e80_0000]),
            1 => 0x3f00_0000,
            2 => pick(r, &[0x3eff_ffff, 0x3f00_0001]),
            3 | 4 => r.f32(100.0) & 0x7fff_ffff,
            _ => r.edge_f32(),
        };
        let from_edge = (FpuF32(distance) - FULL_VOLUME_DISTANCE).0;
        let radius = match seed / 6 % 6 {
            0 => from_edge,
            1 => from_edge.wrapping_add(1),
            2 => from_edge.wrapping_sub(1),
            3 => pick(r, &[0, 0x8000_0000, 0xbf80_0000, 0x0000_0001]),
            4 => 0x42c8_0000 + r.next_u32() % 0x0100_0000,
            _ => r.edge_f32(),
        };
        c.f[12] = distance;
        c.f[13] = radius;
        let volume = match r.next_u32() % 4 {
            0 => 0x7f,
            1 => r.next_u32() % 0x80,
            2 => (r.next_u32() % 0x80).wrapping_neg(),
            _ => r.next_u32(),
        };
        c.g[A0][0] = u64::from(r.next_u32()) << 32 | u64::from(volume);
    }

    /// Branches: nearer than 0.5 or not; at or beyond the radius (0) or inside it. The old
    /// body's second test (a radius that is not positive, above a distance that is not negative)
    /// cannot fail. The full volume comes back at 0.5 and nearer.
    #[test]
    fn calc_falloff_volume_matches() {
        run(
            0x002a_bc18,
            old_calc,
            new_calc,
            &calc_fix,
            &[(&[], Some(0)), (&[], Some(0x7f))],
        );
    }

    /// `a0` and the upper word of `a1` are random; every register the calculation reads, and its
    /// whole answer, is journalled or compared.
    fn get_fix(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        c.g[A0][0] = rand64(r);
        c.g[A1][0] = rand64(r);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    #[test]
    fn get_falloff_volume_matches() {
        run(
            0x002a_bc80,
            old_get,
            new_get,
            &get_fix,
            &[(&[CALC_FALLOFF_VOLUME], None)],
        );
    }

    #[test]
    fn get_falloff_volume_unwinds() {
        unwinds(
            0x002a_bc80,
            ssx3_ee::s08::f_002abc80__generated,
            a_get_falloff_volume,
            &get_fix,
            4,
            &[&[CALC_FALLOFF_VOLUME]],
        );
    }

    /// Called as a Rust function the two floats are values: they reach `f12` and `f13`, whatever
    /// the registers hold before.
    #[test]
    fn get_falloff_volume_passes_its_own_floats() {
        let mut c = crate::difftest::fresh();
        setup(&mut c, 0, 0x002a_bc80, &get_fix);
        c.f[12] = 0x4120_0000;
        c.f[13] = 0x4130_0000;
        let (distance, radius) = (FpuF32(0x3fc0_0000), FpuF32(0x4080_0000));
        let r = bank_monitor_instance_get_falloff_volume(&mut c, 0x7f, distance, radius);
        assert!(r.is_ok());
        assert_eq!(c.bus.read64(JOURNAL + 8), 0x7f);
        assert_eq!(c.bus.read32(JOURNAL + 0x28), distance.0);
        assert_eq!(c.bus.read32(JOURNAL + 0x2c), radius.0);
    }

    // --- SetPan. ------------------------------------------------------------------------------

    const VOICE_PAN: &[u32] = &[SND_LOCK, SND_SET_PAN, SND_UNLOCK];
    const MIDI_PAN: &[u32] = &[SND_LOCK, SNDMIDI_SET_PAN, SND_UNLOCK];
    const STREAM_PAN: &[u32] = &[STREAM_BUFFER_SET_PAN];

    /// Seed % 5: the kind; seed / 5 % 8: how far the pan moved: one below, at and one above the
    /// step each way, not at all, or anywhere. Random upper words in pan and spread.
    fn set_pan_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let k = kind(r, seed);
        put32(c, INST + INST_KIND, k);
        let last = pick(r, &[0, 0x7fff_ff00, 0x8000_0010, 0xffff_fff0, 0xffff]);
        put32(c, INST + INST_LAST_PAN, last);
        let moved = match seed / 5 % 8 {
            0 => 0x1fe,
            1 => 0x1ff,
            2 => 0x200,
            3 => -0x1fei32 as u32,
            4 => -0x1ffi32 as u32,
            5 => -0x200i32 as u32,
            6 => 0,
            _ => r.next_u32(),
        };
        let pan = last.wrapping_add(moved);
        c.g[A1][0] = if r.next_u32() % 2 == 0 {
            sx(pan)
        } else {
            u64::from(r.next_u32()) << 32 | u64::from(pan)
        };
        c.g[A2][0] = rand64(r);
        maybe_mutate(c, r, &[INST_HANDLE, INST_KIND, INST_LAST_PAN]);
    }

    /// Branches: moved by at most 0x1ff either way (for every kind); voice; MIDI; stream; a kind
    /// below 3 and one above it.
    #[test]
    fn set_pan_matches() {
        run(
            0x002a_bd90,
            old_set_pan,
            new_set_pan,
            &set_pan_fix,
            &[
                (&[], Some(1)),
                (&[], Some(3)),
                (VOICE_PAN, None),
                (MIDI_PAN, None),
                (STREAM_PAN, None),
            ],
        );
    }

    #[test]
    fn set_pan_unwinds() {
        unwinds(
            0x002a_bd90,
            ssx3_ee::s08::f_002abd90__generated,
            a_set_pan,
            &set_pan_fix,
            40,
            &[VOICE_PAN, MIDI_PAN, STREAM_PAN],
        );
        keeps_v0(
            0x002a_bd90,
            [ssx3_ee::s08::f_002abd90__generated, a_set_pan],
            [old_set_pan, new_set_pan],
            &set_pan_fix,
            &[VOICE_PAN, MIDI_PAN, STREAM_PAN],
        );
    }

    // --- SetPitch. ----------------------------------------------------------------------------

    const VOICE_PITCH: &[u32] = &[SND_LOCK, SND_SET_PITCH, SND_UNLOCK];
    const MIDI_PITCH: &[u32] = &[SND_LOCK, SNDMIDI_SET_PITCH, SND_UNLOCK];
    const STREAM_PITCH: &[u32] = &[STREAM_BUFFER_SET_PITCH];

    /// Seed % 5: the kind; seed / 5 % 8: how far the limited pitch is from the last one, as for
    /// the pan. Pitches at and around both limits, and ones whose upper word alone puts them
    /// outside.
    fn set_pitch_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let k = kind(r, seed);
        put32(c, INST + INST_KIND, k);
        let inside = u64::from(r.next_u32() % 0x4000);
        let pitch = pick(
            r,
            &[
                u64::MAX,
                0,
                1,
                0x3ffe,
                0x3fff,
                0x4000,
                inside,
                inside,
                1 << 32 | inside,
                1 << 63 | inside,
                0x8000_0000,
                sx(0x8000_0000),
            ],
        );
        c.g[A1][0] = pitch;
        let limited = (pitch as i64).clamp(0, 0x3fff) as u32;
        let moved = match seed / 5 % 8 {
            0 => 0xfe,
            1 => 0xff,
            2 => 0x100,
            3 => -0xfei32 as u32,
            4 => -0xffi32 as u32,
            5 => -0x100i32 as u32,
            6 => 0,
            _ => r.next_u32(),
        };
        put32(c, INST + INST_LAST_PITCH, limited.wrapping_sub(moved));
        maybe_mutate(c, r, &[INST_HANDLE, INST_KIND, INST_LAST_PITCH]);
    }

    /// Branches: above, inside and below the limits; moved by at most 0xff either way; voice;
    /// MIDI; stream; a kind below 3 and one above it.
    #[test]
    fn set_pitch_matches() {
        run(
            0x002a_be78,
            old_set_pitch,
            new_set_pitch,
            &set_pitch_fix,
            &[
                (&[], Some(1)),
                (&[], Some(3)),
                (VOICE_PITCH, None),
                (MIDI_PITCH, None),
                (STREAM_PITCH, None),
            ],
        );
    }

    #[test]
    fn set_pitch_unwinds() {
        unwinds(
            0x002a_be78,
            ssx3_ee::s08::f_002abe78__generated,
            a_set_pitch,
            &set_pitch_fix,
            40,
            &[VOICE_PITCH, MIDI_PITCH, STREAM_PITCH],
        );
        keeps_v0(
            0x002a_be78,
            [ssx3_ee::s08::f_002abe78__generated, a_set_pitch],
            [old_set_pitch, new_set_pitch],
            &set_pitch_fix,
            &[VOICE_PITCH, MIDI_PITCH, STREAM_PITCH],
        );
    }

    // --- SetVolume. ---------------------------------------------------------------------------

    const VOICE_VOLUME: &[u32] = &[SND_LOCK, SND_SET_VOLUME, SND_UNLOCK];
    const VOICE_STOP: &[u32] = &[SND_LOCK, SND_STOP, SND_UNLOCK];
    const MIDI_VOLUME: &[u32] = &[SND_LOCK, SNDMIDI_SET_VOLUME, SND_UNLOCK];
    const MIDI_STOP: &[u32] = &[SND_LOCK, SNDMIDI_STOP, SND_UNLOCK];
    const STREAM_VOLUME: &[u32] = &[STREAM_BUFFER_SET_BASE_VOLUME];
    const STREAM_STOP: &[u32] = &[STREAM_BUFFER_STOP];

    /// Seed % 5: the kind; seed / 5 % 4: the volume (-1; -1 in the low word only; at and around
    /// the limits; anywhere); seed / 20 % 4: the last volume (none yet; within 4 of the new
    /// level; one more than that; anywhere). Gains of both signs, both zeros, a negative
    /// denormal (which compares equal to zero) and edge values.
    fn set_volume_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let k = kind(r, seed);
        put32(c, INST + INST_KIND, k);
        let volume = match seed / 5 % 4 {
            0 => u64::MAX,
            1 => pick(
                r,
                &[0xffff_ffff, 0x7fff_ffff_ffff_ffff, 1 << 63 | 0xffff_ffff],
            ),
            2 => pick(
                r,
                &[
                    0,
                    1,
                    0x7e,
                    0x7f,
                    0x80,
                    0x81,
                    -2i64 as u64,
                    1 << 32,
                    1 << 63 | 0x40,
                ],
            ),
            _ => pick(r, &[0x20, 0x40, 0x64, 0x100, 0x7fff_ffff]) + u64::from(r.next_u32() % 0x20),
        };
        c.g[A1][0] = volume;
        let edge = r.edge_f32();
        let gain = pick(
            r,
            &[
                0x3f80_0000,
                0x3f00_0000,
                0x3f4c_cccd,
                0x4000_0000,
                0,
                0x8000_0000,
                0x8000_0001,
                0xbf80_0000,
                0xbf80_0000,
                0xbf80_0000,
                edge,
            ],
        );
        put32(c, INST + INST_GAIN, gain);
        let gain = FpuF32(gain);
        let scaled = if FpuF32::ZERO.le(gain) {
            i64::from((gain * FpuF32::from_i32(volume as i32)).to_i32())
        } else {
            volume as i64
        };
        let level = scaled.clamp(0, 0x7f) as i32;
        let last = match seed / 20 % 4 {
            0 => pick(r, &[-1, -2, -5, i32::MIN]),
            1 => level + pick(r, &[-4, -3, 0, 3, 4]),
            2 => level + pick(r, &[-5, 5]),
            _ => (r.next_u32() % 0x80) as i32,
        };
        put32(c, INST + INST_LAST_VOLUME, last as u32);
        maybe_mutate(c, r, &[INST_HANDLE, INST_KIND, INST_GAIN, INST_LAST_VOLUME]);
    }

    /// Branches: the kinds; gain applied or not; above, inside and below the limits; no volume
    /// yet, moved by at most 4 either way, moved further; stop or set for each back end. The
    /// stream's volume exit leaves 0 or 1.
    #[test]
    fn set_volume_matches() {
        run(
            0x002a_bf60,
            old_set_volume,
            new_set_volume,
            &set_volume_fix,
            &[
                (&[], Some(1)),
                (&[], Some(3)),
                (VOICE_VOLUME, None),
                (VOICE_STOP, None),
                (MIDI_VOLUME, None),
                (MIDI_STOP, None),
                (STREAM_VOLUME, Some(0)),
                (STREAM_VOLUME, Some(1)),
                (STREAM_STOP, None),
            ],
        );
    }

    #[test]
    fn set_volume_unwinds() {
        unwinds(
            0x002a_bf60,
            ssx3_ee::s08::f_002abf60__generated,
            a_set_volume,
            &set_volume_fix,
            80,
            &[
                VOICE_VOLUME,
                VOICE_STOP,
                MIDI_VOLUME,
                MIDI_STOP,
                STREAM_VOLUME,
                STREAM_STOP,
            ],
        );
        keeps_v0(
            0x002a_bf60,
            [ssx3_ee::s08::f_002abf60__generated, a_set_volume],
            [old_set_volume, new_set_volume],
            &set_volume_fix,
            &[
                VOICE_VOLUME,
                VOICE_STOP,
                MIDI_VOLUME,
                MIDI_STOP,
                STREAM_VOLUME,
                STREAM_STOP,
            ],
        );
    }

    /// A stop counts as volume 0: a last volume of 0..4 keeps the sound playing (no call, nothing
    /// stored), 5 and up or none yet stops it, on both sides and for each back end.
    #[test]
    fn a_stop_close_to_silence_is_ignored() {
        for (kind, path) in [
            (KIND_VOICE, VOICE_STOP),
            (KIND_MIDI, MIDI_STOP),
            (KIND_STREAM, STREAM_STOP),
        ] {
            for last in [-5, -1, 0, 1, 4, 5, 6, 0x7f] {
                for gain in [0x3f80_0000, 0xbf80_0000] {
                    let fix = move |c: &mut Cpu, _: &mut Rng, _: u32| {
                        put32(c, INST + INST_KIND, kind);
                        put32(c, INST + INST_GAIN, gain);
                        put32(c, INST + INST_LAST_VOLUME, last as u32);
                        c.g[A1][0] = u64::MAX;
                    };
                    for (side, f) in [
                        ("old", old_set_volume as fn(&mut Cpu)),
                        ("typed", new_set_volume as fn(&mut Cpu)),
                    ] {
                        let mut c = crate::difftest::fresh();
                        setup(&mut c, 0, 0x002a_bf60, &fix);
                        f(&mut c);
                        let at = format!("{side} kind {kind} last {last} gain {gain:x}");
                        let ignored = (0..=4).contains(&last);
                        let (calls, stored): (&[u32], i32) =
                            if ignored { (&[], last) } else { (path, 0) };
                        assert_eq!(callees(&mut c), calls, "{at}: calls");
                        c.flush_objects();
                        assert_eq!(
                            c.bus.read32(INST + INST_LAST_VOLUME) as i32,
                            stored,
                            "{at}: last volume"
                        );
                    }
                }
            }
        }
    }
}

/// `BankMonitorInstance_Update3D`, on the harness for functions that get their records by value.
#[cfg(test)]
mod update_3d_tests {
    use super::*;
    use crate::difftest::{GAME_GP, Rng, fill};
    use crate::driver_fakes::{
        self, LOCK, OBJECT, OTHER, Returns, Row, Script, UNLOCK, pick, rand64,
    };

    const POSITION: u32 = OBJECT + 0x200;
    const GAIN: u32 = OBJECT + 0x210;
    /// A live audio system, for the gains handed out by address (`SsxAudio`, 0x7780 bytes), and
    /// its characters' volumes. Past the span the snapshot compares (the listener's flag is at
    /// `OTHER + 0x62b0`, and nothing writes the audio system but the scripted stores, the same on
    /// both sides).
    const AUDIO: u32 = driver_fakes::BASE + 0x1_0000;
    const AUDIO_SIZE: u32 = 0x7780;
    const CHARACTER_VOLUMES: u32 = 0x636c;
    const MONITOR: u32 = OTHER;
    const VTABLE: u32 = OTHER + 0x1000;
    const APP: u32 = OTHER + 0x1100;
    const MODULE: u32 = OTHER + 0x1200;
    const PLAYERS: u32 = OTHER + 0x1300;
    const PLAYER: u32 = OTHER + 0x1400;
    /// The listener's flag for 3D pan, from the object the method gets.
    const PAN_ENABLED: u32 = 0x62b0;
    /// The azimuth and elevation in the stack record that the game lends the listener.
    const STACK_PAN: u32 = crate::difftest::SP - 0x90 + 0x18;

    fn f32_in(r: &mut Rng, of: &[f32]) -> u32 {
        let random = r.f32(200.0);
        let n = r.next_u32() as usize % (of.len() + 2);
        of.get(n).map_or(random, |v| v.to_bits())
    }

    /// The listener, whose answer `ssxaudio` tests: here it only has to differ by seed, with
    /// distances from 0 up.
    fn listener(c: &mut Cpu, r: &mut Rng, s: &mut Script) {
        fill(c, r, APP, 0xc0);
        fill(c, r, PLAYER, 0x40);
        c.bus.write32(APP + 0x84, MODULE);
        c.bus.write32(MODULE + 0x84, PLAYERS);
        for (n, row) in (0..).zip([
            [1.0f32, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0; 3],
        ]) {
            for (lane, v) in (0..).zip(row) {
                c.bus
                    .write32(PLAYER + 0x40 + 0x10 * n + 4 * lane, v.to_bits());
            }
        }
        for player in 0..4 {
            c.bus.write32(PLAYERS + 4 + 4 * player, PLAYER);
        }
        for off in (0x4630..=0x4658).step_by(4) {
            let v = r.f32(4.0);
            c.bus.write32(GAME_GP - off, v);
        }
        for lane in 0..3 {
            let v = f32_in(r, &[0.0, 1.0, -30.0]);
            c.bus.write32(POSITION + 4 * lane, v);
        }
        s.always(driver_fakes::GET_APP, sx(APP));
        s.always(driver_fakes::GET_GAME_MODULE, sx(MODULE));
        s.float(driver_fakes::MATH_ATAN, f32_in(r, &[0.0]));
    }

    fn update_3d_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        fill(c, r, OBJECT, 0x40);
        let kind = [1, 3, 2, 3, 1, 3, 1, 4][seed as usize % 8];
        let kind = if seed % 41 == 40 { 0 } else { kind };
        c.bus.write32(OBJECT + INST_KIND, kind);
        let handle =
            driver_fakes::driver_stream(c, r, s, None, seed / 8 % driver_fakes::REQUEST_SHAPES);
        c.bus.write32(OBJECT + INST_HANDLE, handle);
        listener(c, r, s);

        let flag = |r: &mut Rng, one_in: u32| u32::from(r.next_u32() % one_in == 0);
        let is_placed = flag(r, 6) == 0;
        c.bus
            .write32(OBJECT + INST_POSITION, if is_placed { POSITION } else { 0 });
        let three_d = 1 - flag(r, 6);
        c.bus
            .write32(MONITOR + MONITOR_3D, three_d << (r.next_u32() % 32));
        let on = flag(r, 2);
        c.bus
            .write32(MONITOR + MONITOR_DOPPLER, on << (r.next_u32() % 32));
        c.bus.write32(MONITOR + MONITOR_LISTENER, VTABLE);
        let offset = pick(r, &[0, 4, 0xffc0]);
        c.bus.write16(VTABLE + SLOT_COMPUTE_3D_PAN, offset);
        c.bus
            .write32(VTABLE + SLOT_COMPUTE_3D_PAN + 4, COMPUTE_3D_PAN);
        let this = MONITOR.wrapping_add_signed(i32::from(offset as u16 as i16));
        let pan_enabled = 1 - flag(r, 4);
        c.bus.write32(this + PAN_ENABLED, pan_enabled);

        let random = r.next_u32();
        let volume = pick(
            r,
            &[
                0,
                1,
                0x7f,
                0x80,
                u32::MAX,
                random,
                random % 0x80,
                random % 0x80,
            ],
        );
        c.bus.write32(OBJECT + INST_VOLUME, volume);
        let last = f32_in(r, &[-1.0, 0.0, -2.0]);
        c.bus.write32(OBJECT + INST_DISTANCE, last);
        let radius = f32_in(r, &[0.0, -0.0, 30.0]);
        c.bus.write32(OBJECT + INST_RADIUS, radius);
        let fixed = flag(r, 4);
        c.bus.write32(OBJECT + INST_FIXED_VOLUME, fixed);
        let scale = pick(r, &[0x7f, 0x7f, 0, 1, u32::MAX, 0x40, random]);
        c.bus.write32(OBJECT + INST_VOLUME_SCALE, scale);
        c.bus.write32(OBJECT + 0x84, r.next_u32() % 4);
        c.bus.write32(OBJECT + 0xa0, flag(r, 4));
        let has_gain = flag(r, 2);
        // About half of the seeds: the gain is in a live audio system, a volume record's
        // `appliedVolume` or a character's volume (adopted at the end, after every raw write).
        let typed_audio = seed.wrapping_mul(0x9e37_79b9) >> 31 == 1;
        let gain_at = match (typed_audio, seed / 2 % 2) {
            (false, _) => GAIN,
            (true, 0) => AUDIO + SOUND_VOLUMES + 0x10 * (seed / 4 % 11) + APPLIED_VOLUME,
            (true, _) => AUDIO + CHARACTER_VOLUMES + 4 * (seed / 4 % 10),
        };
        if typed_audio {
            c.bus.write32(GAME_GP + GP_SSX_AUDIO as u32, AUDIO);
        }
        c.bus.write32(OBJECT + INST_GAIN_PTR, has_gain * gain_at);
        let gain = f32_in(r, &[0.0, 1.0, 0.5, -1.0, 1.0e30]);
        c.bus.write32(gain_at, gain);
        let fading = flag(r, 3) * random;
        c.bus.write32(OBJECT + INST_FADING, fading);

        let whole = rand64(r);
        let falloff = pick(
            r,
            &[
                0,
                1,
                0x7f,
                0x80,
                u64::MAX,
                1 << 32,
                0x0200_0000,
                whole,
                0x40,
                0x23,
            ],
        );
        s.answers(GET_FALLOFF_VOLUME, &[falloff]);
        let range = pick(r, &[0, 0, 1, 1, 1, 1 << 32, whole]);
        s.answers(INSTANCE_UPDATE_RANGE, &[range]);
        let done = pick(r, &[0, 1, 1 << 32, whole]);
        // Otherwise what the harness answers, which may be to leave `v0` alone.
        if seed % 4 != 0 {
            s.answers(INSTANCE_IS_DONE, &[done]);
        }
        s.float(CALC_DOPPLER_PITCH, f32_in(r, &[0.0, 1.0, 1.5, 1.0e30]));

        // A callee storing into the instance changes the typed instance when one is live.
        s.on_store(|c, addr, value| {
            if (AUDIO..AUDIO + AUDIO_SIZE).contains(&addr) {
                // A gain of the audio system: the typed system when one is live.
                crate::difftest::store32(c, addr, value);
                return;
            }
            if (OBJECT..OBJECT + 0xc0).contains(&addr) {
                if let Some(obj) = c.live_object::<BankMonitorInstance>(OBJECT) {
                    match addr - OBJECT {
                        0x00 => obj.kind = value,
                        0x04 => obj.handle = value,
                        0x08 => obj.playing = value,
                        0x0c => obj.bank = value,
                        0x10 => (),
                        0x54 => obj.fading = value,
                        0x58 => obj.locked = value,
                        0x5c => obj.distance = value,
                        0x60 => obj.gain_ptr = value,
                        0x64 => obj.volume = value,
                        0x68 => obj.position = value,
                        0x80 => obj.owner = value,
                        0x84 => obj.player = value,
                        0x88 => obj.radius = value,
                        0x8c => obj.range = value,
                        0x90 => obj.gain = value,
                        0x94 => obj.fixed_volume = value,
                        0x98 => obj.volume_scale = value,
                        0x9c => obj.close_on_end = value,
                        0xa0 => obj.word_a0 = value,
                        0xa4 => obj.word_a4 = value,
                        0xb0 => obj.sent_pitch = value,
                        0xb4 => obj.sent_volume = value,
                        0xb8 => obj.sent_pan = value,
                        _ => c.bus.write32(addr, value),
                    }
                    return;
                }
            }
            // The generated side has no live instance, and the monitor and the gain are not
            // typed: the store lands in RAM.
            c.bus.write32(addr, value);
        });
        if r.next_u32() % 4 == 0 {
            // No game module: the listener writes no pan, and the game sends what the record holds.
            c.bus.write32(APP + 0x84, 0);
            c.bus.write32(STACK_PAN, 0);
        } else if r.next_u32() % 2 == 0 {
            let at = pick(
                r,
                &[
                    OBJECT + INST_HANDLE,
                    OBJECT + INST_VOLUME,
                    OBJECT + INST_DISTANCE,
                    OBJECT + INST_RADIUS,
                    OBJECT + INST_FIXED_VOLUME,
                    OBJECT + INST_VOLUME_SCALE,
                    OBJECT + INST_FADING,
                    MONITOR + MONITOR_DOPPLER,
                    MONITOR + MONITOR_3D,
                    gain_at,
                ],
            );
            s.store_at(r.next_u32() % 12, at, pick(r, &[0, 1, 0x7f, random]));
        }
        c.g[A0][0] = driver_fakes::pointer(r, OBJECT);
        c.g[A1][0] = driver_fakes::pointer(r, MONITOR);
        c.f[12] = f32_in(r, &[0.0, 0.016]);
        if typed_audio {
            crate::difftest::adopt_stale::<SsxAudio>(c, AUDIO);
        }
    }

    /// The generated body, with the audio system written back first (the harness's unwinding
    /// runs do not release it).
    fn old_update_3d(c: &mut Cpu) {
        c.release_object(AUDIO);
        ssx3_ee::s08::f_002ac868__generated(c);
    }

    #[test]
    fn update_3d_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_c868,
            old: old_update_3d,
            table: TYPED,
            returns: Returns::LastCall,
            seeds: 2400,
            unwind_seeds: 160,
            fixture: update_3d_fixture,
            exits: &[
                // Free; a stream that does not play.
                (&[], None),
                (&[LOCK, UNLOCK], Some(2)),
                // Not placed: the volume alone, or the end of a fade.
                (&[INSTANCE_SET_VOLUME], None),
                (&[LOCK, UNLOCK, INSTANCE_SET_VOLUME], None),
                (&[INSTANCE_IS_DONE], Some(u64::MAX)),
                // Out of range.
                (&[INSTANCE_UPDATE_RANGE, INSTANCE_SET_VOLUME], None),
                // In range, with and without the doppler effect.
                (
                    &[
                        INSTANCE_UPDATE_RANGE,
                        INSTANCE_SET_PAN,
                        INSTANCE_SET_PITCH,
                        GET_FALLOFF_VOLUME,
                        INSTANCE_SET_VOLUME,
                    ],
                    None,
                ),
                (
                    &[
                        INSTANCE_UPDATE_RANGE,
                        CALC_DOPPLER_PITCH,
                        INSTANCE_SET_PAN,
                        INSTANCE_SET_PITCH,
                        GET_FALLOFF_VOLUME,
                        INSTANCE_SET_VOLUME,
                    ],
                    None,
                ),
                // A fixed volume.
                (
                    &[INSTANCE_SET_PAN, INSTANCE_SET_PITCH, INSTANCE_SET_VOLUME],
                    None,
                ),
                (
                    &[
                        CALC_DOPPLER_PITCH,
                        INSTANCE_SET_PAN,
                        INSTANCE_SET_PITCH,
                        INSTANCE_IS_DONE,
                    ],
                    Some(u64::MAX),
                ),
            ],
            kept: &[],
            watch: &[],
        });
    }

    /// The first call is in the listener's query; what it does to the doppler flag counts, since
    /// the game reads the flag after that.
    #[test]
    fn update_3d_reads_the_doppler_flag_after_the_listener() {
        let row = Row {
            entry: 0x002a_c868,
            old: old_update_3d,
            table: TYPED,
            returns: Returns::LastCall,
            seeds: 2,
            unwind_seeds: 0,
            // The seed is what the call leaves in the flag.
            fixture: |c, r, s, seed| {
                update_3d_fixture(c, r, s, 0);
                c.bus.write32(APP + 0x84, MODULE);
                c.bus.write32(MONITOR + MONITOR_3D, 1);
                c.bus.write32(MONITOR + MONITOR_DOPPLER, 1);
                for (at, word) in [
                    (INST_KIND, KIND_VOICE),
                    (INST_POSITION, POSITION),
                    (INST_FADING, 0),
                    (INST_FIXED_VOLUME, 1),
                    (INST_DISTANCE, 5.0f32.to_bits()),
                ] {
                    c.bus.write32(OBJECT + at, word);
                }
                s.store_at(0, MONITOR + MONITOR_DOPPLER, seed);
            },
            exits: &[],
            kept: &[],
            watch: &[],
        };
        for (seed, is_bent) in [(0, false), (1, true)] {
            let calls = driver_fakes::run_alone(row, seed).calls;
            assert_eq!(calls.contains(&CALC_DOPPLER_PITCH), is_bent, "{calls:x?}");
        }
    }

    #[test]
    #[should_panic(expected = "unknown listener method 0x41d1a8")]
    fn update_3d_halts_on_another_listener() {
        driver_fakes::run_typed(0x002a_c868, a_update_3d, |c, r, s| {
            listener(c, r, s);
            c.bus.write32(OBJECT + INST_KIND, KIND_VOICE);
            c.bus.write32(OBJECT + INST_POSITION, POSITION);
            c.bus.write32(MONITOR + MONITOR_3D, 1);
            c.bus.write32(MONITOR + MONITOR_LISTENER, VTABLE);
            c.bus.write32(VTABLE + SLOT_COMPUTE_3D_PAN + 4, 0x0041_d1a8);
            c.g[A0][0] = sx(OBJECT);
            c.g[A1][0] = sx(MONITOR);
        });
    }
}
