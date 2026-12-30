//! Native controls over the audio system's preserved guest objects.
//!
//! Unresolved legacy descendants receive their actual surviving argument
//! lanes. This bridge preserves their boundary; it is not a no-read proof.
//! Incoming-lane proofs and remaining descendants are recorded in n13's
//! menu_audio_control_support/audit-proofs.tsv.

use crate::abi;
use crate::audio_update_support::{
    player_sequence, player_song, set_player_sequence, set_player_song,
};
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::A0;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::V0;
use ssx3_ee_rt::cpu::reg::{A2, GP, RA};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, BANK_MONITOR, SOUND_SYS, SPEECH_SYS, SsxAudio, audio_vbase, read_audio,
    read_audio_base, with_audio, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::vbase::vbase;

const BANK_SIZE: u32 = 0x60;
#[cfg(test)]
const AUDIO_PLAYER: u32 = 0x118;
#[cfg(test)]
const BANKS: u32 = 0xacc;
#[cfg(test)]
const AUDIO_SFX_PAUSED: u32 = 0x5fb0;
#[cfg(test)]
const SOUND_PAUSED: u32 = 0x26c;
#[cfg(test)]
const MONITOR_PENDING: u32 = 0x8e8;
#[cfg(test)]
const MONITOR_INSTANCES: u32 = 0x8ec;
#[cfg(test)]
const SPEECH_STREAM: u32 = 4;
#[cfg(test)]
const PLAYER_SONG: u32 = 0x408;
#[cfg(test)]
const PLAYER_SEQUENCE: u32 = 0x418;
const SOUND_MONITOR: u32 = 0x1d8;
const INSTANCE_COUNT: u32 = 64;
const INSTANCE_SIZE: u32 = 0xc0;
const INSTANCE_DISTANCE: u32 = 0x5c;
const SET_MODE_SLOT: u32 = 0x10;
const STREAM_OWNER_GP: u32 = 0x6c4;
const SONG_BANK: u32 = 0x34;
const TIMER_CALLBACKS: [u32; 3] = [0x004a_3838, 0x004a_3840, 0x004a_3848];

const BANK_UNLOAD: u32 = 0x0028_b528;
const MONITOR_PAUSE_ALL: u32 = 0x002a_d2a8;
const INSTANCE_RESUME: u32 = 0x002a_cb30;
const STREAM_STOP: u32 = 0x002a_ae40;
const SND_LOCK: u32 = 0x003b_58a0;
const STREAM_HANDLE: u32 = 0x002b_2488;
const STREAM_SET_PITCH: u32 = 0x003b_7fb8;
const SND_UNLOCK: u32 = 0x003b_58d8;
const PATH_SET_PAUSED: u32 = 0x003d_1038;
const MUSIC_TRACK: u64 = 0x1100_0002;
const KILL_TIMERS_BY_CALLBACK: u32 = 0x002a_dde0;
const CANCEL_BANK: u32 = 0x0028_a728;
const MANAGER_UNLOAD_BANK: u32 = 0x0028_bce8;
const MUSIC_RESUME: u32 = 0x002b_3a98;
const SONG_DESTROY: u32 = 0x002b_1f78;
const SONG_FADE_OUT: u32 = 0x002b_2418;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole(arguments))?.v0)
}

pub fn unload_bank(c: &mut Cpu, manager: u64, bank: u32) -> Flow {
    let offset = bank.wrapping_mul(BANK_SIZE);
    let banks = sx(read_audio_base(c, manager as u32, BANK_MANAGER, |a| {
        a.bank_manager_bank
    }));
    legacy_call(
        c,
        BANK_UNLOAD,
        &[sx((banks as u32).wrapping_add(offset)), sx(offset)],
    )?;
    Ok(())
}

pub fn pause_sfx(c: &mut Cpu, audio: u64) -> Flow {
    if read_audio(c, audio as u32, |a| a.sfx_paused) == 0 {
        // `cMusicSys::_vb$10cStreamSys`, then `cStreamSys::_vb$12cBankManager`.
        let player = audio_vbase(c, audio as u32, SsxAudio::MUSIC_SYS_VBASE);
        with_audio(c, audio as u32, |a| a.sfx_paused = 1);
        let sound = vbase(c, player);
        with_audio_base(c, sound, BANK_MANAGER, |a| a.monitor_paused = 1);
        let player = audio_vbase(c, audio as u32, SsxAudio::MUSIC_SYS_VBASE);
        let sound = sx(vbase(c, player));
        legacy_call(
            c,
            MONITOR_PAUSE_ALL,
            &[sx(field(sound, SOUND_MONITOR)), audio],
        )?;
    }
    Ok(())
}

/// `mBankMonitorInstance` of the bank monitor at `monitor`, sign-extended.
fn monitor_instances(c: &mut Cpu, monitor: u64) -> u64 {
    read_audio_base(c, monitor as u32, BANK_MONITOR, |a| {
        sx(a.bank_monitor_instance)
    })
}

pub fn resume_all(c: &mut Cpu, monitor: u64) -> Flow {
    for index in 0..INSTANCE_COUNT {
        let instances = monitor_instances(c, monitor);
        let instance = (instances as u32).wrapping_add(index * INSTANCE_SIZE);
        legacy_call(c, INSTANCE_RESUME, &[sx(instance)])?;
    }
    with_audio_base(c, monitor as u32, BANK_MONITOR, |a| {
        a.bank_monitor_paused = 0
    });
    Ok(())
}

pub fn reset_distances(c: &mut Cpu, monitor: u64) {
    for index in 0..INSTANCE_COUNT {
        let instances = monitor_instances(c, monitor);
        let word = (instances as u32)
            .wrapping_add(index * INSTANCE_SIZE)
            .wrapping_add(INSTANCE_DISTANCE);
        // The distance word of a live instance is lent for the store itself (a window
        // at the instance base does not reach it).
        c.lend_at(&[word], |c| {
            c.sw(word, u64::from((-1.0f32).to_bits()));
        });
    }
}

pub fn sound_manager_ref_stop_all(c: &mut Cpu, reference: u64, mode: u64) -> Result<u64, Unwound> {
    // Despite the inventory name, this is cSoundSys_SetMode: the real
    // PS2SoundManager table's slot 2 consumes the forwarded output mode.
    let object = sx(read_audio_base(c, reference as u32, SOUND_SYS, |a| {
        a.sound_sys_manager
    }));
    let table = c.lw(object as u32);
    let delta = c.lh(field(table, SET_MODE_SLOT)) as u32;
    let target = c.lw(field(table, SET_MODE_SLOT + 4)) as u32;
    c.g[A2][0] = object;
    legacy_call(c, target, &[sx((object as u32).wrapping_add(delta)), mode])
}

pub fn stop_stream(c: &mut Cpu, speech: u64, owner_slot: u32) -> Flow {
    let owner = c.lw(owner_slot);
    let stream = sx(read_audio_base(c, speech as u32, SPEECH_SYS, |a| {
        a.speech_instance
    }));
    // `cSpeechSys::_vb$10cStreamSys`.
    let streams = sx(vbase(c, owner as u32));
    legacy_call(c, STREAM_STOP, &[streams, stream])?;
    Ok(())
}

fn set_song_paused(c: &mut Cpu, song: u64, paused: bool) -> Flow {
    legacy_call(c, SND_LOCK, &[])?;
    let stream = legacy_call(c, STREAM_HANDLE, &[song])?;
    if (stream as i64) >= 0 {
        let pitch = if paused { 0 } else { 0x1000 };
        legacy_call(c, STREAM_SET_PITCH, &[stream, pitch])?;
    }
    legacy_call(c, SND_UNLOCK, &[])?;
    legacy_call(c, PATH_SET_PAUSED, &[MUSIC_TRACK, u64::from(paused)])?;
    Ok(())
}

pub fn pause_song(c: &mut Cpu, song: u64) -> Flow {
    set_song_paused(c, song, true)
}

pub fn resume_song(c: &mut Cpu, song: u64) -> Flow {
    set_song_paused(c, song, false)
}

pub fn stop_song(c: &mut Cpu, player: u64) -> Flow {
    for callback in TIMER_CALLBACKS {
        let callback = c.ld(callback);
        // `cMusicSys::_vb$10cStreamSys`, then `cStreamSys::_vb$12cBankManager`.
        let root = vbase(c, player as u32);
        let sound = sx(vbase(c, root));
        legacy_call(
            c,
            KILL_TIMERS_BY_CALLBACK,
            &[sx(field(sound, SOUND_MONITOR)), callback],
        )?;
    }

    let song = player_song(c, player);
    if song != 0 {
        let root = vbase(c, player as u32);
        let bank = c.lw(field(song, SONG_BANK));
        let sound = sx(vbase(c, root));
        legacy_call(c, CANCEL_BANK, &[sound, bank])?;

        let root = vbase(c, player as u32);
        let song = player_song(c, player);
        let sound = sx(vbase(c, root));
        let bank = c.lw(field(song, SONG_BANK));
        legacy_call(c, MANAGER_UNLOAD_BANK, &[sound, bank])?;
    }

    legacy_call(c, MUSIC_RESUME, &[player])?;
    let song = player_song(c, player);
    set_player_sequence(c, player, 0);
    if song != 0 {
        legacy_call(c, SONG_DESTROY, &[song, 3])?;
    }
    set_player_song(c, player, 0);
    Ok(())
}

pub fn fade_out(c: &mut Cpu, player: u64, duration: FpuF32) -> Flow {
    if player_sequence(c, player) != 0 {
        let song = player_song(c, player);
        if song != 0 {
            c.f[12] = duration.0;
            legacy_call(c, SONG_FADE_OUT, &[song])?;
        }
    }
    Ok(())
}

fn unload_bank_adapter(c: &mut Cpu) {
    adapt(c, unload_bank_adapter_entry)
}

fn unload_bank_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let manager = a.d(0);
    let bank = a.w(1);
    unload_bank(c, manager, bank)?;
    Ok(Out::VOID)
}

fn pause_sfx_adapter(c: &mut Cpu) {
    adapt(c, pause_sfx_adapter_entry)
}

fn pause_sfx_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    pause_sfx(c, object)?;
    Ok(Out::VOID)
}

fn resume_all_adapter(c: &mut Cpu) {
    adapt(c, resume_all_adapter_entry)
}

fn resume_all_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    resume_all(c, object)?;
    Ok(Out::VOID)
}

fn reset_distances_adapter(c: &mut Cpu) {
    adapt(c, reset_distances_adapter_entry)
}

fn reset_distances_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let monitor = a.d(0);
    reset_distances(c, monitor);
    Ok(Out::VOID)
}

fn sound_manager_ref_adapter(c: &mut Cpu) {
    adapt(c, sound_manager_ref_adapter_entry)
}

fn sound_manager_ref_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let reference = a.d(0);
    let mode = a.d(1);
    Ok(Out::raw(sound_manager_ref_stop_all(c, reference, mode)?))
}

fn stop_stream_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let speech = abi::arg64(c, 0);
    let owner_slot = (c.g[GP][0] as u32).wrapping_add(STREAM_OWNER_GP);
    if stop_stream(c, speech, owner_slot).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn pause_song_adapter(c: &mut Cpu) {
    adapt(c, pause_song_adapter_entry)
}

fn pause_song_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    pause_song(c, object)?;
    Ok(Out::VOID)
}

fn resume_song_adapter(c: &mut Cpu) {
    adapt(c, resume_song_adapter_entry)
}

fn resume_song_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    resume_song(c, object)?;
    Ok(Out::VOID)
}

fn stop_song_adapter(c: &mut Cpu) {
    adapt(c, stop_song_adapter_entry)
}

fn stop_song_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let object = a.d(0);
    stop_song(c, object)?;
    Ok(Out::VOID)
}

fn fade_out_adapter(c: &mut Cpu) {
    adapt(c, fade_out_adapter_entry)
}

fn fade_out_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let player = a.d(0);
    let duration = a.f(0);
    fade_out(c, player, duration)?;
    Ok(Out::VOID)
}

/// SndBankMan_UnloadBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_unload_bank_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028bce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(unload_bank_adapter)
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
        let manager = ssx3_ee_rt::cpu::sx(x0);
        let bank = x1;
        if unload_bank(c, manager, bank).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_PauseSfx called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pause_sfx_adapter(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0029ce28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(pause_sfx_adapter)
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
        let object = ssx3_ee_rt::cpu::sx(x0);
        if pause_sfx(c, object).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_StopSong called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stop_song_adapter(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3ac0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(stop_song_adapter)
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
        let object = ssx3_ee_rt::cpu::sx(x0);
        if stop_song(c, object).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_FadeOut called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fade_out_adapter(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3d48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fade_out_adapter)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let player = ssx3_ee_rt::cpu::sx(x0);
        let duration = ssx3_game_base::ps2f::FpuF32(f0);
        if fade_out(c, player, duration).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_bce8, unload_bank_adapter, "SndBankMan_UnloadBank"),
    (0x0029_ce28, pause_sfx_adapter, "SSXAudioSystem_PauseSfx"),
    (0x002a_d300, resume_all_adapter, "BankMonitor_ResumeAll"),
    (
        0x002a_d810,
        reset_distances_adapter,
        "BankMonitor_ResetDistances",
    ),
    (
        0x002a_df80,
        sound_manager_ref_adapter,
        "SoundManagerRef_StopAll",
    ),
    (
        0x002b_0320,
        stop_stream_adapter,
        "SpeechInstance_StopStream",
    ),
    (0x002b_2018, pause_song_adapter, "SongInstance_Pause"),
    (0x002b_2070, resume_song_adapter, "SongInstance_Resume"),
    (0x002b_3ac0, stop_song_adapter, "MusicPlayer_StopSong"),
    (0x002b_3d48, fade_out_adapter, "MusicPlayer_FadeOut"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f1f0;
    const MAGIC: u32 = 0x6e13_0010;
    const BASE: u32 = DATA + 0x3e0000;
    const COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE: u32 = BASE + 8;
    const EXPECTED: u32 = BASE + 12;
    const OUTCOME: u32 = BASE + 16;
    const UNWIND_PC: u32 = BASE + 20;
    const HANDLE_RESULT: u32 = BASE + 24;
    const RESULT: u32 = BASE + 32;
    const AFTER_RESUME: u32 = BASE + 40;
    const JOURNAL: u32 = BASE + 0x1000;
    const AUDIO: u32 = BASE + 0x4000;
    const PLAYER: u32 = BASE + 0xb000;
    const SONG: u32 = BASE + 0xb800;
    const SONG_TWO: u32 = BASE + 0xb900;
    const SONG_THREE: u32 = BASE + 0xba00;
    const MANAGER: u32 = BASE + 0xc000;
    const MONITOR: u32 = BASE + 0xd000;
    const ROOT_ONE: u32 = BASE + 0xda00;
    const ROOT_TWO: u32 = BASE + 0xda10;
    const ROOT_THREE: u32 = BASE + 0xda20;
    const SOUND_ONE: u32 = BASE + 0xe000;
    const SOUND_TWO: u32 = BASE + 0xe800;
    const SOUND_THREE: u32 = BASE + 0xf000;
    const REFERENCE: u32 = BASE + 0xf800;
    const OBJECT: u32 = BASE + 0xf900;
    const TABLE: u32 = BASE + 0xfa00;
    const VOICES_ONE: u32 = BASE + 0x10000;
    const VOICES_TWO: u32 = BASE + 0x14000;
    const BANK_ARRAY: u32 = BASE + 0x18000;
    const STREAM_OWNER: u32 = BASE + 0x1c000;
    const STREAM_ARRAY: u32 = BASE + 0x1c100;
    const SOUND_MANAGER_TABLE: u32 = 0x0048_35f8;
    const SET_OUTPUT_MODE: u32 = 0x002a_8d90;

    fn wide(seed: u32, low: u32) -> u64 {
        u64::from(low)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn record(c: &mut Cpu, target: u32, arguments: usize, float: bool) -> (u64, u32) {
        let first = c.g[A0][0];
        let index = c.bus.read32(COUNT);
        assert!(index < INSTANCE_COUNT, "bounded audio-control journal");
        c.bus.write32(COUNT, index + 1);
        let at = JOURNAL + index * 0x40;
        c.bus.write32(at, target);
        let mut hash = fakes::mix(u64::from(target) ^ u64::from(index) << 32);
        // Only actual object/id/key/mode inputs are journaled. In particular,
        // unresolved a2/a3 forwarding is not turned into fictitious inputs.
        for i in 0..arguments {
            let argument = c.g[A0 + i][0];
            c.bus.write64(at + 8 + i as u32 * 8, argument);
            hash = fakes::mix(hash ^ argument.rotate_left(i as u32 * 7));
        }
        if float {
            c.bus.write32(at + 0x20, c.f[12]);
            hash = fakes::mix(hash ^ u64::from(c.f[12]));
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(hash ^ i as u64);
        }
        for i in 0..4 {
            c.f[12 + i] = fakes::mix(hash ^ (i + 8) as u64) as u32;
        }
        c.g[V0][0] = if target == STREAM_HANDLE {
            c.bus.read64(HANDLE_RESULT)
        } else {
            hash
        };
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        (first, index)
    }

    fn mutate(c: &mut Cpu, target: u32, first: u64, index: u32) {
        if c.bus.read32(MUTATE) == 0 {
            return;
        }
        match target {
            BANK_UNLOAD => c.bus.write32(MANAGER + BANKS, BANK_ARRAY + BANK_SIZE),
            MONITOR_PAUSE_ALL => {
                assert_ne!(c.bus.read32(AUDIO + AUDIO_SFX_PAUSED), 0);
                difftest::store32(c, AUDIO + AUDIO_PLAYER, ROOT_TWO);
                c.bus.write32(AUDIO + AUDIO_SFX_PAUSED, 0x77);
            }
            INSTANCE_RESUME => {
                let voices = if index % 2 == 0 {
                    VOICES_TWO
                } else {
                    VOICES_ONE
                };
                c.bus.write32(MONITOR + MONITOR_INSTANCES, voices);
                c.bus.write32(MONITOR + MONITOR_PENDING, index + 1);
                c.bus.write32(first as u32 + 0x14, index ^ 0x8765_4321);
            }
            SET_OUTPUT_MODE => {
                c.bus.write32(REFERENCE, OBJECT + 0x20);
                c.bus.write32(OBJECT, TABLE);
            }
            STREAM_STOP => {
                c.bus.write32(SONG + SPEECH_STREAM, 0x7788);
                difftest::store32(c, STREAM_OWNER, STREAM_ARRAY + 0x40);
            }
            KILL_TIMERS_BY_CALLBACK => {
                let root = [ROOT_TWO, ROOT_THREE, ROOT_ONE][index as usize];
                difftest::store32(c, PLAYER, root);
                if index < 2 {
                    c.bus.write64(
                        TIMER_CALLBACKS[index as usize + 1],
                        0xfedc_ba98_0000_0000 | u64::from(index + 0x1234),
                    );
                }
            }
            CANCEL_BANK => {
                difftest::store32(c, PLAYER, ROOT_TWO);
                c.bus.write32(PLAYER + PLAYER_SONG, SONG_TWO);
                c.bus.write32(SONG_TWO + SONG_BANK, 0x8000_0007);
            }
            MANAGER_UNLOAD_BANK => {
                c.bus.write32(PLAYER + PLAYER_SONG, SONG_THREE);
            }
            MUSIC_RESUME => {
                let next = c.bus.read32(AFTER_RESUME);
                c.bus.write32(PLAYER + PLAYER_SONG, next);
                c.bus.write32(PLAYER + PLAYER_SEQUENCE, 0x8877);
            }
            SONG_DESTROY => {
                assert_eq!(c.bus.read32(PLAYER + PLAYER_SEQUENCE), 0);
                c.bus.write32(PLAYER + PLAYER_SONG, SONG_TWO);
                c.bus.write32(PLAYER + PLAYER_SEQUENCE, 0x99);
            }
            SONG_FADE_OUT => {
                c.bus.write32(PLAYER + PLAYER_SONG, 0);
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
                let (first, index) = record(c, $target, $arguments, $float);
                mutate(c, $target, first, index);
            }
        };
    }

    fake!(
        fake_bank,
        PREV_BANK,
        BANK_UNLOAD,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_pause_all,
        PREV_PAUSE_ALL,
        MONITOR_PAUSE_ALL,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_instance,
        PREV_INSTANCE,
        INSTANCE_RESUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_mode,
        PREV_MODE,
        SET_OUTPUT_MODE,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_stream_stop,
        PREV_STREAM_STOP,
        STREAM_STOP,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_lock,
        PREV_LOCK,
        SND_LOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        0,
        false
    );
    fake!(
        fake_handle,
        PREV_HANDLE,
        STREAM_HANDLE,
        ssx3_game_base::difftest::fakes::deleted_body,
        0,
        false
    );
    fake!(
        fake_pitch,
        PREV_PITCH,
        STREAM_SET_PITCH,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_unlock,
        PREV_UNLOCK,
        SND_UNLOCK,
        ssx3_game_base::difftest::fakes::deleted_body,
        0,
        false
    );
    fake!(
        fake_path,
        PREV_PATH,
        PATH_SET_PAUSED,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_timers,
        PREV_TIMERS,
        KILL_TIMERS_BY_CALLBACK,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_cancel,
        PREV_CANCEL,
        CANCEL_BANK,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_manager_unload,
        PREV_MANAGER_UNLOAD,
        MANAGER_UNLOAD_BANK,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_resume,
        PREV_RESUME,
        MUSIC_RESUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        false
    );
    fake!(
        fake_destroy,
        PREV_DESTROY,
        SONG_DESTROY,
        ssx3_game_base::difftest::fakes::deleted_body,
        2,
        false
    );
    fake!(
        fake_fade,
        PREV_FADE,
        SONG_FADE_OUT,
        ssx3_game_base::difftest::fakes::deleted_body,
        1,
        true
    );

    /// The virtual-base words at `at` typed, their blocks wrong.
    fn adopt_vbases(c: &mut Cpu, at: &[u32]) {
        for &a in at {
            difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, a);
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, object: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MUTATE, (seed / 3) & 1);
        c.bus.write32(EXPECTED, 0);
        c.bus.write32(OUTCOME, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write64(HANDLE_RESULT, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(AFTER_RESUME, SONG_THREE);
        c.g[A0][0] = wide(seed, object);
        for (i, reg) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = wide(seed + i as u32, 0x8172_6345 ^ seed ^ i as u32);
        }
        for i in 0..4 {
            c.f[12 + i] = 0x3f01_2345 ^ seed.rotate_left(i as u32 * 3);
        }
        c.bus.write32(AUDIO + AUDIO_PLAYER, ROOT_ONE);
        for (root, sound) in [
            (ROOT_ONE, SOUND_ONE),
            (ROOT_TWO, SOUND_TWO),
            (ROOT_THREE, SOUND_THREE),
        ] {
            c.bus.write32(root, sound);
            c.bus.write32(sound + SOUND_PAUSED, 0x9876_5432);
        }
        c.bus.write32(PLAYER, ROOT_ONE);
        c.bus.write32(PLAYER + PLAYER_SONG, SONG);
        c.bus.write32(PLAYER + PLAYER_SEQUENCE, 0x1234);
        for (song, bank) in [(SONG, 7), (SONG_TWO, 9), (SONG_THREE, 11)] {
            c.bus.write32(song + SONG_BANK, bank);
        }
        for (i, &callback) in TIMER_CALLBACKS.iter().enumerate() {
            c.bus.write64(callback, 0x1234_5678_8765_0000 | i as u64);
        }
        c.bus.write32(MANAGER + BANKS, BANK_ARRAY);
        c.bus.write32(MONITOR + MONITOR_INSTANCES, VOICES_ONE);
        c.bus.write32(MONITOR + MONITOR_PENDING, 0x9876);
        c.bus.write32(REFERENCE, OBJECT);
        c.bus.write32(OBJECT, SOUND_MANAGER_TABLE);
        crate::slot(c, SOUND_MANAGER_TABLE, SET_MODE_SLOT, SET_OUTPUT_MODE, 0);
        c.bus.write32(TABLE + SET_MODE_SLOT + 4, SET_OUTPUT_MODE);
        let owner_slot = (c.g[GP][0] as u32).wrapping_add(STREAM_OWNER_GP);
        c.bus.write32(owner_slot, STREAM_OWNER);
        c.bus.write32(STREAM_OWNER, STREAM_ARRAY);
        c.bus.write32(SONG + SPEECH_STREAM, 7);

        macro_rules! hook {
            ($shard:ident, $slot:ident, $fake:ident, $previous:ident) => {
                fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)),
                    $fake,
                );
            };
        }
        hook!(s07, OVERRIDE_0028B528, fake_bank, PREV_BANK);
        hook!(s08, OVERRIDE_002AD2A8, fake_pause_all, PREV_PAUSE_ALL);
        hook!(s08, OVERRIDE_002ACB30, fake_instance, PREV_INSTANCE);
        hook!(s08, OVERRIDE_002A8D90, fake_mode, PREV_MODE);
        hook!(s08, OVERRIDE_002AAE40, fake_stream_stop, PREV_STREAM_STOP);
        hook!(s13, OVERRIDE_003B58A0, fake_lock, PREV_LOCK);
        hook!(s08, OVERRIDE_002B2488, fake_handle, PREV_HANDLE);
        hook!(s13, OVERRIDE_003B7FB8, fake_pitch, PREV_PITCH);
        hook!(s13, OVERRIDE_003B58D8, fake_unlock, PREV_UNLOCK);
        hook!(s14, OVERRIDE_003D1038, fake_path, PREV_PATH);
        hook!(s08, OVERRIDE_002ADDE0, fake_timers, PREV_TIMERS);
        hook!(s07, OVERRIDE_0028A728, fake_cancel, PREV_CANCEL);
        hook!(
            s07,
            OVERRIDE_0028BCE8,
            fake_manager_unload,
            PREV_MANAGER_UNLOAD
        );
        hook!(s08, OVERRIDE_002B3A98, fake_resume, PREV_RESUME);
        hook!(s08, OVERRIDE_002B1F78, fake_destroy, PREV_DESTROY);
        hook!(s08, OVERRIDE_002B2418, fake_fade, PREV_FADE);
    }

    fn expect(c: &mut Cpu, total: u32) {
        let unwind = c.bus.read32(UNWIND_AT);
        c.bus.write32(EXPECTED, total.min(unwind.saturating_add(1)));
    }

    fn finish(c: &mut Cpu, return_address: u32) {
        assert_eq!(c.bus.read32(COUNT), c.bus.read32(EXPECTED));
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

    oracle!(new_unload, unload_bank_adapter);

    #[test]
    fn unload_bank_boundary() {
        // Signed/wrapping indices, noncanonical upper words, callback mutation
        // of the array root, and the sole unwind site.
        fakes::boundary(new_unload, 36, &|c, seed| {
            setup(c, seed, 0x0028_bce8, MANAGER);
            let bank = [0, 1, 7, u32::MAX, 0x8000_0001, 0x4000_0000][(seed % 6) as usize];
            c.g[A1][0] = wide(seed / 6, bank);
            if seed % 3 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            expect(c, 1);
        });
    }

    oracle!(new_pause_sfx, pause_sfx_adapter);

    #[test]
    fn pause_sfx_boundary() {
        // Already paused, first pause, an embedded self-root, callback
        // flag/root mutations, and unwind after committing the flags.
        fakes::boundary(new_pause_sfx, 48, &|c, seed| {
            setup(c, seed, 0x0029_ce28, AUDIO);
            let paused = seed % 4 == 0;
            let flag = if paused {
                if seed % 8 == 0 { 1 } else { 0x8000_0000 }
            } else {
                0
            };
            c.bus.write32(AUDIO + AUDIO_SFX_PAUSED, flag);
            if (seed / 4) % 2 != 0 {
                c.bus.write32(AUDIO + AUDIO_PLAYER, AUDIO + AUDIO_PLAYER);
            }
            if seed % 4 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            let active = c.bus.read32(AUDIO + AUDIO_SFX_PAUSED) == 0;
            expect(c, u32::from(active));
            // Seeds 8..15 of every 16: the virtual-base words typed, their blocks wrong.
            if (seed / 8) % 2 == 1 {
                adopt_vbases(c, &[AUDIO + AUDIO_PLAYER, ROOT_ONE, ROOT_TWO, ROOT_THREE]);
            }
        });
    }

    oracle!(new_resume_all, resume_all_adapter);

    #[test]
    fn resume_all_boundary() {
        // All 64 callbacks, live instance-array replacement on every call,
        // pending-count callback writes, and early/middle/final unwinds.
        fakes::boundary(new_resume_all, 24, &|c, seed| {
            setup(c, seed, 0x002a_d300, MONITOR);
            let unwind = [u32::MAX, 0, 31, 63][(seed % 4) as usize];
            c.bus.write32(UNWIND_AT, unwind);
            expect(c, INSTANCE_COUNT);
        });
    }

    fn new_distances(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        reset_distances_adapter(c);
        finish(c, return_address);
    }

    #[test]
    fn reset_distances_boundary() {
        // Both arrays, every distance, and a final distance store aliasing
        // the array-root word (without an invalid subsequent dereference).
        fakes::boundary_mapped(
            new_distances,
            12,
            &|c, seed| {
                setup(c, seed, 0x002a_d810, MONITOR);
                let voices = if seed % 2 == 0 {
                    VOICES_ONE
                } else {
                    VOICES_TWO
                };
                let monitor = if seed % 3 == 0 {
                    voices + 63 * INSTANCE_SIZE + INSTANCE_DISTANCE - MONITOR_INSTANCES
                } else {
                    MONITOR
                };
                c.g[A0][0] = wide(seed, monitor);
                c.bus.write32(monitor + MONITOR_INSTANCES, voices);
                // Instance 0 is live with a different distance: the reset must
                // reach the typed value, not only RAM.
                c.object::<ssx3_game_sound::sound_state::BankMonitorInstance>(voices)
                    .distance = 0x42f6_0000;
                for index in 0..INSTANCE_COUNT {
                    c.bus.write32(
                        voices + index * INSTANCE_SIZE + INSTANCE_DISTANCE,
                        0x3f80_0000 ^ index,
                    );
                }
                // In the alias case the root is itself the last distance.
                c.bus.write32(monitor + MONITOR_INSTANCES, voices);
                expect(c, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_mode(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        sound_manager_ref_adapter(c);
        if c.pc == return_address {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        finish(c, return_address);
    }

    #[test]
    fn sound_manager_ref_stop_all_boundary() {
        // The actual SetOutputMode slot, signed this deltas, genuine a1
        // output modes, full callee results, table/ref mutations, unwind.
        fakes::boundary(new_mode, 36, &|c, seed| {
            setup(c, seed, 0x002a_df80, REFERENCE);
            let delta = [0, 0x20, -0x20i16][(seed % 3) as usize];
            if delta != 0 {
                c.bus.write32(OBJECT, TABLE);
                c.bus.write16(TABLE + SET_MODE_SLOT, delta as u16);
            }
            c.g[A1][0] = wide(seed / 3, [0, 1, 2, u32::MAX][((seed / 3) % 4) as usize]);
            if seed % 4 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            expect(c, 1);
        });
    }

    oracle!(new_stop_stream, stop_stream_adapter);

    #[test]
    fn stop_stream_boundary() {
        // Stream ids including negative words, both singleton links, upper
        // input words, callback replacement of the links/id, and unwind.
        fakes::boundary(new_stop_stream, 24, &|c, seed| {
            setup(c, seed, 0x002b_0320, SONG);
            c.bus.write32(
                SONG + SPEECH_STREAM,
                [0, 1, u32::MAX, 0x8000_0000][(seed % 4) as usize],
            );
            if seed % 3 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            expect(c, 1);
            // The second twelve seeds: the speech system's virtual-base word typed.
            if seed >= 12 {
                adopt_vbases(c, &[STREAM_OWNER]);
            }
        });
    }

    fn setup_song(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry, SONG);
        let stream = [
            u64::MAX,
            0,
            0x1000,
            0x8000_0000_0000_0001,
            0x0000_0000_8000_0000,
            0x1234_5678_8000_0000,
        ][(seed % 6) as usize];
        c.bus.write64(HANDLE_RESULT, stream);
        let total = if (stream as i64) < 0 { 4 } else { 5 };
        let unwind = (seed / 6) % 6;
        if unwind < 5 {
            c.bus.write32(UNWIND_AT, unwind);
        }
        expect(c, total);
    }

    oracle!(new_pause_song, pause_song_adapter);

    #[test]
    fn pause_song_boundary() {
        // Negative/positive full-width stream handles, zero pitch, lock and
        // unlock ordering, PATH notification, every unwind site.
        fakes::boundary(new_pause_song, 36, &|c, seed| {
            setup_song(c, seed, 0x002b_2018);
        });
    }

    oracle!(new_resume_song, resume_song_adapter);

    #[test]
    fn resume_song_boundary() {
        // Independent resume entry: the same signed-wide branch and unwind
        // coverage, restored pitch 0x1000, and cleared PATH pause flag.
        fakes::boundary(new_resume_song, 36, &|c, seed| {
            setup_song(c, seed, 0x002b_2070);
        });
    }

    oracle!(new_stop_song, stop_song_adapter);

    #[test]
    fn stop_song_boundary() {
        // Null/present bank and post-resume song independently; callbacks
        // replace roots, future 64-bit callback keys, banks, song/sequence;
        // all seven possible call sites unwind.
        fakes::boundary(new_stop_song, 128, &|c, seed| {
            setup(c, seed, 0x002b_3ac0, PLAYER);
            let has_song = seed & 1 != 0;
            let after_resume = seed & 2 != 0;
            let mutate = seed & 4 != 0;
            c.bus.write32(MUTATE, u32::from(mutate));
            c.bus
                .write32(PLAYER + PLAYER_SONG, if has_song { SONG } else { 0 });
            c.bus
                .write32(AFTER_RESUME, if after_resume { SONG_THREE } else { 0 });
            let unwind = (seed / 8) % 8;
            if unwind < 7 {
                c.bus.write32(UNWIND_AT, unwind);
            }
            let destroy = if mutate { after_resume } else { has_song };
            expect(c, 4 + 2 * u32::from(has_song) + u32::from(destroy));
            // The second 64 seeds: the virtual-base words typed, their blocks wrong.
            if seed >= 64 {
                adopt_vbases(c, &[PLAYER, ROOT_ONE, ROOT_TWO, ROOT_THREE]);
            }
        });
    }

    oracle!(new_fade, fade_out_adapter);

    #[test]
    fn fade_out_boundary() {
        // Missing sequence, missing song, real durations including signed
        // zero/infinity, callback mutation, and the sole unwind.
        fakes::boundary(new_fade, 48, &|c, seed| {
            setup(c, seed, 0x002b_3d48, PLAYER);
            let active = seed % 3 == 2;
            c.bus
                .write32(PLAYER + PLAYER_SEQUENCE, u32::from(seed % 3 != 0));
            c.bus
                .write32(PLAYER + PLAYER_SONG, if active { SONG } else { 0 });
            c.f[12] =
                [0, 0x8000_0000, 0x3eaa_aaab, 0x3f80_0000, 0x7f80_0000][((seed / 3) % 5) as usize];
            if seed % 4 == 1 {
                c.bus.write32(UNWIND_AT, 0);
            }
            expect(c, u32::from(active));
        });
    }
}
