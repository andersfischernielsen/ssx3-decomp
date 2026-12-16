//! `bankmonitor_3` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-3`): the music
//! player's loop-bank load, current-song getters/setters and song-data loader, the bank monitor's
//! parameter callback and instance creation, the speech stream/update helpers, the PATH platform
//! volume/lookup helpers, the PATH event queue service, the PATH track lookup and the SPCH part
//! table callback.
//!
//! The music player, song instances, bank monitors, speech system, PATH platform table, PATH
//! players and the SPCH hook table stay in guest RAM at their addresses and layout because other
//! areas are still register-level; fields are accessed through named offsets. Calls to every other
//! function stay `gcall`s by address, so the call logs match the old bodies' (the same-file
//! SongInstance_GetDuckToLoops call is by address too, until old bodies are deleted).
//!
//! The two scratch slots the old bodies hand to legacy callees are stack locals of the old
//! frame's size at the old offsets: the 0x100-byte bank-name buffer of
//! `MusicPlayer_LoadLoopBank` and the 0x10-byte time word of `SPCH_NotifyPartCallback`.
//! `BankMonitor_AddInstance` writes the 8-byte parameter pair through the old unaligned
//! `sdl`/`sdr` pair (`write_u64_unaligned`), and `PATH_ServiceQueues` keeps the old loop's
//! signed 64-bit comparisons and removal mode words (3 done, 1 timed out).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from the
//! two scratch buffers), event delivery in the loops beyond the old `event_due` back-edge checks
//! (native code charges no cycles), the stale argument registers the old bodies leave behind for
//! callees that do not read them, the `v0` leftovers of void functions, and the dead stack copies
//! (`SPCH_NotifyPartCallback`'s 3-word event copy) and FPU residue (`f0` left at -1.0f by
//! `BankMonitor_AddInstance`, the `f1` of `SpeechInstance_IsStreamReady`).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SONG_INSTANCE_PICK_RANDOM_LOOP: u32 = 0x002b_24c0;
const SPRINTF: u32 = 0x0041_7828;
const SND_BANK_LOAD_2: u32 = 0x0028_bd10;
const SONG_INSTANCE_GET_DUCK_TO_LOOPS: u32 = 0x002b_4868;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SONG_INSTANCE_GET_MS_TO_NEXT_BEAT: u32 = 0x002b_2718;
const ASYNC_FILE_CANCEL: u32 = 0x003d_faf0;
const ASYNC_FILE_GET_RESULT: u32 = 0x003d_f9d8;
const ASYNC_FILE_LOADAT: u32 = 0x003d_f748;
const EA_FILE_LOAD_FILE_INTO_EX: u32 = 0x003e_1b68;
const ASYNC_FILE_IS_DONE: u32 = 0x003d_f980;
const SPCH_FIND_BANK_SUB_ID: u32 = 0x003d_8330;
const SSX_AUDIO_SYSTEM_GET_INSTANCE: u32 = 0x0028_b180;
const PATH_PLAT_REFRESH_STATUS: u32 = 0x002a_efa8;
const SND_SET_VOLUME: u32 = 0x003b_85f0;
const SNDSTRM_SET_VOLUME: u32 = 0x003b_7e70;
const STREAM_ARRAY_GET_STATE: u32 = 0x002a_ae08;
const STREAM_ARRAY_IS_PLAYING: u32 = 0x002a_b028;
const STREAM_ARRAY_GET_TIME_REMAINING: u32 = 0x002a_ae78;
const SPEECH_INSTANCE_UPDATE: u32 = 0x002a_fc88;
const SPEECH_SYSTEM_TICK_EVENT_CONTEXTS: u32 = 0x002b_1720;
const PATH_REMOVE_EVENT: u32 = 0x003d_1ba8;
const PATH_SERVICE_QUEUE: u32 = 0x003d_1d28;
const BANK_MONITOR_FIND_FREE_INSTANCE: u32 = 0x002a_cf60;
const BANK_MONITOR_INSTANCE_RESET: u32 = 0x002a_bb38;
const BANK_MONITOR_INSTANCE_UPDATE_DISTANCE: u32 = 0x002a_bd48;
const AUDIO_DEBUG_PRINTF: u32 = 0x002b_9100;
const SND_STOP: u32 = 0x003b_89e0;
const SNDMIDI_STOP: u32 = 0x003b_9920;

// --- Guest data. -------------------------------------------------------------------------------

/// `MusicPlayer`: the current song instance (`+0x408`), the playing flag (`+0x418`). The song
/// instance's fields used here: the base pointer (`+0`), the loop-name offset (`+0x34`), the
/// loop-load flag (`+0x38`), the loop count (`+0x40` of the first word's target), the duck count
/// (`+0x94`), the sed value (`+0x98`), the tag (`+0x58`), and its name at `+0x60`.
const MP_SONG: u32 = 0x408;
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
const SONG_SELECTED_INDEX: u32 = 0x3f0;
const SONG_SELECTED_TABLE: u32 = 0x4;
const SONG_ENABLE_MASK: u32 = 0x3f8;
const SONG_SELECTED_SED: u32 = 0x98;
/// The 64-bit loop-name/song-name format string (`"%s%s"`).
const LOOP_FORMAT: u32 = 0x004a_36e0;

/// `MusicPlayer_LoadSongData`: the file size word (`+0x5434`) and the async handle (`+0x5438`).
const MP_SONG_FILE_SIZE: u32 = 0x5434;
const MP_SONG_FILE_HANDLE: u32 = 0x5438;

/// `BankMonitor`: the current option slot (`+0x1c`), the inline source positions (`+0x24`), the
/// static-position flags (`+0x34`), the parameter callback table (`+0x3c`), the inline parameter
/// pairs (`+0x40`), the per-slot tables (`+0x60`..`+0x84`), the re-entry count (`+0x8dc`) and the
/// 64 instances of 0xc0 bytes (`+0x8ec`).
const BM_KIND: u32 = 0x1c;
const BM_SOURCES: u32 = 0x24;
const BM_TABLE_FADE: u32 = 0x34;
const BM_TABLE_SLOT: u32 = 0x3c;
const BM_PARAMS: u32 = 0x40;
const BM_TABLE_80: u32 = 0x60;
const BM_TABLE_84: u32 = 0x64;
const BM_TABLE_88: u32 = 0x68;
const BM_TABLE_8C: u32 = 0x6c;
const BM_TABLE_94: u32 = 0x74;
const BM_TABLE_98: u32 = 0x78;
const BM_TABLE_9C: u32 = 0x7c;
const BM_TABLE_A0: u32 = 0x80;
const BM_TABLE_A4: u32 = 0x84;
const BM_ADD_COUNT: u32 = 0x8dc;
const BM_INSTANCES: u32 = 0x8ec;
const BM_INSTANCE_SIZE: u32 = 0xc0;

/// A `BankMonitor` instance: type (`+0`), handle (`+4`), active flag (`+8`), close state (`+0x58`),
/// slot (`+0x60`), base volume (`+0x64`), position pointer (`+0x68`), copied position (`+0x70`),
/// floats/words/params written by `AddInstance` (`+0x80`..`+0xa8`), close state (`+0x58`).
const BMI_TYPE: u32 = 0x0;
const BMI_ID: u32 = 0x4;
const BMI_ACTIVE: u32 = 0x8;
const BMI_CLOSE_LOCKED: u32 = 0x58;
const BMI_SLOT: u32 = 0x60;
const BMI_VOLUME: u32 = 0x64;
const BMI_SOURCE: u32 = 0x68;
const BMI_SOURCE_COPY: u32 = 0x70;
const BMI_F80: u32 = 0x80;
const BMI_F84: u32 = 0x84;
const BMI_F88: u32 = 0x88;
const BMI_F8C: u32 = 0x8c;
const BMI_F90: u32 = 0x90;
const BMI_F94: u32 = 0x94;
const BMI_F98: u32 = 0x98;
const BMI_F9C: u32 = 0x9c;
const BMI_FA0: u32 = 0xa0;
const BMI_FA4: u32 = 0xa4;
const BMI_PARAMS: u32 = 0xa8;
/// "Out of BankMonitor instances" warning message (`bxLogPrintf` format string).
const BM_FULL_MESSAGE: u32 = 0x0048_3250;
const MINUS_ONE_F32: u32 = 0xbf80_0000;

/// `SPCHI_hooks` callback slot at `0x450000 - 0x70 + 8`.
const SPCH_HOOKS_B040_CB: u32 = 0x0044_ff98;

/// `PATH_PlatTrack` tables: the player records at `0x4d3e98`, fields stream handle (`+0`), pending
/// volume (`+8`), current volume (`+0xc`), sound flag (`+0x64`), dirty flag (`+0x65`), sound channel
/// pointer (`+0x6c`), the 24 path-player slots at `0x517610` (0x928 bytes each, class mask `+0x30`,
/// loaded word `+0x34`, voices `+0x58`), and the selected PATH player (`+0xbe0` state pointer,
/// `+0xbc8` tick, queues `+0xdc`, queue count `+0x91c`).
const PLAT_PLAYERS: u32 = 0x004d_3e98;
const PLAT_HANDLE: u32 = 0x0;
const PLAT_PENDING: u32 = 0x8;
const PLAT_CURRENT: u32 = 0xc;
const PLAT_IS_SOUND: u32 = 0x64;
const PLAT_DIRTY: u32 = 0x65;
const PLAT_SOUND: u32 = 0x6c;
const PLAT_MON_VALUE: u32 = 0x54;
const PLAT_MON_STALE: u32 = 0x65;
const PLAT_MON_SUB_COUNT: u32 = 0x66;
const PLAT_MON_SUBS: u32 = 0x6c;
const PLAT_SUB_SIZE: u32 = 0xc;
const PLAT_SUB_HANDLE: u32 = 0x4;
const PLAT_SUB_VALUE: u32 = 0x8;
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
/// speech-system pointer at `gp + 0x6c4`, whose first word is the stream array. A stream in state 1
/// with less than 500 ms left is ready.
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

/// Run `f` with a scratch frame of `size` bytes below `sp`; restore `sp` only when `f` succeeded.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// `table[kind]` word at `this + field` (the kind is re-read from `this + 0x1c` each time).
fn kind_word(c: &mut Cpu, this: u32, field: u32) -> u32 {
    let kind = rd32(c, this.wrapping_add(BM_KIND));
    let base = rd32(c, this.wrapping_add(field));
    rd32(c, base.wrapping_add(kind.wrapping_shl(2)))
}

// --- Music player / song instance leaves and calls. --------------------------------------------

/// `void MusicPlayer_LoadLoopBank(MusicPlayer* self)` (0x2b43d8): pick a random loop of the
/// current song, build its bank name into the 0x100-byte buffer and queue the bank load.
pub fn music_player_load_loop_bank(c: &mut Cpu, this: u32) -> R<()> {
    let song = rd32(c, this.wrapping_add(MP_SONG));
    if song == 0 {
        return Ok(());
    }
    let loop_obj = rd32(c, song.wrapping_add(SONG_FIELD0));
    let has_loop = rd32(c, loop_obj.wrapping_add(SONG_LOOP_COUNT));
    let loop_offset = rd32(c, song.wrapping_add(SONG_LOOP_OFFSET));
    if has_loop == 0 {
        return Ok(());
    }
    with_stack(c, 0x100, |c, buffer| {
        let index = gcall(c, SONG_INSTANCE_PICK_RANDOM_LOOP, [song])?;
        let song = rd32(c, this.wrapping_add(MP_SONG));
        let offset = index.wrapping_shl(5).wrapping_add(0x44);
        let field0 = rd32(c, song.wrapping_add(SONG_FIELD0));
        let arg3 = field0.wrapping_add(offset);
        gcall(
            c,
            SPRINTF,
            [buffer, LOOP_FORMAT, song.wrapping_add(SONG_NAME), arg3],
        )?;
        let this_field0 = rd32(c, this);
        let load_target = rd32(c, this_field0);
        gcall(
            c,
            SND_BANK_LOAD_2,
            [load_target, loop_offset, buffer, 0x100],
        )?;
        let song = rd32(c, this.wrapping_add(MP_SONG));
        wr32(c, song.wrapping_add(SONG_LOOP_LOADED), 1);
        Ok(())
    })
}

/// `int MusicPlayer_SetSongField50(MusicPlayer* self)` (0x2b46d0): sets the current song's
/// `+0x50` word to 1 when there is one; returns 1.
pub fn music_player_set_song_field50(c: &mut Cpu, this: u32) -> u32 {
    let song = rd32(c, this.wrapping_add(MP_SONG));
    if song != 0 {
        wr32(c, song.wrapping_add(SONG_FIELD50), 1);
    }
    1
}

/// `int MusicPlayer_AreLoopsActive(MusicPlayer* this)` (0x2b46e8): the flag at `+0x4c` of the
/// active stream, or 0 when there is none.
pub fn music_player_are_loops_active(c: &mut Cpu, this: u32) -> u32 {
    let stream = rd32(c, this.wrapping_add(MP_SONG));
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
    if rd32(c, this.wrapping_add(MP_ACTIVE)) == 0 {
        return Ok(1);
    }
    let song = rd32(c, this.wrapping_add(MP_SONG));
    if song == 0 {
        return Ok(1);
    }
    gcall(c, SONG_INSTANCE_GET_DUCK_TO_LOOPS, [song])
}

/// `int SongInstance_GetSedValue(SongInstance* s)` (0x2b48b8): read `+0x98` of the owning song.
pub fn song_instance_get_sed_value(c: &mut Cpu, this: u32) -> u32 {
    let owner = rd32(c, this);
    rd32(c, owner.wrapping_add(SONG_SED_VALUE))
}

/// `int MusicPlayer_GetSelectedSongSedValue(MusicPlayer* mp)` (0x2b4908): the sed value of the
/// currently selected song.
pub fn music_player_get_selected_song_sed_value(c: &mut Cpu, this: u32) -> u32 {
    let index = rd32(c, this.wrapping_add(SONG_SELECTED_INDEX));
    let at = this
        .wrapping_add(index.wrapping_shl(2))
        .wrapping_add(SONG_SELECTED_TABLE);
    let song = rd32(c, at);
    rd32(c, song.wrapping_add(SONG_SELECTED_SED))
}

/// `float MusicPlayer_GetMsToNextBeat(MusicPlayer* self)` (0x2b4920): milliseconds to the next
/// beat of the playing song, 0 while idle.
pub fn music_player_get_ms_to_next_beat(c: &mut Cpu, this: u32) -> R<u32> {
    if rd32(c, this.wrapping_add(MP_ACTIVE)) == 0 {
        return Ok(0);
    }
    gcall(c, SND_LOCK, [this])?;
    let song = rd32(c, this.wrapping_add(MP_SONG));
    gcall(c, SONG_INSTANCE_GET_MS_TO_NEXT_BEAT, [song])?;
    let value = c.f[0];
    gcall(c, SND_UNLOCK, [])?;
    Ok(value)
}

/// `void MusicPlayer_SetSongTag(MusicPlayer* this, int tag)` (0x2b49c0): store `tag` at `+0x58`
/// of the current song, when the player has one and is active.
pub fn music_player_set_song_tag(c: &mut Cpu, this: u32, tag: u32) {
    if rd32(c, this.wrapping_add(MP_ACTIVE)) != 0 {
        let song = rd32(c, this.wrapping_add(MP_SONG));
        if song != 0 {
            wr32(c, song.wrapping_add(SONG_TAG), tag);
        }
    }
}

/// `int MusicPlayer_GetSongTag(MusicPlayer* self)` (0x2b49e0): the current song's tag, or -1 while
/// the player holds no tagged song.
pub fn music_player_get_song_tag(c: &mut Cpu, this: u32) -> u32 {
    if rd32(c, this.wrapping_add(MP_ACTIVE)) != 0 {
        let song = rd32(c, this.wrapping_add(MP_SONG));
        if song != 0 {
            return rd32(c, song.wrapping_add(SONG_TAG));
        }
    }
    u32::MAX
}

/// `void MusicPlayer_SetSongField5c(MusicPlayer* this, int value)` (0x2b4a08): store `value` at
/// `+0x5c` of the current song, when there is one.
pub fn music_player_set_song_field5c(c: &mut Cpu, this: u32, value: u32) {
    let song = rd32(c, this.wrapping_add(MP_SONG));
    if song != 0 {
        wr32(c, song.wrapping_add(SONG_FIELD5C), value);
    }
}

/// `void MusicPlayer_LoadSongData(MusicPlayer* m, void* file, int mode)` (0x2b4a20): cancel any
/// pending load, then load the buffer either through the async file handle (mode 0) or directly
/// into the engine file.
pub fn music_player_load_song_data(c: &mut Cpu, this: u32, file: u32, mode: u64) -> R<()> {
    let handle = rd32(c, this.wrapping_add(MP_SONG_FILE_HANDLE));
    if handle != 0 {
        gcall(c, ASYNC_FILE_CANCEL, [handle])?;
        let handle = rd32(c, this.wrapping_add(MP_SONG_FILE_HANDLE));
        gcall(c, ASYNC_FILE_GET_RESULT, [handle, 0, 0])?;
    }
    let size_field = rd32(c, this.wrapping_add(MP_SONG_FILE_SIZE));
    if mode == 0 {
        let handle = gcall(c, ASYNC_FILE_LOADAT, [file, size_field, 0x6400])?;
        wr32(c, this.wrapping_add(MP_SONG_FILE_HANDLE), handle);
    } else {
        gcall(c, EA_FILE_LOAD_FILE_INTO_EX, [file, size_field, 0x6400])?;
    }
    Ok(())
}

/// `int MusicPlayer_IsSongDataLoaded(MusicPlayer* self, int force)` (0x2b4aa0): true when forced or
/// the async handle's result is 1.
pub fn music_player_is_song_data_loaded(c: &mut Cpu, this: u32, force: u64) -> R<u32> {
    if force != 0 {
        return Ok(1);
    }
    let handle = rd32(c, this.wrapping_add(MP_SONG_FILE_HANDLE));
    if handle == 0 {
        return Ok(0);
    }
    gcall(c, ASYNC_FILE_IS_DONE, [handle])?;
    let result = c.g[V0][0];
    Ok((result == 1) as u32)
}

/// `bool MusicPlayer_IsCurrentSongEnabled(MusicPlayer* mp)` (0x2b4af0): whether the bit for the
/// current song is set in the 64-bit enable mask at `+0x3f8`.
pub fn music_player_is_current_song_enabled(c: &mut Cpu, this: u32) -> u32 {
    let bit = c.lw(this.wrapping_add(SONG_SELECTED_INDEX));
    let mask = c.ld(this.wrapping_add(SONG_ENABLE_MASK));
    ((mask >> ((bit & 63) as u32)) & 1) as u32
}

/// `void BankMonitor_SetParamCallback(BankMonitor* m, void* cb, ...)` (0x2b9ce0): store `cb`
/// unaligned at `m + (*(m+0x1c) << 3) + 0x40`.
pub fn bank_monitor_set_param_callback(c: &mut Cpu, this: u32, callback: u64) {
    let kind = rd32(c, this.wrapping_add(BM_KIND));
    let dest = this
        .wrapping_add(kind.wrapping_shl(3))
        .wrapping_add(BM_PARAMS);
    Addr(dest).write_u64_unaligned(c, callback);
}

// --- SPCH part callback. -----------------------------------------------------------------------

/// `void SPCH_NotifyPartCallback(void* ctx, SPCH_Bank* data, int idx, void* callbackTable)`
/// (0x3db040): walk the bank's parts and, for each type 0/3 event whose argument index is found in
/// the variant's track, call the hook callback with the table value and the hook's sub-id word.
pub fn spch_notify_part_callback(c: &mut Cpu, ctx: u32, data: u32, idx: u32, table: u32) -> R<()> {
    if rd32(c, SPCH_HOOKS_B040_CB) == 0 {
        return Ok(());
    }
    with_stack(c, 0x10, |c, time_slot| {
        gcall(c, SPCH_FIND_BANK_SUB_ID, [ctx, time_slot])?;
        let data6 = c.lbu(data.wrapping_add(SPCH_BANK_TAG_OFFSET)) as u32;
        let count = (c.lbu(data.wrapping_add(SPCH_BANK_COUNT)) as u32) & 0xf;
        let variant_off = c.lhu(
            data.wrapping_add(SPCH_BANK_VARIANTS)
                .wrapping_add(idx.wrapping_shl(1)),
        ) as u32;
        let track = data.wrapping_add(variant_off.wrapping_shl(2));
        let events_off = (data6.wrapping_mul(2).wrapping_add(3) & 0x3fc).wrapping_add(0xc);
        let events = data.wrapping_add(events_off);
        let time = rd32(c, time_slot);
        if count == 0 {
            return Ok(());
        }
        let mut i: u32 = 0;
        loop {
            let event = events.wrapping_add(i.wrapping_mul(SPCH_EVENT_SIZE));
            let tag_id = c.lbu(event) as u32;
            let arg_index = c.lbu(event.wrapping_add(1)) as u32;
            let kind = c.lbu(event.wrapping_add(2)) as u32;
            if kind == 0 || kind == 3 {
                let n = (c.lbu(track.wrapping_add(SPCH_TRACK_COUNT)) as u32) >> 2;
                let mut found = false;
                let mut k: u32 = 0;
                while k < n {
                    let ent_off = (c.lbu(track.wrapping_add(SPCH_TRACK_ENTRIES).wrapping_add(k))
                        as u32)
                        .wrapping_shl(2);
                    let ent = track.wrapping_add(ent_off);
                    if (c.lbu(ent.wrapping_add(SPCH_ENTRY_ARG)) as u32) == arg_index {
                        found = true;
                        break;
                    }
                    let mut cidx: u32 = 0;
                    while cidx < 4 {
                        let cond =
                            c.lbu(ent.wrapping_add(SPCH_ENTRY_CONDS).wrapping_add(cidx)) as u32;
                        if cond == arg_index {
                            found = true;
                            break;
                        }
                        cidx += 1;
                    }
                    if found {
                        break;
                    }
                    k += 1;
                }
                if found {
                    let callback = rd32(c, SPCH_HOOKS_B040_CB);
                    let value = rd32(c, table.wrapping_add(arg_index.wrapping_shl(2)));
                    gcall(c, callback, [ctx, tag_id, value, time])?;
                }
            }
            i = i.wrapping_add(1);
            if (i as i64) < (count as i64) {
                if event_due(c) {
                    deliver_event_here(c, 0x003d_b0d0);
                }
            } else {
                break;
            }
        }
        Ok(())
    })
}

// --- PATH platforms. ---------------------------------------------------------------------------

/// `int PATH_PlatSetVolume(int path, int volume)` (0x2af6c0): set the volume of a playing
/// path-music stream. Returns 0 when audio is off, -8 when another change is pending, else clears
/// the pending volume and (when the volume differs and both are non-negative) sets it under the
/// sound lock.
pub fn path_plat_set_volume(c: &mut Cpu, path: u32, volume: u64) -> R<u32> {
    let slot_addr = path.wrapping_shl(2).wrapping_add(PLAT_PLAYERS);
    let player = rd32(c, slot_addr);
    gcall(c, SSX_AUDIO_SYSTEM_GET_INSTANCE, [slot_addr])?;
    let audio = c.g[V0][0] as u32;
    if rd32(c, audio.wrapping_add(AUDIO_ENABLED)) == 0 {
        return Ok(0);
    }
    if c.lb(player.wrapping_add(PLAT_DIRTY)) != 0 {
        gcall(c, PATH_PLAT_REFRESH_STATUS, [0])?;
    }
    let pending = c.lw(player.wrapping_add(PLAT_PENDING));
    let current = c.lw(player.wrapping_add(PLAT_CURRENT));
    if (pending as i64) >= 0 && pending != current {
        return Ok(0xffff_fff8);
    }
    wr32(c, player.wrapping_add(PLAT_PENDING), u32::MAX);
    if current == volume {
        return Ok(0);
    }
    if (volume as i64) < 0 {
        return Ok(0);
    }
    if (current as i64) < 0 {
        return Ok(0);
    }
    gcall(c, SND_LOCK, [])?;
    if c.lb(player.wrapping_add(PLAT_IS_SOUND)) != 0 {
        let sound = rd32(c, player.wrapping_add(PLAT_SOUND));
        let handle = rd32(c, sound.wrapping_add(4));
        gcall(c, SND_SET_VOLUME, [handle, volume as u32])?;
    } else {
        let stream = rd32(c, player.wrapping_add(PLAT_HANDLE));
        gcall(c, SNDSTRM_SET_VOLUME, [stream, volume as u32])?;
    }
    gcall(c, SND_UNLOCK, [])?;
    wr32(c, player.wrapping_add(PLAT_CURRENT), volume as u32);
    Ok(0)
}

// --- Speech. -----------------------------------------------------------------------------------

/// `int SpeechInstance_IsStreamReady(SpeechInstance* this)` (0x2b0290): 1 when the stream slot is
/// idle (state 0); for state 1, 1 when playing with less than 500 ms left; 0 otherwise.
pub fn speech_instance_is_stream_ready(c: &mut Cpu, this: u32) -> R<u32> {
    let speech = rd32(c, gp(c, SPEECH_GP));
    let array = rd32(c, speech);
    let slot = rd32(c, this.wrapping_add(SPEECH_STREAM_SLOT));
    gcall(c, STREAM_ARRAY_GET_STATE, [array, slot])?;
    let state = c.g[V0][0];
    if state == 0 {
        return Ok(1);
    }
    if state != 1 {
        return Ok(0);
    }
    let speech = rd32(c, gp(c, SPEECH_GP));
    let array = rd32(c, speech);
    let slot = rd32(c, this.wrapping_add(SPEECH_STREAM_SLOT));
    gcall(c, STREAM_ARRAY_IS_PLAYING, [array, slot])?;
    let playing = c.g[V0][0];
    let speech = rd32(c, gp(c, SPEECH_GP));
    if playing == 0 {
        return Ok(0);
    }
    let array = rd32(c, speech);
    let slot = rd32(c, this.wrapping_add(SPEECH_STREAM_SLOT));
    gcall(c, STREAM_ARRAY_GET_TIME_REMAINING, [array, slot])?;
    let remaining = FpuF32(c.f[0]).to_i32() as i64;
    Ok((remaining < READY_REMAINING) as u32)
}

/// `void SpeechSystem_Update(SpeechSystem* self)` (0x2b0c78): update both speech instances (empty
/// slots skipped), then tick the event contexts.
pub fn speech_system_update(c: &mut Cpu, this: u32) -> R<()> {
    let mut instances = rd32(c, this.wrapping_add(SPEECH_INSTANCES));
    let mut i: i64 = 0;
    loop {
        let slot_addr = (i as u32).wrapping_shl(2).wrapping_add(instances);
        let instance = rd32(c, slot_addr);
        if instance != 0 {
            gcall(c, SPEECH_INSTANCE_UPDATE, [instance, i as u32])?;
        }
        i = (i as u32).wrapping_add(1) as i32 as i64;
        if i < 2 {
            instances = rd32(c, this.wrapping_add(SPEECH_INSTANCES));
            if event_due(c) {
                deliver_event_here(c, 0x002b_0c98);
            }
        } else {
            gcall(c, SPEECH_SYSTEM_TICK_EVENT_CONTEXTS, [this])?;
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
            gcall(c, PATH_REMOVE_EVENT, [index as u32, remove])?;
            index = ((index as u32).wrapping_sub(1) as i32) as i64;
        } else {
            let added = gcall(c, PATH_SERVICE_QUEUE, [index as u32])?;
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
    let count = rd32(c, this.wrapping_add(BM_ADD_COUNT)).wrapping_add(1);
    wr32(c, this.wrapping_add(BM_ADD_COUNT), count);
    let count_arg = rd32(c, this.wrapping_add(BM_ADD_COUNT));
    gcall(c, BANK_MONITOR_FIND_FREE_INSTANCE, [this, count_arg])?;
    let free_full = c.g[V0][0];
    let mut instance = 0u32;
    if (free_full as i64) < 0 {
        gcall(c, AUDIO_DEBUG_PRINTF, [BM_FULL_MESSAGE])?;
        if kind == 1 {
            gcall(c, SND_STOP, [id as u32])?;
        } else if kind == 2 {
            gcall(c, SNDMIDI_STOP, [id as u32])?;
        }
    } else {
        let instances = rd32(c, this.wrapping_add(BM_INSTANCES));
        let inst = instances.wrapping_add((free_full as u32).wrapping_mul(BM_INSTANCE_SIZE));
        instance = inst;
        gcall(c, BANK_MONITOR_INSTANCE_RESET, [inst])?;
        wr32(c, inst.wrapping_add(BMI_TYPE), kind as u32);
        wr32(c, inst.wrapping_add(BMI_ID), id as u32);
        let kind_ix = rd32(c, this.wrapping_add(BM_KIND));
        let slot_base = rd32(c, this.wrapping_add(BM_TABLE_SLOT));
        let slot = rd32(c, slot_base.wrapping_add(kind_ix.wrapping_shl(2)));
        wr32(c, inst.wrapping_add(BMI_VOLUME), volume);
        wr32(c, inst.wrapping_add(BMI_SLOT), slot);
        let kind_ix = rd32(c, this.wrapping_add(BM_KIND));
        let source = rd32(
            c,
            this.wrapping_add(BM_SOURCES)
                .wrapping_add(kind_ix.wrapping_shl(2)),
        );
        wr32(c, inst.wrapping_add(BMI_SOURCE), source);
        let kind_ix = rd32(c, this.wrapping_add(BM_KIND));
        let pair = this.wrapping_add(kind_ix.wrapping_shl(3));
        let lo = c.lwu(pair.wrapping_add(BM_PARAMS)) as u32;
        let hi = c.lwu(pair.wrapping_add(BM_PARAMS + 4)) as u32;
        Addr(inst.wrapping_add(BMI_PARAMS))
            .write_u64_unaligned(c, (lo as u64) | ((hi as u64) << 32));
        let w = kind_word(c, this, BM_TABLE_80);
        wr32(c, inst.wrapping_add(BMI_F80), w);
        let w = kind_word(c, this, BM_TABLE_84);
        wr32(c, inst.wrapping_add(BMI_F84), w);
        let fade = kind_word(c, this, BM_TABLE_FADE);
        if fade != 0 {
            let source = rd32(c, inst.wrapping_add(BMI_SOURCE));
            let quad = c.bus.read128(source);
            wr32(
                c,
                inst.wrapping_add(BMI_SOURCE),
                inst.wrapping_add(BMI_SOURCE_COPY),
            );
            c.bus.write128(inst.wrapping_add(BMI_SOURCE_COPY), quad);
        }
        let kind_ix = rd32(c, this.wrapping_add(BM_KIND));
        let p1 = rd32(c, this.wrapping_add(BM_TABLE_88)).wrapping_add(kind_ix.wrapping_shl(2));
        let locked = rd32(c, inst.wrapping_add(BMI_CLOSE_LOCKED));
        let f1 = c.bus.read32(p1);
        c.bus.write32(inst.wrapping_add(BMI_F88), f1);
        let kind_ix = rd32(c, this.wrapping_add(BM_KIND));
        let p2 = rd32(c, this.wrapping_add(BM_TABLE_8C)).wrapping_add(kind_ix.wrapping_shl(2));
        let f2 = c.bus.read32(p2);
        c.bus.write32(inst.wrapping_add(BMI_F8C), f2);
        let w = kind_word(c, this, BM_TABLE_94);
        wr32(c, inst.wrapping_add(BMI_F94), w);
        let w = kind_word(c, this, BM_TABLE_98);
        wr32(c, inst.wrapping_add(BMI_F98), w);
        let w9c = {
            let kind_ix = rd32(c, this.wrapping_add(BM_KIND));
            let p = rd32(c, this.wrapping_add(BM_TABLE_9C)).wrapping_add(kind_ix.wrapping_shl(2));
            rd32(c, p)
        };
        if locked == 0 {
            wr32(c, inst.wrapping_add(BMI_F9C), w9c);
        }
        c.bus.write32(inst.wrapping_add(BMI_F90), MINUS_ONE_F32);
        let w = kind_word(c, this, BM_TABLE_A0);
        wr32(c, inst.wrapping_add(BMI_FA0), w);
        let w = kind_word(c, this, BM_TABLE_A4);
        wr32(c, inst.wrapping_add(BMI_FA4), w);
        let kind_ix = rd32(c, this.wrapping_add(BM_KIND));
        let source2 = rd32(
            c,
            this.wrapping_add(BM_SOURCES)
                .wrapping_add(kind_ix.wrapping_shl(2)),
        );
        if source2 != 0 {
            gcall(c, BANK_MONITOR_INSTANCE_UPDATE_DISTANCE, [inst, this])?;
        }
        let active = (!(id as u32)) >> 31;
        wr32(c, inst.wrapping_add(BMI_ACTIVE), active);
    }
    let left = rd32(c, this.wrapping_add(BM_ADD_COUNT)).wrapping_sub(1);
    wr32(c, this.wrapping_add(BM_ADD_COUNT), left);
    Ok(instance)
}

/// `int PATH_PlatGetQueuedEntryValue(int slot, int sub)` (0x2aeaa8): looks up monitor `slot`
/// (refreshing every monitor first when its status is stale); `sub < 0` returns the monitor's own
/// value, otherwise sub-entry `sub`'s value, or -8 when out of range or the entry has no handle.
pub fn path_plat_get_queued_entry_value(c: &mut Cpu, slot: u32, sub: u64) -> R<u32> {
    let slot_addr = slot.wrapping_shl(2).wrapping_add(PLAT_PLAYERS);
    let monitor = rd32(c, slot_addr);
    if monitor != 0 && c.lb(monitor.wrapping_add(PLAT_MON_STALE)) != 0 {
        gcall(c, PATH_PLAT_REFRESH_STATUS, [0])?;
    }
    if (sub as i64) >= 0 {
        let count = c.lb(monitor.wrapping_add(PLAT_MON_SUB_COUNT)) as i64;
        if (sub as i64) >= count {
            return Ok(0xffff_fff8);
        }
        let subs = rd32(c, monitor.wrapping_add(PLAT_MON_SUBS));
        let entry = subs.wrapping_add((sub as u32).wrapping_mul(PLAT_SUB_SIZE));
        let handle = c.lw(entry.wrapping_add(PLAT_SUB_HANDLE)) as i64;
        if handle < 0 {
            return Ok(0xffff_fff8);
        }
        Ok(rd32(c, entry.wrapping_add(PLAT_SUB_VALUE)))
    } else {
        Ok(rd32(c, monitor.wrapping_add(PLAT_MON_VALUE)))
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

#[allow(dead_code)]
fn a_music_player_load_loop_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_load_loop_bank(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_music_player_set_song_field50(c: &mut Cpu) {
    let v = music_player_set_song_field50(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_music_player_are_loops_active(c: &mut Cpu) {
    let v = music_player_are_loops_active(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_song_instance_get_duck_to_loops(c: &mut Cpu) {
    let v = song_instance_get_duck_to_loops(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_music_player_get_duck_to_loops(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_get_duck_to_loops(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_song_instance_get_sed_value(c: &mut Cpu) {
    let v = song_instance_get_sed_value(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_music_player_get_selected_song_sed_value(c: &mut Cpu) {
    let v = music_player_get_selected_song_sed_value(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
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
    music_player_set_song_tag(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_music_player_get_song_tag(c: &mut Cpu) {
    let v = music_player_get_song_tag(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_music_player_set_song_field5c(c: &mut Cpu) {
    music_player_set_song_field5c(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_music_player_load_song_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_load_song_data(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_music_player_is_song_data_loaded(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_is_song_data_loaded(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_music_player_is_current_song_enabled(c: &mut Cpu) {
    let v = music_player_is_current_song_enabled(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_bank_monitor_set_param_callback(c: &mut Cpu) {
    bank_monitor_set_param_callback(c, arg(c, 0), arg64(c, 1));
    ret(c);
}

#[allow(dead_code)]
fn a_spch_notify_part_callback(c: &mut Cpu) {
    if c.pc != 0x003d_b040 {
        let pc = c.pc;
        c.jump_out(pc, 0x003d_b040, 0x003d_b204);
        return;
    }
    let ra = c.g[RA][0];
    let r = spch_notify_part_callback(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_path_plat_set_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_set_volume(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_speech_instance_is_stream_ready(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_instance_is_stream_ready(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_speech_system_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_system_update(c, arg(c, 0));
    done_void(c, ra, r);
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
    let v = path_find_track(c, arg64(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_bank_monitor_add_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_monitor_add_instance(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg64(c, 3));
    done_u32(c, ra, r);
}

fn a_path_plat_get_queued_entry_value(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_plat_get_queued_entry_value(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};

    const GATE: u32 = DATA + 0x21b0;
    const MAGIC: u32 = 0x5e20_000c;
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;

    const CFG_FREE: u32 = 0x00;
    const CFG_AUDIO: u32 = 0x04;
    const CFG_STATE: u32 = 0x08;
    const CFG_PLAYING: u32 = 0x0c;
    const CFG_REMAIN: u32 = 0x10;
    const CFG_LOOP_INDEX: u32 = 0x14;
    const CFG_NEW34: u32 = 0x18;
    const CFG_NEWFIELD0: u32 = 0x1c;
    const CFG_MUTATE: u32 = 0x20;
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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_pick_loop s08 OVERRIDE_002B24C0 f_002b24c0__generated |c| {
            if c.bus.read32(CFG + CFG_MUTATE) != 0 {
                let song = c.g[A0][0] as u32;
                let new34 = c.bus.read32(CFG + CFG_NEW34);
                let newf0 = c.bus.read32(CFG + CFG_NEWFIELD0);
                c.bus.write32(song.wrapping_add(0x34), new34);
                c.bus.write32(song, newf0);
            }
            let v = c.bus.read32(CFG + CFG_LOOP_INDEX);
            answer(c, v)
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| answer(c, 0);
        fake_bank_load s07 OVERRIDE_0028BD10 f_0028bd10__generated |c| answer(c, 0);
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

    fn run_leaf(old: fn(&mut Cpu), typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            old,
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
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    // --- MusicPlayer_SetSongField50 / AreLoopsActive and song getters. --------------------------

    wrapped!(old_set_field50, ssx3_ee::s08::f_002b46d0__generated);
    wrapped!(new_set_field50, a_music_player_set_song_field50);

    // Branches: this+0x408 is zero (no write) or a song (writes 1 at +0x50); result always 1.
    #[test]
    fn music_player_set_song_field50_boundary() {
        run_leaf(old_set_field50, new_set_field50, &|c, r, seed| {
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

    wrapped!(old_are_loops_active, ssx3_ee::s08::f_002b46e8__generated);
    wrapped!(new_are_loops_active, a_music_player_are_loops_active);

    // Branches: no active stream (+0x408 zero -> 0), or a stream (reads +0x4c, a random signed
    // word).
    #[test]
    fn music_player_are_loops_active_boundary() {
        run_leaf(old_are_loops_active, new_are_loops_active, &|c, r, seed| {
            let this = DATA + 0x20000;
            let stream = DATA + 0x20800;
            fill(c, r, this, 0x420 / 4);
            fill(c, r, stream, 0x80 / 4);
            put32(c, this + 0x408, if seed % 2 == 0 { 0 } else { stream });
            c.g[A0][0] = sx(this);
        });
    }

    wrapped!(old_get_duck_le, ssx3_ee::s08::f_002b4868__generated);
    wrapped!(new_get_duck_le, a_song_instance_get_duck_to_loops);

    // One branch: owner pointer from the instance's +0, read +0x94 of the owner (random signed
    // word).
    #[test]
    fn song_instance_get_duck_to_loops_boundary() {
        run_leaf(old_get_duck_le, new_get_duck_le, &|c, r, _| {
            let inst = DATA + 0x20000;
            let owner = DATA + 0x20400;
            fill(c, r, owner, 0x100 / 4);
            put32(c, inst, if r.next_u32() % 2 == 0 { owner } else { 0 });
            c.g[A0][0] = sx(inst);
        });
    }

    wrapped!(old_get_sed_le, ssx3_ee::s08::f_002b48b8__generated);
    wrapped!(new_get_sed_le, a_song_instance_get_sed_value);

    // One branch: owner pointer from the instance's +0, read +0x98 of the owner.
    #[test]
    fn song_instance_get_sed_value_boundary() {
        run_leaf(old_get_sed_le, new_get_sed_le, &|c, r, _| {
            let inst = DATA + 0x20000;
            let owner = DATA + 0x20400;
            fill(c, r, owner, 0x100 / 4);
            put32(c, inst, if r.next_u32() % 2 == 0 { owner } else { 0 });
            c.g[A0][0] = sx(inst);
        });
    }

    wrapped!(old_get_selected_sed, ssx3_ee::s08::f_002b4908__generated);
    wrapped!(
        new_get_selected_sed,
        a_music_player_get_selected_song_sed_value
    );

    // One branch: index at mp+0x3f0 picks the song pointer at mp + 4*index + 4 and reads +0x98.
    #[test]
    fn music_player_get_selected_song_sed_value_boundary() {
        run_leaf(old_get_selected_sed, new_get_selected_sed, &|c, r, _| {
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
        run_leaf(
            ssx3_ee::s08::f_002b49c0__generated,
            a_music_player_set_song_tag,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let song = DATA + 0x20800;
                fill(c, r, this, 0x420 / 4);
                fill(c, r, song, 0x80 / 4);
                put32(c, this + 0x418, if seed % 4 == 0 { 0 } else { 1 });
                put32(c, this + 0x408, if seed % 4 == 1 { 0 } else { song });
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(r.next_u32());
            },
        );
    }

    wrapped!(old_get_tag, ssx3_ee::s08::f_002b49e0__generated);
    wrapped!(new_get_tag, a_music_player_get_song_tag);

    // Branches: inactive, active with no song (both -1), active with a song (its +0x58 word,
    // random signed).
    #[test]
    fn music_player_get_song_tag_boundary() {
        run_leaf(old_get_tag, new_get_tag, &|c, r, seed| {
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
        run_leaf(
            ssx3_ee::s08::f_002b4a08__generated,
            a_music_player_set_song_field5c,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let song = DATA + 0x20800;
                fill(c, r, this, 0x420 / 4);
                fill(c, r, song, 0x80 / 4);
                put32(c, this + 0x408, if seed % 2 == 0 { 0 } else { song });
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(r.next_u32());
            },
        );
    }

    wrapped!(old_song_enabled, ssx3_ee::s08::f_002b4af0__generated);
    wrapped!(new_song_enabled, a_music_player_is_current_song_enabled);

    // One branch: the bit at index +0x3f0 (signed word, masked to 6 bits) of the 64-bit mask at
    // +0x3f8.
    #[test]
    fn music_player_is_current_song_enabled_boundary() {
        run_leaf(old_song_enabled, new_song_enabled, &|c, r, _| {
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
        run_leaf(
            ssx3_ee::s08::f_002b9ce0__generated,
            a_bank_monitor_set_param_callback,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                fill(c, r, this, 0xc0 / 4);
                let kind = [0u32, 1, 2, 3][seed as usize % 4];
                put32(c, this + 0x1c, kind);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    // --- PATH_FindTrack. ------------------------------------------------------------------------

    wrapped!(old_find_track, ssx3_ee::s14::f_003d5290__generated);
    wrapped!(new_find_track, a_path_find_track);

    // Branches: slots with loaded zero or nonzero; mask sharing neither/only one/both of the
    // 64-bit masked id fields; voice-bit scan finding bit 0..23 or none; return from a slot or 0.
    #[test]
    fn path_find_track_boundary() {
        run_leaf(old_find_track, new_find_track, &|c, r, seed| {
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

    // --- MusicPlayer_LoadLoopBank. -------------------------------------------------------------

    // Branches: no song (+0x408 zero); song whose first word's +0x40 is zero (no calls); song with
    // a loop (PickRandomLoop, sprintf into the 0x100-byte buffer, SND_BANK_LOAD_2, then the +0x38
    // loop flag). The fake pick mutates song+0x34 and song->field0 on some seeds: the saved
    // song+0x34 goes to SND_BANK_LOAD_2, the reloaded field0 goes to sprintf's a3.
    #[test]
    fn music_player_load_loop_bank_boundary() {
        run_calls(
            ssx3_ee::s08::f_002b43d8__generated,
            a_music_player_load_loop_bank,
            0x002b_43d8,
            300,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let song = DATA + 0x21000;
                let loop_obj = DATA + 0x22000;
                let target0 = DATA + 0x23000;
                let load_obj = DATA + 0x23400;
                let new_obj = DATA + 0x23800;
                fill(c, r, this, 0x40 / 4);
                fill(c, r, song, 0x100 / 4);
                fill(c, r, loop_obj, 0x60 / 4);
                fill(c, r, target0, 0x10 / 4);
                fill(c, r, load_obj, 0x10 / 4);
                fill(c, r, new_obj, 0x20 / 4);
                put32(c, this, target0);
                put32(c, target0, load_obj);
                put32(c, song, loop_obj);
                put32(
                    c,
                    loop_obj + 0x40,
                    if seed % 3 == 0 { 0 } else { 1 + r.next_u32() },
                );
                put32(c, this + MP_SONG, if seed % 7 == 0 { 0 } else { song });
                put32(c, song + 0x34, r.next_u32());
                put32(c, CFG + CFG_MUTATE, if seed % 2 == 1 { 1 } else { 0 });
                put32(c, CFG + CFG_NEW34, r.next_u32());
                put32(c, CFG + CFG_NEWFIELD0, new_obj);
                put32(c, CFG + CFG_LOOP_INDEX, r.next_u32());
                c.g[A0][0] = sx(this);
            },
        );
    }

    // --- MusicPlayer_GetDuckToLoops. -----------------------------------------------------------

    wrapped!(old_get_duck_mp, ssx3_ee::s08::f_002b4878__generated);
    wrapped!(new_get_duck_mp, a_music_player_get_duck_to_loops);

    // Branches: inactive (+0x418 zero -> 1); active with no song (+0x408 zero -> 1); active with a
    // song (the fake's scripted signed answer).
    #[test]
    fn music_player_get_duck_to_loops_boundary() {
        run_calls(
            old_get_duck_mp,
            new_get_duck_mp,
            0x002b_4878,
            160,
            &|c, r, seed| {
                let this = DATA + 0x20000;
                let song = DATA + 0x20800;
                fill(c, r, this, 0x420 / 4);
                put32(c, this + MP_ACTIVE, if seed % 4 == 0 { 0 } else { 1 });
                put32(c, this + MP_SONG, if seed % 4 == 1 { 0 } else { song });
                put32(c, CFG + CFG_DUCK, r.next_u32());
                c.g[A0][0] = sx(this);
            },
        );
    }

    // --- MusicPlayer_GetMsToNextBeat. ----------------------------------------------------------

    wrapped!(old_ms_to_next_beat, ssx3_ee::s08::f_002b4920__generated, f0);
    wrapped!(new_ms_to_next_beat, a_music_player_get_ms_to_next_beat, f0);

    // Branches: idle (+0x418 zero -> 0 bits); active (SND_Lock with self, reloaded song to
    // SongInstance_GetMsToNextBeat, saved f0 across SND_Unlock whose fake clobbers f0). The lock
    // fake repoints +0x408 on some seeds to test the reload after the lock call.
    #[test]
    fn music_player_get_ms_to_next_beat_boundary() {
        run_calls(
            old_ms_to_next_beat,
            new_ms_to_next_beat,
            0x002b_4920,
            200,
            &|c, r, seed| {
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
            },
        );
    }

    // --- MusicPlayer_LoadSongData. -------------------------------------------------------------

    // Branches: initial handle zero (no cancel/get-result) or nonzero (cancel, reload handle,
    // get result whose fake changes +0x5434); mode zero (async load and handle store) or nonzero
    // (direct engine load), including high-word-only and all-ones modes.
    #[test]
    fn music_player_load_song_data_boundary() {
        run_calls(
            ssx3_ee::s08::f_002b4a20__generated,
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

    wrapped!(old_song_loaded, ssx3_ee::s08::f_002b4aa0__generated);
    wrapped!(new_song_loaded, a_music_player_is_song_data_loaded);

    // Branches: force nonzero (full 64-bit, including a high-word-only value) answers 1; force 0
    // with handle 0 answers 0; handle nonzero calls AsyncFile_IsDone, whose full 64-bit result is
    // compared with 1.
    #[test]
    fn music_player_is_song_data_loaded_boundary() {
        run_calls(
            old_song_loaded,
            new_song_loaded,
            0x002b_4aa0,
            240,
            &|c, r, seed| {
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
            },
        );
    }

    // --- SpeechInstance_IsStreamReady. ---------------------------------------------------------

    wrapped!(old_stream_ready, ssx3_ee::s08::f_002b0290__generated);
    wrapped!(new_stream_ready, a_speech_instance_is_stream_ready);

    // Branches: state 0 (ready); state other than 0/1 (not ready); state 1 with not playing (not
    // ready), playing with remaining truncated int below 500 (ready) or at/above 500 (not ready).
    #[test]
    fn speech_instance_is_stream_ready_boundary() {
        run_calls(
            old_stream_ready,
            new_stream_ready,
            0x002b_0290,
            300,
            &|c, r, seed| {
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
                c.g[A0][0] = sx(inst);
            },
        );
    }

    // --- SpeechSystem_Update. ------------------------------------------------------------------

    // Branches: each of the two instance slots empty or non-empty; the update fake repoints the
    // instance array (+4) on some seeds, so the second iteration reads the reloaded array.
    #[test]
    fn speech_system_update_boundary() {
        run_calls(
            ssx3_ee::s08::f_002b0c78__generated,
            a_speech_system_update,
            0x002b_0c78,
            200,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_PlatSetVolume. -------------------------------------------------------------------

    wrapped!(old_plat_set_volume, ssx3_ee::s08::f_002af6c0__generated);
    wrapped!(new_plat_set_volume, a_path_plat_set_volume);

    // Branches: audio disabled (0); dirty status (refresh call); pending negative/equal/positive
    // and different (busy -8); pending cleared; current equal to volume; volume negative; current
    // negative; sound flag set (SNDvol on the channel handle) or clear (SNDSTRM on the stream
    // handle); unlock and current update. Some seeds pass a noncanonical 64-bit volume.
    #[test]
    fn path_plat_set_volume_boundary() {
        run_calls(
            old_plat_set_volume,
            new_plat_set_volume,
            0x002a_f6c0,
            400,
            &|c, r, seed| {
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
            },
        );
    }

    // --- PATH_ServiceQueues. -------------------------------------------------------------------

    wrapped!(old_service_queues, ssx3_ee::s14::f_003d1e80__generated);
    wrapped!(new_service_queues, a_path_service_queues);

    // Branches: slot past the queue count cleared (with the NEXT back edge); live slot with a zero
    // head ending the loop; pending actions vs done (remove mode 3); lifetime zero, unexpired,
    // expired (remove mode 1); removal fake shifts the slots down and decrements the count;
    // service fake adds its configured action count.
    #[test]
    fn path_service_queues_boundary() {
        run_calls(
            old_service_queues,
            new_service_queues,
            0x003d_1e80,
            300,
            &|c, r, seed| {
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
            },
        );
    }

    // --- BankMonitor_AddInstance. --------------------------------------------------------------

    wrapped!(old_add_instance, ssx3_ee::s08::f_002acfe0__generated);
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
        run_calls(
            old_add_instance,
            new_add_instance,
            0x002a_cfe0,
            240,
            &|c, r, seed| add_instance_fixture(c, r, seed),
        );
    }

    // --- PATH_PlatGetQueuedEntryValue. ---------------------------------------------------------

    wrapped!(old_queued_entry, ssx3_ee::s08::f_002aeaa8__generated);
    wrapped!(new_queued_entry, a_path_plat_get_queued_entry_value);

    // Branches: monitor zero or present; stale flag set (refresh call); sub negative (monitor
    // value); sub in range with negative/positive handle; sub out of range; signed byte count;
    // full 64-bit sub values including negative, high-word-only and huge unsigned.
    #[test]
    fn path_plat_get_queued_entry_value_boundary() {
        run_calls(
            old_queued_entry,
            new_queued_entry,
            0x002a_eaa8,
            300,
            &|c, r, seed| {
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
            },
        );
    }

    // --- SPCH_NotifyPartCallback. --------------------------------------------------------------

    // Branches: global callback zero (early return); nonzero with count zero; types 0..7 (0/3
    // matched or not; 1,2,4,5 and >=6 skip); track entry count zero or 1..3; match via the entry
    // argument byte or one of its four condition bytes; callback with ctx, tag id, table value and
    // the time word written by the sub-id fake. The jump table words and callback slot are fixture
    // data; the callback target is a synthetic address answered by the miss fake.
    #[test]
    fn spch_notify_part_callback_boundary() {
        run_calls(
            ssx3_ee::s14::f_003db040__generated,
            a_spch_notify_part_callback,
            0x003d_b040,
            400,
            &|c, r, seed| {
                let bank = DATA + 0x20000;
                let tbl = DATA + 0x21000;
                let ctx = DATA + 0x22000;
                fill(c, r, bank, 0x400 / 4);
                fill(c, r, tbl, 0x400 / 4);
                fill(c, r, ctx, 0x20 / 4);
                for (i, v) in [
                    0x003d_b118u32,
                    0x003d_b1cc,
                    0x003d_b1cc,
                    0x003d_b118,
                    0x003d_b1cc,
                    0x003d_b1cc,
                ]
                .into_iter()
                .enumerate()
                {
                    put32(c, 0x0049_5ba0 + 4 * i as u32, v);
                }
                put32(c, 0x0044_ff98, if seed % 7 == 0 { 0 } else { 0x0000_5f00 });
                put32(c, CFG + CFG_TIME, r.next_u32());
                c.bus.write8(bank + SPCH_BANK_TAG_OFFSET, 0xfa);
                let count: u32 = if seed % 11 == 0 { 0 } else { 1 + seed % 4 };
                let high: u8 = if seed % 3 == 0 { 0x30 } else { 0 };
                c.bus.write8(bank + SPCH_BANK_COUNT, count as u8 | high);
                let idx = (seed % 2) as u32;
                c.bus.write16(bank + SPCH_BANK_VARIANTS, 0x10);
                c.bus.write16(bank + SPCH_BANK_VARIANTS + 2, 0x10);
                let track = bank + 0x40;
                let n = (seed % 4) as u8;
                c.bus.write8(
                    track + SPCH_TRACK_COUNT,
                    (n << 2) | (r.next_u32() as u8 & 3),
                );
                for k in 0..(n as u32) {
                    c.bus
                        .write8(track + SPCH_TRACK_ENTRIES + k, (8 + 4 * k) as u8);
                    let ent = track + (8 + 4 * k) * 4;
                    for b in 0..12u32 {
                        c.bus.write8(ent + b, r.next_u32() as u8);
                    }
                    c.bus.write8(ent + SPCH_ENTRY_ARG, (r.next_u32() % 8) as u8);
                    for j in 0..4u32 {
                        c.bus
                            .write8(ent + SPCH_ENTRY_CONDS + j, (r.next_u32() % 8) as u8);
                    }
                }
                let events = bank + 0x200;
                for i in 0..count {
                    let at = events + SPCH_EVENT_SIZE * i;
                    c.bus.write8(at, r.next_u32() as u8);
                    c.bus.write8(at + 1, (r.next_u32() % 8) as u8);
                    c.bus.write8(at + 2, ((seed + i) % 8) as u8);
                }
                c.g[A0][0] = sx(ctx);
                c.g[A1][0] = sx(bank);
                c.g[A2][0] = sx(idx);
                c.g[A3][0] = sx(tbl);
            },
        );
    }
}
