//! `ssxaudio_7` (the tail of `SSXAudioSystem`, `SndLoadQueue_FinishCurrent`).
//!
//! The audio system's teardown and race/music state functions, the channel-volume and debug-preset
//! steppers, the trigger timer, the world-painter ambience reaction, the sound-mode query and the
//! boot-movie flag, and the async loader's cancel/complete pass.
//!
//! The audio object, its virtual-base and music/speech subobjects, the bank manager's config and
//! vtable slots, the rider and game-mode fields, the four request rings and the game image's
//! callback data stay in guest RAM at their addresses (other areas and register-level callees
//! still read them), through the named offsets below. The callees are still register-level:
//! `gcall`/`gvcall` by address keeps the call targets and arguments identical. The one 64-bit
//! member-function pointer the timer arms with (`MONITOR_Create`'s second argument) is read from
//! the image through `read64` and placed full-width in `a2`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the stale
//! argument registers the old bodies leave behind for callees that do not read them, scratch
//! registers (`v0`/`v1`/`t3`), and the FPU register `f0` scratch of the channel-volume steppers.
//! The float volume change goes through `FpuF32`, bit-exact with `add.s`/`sub.s`.
//!
//! Uncertain: whether the world-trigger timer callback member pointer at 0x4a3600 is fixed for
//! the loaded image (it is read from guest memory as the old body does).

use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER as ASYNC_SYS, CircBuffer, SsxAudio, read_audio, read_audio_base, with_audio,
    with_audio_base,
};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;
const NO_ARGS: [u32; 0] = [];

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn sext(v: u32) -> u64 {
    v as i32 as i64 as u64
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

// --- Typed views of the audio system's fields. -------------------------------------------------

/// One of the six world-painter query pointers (`music_trigger_query`, `ambience_query`,
/// `mix_query`).
#[derive(Clone, Copy)]
enum Query {
    Music(usize),
    Ambience(usize),
    Mix(usize),
}

fn query_slot(a: &mut SsxAudio, q: Query) -> &mut u32 {
    match q {
        Query::Music(i) => &mut a.music_trigger_query[i],
        Query::Ambience(i) => &mut a.ambience_query[i],
        Query::Mix(i) => &mut a.mix_query[i],
    }
}

fn query(c: &mut Cpu, this: u32, q: Query) -> u32 {
    with_audio(c, this, |a| *query_slot(a, q))
}

fn set_query(c: &mut Cpu, this: u32, q: Query, value: u32) {
    with_audio(c, this, |a| *query_slot(a, q) = value);
}

/// One of the async loader's four request rings (the `cCircBuffer`s of the bank manager base).
#[derive(Clone, Copy)]
enum Ring {
    UserHandle,
    Filename,
    Kind,
    Flags,
}

fn ring_of(a: &mut SsxAudio, r: Ring) -> &mut CircBuffer {
    match r {
        Ring::UserHandle => &mut a.async_user_handle,
        Ring::Filename => &mut a.async_filename_index,
        Ring::Kind => &mut a.async_mem_type,
        Ring::Flags => &mut a.async_main_mem_flags,
    }
}

/// `(size, array, head, tail)` of a request ring of the async loader `this`.
fn ring_state(c: &mut Cpu, this: u32, r: Ring) -> (u32, u32, u32, u32) {
    with_audio_base(c, this, ASYNC_SYS, |a| {
        let ring = ring_of(a, r);
        (
            ring.array_size as u32,
            ring.array,
            ring.head as u32,
            ring.tail as u32,
        )
    })
}

fn set_ring_tail(c: &mut Cpu, this: u32, r: Ring, tail: u32) {
    with_audio_base(c, this, ASYNC_SYS, |a| ring_of(a, r).tail = tail as i32);
}

/// Channel `ch`'s `setVolume` as float bits (a channel past the eleven stays guest bytes).
fn channel_volume(c: &mut Cpu, this: u32, ch: u32) -> FpuF32 {
    let typed = read_audio(c, this, |a| {
        a.sound_volume
            .get(ch as usize)
            .map(|v| v.set_volume.to_bits())
    });
    match typed {
        Some(bits) => FpuF32(bits),
        None => rdf(c, this.wrapping_add(ch << 4).wrapping_add(CHANNEL_VOLUMES)),
    }
}

// --- Guest functions still called by address. --------------------------------------------------

const GET_GAME: u32 = 0x0028_b1c8;
const BE_GET_BE: u32 = 0x0014_dc80;
const MONITOR_CREATE: u32 = 0x002a_dca0;
const MONITOR_TRIGGERS: u32 = 0x002b_6950;
const ASYNCFILE_CANCEL: u32 = 0x003d_faf0;
const GET_AI: u32 = 0x0028_b1d8;

// --- Guest data. -------------------------------------------------------------------------------

/// The audio system: the virtual-base pointer cell (`+0x118`, doubled to reach cBankManager and
/// its cBankMonitor at `+0x1d8`; both words are typed `VbPtr`s read with `vbase`), the cMusicSys subobject base (also `+0x118`) and its vptr
/// (`+0x5558`, slot 4 at `+0x20`/`+0x24`), the cSpeechSys base (`+0x5560`), the bank manager's
/// cBankMonitor vptr (`+0xab0`), the bank table (`+0xacc`), the music/boot flags, and the
/// teardown/race fields.
const MUSIC_SYS: u32 = 0x118;
const MUSIC_VPTR: u32 = 0x5558;
const SPEECH_SYS: u32 = 0x5560;
const BANK_MONITOR_DESTROYALL_VT: u32 = 0xab0;
#[cfg(test)]
const BANK_CFG: u32 = 0xacc;
#[cfg(test)]
const SONG_PLAYING: u32 = 0x530;
const BANK_MANAGER: u32 = 0x1d8;
#[cfg(test)]
const MGR_GRUNT_CYCLE: u32 = 0x582c;
#[cfg(test)]
const SONG_ANNOUNCE_PENDING: u32 = 0x5774;
#[cfg(test)]
const SONG_ANNOUNCE_NUM: u32 = 0x5778;
#[cfg(test)]
const SONG_REMARK_FROM_LOCATION: u32 = 0x5788;
#[cfg(test)]
const RACE_MUSIC_FLAG: u32 = 0x627c;
#[cfg(test)]
const PRESET: u32 = 0x6470;
#[cfg(test)]
const OUTPUT_MODE: u32 = 0x62b0;
const CHANNEL_VOLUMES: u32 = 0x62bc;
#[cfg(test)]
const BOOT_MOVIE_FLAG: u32 = 0x6c88;
const BANK_OBJECTS: u32 = 0x6c70;
const BANK_SECTIONS: u32 = 0x6c78;
/// The six `tWorldPainterQuery` pointers, and the two follow-up link offsets used while deleting
/// them (`cSSXAudio::InGameDeInit`).
#[cfg(test)]
const MUSIC_TRIGGER_QUERIES: [u32; 2] = [0x625c, 0x6260];
#[cfg(test)]
const AMBIENCE_QUERIES: [u32; 2] = [0x5fa0, 0x5fa4];
#[cfg(test)]
const MIX_QUERIES: [u32; 2] = [0x6c80, 0x6c84];
/// The cBankMonitor config's bank-status words.
const BANK_STATUS_0: u32 = 0x300;
const BANK_HANDLE_0: u32 = 0x304;
const BANK_STATUS_1: u32 = 0x360;
const BANK_HANDLE_1: u32 = 0x364;
/// The async loader: the file handle (`+0`), busy flag (`+4`), and the four request rings
/// (user handle, filename slot, memory kind, main-memory flags; each 0x10 bytes: size, array,
/// head, tail), and the vptr whose slot 5 is the owner's completion callback.
const ASYNC_HANDLE: u32 = 0x0;
#[cfg(test)]
const ASYNC_BUSY: u32 = 0x4;
#[cfg(test)]
const RING_USER_HANDLE: u32 = 0x18c;
const ASYNC_VPTR: u32 = 0x1d4;
/// One byte of the new-race interface in the game's data: game mode, game path, game event.
const NEW_RACE: u32 = 0x0053_5bc8;
const NEW_RACE_GAME_MODE: u32 = 0x48;
const NEW_RACE_GAME_PATH: u32 = 0x49;
const NEW_RACE_GAME_EVENT: u32 = 0x4a;
/// `gp`-relative globals: `gSSXAudio` (`+0x410`), `SSXApp` (`-0x848`), `gWorldTriggerManager`
/// (`+0x21e4`), and the two channel-volume steps (`-0x4628`, `-0x4624`).
const GP_AUDIO: i32 = 0x410;
const GP_APP: i32 = -0x848;
const GP_TRIGGER_MANAGER: i32 = 0x21e4;
const GP_STEP_UP: i32 = -0x4628;
const GP_STEP_DOWN: i32 = -0x4624;
/// The `tMonitorCallback` member-function pointer in the image for the trigger timer.
const TRIGGER_CALLBACK: u32 = 0x004a_3600;

// --- SSXAudioSystem::ExitGame. ------------------------------------------------------------------

/// `void SSXAudioSystem_ExitGame(SSXAudioSystem* self)` (0x286a80): resume, set the update state
/// to 0, stop the song, tone, pending speech and board loops, delete the six world-painter
/// queries, reset the attached sounds, switch to mix 0, destroy the bank monitor's timers and
/// bank manager, and purge the speech instance.
pub fn ssx_audio_system_exit_game(c: &mut Cpu, this: u32) -> R<()> {
    ssx3_game_fe::festatesmisc_7::call_audio_system_resume_game_audio_a(c, this)?;
    crate::ssxaudio::call_ssx_audio_system_set_mode(c, this, 0)?;
    ssx3_game_fe::menu_audio_control_support::call_stop_song_adapter(
        c,
        this.wrapping_add(MUSIC_SYS),
    )?;
    c.f[12] = 0; // mtc1 zero, f12: StopTone(this, 0.0f)
    crate::soundsys_2::call_stop_loop_sfx(c, this, c.f[12])?;
    crate::soundsys_4::call_ssx_audio_system_clear_pending_speech(c, this)?;
    crate::soundsys::call_ssx_audio_system_stop_board_loops(c, this)?;

    // DeleteQuery on the six world-painter queries, in the compiled order: the first delete has
    // no clear store yet; each later link loads its object, clears the previous pointer, and
    // calls the deleting destructor with flags 3.
    let first = query(c, this, Query::Music(0));
    if first != 0 {
        gvcall(c, first, 4, 1, &[3])?;
    }
    let links = [
        (Query::Music(1), Query::Music(0)),
        (Query::Ambience(0), Query::Music(1)),
        (Query::Ambience(1), Query::Ambience(0)),
        (Query::Mix(0), Query::Ambience(1)),
        (Query::Mix(1), Query::Mix(0)),
    ];
    for (load, clear) in links {
        let obj = query(c, this, load);
        set_query(c, this, clear, 0);
        if obj != 0 {
            gvcall(c, obj, 4, 1, &[3])?;
        }
    }
    set_query(c, this, Query::Mix(1), 0);
    crate::soundsys_2::call_stop_all_object_loops(c, this)?;
    crate::ssxaudio_2::call_set_mix_preset(c, this, 0)?;

    let holder = vbase(c, this.wrapping_add(MUSIC_SYS));
    let mgr = vbase(c, holder);
    ssx3_game_fe::menu_audio_lifetime_support::call_kill_all_timers_adapter(
        c,
        mgr.wrapping_add(BANK_MANAGER),
    )?;
    // The cBankMonitor's vptr slot 2 (BANKMONITOR_DestroyAll), re-reading the base after the call.
    let holder = vbase(c, this.wrapping_add(MUSIC_SYS));
    let mgr = vbase(c, holder);
    let vt = rd32(c, mgr.wrapping_add(BANK_MONITOR_DESTROYALL_VT));
    let delta = c.lh(vt.wrapping_add(0x10)) as u32;
    let target = rd32(c, vt.wrapping_add(0x14));
    gcall(
        c,
        target,
        [mgr.wrapping_add(BANK_MANAGER).wrapping_add(delta)],
    )?;
    ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(
        c,
        this.wrapping_add(SPEECH_SYS),
        0,
    )?;
    Ok(())
}

// --- SSXAudioSystem::UnloadMemoryBank. ----------------------------------------------------------

/// `track_bank_loaded_section[bank]` (a bank past the two stays guest bytes).
fn bank_section(c: &mut Cpu, this: u32, bank: u32) -> u32 {
    let typed = read_audio(c, this, |a| {
        a.track_bank_loaded_section
            .get(bank as usize)
            .map(|v| *v as u32)
    });
    typed.unwrap_or_else(|| rd32(c, this.wrapping_add(bank << 2).wrapping_add(BANK_SECTIONS)))
}

fn set_bank_section(c: &mut Cpu, this: u32, bank: u32, value: u32) {
    let typed = with_audio(c, this, |a| {
        a.track_bank_loaded_section
            .get_mut(bank as usize)
            .map(|v| *v = value as i32)
    });
    if typed.is_none() {
        wr32(
            c,
            this.wrapping_add(bank << 2).wrapping_add(BANK_SECTIONS),
            value,
        );
    }
}

/// `track_bank_loaded[bank]`, the bank's object slot (a bank past the two stays guest bytes).
fn bank_object(c: &mut Cpu, this: u32, bank: u32) -> u32 {
    let typed = read_audio(c, this, |a| {
        a.track_bank_loaded.get(bank as usize).map(|v| *v as u32)
    });
    typed.unwrap_or_else(|| rd32(c, this.wrapping_add(bank << 2).wrapping_add(BANK_OBJECTS)))
}

fn set_bank_object(c: &mut Cpu, this: u32, bank: u32, value: u32) {
    let typed = with_audio(c, this, |a| {
        a.track_bank_loaded
            .get_mut(bank as usize)
            .map(|v| *v = value as i32)
    });
    if typed.is_none() {
        wr32(
            c,
            this.wrapping_add(bank << 2).wrapping_add(BANK_OBJECTS),
            value,
        );
    }
}

/// The bank-monitor probe of the unload chain: `mgr = **(self+0x118)`, `cfg = mgr->mBank`; the
/// bank status at `cfg[off]` is 1 when idle (then `a1 = cfg[off_next]`), else busy (`a1 = -1`);
/// `a0 = mgr + 0x1d8` (the cBankMonitor).
fn unload_probe(c: &mut Cpu, this: u32, off: u32, off_next: u32) -> (u32, u32) {
    let holder = vbase(c, this.wrapping_add(MUSIC_SYS));
    let mgr = vbase(c, holder);
    let cfg = read_audio_base(c, mgr, ASYNC_SYS, |a| a.bank_manager_bank);
    let busy = (rd32(c, cfg.wrapping_add(off)) ^ 1) != 0;
    let a0 = mgr.wrapping_add(BANK_MANAGER);
    let a1 = if busy {
        0xffff_ffff
    } else {
        rd32(c, cfg.wrapping_add(off_next))
    };
    (a0, a1)
}

/// `void SSXAudioSystem_UnloadMemoryBank(SSXAudioSystem* self, int handle)` (0x286d18):
/// `slot = handle >> 8`; only when the loaded section in `self + 4*slot + 0x6c78` equals
/// `handle & 0xff`: slot 0 stops the music bank with the probe at 0x300, other slots stop the
/// tone and use the probe at 0x360; then, if the bank's object slot at `self + 4*slot + 0x6c70`
/// is set, unload it through the bank manager (`bank + 8`) and clear both the object pointer and
/// the handle slot (`-1`).
pub fn ssx_audio_system_unload_memory_bank(c: &mut Cpu, this: u32, handle: u32) -> R<()> {
    let bank = handle >> 8;
    let stored = bank_section(c, this, bank);
    if stored != (handle & 0xff) {
        return Ok(());
    }
    let (a0, a1) = if bank == 0 {
        let probe = unload_probe(c, this, BANK_STATUS_0, BANK_HANDLE_0);
        c.f[12] = 0;
        probe
    } else {
        c.f[12] = 0;
        crate::soundsys_2::call_stop_loop_sfx(c, this, c.f[12])?;
        let probe = unload_probe(c, this, BANK_STATUS_1, BANK_HANDLE_1);
        c.f[12] = 0;
        probe
    };
    crate::bankmonitor::call_bank_monitor_stop_by_bank(c, a0, a1, c.f[12])?;

    let obj = bank_object(c, this, bank);
    if obj == 0 {
        return Ok(());
    }
    let holder = vbase(c, this.wrapping_add(MUSIC_SYS));
    let mgr = vbase(c, holder);
    crate::bankmanager::call_snd_bank_man_unload_memory_bank(c, mgr, bank.wrapping_add(8))?;
    set_bank_object(c, this, bank, 0);
    set_bank_section(c, this, bank, 0xffff_ffff);
    Ok(())
}

// --- SSXAudioSystem::OnQuickRestart. ------------------------------------------------------------

/// `void SSXAudioSystem_OnQuickRestart(SSXAudioSystem* self)` (0x2870a0): reset the race sounds;
/// unless `IsEventMode4(self)` and then `IsTrackedSoundPlaying(self, 0, 0)` answer nonzero, track
/// a new sound `(self, 0, 0, -1, 0, 0)`.
pub fn ssx_audio_system_on_quick_restart(c: &mut Cpu, this: u32) -> R<()> {
    crate::ssxaudio_4::call_ssx_audio_system_reset_race_sounds(c, this)?;
    if crate::soundsys_4::call_ssx_audio_system_is_event_mode4(c)? == 0
        && crate::soundsys_9::call_ssx_audio_system_is_tracked_sound_playing(c, this, 0, 0)? == 0
    {
        crate::soundsys_10::call_ssx_audio_system_track_sound(c, this, 0, 0, 0xffff_ffff, 0, 0)?;
    }
    Ok(())
}

// --- SSXAudioSystem::StartPreRaceMusic. ---------------------------------------------------------

/// `void SSXAudioSystem_StartPreRaceMusic(SSXAudioSystem* self)` (0x2872a8): store the game
/// module's AITick in `mGruntCycle`; in game modes 5 and 6, play track 0 through the music
/// system's vtable when a song is set, else pick a random song and play the location music;
/// unless play-history event 0 is live, queue the DJ line (in game event 4/5 with path 2) or
/// record the location remark, then record the current song's SEDVALUE as the pending
/// announcement.
pub fn ssx_audio_system_start_pre_race_music(c: &mut Cpu, this: u32) -> R<()> {
    let game = gcall(c, GET_GAME, NO_ARGS)?;
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let tick = c.read_object::<Ai, _>(race, |a| a.tick) as u32;
    with_audio(c, this, |a| a.grunt_cycle = tick as i32);
    let _be = gcall(c, BE_GET_BE, NO_ARGS)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;

    let mode = c.lb(NEW_RACE.wrapping_add(NEW_RACE_GAME_MODE)) as u32;
    if mode.wrapping_sub(5) >= 2 {
        return Ok(());
    }
    let music = this.wrapping_add(MUSIC_SYS);
    if read_audio(c, this, |a| a.music_song_playing) != 0 {
        gvcall(c, music, MUSIC_VPTR - MUSIC_SYS, 4, &[0])?;
    } else {
        crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, this)?;
        crate::bankmanager_4::call_ssx_audio_system_play_music(c, this, 0, 0, 0xffff_ffff, 0)?;
    }
    if crate::soundsys_9::call_ssx_audio_system_is_tracked_sound_playing(c, this, 0, 0)? != 0 {
        return Ok(());
    }
    let event = c.lb(NEW_RACE.wrapping_add(NEW_RACE_GAME_EVENT)) as u32;
    if event.wrapping_sub(4) < 2 {
        let path = c.lb(NEW_RACE.wrapping_add(NEW_RACE_GAME_PATH)) as u32;
        if path == 2 {
            crate::soundsys_3::call_ssx_audio_system_dj_say20e5(c, this, 0, 0)?;
            crate::bankmonitor_9::call_speech_system_cancel_pending_instance(
                c,
                this.wrapping_add(SPEECH_SYS),
                0,
            )?;
        } else {
            with_audio(c, this, |a| a.rider_remark_pending = 1);
        }
    }
    with_audio(c, this, |a| a.song_announce_pending = 1);
    let sed = crate::bankmonitor_3::call_music_player_get_selected_song_sed_value(c, music)?;
    with_audio(c, this, |a| a.song_announce_num = sed as i32);
    Ok(())
}

// --- SSXAudioSystem::IncChannelVolume / DecChannelVolume. ---------------------------------------

/// Raise channel `ch`'s volume (`self + 16*ch + 0x62bc`) by the `gp - 0x4628` step (`add.s`) and
/// apply it through `SetChannelVolume(self, ch)`.
pub fn ssx_audio_system_inc_channel_volume(c: &mut Cpu, this: u32, ch: u32) -> R<()> {
    let step = rdf(c, gp(c).wrapping_add(GP_STEP_UP as u32));
    let volume = channel_volume(c, this, ch);
    ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, ch, (volume + step).0)?;
    Ok(())
}

/// Lower channel `ch`'s volume by the `gp - 0x4624` step (`sub.s`) and apply it through
/// `SetChannelVolume(self, ch)`.
pub fn ssx_audio_system_dec_channel_volume(c: &mut Cpu, this: u32, ch: u32) -> R<()> {
    let step = rdf(c, gp(c).wrapping_add(GP_STEP_DOWN as u32));
    let volume = channel_volume(c, this, ch);
    ssx3_game_fe::music_abi_closure::call_volume_adapter(c, this, ch, (volume - step).0)?;
    Ok(())
}

// --- SSXAudioSystem::PrevDebugMode / NextDebugMode. --------------------------------------------

/// `void SSXAudioSystem_PrevDebugMode(SSXAudioSystem* self)` (0x289398): step the preset at
/// `self + 0x6470` down (to 5 when it was 0) and apply it through `SetDebugMode(self, preset)`.
pub fn ssx_audio_system_prev_debug_mode(c: &mut Cpu, this: u32) -> R<()> {
    let current = read_audio(c, this, |a| a.preset) as u32;
    let preset = if current != 0 {
        current.wrapping_sub(1)
    } else {
        5
    };
    with_audio(c, this, |a| a.preset = preset as i32);
    crate::ssxaudio_6::call_set_debug_mode(c, this, preset)?;
    Ok(())
}

/// `void SSXAudioSystem_NextDebugMode(SSXAudioSystem* self)` (0x2893c8): step the preset at
/// `self + 0x6470` up (to 0 when it would be 6) and apply it through `SetDebugMode(self, preset)`.
pub fn ssx_audio_system_next_debug_mode(c: &mut Cpu, this: u32) -> R<()> {
    let next = (read_audio(c, this, |a| a.preset) as u32).wrapping_add(1);
    let preset = if next == 6 { 0 } else { next };
    with_audio(c, this, |a| a.preset = preset as i32);
    crate::ssxaudio_6::call_set_debug_mode(c, this, preset)?;
    Ok(())
}

// --- SSXAudioSystem::ScheduleTriggerTimer / TriggerTimerCallback. ------------------------------

/// `void SSXAudioSystem_ScheduleTriggerTimer(SSXAudioSystem* self)` (0x289400): create a 250 ms
/// monitor callback on the cBankMonitor `**(self+0x118) + 0x1d8` with the 64-bit member-function
/// pointer read from the image at 0x4a3600 and no user data.
pub fn ssx_audio_system_schedule_trigger_timer(c: &mut Cpu, this: u32) -> R<()> {
    let holder = vbase(c, this.wrapping_add(MUSIC_SYS));
    let mgr = vbase(c, holder);
    let callback = c.bus.read64(TRIGGER_CALLBACK);
    let manager = sx(mgr.wrapping_add(BANK_MANAGER));
    let args = Args::whole(&[manager, sx(0xfa), callback, 0, 0, 0, 0, 0]);
    icall(c, MONITOR_CREATE, &args)?;
    Ok(())
}

/// `int SSXAudioSystem_TriggerTimerCallback(void)` (0x289448): the delayed-timer callback calls
/// `gWorldTriggerManager->MonitorTriggers(1, 0)` and answers 1.
pub fn ssx_audio_system_trigger_timer_callback(c: &mut Cpu) -> R<u32> {
    let wtm = rd32(c, gp(c).wrapping_add(GP_TRIGGER_MANAGER as u32));
    gcall(c, MONITOR_TRIGGERS, [wtm, 1, 0])?;
    Ok(1)
}

/// `void SSXAudioSystem_EmptyCrowdHandler(void)` (0x289680): an empty callback.
pub fn ssx_audio_system_empty_crowd_handler() {}

// --- SSXAudioSystem::ApplyMusicTriggerPaint. ---------------------------------------------------

/// `void SSXAudioSystem_ApplyMusicTriggerPaint(SSXAudioSystem* self, Rider* rider, Obj* obj)`
/// (0x2899f8): for the focus rider and a non-null world-painter object, `obj`'s virtual
/// `BankID()` type code selects the peak-1/peak-2 location music (unless that song tag is
/// already current), does nothing for -1 and 0x21, and otherwise sets the music state through
/// the cMusicSys subobject's vtable slot 4.
pub fn ssx_audio_system_apply_music_trigger_paint(
    c: &mut Cpu,
    this: u32,
    rider: u32,
    obj: u32,
) -> R<()> {
    if crate::audio_update::call_find_rider(c, 0xffff_ffff)? != rider {
        return Ok(());
    }
    if obj == 0 {
        return Ok(());
    }
    let vt = rd32(c, obj.wrapping_add(4));
    let delta = c.lh(vt.wrapping_add(0x20)) as u32;
    let method = rd32(c, vt.wrapping_add(0x24));
    let ret = gcall(c, method, [obj.wrapping_add(delta)])?;
    // The method answers a pointer to the ambience bank ID in the query, a typed object.
    let code = c.peek_at(&[ret], |c| rd32(c, ret));
    let music = this.wrapping_add(MUSIC_SYS);
    match code {
        0xffff_ffff | 0x21 => {}
        0x1f => {
            if crate::bankmonitor_3::call_music_player_get_song_tag(c, music)? != 0x65 {
                crate::bankmanager_4::call_ssx_audio_system_play_music(c, this, 0, 0, 1, 0)?;
            }
        }
        0x20 => {
            if crate::bankmonitor_3::call_music_player_get_song_tag(c, music)? != 0x66 {
                crate::bankmanager_4::call_ssx_audio_system_play_music(c, this, 0, 0, 2, 0)?;
            }
        }
        other => {
            gvcall(c, music, MUSIC_VPTR - MUSIC_SYS, 4, &[other])?;
        }
    }
    Ok(())
}

// --- SSXAudioSystem::GetOutputModeOption / TakeBootMovieFlag. ---------------------------------

/// `int SSXAudioSystem_GetOutputModeOption(SSXAudioSystem* self)` (0x289dc0): the option index
/// of the sound mode in `self + 0x62b0`, through `OutputModeToOption`.
pub fn ssx_audio_system_get_output_mode_option(c: &mut Cpu, this: u32) -> R<u32> {
    let mode = read_audio(c, this, |a| a.audio_mode) as u32;
    crate::ssxaudio_2::call_output_mode_to_option(c, mode)
}

/// `bool SSXAudioSystem_TakeBootMovieFlag(SSXAudioSystem* self)` (0x289de0): return the
/// boot-movie flag at `self + 0x6c88` and clear it.
pub fn ssx_audio_system_take_boot_movie_flag(c: &mut Cpu, this: u32) -> u32 {
    with_audio(c, this, |a| {
        std::mem::take(&mut a.play_intro_movie_with_dj) as u32
    })
}

// --- SndLoadQueue_FinishCurrent. ---------------------------------------------------------------

/// Pop the front entry of one circular request ring of the async loader `this`: the ring is empty
/// when head and tail are equal (answer -1); otherwise read `array[tail]`, advance the tail
/// (wrapping to 0 at `size`) and return the sign-extended 32-bit entry.
fn pop_ring(c: &mut Cpu, this: u32, ring: Ring) -> u64 {
    let (size, data, head, tail) = ring_state(c, this, ring);
    if head == tail {
        return u64::MAX;
    }
    let entry = rd32(c, data.wrapping_add(tail << 2));
    let next = tail.wrapping_add(1);
    let stored = if (next as i32 as i64) < (size as i32 as i64) {
        next
    } else {
        0
    };
    set_ring_tail(c, this, ring, stored);
    sext(entry)
}

/// Call a callee with up to four arguments and return the full 64-bit `v0` (the old body compares
/// the whole `ASYNCFILE_cancel` answer against 1 before XORing it).
fn gcall64(c: &mut Cpu, f: u32, args: [u32; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::words(&args))?.v0)
}

/// Complete one busy async load: cancel and release the handle, then report the end through the
/// owner's vtable slot 5 with `(handle, -1, state, this + slot*0x40 + 0xc, 0, 0)`, where state
/// is 1 when the cancel answered 1, else 2; clear the busy flag.
fn finish_async_load(c: &mut Cpu, this: u32, handle: u64, slot: u64) -> R<()> {
    let file = rd32(c, this.wrapping_add(ASYNC_HANDLE));
    let cancel = gcall64(c, ASYNCFILE_CANCEL, [file, 0, 0, 0])?;
    let file = rd32(c, this.wrapping_add(ASYNC_HANDLE));
    ssx3_game_sys::ea_stream_file::call_get_result(c, file, 0, 0)?;
    let vt = rd32(c, this.wrapping_add(ASYNC_VPTR));
    let fnptr = rd32(c, vt.wrapping_add(0x2c));
    let delta = c.lh(vt.wrapping_add(0x28)) as u32;
    let a0 = this.wrapping_add(delta);
    let name = this.wrapping_add((slot as u32) << 6).wrapping_add(0xc);
    let state = if (cancel ^ 1) == 0 { 1 } else { 2 };
    gcall(
        c,
        fnptr,
        [a0, handle as u32, 0xffff_ffff, state, name, 0, 0],
    )?;
    with_audio_base(c, this, ASYNC_SYS, |a| a.async_busy = 0);
    Ok(())
}

/// `void SndLoadQueue_FinishCurrent(SndLoadQueue* self, int flush)` (0x289df0): pop the front
/// entries of the four request rings (user handle, filename slot, memory kind, main-memory
/// flags), complete a busy load by kind (0 or 2 and 1 share the cancel/release/report path),
/// flush the rings' tails to their heads when `flush` is set, and start the next load.
pub fn snd_load_queue_finish_current(c: &mut Cpu, this: u32, flush: u32) -> R<()> {
    let handle = pop_ring(c, this, Ring::UserHandle);
    let slot = pop_ring(c, this, Ring::Filename);
    let kind = pop_ring(c, this, Ring::Kind);
    // Flags ring: pop and drop.
    let (size, _, head, tail) = ring_state(c, this, Ring::Flags);
    if head != tail {
        let next = tail.wrapping_add(1);
        let stored = if (next as i32 as i64) < (size as i32 as i64) {
            next
        } else {
            0
        };
        set_ring_tail(c, this, Ring::Flags, stored);
    }
    if read_audio_base(c, this, ASYNC_SYS, |a| a.async_busy) != 0 {
        let kind = kind as i32;
        if kind == 0 || kind == 2 || kind == 1 {
            finish_async_load(c, this, handle, slot)?;
        }
    }
    if flush != 0 {
        for ring in [Ring::UserHandle, Ring::Filename, Ring::Kind, Ring::Flags] {
            let (_, _, head, _) = ring_state(c, this, ring);
            set_ring_tail(c, this, ring, head);
        }
    }
    crate::asyncsys::call_snd_load_queue_start_next(c, this)?;
    Ok(())
}

// --- SSXAudioSystem::OnRiderFinish. ------------------------------------------------------------

/// `void SSXAudioSystem_OnRiderFinish(SSXAudioSystem* self, Rider* rider)` (0x286ea0): only for
/// the focus rider of its view: raise the trick cheer, stop the rider's wipeout and trick meter
/// sounds, switch the music state to 36 (clearing the race-music flag) when the game mode is
/// big-air/halfpipe and the heat is before the next one, else to 10 when music is enabled; for a
/// rider that did not finish, play the place announcement (speech or celebration by race event,
/// game path and heat or race-finished); finally record the heat result in the world circuit.
pub fn ssx_audio_system_on_rider_finish_2(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    let view = read_rider(c, rider, |r| r.view_index) as u32;
    if crate::audio_update::call_find_rider(c, view)? != rider {
        return Ok(());
    }
    let replay = crate::audio_update::call_is_replay_playing(c)? != 0;
    let cheer_view = if replay {
        0
    } else {
        read_rider(c, rider, |r| r.view_index) as u32
    };
    let audio = rd32(c, gp(c).wrapping_add(GP_AUDIO as u32));
    crate::soundsys_7::call_crowd_audio_play_trick(c, audio, 2, cheer_view)?;
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop(c, rider)?;
    crate::soundsys_14::call_ssx_audio_system_stop_wipeout_loop_2(c, rider)?;
    crate::rider_events::call_stop_trick_meter_sound(c, this, rider)?;

    let app = rd32(c, gp(c).wrapping_add(GP_APP as u32));
    let manager = rd32(c, app.wrapping_add(0xc0));
    let (heat, next_heat) = read_game_mode_man(c, manager, |m| (m.heat_num, m.next_heat));
    let _be = gcall(c, BE_GET_BE, NO_ARGS)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let mode = c.lb(NEW_RACE.wrapping_add(NEW_RACE_GAME_MODE)) as u32;
    let in_race_mode = mode.wrapping_sub(2) < 2;
    let music = this.wrapping_add(MUSIC_SYS);
    let mut flag = 1u32;
    if in_race_mode
        && heat < next_heat
        && crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, this)? != 0
    {
        gvcall(c, music, MUSIC_VPTR - MUSIC_SYS, 4, &[0x24])?;
        flag = 0;
        with_audio(c, this, |a| a.race_music_on = 0);
    }
    if flag != 0 && crate::bankmanager::call_ssx_audio_system_is_game_music_enabled(c, this)? != 0 {
        gvcall(c, music, MUSIC_VPTR - MUSIC_SYS, 4, &[0xa])?;
    }

    let _be = gcall(c, BE_GET_BE, NO_ARGS)?;
    ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if read_rider(c, rider, |r| r.did_not_finish) == 0 {
        let race_event =
            crate::soundsys_4::call_ssx_audio_system_is_track_group0_event(c, this)? != 0;
        let speech = if race_event {
            0
        } else {
            let path = c.lb(NEW_RACE.wrapping_add(NEW_RACE_GAME_PATH)) as u32;
            if path == 2 {
                let ai = gcall(c, GET_AI, NO_ARGS)?;
                if ssx3_game_ai::rider_roster::call_all_players_finished(c, ai)? != 0 {
                    0
                } else {
                    1
                }
            } else if (heat as i64) < 3 {
                1
            } else {
                0
            }
        };
        if speech == 0 {
            crate::soundsys_4::call_ssx_audio_system_pa_say20c5(c, this, rider)?;
        } else {
            crate::soundsys_36::call_ssx_audio_system_pa_say20_c4(c, this, rider, 0, 0xffff_ffff)?;
        }
    }
    let path = c.lb(NEW_RACE.wrapping_add(NEW_RACE_GAME_PATH)) as u32;
    if path == 0 {
        crate::soundsys_4::call_ssx_audio_system_record_race_result(c, this)?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_exit_game(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_exit_game)
}

fn e_ssx_audio_system_exit_game(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_exit_game(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_unload_memory_bank(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_unload_memory_bank)
}

fn e_ssx_audio_system_unload_memory_bank(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_unload_memory_bank(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_on_quick_restart(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_quick_restart)
}

fn e_ssx_audio_system_on_quick_restart(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_on_quick_restart(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_start_pre_race_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_start_pre_race_music)
}

fn e_ssx_audio_system_start_pre_race_music(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_start_pre_race_music(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_inc_channel_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_inc_channel_volume)
}

fn e_ssx_audio_system_inc_channel_volume(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_inc_channel_volume(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dec_channel_volume(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dec_channel_volume)
}

fn e_ssx_audio_system_dec_channel_volume(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dec_channel_volume(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_prev_debug_mode(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_prev_debug_mode)
}

fn e_ssx_audio_system_prev_debug_mode(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_prev_debug_mode(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_next_debug_mode(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_next_debug_mode)
}

fn e_ssx_audio_system_next_debug_mode(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_next_debug_mode(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_schedule_trigger_timer(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_schedule_trigger_timer)
}

fn e_ssx_audio_system_schedule_trigger_timer(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_schedule_trigger_timer(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_apply_music_trigger_paint(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_apply_music_trigger_paint)
}

fn e_ssx_audio_system_apply_music_trigger_paint(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_apply_music_trigger_paint(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_get_output_mode_option(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_output_mode_option)
}

fn e_ssx_audio_system_get_output_mode_option(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_get_output_mode_option(
        c,
        a.w(0),
    )?))
}

fn a_snd_load_queue_finish_current(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_finish_current)
}

fn e_snd_load_queue_finish_current(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_finish_current(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_on_rider_finish_2(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_rider_finish_2)
}

fn e_ssx_audio_system_on_rider_finish_2(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_on_rider_finish_2(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_trigger_timer_callback(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_trigger_timer_callback)
}

fn e_ssx_audio_system_trigger_timer_callback(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_trigger_timer_callback(c)?))
}

fn a_ssx_audio_system_empty_crowd_handler(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ssx_audio_system_empty_crowd_handler();
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ssx_audio_system_take_boot_movie_flag(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_take_boot_movie_flag)
}

fn e_ssx_audio_system_take_boot_movie_flag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_take_boot_movie_flag(c, a.w(0))))
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_ApplyMusicTriggerPaint called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_apply_music_trigger_paint(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002899f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_apply_music_trigger_paint)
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
        let r = ssx_audio_system_apply_music_trigger_paint(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndLoadQueue_FinishCurrent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_load_queue_finish_current(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289df0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_load_queue_finish_current)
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
        let r = snd_load_queue_finish_current(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ExitGame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_exit_game(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00286a80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_exit_game)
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
        let r = ssx_audio_system_exit_game(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_EmptyCrowdHandler called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_empty_crowd_handler(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289680;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_empty_crowd_handler)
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
        ssx_audio_system_empty_crowd_handler();
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_6a80,
        a_ssx_audio_system_exit_game,
        "SSXAudioSystem_ExitGame",
    ),
    (
        0x0028_6d18,
        a_ssx_audio_system_unload_memory_bank,
        "SSXAudioSystem_UnloadMemoryBank",
    ),
    (
        0x0028_70a0,
        a_ssx_audio_system_on_quick_restart,
        "SSXAudioSystem_OnQuickRestart",
    ),
    (
        0x0028_72a8,
        a_ssx_audio_system_start_pre_race_music,
        "SSXAudioSystem_StartPreRaceMusic",
    ),
    (
        0x0028_79b0,
        a_ssx_audio_system_inc_channel_volume,
        "SSXAudioSystem_IncChannelVolume",
    ),
    (
        0x0028_79e0,
        a_ssx_audio_system_dec_channel_volume,
        "SSXAudioSystem_DecChannelVolume",
    ),
    (
        0x0028_9398,
        a_ssx_audio_system_prev_debug_mode,
        "SSXAudioSystem_PrevDebugMode",
    ),
    (
        0x0028_93c8,
        a_ssx_audio_system_next_debug_mode,
        "SSXAudioSystem_NextDebugMode",
    ),
    (
        0x0028_9400,
        a_ssx_audio_system_schedule_trigger_timer,
        "SSXAudioSystem_ScheduleTriggerTimer",
    ),
    (
        0x0028_9448,
        a_ssx_audio_system_trigger_timer_callback,
        "SSXAudioSystem_TriggerTimerCallback",
    ),
    (
        0x0028_9680,
        a_ssx_audio_system_empty_crowd_handler,
        "SSXAudioSystem_EmptyCrowdHandler",
    ),
    (
        0x0028_99f8,
        a_ssx_audio_system_apply_music_trigger_paint,
        "SSXAudioSystem_ApplyMusicTriggerPaint",
    ),
    (
        0x0028_9dc0,
        a_ssx_audio_system_get_output_mode_option,
        "SSXAudioSystem_GetOutputModeOption",
    ),
    (
        0x0028_9de0,
        a_ssx_audio_system_take_boot_movie_flag,
        "SSXAudioSystem_TakeBootMovieFlag",
    ),
    (
        0x0028_9df0,
        a_snd_load_queue_finish_current,
        "SndLoadQueue_FinishCurrent",
    ),
    (
        0x0028_6ea0,
        a_ssx_audio_system_on_rider_finish_2,
        "SSXAudioSystem_OnRiderFinish",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::difftest::{adopt_stale, hold_live};
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::world_painter::WpAmbience;

    // The offsets of typed fields, to fill the block.
    const RIDER_VIEW_INDEX: u32 = 0x870;
    const RIDER_DID_NOT_FINISH: u32 = 0x480;

    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x2590;
    const MAGIC: u32 = 0x5e20_004a;
    /// The result table the fake callees answer from, the call records of the register lanes the
    /// oracle does not compare (`t0`..`t3` and the full 64-bit `a2` of the timer), and the
    /// wrappers' result word.
    const RES: u32 = DATA + 0x10000;
    const REC: u32 = DATA + 0x10100;
    const REC_ASYNC: u32 = REC;
    const REC_MON: u32 = REC + 0x20;
    const REC_PLAY: u32 = REC + 0x60;
    const REC_HIST: u32 = REC + 0x70;
    const RESULT: u32 = DATA + 0x10200;

    // Result-table indices.
    const R_FIND: u32 = 0;
    const R_REPLAY: u32 = 1;
    const R_MUSIC_ENABLED: u32 = 2;
    const R_RACE_EVENT: u32 = 3;
    const R_AI_FINISHED: u32 = 4;
    const R_AI: u32 = 5;
    const R_GAME: u32 = 6;
    const R_BE: u32 = 7;
    const R_FREERIDE: u32 = 9;
    const R_HISTORY: u32 = 10;
    const R_TAG: u32 = 11;
    const R_SED: u32 = 12;
    const R_OUTPUT_OPTION: u32 = 13;
    const R_CANCEL: u32 = 14;
    const R_BANKID: u32 = 15;
    const R_ZERO: u32 = 63;

    // Fixture addresses (all inside DATA + 0x10000 .. DATA + 0x40000).
    const SELF: u32 = DATA + 0x20000;
    const RIDER: u32 = DATA + 0x12000;
    const OBJ: u32 = DATA + 0x13000;
    const MGR: u32 = DATA + 0x14000;
    const CFG: u32 = DATA + 0x15000;
    const VT_BANKDESTROY: u32 = DATA + 0x16000;
    const VT_MUSIC: u32 = DATA + 0x16100;
    const VT_OBJ: u32 = DATA + 0x16200;
    const VT_ASYNC: u32 = DATA + 0x16300;
    const CODE_WORD: u32 = DATA + 0x16400;
    const GAME_MODULE: u32 = DATA + 0x16500;
    const GAME_MODULE_OBJ: u32 = DATA + 0x16600;
    const BE_PTR: u32 = DATA + 0x16700;
    const AI_PTR: u32 = DATA + 0x16800;
    const WORLD: u32 = DATA + 0x16900;
    const AUDIO_PTR: u32 = DATA + 0x16a00;
    const WTM: u32 = DATA + 0x16b00;
    const LINK: u32 = DATA + 0x17000;
    const LINKVT: u32 = DATA + 0x18000;
    const RING_DATA: u32 = DATA + 0x19000;

    // The real virtual targets the fixtures put in their vtables; the fakes hook their override
    // slots (their ABI matches the virtual signature the old bodies call).
    const QUERY_DTOR: u32 = 0x002c_06c0;
    const INGAME_DATA_BANK_ID: u32 = 0x002b_c518;
    const MUSIC_SET_STATE: u32 = 0x002b_3bc0;
    const BANKMONITOR_DESTROYALL: u32 = 0x002a_d3c0;
    const ON_END_ASYNC_LOAD: u32 = 0x0028_bf38;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn set_res(c: &mut Cpu, index: u32, v: u32) {
        c.bus.write32(RES + 4 * index, v);
    }

    fn delta(r: &mut Rng) -> u16 {
        (r.next_u32() as i16 as i32 & !3) as u16
    }

    fn base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        for i in 0..64u32 {
            c.bus.write32(RES + 4 * i, 0);
            c.bus.write32(REC + 4 * i, 0);
        }
        r
    }

    // --- Fake callees (gated by GATE: the real bodies run when it is off). ----------------------

    fn fake_play_music(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write32(REC_PLAY, c.g[T0][0] as u32);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_play_history_add(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write32(REC_HIST, c.g[T0][0] as u32);
        c.bus.write32(REC_HIST + 4, c.g[T1][0] as u32);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_monitor_create(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write64(REC_MON, c.g[A2][0]);
        for i in 0..4 {
            c.bus
                .write32(REC_MON + 8 + 4 * i as u32, c.g[T0 + i as usize][0] as u32);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_on_end_async(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        for i in 0..3 {
            c.bus
                .write32(REC_ASYNC + 4 * i as u32, c.g[T0 + i as usize][0] as u32);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! res_fakes {
        ($(($name:ident, $shard:ident, $slot:ident, $gen:ident, $idx:expr $(,)?)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let v = c.bus.read32(RES + 4 * $idx);
                    c.g[V0][0] = sx(v);
                    c.pc = c.g[RA][0] as u32;
                }
            )*

            fn install_fakes() {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                hook(
                    0x0028_cf98,
                    fake_play_music);
                hook(
                    0x0029_5628,
                    fake_play_history_add);
                hook(
                    0x002a_dca0,
                    fake_monitor_create);
                hook(
                    0x0028_bf38,
                    fake_on_end_async);
            }
        };
    }

    res_fakes! {
        (
            fake_resume_audio,
            s07,
            OVERRIDE_00289BB8,
            f_00289bb8__generated,
            R_ZERO
        ),
        (
            fake_set_mode,
            s07,
            OVERRIDE_00285BE0,
            f_00285be0__generated,
            R_ZERO
        ),
        (
            fake_stop_song,
            s08,
            OVERRIDE_002B3AC0,
            f_002b3ac0__generated,
            R_ZERO
        ),
        (
            fake_stop_loop_sfx,
            s08,
            OVERRIDE_0029D678,
            f_0029d678__generated,
            R_ZERO
        ),
        (
            fake_clear_pending,
            s08,
            OVERRIDE_002A4550,
            f_002a4550__generated,
            R_ZERO
        ),
        (
            fake_stop_board_loops,
            s07,
            OVERRIDE_00292B48,
            f_00292b48__generated,
            R_ZERO
        ),
        (
            fake_stop_object_loops,
            s08,
            OVERRIDE_002980B0,
            f_002980b0__generated,
            R_ZERO
        ),
        (
            fake_mix_volume,
            s07,
            OVERRIDE_002883B0,
            f_002883b0__generated,
            R_ZERO
        ),
        (
            fake_monitor_destroy,
            s08,
            OVERRIDE_002ADDA0,
            f_002adda0__generated,
            R_ZERO
        ),
        (
            fake_speech_purge,
            s08,
            OVERRIDE_002B11B0,
            f_002b11b0__generated,
            R_ZERO
        ),
        (
            fake_stop_bank,
            s08,
            OVERRIDE_002AD650,
            f_002ad650__generated,
            R_ZERO
        ),
        (
            fake_bank_unattach,
            s07,
            OVERRIDE_0028BE90,
            f_0028be90__generated,
            R_ZERO
        ),
        (
            fake_reset_race_sounds,
            s07,
            OVERRIDE_002871B0,
            f_002871b0__generated,
            R_ZERO
        ),
        (
            fake_is_freeride,
            s08,
            OVERRIDE_002A4040,
            f_002a4040__generated,
            R_FREERIDE
        ),
        (
            fake_history_exists,
            s08,
            OVERRIDE_00295028,
            f_00295028__generated,
            R_HISTORY
        ),
        (
            fake_get_game,
            s07,
            OVERRIDE_0028B1C8,
            f_0028b1c8__generated,
            R_GAME
        ),
        (
            fake_be_get_be,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            R_BE
        ),
        (
            fake_be_get_interface,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            R_ZERO
        ),
        (
            fake_set_music_state,
            s08,
            OVERRIDE_002B3BC0,
            f_002b3bc0__generated,
            R_ZERO
        ),
        (
            fake_pick_random_song,
            s07,
            OVERRIDE_0028D488,
            f_0028d488__generated,
            R_ZERO
        ),
        (
            fake_speak_dj,
            s08,
            OVERRIDE_002A26F0,
            f_002a26f0__generated,
            R_ZERO
        ),
        (
            fake_start_next_speech,
            s08,
            OVERRIDE_002B1758,
            f_002b1758__generated,
            R_ZERO
        ),
        (
            fake_get_sed,
            s08,
            OVERRIDE_002B4908,
            f_002b4908__generated,
            R_SED
        ),
        (
            fake_set_channel_volume,
            s07,
            OVERRIDE_00287700,
            f_00287700__generated,
            R_ZERO
        ),
        (
            fake_set_debug_mode,
            s07,
            OVERRIDE_00288F60,
            f_00288f60__generated,
            R_ZERO
        ),
        (
            fake_monitor_triggers,
            s08,
            OVERRIDE_002B6950,
            f_002b6950__generated,
            R_ZERO
        ),
        (
            fake_find_rider,
            s07,
            OVERRIDE_00285D98,
            f_00285d98__generated,
            R_FIND
        ),
        (
            fake_bank_id,
            s08,
            OVERRIDE_002BC518,
            f_002bc518__generated,
            R_BANKID
        ),
        (
            fake_get_song_tag,
            s08,
            OVERRIDE_002B49E0,
            f_002b49e0__generated,
            R_TAG
        ),
        (
            fake_output_mode_option,
            s07,
            OVERRIDE_00289D60,
            f_00289d60__generated,
            R_OUTPUT_OPTION
        ),
        (
            fake_async_cancel,
            s14,
            OVERRIDE_003DFAF0,
            f_003dfaf0__generated,
            R_CANCEL
        ),
        (
            fake_async_release,
            s14,
            OVERRIDE_003DF9D8,
            f_003df9d8__generated,
            R_ZERO
        ),
        (
            fake_start_next_load,
            s07,
            OVERRIDE_0028A298,
            f_0028a298__generated,
            R_ZERO
        ),
        (
            fake_is_replay_playing,
            s07,
            OVERRIDE_00288AE0,
            f_00288ae0__generated,
            R_REPLAY
        ),
        (
            fake_is_game_music_enabled,
            s07,
            OVERRIDE_0028D960,
            f_0028d960__generated,
            R_MUSIC_ENABLED
        ),
        (
            fake_get_ai,
            s07,
            OVERRIDE_0028B1D8,
            f_0028b1d8__generated,
            R_AI
        ),
        (
            fake_stop_wipeout,
            s08,
            OVERRIDE_00296E20,
            f_00296e20__generated,
            R_ZERO
        ),
        (
            fake_stop_wipeout2,
            s08,
            OVERRIDE_00297438,
            f_00297438__generated,
            R_ZERO
        ),
        (
            fake_stop_trick_meter,
            s08,
            OVERRIDE_0029B3C0,
            f_0029b3c0__generated,
            R_ZERO
        ),
        (
            fake_play_trick_cheer,
            s08,
            OVERRIDE_002A73A8,
            f_002a73a8__generated,
            R_ZERO
        ),
        (
            fake_is_race_event,
            s08,
            OVERRIDE_002A4078,
            f_002a4078__generated,
            R_RACE_EVENT
        ),
        (
            fake_ai_race_finished,
            s00,
            OVERRIDE_0012A250,
            f_0012a250__generated,
            R_AI_FINISHED
        ),
        (
            fake_speak_pa_rider,
            s08,
            OVERRIDE_002A3708,
            f_002a3708__generated,
            R_ZERO
        ),
        (
            fake_speak_pa_place,
            s08,
            OVERRIDE_002A34D0,
            f_002a34d0__generated,
            R_ZERO
        ),
        (
            fake_record_result,
            s08,
            OVERRIDE_002A45C0,
            f_002a45c0__generated,
            R_ZERO
        ),
        (
            fake_query_dtor,
            s08,
            OVERRIDE_002C06C0,
            f_002c06c0__generated,
            R_ZERO
        ),
        (
            fake_bank_monitor_destroyall,
            s08,
            OVERRIDE_002AD3C0,
            f_002ad3c0__generated,
            R_ZERO
        ),
    }

    // --- Fixtures. ------------------------------------------------------------------------------

    /// Adopt the two virtual-base words (`SELF + 0x118` and the self-linked `MGR`) as `VbPtr`s
    /// (their blocks made stale) on about half the seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [SELF + MUSIC_SYS, MGR] {
                adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    fn exit_game_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_6a80;
        let mut r = base(c, seed, 0x2590_6a80);
        let this = SELF;
        put32(c, this + MUSIC_SYS, MGR);
        put32(c, MGR, MGR);
        put32(c, MGR + BANK_MONITOR_DESTROYALL_VT, VT_BANKDESTROY);
        c.bus.write16(VT_BANKDESTROY + 0x10, delta(&mut r));
        put32(c, VT_BANKDESTROY + 0x14, BANKMONITOR_DESTROYALL);
        let fields = [
            MUSIC_TRIGGER_QUERIES[0],
            MUSIC_TRIGGER_QUERIES[1],
            AMBIENCE_QUERIES[0],
            AMBIENCE_QUERIES[1],
            MIX_QUERIES[0],
            MIX_QUERIES[1],
        ];
        for (i, &off) in fields.iter().enumerate() {
            if (seed >> i) & 1 == 1 {
                let link = LINK + 0x100 * i as u32;
                let lvt = LINKVT + 0x100 * i as u32;
                put32(c, link + 4, lvt);
                c.bus.write16(lvt + 8, delta(&mut r));
                put32(c, lvt + 0xc, QUERY_DTOR);
                put32(c, this + off, link);
            }
        }
        c.g[A0][0] = sx(this);
        adopt_vbases(c, seed);
    }

    fn unload_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_6d18;
        let mut r = base(c, seed, 0x2590_6d18);
        let this = SELF;
        put32(c, this + MUSIC_SYS, MGR);
        put32(c, MGR, MGR);
        put32(c, MGR + BANK_CFG, CFG);
        put32(c, CFG + BANK_STATUS_0, (seed % 2) as u32);
        put32(c, CFG + BANK_HANDLE_0, r.next_u32());
        put32(c, CFG + BANK_STATUS_1, ((seed / 2) % 2) as u32);
        put32(c, CFG + BANK_HANDLE_1, r.next_u32());
        let bank = seed % 3;
        let id = 7u32;
        let stored = if seed % 5 == 0 { id ^ 1 } else { id };
        put32(c, this + BANK_SECTIONS + 4 * bank, stored);
        let obj = if seed % 2 == 0 { 0 } else { OBJ };
        put32(c, this + BANK_OBJECTS + 4 * bank, obj);
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx((bank << 8) | id);
        adopt_vbases(c, seed);
    }

    fn quick_restart_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_70a0;
        let _ = base(c, seed, 0x2590_70a0);
        set_res(c, R_FREERIDE, if seed % 3 == 0 { 0 } else { 1 });
        set_res(c, R_HISTORY, if seed % 2 == 0 { 0 } else { 1 });
        c.g[A0][0] = sx(SELF);
    }

    fn start_pre_race_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_72a8;
        let mut r = base(c, seed, 0x2590_72a8);
        let this = SELF;
        put32(c, GAME_MODULE + 0xc, GAME_MODULE_OBJ);
        put32(c, GAME_MODULE_OBJ + 8, r.next_u32());
        set_res(c, R_GAME, GAME_MODULE);
        set_res(c, R_BE, BE_PTR);
        c.bus.write8(0x0053_5c10, [5u8, 6, 0x20][seed as usize % 3]);
        c.bus
            .write8(0x0053_5c12, [4u8, 5, 9][(seed as usize / 3) % 3]);
        c.bus.write8(0x0053_5c11, [2u8, 1][(seed as usize / 9) % 2]);
        put32(
            c,
            this + SONG_PLAYING,
            if (seed / 18) % 2 == 0 { 0 } else { 0x1000 },
        );
        put32(c, this + MGR_GRUNT_CYCLE, 0xdead_0005);
        put32(c, this + SONG_ANNOUNCE_PENDING, 0xdead_0002);
        put32(c, this + SONG_ANNOUNCE_NUM, 0xdead_0003);
        put32(c, this + SONG_REMARK_FROM_LOCATION, 0xdead_0001);
        c.bus.write16(VT_MUSIC + 0x20, delta(&mut r));
        put32(c, VT_MUSIC + 0x24, MUSIC_SET_STATE);
        put32(c, this + MUSIC_VPTR, VT_MUSIC);
        set_res(c, R_HISTORY, ((seed / 36) % 2 == 0) as u32);
        set_res(c, R_SED, r.next_u32());
        c.g[A0][0] = sx(this);
    }

    fn channel_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = base(c, seed, salt);
        // The two 0.090909... step constants from the image's gp-relative data.
        put32(c, GAME_GP.wrapping_add(GP_STEP_UP as u32), 0x3dba_2e8c);
        put32(c, GAME_GP.wrapping_add(GP_STEP_DOWN as u32), 0x3dba_2e8c);
        let this = SELF;
        let ch = seed % 14;
        let ch_arg = if ch == 13 { 0xffff_ffff } else { ch };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(ch_arg);
        c.f[12] = if seed % 5 == 0 {
            r.edge_f32()
        } else {
            r.f32(1.5)
        };
        for k in 0..14u32 {
            let arg = if k == 13 { 0xffff_ffff } else { k };
            let addr = this.wrapping_add(arg << 4).wrapping_add(CHANNEL_VOLUMES);
            put32(c, addr, r.edge_f32());
        }
        c.pc = entry;
    }

    fn preset_setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = base(c, seed, salt);
        let preset = match seed % 10 {
            0 => 0,
            1 => 1,
            2 => 4,
            3 => 5,
            4 => 6,
            5 => 7,
            6 => 100,
            7 => 0xffff_ffff,
            8 => 0x8000_0000,
            _ => r.next_u32(),
        };
        put32(c, SELF + PRESET, preset);
        c.g[A0][0] = sx(SELF);
        c.pc = entry;
    }

    fn schedule_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_9400;
        let _ = base(c, seed, 0x2590_9400);
        // The 8-byte trigger callback member pointer from the image at 0x4a3600.
        put32(c, TRIGGER_CALLBACK, 0xffff_0000);
        put32(c, TRIGGER_CALLBACK + 4, 0x0028_9448);
        let this = SELF;
        put32(c, this + MUSIC_SYS, MGR);
        put32(c, MGR, MGR);
        c.g[A0][0] = sx(this);
        adopt_vbases(c, seed);
    }

    fn trigger_callback_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_9448;
        let _ = base(c, seed, 0x2590_9448);
        put32(
            c,
            GAME_GP.wrapping_add(GP_TRIGGER_MANAGER as u32),
            WTM + 0x40 * (seed % 4),
        );
        c.g[A0][0] = sx(SELF);
    }

    fn empty_handler_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_9680;
        let _ = base(c, seed, 0x2590_9680);
        c.g[RA][0] = sx(0x0030_0000 + 8 * seed);
    }

    fn apply_paint_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x2590_99f8);
        let this = SELF;
        let rider = RIDER;
        let obj = if (seed / 3) % 5 == 0 { 0 } else { OBJ };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(rider);
        c.g[A2][0] = sx(obj);
        set_res(c, R_FIND, if seed % 3 == 0 { rider + 0x40 } else { rider });
        let code = [0xffff_ffffu32, 0x1f, 0x20, 0x21, 0x33][((seed / 2) % 5) as usize];
        put32(c, CODE_WORD, code);
        set_res(c, R_BANKID, CODE_WORD);
        set_res(c, R_TAG, [0x65u32, 0x66, 0][((seed / 15) % 3) as usize]);
        put32(c, OBJ + 4, VT_OBJ);
        c.bus.write16(VT_OBJ + 0x20, delta(&mut r));
        put32(c, VT_OBJ + 0x24, INGAME_DATA_BANK_ID);
        c.bus.write16(VT_MUSIC + 0x20, delta(&mut r));
        put32(c, VT_MUSIC + 0x24, MUSIC_SET_STATE);
        put32(c, this + MUSIC_VPTR, VT_MUSIC);
        c.pc = 0x0028_99f8;
    }

    fn output_mode_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_9dc0;
        let mut r = base(c, seed, 0x2590_9dc0);
        put32(c, SELF + OUTPUT_MODE, seed % 5);
        set_res(c, R_OUTPUT_OPTION, r.next_u32() | 0x8000_0000);
        c.g[A0][0] = sx(SELF);
    }

    fn boot_flag_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0028_9de0;
        let mut r = base(c, seed, 0x2590_9de0);
        let flag = if seed % 3 == 0 { 0 } else { r.next_u32() };
        put32(c, SELF + BOOT_MOVIE_FLAG, flag);
        c.g[A0][0] = sx(SELF);
    }

    fn finish_current_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x2590_9df0);
        let this = SELF;
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(if seed % 3 == 0 { 1 } else { 0 });
        put32(c, this, 0x0080_5000);
        put32(c, this + ASYNC_BUSY, if seed % 4 != 0 { 1 } else { 0 });
        let kinds = [0u32, 1, 2, 3, 0xffff_ffff, 1, 0, 2, 1, 2];
        for k in 0..4u32 {
            let ring = this + RING_USER_HANDLE + 0x10 * k;
            let size = 1 + r.next_u32() % 4;
            let data = RING_DATA + 0x100 * k;
            let head = r.next_u32() % size;
            let mut tail = r.next_u32() % size;
            if r.next_u32() % 4 != 0 && head == tail {
                tail = (tail + 1) % size;
            }
            put32(c, ring, size);
            put32(c, ring + 4, data);
            put32(c, ring + 8, head);
            put32(c, ring + 0xc, tail);
            for i in 0..size {
                let v = if k == 2 {
                    kinds[(r.next_u32() % 10) as usize]
                } else {
                    r.next_u32()
                };
                put32(c, data + 4 * i, v);
            }
        }
        set_res(c, R_CANCEL, [0u32, 1, 2, 0xffff_ffff][seed as usize % 4]);
        c.bus.write16(VT_ASYNC + 0x28, delta(&mut r));
        put32(c, VT_ASYNC + 0x2c, ON_END_ASYNC_LOAD);
        put32(c, this + ASYNC_VPTR, VT_ASYNC);
        c.pc = 0x0028_9df0;
    }

    fn on_rider_finish_setup(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x2590_6ea0);
        let this = SELF;
        let rider = RIDER;
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(rider);
        put32(c, rider + RIDER_VIEW_INDEX, r.next_u32() % 4);
        let finished = seed % 3 == 0;
        put32(
            c,
            rider + RIDER_DID_NOT_FINISH,
            if finished { r.next_u32() | 1 } else { 0 },
        );
        hold_live::<Rider>(c, rider);
        set_res(c, R_FIND, if seed % 7 == 0 { rider + 0x40 } else { rider });
        set_res(c, R_REPLAY, ((seed / 2) % 2) as u32);
        set_res(c, R_MUSIC_ENABLED, (((seed / 3) % 4) != 0) as u32);
        set_res(c, R_RACE_EVENT, ((seed / 4) % 2) as u32);
        set_res(c, R_AI_FINISHED, ((seed / 5) % 2) as u32);
        set_res(c, R_AI, AI_PTR);
        set_res(c, R_BE, BE_PTR);
        put32(c, GAME_GP.wrapping_add(GP_AUDIO as u32), AUDIO_PTR);
        put32(c, GAME_GP.wrapping_add(GP_APP as u32), WORLD);
        put32(c, WORLD + 0xc0, CFG);
        let a = [0u32, 2, 3, 5][((seed / 6) % 4) as usize];
        let b = a.wrapping_add([1, u32::MAX, 0][((seed / 24) % 3) as usize]);
        put32(c, CFG, a);
        put32(c, CFG + 0x70, b);
        adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, CFG);
        c.bus
            .write8(0x0053_5c10, [2u8, 3, 0, 1][((seed / 48) % 4) as usize]);
        c.bus
            .write8(0x0053_5c11, [0u8, 2, 1, 2][((seed / 7) % 4) as usize]);
        put32(c, this + RACE_MUSIC_FLAG, 0xdead_0004);
        c.bus.write16(VT_MUSIC + 0x20, delta(&mut r));
        put32(c, VT_MUSIC + 0x24, MUSIC_SET_STATE);
        put32(c, this + MUSIC_VPTR, VT_MUSIC);
        c.pc = 0x0028_6ea0;
    }

    // --- Value wrappers. ------------------------------------------------------------------------

    fn new_trigger_callback(c: &mut Cpu) {
        a_ssx_audio_system_trigger_timer_callback(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_output_mode(c: &mut Cpu) {
        a_ssx_audio_system_get_output_mode_option(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_boot_flag(c: &mut Cpu) {
        a_ssx_audio_system_take_boot_movie_flag(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    // Branches: every subset of the six query pointers present or absent; the first link deleted
    // without a clear, each later link loading its pointer before clearing the previous one, all
    // six destructors called with flags 3; the cBankMonitor slot-2 callback.
    #[test]
    fn ssx_audio_system_exit_game_boundary() {
        fakes::boundary(a_ssx_audio_system_exit_game, 300, &exit_game_setup);
    }

    // Branches: handle section matching or not; bank 0 (probe at 0x300) or other (tone stop and
    // probe at 0x360); probe idle (handle or next word) vs busy (-1); bank object empty or set
    // (unattach with bank + 8 and clear both slots).
    #[test]
    fn ssx_audio_system_unload_memory_bank_boundary() {
        fakes::boundary(a_ssx_audio_system_unload_memory_bank, 300, &unload_setup);
    }

    // Branches: IsEventMode4 nonzero (early return) or zero; then IsTrackedSoundPlaying nonzero
    // or zero (TrackSound with six arguments, t0 and t1 zero).
    #[test]
    fn ssx_audio_system_on_quick_restart_boundary() {
        fakes::boundary(
            a_ssx_audio_system_on_quick_restart,
            300,
            &quick_restart_setup,
        );
    }

    // Branches: game mode 5/6 or other; song set (vtable SetMusicState 0) or random song and
    // location music; play history live or not; event 4/5 with path 2 (DJ line and next speech)
    // or not (location remark); SEDVALUE stored.
    #[test]
    fn ssx_audio_system_start_pre_race_music_boundary() {
        fakes::boundary(
            a_ssx_audio_system_start_pre_race_music,
            300,
            &start_pre_race_setup,
        );
    }

    // Every channel 0..12 plus the out-of-range -1 (wrapped record address), the two step
    // constants from the image, the volume record and the f12 argument.
    #[test]
    fn ssx_audio_system_inc_channel_volume_boundary() {
        fakes::boundary(a_ssx_audio_system_inc_channel_volume, 280, &|c, seed| {
            channel_setup(c, seed, 0x2590_79b0, 0x0028_79b0)
        });
    }

    #[test]
    fn ssx_audio_system_dec_channel_volume_boundary() {
        fakes::boundary(a_ssx_audio_system_dec_channel_volume, 280, &|c, seed| {
            channel_setup(c, seed, 0x2590_79e0, 0x0028_79e0)
        });
    }

    // Branches: preset 0 (wrap to 5), 1..6, 100, 0xffffffff, 0x80000000 and random values; the
    // stored preset and the SetDebugMode argument.
    #[test]
    fn ssx_audio_system_prev_debug_mode_boundary() {
        fakes::boundary(a_ssx_audio_system_prev_debug_mode, 240, &|c, seed| {
            preset_setup(c, seed, 0x2590_9398, 0x0028_9398)
        });
    }

    #[test]
    fn ssx_audio_system_next_debug_mode_boundary() {
        fakes::boundary(a_ssx_audio_system_next_debug_mode, 240, &|c, seed| {
            preset_setup(c, seed, 0x2590_93c8, 0x0028_93c8)
        });
    }

    // The timer creates the callback at mgr + 0x1d8 with the 64-bit member-function pointer from
    // the image (recorded full-width in a2) and t0..t3 zero.
    #[test]
    fn ssx_audio_system_schedule_trigger_timer_boundary() {
        fakes::boundary(
            a_ssx_audio_system_schedule_trigger_timer,
            200,
            &schedule_setup,
        );
    }

    // The callback calls the world-trigger monitor with (manager, 1, 0) and answers 1.
    #[test]
    fn ssx_audio_system_trigger_timer_callback_boundary() {
        fakes::boundary(new_trigger_callback, 200, &trigger_callback_setup);
    }

    // The empty handler only returns.
    #[test]
    fn ssx_audio_system_empty_crowd_handler_boundary() {
        fakes::boundary_mapped(
            a_ssx_audio_system_empty_crowd_handler,
            120,
            &empty_handler_setup,
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: rider not the focus rider; null object; type code -1, 0x1f (tag 0x65 or not),
    // 0x20 (tag 0x66 or not), 0x21, or another code (music state through slot 4).
    #[test]
    fn ssx_audio_system_apply_music_trigger_paint_boundary() {
        fakes::boundary(
            a_ssx_audio_system_apply_music_trigger_paint,
            300,
            &apply_paint_setup,
        );
    }

    /// The ambience bank ID lies in a live ambience query, and memory holds old bytes there.
    #[test]
    fn ssx_audio_system_apply_music_trigger_paint_typed_ambience_boundary() {
        fakes::boundary(
            a_ssx_audio_system_apply_music_trigger_paint,
            300,
            &|c, seed| {
                apply_paint_setup(c, seed);
                // `CODE_WORD` is the query's `bank_id`, at +8.
                adopt_stale::<WpAmbience>(c, CODE_WORD - 8);
            },
        );
    }

    #[test]
    fn ssx_audio_system_get_output_mode_option_boundary() {
        fakes::boundary(new_output_mode, 100, &output_mode_setup);
    }

    // The flag's value (zero, small, high bit set) and the cleared word.
    #[test]
    fn ssx_audio_system_take_boot_movie_flag_boundary() {
        fakes::boundary_mapped(new_boot_flag, 200, &boot_flag_setup, fakes::kernel_map, &[]);
    }

    // Branches: each ring empty, wrapping or advancing; kind 0/1/2/completing or left alone;
    // busy or idle; cancel answer 1 or another value (state 1 vs 2); flush or not; the owner's
    // completion callback with handle, -1, state, name pointer and the two zero arguments.
    #[test]
    fn snd_load_queue_finish_current_boundary() {
        fakes::boundary(a_snd_load_queue_finish_current, 500, &finish_current_setup);
    }

    // Branches: rider not the focus rider; replay or not; music on or off in race modes 2/3 with
    // heat before next heat (state 36) or the fallback state 10; rider already finished or not;
    // speech or celebration selected by race event, game path 2 with race finished or not, or
    // heat below 3; heat-result recording for game path 0.
    #[test]
    fn ssx_audio_system_on_rider_finish_boundary() {
        fakes::boundary(
            a_ssx_audio_system_on_rider_finish_2,
            400,
            &on_rider_finish_setup,
        );
    }
}
