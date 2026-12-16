//! `bankmonitor_9` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-9`):
//! `SPCH_Init`, `SpeechSystem_ClearEventContexts`, `SpeechSystem_CancelPendingInstance`,
//! `SongInstance_ctor`, `MusicPlayer_PlaySong`, `MusicPlayer_StartSong`,
//! `MusicPlayer_SelectNextSong` and `PATH_SetPaused`.
//!
//! Guest objects stay in RAM at their addresses and layout (other areas and register-level code
//! still read them), through named offsets; calls to every other function stay guest calls by
//! address, forwarding the full arguments the old bodies leave set.
//!
//! Floats: the song constructor's play-level volume scaling and `MusicPlayer_StartSong`'s base
//! volume scale/clamp go through [`FpuF32`] (`cvt.s.w`, `mul.s`, `min.s`, `max.s`, `cvt.w.s`)
//! in the old instruction order.
//!
//! `SongInstance_ctor` stays held (not in `TYPED`): its second legacy `sprintf` writes the MPF
//! file name into a private guest-stack buffer that the legacy `MusicPlayer_LoadSongData` call
//! consumes across calls (Rule 4). It is implemented and boundary-tested here for the record.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the stale
//! argument registers left for callees that do not read them, and the `v0` leftovers of void
//! functions. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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
const SPRINTF: u32 = 0x0041_7828;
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

/// `cSpeechSys`: `mpBankMem` at `+8`.
const SPEECH_BANK_MEM: u32 = 0x08;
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

/// `cSndPlayOpts` stack and the `cBankMonitor` embedded in `cBankManager` (`+0x1d8`).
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
const OPT_DELAY_STRIDE: u32 = 0x10;

/// `MusicPlayer` (cMusicSys) fields.
const MP_BASE_PATH: u32 = 0x104;
const MP_SONG_NAMES: u32 = 0x124;
const MP_NAME_STRIDE: u32 = 0xb;
const MP_NUM_SONGS: u32 = 0x3e4;
const MP_CURRENT_SONG: u32 = 0x3f0;
const MP_ENABLE_MASK: u32 = 0x3f8;
const MP_SONG: u32 = 0x408;
const MP_PLAYING: u32 = 0x418;
const MP_STATE: u32 = 0x41c;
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
const PATH_TRACK_VOICE: u32 = 0x54;
const PATH_TRACK_PAUSED: u32 = 0x03;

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
    for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
        c.g[reg][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a scratch buffer of `size` bytes below `sp`; restore `sp` only when `f`
/// succeeded.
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
    let sys = rd32(c, this);
    let inner = rd32(c, sys);
    let rng = c.lw(inner.wrapping_add(0x1d8));
    let seed = call_args(c, AUDIO_RAND, &[rng])?;
    call_args(c, AUDIO_DEBUG_PRINTF, &[SPCH_LOG_FORMAT as u64, seed])?;
    call_args(c, SPCH_INIT_DRIVER, &[SPCH_CALLBACK as u64, seed, buf])?;
    let table_bytes = call_args(c, SPCH_GET_TABLE_LIST_SIZE, &[SPCH_CHANNEL_SLOTS as u64])?;
    let mem = call_args(c, MEM_ALLOC, &[SPCH_BANK_MEM_TAG as u64, table_bytes, 0])?;
    wr32(c, this.wrapping_add(SPEECH_BANK_MEM), mem as u32);
    call_args(c, SPCH_INIT_TABLE_LIST, &[SPCH_CHANNEL_SLOTS as u64, mem])?;
    let cb = call_args(c, SPCH_GET_CALLBACK_BLOCK, &[])?;
    wr32(c, (cb as u32).wrapping_add(0x08), TIMER_GETTICK);
    Ok(cb)
}

// --- SpeechSystem_ClearEventContexts (0x2b1428). ----------------------------------------------

/// `void SpeechSystem_ClearEventContexts(SpeechSystem* self)` (0x2b1428): clear the first word
/// of each of the ten 0x20-byte event contexts from `self+0x138` down to `self+0x18`.
pub fn speech_system_clear_event_contexts(c: &mut Cpu, this: u32) {
    let mut addr = this.wrapping_add(0x138);
    let mut count: i32 = 9;
    loop {
        wr32(c, addr, 0);
        count -= 1;
        let more = count >= 0;
        addr = addr.wrapping_sub(0x20);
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
    let table = rd32(c, this.wrapping_add(0x04));
    let idx = (channel as u32).wrapping_shl(2);
    let inst = c.lw(table.wrapping_add(idx));
    call_args(c, SPEECH_INSTANCE_START_NEXT, &[inst, channel])
}

// --- SongInstance_ctor (0x2b1c50), held: legacy sprintf scratch passed to LoadMPFFile. --------

/// `void* SongInstance_ctor(self, basePath, sectionName, songConfig, playOpts, baseVol,
/// volControl, bankIndex, syncLoad)` (0x2b1c50): initialise the song instance, allocate the
/// Pathfinder stream/overlay buffers, scale the play level's volume by the song's pathlevel,
/// format the MPF path and load it (and update at once when `syncLoad`).
///
/// Held out of `TYPED` (Rule 4): the second legacy `sprintf` writes the MPF file name into the
/// private stack buffer at `sp+0`, and the legacy `MusicPlayer_LoadSongData` call consumes it.
#[allow(dead_code)]
pub fn song_instance_ctor(
    c: &mut Cpu,
    this: u64,
    base_path: u64,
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

    let cur = rd32(c, play_opts.wrapping_add(0x1c));
    let entries = rd32(c, play_opts.wrapping_add(0x20));
    let entry = entries.wrapping_add(cur.wrapping_mul(OPTS_SIZE));
    let cutoff = c.lhu(entry.wrapping_add(0x14)) as u32;
    wr32(c, t.wrapping_add(SONG_LOWPASS), cutoff);

    let stream = call_args(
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
    let size = call_args(c, PATH_GET_PLAYER_MEM_SIZE, &[1, 0])?;
    let overlay = call_args(
        c,
        OPERATOR_NEW,
        &[size, PATHFINDER_OVERLAY_TAG as u64, 0, 0],
    )?;
    wr32(c, t.wrapping_add(SONG_PATHFINDER_OVERLAY), overlay as u32);

    // Scale mBaseVol[cur] by the song's pathlevel * 0.01f, clamped 0..127.
    let cur = rd32(c, play_opts.wrapping_add(0x1c));
    let vols = rd32(c, play_opts.wrapping_add(0x38));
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
    let cur = rd32(c, play_opts.wrapping_add(0x1c));
    let vols = rd32(c, play_opts.wrapping_add(0x38));
    let vol_slot = vols.wrapping_add(cur.wrapping_shl(2));
    let entries = rd32(c, play_opts.wrapping_add(0x20));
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

    let s0 = sx(t.wrapping_add(SONG_PATH));
    let big = rd32(c, cfg.wrapping_add(SONGCFG_SONG_BIG));
    let big_str = if big == 1 {
        STR_AUDIO_MUSIC_BIG
    } else {
        STR_AUDIO_MUSIC2_BIG
    };
    call_args(
        c,
        SPRINTF,
        &[
            s0,
            LOOP_FORMAT as u64,
            STR_DATA_SLASH as u64,
            big_str as u64,
            base_path,
        ],
    )?;

    wr32(c, t, cfg);
    let cur = rd32(c, play_opts.wrapping_add(0x1c));
    let entries = rd32(c, play_opts.wrapping_add(0x20));
    let src = entries.wrapping_add(cur.wrapping_mul(OPTS_SIZE));
    let w0 = Addr(src).read_u64_unaligned(c);
    let w1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let w2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    let dst = t.wrapping_add(SONG_PLAY_OPTS);
    Addr(dst).write_u64_unaligned(c, w0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dst.wrapping_add(16)).write_u64_unaligned(c, w2);

    with_stack(c, 0x170, |c, buf| {
        call_args(c, SPRINTF, &[sx(buf), STR_PCT_S_S as u64, s0, config])?;
        let sys_ptr = gp_addr(c, GP_MUSIC_SYS);
        let system = c.lw(sys_ptr);
        call_args(
            c,
            MUSIC_PLAYER_LOAD_SONG_DATA,
            &[system, sx(buf), sync_load],
        )?;
        if sync_load != 0 {
            call_args(c, SONG_INSTANCE_UPDATE, &[this, 1])?;
        }
        Ok(())
    })?;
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
    let v0 = rd32(c, t);
    let bank = rd32(c, v0);
    let mon = bank.wrapping_add(BANK_MONITOR);

    let inst = rd32(c, bank.wrapping_add(BANK_INST)).wrapping_add(1);
    wr32(c, bank.wrapping_add(BANK_INST), inst);

    // Copy the monitor default play options (monitor+4) to mCurrent[inst].
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let cur_tbl = rd32(c, mon.wrapping_add(MON_M_CURRENT));
    let dest = cur_tbl.wrapping_add(inst.wrapping_mul(OPTS_SIZE));
    let src = bank.wrapping_add(BANK_MONITOR + MON_M_DEFAULT);
    let d0 = Addr(src).read_u64_unaligned(c);
    let d1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let d2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, d0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, d1);
    Addr(dest.wrapping_add(16)).write_u64_unaligned(c, d2);

    // mPosition[inst] = 0.
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let pos = bank
        .wrapping_add(MON_POSITION)
        .wrapping_add(inst.wrapping_shl(2));
    wr32(c, pos, 0);

    // mPosStatic[inst] = 0.
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let tbl = rd32(c, mon.wrapping_add(MON_M_POS_STATIC));
    wr32(c, tbl.wrapping_add(inst.wrapping_shl(2)), 0);

    // mBaseVol[inst] = (signed char)mCurrent[inst].vol.
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let cur_tbl = rd32(c, mon.wrapping_add(MON_M_CURRENT));
    let vol = c.lb(cur_tbl.wrapping_add(inst.wrapping_mul(OPTS_SIZE))) as u32;
    let base_vol = rd32(c, mon.wrapping_add(MON_M_BASE_VOL));
    wr32(c, base_vol.wrapping_add(inst.wrapping_shl(2)), vol);

    // mVolControl[inst] = 0.
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let vol_ctrl = rd32(c, mon.wrapping_add(MON_M_VOL_CONTROL));
    wr32(c, vol_ctrl.wrapping_add(inst.wrapping_shl(2)), 0);

    // memset(&callback[inst], 0, 8).
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let cb = mon
        .wrapping_add(inst.wrapping_shl(3))
        .wrapping_add(MON_M_CALLBACK);
    call_args(c, MEMSET, &[sx(cb), 0, 8])?;

    store_slot(c, bank, mon, MON_M_PTR, 0);
    store_slot(c, bank, mon, MON_M_VIEWPORT, 0);
    store_slot(c, bank, mon, MON_M_VANISH, 0);
    store_slot(c, bank, mon, MON_M_RADIUS, 0);

    // Delay defaults { count 0, time 100, feedback 90, level 50 }.
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let delay = rd32(c, mon.wrapping_add(MON_M_DELAY));
    wr32(
        c,
        delay
            .wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE))
            .wrapping_add(4),
        0,
    );
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let delay = rd32(c, mon.wrapping_add(MON_M_DELAY));
    wr32(
        c,
        delay.wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE)),
        0x64,
    );
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let delay = rd32(c, mon.wrapping_add(MON_M_DELAY));
    wr32(
        c,
        delay
            .wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE))
            .wrapping_add(8),
        0x5a,
    );
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let delay = rd32(c, mon.wrapping_add(MON_M_DELAY));
    wr32(
        c,
        delay
            .wrapping_add(inst.wrapping_mul(OPT_DELAY_STRIDE))
            .wrapping_add(0xc),
        0x32,
    );

    store_slot(c, bank, mon, MON_M_EXTERNAL_VOL, 0);
    store_slot(c, bank, mon, MON_M_TWO_PLAYER_PAN, 0);
    store_slot(c, bank, mon, MON_M_TWO_PLAYER_SIDE, 0);
    store_slot(c, bank, mon, MON_M_MAP_TO_MAX_VOL, 0x7f);
    store_slot(c, bank, mon, MON_M_CLOSE_ON_END, 1);

    // Store the volume control in the bank manager's own table.
    let v0 = rd32(c, t);
    let bank = rd32(c, v0);
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let table = rd32(c, bank.wrapping_add(0x214));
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
    let v0 = rd32(c, t);
    let bank = rd32(c, v0);
    let inst = rd32(c, bank.wrapping_add(BANK_INST)).wrapping_sub(1);
    wr32(c, bank.wrapping_add(BANK_INST), inst);
    Ok(())
}

/// One per-instance option store: re-reads the stack index and the table pointer at the
/// original points.
fn store_slot(c: &mut Cpu, bank: u32, mon: u32, field: u32, value: u32) {
    let inst = rd32(c, bank.wrapping_add(BANK_INST));
    let table = rd32(c, mon.wrapping_add(field));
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

    let v0 = rd32(c, t);
    let bank = rd32(c, v0);
    let mon = bank.wrapping_add(BANK_MONITOR);
    let inst = rd32(c, mon.wrapping_add(MON_M_INST));
    let vc_slot = rd32(c, mon.wrapping_add(MON_M_VOL_CONTROL)).wrapping_add(inst.wrapping_shl(2));
    let bv_slot = rd32(c, mon.wrapping_add(MON_M_BASE_VOL)).wrapping_add(inst.wrapping_shl(2));
    let vol_ctrl = c.lw(vc_slot);
    let base_vol = c.lb(bv_slot);
    if vol_ctrl != 0 {
        let base_f = FpuF32::from_i32(base_vol as i32);
        let scale = FpuF32(rd32(c, vol_ctrl as u32));
        let prod = (base_f * scale).min(FpuF32(0x42fe_0000)).max(FpuF32::ZERO);
        let truncated = prod.to_i32();
        let signed_byte = (truncated as i8) as i32;
        wr32(c, bv_slot, signed_byte as u32);

        let inst = rd32(c, mon.wrapping_add(MON_M_INST));
        let cur_tbl = rd32(c, mon.wrapping_add(MON_M_CURRENT));
        let entry = cur_tbl.wrapping_add(inst.wrapping_mul(OPTS_SIZE));
        let bv_slot = rd32(c, mon.wrapping_add(MON_M_BASE_VOL)).wrapping_add(inst.wrapping_shl(2));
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

    let name_arg;
    let cfg_idx;
    if song_name != 0 {
        let count = rd32(c, t.wrapping_add(MP_NUM_SONGS));
        let mut idx = count.wrapping_sub(1);
        loop {
            if (idx as i32) < 0 {
                break;
            }
            let name_ptr = t
                .wrapping_add(MP_SONG_NAMES)
                .wrapping_add(idx.wrapping_mul(MP_NAME_STRIDE));
            let cmp = call_args(c, STRCMP, &[sx(name_ptr), song_name])?;
            if cmp != 0 {
                idx = idx.wrapping_sub(1);
                if event_due(c) {
                    deliver_event_here(c, 0x002b_3980);
                }
                continue;
            } else {
                break;
            }
        }
        wr32(c, t.wrapping_add(MP_CURRENT_SONG), idx);
        name_arg = song_name;
        cfg_idx = idx;
    } else {
        let idx = rd32(c, t.wrapping_add(MP_CURRENT_SONG));
        let name_ptr = t
            .wrapping_add(MP_SONG_NAMES)
            .wrapping_add(idx.wrapping_mul(MP_NAME_STRIDE));
        name_arg = sx(name_ptr);
        cfg_idx = idx;
    }

    let v0 = rd32(c, t);
    let bank = rd32(c, v0);
    let mon_arg = sx(bank.wrapping_add(BANK_MONITOR));
    let cfg_addr = t
        .wrapping_add(MP_SONG_CONFIGS)
        .wrapping_add(cfg_idx.wrapping_shl(2));
    let cfg_arg = c.lw(cfg_addr);
    let base_path = sx(t.wrapping_add(MP_BASE_PATH));
    let created = call_args(
        c,
        SONG_INSTANCE_CREATE,
        &[
            base_path, name_arg, cfg_arg, mon_arg, base_vol, vol_ctrl, bank_index, sync_load,
        ],
    )?;
    wr32(c, t.wrapping_add(MP_SONG), created as u32);
    call_args(c, MUSIC_PLAYER_LOAD_LOOP_BANK, &[this])?;
    wr32(c, t.wrapping_add(MP_PLAYING), 1);
    wr32(c, t.wrapping_add(MP_STATE), u32::MAX);
    Ok(())
}

// --- MusicPlayer_SelectNextSong (0x2b42b8). ---------------------------------------------------

/// The enable-mask bit of the current song: returns the loaded index and 1 while its bit is
/// clear (not enabled), 0 when set.
fn song_mask_bit(c: &mut Cpu, this: u32) -> (u32, u32) {
    let mask = c.ld(this.wrapping_add(MP_ENABLE_MASK));
    let idx = rd32(c, this.wrapping_add(MP_CURRENT_SONG));
    let shifted = mask >> (idx & 63);
    let bit = ((shifted as u32) ^ 1) & 1;
    (idx, bit)
}

/// `void MusicPlayer_SelectNextSong(MusicPlayer* self, int bySlot, int slot)` (0x2b42b8):
/// advance the current song index (wrapping to 0 at the song count) until the new song's enable
/// bit is set; with `bySlot` nonzero a per-slot filtered entry must also be nonzero.
pub fn music_player_select_next_song(c: &mut Cpu, this: u32, by_slot: bool, slot: u32) {
    if by_slot {
        let slot4 = slot.wrapping_shl(2);
        let filtered = rd32(c, this.wrapping_add(slot4).wrapping_add(MP_FILTERED_FLAGS));
        if filtered != 0 {
            let count = c.lw(this.wrapping_add(MP_NUM_SONGS)) as i64;
            let base = this.wrapping_add(MP_FILTERED_TABLE);
            let mut idx = rd32(c, this.wrapping_add(MP_CURRENT_SONG));
            loop {
                let next = idx.wrapping_add(1);
                let in_range = (next as i32 as i64) < count;
                wr32(
                    c,
                    this.wrapping_add(MP_CURRENT_SONG),
                    if in_range { next } else { 0 },
                );
                let (cur, bit_clear) = song_mask_bit(c, this);
                if bit_clear != 0 {
                    idx = rd32(c, this.wrapping_add(MP_CURRENT_SONG));
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_4330);
                    }
                    continue;
                }
                let entry = base
                    .wrapping_add(cur.wrapping_mul(MP_FILTERED_STRIDE))
                    .wrapping_add(slot4);
                if rd32(c, entry) == 0 {
                    idx = rd32(c, this.wrapping_add(MP_CURRENT_SONG));
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_4330);
                    }
                    continue;
                }
                return;
            }
        }
    }
    let count = c.lw(this.wrapping_add(MP_NUM_SONGS)) as i64;
    let mut idx = rd32(c, this.wrapping_add(MP_CURRENT_SONG));
    loop {
        let next = idx.wrapping_add(1);
        let in_range = (next as i32 as i64) < count;
        wr32(
            c,
            this.wrapping_add(MP_CURRENT_SONG),
            if in_range { next } else { 0 },
        );
        let (_cur, bit_clear) = song_mask_bit(c, this);
        if bit_clear != 0 {
            idx = rd32(c, this.wrapping_add(MP_CURRENT_SONG));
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
                                let voice = c.lw(track.wrapping_add(PATH_TRACK_VOICE));
                                call_args(c, PATHX_SND_SET_PAUSED, &[voice, paused as u64])?;
                                c.sb(track.wrapping_add(PATH_TRACK_PAUSED), paused as u64);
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
    let ra = c.g[RA][0];
    let r = spch_init(c, arg(c, 0));
    done_whole(c, ra, r);
}

fn a_speech_system_clear_event_contexts(c: &mut Cpu) {
    speech_system_clear_event_contexts(c, arg(c, 0));
    ret(c);
}

fn a_speech_system_cancel_pending_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = speech_system_cancel_pending_instance(c, arg(c, 0), arg64(c, 1));
    done_whole(c, ra, r);
}

#[allow(dead_code)]
fn a_song_instance_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sp = c.g[SP][0] as u32;
    let sync_load = c.lw(sp);
    let r = song_instance_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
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
    let ra = c.g[RA][0];
    let r = music_player_play_song(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_void(c, ra, r);
}

fn a_music_player_start_song(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = music_player_start_song(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_music_player_select_next_song(c: &mut Cpu) {
    music_player_select_next_song(c, arg(c, 0), arg64(c, 1) != 0, arg(c, 2));
    ret(c);
}

fn a_path_set_paused(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_set_paused(c, arg64(c, 0), (arg64(c, 1) & 0xff) as u32);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};

    const GATE: u32 = DATA + 0x2210;
    const MAGIC: u32 = 0x5e20_0012;
    const CFG: u32 = DATA + 0x10000;
    const RESULT: u32 = DATA + 0x10400;
    const ANS: u32 = DATA + 0x12000;

    const CFG_STRCMP_MATCH: u32 = CFG + 0x10;
    const CFG_SELECT_FIRST: u32 = CFG + 0x20;
    const CFG_SELECT_MAP: u32 = CFG + 0x28;
    const J_SPRINTF_T0: u32 = CFG + 0x100;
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
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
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
        fake_00317e30,
        0x0031_7e30,
        s10,
        OVERRIDE_00317E30,
        f_00317e30__generated
    );
    answer_fake!(
        fake_003d3058,
        0x003d_3058,
        s14,
        OVERRIDE_003D3058,
        f_003d3058__generated
    );
    answer_fake!(
        fake_002b4a20,
        0x002b_4a20,
        s08,
        OVERRIDE_002B4A20,
        f_002b4a20__generated
    );
    answer_fake!(
        fake_002b21e0,
        0x002b_21e0,
        s08,
        OVERRIDE_002B21E0,
        f_002b21e0__generated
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

    /// `sprintf`: journals the fifth argument (T0) of the three-part song path format.
    fn fake_00417828(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_00417828),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        if c.g[A1][0] as u32 == LOOP_FORMAT {
            c.bus.write64(J_SPRINTF_T0, c.g[T0][0]);
        }
        let v = c.bus.read64(ans_addr(0x0041_7828));
        answer(c, v);
    }

    /// `strcmp`: answers 0 only when the first argument is the configured matching name.
    fn fake_004165a8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_004165a8),
                ssx3_ee::s15::f_004165a8__generated,
            );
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
            return fall_back(
                c,
                prev_cell(fake_003d5450),
                ssx3_ee::s14::f_003d5450__generated,
            );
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
            return fall_back(
                c,
                prev_cell(fake_002b1b98),
                ssx3_ee::s08::f_002b1b98__generated,
            );
        }
        c.bus.write64(J_CREATE_T0, c.g[T0][0]);
        c.bus.write64(J_CREATE_T1, c.g[T1][0]);
        c.bus.write64(J_CREATE_T2, c.g[T2][0]);
        c.bus.write64(J_CREATE_T3, c.g[T3][0]);
        let v = c.bus.read64(ans_addr(0x002b_1b98));
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D6778),
            fake_003d6778,
            prev_cell(fake_003d6778),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ADF60),
            fake_002adf60,
            prev_cell(fake_002adf60),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B9100),
            fake_002b9100,
            prev_cell(fake_002b9100),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D6840),
            fake_003d6840,
            prev_cell(fake_003d6840),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D6C58),
            fake_003d6c58,
            prev_cell(fake_003d6c58),
        );
        hook(
            addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252FA0),
            fake_00252fa0,
            prev_cell(fake_00252fa0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D6C60),
            fake_003d6c60,
            prev_cell(fake_003d6c60),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D6768),
            fake_003d6768,
            prev_cell(fake_003d6768),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AFD10),
            fake_002afd10,
            prev_cell(fake_002afd10),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_00317e30,
            prev_cell(fake_00317e30),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D3058),
            fake_003d3058,
            prev_cell(fake_003d3058),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B4A20),
            fake_002b4a20,
            prev_cell(fake_002b4a20),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B21E0),
            fake_002b21e0,
            prev_cell(fake_002b21e0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_00416210,
            prev_cell(fake_00416210),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B3838),
            fake_002b3838,
            prev_cell(fake_002b3838),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B3AC0),
            fake_002b3ac0,
            prev_cell(fake_002b3ac0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B43D8),
            fake_002b43d8,
            prev_cell(fake_002b43d8),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF7A0),
            fake_002af7a0,
            prev_cell(fake_002af7a0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
            fake_00417828,
            prev_cell(fake_00417828),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004165A8),
            fake_004165a8,
            prev_cell(fake_004165a8),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D5450),
            fake_003d5450,
            prev_cell(fake_003d5450),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B1B98),
            fake_002b1b98,
            prev_cell(fake_002b1b98),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, salt, calls);
        arm(c);
        c.bus.write64(RESULT, 0);
        r
    }

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                $oldf(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $newf(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    result_pair!(
        old_spch_init,
        new_spch_init,
        ssx3_ee::s08::f_002b0ce0__generated,
        a_spch_init
    );
    result_pair!(
        old_cancel_pending,
        new_cancel_pending,
        ssx3_ee::s08::f_002b1758__generated,
        a_speech_system_cancel_pending_instance
    );
    result_pair!(
        old_song_ctor,
        new_song_ctor,
        ssx3_ee::s08::f_002b1c50__generated,
        a_song_instance_ctor
    );

    // --- SPCH_Init. -----------------------------------------------------------------------------

    #[test]
    fn spch_init_boundary() {
        fakes::boundary(old_spch_init, new_spch_init, 64, &|c, seed| {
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
            c.g[A0][0] = sx(this);
        });
    }

    // --- SpeechSystem_ClearEventContexts. -------------------------------------------------------

    #[test]
    fn speech_system_clear_event_contexts_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002b1428__generated,
            a_speech_system_clear_event_contexts,
            64,
            &|c, seed| {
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
        fakes::boundary(old_cancel_pending, new_cancel_pending, 80, &|c, seed| {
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

    // --- SongInstance_ctor (held). --------------------------------------------------------------

    #[test]
    fn song_instance_ctor_boundary() {
        let cases: [(u32, u32, u32); 16] = [
            (0x3c23_d70a, 100, 127),
            (0x3c23_d70a, 100, 200),
            (0x3c23_d70a, 50, 100),
            (0x3f80_0000, (-50i32) as u32, 100),
            (0x4000_0000, 100, 1),
            (0x3f00_0000, 10, 10),
            (0x3e80_0000, 10, 10),
            (0, 100, 100),
            (0xbf80_0000, 100, 10),
            (0x3c23_d70a, 100, 126),
            (0x3f00_0000, 101, 100),
            (0x3c23_d70a, 150, 84),
            (0x3c23_d70a, 0, 200),
            (0x42fe_0000, 1, 1),
            (0x3f80_0000, 100, 0x7fff_ffff),
            (0x3f80_0000, (-100i32) as u32, (-1i32) as u32),
        ];
        fakes::boundary(old_song_ctor, new_song_ctor, 160, &|c, seed| {
            let mut r = base(c, seed, 0x2b_1c50, 0);
            let this_low = DATA + 0x20000;
            let base_path_low = DATA + 0x20200;
            let config_low = DATA + 0x20400;
            let play_opts = DATA + 0x20800;
            let entries = DATA + 0x21000;
            let vols = DATA + 0x21400;
            let this = if seed % 6 == 0 {
                ((r.next_u32() as u64) << 32) | this_low as u64
            } else {
                sx(this_low)
            };
            let base_path = if seed % 5 == 0 {
                ((r.next_u32() as u64) << 32) | base_path_low as u64
            } else {
                sx(base_path_low)
            };
            let config = if seed % 4 == 0 {
                ((r.next_u32() as u64) << 32) | config_low as u64
            } else {
                sx(config_low)
            };
            let cfgl = config as u32;
            fill(c, &mut r, DATA + 0x20000, 0x1600 / 4);
            let cur = r.next_u32() % 3;
            put32(c, play_opts + 0x1c, cur);
            put32(c, play_opts + 0x20, entries);
            put32(c, play_opts + 0x38, vols);
            let (gain, level, vol) = cases[(seed % 16) as usize];
            put32(c, vols + 4 * cur, vol);
            put32(c, cfgl + SONGCFG_PATHLEVEL, level);
            put32(
                c,
                cfgl + SONGCFG_SONG_BIG,
                if seed % 3 == 0 { 1 } else { 2 },
            );
            put32(c, GAME_GP.wrapping_sub(0x4554), gain);
            put32(c, GAME_GP + GP_MUSIC_SYS, r.next_u32());
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x0031_7e30, high | r.next_u32() as u64);
            let high = (r.next_u32() as u64) << 32;
            set_ans64(c, 0x003d_3058, high | r.next_u32() as u64);
            set_ans(c, 0x0041_7828, 0);
            set_ans(c, 0x002b_4a20, r.next_u32());
            set_ans(c, 0x002b_21e0, r.next_u32());
            let sync_arg: u32 = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => r.next_u32(),
                _ => 1 + (r.next_u32() & 7),
            };
            c.bus.write32(crate::difftest::SP, sync_arg);
            c.g[A0][0] = this;
            c.g[A1][0] = base_path;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = config;
            c.g[T0][0] = play_opts as u64;
            c.g[T1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[T2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[T3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.bus.write64(J_SPRINTF_T0, 0);
        });
    }

    // --- MusicPlayer_PlaySong. ------------------------------------------------------------------

    #[test]
    fn music_player_play_song_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002b35a0__generated,
            a_music_player_play_song,
            120,
            &|c, seed| {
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
                c.g[A0][0] = this;
                c.g[A1][0] = song;
                c.g[A2][0] = bank_index;
                c.g[A3][0] = volume_control;
                c.g[T0][0] = sync_load;
            },
        );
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
        fakes::boundary(
            ssx3_ee::s08::f_002b3838__generated,
            a_music_player_start_song,
            144,
            &|c, seed| {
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
                c.g[A0][0] = this;
                c.g[A1][0] = song_name;
                c.g[A2][0] = bank_index;
                c.g[A3][0] = sync_load;
            },
        );
    }

    // --- MusicPlayer_SelectNextSong. ------------------------------------------------------------

    #[test]
    fn music_player_select_next_song_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002b42b8__generated,
            a_music_player_select_next_song,
            200,
            &|c, seed| {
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
        fakes::boundary(
            ssx3_ee::s14::f_003d1038__generated,
            a_path_set_paused,
            200,
            &|c, seed| {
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
            },
        );
    }
}
