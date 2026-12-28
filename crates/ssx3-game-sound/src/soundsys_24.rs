//! `soundsys_24` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-24`):
//! `SSXAudioSystem_OnStartGateOpen`, `SSXAudioSystem_PlayMultiplierSfx`,
//! `SSXAudioSystem_SetLanguage` and `SSXAudioSystem_GetLanguageMask`.
//!
//! The audio system is a typed object (`ssx3_game_base::audio::SsxAudio`): its named fields (the
//! bank and patch tables, the speech language and `.big` handle, the song-announce words, the
//! grunt cycle and the music/replay flags) are read and written through
//! `read_audio`/`with_audio`, and the play options' and bank manager's named words the push
//! block reaches through the manager pointer by offset through
//! `soundsys_20::mgr_word`/`opts_word`. The vptrs, the virtual-base pointers, sound managers,
//! music player/stream holders and the heap tables stay guest bytes. Calls to every other
//! function stay `gcall`s by address so the call logs match the generated bodies' (same-unit
//! calls included).
//!
//! Both `OnStartGateOpen` and `PlayMultiplierSfx` inline the same voice-queue push (increment
//! the manager's slot count, copy the 24-byte template through the old unaligned `ldl`/`ldr` and
//! `sdl`/`sdr` pairs, clear/set the per-slot tables, `memset` the inline slot record, clear/set
//! the audio system's bank/voice tables); the shared helper `push_voice_sample` keeps that
//! sequence and its re-reads. `OnStartGateOpen` also adjusts the stream-side manager's volume
//! value and record byte before playing. The virtual calls read the vtable entry `{i16 delta;
//! i16; fn}` exactly as the generated bodies do.
//!
//! Floats: `PlayMultiplierSfx` reads its multiplier from `f12` (the old body saves it to the
//! callee-saved `f20`) and compares it against the 2/3/5/10 constants with the PS2 `c.eq.s`
//! total order (`FpuF32::eq_s`), matching `F::key`. Nothing else computes floats.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (the only
//! stack writes in the old bodies are those saves), stale argument registers left for callees
//! that do not read them, and the `v0` leftovers of void functions. The `GetLanguageMask` copy
//! of the option block to the stack is dead except for its first word (the source at 0x535610 is
//! doubleword-aligned, so the generated unaligned branch is never taken); the typed body reads
//! the first word directly. Kernel services: none (all calls are guest calls).

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::soundsys_20::{mgr_word, opts_word, set_mgr_word};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MUSIC_PLAYER_RESUME: u32 = 0x002b_3a98;
const SSX_AUDIO_SYSTEM_RESET_MUSIC_STATE: u32 = 0x0028_df08;
const SSX_AUDIO_SYSTEM_GET_GAME_MODULE: u32 = 0x0028_b1c8;
const SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const SSX_AUDIO_SYSTEM_IS_TRACKED_SOUND_PLAYING: u32 = 0x0029_5028;
const SSX_AUDIO_SYSTEM_PLAY_DJ_SONG_INTRO: u32 = 0x002a_3170;
const SSX_AUDIO_SYSTEM_PA_SAY_20C3: u32 = 0x002a_3400;
const SPEECH_SYSTEM_CANCEL_PENDING_INSTANCE: u32 = 0x002b_1758;
const SSX_AUDIO_SYSTEM_IS_TRACK_GROUP_0_EVENT: u32 = 0x002a_4078;
const SSX_AUDIO_SYSTEM_IS_TRACK_GROUP_1_EVENT: u32 = 0x002a_40e8;
const MUSIC_PLAYER_GET_SELECTED_SONG_SED_VALUE: u32 = 0x002b_4908;
const SSX_AUDIO_SYSTEM_SET_TRACKED_SOUND_EXPIRY: u32 = 0x0029_5950;
const SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const SSX_AUDIO_SYSTEM_ARCADE_SAY_2145: u32 = 0x002a_3eb8;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const MEMSET: u32 = 0x0041_6210;
const SSX_AUDIO_SYSTEM_GET_LANGUAGE_MASK: u32 = 0x0029_f198;
const SPEECH_SYSTEM_SHUTDOWN: u32 = 0x002b_0da0;
const EA_FILE_UNMOUNT_BIG: u32 = 0x003d_edc0;
const EA_FILE_PATH_EXISTS: u32 = 0x0031_7f38;
const EA_FILE_MOUNT_BIG: u32 = 0x003d_ed50;
const SPCH_INIT: u32 = 0x002b_0ce0;
const SPCH_CREATE_INSTANCE: u32 = 0x002b_0e60;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `SSXAudioSystem`: the sound manager (`+0`), the per-slot bank/sample tables (`+4`/`+8`), the
/// vtable pointer used for the start-gate event (`+0xc`), the stream holder (`+0x118`), the
/// speech/music vtables (`+0x5558`/`+0x5558+` for speech; the music object starts at `+0x118`),
/// the speech system (`+0x5560`), its stream field (`+0x5728`), the recorded language mask
/// (`+0x572c`), the track-group event flag (`+0x5774`), the selected song sed value (`+0x5778`),
/// the saved game mode (`+0x5824`), the game-module value (`+0x582c`), the music-started flag
/// (`+0x627c`) and the replay flag (`+0x6298`).
#[cfg(test)]
const S_MGR: u32 = 0x0;
#[cfg(test)]
const S_BANK_TABLE: u32 = 0x4;
#[cfg(test)]
const S_VOICE_TABLE: u32 = 0x8;
const S_EVENT_VTABLE: u32 = 0xc;
const S_MUSIC_HOLDER: u32 = 0x118;
const S_SPEECH_VTABLE: u32 = 0x5558;
const S_SPEECH: u32 = 0x5560;
const S_SPEECH_STREAM: u32 = 0x5728;
#[cfg(test)]
const S_LANGUAGE_MASK: u32 = 0x572c;
#[cfg(test)]
const S_EVENT_FLAG: u32 = 0x5774;
#[cfg(test)]
const S_SONG_SED: u32 = 0x5778;
#[cfg(test)]
const S_SAVED_GAME_MODE: u32 = 0x5824;
#[cfg(test)]
const S_GAME_VALUE: u32 = 0x582c;
#[cfg(test)]
const S_MUSIC_FLAG: u32 = 0x627c;
#[cfg(test)]
const S_REPLAY_FLAG: u32 = 0x6298;

/// Sound manager: the embedded sub block (`+0x1d8`), the current slot count (`+0x1f4`), the
/// 24-byte template (`+0x1dc`), the inline handle array (`+0x1fc`), the gain table (`+0x214`)
/// and duration (`+0x260`). Sub-block fields: current volume index (`+0x1c`), record table
/// (`+0x20`), and the per-slot value tables (`+0x34`..`+0x84`).
const MGR_SUB: u32 = 0x1d8;
const MGR_CUR: u32 = 0x1f4;
const MGR_TEMPLATE: u32 = 0x1dc;
const MGR_HANDLES: u32 = 0x1fc;
const MGR_GAIN_TABLE: u32 = 0x214;
const MGR_DURATION: u32 = 0x260;
const SUB_INDEX: u32 = 0x1c;
const SUB_RECORDS: u32 = 0x20;
const SUB_34: u32 = 0x34;
const SUB_38: u32 = 0x38;
const SUB_3C: u32 = 0x3c;
const SUB_SLOTS: u32 = 0x40;
const SUB_60: u32 = 0x60;
const SUB_64: u32 = 0x64;
const SUB_68: u32 = 0x68;
const SUB_6C: u32 = 0x6c;
const SUB_70: u32 = 0x70;
const SUB_74: u32 = 0x74;
const SUB_78: u32 = 0x78;
const SUB_7C: u32 = 0x7c;
const SUB_80: u32 = 0x80;
const SUB_84: u32 = 0x84;
const RECORD_SIZE: u32 = 0x18;

/// World/game globals: the game mode manager chain (`gp-0x848` -> `+0xc0`, a typed
/// `GameModeMan`: `bIsLastHeat` and `iHeatNum`), the game mode byte (`0x535c11`), the option block word
/// (`0x535610`) and the language file paths.
const GAME_MODE_BYTE: u32 = 0x0053_5c11;
const OPTION_BLOCK: u32 = 0x0053_5610;
const GP_WORLD: i32 = -0x848;
const WORLD_GAME_MODE: u32 = 0xc0;
#[cfg(test)]
const MODE_MANAGER_GATE: u32 = 0x98;
const PATH_MASK_2: u32 = 0x0048_2df8;
const PATH_MASK_4: u32 = 0x0048_2e10;
const PATH_MASK_8: u32 = 0x0048_2e28;
const PATH_DEFAULT: u32 = 0x0048_2e40;
const SPEECH_CREATE_OBJ: u32 = 0x004a_3568;
const FLOAT_2: u32 = 0x4000_0000;
const FLOAT_3: u32 = 0x4040_0000;
const FLOAT_5: u32 = 0x40a0_0000;
const FLOAT_10: u32 = 0x4120_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Read a word at `gp + off` (`off` signed).
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_add(off as u32))
}

/// The inlined voice-queue push shared by `OnStartGateOpen` and `PlayMultiplierSfx`: bump the
/// manager's slot count, copy the 24-byte template into the new record (unaligned `ldl`/`ldr`
/// pairs), clear the inline handle / target / per-slot value tables (with the old re-reads of
/// the count and table pointers), zero the 8-byte inline slot with `memset`, store the volume,
/// pan, rear and priority constants, and record `0` in the audio system's bank table and
/// `sample` in its sample table for the new slot.
fn push_voice_sample(c: &mut Cpu, self_: u32, sample: u32) -> R<()> {
    let mgr = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let sub = mgr.wrapping_add(MGR_SUB);
    let next = mgr_word(c, mgr, MGR_CUR).wrapping_add(1);
    set_mgr_word(c, mgr, MGR_CUR, next);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let records = opts_word(c, sub, SUB_RECORDS);
    let record = records.wrapping_add(slot.wrapping_mul(RECORD_SIZE));
    let t0 = Addr(mgr.wrapping_add(MGR_TEMPLATE)).read_u64_unaligned(c);
    let t1 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 8)).read_u64_unaligned(c);
    let t2 = Addr(mgr.wrapping_add(MGR_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, t0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, t1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, t2);

    let slot = mgr_word(c, mgr, MGR_CUR);
    set_mgr_word(c, mgr, slot.wrapping_shl(2).wrapping_add(MGR_HANDLES), 0);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let t34 = opts_word(c, sub, SUB_34);
    wr32(c, t34.wrapping_add(slot.wrapping_shl(2)), 0);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let records = opts_word(c, sub, SUB_RECORDS);
    let record = records.wrapping_add(slot.wrapping_mul(RECORD_SIZE));
    let first = c.lb(record) as u32;
    let t38 = opts_word(c, sub, SUB_38);
    wr32(c, t38.wrapping_add(slot.wrapping_shl(2)), first);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let t3c = opts_word(c, sub, SUB_3C);
    wr32(c, t3c.wrapping_add(slot.wrapping_shl(2)), 0);

    let slot = mgr_word(c, mgr, MGR_CUR);
    let slots = sub
        .wrapping_add(slot.wrapping_shl(3))
        .wrapping_add(SUB_SLOTS);
    // The slot is a play-option callback (a named field): lent to the memset.
    let _ = c.lend_at(&[slots], |c| gcall(c, MEMSET, [slots, 0, 8]))?;

    for off in [SUB_60, SUB_64, SUB_68, SUB_6C] {
        let slot = mgr_word(c, mgr, MGR_CUR);
        let p = opts_word(c, sub, off);
        wr32(c, p.wrapping_add(slot.wrapping_shl(2)), 0);
    }
    let slot = mgr_word(c, mgr, MGR_CUR);
    let p = opts_word(c, sub, SUB_70);
    let at = p.wrapping_add(slot.wrapping_shl(4));
    wr32(c, at.wrapping_add(4), 0);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let p = opts_word(c, sub, SUB_70);
    let at = p.wrapping_add(slot.wrapping_shl(4));
    wr32(c, at, 0x64);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let p = opts_word(c, sub, SUB_70);
    let at = p.wrapping_add(slot.wrapping_shl(4));
    wr32(c, at.wrapping_add(8), 0x5a);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let p = opts_word(c, sub, SUB_70);
    let at = p.wrapping_add(slot.wrapping_shl(4));
    wr32(c, at.wrapping_add(0xc), 0x32);
    for off in [SUB_74, SUB_80, SUB_84] {
        let slot = mgr_word(c, mgr, MGR_CUR);
        let p = opts_word(c, sub, off);
        wr32(c, p.wrapping_add(slot.wrapping_shl(2)), 0);
    }
    let slot = mgr_word(c, mgr, MGR_CUR);
    let p = opts_word(c, sub, SUB_78);
    wr32(c, p.wrapping_add(slot.wrapping_shl(2)), 0x7f);
    let slot = mgr_word(c, mgr, MGR_CUR);
    let p = opts_word(c, sub, SUB_7C);
    wr32(c, p.wrapping_add(slot.wrapping_shl(2)), 1);

    let mgr = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let bank_table = read_audio(c, self_, |a| a.bank_sys_bank);
    let slot = mgr_word(c, mgr, MGR_CUR);
    wr32(c, bank_table.wrapping_add(slot.wrapping_shl(2)), 0);
    let mgr = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let voice_table = read_audio(c, self_, |a| a.bank_sys_patch);
    let slot = mgr_word(c, mgr, MGR_CUR);
    wr32(c, voice_table.wrapping_add(slot.wrapping_shl(2)), sample);
    Ok(())
}

// --- SSXAudioSystem_GetLanguageMask. -----------------------------------------------------------

/// `int SSXAudioSystem_GetLanguageMask(cSSXAudio* self)` (0x29f198): fetch the back-end option
/// interface (`cBE_getInterface(cBE_getBE(self), 4)`, result unused) and map the option block's
/// first word (`word >> 22 & 7`) to a language mask: 0 -> 1, 1 -> 2, 2 -> 4, 3 -> 8, anything
/// else -> 1. The old body copies the 0x288-byte block to the stack (constant aligned source,
/// so only its first word is observable).
pub fn ssx_audio_get_language_mask(c: &mut Cpu, self_: u32) -> R<u32> {
    let be = gcall(c, BELIBRARY_GET_INSTANCE, [self_])?;
    let _ = gcall(c, BELIBRARY_GET_INTERFACE, [be, 4])?;
    let word = rd32(c, OPTION_BLOCK);
    let language = (word >> 22) & 7;
    Ok(match language {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _ => 1,
    })
}

// --- SSXAudioSystem_SetLanguage. ---------------------------------------------------------------

/// `void SSXAudioSystem_SetLanguage(cSSXAudio* self, int initSpeech)` (0x29ed90): compute the
/// language mask; if it changed, optionally shut the speech system down, unmount the old speech
/// stream (`0x3dedc0`), probe the language file for the mask (2/4/8/other paths at 0x482df8,
/// 0x482e10, 0x482e28, 0x482e40) and mount it over the stream pointer field when it exists,
/// record the mask, and with `initSpeech` restart the speech system (`SPCH_Init`,
/// `GetChannelGainPtr(self, 4, 0)`, `SPCH_CreateInstance`). `initSpeech` is compared as a full
/// 64-bit word.
pub fn ssx_audio_system_set_language(c: &mut Cpu, self_: u32, init_speech: u64) -> R<()> {
    let mask = gcall(c, SSX_AUDIO_SYSTEM_GET_LANGUAGE_MASK, [self_])?;
    if mask == read_audio(c, self_, |a| a.speech_language as u32) {
        return Ok(());
    }
    let stream = if init_speech == 0 {
        read_audio(c, self_, |a| a.language_big_file as u32)
    } else {
        let _ = gcall(c, SPEECH_SYSTEM_SHUTDOWN, [self_.wrapping_add(S_SPEECH)])?;
        read_audio(c, self_, |a| a.language_big_file as u32)
    };
    if stream != 0 {
        let _ = gcall(c, EA_FILE_UNMOUNT_BIG, [stream, 0x64])?;
    }
    // The old body compares the full 64-bit return (canonically sign-extended) with the
    // positive constants 2/4/8; matching on the signed low word is the same comparison.
    let path = match mask as i32 {
        2 => PATH_MASK_2,
        4 => PATH_MASK_4,
        8 => PATH_MASK_8,
        _ => PATH_DEFAULT,
    };
    let exists = gcall(c, EA_FILE_PATH_EXISTS, [path])?;
    if exists != 0 {
        // The mount stores the stream's handle through this pointer to `language_big_file`.
        let stream_field = self_.wrapping_add(S_SPEECH_STREAM);
        let _ = c.lend_at(&[stream_field], |c| {
            gcall(c, EA_FILE_MOUNT_BIG, [path, 0, 0x64, stream_field])
        })?;
    }
    with_audio(c, self_, |a| a.speech_language = mask as i32);
    if init_speech != 0 {
        let speech = self_.wrapping_add(S_SPEECH);
        let _ = gcall(c, SPCH_INIT, [speech])?;
        let gain = gcall(c, SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR, [self_, 4, 0])?;
        let _ = gcall(
            c,
            SPCH_CREATE_INSTANCE,
            [speech, 0, 0, SPEECH_CREATE_OBJ, gain, 1, 0xffff_ffff],
        )?;
    }
    Ok(())
}

// --- SSXAudioSystem_PlayMultiplierSfx. ---------------------------------------------------------

/// `void SSXAudioSystem_PlayMultiplierSfx(cSSXAudio* self, int kind, cRider* rider, float mult)`
/// (0x29ced8): when `rider` is non-null it must be a local human; pick the multiplier sfx id
/// (0/1/2/3 -> 0x70/0x71/0x75/0x76, else 0x74), push and play the voice, then for kind 2 say
/// the arcade line for multiplier exactly 2, 3, 5 or 10 (`SSXAudioSystem_ArcadeSay2145` with
/// index 1/2/4/8). The float comes in `f12` and is compared with the PS2 total order.
pub fn ssx_audio_system_play_multiplier_sfx(
    c: &mut Cpu,
    self_: u32,
    kind: u64,
    rider: u64,
    mult: FpuF32,
) -> R<()> {
    if rider != 0 {
        let rider32 = rider as u32;
        let (human, local) = read_rider(c, rider32, |x| (x.is_human, x.is_local));
        let local = human != 0 && local != 0;
        if !local {
            return Ok(());
        }
    }
    let sample = match kind {
        0 => 0x70,
        1 => 0x71,
        2 => 0x75,
        3 => 0x76,
        _ => 0x74,
    };
    push_voice_sample(c, self_, sample)?;
    let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let gain = gcall(c, SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR, [self_, 9, 0])?;
    let parent = vbase(c, holder);
    let slot = mgr_word(c, parent, MGR_CUR);
    let gain_table = mgr_word(c, parent, MGR_GAIN_TABLE);
    wr32(c, gain_table.wrapping_add(slot.wrapping_shl(2)), gain);
    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;
    if kind != 2 {
        return Ok(());
    }
    let rider32 = rider as u32;
    if mult.eq_s(FpuF32(FLOAT_2)) {
        let _ = gcall(c, SSX_AUDIO_SYSTEM_ARCADE_SAY_2145, [self_, rider32, 1])?;
        return Ok(());
    }
    if mult.eq_s(FpuF32(FLOAT_3)) {
        let _ = gcall(c, SSX_AUDIO_SYSTEM_ARCADE_SAY_2145, [self_, rider32, 2])?;
        return Ok(());
    }
    if mult.eq_s(FpuF32(FLOAT_5)) {
        let _ = gcall(c, SSX_AUDIO_SYSTEM_ARCADE_SAY_2145, [self_, rider32, 4])?;
        return Ok(());
    }
    if mult.eq_s(FpuF32(FLOAT_10)) {
        let _ = gcall(c, SSX_AUDIO_SYSTEM_ARCADE_SAY_2145, [self_, rider32, 8])?;
    }
    Ok(())
}

// --- SSXAudioSystem_OnStartGateOpen. -----------------------------------------------------------

/// `void SSXAudioSystem_OnStartGateOpen(AudioSystem* self)` (0x29c7b0): resume the music player,
/// reset its state, copy the game module value to `self+0x582c`, send event 0x62 through the
/// audio system's `self+0xc` vtable slot 1, and unless a replay is playing push and play sound
/// 0x5e (plus the stream manager's gain slot). If the music flag (`self+0x627c`) is set, send
/// event 0 through the speech/music vtable slot 4; then check the back-end interface, whether a
/// tracked sound is playing, the game mode byte (1/2 -> DJ intro; other -> the world game-mode
/// manager's gate flag, mode word and track-group events, then store the selected song sed
/// value), and finally a second replay check when the flag is still clear (setting the flag and
/// sending event 0x25), set the tracked-sound expiry from the manager's duration + 50, and save
/// the game mode word at `self+0x5824`.
pub fn ssx_audio_system_on_start_gate_open(c: &mut Cpu, self_: u32) -> R<()> {
    let _ = gcall(c, MUSIC_PLAYER_RESUME, [self_.wrapping_add(S_MUSIC_HOLDER)])?;
    let _ = gcall(c, SSX_AUDIO_SYSTEM_RESET_MUSIC_STATE, [self_])?;
    let game_module = gcall(c, SSX_AUDIO_SYSTEM_GET_GAME_MODULE, [self_])?;
    let module2 = c.read_object::<GameModule, _>(game_module as u32, |g| g.ai);
    let event_vtable = rd32(c, self_.wrapping_add(S_EVENT_VTABLE));
    let game_value = c.read_object::<Ai, _>(module2, |a| a.tick) as u32;
    with_audio(c, self_, |a| a.grunt_cycle = game_value as i32);
    let delta = c.lh(event_vtable.wrapping_add(0x8)) as u32;
    let event_fn = rd32(c, event_vtable.wrapping_add(0xc));
    let _ = gcall(c, event_fn, [self_.wrapping_add(delta), 0, 0x62])?;
    let replay = gcall(c, SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING, [self_])?;
    let v0 = if replay != 0 {
        read_audio(c, self_, |a| a.race_music_on as u32)
    } else {
        push_voice_sample(c, self_, 0x5e)?;
        let stream = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
        let parent = vbase(c, stream);
        let sub = parent.wrapping_add(MGR_SUB);
        let slot = mgr_word(c, parent, MGR_CUR);
        let values = opts_word(c, sub, SUB_38);
        wr32(c, values.wrapping_add(slot.wrapping_shl(2)), 0x7f);
        let slot = mgr_word(c, parent, MGR_CUR);
        let index = opts_word(c, sub, SUB_INDEX);
        let values = opts_word(c, sub, SUB_38);
        let records = opts_word(c, sub, SUB_RECORDS);
        let record = records.wrapping_add(slot.wrapping_mul(RECORD_SIZE));
        let at = values.wrapping_add(index.wrapping_shl(2));
        let word = c.lw(at) as i32;
        let clamped = if word < 0 {
            0u32
        } else if word >= 127 {
            0x7f
        } else {
            c.lbu(at) as u32
        };
        c.sb(record, clamped as u64);
        let holder = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
        let gain = gcall(c, SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR, [self_, 9, 0])?;
        let parent = vbase(c, holder);
        let slot = mgr_word(c, parent, MGR_CUR);
        let gain_table = mgr_word(c, parent, MGR_GAIN_TABLE);
        wr32(c, gain_table.wrapping_add(slot.wrapping_shl(2)), gain);
        let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [self_])?;
        read_audio(c, self_, |a| a.race_music_on as u32)
    };
    if v0 != 0 {
        let vt = rd32(c, self_.wrapping_add(S_SPEECH_VTABLE));
        let delta = c.lh(vt.wrapping_add(0x20)) as u32;
        let func = rd32(c, vt.wrapping_add(0x24));
        let base = self_.wrapping_add(S_MUSIC_HOLDER);
        let _ = gcall(c, func, [base.wrapping_add(delta), 0, base])?;
    }
    let be = gcall(c, BELIBRARY_GET_INSTANCE, [])?;
    let _ = gcall(c, BELIBRARY_GET_INTERFACE, [be, 0])?;
    let tracked = gcall(c, SSX_AUDIO_SYSTEM_IS_TRACKED_SOUND_PLAYING, [self_, 0, 0])?;
    let flag = 'bf4: {
        if tracked != 0 {
            break 'bf4 read_audio(c, self_, |a| a.race_music_on as u32);
        }
        let mode = c.lb(GAME_MODE_BYTE) as u32;
        if mode == 1 || mode == 2 {
            let _ = gcall(c, SSX_AUDIO_SYSTEM_PLAY_DJ_SONG_INTRO, [self_])?;
            break 'bf4 read_audio(c, self_, |a| a.race_music_on as u32);
        }
        let world = gp_word(c, GP_WORLD);
        let manager = rd32(c, world.wrapping_add(WORLD_GAME_MODE));
        let run_groups = if read_game_mode_man(c, manager, |m| m.is_last_heat) != 0 {
            let _ = gcall(c, SSX_AUDIO_SYSTEM_PA_SAY_20C3, [self_])?;
            let _ = gcall(
                c,
                SPEECH_SYSTEM_CANCEL_PENDING_INSTANCE,
                [self_.wrapping_add(S_SPEECH), 0],
            )?;
            true
        } else {
            let mode_word = read_game_mode_man(c, manager, |m| m.heat_num) as u32;
            if mode_word == 1 {
                with_audio(c, self_, |a| a.song_announce_pending = 1);
                false
            } else if mode_word == 2 {
                true
            } else {
                break 'bf4 read_audio(c, self_, |a| a.race_music_on as u32);
            }
        };
        if run_groups {
            let group0 = gcall(c, SSX_AUDIO_SYSTEM_IS_TRACK_GROUP_0_EVENT, [self_])?;
            if group0 != 0 {
                with_audio(c, self_, |a| a.song_announce_pending = 1);
            } else {
                let group1 = gcall(c, SSX_AUDIO_SYSTEM_IS_TRACK_GROUP_1_EVENT, [self_])?;
                if group1 == 0 {
                    break 'bf4 read_audio(c, self_, |a| a.race_music_on as u32);
                }
                with_audio(c, self_, |a| a.song_announce_pending = 1);
            }
        }
        let sed = gcall(
            c,
            MUSIC_PLAYER_GET_SELECTED_SONG_SED_VALUE,
            [self_.wrapping_add(S_MUSIC_HOLDER)],
        )?;
        with_audio(c, self_, |a| a.song_announce_num = sed as i32);
        break 'bf4 read_audio(c, self_, |a| a.race_music_on as u32);
    };
    if flag == 0 {
        let replay2 = gcall(c, SSX_AUDIO_SYSTEM_IS_REPLAY_PLAYING, [self_])?;
        if replay2 != 0 {
            if read_audio(c, self_, |a| a.replay_song_playing) != 0 {
                let vt = rd32(c, self_.wrapping_add(S_SPEECH_VTABLE));
                let delta = c.lh(vt.wrapping_add(0x20)) as u32;
                let func = rd32(c, vt.wrapping_add(0x24));
                let base = self_.wrapping_add(S_MUSIC_HOLDER);
                let _ = gcall(c, func, [base.wrapping_add(delta), 0x25, base])?;
            }
        } else {
            let vt = rd32(c, self_.wrapping_add(S_SPEECH_VTABLE));
            with_audio(c, self_, |a| a.race_music_on = 1);
            let delta = c.lh(vt.wrapping_add(0x20)) as u32;
            let func = rd32(c, vt.wrapping_add(0x24));
            let base = self_.wrapping_add(S_MUSIC_HOLDER);
            let _ = gcall(c, func, [base.wrapping_add(delta), 0x25, base])?;
        }
    }
    let stream = audio_vbase(c, self_, SsxAudio::MUSIC_SYS_VBASE);
    let parent = vbase(c, stream);
    let expiry = mgr_word(c, parent, MGR_DURATION).wrapping_add(0x32);
    let _ = gcall(
        c,
        SSX_AUDIO_SYSTEM_SET_TRACKED_SOUND_EXPIRY,
        [self_, 0, expiry, 0],
    )?;
    let world = gp_word(c, GP_WORLD);
    let manager = rd32(c, world.wrapping_add(WORLD_GAME_MODE));
    let heat = read_game_mode_man(c, manager, |m| m.heat_num);
    with_audio(c, self_, |a| a.gate_drop_heat = heat);
    Ok(())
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

fn a_ssx_audio_system_on_start_gate_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_on_start_gate_open(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_multiplier_sfx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ssx_audio_system_play_multiplier_sfx(c, arg(c, 0), arg64(c, 1), arg64(c, 2), farg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_set_language(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_set_language(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_get_language_mask(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_get_language_mask(c, arg(c, 0));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_c7b0,
        a_ssx_audio_system_on_start_gate_open,
        "SSXAudioSystem_OnStartGateOpen",
    ),
    (
        0x0029_ced8,
        a_ssx_audio_system_play_multiplier_sfx,
        "SSXAudioSystem_PlayMultiplierSfx",
    ),
    (
        0x0029_ed90,
        a_ssx_audio_system_set_language,
        "SSXAudioSystem_SetLanguage",
    ),
    (
        0x0029_f198,
        a_ssx_audio_get_language_mask,
        "SSXAudioSystem_GetLanguageMask",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_24`).
    const GATE: u32 = DATA + 0x2450;
    const MAGIC: u32 = 0x5e20_0036;

    /// Shared fake control/answer block and call journal (`DATA+0x1e000..+0x1e100`).
    const CFG: u32 = DATA + 0x1e000;
    const CFG_BE: u32 = CFG + 0x00;
    const CFG_IFACE: u32 = CFG + 0x04;
    const CFG_REPLAY: u32 = CFG + 0x08;
    const CFG_REPLAY2: u32 = CFG + 0x0c;
    const CFG_REPLAY_N: u32 = CFG + 0x10;
    const CFG_MODULE: u32 = CFG + 0x14;
    const CFG_GAIN: u32 = CFG + 0x18;
    const CFG_TRACKED: u32 = CFG + 0x1c;
    const CFG_G0: u32 = CFG + 0x20;
    const CFG_G1: u32 = CFG + 0x24;
    const CFG_SED: u32 = CFG + 0x28;
    const CFG_LANG: u32 = CFG + 0x2c;
    const CFG_EXISTS: u32 = CFG + 0x30;
    const CFG_UNWIND: u32 = CFG + 0x34;
    const CFG_COUNT: u32 = CFG + 0x38;
    const CFG_T0: u32 = CFG + 0x60;
    const CFG_T1: u32 = CFG + 0x68;
    const CFG_T2: u32 = CFG + 0x70;
    const RESULT: u32 = CFG + 0x80;

    const BE_PTR: u32 = DATA + 0x2e000;
    const IFACE_PTR: u32 = DATA + 0x2e040;
    const GAIN_ANSWER: u32 = DATA + 0x2f000;

    // SetLanguage / OnStartGateOpen audio system (`DATA+0x10000`, offsets up to 0x629c).
    const LANG_SELF: u32 = DATA + 0x1_0000;
    const GA_SELF: u32 = DATA + 0x1_0000;
    const GA_MGR: u32 = DATA + 0x1_7000;
    const GA_STREAM: u32 = DATA + 0x1_7400;
    const GA_PARENT: u32 = DATA + 0x1_7800;
    const GA_BANKS: u32 = DATA + 0x1_7c00;
    const GA_SAMPLES: u32 = DATA + 0x1_7c40;
    const GA_RECORDS: u32 = DATA + 0x1_8000;
    const GA_TABLES1: u32 = DATA + 0x1_9000;
    const GA_PARENT_RECORDS: u32 = DATA + 0x1_b100;
    const GA_VOLS: u32 = DATA + 0x1_b600;
    const GA_GAIN: u32 = DATA + 0x1_b700;
    const GA_MODULE: u32 = DATA + 0x1_c000;
    const GA_MODULE2: u32 = DATA + 0x1_c200;
    const GA_WORLD: u32 = DATA + 0x1_d000;
    const GA_MANAGER: u32 = DATA + 0x1_d200;
    const GA_VT1: u32 = DATA + 0x1_f000;
    const GA_VT2: u32 = DATA + 0x1_f100;

    // PlayMultiplierSfx objects.
    const PM_SELF: u32 = DATA + 0x2_0000;
    const PM_MGR: u32 = DATA + 0x2_1000;
    const PM_STREAM: u32 = DATA + 0x2_2000;
    const PM_PARENT: u32 = DATA + 0x2_3000;
    const PM_BANKS: u32 = DATA + 0x2_4000;
    const PM_SAMPLES: u32 = DATA + 0x2_4100;
    const PM_RECORDS: u32 = DATA + 0x2_5000;
    const PM_TABLES: u32 = DATA + 0x2_6000;
    const PM_GAIN: u32 = DATA + 0x2_8000;
    const PM_OBJ: u32 = DATA + 0x2_9000;

    const TABLE_OFFS: [u32; 13] = [
        0x34, 0x38, 0x3c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x84,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn clear_cfg(c: &mut Cpu) {
        for i in 0..(0x100u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
    }

    /// Set `v0`, return to `ra` (or unwind at the configured hooked-call index), and bump the
    /// shared call counter.
    fn finish(c: &mut Cpu, v: u32) {
        let n = c.bus.read32(CFG + CFG_COUNT);
        c.bus.write32(CFG + CFG_COUNT, n.wrapping_add(1));
        let unwind_at = c.bus.read32(CFG + CFG_UNWIND);
        c.g[V0][0] = sx(v);
        if unwind_at != 0 && n.wrapping_add(1) == unwind_at {
            c.pc = 0xdead_0000 | (n << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let v: u32 = $body;
                finish($c, v);
            }
        };
    }

    gated_fake!(
        fake_0014dc80,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        |c| { c.bus.read32(CFG + CFG_BE) }
    );
    gated_fake!(
        fake_0014dd58,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        |c| { c.bus.read32(CFG + CFG_IFACE) }
    );
    gated_fake!(
        fake_00287968,
        s07,
        OVERRIDE_00287968,
        f_00287968__generated,
        |c| { c.bus.read32(CFG + CFG_GAIN) }
    );
    gated_fake!(
        fake_00288ae0,
        s07,
        OVERRIDE_00288AE0,
        f_00288ae0__generated,
        |c| {
            let n = c.bus.read32(CFG + CFG_REPLAY_N);
            c.bus.write32(CFG + CFG_REPLAY_N, n.wrapping_add(1));
            if n == 0 {
                c.bus.read32(CFG + CFG_REPLAY)
            } else {
                c.bus.read32(CFG + CFG_REPLAY2)
            }
        }
    );
    gated_fake!(
        fake_0028b1c8,
        s07,
        OVERRIDE_0028B1C8,
        f_0028b1c8__generated,
        |c| { c.bus.read32(CFG + CFG_MODULE) }
    );
    gated_fake!(
        fake_0028df08,
        s07,
        OVERRIDE_0028DF08,
        f_0028df08__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002906b8,
        s07,
        OVERRIDE_002906B8,
        f_002906b8__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_00295028,
        s08,
        OVERRIDE_00295028,
        f_00295028__generated,
        |c| { c.bus.read32(CFG + CFG_TRACKED) }
    );
    gated_fake!(
        fake_00295950,
        s08,
        OVERRIDE_00295950,
        f_00295950__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_0029f198,
        s08,
        OVERRIDE_0029F198,
        f_0029f198__generated,
        |c| { c.bus.read32(CFG + CFG_LANG) }
    );
    gated_fake!(
        fake_002a3170,
        s08,
        OVERRIDE_002A3170,
        f_002a3170__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002a3400,
        s08,
        OVERRIDE_002A3400,
        f_002a3400__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002a3eb8,
        s08,
        OVERRIDE_002A3EB8,
        f_002a3eb8__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002a4078,
        s08,
        OVERRIDE_002A4078,
        f_002a4078__generated,
        |c| { c.bus.read32(CFG + CFG_G0) }
    );
    gated_fake!(
        fake_002a40e8,
        s08,
        OVERRIDE_002A40E8,
        f_002a40e8__generated,
        |c| { c.bus.read32(CFG + CFG_G1) }
    );
    gated_fake!(
        fake_002b0ce0,
        s08,
        OVERRIDE_002B0CE0,
        f_002b0ce0__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002b0da0,
        s08,
        OVERRIDE_002B0DA0,
        f_002b0da0__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002b0e60,
        s08,
        OVERRIDE_002B0E60,
        f_002b0e60__generated,
        |c| {
            c.bus.write64(CFG + CFG_T0, c.g[T0][0]);
            c.bus.write64(CFG + CFG_T1, c.g[T1][0]);
            c.bus.write64(CFG + CFG_T2, c.g[T2][0]);
            0
        }
    );
    gated_fake!(
        fake_002b1758,
        s08,
        OVERRIDE_002B1758,
        f_002b1758__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002b3a98,
        s08,
        OVERRIDE_002B3A98,
        f_002b3a98__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_002b4908,
        s08,
        OVERRIDE_002B4908,
        f_002b4908__generated,
        |c| { c.bus.read32(CFG + CFG_SED) }
    );
    gated_fake!(
        fake_00317f38,
        s10,
        OVERRIDE_00317F38,
        f_00317f38__generated,
        |c| { c.bus.read32(CFG + CFG_EXISTS) }
    );
    gated_fake!(
        fake_003ded50,
        s14,
        OVERRIDE_003DED50,
        f_003ded50__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_003dedc0,
        s14,
        OVERRIDE_003DEDC0,
        f_003dedc0__generated,
        |_c| { 0 }
    );
    gated_fake!(
        fake_00416210,
        s15,
        OVERRIDE_00416210,
        f_00416210__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = (c.g[A2][0] as u32).min(0x100);
            for i in 0..n {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            0
        }
    );

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
            fake_0014dc80,
            prev_cell(fake_0014dc80),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
            fake_0014dd58,
            prev_cell(fake_0014dd58),
        );
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287968),
            fake_00287968,
            prev_cell(fake_00287968),
        );
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
            fake_00288ae0,
            prev_cell(fake_00288ae0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1C8),
            fake_0028b1c8,
            prev_cell(fake_0028b1c8),
        );
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028DF08),
            fake_0028df08,
            prev_cell(fake_0028df08),
        );
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
            fake_002906b8,
            prev_cell(fake_002906b8),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_00295028),
            fake_00295028,
            prev_cell(fake_00295028),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_00295950),
            fake_00295950,
            prev_cell(fake_00295950),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029F198),
            fake_0029f198,
            prev_cell(fake_0029f198),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A3170),
            fake_002a3170,
            prev_cell(fake_002a3170),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A3400),
            fake_002a3400,
            prev_cell(fake_002a3400),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A3EB8),
            fake_002a3eb8,
            prev_cell(fake_002a3eb8),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A4078),
            fake_002a4078,
            prev_cell(fake_002a4078),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A40E8),
            fake_002a40e8,
            prev_cell(fake_002a40e8),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B0CE0),
            fake_002b0ce0,
            prev_cell(fake_002b0ce0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B0DA0),
            fake_002b0da0,
            prev_cell(fake_002b0da0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B0E60),
            fake_002b0e60,
            prev_cell(fake_002b0e60),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B1758),
            fake_002b1758,
            prev_cell(fake_002b1758),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B3A98),
            fake_002b3a98,
            prev_cell(fake_002b3a98),
        );
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B4908),
            fake_002b4908,
            prev_cell(fake_002b4908),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317F38),
            fake_00317f38,
            prev_cell(fake_00317f38),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DED50),
            fake_003ded50,
            prev_cell(fake_003ded50),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DEDC0),
            fake_003dedc0,
            prev_cell(fake_003dedc0),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_00416210,
            prev_cell(fake_00416210),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn setup_tables(c: &mut Cpu, mgr: u32, tables: u32, records: u32) {
        put32(
            c,
            mgr.wrapping_add(MGR_SUB).wrapping_add(SUB_RECORDS),
            records,
        );
        for (k, off) in TABLE_OFFS.iter().enumerate() {
            put32(
                c,
                mgr.wrapping_add(MGR_SUB).wrapping_add(*off),
                tables + 0x100 * k as u32,
            );
        }
    }

    fn fill_objects(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, LANG_SELF + 0x5560, 0x10 / 4);
        fill(c, r, PM_SELF, 0x130 / 4);
        fill(c, r, PM_MGR, 0x300 / 4);
        fill(c, r, PM_STREAM, 0x20 / 4);
        fill(c, r, PM_PARENT, 0x280 / 4);
        fill(c, r, PM_BANKS, 0x40 / 4);
        fill(c, r, PM_SAMPLES, 0x40 / 4);
        fill(c, r, PM_RECORDS, 0x400 / 4);
        fill(c, r, PM_TABLES, 0x1000 / 4);
        fill(c, r, PM_GAIN, 0x40 / 4);
        fill(c, r, PM_OBJ, 0x880 / 4);
        fill(c, r, GA_MGR, 0x300 / 4);
        fill(c, r, GA_PARENT, 0x300 / 4);
        fill(c, r, GA_BANKS, 0x40 / 4);
        fill(c, r, GA_SAMPLES, 0x40 / 4);
        fill(c, r, GA_RECORDS, 0x400 / 4);
        fill(c, r, GA_PARENT_RECORDS, 0x400 / 4);
        fill(c, r, GA_VOLS, 0x40 / 4);
        fill(c, r, GA_TABLES1, 0x1000 / 4);
        fill(c, r, GA_GAIN, 0x40 / 4);
    }

    // --- SSXAudioSystem_GetLanguageMask. -------------------------------------------------------

    fn wrap_mask_old(c: &mut Cpu) {
        ssx3_ee::s08::f_0029f198__generated(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    fn wrap_mask_new(c: &mut Cpu) {
        a_ssx_audio_get_language_mask(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// Branches: language index 0, 1, 2, 3 and 4..7 (default) from the option block word;
    /// unwinds of the first (`0x14dc80`) and second (`0x14dd58`) back-end calls. The generated
    /// unaligned copy branch is dead (0x535610 is aligned); the source block is filled past its
    /// first word to keep the old copy's reads deterministic.
    #[test]
    fn ssx_audio_get_language_mask_boundary() {
        fakes::boundary(wrap_mask_old, wrap_mask_new, 64, &|c, seed| {
            c.pc = 0x0029_f198;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_f198, 0);
            arm(c);
            clear_cfg(c);
            put32(c, CFG + CFG_BE, BE_PTR);
            put32(c, CFG + CFG_IFACE, IFACE_PTR);
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 17 == 0 {
                    1
                } else if seed % 19 == 0 {
                    2
                } else {
                    0
                },
            );
            fill(c, &mut r, OPTION_BLOCK, 0x290 / 4);
            let index = seed % 8;
            let word = (r.next_u32() & !(7 << 22)) | (index << 22);
            put32(c, OPTION_BLOCK, word);
            c.g[A0][0] = sx(DATA + 0x1_2000 + ((seed & 0xf) << 4));
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        });
    }

    // --- SSXAudioSystem_PlayMultiplierSfx. -----------------------------------------------------

    fn pm_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_ced8, 0);
        arm(c);
        clear_cfg(c);
        fill_objects(c, &mut r);
        put32(c, PM_SELF, PM_MGR);
        put32(c, PM_SELF + S_BANK_TABLE, PM_BANKS);
        put32(c, PM_SELF + S_VOICE_TABLE, PM_SAMPLES);
        put32(c, PM_SELF + S_MUSIC_HOLDER, PM_STREAM);
        put32(c, PM_STREAM, PM_PARENT);
        setup_tables(c, PM_MGR, PM_TABLES, PM_RECORDS);
        put32(c, PM_MGR + MGR_CUR, (seed / 20) % 3);
        put32(c, PM_PARENT + MGR_CUR, ((seed / 20) + 1) % 3);
        put32(c, PM_PARENT + MGR_GAIN_TABLE, PM_GAIN);
        put32(c, CFG + CFG_GAIN, GAIN_ANSWER + 0x10 * (seed % 16));

        let mode = seed % 20;
        let (obj, human, local, kind, mult) = match mode {
            0 => (0, 0, 0, 0u64, FLOAT_2),
            1 => (PM_OBJ, 1, 1, 1, FLOAT_3),
            2 => (0, 0, 0, 2, FLOAT_2),
            3 => (PM_OBJ, 1, 1, 2, FLOAT_3),
            4 => (0, 0, 0, 2, FLOAT_5),
            5 => (PM_OBJ, 1, 1, 2, FLOAT_10),
            6 => (0, 0, 0, 2, 0x40f0_0000),
            7 => (0, 0, 0, 3, FLOAT_2),
            8 => (PM_OBJ, 1, 1, 4, FLOAT_3),
            9 => (0, 0, 0, 7, FLOAT_5),
            10 => (PM_OBJ, 0, 1, 2, FLOAT_2),
            11 => (PM_OBJ, 1, 0, 2, FLOAT_2),
            12 => (PM_OBJ, 1, 1, 2, FLOAT_2),
            13 => (PM_OBJ, 1, 1, 2, FLOAT_3),
            14 => (PM_OBJ, 1, 1, 2, FLOAT_5),
            15 => (PM_OBJ, 1, 1, 2, FLOAT_10),
            16 => (0, 0, 0, 2, FLOAT_10),
            17 => (PM_OBJ, 0x8000_0000, 1, 2, FLOAT_3),
            18 => (PM_OBJ, 1, 0x8000_0000, 2, FLOAT_5),
            _ => (0, 0, 0, (1u64 << 32) | 2, FLOAT_2),
        };
        let unwind = match mode {
            12 => 1,
            13 => 2,
            14 => 3,
            15 => 4,
            _ => 0,
        };
        put32(c, CFG + CFG_UNWIND, unwind);
        if obj != 0 {
            put32(c, PM_OBJ + 0x874, human);
            put32(c, PM_OBJ + 0x87c, local);
        }
        // Odd seeds: the virtual-base words typed, their blocks wrong.
        if seed % 2 == 1 {
            for at in [PM_SELF, PM_SELF + S_MUSIC_HOLDER, PM_STREAM] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
        c.g[A0][0] = sx(PM_SELF);
        c.g[A1][0] = kind;
        c.g[A2][0] = if obj == 0 { 0 } else { sx(obj) };
        c.f[12] = mult;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
    }

    /// Branches: null rider and local human rider (including human/local words with the sign
    /// bit set) continue; non-human and non-local riders return early; kind 0, 1, 2, 3, 4, 7 and
    /// a kind with high 32 bits set; kind 2 with multiplier 2, 3, 5, 10 and other; unwind in
    /// each of memset, gain lookup, play and arcade say. `CFG_T0..T2` are not used here.
    #[test]
    fn ssx_audio_system_play_multiplier_sfx_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029ced8__generated,
            a_ssx_audio_system_play_multiplier_sfx,
            160,
            &|c, seed| {
                c.pc = 0x0029_ced8;
                pm_fixture(c, seed)
            },
        );
    }

    // --- SSXAudioSystem_OnStartGateOpen. -------------------------------------------------------

    fn gate_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_c7b0, 0);
        arm(c);
        clear_cfg(c);
        fill_objects(c, &mut r);
        fill(c, &mut r, GA_WORLD, 0x100 / 4);
        fill(c, &mut r, GA_MANAGER, 0x100 / 4);
        fill(c, &mut r, GA_MODULE, 0x100 / 4);

        put32(c, GA_SELF + S_MGR, GA_MGR);
        put32(c, GA_SELF + S_BANK_TABLE, GA_BANKS);
        put32(c, GA_SELF + S_VOICE_TABLE, GA_SAMPLES);
        put32(c, GA_SELF + S_EVENT_VTABLE, GA_VT1);
        put32(c, GA_SELF + S_MUSIC_HOLDER, GA_STREAM);
        put32(c, GA_STREAM, GA_PARENT);
        put32(c, GA_SELF + S_SPEECH_VTABLE, GA_VT2);
        put32(c, GA_SELF + S_SPEECH, r.next_u32());
        put32(c, GA_SELF + S_EVENT_FLAG, r.next_u32() | 2);
        put32(c, GA_SELF + S_SONG_SED, r.next_u32());
        put32(c, GA_SELF + S_SAVED_GAME_MODE, r.next_u32());
        put32(c, GA_SELF + S_GAME_VALUE, r.next_u32());

        let delta1 = ((r.next_u32() as i16 as i32) & !3) as i16;
        c.bus.write16(GA_VT1 + 8, delta1 as u16);
        put32(c, GA_VT1 + 0xc, fakes::FAKE + 0x10);
        let delta2 = ((r.next_u32() as i16 as i32) & !3) as i16;
        c.bus.write16(GA_VT2 + 0x20, delta2 as u16);
        put32(c, GA_VT2 + 0x24, fakes::FAKE + 0x20);

        put32(c, GA_MODULE + 0xc, GA_MODULE2);
        put32(c, GA_MODULE2 + 8, r.next_u32());

        setup_tables(c, GA_MGR, GA_TABLES1, GA_RECORDS);
        put32(c, GA_MGR + MGR_CUR, (seed / 24) % 3);
        put32(c, GA_PARENT + MGR_SUB + SUB_RECORDS, GA_PARENT_RECORDS);
        put32(c, GA_PARENT + MGR_SUB + SUB_38, GA_VOLS);
        put32(c, GA_PARENT + MGR_CUR, (seed / 3) % 3);
        put32(c, GA_PARENT + MGR_GAIN_TABLE, GA_GAIN);
        put32(c, GA_PARENT + MGR_DURATION, r.next_u32() | 1);

        put32(c, GAME_GP.wrapping_sub(0x848), GA_WORLD);
        put32(c, GA_WORLD + WORLD_GAME_MODE, GA_MANAGER);
        put32(c, CFG + CFG_BE, BE_PTR);
        put32(c, CFG + CFG_IFACE, IFACE_PTR);
        put32(c, CFG + CFG_MODULE, GA_MODULE);
        put32(c, CFG + CFG_GAIN, GAIN_ANSWER + 0x10 * (seed % 16));
        put32(c, CFG + CFG_SED, r.next_u32());

        let mode = seed % 24;
        let mut replay1 = 0u32;
        let mut replay2 = 0u32;
        let mut flag627c = 0u32;
        let mut flag6298 = 0u32;
        let mut tracked = 0u32;
        let mut mode_byte = 0u8;
        let mut pa = 0u32;
        let mut mode_word = 0u32;
        let mut g0 = 0u32;
        let mut g1 = 0u32;
        let mut unwind = 0u32;
        match mode {
            0 => {
                flag627c = 1;
                tracked = 1;
            }
            1 => {
                flag627c = 1;
                mode_byte = 1;
            }
            2 => {
                mode_byte = 2;
            }
            3 => {
                mode_word = 1;
                replay2 = 1;
                flag6298 = 1;
            }
            4 => {
                mode_word = 1;
                replay2 = 1;
            }
            5 => {
                mode_word = 2;
                g0 = 1;
            }
            6 => {
                mode_word = 2;
                g1 = 1;
                replay2 = 1;
                flag6298 = 1;
            }
            7 => {
                mode_word = 2;
                replay2 = 1;
            }
            8 => {
                mode_word = 3;
            }
            9 => {
                pa = 1;
                g0 = 1;
                replay2 = 1;
                flag6298 = 1;
            }
            10 => {
                pa = 1;
                g1 = 1;
            }
            11 => {
                pa = 1;
                replay2 = 1;
            }
            12 => {
                replay1 = 1;
                flag627c = 1;
                tracked = 1;
            }
            13 => {
                replay1 = 1;
                mode_byte = 1;
            }
            14 => {
                replay1 = 1;
                mode_word = 1;
                replay2 = 1;
                flag6298 = 1;
            }
            15 => {
                replay1 = 1;
                flag627c = 1;
                mode_word = 1;
            }
            16 => {
                flag627c = 1;
                tracked = 1;
                unwind = 1;
            }
            17 => {
                tracked = 1;
                unwind = 2;
            }
            18 => {
                tracked = 1;
                unwind = 3;
            }
            19 => {
                tracked = 1;
                unwind = 4;
            }
            20 => {
                tracked = 1;
                unwind = 5;
            }
            21 => {
                tracked = 1;
                unwind = 8;
            }
            22 => {
                mode_byte = 1;
                unwind = 9;
            }
            _ => {
                unwind = 10;
            }
        }
        put32(c, GA_SELF + S_MUSIC_FLAG, flag627c);
        put32(c, GA_SELF + S_REPLAY_FLAG, flag6298);
        c.bus.write8(GAME_MODE_BYTE, mode_byte);
        put32(c, GA_MANAGER, mode_word);
        put32(c, GA_MANAGER + MODE_MANAGER_GATE, pa);
        put32(c, CFG + CFG_REPLAY, replay1);
        put32(c, CFG + CFG_REPLAY2, replay2);
        put32(c, CFG + CFG_TRACKED, tracked);
        put32(c, CFG + CFG_G0, g0);
        put32(c, CFG + CFG_G1, g1);
        put32(c, CFG + CFG_UNWIND, unwind);
        // Odd seeds: the virtual-base words and the game mode manager typed, their blocks wrong.
        if seed % 2 == 1 {
            for at in [GA_SELF + S_MGR, GA_SELF + S_MUSIC_HOLDER, GA_STREAM] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
            crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, GA_MANAGER);
        }
        c.g[A0][0] = sx(GA_SELF);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
    }

    /// Branches: replay already playing vs not (push voice); music flag set/clear (first speech
    /// vtable call); tracked sound playing; game mode byte 1, 2 and other; the world manager
    /// gate flag, mode words 1/2/other; track group 0/1 events; selected song sed call; flag
    /// clear with second replay playing/not and replay flag set/clear; and unwinds in each early
    /// call position. The stream-side volume clamp in the old body always reads the 0x7f it has
    /// just written to the same slot word, so only its `>= 127` path is reachable.
    #[test]
    fn ssx_audio_system_on_start_gate_open_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029c7b0__generated,
            a_ssx_audio_system_on_start_gate_open,
            192,
            &|c, seed| {
                c.pc = 0x0029_c7b0;
                gate_fixture(c, seed)
            },
        );
    }

    // --- SSXAudioSystem_SetLanguage. -----------------------------------------------------------

    /// Branches: every mask value (2/4/8 -> their paths, 0/3/7/0x10 -> default path), unchanged
    /// mask (early return, with either `initSpeech` value), changed mask with `initSpeech` 0, 1
    /// and 1<<32 (full 64-bit comparison), old speech stream present/absent, language file
    /// present/absent, and unwinds of the mask, shutdown/stream, and later calls. `SPCH_CreateInstance`
    /// journals t0..t2 (`CFG_T0..T2`) so the extended argument registers are checked.
    #[test]
    fn ssx_audio_system_set_language_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029ed90__generated,
            a_ssx_audio_system_set_language,
            96,
            &|c, seed| {
                c.pc = 0x0029_ed90;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_ed90, 0);
                arm(c);
                clear_cfg(c);
                let mask = [1u32, 2, 4, 8, 0, 3, 7, 0x10][((seed / 7) % 8) as usize];
                let recorded = if seed % 4 == 0 { mask } else { mask ^ 1 };
                let init = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0,
                    3 => 1,
                    _ => 1u64 << 32,
                };
                let stream = if seed % 3 == 0 {
                    0
                } else {
                    DATA + 0x1_f200 + ((seed & 0xf) << 4)
                };
                let unwind = if seed % 13 == 5 {
                    1
                } else if seed % 13 == 6 {
                    2
                } else if seed % 17 == 9 {
                    4
                } else {
                    0
                };
                put32(c, CFG + CFG_LANG, mask);
                put32(c, CFG + CFG_EXISTS, (seed % 2) as u32);
                put32(c, CFG + CFG_GAIN, GAIN_ANSWER + 0x10 * (seed % 16));
                put32(c, CFG + CFG_UNWIND, unwind);
                put32(c, LANG_SELF + S_LANGUAGE_MASK, recorded);
                put32(c, LANG_SELF + S_SPEECH_STREAM, stream);
                put32(c, LANG_SELF + S_SPEECH, r.next_u32() | 1);
                c.g[A0][0] = sx(LANG_SELF);
                c.g[A1][0] = init;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
        );
    }
}
