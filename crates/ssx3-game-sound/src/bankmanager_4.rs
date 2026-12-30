//! `bankmanager_4` (sound system, bank manager/monitor, audio and stream states): the location
//! music start (`cSSXAudio::StartLocationMusic`, 0x28cf98), the song category
//! (`cSSXAudio::GetSongCategory`, 0x28d8a0), the rating fade reset (`func_0028F108`, 0x28f108),
//! the map-screen music (`cSSXAudio::EnterMapScreen`, 0x28f5b8), the loading-screen bank load
//! (`cSSXAudio::LoadLoadingScreenBank`, 0x28f700), the loading-screen loop
//! (`cSSXAudio::StartLoadingLoop`, 0x28f768), the random song pick (`cSSXAudio::PickRandomSong`,
//! 0x28d488), the song-start override (`cSSXAudio::PlaySong`, 0x28f478) and
//! `cBankInstance::OnAsyncMainMemSize` (0x28b928).
//!
//! The audio system, the music monitor/player (`+0x118`), the bank manager's monitor stack, the
//! bank/stream arrays and the BE library objects stay in guest RAM at their game addresses,
//! through the named offsets below (C++ field names where the reference has them). Everything
//! the old bodies call is still register-level (the BE library chain, the music player's vtable
//! slots 2 and 4, the play-option arrays, the bank load and the pushed SFX): `gcall`s by address,
//! so the call logs match. Same-unit calls (`0x28f108` from `PlayMusic`) stay `gcall`s until their
//! old bodies are deleted.
//!
//! The music-player vtable slots are resolved with the gcc 2.9x `{ short delta; short; u32 fn }`
//! layout; `this` is the embedded music system at `sys + 0x118` moved by the slot's delta. The
//! stack copy of `tBELocationDB` that `StartLocationMusic` makes (0x64 bytes, and its three-step
//! copy loops with the event check) is a stack local only read for its `locationID` word, so it
//! becomes a Rust value (the old copy's event checks and stack writes are not reproduced). The
//! play-option struct copy in `StartLoadingLoop` stays in guest RAM at its real offsets because
//! the register-level bank monitor reads it; it keeps the old unaligned load-then-store pairing.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, register
//! garbage left for callees that ignore it (including the stale a1..a3 of the music-teacher
//! calls), the FPU condition bit left by `PlaySong`'s volume test, and the alignment branch of
//! the stack copy the old body makes of the location record.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_STATE_STACK_FIND_STATE: u32 = 0x0039_f9d8;

// --- Guest data. -------------------------------------------------------------------------------

// The audio system (`cSSXAudio`) and its embedded systems.
/// The embedded music system (`cMusicSys`) at `+0x118`; its first word is the stream-system
/// virtual-base pointer (`_vb$10cStreamSys`, [`SsxAudio::MUSIC_SYS_VBASE`], read through
/// [`stream_sys`]) and `*(self + 0x5558)` is the music vtable pointer (a guest word).
const AUDIO_MUSIC_SYS: u32 = 0x118;
const AUDIO_MUSIC_VT: u32 = 0x5558;
/// `cBankSys`'s `mBank`/`mPatch` arrays (`+0x4`, `+0x8`); its virtual-base pointer to the bank
/// manager is at `+0x0` ([`SsxAudio::BANK_SYS_VBASE`], read through [`bank_sys_manager`]).
#[cfg(test)]
const AUDIO_BANK_ARRAY: u32 = 0x4;
#[cfg(test)]
const AUDIO_PATCH_ARRAY: u32 = 0x8;

/// `cMusicSys.mNumFESongs` (`+0x3ec` in the music system) and `mCurrentSongNum` (`+0x3f0`).
#[cfg(test)]
const MUSIC_NUM_FE_SONGS: u32 = 0x504;
#[cfg(test)]
const MUSIC_CURRENT_SONG_NUM: u32 = 0x508;

/// `cSSXAudio` fields.
#[cfg(test)]
const SONG_ANNOUNCE_NUM: u32 = 0x5778;
#[cfg(test)]
const SCRIPTED_DJ_LINE: u32 = 0x5818;
#[cfg(test)]
const AUDIO_PAUSED: u32 = 0x5fb4;
#[cfg(test)]
const PAUSED_SFX_FOR_MAP_SCREEN: u32 = 0x6088;
#[cfg(test)]
const RADIO_MODE: u32 = 0x608c;
#[cfg(test)]
const RIDER_MUSIC_EVENT: u32 = 0x623c;
#[cfg(test)]
const NEXT_RIDER_MUSIC_EVENT: u32 = 0x6240;
#[cfg(test)]
const PATHFINDER_CAN_CHANGE_VOLUME: u32 = 0x6280;
#[cfg(test)]
const REPLAY_MUSIC_STARTED: u32 = 0x6294;
#[cfg(test)]
const MUSIC_EVENT_OWNER: u32 = 0x62a0;
#[cfg(test)]
const LAST_PLAYLIST_SONG: u32 = 0x62a4;
#[cfg(test)]
const LOADING_LOOP_HANDLE: u32 = 0x62a8;

/// Radio modes (`eRadioModeID`): 2 is `kRADIOMODE_MOUNTAIN`.
const RADIO_MODE_MOUNTAIN: u32 = 2;
/// `kPEAKBIT_FromLocation` (-1).
const PEAK_FROM_LOCATION: u32 = 0xffff_ffff;
/// `kSONGTAG_*` tags passed to `cMusicSys_SetSongTag`.
const SONG_TAG_PEAK1: u32 = 1;
const SONG_TAG_PEAK2: u32 = 2;
const SONG_TAG_PEAK3: u32 = 3;
const SONG_TAG_PEAK1_AMB: u32 = 101;
const SONG_TAG_PEAK2_AMB: u32 = 102;
const SONG_TAG_PEAK3_AMB: u32 = 103;

/// The music strings and `.bss` hash-name pointer (`str_hud_f`, at 0x4a3660).
const STR_PEAK1_AMB: u32 = 0x0048_2a38;
const STR_PEAK2_AMB: u32 = 0x0048_2a48;
const STR_PEAK3_AMB: u32 = 0x0048_2a58;
const STR_PEAK1_B: u32 = 0x004a_3630;
const STR_PEAK2_B: u32 = 0x004a_3638;
const STR_PEAK3_B: u32 = 0x004a_3640;
const STR_HUD_F: u32 = 0x004a_3660;

/// The loading-screen bank name pointer global (`gp + 0x534`).
const GP_LOADING_SCREEN_BANK_NAME: u32 = 0x534;
/// The application pointer global (`gp - 0x848`).
const GP_APP: u32 = 0x848;
/// `cSSXApp`: the game pointer at `+0x84`.
const APP_GAME: u32 = 0x84;
/// `cGame`: the UI engine at `+0x48`.
#[cfg(test)]
const GAME_UI: u32 = 0x48;
/// `cUIEngine`: the state stack at `+0x18`.
const UI_STATE_STACK: u32 = 0x18;
/// `cUIState`: the vtable pointer at `+0x8`; the `handleEvent` slot at `+0xc0/+0xc4`.
const UI_STATE_VT: u32 = 0x8;
const UI_HANDLE_EVENT_SLOT: u32 = 0xc0;
const UI_HANDLE_EVENT_ARG: u32 = 5;

/// `cBankManager`: the `cBankMonitor` base (`cAsyncSys` is 0x1D8 bytes) and its play-option
/// stack fields (offsets relative to the bank manager).
const BM_MONITOR: u32 = 0x1d8;
#[cfg(test)]
const BM_INST: u32 = 0x1f4;
#[cfg(test)]
const BM_CURRENT: u32 = 0x1f8;
const BM_POSITION: u32 = 0x1fc;
#[cfg(test)]
const BM_POS_STATIC: u32 = 0x20c;
#[cfg(test)]
const BM_BASE_VOL: u32 = 0x210;
#[cfg(test)]
const BM_VOL_CONTROL: u32 = 0x214;
const BM_CALLBACK: u32 = 0x218;
#[cfg(test)]
const BM_PTR: u32 = 0x238;
#[cfg(test)]
const BM_VIEWPORT: u32 = 0x23c;
#[cfg(test)]
const BM_VANISH: u32 = 0x240;
#[cfg(test)]
const BM_RADIUS: u32 = 0x244;
#[cfg(test)]
const BM_DELAY: u32 = 0x248;
#[cfg(test)]
const BM_EXTERNAL_VOL: u32 = 0x24c;
#[cfg(test)]
const BM_MAP_TO_MAX_VOL: u32 = 0x250;
#[cfg(test)]
const BM_CLOSE_ON_END: u32 = 0x254;
#[cfg(test)]
const BM_TWO_PLAYER_PAN: u32 = 0x258;
#[cfg(test)]
const BM_TWO_PLAYER_SIDE: u32 = 0x25c;
/// `cSndPlayOpts.mDefault` (the copy source) and the size of a play-option entry.
const BM_DEFAULT: u32 = 0x1dc;
const SNDPLAYOPTS_SIZE: u32 = 0x18;
/// The first byte of a play-option entry is its signed `vol`.
const SNDPLAYOPTS_VOL: u32 = 0;
/// `cBankMonitor`'s virtual-base pointer to `cSoundSys` sits at its offset 0.
const BM_SOUND_SYS_VBASE: u32 = 0;
/// The maximum volume (127) and the pushed sound's patch (0) and bank (13).
const MAX_VOLUME: u32 = 0x7f;
const PUSHED_BANK: u32 = 0xd;
const PUSHED_PATCH: u32 = 0;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A word of the audio system at `audio` (the allocation's start), by field.
fn rd_audio(c: &mut Cpu, audio: u32, field: impl FnOnce(&SsxAudio) -> i32) -> u32 {
    read_audio(c, audio, |a| field(a) as u32)
}

/// Store a word of the audio system at `audio`, by field.
fn wr_audio(c: &mut Cpu, audio: u32, field: impl FnOnce(&mut SsxAudio) -> &mut i32, v: u32) {
    with_audio(c, audio, |a| *field(a) = v as i32);
}

/// A word of the audio system around the bank manager `bank` (its play-option stack).
fn bm_word(c: &mut Cpu, bank: u32, field: impl FnOnce(&SsxAudio) -> u32) -> u32 {
    read_audio_base(c, bank, BANK_MANAGER, field)
}

/// Change the audio system around the bank manager `bank`.
fn bm_mut(c: &mut Cpu, bank: u32, f: impl FnOnce(&mut SsxAudio)) {
    with_audio_base(c, bank, BANK_MANAGER, f);
}

fn set_audio_string_tag(c: &mut Cpu, sys: u32, name: u32, bank: u32, tag: u32) -> R<()> {
    let monitor = sys.wrapping_add(AUDIO_MUSIC_SYS);
    let vt = rd32(c, sys.wrapping_add(AUDIO_MUSIC_VT));
    let delta = c.lh(vt.wrapping_add(0x10)) as u32;
    let this = monitor.wrapping_add(delta);
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, sys, bank, 0)?;
    let f = rd32(c, vt.wrapping_add(0x14));
    gcall(c, f, [this, name, 0xc, gain, 0])?;
    crate::bankmonitor_3::call_music_player_set_song_tag(c, monitor, tag)?;
    Ok(())
}

/// The music system's `SetMusicState` virtual (slot 4 at `+0x20/+0x24` of the vtable).
fn set_music_state(c: &mut Cpu, sys: u32, state: u32) -> R<()> {
    let monitor = sys.wrapping_add(AUDIO_MUSIC_SYS);
    let vt = rd32(c, sys.wrapping_add(AUDIO_MUSIC_VT));
    let delta = c.lh(vt.wrapping_add(0x20)) as u32;
    let f = rd32(c, vt.wrapping_add(0x24));
    gcall(c, f, [monitor.wrapping_add(delta), state])?;
    Ok(())
}

/// The `cStreamSys` the music system's `_vb$10cStreamSys` names (`sys + 0x118`).
fn stream_sys(c: &mut Cpu, sys: u32) -> u32 {
    audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE)
}

/// The `cBankManager` a `cStreamSys`'s `_vb$12cBankManager` (its first word) names.
fn stream_bank_manager(c: &mut Cpu, stream: u32) -> u32 {
    vbase(c, stream)
}

/// The `cBankManager` `cBankSys::_vb$12cBankManager` names (`sys + 0x0`).
fn bank_sys_manager(c: &mut Cpu, sys: u32) -> u32 {
    audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE)
}

/// The `cSoundSys` pointer reached from the audio system's music-system virtual base chain
/// (the bank monitor's `cSndPlayOpts::_vb$9cSoundSys` at the end).
fn sound_sys_ptr(c: &mut Cpu, sys: u32) -> u32 {
    let stream = stream_sys(c, sys);
    let bank = stream_bank_manager(c, stream);
    vbase(c, bank.wrapping_add(BM_MONITOR + BM_SOUND_SYS_VBASE))
}

// --- The audio functions. ---------------------------------------------------------------------

/// `void cSSXAudio::StartLocationMusic(int startEvent, int skipPeakTheme, int type, int
/// requestLine)` (0x28cf98; `SSXAudioSystem_PlayMusic`): clear the music-event words, then
/// start the mountain ambience (radio mode 2), the peak theme (at a station, no skip, no request
/// line, not a peak challenge), or the current playlist song, and reset the music fade for the
/// focus rider.
pub fn ssx_audio_system_play_music(
    c: &mut Cpu,
    sys: u32,
    start_event: u32,
    skip_peak_theme: u32,
    type_arg: u32,
    request_line: u32,
) -> R<()> {
    let replay = crate::audio_update::call_is_replay_playing(c)?;
    if replay != 0 && rd_audio(c, sys, |a| a.replay_music_started) == 0 {
        return Ok(());
    }
    let radio = rd_audio(c, sys, |a| a.radio_mode_id);
    wr_audio(c, sys, |a| &mut a.pathfinder_can_change_volume, 0);
    wr_audio(c, sys, |a| &mut a.music_event_owner, PEAK_FROM_LOCATION);
    wr_audio(c, sys, |a| &mut a.rider_music_event, 0);
    wr_audio(c, sys, |a| &mut a.next_rider_music_event, 0);
    let monitor = sys.wrapping_add(AUDIO_MUSIC_SYS);

    if radio == RADIO_MODE_MOUNTAIN {
        let peak = if type_arg == PEAK_FROM_LOCATION {
            let _lib = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
            let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
            let record = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
            let location = rd32(c, record);
            crate::soundsys_25::call_ssx_audio_system_track_to_category(c, location)?
        } else {
            type_arg
        };
        let (name, tag) = match peak {
            1 => (STR_PEAK1_AMB, SONG_TAG_PEAK1_AMB),
            2 => (STR_PEAK2_AMB, SONG_TAG_PEAK2_AMB),
            _ => (STR_PEAK3_AMB, SONG_TAG_PEAK3_AMB),
        };
        set_audio_string_tag(c, sys, name, 8, tag)?;
        crate::bankmonitor_3::call_music_player_set_song_field50(c, monitor)?;
        wr_audio(c, sys, |a| &mut a.pathfinder_can_change_volume, 1);
        crate::bankmonitor_2::call_music_player_set_song_field54(c, monitor, 0)?;
        crate::bankmonitor_4::call_music_player_path_cmd_a(c, monitor, MAX_VOLUME)?;
        return Ok(());
    }

    // The race location record: only its first word (locationID) is read.
    let _instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let record = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let location = c.lw(record);
    let location_below_hub = (location as i64) < 17;

    let peak_theme = !location_below_hub
        && skip_peak_theme == 0
        && request_line == 0
        && crate::bankmanager_2::call_ssx_audio_system_is_race_type6_to11(c)? == 0;
    if !peak_theme {
        // Default: play the current playlist song on the music control.
        let vt = rd32(c, sys.wrapping_add(AUDIO_MUSIC_VT));
        let delta = c.lh(vt.wrapping_add(0x10)) as u32;
        let this = monitor.wrapping_add(delta);
        let gain = crate::audio_update::call_get_channel_gain_ptr(c, sys, 1, 0)?;
        let f = rd32(c, vt.wrapping_add(0x14));
        gcall(c, f, [this, 0, 0xc, gain, 0])?;
        let current_song = rd_audio(c, sys, |a| a.music_current_song_num);
        wr_audio(c, sys, |a| &mut a.last_playlist_song, current_song);
        let sed = crate::bankmonitor_3::call_music_player_get_selected_song_sed_value(c, monitor)?;
        wr_audio(c, sys, |a| &mut a.song_announce_num, sed);
        crate::bankmonitor_2::call_music_player_set_song_field54(c, monitor, 1)?;
        let mut event = start_event;
        if request_line != 0 && !location_below_hub {
            event = 0x24;
        }
        set_music_state(c, sys, event)?;
        let rider = crate::audio_update::call_find_rider(c, PEAK_FROM_LOCATION)?;
        call_ssx_audio_system_reset_music_fade_in(c, sys, rider)?;
        return Ok(());
    }

    // Peak theme at a station.
    let _lib = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let record = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let location = rd32(c, record);
    let peak = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, location)?;
    let (name, tag) = match peak {
        1 => (STR_PEAK1_B, SONG_TAG_PEAK1),
        2 => (STR_PEAK2_B, SONG_TAG_PEAK2),
        _ => (STR_PEAK3_B, SONG_TAG_PEAK3),
    };
    set_audio_string_tag(c, sys, name, 1, tag)?;
    crate::bankmonitor_2::call_music_player_set_song_field54(c, monitor, 1)?;
    set_music_state(c, sys, 0xc)?;
    crate::bankmonitor_4::call_music_player_path_cmd_a(c, monitor, MAX_VOLUME)?;
    Ok(())
}

/// `int cSSXAudio::GetSongCategory()` (0x28d8a0; `SSXAudioSystem_GetTrackMusicGroup`): the
/// current race's song category 0..4 from the BE race location and game-event predicates.
pub fn ssx_audio_system_get_track_music_group(c: &mut Cpu, _sys: u32) -> R<u32> {
    let _instance = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let record = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let location = rd32(c, record);
    if crate::soundsys_4::call_ssx_audio_system_is_race_type6_to8(c)? != 0 {
        return Ok(0);
    }
    if crate::soundsys_4::call_ssx_audio_system_is_race_type9_to11(c)? != 0 {
        return Ok(1);
    }
    if crate::bankmanager_2::call_ssx_audio_system_is_track_id_group0(c, location)? != 0 {
        return Ok(0);
    }
    if crate::bankmanager_2::call_ssx_audio_system_is_track_id_group1(c, location)? != 0 {
        return Ok(1);
    }
    if crate::bankmanager_2::call_ssx_audio_system_is_track_id_group2(c, location)? != 0 {
        return Ok(2);
    }
    if crate::bankmanager_2::call_ssx_audio_system_is_track_id_group3(c, location)? != 0 {
        Ok(3)
    } else {
        Ok(4)
    }
}

/// `func_0028F108(cSSXAudio* self, cRider* rider)` (0x28f108; `SSXAudioSystem_ResetMusicFadeIn`):
/// clears the music ramp counter (`+0x628c`) and returns whether the rider's character level is
/// non-zero. The rider argument stays in `a1` for `cSSXAudio_GetCharacterLevel` (which reads it
/// from there), while `a0` is the audio system as the old body leaves it.
pub fn ssx_audio_system_reset_music_fade_in(c: &mut Cpu, sys: u32, rider: u32) -> R<u32> {
    let tier = crate::ssxaudio_3::call_ssx_audio_system_get_rider_rating_tier(c, sys, rider)?;
    wr_audio(c, sys, |a| &mut a.music_ramp_counter, 0);
    Ok(u32::from(tier != 0))
}

/// `void cSSXAudio::EnterMapScreen()` (0x28f5b8; `SSXAudioSystem_OnEventSelectEnter`): on the
/// map screen, pause the SFX (unless a scripted DJ line runs), play menu sound 9 and, outside
/// the mountain radio mode, fade the song, start the loading-screen loop and set the music state
/// to 0 at full volume.
pub fn ssx_audio_system_on_event_select_enter(c: &mut Cpu, sys: u32) -> R<()> {
    wr_audio(c, sys, |a| &mut a.paused_sfx_for_map_screen, 0);
    if rd_audio(c, sys, |a| a.audio_paused) != 0 {
        return Ok(());
    }
    if crate::asyncsys::call_ssx_audio_system_is_in_game(c)? == 0 {
        return Ok(());
    }
    if rd_audio(c, sys, |a| a.scripted_dj_line) == 0 {
        ssx3_game_fe::menu_audio_control_support::call_pause_sfx_adapter(c, sys)?;
        wr_audio(c, sys, |a| &mut a.paused_sfx_for_map_screen, 1);
    }
    crate::soundsys_26::call_ssx_audio_system_play_fe_sound(c, sys, 9)?;
    let monitor = sys.wrapping_add(AUDIO_MUSIC_SYS);
    if rd_audio(c, sys, |a| a.radio_mode_id) != RADIO_MODE_MOUNTAIN {
        ssx3_game_fe::menu_audio_control_support::call_fade_out_adapter(c, monitor, 0x3f80_0000)?;
        call_ssx_audio_system_play_loading_screen_loop(c, sys)?;
        set_music_state(c, sys, 0)?;
        crate::bankmonitor_4::call_music_player_path_cmd_a(c, monitor, MAX_VOLUME)?;
    }
    Ok(())
}

/// `void cSSXAudio::LoadLoadingScreenBank()` (0x28f700): loads bank 13 with the loading-screen
/// bank name global through the bank manager reached from the music system's virtual base.
pub fn ssx_audio_system_load_loading_screen_bank(c: &mut Cpu, sys: u32) -> R<()> {
    let gp = c.g[ssx3_ee_rt::cpu::reg::GP][0] as u32;
    let name = rd32(c, gp.wrapping_add(GP_LOADING_SCREEN_BANK_NAME));
    let stream = stream_sys(c, sys);
    let bank_manager = stream_bank_manager(c, stream);
    crate::bankmanager_3::call_snd_bank_man_load_bank_2(c, bank_manager, 13, name, 0)?;
    Ok(())
}

/// `void cSSXAudio::StartLoadingLoop()` (0x28f768; `SSXAudioSystem_PlayLoadingScreenLoop`):
/// pushes a play-option level (bank 13, patch 0) on the shared bank manager's monitor stack,
/// sets its base volume to 127 and its clamped current volume, records music volume control 1
/// as its volume control, plays the pushed sound and stores its handle at `+0x62a8`.
pub fn ssx_audio_system_play_loading_screen_loop(c: &mut Cpu, sys: u32) -> R<()> {
    let bank = bank_sys_manager(c, sys);
    let new_inst = bm_word(c, bank, |a| a.opts_inst as u32).wrapping_add(1);
    bm_mut(c, bank, |a| a.opts_inst = new_inst as i32);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let current = bm_word(c, bank, |a| a.opts_current);
    let dst = current.wrapping_add(inst.wrapping_mul(SNDPLAYOPTS_SIZE));
    let src = bank.wrapping_add(BM_DEFAULT);
    let w0 = Addr(src).read_u64_unaligned(c);
    let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, w0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dst.wrapping_add(16)).write_u64_unaligned(c, w2);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    // `mPosition[mInst] = 0`, the array inline in the object.
    if (inst as usize) < 4 {
        bm_mut(c, bank, |a| a.opts_position[inst as usize] = 0);
    } else {
        wr32(
            c,
            bank.wrapping_add(BM_POSITION)
                .wrapping_add(inst.wrapping_mul(4)),
            0,
        );
    }
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let pos_static = bm_word(c, bank, |a| a.opts_pos_static);
    wr32(c, pos_static.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let base_vol = bm_word(c, bank, |a| a.opts_base_vol);
    let current = bm_word(c, bank, |a| a.opts_current);
    let vol = c.lb(current
        .wrapping_add(inst.wrapping_mul(SNDPLAYOPTS_SIZE))
        .wrapping_add(SNDPLAYOPTS_VOL)) as u32;
    wr32(c, base_vol.wrapping_add(inst.wrapping_mul(4)), vol);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let vol_control = bm_word(c, bank, |a| a.opts_vol_control);
    wr32(c, vol_control.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let callback = bank
        .wrapping_add(BM_CALLBACK)
        .wrapping_add(inst.wrapping_mul(8));
    c.lend_at(&[callback], |c| {
        ssx3_game_libc::mem::call_memset(c, callback, 0, 8)
    })?;

    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let ptr = bm_word(c, bank, |a| a.opts_ptr);
    wr32(c, ptr.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let viewport = bm_word(c, bank, |a| a.opts_viewport);
    wr32(c, viewport.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let vanish = bm_word(c, bank, |a| a.opts_vanish);
    wr32(c, vanish.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let radius = bm_word(c, bank, |a| a.opts_radius);
    wr32(c, radius.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let delay = bm_word(c, bank, |a| a.opts_delay);
    let delay_entry = delay.wrapping_add(inst.wrapping_mul(0x10));
    wr32(c, delay_entry.wrapping_add(4), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let delay = bm_word(c, bank, |a| a.opts_delay);
    let delay_entry = delay.wrapping_add(inst.wrapping_mul(0x10));
    wr32(c, delay_entry, 100);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let delay = bm_word(c, bank, |a| a.opts_delay);
    let delay_entry = delay.wrapping_add(inst.wrapping_mul(0x10));
    wr32(c, delay_entry.wrapping_add(8), 90);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let delay = bm_word(c, bank, |a| a.opts_delay);
    let delay_entry = delay.wrapping_add(inst.wrapping_mul(0x10));
    wr32(c, delay_entry.wrapping_add(0xc), 50);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let external = bm_word(c, bank, |a| a.opts_external_vol);
    wr32(c, external.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let pan = bm_word(c, bank, |a| a.opts_two_player_pan);
    wr32(c, pan.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let side = bm_word(c, bank, |a| a.opts_two_player_side);
    wr32(c, side.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let map_to_max = bm_word(c, bank, |a| a.opts_map_to_max_vol);
    wr32(c, map_to_max.wrapping_add(inst.wrapping_mul(4)), MAX_VOLUME);
    let inst = bm_word(c, bank, |a| a.opts_inst as u32);
    let close_on_end = bm_word(c, bank, |a| a.opts_close_on_end);
    wr32(c, close_on_end.wrapping_add(inst.wrapping_mul(4)), 1);

    // `audio->mBank[mInst] = 13`, `audio->mPatch[mInst] = 0`.
    let sys_bank = bank_sys_manager(c, sys);
    let bank_array = read_audio(c, sys, |a| a.bank_sys_bank);
    let inst = bm_word(c, sys_bank, |a| a.opts_inst as u32);
    wr32(
        c,
        bank_array.wrapping_add(inst.wrapping_mul(4)),
        PUSHED_BANK,
    );
    let sys_bank = bank_sys_manager(c, sys);
    let patch_array = read_audio(c, sys, |a| a.bank_sys_patch);
    let inst = bm_word(c, sys_bank, |a| a.opts_inst as u32);
    wr32(
        c,
        patch_array.wrapping_add(inst.wrapping_mul(4)),
        PUSHED_PATCH,
    );

    // The stream system's virtual base pointer reaches the bank manager.
    let stream = stream_sys(c, sys);
    let stream_bank = stream_bank_manager(c, stream);
    let inst = bm_word(c, stream_bank, |a| a.opts_inst as u32);
    let stream_base_vol = bm_word(c, stream_bank, |a| a.opts_base_vol);
    wr32(
        c,
        stream_base_vol.wrapping_add(inst.wrapping_mul(4)),
        MAX_VOLUME,
    );

    // Clamp the pushed level's current volume: max(min(base vol, 127), 0). The old body
    // recomputes the destination index and the base-volume slot after the store above, so a
    // base-volume pointer aliasing the instance word changes the index seen here.
    let current_index = bm_word(c, stream_bank, |a| a.opts_inst as u32);
    let base_index = bm_word(c, stream_bank, |a| a.opts_inst as u32);
    let base_vol = bm_word(c, stream_bank, |a| a.opts_base_vol);
    let current_ptr = bm_word(c, stream_bank, |a| a.opts_current);
    let base_value = c.lw(base_vol.wrapping_add(base_index.wrapping_mul(4))) as i64;
    let clamped = if base_value < 127 {
        let check_index = bm_word(c, stream_bank, |a| a.opts_inst as u32);
        let check_value = c.lw(base_vol.wrapping_add(check_index.wrapping_mul(4))) as i64;
        if check_value < 0 {
            0u32
        } else {
            let byte_index = bm_word(c, stream_bank, |a| a.opts_inst as u32);
            c.lbu(base_vol.wrapping_add(byte_index.wrapping_mul(4))) as u32
        }
    } else {
        MAX_VOLUME
    };
    let cur_entry = current_ptr.wrapping_add(current_index.wrapping_mul(SNDPLAYOPTS_SIZE));
    c.sb(cur_entry.wrapping_add(SNDPLAYOPTS_VOL), clamped as u64);

    // Music volume control 1 on the pushed level, then play it and record its handle.
    let stream_again = stream_sys(c, sys);
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, sys, 1, 0)?;
    let bank2 = stream_bank_manager(c, stream_again);
    let inst = bm_word(c, bank2, |a| a.opts_inst as u32);
    let vol_control = bm_word(c, bank2, |a| a.opts_vol_control);
    wr32(c, vol_control.wrapping_add(inst.wrapping_mul(4)), gain);
    let handle = crate::soundsys_15::call_audio_play_pushed_sound(c, sys)?;
    wr_audio(c, sys, |a| &mut a.loading_loop_handle, handle);
    Ok(())
}

/// `void cSSXAudio::PickRandomSong()` (0x28d488; `SSXAudioSystem_SelectRandomSong`): pick a
/// random song index in `[0, mNumFESongs)` by `SndRand`, step 1..11 active songs forward in the
/// current category, and if the result is the last playlist song, step once more with the
/// filter and, when still the same, once without it.
pub fn ssx_audio_system_select_random_song(c: &mut Cpu, sys: u32) -> R<()> {
    let count = rd_audio(c, sys, |a| a.music_num_fe_songs);
    let previous = rd_audio(c, sys, |a| a.last_playlist_song);
    let _soundsys = sound_sys_ptr(c, sys);
    let r1 = crate::bankmonitor::call_audio_rand(c)? & 0x7fff;
    let product = (r1 as i32).wrapping_mul(count as i32) as u32;
    let quotient = product / 0x7fff;
    wr_audio(c, sys, |a| &mut a.music_current_song_num, quotient);
    let _soundsys = sound_sys_ptr(c, sys);
    let r2 = crate::bankmonitor::call_audio_rand(c)? & 0x7fff;
    let product = (r2 as i32).wrapping_mul(10) as u32;
    let steps = (product / 0x7fff).wrapping_add(1);
    let monitor = sys.wrapping_add(AUDIO_MUSIC_SYS);
    for _ in 0..steps {
        let category = call_ssx_audio_system_get_track_music_group(c, sys)?;
        crate::bankmonitor_9::call_music_player_select_next_song(c, monitor, 1, category)?;
    }
    let current = rd_audio(c, sys, |a| a.music_current_song_num);
    if previous == current {
        let category = call_ssx_audio_system_get_track_music_group(c, sys)?;
        crate::bankmonitor_9::call_music_player_select_next_song(c, monitor, 1, category)?;
        let current = rd_audio(c, sys, |a| a.music_current_song_num);
        if previous == current {
            crate::bankmonitor_9::call_music_player_select_next_song(c, monitor, 0, 0)?;
        }
    }
    Ok(())
}

/// `void cSSXAudio::PlaySong(const char* songName, int bankIndex, float* volumeControl, int
/// syncLoad)` (0x28f478; `SSXAudioSystem_OnSongChanged`): `cMusicSys::PlaySong` on the embedded
/// music system (forwarding all four arguments), then when the applied music volume is above
/// zero, find the `"hud"` UI state on the application's game UI state stack (hash
/// `GetHashValue32("hud")`) and send it `handleEvent(5, 0)` through its vtable slot at
/// `+0xc0/+0xc4`.
pub fn ssx_audio_system_on_song_changed(
    c: &mut Cpu,
    sys: u32,
    song_name: u32,
    bank_index: u32,
    volume_control: u32,
    sync_load: u32,
) -> R<()> {
    let monitor = sys.wrapping_add(AUDIO_MUSIC_SYS);
    crate::bankmonitor_9::call_music_player_play_song(
        c,
        monitor,
        song_name,
        bank_index,
        volume_control,
        sync_load,
    )?;
    crate::ssxaudio::call_ssx_audio_system_get_channel_gain(c, sys, 1, 0)?;
    // `clear f1; c.lt.s f1, f0; bc1f` leaves only when 0.0 < volume (by the PS2 float key).
    if !FpuF32::ZERO.lt(FpuF32(c.f[0])) {
        return Ok(());
    }
    let gp = c.g[ssx3_ee_rt::cpu::reg::GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    if game == 0 {
        return Ok(());
    }
    let ui = c.read_object::<GameModule, _>(game, |g| g.ui_engine);
    if ui == 0 {
        return Ok(());
    }
    let list = ui.wrapping_add(UI_STATE_STACK);
    if list == 0 {
        return Ok(());
    }
    let hash = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, STR_HUD_F)?;
    let hud = gcall(c, UI_STATE_STACK_FIND_STATE, [list, hash])?;
    if hud == 0 {
        return Ok(());
    }
    let vt = rd32(c, hud.wrapping_add(UI_STATE_VT));
    let delta = c.lh(vt.wrapping_add(UI_HANDLE_EVENT_SLOT)) as u32;
    let f = rd32(c, vt.wrapping_add(UI_HANDLE_EVENT_SLOT + 4));
    gcall(c, f, [hud.wrapping_add(delta), UI_HANDLE_EVENT_ARG, 0])?;
    Ok(())
}

/// `int cBankInstance::OnAsyncMainMemSize()` (0x28b928; `SndBank_GetBufferSize`): the bank
/// instance's main-memory size word (`+0x14`).
pub fn snd_bank_get_buffer_size(c: &mut Cpu, bank: u32) -> u32 {
    rd32(c, bank.wrapping_add(0x14))
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_value(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[ssx3_ee_rt::cpu::reg::RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_play_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_music)
}

fn e_ssx_audio_system_play_music(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_music(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_on_event_select_enter(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_event_select_enter)
}

fn e_ssx_audio_system_on_event_select_enter(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_on_event_select_enter(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_load_loading_screen_bank(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_load_loading_screen_bank)
}

fn e_ssx_audio_system_load_loading_screen_bank(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_load_loading_screen_bank(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_play_loading_screen_loop(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_loading_screen_loop)
}

fn e_ssx_audio_system_play_loading_screen_loop(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_loading_screen_loop(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_select_random_song(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_select_random_song)
}

fn e_ssx_audio_system_select_random_song(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_select_random_song(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_on_song_changed(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_song_changed)
}

fn e_ssx_audio_system_on_song_changed(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_on_song_changed(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_get_track_music_group(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_track_music_group)
}

fn e_ssx_audio_system_get_track_music_group(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_get_track_music_group(
        c,
        a.w(0),
    )?))
}

fn a_ssx_audio_system_reset_music_fade_in(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_reset_music_fade_in)
}

fn e_ssx_audio_system_reset_music_fade_in(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_reset_music_fade_in(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_snd_bank_get_buffer_size(c: &mut Cpu) {
    adapt(c, e_snd_bank_get_buffer_size)
}

fn e_snd_bank_get_buffer_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(snd_bank_get_buffer_size(c, a.w(0))))
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_PlayMusic called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_play_music(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028cf98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_play_music)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[ssx3_ee_rt::cpu::reg::RA][0];
        let r = ssx_audio_system_play_music(c, x0, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SelectRandomSong called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_select_random_song(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_select_random_song)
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
        let r = ssx_audio_system_select_random_song(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetTrackMusicGroup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_track_music_group(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d8a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_track_music_group)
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
        let r = ssx_audio_system_get_track_music_group(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ResetMusicFadeIn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_reset_music_fade_in(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028f108;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_reset_music_fade_in)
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
        let r = ssx_audio_system_reset_music_fade_in(c, x0, x1);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_PlayLoadingScreenLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_play_loading_screen_loop(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028f768;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_play_loading_screen_loop)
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
        let r = ssx_audio_system_play_loading_screen_loop(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_GetBufferSize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_get_buffer_size(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b928;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_get_buffer_size)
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
        let v = snd_bank_get_buffer_size(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_cf98,
        a_ssx_audio_system_play_music,
        "SSXAudioSystem_PlayMusic",
    ),
    (
        0x0028_d8a0,
        a_ssx_audio_system_get_track_music_group,
        "SSXAudioSystem_GetTrackMusicGroup",
    ),
    (
        0x0028_f108,
        a_ssx_audio_system_reset_music_fade_in,
        "SSXAudioSystem_ResetMusicFadeIn",
    ),
    (
        0x0028_f5b8,
        a_ssx_audio_system_on_event_select_enter,
        "SSXAudioSystem_OnEventSelectEnter",
    ),
    (
        0x0028_f700,
        a_ssx_audio_system_load_loading_screen_bank,
        "SSXAudioSystem_LoadLoadingScreenBank",
    ),
    (
        0x0028_f768,
        a_ssx_audio_system_play_loading_screen_loop,
        "SSXAudioSystem_PlayLoadingScreenLoop",
    ),
    (
        0x0028_d488,
        a_ssx_audio_system_select_random_song,
        "SSXAudioSystem_SelectRandomSong",
    ),
    (
        0x0028_f478,
        a_ssx_audio_system_on_song_changed,
        "SSXAudioSystem_OnSongChanged",
    ),
    (
        0x0028_b928,
        a_snd_bank_get_buffer_size,
        "SndBank_GetBufferSize",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3};
    use ssx3_ee_rt::cpu::sx;

    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x2150;
    const MAGIC: u32 = 0x5e20_0006;

    // Fixture addresses (all inside DATA + 0x10000 .. DATA + 0x40000).
    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const J_SONG_A1: u32 = FIX + 0x10;
    const J_SONG_A2: u32 = FIX + 0x14;
    const J_SONG_A3: u32 = FIX + 0x18;
    const J_SONG_T0: u32 = FIX + 0x1c;
    const J_PLAY_T0: u32 = FIX + 0x20;
    const RAND_COUNTER: u32 = FIX + 0x30;
    const RAND_SEQ: u32 = FIX + 0x40;
    const NEXT_COUNTER: u32 = FIX + 0x60;
    const NEXT_SEQ: u32 = FIX + 0x70;
    const NEXT_WRITE: u32 = FIX + 0x90;
    const NEXT_MOUNT_OFF: u32 = 0x3f0;
    const A_REPLAY: u32 = FIX + 0xa0;
    const A_PEAK: u32 = FIX + 0xa4;
    const A_PRED_TIME: u32 = FIX + 0xa8;
    const A_PRED_POINTS: u32 = FIX + 0xac;
    const A_PRED_RACE: u32 = FIX + 0xb0;
    const A_PRED_SLOPE: u32 = FIX + 0xb4;
    const A_PRED_BIG: u32 = FIX + 0xb8;
    const A_PRED_HALF: u32 = FIX + 0xbc;
    const A_TIER: u32 = FIX + 0xc0;
    const A_IN_GAME: u32 = FIX + 0xc4;
    const A_PEAK_CHALLENGE: u32 = FIX + 0xc8;
    const A_SED: u32 = FIX + 0xcc;
    const A_HANDLE: u32 = FIX + 0xd0;
    const A_CATEGORY: u32 = FIX + 0xd4;
    const A_VOLUME_BITS: u32 = FIX + 0xd8;
    const A_HUD: u32 = FIX + 0xdc;
    const A_HASH: u32 = FIX + 0xe0;
    const A_RIDER: u32 = FIX + 0xe4;
    const A_FADE_ANSWER: u32 = FIX + 0xe8;

    const BE_INSTANCE: u32 = FIX + 0x200;
    const BE_IFACE: u32 = FIX + 0x210;
    const BE_LIBRARY: u32 = FIX + 0x220;
    const LOC_REC: u32 = FIX + 0x300;
    const GAIN_TMP: u32 = FIX + 0x400;
    const RIDER_CONST: u32 = FIX + 0x440;
    const LOCATION_DEFAULT: u32 = FIX + 0x500;

    const SYS: u32 = FIX + 0x2_000;
    const BANK1: u32 = FIX + 0xa_000;
    const BANK2: u32 = FIX + 0xb_000;
    const P_STREAM: u32 = FIX + 0xc_000;
    const VTABLE: u32 = FIX + 0xc_100;
    const LOC_REC2: u32 = FIX + 0xc_200;
    const CUR1: u32 = FIX + 0xd_000;
    const CUR2: u32 = FIX + 0xe_000;
    const POS_STATIC: u32 = FIX + 0xf_000;
    const BASE_VOL1: u32 = FIX + 0xf_100;
    const BASE_VOL2: u32 = FIX + 0xf_200;
    const VOL_CONTROL: u32 = FIX + 0xf_400;
    const ARR_PTR: u32 = FIX + 0xf_500;
    const ARR_VIEW: u32 = FIX + 0xf_600;
    const ARR_VANISH: u32 = FIX + 0xf_700;
    const ARR_RADIUS: u32 = FIX + 0xf_800;
    const ARR_DELAY: u32 = FIX + 0xf_900;
    const ARR_EXT: u32 = FIX + 0xf_a00;
    const ARR_MAP: u32 = FIX + 0xf_b00;
    const ARR_CLOSE: u32 = FIX + 0xf_c00;
    const ARR_PAN: u32 = FIX + 0xf_d00;
    const ARR_SIDE: u32 = FIX + 0xf_e00;
    const ARR_MBANK: u32 = FIX + 0xf_f00;
    const ARR_MPATCH: u32 = FIX + 0x10_000;
    const APP: u32 = FIX + 0x11_000;
    const GAME: u32 = FIX + 0x11_100;
    const UI: u32 = FIX + 0x11_200;
    const HUD: u32 = FIX + 0x11_300;
    const HUD_VT: u32 = FIX + 0x11_400;

    // Real functions with override slots, used as the music vtable targets.
    const VMETH_PLAY_SONG: u32 = 0x0011_d660;
    const VMETH_STATE: u32 = 0x0011_d640;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, r) in R.iter().enumerate() {
            c.g[*r][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn delta(r: &mut Rng) -> u32 {
        ((r.next_u32() as i16 as i32) & !3) as u32
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn ret_v(c: &mut Cpu, v: u32) {
        c.g[ssx3_ee_rt::cpu::reg::V0][0] = sx(v);
        c.pc = c.g[ssx3_ee_rt::cpu::reg::RA][0] as u32;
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
        fake_is_replay,
        s07,
        OVERRIDE_00288AE0,
        f_00288ae0__generated,
        |c| c.bus.read32(A_REPLAY)
    );
    fake_fn!(
        fake_get_be,
        s07,
        OVERRIDE_0028B1E8,
        f_0028b1e8__generated,
        |c| BE_LIBRARY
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
        fake_track,
        s01,
        OVERRIDE_00144BC0,
        f_00144bc0__generated,
        |c| LOC_REC
    );
    fake_fn!(
        fake_peak_bit,
        s08,
        OVERRIDE_002A1E20,
        f_002a1e20__generated,
        |c| c.bus.read32(A_PEAK)
    );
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
        fake_request_overlay,
        s08,
        OVERRIDE_002B46D0,
        f_002b46d0__generated,
        |c| 0
    );
    fake_fn!(
        fake_set_volume_enabled,
        s08,
        OVERRIDE_002B3CC0,
        f_002b3cc0__generated,
        |c| 0
    );
    fake_fn!(
        fake_set_volume,
        s08,
        OVERRIDE_002B3C28,
        f_002b3c28__generated,
        |c| 0
    );
    fake_fn!(
        fake_get_sed,
        s08,
        OVERRIDE_002B4908,
        f_002b4908__generated,
        |c| c.bus.read32(A_SED)
    );
    fake_fn!(
        fake_peak_challenge,
        s08,
        OVERRIDE_002A42C8,
        f_002a42c8__generated,
        |c| c.bus.read32(A_PEAK_CHALLENGE)
    );
    fake_fn!(
        fake_find_rider,
        s07,
        OVERRIDE_00285D98,
        f_00285d98__generated,
        |c| c.bus.read32(A_RIDER)
    );
    fake_fn!(
        fake_reset_fade,
        s07,
        OVERRIDE_0028F108,
        f_0028f108__generated,
        |c| c.bus.read32(A_FADE_ANSWER)
    );

    fake_fn!(
        fake_pred_time,
        s08,
        OVERRIDE_002A4318,
        f_002a4318__generated,
        |c| c.bus.read32(A_PRED_TIME)
    );
    fake_fn!(
        fake_pred_points,
        s08,
        OVERRIDE_002A4368,
        f_002a4368__generated,
        |c| c.bus.read32(A_PRED_POINTS)
    );
    fake_fn!(
        fake_pred_race,
        s08,
        OVERRIDE_002A40E0,
        f_002a40e0__generated,
        |c| c.bus.read32(A_PRED_RACE)
    );
    fake_fn!(
        fake_pred_slope,
        s08,
        OVERRIDE_002A4158,
        f_002a4158__generated,
        |c| c.bus.read32(A_PRED_SLOPE)
    );
    fake_fn!(
        fake_pred_big,
        s08,
        OVERRIDE_002A41C8,
        f_002a41c8__generated,
        |c| c.bus.read32(A_PRED_BIG)
    );
    fake_fn!(
        fake_pred_half,
        s08,
        OVERRIDE_002A4238,
        f_002a4238__generated,
        |c| c.bus.read32(A_PRED_HALF)
    );

    fake_fn!(
        fake_character_level,
        s07,
        OVERRIDE_00289C18,
        f_00289c18__generated,
        |c| c.bus.read32(A_TIER)
    );
    fake_fn!(
        fake_is_in_game,
        s07,
        OVERRIDE_0028B1B0,
        f_0028b1b0__generated,
        |c| c.bus.read32(A_IN_GAME)
    );
    fake_fn!(
        fake_pause_sfx,
        s08,
        OVERRIDE_0029CE28,
        f_0029ce28__generated,
        |c| 0
    );
    fake_fn!(
        fake_menu_sound,
        s08,
        OVERRIDE_00294F78,
        f_00294f78__generated,
        |c| 0
    );
    fake_fn!(
        fake_fade_out,
        s08,
        OVERRIDE_002B3D48,
        f_002b3d48__generated,
        |c| 0
    );
    fake_fn!(
        fake_play_loading_loop,
        s07,
        OVERRIDE_0028F768,
        f_0028f768__generated,
        |c| 0
    );
    fake_fn!(
        fake_load_bank,
        s07,
        OVERRIDE_0028BC58,
        f_0028bc58__generated,
        |c| 0
    );
    fake_fn!(
        fake_sfx_end,
        s07,
        OVERRIDE_002906B8,
        f_002906b8__generated,
        |c| c.bus.read32(A_HANDLE)
    );
    fake_fn!(
        fake_get_curr_vol,
        s07,
        OVERRIDE_00287930,
        f_00287930__generated,
        |c| {
            c.f[0] = c.bus.read32(A_VOLUME_BITS);
            0
        }
    );
    fake_fn!(
        fake_hash,
        s10,
        OVERRIDE_00317670,
        f_00317670__generated,
        |c| c.bus.read32(A_HASH)
    );
    fake_fn!(
        fake_find_state,
        s13,
        OVERRIDE_0039F9D8,
        f_0039f9d8__generated,
        |c| c.bus.read32(A_HUD)
    );
    fake_fn!(
        fake_v_state,
        s00,
        OVERRIDE_0011D640,
        f_0011d640__generated,
        |c| 0
    );
    fake_fn!(
        fake_group_music,
        s07,
        OVERRIDE_0028D8A0,
        f_0028d8a0__generated,
        |c| c.bus.read32(A_CATEGORY)
    );

    fn fake_v_play_song(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write32(J_PLAY_T0, c.g[T0][0] as u32);
        ret_v(c, 0);
    }

    fn fake_play_song_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write32(J_SONG_A1, c.g[A1][0] as u32);
        c.bus.write32(J_SONG_A2, c.g[A2][0] as u32);
        c.bus.write32(J_SONG_A3, c.g[A3][0] as u32);
        c.bus.write32(J_SONG_T0, c.g[T0][0] as u32);
        ret_v(c, 0);
    }

    fn fake_snd_rand(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(RAND_COUNTER);
        c.bus.write32(RAND_COUNTER, n.wrapping_add(1));
        let v = c.bus.read32(RAND_SEQ + 4 * (n % 8));
        ret_v(c, v);
    }

    fn fake_next_active(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(NEXT_COUNTER);
        c.bus.write32(NEXT_COUNTER, n.wrapping_add(1));
        if c.bus.read32(NEXT_WRITE) != 0 {
            let v = c.bus.read32(NEXT_SEQ + 4 * (n % 8));
            let monitor = c.g[A0][0] as u32;
            c.bus.write32(monitor.wrapping_add(NEXT_MOUNT_OFF), v);
        }
        ret_v(c, 0);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u32;
        let n = c.g[A2][0] as u32;
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val as u8);
        }
        ret_v(c, dst);
    }

    /// Hook the fakes into the override slots (once per process) and open the gate for this
    /// machine.
    fn arm(c: &mut Cpu) {
        hook(0x0028_8ae0, fake_is_replay);
        hook(0x0028_b1e8, fake_get_be);
        hook(0x0014_dc80, fake_be_instance);
        hook(0x0014_dd58, fake_be_interface);
        hook(0x0014_4bc0, fake_track);
        hook(0x002a_1e20, fake_peak_bit);
        hook(0x0028_7968, fake_gain_ptr);
        hook(0x002b_49c0, fake_set_tag);
        hook(0x002b_46d0, fake_request_overlay);
        hook(0x002b_3cc0, fake_set_volume_enabled);
        hook(0x002b_3c28, fake_set_volume);
        hook(0x002b_4908, fake_get_sed);
        hook(0x002a_42c8, fake_peak_challenge);
        hook(0x0028_5d98, fake_find_rider);
        hook(0x0028_f108, fake_reset_fade);
        hook(0x002a_4318, fake_pred_time);
        hook(0x002a_4368, fake_pred_points);
        hook(0x002a_40e0, fake_pred_race);
        hook(0x002a_4158, fake_pred_slope);
        hook(0x002a_41c8, fake_pred_big);
        hook(0x002a_4238, fake_pred_half);
        hook(0x0028_9c18, fake_character_level);
        hook(0x0028_b1b0, fake_is_in_game);
        hook(0x0029_ce28, fake_pause_sfx);
        hook(0x0029_4f78, fake_menu_sound);
        hook(0x002b_3d48, fake_fade_out);
        hook(0x0028_f768, fake_play_loading_loop);
        hook(0x0028_bc58, fake_load_bank);
        hook(0x0029_06b8, fake_sfx_end);
        hook(0x0028_7930, fake_get_curr_vol);
        hook(0x0031_7670, fake_hash);
        hook(0x0039_f9d8, fake_find_state);
        hook(0x0011_d640, fake_v_state);
        hook(0x0028_d8a0, fake_group_music);
        hook(0x0011_d660, fake_v_play_song);
        hook(0x002b_35a0, fake_play_song_entry);
        hook(0x002a_df60, fake_snd_rand);
        hook(0x002b_42b8, fake_next_active);
        hook(0x0041_6210, fake_memset);
        c.bus.write32(GATE, MAGIC);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[(r.next_u32() as usize) % of.len()]
    }

    macro_rules! wrapped_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    fn vtable(c: &mut Cpu, r: &mut Rng) {
        put32(c, VTABLE + 0x10, delta(r));
        put32(c, VTABLE + 0x14, VMETH_PLAY_SONG);
        put32(c, VTABLE + 0x20, delta(r));
        put32(c, VTABLE + 0x24, VMETH_STATE);
    }

    /// About half the seeds (independent of the branch selectors): the vbase words the function
    /// reads become typed objects, after the fixture's raw writes.
    fn adopt_vbases_on(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &w in words {
                ssx3_game_base::vbase::adopt_vbase(c, w);
            }
        }
    }

    /// The shared audio scene: the system and its music vtable, the BE chain and the default
    /// fixture values.
    fn base_scene(c: &mut Cpu, r: &mut Rng) {
        vtable(c, r);
        put32(c, SYS + AUDIO_MUSIC_VT, VTABLE);
        put32(c, SYS, BANK1);
        put32(c, SYS + AUDIO_BANK_ARRAY, ARR_MBANK);
        put32(c, SYS + AUDIO_PATCH_ARRAY, ARR_MPATCH);
        put32(c, SYS + AUDIO_MUSIC_SYS, P_STREAM);
        put32(c, P_STREAM, BANK1);
        put32(c, BANK1 + BM_MONITOR, FIX + 0x9f00);
        put32(c, LOC_REC, 0);
        let rec2 = LOC_REC2;
        fill_zero(c, rec2, 0x100);
        fill_zero(c, APP, 0x100);
        fill_zero(c, GAME, 0x100);
        fill_zero(c, UI, 0x100);
        fill_zero(c, HUD, 0x100);
        fill_zero(c, HUD_VT, 0x100);
        put32(c, GAME_GP - GP_APP, APP);
        put32(c, APP + APP_GAME, GAME);
        put32(c, GAME + GAME_UI, UI);
        put32(c, HUD + UI_STATE_VT, HUD_VT);
        put32(c, A_REPLAY, 0);
        put32(c, A_PEAK, 1);
        put32(c, A_PEAK_CHALLENGE, 0);
        put32(c, A_SED, 0);
        put32(c, A_HANDLE, 0x55);
        put32(c, A_CATEGORY, 0);
        put32(c, A_VOLUME_BITS, 1.0f32.to_bits());
        put32(c, A_HUD, HUD);
        put32(c, A_HASH, 0x1234);
        put32(c, A_RIDER, RIDER_CONST);
        put32(c, A_FADE_ANSWER, 0);
        put32(c, A_TIER, 0);
        put32(c, A_IN_GAME, 0);
        put32(c, A_PRED_TIME, 0);
        put32(c, A_PRED_POINTS, 0);
        put32(c, A_PRED_RACE, 0);
        put32(c, A_PRED_SLOPE, 0);
        put32(c, A_PRED_BIG, 0);
        put32(c, A_PRED_HALF, 0);
        put32(c, J_SONG_A1, 0);
        put32(c, J_SONG_A2, 0);
        put32(c, J_SONG_A3, 0);
        put32(c, J_SONG_T0, 0);
        put32(c, J_PLAY_T0, 0);
        put32(c, RAND_COUNTER, 0);
        put32(c, NEXT_COUNTER, 0);
        put32(c, NEXT_WRITE, 0);
        put32(c, RESULT, 0);
    }

    fn fill_zero(c: &mut Cpu, a: u32, len: u32) {
        for i in (0..len).step_by(4) {
            c.bus.write32(a.wrapping_add(i), 0);
        }
    }

    fn fill_random(c: &mut Cpu, r: &mut Rng, a: u32, len: u32) {
        for i in (0..len).step_by(4) {
            let w = r.next_u32();
            c.bus.write32(a.wrapping_add(i), w);
        }
    }

    fn location_record(c: &mut Cpu, ptr: u32, location: u32) {
        for i in (0..0x64).step_by(4) {
            c.bus.write32(ptr.wrapping_add(i), 0);
        }
        c.bus.write32(ptr, location);
    }

    // --- SndBank_GetBufferSize. ---------------------------------------------------------------

    #[test]
    fn snd_bank_get_buffer_size_boundary() {
        wrapped_v0!(new_buffer_size, a_snd_bank_get_buffer_size);
        fakes::boundary_mapped(
            new_buffer_size,
            64,
            &|c, seed| {
                c.pc = 0x0028_b928;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0028_b928, 0);
                let bank = LOCATION_DEFAULT;
                fill_random(c, &mut r, bank, 0x40);
                let size = if seed % 4 == 0 {
                    r.next_u32() | 0x8000_0000
                } else {
                    r.next_u32()
                };
                put32(c, bank + 0x14, size);
                args(c, &[bank]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ResetMusicFadeIn. --------------------------------------------------------------------
    // Branches: character level zero and non-zero; the rider argument forwarded in a1; the
    // ramp-counter store at +0x628c.

    #[test]
    fn ssx_audio_system_reset_music_fade_in_boundary() {
        wrapped_v0!(new_fade, a_ssx_audio_system_reset_music_fade_in);
        run(new_fade, 0x0028_f108, 64, &|c, r, seed| {
            c.pc = 0x0028_f108;
            base_scene(c, r);
            let tier = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff,
                4 => r.next_u32(),
                _ => 0,
            };
            put32(c, A_TIER, tier);
            put32(c, SYS + 0x628c, r.next_u32());
            let rv = r.next_u32();
            let rider = pick(r, &[RIDER_CONST, RIDER_CONST, 0, rv]);
            args(c, &[SYS, rider]);
        });
    }

    // --- GetTrackMusicGroup. ------------------------------------------------------------------
    // Branches: peak time (0), peak points (1), race location (0), slopestyle (1), big air (2),
    // halfpipe (3) and none (4), over all six predicate answers.

    #[test]
    fn ssx_audio_system_get_track_music_group_boundary() {
        wrapped_v0!(new_group, a_ssx_audio_system_get_track_music_group);
        run(new_group, 0x0028_d8a0, 96, &|c, r, seed| {
            c.pc = 0x0028_d8a0;
            base_scene(c, r);
            let loc = match seed % 5 {
                0 => 0,
                1 => 17,
                2 => 0xffff_ffff,
                3 => r.next_u32(),
                _ => 4,
            };
            location_record(c, LOC_REC, loc);
            let case = seed % 9;
            put32(
                c,
                A_PRED_TIME,
                if case == 0 {
                    1
                } else if case == 8 {
                    2
                } else {
                    0
                },
            );
            put32(
                c,
                A_PRED_POINTS,
                if case == 1 {
                    1
                } else if case == 8 {
                    2
                } else {
                    0
                },
            );
            put32(
                c,
                A_PRED_RACE,
                if case == 2 {
                    1
                } else if case == 8 {
                    2
                } else {
                    0
                },
            );
            put32(
                c,
                A_PRED_SLOPE,
                if case == 3 {
                    1
                } else if case == 8 {
                    2
                } else {
                    0
                },
            );
            put32(
                c,
                A_PRED_BIG,
                if case == 4 {
                    1
                } else if case == 8 {
                    2
                } else {
                    0
                },
            );
            put32(
                c,
                A_PRED_HALF,
                if case == 5 {
                    1
                } else if case == 8 {
                    2
                } else {
                    0
                },
            );
            args(c, &[SYS]);
        });
    }

    // --- OnEventSelectEnter. ------------------------------------------------------------------
    // Branches: audio paused; not in game; scripted DJ line set/clear; radio mode mountain 2 or
    // other; the menu sound and pause sequence.

    #[test]
    fn ssx_audio_system_on_event_select_enter_boundary() {
        run(
            a_ssx_audio_system_on_event_select_enter,
            0x0028_f5b8,
            96,
            &|c, r, seed| {
                c.pc = 0x0028_f5b8;
                base_scene(c, r);
                let case = seed % 10;
                put32(c, SYS + AUDIO_PAUSED, if case == 0 { 1 } else { 0 });
                put32(c, A_IN_GAME, if case == 1 { 0 } else { 1 });
                put32(
                    c,
                    SYS + SCRIPTED_DJ_LINE,
                    match case {
                        2 | 4 | 6 | 8 => 1,
                        3 | 5 | 7 => 0,
                        _ => r.next_u32() & 1,
                    },
                );
                put32(
                    c,
                    SYS + RADIO_MODE,
                    match case {
                        2 | 3 => 2,
                        4 | 5 => 0,
                        6 | 7 => 1,
                        8 => 3,
                        _ => r.next_u32() % 4,
                    },
                );
                put32(c, SYS + PAUSED_SFX_FOR_MAP_SCREEN, r.next_u32() | 1);
                args(c, &[SYS]);
            },
        );
    }

    // --- LoadLoadingScreenBank. ---------------------------------------------------------------
    // No data branches: the bank 13 load through the double virtual-base chain and the
    // gp-relative name pointer.

    #[test]
    fn ssx_audio_system_load_loading_screen_bank_boundary() {
        run(
            a_ssx_audio_system_load_loading_screen_bank,
            0x0028_f700,
            64,
            &|c, r, seed| {
                c.pc = 0x0028_f700;
                base_scene(c, r);
                let stream = rd32(c, SYS + AUDIO_MUSIC_SYS);
                let bank = if seed % 3 == 0 { BANK1 } else { BANK2 };
                put32(c, stream, bank);
                let name = match seed % 4 {
                    0 => 0,
                    1 => LOCATION_DEFAULT,
                    _ => r.next_u32(),
                };
                put32(c, GAME_GP + GP_LOADING_SCREEN_BANK_NAME, name);
                adopt_vbases_on(c, seed, &[SYS + AUDIO_MUSIC_SYS, stream]);
                args(c, &[SYS]);
            },
        );
    }

    // --- PlayLoadingScreenLoop. ---------------------------------------------------------------
    // Branches: the push (default copy, 13, patch 0), the base-volume clamp (three comparison
    // outcomes through the aliased stream base-volume pointer), the bank/patch arrays, the
    // stream volume control, the pushed sound handle.

    fn setup_bank(
        c: &mut Cpu,
        bank: u32,
        inst_init: u32,
        cur_ptr: u32,
        base_vol_ptr: u32,
        r: &mut Rng,
    ) {
        fill_random(c, r, bank + BM_MONITOR, 0x90);
        put32(c, bank + BM_INST, inst_init);
        put32(c, bank + BM_CURRENT, cur_ptr);
        put32(c, bank + BM_POS_STATIC, POS_STATIC);
        put32(c, bank + BM_BASE_VOL, base_vol_ptr);
        put32(c, bank + BM_VOL_CONTROL, VOL_CONTROL);
        put32(c, bank + BM_PTR, ARR_PTR);
        put32(c, bank + BM_VIEWPORT, ARR_VIEW);
        put32(c, bank + BM_VANISH, ARR_VANISH);
        put32(c, bank + BM_RADIUS, ARR_RADIUS);
        put32(c, bank + BM_DELAY, ARR_DELAY);
        put32(c, bank + BM_EXTERNAL_VOL, ARR_EXT);
        put32(c, bank + BM_MAP_TO_MAX_VOL, ARR_MAP);
        put32(c, bank + BM_CLOSE_ON_END, ARR_CLOSE);
        put32(c, bank + BM_TWO_PLAYER_PAN, ARR_PAN);
        put32(c, bank + BM_TWO_PLAYER_SIDE, ARR_SIDE);
    }

    #[test]
    fn ssx_audio_system_play_loading_screen_loop_boundary() {
        run(
            a_ssx_audio_system_play_loading_screen_loop,
            0x0028_f768,
            72,
            &|c, r, seed| {
                c.pc = 0x0028_f768;
                base_scene(c, r);
                // Clear the play-option array and the sentinel arrays.
                fill_random(c, r, CUR1, 0x400);
                fill_random(c, r, CUR2, 0x1000);
                fill_random(c, r, POS_STATIC, 0x100);
                fill_random(c, r, BASE_VOL1, 0x100);
                fill_random(c, r, BASE_VOL2, 0x100);
                fill_random(c, r, VOL_CONTROL, 0x100);
                fill_random(c, r, ARR_PTR, 0x100);
                fill_random(c, r, ARR_VIEW, 0x100);
                fill_random(c, r, ARR_VANISH, 0x100);
                fill_random(c, r, ARR_RADIUS, 0x100);
                fill_random(c, r, ARR_DELAY, 0x200);
                fill_random(c, r, ARR_EXT, 0x100);
                fill_random(c, r, ARR_MAP, 0x100);
                fill_random(c, r, ARR_CLOSE, 0x100);
                fill_random(c, r, ARR_PAN, 0x100);
                fill_random(c, r, ARR_SIDE, 0x100);
                fill_random(c, r, ARR_MBANK, 0x100);
                fill_random(c, r, ARR_MPATCH, 0x100);
                fill_random(c, r, BANK1, 0x1000);
                fill_random(c, r, BANK2, 0x1000);
                put32(c, SYS, BANK1);
                put32(c, SYS + AUDIO_MUSIC_SYS, P_STREAM);
                let mode = (seed / 9) % 3;
                let inst1 = r.next_u32() % 3;
                let inst2 = r.next_u32() % 3;
                if mode == 0 {
                    // Same bank manager through both virtual-base chains.
                    put32(c, P_STREAM, BANK1);
                    setup_bank(c, BANK1, inst1, CUR1, BASE_VOL1, r);
                    put32(c, BANK1 + BM_MONITOR, 0x0000_3333);
                } else if mode == 1 {
                    // Distinct bank managers: the push fields in BANK1, the clamp fields in BANK2.
                    put32(c, P_STREAM, BANK2);
                    setup_bank(c, BANK1, inst1, CUR1, BASE_VOL1, r);
                    setup_bank(c, BANK2, inst2, CUR2, BASE_VOL2, r);
                    put32(c, BANK1 + BM_MONITOR, 0x0000_1111);
                    put32(c, BANK2 + BM_MONITOR, 0x0000_2222);
                } else {
                    // Base-volume pointer aliasing BANK2's mInst word: the 127 store changes the
                    // index the clamp then reads, reaching its negative and < 127 arms.
                    let alias_val = match seed % 9 {
                        0 => 0u32,
                        1 => 1,
                        2 => 50,
                        3 => 0x7f,
                        4 => 0x80,
                        5 => 0xffff_ffff,
                        6 => 0xffff_ffce,
                        _ => r.next_u32(),
                    };
                    put32(c, P_STREAM, BANK2);
                    setup_bank(c, BANK1, inst1, CUR1, BASE_VOL1, r);
                    setup_bank(c, BANK2, 0, CUR2, BANK2 + BM_INST, r);
                    // Writing 127 at alias[0] sets BANK2's mInst to 127; the clamp then reads
                    // alias[127] = BANK2+BM_INST + 127*4.
                    put32(c, BANK2 + BM_INST + 127 * 4, alias_val);
                    put32(c, BANK1 + BM_MONITOR, 0x0000_1111);
                    put32(c, BANK2 + BM_MONITOR, 0x0000_2222);
                }
                put32(c, SYS + LOADING_LOOP_HANDLE, r.next_u32());
                adopt_vbases_on(c, seed, &[SYS, SYS + AUDIO_MUSIC_SYS, P_STREAM]);
                args(c, &[SYS]);
            },
        );
    }

    // --- PlayMusic. --------------------------------------------------------------------------
    // Branches: replay with/without replay music started; radio mode mountain (location peak
    // lookup with type -1 and explicit types 1, 2, other; three ambience loads); the station
    // peak theme (three peak themes, the short-circuits for location < 17, skip, request line
    // and peak challenge); the default playlist song (last playlist song and SED store, volume
    // enable, event 36 for a request line at location 17+, set music state, focus rider, fade
    // reset).

    fn peak_theme_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        base_scene(c, r);
        let case = seed % 32;
        let mut radio = 0;
        let mut start_event = 0u32;
        let mut skip = 0u32;
        let mut typ = 0xffff_ffffu32;
        let mut request_line = 0u32;
        let mut location = 5u32;
        let mut peak = 1u32;
        let mut replay = 0u32;
        let mut started = 0u32;
        let mut challenge = 0u32;
        match case {
            0 => {
                replay = 1;
                started = 0;
            }
            1 => {
                replay = 1;
                started = 1;
                location = 5;
                start_event = r.next_u32();
                skip = 0;
                request_line = 0;
            }
            2 => {
                radio = 2;
                typ = 0xffff_ffff;
                peak = 1;
            }
            3 => {
                radio = 2;
                typ = 0xffff_ffff;
                peak = 2;
            }
            4 => {
                radio = 2;
                typ = 0xffff_ffff;
                peak = 4;
            }
            5 => {
                radio = 2;
                typ = 1;
                peak = r.next_u32();
            }
            6 => {
                radio = 2;
                typ = 2;
            }
            7 => {
                radio = 2;
                typ = 4;
            }
            8 => {
                radio = 2;
                typ = -1i32 as u32;
                peak = r.next_u32();
            }
            9 => {
                radio = 2;
                typ = 0;
            }
            10..=12 => {
                radio = 0;
                location = 17;
                skip = 0;
                request_line = 0;
                challenge = 0;
                peak = [1u32, 2, 0][(case - 10) as usize];
            }
            13..=15 => {
                radio = 1;
                location = 18;
                skip = 0;
                request_line = 0;
                challenge = 0;
                peak = match case {
                    13 => 1,
                    14 => 2,
                    _ => 8,
                };
                start_event = r.next_u32();
            }
            16..=17 => {
                radio = 3;
                location = 17;
                skip = 0;
                request_line = 0;
                challenge = 0;
                peak = 1;
            }
            18 => {
                radio = 0;
                location = 5;
                skip = 0;
                request_line = 0;
                challenge = 1;
                start_event = 0;
            }
            19 => {
                radio = 0;
                location = 16;
                skip = 0;
                request_line = 0;
                challenge = 0;
                start_event = 0x24;
            }
            20 => {
                radio = 0;
                location = 17;
                skip = 1;
                request_line = 0;
                challenge = 0;
                start_event = 0;
            }
            21 => {
                radio = 1;
                location = 18;
                skip = 0;
                request_line = 1;
                challenge = 0;
                start_event = 7;
            }
            22 => {
                radio = 3;
                location = 17;
                skip = 0;
                request_line = 0;
                challenge = 1;
                start_event = 9;
            }
            23 => {
                radio = 0;
                location = 5;
                skip = 0;
                request_line = 1;
                challenge = 0;
                start_event = 9;
            }
            24 => {
                radio = 1;
                location = 5;
                skip = 1;
                request_line = 1;
                challenge = 0;
                start_event = 0;
            }
            25 => {
                radio = 0;
                location = 21;
                skip = 1;
                request_line = 1;
                challenge = 0;
                start_event = 2;
            }
            26 => {
                radio = 0;
                location = 0;
                skip = 0;
                request_line = 0;
                challenge = 1;
                start_event = 0;
            }
            27 => {
                radio = 3;
                location = 22;
                skip = 0;
                request_line = 0;
                challenge = 2;
                start_event = 0x12;
            }
            _ => {
                radio = r.next_u32() % 4;
                location = r.next_u32() % 25;
                skip = r.next_u32() & 1;
                request_line = r.next_u32() & 1;
                challenge = r.next_u32() % 3;
                typ = if r.next_u32() & 1 == 0 {
                    0xffff_ffff
                } else {
                    r.next_u32() % 6
                };
                peak = [1u32, 2, 4, 0][(r.next_u32() % 4) as usize];
                start_event = r.next_u32();
                replay = r.next_u32() & 1;
                started = r.next_u32() & 1;
            }
        }
        location_record(c, LOC_REC, location);
        put32(c, A_REPLAY, replay);
        put32(c, SYS + REPLAY_MUSIC_STARTED, started);
        put32(c, SYS + RADIO_MODE, radio);
        put32(c, A_PEAK, peak);
        put32(c, A_PEAK_CHALLENGE, challenge);
        put32(c, A_SED, r.next_u32());
        put32(c, A_RIDER, RIDER_CONST);
        put32(c, A_FADE_ANSWER, 0);
        put32(c, SYS + MUSIC_CURRENT_SONG_NUM, r.next_u32());
        put32(c, SYS + LAST_PLAYLIST_SONG, r.next_u32());
        put32(c, SYS + SONG_ANNOUNCE_NUM, r.next_u32());
        put32(c, SYS + RIDER_MUSIC_EVENT, r.next_u32());
        put32(c, SYS + NEXT_RIDER_MUSIC_EVENT, r.next_u32());
        put32(c, SYS + PATHFINDER_CAN_CHANGE_VOLUME, r.next_u32());
        put32(c, SYS + MUSIC_EVENT_OWNER, r.next_u32());
        args(c, &[SYS, start_event, skip, typ, request_line]);
    }

    #[test]
    fn ssx_audio_system_play_music_boundary() {
        run(
            a_ssx_audio_system_play_music,
            0x0028_cf98,
            128,
            &|c, r, seed| {
                c.pc = 0x0028_cf98;
                peak_theme_fixture(c, r, seed)
            },
        );
    }

    // --- SelectRandomSong. -------------------------------------------------------------------
    // Branches: the two SndRand calls, the 1..11 song step loop, the category lookup, the same
    // song check and its filtered/unfiltered active-song steps (changing current song or not).

    fn random_song_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        base_scene(c, r);
        let count = match seed % 5 {
            0 => 1,
            1 => 8,
            2 => 16,
            3 => r.next_u32() % 32,
            _ => 0xffff_ffff,
        };
        put32(c, SYS + MUSIC_NUM_FE_SONGS, count);
        put32(c, SYS + MUSIC_CURRENT_SONG_NUM, r.next_u32());
        let r1 = match seed % 6 {
            0 => 0,
            1 => 0x7fff,
            2 => 0xffff_ffff,
            3 => r.next_u32(),
            _ => r.next_u32() & 0x7fff,
        };
        let r2 = match seed % 4 {
            0 => 0,
            1 => 0x7fff,
            2 => r.next_u32(),
            _ => r.next_u32() & 0x7fff,
        };
        let masked1 = r1 & 0x7fff;
        let quotient = (masked1 as i32).wrapping_mul(count as i32) as u32 / 0x7fff;
        let steps = (((r2 & 0x7fff) as i32).wrapping_mul(10) as u32 / 0x7fff).wrapping_add(1);
        let write = if seed % 3 == 0 { 0 } else { 1 };
        let previous = if write == 0 && seed % 2 == 0 {
            quotient
        } else {
            match seed % 7 {
                0 => 0,
                1 => 5,
                2 => 0xffff_ffff,
                3 => r.next_u32() % 17,
                _ => r.next_u32(),
            }
        };
        put32(c, SYS + LAST_PLAYLIST_SONG, previous);
        put32(c, RAND_SEQ, r1);
        put32(c, RAND_SEQ + 4, r2);
        put32(c, RAND_SEQ + 8, 0x7fff);
        put32(c, RAND_SEQ + 12, 0);
        put32(c, NEXT_WRITE, write);
        // The mutation script for the active-song steps: with writes off the current song
        // stays the random pick; with writes on it is all `previous` (the unfiltered follow-up
        // path), all `previous + 1` (the skip path), or changes only on the follow-up call (the
        // early-return after the filtered step).
        let fill_val = match seed % 6 {
            1 => previous.wrapping_add(1),
            _ => previous,
        };
        for i in 0..8u32 {
            put32(c, NEXT_SEQ + 4 * i, fill_val);
        }
        if seed % 6 == 4 {
            put32(c, NEXT_SEQ + 4 * (steps % 8), previous.wrapping_add(1));
        }
        put32(c, A_CATEGORY, r.next_u32() % 5);
        adopt_vbases_on(
            c,
            seed,
            &[SYS + AUDIO_MUSIC_SYS, P_STREAM, BANK1 + BM_MONITOR],
        );
        args(c, &[SYS]);
    }

    #[test]
    fn ssx_audio_system_select_random_song_boundary() {
        run(
            a_ssx_audio_system_select_random_song,
            0x0028_d488,
            160,
            &|c, r, seed| {
                c.pc = 0x0028_d488;
                random_song_fixture(c, r, seed)
            },
        );
    }

    // --- OnSongChanged (cSSXAudio::PlaySong). ------------------------------------------------
    // Branches: applied volume zero/negative/positive, null app/game/UI/HUD, null/non-null UI
    // state, the vtable handleEvent call, and the four forwarded cMusicSys_PlaySong arguments.

    #[test]
    fn ssx_audio_system_on_song_changed_boundary() {
        run(
            a_ssx_audio_system_on_song_changed,
            0x0028_f478,
            96,
            &|c, r, seed| {
                c.pc = 0x0028_f478;
                base_scene(c, r);
                let case = seed % 10;
                let vol = match case {
                    0 => 0.0f32.to_bits(),
                    1 => 0x8000_0000,
                    2 => 1.0f32.to_bits(),
                    3 => r.edge_f32(),
                    _ => f32::from_bits(r.f32(4.0)).clamp(-1.0, 2.0).to_bits(),
                };
                put32(c, A_VOLUME_BITS, vol);
                match case {
                    4 => {
                        put32(c, GAME_GP - GP_APP, 0);
                        put32(c, A_VOLUME_BITS, 1.0f32.to_bits());
                    }
                    5 => {
                        put32(c, APP + APP_GAME, 0);
                        put32(c, A_VOLUME_BITS, 1.0f32.to_bits());
                    }
                    6 => {
                        put32(c, GAME + GAME_UI, 0);
                        put32(c, A_VOLUME_BITS, 1.0f32.to_bits());
                    }
                    7 => {
                        put32(c, A_HUD, 0);
                        put32(c, A_VOLUME_BITS, 1.0f32.to_bits());
                    }
                    8 => {
                        put32(c, A_HUD, HUD);
                        put32(c, A_VOLUME_BITS, 1.0f32.to_bits());
                    }
                    9 => {
                        put32(c, A_VOLUME_BITS, 1.0f32.to_bits());
                    }
                    _ => {}
                }
                put32(c, A_HASH, r.next_u32());
                let d = delta(r);
                c.bus.write16(HUD_VT + UI_HANDLE_EVENT_SLOT, d as u16);
                put32(c, HUD + UI_STATE_VT, HUD_VT);
                put32(c, HUD_VT + UI_HANDLE_EVENT_SLOT + 4, VMETH_STATE);
                let (ra1, ra2, ra3, rt0) = (r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32());
                let a1 = pick(r, &[0, LOCATION_DEFAULT, ra1]);
                let a2 = pick(r, &[0, 12, ra2]);
                let a3 = pick(r, &[0, GAIN_TMP, ra3]);
                let t0 = pick(r, &[0, 1, rt0]);
                args(c, &[SYS, a1, a2, a3, t0]);
            },
        );
    }
}
