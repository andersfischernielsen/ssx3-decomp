//! `src/sound/ssxAudio.cpp` and `src/sound/soundsys.cpp`, native (cluster n20, list
//! `list-n20-sound-ssxaudio-2`): the mix/duck fade helpers (`SSXAudioSystem_SetGainTarget`,
//! `_SetDuckGain`, `_SetMixPreset`, `_UpdateFade`), the audio-system accessors and callbacks
//! (`_GetListenerCount`, `_CrowdStateCallback`, `_IsSoundMode2`, `_OnAnimSoundEvent`,
//! `_OptionToOutputMode`, `_OutputModeToOption`), `SndLoadQueue`'s constructor/destructor and
//! `IniParser`'s constructor/`GetString`.
//!
//! The audio system (`cSSXAudio`), `cAsyncSys`, `FileParser` and the `gp` globals stay in guest
//! RAM at their layout and addresses because register-level and other-area code still reads
//! them; fields are accessed through named offsets below (the C++ names from
//! `include/sound/ssxaudio.h`, `asyncsys.h` and `fileparser.h`). Calls to every other function
//! stay `gcall`/`call_wide` by address, so the call logs match the old bodies'.
//!
//! Floats: the FPU/mixing arithmetic uses [`FpuF32`] with the old operation order (`mul.s`,
//! `add.s`, `sub.s`, `div.s`, the total-order compares and `cvt` where present), and `.lit4`
//! constants are read through `gp` as the old bodies do.
//!
//! Not reproduced on purpose: cycle charges, stack frames and callee-saved register saves, the
//! old FPU/GPR residue after void functions, and event delivery inside `SetMixPreset`'s
//! immediate-apply loop beyond the old `event_due` back-edge check (cycles are no longer
//! charged). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use crate::soundsys_7::IniParser;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    ASYNC_SYS, SsxAudio, read_audio, read_audio_base, with_audio, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SSX_AUDIO_BINDINGS_OFF: u32 = 0x0029_bcf8;
const SSX_AUDIO_BINDINGS_ON: u32 = 0x0029_b968;
const SSX_AUDIO_UNDO_BINDINGS: u32 = 0x0029_c088;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const BXFILE_SIZE: u32 = 0x0031_7f98;
const FILE_LOADAT: u32 = 0x003e_1b68;
const STRCPY: u32 = 0x0041_66f4;

const STR_EQ: u32 = 0x004a_3740;
const C_ASYNC_SYS_VTBL: u32 = 0x0048_3b10;
const STR_CIRC_FIFO_BUFF: u32 = 0x0048_2820;
const CIRC_BUFFER_SIZE: u32 = 0x18;

// --- Guest state offsets (named after the C++ reference). ---------------------------------------

const WORLD_AUDIO: u32 = 0x84;
/// `gp + 0x410`: the `cSSXAudio` singleton (crowd callback's handler object).
const GP_SSX_AUDIO: i32 = 0x410;
/// `gp + 0x520`: `gpAsyncSys`.
const GP_ASYNC_SYS: u32 = 0x520;
/// The `.lit4` frame step `1/60` at `gp - 0x4614`.
const GP_DT: i32 = -0x4614;
/// The ten per-character voice scaling weights (`gMobyScaling`.. at `gp + 0x43c`).
const GP_VOICE_WEIGHTS: u32 = 0x43c;

/// `cSSXAudio` fields (`include/sound/ssxaudio.h`) that are read raw: the tables past their
/// typed length (the old bodies ran on into the bytes after them) and, in the tests, the fixtures.
const AUD_MIX_FINAL: u32 = 0x6440;
const AUD_MIX_LEVEL: u32 = 0x63e4;
const AUD_MIX_STEP: u32 = 0x6414;
const AUD_MIXES: u32 = 0x647c;
const AUD_MIX_TIME: u32 = 0x64a0;
const AUD_MIX_SIZE: u32 = 0x28;
const AUD_MIX_COUNT: u32 = 11;
const AUD_VOICE_COUNT: u32 = 10;
#[cfg(test)]
const AUD_LAST_MIX: u32 = 0x646c;
#[cfg(test)]
const AUD_LAST_RMS_DUCK: u32 = 0x6c5c;
#[cfg(test)]
const AUDIO_LISTENERS_MODE2: u32 = 0x608c;

/// `cSSXAudio` duck/fade fields (the fixtures place them by offset).
#[cfg(test)]
const FADE_FADING: u32 = 0x63c0;
#[cfg(test)]
const FADE_MASK: u32 = 0x63c4;
#[cfg(test)]
const FADE_RATE: u32 = 0x63c8;
#[cfg(test)]
const FADE_TARGET: u32 = 0x63cc;
#[cfg(test)]
const FADE_CUR: u32 = 0x63d0;

/// The channels following the fade, in the old body's order: `(mask bit, mix channel)`.
const FADE_FIRST: [(u32, usize); 2] = [(0x1, 1), (0x2, 5)];
const FADE_LATER: [(u32, usize); 6] = [
    (0x8, 2),
    (0x80, 3),
    (0x20, 6),
    (0x40, 7),
    (0x10, 8),
    (0x100, 9),
];
const FADE_LAST: (u32, usize) = (0x200, 10);

/// `cAsyncSys` (a base of the audio system, at [`ASYNC_SYS`]): the vptr stays guest bytes. The
/// four `cCircBuffer`s start with `ArraySize`, so the whole is typed.
const ASYNC_VTABLE: u32 = 0x1d4;
const CIRC_SIZE: i32 = 6;

/// `FileParser` fields (`include/sound/fileparser.h`).
const FILE_SIZE: u32 = 0x0;
const FILE_BASE_PTR: u32 = 0x4;
const FILE_PTR: u32 = 0x8;
const FILE_TEMP_STR: u32 = 0xc;

/// The music preset channels (5 is not part of a mix).
const PRESET_CHANNELS: [u32; 9] = [1, 2, 3, 4, 6, 7, 8, 9, 10];

// --- Helpers. ----------------------------------------------------------------------------------

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

/// A float of the typed audio system, bit for bit.
fn fpu(v: f32) -> FpuF32 {
    FpuF32(v.to_bits())
}

/// A [`FpuF32`] as the typed audio system's float field.
fn field_f32(v: FpuF32) -> f32 {
    f32::from_bits(v.0)
}

/// Change the `cAsyncSys` base at `this` (the audio system around it).
fn with_async<R>(c: &mut Cpu, this: u32, f: impl FnOnce(&mut SsxAudio) -> R) -> R {
    with_audio_base(c, this, ASYNC_SYS, f)
}

/// Calls `target` with whole 64-bit argument registers `a0`..`a3` (unspecified lanes are zeroed)
/// and returns the whole 64-bit `v0`. Used where the old body forwards whole registers (pointers
/// whose sign-extension or upper garbage matters) or checks the whole return.
fn call_wide(c: &mut Cpu, f: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, f, &Args::whole_zeroed(&args[..args.len().min(4)], 4))?.v0)
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_v0_64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Mix / duck targets. -----------------------------------------------------------------------

/// `void cSSXAudio_ChangeMixFinalAndStepValues(self, i, smooth, target, time)` (0x2887a8):
/// stores `target` into `mMixFinalValue[i]`; when it differs from `mMixLevel[i]` and `smooth`
/// is non-zero, computes `mMixStep[i] = (target - cur) / time * dt`; an equal target zeroes the
/// step. The index is the low 32 bits of `i`.
pub fn ssx_audio_system_set_gain_target(
    c: &mut Cpu,
    this: u32,
    index: u32,
    smooth: u64,
    target: FpuF32,
    time: FpuF32,
) {
    if index < AUD_MIX_COUNT {
        let i = index as usize;
        let cur = with_audio(c, this, |a| {
            a.mix_final_value[i] = field_f32(target);
            fpu(a.mix_level[i])
        });
        if target.eq_s(cur) {
            with_audio(c, this, |a| a.mix_step[i] = 0.0);
        } else if smooth != 0 {
            let diff = target - cur;
            let g = gp(c);
            let dt = rdf(c, g.wrapping_add(GP_DT as u32));
            let step = diff.div(time) * dt;
            with_audio(c, this, |a| a.mix_step[i] = field_f32(step));
        }
        return;
    }
    // Not a mix channel: the old body wrote on, into the bytes after the tables.
    let ch = this.wrapping_add(index.wrapping_mul(4));
    wrf(c, ch.wrapping_add(AUD_MIX_FINAL), target);
    let cur = rdf(c, ch.wrapping_add(AUD_MIX_LEVEL));
    if target.eq_s(cur) {
        wr32(c, ch.wrapping_add(AUD_MIX_STEP), 0);
    } else if smooth != 0 {
        let diff = target - cur;
        let g = gp(c);
        let dt = rdf(c, g.wrapping_add(GP_DT as u32));
        let step = diff.div(time) * dt;
        wrf(c, ch.wrapping_add(AUD_MIX_STEP), step);
    }
}

fn a_set_gain_target(c: &mut Cpu) {
    let (this, index, smooth) = (arg(c, 0), arg(c, 1), arg64(c, 2));
    let (target, time) = (farg(c, 0), farg(c, 1));
    ssx_audio_system_set_gain_target(c, this, index, smooth, target, time);
    ret(c);
}

/// `int cSSXAudio_GetNumViews()` (0x288ce8): the view count of the audio system's app, or 1 when
/// the world has no audio app. Returns the callee's whole 64-bit `v0`.
pub fn ssx_audio_system_get_listener_count(c: &mut Cpu, _this: u32) -> R<u64> {
    crate::asyncsys::call_ssx_audio_system_get_app(c)?;
    let world = c.g[V0][0] as u32;
    let app = c.lw(world.wrapping_add(WORLD_AUDIO));
    if app == 0 {
        return Ok(1);
    }
    crate::asyncsys::call_ssx_audio_system_get_view_count(c)?;
    Ok(c.g[V0][0])
}

fn a_get_listener_count(c: &mut Cpu) {
    adapt(c, e_get_listener_count)
}

fn e_get_listener_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ssx_audio_system_get_listener_count(c, a.w(0))?))
}

/// `void cSSXAudio_HandleUserChunk(self, int *state)` (0x289650): when `*state == 3`, forwards
/// the audio singleton at `gp + 0x410` to `EmptyCrowdHandler`.
pub fn ssx_audio_system_crowd_state_callback(c: &mut Cpu, state: u32) -> R<()> {
    if c.lw(state) == 3 {
        let g = gp(c);
        let _obj = c.lw(g.wrapping_add(GP_SSX_AUDIO as u32)) as u32;
        crate::ssxaudio_7::call_ssx_audio_system_empty_crowd_handler(c)?;
    }
    Ok(())
}

fn a_crowd_state_callback(c: &mut Cpu) {
    adapt(c, e_crowd_state_callback)
}

fn e_crowd_state_callback(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_crowd_state_callback(c, a.w(0))?;
    Ok(Out::VOID)
}

/// `void cSSXAudio_DuckByRMS(self, float v)` (0x289830): when `v` differs from the stored duck
/// level at `+0x6c5c`, calls `SetFadeGain(self, 1, v, 0.0)` and stores `v`.
pub fn ssx_audio_system_set_duck_gain(c: &mut Cpu, this: u32, v: FpuF32) -> R<()> {
    let cur = fpu(read_audio(c, this, |a| a.last_rms_duck_level));
    if !cur.eq_s(v) {
        crate::ssxaudio::call_ssx_audio_system_set_fade_gain(c, this, 1, v.0, 0)?;
        with_audio(c, this, |a| a.last_rms_duck_level = field_f32(v));
    }
    Ok(())
}

fn a_set_duck_gain(c: &mut Cpu) {
    adapt(c, e_set_duck_gain)
}

fn e_set_duck_gain(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_duck_gain(c, a.w(0), a.f(0))?;
    Ok(Out::VOID)
}

/// `bool cSSXAudio_IsSoundMode2(self)` (0x2899e8): `mAudioMode` (`+0x608c`) equals 2.
pub fn ssx_audio_system_is_sound_mode2(c: &mut Cpu, this: u32) -> u32 {
    (read_audio(c, this, |a| a.radio_mode_id) == 2) as u32
}

fn a_is_sound_mode2(c: &mut Cpu) {
    adapt(c, e_is_sound_mode2)
}

fn e_is_sound_mode2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_is_sound_mode2(c, a.w(0))))
}

/// `void cSSXAudio_PlayAniTag(a0, a1, int type)` (0x289b18): dispatches animation sound event
/// 0x50/0x51/0x52 to `BindingsOff`, `BindingsOn` or `UndoBindings` with the incoming registers
/// forwarded.
pub fn ssx_audio_system_on_anim_sound_event(c: &mut Cpu, a0: u64, a1: u64, kind: u64) -> R<()> {
    let target = match kind {
        0x50 => SSX_AUDIO_BINDINGS_OFF,
        0x51 => SSX_AUDIO_BINDINGS_ON,
        0x52 => SSX_AUDIO_UNDO_BINDINGS,
        _ => return Ok(()),
    };
    call_wide(c, target, &[a0, a1])?;
    Ok(())
}

fn a_on_anim_sound_event(c: &mut Cpu) {
    adapt(c, e_on_anim_sound_event)
}

fn e_on_anim_sound_event(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_on_anim_sound_event(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

/// `int cSSXAudio_BEAudioModeToAudioMode(int option)` (0x289d08): maps the low byte of `option`
/// (0→1, 1→2, 2→0, 3→3, anything else→1).
pub fn ssx_audio_system_option_to_output_mode(option: u64) -> u32 {
    match option & 0xff {
        1 => 2,
        0 => 1,
        2 => 0,
        3 => 3,
        _ => 1,
    }
}

fn a_option_to_output_mode(c: &mut Cpu) {
    adapt(c, e_option_to_output_mode)
}

fn e_option_to_output_mode(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_option_to_output_mode(a.d(1));
    set_ret(c, v);
    Ok(Out::VOID)
}

/// `int cSSXAudio_AudioModeToBEAudioMode(int mode)` (0x289d60): maps the mode enum (1→0, 2→1,
/// 0→2, 3→3, anything else→0), comparing the whole 64-bit argument.
pub fn ssx_audio_system_output_mode_to_option(mode: u64) -> u32 {
    if mode == 1 {
        0
    } else if (mode as i64) < 2 {
        if mode == 0 { 2 } else { 0 }
    } else if mode == 2 {
        1
    } else if mode == 3 {
        3
    } else {
        0
    }
}

fn a_output_mode_to_option(c: &mut Cpu) {
    adapt(c, e_output_mode_to_option)
}

fn e_output_mode_to_option(c: &mut Cpu, a: &Args) -> Done {
    let v = ssx_audio_system_output_mode_to_option(a.d(1));
    set_ret(c, v);
    Ok(Out::VOID)
}

// --- SndLoadQueue ctor / dtor. -----------------------------------------------------------------

/// `cAsyncSys_cAsyncSys(this)` (0x28a058): initializes the four 6-entry circular FIFOs (each
/// allocated with `operator_new(0x18, "CircFIFOBuff", 0, 0)`), installs the vtable and publishes
/// the queue at `gp + 0x520`. Returns `this` whole.
pub fn sndloadqueue_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let at = this as u32;
    with_async(c, at, |a| {
        a.async_busy = 0;
        a.async_file_index = 0;
        a.async_user_handle.array_size = CIRC_SIZE;
        a.async_user_handle.head = 0;
        a.async_user_handle.tail = 0;
    });
    wr32(c, at.wrapping_add(ASYNC_VTABLE), C_ASYNC_SYS_VTBL);
    let p0 = call_wide(
        c,
        OPERATOR_NEW,
        &[CIRC_BUFFER_SIZE as u64, STR_CIRC_FIFO_BUFF as u64, 0, 0],
    )?;
    with_async(c, at, |a| {
        a.async_filename_index.array_size = CIRC_SIZE;
        a.async_filename_index.head = 0;
        a.async_filename_index.tail = 0;
        a.async_user_handle.array = p0 as u32;
    });
    let p1 = call_wide(
        c,
        OPERATOR_NEW,
        &[CIRC_BUFFER_SIZE as u64, STR_CIRC_FIFO_BUFF as u64, 0, 0],
    )?;
    with_async(c, at, |a| {
        a.async_mem_type.array_size = CIRC_SIZE;
        a.async_mem_type.head = 0;
        a.async_mem_type.tail = 0;
        a.async_filename_index.array = p1 as u32;
    });
    let p2 = call_wide(
        c,
        OPERATOR_NEW,
        &[CIRC_BUFFER_SIZE as u64, STR_CIRC_FIFO_BUFF as u64, 0, 0],
    )?;
    with_async(c, at, |a| {
        a.async_main_mem_flags.array_size = CIRC_SIZE;
        a.async_main_mem_flags.head = 0;
        a.async_main_mem_flags.tail = 0;
        a.async_mem_type.array = p2 as u32;
    });
    let p3 = call_wide(
        c,
        OPERATOR_NEW,
        &[CIRC_BUFFER_SIZE as u64, STR_CIRC_FIFO_BUFF as u64, 0, 0],
    )?;
    with_async(c, at, |a| {
        a.async_main_mem_flags.array = p3 as u32;
        a.async_buffer = 0;
        a.async_buffer_size = 0;
    });
    let g = gp(c);
    wr32(c, g.wrapping_add(GP_ASYNC_SYS), at);
    Ok(this)
}

fn a_sndloadqueue_ctor(c: &mut Cpu) {
    adapt(c, e_sndloadqueue_ctor)
}

fn e_sndloadqueue_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(sndloadqueue_ctor(c, a.d(0))?))
}

/// `cAsyncSys::~cAsyncSys(this, flags)` (0x28a148): installs the base vtable, calls
/// `ASYNCSYS_DeInit`, clears `gpAsyncSys`, frees the four FIFO buffers (`+0x1c0`, `+0x1b0`,
/// `+0x1a0`, `+0x190` when non-null) and deletes the object when `flags & 1`.
pub fn snd_load_queue_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    wr32(c, this.wrapping_add(ASYNC_VTABLE), C_ASYNC_SYS_VTBL);
    crate::asyncsys_2::call_snd_load_queue_flush(c, this)?;
    let (p0, p1, p2, p3) = read_audio_base(c, this, ASYNC_SYS, |a| {
        (
            a.async_main_mem_flags.array,
            a.async_mem_type.array,
            a.async_filename_index.array,
            a.async_user_handle.array,
        )
    });
    let g = gp(c);
    wr32(c, g.wrapping_add(GP_ASYNC_SYS), 0);
    if p0 != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, p0)?;
    }
    if p1 != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, p1)?;
    }
    if p2 != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, p2)?;
    }
    if p3 != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, p3)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

fn a_snd_load_queue_dtor(c: &mut Cpu) {
    adapt(c, e_snd_load_queue_dtor)
}

fn e_snd_load_queue_dtor(c: &mut Cpu, a: &Args) -> Done {
    snd_load_queue_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

// --- FileParser ctor / AssignString. ------------------------------------------------------------

/// `FileParser::FileParser(this, const char* name, int flags)` (0x2a77f8): measures the file
/// name with `BXFILE_size`, and when non-zero allocates `size + 1` bytes with `operator_new`,
/// loads the file with `FILE_loadat`, sets `mPtr = mBasePtr` and NUL-terminates. Returns `this`
/// whole.
pub fn ini_parser_ctor(c: &mut Cpu, this: u64, name: u32, flags: u64) -> R<u64> {
    let obj = this as u32;
    let parser = IniParser::open(c, name, flags)?;
    wr32(c, obj.wrapping_add(FILE_BASE_PTR), parser.base);
    wr32(c, obj.wrapping_add(FILE_PTR), parser.ptr);
    wr32(c, obj.wrapping_add(FILE_SIZE), parser.file_size);
    Ok(this)
}

impl IniParser {
    /// The constructor's file load as an owned value (`FileParser::FileParser`, 0x2a77f8): measure
    /// `name` with `BXFILE_size`; when non-zero allocate `size + 1` bytes with `operator_new`,
    /// load the file with `FILE_loadat`, set the cursor to the start and NUL-terminate. A zero size
    /// gives an empty parser (no buffer, null cursor, as the old constructor left it). The file
    /// buffer stays a guest allocation (the text is read through the bus); release it with
    /// [`IniParser::close`]. The token buffer starts zeroed (the guest object's was never cleared).
    pub fn open(c: &mut Cpu, name: u32, flags: u64) -> R<IniParser> {
        let size_raw = call_wide(c, BXFILE_SIZE, &[sx(name)])?;
        let size = size_raw as u32;
        let mut parser = IniParser::from_parts(size, 0);
        parser.ptr = 0;
        if size_raw != 0 {
            let alloc_size = sx(size.wrapping_add(1));
            let alloc = call_wide(c, OPERATOR_NEW, &[alloc_size, sx(name), flags, 0])?;
            call_wide(c, FILE_LOADAT, &[sx(name), alloc, alloc_size])?;
            parser.base = alloc as u32;
            parser.ptr = alloc as u32;
            c.sb(parser.base.wrapping_add(size), 0);
        }
        Ok(parser)
    }
}

fn a_ini_parser_ctor(c: &mut Cpu) {
    adapt(c, e_ini_parser_ctor)
}

fn e_ini_parser_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ini_parser_ctor(c, a.d(0), a.w(1), a.d(2))?))
}

/// `bool FileParser::AssignString(this, const char* name, char* out)` (0x2a7ff8): accepts when
/// `strcasecmp(mTempStr, name) == 0` and `ExpectToken("=") == 0`; reads a quoted string and
/// copies it to `out` with `strcpy` (unbounded), returning 1, or 0 on a failed check or an empty
/// read. The returns are tested as whole 64-bit registers.
pub fn ini_parser_get_string(c: &mut Cpu, this: u32, name: u32, out: u32) -> R<u32> {
    let temp = this.wrapping_add(FILE_TEMP_STR);
    ssx3_game_seg::seg_316fb8_4::call_strcasecmp(c, temp, name)?;
    if c.g[V0][0] != 0 {
        return Ok(0);
    }
    crate::soundsys_22::call_ini_parser_expect(c, this, STR_EQ)?;
    if c.g[V0][0] != 0 {
        return Ok(0);
    }
    crate::soundsys_7::call_ini_parser_read_quoted_string(c, this)?;
    let value = c.g[V0][0];
    if value == 0 {
        return Ok(0);
    }
    call_wide(c, STRCPY, &[sx(out), value])?;
    Ok(1)
}

fn a_ini_parser_get_string(c: &mut Cpu) {
    adapt(c, e_ini_parser_get_string)
}

fn e_ini_parser_get_string(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ini_parser_get_string(c, a.w(0), a.w(1), a.w(2))?))
}

// --- Mix preset. --------------------------------------------------------------------------------

/// Word `i` (0..9, in the order of the structure) of mix preset `id` (`mAudioMixes[id]`); a
/// preset past the 25 is read where the old body read it, in the bytes after the table.
fn mix_word(c: &mut Cpu, this: u32, id: u32, i: u32) -> u32 {
    if id < 25 {
        read_audio(c, this, |a| {
            let m = &a.audio_mixes[id as usize];
            [
                m.music_level,
                m.dj_level,
                m.pa_level,
                m.character_level,
                m.board_level,
                m.collision_level,
                m.ambient_level,
                m.arcade_sfx_level,
                m.arcade_speech_level,
            ][i as usize] as u32
        })
    } else {
        let at = this
            .wrapping_add(AUD_MIXES)
            .wrapping_add(id.wrapping_mul(AUD_MIX_SIZE))
            .wrapping_add(4 * i);
        rd32(c, at)
    }
}

/// `mAudioMixes[id].time`, the preset's fade time.
fn mix_time(c: &mut Cpu, this: u32, id: u32) -> FpuF32 {
    if id < 25 {
        fpu(read_audio(c, this, |a| a.audio_mixes[id as usize].time))
    } else {
        let preset = this.wrapping_add(id.wrapping_mul(AUD_MIX_SIZE));
        rdf(c, preset.wrapping_add(AUD_MIX_TIME))
    }
}

/// `void cSSXAudio_MixVolume(self, int id)` (0x2883b0): switches to mix preset `id` (negative:
/// 0). If it differs from `mLastMix`, reads the nine preset gains with `GetPresetGain`, then
/// either applies them immediately (`fadeTime == 0`: `mMixLevel`, every channel's applied volume
/// and the ten voice outputs) or sets each channel's gain target and the `mMixing` flag.
pub fn ssx_audio_system_set_mix_preset(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    let id = if (id as i64) < 0 { 0 } else { id };
    if id == sx(read_audio(c, this, |a| a.last_mix) as u32) {
        return Ok(());
    }
    let preset = id as u32;
    with_audio(c, this, |a| a.last_mix = preset as i32);
    let mut gains = [FpuF32::ZERO; 9];
    for (i, &ch) in PRESET_CHANNELS.iter().enumerate() {
        let field = mix_word(c, this, preset, i as u32);
        crate::ssxaudio::call_ssx_audio_system_get_preset_gain(c, this, ch, field)?;
        gains[i] = FpuF32(c.f[0]);
    }
    let fade = mix_time(c, this, preset);
    if fade.eq_s(FpuF32::ZERO) {
        with_audio(c, this, |a| {
            for (i, &ch) in PRESET_CHANNELS.iter().enumerate() {
                a.mix_level[ch as usize] = field_f32(gains[i]);
            }
        });
        for k in 0..AUD_MIX_COUNT {
            with_audio(c, this, |a| {
                let k = k as usize;
                let duck = fpu(a.sound_volume[k].ducked_volume);
                let level = fpu(a.mix_level[k]);
                a.sound_volume[k].applied_volume = field_f32(duck * level);
            });
            if k + 1 < AUD_MIX_COUNT && event_due(c) {
                deliver_event_here(c, 0x0028_8578);
            }
        }
        let weights = gp(c).wrapping_add(GP_VOICE_WEIGHTS);
        let mut weight = [FpuF32::ZERO; AUD_VOICE_COUNT as usize];
        for (k, w) in weight.iter_mut().enumerate() {
            *w = rdf(c, weights.wrapping_add(4 * k as u32));
        }
        with_audio(c, this, |a| {
            let master = fpu(a.sound_volume[4].applied_volume);
            for (k, w) in weight.iter().enumerate() {
                a.character_volume[k] = field_f32(master * *w);
            }
        });
    } else {
        for (i, &ch) in PRESET_CHANNELS.iter().enumerate() {
            let field = mix_word(c, this, preset, i as u32);
            let smooth = (field != u32::MAX) as u32;
            call_set_gain_target(c, this, ch, smooth, gains[i].0, fade.0)?;
        }
        with_audio(c, this, |a| a.mixing = 1);
    }
    Ok(())
}

fn a_set_mix_preset(c: &mut Cpu) {
    adapt(c, e_set_mix_preset)
}

fn e_set_mix_preset(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_set_mix_preset(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

// --- Duck fade update. -------------------------------------------------------------------------

/// One channel follows the fade level: `level = cur`, `vol' = vol * cur`, `out = vol' * gain`.
fn fade_channel(a: &mut SsxAudio, ch: (u32, usize)) {
    let i = ch.1;
    let cur = fpu(a.duck_cur_value);
    let volume = fpu(a.sound_volume[i].cur_volume);
    let mix = fpu(a.mix_level[i]);
    let ducked = volume * cur;
    a.duck_level[i] = field_f32(cur);
    let applied = ducked * mix;
    a.sound_volume[i].ducked_volume = field_f32(ducked);
    a.sound_volume[i].applied_volume = field_f32(applied);
}

/// `void cSSXAudio_UpdateDuck(self)` (0x287c48): while a fade runs, steps the duck level by the
/// rate and stops at the target (from either side); then every channel selected by `mCurDuck`
/// takes the level (channel 4 also recomputes the ten voice outputs).
pub fn ssx_audio_system_update_fade_2(c: &mut Cpu, this: u32) {
    if read_audio(c, this, |a| a.ducking) == 0 {
        return;
    }
    let weights = gp(c).wrapping_add(GP_VOICE_WEIGHTS);
    let mut weight = [FpuF32::ZERO; AUD_VOICE_COUNT as usize];
    for (k, w) in weight.iter_mut().enumerate() {
        *w = rdf(c, weights.wrapping_add(4 * k as u32));
    }
    with_audio(c, this, |a| {
        let cur = fpu(a.duck_cur_value);
        let rate = fpu(a.duck_step);
        let stepped = cur + rate;
        let falling = rate.lt(FpuF32::ZERO);
        a.duck_cur_value = field_f32(stepped);
        let target = fpu(a.duck_final_value);
        let passed = if falling {
            stepped.lt(target)
        } else {
            target.lt(stepped)
        };
        if passed {
            a.duck_cur_value = field_f32(target);
            a.ducking = 0;
        }
        let mask = a.cur_duck;
        for ch in FADE_FIRST {
            if mask & ch.0 != 0 {
                fade_channel(a, ch);
            }
        }
        if mask & 0x4 != 0 {
            let cur = fpu(a.duck_cur_value);
            let volume = fpu(a.sound_volume[4].cur_volume);
            let mix = fpu(a.mix_level[4]);
            let ducked = volume * cur;
            let applied = ducked * mix;
            for (k, w) in weight.iter().enumerate() {
                a.character_volume[k] = field_f32(applied * *w);
            }
            a.duck_level[4] = field_f32(cur);
            a.sound_volume[4].ducked_volume = field_f32(ducked);
            a.sound_volume[4].applied_volume = field_f32(applied);
        }
        for ch in FADE_LATER {
            if mask & ch.0 != 0 {
                fade_channel(a, ch);
            }
        }
        if mask & FADE_LAST.0 != 0 {
            fade_channel(a, FADE_LAST);
        }
    });
}

fn a_update_fade(c: &mut Cpu) {
    adapt(c, e_update_fade)
}

fn e_update_fade(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_update_fade_2(c, a.w(0));
    Ok(Out::VOID)
}

// --- Replacements of this unit. -----------------------------------------------------------------

/// The replacements of this unit: (address, adapter, name).
/// SndLoadQueue_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snd_load_queue_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028a148;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snd_load_queue_dtor)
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
        let r = snd_load_queue_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_GetListenerCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_listener_count(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00288ce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_listener_count)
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
        let r = ssx_audio_system_get_listener_count(c, x0);
        done_v0_64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SndLoadQueue_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sndloadqueue_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028a058;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sndloadqueue_ctor)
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
        let r = sndloadqueue_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_v0_64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetMixPreset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_mix_preset(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002883b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_mix_preset)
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
        let r = ssx_audio_system_set_mix_preset(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetGainTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_gain_target(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
    f1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002887a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_gain_target)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
        [f0, f1, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (this, index, smooth) = (x0, x1, ssx3_ee_rt::cpu::sx(x2));
        let (target, time) = (
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
        );
        ssx_audio_system_set_gain_target(c, this, index, smooth, target, time);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_OptionToOutputMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_option_to_output_mode(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289d08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_option_to_output_mode)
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
        let v = ssx_audio_system_option_to_output_mode(ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_OutputModeToOption called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_output_mode_to_option(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00289d60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_output_mode_to_option)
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
        let v = ssx_audio_system_output_mode_to_option(ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_87a8,
        a_set_gain_target,
        "SSXAudioSystem_SetGainTarget",
    ),
    (
        0x0028_8ce8,
        a_get_listener_count,
        "SSXAudioSystem_GetListenerCount",
    ),
    (
        0x0028_9650,
        a_crowd_state_callback,
        "SSXAudioSystem_CrowdStateCallback",
    ),
    (0x0028_9830, a_set_duck_gain, "SSXAudioSystem_SetDuckGain"),
    (0x0028_99e8, a_is_sound_mode2, "SSXAudioSystem_IsSoundMode2"),
    (
        0x0028_9b18,
        a_on_anim_sound_event,
        "SSXAudioSystem_OnAnimSoundEvent",
    ),
    (
        0x0028_9d08,
        a_option_to_output_mode,
        "SSXAudioSystem_OptionToOutputMode",
    ),
    (
        0x0028_9d60,
        a_output_mode_to_option,
        "SSXAudioSystem_OutputModeToOption",
    ),
    (0x0028_a058, a_sndloadqueue_ctor, "SndLoadQueue_ctor"),
    (0x0028_a148, a_snd_load_queue_dtor, "SndLoadQueue_dtor"),
    (0x002a_77f8, a_ini_parser_ctor, "IniParser_ctor"),
    (0x002a_7ff8, a_ini_parser_get_string, "IniParser_GetString"),
    (0x0028_83b0, a_set_mix_preset, "SSXAudioSystem_SetMixPreset"),
    (0x0028_7c48, a_update_fade, "SSXAudioSystem_UpdateFade"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row ssxaudio_2).
    const GATE: u32 = DATA + 0x2540;
    const MAGIC: u32 = 0x5e20_0045;

    /// Where the result wrappers store the outcome and the whole `v0` (inside DATA+0x10000..).
    const OUTCOME: u32 = DATA + 0x10000;
    const RESULT: u32 = DATA + 0x10008;

    // Script words and fake journals (inside DATA + 0x10000..0x40000).
    const ANS_GETAPP: u32 = DATA + 0x10200;
    const ANS_VIEW: u32 = DATA + 0x10208;
    const ANS_STRCASECMP: u32 = DATA + 0x10210;
    const ANS_EXPECT: u32 = DATA + 0x10218;
    const ANS_READQUOTED: u32 = DATA + 0x10220;
    const ANS_SIZE: u32 = DATA + 0x10228;
    const ANS_ALLOC: u32 = DATA + 0x10230;
    const ALLOC_CTR: u32 = DATA + 0x10250;
    const ANS_GAINS: u32 = DATA + 0x10260;
    const GAINS_CTR: u32 = DATA + 0x10290;

    // Fixture objects (all away from DATA's start and the script region).
    const SELF: u32 = DATA + 0x18000;
    const WORLD: u32 = DATA + 0x20000;
    const CROWD_OBJ: u32 = DATA + 0x20200;
    const STATE: u32 = DATA + 0x20400;
    const INI: u32 = DATA + 0x21000;
    const NAME: u32 = DATA + 0x22000;
    const OUTBUF: u32 = DATA + 0x22100;
    const STRING: u32 = DATA + 0x22200;
    const QUEUE: u32 = DATA + 0x23000;
    const ALLOC_PTR: u32 = DATA + 0x3c000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn fill_f(c: &mut Cpu, r: &mut Rng, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, r.edge_f32());
        }
    }

    // --- Gated callee fakes. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $shard:ident :: $slot:ident / $gen:ident, $addr:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }

    gated_fake!(
        fake_empty_crowd,
        s07::OVERRIDE_00289680 / f_00289680__generated,
        0x0028_9680
    );
    gated_fake!(
        fake_set_fade_gain,
        s07::OVERRIDE_00287A10 / f_00287a10__generated,
        0x0028_7a10
    );
    gated_fake!(
        fake_bindings_off,
        s08::OVERRIDE_0029BCF8 / f_0029bcf8__generated,
        0x0029_bcf8
    );
    gated_fake!(
        fake_bindings_on,
        s08::OVERRIDE_0029B968 / f_0029b968__generated,
        0x0029_b968
    );
    gated_fake!(
        fake_undo_bindings,
        s08::OVERRIDE_0029C088 / f_0029c088__generated,
        0x0029_c088
    );
    gated_fake!(
        fake_deinit,
        s07::OVERRIDE_0028A230 / f_0028a230__generated,
        0x0028_a230
    );
    gated_fake!(
        fake_mem_free,
        s10::OVERRIDE_00317E98 / f_00317e98__generated,
        0x0031_7e98
    );
    gated_fake!(
        fake_delete,
        s10::OVERRIDE_00317E50 / f_00317e50__generated,
        0x0031_7e50
    );
    gated_fake!(
        fake_file_loadat,
        s14::OVERRIDE_003E1B68 / f_003e1b68__generated,
        0x003e_1b68
    );
    gated_fake!(
        fake_strcpy,
        s15::OVERRIDE_004166F4 / f_004166f4__generated,
        0x0041_66f4
    );
    gated_fake!(
        fake_set_gain_target,
        s07::OVERRIDE_002887A8 / f_002887a8__generated,
        0x0028_87a8
    );

    fn fake_get_app(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0028_b1c0);
        c.g[V0][0] = c.bus.read64(ANS_GETAPP);
    }

    fn fake_get_view_count(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0028_b1f8);
        c.g[V0][0] = c.bus.read64(ANS_VIEW);
    }

    fn fake_strcasecmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0041_aa88);
        c.g[V0][0] = c.bus.read64(ANS_STRCASECMP);
    }

    fn fake_expect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002a_7ef0);
        c.g[V0][0] = c.bus.read64(ANS_EXPECT);
    }

    fn fake_read_quoted(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x002a_7cf0);
        c.g[V0][0] = c.bus.read64(ANS_READQUOTED);
    }

    fn fake_bxfile_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0031_7f98);
        c.g[V0][0] = c.bus.read64(ANS_SIZE);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0031_7e30);
        let n = c.bus.read32(ALLOC_CTR);
        c.bus.write32(ALLOC_CTR, n.wrapping_add(1));
        c.g[V0][0] = c.bus.read64(ANS_ALLOC + 8 * (n % 4));
    }

    fn fake_get_preset_gain(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x0028_8370);
        let n = c.bus.read32(GAINS_CTR);
        c.bus.write32(GAINS_CTR, n.wrapping_add(1));
        c.f[0] = c.bus.read32(ANS_GAINS + 4 * (n % 9));
    }

    fn arm(c: &mut Cpu) {
        macro_rules! hook_fake {
            ($slot:path, $fake:ident) => {
                hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            };
        }
        hook_fake!(ee::s07::OVERRIDE_0028B1C0, fake_get_app);
        hook_fake!(ee::s07::OVERRIDE_0028B1F8, fake_get_view_count);
        hook_fake!(ee::s07::OVERRIDE_00289680, fake_empty_crowd);
        hook_fake!(ee::s07::OVERRIDE_00287A10, fake_set_fade_gain);
        hook_fake!(ee::s07::OVERRIDE_0028A230, fake_deinit);
        hook_fake!(ee::s08::OVERRIDE_0029BCF8, fake_bindings_off);
        hook_fake!(ee::s08::OVERRIDE_0029B968, fake_bindings_on);
        hook_fake!(ee::s08::OVERRIDE_0029C088, fake_undo_bindings);
        hook_fake!(ee::s10::OVERRIDE_00317E30, fake_operator_new);
        hook_fake!(ee::s10::OVERRIDE_00317E98, fake_mem_free);
        hook_fake!(ee::s10::OVERRIDE_00317E50, fake_delete);
        hook_fake!(ee::s10::OVERRIDE_00317F98, fake_bxfile_size);
        hook_fake!(ee::s14::OVERRIDE_003E1B68, fake_file_loadat);
        hook_fake!(ee::s15::OVERRIDE_0041AA88, fake_strcasecmp);
        hook_fake!(ee::s08::OVERRIDE_002A7EF0, fake_expect);
        hook_fake!(ee::s08::OVERRIDE_002A7CF0, fake_read_quoted);
        hook_fake!(ee::s15::OVERRIDE_004166F4, fake_strcpy);
        hook_fake!(ee::s07::OVERRIDE_00288370, fake_get_preset_gain);
        hook_fake!(ee::s07::OVERRIDE_002887A8, fake_set_gain_target);
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * (seed & 0x1ff)));
        arm(c);
        c.bus.write32(OUTCOME, 0);
        c.bus.write64(RESULT, 0);
        c.bus.write32(ALLOC_CTR, 0);
        c.bus.write32(GAINS_CTR, 0);
        r
    }

    fn finish_void(c: &mut Cpu, ret: u32) {
        c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
    }

    fn finish_v0(c: &mut Cpu, ret: u32) {
        c.bus.write32(OUTCOME, if c.pc == ret { 1 } else { 2 });
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    macro_rules! pair {
        ($new:ident, $adapter:ident, $finish:ident) => {
            fn $new(c: &mut Cpu) {
                let r = c.g[RA][0] as u32;
                $adapter(c);
                $finish(c, r);
            }
        };
    }

    pair!(new_set_gain_target, a_set_gain_target, finish_void);
    pair!(new_get_listener_count, a_get_listener_count, finish_v0);
    pair!(
        new_crowd_state_callback,
        a_crowd_state_callback,
        finish_void
    );
    pair!(new_set_duck_gain, a_set_duck_gain, finish_void);
    pair!(new_is_sound_mode2, a_is_sound_mode2, finish_v0);
    pair!(new_on_anim_sound_event, a_on_anim_sound_event, finish_void);
    pair!(
        new_option_to_output_mode,
        a_option_to_output_mode,
        finish_v0
    );
    pair!(
        new_output_mode_to_option,
        a_output_mode_to_option,
        finish_v0
    );
    pair!(new_sndloadqueue_ctor, a_sndloadqueue_ctor, finish_v0);
    pair!(new_snd_load_queue_dtor, a_snd_load_queue_dtor, finish_void);
    pair!(new_ini_parser_ctor, a_ini_parser_ctor, finish_v0);
    pair!(
        new_ini_parser_get_string,
        a_ini_parser_get_string,
        finish_v0
    );
    pair!(new_set_mix_preset, a_set_mix_preset, finish_void);
    pair!(new_update_fade, a_update_fade, finish_void);

    // --- Boundary tests. ----------------------------------------------------------------------

    #[test]
    fn ssx_audio_system_set_gain_target_boundary() {
        // Branches: target == cur (including equal-key ±0/denormal pairs, step zeroed);
        // target != cur with smooth zero (no step write) and nonzero (whole 64-bit smooth,
        // including high-bit-only), varied dt and time; index uses the low 32 bits of a1.
        fakes::boundary_mapped(
            new_set_gain_target,
            128,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_87a8);
                let this = SELF;
                for i in 0..3u32 {
                    put32(c, this + AUD_MIX_LEVEL + 4 * i, r.edge_f32());
                    put32(c, this + AUD_MIX_STEP + 4 * i, r.edge_f32());
                    put32(c, this + AUD_MIX_FINAL + 4 * i, r.next_u32());
                }
                let dt = [0x3c88_8893u32, 0x3f80_0000, 0, 0xbf80_0000, 1][seed as usize % 5];
                put32(c, GAME_GP.wrapping_add(GP_DT as u32), dt);
                let ch = (seed / 5) % 3;
                let a1 = ch as u64 | (if seed % 7 == 0 { 1u64 << 32 } else { 0 });
                let (target, cur) = match seed % 9 {
                    0 => (0u32, 0x8000_0000u32),
                    1 => (0x8000_0000u32, 0u32),
                    2 => (0x0000_0001u32, 0u32),
                    3 => {
                        let v = r.edge_f32();
                        (v, v)
                    }
                    4 => {
                        let v = r.edge_f32();
                        (v, v.wrapping_add(1))
                    }
                    _ => (r.edge_f32(), r.edge_f32()),
                };
                let smooth: u64 = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 1u64 << 32,
                    _ => r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
                };
                let time = match seed % 11 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0x3f80_0000,
                    3 => 0xbf80_0000,
                    _ => r.edge_f32(),
                };
                put32(c, this + AUD_MIX_LEVEL + 4 * ch, cur);
                put32(c, this + AUD_MIX_STEP + 4 * ch, r.next_u32());
                c.g[A0][0] = sx(this);
                c.g[A1][0] = a1;
                c.g[A2][0] = smooth;
                c.f[12] = target;
                c.f[13] = time;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_get_listener_count_boundary() {
        // Branches: world has no audio app (returns the literal 1, no second call); app present
        // (GetViewCount's whole 64-bit v0 forwarded, including high garbage); GetApp result
        // with upper bits set (low word is the world pointer).
        fakes::boundary_mapped(
            new_get_listener_count,
            48,
            &|c, seed| {
                let _ = base(c, seed, 0x0028_8ce8);
                let world = WORLD;
                let ptr = match seed % 4 {
                    0 => (1u64 << 32) | world as u64,
                    1 => sx(world),
                    _ => sx(world),
                };
                put64(c, ANS_GETAPP, ptr);
                let view = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => (1u64 << 32) | 3,
                    _ => sx(7),
                };
                put64(c, ANS_VIEW, view);
                put32(
                    c,
                    world + WORLD_AUDIO,
                    if seed % 2 == 0 { 0 } else { 1 + seed % 5 },
                );
                c.g[A0][0] = sx(SELF) | (if seed % 5 == 0 { 1u64 << 32 } else { 0 });
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_crowd_state_callback_boundary() {
        // Branches: *state == 3 (calls EmptyCrowdHandler with the singleton at gp+0x410, zero or
        // non-zero); every other state including high-bit words (no call).
        fakes::boundary_mapped(
            new_crowd_state_callback,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9650);
                let v = match seed % 6 {
                    0 => 3,
                    1 => 2,
                    2 => 0,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0003,
                    _ => r.next_u32(),
                };
                put32(c, STATE, v);
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_SSX_AUDIO as u32),
                    if seed % 4 == 0 { 0 } else { CROWD_OBJ },
                );
                set_args(c, &[STATE]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_duck_gain_boundary() {
        // Branches: v equals the stored duck level (no call, no store; includes equal-key ±0);
        // v differs (SetFadeGain(self, 1, v, 0.0), then store v).
        fakes::boundary_mapped(
            new_set_duck_gain,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9830);
                let this = SELF;
                let (cur, v) = match seed % 6 {
                    0 => {
                        let x = r.edge_f32();
                        (x, x)
                    }
                    1 => (0u32, 0x8000_0000u32),
                    2 => (0x8000_0000u32, 0u32),
                    3 => (0x0000_0001u32, 0u32),
                    _ => (r.edge_f32(), r.edge_f32()),
                };
                put32(c, this + AUD_LAST_RMS_DUCK, cur);
                c.g[A0][0] = sx(this);
                c.f[12] = v;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_is_sound_mode2_boundary() {
        // Branches: mode word 2 (true); 0, 3, high-bit 2, random (false).
        fakes::boundary_mapped(
            new_is_sound_mode2,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_99e8);
                let v = match seed % 6 {
                    0 => 2,
                    1 => 0,
                    2 => 3,
                    3 => 0x8000_0002,
                    4 => 0xffff_fffe,
                    _ => r.next_u32(),
                };
                put32(c, SELF + AUDIO_LISTENERS_MODE2, v);
                c.g[A0][0] = sx(SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_on_anim_sound_event_boundary() {
        // Branches: type 0x50/0x51/0x52 dispatch to their handlers with a0/a1 forwarded whole
        // (noncanonical values included); every other type, including high-bit-only 0x1_0000_0050,
        // calls nothing.
        fakes::boundary_mapped(
            new_on_anim_sound_event,
            56,
            &|c, seed| {
                let _ = base(c, seed, 0x0028_9b18);
                let kinds = [
                    0x50u64,
                    0x51,
                    0x52,
                    0x53,
                    0,
                    (1u64 << 32) | 0x50,
                    0xffff_ffff_ffff_ffff,
                ];
                let kind = kinds[seed as usize % kinds.len()];
                c.g[A0][0] = ((seed as u64 % 5) << 40) | (DATA as u64 + 0x1234 + 8 * seed as u64);
                c.g[A1][0] = ((seed as u64 % 3) << 36) | (DATA as u64 + 0x4000 + 8 * seed as u64);
                c.g[A2][0] = kind;
                c.g[A3][0] = 0x1234_5678_9abc_def0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_option_to_output_mode_boundary() {
        // Branches: option low byte 1->2, 0->1, 2->0, 3->3, other (including values with high
        // bits) -> 1; high bits of the argument are masked off.
        fakes::boundary_mapped(
            new_option_to_output_mode,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9d08);
                let a1 = match seed % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0xff,
                    6 => (1u64 << 32) | 2,
                    7 => 0xffff_ffff_ffff_ff00,
                    _ => r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
                };
                c.g[A1][0] = a1;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_output_mode_to_option_boundary() {
        // Branches: whole 64-bit mode 1->0, 0->2, 2->1, 3->3, other (including -1, high-bit
        // values) -> 0; the signed <2 test is on the whole 64-bit register.
        fakes::boundary_mapped(
            new_output_mode_to_option,
            72,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9d60);
                let a1 = match seed % 10 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => (1u64 << 32) | 2,
                    6 => u64::MAX,
                    7 => 0x8000_0000_0000_0000,
                    8 => 0xffff_ffff,
                    _ => r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
                };
                c.g[A1][0] = a1;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn sndloadqueue_ctor_boundary() {
        // No branches: the four operator_new(0x18, "CircFIFOBuff", 0, 0) calls and the queue,
        // fifo, vtable and gpAsyncSys stores; distinct scripted allocations catch field swaps.
        // The return value keeps all 64 bits of this.
        fakes::boundary_mapped(
            new_sndloadqueue_ctor,
            24,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_a058);
                for k in 0..0x80u32 {
                    put32(c, QUEUE + 4 * k, r.next_u32());
                }
                put32(c, GAME_GP.wrapping_add(GP_ASYNC_SYS), 0xdead_beef ^ seed);
                for k in 0..4u32 {
                    put64(
                        c,
                        ANS_ALLOC + 8 * k,
                        sx(DATA + 0x32000 + 0x40 * k).wrapping_add((seed as u64 & 3) << 32),
                    );
                }
                c.g[A0][0] = sx(QUEUE) | (if seed % 2 == 1 { 1u64 << 33 } else { 0 });
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn snd_load_queue_dtor_boundary() {
        // Branches: each of the four FIFO buffer pointers (+0x1c0, +0x1b0, +0x1a0, +0x190)
        // null or non-null (free order preserved), gpAsyncSys cleared, delete flag bit 0
        // clear/set (flags whole 64-bit); vtable store at +0x1d4.
        fakes::boundary_mapped(
            new_snd_load_queue_dtor,
            80,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_a148);
                for k in 0..0x80u32 {
                    put32(c, QUEUE + 4 * k, r.next_u32());
                }
                let mask = if seed < 64 { seed / 4 } else { r.next_u32() };
                let offsets = [0x1c0u32, 0x1b0, 0x1a0, 0x190];
                for (i, &off) in offsets.iter().enumerate() {
                    let val = if mask & (1u32 << i) != 0 {
                        DATA + 0x32000 + 0x10 * i as u32
                    } else {
                        0
                    };
                    put32(c, QUEUE + off, val);
                }
                let flags: u64 = if seed < 64 {
                    (seed & 1) as u64
                } else {
                    match seed % 4 {
                        0 => 0,
                        1 => 2,
                        2 => (1u64 << 32) | 1,
                        _ => r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
                    }
                };
                put32(c, GAME_GP.wrapping_add(GP_ASYNC_SYS), r.next_u32());
                c.g[A0][0] = sx(QUEUE);
                c.g[A1][0] = flags;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ini_parser_ctor_boundary() {
        // Branches: BXFILE_size whole 64-bit result zero (no allocation/load, returns this);
        // non-zero (operator_new(size+1, name, flags, 0), FILE_loadat(name, alloc, stored_size+1),
        // mPtr = mBasePtr, NUL byte at base+size). High-only and wrap-around sizes included;
        // allocation pointer and this upper bits forwarded/kept.
        fakes::boundary_mapped(
            new_ini_parser_ctor,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x002a_77f8);
                for k in 0..0x10u32 {
                    put32(c, INI + 4 * k, r.next_u32());
                }
                let size: u64 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 12,
                    3 => 0x1_0000_0000,
                    4 => 0xffff_ffff,
                    5 => 0xffff_fff0,
                    6 => 0x80,
                    _ => 0x2_0000_0040,
                };
                put64(c, ANS_SIZE, size);
                let alloc = sx(ALLOC_PTR).wrapping_add(((seed as u64 / 8) % 3) << 32);
                for k in 0..4u32 {
                    put64(c, ANS_ALLOC + 8 * k, alloc);
                }
                let flags: u64 = match (seed / 8) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 1u64 << 32,
                    _ => r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
                };
                c.g[A0][0] = sx(INI) | (((seed as u64 / 4) % 3) << 32);
                c.g[A1][0] = sx(NAME) | ((seed as u64 % 2) << 32);
                c.g[A2][0] = flags;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ini_parser_get_string_boundary() {
        // Branches: strcasecmp whole-64 result non-zero (ordinary and high-bit-only) -> 0;
        // ExpectToken non-zero -> 0; ReadQuotedString zero -> 0; non-empty (normal pointer or
        // high-bit-only) -> strcpy(out, value) and return 1.
        fakes::boundary_mapped(
            new_ini_parser_get_string,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x002a_7ff8);
                for k in 0..0x20u32 {
                    put32(c, INI + 4 * k, r.next_u32());
                }
                let thread = 0xffff_ffff_ffff_ffffu64;
                let (cmp, exp, quoted): (u64, u64, u64) = match seed % 8 {
                    0 => (1, 0, 0),
                    1 => (1u64 << 32, 0, 0),
                    2 => (0, 1, 0),
                    3 => (0, 1u64 << 32, 0),
                    4 => (0, 0, 0),
                    5 => (0, 0, 1u64 << 32),
                    6 => (0, 0, sx(STRING)),
                    _ => (0, 0, 1 ^ thread),
                };
                put64(c, ANS_STRCASECMP, cmp);
                put64(c, ANS_EXPECT, exp);
                put64(c, ANS_READQUOTED, quoted);
                c.g[A0][0] = sx(INI);
                c.g[A1][0] = sx(NAME) | ((seed as u64 % 2) << 32);
                c.g[A2][0] = sx(OUTBUF) | (((seed as u64 / 2) % 3) << 32);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_mix_preset_boundary() {
        // Branches: id equals mLastMix (no-op, including a negative id normalized to 0 equal to
        // last 0); negative ids normalized to 0; high-only ids (store low word, offset from low
        // word); preset time == 0 (immediate: mMixLevel, 11 applied volumes, 10 voice outputs
        // from channel 4's applied volume) and != 0 (9 SetGainTarget calls with whole-64 smooth
        // flags from the preset's -1 fields, then mMixing = 1). All nine preset channels and
        // the fade-time zero/negative/positive variants are exercised.
        fakes::boundary_mapped(
            new_set_mix_preset,
            120,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_83b0);
                let this = SELF;
                for k in 0..0x6du32 {
                    put32(c, this + 0x62bc + 4 * k, r.edge_f32());
                }
                put32(c, GAME_GP.wrapping_add(GP_DT as u32), r.edge_f32());
                for k in 0..10u32 {
                    put32(
                        c,
                        GAME_GP.wrapping_add(GP_VOICE_WEIGHTS + 4 * k),
                        r.edge_f32(),
                    );
                }
                for p in 0..4u32 {
                    let base_p = this + AUD_MIXES + p * AUD_MIX_SIZE;
                    for k in 0..9u32 {
                        let g = if r.next_u32() % 3 == 0 {
                            u32::MAX
                        } else {
                            r.edge_f32()
                        };
                        put32(c, base_p + 4 * k, g);
                    }
                    let fade = match (seed as usize / 4 + p as usize) % 3 {
                        0 => 0,
                        1 => 0x8000_0000,
                        _ => 0x3f80_0000,
                    };
                    put32(c, base_p + 0x24, fade);
                }
                for k in 0..9u32 {
                    put32(c, ANS_GAINS + 4 * k, r.edge_f32());
                }
                let (id, last) = match seed % 10 {
                    0 => (2u64, 2u32),
                    1 => (sx((-1i32) as u32), 0u32),
                    2 => (sx((-5i32) as u32), 3u32),
                    3 => (1u64, 2u32),
                    4 => (1u64 << 32, 0u32),
                    5 => ((1u64 << 32) | 1, 0u32),
                    6 => (sx((-2i32) as u32), 3u32),
                    7 => (r.next_u32() as u64 % 4, 3u32),
                    8 => ((r.next_u32() as u64 % 4) | (1u64 << 32), 2u32),
                    _ => {
                        let want = seed / 10 % 2;
                        (
                            if want == 0 { 3u64 } else { 1u64 },
                            if want == 0 { 3u32 } else { 2u32 },
                        )
                    }
                };
                put32(c, this + AUD_LAST_MIX, last);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = id;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_update_fade_2_boundary() {
        // Branches: no fade running; falling/rising/zero-rate steps that pass the target (clamp
        // to target and clear the flag) or do not; every channel mask bit set or clear, with the
        // special channel-4 voice-send block set/clear.
        fakes::boundary_mapped(
            new_update_fade,
            300,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7c48);
                let this = SELF;
                fill_f(c, &mut r, this + 0x62d0, 0x50);
                for k in 0..10u32 {
                    put32(
                        c,
                        GAME_GP.wrapping_add(GP_VOICE_WEIGHTS + 4 * k),
                        r.edge_f32(),
                    );
                }
                put32(c, this + FADE_FADING, if seed % 5 == 0 { 0 } else { 1 });
                let (cur, rate, target) = match (seed / 5) % 6 {
                    0 => (0x3e80_0000u32, 0xbf00_0000u32, 0x3f80_0000u32),
                    1 => (0x4040_0000, 0xbf00_0000, 0x3e80_0000),
                    2 => (0x4000_0000, 0x3e80_0000, 0x3f80_0000),
                    3 => (0x0000_0000, 0x3e80_0000, 0x3f80_0000),
                    4 => (0x3f80_0000, 0x0000_0000, 0x3e80_0000),
                    _ => (r.edge_f32(), r.edge_f32(), r.edge_f32()),
                };
                put32(c, this + FADE_CUR, cur);
                put32(c, this + FADE_RATE, rate);
                put32(c, this + FADE_TARGET, target);
                let mask = match seed % 7 {
                    0 => 0x3ff,
                    1 => 0,
                    _ => r.next_u32() & 0x3ff,
                };
                put32(c, this + FADE_MASK, mask);
                c.g[A0][0] = sx(this);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
