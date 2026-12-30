//! `bankmanager_2` (sound system, bank manager/monitor, audio and stream states): the character
//! select music, the track-id group predicates, the race-type range check, the loops-active
//! clear, the peak music update and the per-frame music intensity update.
//!
//! The audio system, the rider's air predictor, the music monitor and the globals stay in guest
//! RAM at their game addresses, through the named offsets below. Everything the old bodies call
//! is still register-level (the BE library, the music player methods, the ambience loops, the
//! rider getters and the mixer vtable slots): `gcall`s by address, so the call logs match the old
//! bodies'. The floating point goes through `FpuF32` in the old operation order; the values the
//! old body leaves in `f0`..`f5`, `f20`..`f23` and the FPU condition bit are not reproduced.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the stale
//! argument registers the old bodies leave behind for callees that do not read them, and the
//! leftover values the old bodies leave in `v0`/`v1` and `s0`..`s5`.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, read_audio, read_volume_at, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{read_air_predictor, read_rider};

type R<T> = Result<T, Unwound>;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp + 0x52c`: "in a jump" this frame.
const GP_IN_AIR: u32 = 0x004a_361c;
/// `gp + 0x530`: "in a jump" last frame.
const GP_WAS_IN_AIR: u32 = 0x004a_3620;
/// `gp - 0x45d4`: the speed threshold for driving the music monitor (`.lit4`).
const GP_THRESHOLD: u32 = 0x0049_eb1c;
/// `gp - 0x45d0`: the speed scale for the volume floor (`.lit4`).
const GP_SPEED_K: u32 = 0x0049_eb20;
/// `gp - 0x45cc`: the inverse master gain (`.lit4`).
const GP_INV: u32 = 0x0049_eb24;

// The audio system (`SSXAudioSystem`).
/// The inline music player / music monitor at `+0x118`.
const PLAYER: u32 = 0x118;
/// The music player vtable pointer (`*(this + 0x5558)`; slot 2 at `+0x10/+0x14`, slot 4 at
/// `+0x20/+0x24`, event slot 3 at `+0x18/+0x1c` for the monitor).
const MIXER: u32 = 0x5558;

// Peak music request: `music_request_pending` (needs an update), `music_request` (0 start,
// 2 change peak, 3/other resume, 4 stop) and `transport_track` (the pending track id).
/// `transport_track` when no track is pending.
const NO_TRACK: u32 = 0x17;

// Music intensity (the typed audio system's fields): `jump_countdown` (frames the music stays
// held), `jump_air_time` (speed latched when the rider left the ground), `jump_max_air_time`
// (lowest height seen during the jump), `jump_volume_air_time` (peak height expected),
// `wind_volume` (ambience gain written for the mixer) and `overlay_level` (music gain, a copy of
// the channel gain).
// --- Guest functions still called by address. --------------------------------------------------

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A float field of the audio system at `sys`.
fn audio_f(c: &mut Cpu, sys: u32, f: impl FnOnce(&SsxAudio) -> f32) -> FpuF32 {
    FpuF32(read_audio(c, sys, f).to_bits())
}

/// Set a float field of the audio system at `sys` (bit for bit).
fn set_audio_f(c: &mut Cpu, sys: u32, v: FpuF32, f: impl FnOnce(&mut SsxAudio) -> &mut f32) {
    with_audio(c, sys, |a| *f(a) = f32::from_bits(v.0));
}

/// `appliedVolume` within its `mSoundVolume` record (`tSoundVolume`, 0x10).
const APPLIED_VOLUME: u32 = 0xc;

/// The gain a `GetChannelGainPtr` answer names: `&mSoundVolume[group].appliedVolume` for the
/// groups this file asks for (1 and 5), read through its record (`read_volume_at`: the typed
/// record of the live audio system, else the guest bytes).
fn channel_gain(c: &mut Cpu, gain_ptr: u32) -> FpuF32 {
    let record = gain_ptr.wrapping_sub(APPLIED_VOLUME);
    FpuF32(read_volume_at(c, record, |v| v.applied_volume.to_bits()))
}

/// The low word of a sign-extended `lh` (a vtable `this` delta).
fn lh32(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// `(signed char)x` (`sll 24; sra 24`), low 32 bits.
fn sext8(x: u32) -> u32 {
    ((x << 24) as i32 >> 24) as u32
}

/// A virtual method at slot offset `off` of the vtable `vt`: read the `this` delta and the
/// function pointer, then call it with `this + delta` and up to four more register arguments.
fn vcall(c: &mut Cpu, vt: u32, off: u32, this: u32, extra: &[u32]) -> R<u32> {
    let delta = lh32(c, vt.wrapping_add(off));
    let target = rd32(c, vt.wrapping_add(off + 4));
    let mut args = [0u32; 5];
    let n = extra.len();
    args[0] = this.wrapping_add(delta);
    args[1..1 + n].copy_from_slice(extra);
    gcall(c, target, &args[..1 + n])
}

// --- Predicates. -------------------------------------------------------------------------------

/// `bool SSXAudioSystem_IsTrackIdGroup0(int self, int id)` (0x2a40e0): ids 0..4 (the generated
/// code compares the whole 64-bit register unsigned).
pub fn ssx_audio_system_is_track_id_group0(id: u64) -> bool {
    id < 5
}

/// `bool SSXAudioSystem_IsTrackIdGroup4(int self, int id)` (0x2a4030): ids 0xe..0x10.
pub fn ssx_audio_system_is_track_id_group4(id: u32) -> bool {
    id.wrapping_sub(0xe) < 3
}

/// `bool SSXAudioSystem_IsTrackIdGroup1(int self, int id)` (0x2a4158): ids 5..7.
pub fn ssx_audio_system_is_track_id_group1(id: u32) -> bool {
    id.wrapping_sub(5) < 3
}

/// `bool SSXAudioSystem_IsTrackIdGroup2(int self, int id)` (0x2a41c8): ids 8..0xa.
pub fn ssx_audio_system_is_track_id_group2(id: u32) -> bool {
    id.wrapping_sub(8) < 3
}

/// `bool SSXAudioSystem_IsTrackIdGroup3(int self, int id)` (0x2a4238): ids 0xb..0xd.
pub fn ssx_audio_system_is_track_id_group3(id: u32) -> bool {
    id.wrapping_sub(0xb) < 3
}

/// `bool SSXAudioSystem_IsTrackGroup5(SSXAudioSystem* s)` (0x2a3f90): is the current race's
/// track id in the group-5 range (0x11..0x15)? Looks it up through the BE library's interface 0
/// and asks `SSXAudioSystem_IsTrackIdGroup5`.
pub fn ssx_audio_system_is_track_group5(c: &mut Cpu, _this: u32) -> R<u32> {
    let _instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let id = rd32(c, track);
    crate::soundsys_4::call_ssx_audio_system_is_track_id_group5(c, id)
}

/// `bool SSXAudioSystem_IsTrackGroup4(SSXAudioSystem* self)` (0x2a3fe8): is the current race's
/// track id in the group 0xe..0x10?
pub fn ssx_audio_system_is_track_group4(c: &mut Cpu, _this: u32) -> R<u32> {
    let _instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let id = rd32(c, track);
    call_ssx_audio_system_is_track_id_group4(c, id)
}

/// `bool SSXAudioSystem_IsRaceType6to11(void)` (0x2a42c8): is the race type (the signed byte at
/// `0x535c12`) inside `[6, 12)`? The BE library lookups are made for their side effects.
pub fn ssx_audio_system_is_race_type6_to11(c: &mut Cpu) -> R<u32> {
    let _instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let race = c.lb(0x0053_5c12) as i64;
    Ok((6..12).contains(&race) as u32)
}

/// `void MusicPlayer_ClearLoopsActive(MusicPlayer* p)` (0x2b4708): clears the loops-active word
/// at `+0x4c` of the current song (at `+0x408` of the player), if there is one.
pub fn music_player_clear_loops_active(c: &mut Cpu, this: u32) {
    let song =
        ssx3_game_base::audio::read_audio_base(c, this, ssx3_game_base::audio::MUSIC_SYS, |a| {
            a.music_song_instance
        });
    if song != 0 {
        wr32(c, song.wrapping_add(0x4c), 0);
    }
}

// --- Character-select music. -------------------------------------------------------------------

/// `void SSXAudioSystem_PlayCharSelectMusic(self)` (0x28fc58): start the character-select music
/// on the sound bank's channel 0x12d and set its volume from the current rider.
pub fn ssx_audio_system_play_char_select_music(c: &mut Cpu, this: u32) -> R<()> {
    let player = this.wrapping_add(PLAYER);
    let mixer = rd32(c, this.wrapping_add(MIXER));
    let delta = lh32(c, mixer.wrapping_add(0x10));
    let target_this = player.wrapping_add(delta);
    let table = 0x004a_3598u32;
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, this, 1, 0)?;
    let gain_fn = rd32(c, mixer.wrapping_add(0x14));
    gcall(c, gain_fn, [target_this, table, 0xc, gain, 1])?;
    crate::bankmonitor_3::call_music_player_set_song_tag(c, player, 0x12d)?;
    let mixer = rd32(c, this.wrapping_add(MIXER));
    let volume = read_audio(c, this, |a| a.front_end_music_mode) as u32;
    vcall(c, mixer, 0x20, player, &[volume])?;
    Ok(())
}

// --- Peak music. -------------------------------------------------------------------------------

/// Apply category `kind`'s gain: `mixer->vt[0x10](player + d, &table[kind], 0xc,
/// GetChannelGainPtr(this, 1, 0), 0)`, then `MusicPlayer_SetSongTag(player, kind)`.
fn peak_bank_gain(c: &mut Cpu, this: u32, kind: u32) -> R<()> {
    let mixer = rd32(c, this.wrapping_add(MIXER));
    let player = this.wrapping_add(PLAYER);
    let delta = lh32(c, mixer.wrapping_add(0x10));
    let target_this = player.wrapping_add(delta);
    let table = 0x004a_3630u32.wrapping_add(8u32.wrapping_mul(kind - 1));
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, this, 1, 0)?;
    let gain_fn = rd32(c, mixer.wrapping_add(0x14));
    gcall(c, gain_fn, [target_this, table, 0xc, gain, 0])?;
    crate::bankmonitor_3::call_music_player_set_song_tag(c, player, kind)?;
    Ok(())
}

/// `mixer->vt[0x20](player + d, 0xc)`, then `MusicPlayer_PathCmdA(player, 0x7f)`; the mixer
/// pointer is reloaded after `peak_bank_gain`.
fn peak_bank_curve(c: &mut Cpu, this: u32) -> R<()> {
    let player = this.wrapping_add(PLAYER);
    let mixer = rd32(c, this.wrapping_add(MIXER));
    vcall(c, mixer, 0x20, player, &[0xc])?;
    crate::bankmonitor_4::call_music_player_path_cmd_a(c, player, 0x7f)?;
    Ok(())
}

/// `void SSXAudioSystem_UpdatePeakMusic(SSXAudioSystem* this)` (0x28e100): when the peak music is
/// dirty, by the peak state: 0 (if game music is on) load the bank for the pending track (or the
/// current race track) and apply its category's gain; 2 (if game music is on and a track is
/// pending) either play a random song (group 0xe..0x10 tracks) or load the track's bank, then
/// clear the pending track; 4 stop the music; anything else (if music is on) restart it (3 with
/// path 0x24). Clears the dirty flag.
pub fn ssx_audio_system_update_peak_music(c: &mut Cpu, this: u32) -> R<()> {
    if read_audio(c, this, |a| a.music_request_pending) == 0 {
        return Ok(());
    }
    let state = read_audio(c, this, |a| a.music_request) as u32;
    match state {
        0 => {
            if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, this)? == 0 {
                with_audio(c, this, |a| a.music_request_pending = 0);
                return Ok(());
            }
            let pending = read_audio(c, this, |a| a.transport_track) as u32;
            let category = if pending == NO_TRACK {
                let _lib = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
                let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
                let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
                let id = rd32(c, track);
                crate::soundsys_25::call_ssx_audio_system_track_to_category(c, id)?
            } else {
                let category =
                    crate::soundsys_25::call_ssx_audio_system_track_to_category(c, pending)?;
                with_audio(c, this, |a| a.transport_track = NO_TRACK as i32);
                category
            };
            match category {
                1 => peak_bank_gain(c, this, 1)?,
                2 => peak_bank_gain(c, this, 2)?,
                _ => peak_bank_gain(c, this, 3)?,
            }
            peak_bank_curve(c, this)?;
            with_audio(c, this, |a| a.music_request_pending = 0);
            Ok(())
        }
        2 => {
            if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, this)? == 0 {
                with_audio(c, this, |a| a.music_request_pending = 0);
                return Ok(());
            }
            let pending = read_audio(c, this, |a| a.transport_track) as u32;
            if pending == NO_TRACK {
                with_audio(c, this, |a| a.music_request_pending = 0);
                return Ok(());
            }
            if call_ssx_audio_system_is_track_id_group4(c, pending)? != 0 {
                crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, this)?;
                crate::bankmanager_4::call_ssx_audio_system_play_music(
                    c,
                    this,
                    0x24,
                    1,
                    0xffff_ffff,
                    0,
                )?;
            } else {
                let track = read_audio(c, this, |a| a.transport_track) as u32;
                let category =
                    crate::soundsys_25::call_ssx_audio_system_track_to_category(c, track)?;
                match category {
                    1 => peak_bank_gain(c, this, 1)?,
                    2 => peak_bank_gain(c, this, 2)?,
                    _ => peak_bank_gain(c, this, 3)?,
                }
                peak_bank_curve(c, this)?;
            }
            with_audio(c, this, |a| a.transport_track = NO_TRACK as i32);
            with_audio(c, this, |a| a.music_request_pending = 0);
            Ok(())
        }
        4 => {
            crate::bankmanager_4::call_ssx_audio_system_play_music(c, this, 0, 0, 0xffff_ffff, 0)?;
            with_audio(c, this, |a| a.music_request_pending = 0);
            Ok(())
        }
        _ => {
            if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, this)? == 0 {
                with_audio(c, this, |a| a.music_request_pending = 0);
                return Ok(());
            }
            let state = read_audio(c, this, |a| a.music_request) as u32;
            let path = if state != 3 { 0 } else { 0x24 };
            crate::bankmanager_4::call_ssx_audio_system_play_music(
                c,
                this,
                path,
                0,
                0xffff_ffff,
                0,
            )?;
            with_audio(c, this, |a| a.music_request_pending = 0);
            Ok(())
        }
    }
}

// --- Music intensity. --------------------------------------------------------------------------

/// `monitor->vt->event(monitor + delta, n)` (slot +0x18 of the monitor vtable).
fn music_monitor_event(c: &mut Cpu, sys: u32, monitor: u32, event: u32) -> R<()> {
    let vt = rd32(c, sys.wrapping_add(MIXER));
    vcall(c, vt, 0x18, monitor, &[event])?;
    Ok(())
}

/// The landed (or replay, or too slow) path: if the jump just ended stop the ambience loop, fire
/// monitor event 8 when music is on and clear the loops-active word; then full base volume and
/// the stored music gain as the overlay level.
fn music_landed(c: &mut Cpu, sys: u32, was_in_air: u32) -> R<()> {
    let monitor = sys.wrapping_add(PLAYER);
    if was_in_air == 1 {
        crate::soundsys::call_ssx_audio_system_stop_ambience_loop(c, sys)?;
        if crate::bankmonitor_3::call_music_player_are_loops_active(c, monitor)? != 0 {
            if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, sys)? != 0 {
                music_monitor_event(c, sys, monitor, 8)?;
            }
            call_music_player_clear_loops_active(c, monitor)?;
        }
    }
    crate::bankmonitor_2::call_music_player_set_song_volume(c, monitor, 0x7f)?;
    let gain = audio_f(c, sys, |a| a.overlay_level);
    let pct = gain * FpuF32(0x42c8_0000);
    let level = sext8(pct.to_i32() as u32);
    crate::bankmonitor_4::call_music_player_set_volume_percent(c, monitor, level)?;
    Ok(())
}

/// `void SSXAudioSystem_UpdateMusicIntensity(SSXAudioSystem* this)` (0x28c8c8): per frame, hold
/// the music while the speed is high enough, write the channel gains and monitor volumes, duck
/// the music by height while in the air (starting the ambience loop and firing monitor event 7
/// on take-off), and on landing (or replay, or too slow) stop the ambience loop, fire event 8
/// and restore full volume.
pub fn ssx_audio_system_update_music_intensity(c: &mut Cpu, sys: u32) -> R<()> {
    // Hold counter.
    let hold = read_audio(c, sys, |a| a.jump_countdown);
    if hold > 0 {
        with_audio(c, sys, |a| a.jump_countdown = hold - 1);
    }

    // The speed driving the intensity: the take-off speed while in a jump, 0 otherwise.
    let rider = crate::audio_update::call_find_rider(c, 0xffff_ffff)?;
    let motion = ssx3_game_ai::rider_accessors::call_get_main_state(c, rider)?;
    let mut speed = FpuF32::ZERO;
    if motion == 1 {
        let air = read_rider(c, rider, |x| x.air_predictor);
        let air_state = read_air_predictor(c, air, |a| a.sim_state as u32);
        let jumping = air_state == 1 || air_state == 3;
        let in_air = rd32(c, GP_IN_AIR);
        if jumping {
            if in_air == 1 {
                speed = audio_f(c, sys, |a| a.jump_air_time);
            } else {
                speed = read_air_predictor(c, air, |a| FpuF32::from_f32(a.total_air_time));
                with_audio(c, sys, |a| {
                    a.jump_max_air_time = f32::from_bits(0);
                    a.jump_air_time = f32::from_bits(speed.0);
                });
            }
        } else if in_air == 1 {
            speed = audio_f(c, sys, |a| a.jump_air_time);
        }
    }

    // Channel gain, the speed threshold and whether the monitor may be driven (play).
    let gain_ptr = crate::audio_update::call_get_channel_gain_ptr(c, sys, 1, 0)?;
    let threshold = rdf(c, GP_THRESHOLD);
    let gain = channel_gain(c, gain_ptr);
    let in_air = rd32(c, GP_IN_AIR);
    let fast = threshold.lt(speed);
    set_audio_f(c, sys, gain, |a| &mut a.overlay_level);
    wr32(c, GP_WAS_IN_AIR, in_air);
    wr32(c, GP_IN_AIR, 0);
    let mut play = false;
    if fast {
        let duck =
            crate::bankmonitor_3::call_music_player_get_duck_to_loops(c, sys.wrapping_add(PLAYER))?;
        if duck == 1
            && crate::soundsys_4::call_ssx_audio_system_is_track_group2_event(c, sys)? == 0
            && crate::soundsys_4::call_ssx_audio_system_is_track_group3_event(c, sys)? == 0
            && crate::bankmanager_5::call_ssxaudio_get_music_trigger(c, sys)? == 0
        {
            play = true;
        }
    }

    let replay = crate::audio_update::call_is_replay_playing(c)? != 0;
    let was_in_air = rd32(c, GP_WAS_IN_AIR);
    if !replay {
        let moving = FpuF32(0x4000_0000).lt(speed);
        if !moving {
            let was_in_air = rd32(c, GP_WAS_IN_AIR);
            return music_landed(c, sys, was_in_air);
        }

        // In a jump: duck the music by the height ratio.
        let air = read_rider(c, rider, |x| x.air_predictor);
        let low_seen = audio_f(c, sys, |a| a.jump_max_air_time);
        let height = read_air_predictor(c, air, |a| FpuF32::from_f32(a.cur_air_time));
        let lower = height.lt(low_seen);
        wr32(c, GP_IN_AIR, 1);
        let low = if lower { low_seen } else { height };
        let was_in_air = rd32(c, GP_WAS_IN_AIR);
        set_audio_f(c, sys, low, |a| &mut a.jump_max_air_time);
        let high;
        if was_in_air != 0 {
            high = audio_f(c, sys, |a| a.jump_volume_air_time);
        } else {
            let air = read_rider(c, rider, |x| x.air_predictor);
            let (h, peak) = read_air_predictor(c, air, |a| {
                (
                    FpuF32::from_f32(a.cur_air_time),
                    FpuF32::from_f32(a.apex_time),
                )
            });
            let half = FpuF32(0x3f00_0000);
            let mut h_high = (peak - h) * half;
            if h_high.lt(half) {
                h_high = half;
            }
            high = h_high + low;
            set_audio_f(c, sys, high, |a| &mut a.jump_volume_air_time);
        }

        let k = rdf(c, GP_SPEED_K);
        let below = low.lt(high);
        let half = FpuF32(0x3f00_0000);
        let one = FpuF32(0x3f80_0000);
        let vmax = FpuF32(0x42fe_0000);
        let vmin = FpuF32(0x41a0_0000);
        let scaled = (speed * k) * half;
        let inv = rdf(c, GP_INV);
        let rest = one - scaled;
        let floor = (rest * vmax).min(vmax).max(vmin);
        let monitor = sys.wrapping_add(PLAYER);

        if below {
            let ratio = low.div(high);
            let t = vmax - ratio * FpuF32(0x42d6_0000);
            let v = t.min(vmax).max(vmin);
            let music_vol = sext8(v.to_i32() as u32);
            if play {
                let gain_ptr = crate::audio_update::call_get_channel_gain_ptr(c, sys, 1, 0)?;
                let gain = channel_gain(c, gain_ptr);
                let n = 0x7fu32.wrapping_sub(music_vol.wrapping_sub(0x14));
                let scaled_gain = gain * inv;
                let g = FpuF32::from_i32(n as i32) * scaled_gain;
                let pct = g * FpuF32(0x42c8_0000);
                set_audio_f(c, sys, g, |a| &mut a.overlay_level);
                let level = sext8(pct.to_i32() as u32);
                crate::bankmonitor_4::call_music_player_set_volume_percent(c, monitor, level)?;
            }
            let d = (vmax - floor) * ratio;
            let v = (vmax - d).min(vmax).max(floor);
            let amb_vol = sext8(v.to_i32() as u32);
            let n = 0x7fu32.wrapping_sub(amb_vol);
            let amb = FpuF32::from_i32(n as i32) * inv;
            set_audio_f(c, sys, amb, |a| &mut a.wind_volume);
            if play {
                crate::bankmonitor_2::call_music_player_set_song_volume(c, monitor, amb_vol)?;
            }
        } else {
            let amb = (vmax - floor) * inv;
            set_audio_f(c, sys, amb, |a| &mut a.wind_volume);
            if play {
                let amb_vol = sext8(floor.to_i32() as u32);
                crate::bankmonitor_2::call_music_player_set_song_volume(c, monitor, amb_vol)?;
                let gain_ptr = crate::audio_update::call_get_channel_gain_ptr(c, sys, 1, 0)?;
                let gain = channel_gain(c, gain_ptr);
                set_audio_f(c, sys, gain, |a| &mut a.overlay_level);
                let pct = gain * FpuF32(0x42c8_0000);
                let level = sext8(pct.to_i32() as u32);
                crate::bankmonitor_4::call_music_player_set_volume_percent(c, monitor, level)?;
            }
        }

        // Ambience gain times the master ambience channel.
        let gain_ptr = crate::audio_update::call_get_channel_gain_ptr(c, sys, 5, 0)?;
        let master = channel_gain(c, gain_ptr);
        let amb_old = audio_f(c, sys, |a| a.wind_volume);
        let was_in_air = rd32(c, GP_WAS_IN_AIR);
        let amb = amb_old * master;
        set_audio_f(c, sys, amb, |a| &mut a.wind_volume);
        if was_in_air != 0 {
            return Ok(());
        }
        // Take-off: start the ambience loop, fire monitor event 7 when the monitor is driven.
        crate::soundsys_13::call_ssx_audio_system_start_ambience_loop(c, sys)?;
        let monitor = sys.wrapping_add(PLAYER);
        if !play {
            return Ok(());
        }
        if crate::bankmonitor_15::call_music_player_attach_loop_bank(c, monitor)? == 0 {
            return Ok(());
        }
        if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, sys)? == 0 {
            return Ok(());
        }
        music_monitor_event(c, sys, monitor, 7)?;
        return Ok(());
    }
    music_landed(c, sys, was_in_air)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_value(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_play_char_select_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_char_select_music)
}

fn e_ssx_audio_system_play_char_select_music(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_char_select_music(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_track_group5(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_group5)
}

fn e_ssx_audio_system_is_track_group5(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_track_group5(c, a.w(0))?))
}

fn a_ssx_audio_system_is_track_group4(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_group4)
}

fn e_ssx_audio_system_is_track_group4(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_track_group4(c, a.w(0))?))
}

fn a_ssx_audio_system_is_race_type6_to11(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_race_type6_to11)
}

fn e_ssx_audio_system_is_race_type6_to11(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_race_type6_to11(c)?))
}

fn a_ssx_audio_system_update_music_intensity(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_music_intensity)
}

fn e_ssx_audio_system_update_music_intensity(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_update_music_intensity(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_peak_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_peak_music)
}

fn e_ssx_audio_system_update_peak_music(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_update_peak_music(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_music_player_clear_loops_active(c: &mut Cpu) {
    adapt(c, e_music_player_clear_loops_active)
}

fn e_music_player_clear_loops_active(c: &mut Cpu, a: &Args) -> Done {
    music_player_clear_loops_active(c, a.w(0));
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_track_id_group0(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_id_group0)
}

fn e_ssx_audio_system_is_track_id_group0(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_is_track_id_group0(a.d(1));
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_track_id_group4(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_id_group4)
}

fn e_ssx_audio_system_is_track_id_group4(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_is_track_id_group4(a.w(1));
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_track_id_group1(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_id_group1)
}

fn e_ssx_audio_system_is_track_id_group1(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_is_track_id_group1(a.w(1));
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_track_id_group2(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_id_group2)
}

fn e_ssx_audio_system_is_track_id_group2(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_is_track_id_group2(a.w(1));
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_track_id_group3(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_id_group3)
}

fn e_ssx_audio_system_is_track_id_group3(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_is_track_id_group3(a.w(1));
    set_ret(c, v as u32);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// MusicPlayer_ClearLoopsActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_clear_loops_active(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4708;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_clear_loops_active)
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
        music_player_clear_loops_active(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackGroup5 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_group5(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3f90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_group5)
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
        let r = ssx_audio_system_is_track_group5(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackGroup4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_group4(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3fe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_group4)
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
        let r = ssx_audio_system_is_track_group4(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackIdGroup4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_id_group4(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4030;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_id_group4)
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
        let v = ssx_audio_system_is_track_id_group4(x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackIdGroup0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_id_group0(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a40e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_id_group0)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_is_track_id_group0(ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackIdGroup1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_id_group1(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4158;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_id_group1)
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
        let v = ssx_audio_system_is_track_id_group1(x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackIdGroup2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_id_group2(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a41c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_id_group2)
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
        let v = ssx_audio_system_is_track_id_group2(x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackIdGroup3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_id_group3(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4238;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_id_group3)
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
        let v = ssx_audio_system_is_track_id_group3(x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsRaceType6to11 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_race_type6_to11(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a42c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_race_type6_to11)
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
        let r = ssx_audio_system_is_race_type6_to11(c);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_fc58,
        a_ssx_audio_system_play_char_select_music,
        "SSXAudioSystem_PlayCharSelectMusic",
    ),
    (
        0x002a_3f90,
        a_ssx_audio_system_is_track_group5,
        "SSXAudioSystem_IsTrackGroup5",
    ),
    (
        0x002a_4030,
        a_ssx_audio_system_is_track_id_group4,
        "SSXAudioSystem_IsTrackIdGroup4",
    ),
    (
        0x002a_40e0,
        a_ssx_audio_system_is_track_id_group0,
        "SSXAudioSystem_IsTrackIdGroup0",
    ),
    (
        0x002a_4158,
        a_ssx_audio_system_is_track_id_group1,
        "SSXAudioSystem_IsTrackIdGroup1",
    ),
    (
        0x002a_41c8,
        a_ssx_audio_system_is_track_id_group2,
        "SSXAudioSystem_IsTrackIdGroup2",
    ),
    (
        0x002a_4238,
        a_ssx_audio_system_is_track_id_group3,
        "SSXAudioSystem_IsTrackIdGroup3",
    ),
    (
        0x002a_42c8,
        a_ssx_audio_system_is_race_type6_to11,
        "SSXAudioSystem_IsRaceType6to11",
    ),
    (
        0x002b_4708,
        a_music_player_clear_loops_active,
        "MusicPlayer_ClearLoopsActive",
    ),
    (
        0x0028_c8c8,
        a_ssx_audio_system_update_music_intensity,
        "SSXAudioSystem_UpdateMusicIntensity",
    ),
    (
        0x0028_e100,
        a_ssx_audio_system_update_peak_music,
        "SSXAudioSystem_UpdatePeakMusic",
    ),
    (
        0x002a_3fe8,
        a_ssx_audio_system_is_track_group4,
        "SSXAudioSystem_IsTrackGroup4",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const AIR_STATE: u32 = 0xac;
    const AIR_TAKEOFF_SPEED: u32 = 0x98;
    const AIR_PEAK: u32 = 0x9c;
    const AIR_HEIGHT: u32 = 0xa0;
    // The audio system's raw offsets of the fixtures.
    const CHAR_SELECT_VOLUME: u32 = 0x6290;
    const PEAK_DIRTY: u32 = 0x6274;
    const PEAK_STATE: u32 = 0x6278;
    const PEAK_TRACK: u32 = 0x6284;
    const HOLD: u32 = 0x6250;
    const AIR_SPEED: u32 = 0x6244;
    const AIR_LOW: u32 = 0x6248;
    const AIR_HIGH: u32 = 0x624c;
    const AMBIENCE_GAIN: u32 = 0x5830;
    const MUSIC_GAIN: u32 = 0x60a0;
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x2130;
    const MAGIC: u32 = 0x5e20_0004;
    /// Where the value wrappers store `v0`.
    const RESULT: u32 = DATA + 0x10000;
    /// Per-callee answer words (so every fake answers the same regardless of call order).
    const A_MUSIC_ENABLED: u32 = DATA + 0x10020;
    const A_GROUP4: u32 = DATA + 0x10024;
    const A_GROUP5: u32 = DATA + 0x10028;
    const A_CATEGORY: u32 = DATA + 0x1002c;
    const A_DUCK: u32 = DATA + 0x10030;
    const A_BIGAIR: u32 = DATA + 0x10034;
    const A_HALFPIPE: u32 = DATA + 0x10038;
    const A_TRIGGER: u32 = DATA + 0x1003c;
    const A_REPLAY: u32 = DATA + 0x10040;
    const A_MOTION: u32 = DATA + 0x10044;
    const A_OVERLAY: u32 = DATA + 0x10048;
    const A_LOOPS: u32 = DATA + 0x1004c;
    /// Journals of the fifth integer argument (`t0`) of the 5-argument calls.
    const J_GAIN_T0: u32 = DATA + 0x10050;
    const J_PLAY_T0: u32 = DATA + 0x10054;
    /// Fixture data.
    const GAIN_TMP: u32 = DATA + 0x10100;
    const BE_INSTANCE: u32 = DATA + 0x10200;
    const BE_IFACE: u32 = DATA + 0x10210;
    const BE_LIBRARY: u32 = DATA + 0x10220;
    const TRACK_REC: u32 = DATA + 0x10300;
    const SYS: u32 = DATA + 0x11000;
    const RIDER_AIR: u32 = 0x788; // `Rider::air_predictor`, written raw
    const RIDER: u32 = DATA + 0x18000;
    const AIR: u32 = DATA + 0x19000;
    const VT: u32 = DATA + 0x1a000;
    const SONG: u32 = DATA + 0x1a100;
    /// Guest functions with override slots, used as the virtual-method targets.
    const VMETH_GAIN: u32 = 0x0011_d660;
    const VMETH_VOL: u32 = 0x0011_d640;
    const VMETH_MON: u32 = 0x0011_d390;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[(r.next_u32() as usize) % of.len()]
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn delta(r: &mut Rng) -> u32 {
        ((r.next_u32() as i16 as i32) & !3) as u32
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn ret_v(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! fake_fn {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $expr:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                let v: u32 = { $expr };
                ret_v($c, v);
            }
        };
    }

    fake_fn!(
        fake_gain_ptr,
        s07,
        OVERRIDE_00287968,
        f_00287968__generated,
        |c| GAIN_TMP
    );
    fake_fn!(
        fake_set_tag,
        s08,
        OVERRIDE_002B49C0,
        f_002b49c0__generated,
        |c| 0
    );
    fake_fn!(
        fake_be_instance,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        |c| BE_INSTANCE
    );
    fake_fn!(
        fake_be_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        |c| BE_IFACE
    );
    fake_fn!(
        fake_be_track_info,
        s01,
        OVERRIDE_00144BC0,
        f_00144bc0__generated,
        |c| TRACK_REC
    );
    fake_fn!(
        fake_group5,
        s08,
        OVERRIDE_002A3FD8,
        f_002a3fd8__generated,
        |c| c.bus.read32(A_GROUP5) & 1
    );
    fake_fn!(
        fake_group4,
        s08,
        OVERRIDE_002A4030,
        f_002a4030__generated,
        |c| c.bus.read32(A_GROUP4) & 1
    );
    fake_fn!(
        fake_music_enabled,
        s07,
        OVERRIDE_0028D960,
        f_0028d960__generated,
        |c| c.bus.read32(A_MUSIC_ENABLED) & 1
    );
    fake_fn!(
        fake_get_be_library,
        s07,
        OVERRIDE_0028B1E8,
        f_0028b1e8__generated,
        |c| BE_LIBRARY
    );
    fake_fn!(
        fake_category,
        s08,
        OVERRIDE_002A1E20,
        f_002a1e20__generated,
        |c| {
            let w = c.bus.read32(A_CATEGORY);
            [0u32, 1, 2, 4][(w & 3) as usize]
        }
    );
    fake_fn!(
        fake_select_random,
        s07,
        OVERRIDE_0028D488,
        f_0028d488__generated,
        |c| 0
    );
    fake_fn!(
        fake_play_music,
        s07,
        OVERRIDE_0028CF98,
        f_0028cf98__generated,
        |c| {
            c.bus.write32(J_PLAY_T0, c.g[T0][0] as u32);
            0
        }
    );
    fake_fn!(
        fake_path_cmd,
        s08,
        OVERRIDE_002B3C28,
        f_002b3c28__generated,
        |c| 0
    );
    fake_fn!(
        fake_find_rider,
        s07,
        OVERRIDE_00285D98,
        f_00285d98__generated,
        |c| RIDER
    );
    fake_fn!(
        fake_motion_state,
        s00,
        OVERRIDE_0011FE98,
        f_0011fe98__generated,
        |c| c.bus.read32(A_MOTION)
    );
    fake_fn!(
        fake_duck,
        s08,
        OVERRIDE_002B4878,
        f_002b4878__generated,
        |c| c.bus.read32(A_DUCK)
    );
    fake_fn!(
        fake_big_air,
        s08,
        OVERRIDE_002A4168,
        f_002a4168__generated,
        |c| c.bus.read32(A_BIGAIR) & 1
    );
    fake_fn!(
        fake_halfpipe,
        s08,
        OVERRIDE_002A41D8,
        f_002a41d8__generated,
        |c| c.bus.read32(A_HALFPIPE) & 1
    );
    fake_fn!(
        fake_music_trigger,
        s07,
        OVERRIDE_0028D898,
        f_0028d898__generated,
        |c| c.bus.read32(A_TRIGGER) & 1
    );
    fake_fn!(
        fake_is_replay,
        s07,
        OVERRIDE_00288AE0,
        f_00288ae0__generated,
        |c| c.bus.read32(A_REPLAY) & 1
    );
    fake_fn!(
        fake_set_overlay,
        s08,
        OVERRIDE_002B3D10,
        f_002b3d10__generated,
        |c| 0
    );
    fake_fn!(
        fake_set_song_volume,
        s08,
        OVERRIDE_002B3C98,
        f_002b3c98__generated,
        |c| 0
    );
    fake_fn!(
        fake_start_ambience,
        s07,
        OVERRIDE_002910E0,
        f_002910e0__generated,
        |c| 0
    );
    fake_fn!(
        fake_start_overlay,
        s08,
        OVERRIDE_002B4620,
        f_002b4620__generated,
        |c| c.bus.read32(A_OVERLAY) & 1
    );
    fake_fn!(
        fake_stop_ambience,
        s07,
        OVERRIDE_002913D8,
        f_002913d8__generated,
        |c| 0
    );
    fake_fn!(
        fake_are_loops,
        s08,
        OVERRIDE_002B46E8,
        f_002b46e8__generated,
        |c| c.bus.read32(A_LOOPS) & 1
    );
    fake_fn!(
        fake_clear_loops,
        s08,
        OVERRIDE_002B4708,
        f_002b4708__generated,
        |c| 0
    );
    fake_fn!(
        fake_v_gain,
        s00,
        OVERRIDE_0011D660,
        f_0011d660__generated,
        |c| {
            c.bus.write32(J_GAIN_T0, c.g[T0][0] as u32);
            0
        }
    );
    fake_fn!(
        fake_v_vol,
        s00,
        OVERRIDE_0011D640,
        f_0011d640__generated,
        |c| 0
    );
    fake_fn!(
        fake_v_monitor,
        s00,
        OVERRIDE_0011D390,
        f_0011d390__generated,
        |c| 0
    );

    /// Hook the fakes into the override slots (once per process) and open the gate for this
    /// machine.
    fn arm(c: &mut Cpu) {
        hook(0x0028_7968, fake_gain_ptr);
        hook(0x002b_49c0, fake_set_tag);
        hook(0x0014_dc80, fake_be_instance);
        hook(0x0014_dd58, fake_be_interface);
        hook(0x0014_4bc0, fake_be_track_info);
        hook(0x002a_3fd8, fake_group5);
        hook(0x002a_4030, fake_group4);
        hook(0x0028_d960, fake_music_enabled);
        hook(0x0028_b1e8, fake_get_be_library);
        hook(0x002a_1e20, fake_category);
        hook(0x0028_d488, fake_select_random);
        hook(0x0028_cf98, fake_play_music);
        hook(0x002b_3c28, fake_path_cmd);
        hook(0x0028_5d98, fake_find_rider);
        hook(0x0011_fe98, fake_motion_state);
        hook(0x002b_4878, fake_duck);
        hook(0x002a_4168, fake_big_air);
        hook(0x002a_41d8, fake_halfpipe);
        hook(0x0028_d898, fake_music_trigger);
        hook(0x0028_8ae0, fake_is_replay);
        hook(0x002b_3d10, fake_set_overlay);
        hook(0x002b_3c98, fake_set_song_volume);
        hook(0x0029_10e0, fake_start_ambience);
        hook(0x002b_4620, fake_start_overlay);
        hook(0x0029_13d8, fake_stop_ambience);
        hook(0x002b_46e8, fake_are_loops);
        hook(0x002b_4708, fake_clear_loops);
        hook(0x0011_d660, fake_v_gain);
        hook(0x0011_d640, fake_v_vol);
        hook(0x0011_d390, fake_v_monitor);
        c.bus.write32(GATE, MAGIC);
    }

    /// A scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                c.pc = entry;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The vtable of the music player / monitor: slots at +0x10, +0x18 and +0x20.
    fn vtable(c: &mut Cpu, r: &mut Rng) {
        put32(c, VT + 0x10, delta(r));
        put32(c, VT + 0x14, VMETH_GAIN);
        put32(c, VT + 0x18, delta(r));
        put32(c, VT + 0x1c, VMETH_MON);
        put32(c, VT + 0x20, delta(r));
        put32(c, VT + 0x24, VMETH_VOL);
    }

    fn base_scene(c: &mut Cpu, r: &mut Rng) {
        vtable(c, r);
        put32(c, SYS + MIXER, VT);
    }

    macro_rules! wrapped_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    // --- PlayCharSelectMusic. ------------------------------------------------------------------
    // No data branches: the two virtual calls and the two direct calls are unconditional.

    #[test]
    fn ssx_audio_system_play_char_select_music_boundary() {
        run(
            a_ssx_audio_system_play_char_select_music,
            0x0028_fc58,
            64,
            &|c, r, _seed| {
                c.pc = 0x0028_fc58;
                base_scene(c, r);
                let rv = r.next_u32();
                let v = pick(r, &[0, 1, 0x7f, 0xffff_ffff, rv]);
                put32(c, SYS + CHAR_SELECT_VOLUME, v);
                let g = r.edge_f32();
                put32(c, GAIN_TMP, g);
                put32(c, J_GAIN_T0, 0);
                args(c, &[SYS]);
            },
        );
    }

    // --- IsTrackGroup5 / IsTrackGroup4. --------------------------------------------------------

    #[test]
    fn ssx_audio_system_is_track_group5_boundary() {
        wrapped_v0!(new_group5, a_ssx_audio_system_is_track_group5);
        run(new_group5, 0x002a_3f90, 64, &|c, r, seed| {
            c.pc = 0x002a_3f90;
            let id = match seed % 6 {
                0 => 0x11,
                1 => 0x15,
                2 => 0x10,
                3 => 0x16,
                4 => r.next_u32(),
                _ => 0x11 + r.next_u32() % 5,
            };
            put32(c, TRACK_REC, id);
            put32(c, A_GROUP5, (seed >> 1) & 1);
            args(c, &[SYS]);
        });
    }

    #[test]
    fn ssx_audio_system_is_track_group4_boundary() {
        wrapped_v0!(new_group4, a_ssx_audio_system_is_track_group4);
        run(new_group4, 0x002a_3fe8, 64, &|c, r, seed| {
            c.pc = 0x002a_3fe8;
            let id = match seed % 6 {
                0 => 0xe,
                1 => 0x10,
                2 => 0xd,
                3 => 0x11,
                4 => r.next_u32(),
                _ => 0xe + r.next_u32() % 3,
            };
            put32(c, TRACK_REC, id);
            put32(c, A_GROUP4, (seed >> 1) & 1);
            args(c, &[SYS]);
        });
    }

    // --- Next sibling track-id group 4..0 predicates. ------------------------------------------

    // Branches: none; the boundary values cover the first id, the last, one before and one after.

    #[test]
    fn ssx_audio_system_is_track_id_group0_boundary() {
        wrapped_v0!(new_group0, a_ssx_audio_system_is_track_id_group0);
        fakes::boundary_mapped(
            new_group0,
            64,
            &|c, seed| {
                c.pc = 0x002a_40e0;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_40e0, 0);
                args(c, &[SYS]);
                let id: u64 = match seed % 8 {
                    0 => 0,
                    1 => 4,
                    2 => 5,
                    3 => 0xffff_ffff,
                    4 => 0x1_0000_0000,
                    5 => 0x1_0000_0003,
                    6 => r.next_u32() as u64,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                c.g[A1][0] = id;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_is_track_id_group4_boundary() {
        wrapped_v0!(new_group4_id, a_ssx_audio_system_is_track_id_group4);
        fakes::boundary_mapped(
            new_group4_id,
            64,
            &|c, seed| {
                c.pc = 0x002a_4030;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_4030, 0);
                args(c, &[SYS]);
                let low = match seed % 9 {
                    0 => 0xdu32,
                    1 => 0xe,
                    2 => 0x10,
                    3 => 0x11,
                    4 => 0,
                    5 => 0xffff_ffff,
                    6 => 0x8000_000e,
                    7 => r.next_u32(),
                    _ => 0xe + r.next_u32() % 3,
                };
                let high = if seed & 1 == 0 {
                    0u64
                } else {
                    r.next_u32() as u64
                };
                c.g[A1][0] = (high << 32) | low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_is_track_id_group1_boundary() {
        wrapped_v0!(new_group1, a_ssx_audio_system_is_track_id_group1);
        fakes::boundary_mapped(
            new_group1,
            64,
            &|c, seed| {
                c.pc = 0x002a_4158;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_4158, 0);
                args(c, &[SYS]);
                let low = match seed % 9 {
                    0 => 4u32,
                    1 => 5,
                    2 => 7,
                    3 => 8,
                    4 => 0,
                    5 => 0xffff_ffff,
                    6 => 0x8000_0005,
                    7 => r.next_u32(),
                    _ => 5 + r.next_u32() % 3,
                };
                let high = if seed & 1 == 0 {
                    0u64
                } else {
                    r.next_u32() as u64
                };
                c.g[A1][0] = (high << 32) | low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_is_track_id_group2_boundary() {
        wrapped_v0!(new_group2, a_ssx_audio_system_is_track_id_group2);
        fakes::boundary_mapped(
            new_group2,
            64,
            &|c, seed| {
                c.pc = 0x002a_41c8;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_41c8, 0);
                args(c, &[SYS]);
                let low = match seed % 9 {
                    0 => 7u32,
                    1 => 8,
                    2 => 0xa,
                    3 => 0xb,
                    4 => 0,
                    5 => 0xffff_ffff,
                    6 => 0x8000_0008,
                    7 => r.next_u32(),
                    _ => 8 + r.next_u32() % 3,
                };
                let high = if seed & 1 == 0 {
                    0u64
                } else {
                    r.next_u32() as u64
                };
                c.g[A1][0] = (high << 32) | low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_is_track_id_group3_boundary() {
        wrapped_v0!(new_group3, a_ssx_audio_system_is_track_id_group3);
        fakes::boundary_mapped(
            new_group3,
            64,
            &|c, seed| {
                c.pc = 0x002a_4238;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_4238, 0);
                args(c, &[SYS]);
                let low = match seed % 9 {
                    0 => 0xau32,
                    1 => 0xb,
                    2 => 0xd,
                    3 => 0xe,
                    4 => 0,
                    5 => 0xffff_ffff,
                    6 => 0x8000_000b,
                    7 => r.next_u32(),
                    _ => 0xb + r.next_u32() % 3,
                };
                let high = if seed & 1 == 0 {
                    0u64
                } else {
                    r.next_u32() as u64
                };
                c.g[A1][0] = (high << 32) | low as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IsRaceType6to11. ----------------------------------------------------------------------
    // Branches: below 6 (including the negative byte), 6..11, 12 and above.

    #[test]
    fn ssx_audio_system_is_race_type6_to11_boundary() {
        wrapped_v0!(new_race, a_ssx_audio_system_is_race_type6_to11);
        run(new_race, 0x002a_42c8, 64, &|c, _r, seed| {
            c.pc = 0x002a_42c8;
            let v = [0u8, 5, 6, 7, 11, 12, 13, 0x7f, 0x80, 0xff];
            c.bus.write8(0x0053_5c12, v[(seed as usize) % v.len()]);
            args(c, &[SYS]);
        });
    }

    // --- MusicPlayer_ClearLoopsActive. ---------------------------------------------------------

    #[test]
    fn music_player_clear_loops_active_boundary() {
        fakes::boundary_mapped(
            a_music_player_clear_loops_active,
            64,
            &|c, seed| {
                c.pc = 0x002b_4708;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_4708, 0);
                args(c, &[SYS]);
                let song = if seed % 3 == 0 { 0 } else { SONG };
                put32(c, SYS + 0x408, song);
                let rv = r.next_u32();
                let v = pick(&mut r, &[1, 0xffff_ffff, rv]);
                put32(c, SONG + 0x4c, v);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UpdatePeakMusic. ----------------------------------------------------------------------
    // Branches (all 32 combinations of enabled/group4/category/pending per state bucket, over
    // 416 seeds): dirty off; state 0 (disabled, enabled with no pending track or a pending track,
    // three categories), state 2 (disabled, no pending track, random song for ids 0xe..0x10,
    // other tracks in three categories), state 4, state 3 and other states with music on/off.

    fn peak_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        base_scene(c, r);
        let idx = (seed % 13) as usize;
        let t = seed / 13;
        let states = [0u32, 0, 0, 0, 2, 2, 2, 2, 4, 3, 1, 5, 0];
        put32(c, SYS + PEAK_DIRTY, if idx == 12 { 0 } else { 1 });
        put32(c, SYS + PEAK_STATE, states[idx]);
        let pending = if (t & 16) == 0 {
            NO_TRACK
        } else {
            let items = [0u32, 0xe, 0xf, 0x10, 0x11, 0x15, 0x16];
            let j = (r.next_u32() as usize) % items.len();
            items[j]
        };
        put32(c, SYS + PEAK_TRACK, pending);
        put32(c, A_MUSIC_ENABLED, t & 1);
        put32(c, A_GROUP4, (t >> 1) & 1);
        put32(c, A_CATEGORY, (t >> 2) & 3);
        let id = r.next_u32() % 0x20;
        put32(c, TRACK_REC, id);
        let g = r.edge_f32();
        put32(c, GAIN_TMP, g);
        put32(c, J_GAIN_T0, 0);
        put32(c, J_PLAY_T0, 0);
        args(c, &[SYS]);
    }

    #[test]
    fn ssx_audio_system_update_peak_music_boundary() {
        run(
            a_ssx_audio_system_update_peak_music,
            0x0028_e100,
            416,
            &|c, r, seed| {
                c.pc = 0x0028_e100;
                peak_fixture(c, r, seed)
            },
        );
    }

    // --- UpdateMusicIntensity. -----------------------------------------------------------------

    fn intensity_base(c: &mut Cpu, r: &mut Rng) {
        base_scene(c, r);
        put32(c, RIDER + RIDER_AIR, AIR);
        put32(c, SYS + HOLD, 0);
        put32(c, SYS + AIR_SPEED, 0);
        put32(c, SYS + AIR_LOW, 0);
        put32(c, SYS + AIR_HIGH, 0);
        put32(c, SYS + MUSIC_GAIN, 0);
        put32(c, SYS + AMBIENCE_GAIN, 0);
        put32(c, AIR + AIR_STATE, 0);
        put32(c, AIR + AIR_TAKEOFF_SPEED, 0);
        put32(c, AIR + AIR_PEAK, 0);
        put32(c, AIR + AIR_HEIGHT, 0);
        put32(c, GP_IN_AIR, 0);
        put32(c, GP_WAS_IN_AIR, 0);
        put32(c, GP_THRESHOLD, 0);
        put32(c, GP_SPEED_K, 0.842_519_7f32.to_bits());
        put32(c, GP_INV, (1.0f32 / 127.0).to_bits());
        put32(c, GAIN_TMP, 0.5f32.to_bits());
        for a in [
            A_DUCK,
            A_BIGAIR,
            A_HALFPIPE,
            A_TRIGGER,
            A_REPLAY,
            A_MOTION,
            A_OVERLAY,
            A_LOOPS,
            A_MUSIC_ENABLED,
        ] {
            put32(c, a, 0);
        }
        put32(c, J_GAIN_T0, 0);
        put32(c, J_PLAY_T0, 0);
        args(c, &[SYS]);
    }

    // Group 1: the hold counter (stored or not), the seven speed paths and the six threshold /
    // play decisions (fast off, duck not 1, big-air event, halfpipe event, trigger nonzero, play),
    // with the replay branch taking the landed path.
    fn intensity_group1(c: &mut Cpu, r: &mut Rng, seed: u32) {
        intensity_base(c, r);
        let s = seed % 84;
        let speed_case = s % 7;
        let hold_case = (s / 7) % 2;
        let play_case = (s / 14) % 6;
        put32(c, SYS + HOLD, if hold_case == 0 { 1 } else { 0xffff_ffff });
        put32(c, A_MOTION, if speed_case == 0 { 0 } else { 1 });
        put32(
            c,
            AIR + AIR_STATE,
            match speed_case {
                2 | 5 => 3,
                4 => 1,
                6 => 2,
                _ => 1,
            },
        );
        put32(
            c,
            GP_IN_AIR,
            match speed_case {
                1 | 2 | 3 => 1,
                _ => 0,
            },
        );
        let speed_bits = 4.0f32.to_bits();
        put32(
            c,
            SYS + AIR_SPEED,
            if (1..=3).contains(&speed_case) {
                speed_bits
            } else {
                0
            },
        );
        put32(
            c,
            AIR + AIR_TAKEOFF_SPEED,
            if speed_case == 4 || speed_case == 5 {
                speed_bits
            } else {
                0
            },
        );
        put32(
            c,
            GP_THRESHOLD,
            if play_case == 0 {
                5.0f32.to_bits()
            } else {
                (-1.0f32).to_bits()
            },
        );
        let (duck, big, half, trig) = match play_case {
            0 | 1 => (0, 0, 0, 0),
            2 => (1, 1, 0, 0),
            3 => (1, 0, 1, 0),
            4 => (1, 0, 0, 1),
            _ => (1, 0, 0, 0),
        };
        put32(c, A_DUCK, duck);
        put32(c, A_BIGAIR, big);
        put32(c, A_HALFPIPE, half);
        put32(c, A_TRIGGER, trig);
        put32(c, A_REPLAY, 1);
        put32(c, A_OVERLAY, 1);
        put32(c, A_LOOPS, 1);
        put32(c, A_MUSIC_ENABLED, 1);
    }

    // Group 2: the landed path: the was-in-air word 0, 2 or 1; loops inactive (skip), loops
    // active with music off (clear only), loops active with music on (monitor event 8 and clear).
    fn intensity_group2(c: &mut Cpu, r: &mut Rng, seed: u32) {
        intensity_base(c, r);
        let land_case = seed % 5;
        let wa = match land_case {
            0 => 0,
            1 => 2,
            _ => 1,
        };
        put32(c, GP_IN_AIR, wa);
        put32(c, A_MOTION, 0);
        put32(c, A_REPLAY, 1);
        put32(c, GP_THRESHOLD, 1.0f32.to_bits());
        if land_case == 3 || land_case == 4 {
            put32(c, A_LOOPS, 1);
        }
        if land_case == 4 {
            put32(c, A_MUSIC_ENABLED, 1);
        }
        let g = r.edge_f32();
        put32(c, GAIN_TMP, g);
    }

    // Group 3: the in-air path with every combination of: was-in-air (first frame computes
    // AIR_HIGH and clamps it at 0.5, or later frame loads it), low below/not below high, play
    // on/off, and take-off monitor path (overlay off, music off, event 7).
    fn intensity_group3(c: &mut Cpu, r: &mut Rng, seed: u32) {
        intensity_base(c, r);
        let case = seed % 64;
        let in_air = (case & 1) != 0;
        let play = (case & 2) != 0;
        let clamp = (case & 4) != 0;
        let stored_below = (case & 8) != 0;
        let takeoff = (case >> 4) % 3;
        put32(c, GP_IN_AIR, if in_air { 1 } else { 0 });
        put32(c, A_MOTION, 1);
        put32(c, AIR + AIR_STATE, 1);
        let speed_bits = 4.0f32.to_bits();
        put32(c, SYS + AIR_SPEED, speed_bits);
        put32(c, AIR + AIR_TAKEOFF_SPEED, speed_bits);
        put32(c, SYS + AIR_LOW, 1.0f32.to_bits());
        put32(
            c,
            SYS + AIR_HIGH,
            if stored_below {
                3.0f32.to_bits()
            } else {
                1.0f32.to_bits()
            },
        );
        put32(c, AIR + AIR_HEIGHT, 2.0f32.to_bits());
        let peak = if clamp { 2.4f32 } else { 12.0f32 };
        put32(c, AIR + AIR_PEAK, peak.to_bits());
        put32(
            c,
            GP_THRESHOLD,
            if play {
                1.0f32.to_bits()
            } else {
                5.0f32.to_bits()
            },
        );
        put32(c, A_REPLAY, 0);
        put32(c, A_DUCK, if play { 1 } else { 0 });
        put32(c, A_BIGAIR, 0);
        put32(c, A_HALFPIPE, 0);
        put32(c, A_TRIGGER, 0);
        put32(
            c,
            A_OVERLAY,
            match takeoff {
                0 => 0,
                _ => 1,
            },
        );
        put32(
            c,
            A_MUSIC_ENABLED,
            match takeoff {
                2 => 1,
                _ => 0,
            },
        );
        put32(c, A_LOOPS, 0);
        let g = r.edge_f32();
        put32(c, GAIN_TMP, g);
        let amb = r.edge_f32();
        put32(c, SYS + AMBIENCE_GAIN, amb);
    }

    #[test]
    fn ssx_audio_system_update_music_intensity_boundary() {
        run(
            a_ssx_audio_system_update_music_intensity,
            0x0028_c8c8,
            84,
            &|c, r, seed| intensity_group1(c, r, seed),
        );
        run(
            a_ssx_audio_system_update_music_intensity,
            0x0028_c8c8,
            20,
            &|c, r, seed| intensity_group2(c, r, seed),
        );
        run(
            a_ssx_audio_system_update_music_intensity,
            0x0028_c8c8,
            64,
            &|c, r, seed| intensity_group3(c, r, seed),
        );
    }
}
