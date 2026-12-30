//! `soundsys_2` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-2`): the attached
//! object-loop stop walk, the hit-boost timer, the rail-change and loop-effect pushes, the
//! speech gates (bonus trick, mission abort, rider loops, DJ/PA/arcade speech, character
//! speech/voice masks, grunt banks, rider-say callbacks and the script rider-speech handlers).
//!
//! The audio system, its sound root and bank manager/monitor, the rider fields, the push
//! stack/queue tables and the music-system vtable stay in guest RAM at their game addresses and
//! layout because other areas and register-level callees still read them, through named offsets
//! below. Calls to every other function stay `gcall`/`call_full` by address so the call logs
//! match the old bodies'. The 24-byte play-option template copy is kept as the old unaligned
//! `ldl`/`ldr` then `sdl`/`sdr` load-all-before-store-all pairing (`Addr::read_u64_unaligned`,
//! `Addr::write_u64_unaligned`), and the 64-bit echo period is read from the image at
//! 0x4a3678 and passed full-width in `a2`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the stale
//! argument registers the old bodies leave behind for callees that do not read them, the `v0`
//! leftovers of void functions, and the FPU scratch registers (`f1`/`f20`).

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SsxAudio, audio_of, audio_vbase, read_audio, with_audio,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, ai_table_word, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const ADD_TIMER: u32 = 0x002a_dca0;
const RIDER_SAY_20B9: u32 = 0x002a_1400;
const SPEECH_SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const CHARACTER_TO_SPEECH_MASK: u32 = 0x0029_f2b0;
const RIDER_SAY_20D3: u32 = 0x002a_1138;
const RIDER_SAY_20D4: u32 = 0x002a_1280;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXAudioSystem`: the bank manager's virtual-base word (`+0`, read with `audio_vbase`), the
/// push-bank/push-sample arrays (`+4`, `+8`), the stream system's virtual-base word (`+0x118`,
/// the `cMusicSys` subobject whose stream system's first word names the bank manager, read with
/// `audio_vbase`/`vbase`; `OnMissionAbort` uses its address as the music system), the loop-effect
/// armed flag and handle (`+0x6c74`, `+0x5fc4`/`+0x5fc8`), the wipeout-reset flags
/// (`+0x5fd0`/`+0x5fd4`), the lifecycle speech counters (`+0x59e0`/`+0x59e4`), the music-system
/// vtable pointer (`+0x5558`), the speech-system subobject (`+0x5560`) and the current speech
/// category (`+0x5738`).
const AUDIO_SND_ROOT: u32 = 0x118;
#[cfg(test)]
const AUDIO_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_MUSIC_VPTR: u32 = 0x5558;
const AUDIO_SPEECH_SYS: u32 = 0x5560;
#[cfg(test)]
const SPEECH_CATEGORY: u32 = 0x5738;
#[cfg(test)]
const LOOP_HANDLE: u32 = 0x5fc8;
#[cfg(test)]
const LOOP_ACTIVE: u32 = 0x5fc4;
#[cfg(test)]
const WIPEOUT_ABORTED: u32 = 0x5fd4;
#[cfg(test)]
const WIPEOUT_ABORT_PENDING: u32 = 0x5fd0;
#[cfg(test)]
const RIDER_LOOP_HANDLE: u32 = 0x59e0;
#[cfg(test)]
const RIDER_LOOP_COUNT: u32 = 0x59e4;
#[cfg(test)]
const LOOP_SFX_ARMED: u32 = 0x6c74;
/// `mCallback` of the play options, and `mLastWipeoutRecoverPercent`, for a slot past their arrays.
const OPTS_CALLBACK: u32 = 0x6eb0;
const LAST_WIPEOUT_RECOVER: u32 = 0x6080;
/// The attached object-loop slots.
const OBJECT_SLOTS: usize = 30;

/// The bank manager / monitor layout (the old bodies address the manager pointer `mgr` at
/// `+0x1d8` of the monitor: push template `+0x1dc`, push count `+0x1f4`, record array `+0x1f8`,
/// inline handle array `+0x1fc`, table pointers at `+0x20c`..`+0x25c`, gains array `+0x214`).
const MONITOR_OFFSET: u32 = 0x1d8;
#[cfg(test)]
const PUSH_COUNT: u32 = 0x1f4;
#[cfg(test)]
const PUSH_RECORDS: u32 = 0x1f8;
const PUSH_TEMPLATE: u32 = 0x1dc;
const PUSH_HANDLES: u32 = 0x1fc;
const PUSH_RECORD_SIZE: u32 = 0x18;
#[cfg(test)]
const PUSH_GAIN_PTR: u32 = 0x214;

const OBJECT_ACTIVE: u32 = 1;

/// The 64-bit echo period in the image.
const ECHO_PERIOD: u32 = 0x004a_3678;

/// The speech post-hook pointer in `gp`.
const GP_SPEECH_POST_HOOK: u32 = 0x173c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Call `f` with full-width values in the eight argument registers a0..a3, t0..t3; its `v0` low
/// word. Used where an argument is a full 64-bit value or a log lane is forwarded wide.
fn call_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(&regs))?.word())
}

/// `cSndPlayOpts::mInst` of the audio system at `a`: the play-option slot being filled.
fn push_count(c: &mut Cpu, a: u32) -> u32 {
    read_audio(c, a, |s| s.opts_inst) as u32
}

/// One word-table store of the inlined play-option push: `table[count] = value` (or `+extra`),
/// reading the count and table base from the audio system `a` each time as the old body does.
fn push_store(
    c: &mut Cpu,
    a: u32,
    table: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = push_count(c, a);
    let base = read_audio(c, a, table);
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The shared tail of the inlined push-and-play sequence in `SSXAudioSystem_PlayRailChangeSound`
/// and `SSXAudioSystem_StartLoopSfx`: bump the monitor's push count, copy the 24-byte play-option
/// template into the new record, zero the record's side tables, call `memset` on its 8-byte slot,
/// store the pan/volume fields, record the bank/sample words and the channel gain pointer, then
/// play the pushed sound and return its handle.
fn push_and_play(c: &mut Cpu, this: u32, bank: u32, sample: u32, channel: u32) -> R<u32> {
    let mgr = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let a = audio_of(mgr, BANK_MANAGER);
    let bumped = push_count(c, a).wrapping_add(1);
    with_audio(c, a, |s| s.opts_inst = bumped as i32);
    let count = push_count(c, a);
    let records = read_audio(c, a, |s| s.opts_current);
    let dest = records.wrapping_add(count.wrapping_mul(PUSH_RECORD_SIZE));
    // Load the whole 24-byte template before storing any of it (old ldl/ldr then sdl/sdr pairs).
    let w0 = Addr(mgr.wrapping_add(PUSH_TEMPLATE)).read_u64_unaligned(c);
    let w1 = Addr(mgr.wrapping_add(PUSH_TEMPLATE + 8)).read_u64_unaligned(c);
    let w2 = Addr(mgr.wrapping_add(PUSH_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, w0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dest.wrapping_add(16)).write_u64_unaligned(c, w2);
    // Inline handle array entry (`mPosition[count]`) = 0.
    let count = push_count(c, a);
    if count < 4 {
        with_audio(c, a, |s| s.opts_position[count as usize] = 0);
    } else {
        let handle_at = mgr
            .wrapping_add(count.wrapping_shl(2))
            .wrapping_add(PUSH_HANDLES);
        wr32(c, handle_at, 0);
    }
    // Table 0x34 (positions) entry = 0.
    let count = push_count(c, a);
    let t34 = read_audio(c, a, |s| s.opts_pos_static);
    wr32(c, t34.wrapping_add(count.wrapping_shl(2)), 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count_a = push_count(c, a);
    let count_b = push_count(c, a);
    let record = read_audio(c, a, |s| s.opts_current);
    let idx4 = count_a.wrapping_shl(2);
    let rec_off = count_b.wrapping_mul(PUSH_RECORD_SIZE);
    let t38 = read_audio(c, a, |s| s.opts_base_vol);
    let first = c.lb(record.wrapping_add(rec_off)) as u32;
    wr32(c, t38.wrapping_add(idx4), first);
    // Table 0x3c entry = 0.
    let count = push_count(c, a);
    let t3c = read_audio(c, a, |s| s.opts_vol_control);
    wr32(c, t3c.wrapping_add(count.wrapping_shl(2)), 0);
    // memset(&mCallback[count], 0, 8): the callee clears the member pointer in the audio system.
    let count = push_count(c, a);
    let slot = a
        .wrapping_add(OPTS_CALLBACK)
        .wrapping_add(count.wrapping_shl(3));
    c.lend_at(&[slot], |c| ssx3_game_libc::mem::call_memset(c, slot, 0, 8))?;
    // Zero the remaining entries (the old compiler order).
    let zeroed: [fn(&SsxAudio) -> u32; 4] = [
        |s| s.opts_ptr,
        |s| s.opts_viewport,
        |s| s.opts_vanish,
        |s| s.opts_radius,
    ];
    for table in zeroed {
        push_store(c, a, table, 2, 0, 0);
    }
    // Table 0x70 (16-byte records): [1]=0, [0]=100, [2]=90, [3]=50.
    push_store(c, a, |s| s.opts_delay, 4, 4, 0);
    push_store(c, a, |s| s.opts_delay, 4, 0, 0x64);
    push_store(c, a, |s| s.opts_delay, 4, 8, 0x5a);
    push_store(c, a, |s| s.opts_delay, 4, 0xc, 0x32);
    push_store(c, a, |s| s.opts_external_vol, 2, 0, 0);
    push_store(c, a, |s| s.opts_two_player_pan, 2, 0, 0);
    push_store(c, a, |s| s.opts_two_player_side, 2, 0, 0);
    push_store(c, a, |s| s.opts_map_to_max_vol, 2, 0, 0x7f);
    push_store(c, a, |s| s.opts_close_on_end, 2, 0, 1);
    // pushBank[count] and pushSample[count].
    let mgr_now = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let bank_base = read_audio(c, this, |s| s.bank_sys_bank);
    let count = push_count(c, audio_of(mgr_now, BANK_MANAGER));
    wr32(c, bank_base.wrapping_add(count.wrapping_shl(2)), bank);
    let mgr_now = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let sample_base = read_audio(c, this, |s| s.bank_sys_patch);
    let count = push_count(c, audio_of(mgr_now, BANK_MANAGER));
    wr32(c, sample_base.wrapping_add(count.wrapping_shl(2)), sample);
    // Refresh the entry's gain pointer (channel gain lookup, then the monitor's gains table).
    let snd_root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, this, channel, 0)?;
    let now = audio_of(vbase(c, snd_root), BANK_MANAGER);
    let count = push_count(c, now);
    let gains = read_audio(c, now, |s| s.opts_vol_control);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain);
    crate::soundsys_15::call_audio_play_pushed_sound(c, this)
}

// --- Functions. --------------------------------------------------------------------------------

/// `void SSXAudioSystem_StopAllObjectLoops(SSXAudioSystem* self)` (0x2980b0): walk the 30
/// attached object-loop slots and stop every active one (handle at `+0x24`, monitor at
/// `** 0x118 + 0x1d8`, argument `a2 = 1`, `f12 = 0`), clearing its active word.
pub fn stop_all_object_loops(c: &mut Cpu, this: u32) -> R<()> {
    let mut slot = 0;
    let mut active = read_audio(c, this, |a| a.attached_sounds[slot].used) as u32;
    loop {
        if active == OBJECT_ACTIVE {
            let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
            let handle = read_audio(c, this, |a| a.attached_sounds[slot].handle) as u32;
            let monitor = vbase(c, root).wrapping_add(MONITOR_OFFSET);
            crate::bank_lookup::call_bank_monitor_stop_handle(c, monitor, handle, 1, 0)?;
            with_audio(c, this, |a| a.attached_sounds[slot].used = 0);
        }
        slot += 1;
        if slot >= OBJECT_SLOTS {
            break;
        }
        active = read_audio(c, this, |a| a.attached_sounds[slot].used) as u32;
        if event_due(c) {
            deliver_event_here(c, 0x0029_80e0);
        }
    }
    Ok(())
}

/// `void SSXAudioSystem_PlayHitBoostSound(SSXAudioSystem* self, Rider* rider)` (0x298d00):
/// for a human local rider (`+0x874` nonzero and `+0x87c` nonzero), look up channel 9's gain
/// pointer and arm the 250 ms boost timer with the 64-bit echo period and `t1 = 0x72`,
/// `t2 = 0x7f`.
pub fn play_hit_boost_sound(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    let (human, local) = read_rider(c, rider, |x| (x.is_human != 0, x.is_local != 0));
    let local = human && local;
    if local {
        let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let monitor = vbase(c, root).wrapping_add(MONITOR_OFFSET);
        let gain = crate::audio_update::call_get_channel_gain_ptr(c, this, 9, 0)?;
        let echo = Addr(ECHO_PERIOD).read_u64_unaligned(c);
        call_full(
            c,
            ADD_TIMER,
            [sx(monitor), 0xfa, echo, sx(gain), 0, 0x72, 0x7f, 0],
        )?;
    }
    Ok(())
}

/// `void SSXAudioSystem_PlayRailChangeSound(SSXAudioSystem* self, Rider* rider)` (0x299b70):
/// outside replays, for a human local rider, push sample 0x6c of bank 0 with volume/pan
/// 100/90/50/127 through channel 9 and play it.
pub fn play_rail_change_sound(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    if crate::audio_update::call_is_replay_playing(c)? != 0 {
        return Ok(());
    }
    let (human, local) = read_rider(c, rider, |x| (x.is_human != 0, x.is_local != 0));
    let local = human && local;
    if local {
        push_and_play(c, this, 0, 0x6c, 9)?;
    }
    Ok(())
}

/// `void SSXAudioSystem_OnBonusTrick(SSXAudioSystem* self, Rider* rider)` (0x29b7e0): for a
/// human local rider, play arcade speech line 8.
pub fn on_bonus_trick(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    let (human, local) = read_rider(c, rider, |x| (x.is_human != 0, x.is_local != 0));
    let local = human && local;
    if local {
        crate::soundsys_34::call_ssx_audio_system_arcade_say_2133(c, this, rider, 8)?;
    }
    Ok(())
}

/// `void SSXAudioSystem_StartLoopSfx(SSXAudioSystem* self)` (0x29d370): when a loop effect is
/// armed (`+0x6c74`), push sample 0 of bank 9 through channel 5, play it and store its handle at
/// `+0x5fc8`; always mark the loop active (`+0x5fc4 = 1`).
pub fn start_loop_sfx(c: &mut Cpu, this: u32) -> R<()> {
    if read_audio(c, this, |a| a.track_bank_loaded[1]) != 0 {
        let handle = push_and_play(c, this, 9, 0, 5)?;
        with_audio(c, this, |a| a.tone_handle = handle as i32);
    }
    with_audio(c, this, |a| a.playing_tone = 1);
    Ok(())
}

/// `void SSXAudioSystem_StopLoopSfx(SSXAudioSystem* self)` (0x29d678): when the loop effect is
/// active, stop its handle when non-negative and clear the handle to -1, then clear the active
/// flag. The stop's fade is the caller's `f12`, passed through untouched.
pub fn stop_loop_sfx(c: &mut Cpu, this: u32) -> R<()> {
    let fade = FpuF32(c.f[12]);
    stop_loop_sfx_args(c, this, fade)
}

/// [`stop_loop_sfx`] with the caller's `f12` (the stop's fade) as `fade`.
fn stop_loop_sfx_args(c: &mut Cpu, this: u32, fade: FpuF32) -> R<()> {
    if read_audio(c, this, |a| a.playing_tone) != 0 {
        let handle = read_audio(c, this, |a| a.tone_handle) as u32;
        if (handle as i32) >= 0 {
            let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
            let monitor = vbase(c, root).wrapping_add(MONITOR_OFFSET);
            crate::bank_lookup::call_bank_monitor_stop_handle(c, monitor, handle, 1, fade.0)?;
            with_audio(c, this, |a| a.tone_handle = -1);
        }
        with_audio(c, this, |a| a.playing_tone = 0);
    }
    Ok(())
}

/// `void SSXAudioSystem_OnMissionAbort(SSXAudioSystem* self, int flag)` (0x29dbb0): when the
/// abort is armed (`+0x5fd4`), play frontend sound 0xe if no flag was given, stop both wipeout
/// loops (for the race manager's rider before and after), stop the trick-meter sound, invoke
/// the music-system vtable slot 0x20 with `(this + 0x118, 0x27, this + 0x118)`, and clear the
/// abort words.
pub fn on_mission_abort(c: &mut Cpu, this: u32, flag: u64) -> R<()> {
    if read_audio(c, this, |a| a.in_big_challenge) == 0 {
        return Ok(());
    }
    if flag == 0 {
        crate::soundsys_26::call_ssx_audio_system_play_fe_sound(c, this, 0xe)?;
    }
    let race = crate::audio_update::call_get_race_man(c)?;
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop(c, rider)?;
    let race = crate::audio_update::call_get_race_man(c)?;
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop_2(c, rider)?;
    crate::rider_events::call_stop_trick_meter_sound(c, this, 0)?;
    let vt = rd32(c, this.wrapping_add(AUDIO_MUSIC_VPTR));
    let obj = this.wrapping_add(AUDIO_SND_ROOT);
    let delta = c.lh(vt.wrapping_add(0x20)) as u32;
    let target = rd32(c, vt.wrapping_add(0x24));
    let method_this = obj.wrapping_add(delta);
    gcall(c, target, [method_this, 0x27, obj])?;
    with_audio(c, this, |a| {
        a.in_big_challenge = 0;
        a.cur_big_challenge_type = 0;
    });
    Ok(())
}

/// `void SSXAudioSystem_ResetWipeoutSfx(SSXAudioSystem* self, void* rider)` (0x29e578):
/// clear the per-voice wipeout flag at `self + 4 * *(rider + 0x870) + 0x6080`.
pub fn reset_wipeout_sfx(c: &mut Cpu, this: u32, rider: u32) {
    let voice = read_rider(c, rider, |x| x.view_index as u32);
    if voice < 2 {
        with_audio(c, this, |a| {
            a.last_wipeout_recover_percent[voice as usize] = 0.0;
        });
    } else {
        // A view past the two players (an AI rider's -1) lands beside the array, in the audio
        // system's own words: lend them.
        let at = this
            .wrapping_add(voice.wrapping_shl(2))
            .wrapping_add(LAST_WIPEOUT_RECOVER);
        c.lend_at(&[at], |c| wr32(c, at, 0));
    }
}

/// `void SSXAudioSystem_StopRiderLoops(SSXAudioSystem* self)` (0x29ed18): stop the two wipeout
/// loops for the race manager's rider, stop the trick-meter sound, and when the rider loop count
/// at `+0x59e4` is positive, stop the handle at `+0x59e0` (`a2 = 1`, `f12 = 0`) and clear the
/// count.
pub fn stop_rider_loops(c: &mut Cpu, this: u32) -> R<()> {
    let race = crate::audio_update::call_get_race_man(c)?;
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop(c, rider)?;
    let race = crate::audio_update::call_get_race_man(c)?;
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop_2(c, rider)?;
    crate::rider_events::call_stop_trick_meter_sound(c, this, 0)?;
    let count = read_audio(c, this, |a| a.turbo_ref) as u32;
    if (count as i32) > 0 {
        let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let handle = read_audio(c, this, |a| a.turbo_handle) as u32;
        let monitor = vbase(c, root).wrapping_add(MONITOR_OFFSET);
        crate::bank_lookup::call_bank_monitor_stop_handle(c, monitor, handle, 1, 0)?;
        with_audio(c, this, |a| a.turbo_ref = 0);
    }
    Ok(())
}

/// `int SSXAudioSystem_GetCurrentSpeechCategory(SSXAudioSystem* self, bool clear)` (0x29f088):
/// -1 when `clear` is non-zero (full 64-bit), else the category word at `+0x5738`.
pub fn get_current_speech_category(c: &mut Cpu, this: u32, flag: u64) -> u32 {
    if flag != 0 {
        u32::MAX
    } else {
        read_audio(c, this, |a| a.speech_volume_id) as u32
    }
}

/// `int SSXAudioSystem_IsDJSpeechOn(SSXAudioSystem* self)` (0x29f0d8): 0 during replays or
/// when channel 2's volume is zero, else 1.
pub fn is_dj_speech_on(c: &mut Cpu, this: u32) -> R<u32> {
    if crate::audio_update::call_is_replay_playing(c)? != 0 {
        return Ok(0);
    }
    let _ = crate::soundsys::call_ssx_audio_system_get_channel_volume(c, this, 2)?;
    Ok(if FpuF32(c.f[0]).eq_s(FpuF32::ZERO) {
        0
    } else {
        1
    })
}

/// `int Audio_IsPASpeechOn(SSXAudioSystem* self)` (0x29f128): 1 when PA speech channel 3's
/// volume is non-zero, else 0.
pub fn audio_is_pa_speech_on(c: &mut Cpu, this: u32) -> R<u32> {
    let _ = crate::soundsys::call_ssx_audio_system_get_channel_volume(c, this, 3)?;
    Ok(if FpuF32(c.f[0]).eq_s(FpuF32::ZERO) {
        0
    } else {
        1
    })
}

/// `int Audio_IsArcadeSpeechOn(SSXAudioSystem* self)` (0x29f160): 1 when arcade speech channel
/// 0xa's volume is non-zero, else 0.
pub fn audio_is_arcade_speech_on(c: &mut Cpu, this: u32) -> R<u32> {
    let _ = crate::soundsys::call_ssx_audio_system_get_channel_volume(c, this, 0xa)?;
    Ok(if FpuF32(c.f[0]).eq_s(FpuF32::ZERO) {
        0
    } else {
        1
    })
}

/// `int SSXAudioSystem_CharacterToSpeechMask(u64 character, bool flag)` (0x29f2b0): the speech
/// bit for a character 0..9 when `flag` is zero, else 0.
pub fn character_to_speech_mask(c: &mut Cpu, character: u64, flag: u64) -> u32 {
    let _ = c;
    if flag != 0 || character >= 10 {
        return 0;
    }
    const MASKS: [u32; 10] = [0x4, 0x10, 0x200, 0x2, 0x20, 0x100, 0x1, 0x40, 0x8, 0x80];
    MASKS[character as usize]
}

/// `void SSXAudioSystem_UnloadGruntBanks(SSXAudioSystem* self)` (0x29f5e0): unload the grunt
/// banks 0xe and 0xf through `**self+0x118` (the bank manager), reloading the manager pointer
/// after the first unload.
pub fn unload_grunt_banks(c: &mut Cpu, this: u32) -> R<()> {
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let base = vbase(c, root);
    ssx3_game_fe::menu_audio_control_support::call_unload_bank_adapter(c, base, 0xe)?;
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let base = vbase(c, root);
    ssx3_game_fe::menu_audio_control_support::call_unload_bank_adapter(c, base, 0xf)?;
    Ok(())
}

/// `int SSXAudioSystem_RiderSay20B9Callback(void* ctx, void* arg)` (0x2a1388): read the rider
/// index from `arg + 0x1c`; when non-negative and below the race manager's rider count, select
/// `race->riders[index]` (re-reading the race manager), otherwise use the fallback
/// `race->riders[0]`; say line 0x20b9 and return 1.
pub fn rider_say_20b9_callback(c: &mut Cpu, ctx: u32, arg: u32) -> R<u32> {
    let index = rd32(c, arg.wrapping_add(0x1c));
    let (race, slot) = if (index as i32) >= 0 {
        let first = crate::audio_update::call_get_race_man(c)?;
        let count = c.read_object::<Ai, _>(first, |a| a.riders_allocated);
        if (index as i32) < count {
            let second = crate::audio_update::call_get_race_man(c)?;
            (second, index)
        } else {
            (crate::audio_update::call_get_race_man(c)?, 0)
        }
    } else {
        (crate::audio_update::call_get_race_man(c)?, 0)
    };
    let rider = ai_table_word(c, race, slot);
    crate::soundsys_33::call_ssxaudio_rider_say_20b9(c, ctx, rider)?;
    Ok(1)
}

/// `void SSXAudioSystem_RiderSay20BD(SSXAudioSystem* self, u64 rider)` (0x2a1778): when speech
/// is on, the first speech instance is ready and an event context is accepted for line 0x20bd,
/// look up the speech mask for `rider`, make the line id and call the speech post-hook pointer
/// at `gp + 0x173c` with `(id, 1, mask)`.
pub fn rider_say_20bd(c: &mut Cpu, this: u32, arg: u64) -> R<()> {
    if crate::soundsys_12::call_ssx_audio_system_is_speech_volume_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(AUDIO_SPEECH_SYS);
    if crate::bankmonitor_5::call_speech_system_is_instance_ready(c, speech, 0)? == 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let accepted = call_full(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        [sx(speech), 0, 0x20bd, 0, arg, 0, 1, 0],
    )?;
    if accepted == 0 {
        return Ok(());
    }
    let mask = call_full(c, CHARACTER_TO_SPEECH_MASK, [arg, 0, 0, 0, 0, 0, 0, 0])?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20bd)?;
    let post = rd32(c, gp(c).wrapping_add(GP_SPEECH_POST_HOOK));
    gcall(c, post, [id, 1, mask])?;
    Ok(())
}

/// `int SSXAudioSystem_OnScriptRiderSpeech2(SSXAudioSystem* self, u64 kind, u64 arg)`
/// (0x2a1b58): when `kind` is exactly 2, say line 0x20b9 with `arg` and return 1, else 0.
pub fn on_script_rider_speech2(c: &mut Cpu, this: u32, kind: u64, arg: u64) -> R<u32> {
    if kind == 2 {
        call_full(c, RIDER_SAY_20B9, [sx(this), arg, 0, 0, 0, 0, 0, 0])?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// `int SSXAudioSystem_OnScriptRiderSpeech01(SSXAudioSystem* self, u64 kind, u64 a2, u64 a3)`
/// (0x2a1b88): `kind` 0 calls `RiderSay20D3(this, a2, a3)`, 1 calls
/// `RiderSay20D4(this, a2, a3)`, anything else does nothing; returns 1 for 0/1 else 0.
pub fn on_script_rider_speech01(c: &mut Cpu, this: u32, kind: u64, a2: u64, a3: u64) -> R<u32> {
    if kind == 0 {
        call_full(c, RIDER_SAY_20D3, [sx(this), a2, a3, 0, 0, 0, 0, 0])?;
        Ok(1)
    } else if kind == 1 {
        call_full(c, RIDER_SAY_20D4, [sx(this), a2, a3, 0, 0, 0, 0, 0])?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// `int SSXAudioSystem_CharacterToVoiceMask(u64 character, bool flag)` (0x2a1da0): the voice
/// bit for a character 0..9 when `flag` is zero, else 0x1000.
pub fn character_to_voice_mask(c: &mut Cpu, character: u64, flag: u64) -> u32 {
    let _ = c;
    if flag != 0 || character >= 10 {
        return 0x1000;
    }
    const MASKS: [u32; 10] = [0x4, 0x10, 0x200, 0x2, 0x20, 0x100, 0x1, 0x80, 0x8, 0x40];
    MASKS[character as usize]
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_stop_all_object_loops(c: &mut Cpu) {
    adapt(c, e_stop_all_object_loops)
}

fn e_stop_all_object_loops(c: &mut Cpu, a: &Args) -> Done {
    stop_all_object_loops(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_play_hit_boost_sound(c: &mut Cpu) {
    adapt(c, e_play_hit_boost_sound)
}

fn e_play_hit_boost_sound(c: &mut Cpu, a: &Args) -> Done {
    play_hit_boost_sound(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_play_rail_change_sound(c: &mut Cpu) {
    adapt(c, e_play_rail_change_sound)
}

fn e_play_rail_change_sound(c: &mut Cpu, a: &Args) -> Done {
    play_rail_change_sound(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_on_bonus_trick(c: &mut Cpu) {
    adapt(c, e_on_bonus_trick)
}

fn e_on_bonus_trick(c: &mut Cpu, a: &Args) -> Done {
    on_bonus_trick(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_start_loop_sfx(c: &mut Cpu) {
    adapt(c, e_start_loop_sfx)
}

fn e_start_loop_sfx(c: &mut Cpu, a: &Args) -> Done {
    start_loop_sfx(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_stop_loop_sfx(c: &mut Cpu) {
    adapt(c, e_stop_loop_sfx)
}

fn e_stop_loop_sfx(c: &mut Cpu, a: &Args) -> Done {
    stop_loop_sfx_args(c, a.w(0), a.f(0))?;
    Ok(Out::VOID)
}

fn a_on_mission_abort(c: &mut Cpu) {
    adapt(c, e_on_mission_abort)
}

fn e_on_mission_abort(c: &mut Cpu, a: &Args) -> Done {
    on_mission_abort(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_reset_wipeout_sfx(c: &mut Cpu) {
    adapt(c, e_reset_wipeout_sfx)
}

fn e_reset_wipeout_sfx(c: &mut Cpu, a: &Args) -> Done {
    reset_wipeout_sfx(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_stop_rider_loops(c: &mut Cpu) {
    adapt(c, e_stop_rider_loops)
}

fn e_stop_rider_loops(c: &mut Cpu, a: &Args) -> Done {
    stop_rider_loops(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_get_current_speech_category(c: &mut Cpu) {
    adapt(c, e_get_current_speech_category)
}

fn e_get_current_speech_category(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_current_speech_category(c, a.w(0), a.d(1))))
}

fn a_is_dj_speech_on(c: &mut Cpu) {
    adapt(c, e_is_dj_speech_on)
}

fn e_is_dj_speech_on(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(is_dj_speech_on(c, a.w(0))?))
}

fn a_audio_is_pa_speech_on(c: &mut Cpu) {
    adapt(c, e_audio_is_pa_speech_on)
}

fn e_audio_is_pa_speech_on(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(audio_is_pa_speech_on(c, a.w(0))?))
}

fn a_audio_is_arcade_speech_on(c: &mut Cpu) {
    adapt(c, e_audio_is_arcade_speech_on)
}

fn e_audio_is_arcade_speech_on(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(audio_is_arcade_speech_on(c, a.w(0))?))
}

fn a_character_to_speech_mask(c: &mut Cpu) {
    adapt(c, e_character_to_speech_mask)
}

fn e_character_to_speech_mask(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(character_to_speech_mask(c, a.d(0), a.d(1))))
}

fn a_unload_grunt_banks(c: &mut Cpu) {
    adapt(c, e_unload_grunt_banks)
}

fn e_unload_grunt_banks(c: &mut Cpu, a: &Args) -> Done {
    unload_grunt_banks(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_say_20b9_callback(c: &mut Cpu) {
    adapt(c, e_rider_say_20b9_callback)
}

fn e_rider_say_20b9_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_say_20b9_callback(c, a.w(0), a.w(1))?))
}

fn a_rider_say_20bd(c: &mut Cpu) {
    adapt(c, e_rider_say_20bd)
}

fn e_rider_say_20bd(c: &mut Cpu, a: &Args) -> Done {
    rider_say_20bd(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_on_script_rider_speech2(c: &mut Cpu) {
    adapt(c, e_on_script_rider_speech2)
}

fn e_on_script_rider_speech2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(on_script_rider_speech2(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_on_script_rider_speech01(c: &mut Cpu) {
    adapt(c, e_on_script_rider_speech01)
}

fn e_on_script_rider_speech01(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(on_script_rider_speech01(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_character_to_voice_mask(c: &mut Cpu) {
    adapt(c, e_character_to_voice_mask)
}

fn e_character_to_voice_mask(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(character_to_voice_mask(c, a.d(1), a.d(2))))
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_UnloadGruntBanks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_grunt_banks(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029f5e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_unload_grunt_banks)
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
        let r = unload_grunt_banks(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopLoopSfx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_loop_sfx(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029d678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_loop_sfx)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = stop_loop_sfx_args(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_OnMissionAbort called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_mission_abort(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029dbb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_mission_abort)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let r = on_mission_abort(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsDJSpeechOn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_dj_speech_on(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029f0d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_dj_speech_on)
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
        let r = is_dj_speech_on(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsPASpeechOn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_is_pa_speech_on(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029f128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_is_pa_speech_on)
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
        let r = audio_is_pa_speech_on(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsArcadeSpeechOn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_is_arcade_speech_on(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029f160;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_is_arcade_speech_on)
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
        let r = audio_is_arcade_speech_on(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopAllObjectLoops called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_all_object_loops(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002980b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_all_object_loops)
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
        let r = stop_all_object_loops(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StopRiderLoops called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_rider_loops(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029ed18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stop_rider_loops)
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
        let r = stop_rider_loops(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StartLoopSfx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_loop_sfx(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029d370;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_loop_sfx)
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
        let r = start_loop_sfx(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_80b0,
        a_stop_all_object_loops,
        "SSXAudioSystem_StopAllObjectLoops",
    ),
    (
        0x0029_8d00,
        a_play_hit_boost_sound,
        "SSXAudioSystem_PlayHitBoostSound",
    ),
    (
        0x0029_9b70,
        a_play_rail_change_sound,
        "SSXAudioSystem_PlayRailChangeSound",
    ),
    (0x0029_b7e0, a_on_bonus_trick, "SSXAudioSystem_OnBonusTrick"),
    (0x0029_d370, a_start_loop_sfx, "SSXAudioSystem_StartLoopSfx"),
    (0x0029_d678, a_stop_loop_sfx, "SSXAudioSystem_StopLoopSfx"),
    (
        0x0029_dbb0,
        a_on_mission_abort,
        "SSXAudioSystem_OnMissionAbort",
    ),
    (
        0x0029_e578,
        a_reset_wipeout_sfx,
        "SSXAudioSystem_ResetWipeoutSfx",
    ),
    (
        0x0029_ed18,
        a_stop_rider_loops,
        "SSXAudioSystem_StopRiderLoops",
    ),
    (
        0x0029_f088,
        a_get_current_speech_category,
        "SSXAudioSystem_GetCurrentSpeechCategory",
    ),
    (
        0x0029_f0d8,
        a_is_dj_speech_on,
        "SSXAudioSystem_IsDJSpeechOn",
    ),
    (
        0x0029_f128,
        a_audio_is_pa_speech_on,
        "SSXAudioSystem_IsPASpeechOn",
    ),
    (
        0x0029_f160,
        a_audio_is_arcade_speech_on,
        "SSXAudioSystem_IsArcadeSpeechOn",
    ),
    (
        0x0029_f2b0,
        a_character_to_speech_mask,
        "SSXAudioSystem_CharacterToSpeechMask",
    ),
    (
        0x0029_f5e0,
        a_unload_grunt_banks,
        "SSXAudioSystem_UnloadGruntBanks",
    ),
    (
        0x002a_1388,
        a_rider_say_20b9_callback,
        "SSXAudioSystem_RiderSay20B9Callback",
    ),
    (0x002a_1778, a_rider_say_20bd, "SSXAudioSystem_RiderSay20BD"),
    (
        0x002a_1b58,
        a_on_script_rider_speech2,
        "SSXAudioSystem_OnScriptRiderSpeech2",
    ),
    (
        0x002a_1b88,
        a_on_script_rider_speech01,
        "SSXAudioSystem_OnScriptRiderSpeech01",
    ),
    (
        0x002a_1da0,
        a_character_to_voice_mask,
        "SSXAudioSystem_CharacterToVoiceMask",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the virtual-base words at `words` (their blocks made stale) on about half the
    /// seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &at in words {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    const RACE_COUNT: u32 = 0x78;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    const RIDER_VOICE: u32 = 0x870;

    const GATE: u32 = DATA + 0x22f0;
    const MAGIC: u32 = 0x5e20_0020;
    const RESULT: u32 = DATA + 0x3f000;
    const CFG: u32 = DATA + 0x3f100;
    const JOURNAL: u32 = DATA + 0x3f200;

    const CFG_GAIN: u32 = 0x00;
    const CFG_PLAY: u32 = 0x04;
    const CFG_REPLAY: u32 = 0x08;
    const CFG_RACE_A: u32 = 0x0c;
    const CFG_RACE_B: u32 = 0x10;
    const CFG_RACE_STATE: u32 = 0x14;
    const CFG_VOLUME: u32 = 0x18;
    const CFG_VOL_ON: u32 = 0x1c;
    const CFG_READY: u32 = 0x20;
    const CFG_SET_OK: u32 = 0x24;
    const CFG_MASK: u32 = 0x28;
    const CFG_ID: u32 = 0x2c;
    const CFG_UNLOAD_MUTATE: u32 = 0x30;
    const CFG_UNLOAD_THIS: u32 = 0x34;
    const CFG_UNLOAD_ROOT: u32 = 0x38;

    // Fixture addresses (all inside DATA + 0x10000 .. DATA + 0x40000).
    const THIS: u32 = DATA + 0x10000;
    const RIDER: u32 = DATA + 0x18000;
    const ARG: u32 = DATA + 0x19000;
    const MGR1: u32 = DATA + 0x1a000;
    const MGR2: u32 = DATA + 0x1a400;
    const SNDROOT: u32 = DATA + 0x1a800;
    const SNDROOT2: u32 = DATA + 0x1a940;
    const PUSHBANK: u32 = DATA + 0x1ac00;
    const PUSHSAMPLE: u32 = DATA + 0x1ac40;
    const RECORDS: u32 = DATA + 0x1b004;
    const TABLES: u32 = DATA + 0x1c000;
    const GAINS: u32 = DATA + 0x1d000;
    const RACE_A: u32 = DATA + 0x1e000;
    const RACE_B: u32 = DATA + 0x1e400;
    const VT: u32 = DATA + 0x1e800;
    const CTX: u32 = DATA + 0x1ec00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn journal_add_timer(c: &mut Cpu) {
        for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            let v = c.g[r][0];
            c.bus.write64(JOURNAL + 8 * i as u32, v);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG + CFG_GAIN);
            answer(c, v)
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            journal_add_timer(c);
            answer(c, 0)
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG + CFG_REPLAY);
            answer(c, v)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| answer(c, 0);
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAY);
            answer(c, v)
        };
        fake_arcade_say s08 OVERRIDE_002A3DE0 f_002a3de0__generated |c| answer(c, 0);
        fake_play_fe s08 OVERRIDE_00294F78 f_00294f78__generated |c| answer(c, 0);
        fake_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let n = c.bus.read32(CFG + CFG_RACE_STATE);
            c.bus.write32(CFG + CFG_RACE_STATE, n.wrapping_add(1));
            let v = if n & 1 == 0 {
                c.bus.read32(CFG + CFG_RACE_A)
            } else {
                c.bus.read32(CFG + CFG_RACE_B)
            };
            answer(c, v)
        };
        fake_stop_wipeout s08 OVERRIDE_00296E20 f_00296e20__generated |c| answer(c, 0);
        fake_stop_wipeout2 s08 OVERRIDE_00297438 f_00297438__generated |c| answer(c, 0);
        fake_stop_trick s08 OVERRIDE_0029B3C0 f_0029b3c0__generated |c| answer(c, 0);
        fake_unload s07 OVERRIDE_0028BCE8 f_0028bce8__generated |c| {
            if c.bus.read32(CFG + CFG_UNLOAD_MUTATE) != 0 {
                let this = c.bus.read32(CFG + CFG_UNLOAD_THIS);
                let root = c.bus.read32(CFG + CFG_UNLOAD_ROOT);
                crate::difftest::store32(c, this.wrapping_add(0x118), root);
            }
            answer(c, 0)
        };
        fake_rider_say_20b9 s08 OVERRIDE_002A1400 f_002a1400__generated |c| answer(c, 0);
        fake_speech_volume_on s08 OVERRIDE_0029F0A0 f_0029f0a0__generated |c| {
            let v = c.bus.read32(CFG + CFG_VOL_ON);
            answer(c, v)
        };
        fake_speech_ready s08 OVERRIDE_002B0E28 f_002b0e28__generated |c| {
            let v = c.bus.read32(CFG + CFG_READY);
            answer(c, v)
        };
        fake_set_event_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            c.bus.write64(JOURNAL + 0x40, c.g[T0][0]);
            c.bus.write64(JOURNAL + 0x48, c.g[T1][0]);
            c.bus.write64(JOURNAL + 0x50, c.g[T2][0]);
            let v = c.bus.read32(CFG + CFG_SET_OK);
            answer(c, v)
        };
        fake_char_to_speech s08 OVERRIDE_0029F2B0 f_0029f2b0__generated |c| {
            let v = c.bus.read32(CFG + CFG_MASK);
            answer(c, v)
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let v = c.bus.read32(CFG + CFG_ID);
            answer(c, v)
        };
        fake_rider_say_20d3 s08 OVERRIDE_002A1138 f_002a1138__generated |c| answer(c, 0);
        fake_rider_say_20d4 s08 OVERRIDE_002A1280 f_002a1280__generated |c| answer(c, 0);
        fake_channel_volume s07 OVERRIDE_00287920 f_00287920__generated |c| {
            c.f[0] = c.bus.read32(CFG + CFG_VOLUME);
            answer(c, 0)
        };
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = base(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = base(c, seed, entry);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn setup_push(c: &mut Cpu, r: &mut Rng, seed: u32, armed: bool) {
        fill(c, r, MGR1, 0x300 / 4);
        fill(c, r, MGR2, 0x300 / 4);
        fill(c, r, PUSHBANK, 0x40 / 4);
        fill(c, r, PUSHSAMPLE, 0x40 / 4);
        fill(c, r, RECORDS, 0x200 / 4);
        fill(c, r, TABLES, 0x400 / 4);
        fill(c, r, GAINS, 0x80 / 4);
        put32(c, MGR1 + PUSH_COUNT, (seed % 3) as u32);
        put32(c, MGR1 + PUSH_RECORDS, RECORDS);
        put32(c, MGR1 + 0x20c, TABLES + 0x000);
        put32(c, MGR1 + 0x210, TABLES + 0x040);
        put32(c, MGR1 + 0x214, TABLES + 0x080);
        put32(c, MGR1 + 0x238, TABLES + 0x0c0);
        put32(c, MGR1 + 0x23c, TABLES + 0x100);
        put32(c, MGR1 + 0x240, TABLES + 0x140);
        put32(c, MGR1 + 0x244, TABLES + 0x180);
        put32(c, MGR1 + 0x248, TABLES + 0x1c0);
        put32(c, MGR1 + 0x24c, TABLES + 0x200);
        put32(c, MGR1 + 0x250, TABLES + 0x240);
        put32(c, MGR1 + 0x254, TABLES + 0x280);
        put32(c, MGR1 + 0x258, TABLES + 0x2c0);
        put32(c, MGR1 + 0x25c, TABLES + 0x300);
        put32(c, MGR2 + PUSH_COUNT, ((seed / 3) % 3) as u32);
        put32(c, MGR2 + PUSH_GAIN_PTR, GAINS);
        put32(c, SNDROOT, MGR2);
        put32(c, THIS, MGR1);
        put32(c, THIS + AUDIO_PUSH_BANK, PUSHBANK);
        put32(c, THIS + AUDIO_PUSH_SAMPLE, PUSHSAMPLE);
        put32(c, THIS + AUDIO_SND_ROOT, SNDROOT);
        put32(c, THIS + LOOP_ACTIVE, r.next_u32());
        put32(c, THIS + LOOP_HANDLE, r.next_u32());
        put32(
            c,
            THIS + LOOP_SFX_ARMED,
            if armed && seed % 3 != 0 { 1 } else { 0 },
        );
        put32(c, CFG + CFG_GAIN, r.next_u32());
        put32(c, CFG + CFG_PLAY, r.next_u32());
        put32(
            c,
            CFG + CFG_REPLAY,
            if seed % 5 == 0 { r.next_u32() | 1 } else { 0 },
        );
        fill(c, r, RIDER, 0x900 / 4);
        put32(c, RIDER + RIDER_HUMAN, (seed % 4 != 0) as u32);
        put32(
            c,
            RIDER + RIDER_LOCAL,
            match seed % 3 {
                0 => 0,
                1 => 0xffff_ffff,
                _ => r.next_u32() | 1,
            },
        );
    }

    fn setup_races(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RACE_A, 0x200 / 4);
        fill(c, r, RACE_B, 0x200 / 4);
        put32(c, CFG + CFG_RACE_A, RACE_A);
        put32(c, CFG + CFG_RACE_B, RACE_B);
        put32(c, CFG + CFG_RACE_STATE, 0);
    }

    fn setup_rider(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, RIDER, 0x900 / 4);
        put32(c, RIDER + RIDER_HUMAN, (seed % 4 != 0) as u32);
        put32(
            c,
            RIDER + RIDER_LOCAL,
            match seed % 3 {
                0 => 0,
                1 => 0xffff_ffff,
                _ => r.next_u32() | 1,
            },
        );
    }

    // --- StopAllObjectLoops. -------------------------------------------------------------------

    // Branches: inactive slots (value != 1), active slots (1 -> StopHandle, clear active) and
    // the loop's back-edge event check (not due in the fixtures). The fixture seeds slot 0..29
    // active words and handle words.
    #[test]
    fn stop_all_object_loops_boundary() {
        run_calls(a_stop_all_object_loops, 0x0029_80b0, 20, &|c, r, seed| {
            fill(c, r, THIS + 0x5a00, 0x5a0 / 4);
            for i in 0..30u32 {
                let at = THIS + 0x5a00 + 0x30 * i;
                let v = if (i + seed) % 4 == 0 {
                    1
                } else if (i + seed) % 7 == 0 {
                    2
                } else {
                    0
                };
                put32(c, at, v);
            }
            put32(c, THIS + AUDIO_SND_ROOT, SNDROOT);
            put32(c, SNDROOT, MGR2);
            put32(c, THIS + 0x5a24, r.next_u32());
            c.g[A0][0] = sx(THIS);
            adopt_vbases(c, seed, &[THIS + AUDIO_SND_ROOT, SNDROOT]);
        });
    }

    // --- PlayHitBoostSound. --------------------------------------------------------------------

    // Branches: rider +0x874 zero (no read of +0x87c, no call); +0x874 nonzero with +0x87c zero
    // (no call); both nonzero (gain lookup on channel 9, 64-bit echo period read, AddTimer with
    // all eight lanes and t0..t3 journaled).
    #[test]
    fn play_hit_boost_sound_boundary() {
        run_calls(a_play_hit_boost_sound, 0x0029_8d00, 20, &|c, r, seed| {
            setup_rider(c, r, seed);
            put32(c, THIS + AUDIO_SND_ROOT, SNDROOT);
            put32(c, SNDROOT, MGR2);
            fill(c, r, MGR2, 0x300 / 4);
            match seed % 4 {
                0 => {
                    put32(c, RIDER + RIDER_HUMAN, 0);
                }
                1 => {
                    put32(c, RIDER + RIDER_HUMAN, 1);
                    put32(c, RIDER + RIDER_LOCAL, 0);
                }
                2 => {
                    put32(c, RIDER + RIDER_HUMAN, 1);
                    put32(c, RIDER + RIDER_LOCAL, 0xffff_ffff);
                }
                _ => {}
            }
            put32(c, CFG + CFG_GAIN, r.next_u32());
            put_words(c, ECHO_PERIOD, &[r.next_u32(), r.next_u32()]);
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(RIDER);
            adopt_vbases(c, seed, &[THIS + AUDIO_SND_ROOT, SNDROOT]);
        });
    }

    // --- PlayRailChangeSound. ------------------------------------------------------------------

    // Branches: replay playing (early return), replay clear with rider inactive (+0x874 zero or
    // +0x87c zero), and the full push: template copy (unaligned source, unaligned destination),
    // handle array zero, tables 0x34/0x38/0x3c, memset, tables 0x60..0x7c, pushBank/pushSample,
    // channel 9 gain lookup, play-pushed store, gain table at the sound root's manager count.
    // The two manager pointers differ in the fixture to catch reading the wrong one.
    #[test]
    fn play_rail_change_sound_boundary() {
        run_calls(a_play_rail_change_sound, 0x0029_9b70, 24, &|c, r, seed| {
            setup_push(c, r, seed, false);
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(RIDER);
            adopt_vbases(c, seed, &[THIS, THIS + AUDIO_SND_ROOT, SNDROOT]);
        });
    }

    // --- OnBonusTrick. -------------------------------------------------------------------------

    // Branches: rider inactive (+0x874/+0x87c zero) -> no call; active -> ArcadeSay(this, rider,
    // 8).
    #[test]
    fn on_bonus_trick_boundary() {
        run_calls(a_on_bonus_trick, 0x0029_b7e0, 32, &|c, r, seed| {
            setup_rider(c, r, seed);
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(RIDER);
        });
    }

    // --- StartLoopSfx. -------------------------------------------------------------------------

    // Branches: unarmed (+0x6c74 zero -> no push, active set to 1); armed -> push sample 0 of
    // bank 9 via channel 5, handle stored at +0x5fc8, active set to 1.
    #[test]
    fn start_loop_sfx_boundary() {
        run_calls(a_start_loop_sfx, 0x0029_d370, 24, &|c, r, seed| {
            setup_push(c, r, seed, true);
            c.g[A0][0] = sx(THIS);
            adopt_vbases(c, seed, &[THIS, THIS + AUDIO_SND_ROOT, SNDROOT]);
        });
    }

    // --- StopLoopSfx. --------------------------------------------------------------------------

    // Branches: inactive (+0x5fc4 zero) -> no call; active with negative handle (0xffffffff,
    // 0x80000000) -> clear active only; active with non-negative handle (0, random) ->
    // StopHandle(monitor, handle, 1) with f12 untouched, handle = -1, active = 0.
    #[test]
    fn stop_loop_sfx_boundary() {
        run_calls(a_stop_loop_sfx, 0x0029_d678, 40, &|c, r, seed| {
            put32(c, THIS + LOOP_ACTIVE, (seed % 5 != 0) as u32);
            let handle = match seed % 4 {
                0 => 0,
                1 => 1 + (r.next_u32() & 0x7fff),
                2 => 0xffff_ffff,
                _ => 0x8000_0000,
            };
            put32(c, THIS + LOOP_HANDLE, handle);
            put32(c, THIS + AUDIO_SND_ROOT, SNDROOT);
            put32(c, SNDROOT, MGR2);
            fill(c, r, MGR2, 0x300 / 4);
            c.g[A0][0] = sx(THIS);
            adopt_vbases(c, seed, &[THIS + AUDIO_SND_ROOT, SNDROOT]);
        });
    }

    // --- OnMissionAbort. -----------------------------------------------------------------------

    // Branches: abort flag +0x5fd4 zero (no calls); nonzero with incoming a1 zero (PlayFESound
    // 0xe), with a1 nonzero including high-word-only; two race-manager calls (alternating
    // fixtures), both wipeout stops, trick-meter stop, music-system vtable slot 0x20 with delta,
    // and the two clears.
    #[test]
    fn on_mission_abort_boundary() {
        run_calls(a_on_mission_abort, 0x0029_dbb0, 32, &|c, r, seed| {
            setup_races(c, r);
            fill(c, r, VT, 0x40 / 4);
            let delta: i16 = match seed % 3 {
                0 => 0,
                1 => 8,
                _ => -4,
            };
            c.bus.write16(VT + 0x20, delta as u16);
            put32(c, VT + 0x24, fakes::FAKE);
            put32(c, THIS + AUDIO_MUSIC_VPTR, VT);
            put32(c, THIS + WIPEOUT_ABORTED, (seed % 4 != 0) as u32);
            put32(c, THIS + WIPEOUT_ABORT_PENDING, r.next_u32());
            c.g[A0][0] = sx(THIS);
            c.g[A3][0] = 0;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 1u64 << 32,
                _ => r.next_u32() as u64,
            };
        });
    }

    // --- ResetWipeoutSfx. ----------------------------------------------------------------------

    // One branch: store 0 at self + 4 * *(rider+0x870) + 0x6080 for several voice indices
    // (including -1/-2) around a randomized fixture word.
    #[test]
    fn reset_wipeout_sfx_boundary() {
        run_leaf(a_reset_wipeout_sfx, 0x0029_e578, 40, &|c, r, seed| {
            fill(c, r, THIS + 0x6070, 0x40 / 4);
            let voice = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 7,
                5 => 0xffff_ffff,
                6 => 0xffff_fffe,
                _ => (r.next_u32() & 7) as i32 as u32,
            };
            put32(c, RIDER + RIDER_VOICE, voice);
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(RIDER);
        });
    }

    // --- StopRiderLoops. -----------------------------------------------------------------------

    // Branches: count +0x59e4 zero, negative or positive; positive calls StopHandle with a2 = 1,
    // f12 = 0 and clears the count. Two alternating race-manager results catch using the same
    // race pointer for both wipeout stops.
    #[test]
    fn stop_rider_loops_boundary() {
        run_calls(a_stop_rider_loops, 0x0029_ed18, 40, &|c, r, seed| {
            setup_races(c, r);
            put32(c, THIS + RIDER_LOOP_HANDLE, r.next_u32());
            let count = match seed % 5 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 0x8000_0000,
                3 => 1,
                _ => 1 + (r.next_u32() % 10),
            };
            put32(c, THIS + RIDER_LOOP_COUNT, count);
            put32(c, THIS + AUDIO_SND_ROOT, SNDROOT);
            put32(c, SNDROOT, MGR2);
            fill(c, r, MGR2, 0x300 / 4);
            c.g[A0][0] = sx(THIS);
            adopt_vbases(c, seed, &[THIS + AUDIO_SND_ROOT, SNDROOT]);
        });
    }

    // --- GetCurrentSpeechCategory. -------------------------------------------------------------

    // Branches: clear flag nonzero (full 64 bits, including high-word-only -> -1); zero -> the
    // word at +0x5738, sign-extended.
    #[test]
    fn get_current_speech_category_boundary() {
        wrapped!(new_get_category, a_get_current_speech_category);
        run_leaf(new_get_category, 0x0029_f088, 40, &|c, r, seed| {
            put32(c, THIS + SPEECH_CATEGORY, r.next_u32());
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 1u64 << 32,
                3 => u64::MAX,
                _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            };
        });
    }

    // --- IsDJSpeechOn / IsPASpeechOn / IsArcadeSpeechOn. ----------------------------------------

    // Branches: replay playing (0 without the channel query) or clear; channel volume exactly
    // zero (+0, -0, denormal) -> 0 or non-zero -> 1. Channel argument is 2 for DJ.
    #[test]
    fn is_dj_speech_on_boundary() {
        wrapped!(new_dj, a_is_dj_speech_on);
        run_calls(new_dj, 0x0029_f0d8, 40, &|c, r, seed| {
            let floats = [
                0u32,
                0x8000_0000,
                0x0000_0001,
                0x3f80_0000,
                0xbf80_0000,
                0x7f7f_ffff,
                0xff80_0000,
                0x7fc0_0000,
            ];
            put32(
                c,
                CFG + CFG_REPLAY,
                if seed % 4 == 0 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, CFG + CFG_VOLUME, floats[seed as usize % floats.len()]);
            let _ = r.next_u32();
            c.g[A0][0] = sx(THIS);
        });
    }

    // Channel 3 volume; zero -> 0, non-zero -> 1.
    #[test]
    fn audio_is_pa_speech_on_boundary() {
        wrapped!(new_pa, a_audio_is_pa_speech_on);
        run_calls(new_pa, 0x0029_f128, 40, &|c, r, seed| {
            let floats = [
                0u32,
                0x8000_0000,
                0x0000_0001,
                0x3f80_0000,
                0xbf80_0000,
                0x7f7f_ffff,
                0xff80_0000,
                0x7fc0_0000,
            ];
            put32(c, CFG + CFG_VOLUME, floats[seed as usize % floats.len()]);
            let _ = r.next_u32();
            c.g[A0][0] = sx(THIS);
        });
    }

    // Channel 0xa volume; zero -> 0, non-zero -> 1.
    #[test]
    fn audio_is_arcade_speech_on_boundary() {
        wrapped!(new_arcade, a_audio_is_arcade_speech_on);
        run_calls(new_arcade, 0x0029_f160, 40, &|c, r, seed| {
            let floats = [
                0u32,
                0x8000_0000,
                0x0000_0001,
                0x3f80_0000,
                0xbf80_0000,
                0x7f7f_ffff,
                0xff80_0000,
                0x7fc0_0000,
            ];
            put32(c, CFG + CFG_VOLUME, floats[seed as usize % floats.len()]);
            let _ = r.next_u32();
            c.g[A0][0] = sx(THIS);
        });
    }

    // --- CharacterToSpeechMask / CharacterToVoiceMask. -----------------------------------------

    // Branches: flag zero/nonzero (including high-word-only), character 0..9 (all ten bits),
    // 10..19 (out of range), high-word character; table words are the real jump table.
    #[test]
    fn character_to_speech_mask_boundary() {
        wrapped!(new_speech_mask, a_character_to_speech_mask);
        run_leaf(new_speech_mask, 0x0029_f2b0, 60, &|c, r, seed| {
            put_words(
                c,
                0x0048_2e60,
                &[
                    0x0029_f2e8,
                    0x0029_f2f8,
                    0x0029_f320,
                    0x0029_f2e0,
                    0x0029_f300,
                    0x0029_f318,
                    0x0029_f2d8,
                    0x0029_f310,
                    0x0029_f2f0,
                    0x0029_f308,
                ],
            );
            let (ch, flag) = match seed % 6 {
                0 => (((seed / 6) % 10) as u64, 0u64),
                1 => (((seed / 6) % 10) as u64, 1 + r.next_u32() as u64),
                2 => ((10 + (seed / 6) % 10) as u64, 0),
                3 => ((1u64 << 32) | ((seed / 6) % 10) as u64, 0),
                4 => (((seed / 6) % 10) as u64, 1u64 << 32),
                _ => (r.next_u32() as u64, r.next_u32() as u64),
            };
            c.g[A0][0] = ch;
            c.g[A1][0] = flag;
        });
    }

    #[test]
    fn character_to_voice_mask_boundary() {
        wrapped!(new_voice_mask, a_character_to_voice_mask);
        run_leaf(new_voice_mask, 0x002a_1da0, 60, &|c, r, seed| {
            put_words(
                c,
                0x0048_2fe0,
                &[
                    0x002a_1dd8,
                    0x002a_1de8,
                    0x002a_1e10,
                    0x002a_1dd0,
                    0x002a_1df0,
                    0x002a_1e08,
                    0x002a_1dc8,
                    0x002a_1e00,
                    0x002a_1de0,
                    0x002a_1df8,
                ],
            );
            let (ch, flag) = match seed % 6 {
                0 => (((seed / 6) % 10) as u64, 0u64),
                1 => (((seed / 6) % 10) as u64, 1 + r.next_u32() as u64),
                2 => ((10 + (seed / 6) % 10) as u64, 0),
                3 => ((1u64 << 32) | ((seed / 6) % 10) as u64, 0),
                4 => (((seed / 6) % 10) as u64, 1u64 << 32),
                _ => (r.next_u32() as u64, r.next_u32() as u64),
            };
            c.g[A1][0] = ch;
            c.g[A2][0] = flag;
        });
    }

    // --- UnloadGruntBanks. ---------------------------------------------------------------------

    // Branches: first root pointer unchanged or mutated by the first unload call to a second
    // root, so the second call must reload this+0x118 and **it; arguments (base, 0xf) logged.
    #[test]
    fn unload_grunt_banks_boundary() {
        run_calls(a_unload_grunt_banks, 0x0029_f5e0, 32, &|c, r, seed| {
            fill(c, r, MGR1, 0x40 / 4);
            fill(c, r, MGR2, 0x40 / 4);
            put32(c, SNDROOT, MGR1);
            put32(c, SNDROOT2, MGR2);
            put32(c, THIS + AUDIO_SND_ROOT, SNDROOT);
            put32(c, CFG + CFG_UNLOAD_MUTATE, (seed % 2 == 0) as u32);
            put32(c, CFG + CFG_UNLOAD_THIS, THIS);
            put32(c, CFG + CFG_UNLOAD_ROOT, SNDROOT2);
            c.g[A0][0] = sx(THIS);
            adopt_vbases(c, seed, &[THIS + AUDIO_SND_ROOT, SNDROOT]);
        });
    }

    // --- RiderSay20B9Callback. -----------------------------------------------------------------

    // Branches: index negative (fallback, one race call), index non-negative but >= count
    // (first race call then fallback race call), index in range (first race call for the count,
    // second race call for the rider array at race + 4*index + 0x28). Alternating race results
    // (RACE_A for the count, RACE_B for the indexed/fallback rider) catch reusing the first.
    // Both are live, and their blocks hold other riders and counts.
    #[test]
    fn rider_say_20b9_callback_boundary() {
        wrapped!(new_say_callback, a_rider_say_20b9_callback);
        run_calls(new_say_callback, 0x002a_1388, 40, &|c, r, seed| {
            setup_races(c, r);
            let count: i32 = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 5,
                3 => -1,
                _ => 10,
            };
            put32(c, RACE_A + RACE_COUNT, count as u32);
            put32(c, RACE_B + RACE_COUNT, count.wrapping_add(3) as u32);
            let index: i32 = match seed % 7 {
                0 => 0,
                1 => count.wrapping_sub(1),
                2 => count,
                3 => -1,
                4 => 0x8000_0000u32 as i32,
                5 => 2,
                _ => seed as i32 % 12,
            };
            put32(c, ARG + 0x1c, index as u32);
            for race in [RACE_A, RACE_B] {
                c.object::<Ai>(race);
                fill(c, r, race, Ai::SIZE / 4);
            }
            c.g[A0][0] = sx(CTX);
            c.g[A1][0] = sx(ARG);
        });
    }

    // --- RiderSay20BD. -------------------------------------------------------------------------

    // Branches: speech volume off (early return), first speech instance not ready, event context
    // rejected, and the full path (context with full 64-bit t0 journaled, speech mask, MakeId,
    // post hook at gp+0x173c with id/1/mask). The 64-bit rider argument is exercised canonical
    // and with its high word set.
    #[test]
    fn rider_say_20bd_boundary() {
        run_calls(a_rider_say_20bd, 0x002a_1778, 40, &|c, r, seed| {
            let pat = seed % 5;
            put32(c, CFG + CFG_VOL_ON, (pat != 0) as u32);
            put32(c, CFG + CFG_READY, (pat > 1) as u32);
            put32(c, CFG + CFG_SET_OK, (pat > 2) as u32);
            put32(c, CFG + CFG_MASK, r.next_u32());
            put32(c, CFG + CFG_ID, r.next_u32());
            put32(c, GAME_GP + GP_SPEECH_POST_HOOK, fakes::FAKE);
            let arg: u64 = match seed % 4 {
                0 => sx(ARG),
                1 => (1u64 << 32) | ARG as u64,
                2 => (r.next_u32() as u64) << 32 | (ARG as u64),
                _ => 0,
            };
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = arg;
        });
    }

    // --- OnScriptRiderSpeech2. -----------------------------------------------------------------

    // Branches: kind exactly 2 (calls RiderSay20B9 with the full 64-bit arg, returns 1); other
    // kinds including high-word-only 2 and high-word values (returns 0, no call).
    #[test]
    fn on_script_rider_speech2_boundary() {
        wrapped!(new_speech2, a_on_script_rider_speech2);
        run_calls(new_speech2, 0x002a_1b58, 40, &|c, r, _seed| {
            let kind: u64 = match _seed % 8 {
                0 => 0,
                1 => 1,
                2 => (1u64 << 32) | 2,
                3 => (1u64 << 32) | 0,
                _ => 2,
            };
            let arg: u64 = match _seed % 5 {
                0 => 0,
                1 => (1u64 << 32) | ARG as u64,
                _ => sx(ARG) ^ ((r.next_u32() as u64) << 32),
            };
            let _ = r.next_u32();
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = kind;
            c.g[A2][0] = arg;
        });
    }

    // --- OnScriptRiderSpeech01. ----------------------------------------------------------------

    // Branches: kind 0 (RiderSay20D3(this, a2, a3), returns 1), kind 1 (RiderSay20D4, returns
    // 1), other kinds including high-word values (returns 0, no call). The copied arguments are
    // 64-bit values seed-random.
    #[test]
    fn on_script_rider_speech01_boundary() {
        wrapped!(new_speech01, a_on_script_rider_speech01);
        run_calls(new_speech01, 0x002a_1b88, 45, &|c, r, seed| {
            let kind: u64 = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => (1u64 << 32) | 0,
                _ => (1u64 << 32) | 1,
            };
            let a2 = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            let a3 = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = kind;
            c.g[A2][0] = a2;
            c.g[A3][0] = a3;
        });
    }
}
