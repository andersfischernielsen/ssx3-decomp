//! `bankmonitor_3` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-3`): the music
//! player's loop-bank load, current-song getters/setters and song-data loader, the bank monitor's
//! parameter callback and instance creation, the speech stream/update helpers, the PATH platform
//! volume/lookup helpers, the PATH event queue service, the PATH track lookup and the SPCH part
//! table callback.
//!
//! The music player's, the speech system's and the bank monitor's own fields (`cMusicSys`,
//! `cSpeechSys`, `cBankMonitor`, `cSndPlayOpts` inside `cSSXAudio`) are typed
//! (`ssx3_game_base::audio::SsxAudio`). Song instances, bank monitor instances, the PATH platform
//! table, PATH players and the SPCH hook table stay in guest RAM at their addresses and layout
//! because other areas are still register-level; fields are accessed through named offsets. Calls to other
//! functions stay calls by address (SongInstance_GetDuckToLoops in this file, too), but for the
//! query [`bank_type`] and the formatting of a path, which run here.
//!
//! `MusicPlayer_LoadLoopBank` lends its callee the bank's path on the stack.
//! `BankMonitor_AddInstance` writes the 8-byte parameter pair through the old unaligned
//! `sdl`/`sdr` pair (`write_u64_unaligned`), and `PATH_ServiceQueues` keeps the old loop's
//! signed 64-bit comparisons and removal mode words (3 done, 1 timed out).
//!
//! Not reproduced on purpose: cycle charges, saved registers and other stack frames, event
//! delivery in the loops beyond the old `event_due` back-edge checks (native code charges no
//! cycles), the stale argument registers the old bodies leave behind for callees that do not read
//! them, the `v0` leftovers of void functions, and the dead stack copies
//! (`SPCH_NotifyPartCallback`'s 3-word event copy) and FPU residue (`f0` left at -1.0f by
//! `BankMonitor_AddInstance`, the `f1` of `SpeechInstance_IsStreamReady`).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::Unwound;
use crate::call::gcall;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::guest_call::{call_words, loop_head, put_text};
use crate::ps2f::FpuF32;
use crate::sound_state::{BankMonitorInstance, INSTANCE_SOURCE, member_fn_from_words};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, MUSIC_SYS, MemberFn, SPEECH_SYS, SsxAudio, read_audio, read_audio_base,
    with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::{read_player, read_request, with_player};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_sys::printf::Arg;
use ssx3_game_sys::speech::bank_type;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SONG_INSTANCE_PICK_RANDOM_LOOP: u32 = 0x002b_24c0;
const SND_BANK_LOAD_2: u32 = 0x0028_bd10;
const SND_LOCK: u32 = 0x003b_58a0;

// --- Guest data. -------------------------------------------------------------------------------

/// `MusicPlayer` (`cMusicSys`, typed: `ssx3_game_base::audio::SsxAudio`'s `music_*` fields): the
/// current song instance (`+0x408`), the playing flag (`+0x418`). The song
/// instance's fields used here: the base pointer (`+0`), the loop-name offset (`+0x34`), the
/// loop-load flag (`+0x38`), the loop count (`+0x40` of the first word's target), the duck count
/// (`+0x94`), the sed value (`+0x98`), the tag (`+0x58`), and its name at `+0x60`.
#[cfg(test)]
const MP_SONG: u32 = 0x408;
#[cfg(test)]
const MP_ACTIVE: u32 = 0x418;
const SONG_FIELD0: u32 = 0x0;
const SONG_LOOP_OFFSET: u32 = 0x34;
const SONG_LOOP_LOADED: u32 = 0x38;
const SONG_LOOP_COUNT: u32 = 0x40;
const SONG_NAME: u32 = 0x60;
const SONG_TAG: u32 = 0x58;
const SONG_FIELD50: u32 = 0x50;
const SONG_FIELD5C: u32 = 0x5c;
const SONG_DUCK_TO_LOOPS: u32 = 0x94;
const SONG_SED_VALUE: u32 = 0x98;
const SONG_SELECTED_TABLE: u32 = 0x4;
const SONG_SELECTED_SED: u32 = 0x98;
/// The format of a loop's path: the song's prefix and the loop's name (`"%s%s"`).
const LOOP_FORMAT: u32 = 0x004a_36e0;
/// The names of a song's loops in its configuration.
const CONFIG_LOOP_NAMES: u32 = 0x44;
const LOOP_NAME_SIZE: u32 = 0x20;

/// `BankMonitor` (typed: the `opts_*`, `bank_monitor_*` fields of `SsxAudio`; the offsets below
/// are for the fixtures and the out-of-range fallbacks): the current option slot (`+0x1c`), the inline source positions (`+0x24`), the
/// static-position flags (`+0x34`), the parameter callback table (`+0x3c`), the inline parameter
/// pairs (`+0x40`), the per-slot tables (`+0x60`..`+0x84`), the re-entry count (`+0x8dc`) and the
/// 64 instances of 0xc0 bytes (`+0x8ec`).
#[cfg(test)]
const BM_KIND: u32 = 0x1c;
const BM_SOURCES: u32 = 0x24;
#[cfg(test)]
const BM_TABLE_FADE: u32 = 0x34;
#[cfg(test)]
const BM_TABLE_SLOT: u32 = 0x3c;
const BM_PARAMS: u32 = 0x40;
#[cfg(test)]
const BM_TABLE_80: u32 = 0x60;
#[cfg(test)]
const BM_TABLE_84: u32 = 0x64;
#[cfg(test)]
const BM_TABLE_88: u32 = 0x68;
#[cfg(test)]
const BM_TABLE_8C: u32 = 0x6c;
#[cfg(test)]
const BM_TABLE_94: u32 = 0x74;
#[cfg(test)]
const BM_TABLE_98: u32 = 0x78;
#[cfg(test)]
const BM_TABLE_9C: u32 = 0x7c;
#[cfg(test)]
const BM_TABLE_A0: u32 = 0x80;
#[cfg(test)]
const BM_TABLE_A4: u32 = 0x84;
#[cfg(test)]
const BM_ADD_COUNT: u32 = 0x8dc;
#[cfg(test)]
const BM_INSTANCES: u32 = 0x8ec;
const BM_INSTANCE_SIZE: u32 = 0xc0;

/// A `BankMonitor` instance's close state (`+0x58`), for the fixtures.
#[cfg(test)]
const BMI_CLOSE_LOCKED: u32 = 0x58;
const MINUS_ONE_F32: u32 = 0xbf80_0000;

/// `SPCHI_hooks` callback slot at `0x450000 - 0x70 + 8`.
const SPCH_HOOKS_B040_CB: u32 = 0x0044_ff98;

/// `PATH_PlatTrack` tables: the player pointers at `0x4d3e98` (the players and their requests are
/// `ssx3_game_base::pathfinder::PathPlayer`/`PathRequest`; the offsets below are the fixtures'),
/// the 24 path-player slots at `0x517610` (0x928 bytes each, class mask `+0x30`, loaded word
/// `+0x34`, voices `+0x58`), and the selected PATH player (`+0xbe0` state pointer, `+0xbc8` tick,
/// queues `+0xdc`, queue count `+0x91c`).
const PLAT_PLAYERS: u32 = 0x004d_3e98;
#[cfg(test)]
const PLAT_HANDLE: u32 = 0x0;
#[cfg(test)]
const PLAT_PENDING: u32 = 0x8;
#[cfg(test)]
const PLAT_CURRENT: u32 = 0xc;
#[cfg(test)]
const PLAT_IS_SOUND: u32 = 0x64;
#[cfg(test)]
const PLAT_DIRTY: u32 = 0x65;
#[cfg(test)]
const PLAT_SOUND: u32 = 0x6c;
#[cfg(test)]
const PLAT_MON_VALUE: u32 = 0x54;
#[cfg(test)]
const PLAT_MON_STALE: u32 = 0x65;
#[cfg(test)]
const PLAT_MON_SUB_COUNT: u32 = 0x66;
#[cfg(test)]
const PLAT_MON_SUBS: u32 = 0x6c;
const PLAT_SUB_SIZE: u32 = 0xc;
#[cfg(test)]
const PLAT_SUB_HANDLE: u32 = 0x4;
#[cfg(test)]
const PLAT_SUB_VALUE: u32 = 0x8;
#[cfg(test)]
const AUDIO_ENABLED: u32 = 0x6280;

const PATH_SLOTS: u32 = 0x0051_7610;
const PATH_SLOT_SIZE: u32 = 0x928;
const PATH_SLOT_MASK: u32 = 0x30;
const PATH_SLOT_LOADED: u32 = 0x34;
const PATH_SLOT_VOICES: u32 = 0x58;
const PATH_TICK: u32 = 0x0045_0000 - 0xbc8;
const PATH_SELECTED: u32 = 0x0045_0000 - 0xbe0;
const PATH_QUEUES: u32 = 0xdc;
const PATH_QUEUE_COUNT: u32 = 0x91c;
const PATH_QUEUE_START: u32 = 0x0;
const PATH_QUEUE_LIFETIME: u32 = 0x4;
const PATH_QUEUE_INDICES: u32 = 0xc;
const PATH_MAX_QUEUES: i64 = 16;
const PATH_SERVICE_HEAD_NEXT: u32 = 0x003d_1f1c;
const PATH_SERVICE_HEAD_QUEUE: u32 = 0x003d_1ec0;
const PATH_SERVICE_ENTRY: u32 = 0x003d_1e80;
const PATH_SERVICE_END: u32 = 0x003d_1f80;

/// Speech system: the instance array at `+4`; a speech instance's stream slot at `+4`; the global
/// speech-system pointer at `gp + 0x6c4`, whose first word is its `_vb$10cStreamSys`
/// (`SsxAudio::SPEECH_SYS_VBASE`, read through `vbase`): the stream array. A stream in state 1
/// with less than 500 ms left is ready.
#[cfg(test)]
const SPEECH_INSTANCES: u32 = 0x4;
const SPEECH_STREAM_SLOT: u32 = 0x4;
const SPEECH_GP: u32 = 0x6c4;
const READY_REMAINING: i64 = 500;

/// SPCH bank data layout (`data`): byte 6 selects the event-table offset, byte 7 low nibble is the
/// event count; `variantOffsets[idx]` is a u16 at `+0xc`; an event is 3 bytes (id, argument index,
/// type); a track has its entry count in byte 4 and entry offsets in bytes 8.. .
const SPCH_BANK_TAG_OFFSET: u32 = 6;
const SPCH_BANK_COUNT: u32 = 7;
const SPCH_BANK_VARIANTS: u32 = 0xc;
const SPCH_EVENT_SIZE: u32 = 3;
const SPCH_TRACK_COUNT: u32 = 4;
const SPCH_TRACK_ENTRIES: u32 = 8;
const SPCH_ENTRY_ARG: u32 = 2;
const SPCH_ENTRY_CONDS: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// A field of the audio system's music base (`this` is the `cMusicSys` base, the music player).
fn music<R>(c: &mut Cpu, this: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, this, MUSIC_SYS, f)
}

/// `mSongInstance`: the music player's current song instance, 0 for none.
fn song_instance(c: &mut Cpu, this: u32) -> u32 {
    music(c, this, |a| a.music_song_instance)
}

/// `mSongPlaying`: whether the music player is active.
fn song_playing(c: &mut Cpu, this: u32) -> bool {
    music(c, this, |a| a.music_song_playing != 0)
}

/// A field of the audio system's bank monitor (`this` is the `cBankMonitor` base).
fn monitor<R>(c: &mut Cpu, this: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, this, BANK_MONITOR, f)
}

/// `mInst`: the sound type the monitor is working on.
fn monitor_kind(c: &mut Cpu, this: u32) -> u32 {
    monitor(c, this, |a| a.opts_inst as u32)
}

/// `table[kind]` word of the table that `field` of the monitor's play options points to (the
/// kind is re-read each time). The table can be a part of a typed object: it is read through a
/// window.
fn kind_word(c: &mut Cpu, this: u32, field: fn(&SsxAudio) -> u32) -> u32 {
    let kind = monitor_kind(c, this);
    let base = monitor(c, this, field);
    let at = base.wrapping_add(kind.wrapping_shl(2));
    c.peek_at(&[at], |c| rd32(c, at))
}

/// `mPosition[kind]`: the source position of sound type `kind`.
fn monitor_source(c: &mut Cpu, this: u32, kind: u32) -> u32 {
    match monitor(c, this, |a| a.opts_position.get(kind as usize).copied()) {
        Some(source) => source,
        None => rd32(
            c,
            this.wrapping_add(BM_SOURCES)
                .wrapping_add(kind.wrapping_shl(2)),
        ),
    }
}

/// `mCallback[kind]`, the 8 bytes at `this + 0x40 + kind * 8` (past the typed table: the guest
/// words).
fn monitor_callback(c: &mut Cpu, this: u32, kind: u32) -> MemberFn {
    let typed = monitor(c, this, |a| a.opts_callback.get(kind as usize).copied());
    typed.unwrap_or_else(|| {
        let pair = this.wrapping_add(kind.wrapping_shl(3));
        let lo = c.lwu(pair.wrapping_add(BM_PARAMS)) as u32;
        let hi = c.lwu(pair.wrapping_add(BM_PARAMS + 4)) as u32;
        member_fn_from_words(lo, hi)
    })
}

// --- Music player / song instance leaves and calls. --------------------------------------------

/// `void MusicPlayer_LoadLoopBank(MusicPlayer* self)` (0x2b43d8): if the current song has loops,
/// pick one at random and start loading its sound bank.
pub fn music_player_load_loop_bank(c: &mut Cpu, this: u32) -> R<()> {
    const LOAD_ID: u64 = 0x100;
    let song = song_instance(c, this);
    if song == 0 {
        return Ok(());
    }
    let config = rd32(c, song.wrapping_add(SONG_FIELD0));
    let loops = rd32(c, config.wrapping_add(SONG_LOOP_COUNT));
    let bank = c.lw(song.wrapping_add(SONG_LOOP_OFFSET));
    if loops == 0 {
        return Ok(());
    }
    let index = call_words(c, SONG_INSTANCE_PICK_RANDOM_LOOP, &[u64::from(song)])? as u32;
    let song = song_instance(c, this);
    let config = rd32(c, song.wrapping_add(SONG_FIELD0));
    let name = config
        .wrapping_add(CONFIG_LOOP_NAMES)
        .wrapping_add(index.wrapping_mul(LOOP_NAME_SIZE));
    // The bank's path, which `SndBankMan_LoadBank` reads: the old frame's 0x100-byte buffer.
    lend(c, LOOP_PATH_SIZE, |c, path| {
        let parts = [song.wrapping_add(SONG_NAME), name];
        put_text(c, path, LOOP_FORMAT, &parts.map(Arg::GuestStr));
        // `cMusicSys::_vb$10cStreamSys`, then the stream system's `_vb$12cBankManager`.
        let root = vbase(c, this);
        let monitor = sx(vbase(c, root));
        call_words(c, SND_BANK_LOAD_2, &[monitor, bank, sx(path), LOAD_ID])
    })?;
    let song = song_instance(c, this);
    wr32(c, song.wrapping_add(SONG_LOOP_LOADED), 1);
    Ok(())
}

/// The path buffer of [`music_player_load_loop_bank`].
const LOOP_PATH_SIZE: u32 = 0x100;

/// `int MusicPlayer_SetSongField50(MusicPlayer* self)` (0x2b46d0): sets the current song's
/// `+0x50` word to 1 when there is one; returns 1.
pub fn music_player_set_song_field50(c: &mut Cpu, this: u32) -> u32 {
    let song = song_instance(c, this);
    if song != 0 {
        wr32(c, song.wrapping_add(SONG_FIELD50), 1);
    }
    1
}

/// `int MusicPlayer_AreLoopsActive(MusicPlayer* this)` (0x2b46e8): the flag at `+0x4c` of the
/// active stream, or 0 when there is none.
pub fn music_player_are_loops_active(c: &mut Cpu, this: u32) -> u32 {
    let stream = song_instance(c, this);
    if stream == 0 {
        0
    } else {
        rd32(c, stream.wrapping_add(0x4c))
    }
}

/// `int SongInstance_GetDuckToLoops(SongInstance* s)` (0x2b4868): read `+0x94` of the owning song.
pub fn song_instance_get_duck_to_loops(c: &mut Cpu, this: u32) -> u32 {
    let owner = rd32(c, this);
    rd32(c, owner.wrapping_add(SONG_DUCK_TO_LOOPS))
}

/// `int MusicPlayer_GetDuckToLoops(MusicPlayer* self)` (0x2b4878): 1 while no song is playing or
/// the instance is missing, else the song's own duck-to-loops value.
pub fn music_player_get_duck_to_loops(c: &mut Cpu, this: u32) -> R<u32> {
    if !song_playing(c, this) {
        return Ok(1);
    }
    let song = song_instance(c, this);
    if song == 0 {
        return Ok(1);
    }
    call_song_instance_get_duck_to_loops(c, song)
}

/// `int SongInstance_GetSedValue(SongInstance* s)` (0x2b48b8): read `+0x98` of the owning song.
pub fn song_instance_get_sed_value(c: &mut Cpu, this: u32) -> u32 {
    let owner = rd32(c, this);
    rd32(c, owner.wrapping_add(SONG_SED_VALUE))
}

/// `int MusicPlayer_GetSelectedSongSedValue(MusicPlayer* mp)` (0x2b4908): the sed value of the
/// currently selected song.
pub fn music_player_get_selected_song_sed_value(c: &mut Cpu, this: u32) -> u32 {
    let index = music(c, this, |a| a.music_current_song_num) as u32;
    let typed = music(c, this, |a| {
        a.music_song_config.get(index as usize).copied()
    });
    // An index past the table reads the words after it (or the virtual-base pointer before it).
    let song = typed.unwrap_or_else(|| {
        let at = this
            .wrapping_add(index.wrapping_shl(2))
            .wrapping_add(SONG_SELECTED_TABLE);
        rd32(c, at)
    });
    rd32(c, song.wrapping_add(SONG_SELECTED_SED))
}

/// `float MusicPlayer_GetMsToNextBeat(MusicPlayer* self)` (0x2b4920): milliseconds to the next
/// beat of the playing song, 0 while idle.
pub fn music_player_get_ms_to_next_beat(c: &mut Cpu, this: u32) -> R<u32> {
    if !song_playing(c, this) {
        return Ok(0);
    }
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, SND_LOCK, [this])?;
    let song = song_instance(c, this);
    crate::bankmonitor_2::call_song_instance_get_ms_to_next_beat(c, song)?;
    let value = c.f[0];
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(value)
}

/// `void MusicPlayer_SetSongTag(MusicPlayer* this, int tag)` (0x2b49c0): store `tag` at `+0x58`
/// of the current song, when the player has one and is active.
pub fn music_player_set_song_tag(c: &mut Cpu, this: u32, tag: u32) {
    if song_playing(c, this) {
        let song = song_instance(c, this);
        if song != 0 {
            wr32(c, song.wrapping_add(SONG_TAG), tag);
        }
    }
}

/// `int MusicPlayer_GetSongTag(MusicPlayer* self)` (0x2b49e0): the current song's tag, or -1 while
/// the player holds no tagged song.
pub fn music_player_get_song_tag(c: &mut Cpu, this: u32) -> u32 {
    if song_playing(c, this) {
        let song = song_instance(c, this);
        if song != 0 {
            return rd32(c, song.wrapping_add(SONG_TAG));
        }
    }
    u32::MAX
}

/// `void MusicPlayer_SetSongField5c(MusicPlayer* this, int value)` (0x2b4a08): store `value` at
/// `+0x5c` of the current song, when there is one.
pub fn music_player_set_song_field5c(c: &mut Cpu, this: u32, value: u32) {
    let song = song_instance(c, this);
    if song != 0 {
        wr32(c, song.wrapping_add(SONG_FIELD5C), value);
    }
}

/// `void MusicPlayer_LoadSongData(MusicPlayer* m, void* file, int mode)` (0x2b4a20): cancel any
/// pending load, then load the buffer either through the async file handle (mode 0) or directly
/// into the engine file.
pub fn music_player_load_song_data(c: &mut Cpu, this: u32, file: u32, mode: u64) -> R<()> {
    let handle = music(c, this, |a| a.music_mpf_file_handle);
    if handle != 0 {
        ssx3_game_fe::feasyncfile_3::call_async_file_cancel_a(c, handle)?;
        let handle = music(c, this, |a| a.music_mpf_file_handle);
        ssx3_game_sys::ea_stream_file::call_get_result(c, handle, 0, 0)?;
    }
    let size_field = music(c, this, |a| a.music_mpf_file);
    if mode == 0 {
        let handle =
            ssx3_game_fe::feasyncfile_3::call_async_file_load_into_a(c, file, size_field, 0x6400)?;
        with_audio_base(c, this, MUSIC_SYS, |a| a.music_mpf_file_handle = handle);
    } else {
        ssx3_game_sys::eafile::call_adapt_load_file_into_ex(c, file, size_field, 0x6400)?;
    }
    Ok(())
}

/// `int MusicPlayer_IsSongDataLoaded(MusicPlayer* self, int force)` (0x2b4aa0): true when forced or
/// the async handle's result is 1.
pub fn music_player_is_song_data_loaded(c: &mut Cpu, this: u32, force: u64) -> R<u32> {
    if force != 0 {
        return Ok(1);
    }
    let handle = music(c, this, |a| a.music_mpf_file_handle);
    if handle == 0 {
        return Ok(0);
    }
    ssx3_game_sys::ea_stream_file::call_is_done(c, handle)?;
    let result = c.g[V0][0];
    Ok((result == 1) as u32)
}

/// `bool MusicPlayer_IsCurrentSongEnabled(MusicPlayer* mp)` (0x2b4af0): whether the bit for the
/// current song is set in the 64-bit enable mask at `+0x3f8`.
pub fn music_player_is_current_song_enabled(c: &mut Cpu, this: u32) -> u32 {
    let (bit, mask) = music(c, this, |a| {
        (a.music_current_song_num as u32, a.music_active_map)
    });
    ((mask >> (bit & 63)) & 1) as u32
}

/// `void BankMonitor_SetParamCallback(BankMonitor* m, void* cb, ...)` (0x2b9ce0): store `cb`
/// unaligned at `m + (*(m+0x1c) << 3) + 0x40`.
pub fn bank_monitor_set_param_callback(c: &mut Cpu, this: u32, callback: u64) {
    let kind = monitor_kind(c, this);
    let typed = with_audio_base(c, this, BANK_MONITOR, |a| {
        a.opts_callback.get_mut(kind as usize).map(|m| {
            m.delta = callback as u16 as i16;
            m.index = (callback >> 16) as u16 as i16;
            m.pfn = (callback >> 32) as u32;
        })
    });
    if typed.is_none() {
        let dest = this
            .wrapping_add(kind.wrapping_shl(3))
            .wrapping_add(BM_PARAMS);
        Addr(dest).write_u64_unaligned(c, callback);
    }
}

// --- SPCH part callback. -----------------------------------------------------------------------

/// `void SPCH_NotifyPartCallback(void* key, SPCH_Bank* data, int idx, void* values)` (0x3db040): for
/// each event of kind 0 or 3 of the bank at `data` whose argument the variant `idx` uses, calls the
/// speech hook with the key, the event's id, the argument's value and the type of the key's bank.
///
/// Without such a bank the game passes on what its stack held there; here the type is 0.
pub fn spch_notify_part_callback(c: &mut Cpu, key: u64, data: u32, idx: u32, values: u32) -> R<()> {
    if rd32(c, SPCH_HOOKS_B040_CB) == 0 {
        return Ok(());
    }
    let bank = bank_type(c, key as u32).unwrap_or(0);
    let tag = c.lbu(data.wrapping_add(SPCH_BANK_TAG_OFFSET)) as u32;
    let count = c.lbu(data.wrapping_add(SPCH_BANK_COUNT)) as u32 & 0xf;
    let variant = data
        .wrapping_add(SPCH_BANK_VARIANTS)
        .wrapping_add(idx.wrapping_shl(1));
    let track = data.wrapping_add((c.lhu(variant) as u32) << 2);
    let events = data
        .wrapping_add(SPCH_BANK_VARIANTS)
        .wrapping_add((2 * tag + 3) & 0x3fc);
    for i in 0..count {
        let event = events.wrapping_add(i * SPCH_EVENT_SIZE);
        let id = c.lbu(event);
        let argument = c.lbu(event.wrapping_add(1)) as u32;
        let kind = c.lbu(event.wrapping_add(2));
        if matches!(kind, 0 | 3) && track_uses(c, track, argument) {
            let hook = rd32(c, SPCH_HOOKS_B040_CB);
            let value = c.lw(values.wrapping_add(argument << 2));
            call_words(c, hook, &[key, id, value, bank.into()])?;
        }
        if i + 1 < count {
            loop_head(c, 0x003d_b0d0);
        }
    }
    Ok(())
}

/// Whether an entry of the track at `track` is for `argument` or has it in one of its four
/// conditions. The game looks on after such a condition, but not after an entry for the argument.
fn track_uses(c: &mut Cpu, track: u32, argument: u32) -> bool {
    let entries = c.lbu(track.wrapping_add(SPCH_TRACK_COUNT)) as u32 >> 2;
    let mut found = false;
    for k in 0..entries {
        let offset = c.lbu(track.wrapping_add(SPCH_TRACK_ENTRIES + k)) as u32;
        let entry = track.wrapping_add(offset << 2);
        if c.lbu(entry.wrapping_add(SPCH_ENTRY_ARG)) as u32 == argument {
            return true;
        }
        if k > 0 {
            loop_head(c, 0x003d_b150);
        }
        for i in 0..4 {
            if c.lbu(entry.wrapping_add(SPCH_ENTRY_CONDS + i)) as u32 == argument {
                found = true;
                break;
            }
            if i > 0 {
                loop_head(c, 0x003d_b160);
            }
        }
    }
    found
}

// --- PATH platforms. ---------------------------------------------------------------------------

/// `int PATH_PlatSetVolume(int path, int volume)` (0x2af6c0): set the volume of a playing
/// path-music stream. Returns 0 when audio is off, -8 when another change is pending, else clears
/// the pending volume and (when the volume differs and both are non-negative) sets it under the
/// sound lock.
pub fn path_plat_set_volume(c: &mut Cpu, path: u32, volume: u64) -> R<u32> {
    let slot_addr = path.wrapping_shl(2).wrapping_add(PLAT_PLAYERS);
    let player = rd32(c, slot_addr);
    crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    let audio = c.g[V0][0] as u32;
    if read_audio(c, audio, |a| a.pathfinder_can_change_volume) == 0 {
        return Ok(0);
    }
    if read_player(c, player, |p| p.dirty) != 0 {
        crate::bankmonitor::call_path_plat_refresh_status(c, 0)?;
    }
    let (pending, current) = read_player(c, player, |p| (sx(p.pending), sx(p.volume)));
    if (pending as i64) >= 0 && pending != current {
        return Ok(0xffff_fff8);
    }
    with_player(c, player, |p| p.pending = u32::MAX);
    if current == volume {
        return Ok(0);
    }
    if (volume as i64) < 0 {
        return Ok(0);
    }
    if (current as i64) < 0 {
        return Ok(0);
    }
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    if read_player(c, player, |p| p.is_bank) != 0 {
        let first = read_player(c, player, |p| p.requests);
        let handle = read_request(c, first, |r| r.handle);
        ssx3_game_sys::snd::call_set_volume(c, handle, volume as u32)?;
    } else {
        let stream = read_player(c, player, |p| p.handle);
        ssx3_game_sys::sndstrm::call_adapt_set_volume(c, stream, volume as u32)?;
    }
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    with_player(c, player, |p| p.volume = volume as u32);
    Ok(0)
}

// --- Speech. -----------------------------------------------------------------------------------

/// `mSpeechInstance`: the speech system's array of its two speech instances.
fn speech_instances(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, SPEECH_SYS, |a| a.speech_instance)
}

/// `int SpeechInstance_IsStreamReady(SpeechInstance* this)` (0x2b0290): 1 when the stream slot is
/// idle (state 0); for state 1, 1 when playing with less than 500 ms left; 0 otherwise.
pub fn speech_instance_is_stream_ready(c: &mut Cpu, this: u32) -> R<u32> {
    let speech = rd32(c, gp(c, SPEECH_GP));
    let array = vbase(c, speech);
    let slot = rd32(c, this.wrapping_add(SPEECH_STREAM_SLOT));
    crate::streamsys::call_stream_array_get_state(c, array, slot)?;
    let state = c.g[V0][0];
    if state == 0 {
        return Ok(1);
    }
    if state != 1 {
        return Ok(0);
    }
    let speech = rd32(c, gp(c, SPEECH_GP));
    let array = vbase(c, speech);
    let slot = rd32(c, this.wrapping_add(SPEECH_STREAM_SLOT));
    crate::streamsys::call_stream_array_is_playing(c, array, slot)?;
    let playing = c.g[V0][0];
    let speech = rd32(c, gp(c, SPEECH_GP));
    if playing == 0 {
        return Ok(0);
    }
    let array = vbase(c, speech);
    let slot = rd32(c, this.wrapping_add(SPEECH_STREAM_SLOT));
    crate::streamsys::call_stream_array_get_time_remaining(c, array, slot)?;
    let remaining = FpuF32(c.f[0]).to_i32() as i64;
    Ok((remaining < READY_REMAINING) as u32)
}

/// `void SpeechSystem_Update(SpeechSystem* self)` (0x2b0c78): update both speech instances (empty
/// slots skipped), then tick the event contexts.
pub fn speech_system_update(c: &mut Cpu, this: u32) -> R<()> {
    let mut instances = speech_instances(c, this);
    let mut i: i64 = 0;
    loop {
        let slot_addr = (i as u32).wrapping_shl(2).wrapping_add(instances);
        let instance = rd32(c, slot_addr);
        if instance != 0 {
            crate::audio_update::call_speech_instance_update(c, instance, i as u32)?;
        }
        i = (i as u32).wrapping_add(1) as i32 as i64;
        if i < 2 {
            instances = speech_instances(c, this);
            if event_due(c) {
                deliver_event_here(c, 0x002b_0c98);
            }
        } else {
            crate::bankmonitor_2::call_speech_system_tick_event_contexts(c, this)?;
            return Ok(());
        }
    }
}

// --- PATH event service and lookup. ------------------------------------------------------------

/// `int PATH_ServiceQueues()` (0x3d1e80): run every queue of the selected PATH player: done or
/// expired queues are removed (with mode 3/1), the rest serviced; slots past the count are
/// cleared. Returns the number of actions run.
pub fn path_service_queues(c: &mut Cpu) -> R<u32> {
    let mut index: i64 = 0;
    let mut actions: u32 = 0;
    loop {
        let state = rd32(c, PATH_SELECTED);
        if index >= PATH_MAX_QUEUES {
            break;
        }
        let count = c.lw(state.wrapping_add(PATH_QUEUE_COUNT)) as i64;
        let live = index < count;
        let slot = state.wrapping_add((index as u32).wrapping_shl(2));
        if !live {
            wr32(c, slot.wrapping_add(PATH_QUEUES), 0);
            if event_due(c) {
                deliver_event_here(c, PATH_SERVICE_HEAD_NEXT);
            }
            index = ((index as u32).wrapping_add(1) as i32) as i64;
            continue;
        }
        let head = rd32(c, slot.wrapping_add(PATH_QUEUES));
        if head == 0 {
            break;
        }
        let indices = rd32(c, head.wrapping_add(PATH_QUEUE_INDICES));
        if event_due(c) {
            deliver_event_here(c, PATH_SERVICE_HEAD_QUEUE);
        }
        let lifetime = c.lw(head.wrapping_add(PATH_QUEUE_LIFETIME));
        let end = ((indices >> 16) & 0x3f) as i64;
        let next = ((indices >> 22) & 0x3f) as i64;
        let mut remove: u32 = 3;
        if next < end {
            remove = 0;
        }
        if lifetime != 0 {
            let start = rd32(c, head.wrapping_add(PATH_QUEUE_START));
            let lifetime32 = lifetime as u32;
            let expiry = sx(start.wrapping_add(lifetime32));
            let now = c.lw(PATH_TICK);
            if expiry < now {
                remove = 1;
            }
        }
        if remove != 0 {
            crate::bankmonitor_10::call_path_remove_event(c, index as u32, remove)?;
            index = ((index as u32).wrapping_sub(1) as i32) as i64;
        } else {
            let added = crate::bankmonitor_10::call_path_service_queue(c, index as u32)?;
            actions = actions.wrapping_add(added);
        }
        index = ((index as u32).wrapping_add(1) as i32) as i64;
    }
    Ok(actions)
}

/// `PATHTrack* PATH_FindTrack(u32 id)` (0x3d5290): the first loaded slot whose class mask shares
/// the id's top and group nibbles, then the track of the lowest set bit among the id's low 24
/// bits; 0 when none.
pub fn path_find_track(c: &mut Cpu, id: u64) -> u32 {
    let hi = id & 0xffff_ffff_f000_0000u64;
    let mid = id & 0x0f00_0000u64;
    let voice_bits = (id & 0x00ff_ffff) as u32;
    let mut offset: u32 = 0;
    for slot_no in 0..4u32 {
        let base = PATH_SLOTS.wrapping_add(offset);
        let loaded = c.lw(base.wrapping_add(PATH_SLOT_LOADED));
        let mask = c.lw(base.wrapping_add(PATH_SLOT_MASK));
        if loaded != 0 && (mask & hi) != 0 && (mask & mid) != 0 {
            let mut bit: u32 = 0;
            while bit < 24 {
                if ((voice_bits >> bit) & 1) != 0 {
                    let track = base
                        .wrapping_add(PATH_SLOT_VOICES)
                        .wrapping_add(bit.wrapping_shl(2));
                    return c.lw(track) as u32;
                }
                bit += 1;
                if bit < 24 && event_due(c) {
                    deliver_event_here(c, 0x003d_52f0);
                }
            }
        }
        offset = offset.wrapping_add(PATH_SLOT_SIZE);
        if slot_no + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_52c8);
        }
    }
    0
}

// --- Bank monitor instance creation. -----------------------------------------------------------

/// `BankMonitorInstance* BankMonitor_AddInstance(BankMonitor* self, int id, int volume, int type)`
/// (0x2acfe0): take a free instance, reset it and fill it from the monitor's per-sound-type
/// tables, then measure its distance when it has a source. With no free slot it prints a warning
/// and stops the handle (`SNDstop` for type 1, `SNDseqstop` for type 2); returns the instance or 0.
pub fn bank_monitor_add_instance(
    c: &mut Cpu,
    this: u32,
    id: u64,
    volume: u32,
    kind: u64,
) -> R<u32> {
    let count_arg = with_audio_base(c, this, BANK_MONITOR, |a| {
        a.bank_monitor_re_entry = a.bank_monitor_re_entry.wrapping_add(1);
        a.bank_monitor_re_entry as u32
    });
    crate::bankmonitor_4::call_bank_monitor_find_free_instance(c, this, count_arg)?;
    let free_full = c.g[V0][0];
    let mut instance = 0u32;
    if (free_full as i64) < 0 {
        ssx3_game_bx::seg_1ba100::call_audio_debug_printf(c)?;
        if kind == 1 {
            ssx3_game_sys::snd_handles::call_stop(c, id as u32)?;
        } else if kind == 2 {
            ssx3_game_sys::ealib::call_adapt_midi_stop(c, id as u32)?;
        }
    } else {
        let instances = monitor(c, this, |a| a.bank_monitor_instance);
        let inst = instances.wrapping_add((free_full as u32).wrapping_mul(BM_INSTANCE_SIZE));
        instance = inst;
        crate::streamsys::call_bank_monitor_instance_reset(c, inst)?;
        type Inst = BankMonitorInstance;
        c.object::<Inst>(inst).kind = kind as u32;
        c.object::<Inst>(inst).handle = id as u32;
        let slot = kind_word(c, this, |a| a.opts_vol_control);
        c.object::<Inst>(inst).volume = volume;
        c.object::<Inst>(inst).gain_ptr = slot;
        let kind_ix = monitor_kind(c, this);
        let source = monitor_source(c, this, kind_ix);
        c.object::<Inst>(inst).position = source;
        let kind_ix = monitor_kind(c, this);
        let callback = monitor_callback(c, this, kind_ix);
        c.object::<Inst>(inst).callback = callback;
        let w = kind_word(c, this, |a| a.opts_ptr);
        c.object::<Inst>(inst).owner = w;
        let w = kind_word(c, this, |a| a.opts_viewport);
        c.object::<Inst>(inst).player = w;
        let fade = kind_word(c, this, |a| a.opts_pos_static);
        if fade != 0 {
            let source = c.read_object::<Inst, _>(inst, |i| i.position);
            // The source is a position the caller keeps, often a rider's own: read it
            // through `peek_at`, since it may live inside a typed object.
            let quad = c.peek_at(&[source], |c| c.bus.read128(source));
            let words: [u32; 4] = std::array::from_fn(|i| (quad >> (32 * i)) as u32);
            let copy = c.object::<Inst>(inst);
            copy.source = words;
            copy.position = inst.wrapping_add(INSTANCE_SOURCE);
        }
        let locked = c.read_object::<Inst, _>(inst, |i| i.locked);
        let f1 = kind_word(c, this, |a| a.opts_vanish);
        c.object::<Inst>(inst).radius = f1;
        let f2 = kind_word(c, this, |a| a.opts_radius);
        c.object::<Inst>(inst).range = f2;
        let w = kind_word(c, this, |a| a.opts_external_vol);
        c.object::<Inst>(inst).fixed_volume = w;
        let w = kind_word(c, this, |a| a.opts_map_to_max_vol);
        c.object::<Inst>(inst).volume_scale = w;
        let w9c = kind_word(c, this, |a| a.opts_close_on_end);
        if locked == 0 {
            c.object::<Inst>(inst).close_on_end = w9c;
        }
        c.object::<Inst>(inst).gain = MINUS_ONE_F32;
        let w = kind_word(c, this, |a| a.opts_two_player_pan);
        c.object::<Inst>(inst).word_a0 = w;
        let w = kind_word(c, this, |a| a.opts_two_player_side);
        c.object::<Inst>(inst).word_a4 = w;
        let kind_ix = monitor_kind(c, this);
        let source2 = monitor_source(c, this, kind_ix);
        if source2 != 0 {
            crate::streamsys::call_bank_monitor_instance_update_distance(c, inst, this)?;
        }
        let active = (!(id as u32)) >> 31;
        c.object::<BankMonitorInstance>(inst).playing = active;
    }
    with_audio_base(c, this, BANK_MONITOR, |a| {
        a.bank_monitor_re_entry = a.bank_monitor_re_entry.wrapping_sub(1);
    });
    Ok(instance)
}

/// `int PATH_PlatGetQueuedEntryValue(int slot, int sub)` (0x2aeaa8): looks up monitor `slot`
/// (refreshing every monitor first when its status is stale); `sub < 0` returns the monitor's own
/// value, otherwise sub-entry `sub`'s value, or -8 when out of range or the entry has no handle.
pub fn path_plat_get_queued_entry_value(c: &mut Cpu, slot: u32, sub: u64) -> R<u32> {
    let slot_addr = slot.wrapping_shl(2).wrapping_add(PLAT_PLAYERS);
    let monitor = rd32(c, slot_addr);
    if monitor != 0 && read_player(c, monitor, |p| p.dirty) != 0 {
        crate::bankmonitor::call_path_plat_refresh_status(c, 0)?;
    }
    if (sub as i64) >= 0 {
        let count = read_player(c, monitor, |p| p.request_count as i64);
        if (sub as i64) >= count {
            return Ok(0xffff_fff8);
        }
        let subs = read_player(c, monitor, |p| p.requests);
        let entry = subs.wrapping_add((sub as u32).wrapping_mul(PLAT_SUB_SIZE));
        let (handle, position) = read_request(c, entry, |r| (r.handle, r.position));
        if (handle as i32) < 0 {
            return Ok(0xffff_fff8);
        }
        Ok(position)
    } else {
        Ok(read_player(c, monitor, |p| p.pos_total))
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_music_player_load_loop_bank(c: &mut Cpu) {
    adapt(c, e_music_player_load_loop_bank)
}

fn e_music_player_load_loop_bank(c: &mut Cpu, a: &Args) -> Done {
    music_player_load_loop_bank(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_music_player_set_song_field50(c: &mut Cpu) {
    adapt(c, e_music_player_set_song_field50)
}

fn e_music_player_set_song_field50(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_set_song_field50(c, a.w(0))))
}

fn a_music_player_are_loops_active(c: &mut Cpu) {
    adapt(c, e_music_player_are_loops_active)
}

fn e_music_player_are_loops_active(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_are_loops_active(c, a.w(0))))
}

fn a_song_instance_get_duck_to_loops(c: &mut Cpu) {
    adapt(c, e_song_instance_get_duck_to_loops)
}

fn e_song_instance_get_duck_to_loops(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(song_instance_get_duck_to_loops(c, a.w(0))))
}

fn a_music_player_get_duck_to_loops(c: &mut Cpu) {
    adapt(c, e_music_player_get_duck_to_loops)
}

fn e_music_player_get_duck_to_loops(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_get_duck_to_loops(c, a.w(0))?))
}

fn a_song_instance_get_sed_value(c: &mut Cpu) {
    adapt(c, e_song_instance_get_sed_value)
}

fn e_song_instance_get_sed_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(song_instance_get_sed_value(c, a.w(0))))
}

fn a_music_player_get_selected_song_sed_value(c: &mut Cpu) {
    adapt(c, e_music_player_get_selected_song_sed_value)
}

fn e_music_player_get_selected_song_sed_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_get_selected_song_sed_value(
        c,
        a.w(0),
    )))
}

fn a_music_player_get_ms_to_next_beat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = music_player_get_ms_to_next_beat(c, arg(c, 0)) {
        c.f[0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_music_player_set_song_tag(c: &mut Cpu) {
    adapt(c, e_music_player_set_song_tag)
}

fn e_music_player_set_song_tag(c: &mut Cpu, a: &Args) -> Done {
    music_player_set_song_tag(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_music_player_get_song_tag(c: &mut Cpu) {
    adapt(c, e_music_player_get_song_tag)
}

fn e_music_player_get_song_tag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_get_song_tag(c, a.w(0))))
}

fn a_music_player_set_song_field5c(c: &mut Cpu) {
    adapt(c, e_music_player_set_song_field5c)
}

fn e_music_player_set_song_field5c(c: &mut Cpu, a: &Args) -> Done {
    music_player_set_song_field5c(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_music_player_load_song_data(c: &mut Cpu) {
    adapt(c, e_music_player_load_song_data)
}

fn e_music_player_load_song_data(c: &mut Cpu, a: &Args) -> Done {
    music_player_load_song_data(c, a.w(0), a.w(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_music_player_is_song_data_loaded(c: &mut Cpu) {
    adapt(c, e_music_player_is_song_data_loaded)
}

fn e_music_player_is_song_data_loaded(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_is_song_data_loaded(
        c,
        a.w(0),
        a.d(1),
    )?))
}

fn a_music_player_is_current_song_enabled(c: &mut Cpu) {
    adapt(c, e_music_player_is_current_song_enabled)
}

fn e_music_player_is_current_song_enabled(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_is_current_song_enabled(c, a.w(0))))
}

fn a_bank_monitor_set_param_callback(c: &mut Cpu) {
    adapt(c, e_bank_monitor_set_param_callback)
}

fn e_bank_monitor_set_param_callback(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_set_param_callback(c, a.w(0), a.d(1));
    Ok(Out::VOID)
}

fn a_spch_notify_part_callback(c: &mut Cpu) {
    if c.pc != 0x003d_b040 {
        let pc = c.pc;
        c.jump_out(pc, 0x003d_b040, 0x003d_b204);
        return;
    }
    let ra = c.g[RA][0];
    let r = spch_notify_part_callback(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_path_plat_set_volume(c: &mut Cpu) {
    adapt(c, e_path_plat_set_volume)
}

fn e_path_plat_set_volume(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_plat_set_volume(c, a.w(0), a.d(1))?))
}

fn a_speech_instance_is_stream_ready(c: &mut Cpu) {
    adapt(c, e_speech_instance_is_stream_ready)
}

fn e_speech_instance_is_stream_ready(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_instance_is_stream_ready(c, a.w(0))?))
}

fn a_speech_system_update(c: &mut Cpu) {
    adapt(c, e_speech_system_update)
}

fn e_speech_system_update(c: &mut Cpu, a: &Args) -> Done {
    speech_system_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_path_service_queues(c: &mut Cpu) {
    if c.pc != PATH_SERVICE_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, PATH_SERVICE_ENTRY, PATH_SERVICE_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = path_service_queues(c);
    done_u32(c, ra, r);
}

fn a_path_find_track(c: &mut Cpu) {
    adapt(c, e_path_find_track)
}

fn e_path_find_track(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_find_track(c, a.d(0))))
}

fn a_bank_monitor_add_instance(c: &mut Cpu) {
    adapt(c, e_bank_monitor_add_instance)
}

fn e_bank_monitor_add_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_monitor_add_instance(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
        a.d(3),
    )?))
}

fn a_path_plat_get_queued_entry_value(c: &mut Cpu) {
    adapt(c, e_path_plat_get_queued_entry_value)
}

fn e_path_plat_get_queued_entry_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_plat_get_queued_entry_value(
        c,
        a.w(0),
        a.d(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// MusicPlayer_AreLoopsActive called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_are_loops_active(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b46e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_are_loops_active)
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
        let v = music_player_are_loops_active(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_SetSongTag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_set_song_tag(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b49c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_set_song_tag)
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
        music_player_set_song_tag(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_GetSongTag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_get_song_tag(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b49e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_get_song_tag)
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
        let v = music_player_get_song_tag(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_SetSongField5c called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_set_song_field5c(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4a08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_set_song_field5c)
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
        music_player_set_song_field5c(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatGetQueuedEntryValue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_get_queued_entry_value(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aeaa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_get_queued_entry_value)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = path_plat_get_queued_entry_value(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_PlatSetVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_plat_set_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002af6c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_plat_set_volume)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = path_plat_set_volume(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechInstance_IsStreamReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_instance_is_stream_ready(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b0290;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_instance_is_stream_ready)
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
        let r = speech_instance_is_stream_ready(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_SetSongField50 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_set_song_field50(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b46d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_set_song_field50)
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
        let v = music_player_set_song_field50(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_GetDuckToLoops called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_song_instance_get_duck_to_loops(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4868;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_song_instance_get_duck_to_loops)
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
        let v = song_instance_get_duck_to_loops(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_GetSedValue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_song_instance_get_sed_value(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b48b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_song_instance_get_sed_value)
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
        let v = song_instance_get_sed_value(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_GetSelectedSongSedValue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_get_selected_song_sed_value(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_get_selected_song_sed_value)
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
        let v = music_player_get_selected_song_sed_value(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_GetMsToNextBeat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_get_ms_to_next_beat(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4920;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_get_ms_to_next_beat)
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
        if let Ok(v) = music_player_get_ms_to_next_beat(c, x0) {
            c.f[0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_IsCurrentSongEnabled called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_is_current_song_enabled(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4af0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_is_current_song_enabled)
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
        let v = music_player_is_current_song_enabled(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_FindTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_find_track(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d5290;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_find_track)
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
        let v = path_find_track(c, ssx3_ee_rt::cpu::sx(x0));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitor_AddInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_add_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002acfe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_add_instance)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r =
            bank_monitor_add_instance(c, x0, ssx3_ee_rt::cpu::sx(x1), x2, ssx3_ee_rt::cpu::sx(x3));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_GetDuckToLoops called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_get_duck_to_loops(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4878;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_get_duck_to_loops)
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
        let r = music_player_get_duck_to_loops(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003d_b040,
        a_spch_notify_part_callback,
        "SPCH_NotifyPartCallback",
    ),
    (
        0x002b_46d0,
        a_music_player_set_song_field50,
        "MusicPlayer_SetSongField50",
    ),
    (
        0x002b_46e8,
        a_music_player_are_loops_active,
        "MusicPlayer_AreLoopsActive",
    ),
    (
        0x002b_43d8,
        a_music_player_load_loop_bank,
        "MusicPlayer_LoadLoopBank",
    ),
    (
        0x002b_4868,
        a_song_instance_get_duck_to_loops,
        "SongInstance_GetDuckToLoops",
    ),
    (
        0x002b_4878,
        a_music_player_get_duck_to_loops,
        "MusicPlayer_GetDuckToLoops",
    ),
    (
        0x002b_48b8,
        a_song_instance_get_sed_value,
        "SongInstance_GetSedValue",
    ),
    (
        0x002b_4908,
        a_music_player_get_selected_song_sed_value,
        "MusicPlayer_GetSelectedSongSedValue",
    ),
    (
        0x002b_4920,
        a_music_player_get_ms_to_next_beat,
        "MusicPlayer_GetMsToNextBeat",
    ),
    (
        0x002b_49c0,
        a_music_player_set_song_tag,
        "MusicPlayer_SetSongTag",
    ),
    (
        0x002b_49e0,
        a_music_player_get_song_tag,
        "MusicPlayer_GetSongTag",
    ),
    (
        0x002b_4a08,
        a_music_player_set_song_field5c,
        "MusicPlayer_SetSongField5c",
    ),
    (
        0x002b_4a20,
        a_music_player_load_song_data,
        "MusicPlayer_LoadSongData",
    ),
    (
        0x002b_4aa0,
        a_music_player_is_song_data_loaded,
        "MusicPlayer_IsSongDataLoaded",
    ),
    (
        0x002b_4af0,
        a_music_player_is_current_song_enabled,
        "MusicPlayer_IsCurrentSongEnabled",
    ),
    (
        0x002b_9ce0,
        a_bank_monitor_set_param_callback,
        "BankMonitor_SetParamCallback",
    ),
    (0x002a_f6c0, a_path_plat_set_volume, "PATH_PlatSetVolume"),
    (
        0x002b_0290,
        a_speech_instance_is_stream_ready,
        "SpeechInstance_IsStreamReady",
    ),
    (0x002b_0c78, a_speech_system_update, "SpeechSystem_Update"),
    (0x003d_1e80, a_path_service_queues, "PATH_ServiceQueues"),
    (0x003d_5290, a_path_find_track, "PATH_FindTrack"),
    (
        0x002a_cfe0,
        a_bank_monitor_add_instance,
        "BankMonitor_AddInstance",
    ),
    (
        0x002a_eaa8,
        a_path_plat_get_queued_entry_value,
        "PATH_PlatGetQueuedEntryValue",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const GATE: u32 = DATA + 0x21b0;
    const MAGIC: u32 = 0x5e20_000c;
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;

    const CFG_FREE: u32 = 0x00;
    const CFG_AUDIO: u32 = 0x04;
    const CFG_STATE: u32 = 0x08;
    const CFG_PLAYING: u32 = 0x0c;
    const CFG_REMAIN: u32 = 0x10;
    const CFG_SELF: u32 = 0x24;
    const CFG_AFTER_CANCEL: u32 = 0x28;
    const CFG_AFTER_SIZE: u32 = 0x2c;
    const CFG_LOADED: u32 = 0x30;
    const CFG_DONE: u32 = 0x34;
    const CFG_DUCK: u32 = 0x38;
    const CFG_TIME: u32 = 0x3c;
    const CFG_SERVICE_COUNT: u32 = 0x40;
    const CFG_FLOAT: u32 = 0x44;
    const CFG_CLOBBER_F0: u32 = 0x48;
    const CFG_LOCK_MUTATE: u32 = 0x4c;
    const CFG_LOCK_SONG: u32 = 0x50;
    const CFG_UPDATE_REPOINT: u32 = 0x54;
    const CFG_INSTANCES_B: u32 = 0x58;

    const LEAF_SEEDS: u32 = 40;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_duck s08 OVERRIDE_002B4868 f_002b4868__generated |c| {
            let v = c.bus.read32(CFG + CFG_DUCK);
            answer(c, v)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| {
            if c.bus.read32(CFG + CFG_LOCK_MUTATE) != 0 {
                let this = c.g[A0][0] as u32;
                let song = c.bus.read32(CFG + CFG_LOCK_SONG);
                c.bus.write32(this.wrapping_add(0x408), song);
            }
            answer(c, 0)
        };
        fake_song_ms s08 OVERRIDE_002B2718 f_002b2718__generated |c| {
            c.f[0] = c.bus.read32(CFG + CFG_FLOAT);
            answer(c, 0)
        };
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| {
            c.f[0] = c.bus.read32(CFG + CFG_CLOBBER_F0);
            answer(c, 0)
        };
        fake_cancel s14 OVERRIDE_003DFAF0 f_003dfaf0__generated |c| {
            let this = c.bus.read32(CFG + CFG_SELF);
            if this != 0 {
                let h = c.bus.read32(CFG + CFG_AFTER_CANCEL);
                c.bus.write32(this.wrapping_add(0x5438), h);
            }
            answer(c, 0)
        };
        fake_get_result s14 OVERRIDE_003DF9D8 f_003df9d8__generated |c| {
            let this = c.bus.read32(CFG + CFG_SELF);
            if this != 0 {
                let size = c.bus.read32(CFG + CFG_AFTER_SIZE);
                c.bus.write32(this.wrapping_add(0x5434), size);
            }
            answer(c, 0)
        };
        fake_load_into s14 OVERRIDE_003DF748 f_003df748__generated |c| {
            let v = c.bus.read32(CFG + CFG_LOADED);
            answer(c, v)
        };
        fake_ea_load s14 OVERRIDE_003E1B68 f_003e1b68__generated |c| answer(c, 0);
        fake_is_done s14 OVERRIDE_003DF980 f_003df980__generated |c| {
            let v = c.bus.read32(CFG + CFG_DONE);
            answer(c, v)
        };
        fake_find_bank_sub_id s14 OVERRIDE_003D8330 f_003d8330__generated |c| {
            let ptr = c.g[A1][0] as u32;
            let v = c.bus.read32(CFG + CFG_TIME);
            c.bus.write32(ptr, v);
            answer(c, 0)
        };
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let v = c.bus.read32(CFG + CFG_AUDIO);
            answer(c, v)
        };
        fake_refresh_status s08 OVERRIDE_002AEFA8 f_002aefa8__generated |c| answer(c, 0);
        fake_snd_volume s13 OVERRIDE_003B85F0 f_003b85f0__generated |c| answer(c, 0);
        fake_sndstrm_volume s13 OVERRIDE_003B7E70 f_003b7e70__generated |c| answer(c, 0);
        fake_stream_state s08 OVERRIDE_002AAE08 f_002aae08__generated |c| {
            let v = c.bus.read32(CFG + CFG_STATE);
            answer(c, v)
        };
        fake_stream_playing s08 OVERRIDE_002AB028 f_002ab028__generated |c| {
            let v = c.bus.read32(CFG + CFG_PLAYING);
            answer(c, v)
        };
        fake_stream_remaining s08 OVERRIDE_002AAE78 f_002aae78__generated |c| {
            c.f[0] = c.bus.read32(CFG + CFG_REMAIN);
            answer(c, 0)
        };
        fake_speech_update s08 OVERRIDE_002AFC88 f_002afc88__generated |c| {
            if c.bus.read32(CFG + CFG_UPDATE_REPOINT) != 0 {
                let this = c.bus.read32(CFG + CFG_SELF);
                let b = c.bus.read32(CFG + CFG_INSTANCES_B);
                if this != 0 && b != 0 {
                    c.bus.write32(this.wrapping_add(0x4), b);
                }
            }
            answer(c, 0)
        };
        fake_tick_contexts s08 OVERRIDE_002B1720 f_002b1720__generated |c| answer(c, 0);
        fake_path_remove s14 OVERRIDE_003D1BA8 f_003d1ba8__generated |c| {
            let idx = c.g[A0][0] as u32;
            let state = c.bus.read32(PATH_SELECTED);
            let count = c.bus.read32(state.wrapping_add(PATH_QUEUE_COUNT));
            for j in idx..15 {
                let v = c.bus.read32(
                    state.wrapping_add(PATH_QUEUES)
                        .wrapping_add(j.wrapping_add(1).wrapping_mul(4)),
                );
                c.bus.write32(
                    state.wrapping_add(PATH_QUEUES).wrapping_add(j.wrapping_mul(4)),
                    v,
                );
            }
            c.bus.write32(
                state.wrapping_add(PATH_QUEUES).wrapping_add(15 * 4),
                0,
            );
            c.bus.write32(
                state.wrapping_add(PATH_QUEUE_COUNT),
                count.wrapping_sub(1),
            );
            answer(c, 0)
        };
        fake_path_service s14 OVERRIDE_003D1D28 f_003d1d28__generated |c| {
            let v = c.bus.read32(CFG + CFG_SERVICE_COUNT);
            answer(c, v)
        };
        fake_free_instance s08 OVERRIDE_002ACF60 f_002acf60__generated |c| {
            let v = c.bus.read32(CFG + CFG_FREE);
            answer(c, v)
        };
        fake_instance_reset s08 OVERRIDE_002ABB38 f_002abb38__generated |c| answer(c, 0);
        fake_update_distance s08 OVERRIDE_002ABD48 f_002abd48__generated |c| answer(c, 0);
        fake_debug_printf s08 OVERRIDE_002B9100 f_002b9100__generated |c| answer(c, 0);
        fake_snd_stop s13 OVERRIDE_003B89E0 f_003b89e0__generated |c| answer(c, 0);
        fake_sndmidi_stop s13 OVERRIDE_003B9920 f_003b9920__generated |c| answer(c, 0);
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
        ($name:ident, $f:expr, f0) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0] as u64;
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn run_leaf(typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            LEAF_SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    // --- MusicPlayer_SetSongField50 / AreLoopsActive and song getters. --------------------------

    wrapped!(new_set_field50, a_music_player_set_song_field50);

    // Branches: this+0x408 is zero (no write) or a song (writes 1 at +0x50); result always 1.
    #[test]
    fn music_player_set_song_field50_boundary() {
        run_leaf(new_set_field50, &|c, r, seed| {
            c.pc = 0x002b_46d0;
            let this = DATA + 0x20000;
            let song = DATA + 0x20800;
            fill(c, r, this, 0x420 / 4);
            fill(c, r, song, 0x100 / 4);
            put32(
                c,
                this + 0x408,
                if seed % 2 == 0 {
                    0
                } else {
                    song + 4 * (r.next_u32() & 0xf)
                },
            );
            c.g[A0][0] = sx(this);
        });
    }

    wrapped!(new_are_loops_active, a_music_player_are_loops_active);

    // Branches: no active stream (+0x408 zero -> 0), or a stream (reads +0x4c, a random signed
    // word).
    #[test]
    fn music_player_are_loops_active_boundary() {
        run_leaf(new_are_loops_active, &|c, r, seed| {
            c.pc = 0x002b_46e8;
            let this = DATA + 0x20000;
            let stream = DATA + 0x20800;
            fill(c, r, this, 0x420 / 4);
            fill(c, r, stream, 0x80 / 4);
            put32(c, this + 0x408, if seed % 2 == 0 { 0 } else { stream });
            c.g[A0][0] = sx(this);
        });
    }

    wrapped!(new_get_duck_le, a_song_instance_get_duck_to_loops);

    // One branch: owner pointer from the instance's +0, read +0x94 of the owner (random signed
    // word).
    #[test]
    fn song_instance_get_duck_to_loops_boundary() {
        run_leaf(new_get_duck_le, &|c, r, _| {
            c.pc = 0x002b_4868;
            let inst = DATA + 0x20000;
            let owner = DATA + 0x20400;
            fill(c, r, owner, 0x100 / 4);
            put32(c, inst, if r.next_u32() % 2 == 0 { owner } else { 0 });
            c.g[A0][0] = sx(inst);
        });
    }

    wrapped!(new_get_sed_le, a_song_instance_get_sed_value);

    // One branch: owner pointer from the instance's +0, read +0x98 of the owner.
    #[test]
    fn song_instance_get_sed_value_boundary() {
        run_leaf(new_get_sed_le, &|c, r, _| {
            c.pc = 0x002b_48b8;
            let inst = DATA + 0x20000;
            let owner = DATA + 0x20400;
            fill(c, r, owner, 0x100 / 4);
            put32(c, inst, if r.next_u32() % 2 == 0 { owner } else { 0 });
            c.g[A0][0] = sx(inst);
        });
    }

    wrapped!(
        new_get_selected_sed,
        a_music_player_get_selected_song_sed_value
    );

    // One branch: index at mp+0x3f0 picks the song pointer at mp + 4*index + 4 and reads +0x98.
    #[test]
    fn music_player_get_selected_song_sed_value_boundary() {
        run_leaf(new_get_selected_sed, &|c, r, _| {
            c.pc = 0x002b_4908;
            let mp = DATA + 0x20000;
            let songs = DATA + 0x20800;
            fill(c, r, mp, 0x420 / 4);
            for i in 0..8u32 {
                let song = songs + 0x100 * i;
                fill(c, r, song, 0x100 / 4);
                put32(c, mp + 4 * i + 4, song);
            }
            let index = pick(r, &[0, 1, 2, 3, 7, 0xffff_ffff, 0x8000_0000]);
            put32(c, mp + 0x3f0, index);
            c.g[A0][0] = sx(mp);
        });
    }

    // --- MusicPlayer_SetSongTag / GetSongTag / SetSongField5c. ---------------------------------

    // Branches: inactive (+0x418 zero), active with song zero, active with a song (writes the low
    // word of tag at +0x58).
    #[test]
    fn music_player_set_song_tag_boundary() {
        run_leaf(a_music_player_set_song_tag, &|c, r, seed| {
            c.pc = 0x002b_49c0;
            let this = DATA + 0x20000;
            let song = DATA + 0x20800;
            fill(c, r, this, 0x420 / 4);
            fill(c, r, song, 0x80 / 4);
            put32(c, this + 0x418, if seed % 4 == 0 { 0 } else { 1 });
            put32(c, this + 0x408, if seed % 4 == 1 { 0 } else { song });
            c.g[A0][0] = sx(this);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    wrapped!(new_get_tag, a_music_player_get_song_tag);

    // Branches: inactive, active with no song (both -1), active with a song (its +0x58 word,
    // random signed).
    #[test]
    fn music_player_get_song_tag_boundary() {
        run_leaf(new_get_tag, &|c, r, seed| {
            c.pc = 0x002b_49e0;
            let this = DATA + 0x20000;
            let song = DATA + 0x20800;
            fill(c, r, this, 0x420 / 4);
            fill(c, r, song, 0x80 / 4);
            put32(c, this + 0x418, if seed % 4 == 0 { 0 } else { 1 });
            put32(c, this + 0x408, if seed % 4 == 1 { 0 } else { song });
            c.g[A0][0] = sx(this);
        });
    }

    // Branches: no song (no write) or a song (writes the low word of value at +0x5c).
    #[test]
    fn music_player_set_song_field5c_boundary() {
        run_leaf(a_music_player_set_song_field5c, &|c, r, seed| {
            c.pc = 0x002b_4a08;
            let this = DATA + 0x20000;
            let song = DATA + 0x20800;
            fill(c, r, this, 0x420 / 4);
            fill(c, r, song, 0x80 / 4);
            put32(c, this + 0x408, if seed % 2 == 0 { 0 } else { song });
            c.g[A0][0] = sx(this);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    wrapped!(new_song_enabled, a_music_player_is_current_song_enabled);

    // One branch: the bit at index +0x3f0 (signed word, masked to 6 bits) of the 64-bit mask at
    // +0x3f8.
    #[test]
    fn music_player_is_current_song_enabled_boundary() {
        run_leaf(new_song_enabled, &|c, r, _| {
            c.pc = 0x002b_4af0;
            let mp = DATA + 0x20000;
            fill(c, r, mp, 0x400 / 4);
            let bit = pick(r, &[0, 1, 7, 31, 63, 64, 0xffff_ffff, 0x8000_0000]);
            put32(c, mp + 0x3f0, bit);
            let mask = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            c.bus.write64(mp + 0x3f8, mask);
            c.g[A0][0] = sx(mp);
        });
    }

    // --- BankMonitor_SetParamCallback. ----------------------------------------------------------

    // One branch (unaligned 64-bit store): callback stored at this + (kind << 3) + 0x40; the whole
    // 64-bit callback is stored, including the high word.
    #[test]
    fn bank_monitor_set_param_callback_boundary() {
        run_leaf(a_bank_monitor_set_param_callback, &|c, r, seed| {
            c.pc = 0x002b_9ce0;
            let this = DATA + 0x20000;
            fill(c, r, this, 0xc0 / 4);
            let kind = [0u32, 1, 2, 3][seed as usize % 4];
            put32(c, this + 0x1c, kind);
            c.g[A0][0] = sx(this);
            c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }

    // --- PATH_FindTrack. ------------------------------------------------------------------------

    wrapped!(new_find_track, a_path_find_track);

    // Branches: slots with loaded zero or nonzero; mask sharing neither/only one/both of the
    // 64-bit masked id fields; voice-bit scan finding bit 0..23 or none; return from a slot or 0.
    #[test]
    fn path_find_track_boundary() {
        run_leaf(new_find_track, &|c, r, seed| {
            c.pc = 0x003d_5290;
            let low = if seed % 7 == 0 {
                0
            } else if seed % 7 == 1 {
                1u32 << ((seed / 7) % 24)
            } else {
                r.next_u32() & 0x00ff_ffff
            };
            let id = if seed % 5 == 0 {
                (r.next_u32() as u64) << 32 | (0x1100_0000u32 | low) as u64
            } else if seed % 11 == 0 {
                0u64
            } else {
                sx(0x1100_0000u32 | low)
            };
            for i in 0..4u32 {
                let base = PATH_SLOTS + i * PATH_SLOT_SIZE;
                let loaded = if (seed + i) % 5 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put32(c, base + PATH_SLOT_LOADED, loaded);
                let mask = match (seed + i) % 6 {
                    0 => 0,
                    1 => 0x1000_0000,
                    2 => 0x0100_0000,
                    3 => 0x1100_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, base + PATH_SLOT_MASK, mask);
                for b in 0..24u32 {
                    put32(c, base + PATH_SLOT_VOICES + 4 * b, r.next_u32());
                }
            }
            c.g[A0][0] = id;
        });
    }

    // --- MusicPlayer_GetDuckToLoops. -----------------------------------------------------------

    wrapped!(new_get_duck_mp, a_music_player_get_duck_to_loops);

    // Branches: inactive (+0x418 zero -> 1); active with no song (+0x408 zero -> 1); active with a
    // song (the fake's scripted signed answer).
    #[test]
    fn music_player_get_duck_to_loops_boundary() {
        run_calls(new_get_duck_mp, 0x002b_4878, 160, &|c, r, seed| {
            let this = DATA + 0x20000;
            let song = DATA + 0x20800;
            fill(c, r, this, 0x420 / 4);
            put32(c, this + MP_ACTIVE, if seed % 4 == 0 { 0 } else { 1 });
            put32(c, this + MP_SONG, if seed % 4 == 1 { 0 } else { song });
            put32(c, CFG + CFG_DUCK, r.next_u32());
            c.g[A0][0] = sx(this);
        });
    }

    // --- MusicPlayer_GetMsToNextBeat. ----------------------------------------------------------

    wrapped!(new_ms_to_next_beat, a_music_player_get_ms_to_next_beat, f0);

    // Branches: idle (+0x418 zero -> 0 bits); active (SND_Lock with self, reloaded song to
    // SongInstance_GetMsToNextBeat, saved f0 across SND_Unlock whose fake clobbers f0). The lock
    // fake repoints +0x408 on some seeds to test the reload after the lock call.
    #[test]
    fn music_player_get_ms_to_next_beat_boundary() {
        run_calls(new_ms_to_next_beat, 0x002b_4920, 200, &|c, r, seed| {
            let this = DATA + 0x20000;
            let song = DATA + 0x21000;
            let song2 = DATA + 0x21400;
            fill(c, r, this, 0x420 / 4);
            put32(c, this + MP_ACTIVE, if seed % 5 == 0 { 0 } else { 1 });
            put32(c, this + MP_SONG, song);
            let rand_f = r.next_u32();
            put32(
                c,
                CFG + CFG_FLOAT,
                pick(r, &[0, 1, 0x3f80_0000, 0xbf80_0000, 0x7f7f_ffff, rand_f]),
            );
            put32(c, CFG + CFG_CLOBBER_F0, 0xdead_beef);
            put32(c, CFG + CFG_LOCK_MUTATE, if seed % 3 == 0 { 1 } else { 0 });
            put32(c, CFG + CFG_LOCK_SONG, song2);
            c.g[A0][0] = sx(this);
        });
    }

    // --- MusicPlayer_LoadSongData. -------------------------------------------------------------

    // Branches: initial handle zero (no cancel/get-result) or nonzero (cancel, reload handle,
    // get result whose fake changes +0x5434); mode zero (async load and handle store) or nonzero
    // (direct engine load), including high-word-only and all-ones modes.
    #[test]
    fn music_player_load_song_data_boundary() {
        run_calls(
            a_music_player_load_song_data,
            0x002b_4a20,
            240,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let file = DATA + 0x20800;
                put32(c, this + 0x5434, r.next_u32());
                put32(
                    c,
                    this + 0x5438,
                    if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
                );
                put32(c, CFG + CFG_SELF, this);
                put32(c, CFG + CFG_AFTER_CANCEL, r.next_u32());
                put32(c, CFG + CFG_AFTER_SIZE, r.next_u32());
                put32(c, CFG + CFG_LOADED, r.next_u32());
                let mode: u64 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    3 => u64::MAX,
                    4 => r.next_u32() as u64,
                    _ => (r.next_u32() as u64) << 32,
                };
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(file);
                c.g[A2][0] = mode;
            },
        );
    }

    // --- MusicPlayer_IsSongDataLoaded. ---------------------------------------------------------

    wrapped!(new_song_loaded, a_music_player_is_song_data_loaded);

    // Branches: force nonzero (full 64-bit, including a high-word-only value) answers 1; force 0
    // with handle 0 answers 0; handle nonzero calls AsyncFile_IsDone, whose full 64-bit result is
    // compared with 1.
    #[test]
    fn music_player_is_song_data_loaded_boundary() {
        run_calls(new_song_loaded, 0x002b_4aa0, 240, &|c, r, seed| {
            let this = DATA + 0x20000;
            let force: u64 = match seed % 5 {
                0 => 0,
                1 => 0x1_0000_0000,
                2 => u64::MAX,
                3 => 0,
                _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            };
            put32(
                c,
                this + 0x5438,
                if seed % 4 == 0 { 0 } else { r.next_u32() | 1 },
            );
            let rand_done = r.next_u32();
            put32(
                c,
                CFG + CFG_DONE,
                pick(r, &[0, 1, 2, 0xffff_ffff, rand_done]),
            );
            c.g[A0][0] = sx(this);
            c.g[A1][0] = force;
        });
    }

    // --- SpeechInstance_IsStreamReady. ---------------------------------------------------------

    wrapped!(new_stream_ready, a_speech_instance_is_stream_ready);

    // Branches: state 0 (ready); state other than 0/1 (not ready); state 1 with not playing (not
    // ready), playing with remaining truncated int below 500 (ready) or at/above 500 (not ready).
    #[test]
    fn speech_instance_is_stream_ready_boundary() {
        run_calls(new_stream_ready, 0x002b_0290, 300, &|c, r, seed| {
            let speech = DATA + 0x20000;
            let array = DATA + 0x20400;
            let inst = DATA + 0x20800;
            put32(c, GAME_GP + SPEECH_GP, speech);
            put32(c, speech, array);
            put32(c, inst + SPEECH_STREAM_SLOT, r.next_u32());
            let state = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 1,
                3 => 2,
                _ => r.next_u32(),
            };
            let playing = match seed % 7 {
                0 => 0,
                1 => 0,
                _ => 1,
            };
            let floats = [
                0.0f32, 100.0, 499.0, 499.9, 500.0, 500.9, -1.0, -0.5, 1000.0,
            ];
            let f = floats[(r.next_u32() as usize) % floats.len()];
            put32(c, CFG + CFG_STATE, state);
            put32(c, CFG + CFG_PLAYING, playing);
            put32(c, CFG + CFG_REMAIN, f.to_bits());
            // Half the seeds: the speech system's vbase word is a typed object.
            if seed / 35 % 2 == 1 {
                ssx3_game_base::vbase::adopt_vbase(c, speech);
            }
            c.g[A0][0] = sx(inst);
        });
    }

    // --- SpeechSystem_Update. ------------------------------------------------------------------

    // Branches: each of the two instance slots empty or non-empty; the update fake repoints the
    // instance array (+4) on some seeds, so the second iteration reads the reloaded array.
    #[test]
    fn speech_system_update_boundary() {
        run_calls(a_speech_system_update, 0x002b_0c78, 200, &|c, r, seed| {
            let this = DATA + 0x20000;
            let arr_a = DATA + 0x20400;
            let arr_b = DATA + 0x20600;
            put32(c, this + SPEECH_INSTANCES, arr_a);
            put32(
                c,
                arr_a,
                if seed % 3 == 0 {
                    0
                } else {
                    DATA + 0x20800 + 4 * (r.next_u32() & 7)
                },
            );
            put32(
                c,
                arr_a + 4,
                if seed % 3 == 1 {
                    0
                } else {
                    DATA + 0x20a00 + 4 * (r.next_u32() & 7)
                },
            );
            put32(
                c,
                arr_b,
                if seed % 3 == 2 {
                    0
                } else {
                    DATA + 0x20c00 + 4 * (r.next_u32() & 7)
                },
            );
            put32(
                c,
                arr_b + 4,
                if seed % 3 == 0 {
                    0
                } else {
                    DATA + 0x20e00 + 4 * (r.next_u32() & 7)
                },
            );
            put32(c, CFG + CFG_SELF, this);
            put32(c, CFG + CFG_INSTANCES_B, arr_b);
            put32(
                c,
                CFG + CFG_UPDATE_REPOINT,
                if seed % 2 == 0 { 1 } else { 0 },
            );
            c.g[A0][0] = sx(this);
        });
    }

    // --- PATH_PlatSetVolume. -------------------------------------------------------------------

    wrapped!(new_plat_set_volume, a_path_plat_set_volume);

    // Branches: audio disabled (0); dirty status (refresh call); pending negative/equal/positive
    // and different (busy -8); pending cleared; current equal to volume; volume negative; current
    // negative; sound flag set (SNDvol on the channel handle) or clear (SNDSTRM on the stream
    // handle); unlock and current update. Some seeds pass a noncanonical 64-bit volume.
    #[test]
    fn path_plat_set_volume_boundary() {
        run_calls(new_plat_set_volume, 0x002a_f6c0, 400, &|c, r, seed| {
            let path = (seed % 8) as u32;
            let player = DATA + 0x20000;
            let audio = DATA + 0x20400;
            let sound = DATA + 0x20a00;
            fill(c, r, player, 0x80 / 4);
            fill(c, r, sound, 0x10 / 4);
            put32(c, sound + 4, r.next_u32());
            put32(c, CFG + CFG_AUDIO, audio);
            put32(c, audio + AUDIO_ENABLED, if seed % 7 == 0 { 0 } else { 1 });
            let current: i32 = match seed % 4 {
                0 => -(1 + (r.next_u32() % 100) as i32),
                _ => (r.next_u32() % 128) as i32,
            };
            let pending: i32 = match seed % 4 {
                0 => -1,
                1 => current,
                2 => current.wrapping_add(7),
                _ => r.next_u32() as i32,
            };
            put32(c, player + PLAT_PENDING, pending as u32);
            put32(c, player + PLAT_CURRENT, current as u32);
            put32(c, player + PLAT_HANDLE, r.next_u32());
            put32(c, player + PLAT_SOUND, sound);
            c.bus.write8(player + PLAT_IS_SOUND, (seed % 2) as u8);
            c.bus.write8(player + PLAT_DIRTY, ((seed / 2) % 2) as u8);
            let vol_i = match seed % 5 {
                0 => current,
                1 => -1,
                2 => 5 + (r.next_u32() % 100) as i32,
                _ => r.next_u32() as i32,
            };
            let mut volume = sx(vol_i as u32);
            if seed % 11 == 0 && (volume as u32) != 0 {
                volume |= 0x1_0000_0000;
            }
            put32(c, PLAT_PLAYERS + 4 * path, player);
            c.g[A0][0] = sx(path);
            c.g[A1][0] = volume;
        });
    }

    // --- PATH_ServiceQueues. -------------------------------------------------------------------

    wrapped!(new_service_queues, a_path_service_queues);

    // Branches: slot past the queue count cleared (with the NEXT back edge); live slot with a zero
    // head ending the loop; pending actions vs done (remove mode 3); lifetime zero, unexpired,
    // expired (remove mode 1); removal fake shifts the slots down and decrements the count;
    // service fake adds its configured action count.
    #[test]
    fn path_service_queues_boundary() {
        run_calls(new_service_queues, 0x003d_1e80, 300, &|c, r, seed| {
            let state = DATA + 0x20000;
            let queues = DATA + 0x22000;
            put32(c, PATH_SELECTED, state);
            put32(c, PATH_TICK, r.next_u32());
            let count = match seed % 5 {
                0 => 0,
                1 => 16,
                _ => 1 + (seed % 16),
            };
            put32(c, state + PATH_QUEUE_COUNT, count);
            for i in 0..16u32 {
                let head = if i >= count {
                    r.next_u32()
                } else if (seed + i) % 7 == 0 {
                    0
                } else {
                    queues + 0x20 * i
                };
                put32(c, state + PATH_QUEUES + 4 * i, head);
                if i < count && head != 0 {
                    put32(c, head, r.next_u32());
                    let lifetime = if (seed + i) % 4 == 0 {
                        0
                    } else {
                        1 + (r.next_u32() % 50)
                    };
                    put32(c, head + PATH_QUEUE_LIFETIME, lifetime);
                    let (next, end) = if (seed + i) % 3 == 0 {
                        let a = r.next_u32() % 16;
                        (a, a + 1 + (r.next_u32() % 16))
                    } else {
                        (r.next_u32() % 40, r.next_u32() % 40)
                    };
                    put32(
                        c,
                        head + PATH_QUEUE_INDICES,
                        (next << 22) | (end << 16) | (r.next_u32() & 0xffff),
                    );
                }
            }
            put32(c, CFG + CFG_SERVICE_COUNT, r.next_u32() % 5);
        });
    }

    // --- BankMonitor_AddInstance. --------------------------------------------------------------

    wrapped!(new_add_instance, a_bank_monitor_add_instance);

    fn add_instance_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let bm = DATA + 0x20000;
        let inst_base = DATA + 0x22000;
        let tables = DATA + 0x25000;
        let source = DATA + 0x26000;
        fill(c, r, bm, 0x900 / 4);
        fill(c, r, inst_base, 0x3000 / 4);
        fill(c, r, tables, 0x600 / 4);
        fill(c, r, source, 0x100 / 4);
        let m_inst = r.next_u32() & 3;
        put32(c, bm + BM_KIND, m_inst);
        for (field, off) in [
            (BM_TABLE_FADE, 0x40u32),
            (BM_TABLE_SLOT, 0x0),
            (BM_TABLE_80, 0x80),
            (BM_TABLE_84, 0xc0),
            (BM_TABLE_88, 0x100),
            (BM_TABLE_8C, 0x140),
            (BM_TABLE_94, 0x180),
            (BM_TABLE_98, 0x1c0),
            (BM_TABLE_9C, 0x200),
            (BM_TABLE_A0, 0x240),
            (BM_TABLE_A4, 0x280),
        ] {
            put32(c, bm + field, tables + off);
        }
        for k in 0..4u32 {
            let s = if (seed.wrapping_add(k) % 3) == 0 {
                0
            } else {
                source + 0x20 * (k & 3)
            };
            put32(c, bm + BM_SOURCES + 4 * k, s);
        }
        let fade = if seed % 5 == 0 {
            0
        } else {
            1 + (r.next_u32() & 0xff)
        };
        put32(c, tables + 0x40 + 4 * m_inst, fade);
        let locked = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
        for i in 0..64u32 {
            put32(
                c,
                inst_base + i * BM_INSTANCE_SIZE + BMI_CLOSE_LOCKED,
                locked,
            );
        }
        put32(c, bm + BM_ADD_COUNT, r.next_u32() % 7);
        put32(c, bm + BM_INSTANCES, inst_base);
        let free: u32 = if seed % 3 == 0 {
            0xffff_ffff
        } else {
            r.next_u32() % 64
        };
        put32(c, CFG + CFG_FREE, free);
        let id: u64 = if seed % 7 == 0 {
            (r.next_u32() as u64) << 32 | (r.next_u32() | 1) as u64
        } else {
            sx(r.next_u32())
        };
        let volume = r.next_u32();
        let kind: u64 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0x0000_0001_0000_0001,
            5 => 0x0000_0001_0000_0002,
            6 => 0,
            _ => sx(r.next_u32()),
        };
        c.g[A0][0] = sx(bm);
        c.g[A1][0] = id;
        c.g[A2][0] = sx(volume);
        c.g[A3][0] = kind;
    }

    // Branches: no free instance (negative) with kinds 0/1/2/other (full 64-bit compares), and a
    // free instance with static position copy or not, close-state locked or not, source present
    // or absent (distance call), active/inactive id, tables and unaligned parameter pair.
    #[test]
    fn bank_monitor_add_instance_boundary() {
        run_calls(new_add_instance, 0x002a_cfe0, 240, &|c, r, seed| {
            add_instance_fixture(c, r, seed)
        });
    }

    // --- PATH_PlatGetQueuedEntryValue. ---------------------------------------------------------

    wrapped!(new_queued_entry, a_path_plat_get_queued_entry_value);

    // Branches: monitor zero or present; stale flag set (refresh call); sub negative (monitor
    // value); sub in range with negative/positive handle; sub out of range; signed byte count;
    // full 64-bit sub values including negative, high-word-only and huge unsigned.
    #[test]
    fn path_plat_get_queued_entry_value_boundary() {
        run_calls(new_queued_entry, 0x002a_eaa8, 300, &|c, r, seed| {
            let slot = (seed % 6) as u32;
            let monitor = DATA + 0x20000;
            let subs = DATA + 0x20400;
            let mon = if seed % 5 == 0 { 0 } else { monitor };
            fill(c, r, monitor, 0x80 / 4);
            fill(c, r, subs, (6 * 12) / 4);
            if mon != 0 {
                put32(c, monitor + PLAT_MON_VALUE, r.next_u32());
                c.bus.write8(monitor + PLAT_MON_STALE, (seed % 2) as u8);
                let count = if seed % 7 == 0 {
                    0x80 | (r.next_u32() & 3)
                } else {
                    r.next_u32() % 6
                };
                c.bus.write8(monitor + PLAT_MON_SUB_COUNT, count as u8);
                put32(c, monitor + PLAT_MON_SUBS, subs);
            }
            for e in 0..6u32 {
                let handle = if (seed + e) % 3 == 0 {
                    0x8000_0000u32 | (r.next_u32() & 0x7fff)
                } else {
                    r.next_u32()
                };
                put32(c, subs + 12 * e + PLAT_SUB_HANDLE, handle);
                put32(c, subs + 12 * e + PLAT_SUB_VALUE, r.next_u32());
            }
            put32(c, PLAT_PLAYERS + 4 * slot, mon);
            let sub: u64 = match seed % 10 {
                0..=4 => r.next_u32() as u64 % 6,
                5 => u64::MAX,
                6 => 0x0000_0001_0000_0000,
                7 => 0x8000_0000_0000_0000,
                8 => 0x0000_0000_ffff_ffff,
                _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            };
            c.g[A0][0] = sx(slot);
            c.g[A1][0] = sub;
        });
    }
}

#[cfg(test)]
mod value_tests {
    use super::*;
    use crate::audio_fakes;
    use crate::difftest::{Rng, fill};
    use crate::driver_fakes::{
        self, OBJECT, OTHER, Row, Script, VIRTUAL_A, VIRTUAL_B, pick, pointer,
    };
    use crate::path_fakes::stale_word;

    const SONGS: [u32; 2] = [OTHER, OTHER + 0x200];
    const CONFIGS: [u32; 2] = [OTHER + 0x400, OTHER + 0x800];
    const ROOT: u32 = OTHER + 0xc00;

    fn loop_bank_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        audio_fakes::texts(c);
        // The path's format, as the typed code documents it: the synthetic image has hash bytes
        // there, whose conversions run the old frame's buffer over its saved `ra`.
        crate::difftest::put_c_str(c, LOOP_FORMAT, "%s%s");
        audio_fakes::record_path(s);
        fill(c, r, OTHER, 0xd00 / 4);
        let current = if seed % 8 == 0 { 0 } else { SONGS[0] };
        c.bus.write32(OBJECT + MP_SONG, current);
        // A song at address 0, for a port that misses the test for none.
        c.bus.write32(0, CONFIGS[0]);
        c.bus.write32(OBJECT, ROOT);
        for (song, config) in SONGS.into_iter().zip(CONFIGS) {
            c.bus.write32(song, config);
            audio_fakes::text(c, r, song + 0x60, 0x40);
            for index in 0..8 {
                audio_fakes::text(c, r, config + 0x44 + 0x20 * index, 0x1f);
            }
            let loops = pick(r, &[0, 1, 8, 0x8000_0000]);
            c.bus.write32(config + 0x40, loops);
        }
        let index = u64::from(r.next_u32() % 8);
        s.always(
            SONG_INSTANCE_PICK_RANDOM_LOOP,
            pick(r, &[index, index | 1 << 32]),
        );
        let word = r.next_u32();
        let (at, value) = pick(
            r,
            &[
                (OBJECT + MP_SONG, SONGS[1]),
                (SONGS[0], CONFIGS[1]),
                (SONGS[0] + 0x34, word),
                (OBJECT, ROOT + 4),
                (ROOT, word),
            ],
        );
        s.store_at(r.next_u32() % 3, at, value);
        // The callee's store reaches the typed vbase word when one is live.
        s.on_store(|c, addr, value| crate::difftest::store32(c, addr, value));
        c.g[A0][0] = pointer(r, OBJECT);
        // About half the seeds: the two vbase words of the chain are typed objects.
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            ssx3_game_base::vbase::adopt_vbases(c, 0, &[OBJECT, ROOT]);
        }
    }

    #[test]
    fn music_player_load_loop_bank_boundary() {
        driver_fakes::check(Row {
            entry: 0x002b_43d8,
            table: TYPED,
            seeds: 1200,
            unwind_seeds: 60,
            fixture: loop_bank_fixture,
            exits: &[
                (&[], None),
                (&[SONG_INSTANCE_PICK_RANDOM_LOOP, SND_BANK_LOAD_2], None),
            ],
            kept: &[],
            watch: &[],
        });
    }

    const HOOK: u32 = 0x0044_ff98;
    const BANKS: u32 = 0x0044_ffb8;
    const BANK: u32 = OBJECT + 0x100;
    const TRACK: u32 = BANK + 0x100;

    /// Up to eight events, some of an argument that the variant's track uses in an entry or in a
    /// condition; the key's bank is there or not. A call or an event changes what is still to come.
    fn notify_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        for (kind, target) in (0..).zip([0xb118, 0xb1cc, 0xb1cc, 0xb118, 0xb1cc, 0xb1cc]) {
            c.bus.write32(0x0049_5ba0 + 4 * kind, 0x003d_0000 | target);
        }
        stale_word(c, 0x90, 0);
        fill(c, r, OBJECT, 0x800 / 4);
        fill(c, r, OTHER, 0x400 / 4);
        let hook = if seed % 9 == 0 { 0 } else { VIRTUAL_A };
        c.bus.write32(HOOK, hook);
        for target in [VIRTUAL_A, VIRTUAL_B] {
            s.virtual_lanes(target, 4);
        }
        for slot in 0..8 {
            let data = OTHER + 0x200 + 0x10 * slot;
            for id in [8, 9] {
                let byte = r.next_u32() % 3;
                c.bus.write8(data + id, byte as u8);
            }
            let there = r.next_u32() % 3 != 0;
            c.bus
                .write32(BANKS + 8 * slot, if there { data } else { 0 });
        }
        for id in [2, 3] {
            let byte = r.next_u32() % 3;
            c.bus.write8(OBJECT + id, byte as u8);
        }

        let tag = pick(r, &[0, 1, 2, 3, 8]);
        let count = pick(r, &[0, 1, 2, 5, 8]) | r.next_u32() << 4;
        c.bus.write8(BANK + SPCH_BANK_TAG_OFFSET, tag);
        c.bus.write8(BANK + SPCH_BANK_COUNT, count as u8);
        let idx = r.next_u32() % 2;
        // The events of a bank with a small tag start where the second variant is.
        let variant = BANK + SPCH_BANK_VARIANTS + 2 * idx;
        let events = BANK + 0xc + ((2 * u32::from(tag) + 3) & 0x3fc);
        for i in 0..8 {
            let kind = pick(r, &[0, 0, 3, 3, 1, 5, 6, 0xff]);
            c.bus.write8(events + 3 * i + 1, (r.next_u32() % 12) as u8);
            c.bus.write8(events + 3 * i + 2, kind);
        }
        c.bus.write16(variant, ((TRACK - BANK) / 4) as u16);
        let entries = pick(r, &[0, 1, 2, 5]);
        c.bus.write8(
            TRACK + SPCH_TRACK_COUNT,
            entries << 2 | (r.next_u32() % 4) as u8,
        );
        let entry = |k: u32| TRACK + 0x20 + 0x10 * k;
        for k in 0..5 {
            c.bus.write8(
                TRACK + SPCH_TRACK_ENTRIES + k,
                ((entry(k) - TRACK) / 4) as u8,
            );
            for at in [2, 8, 9, 10, 11] {
                c.bus.write8(entry(k) + at, (r.next_u32() % 24) as u8);
            }
        }
        let word = r.next_u32();
        let (at, value) = pick(
            r,
            &[
                (HOOK, VIRTUAL_B),
                (OTHER + 4 * (word % 12), word),
                (entry(word % 5) + 8, 0x0101_0101 * (word % 12)),
                (TRACK + 8, 0x0808_0808),
            ],
        );
        s.store_at(r.next_u32() % 2, at, value);
        let when = r.next_u32() % 6;
        s.on_event(move |c, n| {
            if n == when {
                c.bus.write32(at, value);
            }
        });
        c.g[A0][0] = pointer(r, OBJECT);
        c.g[A1][0] = pointer(r, BANK);
        c.g[A2][0] = pointer(r, idx);
        c.g[A3][0] = pointer(r, OTHER);
    }

    #[test]
    fn spch_notify_part_callback_boundary() {
        driver_fakes::check(Row {
            entry: 0x003d_b040,
            table: TYPED,
            seeds: 3000,
            unwind_seeds: 90,
            fixture: notify_fixture,
            exits: &[
                (&[], None),
                (&[VIRTUAL_A], None),
                (&[VIRTUAL_A, VIRTUAL_B], None),
                (&[VIRTUAL_A; 5], None),
            ],
            kept: &[],
            watch: &[0x0044_ff80..0x0045_0000],
        });
    }
}
