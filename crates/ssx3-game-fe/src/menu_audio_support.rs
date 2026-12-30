//! Front-end audio controls over the audio system's live guest layout.
//!
//! Legacy calls replace only their explicit inputs. Unresolved descendant
//! contracts retain the current boundary lanes, without copying a register
//! file or saving floating-point residue in native state. Preview's concrete
//! MusicPlayer slot is already native; its old a2 preparation is not an input.

use crate::abi;
use crate::audio_update_support::player_song;
use crate::call::{Flow, JOB_RA, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, MUSIC_SYS, SPEECH_SYS, SsxAudio, audio_vbase, read_audio, read_audio_base,
    with_audio, with_audio_base,
};
use ssx3_game_base::vbase::vbase;

const AUDIO_PLAYER: u32 = 0x118;
#[cfg(test)]
const AUDIO_SFX_PAUSED: u32 = 0x5fb0;
#[cfg(test)]
const AUDIO_GAME_PAUSED: u32 = 0x5fb4;
#[cfg(test)]
const AUDIO_MODE: u32 = 0x608c;
const SOUND_MONITOR: u32 = 0x1d8;
#[cfg(test)]
const SOUND_PAUSED: u32 = 0x26c;
const SOUND_MONITOR_VTABLE: u32 = 0xab0;
const MONITOR_STOP_ALL_SLOT: u32 = 0x10;
#[cfg(test)]
const SPEECH_INSTANCES: u32 = 4;
const PLAYER_ENTRIES: u32 = 4;
#[cfg(test)]
const PLAYER_SONG: u32 = 0x408;
const PLAYER_VTABLE: u32 = 0x5440;
const PLAYER_EVENT_SLOT: u32 = 0x18;
const SONG_PREVIEW_EVENT: u32 = 0xa0;
const TRIGGER_MANAGER_GP: u32 = 0x21e4;

const MUSIC_STOP: u32 = 0x002b_3ac0;
const MUSIC_FADE_OUT: u32 = 0x002b_3d48;
const AUDIO_SET_MODE: u32 = 0x0028_5be0;
const MONITOR_KILL_TIMERS: u32 = 0x002a_dda0;
const BANK_UNLOAD: u32 = 0x0028_bce8;
const AUDIO_PAUSE_SFX: u32 = 0x0029_ce28;
const MUSIC_PAUSE: u32 = 0x002b_3a70;
const MONITOR_RESUME: u32 = 0x002a_d300;
const MONITOR_RESET_DISTANCES: u32 = 0x002a_d810;
const TRIGGERS_ACTIVATE: u32 = 0x002b_6a68;
const SPEECH_STOP_STREAM: u32 = 0x002b_0320;
const SONG_PAUSE: u32 = 0x002b_2018;
const SONG_RESUME: u32 = 0x002b_2070;
const MUSIC_POST_EVENT: u32 = 0x002b_3b88;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Flow {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)
}

/// The bank manager: `cMusicSys::_vb$10cStreamSys`, then `cStreamSys::_vb$12cBankManager`.
fn sound_system(c: &mut Cpu, audio: u64) -> u64 {
    let player = audio_vbase(c, audio as u32, SsxAudio::MUSIC_SYS_VBASE);
    sx(vbase(c, player))
}

pub fn unload_front_end_audio(c: &mut Cpu, audio: u64) -> Flow {
    let player = sx(field(audio, AUDIO_PLAYER));
    let (mode, next_mode) = read_audio(c, audio as u32, |a| {
        (a.radio_mode_id, a.front_end_radio_mode_id)
    });
    if mode == 2 || next_mode == 2 {
        legacy_call(c, MUSIC_STOP, &[player])?;
    } else {
        c.f[12] = 1.0f32.to_bits();
        legacy_call(c, MUSIC_FADE_OUT, &[player])?;
    }
    legacy_call(c, AUDIO_SET_MODE, &[audio, 0])?;
    let sound = sound_system(c, audio);
    legacy_call(c, MONITOR_KILL_TIMERS, &[sx(field(sound, SOUND_MONITOR))])?;

    let sound = sound_system(c, audio);
    let table = c.lw(field(sound, SOUND_MONITOR_VTABLE));
    let delta = c.lh(field(table, MONITOR_STOP_ALL_SLOT)) as u32;
    let target = c.lw(field(table, MONITOR_STOP_ALL_SLOT + 4));
    let monitor = field(sound, SOUND_MONITOR);
    legacy_call(c, target as u32, &[sx(monitor.wrapping_add(delta)), target])?;
    let sound = sound_system(c, audio);
    legacy_call(c, BANK_UNLOAD, &[sound, 0])
}

pub fn pause_game_audio(c: &mut Cpu, audio: u64) -> Flow {
    if read_audio(c, audio as u32, |a| a.audio_paused) == 0 {
        legacy_call(c, AUDIO_PAUSE_SFX, &[audio])?;
        legacy_call(c, MUSIC_PAUSE, &[sx(field(audio, AUDIO_PLAYER))])?;
        with_audio(c, audio as u32, |a| a.audio_paused = 1);
    }
    Ok(())
}

pub fn resume_sfx(c: &mut Cpu, audio: u64, trigger_manager_slot: u32) -> Flow {
    if read_audio(c, audio as u32, |a| a.sfx_paused) != 0 {
        // The player is sampled before clearing the flag, its pointee after.
        let player = audio_vbase(c, audio as u32, SsxAudio::MUSIC_SYS_VBASE);
        with_audio(c, audio as u32, |a| a.sfx_paused = 0);
        let sound = sx(vbase(c, player));
        legacy_call(c, MONITOR_RESUME, &[sx(field(sound, SOUND_MONITOR))])?;
        let sound = sound_system(c, audio);
        with_audio_base(c, sound as u32, BANK_MANAGER, |a| a.monitor_paused = 0);
        let sound = sound_system(c, audio);
        legacy_call(
            c,
            MONITOR_RESET_DISTANCES,
            &[sx(field(sound, SOUND_MONITOR))],
        )?;
        let triggers = c.lw(trigger_manager_slot);
        legacy_call(c, TRIGGERS_ACTIVATE, &[triggers])?;
    }
    Ok(())
}

pub fn stop_speech_instance(c: &mut Cpu, speech: u64, index: u32) -> Flow {
    let instances = sx(read_audio_base(c, speech as u32, SPEECH_SYS, |a| {
        a.speech_instance
    }));
    let slot = (instances as u32).wrapping_add(index.wrapping_mul(4));
    let instance = c.lw(slot);
    if instance != 0 {
        // Keep this explicit legacy call-site word until the downstream
        // StopStream contract is closed; it is not native local storage.
        legacy_call(c, SPEECH_STOP_STREAM, &[instance, sx(slot)])?;
    }
    Ok(())
}

pub fn pause_music(c: &mut Cpu, player: u64) -> Flow {
    let song = player_song(c, player);
    if song != 0 {
        legacy_call(c, SONG_PAUSE, &[song])?;
    }
    Ok(())
}

pub fn resume_music(c: &mut Cpu, player: u64) -> Flow {
    let song = player_song(c, player);
    if song != 0 {
        legacy_call(c, SONG_RESUME, &[song])?;
    }
    Ok(())
}

pub fn play_preview(c: &mut Cpu, player: u64, index: u32) -> Flow {
    let config = if index < 64 {
        sx(read_audio_base(c, player as u32, MUSIC_SYS, |a| {
            a.music_song_config[index as usize]
        }))
    } else {
        let entry = field(player, index.wrapping_mul(4).wrapping_add(PLAYER_ENTRIES));
        c.lw(entry)
    };
    let event = c.lw(field(config, SONG_PREVIEW_EVENT));
    if (event as i64) >= 0 {
        let table = c.lw(field(player, PLAYER_VTABLE));
        let delta = c.lh(field(table, PLAYER_EVENT_SLOT)) as u32;
        let target = c.lw(field(table, PLAYER_EVENT_SLOT + 4)) as u32;
        let adjusted = sx((player as u32).wrapping_add(delta));
        if target == MUSIC_POST_EVENT {
            crate::audio_update_support::post_event(c, adjusted, event)?;
        } else {
            // Unknown extensions retain the original virtual-call ABI.
            legacy_call(c, target, &[adjusted, event, player])?;
        }
    }
    Ok(())
}

fn unload_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let audio = abi::arg64(c, 0);
    if unload_front_end_audio(c, audio).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn pause_game_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let audio = abi::arg64(c, 0);
    if pause_game_audio(c, audio).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn resume_sfx_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let audio = abi::arg64(c, 0);
    let triggers = (c.g[GP][0] as u32).wrapping_add(TRIGGER_MANAGER_GP);
    if resume_sfx(c, audio, triggers).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn stop_speech_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let speech = abi::arg64(c, 0);
    let index = abi::arg(c, 1);
    if stop_speech_instance(c, speech, index).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn pause_music_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let player = abi::arg64(c, 0);
    if pause_music(c, player).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn resume_music_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let player = abi::arg64(c, 0);
    if resume_music(c, player).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn preview_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let player = abi::arg64(c, 0);
    let index = abi::arg(c, 1);
    if play_preview(c, player, index).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// SSXAudioSystem_PauseGameAudio called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pause_game_adapter(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289b70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(pause_game_adapter)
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
        let return_address = c.g[RA][0];
        let audio = ssx3_ee_rt::cpu::sx(x0);
        if pause_game_audio(c, audio).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_StopInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_speech_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b11b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(stop_speech_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let return_address = c.g[RA][0];
        let speech = ssx3_ee_rt::cpu::sx(x0);
        let index = x1;
        if stop_speech_instance(c, speech, index).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_Pause called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pause_music_adapter(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3a70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(pause_music_adapter)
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
        let return_address = c.g[RA][0];
        let player = ssx3_ee_rt::cpu::sx(x0);
        if pause_music(c, player).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_Resume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_resume_music_adapter(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3a98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(resume_music_adapter)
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
        let return_address = c.g[RA][0];
        let player = ssx3_ee_rt::cpu::sx(x0);
        if resume_music(c, player).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ResumeSfx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_resume_sfx_adapter(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029ce70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(resume_sfx_adapter)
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
        let return_address = c.g[RA][0];
        let audio = ssx3_ee_rt::cpu::sx(x0);
        let triggers = (c.g[GP][0] as u32).wrapping_add(TRIGGER_MANAGER_GP);
        if resume_sfx(c, audio, triggers).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_6200,
        unload_adapter,
        "SSXAudioSystem_UnloadFrontEndAudio",
    ),
    (
        0x0028_9b70,
        pause_game_adapter,
        "SSXAudioSystem_PauseGameAudio",
    ),
    (0x0029_ce70, resume_sfx_adapter, "SSXAudioSystem_ResumeSfx"),
    (
        0x002b_11b0,
        stop_speech_adapter,
        "SpeechSystem_StopInstance",
    ),
    (0x002b_3a70, pause_music_adapter, "MusicPlayer_Pause"),
    (0x002b_3a98, resume_music_adapter, "MusicPlayer_Resume"),
    (0x002b_4978, preview_adapter, "MusicPlayer_PlayPreview"),
];

#[cfg(test)]
mod tests {
    const AUDIO_NEXT_MODE: u32 = 0x6090;
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3, V0};

    const GATE: u32 = DATA + 0x3f1c0;
    const MAGIC: u32 = 0x6e13_000d;
    const BASE: u32 = DATA + 0x380000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE: u32 = BASE + 8;
    const OUTCOME: u32 = BASE + 12;
    const UNWIND_PC: u32 = BASE + 16;
    const EXPECTED_CALLS: u32 = BASE + 20;
    const JOURNAL: u32 = BASE + 0x1000;
    const AUDIO: u32 = BASE + 0x2000;
    const PLAYER: u32 = BASE + 0xa000;
    const SONG: u32 = BASE + 0x10000;
    const NEXT_SONG: u32 = BASE + 0x10080;
    const SPEECH: u32 = BASE + 0x10100;
    const INSTANCES: u32 = BASE + 0x10200;
    const CONFIG: u32 = BASE + 0x10300;
    const ROOT_ONE: u32 = BASE + 0x10400;
    const ROOT_TWO: u32 = BASE + 0x10410;
    const ROOT_THREE: u32 = BASE + 0x10420;
    const TRIGGERS_ONE: u32 = BASE + 0x10500;
    const TRIGGERS_TWO: u32 = BASE + 0x10600;
    const SOUND_ONE: u32 = BASE + 0x11000;
    const SOUND_TWO: u32 = BASE + 0x12000;
    const SOUND_THREE: u32 = BASE + 0x13000;
    const MONITOR_TABLE_ONE: u32 = BASE + 0x14000;
    const MONITOR_TABLE_TWO: u32 = BASE + 0x14080;
    const PLAYER_TABLE: u32 = BASE + 0x14100;
    const BANK_MONITOR_TABLE: u32 = 0x0048_3b88;
    const MUSIC_PLAYER_TABLE: u32 = 0x0048_38f8;
    const MONITOR_RESET: u32 = 0x002a_df80;
    const SONG_POST_EVENT: u32 = 0x002b_20c8;
    const PLAYER_SEQUENCE: u32 = 0x418;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn trigger_slot(c: &Cpu) -> u32 {
        (c.g[GP][0] as u32).wrapping_add(TRIGGER_MANAGER_GP)
    }

    fn record(c: &mut Cpu, target: u32, arguments: usize, float: bool) -> (u64, u32) {
        let first = c.g[A0][0];
        let index = c.bus.read32(COUNT);
        assert!(index < 5, "bounded menu-audio calls");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x40;
        c.bus.write32(at, target);
        let mut hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        for i in 0..arguments {
            let value = c.g[A0 + i][0];
            c.bus.write64(at + 8 + i as u32 * 8, value);
            hash = fakes::mix(hash ^ value.rotate_left(i as u32 * 7));
        }
        if float {
            let bits = c.f[12];
            c.bus.write32(at + 0x28, bits);
            hash = fakes::mix(hash ^ u64::from(bits));
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(hash ^ i as u64);
        }
        for i in 0..4 {
            c.f[12 + i] = fakes::mix(hash ^ (i + 8) as u64) as u32;
        }
        c.g[V0][0] = hash;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        (first, index)
    }

    fn mutate(c: &mut Cpu, target: u32, first: u64) {
        if c.bus.read32(MUTATE) == 0 {
            return;
        }
        match target {
            MUSIC_STOP | MUSIC_FADE_OUT => {
                difftest::store32(c, AUDIO + AUDIO_PLAYER, ROOT_TWO);
                c.bus.write32(AUDIO + AUDIO_MODE, 7);
                c.bus.write32(AUDIO + AUDIO_NEXT_MODE, 2);
            }
            AUDIO_SET_MODE => {
                difftest::store32(c, AUDIO + AUDIO_PLAYER, ROOT_THREE);
            }
            MONITOR_KILL_TIMERS => {
                difftest::store32(c, AUDIO + AUDIO_PLAYER, ROOT_ONE);
                c.bus
                    .write32(SOUND_ONE + SOUND_MONITOR_VTABLE, MONITOR_TABLE_TWO);
            }
            MONITOR_RESET => {
                difftest::store32(c, AUDIO + AUDIO_PLAYER, ROOT_TWO);
                c.bus
                    .write16(MONITOR_TABLE_TWO + MONITOR_STOP_ALL_SLOT, 0x7ffc);
            }
            AUDIO_PAUSE_SFX => {
                c.bus.write32(AUDIO + AUDIO_GAME_PAUSED, 0x77);
                difftest::store32(c, AUDIO + AUDIO_PLAYER, ROOT_TWO);
            }
            MUSIC_PAUSE => {
                c.bus.write32(AUDIO + AUDIO_GAME_PAUSED, 0x88);
            }
            MONITOR_RESUME => {
                assert_eq!(c.bus.read32(AUDIO + AUDIO_SFX_PAUSED), 0);
                difftest::store32(c, AUDIO + AUDIO_PLAYER, ROOT_TWO);
            }
            MONITOR_RESET_DISTANCES => {
                assert_eq!(c.bus.read32(SOUND_TWO + SOUND_PAUSED), 0);
                let slot = trigger_slot(c);
                c.bus.write32(slot, TRIGGERS_TWO);
            }
            SPEECH_STOP_STREAM => {
                c.bus.write32(INSTANCES, 0);
                c.bus.write32(SPEECH + SPEECH_INSTANCES, INSTANCES + 0x40);
            }
            SONG_PAUSE | SONG_RESUME => {
                c.bus.write32(PLAYER + PLAYER_SONG, NEXT_SONG);
            }
            SONG_POST_EVENT => {
                c.bus.write32(first as u32, 0xaabb_ccdd);
                c.bus.write32(PLAYER + PLAYER_SONG, NEXT_SONG);
                c.bus.write32(PLAYER + PLAYER_SEQUENCE, 0);
            }
            _ => {}
        }
    }

    macro_rules! fake {
        ($fake:ident, $previous:ident, $target:expr, $old:path, $arguments:expr, $float:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                let (first, _index) = record(c, $target, $arguments, $float);
                mutate(c, $target, first);
            }
        };
    }

    fake!(
        fake_stop,
        PREV_STOP,
        MUSIC_STOP,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_fade,
        PREV_FADE,
        MUSIC_FADE_OUT,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        true
    );
    fake!(
        fake_mode,
        PREV_MODE,
        AUDIO_SET_MODE,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_timers,
        PREV_TIMERS,
        MONITOR_KILL_TIMERS,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_monitor_reset,
        PREV_MONITOR_RESET,
        MONITOR_RESET,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_unload,
        PREV_UNLOAD,
        BANK_UNLOAD,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_pause_sfx,
        PREV_PAUSE_SFX,
        AUDIO_PAUSE_SFX,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_music_pause,
        PREV_MUSIC_PAUSE,
        MUSIC_PAUSE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_resume,
        PREV_RESUME,
        MONITOR_RESUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_distances,
        PREV_DISTANCES,
        MONITOR_RESET_DISTANCES,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_triggers,
        PREV_TRIGGERS,
        TRIGGERS_ACTIVATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_speech_stop,
        PREV_SPEECH_STOP,
        SPEECH_STOP_STREAM,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_song_pause,
        PREV_SONG_PAUSE,
        SONG_PAUSE,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_song_resume,
        PREV_SONG_RESUME,
        SONG_RESUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_song_event,
        PREV_SONG_EVENT,
        SONG_POST_EVENT,
        ssx3_game_base::difftest::fakes::deleted_body,
        3,
        false
    );

    fn old_player_event(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        ssx3_game_base::difftest::fakes::deleted_body(c);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, object: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MUTATE, (seed / 3) & 1);
        c.bus.write32(OUTCOME, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write32(EXPECTED_CALLS, 0);
        c.g[A0][0] = wide(seed, object);
        for (i, reg) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = wide(seed + i as u32, 0x8172_6345 ^ seed ^ i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3f01_2345 ^ seed.rotate_left(i as u32 * 3);
        }
        c.bus.write32(AUDIO + AUDIO_PLAYER, ROOT_ONE);
        c.bus.write32(ROOT_ONE, SOUND_ONE);
        c.bus.write32(ROOT_TWO, SOUND_TWO);
        c.bus.write32(ROOT_THREE, SOUND_THREE);
        for sound in [SOUND_ONE, SOUND_TWO, SOUND_THREE] {
            c.bus.write32(
                sound + SOUND_MONITOR_VTABLE,
                if seed % 3 == 0 {
                    BANK_MONITOR_TABLE
                } else {
                    MONITOR_TABLE_ONE
                },
            );
            c.bus.write32(sound + SOUND_PAUSED, 0x8765_4321);
        }
        for (table, slot, target) in [
            (BANK_MONITOR_TABLE, MONITOR_STOP_ALL_SLOT, MONITOR_RESET),
            (MUSIC_PLAYER_TABLE, PLAYER_EVENT_SLOT, MUSIC_POST_EVENT),
        ] {
            crate::slot(c, table, slot, target, 0);
        }
        for (table, delta) in [(MONITOR_TABLE_ONE, 0x20), (MONITOR_TABLE_TWO, -0x20i16)] {
            c.bus.write16(table + MONITOR_STOP_ALL_SLOT, delta as u16);
            c.bus
                .write32(table + MONITOR_STOP_ALL_SLOT + 4, MONITOR_RESET);
        }
        c.bus.write16(PLAYER_TABLE + PLAYER_EVENT_SLOT, 0);
        c.bus
            .write32(PLAYER_TABLE + PLAYER_EVENT_SLOT + 4, MUSIC_POST_EVENT);
        c.bus.write32(PLAYER + PLAYER_VTABLE, PLAYER_TABLE);
        let slot = trigger_slot(c);
        c.bus.write32(slot, TRIGGERS_ONE);
        macro_rules! hook {
            ($shard:ident, $slot:ident, $fake:ident, $previous:ident) => {
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)),
                    $fake,
                );
            };
        }
        hook!(s08, OVERRIDE_002B3AC0, fake_stop, PREV_STOP);
        hook!(s08, OVERRIDE_002B3D48, fake_fade, PREV_FADE);
        hook!(s07, OVERRIDE_00285BE0, fake_mode, PREV_MODE);
        hook!(s08, OVERRIDE_002ADDA0, fake_timers, PREV_TIMERS);
        hook!(
            s08,
            OVERRIDE_002ADF80,
            fake_monitor_reset,
            PREV_MONITOR_RESET
        );
        hook!(s07, OVERRIDE_0028BCE8, fake_unload, PREV_UNLOAD);
        hook!(s08, OVERRIDE_0029CE28, fake_pause_sfx, PREV_PAUSE_SFX);
        hook!(s08, OVERRIDE_002B3A70, fake_music_pause, PREV_MUSIC_PAUSE);
        hook!(s08, OVERRIDE_002AD300, fake_resume, PREV_RESUME);
        hook!(s08, OVERRIDE_002AD810, fake_distances, PREV_DISTANCES);
        hook!(s08, OVERRIDE_002B6A68, fake_triggers, PREV_TRIGGERS);
        hook!(s08, OVERRIDE_002B0320, fake_speech_stop, PREV_SPEECH_STOP);
        hook!(s08, OVERRIDE_002B2018, fake_song_pause, PREV_SONG_PAUSE);
        hook!(s08, OVERRIDE_002B2070, fake_song_resume, PREV_SONG_RESUME);
        hook!(s08, OVERRIDE_002B20C8, fake_song_event, PREV_SONG_EVENT);
        hook!(s08, OVERRIDE_002B3B88, old_player_event, PREV_PLAYER_EVENT);
    }

    /// The audio system's music-system word and the three roots' words typed, their blocks
    /// wrong (the fakes' root swaps store through them).
    fn adopt_vbases(c: &mut Cpu) {
        for at in [AUDIO + AUDIO_PLAYER, ROOT_ONE, ROOT_TWO, ROOT_THREE] {
            difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
        }
    }

    fn expect_calls(c: &mut Cpu, total: u32) {
        let unwind = c.bus.read32(UNWIND_AT);
        let expected = if unwind < total { unwind + 1 } else { total };
        c.bus.write32(EXPECTED_CALLS, expected);
    }

    fn finish(c: &mut Cpu, return_address: u32) {
        assert_eq!(c.bus.read32(COUNT), c.bus.read32(EXPECTED_CALLS));
        if c.pc == return_address {
            c.bus.write32(OUTCOME, 1);
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    macro_rules! oracle {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                let return_address = c.g[RA][0] as u32;
                $adapter(c);
                finish(c, return_address);
            }
        };
    }

    oracle!(new_unload, unload_adapter);

    #[test]
    fn unload_front_end_audio_boundary() {
        // Either mode requests a stop, neither requests a one-second fade;
        // live roots/vtable mutate at every callback; all five calls unwind.
        fakes::boundary(new_unload, 84, &|c, seed| {
            setup(c, seed, 0x0028_6200, AUDIO);
            c.bus
                .write32(AUDIO + AUDIO_MODE, [2, 0, 7][(seed % 3) as usize]);
            c.bus
                .write32(AUDIO + AUDIO_NEXT_MODE, [7, 2, 0][(seed % 3) as usize]);
            if seed % 7 != 0 {
                c.bus.write32(UNWIND_AT, seed % 7 - 1);
            }
            expect_calls(c, 5);
            // The second 21 seeds of every 42: the virtual-base words typed, their blocks wrong.
            if (seed / 21) % 2 == 1 {
                adopt_vbases(c);
            }
        });
    }

    oracle!(new_pause_game, pause_game_adapter);

    #[test]
    fn pause_game_audio_boundary() {
        // Unpaused/already paused, whole-word this forwarding, callback
        // flag mutation, both unwind sites and the final post-callback store.
        fakes::boundary(new_pause_game, 48, &|c, seed| {
            setup(c, seed, 0x0028_9b70, AUDIO);
            c.bus.write32(
                AUDIO + AUDIO_GAME_PAUSED,
                if seed % 4 == 0 { 0x8000_0000 } else { 0 },
            );
            match seed % 4 {
                1 => c.bus.write32(UNWIND_AT, 0),
                2 => c.bus.write32(UNWIND_AT, 1),
                _ => {}
            }
            expect_calls(c, if seed % 4 == 0 { 0 } else { 2 });
        });
    }

    oracle!(new_resume_sfx, resume_sfx_adapter);

    #[test]
    fn resume_sfx_boundary() {
        // Clear/set including negative flags, flag cleared before callbacks,
        // a replaced sound root/trigger singleton, all three unwind sites.
        fakes::boundary(new_resume_sfx, 72, &|c, seed| {
            setup(c, seed, 0x0029_ce70, AUDIO);
            c.bus.write32(
                AUDIO + AUDIO_SFX_PAUSED,
                [0, 1, 0x8000_0000][(seed % 3) as usize],
            );
            if (seed / 3) % 4 != 3 {
                c.bus.write32(UNWIND_AT, (seed / 3) % 4);
            }
            expect_calls(c, if seed % 3 == 0 { 0 } else { 3 });
            // The second 12 seeds of every 24: the virtual-base words typed, their blocks wrong.
            if (seed / 12) % 2 == 1 {
                adopt_vbases(c);
            }
        });
    }

    oracle!(new_stop_speech, stop_speech_adapter);

    #[test]
    fn stop_speech_instance_boundary() {
        // Null/present slots, wrapping low-word indices with noncanonical
        // high halves, instance/array mutation and the sole unwind site.
        fakes::boundary(new_stop_speech, 48, &|c, seed| {
            setup(c, seed, 0x002b_11b0, SPEECH);
            let index = [0, 1, 7, u32::MAX][(seed % 4) as usize];
            let slot = INSTANCES.wrapping_add(index.wrapping_mul(4));
            c.g[A1][0] = wide(seed / 4, index);
            c.bus.write32(SPEECH + SPEECH_INSTANCES, INSTANCES);
            c.bus.write32(slot, if seed % 3 == 0 { 0 } else { SONG });
            if seed % 3 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            expect_calls(c, u32::from(seed % 3 != 0));
        });
    }

    oracle!(new_pause_music, pause_music_adapter);

    #[test]
    fn pause_music_boundary() {
        // Null/present songs, noncanonical player words, callback song
        // replacement and unwind; no fictitious float or volatile outputs.
        fakes::boundary(new_pause_music, 36, &|c, seed| {
            setup(c, seed, 0x002b_3a70, PLAYER);
            c.bus
                .write32(PLAYER + PLAYER_SONG, if seed % 3 == 0 { 0 } else { SONG });
            if seed % 3 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            expect_calls(c, u32::from(seed % 3 != 0));
        });
    }

    oracle!(new_resume_music, resume_music_adapter);

    #[test]
    fn resume_music_boundary() {
        // The independent resume entry covers the same null/present,
        // full-word input, mutation and unwind cases as pause.
        fakes::boundary(new_resume_music, 36, &|c, seed| {
            setup(c, seed, 0x002b_3a98, PLAYER);
            c.bus
                .write32(PLAYER + PLAYER_SONG, if seed % 3 == 0 { 0 } else { SONG });
            if seed % 3 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            expect_calls(c, u32::from(seed % 3 != 0));
        });
    }

    oracle!(new_preview, preview_adapter);

    fn preview_map(_: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] == u64::from(MUSIC_POST_EVENT) {
            // Compose the actual slot implementation. Its old a2 = player
            // preparation dies before the observed SongInstance event call.
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn play_preview_boundary() {
        // Negative/zero/positive event ids; wrapping indices; signed vtable
        // deltas; missing sequence/song; callback mutation and inner unwind.
        fakes::boundary_mapped(
            new_preview,
            144,
            &|c, seed| {
                setup(c, seed, 0x002b_4978, PLAYER);
                let index = [0, 1, 7, u32::MAX][(seed % 4) as usize];
                c.g[A1][0] = wide(seed / 4, index);
                let entry = PLAYER
                    .wrapping_add(index.wrapping_mul(4))
                    .wrapping_add(PLAYER_ENTRIES);
                c.bus.write32(entry, CONFIG);
                c.bus.write32(
                    CONFIG + SONG_PREVIEW_EVENT,
                    [u32::MAX, 0, 0x7fff_ffff, 0x8000_0000][((seed / 4) % 4) as usize],
                );
                let delta = [0, 0x20, -0x20i16][((seed / 16) % 3) as usize];
                c.bus
                    .write16(PLAYER_TABLE + PLAYER_EVENT_SLOT, delta as u16);
                c.bus.write32(
                    PLAYER + PLAYER_VTABLE,
                    if delta == 0 {
                        MUSIC_PLAYER_TABLE
                    } else {
                        PLAYER_TABLE
                    },
                );
                let adjusted = PLAYER.wrapping_add(delta as i32 as u32);
                c.bus
                    .write32(adjusted + PLAYER_SEQUENCE, u32::from((seed / 3) % 3 != 0));
                c.bus.write32(
                    adjusted + PLAYER_SONG,
                    if (seed / 9) % 3 == 0 { 0 } else { SONG },
                );
                if seed % 3 == 1 {
                    c.bus.write32(UNWIND_AT, 0);
                }
                let event = c.bus.read32(CONFIG + SONG_PREVIEW_EVENT) as i32;
                let forwards = event >= 0 && (seed / 3) % 3 != 0 && (seed / 9) % 3 != 0;
                expect_calls(c, u32::from(forwards));
            },
            preview_map,
            &[],
        );
    }
}
