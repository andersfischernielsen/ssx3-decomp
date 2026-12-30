//! `bankmonitor_9` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-9`):
//! `SPCH_Init`, `SpeechSystem_ClearEventContexts`, `SpeechSystem_CancelPendingInstance`,
//! `SongInstance_ctor`, `MusicPlayer_PlaySong`, `MusicPlayer_StartSong`,
//! `MusicPlayer_SelectNextSong` and `PATH_SetPaused`.
//!
//! Guest objects stay in RAM at their addresses and layout (other areas and register-level code
//! still read them), through named offsets; calls to other functions stay guest calls by address,
//! but `SongInstance_ctor` formats its two paths itself. It lends the second one to its callee on
//! the stack.
//!
//! Floats: the song constructor's play-level volume scaling and `MusicPlayer_StartSong`'s base
//! volume scale/clamp go through [`FpuF32`] (`cvt.s.w`, `mul.s`, `min.s`, `max.s`, `cvt.w.s`)
//! in the old instruction order.
//!
//! Not reproduced on purpose: cycle charges, saved registers and other stack frames, the stale
//! argument registers left for callees that do not read them, and the `v0` leftovers of void
//! functions. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::guest_call::{call_words, put_text};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, GP_SSX_AUDIO, MUSIC_SYS, SND_PLAY_OPTS, SPEECH_SYS, SsxAudio, read_audio_base,
    read_volume_at, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::pathfinder::{read_track, with_track};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_sys::printf::Arg;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SPCH_GET_BUFFER_SIZE: u32 = 0x003d_6778;
const AUDIO_RAND: u32 = 0x002a_df60;
const AUDIO_DEBUG_PRINTF: u32 = 0x002b_9100;
const SPCH_INIT_DRIVER: u32 = 0x003d_6840;
const SPCH_GET_TABLE_LIST_SIZE: u32 = 0x003d_6c58;
const MEM_ALLOC: u32 = 0x0025_2fa0;
const SPCH_INIT_TABLE_LIST: u32 = 0x003d_6c60;
const SPCH_GET_CALLBACK_BLOCK: u32 = 0x003d_6768;
const SPEECH_INSTANCE_START_NEXT: u32 = 0x002a_fd10;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const PATH_GET_PLAYER_MEM_SIZE: u32 = 0x003d_3058;
const MUSIC_PLAYER_LOAD_SONG_DATA: u32 = 0x002b_4a20;
const SONG_INSTANCE_UPDATE: u32 = 0x002b_21e0;
const MEMSET: u32 = 0x0041_6210;
const MUSIC_PLAYER_STOP_SONG: u32 = 0x002b_3ac0;
const STRCMP: u32 = 0x0041_65a8;
const SONG_INSTANCE_CREATE: u32 = 0x002b_1b98;
const MUSIC_PLAYER_LOAD_LOOP_BANK: u32 = 0x002b_43d8;
const MUSIC_PLAYER_START_SONG: u32 = 0x002b_3838;
const PATH_SELECT_MAP: u32 = 0x003d_5450;
const PATHX_SND_SET_PAUSED: u32 = 0x002a_f7a0;

// --- Guest data. -------------------------------------------------------------------------------

const GP_MUSIC_SYS: u32 = 0x6fc;
const GP_VOLUME_GAIN: u32 = 0xffff_baac; // gp - 0x4554
const LOOP_FORMAT: u32 = 0x004a_3588; // "%s%s%s"
const STR_DATA_SLASH: u32 = 0x004a_3590; // "data/"
const STR_PCT_S_S: u32 = 0x004a_36e0; // "%s%s"
const STR_AUDIO_MUSIC_BIG: u32 = 0x0048_3420;
const STR_AUDIO_MUSIC2_BIG: u32 = 0x0048_3430;
const SPCH_LOG_FORMAT: u32 = 0x0048_3390;
const SPCH_CALLBACK: u32 = 0x002a_f8a8; // 0x2b0000 - 0x758
const SPCH_BANK_MEM_TAG: u32 = 0x0048_33a8;
const PATHFINDER_STREAM_TAG: u32 = 0x0048_33f0;
const PATHFINDER_OVERLAY_TAG: u32 = 0x0048_3408;
const TIMER_GETTICK: u32 = 0x003e_4e98;

const SPCH_RATE: u32 = 0x5622;
const SPCH_BITS: u32 = 0x10;
const SPCH_CHANNEL_SLOTS: u32 = 0x1f4;
const SPCH_STREAM_BUFFER_SIZE: u32 = 0x3_7000;

/// `cSongConfiguration` fields (`include/sound/songinstance.h`).
const SONGCFG_PATHLEVEL: u32 = 0x88;
const SONGCFG_SONG_BIG: u32 = 0xa4;

/// `cSongInstance` layout (`include/sound/songinstance.h`).
const SONG_PLAY_OPTS: u32 = 0x04;
const SONG_HANDLE: u32 = 0x1c;
const SONG_PATHFINDER_STREAM: u32 = 0x24;
const SONG_PATHFINDER_OVERLAY: u32 = 0x28;
const SONG_STREAMS_OPEN: u32 = 0x2c;
const SONG_PENDING_EVENT: u32 = 0x30;
const SONG_BANK_INDEX: u32 = 0x34;
const SONG_LOOP_BANK_STATE: u32 = 0x38;
const SONG_VOL_CONTROL: u32 = 0x3c;
const SONG_BASE_VOLUME: u32 = 0x40;
const SONG_LOWPASS: u32 = 0x44;
const SONG_FADING_OUT: u32 = 0x48;
const SONG_OVERLAY_ARMED: u32 = 0x4c;
const SONG_OVERLAY_REQUESTED: u32 = 0x50;
const SONG_VOLUME_ENABLED: u32 = 0x54;
const SONG_TAG: u32 = 0x58;
const SONG_HOLD_EVENTS: u32 = 0x5c;
const SONG_PATH: u32 = 0x60;

/// `cSndPlayOpts` stack and the `cBankMonitor` embedded in `cBankManager` (`+0x1d8`; its first
/// word is `cSndPlayOpts::_vb$9cSoundSys`, `audio + 0x6e70`, read through `vbase`).
#[cfg(test)]
const BANK_INST: u32 = 0x1f4;
const BANK_MONITOR: u32 = 0x1d8;
const MON_M_INST: u32 = 0x1c;
const MON_M_CURRENT: u32 = 0x20;
const MON_POSITION: u32 = 0x1fc;
const MON_M_POS_STATIC: u32 = 0x34;
const MON_M_BASE_VOL: u32 = 0x38;
const MON_M_VOL_CONTROL: u32 = 0x3c;
const MON_M_DEFAULT: u32 = 0x04;
const MON_M_CALLBACK: u32 = 0x40;
const MON_M_PTR: u32 = 0x60;
const MON_M_VIEWPORT: u32 = 0x64;
const MON_M_VANISH: u32 = 0x68;
const MON_M_RADIUS: u32 = 0x6c;
const MON_M_DELAY: u32 = 0x70;
const MON_M_EXTERNAL_VOL: u32 = 0x74;
const MON_M_MAP_TO_MAX_VOL: u32 = 0x78;
const MON_M_CLOSE_ON_END: u32 = 0x7c;
const MON_M_TWO_PLAYER_PAN: u32 = 0x80;
const MON_M_TWO_PLAYER_SIDE: u32 = 0x84;
const OPTS_SIZE: u32 = 0x18;
/// The play options of a song: the current record, the records of `OPTS_SIZE` bytes and their
/// volumes; and the low-pass cutoff in a record.
const OPTIONS_CURSOR: u32 = 0x1c;
const OPTIONS_RECORDS: u32 = 0x20;
const OPTIONS_VOLUMES: u32 = 0x38;
const RECORD_CUTOFF: u32 = 0x14;
const OPT_DELAY_STRIDE: u32 = 0x10;

/// `MusicPlayer` (cMusicSys) fields.
const MP_BASE_PATH: u32 = 0x104;
const MP_SONG_NAMES: u32 = 0x124;
const MP_NAME_STRIDE: u32 = 0xb;
#[cfg(test)]
const MP_NUM_SONGS: u32 = 0x3e4;
#[cfg(test)]
const MP_CURRENT_SONG: u32 = 0x3f0;
#[cfg(test)]
const MP_ENABLE_MASK: u32 = 0x3f8;
const MP_SONG_CONFIGS: u32 = 0x04;
const MP_FILTERED_TABLE: u32 = 0x420;
const MP_FILTERED_STRIDE: u32 = 0x14;
const MP_FILTERED_FLAGS: u32 = 0x920;

/// PATH globals (`ealib`): the initialized flag, master pause byte, selected id/player and the
/// four player records.
const PATH_INIT_FLAG: u32 = 0x0044_f42c;
const PATH_MASTER_PAUSED: u32 = 0x0044_f42d;
const PATH_SELECTED_ID: u32 = 0x0044_f430;
const PATH_SELECTED_PLAYER: u32 = 0x0044_f420;
const PATH_PLAYERS: u32 = 0x0051_7610;
const PATH_MAP_SIZE: u32 = 0x928;
const PATH_MAP_ID: u32 = 0x30;
const PATH_MAP_DATA: u32 = 0x34;
const PATH_PLAYER_LIST: u32 = 0x58;
#[cfg(test)]
const PATH_TRACK_VOICE: u32 = 0x54;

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
fn gp_addr(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `target` with whole 64-bit words in `a0`..`a3`, `t0`..`t3` (unlisted registers zeroed),
/// returning the whole 64-bit `v0`. Guest calls stay by address so the call logs match.
fn call_args(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 8))?.v0)
}

/// The play-option level of the `cSndPlayOpts` at `play_opts`, `mInst` (a word of the bank
/// manager's `cBankMonitor`).
fn opts_inst(c: &mut Cpu, bank: u32) -> u32 {
    read_audio_base(c, bank, BANK_MANAGER, |a| a.opts_inst) as u32
}

/// Write `mInst` of the bank manager at `bank`.
fn set_opts_inst(c: &mut Cpu, bank: u32, inst: u32) {
    with_audio_base(c, bank, BANK_MANAGER, |a| a.opts_inst = inst as i32);
}

/// The table pointer of the `cSndPlayOpts` of the bank manager at `bank`, by its old offset in
/// the monitor (`MON_M_*`; `MON_M_INST` is the level itself).
fn opts_table(c: &mut Cpu, bank: u32, field: u32) -> u32 {
    read_audio_base(c, bank, BANK_MANAGER, |a| match field {
        MON_M_INST => a.opts_inst as u32,
        MON_M_CURRENT => a.opts_current,
        MON_M_POS_STATIC => a.opts_pos_static,
        MON_M_BASE_VOL => a.opts_base_vol,
        MON_M_VOL_CONTROL => a.opts_vol_control,
        MON_M_PTR => a.opts_ptr,
        MON_M_VIEWPORT => a.opts_viewport,
        MON_M_VANISH => a.opts_vanish,
        MON_M_RADIUS => a.opts_radius,
        MON_M_DELAY => a.opts_delay,
        MON_M_EXTERNAL_VOL => a.opts_external_vol,
        MON_M_MAP_TO_MAX_VOL => a.opts_map_to_max_vol,
        MON_M_CLOSE_ON_END => a.opts_close_on_end,
        MON_M_TWO_PLAYER_PAN => a.opts_two_player_pan,
        MON_M_TWO_PLAYER_SIDE => a.opts_two_player_side,
        _ => unreachable!("no play-option table at monitor offset {field:#x}"),
    })
}

/// A word of the `cSndPlayOpts` at `play_opts` by its old offset (`OPTIONS_*`).
fn play_opts_word(c: &mut Cpu, play_opts: u32, offset: u32) -> u32 {
    read_audio_base(c, play_opts, SND_PLAY_OPTS, |a| match offset {
        OPTIONS_CURSOR => a.opts_inst as u32,
        OPTIONS_RECORDS => a.opts_current,
        OPTIONS_VOLUMES => a.opts_base_vol,
        _ => unreachable!("no play option at offset {offset:#x}"),
    })
}

/// `mSongConfig[idx]` of the `cMusicSys` at `this` (an index past the table reads the bytes
/// the old body read there).
fn song_config(c: &mut Cpu, this: u32, idx: u32) -> u32 {
    if idx < SsxAudio::MAX_SONGS {
        read_audio_base(c, this, MUSIC_SYS, |a| a.music_song_config[idx as usize])
    } else {
        rd32(
            c,
            this.wrapping_add(MP_SONG_CONFIGS)
                .wrapping_add(idx.wrapping_shl(2)),
        )
    }
}

/// `mCategory[song][slot]` or, with `slot` for `mCategoryCount`, of the `cMusicSys` at `this`
/// (an index past the tables reads the bytes the old body read there).
fn song_category(c: &mut Cpu, this: u32, song: u32, slot: u32) -> u32 {
    if song < SsxAudio::MAX_SONGS && slot < 5 {
        read_audio_base(c, this, MUSIC_SYS, |a| {
            a.music_category[song as usize][slot as usize]
        }) as u32
    } else {
        rd32(
            c,
            this.wrapping_add(MP_FILTERED_TABLE)
                .wrapping_add(song.wrapping_mul(MP_FILTERED_STRIDE))
                .wrapping_add(slot.wrapping_shl(2)),
        )
    }
}

/// `mCategoryCount[slot]` of the `cMusicSys` at `this`.
fn category_count(c: &mut Cpu, this: u32, slot: u32) -> u32 {
    if slot < 5 {
        read_audio_base(c, this, MUSIC_SYS, |a| {
            a.music_category_count[slot as usize]
        }) as u32
    } else {
        rd32(
            c,
            this.wrapping_add(MP_FILTERED_FLAGS)
                .wrapping_add(slot.wrapping_shl(2)),
        )
    }
}

/// The `cStreamSys` the music system's `_vb$10cStreamSys` (its first word, `audio + 0x118`)
/// names; that stream system's own first word is its `_vb$12cBankManager` (`vbase`).
fn music_stream_sys(c: &mut Cpu, music: u32) -> u32 {
    vbase(c, music)
}

/// `audio + 0x62bc`: the audio system's 11 `mSoundVolume` records (`tSoundVolume`, 0x10 each).
const SOUND_VOLUMES: u32 = 0x62bc;
/// `appliedVolume` within a `tSoundVolume` record: what a volume control points at.
const APPLIED_VOLUME: u32 = 0xc;

/// The value of a volume control handed out by address: a record's `appliedVolume` of the
/// live audio system (`gSSXAudio`) through `read_volume_at`, any other float through a window.
fn volume_control(c: &mut Cpu, ptr: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    let audio = c.bus.read32(gp.wrapping_add(GP_SSX_AUDIO as u32));
    let record = ptr.wrapping_sub(APPLIED_VOLUME);
    let rel = record.wrapping_sub(audio.wrapping_add(SOUND_VOLUMES));
    let size = SsxAudio::SOUND_VOLUME_SIZE;
    if audio != 0 && rel < 11 * size && rel.is_multiple_of(size) {
        read_volume_at(c, record, |v| v.applied_volume.to_bits())
    } else {
        c.peek_at(&[ptr], |c| rd32(c, ptr))
    }
}

// --- SPCH_Init (0x2b0ce0). ---------------------------------------------------------------------

/// `void* SPCH_Init(SpeechSystem* self)` (0x2b0ce0): size the speech buffer, seed the driver from
/// the audio system, allocate the bank table memory (`self+8`), set up the driver and bank
/// table, and install the timer callback in the callback block. Returns the callback block
/// pointer (the final callee's whole `v0`).
pub fn spch_init(c: &mut Cpu, this: u32) -> R<u64> {
    let buf = call_args(
        c,
        SPCH_GET_BUFFER_SIZE,
        &[SPCH_RATE as u64, SPCH_BITS as u64, 1],
    )?;
    // The speech system's `_vb$10cStreamSys`, the stream system's `_vb$12cBankManager` and the
    // bank monitor's `cSndPlayOpts::_vb$9cSoundSys` (the `cSoundSys` the random seed comes from).
    let sys = vbase(c, this);
    let inner = vbase(c, sys);
    let rng = sx(vbase(c, inner.wrapping_add(BANK_MONITOR)));
    let seed = call_args(c, AUDIO_RAND, &[rng])?;
    call_args(c, AUDIO_DEBUG_PRINTF, &[SPCH_LOG_FORMAT as u64, seed])?;
    call_args(c, SPCH_INIT_DRIVER, &[SPCH_CALLBACK as u64, seed, buf])?;
    let table_bytes = call_args(c, SPCH_GET_TABLE_LIST_SIZE, &[SPCH_CHANNEL_SLOTS as u64])?;
    let mem = call_args(c, MEM_ALLOC, &[SPCH_BANK_MEM_TAG as u64, table_bytes, 0])?;
    with_audio_base(c, this, SPEECH_SYS, |a| a.speech_bank_mem = mem as u32);
    call_args(c, SPCH_INIT_TABLE_LIST, &[SPCH_CHANNEL_SLOTS as u64, mem])?;
    let cb = call_args(c, SPCH_GET_CALLBACK_BLOCK, &[])?;
    wr32(c, (cb as u32).wrapping_add(0x08), TIMER_GETTICK);
    Ok(cb)
}

// --- SpeechSystem_ClearEventContexts (0x2b1428). ----------------------------------------------

/// `void SpeechSystem_ClearEventContexts(SpeechSystem* self)` (0x2b1428): clear the first word
/// of each of the ten 0x20-byte event contexts (`mRequest[9..=0].used`, `self+0x138` down to
/// `self+0x18`).
pub fn speech_system_clear_event_contexts(c: &mut Cpu, this: u32) {
    let mut count: i32 = 9;
    loop {
        with_audio_base(c, this, SPEECH_SYS, |a| {
            a.speech_request[count as usize].used = 0;
        });
        count -= 1;
        let more = count >= 0;
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002b_1430);
            }
        } else {
            break;
        }
    }
}

// --- SpeechSystem_CancelPendingInstance / StartNextSpeech (0x2b1758). -------------------------

/// `void* SpeechSystem_StartNextSpeech(SpeechSystem* self, int channel)` (0x2b1758): call
/// `SpeechInstance_StartNextSpeech(self->instances[channel], channel)` and pass its whole `v0`
/// through.
pub fn speech_system_cancel_pending_instance(c: &mut Cpu, this: u32, channel: u64) -> R<u64> {
    let table = read_audio_base(c, this, SPEECH_SYS, |a| a.speech_instance);
    let idx = (channel as u32).wrapping_shl(2);
    let inst = c.lw(table.wrapping_add(idx));
    call_args(c, SPEECH_INSTANCE_START_NEXT, &[inst, channel])
}

// --- SongInstance_ctor (0x2b1c50). ------------------------------------------------------------

/// `void* SongInstance_ctor(self, basePath, sectionName, songConfig, playOpts, baseVol,
/// volControl, bankIndex, syncLoad)` (0x2b1c50): initialise the song instance, allocate the
/// Pathfinder stream/overlay buffers, scale the play level's volume by the song's pathlevel,
/// format the MPF path and load it (and update at once when `syncLoad`).
pub fn song_instance_ctor(
    c: &mut Cpu,
    this: u64,
    base_path: u32,
    config: u64,
    play_opts: u32,
    base_vol: u32,
    vol_control: u32,
    bank_index: u32,
    sync_load: u64,
) -> R<u64> {
    let t = this as u32;
    let cfg = config as u32;
    wr32(c, t.wrapping_add(SONG_BANK_INDEX), bank_index);
    wr32(c, t.wrapping_add(SONG_VOL_CONTROL), vol_control);
    c.sb(t.wrapping_add(SONG_BASE_VOLUME), base_vol as u64);
    wr32(c, t.wrapping_add(SONG_VOLUME_ENABLED), 1);
    wr32(c, t.wrapping_add(SONG_TAG), u32::MAX);
    wr32(c, t.wrapping_add(SONG_HANDLE), u32::MAX);
    wr32(c, t.wrapping_add(SONG_PATHFINDER_STREAM), 0);
    wr32(c, t.wrapping_add(SONG_PATHFINDER_OVERLAY), 0);
    wr32(c, t.wrapping_add(SONG_STREAMS_OPEN), 0);
    wr32(c, t.wrapping_add(SONG_PENDING_EVENT), u32::MAX);
    wr32(c, t.wrapping_add(SONG_LOOP_BANK_STATE), 0);
    wr32(c, t.wrapping_add(SONG_FADING_OUT), 0);
    wr32(c, t.wrapping_add(SONG_OVERLAY_ARMED), 0);
    wr32(c, t.wrapping_add(SONG_OVERLAY_REQUESTED), 0);
    wr32(c, t.wrapping_add(SONG_HOLD_EVENTS), 0);

    let cur = play_opts_word(c, play_opts, OPTIONS_CURSOR);
    let entries = play_opts_word(c, play_opts, OPTIONS_RECORDS);
    let entry = entries.wrapping_add(cur.wrapping_mul(OPTS_SIZE));
    let cutoff = c.lhu(entry.wrapping_add(RECORD_CUTOFF)) as u32;
    wr32(c, t.wrapping_add(SONG_LOWPASS), cutoff);

    let stream = call_words(
        c,
        OPERATOR_NEW,
        &[
            SPCH_STREAM_BUFFER_SIZE as u64,
            PATHFINDER_STREAM_TAG as u64,
            0,
            0,
        ],
    )?;
    wr32(c, t.wrapping_add(SONG_PATHFINDER_STREAM), stream as u32);
    let size = call_words(c, PATH_GET_PLAYER_MEM_SIZE, &[1, 0])?;
    let overlay = call_words(
        c,
        OPERATOR_NEW,
        &[size, PATHFINDER_OVERLAY_TAG as u64, 0, 0],
    )?;
    wr32(c, t.wrapping_add(SONG_PATHFINDER_OVERLAY), overlay as u32);

    // Scale mBaseVol[cur] by the song's pathlevel * 0.01f, clamped 0..127.
    let cur = play_opts_word(c, play_opts, OPTIONS_CURSOR);
    let vols = play_opts_word(c, play_opts, OPTIONS_VOLUMES);
    let vol_slot = vols.wrapping_add(cur.wrapping_shl(2));
    let level = rd32(c, cfg.wrapping_add(SONGCFG_PATHLEVEL));
    let gain_ptr = gp_addr(c, GP_VOLUME_GAIN);
    let gain = FpuF32(rd32(c, gain_ptr));
    let scale = FpuF32::from_i32(level as i32) * gain;
    let base_word = rd32(c, vol_slot) as i32;
    let prod = FpuF32::from_i32(base_word) * scale;
    let clamped: u32 = if prod.lt(FpuF32(0x42fe_0000)) {
        if FpuF32::ZERO.le(prod) {
            prod.to_i32() as u32
        } else {
            0
        }
    } else {
        0x7f
    };
    wr32(c, vol_slot, clamped);

    // Clamp the scaled int to a byte into the current play option's vol field.
    let cur = play_opts_word(c, play_opts, OPTIONS_CURSOR);
    let vols = play_opts_word(c, play_opts, OPTIONS_VOLUMES);
    let vol_slot = vols.wrapping_add(cur.wrapping_shl(2));
    let entries = play_opts_word(c, play_opts, OPTIONS_RECORDS);
    let entry = entries.wrapping_add(cur.wrapping_mul(OPTS_SIZE));
    let word = c.lw(vol_slot) as i64;
    let byte = if word >= 127 {
        0x7f
    } else if word < 0 {
        0
    } else {
        c.lbu(vol_slot) as u32
    };
    c.sb(entry, byte as u64);

    let song_path = t.wrapping_add(SONG_PATH);
    let big = rd32(c, cfg.wrapping_add(SONGCFG_SONG_BIG));
    let big_str = if big == 1 {
        STR_AUDIO_MUSIC_BIG
    } else {
        STR_AUDIO_MUSIC2_BIG
    };
    let parts = [STR_DATA_SLASH, big_str, base_path];
    put_text(c, song_path, LOOP_FORMAT, &parts.map(Arg::GuestStr));

    wr32(c, t, cfg);
    let cur = play_opts_word(c, play_opts, OPTIONS_CURSOR);
    let entries = play_opts_word(c, play_opts, OPTIONS_RECORDS);
    let src = entries.wrapping_add(cur.wrapping_mul(OPTS_SIZE));
    let w0 = Addr(src).read_u64_unaligned(c);
    let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    let dst = t.wrapping_add(SONG_PLAY_OPTS);
    Addr(dst).write_u64_unaligned(c, w0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dst.wrapping_add(16)).write_u64_unaligned(c, w2);

    // The name of the song's map file starts its configuration; `MusicPlayer_LoadSongData`
    // reads it (the old frame's 0x100-byte buffer).
    lend(c, 0x100, |c, map_path| {
        let parts = [song_path, cfg];
        put_text(c, map_path, STR_PCT_S_S, &parts.map(Arg::GuestStr));
        let system = c.lw(gp_addr(c, GP_MUSIC_SYS));
        call_words(
            c,
            MUSIC_PLAYER_LOAD_SONG_DATA,
            &[system, sx(map_path), sync_load],
        )
    })?;
    if sync_load != 0 {
        call_words(c, SONG_INSTANCE_UPDATE, &[this, 1])?;
    }
    Ok(this)
}

// --- MusicPlayer_PlaySong (0x2b35a0). ---------------------------------------------------------

/// `void MusicPlayer_PlaySong(self, song, bankIndex, volumeControl, syncLoad)` (0x2b35a0):
/// push a play-option level copied from the monitor default, reset its arrays and defaults,
/// store the volume control in the bank manager's table, start the song and pop the level.
pub fn music_player_play_song(
    c: &mut Cpu,
    this: u64,
    song: u64,
    bank_index: u64,
    volume_control: u64,
    sync_load: u64,
) -> R<()> {
    let t = this as u32;
    let v0 = music_stream_sys(c, t);
    let bank = vbase(c, v0);
    let mon = bank.wrapping_add(BANK_MONITOR);

    let inst = opts_inst(c, bank).wrapping_add(1);
    set_opts_inst(c, bank, inst);

    // Copy the monitor default play options (monitor+4) to mCurrent[inst].
    let inst = opts_inst(c, bank);
    let cur_tbl = opts_table(c, bank, MON_M_CURRENT);
    let dest = cur_tbl.wrapping_add(inst.wrapping_mul(OPTS_SIZE));
    let src = bank.wrapping_add(BANK_MONITOR + MON_M_DEFAULT);
    let d0 = Addr(src).read_u64_unaligned(c);
    let d1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let d2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, d0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, d1);
    Addr(dest.wrapping_add(16)).write_u64_unaligned(c, d2);

    // mPosition[inst] = 0.
    let inst = opts_inst(c, bank);
    if inst < 4 {
        with_audio_base(c, bank, BANK_MANAGER, |a| {
            a.opts_position[inst as usize] = 0
        });
    } else {
        let pos = bank
            .wrapping_add(MON_POSITION)
            .wrapping_add(inst.wrapping_shl(2));
        wr32(c, pos, 0);
    }

    // mPosStatic[inst] = 0.
    let inst = opts_inst(c, bank);
    let tbl = opts_table(c, bank, MON_M_POS_STATIC);
    wr32(c, tbl.wrapping_add(inst.wrapping_shl(2)), 0);

    // mBaseVol[inst] = (signed char)mCurrent[inst].vol.
    let inst = opts_inst(c, bank);
    let cur_tbl = opts_table(c, bank, MON_M_CURRENT);
    let vol = c.lb(cur_tbl.wrapping_add(inst.wrapping_mul(OPTS_SIZE))) as u32;
    let base_vol = opts_table(c, bank, MON_M_BASE_VOL);
    wr32(c, base_vol.wrapping_add(inst.wrapping_shl(2)), vol);

    // mVolControl[inst] = 0.
    let inst = opts_inst(c, bank);
    let vol_ctrl = opts_table(c, bank, MON_M_VOL_CONTROL);
    wr32(c, vol_ctrl.wrapping_add(inst.wrapping_shl(2)), 0);

    // memset(&callback[inst], 0, 8).
    let inst = opts_inst(c, bank);
    let cb = mon
        .wrapping_add(inst.wrapping_shl(3))
        .wrapping_add(MON_M_CALLBACK);
    // The callback is a `tMonitorCallback` of the audio system, cleared through the library.
    c.lend_at(&[cb], |c| call_args(c, MEMSET, &[sx(cb), 0, 8]))?;

    store_slot(c, bank, MON_M_PTR, 0);
    store_slot(c, bank, MON_M_VIEWPORT, 0);
    store_slot(c, bank, MON_M_VANISH, 0);
    store_slot(c, bank, MON_M_RADIUS, 0);

    // Delay defaults { count 0, time 100, feedback 90, level 50 }.
    let inst = opts_inst(c, bank);
    let delay = opts_table(c, bank, MON_M_DELAY);
    wr32(
        c,
        delay
            .wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE))
            .wrapping_add(4),
        0,
    );
    let inst = opts_inst(c, bank);
    let delay = opts_table(c, bank, MON_M_DELAY);
    wr32(
        c,
        delay.wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE)),
        0x64,
    );
    let inst = opts_inst(c, bank);
    let delay = opts_table(c, bank, MON_M_DELAY);
    wr32(
        c,
        delay
            .wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE))
            .wrapping_add(8),
        0x5a,
    );
    let inst = opts_inst(c, bank);
    let delay = opts_table(c, bank, MON_M_DELAY);
    wr32(
        c,
        delay
            .wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE))
            .wrapping_add(0xc),
        0x32,
    );

    store_slot(c, bank, MON_M_EXTERNAL_VOL, 0);
    store_slot(c, bank, MON_M_TWO_PLAYER_PAN, 0);
    store_slot(c, bank, MON_M_TWO_PLAYER_SIDE, 0);
    store_slot(c, bank, MON_M_MAP_TO_MAX_VOL, 0x7f);
    store_slot(c, bank, MON_M_CLOSE_ON_END, 1);

    // Store the volume control in the bank manager's own table.
    let v0 = music_stream_sys(c, t);
    let bank = vbase(c, v0);
    let inst = opts_inst(c, bank);
    let table = opts_table(c, bank, MON_M_VOL_CONTROL);
    wr32(
        c,
        table.wrapping_add(inst.wrapping_shl(2)),
        volume_control as u32,
    );

    call_args(
        c,
        MUSIC_PLAYER_START_SONG,
        &[this, song, bank_index, sync_load],
    )?;

    // Pop the play level (reload the bank manager after the call).
    let v0 = music_stream_sys(c, t);
    let bank = vbase(c, v0);
    let inst = opts_inst(c, bank).wrapping_sub(1);
    set_opts_inst(c, bank, inst);
    Ok(())
}

/// One per-instance option store: re-reads the stack index and the table pointer at the
/// original points.
fn store_slot(c: &mut Cpu, bank: u32, field: u32, value: u32) {
    let inst = opts_inst(c, bank);
    let table = opts_table(c, bank, field);
    wr32(c, table.wrapping_add(inst.wrapping_shl(2)), value);
}

// --- MusicPlayer_StartSong (0x2b3838). --------------------------------------------------------

/// `void MusicPlayer_StartSong(self, name, bankIndex, syncLoad)` (0x2b3838): stop the running
/// song, scale the play level's base volume by its volume control (clamped 0..127), search the
/// song name table (or use the current index), create the song instance, load its loop bank and
/// mark the player playing (`+0x418 = 1`, `+0x41c = -1`).
pub fn music_player_start_song(
    c: &mut Cpu,
    this: u64,
    song_name: u64,
    bank_index: u64,
    sync_load: u64,
) -> R<()> {
    let t = this as u32;
    call_args(c, MUSIC_PLAYER_STOP_SONG, &[this])?;

    let v0 = music_stream_sys(c, t);
    let bank = vbase(c, v0);
    let inst = opts_inst(c, bank);
    let vc_slot = opts_table(c, bank, MON_M_VOL_CONTROL).wrapping_add(inst.wrapping_shl(2));
    let bv_slot = opts_table(c, bank, MON_M_BASE_VOL).wrapping_add(inst.wrapping_shl(2));
    let vol_ctrl = c.lw(vc_slot);
    let base_vol = c.lb(bv_slot);
    if vol_ctrl != 0 {
        let base_f = FpuF32::from_i32(base_vol as i32);
        // A volume control of the audio system, handed out by address.
        let scale = FpuF32(volume_control(c, vol_ctrl as u32));
        let prod = (base_f * scale).min(FpuF32(0x42fe_0000)).max(FpuF32::ZERO);
        let truncated = prod.to_i32();
        let signed_byte = (truncated as i8) as i32;
        wr32(c, bv_slot, signed_byte as u32);

        let inst = opts_inst(c, bank);
        let cur_tbl = opts_table(c, bank, MON_M_CURRENT);
        let entry = cur_tbl.wrapping_add(inst.wrapping_mul(OPTS_SIZE));
        let bv_slot = opts_table(c, bank, MON_M_BASE_VOL).wrapping_add(inst.wrapping_shl(2));
        let word = c.lw(bv_slot) as i64;
        let byte = if word >= 127 {
            0x7f
        } else if word < 0 {
            0
        } else {
            c.lbu(bv_slot) as u32
        };
        c.sb(entry, byte as u64);
    }

    let (name_arg, cfg_idx) = if song_name != 0 {
        let count = read_audio_base(c, t, MUSIC_SYS, |a| a.music_num_songs) as u32;
        let mut idx = count.wrapping_sub(1);
        loop {
            if (idx as i32) < 0 {
                break;
            }
            let name_ptr = t
                .wrapping_add(MP_SONG_NAMES)
                .wrapping_add(idx.wrapping_mul(MP_NAME_STRIDE));
            let cmp = call_args(c, STRCMP, &[sx(name_ptr), song_name])?;
            if cmp == 0 {
                break;
            }
            idx = idx.wrapping_sub(1);
        }
        with_audio_base(c, t, MUSIC_SYS, |a| a.music_current_song_num = idx as i32);
        (song_name, idx)
    } else {
        let idx = read_audio_base(c, t, MUSIC_SYS, |a| a.music_current_song_num) as u32;
        let name_ptr = t
            .wrapping_add(MP_SONG_NAMES)
            .wrapping_add(idx.wrapping_mul(MP_NAME_STRIDE));
        (sx(name_ptr), idx)
    };

    let v0 = music_stream_sys(c, t);
    let bank = vbase(c, v0);
    let mon_arg = sx(bank.wrapping_add(BANK_MONITOR));
    let cfg_arg = sx(song_config(c, t, cfg_idx));
    let base_path = sx(t.wrapping_add(MP_BASE_PATH));
    let created = call_args(
        c,
        SONG_INSTANCE_CREATE,
        &[
            base_path, name_arg, cfg_arg, mon_arg, base_vol, vol_ctrl, bank_index, sync_load,
        ],
    )?;
    with_audio_base(c, t, MUSIC_SYS, |a| a.music_song_instance = created as u32);
    call_args(c, MUSIC_PLAYER_LOAD_LOOP_BANK, &[this])?;
    with_audio_base(c, t, MUSIC_SYS, |a| {
        a.music_song_playing = 1;
        a.music_state = -1;
    });
    Ok(())
}

// --- MusicPlayer_SelectNextSong (0x2b42b8). ---------------------------------------------------

/// `mNumSongs` of the `cMusicSys` at `this`, sign-extended.
fn music_num_songs(c: &mut Cpu, this: u32) -> i64 {
    read_audio_base(c, this, MUSIC_SYS, |a| a.music_num_songs) as i64
}

/// `mCurrentSongNum` of the `cMusicSys` at `this`.
fn music_current_song(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, MUSIC_SYS, |a| a.music_current_song_num) as u32
}

fn set_music_current_song(c: &mut Cpu, this: u32, song: u32) {
    with_audio_base(c, this, MUSIC_SYS, |a| {
        a.music_current_song_num = song as i32
    });
}

/// The enable-mask bit of the current song: returns the loaded index and 1 while its bit is
/// clear (not enabled), 0 when set.
fn song_mask_bit(c: &mut Cpu, this: u32) -> (u32, u32) {
    let (mask, idx) = read_audio_base(c, this, MUSIC_SYS, |a| {
        (a.music_active_map, a.music_current_song_num as u32)
    });
    let shifted = mask >> (idx & 63);
    let bit = ((shifted as u32) ^ 1) & 1;
    (idx, bit)
}

/// `void MusicPlayer_SelectNextSong(MusicPlayer* self, int bySlot, int slot)` (0x2b42b8):
/// advance the current song index (wrapping to 0 at the song count) until the new song's enable
/// bit is set; with `bySlot` nonzero a per-slot filtered entry must also be nonzero.
pub fn music_player_select_next_song(c: &mut Cpu, this: u32, by_slot: bool, slot: u32) {
    if by_slot {
        let filtered = category_count(c, this, slot);
        if filtered != 0 {
            let count = music_num_songs(c, this);
            let mut idx = music_current_song(c, this);
            loop {
                let next = idx.wrapping_add(1);
                let in_range = (next as i32 as i64) < count;
                set_music_current_song(c, this, if in_range { next } else { 0 });
                let (cur, bit_clear) = song_mask_bit(c, this);
                if bit_clear != 0 {
                    idx = music_current_song(c, this);
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_4330);
                    }
                    continue;
                }
                if song_category(c, this, cur, slot) == 0 {
                    idx = music_current_song(c, this);
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_4330);
                    }
                    continue;
                }
                return;
            }
        }
    }
    let count = music_num_songs(c, this);
    let mut idx = music_current_song(c, this);
    loop {
        let next = idx.wrapping_add(1);
        let in_range = (next as i32 as i64) < count;
        set_music_current_song(c, this, if in_range { next } else { 0 });
        let (_cur, bit_clear) = song_mask_bit(c, this);
        if bit_clear != 0 {
            idx = music_current_song(c, this);
            if event_due(c) {
                deliver_event_here(c, 0x002b_42dc);
            }
            continue;
        }
        return;
    }
}

// --- PATH_SetPaused (0x3d1038). ---------------------------------------------------------------

/// `void PATH_SetPaused(uint mask, uchar paused)` (0x3d1038): pause/resume the voices of the
/// path players selected by `mask`; returns early unless the path system is initialised and
/// idle, stores the master pause byte when `mask` is all ones, and clears the selection at the
/// end.
pub fn path_set_paused(c: &mut Cpu, mask: u64, paused: u32) -> R<()> {
    let paused = paused & 0xff;
    if c.lbu(PATH_INIT_FLAG) == 0 {
        return Ok(());
    }
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return Ok(());
    }
    let ok = call_args(c, PATH_SELECT_MAP, &[u64::MAX])?;
    if ok == 0 {
        return Ok(());
    }
    if mask == u64::MAX {
        c.sb(PATH_MASTER_PAUSED, paused as u64);
    }

    let mut i: u32 = 0;
    loop {
        let offset = i.wrapping_mul(PATH_MAP_SIZE);
        let data = rd32(
            c,
            PATH_PLAYERS
                .wrapping_add(offset)
                .wrapping_add(PATH_MAP_DATA),
        );
        let next_i = i.wrapping_add(1);
        if data != 0 {
            let path_id = c.lw(PATH_PLAYERS.wrapping_add(offset).wrapping_add(PATH_MAP_ID));
            let hi = path_id & 0xffff_ffff_f000_0000u64;
            if (hi & mask) != 0 {
                let mid = path_id & 0x0f00_0000u64;
                if (mid & mask) != 0 {
                    let selected = call_args(c, PATH_SELECT_MAP, &[(i & 0xff) as u64])?;
                    if selected != 0 {
                        let mut j: u32 = 0;
                        let mut player = rd32(c, PATH_SELECTED_PLAYER);
                        loop {
                            let list_at = player
                                .wrapping_add(j.wrapping_shl(2))
                                .wrapping_add(PATH_PLAYER_LIST);
                            let track = rd32(c, list_at);
                            if track != 0 && (((mask as u32) >> (j & 31)) & 1) != 0 {
                                let voice = sx(read_track(c, track, |t| t.handle));
                                call_args(c, PATHX_SND_SET_PAUSED, &[voice, paused as u64])?;
                                with_track(c, track, |t| t.paused = paused as u8);
                            }
                            j = j.wrapping_add(1);
                            player = rd32(c, PATH_SELECTED_PLAYER);
                            if (j as i32 as i64) < 24 {
                                if event_due(c) {
                                    deliver_event_here(c, 0x003d_1128);
                                }
                                continue;
                            } else {
                                break;
                            }
                        }
                    }
                }
            }
        }
        if (next_i as i32 as i64) < 4 {
            i = next_i;
            if event_due(c) {
                deliver_event_here(c, 0x003d_10d0);
            }
            continue;
        } else {
            wr32(c, PATH_SELECTED_PLAYER, 0);
            wr32(c, PATH_SELECTED_ID, 0);
            break;
        }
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

fn done_whole(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spch_init(c: &mut Cpu) {
    adapt(c, e_spch_init)
}

fn e_spch_init(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(spch_init(c, a.w(0))?))
}

fn a_speech_system_clear_event_contexts(c: &mut Cpu) {
    adapt(c, e_speech_system_clear_event_contexts)
}

fn e_speech_system_clear_event_contexts(c: &mut Cpu, a: &Args) -> Done {
    speech_system_clear_event_contexts(c, a.w(0));
    Ok(Out::VOID)
}

fn a_speech_system_cancel_pending_instance(c: &mut Cpu) {
    adapt(c, e_speech_system_cancel_pending_instance)
}

fn e_speech_system_cancel_pending_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(speech_system_cancel_pending_instance(
        c,
        a.w(0),
        a.d(1),
    )?))
}

fn a_song_instance_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let sync_load = c.lw(sp);
    let r = song_instance_ctor(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg64(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg(c, 7),
        sync_load,
    );
    done_whole(c, ra, r);
}

fn a_music_player_play_song(c: &mut Cpu) {
    adapt(c, e_music_player_play_song)
}

fn e_music_player_play_song(c: &mut Cpu, a: &Args) -> Done {
    music_player_play_song(c, a.d(0), a.d(1), a.d(2), a.d(3), a.d(4))?;
    Ok(Out::VOID)
}

fn a_music_player_start_song(c: &mut Cpu) {
    adapt(c, e_music_player_start_song)
}

fn e_music_player_start_song(c: &mut Cpu, a: &Args) -> Done {
    music_player_start_song(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_music_player_select_next_song(c: &mut Cpu) {
    adapt(c, e_music_player_select_next_song)
}

fn e_music_player_select_next_song(c: &mut Cpu, a: &Args) -> Done {
    music_player_select_next_song(c, a.w(0), a.d(1) != 0, a.w(2));
    Ok(Out::VOID)
}

fn a_path_set_paused(c: &mut Cpu) {
    adapt(c, e_path_set_paused)
}

fn e_path_set_paused(c: &mut Cpu, a: &Args) -> Done {
    path_set_paused(c, a.d(0), (a.d(1) & 0xff) as u32)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SPCH_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spch_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b0ce0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spch_init)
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
        let r = spch_init(c, x0);
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_CancelPendingInstance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_cancel_pending_instance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b1758;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_cancel_pending_instance)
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
        let r = speech_system_cancel_pending_instance(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_whole(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_SelectNextSong called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_select_next_song(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b42b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_select_next_song)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        music_player_select_next_song(c, x0, ssx3_ee_rt::cpu::sx(x1) != 0, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_ClearEventContexts called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_clear_event_contexts(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b1428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_clear_event_contexts)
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
        speech_system_clear_event_contexts(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_PlaySong called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_play_song(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b35a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_play_song)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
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
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = music_player_play_song(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002b_0ce0, a_spch_init, "SPCH_Init"),
    (
        0x002b_1428,
        a_speech_system_clear_event_contexts,
        "SpeechSystem_ClearEventContexts",
    ),
    (
        0x002b_1758,
        a_speech_system_cancel_pending_instance,
        "SpeechSystem_CancelPendingInstance",
    ),
    (0x002b_1c50, a_song_instance_ctor, "SongInstance_ctor"),
    (
        0x002b_35a0,
        a_music_player_play_song,
        "MusicPlayer_PlaySong",
    ),
    (
        0x002b_3838,
        a_music_player_start_song,
        "MusicPlayer_StartSong",
    ),
    (
        0x002b_42b8,
        a_music_player_select_next_song,
        "MusicPlayer_SelectNextSong",
    ),
    (0x003d_1038, a_path_set_paused, "PATH_SetPaused"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};

    const GATE: u32 = DATA + 0x2210;
    const MAGIC: u32 = 0x5e20_0012;
    const CFG: u32 = DATA + 0x10000;
    const RESULT: u32 = DATA + 0x10400;
    const ANS: u32 = DATA + 0x12000;

    const CFG_STRCMP_MATCH: u32 = CFG + 0x10;
    const CFG_SELECT_FIRST: u32 = CFG + 0x20;
    const CFG_SELECT_MAP: u32 = CFG + 0x28;
    const J_CREATE_T0: u32 = CFG + 0x108;
    const J_CREATE_T1: u32 = CFG + 0x110;
    const J_CREATE_T2: u32 = CFG + 0x118;
    const J_CREATE_T3: u32 = CFG + 0x120;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn ans_addr(addr: u32) -> u32 {
        ANS.wrapping_add((addr & 0xfff) << 3)
    }

    fn set_ans64(c: &mut Cpu, addr: u32, v: u64) {
        c.bus.write64(ans_addr(addr), v);
    }

    fn set_ans(c: &mut Cpu, addr: u32, v: u32) {
        set_ans64(c, addr, sx(v));
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! answer_fake {
        ($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let v = c.bus.read64(ans_addr($addr));
                answer(c, v);
            }
        };
    }

    answer_fake!(
        fake_003d6778,
        0x003d_6778,
        s14,
        OVERRIDE_003D6778,
        f_003d6778__generated
    );
    answer_fake!(
        fake_002adf60,
        0x002a_df60,
        s08,
        OVERRIDE_002ADF60,
        f_002adf60__generated
    );
    answer_fake!(
        fake_002b9100,
        0x002b_9100,
        s08,
        OVERRIDE_002B9100,
        f_002b9100__generated
    );
    answer_fake!(
        fake_003d6840,
        0x003d_6840,
        s14,
        OVERRIDE_003D6840,
        f_003d6840__generated
    );
    answer_fake!(
        fake_003d6c58,
        0x003d_6c58,
        s14,
        OVERRIDE_003D6C58,
        f_003d6c58__generated
    );
    answer_fake!(
        fake_00252fa0,
        0x0025_2fa0,
        s06,
        OVERRIDE_00252FA0,
        f_00252fa0__generated
    );
    answer_fake!(
        fake_003d6c60,
        0x003d_6c60,
        s14,
        OVERRIDE_003D6C60,
        f_003d6c60__generated
    );
    answer_fake!(
        fake_003d6768,
        0x003d_6768,
        s14,
        OVERRIDE_003D6768,
        f_003d6768__generated
    );
    answer_fake!(
        fake_002afd10,
        0x002a_fd10,
        s08,
        OVERRIDE_002AFD10,
        f_002afd10__generated
    );
    answer_fake!(
        fake_00416210,
        0x0041_6210,
        s15,
        OVERRIDE_00416210,
        f_00416210__generated
    );
    answer_fake!(
        fake_002b3838,
        0x002b_3838,
        s08,
        OVERRIDE_002B3838,
        f_002b3838__generated
    );
    answer_fake!(
        fake_002b3ac0,
        0x002b_3ac0,
        s08,
        OVERRIDE_002B3AC0,
        f_002b3ac0__generated
    );
    answer_fake!(
        fake_002b43d8,
        0x002b_43d8,
        s08,
        OVERRIDE_002B43D8,
        f_002b43d8__generated
    );
    answer_fake!(
        fake_002af7a0,
        0x002a_f7a0,
        s08,
        OVERRIDE_002AF7A0,
        f_002af7a0__generated
    );

    /// `strcmp`: answers 0 only when the first argument is the configured matching name.
    fn fake_004165a8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0] as u32;
        let match_ptr = c.bus.read32(CFG_STRCMP_MATCH);
        let v = if match_ptr != 0 && a0 == match_ptr {
            0
        } else {
            sx(1)
        };
        answer(c, v);
    }

    /// `PATHI_selectPlayer`: answers from the two configured tables keyed by the player index.
    fn fake_003d5450(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let v = if a0 == u64::MAX {
            c.bus.read64(CFG_SELECT_FIRST)
        } else {
            let i = (a0 as u32) & 3;
            c.bus.read64(CFG_SELECT_MAP.wrapping_add(8 * i))
        };
        answer(c, v);
    }

    /// `SongInstance_Create`: journals its four register arguments T0-T3 (not in the seven-word
    /// call log) and answers from the table.
    fn fake_002b1b98(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write64(J_CREATE_T0, c.g[T0][0]);
        c.bus.write64(J_CREATE_T1, c.g[T1][0]);
        c.bus.write64(J_CREATE_T2, c.g[T2][0]);
        c.bus.write64(J_CREATE_T3, c.g[T3][0]);
        let v = c.bus.read64(ans_addr(0x002b_1b98));
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        hook(0x003d_6778, fake_003d6778);
        hook(0x002a_df60, fake_002adf60);
        hook(0x002b_9100, fake_002b9100);
        hook(0x003d_6840, fake_003d6840);
        hook(0x003d_6c58, fake_003d6c58);
        hook(0x0025_2fa0, fake_00252fa0);
        hook(0x003d_6c60, fake_003d6c60);
        hook(0x003d_6768, fake_003d6768);
        hook(0x002a_fd10, fake_002afd10);
        hook(0x0041_6210, fake_00416210);
        hook(0x002b_3838, fake_002b3838);
        hook(0x002b_3ac0, fake_002b3ac0);
        hook(0x002b_43d8, fake_002b43d8);
        hook(0x002a_f7a0, fake_002af7a0);
        hook(0x0041_65a8, fake_004165a8);
        hook(0x003d_5450, fake_003d5450);
        hook(0x002b_1b98, fake_002b1b98);
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, calls);
        arm(c);
        c.bus.write64(RESULT, 0);
        r
    }

    macro_rules! result_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                $newf(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    result_pair!(new_spch_init, a_spch_init);
    result_pair!(new_cancel_pending, a_speech_system_cancel_pending_instance);
    // --- SPCH_Init. -----------------------------------------------------------------------------

    #[test]
    fn spch_init_boundary() {
        fakes::boundary(new_spch_init, 64, &|c, seed| {
            c.pc = 0x002b_0ce0;
            let mut r = base(c, seed, 0x2b_0ce0, 0);
            let this = DATA + 0x20000;
            let p1 = DATA + 0x20100;
            let p2 = DATA + 0x20200;
            let mem = DATA + 0x21000;
            let cb = DATA + 0x22000;
            put32(c, this, p1);
            put32(c, p1, p2);
            put32(c, p2 + 0x1d8, r.next_u32());
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x003d_6778, high | r.next_u32() as u64);
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x002a_df60, high | r.next_u32() as u64);
            set_ans(c, 0x002b_9100, r.next_u32());
            set_ans(c, 0x003d_6840, r.next_u32());
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x003d_6c58, high | r.next_u32() as u64);
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x0025_2fa0, high | mem as u64);
            set_ans(c, 0x003d_6c60, r.next_u32());
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x003d_6768, high | cb as u64);
            // About half the seeds: the three vbase words are typed objects.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                ssx3_game_base::vbase::adopt_vbases(c, 0, &[this, p1, p2 + BANK_MONITOR]);
            }
            c.g[A0][0] = sx(this);
        });
    }

    // --- SpeechSystem_ClearEventContexts. -------------------------------------------------------

    #[test]
    fn speech_system_clear_event_contexts_boundary() {
        fakes::boundary_mapped(
            a_speech_system_clear_event_contexts,
            64,
            &|c, seed| {
                c.pc = 0x002b_1428;
                let mut r = base(c, seed, 0x2b_1428, 0);
                let this = DATA + 0x20000 + 0x400 * (seed % 4);
                fill(c, &mut r, this, 0x160 / 4);
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SpeechSystem_CancelPendingInstance / StartNextSpeech. ---------------------------------

    #[test]
    fn speech_system_cancel_pending_instance_boundary() {
        fakes::boundary(new_cancel_pending, 80, &|c, seed| {
            c.pc = 0x002b_1758;
            let mut r = base(c, seed, 0x2b_1758, 0);
            let sys = DATA + 0x20000;
            let table = DATA + 0x20400;
            put32(c, sys + 4, table);
            for i in 0..8u32 {
                put32(c, table + 4 * i, DATA + 0x21000 + 0x100 * i);
            }
            let channel: u64 = match seed % 4 {
                0 => (r.next_u32() % 8) as u64,
                1 => 0x1_0000_0000u64 | (r.next_u32() % 8) as u64,
                2 => ((r.next_u32() as u64) << 32) | (r.next_u32() % 8) as u64,
                _ => ((r.next_u32() as u64) << 32) | (3 + r.next_u32() % 5) as u64,
            };
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x002a_fd10, high | r.next_u32() as u64);
            c.g[A0][0] = sx(sys);
            c.g[A1][0] = channel;
        });
    }

    // --- MusicPlayer_PlaySong. ------------------------------------------------------------------

    #[test]
    fn music_player_play_song_boundary() {
        fakes::boundary(a_music_player_play_song, 120, &|c, seed| {
            c.pc = 0x002b_35a0;
            let mut r = base(c, seed, 0x2b_35a0, 0);
            let this_low = DATA + 0x20000;
            let vbase = DATA + 0x20100;
            let bank = DATA + 0x21000;
            let mon = bank + BANK_MONITOR;
            fill(c, &mut r, DATA + 0x20000, 0x100 / 4);
            fill(c, &mut r, bank, 0x300 / 4);
            let current_tbl = DATA + 0x22000;
            let posstatic_tbl = DATA + 0x22100;
            let basevol_tbl = DATA + 0x22200;
            let delay_tbl = DATA + 0x22800;
            fill(c, &mut r, current_tbl, 0x100 / 4);
            let tables = [
                (MON_M_POS_STATIC, posstatic_tbl),
                (MON_M_BASE_VOL, basevol_tbl),
                (MON_M_VOL_CONTROL, DATA + 0x22300),
                (MON_M_PTR, DATA + 0x22400),
                (MON_M_VIEWPORT, DATA + 0x22500),
                (MON_M_VANISH, DATA + 0x22600),
                (MON_M_RADIUS, DATA + 0x22700),
                (MON_M_DELAY, delay_tbl),
                (MON_M_EXTERNAL_VOL, DATA + 0x22900),
                (MON_M_TWO_PLAYER_PAN, DATA + 0x22c00),
                (MON_M_TWO_PLAYER_SIDE, DATA + 0x22d00),
                (MON_M_MAP_TO_MAX_VOL, DATA + 0x22a00),
                (MON_M_CLOSE_ON_END, DATA + 0x22b00),
            ];
            for (field, tbl) in tables {
                put32(c, mon + field, tbl);
            }
            fill(c, &mut r, posstatic_tbl, 8);
            fill(c, &mut r, basevol_tbl, 8);
            fill(c, &mut r, DATA + 0x22300, 8);
            fill(c, &mut r, DATA + 0x22400, 8);
            fill(c, &mut r, DATA + 0x22500, 8);
            fill(c, &mut r, DATA + 0x22600, 8);
            fill(c, &mut r, DATA + 0x22700, 8);
            fill(c, &mut r, delay_tbl, 0x40 / 4);
            fill(c, &mut r, DATA + 0x22900, 8);
            fill(c, &mut r, DATA + 0x22a00, 8);
            fill(c, &mut r, DATA + 0x22b00, 8);
            fill(c, &mut r, DATA + 0x22c00, 8);
            fill(c, &mut r, DATA + 0x22d00, 8);
            put32(c, mon + MON_M_CURRENT, current_tbl);
            put32(c, bank + BANK_INST, seed % 3);
            put32(c, this_low, vbase);
            put32(c, vbase, bank);
            let this = if seed % 6 == 0 {
                ((r.next_u32() as u64) << 32) | this_low as u64
            } else {
                sx(this_low)
            };
            let song =
                ((r.next_u32() as u64) << 32) | sx(DATA + 0x23000 + 0x10 * (seed % 4)) as u64;
            let bank_index = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let volume_control = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let sync_load = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            set_ans(c, 0x0041_6210, r.next_u32());
            set_ans(c, 0x002b_3838, r.next_u32());
            // About half the seeds: the music system's and the stream system's vbase words
            // are typed objects.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                ssx3_game_base::vbase::adopt_vbases(c, 0, &[this_low, vbase]);
            }
            c.g[A0][0] = this;
            c.g[A1][0] = song;
            c.g[A2][0] = bank_index;
            c.g[A3][0] = volume_control;
            c.g[T0][0] = sync_load;
        });
    }

    // --- MusicPlayer_StartSong. -----------------------------------------------------------------

    #[test]
    fn music_player_start_song_boundary() {
        let vol_cases: [(i32, u32); 8] = [
            (127, 0x3f80_0000),
            (100, 0x4000_0000),
            (100, 0x3f00_0000),
            (-5, 0x3f80_0000),
            (50, 0xbf00_0000),
            (1, 0x3c23_d70a),
            (0, 0x3f80_0000),
            (126, 0x3f80_0000),
        ];
        fakes::boundary(a_music_player_start_song, 144, &|c, seed| {
            c.pc = 0x002b_3838;
            let mut r = base(c, seed, 0x2b_3838, 0);
            let this_low = DATA + 0x20000;
            let vbase = DATA + 0x21000;
            let bank = DATA + 0x22000;
            let mon = bank + BANK_MONITOR;
            let current_tbl = DATA + 0x23000;
            let basevol_tbl = DATA + 0x23100;
            let volctrl_tbl = DATA + 0x23140;
            let vols_cells = DATA + 0x23200;
            fill(c, &mut r, this_low, 0x440 / 4);
            fill(c, &mut r, bank, 0x300 / 4);
            fill(c, &mut r, current_tbl, 8 * 0x18 / 4);
            fill(c, &mut r, vols_cells, 0x20 / 4);
            put32(c, this_low, vbase);
            put32(c, vbase, bank);
            for i in 0..8u32 {
                put32(c, this_low + 4 + 4 * i, r.next_u32());
                put32(c, basevol_tbl + 4 * i, 0);
                put32(c, volctrl_tbl + 4 * i, 0);
            }
            let count: u32 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                _ => r.next_u32() % 5,
            };
            put32(c, this_low + MP_NUM_SONGS, count);
            let idx0 = r.next_u32() % 4;
            put32(c, this_low + MP_CURRENT_SONG, idx0);
            let inst = seed % 3;
            put32(c, mon + MON_M_INST, inst);
            put32(c, mon + MON_M_CURRENT, current_tbl);
            put32(c, mon + MON_M_BASE_VOL, basevol_tbl);
            put32(c, mon + MON_M_VOL_CONTROL, volctrl_tbl);

            // Volume scaling: 1/5 seeds have a null volume control; the rest use a fixed
            // table of product cases covering >=127, 0..126 and negative.
            if seed % 5 != 0 {
                let (bv, pf) = vol_cases[((seed / 5) % 8) as usize];
                let vol_word = (bv as i8 as i32) as u32;
                put32(c, basevol_tbl + 4 * inst, vol_word);
                put32(c, vols_cells + 4 * inst, pf);
                put32(c, volctrl_tbl + 4 * inst, vols_cells + 4 * inst);
            }

            // Song selection: null name uses the current index; else match or fail.
            let (song_name, match_ptr) = if seed % 3 == 0 {
                (0u64, 0u32)
            } else {
                let name_ptr = this_low
                    .wrapping_add(MP_SONG_NAMES)
                    .wrapping_add((seed % count.max(1)) * MP_NAME_STRIDE);
                let high = if seed % 7 == 0 {
                    (r.next_u32() as u64) << 32
                } else {
                    0
                };
                if seed % 2 == 0 && count > 0 {
                    (high | sx(name_ptr) as u64, name_ptr)
                } else {
                    (high | sx(DATA + 0x24000 + 0x20 * (seed % 4)) as u64, 0)
                }
            };
            put32(c, CFG_STRCMP_MATCH, match_ptr);
            let this = if seed % 6 == 0 {
                ((r.next_u32() as u64) << 32) | this_low as u64
            } else {
                sx(this_low)
            };
            let bank_index = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            let sync_load = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            set_ans(c, 0x002b_3ac0, r.next_u32());
            set_ans(c, 0x002b_1b98, r.next_u32());
            set_ans(c, 0x002b_43d8, r.next_u32());
            c.bus.write64(J_CREATE_T0, 0);
            c.bus.write64(J_CREATE_T1, 0);
            c.bus.write64(J_CREATE_T2, 0);
            c.bus.write64(J_CREATE_T3, 0);
            // About half the seeds: the music system's and the stream system's vbase words
            // are typed objects.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                ssx3_game_base::vbase::adopt_vbases(c, 0, &[this_low, vbase]);
            }
            c.g[A0][0] = this;
            c.g[A1][0] = song_name;
            c.g[A2][0] = bank_index;
            c.g[A3][0] = sync_load;
        });
    }

    // --- MusicPlayer_SelectNextSong. ------------------------------------------------------------

    #[test]
    fn music_player_select_next_song_boundary() {
        fakes::boundary_mapped(
            a_music_player_select_next_song,
            200,
            &|c, seed| {
                c.pc = 0x002b_42b8;
                let mut r = base(c, seed, 0x2b_42b8, 0);
                let this = DATA + 0x20000;
                fill(c, &mut r, this, 0x940 / 4);
                let count = match seed % 6 {
                    0 => 0u32,
                    _ => 1 + r.next_u32() % 5,
                };
                put32(c, this + MP_NUM_SONGS, count);
                let init = r.next_u32() % (count + 3);
                put32(c, this + MP_CURRENT_SONG, init);
                let good = if count == 0 { 0 } else { r.next_u32() % count };
                let mut mask = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                mask |= 1u64 << good;
                c.bus.write64(this + MP_ENABLE_MASK, mask);
                let slot = r.next_u32() % 4;
                let filtered = seed % 3 != 0;
                put32(
                    c,
                    this + MP_FILTERED_FLAGS + 4 * slot,
                    if filtered {
                        r.next_u32().wrapping_add(1)
                    } else {
                        0
                    },
                );
                for idx in 0..8u32 {
                    for s in 0..4u32 {
                        put32(
                            c,
                            this + MP_FILTERED_TABLE + idx * MP_FILTERED_STRIDE + 4 * s,
                            0,
                        );
                    }
                }
                put32(
                    c,
                    this + MP_FILTERED_TABLE + good * MP_FILTERED_STRIDE + 4 * slot,
                    r.next_u32() | 1,
                );
                let by_slot: u64 = match seed % 5 {
                    0 => 0,
                    1 => ((r.next_u32() | 1) as u64) << 32,
                    2 => 1,
                    _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                };
                let slot_arg: u64 = if seed % 7 == 0 {
                    ((r.next_u32() as u64) << 32) | slot as u64
                } else {
                    slot as u64
                };
                c.g[A0][0] = sx(this);
                c.g[A1][0] = by_slot;
                c.g[A2][0] = slot_arg;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PATH_SetPaused. ------------------------------------------------------------------------

    #[test]
    fn path_set_paused_boundary() {
        fakes::boundary(a_path_set_paused, 200, &|c, seed| {
            c.pc = 0x003d_1038;
            let mut r = base(c, seed, 0x3d_1038, 0);
            let player = DATA + 0x21000;
            fill(c, &mut r, player, 0x100 / 4);
            for j in 0..24u32 {
                let track = DATA + 0x22000 + j * 0x80;
                fill(c, &mut r, track, 0x60 / 4);
                put32(c, track + PATH_TRACK_VOICE, r.next_u32());
                let ptr = if r.next_u32() % 4 == 0 { 0 } else { track };
                put32(c, player + PATH_PLAYER_LIST + 4 * j, ptr);
            }

            let initialized = seed % 13 != 0;
            let selected_id = if seed % 17 == 0 {
                r.next_u32().wrapping_add(1)
            } else {
                0
            };
            let first_ans = if seed % 11 == 0 {
                0
            } else if seed % 5 == 0 {
                0x1_0000_0000
            } else {
                1 + ((r.next_u32() as u64) << 32)
            };
            c.bus.write8(PATH_INIT_FLAG, initialized as u8);
            c.bus
                .write8(PATH_MASTER_PAUSED, (r.next_u32() & 0xff) as u8);
            put32(c, PATH_SELECTED_ID, selected_id);
            put32(c, PATH_SELECTED_PLAYER, player);
            c.bus.write64(CFG_SELECT_FIRST, first_ans);

            for i in 0..4u32 {
                let map = PATH_PLAYERS + i * PATH_MAP_SIZE;
                let path_data = if (seed / 2 + i) % 5 == 0 {
                    0
                } else {
                    r.next_u32().wrapping_add(1)
                };
                let path_id = match (seed + i) % 5 {
                    0 => 0x1100_0000 | (r.next_u32() & 0x00ff_ffff),
                    1 => 0x1000_0000 | (r.next_u32() & 0x00ff_ffff),
                    2 => 0x0100_0000 | (r.next_u32() & 0x00ff_ffff),
                    3 => 0x8100_0000 | (r.next_u32() & 0x00ff_ffff),
                    _ => r.next_u32(),
                };
                put32(c, map + PATH_MAP_ID, path_id);
                put32(c, map + PATH_MAP_DATA, path_data);
                let ans = if (seed + i) % 4 == 0 {
                    0
                } else if (seed + i) % 5 == 0 {
                    0x1_0000_0000
                } else {
                    (((r.next_u32() as u64) << 32) | r.next_u32() as u64).wrapping_add(1)
                };
                c.bus.write64(CFG_SELECT_MAP + 8 * i, ans);
            }

            let mask: u64 = match seed % 6 {
                0 => u64::MAX,
                1 => 0x0000_0000_1100_0000 | (r.next_u32() & 0x00ff_ffff) as u64,
                2 => 0x0000_0000_1000_0000 | (r.next_u32() & 0x00ff_ffff) as u64,
                3 => 0x0000_0000_0100_0000 | (r.next_u32() & 0x00ff_ffff) as u64,
                4 => 0x0000_0001_1100_0000 | (r.next_u32() & 0x00ff_ffff) as u64,
                _ => {
                    ((r.next_u32() as u64) << 32)
                        | 0x1100_0000
                        | (r.next_u32() & 0x00ff_ffff) as u64
                }
            };
            let paused_arg = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            set_ans(c, 0x002a_f7a0, r.next_u32());
            c.g[A0][0] = mask;
            c.g[A1][0] = paused_arg;
        });
    }
}

#[cfg(test)]
mod value_tests {
    use super::*;
    use crate::audio_fakes;
    use crate::difftest::{self, GAME_GP, Rng, fill};
    use crate::driver_fakes::{self, OBJECT, OTHER, Row, Script, pick, pointer, rand64, record};

    const BASE_PATH: u32 = OTHER + 0x100;
    const CONFIG: u32 = OTHER + 0x200;
    const PLAY_OPTS: u32 = OTHER + 0x400;
    const ENTRIES: [u32; 2] = [OTHER + 0x500, OTHER + 0x600];
    const VOLUMES: [u32; 2] = [OTHER + 0x700, OTHER + 0x780];

    /// The argument registers from `first` on, which the game leaves as they are.
    fn record_unused(c: &Cpu, first: usize) {
        let words = (first..=T3).map(|reg| c.g[reg][0]);
        let halves = words.flat_map(|word| [word as u32, (word >> 32) as u32]);
        record(halves.collect::<Vec<_>>());
    }

    fn ctor_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
        audio_fakes::texts(c);
        // The paths' formats and parts (the synthetic image has hash bytes there, whose
        // conversions run the old frame's buffer over its saved `ra`), as the typed code and
        // `musicsys.cpp` have them.
        for (at, text) in [
            (LOOP_FORMAT, "%s%s%s"),
            (STR_DATA_SLASH, "data/"),
            (STR_PCT_S_S, "%s%s"),
            (STR_AUDIO_MUSIC_BIG, "audio/music.big"),
            (STR_AUDIO_MUSIC2_BIG, "audio/music2.big"),
        ] {
            difftest::put_c_str(c, at, text);
        }
        fill(c, r, OBJECT, 0x100 / 4);
        fill(c, r, OTHER, 0x800 / 4);
        audio_fakes::text(c, r, BASE_PATH, 0x1f);
        audio_fakes::text(c, r, CONFIG, 0x1f);
        let random = r.next_u32();
        let level = pick(r, &[0, 10, 50, 100, 101, 150, -50i32 as u32, random]);
        let big = pick(r, &[0, 1, 1, 2, 0x8000_0001]);
        c.bus.write32(CONFIG + 0x88, level);
        c.bus.write32(CONFIG + 0xa4, big);
        c.bus.write32(PLAY_OPTS + 0x1c, r.next_u32() % 3);
        c.bus.write32(PLAY_OPTS + 0x20, ENTRIES[0]);
        c.bus.write32(PLAY_OPTS + 0x38, VOLUMES[0]);
        for volumes in VOLUMES {
            for level in 0..3 {
                let volume = pick(
                    r,
                    &[
                        0,
                        1,
                        84,
                        100,
                        126,
                        127,
                        128,
                        200,
                        u32::MAX,
                        0x7fff_ffff,
                        random,
                    ],
                );
                c.bus.write32(volumes + 4 * level, volume);
            }
        }
        // 0.01, as in the game, and others.
        let gain = pick(r, &[0x3c23_d70a, 0x3c23_d70a, 0x3f80_0000, 0xbf80_0000, 0]);
        c.bus.write32(GAME_GP - 0x4554, gain);
        c.bus.write32(GAME_GP + 0x6fc, r.next_u32());
        let (cursor, entries, volumes) = (r.next_u32() % 3, ENTRIES[1], VOLUMES[1]);
        let (at, value) = pick(
            r,
            &[
                (PLAY_OPTS + 0x1c, cursor),
                (PLAY_OPTS + 0x20, entries),
                (PLAY_OPTS + 0x38, volumes),
                (CONFIG + 0x88, 100),
                (OBJECT + SONG_PATHFINDER_STREAM, random),
            ],
        );
        s.store_at(r.next_u32() % 5, at, value);
        let sync = pick(r, &[0, 0, 1, u32::MAX, random]);
        c.bus.write32(difftest::SP, sync);
        s.effect(OPERATOR_NEW, move |c, n| {
            // The game has the record's cutoff in `t0` at first, and has read `sync`.
            record_unused(c, if n == 0 { T1 } else { T0 });
            c.bus.write32(difftest::SP, u32::from(sync == 0));
        });
        s.effect(PATH_GET_PLAYER_MEM_SIZE, |c, _| record_unused(c, T0));
        s.effect(MUSIC_PLAYER_LOAD_SONG_DATA, |c, _| {
            // The game has pieces of the record it copied in `t0` and `t1`.
            record_unused(c, T2);
            audio_fakes::record_text(c, c.g[A1][0] as u32);
        });
        s.effect(SONG_INSTANCE_UPDATE, |c, _| record_unused(c, T0));
        c.g[A0][0] = pointer(r, OBJECT);
        c.g[A1][0] = pointer(r, BASE_PATH);
        c.g[A2][0] = rand64(r);
        c.g[A3][0] = pointer(r, CONFIG);
        c.g[T0][0] = pointer(r, PLAY_OPTS);
        for reg in [T1, T2, T3] {
            c.g[reg][0] = rand64(r);
        }
    }

    #[test]
    fn song_instance_ctor_boundary() {
        const NEW: u32 = OPERATOR_NEW;
        const SIZE: u32 = PATH_GET_PLAYER_MEM_SIZE;
        const LOAD: u32 = MUSIC_PLAYER_LOAD_SONG_DATA;
        driver_fakes::check(Row {
            entry: 0x002b_1c50,
            table: TYPED,
            seeds: 2400,
            unwind_seeds: 60,
            fixture: ctor_fixture,
            exits: &[
                (&[NEW, SIZE, NEW, LOAD], None),
                (&[NEW, SIZE, NEW, LOAD, SONG_INSTANCE_UPDATE], None),
            ],
            kept: &[],
            watch: &[],
        });
    }
}
