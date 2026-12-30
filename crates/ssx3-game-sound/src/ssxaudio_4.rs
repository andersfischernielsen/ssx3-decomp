//! `src/sound/ssxaudio.cpp`, native (cluster n20, list `list-n20-sound-ssxaudio-4`):
//! `SSXAudioSystem_EnterGame`, `_ResetRaceSounds`, `_SetupChannelGains` and `_RiderInitStub`.
//!
//! The audio system (`cSSXAudio`) and the game globals stay in guest RAM at their layout and
//! addresses because other areas still read them; every field is accessed through a named offset
//! below. Calls to every other function stay `gcall`/`gvcall` by address, so the call logs match
//! the generated bodies'.
//!
//! Floats: the only float values that reach `SetFadeMode` / `sprintf`-style calls or RAM are
//! bit patterns copied through memory or `f0 -> f12`; they are kept bit-exact, and the `0.5` /
//! `1.0` constants are their exact IEEE encodings. No FPU arithmetic runs here.
//!
//! Not reproduced on purpose: cycle charges, stack-frame saves, the FPU/register residue of void
//! bodies, event delivery inside structured loops beyond the old `event_due` back-edge check.
//! Kernel services: none.

use crate::abi::ret;
use crate::call::{Unwound, gcall, gvcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::world::world_painter_man;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ----------------------------------------------

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const GET_RACE_MAN: u32 = 0x0028_b1d8;

// --- Guest state offsets. ---------------------------------------------------------------------

const GP_WORLD: u32 = 0x848;
const GP_PLAYED_LIST: u32 = 0x21e4;

/// `cMusicSys`, the base `this + 0x118` the music player methods take.
const AUD_MUSIC: u32 = 0x118;
/// `_vb$10cStreamSys (cMusicSys)`: the virtual-base pointer (guest bytes).
const AUD_STREAM_SYS: u32 = 0x118;
const AUD_INTRO_FLAG_COUNT: i64 = 23;

/// Game byte `0x0053_5c11 + 0x49` relative to `0x0053_0000` (the `0x530000 + 0x5bc8` base).
const GAME_AUDIO_STATE: u32 = 0x0053_5c11;

/// `Rider`/`RaceMan`/`World` field offsets read by `EnterGame` and `ResetRaceSounds`.
const RIDER_VTABLE2: u32 = 0x6c0;
const RIDER_VTABLE2_SLOT: u32 = 7;
const WORLD_MODULE: u32 = 0x84;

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

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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
        crate::soundsys::call_ssx_audio_system_get_channel_volume(c, this, ch)?;
        ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, ch, c.f[0])?;
    }
    Ok(())
}

fn a_ssx_audio_system_setup_channel_gains(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_setup_channel_gains)
}

fn e_ssx_audio_system_setup_channel_gains(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_setup_channel_gains(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

// --- SSXAudioSystem_EnterGame (0x2867e8). ------------------------------------------------------

/// `void SSXAudioSystem_EnterGame(SSXAudioSystem* this)` (0x2867e8): set the music mode and
/// request playlist from the reward interface, select/play a song unless tag 401 is playing,
/// clear the rider air flags, create the six world-painter queries, reset the fade/duck fields,
/// fill the 23 "first time on track" flags when game audio state is 0, then reset the music
/// state, run `EnterGameInit` and schedule the intro music.
pub fn ssx_audio_system_enter_game(c: &mut Cpu, this: u32) -> R<()> {
    let _instance = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let _reward = ssx3_game_be::library::call_be_library_get_interface(c, 0xd)?;
    let race_man = gcall(c, GET_RACE_MAN, NO_ARGS)?;
    let rider = c.read_object::<Ai, _>(race_man, |a| a.riders[0]);
    let character = ssx3_game_ai::rider_16::call_rider_get_character(c, rider)?;
    let playlist = ssx3_game_fe::profile_support::call_get_enabled_songs_adapter(c, 0, character)?;
    let audio_setting =
        ssx3_game_be::beintreward_2::call_be_reward_int_get_audio_setting(c, 0, character)?;
    ssx3_game_fe::music_list_support::call_mode_adapter(c, this, audio_setting)?;
    crate::bankmanager_3::call_ssx_audio_system_set_request_playlist(c, this, playlist)?;

    let song = read_audio(c, this, |a| a.music_song_playing) as u32;
    let mut play_main = true;
    if song != 0 {
        let tag =
            crate::bankmonitor_3::call_music_player_get_song_tag(c, this.wrapping_add(AUD_MUSIC))?;
        if tag == SONGBANK_TAG_PLAYING {
            play_main = false;
        } else {
            // select a random song below
        }
    }
    let already_playing = song != 0 && !play_main;
    if !already_playing {
        // `b_2868dc`: select a random song, read the audio state byte, then either the
        // default tag 0 ("no music") or the main theme tag 0x24.
        crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, this)?;
        let _instance2 = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
        ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let state = c.lb(GAME_AUDIO_STATE);
        if state == 0 {
            crate::bankmanager_4::call_ssx_audio_system_play_music(c, this, 0, 0, 0xffff_ffff, 0)?;
            play_main = false;
        }
    }
    if play_main {
        crate::bankmanager_4::call_ssx_audio_system_play_music(
            c,
            this,
            PLAY_MUSIC_MAIN_TAG,
            0,
            0xffff_ffff,
            0,
        )?;
    }

    // `b_286a44`.
    crate::soundsys_21::call_ssx_audio_clear_rider_air_flags(c, this)?;
    let g = gp(c);
    let key_music = g.wrapping_add(0x2178);
    let key_ambience = g.wrapping_add(0x2188);
    let key_mix = g.wrapping_add(0x2180);
    let world = rd32(c, g.wrapping_sub(GP_WORLD));
    let module = rd32(c, world.wrapping_add(WORLD_MODULE));
    let loaded = c.read_object::<GameModule, _>(module, |g| g.world);
    let _painter = world_painter_man(c, loaded);

    let q1 = ssx3_game_worldpainter::worldpaintermanquery::call_world_painter_query_create(
        c, key_music,
    )?;
    with_audio(c, this, |a| a.music_trigger_query[0] = q1);
    let q2 = ssx3_game_worldpainter::worldpaintermanquery::call_world_painter_query_create(
        c, key_music,
    )?;
    with_audio(c, this, |a| a.music_trigger_query[1] = q2);
    let q3 = ssx3_game_worldpainter::worldpaintermanquery::call_world_painter_query_create(
        c,
        key_ambience,
    )?;
    with_audio(c, this, |a| a.ambience_query[0] = q3);
    let q4 = ssx3_game_worldpainter::worldpaintermanquery::call_world_painter_query_create(
        c,
        key_ambience,
    )?;
    with_audio(c, this, |a| a.ambience_query[1] = q4);
    let q5 =
        ssx3_game_worldpainter::worldpaintermanquery::call_world_painter_query_create(c, key_mix)?;
    with_audio(c, this, |a| a.mix_query[0] = q5);
    let q6 =
        ssx3_game_worldpainter::worldpaintermanquery::call_world_painter_query_create(c, key_mix)?;

    with_audio(c, this, |a| {
        a.unk_626c = 0;
        a.music_request_pending = 0;
        a.playing_tone = 0;
        // `sb`: the low byte of `mLastPatchRID` only.
        a.last_patch_rid = (a.last_patch_rid & !0xff) | 0x32;
        a.last_music_trigger_value = -1;
        a.music_trigger_ready = 1;
        a.last_music_trigger_type = -1;
        a.mix_query[1] = q6;
    });
    crate::soundsys::call_ssx_audio_system_set_fade_mode(c, this, 3, 0x3f00_0000, 0x3f80_0000)?;
    with_audio(c, this, |a| a.music_ramp_state = 0);

    let _instance3 = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let state = c.lb(GAME_AUDIO_STATE);
    if state == 0 {
        let mut idx = 0u32;
        loop {
            let _i = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
            let _flag_iface = ssx3_game_be::library::call_be_library_get_interface(c, 1)?;
            let race_man = gcall(c, GET_RACE_MAN, NO_ARGS)?;
            let obj = c.read_object::<Ai, _>(race_man, |a| a.riders[0]);
            let value = gvcall(
                c,
                obj.wrapping_add(RIDER_VTABLE2),
                0,
                RIDER_VTABLE2_SLOT,
                &[],
            )?;
            let flag = ssx3_game_be::beintplayer::call_benew_player_int_is_char_profile_flag_clear(
                c, value, idx,
            )?;
            with_audio(c, this, |a| {
                a.first_time_on_track[idx as usize] = flag as i32
            });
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

    crate::bankmanager_5::call_ssx_audio_system_reset_music_state(c, this)?;
    crate::ssxaudio::call_ssx_audio_system_enter_game_init(c, this)?;
    crate::soundsys_25::call_ssx_audio_system_schedule_intro_music(c, this)?;
    Ok(())
}

fn a_ssx_audio_system_enter_game(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_enter_game)
}

fn e_ssx_audio_system_enter_game(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_enter_game(c, a.w(0))?;
    Ok(Out::VOID)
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
    crate::soundsys_21::call_ssx_audio_clear_rider_air_flags(c, this)?;
    crate::rider_events::call_stop_trick_meter_sound(c, this, 0)?;
    crate::soundsys::call_ssx_audio_system_set_fade_mode(c, this, 3, 0x3f00_0000, 0x3f80_0000)?;
    let played = rd32(c, gp(c).wrapping_add(GP_PLAYED_LIST));
    crate::worldtriggermanager::call_world_trigger_manager_reset_played_list(c, played)?;

    let race_man = gcall(c, GET_RACE_MAN, NO_ARGS)?;
    let count = c.read_object::<Ai, _>(race_man, |a| a.riders_allocated) as i64;
    if count > 0 {
        let mut idx = 0i64;
        loop {
            let rm = gcall(c, GET_RACE_MAN, NO_ARGS)?;
            let rider = ai_rider(c, rm, idx as u32)?;
            crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop(c, rider)?;
            let rm = gcall(c, GET_RACE_MAN, NO_ARGS)?;
            let rider = ai_rider(c, rm, idx as u32)?;
            crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop_2(c, rider)?;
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

    let fade_count = i64::from(read_audio(c, this, |a| a.turbo_ref));
    with_audio(c, this, |a| a.cur_trick_power = [0.0; 2]);
    if fade_count > 0 {
        let root = rd32(c, this.wrapping_add(AUD_STREAM_SYS));
        let monitor = rd32(c, root).wrapping_add(0x1d8);
        let (handle, cur) = read_audio(c, this, |a| (a.turbo_handle as u32, a.cur_trick_power[0]));
        crate::bank_lookup::call_bank_monitor_stop_handle(c, monitor, handle, 1, cur.to_bits())?;
        with_audio(c, this, |a| a.turbo_ref = 0);
    }
    Ok(())
}

fn a_ssx_audio_system_reset_race_sounds(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_reset_race_sounds)
}

fn e_ssx_audio_system_reset_race_sounds(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_reset_race_sounds(c, a.w(0))?;
    Ok(Out::VOID)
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
/// SSXAudioSystem_EnterGame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_enter_game(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002867e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_enter_game)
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
        let r = ssx_audio_system_enter_game(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ResetRaceSounds called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_reset_race_sounds(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002871b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_reset_race_sounds)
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
        let r = ssx_audio_system_reset_race_sounds(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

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
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row ssxaudio_4).
    const GATE: u32 = DATA + 0x2560;
    const MAGIC: u32 = 0x5e20_0047;

    /// Result wrappers write here (inside DATA+0x10000..0x40000).
    const OUTCOME: u32 = DATA + 0x10000;
    const RESULT: u32 = DATA + 0x10008;
    const ANS: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x12000;
    const JOURNAL_PLAY_MUSIC_T0: u32 = JOURNAL + 8;
    const JOURNAL_VIRTUAL_T0: u32 = JOURNAL + 16;

    // Scripted fakes: word 0 = call index, word 1 = length, then u64 answers at +8.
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
    const BANK_ROOT: u32 = DATA + 0x2a700;
    const BANK_MAN: u32 = DATA + 0x2a800;
    const RACE_OBJ: u32 = DATA + 0x30000;
    const RACE_VT: u32 = DATA + 0x31000;
    const GAME_BYTE: u32 = 0x0053_5c11;

    // Generic fixed-answer slots.
    const I_SET_FADE_MODE: u32 = 9;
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
    const I_GET_CHANNEL_VOLUME: u32 = 36;
    const I_SET_CHANNEL_VOLUME: u32 = 37;
    const I_VIRTUAL: u32 = 38;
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
                        return fall_back(c);
                    }
                    let a = ANS + 16 * $idx;
                    c.g[V0][0] = c.bus.read64(a);
                    c.f[0] = c.bus.read32(a + 8);
                    c.pc = c.g[RA][0] as u32;
                }
            )*
            fn arm_generic() {
                $( hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name); )*
            }
        };
    }

    gated_v0_fakes! {
        fake_set_fade_mode s07 OVERRIDE_00287F00 f_00287f00__generated I_SET_FADE_MODE;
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
        fake_get_channel_volume s07 OVERRIDE_00287920 f_00287920__generated I_GET_CHANNEL_VOLUME;
        fake_set_channel_volume s07 OVERRIDE_00287700 f_00287700__generated I_SET_CHANNEL_VOLUME;
    }

    macro_rules! scripted_v0_fake {
        ($name:ident, $shard:ident :: $slot:ident / $gen:ident, $base:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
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
        fake_world_query,
        s08::OVERRIDE_002C0A58 / f_002c0a58__generated,
        SCRIPT_WORLDQUERY
    );
    scripted_v0_fake!(
        fake_new_player_flag,
        s01::OVERRIDE_00145D38 / f_00145d38__generated,
        SCRIPT_NEWPLAYER
    );

    fn fake_play_music(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write64(JOURNAL_PLAY_MUSIC_T0, c.g[T0][0]);
        c.g[V0][0] = c.bus.read64(ANS + 16 * I_PLAY_MUSIC);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_virtual(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write64(JOURNAL_VIRTUAL_T0, c.g[T0][0]);
        c.g[V0][0] = c.bus.read64(ANS + 16 * I_VIRTUAL);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        arm_generic();
        hook(0x002c_0a58, fake_world_query);
        hook(0x0014_5d38, fake_new_player_flag);
        hook(0x0028_cf98, fake_play_music);
        hook(0x0028_9650, fake_virtual);
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_void {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                let ret = c.g[RA][0] as u32;
                $adapter(c);
                c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
                c.bus.write64(RESULT, c.g[RA][0]);
            }
        };
    }

    pair_void!(new_enter_game, a_ssx_audio_system_enter_game);
    pair_void!(new_reset_race_sounds, a_ssx_audio_system_reset_race_sounds);
    pair_void!(
        new_setup_channel_gains,
        a_ssx_audio_system_setup_channel_gains
    );
    pair_void!(new_rider_init_stub, a_ssx_audio_system_rider_init_stub);

    // --- SetupChannelGains. ----------------------------------------------------------------

    #[test]
    fn ssx_audio_system_setup_channel_gains_boundary() {
        // Branches: mode 0 (with varied speech literal), mode 1 (varied .lit4 values),
        // other modes including low=0/high!=0 and low=1/high!=0 (whole-64 compares), and
        // the eleven Get/SetChannelVolume pairs with f12 copied from f0.
        fakes::boundary_mapped(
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
                hold_live::<World>(c, UI);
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

    // --- RiderInitStub. --------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_rider_init_stub_boundary() {
        fakes::boundary_mapped(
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
