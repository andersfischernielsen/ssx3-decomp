//! `soundsys_25` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-25`): the
//! `SSXAudioSystem` grunt-bank loader, speech context mask, track category, PA race-intro /
//! 20BB lines, arcade 2145 line, intro-music scheduler, and the `CrowdAudio` sample-list add,
//! instance init and constructor.
//!
//! The audio system is a typed object (`ssx3_game_base::audio::SsxAudio`): its named fields (the
//! first-time-on-peak word, the crowd instances) are read and written through
//! `read_audio`/`with_audio`, and a crowd sample list, a pointer into the audio system's crowd
//! data, is opened to the raw list code with `peek_at`/`lend_at`. The vptrs, the virtual-base
//! pointers, the speech system and the speech post hook stay in guest RAM. Calls to every other
//! function stay `gcall`/`call_ptr` by address so the call logs match the old bodies' (same-file
//! typed functions included).
//!
//! `SSXAudioSystem_LoadGruntBank` (0x0029f3f8) is native: the two bank paths (`"%s%s"` over
//! `data/audio/` and a `GRNT_*.bnk` name picked by the grunt voice) are Rust byte strings; each
//! `SndBankMan_LoadBank` (0x28bc58) call is lent its own guest buffer (`scratch::lend`) that typed
//! code filled (the accepted bridge), so no legacy `sprintf` writes guest-stack scratch.
//!
//! Floats: `SSXAudioSystem_ArcadeSay2145`'s `0 <= value` test uses `FpuF32` total order; the
//! explicit `f12 = 0` (from `mtc1 $0, $f12` or `mov.s $f12, $f20` with `f20 = 0`) is set at the
//! old points. `CrowdAudio_ctor`'s stack vtable copies are the accepted `.rodata`-to-stack bridge
//! (the pointers stored into the objects are reproduced at the old frame's offsets).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves (apart from
//! the ctor's vtable scratch), event delivery bookkeeping in the clear loops (the old checks are
//! kept, native code charges no cycles), stale argument registers left for callees that ignore
//! them, and `v0` leftovers of void functions. Kernel services: none (all calls are guest calls).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, audio_vbase, read_audio, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{Ai, read_rider};
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::{set_vbase, vbase};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const GET_SELECTED_SONG_SED_VALUE: u32 = 0x002b_4908;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const SOUND_MANAGER_REF_CTOR: u32 = 0x002a_de88;
const SND_BANK_MAN_CTOR: u32 = 0x0028_b9b8;
const MIDI_BANKS_CTOR: u32 = 0x002a_8140;

// --- Guest state and offsets. ----------------------------------------------------------------

/// `SSXAudioSystem`: the speech system (`+0x5560`), the music request word (`+0x578c`) and the
/// sound-root holder (`+0x118`).
const SYS_SPEECH: u32 = 0x5560;
#[cfg(test)]
const SYS_MUSIC_REQUEST: u32 = 0x578c;
const SYS_SOUND_ROOT: u32 = 0x118;

/// The split/network mode byte (`0x535c11`) and the gp-relative words the old bodies read:
/// the world pointer (`gp - 0x848`) and the speech post hook (`gp + 0x173c`). The crowd ctor
/// publishes itself at `gp + 0x608`.
const GAME_MODE_BYTE: u32 = 0x0053_5c11;
const GP_WORLD_OFF: u32 = 0x848;
const GP_SPEECH_POST: u32 = 0x173c;
const GP_CROWD_AUDIO: u32 = 0x608;

/// World object pointer field (`+0xc0`) to the mode word.
const WORLD_MODE_PTR: u32 = 0xc0;

/// The 64-bit bank-monitor timer constant (`.lit4`/`.rodata`, 8-byte aligned quadword).
const TIMER_KEY_ADDR: u32 = 0x004a_3650;

/// `CrowdAudio` / `cCrowdAudio` vtable constants stored into the sub-objects.
const VT_CROWD: u32 = 0x0048_37f8;
const VT_BANK_SUB: u32 = 0x0048_3818;
const VT_BANK_SUB2: u32 = 0x0048_3838;
const VT_BANK_AB0: u32 = 0x0048_3b48;

/// `CrowdAudio` sample lists: count (`+0`), up to five items (`+4`..), list stride `0x54`.
const SAMPLE_LIST_COUNT: u32 = 0x0;
const SAMPLE_LIST_ITEMS: u32 = 0x4;
const SAMPLE_LIST_MAX: i64 = 5;
const CROWD_ENTRY_BASE: u32 = 0x1c;
const CROWD_ENTRY_STRIDE: u32 = 0x54;

// --- Helpers. --------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Call `f` with eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`), returning the
/// full 64-bit `v0`.
fn call_full8(c: &mut Cpu, f: u32, args: [u64; 8]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&args))?.v0)
}

// --- SSXAudioSystem_LoadGruntBank. -------------------------------------------------------------

/// The common path prefix (`.rodata` 0x482e88) of every grunt bank.
const GRUNT_DIR: &[u8] = b"data/audio/";
/// The bank slots `SndBankMan_LoadBank` is asked for: the voice's grunt bank and the AI bank.
const GRUNT_SLOT: u32 = 0xe;
const GRUNT_AI_SLOT: u32 = 0xf;
const GRUNT_AI_FILE: &[u8] = b"GRNT_AI.bnk";

/// The grunt bank file of a voice (`GetGruntVoice`'s result, compared unsigned over all 64
/// bits): the ten `.rodata` names (0x482e98..) through the jump table at 0x482f60, and
/// `GRNT_none.bnk` (0x482f38) for every other value.
fn grunt_bank_file(voice: u64) -> &'static [u8] {
    match voice {
        0 => b"GRNT_mob.bnk",
        1 => b"GRNT_kao.bnk",
        2 => b"GRNT_ari.bnk",
        3 => b"GRNT_mac.bnk",
        4 => b"GRNT_zoe.bnk",
        5 => b"GRNT_grf.bnk",
        6 => b"GRNT_eli.bnk",
        7 => b"GRNT_nat.bnk",
        8 => b"GRNT_psy.bnk",
        9 => b"GRNT_vig.bnk",
        _ => b"GRNT_none.bnk",
    }
}

/// Load the bank slot `slot` from `GRUNT_DIR + file`: the path is a Rust byte string copied into
/// a typed-filled buffer lent to the one `SndBankMan_LoadBank(*(*(sys + 0x118)), slot, path, 0)`
/// call (the holder pointers are read after the text is built, as the old body does).
fn load_grunt_slot(c: &mut Cpu, sys: u32, slot: u32, file: &[u8]) -> R<()> {
    let mut path = GRUNT_DIR.to_vec();
    path.extend_from_slice(file);
    let size = (path.len() as u32).wrapping_add(1);
    scratch::lend(c, size, |c, buf| -> R<()> {
        for (i, b) in path.iter().enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        c.sb(buf.wrapping_add(path.len() as u32), 0);
        let holder = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
        let bank_man = vbase(c, holder);
        let _ = crate::bankmanager_3::call_snd_bank_man_load_bank_2(c, bank_man, slot, buf, 0)?;
        Ok(())
    })
}

/// `void SSXAudioSystem_LoadGruntBank(SSXAudioSystem* sys)` (0x29f3f8): load the voice's grunt
/// bank (`GetGruntVoice(sys, *(lib + 0x28))` picks the file) into bank slot 0xe, then the AI
/// grunt bank into slot 0xf. `GetSndLibrary` (0x28b1d8) is called with the caller's `a0` still
/// in place, as the old body leaves it.
pub fn ssx_audio_system_load_grunt_bank(c: &mut Cpu, sys: u32) -> R<()> {
    let race = crate::audio_update::call_get_race_man(c)?;
    let arg1 = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    let _ = crate::soundsys_14::call_ssx_audio_system_get_grunt_voice(c, arg1)?;
    let voice = c.g[V0][0];
    load_grunt_slot(c, sys, GRUNT_SLOT, grunt_bank_file(voice))?;
    load_grunt_slot(c, sys, GRUNT_AI_SLOT, GRUNT_AI_FILE)
}

// --- Speech context mask and track category. ------------------------------------------------

/// `int SSXAudioSystem_GetSpeechContextMask(SSXAudioSystem* self, int track, int sub)`
/// (0x2a1bd8): tracks 0..16 map through the jump table at 0x482f90 to one context bit; tracks
/// 17..21 resolve a context by `sub` (with `sub == -1` rejected by the 64-bit compare); every
/// other track or sub returns 0.
pub fn ssx_audio_system_get_speech_context_mask(track: u64, sub: u64) -> u32 {
    if track < 0x11 {
        return match track {
            0 => 0x1,
            1 => 0x2,
            2 => 0x4,
            3 => 0x8,
            4 => 0x10,
            5 => 0x40,
            6 => 0x80,
            7 => 0x100,
            8 => 0x200,
            9 => 0x400,
            10 => 0x800,
            11 => 0x1000,
            12 => 0x2000,
            13 => 0x4000,
            14 => 0x8000,
            15 => 0x1_0000,
            16 => 0x2_0000,
            _ => 0,
        };
    }
    if sub == u64::MAX {
        return 0;
    }
    match track {
        0x11 => match sub {
            0xe => 0x1,
            0xf => 0x40,
            0x10 => 0x200,
            _ => 0,
        },
        0x12 => match sub {
            0xe => 0x2,
            0x11 => 0x1000,
            _ => 0,
        },
        0x13 => match sub {
            0xe => 0x4,
            0x10 => 0x400,
            0x11 => 0x2000,
            _ => 0,
        },
        0x14 => match sub {
            0xe => 0x8,
            0xf => 0x80,
            _ => 0,
        },
        0x15 => match sub {
            0xe => 0x10,
            0xf => 0x100,
            0x10 => 0x800,
            0x11 => 0x4000,
            _ => 0,
        },
        _ => 0,
    }
}

/// `int SSXAudioSystem_TrackToCategory(SSXAudioSystem* self, int track)` (0x2a1e20): the jump
/// table at 0x483010 maps tracks 0..21 to categories 1, 2 or 4; any other track returns 0.
pub fn ssx_audio_system_track_to_category(track: u64) -> u32 {
    const CATEGORY: [u32; 22] = [
        1, 1, 2, 2, 4, 1, 2, 4, 1, 2, 4, 1, 2, 4, 1, 2, 4, 1, 1, 2, 2, 4,
    ];
    if track < 0x16 {
        CATEGORY[track as usize]
    } else {
        0
    }
}

// --- PA / arcade speech lines. -----------------------------------------------------------------

/// `void SSXAudioSystem_PASayRaceIntro(SSXAudioSystem* this)` (0x2a31c0): when PA speech is on,
/// not event mode 4, the split mode byte is clear, the world mode word is below 2 and no tracked
/// sound is playing, set speech event context 0x20c0 on `this + 0x5560` and post
/// `(SPCH_MakeId(1, 0, 0x20c0), 2, languageMask, 1)` through the gp hook.
pub fn ssx_audio_system_pa_say_race_intro(c: &mut Cpu, this: u32) -> R<()> {
    if crate::soundsys_2::call_audio_is_pa_speech_on(c, this)? == 0 {
        return Ok(());
    }
    if crate::soundsys_4::call_ssx_audio_system_is_event_mode4(c)? != 0 {
        return Ok(());
    }
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if c.lb(GAME_MODE_BYTE) != 0 {
        return Ok(());
    }
    let gpv = gp(c);
    let world = rd32(c, gpv.wrapping_sub(GP_WORLD_OFF));
    let mode_ptr = rd32(c, world.wrapping_add(WORLD_MODE_PTR));
    let mode = i64::from(ssx3_game_base::gamemode::read_game_mode_man(
        c,
        mode_ptr,
        |m| m.heat_num,
    ));
    if mode >= 2 {
        return Ok(());
    }
    if crate::soundsys_9::call_ssx_audio_system_is_tracked_sound_playing(c, this, 0, 0)? != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20c0, 0, 0xb, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20c0)?;
    let hook = rd32(c, gpv.wrapping_add(GP_SPEECH_POST));
    gcall(c, hook, [id, 2, language, 1])?;
    Ok(())
}

/// `void SSXAudioSystem_PASay20BB(SSXAudioSystem* this)` (0x2a39e0): when PA speech is on, set
/// speech event context 0x20bb on `this + 0x5560`, pass the track word from the BE track info
/// to `GetSpeechContextMask(this, track, -1)` and post the line with the language and context
/// masks (`argc = 2`).
pub fn ssx_audio_system_pa_say_20bb(c: &mut Cpu, this: u32) -> R<()> {
    if crate::soundsys_2::call_audio_is_pa_speech_on(c, this)? == 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x20bb, 0, 0xb, 0, 0, c.f[12],
    )? == 0
    {
        return Ok(());
    }
    let language = crate::soundsys_24::call_ssx_audio_get_language_mask(c, this)?;
    let _be = crate::asyncsys::call_ssx_audio_system_get_be_library(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    let info = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
    let track = rd32(c, info);
    let mask = call_ssx_audio_system_get_speech_context_mask(c, track, 0xffff_ffff)?;
    let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x20bb)?;
    let g = gp(c);
    let hook = rd32(c, g.wrapping_add(GP_SPEECH_POST));
    gcall(c, hook, [id, 2, language, mask])?;
    Ok(())
}

/// `void SSXAudioSystem_ArcadeSay2145(SSXAudioSystem* this, void* who, int arg)` (0x2a3eb8):
/// when arcade speech is on, `who` is non-null with `who->+0x470 < 0` (float, PS2 total order)
/// and no replay is playing, set speech event context 0x2145 and post the line through the hook
/// with the caller's `arg`.
pub fn ssx_audio_system_arcade_say_2145(c: &mut Cpu, this: u32, who: u64, arg: u32) -> R<()> {
    if crate::soundsys_2::call_audio_is_arcade_speech_on(c, this)? == 0 {
        return Ok(());
    }
    if who == 0 {
        return Ok(());
    }
    let value = FpuF32::from_f32(read_rider(c, who as u32, |x| x.finish_time));
    if FpuF32::ZERO.le(value) {
        return Ok(());
    }
    if crate::audio_update::call_is_replay_playing(c)? != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    if crate::bankmonitor_2::call_speech_system_set_event_context(
        c, speech, 0, 0x2145, 0, 0xc, 0, 0, c.f[12],
    )? != 0
    {
        let id = ssx3_game_sys::snd_lookup::call_make_id(c, 1, 0, 0x2145)?;
        let g = gp(c);
        let hook = rd32(c, g.wrapping_add(GP_SPEECH_POST));
        gcall(c, hook, [id, 1, arg])?;
    }
    Ok(())
}

/// `void SSXAudioSystem_ScheduleIntroMusic(SSXAudioSystem* this)` (0x2a4a78): unless a music
/// request is pending or the mode byte is set, add a bank-monitor timer for the intro music:
/// for track group 5 a fixed one after cue 0xd, otherwise one carrying the selected song's sed
/// value. The 64-bit timer key is passed full-width in `a2` with the hook index in `t0`.
pub fn ssx_audio_system_schedule_intro_music(c: &mut Cpu, this: u32) -> R<()> {
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _ = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
    if read_audio(c, this, |a| a.first_time_on_peak) != 0 {
        return Ok(());
    }
    if c.lb(GAME_MODE_BYTE) != 0 {
        return Ok(());
    }
    if crate::bankmanager_2::call_ssx_audio_system_is_track_group5(c, this)? != 0 {
        let _ = crate::bankmanager::call_ssx_audio_system_set_music_state(c, this, 0xd)?;
        let timer = c.bus.read64(TIMER_KEY_ADDR);
        let holder = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let monitor = vbase(c, holder).wrapping_add(0x1d8);
        call_full8(
            c,
            BANK_MONITOR_ADD_TIMER,
            [sx(monitor), 2, timer, 0, 2, 0, 0, 0],
        )?;
        return Ok(());
    }
    let holder = this.wrapping_add(SYS_SOUND_ROOT);
    let root = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let monitor = vbase(c, root).wrapping_add(0x1d8);
    let sed = call_full8(
        c,
        GET_SELECTED_SONG_SED_VALUE,
        [sx(holder), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let timer = c.bus.read64(TIMER_KEY_ADDR);
    call_full8(
        c,
        BANK_MONITOR_ADD_TIMER,
        [sx(monitor), 2, timer, 0, 4, sed, 0, 0],
    )?;
    Ok(())
}

// --- CrowdAudio sample list / instance / constructor. -----------------------------------------

/// `int CrowdAudio_AddSampleFile(SampleList* list, const char* name, int flags)` (0x2a4c28):
/// append the sample file when the list's signed count is below 5; stores the low word of
/// `EAFile_LoadFile(name, flags)` at `list + 4 + 4*count`, and increments the count (returning
/// 1) when the reloaded slot is nonzero.
pub fn crowd_audio_add_sample_file(c: &mut Cpu, list: u32, name: u32, flags: u32) -> R<u32> {
    // `list` is a cheer category of the audio system's crowd data (`tCrowdEventData`): the typed
    // object's bytes at the pointer are open to these reads and writes, not to the file load.
    if c.peek_at(&[list], |c| c.lw(list)) as i64 >= SAMPLE_LIST_MAX {
        return Ok(0);
    }
    let file = ssx3_game_sys::eafile::call_adapt_load_file(c, name, flags)?;
    Ok(c.lend_at(&[list], |c| {
        let count = rd32(c, list);
        let slot = list
            .wrapping_add(SAMPLE_LIST_ITEMS)
            .wrapping_add(count.wrapping_shl(2));
        wr32(c, slot, file);
        let count2 = rd32(c, list);
        let slot2 = list
            .wrapping_add(SAMPLE_LIST_ITEMS)
            .wrapping_add(count2.wrapping_shl(2));
        let stored = c.lw(slot2);
        let next = count2.wrapping_add(1);
        if stored != 0 {
            wr32(c, list.wrapping_add(SAMPLE_LIST_COUNT), next);
            1
        } else {
            0
        }
    }))
}

/// `CrowdAudio* CrowdAudio_InitInstance(CrowdAudio* self)` (0x2a4d68): clear the instance
/// fields, the 12-byte entries from +0x20 to +0xdc, and the three 0x30-byte slots; returns
/// `self`.
pub fn crowd_audio_init_instance(c: &mut Cpu, this: u32) -> u32 {
    {
        let inst = c.object::<crate::sound_state::CrowdInstance>(this);
        inst.pos = [0; 4];
        inst.handle = 0xffff_ffff;
        inst.id_word = 0xffff_ffff;
        inst.source_count = 0;
    }
    let mut v1: i32 = 2;
    loop {
        v1 = v1.wrapping_sub(1);
        if v1 == -1 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002a_4d90);
        }
    }
    {
        let inst = c.object::<crate::sound_state::CrowdInstance>(this);
        inst.cheer_kind = 3;
        inst.cheer_handle = 0xffff_ffff;
        inst.mode = 0;
        inst.loudness = 0;
        inst.vol_control = 0;
        inst.state = 0;
        inst.volume = 0;
        inst.reaction = 0;
    }
    for i in 0..15usize {
        c.object::<crate::sound_state::CrowdInstance>(this).sources[i] = [0; 3];
        if i < 14 && event_due(c) {
            deliver_event_here(c, 0x002a_4de0);
        }
    }
    let mut index: u32 = 0;
    loop {
        {
            let inst = c.object::<crate::sound_state::CrowdInstance>(this);
            crate::sound_state::crowd_group_set(inst, index as usize, 8, index);
            crate::sound_state::crowd_group_set(inst, index as usize, 0, 0xffff_ffff);
            crate::sound_state::crowd_group_set(inst, index as usize, 1, 0xffff_ffff);
            crate::sound_state::crowd_group_set(inst, index as usize, 2, 0);
        }
        index = index.wrapping_add(1);
        let more = (sx(index) as i64) < 3;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002a_4e10);
        }
    }
    this
}

/// `CrowdAudio_ctor(CrowdAudio* this, int inchrg, int banks, int count, void* heap)`
/// (0x2a69a0): with `inchrg` set build the sound-manager reference and bank manager inside
/// `this`, run the MIDI bank base constructor, rewrite the sub-object vtables, copy the two
/// vtable tables onto the stack (rebased when not in charge), install the crowd vtable and
/// clear/initialize the three 0x54-byte crowd entries. Returns `this`.
pub fn crowd_audio_ctor(
    c: &mut Cpu,
    this: u32,
    inchrg: u64,
    banks: u64,
    count: u64,
    heap: u64,
) -> R<u32> {
    if inchrg != 0 {
        let sub_this = sx(this.wrapping_add(0x118));
        let owner = sx(this.wrapping_add(0x120));
        // The virtual-base words: `cBankSys` -> its bank manager, the manager's play options
        // -> the sound-manager reference.
        set_vbase(c, this, owner as u32);
        set_vbase(c, this.wrapping_add(0x2f8), sub_this as u32);
        call_full8(
            c,
            SOUND_MANAGER_REF_CTOR,
            [sub_this, heap, banks, count, 0, 0, 0, 0],
        )?;
        let a0 = sx(vbase(c, this));
        call_full8(c, SND_BANK_MAN_CTOR, [a0, 0, banks, heap, 0, 0, 0, 0])?;
    }
    call_full8(c, MIDI_BANKS_CTOR, [sx(this), 0, banks, heap, 0, 0, 0, 0])?;
    let v1 = vbase(c, this);
    let v0 = vbase(c, v1.wrapping_add(0x1d8));
    wr32(c, v0.wrapping_add(0x4), VT_BANK_SUB);
    let v1 = vbase(c, this);
    wr32(c, v1.wrapping_add(0xab0), VT_BANK_AB0);
    let v0 = vbase(c, this);
    wr32(c, v0.wrapping_add(0x1d4), VT_BANK_SUB2);
    if inchrg == 0 {
        // The vtable copies stay in guest memory (their addresses go into the objects'
        // vtable words), at the old frame's size and offsets.
        scratch::lend(c, 0xb0, |c, sp| -> R<()> {
            let q0 = c.ld(VT_BANK_SUB);
            let q1 = c.ld(VT_BANK_SUB + 8);
            let q2 = c.ld(VT_BANK_SUB + 0x10);
            let q3 = c.ld(VT_BANK_SUB + 0x18);
            c.sd(sp, q0);
            c.sd(sp.wrapping_add(8), q1);
            c.sd(sp.wrapping_add(0x10), q2);
            c.sd(sp.wrapping_add(0x18), q3);
            let v0 = vbase(c, this);
            let lhu_base = c.lhu(VT_BANK_SUB + 8) as u32;
            let v1 = vbase(c, v0.wrapping_add(0x1d8));
            let t3 = c.ld(VT_BANK_SUB2);
            wr32(c, v1.wrapping_add(4), sp);
            let v1_q = c.ld(VT_BANK_SUB2 + 0x28);
            let t1 = vbase(c, this);
            let a3_q = c.ld(VT_BANK_SUB2 + 0x8);
            let v0 = vbase(c, t1.wrapping_add(0x1d8));
            let t2_q = c.ld(VT_BANK_SUB2 + 0x10);
            let v0 = v0.wrapping_sub(0x118);
            let t0_q = c.ld(VT_BANK_SUB2 + 0x18);
            let v0 = this.wrapping_sub(v0);
            let a2_q = c.ld(VT_BANK_SUB2 + 0x20);
            let a1_q = c.ld(VT_BANK_SUB2 + 0x30);
            let a0 = lhu_base.wrapping_add(v0);
            c.sd(sp.wrapping_add(0x28), a3_q);
            c.sd(sp.wrapping_add(0x48), v1_q);
            c.sh(sp.wrapping_add(0x8), a0 as u64);
            c.sd(sp.wrapping_add(0x20), t3);
            c.sd(sp.wrapping_add(0x30), t2_q);
            c.sd(sp.wrapping_add(0x38), t0_q);
            c.sd(sp.wrapping_add(0x40), a2_q);
            c.sd(sp.wrapping_add(0x50), a1_q);
            wr32(c, t1.wrapping_add(0x1d4), sp.wrapping_add(0x20));
            let v1_lhu = c.lhu(VT_BANK_SUB2 + 8) as u32;
            let v0 = vbase(c, this);
            let v0 = v0.wrapping_sub(0x120);
            let v0 = this.wrapping_sub(v0);
            let v1 = v1_lhu.wrapping_add(v0);
            c.sh(sp.wrapping_add(0x28), v1 as u64);
            Ok(())
        })?;
    }
    if inchrg == 0 {
        // A base of the audio system: the typed audio system's crowd instances.
        with_audio(c, this, |a| {
            a.crowd_num_instances = 0;
            a.crowd_instances = 0;
        });
    } else {
        wr32(c, this.wrapping_add(0x14), 0);
        wr32(c, this.wrapping_add(0x18), 0);
    }
    wr32(c, this.wrapping_add(0xc), VT_CROWD);
    // The three crowd entries, three sample lists each.
    for entry in 0..3u32 {
        let list = this
            .wrapping_add(CROWD_ENTRY_BASE)
            .wrapping_add(entry.wrapping_mul(CROWD_ENTRY_STRIDE));
        let _ = crate::soundsys_4::call_crowd_audio_init_sample_list(c, list)?;
        let _ = crate::soundsys_4::call_crowd_audio_init_sample_list(c, list.wrapping_add(0x18))?;
        let _ = crate::soundsys_4::call_crowd_audio_init_sample_list(c, list.wrapping_add(0x30))?;
    }
    wr32(c, gp(c).wrapping_add(GP_CROWD_AUDIO), this);
    Ok(this)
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

fn a_ssx_audio_system_get_speech_context_mask(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_get_speech_context_mask)
}

fn e_ssx_audio_system_get_speech_context_mask(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_get_speech_context_mask(a.d(1), a.d(2));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_track_to_category(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_track_to_category)
}

fn e_ssx_audio_system_track_to_category(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_track_to_category(a.d(1));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_pa_say_race_intro(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_pa_say_race_intro)
}

fn e_ssx_audio_system_pa_say_race_intro(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_pa_say_race_intro(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_pa_say_20bb(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_pa_say_20bb)
}

fn e_ssx_audio_system_pa_say_20bb(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_pa_say_20bb(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_arcade_say_2145(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_arcade_say_2145)
}

fn e_ssx_audio_system_arcade_say_2145(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_arcade_say_2145(c, a.w(0), a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_schedule_intro_music(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_schedule_intro_music)
}

fn e_ssx_audio_system_schedule_intro_music(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_schedule_intro_music(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_add_sample_file(c: &mut Cpu) {
    adapt(c, e_crowd_audio_add_sample_file)
}

fn e_crowd_audio_add_sample_file(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(crowd_audio_add_sample_file(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_crowd_audio_init_instance(c: &mut Cpu) {
    adapt(c, e_crowd_audio_init_instance)
}

fn e_crowd_audio_init_instance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(crowd_audio_init_instance(c, a.w(0))))
}

fn a_crowd_audio_ctor(c: &mut Cpu) {
    adapt(c, e_crowd_audio_ctor)
}

fn e_crowd_audio_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(crowd_audio_ctor(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_ssx_audio_system_load_grunt_bank(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_load_grunt_bank)
}

fn e_ssx_audio_system_load_grunt_bank(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_load_grunt_bank(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// SSXAudioSystem_ScheduleIntroMusic called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_schedule_intro_music(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a4a78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_schedule_intro_music)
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
        let r = ssx_audio_system_schedule_intro_music(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_PASay20BB called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_pa_say_20bb(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a39e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_pa_say_20bb)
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
        let r = ssx_audio_system_pa_say_20bb(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_ArcadeSay2145 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_arcade_say_2145(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a3eb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_arcade_say_2145)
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
        let ra = c.g[RA][0];
        let r = ssx_audio_system_arcade_say_2145(c, x0, ssx3_ee_rt::cpu::sx(x1), x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetSpeechContextMask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_get_speech_context_mask(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a1bd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_get_speech_context_mask)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_get_speech_context_mask(
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_TrackToCategory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ssx_audio_system_track_to_category(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a1e20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ssx_audio_system_track_to_category)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = ssx_audio_system_track_to_category(ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a69a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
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
        let r = crowd_audio_ctor(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
        );
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_f3f8,
        a_ssx_audio_system_load_grunt_bank,
        "SSXAudioSystem_LoadGruntBank",
    ),
    (
        0x002a_1bd8,
        a_ssx_audio_system_get_speech_context_mask,
        "SSXAudioSystem_GetSpeechContextMask",
    ),
    (
        0x002a_1e20,
        a_ssx_audio_system_track_to_category,
        "SSXAudioSystem_TrackToCategory",
    ),
    (
        0x002a_31c0,
        a_ssx_audio_system_pa_say_race_intro,
        "SSXAudioSystem_PASayRaceIntro",
    ),
    (
        0x002a_39e0,
        a_ssx_audio_system_pa_say_20bb,
        "SSXAudioSystem_PASay20BB",
    ),
    (
        0x002a_3eb8,
        a_ssx_audio_system_arcade_say_2145,
        "SSXAudioSystem_ArcadeSay2145",
    ),
    (
        0x002a_4a78,
        a_ssx_audio_system_schedule_intro_music,
        "SSXAudioSystem_ScheduleIntroMusic",
    ),
    (
        0x002a_4c28,
        a_crowd_audio_add_sample_file,
        "CrowdAudio_AddSampleFile",
    ),
    (
        0x002a_4d68,
        a_crowd_audio_init_instance,
        "CrowdAudio_InitInstance",
    ),
    (0x002a_69a0, a_crowd_audio_ctor, "CrowdAudio_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// `Rider::finish_time` (`+0x470`), written raw by the fixtures.
    const WHO_FLOAT: u32 = 0x470;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, fill, put_words};

    const GATE: u32 = DATA + 0x2460;
    const MAGIC: u32 = 0x5e20_0037;

    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x10000;

    const SYS: u32 = DATA + 0x12000;
    const WORLD: u32 = DATA + 0x18000;
    const MODE_OBJ: u32 = DATA + 0x18200;
    const TRACK_OBJ: u32 = DATA + 0x18300;
    const WHO: u32 = DATA + 0x18800;
    const CTOR_OBJ: u32 = DATA + 0x19000;
    const CTOR_BANK: u32 = DATA + 0x1a000;
    const CTOR_SUB: u32 = DATA + 0x1b000;
    const INIT_OBJ: u32 = DATA + 0x1c000;
    const SAMPLE_LIST: u32 = DATA + 0x1d100;
    const HOLDER: u32 = DATA + 0x17900;
    const MUSIC_BASE: u32 = DATA + 0x17a00;
    const GRUNT_LIB: u32 = DATA + 0x1f000;
    const BANK_MAN: u32 = DATA + 0x1f100;
    const LOAD_LOG: u32 = DATA + 0x1f400;

    const CFG_PA_ON: u32 = 0x00;
    const CFG_EVENT4: u32 = 0x04;
    const CFG_BE: u32 = 0x08;
    const CFG_IFACE: u32 = 0x0c;
    const CFG_TRACKED: u32 = 0x10;
    const CFG_SET_OK: u32 = 0x14;
    const CFG_LANG: u32 = 0x18;
    const CFG_LIB: u32 = 0x1c;
    const CFG_TRACKINFO: u32 = 0x20;
    const CFG_ID: u32 = 0x24;
    const CFG_ARCADE_ON: u32 = 0x28;
    const CFG_REPLAY: u32 = 0x2c;
    const CFG_GROUP5: u32 = 0x30;
    const CFG_MUSIC_CHANGED: u32 = 0x34;
    const CFG_ADD_TIMER_N: u32 = 0x38;
    const CFG_SED_LO: u32 = 0x3c;
    const CFG_SED_HI: u32 = 0x40;
    const CFG_EA_LO: u32 = 0x44;
    const CFG_EA_HI: u32 = 0x48;
    const CFG_CTOR_MUTATE: u32 = 0x4c;
    const CFG_CTOR_THIS: u32 = 0x50;
    const CFG_CTOR_NEW: u32 = 0x54;
    const CFG_MIDI_MUTATE: u32 = 0x58;
    const CFG_MIDI_NEW: u32 = 0x5c;
    const CFG_MASK: u32 = 0x60;
    const CFG_CTX_N: u32 = 0x64;
    const CFG_GRUNT_LIB: u32 = 0x68;
    const CFG_GRUNT_VOICE_LO: u32 = 0x6c;
    const CFG_GRUNT_VOICE_HI: u32 = 0x70;
    const CFG_LOAD_N: u32 = 0x74;
    const CFG_CTX_LOG: u32 = 0x100;
    const CFG_TIMER_LOG: u32 = 0x300;

    const SPEECH_TABLE: [u32; 17] = [
        0x002a1c44, 0x002a1c80, 0x002a1cac, 0x002a1ce8, 0x002a1d14, 0x002a1c54, 0x002a1cf8,
        0x002a1d24, 0x002a1c64, 0x002a1cbc, 0x002a1bfc, 0x002a1c90, 0x002a1ccc, 0x002a1c04,
        0x002a1c0c, 0x002a1c14, 0x002a1c1c,
    ];
    const TRACK_TABLE: [u32; 22] = [
        0x002a1e44, 0x002a1e44, 0x002a1e4c, 0x002a1e4c, 0x002a1e54, 0x002a1e44, 0x002a1e4c,
        0x002a1e54, 0x002a1e44, 0x002a1e4c, 0x002a1e54, 0x002a1e44, 0x002a1e4c, 0x002a1e54,
        0x002a1e44, 0x002a1e4c, 0x002a1e54, 0x002a1e44, 0x002a1e44, 0x002a1e4c, 0x002a1e4c,
        0x002a1e54,
    ];
    const VT_BASE: [u64; 4] = [
        0x000000000000fee8,
        0x002a6b500000fee8,
        0x002adf8000000000,
        0x0000000000000000,
    ];
    const VT_OTHER: [u64; 7] = [
        0x000000000000fee0,
        0x002a6b500000fee0,
        0x0028beb800000000,
        0x0028bee000000000,
        0x0028bf1000000000,
        0x0028bf3800000000,
        0x0000000000000000,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The NUL-terminated string at `a` (bounded; fixture strings are short).
    fn cstr_at(c: &mut Cpu, a: u32) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..0x100u32 {
            let b = c.bus.read8(a.wrapping_add(i));
            if b == 0 {
                break;
            }
            out.push(b);
        }
        out
    }

    fn put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn drop_sprintf(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0041_7828 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// The `.rodata` the old body reads: the jump table at 0x482f60 and the strings.
    fn write_grunt_rodata(c: &mut Cpu) {
        put_words(
            c,
            0x0048_2f60,
            &[
                0x0029_f47c,
                0x0029_f4ac,
                0x0029_f524,
                0x0029_f464,
                0x0029_f4c4,
                0x0029_f50c,
                0x0029_f44c,
                0x0029_f4f4,
                0x0029_f494,
                0x0029_f4dc,
            ],
        );
        put_str(c, 0x004a_36e0, b"%s%s");
        put_str(c, 0x0048_2e88, b"data/audio/");
        for (at, name) in [
            (0x0048_2e98u32, &b"GRNT_eli.bnk"[..]),
            (0x0048_2ea8, b"GRNT_mac.bnk"),
            (0x0048_2eb8, b"GRNT_mob.bnk"),
            (0x0048_2ec8, b"GRNT_psy.bnk"),
            (0x0048_2ed8, b"GRNT_kao.bnk"),
            (0x0048_2ee8, b"GRNT_zoe.bnk"),
            (0x0048_2ef8, b"GRNT_vig.bnk"),
            (0x0048_2f08, b"GRNT_nat.bnk"),
            (0x0048_2f18, b"GRNT_grf.bnk"),
            (0x0048_2f28, b"GRNT_ari.bnk"),
            (0x0048_2f38, b"GRNT_none.bnk"),
            (0x0048_2f48, b"GRNT_AI.bnk"),
        ] {
            put_str(c, at, name);
        }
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
                    $(hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);)*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_is_pa_speech_on s08 OVERRIDE_0029F128 f_0029f128__generated |c| {
            let v = c.bus.read32(CFG + CFG_PA_ON);
            answer(c, v)
        };
        fake_is_event_mode4 s08 OVERRIDE_002A4040 f_002a4040__generated |c| {
            let v = c.bus.read32(CFG + CFG_EVENT4);
            answer(c, v)
        };
        fake_be_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(CFG + CFG_BE);
            answer(c, v)
        };
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let v = c.bus.read32(CFG + CFG_IFACE);
            answer(c, v)
        };
        fake_is_tracked s08 OVERRIDE_00295028 f_00295028__generated |c| {
            let v = c.bus.read32(CFG + CFG_TRACKED);
            answer(c, v)
        };
        fake_set_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            let n = c.bus.read32(CFG + CFG_CTX_N);
            c.bus.write32(CFG + CFG_CTX_N, n.wrapping_add(1));
            if n < 4 {
                let base = CFG + CFG_CTX_LOG + n * 64;
                for i in 0..8usize {
                    c.bus.write64(base + 8 * i as u32, c.g[A0 + i][0]);
                }
            }
            let v = c.bus.read32(CFG + CFG_SET_OK);
            answer(c, v)
        };
        fake_get_language_mask s08 OVERRIDE_0029F198 f_0029f198__generated |c| {
            let v = c.bus.read32(CFG + CFG_LANG);
            answer(c, v)
        };
        fake_get_be_library s07 OVERRIDE_0028B1E8 f_0028b1e8__generated |c| {
            let v = c.bus.read32(CFG + CFG_LIB);
            answer(c, v)
        };
        fake_get_track_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            let v = c.bus.read32(CFG + CFG_TRACKINFO);
            answer(c, v)
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let v = c.bus.read32(CFG + CFG_ID);
            answer(c, v)
        };
        fake_get_speech_context_mask s08 OVERRIDE_002A1BD8 f_002a1bd8__generated |c| {
            let v = c.bus.read32(CFG + CFG_MASK);
            answer(c, v)
        };
        fake_is_arcade_speech_on s08 OVERRIDE_0029F160 f_0029f160__generated |c| {
            let v = c.bus.read32(CFG + CFG_ARCADE_ON);
            answer(c, v)
        };
        fake_is_replay_playing s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG + CFG_REPLAY);
            answer(c, v)
        };
        fake_is_track_group5 s08 OVERRIDE_002A3F90 f_002a3f90__generated |c| {
            let v = c.bus.read32(CFG + CFG_GROUP5);
            answer(c, v)
        };
        fake_set_music_state s07 OVERRIDE_0028DEF0 f_0028def0__generated |c| {
            let v = c.bus.read32(CFG + CFG_MUSIC_CHANGED);
            answer(c, v)
        };
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            let n = c.bus.read32(CFG + CFG_ADD_TIMER_N);
            c.bus.write32(CFG + CFG_ADD_TIMER_N, n.wrapping_add(1));
            if n < 4 {
                let base = CFG + CFG_TIMER_LOG + n * 64;
                for i in 0..8usize {
                    c.bus.write64(base + 8 * i as u32, c.g[A0 + i][0]);
                }
            }
            answer(c, 0)
        };
        fake_get_selected_sed s08 OVERRIDE_002B4908 f_002b4908__generated |c| {
            let lo = c.bus.read32(CFG + CFG_SED_LO);
            let hi = c.bus.read32(CFG + CFG_SED_HI);
            c.g[V0][0] = ((hi as u64) << 32) | lo as u64;
            c.pc = c.g[RA][0] as u32;
        };
        fake_ea_load_file s14 OVERRIDE_003E1908 f_003e1908__generated |c| {
            let lo = c.bus.read32(CFG + CFG_EA_LO);
            let hi = c.bus.read32(CFG + CFG_EA_HI);
            c.g[V0][0] = ((hi as u64) << 32) | lo as u64;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sound_manager_ref_ctor s08 OVERRIDE_002ADE88 f_002ade88__generated |c| {
            if c.bus.read32(CFG + CFG_CTOR_MUTATE) != 0 {
                let this = c.bus.read32(CFG + CFG_CTOR_THIS);
                let new = c.bus.read32(CFG + CFG_CTOR_NEW);
                crate::difftest::store32(c, this, new);
            }
            answer(c, 0)
        };
        fake_snd_bank_man_ctor s07 OVERRIDE_0028B9B8 f_0028b9b8__generated |c| {
            answer(c, 0)
        };
        fake_midi_banks_ctor s08 OVERRIDE_002A8140 f_002a8140__generated |c| {
            if c.bus.read32(CFG + CFG_MIDI_MUTATE) != 0 {
                let this = c.g[A0][0] as u32;
                let new = c.bus.read32(CFG + CFG_MIDI_NEW);
                crate::difftest::store32(c, this, new);
            }
            answer(c, 0)
        };
        fake_init_sample_list s08 OVERRIDE_002A4BA8 f_002a4ba8__generated |c| answer(c, 0);
        fake_get_snd_library s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let v = c.bus.read32(CFG + CFG_GRUNT_LIB);
            answer(c, v)
        };
        fake_get_grunt_voice s08 OVERRIDE_0029F378 f_0029f378__generated |c| {
            let lo = c.bus.read32(CFG + CFG_GRUNT_VOICE_LO);
            let hi = c.bus.read32(CFG + CFG_GRUNT_VOICE_HI);
            c.g[V0][0] = ((hi as u64) << 32) | lo as u64;
            c.pc = c.g[RA][0] as u32;
        };
        // The old body's `sprintf(buf, "%s%s", a2, a3)`, formatted independently of the typed
        // side's Rust strings; the typed side makes no such call (dropped by the map).
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let dest = c.g[A0][0] as u32;
            let mut out = Vec::new();
            for r in [A2, A3] {
                let at = c.g[r][0] as u32;
                out.extend(cstr_at(c, at));
            }
            for (i, b) in out.iter().enumerate() {
                c.bus.write8(dest.wrapping_add(i as u32), *b);
            }
            c.bus.write8(dest.wrapping_add(out.len() as u32), 0);
            answer(c, 0)
        };
        // `SndBankMan_LoadBank(bank, slot, path, 0)`: journal the lanes and the path text.
        fake_load_bank s07 OVERRIDE_0028BC58 f_0028bc58__generated |c| {
            let n = c.bus.read32(CFG + CFG_LOAD_N);
            c.bus.write32(CFG + CFG_LOAD_N, n.wrapping_add(1));
            let base = LOAD_LOG + (n & 3) * 0x100;
            for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
                let v = if i == 2 { 0xfeed_0000 } else { c.g[r][0] };
                c.bus.write64(base + 8 * i as u32, v);
            }
            let at = c.g[A2][0] as u32;
            let path = cstr_at(c, at);
            c.bus.write32(base + 0x20, path.len() as u32);
            for (i, b) in path.iter().enumerate() {
                c.bus.write8(base + 0x24 + i as u32, *b);
            }
            answer(c, 0)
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

    fn clear_cfg(c: &mut Cpu) {
        for i in 0..0x100u32 {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn write_vtables(c: &mut Cpu) {
        for (i, q) in VT_BASE.iter().enumerate() {
            c.bus.write64(0x0048_3818 + 8 * i as u32, *q);
        }
        for (i, q) in VT_OTHER.iter().enumerate() {
            c.bus.write64(0x0048_3838 + 8 * i as u32, *q);
        }
    }

    // --- SSXAudioSystem_GetSpeechContextMask. -------------------------------------------------

    wrapped!(
        new_get_context_mask,
        a_ssx_audio_system_get_speech_context_mask
    );

    // Branches: tracks 0..16 through the 17 jump-table entries, tracks 17..21 with every
    // listed sub (0xe..0x11 and other), out-of-range tracks including -1/sign-extended and
    // noncanonical 64-bit values, and the sub == -1 early return.
    #[test]
    fn ssx_audio_system_get_speech_context_mask_boundary() {
        const SEEDS: u32 = 240;
        const SUBS: [u64; 8] = [u64::MAX, 0xe, 0xf, 0x10, 0x11, 0, 0x12, (1u64 << 32) | 0xe];
        fakes::boundary_mapped(
            new_get_context_mask,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_1bd8, 0);
                put_words(c, 0x0048_2f90, &SPEECH_TABLE);
                c.pc = 0x002a_1bd8;
                let k = seed as usize;
                let track: u64 = if k < 25 * 8 {
                    (k / 8) as u64
                } else {
                    match (k - 200) % 4 {
                        0 => 25 + ((k % 7) as u64),
                        1 => 0x8000_0000,
                        2 => (1u64 << 32) | ((k % 8) as u64),
                        _ => u64::MAX,
                    }
                };
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = track;
                c.g[A2][0] = SUBS[k % SUBS.len()];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_TrackToCategory. ------------------------------------------------------

    wrapped!(new_track_to_category, a_ssx_audio_system_track_to_category);

    // Branches: tracks 0..21 (all three categories and all table entries), tracks 22+, -1 and
    // noncanonical 64-bit values returning 0.
    #[test]
    fn ssx_audio_system_track_to_category_boundary() {
        const SEEDS: u32 = 160;
        fakes::boundary_mapped(
            new_track_to_category,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_1e20, 0);
                put_words(c, 0x0048_3010, &TRACK_TABLE);
                c.pc = 0x002a_1e20;
                let k = seed as usize;
                let track: u64 = if k < 22 {
                    k as u64
                } else {
                    match (k - 22) % 5 {
                        0 => 22 + ((k / 5) % 9) as u64,
                        1 => u64::MAX,
                        2 => 0x8000_0000u64 | r.next_u32() as u64,
                        3 => (1u64 << 32) | (k % 22) as u64,
                        _ => r.next_u32() as u64,
                    }
                };
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = track;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SSXAudioSystem_PASayRaceIntro. -------------------------------------------------------

    // Branches: speech off; event mode 4; muted mode byte; world mode >= 2; tracked sound
    // playing; context refused; full path; negative world mode word.
    #[test]
    fn ssx_audio_system_pa_say_race_intro_boundary() {
        const SEEDS: u32 = 160;
        fakes::boundary(a_ssx_audio_system_pa_say_race_intro, SEEDS, &|c, seed| {
            c.pc = 0x002a_31c0;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_31c0, 0);
            arm(c);
            clear_cfg(c);
            let path = seed % 8;
            put32(c, GAME_GP.wrapping_sub(GP_WORLD_OFF), WORLD);
            put32(c, WORLD.wrapping_add(WORLD_MODE_PTR), MODE_OBJ);
            let mode_word = if path == 3 {
                2 + (r.next_u32() % 6)
            } else if path == 7 {
                0xffff_ffff
            } else {
                r.next_u32() % 2
            };
            put32(c, MODE_OBJ, mode_word);
            c.bus.write8(
                GAME_MODE_BYTE,
                if path == 2 {
                    1 + (r.next_u32() % 4) as u8
                } else {
                    0
                },
            );
            put32(c, CFG + CFG_PA_ON, if path == 0 { 0 } else { 1 });
            put32(c, CFG + CFG_EVENT4, if path == 1 { 1 } else { 0 });
            put32(c, CFG + CFG_BE, DATA + 0x1e000);
            put32(c, CFG + CFG_IFACE, DATA + 0x1e100);
            put32(
                c,
                CFG + CFG_TRACKED,
                if path == 4 { 1 + (r.next_u32() % 3) } else { 0 },
            );
            put32(c, CFG + CFG_SET_OK, if path == 5 { 0 } else { 1 });
            put32(c, CFG + CFG_LANG, 1 + (r.next_u32() & 0xff));
            put32(c, CFG + CFG_ID, 0x2000 + (r.next_u32() & 0xfff));
            put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), fakes::FAKE);
            c.g[A0][0] = sx(SYS);
        });
    }

    // --- SSXAudioSystem_PASay20BB. ------------------------------------------------------------

    // Branches: speech off; context refused; full path over the BE track info with track words
    // (0, 5, negative, -1, 1, 21), context mask and id values.
    #[test]
    fn ssx_audio_system_pa_say_20bb_boundary() {
        const SEEDS: u32 = 120;
        fakes::boundary(a_ssx_audio_system_pa_say_20bb, SEEDS, &|c, seed| {
            c.pc = 0x002a_39e0;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_39e0, 0);
            arm(c);
            clear_cfg(c);
            let path = seed % 4;
            put32(c, CFG + CFG_PA_ON, if path == 0 { 0 } else { 1 });
            put32(c, CFG + CFG_SET_OK, if path == 1 { 0 } else { 1 });
            put32(c, CFG + CFG_LANG, 1u32 << ((seed / 4) % 5));
            put32(c, CFG + CFG_LIB, 0x0053_0000 | (seed << 4));
            put32(c, CFG + CFG_IFACE, 0x0053_0000 ^ (seed << 8));
            put32(c, CFG + CFG_TRACKINFO, TRACK_OBJ);
            let track = [0u32, 5, 0x8000_0000, 0xffff_ffff, 1, 21][((seed / 4) % 6) as usize];
            put32(c, TRACK_OBJ, track);
            put32(
                c,
                CFG + CFG_MASK,
                [0u32, 0x200, 0x4000, 0x2_0000, 0xffff_ffff][((seed / 3) % 5) as usize],
            );
            put32(c, CFG + CFG_ID, 0x2000 + (r.next_u32() & 0x3ff));
            put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), fakes::FAKE);
            c.g[A0][0] = sx(SYS);
        });
    }

    // --- SSXAudioSystem_ArcadeSay2145. --------------------------------------------------------

    // Branches: arcade speech off; null `who`; nonnegative float edge values (0, -0, denormals,
    // 1.0, max exponent) exiting through the total-order compare; negative floats through replay
    // playing, context refused, and the full hook path; zero and nonzero `arg`.
    #[test]
    fn ssx_audio_system_arcade_say_2145_boundary() {
        const SEEDS: u32 = 192;
        const POS: [u32; 6] = [0, 0x8000_0000, 1, 0x3f80_0000, 0x7f80_0001, 0x0080_0000];
        const NEG: [u32; 6] = [
            0xbf80_0000,
            0xbf00_0000,
            0xc2c8_0000,
            0xff7f_ffff,
            0x8080_0000,
            0xbc00_0000,
        ];
        fakes::boundary(a_ssx_audio_system_arcade_say_2145, SEEDS, &|c, seed| {
            c.pc = 0x002a_3eb8;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_3eb8, 0);
            arm(c);
            clear_cfg(c);
            let group = seed % 6;
            let idx = (seed / 6) as usize;
            let (who, bits) = match group {
                0 => (WHO, 0x3f80_0000),
                1 => (0u32, 0xbf80_0000),
                2 => (WHO, POS[idx % POS.len()]),
                _ => (WHO, NEG[idx % NEG.len()]),
            };
            put32(c, WHO.wrapping_add(WHO_FLOAT), bits);
            put32(c, CFG + CFG_ARCADE_ON, if group == 0 { 0 } else { 1 });
            put32(
                c,
                CFG + CFG_REPLAY,
                if group == 3 {
                    1 + (r.next_u32() % 3)
                } else {
                    0
                },
            );
            put32(c, CFG + CFG_SET_OK, if group == 4 { 0 } else { 1 });
            put32(c, CFG + CFG_ID, 0x2100 + (r.next_u32() & 0xfff));
            put32(c, GAME_GP.wrapping_add(GP_SPEECH_POST), fakes::FAKE);
            let arg = if group == 5 && idx % 4 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            c.g[A0][0] = sx(SYS);
            c.g[A1][0] = if who == 0 { 0 } else { sx(WHO) };
            c.g[A2][0] = sx(arg);
        });
    }

    // --- SSXAudioSystem_ScheduleIntroMusic. ---------------------------------------------------

    // Branches: music request already pending; muted mode byte; track group 5 (SetMusicState +
    // fixed timer); non-group-5 (selected song sed value + timer) with full 64-bit timer key and
    // sed values including noncanonical high words.
    #[test]
    fn ssx_audio_system_schedule_intro_music_boundary() {
        const SEEDS: u32 = 120;
        fakes::boundary(
            a_ssx_audio_system_schedule_intro_music,
            SEEDS,
            &|c, seed| {
                c.pc = 0x002a_4a78;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_4a78, 0);
                arm(c);
                clear_cfg(c);
                put32(c, CFG + CFG_BE, DATA + 0x1e000);
                put32(c, CFG + CFG_IFACE, DATA + 0x1e100);
                put32(
                    c,
                    CFG + CFG_MUSIC_CHANGED,
                    if seed % 2 == 0 { 1 } else { 0 },
                );
                let path = seed % 4;
                put32(
                    c,
                    SYS.wrapping_add(SYS_MUSIC_REQUEST),
                    if path == 0 {
                        1 + (r.next_u32() & 0x7fff)
                    } else {
                        0
                    },
                );
                c.bus.write8(
                    GAME_MODE_BYTE,
                    if path == 1 {
                        1 + (r.next_u32() % 3) as u8
                    } else {
                        0
                    },
                );
                put32(
                    c,
                    CFG + CFG_GROUP5,
                    if path == 2 { 1 + (r.next_u32() & 1) } else { 0 },
                );
                put32(c, SYS.wrapping_add(SYS_SOUND_ROOT), HOLDER);
                put32(c, HOLDER, MUSIC_BASE);
                let key = ((0x1234_0000u64 + seed as u64) << 32) | (0x89ab_cdefu64 ^ seed as u64);
                c.bus.write64(TIMER_KEY_ADDR, key);
                put32(
                    c,
                    CFG + CFG_SED_LO,
                    if path == 3 && seed % 8 == 3 {
                        0x8000_0000
                    } else {
                        r.next_u32()
                    },
                );
                put32(
                    c,
                    CFG + CFG_SED_HI,
                    if seed % 5 == 0 { 0xdead_beef } else { 0 },
                );
                // Every other pair of paths: the virtual-base words typed, their blocks wrong.
                if (seed / 4) % 2 == 1 {
                    for at in [SYS + SYS_SOUND_ROOT, HOLDER] {
                        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                    }
                }
                c.g[A0][0] = sx(SYS);
            },
        );
    }

    // --- CrowdAudio_AddSampleFile. ------------------------------------------------------------

    wrapped!(new_add_sample_file, a_crowd_audio_add_sample_file);

    // Branches: signed count below 5 (including -1/-2 and 32-bit negative values whose shifted
    // slot wraps) vs full list; load result zero/nonzero and with high words; the -1 count alias
    // where the stored result overwrites the count and the reload reads a shifted slot.
    #[test]
    fn crowd_audio_add_sample_file_boundary() {
        const SEEDS: u32 = 96;
        fakes::boundary(new_add_sample_file, SEEDS, &|c, seed| {
            c.pc = 0x002a_4c28;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_4c28, 0);
            arm(c);
            clear_cfg(c);
            fill(c, &mut r, SAMPLE_LIST.wrapping_sub(0x40), 0x240 / 4);
            let counts = [
                0u32,
                1,
                2,
                3,
                4,
                5,
                6,
                0xffff_ffff,
                0x8000_0000,
                0x4000_0000,
                0x7fff_ffff,
                0xffff_fffe,
            ];
            let count = counts[(seed as usize) % counts.len()];
            put32(c, SAMPLE_LIST, count);
            let results = [
                (0u32, 0u32),
                (1, 0),
                (2, 0),
                (0, 0xdead_beef),
                (0xffff_ffff, 0),
                (0x8000_0000, 1),
                (3, 0),
                (0, 0x1234_5678),
            ];
            let (lo, hi) = results[((seed / 12) as usize) % results.len()];
            put32(c, CFG + CFG_EA_LO, lo);
            put32(c, CFG + CFG_EA_HI, hi);
            let name = DATA + 0x1d300 + ((seed * 0x10) & 0xf0);
            let flags = if seed % 5 == 0 { 0 } else { r.next_u32() };
            c.g[A0][0] = sx(SAMPLE_LIST);
            c.g[A1][0] = sx(name);
            c.g[A2][0] = sx(flags);
        });
    }

    // --- CrowdAudio_InitInstance. -------------------------------------------------------------

    wrapped!(new_init_instance, a_crowd_audio_init_instance);

    // Branches: all constant clear loops (the three 12-byte entry passes, the 15 twelve-byte
    // entries, the three 0x30-byte slots) and the returned `self`; no data-dependent calls.
    #[test]
    fn crowd_audio_init_instance_boundary() {
        const SEEDS: u32 = 16;
        fakes::boundary_mapped(
            new_init_instance,
            SEEDS,
            &|c, seed| {
                c.pc = 0x002a_4d68;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_4d68, 0);
                fill(c, &mut r, INIT_OBJ, 0x200 / 4);
                c.g[A0][0] = sx(INIT_OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdAudio_ctor. ---------------------------------------------------------------------

    wrapped!(new_ctor, a_crowd_audio_ctor);

    // Branches: in-charge (`inchrg` zero and nonzero, including high-32-only values) vs plain;
    // full-width banks/heap forwarding; SoundManagerRef/SndBankMan/MIDIBanks mutations of
    // `this->0` between calls to check reloads; the stack vtable-copy branch (`inchrg == 0`)
    // and rodata-pointer branch (`inchrg != 0`); the three-pass sample-list init loop.
    #[test]
    fn crowd_audio_ctor_boundary() {
        const SEEDS: u32 = 48;
        fakes::boundary(new_ctor, SEEDS, &|c, seed| {
            c.pc = 0x002a_69a0;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_69a0, 0);
            arm(c);
            clear_cfg(c);
            write_vtables(c);
            fill(c, &mut r, CTOR_OBJ, 0xc40 / 4);
            fill(c, &mut r, CTOR_BANK, 0xc40 / 4);
            fill(c, &mut r, CTOR_SUB, 0x40 / 4);
            put32(c, CTOR_BANK.wrapping_add(0x1d8), CTOR_SUB);
            put32(c, CTOR_OBJ, CTOR_BANK);
            let variant = seed / 2;
            let inchrg: u64 = if seed % 2 == 0 {
                0
            } else {
                [1u64, 0x8000_0000, 1u64 << 32, u64::MAX, 0x1234_0000_0001][(variant % 5) as usize]
            };
            let banks: u64 = [
                0u64,
                0x0000_0000_0000_0001,
                0xffff_ffff_ffff_ffff,
                0x1234_5678_9abc_def0,
                0x0000_0001_0000_0002,
            ][(variant % 5) as usize];
            let heap: u64 = [
                0u64,
                0x1111_2222_3333_4444,
                0x0000_0000_8000_0000,
                0x0000_0000_ffff_fffe,
                u64::MAX,
            ][((variant / 5) % 5) as usize];
            put32(
                c,
                CFG + CFG_CTOR_MUTATE,
                if variant % 4 == 1 { 1 } else { 0 },
            );
            put32(c, CFG + CFG_CTOR_THIS, CTOR_OBJ);
            put32(c, CFG + CFG_CTOR_NEW, CTOR_BANK);
            put32(
                c,
                CFG + CFG_MIDI_MUTATE,
                if variant % 4 == 2 { 1 } else { 0 },
            );
            put32(c, CFG + CFG_MIDI_NEW, CTOR_BANK);
            // Seeds 3..5 of every six (both in-charge forms, both mutations): the virtual-base
            // words typed, their blocks wrong (the fakes' mutations store through them).
            if (seed / 3) % 2 == 1 {
                for at in [CTOR_OBJ, CTOR_BANK + 0x1d8, CTOR_OBJ + 0x2f8] {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                }
            }
            c.g[A0][0] = sx(CTOR_OBJ);
            c.g[A1][0] = inchrg;
            c.g[A2][0] = banks;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[T0][0] = heap;
        });
    }

    // --- SSXAudioSystem_LoadGruntBank. --------------------------------------------------------

    // Branches: every voice 0..9 (the ten jump-table entries), 10, 11, and the noncanonical
    // 64-bit results (-1, 1 << 32 | 3, 0x8000_0000) taking the default `GRNT_none.bnk`; both
    // `LoadBank` calls (slots 0xe and 0xf) with the holder pointers read after the text is built.
    // The old body's two `sprintf` calls are dropped from the comparison (the typed side builds
    // the paths itself); the fake `LoadBank` journals every argument lane and the path text it
    // reads from the lent buffer, so the owned paths are compared with the old frame buffer's.
    #[test]
    fn ssx_audio_system_load_grunt_bank_boundary() {
        const SEEDS: u32 = 120;
        fakes::boundary_mapped(
            a_ssx_audio_system_load_grunt_bank,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_f3f8, 0);
                c.pc = 0x0029_f3f8;
                arm(c);
                clear_cfg(c);
                write_grunt_rodata(c);
                fill(c, &mut r, SYS, 0x130 / 4);
                fill(c, &mut r, GRUNT_LIB, 0x40 / 4);
                put32(c, SYS + SYS_SOUND_ROOT, HOLDER);
                put32(c, HOLDER, BANK_MAN);
                put32(c, CFG + CFG_GRUNT_LIB, GRUNT_LIB);
                let voice: u64 = match seed % 16 {
                    v @ 0..=9 => v as u64,
                    10 => 10,
                    11 => 11,
                    12 => u64::MAX,
                    13 => (1u64 << 32) | 3,
                    14 => 0x8000_0000,
                    _ => r.next_u32() as u64,
                };
                put32(c, CFG + CFG_GRUNT_VOICE_LO, voice as u32);
                put32(c, CFG + CFG_GRUNT_VOICE_HI, (voice >> 32) as u32);
                // Odd seeds: the virtual-base words typed, their blocks wrong.
                if seed % 2 == 1 {
                    for at in [SYS + SYS_SOUND_ROOT, HOLDER] {
                        crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
                    }
                }
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = r.next_u32() as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            drop_sprintf,
            &[],
        );
    }
}
