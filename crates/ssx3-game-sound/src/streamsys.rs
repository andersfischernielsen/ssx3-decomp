//! `src/sound/streamsys.cpp`, native (`docs/plans/single-loop.md`, cluster n20, list
//! `list-n20-sound-streamsys-1`): the front-end module loader and the stream/bank-monitor
//! helpers of the sound area.
//!
//! The objects stay in guest RAM where the register-level sound code still reads them, through
//! the named offsets below (the C++ field names from the reference where known):
//!
//! - `StreamBuffer` (0x84 bytes): `+0` the stream buffer pointer, `+4` an ownership/skip flag,
//!   `+8` the SND stream handle, `+0xc` the base volume byte, `+0x10` the volume-scale pointer,
//!   `+0x14` the file name buffer, `+0x74` a loaded header, `+0x7c` the heap type, `+0x80` the
//!   starvation counter.
//! - `StreamArray`: `+0` the parent, `+4` the buffer count, `+8` the buffer pointer table.
//! - `BankMonitorInstance` (0xb8+ bytes): `+0` the kind (1 voice, 2 stream), `+4` the sound
//!   handle, `+8` the playing flag, `+0x54` the fading flag, `+0x58` a timer, `+0x5c` the
//!   distance, `+0x8c` the audible range, `+0x90` the default gain (`-1.0`), `+0xb0` the
//!   priority (`0x8000`), `+0xb4` the key (`-1`), `+0xb8` the id (`0xffff`).
//! - `SoundManagerRef`: `+0` the created sound manager, `+4` its vtable (`0x483c00`); the
//!   current reference is at `gp + 0x68c`.
//! - `FEModule`: `+0xc` the FE UI object, `+0xb0` the rider preview indices, `+0x1a70` the Bolt
//!   file cache; the `.lit4`/`.sdata` strings are at `0x461278`, `0x461288`, `0x461298`,
//!   `0x4612a8` and the constants `0x46d1d0`, `0x5047f8`.
//!
//! Floats: the doppler pitch (`div.s`, the two total-order compares, `add.s`, `mul.s`), the
//! stream volume product (`mul.s` and `cvt.w.s`, plus `cvt.s.w` of the volume byte and of the
//! remaining time) and the distance square root (`sqrt.s`) use `FpuF32` so every rounding and
//! edge case matches the PS2 FPU. The vectors `FEModule_Load` writes into the UI object are
//! raw words.
//!
//! Scratch: `BankMonitorInstance_UpdateDistance` lends a small stack area below `sp` to a
//! register-level callee for its output record (the same bridge the FE replacements use); no
//! state lives there. The stream and request status records are Rust values here, except the
//! ones a register-level caller passes in.
//!
//! Calls to every other function stay `gcall` by address so the call logs match the old bodies
//! (same-unit calls included); argument registers are passed explicitly where the old body sets
//! them. Not reproduced on purpose: cycle charges, the stack frames and register saves, the
//! dead 11-byte stack copy from `0x461278` in `FEModule_Load` (it is never read; the call gets
//! the original pointer), and the event delivery inside `StreamArray_UpdateAll`'s loop. Kernel
//! services: none (the sound library lock calls stay guest calls).

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest_call;
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    GP_SSX_AUDIO, SOUND_SYS, STREAM_SYS, SsxAudio, read_audio_base, read_volume_at, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::vbase;
use ssx3_game_sys::sndstrm::{
    RequestStatus, StreamStatus, get_request_status_value, get_status_value,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SNDSTRM_GET_REQUEST_STATUS: u32 = 0x003b_7c40;

#[cfg(test)]
const STREAM_BUFFER_GET_STATUS: u32 = 0x002a_a020;
const STREAM_BUFFER_GET_TIME_REMAINING: u32 = 0x002a_a108;

// --- Guest state. -------------------------------------------------------------------------------

/// `FEModule` fields.
const FE_UI_OBJECT: u32 = 0xc;
const FE_RIDER_PREVIEW_INDICES: u32 = 0xb0;
const FE_BOLT_CACHE: u32 = 0x1a70;

/// `gp + 0x2a74`: the progress logger; its handle is at `+0x38`.
const GP_PROGRESS: u32 = 0x2a74;
const PROGRESS_HANDLE: u32 = 0x38;
/// `gp - 0x848`: the blend/engine singleton; `+0x8c`, `+0x88` and `+0x7c` its three pointers.
const GP_ENGINE_BASE: u32 = 0x848;
const ENGINE_F8C: u32 = 0x8c;
const ENGINE_F88: u32 = 0x88;
const ENGINE_F7C: u32 = 0x7c;
/// `gp - 0x854`: the locale/bolt object; `+0x10d8` its method table.
const GP_LOCALE_BASE: u32 = 0x854;
const LOCALE_METHODS: u32 = 0x10d8;
/// Its virtual method table slot (`{ i16 delta; i16; u32 fn }` at `+0x160`).
const LOCALE_METHOD_SLOT: u32 = 0x160;
/// The UI object's +0xa0 source object, its slot at `+0x18`.
const UI_SOURCE: u32 = 0xa0;
const UI_SOURCE_SLOT: u32 = 0x18;
/// The UI object's render vectors at `+0x30` and `+0x40`.
const UI_VECTOR_A: u32 = 0x30;
const UI_VECTOR_B: u32 = 0x40;
const UI_VECTOR_A_ALIAS: u32 = 0x10;

/// The data words `FEModule_Load` references (the 11-byte stack copy is dead).
const FEMODULE_PACKAGE: u32 = 0x0046_1278;
const FEMODULE_ALLOC_TAG_1C: u32 = 0x0046_1288;
const FEMODULE_ALLOC_TAG_14: u32 = 0x0046_1298;
const FEMODULE_ALLOC_TAG_08: u32 = 0x0046_12a8;
const FEMODULE_GRAPH_VALUE: u32 = 0x0046_d1d0;
const FEMODULE_IRRADIANCE_ID: u32 = 0x0050_47f8;

/// `SoundManagerRef` is the audio system's `cSoundSys`: `+0` `pManager` (typed, through the audio
/// system), `+4` the vptr, and the global current reference.
#[cfg(test)]
const REF_MANAGER: u32 = 0x0;
const REF_VTABLE: u32 = 0x4;
const REF_VTABLE_VALUE: u32 = 0x0048_3c00;
const GP_SOUND_MANAGER_REF: u32 = 0x68c;

/// `StreamBuffer` fields.
const SB_BUFFER: u32 = 0x0;
const SB_SKIP_FREE: u32 = 0x4;
const SB_HANDLE: u32 = 0x8;
const SB_VOLUME: u32 = 0xc;
const SB_SCALE_PTR: u32 = 0x10;
const SB_NAME: u32 = 0x14;
const SB_HEADER: u32 = 0x74;
const SB_HEAP: u32 = 0x7c;
const SB_STARVED: u32 = 0x80;

/// `StreamArray` is the audio system's `cStreamSys`: `+0` the parent (the g++ virtual-base
/// pointer to `cBankManager`, a typed word of `ssx3_game_base::vbase`), `+4` `mNumStreams` and
/// `+8` `mStreamInstance` (typed, through the audio system).
const SA_PARENT: u32 = 0x0;
#[cfg(test)]
const SA_COUNT: u32 = 0x4;
#[cfg(test)]
const SA_BUFFERS: u32 = 0x8;

/// `BankMonitorInstance` fields.
#[cfg(test)]
const BMI_KIND: u32 = 0x0;
#[cfg(test)]
const BMI_HANDLE: u32 = 0x4;
#[cfg(test)]
const BMI_PLAYING: u32 = 0x8;
#[cfg(test)]
const BMI_FADING: u32 = 0x54;
#[cfg(test)]
const BMI_RANGE: u32 = 0x8c;
const BMI_DEFAULT_GAIN_BITS: u32 = 0xbf80_0000;
const BMI_FADE_TICKS: u32 = 0x19;
const LISTENER_METHODS: u32 = 0x8d8;

/// The handle of the request that is playing, in a stream status record (`SndStreamStatus`).
const STATUS_REQUEST: u32 = 0x4;
/// `RequestStatus::state`: a request that is not in use, one that waits for its turn, the one
/// that is playing, and one the driver no longer knows.
pub(crate) const STATE_INACTIVE: u32 = 0;
pub(crate) const STATE_QUEUED: u32 = 1;
pub(crate) const STATE_PLAYING: u32 = 2;
pub(crate) const STATE_UNKNOWN: u32 = 3;

/// `.lit4` words the doppler pitch reads around `gp`.
const GP_DOPPLER_LOWER: u32 = 0x4560;
const GP_DOPPLER_UPPER: u32 = 0x455c;
const GP_DOPPLER_SCALE: u32 = 0x4558;
const DOPPLER_BIAS: FpuF32 = FpuF32(0x45fa_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

/// A guest call whose callee answers in `f0` as a float (the call is still a `gcall` by address).
fn gcall_f(c: &mut Cpu, target: u32, a: impl AsRef<[u32]>) -> R<FpuF32> {
    gcall(c, target, a)?;
    Ok(FpuF32(c.f[0]))
}

/// Restores the caller's return address when the body completed; an unwound callee leaves the
/// machine as it is.
fn finish(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn finish_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn finish_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `cStreamSys::mNumStreams` of the stream array.
fn stream_count(c: &mut Cpu, array: u32) -> i32 {
    read_audio_base(c, array, STREAM_SYS, |a| a.stream_num_streams)
}

/// `cStreamSys::mStreamInstance`: the stream array's buffer table.
fn stream_table(c: &mut Cpu, array: u32) -> u32 {
    read_audio_base(c, array, STREAM_SYS, |a| a.stream_instance)
}

/// `cSoundSys::pManager` of the sound system at `sound_sys`.
fn sound_manager(c: &mut Cpu, sound_sys: u32) -> u32 {
    read_audio_base(c, sound_sys, SOUND_SYS, |a| a.sound_sys_manager)
}

/// A 32-bit-indexed slot of a `StreamArray`'s buffer table.
fn stream_array_slot(c: &mut Cpu, array: u32, index: u32) -> u32 {
    let base = stream_table(c, array);
    base.wrapping_add(index.wrapping_shl(2))
}

// --- FEModule_Load. -----------------------------------------------------------------------------

/// `void FEModule_Load(FEModule *module)` (0x001a1ec0): logs progress, initializes the bolt,
/// locale, UI and audio subsystems, writes the two UI render vectors and loads the module's
/// animation data and file cache. No branches; every call is a `gcall` and the `f12` constants
/// are the old body's `mtc1`s.
pub fn femodule_load(c: &mut Cpu, module: u32, gp: u32) -> R<u32> {
    c.f[12] = 0x4060_0000;
    let progress = rd32(c, gp.wrapping_add(GP_PROGRESS));
    ssx3_game_bx::appman::call_app_load_progress_init(
        c,
        progress.wrapping_add(PROGRESS_HANDLE),
        c.f[12],
    )?;

    c.f[12] = 0x41a0_0000;
    let progress = rd32(c, gp.wrapping_add(GP_PROGRESS));
    ssx3_game_bx::appman::call_app_load_progress_set_target(
        c,
        progress.wrapping_add(PROGRESS_HANDLE),
        c.f[12],
    )?;

    let _library = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 9)?;
    ssx3_game_be::belibrary_4::call_bolts_load_global_db(c)?;
    ssx3_game_be::belibrary_4::call_be_bolt_int_restore_all_equip_flags_2(c)?;
    let engine = rd32(c, gp.wrapping_sub(GP_ENGINE_BASE));
    let fec = rd32(c, engine.wrapping_add(ENGINE_F8C));
    ssx3_game_util::locale::call_load_fe_tables(c, fec)?;

    c.f[12] = 0x4248_0000;
    let progress = rd32(c, gp.wrapping_add(GP_PROGRESS));
    ssx3_game_bx::appman::call_app_load_progress_set_target(
        c,
        progress.wrapping_add(PROGRESS_HANDLE),
        c.f[12],
    )?;
    let locale = rd32(c, gp.wrapping_sub(GP_LOCALE_BASE));
    let locale_methods = rd32(c, locale.wrapping_add(LOCALE_METHODS));
    let locale_delta = c.lh(locale_methods.wrapping_add(LOCALE_METHOD_SLOT)) as u32;
    let locale_method = rd32(c, locale_methods.wrapping_add(LOCALE_METHOD_SLOT + 4));
    gcall(
        c,
        locale_method,
        [locale.wrapping_add(locale_delta), 0, locale],
    )?;

    let ui_owner = rd32(c, module.wrapping_add(FE_UI_OBJECT));
    ssx3_game_ui::uiengine::call_ui_engine_load_package(c, ui_owner, FEMODULE_PACKAGE)?;

    c.f[12] = 0x4296_0000;
    let progress = rd32(c, gp.wrapping_add(GP_PROGRESS));
    ssx3_game_bx::appman::call_app_load_progress_set_target(
        c,
        progress.wrapping_add(PROGRESS_HANDLE),
        c.f[12],
    )?;
    ssx3_game_fe::fereal::call_fe_module_load_anim_data_2_a(c)?;
    ssx3_game_fe::festates_6::call_bolt_cache_init_a(c, module.wrapping_add(FE_BOLT_CACHE))?;
    ssx3_game_fe::festatesmisc::call_set_rider_preview_indices_a(
        c,
        module.wrapping_add(FE_RIDER_PREVIEW_INDICES),
    )?;

    // The two 16-byte render vectors (the old stack scratch is dead: the stores go straight to
    // the UI object in the same order).
    let engine = rd32(c, gp.wrapping_sub(GP_ENGINE_BASE));
    let ui = rd32(c, engine.wrapping_add(ENGINE_F7C));
    let ui_alias = ui.wrapping_add(UI_VECTOR_A_ALIAS);
    wr32(c, ui.wrapping_add(UI_VECTOR_A), 0);
    wr32(c, ui.wrapping_add(UI_VECTOR_A + 4), 0);
    wr32(c, ui.wrapping_add(UI_VECTOR_A + 8), 0xc343_0000);
    wr32(c, ui.wrapping_add(UI_VECTOR_A + 0xc), 0);
    wr32(c, ui.wrapping_add(UI_VECTOR_B), 0);
    wr32(c, ui.wrapping_add(UI_VECTOR_B + 4), 0x3f80_0000);
    wr32(c, ui.wrapping_add(UI_VECTOR_B + 8), 0);
    wr32(c, ui.wrapping_add(UI_VECTOR_B + 0xc), 0x3f80_0000);
    let source = rd32(c, ui.wrapping_add(UI_SOURCE));
    let source_delta = c.lh(source.wrapping_add(UI_SOURCE_SLOT)) as u32;
    let source_method = rd32(c, source.wrapping_add(UI_SOURCE_SLOT + 4));
    gcall(
        c,
        source_method,
        [ui_alias.wrapping_add(source_delta), source, ui_alias],
    )?;

    c.f[12] = 0x42c6_0000;
    let progress = rd32(c, gp.wrapping_add(GP_PROGRESS));
    ssx3_game_bx::appman::call_app_load_progress_set_target(
        c,
        progress.wrapping_add(PROGRESS_HANDLE),
        c.f[12],
    )?;

    let object =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x1c, FEMODULE_ALLOC_TAG_1C, 0, 0)?;
    let owner = rd32(c, module.wrapping_add(FE_UI_OBJECT));
    wr8(c, object.wrapping_add(4), 0);
    wr32(c, object.wrapping_add(8), FEMODULE_GRAPH_VALUE);
    wr32(c, object.wrapping_add(0x18), 0);
    wr32(c, object.wrapping_add(0xc), 0);
    wr32(c, object.wrapping_add(0x10), 0);
    wr32(c, object.wrapping_add(0x14), 0);
    wr32(c, owner.wrapping_add(FE_UI_OBJECT), object);

    let custom =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x14, FEMODULE_ALLOC_TAG_14, 0, 0)?;
    let owner = rd32(c, module.wrapping_add(FE_UI_OBJECT));
    let custom = ssx3_game_fe::fereal_custom::call_feui_custom_ctor_a(c, custom, owner)?;
    let owner = rd32(c, module.wrapping_add(FE_UI_OBJECT));
    wr32(c, owner, custom);

    let sound =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x8, FEMODULE_ALLOC_TAG_08, 0, 0)?;
    let sound = ssx3_game_fe::fereal::call_feui_sound_ctor_a(c, sound)?;
    let owner = rd32(c, module.wrapping_add(FE_UI_OBJECT));
    let engine = rd32(c, gp.wrapping_sub(GP_ENGINE_BASE));
    wr32(c, owner.wrapping_add(0x14), sound);
    let value = rd32(c, engine.wrapping_add(ENGINE_F8C));
    let owner = rd32(c, module.wrapping_add(FE_UI_OBJECT));
    wr32(c, owner.wrapping_add(0x10), value);
    let value = rd32(c, engine.wrapping_add(ENGINE_F88));
    let owner = rd32(c, module.wrapping_add(FE_UI_OBJECT));
    wr32(c, owner.wrapping_add(8), value);

    ssx3_game_render::irradiance::call_irradiance_load(c, FEMODULE_IRRADIANCE_ID)?;
    let audio = crate::asyncsys::call_ssx_audio_system_get_instance(c)?;
    crate::audio_config::call_load_front_end_audio(c, audio)
}

// --- StreamBuffer lifetime and file. ------------------------------------------------------------

/// `void StreamBuffer_dtor(StreamBuffer *this, int flags)` (0x002a9df0): closes the SND stream,
/// frees the stream buffer when the skip flag (`+4`) is clear, frees the header (`+0x74`), and
/// deletes the object when `flags & 1`.
pub fn stream_buffer_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    if rd32(c, this.wrapping_add(SB_BUFFER)) != 0 {
        let handle = rd32(c, this.wrapping_add(SB_HANDLE));
        ssx3_game_sys::sndstrm::call_adapt_close(c, handle)?;
        if rd32(c, this.wrapping_add(SB_SKIP_FREE)) == 0 {
            let buffer = rd32(c, this.wrapping_add(SB_BUFFER));
            if buffer != 0 {
                ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
            }
        }
    }
    let header = rd32(c, this.wrapping_add(SB_HEADER));
    if header != 0 {
        ssx3_game_mem::block_alloc::call_free(c, header)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void StreamBuffer_SetFile(StreamBuffer *buf, const char *name)` (0x002a9e78): when the file
/// exists, copies its name into the buffer, loads its big header and stores the result at
/// `+0x74`.
pub fn stream_buffer_set_file(c: &mut Cpu, buf: u32, name: u32) -> R<()> {
    let exists = ssx3_game_sys::eafile::call_adapt_path_exists(c, name)?;
    if exists == 0 {
        return Ok(());
    }
    let path = buf.wrapping_add(SB_NAME);
    ssx3_game_libc::mem::call_strcpy(c, path, name)?;
    let heap = rd32(c, buf.wrapping_add(SB_HEAP));
    let header = ssx3_game_sys::eafile::call_adapt_load_big_header_ex(c, path, heap)?;
    wr32(c, buf.wrapping_add(SB_HEADER), header);
    Ok(())
}

/// `void StreamBuffer_SetBaseVolume(StreamBuffer *b, u8 volume)` (0x002a9f30): stores the byte
/// at `+0xc`.
pub fn stream_buffer_set_base_volume(c: &mut Cpu, buf: u32, volume: u32) {
    wr8(c, buf.wrapping_add(SB_VOLUME), volume);
}

/// `int StreamBuffer_GetState(StreamBuffer *b)` (0x002aa428): how many requests the buffer's
/// stream holds, 0 for an unknown stream.
pub fn stream_buffer_get_state(c: &mut Cpu, this: u32) -> R<u32> {
    Ok(stream_buffer_get_status_value(c, this)?.state)
}

// --- StreamArray slots. -------------------------------------------------------------------------

/// `void *StreamArray_GetStream(StreamArray *a, int i)` (0x002ab188): `a->streams[i]`.
pub fn stream_array_get_stream(c: &mut Cpu, array: u32, index: u32) -> u32 {
    let slot = stream_array_slot(c, array, index);
    rd32(c, slot)
}

/// `int StreamArray_GetStreamHandle(StreamArray *a, int i)` (0x002ab128): the SND stream handle
/// of slot `i`, or `-1` when the slot is empty.
pub fn stream_array_get_stream_handle(c: &mut Cpu, array: u32, index: u32) -> u32 {
    let slot = stream_array_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream == 0 {
        u32::MAX
    } else {
        rd32(c, stream.wrapping_add(SB_HANDLE))
    }
}

/// `void StreamArray_SetVolumeScalePtr(StreamArray *a, int i, float *p)` (0x002ab0d0):
/// `streams[i]->volumeScalePtr = p`, or nothing when the slot is empty.
pub fn stream_array_set_volume_scale_ptr(c: &mut Cpu, array: u32, index: u32, p: u32) {
    let slot = stream_array_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream != 0 {
        wr32(c, stream.wrapping_add(SB_SCALE_PTR), p);
    }
}

/// `void StreamArray_SetStreamFile(StreamArray *a, int i, const char *file)` (0x002aab98): the
/// setter of slot `i`, when the slot is not empty.
pub fn stream_array_set_stream_file(c: &mut Cpu, array: u32, index: u32, file: u32) -> R<()> {
    let slot = stream_array_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream != 0 {
        call_stream_buffer_set_file(c, stream, file)?;
    }
    Ok(())
}

/// `void StreamArray_DestroyStream(StreamArray *self, int i)` (0x002aabd0): destroys the stream
/// buffer of slot `i` with flags 3 and clears the slot.
pub fn stream_array_destroy_stream(c: &mut Cpu, array: u32, index: u32) -> R<()> {
    let off = index.wrapping_shl(2);
    let before = stream_table(c, array);
    let stream = rd32(c, before.wrapping_add(off));
    if stream != 0 {
        call_stream_buffer_dtor(c, stream, 3)?;
    }
    // The old body reloads the table pointer after the destructor.
    let after = stream_table(c, array);
    wr32(c, after.wrapping_add(off), 0);
    Ok(())
}

/// `void *StreamArray_CreateStream(StreamArray *self, int idx, int heap, int extra)`
/// (0x002aa7f0): allocates 0x84 bytes named `0x483228`, constructs a `StreamBuffer` with the
/// array's parent (`+0`), stores it in slot `idx`, and returns it.
pub fn stream_array_create_stream(
    c: &mut Cpu,
    array: u32,
    idx: u32,
    heap: u32,
    extra: u32,
) -> R<u32> {
    let slot = stream_array_slot(c, array, idx);
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x84, 0x0048_3228, heap, 0)?;
    let parent = vbase(c, array.wrapping_add(SA_PARENT));
    let stream = crate::streamsys_2::call_stream_buffer_ctor(
        c,
        object,
        parent.wrapping_add(0x1d8),
        heap,
        extra,
    )?;
    wr32(c, slot, stream);
    Ok(stream)
}

/// `void StreamArray_UpdateAll(StreamArray *self)` (0x002aac28): updates the volume of every
/// non-null stream buffer, re-reading the count and the buffer table after each call (the old
/// loop reloads them) and without event delivery.
pub fn stream_array_update_all(c: &mut Cpu, array: u32) -> R<()> {
    let mut count = stream_count(c, array);
    if count <= 0 {
        return Ok(());
    }
    let mut base = stream_table(c, array);
    let mut i: i32 = 0;
    loop {
        let slot = base.wrapping_add((i as u32).wrapping_shl(2));
        let buffer = rd32(c, slot);
        if buffer != 0 {
            call_stream_buffer_update_volume(c, buffer)?;
        }
        count = stream_count(c, array);
        i = i.wrapping_add(1);
        if i >= count {
            break;
        }
        base = stream_table(c, array);
    }
    Ok(())
}

/// `int StreamArray_GetState(StreamArray *self, int i)` (0x002aae08): the play state of slot
/// `i`, or 0 when the slot is empty.
pub fn stream_array_get_state(c: &mut Cpu, array: u32, index: u32) -> R<u32> {
    let slot = stream_array_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(0);
    }
    call_stream_buffer_get_state(c, stream)
}

/// `float StreamArray_GetTimeRemaining(StreamArray *self, int i)` (0x002aae78): the remaining
/// time of slot `i`, or 0.0 for a negative index or an empty slot.
pub fn stream_array_get_time_remaining(c: &mut Cpu, array: u32, index: u64) -> R<FpuF32> {
    if (index as i64) < 0 {
        return Ok(FpuF32::ZERO);
    }
    let slot = stream_array_slot(c, array, index as u32);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(FpuF32::ZERO);
    }
    gcall_f(c, STREAM_BUFFER_GET_TIME_REMAINING, [stream])
}

/// `bool StreamArray_IsPlaying(StreamArray *self, int i)` (0x002ab028): whether slot `i` holds a
/// buffer that is playing; false for an empty slot.
pub fn stream_array_is_playing(c: &mut Cpu, array: u32, index: u32) -> R<u32> {
    let slot = stream_array_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(0);
    }
    call_stream_buffer_is_playing(c, stream)
}

// --- StreamBuffer status / volume. --------------------------------------------------------------

/// `int StreamBuffer_GetStatus(StreamBuffer *self, SndStreamStatus *out)` (0x002aa020):
/// `SNDSTRM_GetStatus(self->stream, out)` under the sound lock; returns its result.
pub fn stream_buffer_get_status(c: &mut Cpu, this: u32, out: u32) -> R<u32> {
    with_stream(c, this, |c, handle| {
        ssx3_game_sys::sndstrm::call_adapt_get_status(c, handle, out)
    })
}

/// [`stream_buffer_get_status`] for typed callers: the record comes back by value.
pub(crate) fn stream_buffer_get_status_value(c: &mut Cpu, this: u32) -> R<StreamStatus> {
    with_stream(c, this, locked_stream_status)
}

/// [`get_status_value`] just before `SND_Unlock`: see [`locked_request_status`].
fn locked_stream_status(c: &mut Cpu, stream: u32) -> R<StreamStatus> {
    let status = get_status_value(c, stream)?;
    c.g[V0][0] = sx(status.code);
    Ok(status)
}

/// [`get_request_status_value`] just before `SND_Unlock`. The game still has the code in `v0` when
/// it calls that, and it may leave `v0` alone.
pub(crate) fn locked_request_status(c: &mut Cpu, request: u32) -> R<RequestStatus> {
    let status = get_request_status_value(c, request)?;
    c.g[V0][0] = sx(status.code);
    Ok(status)
}

/// Ask the driver about the buffer's stream under the sound lock. The handle is read once the
/// lock is held.
fn with_stream<T>(c: &mut Cpu, this: u32, ask: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let handle = rd32(c, this.wrapping_add(SB_HANDLE));
    let answer = ask(c, handle)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(answer)
}

/// [`stream_buffer_get_request_status`] for typed callers, who never pass a stream record: the
/// state of the request the buffer's stream is playing.
pub(crate) fn stream_buffer_get_request_status_value(c: &mut Cpu, this: u32) -> R<RequestStatus> {
    with_current_request(c, this, None, locked_request_status)
}

/// `int StreamBuffer_GetRequestStatus(StreamBuffer *self, SndRequestStatus *out,
/// SndStreamStatus *stream)` (0x002aa068): the status of the request the buffer's stream is
/// playing, and the stream's own status when `stream` is not null (tested as a whole register).
/// Returns what `SNDSTRM_GetRequestStatus` answers.
pub fn stream_buffer_get_request_status(c: &mut Cpu, this: u32, out: u64, stream: u64) -> R<u64> {
    let stream = (stream != 0).then_some(stream as u32);
    with_current_request(c, this, stream, |c, request| {
        guest_call::call_words(c, SNDSTRM_GET_REQUEST_STATUS, &[sx(request), out])
    })
}

/// Ask the driver about the request the buffer's stream is playing. The stream is asked for its
/// request under one hold of the sound lock and the request about itself under a second one. A
/// caller's `stream` record gets the stream's status, and the request is read back from it under
/// the second hold.
fn with_current_request<T>(
    c: &mut Cpu,
    this: u32,
    stream: Option<u32>,
    ask: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    let request = match stream {
        Some(record) => {
            call_stream_buffer_get_status(c, this, record)?;
            ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
            rd32(c, record.wrapping_add(STATUS_REQUEST))
        }
        None => {
            let status = stream_buffer_get_status_value(c, this)?;
            ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
            status.request_handle
        }
    };
    let answer = ask(c, request)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(answer)
}

/// `bool StreamBuffer_IsPlaying(StreamBuffer *self)` (0x002aa1b8): whether the current request
/// state is 2 (playing).
pub fn stream_buffer_is_playing(c: &mut Cpu, this: u32) -> R<bool> {
    Ok(stream_buffer_get_request_status_value(c, this)?.state == STATE_PLAYING)
}

/// `float StreamBuffer_GetTimeRemaining(StreamBuffer *self)` (0x002aa108): the current
/// request's remaining milliseconds while it is playing, else 0.0.
pub fn stream_buffer_get_time_remaining(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let request = stream_buffer_get_request_status_value(c, this)?;
    Ok(if request.state == STATE_PLAYING {
        FpuF32::from_i32(request.remaining_ms as i32)
    } else {
        FpuF32::ZERO
    })
}

/// `void StreamBuffer_UpdateVolume(StreamBuffer *sb)` (0x002a9f80): stops a stream that starved
/// for more than two frame-rate frames (and clears the counter); otherwise, with a volume
/// scale, sets its volume to `volume byte * scale` clamped to 0..127 under the sound lock.
pub fn stream_buffer_update_volume(c: &mut Cpu, sb: u32) -> R<()> {
    let rate = crate::asyncsys::call_audio_get_frame_rate(c)?;
    let starved = rd32(c, sb.wrapping_add(SB_STARVED));
    let limit = rate.wrapping_shl(1) as i32;
    if limit < starved as i32 {
        crate::streamsys_2::call_stream_buffer_stop(c, sb)?;
        wr32(c, sb.wrapping_add(SB_STARVED), 0);
        return Ok(());
    }
    let scale_ptr = rd32(c, sb.wrapping_add(SB_SCALE_PTR));
    if scale_ptr == 0 {
        return Ok(());
    }
    let volume = c.lb(sb.wrapping_add(SB_VOLUME)) as i32;
    let scale = FpuF32(applied_gain_bits(c, scale_ptr));
    let product = FpuF32::from_i32(volume) * scale;
    let mut clamped: i64 = product.to_i32() as i64;
    if !(clamped < 128) {
        clamped = 127;
    }
    if !(-1 < clamped) {
        clamped = 0;
    }
    let clamped = clamped as u32;
    ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
    let handle = rd32(c, sb.wrapping_add(SB_HANDLE));
    ssx3_game_sys::sndstrm::call_adapt_set_volume(c, handle, clamped)?;
    ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
    Ok(())
}

/// `audio + 0x62bc`: the audio system's 11 `mSoundVolume` records (0x10 bytes each).
const SOUND_VOLUMES: u32 = 0x62bc;
const SOUND_VOLUME_COUNT: u32 = 11;
/// `SoundVolume::appliedVolume`, the gain `GetCurrAppliedVolumePtr` hands out.
const APPLIED_VOLUME: u32 = 0xc;

/// The gain word at `ptr`, a volume control handed out by address: `&mSoundVolume[i]
/// .appliedVolume` of the live audio system (the typed record), else (another word, or an audio
/// system not typed yet) a window on the word, as the old `lw`.
pub(crate) fn applied_gain_bits(c: &mut Cpu, ptr: u32) -> u32 {
    let record = ptr.wrapping_sub(APPLIED_VOLUME);
    let gp = c.g[GP][0] as u32;
    let audio = c.bus.read32(gp.wrapping_add(GP_SSX_AUDIO as u32));
    let rel = record.wrapping_sub(audio.wrapping_add(SOUND_VOLUMES));
    let size = SsxAudio::SOUND_VOLUME_SIZE;
    if audio != 0
        && rel < SOUND_VOLUME_COUNT * size
        && rel.is_multiple_of(size)
        && c.live_object::<SsxAudio>(audio).is_some()
    {
        return read_volume_at(c, record, |v| v.applied_volume.to_bits());
    }
    c.peek_at(&[ptr], |c| rd32(c, ptr))
}

// --- BankMonitorInstance. -----------------------------------------------------------------------

/// `void BankMonitorInstance_ctor(BankMonitorInstance *this)` (0x002ab9e0): the default
/// distance/gain sentinels, priority 0x8000, key -1, id 0xffff, kind/fading/timer 0.
pub fn bank_monitor_instance_ctor(c: &mut Cpu, this: u32) -> u32 {
    let inst = c.object::<BankMonitorInstance>(this);
    inst.sent_pitch = 0x8000;
    inst.gain = BMI_DEFAULT_GAIN_BITS;
    inst.sent_volume = u32::MAX;
    inst.sent_pan = 0xffff_8ad0;
    inst.kind = 0;
    inst.fading = 0;
    inst.locked = 0;
    this
}

/// `void BankMonitorInstance_dtor(BankMonitorInstance *this, int flags)` (0x002aba18): deletes
/// the instance when bit 0 of `flags` is set.
pub fn bank_monitor_instance_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `float BankMonitor_CalcDopplerPitch(float ratio, float unused)` (0x002abca0): clamps
/// `f12 / f13` to `[lower, upper]` (the `.lit4` words around `gp`) and returns
/// `(clamped + 8000.0) * scale`.
pub fn bank_monitor_calc_doppler_pitch(
    ratio: FpuF32,
    denom: FpuF32,
    lower: FpuF32,
    upper: FpuF32,
    scale: FpuF32,
) -> FpuF32 {
    let divided = ratio.div(denom);
    let clamped = if divided.lt(lower) {
        lower
    } else if upper.lt(divided) {
        upper
    } else {
        divided
    };
    (clamped + DOPPLER_BIAS) * scale
}

/// `void BankMonitorInstance_Reset(BankMonitorInstance *self)` (0x002abb38): fades the
/// instance out, then clears its state to the constructor sentinels.
pub fn bank_monitor_instance_reset(c: &mut Cpu, this: u32) -> R<()> {
    call_bank_monitor_instance_fade_out(c, this)?;
    let inst = c.object::<BankMonitorInstance>(this);
    inst.sent_pitch = 0x8000;
    inst.sent_pan = 0xffff;
    inst.sent_volume = u32::MAX;
    inst.kind = 0;
    inst.fading = 0;
    inst.locked = 0;
    Ok(())
}

/// `void BankMonitorInstance_FadeOut(BankMonitorInstance *self)` (0x002ac180): once only (the
/// `+0x54` flag), clears playing and fades the instance's voice (kind 1: `SND_FadeVolume`) or
/// stream (kind 2: `SNDMIDI_FadeVolume`) to `-1` over `0x19` ticks under the sound lock.
pub fn bank_monitor_instance_fade_out(c: &mut Cpu, this: u32) -> R<()> {
    if c.read_object::<BankMonitorInstance, _>(this, |i| i.fading) != 0 {
        return Ok(());
    }
    let kind = c.read_object::<BankMonitorInstance, _>(this, |i| i.kind);
    let inst = c.object::<BankMonitorInstance>(this);
    inst.playing = 0;
    inst.fading = 1;
    match kind {
        1 => {
            ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
            let handle = c.read_object::<BankMonitorInstance, _>(this, |i| i.handle);
            ssx3_game_sys::snd::call_fade_volume(c, handle, BMI_FADE_TICKS, u32::MAX)?;
            ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
        }
        2 => {
            ssx3_game_fe::audio_lock_support::call_lock_adapter(c)?;
            let handle = c.read_object::<BankMonitorInstance, _>(this, |i| i.handle);
            ssx3_game_sys::ealib::call_adapt_midi_fade_volume(c, handle, BMI_FADE_TICKS, u32::MAX)?;
            ssx3_game_fe::audio_lock_support::call_unlock_adapter(c)?;
        }
        _ => {}
    }
    Ok(())
}

/// `bool BankMonitorInstance_UpdateRange(BankMonitorInstance *this, float dist)`
/// (0x002ac7f0): without a range always 1; when playing 1 inside the range else fade out and
/// 0; when stopped 1 inside the range after playing, else 0.
pub fn bank_monitor_instance_update_range(
    c: &mut Cpu,
    this: u32,
    play_stack: u32,
    dist: FpuF32,
) -> R<u32> {
    let range = FpuF32(c.read_object::<BankMonitorInstance, _>(this, |i| i.range));
    if range.eq_s(FpuF32::ZERO) {
        return Ok(1);
    }
    let playing = c.read_object::<BankMonitorInstance, _>(this, |i| i.playing);
    if playing != 0 {
        if range.lt(dist) {
            call_bank_monitor_instance_fade_out(c, this)?;
            Ok(0)
        } else {
            Ok(1)
        }
    } else if dist.lt(range) {
        crate::streamsys_2::call_bank_monitor_instance_play(c, this, play_stack)?;
        Ok(1)
    } else {
        Ok(0)
    }
}

/// `void BankMonitorInstance::UpdateDistance(Listener *l)` (0x002abd48): asks the listener's
/// method table (`l + 0x8d8`, slot at `+0x30`) for the squared distance (`this`, scratch,
/// listener passed as the method's later arguments), takes its square root and stores it at
/// `this + 0x5c`.
pub fn bank_monitor_instance_update_distance(c: &mut Cpu, this: u32, listener: u32) -> R<()> {
    let methods = rd32(c, listener.wrapping_add(LISTENER_METHODS));
    let delta = c.lh(methods.wrapping_add(0x30)) as u32;
    let method = rd32(c, methods.wrapping_add(0x34));
    let receiver = listener.wrapping_add(delta);
    // The scratch the listener method is given the address of (the old frame's size).
    scratch::lend(c, 0x40, |c, scratch| -> R<()> {
        gcall(c, method, [receiver, this, scratch, listener])?;
        let distance = FpuF32(c.f[0]).sqrt();
        c.f[0] = distance.0;
        c.object::<BankMonitorInstance>(this).distance = distance.0;
        Ok(())
    })
}

// --- SoundManagerRef. ---------------------------------------------------------------------------

/// `SoundManagerRef *SoundManagerRef_ctor(SoundManagerRef *self, void *arg)`
/// (0x002ade88): installs the reference vtable and the global current reference, creates the
/// sound manager, stores it at `+0` and calls its virtual method (`vtable + 8`) with `arg`.
pub fn sound_manager_ref_ctor(c: &mut Cpu, this: u32, arg1: u32, gp: u32) -> R<u32> {
    wr32(c, this.wrapping_add(REF_VTABLE), REF_VTABLE_VALUE);
    wr32(c, gp.wrapping_add(GP_SOUND_MANAGER_REF), this);
    let manager = crate::soundsys_8::call_ps2_sound_manager_create(c)?;
    with_audio_base(c, this, SOUND_SYS, |a| a.sound_sys_manager = manager);
    let methods = rd32(c, manager);
    let delta = c.lh(methods.wrapping_add(8)) as u32;
    let method = rd32(c, methods.wrapping_add(0xc));
    let receiver = manager.wrapping_add(delta);
    gcall(c, method, [receiver, arg1, method])?;
    Ok(this)
}

/// `void SoundManagerRef_dtor(SoundManagerRef *self, int flags)` (0x002adee8): resets the
/// vtable, calls the referenced manager's virtual destructor (`vtable + 0x18`) with the flags,
/// deletes the manager, clears the global reference and deletes the reference when `flags & 1`.
pub fn sound_manager_ref_dtor(c: &mut Cpu, this: u32, flags: u64, gp: u32) -> R<()> {
    wr32(c, this.wrapping_add(REF_VTABLE), REF_VTABLE_VALUE);
    let manager = sound_manager(c, this);
    let methods = rd32(c, manager);
    let delta = c.lh(methods.wrapping_add(0x18)) as u32;
    let method = rd32(c, methods.wrapping_add(0x1c));
    let receiver = manager.wrapping_add(delta);
    let low_flags = flags as u32;
    gcall(c, method, [receiver, low_flags, manager])?;
    ssx3_game_mem::delete::call_builtin_delete_a(c, manager)?;
    let delete_self = flags & 1;
    wr32(c, gp.wrapping_add(GP_SOUND_MANAGER_REF), 0);
    if delete_self != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void SoundRequest_SetBankSample(SoundRequest *r, int bank, int sample)` (0x002abce8):
/// stores `sample` at `+0x10` and `bank` at `+0xc` (in the old order).
pub fn sound_request_set_bank_sample(c: &mut Cpu, request: u32, bank: u32, sample: u32) {
    let inst = c.object::<BankMonitorInstance>(request);
    inst.sample = sample;
    inst.bank = bank;
}

// --- Register adapters (the override table). ----------------------------------------------------

fn a_femodule_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let module = arg(c, 0);
    let gp = c.g[GP][0] as u32;
    let r = femodule_load(c, module, gp);
    finish_u32(c, ra, r);
}

fn a_stream_buffer_dtor(c: &mut Cpu) {
    adapt(c, e_stream_buffer_dtor)
}

fn e_stream_buffer_dtor(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_set_file(c: &mut Cpu) {
    adapt(c, e_stream_buffer_set_file)
}

fn e_stream_buffer_set_file(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_set_file(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_set_base_volume(c: &mut Cpu) {
    adapt(c, e_stream_buffer_set_base_volume)
}

fn e_stream_buffer_set_base_volume(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_set_base_volume(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_stream_buffer_get_state(c: &mut Cpu) {
    adapt(c, e_stream_buffer_get_state)
}

fn e_stream_buffer_get_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_buffer_get_state(c, a.w(0))?))
}

fn a_stream_array_create_stream(c: &mut Cpu) {
    adapt(c, e_stream_array_create_stream)
}

fn e_stream_array_create_stream(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_array_create_stream(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_stream_array_set_stream_file(c: &mut Cpu) {
    adapt(c, e_stream_array_set_stream_file)
}

fn e_stream_array_set_stream_file(c: &mut Cpu, a: &Args) -> Done {
    stream_array_set_stream_file(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_stream_array_destroy_stream(c: &mut Cpu) {
    adapt(c, e_stream_array_destroy_stream)
}

fn e_stream_array_destroy_stream(c: &mut Cpu, a: &Args) -> Done {
    stream_array_destroy_stream(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_stream_array_set_volume_scale_ptr(c: &mut Cpu) {
    adapt(c, e_stream_array_set_volume_scale_ptr)
}

fn e_stream_array_set_volume_scale_ptr(c: &mut Cpu, a: &Args) -> Done {
    stream_array_set_volume_scale_ptr(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_stream_array_get_stream_handle(c: &mut Cpu) {
    adapt(c, e_stream_array_get_stream_handle)
}

fn e_stream_array_get_stream_handle(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_array_get_stream_handle(c, a.w(0), a.w(1))))
}

fn a_stream_array_get_stream(c: &mut Cpu) {
    adapt(c, e_stream_array_get_stream)
}

fn e_stream_array_get_stream(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_array_get_stream(c, a.w(0), a.w(1))))
}

fn a_bank_monitor_instance_ctor(c: &mut Cpu) {
    let this = arg64(c, 0);
    let _ = bank_monitor_instance_ctor(c, this as u32);
    // The old body returns its whole incoming a0 register.
    c.g[V0][0] = this;
    c.f[0] = BMI_DEFAULT_GAIN_BITS;
    ret(c);
}

fn a_bank_monitor_instance_dtor(c: &mut Cpu) {
    adapt(c, e_bank_monitor_instance_dtor)
}

fn e_bank_monitor_instance_dtor(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_instance_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_bank_monitor_calc_doppler_pitch(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    let lower = FpuF32(rd32(c, gp.wrapping_sub(GP_DOPPLER_LOWER)));
    let upper = FpuF32(rd32(c, gp.wrapping_sub(GP_DOPPLER_UPPER)));
    let scale = FpuF32(rd32(c, gp.wrapping_sub(GP_DOPPLER_SCALE)));
    let ratio = farg(c, 0);
    let denom = farg(c, 1);
    let result = bank_monitor_calc_doppler_pitch(ratio, denom, lower, upper, scale);
    c.f[0] = result.0;
    ret(c);
}

fn a_sound_request_set_bank_sample(c: &mut Cpu) {
    adapt(c, e_sound_request_set_bank_sample)
}

fn e_sound_request_set_bank_sample(c: &mut Cpu, a: &Args) -> Done {
    sound_request_set_bank_sample(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_sound_manager_ref_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let arg1 = arg(c, 1);
    let gp = c.g[GP][0] as u32;
    if sound_manager_ref_ctor(c, a0 as u32, arg1, gp).is_ok() {
        c.g[V0][0] = a0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_sound_manager_ref_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let gp = c.g[GP][0] as u32;
    let r = sound_manager_ref_dtor(c, arg(c, 0), arg64(c, 1), gp);
    finish(c, ra, r);
}

fn a_bank_monitor_instance_update_range(c: &mut Cpu) {
    adapt(c, e_bank_monitor_instance_update_range)
}

fn e_bank_monitor_instance_update_range(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_monitor_instance_update_range(
        c,
        a.w(0),
        a.w(1),
        a.f(0),
    )?))
}

fn a_stream_buffer_update_volume(c: &mut Cpu) {
    adapt(c, e_stream_buffer_update_volume)
}

fn e_stream_buffer_update_volume(c: &mut Cpu, a: &Args) -> Done {
    stream_buffer_update_volume(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_get_status(c: &mut Cpu) {
    adapt(c, e_stream_buffer_get_status)
}

fn e_stream_buffer_get_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_buffer_get_status(c, a.w(0), a.w(1))?))
}

fn a_stream_array_update_all(c: &mut Cpu) {
    adapt(c, e_stream_array_update_all)
}

fn e_stream_array_update_all(c: &mut Cpu, a: &Args) -> Done {
    stream_array_update_all(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_stream_buffer_get_request_status(c: &mut Cpu) {
    adapt(c, e_stream_buffer_get_request_status)
}

fn e_stream_buffer_get_request_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(stream_buffer_get_request_status(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_stream_array_get_state(c: &mut Cpu) {
    adapt(c, e_stream_array_get_state)
}

fn e_stream_array_get_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_array_get_state(c, a.w(0), a.w(1))?))
}

fn a_stream_buffer_get_time_remaining(c: &mut Cpu) {
    adapt(c, e_stream_buffer_get_time_remaining)
}

fn e_stream_buffer_get_time_remaining(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(stream_buffer_get_time_remaining(c, a.w(0))?))
}

fn a_stream_buffer_is_playing(c: &mut Cpu) {
    adapt(c, e_stream_buffer_is_playing)
}

fn e_stream_buffer_is_playing(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        stream_buffer_is_playing(c, a.w(0)).map(u32::from)?,
    ))
}

fn a_stream_array_get_time_remaining(c: &mut Cpu) {
    adapt(c, e_stream_array_get_time_remaining)
}

fn e_stream_array_get_time_remaining(c: &mut Cpu, a: &Args) -> Done {
    let index = a.w(0);
    let index64 = a.d(1);
    Ok(Out::fpu(stream_array_get_time_remaining(
        c, index, index64,
    )?))
}

fn a_stream_array_is_playing(c: &mut Cpu) {
    adapt(c, e_stream_array_is_playing)
}

fn e_stream_array_is_playing(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(stream_array_is_playing(c, a.w(0), a.w(1))?))
}

fn a_bank_monitor_instance_reset(c: &mut Cpu) {
    adapt(c, e_bank_monitor_instance_reset)
}

fn e_bank_monitor_instance_reset(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_instance_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_bank_monitor_instance_fade_out(c: &mut Cpu) {
    adapt(c, e_bank_monitor_instance_fade_out)
}

fn e_bank_monitor_instance_fade_out(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_instance_fade_out(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_bank_monitor_instance_update_distance(c: &mut Cpu) {
    adapt(c, e_bank_monitor_instance_update_distance)
}

fn e_bank_monitor_instance_update_distance(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_instance_update_distance(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, register adapter, name).
/// BankMonitorInstance_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_instance_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ab9e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_instance_ctor)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let _ = bank_monitor_instance_ctor(c, this as u32);
        // The old body returns its whole incoming a0 register.
        c.g[V0][0] = this;
        c.f[0] = BMI_DEFAULT_GAIN_BITS;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SoundManagerRef_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sound_manager_ref_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ade88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sound_manager_ref_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let a0 = ssx3_ee_rt::cpu::sx(x0);
        let arg1 = x1;
        let gp = c.g[GP][0] as u32;
        if sound_manager_ref_ctor(c, a0 as u32, arg1, gp).is_ok() {
            c.g[V0][0] = a0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SoundManagerRef_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sound_manager_ref_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002adee8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sound_manager_ref_dtor)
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
        let gp = c.g[GP][0] as u32;
        let r = sound_manager_ref_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1), gp);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a9df0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_dtor)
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
        let r = stream_buffer_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_SetFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_set_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a9e78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_set_file)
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
        let r = stream_buffer_set_file(c, x0, x1);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_SetBaseVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_set_base_volume(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a9f30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_set_base_volume)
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
        stream_buffer_set_base_volume(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_UpdateVolume called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_update_volume(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a9f80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_update_volume)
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
        let r = stream_buffer_update_volume(c, x0);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_GetStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_get_status(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_get_status)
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
        let r = stream_buffer_get_status(c, x0, x1);
        finish_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_IsPlaying called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_is_playing(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa1b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_is_playing)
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
        let r = stream_buffer_is_playing(c, x0);
        finish_u32(c, ra, r.map(u32::from));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamBuffer_GetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_buffer_get_state(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa428;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_buffer_get_state)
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
        let r = stream_buffer_get_state(c, x0);
        finish_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_DestroyStream called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_destroy_stream(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aabd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_destroy_stream)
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
        let r = stream_array_destroy_stream(c, x0, x1);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_GetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_get_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aae08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_get_state)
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
        let r = stream_array_get_state(c, x0, x1);
        finish_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_GetTimeRemaining called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_get_time_remaining(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aae78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_get_time_remaining)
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
        let index = x0;
        let index64 = ssx3_ee_rt::cpu::sx(x1);
        let r = stream_array_get_time_remaining(c, index, index64);
        finish_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_IsPlaying called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_is_playing(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ab028;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_is_playing)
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
        let r = stream_array_is_playing(c, x0, x1);
        finish_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_SetVolumeScalePtr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_set_volume_scale_ptr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ab0d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_set_volume_scale_ptr)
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
        stream_array_set_volume_scale_ptr(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_GetStreamHandle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_get_stream_handle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ab128;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_get_stream_handle)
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
        let v = stream_array_get_stream_handle(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitorInstance_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_instance_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aba18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_instance_dtor)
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
        let r = bank_monitor_instance_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitorInstance_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_instance_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002abb38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_instance_reset)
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
        let r = bank_monitor_instance_reset(c, x0);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitorInstance_UpdateDistance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_instance_update_distance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002abd48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_instance_update_distance)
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
        let r = bank_monitor_instance_update_distance(c, x0, x1);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BankMonitorInstance_FadeOut called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_instance_fade_out(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ac180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_instance_fade_out)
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
        let r = bank_monitor_instance_fade_out(c, x0);
        finish(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// StreamArray_CreateStream called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_stream_array_create_stream(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002aa7f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_stream_array_create_stream)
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
        let r = stream_array_create_stream(c, x0, x1, x2, x3);
        finish_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SoundRequest_SetBankSample called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sound_request_set_bank_sample(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002abce8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sound_request_set_bank_sample)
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
        sound_request_set_bank_sample(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001a_1ec0, a_femodule_load, "FEModule_Load"),
    (0x002a_9df0, a_stream_buffer_dtor, "StreamBuffer_dtor"),
    (
        0x002a_9e78,
        a_stream_buffer_set_file,
        "StreamBuffer_SetFile",
    ),
    (
        0x002a_9f30,
        a_stream_buffer_set_base_volume,
        "StreamBuffer_SetBaseVolume",
    ),
    (
        0x002a_a7f0,
        a_stream_array_create_stream,
        "StreamArray_CreateStream",
    ),
    (
        0x002a_ab98,
        a_stream_array_set_stream_file,
        "StreamArray_SetStreamFile",
    ),
    (
        0x002a_abd0,
        a_stream_array_destroy_stream,
        "StreamArray_DestroyStream",
    ),
    (
        0x002a_b0d0,
        a_stream_array_set_volume_scale_ptr,
        "StreamArray_SetVolumeScalePtr",
    ),
    (
        0x002a_b128,
        a_stream_array_get_stream_handle,
        "StreamArray_GetStreamHandle",
    ),
    (
        0x002a_b188,
        a_stream_array_get_stream,
        "StreamArray_GetStream",
    ),
    (
        0x002a_b9e0,
        a_bank_monitor_instance_ctor,
        "BankMonitorInstance_ctor",
    ),
    (
        0x002a_ba18,
        a_bank_monitor_instance_dtor,
        "BankMonitorInstance_dtor",
    ),
    (
        0x002a_bca0,
        a_bank_monitor_calc_doppler_pitch,
        "BankMonitor_CalcDopplerPitch",
    ),
    (
        0x002a_bce8,
        a_sound_request_set_bank_sample,
        "SoundRequest_SetBankSample",
    ),
    (
        0x002a_de88,
        a_sound_manager_ref_ctor,
        "SoundManagerRef_ctor",
    ),
    (
        0x002a_dee8,
        a_sound_manager_ref_dtor,
        "SoundManagerRef_dtor",
    ),
    (
        0x002a_c7f0,
        a_bank_monitor_instance_update_range,
        "BankMonitorInstance_UpdateRange",
    ),
    (
        0x002a_9f80,
        a_stream_buffer_update_volume,
        "StreamBuffer_UpdateVolume",
    ),
    (
        0x002a_a020,
        a_stream_buffer_get_status,
        "StreamBuffer_GetStatus",
    ),
    (
        0x002a_ac28,
        a_stream_array_update_all,
        "StreamArray_UpdateAll",
    ),
    (
        0x002a_ae08,
        a_stream_array_get_state,
        "StreamArray_GetState",
    ),
    (
        0x002a_ae78,
        a_stream_array_get_time_remaining,
        "StreamArray_GetTimeRemaining",
    ),
    (
        0x002a_b028,
        a_stream_array_is_playing,
        "StreamArray_IsPlaying",
    ),
    (
        0x002a_bb38,
        a_bank_monitor_instance_reset,
        "BankMonitorInstance_Reset",
    ),
    (
        0x002a_c180,
        a_bank_monitor_instance_fade_out,
        "BankMonitorInstance_FadeOut",
    ),
    (
        0x002a_bd48,
        a_bank_monitor_instance_update_distance,
        "BankMonitorInstance_UpdateDistance",
    ),
    (
        0x002a_a068,
        a_stream_buffer_get_request_status,
        "StreamBuffer_GetRequestStatus",
    ),
    (
        0x002a_a108,
        a_stream_buffer_get_time_remaining,
        "StreamBuffer_GetTimeRemaining",
    ),
    (
        0x002a_a1b8,
        a_stream_buffer_is_playing,
        "StreamBuffer_IsPlaying",
    ),
    (
        0x002a_a428,
        a_stream_buffer_get_state,
        "StreamBuffer_GetState",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through `fakes::boundary_mapped`.
// Callers that are still register-level are faked behind the gate word; their fakes answer
// deterministically (or from the fixture's script words) and leave the argument registers alone.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::driver_fakes::{self, LOCK, REQUEST_SHAPES, Row, STREAM_SHAPES, Script, UNLOCK};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};

    /// The gate word of the fakes and its magic (assignments.json: streamsys).
    const GATE: u32 = DATA + 0x25a0;
    const MAGIC: u32 = 0x5e20_004b;
    /// Where the result wrappers store `v0` (8 bytes) or `f0` (4 bytes).
    const RES: u32 = DATA + 0x10000;

    // Script words shared by the custom fakes (each test sets the ones it needs).
    const PATH_CTRL: u32 = DATA + 0x10100;
    const ALLOC_NEXT: u32 = DATA + 0x10104;
    const GET_STATE_RC_W: u32 = DATA + 0x10130;
    const GET_TIME_BITS_W: u32 = DATA + 0x10134;
    const IS_PLAYING_RC_W: u32 = DATA + 0x10138;
    const AUDIO_RATE_W: u32 = DATA + 0x10140;
    const MANAGER_PTR_W: u32 = DATA + 0x10144;
    const SND_STATUS_RC_W: u32 = DATA + 0x10148;
    const UA_MODE_W: u32 = DATA + 0x10150;
    const UA_BASE2_W: u32 = DATA + 0x10154;
    const UA_COUNT2_W: u32 = DATA + 0x10158;
    const UA_CALLS_W: u32 = DATA + 0x1015c;

    // Fixture regions (inside DATA + 0x10000 .. DATA + 0x40000).
    const OBJ: u32 = DATA + 0x20000;
    const ARRAY: u32 = DATA + 0x20000;
    const TABLE: u32 = DATA + 0x20100;
    const TABLE2: u32 = DATA + 0x20200;
    const STREAM0: u32 = DATA + 0x21000;
    const STREAM1: u32 = DATA + 0x21040;
    const STREAM2: u32 = DATA + 0x21080;
    const STREAM3: u32 = DATA + 0x210c0;
    const SCALE: u32 = DATA + 0x22000;
    const MODULE: u32 = DATA + 0x23000;
    const UI: u32 = DATA + 0x26000;
    const SOURCE: u32 = DATA + 0x26500;
    const ENGINE: u32 = DATA + 0x27000;
    const PROGRESS: u32 = DATA + 0x27100;
    const LOCALE: u32 = DATA + 0x27200;
    const LOCALE_METHODS_TABLE: u32 = DATA + 0x28500;
    const MANAGER: u32 = DATA + 0x28800;
    const METHODS: u32 = DATA + 0x28900;
    const LISTENER: u32 = DATA + 0x11000;
    const LISTENER_METHODS_TABLE: u32 = DATA + 0x12000;
    const OUT: u32 = DATA + 0x15000;
    const NAME: u32 = DATA + 0x15200;
    const ALLOC_AREA: u32 = DATA + 0x30000;
    /// A typed audio system whose volume records a stream may point at (0x7780 bytes).
    const AUDIO: u32 = DATA + 0x40000;

    /// Whether this seed takes the typed path (about half the seeds, a hash of the seed).
    fn typed_seed(seed: u32) -> bool {
        seed.wrapping_mul(0x9e37_79b9) >> 31 == 1
    }

    // --- Default fakes: deterministic hashed answer, one call record per invocation. -----------

    macro_rules! default_fake {
        ($name:ident, $module:ident, $gen:ident, $target:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                fakes::fake_call(c, $target);
            }
        };
    }

    default_fake!(fake_0014af10, s01, f_0014af10__generated, 0x0014_af10);
    default_fake!(fake_0014bd78, s01, f_0014bd78__generated, 0x0014_bd78);
    default_fake!(fake_0014dc80, s01, f_0014dc80__generated, 0x0014_dc80);
    default_fake!(fake_0014dd58, s01, f_0014dd58__generated, 0x0014_dd58);
    default_fake!(fake_00195be0, s02, f_00195be0__generated, 0x0019_5be0);
    default_fake!(fake_0019ce68, s03, f_0019ce68__generated, 0x0019_ce68);
    default_fake!(fake_001a0498, s03, f_001a0498__generated, 0x001a_0498);
    default_fake!(fake_001a0720, s03, f_001a0720__generated, 0x001a_0720);
    default_fake!(fake_001a2b00, s03, f_001a2b00__generated, 0x001a_2b00);
    default_fake!(fake_001a2e20, s03, f_001a2e20__generated, 0x001a_2e20);
    default_fake!(fake_002523a8, s06, f_002523a8__generated, 0x0025_23a8);
    default_fake!(fake_00285fb0, s07, f_00285fb0__generated, 0x0028_5fb0);
    default_fake!(fake_0028b180, s07, f_0028b180__generated, 0x0028_b180);
    default_fake!(fake_002a99d8, s08, f_002a99d8__generated, 0x002a_99d8);
    default_fake!(fake_002a9df0, s08, f_002a9df0__generated, 0x002a_9df0);
    default_fake!(fake_002a9e78, s08, f_002a9e78__generated, 0x002a_9e78);
    default_fake!(fake_002aa408, s08, f_002aa408__generated, 0x002a_a408);
    default_fake!(fake_002ac180, s08, f_002ac180__generated, 0x002a_c180);
    default_fake!(fake_002ac220, s08, f_002ac220__generated, 0x002a_c220);
    default_fake!(fake_00317530, s10, f_00317530__generated, 0x0031_7530);
    default_fake!(fake_00317550, s10, f_00317550__generated, 0x0031_7550);
    default_fake!(fake_00317e50, s10, f_00317e50__generated, 0x0031_7e50);
    default_fake!(fake_00317e98, s10, f_00317e98__generated, 0x0031_7e98);
    default_fake!(fake_0038acd0, s12, f_0038acd0__generated, 0x0038_acd0);
    default_fake!(fake_00397c40, s13, f_00397c40__generated, 0x0039_7c40);
    default_fake!(fake_003b58a0, s13, f_003b58a0__generated, 0x003b_58a0);
    default_fake!(fake_003b58d8, s13, f_003b58d8__generated, 0x003b_58d8);
    default_fake!(fake_003b7838, s13, f_003b7838__generated, 0x003b_7838);
    default_fake!(fake_003b7e70, s13, f_003b7e70__generated, 0x003b_7e70);
    default_fake!(fake_003b8530, s13, f_003b8530__generated, 0x003b_8530);
    default_fake!(fake_003b9f38, s13, f_003b9f38__generated, 0x003b_9f38);
    default_fake!(fake_003e1ec8, s14, f_003e1ec8__generated, 0x003e_1ec8);
    default_fake!(fake_004166f4, s15, f_004166f4__generated, 0x0041_66f4);

    // --- Custom fakes. -----------------------------------------------------------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_float(c: &mut Cpu, bits: u32) {
        c.f[0] = bits;
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let p = c.bus.read32(ALLOC_NEXT);
        c.bus.write32(ALLOC_NEXT, p.wrapping_add(0x40));
        answer(c, p);
    }

    fn fake_path_exists(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(PATH_CTRL);
        answer(c, v);
    }

    fn fake_get_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(GET_STATE_RC_W);
        answer(c, v);
    }

    fn fake_get_time_remaining(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let bits = c.bus.read32(GET_TIME_BITS_W);
        answer_float(c, bits);
    }

    fn fake_is_playing(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(IS_PLAYING_RC_W);
        answer(c, v);
    }

    fn fake_audio_rate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(AUDIO_RATE_W);
        answer(c, v);
    }

    fn fake_create_manager(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(MANAGER_PTR_W);
        answer(c, v);
    }

    fn fake_snd_status_rc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(SND_STATUS_RC_W);
        answer(c, v);
    }

    fn fake_update_volume(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let calls = c.bus.read32(UA_CALLS_W);
        c.bus.write32(UA_CALLS_W, calls.wrapping_add(1));
        if calls == 0 {
            match c.bus.read32(UA_MODE_W) {
                1 => {
                    let base = c.bus.read32(UA_BASE2_W);
                    c.bus.write32(ARRAY.wrapping_add(SA_BUFFERS), base);
                }
                2 => {
                    let count = c.bus.read32(UA_COUNT2_W);
                    c.bus.write32(ARRAY.wrapping_add(SA_COUNT), count);
                }
                _ => {}
            }
        }
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0014_af10, fake_0014af10);
        hook(0x0014_bd78, fake_0014bd78);
        hook(0x0014_dc80, fake_0014dc80);
        hook(0x0014_dd58, fake_0014dd58);
        hook(0x0019_5be0, fake_00195be0);
        hook(0x0019_ce68, fake_0019ce68);
        hook(0x001a_0498, fake_001a0498);
        hook(0x001a_0720, fake_001a0720);
        hook(0x001a_2b00, fake_001a2b00);
        hook(0x001a_2e20, fake_001a2e20);
        hook(0x0025_23a8, fake_002523a8);
        hook(0x0028_5fb0, fake_00285fb0);
        hook(0x0028_b180, fake_0028b180);
        hook(0x0028_b240, fake_audio_rate);
        hook(0x002a_8fa0, fake_create_manager);
        hook(0x002a_99d8, fake_002a99d8);
        hook(0x002a_9df0, fake_002a9df0);
        hook(0x002a_9e78, fake_002a9e78);
        hook(0x002a_9f80, fake_update_volume);
        hook(0x002a_a108, fake_get_time_remaining);
        hook(0x002a_a1b8, fake_is_playing);
        hook(0x002a_a408, fake_002aa408);
        hook(0x002a_a428, fake_get_state);
        hook(0x002a_c180, fake_002ac180);
        hook(0x002a_c220, fake_002ac220);
        hook(0x0031_7530, fake_00317530);
        hook(0x0031_7550, fake_00317550);
        hook(0x0031_7d70, fake_alloc_named);
        hook(0x0031_7e50, fake_00317e50);
        hook(0x0031_7e98, fake_00317e98);
        hook(0x0031_7f38, fake_path_exists);
        hook(0x0038_acd0, fake_0038acd0);
        hook(0x0039_7c40, fake_00397c40);
        hook(0x003b_58a0, fake_003b58a0);
        hook(0x003b_58d8, fake_003b58d8);
        hook(0x003b_7838, fake_003b7838);
        hook(0x003b_7b48, fake_snd_status_rc);
        hook(0x003b_7e70, fake_003b7e70);
        hook(0x003b_8530, fake_003b8530);
        hook(0x003b_9f38, fake_003b9f38);
        hook(0x003e_1ec8, fake_003e1ec8);
        hook(0x0041_66f4, fake_004166f4);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ALLOC_NEXT, ALLOC_AREA);
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn store_f0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        c.bus.write32(RES, c.f[0]);
    }

    /// Boundary run: a scrambled machine at `entry` (generated twins need `pc`), the fakes
    /// armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RES, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FEModule_Load. ----------------------------------------------------------------------

    fn new_femodule_load(c: &mut Cpu) {
        store_v0(c, a_femodule_load);
    }

    #[test]
    fn femodule_load_boundary() {
        run(new_femodule_load, 0x001a_1ec0, 30, &|c, r, _| {
            fill(c, r, MODULE, 0x40);
            fill(c, r, UI, 0x40);
            fill(c, r, SOURCE, 0x20);
            fill(c, r, ENGINE, 0x40);
            fill(c, r, PROGRESS, 0x10);
            fill(c, r, LOCALE, 0x10e0 / 4);
            fill(c, r, LOCALE_METHODS_TABLE, 0x168 / 4);
            fill(c, r, ALLOC_AREA, 0x100);
            c.bus.write32(MODULE + FE_UI_OBJECT, UI);
            c.bus.write32(ENGINE + ENGINE_F7C, UI);
            c.bus.write32(ENGINE + ENGINE_F88, r.next_u32());
            c.bus.write32(ENGINE + ENGINE_F8C, r.next_u32());
            c.bus.write32(UI + UI_SOURCE, SOURCE);
            c.bus
                .write16(SOURCE + UI_SOURCE_SLOT, (r.next_u32() % 8 * 4) as u16);
            c.bus
                .write32(SOURCE + UI_SOURCE_SLOT + 4, fakes::FAKE + 0x20);
            c.bus.write32(GAME_GP + GP_PROGRESS, PROGRESS);
            c.bus.write32(GAME_GP - GP_ENGINE_BASE, ENGINE);
            c.bus.write32(GAME_GP - GP_LOCALE_BASE, LOCALE);
            c.bus.write32(LOCALE + LOCALE_METHODS, LOCALE_METHODS_TABLE);
            c.bus.write16(
                LOCALE_METHODS_TABLE + LOCALE_METHOD_SLOT,
                (r.next_u32() % 8 * 4) as u16,
            );
            c.bus.write32(
                LOCALE_METHODS_TABLE + LOCALE_METHOD_SLOT + 4,
                fakes::FAKE + 0x10,
            );
            c.g[A0][0] = sx(MODULE);
        });
    }

    // --- StreamBuffer_dtor. ------------------------------------------------------------------

    /// Branches: buffer pointer null/non-null, skip flag null/non-null, header null/non-null,
    /// flags bit 0 clear/set (whole 64-bit flags).
    #[test]
    fn stream_buffer_dtor_boundary() {
        run(a_stream_buffer_dtor, 0x002a_9df0, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x40);
            c.bus.write32(
                OBJ + SB_BUFFER,
                if seed & 1 != 0 { r.next_u32() | 1 } else { 0 },
            );
            c.bus.write32(
                OBJ + SB_SKIP_FREE,
                if seed & 2 != 0 { r.next_u32() | 1 } else { 0 },
            );
            c.bus.write32(
                OBJ + SB_HEADER,
                if seed & 4 != 0 { r.next_u32() | 1 } else { 0 },
            );
            c.bus.write32(OBJ + SB_HANDLE, r.next_u32());
            let mut flags = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            if seed & 8 != 0 {
                flags |= 1;
            } else {
                flags &= !1;
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = flags;
        });
    }

    // --- StreamBuffer_SetFile. ---------------------------------------------------------------

    /// Branches: the file missing (only the existence check) and present (name copy, header load
    /// and the `+0x74` store).
    #[test]
    fn stream_buffer_set_file_boundary() {
        run(a_stream_buffer_set_file, 0x002a_9e78, 60, &|c, r, seed| {
            fill(c, r, OBJ, 0x40);
            fill(c, r, NAME, 0x10);
            c.bus.write32(OBJ + SB_HEAP, r.next_u32());
            c.bus.write32(PATH_CTRL, if seed % 2 == 0 { 0 } else { 1 });
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME);
        });
    }

    // --- StreamBuffer_SetBaseVolume. ---------------------------------------------------------

    #[test]
    fn stream_buffer_set_base_volume_boundary() {
        run(
            a_stream_buffer_set_base_volume,
            0x002a_9f30,
            40,
            &|c, r, _| {
                fill(c, r, OBJ, 0x10);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    // --- StreamBuffer_GetState. -----------------------------------------------------------------

    /// Every shape of a stream; the request is not asked about.
    #[test]
    fn stream_buffer_get_state_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a428,
            table: TYPED,
            seeds: 120,
            unwind_seeds: 24,
            fixture: |c, r, s, seed| {
                driver_fakes::stream_buffer(c, r, s, seed % STREAM_SHAPES, 0);
            },
            exits: &[(&[LOCK, UNLOCK], Some(0)), (&[LOCK, UNLOCK], None)],
            kept: &[],
            watch: &[],
        });
    }

    // --- StreamArray_CreateStream. -----------------------------------------------------------

    fn new_stream_array_create_stream(c: &mut Cpu) {
        store_v0(c, a_stream_array_create_stream);
    }

    #[test]
    fn stream_array_create_stream_boundary() {
        run(
            new_stream_array_create_stream,
            0x002a_a7f0,
            50,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x20);
                fill(c, r, TABLE, 0x20);
                fill(c, r, ALLOC_AREA, 0x40);
                c.bus.write32(ARRAY + SA_PARENT, STREAM0);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = (r.next_u32() as u64) << 32 | (seed % 16) as u64;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                if typed_seed(seed) {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                        c,
                        ARRAY + SA_PARENT,
                    );
                }
            },
        );
    }

    // --- StreamArray_SetStreamFile. ----------------------------------------------------------

    #[test]
    fn stream_array_set_stream_file_boundary() {
        run(
            a_stream_array_set_stream_file,
            0x002a_ab98,
            60,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x20);
                fill(c, r, STREAM0, 0x20);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                let slot = (seed % 8) as u32;
                let stream = if seed % 3 == 0 { 0 } else { STREAM0 };
                c.bus.write32(TABLE + 4 * slot, stream);
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = sx(slot);
                c.g[A2][0] = sx(NAME);
            },
        );
    }

    // --- StreamArray_DestroyStream. ----------------------------------------------------------

    #[test]
    fn stream_array_destroy_stream_boundary() {
        run(
            a_stream_array_destroy_stream,
            0x002a_abd0,
            60,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x20);
                fill(c, r, STREAM0, 0x40);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                let slot = (seed % 8) as u32;
                let stream = if seed % 3 == 0 { 0 } else { STREAM0 };
                c.bus.write32(TABLE + 4 * slot, stream);
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = sx(slot);
            },
        );
    }

    // --- StreamArray_SetVolumeScalePtr. ------------------------------------------------------

    #[test]
    fn stream_array_set_volume_scale_ptr_boundary() {
        run(
            a_stream_array_set_volume_scale_ptr,
            0x002a_b0d0,
            60,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x20);
                fill(c, r, STREAM0, 0x40);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                let slot = (seed % 8) as u32;
                let stream = if seed % 3 == 0 { 0 } else { STREAM0 };
                c.bus.write32(TABLE + 4 * slot, stream);
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = sx(slot);
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    // --- StreamArray_GetStreamHandle. --------------------------------------------------------

    fn new_stream_array_get_stream_handle(c: &mut Cpu) {
        store_v0(c, a_stream_array_get_stream_handle);
    }

    #[test]
    fn stream_array_get_stream_handle_boundary() {
        run(
            new_stream_array_get_stream_handle,
            0x002a_b128,
            60,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x40);
                fill(c, r, STREAM0, 0x20);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                for i in 0..8u32 {
                    let entry = if i == seed % 8 && seed % 3 != 0 {
                        STREAM0
                    } else if seed % 3 == 0 {
                        0
                    } else {
                        STREAM0
                    };
                    c.bus.write32(TABLE + 4 * i, entry);
                }
                c.bus.write32(STREAM0 + SB_HANDLE, r.next_u32());
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = sx(seed % 8);
            },
        );
    }

    // --- StreamArray_GetStream. --------------------------------------------------------------

    fn new_stream_array_get_stream(c: &mut Cpu) {
        store_v0(c, a_stream_array_get_stream);
    }

    #[test]
    fn stream_array_get_stream_boundary() {
        run(
            new_stream_array_get_stream,
            0x002a_b188,
            60,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x40);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                for i in 0..8u32 {
                    let v = if i == 2 { 0 } else { r.next_u32() };
                    c.bus.write32(TABLE + 4 * i, v);
                }
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = sx(seed % 4);
            },
        );
    }

    // --- BankMonitorInstance_ctor. -----------------------------------------------------------

    fn new_bank_monitor_instance_ctor(c: &mut Cpu) {
        store_v0(c, a_bank_monitor_instance_ctor);
    }

    #[test]
    fn bank_monitor_instance_ctor_boundary() {
        run(
            new_bank_monitor_instance_ctor,
            0x002a_b9e0,
            40,
            &|c, r, _| {
                fill(c, r, OBJ, 0x40);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | OBJ as u64;
            },
        );
    }

    // --- BankMonitorInstance_dtor. -----------------------------------------------------------

    #[test]
    fn bank_monitor_instance_dtor_boundary() {
        run(
            a_bank_monitor_instance_dtor,
            0x002a_ba18,
            60,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x20);
                let mut flags = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                if seed % 2 == 0 {
                    flags &= !1;
                } else {
                    flags |= 1;
                }
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = flags;
            },
        );
    }

    // --- BankMonitor_CalcDopplerPitch. -------------------------------------------------------

    fn new_bank_monitor_calc_doppler_pitch(c: &mut Cpu) {
        store_f0(c, a_bank_monitor_calc_doppler_pitch);
    }

    /// Branches: ratio below the lower clamp, above the upper clamp, inside, plus random edge
    /// bit patterns (zeros, denormals, NaNs, division by zero).
    #[test]
    fn bank_monitor_calc_doppler_pitch_boundary() {
        run(
            new_bank_monitor_calc_doppler_pitch,
            0x002a_bca0,
            200,
            &|c, r, seed| {
                c.g[GP][0] = GAME_GP as u64;
                let (lower, upper, ratio, denom) = match seed % 4 {
                    0 => (
                        (-1.0f32).to_bits(),
                        (1.0f32).to_bits(),
                        (-2.0f32).to_bits(),
                        (1.0f32).to_bits(),
                    ),
                    1 => (
                        (-1.0f32).to_bits(),
                        (1.0f32).to_bits(),
                        (2.0f32).to_bits(),
                        (1.0f32).to_bits(),
                    ),
                    2 => (
                        (-1.0f32).to_bits(),
                        (1.0f32).to_bits(),
                        (0.5f32).to_bits(),
                        (1.0f32).to_bits(),
                    ),
                    _ => (r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()),
                };
                c.bus.write32(GAME_GP - GP_DOPPLER_LOWER, lower);
                c.bus.write32(GAME_GP - GP_DOPPLER_UPPER, upper);
                c.bus.write32(GAME_GP - GP_DOPPLER_SCALE, r.edge_f32());
                c.f[12] = ratio;
                c.f[13] = denom;
            },
        );
    }

    // --- SoundRequest_SetBankSample. ---------------------------------------------------------

    #[test]
    fn sound_request_set_bank_sample_boundary() {
        run(
            a_sound_request_set_bank_sample,
            0x002a_bce8,
            40,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x20);
                c.g[A0][0] = sx(OBJ + (seed % 4) * 0x10);
                c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    // --- SoundManagerRef_ctor. ---------------------------------------------------------------

    fn new_sound_manager_ref_ctor(c: &mut Cpu) {
        store_v0(c, a_sound_manager_ref_ctor);
    }

    #[test]
    fn sound_manager_ref_ctor_boundary() {
        run(new_sound_manager_ref_ctor, 0x002a_de88, 50, &|c, r, _| {
            fill(c, r, OBJ, 0x20);
            fill(c, r, MANAGER, 0x40);
            fill(c, r, METHODS, 0x20);
            c.bus.write32(MANAGER + REF_MANAGER, METHODS);
            c.bus.write32(MANAGER_PTR_W, MANAGER);
            c.bus.write16(METHODS + 8, (r.next_u32() % 8 * 4) as u16);
            c.bus.write32(METHODS + 0xc, fakes::FAKE + 0x30);
            c.bus.write32(GAME_GP + GP_SOUND_MANAGER_REF, r.next_u32());
            c.g[GP][0] = GAME_GP as u64;
            c.g[A0][0] = (r.next_u32() as u64) << 32 | OBJ as u64;
            c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        });
    }

    // --- SoundManagerRef_dtor. ---------------------------------------------------------------

    #[test]
    fn sound_manager_ref_dtor_boundary() {
        run(a_sound_manager_ref_dtor, 0x002a_dee8, 60, &|c, r, seed| {
            fill(c, r, OBJ, 0x20);
            fill(c, r, MANAGER, 0x40);
            fill(c, r, METHODS, 0x20);
            c.bus.write32(OBJ + REF_MANAGER, MANAGER);
            c.bus.write32(MANAGER + REF_MANAGER, METHODS);
            c.bus.write16(METHODS + 0x18, (r.next_u32() % 8 * 4) as u16);
            c.bus.write32(METHODS + 0x1c, fakes::FAKE + 0x40);
            c.bus.write32(GAME_GP + GP_SOUND_MANAGER_REF, r.next_u32());
            let mut flags = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            if seed % 2 == 0 {
                flags &= !1;
            } else {
                flags |= 1;
            }
            c.g[GP][0] = GAME_GP as u64;
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = flags;
        });
    }

    // --- BankMonitorInstance_UpdateRange. ----------------------------------------------------

    fn new_bank_monitor_instance_update_range(c: &mut Cpu) {
        store_v0(c, a_bank_monitor_instance_update_range);
    }

    /// Branches: range zero (1), playing and beyond the range (fade, 0), playing within (1),
    /// stopped within the range (play, 1), stopped outside (0), plus random edge floats.
    #[test]
    fn bank_monitor_instance_update_range_boundary() {
        run(
            new_bank_monitor_instance_update_range,
            0x002a_c7f0,
            150,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x30);
                let (range, dist, playing) = match seed % 5 {
                    0 => (0.0f32, 10.0f32, 1u32),
                    1 => (10.0f32, 20.0f32, 1),
                    2 => (10.0f32, 5.0f32, 1),
                    3 => (10.0f32, 5.0f32, 0),
                    _ => (10.0f32, 20.0f32, 0),
                };
                if seed < 50 {
                    c.bus.write32(OBJ + BMI_RANGE, range.to_bits());
                    c.bus.write32(OBJ + BMI_PLAYING, playing);
                    c.f[12] = dist.to_bits();
                } else {
                    c.bus.write32(OBJ + BMI_RANGE, r.edge_f32());
                    c.bus.write32(
                        OBJ + BMI_PLAYING,
                        if r.next_u32() % 2 == 0 {
                            0
                        } else {
                            r.next_u32() | 1
                        },
                    );
                    c.f[12] = r.edge_f32();
                }
                c.f[13] = r.next_u32();
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(DATA + 0x15300);
            },
        );
    }

    // --- StreamBuffer_UpdateVolume. ----------------------------------------------------------

    /// Branches: starvation stop (clears +0x80), no scale pointer, scaling with clamp to 127,
    /// clamp to 0, normal 0..127, signed 32-bit rate doubling edge cases.
    #[test]
    fn stream_buffer_update_volume_boundary() {
        run(
            a_stream_buffer_update_volume,
            0x002a_9f80,
            150,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40);
                fill(c, r, SCALE, 0x10);
                let rate = [60u32, 0, 1, 0x4000_0000, 0x8000_0000][(seed % 5) as usize];
                c.bus.write32(AUDIO_RATE_W, rate);
                let limit = rate.wrapping_shl(1) as i32;
                let starved = match seed % 4 {
                    0 => limit.wrapping_add(1),
                    1 => limit.wrapping_sub(1),
                    2 => 0,
                    _ => r.next_u32() as i32,
                };
                let stop = limit < starved;
                c.bus.write32(OBJ + SB_STARVED, starved as u32);
                c.bus.write32(OBJ + SB_HANDLE, r.next_u32());
                let volume = match seed % 6 {
                    0 => 100u8,
                    1 => 200,
                    2 => 10,
                    3 => 127,
                    4 => 255,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                c.bus.write8(OBJ + SB_VOLUME, volume);
                // On typed seeds the scale is an applied volume of the live audio system.
                let typed = typed_seed(seed);
                let scale_at = if typed {
                    AUDIO + SOUND_VOLUMES + 0x10 * (seed / 2 % SOUND_VOLUME_COUNT) + APPLIED_VOLUME
                } else {
                    SCALE
                };
                if stop || seed % 3 == 0 {
                    c.bus.write32(OBJ + SB_SCALE_PTR, 0);
                } else {
                    c.bus.write32(OBJ + SB_SCALE_PTR, scale_at);
                    let scale = match seed % 4 {
                        0 => 2.0f32,
                        1 => 0.5f32,
                        2 => -1.0f32,
                        _ => f32::from_bits(r.edge_f32()),
                    };
                    c.bus.write32(scale_at, scale.to_bits());
                }
                c.g[A0][0] = sx(OBJ);
                if typed {
                    c.bus.write32(GAME_GP + GP_SSX_AUDIO as u32, AUDIO);
                    crate::difftest::adopt_stale::<SsxAudio>(c, AUDIO);
                }
            },
        );
    }

    // --- StreamBuffer_GetStatus. -------------------------------------------------------------

    fn new_stream_buffer_get_status(c: &mut Cpu) {
        store_v0(c, a_stream_buffer_get_status);
    }

    #[test]
    fn stream_buffer_get_status_boundary() {
        run(
            new_stream_buffer_get_status,
            0x002a_a020,
            60,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x20);
                c.bus.write32(OBJ + SB_HANDLE, r.next_u32());
                c.bus.write32(
                    SND_STATUS_RC_W,
                    match seed % 4 {
                        0 => 0,
                        1 => 0x8000_0000 | r.next_u32(),
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(OUT);
            },
        );
    }

    // --- StreamArray_UpdateAll. --------------------------------------------------------------

    /// Branches: count 0/negative (no loop), buffers null/non-null, and the fake's mutation of
    /// the count or the table pointer after the first update (the old loop re-reads both).
    #[test]
    fn stream_array_update_all_boundary() {
        run(a_stream_array_update_all, 0x002a_ac28, 90, &|c, r, seed| {
            fill(c, r, ARRAY, 0x20);
            fill(c, r, TABLE, 0x40);
            fill(c, r, TABLE2, 0x40);
            fill(c, r, STREAM0, 0x40);
            fill(c, r, STREAM1, 0x40);
            fill(c, r, STREAM2, 0x40);
            fill(c, r, STREAM3, 0x40);
            c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
            let count = match seed % 6 {
                0 => 0,
                1 => -1i32 as u32,
                2 => 1,
                3 => 3,
                4 => 5,
                _ => 0x8000_0000,
            };
            c.bus.write32(ARRAY + SA_COUNT, count);
            for i in 0..8u32 {
                let stream = match i {
                    0 => STREAM0,
                    1 => 0,
                    2 => STREAM1,
                    3 => STREAM2,
                    4 => 0,
                    5 => STREAM3,
                    _ => STREAM0,
                };
                c.bus.write32(
                    TABLE + 4 * i,
                    if seed % 3 == 0 && i == 0 { 0 } else { stream },
                );
                c.bus
                    .write32(TABLE2 + 4 * i, if i % 2 == 0 { 0 } else { STREAM0 });
            }
            let mode = seed % 3;
            c.bus.write32(
                UA_MODE_W,
                if mode == 0 {
                    0
                } else if mode == 1 {
                    1
                } else {
                    2
                },
            );
            c.bus.write32(UA_BASE2_W, TABLE2);
            c.bus
                .write32(UA_COUNT2_W, if seed % 2 == 0 { 0 } else { 4 });
            c.bus.write32(UA_CALLS_W, 0);
            c.g[A0][0] = sx(ARRAY);
        });
    }

    // --- StreamBuffer_GetRequestStatus. ---------------------------------------------------------

    /// The driver's answer about the request, for either form.
    const STATUS_KEPT: u32 = SNDSTRM_GET_REQUEST_STATUS;
    const REQUEST_OUT: u32 = driver_fakes::OBJECT + 0x200;
    const STREAM_OUT: u32 = driver_fakes::OBJECT + 0x240;

    /// Every shape of a stream with every shape of its request, and the request record in `a1`.
    fn request_status_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let (stream, request) = (seed % STREAM_SHAPES, seed / STREAM_SHAPES % REQUEST_SHAPES);
        driver_fakes::stream_buffer(c, r, s, stream, request);
        fill(c, r, REQUEST_OUT, 0x20);
        c.g[A1][0] = driver_fakes::pointer(r, REQUEST_OUT);
        c.g[A2][0] = 0;
    }

    /// Without a stream record.
    #[test]
    fn stream_buffer_get_request_status_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a068,
            table: TYPED,
            seeds: 288,
            unwind_seeds: 36,
            fixture: request_status_fixture,
            exits: &[
                (&[LOCK, UNLOCK, LOCK, UNLOCK], Some(0)),
                (&[LOCK, UNLOCK, LOCK, UNLOCK], Some(-8i64 as u64)),
            ],
            kept: &[STATUS_KEPT],
            watch: &[],
        });
    }

    /// With a stream record, also where only the upper half of its register is set (the record is
    /// then at address 0). All of its words are stored, and one seed in two the second lock
    /// changes the request handle in it.
    #[test]
    fn stream_buffer_get_request_status_with_stream_record_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a068,
            table: TYPED,
            seeds: 288,
            unwind_seeds: 36,
            fixture: |c, r, s, seed| {
                request_status_fixture(c, r, s, seed);
                let upper = u64::from(r.next_u32() | 1) << 32;
                let record = driver_fakes::pick(r, &[STREAM_OUT, STREAM_OUT, 0]);
                c.g[A2][0] = if record == 0 || seed % 3 == 0 {
                    upper | u64::from(record)
                } else {
                    sx(record)
                };
                let handle = r.next_u32();
                s.effect(LOCK, move |c, time| {
                    if time == 1 && handle % 2 == 0 {
                        c.bus.write32(record + STATUS_REQUEST, handle);
                    }
                });
            },
            exits: &[
                (&[LOCK, UNLOCK, LOCK, UNLOCK], Some(0)),
                (&[LOCK, UNLOCK, LOCK, UNLOCK], Some(-8i64 as u64)),
            ],
            kept: &[STREAM_BUFFER_GET_STATUS, STATUS_KEPT],
            watch: &[0..0x10],
        });
    }

    /// The value forms of both queries against the pointer forms, whose records start out random:
    /// the same calls, codes and words.
    #[test]
    fn status_values_match_pointers() {
        fn done(c: &mut Cpu, codes: R<[u32; 2]>) {
            for (at, code) in (RES..).step_by(4).zip(codes.expect("nothing unwinds")) {
                c.bus.write32(at, code);
            }
            c.pc = crate::difftest::RA;
        }
        fn owned(c: &mut Cpu) {
            fn both(c: &mut Cpu, this: u32) -> R<[u32; 2]> {
                let s = stream_buffer_get_status_value(c, this)?;
                let q = stream_buffer_get_request_status_value(c, this)?;
                let stream = [s.state, s.request_handle, s.buffered_ms];
                let request = [q.state, q.position_ms, q.remaining_ms, q.outstanding_ms];
                for (at, word) in (STREAM_OUT..).step_by(4).zip(stream) {
                    c.bus.write32(at, word);
                }
                for (at, word) in (REQUEST_OUT..).step_by(4).zip(request) {
                    c.bus.write32(at, word);
                }
                Ok([s.code, q.code])
            }
            let codes = both(c, driver_fakes::OBJECT);
            done(c, codes);
        }
        driver_fakes::check(Row {
            entry: STREAM_BUFFER_GET_STATUS,
            table: &[(STREAM_BUFFER_GET_STATUS, owned, "the value forms")],
            seeds: 144,
            // The pointer forms clear their records before they ask, so an unwound call leaves
            // different memory.
            unwind_seeds: 0,
            fixture: |c, r, s, seed| {
                request_status_fixture(c, r, s, seed);
                fill(c, r, STREAM_OUT, 8);
            },
            exits: &[],
            kept: &[],
            watch: &[],
        });
    }

    // --- StreamArray_GetState. ---------------------------------------------------------------

    fn new_stream_array_get_state(c: &mut Cpu) {
        store_v0(c, a_stream_array_get_state);
    }

    #[test]
    fn stream_array_get_state_boundary() {
        run(
            new_stream_array_get_state,
            0x002a_ae08,
            70,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x40);
                fill(c, r, STREAM0, 0x20);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                let slot = (seed % 8) as u32;
                let stream = if seed % 3 == 0 { 0 } else { STREAM0 };
                c.bus.write32(TABLE + 4 * slot, stream);
                c.bus.write32(
                    GET_STATE_RC_W,
                    match seed % 3 {
                        0 => 0,
                        1 => 0x8000_0000 | r.next_u32(),
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = sx(slot);
            },
        );
    }

    // --- StreamBuffer_GetTimeRemaining. ---------------------------------------------------------

    /// The calls of a request query.
    const QUERIES: &[u32] = &[LOCK, UNLOCK, LOCK, UNLOCK];

    /// Every shape of a stream and its request; the remaining time covers the edges of the signed
    /// conversion.
    #[test]
    fn stream_buffer_get_time_remaining_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a108,
            table: TYPED,
            seeds: 288,
            unwind_seeds: 36,
            fixture: request_status_fixture,
            exits: &[(QUERIES, None)],
            kept: &[],
            watch: &[],
        });
    }

    // --- StreamBuffer_IsPlaying. ----------------------------------------------------------------

    /// Every shape of a stream and its request.
    #[test]
    fn stream_buffer_is_playing_boundary() {
        driver_fakes::check(Row {
            entry: 0x002a_a1b8,
            table: TYPED,
            seeds: 144,
            unwind_seeds: 36,
            fixture: request_status_fixture,
            exits: &[(QUERIES, Some(0)), (QUERIES, Some(1))],
            kept: &[],
            watch: &[],
        });
    }

    // --- StreamArray_GetTimeRemaining. -------------------------------------------------------

    fn new_stream_array_get_time_remaining(c: &mut Cpu) {
        store_f0(c, a_stream_array_get_time_remaining);
    }

    /// Branches: negative 64-bit index (0.0), nonnegative index with an empty slot (0.0) and a
    /// present slot (the callee's `f0`), including noncanonical high words in the index.
    #[test]
    fn stream_array_get_time_remaining_boundary() {
        run(
            new_stream_array_get_time_remaining,
            0x002a_ae78,
            100,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x40);
                fill(c, r, STREAM0, 0x20);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                let index = match seed % 8 {
                    0 => u64::MAX,
                    1 => 0x8000_0000_0000_0000,
                    2 => 0xffff_ffff_8000_0000,
                    3 => 0,
                    4 => 1,
                    5 => 0x0000_0001_0000_0002,
                    6 => 0x0000_0000_8000_0003,
                    _ => r.next_u32() as u64,
                };
                let low = (index as u32).wrapping_shl(2);
                let slot = if index as i64 >= 0 { low / 4 % 8 } else { 0 };
                for i in 0..8u32 {
                    let stream = if i == slot && seed % 3 != 0 {
                        STREAM0
                    } else if seed % 3 == 0 {
                        0
                    } else {
                        STREAM0
                    };
                    c.bus.write32(TABLE + 4 * i, stream);
                }
                c.bus.write32(GET_TIME_BITS_W, r.edge_f32());
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = index;
            },
        );
    }

    // --- StreamArray_IsPlaying. --------------------------------------------------------------

    fn new_stream_array_is_playing(c: &mut Cpu) {
        store_v0(c, a_stream_array_is_playing);
    }

    #[test]
    fn stream_array_is_playing_boundary() {
        run(
            new_stream_array_is_playing,
            0x002a_b028,
            70,
            &|c, r, seed| {
                fill(c, r, ARRAY, 0x20);
                fill(c, r, TABLE, 0x40);
                fill(c, r, STREAM0, 0x20);
                c.bus.write32(ARRAY + SA_BUFFERS, TABLE);
                let slot = (seed % 8) as u32;
                let stream = if seed % 3 == 0 { 0 } else { STREAM0 };
                c.bus.write32(TABLE + 4 * slot, stream);
                c.bus.write32(
                    IS_PLAYING_RC_W,
                    match seed % 3 {
                        0 => 0,
                        1 => 1,
                        _ => r.next_u32(),
                    },
                );
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = sx(slot);
            },
        );
    }

    // --- BankMonitorInstance_Reset. ----------------------------------------------------------

    #[test]
    fn bank_monitor_instance_reset_boundary() {
        run(
            a_bank_monitor_instance_reset,
            0x002a_bb38,
            50,
            &|c, r, _| {
                fill(c, r, OBJ, 0x40);
                c.g[A0][0] = sx(OBJ);
            },
        );
    }

    // --- BankMonitorInstance_FadeOut. --------------------------------------------------------

    /// Branches: already fading (no change), kind 0/1/2/3 (voice fade, stream fade, nothing
    /// after clearing the flags), with the handle read after the lock.
    #[test]
    fn bank_monitor_instance_fade_out_boundary() {
        run(
            a_bank_monitor_instance_fade_out,
            0x002a_c180,
            80,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40);
                c.bus.write32(
                    OBJ + BMI_FADING,
                    if seed % 5 == 0 { r.next_u32() | 1 } else { 0 },
                );
                c.bus.write32(
                    OBJ + BMI_KIND,
                    match seed % 5 {
                        0 => r.next_u32(),
                        1 => 0,
                        2 => 1,
                        3 => 2,
                        _ => 3,
                    },
                );
                c.bus.write32(OBJ + BMI_HANDLE, r.next_u32() | 0x8000_0000);
                c.bus.write32(OBJ + BMI_PLAYING, r.next_u32() | 1);
                c.g[A0][0] = sx(OBJ);
            },
        );
    }

    // --- BankMonitorInstance_UpdateDistance. -------------------------------------------------

    /// The listener's method table slot `+0x30/+0x34` targets `FAKE + 0x50`; the faked method
    /// leaves `f0` (the seeded squared distance) and receives `this`, the scratch pointer and
    /// the listener as its arguments.
    #[test]
    fn bank_monitor_instance_update_distance_boundary() {
        run(
            a_bank_monitor_instance_update_distance,
            0x002a_bd48,
            80,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x40);
                fill(c, r, LISTENER, 0x900 / 4);
                fill(c, r, LISTENER_METHODS_TABLE, 0x40 / 4);
                c.bus
                    .write32(LISTENER + LISTENER_METHODS, LISTENER_METHODS_TABLE);
                c.bus
                    .write16(LISTENER_METHODS_TABLE + 0x30, (r.next_u32() % 8 * 4) as u16);
                c.bus
                    .write32(LISTENER_METHODS_TABLE + 0x34, fakes::FAKE + 0x50);
                c.f[0] = match seed % 5 {
                    0 => 0u32,
                    1 => 2.0f32.to_bits(),
                    2 => 9.0f32.to_bits(),
                    3 => 0.25f32.to_bits(),
                    _ => r.edge_f32(),
                };
                c.f[13] = r.next_u32();
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(LISTENER);
            },
        );
    }
}
