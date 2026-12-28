//! `soundsys_32` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-32`): the avalanche
//! update stub and sound callback, the two wipeout impact/slide voice triggers and
//! `SSXAudioSystem_RiderSay2082`.
//!
//! The audio system, monitor/queue, per-rider tables, root/owner objects and riders stay in guest
//! RAM at their addresses and layouts because other areas are still register-level; fields are
//! accessed through the named offsets below. Calls to other functions stay calls by address with
//! whole 64-bit arguments (same-unit typed functions included), but the avalanche callback asks
//! `soundsys_31` for the state of the avalanche. That callback keeps the original's stack depth
//! around its calls.
//!
//! Floats: the impact pitch goes through `FpuF32` (`min`, `* 5.0`, truncate toward zero, as the
//! FPU twin computes it); the slide "already playing" test and the 2082 progress gate use
//! `FpuF32`'s PS2 total order; raw bits are stored back with `bus.write32`.
//!
//! Not reproduced on purpose: cycle charges, saved registers and other stack frames, stale argument
//! registers of callees that do not read them, the `v0` leftovers of void functions, and FPU
//! register residue. Kernel services: none.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::guest_call;
use crate::ps2f::FpuF32;
use crate::sound_state::BankMonitorInstance;
use crate::soundsys_31::{
    CALC_AVALANCHE_VOLUME, GET_RACE_MAN, LISTENER_VT_SLOT_28, call_listener, update_avalanche_data,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MANAGER, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio, with_audio_base,
};
use ssx3_game_base::race::{Ai, read_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_SPEECH_VOLUME_ON: u32 = 0x0029_f0a0;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_RIDER: u32 = 0x0028_5d98;
const GET_RIDER_SPEECH_MASK: u32 = 0x0029_f330;
const FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
const GET_BE_LIBRARY: u32 = 0x0028_b1e8;
const GET_BE_INTERFACE: u32 = 0x0014_dd58;
const GET_TRACK_INFO: u32 = 0x0014_4bc0;
const TRACK_TO_CATEGORY: u32 = 0x002a_1e20;
const RIDER_GET_CHARACTER: u32 = 0x0012_3128;
const SPEECH_SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const SPCH_MAKE_ID: u32 = 0x003d_8008;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const MEMSET: u32 = 0x0041_6210;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `Rider`: the audio subobject stays in guest RAM (`+0x6c0`, the `cBeing` vtable).
const RIDER_AUDIO: u32 = 0x6c0;

/// The race's rider table (`race::Ai::riders`), for the index arithmetic of the old body.
const RACE_RIDERS: u32 = 0x28;

/// `SSXAudioSystem`: the bank manager's virtual-base word (`cBankSys::_vb$12cBankManager`, `+0`,
/// the monitored queue owner), bank/sample tables (`+4`/`+8`), the stream system's virtual-base
/// word (`cMusicSys::_vb$10cStreamSys`, `+0x118`, whose own first word names the bank manager),
/// speech subobject (`+0x5560`), per-rider last-amount float table (`+0x6080`). The
/// virtual-base words are read with `audio_vbase`/`vbase`.
#[cfg(test)]
const AUDIO_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const AUDIO_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const AUDIO_SND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;
const AUDIO_SPEECH: u32 = 0x5560;
const AUDIO_LAST_TABLE: u32 = 0x6080;

/// The push queue (`monitor + 0x1d8`): count (`monitor+0x1f4`), 24-byte template (`+0x1dc`),
/// inline handle array (`+0x1fc`), gains table (`monitor+0x214` == queue `+0x3c`), record array
/// (`queue + 0x20`) and per-entry parameter tables (`queue + 0x34/0x38/0x3c/0x60..0x84`).
const MON_PUSH_QUEUE: u32 = 0x1d8;
#[cfg(test)]
const MON_PUSH_COUNT: u32 = 0x1f4;
const MON_HANDLE_ARRAY: u32 = 0x1fc;
const MON_TEMPLATE: u32 = 0x1dc;
#[cfg(test)]
const Q_RECORDS: u32 = 0x20;
#[cfg(test)]
const Q_TABLE_34: u32 = 0x34;
#[cfg(test)]
const Q_TABLE_38: u32 = 0x38;
#[cfg(test)]
const Q_TABLE_3C: u32 = 0x3c;
const Q_SLOTS: u32 = 0x40;
#[cfg(test)]
const Q_TABLE_60: u32 = 0x60;
#[cfg(test)]
const Q_TABLE_64: u32 = 0x64;
#[cfg(test)]
const Q_TABLE_68: u32 = 0x68;
#[cfg(test)]
const Q_TABLE_6C: u32 = 0x6c;
#[cfg(test)]
const Q_TABLE_70: u32 = 0x70;
#[cfg(test)]
const Q_TABLE_74: u32 = 0x74;
#[cfg(test)]
const Q_TABLE_78: u32 = 0x78;
#[cfg(test)]
const Q_TABLE_7C: u32 = 0x7c;
#[cfg(test)]
const Q_TABLE_80: u32 = 0x80;
#[cfg(test)]
const Q_TABLE_84: u32 = 0x84;
const RECORD_SIZE: u32 = 24;

/// `gp`-relative floats/globals: listener radius and the speech post-hook pointer.
const GP_RADIUS: u32 = 0x5e8;
const GP_POST_HOOK: u32 = 0x173c;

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
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Call `target` with whole 64-bit register arguments (a0..a3, t0..t3; unspecified lanes zero),
/// returning the whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: &[u64]) -> R<u64> {
    for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
        c.g[r][0] = regs.get(i).copied().unwrap_or(0);
    }
    for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
        c.g[r][0] = regs.get(4 + i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The audio system around the bank manager at `man` (its play-option stack), read.
fn bm<T>(c: &mut Cpu, man: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, man, BANK_MANAGER, f)
}

/// The audio system around the bank manager at `man`, changed.
fn bm_mut<T>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, man, BANK_MANAGER, f)
}

/// `man->pushCount` (`opts_inst`).
fn push_count(c: &mut Cpu, man: u32) -> u32 {
    bm(c, man, |a| a.opts_inst as u32)
}

fn set_push_count(c: &mut Cpu, man: u32, count: u32) {
    bm_mut(c, man, |a| a.opts_inst = count as i32);
}

/// `last[view]` (`last_wipeout_recover_percent`, as float bits; a view past the two stays guest).
fn last_bits(c: &mut Cpu, sys: u32, view: u32) -> u32 {
    let typed = read_audio(c, sys, |a| {
        a.last_wipeout_recover_percent
            .get(view as usize)
            .map(|f| f.to_bits())
    });
    typed.unwrap_or_else(|| c.bus.read32(last_at(sys, view)))
}

fn set_last_bits(c: &mut Cpu, sys: u32, view: u32, bits: u32) {
    let typed = with_audio(c, sys, |a| {
        a.last_wipeout_recover_percent
            .get_mut(view as usize)
            .map(|f| *f = f32::from_bits(bits))
    });
    if typed.is_none() {
        c.bus.write32(last_at(sys, view), bits);
    }
}

fn last_at(sys: u32, view: u32) -> u32 {
    sys.wrapping_add(AUDIO_LAST_TABLE)
        .wrapping_add(view.wrapping_shl(2))
}

/// Copy the 24-byte voice template at `monitor + 0x1dc` to `record` with the old unaligned
/// `ldl`/`ldr` + `sdl`/`sdr` pairs.
fn copy_template(c: &mut Cpu, monitor: u32, record: u32) {
    for off in [0u32, 8, 0x10] {
        let w = Addr(monitor.wrapping_add(MON_TEMPLATE).wrapping_add(off)).read_u64_unaligned(c);
        Addr(record.wrapping_add(off)).write_u64_unaligned(c, w);
    }
}

/// `table[cursor] = value` (`cursor = monitor->pushCount` re-read each time) at `queue + field`,
/// with `cursor << shift + extra`.
fn store_indexed(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = push_count(c, monitor);
    let base = bm(c, monitor, field);
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// `mPosition[count] = value` (the inline handle array; a count past the four stays a guest write).
fn set_position(c: &mut Cpu, monitor: u32, count: u32, value: u32) {
    if (count as usize) < 4 {
        bm_mut(c, monitor, |a| a.opts_position[count as usize] = value);
    } else {
        let at = monitor
            .wrapping_add(MON_HANDLE_ARRAY)
            .wrapping_add(count.wrapping_shl(2));
        wr32(c, at, value);
    }
}

/// The wipeout voice push shared by impact and slide (after the count has been incremented and
/// the impact pitch computed): fill the pushed record and defaults, write the audio bank/sample
/// tables and owner queue priority, clamp the volume into the owner record, and answer the owner
/// queue's `+0x38` priority-table pointer (left in `a3` by the old body for the gain lookup).
fn push_voice_entry(c: &mut Cpu, sys: u32, monitor: u32, sound: u32) -> R<u32> {
    let queue = monitor.wrapping_add(MON_PUSH_QUEUE);
    let count = push_count(c, monitor);
    let records = bm(c, monitor, |a| a.opts_current);
    let record = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    copy_template(c, monitor, record);
    // handle[count] = 0
    let count = push_count(c, monitor);
    set_position(c, monitor, count, 0);
    // table_34[count] = 0
    store_indexed(c, monitor, |a| a.opts_pos_static, 2, 0, 0);
    // table_38[count] = sign-extended first template byte
    let count = push_count(c, monitor);
    let records = bm(c, monitor, |a| a.opts_current);
    let rec = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let byte = c.lb(rec);
    let table38 = bm(c, monitor, |a| a.opts_base_vol);
    let table38_addr = table38.wrapping_add(count.wrapping_shl(2));
    c.sw(table38_addr, byte);
    // table_3c[count] = 0
    store_indexed(c, monitor, |a| a.opts_vol_control, 2, 0, 0);
    // memset(&queue->slots[count], 0, 8)
    let count = push_count(c, monitor);
    let slot = queue
        .wrapping_add(Q_SLOTS)
        .wrapping_add(count.wrapping_shl(3));
    c.lend_at(&[slot], |c| {
        call_full(c, MEMSET, &[sx(slot), 0, 8, sx(table38_addr)])
    })?;
    // per-level defaults
    store_indexed(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    store_indexed(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    store_indexed(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    store_indexed(c, monitor, |a| a.opts_radius, 2, 0, 0);
    store_indexed(c, monitor, |a| a.opts_delay, 4, 4, 0);
    store_indexed(c, monitor, |a| a.opts_delay, 4, 0, 0x64);
    store_indexed(c, monitor, |a| a.opts_delay, 4, 8, 0x5a);
    store_indexed(c, monitor, |a| a.opts_delay, 4, 0xc, 0x32);
    store_indexed(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    store_indexed(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    store_indexed(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    store_indexed(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    store_indexed(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    // audio[1][count] = 0; audio[2][count] = sound
    let mon = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let bank = read_audio(c, sys, |a| a.bank_sys_bank);
    let count = push_count(c, mon);
    wr32(c, bank.wrapping_add(count.wrapping_shl(2)), 0);
    let mon = audio_vbase(c, sys, SsxAudio::BANK_SYS_VBASE);
    let sample = read_audio(c, sys, |a| a.bank_sys_patch);
    let count = push_count(c, mon);
    wr32(c, sample.wrapping_add(count.wrapping_shl(2)), sound);
    // owner queue priority[count] = 0x7f
    let root = audio_vbase(c, sys, SsxAudio::MUSIC_SYS_VBASE);
    let owner = vbase(c, root);
    let count_owner = push_count(c, owner);
    let table38_owner = bm(c, owner, |a| a.opts_base_vol);
    wr32(
        c,
        table38_owner.wrapping_add(count_owner.wrapping_shl(2)),
        0x7f,
    );
    // the old clamp: clamp priority[count] to 0..127 and write it into the record's first byte
    let count = push_count(c, owner);
    let count2 = push_count(c, owner);
    let table38 = bm(c, owner, |a| a.opts_base_vol);
    let records_owner = bm(c, owner, |a| a.opts_current);
    let word_addr = table38.wrapping_add(count2.wrapping_shl(2));
    let word = c.lw(word_addr) as i64;
    let record_owner = records_owner.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let volume = if word < 127 {
        if word < 0 {
            0u32
        } else {
            c.lbu(word_addr) as u32
        }
    } else {
        0x7f
    };
    c.sb(record_owner, volume as u64);
    Ok(table38)
}

/// The rider gate shared by the two wipeout triggers: `is_human` and `is_local` must both be
/// nonzero.
fn rider_ready(c: &mut Cpu, rider: u32) -> bool {
    read_rider(c, rider, |x| x.is_human != 0 && x.is_local != 0)
}

// --- SSXAudioSystem_AvalancheUpdateStub. -------------------------------------------------------

/// `void SSXAudioSystem_AvalancheUpdateStub(void)` (0x29e560): empty per-frame hook.
pub fn ssxaudio_avalanche_update_stub(_c: &mut Cpu) {}

// --- SSXAudioSystem_AvalancheSoundCallback. ----------------------------------------------------

/// `void SSXAudioSystem_AvalancheSoundCallback(SSXAudioSystem* self, BankMonitorInstance* inst)`
/// (0x29e4a0): sets the volume of the avalanche's sound from what the avalanche is like where the
/// rider it plays for is now, if that rider is still in the race.
pub fn ssxaudio_avalanche_sound_callback(c: &mut Cpu, this: u64, inst: u32) -> R<()> {
    let audio = this as u32;
    guest_call::with_stack(c, 0x70, |c| {
        let race = guest_call::call_words(c, GET_RACE_MAN, &[])? as u32;
        let riders = i64::from(c.read_object::<Ai, _>(race, |a| a.riders_allocated));
        let index = read_audio(c, audio, |a| a.avalanche_rider_index);
        if i64::from(index) >= riders {
            return Ok(());
        }
        let race = guest_call::call_words(c, GET_RACE_MAN, &[])? as u32;
        let index = read_audio(c, audio, |a| a.avalanche_rider_index) as u32;
        // `race + 0x28 + 4 * index`: rider -1 and riders 6 and 7 are the words next to the table.
        let off = RACE_RIDERS.wrapping_add(index << 2);
        let Some(rider) = c.read_object::<Ai, _>(race, |a| a.table_word(off)) else {
            (c.hooks.fatal)(
                c,
                0x0029_e4a0,
                "SSXAudioSystem_AvalancheSoundCallback: rider index outside the race's tables",
            );
            return Ok(());
        };
        let position = call_listener(c, rider, LISTENER_VT_SLOT_28)?;
        let data = update_avalanche_data(c, audio, position as u32);
        let volume = guest_call::call_words(c, CALC_AVALANCHE_VOLUME, &[this, sx(data)])?;
        c.with_view(inst, |i: &mut BankMonitorInstance| i.volume = volume as u32);
        Ok(())
    })
}

// --- SSXAudioSystem_PlayWipeoutImpactSfx. ------------------------------------------------------

/// `void SSXAudioSystem_PlayWipeoutImpactSfx(SSXAudioSystem* audio, Rider* rider, float amount)`
/// (0x29e590): outside replays, for a rider after a wipeout, push sound 0x5f on the new voice
/// level with a pitch `0x1000 + 0x50 * ((int)(min(amount, last[view]) * 5) & 0xffff)`, store the
/// clamped volume into the queue record, start the voice and remember `amount` in `last[view]`.
pub fn ssx_audio_system_play_wipeout_impact_sfx(
    c: &mut Cpu,
    sys: u64,
    rider: u64,
    amount: FpuF32,
) -> R<()> {
    let sys_lo = sys as u32;
    let rider_lo = rider as u32;
    let replay = call_full(c, IS_REPLAY_PLAYING, &[sys, rider])?;
    if replay != 0 {
        return Ok(());
    }
    if !rider_ready(c, rider_lo) {
        return Ok(());
    }
    let view = read_rider(c, rider_lo, |x| x.view_index as u32);
    let monitor = audio_vbase(c, sys_lo, SsxAudio::BANK_SYS_VBASE);
    let count = push_count(c, monitor);
    let last = FpuF32(last_bits(c, sys_lo, view));
    set_push_count(c, monitor, count.wrapping_add(1));
    let scaled = amount.min(last) * FpuF32(0x40a0_0000);
    let pitch = 0x1000u32.wrapping_add((scaled.to_i32() as u32).wrapping_mul(0x50)) & 0xffff;
    let table38 = push_voice_entry(c, sys_lo, monitor, 0x5f)?;
    let root = audio_vbase(c, sys_lo, SsxAudio::MUSIC_SYS_VBASE);
    let gain = call_full(c, GET_CHANNEL_GAIN_PTR, &[sys, 9, 0, sx(table38)])?;
    let owner = vbase(c, root);
    let count = push_count(c, owner);
    let gains = bm(c, owner, |a| a.opts_vol_control);
    c.sw(gains.wrapping_add(count.wrapping_shl(2)), gain);
    let root2 = audio_vbase(c, sys_lo, SsxAudio::MUSIC_SYS_VBASE);
    let owner2 = vbase(c, root2);
    let count2 = push_count(c, owner2);
    let records = bm(c, owner2, |a| a.opts_current);
    let rec = records.wrapping_add(count2.wrapping_mul(RECORD_SIZE));
    c.sh(rec.wrapping_add(0xc), pitch as u64);
    call_full(
        c,
        AUDIO_PLAY_PUSHED_SOUND,
        &[sys, sx(records), sx(owner), 0x18],
    )?;
    set_last_bits(c, sys_lo, view, amount.0);
    Ok(())
}

// --- SSXAudioSystem_PlayWipeoutSlideSfx. -------------------------------------------------------

/// `void SSXAudioSystem_PlayWipeoutSlideSfx(SSXAudioSystem* audio, Rider* rider)` (0x29e970):
/// outside replays, for a rider sliding after a wipeout whose `last[view]` is not 1.0 yet, push
/// sound 0x60, store the clamped volume, start the voice and set `last[view] = 1.0`.
pub fn ssx_audio_system_play_wipeout_slide_sfx(c: &mut Cpu, sys: u64, rider: u64) -> R<()> {
    let sys_lo = sys as u32;
    let rider_lo = rider as u32;
    let replay = call_full(c, IS_REPLAY_PLAYING, &[sys, rider])?;
    if replay != 0 {
        return Ok(());
    }
    if !rider_ready(c, rider_lo) {
        return Ok(());
    }
    let view = read_rider(c, rider_lo, |x| x.view_index as u32);
    let last = FpuF32(last_bits(c, sys_lo, view));
    if last.eq_s(FpuF32::ONE) {
        return Ok(());
    }
    let monitor = audio_vbase(c, sys_lo, SsxAudio::BANK_SYS_VBASE);
    let count = push_count(c, monitor);
    set_push_count(c, monitor, count.wrapping_add(1));
    let table38 = push_voice_entry(c, sys_lo, monitor, 0x60)?;
    let root = audio_vbase(c, sys_lo, SsxAudio::MUSIC_SYS_VBASE);
    let gain = call_full(c, GET_CHANNEL_GAIN_PTR, &[sys, 9, 0, sx(table38)])?;
    let owner = vbase(c, root);
    let count = push_count(c, owner);
    let gains = bm(c, owner, |a| a.opts_vol_control);
    c.sw(gains.wrapping_add(count.wrapping_shl(2)), gain);
    call_full(
        c,
        AUDIO_PLAY_PUSHED_SOUND,
        &[sys, sx(owner), sx(gains), sx(table38)],
    )?;
    set_last_bits(c, sys_lo, view, 0x3f80_0000);
    Ok(())
}

// --- SSXAudioSystem_RiderSay2082. --------------------------------------------------------------

/// `(track, category)` from the BE library chain: `GetBELibrary`, interface 0, track info, the
/// track word and `TrackToCategory`.
fn track_category(c: &mut Cpu, sys: u64, pos: u64, alt: u64) -> R<(u64, u64)> {
    let be = call_full(c, GET_BE_LIBRARY, &[sys, pos, alt])?;
    let iface = call_full(c, GET_BE_INTERFACE, &[be, 0, alt])?;
    let info = call_full(c, GET_TRACK_INFO, &[iface, 0, alt])?;
    let track = c.lw(info as u32);
    let cat = call_full(c, TRACK_TO_CATEGORY, &[sys, track, alt])?;
    Ok((track, cat))
}

/// Speak one rider line: get the rider character, set the event context, make the speech id and
/// hand it to the post hook (`gp + 0x173c`).
fn play_rider_line(
    c: &mut Cpu,
    sys: u64,
    rider: u64,
    alt: u64,
    track: u64,
    event: u32,
    mask: u64,
) -> R<()> {
    let ch = call_full(c, RIDER_GET_CHARACTER, &[rider, track, alt])?;
    let speech = (sys as u32).wrapping_add(AUDIO_SPEECH);
    c.f[12] = 0;
    let accepted = call_full(
        c,
        SPEECH_SET_EVENT_CONTEXT,
        &[sx(speech), 0, event as u64, rider, ch, 0, 0],
    )?;
    if accepted == 0 {
        return Ok(());
    }
    let id = call_full(c, SPCH_MAKE_ID, &[1, 0, event as u64, rider])?;
    let post = rd32(c, gp(c).wrapping_add(GP_POST_HOOK));
    call_full(c, post, &[id, 1, mask, rider])?;
    Ok(())
}

/// `void SSXAudioSystem_RiderSay2082(SSXAudioSystem* self, Rider* rider, int alt)`
/// (0x29ff80): with speech on, no replay, the rider not finished, the followed/AI check, the
/// rider speech mask and listener range, choose the 2082/209a/209c line (or the 2090/209b/209d
/// set when `alt` is nonzero) from the track category and speak it.
pub fn ssx_audio_system_rider_say2082(c: &mut Cpu, sys: u64, rider: u64, alt: u64) -> R<()> {
    let rider_lo = rider as u32;
    let vol = call_full(c, IS_SPEECH_VOLUME_ON, &[sys, rider, alt])?;
    if vol == 0 {
        return Ok(());
    }
    let replay = call_full(c, IS_REPLAY_PLAYING, &[sys, rider, alt])?;
    if replay != 0 {
        return Ok(());
    }
    let progress = FpuF32(read_rider(c, rider_lo, |x| x.finish_time.to_bits()));
    if FpuF32::ZERO.le(progress) {
        return Ok(());
    }
    let audio = rider_lo.wrapping_add(RIDER_AUDIO);
    let vt = rd32(c, audio);
    let delta = c.lh(vt.wrapping_add(0x48)) as u32;
    let func = rd32(c, vt.wrapping_add(0x4c));
    let this = audio.wrapping_add(delta);
    let check = call_full(c, func, &[sx(this), sx(audio), alt])?;
    let need_follow = if check != 0 {
        true
    } else {
        read_rider(c, rider_lo, |x| x.is_local) == 0
    };
    if need_follow {
        let found = call_full(c, FIND_RIDER, &[sys, u64::MAX, alt])?;
        if found != rider {
            return Ok(());
        }
    }
    let mask = call_full(c, GET_RIDER_SPEECH_MASK, &[rider])?;
    let vt2 = rd32(c, audio);
    let delta2 = c.lh(vt2.wrapping_add(0x28)) as u32;
    let func2 = rd32(c, vt2.wrapping_add(0x2c));
    let this2 = audio.wrapping_add(delta2);
    let pos = call_full(c, func2, &[sx(this2)])?;
    let radius = rd32(c, gp(c).wrapping_add(GP_RADIUS));
    c.f[12] = radius;
    let in_range = call_full(c, FIND_VIEW_IN_RANGE, &[sys, pos, alt])?;
    if (in_range as i64) < 0 {
        return Ok(());
    }
    let (track, cat) = track_category(c, sys, pos, alt)?;
    let event = if alt != 0 {
        if cat == 1 {
            0x2090
        } else if cat == 2 {
            0x209b
        } else {
            0x209d
        }
    } else if cat == 1 {
        0x2082
    } else if cat == 2 {
        0x209a
    } else {
        0x209c
    };
    play_rider_line(c, sys, rider, alt, track, event, mask)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssxaudio_avalanche_update_stub(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ssxaudio_avalanche_update_stub(c);
    done_void(c, ra, Ok(()));
}

fn a_ssxaudio_avalanche_sound_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxaudio_avalanche_sound_callback(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_wipeout_impact_sfx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_wipeout_impact_sfx(c, arg64(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_wipeout_slide_sfx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_wipeout_slide_sfx(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_rider_say2082(c: &mut Cpu) {
    if c.pc != 0x0029_ff80 {
        let pc = c.pc;
        c.jump_out(pc, 0x0029_ff80, 0x002a_02d4);
        return;
    }
    let ra = c.g[RA][0];
    let r = ssx_audio_system_rider_say2082(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_e560,
        a_ssxaudio_avalanche_update_stub,
        "SSXAudioSystem_AvalancheUpdateStub",
    ),
    (
        0x0029_e4a0,
        a_ssxaudio_avalanche_sound_callback,
        "SSXAudioSystem_AvalancheSoundCallback",
    ),
    (
        0x0029_e590,
        a_ssx_audio_system_play_wipeout_impact_sfx,
        "SSXAudioSystem_PlayWipeoutImpactSfx",
    ),
    (
        0x0029_e970,
        a_ssx_audio_system_play_wipeout_slide_sfx,
        "SSXAudioSystem_PlayWipeoutSlideSfx",
    ),
    (
        0x0029_ff80,
        a_ssx_audio_system_rider_say2082,
        "SSXAudioSystem_RiderSay2082",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the wipeout world's three virtual-base words (`AUDIO+0`, `AUDIO+0x118`, `ROOT`; their
    /// blocks made stale) on about half the seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for at in [AUDIO + AUDIO_MONITOR, AUDIO + AUDIO_SND_ROOT, ROOT] {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_32`).
    const RIDER_VIEW: u32 = 0x870;
    const RIDER_HUMAN: u32 = 0x874;
    const RIDER_LOCAL: u32 = 0x87c;
    const RIDER_PROGRESS: u32 = 0x470;

    const GATE: u32 = DATA + 0x24d0;
    const MAGIC: u32 = 0x5e20_003e;

    // Configuration words: DATA + 0x10000 .. 0x10100.
    const CFG: u32 = DATA + 0x10000;
    const CFG_VOL64: u32 = CFG + 0x00;
    const CFG_REPLAY64: u32 = CFG + 0x08;
    const CFG_VTA64: u32 = CFG + 0x10;
    const CFG_VTB64: u32 = CFG + 0x18;
    const CFG_RIDER64: u32 = CFG + 0x20;
    const CFG_MASK64: u32 = CFG + 0x28;
    const CFG_VIEW64: u32 = CFG + 0x30;
    const CFG_BE64: u32 = CFG + 0x38;
    const CFG_IFACE64: u32 = CFG + 0x40;
    const CFG_INFO64: u32 = CFG + 0x48;
    const CFG_CAT64: u32 = CFG + 0x50;
    const CFG_CHAR64: u32 = CFG + 0x58;
    const CFG_CTX64: u32 = CFG + 0x60;
    const CFG_ID64: u32 = CFG + 0x68;
    const CFG_GAINSEED: u32 = CFG + 0x70;

    // Argument journals (full 64-bit words): DATA + 0x10200 .. 0x10320.
    const J: u32 = DATA + 0x10200;
    const J_VOL_A0: u32 = J + 0x00;
    const J_VOL_A1: u32 = J + 0x08;
    const J_VOL_A2: u32 = J + 0x10;
    const J_REPLAY_A0: u32 = J + 0x18;
    const J_REPLAY_A1: u32 = J + 0x20;
    const J_REPLAY_A2: u32 = J + 0x28;
    const J_VTA_A0: u32 = J + 0x30;
    const J_VTA_A1: u32 = J + 0x38;
    const J_VTA_A2: u32 = J + 0x40;
    const J_FIND_A1: u32 = J + 0x48;
    const J_MASK_A0: u32 = J + 0x50;
    const J_VTB_A0: u32 = J + 0x58;
    const J_VIEW_A0: u32 = J + 0x60;
    const J_VIEW_A1: u32 = J + 0x68;
    const J_IFACE_A0: u32 = J + 0x70;
    const J_INFO_A0: u32 = J + 0x78;
    const J_TRACK_A1: u32 = J + 0x80;
    const J_CHAR_A0: u32 = J + 0x88;
    const J_SET_A0: u32 = J + 0x90;
    const J_SET_A1: u32 = J + 0x98;
    const J_SET_A2: u32 = J + 0xa0;
    const J_SET_A3: u32 = J + 0xa8;
    const J_SET_T0: u32 = J + 0xb0;
    const J_SET_T1: u32 = J + 0xb8;
    const J_SET_T2: u32 = J + 0xc0;
    const J_POST_A0: u32 = J + 0xc8;
    const J_POST_A1: u32 = J + 0xd0;
    const J_POST_A2: u32 = J + 0xd8;
    const J_POST_A3: u32 = J + 0xe0;
    const J_GAIN_A0: u32 = J + 0xe8;
    const J_GAIN_A1: u32 = J + 0xf0;
    const J_GAIN_A2: u32 = J + 0xf8;
    const J_PLAY_A0: u32 = J + 0x100;
    const J_MAKE_A0: u32 = J + 0x108;
    const J_MAKE_A1: u32 = J + 0x110;
    const J_MAKE_A2: u32 = J + 0x118;

    // Real virtual/speech targets used by the fixture (gated override fakes).
    const FAKE_VT_A: u32 = 0x0014_06c0;
    const FAKE_VT_B: u32 = 0x0014_0ce0;
    const POST_HOOK: u32 = 0x003d_76f0;

    // Wipeout objects: DATA + 0x20000 .. 0x2e000.
    const AUDIO: u32 = DATA + 0x20000;
    const MONITOR: u32 = DATA + 0x28000;
    const ROOT: u32 = DATA + 0x29000;
    const TABLES: u32 = DATA + 0x2a000;
    const BANK: u32 = DATA + 0x2c000;
    const SAMPLE: u32 = DATA + 0x2c100;
    const RIDER: u32 = DATA + 0x2d000;

    const T_RECORDS: u32 = 0x000;
    const T_34: u32 = 0x200;
    const T_38: u32 = 0x300;
    const T_3C: u32 = 0x400;
    const T_60: u32 = 0x600;
    const T_64: u32 = 0x700;
    const T_68: u32 = 0x800;
    const T_6C: u32 = 0x900;
    const T_70: u32 = 0xa00;
    const T_74: u32 = 0xc00;
    const T_78: u32 = 0xd00;
    const T_7C: u32 = 0xe00;
    const T_80: u32 = 0xf00;
    const T_84: u32 = 0x1000;

    // 2082 objects: DATA + 0x20000 .. 0x2d000 (separate test machines).
    const SYS_2082: u32 = DATA + 0x20000;
    const RIDER_2082: u32 = DATA + 0x28000;
    const VT_2082: u32 = DATA + 0x2a000;
    const TRACK_INFO: u32 = DATA + 0x2c000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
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
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_volume_on s08 OVERRIDE_0029F0A0 f_0029f0a0__generated |c| {
            c.bus.write64(J_VOL_A0, c.g[A0][0]);
            c.bus.write64(J_VOL_A1, c.g[A1][0]);
            c.bus.write64(J_VOL_A2, c.g[A2][0]);
            let v = c.bus.read64(CFG + CFG_VOL64);
            answer64(c, v);
        };
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            c.bus.write64(J_REPLAY_A0, c.g[A0][0]);
            c.bus.write64(J_REPLAY_A1, c.g[A1][0]);
            c.bus.write64(J_REPLAY_A2, c.g[A2][0]);
            let v = c.bus.read64(CFG + CFG_REPLAY64);
            answer64(c, v);
        };
        fake_vt_a s01 OVERRIDE_001406C0 f_001406c0__generated |c| {
            c.bus.write64(J_VTA_A0, c.g[A0][0]);
            c.bus.write64(J_VTA_A1, c.g[A1][0]);
            c.bus.write64(J_VTA_A2, c.g[A2][0]);
            let v = c.bus.read64(CFG + CFG_VTA64);
            answer64(c, v);
        };
        fake_vt_b s01 OVERRIDE_00140CE0 f_00140ce0__generated |c| {
            c.bus.write64(J_VTB_A0, c.g[A0][0]);
            let v = c.bus.read64(CFG + CFG_VTB64);
            answer64(c, v);
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            c.bus.write64(J_FIND_A1, c.g[A1][0]);
            let v = c.bus.read64(CFG + CFG_RIDER64);
            answer64(c, v);
        };
        fake_mask s08 OVERRIDE_0029F330 f_0029f330__generated |c| {
            c.bus.write64(J_MASK_A0, c.g[A0][0]);
            let v = c.bus.read64(CFG + CFG_MASK64);
            answer64(c, v);
        };
        fake_view s07 OVERRIDE_00288B40 f_00288b40__generated |c| {
            c.bus.write64(J_VIEW_A0, c.g[A0][0]);
            c.bus.write64(J_VIEW_A1, c.g[A1][0]);
            let v = c.bus.read64(CFG + CFG_VIEW64);
            answer64(c, v);
        };
        fake_be s07 OVERRIDE_0028B1E8 f_0028b1e8__generated |c| {
            let v = c.bus.read64(CFG + CFG_BE64);
            answer64(c, v);
        };
        fake_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            c.bus.write64(J_IFACE_A0, c.g[A0][0]);
            let v = c.bus.read64(CFG + CFG_IFACE64);
            answer64(c, v);
        };
        fake_info s01 OVERRIDE_00144BC0 f_00144bc0__generated |c| {
            c.bus.write64(J_INFO_A0, c.g[A0][0]);
            let v = c.bus.read64(CFG + CFG_INFO64);
            answer64(c, v);
        };
        fake_track s08 OVERRIDE_002A1E20 f_002a1e20__generated |c| {
            c.bus.write64(J_TRACK_A1, c.g[A1][0]);
            let v = c.bus.read64(CFG + CFG_CAT64);
            answer64(c, v);
        };
        fake_char s00 OVERRIDE_00123128 f_00123128__generated |c| {
            c.bus.write64(J_CHAR_A0, c.g[A0][0]);
            let v = c.bus.read64(CFG + CFG_CHAR64);
            answer64(c, v);
        };
        fake_set_context s08 OVERRIDE_002B1458 f_002b1458__generated |c| {
            c.bus.write64(J_SET_A0, c.g[A0][0]);
            c.bus.write64(J_SET_A1, c.g[A1][0]);
            c.bus.write64(J_SET_A2, c.g[A2][0]);
            c.bus.write64(J_SET_A3, c.g[A3][0]);
            c.bus.write64(J_SET_T0, c.g[T0][0]);
            c.bus.write64(J_SET_T1, c.g[T1][0]);
            c.bus.write64(J_SET_T2, c.g[T2][0]);
            let v = c.bus.read64(CFG + CFG_CTX64);
            answer64(c, v);
        };
        fake_make_id s14 OVERRIDE_003D8008 f_003d8008__generated |c| {
            c.bus.write64(J_MAKE_A0, c.g[A0][0]);
            c.bus.write64(J_MAKE_A1, c.g[A1][0]);
            c.bus.write64(J_MAKE_A2, c.g[A2][0]);
            let v = c.bus.read64(CFG + CFG_ID64);
            answer64(c, v);
        };
        fake_post s14 OVERRIDE_003D76F0 f_003d76f0__generated |c| {
            c.bus.write64(J_POST_A0, c.g[A0][0]);
            c.bus.write64(J_POST_A1, c.g[A1][0]);
            c.bus.write64(J_POST_A2, c.g[A2][0]);
            c.bus.write64(J_POST_A3, c.g[A3][0]);
            answer64(c, 0);
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            c.bus.write64(J_GAIN_A0, c.g[A0][0]);
            c.bus.write64(J_GAIN_A1, c.g[A1][0]);
            c.bus.write64(J_GAIN_A2, c.g[A2][0]);
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let seed = c.bus.read32(CFG + CFG_GAINSEED) as u64;
            let h = fakes::mix(a0 ^ a1.rotate_left(7) ^ a2.rotate_left(19) ^ seed);
            let v = (h & 0xffff_ffff) | ((h.rotate_left(17) & 0xffff_ffff) << 32);
            answer64(c, v);
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            c.bus.write64(J_PLAY_A0, c.g[A0][0]);
            let a0 = c.g[A0][0];
            let v = fakes::mix(a0 ^ 0x1234);
            answer64(c, v);
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let n = c.g[A2][0] as u32;
            for i in 0..n {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer64(c, sx(dst));
        };
    }

    /// A scrambled machine at `entry`, the fakes armed, a fresh return address and random f12/f13.
    fn base(c: &mut Cpu, seed: u32, entry: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64 ^ salt, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        arm(c);
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
        r
    }

    // --- SSXAudioSystem_AvalancheUpdateStub. ---------------------------------------------------
    // Leaf: no calls, no RAM effects; both return to RA.

    #[test]
    fn ssxaudio_avalanche_update_stub_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_0029e560__generated,
            a_ssxaudio_avalanche_update_stub,
            120,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_e560, 0);
                c.pc = 0x0029_e560;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                put32(c, GATE, MAGIC);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Wipeout world. ------------------------------------------------------------------------

    /// The audio/monitor/root/tables/owner world shared by the two wipeout triggers. `sys_high`
    /// and `rider_high` give the pointer arguments noncanonical upper halves (addresses still use
    /// the low 32 bits; forwarded arguments must keep the whole registers).
    fn wipeout_world(c: &mut Cpu, r: &mut Rng, seed: u32, sys_high: bool, rider_high: bool) {
        fill(c, r, AUDIO, 0x140 / 4);
        fill(c, r, AUDIO + 0x6000, 0x100 / 4);
        fill(c, r, MONITOR, 0x300 / 4);
        fill(c, r, TABLES, 0x1100 / 4);
        fill(c, r, BANK, 0x80 / 4);
        fill(c, r, SAMPLE, 0x80 / 4);
        fill(c, r, RIDER, 0x900 / 4);
        put32(c, AUDIO + AUDIO_MONITOR, MONITOR);
        put32(c, AUDIO + AUDIO_PUSH_BANK, BANK);
        put32(c, AUDIO + AUDIO_PUSH_SAMPLE, SAMPLE);
        put32(c, AUDIO + AUDIO_SND_ROOT, ROOT);
        put32(c, ROOT, MONITOR);
        let q = MONITOR + MON_PUSH_QUEUE;
        put32(
            c,
            MONITOR + MON_PUSH_COUNT,
            [0u32, 1, 2, 3][(seed / 3 % 4) as usize],
        );
        put32(c, q + Q_RECORDS, TABLES + T_RECORDS);
        put32(c, q + Q_TABLE_34, TABLES + T_34);
        put32(c, q + Q_TABLE_38, TABLES + T_38);
        put32(c, q + Q_TABLE_3C, TABLES + T_3C);
        put32(c, q + Q_TABLE_60, TABLES + T_60);
        put32(c, q + Q_TABLE_64, TABLES + T_64);
        put32(c, q + Q_TABLE_68, TABLES + T_68);
        put32(c, q + Q_TABLE_6C, TABLES + T_6C);
        put32(c, q + Q_TABLE_70, TABLES + T_70);
        put32(c, q + Q_TABLE_74, TABLES + T_74);
        put32(c, q + Q_TABLE_78, TABLES + T_78);
        put32(c, q + Q_TABLE_7C, TABLES + T_7C);
        put32(c, q + Q_TABLE_80, TABLES + T_80);
        put32(c, q + Q_TABLE_84, TABLES + T_84);
        put32(c, CFG + CFG_GAINSEED, r.next_u32());
        let sys = if sys_high {
            ((0x1000u64 + seed as u64) << 32) | AUDIO as u64
        } else {
            AUDIO as u64
        };
        let rider = if rider_high {
            ((0x2000u64 + seed as u64) << 32) | RIDER as u64
        } else {
            RIDER as u64
        };
        c.g[A0][0] = sys;
        c.g[A1][0] = rider;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    fn wipeout_flags(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let view = [0u32, 1, 2, 3, 0xffff_ffff][((seed / 5) % 5) as usize];
        put32(c, RIDER + RIDER_VIEW, view);
        match seed % 7 {
            0 => {
                put32(c, RIDER + RIDER_HUMAN, 0);
                put32(c, RIDER + RIDER_LOCAL, r.next_u32() | 1);
            }
            1 => {
                put32(c, RIDER + RIDER_HUMAN, r.next_u32() | 1);
                put32(c, RIDER + RIDER_LOCAL, 0);
            }
            2 => {
                put32(c, RIDER + RIDER_HUMAN, 0xffff_ffff);
                put32(c, RIDER + RIDER_LOCAL, 0x8000_0000);
            }
            _ => {
                put32(c, RIDER + RIDER_HUMAN, r.next_u32() | 1);
                put32(c, RIDER + RIDER_LOCAL, r.next_u32() | 1);
            }
        }
        let last_at = AUDIO
            .wrapping_add(AUDIO_LAST_TABLE)
            .wrapping_add(view.wrapping_shl(2));
        last_at
    }

    // --- SSXAudioSystem_PlayWipeoutImpactSfx. --------------------------------------------------
    // Branches: replay nonzero (full/high-only), rider gate false (human 0 / local 0) and true
    // (including negative nonzero flags), view 0..3 and -1 (wrapping last address), count 0..3,
    // pitch min/mul/truncate with random and fixed edge amounts/last values, volume clamp (the
    // clamp's below-127 branches are unreachable: the trigger writes 0x7f into the same slot just
    // before reading it): the >=127 path is taken; high upper pointer halves on sys/rider.

    #[test]
    fn ssx_audio_system_play_wipeout_impact_sfx_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029e590__generated,
            a_ssx_audio_system_play_wipeout_impact_sfx,
            160,
            &|c, seed| {
                let mut r = base(c, seed, 0x0029_e590, 0x590);
                wipeout_world(c, &mut r, seed, seed % 6 == 0, seed % 5 == 0);
                let last_at = wipeout_flags(c, &mut r, seed);
                let replay = match seed % 8 {
                    0 => 0x0000_0002_0000_0000u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000u64,
                    _ => 0,
                };
                put64(c, CFG + CFG_REPLAY64, replay);
                let mut amount = r.edge_f32();
                let mut last = r.edge_f32();
                match seed % 13 {
                    0 => {
                        amount = (-3.0f32).to_bits();
                        last = 2.0f32.to_bits();
                    }
                    1 => {
                        amount = 2.0f32.to_bits();
                        last = (-3.0f32).to_bits();
                    }
                    2 => {
                        amount = 0x7f7f_ffff;
                        last = 0x3f80_0000;
                    }
                    3 => {
                        amount = 0x8000_0000;
                        last = 0x8000_0000;
                    }
                    _ => {}
                }
                c.f[12] = amount;
                c.bus.write32(last_at, last);
                adopt_vbases(c, seed);
            },
        );
    }

    // --- SSXAudioSystem_PlayWipeoutSlideSfx. ---------------------------------------------------
    // Branches: replay nonzero (full/high-only), rider gate false/true, last[view] equal to 1.0
    // (PS2 compare; early return) vs other random/edge values, view 0..3 and -1, count 0..3,
    // high upper pointer halves on sys/rider.

    #[test]
    fn ssx_audio_system_play_wipeout_slide_sfx_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029e970__generated,
            a_ssx_audio_system_play_wipeout_slide_sfx,
            160,
            &|c, seed| {
                let mut r = base(c, seed, 0x0029_e970, 0x970);
                wipeout_world(c, &mut r, seed, seed % 7 == 0, seed % 6 == 0);
                let last_at = wipeout_flags(c, &mut r, seed);
                let replay = match seed % 8 {
                    0 => 0x0000_0002_0000_0000u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000u64,
                    _ => 0,
                };
                put64(c, CFG + CFG_REPLAY64, replay);
                let last = match seed % 6 {
                    0 => 0x3f80_0000u32,
                    1 => 0xbf80_0000u32,
                    2 => 0x3f80_0001u32,
                    _ => r.edge_f32(),
                };
                c.bus.write32(last_at, last);
                adopt_vbases(c, seed);
            },
        );
    }

    // --- SSXAudioSystem_RiderSay2082. ----------------------------------------------------------
    // Branches: speech volume off / high-only nonzero; replay playing / high-only nonzero;
    // progress >= 0 (+1, +0, -0, +denormal, max) and < 0 (including -denormal); virtual "check"
    // nonzero/high-only/zero with local zero/nonzero; FindRider mismatch low / high-word-only /
    // match canonical / match noncanonical rider; speech mask; second virtual position (full);
    // range result negative low / high-word negative / low-negative-high-zero positive; alt 0 /
    // nonzero / high-only nonzero; track category 1/2/other, high+low1/2; all six lines; speech
    // context rejected (full zero) / high-only nonzero accepted / normal accepted; full 64-bit
    // rider/sys/alt/char/context/mask/id forwarding (journaled).

    #[test]
    fn ssx_audio_system_rider_say2082_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029ff80__generated,
            a_ssx_audio_system_rider_say2082,
            192,
            &|c, seed| {
                let mut r = base(c, seed, 0x0029_ff80, 0xff80);
                fill(c, &mut r, RIDER_2082, 0x900 / 4);
                fill(c, &mut r, VT_2082, 0x60 / 4);
                fill(c, &mut r, TRACK_INFO, 0x10 / 4);
                put32(c, RIDER_2082 + RIDER_AUDIO, VT_2082);
                let d1 = (r.next_u32() as i16 as i32) as i16;
                let d2 = (r.next_u32() as i16 as i32) as i16;
                c.bus.write16(VT_2082 + 0x48, d1 as u16);
                put32(c, VT_2082 + 0x4c, FAKE_VT_A);
                c.bus.write16(VT_2082 + 0x28, d2 as u16);
                put32(c, VT_2082 + 0x2c, FAKE_VT_B);
                put32(c, GAME_GP + GP_RADIUS, r.edge_f32());
                put32(c, GAME_GP + GP_POST_HOOK, POST_HOOK);

                let mut sys64 = SYS_2082 as u64;
                let mut rider64 = RIDER_2082 as u64;
                let mut alt = 0u64;
                let mut vol = 1u64;
                let mut replay = 0u64;
                let mut progress = (-1.25f32).to_bits();
                let mut local = 1u32;
                let mut vta = 0u64;
                let mut find_rider = rider64;
                let mut mask: u64 = 0x1234_5678_9abc_def0;
                let mut vtb: u64 = 0x0000_0002_00c1_0000;
                let mut view_ret = 0u64;
                let be64: u64 = ((0x1100u64 + seed as u64) << 32) | (DATA + 0x2c200) as u64;
                let iface64: u64 = ((0x2200u64 + seed as u64) << 32) | (DATA + 0x2c300) as u64;
                let info64: u64 = ((0x3300u64 + seed as u64) << 32) | TRACK_INFO as u64;
                let mut cat = 1u64;
                let mut ch = 0x0bad_f00d_1234_5678u64;
                let mut ctx = 1u64;
                let mut id = 0xfeed_face_8765_4321u64;

                match seed % 64 {
                    0 => vol = 0,
                    1 => vol = 0x0000_0001_0000_0000,
                    2 => replay = 1,
                    3 => replay = 0x0000_0003_0000_0000,
                    4 => progress = 1.0f32.to_bits(),
                    5 => progress = 0.0f32.to_bits(),
                    6 => progress = 0x8000_0000,
                    7 => {
                        vta = 0x0000_0002_0000_0001;
                        find_rider = rider64 + 0x40;
                    }
                    8 => {
                        vta = 0;
                        local = 0;
                        find_rider = rider64 ^ 0x0000_0001_0000_0000;
                    }
                    9 => {
                        vta = 1;
                        find_rider = rider64;
                    }
                    10 => {
                        vta = 1;
                        rider64 = ((0x1400u64 + seed as u64) << 32) | RIDER_2082 as u64;
                        find_rider = rider64;
                    }
                    11 => {
                        vta = 0;
                        local = 1;
                    }
                    12 => vtb = 0x1234_5678_9abc_def0,
                    13 => view_ret = 0xffff_ffff_ffff_ffff,
                    14 => view_ret = 0x0000_0000_ffff_ffff,
                    15 => view_ret = 0xffff_ffff_0000_0000,
                    16 => {
                        alt = 0;
                        cat = 1;
                    }
                    17 => {
                        alt = 0;
                        cat = 2;
                    }
                    18 => {
                        alt = 0;
                        cat = 3;
                    }
                    19 => {
                        alt = 1;
                        cat = 1;
                    }
                    20 => {
                        alt = 1;
                        cat = 2;
                    }
                    21 => {
                        alt = 1;
                        cat = 3;
                    }
                    22 => {
                        alt = 0x0000_0001_0000_0000;
                        cat = 2;
                    }
                    23 => {
                        alt = 0x0000_0002_0000_0000;
                        cat = 0x0000_0001_0000_0001;
                    }
                    24 => {
                        alt = 1;
                        cat = 0x0000_0001_0000_0002;
                    }
                    25 => ctx = 0,
                    26 => ctx = 0x0000_0001_0000_0000,
                    27 => ctx = 1,
                    28 => {
                        rider64 = ((0x1500u64 + seed as u64) << 32) | RIDER_2082 as u64;
                        find_rider = rider64;
                        mask = 0x0000_0007_89ab_cdef;
                        id = 0x0000_0009_8765_4321;
                        ch = 0x0000_000b_1234_5678;
                        vtb = 0x0000_000a_dead_beef;
                        ctx = 0x0000_0001_0000_0000;
                        alt = 0;
                        cat = 2;
                    }
                    29 => {
                        sys64 = ((0x1600u64 + seed as u64) << 32) | SYS_2082 as u64;
                    }
                    30 => progress = 0x7f7f_ffff,
                    31 => progress = 0xff7f_ffff,
                    32 => progress = 0x0000_0001,
                    33 => progress = 0x8000_0001,
                    34 => {
                        progress = (-0.5f32).to_bits();
                        alt = 0;
                        cat = 2;
                    }
                    35 => {
                        progress = (-2.0f32).to_bits();
                        alt = 1;
                        cat = 1;
                    }
                    _ => {
                        alt = match (seed / 2) % 4 {
                            0 => 0,
                            1 => 1,
                            2 => ((seed as u64) << 32) | 2,
                            _ => 0,
                        };
                        cat = match (seed / 3) % 5 {
                            0 => 1,
                            1 => 2,
                            2 => 0,
                            3 => 0x0000_0003_0000_0001,
                            _ => 0x0000_0001_0000_0002,
                        };
                        vta = ((seed / 4 % 2) as u64) << 32 | (seed % 3) as u64;
                        local = if (seed / 5) % 2 == 0 { 0 } else { 1 };
                        if vta != 0 || local == 0 {
                            find_rider = rider64;
                        }
                        progress = if (seed / 7) % 5 == 0 {
                            0.0f32.to_bits()
                        } else {
                            (-0.25 - (seed % 9) as f32).to_bits()
                        };
                    }
                }
                put32(c, RIDER_2082 + RIDER_PROGRESS, progress);
                put32(c, RIDER_2082 + RIDER_LOCAL, local);
                put64(c, CFG + CFG_VOL64, vol);
                put64(c, CFG + CFG_REPLAY64, replay);
                put64(c, CFG + CFG_VTA64, vta);
                put64(c, CFG + CFG_VTB64, vtb);
                put64(c, CFG + CFG_RIDER64, find_rider);
                put64(c, CFG + CFG_MASK64, mask);
                put64(c, CFG + CFG_VIEW64, view_ret);
                put64(c, CFG + CFG_BE64, be64);
                put64(c, CFG + CFG_IFACE64, iface64);
                put64(c, CFG + CFG_INFO64, info64);
                put64(c, CFG + CFG_CAT64, cat);
                put64(c, CFG + CFG_CHAR64, ch);
                put64(c, CFG + CFG_CTX64, ctx);
                put64(c, CFG + CFG_ID64, id);
                c.g[A0][0] = sys64;
                c.g[A1][0] = rider64;
                c.g[A2][0] = alt;
                c.g[A3][0] = 0;
            },
        );
    }
}

#[cfg(test)]
mod value_tests {
    use super::*;
    use crate::audio_fakes::{self, AUDIO, LISTENER_POSITION};
    use crate::difftest::{Rng, fill};
    use crate::driver_fakes::{self, OBJECT, Returns, Row, Script, pick, pointer, rand64, record};
    use crate::sound_state::adopt_stale;
    use crate::ssx3_ee;

    const RACES: [u32; 2] = [OBJECT + 0x1000, OBJECT + 0x1100];
    const INST: u32 = OBJECT + 0x1200;

    fn callback_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        fill(c, r, AUDIO, 0x100);
        fill(c, r, INST, BankMonitorInstance::SIZE / 4);
        let rider = audio_fakes::avalanche(c, r, s);
        let methods = c.bus.read32(rider + 0x6c0);
        // Another rider for each race and index, which the address of its listener tells. Rider -1
        // is what the race has before its riders.
        let mut rider = rider;
        for race in RACES {
            fill(c, r, race, 0x100 / 4);
            for at in (race + 0x24..).step_by(4).take(9) {
                c.bus.write32(rider + 0x6c0, methods);
                c.bus.write32(at, rider);
                rider += 4;
            }
            let riders = pick(r, &[0, 1, 6, 8, 0x8000_0000]);
            c.bus.write32(race + 0x78, riders);
        }
        let index = pick(r, &[0, 1, 5, 6, u32::MAX]);
        c.bus.write32(AUDIO + 0x6070, index);
        let race = pointer(r, RACES[0]);
        if seed % 8 == 3 && s.keeps_v0(GET_RACE_MAN) {
            // The only lookup, for a race without riders, finds the race in `v0` and leaves it.
            c.bus.write32(RACES[0] + 0x78, 0);
            c.bus.write32(AUDIO + 0x6070, 0);
            c.g[V0][0] = u64::from(r.next_u32()) << 32 | u64::from(RACES[0]);
            let unwinds = s.unwinding_call() == Some(0);
            s.effect(GET_RACE_MAN, move |c, _| {
                let kept = c.g[V0][0];
                record([kept as u32, (kept >> 32) as u32]);
                driver_fakes::saw(u64::from(unwinds));
            });
        } else {
            s.answers(GET_RACE_MAN, &[race, pick(r, &[race, sx(RACES[1])])]);
        }
        let volume = rand64(r);
        s.always(CALC_AVALANCHE_VOLUME, volume);
        let next = r.next_u32() % 8;
        s.store_at(r.next_u32() % 3, AUDIO + 0x6070, next);
        c.g[A0][0] = pointer(r, AUDIO);
        c.g[A1][0] = pointer(r, INST);
        // The sound is live, as in the per-frame walk.
        adopt_stale::<BankMonitorInstance>(c, INST);
    }

    fn old_avalanche_sound_callback(c: &mut Cpu) {
        c.release_object(INST);
        ssx3_ee::s08::f_0029e4a0__generated(c);
    }

    #[test]
    fn ssxaudio_avalanche_sound_callback_boundary() {
        let row = Row {
            entry: 0x0029_e4a0,
            old: old_avalanche_sound_callback,
            table: TYPED,
            returns: Returns::Nothing,
            seeds: 2000,
            unwind_seeds: 60,
            fixture: callback_fixture,
            exits: &[
                (&[GET_RACE_MAN], None),
                (
                    &[
                        GET_RACE_MAN,
                        GET_RACE_MAN,
                        LISTENER_POSITION,
                        CALC_AVALANCHE_VOLUME,
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[],
        };
        // A last call that leaves `v0` alone, and one that also unwinds.
        driver_fakes::check_cases(row, &[0, 1]);
    }
}
