//! `soundsys_36` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-36`):
//! `SSXAudioSystem_PASay20C4`, `SSXAudioSystem_SectionSpeechTimerCallback`, `MIDIBanks_dtor`,
//! `MIDIBanks_PlayTimerCallback`, `PS2SoundManager_ReleaseSpuBlock`, `Audio_PushDefaultParams`
//! and `Audio_PushParamsBank`.
//!
//! The audio system, MIDI banks/sound manager, SPU block table and push-parameter queue stay
//! in guest RAM at their addresses and layout because other areas are still register-level;
//! fields are accessed through named offsets. Calls to every other function stay `gcall`/
//! `call_ptr` by address so the call logs match the old bodies' (the same-unit virtual target
//! is read from the rider speech object's vtable and goes through `call_ptr`). The two stack
//! vtable copies of `MIDIBanks_dtor` (`flags == 0`) are built at the old `0x90` frame base
//! from the real `.rodata` tables (`0x4839f0` / `0x483a10`), the accepted stack-vtable bridge.
//! `PS2SoundManager_ReleaseSpuBlock` keeps the old sorted free-list walks with
//! `back_edge_unwinds` at the old back-edge heads; its adapter hands non-entry resumes to
//! `jump_out`.
//!
//! Floats: none (the only FPU write is `mtc1 $0, $f12`, stored as zero bits at the old point).
//! Not reproduced on purpose: cycle charges, stack frames and register saves (apart from the
//! destructor's vtable frame), stale argument registers left for callees that do not read
//! them, and `v0` leftovers of void functions. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, Ps2SoundManager, SsxAudio, audio_vbase, read_audio, read_audio_base,
    read_ps2_sound_manager, with_audio, with_ps2_sound_manager,
};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::vbase;

use crate::soundsys_10::{bm, bm_mut, set_position};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_PA_SPEECH_ON: u32 = 0x0029_f128;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const IS_RACE_TYPE_4OR5: u32 = 0x002a_4248;
const IS_RACE_TYPE_6TO11: u32 = 0x002a_42c8;
const SPEECH_SYSTEM_IS_INSTANCE_READY: u32 = 0x002b_0e28;
const IS_TRACK_GROUP0_EVENT: u32 = 0x002a_4078;
const IS_EVENT_MODE4: u32 = 0x002a_4040;
const FIND_RIDER: u32 = 0x0028_5d98;
const RIDER_GET_PLAYER_CHARACTER_INFO: u32 = 0x0012_3168;
const SPEECH_SYSTEM_SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const GET_LANGUAGE_MASK: u32 = 0x0029_f198;
const GET_RIDER_VOICE_MASK: u32 = 0x002a_1d48;
const GET_FINISH_SPEECH_MASK: u32 = 0x002a_1e68;
const SPCH_MAKE_ID: u32 = 0x003d_8008;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;

const FREE_SPU_BLOCK: u32 = 0x002a_92f8;

const LIBC_MEMSET: u32 = 0x0041_6210;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the stream system's virtual-base word at `+0x118`
/// (`cMusicSys::_vb$10cStreamSys`, read with `audio_vbase`; its target's first word is the
/// `_vb$12cBankManager` word, read with `vbase`, whose `+0x1d8` is the bank monitor), the speech
/// system at `+0x5560`, and the section speech active word cleared by the timer callback at
/// `+0x5818`.
#[cfg(test)]
const SYS_STREAM: u32 = SsxAudio::MUSIC_SYS_VBASE;
const SYS_SPEECH: u32 = 0x5560;
const STREAM_INNER_MONITOR: u32 = 0x1d8;

/// `Rider`: the embedded speech object at `+0x6c0` and its vtable slot-7 delta at `+0x38` / `+0x3c`.
const RIDER_SPEECH_OBJ: u32 = 0x6c0;
const RIDER_VT_DELTA: u32 = 0x38;
const RIDER_VT_FN: u32 = 0x3c;

/// Globals: the speech post hook (`gp + 0x173c`), the 64-bit bank-monitor timer constant at
/// `0x4a36e8`, and the six-entry jump table at `0x4830f0`.
const GP_SPEECH_POST: u32 = 0x173c;
const TIMER_CONST_SAY: u32 = 0x004a_36e8;
const PA_SAY_JUMP_TABLE: u32 = 0x0048_30f0;
const PA_SAY_CASE_1: u32 = 0x002a_3684;
const PA_SAY_CASE_2: u32 = 0x002a_368c;
const PA_SAY_CASE_3: u32 = 0x002a_3694;
const PA_SAY_CASE_4: u32 = 0x002a_369c;
const PA_SAY_CASE_5: u32 = 0x002a_36a4;
const PA_SAY_CASE_6: u32 = 0x002a_36ac;
const PA_SAY_ENTRY: u32 = 0x002a_34d0;
const PA_SAY_END: u32 = 0x002a_3708;

/// `MIDIBanks` (the audio system): the sound-manager reference at `this + 0xc` (banks-system
/// vtable), the owner (bank manager) through the `cBankSys::_vb$12cBankManager` word at
/// `this + 0` (read with `audio_vbase`; vtable slots `+0xab0`/`+0x1d4`), the owner's
/// sound-manager reference through the `cSndPlayOpts::_vb$9cSoundSys` word at `owner + 0x1d8`
/// (read with `vbase`; vtable slot `+4`), and the allocated banks block at `this + 0x10`.
#[cfg(test)]
const MB_OWNER: u32 = SsxAudio::BANK_SYS_VBASE;
const MB_BANKSYS_VT: u32 = 0xc;
#[cfg(test)]
const MB_BANKS: u32 = 0x10;
const MB_OWNER_MONITOR: u32 = 0x1d8;
const MB_OWNER_VT_AB0: u32 = 0xab0;
const MB_OWNER_VT_1D4: u32 = 0x1d4;
const MB_SUB_VT: u32 = 0x4;
const VT_BANKSYS: u32 = 0x0048_3a48;
const VT_MIDI_SOUNDREF: u32 = 0x0048_39f0;
const VT_MIDI_BANKMANAGER: u32 = 0x0048_3a10;
const VT_BANK_MONITOR: u32 = 0x0048_3b48;
const GP_MIDI_SYS: u32 = 0x654;

/// `MIDIBanks_PlayTimerCallback`: the MIDI system singleton at `gp + 0x654` (the audio system),
/// its owner through the `cBankSys::_vb$12cBankManager` word at `+0` (read with `audio_vbase`),
/// the owner's inline monitor at `+0x1d8` (depth at `+0x1c` == owner `+0x1f4`, volume-control
/// pointer at `+0x214`, record base at monitor `+0x20` with `0x18`-byte stride, base-volume
/// pointer at monitor `+0x38`), and the callback object's fields `+0x18` (pointer), `+0x1c`/
/// `+0x20` (play params) and `+0x24` (base volume word).
const OBC_PTR: u32 = 0x18;
const OBC_PARAM_A: u32 = 0x1c;
const OBC_PARAM_B: u32 = 0x20;
const OBC_BASE_VOL: u32 = 0x24;
#[cfg(test)]
const OWNER_DEPTH: u32 = 0x1f4;
#[cfg(test)]
const OWNER_VOL_CONTROL: u32 = 0x214;
#[cfg(test)]
const MON_PARAMS: u32 = 0x20;
#[cfg(test)]
const HANDLE_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const MON_BASE_VOL: u32 = 0x38;
const MON_OFFSET: u32 = 0x1d8;
const PARAM_STRIDE: u32 = 0x18;

/// `PS2SoundManager`: SPU block entries start at `+0xc`, stride `0x18`; entry fields are the
/// self index (`+0`, used as a free-list link), the size/base word (`+4`), `+8`, `+0xc`, the
/// state flag (`+0x10`) and the sorted-list next index (`+0x14`); the sorted free-list head is
/// `+0x318`, and `+0x30c` is the boundary word compared against entry `+4`.
const SPU_ENTRIES: u32 = 0xc;
const SPU_ENTRY_STRIDE: u32 = 0x18;
const SPU_ENTRY_SELF: u32 = 0x0;
const SPU_ENTRY_WORD4: u32 = 0x4;
const SPU_ENTRY_STATE: u32 = 0x10;
const SPU_ENTRY_NEXT: u32 = 0x14;
#[cfg(test)]
const SPU_BOUNDARY: u32 = 0x30c;
#[cfg(test)]
const SPU_HEAD: u32 = 0x318;
const SPU_RELEASE_ENTRY: u32 = 0x002a_9128;
const SPU_RELEASE_END: u32 = 0x002a_9250;

/// Push-parameter queue: the audio handle's monitor through the `cBankSys::_vb$12cBankManager`
/// word at `+0` (read with `audio_vbase`), the bank/sound id arrays at `+4`/
/// `+8`; the monitor embeds the queue at `+0x1d8`, the 24-byte template at `+0x1dc`, the push
/// count at `+0x1f4` and the position array at `+0x1fc`. Queue-relative table pointers are
/// `+0x20` (records), `+0x34`, `+0x38`, `+0x3c`, and `+0x60..+0x84`; the 8-byte per-slot slots
/// start at `+0x40`.
#[cfg(test)]
const HANDLE_BANKS: u32 = 0x4;
const MON_QUEUE: u32 = 0x1d8;
const MON_TEMPLATE: u32 = 0x1dc;
#[cfg(test)]
const MON_PUSH_COUNT: u32 = 0x1f4;
#[cfg(test)]
const Q_RECORDS: u32 = 0x20;
#[cfg(test)]
const Q_TABLE34: u32 = 0x34;
#[cfg(test)]
const Q_TABLE38: u32 = 0x38;
#[cfg(test)]
const Q_TABLE3C: u32 = 0x3c;
const Q_SLOTS: u32 = 0x40;
#[cfg(test)]
const Q_TABLE60: u32 = 0x60;
#[cfg(test)]
const Q_TABLE64: u32 = 0x64;
#[cfg(test)]
const Q_TABLE68: u32 = 0x68;
#[cfg(test)]
const Q_TABLE6C: u32 = 0x6c;
#[cfg(test)]
const Q_TABLE70: u32 = 0x70;
#[cfg(test)]
const Q_TABLE74: u32 = 0x74;
#[cfg(test)]
const Q_TABLE78: u32 = 0x78;
#[cfg(test)]
const Q_TABLE7C: u32 = 0x7c;
#[cfg(test)]
const Q_TABLE80: u32 = 0x80;
#[cfg(test)]
const Q_TABLE84: u32 = 0x84;
const RECORD_SIZE: u32 = 0x18;

// --- Helpers. ----------------------------------------------------------------------------------

/// A word of the audio system around the play-option queue at `queue` (`monitor + 0x1d8`).
fn qd<T>(c: &mut Cpu, queue: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, queue, BANK_MONITOR, f)
}

/// A word of the monitor timer record `obj` (a `monitor_instance[i]` inside the audio system,
/// read through a peek).
fn obj_word(c: &mut Cpu, obj: u32, offset: u32) -> u32 {
    let at = obj.wrapping_add(offset);
    c.peek_at(&[at], |c| rd32(c, at))
}

/// The index of the node record at `node` in the sound manager at `this` (`mNodes[32]`), when it
/// is one.
fn node_index(this: u32, node: u32) -> Option<usize> {
    let off = node.wrapping_sub(this).wrapping_sub(SPU_ENTRIES);
    if off.is_multiple_of(SPU_ENTRY_STRIDE)
        && off / SPU_ENTRY_STRIDE < Ps2SoundManager::NODES as u32
    {
        Some((off / SPU_ENTRY_STRIDE) as usize)
    } else {
        None
    }
}

/// The word at `off` of the node record at `node` (the manager's `mNodes`, or a record
/// elsewhere, read through a peek).
fn node_get(c: &mut Cpu, this: u32, node: u32, off: u32) -> u32 {
    match node_index(this, node) {
        Some(i) => read_ps2_sound_manager(c, this, |m| {
            let n = &m.nodes[i];
            match off {
                SPU_ENTRY_SELF => n.index as u32,
                SPU_ENTRY_WORD4 => n.low_addr as u32,
                SPU_ENTRY_STATE => n.state as u32,
                _ => n.next as u32,
            }
        }),
        None => {
            let at = node.wrapping_add(off);
            c.peek_at(&[at], |c| rd32(c, at))
        }
    }
}

/// Set the word at `off` of the node record at `node`.
fn node_set(c: &mut Cpu, this: u32, node: u32, off: u32, value: u32) {
    match node_index(this, node) {
        Some(i) => with_ps2_sound_manager(c, this, |m| {
            let n = &mut m.nodes[i];
            let v = value as i32;
            match off {
                SPU_ENTRY_STATE => n.state = v,
                _ => n.next = v,
            }
        }),
        None => {
            let at = node.wrapping_add(off);
            c.lend_at(&[at], |c| wr32(c, at, value));
        }
    }
}

fn boundary_word(c: &mut Cpu, this: u32) -> u64 {
    read_ps2_sound_manager(c, this, |m| m.main_mem_high_addr as i64 as u64)
}

fn free_head(c: &mut Cpu, this: u32) -> i64 {
    read_ps2_sound_manager(c, this, |m| m.free_node_head as i64)
}

fn set_free_head(c: &mut Cpu, this: u32, value: u32) {
    with_ps2_sound_manager(c, this, |m| m.free_node_head = value as i32);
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
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `f` with whole 64-bit `a0`..`a3` (other lanes untouched) and return its whole `v0`.
fn call_a(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `f` with whole 64-bit `a0`..`a3`, `t0`..`t2` (t3 untouched), return its whole `v0`.
fn call_7(c: &mut Cpu, f: u32, a: [u64; 7]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `f` with whole 64-bit `a0`..`a3`, `t0`..`t3`, return its whole `v0`.
fn call_8(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- SSXAudioSystem_PASay20C4. -----------------------------------------------------------------

/// `int SSXAudioSystem_PASay20C4(SSXAudioSystem* self, rider, a2, a3)` (0x002a34d0): the PA
/// speech 0x20c4 path. When PA speech is on, replay is off and the race type is 4/5 with a
/// rider, arm the rider speech object's vtable slot-7 timer through the bank monitor; otherwise
/// gate on race type 6..11, instance readiness, track/event mode and rider character info, set
/// the speech context 0x20c4, and post the event with the language/voice/speech masks. Returns
/// 1 on success, or 0 when the speech instance is not ready.
pub fn ssx_audio_system_pa_say20_c4(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let this32 = this as u32;
    // IsPASpeechOn passes the four incoming lanes through untouched.
    call_a(c, IS_PA_SPEECH_ON, [this, a1, a2, a3])?;
    if c.g[V0][0] == 0 {
        return Ok(1);
    }
    call_a(c, IS_REPLAY_PLAYING, [this, a1, a2, a3])?;
    if c.g[V0][0] != 0 {
        return Ok(1);
    }
    call_a(c, IS_RACE_TYPE_4OR5, [this, a1, a2, a3])?;
    if c.g[V0][0] != 0 && a1 != 0 {
        let base = (a1 as u32).wrapping_add(RIDER_SPEECH_OBJ);
        let a1_arg = sx(base) as u64;
        let vt = rd32(c, base);
        let delta = c.lh(vt.wrapping_add(RIDER_VT_DELTA)) as u32;
        let target = rd32(c, vt.wrapping_add(RIDER_VT_FN));
        let this_arg = sx(base.wrapping_add(delta)) as u64;
        let stream = audio_vbase(c, this32, SsxAudio::MUSIC_SYS_VBASE);
        let inner = vbase(c, stream);
        let mon = sx(inner.wrapping_add(STREAM_INNER_MONITOR)) as u64;
        let v0 = call_a(c, target, [this_arg, a1_arg, a2, a3])?;
        let timer_arg = c.ld(TIMER_CONST_SAY);
        call_8(
            c,
            BANK_MONITOR_ADD_TIMER,
            [mon, 0x3e8, timer_arg, 0, v0, 0, 0, 0],
        )?;
        return Ok(1);
    }
    call_a(c, IS_RACE_TYPE_6TO11, [this, 0, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(1);
    }
    if a2 != 0 {
        let speech = sx(this32.wrapping_add(SYS_SPEECH)) as u64;
        call_a(c, SPEECH_SYSTEM_IS_INSTANCE_READY, [speech, 0, 0, 0])?;
        if c.g[V0][0] == 0 {
            return Ok(0);
        }
    }
    let finish_flag: u64;
    let s2: u64;
    if a1 != 0 {
        finish_flag = 1;
        s2 = a1;
    } else {
        call_a(c, IS_TRACK_GROUP0_EVENT, [this, 0, 0, 0])?;
        if c.g[V0][0] == 0 {
            return Ok(1);
        }
        call_a(c, IS_EVENT_MODE4, [this, 0, 0, 0])?;
        if c.g[V0][0] != 0 {
            return Ok(1);
        }
        call_a(c, FIND_RIDER, [this, a3, 0, 0])?;
        finish_flag = 0;
        s2 = c.g[V0][0];
    }
    call_a(c, RIDER_GET_PLAYER_CHARACTER_INFO, [s2, 0, 0, 0])?;
    if c.g[V0][0] != 0 {
        return Ok(1);
    }
    c.f[12] = 0;
    let speech = sx(this32.wrapping_add(SYS_SPEECH)) as u64;
    call_7(
        c,
        SPEECH_SYSTEM_SET_EVENT_CONTEXT,
        [speech, 0, 0x20c4, 0, 0xb, 0, 0],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(1);
    }
    call_a(c, GET_LANGUAGE_MASK, [this, 0, 0, 0])?;
    let language = c.g[V0][0];
    call_a(c, GET_RIDER_VOICE_MASK, [this, s2, 0, 0])?;
    let voice = c.g[V0][0];
    let speech_mask: u64;
    if finish_flag != 0 {
        call_a(c, GET_FINISH_SPEECH_MASK, [this, s2, 0, 0])?;
        speech_mask = c.g[V0][0];
    } else {
        let ranking = read_rider(c, s2 as u32, |r| r.race_ranking);
        if (0..6).contains(&ranking) {
            let idx = (ranking as u32) << 2;
            let entry = c.lw(PA_SAY_JUMP_TABLE.wrapping_add(idx));
            match entry as u32 {
                PA_SAY_CASE_1 => speech_mask = 1,
                PA_SAY_CASE_2 => speech_mask = 2,
                PA_SAY_CASE_3 => speech_mask = 4,
                PA_SAY_CASE_4 => speech_mask = 8,
                PA_SAY_CASE_5 => speech_mask = 0x10,
                PA_SAY_CASE_6 => speech_mask = 0x200,
                other => {
                    c.g[A0][0] = entry;
                    c.g[A1][0] = s2;
                    c.g[A2][0] = 0x20c4;
                    c.g[A3][0] = 0;
                    c.jump_out(other, PA_SAY_ENTRY, PA_SAY_END);
                    return Ok(c.g[V0][0]);
                }
            }
        } else {
            speech_mask = 0;
        }
    }
    let id = call_a(c, SPCH_MAKE_ID, [1, 0, 0x20c4, 0])?;
    let post = rd32(c, gp(c, GP_SPEECH_POST));
    call_8(c, post, [id, 3, language, voice, speech_mask, 0, 0, 0])?;
    Ok(1)
}

// --- SSXAudioSystem_SectionSpeechTimerCallback. ------------------------------------------------

/// `void SSXAudioSystem_SectionSpeechTimerCallback(SSXAudioSystem* self)` (0x002a4a68): clear
/// the section-speech-active word; returns 1 in `v0` as the old body does.
pub fn ssx_audio_system_section_speech_timer_callback(c: &mut Cpu, this: u32) -> u32 {
    with_audio(c, this, |a| a.scripted_dj_line = 0);
    1
}

// --- MIDIBanks_dtor. ---------------------------------------------------------------------------

/// `void MIDIBanks_dtor(MIDIBanks* self, int flags)` (0x002a82d8): reset the banks-system and
/// manager vtables, install the two stack vtable copies when `flags == 0`, free the banks
/// block, clear the MIDI singleton, shut down SNDMIDI, run the base destructor, and per flag
/// bit 1 destroy the bank manager and sound-manager reference, per bit 0 delete `self`.
pub fn midi_banks_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    // The `flags == 0` vtable copies live in this frame and their addresses stay in the
    // objects' vtable words: the whole old frame is lent, at its old size and offsets.
    scratch::lend(c, 0x90, |c, frame| -> R<()> {
        wr32(c, this.wrapping_add(MB_BANKSYS_VT), VT_BANKSYS);
        let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        let sub = vbase(c, owner.wrapping_add(MB_OWNER_MONITOR));
        wr32(c, sub.wrapping_add(MB_SUB_VT), VT_MIDI_SOUNDREF);
        let owner2 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        wr32(c, owner2.wrapping_add(MB_OWNER_VT_AB0), VT_BANK_MONITOR);
        let owner3 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        wr32(c, owner3.wrapping_add(MB_OWNER_VT_1D4), VT_MIDI_BANKMANAGER);
        if flags == 0 {
            let a1 = c.ld(VT_MIDI_SOUNDREF);
            let v1 = c.ld(VT_MIDI_SOUNDREF.wrapping_add(0x10));
            let a0 = c.ld(VT_MIDI_SOUNDREF.wrapping_add(0x18));
            let v0 = c.ld(VT_MIDI_SOUNDREF.wrapping_add(0x8));
            c.sd(frame, a1);
            c.sd(frame.wrapping_add(0x18), a0);
            c.sd(frame.wrapping_add(0x10), v1);
            c.sd(frame.wrapping_add(0x8), v0);

            let owner4 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let lhu_a = c.lhu(VT_MIDI_SOUNDREF.wrapping_add(0x8));
            let sub2 = vbase(c, owner4.wrapping_add(MB_OWNER_MONITOR));
            let t3 = c.ld(VT_MIDI_BANKMANAGER);
            c.sw(sub2.wrapping_add(MB_SUB_VT), frame as u64);
            let v1_m = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x28));
            let owner5 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let a3 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x8));
            let sub3 = vbase(c, owner5.wrapping_add(MB_OWNER_MONITOR));
            let t2 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x10));
            let t0 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x18));
            let a2 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x20));
            let a1_m = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x30));
            let delta1 = this.wrapping_sub(sub3.wrapping_sub(0x14));
            let a0_reg = (lhu_a as u32).wrapping_add(delta1);
            c.sd(frame.wrapping_add(0x28), a3);
            c.sd(frame.wrapping_add(0x48), v1_m);
            c.sh(frame.wrapping_add(0x8), a0_reg as u64);
            c.sd(frame.wrapping_add(0x20), t3);
            c.sd(frame.wrapping_add(0x30), t2);
            c.sd(frame.wrapping_add(0x38), t0);
            c.sd(frame.wrapping_add(0x40), a2);
            c.sd(frame.wrapping_add(0x50), a1_m);
            c.sw(
                owner5.wrapping_add(MB_OWNER_VT_1D4),
                frame.wrapping_add(0x20) as u64,
            );
            let lhu_b = c.lhu(VT_MIDI_BANKMANAGER.wrapping_add(0x8));
            let owner6 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let delta2 = this.wrapping_sub(owner6.wrapping_sub(0x1c));
            let v1_val = (lhu_b as u32).wrapping_add(delta2);
            c.sh(frame.wrapping_add(0x28), v1_val as u64);
        }
        let banks = read_audio(c, this, |a| a.midi_banks);
        if banks != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, banks)?;
        }
        wr32(c, gp(c, GP_MIDI_SYS), 0);
        ssx3_game_sys::snd_util::call_midi_shutdown(c)?;
        crate::soundsys::call_midi_banks_base_dtor(c, this, 0)?;
        if flags & 2 != 0 {
            let owner = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            crate::bankmanager_5::call_snd_bank_man_dtor(c, owner, 0)?;
            let owner2 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let sub = vbase(c, owner2.wrapping_add(MB_OWNER_MONITOR));
            crate::streamsys::call_sound_manager_ref_dtor(c, sub, 0)?;
        }
        if flags & 1 != 0 {
            ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
        }
        Ok(())
    })
}

// --- MIDIBanks_PlayTimerCallback. --------------------------------------------------------------

/// `void MIDIBanks_PlayTimerCallback(MIDIBanks*, CallbackObj* obj)` (0x002a8b28): push the
/// object's play params on the global MIDI system, store the object's pointer and base volume
/// in the owner's volume-control/base-volume tables at the current depth, clamp the base
/// volume word into the play-params record's first byte, play the bank and return 1.
pub fn midibanks_play_timer_callback(c: &mut Cpu, obj: u32) -> R<u32> {
    let mgr = rd32(c, gp(c, GP_MIDI_SYS));
    let a1 = obj_word(c, obj, OBC_PARAM_A);
    let a2 = obj_word(c, obj, OBC_PARAM_B);
    crate::soundsys_8::call_midi_banks_push_play_params(c, mgr, a1, a2)?;

    let mgr2 = rd32(c, gp(c, GP_MIDI_SYS));
    let v_obj18 = obj_word(c, obj, OBC_PTR);
    let owner = audio_vbase(c, mgr2, SsxAudio::BANK_SYS_VBASE);
    let depth = bm(c, owner, |a| a.opts_inst as u32);
    let vol_base = bm(c, owner, |a| a.opts_vol_control);
    wr32(c, vol_base.wrapping_add(depth.wrapping_shl(2)), v_obj18);

    let mgr3 = rd32(c, gp(c, GP_MIDI_SYS));
    let v_obj24 = obj_word(c, obj, OBC_BASE_VOL);
    let owner2 = audio_vbase(c, mgr3, SsxAudio::BANK_SYS_VBASE);
    let depth2 = bm(c, owner2, |a| a.opts_inst as u32);
    let mon = owner2.wrapping_add(MON_OFFSET);
    let base_vol = qd(c, mon, |a| a.opts_base_vol);
    wr32(c, base_vol.wrapping_add(depth2.wrapping_shl(2)), v_obj24);

    let depth3 = bm(c, owner2, |a| a.opts_inst as u32);
    let idx0 = qd(c, mon, |a| a.opts_inst as u32);
    let base0 = qd(c, mon, |a| a.opts_base_vol);
    let params_base = qd(c, mon, |a| a.opts_current);
    let rec_offset = depth3.wrapping_mul(PARAM_STRIDE);
    let word_addr = base0.wrapping_add(idx0.wrapping_shl(2));
    let word = c.lw(word_addr);
    let params_addr = params_base.wrapping_add(rec_offset);

    let volume: u32;
    if (word as i64) < 127 {
        let idx1 = qd(c, mon, |a| a.opts_inst as u32).wrapping_shl(2);
        let word1 = c.lw(base0.wrapping_add(idx1));
        if (word1 as i64) < 0 {
            volume = 0;
        } else {
            let idx2 = qd(c, mon, |a| a.opts_inst as u32).wrapping_shl(2);
            let word2 = c.lw(base0.wrapping_add(idx2));
            if (word2 as i64) < 127 {
                let idx3 = qd(c, mon, |a| a.opts_inst as u32).wrapping_shl(2);
                volume = c.lbu(base0.wrapping_add(idx3)) as u32;
            } else {
                volume = 0x7f;
            }
        }
    } else {
        let idx1 = qd(c, mon, |a| a.opts_inst as u32).wrapping_shl(2);
        let word1 = c.lw(base0.wrapping_add(idx1));
        if (word1 as i64) < 127 {
            let idx2 = qd(c, mon, |a| a.opts_inst as u32).wrapping_shl(2);
            volume = c.lbu(base0.wrapping_add(idx2)) as u32;
        } else {
            volume = 0x7f;
        }
    }
    c.sb(params_addr, volume as u64);
    let mgr4 = rd32(c, gp(c, GP_MIDI_SYS));
    crate::soundsys_35::call_midi_banks_play(c, mgr4)?;
    Ok(1)
}

// --- PS2SoundManager_ReleaseSpuBlock. ----------------------------------------------------------

/// `void PS2SoundManager_ReleaseSpuBlock(PS2SoundManager* self, int block)` (0x002a9128): mark
/// the SPU block free, release it through `FreeSpuBlock`, and either free the matching prefix
/// blocks of the free list or insert the block into the size-sorted free list at `+0x318`.
pub fn ps2_sound_manager_release_spu_block(c: &mut Cpu, this: u32, block: u32) -> R<()> {
    let entry = this
        .wrapping_add(block.wrapping_mul(SPU_ENTRY_STRIDE))
        .wrapping_add(SPU_ENTRIES);
    node_set(c, this, entry, SPU_ENTRY_STATE, 1);
    let e4 = sx(node_get(c, this, entry, SPU_ENTRY_WORD4));
    let boundary = boundary_word(c, this);
    if e4 == boundary {
        gcall(c, FREE_SPU_BLOCK, [this, entry, 0x18])?;
        let head = free_head(c, this);
        if head < 0 {
            return Ok(());
        }
        let mut scaled = (head as u32).wrapping_mul(SPU_ENTRY_STRIDE);
        loop {
            let boundary = boundary_word(c, this);
            let cur = this.wrapping_add(scaled).wrapping_add(SPU_ENTRIES);
            let v1 = sx(node_get(c, this, cur, SPU_ENTRY_WORD4));
            if v1 != boundary {
                return Ok(());
            }
            let next = node_get(c, this, cur, SPU_ENTRY_NEXT);
            set_free_head(c, this, next);
            gcall(c, FREE_SPU_BLOCK, [this, cur, 0x18])?;
            let head2 = free_head(c, this);
            let next_scaled = (head2 as u32).wrapping_mul(SPU_ENTRY_STRIDE);
            if head2 < 0 {
                return Ok(());
            }
            if back_edge_unwinds(c, 0x002a_9180) {
                return Err(Unwound);
            }
            scaled = next_scaled;
        }
    }
    let head = free_head(c, this);
    let mut scaled = (head as u32).wrapping_mul(SPU_ENTRY_STRIDE);
    if head < 0 {
        let entry_idx = node_get(c, this, entry, SPU_ENTRY_SELF);
        node_set(c, this, entry, SPU_ENTRY_NEXT, head as u32);
        set_free_head(c, this, entry_idx);
        return Ok(());
    }
    let mut prev: u32 = 0;
    loop {
        let cur = this.wrapping_add(scaled).wrapping_add(SPU_ENTRIES);
        let cur4 = sx(node_get(c, this, cur, SPU_ENTRY_WORD4)) as i64;
        if (e4 as i64) < cur4 {
            if prev != 0 {
                let next_prev = node_get(c, this, prev, SPU_ENTRY_NEXT);
                if back_edge_unwinds(c, 0x002a_91c8) {
                    return Err(Unwound);
                }
                let entry_idx = node_get(c, this, entry, SPU_ENTRY_SELF);
                node_set(c, this, entry, SPU_ENTRY_NEXT, next_prev);
                node_set(c, this, prev, SPU_ENTRY_NEXT, entry_idx);
            } else {
                let entry_idx = node_get(c, this, entry, SPU_ENTRY_SELF);
                node_set(c, this, entry, SPU_ENTRY_NEXT, head as u32);
                set_free_head(c, this, entry_idx);
            }
            return Ok(());
        }
        let next_word = sx(node_get(c, this, cur, SPU_ENTRY_NEXT));
        let next_scaled = (next_word as u32).wrapping_mul(SPU_ENTRY_STRIDE);
        if (next_word as i64) < 0 {
            if back_edge_unwinds(c, 0x002a_91d8) {
                return Err(Unwound);
            }
            let entry_idx = node_get(c, this, entry, SPU_ENTRY_SELF);
            node_set(c, this, cur, SPU_ENTRY_NEXT, entry_idx);
            node_set(c, this, entry, SPU_ENTRY_NEXT, 0xffff_ffff);
            return Ok(());
        }
        prev = cur;
        if back_edge_unwinds(c, 0x002a_91f8) {
            return Err(Unwound);
        }
        scaled = next_scaled;
    }
}

// --- Audio_PushDefaultParams / Audio_PushParamsBank. -------------------------------------------

/// One default parameter-table write: re-read the count and the table pointer (`field`) at each
/// store.
fn store_param(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let base = bm(c, monitor, field);
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The inlined push-parameter sequence shared by `Audio_PushDefaultParams` and
/// `Audio_PushParamsBank` (and the variants in `soundsys_37`).
fn push_play_record(c: &mut Cpu, monitor: u32) -> R<()> {
    let queue = monitor.wrapping_add(MON_QUEUE);
    let count = bm(c, monitor, |a| a.opts_inst as u32).wrapping_add(1);
    bm_mut(c, monitor, |a| a.opts_inst = count as i32);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let q0 = crate::guest::Addr(monitor.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let q1 = crate::guest::Addr(monitor.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = crate::guest::Addr(monitor.wrapping_add(MON_TEMPLATE + 0x10)).read_u64_unaligned(c);
    crate::guest::Addr(record).write_u64_unaligned(c, q0);
    crate::guest::Addr(record.wrapping_add(8)).write_u64_unaligned(c, q1);
    crate::guest::Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, q2);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_position(c, monitor, count, 0);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let t34 = bm(c, monitor, |a| a.opts_pos_static);
    wr32(c, t34.wrapping_add(count.wrapping_shl(2)), 0);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let t38 = bm(c, monitor, |a| a.opts_base_vol);
    let t38_entry = t38.wrapping_add(count.wrapping_shl(2));
    let first_byte = c.lb(record) as u32;
    wr32(c, t38_entry, first_byte);

    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let t3c = bm(c, monitor, |a| a.opts_vol_control);
    wr32(c, t3c.wrapping_add(count.wrapping_shl(2)), 0);

    // memset of the callback slot of the new entry.
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slot = queue
        .wrapping_add(count.wrapping_shl(3))
        .wrapping_add(Q_SLOTS);
    let records = bm(c, monitor, |a| a.opts_current);
    c.lend_at(&[slot], |c| {
        gcall(c, LIBC_MEMSET, [slot, 0, 8, t38_entry, records, 0x18])
    })?;

    store_param(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_radius, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_delay, 4, 4, 0);
    store_param(c, monitor, |a| a.opts_delay, 4, 0, 0x64);
    store_param(c, monitor, |a| a.opts_delay, 4, 8, 0x5a);
    store_param(c, monitor, |a| a.opts_delay, 4, 0xc, 0x32);
    store_param(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    store_param(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    store_param(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    Ok(())
}

/// `void Audio_PushDefaultParams(Handle* handle)` (0x002b9ff8): push a default parameter record
/// onto the monitor embedded in `*handle`.
pub fn audio_push_default_params(c: &mut Cpu, handle: u32) -> R<()> {
    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    push_play_record(c, monitor)
}

/// `void Audio_PushParamsBank(Handle* handle, int bank)` (0x002ba208): push a default record,
/// then store `bank` into the handle's bank-id array at the new slot.
pub fn audio_push_params_bank(c: &mut Cpu, handle: u32, bank: u32) -> R<()> {
    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    push_play_record(c, monitor)?;
    let monitor = audio_vbase(c, handle, SsxAudio::BANK_SYS_VBASE);
    let arr = read_audio(c, handle, |a| a.bank_sys_bank);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    wr32(c, arr.wrapping_add(count.wrapping_shl(2)), bank);
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_pa_say20_c4(c: &mut Cpu) {
    if c.pc != PA_SAY_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, PA_SAY_ENTRY, PA_SAY_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = ssx_audio_system_pa_say20_c4(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_section_speech_timer_callback(c: &mut Cpu) {
    let v = ssx_audio_system_section_speech_timer_callback(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_midi_banks_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = midi_banks_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_midibanks_play_timer_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = midibanks_play_timer_callback(c, arg(c, 1));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_sound_manager_release_spu_block(c: &mut Cpu) {
    if c.pc != SPU_RELEASE_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, SPU_RELEASE_ENTRY, SPU_RELEASE_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = ps2_sound_manager_release_spu_block(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_audio_push_default_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = audio_push_default_params(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_audio_push_params_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = audio_push_params_bank(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_PASay20C4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_pa_say20_c4(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a34d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_pa_say20_c4)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
        if c.pc != PA_SAY_ENTRY {
            let pc = c.pc;
            c.jump_out(pc, PA_SAY_ENTRY, PA_SAY_END);
            return;
        }
        let ra = c.g[RA][0];
        let r = ssx_audio_system_pa_say20_c4(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        if let Ok(v) = r {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_34d0,
        a_ssx_audio_system_pa_say20_c4,
        "SSXAudioSystem_PASay20C4",
    ),
    (
        0x002a_4a68,
        a_ssx_audio_system_section_speech_timer_callback,
        "SSXAudioSystem_SectionSpeechTimerCallback",
    ),
    (0x002a_82d8, a_midi_banks_dtor, "MIDIBanks_dtor"),
    (
        0x002a_8b28,
        a_midibanks_play_timer_callback,
        "MIDIBanks_PlayTimerCallback",
    ),
    (
        0x002a_9128,
        a_ps2_sound_manager_release_spu_block,
        "PS2SoundManager_ReleaseSpuBlock",
    ),
    (
        0x002b_9ff8,
        a_audio_push_default_params,
        "Audio_PushDefaultParams",
    ),
    (
        0x002b_a208,
        a_audio_push_params_bank,
        "Audio_PushParamsBank",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the virtual-base words at `words` (their blocks made stale) on about half the
    /// seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &at in words {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    // The offsets of typed fields, to fill the block.
    const RIDER_SPEECH_INDEX: u32 = 0xec;

    const GATE: u32 = DATA + 0x2510;
    const MAGIC: u32 = 0x5e20_0042;
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x10000;
    const JOURNAL: u32 = DATA + 0x10400;

    const J_SET_T0: u32 = JOURNAL;
    const J_SET_T1: u32 = JOURNAL + 8;
    const J_SET_T2: u32 = JOURNAL + 0x10;
    const J_TIMER_T0: u32 = JOURNAL + 0x18;
    const J_TIMER_T1: u32 = JOURNAL + 0x20;
    const J_TIMER_T2: u32 = JOURNAL + 0x28;
    const J_TIMER_T3: u32 = JOURNAL + 0x30;
    const J_POST_A0: u32 = JOURNAL + 0x38;
    const J_POST_A1: u32 = JOURNAL + 0x40;
    const J_POST_A2: u32 = JOURNAL + 0x48;
    const J_POST_A3: u32 = JOURNAL + 0x50;
    const J_POST_T0: u32 = JOURNAL + 0x58;

    const CFG_PA_ON: u32 = 0x00;
    const CFG_REPLAY: u32 = 0x08;
    const CFG_RACE45: u32 = 0x10;
    const CFG_RACE6_11: u32 = 0x18;
    const CFG_INSTANCE_READY: u32 = 0x20;
    const CFG_TRACK_GROUP0: u32 = 0x28;
    const CFG_EVENT_MODE4: u32 = 0x30;
    const CFG_FIND_RIDER: u32 = 0x38;
    const CFG_RIDER_INFO: u32 = 0x40;
    const CFG_SET_CTX: u32 = 0x48;
    const CFG_LANG: u32 = 0x50;
    const CFG_VOICE: u32 = 0x58;
    const CFG_FINISH: u32 = 0x60;
    const CFG_MAKE_ID: u32 = 0x68;
    const CFG_VIRTUAL: u32 = 0x70;
    const CFG_ADD_TIMER: u32 = 0x78;
    const CFG_POST: u32 = 0x80;

    const SELF_PA: u32 = DATA + 0x18000;
    const STREAM_PA: u32 = DATA + 0x1c000;
    const INNER_PA: u32 = DATA + 0x1c100;
    const RIDER_PA: u32 = DATA + 0x20000;
    const RIDER_VT_PA: u32 = DATA + 0x22000;
    const POST_HOOK: u32 = 0x003d_76f0;
    const VIRTUAL_TARGET: u32 = 0x002a_3170;

    const DT_THIS: u32 = DATA + 0x20000;
    const DT_OWNER: u32 = DATA + 0x21000;
    const DT_SUB: u32 = DATA + 0x22000;

    const MT_MGR: u32 = DATA + 0x20000;
    const MT_OWNER: u32 = DATA + 0x21000;
    const MT_OBJ: u32 = DATA + 0x22000;
    const MT_VOL: u32 = DATA + 0x23000;
    const MT_BASE: u32 = DATA + 0x24000;
    const MT_PARAMS: u32 = DATA + 0x25000;

    const RL_THIS: u32 = DATA + 0x20000;

    const HD_HANDLE: u32 = DATA + 0x11000;
    const HD_OBJ: u32 = DATA + 0x12000;
    const HD_BANK_ARR: u32 = DATA + 0x13000;
    const HD_SOUND_ARR: u32 = DATA + 0x13400;
    const HD_T34: u32 = DATA + 0x14000;
    const HD_T38: u32 = DATA + 0x14400;
    const HD_T3C: u32 = DATA + 0x14800;
    const HD_T60: u32 = DATA + 0x14c00;
    const HD_T64: u32 = DATA + 0x15000;
    const HD_T68: u32 = DATA + 0x15400;
    const HD_T6C: u32 = DATA + 0x15800;
    const HD_T70: u32 = DATA + 0x15c00;
    const HD_T74: u32 = DATA + 0x16000;
    const HD_T78: u32 = DATA + 0x16400;
    const HD_T7C: u32 = DATA + 0x16800;
    const HD_T80: u32 = DATA + 0x16c00;
    const HD_T84: u32 = DATA + 0x17000;
    const HD_RECORDS: u32 = DATA + 0x18000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn set_cfg(c: &mut Cpu, off: u32, v: u64) {
        c.bus.write64(CFG + off, v);
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name));
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ARMED: std::sync::Once = std::sync::Once::new();
                ARMED.call_once(|| {
                    $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_pa_speech_on s08 OVERRIDE_0029F128 f_0029f128__generated |c| {
            { let v = cfg64(c, CFG_PA_ON); answer64(c, v) }
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            { let v = cfg64(c, CFG_REPLAY); answer64(c, v) }
        };
        fake_race45 s08 OVERRIDE_002A4248 f_002a4248__generated |c| {
            { let v = cfg64(c, CFG_RACE45); answer64(c, v) }
        };
        fake_race6_11 s08 OVERRIDE_002A42C8 f_002a42c8__generated |c| {
            { let v = cfg64(c, CFG_RACE6_11); answer64(c, v) }
        };
        fake_instance_ready s08 OVERRIDE_002B0E28 f_002b0e28__generated |c| {
            { let v = cfg64(c, CFG_INSTANCE_READY); answer64(c, v) }
        };
        fake_track_group0 s08 OVERRIDE_002A4078 f_002a4078__generated |c| {
            { let v = cfg64(c, CFG_TRACK_GROUP0); answer64(c, v) }
        };
        fake_event_mode4 s08 OVERRIDE_002A4040 f_002a4040__generated |c| {
            { let v = cfg64(c, CFG_EVENT_MODE4); answer64(c, v) }
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            { let v = cfg64(c, CFG_FIND_RIDER); answer64(c, v) }
        };
        fake_rider_info s00 OVERRIDE_00123168 f_00123168__generated |c| {
            { let v = cfg64(c, CFG_RIDER_INFO); answer64(c, v) }
        };
        fake_set_event_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            put64(c, J_SET_T0, c.g[T0][0]);
            put64(c, J_SET_T1, c.g[T1][0]);
            put64(c, J_SET_T2, c.g[T2][0]);
            { let v = cfg64(c, CFG_SET_CTX); answer64(c, v) }
        };
        fake_get_language s08 OVERRIDE_0029F198 f_0029f198__generated |c| {
            { let v = cfg64(c, CFG_LANG); answer64(c, v) }
        };
        fake_get_voice s08 OVERRIDE_002A1D48 f_002a1d48__generated |c| {
            { let v = cfg64(c, CFG_VOICE); answer64(c, v) }
        };
        fake_get_finish s08 OVERRIDE_002A1E68 f_002a1e68__generated |c| {
            { let v = cfg64(c, CFG_FINISH); answer64(c, v) }
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            { let v = cfg64(c, CFG_MAKE_ID); answer64(c, v) }
        };
        fake_virtual s08 OVERRIDE_002A3170 f_002a3170__generated |c| {
            { let v = cfg64(c, CFG_VIRTUAL); answer64(c, v) }
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            put64(c, J_TIMER_T0, c.g[T0][0]);
            put64(c, J_TIMER_T1, c.g[T1][0]);
            put64(c, J_TIMER_T2, c.g[T2][0]);
            put64(c, J_TIMER_T3, c.g[T3][0]);
            { let v = cfg64(c, CFG_ADD_TIMER); answer64(c, v) }
        };
        fake_post_hook s14 OVERRIDE_003D76F0 f_003d76f0__generated |c| {
            put64(c, J_POST_A0, c.g[A0][0]);
            put64(c, J_POST_A1, c.g[A1][0]);
            put64(c, J_POST_A2, c.g[A2][0]);
            put64(c, J_POST_A3, c.g[A3][0]);
            put64(c, J_POST_T0, c.g[T0][0]);
            { let v = cfg64(c, CFG_POST); answer64(c, v) }
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            answer64(c, 0)
        };
        fake_sndmidi_shutdown s13 OVERRIDE_003B9880 f_003b9880__generated |c| {
            answer64(c, 0)
        };
        fake_midi_base_dtor s07 OVERRIDE_0028FEA0 f_0028fea0__generated |c| {
            answer64(c, 0)
        };
        fake_sndbankman_dtor s07 OVERRIDE_0028BB10 f_0028bb10__generated |c| {
            answer64(c, 0)
        };
        fake_smref_dtor s08 OVERRIDE_002ADEE8 f_002adee8__generated |c| {
            answer64(c, 0)
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer64(c, 0)
        };
        fake_push_play_params s08 OVERRIDE_002A8450 f_002a8450__generated |c| {
            answer64(c, 0)
        };
        fake_midi_play s08 OVERRIDE_002A86B8 f_002a86b8__generated |c| {
            answer64(c, 0)
        };
        fake_free_spu_block s08 OVERRIDE_002A92F8 f_002a92f8__generated |c| {
            answer64(c, 0)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let ch = c.g[A1][0];
            let n = c.g[A2][0] as u32;
            for i in 0..n.min(0x100) {
                c.sb(dst.wrapping_add(i), ch);
            }
            answer64(c, dst as u64)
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

    fn run_leaf(typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_SectionSpeechTimerCallback. --------------------------------------------

    wrapped!(
        new_section_cb,
        a_ssx_audio_system_section_speech_timer_callback
    );

    // One branch: the word at this + 0x5818 is replaced with 0; v0 = 1. High bits of a0 are
    // ignored (the old body uses the low 32 bits).
    #[test]
    fn ssx_audio_system_section_speech_timer_callback_boundary() {
        run_leaf(new_section_cb, 40, &|c, r, seed| {
            c.pc = 0x002a_4a68;
            let this = DATA + 0x20000 + 0x200 * (seed % 8);
            put32(c, this + 0x5814, r.next_u32());
            put32(c, this + 0x5818, r.next_u32() | 1);
            put32(c, this + 0x581c, r.next_u32());
            c.g[A0][0] = (sx(this) as u64) | if seed % 4 == 0 { 1u64 << 32 } else { 0 };
        });
    }

    // --- SSXAudioSystem_PASay20C4. -------------------------------------------------------------

    wrapped!(new_pa_say, a_ssx_audio_system_pa_say20_c4);

    fn fixture_pa(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let case = seed % 32;
        let sub = seed / 32;

        for off in (0u32..0x88).step_by(8) {
            set_cfg(c, off, 0);
        }
        set_cfg(c, CFG_PA_ON, 1);
        set_cfg(c, CFG_LANG, rand64(r) | (1 << 32) | 1);
        set_cfg(c, CFG_VOICE, rand64(r) | (1 << 36) | 1);
        set_cfg(c, CFG_FINISH, rand64(r) | (1 << 34) | 1);
        set_cfg(c, CFG_MAKE_ID, rand64(r) | (1 << 33));
        set_cfg(c, CFG_VIRTUAL, rand64(r) | (1 << 37));
        set_cfg(c, CFG_ADD_TIMER, rand64(r) | (1 << 35));
        set_cfg(c, CFG_POST, rand64(r));
        set_cfg(c, CFG_SET_CTX, 1);

        put32(c, SELF_PA + SYS_STREAM, STREAM_PA);
        put32(c, STREAM_PA, INNER_PA);
        put64(c, TIMER_CONST_SAY, rand64(r) | (1 << 40));
        put_words(
            c,
            PA_SAY_JUMP_TABLE,
            &[
                PA_SAY_CASE_1,
                PA_SAY_CASE_2,
                PA_SAY_CASE_3,
                PA_SAY_CASE_4,
                PA_SAY_CASE_5,
                PA_SAY_CASE_6,
            ],
        );
        let deltas: [u16; 5] = [0, 4, 0xfffc, 0x8000, 0x7ffc];
        put16(
            c,
            RIDER_VT_PA.wrapping_add(RIDER_VT_DELTA),
            deltas[(sub as usize) % deltas.len()],
        );
        put32(c, RIDER_VT_PA.wrapping_add(RIDER_VT_FN), VIRTUAL_TARGET);
        put32(c, RIDER_PA + RIDER_SPEECH_OBJ, RIDER_VT_PA);
        put32(c, RIDER_PA + RIDER_SPEECH_INDEX, 0);
        put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), POST_HOOK);

        let mut a1: u64 = 0;
        let mut a2: u64 = 0;
        let a3: u64 = rand64(r);
        match case {
            0 => set_cfg(c, CFG_PA_ON, 0),
            1 => set_cfg(c, CFG_REPLAY, 0x1_0000_0000),
            2 => {
                set_cfg(c, CFG_RACE45, 1);
                set_cfg(c, CFG_RACE6_11, 1);
            }
            3 => {
                set_cfg(c, CFG_RACE6_11, 1);
            }
            4 | 5 | 6 | 7 => {
                set_cfg(c, CFG_RACE45, 1);
                a1 = match case {
                    4 => {
                        if sub % 2 == 0 {
                            (RIDER_PA as u64) | 0x1_0000_0000
                        } else {
                            RIDER_PA as u64
                        }
                    }
                    5 => RIDER_PA as u64,
                    6 => (RIDER_PA as u64) | 0x1_0000_0000,
                    _ => 0x1_0000_0000,
                };
                a2 = rand64(r);
            }
            8 => {
                set_cfg(c, CFG_RACE45, 1);
                set_cfg(c, CFG_RACE6_11, 0);
                a2 = 0x1_0000_0000;
                set_cfg(c, CFG_INSTANCE_READY, 0);
            }
            9 => {
                set_cfg(c, CFG_RACE6_11, 0);
                a2 = rand64(r) | 1;
                set_cfg(c, CFG_INSTANCE_READY, 0);
            }
            10 => {
                set_cfg(c, CFG_RACE6_11, 0);
                a2 = rand64(r) | 1;
                set_cfg(c, CFG_INSTANCE_READY, 1);
                a1 = (RIDER_PA as u64) | 0x1_0000_0000;
                set_cfg(c, CFG_RIDER_INFO, 1);
            }
            11 => {
                set_cfg(c, CFG_RACE6_11, 0);
                a2 = rand64(r) | 1;
                set_cfg(c, CFG_INSTANCE_READY, 1);
                a1 = RIDER_PA as u64;
                set_cfg(c, CFG_RIDER_INFO, 0);
                set_cfg(c, CFG_SET_CTX, 0);
            }
            12 => {
                set_cfg(c, CFG_RACE6_11, 0);
                a1 = RIDER_PA as u64;
                set_cfg(c, CFG_RIDER_INFO, 0);
                set_cfg(c, CFG_SET_CTX, 0x1_0000_0000);
            }
            13 => {
                set_cfg(c, CFG_RACE6_11, 0);
                a1 = (RIDER_PA as u64) | 0x2_0000_0000;
                set_cfg(c, CFG_RIDER_INFO, 0);
                set_cfg(c, CFG_SET_CTX, rand64(r) | 1);
            }
            14 => {
                set_cfg(c, CFG_TRACK_GROUP0, 0);
            }
            15 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0x1_0000_0000);
            }
            16 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0);
                set_cfg(c, CFG_FIND_RIDER, rand64(r) | 1);
                set_cfg(c, CFG_RIDER_INFO, rand64(r) | 1);
            }
            17 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0);
                set_cfg(c, CFG_FIND_RIDER, RIDER_PA as u64);
                set_cfg(c, CFG_RIDER_INFO, 0);
                set_cfg(c, CFG_SET_CTX, 0);
            }
            18..=26 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0);
                let find = if case % 2 == 0 {
                    (RIDER_PA as u64) | 0x5_0000_0000
                } else {
                    RIDER_PA as u64
                };
                set_cfg(c, CFG_FIND_RIDER, find);
                set_cfg(c, CFG_RIDER_INFO, 0);
                let idx = match case {
                    18 => 0u32,
                    19 => 1,
                    20 => 2,
                    21 => 3,
                    22 => 4,
                    23 => 5,
                    24 => 6,
                    25 => 0xffff_ffff,
                    _ => 0x8000_0000,
                };
                put32(c, RIDER_PA + RIDER_SPEECH_INDEX, idx);
            }
            27 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0);
                set_cfg(c, CFG_FIND_RIDER, RIDER_PA as u64);
                set_cfg(c, CFG_RIDER_INFO, 0);
                put32(c, RIDER_PA + RIDER_SPEECH_INDEX, 0);
                put32(c, PA_SAY_JUMP_TABLE, 0xdead_0200);
            }
            28 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0);
                set_cfg(c, CFG_FIND_RIDER, 0x1_0000_0000);
                set_cfg(c, CFG_RIDER_INFO, 0);
            }
            29 => {
                a1 = (RIDER_PA as u64) | 0x1_0000_0000;
                set_cfg(c, CFG_RIDER_INFO, 0);
            }
            30 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0);
                set_cfg(c, CFG_FIND_RIDER, (RIDER_PA as u64) | 0x3_0000_0000);
                set_cfg(c, CFG_RIDER_INFO, 0);
                put32(c, RIDER_PA + RIDER_SPEECH_INDEX, 2);
            }
            31 => {
                set_cfg(c, CFG_TRACK_GROUP0, 1);
                set_cfg(c, CFG_EVENT_MODE4, 0);
                set_cfg(c, CFG_FIND_RIDER, (RIDER_PA as u64) | 0x4_0000_0000);
                set_cfg(c, CFG_RIDER_INFO, 0);
                a2 = rand64(r) | 1;
                set_cfg(c, CFG_INSTANCE_READY, 1);
                put32(c, RIDER_PA + RIDER_SPEECH_INDEX, 5);
            }
            _ => {}
        }
        adopt_vbases(c, seed, &[SELF_PA + SYS_STREAM, STREAM_PA]);
        hold_live::<Rider>(c, RIDER_PA);
        let this = (SELF_PA as u64) | if seed % 7 == 0 { 0x1_0000_0000 } else { 0 };
        c.g[A0][0] = this;
        c.g[A1][0] = a1;
        c.g[A2][0] = a2;
        c.g[A3][0] = a3;
    }

    // Branches: PA speech off; replay on; race 4/5 with rider (virtual delta signed, timer
    // constant 64-bit, AddTimer with t0 = whole virtual result, including a high-only a1 that
    // reads the zero low memory vtable); race 6..11; instance readiness (a2 whole-64 zero and
    // high-only nonzero, rejected/accepted); track-group0/event-mode4 gates; FindRider (whole
    // 64-bit result passed on); rider character info; event context rejected/accepted; finish
    // mask vs the six switch cases and out-of-range/negative indices, plus a forged jump-table
    // target that leaves through jump_out; SPCH_MakeId and the post hook with all masks; return
    // value 0/1 compared in RESULT.
    #[test]
    fn ssx_audio_system_pa_say20_c4_boundary() {
        run_calls(new_pa_say, PA_SAY_ENTRY, 256, &|c, r, seed| {
            fixture_pa(c, r, seed)
        });
    }

    // --- MIDIBanks_dtor. -----------------------------------------------------------------------

    // Branches: flags == 0 (stack vtable copies with random .rodata tables and signed delta
    // patch), flags nonzero with bits 0/1 set or clear, and high-word-only nonzero flags (full
    // 64-bit flag comparisons); banks pointer zero/nonzero (EA_MemFree skipped/called); the
    // singleton clear and every destructor/delete call (EA_MemFree, SNDMIDI_Shutdown,
    // MIDIBanks_BaseDtor, SndBankMan_dtor, SoundManagerRef_dtor, __builtin_delete).
    #[test]
    fn midi_banks_dtor_boundary() {
        run_calls(a_midi_banks_dtor, 0x002a_82d8, 120, &|c, r, seed| {
            let flag_values: [u64; 12] = [
                0,
                1,
                2,
                3,
                0x1_0000_0000,
                0x1_0000_0001,
                0x1_0000_0002,
                0x1_0000_0003,
                0x8000_0000_0000_0000,
                0xffff_ffff_ffff_fffe,
                0xffff_ffff_ffff_ffff,
                4,
            ];
            fill(c, r, DT_THIS, 0x100 / 4);
            fill(c, r, DT_OWNER, 0x1000 / 4);
            fill(c, r, DT_SUB, 0x100 / 4);
            for i in 0..4u32 {
                put64(c, 0x0048_39f0 + 8 * i, rand64(r));
            }
            for i in 0..7u32 {
                put64(c, 0x0048_3a10 + 8 * i, rand64(r));
            }
            put32(c, DT_THIS + MB_OWNER, DT_OWNER);
            put32(c, DT_OWNER + MB_OWNER_MONITOR, DT_SUB);
            put32(c, DT_SUB + MB_SUB_VT, r.next_u32());
            put32(c, DT_OWNER + MB_OWNER_VT_AB0, r.next_u32());
            put32(c, DT_OWNER + MB_OWNER_VT_1D4, r.next_u32());
            if seed % 3 == 0 {
                put32(c, DT_THIS + MB_BANKS, 0);
            } else {
                put32(
                    c,
                    DT_THIS + MB_BANKS,
                    (DATA + 0x23000) | (r.next_u32() & 0xf0),
                );
            }
            put32(c, GAME_GP.wrapping_add(GP_MIDI_SYS), r.next_u32() | 1);
            adopt_vbases(c, seed, &[DT_THIS + MB_OWNER, DT_OWNER + MB_OWNER_MONITOR]);
            c.g[A0][0] = (sx(DT_THIS) as u64) | if seed % 5 == 0 { 1u64 << 32 } else { 0 };
            c.g[A1][0] = flag_values[(seed as usize) % flag_values.len()];
        });
    }

    // --- MIDIBanks_PlayTimerCallback. ----------------------------------------------------------

    wrapped!(new_play_timer, a_midibanks_play_timer_callback);

    // Branches: the base-volume word (stored into the base array and read back) is negative
    // -> 0, 0..126 -> low byte, >=127 -> 0x7f; the volume-control/base-volume/params stores use
    // the depth index; PushPlayParams gets (mgr, obj+0x1c, obj+0x20) and Play gets mgr; v0 = 1.
    #[test]
    fn midibanks_play_timer_callback_boundary() {
        run_calls(new_play_timer, 0x002a_8b28, 160, &|c, r, seed| {
            fill(c, r, MT_MGR, 0x100 / 4);
            fill(c, r, MT_OWNER, 0x400 / 4);
            fill(c, r, MT_OBJ, 0x100 / 4);
            fill(c, r, MT_VOL, 0x40 / 4);
            fill(c, r, MT_BASE, 0x40 / 4);
            fill(c, r, MT_PARAMS, 0x200 / 4);
            let depth = (seed % 5) as u32;
            put32(c, MT_MGR, MT_OWNER);
            put32(c, MT_OWNER + OWNER_DEPTH, depth);
            put32(c, MT_OWNER + OWNER_VOL_CONTROL, MT_VOL);
            let mon = MT_OWNER + MON_OFFSET;
            put32(c, mon + MON_BASE_VOL, MT_BASE);
            put32(c, mon + MON_PARAMS, MT_PARAMS);
            let base_vals: [i32; 12] = [
                -1,
                -500,
                0,
                1,
                50,
                126,
                127,
                128,
                200,
                0x8000_0000u32 as i32,
                0xffff_ffffu32 as i32,
                0x100,
            ];
            put32(
                c,
                MT_OBJ + OBC_BASE_VOL,
                base_vals[(seed as usize / 5) % base_vals.len()] as u32,
            );
            put32(c, MT_OBJ + OBC_PTR, r.next_u32());
            put32(c, MT_OBJ + OBC_PARAM_A, r.next_u32());
            put32(c, MT_OBJ + OBC_PARAM_B, r.next_u32());
            put32(c, GAME_GP.wrapping_add(GP_MIDI_SYS), MT_MGR);
            adopt_vbases(c, seed, &[MT_MGR]);
            c.g[A0][0] = rand64(r);
            c.g[A1][0] = (sx(MT_OBJ) as u64) | if seed % 6 == 0 { 1u64 << 32 } else { 0 };
        });
    }

    // --- PS2SoundManager_ReleaseSpuBlock. ------------------------------------------------------

    fn fixture_release(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = RL_THIS;
        fill(c, r, this, 0x400 / 4);
        let entry = |i: u32| this + SPU_ENTRIES + i * SPU_ENTRY_STRIDE;
        for i in 0..8u32 {
            let e = entry(i);
            put32(c, e + SPU_ENTRY_SELF, 0x40 + i);
            put32(c, e + SPU_ENTRY_WORD4, 1000 + i * 100);
            put32(c, e + 0x8, r.next_u32());
            put32(c, e + 0xc, r.next_u32());
            put32(c, e + SPU_ENTRY_STATE, r.next_u32());
            put32(c, e + SPU_ENTRY_NEXT, 0xffff_ffff);
        }
        let boundary = 500u32;
        put32(c, this + SPU_BOUNDARY, boundary);
        let case = seed % 10;
        let mut block = 0u32;
        match case {
            0 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, boundary);
                put32(c, this + SPU_HEAD, 0xffff_ffff);
            }
            1 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, boundary);
                put32(c, this + SPU_HEAD, 2);
                put32(c, entry(2) + SPU_ENTRY_WORD4, 600);
            }
            2 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, boundary);
                put32(c, this + SPU_HEAD, 2);
                put32(c, entry(2) + SPU_ENTRY_WORD4, boundary);
                put32(c, entry(2) + SPU_ENTRY_NEXT, 3);
                put32(c, entry(3) + SPU_ENTRY_WORD4, 700);
            }
            3 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, boundary);
                put32(c, this + SPU_HEAD, 2);
                put32(c, entry(2) + SPU_ENTRY_WORD4, boundary);
                put32(c, entry(2) + SPU_ENTRY_NEXT, 0xffff_ffff);
            }
            4 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, 100);
                put32(c, this + SPU_HEAD, 0xffff_ffff);
            }
            5 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, 100);
                put32(c, this + SPU_HEAD, 2);
                put32(c, entry(2) + SPU_ENTRY_WORD4, boundary);
            }
            6 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, 700);
                put32(c, this + SPU_HEAD, 2);
                put32(c, entry(2) + SPU_ENTRY_WORD4, boundary);
                put32(c, entry(2) + SPU_ENTRY_NEXT, 0xffff_ffff);
            }
            7 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, 600);
                put32(c, this + SPU_HEAD, 2);
                put32(c, entry(2) + SPU_ENTRY_WORD4, boundary);
                put32(c, entry(2) + SPU_ENTRY_NEXT, 3);
                put32(c, entry(3) + SPU_ENTRY_WORD4, 700);
            }
            8 => {
                put32(c, entry(0) + SPU_ENTRY_WORD4, 800);
                put32(c, this + SPU_HEAD, 2);
                put32(c, entry(2) + SPU_ENTRY_WORD4, boundary);
                put32(c, entry(2) + SPU_ENTRY_NEXT, 3);
                put32(c, entry(3) + SPU_ENTRY_WORD4, 600);
                put32(c, entry(3) + SPU_ENTRY_NEXT, 0xffff_ffff);
            }
            _ => {
                block = 1;
                put32(c, entry(1) + SPU_ENTRY_WORD4, boundary);
                put32(c, this + SPU_HEAD, 0xffff_ffff);
            }
        }
        c.g[A0][0] = sx(this) as u64;
        c.g[A1][0] = sx(block) as u64;
        c.g[A2][0] = rand64(r);
        c.g[A3][0] = rand64(r);
    }

    // Branches: equal entry+4/boundary (release, free-list head empty, single non-matching
    // head, matching head followed by one matching/non-matching entry and a loop repeat, head
    // becoming empty after the second release); non-equal insertion (empty list, insert at
    // head, append to last, insert between two entries, append after a two-entry walk); block
    // index 1. The old back-edge event checks do not fire in these fixtures.
    #[test]
    fn ps2_sound_manager_release_spu_block_boundary() {
        run_calls(
            a_ps2_sound_manager_release_spu_block,
            SPU_RELEASE_ENTRY,
            200,
            &|c, r, seed| fixture_release(c, r, seed),
        );
    }

    // --- Audio_PushDefaultParams / Audio_PushParamsBank. ---------------------------------------

    fn setup_monitor(c: &mut Cpu, r: &mut Rng, count: u32) {
        fill(c, r, HD_HANDLE, 0x100 / 4);
        fill(c, r, HD_OBJ, 0x400 / 4);
        fill(c, r, HD_BANK_ARR, 0x400 / 4);
        fill(c, r, HD_SOUND_ARR, 0x400 / 4);
        fill(c, r, HD_T34, (HD_T84 + 0x400 - HD_T34) / 4);
        fill(c, r, HD_RECORDS, 0x2000 / 4);

        let queue = HD_OBJ + MON_QUEUE;
        put32(c, HD_HANDLE + HANDLE_MONITOR, HD_OBJ);
        put32(c, HD_HANDLE + HANDLE_BANKS, HD_BANK_ARR);
        put32(c, HD_HANDLE + 8, HD_SOUND_ARR);
        put32(c, HD_OBJ + MON_PUSH_COUNT, count);
        for (off, addr) in [
            (Q_RECORDS, HD_RECORDS),
            (Q_TABLE34, HD_T34),
            (Q_TABLE38, HD_T38),
            (Q_TABLE3C, HD_T3C),
            (Q_TABLE60, HD_T60),
            (Q_TABLE64, HD_T64),
            (Q_TABLE68, HD_T68),
            (Q_TABLE6C, HD_T6C),
            (Q_TABLE70, HD_T70),
            (Q_TABLE74, HD_T74),
            (Q_TABLE78, HD_T78),
            (Q_TABLE7C, HD_T7C),
            (Q_TABLE80, HD_T80),
            (Q_TABLE84, HD_T84),
        ] {
            put32(c, queue + off, addr);
        }
    }

    // Straight-line (no conditional branches). The four starting counts (-1, 0, 1, 2 before
    // increment -> slots 0..3) exercise the template copy at each slot, every per-slot table
    // store, the signed first-byte copy, the memset slot/arguments and the handle's bank/sound
    // pointers; random table words vary the stored values.
    #[test]
    fn audio_push_default_params_boundary() {
        run_calls(
            a_audio_push_default_params,
            0x002b_9ff8,
            64,
            &|c, r, seed| {
                let count = [0xffff_ffffu32, 0, 1, 2][(seed % 4) as usize];
                setup_monitor(c, r, count);
                adopt_vbases(c, seed, &[HD_HANDLE + HANDLE_MONITOR]);
                c.g[A0][0] = sx(HD_HANDLE) as u64;
                c.g[A1][0] = rand64(r);
                c.g[A2][0] = rand64(r);
                c.g[A3][0] = rand64(r);
            },
        );
    }

    // Straight-line: push plus the bank-id array store at the new slot; counts -1..2, random
    // bank id (low word stored) and monitor/handle reload after the push.
    #[test]
    fn audio_push_params_bank_boundary() {
        run_calls(a_audio_push_params_bank, 0x002b_a208, 64, &|c, r, seed| {
            let count = [0xffff_ffffu32, 0, 1, 2][(seed % 4) as usize];
            setup_monitor(c, r, count);
            adopt_vbases(c, seed, &[HD_HANDLE + HANDLE_MONITOR]);
            c.g[A0][0] = sx(HD_HANDLE) as u64;
            c.g[A1][0] = rand64(r);
            c.g[A2][0] = rand64(r);
            c.g[A3][0] = rand64(r);
        });
    }
}
