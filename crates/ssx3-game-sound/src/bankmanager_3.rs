//! `bankmanager_3` (sound system, bank manager/monitor, audio and stream states):
//! `SSXAudioSystem_HandleMusicTrigger`, `SndBank_GetBuffer`, `SndBankMan_ctor`,
//! `SndBankMan_LoadBank`, `SndBankMan_LoadBankFromMemory` and
//! `SSXAudioSystem_SetRequestPlaylist`.
//!
//! The audio system, bank manager, bank instances and trigger/music vtables stay in guest RAM
//! at their addresses and layouts (other areas, and register-level callers, still read them),
//! through named offsets below. All guest callees remain calls by address through the function
//! table so the call log and arguments match the generated bodies; vtable methods are read from
//! guest memory (`{i16 delta; i16; u32 fn}`) and called with the adjusted `this`. The constructor
//! reproduces g++ 2.95's not-in-charge stack copy of the `cBankManager` vtable at the base of a
//! lent 0x90-byte block (the old frame) because the old body stores that stack address into the
//! sub-object's vptr.
//!
//! Not reproduced on purpose: cycle charges, the old stack frames and register saves (except the
//! constructor's lent vtable-copy frame), scratch registers/leftovers, and stale argument
//! registers the old bodies leave for callees that do not read them. Kernel services: none.

const SSX_IS_IN_GAME: u32 = 0x0028_b1b0;
const SSX_FIND_RIDER: u32 = 0x0028_5d98;
const SSX_IS_EVENT_MODE4: u32 = 0x002a_4040;
const SSX_IS_RACE_TYPE6_11: u32 = 0x002a_42c8;
const BANK_MONITOR_CTOR: u32 = 0x002a_cd08;
use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::gcall;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio, with_audio_base,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};
use ssx3_game_base::world_painter::{WpMusicTrigger, read_kind};

type R<T> = Result<T, Unwound>;

// --- Guest callees still called by address. -----------------------------------------------------

const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const MUSIC_SET_ACTIVE_SONGS: u32 = 0x002b_4070;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp + 0x524`: the global bank manager.
const GP_BANK_MANAGER: u32 = 0x524;
/// `self + 0x118`: the music player sub-object (also `cMusicSys` base); its first word is
/// `cMusicSys::_vb$10cStreamSys` ([`SsxAudio::MUSIC_SYS_VBASE`], read through [`vbase`]).
const AUDIO_MUSIC: u32 = 0x118;
/// `self + 0x5558`: the music player vtable pointer.
const AUDIO_MUSIC_VT: u32 = 0x5558;

/// Audio-system words the tests set (named fields of `SsxAudio` in the code).
#[cfg(test)]
const AUDIO_CUSTOM_MUSIC: u32 = 0x530;
#[cfg(test)]
const AUDIO_MODE: u32 = 0x608c;
#[cfg(test)]
const AUDIO_PLAYLIST_KEY: u32 = 0x6098;
#[cfg(test)]
const AUDIO_PENDING_ON: u32 = 0x5740;
#[cfg(test)]
const AUDIO_PENDING_FLAG2: u32 = 0x5750;
#[cfg(test)]
const AUDIO_PENDING_SET: u32 = 0x5758;
#[cfg(test)]
const AUDIO_PENDING_CUE: u32 = 0x575c;
#[cfg(test)]
const AUDIO_FADE_MODE: u32 = 0x5790;
#[cfg(test)]
const AUDIO_LAST_STATE: u32 = 0x6264;
#[cfg(test)]
const AUDIO_LAST_VALUE: u32 = 0x6268;
#[cfg(test)]
const AUDIO_ARMED: u32 = 0x6270;
#[cfg(test)]
const AUDIO_PAUSED: u32 = 0x62b8;
/// `cBankManager`'s `mBank` (a named field of `SsxAudio` in the code).
#[cfg(test)]
const MAN_BANKS: u32 = 0xacc;

const MUSIC_SLOT_18: u32 = 0x18;
const MUSIC_SLOT_20: u32 = 0x20;

const BANK_KIND: u32 = 0x8;
const BANK_MEM: u32 = 0x10;
const BANK_SIZE: u32 = 0x14;
const BANK_STRIDE: u32 = 0x60;

const MAN_VT_AB0: u32 = 0xab0;
const MAN_VT_1D4: u32 = 0x1d4;
/// `cSndPlayOpts::_vb$9cSoundSys` (`audio + 0x6e70`, [`SsxAudio::OPTS_VBASE`]): the shared
/// `cSoundSys`, a typed word (`vbase`/`set_vbase`).
const MAN_SOUND_SYS: u32 = 0x1d8;
const SOUND_SYS_OFFSET: u32 = 0xad0;

const VTABLE_SOUND_SYS: u32 = 0x0048_3ab8;
const VTABLE_MANAGER_AB0: u32 = 0x0048_3b48;
const VTABLE_MANAGER_1D4: u32 = 0x0048_3ad8;
const TAG_DYNAMIC_SOUND_MEM: u32 = 0x0048_29a8;
const TAG_BANK_INSTANCES: u32 = 0x0048_29b8;
/// The 64-bit bank-monitor timer constants read from the game image (`ldl`/`ldr` pairs).
const TIMER_CONST_0: u32 = 0x004a_3648;
const TIMER_CONST_1: u32 = 0x004a_3650;

// --- Helpers. ----------------------------------------------------------------------------------

/// A word of the audio system at `audio` (the allocation's start), by field.
fn rd_audio(c: &mut Cpu, audio: u32, field: impl FnOnce(&SsxAudio) -> i32) -> u32 {
    read_audio(c, audio, |a| field(a) as u32)
}

/// Store a word of the audio system at `audio`, by field.
fn wr_audio(c: &mut Cpu, audio: u32, field: impl FnOnce(&mut SsxAudio) -> &mut i32, v: u32) {
    with_audio(c, audio, |a| *field(a) = v as i32);
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd16(c: &mut Cpu, a: u32) -> u16 {
    c.lhu(a) as u16
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

#[inline]
fn rd64(c: &mut Cpu, a: u32) -> u64 {
    c.ld(a)
}

#[inline]
fn wr64(c: &mut Cpu, a: u32, v: u64) {
    c.sd(a, v);
}

#[inline]
fn lh_u32(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// Call `f` with all eight integer argument registers (`a0`..`a3`, `t0`..`t3`) set explicitly
/// to `regs`; return its low `v0` word.
fn call_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u32> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

// --- SSXAudioSystem_HandleMusicTrigger (0x28d988). -------------------------------------------

/// The trigger's state (`tWPInGameData_MusicTrigger::m_Type`, what its slot-8 getter pointed at).
fn trigger_state(c: &mut Cpu, trigger: u32) -> u32 {
    read_kind::<WpMusicTrigger, _>(c, trigger, |d| d.kind) as u32
}

/// The trigger's value or cue (`m_Value`, what its slot-0x10 getter pointed at).
fn trigger_value(c: &mut Cpu, trigger: u32) -> u32 {
    read_kind::<WpMusicTrigger, _>(c, trigger, |d| d.value) as u32
}

/// Compare the trigger's current state and value with the remembered ones; `true` when both
/// are equal. A different state skips the value getter, as in the old body.
fn trigger_same_as_last(c: &mut Cpu, self_: u32, trigger: u32) -> bool {
    let state = trigger_state(c, trigger);
    if state != rd_audio(c, self_, |a| a.last_music_trigger_type) {
        return false;
    }
    let value = trigger_value(c, trigger);
    value == rd_audio(c, self_, |a| a.last_music_trigger_value)
}

/// Call the music player's virtual method at `slot` of the vtable at `vt`, with the player
/// object `player`, `cue` in `a1` and the player pointer left in `a2` as the old body does.
fn music_slot(c: &mut Cpu, vt: u32, player: u32, slot: u32, cue: u32) -> R<()> {
    let delta = lh_u32(c, vt.wrapping_add(slot));
    let target = rd32(c, vt.wrapping_add(slot + 4));
    let this = player.wrapping_add(delta);
    call_full(c, target, [sx(this), sx(cue), sx(player), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// The shared state-switch tail (`0x28dd4c`): switch the music state, start the next song when
/// the trigger changed, and disarm.
fn music_state_switch(c: &mut Cpu, self_: u32, trigger: u32, cue: u32) -> R<()> {
    let changed = crate::bankmanager::call_ssx_audio_system_set_music_state(c, self_, cue)?;
    if changed == 0 {
        return Ok(());
    }
    let same = trigger_same_as_last(c, self_, trigger);
    if !same {
        crate::bankmanager_5::call_ssxaudio_start_next_song(c, self_, 0)?;
    }
    wr_audio(c, self_, |a| &mut a.music_trigger_ready, 0);
    Ok(())
}

/// `BankMonitor_AddTimer(**music + 0x1d8, duration, timer_const, 0, t0, t1, 0, 0)` with the
/// music player's nested pointer loads at the point the old body performs them.
fn bank_monitor_timer(
    c: &mut Cpu,
    self_: u32,
    duration: u32,
    timer_const_addr: u32,
    t0: u64,
    t1: u64,
) -> R<()> {
    let music = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let base = vbase(c, music);
    let a0 = base.wrapping_add(0x1d8);
    let timer = c.bus.read64(timer_const_addr);
    call_full(
        c,
        BANK_MONITOR_ADD_TIMER,
        [sx(a0), sx(duration), timer, 0, t0, t1, 0, 0],
    )?;
    Ok(())
}

/// The music-cue branch of `HandleMusicTrigger` (only when the trigger's state is 0 and the
/// rider is the focused one). `s3` is the remembered-state flag word (1 on this path).
fn handle_music_cue(c: &mut Cpu, self_: u32, trigger: u32, cue: u32, s3: u32) -> R<()> {
    let player = self_.wrapping_add(AUDIO_MUSIC);

    if cue == 0 {
        if rd_audio(c, self_, |a| a.music_song_playing) == 0 {
            crate::bankmanager_4::call_ssx_audio_system_play_music(c, self_, 0, 0, 0xffff_ffff, 0)?;
        } else {
            let vt = rd32(c, self_.wrapping_add(AUDIO_MUSIC_VT));
            music_slot(c, vt, player, MUSIC_SLOT_20, 0)?;
        }
        return Ok(());
    }

    if cue == 0xb {
        let race = gcall(c, SSX_IS_RACE_TYPE6_11, [self_])? != 0;
        let armed = rd_audio(c, self_, |a| a.music_trigger_ready);
        if race {
            if armed == 0 {
                return Ok(());
            }
            return music_state_switch(c, self_, trigger, 0xb);
        }
        if armed == 0 {
            return Ok(());
        }
        let changed = crate::bankmanager::call_ssx_audio_system_set_music_state(c, self_, 0xb)?;
        if changed == 0 {
            return Ok(());
        }
        let vt = rd32(c, self_.wrapping_add(AUDIO_MUSIC_VT));
        music_slot(c, vt, player, MUSIC_SLOT_20, 0xb)?;

        let paused = rd_audio(c, self_, |a| a.dj_speech);
        let t1 = if paused != 0 { sx(s3) } else { 0u64 };
        bank_monitor_timer(c, self_, 0x7d0, TIMER_CONST_0, 0, t1)?;

        if trigger_same_as_last(c, self_, trigger) {
            wr_audio(c, self_, |a| &mut a.music_trigger_ready, 0);
            return Ok(());
        }
        let fade = rd_audio(c, self_, |a| a.peak_intro_done);
        let t0 = if fade != 0 { 1u64 } else { 0u64 };
        bank_monitor_timer(c, self_, 0x5dc, TIMER_CONST_1, t0, 0)?;
        wr_audio(c, self_, |a| &mut a.music_trigger_ready, 0);
        return Ok(());
    }

    if cue == 0xd {
        let changed = crate::bankmanager::call_ssx_audio_system_set_music_state(c, self_, 0xd)?;
        if changed == 0 {
            return Ok(());
        }
        if !trigger_same_as_last(c, self_, trigger) {
            let race = gcall(c, SSX_IS_RACE_TYPE6_11, [self_])?;
            if race == 0 {
                wr_audio(c, self_, |a| &mut a.pending_between_events_line2, s3);
            }
        }
        let vt = rd32(c, self_.wrapping_add(AUDIO_MUSIC_VT));
        music_slot(c, vt, player, MUSIC_SLOT_20, 0xd)?;
        return Ok(());
    }

    if matches!(cue, 0x0e..=0x11) {
        let changed = crate::bankmanager::call_ssx_audio_system_set_music_state(c, self_, cue)?;
        if changed == 0 {
            return Ok(());
        }
        if trigger_same_as_last(c, self_, trigger) {
            return Ok(());
        }
        let race = gcall(c, SSX_IS_RACE_TYPE6_11, [self_])?;
        if race == 0 {
            wr_audio(c, self_, |a| &mut a.pending_location_part, cue);
            wr_audio(c, self_, |a| &mut a.pending_location_part_line, s3);
            wr_audio(c, self_, |a| &mut a.pending_line_8422, s3);
        }
        return Ok(());
    }

    if cue == 0x12 {
        if gcall(c, SSX_IS_EVENT_MODE4, [self_])? == 0 {
            return Ok(());
        }
        if gcall(c, SSX_IS_RACE_TYPE6_11, [self_])? != 0 {
            return Ok(());
        }
        if rd_audio(c, self_, |a| a.music_trigger_ready) == 0 {
            return Ok(());
        }
        return music_state_switch(c, self_, trigger, 0x12);
    }

    if cue == 0x2a {
        if trigger_same_as_last(c, self_, trigger) {
            return Ok(());
        }
        let vt = rd32(c, self_.wrapping_add(AUDIO_MUSIC_VT));
        music_slot(c, vt, player, MUSIC_SLOT_18, 0x2a)?;
        return Ok(());
    }

    let vt = rd32(c, self_.wrapping_add(AUDIO_MUSIC_VT));
    music_slot(c, vt, player, MUSIC_SLOT_20, cue)?;
    Ok(())
}

/// `void SSXAudioSystem_HandleMusicTrigger(SSXAudioSystem* self, Rider* rider,
/// MusicTrigger* trigger)` (0x28d988): react to a course music trigger.
pub fn ssx_audio_system_handle_music_trigger(
    c: &mut Cpu,
    self_: u32,
    rider: u32,
    trigger: u32,
) -> R<()> {
    if trigger == 0 {
        return Ok(());
    }
    let mut s3: u32 = 1;
    let state = trigger_state(c, trigger) as i32;
    if state != 0 {
        if state > 0 {
            if state == 1 {
                let value = trigger_value(c, trigger);
                crate::bankmanager_5::call_ssxaudio_start_music_trigger(c, self_, value, rider)?;
            } else if state == 2 {
                let value = trigger_value(c, trigger);
                crate::bankmanager::call_ssx_audio_system_confirm_music_trigger(
                    c, self_, value, rider,
                )?;
            }
        } else if state == -1 {
            let last = rd_audio(c, self_, |a| a.last_music_trigger_type);
            let was_active = last == 1 || last == 2;
            if was_active {
                let instance = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
                let cleared =
                    crate::bankmanager_5::call_ssxaudio_clear_music_trigger(c, instance, rider)?;
                s3 = cleared;
            }
            wr_audio(c, self_, |a| &mut a.music_trigger_ready, 1);
        }
    } else {
        let found = gcall(c, SSX_FIND_RIDER, [self_, 0xffff_ffff])?;
        if found != rider {
            return Ok(());
        }
        let cue = trigger_value(c, trigger);
        handle_music_cue(c, self_, trigger, cue, s3)?;
    }
    if s3 != 0 {
        let state = trigger_state(c, trigger);
        wr_audio(c, self_, |a| &mut a.last_music_trigger_type, state);
        let value = trigger_value(c, trigger);
        wr_audio(c, self_, |a| &mut a.last_music_trigger_value, value);
    }
    Ok(())
}

// --- SndBank_GetBuffer (0x28b8d8). ------------------------------------------------------------

/// `void* SndBank_GetBuffer(SndBank* bank, int size, int flags)` (0x28b8d8,
/// `cBankInstance::OnAsyncMainMemAlloc`): allocates the bank's main-memory buffer with
/// `MEM_alloc("DynamicSoundMem", size, flags)` when its allocation location (+8) is zero,
/// records the buffer (+0x10) and size (+0x14), and returns the buffer.
pub fn snd_bank_get_buffer(c: &mut Cpu, bank: u32, size: u32, flags: u32) -> R<u32> {
    if rd32(c, bank.wrapping_add(BANK_KIND)) == 0 {
        let p =
            ssx3_game_mem::memstd::call_mem_alloc_named128(c, TAG_DYNAMIC_SOUND_MEM, size, flags)?;
        wr32(c, bank.wrapping_add(BANK_MEM), p);
        wr32(c, bank.wrapping_add(BANK_SIZE), size);
    }
    Ok(rd32(c, bank.wrapping_add(BANK_MEM)))
}

// --- SndBankMan_ctor (0x28b9b8). --------------------------------------------------------------

/// The old frame of `SndBankMan_ctor`, whose base holds the stack copy of the vtable.
const CTOR_FRAME: u32 = 0x90;

/// `cBankManager* SndBankMan_ctor(cBankManager* this, int embedded, int count, heap)`
/// (0x28b9b8): optionally constructs the shared `cSoundSys` virtual base at +0xad0, runs the
/// load queue and bank monitor ctors, fixes the vtables (including g++ 2.95's stack copy when
/// not embedded), stores `count`, allocates and constructs the `count` 0x60-byte bank
/// instances, publishes `this` at `gp+0x524`, and returns `this`.
pub fn snd_bank_man_ctor(c: &mut Cpu, this_: u32, embedded: u32, count: u32, heap: u32) -> R<u32> {
    // The old 0x90-byte frame is lent whole: the vtable copy at its base stays in the
    // sub-object's vptr (g++ 2.95's not-in-charge stack copy).
    lend(c, CTOR_FRAME, |c, base| -> R<u32> {
        if embedded != 0 {
            let sub = this_.wrapping_add(SOUND_SYS_OFFSET);
            set_vbase(c, this_.wrapping_add(MAN_SOUND_SYS), sub);
            c.lend_at(&[sub], |c| {
                crate::streamsys::call_sound_manager_ref_ctor(c, sub, heap)
            })?;
        }
        crate::ssxaudio_2::call_sndloadqueue_ctor(c, this_)?;
        gcall(
            c,
            BANK_MONITOR_CTOR,
            [this_.wrapping_add(MAN_SOUND_SYS), 0, heap],
        )?;

        let obj = vbase(c, this_.wrapping_add(MAN_SOUND_SYS));
        wr32(c, obj.wrapping_add(4), VTABLE_SOUND_SYS);
        if embedded == 0 {
            // The not-in-charge vtable fix-up: copy the 0x20-byte table to the stack frame,
            // point the object's vptr at the copy, and patch the slot-1 delta.
            let w0 = rd64(c, VTABLE_SOUND_SYS);
            let w1 = rd64(c, VTABLE_SOUND_SYS.wrapping_add(8));
            let w2 = rd64(c, VTABLE_SOUND_SYS.wrapping_add(0x10));
            let w3 = rd64(c, VTABLE_SOUND_SYS.wrapping_add(0x18));
            wr64(c, base.wrapping_add(8), w1);
            wr64(c, base.wrapping_add(0x10), w2);
            wr64(c, base, w0);
            wr64(c, base.wrapping_add(0x18), w3);
            let obj_now = vbase(c, this_.wrapping_add(MAN_SOUND_SYS));
            wr32(c, obj_now.wrapping_add(4), base);
            let delta = rd16(c, VTABLE_SOUND_SYS.wrapping_add(8));
            let obj_for_delta = vbase(c, this_.wrapping_add(MAN_SOUND_SYS));
            let v0 = obj_for_delta.wrapping_sub(SOUND_SYS_OFFSET);
            let adjust = this_.wrapping_sub(v0);
            wr16(c, base.wrapping_add(8), delta.wrapping_add(adjust as u16));
        }

        with_audio_base(c, this_, BANK_MANAGER, |a| {
            a.bank_manager_max_banks = count as i32
        });
        wr32(c, this_.wrapping_add(MAN_VT_AB0), VTABLE_MANAGER_AB0);
        wr32(c, this_.wrapping_add(MAN_VT_1D4), VTABLE_MANAGER_1D4);

        let size = count.wrapping_mul(BANK_STRIDE) | 0x10;
        let ptr =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, size, TAG_BANK_INSTANCES, 0, 0)?;
        let banks = ptr.wrapping_add(0x10);
        wr32(c, ptr, count);
        let mut bank = banks;
        for _ in 0..count {
            crate::asyncsys::call_snd_bank_ctor(c, bank)?;
            bank = bank.wrapping_add(BANK_STRIDE);
        }
        with_audio_base(c, this_, BANK_MANAGER, |a| a.bank_manager_bank = banks);

        let gp = c.g[GP][0] as u32;
        wr32(c, gp.wrapping_add(GP_BANK_MANAGER), this_);
        Ok(this_)
    })
}

// --- SndBankMan_LoadBank (0x28bc58). ----------------------------------------------------------

/// `void SndBankMan_LoadBank(self, i, id, mainMemFlag)` (0x28bc58,
/// `cBankManager::BANK_SyncLoad`): unless bank slot `i` already holds `id`, cancel its queued
/// load and load it synchronously.
pub fn snd_bank_man_load_bank_2(
    c: &mut Cpu,
    self_: u32,
    index: u32,
    id: u32,
    main_mem_flag: u32,
) -> R<()> {
    let bank = read_audio_base(c, self_, BANK_MANAGER, |a| a.bank_manager_bank)
        .wrapping_add(index.wrapping_mul(BANK_STRIDE));
    if crate::bankmanager::call_snd_bank_is_loaded_with_name(c, bank, id)? != 0 {
        return Ok(());
    }
    crate::asyncsys_2::call_snd_load_queue_cancel_bank(c, self_, index)?;
    crate::asyncsys_2::call_snd_bank_load(c, bank, id, main_mem_flag)?;
    Ok(())
}

// --- SndBankMan_LoadBankFromMemory (0x28be60). ------------------------------------------------

/// `void SndBankMan_LoadBankFromMemory(self, index, data, size)` (0x28be60,
/// `cBankManager::BANK_Attach`): forward `SndBank_Attach(banks + index * 0x60, data, size)`.
pub fn snd_bank_man_load_bank_from_memory(
    c: &mut Cpu,
    self_: u32,
    index: u32,
    data: u32,
    size: u32,
) -> R<()> {
    let bank = read_audio_base(c, self_, BANK_MANAGER, |a| a.bank_manager_bank)
        .wrapping_add(index.wrapping_mul(BANK_STRIDE));
    crate::bankmanager::call_snd_bank_load_from_memory(c, bank, data, size)?;
    Ok(())
}

// --- SSXAudioSystem_SetRequestPlaylist (0x28c2d0). --------------------------------------------

/// The shared `bmRestartC2D0` tail: in game with music playing, unless the song is a peak
/// theme (getters 1..=3) or the current song is still active with a tag other than 0x12d,
/// pick a random song and restart the location music.
fn restart_radio_music(c: &mut Cpu, self_: u32, is_in_game: bool) -> R<()> {
    if !is_in_game {
        return Ok(());
    }
    if rd_audio(c, self_, |a| a.music_song_playing) == 0 {
        return Ok(());
    }
    let music = self_.wrapping_add(AUDIO_MUSIC);
    let tag = crate::bankmonitor_3::call_music_player_get_song_tag(c, music)?;
    if tag.wrapping_sub(1) < 3 {
        return Ok(());
    }
    let active = crate::bankmonitor_3::call_music_player_is_current_song_enabled(c, music)?;
    if active != 0 && tag != 0x12d {
        return Ok(());
    }
    crate::bankmanager_4::call_ssx_audio_system_select_random_song(c, self_)?;
    crate::bankmanager_4::call_ssx_audio_system_play_music(c, self_, 0, 0, 0xffff_ffff, 0)?;
    Ok(())
}

/// `void SSXAudioSystem_SetRequestPlaylist(SSXAudioSystem* sys, long key)` (0x28c2d0,
/// `cSSXAudio_SetRadioPlayList`): store the 64-bit playlist key and, in the request-line and
/// playlist radio modes (modes 1 and 3), refresh the active songs when it changed and restart
/// the music.
pub fn ssx_audio_system_set_request_playlist(c: &mut Cpu, self_: u32, key: u64) -> R<()> {
    let old = read_audio(c, self_, |a| a.radio_play_list);
    if old != key {
        let mode = rd_audio(c, self_, |a| a.radio_mode_id);
        with_audio(c, self_, |a| a.radio_play_list = key);
        if mode != 1 && mode != 3 {
            return Ok(());
        }
        let music = self_.wrapping_add(AUDIO_MUSIC);
        call_full(
            c,
            MUSIC_SET_ACTIVE_SONGS,
            [sx(music), key, 0, 0, 0, 0, 0, 0],
        )?;
        let in_game = crate::asyncsys::call_ssx_audio_system_is_in_game(c)? != 0;
        return restart_radio_music(c, self_, in_game);
    }
    let mode = rd_audio(c, self_, |a| a.radio_mode_id);
    if mode != 1 && mode != 3 {
        return Ok(());
    }
    let in_game = gcall(c, SSX_IS_IN_GAME, [self_])? != 0;
    restart_radio_music(c, self_, in_game)
}

// --- Adapters. --------------------------------------------------------------------------------

fn a_ssx_audio_system_handle_music_trigger(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, rider, trigger) = (arg(c, 0), arg(c, 1), arg(c, 2));
    if ssx_audio_system_handle_music_trigger(c, self_, rider, trigger).is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_snd_bank_get_buffer(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (bank, size, flags) = (arg(c, 0), arg(c, 1), arg(c, 2));
    if let Ok(v) = snd_bank_get_buffer(c, bank, size, flags) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        ret(c);
    }
}

fn a_snd_bank_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this_, embedded, count, heap) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if let Ok(v) = snd_bank_man_ctor(c, this_, embedded, count, heap) {
        c.g[RA][0] = ra;
        set_ret(c, v);
        ret(c);
    }
}

fn a_snd_bank_man_load_bank_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, index, id, flag) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if snd_bank_man_load_bank_2(c, self_, index, id, flag).is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_snd_bank_man_load_bank_from_memory(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (self_, index, data, size) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if snd_bank_man_load_bank_from_memory(c, self_, index, data, size).is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_ssx_audio_system_set_request_playlist(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let self_ = arg(c, 0);
    let key = arg64(c, 1);
    if ssx_audio_system_set_request_playlist(c, self_, key).is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, adapter, name).
/// SndBankMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b9b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_ctor)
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
        let (this_, embedded, count, heap) = (x0, x1, x2, x3);
        if let Ok(v) = snd_bank_man_ctor(c, this_, embedded, count, heap) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetRequestPlaylist called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_set_request_playlist(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028c2d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_set_request_playlist)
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
        let self_ = x0;
        let key = ssx3_ee_rt::cpu::sx(x1);
        if ssx_audio_system_set_request_playlist(c, self_, key).is_ok() {
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBankMan_LoadBank called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_load_bank_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028bc58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_load_bank_2)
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
        let (self_, index, id, flag) = (x0, x1, x2, x3);
        if snd_bank_man_load_bank_2(c, self_, index, id, flag).is_ok() {
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBankMan_LoadBankFromMemory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_man_load_bank_from_memory(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028be60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_man_load_bank_from_memory)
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
        let (self_, index, data, size) = (x0, x1, x2, x3);
        if snd_bank_man_load_bank_from_memory(c, self_, index, data, size).is_ok() {
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_HandleMusicTrigger called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_handle_music_trigger(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028d988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_handle_music_trigger)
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
        let (self_, rider, trigger) = (x0, x1, x2);
        if ssx_audio_system_handle_music_trigger(c, self_, rider, trigger).is_ok() {
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndBank_GetBuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_bank_get_buffer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028b8d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_bank_get_buffer)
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
        let (bank, size, flags) = (x0, x1, x2);
        if let Ok(v) = snd_bank_get_buffer(c, bank, size, flags) {
            c.g[RA][0] = ra;
            set_ret(c, v);
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_d988,
        a_ssx_audio_system_handle_music_trigger,
        "SSXAudioSystem_HandleMusicTrigger",
    ),
    (0x0028_b8d8, a_snd_bank_get_buffer, "SndBank_GetBuffer"),
    (0x0028_b9b8, a_snd_bank_man_ctor, "SndBankMan_ctor"),
    (
        0x0028_bc58,
        a_snd_bank_man_load_bank_2,
        "SndBankMan_LoadBank",
    ),
    (
        0x0028_be60,
        a_snd_bank_man_load_bank_from_memory,
        "SndBankMan_LoadBankFromMemory",
    ),
    (
        0x0028_c2d0,
        a_ssx_audio_system_set_request_playlist,
        "SSXAudioSystem_SetRequestPlaylist",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through `fakes::boundary`,
// with the guest callees hooked as gated fakes (unique gate word DATA+0x2140).

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, fall_back, hook};

    /// The gate word of the fakes (the real bodies run while it is off).
    const GATE: u32 = DATA + 0x2140;
    const MAGIC: u32 = 0x5e20_0005;

    /// Fixture regions, inside `DATA+0x10000..DATA+0x40000`.
    const FIX: u32 = DATA + 0x1_0000;
    const SCRIPT: u32 = DATA + 0x3_8000;
    const SCRIPT_STEP: u32 = 0x60;
    const SCRIPT_CUR: u32 = 0x50;
    const JOURNAL: u32 = DATA + 0x3_c000;
    const RESULT: u32 = DATA + 0x3_f000;

    const ID_TGT_M20: u32 = 2;
    const ID_TGT_M18: u32 = 3;
    const ID_GET_INSTANCE: u32 = 4;
    const ID_CLEAR_TRIGGER: u32 = 5;
    const ID_FIND_RIDER: u32 = 6;
    const ID_PLAY_MUSIC: u32 = 7;
    const ID_IS_RACE: u32 = 8;
    const ID_SET_MUSIC_STATE: u32 = 9;
    const ID_ADD_TIMER: u32 = 10;
    const ID_START_NEXT_SONG: u32 = 11;
    const ID_START_TRIGGER: u32 = 12;
    const ID_CONFIRM_TRIGGER: u32 = 13;
    const ID_IS_EVENT4: u32 = 14;
    const ID_SET_ACTIVE_SONGS: u32 = 15;
    const ID_IS_IN_GAME: u32 = 16;
    const ID_GET_SONG_TAG: u32 = 17;
    const ID_IS_CURRENT_ACTIVE: u32 = 18;
    const ID_SELECT_RANDOM: u32 = 19;
    const ID_SOUND_MANAGER_CTOR: u32 = 20;
    const ID_LOAD_QUEUE_CTOR: u32 = 21;
    const ID_BANK_MONITOR_CTOR: u32 = 22;
    const ID_OPERATOR_NEW: u32 = 23;
    const ID_BANK_CTOR: u32 = 24;
    const ID_IS_LOADED: u32 = 25;
    const ID_CANCEL_BANK: u32 = 26;
    const ID_BANK_LOAD: u32 = 27;
    const ID_BANK_LOAD_FROM_MEMORY: u32 = 28;
    const ID_MEM_ALLOC: u32 = 29;

    // Real function addresses used as virtual-method stand-ins. The generated bodies at these
    // addresses read only `a0` (or `a0`..`a2` after the call setup), so the argument audit sees
    // no reads of extra lanes.
    const TGT_M20: u32 = 0x0028_f520;
    const TGT_M18: u32 = 0x0028_f200;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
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

    /// Answer the call (`V0` sign-extended) and clobber the caller-saved registers, as the
    /// real callees are free to do.
    fn reply(c: &mut Cpu, v: u32) {
        for r in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[r][0] = 0;
        }
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Journal the `t0`..`t3` lanes of the `n`th call (the oracle's call log compares only
    /// `a0`..`a3` and `f12`/`f13`).
    fn record_t(c: &mut Cpu) {
        let n = c.bus.read32(JOURNAL);
        c.bus.write32(JOURNAL, n.wrapping_add(1));
        let base = JOURNAL + 0x10 + (n & 15) * 0x20;
        for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(base + 8 * i as u32, c.g[r][0]);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        fall_back($c);
                        return;
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_tgt_m20 s07 OVERRIDE_0028F520 f_0028f520__generated |c| {
            let v = next_answer(c, ID_TGT_M20);
            reply(c, v)
        };
        fake_tgt_m18 s07 OVERRIDE_0028F200 f_0028f200__generated |c| {
            let v = next_answer(c, ID_TGT_M18);
            reply(c, v)
        };
        fake_get_instance s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            let v = next_answer(c, ID_GET_INSTANCE);
            reply(c, v)
        };
        fake_clear_trigger s07 OVERRIDE_0028D7D8 f_0028d7d8__generated |c| {
            let v = next_answer(c, ID_CLEAR_TRIGGER);
            reply(c, v)
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = next_answer(c, ID_FIND_RIDER);
            reply(c, v)
        };
        fake_play_music s07 OVERRIDE_0028CF98 f_0028cf98__generated |c| {
            record_t(c);
            let v = next_answer(c, ID_PLAY_MUSIC);
            reply(c, v)
        };
        fake_is_race s08 OVERRIDE_002A42C8 f_002a42c8__generated |c| {
            let v = next_answer(c, ID_IS_RACE);
            reply(c, v)
        };
        fake_set_music_state s07 OVERRIDE_0028DEF0 f_0028def0__generated |c| {
            let v = next_answer(c, ID_SET_MUSIC_STATE);
            reply(c, v)
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            record_t(c);
            let v = next_answer(c, ID_ADD_TIMER);
            reply(c, v)
        };
        fake_start_next_song s07 OVERRIDE_0028DF18 f_0028df18__generated |c| {
            let v = next_answer(c, ID_START_NEXT_SONG);
            reply(c, v)
        };
        fake_start_trigger s07 OVERRIDE_0028D630 f_0028d630__generated |c| {
            let v = next_answer(c, ID_START_TRIGGER);
            reply(c, v)
        };
        fake_confirm_trigger s07 OVERRIDE_0028D740 f_0028d740__generated |c| {
            let v = next_answer(c, ID_CONFIRM_TRIGGER);
            reply(c, v)
        };
        fake_is_event4 s08 OVERRIDE_002A4040 f_002a4040__generated |c| {
            let v = next_answer(c, ID_IS_EVENT4);
            reply(c, v)
        };
        fake_set_active_songs s08 OVERRIDE_002B4070 f_002b4070__generated |c| {
            let v = next_answer(c, ID_SET_ACTIVE_SONGS);
            reply(c, v)
        };
        fake_is_in_game s07 OVERRIDE_0028B1B0 f_0028b1b0__generated |c| {
            let v = next_answer(c, ID_IS_IN_GAME);
            reply(c, v)
        };
        fake_get_song_tag s08 OVERRIDE_002B49E0 f_002b49e0__generated |c| {
            let v = next_answer(c, ID_GET_SONG_TAG);
            reply(c, v)
        };
        fake_is_current_active s08 OVERRIDE_002B4AF0 f_002b4af0__generated |c| {
            let v = next_answer(c, ID_IS_CURRENT_ACTIVE);
            reply(c, v)
        };
        fake_select_random_song s07 OVERRIDE_0028D488 f_0028d488__generated |c| {
            let v = next_answer(c, ID_SELECT_RANDOM);
            reply(c, v)
        };
        fake_sound_manager_ctor s08 OVERRIDE_002ADE88 f_002ade88__generated |c| {
            let v = next_answer(c, ID_SOUND_MANAGER_CTOR);
            reply(c, v)
        };
        fake_load_queue_ctor s07 OVERRIDE_0028A058 f_0028a058__generated |c| {
            let v = next_answer(c, ID_LOAD_QUEUE_CTOR);
            reply(c, v)
        };
        fake_bank_monitor_ctor s08 OVERRIDE_002ACD08 f_002acd08__generated |c| {
            let v = next_answer(c, ID_BANK_MONITOR_CTOR);
            reply(c, v)
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let v = next_answer(c, ID_OPERATOR_NEW);
            reply(c, v)
        };
        fake_bank_ctor s07 OVERRIDE_0028B248 f_0028b248__generated |c| {
            let v = next_answer(c, ID_BANK_CTOR);
            reply(c, v)
        };
        fake_is_loaded s07 OVERRIDE_0028B830 f_0028b830__generated |c| {
            let v = next_answer(c, ID_IS_LOADED);
            reply(c, v)
        };
        fake_cancel_bank s07 OVERRIDE_0028A728 f_0028a728__generated |c| {
            let v = next_answer(c, ID_CANCEL_BANK);
            reply(c, v)
        };
        fake_bank_load s07 OVERRIDE_0028B320 f_0028b320__generated |c| {
            let v = next_answer(c, ID_BANK_LOAD);
            reply(c, v)
        };
        fake_bank_load_from_memory s07 OVERRIDE_0028B788 f_0028b788__generated |c| {
            let v = next_answer(c, ID_BANK_LOAD_FROM_MEMORY);
            reply(c, v)
        };
        fake_mem_alloc s06 OVERRIDE_00252FA0 f_00252fa0__generated |c| {
            let v = next_answer(c, ID_MEM_ALLOC);
            reply(c, v)
        };
    }

    // --- SndBank_GetBuffer / wrappers that journal the return value. ------------------------

    fn typed_get_buffer_wrap(c: &mut Cpu) {
        a_snd_bank_get_buffer(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Branches: +8 != 0 (no allocation, returns the existing buffer +0x10) and +8 == 0
    // (allocation through MEM_alloc(name, size, flags), stores buffer +0x10 and size +0x14).
    #[test]
    fn snd_bank_get_buffer_boundary() {
        fakes::boundary(typed_get_buffer_wrap, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x28b8d8, 0);
            arm(c);
            c.pc = 0x0028_b8d8;
            let bank = FIX + 0x1c000;
            let has = seed % 2 == 1;
            put32(c, bank + BANK_KIND, if has { r.next_u32() | 1 } else { 0 });
            put32(c, bank + BANK_MEM, r.next_u32());
            put32(c, bank + BANK_SIZE, r.next_u32());
            let size = r.next_u32() | 1;
            let flags = r.next_u32() | 1;
            let alloc = FIX + 0x1d000;
            script(c, ID_MEM_ALLOC, &[alloc]);
            put64(c, RESULT, 0);
            c.g[A0][0] = sx(bank);
            c.g[A1][0] = sx(size);
            c.g[A2][0] = sx(flags);
        });
    }

    // --- SndBankMan_ctor / wrapper journaling the returned this pointer. --------------------

    fn typed_ctor_wrap(c: &mut Cpu) {
        a_snd_bank_man_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Branches: embedded 0 and 1 (shared cSoundSys base constructed and its vtable written;
    // otherwise the stack vtable copy and slot-1 delta adjustment), counts 0, 1, 2 and 4
    // (empty loop and several bank ctors at +0x60 stride).
    #[test]
    fn snd_bank_man_ctor_boundary() {
        fakes::boundary(typed_ctor_wrap, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x28b9b8, 0);
            arm(c);
            c.pc = 0x0028_b9b8;
            let this_ = FIX + 0x10000;
            let embedded = (seed % 2) as u32;
            let count = [0u32, 1, 2, 4][((seed / 2) % 4) as usize];
            let heap = r.next_u32() | 1;
            let sub = FIX + 0x15000;
            put32(c, this_ + MAN_SOUND_SYS, sub);
            // The vtable bytes of the not-in-charge copy come from the (here zero) image.
            for i in (0..0x20u32).step_by(8) {
                put64(
                    c,
                    VTABLE_SOUND_SYS + i,
                    r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
                );
            }
            let bank_buf = FIX + 0x18000;
            script(c, ID_OPERATOR_NEW, &[bank_buf]);
            script(c, ID_SOUND_MANAGER_CTOR, &[0]);
            script(c, ID_LOAD_QUEUE_CTOR, &[0]);
            script(c, ID_BANK_MONITOR_CTOR, &[0]);
            script(c, ID_BANK_CTOR, &[0]);
            put64(c, RESULT, 0);
            // Half the seeds: the vbase word is a typed object before the ctor runs.
            if seed / 8 % 2 == 1 {
                ssx3_game_base::vbase::adopt_vbase(c, this_ + MAN_SOUND_SYS);
            }
            c.g[A0][0] = sx(this_);
            c.g[A1][0] = sx(embedded);
            c.g[A2][0] = sx(count);
            c.g[A3][0] = sx(heap);
        });
    }

    // --- SndBankMan_LoadBank. --------------------------------------------------------------

    // Branches: the slot already holds the name (only IsBankLoaded), and not loaded (cancel
    // and synchronous load with the main-memory flag); the index is 0..7 and the bank stride
    // 0x60 is exercised.
    #[test]
    fn snd_bank_man_load_bank_boundary() {
        fakes::boundary(a_snd_bank_man_load_bank_2, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x28bc58, 0);
            arm(c);
            c.pc = 0x0028_bc58;
            let self_ = FIX + 0x1a000;
            put32(c, self_ + MAN_BANKS, FIX + 0x1b000);
            let loaded = seed % 2 == 1;
            script(c, ID_IS_LOADED, &[loaded as u32]);
            script(c, ID_CANCEL_BANK, &[0]);
            script(c, ID_BANK_LOAD, &[0]);
            let index = (r.next_u32() % 8) as u32;
            let id = FIX + 0x1c000;
            let flag = r.next_u32() | 1;
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = sx(index);
            c.g[A2][0] = sx(id);
            c.g[A3][0] = sx(flag);
        });
    }

    // --- SndBankMan_LoadBankFromMemory. ----------------------------------------------------

    // Branches: none (always one Attach call); random slot index, data pointer and size.
    #[test]
    fn snd_bank_man_load_bank_from_memory_boundary() {
        fakes::boundary(a_snd_bank_man_load_bank_from_memory, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x28be60, 0);
            arm(c);
            c.pc = 0x0028_be60;
            let self_ = FIX + 0x1a000;
            put32(c, self_ + MAN_BANKS, FIX + 0x1b000);
            script(c, ID_BANK_LOAD_FROM_MEMORY, &[0]);
            let index = (r.next_u32() % 8) as u32;
            let data = FIX + 0x1d000;
            let size = r.next_u32() | 1;
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = sx(index);
            c.g[A2][0] = sx(data);
            c.g[A3][0] = sx(size);
        });
    }

    // --- SSXAudioSystem_SetRequestPlaylist. -----------------------------------------------

    // Branches: playlist unchanged and changed; radio modes 0,1,2,3,4,5; in-game false;
    // music-playing flag 0; GetSongTag in the peak-theme range (1..3) and outside; current
    // song active/inactive; tag equal to 0x12d or not; both restart paths (changed and
    // unchanged) reach PickRandomSong + StartLocationMusic. The changed comparison uses both
    // low-word and high-word differences (the key is 64-bit and passed in full to
    // SetActiveSongs).
    #[test]
    fn ssx_audio_system_set_request_playlist_boundary() {
        fakes::boundary(a_ssx_audio_system_set_request_playlist, 240, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x28c2d0, 0);
            arm(c);
            c.pc = 0x0028_c2d0;
            let self_ = FIX + 0x9000;
            let rep = seed / 24;
            let case = seed % 24;
            // (changed, mode, in_game, song_playing, tag, active)
            let (changed, mode, in_game, flag, tag, active): (bool, u32, bool, u32, u32, u32) =
                match case {
                    0 => (false, 0, true, 1, 0, 0),
                    1 => (false, 2, true, 1, 0, 0),
                    2 => (false, 4, true, 1, 0, 0),
                    3 => (false, 1, false, 1, 0, 0),
                    4 => (false, 3, true, 0, 0, 0),
                    5 => (false, 1, true, 1, 1, 0),
                    6 => (false, 3, true, 1, 2, 0),
                    7 => (false, 1, true, 1, 3, 0),
                    8 => (false, 3, true, 1, 0, 0),
                    9 => (false, 1, true, 1, 0x200, 1),
                    10 => (false, 3, true, 1, 0x12d, 1),
                    11 => (false, 1, true, 1, 0x200, 1),
                    12 => (true, 0, true, 1, 0, 0),
                    13 => (true, 2, true, 1, 0, 0),
                    14 => (true, 4, true, 1, 0, 0),
                    15 => (true, 5, true, 1, 0, 0),
                    16 => (true, 1, false, 1, 0, 0),
                    17 => (true, 3, true, 0, 0, 0),
                    18 => (true, 1, true, 1, 1, 0),
                    19 => (true, 1, true, 1, 3, 0),
                    20 => (true, 3, true, 1, 0, 0),
                    21 => (true, 1, true, 1, 0x200, 1),
                    22 => (true, 3, true, 1, 0x12d, 1),
                    _ => (true, 1, true, 1, 0x200, 1),
                };
            let key: u64 = r.next_u32() as u64 | ((r.next_u32() as u64) << 32);
            let stored = if changed {
                if rep % 2 == 0 {
                    key ^ 1
                } else {
                    key ^ 0x1_0000_0000
                }
            } else {
                key
            };
            put64(c, self_ + AUDIO_PLAYLIST_KEY, stored);
            put32(c, self_ + AUDIO_MODE, mode);
            put32(c, self_ + AUDIO_CUSTOM_MUSIC, flag);
            script(c, ID_SET_ACTIVE_SONGS, &[0]);
            script(c, ID_IS_IN_GAME, &[in_game as u32]);
            script(c, ID_GET_SONG_TAG, &[tag]);
            script(c, ID_IS_CURRENT_ACTIVE, &[active]);
            script(c, ID_SELECT_RANDOM, &[0]);
            script(c, ID_PLAY_MUSIC, &[0]);
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = key;
        });
    }

    // --- SSXAudioSystem_HandleMusicTrigger. -----------------------------------------------

    /// The fixture fields of the HandleMusicTrigger tests.
    struct HmtCase {
        state: i32,
        last_state: u32,
        value: u32,
        last_value: u32,
        clear: u32,
        find_match: bool,
        custom: u32,
        armed: u32,
        fade: u32,
        sms: u32,
        race: u32,
        event4: u32,
        null_trigger: bool,
    }

    fn hmt_case(case: u32) -> HmtCase {
        let mut h = HmtCase {
            state: 0,
            last_state: 0,
            value: 0,
            last_value: 0,
            clear: 1,
            find_match: true,
            custom: 0,
            armed: 0,
            fade: 0,
            sms: 1,
            race: 0,
            event4: 0,
            null_trigger: false,
        };
        match case {
            0 => h.null_trigger = true,
            1 => h.state = 1,
            2 => h.state = 2,
            3 => h.state = 3,
            4 => h.state = -2,
            5 => {
                h.state = -1;
                h.last_state = 1;
                h.clear = 0;
            }
            6 => {
                h.state = -1;
                h.last_state = 2;
                h.clear = 1;
            }
            7 => {
                h.state = -1;
                h.last_state = 0;
            }
            8 => {
                h.state = -1;
                h.last_state = 3;
            }
            9 => h.find_match = false,
            10 => {
                h.value = 0;
                h.custom = 0;
            }
            11 => {
                h.value = 0;
                h.custom = 1;
            }
            12 => {
                h.value = 0xb;
                h.race = 1;
                h.armed = 0;
            }
            13 => {
                h.value = 0xb;
                h.race = 1;
                h.armed = 1;
                h.sms = 0;
            }
            14 => {
                h.value = 0xb;
                h.race = 1;
                h.armed = 1;
                h.last_state = 0;
                h.last_value = 0xb;
            }
            15 => {
                h.value = 0xb;
                h.race = 1;
                h.armed = 1;
                h.last_state = 5;
            }
            16 => {
                h.value = 0xb;
                h.race = 0;
                h.armed = 0;
            }
            17 => {
                h.value = 0xb;
                h.race = 0;
                h.armed = 1;
                h.sms = 0;
            }
            18 => {
                h.value = 0xb;
                h.race = 0;
                h.armed = 1;
                h.last_state = 0;
                h.last_value = 0xb;
            }
            19 => {
                h.value = 0xb;
                h.race = 0;
                h.armed = 1;
                h.last_state = 7;
                h.fade = 0;
            }
            20 => {
                h.value = 0xb;
                h.race = 0;
                h.armed = 1;
                h.last_state = 0;
                h.last_value = 0xa;
                h.fade = 1;
            }
            21 => {
                h.value = 0xd;
                h.sms = 0;
            }
            22 => {
                h.value = 0xd;
                h.last_state = 0;
                h.last_value = 0xd;
            }
            23 => {
                h.value = 0xd;
                h.last_state = 9;
                h.race = 0;
            }
            24 => {
                h.value = 0xd;
                h.last_state = 0;
                h.last_value = 0xc;
                h.race = 1;
            }
            25 => {
                h.value = 0xe;
                h.sms = 0;
            }
            26 => {
                h.value = 0xf;
                h.last_state = 0;
                h.last_value = 0xf;
            }
            27 => {
                h.value = 0x10;
                h.last_state = 9;
                h.race = 1;
            }
            28 => {
                h.value = 0x11;
                h.last_state = 0;
                h.last_value = 0x10;
                h.race = 0;
            }
            29 => {
                h.value = 0x12;
                h.event4 = 0;
            }
            30 => {
                h.value = 0x12;
                h.event4 = 1;
                h.race = 1;
            }
            31 => {
                h.value = 0x12;
                h.event4 = 1;
                h.armed = 0;
            }
            32 => {
                h.value = 0x12;
                h.event4 = 1;
                h.armed = 1;
                h.sms = 0;
            }
            33 => {
                h.value = 0x12;
                h.event4 = 1;
                h.armed = 1;
                h.last_state = 0;
                h.last_value = 0x12;
            }
            34 => {
                h.value = 0x12;
                h.event4 = 1;
                h.armed = 1;
                h.last_state = 9;
            }
            35 => {
                h.value = 0x2a;
                h.last_state = 0;
                h.last_value = 0x2a;
            }
            36 => {
                h.value = 0x2a;
                h.last_state = 9;
            }
            37 => {
                h.value = 0x2a;
                h.last_state = 0;
                h.last_value = 0x29;
            }
            38 => {
                h.value = 0x2b;
            }
            _ => {
                h.value = 5;
            }
        }
        h
    }

    /// The trigger of the HandleMusicTrigger tests, its vtable slots (the old body's getters) and
    /// the field offsets those getters answered.
    const HMT_TRIGGER: u32 = FIX + 0x8000;
    const TRIGGER_SLOT_STATE: u32 = 0x8;
    const TRIGGER_SLOT_VALUE: u32 = 0x10;
    const TRIGGER_STATE: u32 = 0x8;
    const TRIGGER_VALUE: u32 = 0x10;
    /// The real getters of the two slots (`tWPInGameData_MusicTrigger::Type`, `::Value`).
    const GET_TYPE: u32 = 0x002c_1490;
    const GET_VALUE: u32 = 0x002c_1498;

    /// The calls of the trigger's two getters are not compared: the old body gets what the
    /// real getters answer, the address of the field.
    fn hmt_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let field = |off: u32| fakes::Map::Drop(sx((r[1] as u32).wrapping_add(off)));
        match r[0] as u32 {
            GET_TYPE => field(TRIGGER_STATE),
            GET_VALUE => field(TRIGGER_VALUE),
            _ => fakes::Map::Keep,
        }
    }

    // Branches: trigger null; states 1, 2, another positive, -1 with and without an active
    // last state (clear returning 0 disables remembering, nonzero remembers) and another
    // negative; state 0 with a different focused rider; every cue path (0 with and without
    // custom music, 0xb race/non-race with armed/SetMusicState/compare/fade timer variants,
    // 0xd with SetMusicState/compare/race/pending flag, 0xe..0x11 queued with store and
    // no-store variants, 0x12 with event-mode/race/armed/switch variants, 0x2a same and
    // changed, and two other cues), and the remember-state/value reads at the end. The trigger
    // is a `WpMusicTrigger`: half of the seeds adopt it and then change the block's bytes. The
    // old body's two getter calls (the slot-8 and slot-0x10 stand-ins, which answer the
    // addresses of the fields) are not compared, the typed side reads the fields.
    #[test]
    fn ssx_audio_system_handle_music_trigger_boundary() {
        fakes::boundary_mapped(
            a_ssx_audio_system_handle_music_trigger,
            320,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x28d988, 0);
                arm(c);
                c.pc = 0x0028_d988;
                let case = seed % 40;
                let h = hmt_case(case);
                let rep = seed / 40;
                let self_ = FIX + 0x1000;
                let trigger = HMT_TRIGGER;
                let trigger_vt = FIX + 0x8200;
                let music_vt = FIX + 0x8300;
                let rider = FIX + 0x8500;
                let instance = FIX + 0x8600;
                let player1 = FIX + 0x8700;
                let player2 = FIX + 0x8800;
                put32(c, self_ + AUDIO_MUSIC, player1);
                put32(c, player1, player2);
                put32(c, self_ + AUDIO_MUSIC_VT, music_vt);
                put32(c, self_ + AUDIO_CUSTOM_MUSIC, h.custom);
                put32(c, self_ + AUDIO_FADE_MODE, h.fade);
                put32(c, self_ + AUDIO_LAST_STATE, h.last_state);
                put32(c, self_ + AUDIO_LAST_VALUE, h.last_value);
                put32(c, self_ + AUDIO_ARMED, h.armed);
                put32(c, self_ + AUDIO_PAUSED, (rep & 1) as u32);
                put32(c, self_ + AUDIO_PENDING_ON, 0x1111_0000 + case);
                put32(c, self_ + AUDIO_PENDING_FLAG2, 0x2222_0000 + case);
                put32(c, self_ + AUDIO_PENDING_SET, 0x3333_0000 + case);
                put32(c, self_ + AUDIO_PENDING_CUE, 0x4444_0000 + case);
                put32(c, trigger + 4, trigger_vt);
                put32(c, trigger + TRIGGER_STATE, h.state as u32);
                put32(c, trigger + TRIGGER_VALUE, h.value);
                put32(c, trigger + 0xc, r.next_u32());
                put32(c, trigger + 0x14, r.next_u32());
                // Vtable slots: sign-extended deltas (including negative ones) and targets.
                let dbits = r.next_u32();
                let deltas = [
                    0,
                    0,
                    (((dbits >> 8) & 0x7) as i32 - 3) * 4,
                    (((dbits >> 12) & 0x7) as i32 - 3) * 4,
                ];
                put16(c, trigger_vt + TRIGGER_SLOT_STATE, deltas[0] as u16);
                put32(c, trigger_vt + TRIGGER_SLOT_STATE + 4, GET_TYPE);
                put16(c, trigger_vt + TRIGGER_SLOT_VALUE, deltas[1] as u16);
                put32(c, trigger_vt + TRIGGER_SLOT_VALUE + 4, GET_VALUE);
                if !h.null_trigger && r.next_u32() % 2 == 0 {
                    c.object::<WpMusicTrigger>(trigger);
                    put32(c, trigger + TRIGGER_STATE, !(h.state as u32));
                    put32(c, trigger + TRIGGER_VALUE, !h.value);
                }
                put16(c, music_vt + MUSIC_SLOT_20, deltas[2] as u16);
                put32(c, music_vt + MUSIC_SLOT_20 + 4, TGT_M20);
                put16(c, music_vt + MUSIC_SLOT_18, deltas[3] as u16);
                put32(c, music_vt + MUSIC_SLOT_18 + 4, TGT_M18);
                let find_ans = if h.find_match { rider } else { FIX + 0x8490 };
                script(c, ID_TGT_M20, &[0]);
                script(c, ID_TGT_M18, &[0]);
                script(c, ID_GET_INSTANCE, &[instance]);
                script(c, ID_CLEAR_TRIGGER, &[h.clear]);
                script(c, ID_FIND_RIDER, &[find_ans]);
                script(c, ID_PLAY_MUSIC, &[0]);
                script(c, ID_IS_RACE, &[h.race]);
                script(c, ID_SET_MUSIC_STATE, &[h.sms]);
                script(c, ID_ADD_TIMER, &[0]);
                script(c, ID_START_NEXT_SONG, &[0]);
                script(c, ID_START_TRIGGER, &[0]);
                script(c, ID_CONFIRM_TRIGGER, &[0]);
                script(c, ID_IS_EVENT4, &[h.event4]);
                // Half the reps: the two vbase words of the timer's chain are typed objects.
                if (rep >> 1) & 1 == 1 {
                    ssx3_game_base::vbase::adopt_vbases(c, 0, &[self_ + AUDIO_MUSIC, player1]);
                }
                c.g[A0][0] = sx(self_);
                c.g[A1][0] = sx(rider);
                c.g[A2][0] = if h.null_trigger { 0 } else { sx(trigger) };
            },
            hmt_map,
            &[],
        );
    }
}
