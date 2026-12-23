//! `src/sound/ssxaudio.cpp`, native (cluster n20, list `list-n20-sound-ssxaudio-4`):
//! `SSXAudioSystem_LoadFrontEndAudio`, `_EnterGame`, `_ResetRaceSounds`, `_SetupChannelGains`,
//! `_LoadPlaylist` and `_RiderInitStub`.
//!
//! The audio system (`cSSXAudio`) and the game globals stay in guest RAM at their layout and
//! addresses because other areas still read them; every field is accessed through a named offset
//! below. Calls to every other function stay `gcall`/`gvcall` by address, so the call logs match
//! the generated bodies'.
//!
//! The two dispatcher-shaped bodies (`LoadFrontEndAudio`, `LoadPlaylist`) keep their guest
//! frame only for the legacy `IniParser` object and its string buffers; their loop state is Rust
//! locals. At a loop back edge the resumable state is spilled into the callee-saved registers the
//! generated body uses (`s3`; `s2`, `s4`, `s0` for `LoadPlaylist`) before delivering the event,
//! and the adapter accepts the loop-head PCs as resume entries, as `events.rs` describes. The
//! original callee-saved registers and return address are kept in the frame and restored at the
//! end.
//!
//! Floats: the only float values that reach `SetFadeMode` / `sprintf`-style calls or RAM are
//! bit patterns copied through memory or `f0 -> f12`; they are kept bit-exact, and the `0.5` /
//! `1.0` constants are their exact IEEE encodings. No FPU arithmetic runs here.
//!
//! Not reproduced on purpose: cycle charges, stack-frame saves, the FPU/register residue of void
//! bodies, event delivery inside structured loops beyond the old `event_due` back-edge check.
//! Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{gcall, gvcall, Unwound};
use crate::events::{deliver_event, deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ----------------------------------------------

const SETUP_CHANNEL_GAINS: u32 = 0x0028_8d18;
const SET_MODE: u32 = 0x0028_5be0;
const INI_CTOR: u32 = 0x002a_77f8;
const INI_DTOR: u32 = 0x002a_7890;
const INI_FIND_SECTION: u32 = 0x002a_7bf8;
const INI_FIND_SECTION_PREFIX: u32 = 0x002a_7c68;
const INI_SKIP_SECTION_HEADERS: u32 = 0x002a_7a20;
const INI_AT_SECTION_END: u32 = 0x002a_7f90;
const INI_READ_TOKEN: u32 = 0x002a_7da0;
const INI_GET_STRING: u32 = 0x002a_7ff8;
const STRCPY: u32 = 0x0041_66f4;
const STRCASECMP: u32 = 0x0041_aa88;
const STRCMP: u32 = 0x0041_65a8;
const SPRINTF: u32 = 0x0041_7828;
const SND_BANK_MAN_LOAD_BANK: u32 = 0x0028_bc58;
const SET_FADE_MODE: u32 = 0x0028_7f00;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const MUSIC_PLAYER_SET_SONG_TAG: u32 = 0x002b_49c0;
const MUSIC_PLAYER_GET_SONG_TAG: u32 = 0x002b_49e0;
const MUSIC_PLAYER_CLEAR_PLAYLIST: u32 = 0x002b_3eb0;
const MUSIC_PLAYER_ENABLE_SONG_BY_NAME: u32 = 0x002b_3ee8;
const MUSIC_PLAYER_EMPTY_PLAYLIST_HOOK: u32 = 0x002b_4060;
const RESUME_GAME_AUDIO: u32 = 0x0028_9bb8;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const GET_RACE_MAN: u32 = 0x0028_b1d8;
const RIDER_GET_CHARACTER: u32 = 0x0012_3128;
const REWARD_ENABLED_SONGS: u32 = 0x0015_8750;
const REWARD_AUDIO_SETTING: u32 = 0x0015_8700;
const SET_MUSIC_MODE: u32 = 0x0028_bf78;
const SET_REQUEST_PLAYLIST: u32 = 0x0028_c2d0;
const SELECT_RANDOM_SONG: u32 = 0x0028_d488;
const PLAY_MUSIC: u32 = 0x0028_cf98;
const CLEAR_RIDER_AIR_FLAGS: u32 = 0x0029_48a0;
const WORLD_PAINTER_QUERY_CREATE: u32 = 0x002c_0a58;
const NEW_PLAYER_FLAG_CLEAR: u32 = 0x0014_5d38;
const RESET_MUSIC_STATE: u32 = 0x0028_df08;
const ENTER_GAME_INIT: u32 = 0x0028_6e20;
const SCHEDULE_INTRO_MUSIC: u32 = 0x002a_4a78;
const STOP_TRICK_METER_SOUND: u32 = 0x0029_b3c0;
const WORLD_TRIGGER_RESET_PLAYED_LIST: u32 = 0x002b_6900;
const STOP_WIPEOUT_LOOP: u32 = 0x0029_6e20;
const STOP_WIPEOUT_LOOP2: u32 = 0x0029_7438;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const GET_CHANNEL_VOLUME: u32 = 0x0028_7920;
const SET_CHANNEL_VOLUME: u32 = 0x0028_7700;

// --- Guest state offsets. ---------------------------------------------------------------------

/// Game globals addressed through `gp` (`GAME_GP`).
const GP_INI_FE_PATH: u32 = 0x464;
const GP_INI_PLAYLIST_PATH: u32 = 0x46c;
const GP_WORLD: u32 = 0x848;
const GP_PLAYED_LIST: u32 = 0x21e4;

/// `cSSXAudio` fields.
const AUD_MUSIC: u32 = 0x118;
const AUD_RADIO_MODE: u32 = 0x6090;
const AUD_SONG_ID: u32 = 0x530;
const AUD_SONG_ID_2: u32 = 0x608c;
const AUD_MUSIC_GAIN_HOOK: u32 = 0x5558;

/// `SSXAudioSystem_EnterGame` fields.
const AUD_PAINTER_MUSIC_1: u32 = 0x625c;
const AUD_PAINTER_MUSIC_2: u32 = 0x6260;
const AUD_PAINTER_AMBIENCE_1: u32 = 0x5fa0;
const AUD_PAINTER_AMBIENCE_2: u32 = 0x5fa4;
const AUD_PAINTER_MIX_1: u32 = 0x6c80;
const AUD_PAINTER_MIX_2: u32 = 0x6c84;
const AUD_INTRO_FLAGS: u32 = 0x579c;
const AUD_INTRO_FLAG_COUNT: i64 = 23;
const AUD_DUCK_CUR: u32 = 0x6264;
const AUD_DUCK_TARGET: u32 = 0x6268;
const AUD_FADE_CUR: u32 = 0x626c;
const AUD_FADE_STEP: u32 = 0x6270;
const AUD_FADE_TARGET: u32 = 0x6274;
const AUD_FADE_MODE: u32 = 0x5fc0;
const AUD_FADE_TIME: u32 = 0x5fc4;
const AUD_FADE_AUX: u32 = 0x6288;
const AUD_CHANNEL_GAIN_SET_IDX: u32 = 0x6290;

/// `SSXAudioSystem_ResetRaceSounds` fields.
const AUD_STREAM_SYS: u32 = 0x118;
const AUD_WIPEOUT_FADE_COUNT: u32 = 0x59e4;
const AUD_WIPEOUT_FADE_HANDLE: u32 = 0x59e0;
const AUD_MONITOR_FADE_CUR: u32 = 0x6074;
const AUD_MONITOR_FADE_AUX: u32 = 0x6078;

/// `SSXAudioSystem_LoadPlaylist` fields.
const AUD_PLAYLIST_NAMES: u32 = 0x60a4;
const AUD_PLAYLIST_INDEX: u32 = 0x6238;
const AUD_PLAYLIST_ACTIVE: u32 = 0x510;

/// Game byte `0x0053_5c11 + 0x49` relative to `0x0053_0000` (the `0x530000 + 0x5bc8` base).
const GAME_AUDIO_STATE: u32 = 0x0053_5c11;

/// `Rider`/`RaceMan`/`World` field offsets read by `EnterGame` and `ResetRaceSounds`.
const RIDER_VTABLE2: u32 = 0x6c0;
const RIDER_VTABLE2_SLOT: u32 = 7;
const WORLD_MODULE: u32 = 0x84;
const UI_PAINTER: u32 = 0x8;

/// Constants the `LoadFrontEndAudio` body passes to `IniParser_GetString` / `SND_BANK_MAN_LOAD_BANK`.
const LFE_SECTION_GLOBAL: u32 = 0x004a_3570;
const LFE_SECTION_FE: u32 = 0x004a_3578;
const LFE_KEY_BASE: u32 = 0x0048_28c0;
const LFE_KEY_MAIN: u32 = 0x004a_3580;
const LFE_SPRINTF_A1: u32 = 0x004a_3588;
const LFE_SPRINTF_A2: u32 = 0x004a_3590;
const LFE_GAIN_PTR_KEY: u32 = 0x4a0000 + 0x3598;
const LFE_SONG_TAG: u32 = 0x12d;
const LFE_CHANNEL_GAIN_IDX: u32 = 0xc;
const LFE_FRAME: u32 = 0xa20;
const LFE_SAVE_S3: u32 = 0x9e0;
const LFE_SAVE_RA: u32 = 0x9b0;
#[allow(dead_code)]
const LFE_ENTRY: u32 = 0x0028_5fb0;
const LFE_BODY1: u32 = 0x0028_6028;
const LFE_BODY2: u32 = 0x0028_6088;
#[allow(dead_code)]
const LFE_END: u32 = 0x0028_61cc;

const LPLAY_SECTION_SONG: u32 = 0x004a_3608;
const LPLAY_FRAME: u32 = 0x8b0;
const LPLAY_SAVE_RA: u32 = 0x850;
const LPLAY_SAVE_S4: u32 = 0x860;
const LPLAY_SAVE_S2: u32 = 0x880;
const LPLAY_SAVE_S0: u32 = 0x8a0;
#[allow(dead_code)]
const LPLAY_ENTRY: u32 = 0x0028_9520;
const LPLAY_BODY1: u32 = 0x0028_9588;
const LPLAY_SEARCH: u32 = 0x0028_95e8;
#[allow(dead_code)]
const LPLAY_END: u32 = 0x0028_9650;
const LPLAY_STRING_SIZE: u32 = 0x100;
const LPLAY_NAME_STRIDE: u32 = 20;
const LPLAY_NAME_COUNT: i64 = 20;

const ENTER_GAME_HIDDEN_LOOP: u32 = 0x0028_69e8;
const RESET_RACE_LOOP: u32 = 0x0028_7218;
const SONGBANK_TAG_PLAYING: u32 = 0x191;
const PLAY_MUSIC_MAIN_TAG: u32 = 0x24;

// --- Helpers. ----------------------------------------------------------------------------------

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rd64(c: &mut Cpu, a: u32) -> u64 {
    c.ld(a)
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn wr64(c: &mut Cpu, a: u32, v: u64) {
    c.sd(a, v);
}

fn open_frame(c: &mut Cpu, size: u32) -> u32 {
    let base = (c.g[SP][0] as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    base
}

fn close_frame(c: &mut Cpu, base: u32, size: u32) {
    c.g[SP][0] = sx(base.wrapping_add(size));
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SSXAudioSystem_SetupChannelGains (0x288d18). ----------------------------------------------

/// `void SSXAudioSystem_SetupChannelGains(SSXAudioSystem* self, int mode)` (0x288d18): fill the
/// per-kind scaling globals at `gp+0x414..0x460` (mode 0: all 1.0 except the character speech
/// entry at `gp+0x41c`; mode 1: the tuned in-race mix; other modes leave them), then re-apply
/// every channel's volume: `SetChannelVolume(self, ch, GetChannelVolume(self, ch))` for ch 0..10.
pub fn ssx_audio_system_setup_channel_gains(c: &mut Cpu, this: u32, mode: u64) -> R<()> {
    let g = gp(c);
    if mode == 0 {
        wr32(c, g.wrapping_add(0x460), 0x3f80_0000);
        let speech = rd32(c, g.wrapping_sub(0x4610));
        wr32(c, g.wrapping_add(0x41c), speech);
        for off in [
            0x414u32, 0x418, 0x420, 0x424, 0x428, 0x42c, 0x430, 0x434, 0x438, 0x43c, 0x440, 0x444,
            0x448, 0x44c, 0x450, 0x454, 0x458, 0x45c,
        ] {
            wr32(c, g.wrapping_add(off), 0x3f80_0000);
        }
    } else if mode == 1 {
        let v1 = rd32(c, g.wrapping_sub(0x460c));
        let v0 = rd32(c, g.wrapping_sub(0x4608));
        let one = 0x3f80_0000;
        let three_quarter = 0x3f40_0000;
        let v3 = rd32(c, g.wrapping_sub(0x4604));
        let v4 = rd32(c, g.wrapping_sub(0x4600));
        let half = 0x3f00_0000;
        let v7 = rd32(c, g.wrapping_sub(0x45fc));
        let v8 = rd32(c, g.wrapping_sub(0x45f8));
        let stores: [(u32, u32); 20] = [
            (0x420, v3),
            (0x424, v4),
            (0x430, half),
            (0x438, three_quarter),
            (0x44c, v0),
            (0x450, v7),
            (0x454, v1),
            (0x45c, one),
            (0x460, v8),
            (0x414, v0),
            (0x418, one),
            (0x41c, v0),
            (0x428, three_quarter),
            (0x42c, v0),
            (0x434, three_quarter),
            (0x43c, v1),
            (0x440, v1),
            (0x444, v1),
            (0x448, v1),
            (0x458, one),
        ];
        for (off, v) in stores {
            wr32(c, g.wrapping_add(off), v);
        }
    }
    for ch in 0..=10u32 {
        gcall(c, GET_CHANNEL_VOLUME, [this, ch])?;
        c.f[12] = c.f[0];
        gcall(c, SET_CHANNEL_VOLUME, [this, ch])?;
    }
    Ok(())
}

fn a_ssx_audio_system_setup_channel_gains(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_setup_channel_gains(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

// --- SSXAudioSystem_EnterGame (0x2867e8). ------------------------------------------------------

/// `void SSXAudioSystem_EnterGame(SSXAudioSystem* this)` (0x2867e8): set the music mode and
/// request playlist from the reward interface, select/play a song unless tag 401 is playing,
/// clear the rider air flags, create the six world-painter queries, reset the fade/duck fields,
/// fill the 23 "first time on track" flags when game audio state is 0, then reset the music
/// state, run `EnterGameInit` and schedule the intro music.
pub fn ssx_audio_system_enter_game(c: &mut Cpu, this: u32) -> R<()> {
    let instance = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let reward = gcall(c, BE_GET_INTERFACE, [instance, 0xd])?;
    let race_man = gcall(c, GET_RACE_MAN, NO_ARGS)?;
    let rider = c.read_object::<Ai, _>(race_man, |a| a.riders[0]);
    let character = gcall(c, RIDER_GET_CHARACTER, [rider])?;
    let playlist = gcall(c, REWARD_ENABLED_SONGS, [reward, 0, character])?;
    let audio_setting = gcall(c, REWARD_AUDIO_SETTING, [reward, 0, character])?;
    gcall(c, SET_MUSIC_MODE, [this, audio_setting])?;
    gcall(c, SET_REQUEST_PLAYLIST, [this, playlist])?;

    let song = rd32(c, this.wrapping_add(AUD_SONG_ID));
    let mut play_main = true;
    if song != 0 {
        let tag = gcall(c, MUSIC_PLAYER_GET_SONG_TAG, [this.wrapping_add(AUD_MUSIC)])?;
        if tag == SONGBANK_TAG_PLAYING {
            play_main = false;
        } else {
            // select a random song below
        }
    }
    let already_playing = song != 0 && play_main == false;
    if !already_playing {
        // `b_2868dc`: select a random song, read the audio state byte, then either the
        // default tag 0 ("no music") or the main theme tag 0x24.
        gcall(c, SELECT_RANDOM_SONG, [this])?;
        let instance2 = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
        gcall(c, BE_GET_INTERFACE, [instance2, 0])?;
        let state = c.lb(GAME_AUDIO_STATE);
        if state == 0 {
            gcall(c, PLAY_MUSIC, [this, 0, 0, 0xffff_ffff, 0])?;
            play_main = false;
        }
    }
    if play_main {
        gcall(
            c,
            PLAY_MUSIC,
            [this, PLAY_MUSIC_MAIN_TAG, 0, 0xffff_ffff, 0],
        )?;
    }

    // `b_286a44`.
    gcall(c, CLEAR_RIDER_AIR_FLAGS, [this])?;
    let g = gp(c);
    let key_music = g.wrapping_add(0x2178);
    let key_ambience = g.wrapping_add(0x2188);
    let key_mix = g.wrapping_add(0x2180);
    let world = rd32(c, g.wrapping_sub(GP_WORLD));
    let module = rd32(c, world.wrapping_add(WORLD_MODULE));
    let ui = c.read_object::<GameModule, _>(module, |g| g.world);
    let painter = rd32(c, ui.wrapping_add(UI_PAINTER));

    let q1 = gcall(c, WORLD_PAINTER_QUERY_CREATE, [painter, key_music])?;
    wr32(c, this.wrapping_add(AUD_PAINTER_MUSIC_1), q1);
    let q2 = gcall(c, WORLD_PAINTER_QUERY_CREATE, [painter, key_music])?;
    wr32(c, this.wrapping_add(AUD_PAINTER_MUSIC_2), q2);
    let q3 = gcall(c, WORLD_PAINTER_QUERY_CREATE, [painter, key_ambience])?;
    wr32(c, this.wrapping_add(AUD_PAINTER_AMBIENCE_1), q3);
    let q4 = gcall(c, WORLD_PAINTER_QUERY_CREATE, [painter, key_ambience])?;
    wr32(c, this.wrapping_add(AUD_PAINTER_AMBIENCE_2), q4);
    let q5 = gcall(c, WORLD_PAINTER_QUERY_CREATE, [painter, key_mix])?;
    wr32(c, this.wrapping_add(AUD_PAINTER_MIX_1), q5);
    let q6 = gcall(c, WORLD_PAINTER_QUERY_CREATE, [painter, key_mix])?;

    wr32(c, this.wrapping_add(AUD_FADE_CUR), 0);
    wr32(c, this.wrapping_add(AUD_FADE_TARGET), 0);
    wr32(c, this.wrapping_add(AUD_FADE_TIME), 0);
    c.sb(this.wrapping_add(AUD_FADE_MODE), 0x32);
    wr32(c, this.wrapping_add(AUD_DUCK_TARGET), 0xffff_ffff);
    wr32(c, this.wrapping_add(AUD_FADE_STEP), 1);
    wr32(c, this.wrapping_add(AUD_DUCK_CUR), 0xffff_ffff);
    c.f[12] = 0x3f00_0000;
    c.f[13] = 0x3f80_0000;
    wr32(c, this.wrapping_add(AUD_PAINTER_MIX_2), q6);
    gcall(c, SET_FADE_MODE, [this, 3])?;
    wr32(c, this.wrapping_add(AUD_FADE_AUX), 0);

    let instance3 = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    gcall(c, BE_GET_INTERFACE, [instance3, 0])?;
    let state = c.lb(GAME_AUDIO_STATE);
    if state == 0 {
        let mut idx = 0u32;
        loop {
            let i = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
            let flag_iface = gcall(c, BE_GET_INTERFACE, [i, 1])?;
            let race_man = gcall(c, GET_RACE_MAN, NO_ARGS)?;
            let obj = c.read_object::<Ai, _>(race_man, |a| a.riders[0]);
            let value = gvcall(
                c,
                obj.wrapping_add(RIDER_VTABLE2),
                0,
                RIDER_VTABLE2_SLOT,
                &[],
            )?;
            let flag = gcall(c, NEW_PLAYER_FLAG_CLEAR, [flag_iface, value, idx])?;
            wr32(
                c,
                this.wrapping_add(AUD_INTRO_FLAGS)
                    .wrapping_add(idx.wrapping_mul(4)),
                flag,
            );
            idx = idx.wrapping_add(1);
            if (sx(idx) as i64) < AUD_INTRO_FLAG_COUNT {
                if event_due(c) {
                    deliver_event_here(c, ENTER_GAME_HIDDEN_LOOP);
                }
                continue;
            }
            break;
        }
    }

    gcall(c, RESET_MUSIC_STATE, [this])?;
    gcall(c, ENTER_GAME_INIT, [this])?;
    gcall(c, SCHEDULE_INTRO_MUSIC, [this])?;
    Ok(())
}

fn a_ssx_audio_system_enter_game(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_enter_game(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- SSXAudioSystem_ResetRaceSounds (0x2871b0). -----------------------------------------------

/// `Ai.riders[idx]`; an index past the table is a state the game never reaches.
fn ai_rider(c: &mut Cpu, ai: u32, idx: u32) -> R<u32> {
    let riders = c.read_object::<Ai, _>(ai, |a| a.riders);
    match riders.get(idx as usize) {
        Some(&r) => Ok(r),
        None => {
            (c.hooks.fatal)(
                c,
                0x0028_71b0,
                "SSXAudioSystem_ResetRaceSounds: rider index past the AI table",
            );
            Err(Unwound)
        }
    }
}

/// `void SSXAudioSystem_ResetRaceSounds(SSXAudioSystem* self)` (0x2871b0): clear the rider air
/// flags, stop the trick-meter sound, duck to the stream (`SetFadeMode(3, 0.5, 1.0)`), reset the
/// world trigger played list, stop the two wipeout loops for each race-manager entry, then
/// reset the monitor fade fields and stop its handle when the fade count is positive.
pub fn ssx_audio_system_reset_race_sounds(c: &mut Cpu, this: u32) -> R<()> {
    gcall(c, CLEAR_RIDER_AIR_FLAGS, [this])?;
    gcall(c, STOP_TRICK_METER_SOUND, [this, 0])?;
    c.f[13] = 0x3f80_0000;
    c.f[12] = 0x3f00_0000;
    gcall(c, SET_FADE_MODE, [this, 3])?;
    let played = rd32(c, gp(c).wrapping_add(GP_PLAYED_LIST));
    gcall(c, WORLD_TRIGGER_RESET_PLAYED_LIST, [played])?;

    let race_man = gcall(c, GET_RACE_MAN, NO_ARGS)?;
    let count = c.read_object::<Ai, _>(race_man, |a| a.riders_allocated) as i64;
    if count > 0 {
        let mut idx = 0i64;
        loop {
            let rm = gcall(c, GET_RACE_MAN, NO_ARGS)?;
            let rider = ai_rider(c, rm, idx as u32)?;
            gcall(c, STOP_WIPEOUT_LOOP, [this, rider])?;
            let rm = gcall(c, GET_RACE_MAN, NO_ARGS)?;
            let rider = ai_rider(c, rm, idx as u32)?;
            gcall(c, STOP_WIPEOUT_LOOP2, [this, rider])?;
            idx += 1;
            if idx < count {
                if event_due(c) {
                    deliver_event_here(c, RESET_RACE_LOOP);
                }
                continue;
            }
            break;
        }
    }

    let fade_count = c.lw(this.wrapping_add(AUD_WIPEOUT_FADE_COUNT)) as i64;
    wr32(c, this.wrapping_add(AUD_MONITOR_FADE_CUR), 0);
    wr32(c, this.wrapping_add(AUD_MONITOR_FADE_AUX), 0);
    if fade_count > 0 {
        let root = rd32(c, this.wrapping_add(AUD_STREAM_SYS));
        let monitor = rd32(c, root).wrapping_add(0x1d8);
        let handle = rd32(c, this.wrapping_add(AUD_WIPEOUT_FADE_HANDLE));
        c.f[12] = rd32(c, this.wrapping_add(AUD_MONITOR_FADE_CUR));
        gcall(c, BANK_MONITOR_STOP_HANDLE, [monitor, handle, 1])?;
        wr32(c, this.wrapping_add(AUD_WIPEOUT_FADE_COUNT), 0);
    }
    Ok(())
}

fn a_ssx_audio_system_reset_race_sounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_reset_race_sounds(c, arg(c, 0));
    done_void(c, ra, r);
}

// --- SSXAudioSystem_LoadFrontEndAudio (0x285fb0). ---------------------------------------------

fn lfe_spill(c: &mut Cpu, this: u32) {
    // Resume interface: the generated body keeps `this` in s3 across the loop.
    c.g[S3][0] = sx(this);
}

fn lfe_close(c: &mut Cpu, local: u32, r: R<()>) -> R<()> {
    if r.is_ok() {
        c.g[S3][0] = rd64(c, local.wrapping_add(LFE_SAVE_S3));
        let ra = rd64(c, local.wrapping_add(LFE_SAVE_RA));
        c.g[RA][0] = ra;
        close_frame(c, local, LFE_FRAME);
        c.pc = ra as u32;
    }
    r
}

fn lfe_loop1(c: &mut Cpu, this: u32, local: u32, mut in_body: bool) -> R<()> {
    loop {
        if !in_body {
            let ended = gcall(c, INI_AT_SECTION_END, [local])? != 0;
            let _ = rd32(c, local.wrapping_add(4));
            if ended {
                return Ok(());
            }
            if event_due(c) {
                lfe_spill(c, this);
                if deliver_event(c, LFE_BODY1) {
                    return Err(Unwound);
                }
            }
        } else {
            in_body = false;
        }
        gcall(c, INI_READ_TOKEN, [local])?;
        gcall(
            c,
            INI_GET_STRING,
            [local, LFE_KEY_BASE, local.wrapping_add(0x810)],
        )?;
    }
}

fn lfe_loop2(c: &mut Cpu, this: u32, local: u32, mut in_body: bool) -> R<()> {
    loop {
        if !in_body {
            let ended = gcall(c, INI_AT_SECTION_END, [local])? != 0;
            if ended {
                return Ok(());
            }
            if event_due(c) {
                lfe_spill(c, this);
                if deliver_event(c, LFE_BODY2) {
                    return Err(Unwound);
                }
            }
        } else {
            in_body = false;
        }
        let token = gcall(c, INI_READ_TOKEN, [local])?;
        gcall(
            c,
            INI_GET_STRING,
            [local, LFE_KEY_BASE, local.wrapping_add(0x890)],
        )?;
        let cmp = gcall(c, STRCASECMP, [token, LFE_KEY_MAIN])?;
        if cmp == 0 {
            gcall(
                c,
                INI_GET_STRING,
                [local, LFE_KEY_MAIN, local.wrapping_add(0x910)],
            )?;
            gcall(
                c,
                SPRINTF,
                [
                    local.wrapping_add(0x970),
                    LFE_SPRINTF_A1,
                    LFE_SPRINTF_A2,
                    local.wrapping_add(0x890),
                    local.wrapping_add(0x910),
                ],
            )?;
            let music = rd32(c, this.wrapping_add(AUD_MUSIC));
            let bank_man = rd32(c, music);
            gcall(
                c,
                SND_BANK_MAN_LOAD_BANK,
                [bank_man, 0, local.wrapping_add(0x970), 0],
            )?;
        }
    }
}

fn lfe_loop2_entry_after_loop1(c: &mut Cpu, this: u32, local: u32) -> R<()> {
    let section = rd32(c, local.wrapping_add(4));
    wr32(c, local.wrapping_add(8), section);
    let found = gcall(c, INI_FIND_SECTION, [local, LFE_SECTION_FE])?;
    if found != 0 {
        gcall(
            c,
            STRCPY,
            [local.wrapping_add(0x890), local.wrapping_add(0x810)],
        )?;
        lfe_loop2(c, this, local, false)?;
    }
    lfe_tail(c, this, local)
}

fn lfe_tail(c: &mut Cpu, this: u32, local: u32) -> R<()> {
    let location = this.wrapping_add(AUD_MUSIC);
    c.f[12] = 0x3f00_0000;
    c.f[13] = 0x3f80_0000;
    gcall(c, SET_FADE_MODE, [this, 3])?;
    let hook = rd32(c, this.wrapping_add(AUD_MUSIC_GAIN_HOOK));
    let delta = c.lh(hook.wrapping_add(0x10)) as u32;
    let gain_this = location.wrapping_add(delta);
    let gain = gcall(c, GET_CHANNEL_GAIN_PTR, [this, 1, 0])?;
    let target = rd32(c, hook.wrapping_add(0x14));
    gcall(
        c,
        target,
        [gain_this, LFE_GAIN_PTR_KEY, LFE_CHANNEL_GAIN_IDX, gain, 1],
    )?;
    gcall(c, MUSIC_PLAYER_SET_SONG_TAG, [location, LFE_SONG_TAG])?;
    let radio = rd32(c, this.wrapping_add(AUD_SONG_ID_2));
    wr32(c, this.wrapping_add(AUD_CHANNEL_GAIN_SET_IDX), 0xa);
    wr32(c, this.wrapping_add(AUD_RADIO_MODE), radio);
    gcall(c, RESUME_GAME_AUDIO, [this])?;
    gcall(c, INI_DTOR, [local, 2])?;
    Ok(())
}

fn lfe_flow(c: &mut Cpu, this: u32, local: u32, resume: Option<u32>) -> R<()> {
    match resume {
        None => {
            gcall(c, SETUP_CHANNEL_GAINS, [this, 0])?;
            gcall(c, SET_MODE, [this, 1])?;
            let path = rd32(c, gp(c).wrapping_add(GP_INI_FE_PATH));
            gcall(c, INI_CTOR, [local, path, LPLAY_STRING_SIZE])?;
            let size = rd32(c, local.wrapping_add(4));
            wr32(c, local.wrapping_add(8), size);
            let found = gcall(c, INI_FIND_SECTION, [local, LFE_SECTION_GLOBAL])?;
            let _ = rd32(c, local.wrapping_add(4));
            if found != 0 {
                lfe_loop1(c, this, local, false)?;
            }
            lfe_loop2_entry_after_loop1(c, this, local)
        }
        Some(LFE_BODY1) => {
            lfe_loop1(c, this, local, true)?;
            lfe_loop2_entry_after_loop1(c, this, local)
        }
        Some(LFE_BODY2) => {
            lfe_loop2(c, this, local, true)?;
            lfe_tail(c, this, local)
        }
        Some(_) => Ok(()),
    }
}

/// `void SSXAudioSystem_LoadFrontEndAudio(SSXAudioSystem* this)` (0x285fb0): set up the channel
/// gains and audio mode 1, open the audio ini, scan `GLOBAL` for `BASEPATH` into the string
/// buffer, scan `FE` for `MAIN` keys, format and load each bank, then duck to the stream, set
/// the channel gain through the music system's vtable entry, send tag 301, store channel-gain
/// index 10 and the radio mode, resume the audio and destroy the parser.
pub fn ssx_audio_system_load_front_end_audio(c: &mut Cpu, this: u32, ra: u64) -> R<()> {
    let local = open_frame(c, LFE_FRAME);
    c.sd(local.wrapping_add(LFE_SAVE_RA), ra);
    c.sd(local.wrapping_add(LFE_SAVE_S3), c.g[S3][0]);
    let r = lfe_flow(c, this, local, None);
    lfe_close(c, local, r)
}

#[allow(dead_code)]
fn ssx_audio_system_load_front_end_audio_resume(
    c: &mut Cpu,
    pc: u32,
    this: u32,
    local: u32,
) -> R<()> {
    let r = lfe_flow(c, this, local, Some(pc));
    lfe_close(c, local, r)
}

#[allow(dead_code)]
fn a_ssx_audio_system_load_front_end_audio(c: &mut Cpu) {
    if c.pc == LFE_ENTRY {
        let ra = c.g[RA][0];
        let _ = ssx_audio_system_load_front_end_audio(c, arg(c, 0), ra);
    } else {
        let pc = c.pc;
        match pc {
            LFE_BODY1 | LFE_BODY2 => {
                let this = c.g[S3][0] as u32;
                let local = c.g[SP][0] as u32;
                let _ = ssx_audio_system_load_front_end_audio_resume(c, pc, this, local);
            }
            _ => c.jump_out(pc, LFE_ENTRY, LFE_END),
        }
    }
}

// --- SSXAudioSystem_LoadPlaylist (0x289520). ---------------------------------------------------

fn lplay_spill(c: &mut Cpu, this: u32, name: u32, index: Option<u32>) {
    c.g[S2][0] = sx(this);
    c.g[S4][0] = sx(name);
    if let Some(i) = index {
        c.g[S0][0] = sx(i);
    }
}

fn lplay_close(c: &mut Cpu, local: u32, r: R<()>) -> R<()> {
    if r.is_ok() {
        c.g[S0][0] = rd64(c, local.wrapping_add(LPLAY_SAVE_S0));
        c.g[S2][0] = rd64(c, local.wrapping_add(LPLAY_SAVE_S2));
        c.g[S4][0] = rd64(c, local.wrapping_add(LPLAY_SAVE_S4));
        let ra = rd64(c, local.wrapping_add(LPLAY_SAVE_RA));
        c.g[RA][0] = ra;
        close_frame(c, local, LPLAY_FRAME);
        c.pc = ra as u32;
    }
    r
}

fn lplay_loop1(c: &mut Cpu, this: u32, name: u32, local: u32, mut in_body: bool) -> R<()> {
    loop {
        if !in_body {
            let ended = gcall(c, INI_AT_SECTION_END, [local])? != 0;
            if ended {
                return Ok(());
            }
            if event_due(c) {
                lplay_spill(c, this, name, None);
                if deliver_event(c, LPLAY_BODY1) {
                    return Err(Unwound);
                }
            }
        } else {
            in_body = false;
        }
        let token = gcall(c, INI_READ_TOKEN, [local])?;
        let cmp = gcall(c, STRCASECMP, [LPLAY_SECTION_SONG, token])?;
        if cmp == 0 {
            let buffer = local.wrapping_add(0x810);
            gcall(c, INI_GET_STRING, [local, LPLAY_SECTION_SONG, buffer])?;
            gcall(
                c,
                MUSIC_PLAYER_ENABLE_SONG_BY_NAME,
                [this.wrapping_add(AUD_MUSIC), buffer],
            )?;
        }
    }
}

fn lplay_search(c: &mut Cpu, this: u32, name: u32, local: u32, mut idx: u32) -> R<()> {
    loop {
        let _ = local;
        if !((sx(idx) as i64) < LPLAY_NAME_COUNT) {
            return Ok(());
        }
        let entry = this
            .wrapping_add(AUD_PLAYLIST_NAMES)
            .wrapping_add(idx.wrapping_mul(LPLAY_NAME_STRIDE));
        let cmp = gcall(c, STRCMP, [entry, name])?;
        if cmp == 0 {
            wr32(c, this.wrapping_add(AUD_PLAYLIST_INDEX), idx);
            return Ok(());
        }
        idx = idx.wrapping_add(1);
        if event_due(c) {
            lplay_spill(c, this, name, Some(idx));
            if deliver_event(c, LPLAY_SEARCH) {
                return Err(Unwound);
            }
        }
    }
}

fn lplay_tail(c: &mut Cpu, this: u32, local: u32) -> R<()> {
    gcall(
        c,
        MUSIC_PLAYER_EMPTY_PLAYLIST_HOOK,
        [this.wrapping_add(AUD_MUSIC)],
    )?;
    let active = rd64(c, this.wrapping_add(AUD_PLAYLIST_ACTIVE));
    wr64(c, this.wrapping_add(AUD_PLAYLIST_ACTIVE + 8), active);
    gcall(c, INI_DTOR, [local, 2])?;
    Ok(())
}

fn lplay_flow(
    c: &mut Cpu,
    this: u32,
    name: u32,
    local: u32,
    resume: Option<u32>,
    resume_index: u32,
) -> R<()> {
    match resume {
        None => {
            gcall(
                c,
                MUSIC_PLAYER_CLEAR_PLAYLIST,
                [this.wrapping_add(AUD_MUSIC)],
            )?;
            let path = rd32(c, gp(c).wrapping_add(GP_INI_PLAYLIST_PATH));
            gcall(c, INI_CTOR, [local, path, LPLAY_STRING_SIZE])?;
            let found = gcall(c, INI_FIND_SECTION_PREFIX, [local, name])?;
            if found != 0 {
                gcall(c, INI_SKIP_SECTION_HEADERS, [local])?;
                lplay_loop1(c, this, name, local, false)?;
            }
            wr32(c, this.wrapping_add(AUD_PLAYLIST_INDEX), 20);
            lplay_search(c, this, name, local, 0)?;
            lplay_tail(c, this, local)
        }
        Some(LPLAY_BODY1) => {
            lplay_loop1(c, this, name, local, true)?;
            wr32(c, this.wrapping_add(AUD_PLAYLIST_INDEX), 20);
            lplay_search(c, this, name, local, 0)?;
            lplay_tail(c, this, local)
        }
        Some(LPLAY_SEARCH) => {
            lplay_search(c, this, name, local, resume_index)?;
            lplay_tail(c, this, local)
        }
        Some(_) => Ok(()),
    }
}

/// `void SSXAudioSystem_LoadPlaylist(SSXAudioSystem* this, const char* name)` (0x289520): clear
/// the music player's playlist, open the playlist ini, find the section `name` and add every
/// `SONG` key to the music player, then store the matching name index (20 when none) at
/// `+0x6238`, finish with the empty-playlist hook, copy the active playlist map from `+0x510` to
/// `+0x518` and destroy the parser.
pub fn ssx_audio_system_load_playlist(c: &mut Cpu, this: u32, name: u32, ra: u64) -> R<()> {
    let local = open_frame(c, LPLAY_FRAME);
    c.sd(local.wrapping_add(LPLAY_SAVE_RA), ra);
    c.sd(local.wrapping_add(LPLAY_SAVE_S0), c.g[S0][0]);
    c.sd(local.wrapping_add(LPLAY_SAVE_S2), c.g[S2][0]);
    c.sd(local.wrapping_add(LPLAY_SAVE_S4), c.g[S4][0]);
    let r = lplay_flow(c, this, name, local, None, 0);
    lplay_close(c, local, r)
}

#[allow(dead_code)]
fn ssx_audio_system_load_playlist_resume(
    c: &mut Cpu,
    pc: u32,
    this: u32,
    name: u32,
    local: u32,
    index: u32,
) -> R<()> {
    let r = lplay_flow(c, this, name, local, Some(pc), index);
    lplay_close(c, local, r)
}

#[allow(dead_code)]
fn a_ssx_audio_system_load_playlist(c: &mut Cpu) {
    if c.pc == LPLAY_ENTRY {
        let ra = c.g[RA][0];
        let _ = ssx_audio_system_load_playlist(c, arg(c, 0), arg(c, 1), ra);
    } else {
        let pc = c.pc;
        match pc {
            LPLAY_BODY1 | LPLAY_SEARCH => {
                let this = c.g[S2][0] as u32;
                let name = c.g[S4][0] as u32;
                let local = c.g[SP][0] as u32;
                let index = if pc == LPLAY_SEARCH {
                    c.g[S0][0] as u32
                } else {
                    0
                };
                let _ = ssx_audio_system_load_playlist_resume(c, pc, this, name, local, index);
            }
            _ => c.jump_out(pc, LPLAY_ENTRY, LPLAY_END),
        }
    }
}

// --- SSXAudioSystem_RiderInitStub (0x289af0). --------------------------------------------------

/// `void SSXAudioSystem_RiderInitStub(void)` (0x289af0): empty.
pub fn ssx_audio_system_rider_init_stub() {}

fn a_ssx_audio_system_rider_init_stub(c: &mut Cpu) {
    ssx_audio_system_rider_init_stub();
    ret(c);
}

// --- Replacements of this unit. -----------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_67e8,
        a_ssx_audio_system_enter_game,
        "SSXAudioSystem_EnterGame",
    ),
    (
        0x0028_71b0,
        a_ssx_audio_system_reset_race_sounds,
        "SSXAudioSystem_ResetRaceSounds",
    ),
    (
        0x0028_8d18,
        a_ssx_audio_system_setup_channel_gains,
        "SSXAudioSystem_SetupChannelGains",
    ),
    (
        0x0028_9af0,
        a_ssx_audio_system_rider_init_stub,
        "SSXAudioSystem_RiderInitStub",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row ssxaudio_4).
    const GATE: u32 = DATA + 0x2560;
    const MAGIC: u32 = 0x5e20_0047;

    /// Result wrappers write here (inside DATA+0x10000..0x40000).
    const OUTCOME: u32 = DATA + 0x10000;
    const RESULT: u32 = DATA + 0x10008;
    const ANS: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x12000;
    const JOURNAL_SPRINTF_T0: u32 = JOURNAL;
    const JOURNAL_PLAY_MUSIC_T0: u32 = JOURNAL + 8;
    const JOURNAL_VIRTUAL_T0: u32 = JOURNAL + 16;

    // Scripted fakes: word 0 = call index, word 1 = length, then u64 answers at +8.
    const SCRIPT_FINDSECTION: u32 = DATA + 0x11000;
    const SCRIPT_ATC_END: u32 = DATA + 0x11100;
    const SCRIPT_STRCASECMP: u32 = DATA + 0x11200;
    const SCRIPT_STRCMP: u32 = DATA + 0x11300;
    const SCRIPT_WORLDQUERY: u32 = DATA + 0x11400;
    const SCRIPT_NEWPLAYER: u32 = DATA + 0x11500;

    // Fixed fixture objects and pointers.
    const SELF: u32 = DATA + 0x18000;
    const RACE: u32 = DATA + 0x28000;
    const WORLD: u32 = DATA + 0x29000;
    const MODULE: u32 = DATA + 0x29100;
    const UI: u32 = DATA + 0x29200;
    const PAINTER: u32 = DATA + 0x29300;
    const INST: u32 = DATA + 0x2a000;
    const IFACE: u32 = DATA + 0x2a100;
    const CHAR: u32 = DATA + 0x2a200;
    const PLAYLIST: u32 = DATA + 0x2a300;
    const HOOK_OBJ: u32 = DATA + 0x2a600;
    const BANK_ROOT: u32 = DATA + 0x2a700;
    const BANK_MAN: u32 = DATA + 0x2a800;
    const RACE_OBJ: u32 = DATA + 0x30000;
    const RACE_VT: u32 = DATA + 0x31000;
    const GAME_BYTE: u32 = 0x0053_5c11;

    // Generic fixed-answer slots.
    const I_SETUP_CHANNEL_GAINS: u32 = 0;
    const I_SET_MODE: u32 = 1;
    const I_INI_CTOR: u32 = 2;
    const I_INI_READ_TOKEN: u32 = 3;
    const I_INI_GET_STRING: u32 = 4;
    const I_STRCPY: u32 = 5;
    const I_MUSIC_SET_TAG: u32 = 6;
    const I_GET_GAIN_PTR: u32 = 7;
    const I_LOAD_BANK: u32 = 8;
    const I_SET_FADE_MODE: u32 = 9;
    const I_RESUME_AUDIO: u32 = 10;
    const I_INI_DTOR: u32 = 11;
    const I_BE_INSTANCE: u32 = 12;
    const I_BE_INTERFACE: u32 = 13;
    const I_GET_RACE_MAN: u32 = 14;
    const I_RIDER_CHARACTER: u32 = 15;
    const I_REWARD_ENABLED: u32 = 16;
    const I_REWARD_AUDIO: u32 = 17;
    const I_SET_MUSIC_MODE: u32 = 18;
    const I_SET_REQUEST_PLAYLIST: u32 = 19;
    const I_GET_SONG_TAG: u32 = 20;
    const I_SELECT_RANDOM_SONG: u32 = 21;
    const I_CLEAR_RIDER_AIR: u32 = 22;
    const I_RESET_MUSIC_STATE: u32 = 23;
    const I_ENTER_GAME_INIT: u32 = 24;
    const I_SCHEDULE_INTRO: u32 = 25;
    const I_STOP_TRICK_METER: u32 = 26;
    const I_RESET_PLAYED: u32 = 27;
    const I_STOP_WIPEOUT: u32 = 28;
    const I_STOP_WIPEOUT2: u32 = 29;
    const I_BANKMON_STOP_HANDLE: u32 = 30;
    const I_CLEAR_PLAYLIST: u32 = 31;
    const I_FIND_SECTION_PREFIX: u32 = 32;
    const I_SKIP_SECTION_HEADERS: u32 = 33;
    const I_ENABLE_SONG_BY_NAME: u32 = 34;
    const I_EMPTY_PLAYLIST_HOOK: u32 = 35;
    const I_GET_CHANNEL_VOLUME: u32 = 36;
    const I_SET_CHANNEL_VOLUME: u32 = 37;
    const I_VIRTUAL: u32 = 38;
    const I_SPRINTF: u32 = 39;
    const I_PLAY_MUSIC: u32 = 40;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn set_ans(c: &mut Cpu, idx: u32, v0: u64, f0: u32) {
        put64(c, ANS + 16 * idx, v0);
        put32(c, ANS + 16 * idx + 8, f0);
    }

    fn set_queue(c: &mut Cpu, base: u32, vals: &[u32]) {
        put32(c, base, 0);
        put32(c, base + 4, vals.len() as u32);
        for (i, v) in vals.iter().enumerate() {
            put64(c, base + 8 + 8 * i as u32, *v as u64);
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * (seed & 0x1ff)));
        arm(c);
        put32(c, OUTCOME, 0);
        put64(c, RESULT, 0);
        r
    }

    macro_rules! gated_v0_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ee::$shard::$gen);
                    }
                    let a = ANS + 16 * $idx;
                    c.g[V0][0] = c.bus.read64(a);
                    c.f[0] = c.bus.read32(a + 8);
                    c.pc = c.g[RA][0] as u32;
                }
            )*
            fn arm_generic() {
                $( hook(addr_of_mut!(ee::$shard::$slot), $name, prev_cell($name)); )*
            }
        };
    }

    gated_v0_fakes! {
        fake_setup_channel_gains s07 OVERRIDE_00288D18 f_00288d18__generated I_SETUP_CHANNEL_GAINS;
        fake_set_mode s07 OVERRIDE_00285BE0 f_00285be0__generated I_SET_MODE;
        fake_ini_ctor s08 OVERRIDE_002A77F8 f_002a77f8__generated I_INI_CTOR;
        fake_ini_read_token s08 OVERRIDE_002A7DA0 f_002a7da0__generated I_INI_READ_TOKEN;
        fake_ini_get_string s08 OVERRIDE_002A7FF8 f_002a7ff8__generated I_INI_GET_STRING;
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated I_STRCPY;
        fake_music_set_tag s08 OVERRIDE_002B49C0 f_002b49c0__generated I_MUSIC_SET_TAG;
        fake_get_gain_ptr s07 OVERRIDE_00287968 f_00287968__generated I_GET_GAIN_PTR;
        fake_load_bank s07 OVERRIDE_0028BC58 f_0028bc58__generated I_LOAD_BANK;
        fake_set_fade_mode s07 OVERRIDE_00287F00 f_00287f00__generated I_SET_FADE_MODE;
        fake_resume_audio s07 OVERRIDE_00289BB8 f_00289bb8__generated I_RESUME_AUDIO;
        fake_ini_dtor s08 OVERRIDE_002A7890 f_002a7890__generated I_INI_DTOR;
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated I_BE_INSTANCE;
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated I_BE_INTERFACE;
        fake_get_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated I_GET_RACE_MAN;
        fake_rider_character s00 OVERRIDE_00123128 f_00123128__generated I_RIDER_CHARACTER;
        fake_reward_enabled s01 OVERRIDE_00158750 f_00158750__generated I_REWARD_ENABLED;
        fake_reward_audio s01 OVERRIDE_00158700 f_00158700__generated I_REWARD_AUDIO;
        fake_set_music_mode s07 OVERRIDE_0028BF78 f_0028bf78__generated I_SET_MUSIC_MODE;
        fake_set_request_playlist s07 OVERRIDE_0028C2D0 f_0028c2d0__generated I_SET_REQUEST_PLAYLIST;
        fake_get_song_tag s08 OVERRIDE_002B49E0 f_002b49e0__generated I_GET_SONG_TAG;
        fake_select_random_song s07 OVERRIDE_0028D488 f_0028d488__generated I_SELECT_RANDOM_SONG;
        fake_clear_rider_air s07 OVERRIDE_002948A0 f_002948a0__generated I_CLEAR_RIDER_AIR;
        fake_reset_music_state s07 OVERRIDE_0028DF08 f_0028df08__generated I_RESET_MUSIC_STATE;
        fake_enter_game_init s07 OVERRIDE_00286E20 f_00286e20__generated I_ENTER_GAME_INIT;
        fake_schedule_intro s08 OVERRIDE_002A4A78 f_002a4a78__generated I_SCHEDULE_INTRO;
        fake_stop_trick_meter s08 OVERRIDE_0029B3C0 f_0029b3c0__generated I_STOP_TRICK_METER;
        fake_reset_played s08 OVERRIDE_002B6900 f_002b6900__generated I_RESET_PLAYED;
        fake_stop_wipeout s08 OVERRIDE_00296E20 f_00296e20__generated I_STOP_WIPEOUT;
        fake_stop_wipeout2 s08 OVERRIDE_00297438 f_00297438__generated I_STOP_WIPEOUT2;
        fake_bankmon_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated I_BANKMON_STOP_HANDLE;
        fake_clear_playlist s08 OVERRIDE_002B3EB0 f_002b3eb0__generated I_CLEAR_PLAYLIST;
        fake_find_section_prefix s08 OVERRIDE_002A7C68 f_002a7c68__generated I_FIND_SECTION_PREFIX;
        fake_skip_section_headers s08 OVERRIDE_002A7A20 f_002a7a20__generated I_SKIP_SECTION_HEADERS;
        fake_enable_song s08 OVERRIDE_002B3EE8 f_002b3ee8__generated I_ENABLE_SONG_BY_NAME;
        fake_empty_playlist_hook s08 OVERRIDE_002B4060 f_002b4060__generated I_EMPTY_PLAYLIST_HOOK;
        fake_get_channel_volume s07 OVERRIDE_00287920 f_00287920__generated I_GET_CHANNEL_VOLUME;
        fake_set_channel_volume s07 OVERRIDE_00287700 f_00287700__generated I_SET_CHANNEL_VOLUME;
    }

    macro_rules! scripted_v0_fake {
        ($name:ident, $shard:ident :: $slot:ident / $gen:ident, $base:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ee::$shard::$gen);
                }
                let n = c.bus.read32($base);
                c.bus.write32($base, n.wrapping_add(1));
                let len = c.bus.read32($base + 4);
                let v = if len == 0 {
                    0
                } else {
                    let at = if n < len { n } else { len - 1 };
                    c.bus.read64($base + 8 + 8 * at)
                };
                c.g[V0][0] = v;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    scripted_v0_fake!(
        fake_find_section,
        s08::OVERRIDE_002A7BF8 / f_002a7bf8__generated,
        SCRIPT_FINDSECTION
    );
    scripted_v0_fake!(
        fake_at_section_end,
        s08::OVERRIDE_002A7F90 / f_002a7f90__generated,
        SCRIPT_ATC_END
    );
    scripted_v0_fake!(
        fake_strcasecmp,
        s15::OVERRIDE_0041AA88 / f_0041aa88__generated,
        SCRIPT_STRCASECMP
    );
    scripted_v0_fake!(
        fake_strcmp,
        s15::OVERRIDE_004165A8 / f_004165a8__generated,
        SCRIPT_STRCMP
    );
    scripted_v0_fake!(
        fake_world_query,
        s08::OVERRIDE_002C0A58 / f_002c0a58__generated,
        SCRIPT_WORLDQUERY
    );
    scripted_v0_fake!(
        fake_new_player_flag,
        s01::OVERRIDE_00145D38 / f_00145d38__generated,
        SCRIPT_NEWPLAYER
    );

    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_sprintf), ee::s15::f_00417828__generated);
        }
        c.bus.write64(JOURNAL_SPRINTF_T0, c.g[T0][0]);
        c.g[V0][0] = c.bus.read64(ANS + 16 * I_SPRINTF);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_play_music(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_play_music),
                ee::s07::f_0028cf98__generated,
            );
        }
        c.bus.write64(JOURNAL_PLAY_MUSIC_T0, c.g[T0][0]);
        c.g[V0][0] = c.bus.read64(ANS + 16 * I_PLAY_MUSIC);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_virtual(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_virtual), ee::s07::f_00289650__generated);
        }
        c.bus.write64(JOURNAL_VIRTUAL_T0, c.g[T0][0]);
        c.g[V0][0] = c.bus.read64(ANS + 16 * I_VIRTUAL);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        arm_generic();
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7BF8),
            fake_find_section,
            prev_cell(fake_find_section),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7F90),
            fake_at_section_end,
            prev_cell(fake_at_section_end),
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_0041AA88),
            fake_strcasecmp,
            prev_cell(fake_strcasecmp),
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_004165A8),
            fake_strcmp,
            prev_cell(fake_strcmp),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C0A58),
            fake_world_query,
            prev_cell(fake_world_query),
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_00145D38),
            fake_new_player_flag,
            prev_cell(fake_new_player_flag),
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            fake_sprintf,
            prev_cell(fake_sprintf),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028CF98),
            fake_play_music,
            prev_cell(fake_play_music),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00289650),
            fake_virtual,
            prev_cell(fake_virtual),
        );
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $shard:ident, $gen:ident, $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                let ret = c.g[RA][0] as u32;
                ee::$shard::$gen(c);
                c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
                c.bus.write64(RESULT, c.g[RA][0]);
            }
            fn $new(c: &mut Cpu) {
                let ret = c.g[RA][0] as u32;
                $adapter(c);
                c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
                c.bus.write64(RESULT, c.g[RA][0]);
            }
        };
    }

    pair_void!(
        old_load_front_end_audio,
        new_load_front_end_audio,
        s07,
        f_00285fb0__generated,
        a_ssx_audio_system_load_front_end_audio
    );
    pair_void!(
        old_enter_game,
        new_enter_game,
        s07,
        f_002867e8__generated,
        a_ssx_audio_system_enter_game
    );
    pair_void!(
        old_reset_race_sounds,
        new_reset_race_sounds,
        s07,
        f_002871b0__generated,
        a_ssx_audio_system_reset_race_sounds
    );
    pair_void!(
        old_setup_channel_gains,
        new_setup_channel_gains,
        s07,
        f_00288d18__generated,
        a_ssx_audio_system_setup_channel_gains
    );
    pair_void!(
        old_load_playlist,
        new_load_playlist,
        s07,
        f_00289520__generated,
        a_ssx_audio_system_load_playlist
    );
    pair_void!(
        old_rider_init_stub,
        new_rider_init_stub,
        s07,
        f_00289af0__generated,
        a_ssx_audio_system_rider_init_stub
    );

    // --- SetupChannelGains. ----------------------------------------------------------------

    #[test]
    fn ssx_audio_system_setup_channel_gains_boundary() {
        // Branches: mode 0 (with varied speech literal), mode 1 (varied .lit4 values),
        // other modes including low=0/high!=0 and low=1/high!=0 (whole-64 compares), and
        // the eleven Get/SetChannelVolume pairs with f12 copied from f0.
        fakes::boundary_mapped(
            old_setup_channel_gains,
            new_setup_channel_gains,
            70,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_8d18);
                fill(c, &mut r, SELF, 0x100);
                put32(c, GAME_GP.wrapping_sub(0x4610), r.next_u32());
                for off in [0x460cu32, 0x4608, 0x4604, 0x4600, 0x45fc, 0x45f8] {
                    put32(c, GAME_GP.wrapping_sub(off), r.next_u32());
                }
                fill(c, &mut r, GAME_GP.wrapping_add(0x414), 20);
                let mode: u64 = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2 + (r.next_u32() % 9) as u64,
                    3 => 1u64 << 32,
                    4 => (1u64 << 32) | 1,
                    5 => 0xffff_ffff_ffff_ffff,
                    _ => r.next_u32() as u64,
                };
                let vol = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.next_u32()
                };
                set_ans(c, I_GET_CHANNEL_VOLUME, r.next_u32() as u64, vol);
                set_ans(c, I_SET_CHANNEL_VOLUME, 0, r.next_u32());
                set_args(c, &[SELF]);
                c.g[A1][0] = mode;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- EnterGame. ------------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_enter_game_boundary() {
        // Branches: song absent, playing with tag 0x191 (skip select/play), playing with another
        // tag (select + tag 0 or 0x24 by audio state byte); audio state byte 0 (fill 23 intro
        // flags) and nonzero (skip); negative/positive vtable delta; six painter queries with
        // distinct answers; T0 recorded for PlayMusic and the hidden-loop virtual call.
        fakes::boundary_mapped(
            old_enter_game,
            new_enter_game,
            72,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_67e8);
                fill(c, &mut r, SELF, 0x7000 / 4);
                fill(c, &mut r, RACE, 0x100 / 4);
                put32(c, RACE + 0x28, RACE_OBJ);
                put32(c, RACE_OBJ + 0x6c0, RACE_VT);
                let delta: i16 = if seed % 2 == 0 { 0x120 } else { -0x40 };
                c.bus.write16(RACE_VT + 0x38, delta as u16);
                put32(c, RACE_VT + 0x3c, 0x0028_9650);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + 0x84, MODULE);
                put32(c, MODULE + 0x10, UI);
                put32(c, UI + 0x8, PAINTER);
                let state: u8 = match (seed / 6) % 3 {
                    0 => 0,
                    1 => 1,
                    _ => 2,
                };
                c.bus.write8(GAME_BYTE, state);
                let path = seed % 3;
                put32(c, SELF + 0x530, if path == 0 { 0 } else { 1 });
                let tag: u32 = if path == 1 { 0x191 } else { 0x123 + seed % 7 };
                set_ans(c, I_GET_SONG_TAG, tag as u64, 0);
                set_ans(c, I_BE_INSTANCE, sx(INST) as u64, 0);
                set_ans(c, I_BE_INTERFACE, sx(IFACE) as u64, 0);
                set_ans(c, I_GET_RACE_MAN, sx(RACE) as u64, 0);
                set_ans(c, I_RIDER_CHARACTER, sx(CHAR) as u64, 0);
                set_ans(c, I_REWARD_ENABLED, sx(PLAYLIST) as u64, 0);
                set_ans(c, I_REWARD_AUDIO, (seed % 5) as u64, 0);
                set_ans(c, I_VIRTUAL, sx(DATA + 0x2b000) as u64, 0);
                let base_q = 0x1000u32.wrapping_add(seed << 4);
                let q: Vec<u32> = (0..6)
                    .map(|k| base_q.wrapping_add(0x11 * (k + 1)))
                    .collect();
                set_queue(c, SCRIPT_WORLDQUERY, &q);
                let flags: Vec<u32> = (0..23)
                    .map(|k| ((seed.wrapping_add(k)) & 1) as u32)
                    .collect();
                set_queue(c, SCRIPT_NEWPLAYER, &flags);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ResetRaceSounds. ------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_reset_race_sounds_boundary() {
        // Branches: race-manager count 0, 1..3, -1 and i32::MIN; fade count 0, 1, 5, -1 and
        // i32::MIN (positive stops the monitor handle); the structured loop back edge.
        fakes::boundary_mapped(
            old_reset_race_sounds,
            new_reset_race_sounds,
            60,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_71b0);
                fill(c, &mut r, SELF, 0x6200 / 4);
                fill(c, &mut r, RACE, 0x100 / 4);
                let counts = [0u32, 1, 2, 3, 0xffff_ffff, 0x8000_0000];
                put32(c, RACE + 0x78, counts[(seed % 6) as usize]);
                for i in 0..4u32 {
                    let v = DATA + 0x2c000 + 0x10 * i + (r.next_u32() & 0xc);
                    put32(c, RACE + 0x28 + 4 * i, v);
                }
                let fades = [0u32, 1, 5, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
                put32(c, SELF + 0x59e4, fades[((seed / 6) % 6) as usize]);
                put32(c, SELF + 0x59e0, r.next_u32());
                put32(c, SELF + 0x118, BANK_ROOT);
                put32(c, BANK_ROOT, BANK_MAN);
                put32(c, GAME_GP + 0x21e4, DATA + 0x2d000 + (r.next_u32() & 0x3f0));
                set_ans(c, I_GET_RACE_MAN, sx(RACE) as u64, 0);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LoadFrontEndAudio. ----------------------------------------------------------------

    #[test]
    fn ssx_audio_system_load_front_end_audio_boundary() {
        // Branches: GLOBAL section found/absent, loop iterations 0..2, FE section found/absent,
        // FE loop iterations 0..2 with strcasecmp equal (sprintf + SndBankMan_LoadBank) or not,
        // both vtable deltas, and T0 recorded for sprintf and the vtable call.
        fakes::boundary_mapped(
            old_load_front_end_audio,
            new_load_front_end_audio,
            128,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_5fb0);
                fill(c, &mut r, SELF, 0x6500 / 4);
                put32(c, SELF + 0x118, BANK_ROOT);
                put32(c, BANK_ROOT, BANK_MAN);
                put32(c, SELF + 0x5558, HOOK_OBJ);
                let delta: i16 = if (seed / 16) % 2 == 0 { 0x7c } else { -0x18 };
                c.bus.write16(HOOK_OBJ + 0x10, delta as u16);
                put32(c, HOOK_OBJ + 0x14, 0x0028_9650);
                put32(c, GAME_GP + 0x464, DATA + 0x2b200 + (r.next_u32() & 0x3c));
                let global_found = seed % 2 == 0;
                let fe_found = (seed / 2) % 2 == 0;
                let k1 = if global_found { (seed / 4) % 3 } else { 0 };
                let k2 = if fe_found { (seed / 12) % 3 } else { 0 };
                let mut endv = Vec::new();
                if global_found {
                    for _ in 0..k1 {
                        endv.push(0);
                    }
                    endv.push(1);
                }
                if fe_found {
                    for _ in 0..k2 {
                        endv.push(0);
                    }
                    endv.push(1);
                }
                set_queue(c, SCRIPT_ATC_END, &endv);
                set_queue(
                    c,
                    SCRIPT_FINDSECTION,
                    &[
                        if global_found { 1 } else { 0 },
                        if fe_found { 1 } else { 0 },
                    ],
                );
                let mut cmps = Vec::new();
                for i in 0..k2 {
                    let equal = (((seed / 3) + i) % 2) == 0;
                    cmps.push(if equal { 0 } else { 1 });
                }
                if cmps.is_empty() {
                    cmps.push(0);
                }
                set_queue(c, SCRIPT_STRCASECMP, &cmps);
                set_ans(c, I_INI_READ_TOKEN, sx(DATA + 0x2b300) as u64, 0);
                set_ans(c, I_GET_GAIN_PTR, sx(DATA + 0x2b400) as u64, 0);
                set_ans(c, I_VIRTUAL, r.next_u32() as u64, 0);
                set_ans(c, I_SPRINTF, 0, 0);
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LoadPlaylist. ---------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_load_playlist_boundary() {
        // Branches: section found/absent, SONG-scan loop 0..2 keys with strcasecmp equal or not,
        // name search match at each index 0..19 or none (20), and the 64-bit active-map copy.
        fakes::boundary_mapped(
            old_load_playlist,
            new_load_playlist,
            168,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9520);
                fill(c, &mut r, SELF, 0x6300 / 4);
                put32(c, GAME_GP + 0x46c, DATA + 0x2b500 + (r.next_u32() & 0x3c));
                put32(c, SELF + 0x510, r.next_u32());
                put32(c, SELF + 0x514, r.next_u32());
                let found = seed % 2 == 0;
                set_ans(c, I_FIND_SECTION_PREFIX, if found { 5 } else { 0 }, 0);
                let k1 = if found { (seed / 2) % 3 } else { 0 };
                let mut endv = Vec::new();
                if found {
                    for _ in 0..k1 {
                        endv.push(0);
                    }
                    endv.push(1);
                }
                set_queue(c, SCRIPT_ATC_END, &endv);
                let mut cmps = Vec::new();
                for i in 0..k1 {
                    let song = (((seed / 7) + i) % 2) == 0;
                    cmps.push(if song { 0 } else { 1 });
                }
                if cmps.is_empty() {
                    cmps.push(0);
                }
                set_queue(c, SCRIPT_STRCASECMP, &cmps);
                let match_idx = seed % 21;
                let sr: Vec<u32> = (0..20)
                    .map(|i| if i == match_idx { 0 } else { 1 })
                    .collect();
                set_queue(c, SCRIPT_STRCMP, &sr);
                set_ans(c, I_INI_READ_TOKEN, sx(DATA + 0x2b600) as u64, 0);
                set_args(c, &[SELF, DATA + 0x2b700]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderInitStub. --------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_rider_init_stub_boundary() {
        fakes::boundary_mapped(
            old_rider_init_stub,
            new_rider_init_stub,
            24,
            &|c, seed| {
                let _ = base(c, seed, 0x0028_9af0);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
