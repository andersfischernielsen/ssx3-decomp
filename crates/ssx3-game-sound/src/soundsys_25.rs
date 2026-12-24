//! `soundsys_25` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-25`): the
//! `SSXAudioSystem` grunt-bank loader, speech context mask, track category, PA race-intro /
//! 20BB lines, arcade 2145 line, intro-music scheduler, and the `CrowdAudio` sample-list add,
//! instance init, constructor and load.
//!
//! The audio system, crowd objects, crowd sample lists, speech system and speech post hook stay
//! in guest RAM at their addresses and layout because other areas are still register-level;
//! fields are accessed through named offsets. Calls to every other function stay `gcall`/
//! `call_ptr` by address so the call logs match the old bodies' (same-file typed functions
//! included).
//!
//! `SSXAudioSystem_LoadGruntBank` (0x0029f3f8) is native: the two bank paths (`"%s%s"` over
//! `data/audio/` and a `GRNT_*.bnk` name picked by the grunt voice) are Rust byte strings; each
//! `SndBankMan_LoadBank` (0x28bc58) call is lent its own `with_stack` buffer that typed code
//! filled (the accepted bridge), so no legacy `sprintf` writes guest-stack scratch.
//!
//! `CrowdAudio_Load` (0x002a6d78) is native: the `.inf` file is an owned [`IniParser`] value
//! (`IniParser::open`/`close`, `find_section` and `crowd_audio_parse_config_value` of
//! `soundsys_27`), a Rust local instead of a guest object on the stack. The sample-list add has
//! an owned-path core, [`crowd_audio_add_sample_file_value`], that lends its one
//! `EAFile_LoadFile` call the path (the accepted bridge).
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

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use crate::soundsys_27::crowd_audio_parse_config_value;
use crate::soundsys_7::IniParser;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::Ai;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const SSX_IS_PA_SPEECH_ON: u32 = 0x0029_f128;
const SSX_IS_ARCADE_SPEECH_ON: u32 = 0x0029_f160;
const SSX_GET_LANGUAGE_MASK: u32 = 0x0029_f198;
const SSX_GET_BE_LIBRARY: u32 = 0x0028_b1e8;
const SSX_IS_EVENT_MODE4: u32 = 0x002a_4040;
const SSX_IS_TRACK_GROUP5: u32 = 0x002a_3f90;
const SSX_IS_TRACKED_SOUND_PLAYING: u32 = 0x0029_5028;
const SSX_SET_MUSIC_STATE: u32 = 0x0028_def0;
const SSX_IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const GET_TRACK_INFO: u32 = 0x0014_4bc0;
const SPEECH_SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const SPCH_MAKE_ID: u32 = 0x003d_8008;
const GET_SPEECH_CONTEXT_MASK: u32 = 0x002a_1bd8;
const GET_SELECTED_SONG_SED_VALUE: u32 = 0x002b_4908;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const EA_FILE_LOAD_FILE: u32 = 0x003e_1908;
const SOUND_MANAGER_REF_CTOR: u32 = 0x002a_de88;
const SND_BANK_MAN_CTOR: u32 = 0x0028_b9b8;
const MIDI_BANKS_CTOR: u32 = 0x002a_8140;
const CROWD_INIT_SAMPLE_LIST: u32 = 0x002a_4ba8;
const CROWD_INIT_INSTANCE: u32 = 0x002a_4d68;
const CROWD_LOAD_INIT_LIST: u32 = 0x002a_4cf8;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest state and offsets. ----------------------------------------------------------------

/// `SSXAudioSystem`: the speech system (`+0x5560`), the music request word (`+0x578c`) and the
/// sound-root holder (`+0x118`).
const SYS_SPEECH: u32 = 0x5560;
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

/// `Rider`/`who` float word (`+0x470`) tested against zero by `ArcadeSay2145`.
const WHO_FLOAT: u32 = 0x470;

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

/// `CrowdAudio_Load`: the voice count (`+0x14`), the voice array (`+0x18`), the per-source
/// entries (stride `0x54`: sample lists at `+0x1c`, `+0x34`, `+0x4c`, floats at `+0x64`,
/// `+0x68`, `+0x6c`), the voice size, the cheer-bank word of a voice (`+0xd8`), the heap name
/// the voices are allocated under (`.rodata` 0x483108) and the ini section every file starts
/// with (`GLOBAL`, 0x4a3570).
const CROWD_VOICE_COUNT: u32 = 0x14;
const CROWD_VOICES: u32 = 0x18;
const CROWD_LISTS: [u32; 3] = [0x4c, 0x34, 0x1c];
const CROWD_FLOATS: [u32; 3] = [0x64, 0x68, 0x6c];
const CROWD_VOICE_SIZE: u32 = 0x190;
const CROWD_VOICE_BANK: u32 = 0xd8;
const CROWD_VOICE_HEAP: u32 = 0x0048_3108;
const GLOBAL_SECTION: u32 = 0x004a_3570;
/// The `.inf` file's load flags.
const CROWD_FILE_FLAGS: u64 = 0x100;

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
    for (i, v) in args.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a scratch frame of `size` bytes below `sp`; restore `sp` only on success.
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

// --- SSXAudioSystem_LoadGruntBank. -------------------------------------------------------------

const GET_RACE_MAN: u32 = 0x0028_b1d8;
const GET_GRUNT_VOICE: u32 = 0x0029_f378;
const SND_BANK_LOAD_BANK: u32 = 0x0028_bc58;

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
    let size = (path.len() as u32).wrapping_add(0x11).max(0x40);
    with_stack(c, size, |c, buf| {
        for (i, b) in path.iter().enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        c.sb(buf.wrapping_add(path.len() as u32), 0);
        let holder = rd32(c, sys.wrapping_add(SYS_SOUND_ROOT));
        let bank_man = rd32(c, holder);
        let _ = gcall(c, SND_BANK_LOAD_BANK, [bank_man, slot, buf, 0])?;
        Ok(())
    })
}

/// `void SSXAudioSystem_LoadGruntBank(SSXAudioSystem* sys)` (0x29f3f8): load the voice's grunt
/// bank (`GetGruntVoice(sys, *(lib + 0x28))` picks the file) into bank slot 0xe, then the AI
/// grunt bank into slot 0xf. `GetSndLibrary` (0x28b1d8) is called with the caller's `a0` still
/// in place, as the old body leaves it.
pub fn ssx_audio_system_load_grunt_bank(c: &mut Cpu, sys: u32) -> R<()> {
    let race = gcall(c, GET_RACE_MAN, [sys])? as u32;
    let arg1 = c.read_object::<Ai, _>(race, |a| a.riders[0]);
    let _ = gcall(c, GET_GRUNT_VOICE, [sys, arg1])?;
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
    if gcall(c, SSX_IS_PA_SPEECH_ON, [this])? == 0 {
        return Ok(());
    }
    if gcall(c, SSX_IS_EVENT_MODE4, [this])? != 0 {
        return Ok(());
    }
    let be = gcall(c, BE_GET_BE, [this])?;
    let _ = gcall(c, BE_GET_INTERFACE, [be, 0])?;
    if c.lb(GAME_MODE_BYTE) != 0 {
        return Ok(());
    }
    let gpv = gp(c);
    let world = rd32(c, gpv.wrapping_sub(GP_WORLD_OFF));
    let mode_ptr = rd32(c, world.wrapping_add(WORLD_MODE_PTR));
    let mode = c.lw(mode_ptr) as i64;
    if mode >= 2 {
        return Ok(());
    }
    if gcall(c, SSX_IS_TRACKED_SOUND_PLAYING, [this, 0, 0])? != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    if gcall(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        [speech, 0, 0x20c0, 0, 0xb, 0, 0],
    )? == 0
    {
        return Ok(());
    }
    let language = gcall(c, SSX_GET_LANGUAGE_MASK, [this])?;
    let id = gcall(c, SPCH_MAKE_ID, [1, 0, 0x20c0])?;
    let hook = rd32(c, gpv.wrapping_add(GP_SPEECH_POST));
    gcall(c, hook, [id, 2, language, 1])?;
    Ok(())
}

/// `void SSXAudioSystem_PASay20BB(SSXAudioSystem* this)` (0x2a39e0): when PA speech is on, set
/// speech event context 0x20bb on `this + 0x5560`, pass the track word from the BE track info
/// to `GetSpeechContextMask(this, track, -1)` and post the line with the language and context
/// masks (`argc = 2`).
pub fn ssx_audio_system_pa_say_20bb(c: &mut Cpu, this: u32) -> R<()> {
    if gcall(c, SSX_IS_PA_SPEECH_ON, [this])? == 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    if gcall(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        [speech, 0, 0x20bb, 0, 0xb, 0, 0],
    )? == 0
    {
        return Ok(());
    }
    let language = gcall(c, SSX_GET_LANGUAGE_MASK, [this])?;
    let be = gcall(c, SSX_GET_BE_LIBRARY, [this])?;
    let iface = gcall(c, BE_GET_INTERFACE, [be, 0])?;
    let info = gcall(c, GET_TRACK_INFO, [iface])?;
    let track = rd32(c, info);
    let mask = gcall(c, GET_SPEECH_CONTEXT_MASK, [this, track, 0xffff_ffff])?;
    let id = gcall(c, SPCH_MAKE_ID, [1, 0, 0x20bb])?;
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
    if gcall(c, SSX_IS_ARCADE_SPEECH_ON, [this])? == 0 {
        return Ok(());
    }
    if who == 0 {
        return Ok(());
    }
    let value = FpuF32(c.bus.read32((who as u32).wrapping_add(WHO_FLOAT)));
    if FpuF32::ZERO.le(value) {
        return Ok(());
    }
    if gcall(c, SSX_IS_REPLAY_PLAYING, [this])? != 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let speech = this.wrapping_add(SYS_SPEECH);
    if gcall(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        [speech, 0, 0x2145, 0, 0xc, 0, 0],
    )? != 0
    {
        let id = gcall(c, SPCH_MAKE_ID, [1, 0, 0x2145])?;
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
    let be = gcall(c, BE_GET_BE, [this])?;
    let _ = gcall(c, BE_GET_INTERFACE, [be, 0])?;
    if rd32(c, this.wrapping_add(SYS_MUSIC_REQUEST)) != 0 {
        return Ok(());
    }
    if c.lb(GAME_MODE_BYTE) != 0 {
        return Ok(());
    }
    if gcall(c, SSX_IS_TRACK_GROUP5, [this])? != 0 {
        let _ = gcall(c, SSX_SET_MUSIC_STATE, [this, 0xd])?;
        let timer = c.bus.read64(TIMER_KEY_ADDR);
        let holder = rd32(c, this.wrapping_add(SYS_SOUND_ROOT));
        let monitor = rd32(c, holder).wrapping_add(0x1d8);
        call_full8(
            c,
            BANK_MONITOR_ADD_TIMER,
            [sx(monitor), 2, timer, 0, 2, 0, 0, 0],
        )?;
        return Ok(());
    }
    let holder = this.wrapping_add(SYS_SOUND_ROOT);
    let root = rd32(c, holder);
    let monitor = rd32(c, root).wrapping_add(0x1d8);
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
    if c.lw(list) as i64 >= SAMPLE_LIST_MAX {
        return Ok(0);
    }
    let file = gcall(c, EA_FILE_LOAD_FILE, [name, flags])?;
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
        Ok(1)
    } else {
        Ok(0)
    }
}

/// [`crowd_audio_add_sample_file`] with an owned name: the text is lent to the one
/// `EAFile_LoadFile` call in a `with_stack` buffer typed code filled (the accepted bridge).
pub fn crowd_audio_add_sample_file_value(
    c: &mut Cpu,
    list: u32,
    name: &[u8],
    flags: u32,
) -> R<u32> {
    let size = (name.len() as u32 + 1 + 0xf) & !0xf;
    with_stack(c, size, |c, buffer| {
        for (i, b) in name.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), u64::from(*b));
        }
        c.sb(buffer.wrapping_add(name.len() as u32), 0);
        crowd_audio_add_sample_file(c, list, buffer, flags)
    })
}

/// The NUL-terminated guest string at `at` (bounded; ini section names are short).
fn guest_cstr(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..0x1000u32 {
        let b = c.lbu(at.wrapping_add(i)) as u8;
        if b == 0 {
            break;
        }
        out.push(b);
    }
    out
}

/// `void CrowdAudio_Load(CrowdSys* self, char* name, char* key, int n, int a4)` (0x2a6d78):
/// allocate `n` crowd voices (0x190 bytes each, a count word before the array), initialise them
/// and the three per-source entries, set every voice's cheer bank word to `a4`, then read the
/// `.inf` file `name`: the `GLOBAL` section and the section `key` (each through
/// `CrowdAudio_ParseConfig` when found; the file is searched from its start each time).
/// A zero-size file (a null parser the old body read through) and a negative count are not
/// reproduced.
pub fn crowd_audio_load(
    c: &mut Cpu,
    this: u32,
    name: u32,
    key: u32,
    count64: u64,
    bank: u32,
) -> R<()> {
    let count = count64 as u32;
    wr32(c, this.wrapping_add(CROWD_VOICE_COUNT), count);
    let size = count.wrapping_mul(CROWD_VOICE_SIZE).wrapping_add(0x10);
    let block = gcall(c, OPERATOR_NEW_NAMED, [size, CROWD_VOICE_HEAP, 0, 0])?;
    let voices = block.wrapping_add(0x10);
    wr32(c, block, count);
    if count64 != 0 {
        for i in 0..count {
            let voice = voices.wrapping_add(i.wrapping_mul(CROWD_VOICE_SIZE));
            gcall(c, CROWD_INIT_INSTANCE, [voice])?;
        }
    }
    wr32(c, this.wrapping_add(CROWD_VOICES), voices);
    for entry in 0..3u32 {
        let at = this.wrapping_add(entry * CROWD_ENTRY_STRIDE);
        for float in CROWD_FLOATS {
            wr32(c, at.wrapping_add(float), 0);
        }
        for list in CROWD_LISTS {
            gcall(c, CROWD_LOAD_INIT_LIST, [at.wrapping_add(list)])?;
        }
    }
    if (count64 as i64) > 0 {
        for i in 0..count {
            let table = rd32(c, this.wrapping_add(CROWD_VOICES));
            let voice = table.wrapping_add(i.wrapping_mul(CROWD_VOICE_SIZE));
            wr32(c, voice.wrapping_add(CROWD_VOICE_BANK), bank);
        }
    }
    let mut parser = IniParser::open(c, name, CROWD_FILE_FLAGS)?;
    parser.ptr = parser.base;
    let global = guest_cstr(c, GLOBAL_SECTION);
    if parser.find_section(c, &global) {
        crowd_audio_parse_config_value(c, this, &mut parser)?;
    }
    parser.ptr = parser.base;
    let section = guest_cstr(c, key);
    if parser.find_section(c, &section) {
        crowd_audio_parse_config_value(c, this, &mut parser)?;
    }
    parser.close(c)
}

/// `CrowdAudio* CrowdAudio_InitInstance(CrowdAudio* self)` (0x2a4d68): clear the instance
/// fields, the 12-byte entries from +0x20 to +0xdc, and the three 0x30-byte slots; returns
/// `self`.
pub fn crowd_audio_init_instance(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(0x10), 0);
    wr32(c, this.wrapping_add(0xd8), 0xffff_ffff);
    wr32(c, this, 0xffff_ffff);
    wr32(c, this.wrapping_add(0x14), 0);
    wr32(c, this.wrapping_add(0x18), 0);
    wr32(c, this.wrapping_add(0x1c), 0);
    wr32(c, this.wrapping_add(0xd4), 0);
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
    wr32(c, this.wrapping_add(0x184), 3);
    wr32(c, this.wrapping_add(0x174), 0xffff_ffff);
    wr32(c, this.wrapping_add(0x170), 0);
    wr32(c, this.wrapping_add(0x178), 0);
    wr32(c, this.wrapping_add(0x17c), 0);
    wr32(c, this.wrapping_add(0x180), 0);
    wr32(c, this.wrapping_add(0x188), 0);
    wr32(c, this.wrapping_add(0x18c), 0);
    let mut p1 = this.wrapping_add(0x20);
    let mut p2 = this.wrapping_add(0x24);
    let mut p3 = this.wrapping_add(0x28);
    let end = this.wrapping_add(0xdc);
    loop {
        wr32(c, p1, 0);
        wr32(c, p2, 0);
        wr32(c, p3, 0);
        p1 = p1.wrapping_add(0xc);
        p2 = p2.wrapping_add(0xc);
        p3 = p3.wrapping_add(0xc);
        let more = (sx(p3) as i64) < (sx(end) as i64);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002a_4de0);
        }
    }
    let mut p = this;
    let mut index: u32 = 0;
    loop {
        wr32(c, p.wrapping_add(0x100), index);
        wr32(c, p.wrapping_add(0xe0), 0xffff_ffff);
        index = index.wrapping_add(1);
        wr32(c, p.wrapping_add(0xe4), 0xffff_ffff);
        wr32(c, p.wrapping_add(0xe8), 0);
        let more = (sx(index) as i64) < 3;
        p = p.wrapping_add(0x30);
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
        wr32(c, this, owner as u32);
        wr32(c, this.wrapping_add(0x2f8), sub_this as u32);
        call_full8(
            c,
            SOUND_MANAGER_REF_CTOR,
            [sub_this, heap, banks, count, 0, 0, 0, 0],
        )?;
        let a0 = c.lw(this);
        call_full8(c, SND_BANK_MAN_CTOR, [a0, 0, banks, heap, 0, 0, 0, 0])?;
    }
    call_full8(c, MIDI_BANKS_CTOR, [sx(this), 0, banks, heap, 0, 0, 0, 0])?;
    let v1 = rd32(c, this);
    let v0 = rd32(c, v1.wrapping_add(0x1d8));
    wr32(c, v0.wrapping_add(0x4), VT_BANK_SUB);
    let v1 = rd32(c, this);
    wr32(c, v1.wrapping_add(0xab0), VT_BANK_AB0);
    let v0 = rd32(c, this);
    wr32(c, v0.wrapping_add(0x1d4), VT_BANK_SUB2);
    if inchrg == 0 {
        with_stack(c, 0xb0, |c, sp| {
            let q0 = c.ld(VT_BANK_SUB);
            let q1 = c.ld(VT_BANK_SUB + 8);
            let q2 = c.ld(VT_BANK_SUB + 0x10);
            let q3 = c.ld(VT_BANK_SUB + 0x18);
            c.sd(sp, q0);
            c.sd(sp.wrapping_add(8), q1);
            c.sd(sp.wrapping_add(0x10), q2);
            c.sd(sp.wrapping_add(0x18), q3);
            let v0 = rd32(c, this);
            let lhu_base = c.lhu(VT_BANK_SUB + 8) as u32;
            let v1 = rd32(c, v0.wrapping_add(0x1d8));
            let t3 = c.ld(VT_BANK_SUB2);
            wr32(c, v1.wrapping_add(4), sp);
            let v1_q = c.ld(VT_BANK_SUB2 + 0x28);
            let t1 = rd32(c, this);
            let a3_q = c.ld(VT_BANK_SUB2 + 0x8);
            let v0 = rd32(c, t1.wrapping_add(0x1d8));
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
            let v0 = rd32(c, this);
            let v0 = v0.wrapping_sub(0x120);
            let v0 = this.wrapping_sub(v0);
            let v1 = v1_lhu.wrapping_add(v0);
            c.sh(sp.wrapping_add(0x28), v1 as u64);
            Ok(())
        })?;
    }
    wr32(c, this.wrapping_add(0x14), 0);
    wr32(c, this.wrapping_add(0x18), 0);
    wr32(c, this.wrapping_add(0xc), VT_CROWD);
    let mut list = this.wrapping_add(CROWD_ENTRY_BASE);
    let mut count: i64 = 2;
    loop {
        count -= 1;
        let _ = gcall(c, CROWD_INIT_SAMPLE_LIST, [list])?;
        let _ = gcall(c, CROWD_INIT_SAMPLE_LIST, [list.wrapping_add(0x18)])?;
        let _ = gcall(c, CROWD_INIT_SAMPLE_LIST, [list.wrapping_add(0x30)])?;
        let more = count != -1;
        list = list.wrapping_add(CROWD_ENTRY_STRIDE);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002a_6b08);
            }
        } else {
            break;
        }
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
    let v = ssx_audio_system_get_speech_context_mask(arg64(c, 1), arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_track_to_category(c: &mut Cpu) {
    let v = ssx_audio_system_track_to_category(arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_ssx_audio_system_pa_say_race_intro(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_pa_say_race_intro(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_pa_say_20bb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_pa_say_20bb(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_arcade_say_2145(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_arcade_say_2145(c, arg(c, 0), arg64(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_schedule_intro_music(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_schedule_intro_music(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_crowd_audio_add_sample_file(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_add_sample_file(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_crowd_audio_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_load(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3), arg(c, 4));
    done_void(c, ra, r);
}

fn a_crowd_audio_init_instance(c: &mut Cpu) {
    let v = crowd_audio_init_instance(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_crowd_audio_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_ctor(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u32(c, ra, r);
}

fn a_ssx_audio_system_load_grunt_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_load_grunt_bank(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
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
    (0x002a_6d78, a_crowd_audio_load, "CrowdAudio_Load"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, put_words, DATA, GAME_GP};
    use crate::ssx3_ee;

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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );)*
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
                c.bus.write32(this, new);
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
                c.bus.write32(this, new);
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

    wrapped!(old_get_context_mask, ssx3_ee::s08::f_002a1bd8__generated);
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
            old_get_context_mask,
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

    wrapped!(old_track_to_category, ssx3_ee::s08::f_002a1e20__generated);
    wrapped!(new_track_to_category, a_ssx_audio_system_track_to_category);

    // Branches: tracks 0..21 (all three categories and all table entries), tracks 22+, -1 and
    // noncanonical 64-bit values returning 0.
    #[test]
    fn ssx_audio_system_track_to_category_boundary() {
        const SEEDS: u32 = 160;
        fakes::boundary_mapped(
            old_track_to_category,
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
        fakes::boundary(
            ssx3_ee::s08::f_002a31c0__generated,
            a_ssx_audio_system_pa_say_race_intro,
            SEEDS,
            &|c, seed| {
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
            },
        );
    }

    // --- SSXAudioSystem_PASay20BB. ------------------------------------------------------------

    // Branches: speech off; context refused; full path over the BE track info with track words
    // (0, 5, negative, -1, 1, 21), context mask and id values.
    #[test]
    fn ssx_audio_system_pa_say_20bb_boundary() {
        const SEEDS: u32 = 120;
        fakes::boundary(
            ssx3_ee::s08::f_002a39e0__generated,
            a_ssx_audio_system_pa_say_20bb,
            SEEDS,
            &|c, seed| {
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
            },
        );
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
        fakes::boundary(
            ssx3_ee::s08::f_002a3eb8__generated,
            a_ssx_audio_system_arcade_say_2145,
            SEEDS,
            &|c, seed| {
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
            },
        );
    }

    // --- SSXAudioSystem_ScheduleIntroMusic. ---------------------------------------------------

    // Branches: music request already pending; muted mode byte; track group 5 (SetMusicState +
    // fixed timer); non-group-5 (selected song sed value + timer) with full 64-bit timer key and
    // sed values including noncanonical high words.
    #[test]
    fn ssx_audio_system_schedule_intro_music_boundary() {
        const SEEDS: u32 = 120;
        fakes::boundary(
            ssx3_ee::s08::f_002a4a78__generated,
            a_ssx_audio_system_schedule_intro_music,
            SEEDS,
            &|c, seed| {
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
                c.g[A0][0] = sx(SYS);
            },
        );
    }

    // --- CrowdAudio_AddSampleFile. ------------------------------------------------------------

    wrapped!(old_add_sample_file, ssx3_ee::s08::f_002a4c28__generated);
    wrapped!(new_add_sample_file, a_crowd_audio_add_sample_file);

    // Branches: signed count below 5 (including -1/-2 and 32-bit negative values whose shifted
    // slot wraps) vs full list; load result zero/nonzero and with high words; the -1 count alias
    // where the stored result overwrites the count and the reload reads a shifted slot.
    #[test]
    fn crowd_audio_add_sample_file_boundary() {
        const SEEDS: u32 = 96;
        fakes::boundary(
            old_add_sample_file,
            new_add_sample_file,
            SEEDS,
            &|c, seed| {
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
            },
        );
    }

    // --- CrowdAudio_InitInstance. -------------------------------------------------------------

    wrapped!(old_init_instance, ssx3_ee::s08::f_002a4d68__generated);
    wrapped!(new_init_instance, a_crowd_audio_init_instance);

    // Branches: all constant clear loops (the three 12-byte entry passes, the 15 twelve-byte
    // entries, the three 0x30-byte slots) and the returned `self`; no data-dependent calls.
    #[test]
    fn crowd_audio_init_instance_boundary() {
        const SEEDS: u32 = 16;
        fakes::boundary_mapped(
            old_init_instance,
            new_init_instance,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_4d68, 0);
                fill(c, &mut r, INIT_OBJ, 0x200 / 4);
                c.g[A0][0] = sx(INIT_OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdAudio_ctor. ---------------------------------------------------------------------

    wrapped!(old_ctor, ssx3_ee::s08::f_002a69a0__generated);
    wrapped!(new_ctor, a_crowd_audio_ctor);

    // Branches: in-charge (`inchrg` zero and nonzero, including high-32-only values) vs plain;
    // full-width banks/heap forwarding; SoundManagerRef/SndBankMan/MIDIBanks mutations of
    // `this->0` between calls to check reloads; the stack vtable-copy branch (`inchrg == 0`)
    // and rodata-pointer branch (`inchrg != 0`); the three-pass sample-list init loop.
    #[test]
    fn crowd_audio_ctor_boundary() {
        const SEEDS: u32 = 48;
        fakes::boundary(old_ctor, new_ctor, SEEDS, &|c, seed| {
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
            ssx3_ee::s08::f_0029f3f8__generated,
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
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = r.next_u32() as u64;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            drop_sprintf,
            &[],
        );
    }

    // --- CrowdAudio_Load. ---------------------------------------------------------------------
    //
    // The old body runs against the real parser: `IniParser_ctor`, `IniParser_dtor` and
    // `CrowdAudio_ParseConfig` run for real (their own entries are dropped from the comparison;
    // the calls they make to allocation, file and `EAFile_LoadFile` services stay compared),
    // `IniParser_FindSection` and the producers inside `ParseConfig` run for real and unlogged
    // (`soundsys_27::tests::arm_fold`: the typed side owns them). The allocator, file size and
    // file load are faked (a bump allocator over the fixture's RAM, the text served from RAM), so
    // the voice array, the file buffer and the sample lists are compared in RAM.

    const LGATE: u32 = DATA + 0x2468;
    const LMAGIC: u32 = 0x5e20_0059;
    const LCFG: u32 = DATA + 0x44000;
    const LCFG_TEXT_LEN: u32 = LCFG;
    const LCFG_ALLOC_CTR: u32 = LCFG + 4;
    const LTHIS: u32 = DATA + 0x41000;
    const LTEXT: u32 = DATA + 0x45000;
    const LNAME: u32 = DATA + 0x45800;
    const LKEY: u32 = DATA + 0x45900;
    const LALLOC: u32 = DATA + 0x48000;

    macro_rules! load_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(LGATE) != LMAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm_load(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );)*
                });
                c.bus.write32(LGATE, LMAGIC);
                c.bus.write32(LCFG_ALLOC_CTR, 0);
            }
        };
    }

    load_fakes! {
        // `operator new`: a bump allocator, 0x1000 bytes a block.
        fake_l_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let n = c.bus.read32(LCFG_ALLOC_CTR);
            c.bus.write32(LCFG_ALLOC_CTR, n.wrapping_add(1));
            answer(c, LALLOC + 0x1000 * (n % 8))
        };
        // `BXFILE_size`: the text length.
        fake_l_bxfile_size s10 OVERRIDE_00317F98 f_00317f98__generated |c| {
            let v = c.bus.read32(LCFG_TEXT_LEN);
            answer(c, v)
        };
        // `FILE_loadat(name, dest, size)`: the text into `dest`.
        fake_l_loadat s14 OVERRIDE_003E1B68 f_003e1b68__generated |c| {
            let dest = c.g[A1][0] as u32;
            let len = c.bus.read32(LCFG_TEXT_LEN);
            for i in 0..len {
                let b = c.bus.read8(LTEXT.wrapping_add(i));
                c.bus.write8(dest.wrapping_add(i), b);
            }
            answer(c, 0)
        };
        // `EA_MemFree`.
        fake_l_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
    }

    /// The ini text of a load fixture and the section key the call asks for.
    fn load_text(seed: u32) -> (Vec<u8>, &'static [u8]) {
        let global = "[GLOBAL]\nTRICK1 = \"g_trick.wav\"\nFALL1 = \"g_fall\"\nATTACK1 = 2.5\n";
        let snow =
            "[SNOW]\nTRICK2 = \"s_trick\"\nANTICIPATE2 = \"s_ant\"\nDECAY2 = 4\nMAXBEND3 = 9.5\n";
        let other = "[OTHER]\nTRICK3 = \"o_trick\"\n";
        let mut text = String::new();
        match seed % 5 {
            // GLOBAL, SNOW and another section.
            0 => {
                text.push_str(global);
                text.push_str(snow);
                text.push_str(other);
            }
            // The key section first, GLOBAL after it (the search restarts from the start).
            1 => {
                text.push_str(snow);
                text.push_str(global);
            }
            // No GLOBAL section.
            2 => {
                text.push_str(other);
                text.push_str(snow);
            }
            // No key section.
            3 => {
                text.push_str(global);
                text.push_str(other);
            }
            // Neither.
            _ => text.push_str(other),
        }
        let key: &[u8] = match (seed / 5) % 4 {
            0 => b"SNOW",
            1 => b"snow",
            2 => b"GLOBAL",
            _ => b"MISSING",
        };
        (text.into_bytes(), key)
    }

    // Branches: voice counts 0 (no init loop, no bank loop), 1, 2 and 4 (one init call and one
    // bank store per voice, the `a4` word stored low-32-only); the three entry clears and list
    // inits; both sections found/missing in every order, the key equal to GLOBAL (parsed twice)
    // and a mixed-case key; ParseConfig through the owned parser; the file buffer freed.
    #[test]
    fn crowd_audio_load_boundary() {
        fn load_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
            match r[0] as u32 {
                // The parser constructor/destructor and ParseConfig run for real; the sample
                // list add is a Rust call on the typed side.
                0x002a_77f8 | 0x002a_7890 | 0x002a_7040 | 0x002a_4c28 => fakes::Map::Drop(0),
                _ => fakes::kernel_map(c, r),
            }
        }
        const SEEDS: u32 = 200;
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002a6d78__generated,
            a_crowd_audio_load,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, LMAGIC as u64 ^ 0x002a_6d78, 0);
                crate::difftest::elf_image(c);
                crate::soundsys_27::tests::arm_fold(c);
                arm_load(c);
                fill(c, &mut r, LTHIS, 0x200 / 4);
                // The sample lists' counts bound `FreeSampleList`'s loop (a random count loops
                // for ever): 0..2 samples, a negative count on some seeds.
                for entry in 0..3u32 {
                    for (n, list) in CROWD_LISTS.iter().enumerate() {
                        let at = LTHIS + entry * CROWD_ENTRY_STRIDE + list;
                        let count = if seed % 7 == 6 && n == 0 {
                            0xffff_ffff
                        } else {
                            (seed + entry + n as u32) % 3
                        };
                        put32(c, at, count);
                    }
                }
                let (text, key) = load_text(seed);
                for (i, b) in text.iter().enumerate() {
                    c.bus.write8(LTEXT + i as u32, *b);
                }
                put32(c, LCFG_TEXT_LEN, text.len() as u32);
                put_str(c, LNAME, b"data/audio/crowd.inf");
                put_str(c, LKEY, key);
                let counts = [0u64, 1, 2, 4];
                let count = counts[(seed as usize / 20) % counts.len()];
                c.pc = 0x002a_6d78;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.g[A0][0] = sx(LTHIS);
                c.g[A1][0] = sx(LNAME);
                c.g[A2][0] = sx(LKEY);
                c.g[A3][0] = count;
                c.g[T0][0] = if seed % 3 == 0 {
                    0
                } else {
                    r.next_u32() as u64
                };
            },
            load_map,
            // newlib's stdio/reent statics the old body's `sscanf` initialises (see soundsys_22).
            &[
                0x0045_4000..0x0045_5000,
                // The old frames below the compared stack window: the parser object (a 0x810-byte
                // local of the old body) and the frames of its `sscanf`/`sprintf` callees; the
                // typed side owns the parser as a Rust value.
                crate::difftest::SP - 0x4000..crate::difftest::SP - 0x1000,
            ],
        );
    }
}
