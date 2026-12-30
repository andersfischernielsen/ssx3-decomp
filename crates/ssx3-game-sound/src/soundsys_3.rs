//! `soundsys_3` (sound system, DJ/announcer speech wrappers), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-3`): the `SSXAudioSystem`
//! DJ/announcer line wrappers (`DJSay20C8`, `20C9`, `20CA`, `20E7`, `20E8`, `20E9`, `20CC`, `20CC_2`,
//! `20BA`, `20E5`, `20E6`, `20CF`, `2102`, `212B`, `212C`).
//!
//! The audio system object stays in guest RAM at its game address: the speech system at `+0x5560`,
//! `mLine8492Played` at `+0x5780` and `mChoiceLineFirstTime` at `+0x5794`; the speech post hook is the
//! function pointer at `gp + 0x173c` (`SPCH_QueueEvent`). All other guest callees stay calls by address
//! so the call logs match the generated bodies, including the full 64-bit context/key values forwarded
//! to `SSXAudioSystem_TrackToCategory` and `SSXAudioSystem_GetSpeechContextMask`.
//!
//! Floats: only `mtc1 $0, $f12` before `SpeechSystem_SetEventContext` (the `f12` bits are stored as
//! `0`); no FPU arithmetic. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! and stale argument registers for callees that do not read them. Kernel services: none.

use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{read_audio, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::Ai;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TRACK_TO_CATEGORY: u32 = 0x002a_1e20;
const GET_SPEECH_CONTEXT_MASK: u32 = 0x002a_1bd8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `SSXAudioSystem`: the speech system base, `mLine8492Played` and `mChoiceLineFirstTime`.
const SYS_SPEECH: u32 = 0x5560;
#[cfg(test)]
const SYS_LINE_8492_PLAYED: u32 = 0x5780;
#[cfg(test)]
const SYS_CHOICE_LINE_FIRST_TIME: u32 = 0x5794;
/// The speech post-hook function pointer (`gp + 0x173c`, `SPCH_QueueEvent`).
const GP_SPEECH_POST: u32 = 0x173c;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// The speech post-hook function pointer at `gp + 0x173c`, re-read at each call site.
fn post_hook(c: &mut Cpu) -> u32 {
    let at = gp(c, GP_SPEECH_POST);
    rd32(c, at)
}

/// Call `f` with eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`) and return the low
/// word of `v0`. Used where the callee compares a forwarded argument as a full 64-bit register.
fn gcall_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(&regs))?.word())
}

/// The shared body of the six `DJSay` wrappers: when DJ speech is on, set the speech event context,
/// resolve the track category and post the line with the language mask (`argc = 2`).
fn dj_say_line(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, event, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let _be = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let info = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let track = rd32(c, info);
    let category = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, track)?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, event)?;
    let post = post_hook(c);
    gcall(c, post, [id, 2, language, category])?;
    Ok(())
}

/// The shared body of `DJSay20CA`/`DJSay2102`: post the line with the language mask, the rider
/// voice mask and the track category (`argc = 3`).
fn dj_say_voice_line(c: &mut Cpu, this: u32, event: u32) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, event, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let race = crate::audio_update::call_get_race_man(c)?;
    let rider = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    let voice = crate::soundsys_15::call_ssx_audio_system_get_rider_voice_mask(c, this, rider)?;
    let _be = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let info = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let track = rd32(c, info);
    let category = crate::soundsys_25::call_ssx_audio_system_track_to_category(c, track)?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, event)?;
    let post = post_hook(c);
    gcall(c, post, [id, 3, language, voice, category])?;
    Ok(())
}

// --- DJ speech wrappers. -----------------------------------------------------------------------

/// `void SSXAudioSystem_DJSay20C8(void* self)` (0x2a2018).
pub fn dj_say_20c8(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_line(c, this, 0x20c8)
}

/// `void SSXAudioSystem_DJSay20C9(void* self)` (0x2a20d0).
pub fn dj_say_20c9(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_line(c, this, 0x20c9)
}

/// `void SSXAudioSystem_DJSay20CA(SSXAudioSystem* self)` (0x2a2188).
pub fn ssx_audio_system_dj_say_20ca(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_voice_line(c, this, 0x20ca)
}

/// `void SSXAudioSystem_DJSay20E7(void* self)` (0x2a2260).
pub fn dj_say_20e7(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_line(c, this, 0x20e7)
}

/// `void SSXAudioSystem_DJSay20E8(void* self)` (0x2a2318).
pub fn dj_say_20e8(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_line(c, this, 0x20e8)
}

/// `void SSXAudioSystem_DJSay20BA(void* self)` (0x2a2638).
pub fn dj_say_20ba(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_line(c, this, 0x20ba)
}

/// `void SSXAudioSystem_DJSay212B(void* self)` (0x2a2ad0).
pub fn dj_say_212b(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_line(c, this, 0x212b)
}

/// `void SSXAudioSystem_DJSay20E9(self, int track)` (0x2a23d0): when DJ speech is on, set the
/// event context, resolve the category from the supplied value unless it is -1 (full 64-bit), and
/// post the line.
pub fn ssx_audio_system_dj_say_20e9(c: &mut Cpu, this: u32, track: u64) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20e9, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let category = if track != u64::MAX {
        gcall_full(c, TRACK_TO_CATEGORY, [sx(this), track, 0, 0, 0, 0, 0, 0])?
    } else {
        let _be = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
        let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let info = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
        let value = rd32(c, info);
        crate::soundsys_25::call_ssx_audio_system_track_to_category(c, value)?
    };
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20e9)?;
    let post = post_hook(c);
    gcall(c, post, [id, 2, language, category])?;
    Ok(())
}

/// `void SSXAudioSystem_DJSay212C(self)` (0x2a2b88): post the DJ's "212c" event with the language
/// mask and the current `mLine8492Played` word, then mark it played.
pub fn ssx_audio_system_dj_say_212c(c: &mut Cpu, this: u32) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x212c, 0, 0xa, 0, 0, c.f[12],
    )? != 0
    {
        let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
        let played = read_audio(c, this, |a| a.line_8492_played) as u32;
        let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x212c)?;
        let post = post_hook(c);
        gcall(c, post, [id, 2, language, played])?;
    }
    with_audio(c, this, |a| a.line_8492_played = 1);
    Ok(())
}

/// `void SSXAudioSystem_DJSay20CC(self, int context)` (0x2a24b0): set the 20CC context, resolve the
/// speech context mask from the supplied context and -1, and post the line with `argc = 3`.
pub fn ssx_audio_system_dj_say_20cc(c: &mut Cpu, this: u32, context: u64) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20cc, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let mask = gcall_full(
        c,
        GET_SPEECH_CONTEXT_MASK,
        [sx(this), context, u64::MAX, 0, 0, 0, 0, 0],
    )?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20cc)?;
    let post = post_hook(c);
    gcall(c, post, [id, 3, language, mask, 3])?;
    Ok(())
}

/// `void SSXAudioSystem_DJSay20CC_2(self, u32 context)` (0x2a2568): resolve the track word first,
/// then the speech context mask from it and the supplied context; post the line with `argc = 3`.
pub fn ssx_audio_system_dj_say_20cc_2(c: &mut Cpu, this: u32, context: u64) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20cc, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let _be = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let info = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let track = rd32(c, info);
    let mask = gcall_full(
        c,
        GET_SPEECH_CONTEXT_MASK,
        [sx(this), sx(track), context, 0, 0, 0, 0, 0],
    )?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20cc)?;
    let post = post_hook(c);
    gcall(c, post, [id, 3, language, mask, 3])?;
    Ok(())
}

// --- Announcer / choice lines. -----------------------------------------------------------------

/// `void SSXAudioSystem_DJSay20E5(void* self, int choice, int language)` (0x2a26f0): stop the speech
/// instance, set the 20E5 context, clear `mChoiceLineFirstTime` when set, and post the line with the
/// chosen voice/language indices.
pub fn ssx_audio_system_dj_say20e5(c: &mut Cpu, this: u32, choice: u64, language: u64) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    ssx3_game_fe::menu_audio_support::call_stop_speech_adapter(c, speech, 0)?;
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20e5, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language_mask = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let pending = read_audio(c, this, |a| a.choice_line_first_time) as u32;
    let voice_index = if choice != 0 { 1 } else { 2 };
    if pending != 0 {
        with_audio(c, this, |a| a.choice_line_first_time = 0);
    }
    let language_index = if language != 0 { 2 } else { 1 };
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20e5)?;
    let post = post_hook(c);
    gcall(c, post, [id, 3, language_mask, voice_index, language_index])?;
    Ok(())
}

/// `void SSXAudioSystem_DJSay20E6(self)` (0x2a27d8): when DJ speech is on, set the 20E6 context
/// and post the line with the language mask (`argc = 1`).
pub fn ssxaudiosystem_djsay20e6(c: &mut Cpu, this: u32) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20e6, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20e6)?;
    let post = post_hook(c);
    gcall(c, post, [id, 1, language])?;
    Ok(())
}

/// `void SSXAudioSystem_DJSay20CF(SSXAudioSystem* self, int key)` (0x2a2860): map the full 64-bit
/// key to one of two bit masks (or none for negative keys and 999) and post the 20CF line with
/// `argc = 4`.
pub fn ssx_audio_system_dj_say_20cf(c: &mut Cpu, this: u32, key: u64) -> R<()> {
    if crate::soundsys_2::call_is_dj_speech_on(c, this)? == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(SYS_SPEECH);
    c.f[12] = 0;
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20cf, 0, 0xa, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let mut low_mask = 0u32;
    let mut high_mask = 0u32;
    if (key as i64) >= 0 && key != 999 {
        if (key as i64) < 100 {
            high_mask = 1u32 << ((key as u32) & 31);
        } else {
            let shifted = (key as u32).wrapping_sub(0x64);
            low_mask = 1u32 << (shifted & 31);
        }
    }
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20cf)?;
    let post = post_hook(c);
    gcall(c, post, [id, 4, language, 3, high_mask, low_mask])?;
    Ok(())
}

/// `void SSXAudioSystem_DJSay2102(SSXAudioSystem* self)` (0x2a2938).
pub fn ssx_audio_system_dj_say_2102(c: &mut Cpu, this: u32) -> R<()> {
    dj_say_voice_line(c, this, 0x2102)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_dj_say_20c8(c: &mut Cpu) {
    adapt(c, e_dj_say_20c8)
}

fn e_dj_say_20c8(c: &mut Cpu, a: &Args) -> Done {
    dj_say_20c8(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_dj_say_20c9(c: &mut Cpu) {
    adapt(c, e_dj_say_20c9)
}

fn e_dj_say_20c9(c: &mut Cpu, a: &Args) -> Done {
    dj_say_20c9(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_20ca(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_20ca)
}

fn e_ssx_audio_system_dj_say_20ca(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say_20ca(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_dj_say_20e7(c: &mut Cpu) {
    adapt(c, e_dj_say_20e7)
}

fn e_dj_say_20e7(c: &mut Cpu, a: &Args) -> Done {
    dj_say_20e7(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_dj_say_20e8(c: &mut Cpu) {
    adapt(c, e_dj_say_20e8)
}

fn e_dj_say_20e8(c: &mut Cpu, a: &Args) -> Done {
    dj_say_20e8(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_20e9(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_20e9)
}

fn e_ssx_audio_system_dj_say_20e9(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say_20e9(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_20cc(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_20cc)
}

fn e_ssx_audio_system_dj_say_20cc(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say_20cc(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_20cc_2(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_20cc_2)
}

fn e_ssx_audio_system_dj_say_20cc_2(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say_20cc_2(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_dj_say_20ba(c: &mut Cpu) {
    adapt(c, e_dj_say_20ba)
}

fn e_dj_say_20ba(c: &mut Cpu, a: &Args) -> Done {
    dj_say_20ba(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say20e5(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say20e5)
}

fn e_ssx_audio_system_dj_say20e5(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say20e5(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_ssxaudiosystem_djsay20e6(c: &mut Cpu) {
    adapt(c, e_ssxaudiosystem_djsay20e6)
}

fn e_ssxaudiosystem_djsay20e6(c: &mut Cpu, a: &Args) -> Done {
    ssxaudiosystem_djsay20e6(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_20cf(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_20cf)
}

fn e_ssx_audio_system_dj_say_20cf(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say_20cf(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_2102(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_2102)
}

fn e_ssx_audio_system_dj_say_2102(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say_2102(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_dj_say_212b(c: &mut Cpu) {
    adapt(c, e_dj_say_212b)
}

fn e_dj_say_212b(c: &mut Cpu, a: &Args) -> Done {
    dj_say_212b(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_dj_say_212c(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_dj_say_212c)
}

fn e_ssx_audio_system_dj_say_212c(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_dj_say_212c(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_DJSay20C8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dj_say_20c8(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2018;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dj_say_20c8)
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
        let r = dj_say_20c8(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay20C9 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dj_say_20c9(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a20d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dj_say_20c9)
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
        let r = dj_say_20c9(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay20CA called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say_20ca(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2188;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say_20ca)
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
        let r = ssx_audio_system_dj_say_20ca(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay20E7 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dj_say_20e7(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dj_say_20e7)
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
        let r = dj_say_20e7(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay20E8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dj_say_20e8(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2318;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dj_say_20e8)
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
        let r = dj_say_20e8(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay2102 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say_2102(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say_2102)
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
        let r = ssx_audio_system_dj_say_2102(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay20E9 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say_20e9(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a23d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say_20e9)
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
        let r = ssx_audio_system_dj_say_20e9(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay20CC called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say_20cc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a24b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say_20cc)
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
        let r = ssx_audio_system_dj_say_20cc(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay20E5 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say20e5(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a26f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say20e5)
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
            ssx_audio_system_dj_say20e5(c, x0, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_DJSay212C called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_dj_say_212c(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a2b88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_dj_say_212c)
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
        let r = ssx_audio_system_dj_say_212c(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_2018, a_dj_say_20c8, "SSXAudioSystem_DJSay20C8"),
    (0x002a_20d0, a_dj_say_20c9, "SSXAudioSystem_DJSay20C9"),
    (
        0x002a_2188,
        a_ssx_audio_system_dj_say_20ca,
        "SSXAudioSystem_DJSay20CA",
    ),
    (0x002a_2260, a_dj_say_20e7, "SSXAudioSystem_DJSay20E7"),
    (0x002a_2318, a_dj_say_20e8, "SSXAudioSystem_DJSay20E8"),
    (
        0x002a_23d0,
        a_ssx_audio_system_dj_say_20e9,
        "SSXAudioSystem_DJSay20E9",
    ),
    (
        0x002a_24b0,
        a_ssx_audio_system_dj_say_20cc,
        "SSXAudioSystem_DJSay20CC",
    ),
    (
        0x002a_2568,
        a_ssx_audio_system_dj_say_20cc_2,
        "SSXAudioSystem_DJSay20CC_2",
    ),
    (0x002a_2638, a_dj_say_20ba, "SSXAudioSystem_DJSay20BA"),
    (
        0x002a_26f0,
        a_ssx_audio_system_dj_say20e5,
        "SSXAudioSystem_DJSay20E5",
    ),
    (
        0x002a_27d8,
        a_ssxaudiosystem_djsay20e6,
        "SSXAudioSystem_DJSay20E6",
    ),
    (
        0x002a_2860,
        a_ssx_audio_system_dj_say_20cf,
        "SSXAudioSystem_DJSay20CF",
    ),
    (
        0x002a_2938,
        a_ssx_audio_system_dj_say_2102,
        "SSXAudioSystem_DJSay2102",
    ),
    (0x002a_2ad0, a_dj_say_212b, "SSXAudioSystem_DJSay212B"),
    (
        0x002a_2b88,
        a_ssx_audio_system_dj_say_212c,
        "SSXAudioSystem_DJSay212C",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// The first rider word of the race manager `SSXAudioSystem_GetRaceMan` answers.
    const RACE_MAN_RIDER: u32 = 0x28;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_3`).
    const GATE: u32 = DATA + 0x2300;
    const MAGIC: u32 = 0x5e20_0021;

    const SEEDS: u32 = 120;

    // Scripted answers: DATA + 0x10000 .. 0x10100.
    const CFG: u32 = DATA + 0x10000;
    const CFG_DJ_ON: u32 = 0x00;
    const CFG_SET_CTX: u32 = 0x04;
    const CFG_LANG: u32 = 0x08;
    const CFG_BE: u32 = 0x0c;
    const CFG_IFACE: u32 = 0x10;
    const CFG_TRACK_PTR: u32 = 0x14;
    const CFG_RACE_PTR: u32 = 0x18;
    const CFG_VOICE: u32 = 0x1c;
    const CFG_CTX_MASK: u32 = 0x20;
    const CFG_CATEGORY: u32 = 0x24;
    const CFG_MAKE_ID: u32 = 0x28;
    const CFG_QUEUE: u32 = 0x2c;
    const CFG_STOP: u32 = 0x30;

    // Argument journals the fakes write for lanes the oracle does not compare: DATA + 0x10100.
    const JOURNAL: u32 = DATA + 0x10100;
    const J_SET_T0: u32 = JOURNAL;
    const J_SET_T1: u32 = JOURNAL + 8;
    const J_SET_T2: u32 = JOURNAL + 0x10;
    const J_Q_T0: u32 = JOURNAL + 0x18;
    const J_Q_T1: u32 = JOURNAL + 0x20;

    // Fixture objects: DATA + 0x20000 .. 0x30200.
    const SYS: u32 = DATA + 0x20000;
    const TRACK_INFO: u32 = DATA + 0x30000;
    const RACE_MAN: u32 = DATA + 0x30100;

    /// `SPCH_QueueEvent` (0x003d76f0), the real post-hook target installed at `gp + 0x173c`.
    const POST_HOOK: u32 = 0x003d_76f0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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
        fake_is_dj_speech_on s08 OVERRIDE_0029F0D8 f_0029f0d8__generated |c| {
            let v = c.bus.read32(CFG + CFG_DJ_ON);
            answer(c, v)
        };
        fake_set_event_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            c.bus.write64(J_SET_T0, c.g[T0][0]);
            c.bus.write64(J_SET_T1, c.g[T1][0]);
            c.bus.write64(J_SET_T2, c.g[T2][0]);
            let v = c.bus.read32(CFG + CFG_SET_CTX);
            answer(c, v)
        };
        fake_get_language_mask s08 OVERRIDE_0029F198 f_0029f198__generated |c| {
            let v = c.bus.read32(CFG + CFG_LANG);
            answer(c, v)
        };
        fake_get_be_library s07 OVERRIDE_0028B1E8 f_0028b1e8__generated |c| {
            let v = c.bus.read32(CFG + CFG_BE);
            answer(c, v)
        };
        fake_get_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let v = c.bus.read32(CFG + CFG_RACE_PTR);
            answer(c, v)
        };
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read32(CFG + CFG_IFACE);
            answer(c, v)
        };
        fake_get_track_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            let v = c.bus.read32(CFG + CFG_TRACK_PTR);
            answer(c, v)
        };
        fake_track_to_category s08 OVERRIDE_002A1E20 f_002a1e20__generated |c| {
            let v = c.bus.read32(CFG + CFG_CATEGORY);
            answer(c, v)
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let v = c.bus.read32(CFG + CFG_MAKE_ID);
            answer(c, v)
        };
        fake_get_rider_voice_mask s08 OVERRIDE_002A1D48 f_002a1d48__generated |c| {
            let v = c.bus.read32(CFG + CFG_VOICE);
            answer(c, v)
        };
        fake_get_speech_context_mask s08 OVERRIDE_002A1BD8 f_002a1bd8__generated |c| {
            let v = c.bus.read32(CFG + CFG_CTX_MASK);
            answer(c, v)
        };
        fake_speech_stop_instance s08 OVERRIDE_002B11B0 f_002b11b0__generated |c| {
            let v = c.bus.read32(CFG + CFG_STOP);
            answer(c, v)
        };
        fake_queue_event s14 OVERRIDE_003D76F0 f_003d76f0__generated |c| {
            let argc = c.g[A1][0];
            let t0 = if argc >= 3 { c.g[T0][0] } else { 0 };
            let t1 = if argc >= 4 { c.g[T1][0] } else { 0 };
            c.bus.write64(J_Q_T0, t0);
            c.bus.write64(J_Q_T1, t1);
            let v = c.bus.read32(CFG + CFG_QUEUE);
            answer(c, v)
        };
    }

    /// A scrambled machine at `entry`, the fakes armed, answer scripts and fixture objects set.
    fn fixture(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        put32(
            c,
            CFG + CFG_DJ_ON,
            if seed % 6 == 0 {
                0
            } else {
                1 + (r.next_u32() & 0x7fff)
            },
        );
        put32(
            c,
            CFG + CFG_SET_CTX,
            if seed % 6 == 1 {
                0
            } else {
                1 + (r.next_u32() & 0x7fff)
            },
        );
        put32(c, CFG + CFG_LANG, r.next_u32());
        put32(c, CFG + CFG_BE, DATA + 0x31000 + (r.next_u32() & 0x3f0));
        put32(c, CFG + CFG_IFACE, DATA + 0x31400 + (r.next_u32() & 0x3f0));
        put32(c, CFG + CFG_TRACK_PTR, TRACK_INFO);
        put32(c, CFG + CFG_RACE_PTR, RACE_MAN);
        put32(c, CFG + CFG_VOICE, r.next_u32());
        put32(c, CFG + CFG_CTX_MASK, r.next_u32());
        put32(c, CFG + CFG_CATEGORY, r.next_u32());
        put32(c, CFG + CFG_MAKE_ID, r.next_u32());
        put32(c, CFG + CFG_QUEUE, r.next_u32());
        put32(c, CFG + CFG_STOP, r.next_u32());
        put32(
            c,
            TRACK_INFO,
            if seed % 2 == 0 {
                r.next_u32()
            } else {
                r.next_u32() | 0x8000_0000
            },
        );
        put32(c, RACE_MAN + RACE_MAN_RIDER, r.next_u32());
        put32(
            c,
            SYS + SYS_LINE_8492_PLAYED,
            if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(
            c,
            SYS + SYS_CHOICE_LINE_FIRST_TIME,
            if seed % 5 == 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(c, GAME_GP + GP_SPEECH_POST, POST_HOOK);
        c.g[A0][0] = sx(SYS);
        r
    }

    fn run(typed: fn(&mut Cpu), entry: u32, extra: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, SEEDS, &|c, seed| {
            let mut r = fixture(c, seed, MAGIC as u64 ^ entry as u64, entry);
            extra(c, &mut r, seed);
        });
    }

    fn standard(typed: fn(&mut Cpu), entry: u32) {
        run(typed, entry, &|_, _, _| {});
    }

    // Shared `dj_say_line` branches: speech off (no further call), speech on with rejected event
    // context (only the two calls), accepted (language mask, BE/track category, MakeId, post hook).

    #[test]
    fn dj_say_20c8_boundary() {
        standard(a_dj_say_20c8, 0x002a_2018);
    }

    #[test]
    fn dj_say_20c9_boundary() {
        standard(a_dj_say_20c9, 0x002a_20d0);
    }

    #[test]
    fn ssx_audio_system_dj_say_20ca_boundary() {
        standard(a_ssx_audio_system_dj_say_20ca, 0x002a_2188);
    }

    #[test]
    fn dj_say_20e7_boundary() {
        standard(a_dj_say_20e7, 0x002a_2260);
    }

    #[test]
    fn dj_say_20e8_boundary() {
        standard(a_dj_say_20e8, 0x002a_2318);
    }

    #[test]
    fn dj_say_20ba_boundary() {
        standard(a_dj_say_20ba, 0x002a_2638);
    }

    #[test]
    fn dj_say_212b_boundary() {
        standard(a_dj_say_212b, 0x002a_2ad0);
    }

    #[test]
    fn ssx_audio_system_dj_say_2102_boundary() {
        standard(a_ssx_audio_system_dj_say_2102, 0x002a_2938);
    }

    // Branches: speech off, rejected context, accepted with the full-64-bit track value compared
    // against -1 (direct pass-through, including noncanonical high words) or the BE/track lookup.

    #[test]
    fn ssx_audio_system_dj_say_20e9_boundary() {
        run(
            a_ssx_audio_system_dj_say_20e9,
            0x002a_23d0,
            &|c, _r, seed| {
                let track: u64 = match (seed / 6) % 9 {
                    0 => u64::MAX,
                    1 => 0,
                    2 => 0x15,
                    3 => 0x16,
                    4 => 0xffff_ffff_0000_0005,
                    5 => 0x0000_0001_0000_0000,
                    6 => 0x0000_0000_ffff_ffff,
                    7 => (seed as u64) << 32 | 3,
                    _ => 0x8000_0000_0000_0000,
                };
                c.g[A1][0] = track;
            },
        );
    }

    // Branches: speech off, rejected context, accepted with 0, small, all-ones, high-word and
    // noncanonical context values forwarded in full to GetSpeechContextMask.

    #[test]
    fn ssx_audio_system_dj_say_20cc_boundary() {
        run(
            a_ssx_audio_system_dj_say_20cc,
            0x002a_24b0,
            &|c, _r, seed| {
                let context: u64 = match (seed / 6) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => u64::MAX,
                    4 => 0x1_0000_0000,
                    5 => 0xffff_ffff_ffff_fff0,
                    6 => 0x0000_0001_0000_0002,
                    _ => (seed as u64) << 32 | 2,
                };
                c.g[A1][0] = context;
            },
        );
    }

    // Branches: speech off, rejected context, accepted with the BE/track lookup and a sign-extended
    // track word or noncanonical context forwarded in full to GetSpeechContextMask.

    #[test]
    fn ssx_audio_system_dj_say_20cc_2_boundary() {
        run(
            a_ssx_audio_system_dj_say_20cc_2,
            0x002a_2568,
            &|c, _r, seed| {
                let context: u64 = match (seed / 6) % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => u64::MAX,
                    4 => 0x1_0000_0000,
                    5 => 0xffff_ffff_ffff_fff0,
                    6 => 0x0000_0001_0000_0002,
                    _ => (seed as u64) << 32 | 2,
                };
                c.g[A1][0] = context;
            },
        );
    }

    // Branches: speech off, rejected context, accepted with the pending word zero/nonzero (cleared
    // only when nonzero), and every zero/nonzero combination of the full 64-bit choice/language
    // arguments (including high-word-only values).

    #[test]
    fn ssx_audio_system_dj_say20e5_boundary() {
        run(
            a_ssx_audio_system_dj_say20e5,
            0x002a_26f0,
            &|c, _r, seed| {
                let choice: u64 = match (seed / 2) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    _ => 0x8000_0000_0000_0000,
                };
                let language: u64 = match (seed / 8) % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x1_0000_0000,
                    _ => 0x0000_0001_0000_0000,
                };
                c.g[A1][0] = choice;
                c.g[A2][0] = language;
            },
        );
    }

    // Branches: speech off, rejected context, accepted (language mask then MakeId and post hook).

    #[test]
    fn ssxaudiosystem_djsay20e6_boundary() {
        standard(a_ssxaudiosystem_djsay20e6, 0x002a_27d8);
    }

    // Branches: speech off, rejected context, accepted with key negative (full 64-bit sign), 999,
    // below 100, 100.. and noncanonical high words (each mask choice and the four-argument post).

    #[test]
    fn ssx_audio_system_dj_say_20cf_boundary() {
        run(
            a_ssx_audio_system_dj_say_20cf,
            0x002a_2860,
            &|c, _r, seed| {
                let key: u64 = match (seed / 6) % 11 {
                    0 => 0,
                    1 => 31,
                    2 => 99,
                    3 => 100,
                    4 => 131,
                    5 => 999,
                    6 => 0xffff_ffff_ffff_ffff,
                    7 => 0x8000_0000_0000_0000,
                    8 => 0x0000_0001_0000_0005,
                    9 => 0xffff_ffff_0000_0005,
                    _ => 0x0000_0001_0000_03e7,
                };
                c.g[A1][0] = key;
            },
        );
    }

    // Branches: speech off (no write), rejected context (write 1 only), accepted (language mask,
    // current mLine8492Played forwarded to the post hook, then write 1).

    #[test]
    fn ssx_audio_system_dj_say_212c_boundary() {
        standard(a_ssx_audio_system_dj_say_212c, 0x002a_2b88);
    }
}
