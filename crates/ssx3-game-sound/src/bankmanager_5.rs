//! `bankmanager_5` (sound system, bank manager/monitor, audio and stream states).
//!
//! Native rewrites of the sound bank manager's bank link/unlink/destructor, the
//! `SSXAudioSystem` countdown/music-state leaves and the music event/song-switch callbacks
//! (cluster n20, list `list-n20-sound-bankmanager-5`).
//!
//! The sound system, the bank manager/monitor, the song instances, the monitors and the
//! `cController`/`cSSXAudio`/`cMusicSys` subobjects stay in guest RAM at their retail addresses
//! and layouts because other areas are still register-level; the fields are accessed through
//! named offsets (the C++ names from `sound/bankmanager.h`, `sound/bankmonitor.h`,
//! `sound/ssxaudio.h`, `sound/musicsys.h` and `sound/songinstance.h`). Every guest callee stays a
//! call by address (`gcall` / `gcall_words` / `call_ptr`) so the call logs match the old bodies,
//! including the calls of this file to itself.
//!
//! Floats: the loop-beat volume scale and clamp in `PlayLoopBeat` use `FpuF32` (`cvt.s.w`,
//! `mul.s`, `c.lt`/`c.le.s`, `cvt.w.s`) so the PS2 truncation and compare order are exact. The
//! `FadeOut` argument is the raw `2.0f` bit pattern written into `f12` at the same point the old
//! body does (`mtc1`), and left there for the following call logs.
//!
//! The not-in-charge construction vtable fix-up of the bank manager destructor writes a pointer
//! into the object's `cSoundSys` vptr field while the object lives, so its 0x80-byte stack frame
//! is lent whole: the stack copy of the vtable is written to the same offsets and the pointer
//! stored in the object is the lent block's address.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frames and register saves of the
//! other functions, event delivery inside loops, the scratch registers and void `v0` leftovers,
//! and stale caller-saved argument registers a callee ignores.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SsxAudio, read_audio, read_audio_base, with_audio, with_audio_base,
};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. -------------------------------------------------

const SSX_AUDIO_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const SSX_AUDIO_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const SSX_AUDIO_FIND_RIDER: u32 = 0x0028_5d98;

const MUSIC_PLAYER_GET_SED_VALUE: u32 = 0x002b_4908;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const SONG_INSTANCE_GET_PATH_STATUS: u32 = 0x002b_2550;

// --- Guest data: cBankManager / cBankMonitor (cSndPlayOpts). ---------------------------------

/// `gp + 0x524`: the global sound manager, cleared by the destructor.
const SOUND_MAN_GLOBAL: u32 = 0x524;
/// `gp - 0x848`: SSXApp pointer.
const SSX_APP_GP_OFF: u32 = 0x848;
/// `SSXApp::GameModeMan` at SSXApp + 0xc0.
const SSX_APP_GAME_MODE_MAN: u32 = 0xc0;

/// `cBankManager` fields.
const BM_ASYNC_VPTR: u32 = 0x01d4;
const BM_MON: u32 = 0x01d8;
const BM_SOUND_SYS_PTR: u32 = 0x01d8;
const BM_MONITOR_VPTR: u32 = 0x0ab0;
/// `cBankInstance::mBankStatus`/stride; the bank array element size and new[] cookie.
const BANK_STRIDE: u32 = 0x60;
const BANK_ARRAY_COOKIE: u32 = 0x10;
/// `cBankMonitor` / `cSndPlayOpts` fields, relative to the monitor base (`man + 0x1d8`).
const MON_DEFAULT: u32 = 0x04;
const MON_CALLBACK: u32 = 0x40;

/// `SNDPLAYOPTS` (the play-option record copied from `mDefault`) and `cDelayOpts`.
const PLAY_OPT_SIZE: u32 = 0x18;
const DELAY_OPT_SIZE: u32 = 0x10;

/// `cMonitorInstance` fields.
const CUE_COUNT_RESET: u32 = 0x04;
const CUE_MPTR: u32 = 0x18;
const CUE_DATA1: u32 = 0x1c;
const CUE_DATA2: u32 = 0x20;
const CUE_DATA3: u32 = 0x24;

// --- Guest data: cSSXAudio / cController / cMusicSys. ----------------------------------------

const AUDIO_MUSIC_PART: u32 = 0x0118;
const AUDIO_MUSIC_VPTR: u32 = 0x5558;
const AUDIO_OVERLAY_LEVEL: u32 = 0x60a0;

/// Fields of the music event (`cMonitorInstance`'s `mData1`/`mData2`).
const MT_EVENT_DATA1: u32 = 0x1c;
const MT_EVENT_DATA2: u32 = 0x20;

/// A word of the timer record `event` (`monitor_instance[i]` of the audio system), handed to its
/// callback by address.
fn event_word(c: &mut Cpu, event: u32, offset: u32) -> u32 {
    let at = event.wrapping_add(offset);
    c.peek_at(&[at], |c| rd(c, at))
}

/// `cSongInstance` / `cSongConfiguration` fields.
const SONG_CONFIG: u32 = 0x00;
const SONG_BANK_INDEX: u32 = 0x34;
const CONFIG_BEATS_PER_PHRASE: u32 = 0x70;
const CONFIG_ASYNCH_LEVEL: u32 = 0x8c;

/// `cController` / `cSSXAudio` vtables and globals for `PlayCharTune`.
const CTRL_MUSIC_SLOT2_DELTA: u32 = 0x10;
const CTRL_MUSIC_SLOT2_FUNC: u32 = 0x14;
const CTRL_MUSIC_SLOT4_DELTA: u32 = 0x20;
const CTRL_MUSIC_SLOT4_FUNC: u32 = 0x24;
const STR_CHARTUNE: u32 = 0x0048_2a00;
const SONG_TAG_CHAR_TUNE: u32 = 0x0c9;
const SONG_BANK_CHAR_TUNE: u32 = 0x0c;
const MUSIC_VOLUME_MAX: u32 = 0x7f;
const GAME_MODE_MAN_FINAL_HEAT: u32 = 3;
const GAME_MODE_MAN_TRACKS: u32 = 0x18;
const GAME_MODE_MAN_CHAR_RANK: u32 = 0x0053_6708;
const GAME_MODE_MAN_RANKING: u32 = 0x0053_6730;
const GAME_MODE_MAN_YEP: u32 = 3; // ranking[0] >= 3 refuses the tune

/// Rider fields and the `getAIIndex` virtual table slot used by the music triggers.
const RIDER_CONTROLLER_VPTR: u32 = 0x6c0;
const RIDER_GET_AI_INDEX_DELTA: u32 = 0x38;
const RIDER_GET_AI_INDEX_FUNC: u32 = 0x3c;
const NO_MUSIC_OWNER: u32 = 0xffff_ffff;

/// Monitor callbacks (the 64-bit member-function pointers loaded from `.lit4` at `0x4a3648..`):
/// `{ delta/index words 0xffff0000, function }`: `PostMusicRequest` `0x28e088`,
/// `HandleMusicChangeEvent` `0x28e548`, `RetrySwitchToNextSong` `0x28e068`.
const CALLBACK_POST_MUSIC_REQUEST: u64 = 0x0028_e088_ffff_0000;
const CALLBACK_MUSIC_CHANGE: u64 = 0x0028_e548_ffff_0000;
const CALLBACK_RETRY_NEXT_SONG: u64 = 0x0028_e068_ffff_0000;
const TIMER_POST_MUSIC: u32 = 2000;
const TIMER_MUSIC_CHANGE: u32 = 1500;
const TIMER_RETRY_SONG: u32 = 100;
const SPEECH_ID: u32 = 10;
const MUSIC_EVENT_NEXT_SONG: u32 = 18;
const MUSIC_FADE_2S_BITS: u32 = 0x4000_0000;

/// PS2 float constants used by the loop-beat volume clamp (`0.01f` and `127.0f`).
const F_001: u32 = 0x3c23_d70a;
const F_127: u32 = 0x42fe_0000;

/// `cBankManager_cSoundSys_vtbl` at `0x483ab8` (the not-in-charge destructor copies it).
const SOUND_SYS_VTABLE: u32 = 0x0048_3ab8;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Read the audio system around the bank manager at `man` (the bank manager's `this`; the bank
/// monitor and its play options sit at `man + BM_MON`).
fn bm<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, man, BANK_MANAGER, f)
}

/// Change the audio system around the bank manager at `man`.
fn bm_mut<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut SsxAudio) -> R) -> R {
    with_audio_base(c, man, BANK_MANAGER, f)
}

/// `cSndPlayOpts::mInst` (the current play-option level) of the bank manager at `man`.
fn opts_inst(c: &mut Cpu, man: u32) -> u32 {
    bm(c, man, |a| a.opts_inst) as u32
}

/// `cBankManager::mBank` (the `SndBank` array) of the bank manager at `man`.
fn bank_array(c: &mut Cpu, man: u32) -> u32 {
    bm(c, man, |a| a.bank_manager_bank)
}

/// The 8 bytes at `a` as an unaligned little-endian `ldl`/`ldr` pair reads them.
fn load_u64_at(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// Store the 8 bytes of `v` at `a` as an unaligned little-endian `sdl`/`sdr` pair does.
fn store_u64_at(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

fn copy_table(c: &mut Cpu, src: u32, dst: u32, count: u32) {
    for i in 0..count {
        let v = c.ld(src.wrapping_add(i * 8));
        c.sd(dst.wrapping_add(i * 8), v);
    }
}

/// Call `f` with a fixed set of 32-bit arguments and return its full 64-bit `v0`.
fn gcall_v0(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// Call `f` with up to eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`).
fn gcall_words(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(&a))?.word())
}

/// Finish a void function that made calls.
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Finish a function returning an integer value.
fn done_ret(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Leaves. ----------------------------------------------------------------------------------

/// `SSXAudioSystem_SetCountdownValue(self, value)` (0x0028c8c0): the countdown/cue timer word
/// at `this + 0x6250` (the old name `oc817_ssx_audio_system_set_countdown_value`).
pub fn ssx_audio_system_set_countdown_value(c: &mut Cpu, this: u32, value: u32) {
    with_audio(c, this, |a| a.jump_countdown = value as i32);
}

/// `SSXAudioSystem_ResetMusicState(self)` (0x0028df08): store `-1` (low word) in the music
/// state word at `this + 0x629c`.
pub fn ssx_audio_system_reset_music_state(c: &mut Cpu, this: u32) {
    with_audio(c, this, |a| a.last_music_state = -1);
}

/// `SSXAudioSystem_GetMusicTrigger(self)` (0x0028d898): the music-trigger cue id at
/// `this + 0x623c`, sign-extended.
pub fn ssxaudio_get_music_trigger(c: &mut Cpu, this: u32) -> u32 {
    read_audio(c, this, |a| a.rider_music_event) as u32
}

// --- Bank manager link/unlink/destructor. -----------------------------------------------------

/// `SndBankMan_LinkBanks(self, i, j)` (0x0028be08): make bank slot `i` share slot `j`'s
/// memory (`cBankInstance_ShareBank(&mBank[i], &mBank[j])`).
pub fn snd_bank_man_link_banks(c: &mut Cpu, this: u32, i: u32, j: u32) -> R<()> {
    let banks = bank_array(c, this);
    let a0 = banks.wrapping_add(i.wrapping_mul(BANK_STRIDE));
    let a1 = banks.wrapping_add(j.wrapping_mul(BANK_STRIDE));
    crate::bankmanager::call_snd_bank_link(c, a0, a1)?;
    Ok(())
}

/// `SndBankMan_UnlinkBank(self, i)` (0x0028be38): take bank slot `i` out of its sharing ring.
pub fn snd_bank_man_unlink_bank(c: &mut Cpu, this: u32, i: u32) -> R<()> {
    let banks = bank_array(c, this);
    let slot = banks.wrapping_add(i.wrapping_mul(BANK_STRIDE));
    crate::bankmanager::call_snd_bank_unlink(c, slot)?;
    Ok(())
}

/// `SndBankMan_dtor`'s old frame, whose base holds the stack copy of the vtable.
const DTOR_FRAME: u32 = 0x80;

/// `SndBankMan_dtor(self, flags)` (0x0028bb10, `cBankManager::~cBankManager`): fix up the
/// subobject vtables, destroy the `mBank` array back to front and free it (count from the new[]
/// cookie), destroy the monitor and async bases, the `cSoundSys` base when bit 1 is set, and
/// delete `this` when bit 0 is set. With `flags == 0` the construction vtable is copied to the
/// stack with its rebased slot delta and its pointer stored into `this->cSoundSys + 4`.
pub fn snd_bank_man_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    // The old 0x80-byte frame is lent whole: the vtable copy at its base stays in the
    // `cSoundSys` vptr (g++ 2.95's not-in-charge stack copy).
    lend(c, DTOR_FRAME, |c, scratch| -> R<()> {
        wr32(c, this.wrapping_add(BM_MONITOR_VPTR), 0x0048_3b48);
        let sound = rd(c, this.wrapping_add(BM_SOUND_SYS_PTR));
        wr32(c, this.wrapping_add(BM_ASYNC_VPTR), 0x0048_3ad8);
        wr32(c, sound.wrapping_add(4), 0x0048_3ab8);
        if flags == 0 {
            copy_table(c, SOUND_SYS_VTABLE, scratch, 4);
            let sound = rd(c, this.wrapping_add(BM_SOUND_SYS_PTR));
            wr32(c, sound.wrapping_add(4), scratch);
            let raw = c.lhu(SOUND_SYS_VTABLE.wrapping_add(8)) as u32;
            let sound = rd(c, this.wrapping_add(BM_SOUND_SYS_PTR));
            let adjust = this.wrapping_sub(sound.wrapping_sub(0xad0));
            let delta = raw.wrapping_add(adjust);
            c.sh(scratch.wrapping_add(8), delta as u64);
        }
        let delete_this = flags & 1;
        let mbank = bank_array(c, this);
        let mon_ptr = this.wrapping_add(BM_MON);
        let destroy_sound = flags & 2;
        wr32(c, (c.g[GP][0] as u32).wrapping_add(SOUND_MAN_GLOBAL), 0);
        if mbank != 0 {
            let count = rd(c, mbank.wrapping_sub(BANK_ARRAY_COOKIE));
            let end = mbank.wrapping_add(count.wrapping_mul(BANK_STRIDE));
            let free_ptr;
            if end == mbank {
                free_ptr = bank_array(c, this);
            } else {
                let mut p = end.wrapping_sub(BANK_STRIDE);
                loop {
                    crate::asyncsys::call_snd_bank_dtor(c, p, 0)?;
                    let cur = bank_array(c, this);
                    if cur != p {
                        p = p.wrapping_sub(BANK_STRIDE);
                        continue;
                    }
                    free_ptr = cur;
                    break;
                }
            }
            ssx3_game_mem::delete::call_ea_mem_free_a(c, free_ptr.wrapping_sub(BANK_ARRAY_COOKIE))?;
        }
        crate::bankmonitor_13::call_bank_monitor_dtor(c, mon_ptr, 0)?;
        crate::ssxaudio_2::call_snd_load_queue_dtor(c, this, 0)?;
        if destroy_sound != 0 {
            let sound = rd(c, this.wrapping_add(BM_SOUND_SYS_PTR));
            crate::streamsys::call_sound_manager_ref_dtor(c, sound, 0)?;
        }
        if delete_this != 0 {
            ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
        }
        Ok(())
    })
}

// --- Music playback. --------------------------------------------------------------------------

/// `SSXAudioSystem_PlaySongSegmentCallback(this, cue)` (0x0028c430,
/// `cSSXAudio::PlayLoopBeat`): wrap the beat into the song's phrase, push a play-option level
/// on the bank manager (bit-exact volume scale/clamp), apply the song's delay settings, play
/// the pushed sound, and advance the beat with its reset count.
pub fn ssx_audio_system_play_song_segment_callback(c: &mut Cpu, this: u32, cue: u32) -> R<u32> {
    let mdata3 = rd(c, cue.wrapping_add(CUE_DATA3));
    let phrase_start = rd(c, cue.wrapping_add(CUE_DATA1));
    let song = rd(c, cue.wrapping_add(CUE_MPTR));
    let mut beat = rd(c, cue.wrapping_add(CUE_DATA2));
    let config = rd(c, song.wrapping_add(SONG_CONFIG));
    let bank = rd(c, song.wrapping_add(SONG_BANK_INDEX));
    let beats = rd(c, config.wrapping_add(CONFIG_BEATS_PER_PHRASE));
    let beat_lt_beats = (beat as i32) < (beats as i32);
    let async_level = rd(c, config.wrapping_add(CONFIG_ASYNCH_LEVEL));
    if !beat_lt_beats {
        wr32(c, cue.wrapping_add(CUE_DATA2), 0);
        beat = 0;
        if (beats as i32) <= 0 {
            return Ok(0);
        }
    }
    let f20 = FpuF32::from_i32(async_level as i32);
    let man = rd(c, this);
    let mon = man.wrapping_add(BM_MON);
    let mut beat_i = beat as i32;
    while (beat_i as i64) < 0 {
        beat_i = (beat_i as u32).wrapping_add(beats) as i32;
    }
    let patch = phrase_start.wrapping_add(beat_i as u32);

    // mInst++ and the copy of mDefault into mCurrent[mInst].
    let new_inst = bm_mut(c, man, |a| {
        a.opts_inst = a.opts_inst.wrapping_add(1);
        a.opts_inst as u32
    });
    let current = bm(c, man, |a| a.opts_current);
    let dst = current.wrapping_add(new_inst.wrapping_mul(PLAY_OPT_SIZE));
    let src = mon.wrapping_add(MON_DEFAULT);
    let mut chunks = [0u64; 3];
    for (i, chunk) in chunks.iter_mut().enumerate() {
        *chunk = load_u64_at(c, src.wrapping_add(8 * i as u32));
    }
    for (i, chunk) in chunks.into_iter().enumerate() {
        store_u64_at(c, dst.wrapping_add(8 * i as u32), chunk);
    }

    // Push the play options on the bank monitor.
    let i = opts_inst(c, man);
    bm_mut(c, man, |a| {
        if let Some(slot) = a.opts_position.get_mut(i as usize) {
            *slot = 0;
        }
    });
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_pos_static);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i_a = opts_inst(c, man);
    let i_b = opts_inst(c, man);
    let cur = bm(c, man, |a| a.opts_current);
    let basevol = bm(c, man, |a| a.opts_base_vol);
    let basevol_slot = basevol.wrapping_add(i_a.wrapping_shl(2));
    let cur_slot = cur.wrapping_add(i_b.wrapping_mul(PLAY_OPT_SIZE));
    let vol = c.lb(cur_slot) as u32;
    wr32(c, basevol_slot, vol);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_vol_control);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    // `mCallback[mInst]` (a `MemberFn` of the bank monitor) is cleared by the library `memset`.
    let zero = mon
        .wrapping_add(MON_CALLBACK)
        .wrapping_add(i.wrapping_shl(3));
    c.lend_at(&[zero], |c| ssx3_game_libc::mem::call_memset(c, zero, 0, 8))?;
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_ptr);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    let viewport = bm(c, man, |a| a.opts_viewport);
    let f2 = f20 * FpuF32(F_001);
    let f3 = FpuF32(F_127);
    wr32(c, viewport.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_vanish);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_radius);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_delay);
    let d = p.wrapping_add(i.wrapping_mul(DELAY_OPT_SIZE));
    wr32(c, d.wrapping_add(4), 0);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_delay);
    let d = p.wrapping_add(i.wrapping_mul(DELAY_OPT_SIZE));
    wr32(c, d, 100);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_delay);
    let d = p.wrapping_add(i.wrapping_mul(DELAY_OPT_SIZE));
    wr32(c, d.wrapping_add(8), 90);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_delay);
    let d = p.wrapping_add(i.wrapping_mul(DELAY_OPT_SIZE));
    wr32(c, d.wrapping_add(12), 50);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_external_vol);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_two_player_pan);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_two_player_side);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_map_to_max_vol);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 0x7f);
    let i = opts_inst(c, man);
    let p = bm(c, man, |a| a.opts_close_on_end);
    wr32(c, p.wrapping_add(i.wrapping_shl(2)), 1);

    // Record the bank/patch on the controller.
    let this_man = rd(c, this);
    let mbank = read_audio(c, this, |a| a.bank_sys_bank);
    let i = opts_inst(c, this_man);
    wr32(c, mbank.wrapping_add(i.wrapping_shl(2)), bank);
    let this_man = rd(c, this);
    let mpatch = read_audio(c, this, |a| a.bank_sys_patch);
    let i = opts_inst(c, this_man);
    wr32(c, mpatch.wrapping_add(i.wrapping_shl(2)), patch);

    // Volume control pointer: &this->mOverlayLevel on the bank monitor behind cMusicSys.
    let stream = rd(c, this.wrapping_add(AUDIO_MUSIC_PART));
    let banker = rd(c, stream);
    let i = opts_inst(c, banker);
    let volctrl = bm(c, banker, |a| a.opts_vol_control);
    wr32(
        c,
        volctrl.wrapping_add(i.wrapping_shl(2)),
        this.wrapping_add(AUDIO_OVERLAY_LEVEL),
    );

    // Scale the base volume by asyncLevel/100 and clamp it into 0..127.
    let stream = rd(c, this.wrapping_add(AUDIO_MUSIC_PART));
    let banker = rd(c, stream);
    let inst_a = opts_inst(c, banker);
    let mbase = bm(c, banker, |a| a.opts_base_vol);
    let base_addr = mbase.wrapping_add(inst_a.wrapping_shl(2));
    let base_f = FpuF32::from_i32(rd(c, base_addr) as i32);
    let x = base_f * f2;
    let scaled = if x.lt(f3) {
        if FpuF32::ZERO.le(x) {
            x.to_i32() as u32
        } else {
            0
        }
    } else {
        0x7f
    };
    wr32(c, base_addr, scaled);

    // Clamp the current level's signed volume byte into 0..127.
    let inst_a = opts_inst(c, banker);
    let inst_b = opts_inst(c, banker);
    let mbase = bm(c, banker, |a| a.opts_base_vol);
    let cur = bm(c, banker, |a| a.opts_current);
    let cur_slot = cur.wrapping_add(inst_a.wrapping_mul(PLAY_OPT_SIZE));
    let base_addr = mbase.wrapping_add(inst_b.wrapping_shl(2));
    let v = rd(c, base_addr) as i32;
    let clamped = if v < 0 {
        0u32
    } else if v < 127 {
        v as u32
    } else {
        0x7f
    };
    c.sb(cur_slot, clamped as u64);

    // Apply the song's delay settings, play the pushed sound, advance the beat.
    let music = this.wrapping_add(AUDIO_MUSIC_PART);
    let song_inst = read_audio(c, this, |a| a.music_song_instance);
    crate::bankmonitor_2::call_song_instance_apply_delay_params(c, song_inst, music)?;
    crate::soundsys_15::call_audio_play_pushed_sound(c, this)?;
    let beat_ptr = cue.wrapping_add(CUE_DATA2);
    let next_beat = rd(c, beat_ptr).wrapping_add(1);
    wr32(c, beat_ptr, next_beat);
    wr32(c, cue.wrapping_add(CUE_COUNT_RESET), mdata3);
    Ok(0)
}

/// `SSXAudioSystem_PlayCharacterTune(this)` (0x0028cdf8, `cSSXAudio::PlayCharTune`): on the
/// podium's final heat, pick the character's music event and start the `chartune` song.
pub fn ssx_audio_system_play_character_tune(c: &mut Cpu, this: u32) -> R<()> {
    let replay = gcall_v0(c, SSX_AUDIO_IS_REPLAY_PLAYING, [this])?;
    if replay != 0 {
        return Ok(());
    }
    if read_audio(c, this, |a| a.radio_mode_id) == 2 {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    let app = rd(c, gp.wrapping_sub(SSX_APP_GP_OFF));
    let race = rd(c, app.wrapping_add(SSX_APP_GAME_MODE_MAN));
    let heat = read_game_mode_man(c, race, |m| m.heat_num);
    if heat as i64 as u64 != GAME_MODE_MAN_FINAL_HEAT as u64 {
        return Ok(());
    }
    if (c.lw(GAME_MODE_MAN_RANKING) as i64) >= GAME_MODE_MAN_YEP as i64 {
        return Ok(());
    }
    let char_rank = rd(c, GAME_MODE_MAN_CHAR_RANK);
    // `characters[char_rank]` of the game-mode manager (the raw word past the array, which the
    // game never indexes).
    let raw_track =
        match read_game_mode_man(c, race, |m| m.characters.get(char_rank as usize).copied()) {
            Some(ch) => ch as i64 as u64,
            None => c.lw(race
                .wrapping_add(GAME_MODE_MAN_TRACKS)
                .wrapping_add(char_rank.wrapping_shl(2))),
        };
    if raw_track >= 10 {
        return Ok(());
    }
    let event = match raw_track {
        0 => 10u32,
        1 => 2,
        2 => 8,
        3 => 1,
        4 => 5,
        5 => 9,
        6 => 3,
        7 => 7,
        8 => 4,
        9 => 6,
        _ => return Ok(()),
    };
    let cur_song = read_audio(c, this, |a| a.music_current_song_num);
    let vt = rd(c, this.wrapping_add(AUDIO_MUSIC_VPTR));
    with_audio(c, this, |a| a.saved_song_num = cur_song);
    let music = this.wrapping_add(AUDIO_MUSIC_PART);
    let delta2 = c.lh(vt.wrapping_add(CTRL_MUSIC_SLOT2_DELTA)) as u32;
    let adj2 = music.wrapping_add(delta2);
    let gain = gcall_v0(c, SSX_AUDIO_GET_CHANNEL_GAIN_PTR, [this, 1, 0])?;
    let target = rd(c, vt.wrapping_add(CTRL_MUSIC_SLOT2_FUNC));
    let _ = gcall_words(
        c,
        target,
        [
            sx(adj2),
            sx(STR_CHARTUNE),
            SONG_BANK_CHAR_TUNE as u64,
            gain,
            0,
            0,
            0,
            0,
        ],
    )?;
    crate::bankmonitor_3::call_music_player_set_song_tag(c, music, SONG_TAG_CHAR_TUNE)?;
    let vt = rd(c, this.wrapping_add(AUDIO_MUSIC_VPTR));
    let delta4 = c.lh(vt.wrapping_add(CTRL_MUSIC_SLOT4_DELTA)) as u32;
    let adj4 = music.wrapping_add(delta4);
    let target = rd(c, vt.wrapping_add(CTRL_MUSIC_SLOT4_FUNC));
    gcall(c, target, [adj4, event])?;
    crate::bankmonitor_3::call_music_player_set_song_field5c(c, music, 1)?;
    crate::bankmonitor_4::call_music_player_path_cmd_a(c, music, MUSIC_VOLUME_MAX)?;
    Ok(())
}

/// `SSXAudioSystem_StartMusicTrigger(this, id, obj)` (0x0028d630,
/// `cSSXAudio::StartRiderMusicEvent`): start rider music event `id` for `obj` if it owns (or
/// claims) the music event; stop the previous cue and set the new one.
pub fn ssxaudio_start_music_trigger(c: &mut Cpu, this: u32, id: u64, obj: u64) -> R<()> {
    if read_audio(c, this, |a| a.in_big_challenge) != 0 {
        return Ok(());
    }
    if read_audio(c, this, |a| a.big_challenge_starting) != 0 {
        return Ok(());
    }
    let cue = read_audio(c, this, |a| a.rider_music_event) as i64 as u64;
    if cue == id {
        return Ok(());
    }
    let owner = read_audio(c, this, |a| a.music_event_owner) as i64 as u64;
    let obj32 = obj as u32;
    let mut ok = false;
    if owner == u64::MAX {
        let focus = gcall_v0(c, SSX_AUDIO_FIND_RIDER, [this, 0xffff_ffff])?;
        if obj == focus {
            let obj_controller = obj32.wrapping_add(RIDER_CONTROLLER_VPTR);
            let vt = rd(c, obj_controller);
            let delta = c.lh(vt.wrapping_add(RIDER_GET_AI_INDEX_DELTA)) as u32;
            let target = rd(c, vt.wrapping_add(RIDER_GET_AI_INDEX_FUNC));
            let adj = obj_controller.wrapping_add(delta);
            let ai = gcall_v0(c, target, [adj])?;
            with_audio(c, this, |a| a.music_event_owner = ai as u32 as i32);
            ok = true;
        }
    } else {
        let obj_controller = obj32.wrapping_add(RIDER_CONTROLLER_VPTR);
        let vt = rd(c, obj_controller);
        let delta = c.lh(vt.wrapping_add(RIDER_GET_AI_INDEX_DELTA)) as u32;
        let target = rd(c, vt.wrapping_add(RIDER_GET_AI_INDEX_FUNC));
        let adj = obj_controller.wrapping_add(delta);
        let ai = gcall_v0(c, target, [adj])?;
        let owner = read_audio(c, this, |a| a.music_event_owner) as i64 as u64;
        ok = ai == owner;
    }
    if !ok {
        return Ok(());
    }
    let music = this.wrapping_add(AUDIO_MUSIC_PART);
    if read_audio(c, this, |a| a.rider_music_event) != 0 {
        let prev = read_audio(c, this, |a| a.rider_music_event) as u32;
        let vt = rd(c, this.wrapping_add(AUDIO_MUSIC_VPTR));
        let delta = c.lh(vt.wrapping_add(CTRL_MUSIC_SLOT4_DELTA)) as u32;
        let target = rd(c, vt.wrapping_add(CTRL_MUSIC_SLOT4_FUNC));
        let adj = music.wrapping_add(delta);
        gcall(c, target, [adj, prev.wrapping_add(1)])?;
    }
    let vt = rd(c, this.wrapping_add(AUDIO_MUSIC_VPTR));
    with_audio(c, this, |a| {
        a.rider_music_event = id as u32 as i32;
        a.next_rider_music_event = 0;
    });
    let delta = c.lh(vt.wrapping_add(CTRL_MUSIC_SLOT4_DELTA)) as u32;
    let target = rd(c, vt.wrapping_add(CTRL_MUSIC_SLOT4_FUNC));
    let adj = music.wrapping_add(delta);
    let _ = gcall_words(c, target, [sx(adj), id, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `SSXAudioSystem_ClearMusicTrigger(this, obj)` (0x0028d7d8,
/// `cSSXAudio::ReleaseRiderMusicEvent`): release the music event when `obj` is null or owns it,
/// stop the running cue, and return whether the slot was released.
pub fn ssxaudio_clear_music_trigger(c: &mut Cpu, this: u32, obj: u64) -> R<u32> {
    let mut released = false;
    if obj == 0 {
        with_audio(c, this, |a| a.music_event_owner = NO_MUSIC_OWNER as i32);
        released = true;
    } else {
        let owner = read_audio(c, this, |a| a.music_event_owner) as i64 as u64;
        if owner != u64::MAX {
            let obj32 = obj as u32;
            let obj_controller = obj32.wrapping_add(RIDER_CONTROLLER_VPTR);
            let vt = rd(c, obj_controller);
            let delta = c.lh(vt.wrapping_add(RIDER_GET_AI_INDEX_DELTA)) as u32;
            let target = rd(c, vt.wrapping_add(RIDER_GET_AI_INDEX_FUNC));
            let adj = obj_controller.wrapping_add(delta);
            let ai = gcall_v0(c, target, [adj])?;
            let owner = read_audio(c, this, |a| a.music_event_owner) as i64 as u64;
            if ai == owner {
                with_audio(c, this, |a| a.music_event_owner = NO_MUSIC_OWNER as i32);
                released = true;
            }
        }
    }
    if released {
        let cue = read_audio(c, this, |a| a.rider_music_event) as u32;
        let music = this.wrapping_add(AUDIO_MUSIC_PART);
        if read_audio(c, this, |a| a.rider_music_event) != 0 {
            let vt = rd(c, this.wrapping_add(AUDIO_MUSIC_VPTR));
            let delta = c.lh(vt.wrapping_add(CTRL_MUSIC_SLOT4_DELTA)) as u32;
            let target = rd(c, vt.wrapping_add(CTRL_MUSIC_SLOT4_FUNC));
            let adj = music.wrapping_add(delta);
            gcall(c, target, [adj, cue.wrapping_add(1)])?;
            with_audio(c, this, |a| {
                a.next_rider_music_event = 0;
                a.rider_music_event = 0;
            });
        }
    }
    Ok(released as u32)
}

/// `SSXAudioSystem_StartNextSong(this, quiet)` (0x0028df18, `cSSXAudio::SwitchToNextSong`):
/// with no speech playing, fade out (unless the DJ speech flag is set), send music event 18,
/// pick a random song and add its two monitor timers; otherwise, unless `quiet`, add the retry
/// timer. Returns whether the switch started.
pub fn ssxaudio_start_next_song(c: &mut Cpu, this: u32, quiet: u64) -> R<u32> {
    let _ = crate::soundsys_14::call_ssx_audio_system_is_character_speaking(c, this, SPEECH_ID)?;
    let speaking = c.g[V0][0];
    if speaking != 0 {
        if quiet != 0 {
            return Ok(0);
        }
        let stream = rd(c, this.wrapping_add(AUDIO_MUSIC_PART));
        let banker = rd(c, stream);
        let mon = banker.wrapping_add(BM_MON);
        let _ = gcall_words(
            c,
            BANK_MONITOR_ADD_TIMER,
            [
                sx(mon),
                TIMER_RETRY_SONG as u64,
                CALLBACK_RETRY_NEXT_SONG,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        return Ok(0);
    }
    let music = this.wrapping_add(AUDIO_MUSIC_PART);
    if read_audio(c, this, |a| a.dj_speech) == 0 {
        ssx3_game_fe::menu_audio_control_support::call_fade_out_adapter(
            c,
            music,
            MUSIC_FADE_2S_BITS,
        )?;
    }
    let vt = rd(c, this.wrapping_add(AUDIO_MUSIC_VPTR));
    let delta = c.lh(vt.wrapping_add(CTRL_MUSIC_SLOT4_DELTA)) as u32;
    let target = rd(c, vt.wrapping_add(CTRL_MUSIC_SLOT4_FUNC));
    let adj = music.wrapping_add(delta);
    gcall(c, target, [adj, MUSIC_EVENT_NEXT_SONG])?;
    crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, this)?;
    let stream = rd(c, this.wrapping_add(AUDIO_MUSIC_PART));
    let banker = rd(c, stream);
    let mon = banker.wrapping_add(BM_MON);
    let _ = gcall_words(
        c,
        BANK_MONITOR_ADD_TIMER,
        [
            sx(mon),
            TIMER_POST_MUSIC as u64,
            CALLBACK_POST_MUSIC_REQUEST,
            0,
            1,
            1,
            0,
            0,
        ],
    )?;
    let stream = rd(c, this.wrapping_add(AUDIO_MUSIC_PART));
    let banker = rd(c, stream);
    let mon = banker.wrapping_add(BM_MON);
    let sed = gcall_v0(c, MUSIC_PLAYER_GET_SED_VALUE, [music])?;
    let _ = gcall_words(
        c,
        BANK_MONITOR_ADD_TIMER,
        [
            sx(mon),
            TIMER_MUSIC_CHANGE as u64,
            CALLBACK_MUSIC_CHANGE,
            0,
            3,
            sed,
            0,
            0,
        ],
    )?;
    Ok(1)
}

/// `SSXAudioSystem_NextSongTimerCallback(this)` (0x0028e068,
/// `cSSXAudio::RetrySwitchToNextSong`): retry the next song quietly and report whether it
/// started.
pub fn ssxaudio_next_song_timer_callback(c: &mut Cpu, this: u32) -> R<u32> {
    let _ = call_ssxaudio_start_next_song(c, this, 1)?;
    let r = c.g[V0][0];
    Ok((r != 0) as u32)
}

/// `SSXAudioSystem_SongEndCallback(this, event)` (0x0028e088,
/// `cSSXAudio::PostMusicRequest`): when no song plays (or its path status is `-1`) or when the
/// event's flag is 1, queue the event's cue as the pending request and return 1; otherwise
/// refuse and return 0.
pub fn ssxaudio_song_end_callback(c: &mut Cpu, this: u32, event: u32) -> R<u32> {
    let song = read_audio(c, this, |a| a.music_song_instance);
    if song == 0 {
        with_audio(c, this, |a| a.music_request_pending = 1);
        let request = event_word(c, event, MT_EVENT_DATA1);
        with_audio(c, this, |a| a.music_request = request as i32);
        return Ok(1);
    }
    let status = gcall_v0(c, SONG_INSTANCE_GET_PATH_STATUS, [song])?;
    if status == u64::MAX {
        with_audio(c, this, |a| a.music_request_pending = 1);
        let request = event_word(c, event, MT_EVENT_DATA1);
        with_audio(c, this, |a| a.music_request = request as i32);
        return Ok(1);
    }
    let data2 = event_word(c, event, MT_EVENT_DATA2);
    if data2 != 1 {
        return Ok(0);
    }
    with_audio(c, this, |a| a.music_request_pending = 1);
    let request = event_word(c, event, MT_EVENT_DATA1);
    with_audio(c, this, |a| a.music_request = request as i32);
    Ok(1)
}

// --- Adapters. --------------------------------------------------------------------------------

fn a_ssx_audio_system_set_countdown_value(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_countdown_value)
}

fn e_ssx_audio_system_set_countdown_value(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_countdown_value(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_ssx_audio_system_reset_music_state(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_reset_music_state)
}

fn e_ssx_audio_system_reset_music_state(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_reset_music_state(c, a.w(0));
    Ok(Out::VOID)
}

fn a_snd_bank_man_link_banks(c: &mut Cpu) {
    adapt(c, e_snd_bank_man_link_banks)
}

fn e_snd_bank_man_link_banks(c: &mut Cpu, a: &Args) -> Done {
    snd_bank_man_link_banks(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_snd_bank_man_unlink_bank(c: &mut Cpu) {
    adapt(c, e_snd_bank_man_unlink_bank)
}

fn e_snd_bank_man_unlink_bank(c: &mut Cpu, a: &Args) -> Done {
    snd_bank_man_unlink_bank(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_snd_bank_man_dtor(c: &mut Cpu) {
    adapt(c, e_snd_bank_man_dtor)
}

fn e_snd_bank_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    snd_bank_man_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_play_song_segment_callback(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_song_segment_callback)
}

fn e_ssx_audio_system_play_song_segment_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_play_song_segment_callback(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_ssx_audio_system_play_character_tune(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_character_tune)
}

fn e_ssx_audio_system_play_character_tune(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_play_character_tune(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssxaudio_start_music_trigger(c: &mut Cpu) {
    adapt(c, e_ssxaudio_start_music_trigger)
}

fn e_ssxaudio_start_music_trigger(c: &mut Cpu, a: &Args) -> Done {
    ssxaudio_start_music_trigger(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_ssxaudio_clear_music_trigger(c: &mut Cpu) {
    adapt(c, e_ssxaudio_clear_music_trigger)
}

fn e_ssxaudio_clear_music_trigger(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssxaudio_clear_music_trigger(c, a.w(0), a.d(1))?))
}

fn a_ssxaudio_get_music_trigger(c: &mut Cpu) {
    adapt(c, e_ssxaudio_get_music_trigger)
}

fn e_ssxaudio_get_music_trigger(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssxaudio_get_music_trigger(c, a.w(0))))
}

fn a_ssxaudio_start_next_song(c: &mut Cpu) {
    adapt(c, e_ssxaudio_start_next_song)
}

fn e_ssxaudio_start_next_song(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssxaudio_start_next_song(c, a.w(0), a.d(1))?))
}

fn a_ssxaudio_next_song_timer_callback(c: &mut Cpu) {
    adapt(c, e_ssxaudio_next_song_timer_callback)
}

fn e_ssxaudio_next_song_timer_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssxaudio_next_song_timer_callback(c, a.w(0))?))
}

fn a_ssxaudio_song_end_callback(c: &mut Cpu) {
    adapt(c, e_ssxaudio_song_end_callback)
}

fn e_ssxaudio_song_end_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssxaudio_song_end_callback(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_ClearMusicTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssxaudio_clear_music_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d7d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssxaudio_clear_music_trigger)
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
        let r = ssxaudio_clear_music_trigger(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetMusicTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssxaudio_get_music_trigger(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssxaudio_get_music_trigger)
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
        let v = ssxaudio_get_music_trigger(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ResetMusicState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_reset_music_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028df08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_reset_music_state)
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
        ssx_audio_system_reset_music_state(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBankMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028bb10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_dtor)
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
        let r = snd_bank_man_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StartMusicTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssxaudio_start_music_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d630;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssxaudio_start_music_trigger)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r =
            ssxaudio_start_music_trigger(c, x0, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_StartNextSong called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssxaudio_start_next_song(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028df18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssxaudio_start_next_song)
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
        let r = ssxaudio_start_next_song(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_c8c0,
        a_ssx_audio_system_set_countdown_value,
        "SSXAudioSystem_SetCountdownValue",
    ),
    (
        0x0028_df08,
        a_ssx_audio_system_reset_music_state,
        "SSXAudioSystem_ResetMusicState",
    ),
    (
        0x0028_be08,
        a_snd_bank_man_link_banks,
        "SndBankMan_LinkBanks",
    ),
    (
        0x0028_be38,
        a_snd_bank_man_unlink_bank,
        "SndBankMan_UnlinkBank",
    ),
    (0x0028_bb10, a_snd_bank_man_dtor, "SndBankMan_dtor"),
    (
        0x0028_c430,
        a_ssx_audio_system_play_song_segment_callback,
        "SSXAudioSystem_PlaySongSegmentCallback",
    ),
    (
        0x0028_cdf8,
        a_ssx_audio_system_play_character_tune,
        "SSXAudioSystem_PlayCharacterTune",
    ),
    (
        0x0028_d630,
        a_ssxaudio_start_music_trigger,
        "SSXAudioSystem_StartMusicTrigger",
    ),
    (
        0x0028_d7d8,
        a_ssxaudio_clear_music_trigger,
        "SSXAudioSystem_ClearMusicTrigger",
    ),
    (
        0x0028_d898,
        a_ssxaudio_get_music_trigger,
        "SSXAudioSystem_GetMusicTrigger",
    ),
    (
        0x0028_df18,
        a_ssxaudio_start_next_song,
        "SSXAudioSystem_StartNextSong",
    ),
    (
        0x0028_e068,
        a_ssxaudio_next_song_timer_callback,
        "SSXAudioSystem_NextSongTimerCallback",
    ),
    (
        0x0028_e088,
        a_ssxaudio_song_end_callback,
        "SSXAudioSystem_SongEndCallback",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through `fakes::boundary`
// (or `boundary_mapped` with `kernel_map` for leaves that make no calls).
// The fakes hook every callee's override slot, answer from the fixture's
// config words, and one records the 64-bit / t-lane arguments into a journal.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    // Offsets of the audio system and bank manager the fixtures write raw.
    const BM_BANKS: u32 = 0x0acc;
    const BM_INST: u32 = 0x01f4;
    const MON_CURRENT: u32 = 0x20;
    const MON_POS_STATIC: u32 = 0x34;
    const MON_BASE_VOL: u32 = 0x38;
    const MON_VOL_CONTROL: u32 = 0x3c;
    const MON_PTR: u32 = 0x60;
    const MON_VIEWPORT: u32 = 0x64;
    const MON_VANISH: u32 = 0x68;
    const MON_RADIUS: u32 = 0x6c;
    const MON_DELAY: u32 = 0x70;
    const MON_EXTERNAL_VOL: u32 = 0x74;
    const MON_MAP_TO_MAX_VOL: u32 = 0x78;
    const MON_CLOSE_ON_END: u32 = 0x7c;
    const MON_TWO_PLAYER_PAN: u32 = 0x80;
    const MON_TWO_PLAYER_SIDE: u32 = 0x84;
    const AUDIO_SONG_INSTANCE: u32 = 0x0520;
    const AUDIO_SONG_NUM: u32 = 0x0508;
    const AUDIO_RADIO_MODE: u32 = 0x608c;
    const AUDIO_DJ_SPEECH: u32 = 0x62b8;
    const MT_IN_BIG_CHALLENGE: u32 = 0x5fd4;
    const MT_BIG_CHALLENGE_STARTING: u32 = 0x5fd8;
    const MT_CUE_ID: u32 = 0x623c;
    const MT_MUSIC_OWNER: u32 = 0x62a0;

    /// The gate word of the fakes (the real bodies run while it is off) and its magic.
    const GATE: u32 = DATA + 0x2160;
    const MAGIC: u32 = 0x5e20_0007;

    /// The fixture area, inside DATA + 0x10000 .. DATA + 0x40000.
    const CFG: u32 = DATA + 0x10000;
    const CFG_REPLAY: u32 = CFG;
    const CFG_GAIN: u32 = CFG + 0x08;
    const CFG_FIND: u32 = CFG + 0x10;
    const CFG_AI: u32 = CFG + 0x18;
    const CFG_SPEAKING: u32 = CFG + 0x20;
    const CFG_SED: u32 = CFG + 0x28;
    const CFG_START_NEXT: u32 = CFG + 0x30;
    const CFG_PATH_STATUS: u32 = CFG + 0x38;
    const RESULT: u32 = DATA + 0x39000;
    const JOURNAL: u32 = DATA + 0x38000;

    const STREAM: u32 = DATA + 0x20000;
    const MAN: u32 = DATA + 0x20200;
    const ARRAYS: u32 = DATA + 0x21000;
    const SONG: u32 = DATA + 0x22000;
    const CONFIG: u32 = DATA + 0x22100;
    const CUE: u32 = DATA + 0x22200;
    const BANKP: u32 = DATA + 0x22300;
    const PATCHP: u32 = DATA + 0x22340;
    const OBJ: u32 = DATA + 0x30000;
    const CART: u32 = DATA + 0x23000;
    const DTOR_OBJ: u32 = DATA + 0x26000;
    const DTOR_BANKS: u32 = DATA + 0x27000;
    const DTOR_SOUND: u32 = DATA + 0x28000;
    const START_SONG_OBJ: u32 = DATA + 0x24000;
    const TRIG_OBJ: u32 = DATA + 0x25000;
    const RIDER: u32 = DATA + 0x2c000;
    const SSXAPP: u32 = DATA + 0x2d000;
    const GAMEMODE: u32 = DATA + 0x2d100;

    const LEAF_SEEDS: u32 = 40;
    const CALL_SEEDS: u32 = 40;

    /// The actual `.rodata` vtable slots and `.lit4` constants the functions read.
    const ACTUAL_MUSIC_VTABLE: u32 = 0x0048_3688;
    const ACTUAL_RIDER_VTABLE: u32 = 0x0045_9c18;
    const SOUND_SYS_VTABLE_WORDS: [u64; 4] = [
        0x0000_0000_0000_f530,
        0x0028_bb10_0000_f530,
        0x002a_df80_0000_0000,
        0,
    ];
    const ACTUAL_MUSIC_SLOT2: u32 = 0x0048_3698;
    const ACTUAL_MUSIC_SLOT2_WORD: u64 = 0x0028_f478_0000_fee8;
    const ACTUAL_MUSIC_SLOT4: u32 = 0x0048_36a8;
    const ACTUAL_MUSIC_SLOT4_WORD: u64 = 0x0028_f3c8_0000_fee8;
    const ACTUAL_RIDER_SLOT7: u32 = 0x0045_9c50;
    const ACTUAL_RIDER_SLOT7_WORD: u64 = 0x0014_0b80_0000_f940;
    const LIT4_POST_MUSIC: u32 = 0x004a_3648;
    const LIT4_MUSIC_CHANGE: u32 = 0x004a_3650;
    const LIT4_RETRY_SONG: u32 = 0x004a_3658;
    const LIT4_001_F32: u32 = 0x0049_eb18;
    const JUMP_TABLE: u32 = 0x0048_2a10;
    const JUMP_WORDS: [u32; 10] = [
        0x0028_ce98,
        0x0028_cea0,
        0x0028_cea8,
        0x0028_ceb0,
        0x0028_ceb8,
        0x0028_cec0,
        0x0028_cec8,
        0x0028_ced0,
        0x0028_ced8,
        0x0028_cee0,
    ];

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_cfg(c: &mut Cpu, cfg: u32) {
        let v = c.bus.read64(cfg);
        answer64(c, v);
    }

    // --- Gated fake callees (the real bodies run when the gate is off). ----------------------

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
                $(hook(ssx3_game_base::ports::named(stringify!(ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_snd_bank_link s07 OVERRIDE_0028B6C8 f_0028b6c8__generated |c| answer(c, 0);
        fake_snd_bank_unlink s07 OVERRIDE_0028B730 f_0028b730__generated |c| answer(c, 0);
        fake_snd_bank_dtor s07 OVERRIDE_0028B278 f_0028b278__generated |c| answer(c, 0);
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
        fake_bank_monitor_dtor s08 OVERRIDE_002ACE40 f_002ace40__generated |c| answer(c, 0);
        fake_snd_load_queue_dtor s07 OVERRIDE_0028A148 f_0028a148__generated |c| answer(c, 0);
        fake_sound_manager_ref_dtor s08 OVERRIDE_002ADEE8 f_002adee8__generated |c| answer(c, 0);
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| answer(c, 0);
        fake_apply_delay s08 OVERRIDE_002B2850 f_002b2850__generated |c| answer(c, 0);
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| answer(c, 0);
        fake_is_replay_playing s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            answer_cfg(c, CFG_REPLAY)
        };
        fake_get_channel_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            answer_cfg(c, CFG_GAIN)
        };
        fake_virtual_play_song s07 OVERRIDE_0028F478 f_0028f478__generated |c| {
            c.bus.write64(JOURNAL + 0x60, c.g[A3][0]);
            c.bus.write64(JOURNAL + 0x68, c.g[T0][0]);
            answer(c, 0)
        };
        fake_set_song_tag s08 OVERRIDE_002B49C0 f_002b49c0__generated |c| answer(c, 0);
        fake_virtual_set_music_state s07 OVERRIDE_0028F3C8 f_0028f3c8__generated |c| answer(c, 0);
        fake_set_hold_events s08 OVERRIDE_002B4A08 f_002b4a08__generated |c| answer(c, 0);
        fake_set_volume s08 OVERRIDE_002B3C28 f_002b3c28__generated |c| answer(c, 0);
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            answer_cfg(c, CFG_FIND)
        };
        fake_rider_get_index s01 OVERRIDE_00140B80 f_00140b80__generated |c| {
            answer_cfg(c, CFG_AI)
        };
        fake_is_character_speaking s08 OVERRIDE_002A10C0 f_002a10c0__generated |c| {
            answer_cfg(c, CFG_SPEAKING)
        };
        fake_fade_out s08 OVERRIDE_002B3D48 f_002b3d48__generated |c| answer(c, 0);
        fake_select_random_song s07 OVERRIDE_0028D488 f_0028d488__generated |c| answer(c, 0);
        fake_monitor_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            let n = c.bus.read32(JOURNAL + 0x78);
            c.bus.write32(JOURNAL + 0x78, n.wrapping_add(1));
            let base = JOURNAL + 0x100 + 0x40 * (n & 7);
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.bus.write64(base + 8 * i as u32, c.g[r][0]);
            }
            answer(c, 0)
        };
        fake_get_sed s08 OVERRIDE_002B4908 f_002b4908__generated |c| {
            answer_cfg(c, CFG_SED)
        };
        fake_get_path_status s08 OVERRIDE_002B2550 f_002b2550__generated |c| {
            answer_cfg(c, CFG_PATH_STATUS)
        };
        fake_start_next s07 OVERRIDE_0028DF18 f_0028df18__generated |c| {
            answer_cfg(c, CFG_START_NEXT)
        };
    }

    // --- Setup helpers. -----------------------------------------------------------------------

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        r
    }

    fn run_leaf(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            LEAF_SEEDS,
            &|c, seed| {
                let mut r = base(c, seed, entry);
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
            let mut r = base(c, seed, entry);
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr $(,)?) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// Writes the actual rodata tables/constants the old bodies read from guest memory.
    fn seed_rodata(c: &mut Cpu) {
        for (i, w) in SOUND_SYS_VTABLE_WORDS.iter().enumerate() {
            c.bus.write64(SOUND_SYS_VTABLE + 8 * i as u32, *w);
        }
        c.bus.write64(ACTUAL_MUSIC_SLOT2, ACTUAL_MUSIC_SLOT2_WORD);
        c.bus.write64(ACTUAL_MUSIC_SLOT4, ACTUAL_MUSIC_SLOT4_WORD);
        c.bus.write64(ACTUAL_RIDER_SLOT7, ACTUAL_RIDER_SLOT7_WORD);
        for (i, w) in JUMP_WORDS.iter().enumerate() {
            c.bus.write32(JUMP_TABLE + 4 * i as u32, *w);
        }
        c.bus.write64(LIT4_POST_MUSIC, CALLBACK_POST_MUSIC_REQUEST);
        c.bus.write64(LIT4_MUSIC_CHANGE, CALLBACK_MUSIC_CHANGE);
        c.bus.write64(LIT4_RETRY_SONG, CALLBACK_RETRY_NEXT_SONG);
        c.bus.write32(LIT4_001_F32, F_001);
    }

    // --- Leaves. ------------------------------------------------------------------------------

    fn fix_countdown(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, DATA + 0x20000, 0x100 / 4);
        let this = DATA + 0x20000 + 4 * (r.next_u32() & 0x3f);
        let val = match seed % 4 {
            0 => 0,
            1 => 1,
            2 => 0x8000_0000,
            _ => r.next_u32(),
        };
        c.g[A0][0] = sx(this);
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | val as u64;
    }

    /// No calls. One store of the low word of `a1` at `this + 0x6250` (full noncanonical a1).
    #[test]
    fn ssx_audio_system_set_countdown_value_boundary() {
        run_leaf(
            a_ssx_audio_system_set_countdown_value,
            0x0028_c8c0,
            &fix_countdown,
        );
    }

    fn fix_reset_music_state(c: &mut Cpu, r: &mut Rng, _: u32) {
        fill(c, r, DATA + 0x20000, 0x100 / 4);
        let this = DATA + 0x20000 + 4 * (r.next_u32() & 0x3f);
        c.g[A0][0] = sx(this);
    }

    /// No calls. Stores `-1` (low word) at `this + 0x629c`.
    #[test]
    fn ssx_audio_system_reset_music_state_boundary() {
        run_leaf(
            a_ssx_audio_system_reset_music_state,
            0x0028_df08,
            &fix_reset_music_state,
        );
    }

    wrapped!(typed_get_music_trigger, a_ssxaudio_get_music_trigger);

    fn fix_get_music_trigger(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, DATA + 0x20000, 0x100 / 4);
        let this = DATA + 0x20000 + 4 * (r.next_u32() & 0x3f);
        let v = match seed % 5 {
            0 => 0,
            1 => 1,
            2 => 0x8000_0000,
            3 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        c.bus.write32(this + MT_CUE_ID, v);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | this as u64;
    }

    /// No calls. Reads `this + 0x623c` sign-extended; the wrapper stores the whole `v0`.
    #[test]
    fn ssxaudio_get_music_trigger_boundary() {
        run_leaf(typed_get_music_trigger, 0x0028_d898, &fix_get_music_trigger);
    }

    // --- Bank manager link/unlink/dtor. -------------------------------------------------------

    fn fix_link_banks(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, DATA + 0x20000, 0x100 / 4);
        let this = DATA + 0x20000 + 4 * (r.next_u32() & 0xf);
        let banks = DATA + 0x24000 + 0x100 * (r.next_u32() & 3);
        c.bus.write32(this + BM_BANKS, banks);
        let i = [0u32, 1, 2, 3, 0xffff_ffff, r.next_u32()][(seed as usize) % 6];
        let j = [0u32, 2, 1, 0x7fff_ffff, r.next_u32()][(seed as usize) % 5];
        c.g[A0][0] = sx(this);
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | i as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | j as u64;
    }

    /// One call: `SndBank_Link(&mBank[i], &mBank[j])`, with the slot addresses wrapping in
    /// 32 bits (negative/large indices).
    #[test]
    fn snd_bank_man_link_banks_boundary() {
        run_calls(
            a_snd_bank_man_link_banks,
            0x0028_be08,
            CALL_SEEDS,
            &fix_link_banks,
        );
    }

    fn fix_unlink_bank(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, DATA + 0x20000, 0x100 / 4);
        let this = DATA + 0x20000 + 4 * (r.next_u32() & 0xf);
        let banks = DATA + 0x24000 + 0x100 * (r.next_u32() & 3);
        c.bus.write32(this + BM_BANKS, banks);
        let i = [0u32, 1, 2, 3, 0xffff_ffff, r.next_u32()][(seed as usize) % 6];
        c.g[A0][0] = sx(this);
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | i as u64;
    }

    /// One call: `SndBank_Unlink(&mBank[i])`, with wrapping slot index.
    #[test]
    fn snd_bank_man_unlink_bank_boundary() {
        run_calls(
            a_snd_bank_man_unlink_bank,
            0x0028_be38,
            CALL_SEEDS,
            &fix_unlink_bank,
        );
    }

    fn fix_dtor(c: &mut Cpu, r: &mut Rng, seed: u32) {
        seed_rodata(c);
        fill(c, r, DTOR_OBJ, 0x1000 / 4);
        fill(c, r, DTOR_BANKS, 0x1000 / 4);
        fill(c, r, DTOR_SOUND, 0x400 / 4);
        let this = DTOR_OBJ + 0x20 * (seed % 8);
        let sound = DTOR_SOUND + 0x20 * (seed % 8);
        let banks = match seed % 5 {
            0 => 0,
            _ => DTOR_BANKS + 0x100 + 0x40 * ((seed / 5) % 3),
        };
        c.bus.write32(this + BM_BANKS, banks);
        c.bus.write32(this + BM_SOUND_SYS_PTR, sound);
        c.bus.write32(GAME_GP + SOUND_MAN_GLOBAL, r.next_u32() | 1);
        let flag_values: [u64; 12] = [
            0,
            1,
            2,
            3,
            7,
            0xffff_ffff_ffff_ffff,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0001,
            0x0000_0001_0000_0002,
            0x0000_0001_0000_0003,
            0x8000_0000,
            2,
        ];
        c.g[A0][0] = sx(this);
        c.g[A1][0] = flag_values[(seed as usize) % 12];
        if banks != 0 {
            let counts = [0u32, 1, 2, 3, 0x0800_0000];
            let count = counts[((seed as usize) / 12) % counts.len()];
            c.bus.write32(banks.wrapping_sub(0x10), count);
        }
    }

    /// Branches: `mBank` null; array count 0 (and a wrapping zero product), 1, 2, 3; flags 0
    /// (stack construction-vtable copy and rebased delta), bit 0, bit 1, both, high words
    /// (noncanonical `flags`), deleting and non-deleting destructor paths. Every destructor/free
    /// call name is faked; the loop reloads `mBank` after each element dtor.
    #[test]
    fn snd_bank_man_dtor_boundary() {
        run_calls(a_snd_bank_man_dtor, 0x0028_bb10, 72, &fix_dtor);
    }

    // --- PlayLoopBeat. ------------------------------------------------------------------------

    wrapped!(
        typed_play_loop,
        a_ssx_audio_system_play_song_segment_callback
    );

    fn fix_play_loop(c: &mut Cpu, r: &mut Rng, seed: u32) {
        seed_rodata(c);
        let case = seed % 12;
        let (beats, data2, async_level, vol): (u32, u32, u32, u32) = match case {
            0 => (8, 10, 100, 100),
            1 => (8, 8, 100, 100),
            2 => (0, 0, 100, 100),
            3 => (0xffff_fffe, 0, 100, 100),
            4 => (8, 5, 100, 100),
            5 => (8, 0xffff_fff6, 100, 100),
            6 => (5, 0xffff_fff8, 100, 100),
            7 => (4, 1, 20000, 100),
            8 => (4, 1, 100, 0x80),
            9 => (4, 1, 0, 100),
            10 => (4, 1, 100, 1),
            _ => (7, 2, 250, 50),
        };
        let phrase = [0u32, 100, 0x7fff_ffff, 0xffff_ffff, r.next_u32()][(seed as usize / 12) % 5];
        let mdata3 = [0u32, 0x1234_5678, 0xffff_ffff, r.next_u32()][(seed as usize / 5) % 4];
        let init_inst = [0xffff_ffffu32, 0, 1, 2][(seed as usize) % 4];
        let bank = [0u32, 1, 2, 0x7f, 0xffff_ffff][(seed as usize / 3) % 5];

        fill(c, r, OBJ, 0x60 / 4);
        fill(c, r, OBJ.wrapping_add(0x100), 0x40 / 4);
        fill(c, r, OBJ.wrapping_add(0x500), 0x30 / 4);
        fill(c, r, STREAM, 0x10 / 4);
        fill(c, r, MAN, 0x300 / 4);
        fill(c, r, ARRAYS, 0x400 / 4);
        fill(c, r, SONG, 0x40 / 4);
        fill(c, r, CONFIG, 0x10 / 4);
        fill(c, r, CONFIG.wrapping_add(0x68), 0x30 / 4);
        fill(c, r, CUE.wrapping_sub(0x10), 0x40 / 4);
        fill(c, r, BANKP, 0x20 / 4);
        fill(c, r, PATCHP, 0x20 / 4);

        c.bus.write32(OBJ, MAN);
        c.bus.write32(OBJ + 0x118, STREAM);
        c.bus.write32(STREAM, MAN);
        c.bus.write32(OBJ + 4, BANKP);
        c.bus.write32(OBJ + 8, PATCHP);
        c.bus.write32(OBJ + AUDIO_SONG_INSTANCE, SONG);

        let mon = MAN + BM_MON;
        c.bus.write32(mon + MON_CURRENT, ARRAYS);
        c.bus.write32(mon + MON_POS_STATIC, ARRAYS + 0x80);
        c.bus.write32(mon + MON_BASE_VOL, ARRAYS + 0xa0);
        c.bus.write32(mon + MON_VOL_CONTROL, ARRAYS + 0xc0);
        c.bus.write32(mon + MON_PTR, ARRAYS + 0x100);
        c.bus.write32(mon + MON_VIEWPORT, ARRAYS + 0x120);
        c.bus.write32(mon + MON_VANISH, ARRAYS + 0x140);
        c.bus.write32(mon + MON_RADIUS, ARRAYS + 0x160);
        c.bus.write32(mon + MON_DELAY, ARRAYS + 0x180);
        c.bus.write32(mon + MON_EXTERNAL_VOL, ARRAYS + 0x200);
        c.bus.write32(mon + MON_MAP_TO_MAX_VOL, ARRAYS + 0x220);
        c.bus.write32(mon + MON_CLOSE_ON_END, ARRAYS + 0x240);
        c.bus.write32(mon + MON_TWO_PLAYER_PAN, ARRAYS + 0x260);
        c.bus.write32(mon + MON_TWO_PLAYER_SIDE, ARRAYS + 0x280);
        c.bus.write32(MAN + BM_INST, init_inst);
        c.bus.write8(mon + MON_DEFAULT, vol as u8);

        c.bus.write32(SONG + SONG_CONFIG, CONFIG);
        c.bus.write32(SONG + SONG_BANK_INDEX, bank);
        c.bus.write32(CUE + CUE_MPTR, SONG);
        c.bus.write32(CUE + CUE_DATA1, phrase);
        c.bus.write32(CUE + CUE_DATA2, data2);
        c.bus.write32(CUE + CUE_DATA3, mdata3);
        c.bus.write32(CONFIG + CONFIG_BEATS_PER_PHRASE, beats);
        c.bus.write32(CONFIG + CONFIG_ASYNCH_LEVEL, async_level);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = sx(CUE);
    }

    /// Branches: beat >= beats resets (beats 0 / negative returns early, positive continues);
    /// beat < beats continues without reset; negative beat wraps into 0..beats-1; volume scale
    /// x = baseVol * asyncLevel * 0.01: x >= 127 clamps to 127, x < 0 clamps to 0, 0 <= x < 127
    /// truncates; mInst initial -1/0/1/2; mDefault copy; pushed play options (every array, delay
    /// fields, memset callback clear), bank/patch arrays, overlay volume-control pointer, song
    /// delay application, pushed sound, beat increment and count-reset store.
    #[test]
    fn ssx_audio_system_play_song_segment_callback_boundary() {
        run_calls(typed_play_loop, 0x0028_c430, 72, &fix_play_loop);
    }

    // --- PlayCharacterTune. -------------------------------------------------------------------

    fn fix_play_char(c: &mut Cpu, r: &mut Rng, seed: u32) {
        seed_rodata(c);
        fill(c, r, CART.wrapping_add(0x500), 0x10 / 4);
        fill(c, r, CART.wrapping_add(0x5554), 0x10 / 4);
        fill(c, r, CART.wrapping_add(0x6088), 0x10 / 4);
        fill(c, r, CART.wrapping_add(0x62a8), 0x10 / 4);
        fill(c, r, SSXAPP, 0x100 / 4);
        fill(c, r, GAMEMODE, 0x60 / 4);
        let case = seed % 10;
        let mut replay = 0u64;
        let mut radio = 0u32;
        let mut mode = 3u32;
        let mut rank = [0xffff_ffffu32, 0, 1, 2][((seed as usize) / 20) % 4];
        let char_rank = seed % 8;
        let mut track = ((seed / 10) * 3 + (seed % 10)) % 10;
        match case {
            0 => replay = 1,
            1 => replay = 0x0000_0001_0000_0000,
            2 => radio = 2,
            3 => mode = 2,
            4 => rank = if seed % 2 == 0 { 3 } else { 100 },
            5 => track = 10,
            6 => track = 0xffff_ffff,
            _ => {}
        }
        let gain = DATA + 0x31000;
        let gain64 = if (seed / 10) % 2 == 0 {
            sx(gain)
        } else {
            (0x1234_5678u64 << 32) | gain as u64
        };
        c.bus.write32(GAME_GP.wrapping_sub(SSX_APP_GP_OFF), SSXAPP);
        c.bus.write32(SSXAPP + SSX_APP_GAME_MODE_MAN, GAMEMODE);
        c.bus.write32(GAMEMODE, mode);
        c.bus
            .write32(GAMEMODE + GAME_MODE_MAN_TRACKS + char_rank * 4, track);
        c.bus.write32(GAME_MODE_MAN_CHAR_RANK, char_rank);
        c.bus.write32(GAME_MODE_MAN_RANKING, rank);
        c.bus.write32(CART + AUDIO_RADIO_MODE, radio);
        c.bus.write32(CART + AUDIO_MUSIC_VPTR, ACTUAL_MUSIC_VTABLE);
        c.bus.write32(CART + AUDIO_SONG_NUM, r.next_u32());
        c.bus.write64(CFG_REPLAY, replay);
        c.bus.write64(CFG_GAIN, gain64);
        c.g[A0][0] = sx(CART);
    }

    /// Branches: replay nonzero (canonical and high-only), radio mode 2, mode != 3, ranking >= 3,
    /// signed ranking < 3 (negative/0/1/2), track raw >= 10 (10 and -1), all ten character track
    /// mappings; the play path calls GetChannelGainPtr, the music vtable slot 2 with the 64-bit
    /// gain in a3, SetSongTag, vtable slot 4 SetMusicState, SetHoldEvents and SetVolume.
    #[test]
    fn ssx_audio_system_play_character_tune_boundary() {
        run_calls(
            a_ssx_audio_system_play_character_tune,
            0x0028_cdf8,
            60,
            &fix_play_char,
        );
    }

    // --- StartMusicTrigger / ClearMusicTrigger. -----------------------------------------------

    fn trig_fixture(c: &mut Cpu, r: &mut Rng) {
        seed_rodata(c);
        fill(c, r, TRIG_OBJ.wrapping_add(0x5fd0), 0x20 / 4);
        fill(c, r, TRIG_OBJ.wrapping_add(0x6238), 0x50 / 4);
        fill(c, r, TRIG_OBJ.wrapping_add(0x6298), 0x10 / 4);
        fill(c, r, TRIG_OBJ.wrapping_add(0x5554), 0x10 / 4);
        fill(c, r, RIDER.wrapping_add(0x6b0), 0x20 / 4);
        c.bus
            .write32(TRIG_OBJ + AUDIO_MUSIC_VPTR, ACTUAL_MUSIC_VTABLE);
        c.bus
            .write32(RIDER + RIDER_CONTROLLER_VPTR, ACTUAL_RIDER_VTABLE);
    }

    fn fix_start_music(c: &mut Cpu, r: &mut Rng, seed: u32) {
        trig_fixture(c, r);
        let rider = RIDER as u64;
        let sx_rider = sx(RIDER);
        let case = seed % 12;
        let (big, starting, cue, owner, id, obj, find, ai): (
            u32,
            u32,
            u32,
            u32,
            u64,
            u64,
            u64,
            u64,
        ) = match case {
            0 => (1, 0, 0, 0, 0, rider, 0, 0),
            1 => (0, 1, 0, 0, 0, rider, 0, 0),
            2 => (0, 0, 5, 0xffff_ffff, sx(5), rider, 0, 0),
            3 => (
                0,
                0,
                5,
                0xffff_ffff,
                0x0000_0001_0000_0005,
                rider,
                sx(RIDER + 0x80),
                0,
            ),
            4 => (0, 0, 5, 0xffff_ffff, sx(7), rider, sx(RIDER + 0x80), 0),
            5 => (0, 0, 0, 0xffff_ffff, sx(9), rider, sx_rider, sx_rider),
            6 => (
                0,
                0,
                5,
                0xffff_ffff,
                sx(9),
                0x5a5a_0000_0000_0000 | rider,
                sx_rider,
                0,
            ),
            7 => (
                0,
                0,
                5,
                0xffff_ffff,
                sx(9),
                rider,
                0x0000_0002_0000_0000 | rider,
                0,
            ),
            8 => (0, 0, 0, 4, sx(9), rider, 0, sx(3)),
            9 => (0, 0, 0, 4, sx(9), rider, 0, sx(4)),
            10 => (0, 0, 5, 4, sx(9), rider, 0, sx(4)),
            _ => (
                0,
                0,
                0,
                0xffff_fffe,
                0x0000_0003_0000_0009,
                rider,
                0,
                sx(0xffff_fffe),
            ),
        };
        c.bus.write32(TRIG_OBJ + MT_IN_BIG_CHALLENGE, big);
        c.bus
            .write32(TRIG_OBJ + MT_BIG_CHALLENGE_STARTING, starting);
        c.bus.write32(TRIG_OBJ + MT_CUE_ID, cue);
        c.bus.write32(TRIG_OBJ + MT_MUSIC_OWNER, owner);
        c.bus.write64(CFG_FIND, find);
        c.bus.write64(CFG_AI, ai);
        c.g[A0][0] = sx(TRIG_OBJ);
        c.g[A1][0] = id;
        c.g[A2][0] = obj;
    }

    /// Branches: big challenge / starting early exits; cue == id short-circuit (and full
    /// 64-bit id mismatch); owner none -> FindRider focus match (claim + AI index store) or
    /// mismatch (canonical and noncanonical-high obj/focus); owner set -> AI index equal (full
    /// compare) or not; play with a previous cue (event state prev+1) and without; the final
    /// virtual SetMusicState receives the whole 64-bit id.
    #[test]
    fn ssxaudio_start_music_trigger_boundary() {
        run_calls(
            a_ssxaudio_start_music_trigger,
            0x0028_d630,
            60,
            &fix_start_music,
        );
    }

    wrapped!(typed_clear_music, a_ssxaudio_clear_music_trigger);

    fn fix_clear_music(c: &mut Cpu, r: &mut Rng, seed: u32) {
        trig_fixture(c, r);
        let rider = RIDER as u64;
        let case = seed % 9;
        let (owner, cue, obj, ai): (u32, u32, u64, u64) = match case {
            0 => (0, 0, 0, 0),
            1 => (0xffff_ffff, 5, 0, 0),
            2 => (0xffff_ffff, 5, rider, 0),
            3 => (4, 5, rider, sx(3)),
            4 => (4, 0, rider, sx(4)),
            5 => (4, 5, rider, sx(4)),
            6 => (4, 0, 0x1234_0000_0000_0000 | rider, sx(4)),
            7 => (4, 0, rider, 0x0000_0002_0000_0004),
            _ => (0xffff_fffe, 0, rider, sx(0xffff_fffe)),
        };
        c.bus.write32(TRIG_OBJ + MT_MUSIC_OWNER, owner);
        c.bus.write32(TRIG_OBJ + MT_CUE_ID, cue);
        c.bus.write64(CFG_AI, ai);
        c.g[A0][0] = sx(TRIG_OBJ);
        c.g[A1][0] = obj;
    }

    /// Branches: null rider releases and stops a running/none cue; non-null with no owner
    /// skips the getter; owner set with AI index equal stops the cue (canonical and negative
    /// owner words), mismatch returns 0, and a full-64-bit AI answer whose low word matches is
    /// refused; noncanonical-high rider pointer still addresses its low word.
    #[test]
    fn ssxaudio_clear_music_trigger_boundary() {
        run_calls(typed_clear_music, 0x0028_d7d8, 72, &fix_clear_music);
    }

    // --- StartNextSong / NextSongTimerCallback / PostMusicRequest. ---------------------------

    wrapped!(typed_start_next_song, a_ssxaudio_start_next_song);

    fn fix_start_next_song(c: &mut Cpu, r: &mut Rng, seed: u32) {
        seed_rodata(c);
        fill(c, r, START_SONG_OBJ.wrapping_add(0x118), 0x10 / 4);
        fill(c, r, START_SONG_OBJ.wrapping_add(0x5554), 0x10 / 4);
        fill(c, r, START_SONG_OBJ.wrapping_add(0x62b0), 0x10 / 4);
        fill(c, r, STREAM, 0x10 / 4);
        fill(c, r, MAN, 0x300 / 4);
        c.bus.write32(START_SONG_OBJ + AUDIO_MUSIC_PART, STREAM);
        c.bus.write32(STREAM, MAN);
        c.bus
            .write32(START_SONG_OBJ + AUDIO_MUSIC_VPTR, ACTUAL_MUSIC_VTABLE);
        let case = seed % 8;
        let mut speaking = 0u64;
        let mut dj = 0u32;
        let mut quiet = 0u64;
        match case {
            0 => {}
            1 => dj = 1,
            2 => speaking = 0x0000_0001_0000_0000,
            3 => {
                speaking = 1;
                quiet = 1;
            }
            4 => {
                speaking = 1;
                quiet = 0x0000_0001_0000_0000;
            }
            5 => {
                speaking = 0x8000_0000_0000_0000;
            }
            6 => {}
            _ => dj = 1,
        }
        let sed = if case % 2 == 0 {
            0x0000_0002_0000_0000 | 0x1234_5678u64
        } else {
            sx(DATA + 0x32000)
        };
        c.bus.write64(CFG_SPEAKING, speaking);
        c.bus.write64(CFG_SED, sed);
        c.bus.write32(START_SONG_OBJ + AUDIO_DJ_SPEECH, dj);
        c.g[A0][0] = sx(START_SONG_OBJ);
        c.g[A1][0] = quiet;
    }

    /// Branches: speech playing (64-bit answer canonical, negative and high-only) with quiet 0
    /// (retry monitor timer with the 64-bit RetrySwitchToNextSong callback), quiet 1 (no timer)
    /// and quiet high-only; not speaking with/without mDJSpeech (FadeOut with f12 = 2.0f);
    /// music event 18; random song; the two monitor timers with the 64-bit callbacks and the
    /// full 64-bit SED value in t1 (recorded by the fake). Returns 0/1.
    #[test]
    fn ssxaudio_start_next_song_boundary() {
        run_calls(typed_start_next_song, 0x0028_df18, 64, &fix_start_next_song);
    }

    wrapped!(typed_next_song_timer, a_ssxaudio_next_song_timer_callback);

    fn fix_next_song_timer(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, START_SONG_OBJ, 0x20 / 4);
        let v = match seed % 6 {
            0 => 0u64,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            3 => 0x8000_0000_0000_0000,
            4 => 0xffff_ffff_ffff_ffff,
            _ => r.next_u32() as u64,
        };
        c.bus.write64(CFG_START_NEXT, v);
        c.g[A0][0] = sx(START_SONG_OBJ);
    }

    /// Branches: none; one call to SwitchToNextSong(this, 1); the answer's whole 64-bit value
    /// decides the bool result (0, 1, high-only nonzero, negative nonzero, all ones).
    #[test]
    fn ssxaudio_next_song_timer_callback_boundary() {
        run_calls(
            typed_next_song_timer,
            0x0028_e068,
            CALL_SEEDS,
            &fix_next_song_timer,
        );
    }

    wrapped!(typed_post_music_request, a_ssxaudio_song_end_callback);

    fn fix_post_music_request(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, TRIG_OBJ.wrapping_add(0x518), 0x10 / 4);
        fill(c, r, TRIG_OBJ.wrapping_add(0x6270), 0x10 / 4);
        fill(c, r, CUE, 0x40 / 4);
        let case = seed % 8;
        let (song, status, data2): (u32, u64, u32) = match case {
            0 => (0, 0, 0),
            1 => (SONG, 0xffff_ffff_ffff_ffff, 0),
            2 => (SONG, 0x0000_0000_ffff_ffff, 0),
            3 => (SONG, 0, 0),
            4 => (SONG, 0, 1),
            5 => (SONG, 0xffff_ffff_ffff_fffe, 1),
            6 => (SONG, 0, 0xffff_ffff),
            _ => (SONG, 0x0000_0001_0000_0000, 1),
        };
        c.bus.write32(TRIG_OBJ + AUDIO_SONG_INSTANCE, song);
        c.bus.write32(CUE + MT_EVENT_DATA2, data2);
        let data1 = [0u32, 1, 0xdead_beef, r.next_u32()][((seed as usize) / 8) % 4];
        c.bus.write32(CUE + MT_EVENT_DATA1, data1);
        c.bus.write64(CFG_PATH_STATUS, status);
        c.g[A0][0] = sx(TRIG_OBJ);
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | CUE as u64;
    }

    /// Branches: no song (no getter call); path status full-64-bit `-1` (queues the request),
    /// noncanonical/low-`-1` not equal to `-1` (checks mData2); mData2 != 1 returns 0, mData2
    /// == 1 queues pending; writes pending before reading the request; returns 0/1.
    #[test]
    fn ssxaudio_song_end_callback_boundary() {
        run_calls(
            typed_post_music_request,
            0x0028_e088,
            48,
            &fix_post_music_request,
        );
    }
}
