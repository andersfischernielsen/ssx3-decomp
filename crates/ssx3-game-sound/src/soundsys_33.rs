//! `soundsys_33` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-33`): the
//! `SSXAudioSystem` rider speech lines (`RiderSay20D3`, `20D4`, `20B9`, `20B8`), the speech
//! event trigger, the constant-true stub, the finish/character masks and the two DJ lines
//! (`DJSay210B`, `DJSay212D`).
//!
//! The audio system and riders stay in guest RAM at their addresses and layout because other
//! areas are still register-level; fields are accessed through named offsets. Calls to every
//! other function stay calls by address so the call logs match the generated bodies (including
//! `SSXAudioSystem_GetFinishSpeechMask`, a same-file function whose old body is still the
//! registered callee). Full 64-bit argument registers (the rider/system pointers, the rider
//! identity and the rider-speech masks forwarded to `SpeechSystem_SetEventContext` and the
//! speech post hook) are preserved; the speech post hook is re-read at each call site from
//! `gp+0x173c`.
//!
//! Floats: only the `lwc1 $f12, gp+0x5e8` bits loaded before `SSXAudioSystem_CameraInRange`
//! and `mtc1 $0, $f12` (zero) before `SpeechSystem_SetEventContext` are copied; no FPU
//! arithmetic. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! stale scratch registers for callees that do not read them, and the `v0` leftovers of void
//! functions. Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_SPEECH_VOLUME_ON: u32 = 0x0029_f0a0;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const GET_AI: u32 = 0x0028_b1d8;
const SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const GET_RIDER_SPEECH_MASK: u32 = 0x0029_f330;
const GET_RIDER_VOICE_MASK: u32 = 0x002a_1d48;
const SPCH_MAKE_ID: u32 = 0x003d_8008;
const RIDER_GET_IDENTITY: u32 = 0x0012_3128;
const RIDER_GET_CHARACTER_INFO: u32 = 0x0012_3168;
const SPEECH_IS_INSTANCE_READY: u32 = 0x002b_0e28;
const FIND_RIDER: u32 = 0x0028_5d98;
const CAMERA_IN_RANGE: u32 = 0x0028_8b40;
const IS_RACE_TYPE_4_OR_5: u32 = 0x002a_4248;
const IS_TRACK_GROUP0_EVENT: u32 = 0x002a_4078;
const PAS_RACE_INTRO: u32 = 0x002a_31c0;
const SELECT_NEXT_SONG: u32 = 0x0028_d488;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const PA_SAY_20C1: u32 = 0x002a_32b0;
const PA_SAY_20C2: u32 = 0x002a_3358;
const PA_SAY_20C3: u32 = 0x002a_3400;
const PA_SAY_20C7: u32 = 0x002a_3860;
const DJ_SAY_20C8: u32 = 0x002a_2018;
const DJ_SAY_20CA: u32 = 0x002a_2188;
const DJ_SAY_20CC_2: u32 = 0x002a_2568;
const DJ_SAY_20BA: u32 = 0x002a_2638;
const PA_SAY_20BB: u32 = 0x002a_39e0;
const PA_SAY_20C5: u32 = 0x002a_3708;
const IS_DJ_SPEECH_ON: u32 = 0x0029_f0d8;
const GET_LANGUAGE_MASK: u32 = 0x0029_f198;
const GET_BE_LIBRARY: u32 = 0x0028_b1e8;
const GET_RIVAL: u32 = 0x0014_5750;
const GET_LOCATION: u32 = 0x0014_4bc0;
const CHARACTER_TO_VOICE_MASK: u32 = 0x002a_1da0;
const GET_SPEECH_CONTEXT_MASK: u32 = 0x002a_1bd8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the stream system's virtual-base word (`cMusicSys::_vb$10cStreamSys`,
/// `+0x118`, read with `audio_vbase`; its target's own `_vb$12cBankManager` with `vbase`), the
/// race-intro playing flag and the speech system.
#[cfg(test)]
const AUDIO_MUSIC_PLAYER: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const AUDIO_RACE_FLAG: u32 = 0x530;
const AUDIO_SPEECH: u32 = 0x5560;

/// `Rider`: the sub-object vtable pointer.
const RIDER_SUB_OBJECT: u32 = 0x6c0;

/// Virtual slots of the rider's sub-object: `getPosition` (`+0x28`) and `isComputer` (`+0x48`).
const VT_POSITION: u32 = 0x28;
const VT_IS_COMPUTER: u32 = 0x48;

/// `BankMonitor_AddTimer`'s first bank-monitor word offset from the music player base.
const BANK_MONITOR_ROOT_OFFSET: u32 = 0x1d8;

/// The speech post-hook pointer and the listener radius, relative to `gp`.
const GP_SPEECH_POST: u32 = 0x173c;
const GP_RADIUS: u32 = 0x5e8;

/// `.rodata`/`.data` globals read by the finish/character masks and the timer call.
const TIMER_CONST: u32 = 0x004a_3648;
const GAME_PATH: u32 = 0x0053_0000 + 0x5c11;
const RANKING_GLOBAL: u32 = 0x0053_6730;
const FINISH_TABLE: u32 = 0x0048_3070;
const VOICE_GROUP_TABLE: u32 = 0x0048_30a0;

/// The single-player finish table labels.
const FINISH_LABEL_1EC0: u32 = 0x002a_1ec0;
const FINISH_LABEL_1ED0: u32 = 0x002a_1ed0;
const FINISH_LABEL_1EE0: u32 = 0x002a_1ee0;
const FINISH_LABEL_1F38: u32 = 0x002a_1f38;
const FINISH_LABEL_1F40: u32 = 0x002a_1f40;
const FINISH_LABEL_1F48: u32 = 0x002a_1f48;
const FINISH_LABEL_1F5C: u32 = 0x002a_1f5c;
const FINISH_LABEL_1F64: u32 = 0x002a_1f64;
const FINISH_LABEL_1F6C: u32 = 0x002a_1f6c;
const FINISH_LABEL_1F74: u32 = 0x002a_1f74;
const FINISH_LABEL_1F7C: u32 = 0x002a_1f7c;
const FINISH_FRAME_START: u32 = 0x002a_1e68;
const FINISH_FRAME_END: u32 = 0x002a_1f9c;

/// The character voice-group table labels.
const VOICE_LABEL_2: u32 = 0x002a_1ff0;
const VOICE_LABEL_1: u32 = 0x002a_1ff8;
const VOICE_FRAME_START: u32 = 0x002a_1fa0;
const VOICE_FRAME_END: u32 = 0x002a_2014;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// The speech post-hook function pointer (`gp + 0x173c`), re-read at each call site.
fn post_hook(c: &mut Cpu) -> u32 {
    let at = gp(c, GP_SPEECH_POST);
    rd32(c, at)
}

/// Call `f` with eight whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return the
/// whole 64-bit `v0`.
fn call_r(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&regs))?.v0)
}

// --- Rider speech lines. -----------------------------------------------------------------------

/// `void SSXAudioSystem_RiderSay20D3(SSXAudioSystem* s, Rider* r, int a2)` (0x2a1138): the
/// 0x20d3 rider speech line. Stops when speech is off, a replay plays, the camera check fails or
/// the context is refused; otherwise posts the line with the speech/voice masks.
pub fn ssxaudio_rider_say_20d3(c: &mut Cpu, this: u64, rider: u64, a2: u64) -> R<()> {
    if call_r(c, IS_SPEECH_VOLUME_ON, [this, rider, a2, 0, 0, 0, 0, 0])? == 0 {
        return Ok(());
    }
    if call_r(c, IS_REPLAY_PLAYING, [this, rider, a2, 0, 0, 0, 0, 0])? != 0 {
        return Ok(());
    }
    let be = call_r(c, BE_GET_BE, [this, rider, a2, 0, 0, 0, 0, 0])?;
    call_r(c, BE_GET_INTERFACE, [be, 0, a2, 0, 0, 0, 0, 0])?;
    let mut s1 = rider;
    if s1 == 0 {
        let ai = call_r(c, GET_AI, [be, 0, a2, 0, 0, 0, 0, 0])?;
        s1 = sx(c.read_object::<Ai, _>(ai as u32, |a| a.riders[1]));
    }
    let mut s3 = a2;
    let vt;
    if s3 != 0 {
        vt = c.lw((s1 as u32).wrapping_add(RIDER_SUB_OBJECT));
    } else {
        let ai = call_r(c, GET_AI, [be, 0, a2, 0, 0, 0, 0, 0])?;
        s3 = sx(c.read_object::<Ai, _>(ai as u32, |a| a.riders[0]));
        vt = c.lw((s1 as u32).wrapping_add(RIDER_SUB_OBJECT));
    }
    let object = sx((s1 as u32).wrapping_add(RIDER_SUB_OBJECT));
    let delta = c.lh((vt as u32).wrapping_add(VT_POSITION)) as u32;
    let target = c.lw((vt as u32).wrapping_add(VT_POSITION).wrapping_add(4)) as u32;
    let a0 = sx((object as u32).wrapping_add(delta));
    let pos = call_r(c, target, [a0, object, a2, 0, 0, 0, 0, 0])?;
    c.lwc1(12, gp(c, GP_RADIUS));
    let cam = call_r(c, CAMERA_IN_RANGE, [this, pos, 0, 0, 0, 0, 0, 0])?;
    if (cam as i64) < 0 {
        return Ok(());
    }
    let speech = sx((this as u32).wrapping_add(AUDIO_SPEECH));
    let identity = call_r(c, RIDER_GET_IDENTITY, [s1, 0, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = 0;
    if call_r(
        c,
        SET_EVENT_CONTEXT,
        [speech, 0, 0x20d3, s1, identity, 0, 0, 0],
    )? == 0
    {
        return Ok(());
    }
    let mask = call_r(c, GET_RIDER_SPEECH_MASK, [s1, 0, 0, 0, 0, 0, 0, 0])?;
    let voice = call_r(c, GET_RIDER_VOICE_MASK, [this, s3, 0, 0, 0, 0, 0, 0])?;
    let id = call_r(c, SPCH_MAKE_ID, [1, 0, 0x20d3, s1, 0, 0, 0, 0])?;
    let post = post_hook(c);
    call_r(c, post, [id, 3, mask, voice, 4, 0, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_RiderSay20D4(SSXAudioSystem* s, Rider* r, int a2)` (0x2a1280): the
/// 0x20d4 rider speech line, as 20D3 without the BELibrary lookup.
pub fn ssxaudio_rider_say_20d4(c: &mut Cpu, this: u64, rider: u64, a2: u64) -> R<()> {
    if call_r(c, IS_SPEECH_VOLUME_ON, [this, rider, a2, 0, 0, 0, 0, 0])? == 0 {
        return Ok(());
    }
    if call_r(c, IS_REPLAY_PLAYING, [this, rider, a2, 0, 0, 0, 0, 0])? != 0 {
        return Ok(());
    }
    let object = sx((rider as u32).wrapping_add(RIDER_SUB_OBJECT));
    let vt = c.lw((rider as u32).wrapping_add(RIDER_SUB_OBJECT));
    let delta = c.lh((vt as u32).wrapping_add(VT_POSITION)) as u32;
    let target = c.lw((vt as u32).wrapping_add(VT_POSITION).wrapping_add(4)) as u32;
    let a0 = sx((object as u32).wrapping_add(delta));
    let pos = call_r(c, target, [a0, object, a2, 0, 0, 0, 0, 0])?;
    c.lwc1(12, gp(c, GP_RADIUS));
    let cam = call_r(c, CAMERA_IN_RANGE, [this, pos, 0, 0, 0, 0, 0, 0])?;
    if (cam as i64) < 0 {
        return Ok(());
    }
    let speech = sx((this as u32).wrapping_add(AUDIO_SPEECH));
    let identity = call_r(c, RIDER_GET_IDENTITY, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = 0;
    if call_r(
        c,
        SET_EVENT_CONTEXT,
        [speech, 0, 0x20d4, rider, identity, 0, 0, 0],
    )? == 0
    {
        return Ok(());
    }
    let mask = call_r(c, GET_RIDER_SPEECH_MASK, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let voice = call_r(c, GET_RIDER_VOICE_MASK, [this, a2, 0, 0, 0, 0, 0, 0])?;
    let id = call_r(c, SPCH_MAKE_ID, [1, 0, 0x20d4, rider, 0, 0, 0, 0])?;
    let post = post_hook(c);
    call_r(c, post, [id, 2, mask, voice, 0, 0, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_RiderSay20B9(SSXAudioSystem* s, Rider* r)` (0x2a1400): the 0x20b9
/// rider speech line. The finish mask picks the line variant (1, 2 or 4) based on the race type
/// and game path.
pub fn ssxaudio_rider_say_20b9(c: &mut Cpu, this: u64, rider: u64) -> R<()> {
    if call_r(c, IS_SPEECH_VOLUME_ON, [this, rider, 0, 0, 0, 0, 0, 0])? == 0 {
        return Ok(());
    }
    if call_r(c, IS_REPLAY_PLAYING, [this, rider, 0, 0, 0, 0, 0, 0])? != 0 {
        return Ok(());
    }
    let object = sx((rider as u32).wrapping_add(RIDER_SUB_OBJECT));
    let vt = c.lw((rider as u32).wrapping_add(RIDER_SUB_OBJECT));
    let delta = c.lh((vt as u32).wrapping_add(VT_POSITION)) as u32;
    let target = c.lw((vt as u32).wrapping_add(VT_POSITION).wrapping_add(4)) as u32;
    let a0 = sx((object as u32).wrapping_add(delta));
    let pos = call_r(c, target, [a0, object, 0, 0, 0, 0, 0, 0])?;
    c.lwc1(12, gp(c, GP_RADIUS));
    let cam = call_r(c, CAMERA_IN_RANGE, [this, pos, 0, 0, 0, 0, 0, 0])?;
    if (cam as i64) < 0 {
        return Ok(());
    }
    let speech = sx((this as u32).wrapping_add(AUDIO_SPEECH));
    let identity = call_r(c, RIDER_GET_IDENTITY, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = 0;
    if call_r(
        c,
        SET_EVENT_CONTEXT,
        [speech, 0, 0x20b9, rider, identity, 0, 0, 0],
    )? == 0
    {
        return Ok(());
    }
    let speech_mask = call_r(c, GET_RIDER_SPEECH_MASK, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let finish = call_r(c, 0x002a_1e68, [this, rider, 0, 0, 0, 0, 0, 0])?;
    let be = call_r(c, BE_GET_BE, [this, rider, 0, 0, 0, 0, 0, 0])?;
    call_r(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let sel: u64 = if finish == 1 {
        1
    } else if call_r(c, IS_RACE_TYPE_4_OR_5, [this, 0, 0, 0, 0, 0, 0, 0])? != 0 {
        2
    } else if c.lb(GAME_PATH) == 2 {
        2
    } else if finish == 2 || finish == 4 {
        4
    } else {
        2
    };
    let id = call_r(c, SPCH_MAKE_ID, [1, 0, 0x20b9, rider, 0, 0, 0, 0])?;
    let post = post_hook(c);
    call_r(c, post, [id, 2, speech_mask, sel, 0, 0, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_RiderSay20B8(SSXAudioSystem* s, Rider* r)` (0x2a1560): the 0x20b8
/// rider speech line. A computer or remote rider speaks only as the focus rider.
pub fn ssx_audio_system_rider_say_20b8(c: &mut Cpu, this: u64, rider: u64) -> R<()> {
    if call_r(c, IS_SPEECH_VOLUME_ON, [this, rider, 0, 0, 0, 0, 0, 0])? == 0 {
        return Ok(());
    }
    if call_r(c, IS_REPLAY_PLAYING, [this, rider, 0, 0, 0, 0, 0, 0])? != 0 {
        return Ok(());
    }
    let object = sx((rider as u32).wrapping_add(RIDER_SUB_OBJECT));
    let vt = c.lw((rider as u32).wrapping_add(RIDER_SUB_OBJECT));
    let delta = c.lh((vt as u32).wrapping_add(VT_IS_COMPUTER)) as u32;
    let target = c.lw((vt as u32).wrapping_add(VT_IS_COMPUTER).wrapping_add(4)) as u32;
    let a0 = sx((object as u32).wrapping_add(delta));
    let is_computer = call_r(c, target, [a0, object, 0, 0, 0, 0, 0, 0])?;
    let check = if is_computer != 0 {
        true
    } else {
        read_rider(c, rider as u32, |r| r.is_local) == 0
    };
    if check {
        let found = call_r(c, FIND_RIDER, [this, u64::MAX, 0, 0, 0, 0, 0, 0])?;
        if found != rider {
            return Ok(());
        }
    }
    let speech = sx((this as u32).wrapping_add(AUDIO_SPEECH));
    if call_r(c, SPEECH_IS_INSTANCE_READY, [speech, 0, 0, 0, 0, 0, 0, 0])? == 0 {
        return Ok(());
    }
    let vt = c.lw((rider as u32).wrapping_add(RIDER_SUB_OBJECT));
    let delta = c.lh((vt as u32).wrapping_add(VT_POSITION)) as u32;
    let target = c.lw((vt as u32).wrapping_add(VT_POSITION).wrapping_add(4)) as u32;
    let a0 = sx((object as u32).wrapping_add(delta));
    let pos = call_r(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    c.lwc1(12, gp(c, GP_RADIUS));
    let cam = call_r(c, CAMERA_IN_RANGE, [this, pos, 0, 0, 0, 0, 0, 0])?;
    if (cam as i64) < 0 {
        return Ok(());
    }
    let identity = call_r(c, RIDER_GET_IDENTITY, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = 0;
    if call_r(
        c,
        SET_EVENT_CONTEXT,
        [speech, 0, 0x20b8, rider, identity, 0, 0, 0],
    )? == 0
    {
        return Ok(());
    }
    let mask = call_r(c, GET_RIDER_SPEECH_MASK, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let id = call_r(c, SPCH_MAKE_ID, [1, 0, 0x20b8, rider, 0, 0, 0, 0])?;
    let post = post_hook(c);
    call_r(c, post, [id, 1, mask, rider, 0, 0, 0, 0])?;
    Ok(())
}

// --- Speech event trigger. ---------------------------------------------------------------------

/// `int SSXAudioSystem_TriggerSpeechEvent(SSXAudioSystem* self, int ev)` (0x2a19d8): plays the
/// speech event `ev` (0 is the race intro and the music monitor once); returns 1 when a known
/// event ran and 0 for an unknown one.
pub fn ssx_audio_system_trigger_speech_event(c: &mut Cpu, this: u64, event: u64) -> R<u32> {
    if event == 0 {
        call_r(c, PAS_RACE_INTRO, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let playing = read_audio(c, this as u32, |a| a.music_song_playing);
        if playing != 0 {
            return Ok(1);
        }
        call_r(c, SELECT_NEXT_SONG, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let player = audio_vbase(c, this as u32, SsxAudio::MUSIC_SYS_VBASE);
        let root = vbase(c, player);
        let a0 = sx(root.wrapping_add(BANK_MONITOR_ROOT_OFFSET));
        let timer = c.ld(TIMER_CONST);
        call_r(c, BANK_MONITOR_ADD_TIMER, [a0, 0xa, timer, 0, 3, 1, 0, 0])?;
        return Ok(1);
    }
    let arm: Option<(u32, u64)> = match event {
        1 => Some((PA_SAY_20C1, event)),
        2 => Some((PA_SAY_20C2, event)),
        3 => Some((PA_SAY_20C3, event)),
        7 => Some((PA_SAY_20C7, event)),
        8 => Some((DJ_SAY_20C8, event)),
        10 => Some((DJ_SAY_20CA, event)),
        12 => Some((DJ_SAY_20CC_2, u64::MAX)),
        14 => Some((DJ_SAY_20BA, event)),
        15 => Some((PA_SAY_20BB, event)),
        _ => None,
    };
    if let Some((target, a1)) = arm {
        call_r(c, target, [this, a1, 0, 0, 0, 0, 0, 0])?;
        return Ok(1);
    }
    if event == 5 {
        let ai = call_r(c, GET_AI, [this, event, 0, 0, 0, 0, 0, 0])?;
        let word = sx(c.read_object::<Ai, _>(ai as u32, |a| a.riders[0]));
        call_r(c, PA_SAY_20C5, [this, word, 0, 0, 0, 0, 0, 0])?;
        return Ok(1);
    }
    Ok(0)
}

/// `int SSXAudioSystem_ReturnTrue_1bd0(void)` (0x2a1bd0): always 1.
pub fn ssx_audio_system_return_true_1bd0(_c: &mut Cpu) -> u32 {
    1
}

// --- Finish / character masks. -----------------------------------------------------------------

/// `int SSXAudioSystem_GetFinishSpeechMask(SSXAudioSystem* self, Rider* obj)` (0x2a1e68): the
/// speech finish bit for a rider's race place. `None` means the single-player table jumped out
/// of the function (the `jump_out` hook took over).
pub fn ssx_audio_system_get_finish_speech_mask(
    c: &mut Cpu,
    this: u64,
    rider: u64,
) -> R<Option<u32>> {
    let be = call_r(c, BE_GET_BE, [this, rider, 0, 0, 0, 0, 0, 0])?;
    call_r(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let game_path = c.lb(GAME_PATH);
    if game_path != 2 {
        let ranking_index = c.lw(RANKING_GLOBAL);
        if ranking_index >= 0xa {
            return Ok(Some(0));
        }
        let at = FINISH_TABLE.wrapping_add((ranking_index as u32).wrapping_shl(2));
        let target = c.lw(at) as u32;
        let value = match target {
            FINISH_LABEL_1EC0 => 1,
            FINISH_LABEL_1ED0 => 2,
            FINISH_LABEL_1EE0 => 4,
            FINISH_LABEL_1F38 => 8,
            FINISH_LABEL_1F40 => 0x10,
            FINISH_LABEL_1F48 => 0x200,
            FINISH_LABEL_1F5C => 0x40,
            FINISH_LABEL_1F64 => 0x80,
            FINISH_LABEL_1F6C => 0x100,
            FINISH_LABEL_1F74 => 0x200,
            FINISH_LABEL_1F7C => 0,
            _ => {
                c.g[A0][0] = sx(target);
                c.jump_out(target, FINISH_FRAME_START, FINISH_FRAME_END);
                return Ok(None);
            }
        };
        return Ok(Some(value));
    }
    let event0 = call_r(c, IS_TRACK_GROUP0_EVENT, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let ranking = sx(read_rider(c, rider as u32, |r| r.race_ranking) as u32);
    if event0 == 0 {
        return Ok(Some(if ranking == 0 { 1 } else { 2 }));
    }
    let value = match ranking {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        4 => 0x10,
        _ => 0x200,
    };
    Ok(Some(value))
}

/// `int SSXAudioSystem_GetCharacterVoiceGroup(SSXAudioSystem* self, Rider* obj)` (0x2a1fa0): the
/// character voice group for a rider. `None` means the voice table jumped out.
pub fn ssx_audio_system_get_character_voice_group(c: &mut Cpu, rider: u64) -> R<Option<u32>> {
    let info = call_r(
        c,
        RIDER_GET_CHARACTER_INFO,
        [rider, rider, 0, 0, 0, 0, 0, 0],
    )?;
    if info != 0 {
        return Ok(Some(0));
    }
    let index = call_r(c, RIDER_GET_IDENTITY, [rider, rider, 0, 0, 0, 0, 0, 0])?;
    if index >= 0xa {
        return Ok(Some(0));
    }
    let at = VOICE_GROUP_TABLE.wrapping_add((index as u32).wrapping_shl(2));
    let target = c.lw(at) as u32;
    let value = match target {
        VOICE_LABEL_2 => 2,
        VOICE_LABEL_1 => 1,
        _ => {
            c.g[A0][0] = sx(target);
            c.jump_out(target, VOICE_FRAME_START, VOICE_FRAME_END);
            return Ok(None);
        }
    };
    Ok(Some(value))
}

// --- DJ speech lines. --------------------------------------------------------------------------

/// `void SSXAudioSystem_DJSay210B(SSXAudioSystem* self)` (0x2a2a10): the DJ line 0x210b, with
/// the language mask and the rival's voice mask.
pub fn ssx_audio_system_dj_say_210b(c: &mut Cpu, this: u64) -> R<()> {
    if call_r(c, IS_DJ_SPEECH_ON, [this, 0, 0, 0, 0, 0, 0, 0])? == 0 {
        return Ok(());
    }
    let speech = sx((this as u32).wrapping_add(AUDIO_SPEECH));
    c.f[12] = 0;
    if call_r(c, SET_EVENT_CONTEXT, [speech, 0, 0x210b, 0, 0xa, 0, 0, 0])? == 0 {
        return Ok(());
    }
    let lang = call_r(c, GET_LANGUAGE_MASK, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_r(c, GET_BE_LIBRARY, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let iface = call_r(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let rival = call_r(c, GET_RIVAL, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let mask = call_r(c, CHARACTER_TO_VOICE_MASK, [this, rival, 0, 0, 0, 0, 0, 0])?;
    let id = call_r(c, SPCH_MAKE_ID, [1, 0, 0x210b, 0, 0, 0, 0, 0])?;
    let post = post_hook(c);
    call_r(c, post, [id, 2, lang, mask, 0, 0, 0, 0])?;
    Ok(())
}

/// `void SSXAudioSystem_DJSay212D(SSXAudioSystem* self)` (0x2a2c30): the DJ line 0x212d, with
/// the language mask and the race location's speech context mask.
pub fn ssx_audio_system_dj_say_212d(c: &mut Cpu, this: u64) -> R<()> {
    if call_r(c, IS_DJ_SPEECH_ON, [this, 0, 0, 0, 0, 0, 0, 0])? == 0 {
        return Ok(());
    }
    let speech = sx((this as u32).wrapping_add(AUDIO_SPEECH));
    c.f[12] = 0;
    if call_r(c, SET_EVENT_CONTEXT, [speech, 0, 0x212d, 0, 0xa, 0, 0, 0])? == 0 {
        return Ok(());
    }
    let lang = call_r(c, GET_LANGUAGE_MASK, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let be = call_r(c, GET_BE_LIBRARY, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let iface = call_r(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let loc = call_r(c, GET_LOCATION, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let word = c.lw(loc as u32);
    let mask = call_r(
        c,
        GET_SPEECH_CONTEXT_MASK,
        [this, word, u64::MAX, 0, 0, 0, 0, 0],
    )?;
    let id = call_r(c, SPCH_MAKE_ID, [1, 0, 0x212d, 0, 0, 0, 0, 0])?;
    let post = post_hook(c);
    call_r(c, post, [id, 2, lang, mask, 0, 0, 0, 0])?;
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

fn done_opt_u32(c: &mut Cpu, ra: u64, r: R<Option<u32>>) {
    if let Ok(Some(v)) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssxaudio_rider_say_20d3(c: &mut Cpu) {
    adapt(c, e_ssxaudio_rider_say_20d3)
}

fn e_ssxaudio_rider_say_20d3(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let rider = a.d(1);
    let a2 = a.d(2);
    ssxaudio_rider_say_20d3(c, this, rider, a2)?;
    Ok(Out::VOID)
}

fn a_ssxaudio_rider_say_20d4(c: &mut Cpu) {
    adapt(c, e_ssxaudio_rider_say_20d4)
}

fn e_ssxaudio_rider_say_20d4(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let rider = a.d(1);
    let a2 = a.d(2);
    ssxaudio_rider_say_20d4(c, this, rider, a2)?;
    Ok(Out::VOID)
}

fn a_ssxaudio_rider_say_20b9(c: &mut Cpu) {
    adapt(c, e_ssxaudio_rider_say_20b9)
}

fn e_ssxaudio_rider_say_20b9(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let rider = a.d(1);
    ssxaudio_rider_say_20b9(c, this, rider)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_rider_say_20b8(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_rider_say_20b8)
}

fn e_ssx_audio_system_rider_say_20b8(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let rider = a.d(1);
    ssx_audio_system_rider_say_20b8(c, this, rider)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_trigger_speech_event(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_trigger_speech_event)
}

fn e_ssx_audio_system_trigger_speech_event(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    Ok(Out::word(ssx_audio_system_trigger_speech_event(
        c, this, event,
    )?))
}

fn a_ssx_audio_system_return_true_1bd0(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_return_true_1bd0)
}

fn e_ssx_audio_system_return_true_1bd0(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_return_true_1bd0(c)))
}

fn a_ssx_audio_system_get_finish_speech_mask(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let rider = arg64(c, 1);
    let r = ssx_audio_system_get_finish_speech_mask(c, this, rider);
    done_opt_u32(c, ra, r);
}

fn a_ssx_audio_system_get_character_voice_group(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rider = arg64(c, 1);
    let r = ssx_audio_system_get_character_voice_group(c, rider);
    done_opt_u32(c, ra, r);
}

fn a_ssx_audio_system_dj_say_210b(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_210b)
}

fn e_ssx_audio_system_dj_say_210b(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    ssx_audio_system_dj_say_210b(c, this)?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_212d(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_212d)
}

fn e_ssx_audio_system_dj_say_212d(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    ssx_audio_system_dj_say_212d(c, this)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_TriggerSpeechEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_trigger_speech_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a19d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_trigger_speech_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let event = ssx3_ee_rt::cpu::sx(x1);
        let r = ssx_audio_system_trigger_speech_event(c, this, event);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_RiderSay20B9 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssxaudio_rider_say_20b9(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a1400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssxaudio_rider_say_20b9)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let rider = ssx3_ee_rt::cpu::sx(x1);
        let r = ssxaudio_rider_say_20b9(c, this, rider);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay210B called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say_210b(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2a10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say_210b)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let r = ssx_audio_system_dj_say_210b(c, this);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ReturnTrue_1bd0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_return_true_1bd0(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a1bd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_return_true_1bd0)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_return_true_1bd0(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_1138,
        a_ssxaudio_rider_say_20d3,
        "SSXAudioSystem_RiderSay20D3",
    ),
    (
        0x002a_1280,
        a_ssxaudio_rider_say_20d4,
        "SSXAudioSystem_RiderSay20D4",
    ),
    (
        0x002a_1400,
        a_ssxaudio_rider_say_20b9,
        "SSXAudioSystem_RiderSay20B9",
    ),
    (
        0x002a_1560,
        a_ssx_audio_system_rider_say_20b8,
        "SSXAudioSystem_RiderSay20B8",
    ),
    (
        0x002a_19d8,
        a_ssx_audio_system_trigger_speech_event,
        "SSXAudioSystem_TriggerSpeechEvent",
    ),
    (
        0x002a_1bd0,
        a_ssx_audio_system_return_true_1bd0,
        "SSXAudioSystem_ReturnTrue_1bd0",
    ),
    (
        0x002a_1e68,
        a_ssx_audio_system_get_finish_speech_mask,
        "SSXAudioSystem_GetFinishSpeechMask",
    ),
    (
        0x002a_1fa0,
        a_ssx_audio_system_get_character_voice_group,
        "SSXAudioSystem_GetCharacterVoiceGroup",
    ),
    (
        0x002a_2a10,
        a_ssx_audio_system_dj_say_210b,
        "SSXAudioSystem_DJSay210B",
    ),
    (
        0x002a_2c30,
        a_ssx_audio_system_dj_say_212d,
        "SSXAudioSystem_DJSay212D",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;
    use ssx3_game_base::vbase::VbPtr;

    // The offsets of typed fields, to fill the block.
    const RIDER_LOCAL_FLAG: u32 = 0x87c;
    const RIDER_RACE_RANKING: u32 = 0xec;

    const GATE: u32 = DATA + 0x24e0;
    const MAGIC: u32 = 0x5e20_003f;
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10300;

    // CFG words (DATA + 0x10100).
    const C_IS_SPEECH: u32 = 0x00;
    const C_IS_REPLAY: u32 = 0x04;
    const C_SET_EVENT: u32 = 0x08;
    const C_SPEECH_MASK: u32 = 0x0c;
    const C_VOICE_MASK: u32 = 0x10;
    const C_MAKE_ID: u32 = 0x14;
    const C_BE: u32 = 0x18;
    const C_IFACE: u32 = 0x1c;
    const C_AI: u32 = 0x20;
    const C_CAMERA: u32 = 0x24;
    const C_IS_COMPUTER: u32 = 0x28;
    const C_SPEECH_READY: u32 = 0x2c;
    const C_DJ_ON: u32 = 0x30;
    const C_LANG: u32 = 0x34;
    const C_BE_LIB: u32 = 0x38;
    const C_RIVAL: u32 = 0x3c;
    const C_CHAR_VOICE: u32 = 0x40;
    const C_LOC: u32 = 0x44;
    const C_CTX_MASK: u32 = 0x48;
    const C_TRACK_GROUP0: u32 = 0x4c;
    const C_RACE45: u32 = 0x50;
    const C_FINISH_MASK: u32 = 0x54;
    const C_CHAR_INFO: u32 = 0x58;
    const C_IDENT: u32 = 0x60;
    const C_FIND_RIDER: u32 = 0x68;

    // Journal words (DATA + 0x10300).
    const J_SET_T0: u32 = JOURNAL + 0x00;
    const J_SET_T1: u32 = JOURNAL + 0x08;
    const J_SET_T2: u32 = JOURNAL + 0x10;
    const J_ADD_T0: u32 = JOURNAL + 0x18;
    const J_ADD_T1: u32 = JOURNAL + 0x20;
    const J_ADD_T2: u32 = JOURNAL + 0x28;
    const J_ADD_T3: u32 = JOURNAL + 0x30;
    const J_POST_T0: u32 = JOURNAL + 0x38;

    // Fixture objects (DATA + 0x20000 .. 0x3f000).
    const SELF: u32 = DATA + 0x20000;
    const RIDER: u32 = DATA + 0x27000;
    const VT: u32 = DATA + 0x28000;
    const AI: u32 = DATA + 0x29000;
    const VOBJ: u32 = DATA + 0x2a000;
    const LOC: u32 = DATA + 0x2b000;
    const MP: u32 = DATA + 0x2c000;
    const P_BE: u32 = DATA + 0x2d000;
    const P_IFACE: u32 = DATA + 0x2e000;
    const P_BE_LIB: u32 = DATA + 0x2f000;
    const P_RIVAL: u32 = DATA + 0x30000;

    /// `SPCH_QueueEvent` (0x003d76f0), the real post-hook target at `gp+0x173c`.
    const POST_HOOK: u32 = 0x003d_76f0;
    /// The real `RiderIface::isComputer` leaf used by the fixture's sub-object vtable.
    const IS_COMPUTER_LEAF: u32 = 0x0014_06c0;
    /// The fake virtual `getPosition`/play target (the miss hook answers and logs it).
    const VIRTUAL_FAKE: u32 = fakes::FAKE + 0x10;

    const REAL_FINISH_TABLE: [u32; 10] = [
        FINISH_LABEL_1EC0,
        FINISH_LABEL_1ED0,
        FINISH_LABEL_1EE0,
        FINISH_LABEL_1F38,
        FINISH_LABEL_1F40,
        FINISH_LABEL_1F48,
        FINISH_LABEL_1F5C,
        FINISH_LABEL_1F64,
        FINISH_LABEL_1F6C,
        FINISH_LABEL_1F74,
    ];
    const REAL_VOICE_TABLE: [u32; 10] = [
        VOICE_LABEL_1,
        VOICE_LABEL_2,
        VOICE_LABEL_2,
        VOICE_LABEL_1,
        VOICE_LABEL_2,
        VOICE_LABEL_1,
        VOICE_LABEL_2,
        VOICE_LABEL_1,
        VOICE_LABEL_1,
        VOICE_LABEL_1,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_cfg(c: &mut Cpu, off: u32) {
        let v = cfg(c, off);
        answer(c, v);
    }

    fn answer_cfg64(c: &mut Cpu, off: u32) {
        let v = cfg64(c, off);
        answer64(c, v);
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
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_is_speech_volume_on s08 OVERRIDE_0029F0A0 f_0029f0a0__generated |c| {
            answer_cfg(c, C_IS_SPEECH)
        };
        fake_is_replay_playing s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            answer_cfg(c, C_IS_REPLAY)
        };
        fake_be_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            answer_cfg(c, C_BE)
        };
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            answer_cfg(c, C_IFACE)
        };
        fake_get_ai s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            answer_cfg(c, C_AI)
        };
        fake_set_event_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            c.bus.write64(J_SET_T0, c.g[T0][0]);
            c.bus.write64(J_SET_T1, c.g[T1][0]);
            c.bus.write64(J_SET_T2, c.g[T2][0]);
            answer_cfg(c, C_SET_EVENT)
        };
        fake_get_rider_speech_mask s08 OVERRIDE_0029F330 f_0029f330__generated |c| {
            answer_cfg(c, C_SPEECH_MASK)
        };
        fake_get_rider_voice_mask s08 OVERRIDE_002A1D48 f_002a1d48__generated |c| {
            answer_cfg(c, C_VOICE_MASK)
        };
        fake_spch_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            answer_cfg(c, C_MAKE_ID)
        };
        fake_rider_identity s00 OVERRIDE_00123128 f_00123128__generated |c| {
            answer_cfg64(c, C_IDENT)
        };
        fake_rider_character_info s00 OVERRIDE_00123168 f_00123168__generated |c| {
            answer_cfg(c, C_CHAR_INFO)
        };
        fake_speech_ready s08 OVERRIDE_002B0E28 f_002b0e28__generated |c| {
            answer_cfg(c, C_SPEECH_READY)
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            answer_cfg64(c, C_FIND_RIDER)
        };
        fake_camera_in_range s07 OVERRIDE_00288B40 f_00288b40__generated |c| {
            answer_cfg(c, C_CAMERA)
        };
        fake_is_race_type_4_5 s08 OVERRIDE_002A4248 f_002a4248__generated |c| {
            answer_cfg(c, C_RACE45)
        };
        fake_is_track_group0_event s08 OVERRIDE_002A4078 f_002a4078__generated |c| {
            answer_cfg(c, C_TRACK_GROUP0)
        };
        fake_is_computer s01 OVERRIDE_001406C0 f_001406c0__generated |c| {
            answer_cfg(c, C_IS_COMPUTER)
        };
        fake_get_finish_mask s08 OVERRIDE_002A1E68 f_002a1e68__generated |c| {
            answer_cfg(c, C_FINISH_MASK)
        };
        fake_is_dj_speech_on s08 OVERRIDE_0029F0D8 f_0029f0d8__generated |c| {
            answer_cfg(c, C_DJ_ON)
        };
        fake_get_language_mask s08 OVERRIDE_0029F198 f_0029f198__generated |c| {
            answer_cfg(c, C_LANG)
        };
        fake_get_be_library s07 OVERRIDE_0028B1E8 f_0028b1e8__generated |c| {
            answer_cfg(c, C_BE_LIB)
        };
        fake_get_rival s01 OVERRIDE_00145750 f_00145750__generated |c| {
            answer_cfg(c, C_RIVAL)
        };
        fake_get_location s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            answer_cfg(c, C_LOC)
        };
        fake_character_to_voice_mask s08 OVERRIDE_002A1DA0 f_002a1da0__generated |c| {
            answer_cfg(c, C_CHAR_VOICE)
        };
        fake_get_speech_context_mask s08 OVERRIDE_002A1BD8 f_002a1bd8__generated |c| {
            answer_cfg(c, C_CTX_MASK)
        };
        fake_pas_race_intro s08 OVERRIDE_002A31C0 f_002a31c0__generated |c| {
            answer(c, 0)
        };
        fake_select_next_song s07 OVERRIDE_0028D488 f_0028d488__generated |c| {
            answer(c, 0)
        };
        fake_bank_monitor_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            c.bus.write64(J_ADD_T0, c.g[T0][0]);
            c.bus.write64(J_ADD_T1, c.g[T1][0]);
            c.bus.write64(J_ADD_T2, c.g[T2][0]);
            c.bus.write64(J_ADD_T3, c.g[T3][0]);
            answer(c, 0)
        };
        fake_pa_say_20c1 s08 OVERRIDE_002A32B0 f_002a32b0__generated |c| answer(c, 0);
        fake_pa_say_20c2 s08 OVERRIDE_002A3358 f_002a3358__generated |c| answer(c, 0);
        fake_pa_say_20c3 s08 OVERRIDE_002A3400 f_002a3400__generated |c| answer(c, 0);
        fake_pa_say_20c7 s08 OVERRIDE_002A3860 f_002a3860__generated |c| answer(c, 0);
        fake_dj_say_20c8 s08 OVERRIDE_002A2018 f_002a2018__generated |c| answer(c, 0);
        fake_dj_say_20ca s08 OVERRIDE_002A2188 f_002a2188__generated |c| answer(c, 0);
        fake_dj_say_20cc_2 s08 OVERRIDE_002A2568 f_002a2568__generated |c| answer(c, 0);
        fake_dj_say_20ba s08 OVERRIDE_002A2638 f_002a2638__generated |c| answer(c, 0);
        fake_pa_say_20bb s08 OVERRIDE_002A39E0 f_002a39e0__generated |c| answer(c, 0);
        fake_pa_say_20c5 s08 OVERRIDE_002A3708 f_002a3708__generated |c| answer(c, 0);
        fake_spch_queue_event s14 OVERRIDE_003D76F0 f_003d76f0__generated |c| {
            let argc = c.g[A1][0];
            let t0 = if argc >= 3 { c.g[T0][0] } else { 0 };
            c.bus.write64(J_POST_T0, t0);
            answer(c, 0)
        };
    }

    fn rider_in(seed: u32) -> u64 {
        if seed % 6 == 0 {
            (1u64 << 32) | RIDER as u64
        } else {
            RIDER as u64
        }
    }

    /// The shared fixture: objects, real tables/globals, and seed-driven fake answers.
    fn common(c: &mut Cpu, r: &mut Rng, seed: u32) {
        // Objects.
        put32(c, RIDER + RIDER_SUB_OBJECT, VT);
        c.bus
            .write16(VT + VT_POSITION, (r.next_u32() & 0xff) as u16);
        put32(c, VT + VT_POSITION + 4, VIRTUAL_FAKE);
        c.bus
            .write16(VT + VT_IS_COMPUTER, (r.next_u32() & 0xff) as u16);
        put32(c, VT + VT_IS_COMPUTER + 4, IS_COMPUTER_LEAF);
        put32(
            c,
            RIDER + RIDER_LOCAL_FLAG,
            if seed % 4 == 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(c, AI + 0x28, VOBJ);
        put32(c, AI + 0x2c, RIDER);
        put32(c, SELF + AUDIO_SPEECH, r.next_u32());
        put32(c, SELF + AUDIO_RACE_FLAG, if seed % 2 == 0 { 0 } else { 1 });
        put32(c, SELF + AUDIO_MUSIC_PLAYER, MP);
        put32(c, MP, P_BE);
        put32(c, P_BE, 0);
        put32(c, LOC, r.next_u32());

        // gp-relative globals and the timer constant.
        put32(c, GAME_GP + GP_SPEECH_POST, POST_HOOK);
        put32(c, GAME_GP + GP_RADIUS, r.next_u32());
        put64(
            c,
            TIMER_CONST,
            ((seed as u64) << 33) | ((r.next_u32() as u64) << 1) | 1,
        );

        // Race globals and the two jump tables.
        c.bus
            .write8(GAME_PATH, if seed % 3 == 0 { 2 } else { (seed % 2) as u8 });
        put32(c, RANKING_GLOBAL, (seed / 3 % 12) as u32);
        put32(c, RIDER + RIDER_RACE_RANKING, race_ranking(seed));
        hold_live::<Rider>(c, RIDER);
        for (i, w) in REAL_FINISH_TABLE.iter().enumerate() {
            put32(c, FINISH_TABLE + 4 * i as u32, *w);
        }
        for (i, w) in REAL_VOICE_TABLE.iter().enumerate() {
            put32(c, VOICE_GROUP_TABLE + 4 * i as u32, *w);
        }

        // Fake answers.
        put32(
            c,
            CFG + C_IS_SPEECH,
            if seed % 11 == 0 {
                0
            } else {
                1 + (r.next_u32() & 0x7fff)
            },
        );
        put32(c, CFG + C_IS_REPLAY, if seed % 9 == 1 { 1 } else { 0 });
        put32(
            c,
            CFG + C_SET_EVENT,
            if seed % 13 == 2 {
                0
            } else {
                1 + (r.next_u32() & 0x7fff)
            },
        );
        put32(c, CFG + C_SPEECH_MASK, r.next_u32());
        put32(c, CFG + C_VOICE_MASK, r.next_u32());
        put32(c, CFG + C_MAKE_ID, r.next_u32());
        put32(c, CFG + C_BE, P_BE);
        put32(c, CFG + C_IFACE, P_IFACE);
        put32(c, CFG + C_AI, AI);
        put32(
            c,
            CFG + C_CAMERA,
            if seed % 5 == 0 {
                0xffff_ffff
            } else {
                r.next_u32() & 0x7fff_ffff
            },
        );
        put32(c, CFG + C_IS_COMPUTER, if seed % 3 == 0 { 0 } else { 1 });
        put32(c, CFG + C_SPEECH_READY, if seed % 8 == 0 { 0 } else { 1 });
        let rider = rider_in(seed);
        put64(
            c,
            CFG + C_FIND_RIDER,
            if seed % 2 == 0 {
                rider
            } else if seed % 4 == 1 {
                rider ^ 1
            } else {
                rider ^ (1u64 << 32)
            },
        );
        put32(c, CFG + C_DJ_ON, if seed % 10 == 3 { 0 } else { 1 });
        put32(c, CFG + C_LANG, r.next_u32());
        put32(c, CFG + C_BE_LIB, P_BE_LIB);
        put32(c, CFG + C_RIVAL, P_RIVAL);
        put32(c, CFG + C_CHAR_VOICE, r.next_u32());
        put32(c, CFG + C_LOC, LOC);
        put32(c, CFG + C_CTX_MASK, r.next_u32());
        put32(c, CFG + C_TRACK_GROUP0, if seed % 2 == 0 { 0 } else { 1 });
        put32(c, CFG + C_RACE45, if seed % 4 == 0 { 0 } else { 1 });
        put32(
            c,
            CFG + C_FINISH_MASK,
            match seed % 7 {
                0 => 1,
                1 => 2,
                2 => 4,
                3 => 0,
                4 => 3,
                5 => 5,
                _ => 0xffff_ffff,
            },
        );
        put32(c, CFG + C_CHAR_INFO, if seed % 5 == 0 { 0 } else { 1 });
        put64(
            c,
            CFG + C_IDENT,
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
        );
    }

    fn race_ranking(seed: u32) -> u32 {
        match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 0xffff_ffff,
            _ => seed.wrapping_mul(0x9e37_79b9),
        }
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

    fn run_leaf(typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            8,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x2a1bd0, 0);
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

    // --- SSXAudioSystem_RiderSay20D3. -----------------------------------------------------------

    // Branches: speech off; replay playing; rider null (getAI pointer) or not; a2 zero (getAI
    // voice object) or nonzero full 64; virtual play returning negative/nonnegative camera;
    // SetEventContext refused or accepted; post hook with t0=4 (journaled).
    #[test]
    fn ssxaudio_rider_say_20d3_boundary() {
        run_calls(
            a_ssxaudio_rider_say_20d3,
            0x002a_1138,
            360,
            &|c, r, seed| {
                common(c, r, seed);
                c.g[A0][0] = if seed % 5 == 0 {
                    (2u64 << 32) | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = if seed % 4 == 0 { 0 } else { rider_in(seed) };
                c.g[A2][0] = if seed % 3 == 0 {
                    0
                } else {
                    ((r.next_u32() as u64) << 32) | r.next_u32() as u64
                };
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SSXAudioSystem_RiderSay20D4. -----------------------------------------------------------

    // Branches: speech off; replay playing; virtual play; camera negative/nonnegative;
    // SetEventContext refused/accepted; a2 zero/nonzero full 64 forwarded to the voice mask.
    #[test]
    fn ssxaudio_rider_say_20d4_boundary() {
        run_calls(
            a_ssxaudio_rider_say_20d4,
            0x002a_1280,
            320,
            &|c, r, seed| {
                common(c, r, seed);
                c.g[A0][0] = if seed % 5 == 0 {
                    (2u64 << 32) | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = rider_in(seed);
                c.g[A2][0] = if seed % 3 == 0 {
                    0
                } else {
                    ((r.next_u32() as u64) << 32) | r.next_u32() as u64
                };
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SSXAudioSystem_RiderSay20B9. -----------------------------------------------------------

    wrapped!(new_rider_say_20b9, a_ssxaudio_rider_say_20b9);

    // Branches: speech off; replay playing; camera negative; SetEventContext refused; finish
    // mask 1, 2, 4, other; race type 4/5; game path 2; all table selections.
    #[test]
    fn ssxaudio_rider_say_20b9_boundary() {
        run_calls(new_rider_say_20b9, 0x002a_1400, 320, &|c, r, seed| {
            common(c, r, seed);
            c.g[A0][0] = if seed % 5 == 0 {
                (2u64 << 32) | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = rider_in(seed);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- SSXAudioSystem_RiderSay20B8. -----------------------------------------------------------

    // Branches: speech off; replay playing; isComputer true/false with local flag zero/nonzero;
    // focus check skipped or FindRider equal/unequal (full 64); speech not ready; camera
    // negative; SetEventContext refused; post with argc=1.
    #[test]
    fn ssx_audio_system_rider_say_20b8_boundary() {
        run_calls(
            a_ssx_audio_system_rider_say_20b8,
            0x002a_1560,
            360,
            &|c, r, seed| {
                common(c, r, seed);
                c.g[A0][0] = if seed % 5 == 0 {
                    (2u64 << 32) | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = rider_in(seed);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SSXAudioSystem_TriggerSpeechEvent. -----------------------------------------------------

    wrapped!(
        new_trigger_speech_event,
        a_ssx_audio_system_trigger_speech_event
    );

    // Branches: event 0 with race flag already playing (early return 1) or clear (select song
    // and add timer with the 64-bit timer constant and t0..t3 journaled); every switch arm
    // 1,2,3,7,8,10,12 (a1=-1),14,15; event 5 (getAI + PA_SAY20C5); unknown and high-word events.
    #[test]
    fn ssx_audio_system_trigger_speech_event_boundary() {
        let events: [u64; 15] = [
            0,
            1,
            2,
            3,
            5,
            7,
            8,
            10,
            12,
            14,
            15,
            4,
            9,
            (1u64 << 32) | 1,
            (1u64 << 40) | 5,
        ];
        run_calls(new_trigger_speech_event, 0x002a_19d8, 300, &|c, r, seed| {
            common(c, r, seed);
            c.g[A0][0] = if seed % 5 == 0 {
                (2u64 << 32) | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = events[seed as usize % events.len()];
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            // The two virtual-base words (`SELF+0x118`, `MP`), adopted (stale blocks) on
            // about half the seeds.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                for at in [SELF + AUDIO_MUSIC_PLAYER, MP] {
                    crate::difftest::adopt_stale::<VbPtr>(c, at);
                }
            }
        });
    }

    // --- SSXAudioSystem_ReturnTrue_1bd0. --------------------------------------------------------

    wrapped!(new_return_true, a_ssx_audio_system_return_true_1bd0);

    // No branches: always returns 1 (written to RESULT by the wrappers).
    #[test]
    fn ssx_audio_system_return_true_1bd0_boundary() {
        run_leaf(new_return_true, &|c, _, _| {
            c.pc = 0x002a_1bd0;
        });
    }

    // --- SSXAudioSystem_GetFinishSpeechMask. ----------------------------------------------------

    wrapped!(
        new_finish_speech_mask,
        a_ssx_audio_system_get_finish_speech_mask
    );

    // Branches: single-player ranking indices 0..9 (all ten table labels), 10/11 fallback,
    // signed-negative ranking, a corrupted table target jumping out, the 0x2a1f7c target
    // returning 0; multiplayer track-group0 false with ranking 0/nonzero, true with rankings
    // 0,1,2,3,4 and unknown (including negative full 64).
    #[test]
    fn ssx_audio_system_get_finish_speech_mask_boundary() {
        run_calls(new_finish_speech_mask, 0x002a_1e68, 400, &|c, r, seed| {
            common(c, r, seed);
            let single = seed % 3 != 0;
            if single {
                if seed % 23 == 0 {
                    put32(c, RANKING_GLOBAL, 9);
                    put32(c, FINISH_TABLE + 4 * 9, 0x00de_ad00);
                    fakes::may_not_return();
                } else if seed % 29 == 0 {
                    put32(c, RANKING_GLOBAL, 3);
                    put32(c, FINISH_TABLE + 4 * 3, FINISH_LABEL_1F7C);
                } else if seed % 31 == 0 {
                    put32(c, RANKING_GLOBAL, 0xffff_ffff);
                } else {
                    put32(c, RANKING_GLOBAL, (seed / 3 % 12) as u32);
                }
            }
            c.g[A0][0] = if seed % 5 == 0 {
                (2u64 << 32) | SELF as u64
            } else {
                SELF as u64
            };
            c.g[A1][0] = if seed % 4 == 0 {
                (1u64 << 32) | RIDER as u64
            } else {
                RIDER as u64
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- SSXAudioSystem_GetCharacterVoiceGroup. -------------------------------------------------

    wrapped!(
        new_character_voice_group,
        a_ssx_audio_system_get_character_voice_group
    );

    // Branches: character-info nonzero (return 0); index 0..9 (table labels 1/2); index 10,
    // negative/high-word full 64 (return 0); a corrupted table entry jumping out.
    #[test]
    fn ssx_audio_system_get_character_voice_group_boundary() {
        run_calls(
            new_character_voice_group,
            0x002a_1fa0,
            280,
            &|c, r, seed| {
                common(c, r, seed);
                let idx64: u64 = match seed % 14 {
                    0..=9 => (seed % 14) as u64,
                    10 => 10,
                    11 => u64::MAX,
                    12 => (1u64 << 32) | 0,
                    _ => (1u64 << 32) | 3,
                };
                put64(c, CFG + C_IDENT, idx64);
                if seed % 19 == 0 && idx64 < 10 {
                    put32(c, VOICE_GROUP_TABLE + 4 * (idx64 as u32), 0x00de_ad20);
                    fakes::may_not_return();
                }
                c.g[A0][0] = if seed % 5 == 0 {
                    (2u64 << 32) | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = if seed % 4 == 0 {
                    (1u64 << 32) | RIDER as u64
                } else {
                    RIDER as u64
                };
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SSXAudioSystem_DJSay210B. --------------------------------------------------------------

    // Branches: DJ speech off; SetEventContext refused; linear path through GetLanguageMask,
    // GetBELibrary, GetRival, CharacterToVoiceMask and the post hook with argc=2.
    #[test]
    fn ssx_audio_system_dj_say_210b_boundary() {
        run_calls(
            a_ssx_audio_system_dj_say_210b,
            0x002a_2a10,
            200,
            &|c, r, seed| {
                common(c, r, seed);
                c.g[A0][0] = if seed % 5 == 0 {
                    (2u64 << 32) | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SSXAudioSystem_DJSay212D. --------------------------------------------------------------

    // Branches: DJ speech off; SetEventContext refused; linear path through GetLocation (word
    // loaded from the returned pointer), GetSpeechContextMask with a2=-1 and the post hook.
    #[test]
    fn ssx_audio_system_dj_say_212d_boundary() {
        run_calls(
            a_ssx_audio_system_dj_say_212d,
            0x002a_2c30,
            200,
            &|c, r, seed| {
                common(c, r, seed);
                c.g[A0][0] = if seed % 5 == 0 {
                    (2u64 << 32) | SELF as u64
                } else {
                    SELF as u64
                };
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }
}
