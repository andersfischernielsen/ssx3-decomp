//! Song-instance event dispatch and stream registration/update.
//!
//! Incoming-lane contract, from the complete original instruction ranges:
//! - PostEvent (0x2b20c8..0x2b2120) reads all 64 bits of a2 at 0x2b20dc.
//!   It never reads or kills a3; PATH_PostEvent (0x3d16f0) receives it, a2,
//!   t0-t3 and f12-f15 unchanged. Only a0 and a1 are replaced. Its continuation
//!   after that call restores ra/sp, with no further lane consumers.
//! - Update (0x2b21e0..0x2b23e4) never locally reads incoming a2/a3.
//!   The unloaded arm forwards them through MusicPlayer_IsSongDataLoaded
//!   (0x2b4aa0), MusicPlayer_GetSongDataBuffer (0x2b4ae8), then PATH_AddMap
//!   (0x3d2350), retaining each preceding callee's clobbers. The first explicit
//!   a3 kill is lw at 0x2b2238; the first a2 kill is move at 0x2b2254.
//!   An unsuccessful load query returns without any further lane consumer.
//!   The old no-event return leaves a1 = -1 and, without an overlay, a3 =
//!   the config loaded at 0x2b2284. Those are not outputs: the actual
//!   MusicPlayer_Update continuation reads guest state before AttachLoopBank
//!   (0x2b4620), whose incoming a2/a3 are independently proved unread.
//!   No-call argument preparations are therefore intentionally absent.
//!   The registered arm forwards both lanes through SongInstance_SetVolume
//!   (0x2b2160), SND_Lock (0x3b58a0), SongInstance_GetStreamHandle
//!   (0x2b2488), optional SNDSTRM_SetVolume (0x3b7e70), then SND_Unlock
//!   (0x3b58d8); it has no local kill on that arm, and finally only restores.
//!   Pause/disable exits after SetVolume have no further lane consumers.
//!
//! These are concrete direct targets, not virtual/class-family guesses.
//! Ghidra infers PostEvent(this, event, long force) and Update(this); the
//! reference calls them cSongInstance_SendMusicEvent/cSongInstance_Update,
//! with an additional Update force in a1 forwarded to the loading query.
//! The concrete reference methods are cMusicSys::IsMPFLoaded(int force),
//! cMusicSys::GetMPFFile(), and cSongInstance::SetLowPass(int); that last
//! method is named SongInstance_SetVolume in the current Ghidra database.
//! PATH_PostEvent a3, PATH_AddMap a2/a3 and SetLowPass a2/a3 await the separate
//! descendant proof. Metadata's unanalysed `undefined target(void)` signatures
//! do not prove no reads. Genuine legacy calls retain those opaque lanes.
//! The orchestrator supplied no-read proofs for 0x2b4aa0/0x2b4ae8, stream-handle
//! descendants 0x3d3030/0x2adfb0, and AttachLoopBank's incoming a2/a3.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::read_volume_at;

const SONG_CONFIG: u32 = 0;
const SONG_PLAY_OPTIONS: u32 = 4;
const SONG_HANDLE: u32 = 0x1c;
const SONG_OVERLAY_HANDLE: u32 = 0x20;
const SONG_STREAM_BUFFER: u32 = 0x24;
const SONG_OVERLAY_BUFFER: u32 = 0x28;
const SONG_REGISTERED: u32 = 0x2c;
const SONG_PENDING_EVENT: u32 = 0x30;
/// `mpVolumeControl`: `&mSoundVolume[control].appliedVolume` of the audio system (or null).
const SONG_VOLUME_CONTROL: u32 = 0x3c;
/// `appliedVolume` within its `tSoundVolume` record (0x10 bytes).
const APPLIED_VOLUME: u32 = 0xc;
const SONG_BASE_VOLUME: u32 = 0x40;
const SONG_FADING_OUT: u32 = 0x48;
const SONG_VOLUME_ENABLED: u32 = 0x54;
const SONG_SUPPRESS_EVENTS: u32 = 0x5c;
const SONG_PATH: u32 = 0x60;
const CONFIG_MUSIC_DATA: u32 = 0x20;
const CONFIG_BANK_COUNT: u32 = 0x40;
const CONFIG_BANK_DATA: u32 = 0x44;
const CONFIG_PATH_LEVEL: u32 = 0x88;
const CONFIG_LOW_PASS: u32 = 0x9c;
const MUSIC_PLAYER_GP: i32 = 0x6fc;
const CONTROL_SCALE_GP: i32 = -0x4550;
const BASE_SCALE_GP: i32 = -0x454c;
const MASTER_VOLUME_GP: i32 = 0x418;
const PATH_POST_EVENT: u32 = 0x003d_16f0;
const MUSIC_IS_DATA_LOADED: u32 = 0x002b_4aa0;
const MUSIC_GET_DATA_BUFFER: u32 = 0x002b_4ae8;
const PATH_ADD_MAP: u32 = 0x003d_2350;
const SPRINTF: u32 = 0x0041_7828;
const PATH_ADD_TRACK: u32 = 0x003d_25f0;
const SONG_POST_EVENT: u32 = 0x002b_20c8;
const SONG_SET_LOW_PASS: u32 = 0x002b_2160;
const SND_LOCK: u32 = 0x003b_58a0;
const SONG_GET_STREAM_HANDLE: u32 = 0x002b_2488;
const STREAM_SET_VOLUME: u32 = 0x003b_7e70;
const SND_UNLOCK: u32 = 0x003b_58d8;
const TRACK_NAME_FORMAT: u64 = 0x004a_36e0;
const TRACK_NAME_BYTES: u32 = 0x100;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    // Only instructions which explicitly prepare a call argument replace a
    // lane. Unknown descendant inputs retain the preceding call's clobbers.
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn post_event(c: &mut Cpu, song: u64, event: u64, force: u64) -> Flow {
    if c.lw(field(song, SONG_SUPPRESS_EVENTS)) != 0 && force == 0 {
        return Ok(());
    }
    if c.lw(field(song, SONG_REGISTERED)) != 0 {
        let event = event as i16 as i64 as u64;
        legacy_call(c, PATH_POST_EVENT, &[u64::MAX, event, force])?;
    } else if c.lw(field(song, SONG_PENDING_EVENT)) == u64::MAX {
        c.sw(field(song, SONG_PENDING_EVENT), event);
    }
    Ok(())
}

// This buffer is only the external sprintf -> PATH_AddTrack ABI, not storage
// for native locals. Each producer writes it before its synchronous consumer.
fn legacy_track_name(c: &mut Cpu, body: impl FnOnce(&mut Cpu, u64) -> Flow) -> Flow {
    let stack = c.g[SP][0];
    let buffer = sx((stack as u32).wrapping_sub(TRACK_NAME_BYTES));
    c.g[SP][0] = buffer;
    let result = body(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

fn post_pending_event(c: &mut Cpu, song: u64, event: u64, no_overlay_config: Option<u64>) -> Flow {
    if event == u64::MAX {
        return Ok(());
    }
    if let Some(config) = no_overlay_config {
        legacy_call(c, SONG_POST_EVENT, &[song, event, 1, config])?;
    } else {
        legacy_call(c, SONG_POST_EVENT, &[song, event, 1])?;
    }
    c.sw(field(song, SONG_PENDING_EVENT), u64::MAX);
    Ok(())
}

fn register_streams(c: &mut Cpu, song: u64, player: u64) -> Flow {
    c.sw(field(song, SONG_REGISTERED), 1);
    let path = sx(field(song, SONG_PATH));
    let data = legacy_call(c, MUSIC_GET_DATA_BUFFER, &[player])?;
    let options = sx(field(song, SONG_PLAY_OPTIONS));
    legacy_call(c, PATH_ADD_MAP, &[data])?;
    legacy_track_name(c, |c, name| {
        let config = c.lw(field(song, SONG_CONFIG));
        legacy_call(
            c,
            SPRINTF,
            &[
                name,
                TRACK_NAME_FORMAT,
                path,
                sx(field(config, CONFIG_MUSIC_DATA)),
            ],
        )?;
        let buffer = c.lw(field(song, SONG_STREAM_BUFFER));
        let handle = legacy_call(
            c,
            PATH_ADD_TRACK,
            &[0x1100_0001, name, 500, options, 2, 150, buffer, 0x37000],
        )?;
        // The pointer is sampled before the handle store, but the count after
        // it. They can alias, independently of mutations in PATH_AddTrack.
        let config = c.lw(field(song, SONG_CONFIG));
        c.sw(field(song, SONG_HANDLE), handle);
        let overlay = (c.lw(field(config, CONFIG_BANK_COUNT)) as i64) > 0;
        if overlay {
            legacy_call(
                c,
                SPRINTF,
                &[
                    name,
                    TRACK_NAME_FORMAT,
                    path,
                    sx(field(config, CONFIG_BANK_DATA)),
                ],
            )?;
            let buffer = c.lw(field(song, SONG_OVERLAY_BUFFER));
            let handle = legacy_call(
                c,
                PATH_ADD_TRACK,
                &[0x1100_0002, name, 10, options, 1, 0, buffer, 0x6a400],
            )?;
            c.sw(field(song, SONG_OVERLAY_HANDLE), handle);
        }
        let event = c.lw(field(song, SONG_PENDING_EVENT));
        post_pending_event(c, song, event, if overlay { None } else { Some(config) })
    })
}

fn stream_level(c: &mut Cpu, song: u64, control: u64) -> FpuF32 {
    let base = FpuF32::from_i32(c.lb(field(song, SONG_BASE_VOLUME)) as i32);
    let scale_address = global(
        c,
        if control == 0 {
            BASE_SCALE_GP
        } else {
            CONTROL_SCALE_GP
        },
    );
    let scale = FpuF32(c.lw(scale_address) as u32);
    let config = c.lw(field(song, SONG_CONFIG));
    let control = if control == 0 {
        None
    } else {
        // `control` names an `appliedVolume`: read through its record (the live audio
        // system's typed record, else the guest bytes).
        let record = (control as u32).wrapping_sub(APPLIED_VOLUME);
        Some(FpuF32(read_volume_at(c, record, |v| {
            v.applied_volume.to_bits()
        })))
    };
    let path = FpuF32::from_i32(c.lw(field(config, CONFIG_PATH_LEVEL)) as i32);
    let level = base * scale * path;
    let level = control.map_or(level, |control| level * control);
    let master_address = global(c, MASTER_VOLUME_GP);
    level * FpuF32(c.lw(master_address) as u32)
}

pub fn update(c: &mut Cpu, song: u64, force: u64) -> Flow {
    if c.lw(field(song, SONG_REGISTERED)) == 0 {
        let player_address = global(c, MUSIC_PLAYER_GP);
        let player = c.lw(player_address);
        let loaded = legacy_call(c, MUSIC_IS_DATA_LOADED, &[player, force])?;
        let player_address = global(c, MUSIC_PLAYER_GP);
        let player = c.lw(player_address);
        if loaded != 0 {
            register_streams(c, song, player)?;
        }
        return Ok(());
    }

    let config = c.lw(field(song, SONG_CONFIG));
    let low_pass = c.lw(field(config, CONFIG_LOW_PASS));
    legacy_call(c, SONG_SET_LOW_PASS, &[song, low_pass])?;
    if c.lw(field(song, SONG_FADING_OUT)) != 0 || c.lw(field(song, SONG_VOLUME_ENABLED)) == 0 {
        return Ok(());
    }
    let control = c.lw(field(song, SONG_VOLUME_CONTROL));
    let level = stream_level(c, song, control);
    legacy_call(c, SND_LOCK, &[control])?;
    let handle = legacy_call(c, SONG_GET_STREAM_HANDLE, &[song])?;
    if (handle as i64) >= 0 {
        let volume = level
            .min(FpuF32(127.0f32.to_bits()))
            .max(FpuF32::ZERO)
            .to_i32() as i8 as i64 as u64;
        legacy_call(c, STREAM_SET_VOLUME, &[handle, volume])?;
        legacy_call(c, SND_UNLOCK, &[])?;
    } else {
        // The bltz delay slot copies even a negative, wide handle to a0.
        legacy_call(c, SND_UNLOCK, &[handle])?;
    }
    Ok(())
}

fn post_event_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let song = abi::arg64(c, 0);
    let event = abi::arg64(c, 1);
    let force = abi::arg64(c, 2);
    if post_event(c, song, event, force).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn update_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let song = abi::arg64(c, 0);
    let force = abi::arg64(c, 1);
    if update(c, song, force).is_ok() {
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_20c8, post_event_adapter, "SongInstance_PostEvent"),
    (0x002b_21e0, update_adapter, "SongInstance_Update"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f090;
    const MAGIC: u32 = 0x6e12_0017;
    const BASE: u32 = DATA + 0x140000;
    const CALL_COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const CALLBACK_MODE: u32 = BASE + 8;
    const OUTCOME: u32 = BASE + 12;
    const UNWIND_PC: u32 = BASE + 16;
    const CASE: u32 = BASE + 20;
    const FIXTURE_SEED: u32 = BASE + 24;
    const QUERY_RESULT: u32 = BASE + 0x20;
    const DATA_RESULT: u32 = BASE + 0x28;
    const STREAM_RESULT: u32 = BASE + 0x30;
    const TRACK_RESULT: u32 = BASE + 0x38;
    const EXPECTED_VOLUME: u32 = BASE + 0x40;
    const FORMAT_CALLS: u32 = BASE + 0x44;
    const TRACK_CALLS: u32 = BASE + 0x48;
    /// The volume control the fixture hands out: [`CONTROL`], or the music record's
    /// `appliedVolume` of the typed audio system at [`TYPED_AUDIO`].
    const CONTROL_ADDR: u32 = BASE + 0x4c;
    const RETURN_LANES: u32 = BASE + 0x100;
    const JOURNAL: u32 = BASE + 0x1000;
    const SONG: u32 = BASE + 0x2000;
    const CONFIG_ONE: u32 = BASE + 0x3000;
    const CONFIG_TWO: u32 = BASE + 0x4000;
    const CONFIG_THREE: u32 = BASE + 0x5000;
    const PLAYER_ONE: u32 = BASE + 0x6000;
    const PLAYER_TWO: u32 = BASE + 0x7000;
    const MAP_BUFFER: u32 = BASE + 0x8000;
    const CONTROL: u32 = BASE + 0x9000;
    const TEXT_JOURNAL: u32 = BASE + 0xa000;
    const TEST_GP: u32 = BASE + 0x10000;
    const TYPED_AUDIO: u32 = BASE + 0x20000;
    /// `&TYPED_AUDIO->mSoundVolume[1].appliedVolume`.
    const TYPED_CONTROL: u32 = TYPED_AUDIO + 0x62bc + 0x10 + APPLIED_VOLUME;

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
        assert!(index < 12, "bounded song-instance journal");
        c.bus.write32(CALL_COUNT, index + 1);
        let at = JOURNAL + index * 0x60;
        c.bus.write32(at, target);
        let mut hash = u64::from(target) ^ u64::from(index) << 32;
        for (i, &argument) in arguments.iter().enumerate() {
            // Only pointer identity is normalized, as in boundary(); the
            // buffer's complete contents are journaled by its consumer.
            let argument = if (difftest::SP - 0x4000..difftest::SP).contains(&(argument as u32)) {
                0x57ac_0000
            } else {
                argument
            };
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
            static $previous: AtomicUsize = AtomicUsize::new(0);

            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c, &$previous, $old);
                }
                let (arguments, index) = record(c, $target);
                ($body)(c, arguments, index);
            }
        };
    }

    gated_fake!(
        fake_path_post_event,
        PREV_PATH_POST_EVENT,
        PATH_POST_EVENT,
        ee::s14::f_003d16f0__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], u64::MAX);
            assert_eq!(arguments[1], arguments[1] as i16 as i64 as u64);
            if c.bus.read32(CALLBACK_MODE) != 0 {
                c.bus.write32(SONG + SONG_REGISTERED, 0);
                c.bus.write32(SONG + SONG_PENDING_EVENT, 0x1234_5678);
                c.bus.write32(SONG + SONG_SUPPRESS_EVENTS, 1);
            }
        }
    );

    fn write_text(c: &mut Cpu, address: u32, text: &[u8]) {
        for (index, &byte) in text.iter().enumerate() {
            c.bus.write8(address + index as u32, byte);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    fn read_text(c: &mut Cpu, address: u32) -> Vec<u8> {
        let mut text = Vec::new();
        for index in 0..100 {
            let byte = c.bus.read8(address.wrapping_add(index));
            if byte == 0 {
                return text;
            }
            text.push(byte);
        }
        panic!("bounded fixture string");
    }

    fn callback_config(c: &mut Cpu, normal: u32) -> u32 {
        if c.bus.read32(CASE) == 6 {
            SONG - 0x24
        } else {
            normal
        }
    }

    gated_fake!(
        fake_is_data_loaded,
        PREV_IS_DATA_LOADED,
        MUSIC_IS_DATA_LOADED,
        ee::s08::f_002b4aa0__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], sx(PLAYER_ONE));
            if c.bus.read32(CALLBACK_MODE) != 0 {
                c.bus.write32(TEST_GP + MUSIC_PLAYER_GP as u32, PLAYER_TWO);
                c.bus.write32(SONG + SONG_REGISTERED, 0x99);
            }
            c.g[V0][0] = c.bus.read64(QUERY_RESULT);
        }
    );

    gated_fake!(
        fake_get_data_buffer,
        PREV_GET_DATA_BUFFER,
        MUSIC_GET_DATA_BUFFER,
        ee::s08::f_002b4ae8__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let player = if c.bus.read32(CALLBACK_MODE) == 0 {
                PLAYER_ONE
            } else {
                PLAYER_TWO
            };
            assert_eq!(arguments[0], sx(player));
            assert_eq!(c.bus.read32(SONG + SONG_REGISTERED), 1);
            if c.bus.read32(CALLBACK_MODE) != 0 {
                let config = callback_config(c, CONFIG_TWO);
                c.bus.write32(SONG + SONG_CONFIG, config);
                write_text(c, SONG + SONG_PATH, b"buffer/");
            }
            c.g[V0][0] = c.bus.read64(DATA_RESULT);
        }
    );

    gated_fake!(
        fake_add_map,
        PREV_ADD_MAP,
        PATH_ADD_MAP,
        ee::s14::f_003d2350__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], c.bus.read64(DATA_RESULT));
            if c.bus.read32(CALLBACK_MODE) != 0 {
                let config = callback_config(c, CONFIG_THREE);
                c.bus.write32(SONG + SONG_CONFIG, config);
                write_text(c, SONG + SONG_PATH, b"map/");
            }
        }
    );

    gated_fake!(
        fake_sprintf,
        PREV_SPRINTF,
        SPRINTF,
        ee::s15::f_00417828__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[1], TRACK_NAME_FORMAT);
            assert_eq!(arguments[2], sx(SONG + SONG_PATH));
            let mut text = read_text(c, arguments[2] as u32);
            text.extend(read_text(c, arguments[3] as u32));
            assert!(text.len() < TRACK_NAME_BYTES as usize);
            // Write the whole actual external buffer, including its last
            // byte; its consumer captures it before the next callback.
            for index in 0..TRACK_NAME_BYTES {
                let byte = text.get(index as usize).copied().unwrap_or(0);
                c.bus.write8((arguments[0] as u32) + index, byte);
            }
            let index = c.bus.read32(FORMAT_CALLS);
            c.bus.write32(FORMAT_CALLS, index + 1);
            if c.bus.read32(CALLBACK_MODE) != 0 {
                let config = callback_config(c, CONFIG_TWO);
                c.bus.write32(SONG + SONG_CONFIG, config);
                c.bus.write32(SONG + SONG_STREAM_BUFFER, 0x8000_2400);
                c.bus.write32(SONG + SONG_OVERLAY_BUFFER, 0x8000_2800);
                write_text(c, SONG + SONG_PATH, b"formatted/");
            }
        }
    );

    gated_fake!(
        fake_add_track,
        PREV_ADD_TRACK,
        PATH_ADD_TRACK,
        ee::s14::f_003d25f0__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let index = c.bus.read32(TRACK_CALLS);
            assert!(index < 2);
            c.bus.write32(TRACK_CALLS, index + 1);
            assert_eq!(arguments[0], 0x1100_0001 + u64::from(index));
            assert_eq!(arguments[3], sx(SONG + SONG_PLAY_OPTIONS));
            assert_eq!(
                [arguments[2], arguments[4], arguments[5], arguments[7]],
                if index == 0 {
                    [500, 2, 150, 0x37000]
                } else {
                    [10, 1, 0, 0x6a400]
                }
            );
            for byte in 0..TRACK_NAME_BYTES {
                let value = c.bus.read8((arguments[1] as u32) + byte);
                c.bus
                    .write8(TEXT_JOURNAL + index * TRACK_NAME_BYTES + byte, value);
            }
            if c.bus.read32(CALLBACK_MODE) != 0 {
                let config = callback_config(c, CONFIG_THREE);
                c.bus.write32(SONG + SONG_CONFIG, config);
                if c.bus.read32(CASE) >= 3 {
                    c.bus.write32(SONG + SONG_PENDING_EVENT, 0x8000_8067);
                }
                write_text(c, SONG + SONG_PATH, b"track/");
            }
            let result = c.bus.read64(TRACK_RESULT);
            c.g[V0][0] = result ^ u64::from(index);
        }
    );

    gated_fake!(
        fake_song_post_event,
        PREV_SONG_POST_EVENT,
        SONG_POST_EVENT,
        ee::s08::f_002b20c8__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let seed = c.bus.read32(FIXTURE_SEED);
            assert_eq!(arguments[0], wide(seed, SONG));
            assert_eq!(arguments[2], 1);
            c.bus.write32(SONG + SONG_PENDING_EVENT, 0x1234_5678);
            c.bus.write32(SONG + SONG_SUPPRESS_EVENTS, 1);
        }
    );

    fn configure_volume(c: &mut Cpu, case: u32, config: u32) {
        c.bus.write32(SONG + SONG_CONFIG, config);
        c.bus.write32(SONG + SONG_FADING_OUT, u32::from(case == 8));
        c.bus
            .write32(SONG + SONG_VOLUME_ENABLED, u32::from(case != 9));
        let control = c.bus.read32(CONTROL_ADDR);
        c.bus.write32(
            SONG + SONG_VOLUME_CONTROL,
            if case & 1 == 0 { 0 } else { control },
        );
        c.bus.write8(
            SONG + SONG_BASE_VOLUME,
            if case == 13 { (-100i8) as u8 } else { 100 },
        );
        c.bus.write32(
            config + CONFIG_PATH_LEVEL,
            if case == 14 { 200 } else { 75 },
        );
    }

    gated_fake!(
        fake_set_low_pass,
        PREV_SET_LOW_PASS,
        SONG_SET_LOW_PASS,
        ee::s08::f_002b2160__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let seed = c.bus.read32(FIXTURE_SEED);
            assert_eq!(arguments[0], wide(seed, SONG));
            assert_eq!(arguments[1], sx(0x8000_9c42));
            if c.bus.read32(CALLBACK_MODE) != 0 {
                let case = c.bus.read32(CASE);
                configure_volume(c, case, CONFIG_THREE);
            }
        }
    );

    gated_fake!(
        fake_lock,
        PREV_LOCK,
        SND_LOCK,
        ee::s13::f_003b58a0__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let control = c.bus.read32(SONG + SONG_VOLUME_CONTROL);
            assert_eq!(arguments[0], sx(control));
            let base = c.bus.read8(SONG + SONG_BASE_VOLUME) as i8 as i32;
            let config = c.bus.read32(SONG + SONG_CONFIG);
            let path = c.bus.read32(config + CONFIG_PATH_LEVEL) as i32;
            let scale = c.bus.read32(TEST_GP.wrapping_add(if control == 0 {
                BASE_SCALE_GP
            } else {
                CONTROL_SCALE_GP
            } as u32));
            let mut level = FpuF32::from_i32(base) * FpuF32(scale) * FpuF32::from_i32(path);
            if control != 0 {
                let applied = read_volume_at(c, control.wrapping_sub(APPLIED_VOLUME), |v| {
                    v.applied_volume.to_bits()
                });
                level = level * FpuF32(applied);
            }
            let master = c.bus.read32(TEST_GP.wrapping_add(MASTER_VOLUME_GP as u32));
            let volume = (level * FpuF32(master))
                .min(FpuF32(127.0f32.to_bits()))
                .max(FpuF32::ZERO)
                .to_i32();
            c.bus.write32(EXPECTED_VOLUME, volume as u32);
            // These mutations happen after the original has captured its
            // level, so neither the stream query nor the setter may reread it.
            if c.bus.read32(CALLBACK_MODE) != 0 {
                c.bus.write8(SONG + SONG_BASE_VOLUME, 0);
                c.bus.write32(config + CONFIG_PATH_LEVEL, 0);
                c.bus.write32(CONTROL, 0);
                if c.bus.read32(CONTROL_ADDR) == TYPED_CONTROL {
                    difftest::store32(c, TYPED_CONTROL, 0);
                }
                c.bus.write32(TEST_GP + MASTER_VOLUME_GP as u32, 0);
            }
        }
    );

    gated_fake!(
        fake_get_stream,
        PREV_GET_STREAM,
        SONG_GET_STREAM_HANDLE,
        ee::s08::f_002b2488__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            let seed = c.bus.read32(FIXTURE_SEED);
            assert_eq!(arguments[0], wide(seed, SONG));
            c.g[V0][0] = c.bus.read64(STREAM_RESULT);
        }
    );

    gated_fake!(
        fake_stream_set_volume,
        PREV_STREAM_SET_VOLUME,
        STREAM_SET_VOLUME,
        ee::s13::f_003b7e70__generated,
        |c: &mut Cpu, arguments: [u64; 8], _index: u32| {
            assert_eq!(arguments[0], c.bus.read64(STREAM_RESULT));
            assert_eq!(arguments[1], sx(c.bus.read32(EXPECTED_VOLUME)));
        }
    );

    gated_fake!(
        fake_unlock,
        PREV_UNLOCK,
        SND_UNLOCK,
        ee::s13::f_003b58d8__generated,
        |_c: &mut Cpu, _arguments: [u64; 8], _index: u32| {}
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(CALLBACK_MODE, 0);
        c.bus.write32(OUTCOME, 0);
        c.bus.write32(UNWIND_PC, 0);
        c.bus.write32(FIXTURE_SEED, seed);
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003D16F0),
            fake_path_post_event,
            &PREV_PATH_POST_EVENT,
        );
        macro_rules! hook {
            ($module:ident, $slot:ident, $fake:ident, $previous:ident) => {
                fakes::hook(addr_of_mut!(ee::$module::$slot), $fake, &$previous);
            };
        }
        hook!(
            s08,
            OVERRIDE_002B4AA0,
            fake_is_data_loaded,
            PREV_IS_DATA_LOADED
        );
        hook!(
            s08,
            OVERRIDE_002B4AE8,
            fake_get_data_buffer,
            PREV_GET_DATA_BUFFER
        );
        hook!(s14, OVERRIDE_003D2350, fake_add_map, PREV_ADD_MAP);
        hook!(s15, OVERRIDE_00417828, fake_sprintf, PREV_SPRINTF);
        hook!(s14, OVERRIDE_003D25F0, fake_add_track, PREV_ADD_TRACK);
        hook!(
            s08,
            OVERRIDE_002B20C8,
            fake_song_post_event,
            PREV_SONG_POST_EVENT
        );
        hook!(s08, OVERRIDE_002B2160, fake_set_low_pass, PREV_SET_LOW_PASS);
        hook!(s13, OVERRIDE_003B58A0, fake_lock, PREV_LOCK);
        hook!(s08, OVERRIDE_002B2488, fake_get_stream, PREV_GET_STREAM);
        hook!(
            s13,
            OVERRIDE_003B7E70,
            fake_stream_set_volume,
            PREV_STREAM_SET_VOLUME
        );
        hook!(s13, OVERRIDE_003B58D8, fake_unlock, PREV_UNLOCK);
        c.g[A0][0] = wide(seed, SONG);
    }

    fn finish(c: &mut Cpu, return_address: u32, omit_pending_residue: bool) {
        for (index, reg) in [A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            // Update returns void: the pending-event a1 and config a3 are
            // dead in its real caller, not outputs to preserve on return.
            // Keep every external call journal and every unwind lane intact.
            if omit_pending_residue && c.pc == return_address && (reg == A1 || reg == A3) {
                continue;
            }
            c.bus.write64(RETURN_LANES + index as u32 * 8, c.g[reg][0]);
        }
        for index in 0..4 {
            c.bus
                .write32(RETURN_LANES + 0x40 + index as u32 * 4, c.f[12 + index]);
        }
        if c.pc == return_address {
            c.bus.write32(OUTCOME, 1);
        } else {
            c.bus.write32(OUTCOME, 2);
            c.bus.write32(UNWIND_PC, c.pc);
        }
    }

    fn old_post_event(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        ee::s08::f_002b20c8__generated(c);
        finish(c, return_address, false);
    }

    fn new_post_event(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        post_event_adapter(c);
        finish(c, return_address, false);
    }

    #[test]
    fn post_event_boundary() {
        // Suppressed/forced (including high-word-only force), loaded/unloaded,
        // pending/empty event, signed-short truncation, all opaque lanes,
        // callback mutation and unwind.
        fakes::boundary(old_post_event, new_post_event, 96, &|c, seed| {
            setup(c, seed, 0x002b_20c8);
            let case = seed % 16;
            let event =
                [0x8000_8042, 0x7fff, 0xffff_0000, 0x1234_ffff][(seed / 16 % 4) as usize] ^ case;
            c.g[A1][0] = wide(seed / 3, event);
            c.g[A2][0] = [0, 1, 0x1_0000_0000, u64::MAX][(case / 4) as usize];
            c.bus
                .write32(SONG + SONG_SUPPRESS_EVENTS, (case & 1) as u32);
            c.bus
                .write32(SONG + SONG_REGISTERED, ((case >> 1) & 1) as u32);
            c.bus.write32(
                SONG + SONG_PENDING_EVENT,
                if seed / 16 % 2 == 0 { u32::MAX } else { 42 },
            );
            c.bus.write32(CALLBACK_MODE, (seed / 32) & 1);
            if seed / 16 % 3 == 2 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    fn old_update(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        ee::s08::f_002b21e0__generated(c);
        finish(c, return_address, true);
    }

    fn new_update(c: &mut Cpu) {
        let return_address = c.g[RA][0] as u32;
        update_adapter(c);
        finish(c, return_address, true);
    }

    #[test]
    fn update_boundary() {
        // Loading false/true (including high-word-only answers), zero,
        // negative and positive overlay counts, queued/no event, handle-store
        // aliasing the overlay count, every callback's mutations, all eight
        // registration unwind sites; fading/disabled, controlled/uncontrolled
        // volume, low/high clamps, both signs of full-width stream handles,
        // all five volume-arm unwind sites, and every opaque integer/float lane.
        fakes::boundary(old_update, new_update, 160, &|c, seed| {
            setup(c, seed, 0x002b_21e0);
            let case = seed % 16;
            let phase = seed / 16;
            c.bus.write32(CASE, case);
            c.bus.write32(CALLBACK_MODE, u32::from(phase != 0));
            c.bus.write32(FORMAT_CALLS, 0);
            c.bus.write32(TRACK_CALLS, 0);
            if phase >= 2 {
                c.bus.write32(UNWIND_AT, phase - 2);
            }
            c.g[GP][0] = sx(TEST_GP);
            c.g[A1][0] = wide(seed / 3, 0x8042_2160 ^ seed);
            c.g[A2][0] = wide(seed / 5, 0x8242_21e0 ^ seed);
            c.g[A3][0] = wide(seed / 7, 0x8342_21e0 ^ seed);
            c.bus.write32(TEST_GP + MUSIC_PLAYER_GP as u32, PLAYER_ONE);
            c.bus.write32(
                TEST_GP.wrapping_add(CONTROL_SCALE_GP as u32),
                0.015625f32.to_bits(),
            );
            c.bus.write32(
                TEST_GP.wrapping_add(BASE_SCALE_GP as u32),
                0.01f32.to_bits(),
            );
            c.bus.write32(
                TEST_GP + MASTER_VOLUME_GP as u32,
                if case == 14 { 2.0f32 } else { 0.75f32 }.to_bits(),
            );
            c.bus.write32(CONTROL, 0.5f32.to_bits());
            // Alternate cases and phases: the control is the music record of a typed audio
            // system (its block wrong), reached through `gSSXAudio`.
            let typed = (seed / 16 + seed / 2) % 2 == 1;
            c.bus
                .write32(CONTROL_ADDR, if typed { TYPED_CONTROL } else { CONTROL });
            if typed {
                c.bus.write32(TYPED_CONTROL, 0.5f32.to_bits());
                c.bus.write32(
                    TEST_GP + ssx3_game_base::audio::GP_SSX_AUDIO as u32,
                    TYPED_AUDIO,
                );
            }
            c.bus.write32(SONG + SONG_CONFIG, CONFIG_ONE);
            c.bus.write32(SONG + SONG_REGISTERED, u32::from(case >= 8));
            c.bus.write32(SONG + SONG_HANDLE, u32::MAX);
            c.bus.write32(SONG + SONG_OVERLAY_HANDLE, u32::MAX);
            c.bus.write32(SONG + SONG_STREAM_BUFFER, MAP_BUFFER);
            c.bus
                .write32(SONG + SONG_OVERLAY_BUFFER, MAP_BUFFER + 0x100);
            c.bus.write32(
                SONG + SONG_PENDING_EVENT,
                if case >= 3 { 0x8000_1234 } else { u32::MAX },
            );
            write_text(c, SONG + SONG_PATH, b"original/");
            for config in [CONFIG_ONE, CONFIG_TWO, CONFIG_THREE] {
                write_text(c, config + CONFIG_MUSIC_DATA, b"main");
                write_text(c, config + CONFIG_BANK_DATA, b"overlay");
                c.bus.write32(
                    config + CONFIG_BANK_COUNT,
                    match case {
                        2 | 4 | 7 => 1,
                        5 => u32::MAX,
                        _ => 0,
                    },
                );
                c.bus.write32(config + CONFIG_LOW_PASS, 0x8000_9c42);
            }
            c.bus.write64(
                QUERY_RESULT,
                match case {
                    0 => 0,
                    1 => 0x1_0000_0000,
                    _ => 1,
                },
            );
            c.bus.write64(DATA_RESULT, wide(seed / 3, MAP_BUFFER));
            c.bus.write64(TRACK_RESULT, wide(seed / 5, 0x1234));
            c.bus.write64(
                STREAM_RESULT,
                match case {
                    10 => u64::MAX,
                    11 => 0x1234_5678_ffff_ffff,
                    12 => 0x1_0000_0000,
                    15 => 0xffff_ffff_0000_0001,
                    _ => 0,
                },
            );
            if case == 6 {
                // config->mNumBankData aliases song->mHandle. Its initially
                // negative value becomes positive only at the handle store.
                c.bus.write32(SONG + SONG_CONFIG, SONG - 0x24);
                write_text(c, SONG - 4, b"m");
                write_text(c, SONG + SONG_OVERLAY_HANDLE, b"o");
            }
            if case >= 8 {
                configure_volume(c, case, CONFIG_ONE);
                if phase != 0 {
                    // SetLowPass must be allowed to change both early-exit
                    // flags and every input of the later level calculation.
                    c.bus.write32(SONG + SONG_FADING_OUT, u32::from(case != 8));
                    c.bus
                        .write32(SONG + SONG_VOLUME_ENABLED, u32::from(case == 9));
                    c.bus.write8(SONG + SONG_BASE_VOLUME, 1);
                    c.bus.write32(SONG + SONG_VOLUME_CONTROL, 0);
                }
            }
            if typed {
                difftest::adopt_stale::<ssx3_game_base::audio::SsxAudio>(c, TYPED_AUDIO);
            }
        });
    }
}
