//! `soundsys_15` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-15`): the
//! rider-rivalry/speech/voice queries, the crowd anticipation request and the pushed-SFX player.
//!
//! The rider, audio-system, crowd and pushed-sound state stay in guest RAM at their addresses
//! and layout because other areas are still register-level; fields are accessed through named
//! offsets. Calls to every other function stay `gcall`s by address (including the same-unit
//! character-mask helpers and the virtual `cRider` slot 7 call), so the call logs match the old
//! bodies'.
//!
//! `Audio_PlayPushedSound` is the dispatcher-shaped old loop with an event back edge in its echo
//! timer loop (`0x0029_0a78`); the typed body uses a structured echo loop without the back edge,
//! and the adapter hands mid-function resumes back to the old code. The audio system's
//! `cBankSys::_vb$12cBankManager` word (`p[0]`) is read with `audio_vbase` (typed once adopted);
//! the level's gain pointer names a `tSoundVolume` record's `appliedVolume`, read with
//! `read_volume_at` (an indexed gain, which is no record, through a window on the word).
//!
//! Floats: the pushed-sound scale/clamp uses `FpuF32` (`from_i32`, `mul`, `lt`, `le`, `to_i32`)
//! so every conversion and comparison follows the PS2 FPU. The remaining functions have no
//! float arithmetic. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! stale argument registers for callees that do not read them, and register leftovers of void
//! functions. Kernel services: none (the SND lock/unlock calls remain guest calls by address).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::soundsys_10::{bm, bm_mut};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{GP_SSX_AUDIO, SsxAudio, audio_vbase, read_audio, read_volume_at};
use ssx3_game_base::race::{Ai, read_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cAudioInterface_getAI` (0x0028_b1d8, `SSXAudioSystem_GetInstance` in the old notes).
const AUDIO_GET_AI: u32 = 0x0028_b1d8;
/// `cBEAggressionInterface_getAggression` (0x0015_5b50).
const BE_GET_AGGRESSION: u32 = 0x0015_5b50;
/// `cBEAggressionInterface_getState` (0x0015_5ab0).
const BE_GET_STATE: u32 = 0x0015_5ab0;

/// `cSSXAudio_GetCharacterSpeechBit` / `cSSXAudio_GetSubjectCharacterBit`.
const CHARACTER_TO_SPEECH_MASK: u32 = 0x0029_f2b0;
const CHARACTER_TO_VOICE_MASK: u32 = 0x002a_1da0;

/// `cCrowdInstance_RequestAnticipation` (0x002a_67f0).
const CROWD_INSTANCE_START_ANTICIPATE: u32 = 0x002a_67f0;

const SND_PLAY: u32 = 0x003b_6820;
/// `cBankMonitor_BANKMONITOR_Create` / `cBankMonitorInstance_SetBank`.
const BANK_MONITOR_ADD_INSTANCE: u32 = 0x002a_cfe0;
const SOUND_REQUEST_SET_BANK_SAMPLE: u32 = 0x002a_bce8;
/// `BankMonitor_AddTimer` (0x002a_dca0).
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
/// The 64-bit echo period constant in `.data` (0x004a_3678).
const PUSHED_ECHO_PERIOD: u32 = 0x004a_3678;

// --- Guest state offsets. ----------------------------------------------------------------------

/// `Rider`: the embedded `cBeing` object (`+0x6c0`, its vptr in the first word; cRider vtable slot
/// 7 is the `getAIIndex` thunk), the is-human / is-local flags and the AI index.
const GRR_OBJECT: u32 = 0x6c0;
const GRR_V07: u32 = 0x38;

/// The AI object whose `+0x78` word is the rider-count / track mode (2 means no rivalry).
#[cfg(test)]
const AI_TRACK_MODE: u32 = 0x78;

/// `CrowdAudio`: the instance array pointer at `+0x18`, instances of 0x190 bytes.
#[cfg(test)]
const CROWD_INSTANCES: u32 = 0x18;
const CROWD_INSTANCE_SIZE: u32 = 0x190;

/// `PushedSound`: `p[0]` the audio root (`sys`), `p[1]` the per-level bank-index array and `p[2]`
/// the per-level sample array.
#[cfg(test)]
const PUSHED_SOUND_BANKS: u32 = 0x4;
#[cfg(test)]
const PUSHED_SOUND_SAMPLES: u32 = 0x8;
/// The audio root's embedded bank monitor at `sys + 0x1d8`; its fields overlap the push stack:
/// depth (`mon+0x1c` == `sys+0x1f4`), play params pointer (`mon+0x20` == `sys+0x1f8`),
/// volume-array pointer (`mon+0x38` == `sys+0x210`), scale-array pointer (`mon+0x3c` ==
/// `sys+0x214`), keep-flag array pointer (`mon+0x7c` == `sys+0x254`), inline mute flags at
/// `sys+0x1fc + depth*4`, echo array pointer at `sys+0x248`, bank entries at `sys+0xacc`.
const PUSHED_MONITOR: u32 = 0x1d8;
#[cfg(test)]
const PUSHED_DEPTH: u32 = 0x1f4;
#[cfg(test)]
const PUSHED_PARAMS: u32 = 0x1f8;
const PUSHED_MUTE_BASE: u32 = 0x1fc;
#[cfg(test)]
const PUSHED_ECHOES: u32 = 0x248;
#[cfg(test)]
const PUSHED_BANKS: u32 = 0xacc;
const PUSHED_BANK_STRIDE: u32 = 0x60;
const PUSHED_PARAM_STRIDE: u32 = 0x18;
const PUSHED_ECHO_STRIDE: u32 = 0x10;
const PUSHED_ECHO_DELAY: u32 = 0x0;
const PUSHED_ECHO_COUNT: u32 = 0x4;
const PUSHED_ECHO_GAIN: u32 = 0x8;
const PUSHED_ECHO_VOLUME: u32 = 0xc;
const PUSHED_BANK_STATE_ON: u32 = 1;
/// The entry/end addresses of the old dispatcher (for the adapter's resume fallback).
const PUSHED_ENTRY: u32 = 0x0029_06b8;
const PUSHED_END: u32 = 0x0029_0b54;

const F127_BITS: u32 = 0x42fe_0000;

/// `mSoundVolume` (`tSoundVolume[11]`, 0x10 each) in the audio system, and `appliedVolume`
/// within a record: what `GetChannelGainPtr` hands out for a group.
const SOUND_VOLUMES: u32 = 0x62bc;
const SOUND_VOLUME_COUNT: u32 = 11;
const APPLIED_VOLUME: u32 = 0xc;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The signed 32-bit quotient of the EE `div` instruction (truncating toward zero, with the
/// hardware's zero-divisor results).
fn div_q(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// The clamp of a signed volume word into a byte: below 0 -> 0, 127 or more -> 127, else its low
/// byte (`pushed_clamp_volume`).
fn clamp_volume(word: u32) -> u8 {
    let v = word as i32;
    if v < 0 {
        0
    } else if v < 127 {
        word as u8
    } else {
        127
    }
}

/// Call a guest function with eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`).
fn gcall_words(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u32> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// Whether a rider is a human and local (both flags nonzero; the old body's `lw`/`sltu` check).
fn is_human_local(c: &mut Cpu, rider: u32) -> bool {
    let (human, local) = read_rider(c, rider, |r| (r.is_human, r.is_local));
    human != 0 && local != 0
}

/// `rider->v07()`: the virtual call through the embedded `cBeing` object at `rider+0x6c0`,
/// cRider vtable slot 7 (`getAIIndex`), with the gcc 2.9x this-delta adjustment.
fn rider_v07(c: &mut Cpu, rider: u32) -> R<u32> {
    let obj = rider.wrapping_add(GRR_OBJECT);
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(GRR_V07)) as u32;
    let f = rd32(c, vt.wrapping_add(GRR_V07 + 4));
    let this = obj.wrapping_add(delta);
    let _ = gcall(c, f, [this])?;
    Ok(c.g[V0][0] as u32)
}

/// The pop of the pushed level: decrement the depth word at `sys+0x1f4` and return the handle.
fn pop_pushed_level(c: &mut Cpu, sys: u32, handle: u64) -> u64 {
    let depth = bm(c, sys, |a| a.opts_inst as u32);
    bm_mut(c, sys, |a| a.opts_inst = depth.wrapping_sub(1) as i32);
    handle
}

/// The mute flag of level `depth` (`opts_position[depth]`, the array inline in the bank manager
/// at `sys`; a depth past it stays a guest read).
fn mute_flag(c: &mut Cpu, sys: u32, depth: u32) -> u32 {
    match bm(c, sys, |a| a.opts_position.get(depth as usize).copied()) {
        Some(flag) => flag,
        None => rd32(
            c,
            sys.wrapping_add(PUSHED_MUTE_BASE)
                .wrapping_add(depth.wrapping_shl(2)),
        ),
    }
}

/// The gain word a `GetChannelGainPtr` answer names: `&mSoundVolume[group].appliedVolume` of the
/// live audio system (read through its record, `read_volume_at`), else (an indexed gain of group
/// 4 at `+0x636c`, or a fixture's word) a window on the word, as the old `lw`.
fn channel_gain(c: &mut Cpu, gain_ptr: u32) -> u32 {
    let record = gain_ptr.wrapping_sub(APPLIED_VOLUME);
    let gp = c.g[GP][0] as u32;
    let audio = c.bus.read32(gp.wrapping_add(GP_SSX_AUDIO as u32));
    let rel = record.wrapping_sub(audio.wrapping_add(SOUND_VOLUMES));
    let size = SsxAudio::SOUND_VOLUME_SIZE;
    if audio != 0 && rel < SOUND_VOLUME_COUNT * size && rel.is_multiple_of(size) {
        read_volume_at(c, record, |v| v.applied_volume.to_bits())
    } else {
        c.peek_at(&[gain_ptr], |c| rd32(c, gain_ptr))
    }
}

/// The echo timers of `Audio_PlayPushedSound` (states 0x290a1c .. 0x290b10): for every echo
/// below the computed volume, call `BankMonitor_AddTimer` with the accumulated delay, decaying
/// the volume by the gain percentage and ending when the count or volume reaches zero.
fn pushed_echoes(
    c: &mut Cpu,
    p: u32,
    sys: u32,
    entry_volume: u32,
    depth4_before: u32,
    handle: u64,
) -> R<u64> {
    let depth = bm(c, sys, |a| a.opts_inst as u32);
    let echo_base = bm(c, sys, |a| a.opts_delay);
    let echo = echo_base.wrapping_add(depth.wrapping_mul(PUSHED_ECHO_STRIDE));
    let count_word = rd32(c, echo.wrapping_add(PUSHED_ECHO_COUNT));
    if (count_word as i32) <= 0 {
        let sys_pop = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
        return Ok(pop_pushed_level(c, sys_pop, handle));
    }
    // 0x290a44: first echo volume from the entry volume, the volume percentage and the gain.
    let vol_pct = rd32(c, echo.wrapping_add(PUSHED_ECHO_VOLUME)) as i32;
    let prod1 = (entry_volume as i32).wrapping_mul(vol_pct);
    let q1 = div_q(prod1, 100);
    let gain = rd32(c, echo.wrapping_add(PUSHED_ECHO_GAIN)) as i32;
    wr32(
        c,
        echo.wrapping_add(PUSHED_ECHO_COUNT),
        count_word.wrapping_sub(1),
    );
    let mut delay = rd32(c, echo.wrapping_add(PUSHED_ECHO_DELAY)) as i32;
    let mut prod = q1.wrapping_mul(gain);
    loop {
        // 0x290aec: decay, clamp to 0..127, and stop on zero.
        let q = div_q(prod, 100);
        let vol = if q >= 128 {
            127
        } else if q <= -1 {
            0
        } else {
            q
        };
        if vol == 0 {
            let sys_pop = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
            return Ok(pop_pushed_level(c, sys_pop, handle));
        }
        // 0x290a78: one timer.
        let sys_l = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
        let depth_now = bm(c, sys_l, |a| a.opts_inst as u32);
        let banks_arr = read_audio(c, p, |a| a.bank_sys_bank);
        let samples_arr = read_audio(c, p, |a| a.bank_sys_patch);
        let bank = rd32(c, banks_arr.wrapping_add(depth4_before));
        let sample = rd32(c, samples_arr.wrapping_add(depth4_before));
        let scale_base = bm(c, sys_l, |a| a.opts_vol_control);
        let scale = rd32(c, scale_base.wrapping_add(depth_now.wrapping_shl(2)));
        let period = Addr(PUSHED_ECHO_PERIOD).read_u64_unaligned(c);
        let _ = gcall_words(
            c,
            BANK_MONITOR_ADD_TIMER,
            [
                sx(sys_l.wrapping_add(PUSHED_MONITOR)),
                sx(delay as u32),
                period,
                sx(scale),
                sx(bank),
                sx(sample),
                sx(vol as u32),
                0,
            ],
        )?;
        // 0x290ac4: the next echo only if the remaining count is positive.
        let left_word = rd32(c, echo.wrapping_add(PUSHED_ECHO_COUNT));
        let left = left_word as i32;
        let next_count = left_word.wrapping_sub(1);
        if left <= 0 {
            let sys_pop = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
            return Ok(pop_pushed_level(c, sys_pop, handle));
        }
        // 0x290ad0 .. 0x290ae8: next volume and delay.
        let gain = rd32(c, echo.wrapping_add(PUSHED_ECHO_GAIN)) as i32;
        wr32(c, echo.wrapping_add(PUSHED_ECHO_COUNT), next_count);
        prod = vol.wrapping_mul(gain);
        let inc = rd32(c, echo.wrapping_add(PUSHED_ECHO_DELAY)) as i32;
        delay = delay.wrapping_add(inc);
    }
}

// --- Rider rivalry / masks. --------------------------------------------------------------------

/// `int SSXAudioSystem_GetRiderRelation(Rider* a, Rider* b)` (0x002a_1820; old name
/// `SSXAudioSystem_GetRiderRivalry`): 2 when the AI's track mode is 2 or both riders are local
/// humans; otherwise 2 while either direction's aggression level is 2 or more, and otherwise
/// the aggression state 0/1 (2 for any other state).
pub fn ssx_audio_system_get_rider_rivalry(
    c: &mut Cpu,
    this: u32,
    rider_a: u32,
    rider_b: u32,
) -> R<u32> {
    let ai = gcall(c, AUDIO_GET_AI, [this, rider_a, rider_b])?;
    let track_mode = c.read_object::<Ai, _>(ai as u32, |a| a.riders_allocated) as u32 as i64;
    if track_mode == 2 {
        return Ok(2);
    }
    let a_local = is_human_local(c, rider_a);
    if a_local && is_human_local(c, rider_b) {
        return Ok(2);
    }
    // a against b.
    let this1 = ssx3_game_be::singletons::call_aggression(c)?;
    let a_idx1 = rider_v07(c, rider_a)?;
    let b_idx1 = rider_v07(c, rider_b)?;
    let _ = gcall(c, BE_GET_AGGRESSION, [this1, a_idx1, b_idx1])?;
    let level1 = c.g[V0][0];
    // b against a.
    let this2 = ssx3_game_be::singletons::call_aggression(c)?;
    let b_idx2 = rider_v07(c, rider_b)?;
    let a_idx2 = rider_v07(c, rider_a)?;
    let _ = gcall(c, BE_GET_AGGRESSION, [this2, b_idx2, a_idx2])?;
    let level2 = c.g[V0][0];
    if !((level1 as i64) < 2) || !((level2 as i64) < 2) {
        return Ok(2);
    }
    let this3 = ssx3_game_be::singletons::call_aggression(c)?;
    let a_idx3 = rider_v07(c, rider_a)?;
    let b_idx3 = rider_v07(c, rider_b)?;
    let _ = gcall(c, BE_GET_STATE, [this3, a_idx3, b_idx3])?;
    let state = c.g[V0][0];
    Ok(if state == 0 {
        0
    } else if state == 1 {
        1
    } else {
        2
    })
}

/// `int SSXAudioSystem_GetFadeMask(int quiet)` (0x0028_4ba0): the mask of the sound groups that
/// fade (0x173), or none when `quiet` is set.
pub fn ssx_audio_system_get_fade_mask(quiet: u64) -> u32 {
    if quiet != 0 { 0 } else { 0x173 }
}

/// `int SSXAudioSystem_GetRiderSpeechMask(Rider* rider)` (0x0029_f330): the speech mask of the
/// rider's character (`CharacterToSpeechMask(getCharacter(r), getPlayerCharacterInfo(r))`).
pub fn ssx_audio_system_get_rider_speech_mask(c: &mut Cpu, rider: u32) -> R<u64> {
    let _ = ssx3_game_ai::rider_16::call_rider_get_character(c, rider)?;
    let character = c.g[V0][0];
    let _ = ssx3_game_ai::rider_16::call_rider_get_player_character_info(c, rider)?;
    let info = c.g[V0][0];
    let _ = gcall_words(
        c,
        CHARACTER_TO_SPEECH_MASK,
        [character, info, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(c.g[V0][0])
}

/// `u32 SSXAudioSystem_GetRiderVoiceMask(SSXAudioSystem* self, Rider* rider)` (0x002a_1d48):
/// the voice mask of the rider's character from the two rider queries.
pub fn ssx_audio_system_get_rider_voice_mask(c: &mut Cpu, this: u32, rider: u32) -> R<u64> {
    let _ = ssx3_game_ai::rider_16::call_rider_get_character(c, rider)?;
    let character = c.g[V0][0];
    let _ = ssx3_game_ai::rider_16::call_rider_get_player_character_info(c, rider)?;
    let info = c.g[V0][0];
    let _ = gcall_words(
        c,
        CHARACTER_TO_VOICE_MASK,
        [sx(this), character, info, 0, 0, 0, 0, 0],
    )?;
    Ok(c.g[V0][0])
}

// --- Crowd anticipation. -----------------------------------------------------------------------

/// `void CrowdAudio_StartAnticipate(CrowdAudio* self, int i)` (0x002a_7408): request the
/// anticipation sound of crowd instance `i`, when the instance array exists.
pub fn crowd_audio_start_anticipate(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let instances = read_audio(c, this, |a| a.crowd_instances);
    if instances != 0 {
        let addr = instances.wrapping_add(index.wrapping_mul(CROWD_INSTANCE_SIZE));
        let _ = gcall(c, CROWD_INSTANCE_START_ANTICIPATE, [addr, index])?;
    }
    Ok(())
}

// --- Pushed sound player. ----------------------------------------------------------------------

/// `int Audio_PlayPushedSound(PushedSound* p)` (0x0029_06b8): play the top pushed sound level:
/// compute its volume (muted: 0; scaled by the level's scale pointer; clamped to 0..127) into the
/// level's play params, play it with `SND_Play` under the sound lock, register the instance in
/// the bank monitor with its bank/sample, queue the echo timers, then pop the level. Returns the
/// sound handle.
pub fn audio_play_pushed_sound(c: &mut Cpu, p: u32) -> R<u64> {
    let sys = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
    let depth = bm(c, sys, |a| a.opts_inst as u32);
    let depth4 = depth.wrapping_shl(2);
    let vol_base = bm(c, sys, |a| a.opts_base_vol);
    let vol_at = vol_base.wrapping_add(depth4);
    let entry_volume = rd32(c, vol_at);
    let muted = mute_flag(c, sys, depth) != 0;
    if muted {
        // Volume 0 in the volume slot; the params byte is clamped from it.
        wr32(c, vol_base.wrapping_add(depth4), 0);
        let d = bm(c, sys, |a| a.opts_inst as u32);
        let base = bm(c, sys, |a| a.opts_base_vol);
        let word = rd32(c, base.wrapping_add(d.wrapping_shl(2)));
        let params_base = bm(c, sys, |a| a.opts_current);
        let params_addr = params_base.wrapping_add(d.wrapping_mul(PUSHED_PARAM_STRIDE));
        c.sb(params_addr, clamp_volume(word) as u64);
    } else {
        let scale_table = bm(c, sys, |a| a.opts_vol_control);
        let scale_ptr = rd32(c, scale_table.wrapping_add(depth4));
        if scale_ptr != 0 {
            let scale = FpuF32(channel_gain(c, scale_ptr));
            let limit = FpuF32(F127_BITS);
            let scaled = |c: &mut Cpu| FpuF32::from_i32(rd32(c, vol_at) as i32) * scale;
            let v = scaled(c);
            let stored: u32;
            if v.lt(limit) {
                let v2 = scaled(c);
                if !FpuF32::ZERO.le(v2) {
                    stored = 0;
                } else {
                    let v3 = scaled(c);
                    if v3.lt(limit) {
                        stored = v3.to_i32() as u32;
                    } else {
                        stored = 0x7f;
                    }
                }
            } else {
                let v3 = scaled(c);
                if !v3.lt(limit) {
                    stored = 0x7f;
                } else {
                    stored = v3.to_i32() as u32;
                }
            }
            // 0x29085c / 0x290884: the clamped word goes into the volume slot; then the byte
            // clamp of 0x290888 reloads the depth, volume base and params base.
            wr32(c, vol_at, stored);
            let d = bm(c, sys, |a| a.opts_inst as u32);
            let base = bm(c, sys, |a| a.opts_base_vol);
            let word = rd32(c, base.wrapping_add(d.wrapping_shl(2)));
            let params_base = bm(c, sys, |a| a.opts_current);
            let params_addr = params_base.wrapping_add(d.wrapping_mul(PUSHED_PARAM_STRIDE));
            c.sb(params_addr, clamp_volume(word) as u64);
        }
    }
    // 0x290904: play under the sound lock.
    let sys_lock = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
    let depth_before = bm(c, sys_lock, |a| a.opts_inst as u32);
    let _ = ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    // pushed_bank_of: bank[depth_before] entry's value when its state word is 1, else -1.
    let banks_ptr = read_audio(c, p, |a| a.bank_sys_bank);
    let bank_index = rd32(c, banks_ptr.wrapping_add(depth_before.wrapping_shl(2)));
    let sys_bank = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
    let banks_base = bm(c, sys_bank, |a| a.bank_manager_bank);
    let bank_entry = banks_base.wrapping_add(bank_index.wrapping_mul(PUSHED_BANK_STRIDE));
    let bank = if rd32(c, bank_entry) == PUSHED_BANK_STATE_ON {
        rd32(c, bank_entry.wrapping_add(4))
    } else {
        0xffff_ffff
    };
    // 0x290948: SND_Play(bank, sample[depth_before], &params[depth_after]).
    let sys_play = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
    let samples_ptr = read_audio(c, p, |a| a.bank_sys_patch);
    let depth4_before = depth_before.wrapping_shl(2);
    let depth_after = bm(c, sys_play, |a| a.opts_inst as u32);
    let params_base = bm(c, sys_play, |a| a.opts_current);
    let sample = rd32(c, samples_ptr.wrapping_add(depth4_before));
    let params = params_base.wrapping_add(depth_after.wrapping_mul(PUSHED_PARAM_STRIDE));
    let _ = gcall(c, SND_PLAY, [bank, sample, params, params_base])?;
    let handle = c.g[V0][0];
    let _ = ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    // 0x2909b0: register the instance with the bank monitor.
    let sys_after_unlock = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
    let inst;
    if (handle as i64) >= 0 {
        let mon_a = sys_after_unlock.wrapping_add(PUSHED_MONITOR);
        let _ = gcall(
            c,
            BANK_MONITOR_ADD_INSTANCE,
            [mon_a, handle as u32, entry_volume, 1],
        )?;
        inst = c.g[V0][0];
        if inst == 0 {
            let sys_e = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
            return pushed_echoes(c, p, sys_e, entry_volume, depth4_before, handle);
        }
    } else {
        // 0x29098c: a failed play pops at once when the level's keep flag is set.
        let depth_now = bm(c, sys_after_unlock, |a| a.opts_inst as u32);
        let keep_base = bm(c, sys_after_unlock, |a| a.opts_close_on_end);
        let keep = rd32(c, keep_base.wrapping_add(depth_now.wrapping_shl(2)));
        let sys_b = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
        if keep != 0 {
            return Ok(pop_pushed_level(c, sys_b, handle));
        }
        let mon_a = sys_b.wrapping_add(PUSHED_MONITOR);
        let _ = gcall(
            c,
            BANK_MONITOR_ADD_INSTANCE,
            [mon_a, handle as u32, entry_volume, 1],
        )?;
        inst = c.g[V0][0];
        if inst == 0 {
            let sys_e = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
            return pushed_echoes(c, p, sys_e, entry_volume, depth4_before, handle);
        }
    }
    // 0x2909d0: set the bank and sample on the instance.
    let sys_s = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
    let banks_ptr = read_audio(c, p, |a| a.bank_sys_bank);
    let bank_index = rd32(c, banks_ptr.wrapping_add(depth4_before));
    let banks_base = bm(c, sys_s, |a| a.bank_manager_bank);
    let bank_entry = banks_base.wrapping_add(bank_index.wrapping_mul(PUSHED_BANK_STRIDE));
    let bank = if (rd32(c, bank_entry) ^ 1) == 0 {
        rd32(c, bank_entry.wrapping_add(4))
    } else {
        0xffff_ffff
    };
    let samples_ptr = read_audio(c, p, |a| a.bank_sys_patch);
    let sample = rd32(c, samples_ptr.wrapping_add(depth4_before));
    let _ = gcall(
        c,
        SOUND_REQUEST_SET_BANK_SAMPLE,
        [inst as u32, bank, sample, inst as u32],
    )?;
    let sys_e = audio_vbase(c, p, SsxAudio::BANK_SYS_VBASE);
    pushed_echoes(c, p, sys_e, entry_volume, depth4_before, handle)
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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_get_rider_rivalry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_get_rider_rivalry(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_ssx_audio_system_get_fade_mask(c: &mut Cpu) {
    let v = ssx_audio_system_get_fade_mask(arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_get_rider_speech_mask(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_get_rider_speech_mask(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_ssx_audio_system_get_rider_voice_mask(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_get_rider_voice_mask(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_crowd_audio_start_anticipate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_start_anticipate(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_audio_play_pushed_sound(c: &mut Cpu) {
    if c.pc != PUSHED_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, PUSHED_ENTRY, PUSHED_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = audio_play_pushed_sound(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// Audio_PlayPushedSound called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_play_pushed_sound(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002906b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_play_pushed_sound)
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
        if c.pc != PUSHED_ENTRY {
            let pc = c.pc;
            c.jump_out(pc, PUSHED_ENTRY, PUSHED_END);
            return;
        }
        let ra = c.g[RA][0];
        let r = audio_play_pushed_sound(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetRiderSpeechMask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_rider_speech_mask(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029f330;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_rider_speech_mask)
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
        let r = ssx_audio_system_get_rider_speech_mask(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetRiderRivalry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_rider_rivalry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a1820;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_rider_rivalry)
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
        let r = ssx_audio_system_get_rider_rivalry(c, x0, x1, x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetRiderVoiceMask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_rider_voice_mask(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a1d48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_rider_voice_mask)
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
        let r = ssx_audio_system_get_rider_voice_mask(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_1820,
        a_ssx_audio_system_get_rider_rivalry,
        "SSXAudioSystem_GetRiderRivalry",
    ),
    (
        0x0028_4ba0,
        a_ssx_audio_system_get_fade_mask,
        "SSXAudioSystem_GetFadeMask",
    ),
    (
        0x0029_f330,
        a_ssx_audio_system_get_rider_speech_mask,
        "SSXAudioSystem_GetRiderSpeechMask",
    ),
    (
        0x002a_1d48,
        a_ssx_audio_system_get_rider_voice_mask,
        "SSXAudioSystem_GetRiderVoiceMask",
    ),
    (
        0x002a_7408,
        a_crowd_audio_start_anticipate,
        "CrowdAudio_StartAnticipate",
    ),
    (
        0x0029_06b8,
        a_audio_play_pushed_sound,
        "Audio_PlayPushedSound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    const GRR_HUMAN: u32 = 0x874;
    const GRR_LOCAL: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_game_base::vbase::VbPtr;

    const GATE: u32 = DATA + 0x23c0;
    const MAGIC: u32 = 0x5e20_002d;
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;
    const ACFG: u32 = DATA + 0x12000;

    const LEAF_SEEDS: u32 = 60;

    // Generic CFG words (rivalry / masks / crowd).
    const C_AI_PTR: u32 = 0x0;
    const C_THIS0: u32 = 0x4;
    const C_THIS1: u32 = 0x8;
    const C_THIS2: u32 = 0xc;
    const C_THIS_N: u32 = 0x10;
    const C_IDX_A: u32 = 0x14;
    const C_IDX_B: u32 = 0x18;
    const C_AGG_AB_HI: u32 = 0x1c;
    const C_AGG_AB_LO: u32 = 0x20;
    const C_AGG_BA_HI: u32 = 0x24;
    const C_AGG_BA_LO: u32 = 0x28;
    const C_AGG_OTHER_HI: u32 = 0x2c;
    const C_AGG_OTHER_LO: u32 = 0x30;
    const C_STATE_HI: u32 = 0x34;
    const C_STATE_LO: u32 = 0x38;
    const C_CHAR: u32 = 0x3c;
    const C_INFO: u32 = 0x40;
    const C_MASK_HI: u32 = 0x44;
    const C_MASK_LO: u32 = 0x48;

    // Audio CFG words.
    const A_HANDLE_HI: u32 = 0x0;
    const A_HANDLE_LO: u32 = 0x4;
    const A_INST: u32 = 0x8;
    const A_MUTATE_DEPTH: u32 = 0xc;
    const A_NEW_DEPTH: u32 = 0x10;

    // Journal for the AddTimer t0..t3 lanes (DATA+0x10000..0x10200).
    const JOURNAL_CTR: u32 = DATA + 0x10000;
    const JOURNAL: u32 = DATA + 0x10010;

    // Fixture objects (DATA+0x20000..0x30000).
    const AI_OBJ: u32 = DATA + 0x20000;
    const RIDER_A: u32 = DATA + 0x21000;
    const RIDER_B: u32 = DATA + 0x22000;
    const VT: u32 = DATA + 0x23000;
    const CROWD: u32 = DATA + 0x24000;

    const P: u32 = DATA + 0x25000;
    const SYS: u32 = DATA + 0x26000;
    const PARAMS: u32 = DATA + 0x27000;
    const VOLS: u32 = DATA + 0x27100;
    const SCALES: u32 = DATA + 0x27200;
    const SCALE_WORDS: u32 = DATA + 0x27300;
    const ECHOES: u32 = DATA + 0x27400;
    const KEEPS: u32 = DATA + 0x27500;
    const BANKS: u32 = DATA + 0x27600;
    const PBANKS: u32 = DATA + 0x27900;
    const PSAMPLES: u32 = DATA + 0x27a00;
    /// A live audio system (`gSSXAudio`) whose volume record holds the scale on the typed seeds.
    const AUDIO: u32 = DATA + 0x40000;

    const RIDER_AI_INDEX: u32 = 0x0014_0b80;
    const GRR_AI_INDEX: u32 = 0x86c;
    const PUSHED_SOUND_ROOT: u32 = 0x0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn full64(c: &mut Cpu, off: u32) -> u64 {
        let hi = c.bus.read32(CFG + off) as u64;
        let lo = c.bus.read32(CFG + off + 4) as u64;
        (hi << 32) | lo
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_ai s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let v = c.bus.read32(CFG + C_AI_PTR);
            answer(c, v)
        };
        fake_get_this s01 OVERRIDE_00155A50 f_00155a50__generated |c| {
            let n = c.bus.read32(CFG + C_THIS_N);
            c.bus.write32(CFG + C_THIS_N, n.wrapping_add(1));
            let off = match n % 3 { 0 => C_THIS0, 1 => C_THIS1, _ => C_THIS2 };
            let v = c.bus.read32(CFG + off);
            answer(c, v)
        };
        fake_get_aggression s01 OVERRIDE_00155B50 f_00155b50__generated |c| {
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let ia = c.bus.read32(CFG + C_IDX_A);
            let ib = c.bus.read32(CFG + C_IDX_B);
            let off = if a1 == ia && a2 == ib {
                C_AGG_AB_HI
            } else if a1 == ib && a2 == ia {
                C_AGG_BA_HI
            } else {
                C_AGG_OTHER_HI
            };
            let v = full64(c, off);
            answer64(c, v)
        };
        fake_get_state s01 OVERRIDE_00155AB0 f_00155ab0__generated |c| {
            let v = full64(c, C_STATE_HI);
            answer64(c, v)
        };
        fake_rider_ai_index s01 OVERRIDE_00140B80 f_00140b80__generated |c| {
            let rider = c.g[A0][0] as u32;
            let v = c.bus.read32(rider.wrapping_add(GRR_AI_INDEX));
            answer(c, v)
        };
        fake_get_character s00 OVERRIDE_00123128 f_00123128__generated |c| {
            let v = c.bus.read32(CFG + C_CHAR);
            answer(c, v)
        };
        fake_get_character_info s00 OVERRIDE_00123168 f_00123168__generated |c| {
            let v = c.bus.read32(CFG + C_INFO);
            answer(c, v)
        };
        fake_char_to_speech_mask s08 OVERRIDE_0029F2B0 f_0029f2b0__generated |c| {
            let v = full64(c, C_MASK_HI);
            answer64(c, v)
        };
        fake_char_to_voice_mask s08 OVERRIDE_002A1DA0 f_002a1da0__generated |c| {
            let v = full64(c, C_MASK_HI);
            answer64(c, v)
        };
        fake_crowd_anticipate s08 OVERRIDE_002A67F0 f_002a67f0__generated |c| {
            answer(c, 0)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| {
            if c.bus.read32(ACFG.wrapping_add(A_MUTATE_DEPTH)) != 0 {
                let d = c.bus.read32(ACFG.wrapping_add(A_NEW_DEPTH));
                c.bus.write32(SYS.wrapping_add(PUSHED_DEPTH), d);
            }
            answer(c, 0)
        };
        fake_snd_play s13 OVERRIDE_003B6820 f_003b6820__generated |c| {
            let hi = c.bus.read32(ACFG.wrapping_add(A_HANDLE_HI)) as u64;
            let lo = c.bus.read32(ACFG.wrapping_add(A_HANDLE_LO)) as u64;
            answer64(c, (hi << 32) | lo)
        };
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| {
            answer(c, 0)
        };
        fake_add_instance s08 OVERRIDE_002ACFE0 f_002acfe0__generated |c| {
            let v = c.bus.read32(ACFG.wrapping_add(A_INST));
            answer(c, v)
        };
        fake_set_bank_sample s08 OVERRIDE_002ABCE8 f_002abce8__generated |c| {
            answer(c, 0)
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            let n = c.bus.read32(JOURNAL_CTR);
            c.bus.write32(JOURNAL_CTR, n.wrapping_add(1));
            let at = JOURNAL + (n % 8) * 32;
            c.bus.write64(at, c.g[T0][0]);
            c.bus.write64(at + 8, c.g[T1][0]);
            c.bus.write64(at + 16, c.g[T2][0]);
            c.bus.write64(at + 24, c.g[T3][0]);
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

    fn run_leaf(typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            LEAF_SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    // --- SSXAudioSystem_GetFadeMask. -----------------------------------------------------------
    // Branches: quiet zero (0x173), quiet nonzero low word, quiet high-word-only nonzero.

    wrapped!(new_fade_mask, a_ssx_audio_system_get_fade_mask);

    #[test]
    fn ssx_audio_system_get_fade_mask_boundary() {
        run_leaf(new_fade_mask, &|c, r, seed| {
            c.pc = 0x0028_4ba0;
            let quiet = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0xffff_ffff,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A0][0] = quiet;
        });
    }

    // --- SSXAudioSystem_GetRiderRivalry. -------------------------------------------------------
    // Branches: track mode 2; a not human/local; a local and b local -> 2; a local, b not ->
    // aggression; aggression level >= 2 in either direction (signed 64-bit, including negative
    // and high-word values); both below 2 -> state 0, 1, 2/3/other; virtual slot-7 this-delta.

    wrapped!(new_rivalry, a_ssx_audio_system_get_rider_rivalry);

    #[test]
    fn ssx_audio_system_get_rider_rivalry_boundary() {
        run_calls(new_rivalry, 0x002a_1820, 200, &|c, r, seed| {
            fill(c, r, AI_OBJ, 0x100 / 4);
            fill(c, r, RIDER_A, 0x900 / 4);
            fill(c, r, RIDER_B, 0x900 / 4);
            fill(c, r, VT, 0x60 / 4);
            put32(c, CFG + C_AI_PTR, AI_OBJ);
            let track = [2u32, 0, 1, 3][(seed % 4) as usize];
            put32(c, AI_OBJ + AI_TRACK_MODE, track);
            // Riders: embedded object vtable at +0x6c0 (slot 7 delta = -0x6c0, target 0x140b80).
            put32(c, RIDER_A + GRR_OBJECT, VT);
            put32(c, RIDER_B + GRR_OBJECT, VT);
            c.bus.write16(VT + GRR_V07, 0xf940u16);
            put32(c, VT + GRR_V07 + 4, RIDER_AI_INDEX);
            let ai_a = 1 + (seed % 5);
            let ai_b = 100 + (seed % 7);
            put32(c, RIDER_A + GRR_AI_INDEX, ai_a);
            put32(c, RIDER_B + GRR_AI_INDEX, ai_b);
            put32(c, CFG + C_IDX_A, ai_a);
            put32(c, CFG + C_IDX_B, ai_b);
            // Human/local flags: cover all combinations.
            let flags = [
                (0u32, 0u32, 0u32, 0u32),
                (1, 1, 1, 1),
                (1, 1, 0, 0),
                (1, 1, 1, 0),
                (1, 0, 1, 1),
                (0, 5, 1, 3),
                (0xffff_ffff, 1, 1, 0xffff_ffff),
            ];
            let f = flags[((seed / 4) % flags.len() as u32) as usize];
            put32(c, RIDER_A + GRR_HUMAN, f.0);
            put32(c, RIDER_A + GRR_LOCAL, f.1);
            put32(c, RIDER_B + GRR_HUMAN, f.2);
            put32(c, RIDER_B + GRR_LOCAL, f.3);
            // Distinct GetThis results per call.
            put32(c, CFG + C_THIS_N, 0);
            put32(c, CFG + C_THIS0, DATA + 0x28000);
            put32(c, CFG + C_THIS1, DATA + 0x28100);
            put32(c, CFG + C_THIS2, DATA + 0x28200);
            // Aggression levels: signed 64-bit values, including noncanonical high words.
            let levels: [(u32, u32); 9] = [
                (0, 0),
                (0, 1),
                (0, 2),
                (0, 3),
                (0xffff_ffff, 0xffff_ffff),
                (0xffff_ffff, 0x8000_0000),
                (0x0000_0000, 0x7fff_ffff),
                (0x0000_0001, 0x0000_0000),
                (0xffff_ffff, 0x0000_0000),
            ];
            let ab = levels[((seed / 7) % levels.len() as u32) as usize];
            let ba = levels[((seed / 13) % levels.len() as u32) as usize];
            put32(c, CFG + C_AGG_AB_HI, ab.0);
            put32(c, CFG + C_AGG_AB_LO, ab.1);
            put32(c, CFG + C_AGG_BA_HI, ba.0);
            put32(c, CFG + C_AGG_BA_LO, ba.1);
            put32(c, CFG + C_AGG_OTHER_HI, 0);
            put32(c, CFG + C_AGG_OTHER_LO, 2);
            // States: 0, 1, others and a noncanonical high-word-one.
            let states: [(u32, u32); 7] = [
                (0, 0),
                (0, 1),
                (0, 2),
                (0, 3),
                (0xffff_ffff, 0xffff_ffff),
                (0x0000_0001, 0x0000_0001),
                (0x8000_0000, 0),
            ];
            let st = states[((seed / 3) % states.len() as u32) as usize];
            put32(c, CFG + C_STATE_HI, st.0);
            put32(c, CFG + C_STATE_LO, st.1);
            c.g[A0][0] = sx(DATA + 0x28300);
            c.g[A1][0] = sx(RIDER_A);
            c.g[A2][0] = sx(RIDER_B);
        });
    }

    // --- SSXAudioSystem_GetRiderSpeechMask / GetRiderVoiceMask. --------------------------------
    // Three calls each; the mask callee answers a noncanonical 64-bit v0, checked through the
    // full result word. The voice mask also checks the self/character/info argument lanes.

    wrapped!(new_speech_mask, a_ssx_audio_system_get_rider_speech_mask);

    #[test]
    fn ssx_audio_system_get_rider_speech_mask_boundary() {
        run_calls(new_speech_mask, 0x0029_f330, 120, &|c, r, seed| {
            fill(c, r, RIDER_A, 0x900 / 4);
            let character = [0u32, 1, 7, 0xffff_ffff][(seed % 4) as usize];
            put32(c, CFG + C_CHAR, character);
            put32(c, CFG + C_INFO, DATA + 0x29000 + 4 * (seed % 8));
            put32(c, CFG + C_MASK_HI, 0x1234_5678);
            put32(c, CFG + C_MASK_LO, 0x9abc_def0 ^ seed);
            c.g[A0][0] = sx(RIDER_A);
        });
    }

    wrapped!(new_voice_mask, a_ssx_audio_system_get_rider_voice_mask);

    #[test]
    fn ssx_audio_system_get_rider_voice_mask_boundary() {
        run_calls(new_voice_mask, 0x002a_1d48, 120, &|c, r, seed| {
            fill(c, r, RIDER_A, 0x900 / 4);
            let character = [0u32, 1, 9, 0xffff_ffff][(seed % 4) as usize];
            put32(c, CFG + C_CHAR, character);
            put32(c, CFG + C_INFO, DATA + 0x29000 + 4 * (seed % 8));
            put32(c, CFG + C_MASK_HI, 0xdead_beef);
            put32(c, CFG + C_MASK_LO, 0x0bad_f00d ^ seed);
            c.g[A0][0] = sx(DATA + 0x2a000);
            c.g[A1][0] = sx(RIDER_A);
        });
    }

    // --- CrowdAudio_StartAnticipate. -----------------------------------------------------------
    // Branches: instance array null (no call), non-null with index 0.., negative and high-word
    // indices (signed multiply low word + pointer add).

    #[test]
    fn crowd_audio_start_anticipate_boundary() {
        run_calls(
            a_crowd_audio_start_anticipate,
            0x002a_7408,
            160,
            &|c, r, seed| {
                fill(c, r, CROWD, 0x40 / 4);
                let instances = if seed % 4 == 0 {
                    0
                } else {
                    DATA + 0x2b000 + 4 * (seed % 8)
                };
                put32(c, CROWD + CROWD_INSTANCES, instances);
                let index =
                    [0u32, 1, 2, 7, 0xffff_ffff, 0x8000_0000, 0x1234_5678][(seed / 4) as usize % 7];
                c.g[A0][0] = sx(CROWD);
                c.g[A1][0] = sx(index);
            },
        );
    }

    // --- Audio_PlayPushedSound. ----------------------------------------------------------------
    // Branches: mute/volume-0; no scale; scaled <0, 0..127 (to_i32), >=127; handle >=0 vs <0
    // (full 64-bit signed including noncanonical high words); keep flag set or clear on failure;
    // AddInstance null or nonzero; bank state 1 or not (both pushed_bank_of and SetBankSample);
    // echo count <=0, first echo volume clamp (0, 1..127, >=127), single/multiple timers, decay
    // to zero, delay accumulation; SND_LOCK changing the depth (banks/samples use the old depth,
    // params and echo pointer the new one).

    fn audio_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let depth = (seed % 4) as u32;
        let new_depth = (depth + 1 + (seed / 4) % 3) % 4;
        fill(c, r, P, 4);
        fill(c, r, SYS, 0x300 / 4);
        fill(c, r, PARAMS, 0x80 / 4);
        fill(c, r, VOLS, 0x20 / 4);
        fill(c, r, SCALES, 0x20 / 4);
        fill(c, r, SCALE_WORDS, 0x60 / 4);
        fill(c, r, ECHOES, 0x60 / 4);
        fill(c, r, KEEPS, 0x20 / 4);
        fill(c, r, BANKS, 0x180 / 4);
        fill(c, r, PBANKS, 0x20 / 4);
        fill(c, r, PSAMPLES, 0x20 / 4);
        put32(c, P + PUSHED_SOUND_ROOT, SYS);
        put32(c, P + PUSHED_SOUND_BANKS, PBANKS);
        put32(c, P + PUSHED_SOUND_SAMPLES, PSAMPLES);
        put32(c, SYS + PUSHED_DEPTH, depth);
        put32(c, SYS + PUSHED_PARAMS, PARAMS);
        put32(
            c,
            SYS + PUSHED_MUTE_BASE + depth * 4,
            if seed % 5 == 0 { 1 } else { 0 },
        );
        put32(c, SYS + 0x210, VOLS);
        put32(c, SYS + 0x214, SCALES);
        put32(c, SYS + PUSHED_ECHOES, ECHOES);
        put32(c, SYS + 0x254, KEEPS);
        put32(c, SYS + PUSHED_BANKS, BANKS);
        // Volume word at the current depth.
        let vols = [
            0u32,
            1,
            10,
            50,
            64,
            100,
            126,
            127,
            128,
            200,
            1000,
            0xffff_ffff,
            0xffff_ffce,
            0x8000_0000,
            0x7fff_ffff,
        ];
        let vol = vols[((seed / 3) % vols.len() as u32) as usize];
        put32(c, VOLS + depth * 4, vol);
        // Scale pointer (null -> skip the scaled block) or a float bit pattern.
        let no_scale = (seed / 7) % 4 == 0;
        if no_scale {
            put32(c, SCALES + depth * 4, 0);
        } else {
            let scales = [
                0x3f00_0000u32,
                0x3f80_0000,
                0x4000_0000,
                0xbf00_0000,
                0xc000_0000,
                0x3fc0_0000,
                0x4b00_0000,
                0x0000_0001,
                0x0000_0000,
                0x8000_0000,
                0x7f7f_ffff,
            ];
            let s = scales[((seed / 5) % scales.len() as u32) as usize];
            // On the typed seeds the scale is `appliedVolume` of one of the live audio
            // system's volume records (adopted at the end).
            let word = if typed_audio(seed) {
                c.bus.write32(GAME_GP + GP_SSX_AUDIO as u32, AUDIO);
                AUDIO + SOUND_VOLUMES + 0x10 * (seed / 2 % SOUND_VOLUME_COUNT) + APPLIED_VOLUME
            } else {
                SCALE_WORDS
            };
            put32(c, word, s);
            put32(c, SCALES + depth * 4, word);
        }
        // Echo entry for the (possibly mutated) depths: fill both so either depth is valid.
        let counts = [0i32, -1, 1, 2, 3, 4];
        let gains = [0i32, 25, 50, 75, 100, 150, -50, 127];
        let pcts = [0i32, 50, 100, 150, 200, -50, 1000];
        let delays = [0i32, 10, 250, -5];
        for d in 0..4u32 {
            let e = ECHOES + d * PUSHED_ECHO_STRIDE;
            put32(c, e + 0, delays[((seed + d) % 4) as usize] as u32);
            put32(
                c,
                e + 4,
                counts[((seed / 2 + d * 3) % counts.len() as u32) as usize] as u32,
            );
            put32(
                c,
                e + 8,
                gains[((seed / 3 + d) % gains.len() as u32) as usize] as u32,
            );
            put32(
                c,
                e + 0xc,
                pcts[((seed / 5 + d * 2) % pcts.len() as u32) as usize] as u32,
            );
            put32(c, KEEPS + d * 4, if (seed + d) % 7 == 0 { 1 } else { 0 });
        }
        // Bank index per depth and bank entries with state 1 or other.
        for d in 0..4u32 {
            put32(c, PBANKS + d * 4, (seed + d) % 3);
            put32(c, PSAMPLES + d * 4, 0x1000 + 0x111 * d + seed);
        }
        for e in 0..3u32 {
            let base = BANKS + e * PUSHED_BANK_STRIDE;
            let state = if (seed + e) % 3 == 1 {
                1
            } else {
                ((seed + e) % 3) * 2
            };
            put32(c, base, state);
            put32(c, base + 4, 0x500 + 0x20 * e + seed);
        }
        // Parameters: per-level byte starts random; also keep the params block inside DATA range.
        // SND_Play's handle (full 64-bit, some noncanonical/negative).
        let handles: [(u32, u32); 8] = [
            (0, 0),
            (0, 0x1234),
            (0xffff_ffff, 0xffff_ffff),
            (0xffff_ffff, 0x8000_0000),
            (0x0000_0001, 0x0000_0000),
            (0xffff_ffff, 0x0000_0001),
            (0x0000_0001, 0x0000_0005),
            (0, 0x7fff_ffff),
        ];
        let h = handles[((seed / 11) % handles.len() as u32) as usize];
        put32(c, ACFG + A_HANDLE_HI, h.0);
        put32(c, ACFG + A_HANDLE_LO, h.1);
        // AddInstance answer: null on one third, otherwise an instance pointer.
        put32(
            c,
            ACFG + A_INST,
            if (seed / 13) % 3 == 0 {
                0
            } else {
                DATA + 0x2c000 + 0x20 * (seed % 4)
            },
        );
        // SND_LOCK may move the depth to another valid level on some seeds.
        let mutate = (seed / 17) % 3 == 0;
        put32(c, ACFG + A_MUTATE_DEPTH, mutate as u32);
        put32(c, ACFG + A_NEW_DEPTH, new_depth);
        // The echo period constant from the ELF .data.
        put32(c, PUSHED_ECHO_PERIOD, 0xffff_0000);
        put32(c, PUSHED_ECHO_PERIOD + 4, 0x0029_0018);
        for i in 0..0x48u32 {
            put32(c, JOURNAL_CTR + i * 4, 0);
        }
        c.g[A0][0] = sx(P);
        // About half of the seeds: `p[0]` is the adopted virtual-base word and the audio system
        // is live (both blocks made stale).
        if typed_audio(seed) {
            crate::difftest::adopt_stale::<VbPtr>(c, P + PUSHED_SOUND_ROOT);
            crate::difftest::adopt_stale::<SsxAudio>(c, AUDIO);
        }
    }

    fn typed_audio(seed: u32) -> bool {
        seed.wrapping_mul(0x9e37_79b9) >> 31 == 1
    }

    wrapped!(new_play_pushed, a_audio_play_pushed_sound);

    #[test]
    fn audio_play_pushed_sound_boundary() {
        run_calls(new_play_pushed, 0x0029_06b8, 400, &|c, r, seed| {
            audio_fixture(c, r, seed)
        });
    }
}
