//! `soundsys_35` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-35`): the two crowd
//! instance play wrappers, `MIDIBanks_Play`, `PS2SoundManager_AllocSpuBlock`, `CrowdAudio_dtor`,
//! the four empty update-loop leaves and `SSXAudioSystem_RiderSay20BC`.
//!
//! The crowd/MIDI objects, the embedded push queue of the bank monitor (`monitor + 0x1d8`, whose
//! `+0x1c` top overlaps `monitor + 0x1f4`), the bank monitor's instance array and the SPU block
//! lists stay in guest RAM at their game addresses and layout (other areas and register-level
//! callees still read them); fields are accessed through named offsets below. Calls to every
//! other function stay `gcall`/`call_ptr` by address so the call logs match the old bodies'
//! (same-unit calls included).
//!
//! The two dispatcher-shaped old bodies (`MIDIBanks_Play` and
//! `PS2SoundManager_AllocSpuBlock`) use structured loops (`AllocSpuBlock` keeps its
//! `deliver_event_here` back-edge; `MIDIBanks_Play` and `CrowdAudio_dtor` deliver no events in
//! their loops); their adapters hand mid-function resumes back to `jump_out`. The crowd system
//! (`gp + 0x608`), the MIDI banks and the crowd object are the audio system: their first word is
//! the `cBankSys::_vb$12cBankManager` virtual-base word, read with `audio_vbase`.
//! `CrowdAudio_dtor` builds its two stack vtable copies (`0x483818` 0x20 bytes and `0x483838`
//! 0x38 bytes, patching entry 1's this-delta) in a 0xc0 scratch frame below `sp` when `flags == 0`,
//! the accepted stack-vtable bridge. `PS2SoundManager_AllocSpuBlock` lends a 0x50-byte zeroed
//! stack word to `SNDSYS_getLargestUnusedMem` (the old frame size); it is not read back by the
//! typed body.
//!
//! Floats: `CrowdAudio_InstancePlay*` adds the two record bend floats with `FpuF32`;
//! `MIDIBanks_Play` uses `FpuF32` for the volume scaling and its `< 127.0f` / `<= 0.0f` compares
//! (`from_i32`, `mul`, `lt`, `le`, `to_i32`). Not reproduced on purpose: cycle charges, stack
//! frames and saved registers (apart from the vtable copies and the lent word), stale argument
//! registers for callees that do not read them, register leftovers of void functions, and the
//! FPU scratch registers `f0`..`f3`. Kernel services: none (the SND lock/unlock calls remain
//! guest calls by address).

use crate::abi::{arg, arg64, div};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::sound_state::{change_crowd, read_crowd};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, Ps2SoundManager, SsxAudio, audio_vbase, read_audio, read_audio_base,
    read_ps2_sound_manager, with_ps2_sound_manager,
};
use ssx3_game_base::scratch;
use ssx3_game_base::vbase::vbase;

use crate::soundsys_10::{bm, bm_mut, set_position};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CROWD_AUDIO_INSTANCE_STOP_SOUND: u32 = 0x002a_6848;
const CROWD_AUDIO_PICK_RANDOM_SAMPLE: u32 = 0x002a_4ca0;
const MIDI_BANKS_PUSH_PLAY_PARAMS: u32 = 0x002a_8450;
const MIDI_BANKS_PLAY: u32 = 0x002a_86b8;
const BANK_MONITOR_ADD_INSTANCE: u32 = 0x002a_cfe0;
const SOUND_REQUEST_SET_BANK_SAMPLE_2: u32 = 0x002a_bd38;
const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_UNLOCK: u32 = 0x003b_58d8;
const SNDMIDI_PLAY: u32 = 0x003b_9a00;
const PS2_SOUND_MANAGER_POP_FREE_SPU_BLOCK: u32 = 0x002a_92b8;
const SNDSYS_GET_LARGEST_UNUSED_MEM: u32 = 0x003b_5b68;
const SNDSYS_SET_MEM_LIMITS: u32 = 0x003b_5b20;
const CROWD_AUDIO_UNLOAD: u32 = 0x002a_6f38;
const CROWD_AUDIO_DELETE_SAMPLE_LIST: u32 = 0x002a_4be0;
const MIDI_BANKS_DTOR: u32 = 0x002a_82d8;
const SOUND_ARRAY_RELEASE: u32 = 0x0028_bb10;
const SOUND_MANAGER_REF_DTOR: u32 = 0x002a_dee8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const IS_SPEECH_VOLUME_ON: u32 = 0x0029_f0a0;
const SPEECH_IS_INSTANCE_READY: u32 = 0x002b_0e28;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const SPEECH_SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const CHARACTER_TO_SPEECH_MASK: u32 = 0x0029_f2b0;
const SPCH_MAKE_KEY: u32 = 0x003d_8008;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp`-relative slots: the MIDI bank pointer (`*(gp+0x608)`, whose first word is the bank
/// monitor) and the speech post-hook pointer (`gp+0x173c`).
const GP_MIDI_BANK: u32 = 0x608;
const GP_SPEECH_HOOK: u32 = 0x173c;

/// The game-mode byte the speech path checks (`0x0053_5c11`).
const GAME_MODE_BYTE: u32 = 0x0053_5c11;

/// `gp + 0x608` points at the MIDI bank object: `*bank` is the bank monitor, `+0x10` the
/// 8-byte sound-table entries. Per-voice crowd records start 0x1c into the bank object (0x54
/// bytes each, the two bend floats at `+0x48`/`+0x4c` relative to the record).
#[cfg(test)]
const BANK_ENTRIES: u32 = 0x10;
const BANK_RECORDS: u32 = 0x1c;
const BANK_RECORD_STRIDE: u32 = 0x54;
const BANK_RECORD_FALL: u32 = 0x48;
const BANK_RECORD_RISE: u32 = 0x4c;

/// The bank monitor (the first word of the MIDI bank object): top of the push queue
/// (`+0x1f4`), inline handle array (`+0x1fc`), params pointer (`+0x1f8`), volumes pointer
/// (`+0x210`), samples pointer (`+0x214`), global pointers (`+0x23c`, `+0x24c`), radii pointer
/// (`+0x244`), echo timers pointer (`+0x248`), bank table pointer (`+0xacc`), and the SPU block
/// manager fields (`+0x30c`, `+0x318`, `+0x31c`).
#[cfg(test)]
const MON_TOP: u32 = 0x1f4;
const MON_HANDLES: u32 = 0x1fc;
#[cfg(test)]
const MON_PARAMS: u32 = 0x1f8;
#[cfg(test)]
const MON_SAMPLES: u32 = 0x214;
#[cfg(test)]
const MON_GLOBALS_23C: u32 = 0x23c;
#[cfg(test)]
const MON_GLOBALS_24C: u32 = 0x24c;
#[cfg(test)]
const MON_TIMERS: u32 = 0x248;
#[cfg(test)]
const MON_BANKS: u32 = 0xacc;
#[cfg(test)]
const MON_SPU_SIZE: u32 = 0x30c;
#[cfg(test)]
const MON_SPU_HEAD: u32 = 0x318;
#[cfg(test)]
const MON_SPU_LOCKED: u32 = 0x31c;

/// The embedded push queue (`monitor + 0x1d8`); its fields overlap the monitor words at the
/// same absolute offsets.
const QUEUE: u32 = 0x1d8;
#[cfg(test)]
const QUEUE_VOLUMES: u32 = 0x38;
#[cfg(test)]
const QUEUE_RADII: u32 = 0x6c;

/// `CrowdAudioInstance` (`this`): the active handle checked at `+0xd4`, fields copied into the
/// queue at `+0x178`/`+0x17c`/`+0`, the bend curve/time (`+0x184`/`+0x188`), `+0xd8` passed to
/// push-params, and the play results at `+0x174`/`+0x18c`.
const INST_ACTIVE: u32 = 0x10;
#[cfg(test)]
const INST_HANDLE: u32 = 0xd4;
#[cfg(test)]
const INST_HANDLE_D8: u32 = 0xd8;
#[cfg(test)]
const INST_OUT_174: u32 = 0x174;
#[cfg(test)]
const INST_FIELD_178: u32 = 0x178;
#[cfg(test)]
const INST_FIELD_17C: u32 = 0x17c;
#[cfg(test)]
const INST_BEND_CURVE: u32 = 0x184;
#[cfg(test)]
const INST_BEND_TIME: u32 = 0x188;
#[cfg(test)]
const INST_OUT_18C: u32 = 0x18c;

/// `CrowdAudio` destructor: the bank manager is `*this` (the audio system's
/// `cBankSys::_vb$12cBankManager` word, read with `audio_vbase`); its `cSoundSys` reference is
/// the `cSndPlayOpts::_vb$9cSoundSys` word at `manager + 0x1d8` (read with `vbase`); the vtable words are at `this + 0xc`, `monitor + 0xab0`, `monitor + 0x1d4`
/// and `reference + 4`; the three 0x54-byte crowd entries span `+0x1c` through `+0x118`.
const MON_AB0: u32 = 0xab0;
const MON_1D4: u32 = 0x1d4;
const MON_MGR_REF: u32 = 0x1d8;
const CROWD_VTABLE_A: u32 = 0xc;
const CROWD_ENTRY_START: u32 = 0x1c;
const CROWD_ENTRY_STRIDE: u32 = 0x54;
const CROWD_ENTRIES_END: u32 = 0x118;
const CROWD_SAMPLE_LIST_A: u32 = 0x30;
const CROWD_SAMPLE_LIST_B: u32 = 0x18;

/// The four vtable tables copied by `CrowdAudio_dtor` (`0x4837f8`, `0x483818`, `0x483b48`,
/// `0x483838`).
const VT_CROWD_OWN: u32 = 0x0048_37f8;
const VT_CROWD_SOUND_MREF: u32 = 0x0048_3818;
const VT_CROWD_BANK: u32 = 0x0048_3b48;
const VT_CROWD_BANK_2: u32 = 0x0048_3838;

/// `SSXAudioSystem` speech subobject (`+0x5560`).
const AUDIO_SPEECH: u32 = 0x5560;

/// The 8-byte echo period constant read by `MIDIBanks_Play` (`0x004a_3748`).
const MIDI_ECHO_PERIOD: u32 = 0x004a_3748;

/// `PS2SoundManager` blocks: list head at `+0x318`, 0x18-byte block nodes at `+0xc + 0x18*i`
/// (`+0` pointer result, `+4` length, `+8` field, `+0xc` size, `+0x10` kind, `+0x14` next).
const SPU_BLOCK_START: u32 = 0xc;
const SPU_BLOCK_STRIDE: u32 = 0x18;
const SPU_BLOCK_PTR: u32 = 0x0;
const SPU_BLOCK_LENGTH: u32 = 0x4;
const SPU_BLOCK_FIELD: u32 = 0x8;
const SPU_BLOCK_SIZE: u32 = 0xc;
const SPU_BLOCK_KIND: u32 = 0x10;
const SPU_BLOCK_NEXT: u32 = 0x14;

/// Entry/end addresses for the dispatch-shaped adapters.
const MIDI_BANKS_PLAY_ENTRY: u32 = 0x002a_86b8;
const MIDI_BANKS_PLAY_END: u32 = 0x002a_8b24;
const ALLOC_SPU_ENTRY: u32 = 0x002a_8fd8;
const ALLOC_SPU_END: u32 = 0x002a_9128;
const ALLOC_SPU_LOOP_HEAD: u32 = 0x002a_9018;

const F127: FpuF32 = FpuF32(0x42fe_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr8(c: &mut Cpu, a: u32, v: u8) {
    c.sb(a, v as u64);
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A word of the audio system around the play-option queue at `queue` (`monitor + 0x1d8`).
fn qd<T>(c: &mut Cpu, queue: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, queue, BANK_MONITOR, f)
}

/// A float (`field`, `CROWD_ATTACK` or `CROWD_DECAY`) of the crowd record of `voice` in the audio
/// system `bank` as its bits (a voice past the three records stays a guest read).
fn crowd_float(c: &mut Cpu, bank: u32, voice: u32, decay: bool) -> u32 {
    let typed = read_audio(c, bank, |a| {
        a.crowd_data.get(voice as usize).map(|d| {
            if decay {
                d.decay.to_bits()
            } else {
                d.attack.to_bits()
            }
        })
    });
    typed.unwrap_or_else(|| {
        let record = bank
            .wrapping_add(voice.wrapping_mul(BANK_RECORD_STRIDE))
            .wrapping_add(BANK_RECORDS);
        let at = record.wrapping_add(if decay {
            BANK_RECORD_RISE
        } else {
            BANK_RECORD_FALL
        });
        rd32(c, at)
    })
}

/// `mPosition[count]` of the bank manager at `monitor` (a count past the four stays a guest read).
fn position_at(c: &mut Cpu, monitor: u32, count: u32) -> u32 {
    let typed = bm(c, monitor, |a| a.opts_position.get(count as usize).copied());
    typed.unwrap_or_else(|| {
        let at = monitor.wrapping_add(count << 2).wrapping_add(MON_HANDLES);
        rd32(c, at)
    })
}

/// The index of the node record at `node` in the sound manager at `this` (`mNodes[32]`), when it
/// is one.
fn node_index(this: u32, node: u32) -> Option<usize> {
    let off = node.wrapping_sub(this).wrapping_sub(SPU_BLOCK_START);
    if off.is_multiple_of(SPU_BLOCK_STRIDE)
        && off / SPU_BLOCK_STRIDE < Ps2SoundManager::NODES as u32
    {
        Some((off / SPU_BLOCK_STRIDE) as usize)
    } else {
        None
    }
}

/// The word at `off` of the node record at `node` (the sound manager's `mNodes`, or a record
/// elsewhere, read through a peek).
fn node_get(c: &mut Cpu, this: u32, node: u32, off: u32) -> u32 {
    match node_index(this, node) {
        Some(i) => read_ps2_sound_manager(c, this, |m| {
            let n = &m.nodes[i];
            match off {
                SPU_BLOCK_PTR => n.index as u32,
                SPU_BLOCK_LENGTH => n.low_addr as u32,
                SPU_BLOCK_FIELD => n.high_addr as u32,
                SPU_BLOCK_SIZE => n.size as u32,
                SPU_BLOCK_KIND => n.state as u32,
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
                SPU_BLOCK_PTR => n.index = v,
                SPU_BLOCK_LENGTH => n.low_addr = v,
                SPU_BLOCK_FIELD => n.high_addr = v,
                SPU_BLOCK_SIZE => n.size = v,
                SPU_BLOCK_KIND => n.state = v,
                _ => n.next = v,
            }
        }),
        None => {
            let at = node.wrapping_add(off);
            c.lend_at(&[at], |c| wr32(c, at, value));
        }
    }
}

/// The low-byte clamp of a signed level word: negative `0`, 127 or more `127`, otherwise its
/// low byte (the `sb` result of the old clamp sequences).
fn clamp_level(word: u32) -> u32 {
    let v = word as i32;
    if v < 0 {
        0
    } else if v < 127 {
        word & 0xff
    } else {
        127
    }
}

/// Call `f` with whole 64-bit `a0`..`a3` and return the whole 64-bit `v0`.
fn call4(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// Call `f` with whole 64-bit `a0`..`a3` and `t0`..`t3`.
fn call8(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// Call `f` with whole 64-bit `a0`..`a3` and `t0`, leaving `t1`..`t3` untouched.
fn call_t0(c: &mut Cpu, f: u32, a: [u64; 4], t0: u64) -> R<u64> {
    let [a0, a1, a2, a3] = a;
    Ok(icall(c, f, &Args::whole(&[a0, a1, a2, a3, t0]))?.v0)
}

// --- CrowdAudio_InstancePlayTrick / InstancePlayFall. ------------------------------------------

/// The shared body of `CrowdAudio_InstancePlayTrick` (0x2a64a0) and
/// `CrowdAudio_InstancePlayFall` (0x2a6648): stop the instance's sound, and when its `+0xd4`
/// handle is set, pick a sample for the voice from the MIDI bank record, compute the bend time
/// (fall + rise floats), push the params, store the queue fields, play the MIDI bank, and save
/// the returned handle and the next/previous voice.
fn crowd_audio_instance_play(c: &mut Cpu, this: u32, voice: u32, fall: bool) -> R<()> {
    call4(c, CROWD_AUDIO_INSTANCE_STOP_SOUND, [sx(this), 0, 0, 0])?;
    if read_crowd(c, this, |i| i.source_count) == 0 {
        return Ok(());
    }
    let bank = rd32(c, gp(c).wrapping_add(GP_MIDI_BANK));
    let rec_off = voice.wrapping_mul(BANK_RECORD_STRIDE);
    change_crowd(c, this, |i| i.cheer_kind = voice);
    let record = bank.wrapping_add(rec_off).wrapping_add(BANK_RECORDS);
    let f0 = FpuF32(crowd_float(c, bank, voice, false));
    let pick_arg = if fall {
        sx(record.wrapping_add(0x18))
    } else {
        sx(record)
    };
    let f1 = FpuF32(crowd_float(c, bank, voice, true));
    let bend = f0 + f1;
    change_crowd(c, this, |i| i.volume = bend.0);
    // `pick_arg` is a sample list inside the audio system, read (and kept) by the pick.
    let sample = c.lend_at(&[pick_arg as u32], |c| {
        call4(c, CROWD_AUDIO_PICK_RANDOM_SAMPLE, [pick_arg, 0, 0, 0])
    })?;
    if sample == 0 {
        return Ok(());
    }
    // Push the play params: bank, instance handle (+0xd8), picked sample.
    let bank = rd32(c, gp(c).wrapping_add(GP_MIDI_BANK));
    let handle = read_crowd(c, this, |i| i.handle);
    call4(
        c,
        MIDI_BANKS_PUSH_PLAY_PARAMS,
        [sx(bank), sx(handle), sample, 0],
    )?;
    // Queue the instance's active copy.
    let bank = rd32(c, gp(c).wrapping_add(GP_MIDI_BANK));
    let monitor = audio_vbase(c, bank, SsxAudio::BANK_SYS_VBASE);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_position(c, monitor, count, this.wrapping_add(INST_ACTIVE));
    // Store the level word at volumes[count].
    let monitor = audio_vbase(c, bank, SsxAudio::BANK_SYS_VBASE);
    let field = read_crowd(c, this, |i| i.loudness);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let queue = monitor.wrapping_add(QUEUE);
    let levels = bm(c, monitor, |a| a.opts_base_vol);
    let addr = levels.wrapping_add(count << 2);
    wr32(c, addr, field);
    // Clamp the volumes[idx] level word into its params record byte at params + count * 0x18.
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let idx = qd(c, queue, |a| a.opts_inst as u32);
    let levels2 = bm(c, monitor, |a| a.opts_base_vol);
    let offset = count.wrapping_mul(0x18);
    let params = bm(c, monitor, |a| a.opts_current);
    let levels_at = levels2.wrapping_add(idx << 2);
    let word = rd32(c, levels_at);
    let target = offset.wrapping_add(params);
    wr8(c, target, clamp_level(word) as u8);
    // Store the level's fields into the per-count tables and remember `*this`.
    let bank = rd32(c, gp(c).wrapping_add(GP_MIDI_BANK));
    let monitor = audio_vbase(c, bank, SsxAudio::BANK_SYS_VBASE);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let field17c = read_crowd(c, this, |i| i.vol_control);
    let table = bm(c, monitor, |a| a.opts_vol_control);
    let slot = table.wrapping_add(count << 2);
    wr32(c, slot, field17c);
    let bank = rd32(c, gp(c).wrapping_add(GP_MIDI_BANK));
    let monitor = audio_vbase(c, bank, SsxAudio::BANK_SYS_VBASE);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let table = bm(c, monitor, |a| a.opts_external_vol);
    let slot = table.wrapping_add(count << 2);
    wr32(c, slot, 1);
    let bank = rd32(c, gp(c).wrapping_add(GP_MIDI_BANK));
    let self_word = read_crowd(c, this, |i| i.id_word);
    let monitor = audio_vbase(c, bank, SsxAudio::BANK_SYS_VBASE);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let table = bm(c, monitor, |a| a.opts_viewport);
    let slot = table.wrapping_add(count << 2);
    wr32(c, slot, self_word);
    let bank = rd32(c, gp(c).wrapping_add(GP_MIDI_BANK));
    let played = call4(c, MIDI_BANKS_PLAY, [sx(bank), sx(self_word), 1, 0x18])?;
    let next_voice = if fall { !voice } else { voice.wrapping_add(1) };
    change_crowd(c, this, |i| {
        i.cheer_handle = played as u32;
        i.reaction = next_voice;
    });
    Ok(())
}

/// `void CrowdAudio_InstancePlayTrick(CrowdAudioInstance* self, int voice, int arg)`
/// (0x2a64a0): play a trick sound on one voice.
pub fn crowd_audio_instance_play_trick(c: &mut Cpu, this: u32, voice: u32) -> R<()> {
    crowd_audio_instance_play(c, this, voice, false)
}

/// `void CrowdAudio_InstancePlayFall(CrowdAudioInstance* self, int voice, int arg)`
/// (0x2a6648): the fall sound on one voice.
pub fn crowd_audio_instance_play_fall(c: &mut Cpu, this: u32, voice: u32) -> R<()> {
    crowd_audio_instance_play(c, this, voice, true)
}

// --- MIDIBanks_Play. ---------------------------------------------------------------------------

/// `int MIDIBanks_Play(MIDIBanks* self)` (0x2a86b8): settle the top level's volume byte in its
/// 0x18-byte record (from the level array clamped to 0..127; a new sample scales by the record's
/// gain float into the level array first), play the level under the sound lock when its radius
/// is zero and the bank entry is enabled, add a bank-monitor instance (attaching the sample when
/// one was created), queue the level's echo timers decaying by the gain percentage, and pop the
/// level. Returns the play result (`-1` when the level was not played).
pub fn midi_banks_play(c: &mut Cpu, self_: u32) -> R<u64> {
    let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let queue = monitor.wrapping_add(QUEUE);
    let idx = qd(c, queue, |a| a.opts_inst as u32);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let entry_levels = qd(c, queue, |a| a.opts_base_vol);
    let level = rd32(c, entry_levels.wrapping_add(idx << 2));
    let handle = position_at(c, monitor, count);
    let s5 = level;
    if handle != 0 {
        // 0x8718: clear the count's level entry and store the idx level byte into the count's
        // record.
        let count = bm(c, monitor, |a| a.opts_inst as u32);
        let levels = qd(c, queue, |a| a.opts_base_vol);
        wr32(c, levels.wrapping_add(count << 2), 0);
        let count = bm(c, monitor, |a| a.opts_inst as u32);
        let idx = qd(c, queue, |a| a.opts_inst as u32);
        let levels = qd(c, queue, |a| a.opts_base_vol);
        let offset = count.wrapping_mul(0x18);
        let params = qd(c, queue, |a| a.opts_current);
        let addr = levels.wrapping_add(idx << 2);
        let word = rd32(c, addr);
        let target = offset.wrapping_add(params);
        wr8(c, target, clamp_level(word) as u8);
    } else {
        // 0x87a0: a new sample for this level scales the level word by the sample's float.
        let samples = qd(c, queue, |a| a.opts_vol_control);
        let idx = qd(c, queue, |a| a.opts_inst as u32);
        let sample = rd32(c, samples.wrapping_add(idx << 2));
        if sample != 0 {
            // 0x87bc.
            let idx1 = qd(c, queue, |a| a.opts_inst as u32);
            let count1 = bm(c, monitor, |a| a.opts_inst as u32);
            let idx2 = qd(c, queue, |a| a.opts_inst as u32);
            let samples = qd(c, queue, |a| a.opts_vol_control);
            let sample_ptr = rd32(c, samples.wrapping_add(idx1 << 2));
            let levels_at = entry_levels.wrapping_add(idx2 << 2);
            let levels_count = entry_levels.wrapping_add(count1 << 2);
            let value = FpuF32::from_i32(rd32(c, levels_at) as i32);
            let gain = FpuF32(rd32(c, sample_ptr));
            let product = value * gain;
            let stored = if !product.lt(F127) {
                0x7f
            } else if !FpuF32::ZERO.le(product) {
                0
            } else {
                product.to_i32() as u32
            };
            wr32(c, levels_count, stored);
            // 0x8888: clamp the idx level word into the idx record byte (re-reading the word
            // just stored when count == idx).
            let idx_a = qd(c, queue, |a| a.opts_inst as u32);
            let idx_b = qd(c, queue, |a| a.opts_inst as u32);
            let levels = qd(c, queue, |a| a.opts_base_vol);
            let params = qd(c, queue, |a| a.opts_current);
            let offset = (idx_a as i32).wrapping_mul(0x18) as u32;
            let addr = levels.wrapping_add(idx_b << 2);
            let word = rd32(c, addr);
            let target = offset.wrapping_add(params);
            wr8(c, target, clamp_level(word) as u8);
        }
    }
    // 0x8904.
    let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let entries = read_audio(c, self_, |a| a.midi_banks);
    let banks = bm(c, monitor, |a| a.bank_manager_bank);
    let entry = entries.wrapping_add(count << 3);
    let bank_index = rd32(c, entry);
    let bank = banks.wrapping_add(bank_index.wrapping_mul(0x60));
    let bank_word = rd32(c, bank);
    let sound: u64 = if sx(bank_word) == 1 {
        sx(rd32(c, bank.wrapping_add(4)))
    } else {
        u64::MAX
    };
    // 0x8944.
    let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let queue = monitor.wrapping_add(QUEUE);
    let idx = qd(c, queue, |a| a.opts_inst as u32);
    let radii = qd(c, queue, |a| a.opts_radius);
    let radius = FpuF32(rd32(c, radii.wrapping_add(idx << 2)));
    let mut fp: u64 = u64::MAX;
    if radius.eq_s(FpuF32::ZERO) && (sound as i64) >= 0 {
        // 0x897c: lock, play, unlock.
        let entry_addr = (count << 3).wrapping_add(entries);
        let sample_word = rd32(c, entry_addr.wrapping_add(4));
        let _ = call4(c, SND_LOCK, [sx(radii), sx(banks), 0x60, sx(entries)])?;
        let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
        let count_now = bm(c, monitor, |a| a.opts_inst as u32);
        let params_base = bm(c, monitor, |a| a.opts_current);
        let play_params = params_base.wrapping_add(count_now.wrapping_mul(0x18));
        let result = call_t0(
            c,
            SNDMIDI_PLAY,
            [sx(play_params), sx(sample_word), sound, u64::MAX],
            0x18,
        )?;
        fp = result;
        let _ = call4(c, SND_UNLOCK, [0; 4])?;
    }
    // 0x89b8 / 0x89bc: add the bank-monitor instance and attach the sample if one was returned.
    let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let inst = call4(
        c,
        BANK_MONITOR_ADD_INSTANCE,
        [sx(monitor.wrapping_add(QUEUE)), fp, sx(s5), 2],
    )?;
    if inst != 0 {
        let entries2 = read_audio(c, self_, |a| a.midi_banks);
        let entry = entries2.wrapping_add(count << 3);
        let sample_word = rd32(c, entry.wrapping_add(4));
        let _ = call4(
            c,
            SOUND_REQUEST_SET_BANK_SAMPLE_2,
            [inst, sx(sample_word), sound, 0],
        )?;
    }
    // 0x89f0: queue the echo timers.
    let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let count_now = bm(c, monitor, |a| a.opts_inst as u32);
    let timers = bm(c, monitor, |a| a.opts_delay);
    let slot = timers.wrapping_add(count_now << 4);
    let count_word = rd32(c, slot.wrapping_add(4));
    if (count_word as i32 as i64) > 0 {
        let volume_word = rd32(c, slot.wrapping_add(0xc));
        let prod = (s5 as i32).wrapping_mul(volume_word as i32);
        let gain = rd32(c, slot.wrapping_add(8));
        let first_count = count_word.wrapping_sub(1);
        wr32(c, slot.wrapping_add(4), first_count);
        let s7 = count << 3;
        let q = div(c, prod as u32, 100).0;
        let mut delay = sx(rd32(c, slot));
        let mut prod = (q as i32).wrapping_mul(gain as i32);
        loop {
            let q = div(c, prod as u32, 100).0;
            let mut vol = q as i32 as i64;
            if !(vol < 128) {
                vol = 0x7f;
            }
            if !(-1 < vol) {
                vol = 0;
            }
            if vol == 0 {
                break;
            }
            let period = Addr(MIDI_ECHO_PERIOD).read_u64_unaligned(c);
            let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
            let queue = monitor.wrapping_add(QUEUE);
            let entries = read_audio(c, self_, |a| a.midi_banks);
            let idx = qd(c, queue, |a| a.opts_inst as u32);
            let samples = qd(c, queue, |a| a.opts_vol_control);
            let entry = entries.wrapping_add(s7);
            let entry1 = rd32(c, entry.wrapping_add(4));
            let sample = rd32(c, samples.wrapping_add(idx << 2));
            let entry0 = rd32(c, entry);
            let _ = call8(
                c,
                BANK_MONITOR_ADD_TIMER,
                [
                    sx(monitor.wrapping_add(QUEUE)),
                    delay,
                    period,
                    sx(sample),
                    sx(entry0),
                    sx(entry1),
                    sx(vol as u32),
                    0,
                ],
            )?;
            let left = rd32(c, slot.wrapping_add(4));
            if (left as i32 as i64) <= 0 {
                break;
            }
            let next = left.wrapping_sub(1);
            let fb = rd32(c, slot.wrapping_add(8));
            wr32(c, slot.wrapping_add(4), next);
            let p2 = (vol as i32).wrapping_mul(fb as i32);
            let inc = rd32(c, slot);
            delay = sx((delay as u32).wrapping_add(inc));
            prod = p2;
        }
    }
    // 0x8ae0: pop the level and return the play result.
    let monitor = audio_vbase(c, self_, SsxAudio::BANK_SYS_VBASE);
    let top = bm(c, monitor, |a| a.opts_inst as u32);
    bm_mut(c, monitor, |a| a.opts_inst = top.wrapping_sub(1) as i32);
    Ok(fp)
}

// --- PS2SoundManager_AllocSpuBlock. ------------------------------------------------------------

/// `void* PS2SoundManager_AllocSpuBlock(PS2SoundManager* self, int size)` (0x2a8fd8): walk the
/// in-use block list for an exact size (unlink and return it), split a free block when the
/// found block is larger (return the new block with `size` and shrink the found one), or take a
/// free block from the SND SPU memory manager when the largest unused chunk fits (returns `-1`
/// when it does not, `-2` when the manager is locked).
pub fn ps2_sound_manager_alloc_spu_block(c: &mut Cpu, this: u32, size: u64) -> R<u64> {
    let head = read_ps2_sound_manager(c, this, |m| m.free_node_head);
    if head < 0 {
        return alloc_spu_fresh(c, this, size);
    }
    let mut offset = (head as u32).wrapping_mul(SPU_BLOCK_STRIDE);
    let mut prev: u32 = 0;
    loop {
        let block = this.wrapping_add(offset).wrapping_add(SPU_BLOCK_START);
        let block_size_word = sx(node_get(c, this, block, SPU_BLOCK_SIZE));
        if block_size_word != size {
            let smaller = (size as i64) < (block_size_word as i64);
            if smaller {
                // 0x90d0: pop a free block and split.
                let new_block =
                    call4(c, PS2_SOUND_MANAGER_POP_FREE_SPU_BLOCK, [sx(this), 0, 0, 0])?;
                let nb = new_block as u32;
                let field = node_get(c, this, block, SPU_BLOCK_FIELD);
                let len = field.wrapping_sub(size as u32);
                node_set(c, this, nb, SPU_BLOCK_KIND, 2);
                node_set(c, this, nb, SPU_BLOCK_NEXT, 0xffff_ffff);
                node_set(c, this, nb, SPU_BLOCK_FIELD, field);
                node_set(c, this, nb, SPU_BLOCK_LENGTH, len);
                node_set(c, this, nb, SPU_BLOCK_SIZE, size as u32);
                node_set(c, this, block, SPU_BLOCK_FIELD, len);
                let old_size = node_get(c, this, block, SPU_BLOCK_SIZE);
                let new_size = old_size.wrapping_sub(size as u32);
                node_set(c, this, block, SPU_BLOCK_SIZE, new_size);
                let value = node_get(c, this, nb, SPU_BLOCK_PTR);
                return Ok(sx(value));
            }
            // 0x9054: advance to the next block or take a fresh one.
            let next = node_get(c, this, block, SPU_BLOCK_NEXT) as i32;
            if next >= 0 {
                prev = block;
                offset = (next as u32).wrapping_mul(SPU_BLOCK_STRIDE);
                if event_due(c) {
                    deliver_event_here(c, ALLOC_SPU_LOOP_HEAD);
                }
                continue;
            }
            return alloc_spu_fresh(c, this, size);
        }
        // 0x9030: exact size; unlink from the previous block and return it.
        node_set(c, this, block, SPU_BLOCK_KIND, 2);
        if prev != 0 {
            let next = node_get(c, this, block, SPU_BLOCK_NEXT);
            node_set(c, this, prev, SPU_BLOCK_NEXT, next);
        }
        node_set(c, this, block, SPU_BLOCK_NEXT, 0xffff_ffff);
        let value = node_get(c, this, block, SPU_BLOCK_PTR);
        return Ok(sx(value));
    }
}

/// The fresh-allocation path (0x9060..0x90c8) of `PS2SoundManager_AllocSpuBlock`.
fn alloc_spu_fresh(c: &mut Cpu, this: u32, size: u64) -> R<u64> {
    // The word `SndSys_GetLargestUnusedMem` is given the address of.
    let free = scratch::lend(c, 0x10, |c, base| -> R<u64> {
        wr32(c, base, 0);
        call4(c, SNDSYS_GET_LARGEST_UNUSED_MEM, [sx(base), 0, 0, 0])
    })?;
    if (free as i64) < (size as i64) {
        return Ok(u64::MAX);
    }
    if read_ps2_sound_manager(c, this, |m| m.mem_load_limited) != 0 {
        return Ok(0xffff_ffff_ffff_fffe);
    }
    // 0x9084.
    let popped = call4(c, PS2_SOUND_MANAGER_POP_FREE_SPU_BLOCK, [sx(this), 0, 0, 0])?;
    let nb = popped as u32;
    let old_size = read_ps2_sound_manager(c, this, |m| m.main_mem_high_addr as u32);
    let len = old_size.wrapping_sub(size as u32);
    node_set(c, this, nb, SPU_BLOCK_KIND, 2);
    node_set(c, this, nb, SPU_BLOCK_LENGTH, len);
    node_set(c, this, nb, SPU_BLOCK_NEXT, 0xffff_ffff);
    node_set(c, this, nb, SPU_BLOCK_FIELD, old_size);
    node_set(c, this, nb, SPU_BLOCK_SIZE, size as u32);
    let old2 = read_ps2_sound_manager(c, this, |m| m.main_mem_high_addr as u32);
    let new_size = old2.wrapping_sub(size as u32);
    with_ps2_sound_manager(c, this, |m| m.main_mem_high_addr = new_size as i32);
    let _ = call4(c, SNDSYS_SET_MEM_LIMITS, [u64::MAX, sx(new_size), 0, 0])?;
    let value = node_get(c, this, nb, SPU_BLOCK_PTR);
    Ok(sx(value))
}

// --- CrowdAudio_dtor. --------------------------------------------------------------------------

/// `CrowdAudio_dtor(CrowdAudio* self, int flags)` (0x2a6b50): rewrite the vtable words (and when
/// `flags == 0` build the two patched stack copies into a 0xc0 frame and point the objects at
/// them), unload the crowd audio, clear the global bank pointer, delete the three crowd
/// entries' sample lists back to front, run the MIDI banks destructor, run the optional bank and
/// sound-manager-ref destructors when `flags & 2`, and delete the object when `flags & 1`.
pub fn crowd_audio_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    // The `flags == 0` vtable copies live in this frame and their addresses stay in the
    // objects' vtable words: the whole old frame is lent, at its old size and offsets.
    scratch::lend(c, 0xc0, |c, base| -> R<()> {
        wr32(c, this.wrapping_add(CROWD_VTABLE_A), VT_CROWD_OWN);
        let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        let mgr_ref = vbase(c, monitor.wrapping_add(MON_MGR_REF));
        wr32(c, mgr_ref.wrapping_add(4), VT_CROWD_SOUND_MREF);
        let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        wr32(c, monitor.wrapping_add(MON_AB0), VT_CROWD_BANK);
        let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
        wr32(c, monitor.wrapping_add(MON_1D4), VT_CROWD_BANK_2);
        if flags == 0 {
            // Copy table A (0x20 bytes) to base and table B (0x38 bytes) to base+0x20, patching
            // the entry-1 this-delta of each with the object's offset.
            let q0 = c.ld(VT_CROWD_SOUND_MREF);
            let q2 = c.ld(VT_CROWD_SOUND_MREF.wrapping_add(0x10));
            let q3 = c.ld(VT_CROWD_SOUND_MREF.wrapping_add(0x18));
            let q1 = c.ld(VT_CROWD_SOUND_MREF.wrapping_add(0x8));
            c.sd(base, q0);
            c.sd(base.wrapping_add(0x18), q3);
            c.sd(base.wrapping_add(0x10), q2);
            c.sd(base.wrapping_add(0x8), q1);
            let self_ptr = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let delta_a = c.lhu(VT_CROWD_SOUND_MREF.wrapping_add(0x8)) as u32;
            let mgr_ref = vbase(c, self_ptr.wrapping_add(MON_MGR_REF));
            let b0 = c.ld(VT_CROWD_BANK_2);
            c.sw(mgr_ref.wrapping_add(4), base as u64);
            let b5 = c.ld(VT_CROWD_BANK_2.wrapping_add(0x28));
            let self_ptr2 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let b1 = c.ld(VT_CROWD_BANK_2.wrapping_add(0x8));
            let mgr_ref2 = vbase(c, self_ptr2.wrapping_add(MON_MGR_REF));
            let b2 = c.ld(VT_CROWD_BANK_2.wrapping_add(0x10));
            let adj = this.wrapping_sub(mgr_ref2.wrapping_sub(0x118));
            let b3 = c.ld(VT_CROWD_BANK_2.wrapping_add(0x18));
            let b4 = c.ld(VT_CROWD_BANK_2.wrapping_add(0x20));
            let b6 = c.ld(VT_CROWD_BANK_2.wrapping_add(0x30));
            let patched_a = delta_a.wrapping_add(adj);
            c.sd(base.wrapping_add(0x28), b1);
            c.sd(base.wrapping_add(0x48), b5);
            c.sh(base.wrapping_add(0x8), patched_a as u64);
            c.sd(base.wrapping_add(0x20), b0);
            c.sd(base.wrapping_add(0x30), b2);
            c.sd(base.wrapping_add(0x38), b3);
            c.sd(base.wrapping_add(0x40), b4);
            c.sd(base.wrapping_add(0x50), b6);
            c.sw(
                self_ptr2.wrapping_add(MON_1D4),
                base.wrapping_add(0x20) as u64,
            );
            let delta_b = c.lhu(VT_CROWD_BANK_2.wrapping_add(0x8)) as u32;
            let self_ptr3 = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let adj_b = this.wrapping_sub(self_ptr3.wrapping_sub(0x120));
            let patched_b = delta_b.wrapping_add(adj_b);
            c.sh(base.wrapping_add(0x28), patched_b as u64);
        }
        // Unload the crowd audio, clear the global bank pointer.
        call4(c, CROWD_AUDIO_UNLOAD, [sx(this), 0, 0, 0])?;
        let entries_start = this.wrapping_add(CROWD_ENTRY_START);
        wr32(c, gp(c).wrapping_add(GP_MIDI_BANK), 0);
        let do_free = flags & 1;
        let do_owners = flags & 2;
        if entries_start != 0 {
            let mut entry = this.wrapping_add(CROWD_ENTRIES_END);
            if entries_start != entry {
                entry = entry.wrapping_sub(CROWD_ENTRY_STRIDE);
                loop {
                    // The sample lists are `crowd_data[i]` members, cleared by the delete.
                    for list in [
                        entry.wrapping_add(CROWD_SAMPLE_LIST_A),
                        entry.wrapping_add(CROWD_SAMPLE_LIST_B),
                        entry,
                    ] {
                        c.lend_at(&[list], |c| {
                            call4(c, CROWD_AUDIO_DELETE_SAMPLE_LIST, [sx(list), 2, 0, 0])
                        })?;
                    }
                    if entries_start != entry {
                        entry = entry.wrapping_sub(CROWD_ENTRY_STRIDE);
                        continue;
                    }
                    break;
                }
            }
        }
        // The MIDI banks destructor, then the optional owners.
        call4(c, MIDI_BANKS_DTOR, [sx(this), 0, 0, 0])?;
        if do_owners != 0 {
            let arr = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            call4(c, SOUND_ARRAY_RELEASE, [sx(arr), 0, 0, 0])?;
            let self_ptr = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
            let ref_ptr = vbase(c, self_ptr.wrapping_add(MON_MGR_REF));
            call4(c, SOUND_MANAGER_REF_DTOR, [sx(ref_ptr), 0, 0, 0])?;
        }
        if do_free != 0 {
            call4(c, BUILTIN_DELETE, [sx(this), 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- SSXAudioSystem_RiderSay20BC. --------------------------------------------------------------

/// `void SSXAudioSystem_RiderSay20BC(SSXAudioSystem* self, int character)` (0x2a16b0): when the
/// speech volume is on, the speech instance is ready, the game-mode byte is set and the speech
/// event context takes the line `0x20bc`, post the speaker's line through the speech hook
/// `gp + 0x173c` with the character's speech mask.
pub fn ssx_audio_system_rider_say_20bc(c: &mut Cpu, this: u32, character: u64) -> R<()> {
    call4(c, IS_SPEECH_VOLUME_ON, [sx(this), 0, 0, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let speech = this.wrapping_add(AUDIO_SPEECH);
    call4(c, SPEECH_IS_INSTANCE_READY, [sx(speech), 0, 0, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let be = call4(c, BE_GET_BE, [0; 4])?;
    call4(c, BE_GET_INTERFACE, [be, 0, 0, 0])?;
    if c.lb(GAME_MODE_BYTE) == 0 {
        return Ok(());
    }
    c.f[12] = 0;
    let t3 = c.g[T3][0];
    call8(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        [sx(speech), 0, 0x20bc, 0, character, 0, 1, t3],
    )?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    call4(c, CHARACTER_TO_SPEECH_MASK, [character, 0, 0, 0])?;
    let mask = c.g[V0][0];
    let key = call4(c, SPCH_MAKE_KEY, [1, 0, 0x20bc, 0])?;
    let hook = rd32(c, gp(c).wrapping_add(GP_SPEECH_HOOK));
    call4(c, hook, [key, 1, mask, 0])?;
    Ok(())
}

// --- Empty update-loop leaves. ------------------------------------------------------------------

/// `void SSXAudioSystem_UpdateAmbienceLoop()` (0x0029_1430): empty leaf.
pub fn ssx_audio_system_update_ambience_loop_00291430(_c: &mut Cpu) {}

/// `void SSXAudioSystem_UpdateWipeoutLoop()` (0x0029_6e18): empty leaf.
pub fn ssx_audio_system_update_wipeout_loop_00296e18(_c: &mut Cpu) {}

/// `void SSXAudioSystem_UpdateWipeoutLoop2()` (0x0029_7430): empty leaf.
pub fn ssx_audio_system_update_wipeout_loop2_00297430(_c: &mut Cpu) {}

/// `int SSXAudioSystem_UpdateBoostLoop()` (0x0029_8d88): returns 1.
pub fn ssx_audio_system_update_boost_loop_00298d88(_c: &mut Cpu) -> u32 {
    1
}

// --- Register adapters. ------------------------------------------------------------------------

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

fn a_crowd_audio_instance_play_trick(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_play_trick)
}

fn e_crowd_audio_instance_play_trick(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_instance_play_trick(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_crowd_audio_instance_play_fall(c: &mut Cpu) {
    adapt(c, e_crowd_audio_instance_play_fall)
}

fn e_crowd_audio_instance_play_fall(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_instance_play_fall(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_midi_banks_play(c: &mut Cpu) {
    if c.pc != MIDI_BANKS_PLAY_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, MIDI_BANKS_PLAY_ENTRY, MIDI_BANKS_PLAY_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = midi_banks_play(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_ps2_sound_manager_alloc_spu_block(c: &mut Cpu) {
    if c.pc != ALLOC_SPU_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, ALLOC_SPU_ENTRY, ALLOC_SPU_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = ps2_sound_manager_alloc_spu_block(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_crowd_audio_dtor(c: &mut Cpu) {
    adapt(c, e_crowd_audio_dtor)
}

fn e_crowd_audio_dtor(c: &mut Cpu, a: &Args) -> Done {
    crowd_audio_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_ambience_loop_00291430(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_ambience_loop_00291430)
}

fn e_ssx_audio_system_update_ambience_loop_00291430(c: &mut Cpu, _: &Args) -> Done {
    ssx_audio_system_update_ambience_loop_00291430(c);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_wipeout_loop_00296e18(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_wipeout_loop_00296e18)
}

fn e_ssx_audio_system_update_wipeout_loop_00296e18(c: &mut Cpu, _: &Args) -> Done {
    ssx_audio_system_update_wipeout_loop_00296e18(c);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_wipeout_loop2_00297430(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_wipeout_loop2_00297430)
}

fn e_ssx_audio_system_update_wipeout_loop2_00297430(c: &mut Cpu, _: &Args) -> Done {
    ssx_audio_system_update_wipeout_loop2_00297430(c);
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_boost_loop_00298d88(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_boost_loop_00298d88)
}

fn e_ssx_audio_system_update_boost_loop_00298d88(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(ssx_audio_system_update_boost_loop_00298d88(c)))
}

fn a_ssx_audio_system_rider_say_20bc(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_rider_say_20bc)
}

fn e_ssx_audio_system_rider_say_20bc(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_rider_say_20bc(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// CrowdAudio_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_crowd_audio_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a6b50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_crowd_audio_dtor)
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
        let r = crowd_audio_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MIDIBanks_Play called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_midi_banks_play(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a86b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_midi_banks_play)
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
        if c.pc != MIDI_BANKS_PLAY_ENTRY {
            let pc = c.pc;
            c.jump_out(pc, MIDI_BANKS_PLAY_ENTRY, MIDI_BANKS_PLAY_END);
            return;
        }
        let ra = c.g[RA][0];
        let r = midi_banks_play(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_64a0,
        a_crowd_audio_instance_play_trick,
        "CrowdAudio_InstancePlayTrick",
    ),
    (
        0x002a_6648,
        a_crowd_audio_instance_play_fall,
        "CrowdAudio_InstancePlayFall",
    ),
    (0x002a_86b8, a_midi_banks_play, "MIDIBanks_Play"),
    (
        0x002a_8fd8,
        a_ps2_sound_manager_alloc_spu_block,
        "PS2SoundManager_AllocSpuBlock",
    ),
    (0x002a_6b50, a_crowd_audio_dtor, "CrowdAudio_dtor"),
    (
        0x0029_1430,
        a_ssx_audio_system_update_ambience_loop_00291430,
        "SSXAudioSystem_UpdateAmbienceLoop",
    ),
    (
        0x0029_6e18,
        a_ssx_audio_system_update_wipeout_loop_00296e18,
        "SSXAudioSystem_UpdateWipeoutLoop",
    ),
    (
        0x0029_7430,
        a_ssx_audio_system_update_wipeout_loop2_00297430,
        "SSXAudioSystem_UpdateWipeoutLoop2",
    ),
    (
        0x0029_8d88,
        a_ssx_audio_system_update_boost_loop_00298d88,
        "SSXAudioSystem_UpdateBoostLoop",
    ),
    (
        0x002a_16b0,
        a_ssx_audio_system_rider_say_20bc,
        "SSXAudioSystem_RiderSay20BC",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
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

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv`).
    const GATE: u32 = DATA + 0x2500;
    const MAGIC: u32 = 0x5e20_0041;

    // Fixture config, journals and object addresses: DATA + 0x10000 .. 0x30000.
    const CFG: u32 = DATA + 0x10000;
    const CFG_J_COUNT: u32 = CFG + 0x50;
    const CFG_PICK_V0: u32 = CFG + 0x0;
    const CFG_PLAY_V0: u32 = CFG + 0x8;
    const CFG_FREE_V0: u32 = CFG + 0x10;
    const CFG_INST_V0: u32 = CFG + 0x18;
    const CFG_POP_BLOCK: u32 = CFG + 0x20;
    const CFG_SNDMIDI_V0: u32 = CFG + 0x28;
    const CFG_VOL_ON: u32 = CFG + 0x30;
    const CFG_READY: u32 = CFG + 0x34;
    const CFG_SET_OK: u32 = CFG + 0x38;
    const CFG_MASK: u32 = CFG + 0x3c;
    const CFG_BE_V0: u32 = CFG + 0x40;
    const CFG_PLAY_UNWINDS: u32 = CFG + 0x48;

    const JOURNAL: u32 = DATA + 0x10200;
    const J_ADD_TIMER: u32 = JOURNAL;
    const J_SET_CTX: u32 = JOURNAL + 0x200;
    const J_LARGEST: u32 = JOURNAL + 0x240;

    const SYS: u32 = DATA + 0x11000;
    const MON: u32 = DATA + 0x12000;
    const ENTRIES: u32 = DATA + 0x13000;
    const PARAMS: u32 = DATA + 0x14000;
    const LEVELS: u32 = DATA + 0x15000;
    const SAMPLES: u32 = DATA + 0x16000;
    const RADII: u32 = DATA + 0x17000;
    const TIMERS: u32 = DATA + 0x18000;
    const BANKS: u32 = DATA + 0x19000;
    const SAMPLE_F: u32 = DATA + 0x1a000;
    const INSTANCE: u32 = DATA + 0x1a400;
    const GLOB23C: u32 = DATA + 0x1b000;
    const GLOB24C: u32 = DATA + 0x1b400;
    const SPU: u32 = DATA + 0x1c000;
    const POP_BLOCK: u32 = DATA + 0x1d000;
    const DTOR: u32 = DATA + 0x1e000;
    const DTOR_MON: u32 = DATA + 0x1e800;
    const DTOR_REF: u32 = DATA + 0x1ef00;
    const RIDER: u32 = DATA + 0x20000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_void(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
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
        fake_stop s08 OVERRIDE_002A6848 f_002a6848__generated |c| {
            nobody_owns_the_voice(c);
            answer_void(c)
        };
        fake_pick s08 OVERRIDE_002A4CA0 f_002a4ca0__generated |c| {
            nobody_owns_the_voice(c);
            let v = c.bus.read64(CFG_PICK_V0);
            answer(c, v)
        };
        fake_push s08 OVERRIDE_002A8450 f_002a8450__generated |c| answer_void(c);
        fake_play s08 OVERRIDE_002A86B8 f_002a86b8__generated |c| {
            nobody_owns_the_voice(c);
            let v = c.bus.read64(CFG_PLAY_V0);
            answer(c, v);
            if c.bus.read32(CFG_PLAY_UNWINDS) != 0 {
                c.pc = 0xdead_ff00;
            }
        };
        fake_add_instance s08 OVERRIDE_002ACFE0 f_002acfe0__generated |c| {
            let v = c.bus.read64(CFG_INST_V0);
            answer(c, v)
        };
        fake_set_sample s08 OVERRIDE_002ABD38 f_002abd38__generated |c| answer_void(c);
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            let n = c.bus.read32(CFG_J_COUNT);
            c.bus.write32(CFG_J_COUNT, n.wrapping_add(1));
            if n < 8 {
                let at = J_ADD_TIMER + 0x40 * n;
                for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                    let v = c.g[r][0];
                    put64(c, at + 8 * i as u32, v);
                }
            }
            answer_void(c)
        };
        fake_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| answer_void(c);
        fake_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| answer_void(c);
        fake_sndmidi s13 OVERRIDE_003B9A00 f_003b9a00__generated |c| {
            let v = c.bus.read64(CFG_SNDMIDI_V0);
            answer(c, v)
        };
        fake_unload s08 OVERRIDE_002A6F38 f_002a6f38__generated |c| answer_void(c);
        fake_delete_samples s08 OVERRIDE_002A4BE0 f_002a4be0__generated |c| answer_void(c);
        fake_midi_dtor s08 OVERRIDE_002A82D8 f_002a82d8__generated |c| answer_void(c);
        fake_release s07 OVERRIDE_0028BB10 f_0028bb10__generated |c| answer_void(c);
        fake_smref_dtor s08 OVERRIDE_002ADEE8 f_002adee8__generated |c| answer_void(c);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer_void(c);
        fake_pop_block s08 OVERRIDE_002A92B8 f_002a92b8__generated |c| {
            let p = c.bus.read32(CFG_POP_BLOCK);
            answer(c, sx(p))
        };
        fake_largest s13 OVERRIDE_003B5B68 f_003b5b68__generated |c| {
            let p = c.g[A0][0] as u32;
            let seen = c.bus.read32(p);
            put32(c, J_LARGEST, seen);
            c.bus.write32(p, 0xdead_beef);
            let v = c.bus.read64(CFG_FREE_V0);
            answer(c, v)
        };
        fake_set_limits s13 OVERRIDE_003B5B20 f_003b5b20__generated |c| answer_void(c);
        fake_vol_on s08 OVERRIDE_0029F0A0 f_0029f0a0__generated |c| {
            let v = c.bus.read32(CFG_VOL_ON);
            answer(c, sx(v))
        };
        fake_ready s08 OVERRIDE_002B0E28 f_002b0e28__generated |c| {
            let v = c.bus.read32(CFG_READY);
            answer(c, sx(v))
        };
        fake_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read64(CFG_BE_V0);
            answer(c, v)
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer_void(c);
        fake_set_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            let t0 = c.g[T0][0];
            let t1 = c.g[T1][0];
            let t2 = c.g[T2][0];
            put64(c, J_SET_CTX, t0);
            put64(c, J_SET_CTX + 8, t1);
            put64(c, J_SET_CTX + 16, t2);
            let v = c.bus.read32(CFG_SET_OK);
            answer(c, sx(v))
        };
        fake_char_mask s08 OVERRIDE_0029F2B0 f_0029f2b0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let v = if a1 != 0 || a0 >= 10 {
                0
            } else {
                c.bus.read32(CFG_MASK)
            };
            answer(c, sx(v))
        };
        fake_make_key s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            let a2 = c.g[A2][0] as u32;
            let w = ((a0 & 0xff) << 24) | ((a1 & 0xff) << 16) | (a2 & 0xffff);
            answer(c, sx(w))
        };
    }

    fn instance_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        base(c, seed, entry);
        let bank = SYS;
        let mon = MON;
        put32(c, GAME_GP + GP_MIDI_BANK, bank);
        put32(c, bank, mon);
        for v in 0..2u32 {
            let rec = bank + BANK_RECORDS + v * BANK_RECORD_STRIDE;
            let f0 = [0x3f00_0000u32, 0x4040_0000, 0xbf80_0000][(seed / 3 % 3) as usize];
            let f1 = [0x3f80_0000u32, 0xc000_0000, 0x0000_0000][(seed / 5 % 3) as usize];
            put32(c, rec + BANK_RECORD_FALL, f0);
            put32(c, rec + BANK_RECORD_RISE, f1);
        }
        put32(
            c,
            INSTANCE + INST_HANDLE,
            if seed % 6 == 0 { 0 } else { 1 + (seed % 3) },
        );
        put32(c, INSTANCE + INST_HANDLE_D8, 0x1000 + seed);
        put32(c, INSTANCE + INST_FIELD_178, 0x5500_0000 + seed);
        put32(
            c,
            INSTANCE + INST_FIELD_17C,
            0x7700_0000u32.wrapping_add(seed.wrapping_mul(7)),
        );
        put32(c, INSTANCE, 0x9900_0000u32.wrapping_add(seed));
        put32(c, INSTANCE + INST_ACTIVE, seed.rotate_left(9));
        put32(c, CFG_PLAY_UNWINDS, u32::from(seed % 5 == 4));
        put32(c, INSTANCE + INST_BEND_CURVE, 0x1111_1111);
        put32(c, INSTANCE + INST_BEND_TIME, 0x2222_2222);
        put32(c, INSTANCE + INST_OUT_174, 0x3333_3333);
        put32(c, INSTANCE + INST_OUT_18C, 0x4444_4444);
        let top = (seed / 7) % 3;
        put32(c, mon + MON_TOP, top);
        put32(c, mon + MON_PARAMS, PARAMS);
        put32(c, mon + QUEUE + QUEUE_VOLUMES, LEVELS);
        put32(c, mon + MON_SAMPLES, SAMPLES);
        put32(c, mon + MON_GLOBALS_23C, GLOB23C);
        put32(c, mon + MON_GLOBALS_24C, GLOB24C);
        let level_words = [10i32, 126, 127, 200, -1, -400, 0, 0x7f];
        for i in 0..3u32 {
            put32(
                c,
                LEVELS + 4 * i,
                level_words[(seed as usize + i as usize) % level_words.len()] as u32,
            );
        }
        put32(
            c,
            LEVELS + 4 * top,
            level_words[(seed / 11 % 8) as usize] as u32,
        );
        for i in 0..24u32 {
            put32(
                c,
                PARAMS + 4 * i,
                0xabc0_0000u32 ^ seed.wrapping_mul(3).wrapping_add(i),
            );
        }
        for i in 0..8u32 {
            put32(c, SAMPLES + 4 * i, 0x1111_0000 + i);
            put32(c, GLOB23C + 4 * i, 0x2222_0000 + i);
            put32(c, GLOB24C + 4 * i, 0x3333_0000 + i);
        }
        let pick = match seed % 8 {
            0 | 1 => 0u64,
            2 => sx(PARAMS),
            3 => 0x0000_0001_0080_1000u64,
            4 => sx(SAMPLES),
            5 => 0xffff_ffff_8000_0000u64,
            6 => sx(PARAMS + 0x100),
            _ => sx(PARAMS + 0x200),
        };
        put64(c, CFG_PICK_V0, pick);
        put64(c, CFG_PLAY_V0, ((seed as u64) << 32) | 0x0102_0304u64);
        let voice = (seed % 4) as u32;
        let hi = if seed % 2 == 0 {
            0u64
        } else {
            (seed as u64) << 32
        };
        adopt_vbases(c, seed, &[SYS]);
        c.g[A0][0] = sx(INSTANCE);
        c.g[A1][0] = hi | voice as u64;
        c.g[A2][0] = sx(0xdead_0000 ^ seed);
        c.g[A3][0] = sx(0xbeef_0000 ^ seed);
    }

    /// The voice of these fixtures is not live, like voice -1 in the game, and nothing may own
    /// its bytes then: during the calls, after them and after an unwind.
    fn nobody_owns_the_voice(c: &mut Cpu) {
        let live = c.live_object::<crate::sound_state::CrowdInstance>(INSTANCE);
        assert!(live.is_none(), "voice -1 is owned");
    }

    fn typed_trick(c: &mut Cpu) {
        a_crowd_audio_instance_play_trick(c);
        nobody_owns_the_voice(c);
    }

    fn typed_fall(c: &mut Cpu) {
        a_crowd_audio_instance_play_fall(c);
        nobody_owns_the_voice(c);
    }

    fn midi_fixture(c: &mut Cpu, seed: u32) {
        base(c, seed, MIDI_BANKS_PLAY_ENTRY);
        let sys = SYS;
        let mon = MON;
        put32(c, sys, mon);
        put32(c, sys + BANK_ENTRIES, ENTRIES);
        put32(c, GAME_GP + GP_MIDI_BANK, sys);
        let top = (seed / 3) % 3;
        put32(c, mon + MON_TOP, top);
        put32(c, mon + MON_PARAMS, PARAMS);
        put32(c, mon + QUEUE + QUEUE_VOLUMES, LEVELS);
        put32(c, mon + MON_SAMPLES, SAMPLES);
        put32(c, mon + QUEUE + QUEUE_RADII, RADII);
        put32(c, mon + MON_TIMERS, TIMERS);
        put32(c, mon + MON_BANKS, BANKS);
        let handle = if seed % 3 == 0 { 0x40 + top } else { 0 };
        put32(c, mon + MON_HANDLES + 4 * top, handle);
        let level_words = [10i32, 100, 127, 200, -5, 0, 50, 30];
        let level_int = level_words[(seed / 7 % 8) as usize];
        for i in 0..3u32 {
            put32(c, LEVELS + 4 * i, (level_int + i as i32 * 3) as u32);
        }
        put32(c, LEVELS + 4 * top, level_int as u32);
        let gains = [0.0f32, 0.5, 1.0, 2.0, 127.0, -1.0, 0.01, 500.0];
        for i in 0..3u32 {
            put32(
                c,
                SAMPLES + 4 * i,
                if i == top {
                    0
                } else {
                    SAMPLE_F + 4 * i + seed * 4
                },
            );
        }
        let sample_nonzero = seed % 4 != 0;
        put32(
            c,
            SAMPLES + 4 * top,
            if sample_nonzero {
                SAMPLE_F + 0x40 + 4 * top
            } else {
                0
            },
        );
        let gain_bits = gains[(seed / 11 % 8) as usize].to_bits();
        for i in 0..2u32 {
            put32(c, SAMPLE_F + 0x40 + 4 * i, gain_bits);
        }
        put32(c, SAMPLE_F, gain_bits);
        let radius_bits = if seed % 5 == 0 { 0x3f80_0000u32 } else { 0 };
        for i in 0..3u32 {
            put32(c, RADII + 4 * i, radius_bits);
        }
        put32(
            c,
            RADII + 4 * top,
            if seed % 5 == 0 { 0x3f80_0000 } else { 0 },
        );
        for i in 0..3u32 {
            let entry = ENTRIES + 8 * i;
            put32(c, entry, (seed / 17 + i) % 4);
            put32(
                c,
                entry + 4,
                0x8800_0000u32.wrapping_add(seed).wrapping_add(i),
            );
        }
        let bank_id = ((seed / 17) % 4) as u32;
        for i in 0..4u32 {
            let bank = BANKS + 0x60 * i;
            let flag = if seed % 11 == 0 {
                0
            } else if seed % 13 == 0 {
                2
            } else {
                1
            };
            put32(c, bank, flag);
            let sound = [0u32, 1, 2, 3, 0xffff_ffff, 0x8000_0000][(seed / 19 % 6) as usize];
            put32(c, bank + 4, sound.wrapping_add(i));
        }
        // Make sure the selected bank index has a deterministic entry; vary its flag/sound.
        let bank = BANKS + 0x60 * ((seed / 17 % 4) as u32);
        let flag = if seed % 11 == 0 {
            0
        } else if seed % 13 == 0 {
            2
        } else {
            1
        };
        put32(c, bank, flag);
        let sound = [0u32, 1, 2, 3, 0xffff_ffff, 0x8000_0000][(seed / 19 % 6) as usize];
        put32(c, bank + 4, sound);
        let _ = bank_id;
        for i in 0..0x200u32 {
            put32(
                c,
                PARAMS + 4 * i,
                0x1357_0000u32 ^ seed.wrapping_mul(5).wrapping_add(i),
            );
        }
        let timer_slot = TIMERS + 16 * top;
        let timer_count = match seed % 8 {
            0 | 1 => 0u32,
            2 => 0xffff_ffff,
            3 => 1,
            4 => 2,
            5 => 3,
            6 => 4,
            _ => 1,
        };
        put32(c, timer_slot, (seed % 500) + 10);
        put32(c, timer_slot + 4, timer_count);
        put32(
            c,
            timer_slot + 8,
            [0u32, 30, 90, 150][(seed / 5 % 4) as usize],
        );
        put32(
            c,
            timer_slot + 0xc,
            [0u32, 20, 50, 100, 200][(seed / 23 % 5) as usize],
        );
        // Journal and config.
        put32(c, CFG_J_COUNT, 0);
        let inst = if seed % 4 == 0 {
            0u64
        } else if seed % 9 == 0 {
            0x0000_0002_0081_a400u64
        } else {
            sx(INSTANCE)
        };
        put64(c, CFG_INST_V0, inst);
        let play_result = match seed % 7 {
            0 => u64::MAX,
            1 => 0u64,
            2 => 0x0000_0007_0081_a000u64,
            3 => sx(SAMPLE_F),
            4 => 0xffff_ffff_8000_0000u64,
            5 => 0x1234_5678_9abc_def0u64,
            _ => sx(PARAMS),
        };
        put64(c, CFG_SNDMIDI_V0, play_result);
        put32(c, MIDI_ECHO_PERIOD, 0xffff_0000);
        put32(c, MIDI_ECHO_PERIOD + 4, 0x002a_8b28);
        adopt_vbases(c, seed, &[sys]);
        c.g[A0][0] = sx(sys);
        c.g[A1][0] = sx(0x1234_0000 ^ seed);
    }

    fn dtor_fixture(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x002a_6b50);
        let obj = DTOR;
        let mon = DTOR_MON;
        let mref = DTOR_REF;
        put32(c, GAME_GP + GP_MIDI_BANK, 0x1357_9bdf);
        put32(c, obj, mon);
        put32(c, mon + MON_MGR_REF, mref);
        put32(c, mon + MON_AB0, 0x1111_0000 ^ seed);
        put32(c, mon + MON_1D4, 0x2222_0000 ^ seed);
        put32(c, obj + CROWD_VTABLE_A, 0x3333_0000 ^ seed);
        put32(c, mref + 4, 0x4444_0000 ^ seed);
        for i in 0..(0xc0 / 4) {
            let off = CROWD_ENTRY_START + 4 * i;
            if off < CROWD_ENTRIES_END {
                put32(c, obj + off, seed.wrapping_mul(0x9e37).wrapping_add(off));
            }
        }
        for i in 0..4u32 {
            put64(
                c,
                VT_CROWD_SOUND_MREF + 8 * i,
                0x1000_0000_0000_0000u64
                    .wrapping_add((i as u64) << 32)
                    .wrapping_add(seed as u64),
            );
        }
        for i in 0..7u32 {
            put64(
                c,
                VT_CROWD_BANK_2 + 8 * i,
                0x2000_0000_0000_0000u64
                    .wrapping_add((i as u64) << 32)
                    .wrapping_add(seed as u64),
            );
        }
        let flags: u64 = match seed % 10 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 6,
            7 => 7,
            8 => 0x0000_0001_0000_0000,
            _ => 0xffff_ffff_ffff_ffff,
        };
        adopt_vbases(c, seed, &[obj, mon + MON_MGR_REF]);
        c.g[A0][0] = sx(obj);
        c.g[A1][0] = flags;
    }

    fn alloc_fixture(c: &mut Cpu, seed: u32) {
        base(c, seed, ALLOC_SPU_ENTRY);
        let sm = SPU;
        let pop = POP_BLOCK + (seed % 4) * 0x40;
        for i in 0..4u32 {
            let block = sm + SPU_BLOCK_START + SPU_BLOCK_STRIDE * i;
            put32(c, block, 0x1000 + 0x100 * i + seed);
            put32(c, block + 4, 0x2000 + 0x100 * i + seed);
            put32(c, block + 8, 0x3000 + 0x100 * i + seed);
            put32(c, block + 0xc, 10 + i);
            put32(c, block + 0x10, 0x40 + i);
            put32(c, block + 0x14, 0xffff_ffff);
        }
        put32(c, sm + MON_SPU_SIZE, 500 + (seed % 7) * 10);
        put32(c, sm + 0x310, 0x5555_0000 ^ seed);
        for i in 0..6u32 {
            put32(
                c,
                pop + 4 * i,
                0x7777_0000u32.wrapping_add(seed).wrapping_add(i),
            );
        }
        put32(c, CFG_POP_BLOCK, pop);
        let mut size: u64 = 10;
        let mut free: u64 = 100;
        let mut locked: u32 = 0;
        let mut head: u32 = 0;
        match seed % 16 {
            0 => {
                head = 0xffff_ffff;
                size = u64::MAX;
                free = 0xffff_ffff_ffff_fffe;
            }
            1 => {
                head = 0xffff_ffff;
                free = 5;
            }
            2 => {
                head = 0xffff_ffff;
                locked = 1;
            }
            3 => {
                head = 0xffff_ffff;
            }
            4 => {
                put32(c, sm + 0xc + 0xc, 10);
            }
            5 => {
                put32(c, sm + 0xc + 0xc, 5);
                put32(c, sm + 0xc + 0x14, 1);
                put32(c, sm + 0xc + 0x18 + 0xc, 10);
                put32(c, sm + 0xc + 0x18 + 0x14, 0xffff_ffff);
            }
            6 => {
                put32(c, sm + 0xc + 0xc, 20);
            }
            7 => {
                put32(c, sm + 0xc + 0xc, 5);
                put32(c, sm + 0xc + 0x14, 1);
                put32(c, sm + 0xc + 0x18 + 0xc, 20);
            }
            8 => {
                put32(c, sm + 0xc + 0xc, 5);
            }
            9 => {
                put32(c, sm + 0xc + 0xc, 5);
                free = 7;
            }
            10 => {
                put32(c, sm + 0xc + 0xc, 5);
                locked = 1;
            }
            11 => {
                size = 30;
                put32(c, sm + 0xc + 0xc, 20);
                put32(c, sm + 0xc + 0x14, 0xffff_ffff);
            }
            12 => {
                size = 20;
                put32(c, sm + 0xc + 0xc, 10);
            }
            13 => {
                put32(c, sm + 0xc + 0xc, 10);
            }
            14 => {
                size = 0;
                put32(c, sm + 0xc + 0xc, 20);
            }
            _ => {
                size = u64::MAX;
                put32(c, sm + 0xc + 0xc, 0xffff_ffff);
            }
        }
        put32(c, sm + MON_SPU_HEAD, head);
        put32(c, sm + MON_SPU_LOCKED, locked);
        put64(c, CFG_FREE_V0, free);
        c.g[A0][0] = sx(sm);
        c.g[A1][0] = size;
    }

    fn rider_fixture(c: &mut Cpu, seed: u32) {
        base(c, seed, 0x002a_16b0);
        put32(c, GAME_GP + GP_SPEECH_HOOK, fakes::FAKE);
        c.bus
            .write8(GAME_MODE_BYTE, if seed % 3 == 0 { 0 } else { 1 });
        put32(c, CFG_VOL_ON, if seed % 5 == 0 { 0 } else { 1 });
        put32(c, CFG_READY, if seed % 7 == 0 { 0 } else { 1 });
        put32(c, CFG_SET_OK, if seed % 11 == 0 { 0 } else { 1 });
        put32(
            c,
            CFG_MASK,
            [0u32, 1, 2, 4, 0x80, 0x200][(seed % 6) as usize],
        );
        let be = match seed % 4 {
            0 => sx(SAMPLE_F),
            1 => sx(PARAMS + 0x80),
            2 => 0x0000_0005_0081_7000u64,
            _ => 0xffff_ffff_8000_0000u64,
        };
        put64(c, CFG_BE_V0, be);
        let id: u64 = match seed % 12 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 5,
            4 => 9,
            5 => 10,
            6 => 11,
            7 => 0xffff_ffff_ffff_ffff,
            8 => 0x0000_0001_0000_0001,
            9 => 0x8000_0000_0000_0002,
            10 => 7,
            _ => 0x1234_5678_0000_0003,
        };
        c.g[A0][0] = sx(RIDER);
        c.g[A1][0] = id;
    }

    #[test]
    fn crowd_audio_instance_play_trick_boundary() {
        fakes::boundary(typed_trick, 96, &|c, seed| {
            instance_fixture(c, seed, 0x002a_64a0)
        });
    }

    #[test]
    fn crowd_audio_instance_play_fall_boundary() {
        fakes::boundary(typed_fall, 96, &|c, seed| {
            instance_fixture(c, seed, 0x002a_6648)
        });
    }

    #[test]
    fn midi_banks_play_boundary() {
        fakes::boundary(a_midi_banks_play, 160, &|c, seed| midi_fixture(c, seed));
    }

    #[test]
    fn ps2_sound_manager_alloc_spu_block_boundary() {
        fakes::boundary(a_ps2_sound_manager_alloc_spu_block, 64, &|c, seed| {
            alloc_fixture(c, seed)
        });
    }

    #[test]
    fn crowd_audio_dtor_boundary() {
        fakes::boundary(a_crowd_audio_dtor, 40, &|c, seed| dtor_fixture(c, seed));
    }

    #[test]
    fn ssx_audio_system_rider_say_20bc_boundary() {
        fakes::boundary(a_ssx_audio_system_rider_say_20bc, 80, &|c, seed| {
            rider_fixture(c, seed)
        });
    }

    fn run_leaf(typed: fn(&mut Cpu), entry: u32) {
        fakes::boundary_mapped(
            typed,
            16,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_update_ambience_loop_boundary() {
        run_leaf(
            a_ssx_audio_system_update_ambience_loop_00291430,
            0x0029_1430,
        );
    }

    #[test]
    fn ssx_audio_system_update_wipeout_loop_boundary() {
        run_leaf(a_ssx_audio_system_update_wipeout_loop_00296e18, 0x0029_6e18);
    }

    #[test]
    fn ssx_audio_system_update_wipeout_loop2_boundary() {
        run_leaf(
            a_ssx_audio_system_update_wipeout_loop2_00297430,
            0x0029_7430,
        );
    }

    #[test]
    fn ssx_audio_system_update_boost_loop_boundary() {
        run_leaf(a_ssx_audio_system_update_boost_loop_00298d88, 0x0029_8d88);
    }
}
