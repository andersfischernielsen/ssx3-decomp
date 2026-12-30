//! `soundsys_7` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-7`): the crowd-audio
//! instance/source wrappers, `CrowdAudio_Unload`, the crowd voice dispatchers,
//! `CrowdAudio_PushPlayParams`, and the ini-parser character/line/section/value helpers.
//!
//! The crowd-audio and parser objects stay in guest RAM at their game addresses and layouts,
//! through the named offsets below. Calls to every other function stay `gcall` by address so
//! the call logs match the generated bodies; `CrowdAudio_RemoveSource` and
//! `CrowdAudio_SetSourceParam` fold the same-unit `CrowdAudio_DecodeSourceHandle` leaf into a
//! pure Rust core (their old bodies passed a private stack out-record to it) and their boundary
//! tests map that one internal call record out while keeping the downstream call and its
//! arguments compared.
//!
//! `IniParser` is also an owned Rust value ([`IniParser`]: the file buffer stays a guest
//! allocation, the size, cursor and token buffer are Rust). Its methods are the whole legacy ini
//! reader without guest calls (`open` is in `ssxaudio_2`, `close` in `bankmonitor`); the guest-
//! pointer functions below stay installed for the register-level callers that still hold a
//! parser object on a private stack.
//!
//! Floats: the instance fade/volume clamps compare through `FpuF32` (PS2 FPU total order) and
//! keep the exact constants (`0x3e800000`); no float arithmetic is computed.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, event
//! delivery in the list loops, and stale argument registers for callees that ignore them.
//! Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::sound_state::{change_crowd, read_crowd};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, CROWD_SYS, SsxAudio, audio_vbase, read_audio_base, with_audio_base,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CROWD_INSTANCE_PLAY_TRICK: u32 = 0x002a_64a0;
const CROWD_INSTANCE_PLAY_FALL: u32 = 0x002a_6648;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `CrowdAudio` object fields.
const CROWD_STOP_HANDLE_GP: u32 = 0x608;
#[cfg(test)]
const CROWD_SOURCES: u32 = 0x20;
#[cfg(test)]
const CROWD_SOURCE_SIZE: u32 = 0xc;
#[cfg(test)]
const CROWD_VOICES: u32 = 0x18;
const CROWD_VOICE_SIZE: u32 = 0x190;
#[cfg(test)]
const CROWD_INSTANCE_SOURCES: u32 = 0xd4;
#[cfg(test)]
const CROWD_INSTANCE_QUEUED: u32 = 0x170;
#[cfg(test)]
const CROWD_INSTANCE_HANDLE: u32 = 0x174;
#[cfg(test)]
const CROWD_INSTANCE_FIELD_178: u32 = 0x178;
#[cfg(test)]
const CROWD_INSTANCE_STATE: u32 = 0x180;
#[cfg(test)]
const CROWD_INSTANCE_VOLUME: u32 = 0x188;
#[cfg(test)]
const CROWD_INSTANCE_FIELD_18C: u32 = 0x18c;
const CROWD_SOUND_MANAGER_REF: u32 = 0x1d8;
#[cfg(test)]
const CROWD_INSTANCE_COUNT: u32 = 0x18;

/// `CrowdAudio` sample lists: `crowd_data[i]` is at `this + 0x1c + 0x54 * i`, its `trick`,
/// `fall` and `anticipate` lists at +0, +0x18 and +0x30.
const CROWD_DATA: u32 = 0x1c;
const CROWD_LIST_SIZE: u32 = 0x54;
const CROWD_INTENSITIES: usize = 3;

/// The crowd instance array (`mpCrowdInstances`) of the `CrowdAudio` at `this`.
fn crowd_instances(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, CROWD_SYS, |a| a.crowd_instances)
}

/// `CrowdAudio_PushPlayParams` object (`S0`) and its `S1 = S0 + 0x1d8` sub-object.
const PP_SOURCE: u32 = 0x1dc;
#[cfg(test)]
const PP_COUNT: u32 = 0x1f4;
const PP_SUB: u32 = 0x1d8;
const PP_SAVE_1FC: u32 = 0x1fc;
#[cfg(test)]
const PP_ARRAY_34: u32 = 0x34;
#[cfg(test)]
const PP_ARRAY_38: u32 = 0x38;
#[cfg(test)]
const PP_ARRAY_3C: u32 = 0x3c;
#[cfg(test)]
const PP_ARRAY_60: u32 = 0x60;
#[cfg(test)]
const PP_ARRAY_64: u32 = 0x64;
#[cfg(test)]
const PP_ARRAY_68: u32 = 0x68;
#[cfg(test)]
const PP_ARRAY_6C: u32 = 0x6c;
#[cfg(test)]
const PP_ARRAY_70: u32 = 0x70;
#[cfg(test)]
const PP_ARRAY_74: u32 = 0x74;
#[cfg(test)]
const PP_ARRAY_78: u32 = 0x78;
#[cfg(test)]
const PP_ARRAY_7C: u32 = 0x7c;
#[cfg(test)]
const PP_ARRAY_80: u32 = 0x80;
#[cfg(test)]
const PP_ARRAY_84: u32 = 0x84;
const PP_ENTRY_SIZE: u32 = 0x18;
const PP_EMBEDDED: u32 = 0x40;

/// `IniParser` object fields (cursor at `+8`, token/string buffer at `+0xc`).
const INI_CURSOR: u32 = 8;
const INI_BUFFER: u32 = 0xc;

/// The literal strings the parser expects (`orig/SLUS_207.72` `.rodata`): `"` and `"="`.
const STR_QUOTE: u32 = 0x004a_3728;
const STR_EQUALS: u32 = 0x004a_3740;

/// The FPU half-ish clamp constant used by the crowd volume paths (`0x3e800000`).
const CROWD_VOLUME_CLAMP: u32 = 0x3e80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `A0 = *(*(gp + 0x608)) + 0x1d8`: the bank-monitor sub-object argument (the crowd system's
/// first word is the audio system's `cBankSys::_vb$12cBankManager` virtual-base word).
fn stop_handle_arg(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let manager = rd32(c, gp.wrapping_add(CROWD_STOP_HANDLE_GP));
    let sound = audio_vbase(c, manager, SsxAudio::BANK_SYS_VBASE);
    sound.wrapping_add(CROWD_SOUND_MANAGER_REF)
}

/// `CrowdAudio_DecodeSourceHandle(handle, &index, &source)`: the low byte is the index, the
/// rest (32-bit arithmetic shift) is the source id.
fn decode_source_handle(handle: u32) -> (u32, u32) {
    let index = handle & 0xff;
    let source = ((handle as i32) >> 8) as u32;
    (index, source)
}

// --- Crowd audio. ------------------------------------------------------------------------------

/// `void CrowdAudio_InstanceRemoveSource(CrowdAudioInstance* self, int id, float fade)`
/// (0x002a62f0): remove source `id` from the instance's 0xc-byte source records; when its
/// record still has references, only clear the slot. When its reference count reaches zero,
/// stop its bank-monitor handle (when non-negative) and reset the record; when no sources
/// remain on the instance, clamp the volume (`0.25`), stop the instance handle with `fade == 0`
/// (a2 = 2), reset the state when it was 2, and mark the instance removed (`-1`).
pub fn crowd_audio_instance_remove_source(
    c: &mut Cpu,
    instance: u32,
    id: u64,
    fade: FpuF32,
) -> R<()> {
    if (id as i64) < 0 {
        return Ok(());
    }
    let idx = id as u32;
    type Ci = crate::sound_state::CrowdInstance;
    // A source index past the fifteen slots names words outside the instance in the
    // old body; those are lent for the accesses below.
    let slot = instance
        .wrapping_add(0x20)
        .wrapping_add(idx.wrapping_mul(0xc));
    let (active, record) = if idx < 15 {
        c.read_object::<Ci, _>(instance, |i| {
            (i.sources[idx as usize][0], i.sources[idx as usize][2])
        })
    } else {
        c.peek_at(&[slot], |c| {
            (c.bus.read32(slot), c.bus.read32(slot.wrapping_add(8)))
        })
    };
    if active == 0 {
        return Ok(());
    }
    if idx < 15 {
        let inst = c.object::<Ci>(instance);
        inst.source_count = inst.source_count.wrapping_sub(1);
        inst.sources[idx as usize][0] = 0;
        inst.sources[idx as usize][2] = 0;
    } else {
        c.object::<Ci>(instance).source_count = c
            .read_object::<Ci, _>(instance, |i| i.source_count)
            .wrapping_sub(1);
        c.lend_at(&[slot], |c| {
            c.bus.write32(slot, 0);
            c.bus.write32(slot.wrapping_add(8), 0);
        });
    }
    // The record is lent by address (a source holds its pointer): decrement and read
    // its words inside a lend, stop the voice outside it, and clear only afterwards,
    // as the old body ordered them.
    let (refs, handle) = c.lend_at(&[record], |c| {
        let refs = rd32(c, record.wrapping_add(8)).wrapping_sub(1);
        wr32(c, record.wrapping_add(8), refs);
        (refs, rd32(c, record.wrapping_add(4)))
    });
    if refs == 0 {
        if (handle as i32) >= 0 {
            let a0 = stop_handle_arg(c);
            crate::bank_lookup::call_bank_monitor_stop_handle(c, a0, handle, 1, fade.0)?;
        }
        c.lend_at(&[record], |c| {
            wr32(c, record, u32::MAX);
            wr32(c, record.wrapping_add(4), u32::MAX);
        });
        let inst = c.object::<Ci>(instance);
        inst.reaction = 0;
        inst.mode = inst.mode.wrapping_sub(1);
    }
    if c.read_object::<Ci, _>(instance, |i| i.source_count) != 0 {
        return Ok(());
    }
    let volume = FpuF32(c.read_object::<Ci, _>(instance, |i| i.volume));
    let clamp = FpuF32(CROWD_VOLUME_CLAMP);
    if clamp.lt(volume) {
        c.object::<Ci>(instance).volume = clamp.0;
    }
    let handle = c.read_object::<Ci, _>(instance, |i| i.cheer_handle);
    if (handle as i32) >= 0 {
        if fade.eq_s(FpuF32::ZERO) {
            let a0 = stop_handle_arg(c);
            crate::bank_lookup::call_bank_monitor_stop_handle(c, a0, handle, 2, fade.0)?;
        }
        let inst = c.object::<Ci>(instance);
        inst.cheer_handle = u32::MAX;
        if inst.state == 2 {
            inst.state = 1;
        }
    }
    let inst = c.object::<Ci>(instance);
    inst.loudness = 0;
    inst.id_word = u32::MAX;
    Ok(())
}

/// `void CrowdAudio_InstanceRemoveAllSources(CrowdAudioInstance* self, float fade)`
/// (0x002a6430): remove every non-null source of the instance's 15 0xc-byte records.
pub fn crowd_audio_instance_remove_all_sources(c: &mut Cpu, instance: u32, fade: FpuF32) -> R<()> {
    for index in 0..15u32 {
        if c.read_object::<crate::sound_state::CrowdInstance, _>(instance, |i| {
            i.sources[index as usize][0]
        }) != 0
        {
            call_crowd_audio_instance_remove_source(c, instance, index, fade.0)?;
        }
    }
    Ok(())
}

/// `void CrowdAudio_InstanceStartAnticipate(CrowdAudioInstance* self)` (0x002a67f0): mark the
/// instance's anticipation state as 1 unless already set; returns 1.
pub fn crowd_audio_instance_start_anticipate(c: &mut Cpu, instance: u32) -> i32 {
    if read_crowd(c, instance, |i| i.state) == 0 {
        change_crowd(c, instance, |i| i.state = 1);
    }
    1
}

/// `void CrowdAudio_InstanceStopAnticipate(CrowdAudioInstance* self)` (0x002a6808): stop the
/// active sound when the state is 2, then clear the state.
pub fn crowd_audio_instance_stop_anticipate(c: &mut Cpu, instance: u32) -> R<()> {
    if read_crowd(c, instance, |i| i.state) == 2 {
        call_crowd_audio_instance_stop_sound(c, instance)?;
    }
    change_crowd(c, instance, |i| i.state = 0);
    Ok(())
}

/// `void CrowdAudio_InstanceStopSound(CrowdAudioInstance* self)` (0x002a6848): clamp the
/// instance volume, clear the anticapation state, stop the instance handle (a2 = 2, f12 = 0)
/// when it is non-negative, and invalidate it.
pub fn crowd_audio_instance_stop_sound(c: &mut Cpu, instance: u32) -> R<()> {
    let clamp = FpuF32(CROWD_VOLUME_CLAMP);
    let handle = change_crowd(c, instance, |i| {
        if clamp.lt(FpuF32(i.volume)) {
            i.volume = clamp.0;
        }
        i.state = 0;
        i.cheer_handle
    });
    if (handle as i32) >= 0 {
        let a0 = stop_handle_arg(c);
        crate::bank_lookup::call_bank_monitor_stop_handle(c, a0, handle, 2, 0)?;
        change_crowd(c, instance, |i| i.cheer_handle = u32::MAX);
    }
    Ok(())
}

/// `void CrowdAudio_Unload(CrowdAudio* self)` (0x002a6f38): stop all crowd audio, destroy and
/// free the instance array (`this + 0x18`, count at `-0x10`, entries 0x190 bytes, destroyed in
/// reverse order), clear `this + 0x14`, then clear and release the three 0x54-byte sample-list
/// arrays for three progress groups.
pub fn crowd_audio_unload(c: &mut Cpu, this: u32) -> R<()> {
    crate::soundsys_26::call_crowd_audio_stop_all(c, this)?;
    let instances = crowd_instances(c, this);
    if instances != 0 {
        let count = rd32(c, instances.wrapping_sub(0x10));
        let end = instances.wrapping_add(count.wrapping_mul(CROWD_VOICE_SIZE));
        if instances != end {
            let mut p = end.wrapping_sub(CROWD_VOICE_SIZE);
            loop {
                crate::soundsys_5::call_crowd_audio_destroy_instance(c, p, 0)?;
                let base = crowd_instances(c, this);
                let more = base != p;
                p = p.wrapping_sub(CROWD_VOICE_SIZE);
                if !more {
                    break;
                }
            }
        }
        let base = crowd_instances(c, this);
        ssx3_game_mem::delete::call_ea_mem_free_a(c, base.wrapping_sub(0x10))?;
        with_audio_base(c, this, CROWD_SYS, |a| {
            a.crowd_instances = 0;
            a.crowd_num_instances = 0;
        });
    }
    for i in 0..CROWD_INTENSITIES {
        with_audio_base(c, this, CROWD_SYS, |a| {
            let d = &mut a.crowd_data[i];
            d.attack = 0.0;
            d.decay = 0.0;
            d.max_bend = 0.0;
        });
        let data = this
            .wrapping_add(CROWD_DATA)
            .wrapping_add(CROWD_LIST_SIZE * i as u32);
        // anticipate, fall and trick lists: each is handed to the raw sample-list free.
        for list in [0x30, 0x18, 0] {
            let at = data.wrapping_add(list);
            c.lend_at(&[at], |c| {
                crate::soundsys_5::call_crowd_audio_free_sample_list(c, at)
            })?;
        }
    }
    Ok(())
}

/// `void CrowdAudio_DecodeSourceHandle(uint handle, int* index, int* source)` (0x002a72c0):
/// write the low-byte index and the arithmetic-shifted source id through `a2`/`a3`.
pub fn crowd_audio_decode_source_handle(c: &mut Cpu, handle: u32, index_out: u32, source_out: u32) {
    let (index, source) = decode_source_handle(handle);
    c.sw(index_out, index as u64);
    c.sw(source_out, source as u64);
}

/// `void CrowdAudio_RemoveSource(CrowdAudio* self, int id, float fade)` (0x002a72d8):
/// decode `id` to the instance index and source id, then remove the source from the instance
/// at `*(self + 0x18) + index * 0x190` with the same fade.
pub fn crowd_audio_remove_source(c: &mut Cpu, this: u32, id: u64, fade: FpuF32) -> R<()> {
    if (id as i64) < 0 {
        return Ok(());
    }
    let instances = crowd_instances(c, this);
    if instances == 0 {
        return Ok(());
    }
    let (index, source) = decode_source_handle(id as u32);
    let voice = instances.wrapping_add(index.wrapping_mul(CROWD_VOICE_SIZE));
    call_crowd_audio_instance_remove_source(c, voice, source, fade.0)?;
    Ok(())
}

/// `void CrowdAudio_SetSourceParam(CrowdAudio* self, int id, int param)` (0x002a7340):
/// decode `id` and forward the source parameter change to the decoded instance.
pub fn crowd_audio_set_source_param(c: &mut Cpu, this: u32, id: u64, param: u32) -> R<()> {
    if (id as i64) < 0 {
        return Ok(());
    }
    let instances = crowd_instances(c, this);
    if instances == 0 {
        return Ok(());
    }
    let (index, source) = decode_source_handle(id as u32);
    let voice = instances.wrapping_add(index.wrapping_mul(CROWD_VOICE_SIZE));
    crate::soundsys_13::call_crowd_audio_instance_set_source_param(c, voice, source, param)?;
    Ok(())
}

/// The shared body of `CrowdAudio_PlayTrick`/`PlayFall`: select voice `voice` in the pool at
/// `self + 0x18` and forward all three arguments to the instance player.
fn crowd_play_voice(c: &mut Cpu, this: u32, arg: u32, voice: u32, target: u32) -> R<()> {
    let voices = crowd_instances(c, this);
    if voices == 0 {
        return Ok(());
    }
    let voice_ptr = voices.wrapping_add(voice.wrapping_mul(CROWD_VOICE_SIZE));
    gcall(c, target, [voice_ptr, arg, voice])?;
    Ok(())
}

/// `void CrowdAudio_PlayTrick(CrowdAudio* self, int arg, int voice)` (0x002a73a8).
pub fn crowd_audio_play_trick(c: &mut Cpu, this: u32, arg: u32, voice: u32) -> R<()> {
    crowd_play_voice(c, this, arg, voice, CROWD_INSTANCE_PLAY_TRICK)
}

/// `void CrowdAudio_PlayFall(CrowdAudio* self, int arg, int voice)` (0x002a73d8).
pub fn crowd_audio_play_fall(c: &mut Cpu, this: u32, arg: u32, voice: u32) -> R<()> {
    crowd_play_voice(c, this, arg, voice, CROWD_INSTANCE_PLAY_FALL)
}

/// `void CrowdAudio_StopAnticipate(CrowdAudio* self, int voice)` (0x002a7438): the voice index
/// is in `a1` here; stop anticipation on that voice.
pub fn crowd_audio_stop_anticipate(c: &mut Cpu, this: u32, voice: u32) -> R<()> {
    let voices = crowd_instances(c, this);
    if voices == 0 {
        return Ok(());
    }
    let voice_ptr = voices.wrapping_add(voice.wrapping_mul(CROWD_VOICE_SIZE));
    call_crowd_audio_instance_stop_anticipate(c, voice_ptr)?;
    Ok(())
}

/// `void CrowdAudio_PushPlayParams(CrowdAudio* self)` (0x002a7468): append the current
/// 24-byte play parameter block (`S0 + 0x1dc`) to the array at `*(S1 + 0x20)` indexed by the
/// incremented counter `S0 + 0x1f4`, then clear and initialize the per-source arrays through
/// `S1 = S0 + 0x1d8`; the embedded 8-byte option record at `S1 + 0x40 + count*8` is zeroed
/// with `memset`.
pub fn crowd_audio_push_play_params(c: &mut Cpu, holder: u32) -> R<()> {
    // `holder` is the crowd system (the audio system's base): its first word is the bank
    // manager's virtual-base word.
    let s0 = audio_vbase(c, holder, SsxAudio::BANK_SYS_VBASE);
    let s1 = s0.wrapping_add(PP_SUB);
    let (count, entries) = with_audio_base(c, s1, BANK_MONITOR, |a| {
        a.opts_inst = a.opts_inst.wrapping_add(1);
        (a.opts_inst as u32, a.opts_current)
    });
    let dest = entries.wrapping_add(count.wrapping_mul(PP_ENTRY_SIZE));
    let q0 = Addr(s0.wrapping_add(PP_SOURCE)).read_u64_unaligned(c);
    let q1 = Addr(s0.wrapping_add(PP_SOURCE + 8)).read_u64_unaligned(c);
    let q2 = Addr(s0.wrapping_add(PP_SOURCE + 0x10)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, q0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dest.wrapping_add(0x10)).write_u64_unaligned(c, q2);

    let idx = count;
    // The saved position of the level (a window of four words; further words are raw).
    if (idx as usize) < 4 {
        with_audio_base(c, s1, BANK_MONITOR, |a| a.opts_position[idx as usize] = 0);
    } else {
        wr32(
            c,
            s0.wrapping_add(idx.wrapping_shl(2))
                .wrapping_add(PP_SAVE_1FC),
            0,
        );
    }

    // Each per-level array is a heap block named by an option word: read it where it is used.
    let level = |c: &mut Cpu, f: fn(&SsxAudio) -> u32| read_audio_base(c, s1, BANK_MONITOR, f);
    let array = level(c, |a| a.opts_pos_static);
    wr32(c, array.wrapping_add(idx.wrapping_shl(2)), 0);

    let entries = read_audio_base(c, s1, BANK_MONITOR, |a| a.opts_current);
    let array_38 = level(c, |a| a.opts_base_vol);
    let at_a3 = array_38.wrapping_add(idx.wrapping_shl(2));
    let at_a0 = entries.wrapping_add(idx.wrapping_mul(PP_ENTRY_SIZE));
    let first_byte = c.lb(at_a0) as u32;
    wr32(c, at_a3, first_byte);

    let array_3c = level(c, |a| a.opts_vol_control);
    wr32(c, array_3c.wrapping_add(idx.wrapping_shl(2)), 0);

    let mem = s1
        .wrapping_add(idx.wrapping_shl(3))
        .wrapping_add(PP_EMBEDDED);
    c.lend_at(&[mem], |c| ssx3_game_libc::mem::call_memset(c, mem, 0, 8))?;

    let array_60 = level(c, |a| a.opts_ptr);
    wr32(c, array_60.wrapping_add(idx.wrapping_shl(2)), 0);

    let array_64 = level(c, |a| a.opts_viewport);
    wr32(c, array_64.wrapping_add(idx.wrapping_shl(2)), 0);

    let array_68 = level(c, |a| a.opts_vanish);
    wr32(c, array_68.wrapping_add(idx.wrapping_shl(2)), 0);

    let array_6c = level(c, |a| a.opts_radius);
    wr32(c, array_6c.wrapping_add(idx.wrapping_shl(2)), 0);

    let array_70 = level(c, |a| a.opts_delay);
    wr32(
        c,
        array_70.wrapping_add(idx.wrapping_shl(4)).wrapping_add(4),
        0,
    );
    let array_70 = level(c, |a| a.opts_delay);
    wr32(c, array_70.wrapping_add(idx.wrapping_shl(4)), 0x64);
    let array_70 = level(c, |a| a.opts_delay);
    wr32(
        c,
        array_70.wrapping_add(idx.wrapping_shl(4)).wrapping_add(8),
        0x5a,
    );
    let array_70 = level(c, |a| a.opts_delay);
    wr32(
        c,
        array_70.wrapping_add(idx.wrapping_shl(4)).wrapping_add(0xc),
        0x32,
    );

    let array_74 = level(c, |a| a.opts_external_vol);
    wr32(c, array_74.wrapping_add(idx.wrapping_shl(2)), 0);

    let array_80 = level(c, |a| a.opts_two_player_pan);
    wr32(c, array_80.wrapping_add(idx.wrapping_shl(2)), 0);

    let array_84 = level(c, |a| a.opts_two_player_side);
    wr32(c, array_84.wrapping_add(idx.wrapping_shl(2)), 0);

    let array_78 = level(c, |a| a.opts_map_to_max_vol);
    wr32(c, array_78.wrapping_add(idx.wrapping_shl(2)), 0x7f);

    let array_7c = level(c, |a| a.opts_close_on_end);
    wr32(c, array_7c.wrapping_add(idx.wrapping_shl(2)), 1);
    Ok(())
}

// --- Ini parser. -------------------------------------------------------------------------------

/// `int IniParser_GetChar(IniParser* self)` (0x002a78e0): read the signed byte at the cursor
/// and advance the cursor by one.
pub fn ini_parser_get_char(c: &mut Cpu, parser: u32) -> R<i32> {
    let cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
    let ch = c.lb(cursor) as i32;
    wr32(c, parser.wrapping_add(INI_CURSOR), cursor.wrapping_add(1));
    Ok(ch)
}

/// `int IniParser_SkipComment(IniParser* self)` (0x002a79c8): 1 at end of input; otherwise
/// skip a `#`/`;` comment line and report whether text followed (0 otherwise).
pub fn ini_parser_skip_comment(c: &mut Cpu, parser: u32) -> R<i32> {
    let cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
    let ch = c.lb(cursor) as i32;
    if ch == 0 {
        return Ok(1);
    }
    if ch != b'#' as i32 && ch != b';' as i32 {
        return Ok(0);
    }
    let skipped = call_ini_parser_skip_to_eol(c, parser)?;
    Ok(if skipped != 0 { 1 } else { 0 })
}

/// `void IniParser_SkipSectionHeaders(IniParser* self)` (0x002a7a20): skip whitespace, then
/// walk past consecutive `[...]` section headers, ending at the section end.
pub fn ini_parser_skip_section_headers(c: &mut Cpu, parser: u32) -> R<()> {
    crate::soundsys_20::call_ini_parser_skip_whitespace(c, parser)?;
    let cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
    if (c.lb(cursor) as i32) == b'[' as i32 {
        loop {
            crate::soundsys_22::call_ini_parser_next_section(c, parser)?;
            crate::soundsys_20::call_ini_parser_skip_whitespace(c, parser)?;
            let cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
            if (c.lb(cursor) as i32) != b'[' as i32 {
                break;
            }
        }
    }
    crate::bankmonitor::call_ini_parser_at_section_end(c, parser)?;
    Ok(())
}

/// `int IniParser_SkipToEol(IniParser* self)` (0x002a7a90): advance through `IniParser_GetChar`
/// until the next character is CR/LF (return 0) or NUL (return 1); an initial NUL returns 1.
pub fn ini_parser_skip_to_eol(c: &mut Cpu, parser: u32) -> R<i32> {
    let mut cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
    if (c.lb(cursor) as i32) == 0 {
        return Ok(1);
    }
    loop {
        let ch = c.lb(cursor) as i32;
        if ch == 0xd || ch == 0xa {
            return Ok(0);
        }
        call_ini_parser_get_char(c, parser)?;
        cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
        if (c.lb(cursor) as i32) == 0 {
            return Ok(1);
        }
    }
}

/// `int IniParser_FindSection(IniParser* self, const char* name)` (0x002a7bf8): 1 when the
/// next section name (case-insensitive) equals `name`, 0 at end of input or when no section
/// remains.
pub fn ini_parser_find_section(c: &mut Cpu, parser: u32, name: u32) -> R<i32> {
    loop {
        let cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
        if (c.lb(cursor) as i32) == 0 {
            return Ok(0);
        }
        let section = crate::soundsys_22::call_ini_parser_next_section(c, parser)?;
        if section == 0 {
            return Ok(0);
        }
        let cmp = ssx3_game_seg::seg_316fb8_4::call_strcasecmp(c, section, name)?;
        if cmp == 0 {
            return Ok(1);
        }
    }
}

/// `int IniParser_FindSectionPrefix(IniParser* self, const char* prefix)` (0x002a7c68): 1 when
/// a section name and `prefix` are prefixes of each other (`strstr(prefix, name) == prefix` or
/// `strstr(name, prefix) == name`), 0 at end of input or when no section remains.
pub fn ini_parser_find_section_prefix(c: &mut Cpu, parser: u32, prefix: u32) -> R<i32> {
    loop {
        let cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
        if (c.lb(cursor) as i32) == 0 {
            return Ok(0);
        }
        let section = crate::soundsys_22::call_ini_parser_next_section(c, parser)?;
        if section == 0 {
            return Ok(0);
        }
        let found = ssx3_game_sys::string::call_strstr(c, prefix, section)?;
        if found == prefix {
            return Ok(1);
        }
        let found = ssx3_game_sys::string::call_strstr(c, section, prefix)?;
        if found == section {
            return Ok(1);
        }
    }
}

/// `void IniParser_ReadQuotedString(IniParser* self)` (0x002a7cf0): skip whitespace, expect an
/// opening quote, copy characters through `IniParser_GetChar` into `self + 0xc` until the next
/// character is a quote (an empty `""` copies nothing), expect the closing quote, and
/// NUL-terminate the buffer.
pub fn ini_parser_read_quoted_string(c: &mut Cpu, parser: u32) -> R<()> {
    crate::soundsys_20::call_ini_parser_skip_whitespace(c, parser)?;
    crate::soundsys_22::call_ini_parser_expect(c, parser, STR_QUOTE)?;
    let out = parser.wrapping_add(INI_BUFFER);
    let mut len: u32 = 0;
    let mut cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
    if (c.lb(cursor) as i32) != b'"' as i32 {
        loop {
            let ch = call_ini_parser_get_char(c, parser)?;
            let dst = out.wrapping_add(len);
            c.sb(dst, ch as u64);
            cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
            let at_quote = (c.lb(cursor) as i32) == b'"' as i32;
            len = len.wrapping_add(1);
            if at_quote {
                break;
            }
        }
    }
    crate::soundsys_22::call_ini_parser_expect(c, parser, STR_QUOTE)?;
    let dst = out.wrapping_add(len);
    c.sb(dst, 0);
    Ok(())
}

/// `int IniParser_GetFloat(IniParser* self, const char* name, float* out)` (0x002a8070):
/// compare the parser's token with `name`, expect `"="`, read the float into `f0` and store it
/// to `out`; returns 1 on success, 0 on any failed check.
pub fn ini_parser_get_float(c: &mut Cpu, parser: u32, name: u32, out: u32) -> R<i32> {
    let cmp =
        ssx3_game_seg::seg_316fb8_4::call_strcasecmp(c, parser.wrapping_add(INI_BUFFER), name)?;
    if cmp != 0 {
        return Ok(0);
    }
    let bad = crate::soundsys_22::call_ini_parser_expect(c, parser, STR_EQUALS)?;
    if bad != 0 {
        return Ok(0);
    }
    crate::ini_parser::call_ini_parser_read_float(c, parser)?;
    c.swc1(0, out);
    Ok(1)
}

/// `int IniParser_GetInt(IniParser* self, const char* name, int* out)` (0x002a80d8):
/// compare the parser's token with `name`, expect `"="`, read the int and store it to `out`;
/// returns 1 on success, 0 on any failed check.
pub fn ini_parser_get_int(c: &mut Cpu, parser: u32, name: u32, out: u32) -> R<i32> {
    let cmp =
        ssx3_game_seg::seg_316fb8_4::call_strcasecmp(c, parser.wrapping_add(INI_BUFFER), name)?;
    if cmp != 0 {
        return Ok(0);
    }
    let bad = crate::soundsys_22::call_ini_parser_expect(c, parser, STR_EQUALS)?;
    if bad != 0 {
        return Ok(0);
    }
    let value = crate::ini_parser::call_ini_parser_read_int(c, parser)?;
    c.sw(out, value as u64);
    Ok(1)
}

// --- Owned IniParser value. --------------------------------------------------------------------

/// Size of the guest `IniParser` object: `mFileSize` (+0), `mBasePtr` (+4), `mPtr` (+8) and the
/// token buffer `mTempStr` (+0xc, `0x804` bytes).
pub const INI_PARSER_SIZE: u32 = 0x810;
/// Bytes of the token buffer (`INI_PARSER_SIZE - INI_BUFFER`).
pub const INI_TOKEN_LEN: usize = 0x804;
const INI_FILE_SIZE: u32 = 0;
const INI_BASE_PTR: u32 = 4;
/// Upper bound for the unbounded copy loops (`[name` and `"text` without a closing mark): the
/// old body ran on through guest memory, the owned form gives up.
const INI_SCAN_LIMIT: usize = 1 << 20;

/// The sound system's legacy ini reader (`IniParser`, `FileParser`) as an owned value: the file
/// size, the guest file buffer (`base`) with the read cursor (`ptr`, a guest address) and the
/// token buffer. The file buffer stays a guest allocation (`IniParser::open` in `ssxaudio_2`
/// loads it with `FILE_loadat`; `close` frees it): the text is read through `c.lb`.
///
/// Every method follows the C++ (`FileParser_*`, `src/sound/soundsys.cpp` of the reference) and
/// the old register-level body, without guest calls: `strcasecmp`/`strstr` are plain Rust, the
/// internal parser calls are direct. `load`/`store` move the value to and from a guest object
/// (for the register-level adapters while a register-level caller still owns one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IniParser {
    pub file_size: u32,
    pub base: u32,
    pub ptr: u32,
    token: Vec<u8>,
}

impl IniParser {
    /// A parser over an already loaded buffer: cursor at the start, empty token.
    pub fn from_parts(file_size: u32, base: u32) -> Self {
        Self {
            file_size,
            base,
            ptr: base,
            token: vec![0; INI_TOKEN_LEN],
        }
    }

    /// Read the guest object at `at`.
    pub fn load(c: &mut Cpu, at: u32) -> Self {
        let mut token = Vec::with_capacity(INI_TOKEN_LEN);
        for i in 0..INI_TOKEN_LEN as u32 {
            token.push(c.lbu(at.wrapping_add(INI_BUFFER).wrapping_add(i)) as u8);
        }
        Self {
            file_size: rd32(c, at.wrapping_add(INI_FILE_SIZE)),
            base: rd32(c, at.wrapping_add(INI_BASE_PTR)),
            ptr: rd32(c, at.wrapping_add(INI_CURSOR)),
            token,
        }
    }

    /// Write the value to the guest object at `at` (size, base, cursor and the whole token buffer).
    pub fn store(&self, c: &mut Cpu, at: u32) {
        wr32(c, at.wrapping_add(INI_FILE_SIZE), self.file_size);
        wr32(c, at.wrapping_add(INI_BASE_PTR), self.base);
        wr32(c, at.wrapping_add(INI_CURSOR), self.ptr);
        for (i, b) in self.token.iter().enumerate() {
            c.sb(
                at.wrapping_add(INI_BUFFER).wrapping_add(i as u32),
                *b as u64,
            );
        }
    }

    /// The token buffer up to its first NUL (what `mTempStr` reads as a C string).
    pub fn token(&self) -> &[u8] {
        let end = self
            .token
            .iter()
            .position(|b| *b == 0)
            .unwrap_or(self.token.len());
        &self.token[..end]
    }

    /// Replace the token buffer with `text` and a NUL (the bytes after stay).
    pub fn set_token(&mut self, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            self.put(i, *b);
        }
        self.put(text.len(), 0);
    }

    fn put(&mut self, i: usize, b: u8) {
        if let Some(slot) = self.token.get_mut(i) {
            *slot = b;
        }
    }

    fn peek(&self, c: &mut Cpu) -> i32 {
        c.lb(self.ptr) as i32
    }

    fn token_is(&self, name: &[u8]) -> bool {
        self.token().eq_ignore_ascii_case(name)
    }

    /// `IniParser_GetChar` (0x2a78e0): the signed byte at the cursor, cursor advanced.
    pub fn get_char(&mut self, c: &mut Cpu) -> i32 {
        let ch = self.peek(c);
        self.ptr = self.ptr.wrapping_add(1);
        ch
    }

    /// `IniParser_SkipToEol` (0x2a7a90): 1 at the end of the text, 0 at CR/LF (not consumed).
    pub fn skip_to_eol(&mut self, c: &mut Cpu) -> i32 {
        while self.peek(c) != 0 {
            let ch = self.peek(c);
            if ch == 0xd || ch == 0xa {
                return 0;
            }
            self.get_char(c);
        }
        1
    }

    /// `IniParser_SkipComment` (0x2a79c8): 1 at the end of the text; a `#`/`;` comment runs to the
    /// end of its line (1 when that is the end of the text); 0 otherwise.
    pub fn skip_comment(&mut self, c: &mut Cpu) -> i32 {
        let ch = self.peek(c);
        if ch == 0 {
            return 1;
        }
        if ch == b'#' as i32 || ch == b';' as i32 {
            return if self.skip_to_eol(c) != 0 { 1 } else { 0 };
        }
        0
    }

    /// `IniParser_SkipWhitespace` (0x2a78f8): skip comments, blanks and line ends; 1 at the end of
    /// the text or at a `[`, else 0.
    pub fn skip_whitespace(&mut self, c: &mut Cpu) -> i32 {
        while self.peek(c) != 0 {
            if self.skip_comment(c) == 1 {
                return 1;
            }
            let ch = self.peek(c);
            if !matches!(ch, 0x20 | 9 | 0xa | 0xd) {
                return if ch == b'[' as i32 { 1 } else { 0 };
            }
            self.get_char(c);
        }
        1
    }

    /// `FileParser_IsEOF` (0x2a7f90): at the end of a section: the cursor is at or past the file
    /// size, or the next character after blanks is NUL or `[`.
    pub fn at_section_end(&mut self, c: &mut Cpu) -> bool {
        let diff = self.ptr.wrapping_sub(self.base) as i32;
        if !((diff as i64) < (self.file_size as i32 as i64)) {
            return true;
        }
        self.skip_whitespace(c);
        let ch = self.peek(c);
        ch == 0 || ch == b'[' as i32
    }

    /// `IniParser_Expect` (0x2a7ef0): skip blanks, consume `text` while the input matches; 1 on a
    /// mismatch, else the character of `text` where the loop stopped (0 when all matched).
    pub fn expect(&mut self, c: &mut Cpu, text: &[u8]) -> u32 {
        self.skip_whitespace(c);
        let mut i = 0;
        while self.peek(c) != 0 && text.get(i).copied().unwrap_or(0) != 0 {
            if self.get_char(c) != text[i] as i8 as i32 {
                return 1;
            }
            i += 1;
        }
        text.get(i).copied().unwrap_or(0) as i8 as i32 as u32
    }

    /// `IniParser_NextSection` (0x2a7b08): skip to the next `[name]` line; the name is left in the
    /// token buffer and returned. `None` at the end of the text or when the closing `]` fails.
    pub fn next_section(&mut self, c: &mut Cpu) -> Option<Vec<u8>> {
        while self.peek(c) != 0 {
            self.skip_comment(c);
            if self.get_char(c) == b'[' as i32 {
                let mut n = 0;
                if self.peek(c) != b']' as i32 {
                    loop {
                        let ch = self.get_char(c);
                        self.put(n, ch as u8);
                        n += 1;
                        if self.peek(c) == b']' as i32 || n > INI_SCAN_LIMIT {
                            break;
                        }
                    }
                }
                if self.expect(c, b"]") == 0 {
                    self.put(n, 0);
                    return Some(self.token().to_vec());
                }
                break;
            }
        }
        None
    }

    /// `IniParser_SkipSectionHeaders` (0x2a7a20): skip blanks, walk past consecutive `[...]`
    /// headers, then test the section end.
    pub fn skip_section_headers(&mut self, c: &mut Cpu) {
        self.skip_whitespace(c);
        while self.peek(c) == b'[' as i32 {
            self.next_section(c);
            self.skip_whitespace(c);
        }
        self.at_section_end(c);
    }

    /// `IniParser_FindSection` (0x2a7bf8): advance to the section named `name` (case-insensitive).
    pub fn find_section(&mut self, c: &mut Cpu, name: &[u8]) -> bool {
        while self.peek(c) != 0 {
            match self.next_section(c) {
                Some(section) if section.eq_ignore_ascii_case(name) => return true,
                Some(_) => {}
                None => return false,
            }
        }
        false
    }

    /// `IniParser_FindSectionPrefix` (0x2a7c68): advance to a section whose name and `prefix` are
    /// prefixes of each other (`strstr(prefix, name) == prefix || strstr(name, prefix) == name`).
    pub fn find_section_prefix(&mut self, c: &mut Cpu, prefix: &[u8]) -> bool {
        while self.peek(c) != 0 {
            match self.next_section(c) {
                Some(section) if prefix.starts_with(&section) || section.starts_with(prefix) => {
                    return true;
                }
                Some(_) => {}
                None => return false,
            }
        }
        false
    }

    /// `IniParser_ReadToken` (0x2a7da0): skip blanks, copy up to NUL/blank/line end into the token
    /// buffer and return it.
    pub fn read_token(&mut self, c: &mut Cpu) -> &[u8] {
        self.skip_whitespace(c);
        let mut n = 0;
        while !matches!(self.peek(c), 0 | 0x20 | 9 | 0xa | 0xd) {
            let ch = self.get_char(c);
            self.put(n, ch as u8);
            n += 1;
        }
        self.put(n, 0);
        self.token()
    }

    /// `IniParser_ReadQuotedString` (0x2a7cf0): skip blanks, expect `"`, copy through the closing
    /// `"` (an empty `""` copies nothing), expect it, NUL-terminate; the token buffer is returned.
    pub fn read_quoted_string(&mut self, c: &mut Cpu) -> &[u8] {
        self.skip_whitespace(c);
        self.expect(c, b"\"");
        let mut n = 0;
        if self.peek(c) != b'"' as i32 {
            loop {
                let ch = self.get_char(c);
                self.put(n, ch as u8);
                n += 1;
                if self.peek(c) == b'"' as i32 || n > INI_SCAN_LIMIT {
                    break;
                }
            }
        }
        self.expect(c, b"\"");
        self.put(n, 0);
        self.token()
    }

    /// `IniParser_ReadInt` (0x2a7ea8): skip blanks, read a token and parse it (`%d`; 0 for none).
    pub fn read_int(&mut self, c: &mut Cpu) -> i32 {
        self.skip_whitespace(c);
        let text = self.read_token(c).to_vec();
        scan_int(&text).unwrap_or(0)
    }

    /// `IniParser_ReadFloat` (0x2a7e60): skip blanks, read a token and parse it (`%f`; 0.0 for none).
    pub fn read_float(&mut self, c: &mut Cpu) -> FpuF32 {
        self.skip_whitespace(c);
        let text = self.read_token(c).to_vec();
        FpuF32(scan_float(&text).unwrap_or(0))
    }

    /// The `name = ` prefix of the `Get*` readers: the token equals `name` (case-insensitive) and
    /// `=` follows.
    fn key_matches(&mut self, c: &mut Cpu, name: &[u8]) -> bool {
        self.token_is(name) && self.expect(c, b"=") == 0
    }

    /// `IniParser_GetString` (0x2a7ff8): the quoted value after `name =`, `None` when the token is
    /// not `name` or no `=` follows.
    pub fn get_string(&mut self, c: &mut Cpu, name: &[u8]) -> Option<Vec<u8>> {
        if !self.key_matches(c, name) {
            return None;
        }
        Some(self.read_quoted_string(c).to_vec())
    }

    /// `IniParser_GetInt` (0x2a80d8): the integer after `name =`.
    pub fn get_int(&mut self, c: &mut Cpu, name: &[u8]) -> Option<i32> {
        if !self.key_matches(c, name) {
            return None;
        }
        Some(self.read_int(c))
    }

    /// `IniParser_GetFloat` (0x2a8070): the float after `name =`.
    pub fn get_float(&mut self, c: &mut Cpu, name: &[u8]) -> Option<FpuF32> {
        if !self.key_matches(c, name) {
            return None;
        }
        Some(self.read_float(c))
    }
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_value(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_crowd_audio_instance_remove_source(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_remove_source)
}

fn e_crowd_audio_instance_remove_source(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_instance_remove_source(c, a.w(0), a.d(1), a.f(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_instance_remove_all_sources(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_remove_all_sources)
}

fn e_crowd_audio_instance_remove_all_sources(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_instance_remove_all_sources(c, a.w(0), a.f(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_instance_start_anticipate(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_start_anticipate)
}

fn e_crowd_audio_instance_start_anticipate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        crowd_audio_instance_start_anticipate(c, a.w(0)) as u32
    ))
}

fn a_crowd_audio_instance_stop_anticipate(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_stop_anticipate)
}

fn e_crowd_audio_instance_stop_anticipate(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_instance_stop_anticipate(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_instance_stop_sound(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_stop_sound)
}

fn e_crowd_audio_instance_stop_sound(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_instance_stop_sound(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_unload(c: &mut Cpu) {
    adapt(c, e_crowd_audio_unload)
}

fn e_crowd_audio_unload(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_unload(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_decode_source_handle(c: &mut Cpu) {
    adapt(c, e_crowd_audio_decode_source_handle)
}

fn e_crowd_audio_decode_source_handle(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_decode_source_handle(c, a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_crowd_audio_remove_source(c: &mut Cpu) {
    adapt(c, e_crowd_audio_remove_source)
}

fn e_crowd_audio_remove_source(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_remove_source(c, a.w(0), a.d(1), a.f(0))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_set_source_param(c: &mut Cpu) {
    adapt(c, e_crowd_audio_set_source_param)
}

fn e_crowd_audio_set_source_param(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_set_source_param(c, a.w(0), a.d(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_play_trick(c: &mut Cpu) {
    adapt(c, e_crowd_audio_play_trick)
}

fn e_crowd_audio_play_trick(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_play_trick(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_play_fall(c: &mut Cpu) {
    adapt(c, e_crowd_audio_play_fall)
}

fn e_crowd_audio_play_fall(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_play_fall(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_stop_anticipate(c: &mut Cpu) {
    adapt(c, e_crowd_audio_stop_anticipate)
}

fn e_crowd_audio_stop_anticipate(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_stop_anticipate(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_push_play_params(c: &mut Cpu) {
    adapt(c, e_crowd_audio_push_play_params)
}

fn e_crowd_audio_push_play_params(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_push_play_params(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ini_parser_get_char(c: &mut Cpu) {
    adapt(c, e_ini_parser_get_char)
}

fn e_ini_parser_get_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ini_parser_get_char(c, a.w(0))? as u32))
}

fn a_ini_parser_skip_comment(c: &mut Cpu) {
    adapt(c, e_ini_parser_skip_comment)
}

fn e_ini_parser_skip_comment(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ini_parser_skip_comment(c, a.w(0))? as u32))
}

fn a_ini_parser_skip_section_headers(c: &mut Cpu) {
    adapt(c, e_ini_parser_skip_section_headers)
}

fn e_ini_parser_skip_section_headers(c: &mut Cpu, a: &Args) -> Done {
    ini_parser_skip_section_headers(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ini_parser_skip_to_eol(c: &mut Cpu) {
    adapt(c, e_ini_parser_skip_to_eol)
}

fn e_ini_parser_skip_to_eol(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ini_parser_skip_to_eol(c, a.w(0))? as u32))
}

fn a_ini_parser_find_section(c: &mut Cpu) {
    adapt(c, e_ini_parser_find_section)
}

fn e_ini_parser_find_section(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ini_parser_find_section(c, a.w(0), a.w(1))? as u32))
}

fn a_ini_parser_find_section_prefix(c: &mut Cpu) {
    adapt(c, e_ini_parser_find_section_prefix)
}

fn e_ini_parser_find_section_prefix(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        ini_parser_find_section_prefix(c, a.w(0), a.w(1))? as u32,
    ))
}

fn a_ini_parser_read_quoted_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let parser = arg(c, 0);
    let r = ini_parser_read_quoted_string(c, parser);
    if r.is_ok() {
        c.g[V0][0] = sx(parser.wrapping_add(INI_BUFFER));
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ini_parser_get_float(c: &mut Cpu) {
    adapt(c, e_ini_parser_get_float)
}

fn e_ini_parser_get_float(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        ini_parser_get_float(c, a.w(0), a.w(1), a.w(2))? as u32
    ))
}

fn a_ini_parser_get_int(c: &mut Cpu) {
    adapt(c, e_ini_parser_get_int)
}

fn e_ini_parser_get_int(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        ini_parser_get_int(c, a.w(0), a.w(1), a.w(2))? as u32
    ))
}

/// The replacements of this unit: (address, adapter, name).
/// CrowdAudio_Unload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_unload(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a6f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_unload)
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
        let r = crowd_audio_unload(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_SetSourceParam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_set_source_param(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7340;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_set_source_param)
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
        let r = crowd_audio_set_source_param(c, x0, ssx3_ee_rt::cpu::sx(x1), x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_PlayTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_play_trick(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a73a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_play_trick)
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
        let r = crowd_audio_play_trick(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_PlayFall called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_play_fall(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a73d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_play_fall)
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
        let r = crowd_audio_play_fall(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_StopAnticipate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_stop_anticipate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7438;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_stop_anticipate)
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
        let r = crowd_audio_stop_anticipate(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_PushPlayParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_push_play_params(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7468;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_push_play_params)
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
        let r = crowd_audio_push_play_params(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// IniParser_GetChar called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_get_char(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a78e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_get_char)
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
        let r = ini_parser_get_char(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// IniParser_SkipComment called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_skip_comment(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a79c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_skip_comment)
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
        let r = ini_parser_skip_comment(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// IniParser_SkipToEol called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_skip_to_eol(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7a90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_skip_to_eol)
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
        let r = ini_parser_skip_to_eol(c, x0);
        done_value(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// IniParser_ReadQuotedString called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ini_parser_read_quoted_string(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a7cf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ini_parser_read_quoted_string)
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
        let parser = x0;
        let r = ini_parser_read_quoted_string(c, parser);
        if r.is_ok() {
            c.g[V0][0] = sx(parser.wrapping_add(INI_BUFFER));
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_InstanceStopSound called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_instance_stop_sound(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a6848;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_instance_stop_sound)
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
        let r = crowd_audio_instance_stop_sound(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_InstanceStartAnticipate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_instance_start_anticipate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a67f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_instance_start_anticipate)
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
        let v = crowd_audio_instance_start_anticipate(c, x0);
        set_ret(c, v as u32);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_InstanceStopAnticipate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_instance_stop_anticipate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a6808;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_instance_stop_anticipate)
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
        let r = crowd_audio_instance_stop_anticipate(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_InstanceRemoveSource called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_instance_remove_source(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a62f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_instance_remove_source)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = crowd_audio_instance_remove_source(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_InstanceRemoveAllSources called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_instance_remove_all_sources(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a6430;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_instance_remove_all_sources)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = crowd_audio_instance_remove_all_sources(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CrowdAudio_RemoveSource called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_remove_source(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a72d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_remove_source)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = crowd_audio_remove_source(
            c,
            x0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_62f0,
        a_crowd_audio_instance_remove_source,
        "CrowdAudio_InstanceRemoveSource",
    ),
    (
        0x002a_6430,
        a_crowd_audio_instance_remove_all_sources,
        "CrowdAudio_InstanceRemoveAllSources",
    ),
    (
        0x002a_67f0,
        a_crowd_audio_instance_start_anticipate,
        "CrowdAudio_InstanceStartAnticipate",
    ),
    (
        0x002a_6808,
        a_crowd_audio_instance_stop_anticipate,
        "CrowdAudio_InstanceStopAnticipate",
    ),
    (
        0x002a_6848,
        a_crowd_audio_instance_stop_sound,
        "CrowdAudio_InstanceStopSound",
    ),
    (0x002a_6f38, a_crowd_audio_unload, "CrowdAudio_Unload"),
    (
        0x002a_72c0,
        a_crowd_audio_decode_source_handle,
        "CrowdAudio_DecodeSourceHandle",
    ),
    (
        0x002a_72d8,
        a_crowd_audio_remove_source,
        "CrowdAudio_RemoveSource",
    ),
    (
        0x002a_7340,
        a_crowd_audio_set_source_param,
        "CrowdAudio_SetSourceParam",
    ),
    (
        0x002a_73a8,
        a_crowd_audio_play_trick,
        "CrowdAudio_PlayTrick",
    ),
    (0x002a_73d8, a_crowd_audio_play_fall, "CrowdAudio_PlayFall"),
    (
        0x002a_7438,
        a_crowd_audio_stop_anticipate,
        "CrowdAudio_StopAnticipate",
    ),
    (
        0x002a_7468,
        a_crowd_audio_push_play_params,
        "CrowdAudio_PushPlayParams",
    ),
    (0x002a_78e0, a_ini_parser_get_char, "IniParser_GetChar"),
    (
        0x002a_79c8,
        a_ini_parser_skip_comment,
        "IniParser_SkipComment",
    ),
    (
        0x002a_7a20,
        a_ini_parser_skip_section_headers,
        "IniParser_SkipSectionHeaders",
    ),
    (0x002a_7a90, a_ini_parser_skip_to_eol, "IniParser_SkipToEol"),
    (
        0x002a_7bf8,
        a_ini_parser_find_section,
        "IniParser_FindSection",
    ),
    (
        0x002a_7c68,
        a_ini_parser_find_section_prefix,
        "IniParser_FindSectionPrefix",
    ),
    (
        0x002a_7cf0,
        a_ini_parser_read_quoted_string,
        "IniParser_ReadQuotedString",
    ),
    (0x002a_8070, a_ini_parser_get_float, "IniParser_GetFloat"),
    (0x002a_80d8, a_ini_parser_get_int, "IniParser_GetInt"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, vectors};
    use crate::sound_state::{CrowdInstance, adopt_stale, crowd_group_word};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// The virtual-base word at `at`, adopted (stale block) on about half the seeds, after every
    /// raw write of the fixture.
    fn adopt_vbase(c: &mut Cpu, seed: u32, at: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
    }

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_7`).
    const GATE: u32 = DATA + 0x2340;
    const MAGIC: u32 = 0x5e20_0025;

    // Result and script/config words: DATA + 0x10000 .. 0x10400.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10040;
    const CTR_NEXT: u32 = CFG;
    const CTR_STRCMP: u32 = CFG + 4;
    const CTR_STRSTR: u32 = CFG + 8;
    const CFG_NEXT_MODE: u32 = CFG + 0xc;
    const CFG_EXPECT_RESULT: u32 = CFG + 0x10;
    const CFG_SKIP_RESULT: u32 = CFG + 0x14;
    const CFG_FLOAT_BITS: u32 = CFG + 0x18;
    const CFG_INT_RESULT: u32 = CFG + 0x1c;
    /// Whether `THIS` is voice -1, and how far from its return address the stop call lands.
    const CFG_VOICE_MINUS_ONE: u32 = CFG + 0x20;
    const CFG_UNWIND: u32 = CFG + 0x24;
    const SCRIPT_NEXT: u32 = DATA + 0x10100;
    const SCRIPT_STRCMP: u32 = DATA + 0x10200;
    const SCRIPT_STRSTR: u32 = DATA + 0x10300;
    /// Which record the removed source uses, and its sample.
    const REMOVE_RECORD: u32 = DATA + 0x10500;
    const REMOVE_SAMPLE: u32 = DATA + 0x10504;
    const OUT1: u32 = DATA + 0x10400;
    const OUT2: u32 = DATA + 0x10404;

    // Fixture objects: DATA + 0x20000 .. 0x3f000.
    const THIS: u32 = DATA + 0x20000;
    const PARSER: u32 = DATA + 0x20000;
    const VOICE: u32 = DATA + 0x20400;
    const CSTR: u32 = DATA + 0x20600;
    const NAME: u32 = DATA + 0x20700;
    const PREFIX: u32 = DATA + 0x20740;
    const OUT: u32 = DATA + 0x20800;
    const SECTION1: u32 = DATA + 0x20900;
    const SECTION2: u32 = DATA + 0x20940;
    const OTHER: u32 = DATA + 0x20980;
    const OTHER2: u32 = DATA + 0x209c0;
    const HOLDER: u32 = DATA + 0x20a00;
    const SND_MGR: u32 = DATA + 0x31000;
    const SND_OBJ: u32 = DATA + 0x31100;

    fn write_bytes(c: &mut Cpu, base: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(base.wrapping_add(i as u32), *b);
        }
    }

    fn set_args4(c: &mut Cpu, a0: u32, a1: u32, a2: u32, a3: u32) {
        for (i, v) in [a0, a1, a2, a3].into_iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(v);
        }
    }

    fn put_sound_globals(c: &mut Cpu) {
        c.bus.write32(GAME_GP + 0x608, SND_MGR);
        c.bus.write32(SND_MGR, SND_OBJ);
    }

    fn reset_scripts(c: &mut Cpu) {
        c.bus.write32(CTR_NEXT, 0);
        c.bus.write32(CTR_STRCMP, 0);
        c.bus.write32(CTR_STRSTR, 0);
        for i in 0..64u32 {
            c.bus.write32(SCRIPT_NEXT + 4 * i, 0);
            c.bus.write32(SCRIPT_STRCMP + 4 * i, 0);
            c.bus.write32(SCRIPT_STRSTR + 4 * i, 0);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_noop {
        ($name:ident, $module:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // The stop must see the record's sample and handle intact: clearing them is
    // what happens after it returns.
    fn fake_002ad5f0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        // Only the remove-source stop (flag 1) is checked, on the record inside the instance:
        // its last reference is gone, its sample and handle are still there.
        if c.g[A2][0] == 1 {
            let g = c.bus.read32(REMOVE_RECORD) as usize;
            let record = c.read_object::<CrowdInstance, _>(THIS, |i| {
                [0, 1, 2].map(|w| crowd_group_word(i, g, w))
            });
            let sample = c.bus.read32(REMOVE_SAMPLE);
            assert_eq!(
                record,
                [sample, c.g[A1][0] as u32, 0],
                "record at StopHandle"
            );
        }
        nobody_owns_voice_minus_one(c);
        leave(c);
    }
    gated_noop!(fake_002a62f0, s08, f_002a62f0__generated);
    fn fake_002a6848(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        nobody_owns_voice_minus_one(c);
        leave(c);
    }

    /// Voice -1 names the bytes before the first instance, which no typed object may own.
    fn nobody_owns_voice_minus_one(c: &mut Cpu) {
        if c.bus.read32(CFG_VOICE_MINUS_ONE) != 0 {
            let owned = c.live_object::<CrowdInstance>(THIS).is_some();
            assert!(!owned, "voice -1 is owned");
        }
    }

    /// Returns, or unwinds when the fixture asks for it.
    fn leave(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        c.pc = ra.wrapping_add(c.bus.read32(CFG_UNWIND));
    }
    gated_noop!(fake_002a7718, s08, f_002a7718__generated);
    gated_noop!(fake_002a4cf8, s08, f_002a4cf8__generated);
    gated_noop!(fake_002a4e38, s08, f_002a4e38__generated);
    gated_noop!(fake_002a64a0, s08, f_002a64a0__generated);
    gated_noop!(fake_002a6648, s08, f_002a6648__generated);
    gated_noop!(fake_002a5cd8, s08, f_002a5cd8__generated);
    gated_noop!(fake_002a78f8, s08, f_002a78f8__generated);
    gated_noop!(fake_002a7f90, s08, f_002a7f90__generated);
    gated_noop!(fake_00317e98, s10, f_00317e98__generated);

    fn fake_002a78e0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let parser = c.g[A0][0] as u32;
        let cursor = c.bus.read32(parser.wrapping_add(INI_CURSOR));
        let ch = c.lb(cursor);
        c.bus
            .write32(parser.wrapping_add(INI_CURSOR), cursor.wrapping_add(1));
        c.g[V0][0] = ch;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a7ef0(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let parser = c.g[A0][0] as u32;
        let cursor = c.bus.read32(parser.wrapping_add(INI_CURSOR));
        c.bus
            .write32(parser.wrapping_add(INI_CURSOR), cursor.wrapping_add(1));
        let v = c.bus.read32(CFG_EXPECT_RESULT);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a7b08(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(CFG_NEXT_MODE) == 0 {
            let parser = c.g[A0][0] as u32;
            let cursor = c.bus.read32(parser.wrapping_add(INI_CURSOR));
            c.bus
                .write32(parser.wrapping_add(INI_CURSOR), cursor.wrapping_add(1));
            c.g[V0][0] = 0;
        } else {
            let n = c.bus.read32(CTR_NEXT);
            c.bus.write32(CTR_NEXT, n.wrapping_add(1));
            let v = c.bus.read32(SCRIPT_NEXT + 4 * (n % 64));
            c.g[V0][0] = sx(v);
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a7a90(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG_SKIP_RESULT);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_0041aa88(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CTR_STRCMP);
        c.bus.write32(CTR_STRCMP, n.wrapping_add(1));
        let v = c.bus.read32(SCRIPT_STRCMP + 4 * (n % 64));
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_0041ad80(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CTR_STRSTR);
        c.bus.write32(CTR_STRSTR, n.wrapping_add(1));
        let v = c.bus.read32(SCRIPT_STRSTR + 4 * (n % 64));
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a7e60(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.f[0] = c.bus.read32(CFG_FLOAT_BITS);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_002a7ea8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG_INT_RESULT);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002a_d5f0, fake_002ad5f0);
            hook(0x002a_62f0, fake_002a62f0);
            hook(0x002a_6848, fake_002a6848);
            hook(0x002a_7718, fake_002a7718);
            hook(0x002a_4cf8, fake_002a4cf8);
            hook(0x002a_4e38, fake_002a4e38);
            hook(0x002a_64a0, fake_002a64a0);
            hook(0x002a_6648, fake_002a6648);
            hook(0x002a_5cd8, fake_002a5cd8);
            hook(0x002a_78f8, fake_002a78f8);
            hook(0x002a_7f90, fake_002a7f90);
            hook(0x002a_78e0, fake_002a78e0);
            hook(0x002a_7ef0, fake_002a7ef0);
            hook(0x002a_7b08, fake_002a7b08);
            hook(0x002a_7a90, fake_002a7a90);
            hook(0x002a_7e60, fake_002a7e60);
            hook(0x002a_7ea8, fake_002a7ea8);
            hook(0x0031_7e98, fake_00317e98);
            hook(0x0041_aa88, fake_0041aa88);
            hook(0x0041_ad80, fake_0041ad80);
        });
        c.bus.write32(CFG_VOICE_MINUS_ONE, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(GATE, MAGIC);
    }

    // --- Harnesses. ----------------------------------------------------------------------------

    fn run(typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    fn run_mapped(
        typed: fn(&mut Cpu),
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// Boundary map that drops the internal `CrowdAudio_DecodeSourceHandle` call record (folded
    /// into the pure `decode_source_handle` core); every other call stays compared.
    fn map_drop_decode(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] == 0x002a_72c0 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    macro_rules! value_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    value_pair!(
        new_crowd_audio_instance_start_anticipate,
        a_crowd_audio_instance_start_anticipate
    );
    value_pair!(new_ini_parser_get_char, a_ini_parser_get_char);
    value_pair!(new_ini_parser_skip_comment, a_ini_parser_skip_comment);
    value_pair!(new_ini_parser_skip_to_eol, a_ini_parser_skip_to_eol);
    value_pair!(new_ini_parser_find_section, a_ini_parser_find_section);
    value_pair!(
        new_ini_parser_find_section_prefix,
        a_ini_parser_find_section_prefix
    );
    value_pair!(new_ini_parser_get_float, a_ini_parser_get_float);
    value_pair!(new_ini_parser_get_int, a_ini_parser_get_int);

    // --- CrowdAudio fixtures and tests. --------------------------------------------------------

    fn fix_instance_remove_source(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = THIS;
        for i in 0..0x80u32 {
            c.bus.write32(this + 4 * i, r.next_u32());
        }
        put_sound_globals(c);
        let case = seed % 10;
        let id: u64 = match case {
            0 => 0x8000_0001_0000_0001,
            8 => 0x0000_0001_0000_0001,
            // One past the fifteen: its words are the count, the handle and the word after.
            _ if seed >= 60 => 15,
            _ => 1,
        };
        let idx = id as u32;
        let slot = this
            .wrapping_add(CROWD_SOURCES)
            .wrapping_add(idx.wrapping_mul(CROWD_SOURCE_SIZE));
        c.bus.write32(this + CROWD_INSTANCE_SOURCES, 2);
        c.bus.write32(this + CROWD_INSTANCE_QUEUED, r.next_u32());
        c.bus.write32(this + CROWD_INSTANCE_HANDLE, 0x7fff_fff0);
        c.bus.write32(this + CROWD_INSTANCE_FIELD_178, r.next_u32());
        c.bus.write32(this + CROWD_INSTANCE_STATE, 5);
        c.bus.write32(this + CROWD_INSTANCE_VOLUME, 0x3e00_0000);
        c.bus.write32(this + CROWD_INSTANCE_FIELD_18C, r.next_u32());
        // The source's record is one of the three inside the instance.
        let g = seed / 10 % 3;
        let record = this + 0xe0 + 0x30 * g;
        let sample = r.next_u32();
        c.bus.write32(record, sample);
        c.bus.write32(REMOVE_RECORD, g);
        c.bus.write32(REMOVE_SAMPLE, sample);
        c.bus.write32(record + 4, 0x7fff_fff0);
        c.bus.write32(record + 8, 1);
        c.bus.write32(slot, record);
        c.bus.write32(slot + 8, record);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = id;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        match case {
            0 => {}
            1 => {
                c.bus.write32(slot, 0);
            }
            2 => {
                c.bus.write32(record + 8, 2);
                c.bus.write32(this + CROWD_INSTANCE_SOURCES, 2);
            }
            3 => {
                c.bus.write32(record + 8, 1);
                c.bus.write32(record + 4, 0xffff_ffff);
                c.bus.write32(this + CROWD_INSTANCE_SOURCES, 2);
            }
            4 | 8 => {
                c.bus.write32(record + 8, 1);
                c.bus.write32(record + 4, 0x7fff_fff0);
                c.bus.write32(this + CROWD_INSTANCE_SOURCES, 2);
            }
            5 => {
                c.bus.write32(record + 8, 2);
                c.bus.write32(this + CROWD_INSTANCE_SOURCES, 1);
                c.bus.write32(this + CROWD_INSTANCE_VOLUME, 0x3f80_0000);
                c.bus.write32(this + CROWD_INSTANCE_HANDLE, 0x7fff_fff0);
                c.bus.write32(this + CROWD_INSTANCE_STATE, 2);
                c.f[12] = 0;
            }
            6 => {
                c.bus.write32(record + 8, 1);
                c.bus.write32(record + 4, 0x7fff_fff0);
                c.bus.write32(this + CROWD_INSTANCE_SOURCES, 1);
                c.bus.write32(this + CROWD_INSTANCE_HANDLE, 0xffff_ffff);
                c.bus.write32(this + CROWD_INSTANCE_STATE, 5);
            }
            7 => {
                c.bus.write32(record + 8, 1);
                c.bus.write32(record + 4, 0xffff_ffff);
                c.bus.write32(this + CROWD_INSTANCE_SOURCES, 1);
                c.bus.write32(this + CROWD_INSTANCE_VOLUME, 0x3f80_0000);
                c.bus.write32(this + CROWD_INSTANCE_HANDLE, 0x7fff_fff0);
                c.bus.write32(this + CROWD_INSTANCE_STATE, 2);
                c.f[12] = 0x3f80_0000;
            }
            _ => {
                c.bus.write32(record + 8, 1);
                c.bus.write32(record + 4, 0x7fff_fff0);
                c.bus.write32(this + CROWD_INSTANCE_SOURCES, 1);
                c.bus.write32(this + CROWD_INSTANCE_VOLUME, 0x3f80_0000);
                c.bus.write32(this + CROWD_INSTANCE_HANDLE, 0x7fff_fff0);
                c.bus.write32(this + CROWD_INSTANCE_STATE, 5);
                c.f[12] = 1;
            }
        }
        adopt_stale::<CrowdInstance>(c, this);
        adopt_vbase(c, seed, SND_MGR);
    }

    /// `CrowdAudio_InstanceRemoveSource`: negative 64-bit id (including a noncanonical high
    /// word with a positive low word), empty/non-empty source slot, reference count > 1 and
    /// reaching zero, record handle negative/non-negative (call a2=1), remaining sources
    /// non-zero/zero, volume above/at-or-below the clamp, instance handle negative/non-negative,
    /// fade zero/denormal/non-zero (call a2=2), state 2 and other, noncanonical positive id.
    #[test]
    fn crowd_audio_instance_remove_source_boundary() {
        run(a_crowd_audio_instance_remove_source, 90, &|c, r, seed| {
            c.pc = 0x002a_62f0;
            fix_instance_remove_source(c, r, seed)
        });
    }

    fn fix_instance_remove_all(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = THIS;
        for i in 0..0x60u32 {
            c.bus.write32(this + 4 * i, r.next_u32());
        }
        for i in 0..15u32 {
            let slot = this
                .wrapping_add(CROWD_SOURCES)
                .wrapping_add(i.wrapping_mul(CROWD_SOURCE_SIZE));
            let present = (seed + i * 7) % 3 != 0;
            c.bus.write32(slot, if present { VOICE } else { 0 });
        }
        c.f[12] = match seed % 3 {
            0 => 0,
            1 => 0x3e00_0000,
            _ => r.next_u32(),
        };
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `CrowdAudio_InstanceRemoveAllSources`: all-empty, mixed and non-empty 15-slot record
    /// tables; zero, small and random fades forwarded as `f12` to each removal.
    #[test]
    fn crowd_audio_instance_remove_all_sources_boundary() {
        run(
            a_crowd_audio_instance_remove_all_sources,
            12,
            &|c, r, seed| {
                c.pc = 0x002a_6430;
                fix_instance_remove_all(c, r, seed)
            },
        );
    }

    fn fix_instance_start_anticipate(c: &mut Cpu, _r: &mut Rng, seed: u32) {
        let this = THIS;
        c.bus.write32(
            this + CROWD_INSTANCE_STATE,
            if seed % 2 == 0 { 0 } else { seed + 1 },
        );
        c.g[A0][0] = sx(this);
    }

    /// `CrowdAudio_InstanceStartAnticipate`: zero state (writes 1) and already-set state
    /// (leaves it unchanged).
    #[test]
    fn crowd_audio_instance_start_anticipate_boundary() {
        run_mapped(
            new_crowd_audio_instance_start_anticipate,
            8,
            fakes::kernel_map,
            &|c, r, seed| {
                c.pc = 0x002a_67f0;
                fix_instance_start_anticipate(c, r, seed)
            },
        );
    }

    fn fix_instance_stop_anticipate(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = THIS;
        let state = if seed % 2 == 0 {
            2
        } else if seed % 4 == 1 {
            0
        } else {
            1
        };
        c.bus.write32(this + CROWD_INSTANCE_STATE, state);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `CrowdAudio_InstanceStopAnticipate`: state 2 (calls stop sound, then clears state) and
    /// states 0/1 (clears without a call).
    #[test]
    fn crowd_audio_instance_stop_anticipate_boundary() {
        run(a_crowd_audio_instance_stop_anticipate, 16, &|c, r, seed| {
            c.pc = 0x002a_6808;
            fix_instance_stop_anticipate(c, r, seed)
        });
    }

    fn fix_instance_stop_sound(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = THIS;
        put_sound_globals(c);
        let volume = match seed % 3 {
            0 => 0x3f80_0000,
            1 => CROWD_VOLUME_CLAMP,
            _ => 0xbe80_0000,
        };
        let handle = if seed % 2 == 0 {
            0x7fff_fff0
        } else {
            0xffff_fffe
        };
        c.bus.write32(this + CROWD_INSTANCE_VOLUME, volume);
        c.bus.write32(this + CROWD_INSTANCE_STATE, r.next_u32());
        c.bus.write32(this + CROWD_INSTANCE_HANDLE, handle);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        adopt_vbase(c, seed, SND_MGR);
    }

    /// `CrowdAudio_InstanceStopSound`: volume above the clamp (stores the clamp), equal, and
    /// negative (no store); handle non-negative (calls with a2=2, f12=0, invalidates handle)
    /// and negative (no call or handle write).
    #[test]
    fn crowd_audio_instance_stop_sound_boundary() {
        run(a_crowd_audio_instance_stop_sound, 24, &|c, r, seed| {
            c.pc = 0x002a_6848;
            fix_instance_stop_sound(c, r, seed)
        });
    }

    /// The three calls on voice -1, every other seed unwinding out of the stop they make:
    /// nobody owns its bytes during the call or after it.
    #[test]
    fn voice_minus_one_is_never_owned() {
        type Fixture = fn(&mut Cpu, &mut Rng, u32);
        let calls: [(fn(&mut Cpu), fn(&mut Cpu), Fixture); 3] = [
            (
                ssx3_game_base::difftest::fakes::deleted_body,
                a_crowd_audio_instance_start_anticipate,
                fix_instance_start_anticipate,
            ),
            (
                ssx3_game_base::difftest::fakes::deleted_body,
                a_crowd_audio_instance_stop_anticipate,
                fix_instance_stop_anticipate,
            ),
            (
                ssx3_game_base::difftest::fakes::deleted_body,
                a_crowd_audio_instance_stop_sound,
                fix_instance_stop_sound,
            ),
        ];
        for (_, typed, fixture) in calls {
            for seed in 0..12 {
                let run = |f: fn(&mut Cpu)| {
                    let mut c = crate::difftest::fresh();
                    let mut r = fakes::machine(&mut c, seed, MAGIC as u64, 0);
                    c.g[RA][0] = sx(0x0040_0000);
                    arm(&mut c);
                    fixture(&mut c, &mut r, seed);
                    c.bus.write32(CFG_VOICE_MINUS_ONE, 1);
                    c.bus.write32(CFG_UNWIND, 8 * (seed / 6));
                    f(&mut c);
                    nobody_owns_voice_minus_one(&mut c);
                    let bytes: Vec<u8> = (0..0x190).map(|i| c.bus.read8(THIS + i)).collect();
                    (c.pc == 0x0040_0000, bytes)
                };
                vectors::note_debug(&run(typed));
                vectors::check_outcome(seed, &vectors::Digest::default());
            }
        }
    }

    fn fix_crowd_unload(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = THIS;
        for i in 0..0x100u32 {
            c.bus.write32(this + 4 * i, r.next_u32());
        }
        let base = DATA + 0x22000;
        match seed % 3 {
            0 => {
                c.bus.write32(this + CROWD_INSTANCE_COUNT, 0);
                c.bus.write32(this + 0x14, r.next_u32());
            }
            1 => {
                c.bus.write32(base - 0x10, 0);
                c.bus.write32(this + CROWD_INSTANCE_COUNT, base);
                c.bus.write32(this + 0x14, r.next_u32());
            }
            _ => {
                let count = 1 + (seed % 2);
                c.bus.write32(base - 0x10, count);
                c.bus.write32(this + CROWD_INSTANCE_COUNT, base);
                c.bus.write32(this + 0x14, r.next_u32());
            }
        }
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `CrowdAudio_Unload`: no instance array; a non-empty block with count 0 (no destruction,
    /// still freed); count 1 and 2 (destroys in reverse order, then frees `base-0x10`). All
    /// seeds run the three 0x54-byte sample-list groups (9 FreeSampleList calls).
    #[test]
    fn crowd_audio_unload_boundary() {
        run(a_crowd_audio_unload, 12, &|c, r, seed| {
            c.pc = 0x002a_6f38;
            fix_crowd_unload(c, r, seed)
        });
    }

    fn fix_decode_source_handle(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let handle = if seed % 2 == 0 {
            r.next_u32() | 0x8000_0000
        } else {
            r.next_u32()
        };
        c.g[A0][0] = sx(r.next_u32());
        c.g[A1][0] = sx(handle);
        c.g[A2][0] = sx(OUT1);
        c.g[A3][0] = sx(OUT2);
    }

    /// `CrowdAudio_DecodeSourceHandle`: low-byte index and arithmetic-shifted source word for
    /// handles with and without the sign bit set (leaf, no calls).
    #[test]
    fn crowd_audio_decode_source_handle_boundary() {
        run_mapped(
            a_crowd_audio_decode_source_handle,
            8,
            fakes::kernel_map,
            &|c, r, seed| {
                c.pc = 0x002a_72c0;
                fix_decode_source_handle(c, r, seed)
            },
        );
    }

    fn fix_crowd_remove_source(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = THIS;
        let inst = DATA + 0x21000;
        let id: u64 = match seed % 4 {
            0 => 0x8000_0000_0000_0001,
            1 => 0x0000_0001_0000_0002,
            2 => 0x0000_0000_0000_0123,
            _ => 0x0000_0001_0000_0102,
        };
        let has_inst = seed % 4 != 1;
        c.bus
            .write32(this + CROWD_INSTANCE_COUNT, if has_inst { inst } else { 0 });
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = id;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `CrowdAudio_RemoveSource`: negative 64-bit id, zero instance array, normal id and a
    /// noncanonical positive high-word id; decoded index/source reach the downstream call with
    /// the fade, while the folded internal decode call record is mapped out.
    #[test]
    fn crowd_audio_remove_source_boundary() {
        run_mapped(
            a_crowd_audio_remove_source,
            16,
            map_drop_decode,
            &|c, r, seed| {
                c.pc = 0x002a_72d8;
                fix_crowd_remove_source(c, r, seed)
            },
        );
    }

    fn fix_crowd_set_source_param(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = THIS;
        let inst = DATA + 0x21000;
        let id: u64 = match seed % 4 {
            0 => 0x8000_0000_0000_0001,
            1 => 0x0000_0001_0000_0002,
            2 => 0x0000_0000_0000_0123,
            _ => 0x0000_0001_0000_0102,
        };
        let has_inst = seed % 4 != 1;
        c.bus
            .write32(this + CROWD_INSTANCE_COUNT, if has_inst { inst } else { 0 });
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        let param = r.next_u32();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = id;
        c.g[A2][0] = sx(param);
        c.g[A3][0] = 0;
    }

    /// `CrowdAudio_SetSourceParam`: negative 64-bit id, zero instance array, normal id and
    /// noncanonical positive high-word id; decoded instance/source and the parameter reach the
    /// downstream call while the folded decode record is mapped out.
    #[test]
    fn crowd_audio_set_source_param_boundary() {
        run_mapped(
            a_crowd_audio_set_source_param,
            16,
            map_drop_decode,
            &|c, r, seed| {
                c.pc = 0x002a_7340;
                fix_crowd_set_source_param(c, r, seed)
            },
        );
    }

    fn fix_crowd_play(c: &mut Cpu, r: &mut Rng, seed: u32, a2_is_voice: bool) {
        let this = THIS;
        let voices = DATA + 0x21000;
        let voices = if seed % 2 == 0 { 0 } else { voices };
        c.bus.write32(this + CROWD_VOICES, voices);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        let arg = r.next_u32() | 1;
        let voice = 1 + (seed % 3);
        c.g[A0][0] = sx(this);
        if a2_is_voice {
            c.g[A1][0] = sx(arg);
            c.g[A2][0] = sx(voice);
            c.g[A3][0] = 0;
        } else {
            c.g[A1][0] = sx(voice);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        }
    }

    /// `CrowdAudio_PlayTrick`: no voice pool (no call) and voice `1..3` forwarded with the
    /// argument; the computed voice pointer is `*(self + 0x18) + voice * 0x190`.
    #[test]
    fn crowd_audio_play_trick_boundary() {
        run(a_crowd_audio_play_trick, 16, &|c, r, seed| {
            c.pc = 0x002a_73a8;
            fix_crowd_play(c, r, seed, true)
        });
    }

    /// `CrowdAudio_PlayFall`: same branches through the fall instance player.
    #[test]
    fn crowd_audio_play_fall_boundary() {
        run(a_crowd_audio_play_fall, 16, &|c, r, seed| {
            c.pc = 0x002a_73d8;
            fix_crowd_play(c, r, seed, true)
        });
    }

    /// `CrowdAudio_StopAnticipate`: no voice pool (no call) and voice index in `a1` forwarded.
    #[test]
    fn crowd_audio_stop_anticipate_boundary() {
        run(a_crowd_audio_stop_anticipate, 16, &|c, r, seed| {
            c.pc = 0x002a_7438;
            fix_crowd_play(c, r, seed, false)
        });
    }

    fn fix_push_play_params(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let s0 = DATA + 0x20000;
        let s1 = s0 + PP_SUB;
        c.bus.write32(HOLDER, s0);
        for i in 0..6u32 {
            c.bus.write32(s0 + PP_SOURCE + 4 * i, r.next_u32());
        }
        let new_count = 1 + (seed % 3);
        c.bus.write32(s0 + PP_COUNT, new_count - 1);
        let arrays: [(u32, u32); 14] = [
            (0x20, DATA + 0x28000),
            (PP_ARRAY_34, DATA + 0x28100),
            (PP_ARRAY_38, DATA + 0x28200),
            (PP_ARRAY_3C, DATA + 0x28300),
            (PP_ARRAY_60, DATA + 0x28400),
            (PP_ARRAY_64, DATA + 0x28480),
            (PP_ARRAY_68, DATA + 0x28500),
            (PP_ARRAY_6C, DATA + 0x28580),
            (PP_ARRAY_70, DATA + 0x28600),
            (PP_ARRAY_74, DATA + 0x28680),
            (PP_ARRAY_78, DATA + 0x28700),
            (PP_ARRAY_7C, DATA + 0x28780),
            (PP_ARRAY_80, DATA + 0x28800),
            (PP_ARRAY_84, DATA + 0x28880),
        ];
        for (off, ptr) in arrays {
            c.bus.write32(s1 + off, ptr);
        }
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(HOLDER);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        adopt_vbase(c, seed, HOLDER);
    }

    /// `CrowdAudio_PushPlayParams`: counts 0/1/2 (new count 1/2/3), 24-byte parameter copy
    /// through the unaligned load/store pairs, the per-source clears and constants
    /// (`100/90/50/127/1`), and the `memset(addr, 0, 8)` of the embedded option slot.
    /// (Straight-line body: no branches.)
    #[test]
    fn crowd_audio_push_play_params_boundary() {
        run(a_crowd_audio_push_play_params, 8, &|c, r, seed| {
            c.pc = 0x002a_7468;
            fix_push_play_params(c, r, seed)
        });
    }

    // --- IniParser fixtures and tests. ---------------------------------------------------------

    fn fix_ini_get_char(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let byte = match seed % 4 {
            0 => 0u8,
            1 => 0x7f,
            2 => 0x80,
            _ => r.next_u32() as u8,
        };
        c.bus.write8(CSTR, byte);
        c.bus.write8(CSTR + 1, 0);
        c.bus.write32(PARSER + INI_CURSOR, CSTR);
        c.g[A0][0] = sx(PARSER);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `IniParser_GetChar`: NUL, positive, sign-bit-set and random bytes; checks the returned
    /// sign-extended character and the advanced cursor word.
    #[test]
    fn ini_parser_get_char_boundary() {
        run_mapped(
            new_ini_parser_get_char,
            8,
            fakes::kernel_map,
            &|c, r, seed| {
                c.pc = 0x002a_78e0;
                fix_ini_get_char(c, r, seed)
            },
        );
    }

    fn fix_ini_skip_comment(c: &mut Cpu, _r: &mut Rng, seed: u32) {
        let (ch, skipped) = match seed % 10 {
            0 | 5 => (0u8, 0u32),
            1 => (b'#', 1),
            6 => (b'#', 0),
            2 => (b';', 1),
            7 => (b';', 0),
            3 | 8 => (b'a', 0),
            _ => (0xff, 0),
        };
        c.bus.write8(CSTR, ch);
        c.bus.write8(CSTR + 1, 0);
        c.bus.write32(PARSER + INI_CURSOR, CSTR);
        c.bus.write32(CFG_SKIP_RESULT, skipped);
        set_args4(c, PARSER, 0, 0, 0);
        c.f[12] = 0x1111;
        c.f[13] = 0x2222;
    }

    /// `IniParser_SkipComment`: NUL (returns 1, no call), `#` and `;` with skip-to-eol
    /// returning 1 and 0, other ASCII (returns 0, no call), and high-bit byte.
    #[test]
    fn ini_parser_skip_comment_boundary() {
        run(new_ini_parser_skip_comment, 20, &|c, r, seed| {
            c.pc = 0x002a_79c8;
            fix_ini_skip_comment(c, r, seed)
        });
    }

    fn fix_ini_skip_section_headers(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let text: &[u8] = if seed % 2 == 0 { b"x\0" } else { b"[[[x\0" };
        write_bytes(c, CSTR, text);
        c.bus.write32(PARSER + INI_CURSOR, CSTR);
        c.bus.write32(CFG_NEXT_MODE, 0);
        set_args4(c, PARSER, 0, 0, 0);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    /// `IniParser_SkipSectionHeaders`: non-header text (one skip-whitespace then section-end
    /// call) and consecutive `[...]` headers (loop runs three times, then ends).
    #[test]
    fn ini_parser_skip_section_headers_boundary() {
        run(a_ini_parser_skip_section_headers, 16, &|c, r, seed| {
            c.pc = 0x002a_7a20;
            fix_ini_skip_section_headers(c, r, seed)
        });
    }

    fn fix_ini_skip_to_eol(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let text: &[u8] = match seed % 6 {
            0 => b"\0",
            1 => b"\r\0",
            2 => b"\n\0",
            3 => b"abc\0",
            4 => b"a\r\0",
            _ => b"x\n\0",
        };
        write_bytes(c, CSTR, text);
        c.bus.write32(PARSER + INI_CURSOR, CSTR);
        set_args4(c, PARSER, 0, 0, 0);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    /// `IniParser_SkipToEol`: empty (returns 1), leading CR/LF (0), characters ending in NUL
    /// (1) and ending in CR/LF (0), through the advancing GetChar fake.
    #[test]
    fn ini_parser_skip_to_eol_boundary() {
        run(new_ini_parser_skip_to_eol, 24, &|c, r, seed| {
            c.pc = 0x002a_7a90;
            fix_ini_skip_to_eol(c, r, seed)
        });
    }

    fn fix_ini_find_section(c: &mut Cpu, _r: &mut Rng, seed: u32) {
        reset_scripts(c);
        c.bus.write32(CFG_NEXT_MODE, 1);
        let parser = PARSER;
        c.bus.write32(parser + INI_CURSOR, CSTR);
        set_args4(c, parser, NAME, 0, 0);
        c.pc = 0x002a_7bf8;
        let case = seed % 4;
        if case == 0 {
            c.bus.write8(CSTR, 0);
            return;
        }
        c.bus.write8(CSTR, b'A');
        match case {
            1 => {
                c.bus.write32(SCRIPT_NEXT, 0);
            }
            2 => {
                c.bus.write32(SCRIPT_NEXT, SECTION1);
                c.bus.write32(SCRIPT_NEXT + 4, SECTION2);
                c.bus.write32(SCRIPT_STRCMP, 1);
                c.bus.write32(SCRIPT_STRCMP + 4, 0);
            }
            _ => {
                c.bus.write32(SCRIPT_NEXT, SECTION1);
                c.bus.write32(SCRIPT_NEXT + 4, SECTION2);
                c.bus.write32(SCRIPT_NEXT + 8, 0);
                c.bus.write32(SCRIPT_STRCMP, 1);
                c.bus.write32(SCRIPT_STRCMP + 4, 2);
            }
        }
    }

    /// `IniParser_FindSection`: cursor NUL (0, no calls), NextSection null (0), one mismatch
    /// then a match (1), and two mismatches then end of sections (0).
    #[test]
    fn ini_parser_find_section_boundary() {
        run(new_ini_parser_find_section, 24, &|c, r, seed| {
            fix_ini_find_section(c, r, seed)
        });
    }

    fn fix_ini_find_section_prefix(c: &mut Cpu, _r: &mut Rng, seed: u32) {
        reset_scripts(c);
        c.bus.write32(CFG_NEXT_MODE, 1);
        let parser = PARSER;
        c.bus.write32(parser + INI_CURSOR, CSTR);
        set_args4(c, parser, PREFIX, 0, 0);
        c.pc = 0x002a_7c68;
        let case = seed % 6;
        if case == 0 {
            c.bus.write8(CSTR, 0);
            return;
        }
        c.bus.write8(CSTR, b'A');
        match case {
            1 => {
                c.bus.write32(SCRIPT_NEXT, 0);
            }
            2 => {
                c.bus.write32(SCRIPT_NEXT, SECTION1);
                c.bus.write32(SCRIPT_STRSTR, PREFIX);
            }
            3 => {
                c.bus.write32(SCRIPT_NEXT, SECTION1);
                c.bus.write32(SCRIPT_STRSTR, OTHER);
                c.bus.write32(SCRIPT_STRSTR + 4, SECTION1);
            }
            4 => {
                c.bus.write32(SCRIPT_NEXT, SECTION1);
                c.bus.write32(SCRIPT_NEXT + 4, 0);
                c.bus.write32(SCRIPT_STRSTR, OTHER);
                c.bus.write32(SCRIPT_STRSTR + 4, OTHER2);
            }
            _ => {
                c.bus.write32(SCRIPT_NEXT, SECTION1);
                c.bus.write32(SCRIPT_NEXT + 4, SECTION2);
                c.bus.write32(SCRIPT_STRSTR, OTHER);
                c.bus.write32(SCRIPT_STRSTR + 4, OTHER2);
                c.bus.write32(SCRIPT_STRSTR + 8, PREFIX);
            }
        }
    }

    /// `IniParser_FindSectionPrefix`: cursor NUL, NextSection null, first `strstr(prefix,
    /// section)` matching, second `strstr(section, prefix)` matching, both missing and next
    /// section null, and both missing then a later section matching.
    #[test]
    fn ini_parser_find_section_prefix_boundary() {
        run(new_ini_parser_find_section_prefix, 24, &|c, r, seed| {
            fix_ini_find_section_prefix(c, r, seed)
        });
    }

    fn fix_ini_read_quoted(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let parser = PARSER;
        let cursor = CSTR;
        c.bus.write32(parser + INI_CURSOR, cursor);
        c.bus.write32(CFG_EXPECT_RESULT, 0);
        c.bus.write8(cursor, b'"');
        if seed % 2 == 0 {
            c.bus.write8(cursor + 1, b'"');
            c.bus.write8(cursor + 2, 0);
        } else {
            let len = 1 + (seed % 4);
            for i in 0..len {
                let mut ch = if (seed + i) % 5 == 0 {
                    0xffu8
                } else {
                    b'a' + ((r.next_u32() % 26) as u8)
                };
                if ch == b'"' {
                    ch = b'a';
                }
                c.bus.write8(cursor + 1 + i, ch);
            }
            c.bus.write8(cursor + 1 + len, b'"');
            c.bus.write8(cursor + 2 + len, 0);
        }
        set_args4(c, parser, 0, 0, 0);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    /// `IniParser_ReadQuotedString`: empty `""` (no GetChar calls) and 1..4-character quoted
    /// strings, including high-bit bytes; the buffer gets the copied bytes and a NUL terminator.
    #[test]
    fn ini_parser_read_quoted_string_boundary() {
        run(a_ini_parser_read_quoted_string, 16, &|c, r, seed| {
            c.pc = 0x002a_7cf0;
            fix_ini_read_quoted(c, r, seed)
        });
    }

    fn fix_ini_get_float(c: &mut Cpu, r: &mut Rng, seed: u32) {
        reset_scripts(c);
        let parser = PARSER;
        let out = OUT;
        c.bus.write32(parser + INI_CURSOR, CSTR);
        c.bus.write32(CFG_EXPECT_RESULT, 0);
        c.bus.write32(out, 0xdead_beef);
        let case = seed % 3;
        c.bus.write32(SCRIPT_STRCMP, if case == 0 { 1 } else { 0 });
        if case == 1 {
            c.bus.write32(CFG_EXPECT_RESULT, 1);
        }
        c.bus.write32(CFG_FLOAT_BITS, r.edge_f32());
        set_args4(c, parser, NAME, out, 0);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    /// `IniParser_GetFloat`: name mismatch (returns 0, no expect), failed `=` expect (returns
    /// 0, no read), and success (ReadFloat's `f0` stored raw to the output word, returns 1).
    #[test]
    fn ini_parser_get_float_boundary() {
        run(new_ini_parser_get_float, 24, &|c, r, seed| {
            c.pc = 0x002a_8070;
            fix_ini_get_float(c, r, seed)
        });
    }

    fn fix_ini_get_int(c: &mut Cpu, r: &mut Rng, seed: u32) {
        reset_scripts(c);
        let parser = PARSER;
        let out = OUT;
        c.bus.write32(parser + INI_CURSOR, CSTR);
        c.bus.write32(CFG_EXPECT_RESULT, 0);
        c.bus.write32(out, 0xdead_beef);
        let case = seed % 3;
        c.bus.write32(SCRIPT_STRCMP, if case == 0 { 1 } else { 0 });
        if case == 1 {
            c.bus.write32(CFG_EXPECT_RESULT, 1);
        }
        c.bus.write32(CFG_INT_RESULT, r.next_u32());
        set_args4(c, parser, NAME, out, 0);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    /// `IniParser_GetInt`: name mismatch, failed `=` expect, and success (ReadInt's word stored
    /// to the output word, returns 1).
    #[test]
    fn ini_parser_get_int_boundary() {
        run(new_ini_parser_get_int, 24, &|c, r, seed| {
            c.pc = 0x002a_80d8;
            fix_ini_get_int(c, r, seed)
        });
    }
    // --- Owned IniParser value. ----------------------------------------------------------------

    fn ini_cpu() -> Box<Cpu> {
        crate::difftest::fresh()
    }

    /// A parser over `text` (NUL-terminated at `CSTR`), cursor at the start.
    fn ini_over(c: &mut Cpu, text: &[u8]) -> IniParser {
        write_bytes(c, CSTR, text);
        c.bus.write8(CSTR + text.len() as u32, 0);
        IniParser::from_parts(text.len() as u32, CSTR)
    }

    fn consumed(p: &IniParser) -> u32 {
        p.ptr - CSTR
    }

    #[test]
    fn ini_value_load_store_round_trip() {
        let mut c = ini_cpu();
        c.bus.write32(PARSER, 0x1234);
        c.bus.write32(PARSER + 4, CSTR);
        c.bus.write32(PARSER + INI_CURSOR, CSTR + 3);
        for i in 0..INI_TOKEN_LEN as u32 {
            c.bus.write8(PARSER + INI_BUFFER + i, (i * 7 + 1) as u8);
        }
        let p = IniParser::load(&mut c, PARSER);
        assert_eq!((p.file_size, p.base, p.ptr), (0x1234, CSTR, CSTR + 3));
        let other = PARSER + 0x1000;
        p.store(&mut c, other);
        for i in 0..INI_PARSER_SIZE {
            assert_eq!(
                c.bus.read8(PARSER + i),
                c.bus.read8(other + i),
                "byte {i:#x}"
            );
        }
        assert_eq!(IniParser::load(&mut c, other), p);
    }

    #[test]
    fn ini_value_get_char() {
        let mut c = ini_cpu();
        let mut p = ini_over(&mut c, b"A\x80");
        assert_eq!(p.get_char(&mut c), 0x41);
        assert_eq!(p.get_char(&mut c), -128);
        assert_eq!(p.get_char(&mut c), 0);
        assert_eq!(consumed(&p), 3);
    }

    #[test]
    fn ini_value_skip_to_eol_and_comment() {
        let mut c = ini_cpu();
        let mut p = ini_over(&mut c, b"abc\nx");
        assert_eq!(p.skip_to_eol(&mut c), 0);
        assert_eq!(consumed(&p), 3);
        let mut p = ini_over(&mut c, b"abc");
        assert_eq!(p.skip_to_eol(&mut c), 1);
        let mut p = ini_over(&mut c, b"\r");
        assert_eq!(p.skip_to_eol(&mut c), 0);
        assert_eq!(consumed(&p), 0);
        let mut p = ini_over(&mut c, b"");
        assert_eq!(p.skip_to_eol(&mut c), 1);

        assert_eq!(ini_over(&mut c, b"").skip_comment(&mut c), 1);
        let mut p = ini_over(&mut c, b"a");
        assert_eq!(p.skip_comment(&mut c), 0);
        assert_eq!(consumed(&p), 0);
        let mut p = ini_over(&mut c, b"# c\ny");
        assert_eq!(p.skip_comment(&mut c), 0);
        assert_eq!(consumed(&p), 3);
        let mut p = ini_over(&mut c, b";only");
        assert_eq!(p.skip_comment(&mut c), 1);
    }

    #[test]
    fn ini_value_skip_whitespace_and_section_end() {
        let mut c = ini_cpu();
        let mut p = ini_over(&mut c, b" \t\r\nabc");
        assert_eq!(p.skip_whitespace(&mut c), 0);
        assert_eq!(consumed(&p), 4);
        let mut p = ini_over(&mut c, b"  [sec]");
        assert_eq!(p.skip_whitespace(&mut c), 1);
        assert_eq!(consumed(&p), 2);
        let mut p = ini_over(&mut c, b"   ");
        assert_eq!(p.skip_whitespace(&mut c), 1);
        // The comment runs to its line end, then the line end is blank.
        let mut p = ini_over(&mut c, b"# c\n  x");
        assert_eq!(p.skip_whitespace(&mut c), 0);
        assert_eq!(consumed(&p), 6);

        assert!(ini_over(&mut c, b"").at_section_end(&mut c));
        assert!(ini_over(&mut c, b"  [x").at_section_end(&mut c));
        assert!(!ini_over(&mut c, b"  x").at_section_end(&mut c));
        let mut p = ini_over(&mut c, b"abc");
        p.ptr += 3;
        assert!(p.at_section_end(&mut c));
    }

    #[test]
    fn ini_value_expect() {
        let mut c = ini_cpu();
        let mut p = ini_over(&mut c, b"  ab");
        assert_eq!(p.expect(&mut c, b"ab"), 0);
        assert_eq!(consumed(&p), 4);
        let mut p = ini_over(&mut c, b"  ax");
        assert_eq!(p.expect(&mut c, b"ab"), 1);
        // The text ends first: the character of `text` where the input ran out.
        let mut p = ini_over(&mut c, b"a");
        assert_eq!(p.expect(&mut c, b"ab"), b'b' as u32);
        let mut p = ini_over(&mut c, b"");
        assert_eq!(p.expect(&mut c, b"x"), b'x' as u32);
        let mut p = ini_over(&mut c, b"zz");
        assert_eq!(p.expect(&mut c, b""), 0);
        assert_eq!(consumed(&p), 0);
    }

    #[test]
    fn ini_value_next_section_and_find() {
        let mut c = ini_cpu();
        let mut p = ini_over(&mut c, b"foo\n[Name]\nrest");
        assert_eq!(p.next_section(&mut c).as_deref(), Some(&b"Name"[..]));
        assert_eq!(p.token(), b"Name");
        assert_eq!(consumed(&p), 10);
        assert_eq!(
            ini_over(&mut c, b"[]").next_section(&mut c).as_deref(),
            Some(&b""[..])
        );
        assert_eq!(ini_over(&mut c, b"abc").next_section(&mut c), None);
        assert_eq!(ini_over(&mut c, b"").next_section(&mut c), None);

        let text = b"[A]\n[B]\nx=1";
        let mut p = ini_over(&mut c, text);
        assert!(p.find_section(&mut c, b"b"));
        assert_eq!(consumed(&p), 7);
        let mut p = ini_over(&mut c, text);
        assert!(!p.find_section(&mut c, b"zz"));

        let text = b"[Crowd1]\n";
        assert!(ini_over(&mut c, text).find_section_prefix(&mut c, b"Crowd1x"));
        assert!(ini_over(&mut c, text).find_section_prefix(&mut c, b"Cr"));
        assert!(!ini_over(&mut c, text).find_section_prefix(&mut c, b"Zed"));
    }

    #[test]
    fn ini_value_skip_section_headers() {
        let mut c = ini_cpu();
        let mut p = ini_over(&mut c, b"[A] [B]  x");
        p.skip_section_headers(&mut c);
        assert_eq!(consumed(&p), 9);
        let mut p = ini_over(&mut c, b"  x");
        p.skip_section_headers(&mut c);
        assert_eq!(consumed(&p), 2);
    }

    #[test]
    fn ini_value_tokens_and_values() {
        let mut c = ini_cpu();
        let mut p = ini_over(&mut c, b"  foo bar");
        assert_eq!(p.read_token(&mut c), b"foo");
        assert_eq!(consumed(&p), 5);
        assert_eq!(p.read_token(&mut c), b"bar");

        let mut p = ini_over(&mut c, b"  \"hello world\" x");
        assert_eq!(p.read_quoted_string(&mut c), b"hello world");
        assert_eq!(consumed(&p), 15);
        let mut p = ini_over(&mut c, b"\"\"");
        assert_eq!(p.read_quoted_string(&mut c), b"");

        let mut p = ini_over(&mut c, b" = \"val\"");
        p.set_token(b"Name");
        assert_eq!(p.get_string(&mut c, b"name").as_deref(), Some(&b"val"[..]));
        let mut p = ini_over(&mut c, b" = \"val\"");
        p.set_token(b"Name");
        assert_eq!(p.get_string(&mut c, b"other"), None);
        assert_eq!(consumed(&p), 0);
        let mut p = ini_over(&mut c, b" \"val\"");
        p.set_token(b"Name");
        assert_eq!(p.get_string(&mut c, b"Name"), None);

        let mut p = ini_over(&mut c, b"= 42\n");
        p.set_token(b"Count");
        assert_eq!(p.get_int(&mut c, b"count"), Some(42));
        let mut p = ini_over(&mut c, b"= -7");
        p.set_token(b"Count");
        assert_eq!(p.get_int(&mut c, b"Other"), None);
        assert_eq!(p.get_int(&mut c, b"Count"), Some(-7));
        let mut p = ini_over(&mut c, b"= 1.5");
        p.set_token(b"bpm");
        assert_eq!(p.get_float(&mut c, b"BPM"), Some(FpuF32(1.5f32.to_bits())));
        let mut p = ini_over(&mut c, b"= junk");
        assert_eq!(p.read_int(&mut c), 0);
        assert_eq!(p.read_float(&mut c), FpuF32(0));
    }
}

/// What `sscanf(text, "%d", &v)` stores in `v` (newlib: leading white space, an optional sign and
/// the digits go through the 64-bit `strtol`, which saturates there, and the `int` gets its low
/// word); `None` when the text holds no number.
fn scan_int(text: &[u8]) -> Option<i32> {
    let mut i = 0;
    while text.get(i).is_some_and(|b| matches!(b, b' ' | 9..=13)) {
        i += 1;
    }
    let negative = text.get(i) == Some(&b'-');
    if matches!(text.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let start = i;
    let mut value: u64 = 0;
    while let Some(digit) = text.get(i).filter(|b| b.is_ascii_digit()) {
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(digit - b'0'));
        i += 1;
    }
    if i == start {
        return None;
    }
    let limit = i64::MAX as u64 + u64::from(negative);
    let value = value.min(limit);
    let signed = if negative {
        (value as i64).wrapping_neg()
    } else {
        value as i64
    };
    Some(signed as i32)
}

/// What `sscanf(text, "%f", &v)` stores in `v` (newlib: leading white space, then the longest
/// `[sign] digits [. digits] [e [sign] digits]` with at least one mantissa digit goes through
/// `strtod`, and the double is cut to a float): its bits; `None` when the text holds no number.
/// Hexadecimal, `inf` and `nan` spellings are not read.
fn scan_float(text: &[u8]) -> Option<u32> {
    let mut i = 0;
    while text.get(i).is_some_and(|b| matches!(b, b' ' | 9..=13)) {
        i += 1;
    }
    let start = i;
    if matches!(text.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let from = *i;
        while text.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - from
    };
    let mut mantissa = digits(&mut i);
    if text.get(i) == Some(&b'.') {
        i += 1;
        mantissa += digits(&mut i);
    }
    if mantissa == 0 {
        return None;
    }
    if matches!(text.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(text.get(j), Some(b'-' | b'+')) {
            j += 1;
        }
        if digits(&mut j) != 0 {
            i = j;
        }
    }
    let number = std::str::from_utf8(&text[start..i]).ok()?;
    let value: f64 = number.parse().ok()?;
    // The old `sscanf` negates by subtraction from zero: a zero result is +0.0 whatever the sign
    // ("-0.0" reads as 0.0).
    let value = value as f32;
    Some(if value == 0.0 { 0 } else { value.to_bits() })
}
