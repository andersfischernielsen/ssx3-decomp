//! What the audio system reads from the configuration files: the sound banks of the front end and
//! of a race (`BANKS.INF`), the volume mixes (`MIX.INF`) and the playlists (`PLAYLIST.INF`).
//!
//! The parser and the texts it gives are Rust values. The path of a sound bank and the name of a
//! song are lent to the function that takes them (`scratch::lend`). A text that is too long for
//! the game's buffer is cut to it. When a key has no value, the game uses the one before it, and
//! so does this; before the first one it uses what its stack happens to hold, and here nothing is
//! stored or called.
//!
//! The audio system stays in guest memory, and calls to other game functions go by address. The
//! functions keep the game's event checks at loop heads.
//! Floats: only the time of a mix, from milliseconds, with [`FpuF32`].

use crate::abi::{arg, arg64};
use crate::call::Unwound;
use crate::crowd_config::crowd_audio_load;
use crate::guest_call::{call_words, gp_word, loop_head, put_bytes, return_to, text_at};
use crate::ini_parser::{IniParser, cut};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{AudioMix, SsxAudio, read_audio, with_audio};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const SET_MODE: u32 = 0x0028_5be0;
const SET_FADE_MODE: u32 = 0x0028_7f00;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const SETUP_CHANNEL_GAINS: u32 = 0x0028_8d18;
const RESUME_GAME_AUDIO: u32 = 0x0028_9bb8;
const LOAD_QUEUE_ALLOC_ASYNC_BUFFER: u32 = 0x0028_a1e8;
const BANK_MAN_LOAD_BANK: u32 = 0x0028_bc58;
const BANK_MAN_SET_BANK_MEMORY: u32 = 0x0028_bda8;
const LOAD_GRUNT_BANK: u32 = 0x0029_f3f8;
const MUSIC_PLAYER_CLEAR_PLAYLIST: u32 = 0x002b_3eb0;
const MUSIC_PLAYER_ENABLE_SONG_BY_NAME: u32 = 0x002b_3ee8;
const MUSIC_PLAYER_EMPTY_PLAYLIST_HOOK: u32 = 0x002b_4060;
const MUSIC_PLAYER_SET_SONG_TAG: u32 = 0x002b_49c0;
const EA_FILE_PATH_EXISTS: u32 = 0x0031_7f38;

// --- Guest data. -------------------------------------------------------------------------------

/// The game's pointers to the paths of the files, from `gp`.
const GP_BANKS_PATH: u32 = 0x464;
const GP_CROWD_PATH: u32 = 0x468;
const GP_MIX_PATH: u32 = 0x470;
const GP_PLAYLIST_PATH: u32 = 0x46c;
/// The factor from milliseconds to the time of a mix (float), below `gp`.
const GP_TIME_SCALE: u32 = 0x461c;
/// The kind of the current race (signed byte), and the one with two crowds.
const RACE_KIND: u32 = 0x0053_5c11;
const RACE_KIND_TWO_CROWDS: u64 = 2;
/// The name of the front end's music, "charsel".
const FRONT_END_MUSIC: u32 = 0x004a_3598;

// --- `SSXAudioSystem` fields. ------------------------------------------------------------------

/// The music player, whose first word is `cMusicSys::_vb$10cStreamSys` (the stream system,
/// whose own first word is `cStreamSys::_vb$12cBankManager`, the bank manager), and its vptr.
const MUSIC: u32 = SsxAudio::MUSIC_SYS_VBASE;
const MUSIC_METHODS: u32 = SsxAudio::MUSIC_SYS_VPTR;
/// The entry in these methods that plays the front end's music.
const METHOD_PLAY: u32 = 0x10;
/// The name of the bank to swap in and where to find it (guest text buffers).
const SWAP_BANK_NAME: u32 = 0x5838;
const SWAP_BANK_BASE: u32 = 0x587c;
#[cfg(test)]
const RADIO_MODE: u32 = 0x608c;
/// Up to `PLAYLISTS` names of `PLAYLIST_NAME_SIZE` bytes (guest text buffers).
const PLAYLIST_NAMES: u32 = 0x60a4;
#[cfg(test)]
const PLAYLIST_COUNT: u32 = 0x6234;
/// How many mixes there are, and the mixes.
#[cfg(test)]
const MIX_COUNT: u32 = 0x6478;
#[cfg(test)]
const MIXES: u32 = 0x647c;

const PLAYLISTS: u32 = 20;
const PLAYLIST_NAME_SIZE: usize = 20;

const MIX_LIMIT: u32 = 25;
/// The volumes of a mix, a word for each key, and the time that follows them.
const MIX_VOLUMES: [&str; 9] = [
    "MUSIC",
    "DJ",
    "PA",
    "CHARACTER",
    "BOARD",
    "COLLISION",
    "AMBIENT",
    "ARCADESFX",
    "ARCADESPEECH",
];
const MIX_TIME: u32 = 4 * MIX_VOLUMES.len() as u32;
const FULL_VOLUME: u64 = 100;

/// The sizes of the game's buffers for the directory of the banks, the file of one, and a song.
const BASE_PATH_SIZE: usize = 0x80;
const BANK_FILE_SIZE: usize = 0x60;
const SONG_NAME_SIZE: usize = 0x40;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// The word at byte `offset` of a mix: the nine volumes, then the time.
fn set_mix_word(mix: &mut AudioMix, offset: u32, bits: u32) {
    let word = bits as i32;
    match offset / 4 {
        0 => mix.music_level = word,
        1 => mix.dj_level = word,
        2 => mix.pa_level = word,
        3 => mix.character_level = word,
        4 => mix.board_level = word,
        5 => mix.collision_level = word,
        6 => mix.ambient_level = word,
        7 => mix.arcade_sfx_level = word,
        8 => mix.arcade_speech_level = word,
        9 => mix.time = f32::from_bits(bits),
        _ => unreachable!("no mix word at {offset:#x}"),
    }
}

/// The audio system's bank manager, through both virtual-base words (a whole register, as the
/// game loads it).
fn bank_manager(c: &mut Cpu, audio: u32) -> u64 {
    let streams = vbase(c, audio.wrapping_add(MUSIC));
    sx(vbase(c, streams))
}

/// Load the bank `file` of the directory `base` into `slot`. Its path, cut to the game's buffer
/// of `size` bytes, is lent to the loader.
fn load_bank(c: &mut Cpu, audio: u32, slot: u64, [base, file]: [&[u8]; 2], size: usize) -> R<()> {
    let path = [b"data/", base, file].concat();
    lend(c, size as u32, |c, at| {
        put_bytes(c, at, cut(&path, size));
        let manager = bank_manager(c, audio);
        call_words(c, BANK_MAN_LOAD_BANK, &[manager, slot, sx(at), 0])
    })?;
    Ok(())
}

/// `void SSXAudioSystem_LoadFrontEndAudio(SSXAudioSystem*)` (0x285fb0): load the sound bank of the
/// front end, start its music, and go back to the radio mode that was chosen.
fn load_front_end_audio(c: &mut Cpu, audio: u64) -> R<()> {
    const BANK_PATH_SIZE: usize = 0x40;
    const GLOBAL_HEAD: u32 = 0x0028_6028;
    const FRONT_END_HEAD: u32 = 0x0028_6088;
    const MUSIC_BANK: u64 = 12;
    const SONG_TAG: u64 = 301;
    const FADE_MODE: u64 = 3;
    const GAIN_SET: u64 = 10;
    const MUSIC_CHANNEL: u64 = 1;
    let at = audio as u32;
    let music = sx(at.wrapping_add(MUSIC));
    call_words(c, SETUP_CHANNEL_GAINS, &[audio, 0])?;
    call_words(c, SET_MODE, &[audio, 1])?;
    let path = gp_word(c, GP_BANKS_PATH);
    let mut file = IniParser::open(c, path)?;
    let mut base = None;
    if file.find_section(c, b"GLOBAL") {
        while !file.at_section_end(c) {
            loop_head(c, GLOBAL_HEAD);
            file.read_token(c);
            base = file.text(c, "BASEPATH", BASE_PATH_SIZE).or(base);
        }
    }
    file.rewind(c);
    if file.find_section(c, b"FE") {
        let mut bank = None;
        while !file.at_section_end(c) {
            loop_head(c, FRONT_END_HEAD);
            file.read_token(c);
            base = file.text(c, "BASEPATH", BASE_PATH_SIZE).or(base);
            if file.token_is("MAIN") {
                bank = file.text(c, "MAIN", BANK_FILE_SIZE).or(bank);
                if let (Some(base), Some(bank)) = (&base, &bank) {
                    load_bank(c, at, 0, [base, bank], BANK_PATH_SIZE)?;
                }
            }
        }
    }

    c.f[12] = 0.5f32.to_bits();
    c.f[13] = 1.0f32.to_bits();
    call_words(c, SET_FADE_MODE, &[audio, FADE_MODE])?;
    // The method's offset is from before the call for the gain, its function from after it.
    let methods = rd32(c, at.wrapping_add(MUSIC_METHODS));
    let method = methods.wrapping_add(METHOD_PLAY);
    let player = sx((music as u32).wrapping_add(c.lh(method) as u32));
    let gain = call_words(c, GET_CHANNEL_GAIN_PTR, &[audio, MUSIC_CHANNEL, 0])?;
    let play = rd32(c, method.wrapping_add(4));
    let song = [player, FRONT_END_MUSIC.into(), MUSIC_BANK, gain, 1];
    call_words(c, play, &song)?;
    call_words(c, MUSIC_PLAYER_SET_SONG_TAG, &[music, SONG_TAG])?;
    let mode = read_audio(c, at, |a| a.radio_mode_id);
    with_audio(c, at, |a| {
        a.front_end_music_mode = GAIN_SET as i32;
        a.front_end_radio_mode_id = mode;
    });
    // What the game has in `v0`: the call may leave it.
    c.g[V0][0] = GAIN_SET;
    let left = call_words(c, RESUME_GAME_AUDIO, &[audio])?;
    file.close(c, left)
}

/// `void SSXAudioSystem_LoadWorldAudio(SSXAudioSystem*)` (0x2862a8): load the sound banks of a
/// race, set the memory of the two that come and go, and load the crowd and the grunts.
fn load_world_audio(c: &mut Cpu, audio: u64) -> R<()> {
    const BANK_PATH_SIZE: usize = 0x70;
    const GLOBAL_HEAD: u32 = 0x0028_6360;
    const SECTION_HEAD: u32 = 0x0028_63c0;
    const KEY_HEAD: u32 = 0x0028_63f0;
    const SECTION: &[u8] = b"WORLD";
    /// The bank slot for each key.
    const SLOTS: [(&str, u64); 9] = [
        ("MAIN", 0),
        ("BOARD", 1),
        ("SPUBOARD", 16),
        ("CROWD", 5),
        ("AUX", 6),
        ("TRICKY", 7),
        ("MOUNTAIN", 2),
        ("TRANSPORT", 4),
        ("LAND", 10),
    ];
    /// The slots of the banks that change on the way down, and their sizes.
    const RESERVED: [(u64, u64); 2] = [(3, 0x1_9000), (12, 0x6_a400)];
    const CROWD_VOICES: u32 = 5;
    let at = audio as u32;
    call_words(c, SETUP_CHANNEL_GAINS, &[audio, 1])?;
    let queue = bank_manager(c, at);
    call_words(c, LOAD_QUEUE_ALLOC_ASYNC_BUFFER, &[queue, 0, 0])?;
    with_audio(c, at, |a| a.next_used_bank = 0);
    c.sb(at.wrapping_add(SWAP_BANK_NAME), 0);

    let path = gp_word(c, GP_BANKS_PATH);
    let mut file = IniParser::open(c, path)?;
    let mut global_base = None;
    if file.find_section(c, b"GLOBAL") {
        while !file.at_section_end(c) {
            loop_head(c, GLOBAL_HEAD);
            file.read_token(c);
            global_base = file.text(c, "BASEPATH", BASE_PATH_SIZE).or(global_base);
        }
    }
    file.rewind(c);
    let (mut base, mut bank) = (None, None);
    while file.next_section(c) {
        loop_head(c, SECTION_HEAD);
        if file.token() != SECTION {
            continue;
        }
        if let Some(global_base) = &global_base {
            put_bytes(c, at.wrapping_add(SWAP_BANK_BASE), global_base);
            base = Some(global_base.clone());
        }
        while !file.at_section_end(c) {
            loop_head(c, KEY_HEAD);
            file.read_token(c);
            base = file.text(c, "BASEPATH", BASE_PATH_SIZE).or(base);
            let Some((key, slot)) = SLOTS.into_iter().find(|(key, _)| file.token_is(key)) else {
                continue;
            };
            bank = file.text(c, key, BANK_FILE_SIZE).or(bank);
            if let (Some(base), Some(bank)) = (&base, &bank) {
                load_bank(c, at, slot, [base, bank], BANK_PATH_SIZE)?;
            }
        }
    }

    for (slot, size) in RESERVED {
        let manager = bank_manager(c, at);
        let bank = [manager, slot, size, 0, 0];
        call_words(c, BANK_MAN_SET_BANK_MEMORY, &bank)?;
    }
    let library = call_words(c, BE_LIBRARY_GET_INSTANCE, &[])?;
    call_words(c, BE_LIBRARY_GET_INTERFACE, &[library, 0])?;
    let two_crowds = c.lb(RACE_KIND) == RACE_KIND_TWO_CROWDS;
    let crowds = if two_crowds { 2 } else { 1 };
    let path = gp_word(c, GP_CROWD_PATH);
    crowd_audio_load(c, audio, path, SECTION, crowds, CROWD_VOICES)?;
    call_words(c, LOAD_GRUNT_BANK, &[audio, 0])?;
    with_audio(c, at, |a| a.race_music_on = 1);
    file.close(c, 1)
}

/// `void SSXAudioSystem_LoadVolumeConfig(SSXAudioSystem*)` (0x287fc8): read the volume mixes, one
/// from each section. A volume without a key is 100, a time 0.
fn load_volume_config(c: &mut Cpu, audio: u32) -> R<()> {
    const DEFAULTS_HEAD: u32 = 0x0028_8060;
    const SECTION_HEAD: u32 = 0x0028_82f8;
    const KEY_HEAD: u32 = 0x0028_80a0;
    let mix_count = |c: &mut Cpu| read_audio(c, audio, |a| a.num_audio_mixes);
    let path = gp_word(c, GP_MIX_PATH);
    with_audio(c, audio, |a| a.num_audio_mixes = 0);
    let mut file = IniParser::open(c, path)?;
    for index in 0..MIX_LIMIT {
        if index != 0 {
            loop_head(c, DEFAULTS_HEAD);
        }
        with_audio(c, audio, |a| {
            for offset in (0..MIX_TIME).step_by(4) {
                set_mix_word(
                    &mut a.audio_mixes[index as usize],
                    offset,
                    FULL_VOLUME as u32,
                );
            }
            set_mix_word(&mut a.audio_mixes[index as usize], MIX_TIME, 0);
        });
    }

    let mut value = None;
    while mix_count(c) < MIX_LIMIT as i32 && file.next_section(c) {
        loop_head(c, SECTION_HEAD);
        while !file.at_section_end(c) {
            loop_head(c, KEY_HEAD);
            file.read_token(c);
            let volumes = (0..).step_by(4).zip(MIX_VOLUMES);
            let mut keys = volumes.chain([(MIX_TIME, "TIME")]);
            let Some((offset, key)) = keys.find(|(_, key)| file.token_is(key)) else {
                continue;
            };
            value = file.int(c, key)?.or(value);
            let Some(value) = value else { continue };
            let stored = if offset == MIX_TIME {
                let scale = gp_word(c, GP_TIME_SCALE.wrapping_neg());
                (FpuF32::from_i32(value as i32) * FpuF32(scale as u32)).0
            } else {
                value
            };
            with_audio(c, audio, |a| {
                let mix = &mut a.audio_mixes[a.num_audio_mixes as usize];
                set_mix_word(mix, offset, stored);
            });
        }
        with_audio(c, audio, |a| {
            a.num_audio_mixes = a.num_audio_mixes.wrapping_add(1)
        });
    }
    file.close(c, 0)
}

/// `void SSXAudioSystem_ReadPlaylistNames(SSXAudioSystem*)` (0x289470): read the names of the
/// playlists, if their file is there.
fn read_playlist_names(c: &mut Cpu, audio: u32) -> R<()> {
    const NAME_HEAD: u32 = 0x0028_94b0;
    let count = |c: &mut Cpu| read_audio(c, audio, |a| a.num_play_lists);
    let path = gp_word(c, GP_PLAYLIST_PATH);
    let exists = call_words(c, EA_FILE_PATH_EXISTS, &[path])? != 0;
    if !exists {
        with_audio(c, audio, |a| a.num_play_lists = 0);
        return Ok(());
    }
    let path = gp_word(c, GP_PLAYLIST_PATH);
    let mut file = IniParser::open(c, path)?;
    with_audio(c, audio, |a| a.num_play_lists = 0);
    while count(c) < PLAYLISTS as i32 && file.next_section(c) {
        // The game picks the place before its event check, and counts after it.
        let name = playlist_name(audio, count(c) as u32);
        loop_head(c, NAME_HEAD);
        put_bytes(c, name, cut(file.token(), PLAYLIST_NAME_SIZE));
        with_audio(c, audio, |a| {
            a.num_play_lists = a.num_play_lists.wrapping_add(1)
        });
    }
    file.close(c, 0)
}

/// Where the audio system has the name of playlist `index`.
fn playlist_name(audio: u32, index: u32) -> u32 {
    let names = audio.wrapping_add(PLAYLIST_NAMES);
    names.wrapping_add(index.wrapping_mul(PLAYLIST_NAME_SIZE as u32))
}

/// `void SSXAudioSystem_LoadPlaylist(SSXAudioSystem*, const char* name)` (0x289520): make the
/// songs of the playlist `name` the ones that the music player picks from.
fn load_playlist(c: &mut Cpu, audio: u32, name: u32) -> R<()> {
    const SONG_HEAD: u32 = 0x0028_9588;
    const SEARCH_HEAD: u32 = 0x0028_95e8;
    let music = sx(audio.wrapping_add(MUSIC));
    call_words(c, MUSIC_PLAYER_CLEAR_PLAYLIST, &[music])?;
    let path = gp_word(c, GP_PLAYLIST_PATH);
    let mut file = IniParser::open(c, path)?;
    let name = text_at(c, name, usize::MAX);
    if file.find_section_prefix(c, &name) {
        file.skip_section_headers(c);
        let mut song = None;
        while !file.at_section_end(c) {
            loop_head(c, SONG_HEAD);
            file.read_token(c);
            if !file.token_is("SONG") {
                continue;
            }
            song = file.text(c, "SONG", SONG_NAME_SIZE).or(song);
            if let Some(song) = &song {
                lend(c, SONG_NAME_SIZE as u32, |c, at| {
                    put_bytes(c, at, song);
                    call_words(c, MUSIC_PLAYER_ENABLE_SONG_BY_NAME, &[music, sx(at)])
                })?;
            }
        }
    }

    with_audio(c, audio, |a| a.play_list_index = PLAYLISTS as i32);
    for index in 0..PLAYLISTS {
        if text_at(c, playlist_name(audio, index), name.len() + 1) == name {
            with_audio(c, audio, |a| a.play_list_index = index as i32);
            break;
        }
        loop_head(c, SEARCH_HEAD);
    }
    c.g[V0][0] = 0;
    call_words(c, MUSIC_PLAYER_EMPTY_PLAYLIST_HOOK, &[music])?;
    let songs = with_audio(c, audio, |a| {
        let songs = a.music_active_map;
        a.music_default_active_map = songs;
        songs
    });
    file.close(c, songs)
}

// --- Register adapters. ------------------------------------------------------------------------

fn finish(c: &mut Cpu, ra: u64, result: R<()>) {
    if result.is_ok() {
        return_to(c, ra);
    }
}

fn a_load_front_end_audio(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = load_front_end_audio(c, arg64(c, 0));
    finish(c, ra, result);
}

fn a_load_world_audio(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = load_world_audio(c, arg64(c, 0));
    finish(c, ra, result);
}

fn a_load_volume_config(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = load_volume_config(c, arg(c, 0));
    finish(c, ra, result);
}

fn a_read_playlist_names(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = read_playlist_names(c, arg(c, 0));
    finish(c, ra, result);
}

fn a_load_playlist(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let result = load_playlist(c, arg(c, 0), arg(c, 1));
    finish(c, ra, result);
}

/// The functions of this file that the game can call by address.
/// SSXAudioSystem_LoadWorldAudio called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_world_audio(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002862a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_world_audio)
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
        let result = load_world_audio(c, ssx3_ee_rt::cpu::sx(x0));
        finish(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_LoadPlaylist called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_playlist(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289520;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_playlist)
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
        let result = load_playlist(c, x0, x1);
        finish(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_LoadFrontEndAudio called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_load_front_end_audio(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00285fb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_load_front_end_audio)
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
        let result = load_front_end_audio(c, ssx3_ee_rt::cpu::sx(x0));
        finish(c, ra, result);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_5fb0,
        a_load_front_end_audio,
        "SSXAudioSystem_LoadFrontEndAudio",
    ),
    (
        0x0028_62a8,
        a_load_world_audio,
        "SSXAudioSystem_LoadWorldAudio",
    ),
    (
        0x0028_7fc8,
        a_load_volume_config,
        "SSXAudioSystem_LoadVolumeConfig",
    ),
    (
        0x0028_9470,
        a_read_playlist_names,
        "SSXAudioSystem_ReadPlaylistNames",
    ),
    (0x0028_9520, a_load_playlist, "SSXAudioSystem_LoadPlaylist"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_fakes::record_text;
    use crate::config_fakes::{
        self, ATOF, FREE, LOAD, NEW, NUMBERS, PARSER, PATH_SIZE, STRTOL, Text, buffer, disc_file,
    };
    use crate::difftest::{GAME_GP, Rng, fill};
    use crate::driver_fakes::{
        BASE, Row, Script, VIRTUAL_A, VIRTUAL_B, check_folded, method, pick, pointer, run_alone,
        saw,
    };

    /// The audio system, and one bank manager and another that a call may put in its place.
    const AUDIO: u32 = BASE + 0x1000;
    const PLAYERS: [u32; 2] = [BASE + 0x7a00, BASE + 0x7a10];
    const METHODS: [u32; 2] = [BASE + 0x7a20, BASE + 0x7a60];
    const NAME: u32 = BASE + 0x7b00;
    /// Buffers for two files, and the crowds.
    const TEXTS: [u32; 2] = [BASE + 0x8000, BASE + 0xb000];
    const CROWDS: u32 = BASE + 0xe000;
    const PLAY: u32 = VIRTUAL_A;

    const CROWD_ADD: u32 = 0x002a_4c28;
    const CROWD_FREE_LIST: u32 = 0x002a_4cf8;
    const CROWD_INIT: u32 = 0x002a_4d68;

    /// An audio system that loads `texts`, and calls and events that change what it points to.
    fn audio(c: &mut Cpu, r: &mut Rng, s: &mut Script, texts: Vec<Vec<u8>>) {
        audio_vbases_kept(c, r, s, texts);
    }

    /// [`audio`]; whether the calls and events leave the two virtual-base words alone (the music
    /// system's and the stream system's behind it), which the fixture may then adopt.
    fn audio_vbases_kept(c: &mut Cpu, r: &mut Rng, s: &mut Script, texts: Vec<Vec<u8>>) -> bool {
        config_fakes::game_data(c);
        fill(c, r, BASE + 0x1000, 0xf000 / 4);
        c.bus.write32(AUDIO + MUSIC, PLAYERS[0]);
        c.bus.write32(AUDIO + MUSIC_METHODS, METHODS[0]);
        for methods in METHODS {
            method(c, r, methods + METHOD_PLAY, PLAY);
        }
        s.virtual_lanes(PLAY, 5);
        config_fakes::files(s, texts);
        for (target, path) in [
            (BANK_MAN_LOAD_BANK, A2),
            (MUSIC_PLAYER_ENABLE_SONG_BY_NAME, A1),
            (CROWD_ADD, A1),
        ] {
            s.effect(target, move |c, _| record_text(c, c.g[path][0] as u32));
        }
        let mut change = || {
            let random = r.next_u32();
            pick(
                r,
                &[
                    (AUDIO + MUSIC, PLAYERS[1]),
                    (PLAYERS[0], random),
                    (AUDIO + MUSIC_METHODS, METHODS[1]),
                    (METHODS[0] + METHOD_PLAY, random),
                    (AUDIO + RADIO_MODE, random),
                ],
            )
        };
        let ((at, value), (event_at, event_value)) = (change(), change());
        s.store_at(r.next_u32() % 16, at, value);
        let event = r.next_u32() % 64;
        s.on_event(move |c, n| {
            if n == event {
                c.bus.write32(event_at, event_value);
            }
        });
        c.g[A0][0] = pointer(r, AUDIO);
        !VBASES.contains(&at) && !VBASES.contains(&event_at)
    }

    /// The two virtual-base words the bank manager is found through.
    const VBASES: [u32; 2] = [AUDIO + MUSIC, PLAYERS[0]];

    /// About half of the boundary runs (a hash of the seed), when no call or event replaces them,
    /// after every raw write: the two virtual-base words are live typed words with wrong bytes
    /// behind them (the game never changes them after its constructors).
    fn maybe_adopt_vbases(c: &mut Cpu, seed: u32, kept: bool) {
        if kept && seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in VBASES {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
    }

    /// Keys of a section: known ones with a path, and others.
    fn keys(t: &mut Text, names: &[&str], longest: usize) {
        for _ in 0..t.r.next_u32() % 7 {
            let length = pick(t.r, &[0, 1, 9, longest]);
            let name = pick(t.r, names);
            t.quoted(name, length);
            match t.r.next_u32() % 6 {
                0 => t.quoted("OTHER", 3),
                1 => t.number("MAINLY", "12"),
                // Without a value: the one before it counts.
                2 => t.broken(name),
                _ => {}
            }
        }
    }

    /// `BANKS.INF`, whose paths are up to `longest` characters without "data/". The section `name`
    /// has the keys `names`, and may be there twice.
    fn banks(r: &mut Rng, name: &str, names: &[&str], longest: usize) -> Vec<u8> {
        const BASE_LONGEST: usize = 28;
        let mut t = Text::new(r);
        let shape = t.r.next_u32() % 8;
        if shape != 0 {
            t.quoted("BASEPATH", 2);
            t.section("OTHER");
            t.quoted("MAIN", 4);
        }
        // The global section after the others too: the game starts again for them.
        let global_last = shape % 2 == 1;
        for global in [!global_last, global_last] {
            if global {
                t.section("GLOBAL");
                t.quoted("BASEPATH", BASE_LONGEST);
                keys(&mut t, &["BASEPATH"], BASE_LONGEST);
                continue;
            }
            for _ in 0..1 + shape / 7 {
                t.section(name);
                keys(&mut t, names, longest - BASE_LONGEST);
                if t.r.next_u32() % 3 == 0 {
                    t.quoted("BASEPATH", 9);
                }
                keys(&mut t, names, longest - BASE_LONGEST);
            }
            t.section(&name.to_ascii_lowercase());
            keys(&mut t, names, 5);
        }
        t.text
    }

    fn front_end_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let text = match seed % 16 {
            0 => vec![],
            1 => Text::new(r).text,
            _ => banks(r, "FE", &["MAIN"], 0x40 - 6),
        };
        saw((!text.is_empty()).into());
        let kept = audio_vbases_kept(c, r, s, vec![text]);
        let text = buffer(r, TEXTS[0]);
        s.always(NEW, text);
        maybe_adopt_vbases(c, seed, kept);
    }

    const LOAD_FRONT_END: Row = Row {
        entry: 0x0028_5fb0,
        table: TYPED,
        seeds: 400,
        unwind_seeds: 60,
        fixture: front_end_fixture,
        exits: &[
            (
                &[
                    SETUP_CHANNEL_GAINS,
                    SET_MODE,
                    PATH_SIZE,
                    SET_FADE_MODE,
                    GET_CHANNEL_GAIN_PTR,
                    PLAY,
                    MUSIC_PLAYER_SET_SONG_TAG,
                    RESUME_GAME_AUDIO,
                ],
                Some(0),
            ),
            (
                &[
                    SETUP_CHANNEL_GAINS,
                    SET_MODE,
                    PATH_SIZE,
                    NEW,
                    LOAD,
                    BANK_MAN_LOAD_BANK,
                    SET_FADE_MODE,
                    GET_CHANNEL_GAIN_PTR,
                    PLAY,
                    MUSIC_PLAYER_SET_SONG_TAG,
                    RESUME_GAME_AUDIO,
                    FREE,
                ],
                Some(0),
            ),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn load_front_end_audio_boundary() {
        check_folded(LOAD_FRONT_END, PARSER, &[0, 1]);
    }

    #[test]
    fn looks_up_the_play_method_around_the_call_for_the_gain() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            const WITHOUT_A_FILE: u32 = 0;
            front_end_fixture(c, r, s, WITHOUT_A_FILE);
            s.virtual_lanes(VIRTUAL_B, 5);
            s.effect(GET_CHANNEL_GAIN_PTR, |c, _| {
                for methods in METHODS {
                    c.bus.write16(methods + METHOD_PLAY, 0x44);
                    c.bus.write32(methods + METHOD_PLAY + 4, VIRTUAL_B);
                }
            });
        }
        let row = Row {
            fixture,
            seeds: 8,
            unwind_seeds: 2,
            exits: &[(
                &[
                    SETUP_CHANNEL_GAINS,
                    SET_MODE,
                    PATH_SIZE,
                    SET_FADE_MODE,
                    GET_CHANNEL_GAIN_PTR,
                    VIRTUAL_B,
                    MUSIC_PLAYER_SET_SONG_TAG,
                    RESUME_GAME_AUDIO,
                ],
                Some(0),
            )],
            ..LOAD_FRONT_END
        };
        check_folded(row, PARSER, &[0]);
    }

    /// Random answers of the calls before the crowd's, and its files.
    fn world(c: &mut Cpu, r: &mut Rng, s: &mut Script, texts: Vec<Vec<u8>>) {
        world_vbases_kept(c, r, s, texts);
    }

    /// [`world`]; whether the virtual-base words are left alone ([`audio_vbases_kept`]).
    fn world_vbases_kept(c: &mut Cpu, r: &mut Rng, s: &mut Script, texts: Vec<Vec<u8>>) -> bool {
        let crowds = sx(CROWDS);
        let mut news: Vec<u64> = Vec::new();
        if !texts[0].is_empty() {
            news.push(buffer(r, TEXTS[0]));
        }
        news.push(crowds);
        news.push(buffer(r, TEXTS[1]));
        let kept = audio_vbases_kept(c, r, s, texts);
        s.answers(NEW, &news);
        let kind = pick(r, &[0, 1, 2, 2, 3, 0x82, 0xff]);
        c.bus.write8(RACE_KIND, kind);
        saw((kind == 2).into());
        kept
    }

    fn world_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const KEYS: [&str; 9] = [
            "MAIN",
            "BOARD",
            "SPUBOARD",
            "CROWD",
            "AUX",
            "TRICKY",
            "MOUNTAIN",
            "TRANSPORT",
            "LAND",
        ];
        let text = match seed % 16 {
            0 => vec![],
            1 => Text::new(r).text,
            _ => banks(r, "WORLD", &KEYS, 0x70 - 6),
        };
        let mut t = Text::new(r);
        t.section("WORLD");
        t.quoted("FALL2", 6);
        let crowd = t.text;
        let kept = world_vbases_kept(c, r, s, vec![text, crowd]);
        maybe_adopt_vbases(c, seed, kept);
    }

    const LOAD_WORLD: Row = Row {
        entry: 0x0028_62a8,
        table: TYPED,
        seeds: 800,
        unwind_seeds: 60,
        fixture: world_fixture,
        exits: &[
            // Without the file of the banks, and with an empty one.
            (
                &[
                    SETUP_CHANNEL_GAINS,
                    LOAD_QUEUE_ALLOC_ASYNC_BUFFER,
                    PATH_SIZE,
                    BANK_MAN_SET_BANK_MEMORY,
                    BANK_MAN_SET_BANK_MEMORY,
                    BE_LIBRARY_GET_INSTANCE,
                    BE_LIBRARY_GET_INTERFACE,
                    NEW,
                    CROWD_INIT,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    PATH_SIZE,
                    NEW,
                    LOAD,
                    CROWD_ADD,
                    FREE,
                    LOAD_GRUNT_BANK,
                ],
                Some(0),
            ),
            (
                &[
                    SETUP_CHANNEL_GAINS,
                    LOAD_QUEUE_ALLOC_ASYNC_BUFFER,
                    PATH_SIZE,
                    NEW,
                    LOAD,
                    BANK_MAN_SET_BANK_MEMORY,
                    BANK_MAN_SET_BANK_MEMORY,
                    BE_LIBRARY_GET_INSTANCE,
                    BE_LIBRARY_GET_INTERFACE,
                    NEW,
                    CROWD_INIT,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    CROWD_FREE_LIST,
                    PATH_SIZE,
                    NEW,
                    LOAD,
                    CROWD_ADD,
                    FREE,
                    LOAD_GRUNT_BANK,
                    FREE,
                ],
                Some(0),
            ),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn load_world_audio_boundary() {
        // One crowd, and two.
        check_folded(LOAD_WORLD, PARSER, &[0, 1]);
    }

    /// The loads without a directory or a file name are the ones that the game does with what its
    /// stack holds.
    #[test]
    fn loads_no_bank_without_a_path() {
        fn front_end(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let texts: [&[u8]; 4] = [
                b"[FE] MAIN = \"a\"",
                b"[GLOBAL] BASEPATH = \"b/\" [FE] MAIN 5",
                b"[GLOBAL] BASEPATH 5 [FE] MAIN = \"a\" BASEPATH = \"c/\" MAIN = \"d\"",
                b"[GLOBAL] BASEPATH = \"b/\" [FE] MAIN = \"a\" MAIN 5",
            ];
            audio(c, r, s, vec![texts[seed as usize].to_vec()]);
            s.always(NEW, sx(TEXTS[0]));
        }
        fn in_race(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let texts: [&[u8]; 4] = [
                b"[WORLD] MAIN = \"a\"",
                b"[GLOBAL] BASEPATH = \"b/\" [WORLD] MAIN 5",
                b"[WORLD] MAIN = \"a\" BASEPATH = \"c/\" LAND = \"d\"",
                b"[GLOBAL] BASEPATH = \"b/\" [WORLD] MAIN = \"a\" LAND 5",
            ];
            world(
                c,
                r,
                s,
                vec![texts[seed as usize].to_vec(), b"[X]".to_vec()],
            );
            c.bus.write8(AUDIO + SWAP_BANK_BASE, b'!');
        }
        let paths: [&[&str]; 4] = [&[], &[], &["data/c/d"], &["data/b/a", "data/b/a"]];
        for (row, fixture) in [
            (
                LOAD_FRONT_END,
                front_end as fn(&mut Cpu, &mut Rng, &mut Script, u32),
            ),
            (LOAD_WORLD, in_race),
        ] {
            for (seed, paths) in (0..).zip(paths) {
                let mut run = run_alone(Row { fixture, ..row }, seed);
                let text = |path: &&str| path.bytes().map(u32::from).collect::<Vec<u32>>();
                assert_eq!(run.records, paths.iter().map(text).collect::<Vec<_>>());
                if row.entry == LOAD_WORLD.entry {
                    let base = run.c.bus.read8(AUDIO + SWAP_BANK_BASE);
                    assert_eq!(base, [b'!', b'b', b'!', b'b'][seed as usize]);
                }
            }
        }
    }

    #[test]
    fn cuts_the_path_of_a_bank() {
        fn banks(section: &str) -> Vec<u8> {
            let (base, file) = ("b".repeat(0x90), "f".repeat(0x70));
            let text = format!(
                "[GLOBAL] BASEPATH = \"{base}\" \
                 [{section}] MAIN = \"{file}\" BASEPATH = \"\" MAIN = \"{file}\""
            );
            text.into_bytes()
        }
        fn front_end(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            audio(c, r, s, vec![banks("FE")]);
            s.always(NEW, sx(TEXTS[0]));
        }
        fn in_race(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            world(c, r, s, vec![banks("WORLD"), b"[X]".to_vec()]);
        }
        let run = |row, fixture, expected| {
            let run = run_alone(Row { fixture, ..row }, 0);
            let lengths: Vec<usize> = run.records.iter().map(Vec::len).collect();
            assert_eq!(lengths, expected);
            run
        };
        let front_end = front_end as fn(&mut Cpu, &mut Rng, &mut Script, u32);
        run(LOAD_FRONT_END, front_end, [0x3f, 0x3f]);
        let mut run = run(LOAD_WORLD, in_race, [0x6f, "data/".len() + 0x5f]);
        let base = text_at(&mut run.c, AUDIO + SWAP_BANK_BASE, 0x100);
        assert_eq!(base, "b".repeat(0x7f).into_bytes());
    }

    fn mix_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let mut t = Text::new(r);
        let sections = pick(t.r, &[0, 1, 2, 5, 24, 25, 26]);
        let mut first = true;
        for section in 0..sections {
            t.section(&format!("MIX{section}"));
            for _ in 0..t.r.next_u32() % if sections > 5 { 3 } else { 9 } {
                let known = pick(t.r, &MIX_VOLUMES);
                let key = pick(t.r, &[known, known, known, "TIME", "TIMES"]);
                let number = pick(t.r, &NUMBERS);
                if first || t.r.next_u32() % 6 != 0 {
                    t.number(key, number);
                    first &= key == "TIMES";
                } else {
                    t.broken(key);
                }
            }
        }
        let text = if seed % 16 == 0 { vec![] } else { t.text };
        let is_empty = text.is_empty();
        audio(c, r, s, vec![text]);
        let text = buffer(r, TEXTS[0]);
        s.always(NEW, text);
        if is_empty {
            // The first event comes after the first default.
            c.bus.write32(AUDIO + MIXES, 0);
            s.on_event(|c, n| {
                if n == 0 {
                    let volume = c.bus.read32(AUDIO + MIXES);
                    assert_eq!(volume, FULL_VOLUME as u32);
                }
            });
        } else {
            let (event, count) = (r.next_u32() % 64, pick(r, &[0, 3, 24]));
            s.on_event(move |c, n| {
                if n == event {
                    c.bus.write32(AUDIO + MIX_COUNT, count);
                }
            });
        }
    }

    const LOAD_MIXES: Row = Row {
        entry: 0x0028_7fc8,
        table: TYPED,
        seeds: 400,
        unwind_seeds: 40,
        fixture: mix_fixture,
        exits: &[
            (&[PATH_SIZE], Some(0)),
            (&[PATH_SIZE, NEW, LOAD, FREE], Some(0)),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn load_volume_config_boundary() {
        check_folded(LOAD_MIXES, PARSER, &[]);
    }

    #[test]
    fn a_volume_without_a_number_keeps_its_default() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let text = b"[A] DJ = none MUSIC 3 PA = 7 BOARD = none TIME = x";
            audio(c, r, s, vec![text.to_vec()]);
            s.always(NEW, sx(TEXTS[0]));
            s.always(STRTOL, 7);
        }
        let mut run = run_alone(
            Row {
                fixture,
                ..LOAD_MIXES
            },
            0,
        );
        let mix: Vec<u32> = (0..10)
            .map(|i| run.c.bus.read32(AUDIO + MIXES + 4 * i))
            .collect();
        let time = (7.0 * f32::from_bits(run.c.bus.read32(GAME_GP - GP_TIME_SCALE))).to_bits();
        assert_eq!(mix, [100, 100, 7, 100, 7, 100, 100, 100, 100, time]);
        assert_eq!(run.c.bus.read32(AUDIO + MIX_COUNT), 1);
    }

    fn names_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let mut t = Text::new(r);
        for section in 0..pick(t.r, &[0, 1, 2, 19, 20, 21]) {
            let longest = "a".repeat(19 - 2);
            let name = pick(t.r, &["", "x y", &longest]);
            t.section(&format!("{section:02}{name}"));
            keys(&mut t, &["SONG"], 9);
        }
        let text = if seed % 8 == 0 { vec![] } else { t.text };
        audio(c, r, s, vec![text]);
        let text = buffer(r, TEXTS[0]);
        s.always(NEW, text);
        s.always(EA_FILE_PATH_EXISTS, pick(r, &[0, 1, 1, 1 << 32]));
        let other = pick(r, &[GAME_GP, GAME_GP + 0x40]);
        s.store_at(0, GAME_GP + GP_PLAYLIST_PATH, other);
        let (event, count) = (r.next_u32() % 3, pick(r, &[0, 1, 1, 7, 18, 19, 20]));
        s.on_event(move |c, n| {
            const BEFORE_A_NAME: u32 = 0x0028_94b0;
            if c.pc == BEFORE_A_NAME && n % 3 == event {
                c.bus.write32(AUDIO + PLAYLIST_COUNT, count);
            }
        });
    }

    const READ_NAMES: Row = Row {
        entry: 0x0028_9470,
        table: TYPED,
        seeds: 200,
        unwind_seeds: 40,
        fixture: names_fixture,
        exits: &[
            (&[EA_FILE_PATH_EXISTS], Some(0)),
            (&[EA_FILE_PATH_EXISTS, PATH_SIZE], Some(0)),
            (&[EA_FILE_PATH_EXISTS, PATH_SIZE, NEW, LOAD, FREE], Some(0)),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn read_playlist_names_boundary() {
        check_folded(READ_NAMES, PARSER, &[]);
    }

    /// An event before the first name sets the count to 1: the name goes to the place chosen
    /// before, and is counted from 1.
    #[test]
    fn an_event_before_a_name_changes_only_the_count() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            audio(c, r, s, vec![b"[A]".to_vec()]);
            s.always(NEW, sx(TEXTS[0]));
            s.always(EA_FILE_PATH_EXISTS, 1);
            s.on_event(|c, _| {
                c.bus.write32(AUDIO + PLAYLIST_COUNT, 1);
                saw(1);
            });
        }
        let row = Row {
            fixture,
            seeds: 4,
            unwind_seeds: 2,
            exits: &[(&[EA_FILE_PATH_EXISTS, PATH_SIZE, NEW, LOAD, FREE], Some(0))],
            ..READ_NAMES
        };
        check_folded(row, PARSER, &[1]);
    }

    #[test]
    fn cuts_the_name_of_a_playlist() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let text = "[nineteen characters] [2]";
            audio(c, r, s, vec![text.replace("ters", "ters!").into_bytes()]);
            s.always(NEW, sx(TEXTS[0]));
            s.always(EA_FILE_PATH_EXISTS, 1);
        }
        let mut run = run_alone(
            Row {
                fixture,
                ..READ_NAMES
            },
            0,
        );
        let names = [0, 1].map(|i| text_at(&mut run.c, playlist_name(AUDIO, i), 30));
        assert_eq!(names, [b"nineteen characters".to_vec(), b"2".to_vec()]);
    }

    fn playlist_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const NAMES: [&str; 5] = ["RACE", "RACE_LONG", "race", "FREE", ""];
        let mut t = Text::new(r);
        for _ in 0..t.r.next_u32() % 5 {
            let name = pick(t.r, &NAMES[..4]);
            t.section(name);
            if t.r.next_u32() % 4 == 0 {
                t.section("RA");
            }
            keys(&mut t, &["SONG"], SONG_NAME_SIZE - 1);
        }
        let text = if seed % 16 == 0 { vec![] } else { t.text };
        audio(c, r, s, vec![text]);
        let text = buffer(r, TEXTS[0]);
        s.always(NEW, text);
        let name = pick(r, &NAMES);
        put_bytes(c, NAME, name.as_bytes());
        for index in 0..PLAYLISTS {
            let other = pick(r, &["RAC", "RACE_", "rACE", "x"]);
            put_bytes(c, playlist_name(AUDIO, index), other.as_bytes());
        }
        let index = pick(r, &[0, 1, 18, 19, 20]);
        if index < PLAYLISTS {
            put_bytes(c, playlist_name(AUDIO, index), name.as_bytes());
        }
        saw(index.into());
        c.g[A1][0] = pointer(r, NAME);
    }

    const LOAD_PLAYLIST: Row = Row {
        entry: 0x0028_9520,
        table: TYPED,
        seeds: 400,
        unwind_seeds: 60,
        fixture: playlist_fixture,
        exits: &[
            (
                &[
                    MUSIC_PLAYER_CLEAR_PLAYLIST,
                    PATH_SIZE,
                    MUSIC_PLAYER_EMPTY_PLAYLIST_HOOK,
                ],
                Some(0),
            ),
            (
                &[
                    MUSIC_PLAYER_CLEAR_PLAYLIST,
                    PATH_SIZE,
                    NEW,
                    LOAD,
                    MUSIC_PLAYER_ENABLE_SONG_BY_NAME,
                    MUSIC_PLAYER_EMPTY_PLAYLIST_HOOK,
                    FREE,
                ],
                Some(0),
            ),
        ],
        kept: &[],
        watch: &[],
    };

    #[test]
    fn load_playlist_boundary() {
        check_folded(LOAD_PLAYLIST, PARSER, &[0, 1, 18, 19, 20]);
    }

    #[test]
    fn adds_no_song_without_a_name() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
            let song = "s".repeat(0x50);
            let text = format!("[RACE] SONG 1 SONG = \"{song}\" SONG 2 SONG = \"\"");
            audio(c, r, s, vec![text.into_bytes()]);
            s.always(NEW, sx(TEXTS[0]));
            put_bytes(c, NAME, b"RACE");
            c.g[A1][0] = sx(NAME);
        }
        let run = run_alone(
            Row {
                fixture,
                ..LOAD_PLAYLIST
            },
            0,
        );
        let song = vec![u32::from(b's'); 0x3f];
        assert_eq!(run.records, [song.clone(), song, vec![]]);
    }

    #[test]
    fn keeps_the_song_before_when_the_file_ends() {
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let end = ["", " \"\"", " \"b"][seed as usize];
            let text = format!("[RACE] SONG = \"a\" SONG ={end}");
            audio(c, r, s, vec![text.into_bytes()]);
            s.always(NEW, sx(TEXTS[0]));
            put_bytes(c, NAME, b"RACE");
            c.g[A1][0] = sx(NAME);
        }
        let row = Row {
            fixture,
            ..LOAD_PLAYLIST
        };
        let a = vec![u32::from(b'a')];
        for (seed, last) in (0..).zip([a.clone(), vec![], vec![u32::from(b'b')]]) {
            assert_eq!(run_alone(row, seed).records, [a.clone(), last]);
        }
    }

    /// The real files, with the game's own functions for the numbers.
    #[test]
    fn reads_the_files_of_the_disc_as_the_game_does() {
        const ROWS: [Row; 5] = [
            LOAD_FRONT_END,
            LOAD_WORLD,
            LOAD_MIXES,
            READ_NAMES,
            LOAD_PLAYLIST,
        ];
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            let entry = c.pc;
            let file = |name| disc_file(name).expect("a disc");
            match entry {
                0x0028_5fb0 | 0x0028_62a8 => {
                    let files = vec![file("BANKS.INF"), file("CROWD.INF")];
                    world(c, r, s, files);
                    c.bus.write8(RACE_KIND, 1 + (seed % 2) as u8);
                }
                0x0028_7fc8 => audio(c, r, s, vec![file("MIX.INF")]),
                _ => audio(c, r, s, vec![file("PLAYLIST.INF")]),
            }
            if ![0x0028_62a8, 0x0028_5fb0].contains(&entry) {
                s.always(NEW, sx(TEXTS[0]));
            }
            s.always(EA_FILE_PATH_EXISTS, 1);
            // A name from the file, by the seed.
            if entry == 0x0028_9520 {
                let text = file("PLAYLIST.INF");
                let text = String::from_utf8_lossy(&text);
                let names: Vec<&str> = text
                    .split('[')
                    .skip(1)
                    .filter_map(|rest| rest.split(']').next())
                    .collect();
                put_bytes(c, NAME, names[seed as usize % names.len()].as_bytes());
                for (index, name) in (0..PLAYLISTS).zip(names) {
                    put_bytes(c, playlist_name(AUDIO, index), name.as_bytes());
                }
                c.g[A1][0] = sx(NAME);
            }
        }
        const REAL_NUMBERS: usize = 2;
        const FOLDED: [u32; PARSER.len() + REAL_NUMBERS] = {
            let mut all = [ATOF; PARSER.len() + REAL_NUMBERS];
            let mut i = 0;
            while i < PARSER.len() {
                all[i] = PARSER[i];
                i += 1;
            }
            all[i] = STRTOL;
            all
        };
        if config_fakes::disc_files().is_none() {
            return;
        }
        for row in ROWS {
            let row = Row {
                fixture,
                seeds: 32,
                unwind_seeds: 2,
                exits: &[],
                ..row
            };
            let loads_banks = [LOAD_FRONT_END.entry, LOAD_WORLD.entry].contains(&row.entry);
            let cases: &[u64] = if loads_banks { &[0, 1] } else { &[] };
            check_folded(row, &FOLDED, cases);
        }
    }
}
