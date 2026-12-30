//! `soundsys_4` (sound system, speech wrappers, race result state, track/race-type queries,
//! section speech timer and crowd sample lists), native (`docs/plans/single-loop.md`, cluster
//! n20, list `list-n20-sound-soundsys-4`).
//!
//! The audio system object, the crowd sample lists and the race-result state stay in guest RAM
//! at their game addresses because other areas are still register-level; fields are accessed
//! through named offsets. Every call to another function stays a `gcall`/`call_ptr` by address
//! so the call logs match the old bodies' (same-unit functions included, until old bodies are
//! deleted). The 64-bit mask/parameter values the old bodies forward are carried as `u64` into
//! all four `a0`..`a3` / `t0`..`t3` lanes; the two unaligned rodata timer constants are read
//! from their real addresses (`0x4a36e8`/`0x4a36f0`). The `ArcadeSay20A7` threshold comparison
//! uses [`FpuF32::le`] with the PS2 total order (`FpuF32::ZERO.le(loaded)`) and records the same
//! FCC bit; `f12` is set to `0` (bits) at the same points (`mtc1 $0, $f12` / `mov.s $f12, $f20`).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the event-due
//! back-edge checks in `CrowdAudio_InitSampleList`, and stale argument registers left for
//! callees that do not read them. Kernel services: none (no semaphore, alarm, thread or handler
//! calls in this list).

use crate::abi::{ret, set_fcc, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, read_metrix, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const GET_TRACK_INFO: u32 = 0x0014_4bc0;
const GET_RACE_MAN: u32 = 0x0028_b1d8;
const GET_GAME_MODULE: u32 = 0x0028_b1e8;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_RIDER: u32 = 0x0028_5d98;
const RIDER_123168: u32 = 0x0012_3168;
const IS_DJ_SPEECH_ON: u32 = 0x0029_f0d8;
const IS_PA_SPEECH_ON: u32 = 0x0029_f128;
const IS_ARCADE_SPEECH_ON: u32 = 0x0029_f160;
const GET_LANGUAGE_MASK: u32 = 0x0029_f198;
const GET_SPEECH_CONTEXT_MASK: u32 = 0x002a_1bd8;
const GET_RIDER_VOICE_MASK: u32 = 0x002a_1d48;
const GET_FINISH_SPEECH_MASK: u32 = 0x002a_1e68;
const IS_TRACK_ID_GROUP0: u32 = 0x002a_40e0;
const IS_TRACK_ID_GROUP1: u32 = 0x002a_4158;
const IS_TRACK_ID_GROUP2: u32 = 0x002a_41c8;
const IS_TRACK_ID_GROUP3: u32 = 0x002a_4238;
const IS_RACE_TYPE_4OR5: u32 = 0x002a_4248;
const IS_TRACK_GROUP0_EVENT: u32 = 0x002a_4078;
const RESET_RACE_RESULT_STATE: u32 = 0x002a_4590;
const STORE_RACE_RESULT: u32 = 0x002a_4660;
const CROWD_AUDIO_FREE_SAMPLE_LIST: u32 = 0x002a_4cf8;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const SPEECH_SYSTEM_STOP_INSTANCE: u32 = 0x002b_11b0;
const MUSIC_PLAYER_GET_SELECTED_SONG_SED: u32 = 0x002b_4908;
const MUSIC_PLAYER_GET_SONG_TAG: u32 = 0x002b_49e0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const SPCH_MAKE_ID: u32 = 0x003d_8008;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `SSXAudioSystem`: the music player subobject/stream handle at `+0x118` (`_vb$10cStreamSys`;
/// it and the stream system's own first word are typed `VbPtr`s read with `vbase`), the speech
/// system at
/// `+0x5560`, the pending-speech words cleared by `ClearPendingSpeech`, the race-result state
/// (`+0x57f8`..`+0x5818`) and the DJ intro words (`+0x5774`/`+0x5778`).
const SYS_STREAM: u32 = 0x118;
const SYS_SPEECH: u32 = 0x5560;
#[cfg(test)]
const SYS_DJ_INTRO_PENDING: u32 = 0x5774;
#[cfg(test)]
const SYS_DJ_INTRO_SED: u32 = 0x5778;
#[cfg(test)]
const SYS_SECTION_SPEECH_ACTIVE: u32 = 0x5818;
#[cfg(test)]
const RR_POSITION: u32 = 0x5814;
/// `RiderMetrix::totals`: `num_frags` and `num_uber_tricks`.
#[cfg(test)]
const METRIX_FRAGS: u32 = 0x128;
#[cfg(test)]
const METRIX_UBER_TRICKS: u32 = 0x114;
#[cfg(test)]
const MODE_MAN_LAST_HEAT: u32 = 0x98;
#[cfg(test)]
const MODE_MAN_NEXT_HEAT: u32 = 0x70;
const WORLD_MODE_MAN: u32 = 0xc0;
const RIDER_SPEECH_OBJ: u32 = 0x6c0;
const VT_DELTA: u32 = 0x38;
const VT_FN: u32 = 0x3c;

/// Globals: the game module pointer (`gp - 0x848`), the speech post hook (`gp + 0x173c`), the
/// event-mode/race-type bytes (`0x535c10`/`0x535c12`), the race-result source word (`0x536730`)
/// and the two 64-bit bank-monitor timer constants.
const GP_WORLD: u32 = 0xffff_f7b8;
const GP_SPEECH_POST: u32 = 0x173c;
const GLOBAL_EVENT_MODE: u32 = 0x0053_5c10;
const GLOBAL_RACE_TYPE: u32 = 0x0053_5c12;
const GLOBAL_RACE_SOURCE: u32 = 0x0053_6730;
const TIMER_CONST_SAY: u32 = 0x004a_36e8;
const TIMER_CONST_SECTION: u32 = 0x004a_36f0;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `f` with whole 64-bit `a0`..`a3`, returning its whole `v0`.
fn call4(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// Call `f` with whole 64-bit `a0`..`a3` and `t0`..`t3`, returning its whole `v0`.
fn call8(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// Call `f` with 32-bit arguments (`gcall` sign-extends them) and capture its whole `v0`.
fn gcall_v(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

// --- DJ / PA / arcade speech wrappers. ---------------------------------------------------------

/// Shared body of `SSXAudioSystem_DJSay212E`/`212F` (0x2a2cf0/0x2a2da0): when DJ speech is on,
/// set event context `event` and post the line with the language and speech context masks.
pub fn dj_say(c: &mut Cpu, this: u32, arg1: u64, event: u64) -> R<()> {
    let _ = call4(c, IS_DJ_SPEECH_ON, [sx(this), 0, 0, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    crate::bankmonitor_2::call_speech_system_set_event_context(
        c,
        speech,
        0,
        event as u32,
        0,
        0xa,
        0,
        0,
        c.f[12],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let language = call4(c, GET_LANGUAGE_MASK, [sx(this), 0, 0, 0])?;
    let context = call4(c, GET_SPEECH_CONTEXT_MASK, [sx(this), arg1, u64::MAX, 0])?;
    let id = gcall_v(c, SPCH_MAKE_ID, [1, 0, event as u32])?;
    let post = rd32(c, gp(c, GP_SPEECH_POST));
    call8(c, post, [id, 2, language, context, 0, 0, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_DJSay212E(self)` (0x2a2cf0): queue DJ speech 0x212e.
pub fn ssx_audio_system_dj_say212e(c: &mut Cpu, this: u32, arg1: u64) -> R<()> {
    dj_say(c, this, arg1, 0x212e)
}

/// `void SSXAudioSystem_DJSay212F(self)` (0x2a2da0): queue DJ speech 0x212f.
pub fn ssx_audio_system_dj_say212f(c: &mut Cpu, this: u32, arg1: u64) -> R<()> {
    dj_say(c, this, arg1, 0x212f)
}

/// `void SSXAudioSystem_PlayDJSongIntro(SSXAudioSystem* self)` (0x2a3170): cut the DJ speech,
/// mark the intro pending and remember the selected song's SED value.
pub fn ssx_audio_system_play_dj_song_intro(c: &mut Cpu, this: u32) -> R<()> {
    crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, this, 0, 0)?;
    let speech = this.wrapping_add(SYS_SPEECH);
    crate::bankmonitor_9::call_speech_system_cancel_pending_instance(c, speech, 0)?;
    with_audio(c, this, |a| a.song_announce_pending = 1);
    let song = this.wrapping_add(SYS_STREAM);
    let sed = call4(c, MUSIC_PLAYER_GET_SELECTED_SONG_SED, [sx(song), 0, 0, 0])?;
    with_audio(c, this, |a| a.song_announce_num = sed as i32);
    Ok(())
}

/// Shared body of `SSXAudioSystem_PASay20C1`/`20C2` (0x2a32b0/0x2a3358): when PA speech is on,
/// set event context `event`, then post the line with the language and rider voice masks.
pub fn pa_say(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    let _ = call4(c, IS_PA_SPEECH_ON, [sx(this), 0, 0, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, event, 0, 0xb, 0, 0, c.f[12],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let language = call4(c, GET_LANGUAGE_MASK, [sx(this), 0, 0, 0])?;
    let race = call4(c, GET_RACE_MAN, [sx(this), 0, 0, 0])?;
    let rider = sx(c.read_object::<Ai, _>(race as u32, |a| a.riders[0]));
    let voice = call4(c, GET_RIDER_VOICE_MASK, [sx(this), rider, 0, 0])?;
    let id = gcall_v(c, SPCH_MAKE_ID, [1, 0, event])?;
    let post = rd32(c, gp(c, GP_SPEECH_POST));
    call8(c, post, [id, 2, language, voice, 0, 0, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_PASay20C1(self)` (0x2a32b0).
pub fn ssx_audio_system_pa_say_20c1(c: &mut Cpu, this: u32) -> R<()> {
    pa_say(c, this, 0x20c1)
}

/// `void SSXAudioSystem_PASay20C2(self)` (0x2a3358).
pub fn ssx_audio_system_pa_say_20c2(c: &mut Cpu, this: u32) -> R<()> {
    pa_say(c, this, 0x20c2)
}

/// `void SSXAudioSystem_PASay20C5(self, rider)` (0x2a3708): on race types 4/5 arm the rider's
/// bank-monitor timer through the virtual method; otherwise post the finish line with the
/// language, rider-voice and finish-speech masks.
pub fn ssx_audio_system_pa_say20c5(c: &mut Cpu, this: u64, rider: u64) -> R<()> {
    let _ = call4(c, IS_PA_SPEECH_ON, [this, 0, 0, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = call4(c, IS_REPLAY_PLAYING, [this, 0, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let _ = call4(c, RIDER_123168, [rider, 0, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let _ = call4(c, IS_RACE_TYPE_4OR5, [this, 0, 0, 0])?;
    let race45 = c.g[V0][0] != 0;
    let low_this = this as u32;
    let low_rider = rider as u32;
    if race45 {
        let base = low_rider.wrapping_add(RIDER_SPEECH_OBJ);
        let a1 = sx(base);
        let obj = rd32(c, base);
        let stream = vbase(c, low_this.wrapping_add(SYS_STREAM));
        let delta = c.lh(obj.wrapping_add(VT_DELTA));
        let inner = vbase(c, stream);
        let target = rd32(c, obj.wrapping_add(VT_FN));
        let a0 = sx((a1 as u32).wrapping_add(delta as u32));
        let mon = sx(inner.wrapping_add(0x1d8));
        let v0 = call4(c, target, [a0, a1, 0, 0])?;
        let timer_arg = c.ld(TIMER_CONST_SAY);
        call8(
            c,
            BANK_MONITOR_ADD_TIMER,
            [mon, sx(0x3e8), timer_arg, 0, v0, 0, 0, 0],
        )?;
        return Ok(());
    }
    c.f[12] = 0;
    let speech = low_this.wrapping_add(SYS_SPEECH);
    crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20c5, 0, 0xb, 0, 0, c.f[12],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let language = call4(c, GET_LANGUAGE_MASK, [this, 0, 0, 0])?;
    let voice = call4(c, GET_RIDER_VOICE_MASK, [this, rider, 0, 0])?;
    let finish = call4(c, GET_FINISH_SPEECH_MASK, [this, rider, 0, 0])?;
    let id = gcall_v(c, SPCH_MAKE_ID, [1, 0, 0x20c5])?;
    let post = rd32(c, gp(c, GP_SPEECH_POST));
    call8(c, post, [id, 3, language, voice, finish, 0, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_ArcadeSay20A7(self, obj, arg)` (0x2a3b18): when arcade speech is on,
/// the object is falling, it is the audio system's bound rider, the replay is off and the speech
/// context is accepted, post the 0x20a7 line.
pub fn ssx_audio_system_arcade_say20a7(c: &mut Cpu, this: u64, obj: u64, arg: u64) -> R<()> {
    let _ = call4(c, IS_ARCADE_SPEECH_ON, [this, 0, 0, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    if obj == 0 {
        return Ok(());
    }
    let loaded = FpuF32(read_rider(c, obj as u32, |x| x.finish_time.to_bits()));
    let le = FpuF32::ZERO.le(loaded);
    set_fcc(c, le);
    if le {
        return Ok(());
    }
    let found = call4(c, FIND_RIDER, [this, u64::MAX, 0, 0])?;
    if obj != found {
        return Ok(());
    }
    let _ = call4(c, IS_REPLAY_PLAYING, [this, 0, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = (this as u32).wrapping_add(SYS_SPEECH);
    crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20a7, 0, 0xc, 0, 0, c.f[12],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let id = gcall_v(c, SPCH_MAKE_ID, [1, 0, 0x20a7])?;
    let post = rd32(c, gp(c, GP_SPEECH_POST));
    call8(c, post, [id, 1, arg, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Track / race-type queries. ----------------------------------------------------------------

/// `bool SSXAudioSystem_IsTrackIdGroup5(self, int id)` (0x2a3fd8): whether the unsigned
/// sign-extended `id - 0x11` is below 5 (track ids 0x11..=0x15).
pub fn ssx_audio_system_is_track_id_group5(id: u32) -> u32 {
    (sx(id.wrapping_sub(0x11)) < 5) as u32
}

/// `bool SSXAudioSystem_IsEventMode4()` (0x2a4040): whether the BE event mode byte is 4.
pub fn ssx_audio_system_is_event_mode4(c: &mut Cpu) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [0, 0, 0, 0])?;
    let _ = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let b = c.lb(GLOBAL_EVENT_MODE);
    Ok(((b ^ 4) < 1) as u32)
}

/// `bool SSXAudioSystem_IsTrackGroup0Event(self)` (0x2a4078): track-id group 0, or event mode
/// 0/5.
pub fn ssx_audio_system_is_track_group0_event(c: &mut Cpu, this: u64) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [this, 0, 0, 0])?;
    let iface = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let info = call4(c, GET_TRACK_INFO, [iface, 0, 0, 0])?;
    let track = c.lw(info as u32);
    let _ = call4(c, IS_TRACK_ID_GROUP0, [this, track, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(1);
    }
    let b = c.lb(GLOBAL_EVENT_MODE);
    if b == 0 {
        return Ok(1);
    }
    Ok(((b ^ 5) < 1) as u32)
}

/// `bool SSXAudioSystem_IsTrackGroup1Event(self)` (0x2a40e8): track-id group 1, or event mode
/// 1/6.
pub fn ssx_audio_system_is_track_group1_event(c: &mut Cpu, this: u64) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [this, 0, 0, 0])?;
    let iface = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let info = call4(c, GET_TRACK_INFO, [iface, 0, 0, 0])?;
    let track = c.lw(info as u32);
    let _ = call4(c, IS_TRACK_ID_GROUP1, [this, track, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(1);
    }
    let b = c.lb(GLOBAL_EVENT_MODE);
    if b == 1 {
        return Ok(1);
    }
    Ok(((b ^ 6) < 1) as u32)
}

/// `bool SSXAudioSystem_IsTrackGroup2Event(self)` (0x2a4168): track-id group 2, or event mode
/// 2.
pub fn ssx_audio_system_is_track_group2_event(c: &mut Cpu, this: u64) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [this, 0, 0, 0])?;
    let iface = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let info = call4(c, GET_TRACK_INFO, [iface, 0, 0, 0])?;
    let track = c.lw(info as u32);
    let _ = call4(c, IS_TRACK_ID_GROUP2, [this, track, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(1);
    }
    let b = c.lb(GLOBAL_EVENT_MODE);
    Ok(((b ^ 2) < 1) as u32)
}

/// `bool SSXAudioSystem_IsTrackGroup3Event(self)` (0x2a41d8): track-id group 3, or event mode
/// 3.
pub fn ssx_audio_system_is_track_group3_event(c: &mut Cpu, this: u64) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [this, 0, 0, 0])?;
    let iface = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let info = call4(c, GET_TRACK_INFO, [iface, 0, 0, 0])?;
    let track = c.lw(info as u32);
    let _ = call4(c, IS_TRACK_ID_GROUP3, [this, track, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(1);
    }
    let b = c.lb(GLOBAL_EVENT_MODE);
    Ok(((b ^ 3) < 1) as u32)
}

/// `bool SSXAudioSystem_IsRaceType4or5(self)` (0x2a4248): whether the BE race type byte is 4 or
/// 5.
pub fn ssx_audio_system_is_race_type4_or5(c: &mut Cpu) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [0, 0, 0, 0])?;
    let _ = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let b = c.lb(GLOBAL_RACE_TYPE);
    Ok((b == 4 || b == 5) as u32)
}

/// `bool SSXAudioSystem_IsRaceType4(self)` (0x2a4290): whether the BE race type byte is 4.
pub fn ssx_audio_system_is_race_type4(c: &mut Cpu) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [0, 0, 0, 0])?;
    let _ = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let b = c.lb(GLOBAL_RACE_TYPE);
    Ok(((b ^ 4) < 1) as u32)
}

/// `bool SSXAudioSystem_IsRaceType6to8(self)` (0x2a4318): whether the signed race type byte is
/// in 6..8.
pub fn ssx_audio_system_is_race_type6_to8(c: &mut Cpu) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [0, 0, 0, 0])?;
    let _ = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let b = c.lb(GLOBAL_RACE_TYPE) as i64;
    Ok((6..9).contains(&b) as u32)
}

/// `bool SSXAudioSystem_IsRaceType9to11(self)` (0x2a4368): whether the signed race type byte is
/// in 9..11.
pub fn ssx_audio_system_is_race_type9_to11(c: &mut Cpu) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [0, 0, 0, 0])?;
    let _ = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let b = c.lb(GLOBAL_RACE_TYPE) as i64;
    Ok((9..12).contains(&b) as u32)
}

// --- Race-result state. ------------------------------------------------------------------------

/// `void SSXAudioSystem_ClearPendingSpeech(this)` (0x2a4550): zeroes the fourteen pending-speech
/// words.
pub fn ssx_audio_system_clear_pending_speech(c: &mut Cpu, this: u32) {
    with_audio(c, this, |a| {
        a.rider_remark_pending = 0;
        a.pending_line_8422 = 0;
        a.pending_place_line = 0;
        a.pending_between_events_line = 0;
        a.pending_between_events_line2 = 0;
        a.pending_bonus_between_events_line = 0;
        a.pending_location_part_line = 0;
        a.pending_other_line = 0;
        a.pending_choice_line = 0;
        a.pending_peak_line_8378 = 0;
        a.pending_location_line = 0;
        a.song_announce_pending = 0;
        a.pending_line_8492 = 0;
        a.pending_peak_line_8491 = 0;
    });
}

/// `void SSXAudioSystem_ResetRaceResultState(self, int flag)` (0x2a4590): clear the race-result
/// state; the "no result yet" cells become -1 (and `+0x580c` when `flag`), the position 0x17.
pub fn ssx_audio_system_reset_race_result_state(c: &mut Cpu, this: u32, flag: u64) {
    with_audio(c, this, |a| {
        a.event_result_pending = 0;
        a.event_finished = 0;
        a.event_result_frags = 0;
        a.event_result_uber_tricks = 0;
        a.event_result_place = -1;
        a.event_result_location = -1;
        if flag != 0 {
            a.last_event_result_line = -1;
        }
        a.last_transport_track = 0x17;
    });
}

/// `void SSXAudioSystem_RecordRaceResult(self)` (0x2a45c0): when the current race event is
/// live, reset the result state, then store the rider's place, the riders they knocked down (in a
/// race) and their uber tricks.
pub fn ssx_audio_system_record_race_result(c: &mut Cpu, this: u64) -> R<()> {
    let world = c.lw(gp(c, GP_WORLD));
    let manager = rd32(c, (world as u32).wrapping_add(WORLD_MODE_MAN));
    if read_game_mode_man(c, manager, |m| m.heat_num) == 1 {
        call4(c, RESET_RACE_RESULT_STATE, [this, 0, 0, 0])?;
    }
    let source = c.lw(GLOBAL_RACE_SOURCE);
    let race = call4(c, GET_RACE_MAN, [0, 0, 0, 0])?;
    let rider = sx(c.read_object::<Ai, _>(race as u32, |a| a.riders[0]));
    let event = call4(c, IS_TRACK_GROUP0_EVENT, [this, 0, 0, 0])?;
    let metrix = read_rider(c, rider as u32, |x| x.metrix);
    let (frags, uber_tricks) = read_metrix(c, metrix, |m| {
        (
            sx(m.totals.num_frags as u32),
            sx(m.totals.num_uber_tricks as u32),
        )
    });
    let frags = if event == 0 { 0 } else { frags };
    let t0 = read_rider(c, rider as u32, |x| sx(x.did_not_finish as u32)) ^ 1;
    call8(
        c,
        STORE_RACE_RESULT,
        [this, source, frags, uber_tricks, t0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void SSXAudioSystem_StoreRaceResult(self, source, add_a, add_b, flags)` (0x2a4660):
/// add the heat's knockdowns and uber tricks to the event's (`+0x5804`/`+0x5808`). After the
/// last heat, or when the next one is not a later one, record the place and the track first.
pub fn ssx_audio_system_store_race_result(
    c: &mut Cpu,
    this: u32,
    source: u32,
    add_a: u32,
    add_b: u32,
    flags: u64,
) -> R<()> {
    let world = c.lw(gp(c, GP_WORLD));
    let manager = rd32(c, (world as u32).wrapping_add(WORLD_MODE_MAN));
    let (heat, next_heat, last) =
        read_game_mode_man(c, manager, |m| (m.heat_num, m.next_heat, m.is_last_heat));
    let early = last == 0 && heat < next_heat;

    let base_a: u32 = if early {
        read_audio(c, this, |a| a.event_result_frags) as u32
    } else {
        with_audio(c, this, |a| a.event_result_pending = 1);
        if flags != 0 && heat == 3 {
            with_audio(c, this, |a| a.event_finished = 1);
        }
        with_audio(c, this, |a| a.event_result_place = source as i32);
        let module = call4(c, GET_GAME_MODULE, [0, 0, 0, 0])?;
        let iface = call4(c, BE_GET_INTERFACE, [module, 0, 0, 0])?;
        let info = call4(c, GET_TRACK_INFO, [iface, 0, 0, 0])?;
        let track = rd32(c, info as u32);
        with_audio(c, this, |a| a.event_result_location = track as i32);
        read_audio(c, this, |a| a.event_result_frags) as u32
    };
    let base_b = read_audio(c, this, |a| a.event_result_uber_tricks) as u32;
    let next_a = base_a.wrapping_add(add_a);
    let next_b = base_b.wrapping_add(add_b);
    with_audio(c, this, |a| {
        a.event_result_frags = next_a as i32;
        a.event_result_uber_tricks = next_b as i32;
    });
    Ok(())
}

/// `bool SSXAudioSystem_HasTrackChanged(self)` (0x2a4718): whether the current track differs
/// from the saved track and the saved track is not "none" (0x17).
pub fn ssx_audio_system_has_track_changed(c: &mut Cpu, this: u32) -> R<u32> {
    let inst = call4(c, BE_GET_INSTANCE, [sx(this), 0, 0, 0])?;
    let iface = call4(c, BE_GET_INTERFACE, [inst, 0, 0, 0])?;
    let info = call4(c, GET_TRACK_INFO, [iface, 0, 0, 0])?;
    let track = c.lw(info as u32);
    let saved = sx(read_audio(c, this, |a| a.last_transport_track) as u32);
    if track == saved {
        return Ok(0);
    }
    if saved != 0x17 {
        return Ok(1);
    }
    Ok(0)
}

/// `void SSXAudioSystem_StartSectionSpeechTimer(self)` (0x2a49e8): mark the section speech
/// active and arm the bank monitor's 30 s timer.
pub fn ssx_audio_system_start_section_speech_timer(c: &mut Cpu, this: u32) -> R<()> {
    with_audio(c, this, |a| a.scripted_dj_line = 1);
    let stream = vbase(c, this.wrapping_add(SYS_STREAM));
    let timer_arg = c.ld(TIMER_CONST_SECTION);
    let inner = vbase(c, stream);
    let mon = sx(inner.wrapping_add(0x1d8));
    call8(
        c,
        BANK_MONITOR_ADD_TIMER,
        [mon, sx(0x7530), timer_arg, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void SSXAudioSystem_StopSpeechOnReset(self)` (0x2a4b68): when the music player is on song
/// tag 0x191, stop the speech instance.
pub fn ssx_audio_system_stop_speech_on_reset(c: &mut Cpu, this: u32) -> R<()> {
    let song = this.wrapping_add(SYS_STREAM);
    let tag = call4(c, MUSIC_PLAYER_GET_SONG_TAG, [sx(song), 0, 0, 0])?;
    if tag != 0x191 {
        return Ok(());
    }
    let speech = sx(this.wrapping_add(SYS_SPEECH));
    let _ = call4(c, SPEECH_SYSTEM_STOP_INSTANCE, [speech, 0, 0, 0])?;
    Ok(())
}

// --- Crowd audio sample lists. -----------------------------------------------------------------

/// `void CrowdAudio_InitSampleList(list)` (0x2a4ba8): clear the list's count and its five
/// per-category buckets.
pub fn crowd_audio_init_sample_list(c: &mut Cpu, this: u32) {
    // The list is a `tCrowdEventData` of the audio system: raw writes through a window.
    c.lend_at(&[this], |c| {
        wr32(c, this, 0);
        for i in (1..=5u32).rev() {
            wr32(c, this.wrapping_add(i * 4), 0);
        }
    });
}

/// `void CrowdAudio_DeleteSampleList(list, flags)` (0x2a4be0): free the sample list and, when
/// `flags & 1`, delete the object.
pub fn crowd_audio_delete_sample_list(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    let _ = call4(c, CROWD_AUDIO_FREE_SAMPLE_LIST, [sx(this), 0, 0, 0])?;
    if flags & 1 != 0 {
        let _ = call4(c, BUILTIN_DELETE, [sx(this), 0, 0, 0])?;
    }
    Ok(())
}

/// `void* CrowdAudio_PickRandomSample(list)` (0x2a4ca0): a random entry of the sample list, or
/// 0 when the list is empty.
pub fn crowd_audio_pick_random_sample(c: &mut Cpu, list: u32) -> R<u64> {
    // The list is a `tCrowdEventData` of the audio system: raw reads through a window.
    let count = c.peek_at(&[list], |c| c.lw(list));
    if count == 0 {
        return Ok(0);
    }
    let r = ssx3_game_bx::bxrandom::call_rand_next_main(c)?;
    let n = count as u32;
    let rem = r % n;
    let idx = sx(list.wrapping_add(rem.wrapping_shl(2)));
    let at = (idx as u32).wrapping_add(4);
    let sample = c.peek_at(&[list, at], |c| c.lw(at));
    Ok(sample)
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

fn a_ssx_audio_system_dj_say212e(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say212e)
}

fn e_ssx_audio_system_dj_say212e(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say212e(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say212f(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say212f)
}

fn e_ssx_audio_system_dj_say212f(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say212f(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_play_dj_song_intro(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_dj_song_intro)
}

fn e_ssx_audio_system_play_dj_song_intro(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_dj_song_intro(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_pa_say_20c1(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_pa_say_20c1)
}

fn e_ssx_audio_system_pa_say_20c1(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_pa_say_20c1(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_pa_say_20c2(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_pa_say_20c2)
}

fn e_ssx_audio_system_pa_say_20c2(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_pa_say_20c2(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_pa_say20c5(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_pa_say20c5)
}

fn e_ssx_audio_system_pa_say20c5(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_pa_say20c5(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_arcade_say20a7(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_arcade_say20a7)
}

fn e_ssx_audio_system_arcade_say20a7(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_arcade_say20a7(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_track_id_group5(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_id_group5)
}

fn e_ssx_audio_system_is_track_id_group5(c: &mut Cpu, a: &Args) -> Done {
    set_ret(c, ssx_audio_system_is_track_id_group5(a.w(1)));
    Ok(Out::VOID)
}

fn a_ssx_audio_system_is_event_mode4(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_event_mode4)
}

fn e_ssx_audio_system_is_event_mode4(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_event_mode4(c)?))
}

fn a_ssx_audio_system_is_track_group0_event(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_group0_event)
}

fn e_ssx_audio_system_is_track_group0_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_track_group0_event(
        c,
        a.d(0),
    )?))
}

fn a_ssx_audio_system_is_track_group1_event(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_group1_event)
}

fn e_ssx_audio_system_is_track_group1_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_track_group1_event(
        c,
        a.d(0),
    )?))
}

fn a_ssx_audio_system_is_track_group2_event(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_group2_event)
}

fn e_ssx_audio_system_is_track_group2_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_track_group2_event(
        c,
        a.d(0),
    )?))
}

fn a_ssx_audio_system_is_track_group3_event(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_track_group3_event)
}

fn e_ssx_audio_system_is_track_group3_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_track_group3_event(
        c,
        a.d(0),
    )?))
}

fn a_ssx_audio_system_is_race_type4_or5(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_race_type4_or5)
}

fn e_ssx_audio_system_is_race_type4_or5(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_race_type4_or5(c)?))
}

fn a_ssx_audio_system_is_race_type4(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_race_type4)
}

fn e_ssx_audio_system_is_race_type4(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_race_type4(c)?))
}

fn a_ssx_audio_system_is_race_type6_to8(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_race_type6_to8)
}

fn e_ssx_audio_system_is_race_type6_to8(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_race_type6_to8(c)?))
}

fn a_ssx_audio_system_is_race_type9_to11(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_race_type9_to11)
}

fn e_ssx_audio_system_is_race_type9_to11(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_race_type9_to11(c)?))
}

fn a_ssx_audio_system_clear_pending_speech(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_clear_pending_speech)
}

fn e_ssx_audio_system_clear_pending_speech(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_clear_pending_speech(c, a.w(0));
    Ok(Out::VOID)
}

fn a_ssx_audio_system_reset_race_result_state(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_reset_race_result_state)
}

fn e_ssx_audio_system_reset_race_result_state(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_reset_race_result_state(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

fn a_ssx_audio_system_record_race_result(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_record_race_result)
}

fn e_ssx_audio_system_record_race_result(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_record_race_result(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_store_race_result(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_store_race_result)
}

fn e_ssx_audio_system_store_race_result(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_store_race_result(c, a.w(0), a.w(1), a.w(2), a.w(3), a.d(4))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_has_track_changed(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_has_track_changed)
}

fn e_ssx_audio_system_has_track_changed(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_has_track_changed(c, a.w(0))?))
}

fn a_ssx_audio_system_start_section_speech_timer(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_start_section_speech_timer)
}

fn e_ssx_audio_system_start_section_speech_timer(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_start_section_speech_timer(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_stop_speech_on_reset(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_speech_on_reset)
}

fn e_ssx_audio_system_stop_speech_on_reset(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_stop_speech_on_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_init_sample_list(c: &mut Cpu) {
    adapt(c, e_crowd_audio_init_sample_list)
}

fn e_crowd_audio_init_sample_list(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_init_sample_list(c, a.w(0));
    Ok(Out::VOID)
}

fn a_crowd_audio_delete_sample_list(c: &mut Cpu) {
    adapt(c, e_crowd_audio_delete_sample_list)
}

fn e_crowd_audio_delete_sample_list(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_delete_sample_list(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_pick_random_sample(c: &mut Cpu) {
    adapt(c, e_crowd_audio_pick_random_sample)
}

fn e_crowd_audio_pick_random_sample(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(crowd_audio_pick_random_sample(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_IsTrackGroup2Event called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_group2_event(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_group2_event)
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
        let r = ssx_audio_system_is_track_group2_event(c, ssx3_ee_rt::cpu::sx(x0));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackGroup3Event called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_group3_event(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a41d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_group3_event)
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
        let r = ssx_audio_system_is_track_group3_event(c, ssx3_ee_rt::cpu::sx(x0));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay212E called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say212e(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2cf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say212e)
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
        let r = ssx_audio_system_dj_say212e(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay212F called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say212f(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2da0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say212f)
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
        let r = ssx_audio_system_dj_say212f(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_PlayDJSongIntro called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_play_dj_song_intro(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3170;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_play_dj_song_intro)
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
        let r = ssx_audio_system_play_dj_song_intro(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackGroup0Event called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_group0_event(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_group0_event)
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
        let r = ssx_audio_system_is_track_group0_event(c, ssx3_ee_rt::cpu::sx(x0));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackGroup1Event called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_group1_event(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a40e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_group1_event)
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
        let r = ssx_audio_system_is_track_group1_event(c, ssx3_ee_rt::cpu::sx(x0));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ClearPendingSpeech called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_clear_pending_speech(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4550;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_clear_pending_speech)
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
        ssx_audio_system_clear_pending_speech(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_RecordRaceResult called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_record_race_result(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a45c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_record_race_result)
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
        let r = ssx_audio_system_record_race_result(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_HasTrackChanged called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_has_track_changed(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4718;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_has_track_changed)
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
        let r = ssx_audio_system_has_track_changed(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_InitSampleList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_init_sample_list(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4ba8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_init_sample_list)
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
        crowd_audio_init_sample_list(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_PickRandomSample called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_pick_random_sample(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4ca0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_pick_random_sample)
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
        let r = crowd_audio_pick_random_sample(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_PASay20C5 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_pa_say20c5(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3708;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_pa_say20c5)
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
        let r = ssx_audio_system_pa_say20c5(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsTrackIdGroup5 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_track_id_group5(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3fd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_track_id_group5)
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
        set_ret(c, ssx_audio_system_is_track_id_group5(x1));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsEventMode4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_event_mode4(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4040;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_event_mode4)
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
        let r = ssx_audio_system_is_event_mode4(c);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsRaceType4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_race_type4(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4290;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_race_type4)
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
        let r = ssx_audio_system_is_race_type4(c);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsRaceType6to8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_race_type6_to8(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4318;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_race_type6_to8)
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
        let r = ssx_audio_system_is_race_type6_to8(c);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsRaceType9to11 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_race_type9_to11(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_race_type9_to11)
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
        let r = ssx_audio_system_is_race_type9_to11(c);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_2cf0,
        a_ssx_audio_system_dj_say212e,
        "SSXAudioSystem_DJSay212E",
    ),
    (
        0x002a_2da0,
        a_ssx_audio_system_dj_say212f,
        "SSXAudioSystem_DJSay212F",
    ),
    (
        0x002a_3170,
        a_ssx_audio_system_play_dj_song_intro,
        "SSXAudioSystem_PlayDJSongIntro",
    ),
    (
        0x002a_32b0,
        a_ssx_audio_system_pa_say_20c1,
        "SSXAudioSystem_PASay20C1",
    ),
    (
        0x002a_3358,
        a_ssx_audio_system_pa_say_20c2,
        "SSXAudioSystem_PASay20C2",
    ),
    (
        0x002a_3708,
        a_ssx_audio_system_pa_say20c5,
        "SSXAudioSystem_PASay20C5",
    ),
    (
        0x002a_3b18,
        a_ssx_audio_system_arcade_say20a7,
        "SSXAudioSystem_ArcadeSay20A7",
    ),
    (
        0x002a_3fd8,
        a_ssx_audio_system_is_track_id_group5,
        "SSXAudioSystem_IsTrackIdGroup5",
    ),
    (
        0x002a_4040,
        a_ssx_audio_system_is_event_mode4,
        "SSXAudioSystem_IsEventMode4",
    ),
    (
        0x002a_4078,
        a_ssx_audio_system_is_track_group0_event,
        "SSXAudioSystem_IsTrackGroup0Event",
    ),
    (
        0x002a_40e8,
        a_ssx_audio_system_is_track_group1_event,
        "SSXAudioSystem_IsTrackGroup1Event",
    ),
    (
        0x002a_4168,
        a_ssx_audio_system_is_track_group2_event,
        "SSXAudioSystem_IsTrackGroup2Event",
    ),
    (
        0x002a_41d8,
        a_ssx_audio_system_is_track_group3_event,
        "SSXAudioSystem_IsTrackGroup3Event",
    ),
    (
        0x002a_4248,
        a_ssx_audio_system_is_race_type4_or5,
        "SSXAudioSystem_IsRaceType4or5",
    ),
    (
        0x002a_4290,
        a_ssx_audio_system_is_race_type4,
        "SSXAudioSystem_IsRaceType4",
    ),
    (
        0x002a_4318,
        a_ssx_audio_system_is_race_type6_to8,
        "SSXAudioSystem_IsRaceType6to8",
    ),
    (
        0x002a_4368,
        a_ssx_audio_system_is_race_type9_to11,
        "SSXAudioSystem_IsRaceType9to11",
    ),
    (
        0x002a_4550,
        a_ssx_audio_system_clear_pending_speech,
        "SSXAudioSystem_ClearPendingSpeech",
    ),
    (
        0x002a_4590,
        a_ssx_audio_system_reset_race_result_state,
        "SSXAudioSystem_ResetRaceResultState",
    ),
    (
        0x002a_45c0,
        a_ssx_audio_system_record_race_result,
        "SSXAudioSystem_RecordRaceResult",
    ),
    (
        0x002a_4660,
        a_ssx_audio_system_store_race_result,
        "SSXAudioSystem_StoreRaceResult",
    ),
    (
        0x002a_4718,
        a_ssx_audio_system_has_track_changed,
        "SSXAudioSystem_HasTrackChanged",
    ),
    (
        0x002a_49e8,
        a_ssx_audio_system_start_section_speech_timer,
        "SSXAudioSystem_StartSectionSpeechTimer",
    ),
    (
        0x002a_4b68,
        a_ssx_audio_system_stop_speech_on_reset,
        "SSXAudioSystem_StopSpeechOnReset",
    ),
    (
        0x002a_4ba8,
        a_crowd_audio_init_sample_list,
        "CrowdAudio_InitSampleList",
    ),
    (
        0x002a_4be0,
        a_crowd_audio_delete_sample_list,
        "CrowdAudio_DeleteSampleList",
    ),
    (
        0x002a_4ca0,
        a_crowd_audio_pick_random_sample,
        "CrowdAudio_PickRandomSample",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const RIDER_METRIX: u32 = 0x790;
    const RIDER_EVENT_FLAG: u32 = 0x480;
    const ARCADE_FALL_FIELD: u32 = 0x470;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};

    const RACE_MAN_RIDER: u32 = 0x28;

    /// Adopt the stream system's two virtual-base words (`SYS + 0x118` and the word it names,
    /// `PTR_STORE`) as `VbPtr`s (their blocks made stale) on about half the seeds, after every
    /// raw write of the fixture.
    fn adopt_stream_vbases(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [SYS + SYS_STREAM, PTR_STORE] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_4`).
    const GATE: u32 = DATA + 0x2310;
    const MAGIC: u32 = 0x5e20_0022;

    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x10000;
    const CFG_BE: u32 = 0x00;
    const CFG_IFACE: u32 = 0x08;
    const CFG_TRACK_PTR: u32 = 0x10;
    const CFG_BE_LIB: u32 = 0x18;
    const CFG_RACE_PTR: u32 = 0x20;
    const CFG_DJ_ON: u32 = 0x28;
    const CFG_PA_ON: u32 = 0x30;
    const CFG_ARCADE_ON: u32 = 0x38;
    const CFG_LANG: u32 = 0x40;
    const CFG_CTX_MASK: u32 = 0x48;
    const CFG_VOICE: u32 = 0x50;
    const CFG_FINISH: u32 = 0x58;
    const CFG_SET_CTX: u32 = 0x60;
    const CFG_CANCEL: u32 = 0x68;
    const CFG_SED: u32 = 0x70;
    const CFG_TAG: u32 = 0x78;
    const CFG_STOP: u32 = 0x80;
    const CFG_REPLAY: u32 = 0x88;
    const CFG_RIDER_CHECK: u32 = 0x90;
    const CFG_RACE45: u32 = 0x98;
    const CFG_FIND_RIDER: u32 = 0xa0;
    const CFG_ADD_TIMER: u32 = 0xa8;
    const CFG_GROUP_MATCH: u32 = 0xb0;
    const CFG_EVENT: u32 = 0xb8;
    const CFG_RESET: u32 = 0xc0;
    const CFG_STORE: u32 = 0xc8;
    const CFG_FREE_LIST: u32 = 0xd0;
    const CFG_DELETE: u32 = 0xd8;
    const CFG_RAND: u32 = 0xe0;
    const CFG_MAKE_ID: u32 = 0xe8;
    const CFG_POST: u32 = 0xf0;
    const CFG_VIRTUAL: u32 = 0xf8;
    const CFG_DJ_SAY: u32 = 0x100;

    const JOURNAL: u32 = DATA + 0x10200;
    const J_SET_T0: u32 = JOURNAL;
    const J_SET_T1: u32 = JOURNAL + 0x08;
    const J_SET_T2: u32 = JOURNAL + 0x10;
    const J_TIMER_T0: u32 = JOURNAL + 0x18;
    const J_TIMER_T1: u32 = JOURNAL + 0x20;
    const J_TIMER_T2: u32 = JOURNAL + 0x28;
    const J_TIMER_T3: u32 = JOURNAL + 0x30;
    const J_POST_A0: u32 = JOURNAL + 0x38;
    const J_POST_A1: u32 = JOURNAL + 0x40;
    const J_POST_A2: u32 = JOURNAL + 0x48;
    const J_POST_A3: u32 = JOURNAL + 0x50;
    const J_POST_T0: u32 = JOURNAL + 0x58;
    const J_STORE_T0: u32 = JOURNAL + 0x60;
    const J_CTX_A0: u32 = JOURNAL + 0x68;
    const J_CTX_A1: u32 = JOURNAL + 0x70;
    const J_CTX_A2: u32 = JOURNAL + 0x78;

    // Fixture objects: DATA + 0x20000 .. 0x36000 (the audio system spans up to +0x5818).
    const SYS: u32 = DATA + 0x20000;
    const OBJ: u32 = DATA + 0x28000;
    const WORLD: u32 = DATA + 0x30000;
    const STATE: u32 = DATA + 0x31000;
    const RACE_MAN: u32 = DATA + 0x32000;
    const RIDER: u32 = DATA + 0x33000;
    const TRACK_INFO: u32 = DATA + 0x33800;
    const PTR_STORE: u32 = DATA + 0x34000;
    const MON_BASE: u32 = DATA + 0x35000;
    const VTBL: u32 = DATA + 0x33000;
    const METRIX: u32 = DATA + 0x36000;

    /// `SPCH_QueueEvent`, the real speech post-hook target installed at `gp + 0x173c`.
    const POST_HOOK: u32 = 0x003d_76f0;
    /// A real function slot used as the rider virtual method target in `PASay20C5`'s fixture.
    const VIRTUAL_TARGET: u32 = 0x002a_3170;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn set64(c: &mut Cpu, off: u32, v: u64) {
        c.bus.write64(CFG + off, v);
    }

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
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
                static ARMED: std::sync::Once = std::sync::Once::new();
                ARMED.call_once(|| {
                    $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            { let v = cfg64(c, CFG_BE); answer64(c, v) }
        };
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            { let v = cfg64(c, CFG_IFACE); answer64(c, v) }
        };
        fake_get_track_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            { let v = cfg64(c, CFG_TRACK_PTR); answer64(c, v) }
        };
        fake_get_be_library s07 OVERRIDE_0028B1E8 f_0028b1e8__generated |c| {
            { let v = cfg64(c, CFG_BE_LIB); answer64(c, v) }
        };
        fake_get_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            { let v = cfg64(c, CFG_RACE_PTR); answer64(c, v) }
        };
        fake_is_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            { let v = cfg64(c, CFG_REPLAY); answer64(c, v) }
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            { let v = cfg64(c, CFG_FIND_RIDER); answer64(c, v) }
        };
        fake_rider_123168 s00 OVERRIDE_00123168 f_00123168__generated |c| {
            { let v = cfg64(c, CFG_RIDER_CHECK); answer64(c, v) }
        };
        fake_is_dj_speech_on s08 OVERRIDE_0029F0D8 f_0029f0d8__generated |c| {
            { let v = cfg64(c, CFG_DJ_ON); answer64(c, v) }
        };
        fake_is_pa_speech_on s08 OVERRIDE_0029F128 f_0029f128__generated |c| {
            { let v = cfg64(c, CFG_PA_ON); answer64(c, v) }
        };
        fake_is_arcade_speech_on s08 OVERRIDE_0029F160 f_0029f160__generated |c| {
            { let v = cfg64(c, CFG_ARCADE_ON); answer64(c, v) }
        };
        fake_get_language_mask s08 OVERRIDE_0029F198 f_0029f198__generated |c| {
            { let v = cfg64(c, CFG_LANG); answer64(c, v) }
        };
        fake_get_speech_context_mask s08 OVERRIDE_002A1BD8 f_002a1bd8__generated |c| {
            put64(c, J_CTX_A0, c.g[A0][0]);
            put64(c, J_CTX_A1, c.g[A1][0]);
            put64(c, J_CTX_A2, c.g[A2][0]);
            { let v = cfg64(c, CFG_CTX_MASK); answer64(c, v) }
        };
        fake_get_rider_voice_mask s08 OVERRIDE_002A1D48 f_002a1d48__generated |c| {
            { let v = cfg64(c, CFG_VOICE); answer64(c, v) }
        };
        fake_get_finish_speech_mask s08 OVERRIDE_002A1E68 f_002a1e68__generated |c| {
            { let v = cfg64(c, CFG_FINISH); answer64(c, v) }
        };
        fake_set_event_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            put64(c, J_SET_T0, c.g[T0][0]);
            put64(c, J_SET_T1, c.g[T1][0]);
            put64(c, J_SET_T2, c.g[T2][0]);
            { let v = cfg64(c, CFG_SET_CTX); answer64(c, v) }
        };
        fake_cancel_pending s08 OVERRIDE_002B1758 f_002b1758__generated |c| {
            { let v = cfg64(c, CFG_CANCEL); answer64(c, v) }
        };
        fake_get_sed s08 OVERRIDE_002B4908 f_002b4908__generated |c| {
            { let v = cfg64(c, CFG_SED); answer64(c, v) }
        };
        fake_get_song_tag s08 OVERRIDE_002B49E0 f_002b49e0__generated |c| {
            { let v = cfg64(c, CFG_TAG); answer64(c, v) }
        };
        fake_stop_instance s08 OVERRIDE_002B11B0 f_002b11b0__generated |c| {
            { let v = cfg64(c, CFG_STOP); answer64(c, v) }
        };
        fake_dj_say20e5 s08 OVERRIDE_002A26F0 f_002a26f0__generated |c| {
            { let v = cfg64(c, CFG_DJ_SAY); answer64(c, v) }
        };
        fake_race45 s08 OVERRIDE_002A4248 f_002a4248__generated |c| {
            { let v = cfg64(c, CFG_RACE45); answer64(c, v) }
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            put64(c, J_TIMER_T0, c.g[T0][0]);
            put64(c, J_TIMER_T1, c.g[T1][0]);
            put64(c, J_TIMER_T2, c.g[T2][0]);
            put64(c, J_TIMER_T3, c.g[T3][0]);
            { let v = cfg64(c, CFG_ADD_TIMER); answer64(c, v) }
        };
        fake_group0_id s08 OVERRIDE_002A40E0 f_002a40e0__generated |c| {
            { let v = cfg64(c, CFG_GROUP_MATCH); answer64(c, v) }
        };
        fake_group1_id s08 OVERRIDE_002A4158 f_002a4158__generated |c| {
            { let v = cfg64(c, CFG_GROUP_MATCH); answer64(c, v) }
        };
        fake_group2_id s08 OVERRIDE_002A41C8 f_002a41c8__generated |c| {
            { let v = cfg64(c, CFG_GROUP_MATCH); answer64(c, v) }
        };
        fake_group3_id s08 OVERRIDE_002A4238 f_002a4238__generated |c| {
            { let v = cfg64(c, CFG_GROUP_MATCH); answer64(c, v) }
        };
        fake_group0_event s08 OVERRIDE_002A4078 f_002a4078__generated |c| {
            { let v = cfg64(c, CFG_EVENT); answer64(c, v) }
        };
        fake_reset_result s08 OVERRIDE_002A4590 f_002a4590__generated |c| {
            { let v = cfg64(c, CFG_RESET); answer64(c, v) }
        };
        fake_store_result s08 OVERRIDE_002A4660 f_002a4660__generated |c| {
            put64(c, J_STORE_T0, c.g[T0][0]);
            { let v = cfg64(c, CFG_STORE); answer64(c, v) }
        };
        fake_free_sample_list s08 OVERRIDE_002A4CF8 f_002a4cf8__generated |c| {
            { let v = cfg64(c, CFG_FREE_LIST); answer64(c, v) }
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            { let v = cfg64(c, CFG_DELETE); answer64(c, v) }
        };
        fake_rand_next_main s10 OVERRIDE_003177F0 f_003177f0__generated |c| {
            { let v = cfg64(c, CFG_RAND); answer64(c, v) }
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            { let v = cfg64(c, CFG_MAKE_ID); answer64(c, v) }
        };
        fake_post_hook s14 OVERRIDE_003D76F0 f_003d76f0__generated |c| {
            put64(c, J_POST_A0, c.g[A0][0]);
            put64(c, J_POST_A1, c.g[A1][0]);
            put64(c, J_POST_A2, c.g[A2][0]);
            put64(c, J_POST_A3, c.g[A3][0]);
            let argc = c.g[A1][0];
            let t0 = if argc >= 3 { c.g[T0][0] } else { 0 };
            put64(c, J_POST_T0, t0);
            { let v = cfg64(c, CFG_POST); answer64(c, v) }
        };
        fake_virtual s08 OVERRIDE_002A3170 f_002a3170__generated |c| {
            { let v = cfg64(c, CFG_VIRTUAL); answer64(c, v) }
        };
    }

    macro_rules! wrap_result {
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
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        c.bus.write64(RESULT, 0);
        put64(c, GAME_GP.wrapping_add(GP_SPEECH_POST), POST_HOOK as u64);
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

    fn run_leaf(typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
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

    fn pick_bool64(r: &mut Rng, seed: u32, zero_mod: u32, zero_rem: u32) -> u64 {
        if seed % zero_mod == zero_rem {
            0
        } else {
            match (seed / zero_mod) % 4 {
                0 => 1,
                1 => 0x1_0000_0000,
                2 => 0x8000_0000_0000_0000,
                _ => rand64(r) | 1,
            }
        }
    }

    // --- DJ / PA / arcade speech wrappers. ------------------------------------------------------

    fn dj_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, _event: u32) {
        put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), POST_HOOK);
        set64(c, CFG_DJ_ON, pick_bool64(r, seed, 6, 0));
        set64(c, CFG_SET_CTX, pick_bool64(r, seed, 6, 1));
        set64(c, CFG_LANG, rand64(r) | (1 << 32));
        set64(c, CFG_CTX_MASK, rand64(r) | (1 << 40));
        set64(c, CFG_MAKE_ID, rand64(r) | (1 << 33));
        set64(c, CFG_POST, rand64(r));
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = rand64(r);
    }

    // Branches: DJ speech off (one call); on with rejected event context (two calls); accepted
    // (GetLanguageMask, GetSpeechContextMask, SPCH_MakeId, post hook). Masks carry high words.
    #[test]
    fn ssx_audio_system_dj_say212e_boundary() {
        run_calls(
            a_ssx_audio_system_dj_say212e,
            0x002a_2cf0,
            180,
            &|c, r, seed| dj_fixture(c, r, seed, 0x212e),
        );
    }

    #[test]
    fn ssx_audio_system_dj_say212f_boundary() {
        run_calls(
            a_ssx_audio_system_dj_say212f,
            0x002a_2da0,
            180,
            &|c, r, seed| dj_fixture(c, r, seed, 0x212f),
        );
    }

    // Branches: linear (DJSay20E5, CancelPendingInstance, pending word write, selected-song SED
    // call and write). The SED answer has high bits set to check the low-word store.
    #[test]
    fn ssx_audio_system_play_dj_song_intro_boundary() {
        run_calls(
            a_ssx_audio_system_play_dj_song_intro,
            0x002a_3170,
            80,
            &|c, r, _seed| {
                put32(c, SYS + SYS_DJ_INTRO_PENDING, r.next_u32());
                put32(c, SYS + SYS_DJ_INTRO_SED, r.next_u32());
                set64(c, CFG_DJ_SAY, rand64(r));
                set64(c, CFG_CANCEL, rand64(r));
                set64(c, CFG_SED, rand64(r) | (1 << 32));
                c.g[A0][0] = sx(SYS);
            },
        );
    }

    fn pa_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), POST_HOOK);
        put32(c, RACE_MAN + RACE_MAN_RIDER, r.next_u32());
        set64(c, CFG_RACE_PTR, RACE_MAN as u64);
        set64(c, CFG_PA_ON, pick_bool64(r, seed, 6, 0));
        set64(c, CFG_SET_CTX, pick_bool64(r, seed, 6, 1));
        set64(c, CFG_LANG, rand64(r) | (1 << 32));
        set64(c, CFG_VOICE, rand64(r) | (1 << 36));
        set64(c, CFG_MAKE_ID, rand64(r) | (1 << 34));
        set64(c, CFG_POST, rand64(r));
        c.g[A0][0] = sx(SYS);
    }

    // Branches: PA speech off (one call); on with rejected context (two calls); accepted, with
    // the race-man rider word loaded and passed to GetRiderVoiceMask, then MakeId and post hook.
    #[test]
    fn ssx_audio_system_pa_say_20c1_boundary() {
        run_calls(
            a_ssx_audio_system_pa_say_20c1,
            0x002a_32b0,
            180,
            &|c, r, seed| pa_fixture(c, r, seed),
        );
    }

    #[test]
    fn ssx_audio_system_pa_say_20c2_boundary() {
        run_calls(
            a_ssx_audio_system_pa_say_20c2,
            0x002a_3358,
            180,
            &|c, r, seed| pa_fixture(c, r, seed),
        );
    }

    fn pa20c5_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), POST_HOOK);
        put32(c, SYS + SYS_STREAM, PTR_STORE);
        put32(c, PTR_STORE, MON_BASE);
        put32(c, OBJ + RIDER_SPEECH_OBJ, VTBL);
        let deltas: [u16; 5] = [0, 4, 0x20, 0xfffc, 0x8000];
        put32(c, VTBL + VT_DELTA, 0); // clear the slot before writing the halfword
        c.bus
            .write16(VTBL + VT_DELTA, deltas[(seed as usize) % deltas.len()]);
        put32(c, VTBL + VT_FN, VIRTUAL_TARGET);
        put64(c, TIMER_CONST_SAY, rand64(r) | (1 << 32));
        match seed % 12 {
            0 | 1 => set64(c, CFG_PA_ON, 0),
            2 => {
                set64(c, CFG_PA_ON, 1);
                set64(c, CFG_REPLAY, 0x1_0000_0000);
            }
            3 => {
                set64(c, CFG_PA_ON, 1);
                set64(c, CFG_REPLAY, 0);
                set64(c, CFG_RIDER_CHECK, 0x1_0000_0000);
            }
            4 | 5 => {
                set64(c, CFG_PA_ON, 1);
                set64(c, CFG_REPLAY, 0);
                set64(c, CFG_RIDER_CHECK, 0);
                set64(c, CFG_RACE45, 1 + ((seed as u64 % 3) << 32));
            }
            6 => {
                set64(c, CFG_PA_ON, 1);
                set64(c, CFG_REPLAY, 0);
                set64(c, CFG_RIDER_CHECK, 0);
                set64(c, CFG_RACE45, 0);
                set64(c, CFG_SET_CTX, 0);
            }
            _ => {
                set64(c, CFG_PA_ON, 0x1_0000_0000);
                set64(c, CFG_REPLAY, 0);
                set64(c, CFG_RIDER_CHECK, 0);
                set64(c, CFG_RACE45, 0);
                set64(c, CFG_SET_CTX, 1 + ((seed as u64 % 5) << 33));
            }
        }
        set64(c, CFG_LANG, rand64(r) | (1 << 32));
        set64(c, CFG_VOICE, rand64(r) | (1 << 33));
        set64(c, CFG_FINISH, rand64(r) | (1 << 34));
        set64(c, CFG_MAKE_ID, rand64(r) | (1 << 35));
        set64(c, CFG_VIRTUAL, rand64(r) | (1 << 37));
        set64(c, CFG_ADD_TIMER, rand64(r));
        set64(c, CFG_POST, rand64(r));
        // Whole-register inputs: high halves are preserved through pass-through calls.
        let high = if seed % 3 == 0 { 0x1_0000_0000u64 } else { 0 };
        c.g[A0][0] = (SYS as u64) | high;
        c.g[A1][0] = (OBJ as u64) | (if seed % 4 == 0 { 0x2_0000_0000u64 } else { 0 });
        adopt_stream_vbases(c, seed);
    }

    // Branches: PA speech off; replay playing; rider check; race types 4/5 (vtable delta
    // sign-extended, virtual call, rodata timer constant, BankMonitor_AddTimer with 5th argument
    // T0 = the 64-bit virtual result); race type not 4/5 with rejected context; accepted finish
    // line with language/rider-voice/finish masks, MakeId and the post hook (argc 3, T0 mask).
    #[test]
    fn ssx_audio_system_pa_say20c5_boundary() {
        run_calls(
            a_ssx_audio_system_pa_say20c5,
            0x002a_3708,
            240,
            &|c, r, seed| pa20c5_fixture(c, r, seed),
        );
    }

    fn arcade_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), POST_HOOK);
        let nonneg: [u32; 6] = [
            0,
            0x8000_0000,
            0x3f80_0000,
            0x0000_0001,
            0x8000_0001,
            0x7f80_0000,
        ];
        let negative: [u32; 5] = [
            0xbf80_0000,
            0xff7f_ffff,
            0xff80_0000,
            0xbf00_0001,
            0xbf80_0000 | (r.next_u32() & 0x007f_ffff),
        ];
        let case = seed % 12;
        let (on, obj_full, float_bits, find_result, replay, set_ctx) = match case {
            0 => (0u64, OBJ as u64, nonneg[0], 0u64, 0u64, 0u64),
            1 => (1, 0, nonneg[1], 0, 0, 1),
            2 => (
                1,
                OBJ as u64,
                nonneg[(seed as usize / 12) % nonneg.len()],
                0,
                0,
                1,
            ),
            3 => (
                1,
                OBJ as u64,
                negative[seed as usize % negative.len()],
                0x1_0000_0000u64 | 0x12345,
                0,
                1,
            ),
            4 => (
                1,
                OBJ as u64,
                negative[(seed as usize + 1) % negative.len()],
                OBJ as u64,
                0x1_0000_0000,
                0,
            ),
            5 => (
                1,
                OBJ as u64,
                negative[(seed as usize + 2) % negative.len()],
                OBJ as u64,
                0,
                0,
            ),
            _ => {
                let full = if case == 7 {
                    0x1_0000_0000u64 | OBJ as u64
                } else {
                    OBJ as u64
                };
                (
                    if case == 6 { 0x1_0000_0000 } else { 1 },
                    full,
                    negative[(seed as usize + case as usize) % negative.len()],
                    full,
                    0,
                    if case == 9 { 0x1_0000_0000 } else { 1 },
                )
            }
        };
        set64(c, CFG_ARCADE_ON, on);
        set64(c, CFG_FIND_RIDER, find_result);
        set64(c, CFG_REPLAY, replay);
        set64(c, CFG_SET_CTX, set_ctx);
        set64(c, CFG_MAKE_ID, rand64(r) | (1 << 35));
        set64(c, CFG_POST, rand64(r));
        let obj_low = obj_full as u32;
        if obj_low != 0 {
            put32(c, obj_low + ARCADE_FALL_FIELD, float_bits);
        }
        let arg = rand64(r) | (1 << 39);
        c.g[A0][0] = (SYS as u64) | (if case == 8 { 0x1_0000_0000u64 } else { 0 });
        c.g[A1][0] = obj_full;
        c.g[A2][0] = arg;
    }

    // Branches: arcade speech off; null object; loaded threshold >= 0 (positive, zero, -0,
    // denormals, infinities, random edge patterns); threshold < 0 with FindRider mismatch; bound
    // rider with replay playing; accepted context (post hook with argc 1); rejected context.
    // The float cases include values whose sign-magnitude comparison differs from plain f32.
    #[test]
    fn ssx_audio_system_arcade_say20a7_boundary() {
        run_calls(
            a_ssx_audio_system_arcade_say20a7,
            0x002a_3b18,
            240,
            &|c, r, seed| arcade_fixture(c, r, seed),
        );
    }

    // --- Track / race-type queries. -------------------------------------------------------------

    wrap_result!(new_group5, a_ssx_audio_system_is_track_id_group5);

    // Branches: signed-extended id - 0x11 below 0 (negative), 0..4 (all true), 5+, and ids whose
    // low word wraps (high word is ignored by the old body).
    #[test]
    fn ssx_audio_system_is_track_id_group5_boundary() {
        run_leaf(new_group5, 80, &|c, r, seed| {
            c.pc = 0x002a_3fd8;
            let id = match seed % 10 {
                0 => 0,
                1 => 0x10,
                2 => 0x11,
                3 => 0x12,
                4 => 0x14,
                5 => 0x15,
                6 => 0x16,
                7 => 0xffff_ffff,
                8 => (r.next_u32() << 16) | 0x13,
                _ => r.next_u32(),
            };
            c.g[A1][0] = (r.next_u32() as u64) << 32 | id as u64;
        });
    }

    fn fixture_be_only(c: &mut Cpu, r: &mut Rng, byte_addr: u32, byte: u8) {
        set64(
            c,
            CFG_BE,
            DATA as u64 + 0x31000 + (r.next_u32() & 0x3f0) as u64,
        );
        set64(
            c,
            CFG_IFACE,
            DATA as u64 + 0x31400 + (r.next_u32() & 0x3f0) as u64,
        );
        c.bus.write8(byte_addr, byte);
    }

    wrap_result!(new_event_mode4, a_ssx_audio_system_is_event_mode4);

    // Branches: event-mode byte 4 (true) and every other sampled value (false), including
    // high-bit bytes; both BE calls still run.
    #[test]
    fn ssx_audio_system_is_event_mode4_boundary() {
        let bytes: [u8; 11] = [0, 1, 2, 3, 4, 5, 6, 0x7f, 0x80, 0xff, 0x14];
        run_calls(new_event_mode4, 0x002a_4040, 80, &|c, r, seed| {
            let b = bytes[seed as usize % bytes.len()];
            fixture_be_only(c, r, GLOBAL_EVENT_MODE, b);
        });
    }

    fn track_group_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, group: u32) {
        let bytes: [u8; 16] = [0, 1, 2, 3, 4, 5, 6, 7, 0x17, 0x80, 0xff, 0, 1, 2, 3, 5];
        let b = bytes[(seed as usize + group as usize * 3) % bytes.len()];
        fixture_be_only(c, r, GLOBAL_EVENT_MODE, b);
        put32(c, TRACK_INFO, r.next_u32());
        set64(c, CFG_TRACK_PTR, TRACK_INFO as u64);
        set64(
            c,
            CFG_GROUP_MATCH,
            match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x1_0000_0000,
                3 => 0x8000_0000_0000_0000,
                _ => rand64(r),
            },
        );
        let high = if seed % 3 == 0 { 0x1_0000_0000u64 } else { 0 };
        c.g[A0][0] = (SYS as u64) | high;
    }

    // Branches (per group): track-id match true (full 64-bit answer, including high-word-only
    // nonzero); match false with event-mode byte equal to the group flag (0/5 for group 0, 1/6 for
    // group 1, 2 for group 2, 3 for group 3) and every other sampled byte.
    wrap_result!(new_group0_event, a_ssx_audio_system_is_track_group0_event);
    #[test]
    fn ssx_audio_system_is_track_group0_event_boundary() {
        run_calls(new_group0_event, 0x002a_4078, 120, &|c, r, seed| {
            track_group_fixture(c, r, seed, 0)
        });
    }

    wrap_result!(new_group1_event, a_ssx_audio_system_is_track_group1_event);
    #[test]
    fn ssx_audio_system_is_track_group1_event_boundary() {
        run_calls(new_group1_event, 0x002a_40e8, 120, &|c, r, seed| {
            track_group_fixture(c, r, seed, 1)
        });
    }

    wrap_result!(new_group2_event, a_ssx_audio_system_is_track_group2_event);
    #[test]
    fn ssx_audio_system_is_track_group2_event_boundary() {
        run_calls(new_group2_event, 0x002a_4168, 120, &|c, r, seed| {
            track_group_fixture(c, r, seed, 2)
        });
    }

    wrap_result!(new_group3_event, a_ssx_audio_system_is_track_group3_event);
    #[test]
    fn ssx_audio_system_is_track_group3_event_boundary() {
        run_calls(new_group3_event, 0x002a_41d8, 120, &|c, r, seed| {
            track_group_fixture(c, r, seed, 3)
        });
    }

    wrap_result!(new_race45, a_ssx_audio_system_is_race_type4_or5);

    // Branches: race-type byte 4, 5 (true) and all others (false), including sign-extended
    // 0x80/0xff.
    #[test]
    fn ssx_audio_system_is_race_type4_or5_boundary() {
        let bytes: [u8; 14] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0x7f, 0x80, 0xff, 0x14];
        run_calls(new_race45, 0x002a_4248, 80, &|c, r, seed| {
            let b = bytes[seed as usize % bytes.len()];
            fixture_be_only(c, r, GLOBAL_RACE_TYPE, b);
        });
    }

    wrap_result!(new_race4, a_ssx_audio_system_is_race_type4);

    #[test]
    fn ssx_audio_system_is_race_type4_boundary() {
        let bytes: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 9, 0x7f, 0x80, 0xff, 0x14];
        run_calls(new_race4, 0x002a_4290, 80, &|c, r, seed| {
            let b = bytes[seed as usize % bytes.len()];
            fixture_be_only(c, r, GLOBAL_RACE_TYPE, b);
        });
    }

    wrap_result!(new_race68, a_ssx_audio_system_is_race_type6_to8);

    // Branches: signed race-type byte below 6, 6..8 (true), 9+ (false), and sign-extended
    // high-bit bytes (negative, false).
    #[test]
    fn ssx_audio_system_is_race_type6_to8_boundary() {
        let bytes: [u8; 15] = [0, 5, 6, 7, 8, 9, 11, 12, 0x7f, 0x80, 0xff, 5, 6, 8, 9];
        run_calls(new_race68, 0x002a_4318, 80, &|c, r, seed| {
            let b = bytes[seed as usize % bytes.len()];
            fixture_be_only(c, r, GLOBAL_RACE_TYPE, b);
        });
    }

    wrap_result!(new_race911, a_ssx_audio_system_is_race_type9_to11);

    // Branches: signed race-type byte below 9, 9..11 (true), 12+ (false), and high-bit bytes.
    #[test]
    fn ssx_audio_system_is_race_type9_to11_boundary() {
        let bytes: [u8; 15] = [
            0, 8, 9, 10, 11, 12, 13, 0x7f, 0x80, 0xff, 8, 9, 11, 12, 0x14,
        ];
        run_calls(new_race911, 0x002a_4368, 80, &|c, r, seed| {
            let b = bytes[seed as usize % bytes.len()];
            fixture_be_only(c, r, GLOBAL_RACE_TYPE, b);
        });
    }

    // --- Race-result state. ---------------------------------------------------------------------

    // Branches: leaf; zeroes the fourteen named pending-speech words and leaves neighbours alone.
    #[test]
    fn ssx_audio_system_clear_pending_speech_boundary() {
        run_leaf(
            a_ssx_audio_system_clear_pending_speech,
            40,
            &|c, r, seed| {
                c.pc = 0x002a_4550;
                fill(c, r, SYS + 0x5600, 0x200);
                let this = SYS + 4 * (seed % 16);
                c.g[A0][0] = sx(this);
            },
        );
    }

    // Branches: flag zero (no +0x580c write) and nonzero, including high-word-only 0x1_0000_0000
    // and u64::MAX; all other cells are cleared and +0x5814 becomes 0x17.
    #[test]
    fn ssx_audio_system_reset_race_result_state_boundary() {
        run_leaf(
            a_ssx_audio_system_reset_race_result_state,
            80,
            &|c, r, seed| {
                c.pc = 0x002a_4590;
                fill(c, r, SYS + 0x5700, 0x80);
                let this = SYS + 4 * (seed % 16);
                let flag = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    3 => 0x8000_0000_0000_0000,
                    4 => u64::MAX,
                    5 => 2,
                    6 => r.next_u32() as u64,
                    _ => rand64(r),
                };
                c.g[A0][0] = sx(this);
                c.g[A1][0] = flag;
            },
        );
    }

    fn record_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, GAME_GP.wrapping_add(GP_WORLD), WORLD);
        put32(c, WORLD + WORLD_MODE_MAN, STATE);
        put32(
            c,
            STATE,
            if seed % 4 == 0 || seed % 4 == 1 {
                1
            } else {
                r.next_u32() | 2
            },
        );
        put32(
            c,
            GLOBAL_RACE_SOURCE,
            if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
        );
        set64(c, CFG_RESET, rand64(r));
        set64(
            c,
            CFG_EVENT,
            match seed % 5 {
                0 => 0,
                1 => 0x1_0000_0000,
                2 => 1,
                3 => 0x8000_0000_0000_0000,
                _ => rand64(r) | 1,
            },
        );
        set64(c, CFG_STORE, rand64(r));
        set64(c, CFG_RACE_PTR, RACE_MAN as u64);
        put32(c, RACE_MAN + RACE_MAN_RIDER, RIDER);
        put32(c, RIDER + RIDER_METRIX, METRIX);
        put32(c, RIDER + RIDER_EVENT_FLAG, r.next_u32());
        put32(c, METRIX + METRIX_FRAGS, r.next_u32());
        put32(c, METRIX + METRIX_UBER_TRICKS, r.next_u32());
        let high = if seed % 3 == 0 { 0x1_0000_0000u64 } else { 0 };
        c.g[A0][0] = (SYS as u64) | high;
        crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, STATE);
        crate::difftest::adopt_stale::<ssx3_game_base::race::metrix::RiderMetrix>(c, METRIX);
    }

    // Branches: current-race line word == 1 (ResetRaceResultState call) or other (skip); track
    // group 0 event false (StoreRaceResult arg2 0) or true (full 64-bit nonzero answer, arg2 the
    // frags); arg3 the uber tricks; T0 is the event flag word XOR 1 (full 64-bit forwarded).
    #[test]
    fn ssx_audio_system_record_race_result_boundary() {
        run_calls(
            a_ssx_audio_system_record_race_result,
            0x002a_45c0,
            240,
            &|c, r, seed| record_fixture(c, r, seed),
        );
    }

    fn store_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put32(c, GAME_GP.wrapping_add(GP_WORLD), WORLD);
        put32(c, WORLD + WORLD_MODE_MAN, STATE);
        fill(c, r, SYS + 0x57f0, 0x10);
        let finished = seed % 3 == 0;
        match seed % 7 {
            0 => {
                put32(c, STATE + MODE_MAN_LAST_HEAT, 1);
                put32(c, STATE, 3);
            }
            1 => {
                put32(c, STATE + MODE_MAN_LAST_HEAT, 0);
                put32(c, STATE, 1);
                put32(c, STATE + MODE_MAN_NEXT_HEAT, 2);
            }
            2 => {
                put32(c, STATE + MODE_MAN_LAST_HEAT, 0);
                put32(c, STATE, 2);
                put32(c, STATE + MODE_MAN_NEXT_HEAT, 2);
            }
            3 => {
                put32(c, STATE + MODE_MAN_LAST_HEAT, 0);
                put32(c, STATE, 3);
                put32(c, STATE + MODE_MAN_NEXT_HEAT, 1);
            }
            4 => {
                put32(c, STATE + MODE_MAN_LAST_HEAT, 0);
                put32(c, STATE, 0xffff_ffff);
                put32(c, STATE + MODE_MAN_NEXT_HEAT, 0);
            }
            5 => {
                put32(c, STATE + MODE_MAN_LAST_HEAT, 0);
                put32(c, STATE, 0);
                put32(c, STATE + MODE_MAN_NEXT_HEAT, 0xffff_ffff);
            }
            _ => {
                put32(c, STATE + MODE_MAN_LAST_HEAT, 0);
                put32(c, STATE, r.next_u32());
                put32(c, STATE + MODE_MAN_NEXT_HEAT, r.next_u32());
            }
        }
        if finished {
            put32(c, STATE + MODE_MAN_LAST_HEAT, 1);
        }
        crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, STATE);
        set64(c, CFG_BE_LIB, DATA as u64 + 0x31000);
        set64(c, CFG_IFACE, DATA as u64 + 0x31400);
        set64(c, CFG_TRACK_PTR, TRACK_INFO as u64);
        put32(c, TRACK_INFO, r.next_u32());
        let t0 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 0x1_0000_0000,
            3 => 0x8000_0000_0000_0000,
            4 => u64::MAX,
            5 => 2,
            6 => r.next_u32() as u64,
            _ => rand64(r),
        };
        c.g[A0][0] = sx(SYS);
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = sx(r.next_u32());
        c.g[T0][0] = t0;
    }

    // Branches: finished flag nonzero (normal path); finished zero with progress < limit (early
    // tail-only path, no calls/writes before the accumulators); finished zero with progress >=
    // limit (normal path); T0 full 64-bit zero (skip +0x57fc) or nonzero (write it when the
    // progress/kind word is 3); tail accumulators read both words before updating.
    #[test]
    fn ssx_audio_system_store_race_result_boundary() {
        run_calls(
            a_ssx_audio_system_store_race_result,
            0x002a_4660,
            240,
            &|c, r, seed| store_fixture(c, r, seed),
        );
    }

    wrap_result!(new_has_track, a_ssx_audio_system_has_track_changed);

    // Branches: current track equal to saved (false, including 0x17); different saved 0x17
    // (false); different saved other (true), with sign-extended track words and both BE calls.
    #[test]
    fn ssx_audio_system_has_track_changed_boundary() {
        run_calls(new_has_track, 0x002a_4718, 120, &|c, r, seed| {
            set64(
                c,
                CFG_BE,
                DATA as u64 + 0x31000 + (r.next_u32() & 0x3f0) as u64,
            );
            set64(
                c,
                CFG_IFACE,
                DATA as u64 + 0x31400 + (r.next_u32() & 0x3f0) as u64,
            );
            set64(c, CFG_TRACK_PTR, TRACK_INFO as u64);
            let (saved, track) = match seed % 6 {
                0 => (0x17, 0x17),
                1 => (0x17, 5),
                2 => (5, 6),
                3 => (5, 5),
                4 => (0xffff_ffffu32, 0xffff_ffffu32),
                _ => (r.next_u32(), r.next_u32()),
            };
            put32(c, SYS + RR_POSITION, saved);
            put32(c, TRACK_INFO, track);
            c.g[A0][0] = sx(SYS);
        });
    }

    // Branches: linear; writes +0x5818 = 1 before reading the timer constant and the stream
    // object, computes the monitor (`lw(lw(self+0x118))+0x1d8`) and calls BankMonitor_AddTimer
    // with the full 64-bit timer constant and zero t0..t3.
    #[test]
    fn ssx_audio_system_start_section_speech_timer_boundary() {
        run_calls(
            a_ssx_audio_system_start_section_speech_timer,
            0x002a_49e8,
            80,
            &|c, r, seed| {
                put32(c, SYS + SYS_SECTION_SPEECH_ACTIVE, r.next_u32());
                put32(c, SYS + SYS_STREAM, PTR_STORE);
                put32(c, PTR_STORE, MON_BASE);
                put64(c, TIMER_CONST_SECTION, rand64(r) | (1 << 32));
                set64(c, CFG_ADD_TIMER, rand64(r));
                c.g[A0][0] = sx(SYS);
                adopt_stream_vbases(c, seed);
            },
        );
    }

    // Branches: song tag equal to 0x191 (StopInstance call) and all others, including a
    // high-word-only 0x1_0000_0191 (full 64-bit compare).
    #[test]
    fn ssx_audio_system_stop_speech_on_reset_boundary() {
        run_calls(
            a_ssx_audio_system_stop_speech_on_reset,
            0x002a_4b68,
            120,
            &|c, r, seed| {
                set64(
                    c,
                    CFG_TAG,
                    match seed % 7 {
                        0 => 0x191,
                        1 => 0,
                        2 => 0x1_0000_0191,
                        3 => 0x192,
                        4 => 0xffff_ffff_ffff_ffff,
                        5 => 0x8000_0000_0000_0191,
                        _ => rand64(r),
                    },
                );
                set64(c, CFG_STOP, rand64(r));
                c.g[A0][0] = sx(SYS);
            },
        );
    }

    // --- Crowd audio sample lists. --------------------------------------------------------------

    // Branches: leaf; writes zero at +0 and then +0x14 down to +0x04.
    #[test]
    fn crowd_audio_init_sample_list_boundary() {
        run_leaf(a_crowd_audio_init_sample_list, 40, &|c, r, seed| {
            c.pc = 0x002a_4ba8;
            fill(c, r, SYS + 0x5800, 0x20);
            let this = SYS + 0x5800 + 4 * (seed % 16);
            c.g[A0][0] = sx(this);
        });
    }

    // Branches: flags bit 0 clear (only FreeSampleList) and set (then Builtin_Delete), with the
    // full 64-bit flags value (high words, all ones, random).
    #[test]
    fn crowd_audio_delete_sample_list_boundary() {
        run_calls(
            a_crowd_audio_delete_sample_list,
            0x002a_4be0,
            120,
            &|c, r, seed| {
                set64(c, CFG_FREE_LIST, rand64(r));
                set64(c, CFG_DELETE, rand64(r));
                let flags = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x1_0000_0000,
                    5 => 0x1_0000_0001,
                    6 => u64::MAX,
                    _ => rand64(r),
                };
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = flags;
            },
        );
    }

    wrap_result!(new_pick_sample, a_crowd_audio_pick_random_sample);

    // Branches: empty list (no call, 0 result); nonempty lists of 1..5 samples with Rand_NextMain
    // results covering 0, all-ones, high-wide and random; the sample words include sign-bit
    // values to check full 64-bit sign-extended return.
    #[test]
    fn crowd_audio_pick_random_sample_boundary() {
        run_calls(new_pick_sample, 0x002a_4ca0, 160, &|c, r, seed| {
            let list = OBJ;
            let count = if seed % 5 == 0 { 0 } else { 1 + (seed % 5) };
            put32(c, list, count);
            for i in 0..5u32 {
                let w = match (seed as usize + i as usize) % 5 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0xffff_ffff,
                    3 => 0x1234_5678,
                    _ => r.next_u32(),
                };
                put32(c, list + 4 + 4 * i, w);
            }
            put64(
                c,
                CFG + CFG_RAND,
                match seed % 6 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x1_0000_0000,
                    3 => 0x8000_0000_0000_0000,
                    4 => r.next_u32() as u64,
                    _ => rand64(r),
                },
            );
            c.g[A0][0] = sx(list);
        });
    }
}
