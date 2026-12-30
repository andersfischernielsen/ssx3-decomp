//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-21`): `Rider_UpdateScriptSounds`
//! (`cRider::DoInSeqSoundUpdate`), `Rider_GetEquippedBolts` (`cRider::collectWornParts`) and
//! `Rider_LoadBoltModels` (`cRider::parsePartsFromBuf`).
//!
//! The script frame's sound nodes are typed InSeq heap records (`tSound`, an
//! [`ObjectEntry`](ssx3_game_base::inseq_state::ObjectEntry) of the sound channel's active
//! list), one read per node. The rider, the script frame (`tSSXFrameActor`, the caller's local),
//! the loaded custom tag (its volume byte), the audio system's bank manager (the play option
//! arrays it keeps per slot) and the bolt database and profile stay in guest RAM at their layout,
//! through the named offsets below. Every temporary the old bodies kept in registers or
//! in their frames (the four "keep" marks of the stop pass, the event's position pointer, the
//! sound ids) is a Rust value. What a register-level callee fills or reads through a pointer is
//! lent guest memory ([`ssx3_game_base::scratch::lend`]): `Rider_UpdateScriptSounds` the two
//! result words of the sound lookup, `Rider_LoadBoltModels` the 16-byte MDF archive and the
//! 52-entry list after it (0xe0 bytes).
//!
//! Floats: the only float is the event time compare of `Rider_UpdateScriptSounds` (`(float)node.frame
//! == when`, `cvt.s.w` and `c.eq.s`), through [`FpuF32`]. `f12` (`when`) is left as it came in,
//! and set to zero before each `BankMonitor_StopHandle` call, as the old body did (its fade-out
//! argument).
//!
//! Not reproduced on purpose: cycle charges, the old frames' register and FPR saves, FCC, `v0`/`v1`/
//! `at` and `hi`/`lo` leftovers, the stale argument registers the old bodies left for callees that
//! do not read them (`a1`..`a3` of the instance getters, `a3` of `BankMonitor_FindInstance` and
//! `BankMonitor_StopHandle`, the registers of `Audio_PlayPushedSound` past `a0`, `a2`/`a3` of
//! `SSXAudioSystem_GetRiderListenerIndex`, and `a0` of `Bolts_GetDB`). The stop pass's "keep" marks
//! lived on the stack and were indexed by the event's slot without a bound; a slot of 4 or more
//! (never in the game's scripts) wrote into the old frame and is ignored here. Kernel services:
//! none. `gcall`'s 32-bit results are used where the old bodies test a register a callee answered.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{BANK_MANAGER, SsxAudio, read_audio, read_audio_base, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::read_object_entry;
use ssx3_game_base::profile_bolts::bolt_slot;
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `SSXAudioSystem* SSXAudioSystem_GetInstance()` (`cAudioInterface_bxAudio`).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `int BankMonitor_FindInstance(bank, handle, 1)` (`BANKMONITOR_GetHandle`).
const FIND_INSTANCE: u32 = 0x002a_d550;
/// `void BankMonitor_StopHandle(bank, handle, 1, float fade /*f12*/)`.
const STOP_HANDLE: u32 = 0x002a_d5f0;
/// `RiderScriptObj_GetSoundBankEntry(obj, sound id, int* game sound index, int* type)`.
const SOUND_BANK_ENTRY: u32 = 0x0028_0548;
/// `float* SSXAudioSystem_GetChannelGainPtr(snd, volume class, index)`.
const GET_GAIN_PTR: u32 = 0x0028_7968;
/// `int SSXAudioSystem_GetRiderListenerIndex(snd, rider)`.
const GET_LISTENER_INDEX: u32 = 0x0028_8a20;
/// `int Audio_PlayPushedSound(snd)`: starts the pushed play slot, answers its handle.
const PLAY_PUSHED: u32 = 0x0029_06b8;

/// `BELibrary* BELibrary_GetInstance()` (`cBE_getBE`).
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `BEInterface* BELibrary_GetInterface(be, kind)`.
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `BoltDB* Bolts_GetDB()` (the argument is never read).
const GET_BOLT_DB: u32 = 0x0014_bdb8;

// --- Guest struct offsets. ----------------------------------------------------------------------

/// Rider: the position (`+0x110`, its address is handed on) and the script object embedded at
/// `+0x6d0` (its address is handed to the sound lookup) stay raw; the anim model, the AI index and
/// the four scripted-sound handles (`-1` = none) are read through the typed `Rider`.
const R_POSITION: u32 = 0x110;
const R_SCRIPT_OBJ: u32 = 0x6d0;
/// The test fixtures write these raw.
#[cfg(test)]
const R_MODEL: u32 = 0x780;
#[cfg(test)]
const R_AI_INDEX: u32 = 0x86c;
#[cfg(test)]
const R_SCRIPT_SOUND_IDS: u32 = 0xb08;

/// The script frame (`tSSXFrameActor`, the caller's local): its sound list head (`pSoundList`,
/// `+0xc`).
const EV_SOUNDS: u32 = 0xc;

/// The audio system: the bank manager (`+0`), the arrays of the sound type (`+4`) and of the game
/// sound index (`+8`) per play slot, and `+0x118`, the cell that points at the bank manager the
/// monitor code goes through. `+0`, `+0x118` and the cell's own word are virtual-base pointers
/// (typed `VbPtr`s, read with `vbase`).
const SND_BANK_MAN: u32 = 0x0;
#[cfg(test)]
const SND_TYPES: u32 = 0x4;
#[cfg(test)]
const SND_INDICES: u32 = 0x8;
const SND_MONITOR_REF: u32 = 0x118;

/// The bank manager: the bank monitor sub-object (`+0x1d8`), whose `+4` is the 24-byte default play
/// option record, and the current play slot (`+0x1f4`, the monitor's `+0x1c`). All other
/// offsets are from the bank manager.
const BM_MONITOR: u32 = 0x1d8;
const BM_DEFAULT_OPTS: u32 = 0x1dc;
#[cfg(test)]
const BM_SLOT: u32 = 0x1f4;
/// Inline per-slot positions (4-byte elements).
/// (Past the four typed levels a position stays a guest write.)
const BM_POSITIONS: u32 = 0x1fc;
/// Pointers to per-slot arrays (4-byte elements unless noted); the offsets are of the pointer.
#[cfg(test)]
const BM_ARR_34: u32 = BM_MONITOR + 0x34;
#[cfg(test)]
const BM_BASE_VOL: u32 = BM_MONITOR + 0x38;
#[cfg(test)]
const BM_VOL_CONTROL: u32 = BM_MONITOR + 0x3c;
/// The array of 24-byte play option records (`vol` first), and the inline 8-byte per-slot
/// callback records.
#[cfg(test)]
const BM_OPTS: u32 = BM_MONITOR + 0x20;
const BM_CALLBACKS: u32 = BM_MONITOR + 0x40;
#[cfg(test)]
const BM_ARR_60: u32 = BM_MONITOR + 0x60;
#[cfg(test)]
const BM_VIEWPORT: u32 = BM_MONITOR + 0x64;
#[cfg(test)]
const BM_ARR_68: u32 = BM_MONITOR + 0x68;
#[cfg(test)]
const BM_ARR_6C: u32 = BM_MONITOR + 0x6c;
/// The delay records (16 bytes per slot: time, count, feedback, level).
#[cfg(test)]
const BM_DELAY: u32 = BM_MONITOR + 0x70;
#[cfg(test)]
const BM_ARR_74: u32 = BM_MONITOR + 0x74;
#[cfg(test)]
const BM_ARR_78: u32 = BM_MONITOR + 0x78;
#[cfg(test)]
const BM_ARR_7C: u32 = BM_MONITOR + 0x7c;
#[cfg(test)]
const BM_ARR_80: u32 = BM_MONITOR + 0x80;
#[cfg(test)]
const BM_ARR_84: u32 = BM_MONITOR + 0x84;

/// Play slot defaults of a pushed script sound: the delay record, the volume map and the flag.
const DELAY_TIME: u32 = 100;
const DELAY_FEEDBACK: u32 = 90;
const DELAY_LEVEL: u32 = 50;
const MAP_TO_MAX_VOL: u32 = 0x7f;
/// The size of a play option record, and the volume class the gain pointer is taken for.
const OPTS_SIZE: u32 = 0x18;
const VOLUME_CLASS: u32 = 4;

/// The size of a bolt entry and the four model part names it holds from `+0x18`.
const BOLT_SIZE: u32 = 0x38;
const BOLT_LOD_NAMES: u32 = 0x18;

// --- Helpers. ----------------------------------------------------------------------------------

/// The audio system around the bank manager at `bm` (its play-option stack), read.
fn bm_read<T>(c: &mut Cpu, bm: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, bm, BANK_MANAGER, f)
}

/// The audio system around the bank manager at `bm`, changed.
fn bm_write<T>(c: &mut Cpu, bm: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, bm, BANK_MANAGER, f)
}

/// The current play slot of the bank manager `bm` (`opts_inst`).
fn slot_of(c: &mut Cpu, bm: u32) -> u32 {
    bm_read(c, bm, |a| a.opts_inst as u32)
}

fn set_slot(c: &mut Cpu, bm: u32, slot: u32) {
    bm_write(c, bm, |a| a.opts_inst = slot as i32);
}

/// `mPosition[slot] = value` (a slot past the four inline ones stays a guest write).
fn set_position(c: &mut Cpu, bm: u32, slot: u32, value: u32) {
    if slot < 4 {
        bm_write(c, bm, |a| a.opts_position[slot as usize] = value);
    } else {
        wr32(
            c,
            bm.wrapping_add(slot << 2).wrapping_add(BM_POSITIONS),
            value,
        );
    }
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_UpdateScriptSounds. -----------------------------------------------------------------

/// A sound node (`tSound`, an [`ObjectEntry`](ssx3_game_base::inseq_state::ObjectEntry)): the
/// script sound id, the frame it starts at, the slot of the rider's handle table, the custom
/// tag (loaded data, its first byte is the volume) and the next node.
#[derive(Clone, Copy)]
struct Sound {
    id: u32,
    frame: i32,
    slot: u32,
    custom: u32,
    next: u32,
}

/// One read of the sound node at `node`.
fn sound(c: &mut Cpu, node: u32) -> Sound {
    read_object_entry(c, node, |e| Sound {
        id: e.object_id as u32,
        frame: e.script_start_frame,
        slot: e.track_index as u32,
        custom: e.custom,
        next: e.next,
    })
}

/// `*(*(bm + array) + slot * 4) = value` with `slot = *(bm + 0x1f4)`: one per-slot array of the
/// bank manager `bm`.
fn put_slot(c: &mut Cpu, bm: u32, array: fn(&SsxAudio) -> u32, value: u32) {
    let slot = slot_of(c, bm);
    let base = bm_read(c, bm, array);
    wr32(c, base.wrapping_add(slot << 2), value);
}

/// `*(*(bm + 0x1d8 + 0x70) + slot * 16 + field) = value`: a field of the slot's delay record.
fn put_delay(c: &mut Cpu, bm: u32, field: u32, value: u32) {
    let slot = slot_of(c, bm);
    let base = bm_read(c, bm, |a| a.opts_delay);
    wr32(c, base.wrapping_add(slot << 4).wrapping_add(field), value);
}

/// The bank monitor of the audio system `snd` (`**(snd + 0x118) + 0x1d8`).
fn monitor(c: &mut Cpu, snd: u32) -> u32 {
    let cell = vbase(c, snd.wrapping_add(SND_MONITOR_REF));
    vbase(c, cell).wrapping_add(BM_MONITOR)
}

/// Push a fresh play slot on the bank manager `bm` (the inlined `OPTS_Open`): the slot index goes up
/// by one, its option record is the default one and every per-slot array gets the defaults of a
/// scripted sound (no position, delay 100/90/50, volume map 127, close on end). `bm` is the
/// audio system's own bank manager (`*snd`).
fn push_play_slot(c: &mut Cpu, bm: u32) -> R<()> {
    let slot = slot_of(c, bm).wrapping_add(1);
    set_slot(c, bm, slot);
    let slot = slot_of(c, bm);
    let opts = bm_read(c, bm, |a| a.opts_current);
    let record = slot.wrapping_mul(OPTS_SIZE).wrapping_add(opts);
    // The record is the 24-byte default (three unaligned doublewords, loaded before they are
    // stored).
    let src = bm.wrapping_add(BM_DEFAULT_OPTS);
    let words = [
        Addr(src).read_u64_unaligned(c),
        Addr(src.wrapping_add(8)).read_u64_unaligned(c),
        Addr(src.wrapping_add(16)).read_u64_unaligned(c),
    ];
    for (k, w) in words.into_iter().enumerate() {
        Addr(record.wrapping_add(8 * k as u32)).write_u64_unaligned(c, w);
    }
    let slot = slot_of(c, bm);
    set_position(c, bm, slot, 0);
    put_slot(c, bm, |a| a.opts_pos_static, 0);
    // The base volume starts as the record's volume byte (sign-extended).
    let slot = slot_of(c, bm);
    let slot2 = slot_of(c, bm);
    let opts = bm_read(c, bm, |a| a.opts_current);
    let base = bm_read(c, bm, |a| a.opts_base_vol);
    let vol = c.lb(slot2.wrapping_mul(OPTS_SIZE).wrapping_add(opts)) as u32;
    wr32(c, (slot << 2).wrapping_add(base), vol);
    put_slot(c, bm, |a| a.opts_vol_control, 0);
    let slot = slot_of(c, bm);
    let callbacks = bm.wrapping_add(BM_CALLBACKS).wrapping_add(slot << 3);
    c.lend_at(&[callbacks], |c| {
        ssx3_game_libc::mem::call_memset(c, callbacks, 0, 8)
    })?;
    put_slot(c, bm, |a| a.opts_ptr, 0);
    put_slot(c, bm, |a| a.opts_viewport, 0);
    put_slot(c, bm, |a| a.opts_vanish, 0);
    put_slot(c, bm, |a| a.opts_radius, 0);
    put_delay(c, bm, 4, 0);
    put_delay(c, bm, 0, DELAY_TIME);
    put_delay(c, bm, 8, DELAY_FEEDBACK);
    put_delay(c, bm, 0xc, DELAY_LEVEL);
    put_slot(c, bm, |a| a.opts_external_vol, 0);
    put_slot(c, bm, |a| a.opts_two_player_pan, 0);
    put_slot(c, bm, |a| a.opts_two_player_side, 0);
    put_slot(c, bm, |a| a.opts_map_to_max_vol, MAP_TO_MAX_VOL);
    put_slot(c, bm, |a| a.opts_close_on_end, 1);
    Ok(())
}

/// Store a sound handle in the rider's table. A node slot past the table (never in the game's
/// scripts) wrote past it in the old body, into the fields after it: reproduced raw.
fn set_sound_handle(c: &mut Cpu, rider: u32, slot: u32, handle: u32) {
    if slot < 4 {
        with_rider(c, rider, |r| r.sound_handles[slot as usize] = handle as i32);
    } else {
        c.release_object(rider);
        let at = rider.wrapping_add(0xb08).wrapping_add(slot << 2);
        wr32(c, at, handle);
    }
}

/// `void Rider_UpdateScriptSounds(Rider* rider, ScriptEvent* ev, float when, int flags)`
/// (0x125448; the adapter takes `when` from `f12`, `flags` from `a2`): forget the rider's sound
/// handles whose bank instance is gone; with `flags & 1` start each of the event's sounds that is
/// due at `when` (push a fresh play slot with the defaults, the sound's type and index, its volume
/// clamped to 0..127, the master gain, the rider's position and its listener; play it and keep the
/// handle in the node's slot) and stop there; else with `flags & 2` stop every handle whose slot the
/// event does not list.
pub fn rider_update_script_sounds(
    c: &mut Cpu,
    rider: u32,
    ev: u32,
    flags: u32,
    when: FpuF32,
) -> R<()> {
    let snd = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;

    // Forget handles whose bank instance is gone.
    for i in 0..4u32 {
        let handle = read_rider(c, rider, |r| r.sound_handles[i as usize]) as u32;
        if (handle as i32) >= 0 {
            let bank = monitor(c, snd);
            let found = gcall(c, FIND_INSTANCE, [bank, handle, 1])?;
            if found == 0 {
                with_rider(c, rider, |r| r.sound_handles[i as usize] = -1);
            }
        }
    }

    if flags & 1 != 0 {
        // Key event: start the sounds due at `when`.
        let mut node = rd32(c, ev.wrapping_add(EV_SOUNDS));
        if node == 0 {
            return Ok(());
        }
        let position = rider.wrapping_add(R_POSITION);
        return lend(c, 0x10, |c, buf| {
            // The two result words of the sound lookup: the game sound index and the type.
            let (index_out, type_out) = (buf, buf.wrapping_add(4));
            loop {
                let s = sound(c, node);
                if !FpuF32::from_i32(s.frame).eq_s(when) {
                    return Ok(());
                }
                wr32(c, index_out, 0);
                wr32(c, type_out, 0);
                let sound_id = s.id;
                gcall(
                    c,
                    SOUND_BANK_ENTRY,
                    [
                        rider.wrapping_add(R_SCRIPT_OBJ),
                        sound_id,
                        index_out,
                        type_out,
                    ],
                )?;
                let bm = vbase(c, snd.wrapping_add(SND_BANK_MAN));
                let sound_type = rd32(c, type_out);
                let game_index = rd32(c, index_out);
                push_play_slot(c, bm)?;

                // The slot's sound type and game sound index.
                let bm = vbase(c, snd.wrapping_add(SND_BANK_MAN));
                let types = read_audio(c, snd, |a| a.bank_sys_bank);
                let slot = slot_of(c, bm);
                wr32(c, (slot << 2).wrapping_add(types), sound_type);
                let bm = vbase(c, snd.wrapping_add(SND_BANK_MAN));
                let indices = read_audio(c, snd, |a| a.bank_sys_patch);
                let slot = slot_of(c, bm);
                wr32(c, (slot << 2).wrapping_add(indices), game_index);

                // The volume: the node's byte is the base volume, the option record gets it
                // clamped to 0..127.
                let cell = vbase(c, snd.wrapping_add(SND_MONITOR_REF));
                let custom = s.custom;
                let bm = vbase(c, cell);
                let volume = c.lb(custom) as u32;
                let slot = slot_of(c, bm);
                let base = bm_read(c, bm, |a| a.opts_base_vol);
                wr32(c, (slot << 2).wrapping_add(base), volume);
                let slot = slot_of(c, bm);
                let current = slot_of(c, bm);
                let base = bm_read(c, bm, |a| a.opts_base_vol);
                let opts = bm_read(c, bm, |a| a.opts_current);
                let base_volume = rd32(c, (current << 2).wrapping_add(base)) as i32;
                let record = slot.wrapping_mul(OPTS_SIZE).wrapping_add(opts);
                let clamped = if base_volume >= 127 {
                    0x7f
                } else if base_volume < 0 {
                    0
                } else {
                    base_volume as u8
                };
                c.sb(record, clamped as u64);

                // The master gain, the rider's position and its listener.
                let cell = vbase(c, snd.wrapping_add(SND_MONITOR_REF));
                let gain = gcall(c, GET_GAIN_PTR, [snd, VOLUME_CLASS, 0])?;
                let bm = vbase(c, cell);
                let slot = slot_of(c, bm);
                let controls = bm_read(c, bm, |a| a.opts_vol_control);
                wr32(c, (slot << 2).wrapping_add(controls), gain);
                let cell = vbase(c, snd.wrapping_add(SND_MONITOR_REF));
                let bm = vbase(c, cell);
                let slot = slot_of(c, bm);
                set_position(c, bm, slot, position);
                let cell = vbase(c, snd.wrapping_add(SND_MONITOR_REF));
                let listener = gcall(c, GET_LISTENER_INDEX, [snd, rider])?;
                let bm = vbase(c, cell);
                let slot = slot_of(c, bm);
                let viewports = bm_read(c, bm, |a| a.opts_viewport);
                wr32(c, (slot << 2).wrapping_add(viewports), listener);

                // Play it and keep the handle.
                let handle = gcall(c, PLAY_PUSHED, [snd])?;
                set_sound_handle(c, rider, s.slot, handle);
                node = s.next;
                if node == 0 {
                    return Ok(());
                }
            }
        });
    }

    if flags & 2 != 0 {
        // End of the sequence: stop the handles of the slots the event does not list.
        let mut keep = [true; 4];
        let mut node = rd32(c, ev.wrapping_add(EV_SOUNDS));
        while node != 0 {
            let s = sound(c, node);
            if let Some(k) = keep.get_mut(s.slot as usize) {
                *k = false;
            }
            node = s.next;
        }
        for (i, kept) in keep.into_iter().enumerate() {
            if !kept {
                continue;
            }
            let handle = read_rider(c, rider, |r| r.sound_handles[i]) as u32;
            if (handle as i32) >= 0 {
                let bank = monitor(c, snd);
                // The fade-out time argument is 0.0.
                c.f[12] = 0;
                gcall(c, STOP_HANDLE, [bank, handle, 1])?;
                with_rider(c, rider, |r| r.sound_handles[i] = -1);
            }
        }
    }
    Ok(())
}

fn a_rider_update_script_sounds(c: &mut Cpu) {
    adapt(c, e_rider_update_script_sounds)
}

fn e_rider_update_script_sounds(c: &mut Cpu, a: &Args) -> Done {
    let when = a.f(0);
    rider_update_script_sounds(c, a.w(0), a.w(1), a.w(2), when)?;
    Ok(Out::VOID)
}

// --- Rider_GetEquippedBolts. -------------------------------------------------------------------

/// The profile's map from a bolt's item index (`+4` of the bolt entry, a halfword) to a slot
/// index (the pointer at `+0x288` to the "Profile Bolts Map", typed state read through
/// `ssx3_game_base::profile_bolts::bolt_slot`), and the 4-byte slots from `+0x290` whose flags
/// halfword (`+2`) has bit `0x10` when the item is equipped.
const PROFILE_MAP: u32 = 0x288;
const PROFILE_SLOTS: u32 = 0x290;
const BOLT_ITEM: u32 = 0x4;
const SLOT_FLAGS: u32 = 0x2;
const SLOT_EQUIPPED: u32 = 0x10;

/// `int Rider_GetEquippedBolts(Rider* rider, BoltDef** list)` (0x11bbe8): fill `list` with the
/// bolt entries (0x38 bytes) of the rider's character that count as equipped: all of the cheat
/// character's if the rider has one, else those whose profile slot has the flag `0x10` (an
/// entry whose map value is negative reads its flags at address 2, as the old code did).
/// Returns the count.
pub fn rider_get_equipped_bolts(c: &mut Cpu, rider: u32, list: u32) -> R<u32> {
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let interface = gcall(c, BE_GET_INTERFACE, [be, 9])?;
    let ai_index = read_rider(c, rider, |r| r.ai_index) as u32;
    let character = ssx3_game_be::player_slots::call_rider_character(c, ai_index)?;
    let ai_index = read_rider(c, rider, |r| r.ai_index) as u32;
    let cheat = ssx3_game_be::belibrary_2::call_be_get_rider_alt_character(c, ai_index)?;
    let db = gcall(c, GET_BOLT_DB, NO_ARGS)?;
    let mut n: u32 = 0;
    if cheat != 0 {
        // The cheat character: all of its bolts.
        let first = ssx3_game_visualfx::lensfx::call_bolts_get_char_bolts(c, db, cheat)?;
        let count = ssx3_game_be::belibrary_2::call_bolts_get_char_bolt_count(c, db, cheat)? as i32;
        if count <= 0 {
            return Ok(0);
        }
        for i in 0..count as u32 {
            wr32(
                c,
                list.wrapping_add(4 * i),
                first.wrapping_add(BOLT_SIZE * i),
            );
            n += 1;
        }
        return Ok(n);
    }
    // Everyone else: the bolts the profile has equipped.
    let ai_index = read_rider(c, rider, |r| r.ai_index) as u32;
    let profile =
        ssx3_game_be::belibrary::call_beb_bolt_int_get_rider_profile_data(c, interface, ai_index)?;
    let count = ssx3_game_be::belibrary_2::call_bolts_get_char_bolt_count(c, db, character)? as i32;
    let first = ssx3_game_visualfx::lensfx::call_bolts_get_char_bolts(c, db, character)?;
    if count <= 0 {
        return Ok(0);
    }
    for i in 0..count as u32 {
        let entry = first.wrapping_add(BOLT_SIZE * i);
        let item = c.lh(entry.wrapping_add(BOLT_ITEM)) as u32;
        let map = rd32(c, profile.wrapping_add(PROFILE_MAP));
        let slot = bolt_slot(c, map, item);
        let slot_at = if slot < 0 {
            0
        } else {
            profile
                .wrapping_add(PROFILE_SLOTS)
                .wrapping_add((slot as u32) << 2)
        };
        let flags = c.lhu(slot_at.wrapping_add(SLOT_FLAGS)) as u32;
        if flags & SLOT_EQUIPPED != 0 {
            wr32(c, list.wrapping_add(4 * n), entry);
            n += 1;
        }
    }
    Ok(n)
}

fn a_rider_get_equipped_bolts(c: &mut Cpu) {
    adapt(c, e_rider_get_equipped_bolts)
}

fn e_rider_get_equipped_bolts(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_get_equipped_bolts(c, a.w(0), a.w(1))?))
}

// --- Rider_LoadBoltModels. ---------------------------------------------------------------------

/// `void Rider_LoadBoltModels(Rider* rider, void* mdfData)` (0x11c138): open the MDF archive on
/// `mdfData`; for each equipped bolt (a list of at most 52) and each of its four model part
/// names, look the part up in the archive and add it as LOD `j` to the rider's anim model; close
/// the archive.
pub fn rider_load_bolt_models(c: &mut Cpu, rider: u32, mdf_data: u32) -> R<()> {
    // The 16-byte archive and the 52-entry list after it.
    lend(c, 0xe0, |c, buf| {
        let archive = buf;
        let list = buf.wrapping_add(0x10);
        ssx3_game_animation::animsequencer::call_mdf_file_ctor(c, archive)?;
        ssx3_game_animation::animsequencer::call_mdf_file_set_data(c, archive, mdf_data)?;
        let count = call_rider_get_equipped_bolts(c, rider, list)? as i32;
        if count > 0 {
            for i in 0..count as u32 {
                let bolt = rd32(c, list.wrapping_add(4 * i));
                for j in 0..4u32 {
                    let name = rd32(c, bolt.wrapping_add(BOLT_LOD_NAMES + 4 * j));
                    if name != 0 {
                        let part =
                            ssx3_game_animation::animsequencer::call_mdf_file_create_model_by_name(
                                c, archive, name,
                            )?;
                        if part != 0 {
                            let model = read_rider(c, rider, |r| r.anim_model);
                            ssx3_game_animation::animmodel::call_load_variant(
                                c, model, j, part, 0,
                            )?;
                        }
                    }
                }
            }
        }
        ssx3_game_animation::animsequencer::call_mdf_file_dtor(c, archive, 2)?;
        Ok(())
    })
}

fn a_rider_load_bolt_models(c: &mut Cpu) {
    adapt(c, e_rider_load_bolt_models)
}

fn e_rider_load_bolt_models(c: &mut Cpu, a: &Args) -> Done {
    rider_load_bolt_models(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_GetEquippedBolts called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_equipped_bolts(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011bbe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_equipped_bolts)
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
        let r = rider_get_equipped_bolts(c, x0, x1);
        done_word(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_LoadBoltModels called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_load_bolt_models(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011c138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_load_bolt_models)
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
        let r = rider_load_bolt_models(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateScriptSounds called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_script_sounds(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00125448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_script_sounds)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let when = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_update_script_sounds(c, x0, x1, x2, when);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_5448,
        a_rider_update_script_sounds,
        "Rider_UpdateScriptSounds",
    ),
    (
        0x0011_bbe8,
        a_rider_get_equipped_bolts,
        "Rider_GetEquippedBolts",
    ),
    (
        0x0011_c138,
        a_rider_load_bolt_models,
        "Rider_LoadBoltModels",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x64b0;
    const MAGIC: u32 = 0x5e07_004b;

    // Fixture data lives in `DATA+0x10000..0x40000`.

    // --- Rider_GetEquippedBolts and Rider_LoadBoltModels. ---
    const RIDER: u32 = DATA + 0x10100;
    const LIST: u32 = DATA + 0x10200;
    /// Where the wrappers store the answer (`v0`) of a function that returns a value.
    const RET: u32 = DATA + 0x10040;
    /// The fakes' answers: per rider index (`& 7`) the character and the cheat character, per
    /// character (`& 7`) the bolt count.
    const FX: u32 = DATA + 0x11000;
    const FX_CHAR: u32 = FX;
    const FX_CHEAT: u32 = FX + 0x20;
    const FX_COUNT: u32 = FX + 0x40;
    const BE: u32 = DATA + 0x11f00;
    const IFACE: u32 = DATA + 0x11f10;
    const DB: u32 = DATA + 0x11f20;
    /// Eight profiles of 0x400 bytes (map pointer at `+0x288`, slots from `+0x290`), the maps of
    /// 0x40 bytes each, and the bolt entries of 0x100 bytes per character.
    const PROFILE: u32 = DATA + 0x12000;
    const KEYS: u32 = DATA + 0x14000;
    const BOLTS: u32 = DATA + 0x15000;
    /// `Rider_LoadBoltModels`: the count the fake of `Rider_GetEquippedBolts` answers, the entries
    /// it lists (0x40 bytes each, the names at `+0x18`), the model and the MDF data.
    const FX_LB_COUNT: u32 = DATA + 0x11100;
    const ENTRIES: u32 = DATA + 0x18000;
    const MODEL: u32 = DATA + 0x19000;
    const MDF: u32 = DATA + 0x19100;

    // --- Rider_UpdateScriptSounds. ---
    /// A sound node's offsets (`tSound`, an `ObjectEntry`).
    const SN_ID: u32 = 0x0;
    const SN_FRAME: u32 = 0x4;
    const SN_SLOT: u32 = 0xc;
    const SN_CUSTOM: u32 = 0x1c;
    const SN_NEXT: u32 = 0x20;
    const SND: u32 = DATA + 0x20000;
    /// The bank manager behind `*snd`, and the one behind `**(snd + 0x118)` (the same in most
    /// fixtures); each with its pool of arrays.
    const TRACK_A: u32 = DATA + 0x21000;
    const TRACK_B: u32 = DATA + 0x23000;
    const POOL_A: u32 = DATA + 0x25000;
    const POOL_B: u32 = DATA + 0x27000;
    const CELL: u32 = DATA + 0x20100;
    const BANK_ARR: u32 = DATA + 0x20200;
    const INDEX_ARR: u32 = DATA + 0x20300;
    const SRIDER: u32 = DATA + 0x29000;
    const EVENT: u32 = DATA + 0x29800;
    const NODES: u32 = DATA + 0x2a000;
    const VOLS: u32 = DATA + 0x2a800;
    /// The answers of the fakes: which handles `FindInstance` finds (a bit mask by handle & 31)
    /// and the counter of pushed sounds played (the handle answered).
    const FX_ALIVE: u32 = DATA + 0x2b000;
    const FX_PLAYED: u32 = DATA + 0x2b004;

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    // The fakes answer from their real arguments only (a wrong argument gives a different
    // answer, which the data flowing on exposes); the oracle compares every call's `a0`..`a3`
    // and `f12`.
    gated_fakes! {
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            BE
        }
        fake_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            if a0 == BE && a1 == 9 { IFACE } else { 0xbad0_0001 }
        }
        fake_char s01 OVERRIDE_0014A080 f_0014a080__generated |c| {
            let a0 = reg32(c, A0);
            c.bus.read32(FX_CHAR + 4 * (a0 & 7))
        }
        fake_cheat s01 OVERRIDE_0014A0B0 f_0014a0b0__generated |c| {
            let a0 = reg32(c, A0);
            c.bus.read32(FX_CHEAT + 4 * (a0 & 7))
        }
        fake_db s01 OVERRIDE_0014BDB8 f_0014bdb8__generated |c| {
            DB
        }
        fake_char_bolts s01 OVERRIDE_0014D998 f_0014d998__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            if a0 == DB { BOLTS + 0x100 * (a1 & 7) } else { 0xbad0_0002 }
        }
        fake_num_bolts s01 OVERRIDE_0014D988 f_0014d988__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            if a0 == DB { c.bus.read32(FX_COUNT + 4 * (a1 & 7)) } else { 0xbad0_0003 }
        }
        fake_profile s01 OVERRIDE_0014AD50 f_0014ad50__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            if a0 == IFACE { PROFILE + 0x400 * (a1 & 7) } else { 0xbad0_0004 }
        }
        // `Rider_LoadBoltModels`' callees: the equipped list (written through `a1`), the MDF
        // archive and the part lookup (a part for names with bit 4 set, none otherwise).
        fake_equipped s00 OVERRIDE_0011BBE8 f_0011bbe8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            if a0 != RIDER { 0xbad0_0006 } else {
                let n = c.bus.read32(FX_LB_COUNT);
                for k in 0..(n as i32).clamp(0, 52) as u32 {
                    c.bus.write32(a1 + 4 * k, ENTRIES + 0x40 * k);
                }
                n
            }
        }
        fake_mdf_ctor s10 OVERRIDE_00314978 f_00314978__generated |c| {
            0
        }
        fake_mdf_set s10 OVERRIDE_00314A18 f_00314a18__generated |c| {
            0
        }
        fake_mdf_part s10 OVERRIDE_00314C00 f_00314c00__generated |c| {
            let a1 = reg32(c, A1);
            if a1 & 0x10 != 0 { 0x0070_0000 + (a1 & 0xff) } else { 0 }
        }
        fake_add_lod s10 OVERRIDE_0030D8B8 f_0030d8b8__generated |c| {
            0
        }
        fake_mdf_dtor s10 OVERRIDE_00314988 f_00314988__generated |c| {
            0
        }
        // `Rider_UpdateScriptSounds`' callees.
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            SND
        }
        fake_find s08 OVERRIDE_002AD550 f_002ad550__generated |c| {
            let handle = reg32(c, A1);
            let alive = c.bus.read32(FX_ALIVE);
            (alive >> (handle & 31)) & 1
        }
        fake_stop s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| {
            0
        }
        fake_sound_entry s07 OVERRIDE_00280548 f_00280548__generated |c| {
            let (a1, a2, a3) = (reg32(c, A1), reg32(c, A2), reg32(c, A3));
            c.bus.write32(a2, a1.wrapping_mul(3).wrapping_add(7));
            c.bus.write32(a3, a1.wrapping_mul(5).wrapping_add(1));
            0
        }
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let (a0, a2) = (reg32(c, A0), reg32(c, A2));
            for k in 0..a2 {
                c.bus.write8(a0 + k, 0);
            }
            a0
        }
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let (a1, a2) = (reg32(c, A1), reg32(c, A2));
            0x0090_0000 + a1 * 0x10 + a2
        }
        fake_listener s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            if a0 == SND { (a1 >> 4) & 0xffff } else { 0xbad0_0005 }
        }
        fake_play s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let n = c.bus.read32(FX_PLAYED);
            c.bus.write32(FX_PLAYED, n + 1);
            0x30 + n
        }
    }

    fn zero_stack(c: &mut Cpu) {
        for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
            c.bus.write32(a, 0);
        }
    }

    // --- Rider_GetEquippedBolts ---

    fn new_geb(c: &mut Cpu) {
        a_rider_get_equipped_bolts(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RET, v);
    }

    fn setup_geb(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_004b_0000 ^ 0x11bbe8, 0);
        arm(c);
        zero_stack(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.pc = 0x0011_bbe8;
        c.g[A0][0] = sx(RIDER);
        c.g[A1][0] = sx(LIST);
        // The list is stale: only what the function writes may change.
        fill(c, &mut r, LIST, 0x10);
        c.bus.write32(RIDER + R_AI_INDEX, r.next_u32());
        let cheat_mode = seed % 3 == 0;
        for k in 0..8u32 {
            c.bus.write32(FX_CHAR + 4 * k, r.next_u32());
            let cheat = if cheat_mode && r.next_u32() % 5 != 0 {
                1 + r.next_u32() % 6
            } else {
                0
            };
            c.bus.write32(FX_CHEAT + 4 * k, cheat);
            let count = match r.next_u32() % 8 {
                0 => 0,
                1 => u32::MAX,
                n => 1 + n % 4,
            };
            c.bus.write32(FX_COUNT + 4 * k, count);
        }
        for p in 0..8u32 {
            let base = PROFILE + 0x400 * p;
            c.bus.write32(base + PROFILE_MAP, KEYS + 0x40 * p);
            for k in 0..6u32 {
                let slot = match r.next_u32() % 5 {
                    0 => 0xffff,
                    n => n - 1,
                };
                c.bus.write16(KEYS + 0x40 * p + 2 * k, slot as u16);
            }
            for s in 0..4u32 {
                c.bus.write32(base + PROFILE_SLOTS + 4 * s, r.next_u32());
                let mask: u16 = if r.next_u32() % 2 == 0 { 0x10 } else { 0xffff };
                let flags = r.next_u32() as u16 & mask;
                c.bus.write16(base + PROFILE_SLOTS + 4 * s + 2, flags);
            }
        }
        for k in 0..8u32 {
            for i in 0..4u32 {
                let item = match r.next_u32() % 8 {
                    0 => 0xffff,
                    n => n % 6,
                };
                c.bus
                    .write16(BOLTS + 0x100 * k + BOLT_SIZE * i + BOLT_ITEM, item as u16);
            }
        }
        // Half of the seeds read the eight profiles' maps from live typed maps (32 slots each;
        // item -1 reads the last halfword of the previous profile's map, or the guest halfword
        // before the first).
        if (seed / 3) % 2 == 1 {
            for p in 0..8u32 {
                c.note_block(KEYS + 0x40 * p, 0x40);
                adopt_profile_bolts_map(c, KEYS + 0x40 * p);
            }
        }
    }

    /// `Rider_GetEquippedBolts`, the answer stored in RAM. By seed: the cheat character (a third
    /// of the seeds; its count 0, -1 or 1..4: the `count <= 0` return and the copy loop) and the
    /// profile path (count 0 or -1, which returns at once, and 1..4 entries whose item maps to a
    /// slot of the profile or to -1, which reads the flags at address 2, the flags having bit
    /// 0x10 in half the slots or random bits); the AI index, character, cheat and count answers
    /// by index, so an argument swapped between the character and the cheat id, or a stale
    /// register, changes the data; the list pre-filled with random words; the profiles' maps
    /// typed (half of the seeds) or guest halfwords. Not reachable: none (a callee unwinding is
    /// covered by the machine's unwind index).
    #[test]
    fn rider_get_equipped_bolts_boundary() {
        fakes::boundary_mapped(new_geb, 700, &setup_geb, fakes::kernel_map, &[]);
    }

    // --- Rider_LoadBoltModels ---

    fn new_lbm(c: &mut Cpu) {
        a_rider_load_bolt_models(c);
    }

    fn setup_lbm(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_004b_0000 ^ 0x11c138, 0);
        arm(c);
        zero_stack(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.pc = 0x0011_c138;
        c.g[A0][0] = sx(RIDER);
        c.g[A1][0] = sx(MDF);
        c.bus.write32(RIDER + R_MODEL, MODEL);
        let n = match seed % 6 {
            0 => 0,
            1 => u32::MAX,
            2 => 1,
            k => k,
        };
        c.bus.write32(FX_LB_COUNT, n);
        for k in 0..8u32 {
            for j in 0..4u32 {
                let name = match r.next_u32() % 3 {
                    0 => 0,
                    _ => 0x0060_0000 + (r.next_u32() & 0xff),
                };
                c.bus
                    .write32(ENTRIES + 0x40 * k + BOLT_LOD_NAMES + 4 * j, name);
            }
        }
    }

    /// `Rider_LoadBoltModels`. By seed: the equipped count 0, -1, 1, 3, 4 and 5 (the empty list
    /// still opens and closes the archive); entries whose four names are each absent, a name the
    /// archive has (bit 4 set: the part is added at that LOD) or one it has not. The archive and
    /// the list are stack buffers (compared as stack pointers); the equipped list is written by
    /// the fake of `Rider_GetEquippedBolts` through the list pointer, so a mis-sized or
    /// misplaced list shows in the names looked up. Not reachable: none.
    #[test]
    fn rider_load_bolt_models_boundary() {
        fakes::boundary_mapped(new_lbm, 600, &setup_lbm, fakes::kernel_map, &[]);
    }

    // --- Rider_UpdateScriptSounds ---

    fn new_uss(c: &mut Cpu) {
        a_rider_update_script_sounds(c);
    }

    /// One bank manager: the slot index and the pointers into a pool of arrays (0x100 bytes
    /// apart; `unaligned` moves the option records off a doubleword boundary).
    fn setup_track(c: &mut Cpu, track: u32, pool: u32, slot: u32, unaligned: u32) {
        c.bus.write32(track + BM_SLOT, slot);
        c.bus.write32(track + BM_OPTS, pool + 0x1400 + unaligned);
        for (k, f) in [
            BM_ARR_34,
            BM_BASE_VOL,
            BM_VOL_CONTROL,
            BM_ARR_60,
            BM_VIEWPORT,
            BM_ARR_68,
            BM_ARR_6C,
            BM_DELAY,
            BM_ARR_74,
            BM_ARR_78,
            BM_ARR_7C,
            BM_ARR_80,
            BM_ARR_84,
        ]
        .into_iter()
        .enumerate()
        {
            c.bus.write32(track + f, pool + 0x100 * k as u32 + 0x100);
        }
    }

    fn setup_uss(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, 0x5e07_004b_0000 ^ 0x125448, 0);
        arm(c);
        zero_stack(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.pc = 0x0012_5448;
        let split = seed % 4 == 3;
        let slot = (seed % 2).wrapping_sub(1);
        let unaligned = if seed % 5 < 2 { 4 } else { 0 };
        c.bus.write32(SND + SND_BANK_MAN, TRACK_A);
        c.bus.write32(SND + SND_TYPES, BANK_ARR);
        c.bus.write32(SND + SND_INDICES, INDEX_ARR);
        c.bus.write32(SND + SND_MONITOR_REF, CELL);
        c.bus.write32(CELL, if split { TRACK_B } else { TRACK_A });
        setup_track(c, TRACK_A, POOL_A, slot, unaligned);
        fill(c, &mut r, TRACK_A + BM_DEFAULT_OPTS, 6);
        if split {
            setup_track(c, TRACK_B, POOL_B, slot, unaligned);
        }
        // The pools hold stale words.
        fill(c, &mut r, POOL_A, 0x600);
        fill(c, &mut r, POOL_B, 0x600);
        // The rider's handles: none, small (alive or not by the mask) or negative but not -1.
        for i in 0..4 {
            let id = match r.next_u32() % 4 {
                0 => u32::MAX,
                1 => 0x8000_0000 | r.next_u32() % 100,
                _ => r.next_u32() % 100,
            };
            c.bus.write32(SRIDER + R_SCRIPT_SOUND_IDS + 4 * i, id);
        }
        let alive = if r.next_u32() % 3 == 0 {
            0
        } else {
            r.next_u32()
        };
        c.bus.write32(FX_ALIVE, alive);
        c.bus.write32(FX_PLAYED, 0);
        // The event: up to three sounds, all due at `when` (an integer-valued float, or off by
        // one in the last, or a fractional `when` that nothing equals).
        let when = (r.next_u32() % 50) as i32;
        let frac = seed % 11 == 5;
        let when_bits = if frac {
            (when as f32 + 0.5).to_bits()
        } else {
            (when as f32).to_bits()
        };
        c.f[12] = when_bits;
        let n = match seed % 13 {
            0 => 0,
            k => (k / 2) % 4,
        };
        let mut next = 0u32;
        for k in (0..n).rev() {
            let e = NODES + 0x40 * k;
            c.bus.write32(e + SN_ID, r.next_u32() % 64);
            let late = k + 1 == n && r.next_u32() % 4 == 0;
            c.bus.write32(e + SN_FRAME, (when + late as i32) as u32);
            c.bus.write32(e + SN_SLOT, r.next_u32() % 4);
            let vol = [0xfbu8, 0, 50, 127, 126, 0x80, 1, 100][(r.next_u32() % 8) as usize];
            c.bus.write8(VOLS + k, vol);
            c.bus.write32(e + SN_CUSTOM, VOLS + k);
            c.bus.write32(e + SN_NEXT, next);
            next = e;
        }
        c.bus.write32(EVENT + EV_SOUNDS, next);
        // The sound nodes are typed InSeq heap objects on about half the seeds.
        if r.next_u32() % 2 == 0 {
            for k in 0..n {
                crate::difftest::adopt_stale::<ssx3_game_base::inseq_state::ObjectEntry>(
                    c,
                    NODES + 0x40 * k,
                );
            }
        }
        // The audio system's virtual-base words (`*snd`, `snd + 0x118` and the cell) are typed
        // `VbPtr`s on about half the seeds.
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [SND + SND_BANK_MAN, SND + SND_MONITOR_REF, CELL] {
                crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(c, at);
            }
        }
        c.g[A0][0] = sx(SRIDER);
        c.g[A1][0] = sx(EVENT);
        // Both passes, either, neither, and flag bits the function ignores.
        c.g[A2][0] = [0u64, 1, 2, 3, 4, 5, 6, 7][((seed / 3) % 8) as usize];
    }

    /// `Rider_UpdateScriptSounds`. By seed: `flags` 0..7 (start pass, stop pass, both, neither,
    /// and the ignored bit 4); the rider's four handles unset, negative but not -1 or alive/gone
    /// by a mask (the forget pass finds and keeps or clears them); the event with 0..3 sounds on
    /// slots 0..3 (duplicates included), the last one sometimes off by one frame (the start loop
    /// stops there) and a fractional `when` (the first node never matches), volumes below zero,
    /// zero, at the 126/127 clamp edge and above it as signed bytes; the play slot starting at -1
    /// or 0, one bank manager or two different ones for `*snd` and `**(snd+0x118)`, and option
    /// records on and off a doubleword boundary (the unaligned doubleword copy); stale pools
    /// and a stale stack. The sound lookup writes its two answers through the stack pointers
    /// (so a swapped pair shows in the type and index arrays), the pushed sound answers
    /// a running count. Not reachable: a slot of 4 or more in the stop pass (the old body wrote
    /// on its stack).
    #[test]
    fn rider_update_script_sounds_boundary() {
        fakes::boundary_mapped(new_uss, 1300, &setup_uss, fakes::kernel_map, &[]);
    }
}
