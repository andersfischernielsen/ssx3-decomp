//! Music-event forwarding and the audio bank/stream update boundary.
//!
//! Incoming-lane audit, from the four complete instruction ranges:
//! - 0x2b3b88: a2 is killed at 0x2b3bac before 0x2b20c8; a1/a3,
//!   t0-t3 and f12-f15 are forwarded. The continuation only restores ra/sp.
//! - 0x2b4388: a1 is killed at 0x2b43a8 before 0x2b21e0; a2/a3,
//!   t0-t3 and f12-f15 pass through. Afterward only player+0x408 and the
//!   reloaded song+0x50 decide whether to forward the callee's surviving lanes
//!   to 0x2b4620. The remaining continuation only restores saved registers.
//! - 0x2b2488: a0 is killed at entry; a1-a3, t0-t3 and f12-f15 pass
//!   to 0x3d3030, then its surviving lanes pass to 0x2adfb0. The signed
//!   predicate at 0x2b249c and forwarding move at 0x2b24a8 use all 64 bits.
//!   After the second call only the returned data word is read.
//! - 0x2ab958: a2/a3, t0-t3 and f13-f15 are never read or overwritten
//!   locally; every legacy boundary forwards the preceding call's lanes.
//!   a1 survives queue/crowd, is killed by the target load at 0x2ab9a4, then
//!   survives monitor/music/speech/streams. f12 is saved at 0x2ab974 and
//!   restored only at 0x2ab990, immediately before the monitor query/call.
//!
//! Descendant contracts remain unresolved, not narrowed by inferred arity.
//! The concrete monitor interface is table 0x483b88, slot+0x28, target
//! 0x2adc10. Other direct forwarding targets are named below.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{MUSIC_SYS, SsxAudio, audio_vbase, read_audio_base, with_audio_base};
use ssx3_game_base::vbase::vbase;

#[cfg(test)]
const PLAYER_SONG: u32 = 0x408;
#[cfg(test)]
const PLAYER_SEQUENCE: u32 = 0x418;
const SONG_PENDING_LOOP_BANK: u32 = 0x50;
const SONG_POST_EVENT: u32 = 0x002b_20c8;
const SONG_UPDATE: u32 = 0x002b_21e0;
const ATTACH_LOOP_BANK: u32 = 0x002b_4620;
const PATH_GET_TRACK_STREAM: u32 = 0x003d_3030;
const PATH_GET_TRACK_DATA: u32 = 0x002a_dfb0;
const MUSIC_TRACK: u64 = 0x1100_0001;
const AUDIO_ROOT: u32 = 0x118;
const AUDIO_SPEECH: u32 = 0x5560;
const SOUND_BANK_MONITOR: u32 = 0x1d8;
const SOUND_MONITOR_VTABLE: u32 = 0xab0;
const MONITOR_UPDATE_SLOT: u32 = 0x28;
const LOAD_QUEUE_UPDATE: u32 = 0x0028_aaf8;
const CROWD_UPDATE: u32 = 0x002a_6d18;
const MUSIC_UPDATE: u32 = 0x002b_4388;
const SPEECH_UPDATE: u32 = 0x002b_0c78;
const STREAMS_UPDATE: u32 = 0x002a_ac28;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

/// `mSongInstance` of the music player (`cMusicSys`) at `player`, sign-extended.
pub(crate) fn player_song(c: &mut Cpu, player: u64) -> u64 {
    read_audio_base(c, player as u32, MUSIC_SYS, |a| sx(a.music_song_instance))
}

/// `mSongPlaying` of the music player at `player`, sign-extended.
pub(crate) fn player_sequence(c: &mut Cpu, player: u64) -> u64 {
    read_audio_base(c, player as u32, MUSIC_SYS, |a| {
        sx(a.music_song_playing as u32)
    })
}

/// Set `mSongInstance` of the music player at `player`.
pub(crate) fn set_player_song(c: &mut Cpu, player: u64, song: u32) {
    with_audio_base(c, player as u32, MUSIC_SYS, |a| {
        a.music_song_instance = song
    });
}

/// Set `mSongPlaying` of the music player at `player`.
pub(crate) fn set_player_sequence(c: &mut Cpu, player: u64, playing: i32) {
    with_audio_base(c, player as u32, MUSIC_SYS, |a| {
        a.music_song_playing = playing
    });
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    // Only explicit call-site arguments change. Opaque forwarding lanes stay
    // at the boundary, including clobbers from the preceding legacy call.
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn post_event(c: &mut Cpu, player: u64, event: u64) -> Flow {
    if player_sequence(c, player) != 0 {
        let song = player_song(c, player);
        if song != 0 {
            legacy_call(c, SONG_POST_EVENT, &[song, event, 0])?;
        }
    }
    Ok(())
}

pub fn update_music(c: &mut Cpu, player: u64) -> Flow {
    let song = player_song(c, player);
    if song != 0 {
        legacy_call(c, SONG_UPDATE, &[song, 0])?;
        // Updating the song can replace or clear the player's current song.
        let current_song = player_song(c, player);
        if c.lw(field(current_song, SONG_PENDING_LOOP_BANK)) != 0 {
            legacy_call(c, ATTACH_LOOP_BANK, &[player])?;
        }
    }
    Ok(())
}

pub fn stream_handle(c: &mut Cpu) -> Result<u64, Unwound> {
    let stream = legacy_call(c, PATH_GET_TRACK_STREAM, &[MUSIC_TRACK])?;
    if (stream as i64) < 0 {
        return Ok(u64::MAX);
    }
    let player = legacy_call(c, PATH_GET_TRACK_DATA, &[stream])?;
    let handle = ssx3_game_base::pathfinder::read_player(c, player as u32, |p| p.handle);
    Ok(handle as i32 as i64 as u64)
}

fn legacy_monitor_update(c: &mut Cpu, root: u64, dt: FpuF32) -> Flow {
    c.f[12] = dt.0;
    // `cStreamSys::_vb$12cBankManager`.
    let sound = sx(vbase(c, root as u32));
    let table = c.lw(field(sound, SOUND_MONITOR_VTABLE));
    let delta = c.lh(field(table, MONITOR_UPDATE_SLOT)) as u32;
    let target = c.lw(field(table, MONITOR_UPDATE_SLOT + 4));
    let monitor = field(sound, SOUND_BANK_MONITOR);
    legacy_call(c, target as u32, &[sx(monitor.wrapping_add(delta)), target])?;
    Ok(())
}

pub fn update_banks_and_streams(c: &mut Cpu, audio: u64, dt: FpuF32) -> Flow {
    // `cMusicSys::_vb$10cStreamSys`, then the stream system's bank manager.
    let root = sx(audio_vbase(c, audio as u32, SsxAudio::MUSIC_SYS_VBASE));
    let queue = sx(vbase(c, root as u32));
    legacy_call(c, LOAD_QUEUE_UPDATE, &[queue])?;
    legacy_call(c, CROWD_UPDATE, &[audio])?;

    // Both links remain live across callbacks. The original dt is restored
    // only for the monitor; every other boundary retains preceding clobbers.
    let current_root = sx(audio_vbase(c, audio as u32, SsxAudio::MUSIC_SYS_VBASE));
    legacy_monitor_update(c, current_root, dt)?;
    legacy_call(c, MUSIC_UPDATE, &[sx(field(audio, AUDIO_ROOT))])?;
    legacy_call(c, SPEECH_UPDATE, &[sx(field(audio, AUDIO_SPEECH))])?;
    let streams = sx(audio_vbase(c, audio as u32, SsxAudio::MUSIC_SYS_VBASE));
    legacy_call(c, STREAMS_UPDATE, &[streams])?;
    Ok(())
}

fn post_event_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let player = abi::arg64(c, 0);
    let event = abi::arg64(c, 1);
    if post_event(c, player, event).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn update_music_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let player = abi::arg64(c, 0);
    if update_music(c, player).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn stream_handle_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    if let Ok(handle) = stream_handle(c) {
        c.g[V0][0] = handle;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn banks_and_streams_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let audio = abi::arg64(c, 0);
    let dt = FpuF32(c.f[12]);
    if update_banks_and_streams(c, audio, dt).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// MusicPlayer_PostEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_post_event_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3b88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(post_event_adapter)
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
        let return_address = c.g[RA][0];
        let player = ssx3_ee_rt::cpu::sx(x0);
        let event = ssx3_ee_rt::cpu::sx(x1);
        if post_event(c, player, event).is_ok() {
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_GetStreamHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_handle_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b2488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(stream_handle_adapter)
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
        let return_address = c.g[RA][0];
        if let Ok(handle) = stream_handle(c) {
            c.g[V0][0] = handle;
            c.g[RA][0] = return_address;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_3b88, post_event_adapter, "MusicPlayer_PostEvent"),
    (0x002b_4388, update_music_adapter, "MusicPlayer_Update"),
    (
        0x002b_2488,
        stream_handle_adapter,
        "SongInstance_GetStreamHandle",
    ),
    (
        0x002a_b958,
        banks_and_streams_adapter,
        "SSXAudioSystem_UpdateBanksAndStreams",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f080;
    const MAGIC: u32 = 0x6e12_0015;
    const BASE: u32 = DATA + 0x110000;
    const CALL_COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const MUTATE: u32 = BASE + 8;
    const OUTCOME: u32 = BASE + 12;
    const RESULT: u32 = BASE + 16;
    const UNWIND_PC: u32 = BASE + 24;
    const UPDATE_MODE: u32 = BASE + 28;
    const STREAM_RESULT: u32 = BASE + 0x20;
    const DATA_RESULT: u32 = BASE + 0x28;
    const DATA_VALUE: u32 = BASE + 0x30;
    const JOURNAL: u32 = BASE + 0x1000;
    const PLAYER: u32 = BASE + 0x2000;
    const SONG: u32 = BASE + 0x3000;
    const NEXT_SONG: u32 = BASE + 0x4000;
    const AUDIO: u32 = BASE + 0x5000;
    const ROOT_ONE: u32 = BASE + 0xb000;
    const ROOT_TWO: u32 = BASE + 0xb100;
    const ROOT_THREE: u32 = BASE + 0xb200;
    const SOUND_ONE: u32 = BASE + 0xc000;
    const SOUND_TWO: u32 = BASE + 0xd000;
    const SOUND_THREE: u32 = BASE + 0xe000;
    const TABLE_ONE: u32 = BASE + 0xf000;
    const TABLE_TWO: u32 = BASE + 0xf100;
    const STREAM_DATA: u32 = BASE + 0xf200;
    const BANK_MONITOR_TICK: u32 = 0x002a_dc10;
    const MONITOR_TABLE: u32 = 0x0048_3b88;

    fn wide(seed: u32, value: u32) -> u64 {
        u64::from(value)
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn record(c: &mut Cpu, target: u32) -> ([u64; 8], u32) {
        let arguments = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 6, "bounded audio update journal");
        c.bus.write32(CALL_COUNT, index + 1);
        let at = JOURNAL + index * 0x60;
        c.bus.write32(at, target);
        let mut hash = u64::from(target) ^ u64::from(index) << 32;
        // These legacy descendants have unresolved forwarding contracts.
        // Retain every integer/float lane, not just the oracle's seven words.
        for (i, &argument) in arguments.iter().enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, argument);
            hash = fakes::mix(hash ^ argument.rotate_left(i as u32 * 7));
        }
        for i in 0..4 {
            let bits = c.f[12 + i];
            c.bus.write32(at + 0x48 + i as u32 * 4, bits);
            hash = fakes::mix(hash ^ u64::from(bits));
        }
        fakes::fake_call(c, target);
        c.g[V0][0] = hash;
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(hash ^ i as u64);
        }
        for i in 0..4 {
            c.f[12 + i] = fakes::mix(hash ^ (i + 8) as u64) as u32;
        }
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
        (arguments, index)
    }

    macro_rules! gated_fake {
        ($fake:ident, $previous:ident, $target:expr, $old:path, $body:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                let (arguments, index) = record(c, $target);
                ($body)(c, arguments, index);
            }
        };
    }

    gated_fake!(
        fake_post_event,
        PREV_POST_EVENT,
        SONG_POST_EVENT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], sx(SONG));
            assert_eq!(arguments[2], 0);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(PLAYER + PLAYER_SEQUENCE, 0);
                c.bus.write32(PLAYER + PLAYER_SONG, NEXT_SONG);
            }
        }
    );

    gated_fake!(
        fake_get_track_stream,
        PREV_GET_TRACK_STREAM,
        PATH_GET_TRACK_STREAM,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], MUSIC_TRACK);
            c.g[V0][0] = c.bus.read64(STREAM_RESULT);
        }
    );

    gated_fake!(
        fake_get_track_data,
        PREV_GET_TRACK_DATA,
        PATH_GET_TRACK_DATA,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], c.bus.read64(STREAM_RESULT));
            let data = c.bus.read64(DATA_RESULT);
            let value = c.bus.read32(DATA_VALUE);
            c.bus.write32(data as u32, value);
            c.g[V0][0] = data;
        }
    );

    gated_fake!(
        fake_song_update,
        PREV_SONG_UPDATE,
        SONG_UPDATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], sx(SONG));
            assert_eq!(arguments[1], 0);
            match c.bus.read32(UPDATE_MODE) {
                1 => c.bus.write32(PLAYER + PLAYER_SONG, NEXT_SONG),
                2 => c.bus.write32(PLAYER + PLAYER_SONG, 0),
                _ => {}
            }
        }
    );

    gated_fake!(
        fake_attach_loop_bank,
        PREV_ATTACH_LOOP_BANK,
        ATTACH_LOOP_BANK,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, _arguments: [u64; 8], _index: u32| {
            c.bus.write32(PLAYER + PLAYER_SONG, 0);
            c.bus.write32(SONG + SONG_PENDING_LOOP_BANK, 0);
            c.bus.write32(NEXT_SONG + SONG_PENDING_LOOP_BANK, 0);
        }
    );

    gated_fake!(
        fake_load_queue,
        PREV_LOAD_QUEUE,
        LOAD_QUEUE_UPDATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], index: u32| {
            assert_eq!(index, 0);
            assert_eq!(arguments[0], sx(SOUND_ONE));
            if c.bus.read32(MUTATE) != 0 {
                difftest::store32(c, AUDIO + AUDIO_ROOT, ROOT_TWO);
                difftest::store32(c, ROOT_ONE, SOUND_TWO);
            }
        }
    );

    gated_fake!(
        fake_crowd_update,
        PREV_CROWD_UPDATE,
        CROWD_UPDATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], index: u32| {
            assert_eq!(index, 1);
            assert_eq!(arguments[0] as u32, AUDIO);
            if c.bus.read32(MUTATE) != 0 {
                difftest::store32(c, ROOT_TWO, SOUND_THREE);
                c.bus.write32(SOUND_THREE + SOUND_MONITOR_VTABLE, TABLE_TWO);
            }
        }
    );

    gated_fake!(
        fake_monitor_update,
        PREV_MONITOR_UPDATE,
        BANK_MONITOR_TICK,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], index: u32| {
            assert_eq!(index, 2);
            assert_eq!(arguments[1], sx(BANK_MONITOR_TICK));
            if c.bus.read32(MUTATE) != 0 {
                difftest::store32(c, AUDIO + AUDIO_ROOT, ROOT_THREE);
                difftest::store32(c, ROOT_THREE, SOUND_TWO);
                c.bus.write32(SOUND_TWO + SOUND_MONITOR_VTABLE, 0);
                c.bus.write16(TABLE_TWO + MONITOR_UPDATE_SLOT, 0x7ffc);
            }
        }
    );

    gated_fake!(
        fake_music_update,
        PREV_MUSIC_UPDATE,
        MUSIC_UPDATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], index: u32| {
            assert_eq!(index, 3);
            assert_eq!(arguments[0], sx(AUDIO + AUDIO_ROOT));
            if c.bus.read32(MUTATE) != 0 {
                difftest::store32(c, AUDIO + AUDIO_ROOT, ROOT_TWO);
                difftest::store32(c, ROOT_TWO, SOUND_ONE);
            }
        }
    );

    gated_fake!(
        fake_speech_update,
        PREV_SPEECH_UPDATE,
        SPEECH_UPDATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], index: u32| {
            assert_eq!(index, 4);
            assert_eq!(arguments[0], sx(AUDIO + AUDIO_SPEECH));
            match c.bus.read32(MUTATE) {
                1 => difftest::store32(c, AUDIO + AUDIO_ROOT, ROOT_ONE),
                2 => difftest::store32(c, AUDIO + AUDIO_ROOT, 0),
                _ => {}
            }
        }
    );

    gated_fake!(
        fake_streams_update,
        PREV_STREAMS_UPDATE,
        STREAMS_UPDATE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu, arguments: [u64; 8], index: u32| {
            assert_eq!(index, 5);
            let root = if c.bus.read32(MUTATE) == 2 {
                0
            } else {
                sx(ROOT_ONE)
            };
            assert_eq!(arguments[0], root);
            difftest::store32(c, AUDIO + AUDIO_ROOT, ROOT_THREE);
        }
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(MUTATE, 0);
        c.bus.write32(OUTCOME, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write32(UPDATE_MODE, 0);
        fakes::hook(0x002b_20c8, fake_post_event);
        fakes::hook(0x002b_21e0, fake_song_update);
        fakes::hook(0x002b_4620, fake_attach_loop_bank);
        fakes::hook(0x003d_3030, fake_get_track_stream);
        fakes::hook(0x002a_dfb0, fake_get_track_data);
        fakes::hook(0x0028_aaf8, fake_load_queue);
        fakes::hook(0x002a_6d18, fake_crowd_update);
        fakes::hook(0x002a_dc10, fake_monitor_update);
        fakes::hook(0x002b_4388, fake_music_update);
        fakes::hook(0x002b_0c78, fake_speech_update);
        fakes::hook(0x002a_ac28, fake_streams_update);
        c.g[A0][0] = wide(seed, PLAYER);
    }

    fn finish(c: &mut Cpu, return_address: u32, has_result: bool) {
        if c.pc == return_address {
            c.bus.write32(OUTCOME, 1);
            if has_result {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    fn new_post_event(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        post_event_adapter(c);
        finish(c, return_address, false);
    }

    #[test]
    fn post_event_boundary() {
        // Missing sequence/song, wide event ids, a2 killed only on forwarding,
        // every opaque lane, callback mutations and callback unwind.
        fakes::boundary(new_post_event, 36, &|c, seed| {
            setup(c, seed, 0x002b_3b88);
            c.g[A1][0] = wide(seed / 3, 0x8000_0042 ^ seed);
            c.bus
                .write32(PLAYER + PLAYER_SEQUENCE, u32::from(seed % 6 != 0));
            c.bus
                .write32(PLAYER + PLAYER_SONG, if seed % 6 == 1 { 0 } else { SONG });
            c.bus.write32(MUTATE, (seed / 6) & 1);
            if seed % 6 == 3 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    fn new_update_music(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        update_music_adapter(c);
        finish(c, return_address, false);
    }

    #[test]
    fn update_music_boundary() {
        // No song, pending clear/set, replacement with the opposite pending
        // flag, replacement with null, both unwinds and float-lane forwarding.
        fakes::boundary(new_update_music, 48, &|c, seed| {
            setup(c, seed, 0x002b_4388);
            let case = seed % 8;
            c.bus
                .write32(PLAYER + PLAYER_SONG, if case == 0 { 0 } else { SONG });
            c.bus.write32(
                SONG + SONG_PENDING_LOOP_BANK,
                if matches!(case, 2 | 4 | 6 | 7) {
                    0x8000_0000
                } else {
                    0
                },
            );
            c.bus.write32(
                NEXT_SONG + SONG_PENDING_LOOP_BANK,
                if case == 3 { 0xffff_ffff } else { 0 },
            );
            c.bus.write32(
                UPDATE_MODE,
                match case {
                    3 | 4 => 1,
                    5 => 2,
                    _ => 0,
                },
            );
            assert_eq!(c.bus.read32(SONG_PENDING_LOOP_BANK), 0);
            c.f[12] = [
                0,
                0x8000_0000,
                (1.0f32 / 60.0).to_bits(),
                (1.0f32 / 120.0).to_bits(),
                1,
                0x7fc0_1234,
            ][((seed / 8) % 6) as usize];
            match case {
                6 => c.bus.write32(UNWIND_AT, 0),
                7 => c.bus.write32(UNWIND_AT, 1),
                _ => {}
            }
        });
    }

    fn new_stream_handle(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        stream_handle_adapter(c);
        finish(c, return_address, true);
    }

    #[test]
    fn stream_handle_boundary() {
        // Full signed-64 stream tests (including positive low-word negatives),
        // wide forwarding/data pointers, signed data loads and both unwinds.
        fakes::boundary(new_stream_handle, 60, &|c, seed| {
            setup(c, seed, 0x002b_2488);
            let streams = [
                u64::MAX,
                0xffff_fffe_0000_0000,
                0x8000_0000_0000_0001,
                0,
                1,
                0x0000_0000_8000_0000,
                0x0000_0001_0000_0000,
                0x7fff_ffff_ffff_ffff,
                0xffff_ffff_7fff_ffff,
                0x0000_0001_8000_0001,
            ];
            let value = [0, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff][(seed % 4) as usize];
            c.bus.write64(STREAM_RESULT, streams[(seed % 10) as usize]);
            c.bus.write64(DATA_RESULT, wide(seed / 10, STREAM_DATA));
            c.bus.write32(DATA_VALUE, value);
            c.bus.write32(STREAM_DATA, !value);
            match seed / 10 % 3 {
                1 => c.bus.write32(UNWIND_AT, 0),
                2 => c.bus.write32(UNWIND_AT, 1),
                _ => {}
            }
        });
    }

    fn new_banks_and_streams(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        banks_and_streams_adapter(c);
        finish(c, return_address, false);
    }

    #[test]
    fn banks_and_streams_boundary() {
        // All six unwind sites, whole audio pointers, signed this adjustments,
        // live root/sound/vtable links, a null final root, and dt restored only
        // at the monitor (including zero, negative zero and exceptional bits).
        fakes::boundary(new_banks_and_streams, 84, &|c, seed| {
            setup(c, seed, 0x002a_b958);
            // The real monitor vtable's update slot, written here: the synthetic image has a
            // hash word there.
            c.bus
                .write32(MONITOR_TABLE + MONITOR_UPDATE_SLOT + 4, BANK_MONITOR_TICK);
            c.g[A0][0] = wide(seed / 7, AUDIO);
            c.f[12] = [
                0,
                0x8000_0000,
                (1.0f32 / 60.0).to_bits(),
                (1.0f32 / 120.0).to_bits(),
                (-0.25f32).to_bits(),
                1,
                0x7fc0_1234,
                0x7f80_0000,
            ][((seed / 7) % 8) as usize];
            c.bus.write32(MUTATE, (seed / 7) % 3);
            c.bus.write32(AUDIO + AUDIO_ROOT, ROOT_ONE);
            c.bus.write32(ROOT_ONE, SOUND_ONE);
            c.bus.write32(ROOT_TWO, SOUND_TWO);
            c.bus.write32(ROOT_THREE, SOUND_ONE);
            c.bus.write32(SOUND_ONE + SOUND_MONITOR_VTABLE, TABLE_ONE);
            c.bus.write32(SOUND_TWO + SOUND_MONITOR_VTABLE, TABLE_ONE);
            c.bus.write32(SOUND_THREE + SOUND_MONITOR_VTABLE, TABLE_ONE);
            let delta = [0i16, -16, 20][((seed / 7) % 3) as usize];
            for (table, adjustment) in [(TABLE_ONE, delta), (TABLE_TWO, -delta)] {
                c.bus
                    .write16(table + MONITOR_UPDATE_SLOT, adjustment as u16);
                c.bus
                    .write32(table + MONITOR_UPDATE_SLOT + 4, BANK_MONITOR_TICK);
            }
            if seed % 7 != 0 {
                c.bus.write32(UNWIND_AT, seed % 7 - 1);
            }
            // Odd seeds: the virtual-base words typed, their blocks wrong (the fakes'
            // root swaps store through them).
            if seed % 2 == 1 {
                for at in [AUDIO + AUDIO_ROOT, ROOT_ONE, ROOT_TWO, ROOT_THREE] {
                    difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                }
            }
        });
    }
}
