//! `bankmanager_6` (sound system, bank manager/monitor, audio and stream states): the music
//! event timer callback, the music cue handler, the main music-event handler, the music stop
//! and the music state-change handler.
//!
//! The audio system, its music player monitor and the game globals stay in guest RAM at their
//! addresses, through the named offsets below. Everything the old bodies call is still
//! register-level (the monitor queue, the music player, the speech system, the BE library,
//! the track predicates and the mixer vtable slots), so every call stays a `gcall` / `call_ptr`
//! by address to keep the call logs identical. `BankMonitor_Create` and
//! `Monitor_DestroyAll1` take eight / two register arguments, some of them full 64-bit timer
//! words, so `gcall_w` builds whole 64-bit lanes; `f12` is set where the old bodies load or
//! move a float before a call.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, incidental
//! scratch registers and stale caller-saved arguments of callees that do not read them.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, read_audio, with_audio};
use ssx3_game_base::race::Ai;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MUSIC_SYS_SET_MUSIC_STATE: u32 = 0x002b_3bc0;

const MONITOR_CREATE: u32 = 0x002a_dca0;
const MONITOR_DESTROY_ALL: u32 = 0x002a_dde0;

// --- Guest data. -------------------------------------------------------------------------------

/// The inline music player / monitor at `self + 0x118` (the address passed as `player`).
const AUDIO_PLAYER: u32 = 0x118;
#[cfg(test)]
const AUDIO_530: u32 = 0x530;
/// The mixer descriptor pointer (`lw(self + 0x5558)`).
const AUDIO_MIXER_VT: u32 = 0x5558;
/// The speech-system instance at `self + 0x5560`.
const AUDIO_SPEECH: u32 = 0x5560;
#[cfg(test)]
const AUDIO_574C: u32 = 0x574c;
#[cfg(test)]
const AUDIO_5754: u32 = 0x5754;
#[cfg(test)]
const AUDIO_576C: u32 = 0x576c;
#[cfg(test)]
const AUDIO_5770: u32 = 0x5770;
#[cfg(test)]
const AUDIO_5774: u32 = 0x5774;
#[cfg(test)]
const AUDIO_5778: u32 = 0x5778;
#[cfg(test)]
const AUDIO_577C: u32 = 0x577c;
#[cfg(test)]
const AUDIO_5780: u32 = 0x5780;
#[cfg(test)]
const AUDIO_5784: u32 = 0x5784;
#[cfg(test)]
const AUDIO_578C: u32 = 0x578c;
/// The per-track word array at `self + 0x579c`.
const AUDIO_TRACK_ARRAY: u32 = 0x579c;
#[cfg(test)]
const AUDIO_57D4: u32 = 0x57d4;
#[cfg(test)]
const AUDIO_57D8: u32 = 0x57d8;
#[cfg(test)]
const AUDIO_57DC: u32 = 0x57dc;
#[cfg(test)]
const AUDIO_5814: u32 = 0x5814;
#[cfg(test)]
const AUDIO_6254: u32 = 0x6254;
#[cfg(test)]
const AUDIO_6258: u32 = 0x6258;
#[cfg(test)]
const AUDIO_627C: u32 = 0x627c;
#[cfg(test)]
const AUDIO_6284: u32 = 0x6284;
#[cfg(test)]
const AUDIO_62B8: u32 = 0x62b8;

/// `MusicEvent` fields.
const EVENT_FIELD1C: u32 = 0x1c;
const EVENT_FIELD20: u32 = 0x20;

/// The 64-bit timer constants loaded (`ldl`/`ldr`) into argument registers.
const TIMER_A: u32 = 0x004a_3648;
const TIMER_B: u32 = 0x004a_3650;
const TIMER_C: u32 = 0x004a_3658;

/// The gain table pointer passed to the mixer gain method (`0x4a0000 + 0x3628`).
const GAIN_TABLE: u32 = 0x004a_3628;
/// The game's global music-state start flag (read by `OnMusicSetEventState`).
const GP_FLAG_530: i32 = 0x530;
/// The game global root pointer (`gp - 0x848`).
const GP_GAME_PTR: i32 = -0x848;
/// The float loaded into `f12` before `SSXAudio_StopTone` (`gp - 0x45c8`).
const GP_STOP_TONE_F12: i32 = -0x45c8;
/// The hard-coded game-mode byte compared by the race-start path.
const GAME_MODE_BYTE: u32 = 0x0053_5c10;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn lh32(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    let gp = c.g[GP][0] as u32;
    let a = if off >= 0 {
        gp.wrapping_add(off as u32)
    } else {
        gp.wrapping_sub(off.unsigned_abs())
    };
    rd(c, a)
}

/// Call `f` with eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`) and return
/// `v0`'s low word (the callers that need this take full 64-bit timer words).
fn gcall_w(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u32> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// A word of the audio system `audio` (`field`, an int).
fn get(c: &mut Cpu, audio: u32, field: fn(&SsxAudio) -> i32) -> u32 {
    read_audio(c, audio, |a| field(a) as u32)
}

/// Set a word of the audio system `audio` (`field`, an int).
fn put(c: &mut Cpu, audio: u32, field: fn(&mut SsxAudio) -> &mut i32, value: u32) {
    with_audio(c, audio, |a| *field(a) = value as i32);
}

/// `first_time_on_track[track]` (a track past the 23 stays guest bytes).
fn get_track(c: &mut Cpu, audio: u32, track: u32) -> u32 {
    let typed = read_audio(c, audio, |a| {
        a.first_time_on_track.get(track as usize).map(|v| *v as u32)
    });
    typed.unwrap_or_else(|| {
        rd(
            c,
            audio
                .wrapping_add(AUDIO_TRACK_ARRAY)
                .wrapping_add(track << 2),
        )
    })
}

fn set_track(c: &mut Cpu, audio: u32, track: u32, value: u32) {
    let typed = with_audio(c, audio, |a| {
        a.first_time_on_track
            .get_mut(track as usize)
            .map(|v| *v = value as i32)
    });
    if typed.is_none() {
        wr(
            c,
            audio
                .wrapping_add(AUDIO_TRACK_ARRAY)
                .wrapping_add(track << 2),
            value,
        );
    }
}

/// A word of the monitor timer record `event` the music callbacks get (`monitor_instance[i]`'s
/// `data1`/`data2`, inside the audio system: read through a peek).
fn event_word(c: &mut Cpu, event: u32, offset: u32) -> u32 {
    let at = event.wrapping_add(offset);
    c.peek_at(&[event], |c| rd(c, at))
}

/// `lw(lw(self + 0x118)) + 0x1d8`: the bank monitor / queue object for `self` (both words are
/// virtual-base pointers, typed `VbPtr`s read with `vbase`).
fn monitor_of(c: &mut Cpu, self_: u32) -> u32 {
    let p = vbase(c, self_.wrapping_add(AUDIO_PLAYER));
    vbase(c, p).wrapping_add(0x1d8)
}

/// Call mixer slot 4 (`vt + 0x20` delta, `vt + 0x24` func) with `(player + delta, arg)`.
fn mixer_slot0x20(c: &mut Cpu, vt: u32, player: u32, a1: u64) -> R<u32> {
    let delta = lh32(c, vt.wrapping_add(0x20));
    let func = rd(c, vt.wrapping_add(0x24));
    gcall_w(
        c,
        func,
        [sx(player.wrapping_add(delta)), a1, 0, 0, 0, 0, 0, 0],
    )
}

// --- Music event timer callback. ---------------------------------------------------------------

/// `int SSXAudioSystem_MusicEventTimerCallback(SSXAudioSystem* self, MusicEvent* ev)`
/// (0x28e510): play the event's cue through the music player (mixer slot 4) and return 1.
pub fn ssxaudio_music_event_timer_callback(c: &mut Cpu, self_: u32, event: u32) -> R<u32> {
    let vt = rd(c, self_.wrapping_add(AUDIO_MIXER_VT));
    let cue = event_word(c, event, EVENT_FIELD1C);
    let player = self_.wrapping_add(AUDIO_PLAYER);
    mixer_slot0x20(c, vt, player, sx(cue))?;
    Ok(1)
}

// --- Stop music. -------------------------------------------------------------------------------

/// `void SSXAudioSystem_StopMusic(SSXAudioSystem* self)` (0x28fc38): stop the music player.
pub fn ssxaudio_stop_music(c: &mut Cpu, self_: u32) -> R<()> {
    ssx3_game_fe::menu_audio_control_support::call_stop_song_adapter(
        c,
        self_.wrapping_add(AUDIO_PLAYER),
    )?;
    Ok(())
}

// --- Music state-change handler. ---------------------------------------------------------------

/// `int SSXAudioSystem_OnMusicSetEventState(SSXAudioSystem* self, int code)` (0x28f3c8):
/// forward the code to the music player and return its changed flag. When no song is tagged
/// and the code is a song-end code (10, 11 or 18), silence the monitor (mixer slot 3 with
/// event 8) if the global start flag is set, and clear `self + 0x530`.
pub fn ssx_audio_on_music_set_event_state(c: &mut Cpu, self_: u32, code: u64) -> R<u32> {
    let player = self_.wrapping_add(AUDIO_PLAYER);
    let changed = gcall_w(
        c,
        MUSIC_SYS_SET_MUSIC_STATE,
        [sx(player), code, 0, 0, 0, 0, 0, 0],
    )?;
    let tag = crate::bankmonitor_3::call_music_player_get_song_tag(c, player)?;
    if tag != 0xffff_ffff {
        return Ok(changed);
    }
    let rel = (code as u32).wrapping_sub(0xa);
    let song_end = sx(rel) < 2;
    if !song_end && code != 0x12 {
        return Ok(changed);
    }
    let flag = gp_word(c, GP_FLAG_530);
    if flag != 1 {
        put(c, self_, |a| &mut a.music_song_playing, 0);
    } else {
        let vt = rd(c, self_.wrapping_add(AUDIO_MIXER_VT));
        let delta = lh32(c, vt.wrapping_add(0x18));
        let func = rd(c, vt.wrapping_add(0x1c));
        gcall(c, func, [player.wrapping_add(delta), 8])?;
        put(c, self_, |a| &mut a.music_song_playing, 0);
    }
    Ok(changed)
}

// --- Music cue handler. ------------------------------------------------------------------------

/// `bool SSXAudioSystem_OnMusicCue(SSXAudioSystem* self, MusicEvent* ev)` (0x28e548): handle
/// the cue state in `ev + 0x1c` (0, 1/2, 3/4/5, 7), muting and restarting the speech system,
/// updating the track locks and queueing the announcement. Returns 1.
pub fn ssx_audio_system_on_music_cue(c: &mut Cpu, self_: u32, event: u32) -> R<u32> {
    let s1 = self_;
    let s3 = event;
    let mut v1 = event_word(c, s3, EVENT_FIELD1C);
    if v1 == 0 {
        let s0 = s1.wrapping_add(AUDIO_SPEECH);
        ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(c, s0, 0)?;
        crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, s1, 1, 0)?;
        crate::bankmonitor_9::call_speech_system_cancel_pending_instance(c, s0, 0)?;
        if crate::bankmanager_2::call_ssx_audio_system_is_race_type6_to11(c)? != 0 {
            return Ok(1);
        }
        put(c, s1, |a| &mut a.pending_peak_line_8378, 1);
        let _lib = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
        let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
        let id = rd(c, track);
        let category = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, id)?;
        if category != 1 {
            return Ok(1);
        }
        put(c, s1, |a| &mut a.pending_line_8492, category);
        put(c, s1, |a| &mut a.line_8492_played, 2);
        set_track(c, s1, 14, 0);
        return Ok(1);
    }
    if v1.wrapping_sub(1) < 2 {
        let s0 = s1.wrapping_add(AUDIO_SPEECH);
        ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(c, s0, 0)?;
        v1 = event_word(c, s3, EVENT_FIELD1C);
        let a1 = if v1 != 2 { 1 } else { 0 };
        crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, s1, a1, 1)?;
        crate::bankmonitor_9::call_speech_system_cancel_pending_instance(c, s0, 0)?;
        if crate::bankmanager_2::call_ssx_audio_system_is_race_type6_to11(c)? != 0 {
            return Ok(1);
        }
        put(c, s1, |a| &mut a.pending_between_events_line, 1);
        return Ok(1);
    }
    if v1 != 3 && v1 != 5 && v1 != 4 {
        if v1 != 7 {
            return Ok(1);
        }
        // State 7: purge/restart speech, store the current sed value, then clear one of the
        // two track-announcement locks by category.
        let s0 = s1.wrapping_add(AUDIO_SPEECH);
        ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(c, s0, 0)?;
        crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, s1, 1, 0)?;
        crate::bankmonitor_9::call_speech_system_cancel_pending_instance(c, s0, 0)?;
        let player = s1.wrapping_add(AUDIO_PLAYER);
        put(c, s1, |a| &mut a.song_announce_pending, 1);
        put(c, s1, |a| &mut a.pending_peak_line_8491, 1);
        let sed = crate::bankmonitor_3::call_music_player_get_selected_song_sed_value(c, player)?;
        put(c, s1, |a| &mut a.song_announce_num, sed);
        let _lib = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
        let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
        let id = rd(c, track);
        let category = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, id)?;
        if category != 2 {
            set_track(c, s1, 16, 0);
        } else {
            set_track(c, s1, 15, 0);
        }
        return Ok(1);
    }
    // States 3, 4 and 5.
    let pending = event_word(c, s3, EVENT_FIELD20);
    if pending == 0xffff_ffff {
        return Ok(1);
    }
    let st = event_word(c, s3, EVENT_FIELD1C);
    if st != 5 {
        let s0 = s1.wrapping_add(AUDIO_SPEECH);
        ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(c, s0, 0)?;
        let st2 = event_word(c, s3, EVENT_FIELD1C);
        let a1 = if st2 != 4 { 1 } else { 0 };
        crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, s1, a1, 0)?;
        crate::bankmonitor_9::call_speech_system_cancel_pending_instance(c, s0, 0)?;
    }
    if crate::bankmanager_2::call_ssx_audio_system_is_race_type6_to11(c)? != 0 {
        put(c, s1, |a| &mut a.song_announce_pending, 1);
    } else {
        let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        let iface = ssx3_game_be::library::call_be_library_get_interface(c, 1)?;
        let locked =
            ssx3_game_be::beintplayer::call_be_new_player_int_get_rider_state_flag(c, iface, 0, 1)?;
        if locked == 0 {
            put(c, s1, |a| &mut a.song_announce_pending, 1);
        } else {
            let _lib = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
            let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
            let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
            let id = rd(c, track);
            let category = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, id)?;
            if category != 1 {
                put(c, s1, |a| &mut a.song_announce_pending, 1);
            } else {
                let s2 = get_track(c, s1, id);
                if s2 != category {
                    put(c, s1, |a| &mut a.song_announce_pending, 1);
                } else {
                    let g0 = crate::bankmanager_2::call_ssx_audio_system_is_track_id_group0(c, id)?;
                    if g0 != 0 {
                        put(c, s1, |a| &mut a.pending_location_line, s2);
                    } else {
                        let g1 =
                            crate::bankmanager_2::call_ssx_audio_system_is_track_id_group1(c, id)?;
                        if g1 != 0 {
                            put(c, s1, |a| &mut a.pending_location_line, s2);
                        }
                    }
                    set_track(c, s1, id, 0);
                    put(c, s1, |a| &mut a.song_announce_pending, 1);
                }
            }
        }
    }
    let e20 = event_word(c, s3, EVENT_FIELD20);
    put(c, s1, |a| &mut a.song_announce_num, e20);
    Ok(1)
}

// --- Main music event handler. -----------------------------------------------------------------

/// `int SSXAudioSystem_HandleMusicEvent(SSXAudioSystem* self, int id, int flag)` (0x28e8c0):
/// react to a music event of the audio system. Event 19 is the race-start path (back-country
/// and hub routing, peak-challenge speech and race-bank timers); event 20 resets the music
/// state, destroys the monitor entries, stops the tone/wipeout sounds and starts the race
/// music; events 21..25 update the music tier; anything else is forwarded to the mixer
/// vtable slot 4 with the event id.
pub fn ssx_audio_system_handle_music_event(c: &mut Cpu, self_: u32, id: u64, flag: u64) -> R<u32> {
    let s3 = self_;
    if id != 0x13 {
        return handle_other_music_event(c, s3, id, flag);
    }
    if flag == 0 || get(c, s3, |a| a.race_music_on) == 0 {
        return handle_other_music_event(c, s3, id, flag);
    }
    // Event 19 (race start).
    let in_backcountry = crate::bankmanager_2::call_ssx_audio_system_is_track_group4(c, s3)? != 0;
    let flag578c = get(c, s3, |a| a.first_time_on_peak);
    if !in_backcountry {
        if flag578c == 0 {
            return race_start_hub(c, s3);
        }
        return race_start_music(c, s3);
    }
    if flag578c == 0 {
        return race_start_speech(c, s3);
    }
    race_start_music(c, s3)
}

fn handle_other_music_event(c: &mut Cpu, s3: u32, id: u64, flag: u64) -> R<u32> {
    if id == 0x14 {
        if flag == 0 {
            return Ok(1);
        }
        return music_event_race_end(c, s3);
    }
    let rel = sx((id as u32).wrapping_sub(0x15));
    if rel < 5 {
        // Events 21..25: update the music tier.
        if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, s3)? == 0 {
            // The old body returns the disabled answer without touching +0x6258.
            return Ok(0);
        }
        crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, s3)?;
        ssx3_game_fe::menu_audio_control_support::call_fade_out_adapter(
            c,
            s3.wrapping_add(AUDIO_PLAYER),
            0x3f80_0000,
        )?;
        let monitor = monitor_of(c, s3);
        let timer = c.ld(TIMER_A);
        return gcall_w(
            c,
            MONITOR_CREATE,
            [sx(monitor), 0xbb8, timer, 0, 3, 1, 0, 0],
        );
    }
    let vt = rd(c, s3.wrapping_add(AUDIO_MIXER_VT));
    let player = s3.wrapping_add(AUDIO_PLAYER);
    mixer_slot0x20(c, vt, player, id)
}

/// Event 19, no backcountry and `self + 0x578c == 0`: hub speech path.
fn race_start_hub(c: &mut Cpu, s3: u32) -> R<u32> {
    if crate::bankmanager_2::call_ssx_audio_system_is_track_group5(c, s3)? == 0 {
        put(c, s3, |a| &mut a.bonus_line_queued, 0);
        return Ok(0);
    }
    let v = get(c, s3, |a| a.bonus_line_queued);
    if v != 0 {
        put(c, s3, |a| &mut a.bonus_line_queued, 0);
        return Ok(v);
    }
    crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, s3, 0, 1)?;
    crate::bankmonitor_9::call_speech_system_cancel_pending_instance(
        c,
        s3.wrapping_add(AUDIO_SPEECH),
        0,
    )?;
    put(c, s3, |a| &mut a.pending_between_events_line, 1);
    put(c, s3, |a| &mut a.bonus_line_queued, 0);
    Ok(1)
}

/// Event 19, `self + 0x578c == 0` and in backcountry: byte 5/6 starts speech, else arm timers
/// and call the monitor start slot.
fn race_start_speech(c: &mut Cpu, s3: u32) -> R<u32> {
    if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, s3)? == 0 {
        put(c, s3, |a| &mut a.bonus_line_queued, 0);
        return Ok(0);
    }
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let mode = c.lb(GAME_MODE_BYTE) as u32;
    let rel = mode.wrapping_sub(5);
    if sx(rel) < 2 {
        put(c, s3, |a| &mut a.bonus_line_queued, 0);
        return Ok(1);
    }
    let started = get(c, s3, |a| a.bonus_line_queued);
    let monitor = monitor_of(c, s3);
    let sed = crate::bankmonitor_3::call_music_player_get_selected_song_sed_value(
        c,
        s3.wrapping_add(AUDIO_PLAYER),
    )?;
    let timer = c.ld(TIMER_B);
    let t0 = if started != 0 { 5 } else { 4 };
    gcall_w(
        c,
        MONITOR_CREATE,
        [sx(monitor), 0, timer, 0, t0, sx(sed), 0, 0],
    )?;
    let vt = rd(c, s3.wrapping_add(AUDIO_MIXER_VT));
    let r = mixer_slot0x20(c, vt, s3.wrapping_add(AUDIO_PLAYER), 0)?;
    put(c, s3, |a| &mut a.bonus_line_queued, 0);
    Ok(r)
}

/// Event 19, `self + 0x578c != 0`: music enabled path (fade, category timers, SetMusicState).
fn race_start_music(c: &mut Cpu, s3: u32) -> R<u32> {
    if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, s3)? == 0 {
        put(c, s3, |a| &mut a.bonus_line_queued, 0);
        return Ok(0);
    }
    let _lib = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let id = rd(c, track);
    let category = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, id)?;
    if get(c, s3, |a| a.dj_speech) == 0 {
        ssx3_game_fe::menu_audio_control_support::call_fade_out_adapter(
            c,
            s3.wrapping_add(AUDIO_PLAYER),
            0x4000_0000,
        )?;
    }
    if category != 1 {
        crate::bankmanager_5::call_ssx_audio_system_reset_music_state(c, s3)?;
        crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, s3)?;
        let monitor = monitor_of(c, s3);
        let timer = c.ld(TIMER_A);
        gcall_w(
            c,
            MONITOR_CREATE,
            [sx(monitor), 0x7d0, timer, 0, 1, 1, 0, 0],
        )?;
        let monitor = monitor_of(c, s3);
        let timer = c.ld(TIMER_B);
        let r = gcall_w(
            c,
            MONITOR_CREATE,
            [sx(monitor), 0x5dc, timer, 0, 7, 0, 0, 0],
        )?;
        put(c, s3, |a| &mut a.bonus_line_queued, 0);
        return Ok(r);
    }
    let changed = crate::bankmanager::call_ssx_audio_system_set_music_state(c, s3, 0xb)?;
    if changed == 0 {
        put(c, s3, |a| &mut a.bonus_line_queued, 0);
        return Ok(0x004a_0000);
    }
    let monitor = monitor_of(c, s3);
    let timer = c.ld(TIMER_A);
    gcall_w(
        c,
        MONITOR_CREATE,
        [sx(monitor), 0xbb8, timer, 0, 0, 1, 0, 0],
    )?;
    let monitor = monitor_of(c, s3);
    let timer = c.ld(TIMER_B);
    let r = gcall_w(
        c,
        MONITOR_CREATE,
        [sx(monitor), 0x9c4, timer, 0, 0, 0, 0, 0],
    )?;
    put(c, s3, |a| &mut a.bonus_line_queued, 0);
    Ok(r)
}

/// Event 20 (race end / transport): tear down the monitor entries and start the transport
/// track music (or the race-random song and speech).
fn music_event_race_end(c: &mut Cpu, s3: u32) -> R<u32> {
    let pending = get(c, s3, |a| a.transport_track);
    put(c, s3, |a| &mut a.bonus_line_queued, 0);
    put(c, s3, |a| &mut a.pending_line_8492, 0);
    put(c, s3, |a| &mut a.last_transport_track, pending);
    put(c, s3, |a| &mut a.in_transport, 1);
    let player = s3.wrapping_add(AUDIO_PLAYER);
    crate::bankmanager_5::call_ssx_audio_system_reset_music_state(c, s3)?;
    put(c, s3, |a| &mut a.first_time_on_peak, 0);
    crate::soundsys_4::call_ssx_audio_system_clear_pending_speech(c, s3)?;
    let timer_a = c.ld(TIMER_A);
    let monitor = monitor_of(c, s3);
    gcall_w(
        c,
        MONITOR_DESTROY_ALL,
        [sx(monitor), timer_a, 0, 0, 0, 0, 0, 0],
    )?;
    let timer_b = c.ld(TIMER_B);
    let monitor = monitor_of(c, s3);
    gcall_w(
        c,
        MONITOR_DESTROY_ALL,
        [sx(monitor), timer_b, 0, 0, 0, 0, 0, 0],
    )?;
    let timer_c = c.ld(TIMER_C);
    let monitor = monitor_of(c, s3);
    gcall_w(
        c,
        MONITOR_DESTROY_ALL,
        [sx(monitor), timer_c, 0, 0, 0, 0, 0, 0],
    )?;
    let f12 = gp_word(c, GP_STOP_TONE_F12);
    c.f[12] = f12;
    crate::soundsys_2::call_stop_loop_sfx(c, s3, c.f[12])?;
    let race = crate::audio_update::call_get_race_man(c)?;
    let a1 = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop(c, a1)?;
    let race = crate::audio_update::call_get_race_man(c)?;
    let a1 = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop_2(c, a1)?;
    crate::rider_events::call_stop_trick_meter_sound(c, s3, 0)?;
    if crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, s3)? == 0 {
        let pending = get(c, s3, |a| a.transport_track);
        crate::bankmanager::call_ssx_audio_system_update_music_tier(c, s3, pending)?;
        let vt = rd(c, s3.wrapping_add(AUDIO_MIXER_VT));
        mixer_slot0x20(c, vt, player, 0x1e)?;
        put(c, s3, |a| &mut a.race_music_on, 1);
        return Ok(1);
    }
    let mut skip_select = false;
    if crate::soundsys_4::call_ssx_audio_system_is_event_mode4(c)? == 0 {
        let race_event =
            crate::soundsys_4::call_ssx_audio_system_is_track_group0_event(c, s3)? != 0;
        let p = gp_word(c, GP_GAME_PTR);
        if race_event {
            let a0 = rd(c, p.wrapping_add(0xc0));
            let v1 = rd(c, a0);
            if (v1 as i32) >= 2 {
                skip_select = true;
                crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, s3)?;
                let monitor = monitor_of(c, s3);
                gcall_w(
                    c,
                    MONITOR_CREATE,
                    [sx(monitor), 0xa, timer_a, 0, 3, 1, 0, 0],
                )?;
            }
        } else {
            let slopestyle =
                crate::soundsys_4::call_ssx_audio_system_is_track_group1_event(c, s3)? != 0;
            let p2 = gp_word(c, GP_GAME_PTR);
            if !slopestyle {
                let _ = p2;
            } else {
                let a0 = rd(c, p2.wrapping_add(0xc0));
                let v1 = rd(c, a0);
                if (v1 as i32) >= 2 {
                    skip_select = true;
                    crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, s3)?;
                    let monitor = monitor_of(c, s3);
                    gcall_w(
                        c,
                        MONITOR_CREATE,
                        [sx(monitor), 0xa, timer_a, 0, 3, 1, 0, 0],
                    )?;
                }
            }
        }
    }
    // Line 539: the transport-track logic.
    let pending = get(c, s3, |a| a.transport_track);
    let mut did_peak_path = false;
    if pending != 0x17
        && crate::bankmanager_2::call_ssx_audio_system_is_track_id_group4(c, pending)? != 0
    {
        let p = get(c, s3, |a| a.transport_track);
        if get_track(c, s3, p) == 1 {
            did_peak_path = true;
        }
    }
    if !did_peak_path {
        if !skip_select && get(c, s3, |a| a.transport_track) != 0x17 {
            crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, s3)?;
            let monitor = monitor_of(c, s3);
            let timer = c.ld(TIMER_A);
            gcall_w(c, MONITOR_CREATE, [sx(monitor), 0xa, timer, 0, 2, 1, 0, 0])?;
        }
        if crate::soundsys_4::call_ssx_audio_system_has_track_changed(c, s3)? == 0 {
            put(c, s3, |a| &mut a.race_music_on, 1);
            return Ok(1);
        }
        if crate::soundsys_34::call_ssx_audio_system_is_section_speech_pending(c, s3)? != 0 {
            put(c, s3, |a| &mut a.race_music_on, 1);
            return Ok(1);
        }
        crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, s3, 0, 1)?;
        crate::bankmonitor_9::call_speech_system_cancel_pending_instance(
            c,
            s3.wrapping_add(AUDIO_SPEECH),
            0,
        )?;
        put(c, s3, |a| &mut a.bonus_line_queued, 1);
        put(c, s3, |a| &mut a.pending_bonus_between_events_line, 1);
        put(c, s3, |a| &mut a.race_music_on, 1);
        return Ok(1);
    }
    // Line 654: scripted-DJ line or purge, then the music gain/song-tag/slot/category chain.
    if crate::soundsys_34::call_ssx_audio_system_is_section_speech_pending(c, s3)? == 0 {
        ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(
            c,
            s3.wrapping_add(AUDIO_SPEECH),
            0,
        )?;
    }
    let vt2 = rd(c, s3.wrapping_add(AUDIO_MIXER_VT));
    let target_player = player; // S4 = self + 0x118
    let delta = lh32(c, vt2.wrapping_add(0x10));
    let target = sx(target_player.wrapping_add(delta));
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, s3, 1, 0)?;
    let func = rd(c, vt2.wrapping_add(0x14));
    gcall_w(
        c,
        func,
        [target, GAIN_TABLE as u64, 0xc, sx(gain), 1, 0, 0, 0],
    )?;
    crate::bankmonitor_3::call_music_player_set_song_tag(c, target_player, 0x191)?;
    let pending = get(c, s3, |a| a.transport_track);
    let category = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, pending)?;
    let vt = rd(c, s3.wrapping_add(AUDIO_MIXER_VT));
    let a1 = if category != 2 { 3u64 } else { 2u64 };
    let _ = mixer_slot0x20(c, vt, target_player, a1)?;
    crate::bankmonitor_4::call_music_player_path_cmd_a(c, target_player, 0x7f)?;
    ssx3_game_fe::menu_audio_support::call_pause_music_adapter(c, target_player)?;
    put(c, s3, |a| &mut a.race_music_on, 1);
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_value(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssxaudio_music_event_timer_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxaudio_music_event_timer_callback(c, arg(c, 0), arg(c, 1));
    done_value(c, ra, r);
}

fn a_ssxaudio_stop_music(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxaudio_stop_music(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_on_music_set_event_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_on_music_set_event_state(c, arg(c, 0), arg64(c, 1));
    done_value(c, ra, r);
}

fn a_ssx_audio_system_on_music_cue(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_on_music_cue(c, arg(c, 0), arg(c, 1));
    done_value(c, ra, r);
}

fn a_ssx_audio_system_handle_music_event(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_handle_music_event(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_value(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_HandleMusicEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_handle_music_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028e8c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_handle_music_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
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
        let r = ssx_audio_system_handle_music_event(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_e510,
        a_ssxaudio_music_event_timer_callback,
        "SSXAudioSystem_MusicEventTimerCallback",
    ),
    (
        0x0028_e548,
        a_ssx_audio_system_on_music_cue,
        "SSXAudioSystem_OnMusicCue",
    ),
    (
        0x0028_e8c0,
        a_ssx_audio_system_handle_music_event,
        "SSXAudioSystem_HandleMusicEvent",
    ),
    (
        0x0028_fc38,
        a_ssxaudio_stop_music,
        "SSXAudioSystem_StopMusic",
    ),
    (
        0x0028_f3c8,
        a_ssx_audio_on_music_set_event_state,
        "SSXAudioSystem_OnMusicSetEventState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};

    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::sx;

    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x2170;
    const MAGIC: u32 = 0x5e20_0008;

    /// Fixture area (`DATA+0x10000..+0x40000`).
    const SELF: u32 = DATA + 0x10000;
    const PLAYER_OBJ: u32 = DATA + 0x17000;
    const MON_BASE: u32 = DATA + 0x17100;
    const VT: u32 = DATA + 0x17400;
    const EVENT: u32 = DATA + 0x17600;
    const TRACK_REC: u32 = DATA + 0x17800;
    const RACE_MAN: u32 = DATA + 0x17900;
    const BE_INSTANCE: u32 = DATA + 0x17980;
    const BE_IFACE: u32 = DATA + 0x179a0;
    const BE_LIBRARY: u32 = DATA + 0x179b0;
    const GAIN_TMP: u32 = DATA + 0x179d0;
    const P_GAME: u32 = DATA + 0x17a00;
    const P_GAME2: u32 = P_GAME + 0xc0;
    const ANS: u32 = DATA + 0x20000;
    const NANS: u32 = 48;
    const J_CREATE: u32 = DATA + 0x21000;
    const J_DESTROY: u32 = DATA + 0x21400;
    const J_SLOT10: u32 = DATA + 0x21800;
    const J_SLOT20: u32 = DATA + 0x21c00;
    const RESULT: u32 = DATA + 0x23000;

    const VM_SLOT10: u32 = 0x0011_d660;
    const VM_SLOT18: u32 = 0x0011_d390;
    const VM_SLOT20: u32 = 0x0011_d640;

    const SED_ANSWER: u32 = 0x1234_5678;
    const CREATE_ANSWER: u32 = 0x1357_2468;
    const SLOT10_ANSWER: u32 = 0x0bad_f00d;
    const SLOT20_ANSWER: u32 = 0x2468_1357;
    const RACE_MAN_FIELD: u32 = 0x3141_5926;

    const ID_SET_STATE_C: u32 = 0;
    const ID_GET_TAG: u32 = 1;
    const ID_STOP_SONG: u32 = 2;
    const ID_PURGE: u32 = 3;
    const ID_SPEAK: u32 = 4;
    const ID_NEXT_SPEECH: u32 = 5;
    const ID_PEAK_EVENT: u32 = 6;
    const ID_GET_BE_LIB: u32 = 7;
    const ID_IFACE: u32 = 8;
    const ID_TRACK: u32 = 9;
    const ID_CATEGORY: u32 = 10;
    const ID_BE: u32 = 11;
    const ID_LOCKED: u32 = 12;
    const ID_GROUP0: u32 = 13;
    const ID_GROUP1: u32 = 14;
    const ID_IN_BC: u32 = 15;
    const ID_ENABLED: u32 = 16;
    const ID_SED: u32 = 17;
    const ID_SET_MUSIC: u32 = 18;
    const ID_RESET: u32 = 19;
    const ID_SELECT: u32 = 20;
    const ID_HUB: u32 = 21;
    const ID_FREERIDE: u32 = 22;
    const ID_RACE_EVT: u32 = 23;
    const ID_SLOPE: u32 = 24;
    const ID_BC_LOC: u32 = 25;
    const ID_TRANSPORT: u32 = 26;
    const ID_DJ_PLAY: u32 = 27;
    const ID_CLEAR_LINES: u32 = 28;
    const ID_STOP_TONE: u32 = 29;
    const ID_RACE_MAN: u32 = 30;
    const ID_SLIDE_END: u32 = 31;
    const ID_TUMBLE_END: u32 = 32;
    const ID_UBER: u32 = 33;
    const ID_TIER: u32 = 34;
    const ID_SET_VOL: u32 = 35;
    const ID_PAUSE: u32 = 36;
    const ID_SET_TAG: u32 = 37;
    const ID_FADE: u32 = 38;
    const ID_GAIN: u32 = 39;
    const ID_SLOT10: u32 = 40;
    const ID_SLOT18: u32 = 41;
    const ID_SLOT20: u32 = 42;
    const ID_DESTROY: u32 = 43;
    const ID_CREATE: u32 = 44;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn delta(r: &mut Rng) -> u32 {
        ((r.next_u32() as i16 as i32) & !3) as u32
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn handler_args(c: &mut Cpu, id: u64, flag: u64) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = id;
        c.g[A2][0] = flag;
    }

    fn ret_v(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn journal(c: &mut Cpu, base: u32, regs: &[usize]) {
        let n = c.bus.read32(base);
        if n < 8 {
            for (i, r) in regs.iter().enumerate() {
                let v = c.g[*r][0];
                c.bus.write64(base + 0x10 + n * 64 + 8 * i as u32, v);
            }
            c.bus.write32(base, n + 1);
        }
    }

    macro_rules! fake_table {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $id:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    fall_back(c);
                    return;
                }
                let v = c.bus.read32(ANS + 4 * $id);
                ret_v(c, v);
            }
        };
    }

    fake_table!(
        fake_set_state_c,
        s08,
        OVERRIDE_002B3BC0,
        f_002b3bc0__generated,
        ID_SET_STATE_C
    );
    fake_table!(
        fake_get_tag,
        s08,
        OVERRIDE_002B49E0,
        f_002b49e0__generated,
        ID_GET_TAG
    );
    fake_table!(
        fake_stop_song,
        s08,
        OVERRIDE_002B3AC0,
        f_002b3ac0__generated,
        ID_STOP_SONG
    );
    fake_table!(
        fake_purge,
        s08,
        OVERRIDE_002B11B0,
        f_002b11b0__generated,
        ID_PURGE
    );
    fake_table!(
        fake_speak,
        s08,
        OVERRIDE_002A26F0,
        f_002a26f0__generated,
        ID_SPEAK
    );
    fake_table!(
        fake_next_speech,
        s08,
        OVERRIDE_002B1758,
        f_002b1758__generated,
        ID_NEXT_SPEECH
    );
    fake_table!(
        fake_peak_event,
        s08,
        OVERRIDE_002A42C8,
        f_002a42c8__generated,
        ID_PEAK_EVENT
    );
    fake_table!(
        fake_get_be_lib,
        s07,
        OVERRIDE_0028B1E8,
        f_0028b1e8__generated,
        ID_GET_BE_LIB
    );
    fake_table!(
        fake_iface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        ID_IFACE
    );
    fake_table!(
        fake_track,
        s01,
        OVERRIDE_00144BC0,
        f_00144bc0__generated,
        ID_TRACK
    );
    fake_table!(
        fake_category,
        s08,
        OVERRIDE_002A1E20,
        f_002a1e20__generated,
        ID_CATEGORY
    );
    fake_table!(
        fake_be,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        ID_BE
    );
    fake_table!(
        fake_locked,
        s01,
        OVERRIDE_00146008,
        f_00146008__generated,
        ID_LOCKED
    );
    fake_table!(
        fake_group0,
        s08,
        OVERRIDE_002A40E0,
        f_002a40e0__generated,
        ID_GROUP0
    );
    fake_table!(
        fake_group1,
        s08,
        OVERRIDE_002A4158,
        f_002a4158__generated,
        ID_GROUP1
    );
    fake_table!(
        fake_in_bc,
        s08,
        OVERRIDE_002A3FE8,
        f_002a3fe8__generated,
        ID_IN_BC
    );
    fake_table!(
        fake_enabled,
        s07,
        OVERRIDE_0028D960,
        f_0028d960__generated,
        ID_ENABLED
    );
    fake_table!(
        fake_sed,
        s08,
        OVERRIDE_002B4908,
        f_002b4908__generated,
        ID_SED
    );
    fake_table!(
        fake_set_music,
        s07,
        OVERRIDE_0028DEF0,
        f_0028def0__generated,
        ID_SET_MUSIC
    );
    fake_table!(
        fake_reset,
        s07,
        OVERRIDE_0028DF08,
        f_0028df08__generated,
        ID_RESET
    );
    fake_table!(
        fake_select,
        s07,
        OVERRIDE_0028D488,
        f_0028d488__generated,
        ID_SELECT
    );
    fake_table!(
        fake_hub,
        s08,
        OVERRIDE_002A3F90,
        f_002a3f90__generated,
        ID_HUB
    );
    fake_table!(
        fake_freeride,
        s08,
        OVERRIDE_002A4040,
        f_002a4040__generated,
        ID_FREERIDE
    );
    fake_table!(
        fake_race_evt,
        s08,
        OVERRIDE_002A4078,
        f_002a4078__generated,
        ID_RACE_EVT
    );
    fake_table!(
        fake_slope,
        s08,
        OVERRIDE_002A40E8,
        f_002a40e8__generated,
        ID_SLOPE
    );
    fake_table!(
        fake_bc_loc,
        s08,
        OVERRIDE_002A4030,
        f_002a4030__generated,
        ID_BC_LOC
    );
    fake_table!(
        fake_transport,
        s08,
        OVERRIDE_002A4718,
        f_002a4718__generated,
        ID_TRANSPORT
    );
    fake_table!(
        fake_dj_play,
        s08,
        OVERRIDE_002A4A38,
        f_002a4a38__generated,
        ID_DJ_PLAY
    );
    fake_table!(
        fake_clear_lines,
        s08,
        OVERRIDE_002A4550,
        f_002a4550__generated,
        ID_CLEAR_LINES
    );
    fake_table!(
        fake_stop_tone,
        s08,
        OVERRIDE_0029D678,
        f_0029d678__generated,
        ID_STOP_TONE
    );
    fake_table!(
        fake_race_man,
        s07,
        OVERRIDE_0028B1D8,
        f_0028b1d8__generated,
        ID_RACE_MAN
    );
    fake_table!(
        fake_slide_end,
        s08,
        OVERRIDE_00296E20,
        f_00296e20__generated,
        ID_SLIDE_END
    );
    fake_table!(
        fake_tumble_end,
        s08,
        OVERRIDE_00297438,
        f_00297438__generated,
        ID_TUMBLE_END
    );
    fake_table!(
        fake_uber,
        s08,
        OVERRIDE_0029B3C0,
        f_0029b3c0__generated,
        ID_UBER
    );
    fake_table!(
        fake_tier,
        s07,
        OVERRIDE_0028D5A0,
        f_0028d5a0__generated,
        ID_TIER
    );
    fake_table!(
        fake_set_vol,
        s08,
        OVERRIDE_002B3C28,
        f_002b3c28__generated,
        ID_SET_VOL
    );
    fake_table!(
        fake_pause,
        s08,
        OVERRIDE_002B3A70,
        f_002b3a70__generated,
        ID_PAUSE
    );
    fake_table!(
        fake_set_tag,
        s08,
        OVERRIDE_002B49C0,
        f_002b49c0__generated,
        ID_SET_TAG
    );
    fake_table!(
        fake_fade,
        s08,
        OVERRIDE_002B3D48,
        f_002b3d48__generated,
        ID_FADE
    );
    fake_table!(
        fake_gain,
        s07,
        OVERRIDE_00287968,
        f_00287968__generated,
        ID_GAIN
    );
    fake_table!(
        fake_slot18,
        s00,
        OVERRIDE_0011D390,
        f_0011d390__generated,
        ID_SLOT18
    );

    fn fake_bmon_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c);
            return;
        }
        journal(c, J_CREATE, &[A0, A1, A2, A3, T0, T1, T2, T3]);
        let v = c.bus.read32(ANS + 4 * ID_CREATE);
        ret_v(c, v);
    }

    fn fake_bmon_destroy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c);
            return;
        }
        journal(c, J_DESTROY, &[A0, A1]);
        let v = c.bus.read32(ANS + 4 * ID_DESTROY);
        ret_v(c, v);
    }

    fn fake_slot10(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c);
            return;
        }
        journal(c, J_SLOT10, &[A0, A1, A2, A3, T0]);
        let v = c.bus.read32(ANS + 4 * ID_SLOT10);
        ret_v(c, v);
    }

    fn fake_slot20(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            fall_back(c);
            return;
        }
        journal(c, J_SLOT20, &[A0, A1]);
        let v = c.bus.read32(ANS + 4 * ID_SLOT20);
        ret_v(c, v);
    }

    fn arm(c: &mut Cpu) {
        macro_rules! hook_one {
            ($shard:ident, $slot:ident, $fake:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $fake,
                );
            };
        }
        hook_one!(s08, OVERRIDE_002B3BC0, fake_set_state_c);
        hook_one!(s08, OVERRIDE_002B49E0, fake_get_tag);
        hook_one!(s08, OVERRIDE_002B3AC0, fake_stop_song);
        hook_one!(s08, OVERRIDE_002B11B0, fake_purge);
        hook_one!(s08, OVERRIDE_002A26F0, fake_speak);
        hook_one!(s08, OVERRIDE_002B1758, fake_next_speech);
        hook_one!(s08, OVERRIDE_002A42C8, fake_peak_event);
        hook_one!(s07, OVERRIDE_0028B1E8, fake_get_be_lib);
        hook_one!(s01, OVERRIDE_0014DD58, fake_iface);
        hook_one!(s01, OVERRIDE_00144BC0, fake_track);
        hook_one!(s08, OVERRIDE_002A1E20, fake_category);
        hook_one!(s01, OVERRIDE_0014DC80, fake_be);
        hook_one!(s01, OVERRIDE_00146008, fake_locked);
        hook_one!(s08, OVERRIDE_002A40E0, fake_group0);
        hook_one!(s08, OVERRIDE_002A4158, fake_group1);
        hook_one!(s08, OVERRIDE_002A3FE8, fake_in_bc);
        hook_one!(s07, OVERRIDE_0028D960, fake_enabled);
        hook_one!(s08, OVERRIDE_002B4908, fake_sed);
        hook_one!(s07, OVERRIDE_0028DEF0, fake_set_music);
        hook_one!(s07, OVERRIDE_0028DF08, fake_reset);
        hook_one!(s07, OVERRIDE_0028D488, fake_select);
        hook_one!(s08, OVERRIDE_002A3F90, fake_hub);
        hook_one!(s08, OVERRIDE_002A4040, fake_freeride);
        hook_one!(s08, OVERRIDE_002A4078, fake_race_evt);
        hook_one!(s08, OVERRIDE_002A40E8, fake_slope);
        hook_one!(s08, OVERRIDE_002A4030, fake_bc_loc);
        hook_one!(s08, OVERRIDE_002A4718, fake_transport);
        hook_one!(s08, OVERRIDE_002A4A38, fake_dj_play);
        hook_one!(s08, OVERRIDE_002A4550, fake_clear_lines);
        hook_one!(s08, OVERRIDE_0029D678, fake_stop_tone);
        hook_one!(s07, OVERRIDE_0028B1D8, fake_race_man);
        hook_one!(s08, OVERRIDE_00296E20, fake_slide_end);
        hook_one!(s08, OVERRIDE_00297438, fake_tumble_end);
        hook_one!(s08, OVERRIDE_0029B3C0, fake_uber);
        hook_one!(s07, OVERRIDE_0028D5A0, fake_tier);
        hook_one!(s08, OVERRIDE_002B3C28, fake_set_vol);
        hook_one!(s08, OVERRIDE_002B3A70, fake_pause);
        hook_one!(s08, OVERRIDE_002B49C0, fake_set_tag);
        hook_one!(s08, OVERRIDE_002B3D48, fake_fade);
        hook_one!(s07, OVERRIDE_00287968, fake_gain);
        hook_one!(s00, OVERRIDE_0011D390, fake_slot18);
        hook_one!(s08, OVERRIDE_002ADCA0, fake_bmon_create);
        hook_one!(s08, OVERRIDE_002ADDE0, fake_bmon_destroy);
        hook_one!(s00, OVERRIDE_0011D660, fake_slot10);
        hook_one!(s00, OVERRIDE_0011D640, fake_slot20);
        c.bus.write32(GATE, MAGIC);
    }

    fn mach(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        r
    }

    fn base_scene(c: &mut Cpu, r: &mut Rng) {
        for i in 0..NANS {
            put32(c, ANS + 4 * i, 0);
        }
        put16(c, VT + 0x10, delta(r) as u16);
        put32(c, VT + 0x14, VM_SLOT10);
        put16(c, VT + 0x18, delta(r) as u16);
        put32(c, VT + 0x1c, VM_SLOT18);
        put16(c, VT + 0x20, delta(r) as u16);
        put32(c, VT + 0x24, VM_SLOT20);
        put32(c, SELF + AUDIO_MIXER_VT, VT);
        put32(c, SELF + AUDIO_PLAYER, PLAYER_OBJ);
        put32(c, PLAYER_OBJ, MON_BASE);
        for off in [
            AUDIO_530, AUDIO_574C, AUDIO_5754, AUDIO_576C, AUDIO_5770, AUDIO_5774, AUDIO_5778,
            AUDIO_577C, AUDIO_5780, AUDIO_5784, AUDIO_578C, AUDIO_57D4, AUDIO_57D8, AUDIO_57DC,
            AUDIO_5814, AUDIO_6254, AUDIO_6258, AUDIO_627C, AUDIO_6284, AUDIO_62B8,
        ] {
            put32(c, SELF + off, r.next_u32());
        }
        for i in 0..16 {
            put32(c, SELF + AUDIO_TRACK_ARRAY + 4 * i, 0);
        }
        put32(c, GAME_GP + 0x530, r.next_u32());
        put32(c, GAME_GP.wrapping_sub(0x848), P_GAME);
        put32(c, P_GAME + 0xc0, P_GAME2);
        put32(c, P_GAME2, 0);
        put32(c, GAME_GP.wrapping_sub(0x45c8), r.edge_f32());
        c.bus.write8(GAME_MODE_BYTE, 0);
        c.bus.write64(TIMER_A, 0x1122_3344_5566_7788);
        c.bus.write64(TIMER_B, 0x99aa_bbcc_ddee_ff00);
        c.bus.write64(TIMER_C, 0x0102_0304_0506_0708);
        put32(c, ANS + 4 * ID_GET_BE_LIB, BE_LIBRARY);
        put32(c, ANS + 4 * ID_BE, BE_INSTANCE);
        put32(c, ANS + 4 * ID_IFACE, BE_IFACE);
        put32(c, ANS + 4 * ID_TRACK, TRACK_REC);
        put32(c, ANS + 4 * ID_CATEGORY, 1);
        put32(c, ANS + 4 * ID_GAIN, GAIN_TMP);
        put32(c, ANS + 4 * ID_SED, SED_ANSWER);
        put32(c, ANS + 4 * ID_CREATE, CREATE_ANSWER);
        put32(c, ANS + 4 * ID_SLOT10, SLOT10_ANSWER);
        put32(c, ANS + 4 * ID_SLOT20, SLOT20_ANSWER);
        put32(c, ANS + 4 * ID_RACE_MAN, RACE_MAN);
        put32(c, ANS + 4 * ID_DESTROY, 0);
        put32(c, RACE_MAN + 0x28, RACE_MAN_FIELD);
        put32(c, GAIN_TMP, r.next_u32());
        put32(c, TRACK_REC, 0);
        for base in [J_CREATE, J_DESTROY, J_SLOT10, J_SLOT20] {
            put32(c, base, 0);
        }
        // The two virtual-base words (`SELF + 0x118`, `PLAYER_OBJ`) as `VbPtr`s, their blocks
        // made stale, on about half the runs (no later fixture write touches them).
        if r.next_u32() % 2 == 0 {
            for at in [SELF + AUDIO_PLAYER, PLAYER_OBJ] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                store_v0(c);
            }
        };
    }

    // --- MusicEventTimerCallback. --------------------------------------------------------------
    // No data branches; the cue word and the vtable slot 4 call are exercised for sign-extended
    // and zero values.

    #[test]
    fn ssxaudio_music_event_timer_callback_boundary() {
        wrapped!(new_timer, a_ssxaudio_music_event_timer_callback);
        fakes::boundary_mapped(
            new_timer,
            32,
            &|c, seed| {
                let mut r = mach(c, seed, 0x0028_e510);
                base_scene(c, &mut r);
                put32(
                    c,
                    EVENT + EVENT_FIELD1C,
                    match seed % 8 {
                        0 => 0,
                        1 => 1,
                        2 => 0x7fff_ffff,
                        3 => 0x8000_0000,
                        4 => 0xffff_ffff,
                        _ => r.next_u32(),
                    },
                );
                set_args(c, &[SELF, EVENT]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- StopMusic. ----------------------------------------------------------------------------
    // One unconditional call (`MusicPlayer_StopSong` with `self + 0x118`).

    #[test]
    fn ssxaudio_stop_music_boundary() {
        fakes::boundary_mapped(
            a_ssxaudio_stop_music,
            16,
            &|c, seed| {
                let _r = mach(c, seed, 0x0028_fc38);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- OnMusicSetEventState. -----------------------------------------------------------------
    // Branches: the song-tag test (-1 vs other); the code test (10, 11, 18, 12, other, and
    // high-word variants); the global flag (0, 1, 2); and the player changed flag (0, 1, sign
    // bit, random). 256 seeds cover every combination of the 2x8x3x4 cases.

    #[test]
    fn ssx_audio_on_music_set_event_state_boundary() {
        wrapped!(new_setstate, a_ssx_audio_on_music_set_event_state);
        fakes::boundary_mapped(
            new_setstate,
            256,
            &|c, seed| {
                let mut r = mach(c, seed, 0x0028_f3c8);
                base_scene(c, &mut r);
                let mut k = seed;
                let tag_minus1 = (k & 1) == 0;
                k >>= 1;
                let code_idx = k & 7;
                k >>= 3;
                let flag = k % 3;
                k /= 3;
                let changed_idx = k & 3;
                let code = match code_idx {
                    0 => 10u64,
                    1 => 11,
                    2 => 18,
                    3 => 12,
                    4 => 0,
                    5 => 0x15,
                    6 => 0x1_0000_000a,
                    _ => 0x1_0000_0012,
                };
                let tag = if tag_minus1 {
                    0xffff_ffff
                } else {
                    [0u32, 1, 0xc9, 0x1234_5678, 0xffff_fffe][(seed as usize) % 5]
                };
                let changed = match changed_idx {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, GAME_GP + 0x530, flag);
                put32(c, ANS + 4 * ID_GET_TAG, tag);
                put32(c, ANS + 4 * ID_SET_STATE_C, changed);
                put32(c, SELF + AUDIO_530, r.next_u32());
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = code;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- OnMusicCue. ---------------------------------------------------------------------------

    fn cue_fix(c: &mut Cpu, seed: u32, state: u32, pending: u32) {
        let mut r = mach(c, seed, 0x0028_e548);
        base_scene(c, &mut r);
        for (off, v) in [
            (AUDIO_574C, 0x3333_3333u32),
            (AUDIO_576C, 0x2222_2222),
            (AUDIO_5770, 0x7777_7777),
            (AUDIO_5774, 0x1111_1111),
            (AUDIO_5778, 0x8888_8888),
            (AUDIO_577C, 0x4444_4444),
            (AUDIO_5780, 0x5555_5555),
            (AUDIO_5784, 0x9999_9999),
            (AUDIO_57D4, 0x6666_6666),
            (AUDIO_57D8, 0xaaaa_aaaa),
            (AUDIO_57DC, 0xbbbb_bbbb),
        ] {
            put32(c, SELF + off, v);
        }
        put32(c, EVENT + EVENT_FIELD1C, state);
        put32(c, EVENT + EVENT_FIELD20, pending);
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = sx(EVENT);
    }

    fn slot_of(id: u32) -> u32 {
        SELF.wrapping_add(AUDIO_TRACK_ARRAY)
            .wrapping_add(id.wrapping_shl(2))
    }

    #[test]
    fn ssx_audio_system_on_music_cue_boundary() {
        wrapped!(new_cue, a_ssx_audio_system_on_music_cue);
        // Group 1: state 0 with peak event on/off and category 1/other; states 1 and 2 with
        // peak event on/off; states 3/4/5 with the -1 pending early exit; and states 6 and 0x80.
        fakes::boundary_mapped(
            new_cue,
            12,
            &|c, seed| match seed {
                0 => {
                    cue_fix(c, seed, 0, 0x1234);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 1);
                }
                1 => {
                    cue_fix(c, seed, 0, 0x1234);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, TRACK_REC, 3);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                }
                2 => {
                    cue_fix(c, seed, 0, 0x1234);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, TRACK_REC, 3);
                    put32(c, ANS + 4 * ID_CATEGORY, 2);
                }
                3 => {
                    cue_fix(c, seed, 1, 0x1234);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 1);
                }
                4 => {
                    cue_fix(c, seed, 1, 0x1234);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                }
                5 => {
                    cue_fix(c, seed, 2, 0x1234);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                }
                6 => {
                    cue_fix(c, seed, 2, 0x1234);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 1);
                }
                7 => cue_fix(c, seed, 3, 0xffff_ffff),
                8 => cue_fix(c, seed, 4, 0xffff_ffff),
                9 => cue_fix(c, seed, 5, 0xffff_ffff),
                10 => cue_fix(c, seed, 6, 0x1234),
                _ => cue_fix(c, seed, 0x80, 0x1234),
            },
            fakes::kernel_map,
            &[],
        );
        // Group 2: states 3/4/5 through the peak/locked/category chains (including the group
        // predicates), and state 7 for both category values.
        fakes::boundary_mapped(
            new_cue,
            12,
            &|c, seed| match seed {
                0 => {
                    cue_fix(c, seed, 5, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 1);
                }
                1 => {
                    cue_fix(c, seed, 5, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 0);
                }
                2 => {
                    cue_fix(c, seed, 3, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 1);
                    put32(c, TRACK_REC, 2);
                    put32(c, ANS + 4 * ID_CATEGORY, 2);
                }
                3 => {
                    cue_fix(c, seed, 4, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 1);
                    put32(c, TRACK_REC, 2);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                    put32(c, slot_of(2), 0);
                }
                4 => {
                    cue_fix(c, seed, 3, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 1);
                    put32(c, TRACK_REC, 2);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                    put32(c, slot_of(2), 1);
                    put32(c, ANS + 4 * ID_GROUP0, 1);
                }
                5 => {
                    cue_fix(c, seed, 4, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 1);
                    put32(c, TRACK_REC, 2);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                    put32(c, slot_of(2), 1);
                    put32(c, ANS + 4 * ID_GROUP0, 0);
                    put32(c, ANS + 4 * ID_GROUP1, 1);
                }
                6 => {
                    cue_fix(c, seed, 5, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 1);
                    put32(c, TRACK_REC, 2);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                    put32(c, slot_of(2), 1);
                    put32(c, ANS + 4 * ID_GROUP0, 0);
                    put32(c, ANS + 4 * ID_GROUP1, 0);
                }
                7 => {
                    cue_fix(c, seed, 3, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 1);
                }
                8 => {
                    cue_fix(c, seed, 7, 0x1234_5678);
                    put32(c, TRACK_REC, 3);
                    put32(c, ANS + 4 * ID_CATEGORY, 2);
                }
                9 => {
                    cue_fix(c, seed, 7, 0x1234_5678);
                    put32(c, TRACK_REC, 3);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                }
                10 => {
                    cue_fix(c, seed, 4, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 1);
                    put32(c, TRACK_REC, 0);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                    put32(c, slot_of(0), 1);
                    put32(c, ANS + 4 * ID_GROUP0, 1);
                }
                _ => {
                    cue_fix(c, seed, 5, 0x1234_5678);
                    put32(c, ANS + 4 * ID_PEAK_EVENT, 0);
                    put32(c, ANS + 4 * ID_LOCKED, 1);
                    put32(c, TRACK_REC, 2);
                    put32(c, ANS + 4 * ID_CATEGORY, 1);
                    put32(c, slot_of(2), 2);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- HandleMusicEvent. ---------------------------------------------------------------------

    fn handler_scene(c: &mut Cpu, seed: u32) {
        let mut r = mach(c, seed, 0x0028_e8c0);
        base_scene(c, &mut r);
        for (off, v) in [
            (AUDIO_574C, 0x6666_6666u32),
            (AUDIO_5754, 0x8888_8888),
            (AUDIO_576C, 0x9999_9999),
            (AUDIO_5770, 0xaaaa_aaaa),
            (AUDIO_5774, 0xbbbb_bbbb),
            (AUDIO_5778, 0xcccc_cccc),
            (AUDIO_577C, 0x5555_aaaa),
            (AUDIO_5780, 0xdddd_dddd),
            (AUDIO_5784, 0x7777_7777),
            (AUDIO_578C, 0x5555_bbbb),
            (AUDIO_5814, 0xeeee_eeee),
            (AUDIO_6254, 0x1234_1234),
            (AUDIO_6258, 0x7777_7777),
            (AUDIO_627C, 0),
            (AUDIO_6284, 0x17),
            (AUDIO_62B8, 0),
        ] {
            put32(c, SELF + off, v);
        }
    }

    #[test]
    fn ssx_audio_system_handle_music_event_boundary() {
        wrapped!(new_handle, a_ssx_audio_system_handle_music_event);

        // Group A: non-19 ids (the dispatcher): events 21..25 enabled/disabled, other ids on
        // the mixer slot (including high-word ids and id 0), id 20 with flag 0, and id 19 with
        // the early exits (flag 0 and the 0x627c word 0).
        fakes::boundary_mapped(
            new_handle,
            14,
            &|c, seed| {
                handler_scene(c, seed);
                match seed {
                    0 => {
                        put32(c, ANS + 4 * ID_ENABLED, 0);
                        handler_args(c, 0x15, 0);
                    }
                    1 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        handler_args(c, 0x15, 0);
                    }
                    2 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        handler_args(c, 0x16, 0);
                    }
                    3 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        handler_args(c, 0x19, 0);
                    }
                    4 => handler_args(c, 0x1a, 0),
                    5 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        handler_args(c, 0x1_0000_0015, 0);
                    }
                    6 => handler_args(c, 0x1_0000_0014, 0),
                    7 => handler_args(c, 0x14, 0),
                    8 => handler_args(c, 0x13, 0),
                    9 => {
                        put32(c, SELF + AUDIO_627C, 0);
                        handler_args(c, 0x13, 1);
                    }
                    10 => {
                        put32(c, ANS + 4 * ID_ENABLED, 0);
                        handler_args(c, 0x17, 0);
                    }
                    11 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        handler_args(c, 0x18, 0);
                    }
                    12 => handler_args(c, 0, 0),
                    _ => handler_args(c, u64::MAX, 0),
                }
            },
            fakes::kernel_map,
            &[],
        );

        // Group B: event 19 body (id 19, flag 1, 0x627c nonzero): backcountry/hub routing,
        // the speech mode byte, the timers and the music-category branch.
        fakes::boundary_mapped(
            new_handle,
            14,
            &|c, seed| {
                handler_scene(c, seed);
                put32(c, SELF + AUDIO_627C, 1);
                handler_args(c, 0x13, 1);
                match seed {
                    0 => {
                        put32(c, ANS + 4 * ID_IN_BC, 0);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_HUB, 0);
                    }
                    1 => {
                        put32(c, ANS + 4 * ID_IN_BC, 0);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_HUB, 1);
                        put32(c, SELF + AUDIO_6258, 0x1234);
                    }
                    2 => {
                        put32(c, ANS + 4 * ID_IN_BC, 0);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_HUB, 1);
                        put32(c, SELF + AUDIO_6258, 0);
                    }
                    3 => {
                        put32(c, ANS + 4 * ID_IN_BC, 0);
                        put32(c, SELF + AUDIO_578C, 1);
                        put32(c, ANS + 4 * ID_ENABLED, 0);
                    }
                    4 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_ENABLED, 0);
                    }
                    5 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 1);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_CATEGORY, 0);
                        put32(c, TRACK_REC, 4);
                    }
                    6 => {
                        put32(c, ANS + 4 * ID_IN_BC, 0);
                        put32(c, SELF + AUDIO_578C, 1);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_CATEGORY, 1);
                        put32(c, ANS + 4 * ID_SET_MUSIC, 0);
                        put32(c, SELF + AUDIO_62B8, 0);
                        put32(c, TRACK_REC, 4);
                    }
                    7 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 1);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_CATEGORY, 1);
                        put32(c, ANS + 4 * ID_SET_MUSIC, 1);
                        put32(c, SELF + AUDIO_62B8, 1);
                        put32(c, TRACK_REC, 5);
                    }
                    8 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 1);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_CATEGORY, 1);
                        put32(c, ANS + 4 * ID_SET_MUSIC, 7);
                        put32(c, SELF + AUDIO_62B8, 0);
                        put32(c, TRACK_REC, 6);
                    }
                    9 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        c.bus.write8(GAME_MODE_BYTE, 5);
                    }
                    10 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        c.bus.write8(GAME_MODE_BYTE, 6);
                    }
                    11 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, SELF + AUDIO_6258, 0);
                        c.bus.write8(GAME_MODE_BYTE, 4);
                    }
                    12 => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, SELF + AUDIO_6258, 0x7777);
                        c.bus.write8(GAME_MODE_BYTE, 0);
                    }
                    _ => {
                        put32(c, ANS + 4 * ID_IN_BC, 1);
                        put32(c, SELF + AUDIO_578C, 0);
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, SELF + AUDIO_6258, 0);
                        c.bus.write8(GAME_MODE_BYTE, 0x85);
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );

        // Group C: event 20 (id 20, flag 1): disabled/enabled, freeride/race/slopestyle and
        // the transport-track/peak/speech continuations.
        fakes::boundary_mapped(
            new_handle,
            15,
            &|c, seed| {
                handler_scene(c, seed);
                handler_args(c, 0x14, 1);
                match seed {
                    0 => {
                        put32(c, ANS + 4 * ID_ENABLED, 0);
                    }
                    1 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 0x17);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    2 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 0x17);
                        put32(c, ANS + 4 * ID_TRANSPORT, 1);
                        put32(c, ANS + 4 * ID_DJ_PLAY, 1);
                    }
                    3 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 0x17);
                        put32(c, ANS + 4 * ID_TRANSPORT, 1);
                        put32(c, ANS + 4 * ID_DJ_PLAY, 0);
                    }
                    4 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 2);
                        put32(c, ANS + 4 * ID_BC_LOC, 0);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    5 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 2);
                        put32(c, ANS + 4 * ID_BC_LOC, 1);
                        put32(c, SELF + AUDIO_TRACK_ARRAY + 8, 0);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    6 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 2);
                        put32(c, SELF + AUDIO_TRACK_ARRAY + 8, 1);
                        put32(c, ANS + 4 * ID_BC_LOC, 1);
                        put32(c, ANS + 4 * ID_DJ_PLAY, 1);
                        put32(c, ANS + 4 * ID_CATEGORY, 2);
                    }
                    7 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 2);
                        put32(c, SELF + AUDIO_TRACK_ARRAY + 8, 1);
                        put32(c, ANS + 4 * ID_BC_LOC, 1);
                        put32(c, ANS + 4 * ID_DJ_PLAY, 0);
                        put32(c, ANS + 4 * ID_CATEGORY, 1);
                    }
                    8 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 0);
                        put32(c, ANS + 4 * ID_RACE_EVT, 1);
                        put32(c, P_GAME2, 1);
                        put32(c, SELF + AUDIO_6284, 0x17);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    9 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 0);
                        put32(c, ANS + 4 * ID_RACE_EVT, 1);
                        put32(c, P_GAME2, 2);
                        put32(c, SELF + AUDIO_6284, 5);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    10 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 0);
                        put32(c, ANS + 4 * ID_RACE_EVT, 0);
                        put32(c, ANS + 4 * ID_SLOPE, 0);
                        put32(c, SELF + AUDIO_6284, 0x17);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    11 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 0);
                        put32(c, ANS + 4 * ID_RACE_EVT, 0);
                        put32(c, ANS + 4 * ID_SLOPE, 1);
                        put32(c, P_GAME2, 0xffff_ffff);
                        put32(c, SELF + AUDIO_6284, 0x17);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    12 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 0);
                        put32(c, ANS + 4 * ID_RACE_EVT, 0);
                        put32(c, ANS + 4 * ID_SLOPE, 1);
                        put32(c, P_GAME2, 2);
                        put32(c, SELF + AUDIO_6284, 3);
                        put32(c, ANS + 4 * ID_TRANSPORT, 1);
                        put32(c, ANS + 4 * ID_DJ_PLAY, 1);
                    }
                    13 => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 1);
                        put32(c, SELF + AUDIO_6284, 2);
                        put32(c, SELF + AUDIO_TRACK_ARRAY + 8, 2);
                        put32(c, ANS + 4 * ID_BC_LOC, 1);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                    _ => {
                        put32(c, ANS + 4 * ID_ENABLED, 1);
                        put32(c, ANS + 4 * ID_FREERIDE, 0);
                        put32(c, ANS + 4 * ID_RACE_EVT, 0);
                        put32(c, ANS + 4 * ID_SLOPE, 0);
                        put32(c, SELF + AUDIO_6284, 2);
                        put32(c, ANS + 4 * ID_TRANSPORT, 0);
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }
}
