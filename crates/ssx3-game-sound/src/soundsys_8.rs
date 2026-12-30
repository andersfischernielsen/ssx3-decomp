//! `soundsys_8` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-8`): the MIDI
//! play-parameter ring push, the PS2 sound manager's constructor/destructor/create/shutdown,
//! SPU-memory base and free-block list helpers, the tracked-sound ring update, the object-loop
//! emitter update and the race loop-sfx update.
//!
//! The PS2 sound manager, the MIDI bank/track descriptors, the audio system, its SIM
//! tracked-sound ring (`+0x597c`: count, buffer, write, read) and the 30 object-loop slots stay
//! in guest RAM at their addresses and layout because other areas are still register-level;
//! fields are accessed through named offsets. Calls to every other function stay `gcall`s by
//! address, so the call logs match the old bodies' (including the same-file `PS2SoundManager_ctor`
//! call from `PS2SoundManager_Create`, which stays a call by address until old bodies are
//! deleted).
//!
//! `MIDIBanks_PushPlayParams` copies its three unaligned doubly-words with the old `ldl`/`ldr`
//! and `sdl`/`sdr` pairs (`Addr::read_u64_unaligned`/`write_u64_unaligned`), and passes the old
//! `t0`/`t1` argument lanes (`t0` = the record base, `t1` = 0x18) to `memset`. The two
//! tracked-sound ring helpers keep the old signed 32-bit `div` quotient/remainder semantics
//! (including a zero divisor) and re-read every ring field at the same point.
//!
//! Floats: no FPU arithmetic is done here; the race loop-sfx paths copy the `.lit4` fade words
//! `gp-0x4594`/`gp-0x4590`/`gp-0x458c` bit for bit into `f12`, and the object-loop stop path
//! clears `f12` to zero bits (`mtc1 $0, $f12`). Operation order and constants are bit-exact.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (including the
//! dead `sp+0` copy of the object-loop position in the old frame), event delivery at the loop
//! back edges (`UpdateTrackedSounds` and `UpdateObjectLoops` no longer check), the stale
//! argument registers the old bodies leave behind for callees that do not read them, and the
//! `v0` leftovers of void functions. Kernel services: none (the sound-lock/SPU calls are guest
//! calls).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, BANK_MONITOR, MIDI_SYS, Ps2SoundManager, SsxAudio, audio_vbase, read_audio,
    read_audio_base, read_ps2_sound_manager, with_audio, with_audio_base, with_ps2_sound_manager,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest data and offsets. -------------------------------------------------------------------

/// `PS2SoundManager`: vtable (`+0`), owned buffer (`+4`), the two unused words cleared by the
/// constructor (`+8`, `+0x318`), the current SPU base/block (`+0x30c`, `+0x310`), the SPU-block
/// entry array at `+0xc` (0x18 bytes each) and the "base set" flag (`+0x31c`).
const SM_VTABLE: u32 = 0x0048_35f8;
#[cfg(test)]
const SM_BUFFER: u32 = 0x4;
const SM_ENTRY_BASE: u32 = 0x0c;
const SM_ENTRY_SIZE: u32 = 0x18;
#[cfg(test)]
const SM_SPU_BASE: u32 = 0x30c;
#[cfg(test)]
const SM_FREE_HEAD: u32 = 0x310;
#[cfg(test)]
const SM_BASE_SET: u32 = 0x31c;
const SPU_BLOCK_SIZE: u32 = 0x18;

/// `MIDIBanks_PushPlayParams`: `banks->track` (`+0`, `cBankSys::_vb$12cBankManager`, a typed
/// `VbPtr` read with `vbase`) and the per-record `(PlayParams*, channel)`
/// pair array (`+0x10`). The track's descriptor at `+0x1d8`: `+0x20` is the record base pointer,
/// `+0x34`/`+0x38`/`+0x3c` are the parallel arrays, `+0x40` is the cleared 8-byte slot;
/// `+0x60..+0x84` are the parameter arrays. `+0x1f4` is the write cursor and `+0x1dc..+0x1f4`
/// the 24 copied parameter bytes; `+0x1fc` is the per-record queue word array.
const MIDI_TRACK: u32 = 0x0;
#[cfg(test)]
const MIDI_TRACK_SLOTS: u32 = 0x10;
const MIDI_DESC: u32 = 0x1d8;
const MIDI_PARAMS: u32 = 0x1dc;
#[cfg(test)]
const MIDI_CURSOR: u32 = 0x1f4;
#[cfg(test)]
const MIDI_RECORD_BASE: u32 = 0x20;
const MIDI_QUEUE: u32 = 0x1fc;
#[cfg(test)]
const MIDI_DESC_34: u32 = 0x34;
#[cfg(test)]
const MIDI_DESC_38: u32 = 0x38;
#[cfg(test)]
const MIDI_DESC_3C: u32 = 0x3c;
const MIDI_DESC_40: u32 = 0x40;
#[cfg(test)]
const MIDI_DESC_60: u32 = 0x60;
#[cfg(test)]
const MIDI_DESC_64: u32 = 0x64;
#[cfg(test)]
const MIDI_DESC_68: u32 = 0x68;
#[cfg(test)]
const MIDI_DESC_6C: u32 = 0x6c;
#[cfg(test)]
const MIDI_DESC_70: u32 = 0x70;
#[cfg(test)]
const MIDI_DESC_74: u32 = 0x74;
#[cfg(test)]
const MIDI_DESC_78: u32 = 0x78;
#[cfg(test)]
const MIDI_DESC_7C: u32 = 0x7c;
#[cfg(test)]
const MIDI_DESC_80: u32 = 0x80;
#[cfg(test)]
const MIDI_DESC_84: u32 = 0x84;
const MIDI_CLEAR_SIZE: u32 = 8;
const MIDI_RECORD_SIZE: u32 = 0x18;

/// The audio system: the SIM tracked-sound ring (`+0x597c`), the stream system's virtual-base
/// word (`+0x118`, `cMusicSys::_vb$10cStreamSys`, read with `audio_vbase`; the stream system's
/// own first word, the bank manager, with `vbase`), the loop id last seen (`+0x5fc0`) and the 30 object-loop slots (`+0x5a00`, 0x30
/// bytes each). The engine's audio object (`*engine`) has its tick at `+0x260`, its bank monitor
/// at `+0x1d8`, its event table at `+0xacc` and the race-man state pointer at `+0x28`.
#[cfg(test)]
const AUDIO_ENGINE: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const AUDIO_LOOP_SEEN: u32 = 0x5fc0;
#[cfg(test)]
const RING_COUNT: u32 = 0x597c;
#[cfg(test)]
const RING_BUF: u32 = 0x5980;
#[cfg(test)]
const RING_WRITE: u32 = 0x5984;
#[cfg(test)]
const RING_READ: u32 = 0x5988;
#[cfg(test)]
const AUDIO_TICK: u32 = 0x260;
const AUDIO_BANK_MONITOR: u32 = 0x1d8;
#[cfg(test)]
const ENGINE_EVENTS: u32 = 0xacc;
#[cfg(test)]
const RACE_MAN_STATE: u32 = 0x28;
const RACE_PHASE_LOOPING: i64 = 22;
const EVENT_A: u32 = 0x300;
const EVENT_B: u32 = 0x360;

/// The object-loop slots: active (`+0`), sound object (`+4`), scene bone (`+8`), emitter
/// position (`+0x10`, a quadword), loop handle (`+0x24`). The object's scene node is at `+0xc`,
/// its own position at `+0x40`; the node's vtable is at `+0xc` with the world-matrix (`+0xc0`),
/// has-bones (`+0xd0`) and bone-matrix (`+0xe8`) slots, and matrices hold the translation at
/// `+0x30`.
#[cfg(test)]
const LOOP_SLOTS: u32 = 0x5a00;
#[cfg(test)]
const LOOP_SLOT_SIZE: u32 = 0x30;
#[cfg(test)]
const LOOP_ACTIVE: u32 = 0x0;
#[cfg(test)]
const LOOP_OBJECT: u32 = 0x4;
#[cfg(test)]
const LOOP_BONE: u32 = 0x8;
#[cfg(test)]
const LOOP_POSITION: u32 = 0x10;
#[cfg(test)]
const LOOP_HANDLE: u32 = 0x24;
const OBJ_NODE: u32 = 0xc;
const OBJ_POSITION: u32 = 0x40;
const NODE_VTABLE: u32 = 0xc;
const VT_MATRIX: u32 = 0xc0;
const VT_HAS_BONES: u32 = 0xd0;
const VT_BONE_MATRIX: u32 = 0xe8;
const MATRIX_TRANSLATION: u32 = 0x30;

/// The `.lit4` fade words read relative to `gp`.
const GP_LOOP_FADE: u32 = 0x4594;
const GP_BANK_A_FADE: u32 = 0x4590;
const GP_BANK_B_FADE: u32 = 0x458c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The play-option levels (`cSndPlayOpts`) of the audio system whose bank monitor is at `desc`.
fn opts<R>(c: &mut Cpu, desc: u32, f: impl FnOnce(&SsxAudio) -> R) -> R {
    read_audio_base(c, desc, BANK_MONITOR, f)
}

/// The level the play-option `desc` is filling (`mInst`).
fn opts_cursor(c: &mut Cpu, desc: u32) -> u32 {
    opts(c, desc, |a| a.opts_inst as u32)
}

/// A `gp`-relative address (`gp - off`).
#[inline]
fn gp_sub(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// `div rs, rt` quotient (signed 32-bit; a zero divisor yields 1 for negative dividends and -1
/// otherwise, as the EE's `div` leaves it).
fn div_lo(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// `div rs, rt` remainder (signed 32-bit; a zero divisor leaves the dividend).
fn div_rem(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

// --- MIDIBanks_PushPlayParams. -----------------------------------------------------------------

/// `void MIDIBanks_PushPlayParams(Bank *banks, const PlayParams *p, int channel)` (0x2a8450):
/// append one play-parameter record to the bank track's ring buffers.
pub fn midi_banks_push_play_params(c: &mut Cpu, banks: u32, p: u32, channel: u32) -> R<()> {
    let track = vbase(c, banks.wrapping_add(MIDI_TRACK));
    let desc = track.wrapping_add(MIDI_DESC);

    let cursor = with_audio_base(c, desc, BANK_MONITOR, |a| {
        a.opts_inst = a.opts_inst.wrapping_add(1);
        a.opts_inst as u32
    });

    let rec_base = opts(c, desc, |a| a.opts_current);
    let dest = cursor.wrapping_mul(MIDI_RECORD_SIZE).wrapping_add(rec_base);
    let w0 = Addr(track.wrapping_add(MIDI_PARAMS)).read_u64_unaligned(c);
    let w1 = Addr(track.wrapping_add(MIDI_PARAMS + 8)).read_u64_unaligned(c);
    let w2 = Addr(track.wrapping_add(MIDI_PARAMS + 16)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, w0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(dest.wrapping_add(16)).write_u64_unaligned(c, w2);

    // The level's saved position (`mPosition[4]`; a cursor past the four words is raw).
    let cur = opts_cursor(c, desc);
    if (cur as usize) < 4 {
        with_audio_base(c, desc, BANK_MONITOR, |a| a.opts_position[cur as usize] = 0);
    } else {
        wr32(
            c,
            track
                .wrapping_add(MIDI_QUEUE)
                .wrapping_add(cur.wrapping_shl(2)),
            0,
        );
    }

    let cur = opts_cursor(c, desc);
    let arr34 = opts(c, desc, |a| a.opts_pos_static);
    wr32(c, cur.wrapping_shl(2).wrapping_add(arr34), 0);

    let cur = opts_cursor(c, desc);
    let rec_base = opts(c, desc, |a| a.opts_current);
    let arr38 = opts(c, desc, |a| a.opts_base_vol);
    let _t0 = opts(c, desc, |a| a.opts_current);
    let a3 = cur.wrapping_shl(2).wrapping_add(arr38);
    let byte = c.lb(cur.wrapping_mul(MIDI_RECORD_SIZE).wrapping_add(rec_base));
    c.sw(a3, byte);

    let cur = opts_cursor(c, desc);
    let arr3c = opts(c, desc, |a| a.opts_vol_control);
    wr32(c, cur.wrapping_shl(2).wrapping_add(arr3c), 0);

    let cur = opts_cursor(c, desc);
    let memset_at = cur
        .wrapping_shl(3)
        .wrapping_add(desc)
        .wrapping_add(MIDI_DESC_40);
    // The cleared slot is the level's callback (`mCallback[4]`).
    c.lend_at(&[memset_at], |c| {
        ssx3_game_libc::mem::call_memset(c, memset_at, 0, MIDI_CLEAR_SIZE)
    })?;

    let v1 = opts_cursor(c, desc);
    let v0 = opts(c, desc, |a| a.opts_ptr);
    wr32(c, v1.wrapping_shl(2).wrapping_add(v0), 0);

    let v0 = opts_cursor(c, desc);
    let v1 = opts(c, desc, |a| a.opts_viewport);
    wr32(c, v0.wrapping_shl(2).wrapping_add(v1), 0);

    let v1 = opts_cursor(c, desc);
    let v0 = opts(c, desc, |a| a.opts_vanish);
    wr32(c, v1.wrapping_shl(2).wrapping_add(v0), 0);

    let v0 = opts_cursor(c, desc);
    let v1 = opts(c, desc, |a| a.opts_radius);
    wr32(c, v0.wrapping_shl(2).wrapping_add(v1), 0);

    let v1 = opts_cursor(c, desc);
    let v0 = opts(c, desc, |a| a.opts_delay);
    let at = v1.wrapping_shl(4).wrapping_add(v0);
    wr32(c, at.wrapping_add(4), 0);

    let v0 = opts_cursor(c, desc);
    let v1 = opts(c, desc, |a| a.opts_delay);
    let at = v0.wrapping_shl(4).wrapping_add(v1);
    wr32(c, at, 0x64);

    let v1 = opts_cursor(c, desc);
    let v0 = opts(c, desc, |a| a.opts_delay);
    let at = v1.wrapping_shl(4).wrapping_add(v0);
    wr32(c, at.wrapping_add(8), 0x5a);

    let v0 = opts_cursor(c, desc);
    let v1 = opts(c, desc, |a| a.opts_delay);
    let at = v0.wrapping_shl(4).wrapping_add(v1);
    wr32(c, at.wrapping_add(0xc), 0x32);

    let v1 = opts_cursor(c, desc);
    let v0 = opts(c, desc, |a| a.opts_external_vol);
    wr32(c, v1.wrapping_shl(2).wrapping_add(v0), 0);

    let v0 = opts_cursor(c, desc);
    let v1 = opts(c, desc, |a| a.opts_two_player_pan);
    wr32(c, v0.wrapping_shl(2).wrapping_add(v1), 0);

    let v1 = opts_cursor(c, desc);
    let v0 = opts(c, desc, |a| a.opts_two_player_side);
    wr32(c, v1.wrapping_shl(2).wrapping_add(v0), 0);

    let v0 = opts_cursor(c, desc);
    let v1 = opts(c, desc, |a| a.opts_map_to_max_vol);
    wr32(c, v0.wrapping_shl(2).wrapping_add(v1), 0x7f);

    let v1 = opts_cursor(c, desc);
    let v0 = opts(c, desc, |a| a.opts_close_on_end);
    wr32(c, v1.wrapping_shl(2).wrapping_add(v0), 1);

    let track = vbase(c, banks.wrapping_add(MIDI_TRACK));
    let slots = read_audio_base(c, banks, MIDI_SYS, |a| a.midi_banks);
    let cur = opts_cursor(c, track.wrapping_add(MIDI_DESC));
    let at = cur.wrapping_shl(3).wrapping_add(slots);
    wr32(c, at, p);

    let track = vbase(c, banks.wrapping_add(MIDI_TRACK));
    let slots = read_audio_base(c, banks, MIDI_SYS, |a| a.midi_banks);
    let cur = opts_cursor(c, track.wrapping_add(MIDI_DESC));
    let at = cur.wrapping_shl(3).wrapping_add(slots);
    wr32(c, at.wrapping_add(4), channel);
    Ok(())
}

// --- PS2SoundManager. --------------------------------------------------------------------------

/// `void PS2SoundManager_ctor(PS2SoundManager *self)` (0x2a8c20): install the vtable `0x4835f8`,
/// the `-1` sentinels and the zero words; returns `self`.
pub fn ps2_sound_manager_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this, SM_VTABLE);
    with_ps2_sound_manager(c, this, |m| {
        m.free_node_head = -1;
        m.sound_heap = 0;
        m.mode_group = 0;
        m.main_mem_high_addr = -1;
        m.unused_node_head = -1;
        m.mem_load_limited = 0;
    });
    this
}

/// `void* PS2SoundManager_dtor(PS2SoundManager* self, int flags)` (0x2a8c50): install the vtable,
/// free the owned buffer at `+4`, and delete the object when bit 0 of `flags` is set.
pub fn ps2_sound_manager_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    wr32(c, this, SM_VTABLE);
    let buf = read_ps2_sound_manager(c, this, |m| m.sound_heap);
    if buf != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buf)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void PS2SoundManager_Shutdown(PS2SoundManager* self)` (0x2a8f50): reset the SPU base with
/// `-1`, shut the driver down and free the owned buffer.
pub fn ps2_sound_manager_shutdown(c: &mut Cpu, this: u32) -> R<()> {
    ssx3_game_sys::snd_dsp::call_spu_mem_set_base(c, 0xffff_ffff, 0xffff_ffff)?;
    ssx3_game_sys::snd_chan::call_shutdown(c)?;
    let buf = read_ps2_sound_manager(c, this, |m| m.sound_heap);
    if buf != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buf)?;
    }
    with_ps2_sound_manager(c, this, |m| m.sound_heap = 0);
    Ok(())
}

/// `void* PS2SoundManager_Create()` (0x2a8fa0): allocate the 0x320-byte manager named `0x483168`
/// and construct it.
pub fn ps2_sound_manager_create(c: &mut Cpu) -> R<u64> {
    let ptr = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x320, 0x0048_3168, 0, 0)?;
    // Typed from its allocation on: the constructor writes the typed fields.
    if ptr as u32 != 0 {
        c.object::<Ps2SoundManager>(ptr as u32);
    }
    let _ = call_ps2_sound_manager_ctor(c, ptr)?;
    Ok(c.g[V0][0])
}

/// The index of the node record at `node` in the manager at `this` (`mNodes[32]`), when it is one.
fn node_index(this: u32, node: u32) -> Option<usize> {
    let off = node.wrapping_sub(this).wrapping_sub(SM_ENTRY_BASE);
    if off.is_multiple_of(SM_ENTRY_SIZE) && off / SM_ENTRY_SIZE < Ps2SoundManager::NODES as u32 {
        Some((off / SM_ENTRY_SIZE) as usize)
    } else {
        None
    }
}

/// `void PS2SoundManager_SetSpuMemBase(PS2SoundManager* this, int index)` (0x2a9250): mark the
/// base as set and hand the entry's two words to `SND_SpuMemSetBase`.
pub fn ps2_sound_manager_set_spu_mem_base(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let entry = this.wrapping_add(
        index
            .wrapping_mul(SM_ENTRY_SIZE)
            .wrapping_add(SM_ENTRY_BASE),
    );
    with_ps2_sound_manager(c, this, |m| m.mem_load_limited = 1);
    let (flag, base) = match node_index(this, entry) {
        Some(i) => read_ps2_sound_manager(c, this, |m| {
            (m.nodes[i].high_addr as u32, m.nodes[i].low_addr as u32)
        }),
        None => c.peek_at(&[entry], |c| {
            (
                rd32(c, entry.wrapping_add(8)),
                rd32(c, entry.wrapping_add(4)),
            )
        }),
    };
    ssx3_game_sys::snd_dsp::call_spu_mem_set_base(c, base, flag)?;
    Ok(())
}

/// `void PS2SoundManager_v07(PS2SoundManager* this)` (0x2a9288): set the SPU base to the cached
/// value at `+0x30c` with `-1`, then clear the pending flag at `+0x31c`.
pub fn ps2_sound_manager_v07(c: &mut Cpu, this: u32) -> R<()> {
    let base = read_ps2_sound_manager(c, this, |m| m.main_mem_high_addr as u32);
    ssx3_game_sys::snd_dsp::call_spu_mem_set_base(c, 0xffff_ffff, base)?;
    with_ps2_sound_manager(c, this, |m| m.mem_load_limited = 0);
    Ok(())
}

/// `void* PS2SoundManager_PopFreeSpuBlock(PS2SoundManager* self)` (0x2a92b8): pop the head block
/// off the free list at `+0x310` (0x18-byte entries behind `+0xc`) and return it, or 0 when the
/// list sentinel `-1` is reached.
pub fn ps2_sound_manager_pop_free_spu_block(c: &mut Cpu, this: u32) -> u32 {
    let head = read_ps2_sound_manager(c, this, |m| m.unused_node_head);
    if head < 0 {
        return 0;
    }
    let block = this
        .wrapping_add((head as u32).wrapping_mul(SPU_BLOCK_SIZE))
        .wrapping_add(SM_ENTRY_BASE);
    match node_index(this, block) {
        Some(i) => with_ps2_sound_manager(c, this, |m| {
            let next = m.nodes[i].next;
            m.unused_node_head = next;
            m.nodes[i].next = -1;
        }),
        None => {
            let next = c.peek_at(&[block], |c| rd32(c, block.wrapping_add(0x14)));
            with_ps2_sound_manager(c, this, |m| m.unused_node_head = next as i32);
            c.lend_at(&[block], |c| wr32(c, block.wrapping_add(0x14), 0xffff_ffff));
        }
    }
    block
}

/// `void PS2SoundManager_FreeSpuBlock(PS2SoundManager* self, SpuBlock* e)` (0x2a92f8): push a
/// block back onto the free list and, before the SPU base has been set, hand the block's cached
/// base to the driver.
pub fn ps2_sound_manager_free_spu_block(c: &mut Cpu, this: u32, e: u32) -> R<()> {
    match node_index(this, e) {
        Some(i) => with_ps2_sound_manager(c, this, |m| {
            m.main_mem_high_addr = m.nodes[i].high_addr;
            let n = &mut m.nodes[i];
            n.high_addr = -1;
            n.low_addr = -1;
            n.size = 0;
            n.state = 0;
            let next = n.index;
            n.next = m.unused_node_head;
            m.unused_node_head = next;
        }),
        None => {
            let f8 = c.peek_at(&[e], |c| rd32(c, e.wrapping_add(8)));
            with_ps2_sound_manager(c, this, |m| m.main_mem_high_addr = f8 as i32);
            let next = c.lend_at(&[e], |c| {
                wr32(c, e.wrapping_add(8), 0xffff_ffff);
                wr32(c, e.wrapping_add(4), 0xffff_ffff);
                wr32(c, e.wrapping_add(0xc), 0);
                wr32(c, e.wrapping_add(0x10), 0);
                rd32(c, e)
            });
            let head = read_ps2_sound_manager(c, this, |m| m.unused_node_head);
            c.lend_at(&[e], |c| wr32(c, e.wrapping_add(0x14), head as u32));
            with_ps2_sound_manager(c, this, |m| m.unused_node_head = next as i32);
        }
    }
    if read_ps2_sound_manager(c, this, |m| m.mem_load_limited) == 0 {
        let base = read_ps2_sound_manager(c, this, |m| m.main_mem_high_addr as u32);
        ssx3_game_sys::snd_dsp::call_spu_mem_set_base(c, 0xffff_ffff, base)?;
    }
    Ok(())
}

// --- SSXAudioSystem_UpdateTrackedSounds. -------------------------------------------------------

/// One tracked-sound ring pop step (`tracked_pop`): returns the popped word (sign-extended to
/// 64 bits, or `-1` when empty) and updates the read index.
struct PopState {
    v1: i64,
    a0: i64,
    a1: i64,
}

fn tracked_pop_step(c: &mut Cpu, this: u32, first: bool, reload: bool, st: &mut PopState) -> i64 {
    let idx: u32 = if first {
        let read = read_audio(c, this, |a| a.play_history.tail) as i64;
        st.a0 = st.v1;
        st.a1 = read;
        if st.v1 == read {
            return -1;
        }
        read_audio(c, this, |a| a.play_history.tail as u32)
    } else {
        if st.a0 == st.a1 {
            return -1;
        }
        read_audio(c, this, |a| a.play_history.tail as u32)
    };
    st.a1 = (st.a1 as u32).wrapping_add(1) as i32 as i64;
    let (buf, count) = read_audio(c, this, |a| {
        (a.play_history.array, a.play_history.array_size as i64)
    });
    let word = c.lw(idx.wrapping_shl(2).wrapping_add(buf)) as i64;
    with_audio(c, this, |a| a.play_history.tail = st.a1 as i32);
    if !(st.a1 < count) {
        with_audio(c, this, |a| a.play_history.tail = 0);
    }
    if reload {
        let (head, tail) = read_audio(c, this, |a| (a.play_history.head, a.play_history.tail));
        st.a0 = head as i64;
        st.a1 = tail as i64;
    }
    word
}

/// One tracked-sound ring push (`tracked_push`): push `value` unless full; returns whether it
/// was stored.
fn tracked_push_word(c: &mut Cpu, this: u32, value: u64) -> bool {
    let (write, count, read) = read_audio(c, this, |a| {
        (
            a.play_history.head,
            a.play_history.array_size,
            a.play_history.tail as i64,
        )
    });
    let next = (write as u32).wrapping_add(1) as i32;
    let rem = div_rem(next, count) as i64;
    if rem == read {
        return false;
    }
    let (buf, head) = read_audio(c, this, |a| {
        (a.play_history.array, a.play_history.head as u32)
    });
    let at = head.wrapping_shl(2).wrapping_add(buf);
    c.sw(at, value);
    let (write, count) = read_audio(c, this, |a| {
        (a.play_history.head as i64, a.play_history.array_size as i64)
    });
    let next = (write as u32).wrapping_add(1) as i32 as i64;
    let in_range = next < count;
    with_audio(c, this, |a| a.play_history.head = next as i32);
    if !in_range {
        with_audio(c, this, |a| a.play_history.head = 0);
    }
    true
}

/// `void SSXAudioSystem_UpdateTrackedSounds(SSXAudioSystem* this)` (0x295208): go once through
/// the records queued in the tracked-sound ring. A record whose sound has gone (negative
/// handle, or no bank-monitor instance) is dropped; a live one is queued again until its expiry
/// tick, then dropped, stopping its sound first if the record asks for it.
pub fn ssx_audio_system_update_tracked_sounds(c: &mut Cpu, this: u32) -> R<()> {
    let (read, write, count) = read_audio(c, this, |a| {
        (
            a.play_history.tail as u32,
            a.play_history.head as u32,
            a.play_history.array_size as u32,
        )
    });
    let num = write.wrapping_sub(read).wrapping_add(count) as i32;
    let rem = div_rem(num, count as i32);
    let records = div_lo(rem, 5);
    if (records as i64) <= 0 {
        return Ok(());
    }
    let mut remaining = records as i64;
    loop {
        let mut st = PopState {
            v1: read_audio(c, this, |a| a.play_history.head) as i64,
            a0: 0,
            a1: 0,
        };
        let key = tracked_pop_step(c, this, true, true, &mut st);
        let handle = tracked_pop_step(c, this, false, true, &mut st);
        let expire = tracked_pop_step(c, this, false, true, &mut st);
        let stop = tracked_pop_step(c, this, false, true, &mut st);
        let extra = tracked_pop_step(c, this, false, false, &mut st);

        if handle >= 0 {
            let mut alive = true;
            if handle != 0 {
                let audio = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
                let sys = vbase(c, audio);
                let bm = sys.wrapping_add(AUDIO_BANK_MONITOR);
                let _ =
                    crate::bank_lookup::call_bank_monitor_find_instance(c, bm, handle as u32, 1)?;
                if c.g[V0][0] == 0 {
                    alive = false;
                }
            }
            if alive {
                let audio = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
                let sys = vbase(c, audio);
                let tick = read_audio_base(c, sys, BANK_MANAGER, |a| a.monitor_counter) as i64;
                let bm = sys.wrapping_add(AUDIO_BANK_MONITOR);
                let keep = tick < expire || expire == -1;
                if keep {
                    let _ = tracked_push_word(c, this, key as u64);
                    let _ = tracked_push_word(c, this, handle as u64);
                    let _ = tracked_push_word(c, this, expire as u64);
                    let _ = tracked_push_word(c, this, stop as u64);
                    let _ = tracked_push_word(c, this, extra as u64);
                } else if stop != 0 {
                    let _ = crate::bank_lookup::call_bank_monitor_stop_handle(
                        c,
                        bm,
                        handle as u32,
                        1,
                        0,
                    )?;
                }
            }
        }
        remaining = (remaining as u32).wrapping_sub(1) as i32 as i64;
        if remaining == 0 {
            break;
        }
    }
    Ok(())
}

// --- SSXAudioSystem_UpdateObjectLoops. ---------------------------------------------------------

/// `void SSXAudioSystem_UpdateObjectLoops(SSXAudioSystem* self)` (0x297fa0): for every active
/// object loop follow its emitter: a sound object whose scene node is gone stops the loop;
/// otherwise the position is the node's world matrix translation (bone -1), the bone's matrix
/// translation (node with bones) or the object's own position.
pub fn ssx_audio_system_update_object_loops(c: &mut Cpu, this: u32) -> R<()> {
    for i in 0..30usize {
        let (used, obj) = read_audio(c, this, |a| {
            (a.attached_sounds[i].used, a.attached_sounds[i].inst)
        });
        if used == 1 {
            let node = rd32(c, obj.wrapping_add(OBJ_NODE));
            if node == 0 {
                let chans = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
                let bm = vbase(c, chans).wrapping_add(AUDIO_BANK_MONITOR);
                let handle = read_audio(c, this, |a| a.attached_sounds[i].handle as u32);
                let _ = crate::bank_lookup::call_bank_monitor_stop_handle(c, bm, handle, 1, 0)?;
                with_audio(c, this, |a| a.attached_sounds[i].used = 0);
            } else {
                let bone = read_audio(c, this, |a| a.attached_sounds[i].mesh);
                if bone == -1 {
                    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
                    let delta = c.lh(vt.wrapping_add(VT_MATRIX));
                    let f = rd32(c, vt.wrapping_add(VT_MATRIX + 4));
                    let recv = node.wrapping_add(delta as u32);
                    let _ = gcall(c, f, [recv, node])?;
                    let v0 = c.g[V0][0] as u32;
                    let q = c.bus.read128(v0.wrapping_add(MATRIX_TRANSLATION));
                    set_loop_position(c, this, i, q);
                } else {
                    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
                    let delta = c.lh(vt.wrapping_add(VT_HAS_BONES));
                    let f = rd32(c, vt.wrapping_add(VT_HAS_BONES + 4));
                    let recv = node.wrapping_add(delta as u32);
                    let _ = gcall(c, f, [recv, node])?;
                    if c.g[V0][0] == 0 {
                        let obj = read_audio(c, this, |a| a.attached_sounds[i].inst);
                        let q = c.bus.read128(obj.wrapping_add(OBJ_POSITION));
                        set_loop_position(c, this, i, q);
                    } else {
                        let (obj, bone) = read_audio(c, this, |a| {
                            (a.attached_sounds[i].inst, a.attached_sounds[i].mesh as u32)
                        });
                        let node = rd32(c, obj.wrapping_add(OBJ_NODE));
                        let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
                        let delta = c.lh(vt.wrapping_add(VT_BONE_MATRIX));
                        let f = rd32(c, vt.wrapping_add(VT_BONE_MATRIX + 4));
                        let recv = node.wrapping_add(delta as u32);
                        let _ = gcall(c, f, [recv, bone, node])?;
                        let v0 = c.g[V0][0] as u32;
                        let q = c.bus.read128(v0.wrapping_add(MATRIX_TRANSLATION));
                        set_loop_position(c, this, i, q);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Store the emitter position (a `t4Vector`, as its four raw words) of object-loop slot `i`.
fn set_loop_position(c: &mut Cpu, this: u32, i: usize, q: u128) {
    with_audio(c, this, |a| {
        for (k, lane) in a.attached_sounds[i].pos.iter_mut().enumerate() {
            *lane = f32::from_bits((q >> (32 * k)) as u32);
        }
    });
}

// --- SSXAudioSystem_UpdateRaceLoopSfx. ---------------------------------------------------------

fn stop_event_bank(c: &mut Cpu, this: u32, on: u32, fade_gp: u32) -> R<()> {
    let engine = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let obj = vbase(c, engine);
    let events = read_audio_base(c, obj, BANK_MANAGER, |a| a.bank_manager_bank);
    let bank = if rd32(c, events.wrapping_add(on)) == 1 {
        rd32(c, events.wrapping_add(on.wrapping_add(4)))
    } else {
        0xffff_ffff
    };
    let bm = obj.wrapping_add(AUDIO_BANK_MONITOR);
    c.lwc1(12, gp_sub(c, fade_gp));
    crate::bankmonitor::call_bank_monitor_stop_by_bank(c, bm, bank, c.f[12])?;
    Ok(())
}

/// `void SSXAudioSystem_UpdateRaceLoopSfx(SSXAudioSystem* self)` (0x29d290): follow the race's
/// loop sound id (`raceMan->state+0x430`). When it is set (not -1) and its low byte differs
/// from the one last seen (`self+0x5fc0`, then updated): in the looping phases (`+0x434 < 22`)
/// start the loop sfx; afterwards stop it (with the `.lit4` fade) and stop the banks of the two
/// race events.
pub fn ssx_audio_system_update_race_loop_sfx(c: &mut Cpu, this: u32) -> R<()> {
    let race_man = crate::audio_update::call_get_race_man(c)?;
    let race_state = c.read_object::<Ai, _>(race_man, |a| a.riders[0]);
    let loop_id = read_rider(c, race_state, |x| x.ground_poly_id);
    if loop_id == 0xffff_ffff {
        return Ok(());
    }
    let seen = read_audio(c, this, |a| a.last_patch_rid) & 0xff;
    if (loop_id & 0xff) == seen {
        return Ok(());
    }
    with_audio(c, this, |a| a.last_patch_rid = loop_id);
    let phase = read_rider(c, race_state, |x| x.ground_material) as i64;
    if phase < RACE_PHASE_LOOPING {
        let _ = crate::soundsys_2::call_start_loop_sfx(c, this)?;
    } else {
        c.lwc1(12, gp_sub(c, GP_LOOP_FADE));
        let _ = crate::soundsys_2::call_stop_loop_sfx(c, this, c.f[12])?;
        stop_event_bank(c, this, EVENT_A, GP_BANK_A_FADE)?;
        stop_event_bank(c, this, EVENT_B, GP_BANK_B_FADE)?;
    }
    Ok(())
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

fn a_midi_banks_push_play_params(c: &mut Cpu) {
    adapt(c, e_midi_banks_push_play_params)
}

fn e_midi_banks_push_play_params(c: &mut Cpu, a: &Args) -> Done {
    midi_banks_push_play_params(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_ps2_sound_manager_ctor(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_ctor)
}

fn e_ps2_sound_manager_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ps2_sound_manager_ctor(c, a.w(0))))
}

fn a_ps2_sound_manager_dtor(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_dtor)
}

fn e_ps2_sound_manager_dtor(c: &mut Cpu, a: &Args) -> Done {
    ps2_sound_manager_dtor(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_ps2_sound_manager_shutdown(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_shutdown)
}

fn e_ps2_sound_manager_shutdown(c: &mut Cpu, a: &Args) -> Done {
    ps2_sound_manager_shutdown(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ps2_sound_manager_create(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_create)
}

fn e_ps2_sound_manager_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(ps2_sound_manager_create(c)?))
}

fn a_ps2_sound_manager_set_spu_mem_base(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_set_spu_mem_base)
}

fn e_ps2_sound_manager_set_spu_mem_base(c: &mut Cpu, a: &Args) -> Done {
    ps2_sound_manager_set_spu_mem_base(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ps2_sound_manager_v07(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_v07)
}

fn e_ps2_sound_manager_v07(c: &mut Cpu, a: &Args) -> Done {
    ps2_sound_manager_v07(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ps2_sound_manager_pop_free_spu_block(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_pop_free_spu_block)
}

fn e_ps2_sound_manager_pop_free_spu_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(ps2_sound_manager_pop_free_spu_block(c, a.w(0))))
}

fn a_ps2_sound_manager_free_spu_block(c: &mut Cpu) {
    adapt(c, e_ps2_sound_manager_free_spu_block)
}

fn e_ps2_sound_manager_free_spu_block(c: &mut Cpu, a: &Args) -> Done {
    ps2_sound_manager_free_spu_block(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_tracked_sounds(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_tracked_sounds)
}

fn e_ssx_audio_system_update_tracked_sounds(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_update_tracked_sounds(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_object_loops(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_object_loops)
}

fn e_ssx_audio_system_update_object_loops(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_update_object_loops(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_ssx_audio_system_update_race_loop_sfx(c: &mut Cpu) {
    adapt(c, e_ssx_audio_system_update_race_loop_sfx)
}

fn e_ssx_audio_system_update_race_loop_sfx(c: &mut Cpu, a: &Args) -> Done {
    ssx_audio_system_update_race_loop_sfx(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// MIDIBanks_PushPlayParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_midi_banks_push_play_params(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a8450;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_midi_banks_push_play_params)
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
        let r = midi_banks_push_play_params(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PS2SoundManager_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_sound_manager_create(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a8fa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_sound_manager_create)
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
        let ra = c.g[RA][0];
        let r = ps2_sound_manager_create(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PS2SoundManager_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_sound_manager_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a8c20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_sound_manager_ctor)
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
        let v = ps2_sound_manager_ctor(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PS2SoundManager_FreeSpuBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_sound_manager_free_spu_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002a92f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_sound_manager_free_spu_block)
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
        let r = ps2_sound_manager_free_spu_block(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_8450,
        a_midi_banks_push_play_params,
        "MIDIBanks_PushPlayParams",
    ),
    (
        0x002a_8c20,
        a_ps2_sound_manager_ctor,
        "PS2SoundManager_ctor",
    ),
    (
        0x002a_8c50,
        a_ps2_sound_manager_dtor,
        "PS2SoundManager_dtor",
    ),
    (
        0x002a_8f50,
        a_ps2_sound_manager_shutdown,
        "PS2SoundManager_Shutdown",
    ),
    (
        0x002a_8fa0,
        a_ps2_sound_manager_create,
        "PS2SoundManager_Create",
    ),
    (
        0x002a_9250,
        a_ps2_sound_manager_set_spu_mem_base,
        "PS2SoundManager_SetSpuMemBase",
    ),
    (0x002a_9288, a_ps2_sound_manager_v07, "PS2SoundManager_v07"),
    (
        0x002a_92b8,
        a_ps2_sound_manager_pop_free_spu_block,
        "PS2SoundManager_PopFreeSpuBlock",
    ),
    (
        0x002a_92f8,
        a_ps2_sound_manager_free_spu_block,
        "PS2SoundManager_FreeSpuBlock",
    ),
    (
        0x0029_5208,
        a_ssx_audio_system_update_tracked_sounds,
        "SSXAudioSystem_UpdateTrackedSounds",
    ),
    (
        0x0029_7fa0,
        a_ssx_audio_system_update_object_loops,
        "SSXAudioSystem_UpdateObjectLoops",
    ),
    (
        0x0029_d290,
        a_ssx_audio_system_update_race_loop_sfx,
        "SSXAudioSystem_UpdateRaceLoopSfx",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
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

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_8`).
    const GATE: u32 = DATA + 0x2350;
    const MAGIC: u32 = 0x5e20_0026;

    // Script/counter/result words: DATA + 0x10000 .. 0x10400.
    const RES: u32 = DATA + 0x10000;
    const CFG_ALLOC: u32 = DATA + 0x10040;
    const CFG_HAS_BONES: u32 = DATA + 0x10044;
    const CFG_RACE_MAN: u32 = DATA + 0x10048;

    // Audio system / tracked-sound object: DATA + 0x11000 (spans to +0x5fd0).
    const SYS: u32 = DATA + 0x11000;

    // MIDIBanks_PushPlayParams fixture: DATA + 0x17000 .. 0x1f000.
    const MIDI_BANKS: u32 = DATA + 0x17000;
    const MIDI_TRACK_AT: u32 = DATA + 0x1a000;
    const MIDI_DEST: u32 = DATA + 0x1c000;
    const MIDI_ARRAYS: u32 = DATA + 0x1d000;
    const MIDI_SLOTS: u32 = DATA + 0x1e000;
    const MIDI_PARAM: u32 = DATA + 0x1f000;

    // PS2SoundManager fixture: DATA + 0x20000 .. 0x21400.
    const SM: u32 = DATA + 0x20000;
    const SM_BUF: u32 = DATA + 0x21000;
    const SM_BLOCK: u32 = DATA + 0x21200;

    // Tracked-sound fixture: DATA + 0x21000 (this) .. 0x2a400.
    const TRACKED_SYS: u32 = DATA + 0x21000;
    const TRACKED_BUF: u32 = DATA + 0x28000;
    const TRACKED_AUDIO: u32 = DATA + 0x2a000;
    const TRACKED_SYS_AUDIO: u32 = DATA + 0x2a100;

    // Object-loop / race-loop fixture: DATA + 0x2b000 .. 0x34000.
    const CHANS: u32 = DATA + 0x2b000;
    const ENGINE_OBJ: u32 = DATA + 0x2b100;
    const VT: u32 = DATA + 0x2c000;
    const MATRIX: u32 = DATA + 0x2d000;
    const NODE: u32 = DATA + 0x30000;
    const OBJ: u32 = DATA + 0x30100;
    const RACE_MAN: u32 = DATA + 0x31000;
    const RACE_STATE: u32 = DATA + 0x31100;
    // Rider `ground_poly_id` / `ground_material`: the loop sound id and the phase.
    const RACE_LOOP_ID: u32 = 0x430;
    const RACE_PHASE: u32 = 0x434;
    const RACE_ENGINE: u32 = DATA + 0x32000;
    const RACE_OBJECT: u32 = DATA + 0x32100;
    const RACE_EVENTS: u32 = DATA + 0x33000;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees (the real bodies run when the gate is off). ------------------------

    macro_rules! zero_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                answer(c, 0);
            }
        };
    }

    zero_fake!(fake_memset, s15, OVERRIDE_00416210, f_00416210__generated);
    zero_fake!(fake_mem_free, s10, OVERRIDE_00317E98, f_00317e98__generated);
    zero_fake!(fake_delete, s10, OVERRIDE_00317E50, f_00317e50__generated);
    zero_fake!(
        fake_spu_mem_set_base,
        s13,
        OVERRIDE_003B5B20,
        f_003b5b20__generated
    );
    zero_fake!(fake_shutdown, s13, OVERRIDE_003B5320, f_003b5320__generated);
    zero_fake!(
        fake_stop_handle,
        s08,
        OVERRIDE_002AD5F0,
        f_002ad5f0__generated
    );
    zero_fake!(
        fake_start_loop,
        s08,
        OVERRIDE_0029D370,
        f_0029d370__generated
    );
    zero_fake!(
        fake_stop_loop,
        s08,
        OVERRIDE_0029D678,
        f_0029d678__generated
    );
    zero_fake!(
        fake_stop_by_bank,
        s08,
        OVERRIDE_002AD650,
        f_002ad650__generated
    );

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG_ALLOC);
        answer(c, v);
    }

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_find_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let handle = c.g[A1][0] as u32;
        let v = if handle != 0 && (handle & 1) == 0 {
            DATA + 0x34000
        } else {
            0
        };
        answer(c, v);
    }

    fn fake_has_bones(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG_HAS_BONES);
        answer(c, v);
    }

    fn fake_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, MATRIX);
    }

    fn fake_get_race_man(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read32(CFG_RACE_MAN);
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0041_6210, fake_memset);
            hook(0x0031_7e98, fake_mem_free);
            hook(0x0031_7e50, fake_delete);
            hook(0x003b_5b20, fake_spu_mem_set_base);
            hook(0x003b_5320, fake_shutdown);
            hook(0x0031_7d70, fake_alloc);
            hook(0x002a_8c20, fake_ctor);
            hook(0x002a_d550, fake_find_instance);
            hook(0x002a_d5f0, fake_stop_handle);
            hook(0x0028_b1d8, fake_get_race_man);
            hook(0x0029_d370, fake_start_loop);
            hook(0x0029_d678, fake_stop_loop);
            hook(0x002a_d650, fake_stop_by_bank);
            hook(0x0014_06c0, fake_has_bones);
            hook(0x0014_06c8, fake_matrix);
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixture and boundary scaffolding. -----------------------------------------------------

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    /// A scrambled machine at `entry`, fakes armed, a fresh result word, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RES, 0);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RES, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    // --- MIDIBanks_PushPlayParams. -------------------------------------------------------------

    // Branches: no control flow; cursor 0..3, random record/array words, t0/t1 lanes to memset.

    #[test]
    fn midi_banks_push_play_params_boundary() {
        run(
            a_midi_banks_push_play_params,
            0x002a_8450,
            80,
            &|c, r, seed| {
                fill(c, r, MIDI_TRACK_AT, 0x300 / 4);
                fill(c, r, MIDI_DEST, 0x200 / 4);
                fill(c, r, MIDI_ARRAYS, 0x800 / 4);
                fill(c, r, MIDI_SLOTS, 0x200 / 4);
                fill(c, r, MIDI_PARAM, 4);
                let cursor = seed % 4;
                c.bus.write32(MIDI_TRACK_AT + MIDI_CURSOR, cursor);
                c.bus
                    .write32(MIDI_TRACK_AT + MIDI_DESC + MIDI_RECORD_BASE, MIDI_DEST);
                let fields = [
                    MIDI_DESC_34,
                    MIDI_DESC_38,
                    MIDI_DESC_3C,
                    MIDI_DESC_60,
                    MIDI_DESC_64,
                    MIDI_DESC_68,
                    MIDI_DESC_6C,
                    MIDI_DESC_70,
                    MIDI_DESC_74,
                    MIDI_DESC_78,
                    MIDI_DESC_7C,
                    MIDI_DESC_80,
                    MIDI_DESC_84,
                ];
                for (i, off) in fields.iter().enumerate() {
                    c.bus.write32(
                        MIDI_TRACK_AT + MIDI_DESC + off,
                        MIDI_ARRAYS + 0x80 * i as u32,
                    );
                }
                c.bus.write32(MIDI_BANKS + MIDI_TRACK, MIDI_TRACK_AT);
                c.bus.write32(MIDI_BANKS + MIDI_TRACK_SLOTS, MIDI_SLOTS);
                adopt_vbases(c, seed, &[MIDI_BANKS + MIDI_TRACK]);
                set_args(c, &[MIDI_BANKS, MIDI_PARAM, seed % 16]);
            },
        );
    }

    // --- PS2SoundManager_ctor. -----------------------------------------------------------------

    // Leaf: all seven stores (order and values), v0 = this.

    #[test]
    fn ps2_sound_manager_ctor_boundary() {
        run_leaf(a_ps2_sound_manager_ctor, 60, &|c, r, seed| {
            c.pc = 0x002a_8c20;
            let this = SM + 0x20 * (seed % 4);
            fill(c, r, this, 0x330 / 4);
            c.g[A0][0] = sx(this);
        });
    }

    // --- PS2SoundManager_dtor. -----------------------------------------------------------------

    // Branches: owned buffer null/non-null; flags bit 0 clear/set; flags sign-extended values.

    #[test]
    fn ps2_sound_manager_dtor_boundary() {
        run(a_ps2_sound_manager_dtor, 0x002a_8c50, 60, &|c, r, seed| {
            fill(c, r, SM, 0x20 / 4);
            if seed % 2 == 0 {
                c.bus.write32(SM + SM_BUFFER, 0);
            } else {
                c.bus.write32(SM + SM_BUFFER, SM_BUF);
            }
            let flags: u32 = [0, 1, 2, 3, 0x8000_0000, 0xffff_ffff][(seed % 6) as usize];
            set_args(c, &[SM, flags, 0, 0]);
        });
    }

    // --- PS2SoundManager_Shutdown. -------------------------------------------------------------

    // Branches: owned buffer null/non-null (the two fixed driver calls always run).

    #[test]
    fn ps2_sound_manager_shutdown_boundary() {
        run(
            a_ps2_sound_manager_shutdown,
            0x002a_8f50,
            60,
            &|c, r, seed| {
                let this = SM + 0x20 * (seed % 4);
                fill(c, r, this, 0x20 / 4);
                c.bus
                    .write32(this + SM_BUFFER, if seed % 2 == 0 { 0 } else { SM_BUF });
                set_args(c, &[this, 0, 0, 0]);
            },
        );
    }

    // --- PS2SoundManager_Create. ---------------------------------------------------------------

    v0_pair!(new_sm_create, a_ps2_sound_manager_create);

    // Branches: one allocation of 0x320 named 0x483168, then the constructor called with its
    // answer; the returned v0 is journaled.

    #[test]
    fn ps2_sound_manager_create_boundary() {
        run(new_sm_create, 0x002a_8fa0, 40, &|c, r, _| {
            let ptr = DATA + 0x20000 + 0x100 * (r.next_u32() % 16);
            c.bus.write32(CFG_ALLOC, ptr);
            set_args(c, &[0, 0, 0, 0]);
        });
    }

    // --- PS2SoundManager_SetSpuMemBase. --------------------------------------------------------

    // Branches: no branch; index 0..15 into the 0x18-byte entries; random base/flag words.

    #[test]
    fn ps2_sound_manager_set_spu_mem_base_boundary() {
        run(
            a_ps2_sound_manager_set_spu_mem_base,
            0x002a_9250,
            80,
            &|c, r, seed| {
                fill(c, r, SM, 0x340 / 4);
                let index = seed % 16;
                set_args(c, &[SM, index, 0, 0]);
            },
        );
    }

    // --- PS2SoundManager_v07. ------------------------------------------------------------------

    // Branches: no branch; cached base at +0x30c random; pending flag cleared.

    #[test]
    fn ps2_sound_manager_v07_boundary() {
        run(a_ps2_sound_manager_v07, 0x002a_9288, 60, &|c, r, _| {
            fill(c, r, SM, 0x340 / 4);
            set_args(c, &[SM, 0, 0, 0]);
        });
    }

    // --- PS2SoundManager_PopFreeSpuBlock. ------------------------------------------------------

    v0_pair!(new_sm_pop_block, a_ps2_sound_manager_pop_free_spu_block);

    // Leaf. Branches: head negative (0xffffffff, 0x80000000) returns 0; head 0..4 pops the
    // free-list head (follows the block's +0x14 link, stores -1 there and the link at +0x310).

    #[test]
    fn ps2_sound_manager_pop_free_spu_block_boundary() {
        run_leaf(new_sm_pop_block, 120, &|c, r, seed| {
            c.pc = 0x002a_92b8;
            let this = SM + 0x20 * (seed % 4);
            fill(c, r, this, 0x340 / 4);
            let head: u32 = [0, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000][(seed % 7) as usize];
            c.bus.write32(this + SM_FREE_HEAD, head);
            if (head as i32) >= 0 {
                let block = this
                    .wrapping_add(head.wrapping_mul(SPU_BLOCK_SIZE))
                    .wrapping_add(SM_ENTRY_BASE);
                let link = r.next_u32();
                c.bus.write32(block + 0x14, link);
            }
            c.g[A0][0] = sx(this);
        });
    }

    // --- PS2SoundManager_FreeSpuBlock. ---------------------------------------------------------

    // Branches: base-set flag zero (calls SND_SpuMemSetBase with (-1, cached base)) and nonzero
    // (no call); distinct and overlapping block/manager addresses exercise the store order.

    #[test]
    fn ps2_sound_manager_free_spu_block_boundary() {
        run(
            a_ps2_sound_manager_free_spu_block,
            0x002a_92f8,
            90,
            &|c, r, seed| {
                fill(c, r, SM, 0x340 / 4);
                let e = if seed % 5 == 0 {
                    SM + 0x300
                } else {
                    SM_BLOCK + 0x40 * (seed % 8)
                };
                if e != SM + 0x300 {
                    fill(c, r, e, 0x20 / 4);
                }
                if e != SM + 0x300 {
                    c.bus.write32(SM + SM_SPU_BASE, r.next_u32());
                    c.bus.write32(SM + SM_FREE_HEAD, r.next_u32());
                }
                c.bus
                    .write32(SM + SM_BASE_SET, if seed % 3 == 0 { 1 } else { 0 });
                set_args(c, &[SM, e, 0, 0]);
            },
        );
    }

    // --- SSXAudioSystem_UpdateTrackedSounds. ---------------------------------------------------

    // Branches: empty ring; count 0 (division-by-zero path, read walking up to write 0) and
    // counts 6..40; records with negative handles (0x80000000, -1), zero handles (skips
    // FindInstance), found/not-found instances (even/odd handles); tick < expire, expired,
    // never-expiring (-1) and stop flag zero/nonzero; keep requeues all five words; near-full
    // rings. (The fifth-push refusal branch cannot be reached with a consistent ring: pop 5 then
    // push 5 always leaves one slot free.)

    #[test]
    fn ssx_audio_system_update_tracked_sounds_boundary() {
        run(
            a_ssx_audio_system_update_tracked_sounds,
            0x0029_5208,
            240,
            &|c, r, seed| {
                let this = TRACKED_SYS;
                let audio = TRACKED_AUDIO;
                let sys = TRACKED_SYS_AUDIO;
                let buff = TRACKED_BUF;
                let count: u32 = [0, 7, 9, 10, 12, 23, 40][(seed % 7) as usize];
                let (read, write, records): (u32, u32, u32) = if count == 0 {
                    if seed % 4 == 0 {
                        (0, 0, 0)
                    } else {
                        let k = 1 + (seed % 3);
                        (0u32.wrapping_sub(5 * k), 0, k)
                    }
                } else {
                    let read = r.next_u32() % count;
                    let pending = match seed % 5 {
                        0 => 0,
                        1 => 5,
                        2 => 10.min(count - 1),
                        3 => count - 1,
                        _ => r.next_u32() % count,
                    };
                    let write = (read + pending) % count;
                    (read, write, pending / 5)
                };
                c.bus.write32(this + RING_COUNT, count);
                c.bus.write32(this + RING_BUF, buff);
                c.bus.write32(this + RING_WRITE, write);
                c.bus.write32(this + RING_READ, read);
                fill(c, r, buff - 0x80, 0x300 / 4);
                let tick = 500 + r.next_u32() % 100;
                c.bus.write32(this + AUDIO_ENGINE, audio);
                c.bus.write32(audio, sys);
                c.bus.write32(sys + AUDIO_TICK, tick);
                for j in 0..records {
                    let pos = |k: u32| -> u32 {
                        if count == 0 {
                            buff.wrapping_add(read.wrapping_add(k).wrapping_mul(4))
                        } else {
                            buff + 4 * ((read + k) % count)
                        }
                    };
                    let key = r.next_u32();
                    let handle = match (seed + j) % 5 {
                        0 => 0xffff_ffff,
                        1 => 0,
                        2 => 2 + 2 * (j % 3),
                        3 => 1 + 2 * (j % 3),
                        _ => 0x8000_0000,
                    };
                    let expire = match (seed + 3 * j) % 4 {
                        0 => tick.wrapping_sub(1),
                        1 => tick + 1 + r.next_u32() % 5,
                        2 => 0xffff_ffff,
                        _ => tick,
                    };
                    let stop = if (seed + j) % 2 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 3
                    };
                    let extra = r.next_u32();
                    for (field, val) in [key, handle, expire, stop, extra].into_iter().enumerate() {
                        c.bus.write32(pos(5 * j + field as u32), val);
                    }
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                adopt_vbases(c, seed, &[this + AUDIO_ENGINE, audio]);
            },
        );
    }

    // --- SSXAudioSystem_UpdateObjectLoops. -----------------------------------------------------

    // Branches: inactive slots (active != 1); active with node == 0 (StopHandle + active = 0);
    // node with bone -1 (matrix slot); node with bones == 0 (object position); node with bones
    // != 0 (bone-matrix slot). Slots of one seed take one branch kind so no stale register from
    // another kind reaches the matrix/has-bones calls.

    #[test]
    fn ssx_audio_system_update_object_loops_boundary() {
        run(
            a_ssx_audio_system_update_object_loops,
            0x0029_7fa0,
            150,
            &|c, r, seed| {
                let this = SYS;
                let mode = seed % 5;
                fill(c, r, this.wrapping_add(0x118), 1);
                c.bus.write32(this + AUDIO_ENGINE, CHANS);
                c.bus.write32(CHANS, ENGINE_OBJ);
                fill(c, r, MATRIX + MATRIX_TRANSLATION, 4);
                fill(c, r, OBJ + OBJ_POSITION, 4);
                fill(c, r, NODE, 0x20 / 4);
                c.bus.write32(NODE + NODE_VTABLE, VT);
                fill(c, r, OBJ, 0x60 / 4);
                c.bus
                    .write32(OBJ + OBJ_NODE, if mode == 0 { 0 } else { NODE });
                let deltas: [i16; 3] = [
                    ((r.next_u32() as i16 as i32) & !3) as i16,
                    ((r.next_u32() as i16 as i32) & !3) as i16,
                    ((r.next_u32() as i16 as i32) & !3) as i16,
                ];
                for (slot, delta, f) in [
                    (VT_MATRIX, deltas[0], 0x0014_06c8u32),
                    (VT_HAS_BONES, deltas[1], 0x0014_06c0),
                    (VT_BONE_MATRIX, deltas[2], 0x0014_06c8),
                ] {
                    c.bus.write16(VT + slot, delta as u16);
                    c.bus.write32(VT + slot + 4, f);
                }
                c.bus.write32(CFG_HAS_BONES, if mode == 2 { 0 } else { 1 });
                for i in 0..30u32 {
                    let slot = this + LOOP_SLOTS + LOOP_SLOT_SIZE * i;
                    let active = if mode == 4 {
                        0
                    } else if mode == 3 {
                        // One active slot: the bone-matrix call leaves a2 = node, which the next
                        // has-bones call would carry as a stale argument.
                        u32::from(i == seed % 30)
                    } else if (i + seed) % 4 == 0 {
                        0
                    } else {
                        1
                    };
                    c.bus.write32(slot + LOOP_ACTIVE, active);
                    c.bus.write32(slot + LOOP_OBJECT, OBJ);
                    c.bus.write32(
                        slot + LOOP_BONE,
                        match mode {
                            0 => 0,
                            1 => 0xffff_ffff,
                            2 | 3 => r.next_u32() % 8,
                            _ => r.next_u32() % 8,
                        },
                    );
                    c.bus.write32(slot + LOOP_HANDLE, r.next_u32() % 64);
                    fill(c, r, slot + LOOP_POSITION, 4);
                }
                if mode == 4 {
                    // Vary the non-1 active values too.
                    for i in 0..30u32 {
                        let slot = this + LOOP_SLOTS + LOOP_SLOT_SIZE * i;
                        c.bus
                            .write32(slot + LOOP_ACTIVE, if (seed + i) % 2 == 0 { 0 } else { 2 });
                    }
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                adopt_vbases(c, seed, &[this + AUDIO_ENGINE, CHANS]);
            },
        );
    }

    // --- SSXAudioSystem_UpdateRaceLoopSfx. -----------------------------------------------------

    // Branches: loop id -1; same low byte as seen; new id with phase < 22 (StartLoopSfx);
    // new id with phase >= 22 and 22, negative and large phases (StopLoopSfx + two
    // BankMonitor_StopByBank calls); event "on" words 0/1/2 giving the bank id or -1; fade .lit4
    // words copied bit-exact to f12.

    #[test]
    fn ssx_audio_system_update_race_loop_sfx_boundary() {
        run(
            a_ssx_audio_system_update_race_loop_sfx,
            0x0029_d290,
            160,
            &|c, r, seed| {
                let this = SYS;
                let gp = GAME_GP;
                c.bus.write32(gp.wrapping_sub(GP_LOOP_FADE), r.next_u32());
                c.bus.write32(gp.wrapping_sub(GP_BANK_A_FADE), r.next_u32());
                c.bus.write32(gp.wrapping_sub(GP_BANK_B_FADE), r.next_u32());
                fill(c, r, this + AUDIO_ENGINE, 1);
                c.bus.write32(this + AUDIO_ENGINE, RACE_ENGINE);
                c.bus.write32(RACE_ENGINE, RACE_OBJECT);
                c.bus.write32(RACE_OBJECT + ENGINE_EVENTS, RACE_EVENTS);
                c.bus.write32(RACE_MAN + RACE_MAN_STATE, RACE_STATE);
                c.bus.write32(CFG_RACE_MAN, RACE_MAN);
                let mode = seed % 6;
                let id = r.next_u32() | 0x100;
                let seen = id as u8;
                match mode {
                    0 => {
                        c.bus.write32(RACE_STATE + RACE_LOOP_ID, 0xffff_ffff);
                        c.bus.write32(RACE_STATE + RACE_PHASE, 0);
                        c.bus.write8(this + AUDIO_LOOP_SEEN, seen);
                    }
                    1 => {
                        c.bus.write32(RACE_STATE + RACE_LOOP_ID, id);
                        c.bus.write32(RACE_STATE + RACE_PHASE, 0);
                        c.bus.write8(this + AUDIO_LOOP_SEEN, seen);
                    }
                    2 => {
                        c.bus.write32(RACE_STATE + RACE_LOOP_ID, id);
                        c.bus.write32(
                            RACE_STATE + RACE_PHASE,
                            [0u32, 21, 0xffff_ffff][(seed % 3) as usize],
                        );
                        fill(c, r, this + AUDIO_LOOP_SEEN, 1);
                        c.bus.write8(this + AUDIO_LOOP_SEEN, seen ^ 0x80);
                    }
                    _ => {
                        c.bus.write32(RACE_STATE + RACE_LOOP_ID, id);
                        c.bus.write32(
                            RACE_STATE + RACE_PHASE,
                            [22u32, 23, 100, 0x7fff_ffff][(seed % 4) as usize],
                        );
                        fill(c, r, this + AUDIO_LOOP_SEEN, 1);
                        c.bus.write8(this + AUDIO_LOOP_SEEN, seen ^ 0x80);
                    }
                }
                for (on, bank) in [(EVENT_A, r.next_u32()), (EVENT_B, r.next_u32())] {
                    let word = [0u32, 1, 2][(r.next_u32() % 3) as usize];
                    c.bus.write32(RACE_EVENTS + on, word);
                    c.bus.write32(RACE_EVENTS + on + 4, bank);
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                adopt_vbases(c, seed, &[this + AUDIO_ENGINE, RACE_ENGINE]);
            },
        );
    }
}
