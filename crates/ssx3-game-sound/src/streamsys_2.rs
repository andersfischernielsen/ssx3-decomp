//! `streamsys_2` (sound system, bank manager/monitor, audio and stream states).
//!
//! Cluster n20, list `list-n20-sound-streamsys-2`: the bank monitor's play/restart and fade
//! methods and the stream buffer / array wrappers (`StreamBuffer_SetPan`,
//! `StreamBuffer_GetCurrentRequest`, `StreamArray_GetCurrentRequest`, `StreamBuffer_SetPitch`,
//! `StreamBuffer_Queue`, `StreamArray_Queue`, `SoundRequest_SetStream`,
//! `SpeechSystem_ClearPrebufferCallback`, `StreamBuffer_ctor`, `StreamBuffer_Stop`).
//!
//! Guest state stays in guest RAM at its address and layout, through the named offsets of
//! `cStreamInstance`, `cBankMonitorInstance`, `cStreamSys` and `cSndPlayOpts`.  Calls to code
//! that is still register-level (the SND library, the allocator, memset/strcpy, the stream
//! helpers and the other functions of the unit) stay `gcall`s by address, so the call logs
//! match the old bodies'.
//!
//! The only floats are `StreamBuffer_ctor`'s volume scale / clamp (FpuF32: `cvt.s.w`, `mul.s`,
//! `c.lt.s`/`c.le.s` key comparisons and `cvt.w.s`) and `BankMonitorInstance_FadeVolume`'s
//! `seconds == 0.0` test and `(int)(seconds * 100.0)` centisecond conversion (FpuF32).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the stale
//! argument registers left behind for callees that do not read them, and the `v0`/FPU
//! leftovers of void functions.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::guest_call;
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use crate::streamsys::{applied_gain_bits, stream_buffer_get_status_value};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, SND_PLAY_OPTS, STREAM_SYS, SsxAudio, audio_of, read_audio_base, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_sys::ealib::big_find_entry_value;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `SNDvol` / `SNDautovol` (bank samples).
const SND_VOL: u32 = 0x003b_85f0;
const SND_AUTOVOL: u32 = 0x003b_8530;
/// `SNDseqvol` / `SNDseqautovol` (MIDI sequences).
const SND_SEQ_VOL: u32 = 0x003b_9e48;
const SND_SEQ_AUTOVOL: u32 = 0x003b_9f38;
const SNDSTRM_QUEUE: u32 = 0x003b_78d8;
/// From a monitor instance's stream name to the end of its last field.
const NAME_ROOM: u32 = 0xac;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cStreamInstance` fields (`include/sound/streaminstance.h`).
const STREAM_M_BUFFER: u32 = 0x00;
const STREAM_M_EXTERNAL_BUFFER: u32 = 0x04;
const STREAM_M_HANDLE: u32 = 0x08;
const STREAM_M_BASE_VOL: u32 = 0x0c;
const STREAM_M_VOL_CONTROL: u32 = 0x10;
const STREAM_M_BIG_FILE_NAME: u32 = 0x14;
const STREAM_M_BIG_HEADER: u32 = 0x74;
const STREAM_M_BIG_HANDLE: u32 = 0x78;
const STREAM_M_MEM_ALLOC_TYPE: u32 = 0x7c;
const STREAM_M_QUEUED_TIMEOUT: u32 = 0x80;
/// `cStreamSys::mStreamInstance` (`include/sound/streamsys.h`) is typed, through the audio
/// system; the `cStreamSys` base is the stream array.
/// `cBankMonitorInstance` fields (`include/sound/bankmonitor.h`).
#[cfg(test)]
const MON_TYPE: u32 = 0x00;
#[cfg(test)]
const MON_HANDLE: u32 = 0x04;
#[cfg(test)]
const MON_BANK: u32 = 0x0c;
#[cfg(test)]
const MON_PATCH: u32 = 0x10;
#[cfg(test)]
const MON_FADING: u32 = 0x54;
#[cfg(test)]
const MON_CLOSE_STATE_LOCKED: u32 = 0x58;
#[cfg(test)]
const MON_VOL_CONTROL: u32 = 0x60;
#[cfg(test)]
const MON_CLOSE_ON_END: u32 = 0x9c;
/// `cSndPlayOpts` / `SNDPLAYOPTS` layout (`include/sound/bankmonitor.h`, `ealib/snd.h`): the
/// named members are typed, through the audio system (`mDefault` at `+4`, the `SNDPLAYOPTS` the
/// levels copy, stays guest bytes).
const PLAY_DEFAULT: u32 = 0x4;
const PLAY_OPT_SIZE: u32 = 0x18;
/// The old offsets, for the fixtures that write the members as guest bytes.
#[cfg(test)]
const STREAM_ARRAY_INSTANCES: u32 = 0x08;
#[cfg(test)]
const PLAY_INST: u32 = 0x1c;
#[cfg(test)]
const PLAY_CURRENT: u32 = 0x20;
#[cfg(test)]
const PLAY_POS_STATIC: u32 = 0x34;
#[cfg(test)]
const PLAY_BASE_VOL: u32 = 0x38;
#[cfg(test)]
const PLAY_VOL_CONTROL: u32 = 0x3c;
#[cfg(test)]
const PLAY_PTR: u32 = 0x60;
#[cfg(test)]
const PLAY_VIEWPORT: u32 = 0x64;
#[cfg(test)]
const PLAY_VANISH: u32 = 0x68;
#[cfg(test)]
const PLAY_RADIUS: u32 = 0x6c;
#[cfg(test)]
const PLAY_DELAY: u32 = 0x70;
#[cfg(test)]
const PLAY_EXTERNAL_VOL: u32 = 0x74;
#[cfg(test)]
const PLAY_MAP_TO_MAX_VOL: u32 = 0x78;
#[cfg(test)]
const PLAY_CLOSE_ON_END: u32 = 0x7c;
#[cfg(test)]
const PLAY_TWO_PLAYER_PAN: u32 = 0x80;
#[cfg(test)]
const PLAY_TWO_PLAYER_SIDE: u32 = 0x84;
/// `cMonitorInstance::mData1` (`+0x1c`), the speech stream handle the callback clears.
const MONITOR_DATA1: u32 = 0x1c;
/// `cMonitor::mMonitorInstance` (from the bank monitor base), the instances' stride and count.
const MONITOR_INSTANCES: u32 = 0x98;
const MONITOR_INSTANCE_SIZE: u32 = 0x2c;
const MONITOR_INSTANCE_COUNT: u32 = 48;
/// `cBankMonitorInstance::mRestartInfo.bank.mPatch` / `stream.mOffset` share `+0x50` with the
/// stream file name at `+0x10`.
/// The `.sdata` string pointer `operator_new_named` is given (`"Stream"` at `0x4a3770`).
const TAG_STREAM: u32 = 0x004a_3770;
/// PS2 single constants used by the two float paths.
const F127: u32 = 0x42fe_0000;
const F100: u32 = 0x42c8_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// One member of the play options `st` (`cSndPlayOpts`, the audio system's bank monitor base).
pub(crate) fn opts<R>(c: &mut Cpu, st: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, st, SND_PLAY_OPTS, f)
}

/// Change the play options `st`.
pub(crate) fn opts_mut(c: &mut Cpu, st: u32, f: impl FnOnce(&mut SsxAudio)) {
    with_audio_base(c, st, SND_PLAY_OPTS, f)
}

/// `mInst`: the play options' current level, as the word the old body loaded.
pub(crate) fn opts_inst(c: &mut Cpu, st: u32) -> u32 {
    opts(c, st, |a| a.opts_inst as u32)
}

/// `cStreamSys::mStreamInstance`: the stream table of the stream array `this`.
pub(crate) fn stream_table(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, STREAM_SYS, |a| a.stream_instance)
}

// --- BankMonitorInstance_Play (0x2ac220, cBankMonitorInstance_RestartSound). ------------------

/// One per-depth store into a `cSndPlayOpts` array field: `pointer[depth] = val`, reading the
/// depth and the array pointer in the original order (the fixture aliases them).
fn play_slot_store(
    c: &mut Cpu,
    st: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    val: u32,
) {
    let depth = opts_inst(c, st);
    let ptr = opts(c, st, field);
    let addr = ptr
        .wrapping_add(depth.wrapping_shl(shift))
        .wrapping_add(extra);
    c.sw(addr, val as u64);
}

/// The push of one play-option level shared by the bank and MIDI arms: copy the current
/// descriptor into `current[++mInst]`, reset its per-depth fields and defaults, take the
/// instance's volume control, clear the base volume, and clamp the level's volume byte.
fn bank_play_push_depth(c: &mut Cpu, st: u32, inst: u32) -> R<()> {
    let next = opts_inst(c, st).wrapping_add(1);
    let descs = opts(c, st, |a| a.opts_current);
    opts_mut(c, st, |a| a.opts_inst = next as i32);
    let depth = opts_inst(c, st);
    let dst = descs.wrapping_add(depth.wrapping_mul(PLAY_OPT_SIZE));
    // The old body reads all three 8-byte chunks (ldl/ldr) before writing any (sdl/sdr).
    let mut bytes = [0u8; 0x18];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(st.wrapping_add(PLAY_DEFAULT + i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
    // Position array (inline at +0x24) and mPosStatic (+0x34).
    let d = opts_inst(c, st);
    if (d as usize) < 4 {
        opts_mut(c, st, |a| a.opts_position[d as usize] = 0);
    } else {
        c.sw(st.wrapping_add(d.wrapping_shl(2)).wrapping_add(0x24), 0);
    }
    play_slot_store(c, st, |a| a.opts_pos_static, 2, 0, 0);
    // mBaseVol[depth] starts as the current descriptor's volume byte.
    let d1 = opts_inst(c, st);
    let d2 = opts_inst(c, st);
    let cur = opts(c, st, |a| a.opts_current);
    let base = opts(c, st, |a| a.opts_base_vol);
    let desc_addr = cur.wrapping_add(d2.wrapping_mul(PLAY_OPT_SIZE));
    let vol_addr = base.wrapping_add(d1.wrapping_shl(2));
    let v = c.lb(desc_addr);
    c.sw(vol_addr, v);
    // mVolControl array slot (the old source kept the name F3C in the hand port).
    play_slot_store(c, st, |a| a.opts_vol_control, 2, 0, 0);
    // memset(&mCallback[depth], 0, 8) (retail layout: 8 bytes per level at +0x40).
    let d3 = opts_inst(c, st);
    let cb = st.wrapping_add(d3.wrapping_shl(3)).wrapping_add(0x40);
    c.lend_at(&[cb], |c| ssx3_game_libc::mem::call_memset(c, cb, 0, 8))?;
    // Per-depth defaults: ptr, viewport, vanish, radius 0; delay {time 100, count 0,
    // feedback 90, level 50}; external volume, two-player flags 0; map-to-max 127;
    // close-on-end 1.
    play_slot_store(c, st, |a| a.opts_ptr, 2, 0, 0);
    play_slot_store(c, st, |a| a.opts_viewport, 2, 0, 0);
    play_slot_store(c, st, |a| a.opts_vanish, 2, 0, 0);
    play_slot_store(c, st, |a| a.opts_radius, 2, 0, 0);
    play_slot_store(c, st, |a| a.opts_delay, 4, 4, 0);
    play_slot_store(c, st, |a| a.opts_delay, 4, 0, 100);
    play_slot_store(c, st, |a| a.opts_delay, 4, 8, 90);
    play_slot_store(c, st, |a| a.opts_delay, 4, 12, 50);
    play_slot_store(c, st, |a| a.opts_external_vol, 2, 0, 0);
    play_slot_store(c, st, |a| a.opts_two_player_pan, 2, 0, 0);
    play_slot_store(c, st, |a| a.opts_two_player_side, 2, 0, 0);
    play_slot_store(c, st, |a| a.opts_map_to_max_vol, 2, 0, 127);
    play_slot_store(c, st, |a| a.opts_close_on_end, 2, 0, 1);
    // mVolControl[depth] = instance->mVolControl. The reads happen before the store.
    let d4 = opts_inst(c, st);
    let ptr4 = opts(c, st, |a| a.opts_vol_control);
    let ctl4 = c.read_object::<BankMonitorInstance, _>(inst, |i| i.gain_ptr);
    c.sw(ptr4.wrapping_add(d4.wrapping_shl(2)), ctl4 as u64);
    // mBaseVol[depth] = 0.
    let d5 = opts_inst(c, st);
    let base5 = opts(c, st, |a| a.opts_base_vol);
    c.sw(base5.wrapping_add(d5.wrapping_shl(2)), 0);
    // current[depth].vol = clamp(mBaseVol[depth], 0..127), signed word comparisons.
    let d6 = opts_inst(c, st);
    let d7 = opts_inst(c, st);
    let base7 = opts(c, st, |a| a.opts_base_vol);
    let descs7 = opts(c, st, |a| a.opts_current);
    let desc_addr7 = descs7.wrapping_add(d6.wrapping_mul(PLAY_OPT_SIZE));
    let vol_addr7 = base7.wrapping_add(d7.wrapping_shl(2));
    let w = c.lw(vol_addr7) as i64;
    let val = if w < 127 {
        let d8 = opts_inst(c, st);
        let addr8 = base7.wrapping_add(d8.wrapping_shl(2));
        if (c.lw(addr8) as i64) < 0 {
            0u8
        } else {
            c.lbu(addr8) as u8
        }
    } else {
        let d9 = opts_inst(c, st);
        let addr9 = base7.wrapping_add(d9.wrapping_shl(2));
        if (c.lw(addr9) as i64) < 127 {
            c.lbu(addr9) as u8
        } else {
            0x7f
        }
    };
    c.sb(desc_addr7, val as u64);
    Ok(())
}

/// Common tail of the playing arms: store the handle, unlock, pop the depth.
fn bank_play_finish(c: &mut Cpu, inst: u32, st: u32, handle: u32) -> R<()> {
    c.object::<BankMonitorInstance>(inst).handle = handle;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    let d = opts_inst(c, st);
    opts_mut(c, st, |a| a.opts_inst = d.wrapping_sub(1) as i32);
    Ok(())
}

/// `void BankMonitorInstance_Play(cBankMonitorInstance* self, cBankMonitor* opts)` (0x2ac220,
/// `cBankMonitorInstance::RestartSound`): mark the instance active and not fading, then for
/// kind 1 (bank sample) push a play level and `SND_PlayPatch(bank, patch, desc)` or for kind 2
/// (MIDI) push one and `SNDMIDI_Play(desc, bank, patch, -1)` under the sound lock; store the
/// handle and pop the level.  Other kinds do nothing.
fn bank_monitor_instance_play(c: &mut Cpu, inst: u32, st: u32) -> R<()> {
    let obj = c.object::<BankMonitorInstance>(inst);
    obj.playing = 1;
    let kind = obj.kind as i32 as i64;
    obj.fading = 0;
    match kind {
        2 => {
            bank_play_push_depth(c, st, inst)?;
            ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
            let d = opts_inst(c, st);
            let descs = opts(c, st, |a| a.opts_current);
            let bank = c.read_object::<BankMonitorInstance, _>(inst, |i| i.bank);
            let patch = c.read_object::<BankMonitorInstance, _>(inst, |i| i.sample);
            let desc = descs.wrapping_add(d.wrapping_mul(PLAY_OPT_SIZE));
            let handle =
                ssx3_game_sys::snd_util::call_midi_play(c, desc, bank, patch, 0xffff_ffff)?;
            bank_play_finish(c, inst, st, handle)?;
        }
        1 => {
            bank_play_push_depth(c, st, inst)?;
            ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
            let d = opts_inst(c, st);
            let descs = opts(c, st, |a| a.opts_current);
            let bank = c.read_object::<BankMonitorInstance, _>(inst, |i| i.bank);
            let patch = c.read_object::<BankMonitorInstance, _>(inst, |i| i.sample);
            let desc = descs.wrapping_add(d.wrapping_mul(PLAY_OPT_SIZE));
            let handle = ssx3_game_sys::snd::call_play(c, bank, patch, desc)?;
            bank_play_finish(c, inst, st, handle)?;
        }
        _ => {}
    }
    Ok(())
}

// --- BankMonitorInstance_FadeVolume (0x2acb80, cBankMonitorInstance::Fade). --------------------

/// The sound/MIDI fade arm: lock, set at once when `seconds == 0` (`set`), else
/// `fade(handle, (int)(seconds * 100.0), volume)`, then unlock.
fn fade_volume_driver(
    c: &mut Cpu,
    inst: u32,
    volume: i64,
    seconds: FpuF32,
    set: u32,
    fade: u32,
) -> R<()> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    if seconds.eq_s(FpuF32::ZERO) {
        let handle = c.read_object::<BankMonitorInstance, _>(inst, |i| i.handle);
        gcall(c, set, [handle, volume as u32])?;
    } else {
        let centis = (seconds * FpuF32(F100)).to_i32();
        let handle = c.read_object::<BankMonitorInstance, _>(inst, |i| i.handle);
        gcall(c, fade, [handle, centis as u32, volume as u32])?;
    }
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(())
}

/// `void BankMonitorInstance_FadeVolume(cBankMonitorInstance* self, int volume, int touch,
/// float seconds)` (0x2acb80, `cBankMonitorInstance::Fade`): set the release flags when
/// `touch` is set; ignore a stopping instance; volume -1 marks it fading, otherwise clamp the
/// volume to 0..127; then route kind 1 (bank) / kind 2 (MIDI) through the locked set/fade
/// driver, kind 3 (stream) to `StreamBuffer_Stop` or `StreamBuffer_SetBaseVolume`, and other
/// kinds to nothing.
fn bank_monitor_instance_fade_volume(
    c: &mut Cpu,
    inst: u32,
    volume: i64,
    touch: bool,
    seconds: FpuF32,
) -> R<()> {
    if touch {
        let obj = c.object::<BankMonitorInstance>(inst);
        obj.close_on_end = 1;
        obj.locked = 1;
    }
    if c.read_object::<BankMonitorInstance, _>(inst, |i| i.fading) != 0 {
        return Ok(());
    }
    let mut n = volume;
    if n == -1 {
        c.object::<BankMonitorInstance>(inst).fading = 1;
    } else {
        if !(n < 128) {
            n = 127;
        }
        if !(-1 < n) {
            n = 0;
        }
    }
    let kind = c.read_object::<BankMonitorInstance, _>(inst, |i| i.kind) as i32 as i64;
    match kind {
        1 => fade_volume_driver(c, inst, n, seconds, SND_VOL, SND_AUTOVOL)?,
        2 => fade_volume_driver(c, inst, n, seconds, SND_SEQ_VOL, SND_SEQ_AUTOVOL)?,
        3 => {
            if c.read_object::<BankMonitorInstance, _>(inst, |i| i.fading) != 0 {
                let stream = c.read_object::<BankMonitorInstance, _>(inst, |i| i.bank);
                call_stream_buffer_stop(c, stream)?;
            } else {
                let stream = c.read_object::<BankMonitorInstance, _>(inst, |i| i.bank);
                crate::streamsys::call_stream_buffer_set_base_volume(c, stream, n as u32)?;
            }
        }
        _ => {}
    }
    Ok(())
}

// --- StreamBuffer_SetPan (0x2a9ed8, cStreamInstance_Set3DPosition). ----------------------------

/// `void StreamBuffer_SetPan(cStreamInstance* self, int left, int right)` (0x2a9ed8):
/// under the sound lock, `SNDSTRM_set3dPos(self->mHandle, left, right)`.
fn stream_buffer_set_pan(c: &mut Cpu, this: u32, left: u32, right: u32) -> R<()> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let handle = c.lw(this.wrapping_add(STREAM_M_HANDLE)) as u32;
    ssx3_game_sys::sndstrm::call_adapt_set_pan(c, handle, left, right)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(())
}

// --- StreamBuffer_GetCurrentRequest (0x2aa210, cStreamInstance_GetCurrActiveSampleHandle). -----

/// `int StreamBuffer_GetCurrentRequest(StreamBuffer* self)` (0x2aa210): the handle of the request
/// the buffer's stream is playing, or -1 when the stream holds none.
fn stream_buffer_get_current_request(c: &mut Cpu, this: u32) -> R<i32> {
    let stream = stream_buffer_get_status_value(c, this)?;
    Ok(if stream.state == 0 {
        -1
    } else {
        stream.request_handle as i32
    })
}

// --- StreamArray_GetCurrentRequest (0x2ab150, cStreamSys_STREAM_GetCurrActiveSampleHandle). ----

/// `int StreamArray_GetCurrentRequest(cStreamSys* self, int i)` (0x2ab150): the current
/// request of stream `self->mStreamInstance[i]`, or -1 when the slot is empty.
fn stream_array_get_current_request(c: &mut Cpu, this: u32, i: u32) -> R<i32> {
    let off = i.wrapping_shl(2);
    let array = stream_table(c, this);
    let stream = c.lw(array.wrapping_add(off)) as u32;
    if stream == 0 {
        Ok(-1)
    } else {
        let v = call_stream_buffer_get_current_request(c, stream)?;
        Ok(v as i32)
    }
}

// --- StreamBuffer_SetPitch (0x2a9f38, cStreamInstance_SetPitch). -------------------------------

/// `void StreamBuffer_SetPitch(cStreamInstance* self, int pitch)` (0x2a9f38): under the sound
/// lock, `SNDSTRM_pitchmult(self->mHandle, pitch)`.
fn stream_buffer_set_pitch(c: &mut Cpu, this: u32, pitch: u32) -> R<()> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let handle = c.lw(this.wrapping_add(STREAM_M_HANDLE)) as u32;
    ssx3_game_sys::sndstrm::call_adapt_set_pitch(c, handle, pitch)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(())
}

// --- StreamBuffer_Queue (0x2aa320, cStreamInstance::Queue). -----------------------------------

/// `int StreamBuffer_Queue(StreamBuffer* self, int holdTime, const char* name, int off)`
/// (0x2aa320): queue a file on the buffer's stream, from `off` on. With a big file open, `name`
/// is an entry of it and `off` counts from where the entry starts; for an entry the big file does
/// not have, it counts from the start of the big file.
///
/// The three arguments are whole registers because the driver gets them unchanged. Returns the
/// `v0` that `SNDSTRM_Queue` leaves.
fn stream_buffer_queue(c: &mut Cpu, this: u32, hold: u64, name: u64, off: u64) -> R<u64> {
    let big_file = c.lw(this.wrapping_add(STREAM_M_BIG_HEADER)) as u32;
    let (file, off) = if big_file == 0 {
        (name, off)
    } else {
        let entry = big_find_entry_value(c, big_file, name as u32, 0)?;
        // `SNDSTRM_Queue` may leave `v0` alone; the game has the lookup's answer in it.
        c.g[V0][0] = sx(entry.name);
        (
            sx(this.wrapping_add(STREAM_M_BIG_FILE_NAME)),
            sx((off as u32).wrapping_add(entry.offset)),
        )
    };
    let handle = c.lw(this.wrapping_add(STREAM_M_HANDLE));
    guest_call::call_words(c, SNDSTRM_QUEUE, &[handle, hold, file, off])
}

// --- StreamArray_Queue (0x2aad78, cStreamSys_STREAM_Queue). -----------------------------------

/// `int StreamArray_Queue(cStreamSys* self, int i, int holdTime, const char* buf, int off)`
/// (0x2aad78): queue on stream `self->mStreamInstance[i]`, or -1 when the slot is empty.
fn stream_array_queue(c: &mut Cpu, this: u32, i: u32, hold: u32, buf: u32, off: u32) -> R<i32> {
    let off_index = i.wrapping_shl(2);
    let array = stream_table(c, this);
    let stream = c.lw(array.wrapping_add(off_index)) as u32;
    if stream == 0 {
        Ok(-1)
    } else {
        let v = call_stream_buffer_queue(c, stream, hold, buf, off)?;
        Ok(v as i32)
    }
}

// --- SoundRequest_SetStream (0x2abcf8, cBankMonitorInstance_SetStream). -----------------------

/// `void SoundRequest_SetStream(cBankMonitorInstance* self, int streamInst, const char* name,
/// int fileOffset)` (0x2abcf8): store the stream id at `+0xc`, copy the name to `+0x10`, store
/// the offset at `+0x50`.
fn sound_request_set_stream(c: &mut Cpu, this: u32, stream: u32, name: u32, off: u32) -> R<()> {
    // The copy runs over the fields after the name when it has 64 characters or more, as some
    // of the game's do; the offset is stored after it.
    c.object::<BankMonitorInstance>(this).bank = stream;
    crate::sound_state::check_name(c, name, NAME_ROOM)?;
    c.lend_span(this.wrapping_add(0x10), NAME_ROOM, |c| {
        ssx3_game_libc::mem::call_strcpy(c, this.wrapping_add(0x10), name)
    })?;
    c.object::<BankMonitorInstance>(this).stream_offset = off;
    Ok(())
}

/// `mData1` of the monitor timer `timer`: typed when it is one of the 48 timers of the audio
/// system around the stream system `this` (the callback's `cMonitorInstance`), else guest bytes
/// (a fixture's).
fn monitor_data1(c: &mut Cpu, this: u32, timer: u32) -> u32 {
    let sys = audio_of(this, STREAM_SYS);
    let first = sys.wrapping_add(BANK_MONITOR + MONITOR_INSTANCES);
    let off = timer.wrapping_sub(first);
    if off.is_multiple_of(MONITOR_INSTANCE_SIZE)
        && off / MONITOR_INSTANCE_SIZE < MONITOR_INSTANCE_COUNT
    {
        let i = (off / MONITOR_INSTANCE_SIZE) as usize;
        read_audio_base(c, sys, 0, |a| a.monitor_instance[i].data1) as u32
    } else {
        c.lw(timer.wrapping_add(MONITOR_DATA1)) as u32
    }
}

// --- SpeechSystem_ClearPrebufferCallback (0x2ab1a0, cStreamSys_STREAM_ReleaseHoldCallback). ----

/// `int SpeechSystem_ClearPrebufferCallback(void* unused, SpeechStream* s)` (0x2ab1a0): clear
/// the prebuffer of the stream handle at `s + 0x1c` (`SNDSTRM_SetPrebuffer(handle, 0)`), return 1.
fn speech_system_clear_prebuffer_callback(c: &mut Cpu, this: u32, stream: u32) -> R<u32> {
    let handle = monitor_data1(c, this, stream);
    ssx3_game_sys::sndstrm::call_adapt_set_prebuffer(c, handle, 0)?;
    Ok(1)
}

// --- StreamBuffer_ctor (0x2a99d8, cStreamInstance::cStreamInstance). ---------------------------

/// `cStreamInstance* StreamBuffer_ctor(cStreamInstance* self, cSndPlayOpts* p, int heap,
/// int extra)` (0x2a99d8): reset the instance fields, take the volume-control pointer and base
/// volume from the current play-option level, and when a volume control exists scale the base
/// volume by it (PS2 float, clamped to 0..127) and clamp the current descriptor's volume byte.
/// Then allocate `SNDSTRM_overhead(8, 300) + extra` bytes and create the stream.
fn stream_buffer_ctor(c: &mut Cpu, this: u32, p: u32, heap: u32, extra: u32) -> R<u32> {
    c.sw(this.wrapping_add(STREAM_M_BIG_HEADER), 0);
    c.sw(this.wrapping_add(STREAM_M_HANDLE), u64::MAX);
    c.sw(this.wrapping_add(STREAM_M_BIG_HANDLE), 0);
    c.sw(this.wrapping_add(STREAM_M_MEM_ALLOC_TYPE), heap as u64);
    c.sw(this.wrapping_add(STREAM_M_QUEUED_TIMEOUT), 0);
    // mVolControl = p->mVolControl[p->mInst].
    let idx0 = opts_inst(c, p);
    let ctls = opts(c, p, |a| a.opts_vol_control);
    let ctl = c.lw(ctls.wrapping_add(idx0.wrapping_shl(2))) as u32;
    c.sw(this.wrapping_add(STREAM_M_VOL_CONTROL), ctl as u64);
    // mBaseVol = (signed char)p->mBaseVol[p->mInst].
    let idx1 = opts_inst(c, p);
    let base1 = opts(c, p, |a| a.opts_base_vol);
    let base_word1 = c.lw(base1.wrapping_add(idx1.wrapping_shl(2)));
    c.sb(this.wrapping_add(STREAM_M_BASE_VOL), base_word1);
    if ctl != 0 {
        // Scale the base volume by *mVolControl in PS2 FPU arithmetic.
        let idx2 = opts_inst(c, p);
        let base2 = opts(c, p, |a| a.opts_base_vol);
        let baddr = base2.wrapping_add(idx2.wrapping_shl(2));
        // The volume control: an applied volume of the audio system, handed out by address.
        let ctl_bits = applied_gain_bits(c, ctl);
        let base_bits = c.bus.read32(baddr);
        let prod = FpuF32::from_i32(base_bits as i32) * FpuF32(ctl_bits);
        let scaled = if prod.lt(FpuF32(F127)) {
            if FpuF32::ZERO.le(prod) {
                prod.to_i32()
            } else {
                0
            }
        } else {
            127
        };
        c.sw(baddr, scaled as i64 as u64);
        // Clamp the current descriptor's volume byte from the stored word.  The old body reads
        // the index twice, the base pointer, the current pointer, then the word.
        let idx_a = opts_inst(c, p);
        let idx_b = opts_inst(c, p);
        let base_after = opts(c, p, |a| a.opts_base_vol);
        let cur_ptr = opts(c, p, |a| a.opts_current);
        let desc_addr = cur_ptr.wrapping_add(idx_a.wrapping_mul(PLAY_OPT_SIZE));
        let word_addr = base_after.wrapping_add(idx_b.wrapping_shl(2));
        let word = c.lw(word_addr) as i64;
        let vol = if word < 127 {
            let idx_c = opts_inst(c, p);
            let addr_c = base_after.wrapping_add(idx_c.wrapping_shl(2));
            if (c.lw(addr_c) as i64) < 0 {
                0u8
            } else {
                c.lbu(addr_c) as u8
            }
        } else {
            let idx_d = opts_inst(c, p);
            let addr_d = base_after.wrapping_add(idx_d.wrapping_shl(2));
            if (c.lw(addr_d) as i64) < 127 {
                c.lbu(addr_d) as u8
            } else {
                0x7f
            }
        };
        c.sb(desc_addr, vol as u64);
    }
    let overhead = ssx3_game_sys::sndstrm::call_adapt_calc_mem_size_ex(c, 8, 300)?;
    let n = overhead.wrapping_add(extra);
    let buffer = ssx3_game_mem::allocate::call_operator_new_named_a(c, n, TAG_STREAM, heap, 0)?;
    c.sw(this.wrapping_add(STREAM_M_EXTERNAL_BUFFER), 0);
    c.sw(this.wrapping_add(STREAM_M_BUFFER), buffer as u64);
    let idx3 = opts_inst(c, p);
    let cur3 = opts(c, p, |a| a.opts_current);
    let desc = cur3.wrapping_add(idx3.wrapping_mul(PLAY_OPT_SIZE));
    let handle = ssx3_game_sys::sndstrm::call_adapt_create(c, desc, 8, 300, buffer, n)?;
    c.sw(this.wrapping_add(STREAM_M_HANDLE), handle as u64);
    Ok(this)
}

// --- StreamBuffer_Stop (0x2aa408, cStreamInstance::Purge). ------------------------------------

/// `void StreamBuffer_Stop(cStreamInstance* self)` (0x2aa408): `SNDSTRM_purge(self->mHandle)`.
fn stream_buffer_stop(c: &mut Cpu, this: u32) -> R<()> {
    let handle = c.lw(this.wrapping_add(STREAM_M_HANDLE)) as u32;
    ssx3_game_sys::sndstrm::call_adapt_stop(c, handle)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_i32(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bank_monitor_instance_play(c: &mut Cpu) {
    adapt(c, e_bank_monitor_instance_play)
}

fn e_bank_monitor_instance_play(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_instance_play(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_bank_monitor_instance_fade_volume(c: &mut Cpu) {
    adapt(c, e_bank_monitor_instance_fade_volume)
}

fn e_bank_monitor_instance_fade_volume(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_instance_fade_volume(c, a.w(0), a.d(1) as i64, a.d(2) != 0, a.f(0))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_set_pan(c: &mut Cpu) {
    adapt(c, e_stream_buffer_set_pan)
}

fn e_stream_buffer_set_pan(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_set_pan(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_get_current_request(c: &mut Cpu) {
    adapt(c, e_stream_buffer_get_current_request)
}

fn e_stream_buffer_get_current_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        stream_buffer_get_current_request(c, a.w(0))? as u32
    ))
}

fn a_stream_array_get_current_request(c: &mut Cpu) {
    adapt(c, e_stream_array_get_current_request)
}

fn e_stream_array_get_current_request(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        stream_array_get_current_request(c, a.w(0), a.w(1))? as u32,
    ))
}

fn a_stream_buffer_set_pitch(c: &mut Cpu) {
    adapt(c, e_stream_buffer_set_pitch)
}

fn e_stream_buffer_set_pitch(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_set_pitch(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_queue(c: &mut Cpu) {
    adapt(c, e_stream_buffer_queue)
}

fn e_stream_buffer_queue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stream_buffer_queue(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_stream_array_queue(c: &mut Cpu) {
    adapt(c, e_stream_array_queue)
}

fn e_stream_array_queue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        stream_array_queue(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))? as u32,
    ))
}

fn a_sound_request_set_stream(c: &mut Cpu) {
    adapt(c, e_sound_request_set_stream)
}

fn e_sound_request_set_stream(c: &mut Cpu, a: &Args) -> Done {
    sound_request_set_stream(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_speech_system_clear_prebuffer_callback(c: &mut Cpu) {
    adapt(c, e_speech_system_clear_prebuffer_callback)
}

fn e_speech_system_clear_prebuffer_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_clear_prebuffer_callback(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_stream_buffer_ctor(c: &mut Cpu) {
    adapt(c, e_stream_buffer_ctor)
}

fn e_stream_buffer_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_buffer_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_stream_buffer_stop(c: &mut Cpu) {
    adapt(c, e_stream_buffer_stop)
}

fn e_stream_buffer_stop(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_stop(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// StreamBuffer_GetCurrentRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_get_current_request(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_get_current_request)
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
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = stream_buffer_get_current_request(c, x0);
        done_i32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_Queue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_queue(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_queue)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stream_buffer_queue(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        if let Ok(v) = r {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa408;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_stop)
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
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = stream_buffer_stop(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_GetCurrentRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_get_current_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ab150;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_get_current_request)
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
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = stream_array_get_current_request(c, x0, x1);
        done_i32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_ClearPrebufferCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_clear_prebuffer_callback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ab1a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_clear_prebuffer_callback)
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
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = speech_system_clear_prebuffer_callback(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitorInstance_Play called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_instance_play(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ac220;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_instance_play)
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
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = bank_monitor_instance_play(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a99d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_ctor)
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
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = stream_buffer_ctor(c, x0, x1, x2, x3);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitorInstance_FadeVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_instance_fade_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002acb80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_instance_fade_volume)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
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
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = bank_monitor_instance_fade_volume(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1) as i64,
            ssx3_ee_rt::cpu::sx(x2) != 0,
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_c220,
        a_bank_monitor_instance_play,
        "BankMonitorInstance_Play",
    ),
    (
        0x002a_cb80,
        a_bank_monitor_instance_fade_volume,
        "BankMonitorInstance_FadeVolume",
    ),
    (0x002a_9ed8, a_stream_buffer_set_pan, "StreamBuffer_SetPan"),
    (
        0x002a_b150,
        a_stream_array_get_current_request,
        "StreamArray_GetCurrentRequest",
    ),
    (
        0x002a_9f38,
        a_stream_buffer_set_pitch,
        "StreamBuffer_SetPitch",
    ),
    (0x002a_ad78, a_stream_array_queue, "StreamArray_Queue"),
    (
        0x002a_bcf8,
        a_sound_request_set_stream,
        "SoundRequest_SetStream",
    ),
    (
        0x002a_b1a0,
        a_speech_system_clear_prebuffer_callback,
        "SpeechSystem_ClearPrebufferCallback",
    ),
    (0x002a_99d8, a_stream_buffer_ctor, "StreamBuffer_ctor"),
    (0x002a_a408, a_stream_buffer_stop, "StreamBuffer_Stop"),
    (
        0x002a_a210,
        a_stream_buffer_get_current_request,
        "StreamBuffer_GetCurrentRequest",
    ),
    (0x002a_a320, a_stream_buffer_queue, "StreamBuffer_Queue"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use crate::driver_fakes::{self, BIG_ENTRIES, LOCK, OBJECT, OTHER, Row, STREAM_SHAPES, UNLOCK};
    use crate::sound_state::adopt_stale;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `streamsys_2`).
    const GATE: u32 = DATA + 0x25b0;
    const MAGIC: u32 = 0x5e20_004c;
    /// Script/counter/result/record words, inside DATA+0x10000..0x40000.
    const COUNTER: u32 = DATA + 0x10000;
    const SCRIPT: u32 = DATA + 0x10100;
    const RESULT: u32 = DATA + 0x10400;
    const RECORD: u32 = DATA + 0x10500;

    fn next_script(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        c.bus.read32(SCRIPT + 4 * (n % 64))
    }

    fn ans_zero(_c: &mut Cpu) -> u32 {
        0
    }

    fn ans_script(c: &mut Cpu) -> u32 {
        next_script(c)
    }

    fn ans_memset(c: &mut Cpu) -> u32 {
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let n = c.g[A2][0] as u32;
        for i in 0..n.min(0x1000) {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        dst
    }

    fn ans_strcpy(c: &mut Cpu) -> u32 {
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let mut i = 0u32;
        while i < 256 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                break;
            }
            i += 1;
        }
        dst
    }

    fn ans_overhead(c: &mut Cpu) -> u32 {
        0x100 + (next_script(c) & 0x3ff)
    }

    fn ans_new(c: &mut Cpu) -> u32 {
        DATA + 0x30000 + ((next_script(c) & 0xff) << 4)
    }

    fn ans_create(c: &mut Cpu) -> u32 {
        c.bus.write32(RECORD, c.g[T0][0] as u32);
        c.bus.write32(RECORD + 4, c.g[A3][0] as u32);
        next_script(c)
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $ans:ident)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let v = $ans(c);
                    c.g[V0][0] = sx(v);
                    c.pc = c.g[RA][0] as u32;
                }
            )*
            fn arm_fakes(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes!(
        (
            fk_snd_lock,
            PREV_SND_LOCK,
            ssx3_ee::s13::OVERRIDE_003B58A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_snd_unlock,
            PREV_SND_UNLOCK,
            ssx3_ee::s13::OVERRIDE_003B58D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_memset,
            PREV_MEMSET,
            ssx3_ee::s15::OVERRIDE_00416210,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_memset
        ),
        (
            fk_play_patch,
            PREV_PLAY_PATCH,
            ssx3_ee::s13::OVERRIDE_003B6820,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_script
        ),
        (
            fk_midi_play,
            PREV_MIDI_PLAY,
            ssx3_ee::s13::OVERRIDE_003B9A00,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_script
        ),
        (
            fk_snd_vol,
            PREV_SND_VOL,
            ssx3_ee::s13::OVERRIDE_003B85F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_snd_autovol,
            PREV_SND_AUTOVOL,
            ssx3_ee::s13::OVERRIDE_003B8530,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_snd_seq_vol,
            PREV_SND_SEQ_VOL,
            ssx3_ee::s13::OVERRIDE_003B9E48,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_snd_seq_autovol,
            PREV_SND_SEQ_AUTOVOL,
            ssx3_ee::s13::OVERRIDE_003B9F38,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_stream_stop,
            PREV_STREAM_STOP,
            ssx3_ee::s08::OVERRIDE_002AA408,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_set_base_volume,
            PREV_SET_BASE_VOLUME,
            ssx3_ee::s08::OVERRIDE_002A9F30,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_get_current_request,
            PREV_GET_CURRENT_REQUEST,
            ssx3_ee::s08::OVERRIDE_002AA210,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_script
        ),
        (
            fk_set3d_pos,
            PREV_SET3D_POS,
            ssx3_ee::s13::OVERRIDE_003B7F60,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_stream_queue,
            PREV_STREAM_QUEUE,
            ssx3_ee::s08::OVERRIDE_002AA320,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_script
        ),
        (
            fk_pitchmult,
            PREV_PITCHMULT,
            ssx3_ee::s13::OVERRIDE_003B7FB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_strm_queue,
            PREV_STRM_QUEUE,
            ssx3_ee::s13::OVERRIDE_003B78D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_script
        ),
        (
            fk_strcpy,
            PREV_STRCPY,
            ssx3_ee::s15::OVERRIDE_004166F4,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_strcpy
        ),
        (
            fk_set_prebuffer,
            PREV_SET_PREBUFFER,
            ssx3_ee::s13::OVERRIDE_003B7D80,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_zero
        ),
        (
            fk_overhead,
            PREV_OVERHEAD,
            ssx3_ee::s13::OVERRIDE_003B7B00,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_overhead
        ),
        (
            fk_new,
            PREV_NEW,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_new
        ),
        (
            fk_create,
            PREV_CREATE,
            ssx3_ee::s13::OVERRIDE_003B7818,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_create
        ),
        (
            fk_purge,
            PREV_PURGE,
            ssx3_ee::s13::OVERRIDE_003B78F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            ans_script
        ),
    );

    fn base_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        arm_fakes(c);
        c.bus.write32(COUNTER, 0);
        for i in 0..64u32 {
            c.bus.write32(SCRIPT + 4 * i, r.next_u32());
        }
        r
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    v0_pair!(
        new_sa_get_current_request,
        a_stream_array_get_current_request
    );
    v0_pair!(new_sa_queue, a_stream_array_queue);
    v0_pair!(new_speech_clear, a_speech_system_clear_prebuffer_callback);
    v0_pair!(new_sb_ctor, a_stream_buffer_ctor);

    // --- BankMonitorInstance_Play.

    // Branches: kinds 1 (bank patch) and 2 (MIDI) push a level, zero the callback, set the
    // defaults, clamp the descriptor byte and play under the lock; kinds 0, 3, -1 and 7 do
    // nothing.  Alias seeds make the volume-control store replace the base-volume pointer and
    // the base-volume zero replace the depth, so the clamp reads a chosen word (>= 127, < 0,
    // 0..=126) and the play call sees the modified depth.
    fn play_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_c220);
        let inst = DATA + 0x20000;
        let st = DATA + 0x21000;
        let descs = DATA + 0x22000;
        let f34 = DATA + 0x22400;
        let vol = DATA + 0x22800;
        let f3c = DATA + 0x22c00;
        let env = DATA + 0x23000;
        fill(c, &mut r, inst, 0x20);
        let kinds = [1u32, 2, 1, 2, 0, 3, 0xffff_ffff, 7];
        let kind = kinds[(seed % 8) as usize];
        c.bus.write32(inst + MON_TYPE, kind);
        let bank = if r.next_u32() % 4 == 0 {
            0xffff_fff0
        } else {
            r.next_u32() % 8
        };
        c.bus.write32(inst + MON_BANK, bank);
        c.bus.write32(inst + MON_PATCH, r.next_u32());
        fill(c, &mut r, st, 0x30);
        c.bus
            .write32(st + PLAY_INST, (r.next_u32() % 3).wrapping_sub(1));
        c.bus.write32(st + PLAY_CURRENT, descs);
        fill(c, &mut r, descs, 0x30);
        c.bus.write32(st + PLAY_POS_STATIC, f34);
        c.bus.write32(st + PLAY_BASE_VOL, vol);
        c.bus.write32(st + PLAY_VOL_CONTROL, f3c);
        fill(c, &mut r, f34, 0x10);
        fill(c, &mut r, vol, 0x10);
        fill(c, &mut r, f3c, 0x10);
        for (i, off) in [
            PLAY_PTR,
            PLAY_VIEWPORT,
            PLAY_VANISH,
            PLAY_RADIUS,
            PLAY_EXTERNAL_VOL,
            PLAY_MAP_TO_MAX_VOL,
            PLAY_CLOSE_ON_END,
            PLAY_TWO_PLAYER_PAN,
            PLAY_TWO_PLAYER_SIDE,
        ]
        .into_iter()
        .enumerate()
        {
            let area = DATA + 0x24000 + 0x100 * i as u32;
            fill(c, &mut r, area, 0x10);
            c.bus.write32(st + off, area);
        }
        fill(c, &mut r, env, 0x40);
        c.bus.write32(st + PLAY_DELAY, env);
        if ((seed / 8) % 2 == 1) && kind <= 2 {
            let d = 1 + r.next_u32() % 2;
            c.bus.write32(st + PLAY_INST, d - 1);
            c.bus
                .write32(st + PLAY_VOL_CONTROL, st + PLAY_BASE_VOL - 4 * d);
            c.bus
                .write32(inst + MON_VOL_CONTROL, st + PLAY_INST - 4 * d);
            let words = [
                200u32,
                0xffff_fffb,
                50,
                127,
                126,
                0x8000_0000,
                0x7f,
                0x1234_5605,
            ];
            let w = words[(seed / 16 % 8) as usize];
            c.bus.write32(st + PLAY_INST - 4 * d, w);
        }
        c.g[A0][0] = sx(inst);
        c.g[A1][0] = sx(st);
    }

    #[test]
    fn bank_monitor_instance_play_boundary() {
        fakes::boundary(a_bank_monitor_instance_play, 256, &|c, seed| {
            c.pc = 0x002a_c220;
            play_fixture(c, seed)
        });
    }

    // `MIDIBanks_Play` attaches the bank and the sample to the live slot, and a restart of the
    // sound plays them.
    #[test]
    fn a_restart_plays_the_midi_bank_attached_last() {
        const SLOT: u32 = DATA + 0x20000;
        fn attach_then_play(c: &mut Cpu, attach: fn(&mut Cpu), play: fn(&mut Cpu)) {
            let args = [A0, A1, RA].map(|r| c.g[r][0]);
            c.g[A1][0] = sx(0x1234_5678);
            c.g[A2][0] = sx(5);
            attach(c);
            for (r, v) in [A0, A1, RA].into_iter().zip(args) {
                c.g[r][0] = v;
            }
            play(c);
        }
        fakes::boundary(
            |c| {
                attach_then_play(
                    c,
                    crate::streamsys_4::a_sound_request_set_bank_sample_2,
                    a_bank_monitor_instance_play,
                );
            },
            32,
            &|c, seed| {
                // Every kind of the fixture; 1, 3, 9 and so on are MIDI.
                c.pc = 0x002a_c220;
                play_fixture(c, seed);
                adopt_stale::<BankMonitorInstance>(c, SLOT);
            },
        );
    }

    // --- BankMonitorInstance_FadeVolume.

    // Branches: kinds 1..4 and 0 (bank, MIDI, stream, other); already stopping (early return);
    // touch on/off (both release flags); volume -1 (sets fading; stream stop on kind 3),
    // > 127 (clamped 127), negative (clamped 0), 0..127; seconds 0/-0 (set immediately) or
    // nonzero (centisecond fade); stream stop vs set-base-volume.
    fn fade_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_cb80);
        let inst = DATA + 0x20000;
        let buffer = DATA + 0x21000;
        fill(c, &mut r, inst, 0x40);
        fill(c, &mut r, buffer, 0x20);
        c.bus.write32(inst + MON_TYPE, seed % 5);
        c.bus.write32(inst + MON_HANDLE, r.next_u32());
        c.bus.write32(inst + MON_BANK, buffer);
        c.bus.write32(buffer + 8, r.next_u32() | 0x8000_0000);
        c.bus.write32(buffer + 0xc, r.next_u32());
        c.bus
            .write32(inst + MON_FADING, if r.next_u32() % 4 == 0 { 1 } else { 0 });
        c.bus.write32(inst + MON_CLOSE_STATE_LOCKED, r.next_u32());
        c.bus.write32(inst + MON_CLOSE_ON_END, r.next_u32());
        let volume: u64 = match (seed / 5) % 6 {
            0 => u64::MAX,
            1 => 128 + (r.next_u32() % 1000) as u64,
            2 => (-((1 + r.next_u32() % 1000) as i64)) as u64,
            3 => 127,
            _ => (r.next_u32() % 128) as u64,
        };
        c.g[A1][0] = volume;
        c.g[A2][0] = if r.next_u32() % 2 == 0 {
            0
        } else {
            r.next_u32() as u64 | 1
        };
        c.f[12] = match r.next_u32() % 4 {
            0 => 0,
            1 => 0x8000_0000,
            2 => r.edge_f32(),
            _ => r.f32(5.0),
        };
        c.g[A0][0] = sx(inst);
    }

    #[test]
    fn bank_monitor_instance_fade_volume_boundary() {
        fakes::boundary(a_bank_monitor_instance_fade_volume, 300, &|c, seed| {
            c.pc = 0x002a_cb80;
            fade_fixture(c, seed)
        });
    }

    // --- StreamBuffer_SetPan.

    // Branches: none; lock, set3dPos(handle, left, right), unlock.
    fn set_pan_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_9ed8);
        let this = DATA + 0x20000;
        fill(c, &mut r, this, 0x10);
        c.bus.write32(this + STREAM_M_HANDLE, r.next_u32());
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(r.next_u32() | 1);
        c.g[A2][0] = sx(r.next_u32() | 1);
    }

    #[test]
    fn stream_buffer_set_pan_boundary() {
        fakes::boundary(a_stream_buffer_set_pan, 64, &|c, seed| {
            c.pc = 0x002a_9ed8;
            set_pan_fixture(c, seed)
        });
    }

    // --- StreamBuffer_GetCurrentRequest. --------------------------------------------------------

    /// Every shape of a stream: -1 as a whole register for one that is unknown or holds nothing.
    #[test]
    fn stream_buffer_get_current_request_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a210,
            table: TYPED,
            seeds: 120,
            unwind_seeds: 24,
            fixture: |c, r, s, seed| {
                driver_fakes::stream_buffer(c, r, s, seed % STREAM_SHAPES, 0);
            },
            exits: &[(&[LOCK, UNLOCK], Some(u64::MAX)), (&[LOCK, UNLOCK], None)],
            kept: &[],
            watch: &[],
        });
    }

    // --- StreamArray_GetCurrentRequest.

    // Branches: null slot (return -1 without calling) or a stream buffer (call and pass its
    // result through).
    fn array_get_current_request_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_b150);
        let this = DATA + 0x20000;
        let array = DATA + 0x21000;
        fill(c, &mut r, this, 8);
        c.bus.write32(this + STREAM_ARRAY_INSTANCES, array);
        let i = seed % 4;
        for k in 0..4u32 {
            let empty = (seed + k) % 3 == 0;
            c.bus.write32(
                array + 4 * k,
                if empty { 0 } else { DATA + 0x22000 + 0x40 * k },
            );
            fill(c, &mut r, DATA + 0x22000 + 0x40 * k, 0x10);
        }
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(i);
    }

    #[test]
    fn stream_array_get_current_request_boundary() {
        fakes::boundary(new_sa_get_current_request, 200, &|c, seed| {
            c.pc = 0x002a_b150;
            array_get_current_request_fixture(c, seed)
        });
    }

    // --- StreamBuffer_SetPitch.

    // Branches: none; lock, pitchmult(handle, pitch), unlock.
    fn set_pitch_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_9f38);
        let this = DATA + 0x20000;
        fill(c, &mut r, this, 0x10);
        c.bus.write32(this + STREAM_M_HANDLE, r.next_u32());
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(r.next_u32() | 1);
    }

    #[test]
    fn stream_buffer_set_pitch_boundary() {
        fakes::boundary(a_stream_buffer_set_pitch, 64, &|c, seed| {
            c.pc = 0x002a_9f38;
            set_pitch_fixture(c, seed)
        });
    }

    // --- StreamBuffer_Queue. --------------------------------------------------------------------

    /// Without a big file; with one and a name it has at each place, or does not have, or null. The
    /// arguments the driver gets unchanged have random upper halves.
    #[test]
    fn stream_buffer_queue_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a320,
            table: TYPED,
            seeds: 120,
            unwind_seeds: 24,
            fixture: |c, r, s, seed| {
                driver_fakes::stream_buffer(c, r, s, 0, 0);
                let shape = seed % (BIG_ENTRIES + 2);
                let name = driver_fakes::big_file(c, r, shape);
                let big_file = if shape > BIG_ENTRIES { 0 } else { OTHER };
                c.bus.write32(OBJECT + STREAM_M_BIG_HEADER, big_file);
                c.g[A1][0] = driver_fakes::rand64(r);
                // Without a name the lookup takes the first entry.
                c.g[A2][0] = if seed % 10 == 9 {
                    0
                } else {
                    driver_fakes::pointer(r, name)
                };
                c.g[A3][0] = driver_fakes::rand64(r);
            },
            exits: &[(&[SNDSTRM_QUEUE], None)],
            kept: &[],
            watch: &[],
        });
    }

    // --- StreamArray_Queue.

    // Branches: null slot (return -1 without calling) or a stream buffer (queue hold/buf/off
    // on it and pass its result through).
    fn array_queue_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_ad78);
        let this = DATA + 0x20000;
        let array = DATA + 0x21000;
        fill(c, &mut r, this, 8);
        c.bus.write32(this + STREAM_ARRAY_INSTANCES, array);
        let i = seed % 4;
        for k in 0..4u32 {
            let empty = (seed + k) % 3 == 0;
            let entry = DATA + 0x22000 + 0x40 * k;
            c.bus.write32(array + 4 * k, if empty { 0 } else { entry });
            fill(c, &mut r, entry, 0x20);
            c.bus.write32(entry + STREAM_M_BIG_HEADER, 0);
        }
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(i);
        c.g[A2][0] = sx(r.next_u32() | 1);
        c.g[A3][0] = sx(DATA + 0x23000);
        c.g[T0][0] = sx(r.next_u32() | 1);
    }

    #[test]
    fn stream_array_queue_boundary() {
        fakes::boundary(new_sa_queue, 200, &|c, seed| {
            c.pc = 0x002a_ad78;
            array_queue_fixture(c, seed)
        });
    }

    // --- SoundRequest_SetStream.

    // Branches: none; store the id, copy name (the strcpy fake), store the offset.
    fn sound_request_set_stream_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_bcf8);
        let req = DATA + 0x20000;
        let src = DATA + 0x21000;
        fill(c, &mut r, req, 0x30);
        // Up to the bytes before the offset, over it, and into the flag after it.
        let n = match seed % 5 {
            0 => 31,
            1 => 63,
            2 => 64,
            3 => 68,
            _ => 1 + r.next_u32() % (NAME_ROOM - 1),
        };
        for k in 0..n {
            c.bus.write8(src + k, 1 + (r.next_u32() % 0x7e) as u8);
        }
        for k in n..n + 48 {
            c.bus.write8(src + k, 0);
        }
        adopt_stale::<BankMonitorInstance>(c, req);
        c.g[A0][0] = sx(req);
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = sx(src);
        c.g[A3][0] = sx(r.next_u32());
    }

    #[test]
    fn sound_request_set_stream_boundary() {
        fakes::boundary(a_sound_request_set_stream, 100, &|c, seed| {
            c.pc = 0x002a_bcf8;
            sound_request_set_stream_fixture(c, seed)
        });
    }

    #[test]
    #[should_panic(expected = "overruns its 172 bytes")]
    fn sound_request_set_stream_halts_on_a_name_past_the_slot() {
        crate::driver_fakes::run_typed(0x002a_bcf8, a_sound_request_set_stream, |c, _, _| {
            sound_request_set_stream_fixture(c, 0);
            for k in 0..NAME_ROOM {
                c.bus.write8(DATA + 0x21000 + k, b'a');
            }
        });
    }

    // --- SpeechSystem_ClearPrebufferCallback.

    // Branches: none; SNDSTRM_SetPrebuffer(s+0x1c, 0), return 1.
    fn speech_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_b1a0);
        let stream = DATA + 0x20000;
        fill(c, &mut r, stream, 0x10);
        c.bus.write32(stream + MONITOR_DATA1, r.next_u32() | 1);
        c.g[A0][0] = sx(r.next_u32());
        c.g[A1][0] = sx(stream);
    }

    #[test]
    fn speech_system_clear_prebuffer_callback_boundary() {
        fakes::boundary(new_speech_clear, 64, &|c, seed| {
            c.pc = 0x002a_b1a0;
            speech_fixture(c, seed)
        });
    }

    // --- StreamBuffer_ctor.

    // Branches: no volume control (skip the rescale) and a volume control with the base
    // volume * control product >= 127 (clamped 127), < 0 (clamped 0) or 0..=126 (truncated);
    // the descriptor byte takes the 127 branch and the in-range branch.  The `< 0` descriptor
    // branch is unreachable because the preceding store always clamps to 0..127.
    fn ctor_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_99d8);
        let this = DATA + 0x20000;
        let p = DATA + 0x21000;
        let ctl_ptrs = DATA + 0x22000;
        let base_vols = DATA + 0x22100;
        let current = DATA + 0x22200;
        let ctl_cells = DATA + 0x22300;
        fill(c, &mut r, this, 0x30);
        fill(c, &mut r, p, 0x20);
        fill(c, &mut r, current, 0x20);
        fill(c, &mut r, base_vols, 0x10);
        fill(c, &mut r, ctl_ptrs, 0x10);
        fill(c, &mut r, ctl_cells, 0x10);
        let inst = r.next_u32() % 4;
        c.bus.write32(p + PLAY_INST, inst);
        c.bus.write32(p + PLAY_CURRENT, current);
        c.bus.write32(p + PLAY_BASE_VOL, base_vols);
        c.bus.write32(p + PLAY_VOL_CONTROL, ctl_ptrs);
        let null_ctl = seed % 4 == 0;
        for i in 0..4u32 {
            let ctl = if i == inst && null_ctl {
                0
            } else {
                ctl_cells + 4 * i
            };
            c.bus.write32(ctl_ptrs + 4 * i, ctl);
            let cbits = match r.next_u32() % 8 {
                0 => 0u32,
                1 => 0xbf00_0000,
                2 => 0x3f00_0000,
                3 => 0x4000_0000,
                4 => 0x4120_0000,
                5 => 0x8000_0000,
                6 => 0xc000_0000,
                _ => r.edge_f32(),
            };
            c.bus.write32(ctl_cells + 4 * i, cbits);
            let vol = match r.next_u32() % 4 {
                0 => r.next_u32(),
                1 => 126 + r.next_u32() % 4,
                2 => (r.next_u32() % 400).wrapping_sub(100),
                _ => r.next_u32() % 300,
            };
            c.bus.write32(base_vols + 4 * i, vol);
        }
        if !null_ctl {
            let cbits = match (seed / 4) % 6 {
                0 => 0x3f00_0000u32,
                1 => 0x4000_0000,
                2 => 0xbf80_0000,
                3 => 0xbf00_0000,
                4 => 0x4120_0000,
                _ => 0xc000_0000,
            };
            let vol = match (seed / 24) % 4 {
                0 => 100u32,
                1 => 300,
                2 => 0xffff_ffce, // -50
                _ => r.next_u32(),
            };
            c.bus.write32(ctl_cells + 4 * inst, cbits);
            c.bus.write32(base_vols + 4 * inst, vol);
        }
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(p);
        c.g[A2][0] = sx(r.next_u32() | 1);
        c.g[A3][0] = sx(r.next_u32() % 0x400);
        c.g[T0][0] = sx(r.next_u32());
        // About half the seeds: the volume control is an applied volume of the live audio
        // system (its block made stale), with the same value.
        if !null_ctl && seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            let audio = DATA + 0x40000;
            let at = audio + 0x62bc + 0x10 * (seed / 2 % 11) + 0xc;
            let cbits = c.bus.read32(ctl_cells + 4 * inst);
            c.bus.write32(ctl_ptrs + 4 * inst, at);
            c.bus.write32(at, cbits);
            c.bus.write32(
                crate::difftest::GAME_GP + ssx3_game_base::audio::GP_SSX_AUDIO as u32,
                audio,
            );
            crate::difftest::adopt_stale::<SsxAudio>(c, audio);
        }
    }

    #[test]
    fn stream_buffer_ctor_boundary() {
        fakes::boundary(new_sb_ctor, 240, &|c, seed| {
            c.pc = 0x002a_99d8;
            ctor_fixture(c, seed)
        });
    }

    // --- StreamBuffer_Stop.

    // Branches: none; SNDSTRM_purge(self->mHandle).
    fn stop_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x2a_a408);
        let this = DATA + 0x20000;
        fill(c, &mut r, this, 0x20);
        c.bus.write32(this + STREAM_M_HANDLE, r.next_u32());
        c.g[A0][0] = sx(this);
    }

    #[test]
    fn stream_buffer_stop_boundary() {
        fakes::boundary(a_stream_buffer_stop, 64, &|c, seed| {
            c.pc = 0x002a_a408;
            stop_fixture(c, seed)
        });
    }
}
