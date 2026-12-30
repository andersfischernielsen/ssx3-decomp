//! `src/sound/bankmanager.cpp`, native (`docs/plans/single-loop.md`, cluster n20, list
//! `list-n20-sound-bankmanager-1`): the sound bank manager/monitor and SSXAudioSystem's music
//! state helpers.
//!
//! The banks, the bank manager, the audio system and the embedded music players stay in guest
//! RAM where register-level code still reads them, through named offsets below. Every guest
//! callee (other bank/music functions, libc `strcmp`/`strcpy`, the stream/vtable methods and the
//! bank monitor's timer) stays a call by address so the call logs match the register-level bodies.
//! `SndBankMan_GetBankBuffer` and the arithmetic wrappers pass on every register the old body
//! leaves set, including the bank stride left in `a1` by the multiply.
//!
//! `gcall_words` builds whole 64-bit argument registers for `SSXAudioSystem_RestartPeakMusic` and
//! `SSXAudioSystem_OnReplayBegin`: both load a 64-bit timer through `ldl`/`ldr` from `0x4a3648`
//! into `a2` and call `BankMonitor_AddTimer` with all eight argument registers.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, scratch registers
//! the old bodies leave behind (only the adapter writes `v0`/`f12` where the old body does), and
//! stale caller-saved argument registers a callee has already clobbered.

use crate::abi;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SOUND_SYS, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. -------------------------------------------------

const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp + 0x524`: the global sound manager (the audio system's `cBankManager`, `audio + 0x6c98`).
const SOUND_MAN_GLOBAL: u32 = 0x524;
/// `cSndPlayOpts::_vb$9cSoundSys` at `sound_manager + 0x1d8` (`audio + 0x6e70`,
/// [`SsxAudio::OPTS_VBASE`]): the `cSoundSys` it names, a typed word read through [`vbase`].
const SOUND_MAN_STREAM: u32 = 0x1d8;
/// `gp + 0x530`: the global music-event restart flag (read by `OnMusicPostEvent`).
const RESTART_FLAG_GLOBAL: u32 = 0x530;
/// One `SndBank` is `0x60` bytes.
const BANK_STRIDE: u32 = 0x60;

/// `SndBank` fields.
const BANK_STATE: u32 = 0x0;
const BANK_FIELD4: u32 = 0x4;
const BANK_KIND: u32 = 0x8;
const BANK_STREAM: u32 = 0xc;
const BANK_MEM: u32 = 0x10;
const BANK_SIZE: u32 = 0x14;
const BANK_NEXT: u32 = 0x18;
const BANK_PREV: u32 = 0x1c;
const BANK_NAME: u32 = 0x20;

/// The music base (`cMusicSys`, the music player's `this`); its first word is its
/// `_vb$10cStreamSys` ([`SsxAudio::MUSIC_SYS_VBASE`], a typed word read through [`vbase`]).
/// `AUDIO_MIXER_VT` is the music base's vptr (stays a guest word).
const AUDIO_PLAYER: u32 = 0x118;
const AUDIO_MIXER_VT: u32 = 0x5558;

/// The bank allocation tag string passed as `a0` to `MEM_AllocNamed128`.
const ALLOC_NAME: u32 = 0x0048_2998;
/// The 64-bit timer constant loaded (`ldl`/`ldr`) into `a2` for `BankMonitor_AddTimer`.
const TIMER_CONST: u32 = 0x004a_3648;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn lh(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// A `gp`-relative global word.
fn gp_word(c: &mut Cpu, off: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd(c, gp.wrapping_add(off))
}

/// Call `f` with eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`) and return `v0`
/// (32 bits; these callees return void / an ignored int).
fn gcall_words(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(&a))?.word())
}

/// `SndBankMan`'s array of banks (`cBankManager::mBank`, the bank manager's `this`).
fn bank_array(c: &mut Cpu, man: u32) -> u32 {
    read_audio_base(c, man, BANK_MANAGER, |a| a.bank_manager_bank)
}

/// The bank pointer for `bank` index: `banks + index * 0x60`.
fn bank_at(c: &mut Cpu, self_: u32, bank: u32) -> u32 {
    let base = bank_array(c, self_);
    base.wrapping_add(bank.wrapping_mul(BANK_STRIDE))
}

/// The `cStreamSys` the music base's `_vb$10cStreamSys` names (`audio + 0x118`); that
/// stream system's own first word is its `_vb$12cBankManager` (`vbase(c, stream)`).
fn music_stream_sys(c: &mut Cpu, audio: u32) -> u32 {
    audio_vbase(c, audio, SsxAudio::MUSIC_SYS_VBASE)
}

/// `cSoundSys::pManager` of the sound system at `sound_sys` (the monitor's virtual base).
fn sound_manager(c: &mut Cpu, sound_sys: u32) -> u32 {
    read_audio_base(c, sound_sys, SOUND_SYS, |a| a.sound_sys_manager)
}

// --- Bank methods. -----------------------------------------------------------------------------

/// `void SndBank_SetMemory(SndBank* this, u32 size, u32 extra, u32 tag)` (0x28b588): store
/// state 1, try the stream's virtual allocator for `extra`, record the allocation and allocate
/// the named memory block of the (possibly grown) size.
pub fn snd_bank_set_memory(c: &mut Cpu, this: u32, size: u32, extra: u32, tag: u32) -> R<()> {
    if size == 0 && extra == 0 {
        return Ok(());
    }
    let mut size = size;
    wr(c, this.wrapping_add(BANK_KIND), 1);
    if extra != 0 {
        let man = gp_word(c, SOUND_MAN_GLOBAL);
        let x = vbase(c, man.wrapping_add(SOUND_MAN_STREAM));
        let obj = sound_manager(c, x);
        let vt = rd(c, obj);
        let delta = lh(c, vt.wrapping_add(0x20));
        let func = rd(c, vt.wrapping_add(0x24));
        let ret = gcall(c, func, [obj.wrapping_add(delta), extra, obj, tag])?;
        if (ret as i32) >= 0 {
            wr(c, this.wrapping_add(BANK_STREAM), ret);
            wr(c, this.wrapping_add(BANK_KIND), 2);
        } else if ret == 0xffff_fffd {
            size = size.wrapping_add(extra);
        }
    }
    wr(c, this.wrapping_add(BANK_SIZE), size);
    let p = ssx3_game_mem::memstd::call_mem_alloc_named128(c, ALLOC_NAME, size, tag)?;
    wr(c, this.wrapping_add(BANK_MEM), p);
    Ok(())
}

/// `void SndBank_FreeMemory(SndBank* bank)` (0x28b650): unload the bank, stop its stream when
/// kind 2, free its memory block and clear the memory/kind fields.
pub fn snd_bank_free_memory(c: &mut Cpu, bank: u32) -> R<()> {
    ssx3_game_fe::menu_audio_lifetime_support::call_unload_bank_adapter(c, bank)?;
    let kind = rd(c, bank.wrapping_add(BANK_KIND));
    if kind == 0 {
        return Ok(());
    }
    if kind == 2 {
        let man = gp_word(c, SOUND_MAN_GLOBAL);
        let x = vbase(c, man.wrapping_add(SOUND_MAN_STREAM));
        let obj = sound_manager(c, x);
        let vt = rd(c, obj);
        let delta = lh(c, vt.wrapping_add(0x28));
        let func = rd(c, vt.wrapping_add(0x2c));
        let stream = rd(c, bank.wrapping_add(BANK_STREAM));
        gcall(c, func, [obj.wrapping_add(delta), stream, func, obj])?;
        wr(c, bank.wrapping_add(BANK_STREAM), 0xffff_ffff);
    }
    let mem = rd(c, bank.wrapping_add(BANK_MEM));
    ssx3_game_mem::block_alloc::call_free(c, mem)?;
    wr(c, bank.wrapping_add(BANK_KIND), 0);
    wr(c, bank.wrapping_add(BANK_MEM), 0);
    wr(c, bank.wrapping_add(BANK_SIZE), 0);
    Ok(())
}

/// `void SndBank_Link(SndBank* self, SndBank* other)` (0x28b6c8): splice `self` after `other`
/// in the doubly-linked list, then copy `other`'s data pointers when it has a block.
pub fn snd_bank_link(c: &mut Cpu, self_: u32, other: u32) {
    let next = rd(c, other.wrapping_add(BANK_NEXT));
    if next == 0 {
        wr(c, other.wrapping_add(BANK_NEXT), self_);
        wr(c, other.wrapping_add(BANK_PREV), self_);
        wr(c, self_.wrapping_add(BANK_NEXT), other);
        wr(c, self_.wrapping_add(BANK_PREV), other);
    } else {
        wr(c, self_.wrapping_add(BANK_NEXT), other);
        let prev = rd(c, other.wrapping_add(BANK_PREV));
        wr(c, self_.wrapping_add(BANK_PREV), prev);
        wr(c, other.wrapping_add(BANK_PREV), self_);
        let back = rd(c, self_.wrapping_add(BANK_PREV));
        wr(c, back.wrapping_add(BANK_NEXT), self_);
    }
    let data = rd(c, other.wrapping_add(BANK_KIND));
    if data != 0 {
        wr(c, self_.wrapping_add(BANK_KIND), data);
        let p10 = rd(c, other.wrapping_add(BANK_MEM));
        wr(c, self_.wrapping_add(BANK_MEM), p10);
        let p14 = rd(c, other.wrapping_add(BANK_SIZE));
        wr(c, self_.wrapping_add(BANK_SIZE), p14);
        let p0c = rd(c, other.wrapping_add(BANK_STREAM));
        wr(c, self_.wrapping_add(BANK_STREAM), p0c);
    }
}

/// `void SndBank_Unlink(SndBank* bank)` (0x28b730): unlink the bank and clear its link fields
/// (and data fields when it was linked at all).
pub fn snd_bank_unlink(c: &mut Cpu, bank: u32) {
    let next = rd(c, bank.wrapping_add(BANK_NEXT));
    if next == 0 {
        return;
    }
    let prev = rd(c, bank.wrapping_add(BANK_PREV));
    wr(c, bank.wrapping_add(BANK_STREAM), 0xffff_ffff);
    wr(c, bank.wrapping_add(BANK_MEM), 0);
    wr(c, bank.wrapping_add(BANK_SIZE), 0);
    wr(c, bank.wrapping_add(BANK_KIND), 0);
    if next != prev {
        wr(c, next.wrapping_add(BANK_PREV), prev);
        let p = rd(c, bank.wrapping_add(BANK_PREV));
        let n = rd(c, bank.wrapping_add(BANK_NEXT));
        wr(c, p.wrapping_add(BANK_NEXT), n);
    } else {
        wr(c, next.wrapping_add(BANK_NEXT), 0);
        let n = rd(c, bank.wrapping_add(BANK_NEXT));
        wr(c, n.wrapping_add(BANK_PREV), 0);
    }
    wr(c, bank.wrapping_add(BANK_NEXT), 0);
    wr(c, bank.wrapping_add(BANK_PREV), 0);
}

/// `void SndBank_LoadFromMemory(SndBank* bank, u32 ptr, u32 len)` (0x28b788).
pub fn snd_bank_load_from_memory(c: &mut Cpu, bank: u32, ptr: u32, len: u32) -> R<()> {
    call_snd_bank_unload_memory(c, bank)?;
    wr(c, bank.wrapping_add(BANK_SIZE), len);
    wr(c, bank.wrapping_add(BANK_MEM), ptr);
    ssx3_game_sys::snd::call_bank_add(c, bank.wrapping_add(4), ptr)?;
    wr(c, bank.wrapping_add(BANK_STATE), 1);
    Ok(())
}

/// `void SndBank_UnloadMemory(SndBank* self)` (0x28b7e0).
pub fn snd_bank_unload_memory(c: &mut Cpu, bank: u32) -> R<()> {
    wr(c, bank.wrapping_add(BANK_STATE), 0);
    let id = rd(c, bank.wrapping_add(BANK_FIELD4));
    if id != 0xffff_ffff {
        ssx3_game_sys::snd::call_bank_remove(c, id)?;
        wr(c, bank.wrapping_add(BANK_FIELD4), 0xffff_ffff);
        wr(c, bank.wrapping_add(BANK_SIZE), 0);
    } else {
        wr(c, bank.wrapping_add(BANK_SIZE), 0);
    }
    wr(c, bank.wrapping_add(BANK_MEM), 0);
    Ok(())
}

/// `bool SndBank_IsLoadedWithName(SndBank* self, char* name)` (0x28b830).
pub fn snd_bank_is_loaded_with_name(c: &mut Cpu, self_: u32, name: u32) -> R<u32> {
    if rd(c, self_.wrapping_add(BANK_STATE)) != 1 {
        return Ok(0);
    }
    let cmp = ssx3_game_libc::mem::call_strcmp(c, name, self_.wrapping_add(BANK_NAME))?;
    Ok(if cmp != 0 { 0 } else { 1 })
}

/// `void SndBank_Release(SndBank* bank)` (0x28b878).
pub fn snd_bank_release(c: &mut Cpu, bank: u32) -> R<()> {
    ssx3_game_fe::menu_audio_lifetime_support::call_unload_bank_adapter(c, bank)?;
    crate::asyncsys::call_snd_bank_unload_linked(c, bank)?;
    let kind = rd(c, bank.wrapping_add(BANK_KIND));
    wr(c, bank.wrapping_add(BANK_STATE), 2);
    if kind == 2 {
        let man = gp_word(c, SOUND_MAN_GLOBAL);
        let x = vbase(c, man.wrapping_add(SOUND_MAN_STREAM));
        let obj = sound_manager(c, x);
        let vt = rd(c, obj);
        let delta = lh(c, vt.wrapping_add(0x30));
        let func = rd(c, vt.wrapping_add(0x34));
        let stream = rd(c, bank.wrapping_add(BANK_STREAM));
        gcall(c, func, [obj.wrapping_add(delta), stream, obj])?;
    }
    Ok(())
}

// --- Bank manager wrappers. --------------------------------------------------------------------

/// `void SndBankMan_InitLoadRequest(void* req, u32 bank, u32 async, char* name)` (0x28b930).
pub fn snd_bank_man_init_load_request(
    c: &mut Cpu,
    req: u32,
    bank: u32,
    pending: u32,
    name: u32,
) -> R<()> {
    let man = gp_word(c, SOUND_MAN_GLOBAL);
    let x = vbase(c, man.wrapping_add(SOUND_MAN_STREAM));
    let obj = sound_manager(c, x);
    let vt = rd(c, obj);
    let delta = lh(c, vt.wrapping_add(0x38));
    let func = rd(c, vt.wrapping_add(0x3c));
    gcall(c, func, [obj.wrapping_add(delta), obj, pending, name])?;
    wr(c, req.wrapping_add(4), bank);
    wr(c, req.wrapping_add(0), if pending == 0 { 1 } else { 0 });
    ssx3_game_libc::mem::call_strcpy(c, req.wrapping_add(0x20), name)?;
    Ok(())
}

/// `void SndBankMan_LoadBankAsync(self, bank, name, id)` (0x28bd10).
pub fn snd_bank_man_load_bank_async(
    c: &mut Cpu,
    self_: u32,
    bank: u32,
    name: u32,
    id: u32,
) -> R<()> {
    let off = bank.wrapping_mul(BANK_STRIDE);
    let base = bank_array(c, self_);
    let ptr = base.wrapping_add(off);
    let loaded = call_snd_bank_is_loaded_with_name(c, ptr, name)?;
    if loaded != 0 {
        return Ok(());
    }
    crate::asyncsys_2::call_snd_load_queue_cancel_bank(c, self_, bank)?;
    let base = bank_array(c, self_);
    let ptr = base.wrapping_add(off);
    let mem = rd(c, ptr.wrapping_add(BANK_KIND));
    crate::asyncsys_2::call_snd_load_queue_push(c, self_, bank, name, mem, id)?;
    Ok(())
}

/// `void SndBankMan_SetBankMemory(self, bank, mem, flags, tag)` (0x28bda8).
pub fn snd_bank_man_set_bank_memory(
    c: &mut Cpu,
    self_: u32,
    bank: u32,
    mem: u32,
    flags: u32,
    tag: u32,
) -> R<()> {
    let ptr = bank_at(c, self_, bank);
    call_snd_bank_set_memory(c, ptr, mem, flags, tag)?;
    Ok(())
}

/// `void SndBankMan_FreeBankMemory(self, bank)` (0x28bde0).
pub fn snd_bank_man_free_bank_memory(c: &mut Cpu, self_: u32, bank: u32) -> R<()> {
    let _off = bank.wrapping_mul(BANK_STRIDE);
    let ptr = bank_at(c, self_, bank);
    call_snd_bank_free_memory(c, ptr)?;
    Ok(())
}

/// `void SndBankMan_UnloadMemoryBank(self, bank)` (0x28be90).
pub fn snd_bank_man_unload_memory_bank(c: &mut Cpu, self_: u32, bank: u32) -> R<()> {
    let _off = bank.wrapping_mul(BANK_STRIDE);
    let ptr = bank_at(c, self_, bank);
    call_snd_bank_unload_memory(c, ptr)?;
    Ok(())
}

/// `void SndBankMan_ReleaseBank(self, bank)` (0x28beb8).
pub fn snd_bank_man_release_bank(c: &mut Cpu, self_: u32, bank: u32) -> R<()> {
    let _off = bank.wrapping_mul(BANK_STRIDE);
    let ptr = bank_at(c, self_, bank);
    call_snd_bank_release(c, ptr)?;
    Ok(())
}

/// `void* SndBankMan_GetBankBuffer(self, bank, a2, a3)` (0x28bee0).
pub fn snd_bank_man_get_bank_buffer(
    c: &mut Cpu,
    self_: u32,
    bank: u32,
    a2: u32,
    a3: u32,
) -> R<u32> {
    let ptr = bank_at(c, self_, bank);
    crate::bankmanager_3::call_snd_bank_get_buffer(c, ptr, a2, a3)
}

/// `int SndBankMan_GetBankBufferSize(self, bank)` (0x28bf10).
pub fn snd_bank_man_get_bank_buffer_size(c: &mut Cpu, self_: u32, bank: u32) -> R<u32> {
    let _off = bank.wrapping_mul(BANK_STRIDE);
    let ptr = bank_at(c, self_, bank);
    crate::bankmanager_4::call_snd_bank_get_buffer_size(c, ptr)
}

/// `void SndBankMan_InitBankRequest(self, bank, a2, a3, t0, t1, t2)` (0x28bf38): forward to the
/// bank slot's `InitLoadRequest` with the arguments shifted up one lane.
pub fn snd_bank_man_init_bank_request(
    c: &mut Cpu,
    self_: u32,
    bank: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    _t1: u32,
    _t2: u32,
) -> R<()> {
    let ptr = bank_at(c, self_, bank);
    call_snd_bank_man_init_load_request(c, ptr, a2, a3, t0)?;
    Ok(())
}

// --- SSXAudioSystem music and replay helpers. --------------------------------------------------

/// `void SSXAudioSystem_PlayPeakTransitionMusic(self)` (0x28cd48).
pub fn ssx_audio_system_play_peak_transition_music(c: &mut Cpu, self_: u32) -> R<()> {
    let player = self_.wrapping_add(AUDIO_PLAYER);
    let vt = rd(c, self_.wrapping_add(AUDIO_MIXER_VT));
    let delta1 = lh(c, vt.wrapping_add(0x10));
    let this1 = player.wrapping_add(delta1);
    let gain = crate::audio_update::call_get_channel_gain_ptr(c, self_, 1, 0)?;
    let func1 = rd(c, vt.wrapping_add(0x14));
    gcall(c, func1, [this1, 0x004a_3628, 0x0c, gain, 1])?;
    crate::bankmonitor_3::call_music_player_set_song_tag(c, player, 0x191)?;
    let vt2 = rd(c, self_.wrapping_add(AUDIO_MIXER_VT));
    let delta2 = lh(c, vt2.wrapping_add(0x20));
    let func2 = rd(c, vt2.wrapping_add(0x24));
    gcall(c, func2, [player.wrapping_add(delta2), 1])?;
    crate::bankmonitor_4::call_music_player_path_cmd_a(c, player, 0x7f)?;
    Ok(())
}

/// `void SSXAudioSystem_UpdateMusicTier(self, int tier)` (0x28d5a0).
pub fn ssx_audio_system_update_music_tier(c: &mut Cpu, self_: u32, tier: u32) -> R<()> {
    if read_audio(c, self_, |a| a.transport_track) == 0x17 {
        return Ok(());
    }
    let tag =
        crate::bankmonitor_3::call_music_player_get_song_tag(c, self_.wrapping_add(AUDIO_PLAYER))?;
    let cat = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, tier)?;
    let target = if cat == 1 {
        0x65
    } else if (cat ^ 2) == 0 {
        0x66
    } else {
        0x67
    };
    if target != tag {
        crate::bankmanager_4::call_ssx_audio_system_play_music(c, self_, 0, 0, cat, 0)?;
    }
    Ok(())
}

/// `void SSXAudioSystem_ConfirmMusicTrigger(self, req, owner)` (0x28d740).
pub fn ssx_audio_system_confirm_music_trigger(
    c: &mut Cpu,
    self_: u32,
    req: u32,
    owner: u32,
) -> R<()> {
    if read_audio(c, self_, |a| a.next_rider_music_event) as u32 == req {
        return Ok(());
    }
    let field = read_audio(c, self_, |a| a.music_event_owner) as u32;
    let mut confirmed = false;
    if field != 0xffff_ffff {
        let obj = owner.wrapping_add(0x6c0);
        let vt = rd(c, obj);
        let delta = lh(c, vt.wrapping_add(0x38));
        let func = rd(c, vt.wrapping_add(0x3c));
        let ret = gcall(c, func, [obj.wrapping_add(delta), obj, owner])?;
        let now = read_audio(c, self_, |a| a.music_event_owner) as u32;
        confirmed = ret == now;
    }
    if !confirmed {
        return Ok(());
    }
    if read_audio(c, self_, |a| a.rider_music_event) as u32 != req {
        crate::bankmanager_5::call_ssxaudio_clear_music_trigger(c, self_, owner)?;
    } else {
        with_audio(c, self_, |a| a.next_rider_music_event = req as i32);
    }
    Ok(())
}

/// `bool SSXAudioSystem_IsGameMusicEnabled(self)` (0x28d960).
pub fn ssx_audio_system_is_game_music_enabled(c: &mut Cpu, self_: u32) -> u32 {
    let state = read_audio(c, self_, |a| a.radio_mode_id) as u32;
    if state < 2 || state == 3 { 1 } else { 0 }
}

/// `bool SSXAudioSystem_SetMusicState(self, int state)` (0x28def0): returns whether the new
/// state differs from the old one (whole 64-bit register comparison in the old body).
pub fn ssx_audio_system_set_music_state(c: &mut Cpu, self_: u32, state: u64) -> u32 {
    let old = with_audio(c, self_, |a| {
        let old = a.last_music_state as u32;
        a.last_music_state = state as u32 as i32;
        old
    });
    let diff = sx(old) ^ state;
    (diff > 0) as u32
}

/// `void SSXAudioSystem_EndScriptMusic(self)` (0x28e888).
pub fn ssx_audio_system_end_script_music(c: &mut Cpu, self_: u32) -> R<()> {
    if read_audio(c, self_, |a| a.in_transport) != 0 {
        crate::bankmanager_6::call_ssx_audio_system_handle_music_event(c, self_, 0x13, 1)?;
        with_audio(c, self_, |a| a.in_transport = 0);
    }
    Ok(())
}

/// `void SSXAudioSystem_RestartPeakMusic(self)` (0x28ef90).
pub fn ssx_audio_system_restart_peak_music(c: &mut Cpu, self_: u32) -> R<()> {
    with_audio(c, self_, |a| {
        a.bonus_line_queued = 0;
        a.pending_line_8492 = 0;
    });
    crate::bankmanager_5::call_ssx_audio_system_reset_music_state(c, self_)?;
    with_audio(c, self_, |a| a.first_time_on_peak = 0);
    crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, self_)?;
    let player = music_stream_sys(c, self_);
    let timer = c.ld(TIMER_CONST);
    let base = vbase(c, player);
    let a0 = sx(base.wrapping_add(0x1d8));
    gcall_words(c, BANK_MONITOR_ADD_TIMER, [a0, 0xa, timer, 0, 2, 1, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_OnReplayBegin(self)` (0x28f200).
pub fn ssx_audio_system_on_replay_begin(c: &mut Cpu, self_: u32) -> R<()> {
    let song_playing = with_audio(c, self_, |a| {
        a.replay_music_started = 0;
        a.replay_song_playing = 0;
        a.music_song_playing
    });
    let player = self_.wrapping_add(AUDIO_PLAYER);
    if song_playing != 0 {
        let tag = crate::bankmonitor_3::call_music_player_get_song_tag(c, player)?;
        if tag != 0xc9 {
            with_audio(c, self_, |a| a.replay_song_playing = 1);
            return Ok(());
        }
    }
    let enabled = call_ssx_audio_system_is_game_music_enabled(c, self_)?;
    if enabled == 0 {
        with_audio(c, self_, |a| a.replay_music_started = 1);
        return Ok(());
    }
    let tag = crate::bankmonitor_3::call_music_player_get_song_tag(c, player)?;
    let v = if tag != 0xc9 {
        music_stream_sys(c, self_)
    } else {
        with_audio(c, self_, |a| a.music_current_song_num = a.saved_song_num);
        music_stream_sys(c, self_)
    };
    let base = vbase(c, v);
    let timer = c.ld(TIMER_CONST);
    let a0 = sx(base.wrapping_add(0x1d8));
    gcall_words(c, BANK_MONITOR_ADD_TIMER, [a0, 0xa, timer, 0, 3, 1, 0, 0])?;
    with_audio(c, self_, |a| a.replay_music_started = 1);
    Ok(())
}

/// `void SSXAudioSystem_OnReplayEnd(self)` (0x28f2c0).
pub fn ssx_audio_system_on_replay_end(c: &mut Cpu, self_: u32) -> R<()> {
    if read_audio(c, self_, |a| a.replay_music_started) != 0 {
        ssx3_game_fe::menu_audio_control_support::call_stop_song_adapter(
            c,
            self_.wrapping_add(AUDIO_PLAYER),
        )?;
        with_audio(c, self_, |a| {
            a.replay_song_playing = 0;
            a.replay_music_started = 0;
        });
        return Ok(());
    }
    if read_audio(c, self_, |a| a.replay_song_playing) != 0 {
        let vt = rd(c, self_.wrapping_add(AUDIO_MIXER_VT));
        let delta = lh(c, vt.wrapping_add(0x20));
        let func = rd(c, vt.wrapping_add(0x24));
        let player = self_.wrapping_add(AUDIO_PLAYER);
        gcall(c, func, [player.wrapping_add(delta), 0x24, player])?;
    }
    with_audio(c, self_, |a| {
        a.replay_song_playing = 0;
        a.replay_music_started = 0;
    });
    Ok(())
}

/// `void SSXAudioSystem_OnMusicPostEvent(self, int event)` (0x28f328).
pub fn ssx_audio_system_on_music_post_event(c: &mut Cpu, self_: u32, event: u64) -> R<()> {
    let player = self_.wrapping_add(AUDIO_PLAYER);
    ssx3_game_fe::audio_update_support::call_post_event_adapter(c, player, event as u32)?;
    let tag = crate::bankmonitor_3::call_music_player_get_song_tag(c, player)?;
    if tag != 0xffff_ffff {
        return Ok(());
    }
    let rel = sx((event as u32).wrapping_sub(0xa));
    let restart = rel < 2;
    if !restart && event != 0x12 {
        return Ok(());
    }
    if gp_word(c, RESTART_FLAG_GLOBAL) != 1 {
        with_audio(c, self_, |a| a.music_song_playing = 0);
        return Ok(());
    }
    let vt = rd(c, self_.wrapping_add(AUDIO_MIXER_VT));
    let delta = lh(c, vt.wrapping_add(0x18));
    let func = rd(c, vt.wrapping_add(0x1c));
    gcall(c, func, [player.wrapping_add(delta), 8])?;
    with_audio(c, self_, |a| a.music_song_playing = 0);
    Ok(())
}

/// `void SSXAudioSystem_StopFEMusic(self)` (0x28f520).
pub fn ssx_audio_system_stop_fe_music(c: &mut Cpu, self_: u32) -> R<()> {
    let enabled = call_ssx_audio_system_is_game_music_enabled(c, self_)?;
    if enabled != 0 {
        ssx3_game_fe::menu_audio_control_support::call_stop_song_adapter(
            c,
            self_.wrapping_add(AUDIO_PLAYER),
        )?;
    }
    Ok(())
}

/// `void SSXAudioSystem_SetSelectedPeak(self, int id)` (0x28f558).
pub fn ssx_audio_system_set_selected_peak(c: &mut Cpu, self_: u32, id: u32) -> R<()> {
    with_audio(c, self_, |a| a.transport_track = id as i32);
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if iface == 0 {
        return Ok(());
    }
    let track = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let track_id = rd(c, track);
    let selected = read_audio(c, self_, |a| a.transport_track) as u32;
    if track_id == selected {
        call_ssx_audio_system_restart_peak_music(c, self_)?;
    }
    Ok(())
}

/// `void SSXAudioSystem_OnEventSelectExit(self, int resume)` (0x28f678).
pub fn ssx_audio_system_on_event_select_exit(c: &mut Cpu, self_: u32, resume: u32) -> R<()> {
    let mut resumed = false;
    if read_audio(c, self_, |a| a.paused_sfx_for_map_screen) != 0 {
        ssx3_game_fe::menu_audio_support::call_resume_sfx_adapter(c, self_)?;
        with_audio(c, self_, |a| a.paused_sfx_for_map_screen = 0);
        resumed = true;
    }
    let field = read_audio(c, self_, |a| a.loading_loop_handle) as u32;
    if (field as i32) < 0 {
        return Ok(());
    }
    c.f[12] = 0x3f80_0000;
    if resumed {
        ssx3_game_fe::festateloadscreen::call_ssx_audio_system_stop_loading_screen_loop_adapter(
            c, self_, c.f[12],
        )?;
    } else {
        ssx3_game_fe::festateloadscreen::call_ssx_audio_system_stop_loading_screen_loop_adapter(
            c, self_, c.f[12],
        )?;
    }
    if resume == 0 {
        return Ok(());
    }
    let group5 = crate::bankmanager_2::call_ssx_audio_system_is_track_group5(c, self_)?;
    if group5 == 0 {
        return Ok(());
    }
    crate::bankmanager_4::call_ssx_audio_system_play_music(c, self_, 0, 0, 0xffff_ffff, 0)?;
    Ok(())
}

/// `void SSXAudioSystem_UnloadLoadingScreenBank(self)` (0x28f730).
pub fn ssx_audio_system_unload_loading_screen_bank(c: &mut Cpu, self_: u32) -> R<()> {
    ssx3_game_fe::festateloadscreen::call_ssx_audio_system_stop_loading_screen_loop_adapter(
        c, self_, 0,
    )?;
    let player = music_stream_sys(c, self_);
    let bank_man = vbase(c, player);
    ssx3_game_fe::menu_audio_control_support::call_unload_bank_adapter(c, bank_man, 0)?;
    Ok(())
}

// --- Register adapters (the override table). ---------------------------------------------------

fn a_snd_bank_set_memory(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, size, extra, tag) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    if snd_bank_set_memory(c, this, size, extra, tag).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_free_memory(c: &mut Cpu) {
    adapt(c, e_snd_bank_free_memory)
}

fn e_snd_bank_free_memory(c: &mut Cpu, a: &Args) -> Done {
    let bank = a.w(0);
    snd_bank_free_memory(c, bank)?;
    Ok(Out::VOID)
}

fn a_snd_bank_link(c: &mut Cpu) {
    let (self_, other) = (abi::arg(c, 0), abi::arg(c, 1));
    snd_bank_link(c, self_, other);
    abi::ret(c);
}

fn a_snd_bank_unlink(c: &mut Cpu) {
    adapt(c, e_snd_bank_unlink)
}

fn e_snd_bank_unlink(c: &mut Cpu, a: &Args) -> Done {
    let bank = a.w(0);
    snd_bank_unlink(c, bank);
    Ok(Out::VOID)
}

fn a_snd_bank_load_from_memory(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (bank, ptr, len) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    if snd_bank_load_from_memory(c, bank, ptr, len).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_unload_memory(c: &mut Cpu) {
    adapt(c, e_snd_bank_unload_memory)
}

fn e_snd_bank_unload_memory(c: &mut Cpu, a: &Args) -> Done {
    let bank = a.w(0);
    snd_bank_unload_memory(c, bank)?;
    Ok(Out::VOID)
}

fn a_snd_bank_is_loaded_with_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, name) = (abi::arg(c, 0), abi::arg(c, 1));
    if let Ok(v) = snd_bank_is_loaded_with_name(c, self_, name) {
        c.g[RA][0] = ra;
        abi::set_ret(c, v);
        abi::ret(c);
    }
}

fn a_snd_bank_release(c: &mut Cpu) {
    adapt(c, e_snd_bank_release)
}

fn e_snd_bank_release(c: &mut Cpu, a: &Args) -> Done {
    let bank = a.w(0);
    snd_bank_release(c, bank)?;
    Ok(Out::VOID)
}

fn a_snd_bank_man_init_load_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (req, bank, pending, name) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    if snd_bank_man_init_load_request(c, req, bank, pending, name).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_man_load_bank_async(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank, name, id) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    if snd_bank_man_load_bank_async(c, self_, bank, name, id).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_man_set_bank_memory(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank, mem, flags) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    let tag = abi::arg(c, 4);
    if snd_bank_man_set_bank_memory(c, self_, bank, mem, flags, tag).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_man_free_bank_memory(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank) = (abi::arg(c, 0), abi::arg(c, 1));
    if snd_bank_man_free_bank_memory(c, self_, bank).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_man_unload_memory_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank) = (abi::arg(c, 0), abi::arg(c, 1));
    if snd_bank_man_unload_memory_bank(c, self_, bank).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_man_release_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank) = (abi::arg(c, 0), abi::arg(c, 1));
    if snd_bank_man_release_bank(c, self_, bank).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_snd_bank_man_get_bank_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    if let Ok(v) = snd_bank_man_get_bank_buffer(c, self_, bank, a2, a3) {
        c.g[RA][0] = ra;
        abi::set_ret(c, v);
        abi::ret(c);
    }
}

fn a_snd_bank_man_get_bank_buffer_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank) = (abi::arg(c, 0), abi::arg(c, 1));
    if let Ok(v) = snd_bank_man_get_bank_buffer_size(c, self_, bank) {
        c.g[RA][0] = ra;
        abi::set_ret(c, v);
        abi::ret(c);
    }
}

fn a_snd_bank_man_init_bank_request(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, bank, a2, a3) = (
        abi::arg(c, 0),
        abi::arg(c, 1),
        abi::arg(c, 2),
        abi::arg(c, 3),
    );
    let (t0, t1, t2) = (abi::arg(c, 4), abi::arg(c, 5), abi::arg(c, 6));
    if snd_bank_man_init_bank_request(c, self_, bank, a2, a3, t0, t1, t2).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_ssx_audio_system_play_peak_transition_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_play_peak_transition_music)
}

fn e_ssx_audio_system_play_peak_transition_music(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    ssx_audio_system_play_peak_transition_music(c, self_)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_music_tier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, tier) = (abi::arg(c, 0), abi::arg(c, 1));
    if ssx_audio_system_update_music_tier(c, self_, tier).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_ssx_audio_system_confirm_music_trigger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, req, owner) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    if ssx_audio_system_confirm_music_trigger(c, self_, req, owner).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_ssx_audio_system_is_game_music_enabled(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_is_game_music_enabled)
}

fn e_ssx_audio_system_is_game_music_enabled(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    Ok(Out::word(ssx_audio_system_is_game_music_enabled(c, self_)))
}

fn a_ssx_audio_system_set_music_state(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_set_music_state)
}

fn e_ssx_audio_system_set_music_state(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    let state = a.d(1);
    Ok(Out::word(ssx_audio_system_set_music_state(c, self_, state)))
}

fn a_ssx_audio_system_end_script_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_end_script_music)
}

fn e_ssx_audio_system_end_script_music(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    ssx_audio_system_end_script_music(c, self_)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_restart_peak_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_restart_peak_music)
}

fn e_ssx_audio_system_restart_peak_music(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    ssx_audio_system_restart_peak_music(c, self_)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_on_replay_begin(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_replay_begin)
}

fn e_ssx_audio_system_on_replay_begin(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    ssx_audio_system_on_replay_begin(c, self_)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_on_replay_end(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_replay_end)
}

fn e_ssx_audio_system_on_replay_end(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    ssx_audio_system_on_replay_end(c, self_)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_on_music_post_event(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_on_music_post_event)
}

fn e_ssx_audio_system_on_music_post_event(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    let event = a.d(1);
    ssx_audio_system_on_music_post_event(c, self_, event)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_stop_fe_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_stop_fe_music)
}

fn e_ssx_audio_system_stop_fe_music(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    ssx_audio_system_stop_fe_music(c, self_)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_set_selected_peak(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, id) = (abi::arg(c, 0), abi::arg(c, 1));
    if ssx_audio_system_set_selected_peak(c, self_, id).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_ssx_audio_system_on_event_select_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, resume) = (abi::arg(c, 0), abi::arg(c, 1));
    if ssx_audio_system_on_event_select_exit(c, self_, resume).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_ssx_audio_system_unload_loading_screen_bank(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_unload_loading_screen_bank)
}

fn e_ssx_audio_system_unload_loading_screen_bank(c: &mut Cpu, a: &Args) -> Done {
    let self_ = a.w(0);
    ssx_audio_system_unload_loading_screen_bank(c, self_)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SndBank_SetMemory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_set_memory(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_set_memory)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let (this, size, extra, tag) = (x0, x1, x2, x3);
        if snd_bank_set_memory(c, this, size, extra, tag).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_Link called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_link(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b6c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_link)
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
        let (self_, other) = (x0, x1);
        snd_bank_link(c, self_, other);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_Unlink called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_unlink(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b730;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_unlink)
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
        let bank = x0;
        snd_bank_unlink(c, bank);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBankMan_FreeBankMemory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_free_bank_memory(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028bde0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_free_bank_memory)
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
        let (self_, bank) = (x0, x1);
        if snd_bank_man_free_bank_memory(c, self_, bank).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_IsGameMusicEnabled called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_is_game_music_enabled(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d960;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_is_game_music_enabled)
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
        let self_ = x0;
        let v = ssx_audio_system_is_game_music_enabled(c, self_);
        abi::set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_RestartPeakMusic called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_restart_peak_music(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028ef90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_restart_peak_music)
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
        let self_ = x0;
        if ssx_audio_system_restart_peak_music(c, self_).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_FreeMemory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_free_memory(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b650;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_free_memory)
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
        let bank = x0;
        if snd_bank_free_memory(c, bank).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_LoadFromMemory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_load_from_memory(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_load_from_memory)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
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
        let (bank, ptr, len) = (x0, x1, x2);
        if snd_bank_load_from_memory(c, bank, ptr, len).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_IsLoadedWithName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_is_loaded_with_name(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b830;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_is_loaded_with_name)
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
        let (self_, name) = (x0, x1);
        if let Ok(v) = snd_bank_is_loaded_with_name(c, self_, name) {
            c.g[RA][0] = ra;
            abi::set_ret(c, v);
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBankMan_LoadBankAsync called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_load_bank_async(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028bd10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_load_bank_async)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let (self_, bank, name, id) = (x0, x1, x2, x3);
        if snd_bank_man_load_bank_async(c, self_, bank, name, id).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBankMan_UnloadMemoryBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_unload_memory_bank(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028be90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_unload_memory_bank)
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
        let (self_, bank) = (x0, x1);
        if snd_bank_man_unload_memory_bank(c, self_, bank).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_UpdateMusicTier called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_update_music_tier(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d5a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_update_music_tier)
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
        let (self_, tier) = (x0, x1);
        if ssx_audio_system_update_music_tier(c, self_, tier).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ConfirmMusicTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_confirm_music_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d740;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_confirm_music_trigger)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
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
        let (self_, req, owner) = (x0, x1, x2);
        if ssx_audio_system_confirm_music_trigger(c, self_, req, owner).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetMusicState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_music_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028def0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_music_state)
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
        let self_ = x0;
        let state = ssx3_ee_rt::cpu::sx(x1);
        let v = ssx_audio_system_set_music_state(c, self_, state);
        abi::set_ret(c, v);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_EndScriptMusic called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_end_script_music(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028e888;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_end_script_music)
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
        let self_ = x0;
        if ssx_audio_system_end_script_music(c, self_).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_UnloadLoadingScreenBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_unload_loading_screen_bank(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028f730;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_unload_loading_screen_bank)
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
        let self_ = x0;
        if ssx_audio_system_unload_loading_screen_bank(c, self_).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_UnloadMemory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_unload_memory(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b7e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_unload_memory)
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
        let bank = x0;
        if snd_bank_unload_memory(c, bank).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_Release called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_release(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b878;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_release)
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
        let bank = x0;
        if snd_bank_release(c, bank).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBankMan_InitLoadRequest called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_init_load_request(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_init_load_request)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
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
        let (req, bank, pending, name) = (x0, x1, x2, x3);
        if snd_bank_man_init_load_request(c, req, bank, pending, name).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_b588, a_snd_bank_set_memory, "SndBank_SetMemory"),
    (0x0028_b650, a_snd_bank_free_memory, "SndBank_FreeMemory"),
    (0x0028_b6c8, a_snd_bank_link, "SndBank_Link"),
    (0x0028_b730, a_snd_bank_unlink, "SndBank_Unlink"),
    (
        0x0028_b788,
        a_snd_bank_load_from_memory,
        "SndBank_LoadFromMemory",
    ),
    (
        0x0028_b7e0,
        a_snd_bank_unload_memory,
        "SndBank_UnloadMemory",
    ),
    (
        0x0028_b830,
        a_snd_bank_is_loaded_with_name,
        "SndBank_IsLoadedWithName",
    ),
    (0x0028_b878, a_snd_bank_release, "SndBank_Release"),
    (
        0x0028_b930,
        a_snd_bank_man_init_load_request,
        "SndBankMan_InitLoadRequest",
    ),
    (
        0x0028_bd10,
        a_snd_bank_man_load_bank_async,
        "SndBankMan_LoadBankAsync",
    ),
    (
        0x0028_bda8,
        a_snd_bank_man_set_bank_memory,
        "SndBankMan_SetBankMemory",
    ),
    (
        0x0028_bde0,
        a_snd_bank_man_free_bank_memory,
        "SndBankMan_FreeBankMemory",
    ),
    (
        0x0028_be90,
        a_snd_bank_man_unload_memory_bank,
        "SndBankMan_UnloadMemoryBank",
    ),
    (
        0x0028_beb8,
        a_snd_bank_man_release_bank,
        "SndBankMan_ReleaseBank",
    ),
    (
        0x0028_bee0,
        a_snd_bank_man_get_bank_buffer,
        "SndBankMan_GetBankBuffer",
    ),
    (
        0x0028_bf10,
        a_snd_bank_man_get_bank_buffer_size,
        "SndBankMan_GetBankBufferSize",
    ),
    (
        0x0028_bf38,
        a_snd_bank_man_init_bank_request,
        "SndBankMan_InitBankRequest",
    ),
    (
        0x0028_cd48,
        a_ssx_audio_system_play_peak_transition_music,
        "SSXAudioSystem_PlayPeakTransitionMusic",
    ),
    (
        0x0028_d5a0,
        a_ssx_audio_system_update_music_tier,
        "SSXAudioSystem_UpdateMusicTier",
    ),
    (
        0x0028_d740,
        a_ssx_audio_system_confirm_music_trigger,
        "SSXAudioSystem_ConfirmMusicTrigger",
    ),
    (
        0x0028_d960,
        a_ssx_audio_system_is_game_music_enabled,
        "SSXAudioSystem_IsGameMusicEnabled",
    ),
    (
        0x0028_def0,
        a_ssx_audio_system_set_music_state,
        "SSXAudioSystem_SetMusicState",
    ),
    (
        0x0028_e888,
        a_ssx_audio_system_end_script_music,
        "SSXAudioSystem_EndScriptMusic",
    ),
    (
        0x0028_ef90,
        a_ssx_audio_system_restart_peak_music,
        "SSXAudioSystem_RestartPeakMusic",
    ),
    (
        0x0028_f200,
        a_ssx_audio_system_on_replay_begin,
        "SSXAudioSystem_OnReplayBegin",
    ),
    (
        0x0028_f2c0,
        a_ssx_audio_system_on_replay_end,
        "SSXAudioSystem_OnReplayEnd",
    ),
    (
        0x0028_f328,
        a_ssx_audio_system_on_music_post_event,
        "SSXAudioSystem_OnMusicPostEvent",
    ),
    (
        0x0028_f520,
        a_ssx_audio_system_stop_fe_music,
        "SSXAudioSystem_StopFEMusic",
    ),
    (
        0x0028_f558,
        a_ssx_audio_system_set_selected_peak,
        "SSXAudioSystem_SetSelectedPeak",
    ),
    (
        0x0028_f678,
        a_ssx_audio_system_on_event_select_exit,
        "SSXAudioSystem_OnEventSelectExit",
    ),
    (
        0x0028_f730,
        a_ssx_audio_system_unload_loading_screen_bank,
        "SSXAudioSystem_UnloadLoadingScreenBank",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through `fakes::boundary`
// (or `boundary_mapped` with `kernel_map` for the leaf functions that make
// no guest calls). The fakes are hooked into the callees' override slots and
// read their answers from a script in the fixture area.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// `SndBankMan`'s array of banks (`self + 0xacc`).
    const MAN_BANKS: u32 = 0xacc;
    /// `SSXAudioSystem` fields (raw offsets of the fixtures).
    const AUDIO_REPLAY_SAVED_TAG: u32 = 0x508;
    const AUDIO_FLAG530: u32 = 0x530;
    const AUDIO_577C: u32 = 0x577c;
    const AUDIO_578C: u32 = 0x578c;
    const AUDIO_SFX_HANDLE: u32 = 0x6088;
    const AUDIO_MUSIC_ENABLED: u32 = 0x608c;
    const AUDIO_TRIGGER_PREV: u32 = 0x623c;
    const AUDIO_TRIGGER_CUR: u32 = 0x6240;
    const AUDIO_SCRIPT_MUSIC: u32 = 0x6254;
    const AUDIO_6258: u32 = 0x6258;
    const AUDIO_PEAK_TRACK: u32 = 0x6284;
    const AUDIO_REPLAY_PLAYING: u32 = 0x6294;
    const AUDIO_REPLAY_PENDING: u32 = 0x6298;
    const AUDIO_MUSIC_STATE: u32 = 0x629c;
    const AUDIO_TRIGGER_FIELD: u32 = 0x62a0;
    const AUDIO_62A8: u32 = 0x62a8;
    const AUDIO_62AC: u32 = 0x62ac;

    /// The gate word of the fakes (the real bodies run while it is off).
    const GATE: u32 = DATA + 0x2120;
    const MAGIC: u32 = 0x5e20_0003;

    /// The fixture area, below the script area, inside `DATA+0x10000..DATA+0x40000`.
    const FIX: u32 = DATA + 0x1_0000;
    const SCRIPT: u32 = DATA + 0x3_0000;
    const SCRIPT_STEP: u32 = 0x60;
    const SCRIPT_CUR: u32 = 0x50;

    /// The shared fake answer sequence per callee. Some fixtures rely on
    /// these answers to choose branches.
    const ID_VCALL: u32 = 0;
    const ID_MEM_ALLOC: u32 = 1;
    const ID_MEM_FREE: u32 = 2;
    const ID_BANK_UNLOAD: u32 = 3;
    const ID_BANK_UNLOAD_LINKED: u32 = 4;
    const ID_BANK_ADD: u32 = 5;
    const ID_BANK_REMOVE: u32 = 6;
    const ID_STRCMP: u32 = 7;
    const ID_QUEUE_CANCEL: u32 = 8;
    const ID_QUEUE_PUSH: u32 = 9;
    const ID_GET_BUFFER: u32 = 10;
    const ID_GET_BUFFER_SIZE: u32 = 11;
    const ID_GET_GAIN: u32 = 12;
    const ID_SET_SONG_TAG: u32 = 13;
    const ID_PATH_CMD: u32 = 14;
    const ID_GET_SONG_TAG: u32 = 15;
    const ID_TRACK_CATEGORY: u32 = 16;
    const ID_PLAY_MUSIC: u32 = 17;
    const ID_CLEAR_TRIGGER: u32 = 18;
    const ID_HANDLE_EVENT: u32 = 19;
    const ID_RESET_MUSIC: u32 = 20;
    const ID_SELECT_SONG: u32 = 21;
    const ID_ADD_TIMER: u32 = 22;
    const ID_STOP_SONG: u32 = 23;
    const ID_POST_EVENT: u32 = 24;
    const ID_STOP_LOADING: u32 = 25;
    const ID_RESUME_SFX: u32 = 26;
    const ID_IS_GROUP5: u32 = 27;
    const ID_UNLOAD_BANK: u32 = 28;
    const ID_GET_BE: u32 = 29;
    const ID_GET_IFACE: u32 = 30;
    const ID_GET_TRACK: u32 = 31;
    const ID_STRCPY: u32 = 32;
    const ID_BANK_FREE_MEMORY: u32 = 33;
    const ID_BANK_UNLOAD_MEMORY: u32 = 34;
    const ID_BANK_RELEASE: u32 = 35;
    const ID_BANK_SET_MEMORY: u32 = 36;
    const ID_INIT_LOAD_REQUEST: u32 = 37;
    const ID_IS_MUSIC_ENABLED: u32 = 38;
    const ID_RESTART_PEAK: u32 = 39;
    const ID_BANK_IS_LOADED: u32 = 40;

    /// A real function address whose override slot is hooked as the common
    /// virtual-method stand-in (`0x28cd48` is `SSXAudioSystem_PlayPeakTransitionMusic`).
    const DUMMY_TARGET: u32 = 0x0028_cd48;

    /// Fixture object addresses.
    const SELF: u32 = FIX + 0x1000;
    const VT: u32 = FIX + 0x8000;
    const BANKS: u32 = FIX + 0x9000;
    const REQ: u32 = FIX + 0xa000;
    const OWNER: u32 = FIX + 0xa200;
    const VT_OWNER: u32 = FIX + 0xb000;
    const TRACK: u32 = FIX + 0xc000;
    const BANK: u32 = FIX + 0x12_000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn set_args(c: &mut Cpu, args: &[u32]) {
        for i in 0..8 {
            c.g[4 + i][0] = 0;
        }
        for (i, &v) in args.iter().enumerate() {
            c.g[4 + i][0] = sx(v);
        }
    }

    fn script(c: &mut Cpu, id: u32, answers: &[u32]) {
        let base = SCRIPT + SCRIPT_STEP * id;
        let last = answers.last().copied().unwrap_or(0);
        for i in 0..16u32 {
            let a = answers.get(i as usize).copied().unwrap_or(last);
            put32(c, base + 4 * i, a);
        }
        put32(c, base + SCRIPT_CUR, 0);
    }

    fn next_answer(c: &mut Cpu, id: u32) -> u32 {
        let base = SCRIPT + SCRIPT_STEP * id;
        let cur = c.bus.read32(base + SCRIPT_CUR);
        let a = c.bus.read32(base + (cur & 15) * 4);
        put32(c, base + SCRIPT_CUR, cur.wrapping_add(1));
        a
    }

    macro_rules! fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $id:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        fakes::fall_back(c);
                        return;
                    }
                    let v = next_answer(c, $id);
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
                        c.g[r][0] = 0;
                    }
                    c.g[V0][0] = sx(v);
                    c.pc = c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    fakes::hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                put32(c, GATE, MAGIC);
            }
        };
    }

    fakes! {
        fake_vcall s07 OVERRIDE_0028CD48 f_0028cd48__generated ID_VCALL;
        fake_mem_alloc s06 OVERRIDE_00252FA0 f_00252fa0__generated ID_MEM_ALLOC;
        fake_mem_free s06 OVERRIDE_002523A8 f_002523a8__generated ID_MEM_FREE;
        fake_bank_unload s07 OVERRIDE_0028B528 f_0028b528__generated ID_BANK_UNLOAD;
        fake_bank_unload_linked s07 OVERRIDE_0028B2D0 f_0028b2d0__generated ID_BANK_UNLOAD_LINKED;
        fake_bank_add s13 OVERRIDE_003B6098 f_003b6098__generated ID_BANK_ADD;
        fake_bank_remove s13 OVERRIDE_003B6300 f_003b6300__generated ID_BANK_REMOVE;
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated ID_STRCMP;
        fake_queue_cancel s07 OVERRIDE_0028A728 f_0028a728__generated ID_QUEUE_CANCEL;
        fake_queue_push s07 OVERRIDE_0028A558 f_0028a558__generated ID_QUEUE_PUSH;
        fake_get_buffer s07 OVERRIDE_0028B8D8 f_0028b8d8__generated ID_GET_BUFFER;
        fake_get_buffer_size s07 OVERRIDE_0028B928 f_0028b928__generated ID_GET_BUFFER_SIZE;
        fake_get_gain s07 OVERRIDE_00287968 f_00287968__generated ID_GET_GAIN;
        fake_set_song_tag s08 OVERRIDE_002B49C0 f_002b49c0__generated ID_SET_SONG_TAG;
        fake_path_cmd s08 OVERRIDE_002B3C28 f_002b3c28__generated ID_PATH_CMD;
        fake_get_song_tag s08 OVERRIDE_002B49E0 f_002b49e0__generated ID_GET_SONG_TAG;
        fake_track_category s08 OVERRIDE_002A1E20 f_002a1e20__generated ID_TRACK_CATEGORY;
        fake_play_music s07 OVERRIDE_0028CF98 f_0028cf98__generated ID_PLAY_MUSIC;
        fake_clear_trigger s07 OVERRIDE_0028D7D8 f_0028d7d8__generated ID_CLEAR_TRIGGER;
        fake_handle_music_event s07 OVERRIDE_0028E8C0 f_0028e8c0__generated ID_HANDLE_EVENT;
        fake_reset_music_state s07 OVERRIDE_0028DF08 f_0028df08__generated ID_RESET_MUSIC;
        fake_select_random_song s07 OVERRIDE_0028D488 f_0028d488__generated ID_SELECT_SONG;
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated ID_ADD_TIMER;
        fake_stop_song s08 OVERRIDE_002B3AC0 f_002b3ac0__generated ID_STOP_SONG;
        fake_post_event s08 OVERRIDE_002B3B88 f_002b3b88__generated ID_POST_EVENT;
        fake_stop_loading_loop s07 OVERRIDE_0028FA98 f_0028fa98__generated ID_STOP_LOADING;
        fake_resume_sfx s08 OVERRIDE_0029CE70 f_0029ce70__generated ID_RESUME_SFX;
        fake_is_group5 s08 OVERRIDE_002A3F90 f_002a3f90__generated ID_IS_GROUP5;
        fake_unload_bank s07 OVERRIDE_0028BCE8 f_0028bce8__generated ID_UNLOAD_BANK;
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated ID_GET_BE;
        fake_get_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated ID_GET_IFACE;
        fake_get_track s01 OVERRIDE_00144BC0 f_00144bc0__generated ID_GET_TRACK;
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated ID_STRCPY;
        fake_bank_free_memory s07 OVERRIDE_0028B650 f_0028b650__generated ID_BANK_FREE_MEMORY;
        fake_bank_unload_memory s07 OVERRIDE_0028B7E0 f_0028b7e0__generated ID_BANK_UNLOAD_MEMORY;
        fake_bank_release s07 OVERRIDE_0028B878 f_0028b878__generated ID_BANK_RELEASE;
        fake_bank_set_memory s07 OVERRIDE_0028B588 f_0028b588__generated ID_BANK_SET_MEMORY;
        fake_init_load_request s07 OVERRIDE_0028B930 f_0028b930__generated ID_INIT_LOAD_REQUEST;
        fake_is_music_enabled s07 OVERRIDE_0028D960 f_0028d960__generated ID_IS_MUSIC_ENABLED;
        fake_restart_peak s07 OVERRIDE_0028EF90 f_0028ef90__generated ID_RESTART_PEAK;
        fake_bank_is_loaded s07 OVERRIDE_0028B830 f_0028b830__generated ID_BANK_IS_LOADED;
    }

    fn mach(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64, 0);
        arm(c);
        r
    }

    /// Build the `gp+0x524` chain `man -> x -> obj -> vt` and set slot `off`/`off+4`
    /// of `vt` to `DUMMY_TARGET`; returns `obj`.
    fn sound_chain(c: &mut Cpu, vt: u32, delta_off: u32, func_off: u32, delta: u32) -> u32 {
        let man = FIX + 0x1000;
        let x = FIX + 0x1020;
        let obj = FIX + 0x1040;
        put32(c, GAME_GP + SOUND_MAN_GLOBAL, man);
        put32(c, man + SOUND_MAN_STREAM, x);
        put32(c, x, obj);
        put32(c, obj, vt);
        put16(c, vt + delta_off, delta as u16);
        put32(c, vt + func_off, DUMMY_TARGET);
        obj
    }

    /// The `cSndPlayOpts::_vb$9cSoundSys` word of `sound_chain`'s manager.
    const MAN_OPTS_VBASE: u32 = FIX + 0x1000 + SOUND_MAN_STREAM;

    /// On about half the seeds the vbase words the function reads become typed objects, after
    /// the fixture's raw writes (the harness releases them before the old body runs).
    fn adopt_on(c: &mut Cpu, adopt: bool, words: &[u32]) {
        if adopt {
            for &w in words {
                ssx3_game_base::vbase::adopt_vbase(c, w);
            }
        }
    }

    /// Branches: early return (size=0, extra=0); extra=0 skips the vtable allocator; the
    /// allocator succeeding (two rets), failing at -3 (grows the size) and failing otherwise;
    /// and the second `MEM_AllocNamed128` answer stored at `+0x10`.
    #[test]
    fn snd_bank_set_memory_boundary() {
        fakes::boundary(a_snd_bank_set_memory, 48, &|c, seed| {
            c.pc = 0x0028_b588;
            let mut r = mach(c, seed);
            let bank = BANK;
            fill(c, &mut r, bank, 0x18);
            let mut size = r.next_u32();
            let mut extra = r.next_u32();
            let tag = r.next_u32();
            match seed % 8 {
                0 => {
                    size = 0;
                    extra = 0;
                }
                1 => {
                    extra = extra.max(1);
                    script(c, ID_VCALL, &[0]);
                }
                2 => {
                    extra = extra.max(1);
                    script(c, ID_VCALL, &[0x1234_5678]);
                }
                3 => {
                    extra = extra.max(1);
                    script(c, ID_VCALL, &[0xffff_fffd]);
                }
                4 | 5 => {
                    extra = extra.max(1);
                    script(c, ID_VCALL, &[0xffff_fffe]);
                }
                _ => {
                    extra = 0;
                    size = size.max(1);
                }
            }
            script(c, ID_MEM_ALLOC, &[FIX + 0x0c00]);
            sound_chain(c, VT, 0x20, 0x24, (r.next_u32() % 16) * 4);
            adopt_on(c, seed / 8 % 2 == 1, &[MAN_OPTS_VBASE]);
            set_args(c, &[bank, size, extra, tag]);
        });
    }

    /// Branches: kind 0 (unload only), kind 2 (unload + stream stop + memory free),
    /// another kind (unload + memory free).
    #[test]
    fn snd_bank_free_memory_boundary() {
        fakes::boundary(a_snd_bank_free_memory, 40, &|c, seed| {
            c.pc = 0x0028_b650;
            let mut r = mach(c, seed);
            let bank = BANK;
            fill(c, &mut r, bank, 0x18);
            sound_chain(c, VT, 0x28, 0x2c, (r.next_u32() % 16) * 4);
            script(c, ID_VCALL, &[0]);
            put32(c, bank + BANK_MEM, FIX + 0x0c00);
            put32(c, bank + BANK_STREAM, r.next_u32());
            let kind = match seed % 4 {
                0 => 0,
                1 => 2,
                2 => 1,
                _ => 3,
            };
            put32(c, bank + BANK_KIND, kind);
            adopt_on(c, seed / 4 % 2 == 1, &[MAN_OPTS_VBASE]);
            set_args(c, &[bank]);
        });
    }

    /// No guest calls. Branches: `other.next == 0` and non-null; `other+8` zero and nonzero.
    #[test]
    fn snd_bank_link_boundary() {
        fakes::boundary_mapped(
            a_snd_bank_link,
            48,
            &|c, seed| {
                c.pc = 0x0028_b6c8;
                let mut r = mach(c, seed);
                let a = FIX + 0x12_000;
                let b = FIX + 0x13_000;
                let next = FIX + 0x14_000;
                let prev = FIX + 0x15_000;
                fill(c, &mut r, a, 0x10);
                fill(c, &mut r, b, 0x10);
                fill(c, &mut r, next, 0x10);
                fill(c, &mut r, prev, 0x10);
                if seed % 4 < 2 {
                    put32(c, b + BANK_NEXT, 0);
                } else {
                    put32(c, b + BANK_NEXT, next);
                    put32(c, b + BANK_PREV, prev);
                }
                put32(c, b + BANK_KIND, if seed % 2 == 0 { 0 } else { 1 });
                set_args(c, &[a, b]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// No guest calls. Branches: `next == 0`; `next == prev`; `next != prev`.
    #[test]
    fn snd_bank_unlink_boundary() {
        fakes::boundary_mapped(
            a_snd_bank_unlink,
            48,
            &|c, seed| {
                c.pc = 0x0028_b730;
                let mut r = mach(c, seed);
                let bank = FIX + 0x12_000;
                let next = FIX + 0x14_000;
                let prev = FIX + 0x15_000;
                fill(c, &mut r, bank, 0x10);
                fill(c, &mut r, next, 0x10);
                fill(c, &mut r, prev, 0x10);
                match seed % 4 {
                    0 => put32(c, bank + BANK_NEXT, 0),
                    1 | 2 => {
                        put32(c, bank + BANK_NEXT, next);
                        put32(c, bank + BANK_PREV, next);
                    }
                    _ => {
                        put32(c, bank + BANK_NEXT, next);
                        put32(c, bank + BANK_PREV, prev);
                    }
                }
                set_args(c, &[bank]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches: none (two guest calls always: unload memory, then bank add).
    #[test]
    fn snd_bank_load_from_memory_boundary() {
        fakes::boundary(a_snd_bank_load_from_memory, 24, &|c, seed| {
            c.pc = 0x0028_b788;
            let mut r = mach(c, seed);
            let bank = BANK;
            fill(c, &mut r, bank, 0x18);
            script(c, ID_BANK_UNLOAD_MEMORY, &[0]);
            script(c, ID_BANK_ADD, &[0]);
            set_args(c, &[bank, FIX + 0x14_000, r.next_u32()]);
        });
    }

    /// Branches: field+4 == -1 (no remove call) and != -1 (remove call).
    #[test]
    fn snd_bank_unload_memory_boundary() {
        fakes::boundary(a_snd_bank_unload_memory, 40, &|c, seed| {
            c.pc = 0x0028_b7e0;
            let mut r = mach(c, seed);
            let bank = BANK;
            fill(c, &mut r, bank, 0x18);
            let id = if seed % 4 == 0 {
                0xffff_ffff
            } else {
                let mut v = r.next_u32();
                if v == 0xffff_ffff {
                    v = 0;
                }
                v
            };
            put32(c, bank + BANK_FIELD4, id);
            script(c, ID_BANK_REMOVE, &[0]);
            set_args(c, &[bank]);
        });
    }

    /// Branches: state != 1 (no call); state == 1 and `strcmp` 0; state == 1 and `strcmp` nonzero.
    #[test]
    fn snd_bank_is_loaded_with_name_boundary() {
        fakes::boundary(a_snd_bank_is_loaded_with_name, 48, &|c, seed| {
            c.pc = 0x0028_b830;
            let mut r = mach(c, seed);
            let bank = BANK;
            fill(c, &mut r, bank, 0x18);
            let state = if seed % 4 == 0 {
                if seed % 8 == 0 { 0 } else { 2 }
            } else {
                1
            };
            put32(c, bank + BANK_STATE, state);
            let cmp = match seed % 4 {
                1 | 2 => 0,
                3 => 1,
                _ => 0,
            };
            script(c, ID_STRCMP, &[cmp]);
            set_args(c, &[bank, FIX + 0x14_000]);
        });
    }

    /// Branches: kind == 2 (unload, unload-linked, stream stop) and kind != 2 (no stream stop).
    #[test]
    fn snd_bank_release_boundary() {
        fakes::boundary(a_snd_bank_release, 40, &|c, seed| {
            c.pc = 0x0028_b878;
            let mut r = mach(c, seed);
            let bank = BANK;
            fill(c, &mut r, bank, 0x18);
            sound_chain(c, VT, 0x30, 0x34, (r.next_u32() % 16) * 4);
            script(c, ID_VCALL, &[0]);
            put32(c, bank + BANK_STREAM, r.next_u32());
            put32(
                c,
                bank + BANK_KIND,
                if seed % 2 == 0 { 2 } else { seed as u32 % 3 },
            );
            adopt_on(c, seed / 2 % 2 == 1, &[MAN_OPTS_VBASE]);
            set_args(c, &[bank]);
        });
    }

    /// Branches: pending argument zero (state 1) and nonzero (state 0); the vtable call and
    /// `strcpy` always run.
    #[test]
    fn snd_bank_man_init_load_request_boundary() {
        fakes::boundary(a_snd_bank_man_init_load_request, 32, &|c, seed| {
            c.pc = 0x0028_b930;
            let mut r = mach(c, seed);
            let req = REQ;
            fill(c, &mut r, req, 0x10);
            sound_chain(c, VT, 0x38, 0x3c, (r.next_u32() % 16) * 4);
            script(c, ID_VCALL, &[0]);
            script(c, ID_STRCPY, &[0]);
            let pending = if seed % 2 == 0 {
                0
            } else {
                r.next_u32().max(1)
            };
            adopt_on(c, seed / 2 % 2 == 1, &[MAN_OPTS_VBASE]);
            set_args(c, &[req, r.next_u32(), pending, FIX + 0x14_000]);
        });
    }

    /// Branches: bank loaded already (one call, early return) and not loaded (three calls).
    #[test]
    fn snd_bank_man_load_bank_async_boundary() {
        fakes::boundary(a_snd_bank_man_load_bank_async, 48, &|c, seed| {
            c.pc = 0x0028_bd10;
            let mut r = mach(c, seed);
            fill(c, &mut r, BANKS, 0x80);
            for i in 0..4u32 {
                put32(c, BANKS + i * BANK_STRIDE + BANK_KIND, r.next_u32());
            }
            put32(c, SELF + MAN_BANKS, BANKS);
            let bank = seed % 4;
            script(c, ID_BANK_IS_LOADED, &[if seed % 3 == 0 { 1 } else { 0 }]);
            script(c, ID_QUEUE_CANCEL, &[0]);
            script(c, ID_QUEUE_PUSH, &[0]);
            set_args(c, &[SELF, bank, FIX + 0x14_000, r.next_u32()]);
        });
    }

    /// No branches; one call to `SndBank_SetMemory` with the mapped bank pointer.
    #[test]
    fn snd_bank_man_set_bank_memory_boundary() {
        fakes::boundary(a_snd_bank_man_set_bank_memory, 24, &|c, seed| {
            c.pc = 0x0028_bda8;
            let mut r = mach(c, seed);
            put32(c, SELF + MAN_BANKS, BANKS);
            script(c, ID_BANK_SET_MEMORY, &[0]);
            let bank = r.next_u32() % 8;
            set_args(c, &[SELF, bank, FIX + 0x14_000, r.next_u32(), r.next_u32()]);
        });
    }

    /// No branches; one call to `SndBank_FreeMemory`.
    #[test]
    fn snd_bank_man_free_bank_memory_boundary() {
        fakes::boundary(a_snd_bank_man_free_bank_memory, 24, &|c, seed| {
            c.pc = 0x0028_bde0;
            let mut r = mach(c, seed);
            put32(c, SELF + MAN_BANKS, BANKS);
            script(c, ID_BANK_FREE_MEMORY, &[0]);
            let _ = r.next_u32();
            set_args(c, &[SELF, seed % 8]);
        });
    }

    /// No branches; one call to `SndBank_UnloadMemory`.
    #[test]
    fn snd_bank_man_unload_memory_bank_boundary() {
        fakes::boundary(a_snd_bank_man_unload_memory_bank, 24, &|c, seed| {
            c.pc = 0x0028_be90;
            let mut r = mach(c, seed);
            put32(c, SELF + MAN_BANKS, BANKS);
            script(c, ID_BANK_UNLOAD_MEMORY, &[0]);
            let _ = r.next_u32();
            set_args(c, &[SELF, seed % 8]);
        });
    }

    /// No branches; one call to `SndBank_Release`.
    #[test]
    fn snd_bank_man_release_bank_boundary() {
        fakes::boundary(a_snd_bank_man_release_bank, 24, &|c, seed| {
            c.pc = 0x0028_beb8;
            let mut r = mach(c, seed);
            put32(c, SELF + MAN_BANKS, BANKS);
            script(c, ID_BANK_RELEASE, &[0]);
            let _ = r.next_u32();
            set_args(c, &[SELF, seed % 8]);
        });
    }

    /// No branches; one call to `SndBank_GetBuffer` forwarding `a2` and `a3`.
    #[test]
    fn snd_bank_man_get_bank_buffer_boundary() {
        fakes::boundary(a_snd_bank_man_get_bank_buffer, 24, &|c, seed| {
            c.pc = 0x0028_bee0;
            let mut r = mach(c, seed);
            put32(c, SELF + MAN_BANKS, BANKS);
            script(c, ID_GET_BUFFER, &[FIX + 0x0c00]);
            set_args(c, &[SELF, seed % 8, r.next_u32(), r.next_u32()]);
        });
    }

    /// No branches; one call to `SndBank_GetBufferSize`.
    #[test]
    fn snd_bank_man_get_bank_buffer_size_boundary() {
        fakes::boundary(a_snd_bank_man_get_bank_buffer_size, 24, &|c, seed| {
            c.pc = 0x0028_bf10;
            let mut r = mach(c, seed);
            put32(c, SELF + MAN_BANKS, BANKS);
            script(c, ID_GET_BUFFER_SIZE, &[0x1234]);
            let _ = r.next_u32();
            set_args(c, &[SELF, seed % 8]);
        });
    }

    /// No branches; one call to `SndBankMan_InitLoadRequest` with the arguments shifted up.
    #[test]
    fn snd_bank_man_init_bank_request_boundary() {
        fakes::boundary(a_snd_bank_man_init_bank_request, 24, &|c, seed| {
            c.pc = 0x0028_bf38;
            let mut r = mach(c, seed);
            put32(c, SELF + MAN_BANKS, BANKS);
            script(c, ID_INIT_LOAD_REQUEST, &[0]);
            let _ = r.next_u32();
            set_args(
                c,
                &[
                    SELF,
                    seed % 8,
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                    r.next_u32(),
                ],
            );
        });
    }

    /// No branches; five calls (gain lookup, two dynamic mixer calls, set song tag, path cmd).
    #[test]
    fn ssx_audio_system_play_peak_transition_music_boundary() {
        fakes::boundary(
            a_ssx_audio_system_play_peak_transition_music,
            24,
            &|c, seed| {
                c.pc = 0x0028_cd48;
                let mut r = mach(c, seed);
                let delta1 = (r.next_u32() % 8) * 4;
                let delta2 = (r.next_u32() % 8) * 4;
                put32(c, SELF + AUDIO_MIXER_VT, VT);
                put16(c, VT + 0x10, delta1 as u16);
                put32(c, VT + 0x14, DUMMY_TARGET);
                put16(c, VT + 0x20, delta2 as u16);
                put32(c, VT + 0x24, DUMMY_TARGET);
                script(c, ID_GET_GAIN, &[FIX + 0x0c00]);
                script(c, ID_VCALL, &[0, 0]);
                script(c, ID_SET_SONG_TAG, &[0]);
                script(c, ID_PATH_CMD, &[0]);
                set_args(c, &[SELF]);
            },
        );
    }

    /// Branches: idle state 0x17 (no calls); categories 1, 2 and other (target 0x65/0x66/0x67);
    /// target equal to the current song tag (no PlayMusic) and different (PlayMusic).
    #[test]
    fn ssx_audio_system_update_music_tier_boundary() {
        fakes::boundary(a_ssx_audio_system_update_music_tier, 48, &|c, seed| {
            c.pc = 0x0028_d5a0;
            let mut r = mach(c, seed);
            let tier = r.next_u32();
            let idle = seed % 6 == 0;
            put32(
                c,
                SELF + AUDIO_PEAK_TRACK,
                if idle { 0x17 } else { r.next_u32() & 0xff },
            );
            if !idle {
                let cat = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    _ => 3,
                };
                let target = if cat == 1 {
                    0x65
                } else if cat == 2 {
                    0x66
                } else {
                    0x67
                };
                let tag = if seed % 3 == 0 { target } else { target ^ 1 };
                script(c, ID_GET_SONG_TAG, &[tag]);
                script(c, ID_TRACK_CATEGORY, &[cat]);
                script(c, ID_PLAY_MUSIC, &[0]);
            }
            set_args(c, &[SELF, tier]);
        });
    }

    /// Branches: current trigger already equals the request (no calls); field+0x62a0 == -1;
    /// vtable call answering differently (early return) and equal (then previous trigger
    /// mismatch -> ClearMusicTrigger, or match -> store current trigger).
    #[test]
    fn ssx_audio_system_confirm_music_trigger_boundary() {
        fakes::boundary(a_ssx_audio_system_confirm_music_trigger, 48, &|c, seed| {
            c.pc = 0x0028_d740;
            let mut r = mach(c, seed);
            let req = r.next_u32();
            let delta = (r.next_u32() % 8) * 4;
            put32(c, OWNER + 0x6c0, VT_OWNER);
            put16(c, VT_OWNER + 0x38, delta as u16);
            put32(c, VT_OWNER + 0x3c, DUMMY_TARGET);
            match seed % 8 {
                0 => {
                    put32(c, SELF + AUDIO_TRIGGER_CUR, req);
                    put32(c, SELF + AUDIO_TRIGGER_FIELD, (-1i32) as u32);
                }
                1 => {
                    put32(c, SELF + AUDIO_TRIGGER_CUR, req ^ 1);
                    put32(c, SELF + AUDIO_TRIGGER_FIELD, 0xffff_ffff);
                }
                2 | 3 => {
                    let field = r.next_u32() & 0xffff;
                    put32(c, SELF + AUDIO_TRIGGER_CUR, req ^ 1);
                    put32(c, SELF + AUDIO_TRIGGER_FIELD, field);
                    script(c, ID_VCALL, &[field ^ 1]);
                }
                4 => {
                    let field = r.next_u32() & 0xffff;
                    put32(c, SELF + AUDIO_TRIGGER_CUR, req ^ 1);
                    put32(c, SELF + AUDIO_TRIGGER_FIELD, field);
                    put32(c, SELF + AUDIO_TRIGGER_PREV, req ^ 1);
                    script(c, ID_VCALL, &[field]);
                    script(c, ID_CLEAR_TRIGGER, &[0]);
                }
                _ => {
                    let field = r.next_u32() & 0xffff;
                    put32(c, SELF + AUDIO_TRIGGER_CUR, req ^ 1);
                    put32(c, SELF + AUDIO_TRIGGER_FIELD, field);
                    put32(c, SELF + AUDIO_TRIGGER_PREV, req);
                    script(c, ID_VCALL, &[field]);
                }
            }
            set_args(c, &[SELF, req, OWNER]);
        });
    }

    /// No guest calls. Branches: state < 2, state == 3, other states.
    #[test]
    fn ssx_audio_system_is_game_music_enabled_boundary() {
        let states = [0u32, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
        fakes::boundary_mapped(
            a_ssx_audio_system_is_game_music_enabled,
            40,
            &|c, seed| {
                c.pc = 0x0028_d960;
                let _ = mach(c, seed);
                put32(
                    c,
                    SELF + AUDIO_MUSIC_ENABLED,
                    states[seed as usize % states.len()],
                );
                set_args(c, &[SELF]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// No guest calls. Branches: old state 0, other, equal low state with different high
    /// words (whole 64-bit XOR checked), and -1 with a noncanonical new value.
    #[test]
    fn ssx_audio_system_set_music_state_boundary() {
        let cases: &[(u32, u64)] = &[
            (0, 0),
            (1, 0),
            (0, 1),
            (2, 2),
            (0xffff_ffff, 0x0000_0000_ffff_ffff),
            (0, 1u64 << 32),
            (5, (1u64 << 32) | 5),
            (0xffff_ffff, 0x0000_0001_ffff_ffff),
        ];
        fakes::boundary_mapped(
            a_ssx_audio_system_set_music_state,
            32,
            &|c, seed| {
                c.pc = 0x0028_def0;
                let _ = mach(c, seed);
                let (old, new) = cases[seed as usize % cases.len()];
                put32(c, SELF + AUDIO_MUSIC_STATE, old);
                set_args(c, &[SELF, new as u32]);
                c.g[A1][0] = new;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches: script-music handle zero (no call) and nonzero (event 0x13, arg 1, clear).
    #[test]
    fn ssx_audio_system_end_script_music_boundary() {
        fakes::boundary(a_ssx_audio_system_end_script_music, 40, &|c, seed| {
            c.pc = 0x0028_e888;
            let mut r = mach(c, seed);
            let handle = if seed % 4 == 0 { 0 } else { r.next_u32() | 1 };
            put32(c, SELF + AUDIO_SCRIPT_MUSIC, handle);
            script(c, ID_HANDLE_EVENT, &[0]);
            set_args(c, &[SELF]);
        });
    }

    /// No branches; three calls (reset music state, select random song, add timer with a
    /// whole 64-bit `a2` from `0x4a3648`).
    #[test]
    fn ssx_audio_system_restart_peak_music_boundary() {
        fakes::boundary(a_ssx_audio_system_restart_peak_music, 24, &|c, seed| {
            c.pc = 0x0028_ef90;
            let mut r = mach(c, seed);
            put32(c, SELF + AUDIO_6258, r.next_u32());
            put32(c, SELF + AUDIO_577C, r.next_u32());
            put32(c, SELF + AUDIO_578C, r.next_u32());
            put32(c, SELF + AUDIO_PLAYER, FIX + 0xc300);
            put32(c, FIX + 0xc300, FIX + 0xc400);
            let timer = ((seed as u64) << 33) | ((r.next_u32() as u64) << 1) | 1;
            put64(c, TIMER_CONST, timer);
            script(c, ID_RESET_MUSIC, &[0]);
            script(c, ID_SELECT_SONG, &[0]);
            script(c, ID_ADD_TIMER, &[0]);
            adopt_on(c, seed % 2 == 1, &[SELF + AUDIO_PLAYER, FIX + 0xc300]);
            set_args(c, &[SELF]);
        });
    }

    /// Branches: +0x530 nonzero with song tag != 0xc9 (pending only); tag == 0xc9 and game
    /// music disabled; enabled and second tag != 0xc9; enabled and second tag == 0xc9
    /// (saves +0x62ac into +0x508); +0x530 zero with disabled/enabled and each tag result.
    #[test]
    fn ssx_audio_system_on_replay_begin_boundary() {
        fakes::boundary(a_ssx_audio_system_on_replay_begin, 48, &|c, seed| {
            c.pc = 0x0028_f200;
            let mut r = mach(c, seed);
            put32(c, SELF + AUDIO_REPLAY_PLAYING, r.next_u32());
            put32(c, SELF + AUDIO_REPLAY_PENDING, r.next_u32());
            put32(c, SELF + AUDIO_REPLAY_SAVED_TAG, r.next_u32());
            put32(c, SELF + AUDIO_62AC, r.next_u32());
            put32(c, SELF + AUDIO_PLAYER, FIX + 0xc300);
            put32(c, FIX + 0xc300, FIX + 0xc400);
            let timer = ((seed as u64) << 32) | (r.next_u32() as u64);
            put64(c, TIMER_CONST, timer);
            script(c, ID_ADD_TIMER, &[0]);
            let has = match seed % 8 {
                0 | 1 | 2 | 3 => true,
                _ => false,
            };
            match seed % 8 {
                0 => {
                    script(c, ID_GET_SONG_TAG, &[0x12]);
                }
                1 => {
                    script(c, ID_GET_SONG_TAG, &[0xc9]);
                    script(c, ID_IS_MUSIC_ENABLED, &[0]);
                }
                2 => {
                    script(c, ID_GET_SONG_TAG, &[0xc9, 0x12]);
                    script(c, ID_IS_MUSIC_ENABLED, &[1]);
                }
                3 => {
                    script(c, ID_GET_SONG_TAG, &[0xc9, 0xc9]);
                    script(c, ID_IS_MUSIC_ENABLED, &[1]);
                }
                4 => {
                    script(c, ID_IS_MUSIC_ENABLED, &[0]);
                }
                5 => {
                    script(c, ID_IS_MUSIC_ENABLED, &[1]);
                    script(c, ID_GET_SONG_TAG, &[0x12]);
                }
                6 => {
                    script(c, ID_IS_MUSIC_ENABLED, &[1]);
                    script(c, ID_GET_SONG_TAG, &[0xc9]);
                }
                _ => {
                    script(c, ID_GET_SONG_TAG, &[0x12]);
                    script(c, ID_IS_MUSIC_ENABLED, &[1]);
                }
            }
            put32(c, SELF + AUDIO_FLAG530, if has { 1 } else { 0 });
            adopt_on(c, seed / 8 % 2 == 1, &[SELF + AUDIO_PLAYER, FIX + 0xc300]);
            set_args(c, &[SELF]);
        });
    }

    /// Branches: +0x6294 nonzero (stop song, clear pending/playing); +0x6294 zero and +0x6298
    /// zero (no call, clear flags); +0x6294 zero and +0x6298 nonzero (dynamic mixer call).
    #[test]
    fn ssx_audio_system_on_replay_end_boundary() {
        fakes::boundary(a_ssx_audio_system_on_replay_end, 40, &|c, seed| {
            c.pc = 0x0028_f2c0;
            let mut r = mach(c, seed);
            let delta = (r.next_u32() % 8) * 4;
            put32(c, SELF + AUDIO_MIXER_VT, VT);
            put16(c, VT + 0x20, delta as u16);
            put32(c, VT + 0x24, DUMMY_TARGET);
            let (playing, pending) = match seed % 4 {
                0 => (1, r.next_u32()),
                1 => (0, 0),
                2 => (0, 1),
                _ => (0, r.next_u32() | 1),
            };
            put32(c, SELF + AUDIO_REPLAY_PLAYING, playing);
            put32(c, SELF + AUDIO_REPLAY_PENDING, pending);
            script(c, ID_STOP_SONG, &[0]);
            script(c, ID_VCALL, &[0]);
            set_args(c, &[SELF]);
        });
    }

    /// Branches: song tag != -1 (early return); tag == -1 with event 12 (early return);
    /// events 10/11/18 with the global restart flag != 1 (clear local flag) and == 1 (dynamic
    /// mixer call then clear).
    #[test]
    fn ssx_audio_system_on_music_post_event_boundary() {
        fakes::boundary(a_ssx_audio_system_on_music_post_event, 48, &|c, seed| {
            c.pc = 0x0028_f328;
            let mut r = mach(c, seed);
            let delta = (r.next_u32() % 8) * 4;
            put32(c, SELF + AUDIO_MIXER_VT, VT);
            put16(c, VT + 0x18, delta as u16);
            put32(c, VT + 0x1c, DUMMY_TARGET);
            let event = match seed % 8 {
                0 => r.next_u32() % 20 + 1,
                1 => 0x12,
                2 => 10,
                3 => 11,
                4 => 10,
                5 => 11,
                6 => 0x12,
                _ => 12,
            };
            let tag = if seed % 8 == 0 { 0x12 } else { 0xffff_ffff };
            let flag = match seed % 8 {
                3 => 2,
                4 | 5 | 6 | 7 => 1,
                _ => 0,
            };
            put32(c, GAME_GP + RESTART_FLAG_GLOBAL, flag);
            put32(c, SELF + AUDIO_FLAG530, r.next_u32());
            script(c, ID_POST_EVENT, &[0]);
            script(c, ID_GET_SONG_TAG, &[tag]);
            script(c, ID_VCALL, &[0]);
            set_args(c, &[SELF, event]);
        });
    }

    /// Branches: game music disabled (one call) and enabled (two calls).
    #[test]
    fn ssx_audio_system_stop_fe_music_boundary() {
        fakes::boundary(a_ssx_audio_system_stop_fe_music, 24, &|c, seed| {
            c.pc = 0x0028_f520;
            let _ = mach(c, seed);
            script(c, ID_IS_MUSIC_ENABLED, &[seed % 2]);
            script(c, ID_STOP_SONG, &[0]);
            set_args(c, &[SELF]);
        });
    }

    /// Branches: interface 0 (two calls); interface present with track id mismatch (three
    /// calls) and match (four calls, RestartPeakMusic).
    #[test]
    fn ssx_audio_system_set_selected_peak_boundary() {
        fakes::boundary(a_ssx_audio_system_set_selected_peak, 32, &|c, seed| {
            c.pc = 0x0028_f558;
            let mut r = mach(c, seed);
            let id = r.next_u32();
            let iface = if seed % 4 == 0 { 0 } else { FIX + 0xc200 };
            put32(c, TRACK, if seed % 4 == 3 { id } else { id ^ 1 });
            script(c, ID_GET_BE, &[FIX + 0xc100]);
            script(c, ID_GET_IFACE, &[iface]);
            script(c, ID_GET_TRACK, &[TRACK]);
            script(c, ID_RESTART_PEAK, &[0]);
            set_args(c, &[SELF, id]);
        });
    }

    /// Branches: SFX handle set/clear; signed field at +0x62a8 negative/nonnegative;
    /// resume 0/1; track group 5 false/true (PlayMusic with `a3 = -1`).
    #[test]
    fn ssx_audio_system_on_event_select_exit_boundary() {
        fakes::boundary(a_ssx_audio_system_on_event_select_exit, 48, &|c, seed| {
            c.pc = 0x0028_f678;
            let mut r = mach(c, seed);
            let (has_sfx, negative, resume, group5) = match seed % 8 {
                0 => (false, true, r.next_u32() % 2, 0),
                1 => (true, true, r.next_u32() % 2, 0),
                2 => (false, false, 0, 0),
                3 => (true, false, 0, 0),
                4 => (false, false, 1, 0),
                5 => (true, false, 1, 0),
                6 => (false, false, 1, 1),
                _ => (true, false, 1, 1),
            };
            put32(c, SELF + AUDIO_SFX_HANDLE, if has_sfx { 1 } else { 0 });
            put32(
                c,
                SELF + AUDIO_62A8,
                if negative {
                    0xffff_ffff
                } else {
                    r.next_u32() & 0x7fff_ffff
                },
            );
            script(c, ID_RESUME_SFX, &[0]);
            script(c, ID_STOP_LOADING, &[0]);
            script(c, ID_IS_GROUP5, &[group5]);
            script(c, ID_PLAY_MUSIC, &[0]);
            set_args(c, &[SELF, resume]);
        });
    }

    /// No branches; two calls (stop loading loop with `f12 = 0`, then unload the bank).
    #[test]
    fn ssx_audio_system_unload_loading_screen_bank_boundary() {
        fakes::boundary(
            a_ssx_audio_system_unload_loading_screen_bank,
            24,
            &|c, seed| {
                c.pc = 0x0028_f730;
                let mut r = mach(c, seed);
                let _ = r.next_u32();
                put32(c, SELF + AUDIO_PLAYER, FIX + 0xc300);
                put32(c, FIX + 0xc300, FIX + 0xc400);
                script(c, ID_STOP_LOADING, &[0]);
                script(c, ID_UNLOAD_BANK, &[0]);
                adopt_on(c, seed % 2 == 1, &[SELF + AUDIO_PLAYER, FIX + 0xc300]);
                set_args(c, &[SELF]);
            },
        );
    }
}
