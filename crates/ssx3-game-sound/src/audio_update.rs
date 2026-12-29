//! The sound system's per-frame update and the small queries around it: which rider the sound
//! follows, the channel gain slots, the replay test, the mix preset a painted area selects, the
//! music fade-in, the boost sound's release, the countdown beeps and the speech stream update.
//!
//! The sound system, the riders, the race manager and the speech system stay in guest memory at
//! the game's own layout, because the rest of the sound code reads them there; they are reached
//! through the named offsets below. Every callee is called by address.
//!
//! Tick rate: the length of the music fade-in is a number of 60 Hz frames, converted to ticks at
//! the configured rate. The countdown beeps read their 1/60 s factors from the game's own
//! constants. Nothing else here depends on the rate.
//!
//! Left out on purpose: cycle charges, the stack frames and their saved registers (no callee
//! reads the caller's frame), event delivery inside the rider search loops, and the scratch
//! registers other than the result.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest_call::call_words;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, read_audio, with_audio};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::replay::{is_playback, replay_state};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::world_painter::{WpMix, read_kind};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. ---------------------------------------------------------

const FIND_RIDER: u32 = 0x0028_5d98;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const UPDATE_FADE: u32 = 0x0028_7c48;
const SET_FADE_MODE: u32 = 0x0028_7f00;
const SET_MIX_PRESET: u32 = 0x0028_83b0;
const UPDATE_MIX_RAMP: u32 = 0x0028_87f8;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const UPDATE_SPEECH_DUCKING: u32 = 0x0028_9688;
const RESUME_GAME_AUDIO: u32 = 0x0028_9bb8;
const GET_RIDER_RATING_TIER: u32 = 0x0028_9c18;
const GET_INSTANCE: u32 = 0x0028_b180;
const IS_IN_GAME: u32 = 0x0028_b1b0;
const GET_APP: u32 = 0x0028_b1c0;
const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const GET_RACE_MAN: u32 = 0x0028_b1d8;
const UPDATE_MUSIC_INTENSITY: u32 = 0x0028_c8c8;
const UPDATE_PEAK_MUSIC: u32 = 0x0028_e100;
const UPDATE_MUSIC_FADE_IN: u32 = 0x0028_f000;
const RESTART_HANDLE_SOUND: u32 = 0x0029_1438;
const UPDATE_AIRBORNE_RIDERS: u32 = 0x0029_47b0;
const CLEAR_RIDER_AIR_FLAGS: u32 = 0x0029_48a0;
const UPDATE_TRACKED_SOUNDS: u32 = 0x0029_5208;
const UPDATE_OBJECT_LOOPS: u32 = 0x0029_7fa0;
const UPDATE_BOOST_METER_SOUNDS: u32 = 0x0029_ab40;
const UPDATE_UBER_SPEECH: u32 = 0x0029_b738;
const UPDATE_COUNTDOWN_BEEPS: u32 = 0x0029_cca8;
const UPDATE_RACE_LOOP_SFX: u32 = 0x0029_d290;
const UPDATE_LOOP_SFX: u32 = 0x0029_d610;
const STREAM_ARRAY_IS_PLAYING: u32 = 0x002a_b028;
const UPDATE_BANKS_AND_STREAMS: u32 = 0x002a_b958;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const SPEECH_IS_STREAM_READY: u32 = 0x002b_0290;
const MUSIC_PLAYER_PATH_CMD_A: u32 = 0x002b_3c28;
const MUSIC_GET_SONG_TAG: u32 = 0x002b_49e0;
const POLL_FLASH_SOUND: u32 = 0x0039_0ef8;
const SPCH_DEQUEUE_CHANNEL: u32 = 0x003d_7ec8;
const SPCH_SERVICE_CHANNEL: u32 = 0x003d_8040;
const FIXUNSSFSI: u32 = 0x0041_39f8;

// --- Guest state. -------------------------------------------------------------------------------

/// `SSXAudioSystem`: the music player, whose first word is `cMusicSys::_vb$10cStreamSys` (the
/// stream system, whose own first word is `cStreamSys::_vb$12cBankManager`, the sound manager);
/// the boost sound's handle and its number of users.
const SYS_AUDIO: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const SYS_BOOST_HANDLE: u32 = 0x59e0;
#[cfg(test)]
const SYS_BOOST_USERS: u32 = 0x59e4;
/// Set while the game's sounds are paused.
#[cfg(test)]
const SYS_AUDIO_PAUSED: u32 = 0x5fb4;
/// The second the last countdown beep check saw.
#[cfg(test)]
const SYS_COUNTDOWN_SECOND: u32 = 0x607c;
/// The music fade: its state and the ticks it has run.
#[cfg(test)]
const SYS_MUSIC_FADE_STATE: u32 = 0x6288;
#[cfg(test)]
const SYS_MUSIC_FADE_TICKS: u32 = 0x628c;
const MUSIC_FADING_IN: u64 = 2;
/// Channel gains: 16 bytes for each group, and one word for each of the ten channels of group 4.
const SYS_GROUP_GAINS: u32 = 0x62c8;
const SYS_INDEXED_GAINS: u32 = 0x636c;
const INDEXED_GAIN_GROUP: u64 = 4;
const INDEXED_GAIN_COUNT: i64 = 10;
/// The stream the rest of the mix is ducked for (3: none), and whether it was heard playing.
#[cfg(test)]
const SYS_DUCK_STREAM: u32 = 0x63d4;
#[cfg(test)]
const SYS_DUCK_STREAM_STARTED: u32 = 0x63e0;
const NO_DUCK_STREAM: u64 = 3;
/// What the sound system is updating for (6: the race).
#[cfg(test)]
const SYS_UPDATE_STATE: u32 = 0x6474;
const UPDATE_STATE_RACE: u64 = 6;

/// The bank monitor inside the sound manager.
const BANK_MONITOR: u32 = 0x1d8;

/// `gp`-relative globals: the application pointer, the pause flags (bit 1 keeps the game's sounds
/// paused), the speech system pointer and the two 1/60 s factors of the countdown.
const GP_APP: u32 = 0x848;
const GP_PAUSE_FLAGS: u32 = 0x6a0;
const PAUSE_HOLDS_AUDIO: u64 = 2;
const GP_SPEECH_SYSTEM: u32 = 0x6c4;
const GP_RACE_TIME_STEP: u32 = 0x459c;
const GP_TIME_LIMIT_STEP: u32 = 0x4598;

/// The application: its game module and its game mode manager.
const APP_GAME_MODULE: u32 = 0x84;
const APP_GAME_MODE_MAN: u32 = 0xc0;
/// The game module: the race manager, the replay and the module's state (4: riders in the air are
/// updated).
#[cfg(test)]
const MODULE_RACE_MAN: u32 = 0xc;
#[cfg(test)]
const MODULE_REPLAY: u32 = 0x28;
#[cfg(test)]
const MODULE_STATE: u32 = 0x214;
const MODULE_STATE_AIR_UPDATES: u64 = 4;
/// `cGameModeMan` (typed: `GameModeMan`), for the fixtures: `uiTimeLimit` in ticks and
/// `bIsTimedEvent`.
#[cfg(test)]
const MODE_TIME_LIMIT: u32 = 0x78;
#[cfg(test)]
const MODE_TIME_LIMIT_ON: u32 = 0x88;
/// The game's option flags; bit 9 silences the countdown.
const OPTION_FLAGS: u32 = 0x0053_08d0;
const OPTION_NO_COUNTDOWN_BIT: u32 = 9;

/// The race manager: the ticks raced, the rider pointers, the view a replay is watched through,
/// and the numbers of riders and players.
#[cfg(test)]
const RACE_TICKS: u32 = 0xc;
#[cfg(test)]
const RACE_RIDERS: u32 = 0x28;
#[cfg(test)]
const RACE_REPLAY_VIEW: u32 = 0x40;
#[cfg(test)]
const RACE_RIDER_COUNT: u32 = 0x78;
#[cfg(test)]
const RACE_PLAYER_COUNT: u32 = 0x7c;
const VIEW_RIDER: u32 = 0x18;

/// A rider: its place in the race, its id and the two flags of a player on this machine.
/// `FindRider` selectors: the leading and the first player on this machine.
const LEADING_PLAYER: u64 = -1i64 as u64;
const FIRST_PLAYER: u64 = -2i64 as u64;
/// The ranking a player has to be below to lead.
const WORST_RANKING: i64 = 30_000;

/// A paint value (`tWPInGameData_Mix`): the vtable slot of the method that points at its mix
/// preset.
#[cfg(test)]
const PAINT_SLOT_VALUE: u32 = 0x18;
/// The address of the mix preset in a paint value (what that method answers).
const PAINT_PRESET: u32 = 0x8;
/// The speech system: its vtable and the method called before a channel's next sentence.
const SPEECH_VTABLE: u32 = 0x1bc;
const SPEECH_SLOT_BEFORE_NEXT: u32 = 0x20;
/// `SpeechInstance`: set once its stream was asked to play.
const SPEECH_STARTED: u32 = 0x900;

/// The highest value of the music's PATH control, as an integer and as a float.
const PATH_CONTROL_MAX: u64 = 0x7f;
const PATH_CONTROL_MAX_F: FpuF32 = FpuF32(0x42fe_0000);
/// The length of the music's build-up in 60 Hz frames by the rider's rating tier (0, 1, 2).
const FADE_FRAMES: [u32; 3] = [800, 1000, 1200];

/// The fade that ends a duck: half a gain now, full gain next.
const DUCK_END_SCALE: FpuF32 = FpuF32(0x3f00_0000);
const DUCK_END_NEXT_SCALE: FpuF32 = FpuF32(0x3f80_0000);

/// The countdown beep: a timer of 450 ms on this method (one 64-bit pointer to member) with the
/// gain of channel group 9.
const BEEP_PERIOD_MS: u64 = 0x1c2;
const BEEP_METHOD: u32 = 0x004a_3678;
const BEEP_GAIN_GROUP: u64 = 9;
const BEEP_SOUND: u64 = 0x4e;
const BEEP_VOLUME: u64 = 0x7f;
const COUNTDOWN_WRAP_SECONDS: i32 = 3600;

// --- Helpers. -----------------------------------------------------------------------------------

/// The method at `slot` of the vtable `vt` (`{ short delta; short; fn }`): the adjusted object
/// pointer and the function.
fn method(c: &mut Cpu, vt: u32, slot: u32, object: u32) -> (u64, u32) {
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = c.lw(vt.wrapping_add(slot + 4)) as u32;
    (sx(object.wrapping_add(delta)), func)
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Whether `rider` is a player on this machine.
fn is_local_player(c: &mut Cpu, rider: u32) -> bool {
    read_rider(c, rider, |r| r.is_human != 0 && r.is_local != 0)
}

/// The race manager's rider `index` (the race manager is asked for each time).
fn race_rider(c: &mut Cpu, index: u32) -> R<u64> {
    let race = call_words(c, GET_RACE_MAN, &[])? as u32;
    if index >= 6 {
        c.fatal(
            FIND_RIDER,
            "SSXAudioSystem rider table index past the AI's six riders",
        );
        return Err(Unwound);
    }
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[index as usize]);
    Ok(sx(rider))
}

/// Whether `index` is below the race manager's player count (`players`) or rider count.
fn below_race_count(c: &mut Cpu, index: u32, players: bool) -> R<bool> {
    let race = call_words(c, GET_RACE_MAN, &[])? as u32;
    let count = c.read_object::<Ai, _>(race, |a| {
        if players {
            a.players_allocated
        } else {
            a.riders_allocated
        }
    });
    Ok((index as i32) < count)
}

// --- The per-frame update. ----------------------------------------------------------------------

/// `void SSXAudioSystem_Update(SSXAudioSystem* self, float dt)` (0x285bf8): one frame of the
/// sound system.
///
/// A pending screen-flash sound is restarted first, then the banks and streams move on by `dt`.
/// While the mix is ducked for a stream, the update remembers that the stream was heard playing,
/// and once it has stopped again it ends the duck. Fades and mix ramps follow. With a game loaded
/// the music intensity is updated, and in the race state the music fade-in (not while the game's
/// sounds are paused), the tracked sounds, the riders in the air (their flags are cleared in any
/// module state but 4), object loops, peak music, race loops, boost meter, uber speech, countdown
/// beeps and loop effects; sounds paused by the game are resumed when the pause flags allow it.
/// Speech ducking is always last.
///
/// `self` is handed on as a whole register. Returns what the last call leaves in `v0`.
pub fn ssx_audio_system_update(c: &mut Cpu, this: u64, dt: FpuF32) -> R<u64> {
    let sys = this as u32;
    c.f[12] = dt.0;
    let flash = call_words(c, POLL_FLASH_SOUND, &[])?;
    c.f[12] = dt.0;
    if flash != 0 {
        let instance = call_words(c, GET_INSTANCE, &[])?;
        c.f[12] = 0;
        call_words(c, RESTART_HANDLE_SOUND, &[instance])?;
        c.f[12] = dt.0;
    }
    call_words(c, UPDATE_BANKS_AND_STREAMS, &[this])?;
    update_duck_stream(c, this)?;
    call_words(c, UPDATE_FADE, &[this])?;
    call_words(c, UPDATE_MIX_RAMP, &[this])?;
    let app = call_words(c, GET_APP, &[])? as u32;
    if c.lw(app.wrapping_add(APP_GAME_MODULE)) != 0 {
        call_words(c, UPDATE_MUSIC_INTENSITY, &[this])?;
        // The speech ducking may leave `v0` alone, so from here on it holds what the game has
        // in it before that call: this constant, or what the race part ends with.
        c.g[V0][0] = UPDATE_STATE_RACE;
        if sx(read_audio(c, sys, |a| a.audio_update_state) as u32) == UPDATE_STATE_RACE {
            update_race(c, this)?;
        }
    }
    call_words(c, UPDATE_SPEECH_DUCKING, &[this])
}

/// The part of [`ssx_audio_system_update`] that watches the stream the mix is ducked for.
fn update_duck_stream(c: &mut Cpu, this: u64) -> R<()> {
    let sys = this as u32;
    let (stream, started) = read_audio(c, sys, |a| {
        (sx(a.duck_stream as u32), a.ducked_stream_has_started != 0)
    });
    if stream == NO_DUCK_STREAM {
        return Ok(());
    }
    let streams = sx(vbase(c, sys.wrapping_add(SYS_AUDIO)));
    let playing = call_words(c, STREAM_ARRAY_IS_PLAYING, &[streams, stream])? != 0;
    if !started && playing {
        with_audio(c, sys, |a| a.ducked_stream_has_started = 1);
    } else if started && !playing {
        c.f[12] = DUCK_END_SCALE.0;
        c.f[13] = DUCK_END_NEXT_SCALE.0;
        call_words(c, SET_FADE_MODE, &[this, NO_DUCK_STREAM])?;
    }
    Ok(())
}

/// The race part of [`ssx_audio_system_update`].
fn update_race(c: &mut Cpu, this: u64) -> R<()> {
    let sys = this as u32;
    if read_audio(c, sys, |a| a.audio_paused) == 0 {
        call_words(c, UPDATE_MUSIC_FADE_IN, &[this])?;
    }
    call_words(c, UPDATE_TRACKED_SOUNDS, &[this])?;
    let module = call_words(c, GET_GAME_MODULE, &[])? as u32;
    let state = c.read_object::<GameModule, _>(module, |g| g.current_state_id);
    let riders = if sx(state as u32) == MODULE_STATE_AIR_UPDATES {
        UPDATE_AIRBORNE_RIDERS
    } else {
        CLEAR_RIDER_AIR_FLAGS
    };
    for update in [
        riders,
        UPDATE_OBJECT_LOOPS,
        UPDATE_PEAK_MUSIC,
        UPDATE_RACE_LOOP_SFX,
        UPDATE_BOOST_METER_SOUNDS,
        UPDATE_UBER_SPEECH,
        UPDATE_COUNTDOWN_BEEPS,
        UPDATE_LOOP_SFX,
    ] {
        call_words(c, update, &[this])?;
    }
    let paused = read_audio(c, sys, |a| a.audio_paused) != 0;
    let flags = c.lw(gp(c).wrapping_sub(GP_PAUSE_FLAGS));
    c.g[V0][0] = flags;
    if paused {
        let held = flags & PAUSE_HOLDS_AUDIO;
        c.g[V0][0] = held;
        if held == 0 {
            call_words(c, RESUME_GAME_AUDIO, &[this])?;
        }
    }
    Ok(())
}

// --- Queries. -----------------------------------------------------------------------------------

/// `Rider* SSXAudioSystem_FindRider(SSXAudioSystem* self, int which)` (0x285d98): the rider the
/// sound follows. `self` is not read.
///
/// While a replay plays it is the rider of the replay's view, or null without a view. Otherwise
/// `which` selects, compared as a whole 64-bit register: -1 the player on this machine with the
/// lowest ranking below 30000 (the first one on a tie), -2 the first player on this machine, any
/// other value the rider with that id. When nobody fits it is rider 0. The race manager is asked
/// for again at every step.
pub fn ssx_audio_system_find_rider(c: &mut Cpu, which: u64) -> R<u64> {
    if call_words(c, IS_REPLAY_PLAYING, &[])? != 0 {
        let race = call_words(c, GET_RACE_MAN, &[])? as u32;
        let view = c.read_object::<Ai, _>(race, |a| a.players[0]);
        if view == 0 {
            return Ok(0);
        }
        return Ok(c.lw(view.wrapping_add(VIEW_RIDER)));
    }
    if which == LEADING_PLAYER {
        let mut leader = 0;
        let mut best = WORST_RANKING;
        let mut i = 0;
        while below_race_count(c, i, true)? {
            let rider = race_rider(c, i)? as u32;
            if is_local_player(c, rider) {
                let ranking = read_rider(c, rider, |r| r.race_ranking) as i64;
                if ranking < best {
                    best = ranking;
                    leader = i;
                }
            }
            i += 1;
        }
        return race_rider(c, leader);
    }
    let mut i = 0;
    while below_race_count(c, i, false)? {
        let rider = race_rider(c, i)?;
        let found = if which == FIRST_PLAYER {
            is_local_player(c, rider as u32)
        } else {
            read_rider(c, rider as u32, |r| r.view_index) as i64 as u64 == which
        };
        if found {
            return Ok(rider);
        }
        i += 1;
    }
    race_rider(c, 0)
}

/// `float* SSXAudioSystem_GetChannelGainPtr(SSXAudioSystem* self, int group, int index)`
/// (0x287968): where a channel's gain is kept. Group 4 has one word for each index below 10; every
/// other group, and group 4 from index 10 up, has one 16-byte entry for the group.
///
/// `group` and `index` are tested as whole signed 64-bit registers, so a negative index counts as
/// below 10 and gives an address in front of the table.
pub fn ssx_audio_system_get_channel_gain_ptr(this: u32, group: u64, index: u64) -> u32 {
    if group == INDEXED_GAIN_GROUP && (index as i64) < INDEXED_GAIN_COUNT {
        this.wrapping_add((index as u32) << 2)
            .wrapping_add(SYS_INDEXED_GAINS)
    } else {
        this.wrapping_add((group as u32) << 4)
            .wrapping_add(SYS_GROUP_GAINS)
    }
}

/// `bool SSXAudioSystem_IsReplayPlaying(SSXAudioSystem* self)` (0x288ae0): whether a game is
/// loaded, it has a replay, and the replay's state is neither 0 nor 10 or more (signed). `self` is
/// not read. The game module is asked for twice, and the state is read through the second answer.
pub fn ssx_audio_system_is_replay_playing(c: &mut Cpu) -> R<bool> {
    if call_words(c, IS_IN_GAME, &[])? == 0 {
        return Ok(false);
    }
    let module = call_words(c, GET_GAME_MODULE, &[])? as u32;
    if c.read_object::<GameModule, _>(module, |g| g.replay) == 0 {
        return Ok(false);
    }
    let module = call_words(c, GET_GAME_MODULE, &[])? as u32;
    let replay = c.read_object::<GameModule, _>(module, |g| g.replay);
    Ok(is_playback(replay_state(c, replay)))
}

/// `GameModule* SSXAudioSystem_GetGameModule()` (0x28b1c8): the application's game module.
pub fn ssx_audio_system_get_game_module(c: &mut Cpu) -> u32 {
    let app = c.lw(gp(c).wrapping_sub(GP_APP)) as u32;
    c.lw(app.wrapping_add(APP_GAME_MODULE)) as u32
}

/// `RaceMan* SSXAudioSystem_GetRaceMan()` (0x28b1d8): the race manager of the application's game
/// module.
pub fn ssx_audio_system_get_race_man(c: &mut Cpu) -> u32 {
    let app = c.lw(gp(c).wrapping_sub(GP_APP)) as u32;
    let module = c.lw(app.wrapping_add(APP_GAME_MODULE)) as u32;
    c.read_object::<GameModule, _>(module, |g| g.ai)
}

// --- Mix and music. -----------------------------------------------------------------------------

/// `void SSXAudioSystem_ApplyMixPaint(SSXAudioSystem* self, Rider* rider, PaintValue* paint)`
/// (0x289c98): switch to the mix preset painted on the ground under `rider`, if it is the leading
/// player on this machine and there is a paint value there. The paint value is the mix query
/// data (`WpMix`); the preset is read from it, where its method (`this + 8`) pointed.
///
/// `rider` is compared, and `paint` tested against null, as whole 64-bit registers. Returns what
/// is left in `v0`: the leading player's pointer, or the preset call's result (the method's
/// answer, the address of the preset, when that call leaves `v0` alone).
pub fn ssx_audio_system_apply_mix_paint(c: &mut Cpu, this: u64, rider: u64, paint: u64) -> R<u64> {
    let leader = call_words(c, FIND_RIDER, &[this, LEADING_PLAYER])?;
    if rider != leader || paint == 0 {
        return Ok(leader);
    }
    let paint = paint as u32;
    let preset = sx(read_kind::<WpMix, _>(c, paint, |d| d.mix_preset) as u32);
    // The method answered the address of the preset in `v0`, which a callee that sets no
    // result leaves.
    c.g[V0][0] = sx(paint.wrapping_add(PAINT_PRESET));
    call_words(c, SET_MIX_PRESET, &[this, preset])
}

/// `void SSXAudioSystem_UpdateMusicFadeIn(SSXAudioSystem* self)` (0x28f000): one step of the
/// music's build-up at the start of a race.
///
/// PATH command A gives the song a control value (0..127). It is not an output volume: the song's
/// PATH map can choose its next part by it, so raising it slowly brings the fuller parts in over
/// time. Songs with tag 1, 2 or 3 get the highest value at once. For the others the ramp starts
/// from zero if it was not already running, and the value is the share of it that has passed. The
/// leading player's rating tier sets the length: 800, 1000 or 1200 frames at 60 Hz, converted to
/// ticks at the current rate. The tick count goes up by one and stops at the length; the value
/// uses the count from before the step.
///
/// Returns what the command leaves in `v0`.
pub fn ssx_audio_system_update_music_fade_in(c: &mut Cpu, this: u64) -> R<u64> {
    let sys = this as u32;
    let music = sx(sys.wrapping_add(SYS_AUDIO));
    let tag = call_words(c, MUSIC_GET_SONG_TAG, &[music])? as u32;
    if (1..=3).contains(&tag) {
        // The command may leave `v0` alone; the game has the tag test's result in it.
        c.g[V0][0] = 1;
        return call_words(c, MUSIC_PLAYER_PATH_CMD_A, &[music, PATH_CONTROL_MAX]);
    }
    with_audio(c, sys, |a| {
        if sx(a.music_ramp_state as u32) != MUSIC_FADING_IN {
            a.music_ramp_state = MUSIC_FADING_IN as i32;
            a.music_ramp_counter = 0;
        }
    });
    let leader = call_words(c, FIND_RIDER, &[this, LEADING_PLAYER])?;
    let frames = match call_words(c, GET_RIDER_RATING_TIER, &[this, leader])? {
        1 => FADE_FRAMES[1],
        2 => FADE_FRAMES[2],
        _ => FADE_FRAMES[0],
    };
    let length = tick::ticks_from_frames60(c, frames) as i32;
    let ticks = read_audio(c, sys, |a| a.music_ramp_counter);
    let share = FpuF32::from_i32(ticks).div(FpuF32::from_i32(length));
    let next = if ticks < length { ticks + 1 } else { length };
    with_audio(c, sys, |a| a.music_ramp_counter = next);
    let share = share.min(FpuF32::ONE).max(FpuF32::ZERO);
    let control = (share * PATH_CONTROL_MAX_F).to_i32();
    // As above; here it is the next count, also when the stored one stopped at the length.
    c.g[V0][0] = sx((ticks as u32).wrapping_add(1));
    call_words(c, MUSIC_PLAYER_PATH_CMD_A, &[music, sx(control as u32)])
}

// --- Boost, countdown and speech. ---------------------------------------------------------------

/// `void SSXAudioSystem_StopBoostSound(SSXAudioSystem* self, Rider* rider)` (0x2992d8): one user
/// less for the shared boost sound. Nothing happens while a replay plays or when `rider` is not a
/// player on this machine. Otherwise the number of users goes down by one, and when that leaves
/// exactly zero the sound's handle is stopped without a fade. A number below zero is set to zero.
///
/// Returns what is left in `v0`: the replay test's result, 0 for another rider, the new number of
/// users (also when negative, before it is set to zero), or the stop call's result.
pub fn ssx_audio_system_stop_boost_sound(c: &mut Cpu, sys: u32, rider: u32) -> R<u64> {
    let replay = call_words(c, IS_REPLAY_PLAYING, &[])?;
    if replay != 0 {
        return Ok(replay);
    }
    if !is_local_player(c, rider) {
        return Ok(0);
    }
    let users = with_audio(c, sys, |a| {
        a.turbo_ref = a.turbo_ref.wrapping_sub(1);
        sx(a.turbo_ref as u32)
    });
    if users as i64 > 0 {
        return Ok(users);
    }
    let mut left = users;
    if users == 0 {
        let audio = sx(vbase(c, sys.wrapping_add(SYS_AUDIO)));
        let handle = sx(read_audio(c, sys, |a| a.turbo_handle) as u32);
        let monitor = sx(vbase(c, audio as u32).wrapping_add(BANK_MONITOR));
        c.f[12] = 0;
        // The stop may leave `v0` alone; the game has the sound manager's pointer in it.
        c.g[V0][0] = audio;
        left = call_words(c, BANK_MONITOR_STOP_HANDLE, &[monitor, handle, 1])?;
    }
    with_audio(c, sys, |a| a.turbo_ref = 0);
    Ok(left)
}

/// `void SSXAudioSystem_UpdateCountdownBeeps(SSXAudioSystem* self)` (0x29cca8): beep through the
/// last seconds of a race against a time limit.
///
/// Outside replays, with a limit in force and the option flag for it clear, the seconds left are
/// the limit less the time raced, each rounded down to a second, modulo 3600. When that is above
/// zero and has changed since the last look, a beep timer of 450 ms is queued on the bank monitor
/// at 10, 8, 6 and 4 down to 1 seconds. The second is remembered in every case above zero.
///
/// Returns what is left in `v0`, which differs by the way out (the test names each).
pub fn ssx_audio_system_update_countdown_beeps(c: &mut Cpu, this: u64) -> R<u64> {
    let sys = this as u32;
    let replay = call_words(c, IS_REPLAY_PLAYING, &[])?;
    if replay != 0 {
        return Ok(replay);
    }
    let app = c.lw(gp(c).wrapping_sub(GP_APP));
    let mode = c.lw((app as u32).wrapping_add(APP_GAME_MODE_MAN)) as u32;
    if mode == 0 {
        return Ok(app);
    }
    if read_game_mode_man(c, mode, |m| m.is_timed_event) == 0 {
        return Ok(0);
    }
    if (c.lw(OPTION_FLAGS) >> OPTION_NO_COUNTDOWN_BIT) & 1 != 0 {
        return Ok(1);
    }

    let race = call_words(c, GET_RACE_MAN, &[])? as u32;
    let raced = FpuF32::from_i32(c.read_object::<Ai, _>(race, |a| a.event_timer_tick));
    let step = FpuF32(c.lw(gp(c).wrapping_sub(GP_RACE_TIME_STEP)) as u32);
    let limit = unsigned_to_float(read_game_mode_man(c, mode, |m| m.time_limit));
    let raced_seconds = (raced * step).to_i32();
    let step = FpuF32(c.lw(gp(c).wrapping_sub(GP_TIME_LIMIT_STEP)) as u32);
    c.f[12] = (limit * step).0;
    let limit_seconds = call_words(c, FIXUNSSFSI, &[])? as i32;
    let left = limit_seconds.wrapping_sub(raced_seconds);
    let second = left % COUNTDOWN_WRAP_SECONDS;
    if second <= 0 {
        return Ok(sx(left as u32));
    }

    let result = if second == read_audio(c, sys, |a| a.last_time) {
        (second < 11) as u64
    } else {
        match second {
            1..=4 | 6 | 8 | 10 => queue_beep(c, this)?,
            5 | 7 | 9 => 0,
            _ => 10,
        }
    };
    with_audio(c, sys, |a| a.last_time = second);
    Ok(result)
}

/// An unsigned word as a float, the way the compiler converts it: a value with the top bit set is
/// halved with its lowest bit kept, converted and doubled.
fn unsigned_to_float(v: u32) -> FpuF32 {
    if v as i32 >= 0 {
        FpuF32::from_i32(v as i32)
    } else {
        let half = FpuF32::from_i32(((v >> 1) | (v & 1)) as i32);
        half + half
    }
}

/// Queue the countdown's beep timer on the bank monitor.
fn queue_beep(c: &mut Cpu, this: u64) -> R<u64> {
    let audio = vbase(c, (this as u32).wrapping_add(SYS_AUDIO));
    let monitor = sx(vbase(c, audio).wrapping_add(BANK_MONITOR));
    let gain = call_words(c, GET_CHANNEL_GAIN_PTR, &[this, BEEP_GAIN_GROUP, 0])?;
    let beep = c.ld(BEEP_METHOD);
    call_words(
        c,
        BANK_MONITOR_ADD_TIMER,
        &[
            monitor,
            BEEP_PERIOD_MS,
            beep,
            gain,
            0,
            BEEP_SOUND,
            BEEP_VOLUME,
            0,
        ],
    )
}

/// `void SpeechInstance_Update(SpeechInstance* self, int channel)` (0x2afc88): keep a speech
/// channel supplied with sentences.
///
/// While the instance's stream is not ready for more, the instance is marked started. When it is
/// ready and not started, the channel is serviced and the instance marked started. When it is
/// ready and already started, the speech system's method for it is called, the channel's next
/// request is dequeued, and the mark is cleared if a sentence was built.
///
/// `self` and `channel` are handed on as whole registers. Returns what is left in `v0`: 1 when
/// the stream is not ready, else the channel call's result.
pub fn speech_instance_update(c: &mut Cpu, this: u64, channel: u64) -> R<u64> {
    let started_at = (this as u32).wrapping_add(SPEECH_STARTED);
    if call_words(c, SPEECH_IS_STREAM_READY, &[this, channel])? == 0 {
        c.sw(started_at, 1);
        return Ok(1);
    }
    if c.lw(started_at) == 0 {
        let played = call_words(c, SPCH_SERVICE_CHANNEL, &[channel])?;
        c.sw(started_at, 1);
        return Ok(played);
    }
    let speech = c.lw(gp(c).wrapping_add(GP_SPEECH_SYSTEM));
    let vt = c.lw((speech as u32).wrapping_add(SPEECH_VTABLE)) as u32;
    let (object, before_next) = method(c, vt, SPEECH_SLOT_BEFORE_NEXT, speech as u32);
    // `a1` still holds the speech system; the later argument registers stay as they are.
    c.g[A0][0] = object;
    c.g[A1][0] = speech;
    call_ptr(c, before_next, JOB_RA)?;
    let built = call_words(c, SPCH_DEQUEUE_CHANNEL, &[channel])?;
    if built != 0 {
        c.sw(started_at, 0);
    }
    Ok(built)
}

// --- Register adapters. -------------------------------------------------------------------------

/// Return `r` in `v0` to the caller at `ra`; after an unwind the registers stay as they are.
fn finish(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v0) = r {
        c.g[V0][0] = v0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_update(c, arg64(c, 0), farg(c, 0));
    finish(c, ra, r);
}

fn a_find_rider(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_find_rider(c, arg64(c, 1));
    finish(c, ra, r);
}

fn a_get_channel_gain_ptr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let gain = ssx_audio_system_get_channel_gain_ptr(arg(c, 0), arg64(c, 1), arg64(c, 2));
    finish(c, ra, Ok(sx(gain)));
}

fn a_is_replay_playing(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_is_replay_playing(c).map(u64::from);
    finish(c, ra, r);
}

fn a_apply_mix_paint(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_apply_mix_paint(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    finish(c, ra, r);
}

fn a_get_game_module(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let module = ssx_audio_system_get_game_module(c);
    finish(c, ra, Ok(sx(module)));
}

fn a_get_race_man(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let race = ssx_audio_system_get_race_man(c);
    finish(c, ra, Ok(sx(race)));
}

fn a_update_music_fade_in(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_update_music_fade_in(c, arg64(c, 0));
    finish(c, ra, r);
}

fn a_stop_boost_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_stop_boost_sound(c, arg(c, 0), arg(c, 1));
    finish(c, ra, r);
}

fn a_update_countdown_beeps(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_update_countdown_beeps(c, arg64(c, 0));
    finish(c, ra, r);
}

fn a_speech_instance_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_instance_update(c, arg64(c, 0), arg64(c, 1));
    finish(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_5bf8, a_update, "SSXAudioSystem_Update"),
    (0x0028_5d98, a_find_rider, "SSXAudioSystem_FindRider"),
    (
        0x0028_7968,
        a_get_channel_gain_ptr,
        "SSXAudioSystem_GetChannelGainPtr",
    ),
    (
        0x0028_8ae0,
        a_is_replay_playing,
        "SSXAudioSystem_IsReplayPlaying",
    ),
    (
        0x0028_9c98,
        a_apply_mix_paint,
        "SSXAudioSystem_ApplyMixPaint",
    ),
    (
        0x0028_b1c8,
        a_get_game_module,
        "SSXAudioSystem_GetGameModule",
    ),
    (0x0028_b1d8, a_get_race_man, "SSXAudioSystem_GetRaceMan"),
    (
        0x0028_f000,
        a_update_music_fade_in,
        "SSXAudioSystem_UpdateMusicFadeIn",
    ),
    (
        0x0029_92d8,
        a_stop_boost_sound,
        "SSXAudioSystem_StopBoostSound",
    ),
    (
        0x0029_cca8,
        a_update_countdown_beeps,
        "SSXAudioSystem_UpdateCountdownBeeps",
    ),
    (
        0x002a_fc88,
        a_speech_instance_update,
        "SpeechInstance_Update",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    const RIDER_RANKING: u32 = 0xec;
    const RIDER_ID: u32 = 0x870;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image};
    use crate::ssx3_ee;
    use ssx3_game_base::replay::adopt_replay;
    use std::sync::atomic::AtomicUsize;

    /// This module's gate word and magic, and its private fixture range (`DATA + 0x65_0000` ..
    /// `+ 0x66_0000`: everything the fakes, the fixtures and the bodies under test touch).
    const BASE: u32 = DATA + 0x65_0000;
    const SPAN: u32 = 0x1_0000;
    const GATE: u32 = BASE;
    const MAGIC: u32 = 0x5d10_0008;
    /// The fakes' call counter and the call index that unwinds.
    const FAKE_N: u32 = BASE + 0x4;
    const UNWIND_AT: u32 = BASE + 0x8;
    /// The two callees whose fakes leave `v0` as they find it (0: none).
    const KEEP_V0: u32 = BASE + 0xc;
    /// The rider selector of a search, for the path checks.
    const SELECTOR: u32 = BASE + 0x18;
    /// What a run left: `v0`, `pc`, `sp` and `ra`.
    const RESULT: u32 = BASE + 0x20;
    /// Stores the callees make: `{callee, address, value}`, callee 0 ends the list.
    const STORES: u32 = BASE + 0x40;
    const STORE_COUNT: u32 = 8;
    /// Answers by callee: `{callee, 0, v0 (64 bits)}`, callee 0 ends the list.
    const ANSWERS_BY_CALLEE: u32 = BASE + 0xc0;
    const ANSWER_COUNT: u32 = 8;
    /// Answers by call index (64 bits each), for the callees without one of their own.
    const ANSWERS: u32 = BASE + 0x200;
    /// The call journal, by call index: the callee, a free word, the integer lanes, the float
    /// lanes.
    const JOURNAL: u32 = BASE + 0xd000;
    const JOURNAL_ENTRY: u32 = 0x80;
    const CALLS: u32 = 64;

    // Fixture objects. The sound system spans `SYS` .. `SYS + 0x6478`; a second `gp` has its
    // globals at `ALT_GP - 0x459c` (0x7a64) up to `ALT_GP + 0x6c4` (0xc6c4) of the range.
    const SYS: u32 = BASE + 0x1000;
    const ALT_GP: u32 = BASE + 0xc000;
    const APP: u32 = BASE + 0x8000;
    const APP_B: u32 = BASE + 0x8100;
    const MODULE: u32 = BASE + 0x8200;
    const MODULE_B: u32 = BASE + 0x8480;
    const RACE: u32 = BASE + 0x8700;
    const RACE_B: u32 = BASE + 0x8800;
    const VIEW: u32 = BASE + 0x8900;
    /// Two replays, each 0x688 bytes, past the span the snapshot compares (the sound system
    /// and its globals fill the span).
    const REPLAY: u32 = BASE + 0x1_0000;
    const REPLAY_B: u32 = BASE + 0x1_1000;
    const MODE: u32 = BASE + 0x8b00;
    const AUDIO: u32 = BASE + 0x8c00;
    const PAINT: u32 = BASE + 0x8d00;
    const VTABLE: u32 = BASE + 0x8e00;
    const VTABLE_B: u32 = BASE + 0x8e80;
    const RIDERS: u32 = BASE + 0x9000;
    const RIDER_SIZE: u32 = 0x900;
    const RIDER_COUNT: u32 = 4;
    const INSTANCE: u32 = BASE + 0xb800;
    const SPEECH: u32 = BASE + 0xc200;
    const SPEECH_B: u32 = BASE + 0xc400;

    /// Two functions that stand in for the virtual methods' targets.
    const METHOD_A: u32 = 0x002b_0ae8;
    const METHOD_B: u32 = 0x002c_1460;

    /// Journal lanes: bits 0..7 are `a0`..`a3`, `t0`..`t3`, bits 8..11 are `f12`..`f15`.
    const L_A0: u32 = 1;
    const L_A1: u32 = 1 << 1;
    const L_INTS: u32 = 0xff;
    const L_F12: u32 = 1 << 8;
    const L_F13: u32 = 1 << 9;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A pointer or word in a register: sign-extended, or with a random upper word.
    fn dirty(r: &mut Rng, v: u32) -> u64 {
        if r.next_u32() % 2 == 0 {
            sx(v)
        } else {
            (r.next_u32() as u64) << 32 | v as u64
        }
    }

    thread_local! {
        /// The fixture range as the unwinding fake left it.
        static AT_UNWIND: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn snapshot(c: &mut Cpu) -> Vec<u32> {
        // Typed objects (a live paint value) count as their bytes.
        c.flush_objects();
        (0..SPAN / 4).map(|i| c.bus.read32(BASE + 4 * i)).collect()
    }

    /// A gated fake: journals the callee and the argument lanes its real callee takes (whole
    /// registers; not `sp`, the old bodies had frames and the typed ones have none), makes the
    /// stores the fixture gave this callee, clobbers the caller-saved registers, answers (by callee, else by call index) in all 64 bits of `v0`,
    /// and returns, or unwinds at the chosen call. With the gate off it runs what the slot held.
    fn fake_common(c: &mut Cpu, generated: fn(&mut Cpu), prev: &'static AtomicUsize, lanes: u32) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev, generated);
        }
        let callee = c.pc;
        let n = c.bus.read32(FAKE_N);
        c.bus.write32(FAKE_N, n + 1);
        assert!(n < CALLS, "too many calls");
        let entry = JOURNAL + JOURNAL_ENTRY * n;
        c.bus.write32(entry, callee);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            if lanes & 1 << i != 0 {
                let v = c.g[reg][0];
                c.bus.write64(entry + 0x10 + 8 * i as u32, v);
            }
        }
        for i in 0..4 {
            if lanes & 0x100 << i != 0 {
                let v = c.f[12 + i];
                c.bus.write32(entry + 0x50 + 4 * i as u32, v);
            }
        }
        for i in 0..STORE_COUNT {
            let at = STORES + 0xc * i;
            if c.bus.read32(at) == callee {
                let a = c.bus.read32(at + 4);
                let v = c.bus.read32(at + 8);
                c.bus.write32(a, v);
            }
        }
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        for i in 0..ANSWER_COUNT {
            let at = ANSWERS_BY_CALLEE + 0x10 * i;
            if c.bus.read32(at) == callee {
                answer = c.bus.read64(at + 8);
            }
        }
        let unwind = n == c.bus.read32(UNWIND_AT);
        if unwind {
            let s = snapshot(c);
            AT_UNWIND.with(|a| *a.borrow_mut() = s);
        }
        for (i, reg) in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1]
            .into_iter()
            .enumerate()
        {
            c.g[reg][0] = 0x8000_1111_0000_0000u64.wrapping_add((i as u64) << 32)
                | (0x1000 + 0x10 * n as u64 + i as u64);
        }
        for (i, reg) in [0, 1, 2, 3, 12, 13, 14, 15].into_iter().enumerate() {
            c.f[reg] = 0x4000_0001 + 0x10 * n + i as u32;
        }
        if (0..2).all(|i| c.bus.read32(KEEP_V0 + 4 * i) != callee) {
            c.g[V0][0] = answer;
        }
        c.pc = if unwind {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $shard:ident, $generated:ident, $slot:ident, $lanes:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    fake_common(c, ssx3_ee::$shard::$generated, prev_cell($fake), $lanes);
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    use std::ptr::addr_of_mut;
                    $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, prev_cell($fake));)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // Every callee of the module, faked at its override slot (the old bodies and the typed ones
    // both reach the slots), with the lanes its real body reads. `IsStreamReady` journals `a1`
    // too, which its caller leaves in place. The two method stand-ins journal all eight integer
    // lanes: the callers leave everything after the object as the call before left it.
    #[rustfmt::skip]
    gated_fakes!(
        (fake_find_rider, s07, f_00285d98__generated, OVERRIDE_00285D98, L_A1),
        (fake_get_channel_gain_ptr, s07, f_00287968__generated, OVERRIDE_00287968, L_A0 | L_A1 | 1 << 2),
        (fake_update_fade, s07, f_00287c48__generated, OVERRIDE_00287C48, L_A0),
        (fake_set_fade_mode, s07, f_00287f00__generated, OVERRIDE_00287F00, L_A0 | L_A1 | L_F12 | L_F13),
        (fake_set_mix_preset, s07, f_002883b0__generated, OVERRIDE_002883B0, L_A0 | L_A1),
        (fake_update_mix_ramp, s07, f_002887f8__generated, OVERRIDE_002887F8, L_A0),
        (fake_is_replay_playing, s07, f_00288ae0__generated, OVERRIDE_00288AE0, 0),
        (fake_update_speech_ducking, s07, f_00289688__generated, OVERRIDE_00289688, L_A0),
        (fake_resume_game_audio, s07, f_00289bb8__generated, OVERRIDE_00289BB8, L_A0),
        (fake_get_rider_rating_tier, s07, f_00289c18__generated, OVERRIDE_00289C18, L_A1),
        (fake_get_instance, s07, f_0028b180__generated, OVERRIDE_0028B180, 0),
        (fake_is_in_game, s07, f_0028b1b0__generated, OVERRIDE_0028B1B0, 0),
        (fake_get_app, s07, f_0028b1c0__generated, OVERRIDE_0028B1C0, 0),
        (fake_get_game_module, s07, f_0028b1c8__generated, OVERRIDE_0028B1C8, 0),
        (fake_get_race_man, s07, f_0028b1d8__generated, OVERRIDE_0028B1D8, 0),
        (fake_update_music_intensity, s07, f_0028c8c8__generated, OVERRIDE_0028C8C8, L_A0),
        (fake_update_peak_music, s07, f_0028e100__generated, OVERRIDE_0028E100, L_A0),
        (fake_update_music_fade_in, s07, f_0028f000__generated, OVERRIDE_0028F000, L_A0),
        (fake_restart_handle_sound, s07, f_00291438__generated, OVERRIDE_00291438, L_A0 | L_F12),
        (fake_update_airborne_riders, s07, f_002947b0__generated, OVERRIDE_002947B0, L_A0),
        (fake_clear_rider_air_flags, s07, f_002948a0__generated, OVERRIDE_002948A0, L_A0),
        (fake_update_tracked_sounds, s08, f_00295208__generated, OVERRIDE_00295208, L_A0),
        (fake_update_object_loops, s08, f_00297fa0__generated, OVERRIDE_00297FA0, L_A0),
        (fake_update_boost_meter, s08, f_0029ab40__generated, OVERRIDE_0029AB40, L_A0),
        (fake_update_uber_speech, s08, f_0029b738__generated, OVERRIDE_0029B738, L_A0),
        (fake_update_countdown_beeps, s08, f_0029cca8__generated, OVERRIDE_0029CCA8, L_A0),
        (fake_update_race_loop_sfx, s08, f_0029d290__generated, OVERRIDE_0029D290, L_A0),
        (fake_update_loop_sfx, s08, f_0029d610__generated, OVERRIDE_0029D610, L_A0),
        (fake_stream_array_is_playing, s08, f_002ab028__generated, OVERRIDE_002AB028, L_A0 | L_A1),
        (fake_update_banks, s08, f_002ab958__generated, OVERRIDE_002AB958, L_A0 | L_F12),
        (fake_stop_handle, s08, f_002ad5f0__generated, OVERRIDE_002AD5F0, L_A0 | L_A1 | 1 << 2 | L_F12),
        (fake_add_timer, s08, f_002adca0__generated, OVERRIDE_002ADCA0, L_INTS),
        (fake_is_stream_ready, s08, f_002b0290__generated, OVERRIDE_002B0290, L_A0 | L_A1),
        (fake_music_set_volume, s08, f_002b3c28__generated, OVERRIDE_002B3C28, L_A0 | L_A1),
        (fake_music_get_song_tag, s08, f_002b49e0__generated, OVERRIDE_002B49E0, L_A0),
        (fake_poll_flash_sound, s12, f_00390ef8__generated, OVERRIDE_00390EF8, L_F12),
        (fake_dequeue_channel, s14, f_003d7ec8__generated, OVERRIDE_003D7EC8, L_A0),
        (fake_service_channel, s14, f_003d8040__generated, OVERRIDE_003D8040, L_A0),
        (fake_fixunssfsi, s15, f_004139f8__generated, OVERRIDE_004139F8, L_F12),
        (fake_method_a, s08, f_002b0ae8__generated, OVERRIDE_002B0AE8, L_INTS),
        (fake_method_b, s08, f_002c1460__generated, OVERRIDE_002C1460, L_INTS),
    );

    // --- The harness. ---------------------------------------------------------------------------

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, 0x5d10_0000 ^ entry as u64, 0);
        c.pc = entry;
        if seed % 2 == 0 {
            c.g[GP][0] = sx(ALT_GP);
        }
        arm(c);
        put32(c, UNWIND_AT, u32::MAX);
        for n in 0..CALLS {
            let v = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.bus.write64(ANSWERS + 8 * n, v);
        }
        fix(c, &mut r, seed);
    }

    /// `callee` answers `v`.
    fn answers(c: &mut Cpu, callee: u32, v: u64) {
        let at = (0..ANSWER_COUNT)
            .map(|i| ANSWERS_BY_CALLEE + 0x10 * i)
            .find(|&at| c.bus.read32(at) == 0)
            .expect("answer slots");
        put32(c, at, callee);
        c.bus.write64(at + 8, v);
    }

    /// `callee` stores `v` at `a`.
    fn stores(c: &mut Cpu, callee: u32, a: u32, v: u32) {
        let at = (0..STORE_COUNT)
            .map(|i| STORES + 0xc * i)
            .find(|&at| c.bus.read32(at) == 0)
            .expect("store slots");
        put32(c, at, callee);
        put32(c, at + 4, a);
        put32(c, at + 8, v);
    }

    /// The word at `a` is `v` when the body reads it after `callee` returned; on half the seeds
    /// it holds `before` until then.
    fn settles(c: &mut Cpu, r: &mut Rng, callee: u32, a: u32, before: u32, v: u32) {
        if r.next_u32() % 2 == 0 {
            put32(c, a, before);
            stores(c, callee, a, v);
        } else {
            put32(c, a, v);
        }
    }

    /// The callees a run called, in order.
    fn calls(c: &mut Cpu) -> Vec<u32> {
        let n = c.bus.read32(FAKE_N);
        (0..n)
            .map(|i| c.bus.read32(JOURNAL + JOURNAL_ENTRY * i))
            .collect()
    }

    /// Whole `v0`, `pc`, and `sp` and `ra` after a return, into `RESULT`, where the RAM
    /// comparison sees them. Not `sp` after an unwind: the old body left its frame open there.
    fn keep_result(c: &mut Cpu, ra: u64) {
        let (v0, pc, sp) = (c.g[V0][0], c.pc, c.g[SP][0]);
        c.bus.write64(RESULT, v0);
        c.bus.write32(RESULT + 8, pc);
        if pc == ra as u32 {
            c.bus.write64(RESULT + 0x10, sp);
            let ra = c.g[RA][0];
            c.bus.write64(RESULT + 0x18, ra);
        }
    }

    /// One function under test: its entry, the old and the typed body, and both with
    /// [`keep_result`] behind them.
    #[derive(Clone, Copy)]
    struct Pair {
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        old_kept: fn(&mut Cpu),
        typed_kept: fn(&mut Cpu),
    }

    macro_rules! pair {
        ($entry:expr, $shard:ident, $old:ident, $typed:ident) => {
            pair!($entry, ssx3_ee::$shard::$old, $typed)
        };
        ($entry:expr, $old:expr, $typed:ident) => {{
            fn old_kept(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($old)(c);
                keep_result(c, ra);
            }
            fn typed_kept(c: &mut Cpu) {
                let ra = c.g[RA][0];
                $typed(c);
                keep_result(c, ra);
            }
            Pair {
                entry: $entry,
                old: $old,
                typed: $typed,
                old_kept,
                typed_kept,
            }
        }};
    }

    /// The boundary comparison over `seeds` fixtures: the calls with their arguments, the
    /// journal, all RAM outside the stack window, and [`RESULT`].
    fn compare(p: Pair, seeds: u32, fix: &Fix) {
        compare_mapped(p, seeds, fix, fakes::kernel_map);
    }

    /// [`compare`] with the old body's calls mapped by `map`.
    fn compare_mapped(p: Pair, seeds: u32, fix: &Fix, map: fakes::MapFn) {
        fakes::boundary_mapped(
            p.old_kept,
            p.typed_kept,
            seeds,
            &|c, seed| {
                setup(c, seed, p.entry, fix);
                maybe_adopt(c, seed, p.entry);
            },
            map,
            &[],
        );
    }

    /// About half of the boundary runs (a hash of the seed), after every raw write of the
    /// fixture: the words the typed bodies read as typed objects are live, with wrong bytes behind
    /// them. The music system's `_vb$` word ([`SYS_AUDIO`]) for the update, the boost stop and
    /// the countdown, the stream system's word behind it ([`AUDIO`]) for the last two, and the
    /// countdown's game mode manager. Not a word a callee stores to: the fakes store raw (the
    /// game never changes the `_vb$` words after its constructors).
    fn maybe_adopt(c: &mut Cpu, seed: u32, entry: u32) {
        const UPDATE: u32 = 0x0028_5bf8;
        const STOP_BOOST: u32 = 0x0029_92d8;
        const COUNTDOWN: u32 = 0x0029_cca8;
        const MODE_SIZE: u32 = 0xa0;
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 0 {
            return;
        }
        let stored = |c: &mut Cpu, at: u32, len: u32| {
            (0..STORE_COUNT).any(|i| {
                let slot = STORES + 0xc * i;
                c.bus.read32(slot) != 0 && (at..at + len).contains(&c.bus.read32(slot + 4))
            })
        };
        let mut words = Vec::new();
        if [UPDATE, STOP_BOOST, COUNTDOWN].contains(&entry) {
            words.push(SYS + SYS_AUDIO);
        }
        if [STOP_BOOST, COUNTDOWN].contains(&entry) && c.bus.read32(SYS + SYS_AUDIO) == AUDIO {
            words.push(AUDIO);
        }
        for at in words {
            if !stored(c, at, 4) {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
        if entry == COUNTDOWN && !stored(c, MODE, MODE_SIZE) {
            crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, MODE);
        }
    }

    type Reached<'a> = (&'a str, &'a dyn Fn(&mut Cpu) -> bool);

    /// Every named path is taken by the old body on some of the `seeds` fixtures (the predicates
    /// look at the machine after the run). Live only: a replay has no old body, and the paths
    /// were checked when the outcomes were recorded.
    fn reaches(p: Pair, seeds: u32, fix: &Fix, paths: &[Reached]) {
        if crate::difftest::vectors::replay() {
            return;
        }
        let mut hits = vec![0u32; paths.len()];
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, p.entry, fix);
            (p.old_kept)(&mut c);
            for (hit, (_, taken)) in hits.iter_mut().zip(paths) {
                *hit += taken(&mut *c) as u32;
            }
        }
        for (hit, (name, _)) in hits.iter().zip(paths) {
            assert!(*hit > 0, "path never taken: {name}");
        }
    }

    /// `v0` and the fixture range of a run whose call `n` unwinds; `None` if it makes fewer
    /// calls. The run must stop there: no later call, nothing stored after it, `pc` the unwind
    /// address. Not `sp`: the old body left its frame open where the call unwound.
    fn unwound(
        side: &str,
        f: fn(&mut Cpu),
        entry: u32,
        fix: &Fix,
        seed: u32,
        n: u32,
    ) -> Option<(u64, Vec<u32>)> {
        let mut c = crate::difftest::fresh();
        setup(&mut c, seed, entry, fix);
        put32(&mut c, UNWIND_AT, n);
        AT_UNWIND.with(|a| a.borrow_mut().clear());
        f(&mut c);
        let made = c.bus.read32(FAKE_N);
        if made <= n {
            return None;
        }
        let at = format!("{side} seed {seed} unwind at call {n}");
        assert_eq!(made, n + 1, "{at}: calls after the unwind");
        assert_eq!(c.pc, 0xdead_0000 | n << 4, "{at}: pc");
        let then = AT_UNWIND.with(|a| a.take());
        let now = snapshot(&mut c);
        assert!(then == now, "{at}: stored after it");
        Some((c.g[V0][0], now))
    }

    /// The typed side's unwind outcome, folded into the test's recorded outcomes (a no-op live).
    fn check_unwound(seed: u32, typed: &Option<(u64, Vec<u32>)>) {
        use crate::difftest::vectors;
        let mut d = vectors::Digest::default();
        match typed {
            None => d.u64(0),
            Some((v0, ram)) => {
                d.u64(1);
                d.u64(*v0);
                for &w in ram {
                    d.u64(w.into());
                }
            }
        }
        vectors::check_outcome(seed, &d);
    }

    /// The old side's unwind at call `n`, or in a replay (no old body) the typed one's, which
    /// the recorded outcome then certifies.
    fn unwound_pair(
        p: Pair,
        fix: &Fix,
        seed: u32,
        n: u32,
    ) -> (Option<(u64, Vec<u32>)>, Option<(u64, Vec<u32>)>) {
        let typed = unwound("typed", p.typed, p.entry, fix, seed, n);
        check_unwound(seed, &typed);
        if crate::difftest::vectors::replay() {
            return (typed.clone(), typed);
        }
        let old = unwound("old", p.old, p.entry, fix, seed, n);
        (old, typed)
    }

    /// Forced unwinds at every call index below `indices`, over `seeds` fixtures: the same `v0`,
    /// journal and fixture range on both sides. Every index is reached on some seed.
    fn unwinds(p: Pair, seeds: u32, fix: &Fix, indices: u32) {
        let mut reached = vec![0u32; indices as usize];
        for seed in 0..seeds {
            for n in 0..indices {
                let (old, typed) = unwound_pair(p, fix, seed, n);
                reached[n as usize] += old.is_some() as u32;
                assert!(
                    old == typed,
                    "seed {seed} unwind at call {n}: old and typed differ"
                );
            }
        }
        assert!(
            reached.iter().all(|&k| k > 0),
            "unwind sites reached {reached:?}"
        );
    }

    /// The comparison again with the void functions `callees` leaving `v0` alone, as their real
    /// bodies can: what the function put there shows after the return, and (on every fifth seed)
    /// after an unwind from each of those calls. The machine starts with whole random registers.
    fn keeps_v0(p: Pair, seeds: u32, fix: &'static Fix, callees: [u32; 2]) {
        let keep = move |c: &mut Cpu, r: &mut Rng, seed: u32| {
            fix(c, r, seed);
            put32(c, KEEP_V0, callees[0]);
            put32(c, KEEP_V0 + 4, callees[1]);
        };
        compare(p, seeds, &keep);
        let mut reached = [0; 2];
        for seed in (0..seeds).step_by(5) {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, p.entry, &keep);
            // The calls the old body makes; a replay has none, and the typed side makes the same
            // ones (the comparison above).
            if crate::difftest::vectors::replay() {
                (p.typed)(&mut c);
            } else {
                (p.old)(&mut c);
            }
            for (n, callee) in (0..).zip(calls(&mut c)) {
                let Some(i) = callees.iter().position(|&k| k == callee) else {
                    continue;
                };
                reached[i] += 1;
                let (old, typed) = unwound_pair(p, &keep, seed, n);
                assert!(old.is_some());
                assert!(
                    old == typed,
                    "seed {seed} unwind at call {n}: old and typed differ"
                );
            }
        }
        for (hits, callee) in reached.into_iter().zip(callees) {
            assert!(callee == 0 || hits > 0, "{callee:#x} never called");
        }
    }

    fn v0(c: &mut Cpu) -> u64 {
        c.bus.read64(RESULT)
    }

    /// The current fixture's `gp`.
    fn fixture_gp(c: &Cpu) -> u32 {
        c.g[GP][0] as u32
    }

    /// A vtable at `vt` with `{delta, target}` in `slot`; the slots around it hold other deltas
    /// and functions outside the function table, so a wrong slot shows as a wrong callee.
    fn vtable(c: &mut Cpu, vt: u32, slot: u32, delta: u16, target: u32) {
        for i in 0..8u32 {
            let own = 8 * i == slot;
            c.bus
                .write16(vt + 8 * i, if own { delta } else { 0x40 + 4 * i as u16 });
            c.bus.write16(vt + 8 * i + 2, 0x7777);
            let f = if own { target } else { fakes::FAKE + 0x10 * i };
            put32(c, vt + 8 * i + 4, f);
        }
    }

    // --- SSXAudioSystem_Update. -----------------------------------------------------------------

    /// The first part's decisions are the digits of the seed: the flash (none, 1, only the upper
    /// word set), the ducked stream (3, 0, 2, a negative word with the low bits of 3), whether it
    /// was heard (0, 1, sign bit), and whether it plays (0, 1, only the upper word). The race
    /// part's are drawn one by one: game loaded, update state, paused before and after, module
    /// state and pause flags. Each word gets its final value just before the body reads it.
    fn update_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let flash = [0, 1, 1 << 32][(seed % 3) as usize];
        let stream = [3, 0, 2, 0x8000_0003][(seed / 3 % 4) as usize];
        let heard = [0, 1, 0x8000_0000][(seed / 12 % 3) as usize];
        let playing = [0, 1, 1 << 32][(seed / 36 % 3) as usize];
        update_world(c, r, flash, stream, heard, playing);
        let module = pick(r, &[0, MODULE, MODULE, MODULE_B]);
        settles(
            c,
            r,
            GET_APP,
            APP + APP_GAME_MODULE,
            module ^ MODULE,
            module,
        );
        let state = pick(r, &[6, 6, 6, 5, 7, 0x8000_0006]);
        settles(
            c,
            r,
            UPDATE_MUSIC_INTENSITY,
            SYS + SYS_UPDATE_STATE,
            6 - (state == 6) as u32,
            state,
        );
        let paused = pick(r, &[0, 0, 1, 0x8000_0000]);
        put32(c, SYS + SYS_AUDIO_PAUSED, paused);
        if r.next_u32() % 2 == 0 {
            // One of the calls in between pauses or resumes the sounds.
            let by = pick(
                r,
                &[UPDATE_TRACKED_SOUNDS, UPDATE_PEAK_MUSIC, UPDATE_LOOP_SFX],
            );
            stores(c, by, SYS + SYS_AUDIO_PAUSED, (paused == 0) as u32);
        }
        let riding = pick(r, &[4, 4, 3, 5, 0x8000_0004]);
        settles(
            c,
            r,
            GET_GAME_MODULE,
            MODULE_B + MODULE_STATE,
            4 - (riding == 4) as u32,
            riding,
        );
        let flags = pick(r, &[0, 2, 1, 3, 0xffff_fffd, 0x8000_0002]);
        let at = fixture_gp(c) - GP_PAUSE_FLAGS;
        settles(c, r, UPDATE_LOOP_SFX, at, flags ^ 2, flags);
    }

    /// The objects and the stream part of an update fixture.
    fn update_world(c: &mut Cpu, r: &mut Rng, flash: u64, stream: u32, heard: u32, playing: u64) {
        let this = dirty(r, SYS);
        c.g[A0][0] = this;
        c.f[12] = r.next_u32();
        let answer = dirty(r, APP);
        answers(c, GET_APP, answer);
        let answer = dirty(r, MODULE_B);
        answers(c, GET_GAME_MODULE, answer);
        answers(c, POLL_FLASH_SOUND, flash);
        answers(c, STREAM_ARRAY_IS_PLAYING, playing);
        settles(
            c,
            r,
            UPDATE_BANKS_AND_STREAMS,
            SYS + SYS_DUCK_STREAM,
            3 - (stream == 3) as u32,
            stream,
        );
        put32(c, SYS + SYS_DUCK_STREAM_STARTED, heard);
        let streams = r.next_u32();
        settles(
            c,
            r,
            UPDATE_BANKS_AND_STREAMS,
            SYS + SYS_AUDIO,
            0x1234,
            streams,
        );
    }

    /// The longest update: every optional call is made; the seed picks the module state.
    fn update_all_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        update_world(c, r, 1, 2, 1, 0);
        put32(c, APP + APP_GAME_MODULE, MODULE);
        put32(c, SYS + SYS_UPDATE_STATE, 6);
        put32(c, SYS + SYS_AUDIO_PAUSED, 0);
        stores(c, UPDATE_LOOP_SFX, SYS + SYS_AUDIO_PAUSED, 1);
        put32(c, MODULE_B + MODULE_STATE, 4 + seed / 2 % 2);
        let at = fixture_gp(c) - GP_PAUSE_FLAGS;
        put32(c, at, 1);
    }

    /// Branches: flash or not; stream 3 or another; stream not heard (starts, does not), heard
    /// (goes on, has stopped); no game; another update state; the race with and without the
    /// fade-in, in module state 4 and in others, ending not paused, held by the flags, resumed.
    /// Unwinds: all 23 calls of the longest update.
    #[test]
    fn update_boundary() {
        let p = pair!(0x0028_5bf8, s07, f_00285bf8__generated, a_update);
        const SEEDS: u32 = 432;
        compare(p, SEEDS, &update_fix);
        let has = |c: &mut Cpu, f: u32| calls(c).contains(&f);
        let heard = |c: &mut Cpu| c.bus.read32(SYS + SYS_DUCK_STREAM_STARTED);
        reaches(
            p,
            SEEDS,
            &update_fix,
            &[
                ("flash", &|c| has(c, RESTART_HANDLE_SOUND)),
                ("no flash", &|c| !has(c, GET_INSTANCE)),
                ("no ducked stream", &|c| !has(c, STREAM_ARRAY_IS_PLAYING)),
                ("stream not started", &|c| {
                    has(c, STREAM_ARRAY_IS_PLAYING) && heard(c) == 0
                }),
                ("stream goes on", &|c| {
                    has(c, STREAM_ARRAY_IS_PLAYING)
                        && heard(c) == 0x8000_0000
                        && !has(c, SET_FADE_MODE)
                }),
                ("duck ends", &|c| has(c, SET_FADE_MODE)),
                ("no game", &|c| !has(c, UPDATE_MUSIC_INTENSITY)),
                ("not the race state", &|c| {
                    has(c, UPDATE_MUSIC_INTENSITY) && !has(c, UPDATE_TRACKED_SOUNDS)
                }),
                ("fade-in", &|c| has(c, UPDATE_MUSIC_FADE_IN)),
                ("race without the fade-in", &|c| {
                    has(c, UPDATE_TRACKED_SOUNDS) && !has(c, UPDATE_MUSIC_FADE_IN)
                }),
                ("airborne riders", &|c| has(c, UPDATE_AIRBORNE_RIDERS)),
                ("air flags cleared", &|c| has(c, CLEAR_RIDER_AIR_FLAGS)),
                ("resumed", &|c| has(c, RESUME_GAME_AUDIO)),
                ("pause held by the flags", &|c| {
                    has(c, UPDATE_LOOP_SFX)
                        && c.bus.read32(SYS + SYS_AUDIO_PAUSED) != 0
                        && !has(c, RESUME_GAME_AUDIO)
                }),
                ("race not paused", &|c| {
                    has(c, UPDATE_LOOP_SFX) && c.bus.read32(SYS + SYS_AUDIO_PAUSED) == 0
                }),
            ],
        );
        unwinds(p, 4, &update_all_fix, 23);
        keeps_v0(
            p,
            SEEDS,
            &update_fix,
            [UPDATE_SPEECH_DUCKING, RESUME_GAME_AUDIO],
        );
    }

    /// Called as a Rust function the update gets `dt` as a value: it is what reaches `f12` at the
    /// calls that had it there, whatever the register holds before.
    #[test]
    fn update_passes_its_own_dt() {
        let mut c = crate::difftest::fresh();
        setup(&mut c, 0, 0x0028_5bf8, &update_all_fix);
        let dt = FpuF32(0x3c88_8889);
        c.f[12] = 0x4120_0000;
        c.f[13] = 0x4130_0000;
        assert!(ssx_audio_system_update(&mut c, sx(SYS), dt).is_ok());
        for callee in [POLL_FLASH_SOUND, UPDATE_BANKS_AND_STREAMS] {
            let n = calls(&mut c).iter().position(|&f| f == callee).unwrap() as u32;
            let f12 = c.bus.read32(JOURNAL + JOURNAL_ENTRY * n + 0x50);
            assert_eq!(f12, dt.0, "{callee:#x}");
        }
    }

    // --- SSXAudioSystem_FindRider. --------------------------------------------------------------

    fn rider(i: u32) -> u32 {
        RIDERS + RIDER_SIZE * i
    }

    /// Seed % 5: a replay plays on digit 0 (its flag 1, or only the upper word). Seed / 5 % 7:
    /// the selector. Riders carry ids 0, 1, 0xffff_ffff and 0x8000_0005 in a drawn order, flags
    /// drawn one by one and rankings around the limit of 30000 with ties. The two race managers
    /// hold the riders in opposite orders with counts of their own (0..4), and every call answers
    /// one of them.
    fn find_rider_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let replay = if seed % 5 == 0 {
            pick(r, &[1, 1 << 32])
        } else {
            0
        };
        answers(c, IS_REPLAY_PLAYING, replay);
        // What a read through a view of 0 would find: not a rider.
        put32(c, VIEW_RIDER, 0x0bad_71de);
        let which = match seed / 5 % 7 {
            0 | 1 => LEADING_PLAYER,
            2 => FIRST_PLAYER,
            3 => pick(r, &[0, 1]),
            4 => sx(0x8000_0005),
            // No id is equal to these as a whole register.
            5 => pick(r, &[0xffff_ffff, 0xffff_fffe, 0x8000_0005, 1 << 32 | 1]),
            _ => 77,
        };
        c.g[A0][0] = dirty(r, SYS);
        c.g[A1][0] = which;
        c.bus.write64(SELECTOR, which);
        let turn = r.next_u32() % 4;
        for i in 0..RIDER_COUNT {
            let at = rider(i);
            let id = [0, 1, 0xffff_ffff, 0x8000_0005][((i + turn) % 4) as usize];
            put32(c, at + RIDER_ID, id);
            let human = pick(r, &[0, 1, 1, 0x8000_0000]);
            put32(c, at + RIDER_HUMAN, human);
            let local = pick(r, &[0, 1, 1, 0x8000_0000]);
            put32(c, at + RIDER_LOCAL, local);
            let ranking = pick(
                r,
                &[3, 3, 2, 29_999, 30_000, 30_001, 0xffff_ffff, 0x8000_0000],
            );
            put32(c, at + RIDER_RANKING, ranking);
            put32(c, RACE + RACE_RIDERS + 4 * i, at);
            put32(c, RACE_B + RACE_RIDERS + 4 * i, rider(RIDER_COUNT - 1 - i));
        }
        for race in [RACE, RACE_B] {
            let riders = pick(r, &[0, 1, 2, 3, 4, 4, 0xffff_ffff]);
            put32(c, race + RACE_RIDER_COUNT, riders);
            let players = pick(r, &[0, 1, 2, 3, 4, 4, 0xffff_ffff]);
            put32(c, race + RACE_PLAYER_COUNT, players);
            let view = pick(r, &[0, VIEW]);
            put32(c, race + RACE_REPLAY_VIEW, view);
        }
        let watched = pick(r, &[RIDERS, 0x8000_1234]);
        put32(c, VIEW + VIEW_RIDER, watched);
        // What a missing view would answer if it were read.
        put32(c, VIEW_RIDER, 0x1bad_0018);
        let mixed = r.next_u32() % 2 == 0;
        for n in 0..CALLS {
            let race = if mixed {
                pick(r, &[RACE, RACE_B])
            } else {
                RACE
            };
            let answer = dirty(r, race);
            c.bus.write64(ANSWERS + 8 * n, answer);
        }
    }

    /// The longest searches: four riders, none of them fitting; the seed picks the selector.
    fn find_rider_all_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        find_rider_fix(c, r, 1);
        c.g[A1][0] = [LEADING_PLAYER, FIRST_PLAYER, 77][(seed % 3) as usize];
        for i in 0..RIDER_COUNT {
            put32(c, rider(i) + RIDER_LOCAL, 0);
        }
        for race in [RACE, RACE_B] {
            put32(c, race + RACE_RIDER_COUNT, 4);
            put32(c, race + RACE_PLAYER_COUNT, 4);
        }
    }

    /// Branches: replay without and with a view; the leading player (none, a better one, an equal
    /// one, one at the limit), the first player and an id, each found and not found, over 0 to 4
    /// riders and a negative count; ids equal only in the low word. Unwinds: all 11 calls of a
    /// search over four riders, with each selector.
    #[test]
    fn find_rider_boundary() {
        let p = pair!(0x0028_5d98, s07, f_00285d98__generated, a_find_rider);
        const SEEDS: u32 = 700;
        compare(p, SEEDS, &find_rider_fix);
        // The last answer the body used tells which race manager the fallback read.
        let selector = |c: &mut Cpu| c.bus.read64(SELECTOR);
        let replay = |c: &mut Cpu| calls(c).len() == 2;
        let fallback = |c: &mut Cpu| {
            let n = c.bus.read32(FAKE_N);
            let race = c.bus.read64(ANSWERS + 8 * (n - 1)) as u32;
            v0(c) == sx(c.bus.read32(race + RACE_RIDERS))
        };
        reaches(
            p,
            SEEDS,
            &find_rider_fix,
            &[
                ("replay without a view", &|c| replay(c) && v0(c) == 0),
                ("replay's rider", &|c| replay(c) && v0(c) != 0),
                ("nobody to look at", &|c| calls(c).len() == 3 && fallback(c)),
                ("nobody fits", &|c| calls(c).len() == 11 && fallback(c)),
                ("a later leader", &|c| {
                    selector(c) == LEADING_PLAYER && !replay(c) && !fallback(c)
                }),
                ("a later first player", &|c| {
                    selector(c) == FIRST_PLAYER && !replay(c) && !fallback(c)
                }),
                ("a later id", &|c| {
                    selector(c) == sx(0x8000_0005) && !replay(c) && !fallback(c)
                }),
                ("an id in the low word only", &|c| {
                    selector(c) == 0x8000_0005 && calls(c).len() > 3 && fallback(c)
                }),
            ],
        );
        unwinds(p, 6, &find_rider_all_fix, 11);
    }

    // --- SSXAudioSystem_GetChannelGainPtr. ------------------------------------------------------

    /// Branches: group 4 with an index below and from 10 (9, 10, 11; negative and with upper
    /// words of both signs), group 4 only in the low word, and other groups. No calls.
    #[test]
    fn get_channel_gain_ptr_boundary() {
        let p = pair!(
            0x0028_7968,
            s07,
            f_00287968__generated,
            a_get_channel_gain_ptr
        );
        compare(p, 324, &|c, r, seed| {
            const GROUPS: [u64; 9] = [
                4,
                4,
                3,
                5,
                9,
                1 << 32 | 4,
                0xffff_ffff_0000_0004,
                u64::MAX,
                0x1234_5678_8000_0004,
            ];
            const INDICES: [u64; 12] = [
                0,
                1,
                9,
                10,
                11,
                u64::MAX,
                0xffff_ffff,
                0x8000_0000,
                1 << 32 | 3,
                0x8000_0000_0000_0005,
                0xffff_ffff_0000_000b,
                0xffff_ffff_8000_0000,
            ];
            c.g[A0][0] = dirty(r, SYS);
            c.g[A1][0] = GROUPS[(seed % 9) as usize];
            c.g[A2][0] = INDICES[(seed / 9 % 12) as usize];
        });
    }

    // --- SSXAudioSystem_IsReplayPlaying. --------------------------------------------------------

    /// Calls: 0 `IsInGame` (0, 1, only the upper word), 1 and 2 `GetGameModule`, whose two
    /// modules hold different replays; the first one's may be null.
    fn is_replay_playing_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const STATES: [u32; 9] = [0, 1, 5, 9, 10, 11, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
        let in_game = [0, 1, 1 << 32, 1][(seed % 4) as usize];
        c.bus.write64(ANSWERS, in_game);
        let first = dirty(r, MODULE);
        c.bus.write64(ANSWERS + 8, first);
        let second = pick(r, &[MODULE_B, MODULE_B, MODULE]);
        let second = dirty(r, second);
        c.bus.write64(ANSWERS + 0x10, second);
        put32(
            c,
            MODULE + MODULE_REPLAY,
            if seed / 4 % 4 == 0 { 0 } else { REPLAY },
        );
        put32(c, MODULE_B + MODULE_REPLAY, REPLAY_B);
        put32(c, REPLAY_B, STATES[(seed / 16 % 9) as usize]);
        let other = pick(r, &STATES);
        put32(c, REPLAY, other);
        // Half the seeds adopt both replays after their last raw write.
        if seed % 2 == 1 {
            adopt_replay(c, REPLAY);
            adopt_replay(c, REPLAY_B);
        }
    }

    /// Branches: no game, no replay, state 0, 1..9 with both ends, 10 and up, negative (playing).
    /// Unwinds: all 3 calls.
    #[test]
    fn is_replay_playing_boundary() {
        let p = pair!(0x0028_8ae0, s07, f_00288ae0__generated, a_is_replay_playing);
        const SEEDS: u32 = 288;
        compare(p, SEEDS, &is_replay_playing_fix);
        reaches(
            p,
            SEEDS,
            &is_replay_playing_fix,
            &[
                ("no game", &|c| calls(c).len() == 1),
                ("no replay", &|c| calls(c).len() == 2),
                ("playing", &|c| calls(c).len() == 3 && v0(c) == 1),
                ("not playing", &|c| calls(c).len() == 3 && v0(c) == 0),
            ],
        );
        unwinds(p, 24, &is_replay_playing_fix, 3);
    }

    // --- SSXAudioSystem_ApplyMixPaint. ----------------------------------------------------------

    /// The mix query data's getter for the preset (`tWPIGD_Mix_Get08`): what the paint value's
    /// method is in the game, answering `this + 8`.
    const MIX_PRESET_GETTER: u32 = 0x002c_14a0;

    /// The old body reads the paint value's block: the typed `WpMix` is released first.
    fn old_apply_mix_paint(c: &mut Cpu) {
        c.release_object(PAINT);
        ssx3_ee::s07::f_00289c98__generated(c)
    }

    /// The old body's call of the paint's getter is not compared: it gets what the real getter
    /// answers, the address of the preset (the typed side reads the field).
    fn mix_paint_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == MIX_PRESET_GETTER {
            fakes::Map::Drop(sx((r[1] as u32).wrapping_add(PAINT_PRESET)))
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// Seed % 3: the rider is the leader, differs from it in the upper word only, or is another.
    /// Seed / 3 % 4: no paint, a paint value, one with an upper word, and one that is null only in
    /// the low word (its object is then at address 0). The paint's vtable answers the real
    /// getter. The preset word is set before the call, or by the rider search (raw block); half
    /// of the paint values are live typed `WpMix` objects whose block then holds other words.
    fn apply_mix_paint_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let leader = dirty(r, RIDERS);
        c.bus.write64(ANSWERS, leader);
        c.g[A0][0] = dirty(r, SYS);
        c.g[A1][0] = match seed % 3 {
            0 => leader,
            1 => leader ^ 1 << 40,
            _ => leader ^ 0x900,
        };
        let paint =
            [0, sx(PAINT), 0xffff_ffff_0000_0000 | PAINT as u64, 1 << 32][(seed / 3 % 4) as usize];
        c.g[A2][0] = paint;
        vtable(c, VTABLE, PAINT_SLOT_VALUE, 0, MIX_PRESET_GETTER);
        let block = paint as u32;
        put32(c, block.wrapping_add(4), VTABLE);
        let preset = r.next_u32();
        if block != 0 && r.next_u32() % 2 == 0 {
            put32(c, block + PAINT_PRESET, preset);
            let other = r.next_u32();
            put32(c, block + 0xc, other);
            c.object::<WpMix>(block);
            put32(c, block + PAINT_PRESET, !preset);
        } else {
            settles(
                c,
                r,
                FIND_RIDER,
                block.wrapping_add(PAINT_PRESET),
                !preset,
                preset,
            );
        }
        let word = r.next_u32();
        let answer = dirty(r, word);
        c.bus.write64(ANSWERS + 8, answer);
    }

    /// Branches: another rider (also one that differs in the upper word), no paint, a preset set
    /// (the block raw or typed). Unwinds: both calls.
    #[test]
    fn apply_mix_paint_boundary() {
        let p = pair!(0x0028_9c98, old_apply_mix_paint, a_apply_mix_paint);
        const SEEDS: u32 = 240;
        compare_mapped(p, SEEDS, &apply_mix_paint_fix, mix_paint_map);
        // A callee that leaves `v0` alone: the preset call then leaves the method's answer, the
        // address of the preset.
        let keep = |c: &mut Cpu, r: &mut Rng, seed: u32| {
            apply_mix_paint_fix(c, r, seed);
            put32(c, KEEP_V0, SET_MIX_PRESET);
        };
        compare_mapped(p, SEEDS, &keep, mix_paint_map);
        // What runs the old body outside the harness is live only (a replay has none).
        if crate::difftest::vectors::replay() {
            return;
        }
        reaches(
            p,
            SEEDS,
            &apply_mix_paint_fix,
            &[
                ("nothing to do", &|c| calls(c).len() == 1),
                ("preset set", &|c| calls(c) == [FIND_RIDER, SET_MIX_PRESET]),
            ],
        );
        unwinds(p, 24, &apply_mix_paint_fix, 2);
        unwinds(p, 24, &keep, 2);
    }

    // --- SSXAudioSystem_GetGameModule, SSXAudioSystem_GetRaceMan. -------------------------------

    /// Two applications, one behind each `gp`, with words of both signs. No branches, no calls.
    fn globals_fix(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        put32(c, GAME_GP - GP_APP, APP);
        put32(c, ALT_GP - GP_APP, APP_B);
        put32(c, APP + APP_GAME_MODULE, MODULE);
        put32(c, APP_B + APP_GAME_MODULE, MODULE_B);
        for module in [MODULE, MODULE_B] {
            let race = r.next_u32();
            put32(c, module + MODULE_RACE_MAN, race);
        }
    }

    #[test]
    fn get_game_module_boundary() {
        let p = pair!(0x0028_b1c8, s07, f_0028b1c8__generated, a_get_game_module);
        compare(p, 64, &|c, r, seed| {
            globals_fix(c, r, seed);
            if seed % 3 == 0 {
                let word = r.next_u32();
                put32(c, APP + APP_GAME_MODULE, word);
                put32(c, APP_B + APP_GAME_MODULE, !word);
            }
        });
    }

    #[test]
    fn get_race_man_boundary() {
        let p = pair!(0x0028_b1d8, s07, f_0028b1d8__generated, a_get_race_man);
        compare(p, 64, &globals_fix);
    }

    // --- SSXAudioSystem_UpdateMusicFadeIn. ------------------------------------------------------

    /// Calls: 0 the song tag; 1 the volume, or 1 the rider search, 2 the rating tier, 3 the
    /// volume. Seed % 7: the tier (0, 1, 2, 3, 1 and 2 with an upper word, -1). Seed / 7 % 9: the
    /// ticks run, around the tier's length. Seed / 63 % 10: the tag, around 1..3 and with upper
    /// words. The fade state is drawn; the ticks change during the rider search or the tier call
    /// on half the seeds, else a fade that starts now counts from 0.
    fn fade_in_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let tier = [0, 1, 2, 3, 1 << 32 | 1, 1 << 32 | 2, u64::MAX][(seed % 7) as usize];
        let length: u32 = match tier {
            1 => 1000,
            2 => 1200,
            _ => 800,
        };
        let ticks = [
            length - 1,
            length,
            length + 1,
            0,
            1,
            r.next_u32() % length,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
        ][(seed / 7 % 9) as usize];
        let tag = [
            0,
            4,
            1,
            0x8000_0000,
            3,
            u64::MAX,
            2,
            1 << 32 | 1,
            1 << 32,
            0xffff_ffff_0000_0003,
        ][(seed / 63 % 10) as usize];
        answers(c, MUSIC_GET_SONG_TAG, tag);
        answers(c, GET_RIDER_RATING_TIER, tier);
        c.g[A0][0] = dirty(r, SYS);
        let state = pick(r, &[2, 2, 0, 1, 3, 0x8000_0002]);
        settles(
            c,
            r,
            MUSIC_GET_SONG_TAG,
            SYS + SYS_MUSIC_FADE_STATE,
            2 - (state == 2) as u32,
            state,
        );
        put32(c, SYS + SYS_MUSIC_FADE_TICKS, ticks);
        if r.next_u32() % 2 == 0 {
            put32(c, SYS + SYS_MUSIC_FADE_TICKS, 7);
            let by = pick(r, &[FIND_RIDER, GET_RIDER_RATING_TIER]);
            stores(c, by, SYS + SYS_MUSIC_FADE_TICKS, ticks);
        }
    }

    /// Branches: tags 1..3 and the values around them; a fade running and one that starts;
    /// lengths 800, 1000, 1200; ticks below, one below, at and above the length, and negative.
    /// Unwinds: all 4 calls.
    #[test]
    fn update_music_fade_in_boundary() {
        let p = pair!(
            0x0028_f000,
            s07,
            f_0028f000__generated,
            a_update_music_fade_in
        );
        const SEEDS: u32 = 630;
        compare(p, SEEDS, &fade_in_fix);
        let ticks = |c: &mut Cpu| c.bus.read32(SYS + SYS_MUSIC_FADE_TICKS);
        let fading = |c: &mut Cpu| calls(c).len() == 4;
        reaches(
            p,
            SEEDS,
            &fade_in_fix,
            &[
                ("at the highest value at once", &|c| {
                    calls(c) == [MUSIC_GET_SONG_TAG, MUSIC_PLAYER_PATH_CMD_A]
                }),
                ("starts", &|c| fading(c) && ticks(c) == 1),
                ("stops at 800", &|c| fading(c) && ticks(c) == 800),
                ("stops at 1000", &|c| fading(c) && ticks(c) == 1000),
                ("stops at 1200", &|c| fading(c) && ticks(c) == 1200),
                ("negative", &|c| fading(c) && ticks(c) == 0x8000_0001),
            ],
        );
        unwinds(p, 24, &fade_in_fix, 4);
        // Both ways to the command: with a tag of 1, 2 or 3, and at the end of a step (below, at
        // and past the length).
        keeps_v0(p, SEEDS, &fade_in_fix, [MUSIC_PLAYER_PATH_CMD_A, 0]);
    }

    /// `updates` fade steps at rate `hz` from `start` ticks for a rider of `tier`: the ticks left
    /// behind and the last volume.
    fn fade(hz: u32, tier: u64, start: u32, updates: u32) -> (u32, u64) {
        let mut c = crate::difftest::fresh();
        let c = &mut *c;
        setup(c, 1, UPDATE_MUSIC_FADE_IN, &|_, _, _| {});
        answers(c, MUSIC_GET_SONG_TAG, 0);
        answers(c, GET_RIDER_RATING_TIER, tier);
        put32(c, SYS + SYS_MUSIC_FADE_STATE, 2);
        put32(c, SYS + SYS_MUSIC_FADE_TICKS, start);
        tick::set_for_test(c, hz);
        for _ in 0..updates {
            put32(c, FAKE_N, 0);
            c.g[A0][0] = sx(SYS);
            c.g[RA][0] = sx(crate::difftest::RA);
            c.g[SP][0] = sx(crate::difftest::SP);
            a_update_music_fade_in(c);
            assert_eq!(c.pc, crate::difftest::RA);
            assert_eq!(c.bus.read32(FAKE_N), 4);
        }
        let volume = c.bus.read64(JOURNAL + 3 * JOURNAL_ENTRY + 0x18);
        (c.bus.read32(SYS + SYS_MUSIC_FADE_TICKS), volume)
    }

    /// The music fades in over the same time at every rate: 800, 1000 or 1200 ticks at 60 Hz and
    /// `hz / 60` times as many above, with the same volume at the same time.
    #[test]
    fn update_music_fade_in_follows_the_rate() {
        for (tier, length) in [(0, 800), (1, 1000), (2, 1200)] {
            assert_eq!(fade(60, tier, 100_000, 1), (length, 0x7f), "60 Hz: length");
            for hz in [120u32, 240] {
                let q = hz / 60;
                assert_eq!(
                    fade(hz, tier, 100_000, 1),
                    (length * q, 0x7f),
                    "{hz} Hz: length"
                );
                assert_eq!(
                    fade(hz, tier, length * q - 1, 2),
                    (length * q, 0x7f),
                    "{hz} Hz: stops"
                );
                for t in [0u32, 100, length / 2] {
                    let (at60, volume) = fade(60, tier, t, 1);
                    assert_eq!(fade(hz, tier, t * q, 1).1, volume, "{hz} Hz: volume at {t}");
                    assert_eq!(
                        fade(hz, tier, t * q, q).0,
                        at60 * q,
                        "{hz} Hz: ticks from {t}"
                    );
                }
            }
        }
    }

    // --- SSXAudioSystem_StopBoostSound. ---------------------------------------------------------

    /// Seed % 4: the replay flag (1, only the upper word, 0, 0). Seed / 4 % 3 and / 12 % 3: the
    /// rider's two flags (0, 1, sign bit). Seed / 36 % 7: the users. The replay test may change
    /// all of these words before they are read, the stop call the number of users. One seed in
    /// four the sound manager pointer is the word that has just been counted down.
    fn stop_boost_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let replay = [1, 1 << 32, 0, 0][(seed % 4) as usize];
        answers(c, IS_REPLAY_PLAYING, replay);
        let human = [1, 0, 0x8000_0000][(seed / 4 % 3) as usize];
        let local = [1, 0, 0x8000_0000][(seed / 12 % 3) as usize];
        let users = [1, 2, 0, 100, 0xffff_ffff, 0x8000_0000, 0x8000_0001][(seed / 36 % 7) as usize];
        c.g[A0][0] = dirty(r, SYS);
        c.g[A1][0] = dirty(r, RIDERS);
        let by = IS_REPLAY_PLAYING;
        settles(c, r, by, RIDERS + RIDER_HUMAN, (human == 0) as u32, human);
        settles(c, r, by, RIDERS + RIDER_LOCAL, (local == 0) as u32, local);
        settles(c, r, by, SYS + SYS_BOOST_USERS, users ^ 3, users);
        let handle = r.next_u32();
        put32(c, SYS + SYS_BOOST_HANDLE, handle);
        let audio = if r.next_u32() % 4 == 0 {
            SYS + SYS_BOOST_USERS
        } else {
            AUDIO
        };
        put32(c, SYS + SYS_AUDIO, audio);
        let manager = r.next_u32();
        put32(c, AUDIO, manager);
        if r.next_u32() % 2 == 0 {
            stores(c, BANK_MONITOR_STOP_HANDLE, SYS + SYS_BOOST_USERS, 9);
        }
    }

    /// Branches: a replay; a rider that is not human, not local; users left (1, 99, and the wrap
    /// from the lowest word), none left (the sound stops), and below zero. Unwinds: both calls.
    #[test]
    fn stop_boost_sound_boundary() {
        let p = pair!(0x0029_92d8, s08, f_002992d8__generated, a_stop_boost_sound);
        const SEEDS: u32 = 504;
        compare(p, SEEDS, &stop_boost_fix);
        let users = |c: &mut Cpu| c.bus.read32(SYS + SYS_BOOST_USERS);
        reaches(
            p,
            SEEDS,
            &stop_boost_fix,
            &[
                ("replay", &|c| {
                    calls(c).len() == 1 && c.bus.read64(ANSWERS_BY_CALLEE + 8) != 0
                }),
                ("another rider", &|c| calls(c).len() == 1 && v0(c) == 0),
                ("users left", &|c| v0(c) == 99 && users(c) == 99),
                ("wrapped", &|c| {
                    v0(c) == 0x7fff_ffff && users(c) == 0x7fff_ffff
                }),
                ("stopped", &|c| calls(c).len() == 2 && users(c) == 0),
                ("below zero", &|c| v0(c) == u64::MAX && users(c) == 0),
            ],
        );
        unwinds(p, 72, &stop_boost_fix, 2);
        keeps_v0(p, SEEDS, &stop_boost_fix, [BANK_MONITOR_STOP_HANDLE, 0]);
    }

    // --- SSXAudioSystem_UpdateCountdownBeeps. ---------------------------------------------------

    /// Seed % 8: a replay (0), no mode manager (1), no limit (2), the option flag set (3), else the
    /// countdown runs. Seed / 8 % 16: the second it comes to. The conversion's answer is that
    /// second (plus whole hours) on top of the seconds raced, which the fixture computes from the
    /// ticks and the factor. The second seen last is the same on a third of the seeds.
    fn countdown_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const SECONDS: [i32; 16] = [10, 8, 6, 4, 3, 1, 9, 7, 5, 11, 12, 0, -1, 3599, 2, -3601];
        elf_image(c);
        let path = seed % 8;
        let second = SECONDS[(seed / 8 % 16) as usize];
        countdown_world(c, r, path, second);
    }

    fn countdown_world(c: &mut Cpu, r: &mut Rng, path: u32, second: i32) {
        c.g[A0][0] = dirty(r, SYS);
        let replay = if path == 0 { pick(r, &[1, 1 << 32]) } else { 0 };
        answers(c, IS_REPLAY_PLAYING, replay);
        let gp = fixture_gp(c);
        settles(c, r, IS_REPLAY_PLAYING, gp - GP_APP, APP_B, APP);
        put32(c, APP + APP_GAME_MODE_MAN, if path == 1 { 0 } else { MODE });
        let on = if path == 2 {
            0
        } else {
            pick(r, &[1, 0x8000_0000])
        };
        put32(c, MODE + MODE_TIME_LIMIT_ON, on);
        let options = if path == 3 {
            pick(r, &[0x200, 0xffff_ffff, 0x8000_0200])
        } else {
            pick(r, &[0, 0x100, 0x400, 0xffff_fdff])
        };
        put32(c, OPTION_FLAGS, options);

        // The factors: the game's own (1/60 both), or two different ones.
        let steps = pick(r, &[[0x3c88_8889, 0x3c88_8889], [0x3c08_8889, 0x3d08_8889]]);
        put32(c, gp - GP_RACE_TIME_STEP, steps[0]);
        put32(c, gp - GP_TIME_LIMIT_STEP, steps[1]);
        let raced = pick(r, &[0, 59, 60, 7321, 0xffff_ff00]);
        let answer = dirty(r, RACE);
        answers(c, GET_RACE_MAN, answer);
        settles(c, r, GET_RACE_MAN, RACE + RACE_TICKS, 1234, raced);
        let limit = pick(
            r,
            &[
                0,
                1,
                3600,
                0x7fff_ffff,
                0x8000_0000,
                0x8000_0101,
                0xffff_ffff,
            ],
        );
        settles(c, r, GET_RACE_MAN, MODE + MODE_TIME_LIMIT, 77, limit);
        let raced_seconds = (FpuF32::from_i32(raced as i32) * FpuF32(steps[0])).to_i32();
        let hours = if second > 0 { pick(r, &[0, 3600]) } else { 0 };
        let answer = second.wrapping_add(hours).wrapping_add(raced_seconds);
        let answer = dirty(r, answer as u32);
        answers(c, FIXUNSSFSI, answer);

        let last = if r.next_u32() % 3 == 0 {
            second as u32
        } else {
            pick(r, &[0, 2, 100, 0xffff_ffff])
        };
        settles(c, r, FIXUNSSFSI, SYS + SYS_COUNTDOWN_SECOND, last ^ 1, last);
        put32(c, SYS + SYS_AUDIO, AUDIO);
        let manager = r.next_u32();
        put32(c, AUDIO, manager);
        // The game's method pointer (the synthetic image has hash words there): no delta, not
        // virtual (index -1), `Audio_OnDelayedSound`.
        put32(c, BEEP_METHOD, 0xffff_0000);
        put32(c, BEEP_METHOD + 4, 0x0029_0018);
        // The gain call may change the sound manager (read before it) and the method pointer
        // (read after it).
        if r.next_u32() % 2 == 0 {
            stores(c, GET_CHANNEL_GAIN_PTR, AUDIO, !manager);
            let word = r.next_u32();
            stores(c, GET_CHANNEL_GAIN_PTR, BEEP_METHOD + 4 * (word & 1), word);
        }
    }

    /// Branches: a replay, no mode manager, no limit, the option flag; no seconds left (0, -1,
    /// and beyond the modulo below zero); the second unchanged below and from 11; 11 and up; 9, 7
    /// and 5; the beeps at 10, 8, 6 and 4..1; limits with and without the top bit. The method
    /// pointer is the game's own constant. Unwinds: all 5 calls.
    #[test]
    fn update_countdown_beeps_boundary() {
        let p = pair!(
            0x0029_cca8,
            s08,
            f_0029cca8__generated,
            a_update_countdown_beeps
        );
        const SEEDS: u32 = 768;
        compare(p, SEEDS, &countdown_fix);
        // What runs the old body outside the harness is live only (a replay has none).
        if crate::difftest::vectors::replay() {
            return;
        }
        let last = |c: &mut Cpu| c.bus.read32(SYS + SYS_COUNTDOWN_SECOND);
        let beeped = |c: &mut Cpu, second: u32| calls(c).len() == 5 && last(c) == second;
        // The game's method pointer: no delta, not virtual, `Audio_OnDelayedSound`.
        const ON_DELAYED_SOUND: u64 = 0x0029_0018_ffff_0000;
        let method = |c: &mut Cpu| c.bus.read64(JOURNAL + 4 * JOURNAL_ENTRY + 0x20);
        reaches(
            p,
            SEEDS,
            &countdown_fix,
            &[
                ("no mode manager", &|c| {
                    calls(c).len() == 1 && v0(c) == sx(APP)
                }),
                ("no limit", &|c| {
                    calls(c).len() == 1
                        && v0(c) == 0
                        && c.bus.read32(MODE + MODE_TIME_LIMIT_ON) == 0
                }),
                ("option flag", &|c| {
                    calls(c).len() == 1 && v0(c) == 1 && c.bus.read32(OPTION_FLAGS) & 0x200 != 0
                }),
                ("zero seconds", &|c| {
                    // No path but this one leaves both 0 and a second it did not come to.
                    calls(c).len() == 3 && v0(c) == 0 && [0, 2, 100].contains(&last(c))
                }),
                ("past the end", &|c| {
                    calls(c).len() == 3 && v0(c) == u64::MAX
                }),
                ("unchanged below 11", &|c| {
                    calls(c).len() == 3 && v0(c) == 1 && last(c) == 10
                }),
                ("unchanged from 11", &|c| {
                    calls(c).len() == 3 && v0(c) == 0 && last(c) == 11
                }),
                ("changed to 11", &|c| {
                    calls(c).len() == 3 && v0(c) == 10 && last(c) == 11
                }),
                ("quiet 9", &|c| {
                    calls(c).len() == 3 && v0(c) == 0 && last(c) == 9
                }),
                ("quiet 7", &|c| {
                    calls(c).len() == 3 && v0(c) == 0 && last(c) == 7
                }),
                ("quiet 5", &|c| {
                    calls(c).len() == 3 && v0(c) == 0 && last(c) == 5
                }),
                ("beep at 10", &|c| beeped(c, 10)),
                ("beep at 8", &|c| beeped(c, 8)),
                ("beep at 6", &|c| beeped(c, 6)),
                ("beep at 4", &|c| beeped(c, 4)),
                ("beep at 3", &|c| beeped(c, 3)),
                ("beep at 2", &|c| beeped(c, 2)),
                ("beep at 1", &|c| beeped(c, 1)),
                ("the game's method", &|c| {
                    calls(c).len() == 5 && method(c) == ON_DELAYED_SOUND
                }),
            ],
        );
        // A beep at 10 seconds, whatever was seen last.
        unwinds(
            p,
            8,
            &|c, r, _| {
                elf_image(c);
                countdown_world(c, r, 4, 10);
                stores(c, FIXUNSSFSI, SYS + SYS_COUNTDOWN_SECOND, 12);
            },
            5,
        );
    }

    // --- SpeechInstance_Update. -----------------------------------------------------------------

    /// Seed % 4: the ready answer (0, 1, only the upper word, 1). Seed / 4 % 3: the started mark
    /// (0, 1, sign bit). Seed / 12 % 3: the dequeue result (0, 1, only the upper word). The ready
    /// test may change the mark and the speech system pointer, the method and the service call
    /// the mark.
    fn speech_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let ready = [0, 1, 1 << 32, 1][(seed % 4) as usize];
        answers(c, SPEECH_IS_STREAM_READY, ready);
        let started = [0, 1, 0x8000_0000][(seed / 4 % 3) as usize];
        let built = [0, 1, 1 << 32][(seed / 12 % 3) as usize];
        answers(c, SPCH_DEQUEUE_CHANNEL, built);
        c.g[A0][0] = dirty(r, INSTANCE);
        let channel = pick(r, &[0, 3, 0x8000_0001]);
        c.g[A1][0] = dirty(r, channel);
        let by = SPEECH_IS_STREAM_READY;
        settles(
            c,
            r,
            by,
            INSTANCE + SPEECH_STARTED,
            (started == 0) as u32,
            started,
        );
        let at = fixture_gp(c) + GP_SPEECH_SYSTEM;
        settles(c, r, by, at, SPEECH_B, SPEECH);
        let delta = pick(r, &[0, 0x10, 0xfff8]);
        let target = pick(r, &[METHOD_A, METHOD_B]);
        vtable(c, VTABLE, SPEECH_SLOT_BEFORE_NEXT, delta, target);
        let target = pick(r, &[METHOD_A, METHOD_B]);
        vtable(c, VTABLE_B, SPEECH_SLOT_BEFORE_NEXT, 0x20, target);
        put32(c, SPEECH + SPEECH_VTABLE, VTABLE);
        put32(c, SPEECH_B + SPEECH_VTABLE, VTABLE_B);
        if r.next_u32() % 2 == 0 {
            for by in [SPCH_SERVICE_CHANNEL, METHOD_A, METHOD_B] {
                stores(c, by, INSTANCE + SPEECH_STARTED, 9);
            }
        }
    }

    /// Branches: not ready; ready and not started; ready and started, with nothing and with a
    /// sentence built. Unwinds: both and all 3 calls of the two ready paths.
    #[test]
    fn speech_instance_update_boundary() {
        let p = pair!(
            0x002a_fc88,
            s08,
            f_002afc88__generated,
            a_speech_instance_update
        );
        const SEEDS: u32 = 288;
        compare(p, SEEDS, &speech_fix);
        let started = |c: &mut Cpu| c.bus.read32(INSTANCE + SPEECH_STARTED);
        reaches(
            p,
            SEEDS,
            &speech_fix,
            &[
                ("not ready", &|c| calls(c).len() == 1 && started(c) == 1),
                ("serviced", &|c| {
                    calls(c) == [SPEECH_IS_STREAM_READY, SPCH_SERVICE_CHANNEL] && started(c) == 1
                }),
                ("nothing built", &|c| {
                    calls(c).len() == 3 && v0(c) == 0 && started(c) != 0
                }),
                ("sentence built", &|c| {
                    calls(c).len() == 3 && v0(c) != 0 && started(c) == 0
                }),
                ("method A", &|c| calls(c).contains(&METHOD_A)),
                ("method B", &|c| calls(c).contains(&METHOD_B)),
            ],
        );
        unwinds(p, 36, &speech_fix, 3);
    }
}
