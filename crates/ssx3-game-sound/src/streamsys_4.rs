//! `streamsys_4` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-streamsys-4`): the
//! `StreamArray` slot wrappers, the request-state queries, `BankMonitorInstance_Pause`, and the
//! two stream/audio destructors.
//!
//! The objects stay in guest RAM where the register-level sound code still reads them, through
//! the named offsets below:
//!
//! - `StreamArray`: `+0` the parent object pointer, `+4` the buffer count, `+8` the buffer
//!   pointer table.
//! - The parent object (`StreamArray::parent`): `+0x1d8` the sound-manager reference, `+0xab0`
//!   and `+0x1d4` its two vtable pointers (the `SSXAudioSystem`/`cStreamSys` vtable sets).
//! - `SSXAudioSystem`: `+0x118` the stream array pointer, `+0x5560` the speech system, its
//!   vtable words at `+0x5558`/`+0xc`/`+0x571c`.
//! - `BankMonitorInstance`: `+0` the kind (2 = stream/MIDI), `+4` the handle, `+0x54` the fading
//!   flag. `SoundRequest`: `+0xc` the bank, `+0x10` the sample.
//!
//! Calls to every other function stay `gcall` by address so the call logs match the old bodies
//! (same-unit calls included); arguments are passed explicitly where the old body sets them.
//! `StreamArray_IsRequestDone`/`IsRequestPlaying` lend a small stack record to
//! `SNDSTRM_GetRequestStatus` (the status out-vector is consumed only for its state word after
//! the unlock). `StreamArray_dtor` and `SSXAudioSystem_BaseDtor` build their stack copies of the
//! four vtable sets (`0x483998`/`0x4839b8` and `0x4837d8`/`0x483760`/`0x4837a0`) in a scratch
//! frame below `sp` of the old size (`0xb0`/`0xf0`) when `flags == 0`, so the pointer words they
//! store into the objects equal the old frame addresses.
//!
//! Floats: only `StreamArray_GetRequestLength`'s answer passes through `f0` (`FpuF32`, raw bits).
//! Not reproduced on purpose: cycle charges, stack frames and register saves, event delivery in
//! the loops, and the stale argument registers left for callees that do not read them. Kernel
//! services: none (the sound lock calls are guest calls).

use crate::abi::{arg, arg64};
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const STREAM_BUFFER_PAUSE: u32 = 0x002a_a2b0;
const STREAM_BUFFER_RESUME: u32 = 0x002a_a2e8;
const STREAM_BUFFER_QUEUE_FROM_BIG: u32 = 0x002a_a398;
const STREAM_BUFFER_GET_REQUEST_LENGTH: u32 = 0x002a_a260;
const STREAM_BUFFER_HAS_BUFFERED: u32 = 0x002a_a150;
const STREAM_BUFFER_IS_REQUEST_PENDING: u32 = 0x002a_a188;
const STREAM_BUFFER_CLEAR_PREBUFFER: u32 = 0x002a_a1e8;
const STREAM_BUFFER_CLEAR_PREBUFFER_HANDLE: u32 = 0x002a_a240;
const STREAM_BUFFER_SET_BASE_VOLUME: u32 = 0x002a_9f30;
const STREAM_BUFFER_SET_STREAM_PARAM: u32 = 0x002a_a448;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SNDSTRM_GET_REQUEST_STATUS: u32 = 0x003b_7c40;
const BANK_MONITOR_INSTANCE_POLL_FREE: u32 = 0x002a_bb80;
const BANK_MONITOR_INSTANCE_SET_PITCH: u32 = 0x002a_be78;
const BANK_MONITOR_INSTANCE_SET_VOLUME: u32 = 0x002a_bf60;
const SNDMIDI_PAUSE: u32 = 0x003b_9d00;
const STREAM_BUFFER_DTOR: u32 = 0x002a_9df0;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const SOUND_ARRAY_RELEASE: u32 = 0x0028_bb10;
const SOUND_MANAGER_REF_DTOR: u32 = 0x002a_dee8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const SPEECH_SYSTEM_DTOR: u32 = 0x002b_0ae8;
const MUSIC_PLAYER_DTOR: u32 = 0x002b_3398;
const CROWD_AUDIO_DTOR: u32 = 0x002a_6b50;
const STREAM_ARRAY_DTOR: u32 = 0x002a_a648;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `StreamArray`: the parent object pointer, the buffer count and the buffer pointer table.
const SA_PARENT: u32 = 0x0;
const SA_COUNT: u32 = 0x4;
const SA_BUFFERS: u32 = 0x8;

/// `SoundRequest`: bank and sample words.
const SRQ_BANK: u32 = 0xc;
const SRQ_SAMPLE: u32 = 0x10;

/// `BankMonitorInstance`: kind (2 = stream), handle, fading flag.
const BMI_KIND: u32 = 0x0;
const BMI_HANDLE: u32 = 0x4;
const BMI_FADING: u32 = 0x54;

/// The sound-system object owned by a `StreamArray`: the reference at `+0x1d8` (vtable pointer
/// at `+4`) and the two vtable pointers at `+0xab0`/`+0x1d4`.
const ROOT_SOUND_MANAGER_REF: u32 = 0x1d8;
const ROOT_VTABLE_B: u32 = 0xab0;
const ROOT_VTABLE_A: u32 = 0x1d4;
const SOUND_MANAGER_REF_VTABLE: u32 = 0x4;

/// `SSXAudioSystem`: the stream array pointer (`+0x118`), the speech system (`+0x5560`) and the
/// vtable words rewritten by the destructor (`+0x5558`, `+0xc`, `+0x571c`).
const AUDIO_STREAM_ARRAY: u32 = 0x118;
const AUDIO_SPEECH: u32 = 0x5560;
const AUDIO_SPEECH_VTABLE: u32 = 0x5558;
const AUDIO_MUSIC_VTABLE: u32 = 0x571c;
const AUDIO_BANK_VTABLE: u32 = 0x0c;

/// The vtable tables copied to the stack by the destructors when `flags == 0` (and stored into
/// the objects otherwise): the stream array's two tables and its parent's third.
const VT_STREAM_ARRAY: u32 = 0x0048_3998;
const VT_STREAM_ARRAY_PARENT: u32 = 0x0048_39b8;
const VT_STREAM_ARRAY_ROOT: u32 = 0x0048_3b48;

/// The audio system's three vtable tables (`cStreamSys`/sound manager, speech/music, crowd).
const VT_AUDIO_STREAM: u32 = 0x0048_37d8;
const VT_AUDIO_MUSIC: u32 = 0x0048_3760;
const VT_AUDIO_CROWD: u32 = 0x0048_37a0;
const VT_AUDIO_SPEECH: u32 = 0x0048_38f8;
const VT_AUDIO_BANK: u32 = 0x0048_37f8;
const VT_AUDIO_SFX: u32 = 0x0048_3870;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The address of the buffer pointer in slot `index` (`*(array + 8) + index * 4`).
fn stream_slot(c: &mut Cpu, array: u32, index: u32) -> u32 {
    let buffers = rd32(c, array.wrapping_add(SA_BUFFERS));
    buffers.wrapping_add(index.wrapping_mul(4))
}

/// A signed 32-bit word loaded with `lw` as the old bodies compare it (`sx`).
fn sword(c: &mut Cpu, a: u32) -> i64 {
    c.lw(a) as i64
}

/// Copy `count` quadwords from `src` to `dst` (the rodata vtable tables into the scratch frame).
fn copy_qwords(c: &mut Cpu, src: u32, dst: u32, count: u32) {
    for i in 0..count {
        let q = c.ld(src.wrapping_add(8 * i));
        c.sd(dst.wrapping_add(8 * i), q);
    }
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// `void StreamArray_PauseAll(StreamArray* self)` (0x2aac98) / `ResumeAll` (0x2aad08) share the
/// buffer walk: for each slot below the count, call `op` on every non-null buffer. The count and
/// the table pointer are re-read after each call; a signed `count <= 0` skips the loop.
fn for_each_buffer(c: &mut Cpu, array: u32, op: u32) -> R<()> {
    if sword(c, array.wrapping_add(SA_COUNT)) > 0 {
        let mut i: u32 = 0;
        loop {
            let slot = stream_slot(c, array, i);
            let stream = rd32(c, slot);
            if stream != 0 {
                gcall(c, op, [stream])?;
            }
            let count = sword(c, array.wrapping_add(SA_COUNT));
            i = i.wrapping_add(1);
            if !((sx(i) as i64) < count) {
                break;
            }
        }
    }
    Ok(())
}

// --- StreamArray wrappers. ---------------------------------------------------------------------

/// `void StreamArray_PauseAll(StreamArray* self)` (0x2aac98): pauses every non-null buffer.
pub fn stream_array_pause_all(c: &mut Cpu, array: u32) -> R<()> {
    for_each_buffer(c, array, STREAM_BUFFER_PAUSE)
}

/// `void StreamArray_ResumeAll(StreamArray* self)` (0x2aad08): resumes every non-null buffer.
pub fn stream_array_resume_all(c: &mut Cpu, array: u32) -> R<()> {
    for_each_buffer(c, array, STREAM_BUFFER_RESUME)
}

/// `int StreamArray_QueueFromBig(StreamArray* self, int idx, int a, int b, int c)` (0x2aadc0):
/// queue the request on the stream in slot `idx` (`StreamBuffer_QueueFromBig(stream, a, b, c)`),
/// or return -1 when the slot is empty. A full 64-bit callee answer is returned unchanged.
pub fn stream_array_queue_from_big(
    c: &mut Cpu,
    array: u32,
    index: u32,
    a: u32,
    b: u32,
    d: u32,
) -> R<u64> {
    let slot = stream_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(u64::MAX);
    }
    let _ = gcall(c, STREAM_BUFFER_QUEUE_FROM_BIG, [stream, a, b, d])?;
    Ok(c.g[V0][0])
}

/// `float StreamArray_GetRequestLength(StreamArray* self, int idx)` (0x2aaec0): the request
/// length of the stream in slot `idx`, or 0.0 for a negative (full 64-bit) index or an empty
/// slot. The result is in `f0`.
pub fn stream_array_get_request_length(c: &mut Cpu, array: u32, index: u64) -> R<FpuF32> {
    if (index as i64) < 0 {
        return Ok(FpuF32::ZERO);
    }
    let slot = stream_slot(c, array, index as u32);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(FpuF32::ZERO);
    }
    let _ = gcall(c, STREAM_BUFFER_GET_REQUEST_LENGTH, [stream])?;
    Ok(FpuF32(c.f[0]))
}

/// `bool StreamArray_HasBuffered(StreamArray* self, int idx, int min)` (0x2aaf08): whether the
/// stream in slot `idx` has at least `min` buffered; false for an empty slot.
pub fn stream_array_has_buffered(c: &mut Cpu, array: u32, index: u32, min: u32) -> R<u64> {
    let slot = stream_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(0);
    }
    let _ = gcall(c, STREAM_BUFFER_HAS_BUFFERED, [stream, min])?;
    Ok(c.g[V0][0])
}

/// `bool StreamArray_IsRequestPending(StreamArray* self, int idx)` (0x2aaf40): whether the
/// stream in slot `idx` has a request pending; false for an empty slot.
pub fn stream_array_is_request_pending(c: &mut Cpu, array: u32, index: u32) -> R<u64> {
    let slot = stream_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(0);
    }
    let _ = gcall(c, STREAM_BUFFER_IS_REQUEST_PENDING, [stream])?;
    Ok(c.g[V0][0])
}

/// `bool StreamArray_IsRequestDone(StreamArray* self, int handle)` (0x2aaf78): under the SND
/// lock, query the request status into a stack record, unlock, then read the record's state:
/// true when state is 3 (done) or the query's 64-bit result is negative.
pub fn stream_array_is_request_done(c: &mut Cpu, handle: u32) -> R<u64> {
    with_stack(c, 0x20, |c, local| {
        gcall(c, SND_LOCK, [])?;
        let _ = gcall(c, SNDSTRM_GET_REQUEST_STATUS, [handle, local])?;
        let code = c.g[V0][0];
        gcall(c, SND_UNLOCK, [])?;
        let state = rd32(c, local);
        Ok(((state == 3) || (code as i64) < 0) as u64)
    })
}

/// `bool StreamArray_IsRequestPlaying(StreamArray* self, int handle)` (0x2aafd0): the same
/// query, true when state is 2 (playing) and the 64-bit query result is non-negative.
pub fn stream_array_is_request_playing(c: &mut Cpu, handle: u32) -> R<u64> {
    with_stack(c, 0x20, |c, local| {
        gcall(c, SND_LOCK, [])?;
        let _ = gcall(c, SNDSTRM_GET_REQUEST_STATUS, [handle, local])?;
        let code = c.g[V0][0];
        gcall(c, SND_UNLOCK, [])?;
        let state = rd32(c, local);
        if state != 2 {
            return Ok(0);
        }
        Ok(((code as i64) >= 0) as u64)
    })
}

/// `void StreamArray_ClearPrebuffer(StreamArray* self, int idx)` (0x2ab060): clear the
/// prebuffer of the stream in slot `idx`; nothing for an empty slot.
pub fn stream_array_clear_prebuffer(c: &mut Cpu, array: u32, index: u32) -> R<()> {
    let slot = stream_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream != 0 {
        gcall(c, STREAM_BUFFER_CLEAR_PREBUFFER, [stream])?;
    }
    Ok(())
}

/// `void StreamArray_ClearPrebufferHandle(StreamArray* self, int idx, int handle)` (0x2ab098):
/// clear the prebuffer of request `handle` on the stream in slot `idx`; nothing for an empty
/// slot.
pub fn stream_array_clear_prebuffer_handle(
    c: &mut Cpu,
    array: u32,
    index: u32,
    handle: u32,
) -> R<()> {
    let slot = stream_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream != 0 {
        gcall(c, STREAM_BUFFER_CLEAR_PREBUFFER_HANDLE, [stream, handle])?;
    }
    Ok(())
}

/// `void StreamArray_SetStreamVolume(StreamArray* a, int idx, int vol)` (0x2ab0f0): the stream
/// in slot `idx` gets `vol` as its base volume; an empty slot does nothing.
pub fn stream_array_set_stream_volume(c: &mut Cpu, array: u32, index: u32, volume: u32) -> R<()> {
    let slot = stream_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream != 0 {
        gcall(c, STREAM_BUFFER_SET_BASE_VOLUME, [stream, volume])?;
    }
    Ok(())
}

/// `int StreamArray_SetStreamParam(StreamArray* a, int idx, int param)` (0x2ab1c8): the
/// stream's parameter setter runs and its full 64-bit answer is returned; -1 for an empty slot.
pub fn stream_array_set_stream_param(c: &mut Cpu, array: u32, index: u32, param: u32) -> R<u64> {
    let slot = stream_slot(c, array, index);
    let stream = rd32(c, slot);
    if stream == 0 {
        return Ok(u64::MAX);
    }
    let _ = gcall(c, STREAM_BUFFER_SET_STREAM_PARAM, [stream, param])?;
    Ok(c.g[V0][0])
}

/// `void SoundRequest_SetBankSample_2(SoundRequest* r, int bank, int sample)` (0x2abd38): the
/// sample goes to `+0x10` and the bank to `+0xc`.
pub fn sound_request_set_bank_sample_2(c: &mut Cpu, request: u32, bank: u32, sample: u32) {
    c.sw(request.wrapping_add(SRQ_SAMPLE), sample as u64);
    c.sw(request.wrapping_add(SRQ_BANK), bank as u64);
}

/// `void BankMonitorInstance_Pause(BankMonitorInstance* self)` (0x2acac8): unless the instance
/// is free or already fading, reset its pitch and volume to 0 and, for kind 2, pause its
/// sequence handle.
pub fn bank_monitor_instance_pause(c: &mut Cpu, this: u32) -> R<()> {
    let _ = gcall(c, BANK_MONITOR_INSTANCE_POLL_FREE, [this])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    if rd32(c, this.wrapping_add(BMI_FADING)) != 0 {
        return Ok(());
    }
    gcall(c, BANK_MONITOR_INSTANCE_SET_PITCH, [this, 0])?;
    gcall(c, BANK_MONITOR_INSTANCE_SET_VOLUME, [this, 0])?;
    if rd32(c, this.wrapping_add(BMI_KIND)) == 2 {
        let handle = rd32(c, this.wrapping_add(BMI_HANDLE));
        gcall(c, SNDMIDI_PAUSE, [handle])?;
    }
    Ok(())
}

/// `void StreamArray_dtor(StreamArray* self, int flags)` (0x002aa648): rewrite the vtables
/// (`0x483998`, `0x483b48`, `0x4839b8`; when `flags == 0` copies of the first two are built on
/// the stack and the objects point at them), destroy every non-null stream buffer, free the
/// table, and for flags bit 2/bit 1 release the parent object and its sound-manager reference
/// and, for bit 1, the stream array itself (`0x317e50`).
pub fn stream_array_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    with_stack(c, 0xb0, |c, local| {
        let root = rd32(c, this.wrapping_add(SA_PARENT));
        let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
        wr32(
            c,
            sub.wrapping_add(SOUND_MANAGER_REF_VTABLE),
            VT_STREAM_ARRAY,
        );
        let root = rd32(c, this.wrapping_add(SA_PARENT));
        wr32(c, root.wrapping_add(ROOT_VTABLE_B), VT_STREAM_ARRAY_ROOT);
        let root = rd32(c, this.wrapping_add(SA_PARENT));
        wr32(c, root.wrapping_add(ROOT_VTABLE_A), VT_STREAM_ARRAY_PARENT);
        if flags == 0 {
            // Stack copies of the two vtable sets, with the `this` deltas patched.
            copy_qwords(c, VT_STREAM_ARRAY, local, 4);
            copy_qwords(c, VT_STREAM_ARRAY_PARENT, local.wrapping_add(0x20), 7);
            let root = rd32(c, this.wrapping_add(SA_PARENT));
            let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
            let lhu_a = c.lhu(VT_STREAM_ARRAY.wrapping_add(8)) as u32;
            wr32(c, sub.wrapping_add(SOUND_MANAGER_REF_VTABLE), local);
            let root = rd32(c, this.wrapping_add(SA_PARENT));
            let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
            let delta = this.wrapping_sub(sub.wrapping_sub(0xc));
            c.sh(local.wrapping_add(8), lhu_a.wrapping_add(delta) as u64);
            wr32(
                c,
                root.wrapping_add(ROOT_VTABLE_A),
                local.wrapping_add(0x20),
            );
            let root = rd32(c, this.wrapping_add(SA_PARENT));
            let lhu_b = c.lhu(VT_STREAM_ARRAY_PARENT.wrapping_add(8)) as u32;
            let delta = this.wrapping_sub(root.wrapping_sub(0x14));
            c.sh(local.wrapping_add(0x28), lhu_b.wrapping_add(delta) as u64);
        }
        if sword(c, this.wrapping_add(SA_COUNT)) > 0 {
            let mut i: u32 = 0;
            loop {
                let slot = stream_slot(c, this, i);
                let stream = rd32(c, slot);
                if stream != 0 {
                    gcall(c, STREAM_BUFFER_DTOR, [stream, 3])?;
                }
                let count = sword(c, this.wrapping_add(SA_COUNT));
                i = i.wrapping_add(1);
                if !((sx(i) as i64) < count) {
                    break;
                }
            }
        }
        let table = rd32(c, this.wrapping_add(SA_BUFFERS));
        if table != 0 {
            gcall(c, EA_MEM_FREE, [table])?;
        }
        if flags & 2 != 0 {
            let array = rd32(c, this.wrapping_add(SA_PARENT));
            gcall(c, SOUND_ARRAY_RELEASE, [array, 0])?;
            let root = rd32(c, this.wrapping_add(SA_PARENT));
            let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
            gcall(c, SOUND_MANAGER_REF_DTOR, [sub, 0])?;
        }
        if flags & 1 != 0 {
            gcall(c, BUILTIN_DELETE, [this])?;
        }
        Ok(())
    })
}

/// `SSXAudioSystem_BaseDtor(self, flags)` (0x2ab478): rewrite the music/speech/crowd and the
/// sound-system vtable words (copies to the stack with patched `this` deltas when `flags == 0`),
/// run the speech/music/crowd destructors, then for bit 2 destroy the stream array, release the
/// parent and its sound-manager reference, and for bit 1 free the audio system itself.
pub fn ssx_audio_system_base_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    with_stack(c, 0xf0, |c, local| {
        wr32(c, this.wrapping_add(AUDIO_SPEECH_VTABLE), VT_AUDIO_SPEECH);
        wr32(c, this.wrapping_add(AUDIO_BANK_VTABLE), VT_AUDIO_BANK);
        wr32(c, this.wrapping_add(AUDIO_MUSIC_VTABLE), VT_AUDIO_SFX);
        let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
        let root = rd32(c, x);
        let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
        wr32(
            c,
            sub.wrapping_add(SOUND_MANAGER_REF_VTABLE),
            VT_AUDIO_STREAM,
        );
        let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
        let root = rd32(c, x);
        wr32(c, root.wrapping_add(ROOT_VTABLE_B), VT_AUDIO_MUSIC);
        let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
        let root = rd32(c, x);
        wr32(c, root.wrapping_add(ROOT_VTABLE_A), VT_AUDIO_CROWD);
        if flags == 0 {
            copy_qwords(c, VT_AUDIO_STREAM, local, 4);
            copy_qwords(c, VT_AUDIO_MUSIC, local.wrapping_add(0x20), 8);
            copy_qwords(c, VT_AUDIO_CROWD, local.wrapping_add(0x60), 7);
            let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
            let root = rd32(c, x);
            let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
            let lhu_stream = c.lhu(VT_AUDIO_STREAM.wrapping_add(8)) as u32;
            wr32(c, sub.wrapping_add(SOUND_MANAGER_REF_VTABLE), local);
            let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
            let root = rd32(c, x);
            let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
            let delta = this.wrapping_sub(sub.wrapping_sub(0x5728));
            c.sh(local.wrapping_add(8), lhu_stream.wrapping_add(delta) as u64);
            let root = rd32(c, x);
            wr32(
                c,
                root.wrapping_add(ROOT_VTABLE_B),
                local.wrapping_add(0x20),
            );
            let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
            let root = rd32(c, x);
            let delta_base = this.wrapping_sub(root.wrapping_sub(0x5730));
            let lhu_m1 = c.lhu(VT_AUDIO_MUSIC.wrapping_add(8)) as u32;
            let lhu_m2 = c.lhu(VT_AUDIO_MUSIC.wrapping_add(0x28)) as u32;
            c.sh(
                local.wrapping_add(0x28),
                lhu_m1.wrapping_add(delta_base) as u64,
            );
            c.sh(
                local.wrapping_add(0x48),
                lhu_m2.wrapping_add(delta_base) as u64,
            );
            wr32(
                c,
                root.wrapping_add(ROOT_VTABLE_A),
                local.wrapping_add(0x60),
            );
            let lhu_crowd = c.lhu(VT_AUDIO_CROWD.wrapping_add(8)) as u32;
            c.sh(
                local.wrapping_add(0x68),
                lhu_crowd.wrapping_add(delta_base) as u64,
            );
        }
        gcall(c, SPEECH_SYSTEM_DTOR, [this.wrapping_add(AUDIO_SPEECH), 0])?;
        gcall(
            c,
            MUSIC_PLAYER_DTOR,
            [this.wrapping_add(AUDIO_STREAM_ARRAY), 0],
        )?;
        gcall(c, CROWD_AUDIO_DTOR, [this, 0])?;
        if flags & 2 != 0 {
            let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
            gcall(c, STREAM_ARRAY_DTOR, [x, 0])?;
            let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
            let root = rd32(c, x);
            gcall(c, SOUND_ARRAY_RELEASE, [root, 0])?;
            let x = rd32(c, this.wrapping_add(AUDIO_STREAM_ARRAY));
            let root = rd32(c, x);
            let sub = rd32(c, root.wrapping_add(ROOT_SOUND_MANAGER_REF));
            gcall(c, SOUND_MANAGER_REF_DTOR, [sub, 0])?;
        }
        if flags & 1 != 0 {
            gcall(c, BUILTIN_DELETE, [this])?;
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! void_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done_void(c, ra, r);
        }
    };
}

macro_rules! u64_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done_u64(c, ra, r);
        }
    };
}

void_adapter!(a_stream_array_pause_all, stream_array_pause_all, 0);
void_adapter!(a_stream_array_resume_all, stream_array_resume_all, 0);
u64_adapter!(
    a_stream_array_queue_from_big,
    stream_array_queue_from_big,
    0,
    1,
    2,
    3,
    4
);

fn a_stream_array_get_request_length(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_array_get_request_length(c, arg(c, 0), arg64(c, 1));
    done_f(c, ra, r);
}

u64_adapter!(
    a_stream_array_has_buffered,
    stream_array_has_buffered,
    0,
    1,
    2
);
u64_adapter!(
    a_stream_array_is_request_pending,
    stream_array_is_request_pending,
    0,
    1
);

#[allow(dead_code)]
fn a_stream_array_is_request_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_array_is_request_done(c, arg(c, 1));
    done_u64(c, ra, r);
}

#[allow(dead_code)]
fn a_stream_array_is_request_playing(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_array_is_request_playing(c, arg(c, 1));
    done_u64(c, ra, r);
}

void_adapter!(
    a_stream_array_clear_prebuffer,
    stream_array_clear_prebuffer,
    0,
    1
);
void_adapter!(
    a_stream_array_clear_prebuffer_handle,
    stream_array_clear_prebuffer_handle,
    0,
    1,
    2
);
void_adapter!(
    a_stream_array_set_stream_volume,
    stream_array_set_stream_volume,
    0,
    1,
    2
);
u64_adapter!(
    a_stream_array_set_stream_param,
    stream_array_set_stream_param,
    0,
    1,
    2
);

fn a_sound_request_set_bank_sample_2(c: &mut Cpu) {
    sound_request_set_bank_sample_2(c, arg(c, 0), arg(c, 1), arg(c, 2));
    c.pc = c.g[RA][0] as u32;
}

void_adapter!(
    a_bank_monitor_instance_pause,
    bank_monitor_instance_pause,
    0
);

fn a_stream_array_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_array_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_base_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_ac98,
        a_stream_array_pause_all,
        "StreamArray_PauseAll",
    ),
    (
        0x002a_ad08,
        a_stream_array_resume_all,
        "StreamArray_ResumeAll",
    ),
    (
        0x002a_adc0,
        a_stream_array_queue_from_big,
        "StreamArray_QueueFromBig",
    ),
    (
        0x002a_aec0,
        a_stream_array_get_request_length,
        "StreamArray_GetRequestLength",
    ),
    (
        0x002a_af08,
        a_stream_array_has_buffered,
        "StreamArray_HasBuffered",
    ),
    (
        0x002a_af40,
        a_stream_array_is_request_pending,
        "StreamArray_IsRequestPending",
    ),
    (
        0x002a_b060,
        a_stream_array_clear_prebuffer,
        "StreamArray_ClearPrebuffer",
    ),
    (
        0x002a_b098,
        a_stream_array_clear_prebuffer_handle,
        "StreamArray_ClearPrebufferHandle",
    ),
    (
        0x002a_b0f0,
        a_stream_array_set_stream_volume,
        "StreamArray_SetStreamVolume",
    ),
    (
        0x002a_b1c8,
        a_stream_array_set_stream_param,
        "StreamArray_SetStreamParam",
    ),
    (
        0x002a_bd38,
        a_sound_request_set_bank_sample_2,
        "SoundRequest_SetBankSample_2",
    ),
    (
        0x002a_cac8,
        a_bank_monitor_instance_pause,
        "BankMonitorInstance_Pause",
    ),
    (0x002a_a648, a_stream_array_dtor, "StreamArray_dtor"),
    (
        0x002a_b478,
        a_ssx_audio_system_base_dtor,
        "SSXAudioSystem_BaseDtor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `streamsys_4`).
    const GATE: u32 = DATA + 0x25d0;
    const MAGIC: u32 = 0x5e20_004e;

    // Script/counter/result words: DATA + 0x10000 .. 0x10200.
    const RES: u32 = DATA + 0x10000;
    const COUNTER: u32 = DATA + 0x10004;
    const SCRIPT: u32 = DATA + 0x10040;
    const STATUS_STATE_W: u32 = DATA + 0x10140;
    const STATUS_CODE_W: u32 = DATA + 0x10144;
    const POLL_FREE_W: u32 = DATA + 0x10148;

    // Fixture objects: DATA + 0x20000 .. 0x30000 (the audio object spans up to +0x571c).
    const ARRAY: u32 = DATA + 0x20000;
    const TABLE: u32 = DATA + 0x20100;
    const STREAMS: u32 = DATA + 0x21000;
    const OBJECT: u32 = DATA + 0x22000;
    const SA_SELF: u32 = DATA + 0x26000;
    const ROOT: u32 = DATA + 0x27000;
    const SUB: u32 = DATA + 0x28000;
    const MONITOR: u32 = DATA + 0x2a000;
    const REQUEST: u32 = DATA + 0x2b000;
    const AUDIO: u32 = DATA + 0x20000;
    const AUDIO_SA: u32 = DATA + 0x26000;

    // Real rodata vtable words (orig/SLUS_207.72) the destructors copy when flags == 0.
    const RODATA_SA_A: [u32; 8] = [
        0x0000_fff4,
        0x0000_0000,
        0x0000_fff4,
        0x002a_a648,
        0x0000_0000,
        0x002a_df80,
        0x0000_0000,
        0x0000_0000,
    ];
    const RODATA_SA_B: [u32; 14] = [
        0x0000_ffec,
        0x0000_0000,
        0x0000_ffec,
        0x002a_a648,
        0x0000_0000,
        0x0028_beb8,
        0x0000_0000,
        0x0028_bee0,
        0x0000_0000,
        0x0028_bf10,
        0x0000_0000,
        0x0028_bf38,
        0x0000_0000,
        0x0000_0000,
    ];
    const RODATA_AUDIO_A: [u32; 8] = [
        0x0000_a8d8,
        0x0000_0000,
        0x0000_a8d8,
        0x002a_b478,
        0x0000_0000,
        0x002a_df80,
        0x0000_0000,
        0x0000_0000,
    ];
    const RODATA_AUDIO_B: [u32; 16] = [
        0x0000_a6f8,
        0x0000_0000,
        0x0000_a6f8,
        0x002a_b8e8,
        0x0000_0000,
        0x002a_d3c0,
        0x0000_0000,
        0x002a_d410,
        0x0000_0000,
        0x002a_d4d8,
        0x0000_a6f8,
        0x002a_b7a0,
        0x0000_0000,
        0x0041_1530,
        0x0000_0000,
        0x0000_0000,
    ];
    const RODATA_AUDIO_C: [u32; 14] = [
        0x0000_a8d0,
        0x0000_0000,
        0x0000_a8d0,
        0x002a_b478,
        0x0000_0000,
        0x0028_beb8,
        0x0000_0000,
        0x0028_bee0,
        0x0000_0000,
        0x0028_bf10,
        0x0000_0000,
        0x0028_bf38,
        0x0000_0000,
        0x0000_0000,
    ];

    fn write_words(c: &mut Cpu, base: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(base.wrapping_add(4 * i as u32), *w);
        }
    }

    fn write_dtor_rodata(c: &mut Cpu) {
        write_words(c, 0x0048_3998, &RODATA_SA_A);
        write_words(c, 0x0048_39b8, &RODATA_SA_B);
    }

    fn write_audio_rodata(c: &mut Cpu) {
        write_words(c, 0x0048_37d8, &RODATA_AUDIO_A);
        write_words(c, 0x0048_3760, &RODATA_AUDIO_B);
        write_words(c, 0x0048_37a0, &RODATA_AUDIO_C);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn next_script(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        c.bus.read32(SCRIPT + 4 * (n % 64))
    }

    fn ans_zero(_c: &mut Cpu) -> u32 {
        0
    }

    fn ans_script(c: &mut Cpu) -> u32 {
        next_script(c)
    }

    fn ans_poll_free(c: &mut Cpu) -> u32 {
        c.bus.read32(POLL_FREE_W)
    }

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, $ans:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                let v = $ans(c);
                c.g[V0][0] = sx(v);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    gated_fake!(fake_002a9df0, s08, f_002a9df0__generated, ans_zero);
    gated_fake!(fake_002a9f30, s08, f_002a9f30__generated, ans_zero);
    gated_fake!(fake_002aa150, s08, f_002aa150__generated, ans_script);
    gated_fake!(fake_002aa188, s08, f_002aa188__generated, ans_script);
    gated_fake!(fake_002aa1e8, s08, f_002aa1e8__generated, ans_zero);
    gated_fake!(fake_002aa240, s08, f_002aa240__generated, ans_zero);
    gated_fake!(fake_002aa2b0, s08, f_002aa2b0__generated, ans_zero);
    gated_fake!(fake_002aa2e8, s08, f_002aa2e8__generated, ans_zero);
    gated_fake!(fake_002aa398, s08, f_002aa398__generated, ans_script);
    gated_fake!(fake_002aa448, s08, f_002aa448__generated, ans_script);
    gated_fake!(fake_002aa648, s08, f_002aa648__generated, ans_zero);
    gated_fake!(fake_002a6b50, s08, f_002a6b50__generated, ans_zero);
    gated_fake!(fake_002abb80, s08, f_002abb80__generated, ans_poll_free);
    gated_fake!(fake_002abe78, s08, f_002abe78__generated, ans_zero);
    gated_fake!(fake_002abf60, s08, f_002abf60__generated, ans_zero);
    gated_fake!(fake_002adee8, s08, f_002adee8__generated, ans_zero);
    gated_fake!(fake_002b0ae8, s08, f_002b0ae8__generated, ans_zero);
    gated_fake!(fake_002b3398, s08, f_002b3398__generated, ans_zero);
    gated_fake!(fake_0028bb10, s07, f_0028bb10__generated, ans_zero);
    gated_fake!(fake_00317e50, s10, f_00317e50__generated, ans_zero);
    gated_fake!(fake_00317e98, s10, f_00317e98__generated, ans_zero);
    gated_fake!(fake_003b58a0, s13, f_003b58a0__generated, ans_zero);
    gated_fake!(fake_003b58d8, s13, f_003b58d8__generated, ans_zero);
    gated_fake!(fake_003b9d00, s13, f_003b9d00__generated, ans_zero);

    /// A float-returning callee: the answer bits are the next script word in `f0`.
    fn fake_002aa260_float(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_002aa260_float),
                ssx3_ee::s08::f_002aa260__generated,
            );
        }
        c.f[0] = next_script(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SNDSTRM_GetRequestStatus`: fills the caller's four-word record and answers the code.
    fn fake_003b7c40_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_003b7c40_status),
                ssx3_ee::s13::f_003b7c40__generated,
            );
        }
        let out = c.g[A1][0] as u32;
        let state = c.bus.read32(STATUS_STATE_W);
        let code = c.bus.read32(STATUS_CODE_W);
        c.sw(out, state as u64);
        c.sw(out.wrapping_add(4), 0);
        c.sw(out.wrapping_add(8), 0);
        c.sw(out.wrapping_add(0xc), 0);
        c.g[V0][0] = sx(code);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A9DF0),
                fake_002a9df0,
                prev_cell(fake_002a9df0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A9F30),
                fake_002a9f30,
                prev_cell(fake_002a9f30),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA150),
                fake_002aa150,
                prev_cell(fake_002aa150),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA188),
                fake_002aa188,
                prev_cell(fake_002aa188),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA1E8),
                fake_002aa1e8,
                prev_cell(fake_002aa1e8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA240),
                fake_002aa240,
                prev_cell(fake_002aa240),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA260),
                fake_002aa260_float,
                prev_cell(fake_002aa260_float),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA2B0),
                fake_002aa2b0,
                prev_cell(fake_002aa2b0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA2E8),
                fake_002aa2e8,
                prev_cell(fake_002aa2e8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA398),
                fake_002aa398,
                prev_cell(fake_002aa398),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA448),
                fake_002aa448,
                prev_cell(fake_002aa448),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA648),
                fake_002aa648,
                prev_cell(fake_002aa648),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A6B50),
                fake_002a6b50,
                prev_cell(fake_002a6b50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ABB80),
                fake_002abb80,
                prev_cell(fake_002abb80),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ABE78),
                fake_002abe78,
                prev_cell(fake_002abe78),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ABF60),
                fake_002abf60,
                prev_cell(fake_002abf60),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ADEE8),
                fake_002adee8,
                prev_cell(fake_002adee8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B0AE8),
                fake_002b0ae8,
                prev_cell(fake_002b0ae8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B3398),
                fake_002b3398,
                prev_cell(fake_002b3398),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028BB10),
                fake_0028bb10,
                prev_cell(fake_0028bb10),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_00317e50,
                prev_cell(fake_00317e50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_00317e98,
                prev_cell(fake_00317e98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_003b58a0,
                prev_cell(fake_003b58a0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_003b58d8,
                prev_cell(fake_003b58d8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B7C40),
                fake_003b7c40_status,
                prev_cell(fake_003b7c40_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B9D00),
                fake_003b9d00,
                prev_cell(fake_003b9d00),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0][i]][0] = sx(*v);
        }
    }

    /// A `StreamArray` with a table of `STREAMS` slots (some null) and random stream data.
    fn setup_array(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(ARRAY.wrapping_add(SA_BUFFERS), TABLE);
        fill(c, r, STREAMS, 0x80);
        for i in 0..8u32 {
            let stream = if (seed + i) % 3 == 0 {
                0
            } else {
                STREAMS + 0x40 * (i % 4)
            };
            c.bus.write32(TABLE.wrapping_add(4 * i), stream);
        }
    }

    fn reset_script(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(COUNTER, 0);
        for i in 0..64u32 {
            c.bus.write32(SCRIPT.wrapping_add(4 * i), r.next_u32());
        }
    }

    /// A scrambled machine at `entry`, fakes armed, a fresh script, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                reset_script(c, &mut r);
                c.bus.write64(RES, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    // --- StreamArray_PauseAll / ResumeAll. -----------------------------------------------------
    // Branches: count <= 0 (0, 0xffffffff), count > 0 with null and non-null slots.

    #[test]
    fn stream_array_pause_all_boundary() {
        run(
            ssx3_ee::s08::f_002aac98__generated,
            a_stream_array_pause_all,
            0x002a_ac98,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let count = [0u32, 1, 2, 3, 4, 0xffff_ffff][(seed % 6) as usize];
                c.bus.write32(ARRAY.wrapping_add(SA_COUNT), count);
                c.g[A0][0] = sx(ARRAY);
            },
        );
    }

    #[test]
    fn stream_array_resume_all_boundary() {
        run(
            ssx3_ee::s08::f_002aad08__generated,
            a_stream_array_resume_all,
            0x002a_ad08,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let count = [0u32, 1, 2, 3, 4, 0xffff_ffff][(seed % 6) as usize];
                c.bus.write32(ARRAY.wrapping_add(SA_COUNT), count);
                c.g[A0][0] = sx(ARRAY);
            },
        );
    }

    // --- StreamArray_QueueFromBig. -------------------------------------------------------------
    // Branches: empty slot (-1), non-null slot with scripted result; index 0..3.

    v0_pair!(
        old_sa_queue_from_big,
        new_sa_queue_from_big,
        ssx3_ee::s08::f_002aadc0__generated,
        a_stream_array_queue_from_big
    );

    #[test]
    fn stream_array_queue_from_big_boundary() {
        run(
            old_sa_queue_from_big,
            new_sa_queue_from_big,
            0x002a_adc0,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let index = seed % 4;
                set_args(c, &[ARRAY, index, r.next_u32(), r.next_u32(), r.next_u32()]);
            },
        );
    }

    // --- StreamArray_GetRequestLength. ---------------------------------------------------------
    // Branches: negative full 64-bit index, empty slot, non-null slot with scripted f0 bits;
    // noncanonical positive high word with a small low word.

    fn old_sa_get_request_length(c: &mut Cpu) {
        ssx3_ee::s08::f_002aaec0__generated(c);
        c.bus.write32(RES, c.f[0]);
    }
    fn new_sa_get_request_length(c: &mut Cpu) {
        a_stream_array_get_request_length(c);
        c.bus.write32(RES, c.f[0]);
    }

    #[test]
    fn stream_array_get_request_length_boundary() {
        run(
            old_sa_get_request_length,
            new_sa_get_request_length,
            0x002a_aec0,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let index = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff_ffff_ffff,
                    5 => 0xffff_ffff_0000_0001,
                    6 => 0x0000_0001_0000_0002,
                    _ => 0x0000_0000_0000_0000,
                };
                c.g[A0][0] = sx(ARRAY);
                c.g[A1][0] = index;
                let _ = r;
            }, // (the fixture ignores the RNG here)
        );
    }

    // --- StreamArray_HasBuffered. --------------------------------------------------------------
    // Branches: empty slot (0), non-null slot with scripted result; min values around 0.

    v0_pair!(
        old_sa_has_buffered,
        new_sa_has_buffered,
        ssx3_ee::s08::f_002aaf08__generated,
        a_stream_array_has_buffered
    );

    #[test]
    fn stream_array_has_buffered_boundary() {
        run(
            old_sa_has_buffered,
            new_sa_has_buffered,
            0x002a_af08,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let index = seed % 4;
                let min = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                set_args(c, &[ARRAY, index, min]);
            },
        );
    }

    // --- StreamArray_IsRequestPending. ---------------------------------------------------------
    // Branches: empty slot (0), non-null slot with scripted result.

    v0_pair!(
        old_sa_is_request_pending,
        new_sa_is_request_pending,
        ssx3_ee::s08::f_002aaf40__generated,
        a_stream_array_is_request_pending
    );

    #[test]
    fn stream_array_is_request_pending_boundary() {
        run(
            old_sa_is_request_pending,
            new_sa_is_request_pending,
            0x002a_af40,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let index = seed % 4;
                set_args(c, &[ARRAY, index]);
            },
        );
    }

    // --- StreamArray_IsRequestDone / IsRequestPlaying. -----------------------------------------
    // Branches: state 3 / non-3 with both signs of the 64-bit query code; playing state 2 /
    // non-2 with both signs; handles of both signs.

    v0_pair!(
        old_sa_is_request_done,
        new_sa_is_request_done,
        ssx3_ee::s08::f_002aaf78__generated,
        a_stream_array_is_request_done
    );

    #[test]
    fn stream_array_is_request_done_boundary() {
        run(
            old_sa_is_request_done,
            new_sa_is_request_done,
            0x002a_af78,
            80,
            &|c, r, seed| {
                let state = [3u32, 0, 1, 2][(seed % 4) as usize];
                let code = [0u32, 1, 0xffff_ffff, 0x8000_0000][((seed / 4) % 4) as usize];
                c.bus.write32(STATUS_STATE_W, state);
                c.bus.write32(STATUS_CODE_W, code);
                let handle = [0u32, 0x10, 0xffff_ffff, 0x7fff_ffff][((seed / 16) % 4) as usize];
                c.g[A0][0] = sx(OBJECT);
                c.g[A1][0] = sx(handle);
                fill(c, r, OBJECT, 8);
            },
        );
    }

    v0_pair!(
        old_sa_is_request_playing,
        new_sa_is_request_playing,
        ssx3_ee::s08::f_002aafd0__generated,
        a_stream_array_is_request_playing
    );

    #[test]
    fn stream_array_is_request_playing_boundary() {
        run(
            old_sa_is_request_playing,
            new_sa_is_request_playing,
            0x002a_afd0,
            80,
            &|c, r, seed| {
                let state = [2u32, 0, 1, 3][(seed % 4) as usize];
                let code = [0u32, 1, 0xffff_ffff, 0x8000_0000][((seed / 4) % 4) as usize];
                c.bus.write32(STATUS_STATE_W, state);
                c.bus.write32(STATUS_CODE_W, code);
                let handle = [0u32, 0x10, 0xffff_ffff, 0x7fff_ffff][((seed / 16) % 4) as usize];
                c.g[A0][0] = sx(OBJECT);
                c.g[A1][0] = sx(handle);
                fill(c, r, OBJECT, 8);
            },
        );
    }

    // --- StreamArray_ClearPrebuffer / ClearPrebufferHandle. ------------------------------------
    // Branches: empty slot (no call), non-null slot with handle argument.

    #[test]
    fn stream_array_clear_prebuffer_boundary() {
        run(
            ssx3_ee::s08::f_002ab060__generated,
            a_stream_array_clear_prebuffer,
            0x002a_b060,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                set_args(c, &[ARRAY, seed % 4]);
            },
        );
    }

    #[test]
    fn stream_array_clear_prebuffer_handle_boundary() {
        run(
            ssx3_ee::s08::f_002ab098__generated,
            a_stream_array_clear_prebuffer_handle,
            0x002a_b098,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let handle = match seed % 4 {
                    0 => 0,
                    1 => 0x1234,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                set_args(c, &[ARRAY, seed % 4, handle]);
            },
        );
    }

    // --- StreamArray_SetStreamVolume / SetStreamParam. -----------------------------------------
    // Branches: empty slot (no call / -1), non-null slot with the volume / scripted result.

    #[test]
    fn stream_array_set_stream_volume_boundary() {
        run(
            ssx3_ee::s08::f_002ab0f0__generated,
            a_stream_array_set_stream_volume,
            0x002a_b0f0,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                let volume = match seed % 5 {
                    0 => 0,
                    1 => 127,
                    2 => 128,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                set_args(c, &[ARRAY, seed % 4, volume]);
            },
        );
    }

    v0_pair!(
        old_sa_set_stream_param,
        new_sa_set_stream_param,
        ssx3_ee::s08::f_002ab1c8__generated,
        a_stream_array_set_stream_param
    );

    #[test]
    fn stream_array_set_stream_param_boundary() {
        run(
            old_sa_set_stream_param,
            new_sa_set_stream_param,
            0x002a_b1c8,
            120,
            &|c, r, seed| {
                setup_array(c, r, seed);
                set_args(c, &[ARRAY, seed % 4, r.next_u32()]);
            },
        );
    }

    // --- SoundRequest_SetBankSample_2. ---------------------------------------------------------
    // Leaf: no calls; both stores (sample at +0x10, bank at +0xc) in order.

    #[test]
    fn sound_request_set_bank_sample_2_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002abd38__generated,
            a_sound_request_set_bank_sample_2,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002a_bd38, 0);
                c.pc = 0x002a_bd38;
                fill(c, &mut r, REQUEST, 0x60);
                let req = REQUEST + 0x10 * (seed % 4);
                c.g[A0][0] = sx(req);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BankMonitorInstance_Pause. ------------------------------------------------------------
    // Branches: PollFree nonzero (early return); PollFree zero + fading nonzero; both zero with
    // kind != 2 (pitch/volume reset only) and kind == 2 (also the sequence-handle pause call).

    #[test]
    fn bank_monitor_instance_pause_boundary() {
        run(
            ssx3_ee::s08::f_002acac8__generated,
            a_bank_monitor_instance_pause,
            0x002a_cac8,
            80,
            &|c, r, seed| {
                fill(c, r, MONITOR, 0x40);
                match seed % 4 {
                    0 => {
                        c.bus.write32(POLL_FREE_W, r.next_u32() | 1);
                    }
                    1 => {
                        c.bus.write32(POLL_FREE_W, 0);
                        c.bus
                            .write32(MONITOR.wrapping_add(BMI_FADING), r.next_u32() | 1);
                    }
                    2 => {
                        c.bus.write32(POLL_FREE_W, 0);
                        c.bus.write32(MONITOR.wrapping_add(BMI_FADING), 0);
                        c.bus.write32(MONITOR.wrapping_add(BMI_KIND), 1);
                    }
                    _ => {
                        c.bus.write32(POLL_FREE_W, 0);
                        c.bus.write32(MONITOR.wrapping_add(BMI_FADING), 0);
                        c.bus.write32(MONITOR.wrapping_add(BMI_KIND), 2);
                    }
                }
                c.g[A0][0] = sx(MONITOR);
            },
        );
    }

    // --- StreamArray_dtor. ---------------------------------------------------------------------
    // Branches: flags == 0 (stack vtable copies with patched deltas), flags != 0 (rodata vtable
    // words); flags bits 1/2/4 and high-word-only nonzero; count <= 0 / > 0 with null and
    // non-null buffers; null and non-null table pointers.

    #[test]
    fn stream_array_dtor_boundary() {
        run(
            ssx3_ee::s08::f_002aa648__generated,
            a_stream_array_dtor,
            0x002a_a648,
            120,
            &|c, r, seed| {
                write_dtor_rodata(c);
                fill(c, r, SA_SELF, 0x20);
                fill(c, r, ROOT, 0x300);
                fill(c, r, SUB, 0x40);
                fill(c, r, TABLE, 0x40);
                fill(c, r, STREAMS, 0x100);
                c.bus.write32(SA_SELF, ROOT);
                c.bus
                    .write32(ROOT.wrapping_add(ROOT_SOUND_MANAGER_REF), SUB);
                let count = [0u32, 1, 2, 3, 4, 0xffff_ffff][(seed % 6) as usize];
                c.bus.write32(SA_SELF.wrapping_add(SA_COUNT), count);
                let table = if seed % 9 == 0 { 0 } else { TABLE };
                c.bus.write32(SA_SELF.wrapping_add(SA_BUFFERS), table);
                for i in 0..6u32 {
                    let stream = if (seed + i) % 3 == 0 {
                        0
                    } else {
                        STREAMS + 0x40 * (i % 4)
                    };
                    c.bus.write32(TABLE.wrapping_add(4 * i), stream);
                }
                let flags: u64 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x1_0000_0000,
                    5 => 0xffff_ffff_ffff_ffff,
                    6 => 4,
                    _ => 0,
                };
                c.g[A0][0] = sx(SA_SELF);
                c.g[A1][0] = flags;
            },
        );
    }

    // --- SSXAudioSystem_BaseDtor. --------------------------------------------------------------
    // Branches: flags == 0 (three stack vtable copies with patched deltas), flags != 0; flags
    // bits 1/2/4 and high-word-only nonzero; speech/music/crowd destructors always run.

    #[test]
    fn ssx_audio_system_base_dtor_boundary() {
        run(
            ssx3_ee::s08::f_002ab478__generated,
            a_ssx_audio_system_base_dtor,
            0x002a_b478,
            100,
            &|c, r, seed| {
                write_audio_rodata(c);
                fill(c, r, AUDIO_SA, 0x20);
                fill(c, r, ROOT, 0x300);
                fill(c, r, SUB, 0x40);
                c.bus
                    .write32(AUDIO.wrapping_add(AUDIO_STREAM_ARRAY), AUDIO_SA);
                c.bus.write32(AUDIO_SA, ROOT);
                c.bus
                    .write32(ROOT.wrapping_add(ROOT_SOUND_MANAGER_REF), SUB);
                let flags: u64 = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0x1_0000_0000,
                    5 => 0xffff_ffff_ffff_ffff,
                    6 => 4,
                    _ => 0,
                };
                c.g[A0][0] = sx(AUDIO);
                c.g[A1][0] = flags;
            },
        );
    }
}
