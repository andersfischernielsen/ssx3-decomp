//! `bankmonitor_15` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-15`): the music
//! system's stream creation/stop and destructor, the song-instance path/stream/time/beat
//! queries, the music system's fade/skip/loop timer callbacks and overlay arm/attach helpers.
//!
//! The music system, song instances, song configurations, bank manager/bank monitor/bank
//! instance records and play-option arrays stay in guest RAM at their addresses and layouts,
//! accessed through the named offsets below. The virtual-base chain (`cMusicSys::_vb$10cStreamSys`
//! at `this + 0`, the stream system's `_vb$12cBankManager` and the bank manager's
//! `cSndPlayOpts::_vb$9cSoundSys` at `+0x1d8`) is typed `VbPtr`s, read with `vbase`. Calls to
//! every other function stay `gcall`s by address, including same-unit functions, so the call
//! logs match the old bodies'.
//!
//! `MusicPlayer_dtor`'s not-in-charge path copies the two vtables from `.rodata`
//! (`0x483928`/`0x483948`) onto a lent block of its old `0xc0`-byte frame, patches their
//! this-adjust halfwords and points the bases at the stack copies. That is the accepted
//! stack-vtable bridge from Rule 4.
//!
//! Floats use `FpuF32` wherever the generated twin's FPU results are stored to RAM or converted
//! (`SongInstance_GetPhraseMs`'s two `mul.s`, `SongInstance_GetBeatIndex`'s `div.s`/`cvt.w.s`,
//! `MusicPlayer_FadeSongVolume`'s `div.s`, and `MusicPlayer_ScheduleLoop`'s `cvt.w.s`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves (apart from
//! the dtor's lent stack-vtable frame), caller-saved register leftovers
//! for ignored argument lanes, void `v0` leftovers, and FPU scratch (`f1`/`f2`/`f20`/`f21`, the
//! `f0` residue). Kernel services: none.

use crate::abi::{div, divu, mult, reg, set_fret, set_ret};
use crate::bankmonitor_2::{REQUEST_PLAYING, song_request_status};
use crate::bankmonitor_20::path_track_status;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::guest_call;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, BANK_MONITOR, MUSIC_SYS, SsxAudio, read_audio_base, with_audio_base,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;
use ssx3_game_sys::sndstrm::{StreamStatus, get_status_value};

use crate::soundsys_10::set_position;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SONG_INSTANCE_GET_STREAM_HANDLE: u32 = 0x002b_2488;
const SNDSTRM_GET_STATUS: u32 = 0x003b_7b48;
const SONG_INSTANCE_GET_BEAT_MS: u32 = 0x002b_2690;
const SONG_INSTANCE_GET_PHRASE_MS: u32 = 0x002b_26b8;
#[cfg(test)]
const SONG_INSTANCE_PATH_CMD_B: u32 = 0x002b_2140;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const BANK_MONITOR_KILL_TIMERS: u32 = 0x002a_dde0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp + 0x6fc`: the `cMusicSys*` singleton; `gp + 0x68c`: the sound-system RNG handle.
const GP_MUSIC_SYS: u32 = 0x6fc;
const GP_SOUND_RAND: u32 = 0x68c;

/// `cMusicSys` fields.
const MUSIC_SONG_CONFIG: u32 = 0x4;
#[cfg(test)]
const MUSIC_NUM_SONGS: u32 = 0x3e4;
#[cfg(test)]
const MUSIC_CURRENT_SONG_NUM: u32 = 0x3f0;
#[cfg(test)]
const MUSIC_SONG_INSTANCE: u32 = 0x408;
#[cfg(test)]
const MUSIC_SONG_PLAYING: u32 = 0x418;
#[cfg(test)]
const MUSIC_MPF_FILE: u32 = 0x5434;
const MUSIC_LOOP_OBJ: u32 = 0x5440;
const MUSIC_SOUNDSYS: u32 = 0x5448;
const MUSIC_BANKMANAGER: u32 = 0x5450;

/// `cSongInstance` fields.
const SONG_CONFIG_PTR: u32 = 0x0;
const SONG_BANK_INDEX: u32 = 0x34;
const SONG_LOOP_STATE: u32 = 0x38;
const SONG_VOLUME_BYTE: u32 = 0x40;
const SONG_OVERLAY_ARMED: u32 = 0x4c;
const SONG_CONFIG_VTABLE: u32 = 0xa8;
const VSLOT_DELTA: u32 = 0x8;
const VSLOT_FN: u32 = 0xc;

/// `cSongConfiguration` fields.
const CFG_BEATS_PER_MEASURE: u32 = 0x64;
const CFG_MEASURES_PER_BAR: u32 = 0x68;
const CFG_PHRASES_PER_BANK: u32 = 0x6c;
const CFG_PHRASE_ALIGN: u32 = 0x74;

/// `cBankManager`: the `cBankMonitor` base starts at `bm + 0x1d8`; the word at `bm + 0x1d8`
/// is the shared `cSoundSys` virtual-base pointer; `+0x1d4` is `cAsyncSys`'s vptr, `+0xab0`
/// the monitor's vptr and `+0xacc` the `cBankInstance` table.
const BANK_MONITOR_OFFSET: u32 = 0x1d8;
const BANK_ASYNC_VPTR: u32 = 0x1d4;
const BANK_MONITOR_VPTR: u32 = 0xab0;
#[cfg(test)]
const BANK_TABLE: u32 = 0xacc;
const BANK_INSTANCE_SIZE: u32 = 0x60;
const BANK_HANDLE: u32 = 0x4;
const SOUND_VPTR: u32 = 0x4;

/// `cSndPlayOpts`/`cBankMonitor` fields relative to the monitor base (`bm + 0x1d8`).
const OPT_DEFAULT: u32 = 0x004;
#[cfg(test)]
const OPT_INST: u32 = 0x01c;
#[cfg(test)]
const OPT_CURRENT: u32 = 0x020;
#[cfg(test)]
const OPT_POS_STATIC: u32 = 0x034;
#[cfg(test)]
const OPT_BASE_VOL: u32 = 0x038;
#[cfg(test)]
const OPT_VOL_CONTROL: u32 = 0x03c;
const OPT_CALLBACK: u32 = 0x040;
#[cfg(test)]
const OPT_PTR: u32 = 0x060;
#[cfg(test)]
const OPT_VIEWPORT: u32 = 0x064;
#[cfg(test)]
const OPT_VANISH: u32 = 0x068;
#[cfg(test)]
const OPT_RADIUS: u32 = 0x06c;
#[cfg(test)]
const OPT_DELAY: u32 = 0x070;
#[cfg(test)]
const OPT_EXTERNAL_VOL: u32 = 0x074;
#[cfg(test)]
const OPT_MAP_TO_MAX_VOL: u32 = 0x078;
#[cfg(test)]
const OPT_CLOSE_ON_END: u32 = 0x07c;
#[cfg(test)]
const OPT_TWO_PLAYER_PAN: u32 = 0x080;
#[cfg(test)]
const OPT_TWO_PLAYER_SIDE: u32 = 0x084;
const SNDPLAYOPTS_SIZE: u32 = 0x18;
const CALLBACK_SIZE: u32 = 8;

/// `cDelayOpts` fields and the defaults `MusicPlayer_CreateStream` stores.
const DELAY_STRIDE: u32 = 0x10;
const DELAY_TIME: u32 = 0x0;
const DELAY_COUNT: u32 = 0x4;
const DELAY_FEEDBACK: u32 = 0x8;
const DELAY_LEVEL: u32 = 0xc;
const DELAY_INIT_TIME: u32 = 100;
const DELAY_INIT_FEEDBACK: u32 = 90;
const DELAY_INIT_LEVEL: u32 = 50;
const MAP_TO_MAX_VOL_DEFAULT: u32 = 127;
const CLOSE_ON_END_DEFAULT: u32 = 1;

/// Vtables and the monitor payloads in the game image.
const VTABLE_SOUNDSYS: u32 = 0x0048_3928;
const VTABLE_BANKMANAGER: u32 = 0x0048_3948;
const VTABLE_MONITOR: u32 = 0x0048_3b48;
const VTABLE_MUSICSYS: u32 = 0x0048_38f8;
const PAYLOAD_LOOP_START: u32 = 0x004a_3838;
const PAYLOAD_LOOP_STOP: u32 = 0x004a_3840;
const PAYLOAD_FADE: u32 = 0x004a_3850;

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

/// Call a guest function with all eight register arguments (`a0`..`a3`, `t0`..`t3`) whole; the
/// bank-monitor timer calls and the 64-bit callback words need the full registers.
fn gcall_full(c: &mut Cpu, f: u32, a: &[u64; 8]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(a))?.word())
}

/// A word of the audio system around the music system at `this` (a `cMusicSys` method's `this`).
fn mu<T>(c: &mut Cpu, this: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, this, MUSIC_SYS, f)
}

/// Change the audio system around the music system at `this`.
fn mu_mut<T>(c: &mut Cpu, this: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, this, MUSIC_SYS, f)
}

/// A word of the audio system around the bank manager at `man`.
fn bk<T>(c: &mut Cpu, man: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, man, BANK_MANAGER, f)
}

/// A word of the audio system around the bank monitor / play options at `mon`
/// (`bank manager + 0x1d8`).
fn mon_get<T>(c: &mut Cpu, mon: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, mon, BANK_MONITOR, f)
}

/// Change the audio system around the bank monitor / play options at `mon`.
fn mon_set<T>(c: &mut Cpu, mon: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, mon, BANK_MONITOR, f)
}

/// `mSongConfig[i]` of the music system at `this` (an index past the 64 stays a guest read).
fn song_config(c: &mut Cpu, this: u32, i: u32) -> u32 {
    let typed = mu(c, this, |a| a.music_song_config.get(i as usize).copied());
    typed.unwrap_or_else(|| rd32(c, this.wrapping_add(MUSIC_SONG_CONFIG).wrapping_add(i << 2)))
}

/// Store `value` at `(*field)[inst]` (the per-level array pointer fields of `cSndPlayOpts`;
/// `field` reads the pointer).
fn opt_array_word(c: &mut Cpu, mon: u32, field: fn(&SsxAudio) -> u32, value: u32) {
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let base = mon_get(c, mon, field);
    wr32(c, base.wrapping_add(inst.wrapping_mul(4)), value);
}

/// Store `value` at `mDelay[inst] + off`.
fn opt_delay_word(c: &mut Cpu, mon: u32, off: u32, value: u32) {
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let base = mon_get(c, mon, |a| a.opts_delay);
    wr32(
        c,
        base.wrapping_add(inst.wrapping_mul(DELAY_STRIDE))
            .wrapping_add(off),
        value,
    );
}

// --- Music system streams and destructor. ------------------------------------------------------

/// `cMusicSys_OpenStream(SNDPLAYOPTS* entry, int n, int maxChunks, char* mem, int size)`
/// (0x2b1780): push a play-option level on the bank monitor from `mDefault`, apply the defaults
/// and the callback clear, overwrite the level with `*entry`, create stream 2, pop the level and
/// return its handle.
#[allow(clippy::too_many_arguments)]
pub fn music_player_create_stream(
    c: &mut Cpu,
    entry: u32,
    n: u32,
    max_chunks: u32,
    mem: u32,
    size: u32,
) -> R<u32> {
    let music = rd32(c, gp(c, GP_MUSIC_SYS));
    let stream = vbase(c, music);
    let bm = vbase(c, stream);
    let mon = bm.wrapping_add(BANK_MONITOR_OFFSET);

    // mInst++, copy mDefault (three unaligned qwords) into mCurrent[mInst].
    let inst = mon_get(c, mon, |a| a.opts_inst as u32).wrapping_add(1);
    mon_set(c, mon, |a| a.opts_inst = inst as i32);
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let current =
        mon_get(c, mon, |a| a.opts_current).wrapping_add(inst.wrapping_mul(SNDPLAYOPTS_SIZE));
    let q0 = Addr(mon.wrapping_add(OPT_DEFAULT)).read_u64_unaligned(c);
    let q1 = Addr(mon.wrapping_add(OPT_DEFAULT + 8)).read_u64_unaligned(c);
    let q2 = Addr(mon.wrapping_add(OPT_DEFAULT + 16)).read_u64_unaligned(c);
    Addr(current).write_u64_unaligned(c, q0);
    Addr(current.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(current.wrapping_add(16)).write_u64_unaligned(c, q2);

    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    set_position(c, bm, inst, 0);
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let base = mon_get(c, mon, |a| a.opts_pos_static);
    wr32(c, base.wrapping_add(inst.wrapping_mul(4)), 0);
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let base = mon_get(c, mon, |a| a.opts_base_vol);
    let cur_ptr =
        mon_get(c, mon, |a| a.opts_current).wrapping_add(inst.wrapping_mul(SNDPLAYOPTS_SIZE));
    let vol = c.lb(cur_ptr) as i32;
    wr32(c, base.wrapping_add(inst.wrapping_mul(4)), vol as u32);
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let base = mon_get(c, mon, |a| a.opts_vol_control);
    wr32(c, base.wrapping_add(inst.wrapping_mul(4)), 0);

    // The level's callback slot, cleared by `memset`.
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let cb_addr = mon
        .wrapping_add(OPT_CALLBACK)
        .wrapping_add(inst.wrapping_mul(CALLBACK_SIZE));
    c.lend_at(&[cb_addr], |c| {
        ssx3_game_libc::mem::call_memset(c, cb_addr, 0, CALLBACK_SIZE)
    })?;

    opt_array_word(c, mon, |a| a.opts_ptr, 0);
    opt_array_word(c, mon, |a| a.opts_viewport, 0);
    opt_array_word(c, mon, |a| a.opts_vanish, 0);
    opt_array_word(c, mon, |a| a.opts_radius, 0);
    opt_delay_word(c, mon, DELAY_COUNT, 0);
    opt_delay_word(c, mon, DELAY_TIME, DELAY_INIT_TIME);
    opt_delay_word(c, mon, DELAY_FEEDBACK, DELAY_INIT_FEEDBACK);
    opt_delay_word(c, mon, DELAY_LEVEL, DELAY_INIT_LEVEL);
    opt_array_word(c, mon, |a| a.opts_external_vol, 0);
    opt_array_word(c, mon, |a| a.opts_two_player_pan, 0);
    opt_array_word(c, mon, |a| a.opts_two_player_side, 0);
    opt_array_word(c, mon, |a| a.opts_map_to_max_vol, MAP_TO_MAX_VOL_DEFAULT);
    opt_array_word(c, mon, |a| a.opts_close_on_end, CLOSE_ON_END_DEFAULT);

    // Overwrite the new level with *entry (reload the music-system chain first).
    let music = rd32(c, gp(c, GP_MUSIC_SYS));
    let stream = vbase(c, music);
    let bm = vbase(c, stream);
    let mon = bm.wrapping_add(BANK_MONITOR_OFFSET);
    let inst = mon_get(c, mon, |a| a.opts_inst as u32);
    let dest =
        mon_get(c, mon, |a| a.opts_current).wrapping_add(inst.wrapping_mul(SNDPLAYOPTS_SIZE));
    let e0 = Addr(entry).read_u64_unaligned(c);
    let e1 = Addr(entry.wrapping_add(8)).read_u64_unaligned(c);
    let e2 = Addr(entry.wrapping_add(16)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, e0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, e1);
    Addr(dest.wrapping_add(16)).write_u64_unaligned(c, e2);

    let music = rd32(c, gp(c, GP_MUSIC_SYS));
    let stream = vbase(c, music);
    crate::streamsys_3::call_stream_array_create_stream_ex(
        c, stream, 2, 0, mem, size, n, max_chunks,
    )?;

    let music = rd32(c, gp(c, GP_MUSIC_SYS));
    let stream = vbase(c, music);
    let bm = vbase(c, stream);
    let mon = bm.wrapping_add(BANK_MONITOR_OFFSET);
    let inst = mon_get(c, mon, |a| a.opts_inst as u32).wrapping_sub(1);
    mon_set(c, mon, |a| a.opts_inst = inst as i32);
    crate::streamsys::call_stream_array_get_stream_handle(c, stream, 2)
}

/// `cMusicSys_PurgeStream(void)` (0x2b1a70): stop stream 2 of the music stream system.
pub fn music_player_stop_stream(c: &mut Cpu) -> R<()> {
    let music = rd32(c, gp(c, GP_MUSIC_SYS));
    let stream = vbase(c, music);
    ssx3_game_fe::menu_audio_lifetime_support::call_stop_stream_adapter(c, stream, 2)?;
    Ok(())
}

/// `cMusicSys::~cMusicSys()` (0x2b3398): install the music/system vtables (and, for a
/// not-in-charge destructor, the stack copies of the base vtables with adjusted deltas),
/// destroy the song configurations through their vtables, free the MPF file and the song
/// instance, clear `gMusicSys`, then destroy the virtual bases and/or delete `self` by `flags`.
pub fn music_player_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    // The old 0xc0-byte frame is lent whole: the two vtable copies in it stay in the bases'
    // vptrs.
    lend(c, 0xc0, |c, frame| -> R<()> {
        // Part A: the fixed vtable pointers.
        wr32(c, this.wrapping_add(MUSIC_LOOP_OBJ), VTABLE_MUSICSYS);
        let stream = vbase(c, this);
        let bm = vbase(c, stream);
        let sound = vbase(c, bm.wrapping_add(BANK_MONITOR_OFFSET));
        wr32(c, sound.wrapping_add(SOUND_VPTR), VTABLE_SOUNDSYS);
        let stream = vbase(c, this);
        let bm = vbase(c, stream);
        wr32(c, bm.wrapping_add(BANK_MONITOR_VPTR), VTABLE_MONITOR);
        let stream = vbase(c, this);
        let bm = vbase(c, stream);
        wr32(c, bm.wrapping_add(BANK_ASYNC_VPTR), VTABLE_BANKMANAGER);

        if flags == 0 {
            // Part B: not-in-charge construction of the base vtables on the frame.
            let q_a1 = c.ld(VTABLE_SOUNDSYS);
            let q_v1 = c.ld(VTABLE_SOUNDSYS.wrapping_add(0x10));
            let q_a0 = c.ld(VTABLE_SOUNDSYS.wrapping_add(0x18));
            let q_v0 = c.ld(VTABLE_SOUNDSYS.wrapping_add(0x8));
            c.sd(frame, q_a1);
            c.sd(frame.wrapping_add(0x18), q_a0);
            c.sd(frame.wrapping_add(0x10), q_v1);
            c.sd(frame.wrapping_add(0x8), q_v0);

            let stream = vbase(c, this);
            let bm = vbase(c, stream);
            let sound = vbase(c, bm.wrapping_add(BANK_MONITOR_OFFSET));
            let delta0 = c.lhu(VTABLE_SOUNDSYS.wrapping_add(0x8)) as u32;
            wr32(c, sound.wrapping_add(SOUND_VPTR), frame);

            let t1 = c.ld(VTABLE_BANKMANAGER);
            let t2 = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x8));
            let t3 = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x10));
            let t0 = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x18));
            let a2q = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x20));
            let a1q = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x28));
            let v1q = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x30));

            let stream = vbase(c, this);
            let bm = vbase(c, stream);
            let sound = vbase(c, bm.wrapping_add(BANK_MONITOR_OFFSET));
            let sound_delta = this.wrapping_sub(sound.wrapping_sub(MUSIC_SOUNDSYS));
            let patched0 = delta0.wrapping_add(sound_delta);
            c.sd(frame.wrapping_add(0x50), v1q);
            c.sd(frame.wrapping_add(0x20), t1);
            c.sh(frame.wrapping_add(0x8), patched0 as u64);
            c.sd(frame.wrapping_add(0x28), t2);
            c.sd(frame.wrapping_add(0x30), t3);
            c.sd(frame.wrapping_add(0x38), t0);
            c.sd(frame.wrapping_add(0x40), a2q);
            c.sd(frame.wrapping_add(0x48), a1q);

            let delta1 = c.lhu(VTABLE_BANKMANAGER.wrapping_add(0x8)) as u32;
            let stream = vbase(c, this);
            let bm = vbase(c, stream);
            wr32(
                c,
                bm.wrapping_add(BANK_ASYNC_VPTR),
                frame.wrapping_add(0x20),
            );
            let stream = vbase(c, this);
            let bm = vbase(c, stream);
            let bank_delta = this.wrapping_sub(bm.wrapping_sub(MUSIC_BANKMANAGER));
            let patched1 = delta1.wrapping_add(bank_delta);
            c.sh(frame.wrapping_add(0x28), patched1 as u64);
        }

        // Part C: destroy the song configurations through their vtable slot at +0xa8.
        if mu(c, this, |a| a.music_num_songs) > 0 {
            let mut i: i32 = 0;
            loop {
                let config = song_config(c, this, i as u32);
                if config != 0 {
                    let vt = rd32(c, config.wrapping_add(SONG_CONFIG_VTABLE));
                    let delta = c.lh(vt.wrapping_add(VSLOT_DELTA)) as u32;
                    let func = rd32(c, vt.wrapping_add(VSLOT_FN));
                    let this_adj = config.wrapping_add(delta);
                    gcall(c, func, [this_adj, 3])?;
                }
                let count = mu(c, this, |a| a.music_num_songs);
                i = i.wrapping_add(1);
                if i < count {
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_34d8);
                    }
                } else {
                    break;
                }
            }
        }

        // Part D: free the MPF file, then destroy the song instance.
        let mpf = mu(c, this, |a| a.music_mpf_file);
        if mpf != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, mpf)?;
        }
        let song = mu(c, this, |a| a.music_song_instance);
        if song != 0 {
            ssx3_game_fe::menu_audio_lifetime_support::call_destroy_song_adapter(c, song, 3)?;
        }

        // Part E: clear the singleton; flags bit 1 destroys the shared virtual bases.
        wr32(c, gp(c, GP_MUSIC_SYS), 0);
        if flags & 2 != 0 {
            let stream = vbase(c, this);
            crate::streamsys_4::call_stream_array_dtor(c, stream, 0)?;
            let stream = vbase(c, this);
            let bm = vbase(c, stream);
            crate::bankmanager_5::call_snd_bank_man_dtor(c, bm, 0)?;
            let stream = vbase(c, this);
            let bm = vbase(c, stream);
            let sound = vbase(c, bm.wrapping_add(BANK_MONITOR_OFFSET));
            crate::streamsys::call_sound_manager_ref_dtor(c, sound, 0)?;
        }
        if flags & 1 != 0 {
            ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
        }
        Ok(())
    })
}

// --- Song instance path/stream queries. --------------------------------------------------------

/// `void SongInstance_PathCmdB(int position)` (0x2b2140): `PATH_SetTrackLookahead(0x11000001,
/// position)`; the position argument arrives in `a1` and is passed through untouched.
pub fn song_instance_path_cmd_b(c: &mut Cpu, position: u32) -> R<u32> {
    crate::bankmonitor_20::call_path_set_track_lookahead(c, 0x1100_0001, position)
}

/// `int SongInstance_PickRandomPhraseOffset(SongInstance* self)` (0x2b2500): a random phrase
/// index (`Audio_Rand % (phrasesPerBank - 1)`) times the configuration's phrase alignment.
pub fn song_instance_pick_random_phrase_offset(c: &mut Cpu, this: u32) -> R<u32> {
    let _rng = rd32(c, gp(c, GP_SOUND_RAND));
    let rand = crate::bankmonitor::call_audio_rand(c)?;
    let config = rd32(c, this.wrapping_add(SONG_CONFIG_PTR));
    let divisor = rd32(c, config.wrapping_add(CFG_PHRASES_PER_BANK)).wrapping_sub(1);
    let (_, remainder) = divu(c, rand, divisor);
    let align = rd32(c, config.wrapping_add(CFG_PHRASE_ALIGN));
    Ok(mult(c, remainder, align))
}

/// `int SongInstance_GetPathStatusField(void)` (0x2b2550): the node that the song's track plays,
/// -1 when it has ended.
pub fn song_instance_get_path_status_field(c: &mut Cpu) -> R<i32> {
    let status = path_track_status(c, 0x1100_0001)?;
    // The game returns a stale stack word while PATH is off or busy. That is not the end of
    // the song: 0 makes the only caller, `SSXAudioSystem_SongEndCallback`, ask again.
    Ok(status.map_or(0, |status| status.node))
}

/// `int SongInstance_GetStreamStatus(SongInstance* self, void* out)` (0x2b2578): -1 when the
/// song has no stream handle; else `SNDSTRM_GetStatus(handle, out)`.
pub fn song_instance_get_stream_status(c: &mut Cpu, this: u64, out: u32) -> R<u32> {
    match song_stream_handle(c, this)? {
        None => Ok(u32::MAX),
        Some(handle) => gcall_full(c, SNDSTRM_GET_STATUS, &[handle, sx(out), 0, 0, 0, 0, 0, 0]),
    }
}

/// [`song_instance_get_stream_status`] for typed callers: `None` when the song has no stream.
pub(crate) fn song_stream_status(c: &mut Cpu, this: u64) -> R<Option<StreamStatus>> {
    match song_stream_handle(c, this)? {
        None => Ok(None),
        Some(handle) => get_status_value(c, handle as u32).map(Some),
    }
}

/// The song's stream handle, which the game asks for twice: whether it has one, then which.
fn song_stream_handle(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let handle = guest_call::call_words(c, SONG_INSTANCE_GET_STREAM_HANDLE, &[this])?;
    if (handle as i64) < 0 {
        return Ok(None);
    }
    guest_call::call_words(c, SONG_INSTANCE_GET_STREAM_HANDLE, &[this]).map(Some)
}

/// `float SongInstance_GetTimeRemaining(SongInstance* self)` (0x2b2640): how long the song's
/// request still plays, or the length of a phrase if it does not play.
pub fn song_instance_get_time_remaining(c: &mut Cpu, this: u64) -> R<FpuF32> {
    let request = song_request_status(c, this)?;
    if request.state == REQUEST_PLAYING {
        return Ok(FpuF32::from_i32(request.remaining_ms as i32));
    }
    guest_call::call_words(c, SONG_INSTANCE_GET_PHRASE_MS, &[this])?;
    Ok(FpuF32(c.f[0]))
}

/// `float SongInstance_GetPhraseMs(SongInstance* self)` (0x2b26b8): the beat length times the
/// song's two beat-count fields (as floats).
pub fn song_instance_get_phrase_ms(c: &mut Cpu, this: u32) -> R<FpuF32> {
    gcall(c, SONG_INSTANCE_GET_BEAT_MS, [this])?;
    let beat = FpuF32(c.f[0]);
    let config = rd32(c, this.wrapping_add(SONG_CONFIG_PTR));
    let beats = FpuF32::from_i32(rd32(c, config.wrapping_add(CFG_BEATS_PER_MEASURE)) as i32);
    let measures = FpuF32::from_i32(rd32(c, config.wrapping_add(CFG_MEASURES_PER_BAR)) as i32);
    Ok((beat * beats) * measures)
}

/// `void SongInstance_GetTimeRemaining_Wrapper(SongInstance* self)` (0x2b26f8): a forwarding
/// wrapper for `SongInstance_GetTimeRemaining`; the float result stays in `f0`.
pub fn song_instance_get_time_remaining_wrapper(c: &mut Cpu, this: u32) -> R<()> {
    call_song_instance_get_time_remaining(c, this)?;
    Ok(())
}

/// `int SongInstance_GetBeatIndex(SongInstance* self)` (0x2b2778): the playback position
/// divided by the beat length, truncated to an int.
pub fn song_instance_get_beat_index(c: &mut Cpu, this: u32) -> R<u32> {
    crate::bankmonitor_2::call_song_instance_get_position_ms(c, this)?;
    let position = FpuF32(c.f[0]);
    gcall(c, SONG_INSTANCE_GET_BEAT_MS, [this])?;
    let beat = FpuF32(c.f[0]);
    let index = position.div(beat).to_i32();
    Ok(index as u32)
}

/// `bool SongInstance_IsLoopBankBusy(SongInstance* self, MusicPlayer* other)` (0x2b27c0): true
/// while the song's loops are active (`+0x4c`); else, under the sound lock, whether the song's
/// bank entry is marked and its bank is in use.
pub fn song_instance_is_loop_bank_busy(c: &mut Cpu, this: u32, other: u32) -> R<u32> {
    if rd32(c, this.wrapping_add(SONG_OVERLAY_ARMED)) != 0 {
        return Ok(1);
    }
    let slot = rd32(c, this.wrapping_add(SONG_BANK_INDEX));
    let mut busy = 0u32;
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let table = bk(c, other, |a| a.bank_manager_bank);
    let status = rd32(c, table.wrapping_add(slot.wrapping_mul(BANK_INSTANCE_SIZE)));
    if (status ^ 1) == 0 {
        let handle = crate::bankmanager_7::call_snd_bank_man_get_bank_handle(c, other, slot)?;
        let _ = ssx3_game_sys::snd_util::call_bank_is_in_use(c, handle)?;
        let in_use = reg(c, V0);
        busy = ((in_use ^ 1) < 1) as u32;
    }
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(if busy != 0 { 1 } else { 0 })
}

// --- Music system wrappers and timer callbacks. ------------------------------------------------

/// `void MusicPlayer_PathCmdB(MusicPlayer* self, int position)` (0x2b3c60): when a song is
/// playing, forward the position to `SongInstance_PathCmdB`.
pub fn music_player_path_cmd_b(c: &mut Cpu, this: u32, position: u32) -> R<()> {
    if mu(c, this, |a| a.music_song_playing as u32) != 0 {
        let song = mu(c, this, |a| a.music_song_instance);
        if song != 0 {
            call_song_instance_path_cmd_b(c, position)?;
        }
    }
    Ok(())
}

/// `void MusicPlayer_ApplySongVolume(MusicPlayer* self, int volume)` (0x2b3cd8): when a song
/// is playing, forward the volume to `SongInstance_SetVolume`.
pub fn music_player_apply_song_volume(c: &mut Cpu, this: u32, volume: u32) -> R<()> {
    if mu(c, this, |a| a.music_song_playing as u32) != 0 {
        let song = mu(c, this, |a| a.music_song_instance);
        if song != 0 {
            ssx3_game_fe::song_contract_support::call_set_low_pass_adapter(c, song, volume)?;
        }
    }
    Ok(())
}

/// `void MusicPlayer_FadeSongVolume(MusicPlayer* self, signed char target, float duration)`
/// (0x2b3d80): when the song's base volume differs from `target`, start a 40-ms fade.
pub fn music_player_fade_song_volume(
    c: &mut Cpu,
    this: u32,
    target: i8,
    duration: FpuF32,
) -> R<()> {
    let song = mu(c, this, |a| a.music_song_instance);
    if song == 0 {
        return Ok(());
    }
    let current = c.lb(song.wrapping_add(SONG_VOLUME_BYTE)) as i32;
    let target_i = target as i32;
    if target_i == current {
        return Ok(());
    }
    let diff = target_i.wrapping_sub(current);
    let (quotient, _) = div(c, diff as u32, 25);
    let fade_volume = FpuF32::from_i32(current);
    mu_mut(c, this, |a| {
        a.music_fade_target = target_i;
        a.music_fade_volume = f32::from_bits(fade_volume.0);
    });
    let stream = vbase(c, this);
    let payload = c.ld(PAYLOAD_FADE);
    let step = FpuF32::from_i32(quotient as i32).div(duration);
    mu_mut(c, this, |a| a.music_fade_step = f32::from_bits(step.0));
    let bm = vbase(c, stream);
    let monitor = bm.wrapping_add(BANK_MONITOR_OFFSET);
    gcall_full(
        c,
        BANK_MONITOR_ADD_TIMER,
        &[sx(monitor), 0x28, payload, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void MusicPlayer_SkipSongs(MusicPlayer* self, int n)` (0x2b4180): reset the current song
/// number and advance `n + 1` times.
pub fn music_player_skip_songs(c: &mut Cpu, this: u32, n: i64) -> R<()> {
    mu_mut(c, this, |a| a.music_current_song_num = -1);
    crate::bankmonitor_9::call_music_player_select_next_song(c, this, 0, 0)?;
    if n > 0 {
        let mut left = n;
        loop {
            left = (left as u32).wrapping_sub(1) as i32 as i64;
            crate::bankmonitor_9::call_music_player_select_next_song(c, this, 0, 0)?;
            if left != 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x002b_41b8);
                }
            } else {
                break;
            }
        }
    }
    Ok(())
}

/// `void MusicPlayer_StartLoops(MusicPlayer* self)` (0x2b4470): when a song plays and its
/// overlay is not armed, arm it and add the loop-start monitor timer.
pub fn music_player_start_loops(c: &mut Cpu, this: u32) -> R<()> {
    let song = mu(c, this, |a| a.music_song_instance);
    if song == 0 {
        return Ok(());
    }
    if rd32(c, song.wrapping_add(SONG_OVERLAY_ARMED)) != 0 {
        return Ok(());
    }
    wr32(c, song.wrapping_add(SONG_OVERLAY_ARMED), 1);
    let payload = c.ld(PAYLOAD_LOOP_START);
    let stream = vbase(c, this);
    let bm = vbase(c, stream);
    let monitor = bm.wrapping_add(BANK_MONITOR_OFFSET);
    gcall_full(
        c,
        BANK_MONITOR_ADD_TIMER,
        &[sx(monitor), 0, payload, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void MusicPlayer_StopLoops(MusicPlayer* self)` (0x2b44d8): when a song plays, destroy both
/// loop monitor callbacks and clear the overlay flag.
pub fn music_player_stop_loops(c: &mut Cpu, this: u32) -> R<()> {
    let song = mu(c, this, |a| a.music_song_instance);
    if song != 0 {
        let stream = vbase(c, this);
        let payload = c.ld(PAYLOAD_LOOP_START);
        let bm = vbase(c, stream);
        let monitor = bm.wrapping_add(BANK_MONITOR_OFFSET);
        gcall_full(
            c,
            BANK_MONITOR_KILL_TIMERS,
            &[sx(monitor), payload, 0, 0, 0, 0, 0, 0],
        )?;
        let stream = vbase(c, this);
        let payload = c.ld(PAYLOAD_LOOP_STOP);
        let bm = vbase(c, stream);
        let monitor = bm.wrapping_add(BANK_MONITOR_OFFSET);
        gcall_full(
            c,
            BANK_MONITOR_KILL_TIMERS,
            &[sx(monitor), payload, 0, 0, 0, 0, 0, 0],
        )?;
        crate::bankmanager_2::call_music_player_clear_loops_active(c, this)?;
    }
    Ok(())
}

/// `void MusicPlayer_TimerForwardSlot1(MusicPlayer* self, cMonitorInstance* cue)`
/// (0x2b4540): call the music-system vtable slot stored in the loop object with `self + delta`
/// and the cue argument passed through in `a1`.
pub fn music_player_timer_forward_slot1(c: &mut Cpu, this: u32, cue: u32) -> R<()> {
    let obj = rd32(c, this.wrapping_add(MUSIC_LOOP_OBJ));
    let delta = c.lh(obj.wrapping_add(VSLOT_DELTA)) as u32;
    let func = rd32(c, obj.wrapping_add(VSLOT_FN));
    let this_adj = this.wrapping_add(delta);
    gcall(c, func, [this_adj, cue])?;
    Ok(())
}

/// `void MusicPlayer_ScheduleLoop(MusicPlayer* self, cSongInstance* ent)` (0x2b4568): arm the
/// beat-synchronised overlay callback from the song's beat data and a random phrase start.
pub fn music_player_schedule_loop(c: &mut Cpu, this: u32, ent: u32) -> R<()> {
    let song = mu(c, this, |a| a.music_song_instance);
    if song == 0 {
        return Ok(());
    }
    gcall(c, SONG_INSTANCE_GET_BEAT_MS, [ent])?;
    let beat_ms = FpuF32(c.f[0]);
    crate::bankmonitor_2::call_song_instance_get_ms_to_next_beat(c, ent)?;
    let time_to_beat = FpuF32(c.f[0]);
    let beat_index = call_song_instance_get_beat_index(c, ent)?;
    let next_beat = beat_index.wrapping_add(1) as i32 as i64;
    let _ = call_song_instance_pick_random_phrase_offset(c, ent)?;
    let phrase = c.g[V0][0];
    let stream = vbase(c, this);
    let payload = c.ld(PAYLOAD_LOOP_STOP);
    let bm = vbase(c, stream);
    let song = mu(c, this, |a| a.music_song_instance);
    let monitor = bm.wrapping_add(BANK_MONITOR_OFFSET);
    let delay = time_to_beat.to_i32() as i64 as u64;
    let beat_len = beat_ms.to_i32() as i64 as u64;
    gcall_full(
        c,
        BANK_MONITOR_ADD_TIMER,
        &[
            sx(monitor),
            delay,
            payload,
            sx(song),
            phrase,
            next_beat as u64,
            beat_len,
            0,
        ],
    )?;
    Ok(())
}

/// `int MusicPlayer_AttachLoopBank(MusicPlayer* self)` (0x2b4620): mark the song's overlay as
/// armed; when it is loading, wait for bank status 1, request the overlay part and move it to
/// state 2. Returns 1 when ready (state 2 or just started), else 0.
pub fn music_player_attach_loop_bank(c: &mut Cpu, this: u32) -> R<u32> {
    let song = mu(c, this, |a| a.music_song_instance);
    if song == 0 {
        return Ok(0);
    }
    wr32(c, song.wrapping_add(SONG_OVERLAY_ARMED), 1);
    let state = rd32(c, song.wrapping_add(SONG_LOOP_STATE)) as i32;
    if state != 1 {
        return Ok((state == 2) as u32);
    }
    let index = rd32(c, song.wrapping_add(SONG_BANK_INDEX));
    let stream = vbase(c, this);
    let bm = vbase(c, stream);
    let table = bk(c, bm, |a| a.bank_manager_bank);
    let entry = table.wrapping_add(index.wrapping_mul(BANK_INSTANCE_SIZE));
    let status = rd32(c, entry);
    if (status ^ 1) != 0 {
        return Ok(0);
    }
    let handle = rd32(c, entry.wrapping_add(BANK_HANDLE));
    crate::bankmonitor_20::call_path_track_prepare(c, 0x1100_0002, 0, handle)?;
    let song = mu(c, this, |a| a.music_song_instance);
    wr32(c, song.wrapping_add(SONG_LOOP_STATE), 2);
    Ok(1)
}

/// `int MusicPlayer_LoopTimerCallback(MusicPlayer* self)` (0x2b4740): the loop timer tick.
/// Bank status 1 schedules the next beat; status 2 (loading) returns 0; every other status
/// (empty, other) returns 1.
pub fn music_player_loop_timer_callback(c: &mut Cpu, this: u32) -> R<u32> {
    let song = mu(c, this, |a| a.music_song_instance);
    let stream = vbase(c, this);
    let index = rd32(c, song.wrapping_add(SONG_BANK_INDEX));
    let bm = vbase(c, stream);
    let table = bk(c, bm, |a| a.bank_manager_bank);
    let status = rd32(
        c,
        table.wrapping_add(index.wrapping_mul(BANK_INSTANCE_SIZE)),
    ) as i32;
    if status == 1 {
        call_music_player_schedule_loop(c, this, song)?;
        return Ok(1);
    }
    Ok(if status == 2 { 0 } else { 1 })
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

fn done_f32(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_music_player_create_stream(c: &mut Cpu) {
    adapt(c, e_music_player_create_stream)
}

fn e_music_player_create_stream(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_create_stream(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
    )?))
}

fn a_music_player_stop_stream(c: &mut Cpu) {
    adapt(c, e_music_player_stop_stream)
}

fn e_music_player_stop_stream(c: &mut Cpu, _: &Args) -> Done {
    music_player_stop_stream(c)?;
    Ok(Out::VOID)
}

fn a_song_instance_path_cmd_b(c: &mut Cpu) {
    adapt(c, e_song_instance_path_cmd_b)
}

fn e_song_instance_path_cmd_b(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(song_instance_path_cmd_b(c, a.w(1))?))
}

fn a_song_instance_pick_random_phrase_offset(c: &mut Cpu) {
    adapt(c, e_song_instance_pick_random_phrase_offset)
}

fn e_song_instance_pick_random_phrase_offset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(song_instance_pick_random_phrase_offset(
        c,
        a.w(0),
    )?))
}

fn a_song_instance_get_path_status_field(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = song_instance_get_path_status_field(c).map(|node| node as u32);
    done_u32(c, ra, r);
}

fn a_song_instance_get_stream_status(c: &mut Cpu) {
    adapt(c, e_song_instance_get_stream_status)
}

fn e_song_instance_get_stream_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(song_instance_get_stream_status(
        c,
        a.d(0),
        a.w(1),
    )?))
}

fn a_song_instance_get_time_remaining(c: &mut Cpu) {
    adapt(c, e_song_instance_get_time_remaining)
}

fn e_song_instance_get_time_remaining(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(song_instance_get_time_remaining(c, a.d(0))?))
}

fn a_song_instance_get_phrase_ms(c: &mut Cpu) {
    adapt(c, e_song_instance_get_phrase_ms)
}

fn e_song_instance_get_phrase_ms(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(song_instance_get_phrase_ms(c, a.w(0))?))
}

fn a_song_instance_get_time_remaining_wrapper(c: &mut Cpu) {
    adapt(c, e_song_instance_get_time_remaining_wrapper)
}

fn e_song_instance_get_time_remaining_wrapper(c: &mut Cpu, a: &Args) -> Done {
    song_instance_get_time_remaining_wrapper(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_song_instance_get_beat_index(c: &mut Cpu) {
    adapt(c, e_song_instance_get_beat_index)
}

fn e_song_instance_get_beat_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(song_instance_get_beat_index(c, a.w(0))?))
}

fn a_song_instance_is_loop_bank_busy(c: &mut Cpu) {
    adapt(c, e_song_instance_is_loop_bank_busy)
}

fn e_song_instance_is_loop_bank_busy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(song_instance_is_loop_bank_busy(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_music_player_dtor(c: &mut Cpu) {
    adapt(c, e_music_player_dtor)
}

fn e_music_player_dtor(c: &mut Cpu, a: &Args) -> Done {
    music_player_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_music_player_path_cmd_b(c: &mut Cpu) {
    adapt(c, e_music_player_path_cmd_b)
}

fn e_music_player_path_cmd_b(c: &mut Cpu, a: &Args) -> Done {
    music_player_path_cmd_b(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_music_player_apply_song_volume(c: &mut Cpu) {
    adapt(c, e_music_player_apply_song_volume)
}

fn e_music_player_apply_song_volume(c: &mut Cpu, a: &Args) -> Done {
    music_player_apply_song_volume(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_music_player_fade_song_volume(c: &mut Cpu) {
    adapt(c, e_music_player_fade_song_volume)
}

fn e_music_player_fade_song_volume(c: &mut Cpu, a: &Args) -> Done {
    music_player_fade_song_volume(c, a.w(0), a.w(1) as u8 as i8, a.f(0))?;
    Ok(Out::VOID)
}

fn a_music_player_skip_songs(c: &mut Cpu) {
    adapt(c, e_music_player_skip_songs)
}

fn e_music_player_skip_songs(c: &mut Cpu, a: &Args) -> Done {
    music_player_skip_songs(c, a.w(0), a.d(1) as i64)?;
    Ok(Out::VOID)
}

fn a_music_player_start_loops(c: &mut Cpu) {
    adapt(c, e_music_player_start_loops)
}

fn e_music_player_start_loops(c: &mut Cpu, a: &Args) -> Done {
    music_player_start_loops(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_music_player_stop_loops(c: &mut Cpu) {
    adapt(c, e_music_player_stop_loops)
}

fn e_music_player_stop_loops(c: &mut Cpu, a: &Args) -> Done {
    music_player_stop_loops(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_music_player_timer_forward_slot1(c: &mut Cpu) {
    adapt(c, e_music_player_timer_forward_slot1)
}

fn e_music_player_timer_forward_slot1(c: &mut Cpu, a: &Args) -> Done {
    music_player_timer_forward_slot1(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_music_player_schedule_loop(c: &mut Cpu) {
    adapt(c, e_music_player_schedule_loop)
}

fn e_music_player_schedule_loop(c: &mut Cpu, a: &Args) -> Done {
    music_player_schedule_loop(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_music_player_attach_loop_bank(c: &mut Cpu) {
    adapt(c, e_music_player_attach_loop_bank)
}

fn e_music_player_attach_loop_bank(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_attach_loop_bank(c, a.w(0))?))
}

fn a_music_player_loop_timer_callback(c: &mut Cpu) {
    adapt(c, e_music_player_loop_timer_callback)
}

fn e_music_player_loop_timer_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(music_player_loop_timer_callback(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// MusicPlayer_AttachLoopBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_attach_loop_bank(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4620;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_attach_loop_bank)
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
        let r = music_player_attach_loop_bank(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_PickRandomPhraseOffset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_song_instance_pick_random_phrase_offset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b2500;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_song_instance_pick_random_phrase_offset)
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
        let r = song_instance_pick_random_phrase_offset(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_GetTimeRemaining called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_song_instance_get_time_remaining(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b2640;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_song_instance_get_time_remaining)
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
        let r = song_instance_get_time_remaining(c, ssx3_ee_rt::cpu::sx(x0));
        done_f32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_GetBeatIndex called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_song_instance_get_beat_index(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b2778;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_song_instance_get_beat_index)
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
        let r = song_instance_get_beat_index(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SongInstance_PathCmdB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_song_instance_path_cmd_b(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b2140;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_song_instance_path_cmd_b)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = song_instance_path_cmd_b(c, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b3398;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_dtor)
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
        let r = music_player_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MusicPlayer_ScheduleLoop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_music_player_schedule_loop(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b4568;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_music_player_schedule_loop)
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
        let r = music_player_schedule_loop(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_1780,
        a_music_player_create_stream,
        "MusicPlayer_CreateStream",
    ),
    (
        0x002b_1a70,
        a_music_player_stop_stream,
        "MusicPlayer_StopStream",
    ),
    (
        0x002b_2140,
        a_song_instance_path_cmd_b,
        "SongInstance_PathCmdB",
    ),
    (
        0x002b_2500,
        a_song_instance_pick_random_phrase_offset,
        "SongInstance_PickRandomPhraseOffset",
    ),
    (
        0x002b_2550,
        a_song_instance_get_path_status_field,
        "SongInstance_GetPathStatusField",
    ),
    (
        0x002b_2578,
        a_song_instance_get_stream_status,
        "SongInstance_GetStreamStatus",
    ),
    (
        0x002b_2640,
        a_song_instance_get_time_remaining,
        "SongInstance_GetTimeRemaining",
    ),
    (
        0x002b_26b8,
        a_song_instance_get_phrase_ms,
        "SongInstance_GetPhraseMs",
    ),
    (
        0x002b_26f8,
        a_song_instance_get_time_remaining_wrapper,
        "SongInstance_GetTimeRemaining_Wrapper",
    ),
    (
        0x002b_2778,
        a_song_instance_get_beat_index,
        "SongInstance_GetBeatIndex",
    ),
    (
        0x002b_27c0,
        a_song_instance_is_loop_bank_busy,
        "SongInstance_IsLoopBankBusy",
    ),
    (0x002b_3398, a_music_player_dtor, "MusicPlayer_dtor"),
    (
        0x002b_3c60,
        a_music_player_path_cmd_b,
        "MusicPlayer_PathCmdB",
    ),
    (
        0x002b_3cd8,
        a_music_player_apply_song_volume,
        "MusicPlayer_ApplySongVolume",
    ),
    (
        0x002b_3d80,
        a_music_player_fade_song_volume,
        "MusicPlayer_FadeSongVolume",
    ),
    (
        0x002b_4180,
        a_music_player_skip_songs,
        "MusicPlayer_SkipSongs",
    ),
    (
        0x002b_4470,
        a_music_player_start_loops,
        "MusicPlayer_StartLoops",
    ),
    (
        0x002b_44d8,
        a_music_player_stop_loops,
        "MusicPlayer_StopLoops",
    ),
    (
        0x002b_4540,
        a_music_player_timer_forward_slot1,
        "MusicPlayer_TimerForwardSlot1",
    ),
    (
        0x002b_4568,
        a_music_player_schedule_loop,
        "MusicPlayer_ScheduleLoop",
    ),
    (
        0x002b_4620,
        a_music_player_attach_loop_bank,
        "MusicPlayer_AttachLoopBank",
    ),
    (
        0x002b_4740,
        a_music_player_loop_timer_callback,
        "MusicPlayer_LoopTimerCallback",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::driver_fakes::{self, Row, Script};
    use crate::path_fakes;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv`).
    const GATE: u32 = DATA + 0x2270;
    const MAGIC: u32 = 0x5e20_0018;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;

    const CFG_ANS0: u32 = CFG + 0x00;
    const CFG_ANS1: u32 = CFG + 0x04;
    const CFG_ANS2: u32 = CFG + 0x08;
    const CFG_ANS3: u32 = CFG + 0x0c;
    const CFG_ANS4: u32 = CFG + 0x10;
    const CFG_ANS5: u32 = CFG + 0x14;
    const CFG_FLOAT0: u32 = CFG + 0x20;
    const CFG_FLOAT1: u32 = CFG + 0x24;
    const CFG_MUTATE: u32 = CFG + 0x28;
    const CFG_MUT_ADDR: u32 = CFG + 0x2c;
    const CFG_MUT_VAL: u32 = CFG + 0x30;
    const CFG_IDX: u32 = CFG + 0x34;

    const JOURNAL: u32 = FIX + 0x200;
    const J_T0: u32 = JOURNAL;
    const J_T1: u32 = JOURNAL + 0x08;
    const J_T2: u32 = JOURNAL + 0x10;
    const J_T3: u32 = JOURNAL + 0x18;

    const MUT_BEAT_MS: u32 = 1;
    const MUT_PICK_PHRASE: u32 = 2;
    const MUT_AUDIO_RAND: u32 = 4;
    const MUT_SND_LOCK: u32 = 8;
    const MUT_EA_FREE: u32 = 16;
    const MUT_STREAM_CREATE: u32 = 32;
    const MUT_PATH_REQUEST: u32 = 64;

    const SELF: u32 = FIX + 0x1000;
    const SONG: u32 = FIX + 0x2000;
    const OBJ_ADDRESS: u32 = FIX + 0x2000;
    const CONFIG: u32 = FIX + 0x3000;
    const CONFIG2: u32 = FIX + 0x4000;
    const MUSIC: u32 = FIX + 0x6000;
    const STREAM: u32 = FIX + 0x7000;
    const BM: u32 = FIX + 0x8000;
    const ALT_MUSIC: u32 = FIX + 0x9000;
    const ALT_STREAM: u32 = FIX + 0xa000;
    const ALT_BM: u32 = FIX + 0xb000;
    const ARR0: u32 = FIX + 0xc000;
    const TABLE: u32 = FIX + 0xd000;
    const ALT_SONG: u32 = FIX + 0xe000;
    const CONFIGS: u32 = FIX + 0x1_0000;
    const VTAB2: u32 = FIX + 0x1_1000;
    const SOUND: u32 = FIX + 0x1_2000;

    const CURRENT_ARR: u32 = ARR0;
    const POS_STATIC_ARR: u32 = ARR0 + 0x60;
    const BASE_VOL_ARR: u32 = ARR0 + 0x70;
    const VOL_CONTROL_ARR: u32 = ARR0 + 0x80;
    const PTR_ARR: u32 = ARR0 + 0x90;
    const VIEWPORT_ARR: u32 = ARR0 + 0xa0;
    const VANISH_ARR: u32 = ARR0 + 0xb0;
    const RADIUS_ARR: u32 = ARR0 + 0xc0;
    const DELAY_ARR: u32 = ARR0 + 0xd0;
    const EXTERNAL_ARR: u32 = ARR0 + 0x110;
    const MAP_ARR: u32 = ARR0 + 0x120;
    const CLOSE_ARR: u32 = ARR0 + 0x130;
    const PAN_ARR: u32 = ARR0 + 0x140;
    const SIDE_ARR: u32 = ARR0 + 0x150;
    const ENTRY_BUF: u32 = ARR0 + 0x200;

    const VMETH_TIMER_TARGET: u32 = 0x002b_3cd8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn maybe_mutate(c: &mut Cpu, mask: u32) {
        if c.bus.read32(CFG_MUTATE) & mask != 0 {
            let addr = c.bus.read32(CFG_MUT_ADDR);
            let value = c.bus.read32(CFG_MUT_VAL);
            // The target may be a typed virtual-base word (`SELF`).
            crate::difftest::store32(c, addr, value);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_full(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_f0(c: &mut Cpu, bits: u32, v: u32) {
        c.f[0] = bits;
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
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let len = c.g[A2][0] as u32;
            let mut i = 0u32;
            while i < len && i < 0x1000 {
                c.bus.write8(dst.wrapping_add(i), val);
                i += 1;
            }
            answer(c, dst);
        };
        fake_stream_create_ex s08 OVERRIDE_002AA870 f_002aa870__generated |c| {
            c.bus.write64(J_T0, c.g[T0][0]);
            c.bus.write64(J_T1, c.g[T1][0]);
            c.bus.write64(J_T2, c.g[T2][0]);
            maybe_mutate(c, MUT_STREAM_CREATE);
            answer(c, 0);
        };
        fake_stream_array_get_stream_handle s08 OVERRIDE_002AB128 f_002ab128__generated |c| {
            let v = c.bus.read32(CFG_ANS0);
            answer(c, v);
        };
        fake_stream_array_stop s08 OVERRIDE_002AAE40 f_002aae40__generated |c| {
            answer(c, 0);
        };
        fake_path_set_lookahead s14 OVERRIDE_003D15C8 f_003d15c8__generated |c| {
            let v = c.bus.read32(CFG_ANS0);
            answer(c, v);
        };
        fake_path_status s14 OVERRIDE_003D11B8 f_003d11b8__generated |c| {
            let out = c.g[A1][0] as u32;
            let v = c.bus.read32(CFG_ANS0);
            c.bus.write32(out.wrapping_add(0x24), v);
            answer(c, 0);
        };
        fake_audio_rand s08 OVERRIDE_002ADF60 f_002adf60__generated |c| {
            let v = c.bus.read32(CFG_ANS0);
            maybe_mutate(c, MUT_AUDIO_RAND);
            answer(c, v);
        };
        fake_song_get_stream_handle s08 OVERRIDE_002B2488 f_002b2488__generated |c| {
            let n = c.bus.read32(CFG_IDX);
            c.bus.write32(CFG_IDX, n.wrapping_add(1));
            let (lo_at, hi_at) = if n == 0 {
                (CFG_ANS0, CFG_ANS1)
            } else {
                (CFG_ANS2, CFG_ANS3)
            };
            let lo = c.bus.read32(lo_at) as u64;
            let hi = c.bus.read32(hi_at) as u64;
            answer_full(c, lo | (hi << 32));
        };
        fake_sndstrm_get_status s13 OVERRIDE_003B7B48 f_003b7b48__generated |c| {
            let v = c.bus.read32(CFG_ANS4);
            answer(c, v);
        };
        fake_song_get_request_status s08 OVERRIDE_002B25C8 f_002b25c8__generated |c| {
            let out = c.g[A1][0] as u32;
            let status = c.bus.read32(CFG_ANS0);
            let value = c.bus.read32(CFG_ANS1);
            c.bus.write32(out, status);
            c.bus.write32(out.wrapping_add(8), value);
            answer(c, 0);
        };
        fake_song_get_position_ms s08 OVERRIDE_002B2600 f_002b2600__generated |c| {
            let bits = c.bus.read32(CFG_FLOAT0);
            answer_f0(c, bits, 0);
        };
        fake_song_get_beat_ms s08 OVERRIDE_002B2690 f_002b2690__generated |c| {
            let bits = c.bus.read32(CFG_FLOAT0);
            maybe_mutate(c, MUT_BEAT_MS);
            answer_f0(c, bits, 0);
        };
        fake_song_get_ms_to_next_beat s08 OVERRIDE_002B2718 f_002b2718__generated |c| {
            let bits = c.bus.read32(CFG_FLOAT1);
            answer_f0(c, bits, 0);
        };
        fake_song_get_phrase_ms s08 OVERRIDE_002B26B8 f_002b26b8__generated |c| {
            let bits = c.bus.read32(CFG_FLOAT0);
            answer_f0(c, bits, 0);
        };
        fake_song_get_time_remaining s08 OVERRIDE_002B2640 f_002b2640__generated |c| {
            let bits = c.bus.read32(CFG_FLOAT0);
            let v = c.bus.read32(CFG_ANS0);
            answer_f0(c, bits, v);
        };
        fake_song_get_beat_index s08 OVERRIDE_002B2778 f_002b2778__generated |c| {
            let lo = c.bus.read32(CFG_ANS0) as u64;
            let hi = c.bus.read32(CFG_ANS1) as u64;
            answer_full(c, lo | (hi << 32));
        };
        fake_song_pick_phrase s08 OVERRIDE_002B2500 f_002b2500__generated |c| {
            let lo = c.bus.read32(CFG_ANS4) as u64;
            let hi = c.bus.read32(CFG_ANS5) as u64;
            maybe_mutate(c, MUT_PICK_PHRASE);
            answer_full(c, lo | (hi << 32));
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| {
            maybe_mutate(c, MUT_SND_LOCK);
            answer(c, 0);
        };
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| {
            answer(c, 0);
        };
        fake_snd_bank_in_use s13 OVERRIDE_003B65D0 f_003b65d0__generated |c| {
            let lo = c.bus.read32(CFG_ANS0) as u64;
            let hi = c.bus.read32(CFG_ANS1) as u64;
            answer_full(c, lo | (hi << 32));
        };
        fake_snd_bank_get_handle s08 OVERRIDE_002B9F88 f_002b9f88__generated |c| {
            let v = c.bus.read32(CFG_ANS2);
            answer(c, v);
        };
        fake_song_dtor s08 OVERRIDE_002B1F78 f_002b1f78__generated |c| {
            answer(c, 0);
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            maybe_mutate(c, MUT_EA_FREE);
            answer(c, 0);
        };
        fake_stream_array_dtor s08 OVERRIDE_002AA648 f_002aa648__generated |c| {
            answer(c, 0);
        };
        fake_snd_bank_man_dtor s07 OVERRIDE_0028BB10 f_0028bb10__generated |c| {
            answer(c, 0);
        };
        fake_sound_manager_ref_dtor s08 OVERRIDE_002ADEE8 f_002adee8__generated |c| {
            answer(c, 0);
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer(c, 0);
        };
        fake_song_path_cmd_b s08 OVERRIDE_002B2140 f_002b2140__generated |c| {
            let v = c.bus.read32(CFG_ANS0);
            answer(c, v);
        };
        fake_song_set_volume s08 OVERRIDE_002B2160 f_002b2160__generated |c| {
            let v = c.bus.read32(CFG_ANS0);
            answer(c, v);
        };
        fake_bank_monitor_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            c.bus.write64(J_T0, c.g[T0][0]);
            c.bus.write64(J_T1, c.g[T1][0]);
            c.bus.write64(J_T2, c.g[T2][0]);
            c.bus.write64(J_T3, c.g[T3][0]);
            answer(c, 0);
        };
        fake_bank_monitor_kill_timers s08 OVERRIDE_002ADDE0 f_002adde0__generated |c| {
            answer(c, 0);
        };
        fake_clear_loops_active s08 OVERRIDE_002B4708 f_002b4708__generated |c| {
            answer(c, 0);
        };
        fake_select_next_song s08 OVERRIDE_002B42B8 f_002b42b8__generated |c| {
            answer(c, 0);
        };
        fake_schedule_loop s08 OVERRIDE_002B4568 f_002b4568__generated |c| {
            answer(c, 0);
        };
        fake_path_request_part s14 OVERRIDE_003D2DF8 f_003d2df8__generated |c| {
            maybe_mutate(c, MUT_PATH_REQUEST);
            answer(c, 0);
        };
        fake_virtual_timer_target s08 OVERRIDE_002B3CD8 f_002b3cd8__generated |c| {
            let v = c.bus.read32(CFG_ANS0);
            answer(c, v);
        };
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

    fn run_calls(typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ seed as u64, 0);
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            arm(c);
            for off in (0..0x40u32).step_by(4) {
                c.bus.write32(CFG + off, 0);
            }
            for off in (0..0x20u32).step_by(4) {
                c.bus.write32(JOURNAL + off, 0);
            }
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    /// [`run_calls`], then adopt the virtual-base words at `words` as `VbPtr`s (their blocks made
    /// stale) on about half the seeds, after every raw write of the fixture.
    fn run_calls_vb(
        typed: fn(&mut Cpu),
        seeds: u32,
        words: &[u32],
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run_calls(typed, seeds, &|c, r, seed| {
            fix(c, r, seed);
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                for &at in words {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                }
            }
        });
    }

    // --- MusicPlayer_CreateStream. ---------------------------------------------------------------

    wrapped!(new_create_stream, a_music_player_create_stream);

    // Straight-line: mInst++ and mDefault -> mCurrent copy, per-level resets, memset of the
    // callback pair, the remaining default tables, the *entry overwrite, CreateStreamEx and the
    // mInst--/GetStreamHandle pair. Fakes record CreateStreamEx's t0..t2; some seeds switch the
    // singleton to the alternate chain inside CreateStreamEx to check the reload before the pop.
    #[test]
    fn music_player_create_stream_boundary() {
        run_calls_vb(
            new_create_stream,
            80,
            &[MUSIC, STREAM, ALT_MUSIC, ALT_STREAM],
            &|c, r, seed| {
                c.pc = 0x002b_1780;
                let inst0 = seed % 3;
                fill(c, r, BM, 0x300 / 4);
                fill(c, r, CURRENT_ARR, 0x60 / 4);
                fill(c, r, POS_STATIC_ARR, 4);
                fill(c, r, BASE_VOL_ARR, 4);
                fill(c, r, VOL_CONTROL_ARR, 4);
                fill(c, r, PTR_ARR, 4);
                fill(c, r, VIEWPORT_ARR, 4);
                fill(c, r, VANISH_ARR, 4);
                fill(c, r, RADIUS_ARR, 4);
                fill(c, r, DELAY_ARR, 0x40 / 4);
                fill(c, r, EXTERNAL_ARR, 4);
                fill(c, r, MAP_ARR, 4);
                fill(c, r, CLOSE_ARR, 4);
                fill(c, r, PAN_ARR, 4);
                fill(c, r, SIDE_ARR, 4);
                fill(c, r, ENTRY_BUF, 0x18 / 4);
                put32(c, MUSIC, STREAM);
                put32(c, STREAM, BM);
                let mon = BM.wrapping_add(BANK_MONITOR_OFFSET);
                put32(c, mon.wrapping_add(OPT_INST), inst0);
                put32(c, mon.wrapping_add(OPT_CURRENT), CURRENT_ARR);
                put32(c, mon.wrapping_add(OPT_POS_STATIC), POS_STATIC_ARR);
                put32(c, mon.wrapping_add(OPT_BASE_VOL), BASE_VOL_ARR);
                put32(c, mon.wrapping_add(OPT_VOL_CONTROL), VOL_CONTROL_ARR);
                put32(c, mon.wrapping_add(OPT_PTR), PTR_ARR);
                put32(c, mon.wrapping_add(OPT_VIEWPORT), VIEWPORT_ARR);
                put32(c, mon.wrapping_add(OPT_VANISH), VANISH_ARR);
                put32(c, mon.wrapping_add(OPT_RADIUS), RADIUS_ARR);
                put32(c, mon.wrapping_add(OPT_DELAY), DELAY_ARR);
                put32(c, mon.wrapping_add(OPT_EXTERNAL_VOL), EXTERNAL_ARR);
                put32(c, mon.wrapping_add(OPT_MAP_TO_MAX_VOL), MAP_ARR);
                put32(c, mon.wrapping_add(OPT_CLOSE_ON_END), CLOSE_ARR);
                put32(c, mon.wrapping_add(OPT_TWO_PLAYER_PAN), PAN_ARR);
                put32(c, mon.wrapping_add(OPT_TWO_PLAYER_SIDE), SIDE_ARR);
                put32(c, GAME_GP + GP_MUSIC_SYS, MUSIC);

                put32(c, ALT_MUSIC, ALT_STREAM);
                put32(c, ALT_STREAM, ALT_BM);
                let alt_mon = ALT_BM.wrapping_add(BANK_MONITOR_OFFSET);
                put32(c, alt_mon.wrapping_add(OPT_INST), (inst0 + 1) % 3);

                put32(
                    c,
                    CFG_MUTATE,
                    if seed % 2 == 1 { MUT_STREAM_CREATE } else { 0 },
                );
                put32(c, CFG_MUT_ADDR, GAME_GP + GP_MUSIC_SYS);
                put32(c, CFG_MUT_VAL, ALT_MUSIC);
                put32(c, CFG_ANS0, 0xffff_ff00u32.wrapping_add(seed));

                c.g[A0][0] = sx(ENTRY_BUF);
                c.g[A1][0] = sx(seed.wrapping_mul(37) & 0xffff);
                c.g[A2][0] = sx(seed.wrapping_mul(13) & 0xff);
                c.g[A3][0] = sx(FIX + 0x2_0000);
                c.g[T0][0] = sx(0x1000 + seed * 16);
            },
        );
    }

    // --- MusicPlayer_StopStream. ----------------------------------------------------------------

    // One branch: the wrapper stops stream 2 of *gMusicSys.
    #[test]
    fn music_player_stop_stream_boundary() {
        run_calls_vb(
            a_music_player_stop_stream,
            40,
            &[MUSIC, STREAM],
            &|c, _r, seed| {
                c.pc = 0x002b_1a70;
                put32(c, MUSIC, STREAM);
                put32(c, STREAM, BM);
                put32(c, GAME_GP + GP_MUSIC_SYS, MUSIC);
                c.g[A0][0] = sx(seed);
            },
        );
    }

    // --- SongInstance_PathCmdB. -----------------------------------------------------------------

    wrapped!(new_path_cmd_b, a_song_instance_path_cmd_b);

    // One branch: the constant PATH id 0x11000001 is in a0 and the caller's a1 is forwarded; a0
    // in the fixture is deliberately different.
    #[test]
    fn song_instance_path_cmd_b_boundary() {
        run_calls(new_path_cmd_b, 80, &|c, r, seed| {
            c.pc = 0x002b_2140;
            let value = match seed % 5 {
                0 => 0,
                1 => 0x1234_5678,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            c.g[A0][0] = sx(0xdead_0000u32 ^ seed);
            c.g[A1][0] = sx(value);
            put32(c, CFG_ANS0, r.next_u32());
        });
    }

    // --- SongInstance_PickRandomPhraseOffset. ---------------------------------------------------

    // Branches: Audio_Rand result and phrasesPerBank-1 (including 0 -> divu by zero) and
    // phraseAlign variants; Audio_Rand mutates the song's configuration pointer to the alternate
    // config on some seeds, so the typed side must reload it after the call.
    wrapped!(new_pick_phrase, a_song_instance_pick_random_phrase_offset);

    #[test]
    fn song_instance_pick_random_phrase_offset_boundary() {
        run_calls(new_pick_phrase, 100, &|c, r, seed| {
            c.pc = 0x002b_2500;
            put32(c, GAME_GP + GP_SOUND_RAND, r.next_u32() | 1);
            fill(c, r, CONFIG, 0x80 / 4);
            fill(c, r, CONFIG2, 0x80 / 4);
            fill(c, r, SELF, 1);
            put32(c, SELF, CONFIG);
            let rnd1 = r.next_u32();
            put32(
                c,
                CONFIG + CFG_PHRASES_PER_BANK,
                pick(r, &[0, 1, 2, 3, 7, 16, 0x8000_0000, 0xffff_ffff, rnd1]),
            );
            let rnd2 = r.next_u32();
            put32(
                c,
                CONFIG + CFG_PHRASE_ALIGN,
                pick(r, &[0, 1, 16, 0x8000_0000, 0xffff_ffff, rnd2]),
            );
            put32(c, CONFIG2 + CFG_PHRASES_PER_BANK, 3 + seed % 5);
            put32(c, CONFIG2 + CFG_PHRASE_ALIGN, 16);
            let rnd3 = r.next_u32();
            put32(
                c,
                CFG_ANS0,
                pick(r, &[0, 1, 2, 0x8000_0000, 0xffff_ffff, rnd3]),
            );
            put32(
                c,
                CFG_MUTATE,
                if seed % 3 == 0 { MUT_AUDIO_RAND } else { 0 },
            );
            put32(c, CFG_MUT_ADDR, SELF);
            put32(c, CFG_MUT_VAL, CONFIG2);
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- SongInstance_GetStreamStatus. ----------------------------------------------------------

    // Branches: first GetStreamHandle negative (full 64-bit check) -> -1; first non-negative
    // (including a non-canonical positive 0x00000000_ffffffff) -> second handle lookup; the
    // second handle negative/non-negative is passed whole to SNDSTRM_GetStatus with the out
    // pointer. The fake answers each call from CFG_IDX and the two scripted 64-bit pairs.
    wrapped!(new_stream_status, a_song_instance_get_stream_status);

    #[test]
    fn song_instance_get_stream_status_boundary() {
        run_calls(new_stream_status, 120, &|c, r, seed| {
            c.pc = 0x002b_2578;
            let (l0, h0) = if seed % 4 == 0 {
                (0xffff_ffff, 0xffff_ffff)
            } else if seed % 4 == 1 {
                (0xffff_ffff, 0)
            } else {
                (r.next_u32() & 0x7fff_ffff, 0)
            };
            let (l1, h1) = if seed % 3 == 0 {
                (0xffff_ffff, 0xffff_ffff)
            } else if seed % 3 == 1 {
                (0x8000_0000, 0xffff_ffff)
            } else {
                (r.next_u32(), 0)
            };
            put32(c, CFG_ANS0, l0);
            put32(c, CFG_ANS1, h0);
            put32(c, CFG_ANS2, l1);
            put32(c, CFG_ANS3, h1);
            put32(c, CFG_ANS4, r.next_u32());
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(FIX + 0x2_0000);
        });
    }

    // --- SongInstance_GetPhraseMs. --------------------------------------------------------------

    // Branches: the beat length from GetBeatMs times the two conversion fields; GetBeatMs
    // mutates the song's configuration pointer to the alternate config on some seeds, so the
    // typed side must read the pointer after the call. Edge float bits exercise FpuF32 mul.
    wrapped!(new_phrase_ms, a_song_instance_get_phrase_ms, f0);

    #[test]
    fn song_instance_get_phrase_ms_boundary() {
        run_calls(new_phrase_ms, 100, &|c, r, seed| {
            c.pc = 0x002b_26b8;
            fill(c, r, CONFIG, 0x80 / 4);
            fill(c, r, CONFIG2, 0x80 / 4);
            fill(c, r, SELF, 1);
            put32(c, SELF, CONFIG);
            let rnd1 = r.next_u32();
            put32(
                c,
                CONFIG + CFG_BEATS_PER_MEASURE,
                pick(r, &[0, 1, 2, 4, 0x8000_0000, 0xffff_ffff, rnd1]),
            );
            let rnd2 = r.next_u32();
            put32(
                c,
                CONFIG + CFG_MEASURES_PER_BAR,
                pick(r, &[0, 1, 2, 3, 0x8000_0000, 0xffff_ffff, rnd2]),
            );
            put32(c, CONFIG2 + CFG_BEATS_PER_MEASURE, 4);
            put32(c, CONFIG2 + CFG_MEASURES_PER_BAR, 2);
            put32(c, CFG_FLOAT0, r.edge_f32());
            put32(c, CFG_MUTATE, if seed % 2 == 0 { MUT_BEAT_MS } else { 0 });
            put32(c, CFG_MUT_ADDR, SELF);
            put32(c, CFG_MUT_VAL, CONFIG2);
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- SongInstance_GetTimeRemaining_Wrapper. -------------------------------------------------

    // One branch: forwards a0 to GetTimeRemaining and leaves its f0 answer.
    wrapped!(
        new_remaining_wrapper,
        a_song_instance_get_time_remaining_wrapper,
        f0
    );

    #[test]
    fn song_instance_get_time_remaining_wrapper_boundary() {
        run_calls(new_remaining_wrapper, 60, &|c, r, _| {
            c.pc = 0x002b_26f8;
            put32(c, CFG_FLOAT0, r.edge_f32());
            put32(c, CFG_ANS0, r.next_u32());
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- SongInstance_GetBeatIndex. -------------------------------------------------------------

    // Branches: GetPositionMs/GetBeatMs float results (including zero/denormal divisors) are
    // divided with PS2 div.s and truncated with cvt.w.s into v0.
    wrapped!(new_beat_index, a_song_instance_get_beat_index);

    #[test]
    fn song_instance_get_beat_index_boundary() {
        run_calls(new_beat_index, 100, &|c, r, _| {
            c.pc = 0x002b_2778;
            let rnd_a = r.edge_f32();
            let rnd_b = r.f32(1000.0);
            put32(
                c,
                CFG_FLOAT0,
                pick(
                    r,
                    &[
                        0,
                        0x8000_0000,
                        0x3f80_0000,
                        0xbf80_0000,
                        0x4a00_0000,
                        0xffff_ffff,
                        rnd_a,
                        rnd_b,
                    ],
                ),
            );
            let rnd_c = r.edge_f32();
            let rnd_d = r.f32(1000.0);
            put32(
                c,
                CFG_FLOAT1,
                pick(
                    r,
                    &[
                        0,
                        0x8000_0000,
                        0x0080_0000,
                        0x3f80_0000,
                        0x4040_0000,
                        0xffff_ffff,
                        rnd_c,
                        rnd_d,
                    ],
                ),
            );
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- SongInstance_IsLoopBankBusy. -----------------------------------------------------------

    // Branches: loops active (+0x4c nonzero -> 1, no locks); inactive with bank status != 1
    // (lock, skip query, unlock -> 0); status == 1 with SND_BankIsInUse full-64-bit 0/1/other
    // answers; SND_Lock mutates the song bank index on some seeds so the saved slot must be
    // captured before the lock.
    wrapped!(new_loop_busy, a_song_instance_is_loop_bank_busy);

    #[test]
    fn song_instance_is_loop_bank_busy_boundary() {
        run_calls(new_loop_busy, 200, &|c, r, seed| {
            c.pc = 0x002b_27c0;
            fill(c, r, SELF, 0x80 / 4);
            fill(c, r, BM, 0x40 / 4);
            fill(c, r, TABLE, 0x300 / 4);
            let slot = 1 + (seed % 3);
            put32(c, SELF.wrapping_add(SONG_BANK_INDEX), slot);
            put32(c, BM.wrapping_add(BANK_TABLE), TABLE);
            if seed % 4 == 0 {
                put32(c, SELF.wrapping_add(SONG_OVERLAY_ARMED), r.next_u32() | 1);
            } else {
                put32(c, SELF.wrapping_add(SONG_OVERLAY_ARMED), 0);
                let status = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    _ => 1,
                };
                put32(
                    c,
                    TABLE.wrapping_add(slot.wrapping_mul(BANK_INSTANCE_SIZE)),
                    status,
                );
                let alt_slot: u32 = if slot == 1 { 2 } else { 1 };
                put32(
                    c,
                    TABLE.wrapping_add(alt_slot.wrapping_mul(BANK_INSTANCE_SIZE)),
                    if status == 1 { 0 } else { 1 },
                );
                let in_use_low = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                let in_use_high = if seed % 6 == 0 {
                    0x1234_5678
                } else if in_use_low == 0xffff_ffff {
                    0xffff_ffff
                } else {
                    0
                };
                put32(c, CFG_ANS0, in_use_low);
                put32(c, CFG_ANS1, in_use_high);
                put32(c, CFG_ANS2, r.next_u32() | 1);
                put32(c, CFG_MUTATE, if seed % 3 == 0 { MUT_SND_LOCK } else { 0 });
                put32(c, CFG_MUT_ADDR, SELF.wrapping_add(SONG_BANK_INDEX));
                put32(c, CFG_MUT_VAL, alt_slot);
            }
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(BM);
        });
    }

    // --- MusicPlayer_dtor. ----------------------------------------------------------------------

    // Branches: flags 0 (not-in-charge stack vtable copies), 1 (delete), 2 (virtual base dtors),
    // 3 (both), 0x100 and -1; zero..three song configs with null and live vtable entries
    // (positive/negative deltas); MPF file and song instance present/absent; EA_MemFree mutating
    // self+0x408 on some seeds; gMusicSys clearing.
    #[test]
    fn music_player_dtor_boundary() {
        run_calls_vb(
            a_music_player_dtor,
            180,
            &[SELF, STREAM, BM + BANK_MONITOR_OFFSET],
            &|c, r, seed| {
                c.pc = 0x002b_3398;
                elf_image(c);
                fill(c, r, SELF, 0x5460 / 4);
                put32(c, SELF, STREAM);
                put32(c, STREAM, BM);
                put32(c, BM.wrapping_add(BANK_MONITOR_OFFSET), SOUND);
                put32(c, GAME_GP + GP_MUSIC_SYS, SELF);

                let count = seed % 4;
                put32(c, SELF.wrapping_add(MUSIC_NUM_SONGS), count);
                for i in 0..count {
                    let cfg = CONFIGS.wrapping_add(i * 0x200);
                    if (seed + i) % 3 == 0 {
                        put32(c, SELF.wrapping_add(MUSIC_SONG_CONFIG + 4 * i), 0);
                    } else {
                        put32(c, SELF.wrapping_add(MUSIC_SONG_CONFIG + 4 * i), cfg);
                        let vt = VTAB2.wrapping_add((i % 2) * 0x20);
                        put32(c, cfg.wrapping_add(SONG_CONFIG_VTABLE), vt);
                    }
                }
                let deltas: [u16; 4] = [0, 0x10, 0xfff0, 0x8000];
                put16(
                    c,
                    VTAB2.wrapping_add(VSLOT_DELTA),
                    deltas[(seed / 2) as usize % 4],
                );
                put32(c, VTAB2.wrapping_add(VSLOT_FN), SONG_INSTANCE_PATH_CMD_B);
                put16(
                    c,
                    VTAB2.wrapping_add(0x20 + VSLOT_DELTA),
                    deltas[(seed / 3) as usize % 4],
                );
                put32(
                    c,
                    VTAB2.wrapping_add(0x20 + VSLOT_FN),
                    SONG_INSTANCE_PATH_CMD_B,
                );

                let has_mpf = seed % 2 == 0;
                put32(
                    c,
                    SELF.wrapping_add(MUSIC_MPF_FILE),
                    if has_mpf { FIX + 0x2_0000 } else { 0 },
                );
                let has_song = (seed / 2) % 2 == 0;
                put32(
                    c,
                    SELF.wrapping_add(MUSIC_SONG_INSTANCE),
                    if has_song { SONG } else { 0 },
                );
                let mutate = has_mpf && seed % 5 == 1;
                put32(c, CFG_MUTATE, if mutate { MUT_EA_FREE } else { 0 });
                put32(c, CFG_MUT_ADDR, SELF.wrapping_add(MUSIC_SONG_INSTANCE));
                put32(c, CFG_MUT_VAL, ALT_SONG);

                let flags: u64 = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x100,
                    _ => 0xffff_ffff_ffff_ffff,
                };
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = flags;
            },
        );
    }

    // --- MusicPlayer_PathCmdB. ------------------------------------------------------------------

    // Branches: not playing, playing with no song, playing with a song (forwards the caller's a1
    // position to SongInstance_PathCmdB).
    #[test]
    fn music_player_path_cmd_b_boundary() {
        run_calls(a_music_player_path_cmd_b, 180, &|c, r, seed| {
            c.pc = 0x002b_3c60;
            fill(c, r, SELF, 0x420 / 4);
            fill(c, r, SONG, 0x100 / 4);
            put32(
                c,
                SELF.wrapping_add(MUSIC_SONG_PLAYING),
                if seed % 3 == 0 { 0 } else { 1 },
            );
            put32(
                c,
                SELF.wrapping_add(MUSIC_SONG_INSTANCE),
                if seed % 3 == 1 { 0 } else { SONG },
            );
            put32(c, CFG_ANS0, r.next_u32());
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(if seed % 4 == 0 { 0 } else { r.next_u32() });
        });
    }

    // --- MusicPlayer_ApplySongVolume. -----------------------------------------------------------

    // Branches: not playing, playing with no song, playing with a song (forwards the caller's a1
    // volume to SongInstance_SetVolume).
    #[test]
    fn music_player_apply_song_volume_boundary() {
        run_calls(a_music_player_apply_song_volume, 180, &|c, r, seed| {
            c.pc = 0x002b_3cd8;
            fill(c, r, SELF, 0x420 / 4);
            fill(c, r, SONG, 0x100 / 4);
            put32(
                c,
                SELF.wrapping_add(MUSIC_SONG_PLAYING),
                if seed % 3 == 0 { 0 } else { 1 },
            );
            put32(
                c,
                SELF.wrapping_add(MUSIC_SONG_INSTANCE),
                if seed % 3 == 1 { 0 } else { SONG },
            );
            put32(c, CFG_ANS0, r.next_u32());
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(if seed % 4 == 0 { 0 } else { r.next_u32() });
        });
    }

    // --- MusicPlayer_FadeSongVolume. ------------------------------------------------------------

    // Branches: no song (nothing); target equal to the current signed byte (nothing); target
    // different (writes target/volume/step and arms AddTimer with delay 40, the fade payload
    // from the ELF image and the caller's f12 duration). Current/target cover negative, zero,
    // positive and non-multiple-of-25 differences.
    #[test]
    fn music_player_fade_song_volume_boundary() {
        run_calls_vb(
            a_music_player_fade_song_volume,
            160,
            &[SELF, STREAM],
            &|c, r, seed| {
                c.pc = 0x002b_3d80;
                elf_image(c);
                fill(c, r, SELF, 0x420 / 4);
                fill(c, r, SONG, 0x100 / 4);
                put32(c, SELF, STREAM);
                put32(c, STREAM, BM);
                let rnd_cur = r.next_u32() & 0xff;
                let cur = (pick(
                    r,
                    &[
                        0xffff_ff80,
                        0xffff_ffe7,
                        0xffff_ffff,
                        0,
                        1,
                        25,
                        100,
                        127,
                        rnd_cur,
                    ],
                ) as u8 as i8) as i32;
                c.bus.write8(SONG.wrapping_add(SONG_VOLUME_BYTE), cur as u8);
                let mode = seed % 5;
                if mode == 0 {
                    put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), 0);
                } else {
                    put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), SONG);
                    let diff: i32 = pick(
                        r,
                        &[
                            0xffff_ff9c,
                            0xffff_ffce,
                            0xffff_ffe7,
                            0xffff_fff6,
                            0,
                            10,
                            25,
                            50,
                            100,
                        ],
                    ) as i32;
                    let target = if mode == 1 {
                        cur
                    } else {
                        (cur + diff).clamp(-128, 127)
                    };
                    let low = (target as i8) as u8;
                    let a1_word = (r.next_u32() & 0xffff_ff00) | low as u32;
                    c.g[A1][0] = sx(a1_word);
                    let rnd_dur = r.edge_f32();
                    c.f[12] = pick(
                        r,
                        &[
                            0,
                            0x3f80_0000,
                            0xbf80_0000,
                            0x4040_0000,
                            0x0080_0000,
                            rnd_dur,
                        ],
                    );
                }
                c.g[A0][0] = sx(SELF);
            },
        );
    }

    // --- MusicPlayer_SkipSongs. -----------------------------------------------------------------

    // Branches: n <= 0 (one SelectNextSong call), n = 1..3 (n+1 calls with the loop's
    // decrement-before-call order); the current-song word is reset to -1 first.
    #[test]
    fn music_player_skip_songs_boundary() {
        run_calls(a_music_player_skip_songs, 120, &|c, r, seed| {
            c.pc = 0x002b_4180;
            fill(c, r, SELF, 0x420 / 4);
            put32(c, SELF.wrapping_add(MUSIC_CURRENT_SONG_NUM), r.next_u32());
            let n: i64 = match seed % 6 {
                0 => 0,
                1 => -1,
                2 => -7,
                3 => 1,
                4 => 2,
                _ => 3,
            };
            put32(c, CFG_ANS0, 0);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = n as u64;
        });
    }

    // --- MusicPlayer_StartLoops. ----------------------------------------------------------------

    // Branches: no song (nothing); song with the overlay already armed (nothing); song with the
    // flag clear (sets it to 1 and adds the loop-start timer with delay 0 and the payload from
    // the ELF image).
    #[test]
    fn music_player_start_loops_boundary() {
        run_calls_vb(
            a_music_player_start_loops,
            160,
            &[SELF, STREAM],
            &|c, r, seed| {
                c.pc = 0x002b_4470;
                elf_image(c);
                fill(c, r, SELF, 0x420 / 4);
                fill(c, r, SONG, 0x100 / 4);
                put32(c, SELF, STREAM);
                put32(c, STREAM, BM);
                if seed % 4 == 0 {
                    put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), 0);
                } else {
                    put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), SONG);
                    put32(
                        c,
                        SONG.wrapping_add(SONG_OVERLAY_ARMED),
                        if (seed / 4) % 2 == 0 {
                            0
                        } else {
                            r.next_u32() | 1
                        },
                    );
                }
                c.g[A0][0] = sx(SELF);
            },
        );
    }

    // --- MusicPlayer_StopLoops. -----------------------------------------------------------------

    // Branches: no song (nothing); song present: destroy the loop-start callback, destroy the
    // loop-stop callback (64-bit payloads from the ELF image) and clear the overlay flag.
    #[test]
    fn music_player_stop_loops_boundary() {
        run_calls_vb(
            a_music_player_stop_loops,
            120,
            &[SELF, STREAM],
            &|c, r, seed| {
                c.pc = 0x002b_44d8;
                elf_image(c);
                fill(c, r, SELF, 0x420 / 4);
                fill(c, r, SONG, 0x100 / 4);
                put32(c, SELF, STREAM);
                put32(c, STREAM, BM);
                put32(
                    c,
                    SELF.wrapping_add(MUSIC_SONG_INSTANCE),
                    if seed % 3 == 0 { 0 } else { SONG },
                );
                c.g[A0][0] = sx(SELF);
            },
        );
    }

    // --- MusicPlayer_TimerForwardSlot1. ---------------------------------------------------------

    // One branch: the loop object at self+0x5440 supplies the signed halfword delta and the
    // vtable function pointer; a0 becomes self+delta and the caller's a1 cue is forwarded.
    #[test]
    fn music_player_timer_forward_slot1_boundary() {
        run_calls(a_music_player_timer_forward_slot1, 120, &|c, r, seed| {
            c.pc = 0x002b_4540;
            fill(c, r, OBJ_ADDRESS, 0x20 / 4);
            put32(c, SELF.wrapping_add(MUSIC_LOOP_OBJ), OBJ_ADDRESS);
            let delta: i16 = match seed % 5 {
                0 => 0,
                1 => 0x10,
                2 => -0x10,
                3 => i16::MAX,
                _ => i16::MIN,
            };
            put16(c, OBJ_ADDRESS + VSLOT_DELTA, delta as u16);
            put32(c, OBJ_ADDRESS + VSLOT_FN, VMETH_TIMER_TARGET);
            put32(c, CFG_ANS0, r.next_u32());
            c.g[A0][0] = sx(SELF);
            let rnd_cue = r.next_u32() | 1;
            c.g[A1][0] = sx(pick(r, &[0, 1, 0xffff_ffff, rnd_cue]));
        });
    }

    // --- MusicPlayer_ScheduleLoop. --------------------------------------------------------------

    // Branches: no song (nothing); song present: beat length and time-to-next-beat float
    // conversions, current beat +1, random phrase offset (full 64-bit answer captured into t0),
    // and AddTimer with the song's beat data. PickRandomPhraseOffset mutates either *self or
    // self+0x408 on some seeds so the typed side must reload both after the callee.
    #[test]
    fn music_player_schedule_loop_boundary() {
        run_calls_vb(
            a_music_player_schedule_loop,
            160,
            &[SELF, STREAM, ALT_STREAM],
            &|c, r, seed| {
                c.pc = 0x002b_4568;
                elf_image(c);
                fill(c, r, SELF, 0x420 / 4);
                fill(c, r, SONG, 0x100 / 4);
                fill(c, r, ALT_SONG, 0x100 / 4);
                put32(c, SELF, STREAM);
                put32(c, STREAM, BM);
                put32(c, ALT_STREAM, ALT_BM);
                put32(
                    c,
                    SELF.wrapping_add(MUSIC_SONG_INSTANCE),
                    if seed % 4 == 0 { 0 } else { SONG },
                );
                put32(c, CFG_MUT_ADDR, SELF.wrapping_add(MUSIC_SONG_INSTANCE));
                put32(c, CFG_MUT_VAL, ALT_SONG);
                if seed % 4 != 0 && seed % 3 == 1 {
                    put32(c, CFG_MUTATE, MUT_PICK_PHRASE);
                    if (seed / 3) % 2 == 0 {
                        put32(c, CFG_MUT_ADDR, SELF);
                        put32(c, CFG_MUT_VAL, ALT_STREAM);
                    }
                } else {
                    put32(c, CFG_MUTATE, 0);
                }
                let rnd_f0 = r.edge_f32();
                put32(
                    c,
                    CFG_FLOAT0,
                    pick(
                        r,
                        &[
                            0,
                            1,
                            0x3f80_0000,
                            0x4a00_0000,
                            0xbf80_0000,
                            0x7f7f_ffff,
                            rnd_f0,
                        ],
                    ),
                );
                let rnd_f1 = r.edge_f32();
                let rnd_f1b = r.f32(1000.0);
                put32(
                    c,
                    CFG_FLOAT1,
                    pick(
                        r,
                        &[0, 1, 0x3f80_0000, 0x4040_0000, 0xc049_0fdb, rnd_f1, rnd_f1b],
                    ),
                );
                let rnd_idx = r.next_u32();
                put32(
                    c,
                    CFG_ANS0,
                    pick(r, &[0, 1, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000, rnd_idx]),
                );
                put32(c, CFG_ANS1, if seed % 5 == 0 { 0x1234_5678 } else { 0 });
                put32(c, CFG_ANS4, r.next_u32());
                put32(c, CFG_ANS5, if seed % 6 == 0 { 0xfeed_beef } else { 0 });
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(SONG);
            },
        );
    }

    // --- MusicPlayer_AttachLoopBank. ------------------------------------------------------------

    // Branches: no song (0); song state != 1 (0 or state==2 -> 1); state 1 with bank status != 1
    // (0); state 1 with bank status 1 (PATH_requestPart(0x11000002, 0, handle), moves the song
    // to state 2, returns 1). PATH_requestPart mutates self+0x408 on some seeds so the state
    // write must target the reloaded song.
    wrapped!(new_attach_loop, a_music_player_attach_loop_bank);

    #[test]
    fn music_player_attach_loop_bank_boundary() {
        run_calls_vb(new_attach_loop, 180, &[SELF, STREAM], &|c, r, seed| {
            c.pc = 0x002b_4620;
            fill(c, r, SELF, 0x420 / 4);
            fill(c, r, SONG, 0x100 / 4);
            fill(c, r, ALT_SONG, 0x100 / 4);
            fill(c, r, TABLE, 0x300 / 4);
            put32(c, SELF, STREAM);
            put32(c, STREAM, BM);
            put32(c, BM.wrapping_add(BANK_TABLE), TABLE);
            put32(c, ALT_SONG.wrapping_add(SONG_LOOP_STATE), 0x55);
            put32(c, CFG_ANS0, 0);
            if seed % 6 == 0 {
                put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), 0);
            } else if seed % 3 == 0 {
                let state = pick(r, &[0, 2, 3, 0x8000_0000, 0xffff_ffff]);
                put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), SONG);
                put32(c, SONG.wrapping_add(SONG_LOOP_STATE), state);
                put32(c, SONG.wrapping_add(SONG_OVERLAY_ARMED), 0x77);
            } else {
                put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), SONG);
                put32(c, SONG.wrapping_add(SONG_LOOP_STATE), 1);
                put32(c, SONG.wrapping_add(SONG_OVERLAY_ARMED), 0);
                let idx = (seed % 5) + 1;
                put32(c, SONG.wrapping_add(SONG_BANK_INDEX), idx);
                let status = if (seed / 3) % 2 == 0 {
                    1
                } else {
                    pick(r, &[0, 2, 3, 0x8000_0000, 0xffff_ffff])
                };
                let entry = TABLE.wrapping_add(idx.wrapping_mul(BANK_INSTANCE_SIZE));
                put32(c, entry, status);
                put32(
                    c,
                    entry.wrapping_add(BANK_HANDLE),
                    if seed % 7 == 0 { 0 } else { r.next_u32() | 1 },
                );
                if status == 1 && seed % 5 == 0 {
                    put32(c, CFG_MUTATE, MUT_PATH_REQUEST);
                    put32(c, CFG_MUT_ADDR, SELF.wrapping_add(MUSIC_SONG_INSTANCE));
                    put32(c, CFG_MUT_VAL, ALT_SONG);
                } else {
                    put32(c, CFG_MUTATE, 0);
                }
            }
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- MusicPlayer_LoopTimerCallback. ---------------------------------------------------------

    // Branches: bank status 1 (schedule the next loop, return 1), status 2 (loading, return 0),
    // and every other status (0, -1, 3, 0x7fffffff, 0x80000000 -> 1).
    wrapped!(new_loop_timer, a_music_player_loop_timer_callback);

    #[test]
    fn music_player_loop_timer_callback_boundary() {
        run_calls_vb(new_loop_timer, 160, &[SELF, STREAM], &|c, r, seed| {
            c.pc = 0x002b_4740;
            fill(c, r, SELF, 0x420 / 4);
            fill(c, r, SONG, 0x100 / 4);
            fill(c, r, TABLE, 0x300 / 4);
            put32(c, SELF, STREAM);
            put32(c, STREAM, BM);
            put32(c, BM.wrapping_add(BANK_TABLE), TABLE);
            put32(c, SELF.wrapping_add(MUSIC_SONG_INSTANCE), SONG);
            let idx = seed % 4;
            put32(c, SONG.wrapping_add(SONG_BANK_INDEX), idx);
            let status = if seed % 2 == 0 {
                1
            } else {
                pick(r, &[0, 2, 3, 0x8000_0000, 0x7fff_ffff, 0xffff_ffff])
            };
            put32(
                c,
                TABLE.wrapping_add(idx.wrapping_mul(BANK_INSTANCE_SIZE)),
                status,
            );
            put32(c, CFG_ANS0, r.next_u32());
            c.g[A0][0] = sx(SELF);
        });
    }

    // --- SongInstance_GetPathStatusField and SongInstance_GetTimeRemaining. --------------------

    fn path_status_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, _: u32) {
        if !path_fakes::status(c, r, s) {
            // The game returns this word, which nobody wrote.
            path_fakes::stale_word(c, 0x40 - 0x24, 0);
        }
    }

    #[test]
    fn song_instance_get_path_status_field_boundary() {
        const SELECT: u32 = path_fakes::SELECT_MAP;
        const TRACK: u32 = path_fakes::FIND_TRACK;
        const MAP: u32 = path_fakes::FIND_MAP;
        driver_fakes::check(Row {
            entry: 0x002b_2550,
            table: TYPED,
            seeds: 2400,
            unwind_seeds: 90,
            fixture: path_status_fixture,
            exits: &[
                (&[], Some(0)),
                (&[SELECT], Some(0)),
                (&[SELECT, TRACK], Some(u64::MAX)),
                (&[SELECT, TRACK, MAP], Some(u64::MAX)),
                (&[SELECT, TRACK, MAP], Some(3)),
                (&[SELECT, TRACK, MAP, path_fakes::REFRESH], None),
                (&[SELECT, TRACK, MAP, path_fakes::DEBUG_PRINTF], None),
            ],
            kept: &[],
            watch: &[path_fakes::GLOBALS],
        });
    }

    /// The game's handle query and the driver's status query, whose arguments are compared too.
    #[test]
    fn song_instance_get_stream_status_calls() {
        const HANDLE: u32 = SONG_INSTANCE_GET_STREAM_HANDLE;
        const OUT: u32 = driver_fakes::BASE + 0xf000;
        fn fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
            path_fakes::song(c, r, s, seed);
            c.g[A1][0] = driver_fakes::pointer(r, OUT);
        }
        driver_fakes::check(Row {
            entry: 0x002b_2578,
            table: TYPED,
            seeds: 300,
            unwind_seeds: 30,
            fixture,
            exits: &[(&[HANDLE], Some(u64::MAX)), (&[HANDLE, HANDLE], None)],
            kept: &[SNDSTRM_GET_STATUS],
            watch: &[],
        });
    }

    fn time_remaining_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        path_fakes::song(c, r, s, seed);
        // Without a stream the game asks with the word it left here.
        path_fakes::stale_word(c, 0x60 - 4, u32::MAX);
    }

    #[test]
    fn song_instance_get_time_remaining_boundary() {
        const HANDLE: u32 = SONG_INSTANCE_GET_STREAM_HANDLE;
        const PHRASE: u32 = SONG_INSTANCE_GET_PHRASE_MS;
        driver_fakes::check(Row {
            entry: 0x002b_2640,
            table: TYPED,
            seeds: 1200,
            unwind_seeds: 60,
            fixture: time_remaining_fixture,
            exits: &[
                (&[HANDLE, PHRASE], None),
                (&[HANDLE, HANDLE], None),
                (&[HANDLE, HANDLE, PHRASE], None),
            ],
            kept: &[],
            watch: &[],
        });
    }
}
